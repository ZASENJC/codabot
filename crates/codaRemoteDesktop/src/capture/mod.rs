#![allow(non_snake_case, non_upper_case_globals)]

#[cfg(windows)]
mod windows;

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
    fn backendName(&self) -> &'static str;
    fn nextFrame(&mut self, timeout: Duration) -> Result<CapturePoll, String>;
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
