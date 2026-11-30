//! 媒体能力、视频渠道适配器、音乐档案、持久化媒体任务引擎与 s6 引擎凭据/产物适配。
//!
//! - `/api/ai/media/*` 路由与插件 `media` 服务 15 个动作共用 `MediaTaskEngine`；
//! - 在线只经 `DesktopAccountAuthority` 走模型网关；离线只用显式绑定的 `customProviderId`；
//! - 接力中不能绑定离线供应商，在线失败不回退到离线；
//! - 产物只写进当前工作区的 `assets/generated/` 并登记 `.coda.json`。
#![allow(non_snake_case, non_upper_case_globals)]
mod artifacts;
pub mod compat;
mod credentials;
pub mod musicCatalog;
pub mod service;
pub mod storage;
pub mod tasks;
pub mod validation;
pub mod videoChannels;

pub use artifacts::WorkspaceArtifacts;
pub use credentials::{HostMediaCredentials, ProxyEndpoint};
pub use service::{NativeMediaTasks, installDefaultNativeMedia};
pub(crate) use service::defaultNativeMedia;
pub use tasks::{BackgroundActivity, BackgroundActivityHost, MediaTaskEngine};
