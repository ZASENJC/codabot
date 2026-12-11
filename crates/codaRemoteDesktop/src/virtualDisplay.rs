//! 可选的 macOS 会话虚拟屏。仅动态查找系统类，句柄随采集线程释放。
use block2::RcBlock;
use core_graphics::display::CGDisplay;
use dispatch2::DispatchQueue;
use objc2::{
    msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject},
    sel,
};
use objc2_core_foundation::{CGPoint, CGSize};
use objc2_foundation::{NSArray, NSString};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

struct Classes {
    descriptor: &'static AnyClass,
    mode: &'static AnyClass,
    settings: &'static AnyClass,
    display: &'static AnyClass,
}

fn classes() -> Option<Classes> {
    let descriptor = AnyClass::get(c"CGVirtualDisplayDescriptor")?;
    let mode = AnyClass::get(c"CGVirtualDisplayMode")?;
    let settings = AnyClass::get(c"CGVirtualDisplaySettings")?;
    let display = AnyClass::get(c"CGVirtualDisplay")?;
    for method in [
        sel!(setName:),
        sel!(setQueue:),
        sel!(setMaxPixelsWide:),
        sel!(setMaxPixelsHigh:),
        sel!(setSizeInMillimeters:),
        sel!(setSerialNum:),
        sel!(setProductID:),
        sel!(setVendorID:),
        sel!(setRedPrimary:),
        sel!(setGreenPrimary:),
        sel!(setBluePrimary:),
        sel!(setWhitePoint:),
        sel!(setTerminationHandler:),
    ] {
        descriptor.instance_method(method)?;
    }
    mode.instance_method(sel!(initWithWidth:height:refreshRate:))?;
    settings.instance_method(sel!(setHiDPI:))?;
    settings.instance_method(sel!(setModes:))?;
    display.instance_method(sel!(initWithDescriptor:))?;
    display.instance_method(sel!(applySettings:))?;
    display.instance_method(sel!(displayID))?;
    Some(Classes {
        descriptor,
        mode,
        settings,
        display,
    })
}

pub(crate) fn available() -> bool {
    classes().is_some()
}

pub(crate) struct VirtualDisplay {
    _display: Retained<AnyObject>,
    pub id: String,
}

impl VirtualDisplay {
    pub fn create(stop: &AtomicBool) -> Result<Self, String> {
        let classes = classes().ok_or("系统未提供虚拟显示器接口")?;
        let old = CGDisplay::active_displays().map_err(|_| "无法获取显示器列表")?;
        let queue = DispatchQueue::new("coda.remote.display", None);
        let name = NSString::from_str("Coda Bot");
        let ended = RcBlock::new(|_: *mut AnyObject, _: *mut AnyObject| {});
        // 系统接口未公开。只使用固定尺寸的独立扩展屏，不改动既有屏幕的模式或位置。
        let (display, id) = unsafe {
            let spec: Retained<AnyObject> = msg_send![classes.descriptor, new];
            let _: () = msg_send![&*spec,setName:&*name];
            let _: () = msg_send![&*spec,setQueue:&*queue];
            let _: () = msg_send![&*spec,setMaxPixelsWide:1920u32];
            let _: () = msg_send![&*spec,setMaxPixelsHigh:1080u32];
            let _: () = msg_send![&*spec,setSizeInMillimeters:CGSize::new(508.0,285.75)];
            let _: () = msg_send![&*spec,setVendorID:0x434fu32];
            let _: () = msg_send![&*spec,setProductID:0x4441u32];
            let _: () = msg_send![&*spec,setSerialNum:std::process::id()];
            let _: () = msg_send![&*spec,setRedPrimary:CGPoint::new(0.64,0.33)];
            let _: () = msg_send![&*spec,setGreenPrimary:CGPoint::new(0.30,0.60)];
            let _: () = msg_send![&*spec,setBluePrimary:CGPoint::new(0.15,0.06)];
            let _: () = msg_send![&*spec,setWhitePoint:CGPoint::new(0.3127,0.329)];
            let _: () = msg_send![&*spec,setTerminationHandler:&*ended];
            let obj: Allocated<AnyObject> = msg_send![classes.display, alloc];
            let display: Option<Retained<AnyObject>> = msg_send![obj,initWithDescriptor:&*spec];
            let display = display.ok_or("系统无法创建虚拟显示器")?;
            let id: u32 = msg_send![&*display, displayID];
            if id == 0 || old.contains(&id) {
                return Err("虚拟显示器标识冲突".into());
            }
            let obj: Allocated<AnyObject> = msg_send![classes.mode, alloc];
            let mode: Option<Retained<AnyObject>> =
                msg_send![obj,initWithWidth:1920usize, height:1080usize, refreshRate:60.0f64];
            let modes = NSArray::from_retained_slice(&[mode.ok_or("无法初始化虚拟显示模式")?]);
            let settings: Retained<AnyObject> = msg_send![classes.settings, new];
            let _: () = msg_send![&*settings,setHiDPI:0u32];
            let _: () = msg_send![&*settings,setModes:&*modes];
            let ok: bool = msg_send![&*display,applySettings:&*settings];
            if !ok {
                return Err("无法应用虚拟显示模式".into());
            }
            (display, id)
        };
        let start = Instant::now();
        while !stop.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(3) {
            let screen = CGDisplay::new(id);
            if screen.is_active()
                && !screen.is_main()
                && screen.mirrors_display() == 0
                && screen.bounds().size.width > 0.0
            {
                return Ok(Self {
                    _display: display,
                    id: format!("mac-{id}"),
                });
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err("系统没有提供可用的独立虚拟显示器".into())
    }
}
