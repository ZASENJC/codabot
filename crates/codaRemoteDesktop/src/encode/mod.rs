#![allow(non_snake_case, non_upper_case_globals)]

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrateBps: u32,
    pub lowLatency: bool,
}

#[derive(Clone, Debug)]
pub struct EncodedFrame {
    pub data: Vec<u8>,
    pub isKeyframe: bool,
    pub encodeDurationUs: u64,
    pub timestampUs: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncoderProbeInfo {
    pub hardwareH264: bool,
    pub encoderName: Option<String>,
}

pub trait VideoEncoder {
    fn name(&self) -> &str;
    fn isHardware(&self) -> bool;
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    /// 只在采集线程修改运行中的编码器。驱动不支持时保留现有会话并继续调节帧率。
    fn setBitrate(&mut self, bitrateBps: u32) -> bool;
    fn encodeFrame(
        &mut self,
        frame: &crate::capture::CapturedFrame,
        timestampUs: u64,
        forceKeyframe: bool,
    ) -> Result<Option<EncodedFrame>, String>;
    /// 异步提交后仍在等待回调的帧数，采集线程据此限制在途帧并持续收取尾帧。
    fn queuedFrames(&self) -> usize {
        0
    }
    #[cfg(target_os = "macos")]
    fn oldestSubmission(&self) -> Option<std::time::Instant>;
    fn pollPendingOutput(&mut self) -> Result<Option<EncodedFrame>, String> {
        Ok(None)
    }
    fn requestKeyframe(&mut self);
}

#[cfg(target_os = "linux")]
pub use linux::{openH264Encoder, probeHardwareH264};
#[cfg(target_os = "macos")]
pub use macos::{openH264Encoder, probeHardwareH264};
#[cfg(windows)]
pub use windows::{openH264Encoder, probeHardwareH264};
