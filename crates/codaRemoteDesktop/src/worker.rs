//! 远程桌面媒体工作进程（`--coda-remote-desktop-worker`）与能力探测子进程（`--coda-remote-desktop-probe`）入口。
//!
//! 线程与安全边界：
//! - `stdin` 读线程以 `Zeroizing` 缓冲读取指令并立刻清零，私钥解码后即刻销毁；
//! - DTLS 握手完成且远端证书指纹恒定时间核对通过前，绝不打开桌面采集或视频编码器；
//! - 采集与编码在专用线程中运行，通过容量为 2 的 `sync_channel` 低延迟送帧，静止桌面在有限补帧后保持 0 fps；
//! - 会话活跃期间在 Windows、macOS 和 Linux 上申请防息屏，退出时经 `Drop` 守卫自动恢复。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::capture::{self, CapturePoll, ScreenCapturer};
use crate::cursor::{EncodedCursorShape, SentShapeIds, ShapeEncoder};
use crate::encode::{self, EncodedFrame, EncoderConfig, VideoCodec, VideoEncoder};
use crate::input::{DisplayRect, InputInjector};
use crate::protocol::{
    ControlInbound, ControlOutbound, CursorOutbound, DisplayWire, HostToWorker, InputInbound,
    PinChallengeSpec, PointerInbound, ProbeResult, SessionMode, WorkerToHost,
};
use crate::protocol::{StreamInfo, VideoPolicy};
use crate::quality::{Quality, SharedTarget};
use crate::resolution::{Resolution, Viewport};
use crate::webrtc::{
    WebRtcEvent, WebRtcSession, extractSdpFingerprint, fingerprintsMatch, normalizeFingerprint,
};
use base64::{Engine, engine::general_purpose::STANDARD as base64Std};
use std::io::{self, BufRead, BufReader, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};
use str0m::IceConnectionState;
use zeroize::Zeroizing;

const maxStdinLineBytes: usize = 1024 * 1024;
const maxLoopWaitDuration: Duration = Duration::from_millis(2);
const handshakeLoopWaitDuration: Duration = Duration::from_millis(2);
const statsReportInterval: Duration = Duration::from_secs(1);
const capturePollTimeout: Duration = Duration::from_millis(50);
const cursorStateThrottleInterval: Duration = Duration::from_millis(8);
const captureReinitMaxAttempts: usize = 5;
const captureReinitRetryDelay: Duration = Duration::from_millis(150);
const maxConsecutiveCaptureErrors: usize = 3;
const maxConsecutiveEncodeErrors: usize = 5;
const initialConnectTimeout: Duration = Duration::from_secs(30);
const pinAuthTimeout: Duration = Duration::from_secs(60);
const disconnectedGraceTimeout: Duration = Duration::from_secs(30);

// ============================================================================
// 防休眠与防息屏守卫（§5.9）
// ============================================================================

#[cfg(windows)]
struct SleepInhibitGuard {
    active: bool,
}

#[cfg(windows)]
impl SleepInhibitGuard {
    fn acquire() -> Self {
        use windows::Win32::System::Power::{
            ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
        };
        let prev = unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED)
        };
        Self {
            active: prev.0 != 0,
        }
    }
}

#[cfg(windows)]
impl Drop for SleepInhibitGuard {
    fn drop(&mut self) {
        if self.active {
            use windows::Win32::System::Power::{ES_CONTINUOUS, SetThreadExecutionState};
            unsafe {
                let _ = SetThreadExecutionState(ES_CONTINUOUS);
            }
            self.active = false;
        }
    }
}

#[cfg(target_os = "macos")]
struct SleepInhibitGuard(u32);

#[cfg(target_os = "macos")]
#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionCreateWithName(
        kind: &objc2_core_foundation::CFString,
        level: u32,
        reason: &objc2_core_foundation::CFString,
        id: &mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

#[cfg(target_os = "macos")]
impl SleepInhibitGuard {
    fn acquire() -> Self {
        use objc2_core_foundation::CFString;
        let mut id = 0;
        let kind = CFString::from_str("PreventUserIdleDisplaySleep");
        let reason = CFString::from_str("Coda Bot Remote Desktop");
        let result = unsafe { IOPMAssertionCreateWithName(&kind, 255, &reason, &mut id) };
        Self(if result == 0 { id } else { 0 })
    }
}

#[cfg(target_os = "macos")]
impl Drop for SleepInhibitGuard {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                IOPMAssertionRelease(self.0);
            }
        }
    }
}

#[cfg(target_os = "linux")]
struct SleepInhibitGuard {
    releaseTx: Option<mpsc::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

#[cfg(target_os = "linux")]
impl SleepInhibitGuard {
    fn acquire() -> Self {
        const inhibitService: &str = "org.freedesktop.portal.Desktop";
        const inhibitPath: &str = "/org/freedesktop/portal/desktop";
        const inhibitInterface: &str = "org.freedesktop.portal.Inhibit";
        const requestInterface: &str = "org.freedesktop.portal.Request";
        const inhibitIdleFlag: u32 = 8;
        const acquireTimeout: Duration = Duration::from_secs(2);
        const closeTimeout: Duration = Duration::from_millis(150);

        let (releaseTx, releaseRx) = mpsc::channel::<()>();
        let worker = thread::Builder::new()
            .name("coda-rd-inhibit".to_owned())
            .spawn(move || {
                use async_io::Timer;
                use futures_lite::future;
                use std::collections::HashMap;
                use zbus::{
                    Connection, Proxy,
                    zvariant::{OwnedObjectPath, Value},
                };

                let acquired: Result<Proxy<'static>, String> = future::block_on(future::or(
                    async {
                        let conn = Connection::session()
                            .await
                            .map_err(|e| format!("无法连接 D-Bus 会话总线：{e}"))?;
                        let inhibit =
                            Proxy::new(&conn, inhibitService, inhibitPath, inhibitInterface)
                                .await
                                .map_err(|e| format!("无法创建 Inhibit 代理：{e}"))?;
                        let options = HashMap::<&str, Value<'_>>::from([(
                            "reason",
                            Value::from("Coda Bot Remote Desktop"),
                        )]);
                        let handle: OwnedObjectPath = inhibit
                            .call("Inhibit", &("", inhibitIdleFlag, options))
                            .await
                            .map_err(|e| format!("调用 Portal Inhibit 失败：{e}"))?;
                        Proxy::new(&conn, inhibitService, handle, requestInterface)
                            .await
                            .map_err(|e| format!("无法创建 Inhibit Request 代理：{e}"))
                    },
                    async {
                        Timer::after(acquireTimeout).await;
                        Err("调用 Portal Inhibit 超时".to_owned())
                    },
                ));

                let requestProxy = match acquired {
                    Ok(proxy) => proxy,
                    Err(err) => {
                        crate::diagStderr(format_args!("[codaRemoteDesktop] Linux 防息屏抑制降级：{err}"));
                        return;
                    }
                };

                // 阻塞等待守卫析构信号，保持会话总线连接与 Portal 抑制句柄存活。
                let _ = releaseRx.recv();

                let _ = future::block_on(future::or(
                    async { requestProxy.call_noreply("Close", &()).await.is_ok() },
                    async {
                        Timer::after(closeTimeout).await;
                        false
                    },
                ));
            });

        match worker {
            Ok(handle) => Self {
                releaseTx: Some(releaseTx),
                worker: Some(handle),
            },
            Err(err) => {
                crate::diagStderr(format_args!("[codaRemoteDesktop] 启动 Linux 防息屏抑制线程失败：{err}"));
                Self {
                    releaseTx: None,
                    worker: None,
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for SleepInhibitGuard {
    fn drop(&mut self) {
        let _ = self.releaseTx.take();
        if let Some(handle) = self.worker.take() {
            let stopping = Instant::now();
            while !handle.is_finished() {
                if stopping.elapsed() >= Duration::from_millis(150) {
                    return;
                }
                thread::sleep(Duration::from_millis(2));
            }
            let _ = handle.join();
        }
    }
}

// ============================================================================
// 短生命周期能力探测子进程
// ============================================================================

/// 运行 `--coda-remote-desktop-probe`，输出单行 `ProbeResult` JSON 到 stdout 并退出。
pub fn runProbeWorker() -> i32 {
    capture::initProcessDpiAwareness();
    let probe = capture::probeDisplays();
    let supported = probe.is_ok();
    let (displays, captureIssue) = match probe {
        Ok(displays) => (
            displays
                .into_iter()
                .map(DisplayWire::from)
                .collect::<Vec<_>>(),
            None,
        ),
        Err(message) => (Vec::new(), Some(message)),
    };
    let controlIssue = if supported {
        InputInjector::new(DisplayRect::default()).controlIssue()
    } else {
        None
    };
    let controlSupported = supported && controlIssue.is_none();
    let encProbe = encode::probeHardwareH264();
    let platformNote = captureIssue.or(controlIssue).or_else(|| {
        if isPortal() {
            Some("连接时需在本机 Wayland 授权窗口选择共享屏幕，控制权限由系统确认。".to_owned())
        } else if displays.is_empty() {
            Some("当前未检测到可用的桌面显示器输出".to_owned())
        } else if !encProbe.hardwareH264 {
            Some("当前使用软件 H.264 编码，较高分辨率下可能影响帧率。".to_owned())
        } else {
            None
        }
    });

    #[cfg(target_os = "macos")]
    let missingPermission = if !supported && !core_graphics::access::ScreenCaptureAccess.preflight()
    {
        Some("screenRecording".to_owned())
    } else if supported && !controlSupported {
        Some("accessibility".to_owned())
    } else {
        None
    };
    #[cfg(not(target_os = "macos"))]
    let missingPermission = None;
    let result = ProbeResult {
        videoCodecs: if supported {
            encode::probeHardwareCodecs()
                .into_iter()
                .map(|codec| codec.asStr().to_owned())
                .collect()
        } else {
            Vec::new()
        },
        virtualDisplay: virtualAvailable(),
        missingPermission,
        supported,
        controlSupported,
        hardwareH264: encProbe.hardwareH264,
        encoderName: encProbe.encoderName,
        displays,
        platformNote,
    };

    let Ok(line) = serde_json::to_string(&result) else {
        return 1;
    };
    let stdout = io::stdout();
    let mut handle = stdout.lock();
    if writeln!(handle, "{line}").is_err() || handle.flush().is_err() {
        return 1;
    }
    0
}

// ============================================================================
// 采集与编码专用线程
// ============================================================================

struct OutgoingVideoFrame {
    encoded: EncodedFrame,
    capturedAt: Instant,
    capturedSystemTime: SystemTime,
    info: Arc<MediaRuntimeInfo>,
}

struct CaptureError {
    code: String,
    message: String,
}

struct CursorUpdate {
    source: Arc<MediaRuntimeInfo>,
    visible: bool,
    x: i32,
    y: i32,
    shape: Option<Arc<EncodedCursorShape>>,
}

// 编码回调与排空调用都有可能卡在系统框架内。超时检查由 WebRTC 主线程独立执行。
#[cfg(target_os = "macos")]
type EncodeWatch = Arc<std::sync::Mutex<Option<Instant>>>;

struct StreamPlan {
    viewport: Viewport,
    switch: Option<String>,
    codecs: Vec<VideoCodec>,
}

type SharedPlan = Arc<std::sync::Mutex<StreamPlan>>;

struct CapturePipelineConfig {
    plan: SharedPlan,
    controlAllowed: bool,
    #[cfg(target_os = "macos")]
    encodeWatch: EncodeWatch,
    displayId: Option<String>,
    limits: Vec<encode::CodecLimit>,
    target: SharedTarget,
    cursorSeparated: Arc<AtomicBool>,
}

struct CapturePipeline {
    #[cfg(target_os = "macos")]
    encodeWatch: EncodeWatch,
    stopFlag: Arc<AtomicBool>,
    forceKeyframe: Arc<AtomicBool>,
    pendingFrames: Arc<AtomicUsize>,
    frameRx: Option<Receiver<OutgoingVideoFrame>>,
    cursorRx: Receiver<CursorUpdate>,
    eventRx: Receiver<CaptureError>,
    joinHandle: Option<JoinHandle<()>>,
}

impl CapturePipeline {
    fn start(config: CapturePipelineConfig) -> Result<Self, String> {
        let stopFlag = Arc::new(AtomicBool::new(false));
        let forceKeyframe = Arc::new(AtomicBool::new(true));
        let pendingFrames = Arc::new(AtomicUsize::new(0));
        let (frameTx, frameRx) = mpsc::sync_channel::<OutgoingVideoFrame>(2);
        let (cursorTx, cursorRx) = mpsc::channel::<CursorUpdate>();
        let (eventTx, eventRx) = mpsc::channel::<CaptureError>();

        #[cfg(target_os = "macos")]
        let encodeWatch = Arc::clone(&config.encodeWatch);
        let stopThread = Arc::clone(&stopFlag);
        let keyframeThread = Arc::clone(&forceKeyframe);
        let pendingThread = Arc::clone(&pendingFrames);
        let panicEventTx = eventTx.clone();
        let panicStop = Arc::clone(&stopThread);

        let handle = thread::Builder::new()
            .name("coda-rd-capture-encode".to_owned())
            .spawn(move || {
                let res = catch_unwind(AssertUnwindSafe(move || {
                    runCaptureEncodeLoop(
                        config,
                        stopThread,
                        keyframeThread,
                        pendingThread,
                        frameTx,
                        cursorTx,
                        eventTx,
                    );
                }));
                if res.is_err() && !panicStop.load(Ordering::Acquire) {
                    let _ = panicEventTx.send(CaptureError {
                        code: "capture_internal_error".to_owned(),
                        message: "桌面采集编码线程意外中止".to_owned(),
                    });
                }
            })
            .map_err(|e| format!("启动桌面采集编码线程失败：{e}"))?;

        Ok(Self {
            #[cfg(target_os = "macos")]
            encodeWatch,
            stopFlag,
            forceKeyframe,
            pendingFrames,
            frameRx: Some(frameRx),
            cursorRx,
            eventRx,
            joinHandle: Some(handle),
        })
    }

    fn encodeTimedOut(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.encodeWatch.lock().map_or(true, |since| {
                since.is_some_and(|at| at.elapsed() >= Duration::from_secs(1))
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    fn requestKeyframe(&self) {
        self.forceKeyframe.store(true, Ordering::Release);
    }

    fn tryRecvFrame(&self) -> Option<OutgoingVideoFrame> {
        let frame = self.frameRx.as_ref()?.try_recv().ok()?;
        self.pendingFrames.fetch_sub(1, Ordering::AcqRel);
        Some(frame)
    }

    fn recvFrameTimeout(&self, wait: Duration) -> Option<OutgoingVideoFrame> {
        let frame = self.frameRx.as_ref()?.recv_timeout(wait).ok()?;
        self.pendingFrames.fetch_sub(1, Ordering::AcqRel);
        Some(frame)
    }

    fn shutdown(&mut self) {
        self.stopFlag.store(true, Ordering::Release);
        // 丢弃接收端以立即解除采集线程在发送关键帧时的阻塞等待。
        let _ = self.frameRx.take();
        if let Some(handle) = self.joinHandle.take() {
            #[cfg(target_os = "macos")]
            {
                // 隐藏参数工作进程随后会退出，避免在异常驱动上无限等待 join。
                let stopping = Instant::now();
                while !handle.is_finished() {
                    if self.encodeTimedOut() || stopping.elapsed() >= Duration::from_millis(150) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(2));
                }
            }
            #[cfg(target_os = "linux")]
            {
                // 隐藏参数工作进程随后会退出，避免在异常 PipeWire 或 X11 上无限等待 join。
                let stopping = Instant::now();
                while !handle.is_finished() {
                    if self.encodeTimedOut() || stopping.elapsed() >= Duration::from_millis(200) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(2));
                }
            }
            let _ = handle.join();
        }
    }
}

impl Drop for CapturePipeline {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn isPortal() -> bool {
    #[cfg(target_os = "linux")]
    {
        crate::wayland::active()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

fn displayList() -> Vec<DisplayWire> {
    if isPortal() {
        Vec::new()
    } else {
        capture::listDisplays()
            .into_iter()
            .take(32)
            .map(DisplayWire::from)
            .collect()
    }
}

fn virtualAvailable() -> bool {
    #[cfg(target_os = "macos")]
    {
        crate::virtualDisplay::available()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

fn openSource(
    id: Option<&str>,
    control: bool,
    stop: &AtomicBool,
) -> Result<Box<dyn ScreenCapturer>, String> {
    #[cfg(target_os = "linux")]
    {
        capture::openCapturer(id, control, stop)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (control, stop);
        capture::openCapturer(id)
    }
}

fn openEncoder(
    source: &mut dyn ScreenCapturer,
    size: (u32, u32),
    target: crate::quality::Target,
    codecs: &[VideoCodec],
    limits: &[encode::CodecLimit],
    software: bool,
) -> Result<(Box<dyn VideoEncoder>, VideoCodec), String> {
    #[cfg(target_os = "macos")]
    source.setOutputSize(size.0, size.1)?;
    let mut error = "无共同的视频编码器".to_owned();
    for &codec in codecs {
        if !limits
            .iter()
            .any(|limit| limit.allows(codec, size.0, size.1, target.fps))
        {
            continue;
        }
        let config = EncoderConfig {
            codec,
            width: size.0,
            height: size.1,
            fps: target.fps,
            bitrateBps: target.bitrateBps,
            lowLatency: true,
        };
        #[cfg(windows)]
        let opened = if software {
            encode::openSoftwareEncoder(config)
        } else {
            encode::openH264Encoder(config, source)
        };
        #[cfg(not(windows))]
        let opened = {
            let _ = (&source, software);
            encode::openH264Encoder(config)
        };
        match opened {
            Ok(mut encoder) => {
                encoder.requestKeyframe();
                return Ok((encoder, codec));
            }
            Err(message) => error = message,
        }
    }
    Err(error)
}

fn captureFailure(tx: &mpsc::Sender<CaptureError>, code: &str, message: String) {
    let _ = tx.send(CaptureError {
        code: code.to_owned(),
        message,
    });
}

fn sendFrameLowLatency(
    frameTx: &SyncSender<OutgoingVideoFrame>,
    pendingFrames: &AtomicUsize,
    item: OutgoingVideoFrame,
    stopFlag: &AtomicBool,
    forceKeyframe: &AtomicBool,
    encoder: &mut dyn VideoEncoder,
) -> bool {
    let isKeyframe = item.encoded.isKeyframe;
    pendingFrames.fetch_add(1, Ordering::AcqRel);
    match frameTx.try_send(item) {
        Ok(()) => true,
        Err(TrySendError::Disconnected(_)) => {
            pendingFrames.fetch_sub(1, Ordering::AcqRel);
            false
        }
        Err(TrySendError::Full(mut pending)) => {
            if !isKeyframe {
                pendingFrames.fetch_sub(1, Ordering::AcqRel);
                // 队列满时丢弃当前非关键帧以保低延迟，并请求下一帧编成关键帧防止参考链断裂。
                encoder.requestKeyframe();
                forceKeyframe.store(true, Ordering::Release);
                return true;
            }
            for _ in 0..25 {
                if stopFlag.load(Ordering::Acquire) {
                    pendingFrames.fetch_sub(1, Ordering::AcqRel);
                    return false;
                }
                thread::sleep(Duration::from_millis(2));
                match frameTx.try_send(pending) {
                    Ok(()) => return true,
                    Err(TrySendError::Disconnected(_)) => {
                        pendingFrames.fetch_sub(1, Ordering::AcqRel);
                        return false;
                    }
                    Err(TrySendError::Full(returned)) => pending = returned,
                }
            }
            pendingFrames.fetch_sub(1, Ordering::AcqRel);
            // 关键帧仍未入队时标记重发，不无限阻塞采集线程。
            encoder.requestKeyframe();
            forceKeyframe.store(true, Ordering::Release);
            true
        }
    }
}

fn scaleCursor(value: i32, input: u32, output: u32) -> i32 {
    (i64::from(value) * i64::from(output) / i64::from(input.max(1))) as i32
}

fn runCaptureEncodeLoop(
    config: CapturePipelineConfig,
    stopFlag: Arc<AtomicBool>,
    forceKeyframe: Arc<AtomicBool>,
    pendingFrames: Arc<AtomicUsize>,
    frameTx: SyncSender<OutgoingVideoFrame>,
    cursorTx: mpsc::Sender<CursorUpdate>,
    eventTx: mpsc::Sender<CaptureError>,
) {
    let mut target = *config.target.lock().unwrap_or_else(|e| e.into_inner());
    let mut appliedBps = target.bitrateBps;

    let mut capturer = match openSource(
        config.displayId.as_deref(),
        config.controlAllowed,
        &stopFlag,
    ) {
        Ok(c) => c,
        Err(err) => return captureFailure(&eventTx, "capture_init_failed", err),
    };
    let mut displayId = capturer.displayId().or(config.displayId);
    #[cfg(target_os = "macos")]
    let mut virtualScreen: Option<crate::virtualDisplay::VirtualDisplay> = None;
    let (mut resolution, mut codecs) = {
        let plan = config.plan.lock().unwrap_or_else(|e| e.into_inner());
        (
            Resolution::new(plan.viewport, target.bitrateBps),
            plan.codecs.clone(),
        )
    };
    let mut size = resolution.dimensions(capturer.width(), capturer.height());
    let mut software = false;
    let (mut encoder, mut codec) = match openEncoder(
        capturer.as_mut(),
        size,
        target,
        &codecs,
        &config.limits,
        software,
    ) {
        Ok(pair) => pair,
        Err(err) => return captureFailure(&eventTx, "encode_init_failed", err),
    };
    // 已失败的高级编码器本会话不再尝试，避免每次拖动窗口都重试。
    codecs.drain(..codecs.iter().position(|c| *c == codec).unwrap_or(0));
    let mut info = MediaRuntimeInfo::new(capturer.as_ref(), encoder.as_ref(), codec);
    let mut restartSource = false;
    let mut switchCodec = false;
    #[allow(unused_mut)]
    let mut reinitEncoder = false;
    let mut lastSwitch: Option<Instant> = None;
    let sessionStart = Instant::now();
    let mut lastTimestampUs: u64 = 0;
    let mut lastEncodeAt: Option<Instant> = None;
    let mut sentFirstFrame = false;
    let mut firstSubmission: Option<Instant> = None;
    let mut consecutiveCaptureErrors: usize = 0;
    let mut consecutiveEncodeErrors: usize = 0;
    let mut lastFrame: Option<capture::CapturedFrame> = None;
    let mut hasPendingRawFrame = false;
    let mut delayedPollRemaining: u8 = 0;
    let mut pendingCapturedAt = sessionStart;
    let mut refinements = 0u8;
    let mut shapeEncoder = ShapeEncoder::new();

    'capture: while !stopFlag.load(Ordering::Acquire) {
        let next = *config.target.lock().unwrap_or_else(|e| e.into_inner());
        let (view, switch, preferH264) = {
            let mut plan = config.plan.lock().unwrap_or_else(|e| e.into_inner());
            (
                plan.viewport,
                plan.switch.take(),
                plan.codecs.first() == Some(&VideoCodec::H264),
            )
        };
        resolution.update(view, next.bitrateBps);
        let mut change = None;
        if let Some(requested) = switch {
            if lastSwitch.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
                captureFailure(&eventTx, "display_rejected", "请稍后再切换显示器".into());
            } else {
                lastSwitch = Some(Instant::now());
                #[cfg(target_os = "macos")]
                let selected = if requested == "virtual" {
                    if virtualScreen.is_none() {
                        match crate::virtualDisplay::VirtualDisplay::create(&stopFlag) {
                            Ok(created) => virtualScreen = Some(created),
                            Err(message) => {
                                captureFailure(&eventTx, "display_rejected", message);
                                continue;
                            }
                        }
                    }
                    virtualScreen.as_ref().map(|screen| screen.id.clone())
                } else {
                    Some(requested)
                };
                #[cfg(not(target_os = "macos"))]
                let selected = Some(requested);
                if selected != displayId
                    && capture::listDisplays()
                        .iter()
                        .any(|d| Some(&d.id) == selected.as_ref())
                {
                    change = selected;
                } else {
                    captureFailure(&eventTx, "display_rejected", "屏幕未变化或已不可用".into());
                }
            }
        }
        if preferH264 && codec != VideoCodec::H264 {
            codecs.retain(|c| *c == VideoCodec::H264);
            switchCodec = true;
        }
        if !sentFirstFrame
            && !switchCodec
            && !restartSource
            && !reinitEncoder
            && change.is_none()
            && firstSubmission.is_some_and(|start| start.elapsed() >= Duration::from_secs(2))
        {
            // 部分异步 MFT 持续索要输入却始终不输出。即使没有返回错误也要限时降级。
            if codecs.len() > 1 {
                codecs.remove(0);
            } else if cfg!(windows)
                && !software
                && encoder.isHardware()
                && codec == VideoCodec::H264
            {
                software = true;
            } else {
                return captureFailure(
                    &eventTx,
                    "encode_failed",
                    "编码器未在时限内交付首个关键帧".into(),
                );
            }
            switchCodec = true;
        }
        let newSize = resolution.dimensions(capturer.width(), capturer.height());
        // 恢复帧率也可能超过已协商的每秒采样率。重新选择可用的 PT，禁止超限发送。
        if !config
            .limits
            .iter()
            .any(|limit| limit.allows(codec, newSize.0, newSize.1, next.fps))
        {
            switchCodec = true;
        }
        if restartSource || change.is_some() || switchCodec || reinitEncoder || size != newSize {
            info.active.store(false, Ordering::Release);
            #[cfg(target_os = "macos")]
            {
                *config.encodeWatch.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            drop(encoder);
            if restartSource || change.is_some() {
                // 目标丢失时禁止静默回到主屏。Wayland 不在此分支重新请求授权。
                lastFrame = None;
                drop(capturer);
                let id = change.as_deref().or(displayId.as_deref());
                let mut attempts = 0;
                capturer = loop {
                    if stopFlag.load(Ordering::Acquire) {
                        return;
                    }
                    attempts += 1;
                    match openSource(id, config.controlAllowed, &stopFlag) {
                        Ok(source) => break source,
                        Err(_) if attempts < captureReinitMaxAttempts && !isPortal() => {
                            thread::sleep(captureReinitRetryDelay)
                        }
                        Err(err) => return captureFailure(&eventTx, "display_reinit_failed", err),
                    }
                };
                displayId = capturer.displayId().or_else(|| id.map(str::to_owned));
            } else if (cfg!(target_os = "macos") && newSize != size) || reinitEncoder {
                lastFrame = None;
            }
            size = resolution.dimensions(capturer.width(), capturer.height());
            target = next;
            appliedBps = target.bitrateBps;
            (encoder, codec) = match openEncoder(
                capturer.as_mut(),
                size,
                target,
                &codecs,
                &config.limits,
                software,
            ) {
                Ok(pair) => pair,
                Err(err) => return captureFailure(&eventTx, "encode_init_failed", err),
            };
            codecs.drain(..codecs.iter().position(|c| *c == codec).unwrap_or(0));
            info = MediaRuntimeInfo::new(capturer.as_ref(), encoder.as_ref(), codec);
            capturer.setCursorSeparated(false);
            hasPendingRawFrame = false;
            delayedPollRemaining = 0;
            sentFirstFrame = false;
            firstSubmission = None;
            consecutiveEncodeErrors = 0;
            refinements = 0;
            lastEncodeAt = None;
            restartSource = false;
            switchCodec = false;
            #[cfg(target_os = "linux")]
            {
                reinitEncoder = false;
            }
            forceKeyframe.store(true, Ordering::Release);
        }
        // 不在编码器初始化前写运行时参数。调节不会重启采集，也不清空参考帧。
        if next.bitrateBps != target.bitrateBps && sentFirstFrame {
            target.bitrateBps = next.bitrateBps;
            if target.bitrateBps != appliedBps {
                #[cfg(target_os = "macos")]
                {
                    *config.encodeWatch.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some(encoder.oldestSubmission().unwrap_or_else(Instant::now));
                }
                if encoder.setBitrate(target.bitrateBps) {
                    appliedBps = target.bitrateBps;
                }
                #[cfg(target_os = "macos")]
                {
                    *config.encodeWatch.lock().unwrap_or_else(|e| e.into_inner()) =
                        encoder.oldestSubmission();
                }
            }
            info.bitrateApplied
                .store(appliedBps == target.bitrateBps, Ordering::Release);
        }
        target.fps = next.fps;
        // 驱动拒绝热调码率时，仍通过采样间隔约束每秒提交的画面数量。
        let fps = if appliedBps > target.bitrateBps {
            (u64::from(target.fps) * u64::from(target.bitrateBps) / u64::from(appliedBps))
                .max(5)
                .min(u64::from(target.fps)) as u32
        } else {
            target.fps
        };
        info.fpsLimit.store(fps as usize, Ordering::Release);
        let minFrameInterval = Duration::from_micros(1_000_000 / u64::from(fps));
        capturer.setCursorSeparated(config.cursorSeparated.load(Ordering::Acquire));
        let pollTimeout = if encoder.queuedFrames() > 0 {
            // 在途帧已满时仍读取最新表面，避免忙等或积压旧画面。
            Duration::from_millis(2)
        } else if !hasPendingRawFrame {
            if delayedPollRemaining > 0 {
                Duration::from_millis(4)
            } else {
                capturePollTimeout
            }
        } else if pendingFrames.load(Ordering::Acquire) >= 1 {
            Duration::from_millis(2)
        } else if let Some(prevAt) = lastEncodeAt {
            minFrameInterval
                .saturating_sub(prevAt.elapsed())
                .min(Duration::from_millis(4))
        } else {
            Duration::ZERO
        };
        let poll = capturer.nextFrame(pollTimeout);
        if let Some(snapshot) = capturer.takeCursorUpdate() {
            let shape = snapshot.shape.as_ref().and_then(|s| shapeEncoder.encode(s));
            let visible = snapshot.visible && shape.is_some();
            if cursorTx
                .send(CursorUpdate {
                    source: Arc::clone(&info),
                    visible,
                    x: scaleCursor(snapshot.x, capturer.width(), encoder.width()),
                    y: scaleCursor(snapshot.y, capturer.height(), encoder.height()),
                    shape,
                })
                .is_err()
            {
                break;
            }
        }
        match poll {
            Ok(CapturePoll::Unchanged) => {}
            Ok(CapturePoll::Frame(frame))
                if frame.width >= encoder.width() && frame.height >= encoder.height() =>
            {
                consecutiveCaptureErrors = 0;
                // 保留最新原始帧，静止时也可响应关键帧请求。
                if cfg!(target_os = "macos") && fps > 5 {
                    refinements = 3;
                }
                pendingCapturedAt = frame.capturedAt;
                lastFrame = Some(frame);
                hasPendingRawFrame = true;
            }
            #[cfg(target_os = "linux")]
            Ok(CapturePoll::ModeChanged { .. }) if isPortal() => {
                // Wayland PipeWire 格式重协商时保留当前 Portal 会话与流，仅重建编码器与流描述。
                info.active.store(false, Ordering::Release);
                lastFrame = None;
                hasPendingRawFrame = false;
                consecutiveCaptureErrors = 0;
                reinitEncoder = true;
                continue;
            }
            other => {
                // 重建前立即停用旧坐标和已排队的旧帧。空轮询不能清除连续失败次数。
                info.active.store(false, Ordering::Release);
                #[cfg(target_os = "macos")]
                {
                    *config.encodeWatch.lock().unwrap_or_else(|e| e.into_inner()) = None;
                }
                consecutiveCaptureErrors += 1;
                if isPortal() || consecutiveCaptureErrors >= maxConsecutiveCaptureErrors {
                    return captureFailure(
                        &eventTx,
                        "capture_failed",
                        other
                            .err()
                            .unwrap_or_else(|| "显示器模式已变化，请重新连接".into()),
                    );
                }
                restartSource = true;
                continue;
            }
        }

        if stopFlag.load(Ordering::Acquire) {
            break;
        }

        if delayedPollRemaining > 0 || encoder.queuedFrames() > 0 {
            let mut stopLoop = false;
            for _ in 0..2 {
                match encoder.pollPendingOutput() {
                    Ok(Some(encoded)) => {
                        consecutiveEncodeErrors = 0;
                        sentFirstFrame = true;
                        delayedPollRemaining = delayedPollRemaining.min(4);
                        // macOS 的回调带有本会话的原始提交时间，不把排队时间算作采集时间。
                        let capturedAt = if cfg!(target_os = "macos") {
                            sessionStart
                                .checked_add(Duration::from_micros(encoded.timestampUs))
                                .unwrap_or_else(Instant::now)
                        } else {
                            Instant::now()
                        };
                        let item = OutgoingVideoFrame {
                            encoded,
                            capturedAt,
                            capturedSystemTime: SystemTime::now()
                                .checked_sub(capturedAt.elapsed())
                                .unwrap_or_else(SystemTime::now),
                            info: Arc::clone(&info),
                        };
                        if !sendFrameLowLatency(
                            &frameTx,
                            &pendingFrames,
                            item,
                            &stopFlag,
                            &forceKeyframe,
                            encoder.as_mut(),
                        ) {
                            stopLoop = true;
                            break;
                        }
                    }
                    Ok(None) => {
                        delayedPollRemaining = delayedPollRemaining.saturating_sub(1);
                        break;
                    }
                    Err(err) => {
                        delayedPollRemaining = 0;
                        consecutiveEncodeErrors += 1;
                        encoder.requestKeyframe();
                        forceKeyframe.store(true, Ordering::Release);
                        if consecutiveEncodeErrors >= maxConsecutiveEncodeErrors {
                            if codecs.len() > 1 {
                                codecs.remove(0);
                                switchCodec = true;
                                continue 'capture;
                            }
                            if cfg!(windows)
                                && !software
                                && encoder.isHardware()
                                && codec == VideoCodec::H264
                            {
                                software = true;
                                switchCodec = true;
                                continue 'capture;
                            }
                            let _ = eventTx.send(CaptureError {
                                code: "encode_failed".to_owned(),
                                message: err,
                            });
                            stopLoop = true;
                        }
                        break;
                    }
                }
            }
            if stopLoop {
                break;
            }
        }

        #[cfg(target_os = "macos")]
        {
            *config.encodeWatch.lock().unwrap_or_else(|e| e.into_inner()) =
                encoder.oldestSubmission();
        }
        // 首个 IDR 确认前不提交依赖它的普通帧，避免 P 帧清除关键帧失败计数。
        if encoder.queuedFrames() >= 2 || (!sentFirstFrame && encoder.queuedFrames() > 0) {
            continue;
        }
        let needFirst = !sentFirstFrame && encoder.queuedFrames() == 0;
        let wantKeyframe =
            forceKeyframe.load(Ordering::Acquire) || (needFirst && hasPendingRawFrame);
        // 复用缓存的原始表面补普通帧，给滚动停止后的文字一次逐步变清晰的机会。
        let refine = !hasPendingRawFrame
            && !wantKeyframe
            && refinements > 0
            && encoder.queuedFrames() == 0
            && lastEncodeAt.is_some_and(|at| at.elapsed() >= Duration::from_millis(200));
        if !hasPendingRawFrame && !wantKeyframe && !refine {
            continue;
        }
        if !wantKeyframe {
            // 发送队列仍有待发出帧或未到 minFrameInterval 时先跳过编码，等待下轮取最新的 raw 帧直接编轻量 P 帧，
            // 避免盲睡阻塞光标采集，也避免在队列满后丢 P 帧引发关键帧风暴。
            if pendingFrames.load(Ordering::Acquire) >= 1 {
                continue;
            }
            // ScreenCaptureKit 已按 60 Hz 采样，再做同频门控会把轻微抖动放大成掉帧。
            if !(cfg!(target_os = "macos") && fps >= 60)
                && let Some(prevAt) = lastEncodeAt
                && prevAt.elapsed() < minFrameInterval
            {
                continue;
            }
        }

        let Some(cached) = lastFrame.as_ref() else {
            continue;
        };
        if cached.width < encoder.width() || cached.height < encoder.height() {
            continue;
        }

        let wasForceKeyframe = forceKeyframe.swap(false, Ordering::AcqRel);
        let encodeKeyframe = wasForceKeyframe || needFirst;
        if refine {
            refinements -= 1;
        }
        let capturedAt = if hasPendingRawFrame {
            pendingCapturedAt
        } else {
            Instant::now()
        };
        let capturedSystemTime = SystemTime::now()
            .checked_sub(capturedAt.elapsed())
            .unwrap_or_else(SystemTime::now);
        let timestampUs = nextMonotonicTimestampUs(sessionStart, &mut lastTimestampUs);
        let consumingPendingRaw = hasPendingRawFrame;
        hasPendingRawFrame = false;
        let encodeStart = Instant::now();
        firstSubmission.get_or_insert(encodeStart);

        #[cfg(target_os = "macos")]
        {
            *config.encodeWatch.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(encoder.oldestSubmission().unwrap_or(encodeStart));
        }
        let output = encoder.encodeFrame(cached, timestampUs, encodeKeyframe);
        info.gpuInput.store(encoder.gpuInput(), Ordering::Release);
        match output {
            Ok(Some(encoded)) => {
                consecutiveEncodeErrors = 0;
                sentFirstFrame = true;
                lastEncodeAt = Some(encodeStart);
                if delayedPollRemaining > 0 {
                    delayedPollRemaining = 4;
                }
                let item = OutgoingVideoFrame {
                    encoded,
                    capturedAt,
                    capturedSystemTime,
                    info: Arc::clone(&info),
                };
                if !sendFrameLowLatency(
                    &frameTx,
                    &pendingFrames,
                    item,
                    &stopFlag,
                    &forceKeyframe,
                    encoder.as_mut(),
                ) {
                    break;
                }
            }
            Ok(None) => {
                lastEncodeAt = Some(encodeStart);
                if encoder.queuedFrames() > 0 {
                    // VT 已接收帧，后续在 pollPendingOutput 收取，避免重复请求 IDR。
                    continue;
                }
                if cfg!(target_os = "linux") {
                    // 软件编码器为控制码率跳过本帧；静止后也要在下一帧间隔重试最新画面。
                    hasPendingRawFrame = true;
                } else {
                    delayedPollRemaining = 15;
                }
                if encodeKeyframe {
                    forceKeyframe.store(true, Ordering::Release);
                }
            }
            Err(err) => {
                consecutiveEncodeErrors += 1;
                encoder.requestKeyframe();
                forceKeyframe.store(true, Ordering::Release);
                if consumingPendingRaw {
                    hasPendingRawFrame = true;
                }
                if consecutiveEncodeErrors >= maxConsecutiveEncodeErrors {
                    if codecs.len() > 1 {
                        codecs.remove(0);
                        switchCodec = true;
                        continue 'capture;
                    }
                    if cfg!(windows)
                        && !software
                        && encoder.isHardware()
                        && codec == VideoCodec::H264
                    {
                        software = true;
                        switchCodec = true;
                        continue 'capture;
                    }
                    let _ = eventTx.send(CaptureError {
                        code: "encode_failed".to_owned(),
                        message: err,
                    });
                    break;
                }
            }
        }
    }
}

fn nextMonotonicTimestampUs(sessionStart: Instant, lastTimestampUs: &mut u64) -> u64 {
    let raw = sessionStart.elapsed().as_micros().min(u128::from(u64::MAX)) as u64;
    let next = if raw <= *lastTimestampUs {
        lastTimestampUs.saturating_add(1)
    } else {
        raw
    };
    *lastTimestampUs = next;
    next
}

// ============================================================================
// 媒体工作进程主循环
// ============================================================================

struct MediaRuntimeInfo {
    displays: Vec<DisplayWire>,
    codec: VideoCodec,
    displayId: Option<String>,
    gpuInput: AtomicBool,
    #[cfg(target_os = "linux")]
    portalInput: Option<crate::wayland::PortalInput>,
    active: AtomicBool,
    bitrateApplied: AtomicBool,
    fpsLimit: AtomicUsize,
    rect: DisplayRect,
    encoderName: String,
    hardwareEncode: bool,
    captureBackend: String,
    width: u32,
    height: u32,
}

impl MediaRuntimeInfo {
    fn isActive(&self) -> bool {
        #[cfg(target_os = "linux")]
        if self.portalInput.as_ref().is_some_and(|input| !input.live()) {
            return false;
        }
        self.active.load(Ordering::Acquire)
    }
    fn new(
        capturer: &dyn ScreenCapturer,
        encoder: &dyn VideoEncoder,
        codec: VideoCodec,
    ) -> Arc<Self> {
        let (left, top, width, height) = capturer.desktopRect();
        Arc::new(Self {
            codec,
            displayId: capturer.displayId(),
            displays: displayList(),
            gpuInput: AtomicBool::new(false),
            #[cfg(target_os = "linux")]
            portalInput: capturer.portalInput(),
            active: AtomicBool::new(true),
            bitrateApplied: AtomicBool::new(true),
            fpsLimit: AtomicUsize::new(0),
            rect: DisplayRect {
                left,
                top,
                width,
                height,
            },
            encoderName: encoder.name().to_owned(),
            hardwareEncode: encoder.isHardware(),
            captureBackend: capturer.backendName().to_owned(),
            width: encoder.width(),
            height: encoder.height(),
        })
    }
}

struct StatsAccumulator {
    windowStart: Instant,
    windowFrames: u64,
    windowBytes: u64,
    windowEncodeUs: u64,
    framesSentTotal: u64,
}

impl StatsAccumulator {
    fn new(now: Instant) -> Self {
        Self {
            windowStart: now,
            windowFrames: 0,
            windowBytes: 0,
            windowEncodeUs: 0,
            framesSentTotal: 0,
        }
    }

    fn recordFrame(&mut self, bytes: usize, encodeUs: u64) {
        self.framesSentTotal = self.framesSentTotal.saturating_add(1);
        self.windowFrames = self.windowFrames.saturating_add(1);
        self.windowBytes = self.windowBytes.saturating_add(bytes as u64);
        self.windowEncodeUs = self.windowEncodeUs.saturating_add(encodeUs);
    }

    fn takeWindowIfDue(&mut self, now: Instant) -> Option<(f64, u64, f64, u64)> {
        let elapsed = now.saturating_duration_since(self.windowStart);
        if elapsed < statsReportInterval {
            return None;
        }
        let secs = elapsed.as_secs_f64().max(0.001);
        let fps = if self.windowFrames == 0 {
            0.0
        } else {
            ((self.windowFrames as f64 / secs) * 10.0).round() / 10.0
        };
        let bitrateBps = if self.windowBytes == 0 {
            0
        } else {
            ((self.windowBytes as f64 * 8.0) / secs).round() as u64
        };
        let encodeMs = if self.windowFrames == 0 {
            0.0
        } else {
            (((self.windowEncodeUs as f64 / self.windowFrames as f64) / 1000.0) * 100.0).round()
                / 100.0
        };
        let total = self.framesSentTotal;
        self.windowStart = now;
        self.windowFrames = 0;
        self.windowBytes = 0;
        self.windowEncodeUs = 0;
        Some((fps, bitrateBps, encodeMs, total))
    }
}

struct WorkerState {
    session: WebRtcSession,
    displayId: Option<String>,
    plan: SharedPlan,
    allowVirtualDisplay: bool,
    lastDisplayRequest: Option<Instant>,
    quality: Quality,
    lastRefresh: Option<Instant>,
    pointerSeq: u64,
    inputFence: u64,
    pendingMove: Option<(u64, f64, f64)>,
    viewportWidth: u32,
    viewportHeight: u32,
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    sleepGuard: Option<SleepInhibitGuard>,
    pipeline: Option<CapturePipeline>,
    mediaInfo: Option<Arc<MediaRuntimeInfo>>,
    verifiedRemoteFp: Option<String>,
    mediaPath: String,
    clientRelayBytes: Option<u64>,
    sessionMode: SessionMode,
    controlAllowed: bool,
    hostPausedControl: bool,
    pendingPinChallenge: Option<PinChallengeSpec>,
    pinVerified: bool,
    pinChallengeSent: bool,
    pinAuthStartedAt: Option<Instant>,
    inputInjector: InputInjector,
    startedAt: Instant,
    everConnected: bool,
    hostConnectedReported: bool,
    controlReadySent: bool,
    streamId: u32,
    presentedStream: u32,
    requireFrameAck: bool,
    switchingScreen: bool,
    pendingDisplay: Option<ControlOutbound>,
    nextControlRetry: Instant,
    viewerSupportsAbsCaptureTime: bool,
    disconnectedSince: Option<Instant>,
    stats: StatsAccumulator,
    exitReason: Option<String>,
    notifyPeerDisconnect: bool,
    cursorSeparated: Arc<AtomicBool>,
    cursorShapesSent: SentShapeIds,
    pendingCursor: Option<CursorUpdate>,
    lastCursorStateAt: Option<Instant>,
}

impl WorkerState {
    fn releaseInput(&mut self) {
        self.pendingMove = None;
        self.inputInjector.releaseAll();
    }

    fn canAcceptInput(&self) -> bool {
        self.pinVerified
            && self.controlReadySent
            && !self.switchingScreen
            && self.pendingDisplay.is_none()
            && (!self.requireFrameAck || self.presentedStream == self.streamId)
            && !self
                .pipeline
                .as_ref()
                .is_some_and(CapturePipeline::encodeTimedOut)
            && self.mediaInfo.as_ref().is_some_and(|info| info.isActive())
            && self.session.isConnected()
            && self.sessionMode == SessionMode::Control
            && self.controlAllowed
            && !self.hostPausedControl
    }

    fn ensureCapturePipelineStarted(&mut self) {
        if !self.pinVerified || !self.session.isConnected() || self.pipeline.is_some() {
            return;
        }
        let codecs = self.session.videoCodecs();
        if codecs.is_empty() {
            return;
        }
        self.plan.lock().unwrap_or_else(|e| e.into_inner()).codecs = codecs;
        self.quality.setPath(self.session.mediaPath());
        match CapturePipeline::start(CapturePipelineConfig {
            #[cfg(target_os = "macos")]
            encodeWatch: Default::default(),
            plan: Arc::clone(&self.plan),
            controlAllowed: self.controlAllowed && !self.hostPausedControl,
            displayId: self.displayId.clone(),
            limits: self.session.videoLimits(),
            target: Arc::clone(&self.quality.target),
            cursorSeparated: Arc::clone(&self.cursorSeparated),
        }) {
            Ok(pipe) => {
                #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
                {
                    self.sleepGuard = Some(SleepInhibitGuard::acquire());
                }
                self.pipeline = Some(pipe);
            }
            Err(err) => {
                let _ = emitHost(&WorkerToHost::Error {
                    code: "capture_thread_failed".to_owned(),
                    message: err,
                });
                self.exitReason = Some("capture_thread_failed".to_owned());
            }
        }
    }

    fn maybeSendPinChallenge(&mut self) {
        if self.pinVerified || self.pinChallengeSent {
            return;
        }
        if !self.session.isConnected() || !self.session.isControlOpen() {
            return;
        }
        let Some(spec) = self.pendingPinChallenge.as_ref() else {
            return;
        };
        if self.pinAuthStartedAt.is_none() {
            self.pinAuthStartedAt = Some(Instant::now());
        }
        let msg = ControlOutbound::PinChallenge {
            challenge: spec.challenge.clone(),
            saltHex: spec.saltHex.clone(),
            iterations: spec.iterations,
        };
        if let Ok((sent, events)) = self.session.sendControl(&msg) {
            if sent {
                self.pinChallengeSent = true;
            }
            self.handleWebRtcEvents(events);
        }
    }

    fn streamInfo(&self, info: &MediaRuntimeInfo) -> StreamInfo {
        StreamInfo {
            streamId: self.streamId,
            displayId: info.displayId.clone(),
            displays: info.displays.clone(),
            virtualDisplay: self.allowVirtualDisplay && self.controlAllowed,
            codec: info.codec.asStr().to_owned(),
            gpuInput: info.gpuInput.load(Ordering::Acquire),
            encoder: info.encoderName.clone(),
            hardware: info.hardwareEncode,
            backend: info.captureBackend.clone(),
            rtpTimestamp: self.session.lastVideoTimestamp(),
        }
    }

    fn notifyViewer(&mut self, message: ControlOutbound) {
        if matches!(
            message,
            ControlOutbound::DisplayChanged { .. } | ControlOutbound::DisplayRejected { .. }
        ) {
            // 保留最新的有效屏幕描述。背压期间拒绝输入，旧屏幕描述不覆盖新画面。
            if self.pendingDisplay.is_none()
                || matches!(message, ControlOutbound::DisplayChanged { .. })
            {
                self.pendingDisplay = Some(message);
            }
            self.nextControlRetry = Instant::now();
        } else if self.session.isControlOpen()
            && let Ok((_, events)) = self.session.sendControl(&message)
        {
            self.handleWebRtcEvents(events);
        }
    }

    fn flushDisplayState(&mut self) {
        let now = Instant::now();
        if now < self.nextControlRetry || !self.session.isControlOpen() {
            return;
        }
        self.nextControlRetry = now + Duration::from_millis(40);
        if !self.controlReadySent {
            self.maybeSendReadyAndConnected();
            return;
        }
        let Some(message) = self.pendingDisplay.as_ref() else {
            return;
        };
        if let Ok((accepted, events)) = self.session.sendControl(message) {
            if accepted {
                self.pendingDisplay = None;
                self.switchingScreen = false;
            }
            self.handleWebRtcEvents(events);
        }
    }

    fn maybeSendReadyAndConnected(&mut self) {
        if !self.pinVerified {
            return;
        }
        let (Some(remoteFp), Some(info)) =
            (self.verifiedRemoteFp.as_ref(), self.mediaInfo.as_ref())
        else {
            return;
        };
        self.mediaPath = self.session.mediaPath().to_owned();

        if !self.hostConnectedReported {
            self.hostConnectedReported = true;
            if !emitHost(&WorkerToHost::Connected {
                remoteFingerprint: remoteFp.clone(),
                mediaPath: self.mediaPath.clone(),
                encoder: info.encoderName.clone(),
                hardwareEncode: info.hardwareEncode,
                captureBackend: info.captureBackend.clone(),
            }) {
                self.exitReason = Some("host_pipe_closed".to_owned());
                return;
            }
        }

        if self.session.isControlOpen() && !self.controlReadySent {
            let readyMsg = ControlOutbound::Ready {
                video: self.streamInfo(info),
                feedbackVersion: 1,
                pointerSequence: true,
                mode: self.sessionMode,
                controlAllowed: self.controlAllowed,
                hostPausedControl: self.hostPausedControl,
                mediaPath: self.mediaPath.clone(),
                hostFingerprint: self.session.hostFingerprint().to_owned(),
                encoder: info.encoderName.clone(),
                hardwareEncode: info.hardwareEncode,
                captureBackend: info.captureBackend.clone(),
                absCaptureTime: self.session.absCaptureTimeNegotiated(),
                width: info.width,
                height: info.height,
            };
            match self.session.sendControl(&readyMsg) {
                Ok((true, events)) => {
                    self.controlReadySent = true;
                    self.handleWebRtcEvents(events);
                }
                Ok((false, events)) => {
                    self.handleWebRtcEvents(events);
                }
                Err(_) => {}
            }
        }
    }

    fn handleWebRtcEvents(&mut self, events: Vec<WebRtcEvent>) {
        for ev in events {
            if self.exitReason.is_some() {
                break;
            }
            match ev {
                WebRtcEvent::LocalCandidate(cand) => {
                    if !emitHost(&WorkerToHost::Candidate {
                        candidate: cand.candidate,
                        sdpMid: cand.sdpMid,
                        sdpMLineIndex: cand.sdpMLineIndex,
                    }) {
                        self.exitReason = Some("host_pipe_closed".to_owned());
                        return;
                    }
                }
                WebRtcEvent::Connected {
                    remoteFingerprint,
                    mediaPath,
                } => {
                    self.everConnected = true;
                    self.verifiedRemoteFp = Some(remoteFingerprint);
                    self.mediaPath = mediaPath;
                    self.disconnectedSince = None;

                    // 严格在 DTLS 握手完成且远端指纹校验通过、且无人值守 PIN 已通过之后才启动采集与编码线程！
                    if self.pinVerified {
                        self.ensureCapturePipelineStarted();
                        if self.exitReason.is_some() {
                            return;
                        }
                        self.maybeSendReadyAndConnected();
                    } else {
                        if self.pinAuthStartedAt.is_none() {
                            self.pinAuthStartedAt = Some(Instant::now());
                        }
                        self.maybeSendPinChallenge();
                    }
                }
                WebRtcEvent::VideoReport { loss, rttMs } => {
                    if self.pinVerified && self.hostConnectedReported {
                        self.quality.transport(loss, rttMs);
                    }
                }
                WebRtcEvent::MediaPathChanged(newPath) => {
                    self.quality.setPath(&newPath);
                    self.mediaPath = newPath.clone();
                    if self.hostConnectedReported
                        && !emitHost(&WorkerToHost::MediaPathChanged {
                            mediaPath: newPath.clone(),
                        })
                    {
                        self.exitReason = Some("host_pipe_closed".to_owned());
                        return;
                    }
                    if self.controlReadySent
                        && self.session.isControlOpen()
                        && let Ok((_, more)) = self
                            .session
                            .sendControl(&ControlOutbound::MediaPathChanged { mediaPath: newPath })
                    {
                        self.handleWebRtcEvents(more);
                    }
                }
                WebRtcEvent::FingerprintMismatch { .. } => {
                    let _ = emitHost(&WorkerToHost::Error {
                        code: "fingerprint_mismatch".to_owned(),
                        message: "DTLS 握手查看端证书指纹与期望不符，已拒绝推流并断开".to_owned(),
                    });
                    self.exitReason = Some("fingerprint_mismatch".to_owned());
                    return;
                }
                WebRtcEvent::ControlOpen => {
                    if !emitHost(&WorkerToHost::ControlOpen) {
                        self.exitReason = Some("host_pipe_closed".to_owned());
                        return;
                    }
                    if self.pinVerified {
                        self.maybeSendReadyAndConnected();
                        self.requestRefresh();
                    } else {
                        self.maybeSendPinChallenge();
                    }
                }
                WebRtcEvent::ControlClosed => {
                    self.controlReadySent = false;
                    self.pendingDisplay = None;
                    self.switchingScreen = false;
                    self.presentedStream = 0;
                    self.releaseInput();
                }
                WebRtcEvent::ControlMessage(msg) => {
                    self.handleControlInbound(msg);
                }
                WebRtcEvent::CursorOpen => {
                    self.cursorSeparated.store(true, Ordering::Release);
                    self.cursorShapesSent.clear();
                    self.pendingCursor = None;
                    self.lastCursorStateAt = None;
                }
                WebRtcEvent::CursorClosed => {
                    self.cursorSeparated.store(false, Ordering::Release);
                    self.cursorShapesSent.clear();
                    self.pendingCursor = None;
                    self.lastCursorStateAt = None;
                }
                WebRtcEvent::InputOpen | WebRtcEvent::PointerOpen => {}
                WebRtcEvent::InputClosed | WebRtcEvent::PointerClosed => {
                    self.releaseInput();
                }
                WebRtcEvent::InputMessage(msg) => {
                    // ACK 与点击共用可靠有序输入通道。确认新画面之前，所有旧屏迟到的点击一律丢弃。
                    if let InputInbound::FramePresented { streamId, seq } = msg {
                        if self.pinVerified
                            && self.controlReadySent
                            && self.streamId == streamId
                            && self.pendingDisplay.is_none()
                            && !self.switchingScreen
                        {
                            self.presentedStream = streamId;
                            self.inputFence = self.inputFence.max(seq);
                            self.pointerSeq = self.pointerSeq.max(seq);
                            self.pendingMove = None;
                        }
                        continue;
                    }
                    // 只用可靠事件推进顺序，即使当前暂停输入也要消费 releaseAll 的序号。
                    let fence = match &msg {
                        InputInbound::MouseButton { seq, .. }
                        | InputInbound::Wheel { seq, .. }
                        | InputInbound::ReleaseAll { seq } => *seq,
                        _ => None,
                    };
                    if let Some(seq) = fence {
                        self.inputFence = self.inputFence.max(seq);
                        self.pointerSeq = self.pointerSeq.max(seq);
                    }
                    if !self.canAcceptInput() {
                        self.pendingMove = None;
                        continue;
                    }
                    match msg {
                        InputInbound::FramePresented { .. } => continue,
                        InputInbound::Key { code, pressed } => {
                            self.inputInjector.injectKey(&code, pressed)
                        }
                        InputInbound::MouseButton {
                            button,
                            pressed,
                            x,
                            y,
                            ..
                        } => {
                            self.inputInjector.injectMouseButton(button, pressed, x, y);
                        }
                        InputInbound::Wheel {
                            deltaX,
                            deltaY,
                            x,
                            y,
                            ..
                        } => {
                            self.inputInjector.injectWheel(deltaX, deltaY, x, y);
                        }
                        InputInbound::Text { text } => self.inputInjector.injectText(&text),
                        InputInbound::ReleaseAll { .. } => self.inputInjector.releaseAll(),
                    }
                    if let Some((after, x, y)) = self.pendingMove
                        && after <= self.inputFence
                    {
                        self.pendingMove = None;
                        if after == self.inputFence {
                            self.inputInjector.injectPointerMove(x, y);
                        }
                    }
                }
                WebRtcEvent::PointerMessage(PointerInbound::Move {
                    x,
                    y,
                    seq,
                    afterInput,
                }) => {
                    if !self.canAcceptInput() || !x.is_finite() || !y.is_finite() {
                        continue;
                    }
                    if let Some(n) = seq {
                        if n <= self.pointerSeq {
                            continue;
                        }
                        self.pointerSeq = n;
                        // 移动先于依赖的点击、抬键或滚轮到达时只暂存最新一个位置。
                        if let Some(after) = afterInput
                            && after > self.inputFence
                        {
                            self.pendingMove = Some((after, x, y));
                            continue;
                        }
                    }
                    self.pendingMove = None;
                    self.inputInjector.injectPointerMove(x, y);
                }
                WebRtcEvent::KeyframeRequested => {
                    if self.pinVerified {
                        self.ensureCapturePipelineStarted();
                        self.requestRefresh();
                        if self.session.isControlOpen() {
                            self.maybeSendReadyAndConnected();
                        }
                    }
                }
                WebRtcEvent::IceStateChanged(state) => match state {
                    IceConnectionState::Connected | IceConnectionState::Completed => {
                        self.disconnectedSince = None;
                        self.mediaPath = self.session.mediaPath().to_owned();
                    }
                    IceConnectionState::Disconnected => {
                        self.releaseInput();
                        if self.disconnectedSince.is_none() {
                            self.disconnectedSince = Some(Instant::now());
                        }
                    }
                    IceConnectionState::New | IceConnectionState::Checking => {}
                },
                WebRtcEvent::Closed => {
                    self.releaseInput();
                    self.exitReason = Some("peer_closed".to_owned());
                    return;
                }
            }
        }
    }

    // 客户端 ready、手动刷新和 RTCP PLI 共用限流。内部编码错误和换屏恢复不受限制。
    fn requestRefresh(&mut self) {
        if !self.pinVerified || !self.session.isConnected() {
            return;
        }
        if let Some(pipe) = &self.pipeline
            && self
                .lastRefresh
                .is_none_or(|at| at.elapsed() >= Duration::from_millis(300))
        {
            pipe.requestKeyframe();
            self.lastRefresh = Some(Instant::now());
        }
    }

    fn handleControlInbound(&mut self, msg: ControlInbound) {
        match msg {
            ControlInbound::Ready {
                viewerVersion: _,
                frameAck,
                supportsAbsCaptureTime,
            } => {
                self.requireFrameAck |= frameAck;
                if let Some(supported) = supportsAbsCaptureTime {
                    self.viewerSupportsAbsCaptureTime = supported;
                }
                if self.pinVerified {
                    self.maybeSendReadyAndConnected();
                    self.requestRefresh();
                } else {
                    self.maybeSendPinChallenge();
                }
            }
            ControlInbound::Viewport {
                width,
                height,
                dpr,
                original,
            } => {
                if let Some(view) = Viewport::fromCss(width, height, dpr, original) {
                    self.viewportWidth = view.width;
                    self.viewportHeight = view.height;
                    self.plan.lock().unwrap_or_else(|e| e.into_inner()).viewport = view;
                }
            }
            ControlInbound::PreferH264 => {
                if self.pinVerified
                    && self.controlReadySent
                    && self.session.videoCodecs().contains(&VideoCodec::H264)
                {
                    self.plan.lock().unwrap_or_else(|e| e.into_inner()).codecs =
                        vec![VideoCodec::H264];
                }
            }
            ControlInbound::ListDisplays => {
                if self.pinVerified
                    && self.controlReadySent
                    && !isPortal()
                    && self
                        .lastDisplayRequest
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(500))
                {
                    self.lastDisplayRequest = Some(Instant::now());
                    self.notifyViewer(ControlOutbound::Displays {
                        displays: displayList(),
                    });
                }
            }
            ControlInbound::SelectDisplay { displayId } => {
                if !self.pinVerified || !self.controlReadySent || !self.session.isConnected() {
                    return;
                }
                if self.switchingScreen || self.pendingDisplay.is_some() {
                    return;
                }
                if !self.requireFrameAck
                    || isPortal()
                    || displayId.len() > 256
                    || displayId.is_empty()
                    || (displayId == "virtual"
                        && !(self.allowVirtualDisplay && self.canAcceptInput()))
                {
                    self.notifyViewer(ControlOutbound::DisplayRejected {
                        message: "当前会话不允许选择该显示器".into(),
                    });
                    return;
                }
                self.releaseInput();
                self.switchingScreen = true;
                self.plan.lock().unwrap_or_else(|e| e.into_inner()).switch = Some(displayId);
            }
            ControlInbound::PinProof { proof } => {
                if !self.pinVerified && !emitHost(&WorkerToHost::PinProof { proof }) {
                    self.exitReason = Some("host_pipe_closed".to_owned());
                }
            }
            ControlInbound::SetMode { mode } => {
                if !self.pinVerified {
                    return;
                }
                let nextMode = if mode == SessionMode::Control
                    && self.controlAllowed
                    && !self.hostPausedControl
                {
                    SessionMode::Control
                } else {
                    SessionMode::ViewOnly
                };
                if nextMode != SessionMode::Control {
                    self.releaseInput();
                }
                self.sessionMode = nextMode;
                if !emitHost(&WorkerToHost::ModeChanged {
                    controlAllowed: self.controlAllowed,
                    mode: nextMode,
                    hostPausedControl: self.hostPausedControl,
                }) {
                    self.exitReason = Some("host_pipe_closed".to_owned());
                    return;
                }
                if self.session.isControlOpen()
                    && let Ok((_, events)) =
                        self.session.sendControl(&ControlOutbound::ModeChanged {
                            mode: nextMode,
                            hostPausedControl: self.hostPausedControl,
                            byHost: Some(false),
                        })
                {
                    self.handleWebRtcEvents(events);
                }
            }
            ControlInbound::RequestKeyframe => {
                self.requestRefresh();
            }
            ControlInbound::Ping { ts } => {
                if let Ok((_, events)) = self.session.sendControl(&ControlOutbound::Pong { ts }) {
                    self.handleWebRtcEvents(events);
                }
            }
            ControlInbound::ClientStats { relayBytes, video } => {
                if !self.pinVerified || !self.controlReadySent {
                    return;
                }
                if let Some(report) = video {
                    self.quality.receiver(report);
                }
                if let Some(bytes) = relayBytes {
                    self.clientRelayBytes = Some(bytes);
                }
            }
            ControlInbound::Disconnect { reason } => {
                let clean = reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("viewer_disconnected")
                    .to_owned();
                self.notifyPeerDisconnect = false;
                self.exitReason = Some(clean);
            }
        }
    }

    fn handleHostCommand(&mut self, cmd: HostToWorker) {
        match cmd {
            HostToWorker::Init { .. } => {
                // 会话已初始化，忽略重复 Init 并立刻丢弃内部数据。
            }
            HostToWorker::AddCandidates { candidates } => {
                for cand in &candidates {
                    match self.session.addRemoteCandidate(cand) {
                        Ok(events) => self.handleWebRtcEvents(events),
                        Err(err) => {
                            let _ = emitHost(&WorkerToHost::Error {
                                code: "candidate_error".to_owned(),
                                message: err,
                            });
                            self.exitReason = Some("candidate_error".to_owned());
                            return;
                        }
                    }
                    if self.exitReason.is_some() {
                        return;
                    }
                }
            }
            HostToWorker::Reoffer {
                offerSdp,
                expectedViewerFingerprint,
            } => match self
                .session
                .acceptReoffer(&offerSdp, &expectedViewerFingerprint)
            {
                Ok((answerSdp, localCandidates, events)) => {
                    if !emitHost(&WorkerToHost::Answer {
                        sdp: answerSdp,
                        hostFingerprint: self.session.hostFingerprint().to_owned(),
                    }) {
                        self.exitReason = Some("host_pipe_closed".to_owned());
                        return;
                    }
                    for cand in localCandidates {
                        if !emitHost(&WorkerToHost::Candidate {
                            candidate: cand.candidate,
                            sdpMid: cand.sdpMid,
                            sdpMLineIndex: cand.sdpMLineIndex,
                        }) {
                            self.exitReason = Some("host_pipe_closed".to_owned());
                            return;
                        }
                    }
                    if let Some(pipe) = self.pipeline.as_ref() {
                        pipe.requestKeyframe();
                    }
                    self.handleWebRtcEvents(events);
                }
                Err(err) => {
                    let code = if err.contains("指纹") {
                        "fingerprint_mismatch"
                    } else {
                        "reoffer_failed"
                    };
                    let _ = emitHost(&WorkerToHost::Error {
                        code: code.to_owned(),
                        message: err,
                    });
                    self.exitReason = Some(code.to_owned());
                }
            },
            HostToWorker::SetRelaySource { source } => {
                let events = self.session.setRelaySource(source);
                self.handleWebRtcEvents(events);
            }
            HostToWorker::RefreshIceServers { iceServers } => {
                if self.session.isControlOpen()
                    && let Ok((_, events)) = self
                        .session
                        .sendControl(&ControlOutbound::IceServersRefresh { iceServers })
                {
                    self.handleWebRtcEvents(events);
                }
            }
            HostToWorker::PinAuthResult {
                ok,
                mode,
                controlAllowed,
                message,
                nextChallenge,
                retryAfterSecs,
                remainingAttempts,
                closeSession,
            } => {
                if ok {
                    self.pinVerified = true;
                    self.pinAuthStartedAt = None;
                    self.controlAllowed =
                        controlAllowed && self.inputInjector.controlIssue().is_none();
                    self.sessionMode = if self.controlAllowed && !self.hostPausedControl {
                        mode
                    } else {
                        SessionMode::ViewOnly
                    };
                    if self.session.isControlOpen()
                        && let Ok((_, events)) =
                            self.session.sendControl(&ControlOutbound::PinResult {
                                ok: true,
                                mode: self.sessionMode,
                                controlAllowed: self.controlAllowed,
                                message,
                                nextChallenge: None,
                                retryAfterSecs: None,
                                remainingAttempts: None,
                            })
                    {
                        self.handleWebRtcEvents(events);
                    }
                    self.ensureCapturePipelineStarted();
                } else {
                    if let (Some(next), Some(spec)) =
                        (nextChallenge.as_ref(), self.pendingPinChallenge.as_mut())
                    {
                        spec.challenge = next.clone();
                    }
                    if self.session.isControlOpen()
                        && let Ok((_, events)) =
                            self.session.sendControl(&ControlOutbound::PinResult {
                                ok: false,
                                mode: SessionMode::ViewOnly,
                                controlAllowed: false,
                                message,
                                nextChallenge,
                                retryAfterSecs,
                                remainingAttempts,
                            })
                    {
                        self.handleWebRtcEvents(events);
                    }
                    if closeSession {
                        self.notifyPeerDisconnect = true;
                        self.exitReason = Some(if retryAfterSecs.is_some() {
                            "pin_locked".to_owned()
                        } else {
                            "pin_rejected".to_owned()
                        });
                    }
                }
            }
            HostToWorker::SetMode {
                mode,
                hostPausedControl,
            } => {
                self.hostPausedControl = hostPausedControl;
                if !hostPausedControl && mode == SessionMode::Control {
                    self.controlAllowed &= self.inputInjector.controlIssue().is_none();
                }
                let nextMode = if self.pinVerified && self.controlAllowed && !self.hostPausedControl
                {
                    mode
                } else {
                    SessionMode::ViewOnly
                };
                if nextMode != SessionMode::Control {
                    self.releaseInput();
                }
                self.sessionMode = nextMode;
                if !emitHost(&WorkerToHost::ModeChanged {
                    controlAllowed: self.controlAllowed,
                    mode: nextMode,
                    hostPausedControl: self.hostPausedControl,
                }) {
                    self.exitReason = Some("host_pipe_closed".to_owned());
                    return;
                }
                if self.session.isControlOpen()
                    && let Ok((_, events)) =
                        self.session.sendControl(&ControlOutbound::ModeChanged {
                            mode: nextMode,
                            hostPausedControl: self.hostPausedControl,
                            byHost: Some(true),
                        })
                {
                    self.handleWebRtcEvents(events);
                }
            }
            HostToWorker::RequestKeyframe => {
                if let Some(pipe) = self.pipeline.as_ref() {
                    pipe.requestKeyframe();
                }
            }
            HostToWorker::Stop { reason } => {
                let clean = if reason.trim().is_empty() {
                    "host_stopped".to_owned()
                } else {
                    reason.trim().to_owned()
                };
                self.notifyPeerDisconnect = clean != "host_pipe_closed";
                self.exitReason = Some(clean);
            }
        }
    }

    fn drainCaptureEvents(&mut self) -> bool {
        if self.mediaInfo.as_ref().is_some_and(|info| !info.isActive()) {
            self.releaseInput();
            self.mediaInfo = None;
        }
        let Some(pipe) = self.pipeline.as_ref() else {
            return false;
        };
        let CaptureError { code, message } = if pipe.encodeTimedOut() {
            self.releaseInput();
            self.mediaInfo = None;
            CaptureError {
                code: "encode_failed".into(),
                message: "视频编码无响应，已停止远程控制".into(),
            }
        } else if let Ok(error) = pipe.eventRx.try_recv() {
            error
        } else {
            return false;
        };
        if code == "display_rejected" {
            self.notifyViewer(ControlOutbound::DisplayRejected { message });
            return true;
        }
        if self.session.isControlOpen() {
            let _ = self.session.sendControl(&ControlOutbound::Error {
                code: code.clone(),
                message: message.clone(),
            });
        }
        let _ = emitHost(&WorkerToHost::Error {
            code: code.clone(),
            message,
        });
        self.notifyPeerDisconnect = false;
        self.exitReason = Some(code);
        true
    }

    fn pumpCursor(&mut self, now: Instant) -> bool {
        let separated = self.cursorSeparated.load(Ordering::Acquire);
        if let Some(pipe) = self.pipeline.as_ref() {
            while let Ok(update) = pipe.cursorRx.try_recv() {
                if separated && update.source.isActive() {
                    self.pendingCursor = Some(update);
                }
            }
        }
        if !separated || !self.session.isCursorOpen() || self.pendingCursor.is_none() {
            return false;
        }
        if self
            .lastCursorStateAt
            .is_some_and(|prev| now.saturating_duration_since(prev) < cursorStateThrottleInterval)
        {
            return false;
        }

        let Some(pending) = self.pendingCursor.take() else {
            return false;
        };

        if !pending.source.isActive() {
            return false;
        }
        if !self
            .mediaInfo
            .as_ref()
            .is_some_and(|info| Arc::ptr_eq(info, &pending.source))
        {
            self.pendingCursor = Some(pending);
            return false;
        }
        let mut didWork = false;
        if let Some(shape) = pending.shape.as_ref()
            && !self.cursorShapesSent.contains(&shape.id)
        {
            let msg = CursorOutbound::Shape {
                id: shape.id.clone(),
                width: shape.width,
                height: shape.height,
                hotX: shape.hotX,
                hotY: shape.hotY,
                png: shape.pngBase64.clone(),
            };
            match self.session.sendCursor(&msg) {
                Ok((true, events)) => {
                    didWork = true;
                    self.cursorShapesSent.insert(shape.id.clone());
                    self.handleWebRtcEvents(events);
                }
                Ok((false, events)) => {
                    self.pendingCursor = Some(pending);
                    self.handleWebRtcEvents(events);
                    return didWork;
                }
                Err(_) => {
                    self.pendingCursor = Some(pending);
                    return didWork;
                }
            }
            if self.exitReason.is_some() || !self.session.isCursorOpen() {
                return didWork;
            }
        }

        let shapeId = pending.shape.as_ref().map(|s| s.id.clone());
        let stateMsg = CursorOutbound::State {
            visible: pending.visible,
            x: pending.x,
            y: pending.y,
            shapeId,
        };
        match self.session.sendCursor(&stateMsg) {
            Ok((true, events)) => {
                didWork = true;
                self.lastCursorStateAt = Some(now);
                self.handleWebRtcEvents(events);
            }
            Ok((false, events)) => {
                self.pendingCursor = Some(pending);
                self.handleWebRtcEvents(events);
            }
            Err(_) => {
                self.pendingCursor = Some(pending);
            }
        }
        didWork
    }

    fn sendFrameBatch(&mut self, first: OutgoingVideoFrame) {
        let second = self
            .pipeline
            .as_ref()
            .and_then(CapturePipeline::tryRecvFrame);

        match second {
            Some(newer) if newer.encoded.isKeyframe && !first.encoded.isKeyframe => {
                // 丢弃旧非关键帧，直接发送最新的关键帧以降低端到端延迟。
                self.sendSingleFrame(newer);
            }
            Some(newer) => {
                self.sendSingleFrame(first);
                if self.exitReason.is_none() {
                    self.sendSingleFrame(newer);
                }
            }
            None => {
                self.sendSingleFrame(first);
            }
        }
    }

    fn sendSingleFrame(&mut self, frame: OutgoingVideoFrame) {
        if !self.session.isConnected() {
            return;
        }
        if !frame.info.isActive() {
            return;
        }
        let first = self
            .mediaInfo
            .as_ref()
            .is_none_or(|info| !Arc::ptr_eq(info, &frame.info));
        if first && !frame.encoded.isKeyframe {
            if let Some(pipe) = &self.pipeline {
                pipe.requestKeyframe();
            }
            return;
        }
        let bytes = frame.encoded.data.len();
        let encodeUs = frame.encoded.encodeDurationUs;
        match self.session.sendVideoFrame(
            &frame.encoded,
            frame.capturedAt,
            frame.capturedSystemTime,
            frame.info.codec,
        ) {
            Ok((sent, events)) => {
                if sent {
                    self.stats.recordFrame(bytes, encodeUs);
                    if first && frame.info.isActive() {
                        // 首个关键帧已交给 WebRTC 后才上报就绪，并启用这块显示器的输入。
                        self.releaseInput();
                        self.streamId = self.streamId.wrapping_add(1).max(1);
                        self.inputInjector.setDisplayRect(frame.info.rect);
                        #[cfg(target_os = "linux")]
                        self.inputInjector
                            .bindPortal(frame.info.portalInput.clone());
                        if self.controlAllowed && self.inputInjector.controlIssue().is_some() {
                            self.controlAllowed = false;
                            self.sessionMode = SessionMode::ViewOnly;
                            let _ = emitHost(&WorkerToHost::ModeChanged {
                                mode: self.sessionMode,
                                hostPausedControl: self.hostPausedControl,
                                controlAllowed: false,
                            });
                        }
                        let (width, height) = (frame.info.width, frame.info.height);
                        self.mediaInfo = Some(Arc::clone(&frame.info));
                        if self.controlReadySent {
                            let video = self.streamInfo(&frame.info);
                            self.notifyViewer(ControlOutbound::DisplayChanged {
                                width,
                                height,
                                video,
                            });
                        } else {
                            self.maybeSendReadyAndConnected();
                        }
                    }
                } else if first && let Some(pipe) = &self.pipeline {
                    pipe.requestKeyframe();
                }
                self.handleWebRtcEvents(events);
            }
            Err(err) => {
                let _ = emitHost(&WorkerToHost::Error {
                    code: "rtp_send_failed".to_owned(),
                    message: err,
                });
                self.exitReason = Some("rtp_send_failed".to_owned());
            }
        }
    }

    fn maybeReportStats(&mut self, now: Instant) {
        if !self.session.isConnected() || !self.hostConnectedReported {
            return;
        }
        let Some((fps, bitrateBps, encodeMs, framesSent)) = self.stats.takeWindowIfDue(now) else {
            return;
        };
        let (width, height) = self
            .mediaInfo
            .as_ref()
            .map(|i| (i.width, i.height))
            .unwrap_or((self.viewportWidth, self.viewportHeight));

        if !emitHost(&WorkerToHost::Stats {
            fps,
            bitrateBps,
            encodeMs,
            width,
            height,
            framesSent,
            absCaptureTimeEnabled: self.session.absCaptureTimeNegotiated(),
            relayBytes: self.clientRelayBytes,
        }) {
            self.exitReason = Some("host_pipe_closed".to_owned());
            return;
        }

        self.quality.setPath(self.session.mediaPath());
        let target = self.quality.tick(fps, encodeMs);
        let fpsLimit = self
            .mediaInfo
            .as_ref()
            .map(|info| info.fpsLimit.load(Ordering::Acquire) as u32)
            .filter(|fps| *fps > 0)
            .unwrap_or(target.fps);
        let bitrateApplied = self
            .mediaInfo
            .as_ref()
            .is_some_and(|info| info.bitrateApplied.load(Ordering::Acquire));
        if self.session.isControlOpen()
            && let Ok((_, events)) = self.session.sendControl(&ControlOutbound::Stats {
                policy: VideoPolicy {
                    gpuInput: self
                        .mediaInfo
                        .as_ref()
                        .is_some_and(|info| info.gpuInput.load(Ordering::Acquire)),
                    targetBps: target.bitrateBps,
                    fpsLimit,
                    reason: self.quality.reason.to_owned(),
                    bitrateApplied,
                },
                fps,
                encodeMs,
                bitrateBps,
                framesSent,
            })
        {
            self.handleWebRtcEvents(events);
        }
    }

    fn finishAndCleanup(mut self) {
        self.releaseInput();

        let reason = self
            .exitReason
            .take()
            .unwrap_or_else(|| "session_closed".to_owned());

        if self.notifyPeerDisconnect && self.session.isControlOpen() {
            let _ = self.session.sendControl(&ControlOutbound::Disconnect {
                reason: reason.clone(),
            });
        }
        self.session.closeAndFlush();

        if let Some(mut pipe) = self.pipeline.take() {
            pipe.shutdown();
        }
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        let _ = self.sleepGuard.take();

        let _ = emitHost(&WorkerToHost::Closed { reason });
    }
}

/// 运行 `--coda-remote-desktop-worker` 独立媒体工作进程。
pub fn runSessionWorker() -> i32 {
    capture::initProcessDpiAwareness();
    let cmdRx = spawnStdinReader();

    let firstCmd = match cmdRx.recv() {
        Ok(cmd) => cmd,
        Err(_) => return 0,
    };

    let (
        hostCertDerBase64,
        hostKeyDerBase64,
        expectedViewerFingerprint,
        offerSdp,
        videoCodecs,
        allowVirtualDisplay,
        displayId,
        viewportWidth,
        viewportHeight,
        maxFps,
        bitrateBps,
        fixedUdpPort,
        stunServers,
        initialMode,
        controlAllowed,
        pinChallenge,
    ) = match firstCmd {
        HostToWorker::Init {
            sessionId: _,
            hostCertDerBase64,
            hostKeyDerBase64,
            expectedViewerFingerprint,
            offerSdp,
            videoCodecs,
            allowVirtualDisplay,
            displayId,
            viewportWidth,
            viewportHeight,
            maxFps,
            bitrateBps,
            fixedUdpPort,
            stunServers,
            initialMode,
            controlAllowed,
            pinChallenge,
        } => (
            hostCertDerBase64,
            hostKeyDerBase64,
            expectedViewerFingerprint,
            offerSdp,
            videoCodecs,
            allowVirtualDisplay,
            displayId,
            viewportWidth,
            viewportHeight,
            maxFps,
            bitrateBps,
            fixedUdpPort,
            stunServers,
            initialMode,
            controlAllowed,
            pinChallenge,
        ),
        HostToWorker::Stop { reason } => {
            let _ = emitHost(&WorkerToHost::Closed { reason });
            return 0;
        }
        _ => {
            let _ = emitHost(&WorkerToHost::Error {
                code: "protocol_error".to_owned(),
                message: "工作进程首条指令必须为 init".to_owned(),
            });
            let _ = emitHost(&WorkerToHost::Closed {
                reason: "protocol_error".to_owned(),
            });
            return 0;
        }
    };

    // 校验预期查看端指纹与 Offer 指纹完全一致。
    let expectedViewerNorm = match normalizeFingerprint(&expectedViewerFingerprint) {
        Ok(fp) => fp,
        Err(err) => {
            drop(hostKeyDerBase64);
            emitInitErrorAndClose("invalid_fingerprint", err);
            return 0;
        }
    };
    let offerFp = match extractSdpFingerprint(&offerSdp) {
        Ok(fp) => fp,
        Err(err) => {
            drop(hostKeyDerBase64);
            emitInitErrorAndClose("invalid_offer", err);
            return 0;
        }
    };
    if !fingerprintsMatch(&offerFp, &expectedViewerNorm) {
        drop(hostKeyDerBase64);
        emitInitErrorAndClose(
            "fingerprint_mismatch",
            "Offer SDP 查看端指纹与期望指纹不一致".to_owned(),
        );
        return 0;
    }

    let hostCertDer = match base64Std.decode(hostCertDerBase64.trim()) {
        Ok(bytes) if !bytes.is_empty() => bytes,
        _ => {
            drop(hostKeyDerBase64);
            emitInitErrorAndClose("invalid_host_cert", "宿主机 DTLS 证书编码无效".to_owned());
            return 0;
        }
    };
    let hostKeyDer = match base64Std.decode(hostKeyDerBase64.trim()) {
        Ok(bytes) if !bytes.is_empty() => Zeroizing::new(bytes),
        _ => {
            drop(hostKeyDerBase64);
            emitInitErrorAndClose("invalid_host_key", "宿主机 DTLS 私钥编码无效".to_owned());
            return 0;
        }
    };
    // Base64 私钥字符串解码后立即释放清零。
    drop(hostKeyDerBase64);

    let mut session = match WebRtcSession::new(
        hostCertDer,
        hostKeyDer,
        &expectedViewerNorm,
        fixedUdpPort,
        stunServers,
        &videoCodecs,
    ) {
        Ok(s) => s,
        Err(err) => {
            emitInitErrorAndClose("webrtc_init_failed", err);
            return 0;
        }
    };

    let (answerSdp, localCandidates, initialEvents) = match session.acceptOffer(&offerSdp) {
        Ok(res) => res,
        Err(err) => {
            emitInitErrorAndClose("offer_rejected", err);
            return 0;
        }
    };

    if !emitHost(&WorkerToHost::Answer {
        sdp: answerSdp,
        hostFingerprint: session.hostFingerprint().to_owned(),
    }) {
        return 0;
    }
    for cand in localCandidates {
        if !emitHost(&WorkerToHost::Candidate {
            candidate: cand.candidate,
            sdpMid: cand.sdpMid,
            sdpMLineIndex: cand.sdpMLineIndex,
        }) {
            return 0;
        }
    }

    let pinRequired = pinChallenge.is_some();
    let inputInjector = InputInjector::new(DisplayRect {
        left: 0,
        top: 0,
        width: viewportWidth.max(1),
        height: viewportHeight.max(1),
    });
    let controlAllowed = controlAllowed && inputInjector.controlIssue().is_none();
    let effectiveInitialMode = if controlAllowed {
        initialMode
    } else {
        SessionMode::ViewOnly
    };
    let startedAt = Instant::now();
    let mut state = WorkerState {
        plan: Arc::new(std::sync::Mutex::new(StreamPlan {
            viewport: Viewport {
                width: viewportWidth,
                height: viewportHeight,
                original: false,
            },
            switch: None,
            codecs: Vec::new(),
        })),
        lastDisplayRequest: None,
        allowVirtualDisplay: allowVirtualDisplay && virtualAvailable(),
        session,
        displayId,
        quality: Quality::new(bitrateBps, maxFps),
        lastRefresh: None,
        pointerSeq: 0,
        inputFence: 0,
        pendingMove: None,
        viewportWidth,
        viewportHeight,
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        sleepGuard: None,
        pipeline: None,
        mediaInfo: None,
        verifiedRemoteFp: None,
        mediaPath: "lan".to_owned(),
        clientRelayBytes: None,
        sessionMode: effectiveInitialMode,
        controlAllowed,
        hostPausedControl: false,
        pendingPinChallenge: pinChallenge,
        pinVerified: !pinRequired,
        pinChallengeSent: false,
        pinAuthStartedAt: None,
        inputInjector,
        startedAt,
        everConnected: false,
        hostConnectedReported: false,
        controlReadySent: false,
        streamId: 0,
        presentedStream: 0,
        requireFrameAck: false,
        switchingScreen: false,
        pendingDisplay: None,
        nextControlRetry: startedAt,
        viewerSupportsAbsCaptureTime: false,
        disconnectedSince: None,
        stats: StatsAccumulator::new(startedAt),
        exitReason: None,
        notifyPeerDisconnect: false,
        cursorSeparated: Arc::new(AtomicBool::new(false)),
        cursorShapesSent: SentShapeIds::new(),
        pendingCursor: None,
        lastCursorStateAt: None,
    };

    state.handleWebRtcEvents(initialEvents);

    while state.exitReason.is_none() {
        let mut didWork = false;

        // 1. 消费宿主 stdin 控制命令。
        loop {
            match cmdRx.try_recv() {
                Ok(cmd) => {
                    didWork = true;
                    state.handleHostCommand(cmd);
                    if state.exitReason.is_some() {
                        break;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    state.exitReason = Some("host_pipe_closed".to_owned());
                    break;
                }
            }
        }
        if state.exitReason.is_some() {
            break;
        }

        // 2. 消费采集线程失效与错误事件与光标增量更新。
        if state.drainCaptureEvents() {
            didWork = true;
        }
        if state.exitReason.is_some() {
            break;
        }
        state.flushDisplayState();
        if state.pumpCursor(Instant::now()) {
            didWork = true;
        }
        if state.exitReason.is_some() {
            break;
        }

        // 3. 推进 STUN 探测发送，接收 UDP 包并驱动 str0m。
        state.session.pollStun(Instant::now());
        match state.session.pollUdp() {
            Ok((count, events)) => {
                if count > 0 || !events.is_empty() {
                    didWork = true;
                }
                state.handleWebRtcEvents(events);
            }
            Err(err) => {
                let _ = emitHost(&WorkerToHost::Error {
                    code: "udp_error".to_owned(),
                    message: err,
                });
                state.exitReason = Some("udp_error".to_owned());
                break;
            }
        }
        if state.exitReason.is_some() {
            break;
        }

        // 4. 发送已就绪的编码帧（非阻塞先取）。
        let readyFrame = state
            .pipeline
            .as_ref()
            .and_then(CapturePipeline::tryRecvFrame);
        if let Some(frame) = readyFrame {
            didWork = true;
            state.sendFrameBatch(frame);
        }
        if state.exitReason.is_some() {
            break;
        }

        // 5. 按 str0m 下次到期时间推进定时器。
        let now = Instant::now();
        if now >= state.session.nextTimeout() {
            didWork = true;
            match state.session.handleTimeout(now) {
                Ok(events) => state.handleWebRtcEvents(events),
                Err(err) => {
                    let _ = emitHost(&WorkerToHost::Error {
                        code: "webrtc_timeout_error".to_owned(),
                        message: err,
                    });
                    state.exitReason = Some("webrtc_timeout_error".to_owned());
                    break;
                }
            }
        }
        if state.exitReason.is_some() {
            break;
        }

        // 6. 检查连接状态与每秒统计上报。
        if !state.session.isAlive() {
            state.exitReason = Some("webrtc_closed".to_owned());
            break;
        }
        if !state.everConnected
            && !state.session.isConnected()
            && now.saturating_duration_since(state.startedAt) >= initialConnectTimeout
        {
            let _ = emitHost(&WorkerToHost::Error {
                code: "connect_timeout".to_owned(),
                message: "等待查看端建立媒体通道超时".to_owned(),
            });
            state.exitReason = Some("connect_timeout".to_owned());
            break;
        }
        if !state.pinVerified
            && let Some(pinAt) = state.pinAuthStartedAt
            && now.saturating_duration_since(pinAt) >= pinAuthTimeout
        {
            if state.session.isControlOpen() {
                let _ = state.session.sendControl(&ControlOutbound::Error {
                    code: "pin_auth_timeout".to_owned(),
                    message: "无人值守密码验证超时，会话已断开".to_owned(),
                });
            }
            let _ = emitHost(&WorkerToHost::Error {
                code: "pin_auth_timeout".to_owned(),
                message: "无人值守密码验证超时".to_owned(),
            });
            state.notifyPeerDisconnect = true;
            state.exitReason = Some("pin_auth_timeout".to_owned());
            break;
        }
        if let Some(since) = state.disconnectedSince
            && now.saturating_duration_since(since) >= disconnectedGraceTimeout
        {
            state.exitReason = Some("ice_disconnected_timeout".to_owned());
            break;
        }
        state.maybeReportStats(now);
        if state.exitReason.is_some() {
            break;
        }

        // 7. 空闲时精准短等（上限 ≤ 5 ms）；采集管线启动后通过 frameRx.recv_timeout 实现有帧 0 ms 唤醒。
        if !didWork {
            let cap = if state.pipeline.is_some() {
                maxLoopWaitDuration
            } else {
                handshakeLoopWaitDuration
            };
            let wait = state
                .session
                .nextTimeout()
                .saturating_duration_since(Instant::now())
                .min(cap);

            if !wait.is_zero() {
                if let Some(pipe) = state.pipeline.as_ref() {
                    if let Some(frame) = pipe.recvFrameTimeout(wait) {
                        state.sendFrameBatch(frame);
                    }
                } else {
                    thread::sleep(wait);
                }
            }
        }
    }

    state.finishAndCleanup();
    0
}

fn emitInitErrorAndClose(code: &str, message: String) {
    let _ = emitHost(&WorkerToHost::Error {
        code: code.to_owned(),
        message,
    });
    let _ = emitHost(&WorkerToHost::Closed {
        reason: code.to_owned(),
    });
}

fn emitHost(msg: &WorkerToHost) -> bool {
    let Ok(line) = serde_json::to_string(msg) else {
        return false;
    };
    let stdout = io::stdout();
    let mut handle = stdout.lock();
    writeln!(handle, "{line}").is_ok() && handle.flush().is_ok()
}

fn spawnStdinReader() -> Receiver<HostToWorker> {
    let (tx, rx) = mpsc::channel::<HostToWorker>();
    let _ = thread::Builder::new()
        .name("coda-rd-worker-stdin".to_owned())
        .spawn(move || {
            let stdin = io::stdin();
            let mut reader = BufReader::new(stdin.lock());
            loop {
                match readLineBoundedZeroizing(&mut reader, maxStdinLineBytes) {
                    Ok(Some(lineBytes)) => {
                        let parsed = std::str::from_utf8(&lineBytes)
                            .ok()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .and_then(|s| serde_json::from_str::<HostToWorker>(s).ok());
                        // 立刻释放并清零原始 stdin 行缓冲（防止 Init 中的私钥残留在堆中）。
                        drop(lineBytes);
                        if let Some(cmd) = parsed {
                            let isStop = matches!(cmd, HostToWorker::Stop { .. });
                            if tx.send(cmd).is_err() || isStop {
                                break;
                            }
                        }
                    }
                    Ok(None) | Err(_) => {
                        let _ = tx.send(HostToWorker::Stop {
                            reason: "host_pipe_closed".to_owned(),
                        });
                        break;
                    }
                }
            }
        });
    rx
}

fn readLineBoundedZeroizing<R: BufRead>(
    reader: &mut R,
    maxBytes: usize,
) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let mut buf = Zeroizing::new(Vec::new());
    let mut oversized = false;
    loop {
        let available = match reader.fill_buf() {
            Ok(slice) => slice,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        if available.is_empty() {
            if buf.is_empty() && !oversized {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let chunk = &available[..pos];
            if !oversized && buf.len().saturating_add(chunk.len()) <= maxBytes {
                buf.extend_from_slice(chunk);
            } else {
                oversized = true;
            }
            reader.consume(pos + 1);
            break;
        }
        let len = available.len();
        if !oversized && buf.len().saturating_add(len) <= maxBytes {
            buf.extend_from_slice(available);
        } else {
            oversized = true;
        }
        reader.consume(len);
    }
    if oversized {
        buf.clear();
        return Ok(Some(buf));
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(Some(buf))
}
