use super::Original;
use crate::{
    display::rectOf,
    mainLoop::waitUntil,
    protocol::{AppInfo, Rect, WindowInfo, surfaceTitle},
};
use std::{collections::HashMap, os::windows::process::CommandExt, process::Command, time::Duration};
use windows::{
    Win32::{
        Foundation::{CloseHandle, E_ACCESSDENIED, HWND, LPARAM, RECT},
        Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWINDOWATTRIBUTE, DwmGetWindowAttribute},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect},
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree},
            Diagnostics::ToolHelp::*,
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                CREATE_NO_WINDOW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            Shell::{
                BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT,
                SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, HSTRING, PCWSTR, PWSTR, w},
};

/// 坐标统一为物理像素。`apps` 用到的外壳接口要求单线程套间。
pub fn prepare() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

/// 移动窗口不需要授权。以管理员身份运行的窗口无法移动，铺放时再提示。
pub fn permitted() -> bool {
    true
}

/// Snug 会用同样的方式建屏和移动窗口，不能同时运行。
pub fn conflicting() -> bool {
    processes().iter().any(|process| process.name.eq_ignore_ascii_case("snug.exe"))
}

pub struct Process {
    pub id: u32,
    parent: u32,
    pub name: String,
}

/// 当前登录会话内的进程。
pub fn processes() -> Vec<Process> {
    let session = |id| {
        let mut session = 0;
        unsafe { ProcessIdToSessionId(id, &mut session) }.ok().map(|()| session)
    };
    let own = session(std::process::id());
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut found = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more.is_ok() {
            if session(entry.th32ProcessID) == own {
                found.push(Process {
                    id: entry.th32ProcessID,
                    parent: entry.th32ParentProcessID,
                    name: text(&entry.szExeFile),
                });
            }
            more = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

/// 启动本进程的 Coda Bot。
fn hostPid() -> Option<u32> {
    let own = std::process::id();
    processes().iter().find(|process| process.id == own).map(|process| process.parent)
}

fn text(units: &[u16]) -> String {
    let length = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..length])
}

pub struct Window {
    handle: HWND,
    pid: u32,
    pub info: WindowInfo,
}

/// 全部可见的顶层窗口。
pub fn visible() -> Vec<HWND> {
    unsafe extern "system" fn collect(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` 指向下方仍在作用域内的数组。
        unsafe {
            if IsWindowVisible(window).as_bool() {
                (*(found.0 as *mut Vec<HWND>)).push(window);
            }
        }
        true.into()
    }
    let mut found: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut found as isize)) };
    found
}

pub fn pidOf(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

fn attribute<T: Default>(window: HWND, kind: DWMWINDOWATTRIBUTE) -> Option<T> {
    let mut value = T::default();
    let size = size_of::<T>() as u32;
    unsafe { DwmGetWindowAttribute(window, kind, (&raw mut value).cast(), size) }.ok()?;
    Some(value)
}

/// 任务栏上会出现的窗口：不附属于其他窗口、不是工具窗口，也没有被系统隐藏。
fn standard(window: HWND) -> bool {
    let owned = unsafe { GetWindow(window, GW_OWNER) }.is_ok_and(|owner| !owner.is_invalid());
    let style = WINDOW_EX_STYLE(unsafe { GetWindowLongW(window, GWL_EXSTYLE) } as u32);
    let listed = style.contains(WS_EX_APPWINDOW) || !owned && !style.contains(WS_EX_TOOLWINDOW);
    listed && attribute::<u32>(window, DWMWA_CLOAKED).unwrap_or(0) == 0
}

/// 全部标准窗口，Coda Bot 自己的排在最前，其余按最近使用排列。
pub fn list() -> Vec<Window> {
    let own = hostPid();
    let mut names = HashMap::new();
    let mut windows: Vec<_> = visible()
        .into_iter()
        .filter(|&window| standard(window))
        .filter_map(|handle| {
            let mut buffer = [0u16; 512];
            unsafe { GetWindowTextW(handle, &mut buffer) };
            let title = text(&buffer);
            if title.is_empty() || title == surfaceTitle {
                return None;
            }
            let pid = pidOf(handle);
            unsafe { GetClassNameW(handle, &mut buffer) };
            let app = match text(&buffer).as_str() {
                // 桌面本身也是一个窗口。
                "Progman" => return None,
                // 应用商店应用的窗口都归系统进程所有，进程名没有意义。
                "ApplicationFrameWindow" => title.clone(),
                _ => names.entry(pid).or_insert_with(|| appName(pid)).clone(),
            };
            let info = WindowInfo { id: handle.0 as usize as u32, app, title, own: Some(pid) == own };
            Some(Window { handle, pid, info })
        })
        .collect();
    windows.sort_by_key(|window| !window.info.own);
    windows
}

/// 程序文件里写明的名称，没有时用文件名。
fn appName(pid: u32) -> String {
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let read = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut length);
        let _ = CloseHandle(process);
        if read.is_err() {
            return String::new();
        }
    }
    description(&path).unwrap_or_else(|| {
        let path = text(&path);
        let name = path.rsplit('\\').next().unwrap_or_default();
        name.strip_suffix(".exe").unwrap_or(name).to_owned()
    })
}

fn description(path: &[u16]) -> Option<String> {
    let file = PCWSTR(path.as_ptr());
    let (mut value, mut length) = (std::ptr::null_mut(), 0);
    // SAFETY: 返回的指针落在 `data` 内，长度由系统给出，单位是字符，语言表除外。
    unsafe {
        let mut data = vec![0u8; GetFileVersionInfoSizeW(file, None) as usize];
        GetFileVersionInfoW(file, None, data.len() as u32, data.as_mut_ptr().cast()).ok()?;
        let block = data.as_ptr().cast();
        if !VerQueryValueW(block, w!("\\VarFileInfo\\Translation"), &mut value, &mut length).as_bool() || length < 4 {
            return None;
        }
        let [language, codePage] = value.cast::<[u16; 2]>().read_unaligned();
        let key = HSTRING::from(format!("\\StringFileInfo\\{language:04x}{codePage:04x}\\FileDescription"));
        if !VerQueryValueW(block, &key, &mut value, &mut length).as_bool() || length == 0 {
            return None;
        }
        let name = text(std::slice::from_raw_parts(value.cast::<u16>(), length as usize));
        (!name.trim().is_empty()).then(|| name.trim().to_owned())
    }
}

pub fn find(id: u32) -> Option<Window> {
    list().into_iter().find(|window| window.info.id == id)
}

/// 窗口的外框，含透明的调整边。
fn outer(window: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(window, &mut rect) }.ok().map(|()| rect)
}

/// 屏幕之间缩放不同，跨屏后系统会再改一次大小，因此设两遍。
fn moveTo(window: HWND, frame: Rect) {
    for _ in 0..2 {
        // 被拒绝时以读回的位置和大小为准。
        let _ = unsafe {
            SetWindowPos(
                window,
                None,
                frame.x as i32,
                frame.y as i32,
                frame.width as i32,
                frame.height as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }
}

/// 最小化或最大化。
fn folded(window: HWND) -> bool {
    unsafe { IsIconic(window).as_bool() || IsZoomed(window).as_bool() }
}

fn unfold(window: HWND) -> Result<(), String> {
    // 向无响应的窗口发请求会一直等下去。
    if unsafe { IsHungAppWindow(window) }.as_bool() {
        return Err("应用没有响应，未移动窗口".into());
    }
    // 原地设置一次，看系统是否允许。
    let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    if unsafe { SetWindowPos(window, None, 0, 0, 0, 0, still) }.is_err_and(|e| e.code() == E_ACCESSDENIED) {
        return Err("这个窗口以管理员身份运行，无法移动".into());
    }
    let done = waitUntil(Duration::from_secs(3), || {
        // 最小化前是最大化的窗口要还原两次。
        let waiting = folded(window);
        if waiting {
            let _ = unsafe { ShowWindowAsync(window, SW_RESTORE) };
        }
        !waiting
    });
    done.then_some(()).ok_or_else(|| "窗口没有退出最大化或最小化状态".into())
}

/// 还原后的位置。系统按去掉任务栏的区域计算原点，换算成全局坐标。
fn normalFrame(placement: &WINDOWPLACEMENT) -> RECT {
    let mut frame = placement.rcNormalPosition;
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if unsafe { GetMonitorInfoW(MonitorFromRect(&frame, MONITOR_DEFAULTTONEAREST), &mut info) }.as_bool() {
        let across = info.rcWork.left - info.rcMonitor.left;
        let down = info.rcWork.top - info.rcMonitor.top;
        frame.left += across;
        frame.right += across;
        frame.top += down;
        frame.bottom += down;
    }
    frame
}

impl Window {
    /// 看得见的边框范围。
    pub fn frame(&self) -> Option<Rect> {
        attribute::<RECT>(self.handle, DWMWA_EXTENDED_FRAME_BOUNDS).or_else(|| outer(self.handle)).map(rectOf)
    }

    /// 让看得见的边框与 `frame` 重合，返回最终的位置和大小。应用无响应时为空。
    pub fn setFrame(&self, frame: Rect) -> Option<Rect> {
        if unsafe { IsHungAppWindow(self.handle) }.as_bool() {
            return None;
        }
        moveTo(self.handle, frame);
        if let (Some(outer), Some(inner)) = (outer(self.handle).map(rectOf), self.frame()) {
            moveTo(
                self.handle,
                Rect {
                    x: frame.x - (inner.x - outer.x),
                    y: frame.y - (inner.y - outer.y),
                    width: frame.width + outer.width - inner.width,
                    height: frame.height + outer.height - inner.height,
                },
            );
        }
        self.frame()
    }

    /// 最大化记作全屏。最大化或最小化时，记录还原后的位置。
    ///
    /// ACT: 窗口最大化后被拖到另一块屏时，两处位置可能不在同一屏，还原以还原后的位置为准。
    pub fn original(&self) -> Option<Original> {
        let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        unsafe { GetWindowPlacement(self.handle, &mut placement).ok()? };
        let minimized = unsafe { IsIconic(self.handle) }.as_bool();
        let maximized = unsafe { IsZoomed(self.handle) }.as_bool()
            || minimized && placement.flags.contains(WPF_RESTORETOMAXIMIZED);
        let frame = if minimized || maximized { normalFrame(&placement) } else { outer(self.handle)? };
        Some(Original {
            pid: self.pid as i32,
            window: self.info.id,
            frame: rectOf(frame),
            fullscreen: maximized,
            minimized,
        })
    }

    /// 退出最大化与最小化，使窗口可以移动。
    pub fn unfold(&self) -> Result<(), String> {
        unfold(self.handle)
    }

    /// 带到最前并接收键盘。本进程由前台的 Coda Bot 启动，系统允许它切换前台。
    pub fn activate(&self) {
        unsafe {
            let _ = SetWindowPos(self.handle, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS);
            let _ = SetForegroundWindow(self.handle);
        }
    }

    pub fn exists(&self) -> bool {
        pidOf(self.handle) == self.pid
    }

    /// 窗口弹出的打开、保存等对话框的大小。
    pub fn sheet(&self) -> Option<Rect> {
        let popup = unsafe { GetWindow(self.handle, GW_ENABLEDPOPUP) }.ok()?;
        (popup != self.handle && unsafe { IsWindowVisible(popup) }.as_bool()).then(|| outer(popup).map(rectOf))?
    }
}

/// 把窗口放回原样。窗口已关闭视为完成。
pub fn restore(original: &Original) -> Result<(), String> {
    let window = HWND(original.window as usize as *mut _);
    if pidOf(window) != original.pid as u32 {
        return Ok(());
    }
    unfold(window)?;
    moveTo(window, original.frame);
    unsafe {
        if original.fullscreen {
            let _ = ShowWindowAsync(window, SW_MAXIMIZE);
        }
        if original.minimized {
            let _ = ShowWindowAsync(window, SW_MINIMIZE);
        }
    }
    Ok(())
}

/// 开始菜单里的全部应用，按名称排序。`path` 是系统给应用的标识。
pub fn apps() -> Vec<AppInfo> {
    let name = |item: &IShellItem, kind: SIGDN| unsafe {
        let value = item.GetDisplayName(kind).ok()?;
        let name = value.to_string().ok();
        CoTaskMemFree(Some(value.0.cast()));
        name
    };
    let mut apps = Vec::new();
    let mut read = || -> windows::core::Result<()> {
        unsafe {
            let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
            let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            loop {
                let mut next = [None];
                items.Next(&mut next, None)?;
                let [Some(item)] = &next else { return Ok(()) };
                let app = name(item, SIGDN_NORMALDISPLAY).zip(name(item, SIGDN_PARENTRELATIVEPARSING));
                // 安装程序放进开始菜单的网页链接不算应用。
                apps.extend(app.filter(|(_, path)| !path.starts_with("http")).map(|(name, path)| AppInfo { name, path }));
            }
        }
    };
    if let Err(error) = read() {
        tracing::warn!("无法读取应用列表：{}", error.message());
    }
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

/// 打开应用并等待它的窗口出现。`path` 须来自 `apps`。
pub fn open(path: &str) -> Result<Window, String> {
    if !apps().iter().any(|app| app.path == path) {
        return Err("没有找到这个应用".into());
    }
    let before: Vec<_> = list().iter().map(|window| window.info.id).collect();
    let foreground = unsafe { GetForegroundWindow() };
    // 交给资源管理器启动，应用得到完整的用户环境，也不随本进程退出。
    Command::new("explorer.exe")
        .raw_arg(format!("\"shell:AppsFolder\\{path}\""))
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .map_err(|_| "无法打开应用")?;
    let mut found = None;
    waitUntil(Duration::from_secs(10), || {
        let now = unsafe { GetForegroundWindow() };
        // 已在运行的应用可能只把原有窗口带到前台。
        let mut windows = list();
        let index = windows
            .iter()
            .position(|window| !before.contains(&window.info.id))
            .or_else(|| windows.iter().position(|window| now != foreground && window.handle == now));
        found = index.map(|index| windows.swap_remove(index));
        found.is_some()
    });
    found.ok_or_else(|| "应用已打开，但没有找到它的窗口".into())
}
