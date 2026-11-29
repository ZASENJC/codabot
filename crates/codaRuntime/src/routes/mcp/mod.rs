//! N4-H2：MCP 服务管理、状态/技能资源与页面控制的原生路由入口。
//!
//! 整组位于开发期开关 `CODA_N4_NATIVE_MCP_ADMIN=1`（`cfg!(debug_assertions)` 门控，正式版忽略）之后；
//! 开关打开时同时强制启用 N3-A 原生外部 MCP 客户端并锁定 `SettingsStore` 对 `mcpServers`/`mcpBundles` 的单一写者。
mod servers;

use super::{Caller, Control, Fail, Out, Reply, guard, unavailable};
use crate::{
    dispatch::{LocaleService, RequestSource},
    registry::control::handleControlRoute,
    turn::TurnError,
};
use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts},
    response::Response,
};
use serde_json::{Map, Value, json};

/// 开发期开关环境变量名；仅在 `cfg!(debug_assertions)` 下为 `"1"` 时启用整组 N4-H2 路由。
pub const switchVariable: &str = "CODA_N4_NATIVE_MCP_ADMIN";

const mcpSkillMarkdown: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../packages/mcp/skills/coda/SKILL.md"
));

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
    Skill,
    Status,
    ControlEvents,
    ControlResult,
    ControlState,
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
            "/api/mcp/skill" if get => Self::Skill,
            "/api/mcp/status" if get => Self::Status,
            "/api/mcp/control/events" if get => Self::ControlEvents,
            "/api/mcp/control/result" if post => Self::ControlResult,
            "/api/mcp/control/state" if post => Self::ControlState,
            _ => return None,
        })
    }

    pub(super) fn isRaw(self) -> bool {
        matches!(
            self,
            Self::Skill
                | Self::Status
                | Self::ControlEvents
                | Self::ControlResult
                | Self::ControlState
        )
    }

    /// 页面控制与 `/api/mcp/status` 须跟随原生 `PageControl`（即 `CODA_N3_NATIVE_REGISTRY=1`）一并生效，
    /// 避免只开 `CODA_N4_NATIVE_MCP_ADMIN=1` 时页面 SSE 落进 Rust 而 Bun 侧页面控制表为空。
    pub(super) fn requiresPageControl(self) -> bool {
        matches!(
            self,
            Self::Status | Self::ControlEvents | Self::ControlResult | Self::ControlState
        )
    }

    pub(super) fn noStore(self) -> bool {
        !matches!(self, Self::ControlEvents)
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
        Op::Skill | Op::Status | Op::ControlEvents | Op::ControlResult | Op::ControlState => {
            Err(unavailable())
        }
    }
}

fn originUrl(headers: &HeaderMap) -> Option<url::Url> {
    headers
        .get(header::ORIGIN)
        .or_else(|| headers.get(header::REFERER))
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| url::Url::parse(raw).ok())
}

fn resolveStatusPayload(control: &Control, headers: &HeaderMap) -> Value {
    if let Some(payload) = control
        .mcpServer
        .as_ref()
        .and_then(|reconciler| reconciler.statusPayload(headers))
    {
        return payload;
    }
    let origin = originUrl(headers);
    let appOrigin = origin.as_ref().map(|u| u.origin().ascii_serialization());
    let localOrigin = matches!(
        origin.as_ref().and_then(|u| u.host_str()),
        Some("localhost" | "127.0.0.1" | "[::1]") | None
    );
    let preferredPort = control
        .mcpAccess
        .get()
        .and_then(|access| access.current())
        .map(|(s, _)| s.port)
        .unwrap_or(10588);
    let endpoint = (!localOrigin)
        .then(|| appOrigin.as_ref().map(|o| format!("{o}/mcp")))
        .flatten();
    json!({
        "appOrigin": appOrigin,
        "endpoint": endpoint,
        "preferredPort": preferredPort,
        "port": Value::Null,
        "error": Value::Null,
        "stdio": Value::Null,
    })
}

pub(super) async fn handleRaw(
    op: Op,
    control: &Control,
    caller: &Caller,
    locale: &dyn LocaleService,
    parts: Parts,
    body: Body,
) -> Result<Out, Fail> {
    if op == Op::Skill {
        guard::appRequest(caller)?;
        let mut resp = Response::new(Body::from(mcpSkillMarkdown));
        *resp.status_mut() = StatusCode::OK;
        let headers = resp.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/markdown; charset=utf-8"),
        );
        headers.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment; filename=\"SKILL.md\""),
        );
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return Ok(Out::Raw(resp));
    }

    // 页面控制与旧 authorizeMcp 一致：设备连接（含同账号接力）一律拒绝，仅本机页面可建立控制连接。
    if matches!(
        op,
        Op::ControlEvents | Op::ControlResult | Op::ControlState
    ) && !matches!(caller.source, RequestSource::Local)
    {
        return Err(TurnError::forbidden("MCP 未开启或访问凭证无效").into());
    }

    let pageControl = control.pageControl.get().ok_or_else(unavailable)?;
    let access = control.mcpAccess.get().ok_or_else(unavailable)?;
    let runtimeStatus = if op == Op::Status {
        resolveStatusPayload(control, &parts.headers)
    } else {
        Value::Null
    };
    let request = Request::from_parts(parts, body);
    let response = handleControlRoute(
        request,
        caller.appPage,
        pageControl,
        access,
        locale,
        runtimeStatus,
    )
    .await;
    Ok(Out::Raw(response))
}
