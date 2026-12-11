use super::*;
use crate::capture::CapturedFrame;
use openh264::{
    OpenH264API, Timestamp,
    encoder::{
        BitRate, Encoder, EncoderConfig as Config, FrameRate, FrameType, Profile, RateControlMode,
        UsageType,
    },
    formats::{BgraSliceU8, YUVBuffer},
};
use std::time::Instant;

pub fn probeHardwareH264() -> EncoderProbeInfo {
    EncoderProbeInfo {
        hardwareH264: false,
        encoderName: Some("OpenH264".into()),
    }
}

pub fn openH264Encoder(config: EncoderConfig) -> Result<Box<dyn VideoEncoder>, String> {
    let (w, h) = (config.width, config.height);
    // OpenH264 支持的最大横屏 / 竖屏尺寸。超宽屏按比例缩小，输入坐标仍使用源矩形。
    let scale = (3840.0 / w.max(h) as f64)
        .min(2160.0 / w.min(h) as f64)
        .min(1.0);
    let width = (w as f64 * scale) as usize & !1;
    let height = (h as f64 * scale) as usize & !1;
    if width < 16 || height < 16 {
        return Err("显示器尺寸超出 OpenH264 支持范围".into());
    }
    let options = Config::new()
        .profile(Profile::Baseline)
        .usage_type(UsageType::ScreenContentRealTime)
        .rate_control_mode(RateControlMode::Bitrate)
        .bitrate(BitRate::from_bps(config.bitrateBps))
        .max_frame_rate(FrameRate::from_hz(config.fps.min(30) as f32))
        .skip_frames(true);
    let encoder = Encoder::with_api_config(OpenH264API::from_source(), options)
        .map_err(|e| format!("OpenH264 初始化失败：{e}"))?;
    Ok(Box::new(SoftwareEncoder {
        encoder,
        width,
        height,
        yuv: YUVBuffer::new(width, height),
        scaled: Vec::new(),
        force: true,
    }))
}

struct SoftwareEncoder {
    encoder: Encoder,
    width: usize,
    height: usize,
    yuv: YUVBuffer,
    scaled: Vec<u8>,
    force: bool,
}

impl VideoEncoder for SoftwareEncoder {
    fn name(&self) -> &str {
        "OpenH264"
    }
    fn isHardware(&self) -> bool {
        false
    }
    fn width(&self) -> u32 {
        self.width as u32
    }
    fn height(&self) -> u32 {
        self.height as u32
    }
    fn requestKeyframe(&mut self) {
        self.force = true;
    }

    fn setBitrate(&mut self, bitrateBps: u32) -> bool {
        use openh264_sys2::{ENCODER_OPTION_BITRATE, SBitrateInfo, SPATIAL_LAYER_ALL};
        let mut rate = SBitrateInfo {
            iLayer: SPATIAL_LAYER_ALL,
            iBitrate: bitrateBps as i32,
        };
        // 仅在首帧成功后调用。OpenH264 的 SetOption 同步读取 SBitrateInfo，不持有指针。
        unsafe {
            self.encoder
                .raw_api()
                .set_option(ENCODER_OPTION_BITRATE, std::ptr::from_mut(&mut rate).cast())
                == 0
        }
    }

    fn encodeFrame(
        &mut self,
        frame: &CapturedFrame,
        timestampUs: u64,
        forceKeyframe: bool,
    ) -> Result<Option<EncodedFrame>, String> {
        let start = Instant::now();
        let (w, h) = (self.width, self.height);
        let stride = frame.stride as usize;
        let pixels = if stride == w * 4 && frame.height as usize == h {
            &frame.bgra
        } else {
            self.scaled.resize(w * h * 4, 0);
            for (y, row) in self.scaled.chunks_exact_mut(w * 4).enumerate() {
                let offset = y * frame.height as usize / h * stride;
                let source = &frame.bgra[offset..offset + stride];
                for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let i = x * frame.width as usize / w * 4;
                    pixel.copy_from_slice(&source[i..i + 4]);
                }
            }
            &self.scaled
        };
        self.yuv.read_bgra8(BgraSliceU8::new(pixels, (w, h)));
        if self.force || forceKeyframe {
            self.encoder.force_intra_frame();
        }
        let output = self
            .encoder
            .encode_at(&self.yuv, Timestamp::from_millis(timestampUs / 1000))
            .map_err(|e| format!("OpenH264 编码失败：{e}"))?;
        if output.frame_type() == FrameType::Skip {
            return Ok(None);
        }
        let isKeyframe = output.frame_type() == FrameType::IDR;
        let data = output.to_vec();
        if data.is_empty() {
            return Err("OpenH264 未输出视频帧".into());
        }
        self.force = false;
        Ok(Some(EncodedFrame {
            data,
            isKeyframe,
            timestampUs,
            encodeDurationUs: start.elapsed().as_micros() as u64,
        }))
    }
}
