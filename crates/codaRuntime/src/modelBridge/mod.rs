//! 本机模型桥：回环上的 HTTP 服务，让本机内核进程（目前是 `dsh` 里的「Coda 模型路由」插件）用 Coda 账号模型与自定义供应商模型生成，
//! 凭据与上游请求始终留在 Rust 里（设计 `docs/harnessDshDesign.md` §5）。
//!
//! - `server`：公共核心——懒启动的 `127.0.0.1:0` 监听、令牌表、`Host` / `Origin` 校验、请求体上限、日志口径；
//! - `dsh`：`dsh` 入口（登记、换令牌、事件流、上报、生成）与面向 `AcpHub` 的 `DshModelHost` 实现；
//! - `catalog`：模型目录（与 `/api/ai/models` 同源）；`inputs`：按工程目录得出授权输入；
//! - `request` / `generate` / `failure`：dsh 请求到内核 `ModelRequest`、流式分片回写与错误映射。
//!
//! 不是 WebView 入口、不挂任何 `/api` 路由；本机 CC 入口将来在 `server` 的 `Entrance` 上另加。
#![allow(non_snake_case, non_upper_case_globals)]

mod catalog;
mod dsh;
mod failure;
mod generate;
mod inputs;
mod request;
mod server;

pub use dsh::ModelBridge;
