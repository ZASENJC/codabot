//! N4-H2：MCP 外部服务管理 8 条路由，共用 N3-A `McpClients` 实例与解包原语，经 N4-D `SettingsStore` 写入。
use super::super::{
    Caller, Control, Fail, Reply, invalidField, settings::StoreError, text, unavailable,
};
use crate::{
    mcpClient::{McpClients, McpError, config, dxt, import},
    turn::TurnError,
};
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use uuid::Uuid;

const maxServers: usize = 128;
const maxImportSourceUnits: usize = 1024 * 1024;
const maxFileNameUnits: usize = 128;

fn mcpFail(error: McpError) -> Fail {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    TurnError {
        status,
        message: if status.is_server_error() {
            "服务暂时不可用，请稍后再试".into()
        } else {
            error.message
        },
        code: None,
    }
    .into()
}

fn storeFail(error: StoreError) -> Fail {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    TurnError {
        status,
        message: if status.is_server_error() {
            "服务暂时不可用，请稍后再试".into()
        } else {
            error.message
        },
        code: error.code.map(str::to_owned),
    }
    .into()
}

fn requireClients(control: &Control) -> Result<Arc<McpClients>, Fail> {
    control.mcpClients.clone().ok_or_else(unavailable)
}

/// 配置已写盘后尽最大努力立即关闭过期连接；失败时只记日志，不返回 5xx（避免用户重试产生重复服务），
/// 连接池仍会定期对照并在调用前重核配置。
async fn reconcileBestEffort(clients: &McpClients) {
    if let Err(error) = clients.reconcile().await {
        tracing::warn!("MCP 连接对照失败：{}", error.message);
    }
}

fn requireLocalOwner(caller: &Caller, message: &str) -> Result<(), Fail> {
    if !caller.localOwner {
        return Err(TurnError::forbidden(message).into());
    }
    Ok(())
}

fn parseUuidField(input: &Map<String, Value>, key: &str) -> Result<String, Fail> {
    match input.get(key).and_then(Value::as_str) {
        Some(raw) if raw.len() == 36 && Uuid::parse_str(raw).is_ok() => Ok(raw.to_owned()),
        _ => Err(invalidField(key)),
    }
}

fn parseServerConfig(raw: &Value) -> Result<config::Server, Fail> {
    let server = config::parse(raw).map_err(|field| {
        TurnError::new(
            StatusCode::BAD_REQUEST,
            format!("MCP 配置的 {field} 格式无效"),
        )
    })?;
    server.checkPlatform().map_err(mcpFail)?;
    Ok(server)
}

fn parseDxtContent(input: &Map<String, Value>) -> Result<String, Fail> {
    let Some(Value::String(content)) = input.get("content") else {
        return Err(invalidField("content"));
    };
    if content.is_empty() {
        return Err(invalidField("content"));
    }
    if content.len() > dxt::packageLimit.div_ceil(3) * 4 {
        return Err(TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "DXT 压缩包不能超过 50 MB").into());
    }
    Ok(content.clone())
}

fn readServersList(root: &Map<String, Value>) -> Vec<Value> {
    root.get("mcpServers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub(super) async fn list(control: &Control, caller: &Caller) -> Reply {
    let clients = requireClients(control)?;
    let canManage = caller.localOwner;
    let store = control.settings.clone();
    let stored = tokio::task::spawn_blocking(move || store.read())
        .await
        .map_err(|_| unavailable())?
        .map_err(storeFail)?;
    let states = clients.status();
    let statesMap = states.as_object();
    let servers: Vec<Value> = readServersList(&stored)
        .into_iter()
        .filter_map(|item| {
            let mut obj = item.as_object()?.clone();
            let id = obj.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
            let enabled = obj.get("enabled") == Some(&Value::Bool(true));
            let codaEnabled = obj.get("codaEnabled") != Some(&Value::Bool(false));
            obj.insert("codaEnabled".into(), Value::Bool(codaEnabled));
            obj.insert(
                "status".into(),
                Value::String(if enabled { "idle" } else { "disabled" }.into()),
            );
            if enabled
                && let Some(state) = statesMap
                    .and_then(|map| map.get(&id))
                    .and_then(Value::as_object)
            {
                for (key, value) in state {
                    obj.insert(key.clone(), value.clone());
                }
            }
            if canManage {
                Some(Value::Object(obj))
            } else {
                let mut slim = Map::new();
                for key in ["id", "name", "transport", "enabled", "codaEnabled", "status"] {
                    if let Some(value) = obj.get(key) {
                        slim.insert(key.into(), value.clone());
                    }
                }
                if let Some(count) = obj.get("toolCount").filter(|v| !v.is_null()) {
                    slim.insert("toolCount".into(), count.clone());
                }
                Some(Value::Object(slim))
            }
        })
        .collect();
    Ok((
        json!({
            "servers": servers,
            "canManage": canManage,
            "localSupported": cfg!(any(target_os = "linux", target_os = "macos", windows)),
        }),
        "成功",
    ))
}

pub(super) async fn save(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    requireLocalOwner(caller, "请在桌面端或服务器本机管理 MCP")?;
    let clients = requireClients(control)?;
    let Some(raw) = input.get("server") else {
        return Err(invalidField("server"));
    };
    let mut parsed = parseServerConfig(raw)?;
    let store = control.settings.clone();
    let saved = tokio::task::spawn_blocking(move || {
        store.update(|map| {
            let mut servers = readServersList(map);
            let index = parsed.id.as_deref().and_then(|targetId| {
                servers
                    .iter()
                    .position(|item| item.get("id").and_then(Value::as_str) == Some(targetId))
            });
            if parsed.id.is_some() && index.is_none() {
                return Err(StoreError {
                    status: 404,
                    code: None,
                    message: "MCP 配置不存在，请刷新后重试".into(),
                });
            }
            if index.is_none() && servers.len() >= maxServers {
                return Err(StoreError::bad("最多添加 128 个 MCP 服务"));
            }
            if parsed.id.is_none() {
                parsed.id = Some(Uuid::new_v4().to_string());
            }
            let value = parsed.toValue();
            match index {
                Some(idx) => servers[idx] = value.clone(),
                None => servers.push(value.clone()),
            }
            map.insert("mcpServers".into(), Value::Array(servers));
            Ok(value)
        })
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(storeFail)?;

    reconcileBestEffort(&clients).await;
    Ok((saved, "MCP 配置已保存"))
}

pub(super) async fn remove(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    requireLocalOwner(caller, "请在桌面端或服务器本机管理 MCP")?;
    let clients = requireClients(control)?;
    let id = parseUuidField(input, "id")?;

    // 第一阶段：先停用并落盘；若后续包目录删除失败，保留已停用的配置便于重试，Agent 不会重启该服务。
    let store = control.settings.clone();
    let targetId = id.clone();
    let bundleId = tokio::task::spawn_blocking(move || {
        store.update(|map| {
            let mut servers = readServersList(map);
            let Some(pos) = servers
                .iter()
                .position(|item| item.get("id").and_then(Value::as_str) == Some(targetId.as_str()))
            else {
                return Err(StoreError {
                    status: 404,
                    code: None,
                    message: "MCP 配置不存在，请刷新后重试".into(),
                });
            };
            if let Some(obj) = servers[pos].as_object_mut() {
                obj.insert("enabled".into(), Value::Bool(false));
            }
            map.insert("mcpServers".into(), Value::Array(servers));
            let bundleId = map
                .get("mcpBundles")
                .and_then(Value::as_object)
                .and_then(|bundles| bundles.get(&targetId))
                .and_then(Value::as_str)
                .map(str::to_owned);
            Ok(bundleId)
        })
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(storeFail)?;

    // 第二阶段：先停掉运行中的子进程与连接，再删 DXT 解包目录（Windows 上否则删不掉）。
    clients.reconcile().await.map_err(mcpFail)?;
    if let Some(ref bid) = bundleId {
        let data = clients.data.clone();
        let bidClone = bid.clone();
        tokio::task::spawn_blocking(move || dxt::remove(&data, &bidClone))
            .await
            .map_err(|_| unavailable())?
            .map_err(mcpFail)?;
    }

    // 第三阶段：原子移除服务配置与对应的包索引记录。
    let store = control.settings.clone();
    tokio::task::spawn_blocking(move || {
        store.update(|map| {
            let servers: Vec<Value> = readServersList(map)
                .into_iter()
                .filter(|item| item.get("id").and_then(Value::as_str) != Some(id.as_str()))
                .collect();
            map.insert("mcpServers".into(), Value::Array(servers));
            if let Some(expectedBundle) = bundleId.as_deref()
                && let Some(bundles) = map.get_mut("mcpBundles").and_then(Value::as_object_mut)
                && bundles.get(&id).and_then(Value::as_str) == Some(expectedBundle)
            {
                bundles.remove(&id);
            }
            Ok(())
        })
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(storeFail)?;

    Ok((Value::Null, "MCP 已移除"))
}

pub(super) async fn setEnabled(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    requireLocalOwner(caller, "请在桌面端或服务器本机管理 MCP")?;
    let clients = requireClients(control)?;
    let id = parseUuidField(input, "id")?;
    let enabled = match input.get("enabled") {
        None => None,
        Some(Value::Bool(flag)) => Some(*flag),
        Some(_) => return Err(invalidField("enabled")),
    };
    let codaEnabled = match input.get("codaEnabled") {
        None => None,
        Some(Value::Bool(flag)) => Some(*flag),
        Some(_) => return Err(invalidField("codaEnabled")),
    };
    if enabled.is_none() && codaEnabled.is_none() {
        return Err(TurnError::bad("请提供要修改的启用状态").into());
    }

    let store = control.settings.clone();
    let updated = tokio::task::spawn_blocking(move || {
        store.update(|map| {
            let mut servers = readServersList(map);
            let Some(index) = servers
                .iter()
                .position(|item| item.get("id").and_then(Value::as_str) == Some(id.as_str()))
            else {
                return Err(StoreError {
                    status: 404,
                    code: None,
                    message: "MCP 配置不存在，请刷新后重试".into(),
                });
            };
            let mut next = servers[index].clone();
            let Some(obj) = next.as_object_mut() else {
                return Err(StoreError::bad("MCP 配置格式无效"));
            };
            if let Some(flag) = enabled {
                obj.insert("enabled".into(), Value::Bool(flag));
            }
            let nextCoda = codaEnabled
                .unwrap_or_else(|| obj.get("codaEnabled") != Some(&Value::Bool(false)));
            obj.insert("codaEnabled".into(), Value::Bool(nextCoda));

            let parsed = config::parse(&next)
                .map_err(|field| StoreError::bad(format!("MCP 配置的 {field} 格式无效")))?;
            parsed.checkPlatform().map_err(|err| StoreError {
                status: err.status,
                code: None,
                message: err.message,
            })?;
            let value = parsed.toValue();
            servers[index] = value.clone();
            map.insert("mcpServers".into(), Value::Array(servers));
            Ok(value)
        })
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(storeFail)?;

    reconcileBestEffort(&clients).await;
    Ok((updated, "成功"))
}

pub(super) async fn test(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    requireLocalOwner(caller, "请在桌面端或服务器本机测试 MCP")?;
    let clients = requireClients(control)?;
    let Some(raw) = input.get("server") else {
        return Err(invalidField("server"));
    };
    let result = clients.test(raw).await.map_err(mcpFail)?;
    Ok((result, "MCP 连接成功"))
}

fn prepareImported(items: Vec<Value>) -> Result<Vec<Value>, Fail> {
    let mut prepared = Vec::with_capacity(items.len());
    for item in items {
        let mut parsed = parseServerConfig(&item)?;
        parsed.id = Some(Uuid::new_v4().to_string());
        prepared.push(parsed.toValue());
    }
    Ok(prepared)
}

pub(super) async fn importJson(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    requireLocalOwner(caller, "请在桌面端或服务器本机管理 MCP")?;
    let clients = requireClients(control)?;
    let source = text(input, "source", 1, maxImportSourceUnits)?;
    let parsed = import::parse(source).map_err(mcpFail)?;
    let imported = prepareImported(parsed)?;
    let store = control.settings.clone();
    let saved = tokio::task::spawn_blocking(move || {
        store.update(|map| {
            let mut servers = readServersList(map);
            if imported.is_empty() || servers.len() + imported.len() > maxServers {
                return Err(StoreError::bad(
                    "请导入至少一个 MCP 服务，服务总数不能超过 128 个",
                ));
            }
            // ACT: 整批校验后一次存盘，任一配置无效时不留下部分导入结果。
            servers.extend(imported.iter().cloned());
            map.insert("mcpServers".into(), Value::Array(servers));
            Ok(imported)
        })
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(storeFail)?;

    reconcileBestEffort(&clients).await;
    Ok((json!({ "servers": saved }), "MCP 配置已导入"))
}

pub(super) async fn inspectDxt(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    requireLocalOwner(caller, "请在桌面端或服务器本机导入 MCP")?;
    let clients = requireClients(control)?;
    let fileName = text(input, "fileName", 1, maxFileNameUnits)?.to_owned();
    let content = parseDxtContent(input)?;
    let home = clients.home.clone();
    let preview = tokio::task::spawn_blocking(move || dxt::inspect(&home, &fileName, &content))
        .await
        .map_err(|_| unavailable())?
        .map_err(mcpFail)?;
    Ok((preview, "成功"))
}

pub(super) async fn importDxt(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    requireLocalOwner(caller, "请在桌面端或服务器本机导入 MCP")?;
    let clients = requireClients(control)?;
    let fileName = text(input, "fileName", 1, maxFileNameUnits)?.to_owned();
    let content = parseDxtContent(input)?;
    let Some(userConfig) = input.get("userConfig").filter(|v| v.is_object()).cloned() else {
        return Err(invalidField("userConfig"));
    };

    let data = clients.data.clone();
    let home = clients.home.clone();
    let unpacked =
        tokio::task::spawn_blocking(move || dxt::import(&data, &home, &fileName, &content, &userConfig))
            .await
            .map_err(|_| unavailable())?
            .map_err(mcpFail)?;
    let bundleId = unpacked
        .get("bundleId")
        .and_then(Value::as_str)
        .ok_or_else(unavailable)?
        .to_owned();
    let serverValue = unpacked.get("server").cloned().ok_or_else(unavailable)?;

    let prepared = match prepareImported(vec![serverValue]) {
        Ok(mut items) => items.pop().ok_or_else(unavailable)?,
        Err(err) => {
            let data = clients.data.clone();
            let bid = bundleId.clone();
            let _ = tokio::task::spawn_blocking(move || dxt::remove(&data, &bid)).await;
            return Err(err);
        }
    };
    let serverId = prepared
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(unavailable)?
        .to_owned();

    let store = control.settings.clone();
    let saveResult = tokio::task::spawn_blocking(move || {
        store.update(|map| {
            let mut servers = readServersList(map);
            if servers.len() + 1 > maxServers {
                return Err(StoreError::bad(
                    "请导入至少一个 MCP 服务，服务总数不能超过 128 个",
                ));
            }
            servers.push(prepared.clone());
            map.insert("mcpServers".into(), Value::Array(servers));
            let mut bundles = map
                .get("mcpBundles")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            bundles.insert(serverId, Value::String(bundleId));
            map.insert("mcpBundles".into(), Value::Object(bundles));
            Ok(prepared)
        })
    })
    .await;

    let saved = match saveResult {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => {
            let data = clients.data.clone();
            let bid = unpacked["bundleId"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let _ = tokio::task::spawn_blocking(move || dxt::remove(&data, &bid)).await;
            return Err(storeFail(error));
        }
        Err(_) => {
            let data = clients.data.clone();
            let bid = unpacked["bundleId"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let _ = tokio::task::spawn_blocking(move || dxt::remove(&data, &bid)).await;
            return Err(unavailable());
        }
    };

    reconcileBestEffort(&clients).await;
    Ok((json!({ "server": saved }), "DXT 已导入"))
}
