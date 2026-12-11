#![allow(non_snake_case, non_upper_case_globals)]

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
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
    #[cfg(windows)]
    pub desktopTexture: Option<::windows::Win32::Graphics::Direct3D11::ID3D11Texture2D>,
    #[cfg(not(target_os = "macos"))]
    pub bgra: Vec<u8>,
    #[cfg(target_os = "macos")]
    pub pixelBuffer: objc2_core_foundation::CFRetained<objc2_core_video::CVPixelBuffer>,
    pub capturedAt: Instant,
    pub seq: u64,
    pub isDxgi: bool,
}

pub enum CapturePoll {
    Frame(CapturedFrame),
    Unchanged,
    ModeChanged { width: u32, height: u32 },
}

pub trait ScreenCapturer {
    #[cfg(windows)]
    fn d3dDevice(&self) -> Option<&::windows::Win32::Graphics::Direct3D11::ID3D11Device> {
        None
    }
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    /// 返回当前采集显示器在系统输入坐标系下的矩形（macOS 使用逻辑点） `(left, top, width, height)`。
    fn desktopRect(&self) -> (i32, i32, u32, u32);
    /// 重新打开采集器时固定原显示器，避免拔插后无意切到另一块屏幕。
    fn displayId(&self) -> Option<String> {
        None
    }
    #[cfg(target_os = "linux")]
    fn portalInput(&self) -> Option<crate::wayland::PortalInput> {
        None
    }
    #[cfg(target_os = "macos")]
    fn setOutputSize(&mut self, width: u32, height: u32) -> Result<(), String>;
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

#[cfg(windows)]
pub(crate) use windows::DesktopReadback;
#[cfg(windows)]
pub use windows::{listDisplays, openCapturer};

#[cfg(windows)]
pub fn probeDisplays() -> Result<Vec<DisplayDescriptor>, String> {
    Ok(listDisplays())
}
#[cfg(target_os = "linux")]
pub use linux::{listDisplays, openCapturer, probeDisplays};
#[cfg(target_os = "macos")]
pub use macos::{listDisplays, openCapturer, probeDisplays};
