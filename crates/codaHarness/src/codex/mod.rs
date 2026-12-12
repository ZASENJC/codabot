//! Coda Harness 本机 Codex 内核（`codex app-server --stdio`）：
//! 负责探测本机官方 `codex` CLI、托管原生通道与 Coda 模型桥通道的 `codex app-server` 子进程，
//! 并将 Codex 原生 JSON-RPC 2.0 协议适配为统一的 Harness 外部内核接口（`acp:codex`）。

pub mod binary;
pub mod host;
pub mod hub;
pub mod mapper;

pub use host::{CodexBridgeTicket, CodexCodaCatalog, CodexCodaModel, CodexModelHost};
pub use hub::CodexHub;
