use super::{Output, Phase, Touch, currentTarget};
use objc2_core_foundation::{CFMachPort, CFRetained, CFRunLoop, CGPoint, kCFRunLoopCommonModes};
use objc2_core_graphics::*;
use std::{
    ffi::c_void,
    ptr::{NonNull, null_mut},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

static touches: OnceLock<mpsc::Sender<Touch>> = OnceLock::new();
static listening: AtomicBool = AtomicBool::new(false);
/// 按下被接管后，直到抬起都继续接管，手指滑出屏幕也一样。
static tracking: AtomicBool = AtomicBool::new(false);

/// 在独立线程上监听鼠标。回调一慢会拖住整机鼠标，因此不与主线程共用。
pub fn listen(sender: &mpsc::Sender<Touch>) -> bool {
    if listening.load(Ordering::Acquire) {
        return true;
    }
    touches.get_or_init(|| sender.clone());
    let (ready, started) = mpsc::channel();
    std::thread::spawn(move || {
        let mask = [CGEventType::LeftMouseDown, CGEventType::LeftMouseDragged, CGEventType::LeftMouseUp]
            .iter()
            .fold(0u64, |mask, kind| mask | 1 << kind.0);
        // SAFETY: 回调只访问静态数据，监听在本线程的事件循环内一直有效。
        let tap = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::HIDEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                mask,
                Some(intercept),
                null_mut(),
            )
        };
        let (Some(tap), Some(runLoop)) = (tap, CFRunLoop::current()) else {
            let _ = ready.send(false);
            return;
        };
        let Some(source) = CFMachPort::new_run_loop_source(None, Some(&tap), 0) else {
            let _ = ready.send(false);
            return;
        };
        runLoop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        listening.store(true, Ordering::Release);
        let _ = ready.send(true);
        loop {
            // 回调超时或系统安全输入会停用监听，定期恢复。
            if !CGEvent::tap_is_enabled(&tap) {
                CGEvent::tap_enable(&tap, true);
            }
            CFRunLoop::run_in_mode(
                unsafe { objc2_core_foundation::kCFRunLoopDefaultMode },
                Duration::from_secs(1).as_secs_f64(),
                false,
            );
        }
    });
    started.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
}

unsafe extern "C-unwind" fn intercept(
    _proxy: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    _info: *mut c_void,
) -> *mut CGEvent {
    let pass = event.as_ptr();
    let phase = match kind {
        CGEventType::LeftMouseDown => Phase::Down,
        CGEventType::LeftMouseDragged => Phase::Move,
        CGEventType::LeftMouseUp => Phase::Up,
        _ => return pass,
    };
    // SAFETY: 系统保证回调期间事件有效。
    let event = Some(unsafe { event.as_ref() });
    let Some(target) = currentTarget() else {
        tracking.store(false, Ordering::Relaxed);
        return pass;
    };
    let sender = CGEvent::integer_value_field(event, CGEventField::EventSourceUnixProcessID);
    if target.injector.map(i64::from) != Some(sender) {
        return pass;
    }
    let point = CGEvent::location(event);
    let taken = match phase {
        Phase::Down => {
            let inside = target.bounds.contains(point.x, point.y);
            tracking.store(inside, Ordering::Relaxed);
            inside
        }
        Phase::Move => tracking.load(Ordering::Relaxed),
        Phase::Up => tracking.swap(false, Ordering::Relaxed),
    };
    let touch = Touch { phase, x: point.x, y: point.y, at: Instant::now() };
    if taken && touches.get().is_some_and(|sender| sender.send(touch).is_ok()) {
        return null_mut();
    }
    pass
}

/// 注入的事件来自本进程，不会再被自己接管。
pub fn inject(output: &Output) {
    let mouse = |kind, x, y, button, clicks: u32| {
        let event = CGEvent::new_mouse_event(None, kind, CGPoint::new(x, y), button);
        CGEvent::set_integer_value_field(
            event.as_deref(),
            CGEventField::MouseEventClickState,
            clicks.into(),
        );
        post(event);
    };
    let (left, right) = (CGMouseButton::Left, CGMouseButton::Right);
    match *output {
        Output::MoveTo { x, y } => mouse(CGEventType::MouseMoved, x, y, left, 0),
        Output::Press { x, y, clicks } => mouse(CGEventType::LeftMouseDown, x, y, left, clicks),
        Output::Drag { x, y } => mouse(CGEventType::LeftMouseDragged, x, y, left, 1),
        Output::Release { x, y, clicks } => mouse(CGEventType::LeftMouseUp, x, y, left, clicks),
        Output::RightClick { x, y } => {
            mouse(CGEventType::RightMouseDown, x, y, right, 1);
            mouse(CGEventType::RightMouseUp, x, y, right, 1);
        }
        Output::Scroll { dx, dy } => {
            post(CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 2, dy, dx, 0));
        }
    }
}

fn post(event: Option<CFRetained<CGEvent>>) {
    CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
}
