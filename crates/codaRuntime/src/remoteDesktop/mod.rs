//! Coda Bot 图形桌面远程适配与原生桌面操控预留契约骨架（RD0 计划占位）。
//!
//! 本模块在占位期只声明跨阶段共享的数据契约与边界类型，不注册运行时路由、工具或后台任务，
//! 不引入任何外部远控二进制或非 MIT/Apache 依赖。完整规划见 `docs/remoteDesktopDesign.md`。
#![allow(non_snake_case, non_upper_case_globals)]

use serde::{Deserialize, Serialize};

/// 可插拔外部远程桌面提供方类型（进程外桥接，严禁静态/动态链接 AGPL/闭源组件）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RemoteDesktopProviderKind {
    /// 未配置外部远控，仅使用 Coda 原生能力。
    #[default]
    None,
    /// RustDesk 进程外深度适配（仅读取非敏感 ID 与自建中继元数据、通过协议/CLI 唤起）。
    RustDesk,
    /// 通用外部远控客户端（如 UU远程等，仅合规探测安装与一键唤起主界面）。
    ExternalApp,
}

/// 图形桌面会话当前人机控制权归属（对齐 `harnessRemote` 人机同控语义，遵循 Human-First 抢占原则）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DesktopControlOwner {
    /// 默认由人类完全控制，Agent 仅允许经审查的只读观测。
    #[default]
    Human,
    /// 单次授权借用，动作完成后立即交还人类。
    AgentBorrowed,
    /// 经主人授权卡批准的连续接管，人类任意输入或回合结束立即收回。
    AgentTakeover,
}

/// 建连双方协商的远程桌面能力位（RD2/RD3 逐项取交集，用于跨端版本兼容降级）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDesktopFeatureFlags {
    /// 支持经现有接力通道推送变化驱动低帧率预览帧（L3 降级通道）。
    pub l3FramePreview: bool,
    /// 支持单窗口隐私捕获（优先于全屏捕获）。
    pub singleWindowCapture: bool,
    /// 支持用户态跨平台键鼠输入注入。
    pub userSpaceInput: bool,
    /// 支持复用 `apps/relay` 信令的 WebRTC 轻流媒体传输。
    pub webrtcStream: bool,
    /// 支持进程外外部远控一键直连或唤起。
    pub externalBridge: bool,
}

/// 经 `apps/relay` 同步的宿主机远程桌面非敏感元数据（严禁包含任何访问密码或密钥）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDesktopMetadata {
    pub provider: RemoteDesktopProviderKind,
    /// 外部远控公开设备标识（例如 RustDesk ID），不包含密码。
    pub peerId: Option<String>,
    /// 可选用户自建信令/ID 服务器地址（公开主机名或地址，不含 Key）。
    pub rendezvousServer: Option<String>,
    pub features: RemoteDesktopFeatureFlags,
}
