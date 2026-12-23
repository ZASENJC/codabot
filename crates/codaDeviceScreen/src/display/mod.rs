//! 虚拟屏的建立、换档与释放，以及其他屏幕布局的记录和还原。只在主线程调用。
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

pub use platform::*;

use crate::mainLoop::waitUntil;
use std::time::Duration;

/// 撤掉没能准备好的屏并等它下线，之后还原布局才有效。
fn discard(display: VirtualDisplay) {
    let id = display.id;
    drop(display);
    waitUntil(Duration::from_secs(5), || !isOnline(id));
}
