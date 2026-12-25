#[path = "quit.rs"]
mod quit;

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
use std::time::{Duration, Instant};

/// 在主线程上依次执行。
pub fn post(work: impl FnOnce() + Send + 'static) {
    DispatchQueue::main().exec_async(work);
}

/// 运行系统事件循环，直到进程退出。屏幕和应用列表的变化都由它派发。
pub fn run() {
    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let _delegate = quit::install(&app, mtm);
        app.run();
    }
}

/// 处理系统事件一小段时间。
pub fn pump(duration: Duration) {
    let start = Instant::now();
    CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, duration.as_secs_f64(), false);
    // 没有事件源时运行循环会立即返回，避免空转。
    std::thread::sleep(duration.saturating_sub(start.elapsed()));
}
