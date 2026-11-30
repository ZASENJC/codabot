//! 桌面原生设备连接状态路由（`/api/connection/{connection,devices,syncPrimary,connect,disconnect}`）。
//!
//! 取代旧 Bun `connection.ts`/`remoteConnection.ts` 对本机桌面连接状态与同账号设备列表的响应：
//! - 拒绝配对设备与同账号接力访问（与 `routes/guard.rs` 双层一致）；
//! - 响应格式对齐前端 `apps/desktop/web/src/lib/mobile.ts`（直接返回原始 JSON，不套 `{ code, data, message }` 壳）；
//! - 桌面作为主工作区供手机/网页连接的能力由 `NativeLink` 全量原生提供；桌面作为客户端连接另一台电脑的出站代理暂未原生化，`connect` 返回明确 501 提示。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{Caller, Control, Fail, Out, input};
use crate::{dispatch::RequestSource, turn::TurnError};
use axum::{
    Json,
    body::Body,
    http::{HeaderValue, Method, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use coda_core::{
    desktopAccount::PublishRelayClientInput,
    storage::{ScopedFiles, WriteMode},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const connectionFile: &str = "mobileConnection.json";
const directConnectionFile: &str = "mobileDirectConnection.json";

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

fn nowMillis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn readJsonFile(data: &Path, name: &str) -> Option<Value> {
    let files = ScopedFiles::openUnleased(data).ok()?;
    let bytes = files.read(name, 256 * 1024).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn readManualDisconnect(data: &Path) -> bool {
    let Some(saved) = readJsonFile(data, connectionFile) else {
        return false;
    };
    saved.get("mode").and_then(Value::as_str) == Some("local")
        && saved.get("manualDisconnect").and_then(Value::as_bool) == Some(true)
}

fn readPairedSummary(data: &Path) -> Value {
    let Some(saved) = readJsonFile(data, directConnectionFile) else {
        return Value::Null;
    };
    let Some(name) = saved.get("name").and_then(Value::as_str) else {
        return Value::Null;
    };
    let Some(url) = saved.get("url").and_then(Value::as_str) else {
        return Value::Null;
    };
    let Ok(parsed) = url::Url::parse(url) else {
        return Value::Null;
    };
    let isPublic = parsed
        .host_str()
        .is_some_and(|h| !matches!(h, "localhost" | "127.0.0.1" | "::1") && h.parse::<std::net::IpAddr>().is_err());
    let mut out = json!({
        "name": name,
        "url": url,
        "isPublic": isPublic,
    });
    if let Some(deviceId) = saved.get("deviceId").and_then(Value::as_str) {
        out["deviceId"] = json!(deviceId);
    }
    if let Some(fp) = saved.get("shortFingerprint").and_then(Value::as_str) {
        out["shortFingerprint"] = json!(fp);
    }
    out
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

pub(super) async fn handle(
    op: Op,
    control: &Control,
    parts: &Parts,
    body: Body,
    caller: &Caller,
) -> Result<Out, Fail> {
    let appVersion = control
        .mobileLink
        .as_ref()
        .map(|l| l.appVersion().to_owned())
        .unwrap_or_default();
    match op {
        Op::Connection => {
            requireLocalConnectionAccess(caller, false)?;
            let data = control.data.clone();
            let (manualDisconnect, pairedConnection) = tokio::task::spawn_blocking(move || {
                (readManualDisconnect(&data), readPairedSummary(&data))
            })
            .await
            .map_err(|_| super::unavailable())?;
            Ok(rawJson(
                StatusCode::OK,
                json!({
                    "mode": "local",
                    "appVersion": appVersion,
                    "manualDisconnect": manualDisconnect,
                    "pairedConnection": pairedConnection,
                    "allowCustomModels": true,
                }),
            ))
        }
        Op::Devices => {
            requireLocalConnectionAccess(caller, false)?;
            let data = control.data.clone();
            let pairedConnection = tokio::task::spawn_blocking(move || readPairedSummary(&data))
                .await
                .map_err(|_| super::unavailable())?;
            let localDeviceId = control
                .mobileLink
                .as_ref()
                .map(|l| l.localDeviceId().to_owned())
                .unwrap_or_default();
            let relayStatus = match &control.mobileLink {
                Some(link) => link.cloudRelayStatus().await.ok(),
                None => None,
            };
            let localPrimary = relayStatus
                .as_ref()
                .and_then(|v| v.get("primaryWorkspace"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let localPrimaryDirectory = relayStatus
                .as_ref()
                .and_then(|v| v.get("primaryDirectory"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let deviceName = relayStatus
                .as_ref()
                .and_then(|v| v.get("deviceName"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("Coda Bot")
                .to_owned();
            let lanAddresses = relayStatus
                .as_ref()
                .and_then(|v| v.get("lanAddresses"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let relayConnected = relayStatus
                .as_ref()
                .and_then(|v| v.get("connected"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let relayEnabled = relayStatus
                .as_ref()
                .and_then(|v| v.get("enabled"))
                .and_then(Value::as_bool)
                .unwrap_or(false);

            let platform = if cfg!(target_os = "macos") {
                "darwin"
            } else if cfg!(windows) {
                "win32"
            } else {
                "linux"
            };

            if let Some(account) = control.account.clone()
                && !localDeviceId.is_empty()
            {
                let clientId = localDeviceId.clone();
                let name = deviceName.clone();
                let ver = appVersion.clone();
                tokio::spawn(async move {
                    let _ = account
                        .publishRelayClientMetadata(
                            PublishRelayClientInput {
                                clientId,
                                name,
                                platform: Some(platform.to_owned()),
                                appVersion: Some(ver),
                                connectedDeviceId: None,
                                connectedDeviceName: None,
                                transport: Some("none".to_owned()),
                            },
                            false,
                        )
                        .await;
                });
            }

            let listed = match &control.account {
                Some(account) => account
                    .listRelayDevices(
                        (!localDeviceId.is_empty()).then_some(localDeviceId.as_str()),
                        None,
                    )
                    .await
                    .ok(),
                None => None,
            };

            let mut clientMap: HashMap<String, Value> = HashMap::new();
            if let Some(ref res) = listed {
                for client in &res.clients {
                    if client.id != localDeviceId
                        && let Ok(val) = serde_json::to_value(client)
                    {
                        clientMap.insert(client.id.clone(), val);
                    }
                }
            }
            if let Some(lanClients) = relayStatus
                .as_ref()
                .and_then(|v| v.get("clients"))
                .and_then(Value::as_array)
            {
                for item in lanClients {
                    let Some(id) = item.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    if id == localDeviceId {
                        continue;
                    }
                    let channel = item.get("channel").and_then(Value::as_str).unwrap_or("relay");
                    clientMap.insert(
                        id.to_owned(),
                        json!({
                            "id": id,
                            "clientId": id,
                            "name": item.get("name").and_then(Value::as_str).unwrap_or(""),
                            "platform": item.get("platform").and_then(Value::as_str).unwrap_or(""),
                            "appVersion": item.get("appVersion").and_then(Value::as_str).unwrap_or(""),
                            "online": true,
                            "connectedDeviceId": localDeviceId,
                            "connectedDeviceName": deviceName,
                            "transport": if channel == "lan" { "lan" } else { "relay" },
                            "lastSeenAt": item.get("lastSeenAt").and_then(Value::as_u64).unwrap_or_else(nowMillis),
                        }),
                    );
                }
            }

            let now = nowMillis();
            let mut selfDevice = listed
                .as_ref()
                .and_then(|res| res.selfDevice.as_ref())
                .and_then(|d| serde_json::to_value(d).ok())
                .unwrap_or_else(|| {
                    json!({
                        "deviceId": localDeviceId,
                        "name": deviceName,
                        "platform": platform,
                        "appVersion": appVersion,
                        "online": relayConnected || !lanAddresses.is_empty(),
                        "enabled": relayEnabled || localPrimary,
                        "primary": localPrimary,
                        "primaryDirectory": localPrimaryDirectory,
                        "lanAddresses": lanAddresses,
                        "connectedAt": now,
                        "lastSeenAt": now,
                    })
                });
            if let Some(obj) = selfDevice.as_object_mut() {
                if !lanAddresses.is_empty() {
                    obj.insert("lanAddresses".into(), Value::Array(lanAddresses));
                }
                if localPrimary {
                    obj.insert("primary".into(), Value::Bool(true));
                }
                if !localPrimaryDirectory.is_empty() {
                    obj.insert("primaryDirectory".into(), json!(localPrimaryDirectory));
                }
                if relayConnected {
                    obj.insert("online".into(), Value::Bool(true));
                }
                if relayEnabled || localPrimary {
                    obj.insert("enabled".into(), Value::Bool(true));
                }
            }

            let mut clients: Vec<Value> = clientMap.into_values().collect();
            clients.sort_by(|a, b| {
                let oa = a.get("online").and_then(Value::as_bool).unwrap_or(false);
                let ob = b.get("online").and_then(Value::as_bool).unwrap_or(false);
                ob.cmp(&oa).then_with(|| {
                    let ta = a.get("lastSeenAt").and_then(Value::as_u64).unwrap_or(0);
                    let tb = b.get("lastSeenAt").and_then(Value::as_u64).unwrap_or(0);
                    tb.cmp(&ta)
                })
            });

            let signedIn = listed.as_ref().is_some_and(|r| r.signedIn);
            let tenant = listed
                .as_ref()
                .and_then(|r| r.tenant.map(|t| t.asStr().to_owned()));
            let user = listed
                .as_ref()
                .and_then(|r| r.user.as_ref())
                .and_then(|u| serde_json::to_value(u).ok());
            let devices = listed
                .as_ref()
                .and_then(|r| serde_json::to_value(&r.devices).ok())
                .unwrap_or_else(|| json!([]));

            let mut payload = json!({
                "signedIn": signedIn,
                "tenant": tenant,
                "selfDevice": selfDevice,
                "localDeviceId": localDeviceId,
                "localPrimary": localPrimary,
                "localPrimaryDirectory": localPrimaryDirectory,
                "pairedConnection": pairedConnection,
                "devices": devices,
                "clients": clients,
            });
            if let Some(u) = user {
                payload["user"] = u;
            }
            Ok(rawJson(StatusCode::OK, payload))
        }
        Op::SyncPrimary => {
            requireLocalConnectionAccess(caller, true)?;
            Ok(rawJson(StatusCode::OK, json!({ "synced": false })))
        }
        Op::Disconnect => {
            requireLocalConnectionAccess(caller, true)?;
            let bodyMap = input(parts, body).await?;
            let clearSavedDirect = bodyMap
                .get("clearSavedDirect")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let data = control.data.clone();
            tokio::task::spawn_blocking(move || -> Result<(), Fail> {
                let files = ScopedFiles::openUnleased(&data).map_err(|_| super::unavailable())?;
                let payload = serde_json::to_vec(&json!({
                    "mode": "local",
                    "manualDisconnect": true,
                }))
                .map_err(|_| super::unavailable())?;
                files
                    .write(connectionFile, &payload, WriteMode::Atomic, None)
                    .map_err(|_| super::unavailable())?;
                if clearSavedDirect {
                    let _ = files.remove(directConnectionFile, false);
                }
                Ok(())
            })
            .await
            .map_err(|_| super::unavailable())??;
            Ok(rawJson(
                StatusCode::OK,
                json!({
                    "mode": "local",
                    "restart": "reload",
                }),
            ))
        }
        Op::Connect => {
            requireLocalConnectionAccess(caller, true)?;
            // ACT: 单 Rust 宿主已完整保留作为主工作区被手机/网页连接的 Direct TLS / LAN TLS / 云端接力；
            // 桌面作为客户端反向代理连接另一台电脑的出站代理留待后续独立批次原生化。
            let mut resp: Response = (
                StatusCode::NOT_IMPLEMENTED,
                Json(json!({
                    "message": "当前桌面版本暂不支持作为客户端连接到其他电脑，请在本机开启设备互联或账号接力供手机与网页端连接",
                })),
            )
                .into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            Ok(Out::Raw(resp))
        }
    }
}
