//! N4-H1：插件、节点与扩展管理原生路由（22 条）。
//!
//! 整组位于开发开关 `CODA_N4_NATIVE_PLUGIN_ADMIN=1`（`cfg!(debug_assertions)` 门控，正式版忽略）之后；
//! 开启时强制要求 `CODA_N2_NATIVE_PLUGINS=1` 同时生效并锁定 `SettingsStore` 的
//! `toolConfigs`/`nodeConfigs`/`extConfigs` 单一写者，不允许半切。
//!
//! 路由清单（不含 `/api/modules/*`）：
//! - 工具插件（8）：`/api/tools/{client,get,renderers,action,install,save,setEnabled,uninstall}`
//! - 导出与桌面安装（2）：`/api/plugins/export`、`/api/desktop/plugins/install`
//! - 节点（6）：`/api/nodes/{files,get,install,save,setEnabled,uninstall}`
//! - 扩展（6）：`/api/ext/{list,read,install,save,setEnabled,uninstall}`
#![allow(non_snake_case, non_upper_case_globals)]
mod export;
mod ext;
mod manifest;
mod nodes;
mod tools;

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

/// 开发期开关环境变量名（仅 `cfg!(debug_assertions)` 门控，正式版忽略；要求同时设 `CODA_N2_NATIVE_PLUGINS=1`）。
pub const switchVariable: &str = "CODA_N4_NATIVE_PLUGIN_ADMIN";

/// N4-H1 运行配置（由桌面外壳在启动时注入一次）。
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
    NodesFiles,
    NodesGet,
    NodesInstall,
    NodesSave,
    NodesSetEnabled,
    NodesUninstall,
    ExtList,
    ExtRead,
    ExtInstall,
    ExtSave,
    ExtSetEnabled,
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
            "/api/nodes/files" if get => Self::NodesFiles,
            "/api/nodes/get" if get => Self::NodesGet,
            "/api/nodes/install" if post => Self::NodesInstall,
            "/api/nodes/save" if put => Self::NodesSave,
            "/api/nodes/setenabled" if put => Self::NodesSetEnabled,
            "/api/nodes/uninstall" if del => Self::NodesUninstall,
            "/api/ext/list" if get => Self::ExtList,
            "/api/ext/read" if get => Self::ExtRead,
            "/api/ext/install" if post => Self::ExtInstall,
            "/api/ext/save" if put => Self::ExtSave,
            "/api/ext/setenabled" if put => Self::ExtSetEnabled,
            "/api/ext/uninstall" if del => Self::ExtUninstall,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        matches!(self, Self::NodesGet | Self::ExtList | Self::PluginsExport)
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
        Op::NodesFiles => nodes::handleFiles(control, parts, &map).await,
        Op::NodesGet => nodes::handleGet(control, caller).await,
        Op::NodesInstall => nodes::handleInstall(control, caller, &map).await,
        Op::NodesSave => nodes::handleSave(control, caller, &map).await,
        Op::NodesSetEnabled => nodes::handleSetEnabled(control, caller, &map).await,
        Op::NodesUninstall => nodes::handleUninstall(control, caller, &map).await,
        Op::ExtList => ext::handleList(control, caller).await,
        Op::ExtRead => ext::handleRead(control, parts, &map).await,
        Op::ExtInstall => ext::handleInstall(control, caller, &map).await,
        Op::ExtSave => ext::handleSave(control, caller, &map).await,
        Op::ExtSetEnabled => ext::handleSetEnabled(control, caller, &map).await,
        Op::ExtUninstall => ext::handleUninstall(control, caller, &map).await,
    }
}
