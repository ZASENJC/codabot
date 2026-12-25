//! 列出、移动和还原其他应用的窗口。
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

pub use platform::*;
use crate::protocol::Rect;
use serde::{Deserialize, Serialize};

/// 窗口被移动前的样子，写盘后用于还原。
#[derive(Clone, Serialize, Deserialize)]
pub struct Original {
    pub pid: i32,
    pub window: u32,
    pub frame: Rect,
    pub fullscreen: bool,
    pub minimized: bool,
}
