//! 媒体工作进程与宿主机控制面（stdio NDJSON）及查看端（`control` / `cursor` DataChannel）的线缆协议定义。
//!
//! 全部消息字段采用 camelCase，与 `codaRuntime::remoteDesktop::workerClient` 及前端查看器保持字节级一致；
//! 含宿主机 DTLS 私钥的 `HostToWorker::Init` 手动实现 `Debug` 脱敏，绝不输出私钥内容。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::capture::DisplayDescriptor;
use crate::input::MouseButtonKind;
use serde::{Deserialize, Serialize};
use std::fmt;
use zeroize::Zeroizing;

/// 会话模式：默认仅查看，经宿主机授权与可选 PIN 核对后可进入控制模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionMode {
    #[default]
    ViewOnly,
    Control,
}

/// 无人值守 PIN 挑战参数（校验器仅存于宿主安全存储，工作进程只转达挑战）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinChallengeSpec {
    pub challenge: String,
    pub saltHex: String,
    pub iterations: u32,
}

/// ICE 服务器线缆结构（与 `codaRuntime::remoteDesktop::IceServerConfig` 一致）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IceServerConfig {
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

impl fmt::Debug for IceServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IceServerConfig")
            .field("urls", &self.urls)
            .field("hasCredential", &self.credential.is_some())
            .finish()
    }
}

/// 会话中转凭据来源，用于在检测到 `typ relay` 候选时区分自建或官方中转。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RelaySource {
    SelfHosted,
    Official,
}

/// 信令与工作进程共用的 ICE 候选线缆结构。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IceCandidateWire {
    pub candidate: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdpMid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdpMLineIndex: Option<u16>,
}

/// 能力探测上报给宿主机的显示器摘要。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayWire {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub primary: bool,
}

impl From<DisplayDescriptor> for DisplayWire {
    fn from(value: DisplayDescriptor) -> Self {
        Self {
            id: value.id,
            name: value.name,
            width: value.width,
            height: value.height,
            scale: value.scale,
            primary: value.primary,
        }
    }
}

/// `--coda-remote-desktop-probe` 短生命周期探测子进程的 stdout JSON 输出。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missingPermission: Option<String>,
    pub supported: bool,
    pub controlSupported: bool,
    #[serde(default)]
    pub videoCodecs: Vec<String>,
    #[serde(default)]
    pub virtualDisplay: bool,
    pub hardwareH264: bool,
    pub encoderName: Option<String>,
    pub displays: Vec<DisplayWire>,
    pub platformNote: Option<String>,
}

/// 宿主机控制面发往媒体工作进程的 stdin NDJSON 指令。
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum HostToWorker {
    Init {
        sessionId: String,
        hostCertDerBase64: String,
        hostKeyDerBase64: Zeroizing<String>,
        expectedViewerFingerprint: String,
        offerSdp: String,
        #[serde(default)]
        displayId: Option<String>,
        #[serde(default)]
        videoCodecs: Vec<String>,
        #[serde(default)]
        allowVirtualDisplay: bool,
        viewportWidth: u32,
        viewportHeight: u32,
        maxFps: u32,
        bitrateBps: u32,
        #[serde(default)]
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

/// 媒体工作进程发回宿主机控制面的 stdout NDJSON 事件。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum WorkerToHost {
    Answer {
        sdp: String,
        hostFingerprint: String,
    },
    Candidate {
        candidate: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sdpMid: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sdpMLineIndex: Option<u16>,
    },
    Connected {
        remoteFingerprint: String,
        mediaPath: String,
        encoder: String,
        hardwareEncode: bool,
        captureBackend: String,
    },
    MediaPathChanged {
        mediaPath: String,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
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

/// 单个采样窗口的增量。缺失字段表示浏览器未提供该统计。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoFeedback {
    pub packets: u32,
    pub lost: u32,
    #[serde(default)]
    pub decoded: u32,
    #[serde(default)]
    pub dropped: u32,
    pub decodeMs: Option<f64>,
    pub rttMs: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoPolicy {
    pub targetBps: u32,
    pub fpsLimit: u32,
    pub reason: String,
    pub bitrateApplied: bool,
    pub gpuInput: bool,
}

/// 查看端经 `control` DataChannel 发往宿主机的 JSON 消息。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ControlInbound {
    Ready {
        #[serde(default)]
        viewerVersion: Option<String>,
        #[serde(default)]
        frameAck: bool,
        #[serde(default)]
        supportsAbsCaptureTime: Option<bool>,
    },
    Viewport {
        width: u32,
        height: u32,
        dpr: f64,
        #[serde(default)]
        original: bool,
    },
    SelectDisplay {
        displayId: String,
    },
    ListDisplays,
    PreferH264,
    PinProof {
        proof: String,
    },
    SetMode {
        mode: SessionMode,
    },
    RequestKeyframe,
    Ping {
        ts: u64,
    },
    ClientStats {
        #[serde(default)]
        relayBytes: Option<u64>,
        #[serde(default)]
        video: Option<VideoFeedback>,
    },
    Disconnect {
        #[serde(default)]
        reason: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamInfo {
    pub streamId: u32,
    pub displayId: Option<String>,
    pub displays: Vec<DisplayWire>,
    pub virtualDisplay: bool,
    pub codec: String,
    pub gpuInput: bool,
    pub encoder: String,
    pub hardware: bool,
    pub backend: String,
    pub rtpTimestamp: Option<u32>,
}

/// 宿主机经 `control` DataChannel 发往查看端的 JSON 消息。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ControlOutbound {
    PinChallenge {
        challenge: String,
        saltHex: String,
        iterations: u32,
    },
    PinResult {
        ok: bool,
        mode: SessionMode,
        controlAllowed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nextChallenge: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retryAfterSecs: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remainingAttempts: Option<u32>,
    },
    Ready {
        video: StreamInfo,
        feedbackVersion: u8,
        pointerSequence: bool,
        mode: SessionMode,
        controlAllowed: bool,
        hostPausedControl: bool,
        mediaPath: String,
        hostFingerprint: String,
        encoder: String,
        hardwareEncode: bool,
        captureBackend: String,
        absCaptureTime: bool,
        width: u32,
        height: u32,
    },
    Displays {
        displays: Vec<DisplayWire>,
    },
    DisplayRejected {
        message: String,
    },
    DisplayChanged {
        video: StreamInfo,
        width: u32,
        height: u32,
    },
    ModeChanged {
        mode: SessionMode,
        #[serde(default)]
        hostPausedControl: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        byHost: Option<bool>,
    },
    MediaPathChanged {
        mediaPath: String,
    },
    IceServersRefresh {
        iceServers: Vec<IceServerConfig>,
    },
    Stats {
        policy: VideoPolicy,
        fps: f64,
        encodeMs: f64,
        bitrateBps: u64,
        framesSent: u64,
    },
    Pong {
        ts: u64,
    },
    Error {
        code: String,
        message: String,
    },
    Disconnect {
        reason: String,
    },
}

/// 查看端经 `input` 可靠有序 DataChannel 发往宿主机的 JSON 控制事件（RD1c）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum InputInbound {
    FramePresented {
        streamId: u32,
        seq: u64,
    },
    Key {
        code: String,
        pressed: bool,
    },
    MouseButton {
        #[serde(default)]
        seq: Option<u64>,
        button: MouseButtonKind,
        pressed: bool,
        x: f64,
        y: f64,
    },
    Wheel {
        #[serde(default)]
        seq: Option<u64>,
        deltaX: f64,
        deltaY: f64,
        x: f64,
        y: f64,
    },
    Text {
        text: String,
    },
    ReleaseAll {
        #[serde(default)]
        seq: Option<u64>,
    },
}

/// 查看端经 `pointer` 不可靠无重传 DataChannel 发往宿主机的鼠标移动事件（RD1c）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PointerInbound {
    Move {
        x: f64,
        y: f64,
        #[serde(default)]
        seq: Option<u64>,
        #[serde(default)]
        afterInput: Option<u64>,
    },
}

/// 宿主机经 `cursor` DataChannel 发往查看端的 JSON 消息（RD1c-1，见设计 §10.2.2）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum CursorOutbound {
    Shape {
        id: String,
        width: u32,
        height: u32,
        hotX: u32,
        hotY: u32,
        png: String,
    },
    State {
        visible: bool,
        x: i32,
        y: i32,
        shapeId: Option<String>,
    },
}
