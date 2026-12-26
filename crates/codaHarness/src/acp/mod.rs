//! Coda Harness 外部 ACP（Agent Client Protocol）内核中枢（按供应商实例化：官方 `agy acp` 与 DeepSeek Harness `dsh`）。
//!
//! 严格遵循 `docs/harnessAcpDesign.md` 的六条合规红线（`C-1`～`C-6`）：
//! - 仅调用用户本机未修改的官方 `agy acp` 与公开参数白名单；
//! - `initialize.clientInfo` 如实申报 `Coda Harness`，绝不伪装白名单 IDE；
//! - 凭据零接触、零提取、不入钥匙串，认证完全委派 `agy` 官方流程；
//! - 仅作为 Harness 会话面板独立 Agent 内核，绝不接入 `modelProxy` / `offlineProviders`；
//! - 路由层强绑 `strictLocal` + `relayLocalOnly` + `pairedLocalOnly`，仅本机桌面主人可用；
//! - 默认不传 `--dangerously-skip-permissions`（只在主人开启「完全访问」并确认后附加，`A-D12`），遇权限请求必交前端由主人 Allow / Deny；
//! - 远程工具包经 ACP 公开字段 `mcpServers` 注入（`A-D11`，见 `inject`），不注入其他 Coda 内部工具。

pub mod agy;
mod agyLog;
pub mod api;
pub mod dsh;
pub mod dshHost;
pub mod dshLog;
mod dshRouter;
pub mod hub;
pub mod inject;
mod live;
pub mod mapper;
pub mod process;
mod prompt;
pub mod protocol;
mod timestamp;
pub mod vendor;

pub use hub::{AcpEventStream, AcpHub, AcpPulseSnapshot};
pub use inject::{BrowserActivitySink, InjectOptions, InjectedServer, McpInjector};
pub use vendor::{
    AcpVendor, AcpVendorId, BoxFuture, LaunchSpec, VendorFeatures, VendorProbe, clientName,
};

/// 统一的外部内核中枢枚举：供 `coda-runtime` 路由、停服清理与脉搏汇总透明分派至 `AcpHub`（`agy` / `dsh`）或 `CodexHub`（`codex`）。
#[derive(Clone)]
pub enum KernelHub {
    Acp(std::sync::Arc<AcpHub>),
    Codex(std::sync::Arc<crate::codex::CodexHub>),
}

impl KernelHub {
    /// 读取已绑定连接的会话，不走重新加载、认证或补建连接的路径。
    pub fn relayView(&self, sessionId: &str) -> Result<(api::AcpSessionDetail, bool), AcpError> {
        match self {
            Self::Acp(h) => h.relayView(sessionId),
            Self::Codex(h) => h.relayView(sessionId),
        }
    }

    /// 最近一轮的失败原因；新回合开始后为空。
    pub fn turnError(&self, sessionId: &str) -> Option<String> {
        match self {
            Self::Acp(h) => h.turnError(sessionId),
            Self::Codex(h) => h.turnError(sessionId),
        }
    }

    pub fn openStream(&self) -> AcpEventStream {
        match self {
            Self::Acp(h) => h.openStream(),
            Self::Codex(h) => h.openStream(),
        }
    }

    pub fn closeStream(&self, streamId: &str) {
        match self {
            Self::Acp(h) => h.closeStream(streamId),
            Self::Codex(h) => h.closeStream(streamId),
        }
    }

    pub async fn status(&self, probeConnect: bool) -> api::AcpStatusResponse {
        match self {
            Self::Acp(h) => h.status(probeConnect).await,
            Self::Codex(h) => h.status(probeConnect).await,
        }
    }

    pub async fn usage(&self, force: bool) -> Result<crate::quota::AccountQuota, AcpError> {
        match self {
            Self::Acp(h) => h.usage(force).await,
            Self::Codex(h) => h.usage(force).await,
        }
    }

    pub async fn updateSettings(
        &self,
        patch: api::AcpSettingsUpdateRequest,
    ) -> Result<api::AcpStatusResponse, AcpError> {
        match self {
            Self::Acp(h) => h.updateSettings(patch).await,
            Self::Codex(h) => h.updateSettings(patch).await,
        }
    }

    pub async fn authenticate(
        &self,
        req: api::AcpAuthRequest,
    ) -> Result<api::AcpAuthResponse, AcpError> {
        match self {
            Self::Acp(h) => h.authenticate(req).await,
            Self::Codex(h) => h.authenticate(req).await,
        }
    }

    pub async fn logout(&self) -> Result<api::AcpStatusResponse, AcpError> {
        match self {
            Self::Acp(h) => h.logout().await,
            Self::Codex(h) => h.logout().await,
        }
    }

    pub async fn listSessions(
        &self,
        req: api::AcpListSessionsRequest,
    ) -> Result<api::AcpListSessionsResponse, AcpError> {
        match self {
            Self::Acp(h) => h.listSessions(req).await,
            Self::Codex(h) => h.listSessions(req).await,
        }
    }

    pub async fn createSession(
        &self,
        req: api::AcpCreateSessionRequest,
    ) -> Result<api::AcpSessionDetail, AcpError> {
        match self {
            Self::Acp(h) => h.createSession(req).await,
            Self::Codex(h) => h.createSession(req).await,
        }
    }

    pub async fn openSession(
        &self,
        req: api::AcpOpenSessionRequest,
    ) -> Result<api::AcpSessionDetail, AcpError> {
        match self {
            Self::Acp(h) => h.openSession(req).await,
            Self::Codex(h) => h.openSession(req).await,
        }
    }

    pub async fn closeSession(&self, req: api::AcpCloseSessionRequest) -> Result<(), AcpError> {
        match self {
            Self::Acp(h) => h.closeSession(req).await,
            Self::Codex(h) => h.closeSession(req).await,
        }
    }

    pub async fn setConfigOption(
        &self,
        sessionId: &str,
        req: api::AcpSetConfigRequest,
    ) -> Result<api::AcpSetConfigResponse, AcpError> {
        match self {
            Self::Acp(h) => h.setConfigOption(sessionId, req).await,
            Self::Codex(h) => h.setConfigOption(sessionId, req).await,
        }
    }

    pub fn refreshModels(&self, sessionId: &str) -> Result<(), AcpError> {
        match self {
            Self::Acp(h) => h.refreshModels(sessionId),
            Self::Codex(h) => h.refreshModels(sessionId),
        }
    }

    pub async fn promptSession(
        &self,
        sessionId: &str,
        req: api::AcpPromptRequest,
    ) -> Result<api::AcpPromptResponse, AcpError> {
        match self {
            Self::Acp(h) => h.promptSession(sessionId, req).await,
            Self::Codex(h) => h.promptSession(sessionId, req).await,
        }
    }

    pub async fn cancelSession(&self, sessionId: &str) -> Result<(), AcpError> {
        match self {
            Self::Acp(h) => h.cancelSession(sessionId).await,
            Self::Codex(h) => h.cancelSession(sessionId).await,
        }
    }

    pub fn replyPermission(
        &self,
        sessionId: &str,
        req: api::AcpPermissionReplyRequest,
    ) -> Result<(), AcpError> {
        match self {
            Self::Acp(h) => h.replyPermission(sessionId, req),
            Self::Codex(h) => h.replyPermission(sessionId, req),
        }
    }

    pub fn replyElicit(
        &self,
        sessionId: &str,
        req: api::AcpElicitReplyRequest,
    ) -> Result<(), AcpError> {
        match self {
            Self::Acp(h) => h.replyElicit(sessionId, req),
            Self::Codex(h) => h.replyElicit(sessionId, req),
        }
    }

    pub async fn forkSession(&self, sessionId: &str) -> Result<api::AcpSessionDetail, AcpError> {
        match self {
            Self::Acp(h) => h.forkSession(sessionId).await,
            Self::Codex(h) => h.forkSession(sessionId).await,
        }
    }

    pub async fn releaseIdle(&self) -> Result<(), AcpError> {
        match self {
            Self::Acp(h) => h.releaseIdle().await,
            Self::Codex(h) => h.releaseIdle().await,
        }
    }

    pub async fn reprobe(&self) -> api::AcpStatusResponse {
        match self {
            Self::Acp(h) => h.reprobe().await,
            Self::Codex(h) => h.reprobe().await,
        }
    }

    pub async fn shutdown(&self) {
        match self {
            Self::Acp(h) => h.shutdown().await,
            Self::Codex(h) => h.shutdown().await,
        }
    }

    pub fn pulseSnapshot(&self) -> AcpPulseSnapshot {
        match self {
            Self::Acp(h) => h.pulseSnapshot(),
            Self::Codex(h) => h.pulseSnapshot(),
        }
    }
}

/// ACP 中枢错误，映射到原生路由 `{ code, data: { code }, message }` 信封。
#[derive(Debug, Clone)]
pub struct AcpError {
    pub status: u16,
    pub code: Option<&'static str>,
    pub message: String,
}

impl AcpError {
    pub fn bad(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 400,
            code: Some(code),
            message: message.into(),
        }
    }

    pub fn authRequired(message: impl Into<String>) -> Self {
        Self {
            status: 401,
            code: Some("ACP_AUTH_REQUIRED"),
            message: message.into(),
        }
    }

    /// 当前供应商不支持的操作（`dsh` 的额度、认证、分叉与提问等）。
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self {
            status: 404,
            code: Some("ACP_UNSUPPORTED"),
            message: message.into(),
        }
    }

    pub fn notFound(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 404,
            code: Some(code),
            message: message.into(),
        }
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 409,
            code: Some(code),
            message: message.into(),
        }
    }

    pub fn unavailable(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 503,
            code: Some(code),
            message: message.into(),
        }
    }

    pub fn badGateway(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 502,
            code: Some(code),
            message: message.into(),
        }
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self {
            status: 504,
            code: Some("ACP_TIMEOUT"),
            message: message.into(),
        }
    }
}
