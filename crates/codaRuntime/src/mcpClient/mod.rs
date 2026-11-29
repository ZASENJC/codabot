//! 外部 MCP 客户端（N3-A）：在 Rust 宿主里连接用户接入的 MCP 服务，并导入 JSON 与 DXT/MCPB。
//!
//! 行为对照 `packages/mcp/src/client.ts` 与桌面 Server 的 `utils/mcp/{servers,dxt}.ts`。
//! `settings.json` 的 `mcpServers`、`mcpBundles` 仍由 Bun 的单一写者持久化，这里只读快照；
//! 需要落盘的导入结果经 [`control`] 返回给 Bun。stdio 子进程沿用 `coda_core` 的进程群与 Job。
//!
//! 产品默认仍走 Bun 的客户端。仅当宿主环境带 `CODA_RUST_MCP=1` 时由外壳装配 [`McpClients`]。
#![allow(non_snake_case, non_upper_case_globals)]

pub(crate) mod archive;
pub(crate) mod config;
pub mod control;
pub(crate) mod dxt;
mod http;
pub(crate) mod import;
mod pool;
mod redaction;
mod sse;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod stdio;
mod tools;

pub use pool::McpClients;
pub use tools::McpTool;

/// 开发期开关的环境变量名；值为 `1` 时启用。
pub const switchVariable: &str = "CODA_RUST_MCP";

/// 管理操作的错误：`status` 沿用旧接口的 HTTP 状态，`message` 可直接给主人看。
#[derive(Debug)]
pub struct McpError {
    pub status: u16,
    pub message: String,
}

impl McpError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }
}

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for McpError {}
