use super::Original;
use crate::{
    mainLoop::waitUntil,
    protocol::{AppInfo, Rect, WindowInfo, surfaceTitle},
};
use objc2_app_kit::{NSApplicationActivationPolicy, NSWorkspace};
use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFRetained, CFString, CFType, CGPoint, CGSize, ConcreteType,
};
use std::{
    path::{Path, PathBuf},
    process::Command,
    ptr::NonNull,
    time::{Duration, Instant},
};

/// 目标应用无响应时单次调用的最长等待秒数。
const timeout: f32 = 1.0;
/// 反复移动一个窗口的最长时间。刚加的屏，应用可能还没认到，会只改大小、不换屏。
const moveTime: Duration = Duration::from_secs(3);

unsafe extern "C-unwind" {
    /// 非公开接口：窗口元素对应的系统窗口编号。
    fn _AXUIElementGetWindow(element: &AXUIElement, id: *mut u32) -> AXError;
}

/// 限制本进程全部辅助功能调用的等待时间，启动时调用一次。
pub fn prepare() {
    unsafe { AXUIElement::new_system_wide().set_messaging_timeout(timeout) };
}

pub fn permitted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// Snug 会用同样的方式建屏和移动窗口，不能同时运行。
pub fn conflicting() -> bool {
    NSWorkspace::sharedWorkspace().runningApplications().iter().any(|app| {
        app.executableURL()
            .and_then(|url| url.lastPathComponent())
            .is_some_and(|name| name.to_string() == "Snug")
    })
}

/// 应用没有响应，读到的内容不完整。
pub struct Unresponsive;

#[derive(PartialEq)]
pub struct Element(CFRetained<AXUIElement>);

impl Element {
    pub fn application(pid: i32) -> Self {
        Self(unsafe { AXUIElement::new_application(pid) })
    }

    fn read<T: ConcreteType>(&self, name: &str) -> Result<Option<CFRetained<T>>, Unresponsive> {
        let mut value: *const CFType = std::ptr::null();
        // SAFETY: 成功时返回调用方持有的对象，类型经 downcast 核对。
        unsafe {
            let result = self
                .0
                .copy_attribute_value(&CFString::from_str(name), NonNull::from(&mut value));
            match result {
                AXError::Success => Ok(NonNull::new(value.cast_mut())
                    .and_then(|value| CFRetained::from_raw(value).downcast().ok())),
                AXError::CannotComplete => Err(Unresponsive),
                _ => Ok(None),
            }
        }
    }

    pub fn text(&self, name: &str) -> Result<Option<String>, Unresponsive> {
        Ok(self.read::<CFString>(name)?.map(|value| value.to_string()))
    }

    pub fn elements(&self, name: &str) -> Result<Vec<Element>, Unresponsive> {
        let Some(values) = self.read::<CFArray>(name)? else { return Ok(Vec::new()) };
        // SAFETY: 辅助功能接口返回的数组元素均为 CF 对象。
        let values: CFRetained<CFArray<CFType>> = unsafe { CFRetained::cast_unchecked(values) };
        Ok(values.iter().filter_map(|value| value.downcast().ok().map(Element)).collect())
    }

    pub fn element(&self, name: &str) -> Result<Option<Element>, Unresponsive> {
        Ok(self.read::<AXUIElement>(name)?.map(Element))
    }

    fn string(&self, name: &str) -> Option<String> {
        self.text(name).ok().flatten()
    }

    fn flag(&self, name: &str) -> bool {
        self.read::<CFBoolean>(name).ok().flatten().is_some_and(|value| value.as_bool())
    }

    fn set(&self, name: &str, value: &CFType) -> bool {
        unsafe { self.0.set_attribute_value(&CFString::from_str(name), value) == AXError::Success }
    }

    fn value<T: Default>(&self, name: &str, kind: AXValueType) -> Option<T> {
        let value = self.read::<AXValue>(name).ok().flatten()?;
        let mut out = T::default();
        // SAFETY: 调用方保证 `T` 与 `kind` 对应，类型不符时系统返回失败。
        unsafe { value.value(kind, NonNull::from(&mut out).cast()) }.then_some(out)
    }

    fn setValue<T>(&self, name: &str, kind: AXValueType, mut value: T) {
        // 个别应用会拒绝其中一步，最终以读回的位置和大小为准。
        if let Some(value) = unsafe { AXValue::new(kind, NonNull::from(&mut value).cast()) } {
            self.set(name, &value);
        }
    }

    fn frame(&self) -> Option<Rect> {
        let origin: CGPoint = self.value("AXPosition", AXValueType::CGPoint)?;
        let size: CGSize = self.value("AXSize", AXValueType::CGSize)?;
        Some(Rect { x: origin.x, y: origin.y, width: size.width, height: size.height })
    }

    fn windowId(&self) -> Option<u32> {
        let mut id = 0;
        let result = unsafe { _AXUIElementGetWindow(&self.0, &mut id) };
        (result == AXError::Success && id != 0).then_some(id)
    }
}

pub struct Window {
    element: Element,
    pid: i32,
    pub info: WindowInfo,
}

/// 当前桌面空间内的全部标准窗口，Coda Bot 自己的排在最前。
pub fn list() -> Vec<Window> {
    let own = std::os::unix::process::parent_id() as i32;
    let mut windows: Vec<_> = NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .filter(|app| app.activationPolicy() == NSApplicationActivationPolicy::Regular)
        .flat_map(|app| {
            let name = app.localizedName().map(|name| name.to_string()).unwrap_or_default();
            windowsOf(app.processIdentifier(), &name, own).unwrap_or_default()
        })
        .collect();
    windows.sort_by_key(|window| !window.info.own);
    windows
}

fn windowsOf(pid: i32, app: &str, own: i32) -> Result<Vec<Window>, Unresponsive> {
    let elements = Element::application(pid).elements("AXWindows")?;
    let windows = elements
        .into_iter()
        .filter(|element| element.string("AXSubrole").as_deref() == Some("AXStandardWindow"))
        .filter_map(|element| {
            let title = element.string("AXTitle").unwrap_or_default();
            let id = element.windowId()?;
            let info = WindowInfo { id, app: app.to_owned(), title, own: pid == own };
            (info.title != surfaceTitle).then_some(Window { element, pid, info })
        })
        .collect();
    Ok(windows)
}

pub fn find(id: u32) -> Option<Window> {
    list().into_iter().find(|window| window.info.id == id)
}

impl Window {
    pub fn frame(&self) -> Option<Rect> {
        self.element.frame()
    }

    /// 移动窗口并返回最终的位置和大小，读不到时为空。位置没到就重试。
    pub fn setFrame(&self, frame: Rect) -> Option<Rect> {
        let near = |a: f64, b: f64| (a - b).abs() < 2.0;
        let size = CGSize::new(frame.width, frame.height);
        let start = Instant::now();
        let mut last: Option<Rect> = None;
        loop {
            // 先缩小才搬得进新屏，搬过去后原屏的尺寸限制解除，再设一次。
            self.element.setValue("AXSize", AXValueType::CGSize, size);
            self.element.setValue("AXPosition", AXValueType::CGPoint, CGPoint::new(frame.x, frame.y));
            self.element.setValue("AXSize", AXValueType::CGSize, size);
            waitUntil(Duration::from_millis(250), || false);
            let now = self.frame()?;
            let placed = near(now.x, frame.x) && near(now.y, frame.y);
            let sized = near(now.width, frame.width) && near(now.height, frame.height);
            // 位置已对、大小不再变化，是应用限制了最小尺寸，再试也一样。
            if placed && (sized || last == Some(now)) || start.elapsed() > moveTime {
                return Some(now);
            }
            last = Some(now);
        }
    }

    pub fn original(&self) -> Option<Original> {
        Some(Original {
            pid: self.pid,
            window: self.info.id,
            frame: self.frame()?,
            fullscreen: self.element.flag("AXFullScreen"),
            minimized: self.element.flag("AXMinimized"),
        })
    }

    /// 退出全屏与最小化，使窗口可以移动。
    pub fn unfold(&self) -> Result<(), String> {
        for name in ["AXFullScreen", "AXMinimized"] {
            if self.element.flag(name) {
                self.element.set(name, CFBoolean::new(false));
                if !waitUntil(Duration::from_secs(3), || !self.element.flag(name)) {
                    return Err("窗口没有退出全屏或最小化状态".into());
                }
            }
        }
        Ok(())
    }

    /// 带到最前并接收键盘。
    pub fn activate(&self) {
        unsafe { self.element.0.perform_action(&CFString::from_static_str("AXRaise")) };
        self.element.set("AXMain", CFBoolean::new(true));
        Element::application(self.pid).set("AXFrontmost", CFBoolean::new(true));
    }

    /// 应用无响应时仍按存在处理。
    pub fn exists(&self) -> bool {
        self.element.windowId().is_some() || self.element.text("AXRole").is_err()
    }

    /// 窗口上弹出的打开、存储等面板的大小。
    pub fn sheet(&self) -> Option<Rect> {
        let children = self.element.elements("AXChildren").ok()?;
        children.iter().find(|child| child.string("AXRole").as_deref() == Some("AXSheet"))?.frame()
    }
}

/// 把窗口放回原样。窗口已关闭视为完成。
pub fn restore(original: &Original) -> Result<(), String> {
    let apps = NSWorkspace::sharedWorkspace().runningApplications();
    if !apps.iter().any(|app| app.processIdentifier() == original.pid) {
        return Ok(());
    }
    let windows = windowsOf(original.pid, "", 0).map_err(|_| "应用没有响应")?;
    let window = windows.into_iter().find(|w| w.info.id == original.window);
    let Some(window) = window else { return Ok(()) };
    window.unfold()?;
    window.setFrame(original.frame);
    for (wanted, name) in [(original.fullscreen, "AXFullScreen"), (original.minimized, "AXMinimized")] {
        if wanted {
            window.element.set(name, CFBoolean::new(true));
        }
    }
    Ok(())
}

/// 已安装的应用，按名称排序。
pub fn apps() -> Vec<AppInfo> {
    let mut roots = vec![
        PathBuf::from("/Applications"),
        "/Applications/Utilities".into(),
        "/System/Applications".into(),
        "/System/Applications/Utilities".into(),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(Path::new(&home).join("Applications"));
    }
    let mut apps: Vec<_> = roots
        .iter()
        .filter_map(|root| std::fs::read_dir(root).ok())
        .flatten()
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let name = path.file_name()?.to_str()?.strip_suffix(".app")?.to_owned();
            Some(AppInfo { name, path: path.to_str()?.to_owned() })
        })
        .collect();
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

/// 打开应用并等待它的窗口出现。`path` 须来自 `apps`。
pub fn open(path: &str) -> Result<Window, String> {
    if !apps().iter().any(|app| app.path == path) {
        return Err("没有找到这个应用".into());
    }
    let status = Command::new("/usr/bin/open").args(["-a", path]).status();
    if !status.is_ok_and(|status| status.success()) {
        return Err("无法打开应用".into());
    }
    let mut found = None;
    waitUntil(Duration::from_secs(10), || {
        found = NSWorkspace::sharedWorkspace()
            .runningApplications()
            .iter()
            .find(|app| {
                app.bundleURL().and_then(|url| url.path()).is_some_and(|p| p.to_string() == path)
            })
            .and_then(|app| {
                let name = app.localizedName().map(|name| name.to_string()).unwrap_or_default();
                let own = std::os::unix::process::parent_id() as i32;
                windowsOf(app.processIdentifier(), &name, own).ok()?.into_iter().next()
            });
        found.is_some()
    });
    found.ok_or_else(|| "应用已打开，但没有找到它的窗口".into())
}
