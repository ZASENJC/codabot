//! N4-H1 / N2-E：插件、节点与扩展管理原生路由（22 条，桌面缺省启用）。
//!
//! 桌面缺省由 Rust 接管并锁定 `SettingsStore` 的 `toolConfigs`/`nodeConfigs`/`extConfigs` 单一写者，
//! 不允许半切；Bun 同名路由文件仅为 Android 保留（N1-H/N5-C 删除）。
//!
//! 路由清单：
//! - 工具插件（8）：`/api/tools/{client,get,renderers,action,install,save,setEnabled,uninstall}`
//! - 导出与桌面安装（2）：`/api/plugins/export`、`/api/desktop/plugins/install`
//! - 节点（6）：`/api/nodes/{files,get,install,save,setEnabled,uninstall}`
//! - 扩展（6）：`/api/ext/{list,read,install,save,setEnabled,uninstall}`
#![allow(non_snake_case, non_upper_case_globals)]
mod export;
#[cfg(feature = "work")]
mod ext;
#[cfg_attr(not(feature = "work"), allow(dead_code))]
pub(crate) mod manifest;
#[cfg(feature = "work")]
mod nodes;
mod tools;
pub(super) mod webSearch;

use super::{
    Caller, Control, Fail, Out,
    files::fsPath::fail,
    input,
};
use crate::plugins::PluginRuntime;
use axum::{
    body::Body,
    http::{Method, StatusCode, request::Parts},
};
use std::{path::PathBuf, sync::Arc};

pub(super) fn badRequest(message: impl Into<String>) -> Fail {
    fail(StatusCode::BAD_REQUEST, message)
}

pub(super) fn forbidden(message: impl Into<String>) -> Fail {
    fail(StatusCode::FORBIDDEN, message)
}

pub(super) fn notFound(message: impl Into<String>) -> Fail {
    fail(StatusCode::NOT_FOUND, message)
}

/// 插件管理原生路由运行配置（由桌面外壳在启动时注入一次）。
pub struct PluginAdminConfig {
    pub enabled: bool,
    pub runtime: Option<Arc<PluginRuntime>>,
    pub productToolsDir: Option<PathBuf>,
    pub v2BuiltinDir: Option<PathBuf>,
    pub nodesDir: Option<PathBuf>,
    pub extDir: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    ToolsGet,
    ToolsClient,
    ToolsRenderers,
    ToolsAction,
    ToolsInstall,
    ToolsSave,
    ToolsSetEnabled,
    ToolsUninstall,
    PluginsExport,
    DesktopPluginsInstall,
    #[cfg(feature = "work")]
    NodesFiles,
    #[cfg(feature = "work")]
    NodesGet,
    #[cfg(feature = "work")]
    NodesInstall,
    #[cfg(feature = "work")]
    NodesSave,
    #[cfg(feature = "work")]
    NodesSetEnabled,
    #[cfg(feature = "work")]
    NodesUninstall,
    #[cfg(feature = "work")]
    ExtList,
    #[cfg(feature = "work")]
    ExtRead,
    #[cfg(feature = "work")]
    ExtInstall,
    #[cfg(feature = "work")]
    ExtSave,
    #[cfg(feature = "work")]
    ExtSetEnabled,
    #[cfg(feature = "work")]
    ExtUninstall,
}

impl Op {
    /// `path` 已去掉末尾斜杠并转小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        let put = *method == Method::PUT;
        let del = *method == Method::DELETE;
        Some(match path {
            "/api/tools/get" if get => Self::ToolsGet,
            "/api/tools/client" if get => Self::ToolsClient,
            "/api/tools/renderers" if get => Self::ToolsRenderers,
            "/api/tools/action" if post => Self::ToolsAction,
            "/api/tools/install" if post => Self::ToolsInstall,
            "/api/tools/save" if put => Self::ToolsSave,
            "/api/tools/setenabled" if put => Self::ToolsSetEnabled,
            "/api/tools/uninstall" if del => Self::ToolsUninstall,
            "/api/plugins/export" if get => Self::PluginsExport,
            "/api/desktop/plugins/install" if post => Self::DesktopPluginsInstall,
            #[cfg(feature = "work")]
            "/api/nodes/files" if get => Self::NodesFiles,
            #[cfg(feature = "work")]
            "/api/nodes/get" if get => Self::NodesGet,
            #[cfg(feature = "work")]
            "/api/nodes/install" if post => Self::NodesInstall,
            #[cfg(feature = "work")]
            "/api/nodes/save" if put => Self::NodesSave,
            #[cfg(feature = "work")]
            "/api/nodes/setenabled" if put => Self::NodesSetEnabled,
            #[cfg(feature = "work")]
            "/api/nodes/uninstall" if del => Self::NodesUninstall,
            #[cfg(feature = "work")]
            "/api/ext/list" if get => Self::ExtList,
            #[cfg(feature = "work")]
            "/api/ext/read" if get => Self::ExtRead,
            #[cfg(feature = "work")]
            "/api/ext/install" if post => Self::ExtInstall,
            #[cfg(feature = "work")]
            "/api/ext/save" if put => Self::ExtSave,
            #[cfg(feature = "work")]
            "/api/ext/setenabled" if put => Self::ExtSetEnabled,
            #[cfg(feature = "work")]
            "/api/ext/uninstall" if del => Self::ExtUninstall,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        match self {
            Self::PluginsExport => true,
            #[cfg(feature = "work")]
            Self::NodesGet | Self::ExtList => true,
            _ => false,
        }
    }
}

pub(super) fn requireLocal(caller: &Caller, message: &'static str) -> Result<(), Fail> {
    if !caller.localOwner {
        return Err(forbidden(message));
    }
    Ok(())
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    let map = input(parts, body).await?;
    #[cfg(not(feature = "work"))]
    let _ = parts;
    match op {
        Op::ToolsGet => tools::handleGet(control, caller).await,
        Op::ToolsClient => tools::handleClient(control, &map).await,
        Op::ToolsRenderers => tools::handleRenderers(control).await,
        Op::ToolsAction => tools::handleAction(control, caller, &map).await,
        Op::ToolsInstall => tools::handleInstall(control, caller, &map).await,
        Op::ToolsSave => tools::handleSave(control, caller, &map).await,
        Op::ToolsSetEnabled => tools::handleSetEnabled(control, caller, &map).await,
        Op::ToolsUninstall => tools::handleUninstall(control, caller, &map).await,
        Op::PluginsExport => export::handleExport(control, caller, &map).await,
        Op::DesktopPluginsInstall => export::handleDesktopInstall(control, caller, &map).await,
        #[cfg(feature = "work")]
        Op::NodesFiles => nodes::handleFiles(control, parts, &map).await,
        #[cfg(feature = "work")]
        Op::NodesGet => nodes::handleGet(control, caller).await,
        #[cfg(feature = "work")]
        Op::NodesInstall => nodes::handleInstall(control, caller, &map).await,
        #[cfg(feature = "work")]
        Op::NodesSave => nodes::handleSave(control, caller, &map).await,
        #[cfg(feature = "work")]
        Op::NodesSetEnabled => nodes::handleSetEnabled(control, caller, &map).await,
        #[cfg(feature = "work")]
        Op::NodesUninstall => nodes::handleUninstall(control, caller, &map).await,
        #[cfg(feature = "work")]
        Op::ExtList => ext::handleList(control, caller).await,
        #[cfg(feature = "work")]
        Op::ExtRead => ext::handleRead(control, parts, &map).await,
        #[cfg(feature = "work")]
        Op::ExtInstall => ext::handleInstall(control, caller, &map).await,
        #[cfg(feature = "work")]
        Op::ExtSave => ext::handleSave(control, caller, &map).await,
        #[cfg(feature = "work")]
        Op::ExtSetEnabled => ext::handleSetEnabled(control, caller, &map).await,
        #[cfg(feature = "work")]
        Op::ExtUninstall => ext::handleUninstall(control, caller, &map).await,
    }
}
