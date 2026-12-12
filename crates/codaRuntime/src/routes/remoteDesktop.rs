//! 宿主机桌面远程控制原生路由（`/api/remoteDesktop/*`）。
//!
//! - 会话路由（7 条）：仅允许同账号接力（`RequestSource::Relay`）或本机桌面主人页面访问，
//!   显式拒绝本地配对设备（`RequestSource::Paired`）；绝不进入对外 `/mcp`。
//! - 管理路由（12 条）：登记于 `guard.rs` 的 `relayLocalOnly` 与 `pairedLocalOnly`，
//!   并在本模块一律再过 `guard::strictLocalWith` 严格本机守卫。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{Caller, Control, Fail, Out, guard, unavailable};
use crate::{
    dispatch::RequestSource,
    remoteDesktop::{
        IceCandidateWire, RemoteDesktopManager, SessionMode,
        manager::{
            CreateSessionRequest, ManagerError, SaveTurnRequest, SetPinRequest, TestTurnRequest,
        },
        settings::RemoteDesktopSettingsPatch,
    },
    turn::TurnError,
};
use axum::{
    body::{Body, to_bytes},
    http::{Method, StatusCode, header, request::Parts},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;

/// 远程桌面控制面中枢，由 `Control` 按需懒初始化并在停服时调用 `shutdown()`。
pub(crate) type Hub = RemoteDesktopManager;

const routeBase: &str = "/api/remotedesktop";
const maxSmallBodyBytes: usize = 64 * 1024;
const maxCandidatesBodyBytes: usize = 256 * 1024;
const maxOfferBodyBytes: usize = 512 * 1024;
const maxSessionIdLen: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Status,
    SessionCreate,
    SessionEvents,
    SessionCandidates,
    SessionOffer,
    SessionRelay,
    SessionDelete,
    SettingsGet,
    SettingsSave,
    SettingsEvents,
    SettingsConfirm,
    SettingsDisconnect,
    SettingsTrustedRevoke,
    SettingsAuditClear,
    SettingsIdentityRotate,
    SettingsTurnSave,
    SettingsTurnTest,
    SettingsPin,
    SettingsMode,
}

fn validSessionId(id: &str) -> bool {
    (1..=maxSessionIdLen).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn splitSegments(path: &str) -> Option<Vec<&str>> {
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    let prefix = trimmed.get(..routeBase.len())?;
    if !prefix.eq_ignore_ascii_case(routeBase) {
        return None;
    }
    let rest = trimmed.get(routeBase.len()..)?.strip_prefix('/')?;
    if rest.is_empty() {
        return None;
    }
    Some(rest.split('/').collect())
}

impl Op {
    /// `Route::lookup` 传入的 `path` 已去除末尾 `/` 并转为全小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let parts = splitSegments(path)?;
        let isGet = matches!(*method, Method::GET | Method::HEAD);
        let isPost = *method == Method::POST;
        let isDelete = *method == Method::DELETE;

        Some(match parts.as_slice() {
            ["status"] if isGet => Self::Status,
            ["sessions"] if isPost => Self::SessionCreate,
            ["sessions", id, "events"] if isGet && validSessionId(id) => Self::SessionEvents,
            ["sessions", id, "candidates"] if isPost && validSessionId(id) => {
                Self::SessionCandidates
            }
            ["sessions", id, "offer"] if isPost && validSessionId(id) => Self::SessionOffer,
            ["sessions", id, "relay"] if isPost && validSessionId(id) => Self::SessionRelay,
            ["sessions", id] if isDelete && validSessionId(id) => Self::SessionDelete,
            ["settings"] if isGet => Self::SettingsGet,
            ["settings"] if isPost => Self::SettingsSave,
            ["settings", "events"] if isGet => Self::SettingsEvents,
            ["settings", "confirm"] if isPost => Self::SettingsConfirm,
            ["settings", "disconnect"] if isPost => Self::SettingsDisconnect,
            ["settings", "trusted", "revoke"] if isPost => Self::SettingsTrustedRevoke,
            ["settings", "audit", "clear"] if isPost => Self::SettingsAuditClear,
            ["settings", "identity", "rotate"] if isPost => Self::SettingsIdentityRotate,
            ["settings", "turn"] if isPost => Self::SettingsTurnSave,
            ["settings", "turn", "test"] if isPost => Self::SettingsTurnTest,
            ["settings", "pin"] if isPost => Self::SettingsPin,
            ["settings", "mode"] if isPost => Self::SettingsMode,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        // 两条 NDJSON 事件流自行携带 `Cache-Control: no-store, no-transform`，避免被外层覆盖。
        !matches!(self, Self::SessionEvents | Self::SettingsEvents)
    }

    fn isSettingsOp(self) -> bool {
        matches!(
            self,
            Self::SettingsGet
                | Self::SettingsSave
                | Self::SettingsEvents
                | Self::SettingsConfirm
                | Self::SettingsDisconnect
                | Self::SettingsTrustedRevoke
                | Self::SettingsAuditClear
                | Self::SettingsIdentityRotate
                | Self::SettingsTurnSave
                | Self::SettingsTurnTest
                | Self::SettingsPin
                | Self::SettingsMode
        )
    }

    fn bodyLimit(self) -> usize {
        match self {
            Self::SessionCreate | Self::SessionOffer => maxOfferBodyBytes,
            Self::SessionCandidates => maxCandidatesBodyBytes,
            _ => maxSmallBodyBytes,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CandidatesRequest {
    candidates: Vec<IceCandidateWire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReofferRequest {
    offerSdp: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CloseSessionRequest {
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfirmRequest {
    sessionId: String,
    allow: bool,
    #[serde(default)]
    trustDevice: bool,
    #[serde(default)]
    mode: Option<SessionMode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetModeRequest {
    #[serde(default)]
    sessionId: Option<String>,
    mode: SessionMode,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DisconnectRequest {
    #[serde(default)]
    sessionId: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RevokeTrustedRequest {
    id: String,
}

fn resolveSessionAccount(caller: &Caller) -> Result<String, Fail> {
    match &caller.source {
        RequestSource::Relay(account) => {
            let trimmed = account.trim();
            if trimmed.is_empty() {
                return Err(TurnError::forbidden("接力账号身份无效").into());
            }
            Ok(trimmed.to_owned())
        }
        RequestSource::Local => {
            if caller.appPage && caller.desktop && caller.localClient && caller.localOwner {
                Ok("local".to_owned())
            } else {
                Err(
                    TurnError::forbidden("仅允许同账号接力或本机桌面主人页面访问远程控制会话")
                        .into(),
                )
            }
        }
        RequestSource::Paired(_) => {
            Err(TurnError::forbidden("共享连接不能访问远程控制").into())
        }
    }
}

fn managerFail(error: ManagerError) -> Fail {
    TurnError {
        status: error.status,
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

async fn readJsonBytes(parts: &Parts, body: Body, limit: usize) -> Result<Vec<u8>, Fail> {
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

async fn requiredJson<T: DeserializeOwned>(
    op: Op,
    parts: &Parts,
    body: Body,
) -> Result<T, Fail> {
    let bytes = readJsonBytes(parts, body, op.bodyLimit()).await?;
    if bytes.is_empty() {
        return Err(invalidBody());
    }
    serde_json::from_slice(&bytes).map_err(|_| invalidBody())
}

async fn optionalJson<T: DeserializeOwned + Default>(
    op: Op,
    parts: &Parts,
    body: Body,
) -> Result<T, Fail> {
    let bytes = readJsonBytes(parts, body, op.bodyLimit()).await?;
    if bytes.is_empty() {
        return Ok(T::default());
    }
    serde_json::from_slice(&bytes).map_err(|_| invalidBody())
}

fn sessionIdFromParts(parts: &Parts) -> Result<String, Fail> {
    splitSegments(parts.uri.path())
        .and_then(|list| list.get(1).copied())
        .filter(|id| validSessionId(id))
        .map(|id| id.to_ascii_lowercase())
        .ok_or_else(invalidBody)
}

fn queryValue<'a>(parts: &'a Parts, key: &str) -> Option<&'a str> {
    parts.uri.query()?.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (k == key).then_some(v)
    })
}

fn data(value: &impl Serialize) -> Result<Out, Fail> {
    serde_json::to_value(value)
        .map(Out::Data)
        .map_err(|_| unavailable())
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    if op.isSettingsOp() {
        guard::strictLocalWith(caller, "仅允许本机桌面客户端管理远程控制设置。")?;
    }

    let hub = control.remoteDesktopHub();

    match op {
        Op::Status => {
            let _accountKey = resolveSessionAccount(caller)?;
            let refresh = queryValue(parts, "refresh") == Some("1");
            let status = hub.status(refresh).await;
            data(&status)
        }
        Op::SessionCreate => {
            let accountKey = resolveSessionAccount(caller)?;
            let req: CreateSessionRequest = requiredJson(op, parts, body).await?;
            let headerName = parts
                .headers
                .get("x-coda-client-name")
                .and_then(|v| v.to_str().ok());
            let created = hub
                .createSession(accountKey, req, headerName)
                .await
                .map_err(managerFail)?;
            data(&created)
        }
        Op::SessionEvents => {
            let accountKey = resolveSessionAccount(caller)?;
            let sessionId = sessionIdFromParts(parts)?;
            let response = hub
                .subscribeSessionEvents(&sessionId, &accountKey)
                .map_err(managerFail)?;
            Ok(Out::Raw(response))
        }
        Op::SessionCandidates => {
            let accountKey = resolveSessionAccount(caller)?;
            let sessionId = sessionIdFromParts(parts)?;
            let req: CandidatesRequest = requiredJson(op, parts, body).await?;
            let accepted = hub
                .addViewerCandidates(&sessionId, &accountKey, req.candidates)
                .map_err(managerFail)?;
            Ok(Out::Data(json!({ "ok": true, "accepted": accepted })))
        }
        Op::SessionOffer => {
            let accountKey = resolveSessionAccount(caller)?;
            let sessionId = sessionIdFromParts(parts)?;
            let req: ReofferRequest = requiredJson(op, parts, body).await?;
            hub.reoffer(&sessionId, &accountKey, req.offerSdp)
                .await
                .map_err(managerFail)?;
            Ok(Out::Data(json!({ "ok": true })))
        }
        Op::SessionRelay => {
            let accountKey = resolveSessionAccount(caller)?;
            let sessionId = sessionIdFromParts(parts)?;
            let res = hub
                .acquireSessionRelay(&sessionId, &accountKey)
                .await
                .map_err(managerFail)?;
            data(&res)
        }
        Op::SessionDelete => {
            let accountKey = resolveSessionAccount(caller)?;
            let sessionId = sessionIdFromParts(parts)?;
            let req: CloseSessionRequest = optionalJson(op, parts, body).await?;
            let reason = req
                .reason
                .as_deref()
                .or_else(|| queryValue(parts, "reason"))
                .unwrap_or("viewer_closed");
            hub.closeSession(&sessionId, &accountKey, reason)
                .await
                .map_err(managerFail)?;
            Ok(Out::Data(json!({ "ok": true })))
        }
        Op::SettingsGet => {
            let refresh = queryValue(parts, "refresh") == Some("1");
            let view = hub.getSettingsView(refresh).await;
            data(&view)
        }
        Op::SettingsSave => {
            // 仅复用本机主人 POST 守卫，打开固定的系统设置页，不接受 URL 或执行设置写入。
            if let Some(pane) = queryValue(parts, "openPrivacy") {
                let payload: serde_json::Value = requiredJson(op, parts, body).await?;
                if !cfg!(target_os = "macos") || payload != json!({}) {
                    return Err(invalidBody());
                }
                let url = match pane {
                    "screenRecording" => "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
                    "accessibility" => "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
                    _ => return Err(invalidBody()),
                };
                let opened = tokio::task::spawn_blocking(move || {
                    std::process::Command::new("/usr/bin/open")
                        .arg(url)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .is_ok_and(|status| status.success())
                })
                .await
                .unwrap_or(false);
                if !opened {
                    return Err(TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法打开 macOS 系统设置").into());
                }
                return Ok(Out::Data(json!({ "ok": true })));
            }
            let patch: RemoteDesktopSettingsPatch = requiredJson(op, parts, body).await?;
            let view = hub.updateSettings(patch).await.map_err(managerFail)?;
            data(&view)
        }
        Op::SettingsEvents => Ok(Out::Raw(hub.subscribeHostEvents())),
        Op::SettingsConfirm => {
            let req: ConfirmRequest = requiredJson(op, parts, body).await?;
            let res = hub
                .hostConfirm(&req.sessionId, req.allow, req.trustDevice, req.mode)
                .await
                .map_err(managerFail)?;
            data(&res)
        }
        Op::SettingsDisconnect => {
            let req: DisconnectRequest = optionalJson(op, parts, body).await?;
            let res = hub.hostDisconnect(req.sessionId).await;
            data(&res)
        }
        Op::SettingsTrustedRevoke => {
            let req: RevokeTrustedRequest = requiredJson(op, parts, body).await?;
            let res = hub.revokeTrusted(&req.id).await.map_err(managerFail)?;
            data(&res)
        }
        Op::SettingsAuditClear => {
            hub.clearAudit().await.map_err(managerFail)?;
            Ok(Out::Data(json!({ "ok": true })))
        }
        Op::SettingsIdentityRotate => {
            let res = hub.rotateIdentity().await.map_err(managerFail)?;
            data(&res)
        }
        Op::SettingsTurnSave => {
            let req: SaveTurnRequest = requiredJson(op, parts, body).await?;
            let view = hub.saveTurnSettings(req).await.map_err(managerFail)?;
            data(&view)
        }
        Op::SettingsTurnTest => {
            let req: TestTurnRequest = optionalJson(op, parts, body).await?;
            let res = hub.testTurnSettings(req).await.map_err(managerFail)?;
            data(&res)
        }
        Op::SettingsPin => {
            let req: SetPinRequest = requiredJson(op, parts, body).await?;
            let view = hub.setPinSettings(req).await.map_err(managerFail)?;
            data(&view)
        }
        Op::SettingsMode => {
            let req: SetModeRequest = requiredJson(op, parts, body).await?;
            let summary = hub
                .setHostSessionMode(req.sessionId, req.mode)
                .await
                .map_err(managerFail)?;
            data(&summary)
        }
    }
}
