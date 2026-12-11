use super::*;
use block2::RcBlock;
use core_graphics::{access::ScreenCaptureAccess, display::CGDisplay};
use dispatch2::DispatchQueue;
use objc2::{
    AllocAnyThread, DefinedClass, define_class, msg_send, rc::Retained, runtime::ProtocolObject,
};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained};
use objc2_core_graphics::{kCGColorSpaceSRGB, kCGDisplayStreamYCbCrMatrix_ITU_R_709_2};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
};
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::*;
use std::{
    ptr,
    sync::{
        Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

const permissionNote: &str = "请在宿主机的系统设置 → 隐私与安全性 → 屏幕录制（屏幕与系统音频录制）中允许 Coda Bot，然后重启应用。";
const waitLimit: Duration = Duration::from_secs(5);

fn descriptor(display: CGDisplay, index: usize) -> Option<DisplayDescriptor> {
    let bounds = display.bounds();
    if !display.is_active() || bounds.size.width < 64.0 || bounds.size.height < 64.0 {
        return None;
    }
    let mode = display.display_mode()?;
    let width = mode.pixel_width() as u32 & !1;
    let height = mode.pixel_height() as u32 & !1;
    Some(DisplayDescriptor {
        id: format!("mac-{}", display.id),
        name: format!("显示器 {}", index + 1),
        width,
        height,
        scale: f64::from(width) / bounds.size.width,
        primary: display.is_main(),
        adapterLuid: 0,
        outputIndex: display.id,
    })
}

pub fn listDisplays() -> Vec<DisplayDescriptor> {
    let mut displays: Vec<_> = CGDisplay::active_displays()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .filter_map(|(i, id)| descriptor(CGDisplay::new(id), i))
        .collect();
    displays.sort_by_key(|d| !d.primary);
    displays
}

pub fn probeDisplays() -> Result<Vec<DisplayDescriptor>, String> {
    if !ScreenCaptureAccess.preflight() {
        return Err(permissionNote.into());
    }
    let displays = listDisplays();
    if displays.is_empty() {
        return Err("当前没有可采集的 macOS 显示器".into());
    }
    Ok(displays)
}

// 回调只传递持有引用的只读快照。SCDisplay 不再由回调访问，像素缓冲只交给 VideoToolbox 读取。
struct Selected(Retained<SCDisplay>);
unsafe impl Send for Selected {}
struct Surface(CFRetained<CVPixelBuffer>, Instant);
unsafe impl Send for Surface {}

struct OutputState {
    latest: Mutex<Option<Surface>>,
    ready: Condvar,
    stopped: AtomicBool,
}

fn status(sample: &CMSampleBuffer) -> Option<SCFrameStatus> {
    // ScreenCaptureKit 的首个附件是 CFDictionary，SCStreamFrameInfoStatus 的值为 NSNumber。
    unsafe {
        let attachments = sample.sample_attachments_array(false)?;
        if attachments.count() == 0 {
            return None;
        }
        let dict = attachments
            .value_at_index(0)
            .cast::<CFDictionary>()
            .as_ref()?;
        let value = dict
            .value(ptr::from_ref(SCStreamFrameInfoStatus).cast())
            .cast::<CFNumber>()
            .as_ref()?;
        value.as_isize().map(SCFrameStatus)
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "CodaRemoteScreenOutput"]
    #[ivars=OutputState]
    struct Output;
    unsafe impl NSObjectProtocol for Output {}
    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        unsafe fn stopped(&self, _stream: &SCStream, _error: &NSError) {
            self.ivars().stopped.store(true, Ordering::Release);
        }
    }
    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        unsafe fn frame(
            &self,
            _stream: &SCStream,
            sample: &CMSampleBuffer,
            kind: SCStreamOutputType,
        ) {
            if kind != SCStreamOutputType::Screen || !unsafe { sample.is_valid() } {
                return;
            }
            match status(sample) {
                Some(SCFrameStatus::Complete) => {
                    if let Some(buffer) = unsafe { sample.image_buffer() } {
                        // 编码忙时覆盖旧帧。若丢弃最后一帧，静止后可能再也没有更新。
                        let state = self.ivars();
                        if let Ok(mut latest) = state.latest.lock() {
                            *latest = Some(Surface(buffer, Instant::now()));
                            state.ready.notify_one();
                        }
                    }
                }
                Some(SCFrameStatus::Stopped | SCFrameStatus::Blank | SCFrameStatus::Suspended) => {
                    self.ivars().stopped.store(true, Ordering::Release);
                }
                _ => {}
            }
        }
    }
);

fn selectDisplay(id: u32) -> Result<Selected, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    let callback = RcBlock::new(
        move |content: *mut SCShareableContent, _error: *mut NSError| {
            let display = unsafe {
                content
                    .as_ref()
                    .and_then(|content| content.displays().iter().find(|d| d.displayID() == id))
            };
            let _ = tx.try_send(display.map(Selected));
        },
    );
    unsafe {
        SCShareableContent::getShareableContentWithCompletionHandler(&callback);
    }
    rx.recv_timeout(waitLimit)
        .map_err(|_| "获取 macOS 显示器超时")?
        .ok_or_else(|| "无法采集指定的显示器，请检查屏幕录制权限".into())
}

fn configuration(width: u32, height: u32) -> Retained<SCStreamConfiguration> {
    unsafe {
        let config = SCStreamConfiguration::new();
        config.setWidth(width as usize);
        config.setHeight(height as usize);
        config.setPixelFormat(u32::from_be_bytes(*b"420v"));
        config.setMinimumFrameInterval(CMTime::new(1, 60));
        config.setColorMatrix(kCGDisplayStreamYCbCrMatrix_ITU_R_709_2);
        config.setColorSpaceName(kCGColorSpaceSRGB);
        // 预留编码中的两帧、待处理帧和静止画面缓存，回调仍只保留最新一帧。
        config.setQueueDepth(5);
        config.setShowsCursor(true);
        config
    }
}

pub fn openCapturer(displayId: Option<&str>) -> Result<Box<dyn ScreenCapturer>, String> {
    let info = probeDisplays()?
        .into_iter()
        .find(|d| displayId.is_none_or(|s| s == d.id))
        .ok_or("指定的 macOS 显示器已断开")?;
    let display = selectDisplay(info.outputIndex)?;
    let bounds = CGDisplay::new(info.outputIndex).bounds();
    let output = Output::alloc().set_ivars(OutputState {
        latest: Mutex::new(None),
        ready: Condvar::new(),
        stopped: AtomicBool::new(false),
    });
    let output: Retained<Output> = unsafe { msg_send![super(output), init] };
    let queue = DispatchQueue::new("coda.remote.capture", None);
    let (started, result) = mpsc::sync_channel(1);
    let callback = RcBlock::new(move |err: *mut NSError| {
        let _ = started.try_send(err.is_null());
    });
    let stream = unsafe {
        let filter = SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            &display.0,
            &NSArray::new(),
        );
        let config = configuration(info.width, info.height);
        let stream = SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            &filter,
            &config,
            Some(ProtocolObject::from_ref(&*output)),
        );
        stream
            .addStreamOutput_type_sampleHandlerQueue_error(
                ProtocolObject::from_ref(&*output),
                SCStreamOutputType::Screen,
                Some(&queue),
            )
            .map_err(|_| "无法注册 macOS 屏幕采集回调")?;
        stream.startCaptureWithCompletionHandler(Some(&callback));
        stream
    };
    let capture = MacCapture {
        stream,
        output,
        size: (info.width, info.height),
        info,
        bounds,
        seq: 0,
        opened: Instant::now(),
        lastCheck: Instant::now(),
    };
    if !result
        .recv_timeout(waitLimit)
        .map_err(|_| "启动 ScreenCaptureKit 超时")?
    {
        return Err(permissionNote.into());
    }
    Ok(Box::new(capture))
}

struct MacCapture {
    stream: Retained<SCStream>,
    output: Retained<Output>,
    info: DisplayDescriptor,
    size: (u32, u32),
    bounds: core_graphics::geometry::CGRect,
    seq: u64,
    opened: Instant,
    lastCheck: Instant,
}

impl Drop for MacCapture {
    fn drop(&mut self) {
        unsafe {
            self.stream.stopCaptureWithCompletionHandler(None);
        }
    }
}

impl ScreenCapturer for MacCapture {
    fn width(&self) -> u32 {
        self.info.width
    }
    fn height(&self) -> u32 {
        self.info.height
    }
    fn desktopRect(&self) -> (i32, i32, u32, u32) {
        (
            self.bounds.origin.x as i32,
            self.bounds.origin.y as i32,
            self.bounds.size.width as u32,
            self.bounds.size.height as u32,
        )
    }
    fn displayId(&self) -> Option<String> {
        Some(self.info.id.clone())
    }
    fn setOutputSize(&mut self, width: u32, height: u32) -> Result<(), String> {
        if self.size == (width, height) {
            return Ok(());
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let callback = RcBlock::new(move |error: *mut NSError| {
            let _ = tx.try_send(error.is_null());
        });
        let config = configuration(width, height);
        self.output
            .ivars()
            .latest
            .lock()
            .map_err(|_| "无法清空旧画面")?
            .take();
        unsafe {
            self.stream
                .updateConfiguration_completionHandler(&config, Some(&callback));
        }
        if !rx.recv_timeout(waitLimit).unwrap_or(false) {
            return Err("ScreenCaptureKit 无法切换画面尺寸".into());
        }
        self.size = (width, height);
        self.seq = 0;
        self.opened = Instant::now();
        Ok(())
    }
    fn backendName(&self) -> &'static str {
        "ScreenCaptureKit"
    }
    fn setCursorSeparated(&mut self, _separated: bool) {}
    fn takeCursorUpdate(&mut self) -> Option<CursorSnapshot> {
        None
    }
    fn nextFrame(&mut self, timeout: Duration) -> Result<CapturePoll, String> {
        if self.output.ivars().stopped.load(Ordering::Acquire) {
            return Err("macOS 已停止屏幕采集".into());
        }
        if self.lastCheck.elapsed() >= Duration::from_millis(500) {
            self.lastCheck = Instant::now();
            let display = CGDisplay::new(self.info.outputIndex);
            let current = descriptor(display, 0).ok_or("显示器已断开")?;
            let rect = display.bounds();
            if (
                rect.origin.x as i32,
                rect.origin.y as i32,
                rect.size.width as u32,
                rect.size.height as u32,
            ) != self.desktopRect()
                || (current.width, current.height) != (self.width(), self.height())
            {
                return Ok(CapturePoll::ModeChanged {
                    width: current.width,
                    height: current.height,
                });
            }
        }
        let state = self.output.ivars();
        let latest = state.latest.lock().map_err(|_| "屏幕采集线程异常")?;
        let (mut latest, _) = state
            .ready
            .wait_timeout_while(latest, timeout, |slot| slot.is_none())
            .map_err(|_| "屏幕采集线程异常")?;
        let Some(Surface(pixelBuffer, capturedAt)) = latest.take() else {
            if self.seq == 0 && self.opened.elapsed() >= waitLimit {
                return Err("未收到有效的 macOS 屏幕画面".into());
            }
            return Ok(CapturePoll::Unchanged);
        };
        drop(latest);
        let width = CVPixelBufferGetWidth(&pixelBuffer) as u32;
        let height = CVPixelBufferGetHeight(&pixelBuffer) as u32;
        if (width, height) != self.size {
            if self.opened.elapsed() < waitLimit {
                return Ok(CapturePoll::Unchanged);
            }
            return Err("ScreenCaptureKit 未返回所请求尺寸".into());
        }
        self.seq += 1;
        Ok(CapturePoll::Frame(CapturedFrame {
            width,
            height,
            stride: CVPixelBufferGetBytesPerRow(&pixelBuffer) as u32,
            pixelBuffer,
            capturedAt,
            seq: self.seq,
            isDxgi: false,
        }))
    }
}
