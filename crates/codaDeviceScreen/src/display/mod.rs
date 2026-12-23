//! 虚拟屏的建立、换档与释放，以及其他屏幕布局的记录和还原。只在主线程调用。
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;

pub use platform::*;
