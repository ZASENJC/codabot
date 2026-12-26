//! 远程桌面媒体工作进程与能力探测子进程的宿主侧监管客户端。
//!
//! - 沿用 `docExtract.rs` + `coda_core::supervisor::processGroup` 的进程隔离模式：
//!   经 `std::env::current_exe()` + `std::io::pipe()` + `env_clear()` 启动受限子进程，
//!   Windows 托管于独立 Job Object，Unix 托管于独立守护进程组。
//! - 宿主机 DTLS 私钥只经匿名 stdin 管道一次性随 `Init` 帧传入并立刻清零释放，
//!   绝不出现在命令行参数、环境变量、日志或临时文件中。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::remoteDesktop::{
    DisplayInfo, HostCapabilities, IceCandidateWire, IceServerConfig, MediaPath, PinChallengeSpec,
    RelaySource, SessionMode, VideoCodec,
};
use coda_core::supervisor::processGroup;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    io::{self, BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc as stdMpsc,
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc as tokioMpsc;
use zeroize::Zeroizing;

/// 启动媒体工作进程的隐藏命令行参数（与 `coda_remote_desktop::workerArg` 一致）。
pub const workerArg: &str = "--coda-remote-desktop-worker";

/// 短生命周期能力探测子进程的隐藏命令行参数（与 `coda_remote_desktop::probeArg` 一致）。
pub const probeArg: &str = "--coda-remote-desktop-probe";

const probeTimeout: Duration = Duration::from_secs(5);
const gracefulStopTimeout: Duration = Duration::from_millis(400);
const pollInterval: Duration = Duration::from_millis(15);
const maxProbeOutputBytes: usize = 256 * 1024;
const maxWorkerLineBytes: usize = 512 * 1024;

#[cfg(windows)]
const allowedEnvKeys: &[&str] = &[
    "SystemRoot",
    "SYSTEMROOT",
    "WINDIR",
    "TEMP",
    "TMP",
    "LOCALAPPDATA",
    "ProgramData",
    "SystemDrive",
];

#[cfg(unix)]
const allowedEnvKeys: &[&str] = &[
    "PATH",
    "HOME",
    "XDG_RUNTIME_DIR",
    "DISPLAY",
    "XAUTHORITY",
    "XDG_SESSION_TYPE",
    "WAYLAND_DISPLAY",
    #[cfg(target_os = "linux")]
    "DBUS_SESSION_BUS_ADDRESS",
    #[cfg(target_os = "linux")]
    "LD_LIBRARY_PATH",
    #[cfg(target_os = "linux")]
    "PIPEWIRE_REMOTE",
    #[cfg(target_os = "linux")]
    "PIPEWIRE_RUNTIME_DIR",
    #[cfg(target_os = "linux")]
    "XDG_CURRENT_DESKTOP",
];

/// 宿主发往媒体工作进程的 stdio NDJSON 指令（与 `crates/codaRemoteDesktop` 字节级一致）。
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum HostToWorker {
    Init {
        sessionId: String,
        hostCertDerBase64: String,
        hostKeyDerBase64: Zeroizing<String>,
        expectedViewerFingerprint: String,
        offerSdp: String,
        displayId: Option<String>,
        videoCodecs: Vec<String>,
        allowVirtualDisplay: bool,
        viewportWidth: u32,
        viewportHeight: u32,
        maxFps: u32,
        bitrateBps: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixedUdpPort: Option<u16>,
        #[serde(default)]
        stunServers: Vec<String>,
        #[serde(default)]
        initialMode: SessionMode,
        #[serde(default)]
        controlAllowed: bool,
        #[serde(default)]
        pinChallenge: Option<PinChallengeSpec>,
    },
    AddCandidates {
        candidates: Vec<IceCandidateWire>,
    },
    Reoffer {
        offerSdp: String,
        expectedViewerFingerprint: String,
    },
    SetRelaySource {
        source: RelaySource,
    },
    RefreshIceServers {
        iceServers: Vec<IceServerConfig>,
    },
    PinAuthResult {
        ok: bool,
        mode: SessionMode,
        #[serde(default)]
        controlAllowed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nextChallenge: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retryAfterSecs: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remainingAttempts: Option<u32>,
        #[serde(default)]
        closeSession: bool,
    },
    SetMode {
        mode: SessionMode,
        #[serde(default)]
        hostPausedControl: bool,
    },
    RequestKeyframe,
    Stop {
        reason: String,
    },
}

impl fmt::Debug for HostToWorker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Init {
                sessionId,
                expectedViewerFingerprint,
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
                ..
            } => f
                .debug_struct("Init")
                .field("sessionId", sessionId)
                .field("hostKeyDerBase64", &"<redacted>")
                .field("expectedViewerFingerprint", expectedViewerFingerprint)
                .field("displayId", displayId)
                .field("viewportWidth", viewportWidth)
                .field("viewportHeight", viewportHeight)
                .field("maxFps", maxFps)
                .field("bitrateBps", bitrateBps)
                .field("fixedUdpPort", fixedUdpPort)
                .field("stunServerCount", &stunServers.len())
                .field("initialMode", initialMode)
                .field("controlAllowed", controlAllowed)
                .field("pinRequired", &pinChallenge.is_some())
                .finish(),
            Self::AddCandidates { candidates } => f
                .debug_struct("AddCandidates")
                .field("count", &candidates.len())
                .finish(),
            Self::Reoffer {
                expectedViewerFingerprint,
                ..
            } => f
                .debug_struct("Reoffer")
                .field("expectedViewerFingerprint", expectedViewerFingerprint)
                .finish(),
            Self::SetRelaySource { source } => f
                .debug_struct("SetRelaySource")
                .field("source", source)
                .finish(),
            Self::RefreshIceServers { iceServers } => f
                .debug_struct("RefreshIceServers")
                .field("count", &iceServers.len())
                .finish(),
            Self::PinAuthResult {
                ok,
                mode,
                controlAllowed,
                closeSession,
                ..
            } => f
                .debug_struct("PinAuthResult")
                .field("ok", ok)
                .field("mode", mode)
                .field("controlAllowed", controlAllowed)
                .field("closeSession", closeSession)
                .finish(),
            Self::SetMode {
                mode,
                hostPausedControl,
            } => f
                .debug_struct("SetMode")
                .field("mode", mode)
                .field("hostPausedControl", hostPausedControl)
                .finish(),
            Self::RequestKeyframe => f.write_str("RequestKeyframe"),
            Self::Stop { reason } => f.debug_struct("Stop").field("reason", reason).finish(),
        }
    }
}

/// 媒体工作进程发回宿主的 stdio NDJSON 事件（与 `crates/codaRemoteDesktop` 字节级一致）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum WorkerToHost {
    Answer {
        sdp: String,
        hostFingerprint: String,
    },
    Candidate {
        candidate: String,
        #[serde(default)]
        sdpMid: Option<String>,
        #[serde(default)]
        sdpMLineIndex: Option<u16>,
    },
    Connected {
        remoteFingerprint: String,
        mediaPath: MediaPath,
        encoder: String,
        hardwareEncode: bool,
        captureBackend: String,
    },
    MediaPathChanged {
        mediaPath: MediaPath,
    },
    ControlOpen,
    PinProof {
        proof: String,
    },
    ModeChanged {
        mode: SessionMode,
        controlAllowed: bool,
        #[serde(default)]
        hostPausedControl: bool,
    },
    Stats {
        fps: f64,
        bitrateBps: u64,
        encodeMs: f64,
        width: u32,
        height: u32,
        framesSent: u64,
        absCaptureTimeEnabled: bool,
        #[serde(default)]
        relayBytes: Option<u64>,
    },
    Error {
        code: String,
        message: String,
    },
    Closed {
        reason: String,
    },
}

/// 短生命周期能力探测子进程的 JSON 输出。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missingPermission: Option<String>,
    pub supported: bool,
    pub controlSupported: bool,
    #[serde(default)]
    pub videoCodecs: Vec<VideoCodec>,
    #[serde(default)]
    pub virtualDisplay: bool,
    pub hardwareH264: bool,
    #[serde(default)]
    pub encoderName: Option<String>,
    #[serde(default)]
    pub displays: Vec<DisplayInfo>,
    #[serde(default)]
    pub platformNote: Option<String>,
}

impl ProbeResult {
    pub fn toCapabilities(&self) -> HostCapabilities {
        let mut codecs = Vec::new();
        if self.supported {
            for codec in [VideoCodec::Av1, VideoCodec::Hevc] {
                if self.videoCodecs.contains(&codec) { codecs.push(codec); }
            }
            codecs.push(VideoCodec::H264);
        }
        HostCapabilities {
            codecs,
            hardwareEncode: self.hardwareH264,
            controlSupported: self.controlSupported,
            platform: std::env::consts::OS.to_owned(),
            windowCapture: false,
            audio: false,
            displays: self.displays.clone(),
        }
    }
}

/// 宿主侧接收到的工作进程事件。
#[derive(Debug)]
pub enum WorkerEvent {
    Message(WorkerToHost),
    Exited {
        unexpected: bool,
        exitCode: Option<i32>,
    },
}

#[cfg(unix)]
struct ManagedChild {
    inner: Option<processGroup::ShellChild>,
}

#[cfg(windows)]
struct ManagedChild {
    child: std::process::Child,
    job: processGroup::Group,
    reaped: bool,
}

impl ManagedChild {
    fn spawn(command: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        {
            processGroup::ShellChild::spawn(command).map(|inner| Self { inner: Some(inner) })
        }
        #[cfg(windows)]
        {
            processGroup::Group::spawn(command).map(|(child, job)| Self {
                child,
                job,
                reaped: false,
            })
        }
    }

    fn hasExited(&mut self) -> io::Result<bool> {
        #[cfg(unix)]
        {
            match self.inner.as_mut() {
                Some(inner) => inner.exited(),
                None => Ok(true),
            }
        }
        #[cfg(windows)]
        {
            if self.reaped {
                return Ok(true);
            }
            Ok(self.child.try_wait()?.is_some())
        }
    }

    fn terminateAndReap(mut self) -> Option<i32> {
        #[cfg(unix)]
        {
            self.inner
                .take()
                .and_then(|inner| inner.finish().ok())
                .and_then(|status| status.code())
        }
        #[cfg(windows)]
        {
            if self.reaped {
                return None;
            }
            let exitedCode = self
                .child
                .try_wait()
                .ok()
                .flatten()
                .and_then(|status| status.code());
            let _ = self.job.terminate();
            let code = if exitedCode.is_some() {
                exitedCode
            } else {
                self.child.wait().ok().and_then(|status| status.code())
            };
            self.reaped = true;
            code
        }
    }
}

#[cfg(windows)]
impl Drop for ManagedChild {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.job.terminate();
            let _ = self.child.wait();
            self.reaped = true;
        }
    }
}

fn buildIsolatedCommand(arg: &str) -> Result<Command, String> {
    let exe = std::env::current_exe().map_err(|_| "无法定位当前宿主机可执行文件".to_owned())?;
    let (stderrReader, stderrWriter) =
        std::io::pipe().map_err(|_| "无法创建远控工作进程输出管道".to_owned())?;
    coda_core::diagnostics::forwardStderr("remoteDesktop", stderrReader);
    let mut command = Command::new(exe);
    command.arg(arg).env_clear().stderr(stderrWriter);
    for key in allowedEnvKeys {
        #[cfg(target_os = "linux")]
        if let Some(value) = std::env::var_os(key)
            && !value.is_empty()
        {
            command.env(key, value);
        }
        #[cfg(not(target_os = "linux"))]
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    Ok(command)
}

/// Windows 沿用建连时重试策略。其他桌面端必须先确认系统权限和图形会话可用。
pub fn fallbackProbeResult() -> ProbeResult {
    ProbeResult {
        missingPermission: None,
        supported: cfg!(windows),
        controlSupported: cfg!(windows),
        videoCodecs: Vec::new(),
        virtualDisplay: false,
        hardwareH264: false,
        encoderName: None,
        displays: Vec::new(),
        platformNote: Some(if cfg!(windows) {
            "硬件编码能力探测未完成，建立会话时将再次检测"
        } else {
            "无法确认当前桌面采集能力，请检查图形会话和系统权限后刷新。"
        }.to_owned()),
    }
}

/// 运行短生命周期能力探测子进程（超时 5 秒，崩溃或非零退出时优雅降级，绝不拖垮宿主）。
pub async fn runProbe() -> ProbeResult {
    if !cfg!(any(windows, target_os = "macos", target_os = "linux")) {
        return fallbackProbeResult();
    }
    tokio::task::spawn_blocking(runProbeBlocking)
        .await
        .unwrap_or_else(|_| fallbackProbeResult())
}

fn runProbeBlocking() -> ProbeResult {
    let Ok(mut command) = buildIsolatedCommand(probeArg) else {
        return fallbackProbeResult();
    };
    let Ok((mut stdoutReader, stdoutWriter)) = io::pipe() else {
        return fallbackProbeResult();
    };
    command.stdin(Stdio::null()).stdout(stdoutWriter);

    let Ok(mut child) = ManagedChild::spawn(&mut command) else {
        return fallbackProbeResult();
    };
    // 立即释放父进程侧的写端句柄，确保子进程退出后读线程立即收到 EOF。
    drop(command);

    let (outTx, outRx) = stdMpsc::channel::<Vec<u8>>();
    let readerThread = std::thread::Builder::new()
        .name("coda-rd-probe-out".to_owned())
        .spawn(move || {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                match stdoutReader.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let keep = n.min(maxProbeOutputBytes.saturating_sub(buf.len()));
                        buf.extend_from_slice(&chunk[..keep]);
                        if keep < n {
                            break;
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let _ = outTx.send(buf);
        });

    let deadline = Instant::now() + probeTimeout;
    let mut exitedInTime = false;
    loop {
        match child.hasExited() {
            Ok(true) => {
                exitedInTime = true;
                break;
            }
            Ok(false) => {
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(pollInterval);
            }
            Err(_) => break,
        }
    }

    let exitCode = child.terminateAndReap();
    let rawOutput = outRx
        .recv_timeout(Duration::from_millis(200))
        .unwrap_or_default();
    if let Ok(handle) = readerThread {
        let _ = handle.join();
    }

    if !exitedInTime || exitCode != Some(0) || rawOutput.is_empty() {
        tracing::warn!(exitedInTime, exitCode = ?exitCode, "远控能力探测进程未正常结束");
        return fallbackProbeResult();
    }

    let text = String::from_utf8_lossy(&rawOutput);
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(mut parsed) = serde_json::from_str::<ProbeResult>(trimmed) {
            if !cfg!(any(windows, target_os = "macos", target_os = "linux")) {
                parsed.supported = false;
            }
            return parsed;
        }
    }
    fallbackProbeResult()
}

/// 单个活跃会话对应的独立媒体工作进程句柄。
pub struct WorkerSession {
    cmdTx: Mutex<Option<stdMpsc::Sender<HostToWorker>>>,
    stopping: Arc<AtomicBool>,
    child: Arc<Mutex<Option<ManagedChild>>>,
}

impl WorkerSession {
    /// 启动 `--coda-remote-desktop-worker` 并立刻通过 stdin 管道发送 `Init` 指令。
    pub fn spawn(
        init: HostToWorker,
        eventTx: tokioMpsc::UnboundedSender<WorkerEvent>,
    ) -> Result<Self, String> {
        let mut command = buildIsolatedCommand(workerArg)?;
        let (stdinReader, mut stdinWriter) =
            io::pipe().map_err(|_| "创建远程控制工作进程输入管道失败".to_owned())?;
        let (stdoutReader, stdoutWriter) =
            io::pipe().map_err(|_| "创建远程控制工作进程输出管道失败".to_owned())?;

        command.stdin(stdinReader).stdout(stdoutWriter);
        let child = ManagedChild::spawn(&mut command)
            .map_err(|_| "启动远程控制媒体工作进程失败".to_owned())?;
        // 立刻释放父进程持有的子进程端句柄，避免 EOF 悬挂。
        drop(command);

        let (cmdTx, cmdRx) = stdMpsc::channel::<HostToWorker>();
        let stopping = Arc::new(AtomicBool::new(false));
        let childState = Arc::new(Mutex::new(Some(child)));

        if cmdTx.send(init).is_err() {
            let mut guard = childState.lock();
            if let Some(c) = guard.take() {
                let _ = c.terminateAndReap();
            }
            return Err("初始化远程控制工作进程通道失败".to_owned());
        }

        let _writer = std::thread::Builder::new()
            .name("coda-rd-worker-in".to_owned())
            .spawn(move || {
                while let Ok(cmd) = cmdRx.recv() {
                    let isStop = matches!(cmd, HostToWorker::Stop { .. });
                    let serialized = serde_json::to_vec(&cmd).map(Zeroizing::new);
                    // 立刻释放含私钥的 `HostToWorker::Init` 实例。
                    drop(cmd);
                    let Ok(mut payload) = serialized else {
                        if isStop {
                            break;
                        }
                        continue;
                    };
                    payload.push(b'\n');
                    let writeOk =
                        stdinWriter.write_all(&payload).is_ok() && stdinWriter.flush().is_ok();
                    // 写入后立刻销毁并清零缓冲。
                    drop(payload);
                    if !writeOk || isStop {
                        break;
                    }
                }
                drop(stdinWriter);
            })
            .map_err(|_| {
                let mut guard = childState.lock();
                if let Some(c) = guard.take() {
                    let _ = c.terminateAndReap();
                }
                "启动远程控制工作进程输入线程失败".to_owned()
            })?;

        let stoppingReader = Arc::clone(&stopping);
        let childReader = Arc::clone(&childState);
        let _reader = std::thread::Builder::new()
            .name("coda-rd-worker-out".to_owned())
            .spawn(move || {
                let mut reader = BufReader::new(stdoutReader);
                while let Ok(Some(line)) = readLineBounded(&mut reader, maxWorkerLineBytes) {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(msg) = serde_json::from_str::<WorkerToHost>(trimmed)
                        && eventTx.send(WorkerEvent::Message(msg)).is_err()
                    {
                        break;
                    }
                }

                let exitCode = waitBrieflyAndReap(&childReader, gracefulStopTimeout);
                let expectedStop = stoppingReader.load(Ordering::Acquire);
                if !expectedStop {
                    tracing::warn!(exitCode = ?exitCode, "远控工作进程意外退出");
                }
                let _ = eventTx.send(WorkerEvent::Exited {
                    unexpected: !expectedStop,
                    exitCode,
                });
            })
            .map_err(|_| {
                stopping.store(true, Ordering::Release);
                let mut guard = childState.lock();
                if let Some(c) = guard.take() {
                    let _ = c.terminateAndReap();
                }
                "启动远程控制工作进程输出线程失败".to_owned()
            })?;

        Ok(Self {
            cmdTx: Mutex::new(Some(cmdTx)),
            stopping,
            child: childState,
        })
    }

    /// 向运行中的媒体工作进程发送控制指令。
    pub fn send(&self, cmd: HostToWorker) -> Result<(), String> {
        let guard = self.cmdTx.lock();
        let Some(tx) = guard.as_ref() else {
            return Err("远程控制工作进程已关闭".to_owned());
        };
        tx.send(cmd)
            .map_err(|_| "远程控制工作进程通道已断开".to_owned())
    }

    /// 阻塞式优雅停止并强杀回收整个工作进程组 / Job（幂等，可在 `spawn_blocking` 中调用）。
    pub fn stopBlocking(&self, reason: &str) {
        self.stopping.store(true, Ordering::Release);
        if let Some(tx) = self.cmdTx.lock().take() {
            let _ = tx.send(HostToWorker::Stop {
                reason: reason.to_owned(),
            });
            drop(tx);
        }
        let _ = waitBrieflyAndReap(&self.child, gracefulStopTimeout);
    }
}

impl Drop for WorkerSession {
    fn drop(&mut self) {
        if self.child.lock().is_some() {
            self.stopBlocking("dropped");
        }
    }
}

fn waitBrieflyAndReap(childState: &Mutex<Option<ManagedChild>>, window: Duration) -> Option<i32> {
    let deadline = Instant::now() + window;
    loop {
        let shouldSleep = {
            let mut guard = childState.lock();
            let child = guard.as_mut()?;
            match child.hasExited() {
                Ok(true) | Err(_) => false,
                Ok(false) => Instant::now() < deadline,
            }
        };
        if !shouldSleep {
            break;
        }
        std::thread::sleep(pollInterval);
    }
    let taken = childState.lock().take();
    taken.and_then(ManagedChild::terminateAndReap)
}

fn readLineBounded<R: BufRead>(reader: &mut R, maxBytes: usize) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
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
        return Ok(Some(String::new()));
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}
