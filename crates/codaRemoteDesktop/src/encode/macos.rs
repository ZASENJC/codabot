use super::*;
use crate::capture::CapturedFrame;
use block2::RcBlock;
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_media::{
    CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetH264ParameterSetAtIndex,
    CMVideoFormatDescriptionGetHEVCParameterSetAtIndex,
};
use objc2_core_video::{
    kCVImageBufferColorPrimaries_ITU_R_709_2, kCVImageBufferTransferFunction_sRGB,
    kCVImageBufferYCbCrMatrix_ITU_R_709_2,
};
use objc2_video_toolbox::*;
use std::{
    collections::VecDeque,
    ptr::{self, NonNull},
    sync::mpsc,
    time::{Duration, Instant},
};

const h264: u32 = u32::from_be_bytes(*b"avc1");
const hevc: u32 = u32::from_be_bytes(*b"hvc1");

fn hasHardwareEncoder(codecType: u32) -> bool {
    // 只枚举编码器，不在身份核验前启动会话。
    let mut raw = ptr::null();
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
                if codec.and_then(CFNumber::as_i32) == Some(codecType as i32)
                    && hardware.is_some_and(CFBoolean::as_bool)
                {
                    return true;
                }
            }
        }
    }
    false
}

pub fn probeHardwareCodecs() -> Vec<VideoCodec> {
    if hasHardwareEncoder(hevc) {
        vec![VideoCodec::Hevc]
    } else {
        Vec::new()
    }
}

pub fn probeHardwareH264() -> EncoderProbeInfo {
    EncoderProbeInfo {
        hardwareH264: hasHardwareEncoder(h264),
        encoderName: Some("VideoToolbox".into()),
    }
}

struct Submission {
    started: Instant,
    timestampUs: u64,
    key: bool,
    flushed: bool,
    result: mpsc::Receiver<Result<Option<EncodedFrame>, String>>,
}

struct VideoToolbox {
    pending: VecDeque<Submission>,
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

fn updateBurstLimit(session: &VTCompressionSession, bitrateBps: u32) {
    let bytes = CFNumber::new_i64(i64::from(bitrateBps) * 5 / 16);
    let seconds = CFNumber::new_f64(1.0);
    let limits = CFArray::<CFNumber>::from_objects(&[&bytes, &seconds]);
    unsafe {
        let _ = VTSessionSetProperty(
            session,
            kVTCompressionPropertyKey_DataRateLimits,
            Some(&limits),
        );
    }
}

fn create(config: &EncoderConfig, hardware: bool) -> Result<VideoToolbox, String> {
    unsafe {
        let (codec, profile) = match config.codec {
            VideoCodec::H264 => (h264, kVTProfileLevel_H264_Baseline_AutoLevel),
            VideoCodec::Hevc => (hevc, kVTProfileLevel_HEVC_Main_AutoLevel),
            VideoCodec::Av1 => return Err("当前 VideoToolbox 路径不支持 AV1 编码".into()),
        };
        let spec = CFDictionary::from_slices(
            &[kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder],
            &[CFBoolean::new(true)],
        );
        let mut raw = ptr::null_mut();
        let result = VTCompressionSession::create(
            None,
            config.width as i32,
            config.height as i32,
            codec,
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
            pending: VecDeque::with_capacity(2),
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
        set(kVTCompressionPropertyKey_ProfileLevel, profile)?;
        set(
            kVTCompressionPropertyKey_AverageBitRate,
            &CFNumber::new_i64(config.bitrateBps.into()),
        )?;
        set(
            kVTCompressionPropertyKey_ExpectedFrameRate,
            &CFNumber::new_i32(config.fps as i32),
        )?;
        // EnableLowLatencyRateControl 限定 High Profile。保留 WebRTC Baseline，通过
        // 实时模式、禁止重排和限制前瞻降低等待。不同硬件可选属性的支持度不同。
        if config.lowLatency {
            let _ = set(
                kVTCompressionPropertyKey_MaxFrameDelayCount,
                &CFNumber::new_i32(1),
            );
        }
        updateBurstLimit(&encoder.session, config.bitrateBps);
        let _ = set(
            kVTCompressionPropertyKey_ColorPrimaries,
            kCVImageBufferColorPrimaries_ITU_R_709_2,
        );
        let _ = set(
            kVTCompressionPropertyKey_TransferFunction,
            kCVImageBufferTransferFunction_sRGB,
        );
        let _ = set(
            kVTCompressionPropertyKey_YCbCrMatrix,
            kCVImageBufferYCbCrMatrix_ITU_R_709_2,
        );
        if encoder.session.prepare_to_encode_frames() != 0 {
            return Err("VideoToolbox 编码器未就绪".into());
        }
        Ok(encoder)
    }
}

pub fn openH264Encoder(config: EncoderConfig) -> Result<Box<dyn VideoEncoder>, String> {
    let encoder = match create(&config, true) {
        Err(_) if config.codec == VideoCodec::H264 => create(&config, false)?,
        result => result?,
    };
    Ok(Box::new(encoder))
}

// VT 使用长度前缀。WebRTC 需要 Annex-B，每个随机访问帧都携带对应参数集。
fn annexB(sample: &CMSampleBuffer, codec: VideoCodec) -> Option<(Vec<u8>, bool)> {
    const startCode: [u8; 4] = [0, 0, 0, 1];
    unsafe {
        let getParameterSet = match codec {
            VideoCodec::H264 => CMVideoFormatDescriptionGetH264ParameterSetAtIndex,
            VideoCodec::Hevc => CMVideoFormatDescriptionGetHEVCParameterSetAtIndex,
            VideoCodec::Av1 => return None,
        };
        let desc = sample.format_description()?;
        let buffer = sample.data_buffer()?;
        let mut count = 0;
        let mut prefix = 0;
        if getParameterSet(
            &desc,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut count,
            &mut prefix,
        ) != 0
            || !(1..=4).contains(&prefix)
            || !(2..=256).contains(&count)
        {
            return None;
        }
        let mut bytes = vec![0u8; buffer.data_length()];
        if buffer.copy_data_bytes(0, bytes.len(), NonNull::new(bytes.as_mut_ptr().cast())?) != 0 {
            return None;
        }
        let mut input = bytes.as_slice();
        let mut output = Vec::with_capacity(input.len() + 128);
        let mut key = false;
        let mut picture = false;
        while !input.is_empty() {
            let (size, tail) = input.split_at_checked(prefix as usize)?;
            let len = size.iter().fold(0usize, |n, b| (n << 8) | usize::from(*b));
            let (nal, rest) = tail.split_at_checked(len)?;
            input = rest;
            let kind = codec.nalKind(nal)?;
            picture |= codec.isPicture(kind);
            if codec.isRandomAccess(kind) && !key {
                key = true;
                let mut headers = 0;
                for i in 0..count {
                    let mut data = ptr::null();
                    let mut length = 0;
                    if getParameterSet(
                        &desc,
                        i,
                        &mut data,
                        &mut length,
                        ptr::null_mut(),
                        ptr::null_mut(),
                    ) != 0
                        || data.is_null()
                        || length == 0
                        || length > 65535
                    {
                        return None;
                    }
                    let parameter = std::slice::from_raw_parts(data, length);
                    if let Some(index) = codec.parameterIndex(codec.nalKind(parameter)?) {
                        headers |= 1 << index;
                    }
                    output.extend(startCode);
                    output.extend_from_slice(parameter);
                }
                if headers != (1 << codec.parameterCount()) - 1 {
                    return None;
                }
            }
            output.extend(startCode);
            output.extend_from_slice(nal);
        }
        picture.then_some((output, key))
    }
}

impl VideoEncoder for VideoToolbox {
    fn name(&self) -> &str {
        "VideoToolbox"
    }
    fn isHardware(&self) -> bool {
        self.hardware
    }
    fn gpuInput(&self) -> bool {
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
    fn queuedFrames(&self) -> usize {
        self.pending.len()
    }

    fn oldestSubmission(&self) -> Option<Instant> {
        self.pending.front().map(|frame| frame.started)
    }

    fn pollPendingOutput(&mut self) -> Result<Option<EncodedFrame>, String> {
        // 分帧接收，回调即使乱序完成也按提交顺序输出，保留 P 帧参考链。
        let Some(front) = self.pending.front_mut() else {
            return Ok(None);
        };
        let result = match front.result.try_recv() {
            Ok(output) => output,
            Err(mpsc::TryRecvError::Disconnected) => Err("VideoToolbox 回调已断开".into()),
            Err(mpsc::TryRecvError::Empty) => {
                // 静止桌面没有下一帧推动 VT 输出，只在尾帧滞留时要求排空。
                let flushAfter = Duration::from_millis(if front.key { 8 } else { 40 });
                if !front.flushed && front.started.elapsed() >= flushAfter {
                    front.flushed = true;
                    let status = unsafe {
                        self.session
                            .complete_frames(CMTime::new(front.timestampUs as i64, 1_000_000))
                    };
                    if status != 0 {
                        self.pending.pop_front();
                        return Err(format!("VideoToolbox 排空尾帧失败（{status}）"));
                    }
                    return Ok(None);
                }
                if front.started.elapsed() < Duration::from_secs(1) {
                    return Ok(None);
                }
                Err("VideoToolbox 编码超时".into())
            }
        };
        let key = front.key;
        self.pending.pop_front();
        let output = result?;
        if key && !output.as_ref().is_some_and(|frame| frame.isKeyframe) {
            return Err("VideoToolbox 未输出请求的关键帧".into());
        }
        Ok(output)
    }

    fn setBitrate(&mut self, bitrateBps: u32) -> bool {
        let rate = CFNumber::new_i64(bitrateBps.into());
        let status = unsafe {
            VTSessionSetProperty(
                &self.session,
                kVTCompressionPropertyKey_AverageBitRate,
                Some(&rate),
            )
        };
        if status != 0 {
            return false;
        }
        updateBurstLimit(&self.session, bitrateBps);
        self.config.bitrateBps = bitrateBps;
        true
    }

    fn encodeFrame(
        &mut self,
        frame: &CapturedFrame,
        timestampUs: u64,
        forceKeyframe: bool,
    ) -> Result<Option<EncodedFrame>, String> {
        let started = Instant::now();
        let codec = self.config.codec;
        let (tx, rx) = mpsc::sync_channel(1);
        let handler = RcBlock::new(
            move |status: i32, flags: VTEncodeInfoFlags, sample: *mut CMSampleBuffer| {
                let result = if status != 0 {
                    Err(format!("VideoToolbox 编码失败（{status}）"))
                } else if flags.contains(VTEncodeInfoFlags::FrameDropped) {
                    Ok(None)
                } else {
                    unsafe { sample.as_ref() }
                        .and_then(|sample| annexB(sample, codec))
                        .map(|(data, isKeyframe)| {
                            Some(EncodedFrame {
                                data,
                                isKeyframe,
                                timestampUs,
                                encodeDurationUs: started.elapsed().as_micros() as u64,
                            })
                        })
                        .ok_or_else(|| format!("VideoToolbox 未返回有效 {} 视频帧", codec.asStr()))
                };
                let _ = tx.try_send(result);
            },
        );
        let key = forceKeyframe || self.force;
        unsafe {
            let options = key.then(|| {
                CFDictionary::from_slices(
                    &[kVTEncodeFrameOptionKey_ForceKeyFrame],
                    &[CFBoolean::new(true)],
                )
            });
            let status = self.session.encode_frame_with_output_handler(
                &frame.pixelBuffer,
                CMTime::new(timestampUs as i64, 1_000_000),
                CMTime::new(1, self.config.fps as i32),
                options.as_ref().map(|options| options.cast_unchecked()),
                ptr::null_mut(),
                RcBlock::as_ptr(&handler),
            );
            if status != 0 {
                return Err(format!("VideoToolbox 提交视频帧失败（{status}）"));
            }
        }
        self.force = false;
        self.pending.push_back(Submission {
            started,
            timestampUs,
            key,
            flushed: false,
            result: rx,
        });
        Ok(None)
    }
}
