use crate::{
    layoutArg,
    mainLoop::waitUntil,
    protocol::Rect,
    size::{Ladder, pixelLimit},
};
use dispatch2::DispatchQueue;
use objc2::{
    MainThreadMarker, msg_send,
    rc::{Allocated, Retained, autoreleasepool},
    runtime::{AnyClass, AnyObject},
    sel,
};
use objc2_app_kit::NSScreen;
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFRetained, CGPoint, CGSize};
use objc2_core_graphics::*;
use objc2_foundation::{NSArray, NSNumber, NSString, ns_string};
use serde::{Deserialize, Serialize};
use std::{process::Command, time::Duration};

/// 一个逻辑点对应的全局坐标长度。
pub const unit: f64 = 1.0;
const vendorId: u32 = 0x434f;
const portraitProduct: u32 = 0x4453;
const landscapeProduct: u32 = 0x4454;
const pixelsPerMillimeter: f64 = 220.0 / 25.4;
/// 界面层尚未给出可用区域时，菜单栏按此高度预留。
const menuBarHeight: f64 = 30.0;

/// 非公开接口，缺少任何一个用到的类或方法即视为不可用。
pub fn available() -> bool {
    let has = |class, methods: &[_]| {
        AnyClass::get(class)
            .is_some_and(|class| methods.iter().all(|&m| class.instance_method(m).is_some()))
    };
    has(
        c"CGVirtualDisplayDescriptor",
        &[
            sel!(setName:),
            sel!(setQueue:),
            sel!(setMaxPixelsWide:),
            sel!(setMaxPixelsHigh:),
            sel!(setSizeInMillimeters:),
            sel!(setVendorID:),
            sel!(setProductID:),
            sel!(setSerialNum:),
        ],
    ) && has(c"CGVirtualDisplayMode", &[sel!(initWithWidth:height:refreshRate:)])
        && has(c"CGVirtualDisplaySettings", &[sel!(setHiDPI:), sel!(setModes:)])
        && has(
            c"CGVirtualDisplay",
            &[sel!(initWithDescriptor:), sel!(applySettings:), sel!(displayID)],
        )
}

pub struct VirtualDisplay {
    /// 释放即撤屏
    _object: Retained<AnyObject>,
    pub id: u32,
}

impl VirtualDisplay {
    /// 建屏并切到基准档。`serial` 决定屏幕身份，对同一块屏须保持不变。
    pub fn create(name: &str, serial: u32, ladder: &Ladder) -> Result<Self, String> {
        if !available() {
            return Err("系统未提供虚拟显示器接口".into());
        }
        let object = autoreleasepool(|_| build(name, serial, ladder))?;
        let id: u32 = unsafe { msg_send![&*object, displayID] };
        let display = Self { _object: object, id };
        if !waitUntil(Duration::from_secs(6), || isOnline(id)) {
            return Err("虚拟屏建好后没有上线，请确认显示器未休眠".into());
        }
        // 刚上线时系统还会自行套用记住的模式，稳定后再切到基准档。
        waitUntil(Duration::from_millis(800), || false);
        if let Err(message) = display.resize(ladder, ladder.base()) {
            super::discard(display);
            return Err(message);
        }
        Ok(display)
    }

    /// 切到 `ladder` 中的一档。
    pub fn resize(&self, ladder: &Ladder, width: u32) -> Result<(), String> {
        let (wide, high) = (width as usize, ladder.height(width) as usize);
        let mode = Mode { id: None, width: wide, height: high, pixelWidth: wide * 2, pixelHeight: high * 2, refreshRate: 60.0 };
        if Mode::current(self.id).is_none_or(|current| !current.same(&mode)) {
            applyLayouts(&[Layout { id: self.id, mode: Some(mode.clone()), origin: None, reveal: false, mirror: None }])?;
        }
        // 界面层认到新尺寸后，可用区域才是对的；没等到时由会话稍后重新铺放。
        waitUntil(Duration::from_secs(2), || {
            screen(self.id).is_some_and(|s| s.frame().size.width == f64::from(width))
        });
        Mode::current(self.id)
            .is_some_and(|current| current.same(&mode))
            .then_some(())
            .ok_or_else(|| "换档后屏幕尺寸没有更新".into())
    }
}

fn build(name: &str, serial: u32, ladder: &Ladder) -> Result<Retained<AnyObject>, String> {
    let class = |name| AnyClass::get(name).ok_or("系统未提供虚拟显示器接口");
    let (pixelsWide, pixelsHigh) = pixelLimit(ladder.portrait);
    let millimeters = CGSize::new(
        f64::from(pixelsWide) / pixelsPerMillimeter,
        f64::from(pixelsHigh) / pixelsPerMillimeter,
    );
    let product = if ladder.portrait { portraitProduct } else { landscapeProduct };
    // SAFETY: 调用前已由 `available` 确认类和方法存在，参数类型与系统接口一致。
    unsafe {
        let spec: Retained<AnyObject> = msg_send![class(c"CGVirtualDisplayDescriptor")?, new];
        let _: () = msg_send![&*spec, setName: &*NSString::from_str(name)];
        let _: () = msg_send![&*spec, setQueue: &*DispatchQueue::new("coda.deviceScreen", None)];
        let _: () = msg_send![&*spec, setMaxPixelsWide: pixelsWide];
        let _: () = msg_send![&*spec, setMaxPixelsHigh: pixelsHigh];
        let _: () = msg_send![&*spec, setSizeInMillimeters: millimeters];
        let _: () = msg_send![&*spec, setVendorID: vendorId];
        let _: () = msg_send![&*spec, setProductID: product];
        let _: () = msg_send![&*spec, setSerialNum: serial];
        let object: Allocated<AnyObject> = msg_send![class(c"CGVirtualDisplay")?, alloc];
        let object: Option<Retained<AnyObject>> = msg_send![object, initWithDescriptor: &*spec];
        let object = object.ok_or("系统无法创建虚拟屏")?;

        // 最宽的排在最前：系统按第一档判断能否上线，太小会一直不上线。
        let modeClass = class(c"CGVirtualDisplayMode")?;
        let mut modes = Vec::new();
        for &width in ladder.widths.iter().rev() {
            let mode: Allocated<AnyObject> = msg_send![modeClass, alloc];
            let mode: Option<Retained<AnyObject>> = msg_send![
                mode,
                initWithWidth: width,
                height: ladder.height(width),
                refreshRate: 60.0f64
            ];
            modes.push(mode.ok_or("无法初始化虚拟屏模式")?);
        }
        let settings: Retained<AnyObject> = msg_send![class(c"CGVirtualDisplaySettings")?, new];
        let _: () = msg_send![&*settings, setHiDPI: 1u32];
        let _: () = msg_send![&*settings, setModes: &*NSArray::from_retained_slice(&modes)];
        let applied: bool = msg_send![&*object, applySettings: &*settings];
        applied.then_some(object).ok_or_else(|| "无法应用虚拟屏模式".into())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Mode {
    /// 系统编号。同样的分辨率和刷新率可能有几档，颜色编码不同，选错会偏色甚至绿屏，物理屏须按编号认
    id: Option<i32>,
    width: usize,
    height: usize,
    pixelWidth: usize,
    pixelHeight: usize,
    refreshRate: f64,
}

impl Mode {
    fn of(mode: &CGDisplayMode) -> Self {
        let mode = Some(mode);
        Self {
            id: Some(CGDisplayMode::io_display_mode_id(mode)),
            width: CGDisplayMode::width(mode),
            height: CGDisplayMode::height(mode),
            pixelWidth: CGDisplayMode::pixel_width(mode),
            pixelHeight: CGDisplayMode::pixel_height(mode),
            refreshRate: CGDisplayMode::refresh_rate(mode),
        }
    }

    fn current(id: u32) -> Option<Self> {
        CGDisplayCopyDisplayMode(id).map(|mode| Self::of(&mode))
    }

    fn same(&self, other: &Self) -> bool {
        (self.width, self.height, self.pixelWidth, self.pixelHeight)
            == (other.width, other.height, other.pixelWidth, other.pixelHeight)
            && (self.refreshRate - other.refreshRate).abs() < 0.01
            && (self.id.is_none() || other.id.is_none() || self.id == other.id)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Layout {
    id: u32,
    mode: Option<Mode>,
    origin: Option<(i32, i32)>,
    /// 取消独立输出，见 `Surroundings::hidden`
    reveal: bool,
    /// 镜像到哪块屏，0 为取消镜像
    mirror: Option<u32>,
}

/// 其他屏幕的模式与排列。
pub struct Surroundings(Vec<Layout>);

impl Surroundings {
    /// 记录 `own` 之外的屏幕。镜像中的从属屏由系统管理，不记录。
    pub fn capture(own: &[u32]) -> Self {
        let layouts = online().unwrap_or_default().into_iter().filter(|id| !own.contains(id));
        let layouts: Vec<_> = layouts
            .filter(|&id| CGDisplayMirrorsDisplay(id) == 0)
            .map(|id| Layout { id, mode: Mode::current(id), origin: Some(originOf(id)), reveal: false, mirror: None })
            .collect();
        tracing::info!(?layouts, "记录其他屏幕的原样");
        Self(layouts)
    }

    /// 让其他屏幕暂时镜像 `id`，由 `restore` 取消。返回当前平台是否支持。
    ///
    /// 镜像中的屏幕不能单独抓取，UU 会改推仍可抓取的 `id`，取消镜像后也不切回。
    /// 只改主屏时 UU 不会切换；同时指定模式会被系统拒绝。
    pub fn mirror(&self, id: u32) -> Result<bool, String> {
        let layouts: Vec<_> = self
            .0
            .iter()
            .filter(|layout| isOnline(layout.id))
            .map(|layout| Layout { id: layout.id, mode: None, origin: None, reveal: false, mirror: Some(id) })
            .collect();
        if layouts.is_empty() { Ok(false) } else { applyLayouts(&layouts).map(|()| true) }
    }

    /// 有物理屏被系统改成了独立输出。加虚拟屏或 UU 抓屏时，系统会对电视这样做：换掉它的显示模式，
    /// 并把它移出屏幕列表，有的电视随之绿屏。系统还会记住，下次加同一块虚拟屏时照旧。
    pub fn hidden(&self) -> bool {
        online().is_ok_and(|online| self.concealed(&online).next().is_some())
    }

    /// 不在列表里但仍读得到显示模式的屏幕；拔掉的读不到。
    fn concealed<'a>(&'a self, online: &'a [u32]) -> impl Iterator<Item = &'a Layout> {
        self.0.iter().filter(|layout| {
            !online.contains(&layout.id)
                && layout.mode.as_ref().is_some_and(|mode| findMode(layout.id, mode).is_ok())
        })
    }

    /// 取消独立输出，模式和位置一并设回原样，虚拟屏依次排到最左边。
    fn reveal(&self) -> Result<(), String> {
        let online = online()?;
        let mut layouts: Vec<_> =
            self.concealed(&online).map(|layout| Layout { reveal: true, ..layout.clone() }).collect();
        if layouts.is_empty() {
            return Ok(());
        }
        tracing::info!(?layouts, "屏幕被系统改为独立输出，设回原样");
        let mut left = self.0.iter().filter_map(|layout| layout.origin).map(|(x, _)| x).min().unwrap_or(0);
        for id in online.into_iter().filter(|id| self.0.iter().all(|layout| layout.id != *id)) {
            left -= bounds(id).width as i32;
            layouts.push(Layout { id, mode: None, origin: Some((left, 0)), reveal: false, mirror: None });
        }
        applyLayouts(&layouts)?;
        let back = || layouts.iter().all(|layout| isOnline(layout.id));
        waitUntil(Duration::from_secs(3), back).then_some(()).ok_or_else(|| "电脑屏幕没有恢复".into())
    }

    /// 把屏幕中被改动过的部分设回原样，没变的不碰：重设物理屏的模式会让它闪黑。
    pub fn restore(&self) -> Result<(), String> {
        self.reveal()?;
        let changed: Vec<_> = self
            .0
            .iter()
            .filter(|layout| isOnline(layout.id))
            .filter_map(|layout| {
                if CGDisplayMirrorsDisplay(layout.id) != 0 {
                    return Some(Layout { mirror: Some(0), ..layout.clone() });
                }
                let now = Mode::current(layout.id);
                let mode = layout.mode.clone().filter(|old| now.as_ref().is_some_and(|now| !old.same(now)));
                let origin = layout.origin.filter(|&origin| origin != originOf(layout.id));
                if mode.is_some() || origin.is_some() {
                    tracing::info!(id = layout.id, ?now, ?mode, ?origin, "屏幕被改动，设回原样");
                }
                (mode.is_some() || origin.is_some()).then_some(Layout { id: layout.id, mode, origin, reveal: false, mirror: None })
            })
            .collect();
        if changed.is_empty() { Ok(()) } else { applyLayouts(&changed) }
    }
}

/// 把 `id` 设为主屏，其他屏幕相对位置不变。
pub fn setMain(id: u32) -> Result<(), String> {
    let (x, y) = originOf(id);
    let layouts: Vec<_> = online()?
        .into_iter()
        .filter(|&id| CGDisplayMirrorsDisplay(id) == 0)
        .map(|id| {
            let origin = originOf(id);
            Layout { id, mode: None, origin: Some((origin.0 - x, origin.1 - y)), reveal: false, mirror: None }
        })
        .collect();
    if (x, y) == (0, 0) { Ok(()) } else { applyLayouts(&layouts) }
}

fn originOf(id: u32) -> (i32, i32) {
    let origin = CGDisplayBounds(id).origin;
    (origin.x as i32, origin.y as i32)
}

/// 由短命子进程修改屏幕配置：持屏进程自己改过之后，虚拟屏的释放会拖延数十秒。
fn applyLayouts(layouts: &[Layout]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("无法定位自身程序：{e}"))?;
    let json = serde_json::to_string(layouts).map_err(|e| e.to_string())?;
    let mut child = Command::new(exe)
        .args([layoutArg, &json])
        .spawn()
        .map_err(|e| format!("无法启动屏幕布局进程：{e}"))?;
    let mut status = None;
    waitUntil(Duration::from_secs(10), || {
        status = child.try_wait().ok().flatten();
        status.is_some()
    });
    match status {
        Some(status) if status.success() => Ok(()),
        Some(_) => Err("系统拒绝了屏幕布局修改".into()),
        None => {
            let _ = child.kill();
            let _ = child.wait();
            Err("修改屏幕布局超时".into())
        }
    }
}

/// 屏幕布局子进程入口。
pub fn runLayoutHelper(json: &str) -> i32 {
    let result = serde_json::from_str::<Vec<Layout>>(json)
        .map_err(|e| e.to_string())
        .and_then(|layouts| configure(&layouts));
    match result {
        Ok(()) => 0,
        Err(message) => {
            tracing::warn!("修改屏幕布局失败：{message}");
            1
        }
    }
}

fn configure(layouts: &[Layout]) -> Result<(), String> {
    let check = |result: CGError| match result {
        CGError::Success => Ok(()),
        failed => Err(format!("系统错误 {}", failed.0)),
    };
    let modes = layouts
        .iter()
        .map(|layout| match layout.mode.as_ref().map(|mode| findMode(layout.id, mode)).transpose() {
            // 物理屏原来的模式已不存在时保持现状，不拿相近的代替，位置照常还原。
            Err(message) if layout.mode.as_ref().is_some_and(|mode| mode.id.is_some()) => {
                tracing::warn!(id = layout.id, "没有设回原来的显示模式：{message}");
                Ok(None)
            }
            found => found,
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut config = std::ptr::null_mut();
    // SAFETY: 配置对象由系统分配，提交后即失效，不再取消。
    unsafe {
        check(CGBeginDisplayConfiguration(&mut config))?;
        let staged = layouts.iter().zip(&modes).try_for_each(|(layout, mode)| {
            if layout.reveal {
                let set = independentOutput().ok_or("系统未提供独立输出接口")?;
                check(set(config, layout.id, false))?;
            }
            if let Some(master) = layout.mirror {
                check(CGConfigureDisplayMirrorOfDisplay(config, layout.id, master))?;
            }
            if let Some(mode) = mode {
                check(CGConfigureDisplayWithDisplayMode(config, layout.id, Some(mode), None))?;
            }
            if let Some((x, y)) = layout.origin {
                check(CGConfigureDisplayOrigin(config, layout.id, x, y))?;
            }
            Ok(())
        });
        if staged.is_err() {
            CGCancelDisplayConfiguration(config);
            return staged;
        }
        check(CGCompleteDisplayConfiguration(config, CGConfigureOption::ForSession))
    }
}

type SetIndependentOutput = unsafe extern "C" fn(CGDisplayConfigRef, u32, bool) -> CGError;

/// 非公开接口，没有时返回空。
fn independentOutput() -> Option<SetIndependentOutput> {
    // SAFETY: 该库随 CoreGraphics 常驻，符号的参数与返回值已在真机上核对。
    unsafe {
        let symbol = libc::dlsym(libc::RTLD_DEFAULT, c"SLSConfigureDisplayIndependentOutput".as_ptr());
        (!symbol.is_null()).then(|| std::mem::transmute::<*mut libc::c_void, SetIndependentOutput>(symbol))
    }
}

fn findMode(id: u32, wanted: &Mode) -> Result<CFRetained<CGDisplayMode>, String> {
    // SAFETY: 系统约定数组元素为 `CGDisplayMode`。
    let modes: CFRetained<CFArray<CGDisplayMode>> = unsafe {
        let options = CFDictionary::from_slices(
            &[kCGDisplayShowDuplicateLowResolutionModes],
            &[CFBoolean::new(true)],
        );
        let modes = CGDisplayCopyAllDisplayModes(id, Some(options.as_opaque())).ok_or("屏幕不存在")?;
        CFRetained::cast_unchecked(modes)
    };
    // 属性相同的可能有多档，优先取可用于桌面的。
    let same: Vec<_> = modes.iter().filter(|mode| Mode::of(mode).same(wanted)).collect();
    let usable = same.iter().position(|mode| CGDisplayMode::is_usable_for_desktop_gui(Some(mode)));
    same.into_iter().nth(usable.unwrap_or(0)).ok_or_else(|| "没有这个显示模式".into())
}

fn online() -> Result<Vec<u32>, String> {
    let mut ids = [0u32; 32];
    let mut count = 0;
    let result = unsafe { CGGetOnlineDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) };
    if result != CGError::Success {
        return Err("无法读取显示器列表".into());
    }
    Ok(ids[..count as usize].to_vec())
}

/// 读取失败时按在线处理，避免误判屏幕已撤掉。
pub fn isOnline(id: u32) -> bool {
    online().map_or(true, |ids| ids.contains(&id))
}

pub fn bounds(id: u32) -> Rect {
    let rect = CGDisplayBounds(id);
    Rect { x: rect.origin.x, y: rect.origin.y, width: rect.size.width, height: rect.size.height }
}

/// 去掉菜单栏和程序坞后的区域。
pub fn workArea(id: u32) -> Rect {
    let bounds = bounds(id);
    if let Some(screen) = screen(id) {
        let (frame, area) = (screen.frame(), screen.visibleFrame());
        if (frame.size.width, frame.size.height) == (bounds.width, bounds.height) {
            return Rect {
                x: bounds.x + area.origin.x - frame.origin.x,
                y: bounds.y + frame.origin.y + frame.size.height - area.origin.y - area.size.height,
                width: area.size.width,
                height: area.size.height,
            };
        }
    }
    Rect { y: bounds.y + menuBarHeight, height: bounds.height - menuBarHeight, ..bounds }
}

fn screen(id: u32) -> Option<Retained<NSScreen>> {
    let mtm = MainThreadMarker::new()?;
    NSScreen::screens(mtm).iter().find(|screen| {
        screen
            .deviceDescription()
            .objectForKey(ns_string!("NSScreenNumber"))
            .and_then(|value| value.downcast::<NSNumber>().ok())
            .is_some_and(|value| value.unsignedIntValue() == id)
    })
}

/// 指针停在即将撤掉的屏上时，先移回主屏。
pub fn rescuePointer(id: u32) {
    let pointer = CGEvent::location(CGEvent::new(None).as_deref());
    if bounds(id).contains(pointer.x, pointer.y) {
        let main = bounds(CGMainDisplayID());
        CGWarpMouseCursorPosition(CGPoint::new(main.x + main.width / 2.0, main.y + main.height / 2.0));
    }
}
