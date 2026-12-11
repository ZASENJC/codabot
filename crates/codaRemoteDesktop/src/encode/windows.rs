#![allow(non_snake_case, non_upper_case_globals)]

use super::{EncodedFrame, EncoderConfig, EncoderProbeInfo, VideoEncoder};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::{ManuallyDrop, size_of};
use std::thread::ThreadId;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{E_NOTIMPL, HMODULE, LUID, RPC_E_CHANGED_MODE};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, IDXGIAdapter1,
    IDXGIFactory1,
};
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncCommonMaxBitRate, CODECAPI_AVEncCommonMeanBitRate,
    CODECAPI_AVEncCommonQualityVsSpeed, CODECAPI_AVEncCommonRateControlMode,
    CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize, CODECAPI_AVEncNumWorkerThreads,
    CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode, ICodecAPI, IMF2DBuffer,
    IMFActivate, IMFAttributes, IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaEventGenerator,
    IMFMediaType, IMFSample, IMFTransform, MEError, METransformHaveOutput, METransformNeedInput,
    MF_E_NO_EVENTS_AVAILABLE, MF_E_NOTACCEPTING, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_EVENT_FLAG_NO_WAIT, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE,
    MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK,
    MF_VERSION, MFCreateAttributes, MFCreateDXGIDeviceManager, MFCreateDXGISurfaceBuffer,
    MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Video, MFSTARTUP_NOSOCKET,
    MFSampleExtension_CleanPoint, MFShutdown, MFStartup, MFT_CATEGORY_VIDEO_ENCODER,
    MFT_ENUM_ADAPTER_LUID, MFT_ENUM_FLAG, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_FRIENDLY_NAME_Attribute,
    MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
    MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO, MFTEnum2, MFVideoFormat_H264,
    MFVideoFormat_NV12, MFVideoInterlace_Progressive, eAVEncCommonRateControlMode_LowDelayVBR,
    eAVEncH264VProfile_Base,
};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Variant::{VT_BOOL, VT_UI4};
use windows::core::{GUID, HRESULT, Interface};

const nv12TexturePoolSize: usize = 6;
const asyncNeedInputFirstTimeout: Duration = Duration::from_millis(500);
const asyncNeedInputTimeout: Duration = Duration::from_millis(200);
const asyncOutputFirstTimeout: Duration = Duration::from_millis(500);
const asyncOutputKeyframeTimeout: Duration = Duration::from_millis(150);
const asyncOutputTimeout: Duration = Duration::from_millis(50);
const asyncEventPollSleep: Duration = Duration::from_micros(400);
const asyncMaxEventsPerStep: u32 = 64;

// ============================================================================
// COM / Media Foundation 生命周期与内存释放守卫
// ============================================================================

struct MfRuntimeGuard {
    comInitialized: bool,
    initThreadId: ThreadId,
    mfStarted: bool,
}

impl MfRuntimeGuard {
    fn init() -> Result<Self, String> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let comInitialized = if hr.is_ok() {
                true
            } else if hr == RPC_E_CHANGED_MODE {
                false
            } else {
                return Err(format!("CoInitializeEx 失败：{hr:?}"));
            };

            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                if comInitialized {
                    CoUninitialize();
                }
                return Err(format!("MFStartup 失败：{e}"));
            }

            Ok(Self {
                comInitialized,
                initThreadId: std::thread::current().id(),
                mfStarted: true,
            })
        }
    }
}

impl Drop for MfRuntimeGuard {
    fn drop(&mut self) {
        unsafe {
            if self.mfStarted {
                let _ = MFShutdown();
                self.mfStarted = false;
            }
            if self.comInitialized && std::thread::current().id() == self.initThreadId {
                CoUninitialize();
                self.comInitialized = false;
            }
        }
    }
}

struct CoTaskMemGuard(*mut c_void);

impl Drop for CoTaskMemGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CoTaskMemFree(Some(self.0));
            }
        }
    }
}

struct OutputBufferGuard {
    buf: MFT_OUTPUT_DATA_BUFFER,
}

impl OutputBufferGuard {
    fn new(streamId: u32, sample: Option<IMFSample>) -> Self {
        Self {
            buf: MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: streamId,
                pSample: ManuallyDrop::new(sample),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            },
        }
    }

    fn takeSample(&mut self) -> Option<IMFSample> {
        self.buf.pSample.take()
    }
}

impl Drop for OutputBufferGuard {
    fn drop(&mut self) {
        // Option::take 取出并置为 None，安全释放 COM 对象且绝不重复释放
        let _ = self.buf.pSample.take();
        let _ = self.buf.pEvents.take();
    }
}

struct BufferLockGuard<'a> {
    buffer: &'a IMFMediaBuffer,
}

impl Drop for BufferLockGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.buffer.Unlock();
        }
    }
}

// ============================================================================
// 标准 Win32 VARIANT ABI 与 ICodecAPI::SetValue 直接调用
// （不依赖 windows crate 的 Win32_System_Ole feature）
// ============================================================================

#[repr(C)]
#[derive(Clone, Copy)]
union RawVariantData {
    ulVal: u32,
    boolVal: i16,
    llVal: i64,
    record: [*mut c_void; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawVariant {
    vt: u16,
    wReserved1: u16,
    wReserved2: u16,
    wReserved3: u16,
    data: RawVariantData,
}

impl RawVariant {
    fn fromBool(v: bool) -> Self {
        Self {
            vt: VT_BOOL.0,
            wReserved1: 0,
            wReserved2: 0,
            wReserved3: 0,
            data: RawVariantData {
                boolVal: if v { -1i16 } else { 0i16 },
            },
        }
    }

    fn fromU32(v: u32) -> Self {
        Self {
            vt: VT_UI4.0,
            wReserved1: 0,
            wReserved2: 0,
            wReserved3: 0,
            data: RawVariantData { ulVal: v },
        }
    }
}

unsafe fn codecApiSetValue(
    codecApi: &ICodecAPI,
    api: *const GUID,
    value: &RawVariant,
) -> windows::core::Result<()> {
    type SetValueFn =
        unsafe extern "system" fn(*mut c_void, *const GUID, *const RawVariant) -> HRESULT;
    let raw = codecApi.as_raw();
    unsafe {
        let vtbl = *(raw as *const *const usize);
        // ICodecAPI vtable 偏移：IUnknown(0..3), IsSupported(3), IsModifiable(4),
        // GetParameterRange(5), GetParameterValues(6), GetDefaultValue(7), GetValue(8), SetValue(9)
        let setValue: SetValueFn = std::mem::transmute(*vtbl.add(9));
        setValue(raw, api, value as *const RawVariant).ok()
    }
}

fn computeEffectiveBitrateBps(
    width: u32,
    height: u32,
    requestedBps: u32,
    isHardware: bool,
) -> u32 {
    let pixels = u64::from(width) * u64::from(height);
    let cap = if isHardware {
        pixels.saturating_mul(4).clamp(1_500_000, 12_000_000) as u32
    } else {
        pixels.saturating_mul(3).clamp(1_200_000, 5_000_000) as u32
    };
    requestedBps.min(cap).max(200_000)
}

fn configureLowLatencyCodecApi(
    codecApi: &ICodecAPI,
    isHardware: bool,
    fps: u32,
    bitrateBps: u32,
    lowLatency: bool,
) {
    unsafe {
        let lowLatVal = RawVariant::fromBool(lowLatency);
        let _ = codecApiSetValue(codecApi, &CODECAPI_AVLowLatencyMode, &lowLatVal);

        if lowLatency {
            let rateMode = RawVariant::fromU32(eAVEncCommonRateControlMode_LowDelayVBR.0 as u32);
            let _ = codecApiSetValue(codecApi, &CODECAPI_AVEncCommonRateControlMode, &rateMode);

            let qvs = RawVariant::fromU32(if isHardware { 25u32 } else { 0u32 });
            let _ = codecApiSetValue(codecApi, &CODECAPI_AVEncCommonQualityVsSpeed, &qvs);
        }

        if !isHardware {
            let threads = std::thread::available_parallelism()
                .map(|n| n.get().clamp(2, 8) as u32)
                .unwrap_or(4);
            let threadsVal = RawVariant::fromU32(threads);
            let _ = codecApiSetValue(codecApi, &CODECAPI_AVEncNumWorkerThreads, &threadsVal);
        }

        let bitrateVal = RawVariant::fromU32(bitrateBps);
        let _ = codecApiSetValue(codecApi, &CODECAPI_AVEncCommonMeanBitRate, &bitrateVal);

        let maxBitrateVal = RawVariant::fromU32(bitrateBps.saturating_mul(3) / 2);
        let _ = codecApiSetValue(codecApi, &CODECAPI_AVEncCommonMaxBitRate, &maxBitrateVal);

        let zeroBFrames = RawVariant::fromU32(0u32);
        let _ = codecApiSetValue(
            codecApi,
            &CODECAPI_AVEncMPVDefaultBPictureCount,
            &zeroBFrames,
        );

        let gopVal = RawVariant::fromU32(fps.saturating_mul(4).max(60));
        let _ = codecApiSetValue(codecApi, &CODECAPI_AVEncMPVGOPSize, &gopVal);
    }
}

// ============================================================================
// 辅助函数：媒体类型、MFT 枚举、D3D11 设备与 NV12 转换
// ============================================================================

fn packU32Pair(high: u32, low: u32) -> u64 {
    ((high as u64) << 32) | (low as u64)
}

fn readFriendlyName(activate: &IMFActivate, fallback: &str) -> String {
    unsafe {
        let Ok(len) = activate.GetStringLength(&MFT_FRIENDLY_NAME_Attribute) else {
            return fallback.to_owned();
        };
        if len == 0 {
            return fallback.to_owned();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        if activate
            .GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buf, None)
            .is_err()
        {
            return fallback.to_owned();
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let name = String::from_utf16_lossy(&buf[..end]).trim().to_owned();
        if name.is_empty() {
            fallback.to_owned()
        } else {
            name
        }
    }
}

fn enumMftActivates(
    flags: MFT_ENUM_FLAG,
    adapterLuid: Option<LUID>,
) -> Result<Vec<IMFActivate>, String> {
    unsafe {
        let attrs = if let Some(luid) = adapterLuid {
            let mut attrsOpt: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrsOpt, 1)
                .map_err(|e| format!("MFCreateAttributes 失败：{e}"))?;
            let attrs = attrsOpt.ok_or_else(|| "MFCreateAttributes 返回空对象".to_owned())?;
            let luidBytes = std::slice::from_raw_parts(
                (&luid as *const LUID).cast::<u8>(),
                size_of::<LUID>(),
            );
            attrs
                .SetBlob(&MFT_ENUM_ADAPTER_LUID, luidBytes)
                .map_err(|e| format!("设置 MFT_ENUM_ADAPTER_LUID 失败：{e}"))?;
            Some(attrs)
        } else {
            None
        };

        let outputType = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_H264,
        };

        let mut ppActivate: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count: u32 = 0;
        MFTEnum2(
            MFT_CATEGORY_VIDEO_ENCODER,
            flags,
            None,
            Some(&outputType),
            attrs.as_ref(),
            &mut ppActivate,
            &mut count,
        )
        .map_err(|e| format!("MFTEnum2 失败：{e}"))?;

        let _memGuard = CoTaskMemGuard(ppActivate.cast::<c_void>());
        let mut activates = Vec::with_capacity(count as usize);
        if !ppActivate.is_null() {
            for i in 0..count as usize {
                if let Some(act) = (*ppActivate.add(i)).take() {
                    activates.push(act);
                }
            }
        }
        Ok(activates)
    }
}

fn createD3d11VideoDevice(
    adapter: &IDXGIAdapter1,
) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let featureLevels = [
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    ];
    let flagCandidates = [
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    ];

    unsafe {
        let mut lastErr = String::new();
        for flags in flagCandidates {
            let mut deviceOpt: Option<ID3D11Device> = None;
            let mut contextOpt: Option<ID3D11DeviceContext> = None;
            match D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                flags,
                Some(&featureLevels),
                D3D11_SDK_VERSION,
                Some(&mut deviceOpt),
                None,
                Some(&mut contextOpt),
            ) {
                Ok(()) => {
                    if let (Some(device), Some(context)) = (deviceOpt, contextOpt) {
                        if let Ok(mt) = device.cast::<ID3D11Multithread>() {
                            let _ = mt.SetMultithreadProtected(true);
                        }
                        return Ok((device, context));
                    }
                }
                Err(e) => {
                    lastErr = format!("{e}");
                }
            }
        }
        Err(format!("创建 D3D11 视频设备失败：{lastErr}"))
    }
}

fn createNv12TexturePool(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<Vec<ID3D11Texture2D>, String> {
    let bindCandidates = [D3D11_BIND_SHADER_RESOURCE.0 as u32, 0u32];
    unsafe {
        let mut lastErr = String::new();
        for bindFlags in bindCandidates {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: bindFlags,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };

            let mut pool = Vec::with_capacity(nv12TexturePoolSize);
            let mut ok = true;
            for _ in 0..nv12TexturePoolSize {
                let mut texOpt: Option<ID3D11Texture2D> = None;
                match device.CreateTexture2D(&desc, None, Some(&mut texOpt)) {
                    Ok(()) => {
                        if let Some(tex) = texOpt {
                            pool.push(tex);
                        } else {
                            ok = false;
                            break;
                        }
                    }
                    Err(e) => {
                        lastErr = format!("{e}");
                        ok = false;
                        break;
                    }
                }
            }
            if ok && pool.len() == nv12TexturePoolSize {
                return Ok(pool);
            }
        }
        Err(format!("创建 NV12 D3D11 纹理失败：{lastErr}"))
    }
}

fn buildH264OutputType(
    width: u32,
    height: u32,
    fps: u32,
    bitrateBps: u32,
    profile: u32,
) -> Result<IMFMediaType, String> {
    unsafe {
        let mediaType = MFCreateMediaType().map_err(|e| format!("创建输出媒体类型失败：{e}"))?;
        mediaType
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|e| format!("设置输出主类型失败：{e}"))?;
        mediaType
            .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
            .map_err(|e| format!("设置输出子类型 H.264 失败：{e}"))?;
        mediaType
            .SetUINT32(&MF_MT_AVG_BITRATE, bitrateBps)
            .map_err(|e| format!("设置输出码率失败：{e}"))?;
        mediaType
            .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            .map_err(|e| format!("设置逐行扫描模式失败：{e}"))?;
        mediaType
            .SetUINT64(&MF_MT_FRAME_SIZE, packU32Pair(width, height))
            .map_err(|e| format!("设置输出分辨率失败：{e}"))?;
        mediaType
            .SetUINT64(&MF_MT_FRAME_RATE, packU32Pair(fps, 1))
            .map_err(|e| format!("设置输出帧率失败：{e}"))?;
        mediaType
            .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, packU32Pair(1, 1))
            .map_err(|e| format!("设置像素宽高比失败：{e}"))?;
        let _ = mediaType.SetUINT32(&MF_MT_MPEG2_PROFILE, profile);
        Ok(mediaType)
    }
}

fn buildNv12InputType(width: u32, height: u32, fps: u32) -> Result<IMFMediaType, String> {
    unsafe {
        let mediaType = MFCreateMediaType().map_err(|e| format!("创建输入媒体类型失败：{e}"))?;
        mediaType
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|e| format!("设置输入主类型失败：{e}"))?;
        mediaType
            .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
            .map_err(|e| format!("设置输入子类型 NV12 失败：{e}"))?;
        mediaType
            .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            .map_err(|e| format!("设置输入扫描模式失败：{e}"))?;
        mediaType
            .SetUINT64(&MF_MT_FRAME_SIZE, packU32Pair(width, height))
            .map_err(|e| format!("设置输入分辨率失败：{e}"))?;
        mediaType
            .SetUINT64(&MF_MT_FRAME_RATE, packU32Pair(fps, 1))
            .map_err(|e| format!("设置输入帧率失败：{e}"))?;
        mediaType
            .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, packU32Pair(1, 1))
            .map_err(|e| format!("设置输入像素宽高比失败：{e}"))?;
        Ok(mediaType)
    }
}

fn configureNv12InputType(
    transform: &IMFTransform,
    inputStreamId: u32,
    width: u32,
    height: u32,
    fps: u32,
) -> Result<(), String> {
    let directType = buildNv12InputType(width, height, fps)?;
    unsafe {
        if transform.SetInputType(inputStreamId, &directType, 0).is_ok() {
            return Ok(());
        }

        // 部分 MFT 要求基于 GetInputAvailableType 枚举出的 NV12 类型二次配置
        let mut typeIdx: u32 = 0;
        while let Ok(candidate) = transform.GetInputAvailableType(inputStreamId, typeIdx) {
            if let Ok(subtype) = candidate.GetGUID(&MF_MT_SUBTYPE)
                && subtype == MFVideoFormat_NV12
            {
                let _ = candidate.SetUINT64(&MF_MT_FRAME_SIZE, packU32Pair(width, height));
                let _ = candidate.SetUINT64(&MF_MT_FRAME_RATE, packU32Pair(fps, 1));
                let _ = candidate
                    .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32);
                let _ = candidate.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, packU32Pair(1, 1));
                if transform.SetInputType(inputStreamId, &candidate, 0).is_ok() {
                    return Ok(());
                }
            }
            typeIdx += 1;
        }
    }
    Err("编码器不接受 NV12 输入格式".to_owned())
}

fn convertBgraToNv12(
    bgra: &[u8],
    stride: usize,
    width: usize,
    height: usize,
    nv12Out: &mut [u8],
) -> Result<(), String> {
    let minRowBytes = width * 4;
    if stride < minRowBytes {
        return Err(format!(
            "输入帧步长 {stride} 小于编码宽度所需最小字节数 {minRowBytes}"
        ));
    }
    let requiredBytes = (height - 1) * stride + minRowBytes;
    if bgra.len() < requiredBytes {
        return Err(format!(
            "输入帧缓冲长度 {} 小于所需字节数 {requiredBytes}",
            bgra.len()
        ));
    }

    let yPlaneSize = width * height;
    let totalSize = yPlaneSize + (yPlaneSize / 2);
    if nv12Out.len() < totalSize {
        return Err(format!(
            "NV12 输出缓冲长度 {} 小于所需字节数 {totalSize}",
            nv12Out.len()
        ));
    }

    let (yPlane, uvRest) = nv12Out.split_at_mut(yPlaneSize);
    let uvPlane = &mut uvRest[..(yPlaneSize / 2)];
    let evenWidth = width & !1;
    let evenHeight = height & !1;

    for rowPair in 0..(evenHeight / 2) {
        let y0 = rowPair * 2;
        let y1 = y0 + 1;
        let srcRow0 = &bgra[y0 * stride..y0 * stride + evenWidth * 4];
        let srcRow1 = &bgra[y1 * stride..y1 * stride + evenWidth * 4];
        let (yOut0, yOut1) = yPlane[y0 * width..(y1 + 1) * width].split_at_mut(width);
        let uvOut = &mut uvPlane[rowPair * width..(rowPair + 1) * width];

        for (((p0, p1), (yo0, yo1)), uv) in srcRow0
            .as_chunks::<8>()
            .0
            .iter()
            .zip(srcRow1.as_chunks::<8>().0.iter())
            .zip(
                yOut0[..evenWidth]
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(yOut1[..evenWidth].as_chunks_mut::<2>().0.iter_mut()),
            )
            .zip(uvOut[..evenWidth].as_chunks_mut::<2>().0.iter_mut())
        {
            let (b00, g00, r00) = (p0[0] as i32, p0[1] as i32, p0[2] as i32);
            let (b01, g01, r01) = (p0[4] as i32, p0[5] as i32, p0[6] as i32);
            let (b10, g10, r10) = (p1[0] as i32, p1[1] as i32, p1[2] as i32);
            let (b11, g11, r11) = (p1[4] as i32, p1[5] as i32, p1[6] as i32);

            // BT.601 studio range 整数转换（结果恒在 16..=240，免分支 clamp 以助向量化）。
            yo0[0] = (((66 * r00 + 129 * g00 + 25 * b00 + 128) >> 8) + 16) as u8;
            yo0[1] = (((66 * r01 + 129 * g01 + 25 * b01 + 128) >> 8) + 16) as u8;
            yo1[0] = (((66 * r10 + 129 * g10 + 25 * b10 + 128) >> 8) + 16) as u8;
            yo1[1] = (((66 * r11 + 129 * g11 + 25 * b11 + 128) >> 8) + 16) as u8;

            let rAvg = (r00 + r01 + r10 + r11 + 2) >> 2;
            let gAvg = (g00 + g01 + g10 + g11 + 2) >> 2;
            let bAvg = (b00 + b01 + b10 + b11 + 2) >> 2;

            uv[0] = (((-38 * rAvg - 74 * gAvg + 112 * bAvg + 128) >> 8) + 128) as u8;
            uv[1] = (((112 * rAvg - 94 * gAvg - 18 * bAvg + 128) >> 8) + 128) as u8;
        }
    }

    Ok(())
}

// ============================================================================
// Annex-B NAL 解析与 SPS / PPS 缓存（兼容 3 字节与 4 字节起始码）
// ============================================================================

struct ParsedAnnexB {
    hasSps: bool,
    hasPps: bool,
    hasIdr: bool,
}

fn findNextStartCode(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let len = data.len();
    let mut i = from;
    while i + 2 < len {
        if data[i] == 0 && data[i + 1] == 0 {
            if i + 3 < len && data[i + 2] == 0 && data[i + 3] == 1 {
                return Some((i, i + 4));
            }
            if data[i + 2] == 1 {
                return Some((i, i + 3));
            }
        }
        i += 1;
    }
    None
}

fn inspectAndCacheAnnexB(
    data: &[u8],
    cachedSps: &mut Vec<u8>,
    cachedPps: &mut Vec<u8>,
) -> ParsedAnnexB {
    let mut info = ParsedAnnexB {
        hasSps: false,
        hasPps: false,
        hasIdr: false,
    };

    let Some(mut current) = findNextStartCode(data, 0) else {
        return info;
    };

    loop {
        let (_, payloadStart) = current;
        let next = findNextStartCode(data, payloadStart);
        let nalEnd = next.map(|(scPos, _)| scPos).unwrap_or(data.len());

        if payloadStart < nalEnd {
            let nalType = data[payloadStart] & 0x1F;
            match nalType {
                7 => {
                    info.hasSps = true;
                    cachedSps.clear();
                    cachedSps.extend_from_slice(&[0, 0, 0, 1]);
                    cachedSps.extend_from_slice(&data[payloadStart..nalEnd]);
                }
                8 => {
                    info.hasPps = true;
                    cachedPps.clear();
                    cachedPps.extend_from_slice(&[0, 0, 0, 1]);
                    cachedPps.extend_from_slice(&data[payloadStart..nalEnd]);
                }
                5 => {
                    info.hasIdr = true;
                }
                _ => {}
            }
        }

        match next {
            Some(n) => current = n,
            None => break,
        }
    }

    info
}

fn finalizeAnnexBOutput(
    rawData: Vec<u8>,
    cleanPoint: bool,
    cachedSps: &mut Vec<u8>,
    cachedPps: &mut Vec<u8>,
) -> (Vec<u8>, bool) {
    let parsed = inspectAndCacheAnnexB(&rawData, cachedSps, cachedPps);
    let isKeyframe = parsed.hasIdr || (cleanPoint && parsed.hasSps && parsed.hasPps);

    if parsed.hasIdr && !(parsed.hasSps && parsed.hasPps) {
        let needSps = !parsed.hasSps && !cachedSps.is_empty();
        let needPps = !parsed.hasPps && !cachedPps.is_empty();
        if needSps || needPps {
            let extraLen = (if needSps { cachedSps.len() } else { 0 })
                + (if needPps { cachedPps.len() } else { 0 });
            let mut patched = Vec::with_capacity(extraLen + rawData.len());
            if needSps {
                patched.extend_from_slice(cachedSps);
            }
            if needPps {
                patched.extend_from_slice(cachedPps);
            }
            patched.extend_from_slice(&rawData);
            return (patched, true);
        }
    }

    (rawData, isKeyframe)
}

// ============================================================================
// Media Foundation H.264 编码器实现
// ============================================================================

enum OutputPoll {
    Frame(EncodedFrame),
    StreamChange,
    NeedMoreInput,
    Empty,
}

struct MfH264Encoder {
    name: String,
    isHardware: bool,
    isAsync: bool,
    width: u32,
    height: u32,
    frameDurationHns: i64,
    inputStreamId: u32,
    outputStreamId: u32,
    outputProvidesSamples: bool,
    outputMinBufferSize: u32,
    pendingNeedInput: u32,
    pendingKeyframe: bool,
    encodedFrames: u64,
    inFlightFrames: usize,
    nv12Buf: Vec<u8>,
    nv12TextureSlot: usize,
    reusableOutputBuffer: Option<IMFMediaBuffer>,
    reusableOutputCapacity: u32,
    cachedSps: Vec<u8>,
    cachedPps: Vec<u8>,
    pendingOutputs: VecDeque<EncodedFrame>,
    // 以下 COM 字段采用 Option，在 Drop 中按严格依赖逆序释放，最后释放 mfGuard
    eventGen: Option<IMFMediaEventGenerator>,
    codecApi: Option<ICodecAPI>,
    transform: Option<IMFTransform>,
    activate: Option<IMFActivate>,
    d3dManager: Option<IMFDXGIDeviceManager>,
    nv12Textures: Vec<ID3D11Texture2D>,
    d3dContext: Option<ID3D11DeviceContext>,
    d3dDevice: Option<ID3D11Device>,
    mfGuard: Option<MfRuntimeGuard>,
}

impl Drop for MfH264Encoder {
    fn drop(&mut self) {
        if let Some(transform) = self.transform.as_ref() {
            unsafe {
                let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                let _ = transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            }
        }
        self.eventGen.take();
        self.codecApi.take();
        self.transform.take();
        if let Some(activate) = self.activate.take() {
            unsafe {
                let _ = activate.ShutdownObject();
            }
        }
        self.reusableOutputBuffer.take();
        self.d3dManager.take();
        self.nv12Textures.clear();
        self.d3dContext.take();
        self.d3dDevice.take();
        self.mfGuard.take();
    }
}

impl MfH264Encoder {
    fn createFromActivate(
        activate: IMFActivate,
        friendlyName: String,
        isHardware: bool,
        config: &EncoderConfig,
        d3dPair: Option<(ID3D11Device, ID3D11DeviceContext)>,
        mfGuard: MfRuntimeGuard,
    ) -> Result<Self, (String, MfRuntimeGuard)> {
        let width = (config.width & !1).max(64);
        let height = (config.height & !1).max(64);
        let fps = config.fps.clamp(1, 120);
        let bitrateBps = computeEffectiveBitrateBps(width, height, config.bitrateBps, isHardware);
        let frameDurationHns = (10_000_000i64 / fps as i64).max(1);

        let result = Self::tryActivateInner(
            &activate,
            isHardware,
            width,
            height,
            fps,
            bitrateBps,
            config.lowLatency,
            d3dPair,
        );

        match result {
            Ok(inner) => {
                let needNv12Scratch = inner.d3dManager.is_some() && !inner.nv12Textures.is_empty();
                let nv12Len = if needNv12Scratch {
                    (width as usize) * (height as usize) * 3 / 2
                } else {
                    0
                };
                Ok(Self {
                    name: friendlyName,
                    isHardware,
                    isAsync: inner.isAsync,
                    width,
                    height,
                    frameDurationHns,
                    inputStreamId: inner.inputStreamId,
                    outputStreamId: inner.outputStreamId,
                    outputProvidesSamples: inner.outputProvidesSamples,
                    outputMinBufferSize: inner.outputMinBufferSize,
                    pendingNeedInput: 0,
                    pendingKeyframe: true,
                    encodedFrames: 0,
                    inFlightFrames: 0,
                    nv12Buf: vec![0u8; nv12Len],
                    nv12TextureSlot: 0,
                    reusableOutputBuffer: None,
                    reusableOutputCapacity: 0,
                    cachedSps: Vec::new(),
                    cachedPps: Vec::new(),
                    pendingOutputs: VecDeque::new(),
                    eventGen: inner.eventGen,
                    codecApi: inner.codecApi,
                    transform: Some(inner.transform),
                    activate: Some(activate),
                    d3dManager: inner.d3dManager,
                    nv12Textures: inner.nv12Textures,
                    d3dContext: inner.d3dContext,
                    d3dDevice: inner.d3dDevice,
                    mfGuard: Some(mfGuard),
                })
            }
            Err(err) => {
                unsafe {
                    let _ = activate.ShutdownObject();
                }
                Err((err, mfGuard))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tryActivateInner(
        activate: &IMFActivate,
        isHardware: bool,
        width: u32,
        height: u32,
        fps: u32,
        bitrateBps: u32,
        lowLatency: bool,
        d3dPair: Option<(ID3D11Device, ID3D11DeviceContext)>,
    ) -> Result<ActivatedMft, String> {
        unsafe {
            let transform: IMFTransform = activate
                .ActivateObject()
                .map_err(|e| format!("ActivateObject 失败：{e}"))?;

            let mut isAsync = false;
            if let Ok(attrs) = transform.GetAttributes()
                && attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0
            {
                attrs
                    .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                    .map_err(|e| format!("解锁异步 MFT 失败：{e}"))?;
                isAsync = true;
            }

            let mut d3dDevice: Option<ID3D11Device> = None;
            let mut d3dContext: Option<ID3D11DeviceContext> = None;
            let mut d3dManager: Option<IMFDXGIDeviceManager> = None;
            let mut nv12Textures: Vec<ID3D11Texture2D> = Vec::new();

            if isHardware && let Some((dev, ctx)) = d3dPair {
                // 严格先成功创建 NV12 纹理池与 DXGI 设备管理器，最后再向 MFT 绑定 D3D 管理器，
                // 避免纹理池创建失败时 MFT 已进入 D3D 状态却回退 CPU 内存缓冲的不一致。
                if let Ok(pool) = createNv12TexturePool(&dev, width, height) {
                    let mut resetToken: u32 = 0;
                    let mut mgrOpt: Option<IMFDXGIDeviceManager> = None;
                    if MFCreateDXGIDeviceManager(&mut resetToken, &mut mgrOpt).is_ok()
                        && let Some(mgr) = mgrOpt
                        && mgr.ResetDevice(&dev, resetToken).is_ok()
                        && transform
                            .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr.as_raw() as usize)
                            .is_ok()
                    {
                        nv12Textures = pool;
                        d3dManager = Some(mgr);
                        d3dDevice = Some(dev);
                        d3dContext = Some(ctx);
                    }
                }
            }

            let codecApi = transform.cast::<ICodecAPI>().ok();
            if let Some(ref api) = codecApi {
                configureLowLatencyCodecApi(api, isHardware, fps, bitrateBps, lowLatency);
            }

            let mut inIds = [0u32; 1];
            let mut outIds = [0u32; 1];
            let (inputStreamId, outputStreamId) =
                match transform.GetStreamIDs(&mut inIds, &mut outIds) {
                    Ok(()) => (inIds[0], outIds[0]),
                    Err(e) if e.code() == E_NOTIMPL => (0, 0),
                    Err(_) => (0, 0),
                };

            // 与 SDP 一致；只支持 Main 的 MFT 交由外层切换下一个硬编或软件编码器。
            let baseOut = buildH264OutputType(
                width, height, fps, bitrateBps, eAVEncH264VProfile_Base.0 as u32,
            )?;
            transform
                .SetOutputType(outputStreamId, &baseOut, 0)
                .map_err(|e| format!("设置 H.264 Baseline 输出类型失败：{e}"))?;

            configureNv12InputType(&transform, inputStreamId, width, height, fps)?;

            // 部分驱动在完成媒体类型协商后才接受 CodecAPI 参数，再补设一次
            if let Some(ref api) = codecApi {
                configureLowLatencyCodecApi(api, isHardware, fps, bitrateBps, lowLatency);
            }

            let outInfo = transform
                .GetOutputStreamInfo(outputStreamId)
                .map_err(|e| format!("获取输出流信息失败：{e}"))?;
            let provideMask = (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0
                | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32;
            let outputProvidesSamples = (outInfo.dwFlags & provideMask) != 0;
            let outputMinBufferSize = outInfo.cbSize;

            let eventGen = if isAsync {
                Some(
                    transform
                        .cast::<IMFMediaEventGenerator>()
                        .map_err(|e| format!("获取异步 MFT 事件生成器失败：{e}"))?,
                )
            } else {
                None
            };

            let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);

            Ok(ActivatedMft {
                transform,
                eventGen,
                codecApi,
                isAsync,
                inputStreamId,
                outputStreamId,
                outputProvidesSamples,
                outputMinBufferSize,
                d3dManager,
                nv12Textures,
                d3dContext,
                d3dDevice,
            })
        }
    }

    fn buildInputSample(&mut self, bgra: &[u8], stride: u32, timestampUs: u64) -> Result<IMFSample, String> {
        let buffer = self.buildInputMediaBufferFromBgra(bgra, stride as usize)?;
        unsafe {
            let sample = MFCreateSample().map_err(|e| format!("MFCreateSample 失败：{e}"))?;
            sample
                .AddBuffer(&buffer)
                .map_err(|e| format!("输入样本附加缓冲失败：{e}"))?;

            let sampleTimeHns = (timestampUs.min((i64::MAX / 10) as u64) as i64) * 10;
            let _ = sample.SetSampleTime(sampleTimeHns);
            let _ = sample.SetSampleDuration(self.frameDurationHns);
            Ok(sample)
        }
    }

    fn buildInputMediaBufferFromBgra(
        &mut self,
        bgra: &[u8],
        stride: usize,
    ) -> Result<IMFMediaBuffer, String> {
        let widthUsz = self.width as usize;
        let heightUsz = self.height as usize;
        let nv12Bytes = widthUsz * heightUsz * 3 / 2;

        unsafe {
            if self.d3dManager.is_some()
                && !self.nv12Textures.is_empty()
                && self.inFlightFrames < self.nv12Textures.len()
                && let Some(ctx) = self.d3dContext.as_ref()
            {
                if self.nv12Buf.len() < nv12Bytes {
                    self.nv12Buf.resize(nv12Bytes, 0);
                }
                convertBgraToNv12(bgra, stride, widthUsz, heightUsz, &mut self.nv12Buf)?;

                let slot = self.nv12TextureSlot % self.nv12Textures.len();
                self.nv12TextureSlot = self.nv12TextureSlot.wrapping_add(1);
                let texture = &self.nv12Textures[slot];

                ctx.UpdateSubresource(
                    texture,
                    0,
                    None,
                    self.nv12Buf.as_ptr().cast::<c_void>(),
                    self.width,
                    nv12Bytes as u32,
                );

                if let Ok(dxgiBuffer) =
                    MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, texture, 0, false)
                {
                    let contiguousLen = dxgiBuffer
                        .cast::<IMF2DBuffer>()
                        .ok()
                        .and_then(|b2d| b2d.GetContiguousLength().ok())
                        .unwrap_or(nv12Bytes as u32);
                    let _ = dxgiBuffer.SetCurrentLength(contiguousLen);
                    return Ok(dxgiBuffer);
                }
            }

            let lenU32 = nv12Bytes as u32;
            let memBuffer = MFCreateMemoryBuffer(lenU32)
                .map_err(|e| format!("MFCreateMemoryBuffer 失败：{e}"))?;
            let mut dstPtr: *mut u8 = std::ptr::null_mut();
            let mut maxLen: u32 = 0;
            memBuffer
                .Lock(&mut dstPtr, Some(&mut maxLen), None)
                .map_err(|e| format!("锁定输入内存缓冲失败：{e}"))?;
            {
                let _lockGuard = BufferLockGuard { buffer: &memBuffer };
                if dstPtr.is_null() || (maxLen as usize) < nv12Bytes {
                    return Err("输入内存缓冲锁定指针或容量异常".to_owned());
                }
                let dstSlice = std::slice::from_raw_parts_mut(dstPtr, nv12Bytes);
                convertBgraToNv12(bgra, stride, widthUsz, heightUsz, dstSlice)?;
            }
            memBuffer
                .SetCurrentLength(lenU32)
                .map_err(|e| format!("设置输入内存缓冲长度失败：{e}"))?;
            Ok(memBuffer)
        }
    }

    fn applyKeyframeIfRequested(&mut self, forceKeyframe: bool) {
        if !(forceKeyframe || self.pendingKeyframe) {
            return;
        }
        self.pendingKeyframe = false;
        if let Some(ref api) = self.codecApi {
            unsafe {
                let one = RawVariant::fromU32(1u32);
                let _ = codecApiSetValue(api, &CODECAPI_AVEncVideoForceKeyFrame, &one);
            }
        }
    }

    fn processOneOutput(
        &mut self,
        fallbackTimestampUs: u64,
        encodeStart: Instant,
    ) -> Result<OutputPoll, String> {
        let transform = self
            .transform
            .as_ref()
            .ok_or_else(|| "编码器已关闭".to_owned())?
            .clone();

        unsafe {
            let preAllocSample = if self.outputProvidesSamples {
                None
            } else {
                let sample = MFCreateSample().map_err(|e| format!("创建输出样本失败：{e}"))?;
                let minSize = self.outputMinBufferSize.max(256 * 1024);
                let buf = if let Some(ref cached) = self.reusableOutputBuffer
                    && self.reusableOutputCapacity >= minSize
                {
                    let _ = cached.SetCurrentLength(0);
                    cached.clone()
                } else {
                    let created = MFCreateMemoryBuffer(minSize)
                        .map_err(|e| format!("创建输出缓冲失败：{e}"))?;
                    self.reusableOutputBuffer = Some(created.clone());
                    self.reusableOutputCapacity = minSize;
                    created
                };
                sample
                    .AddBuffer(&buf)
                    .map_err(|e| format!("绑定输出缓冲失败：{e}"))?;
                Some(sample)
            };

            let mut outGuard = OutputBufferGuard::new(self.outputStreamId, preAllocSample);
            let mut status: u32 = 0;

            match transform.ProcessOutput(0, std::slice::from_mut(&mut outGuard.buf), &mut status) {
                Ok(()) => {
                    let Some(sample) = outGuard.takeSample() else {
                        return Ok(OutputPoll::Empty);
                    };
                    let cleanPoint = sample
                        .GetUINT32(&MFSampleExtension_CleanPoint)
                        .unwrap_or(0)
                        != 0;
                    let timestampUs = sample
                        .GetSampleTime()
                        .ok()
                        .filter(|&t| t >= 0)
                        .map(|t| (t / 10) as u64)
                        .unwrap_or(fallbackTimestampUs);

                    let contiguous = sample
                        .ConvertToContiguousBuffer()
                        .map_err(|e| format!("读取编码输出缓冲失败：{e}"))?;
                    let mut ptr: *mut u8 = std::ptr::null_mut();
                    let mut curLen: u32 = 0;
                    contiguous
                        .Lock(&mut ptr, None, Some(&mut curLen))
                        .map_err(|e| format!("锁定编码输出缓冲失败：{e}"))?;
                    let rawData = {
                        let _lockGuard = BufferLockGuard {
                            buffer: &contiguous,
                        };
                        if ptr.is_null() || curLen == 0 {
                            Vec::new()
                        } else {
                            std::slice::from_raw_parts(ptr, curLen as usize).to_vec()
                        }
                    };

                    if rawData.is_empty() {
                        return Ok(OutputPoll::Empty);
                    }

                    let (data, isKeyframe) = finalizeAnnexBOutput(
                        rawData,
                        cleanPoint,
                        &mut self.cachedSps,
                        &mut self.cachedPps,
                    );
                    self.encodedFrames += 1;
                    self.inFlightFrames = self.inFlightFrames.saturating_sub(1);

                    Ok(OutputPoll::Frame(EncodedFrame {
                        data,
                        isKeyframe,
                        encodeDurationUs: encodeStart.elapsed().as_micros() as u64,
                        timestampUs,
                    }))
                }
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    // 关键：收到 STREAM_CHANGE 时必须重新设置输出类型并刷新流信息，
                    // 然后退出本次 METransformHaveOutput 处理，等待下一次事件
                    let newOutType = transform
                        .GetOutputAvailableType(self.outputStreamId, 0)
                        .map_err(|err| format!("流变更后获取输出类型失败：{err}"))?;
                    transform
                        .SetOutputType(self.outputStreamId, &newOutType, 0)
                        .map_err(|err| format!("流变更后设置输出类型失败：{err}"))?;
                    if let Ok(info) = transform.GetOutputStreamInfo(self.outputStreamId) {
                        let provideMask = (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0
                            | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0)
                            as u32;
                        self.outputProvidesSamples = (info.dwFlags & provideMask) != 0;
                        self.outputMinBufferSize = info.cbSize;
                    }
                    Ok(OutputPoll::StreamChange)
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                    Ok(OutputPoll::NeedMoreInput)
                }
                Err(e) => Err(format!("ProcessOutput 失败：{e}")),
            }
        }
    }

    fn encodeAsync(
        &mut self,
        sample: &IMFSample,
        timestampUs: u64,
        forceKeyframe: bool,
        encodeStart: Instant,
    ) -> Result<Option<EncodedFrame>, String> {
        let eventGen = self
            .eventGen
            .as_ref()
            .ok_or_else(|| "异步编码器缺少事件生成器".to_owned())?
            .clone();
        let transform = self
            .transform
            .as_ref()
            .ok_or_else(|| "编码器已关闭".to_owned())?
            .clone();

        let needInputType = METransformNeedInput.0 as u32;
        let haveOutputType = METransformHaveOutput.0 as u32;
        let errorType = MEError.0 as u32;

        // 1. 以非阻塞轮询等待异步 MFT 发出 METransformNeedInput，受有限截止时间约束避免驱动卡死或退出死锁
        let needInputWait = if self.encodedFrames == 0 {
            asyncNeedInputFirstTimeout
        } else {
            asyncNeedInputTimeout
        };
        let needInputDeadline = Instant::now() + needInputWait;
        let mut needInputEvents: u32 = 0;

        while self.pendingNeedInput == 0 {
            if needInputEvents >= asyncMaxEventsPerStep {
                return Err("等待异步编码器 METransformNeedInput 超过最大事件次数".to_owned());
            }
            let ev = unsafe { eventGen.GetEvent(MF_EVENT_FLAG_NO_WAIT) };
            match ev {
                Ok(event) => {
                    needInputEvents += 1;
                    let evType = unsafe {
                        event
                            .GetType()
                            .map_err(|e| format!("读取 MFT 事件类型失败：{e}"))?
                    };
                    if evType == needInputType {
                        self.pendingNeedInput += 1;
                    } else if evType == haveOutputType {
                        match self.processOneOutput(timestampUs, encodeStart)? {
                            OutputPoll::Frame(frame) => self.pendingOutputs.push_back(frame),
                            OutputPoll::StreamChange
                            | OutputPoll::NeedMoreInput
                            | OutputPoll::Empty => {
                                // STREAM_CHANGE 后立即退出本次事件处理，等待下一次事件
                            }
                        }
                    } else if evType == errorType {
                        let status = unsafe { event.GetStatus().unwrap_or(HRESULT(0)) };
                        return Err(format!("异步 MFT 报告错误事件：{status:?}"));
                    }
                }
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => {
                    if Instant::now() >= needInputDeadline {
                        return Err("等待异步编码器 METransformNeedInput 超时".to_owned());
                    }
                    std::thread::sleep(asyncEventPollSleep);
                }
                Err(e) => return Err(format!("读取异步 MFT 事件失败：{e}")),
            }
        }

        // 2. 喂入当前帧
        let wantKeyframe = forceKeyframe || self.pendingKeyframe;
        self.applyKeyframeIfRequested(forceKeyframe);
        unsafe {
            transform
                .ProcessInput(self.inputStreamId, sample, 0)
                .map_err(|e| format!("异步 ProcessInput 失败：{e}"))?;
        }
        self.pendingNeedInput = self.pendingNeedInput.saturating_sub(1);
        self.inFlightFrames = self.inFlightFrames.saturating_add(1);

        if let Some(frame) = self.pendingOutputs.pop_front() {
            return Ok(Some(frame));
        }

        // 3. 以非阻塞轮询等待编码输出，严格受有限截止时间约束避免无限阻塞
        let outputWait = if self.encodedFrames == 0 {
            asyncOutputFirstTimeout
        } else if wantKeyframe {
            asyncOutputKeyframeTimeout
        } else {
            asyncOutputTimeout
        };
        let outputDeadline = Instant::now() + outputWait;
        let mut sawNeedInputAfterFeed = false;
        let mut outputEvents: u32 = 0;

        loop {
            if outputEvents >= asyncMaxEventsPerStep {
                return Err("等待异步编码器输出超过最大事件次数".to_owned());
            }
            let ev = unsafe { eventGen.GetEvent(MF_EVENT_FLAG_NO_WAIT) };
            match ev {
                Ok(event) => {
                    outputEvents += 1;
                    let evType = unsafe {
                        event
                            .GetType()
                            .map_err(|e| format!("读取 MFT 事件类型失败：{e}"))?
                    };
                    if evType == haveOutputType {
                        match self.processOneOutput(timestampUs, encodeStart)? {
                            OutputPoll::Frame(frame) => return Ok(Some(frame)),
                            OutputPoll::StreamChange
                            | OutputPoll::NeedMoreInput
                            | OutputPoll::Empty => {
                                // STREAM_CHANGE 严禁在同一次事件里立刻重复 ProcessOutput
                                continue;
                            }
                        }
                    } else if evType == needInputType {
                        self.pendingNeedInput += 1;
                        sawNeedInputAfterFeed = true;
                    } else if evType == errorType {
                        let status = unsafe { event.GetStatus().unwrap_or(HRESULT(0)) };
                        return Err(format!("异步 MFT 报告错误事件：{status:?}"));
                    }
                }
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => {
                    if Instant::now() >= outputDeadline {
                        if wantKeyframe {
                            self.pendingKeyframe = true;
                        }
                        if !sawNeedInputAfterFeed && (self.encodedFrames == 0 || wantKeyframe) {
                            return Err("等待异步编码器输出超时".to_owned());
                        }
                        return Ok(None);
                    }
                    std::thread::sleep(asyncEventPollSleep);
                }
                Err(e) => return Err(format!("读取异步 MFT 输出事件失败：{e}")),
            }
        }
    }

    fn encodeSync(
        &mut self,
        sample: &IMFSample,
        timestampUs: u64,
        forceKeyframe: bool,
        encodeStart: Instant,
    ) -> Result<Option<EncodedFrame>, String> {
        let transform = self
            .transform
            .as_ref()
            .ok_or_else(|| "编码器已关闭".to_owned())?
            .clone();

        self.applyKeyframeIfRequested(forceKeyframe);

        let inputRes = unsafe { transform.ProcessInput(self.inputStreamId, sample, 0) };
        if let Err(e) = inputRes {
            if e.code() == MF_E_NOTACCEPTING {
                for _ in 0..4 {
                    match self.processOneOutput(timestampUs, encodeStart)? {
                        OutputPoll::Frame(frame) => {
                            self.pendingOutputs.push_back(frame);
                            break;
                        }
                        OutputPoll::StreamChange => continue,
                        OutputPoll::NeedMoreInput | OutputPoll::Empty => break,
                    }
                }
                unsafe {
                    transform
                        .ProcessInput(self.inputStreamId, sample, 0)
                        .map_err(|err| format!("同步 ProcessInput 失败：{err}"))?;
                }
            } else {
                return Err(format!("同步 ProcessInput 失败：{e}"));
            }
        }
        self.inFlightFrames = self.inFlightFrames.saturating_add(1);

        if let Some(frame) = self.pendingOutputs.pop_front() {
            return Ok(Some(frame));
        }

        for _ in 0..4 {
            match self.processOneOutput(timestampUs, encodeStart)? {
                OutputPoll::Frame(frame) => return Ok(Some(frame)),
                OutputPoll::StreamChange => continue,
                OutputPoll::NeedMoreInput | OutputPoll::Empty => return Ok(None),
            }
        }

        Ok(None)
    }
}

struct ActivatedMft {
    transform: IMFTransform,
    eventGen: Option<IMFMediaEventGenerator>,
    codecApi: Option<ICodecAPI>,
    isAsync: bool,
    inputStreamId: u32,
    outputStreamId: u32,
    outputProvidesSamples: bool,
    outputMinBufferSize: u32,
    d3dManager: Option<IMFDXGIDeviceManager>,
    nv12Textures: Vec<ID3D11Texture2D>,
    d3dContext: Option<ID3D11DeviceContext>,
    d3dDevice: Option<ID3D11Device>,
}

impl VideoEncoder for MfH264Encoder {
    fn name(&self) -> &str {
        &self.name
    }

    fn isHardware(&self) -> bool {
        self.isHardware
    }

    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn setBitrate(&mut self, bitrateBps: u32) -> bool {
        let Some(api) = self.codecApi.as_ref() else { return false };
        let rate = computeEffectiveBitrateBps(self.width, self.height, bitrateBps, self.isHardware);
        let mean = RawVariant::fromU32(rate);
        let peak = RawVariant::fromU32(rate.saturating_mul(3) / 2);
        unsafe {
            if codecApiSetValue(api, &CODECAPI_AVEncCommonMeanBitRate, &mean).is_err() {
                return false;
            }
            let _ = codecApiSetValue(api, &CODECAPI_AVEncCommonMaxBitRate, &peak);
        }
        true
    }

    fn encodeFrame(
        &mut self,
        frame: &crate::capture::CapturedFrame,
        timestampUs: u64,
        forceKeyframe: bool,
    ) -> Result<Option<EncodedFrame>, String> {
        let encodeStart = Instant::now();
        let sample = self.buildInputSample(&frame.bgra, frame.stride, timestampUs)?;
        if self.isAsync {
            self.encodeAsync(&sample, timestampUs, forceKeyframe, encodeStart)
        } else {
            self.encodeSync(&sample, timestampUs, forceKeyframe, encodeStart)
        }
    }

    fn pollPendingOutput(&mut self) -> Result<Option<EncodedFrame>, String> {
        if let Some(frame) = self.pendingOutputs.pop_front() {
            return Ok(Some(frame));
        }
        if self.isAsync {
            let Some(eventGen) = self.eventGen.as_ref().cloned() else {
                return Ok(None);
            };
            let needInputType = METransformNeedInput.0 as u32;
            let haveOutputType = METransformHaveOutput.0 as u32;
            let errorType = MEError.0 as u32;
            let now = Instant::now();
            for _ in 0..8 {
                match unsafe { eventGen.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                    Ok(event) => {
                        let evType = unsafe {
                            event
                                .GetType()
                                .map_err(|e| format!("读取 MFT 事件类型失败：{e}"))?
                        };
                        if evType == haveOutputType {
                            if let OutputPoll::Frame(frame) = self.processOneOutput(0, now)? {
                                return Ok(Some(frame));
                            }
                        } else if evType == needInputType {
                            self.pendingNeedInput += 1;
                        } else if evType == errorType {
                            let status = unsafe { event.GetStatus().unwrap_or(HRESULT(0)) };
                            return Err(format!("异步 MFT 报告错误事件：{status:?}"));
                        }
                    }
                    Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                    Err(e) => return Err(format!("读取异步 MFT 输出事件失败：{e}")),
                }
            }
            return Ok(None);
        }
        if self.inFlightFrames == 0 {
            return Ok(None);
        }
        let now = Instant::now();
        for _ in 0..4 {
            match self.processOneOutput(0, now)? {
                OutputPoll::Frame(frame) => return Ok(Some(frame)),
                OutputPoll::StreamChange => continue,
                OutputPoll::NeedMoreInput | OutputPoll::Empty => return Ok(None),
            }
        }
        Ok(None)
    }

    fn requestKeyframe(&mut self) {
        self.pendingKeyframe = true;
    }
}

// ============================================================================
// 硬件与软件 H.264 编码器打开与能力探测入口
// ============================================================================

fn tryOpenHardwareEncoder(
    config: &EncoderConfig,
    mut mfGuard: MfRuntimeGuard,
) -> Result<MfH264Encoder, (String, MfRuntimeGuard)> {
    let factory = match unsafe { CreateDXGIFactory1::<IDXGIFactory1>() } {
        Ok(f) => f,
        Err(e) => return Err((format!("创建 DXGI Factory 失败：{e}"), mfGuard)),
    };

    let hwFlags = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER;
    let mut lastErr = String::from("未找到可用的硬件 H.264 MFT");
    let mut adapterIdx: u32 = 0;

    loop {
        let adapter = match unsafe { factory.EnumAdapters1(adapterIdx) } {
            Ok(a) => a,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(_) => break,
        };
        adapterIdx += 1;

        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0 {
            continue;
        }

        let Ok(activates) = enumMftActivates(hwFlags, Some(desc.AdapterLuid)) else {
            continue;
        };
        if activates.is_empty() {
            continue;
        }

        for activate in activates {
            let friendlyName = readFriendlyName(&activate, "Hardware H.264 Encoder MFT");
            let d3dPair = createD3d11VideoDevice(&adapter).ok();

            match MfH264Encoder::createFromActivate(
                activate,
                friendlyName,
                true,
                config,
                d3dPair,
                mfGuard,
            ) {
                Ok(encoder) => return Ok(encoder),
                Err((err, returnedGuard)) => {
                    // 双显卡机器上部分 MFT 激活可能报 0x8000FFFF，继续尝试下一个
                    lastErr = err;
                    mfGuard = returnedGuard;
                }
            }
        }
    }

    Err((lastErr, mfGuard))
}

fn tryOpenSoftwareEncoder(
    config: &EncoderConfig,
    mut mfGuard: MfRuntimeGuard,
) -> Result<MfH264Encoder, (String, MfRuntimeGuard)> {
    let swFlags = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER;
    let activates = match enumMftActivates(swFlags, None) {
        Ok(list) => list,
        Err(e) => return Err((e, mfGuard)),
    };

    let mut lastErr = String::from("未找到可用的同步软件 H.264 MFT");
    for activate in activates {
        let friendlyName = readFriendlyName(&activate, "Microsoft H264 Video Encoder MFT");
        match MfH264Encoder::createFromActivate(
            activate,
            friendlyName,
            false,
            config,
            None,
            mfGuard,
        ) {
            Ok(encoder) => return Ok(encoder),
            Err((err, returnedGuard)) => {
                lastErr = err;
                mfGuard = returnedGuard;
            }
        }
    }

    Err((lastErr, mfGuard))
}

pub fn probeHardwareH264() -> EncoderProbeInfo {
    let Ok(mfGuard) = MfRuntimeGuard::init() else {
        return EncoderProbeInfo {
            hardwareH264: false,
            encoderName: None,
        };
    };

    let probeConfig = EncoderConfig {
        width: 640,
        height: 360,
        fps: 30,
        bitrateBps: 1_000_000,
        lowLatency: true,
    };

    match tryOpenHardwareEncoder(&probeConfig, mfGuard) {
        Ok(encoder) => {
            let name = encoder.name().to_owned();
            drop(encoder);
            EncoderProbeInfo {
                hardwareH264: true,
                encoderName: Some(name),
            }
        }
        Err((_, _guard)) => EncoderProbeInfo {
            hardwareH264: false,
            encoderName: None,
        },
    }
}

pub fn openH264Encoder(config: EncoderConfig) -> Result<Box<dyn VideoEncoder>, String> {
    let mfGuard = MfRuntimeGuard::init()?;

    match tryOpenHardwareEncoder(&config, mfGuard) {
        Ok(hwEncoder) => Ok(Box::new(hwEncoder)),
        Err((hwErr, returnedGuard)) => match tryOpenSoftwareEncoder(&config, returnedGuard) {
            Ok(swEncoder) => Ok(Box::new(swEncoder)),
            Err((swErr, _guard)) => Err(format!(
                "无法打开 H.264 编码器（硬件失败：{hwErr}；软件兜底失败：{swErr}）"
            )),
        },
    }
}
