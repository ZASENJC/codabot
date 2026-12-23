//! 主线程事件循环。虚拟屏与会话状态只在主线程上操作。
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

pub use platform::{post, run};
use std::time::{Duration, Instant};

/// 等待条件成立，期间继续处理系统事件，否则收不到屏幕变化。
pub fn waitUntil(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if done() {
            return true;
        }
        if start.elapsed() >= limit {
            return false;
        }
        platform::pump(Duration::from_millis(50));
    }
}
