//! Coda 客户端的原生产品运行时（模块边界见 `crates/codaRuntime/readme.md`）。
//!
//! 由桌面外壳装配（Android 仍走 Bun，N1-H 接线前不链接本 crate），向下依赖 `coda-kernel`、`coda-plugin-host`、`coda-host`、
//! `coda-core` 与 `coda-contracts`，不得被它们反向依赖。产品回合、入口分派、工具注册与业务 I/O
//! 编排放在这里；C3 适配留在 `codaKernel`，存储、授权代理与进程原语留在 `codaCore`。
//! 各批次只在自己的子模块内实现，跨模块接口经本文件的 `pub mod` 公开。
pub mod activity;
pub mod approval;
pub(crate) mod bot;
pub(crate) mod botIdentity;
pub(crate) mod browserProtocol;
pub mod builtinTools;
pub mod context;
pub(crate) mod continuity;
pub mod delegation;
pub mod desktop;
pub mod dispatch;
pub mod driver;
pub mod management;
pub mod mcpServer;
pub mod events;
pub mod files;
pub mod goal;
pub mod goalState;
pub mod groupRoom;
pub mod history;
pub mod interactions;
pub mod memory;
pub mod mobile;
pub mod model;
pub(crate) mod operationBinding;
pub mod pageControl;
pub mod policy;
pub(crate) mod pricing;
pub(crate) mod privateFile;
#[cfg(any(feature = "work", feature = "harness", feature = "science"))]
pub(crate) mod productState;
pub mod profile;
#[cfg(feature = "bot")]
pub mod permissionConnector;
#[cfg(feature = "bot")]
pub mod qqChatMemory;
#[cfg(feature = "science")]
pub mod science;
pub(crate) mod settings;
pub mod shell;
pub mod steering;
pub mod tools;
pub mod turn;
pub(crate) mod turnError;
pub(crate) mod usage;
#[cfg(feature = "work")]
pub mod workspaceCollab;
#[cfg(feature = "work")]
pub(crate) mod workspaceToolkit;
pub mod media;
pub mod mcpClient;
pub(crate) mod loopback;
pub(crate) mod request;
pub mod routes;
pub mod plugins;
pub mod registry;
#[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
pub mod deviceScreen;
#[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]
pub mod remoteDesktop;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub mod executors;
#[cfg(feature = "harness")]
pub(crate) mod harnessAccess;
#[cfg(feature = "harness")]
pub(crate) mod harnessToolkit;
#[cfg(feature = "harness")]
pub mod modelBridge;
#[cfg(all(feature = "harness", any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) mod browserToolkit;

/// 安装进程级缺省 `rustls`（`ring`）密码提供方（线程安全、幂等）。
/// 工作区内的 `reqwest 0.13` 开启了 `rustls-no-provider`，提前注册可避免 Tauri、`rmcp` 等依赖构建默认客户端时 panic。
#[allow(non_snake_case)]
pub fn ensureCryptoProvider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}
