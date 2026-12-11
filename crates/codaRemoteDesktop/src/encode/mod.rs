#![allow(non_snake_case, non_upper_case_globals)]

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

pub trait VideoEncoder: Send {
    fn name(&self) -> &str;
    fn isHardware(&self) -> bool;
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn encodeBgra(
        &mut self,
        bgra: &[u8],
        stride: u32,
        timestampUs: u64,
        forceKeyframe: bool,
    ) -> Result<Option<EncodedFrame>, String>;
    fn pollPendingOutput(&mut self) -> Result<Option<EncodedFrame>, String> {
        Ok(None)
    }
    fn requestKeyframe(&mut self);
}

pub fn probeHardwareH264() -> EncoderProbeInfo {
    #[cfg(windows)]
    {
        windows::probeHardwareH264()
    }
    #[cfg(not(windows))]
    {
        EncoderProbeInfo {
            hardwareH264: false,
            encoderName: None,
        }
    }
}

pub fn openH264Encoder(config: EncoderConfig) -> Result<Box<dyn VideoEncoder>, String> {
    #[cfg(windows)]
    {
        windows::openH264Encoder(config)
    }
    #[cfg(not(windows))]
    {
        let _ = config;
        Err("当前平台暂未实现 H.264 硬件编码（Windows RD1b 首发）".to_owned())
    }
}
