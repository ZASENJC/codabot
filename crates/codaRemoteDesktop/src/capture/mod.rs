#![allow(non_snake_case, non_upper_case_globals)]

#[cfg(windows)]
mod windows;

use crate::cursor::CursorSnapshot;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayDescriptor {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub primary: bool,
    pub adapterLuid: u64,
    pub outputIndex: u32,
}

pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub bgra: Vec<u8>,
    pub capturedAt: Instant,
    pub seq: u64,
    pub isDxgi: bool,
}

pub enum CapturePoll {
    Frame(CapturedFrame),
    Unchanged,
    ModeChanged { width: u32, height: u32 },
}

pub trait ScreenCapturer: Send {
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    /// 返回当前采集显示器在 Windows 虚拟桌面坐标系下的物理像素矩形 `(left, top, width, height)`。
    fn desktopRect(&self) -> (i32, i32, u32, u32);
    fn backendName(&self) -> &'static str;
    fn nextFrame(&mut self, timeout: Duration) -> Result<CapturePoll, String>;
    /// 切换光标分离；与当前值相同时不做任何事。切换后下一次 nextFrame 必须产出一帧（即使桌面未变），
    /// 并清空「上次已上报的光标状态」，使 takeCursorUpdate 立即返回当前状态。
    fn setCursorSeparated(&mut self, separated: bool);
    /// 仅在分离模式下、且光标状态与上次返回值不同（按 CursorSnapshot::sameAs 判断）时返回 Some。
    fn takeCursorUpdate(&mut self) -> Option<CursorSnapshot>;
}

pub fn initProcessDpiAwareness() {
    #[cfg(windows)]
    {
        windows::initProcessDpiAwareness();
    }
}

pub fn listDisplays() -> Vec<DisplayDescriptor> {
    #[cfg(windows)]
    {
        windows::listDisplays()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

pub fn openCapturer(displayId: Option<&str>) -> Result<Box<dyn ScreenCapturer>, String> {
    #[cfg(windows)]
    {
        windows::openCapturer(displayId)
    }
    #[cfg(not(windows))]
    {
        let _ = displayId;
        Err("当前平台暂未实现被控端桌面采集（Windows RD1b 首发）".to_owned())
    }
}
