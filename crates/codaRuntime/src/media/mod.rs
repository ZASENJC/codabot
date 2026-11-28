//! 宿主为 s6 媒体引擎（`coda::media`）提供的凭据源与产物存储。
//!
//! - 凭据源只交给引擎本机回环代理的地址与本次启动的代理令牌，真实的账号访问令牌或供应商 Key
//!   由 `coda-core` 的代理在出站时注入，不进 Bun、事件或历史。
//! - 在线只经桌面账号权威走 SSO 网关；离线只用显式绑定的 `customProviderId`。接力中不能绑定离线
//!   供应商，在线失败不回退到离线。
//! - 产物只写进当前工作区的 `assets/generated/`。
//! - 宿主构造 `MediaHttpClient` 时不得对带凭据的请求开启 `with_allow_redirects(true)`，保持默认的禁止重定向。
//!
//! ACT: 目前没有调用方。现有 `/api/ai/media/*`、`mediaGeneration` 工具与视频渠道登记不变，也不改由
//! s6 引擎执行；留给去 Bun 计划的 N4-E 按任务装配这两个对象。
#![allow(non_snake_case, non_upper_case_globals)]
mod artifacts;
mod credentials;

pub use artifacts::WorkspaceArtifacts;
pub use credentials::{HostMediaCredentials, ProxyEndpoint};
