use crate::{
    driver::{self, Mode},
    mainLoop::waitUntil,
    protocol::Rect,
    size::{Ladder, pixelLimit},
};
use std::{sync::Mutex, time::Duration};
use windows::{
    Win32::{
        Devices::Display::*,
        Foundation::{ERROR_INSUFFICIENT_BUFFER, LUID, POINT, POINTL, RECT, WIN32_ERROR},
        Graphics::Gdi::{
            ChangeDisplaySettingsExW, DEVMODEW, CDS_TYPE, DISP_CHANGE_SUCCESSFUL, DM_PELSHEIGHT, DM_PELSWIDTH,
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
        },
        UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos},
    },
    core::PCWSTR,
};

/// 一个逻辑点对应的全局坐标长度。Windows 的坐标即像素，屏幕按 2 倍建立。
pub const unit: f64 = 2.0;
const pixelsPerMillimeter: f64 = 220.0 / 25.4;
/// 系统提供的缩放百分比，非公开接口以其中的序号表示。
const scales: [u32; 12] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];
const wantedScale: usize = 4;

/// 驱动的显示适配器。屏幕编号只在同一适配器内唯一。
static adapter: Mutex<Option<LUID>> = Mutex::new(None);

pub struct VirtualDisplay {
    serial: u32,
    pub id: u32,
}

impl VirtualDisplay {
    /// 建屏并切到基准档。`serial` 决定屏幕身份，对同一块屏须保持不变。
    pub fn create(name: &str, serial: u32, ladder: &Ladder) -> Result<Self, String> {
        let modes: Vec<_> = ladder.widths.iter().map(|&width| pixels(ladder, width)).take(driver::maxModes).collect();
        let limit = pixelLimit(ladder.portrait);
        let millimeters = |pixels: u32| (f64::from(pixels) / pixelsPerMillimeter) as u32;
        // EDID 只能写 ASCII 名称，用后缀区分横竖。
        let letters: String = name.chars().filter(char::is_ascii_graphic).take(11).collect();
        let base = if letters.is_empty() { "Coda" } else { &letters };
        let label = format!("{base} {}", if ladder.portrait { 'P' } else { 'L' });
        let plugged = driver::plug(serial, &label, (millimeters(limit.0), millimeters(limit.1)), &modes)?;
        *adapter.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(LUID { LowPart: plugged.adapterLow, HighPart: plugged.adapterHigh });
        let display = Self { serial, id: plugged.target };
        if let Err(message) = display.settle(ladder) {
            super::discard(display);
            return Err(message);
        }
        Ok(display)
    }

    fn settle(&self, ladder: &Ladder) -> Result<(), String> {
        // 系统可能沿用复制模式或不启用新屏，等不到时明确要求扩展。
        if !waitUntil(Duration::from_secs(3), || extended(self.id)) {
            check(unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_EXTEND) })?;
            if !waitUntil(Duration::from_secs(5), || extended(self.id)) {
                return Err("虚拟屏建好后没有上线，请在系统显示设置中检查".into());
            }
        }
        self.resize(ladder, ladder.base())
    }

    /// 切到 `ladder` 中的一档，并按 2 倍设定缩放。
    pub fn resize(&self, ladder: &Ladder, width: u32) -> Result<(), String> {
        let mode = pixels(ladder, width);
        let same = |rect: Rect| (rect.width, rect.height) == (f64::from(mode.width), f64::from(mode.height));
        if !same(bounds(self.id)) {
            let name = deviceName(self.id).ok_or("虚拟屏不在线")?;
            let settings = DEVMODEW {
                dmSize: size_of::<DEVMODEW>() as u16,
                dmFields: DM_PELSWIDTH | DM_PELSHEIGHT,
                dmPelsWidth: mode.width,
                dmPelsHeight: mode.height,
                ..Default::default()
            };
            let result = unsafe {
                ChangeDisplaySettingsExW(PCWSTR(name.as_ptr()), Some(&settings), None, CDS_TYPE(0), None)
            };
            if result != DISP_CHANGE_SUCCESSFUL
                || !waitUntil(Duration::from_secs(2), || same(bounds(self.id)))
            {
                return Err("系统拒绝了虚拟屏的分辨率".into());
            }
        }
        // 缩放不影响铺满，设置失败时文字偏小但仍可用。
        if let Err(message) = setScale(self.id) {
            tracing::warn!("设置虚拟屏缩放失败：{message}");
        }
        Ok(())
    }
}

impl Drop for VirtualDisplay {
    fn drop(&mut self) {
        driver::unplug(self.serial);
    }
}

fn pixels(ladder: &Ladder, width: u32) -> Mode {
    Mode { width: width * 2, height: ladder.height(width) * 2 }
}

/// 当前启用的屏幕与各自的模式。`modes` 由 `paths` 按下标引用。
#[derive(Default)]
struct Topology {
    paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    modes: Vec<DISPLAYCONFIG_MODE_INFO>,
}

fn check(code: i32) -> Result<(), String> {
    WIN32_ERROR(code as u32).ok().map_err(|error| error.message())
}

fn query(flags: QUERY_DISPLAY_CONFIG_FLAGS) -> Result<Topology, String> {
    loop {
        let (mut paths, mut modes) = (0, 0);
        let mut found = Topology::default();
        // SAFETY: 缓冲长度取自前一次查询，写入后按实际数量截断。
        let result = unsafe {
            GetDisplayConfigBufferSizes(flags, &mut paths, &mut modes).ok().map_err(|e| e.message())?;
            found.paths.resize(paths as usize, Default::default());
            found.modes.resize(modes as usize, Default::default());
            QueryDisplayConfig(flags, &mut paths, found.paths.as_mut_ptr(), &mut modes, found.modes.as_mut_ptr(), None)
        };
        // 两次调用之间屏幕有增减时重来。
        if result == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        result.ok().map_err(|e| e.message())?;
        found.paths.truncate(paths as usize);
        found.modes.truncate(modes as usize);
        return Ok(found);
    }
}

fn active() -> Result<Topology, String> {
    query(QDC_ONLY_ACTIVE_PATHS)
}

fn target(path: &DISPLAYCONFIG_PATH_INFO) -> (LUID, u32) {
    (path.targetInfo.adapterId, path.targetInfo.id)
}

fn onDriver(path: &DISPLAYCONFIG_PATH_INFO) -> bool {
    Some(path.targetInfo.adapterId) == *adapter.lock().unwrap_or_else(|e| e.into_inner())
}

fn isOurs(path: &DISPLAYCONFIG_PATH_INFO, id: u32) -> bool {
    onDriver(path) && path.targetInfo.id == id
}

impl Topology {
    fn sourceIndex(&self, path: &DISPLAYCONFIG_PATH_INFO) -> usize {
        // SAFETY: 未启用虚拟模式查询时，联合体存放的是下标。
        unsafe { path.sourceInfo.Anonymous.modeInfoIdx as usize }
    }

    fn source(&self, path: &DISPLAYCONFIG_PATH_INFO) -> Option<&DISPLAYCONFIG_SOURCE_MODE> {
        let mode = self.modes.get(self.sourceIndex(path))?;
        // SAFETY: 只在类型相符时使用。
        (mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE).then_some(unsafe { &mode.Anonymous.sourceMode })
    }

    /// 从 `from` 复制一块屏及其模式。复制模式的几块屏共用同一份画面设置。
    fn copy(&mut self, from: &Topology, path: &DISPLAYCONFIG_PATH_INFO) {
        let mut path = *path;
        let mut take = |index: u32| {
            let Some(mode) = from.modes.get(index as usize) else { return index };
            let same = |known: &DISPLAYCONFIG_MODE_INFO| {
                (known.infoType, known.adapterId, known.id) == (mode.infoType, mode.adapterId, mode.id)
            };
            let known = self.modes.iter().position(same).unwrap_or_else(|| {
                self.modes.push(*mode);
                self.modes.len() - 1
            });
            known as u32
        };
        // SAFETY: 同 `sourceIndex`。
        unsafe {
            path.sourceInfo.Anonymous.modeInfoIdx = take(path.sourceInfo.Anonymous.modeInfoIdx);
            path.targetInfo.Anonymous.modeInfoIdx = take(path.targetInfo.Anonymous.modeInfoIdx);
        }
        self.paths.push(path);
    }

    /// 逐块画面修改位置。
    fn arrange(&mut self, mut place: impl FnMut(&DISPLAYCONFIG_SOURCE_MODE) -> POINTL) {
        for mode in &mut self.modes {
            if mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
                // SAFETY: 类型已核对。
                unsafe { mode.Anonymous.sourceMode.position = place(&mode.Anonymous.sourceMode) };
            }
        }
    }

    fn apply(&self) -> Result<(), String> {
        let flags = SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES;
        check(unsafe { SetDisplayConfig(Some(&self.paths), Some(&self.modes), flags) })
    }
}

/// 其他屏幕的分辨率与排列。
pub struct Surroundings(Topology);

impl Surroundings {
    /// 记录 `own` 之外的屏幕。
    pub fn capture(own: &[u32]) -> Self {
        let now = active().unwrap_or_default();
        let mut others = Topology::default();
        for path in &now.paths {
            if !own.iter().any(|&id| isOurs(path, id)) {
                others.copy(&now, path);
            }
        }
        Self(others)
    }

    /// 尚未在 Windows 上验证能否让 UU 换屏，不处理。
    pub fn mirror(&self, _id: u32) -> Result<bool, String> {
        Ok(false)
    }

    /// 独立输出只有 macOS 才有。
    pub fn hidden(&self) -> bool {
        false
    }

    /// 把仍接着、且被改动过的屏幕设回记录时的样子，之后接入的排在它们右侧。
    pub fn restore(&self) -> Result<(), String> {
        let now = active()?;
        let connected = query(QDC_ALL_PATHS)?;
        let saved: Vec<_> = self
            .0
            .paths
            .iter()
            .filter(|path| {
                let same = |known: &&DISPLAYCONFIG_PATH_INFO| target(known) == target(path);
                connected.paths.iter().filter(same).any(|known| known.targetInfo.targetAvailable.as_bool())
            })
            .collect();
        let unchanged = |path: &&DISPLAYCONFIG_PATH_INFO| {
            let current = now.paths.iter().find(|known| target(known) == target(path));
            current.and_then(|current| now.source(current)).map(area) == self.0.source(path).map(area)
        };
        if saved.iter().all(unchanged) {
            return Ok(());
        }
        let mut next = Topology::default();
        saved.iter().for_each(|path| next.copy(&self.0, path));
        let mut right = next.paths.iter().filter_map(|path| next.source(path)).map(|s| area(s).right).max().unwrap_or(0);
        let mut added = Topology::default();
        for path in &now.paths {
            if !saved.iter().any(|known| target(known) == target(path)) {
                added.copy(&now, path);
            }
        }
        added.arrange(|source| {
            let position = POINTL { x: right, y: 0 };
            right += source.width as i32;
            position
        });
        added.paths.iter().for_each(|path| next.copy(&added, path));
        next.apply()
    }
}

fn area(source: &DISPLAYCONFIG_SOURCE_MODE) -> RECT {
    let POINTL { x, y } = source.position;
    RECT { left: x, top: y, right: x + source.width as i32, bottom: y + source.height as i32 }
}

/// 把 `id` 设为主屏，其他屏幕相对位置不变。主屏即位于原点的那块。
pub fn setMain(id: u32) -> Result<(), String> {
    let mut now = active()?;
    let path = now.paths.iter().find(|path| isOurs(path, id)).ok_or("虚拟屏不在线")?;
    let origin = now.source(path).ok_or("虚拟屏不在线")?.position;
    if (origin.x, origin.y) == (0, 0) {
        return Ok(());
    }
    now.arrange(|source| POINTL { x: source.position.x - origin.x, y: source.position.y - origin.y });
    now.apply()
}

fn sourceOf(id: u32) -> Option<(DISPLAYCONFIG_PATH_INFO, RECT)> {
    let now = active().ok()?;
    let path = now.paths.iter().find(|path| isOurs(path, id))?;
    Some((*path, area(now.source(path)?)))
}

/// 已启用，且没有与其他屏幕显示同一画面。
fn extended(id: u32) -> bool {
    let Some((_, own)) = sourceOf(id) else { return false };
    active().is_ok_and(|now| {
        let same = |path: &&DISPLAYCONFIG_PATH_INFO| now.source(path).is_some_and(|s| area(s) == own);
        now.paths.iter().filter(same).count() == 1
    })
}

/// 读取失败时按在线处理，避免误判屏幕已撤掉。
pub fn isOnline(id: u32) -> bool {
    active().map_or(true, |now| now.paths.iter().any(|path| isOurs(path, id)))
}

fn deviceName(id: u32) -> Option<[u16; 32]> {
    let (path, _) = sourceOf(id)?;
    let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
            adapterId: path.sourceInfo.adapterId,
            id: path.sourceInfo.id,
        },
        ..Default::default()
    };
    check(unsafe { DisplayConfigGetDeviceInfo(&mut name.header) }).ok()?;
    Some(name.viewGdiDeviceName)
}

/// 非公开接口：系统设置按同样的方式读写单块屏幕的缩放。数值是相对推荐档的序号差。
#[repr(C)]
struct ScaleRange {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    min: i32,
    current: i32,
    max: i32,
}

#[repr(C)]
struct ScaleChange {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    relative: i32,
}

/// 设为系统允许的、不超过 200% 的最大缩放。
fn setScale(id: u32) -> Result<(), String> {
    let (path, _) = sourceOf(id).ok_or("虚拟屏不在线")?;
    let header = |kind, size: usize| DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(kind),
        size: size as u32,
        adapterId: path.sourceInfo.adapterId,
        id: path.sourceInfo.id,
    };
    let mut range = ScaleRange { header: header(-3, size_of::<ScaleRange>()), min: 0, current: 0, max: 0 };
    check(unsafe { DisplayConfigGetDeviceInfo(&mut range.header) })?;
    let highest = (scales.len() as i32 - 1).min(range.max - range.min);
    let relative = highest.min(wantedScale as i32) + range.min;
    if relative == range.current {
        return Ok(());
    }
    let change = ScaleChange { header: header(-4, size_of::<ScaleChange>()), relative };
    check(unsafe { DisplayConfigSetDeviceInfo(&change.header) })
}

pub fn bounds(id: u32) -> Rect {
    sourceOf(id).map(|(_, rect)| rectOf(rect)).unwrap_or_default()
}

pub fn rectOf(rect: RECT) -> Rect {
    Rect {
        x: rect.left.into(),
        y: rect.top.into(),
        width: (rect.right - rect.left).into(),
        height: (rect.bottom - rect.top).into(),
    }
}

/// 去掉任务栏后的区域。
pub fn workArea(id: u32) -> Rect {
    let Some((_, rect)) = sourceOf(id) else { return Rect::default() };
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let read = unsafe { GetMonitorInfoW(MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST), &mut info) };
    rectOf(if read.as_bool() && info.rcMonitor == rect { info.rcWork } else { rect })
}

/// 指针所在的虚拟屏。
///
/// ACT: UU 没有公开正在推送哪一块屏，读取系统的截屏追踪又需要管理员权限。控制设备的每次点按都会移动指针，
/// 因此以指针所在的屏为准；用户在 UU 中切屏后，点一下才会跟随。
pub fn underPointer() -> Option<u32> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point).ok()? };
    let now = active().ok()?;
    let inside = |path: &&DISPLAYCONFIG_PATH_INFO| {
        now.source(path).is_some_and(|source| rectOf(area(source)).contains(point.x.into(), point.y.into()))
    };
    now.paths.iter().filter(|path| onDriver(path)).find(inside).map(|path| path.targetInfo.id)
}

/// 指针停在即将撤掉的屏上时，先移回主屏。
pub fn rescuePointer(id: u32) {
    if underPointer() == Some(id) {
        // 主屏的左上角就是原点。
        let _ = unsafe { SetCursorPos(200, 200) };
    }
}
