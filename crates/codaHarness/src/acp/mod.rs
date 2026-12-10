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
pub mod protocol;
pub mod vendor;

pub use hub::AcpHub;
pub use inject::{BrowserActivitySink, InjectOptions, InjectedServer, McpInjector};
pub use vendor::{
    AcpVendor, AcpVendorId, BoxFuture, LaunchSpec, VendorFeatures, VendorProbe, clientName,
};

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
