//! 同一 D3D11 设备上的 BGRA → NV12 与缩放。仅传递桌面副本，MFT 不持有 DXGI 帧。
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::{E_FAIL, RECT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL,
};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFSample, IMFTransform,
    IMFVideoSampleAllocatorEx, MF_SA_D3D11_BINDFLAGS, MF_SA_D3D11_USAGE, MFCreateAttributes,
    MFCreateDXGIDeviceManager, MFCreateVideoSampleAllocatorEx, MFT_MESSAGE_SET_D3D_MANAGER,
};
use windows::core::{Interface, Result};

pub(super) struct SurfacePool {
    allocator: IMFVideoSampleAllocatorEx,
    manager: IMFDXGIDeviceManager,
    pub context: ID3D11DeviceContext,
    processor: Option<Processor>,
    enabled: bool,
    output: (u32, u32),
    fps: u32,
}

impl SurfacePool {
    pub fn new(
        transform: &IMFTransform,
        device: &ID3D11Device,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Result<Self> {
        unsafe {
            let context = device.GetImmediateContext()?;
            let mt = context.cast::<ID3D11Multithread>()?;
            let _ = mt.SetMultithreadProtected(true);
            let mut token = 0;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.ok_or(E_FAIL)?;
            manager.ResetDevice(device, token)?;

            let mut raw = std::ptr::null_mut();
            MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut raw)?;
            if raw.is_null() {
                return Err(E_FAIL.into());
            }
            let allocator = IMFVideoSampleAllocatorEx::from_raw(raw);
            allocator.SetDirectXManager(&manager)?;
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 2)?;
            let attributes = attributes.ok_or(E_FAIL)?;
            attributes.SetUINT32(&MF_SA_D3D11_USAGE, D3D11_USAGE_DEFAULT.0 as u32)?;
            attributes.SetUINT32(&MF_SA_D3D11_BINDFLAGS, D3D11_BIND_RENDER_TARGET.0 as u32)?;
            let input = super::buildNv12InputType(width, height, fps).map_err(|_| E_FAIL)?;
            // 分配器仅回收 MFT 已经释放的样本，不能依赖异步输出计数猜测纹理是否仍在使用。
            allocator.InitializeSampleAllocatorEx(2, 6, &attributes, &input)?;
            let pool = Self {
                allocator,
                manager,
                context,
                processor: None,
                enabled: true,
                output: (width, height),
                fps,
            };
            // 驱动有可能在第一次分配时才拒绝 NV12。确认可用后再切换 MFT 到 D3D 模式。
            pool.allocate()?;
            transform
                .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, pool.manager.as_raw() as usize)?;
            Ok(pool)
        }
    }

    pub fn allocate(&self) -> Result<(IMFSample, ID3D11Texture2D)> {
        unsafe {
            let sample = self.allocator.AllocateSample()?;
            let buffer = sample.GetBufferByIndex(0)?;
            let dxgi = buffer.cast::<IMFDXGIBuffer>()?;
            let mut raw = std::ptr::null_mut();
            dxgi.GetResource(&ID3D11Texture2D::IID, &mut raw)?;
            if raw.is_null() {
                return Err(E_FAIL.into());
            }
            let texture = ID3D11Texture2D::from_raw(raw);
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            if texture.GetDevice()? != self.context.GetDevice()?
                || dxgi.GetSubresourceIndex()? != 0
                || desc.ArraySize != 1
                || desc.Format != DXGI_FORMAT_NV12
                || (desc.Width, desc.Height) != self.output
            {
                return Err(E_FAIL.into());
            }
            // 有些 2D 缓冲不接受 SetCurrentLength；DXGI 表面有独立的尺寸描述。
            if let Ok(twoDimensional) = buffer.cast::<IMF2DBuffer>()
                && let Ok(length) = twoDimensional.GetContiguousLength()
            {
                let _ = buffer.SetCurrentLength(length);
            }
            Ok((sample, texture))
        }
    }

    pub fn convert(&mut self, source: &ID3D11Texture2D, target: &ID3D11Texture2D) -> bool {
        if !self.enabled {
            return false;
        }
        if self.processor.as_ref().is_none_or(|p| p.source != *source) {
            self.processor = Processor::new(&self.context, source, self.output, self.fps).ok();
        }
        self.enabled = self
            .processor
            .as_ref()
            .is_some_and(|p| p.blit(target).is_ok());
        self.enabled
    }
}

struct Processor {
    source: ID3D11Texture2D,
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    processor: ID3D11VideoProcessor,
    enumerator: ID3D11VideoProcessorEnumerator,
    input: ID3D11VideoProcessorInputView,
}

impl Processor {
    fn new(
        context: &ID3D11DeviceContext,
        source: &ID3D11Texture2D,
        (width, height): (u32, u32),
        fps: u32,
    ) -> Result<Self> {
        unsafe {
            let device = context.GetDevice()?;
            if source.GetDevice()? != device {
                return Err(E_FAIL.into());
            }
            let device = device.cast::<ID3D11VideoDevice>()?;
            let context = context.cast::<ID3D11VideoContext>()?;
            let mut src = D3D11_TEXTURE2D_DESC::default();
            source.GetDesc(&mut src);
            let rate = DXGI_RATIONAL {
                Numerator: fps,
                Denominator: 1,
            };
            let enumerator =
                device.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                    InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                    InputFrameRate: rate,
                    InputWidth: src.Width,
                    InputHeight: src.Height,
                    OutputFrameRate: rate,
                    OutputWidth: width,
                    OutputHeight: height,
                    Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
                })?;
            if enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_B8G8R8A8_UNORM)?
                & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT.0 as u32
                == 0
                || enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_NV12)?
                    & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0 as u32
                    == 0
            {
                return Err(E_FAIL.into());
            }
            let processor = device.CreateVideoProcessor(&enumerator, 0)?;
            let rect = |w, h| RECT {
                left: 0,
                top: 0,
                right: w as i32,
                bottom: h as i32,
            };
            context.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            context.VideoProcessorSetStreamSourceRect(
                &processor,
                0,
                true,
                Some(&rect(src.Width, src.Height)),
            );
            context.VideoProcessorSetStreamDestRect(
                &processor,
                0,
                true,
                Some(&rect(width, height)),
            );
            context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&rect(width, height)));
            let mut input = None;
            device.CreateVideoProcessorInputView(
                source,
                &enumerator,
                &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                },
                Some(&mut input),
            )?;
            Ok(Self {
                source: source.clone(),
                device,
                context,
                processor,
                enumerator,
                input: input.ok_or(E_FAIL)?,
            })
        }
    }

    fn blit(&self, target: &ID3D11Texture2D) -> Result<()> {
        unsafe {
            let mut output = None;
            self.device.CreateVideoProcessorOutputView(
                target,
                &self.enumerator,
                &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                },
                Some(&mut output),
            )?;
            let output = output.ok_or(E_FAIL)?;
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(Some(self.input.clone())),
                ..Default::default()
            };
            let result = self.context.VideoProcessorBlt(
                &self.processor,
                &output,
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result
        }
    }
}
