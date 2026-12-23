//! 桌面原生设备连接路由（`/api/connection/{connection,devices,syncPrimary,connect,disconnect}`）。
//!
//! 取代旧 Bun `connection.ts`/`remoteConnection.ts`，原生承载桌面作为客户端连接另一台电脑的完整链路：
//! - 拒绝配对设备与同账号接力访问（与 `routes/guard.rs` 双层一致）；
//! - 响应格式对齐前端 `apps/desktop/web/src/lib/mobile.ts` 与 `deviceLink.vue`（原始 JSON，含 `restart: "reload"`）；
//! - 凭据仅存于 OS 钥匙串与 Rust `Zeroizing` 内存，不落明文磁盘，不进日志或页面。
#![allow(non_snake_case, non_upper_case_globals)]

mod direct;
mod proxy;
mod relay;
mod runtime;
mod store;
mod sync;

pub use runtime::{RemoteClient, RemoteClientConfig};

use super::{Caller, Control, Fail, Out, unavailable};
use crate::{
    desktop::Language,
    dispatch::{LocaleService, RequestSource},
    turn::TurnError,
};
use axum::{
    Json,
    body::{Body, to_bytes},
    http::{HeaderValue, Method, StatusCode, header, request::Parts},
    response::IntoResponse,
};
use runtime::ConnectFail;
use serde_json::{Map, Value, json};

const maxConnectionJsonBytes: usize = 8 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Connection,
    Devices,
    SyncPrimary,
    Connect,
    Disconnect,
}

impl Op {
    /// `path` 已去掉末尾斜杠并转小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        Some(match path {
            "/api/connection/connection" if get => Self::Connection,
            "/api/connection/devices" if get => Self::Devices,
            "/api/connection/syncprimary" if post => Self::SyncPrimary,
            "/api/connection/connect" if post => Self::Connect,
            "/api/connection/disconnect" if post => Self::Disconnect,
            _ => return None,
        })
    }
}

fn rawJson(status: StatusCode, value: Value) -> Out {
    let mut response = (status, Json(value)).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Out::Raw(response)
}

fn translateMsg(caller: &Caller, msg: &str) -> String {
    Language.translate(&caller.language, msg)
}

fn connectErrorOut(caller: &Caller, fail: ConnectFail, includeSyncedFalse: bool) -> Out {
    let translated = translateMsg(caller, &fail.message);
    let body = if includeSyncedFalse {
        json!({ "synced": false, "message": translated })
    } else {
        json!({ "message": translated })
    };
    rawJson(fail.status, body)
}

fn requireLocalConnectionAccess(caller: &Caller, requireWorkspace: bool) -> Result<(), Fail> {
    if !matches!(caller.source, RequestSource::Local) {
        return Err(TurnError::forbidden("共享连接不能访问本机管理接口").into());
    }
    if requireWorkspace && !caller.localOwner {
        return Err(TurnError::forbidden("只允许 Coda Bot 页面访问控制连接").into());
    }
    Ok(())
}

async fn readConnectionBody(parts: &Parts, body: Body) -> Result<Map<String, Value>, ConnectFail> {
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
        return Ok(Map::new());
    }
    if let Some(len) = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        && len > maxConnectionJsonBytes as u64
    {
        return Err(ConnectFail::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "请求正文过大",
        ));
    }
    let bytes = to_bytes(body, maxConnectionJsonBytes)
        .await
        .map_err(|err| {
            if std::error::Error::source(&err)
                .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
            {
                ConnectFail::new(StatusCode::PAYLOAD_TOO_LARGE, "请求正文过大")
            } else {
                ConnectFail::bad("读取请求正文失败")
            }
        })?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Map::new());
    }
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(ConnectFail::bad("参数错误")),
    }
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    parts: &Parts,
    body: Body,
    caller: &Caller,
) -> Result<Out, Fail> {
    let client = control.remoteClient().ok_or_else(unavailable)?;
    match op {
        Op::Connection => {
            requireLocalConnectionAccess(caller, false)?;
            let mut status = client.statusPayload();
            // 手动暂停连接时仍需在本机查看和解除绑定。接力来源、配对设备和工具不能读取。
            if control.desktopHost.isMobile() && caller.localOwner && !caller.agentOperation
                && let Some(account) = &client.account
                && let Ok(view) = account.currentAccount().await
                && let Some(snapshot) = view.snapshot
                && let Ok(store) = crate::continuity::claim(&control.data, &snapshot, crate::continuity::Side::Phone)
                && let Ok(bytes) = store.read("primary", 256)
                && let Ok(id) = String::from_utf8(bytes)
                && uuid::Uuid::parse_str(&id).is_ok() {
                status["botPrimaryDevice"] = serde_json::json!(id);
            }
            Ok(rawJson(StatusCode::OK, status))
        }
        Op::Devices => {
            requireLocalConnectionAccess(caller, false)?;
            Ok(rawJson(StatusCode::OK, client.devicesPayload().await))
        }
        Op::SyncPrimary => {
            requireLocalConnectionAccess(caller, true)?;
            let bodyMap = match readConnectionBody(parts, body).await {
                Ok(m) => m,
                Err(fail) => return Ok(connectErrorOut(caller, fail, true)),
            };
            let force = bodyMap
                .get("force")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let forceRelay = bodyMap
                .get("forceRelay")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match client.syncPrimary(force, forceRelay).await {
                Ok(val) => Ok(rawJson(StatusCode::OK, val)),
                Err(fail) => Ok(connectErrorOut(caller, fail, true)),
            }
        }
        Op::Connect => {
            requireLocalConnectionAccess(caller, true)?;
            let bodyMap = match readConnectionBody(parts, body).await {
                Ok(m) => m,
                Err(fail) => return Ok(connectErrorOut(caller, fail, false)),
            };
            let acceptLang = parts
                .headers
                .get(header::ACCEPT_LANGUAGE)
                .and_then(|v| v.to_str().ok());
            let result = if bodyMap.get("useSavedDirect").and_then(Value::as_bool) == Some(true) {
                client.connectUseSavedDirect().await
            } else if let Some(deviceIdVal) = bodyMap.get("deviceId") {
                match deviceIdVal.as_str() {
                    Some(id) => client.connectRelayDevice(id).await,
                    None => Err(ConnectFail::bad("请选择有效的已登录设备")),
                }
            } else if let Some(qrVal) = bodyMap.get("qrCode") {
                match qrVal.as_str() {
                    Some(qr) => client.connectDirectQr(qr, acceptLang).await,
                    None => Err(ConnectFail::bad("请扫描 Coda Bot 的互联二维码")),
                }
            } else {
                let rawCode = bodyMap
                    .get("code")
                    .and_then(Value::as_str)
                    .ok_or_else(|| ConnectFail::bad("请输入 12 位数字配对码"));
                let rawUrl = bodyMap
                    .get("url")
                    .and_then(Value::as_str)
                    .ok_or_else(|| ConnectFail::bad("连接地址无效"));
                match (rawUrl, rawCode) {
                    (Ok(url), Ok(code)) => client.connectDirectManual(url, code, acceptLang).await,
                    (Err(fail), _) | (_, Err(fail)) => Err(fail),
                }
            };
            match result {
                Ok(val) => Ok(rawJson(StatusCode::OK, val)),
                Err(fail) => Ok(connectErrorOut(caller, fail, false)),
            }
        }
        Op::Disconnect => {
            requireLocalConnectionAccess(caller, true)?;
            let bodyMap = match readConnectionBody(parts, body).await {
                Ok(m) => m,
                Err(fail) => return Ok(connectErrorOut(caller, fail, false)),
            };
            let clearSavedDirect = bodyMap
                .get("clearSavedDirect")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match client.disconnect(clearSavedDirect).await {
                Ok(val) => Ok(rawJson(StatusCode::OK, val)),
                Err(fail) => Ok(connectErrorOut(caller, fail, false)),
            }
        }
    }
}
