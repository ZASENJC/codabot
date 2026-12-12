//! Coda Bot 宿主机桌面远程控制的控制面模块。
//!
//! 负责会话状态机、授权确认、双向指纹校验、信令事件流、配置持久化、审计记录与媒体工作进程监管；
//! 媒体面（采集、编码、WebRTC）运行在独立工作进程 `crates/codaRemoteDesktop` 中。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod manager;
pub mod security;
pub mod settings;
pub mod workerClient;

pub use manager::RemoteDesktopManager;

use serde::{Deserialize, Serialize};

/// 视频流选路策略（`RD-D4`，设计文档 §4.3）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RoutePolicy {
    /// 局域网 > 直连 > 自建中转，自动选路。
    #[default]
    Auto,
    /// 只走本地直连（局域网与 STUN 打洞），不用中转。
    DirectOnly,
    /// 只走自建 TURN 中转（隐藏双方公网地址、穿透严格网络）。
    RelayOnly,
}

/// 会话实际生效的媒体路径，用于统计浮层与会话审计。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaPath {
    Lan,
    Direct,
    SelfHostedRelay,
    OfficialRelay,
}

/// 会话中转凭据来源，用于在检测到 `typ relay` 候选时区分自建或官方中转。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RelaySource {
    SelfHosted,
    Official,
}

/// 会话模式：默认只看不控，控制需查看端显式请求并经宿主机授权。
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

/// 视频编码（按宿主机能力与查看端解码能力取交集协商，`RD-D6`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
    Vp9,
}

/// 宿主机显示器（绝对坐标按显示器归一化后由宿主机映射，设计文档 §6.6）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayInfo {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub primary: bool,
}

/// 宿主机公布的远控能力（`GET /api/remoteDesktop/status`）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostCapabilities {
    /// 按优先级从高到低排列。
    pub codecs: Vec<VideoCodec>,
    pub hardwareEncode: bool,
    pub controlSupported: bool,
    pub platform: String,
    pub windowCapture: bool,
    pub audio: bool,
    pub displays: Vec<DisplayInfo>,
}

/// 自建服务器（标准 TURN）的公开视图；共享密钥只存系统钥匙串，不进本结构、设置文件或中继。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfHostedServer {
    pub configured: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tlsHost: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tlsPort: Option<u16>,
    #[serde(default)]
    pub tcpEnabled: bool,
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub hasSecret: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updatedAt: Option<u64>,
}

/// 下发给查看端的 ICE 服务器配置（公共 STUN 或后续自建 TURN 短期凭据）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IceServerConfig {
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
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

fn defaultViewportDpr() -> f64 {
    1.0
}

/// 查看端视口尺寸与设备像素比。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewportSpec {
    pub width: u32,
    pub height: u32,
    #[serde(default = "defaultViewportDpr")]
    pub dpr: f64,
}
