//! Harness 外部 ACP / 本地内核原生路由（`/api/harness/acp/*`，按供应商接入：官方 `agy acp`、`dsh` 与本机 `codex app-server`）。
//!
//! 仅在 `harness` feature 下编译；全部路由（含 GET 与事件流）先过 `devicePolicy`
//! （`relayLocalOnly` + `pairedLocalOnly`），再过严格本机守卫 `guard::strictLocal`（`C-5`）。
//! 所有路由接受可选查询参数 `vendor=agy|dsh|codex`（缺省 `agy`，非法值 `400 ACP_VENDOR_INVALID`）选中对应供应商的中枢，
//! 事件流也按供应商分开。

mod kernels;
pub(super) use kernels::Kernels;

use super::{Caller, Control, Fail, Out, guard};
use crate::{
    events::{self, StreamKind},
    turn::TurnError,
};
use axum::{
    body::{Body, to_bytes},
    http::{Method, StatusCode, header, request::Parts},
};
use coda_harness::acp::{
    AcpError, AcpVendorId, KernelHub,
    api::{
        AcpAuthRequest, AcpCloseSessionRequest, AcpCreateSessionRequest, AcpElicitReplyRequest,
        AcpListSessionsRequest, AcpOpenSessionRequest, AcpPermissionReplyRequest, AcpPromptRequest,
        AcpSetConfigRequest, AcpSettingsUpdateRequest,
    },
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;

const routeBase: &str = "/api/harness/acp";
const maxBodyBytes: usize = 64 * 1024;
/// Prompt 正文上限：允许附带多张 base64 截图或工作区文件引用。
const maxPromptBytes: usize = 32 * 1024 * 1024;
const maxSessionIdLen: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Status,
    Usage,
    SettingsUpdate,
    Auth,
    Logout,
    SessionsList,
    SessionsCreate,
    SessionsOpen,
    SessionsClose,
    SessionConfig,
    SessionPrompt,
    SessionCancel,
    SessionPermission,
    SessionElicit,
    SessionFork,
    SessionCodex,
    SessionModelsRefresh,
    Events,
}

fn validSessionId(id: &str) -> bool {
    (1..=maxSessionIdLen).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn segments(path: &str) -> Option<Vec<&str>> {
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with(routeBase) {
        return None;
    }
    let rest = trimmed.get(routeBase.len()..)?.strip_prefix('/')?;
    Some(rest.split('/').collect())
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        if !coda_harness::isHarnessRoutePath(path) {
            return None;
        }
        let parts = segments(path)?;
        let lowerParts: Vec<String> = parts.iter().map(|s| s.to_ascii_lowercase()).collect();
        let refs: Vec<&str> = lowerParts.iter().map(String::as_str).collect();
        Some(match (method.as_str(), refs.as_slice()) {
            ("GET", ["status"]) => Self::Status,
            ("GET", ["usage"]) => Self::Usage,
            ("PATCH", ["settings"]) => Self::SettingsUpdate,
            ("POST", ["auth"]) => Self::Auth,
            ("POST", ["logout"]) => Self::Logout,
            ("POST", ["sessions", "list"]) => Self::SessionsList,
            ("POST", ["sessions", "create"]) => Self::SessionsCreate,
            ("POST", ["sessions", "open"]) => Self::SessionsOpen,
            ("POST", ["sessions", "close"]) => Self::SessionsClose,
            ("POST", ["sessions", id, "config"]) if validSessionId(id) => Self::SessionConfig,
            ("POST", ["sessions", id, "prompt"]) if validSessionId(id) => Self::SessionPrompt,
            ("POST", ["sessions", id, "cancel"]) if validSessionId(id) => Self::SessionCancel,
            ("POST", ["sessions", id, "permission"]) if validSessionId(id) => {
                Self::SessionPermission
            }
            ("POST", ["sessions", id, "elicit"]) if validSessionId(id) => Self::SessionElicit,
            ("POST", ["sessions", id, "codex"]) if validSessionId(id) => Self::SessionCodex,
            ("POST", ["sessions", id, "fork"]) if validSessionId(id) => Self::SessionFork,
            ("POST", ["sessions", id, "models", "refresh"]) if validSessionId(id) => {
                Self::SessionModelsRefresh
            }
            ("GET", ["events"]) => Self::Events,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        self != Self::Events
    }

    fn bodyLimit(self) -> usize {
        match self {
            Self::SessionPrompt => maxPromptBytes,
            _ => maxBodyBytes,
        }
    }
}

pub(super) fn acpFail(error: AcpError) -> Fail {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    TurnError {
        status,
        message: error.message,
        code: error.code.map(str::to_owned),
    }
    .into()
}

fn invalidBody() -> Fail {
    Fail {
        error: TurnError::bad("参数错误"),
        data: Some(Box::new(json!(["请求正文不是有效的参数对象"]))),
    }
}

async fn readBody(parts: &Parts, body: Body, limit: usize) -> Result<Vec<u8>, Fail> {
    let tooLarge =
        || -> Fail { TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "请求正文过大").into() };
    let declared = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    if declared.is_some_and(|n| n > limit) {
        return Err(tooLarge());
    }
    let bytes = to_bytes(body, limit).await.map_err(|error| {
        if std::error::Error::source(&error)
            .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
        {
            tooLarge()
        } else {
            TurnError::bad("读取请求正文失败").into()
        }
    })?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Vec::new());
    }
    let isJson = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        });
    if !isJson {
        return Err(invalidBody());
    }
    Ok(bytes.to_vec())
}

async fn required<T: DeserializeOwned>(op: Op, parts: &Parts, body: Body) -> Result<T, Fail> {
    jsonBody(parts, body, op.bodyLimit()).await
}

pub(super) async fn jsonBody<T: DeserializeOwned>(parts: &Parts, body: Body, limit: usize) -> Result<T, Fail> {
    let bytes = readBody(parts, body, limit).await?;
    serde_json::from_slice(&bytes).map_err(|_| invalidBody())
}

fn data(value: &impl Serialize) -> Result<Out, Fail> {
    serde_json::to_value(value)
        .map(Out::Data)
        .map_err(|_| super::unavailable())
}

fn ok() -> Result<Out, Fail> {
    Ok(Out::Data(json!({ "ok": true })))
}

/// 保留原始路径中 `sessionId` 的大小写。
fn sessionIdFromParts(parts: &Parts) -> Result<String, Fail> {
    segments(parts.uri.path())
        .and_then(|list| list.get(1).copied())
        .filter(|id| validSessionId(id))
        .map(str::to_owned)
        .ok_or_else(invalidBody)
}

fn queryFlag<'a>(parts: &'a Parts, key: &str) -> Option<&'a str> {
    parts.uri.query()?.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (k == key).then_some(v)
    })
}

/// 解析查询参数 `vendor`：缺省 `agy`，只认 `agy` / `dsh` / `codex`。
fn vendorFromQuery(parts: &Parts) -> Result<AcpVendorId, Fail> {
    match queryFlag(parts, "vendor") {
        None => Ok(AcpVendorId::Agy),
        Some(text) => AcpVendorId::parse(text).ok_or_else(|| {
            acpFail(AcpError::bad(
                "ACP_VENDOR_INVALID",
                "vendor 只能是 agy、dsh 或 codex",
            ))
        }),
    }
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    guard::strictLocal(caller)?;
    if matches!(op, Op::SessionPrompt | Op::SessionConfig | Op::SessionCancel | Op::SessionPermission | Op::SessionElicit | Op::SessionFork | Op::SessionCodex | Op::SessionModelsRefresh)
        && control.harnessRelay.hasControl(&super::harnessRelay::kernelKey(vendorFromQuery(parts)?, &sessionIdFromParts(parts)?)) {
        return Err(TurnError::busy("手机正在控制此会话，请先收回控制权").into());
    }
    let hub = control.kernels.hub(
        vendorFromQuery(parts)?,
        &control.data,
        control.model.as_ref(),
        &control.toolkits,
    );
    match op {
        Op::Status => {
            let probeConnect = queryFlag(parts, "connect") != Some("0");
            data(&hub.status(probeConnect).await)
        }
        Op::Usage => {
            let force = queryFlag(parts, "force") == Some("1");
            data(&hub.usage(force).await.map_err(acpFail)?)
        }
        Op::SettingsUpdate => {
            let patch: AcpSettingsUpdateRequest = required(op, parts, body).await?;
            data(&hub.updateSettings(patch).await.map_err(acpFail)?)
        }
        Op::Auth => {
            let req: AcpAuthRequest = required(op, parts, body).await?;
            data(&hub.authenticate(req).await.map_err(acpFail)?)
        }
        Op::Logout => {
            data(&hub.logout().await.map_err(acpFail)?)
        }
        Op::SessionsList => {
            let req: AcpListSessionsRequest = required(op, parts, body).await?;
            data(&hub.listSessions(req).await.map_err(acpFail)?)
        }
        Op::SessionsCreate => {
            let req: AcpCreateSessionRequest = required(op, parts, body).await?;
            data(&hub.createSession(req).await.map_err(acpFail)?)
        }
        Op::SessionsOpen => {
            let req: AcpOpenSessionRequest = required(op, parts, body).await?;
            data(&hub.openSession(req).await.map_err(acpFail)?)
        }
        Op::SessionsClose => {
            let req: AcpCloseSessionRequest = required(op, parts, body).await?;
            control.harnessRelay.reclaim(&super::harnessRelay::kernelKey(vendorFromQuery(parts)?, &req.sessionId));
            hub.closeSession(req).await.map_err(acpFail)?;
            ok()
        }
        Op::SessionConfig => {
            let sid = sessionIdFromParts(parts)?;
            let req: AcpSetConfigRequest = required(op, parts, body).await?;
            data(&hub.setConfigOption(&sid, req).await.map_err(acpFail)?)
        }
        Op::SessionPrompt => {
            let sid = sessionIdFromParts(parts)?;
            let req: AcpPromptRequest = required(op, parts, body).await?;
            data(&hub.promptSession(&sid, req).await.map_err(acpFail)?)
        }
        Op::SessionCancel => {
            let sid = sessionIdFromParts(parts)?;
            hub.cancelSession(&sid).await.map_err(acpFail)?;
            ok()
        }
        Op::SessionPermission => {
            let sid = sessionIdFromParts(parts)?;
            let req: AcpPermissionReplyRequest = required(op, parts, body).await?;
            hub.replyPermission(&sid, req).map_err(acpFail)?;
            ok()
        }
        Op::SessionElicit => {
            let sid = sessionIdFromParts(parts)?;
            let req: AcpElicitReplyRequest = required(op, parts, body).await?;
            hub.replyElicit(&sid, req).map_err(acpFail)?;
            ok()
        }
        Op::SessionCodex => {
            let KernelHub::Codex(codex) = hub else {
                return Err(acpFail(AcpError::unsupported("此操作只适用于本机 Codex")));
            };
            let sid = sessionIdFromParts(parts)?;
            let req: coda_harness::codex::hub::CodexAction = required(op, parts, body).await?;
            Ok(Out::Data(codex.action(&sid, req).await.map_err(acpFail)?))
        }
        Op::SessionFork => {
            let sid = sessionIdFromParts(parts)?;
            data(&hub.forkSession(&sid).await.map_err(acpFail)?)
        }
        Op::SessionModelsRefresh => {
            let sid = sessionIdFromParts(parts)?;
            hub.refreshModels(&sid).map_err(acpFail)?;
            ok()
        }
        Op::Events => {
            let stream = hub.openStream();
            let streamId = stream.streamId;
            let closer = hub.clone();
            let response = events::pipe(StreamKind::Persistent, stream.lines, move || {
                closer.closeStream(&streamId)
            });
            Ok(Out::Raw(response))
        }
    }
}
