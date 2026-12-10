//! 媒体工作进程与宿主机控制面（stdio NDJSON）及查看端（`control` / `cursor` DataChannel）的线缆协议定义。
//!
//! 全部消息字段采用 camelCase，与 `codaRuntime::remoteDesktop::workerClient` 及前端查看器保持字节级一致；
//! 含宿主机 DTLS 私钥的 `HostToWorker::Init` 手动实现 `Debug` 脱敏，绝不输出私钥内容。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::capture::DisplayDescriptor;
use serde::{Deserialize, Serialize};
use std::fmt;
use zeroize::Zeroizing;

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
    pub supported: bool,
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
        viewportWidth: u32,
        viewportHeight: u32,
        maxFps: u32,
        bitrateBps: u32,
    },
    AddCandidates {
        candidates: Vec<IceCandidateWire>,
    },
    Reoffer {
        offerSdp: String,
        expectedViewerFingerprint: String,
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
    ControlOpen,
    Stats {
        fps: f64,
        bitrateBps: u64,
        encodeMs: f64,
        width: u32,
        height: u32,
        framesSent: u64,
        absCaptureTimeEnabled: bool,
    },
    Error {
        code: String,
        message: String,
    },
    Closed {
        reason: String,
    },
}

/// 查看端经 `control` DataChannel 发往宿主机的 JSON 消息。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ControlInbound {
    Ready {
        #[serde(default)]
        viewerVersion: Option<String>,
        #[serde(default)]
        supportsAbsCaptureTime: Option<bool>,
    },
    Viewport {
        width: u32,
        height: u32,
        dpr: f64,
    },
    RequestKeyframe,
    Ping {
        ts: u64,
    },
    Disconnect {
        #[serde(default)]
        reason: Option<String>,
    },
}

/// 宿主机经 `control` DataChannel 发往查看端的 JSON 消息。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ControlOutbound {
    Ready {
        mode: String,
        mediaPath: String,
        hostFingerprint: String,
        encoder: String,
        hardwareEncode: bool,
        captureBackend: String,
        absCaptureTime: bool,
        width: u32,
        height: u32,
    },
    DisplayChanged {
        width: u32,
        height: u32,
    },
    ModeChanged {
        mode: String,
    },
    Stats {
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
