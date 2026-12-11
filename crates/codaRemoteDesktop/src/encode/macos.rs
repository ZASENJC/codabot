use super::*;
use crate::capture::CapturedFrame;
use block2::RcBlock;
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_media::{
    CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetH264ParameterSetAtIndex,
};
use objc2_video_toolbox::*;
use std::{
    ptr::{self, NonNull},
    sync::mpsc,
    time::{Duration, Instant},
};

const h264: u32 = u32::from_be_bytes(*b"avc1");

pub fn probeHardwareH264() -> EncoderProbeInfo {
    // 只枚举编码器，不在身份核验前启动会话。
    let mut raw = ptr::null();
    let mut hardwareH264 = false;
    unsafe {
        if VTCopyVideoEncoderList(None, NonNull::from(&mut raw)) == 0
            && let Some(ptr) = NonNull::new(raw.cast_mut())
        {
            let encoders = CFRetained::<CFArray>::from_raw(ptr);
            for i in 0..encoders.count() {
                let Some(dict) = encoders.value_at_index(i).cast::<CFDictionary>().as_ref() else {
                    continue;
                };
                let codec = dict
                    .value(ptr::from_ref(kVTVideoEncoderList_CodecType).cast())
                    .cast::<CFNumber>()
                    .as_ref();
                let hardware = dict
                    .value(ptr::from_ref(kVTVideoEncoderList_IsHardwareAccelerated).cast())
                    .cast::<CFBoolean>()
                    .as_ref();
                if codec.and_then(CFNumber::as_i32) == Some(h264 as i32)
                    && hardware.is_some_and(CFBoolean::as_bool)
                {
                    hardwareH264 = true;
                    break;
                }
            }
        }
    }
    EncoderProbeInfo {
        hardwareH264,
        encoderName: Some("VideoToolbox".into()),
    }
}

struct VideoToolbox {
    session: CFRetained<VTCompressionSession>,
    config: EncoderConfig,
    hardware: bool,
    force: bool,
}

impl Drop for VideoToolbox {
    fn drop(&mut self) {
        unsafe {
            self.session.invalidate();
        }
    }
}

fn create(config: &EncoderConfig, hardware: bool) -> Result<VideoToolbox, String> {
    unsafe {
        let spec = CFDictionary::from_slices(
            &[kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder],
            &[CFBoolean::new(true)],
        );
        let mut raw = ptr::null_mut();
        let result = VTCompressionSession::create(
            None,
            config.width as i32,
            config.height as i32,
            h264,
            hardware.then(|| spec.cast_unchecked()),
            None,
            None,
            None,
            ptr::null_mut(),
            NonNull::from(&mut raw),
        );
        if result != 0 {
            return Err(format!("VideoToolbox 初始化失败（{result}）"));
        }
        let session = CFRetained::from_raw(NonNull::new(raw).ok_or("未创建 VideoToolbox 会话")?);
        let encoder = VideoToolbox {
            session,
            config: config.clone(),
            hardware,
            force: true,
        };
        let set = |key: &CFString, value: &CFType| -> Result<(), String> {
            let code = VTSessionSetProperty(&encoder.session, key, Some(value));
            if code != 0 {
                return Err(format!("VideoToolbox 编码参数设置失败（{code}）"));
            }
            Ok(())
        };
        set(kVTCompressionPropertyKey_RealTime, CFBoolean::new(true))?;
        set(
            kVTCompressionPropertyKey_AllowFrameReordering,
            CFBoolean::new(false),
        )?;
        set(
            kVTCompressionPropertyKey_ProfileLevel,
            kVTProfileLevel_H264_Baseline_AutoLevel,
        )?;
        set(
            kVTCompressionPropertyKey_AverageBitRate,
            &CFNumber::new_i64(config.bitrateBps.into()),
        )?;
        set(
            kVTCompressionPropertyKey_ExpectedFrameRate,
            &CFNumber::new_i32(config.fps as i32),
        )?;
        if encoder.session.prepare_to_encode_frames() != 0 {
            return Err("VideoToolbox 编码器未就绪".into());
        }
        Ok(encoder)
    }
}

pub fn openH264Encoder(config: EncoderConfig) -> Result<Box<dyn VideoEncoder>, String> {
    Ok(Box::new(
        create(&config, true).or_else(|_| create(&config, false))?,
    ))
}

// VT 输出长度前缀的 AVCC，WebRTC 使用 Annex-B。每个 IDR 都附带该帧对应的参数集。
fn annexB(sample: &CMSampleBuffer) -> Option<(Vec<u8>, bool)> {
    const startCode: [u8; 4] = [0, 0, 0, 1];
    unsafe {
        let desc = sample.format_description()?;
        let buffer = sample.data_buffer()?;
        let mut count = 0;
        let mut prefix = 0;
        if CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
            &desc,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut count,
            &mut prefix,
        ) != 0
            || !(1..=4).contains(&prefix)
            || count < 2
        {
            return None;
        }
        let mut bytes = vec![0u8; buffer.data_length()];
        if buffer.copy_data_bytes(0, bytes.len(), NonNull::new(bytes.as_mut_ptr().cast())?) != 0 {
            return None;
        }
        let mut input = bytes.as_slice();
        let mut output = Vec::with_capacity(input.len() + 128);
        let mut idr = false;
        while !input.is_empty() {
            let (size, tail) = input.split_at_checked(prefix as usize)?;
            let len = size.iter().fold(0usize, |n, b| (n << 8) | usize::from(*b));
            let (nal, rest) = tail.split_at_checked(len)?;
            input = rest;
            if nal.first()? & 31 == 5 && !idr {
                idr = true;
                for i in 0..count {
                    let mut data = ptr::null();
                    let mut length = 0;
                    if CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                        &desc,
                        i,
                        &mut data,
                        &mut length,
                        ptr::null_mut(),
                        ptr::null_mut(),
                    ) != 0
                        || data.is_null()
                    {
                        return None;
                    }
                    output.extend(startCode);
                    output.extend_from_slice(std::slice::from_raw_parts(data, length));
                }
            }
            output.extend(startCode);
            output.extend_from_slice(nal);
        }
        (!output.is_empty()).then_some((output, idr))
    }
}

impl VideoEncoder for VideoToolbox {
    fn name(&self) -> &str {
        "VideoToolbox"
    }
    fn isHardware(&self) -> bool {
        self.hardware
    }
    fn width(&self) -> u32 {
        self.config.width
    }
    fn height(&self) -> u32 {
        self.config.height
    }
    fn requestKeyframe(&mut self) {
        self.force = true;
    }
    fn encodeFrame(
        &mut self,
        frame: &CapturedFrame,
        timestampUs: u64,
        forceKeyframe: bool,
    ) -> Result<Option<EncodedFrame>, String> {
        let started = Instant::now();
        let (tx, rx) = mpsc::sync_channel(1);
        let handler = RcBlock::new(
            move |status: i32, _flags: VTEncodeInfoFlags, sample: *mut CMSampleBuffer| {
                let result = if status == 0 {
                    unsafe { sample.as_ref() }.and_then(annexB)
                } else {
                    None
                };
                let _ = tx.try_send(result);
            },
        );
        let key = forceKeyframe || self.force;
        unsafe {
            let options = CFDictionary::from_slices(
                &[kVTEncodeFrameOptionKey_ForceKeyFrame],
                &[CFBoolean::new(true)],
            );
            let pts = CMTime::new(timestampUs as i64, 1_000_000);
            let status = self.session.encode_frame_with_output_handler(
                &frame.pixelBuffer,
                pts,
                CMTime::new(1, self.config.fps as i32),
                key.then(|| options.cast_unchecked()),
                ptr::null_mut(),
                RcBlock::as_ptr(&handler),
            );
            if status != 0 || self.session.complete_frames(pts) != 0 {
                return Err("VideoToolbox 提交视频帧失败".into());
            }
        }
        let (data, isKeyframe) = rx
            .recv_timeout(Duration::from_secs(1))
            .map_err(|_| "VideoToolbox 编码超时")?
            .ok_or("VideoToolbox 未返回有效 H.264 视频帧")?;
        self.force = false;
        Ok(Some(EncodedFrame {
            data,
            isKeyframe,
            encodeDurationUs: started.elapsed().as_micros() as u64,
            timestampUs,
        }))
    }
}
