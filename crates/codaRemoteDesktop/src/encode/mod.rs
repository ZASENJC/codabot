#![allow(non_snake_case, non_upper_case_globals)]

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod windowsCodecs;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
}

impl VideoCodec {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
        }
    }
}

/// 当前 PT 上查看端接受的最高级别。H.264 保留已有 Baseline 兼容路径。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodecLimit {
    pub(crate) codec: VideoCodec,
    pub(crate) level: u8,
}

impl CodecLimit {
    pub fn allows(&self, codec: VideoCodec, width: u32, height: u32, fps: u32) -> bool {
        if codec != self.codec || width == 0 || height == 0 || fps == 0 {
            return false;
        }
        let pixels = u64::from(width) * u64::from(height);
        let (maxPixels, maxRate) = match codec {
            VideoCodec::H264 => return true,
            VideoCodec::Av1 => {
                // AV1 Annex A：MaxHSize、MaxVSize、MaxPicSize、MaxDisplayRate。
                // 单层实时流每个显示帧只解一张图，显示采样率限制更严格。
                let (maxWidth, maxHeight, size, rate) = match self.level {
                    5 => (5504, 3096, 1_065_024, 31_950_720),
                    8 => (6144, 3456, 2_359_296, 70_778_880),
                    9 => (6144, 3456, 2_359_296, 141_557_760),
                    12 => (8192, 4352, 8_912_896, 267_386_880),
                    13 => (8192, 4352, 8_912_896, 534_773_760),
                    14 => (8192, 4352, 8_912_896, 1_069_547_520),
                    16 => (16384, 8704, 35_651_584, 1_069_547_520),
                    _ => return false,
                };
                if width > maxWidth
                    || height > maxHeight
                    || fps > if self.level == 5 { 150 } else { 300 }
                {
                    return false;
                }
                (size, rate)
            }
            VideoCodec::Hevc => {
                // ITU-T H.265 Annex A：MaxLumaPs、MaxLumaSr，单轴不超过 sqrt(MaxLumaPs * 8)。
                let (size, rate) = match self.level {
                    30 => (36_864, 552_960),
                    60 => (122_880, 3_686_400),
                    63 => (245_760, 7_372_800),
                    90 => (552_960, 16_588_800),
                    93 => (983_040, 33_177_600),
                    120 => (2_228_224, 66_846_720),
                    123 => (2_228_224, 133_693_440),
                    150 => (8_912_896, 267_386_880),
                    153 => (8_912_896, 534_773_760),
                    156 => (8_912_896, 1_069_547_520),
                    180 => (35_651_584, 1_069_547_520),
                    183 => (35_651_584, 2_139_095_040),
                    186 => (35_651_584, 4_278_190_080),
                    _ => return false,
                };
                if u64::from(width.max(height)).pow(2) > size * 8 || fps > 300 {
                    return false;
                }
                (size, rate)
            }
        };
        pixels <= maxPixels && pixels * u64::from(fps) <= maxRate
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl VideoCodec {
    // 检查 forbidden_zero_bit 和 HEVC temporal_id_plus1，至少保留一个字节的负载。
    fn nalKind(self, nal: &[u8]) -> Option<u8> {
        let first = *nal.first()?;
        if first & 0x80 != 0 {
            return None;
        }
        match self {
            Self::H264 if nal.len() >= 2 => {
                let kind = first & 31;
                // 某些驱动忽略请求的 profile。SPS 必须仍是 Baseline 或约束基线。
                if kind == 7
                    && (nal.len() < 5
                        || nal[2] & 15 != 0
                        || !(nal[1] == 0x42 || matches!(nal[1], 0x4d | 0x58) && nal[2] & 0x80 != 0))
                {
                    return None;
                }
                Some(kind)
            }
            Self::Hevc if nal.len() >= 3 && nal[1] & 7 != 0 => {
                let kind = (first >> 1) & 63;
                // 两字节 NAL 头加一字节 SPS 层数信息后为 profile_space / tier / profile_idc。
                if kind == 33 && (nal.len() < 16 || nal[3] != 1) {
                    return None;
                }
                Some(kind)
            }
            _ => None,
        }
    }

    fn isPicture(self, kind: u8) -> bool {
        match self {
            Self::H264 => (1..=5).contains(&kind),
            Self::Hevc => matches!(kind, 0..=9 | 16..=21),
            Self::Av1 => false,
        }
    }

    fn isRandomAccess(self, kind: u8) -> bool {
        match self {
            Self::H264 => kind == 5,
            Self::Hevc => (16..=21).contains(&kind),
            Self::Av1 => false,
        }
    }

    fn parameterIndex(self, kind: u8) -> Option<usize> {
        match (self, kind) {
            (Self::H264, 7..=8) => Some(usize::from(kind - 7)),
            (Self::Hevc, 32..=34) => Some(usize::from(kind - 32)),
            _ => None,
        }
    }

    fn parameterCount(self) -> usize {
        match self {
            Self::H264 => 2,
            Self::Hevc => 3,
            Self::Av1 => 0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct EncoderConfig {
    pub codec: VideoCodec,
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
    /// 整帧始终保留在原生表面，无 CPU 回读、格式转换或再上传。
    fn gpuInput(&self) -> bool {
        false
    }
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
pub use linux::probeHardwareH264;
#[cfg(target_os = "linux")]
pub fn probeHardwareCodecs() -> Vec<VideoCodec> {
    Vec::new()
}
#[cfg(target_os = "linux")]
pub fn openH264Encoder(config: EncoderConfig) -> Result<Box<dyn VideoEncoder>, String> {
    if config.codec != VideoCodec::H264 {
        return Err("OpenH264 仅支持 H.264 编码".into());
    }
    linux::openH264Encoder(config)
}
#[cfg(target_os = "macos")]
pub use macos::{openH264Encoder, probeHardwareCodecs, probeHardwareH264};
#[cfg(windows)]
pub use windows::{openH264Encoder, openSoftwareEncoder, probeHardwareCodecs, probeHardwareH264};
