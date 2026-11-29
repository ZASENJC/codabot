//! N4-H2：MCP 服务管理、状态/技能资源与页面控制的原生路由入口。
//!
//! 整组位于开发期开关 `CODA_N4_NATIVE_MCP_ADMIN=1`（`cfg!(debug_assertions)` 门控，正式版忽略）之后；
//! 开关打开时同时强制启用 N3-A 原生外部 MCP 客户端并锁定 `SettingsStore` 对 `mcpServers`/`mcpBundles` 的单一写者。
mod servers;

use super::{Caller, Control, Reply};
use axum::http::Method;
use serde_json::{Map, Value};

/// 开发期开关环境变量名；仅在 `cfg!(debug_assertions)` 下为 `"1"` 时启用整组 N4-H2 路由。
pub const switchVariable: &str = "CODA_N4_NATIVE_MCP_ADMIN";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    ServersList,
    ServersSave,
    ServersRemove,
    ServersSetEnabled,
    ServersTest,
    ServersImportJson,
    ServersImportDxt,
    ServersInspectDxt,
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        let put = *method == Method::PUT;
        let delete = *method == Method::DELETE;
        Some(match path {
            "/api/mcp/servers/list" if get => Self::ServersList,
            "/api/mcp/servers/save" if put => Self::ServersSave,
            "/api/mcp/servers/remove" if delete => Self::ServersRemove,
            "/api/mcp/servers/setenabled" if post => Self::ServersSetEnabled,
            "/api/mcp/servers/test" if post => Self::ServersTest,
            "/api/mcp/servers/importjson" if post => Self::ServersImportJson,
            "/api/mcp/servers/importdxt" if post => Self::ServersImportDxt,
            "/api/mcp/servers/inspectdxt" if post => Self::ServersInspectDxt,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        true
    }
}

pub(super) async fn handleServer(
    op: Op,
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    match op {
        Op::ServersList => servers::list(control, caller).await,
        Op::ServersSave => servers::save(control, caller, input).await,
        Op::ServersRemove => servers::remove(control, caller, input).await,
        Op::ServersSetEnabled => servers::setEnabled(control, caller, input).await,
        Op::ServersTest => servers::test(control, caller, input).await,
        Op::ServersImportJson => servers::importJson(control, caller, input).await,
        Op::ServersImportDxt => servers::importDxt(control, caller, input).await,
        Op::ServersInspectDxt => servers::inspectDxt(control, caller, input).await,
    }
}
