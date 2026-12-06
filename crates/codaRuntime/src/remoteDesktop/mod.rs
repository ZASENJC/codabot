//! Coda Bot 宿主机桌面远程控制的控制面契约骨架（RD0.1 规划中，仅立项分支占位）。
//!
//! 只声明跨阶段共享的纯数据契约，不注册路由、工具或后台任务，不引入新依赖。
//! 媒体面（采集、编码、WebRTC、输入注入）计划落在独立 crate `crates/codaRemoteDesktop`，
//! 完整规划见 `docs/remoteDesktopDesign.md`。
#![allow(non_snake_case, non_upper_case_globals)]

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
}

/// 会话模式：默认只看不控，控制需查看端显式请求并经宿主机授权。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionMode {
    #[default]
    ViewOnly,
    Control,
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
    pub windowCapture: bool,
    pub audio: bool,
    pub displays: Vec<DisplayInfo>,
}

/// 自建服务器（标准 TURN）的公开配置；共享密钥只存系统钥匙串，不进本结构、设置文件或中继。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfHostedServer {
    /// `turn:` / `turns:` 地址列表（同时作为 STUN 使用）。
    pub urls: Vec<String>,
}
