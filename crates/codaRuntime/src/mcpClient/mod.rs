//! 外部 MCP 客户端（N3-A）：在 Rust 宿主里连接用户接入的 MCP 服务，并导入 JSON 与 DXT/MCPB。
//!
//! 桌面缺省启用并配合原生 `/api/mcp/servers/*` 路由由 `SettingsStore` 单一写者落盘 `mcpServers`/`mcpBundles`；
//! stdio 子进程沿用 `coda_core` 的进程群与 Job。Android 继续保留 Bun 侧客户端。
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
