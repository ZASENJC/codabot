//! 原生入站 `/a2a/:name` 服务端（A2A 1.0 Agent Card + JSON-RPC 2.0）。
//!
//! 取代旧 Bun `apps/desktop/server/src/agent/a2a/index.ts` 与 `packages/teamScaffold/src/a2a.ts` 服务端：
//! - `GET /a2a/:name/.well-known/agent-card.json`：校验 A2A 与团队启用状态，返回 A2A 1.0 ProtoJSON AgentCard；
//! - `POST /a2a/:name`：限制 2 MiB 请求体、经 OS 钥匙串 `verifyIncomingA2aBearer` 鉴权（明文凭据不出 Rust 内存），
//!   支持 JSON-RPC 2.0 `SendMessage`/`message/send`、`SendStreamingMessage`/`message/stream`、`GetTask`/`tasks/get`、`CancelTask`/`tasks/cancel`；
//! - 团队执行复用 `DesktopHost::openA2aTeam`（原生 `TeamRun`），配置保存时 `A2aServer::reload()` 立即中止在途任务并清空内存任务表。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    a2a::{a2aWorkspaceAndModel, verifyIncomingA2aBearer},
    a2aBaseUrl,
};
use crate::{
    delegation::team::TeamRun,
    registry::teams::{self, validTeamName},
    routes::{Caller, Control, Fail, Out},
};
use axum::{
    Json,
    body::{Body, Bytes, to_bytes},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use chrono::Utc;
use futures_util::stream;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    sync::Arc,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const maxA2aBodyBytes: usize = 2 * 1024 * 1024;
const maxTaskTextChars: usize = 24_000;

#[derive(Clone)]
struct StoredTask {
    id: String,
    contextId: String,
    team: String,
    userId: String,
    state: String,
    statusText: Option<String>,
    history: Vec<Value>,
    artifacts: Vec<Value>,
    runner: Option<Arc<TeamRun>>,
    activeCancel: Option<CancellationToken>,
}

impl StoredTask {
    fn toJson(&self) -> Value {
        let mut status = json!({
            "state": self.state,
            "timestamp": Utc::now().to_rfc3339(),
        });
        if let Some(ref text) = self.statusText {
            status["message"] = agentMessage(&self.id, &self.contextId, text);
        }
        let mut obj = json!({
            "id": self.id,
            "contextId": self.contextId,
            "status": status,
            "history": self.history,
        });
        if !self.artifacts.is_empty() {
            obj["artifacts"] = Value::Array(self.artifacts.clone());
        }
        obj
    }
}

struct A2aServerInner {
    generation: CancellationToken,
    tasks: HashMap<String, StoredTask>,
}

/// 进程内 A2A 入站任务注册表；配置修改或宿主停服时调用 `reload()` / `shutdown()` 取消所有在途任务。
pub struct A2aServer {
    inner: Mutex<A2aServerInner>,
}

impl Default for A2aServer {
    fn default() -> Self {
        Self {
            inner: Mutex::new(A2aServerInner {
                generation: CancellationToken::new(),
                tasks: HashMap::new(),
            }),
        }
    }
}

impl A2aServer {
    pub fn reload(&self) {
        let mut guard = self.inner.lock();
        guard.generation.cancel();
        for task in guard.tasks.values() {
            if let Some(ref cancel) = task.activeCancel {
                cancel.cancel();
            }
        }
        guard.tasks.clear();
        guard.generation = CancellationToken::new();
    }

    pub fn shutdown(&self) {
        self.reload();
    }

    fn currentGeneration(&self) -> CancellationToken {
        self.inner.lock().generation.clone()
    }
}

fn agentMessage(taskId: &str, contextId: &str, text: &str) -> Value {
    json!({
        "messageId": Uuid::new_v4().to_string(),
        "taskId": taskId,
        "contextId": contextId,
        "role": "ROLE_AGENT",
        "parts": [{ "text": text, "mediaType": "text/plain" }],
    })
}

fn jsonRpcOk(id: Value, result: Value) -> Response {
    (
        StatusCode::OK,
        Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        })),
    )
        .into_response()
}

fn jsonRpcErr(id: Value, code: i64, message: &str) -> Response {
    (
        StatusCode::OK,
        Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message },
        })),
    )
        .into_response()
}

fn unauthorizedResponse() -> Response {
    let mut resp = (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "unauthorized" })),
    )
        .into_response();
    resp.headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    resp
}

/// 识别 `/a2a/:name` 与 `/a2a/:name/.well-known/agent-card.json`。
pub(crate) fn matchesPath(method: &Method, lowerPath: &str) -> bool {
    let Some(rest) = lowerPath.strip_prefix("/a2a/") else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    if matches!(*method, Method::GET | Method::HEAD) {
        if let Some((name, tail)) = rest.split_once('/') {
            return !name.is_empty() && tail == ".well-known/agent-card.json";
        }
        return false;
    }
    *method == Method::POST && !rest.contains('/')
}

fn parseTarget(rawPath: &str) -> Option<(&str, bool)> {
    let trimmed = rawPath.strip_suffix('/').unwrap_or(rawPath);
    let prefixLen = "/a2a/".len();
    if trimmed.len() <= prefixLen || !trimmed[..prefixLen].eq_ignore_ascii_case("/a2a/") {
        return None;
    }
    let rest = &trimmed[prefixLen..];
    if let Some((name, tail)) = rest.split_once('/') {
        if tail.eq_ignore_ascii_case(".well-known/agent-card.json") {
            return Some((name, true));
        }
        return None;
    }
    Some((rest, false))
}

fn extractBearer(headers: &HeaderMap) -> Option<&str> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, token) = raw.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let trimmed = token.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn extractTextParts(message: &Value) -> Result<String, &'static str> {
    let parts = message
        .get("parts")
        .and_then(Value::as_array)
        .ok_or("缺少消息内容")?;
    let mut texts = Vec::with_capacity(parts.len());
    for part in parts {
        let Some(obj) = part.as_object() else {
            return Err("此团队入口只接受文本，不下载远端附件；请在文本中提供已授权工作区的相对路径");
        };
        if let Some(text) = obj.get("text").and_then(Value::as_str) {
            texts.push(text);
        } else {
            return Err("此团队入口只接受文本，不下载远端附件；请在文本中提供已授权工作区的相对路径");
        }
    }
    let joined = texts.join("\n").trim().to_owned();
    let charCount = joined.encode_utf16().count();
    if joined.is_empty() || charCount > maxTaskTextChars {
        return Err("团队任务文本应为 1 到 24000 字符");
    }
    Ok(joined)
}

fn buildAgentCard(manifest: &Value, endpointUrl: &str) -> Value {
    let name = manifest["name"].as_str().unwrap_or("");
    let displayName = manifest["displayName"].as_str().unwrap_or(name);
    let description = manifest["description"].as_str().unwrap_or("");
    let version = manifest["version"].as_str().unwrap_or("0.0.0");
    let mut card = json!({
        "name": displayName,
        "description": description,
        "version": version,
        "supportedInterfaces": [{
            "url": endpointUrl.trim_end_matches('/'),
            "protocolBinding": "JSONRPC",
            "protocolVersion": "1.0",
        }],
        "capabilities": {
            "streaming": true,
            "pushNotifications": false,
            "extendedAgentCard": false,
        },
        "securitySchemes": {
            "bearer": { "httpAuthSecurityScheme": { "scheme": "bearer" } },
        },
        "securityRequirements": [{ "schemes": { "bearer": [] } }],
        "defaultInputModes": ["text/plain"],
        "defaultOutputModes": ["text/plain", "application/json"],
        "skills": [{
            "id": name,
            "name": displayName,
            "description": description,
            "tags": ["coda", "team"],
        }],
    });
    if let Some(repo) = manifest["repository"].as_str().filter(|s| !s.is_empty()) {
        card["provider"] = json!({
            "organization": manifest["author"].as_str().unwrap_or(""),
            "url": repo,
        });
        card["documentationUrl"] = json!(repo);
    }
    card
}

pub(crate) async fn handle(
    control: &Control,
    parts: &Parts,
    body: Body,
    _caller: &Caller,
) -> Result<Out, Fail> {
    let Some((teamName, isCard)) = parseTarget(parts.uri.path()) else {
        return Ok(Out::Raw(StatusCode::NOT_FOUND.into_response()));
    };
    if !validTeamName(teamName) {
        return Ok(Out::Raw(StatusCode::NOT_FOUND.into_response()));
    }

    let settings = control.settings.clone();
    let enabled = tokio::task::spawn_blocking(move || {
        settings
            .read()
            .ok()
            .and_then(|m| m.get("a2a").and_then(Value::as_object).cloned())
            .and_then(|obj| obj.get("enabled").and_then(Value::as_bool))
            .unwrap_or(false)
    })
    .await
    .unwrap_or(false);
    if !enabled {
        return Ok(Out::Raw(StatusCode::NOT_FOUND.into_response()));
    }

    if isCard {
        let data = control.data.clone();
        let nameOwned = teamName.to_owned();
        let manifest = tokio::task::spawn_blocking(move || -> Option<Value> {
            teams::openLocalTeam(&data, &nameOwned).ok()??;
            let editable = teams::readEditableTeam(&data, &nameOwned).ok()?;
            Some(editable["manifest"].clone())
        })
        .await
        .map_err(|_| super::super::unavailable())?;
        let Some(manifest) = manifest else {
            return Ok(Out::Raw(StatusCode::NOT_FOUND.into_response()));
        };
        let endpointUrl = format!("{}/{}", a2aBaseUrl(&parts.headers), teamName);
        let card = buildAgentCard(&manifest, &endpointUrl);
        return Ok(Out::Raw((StatusCode::OK, Json(card)).into_response()));
    }

    // POST /a2a/:name — 必须通过 OS 钥匙串 Bearer 鉴权。
    let Some(bearer) = extractBearer(&parts.headers) else {
        return Ok(Out::Raw(unauthorizedResponse()));
    };
    let vaultProfile = control.vaultProfile().to_owned();
    let userId = match verifyIncomingA2aBearer(&control.settings, &vaultProfile, bearer).await {
        Ok(Some(uid)) => uid,
        Ok(None) => return Ok(Out::Raw(unauthorizedResponse())),
        Err(_) => {
            return Ok(Out::Raw(
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({ "error": "服务暂时不可用，请稍后再试" })),
                )
                    .into_response(),
            ));
        }
    };

    let bytes = match to_bytes(body, maxA2aBodyBytes).await {
        Ok(b) => b,
        Err(_) => {
            return Ok(Out::Raw(
                (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({ "error": "请求正文过大" })))
                    .into_response(),
            ));
        }
    };
    let rpc: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => return Ok(Out::Raw(jsonRpcErr(Value::Null, -32700, "JSON 解析失败"))),
    };
    let id = rpc.get("id").cloned().unwrap_or(Value::Null);
    let method = rpc.get("method").and_then(Value::as_str).unwrap_or("");
    let params = rpc
        .get("params")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_else(Map::new);

    match method {
        "GetTask" | "tasks/get" => {
            let Some(taskId) = params.get("id").and_then(Value::as_str) else {
                return Ok(Out::Raw(jsonRpcErr(id, -32602, "缺少任务 ID")));
            };
            let guard = control.a2aServer.inner.lock();
            let Some(task) = guard.tasks.get(taskId) else {
                return Ok(Out::Raw(jsonRpcErr(id, -32001, "任务不存在")));
            };
            if task.userId != userId || task.team != teamName {
                return Ok(Out::Raw(jsonRpcErr(id, -32001, "任务不存在")));
            }
            Ok(Out::Raw(jsonRpcOk(id, task.toJson())))
        }
        "CancelTask" | "tasks/cancel" => {
            let Some(taskId) = params.get("id").and_then(Value::as_str) else {
                return Ok(Out::Raw(jsonRpcErr(id, -32602, "缺少任务 ID")));
            };
            let mut guard = control.a2aServer.inner.lock();
            let Some(task) = guard.tasks.get_mut(taskId) else {
                return Ok(Out::Raw(jsonRpcErr(id, -32001, "任务不存在")));
            };
            if task.userId != userId || task.team != teamName {
                return Ok(Out::Raw(jsonRpcErr(id, -32001, "任务不存在")));
            }
            if let Some(cancel) = task.activeCancel.take() {
                cancel.cancel();
            } else if task.state != "TASK_STATE_INPUT_REQUIRED" {
                return Ok(Out::Raw(jsonRpcErr(id, -32002, "任务当前没有正在执行的工作")));
            }
            task.state = "TASK_STATE_CANCELED".into();
            task.statusText = Some("任务已取消".into());
            task.runner = None;
            Ok(Out::Raw(jsonRpcOk(id, task.toJson())))
        }
        "SendMessage" | "message/send" | "SendStreamingMessage" | "message/stream" => {
            let streaming = matches!(method, "SendStreamingMessage" | "message/stream");
            let Some(message) = params.get("message") else {
                return Ok(Out::Raw(jsonRpcErr(id, -32602, "缺少 message 字段")));
            };
            let taskText = match extractTextParts(message) {
                Ok(text) => text,
                Err(msg) => return Ok(Out::Raw(jsonRpcErr(id, -32602, msg))),
            };
            let requestedTaskId = message
                .get("taskId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let requestedContextId = message
                .get("contextId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());

            // 确认团队存在且启用。
            let data = control.data.clone();
            let nameOwned = teamName.to_owned();
            let teamEnabled = tokio::task::spawn_blocking(move || {
                teams::openLocalTeam(&data, &nameOwned)
                    .ok()
                    .flatten()
                    .is_some()
            })
            .await
            .unwrap_or(false);
            if !teamEnabled {
                return Ok(Out::Raw(jsonRpcErr(id, -32000, "团队已禁用，不能接收新消息")));
            }

            let configGen = control.a2aServer.currentGeneration();
            let cancel = configGen.child_token();

            // 查找已有任务（续跑 inputRequired）或新建任务。
            let (taskId, contextId, existingRunner) = {
                let mut guard = control.a2aServer.inner.lock();
                if let Some(tid) = requestedTaskId {
                    let Some(existing) = guard.tasks.get_mut(tid) else {
                        return Ok(Out::Raw(jsonRpcErr(id, -32001, "任务上下文已释放，请创建新任务")));
                    };
                    if existing.userId != userId || existing.team != teamName {
                        return Ok(Out::Raw(jsonRpcErr(id, -32001, "任务不属于当前调用方")));
                    }
                    if existing.activeCancel.is_some() {
                        return Ok(Out::Raw(jsonRpcErr(id, -32602, "同一任务正在执行，请等待当前执行结束")));
                    }
                    let Some(runner) = existing.runner.clone() else {
                        return Ok(Out::Raw(jsonRpcErr(id, -32001, "任务上下文已释放，请创建新任务")));
                    };
                    existing.activeCancel = Some(cancel.clone());
                    existing.state = "TASK_STATE_WORKING".into();
                    existing.history.push(message.clone());
                    (existing.id.clone(), existing.contextId.clone(), Some(runner))
                } else {
                    let tid = Uuid::new_v4().to_string();
                    let cid = requestedContextId
                        .map(str::to_owned)
                        .unwrap_or_else(|| Uuid::new_v4().to_string());
                    guard.tasks.insert(
                        tid.clone(),
                        StoredTask {
                            id: tid.clone(),
                            contextId: cid.clone(),
                            team: teamName.to_owned(),
                            userId: userId.clone(),
                            state: "TASK_STATE_WORKING".into(),
                            statusText: None,
                            history: vec![message.clone()],
                            artifacts: Vec::new(),
                            runner: None,
                            activeCancel: Some(cancel.clone()),
                        },
                    );
                    (tid, cid, None)
                }
            };

            let runner = match existingRunner {
                Some(r) => r,
                None => {
                    let (cwd, modelId, thinking) = match a2aWorkspaceAndModel(&control.settings).await {
                        Ok(tuple) => tuple,
                        Err(msg) => {
                            let mut guard = control.a2aServer.inner.lock();
                            if let Some(t) = guard.tasks.get_mut(&taskId) {
                                t.state = "TASK_STATE_FAILED".into();
                                t.statusText = Some(msg.clone());
                                t.activeCancel = None;
                            }
                            return Ok(Out::Raw(jsonRpcErr(id, -32000, &msg)));
                        }
                    };
                    match control
                        .desktopHost
                        .openA2aTeam(teamName, &cwd, &modelId, thinking.as_deref())
                        .await
                    {
                        Ok(r) => {
                            let runner = Arc::new(r);
                            let mut guard = control.a2aServer.inner.lock();
                            if let Some(t) = guard.tasks.get_mut(&taskId) {
                                t.runner = Some(runner.clone());
                            }
                            runner
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            let mut guard = control.a2aServer.inner.lock();
                            if let Some(t) = guard.tasks.get_mut(&taskId) {
                                t.state = "TASK_STATE_FAILED".into();
                                t.statusText = Some(msg.clone());
                                t.activeCancel = None;
                            }
                            return Ok(Out::Raw(jsonRpcErr(id, -32000, &msg)));
                        }
                    }
                }
            };

            if !streaming {
                let runOutcome = runner.run(&taskText, cancel.clone(), true).await;
                let taskJson = settleTask(&control.a2aServer, &taskId, &contextId, &cancel, runOutcome);
                return Ok(Out::Raw(jsonRpcOk(id, json!({ "task": taskJson }))));
            }

            // Streaming SSE: 先发 working 状态，再异步执行团队任务并输出最终状态与 artifact。
            let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(16);
            let server = control.a2aServer.clone();
            let tid = taskId.clone();
            let cid = contextId.clone();
            let rpcId = id.clone();
            let initialEvent = sseFrame(&rpcId, &json!({
                "statusUpdate": {
                    "taskId": tid,
                    "contextId": cid,
                    "status": {
                        "state": "TASK_STATE_WORKING",
                        "timestamp": Utc::now().to_rfc3339(),
                    },
                },
            }));
            let _ = tx.try_send(Ok(Bytes::from(initialEvent)));

            tokio::spawn(async move {
                let outcome = runner.run(&taskText, cancel.clone(), true).await;
                let finalTask = settleTask(&server, &tid, &cid, &cancel, outcome);
                if let Some(artifacts) = finalTask.get("artifacts").and_then(Value::as_array) {
                    for artifact in artifacts {
                        let frame = sseFrame(
                            &rpcId,
                            &json!({
                                "artifactUpdate": {
                                    "taskId": tid,
                                    "contextId": cid,
                                    "artifact": artifact,
                                    "append": false,
                                    "lastChunk": true,
                                },
                            }),
                        );
                        if tx.send(Ok(Bytes::from(frame))).await.is_err() {
                            return;
                        }
                    }
                }
                let finalFrame = sseFrame(
                    &rpcId,
                    &json!({
                        "statusUpdate": {
                            "taskId": tid,
                            "contextId": cid,
                            "status": finalTask["status"],
                        },
                    }),
                );
                let _ = tx.send(Ok(Bytes::from(finalFrame))).await;
            });

            let bodyStream = stream::unfold(rx, |mut rx| async move {
                rx.recv().await.map(|item| (item, rx))
            });
            let mut resp = Response::new(Body::from_stream(bodyStream));
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/event-stream; charset=utf-8"),
            );
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            Ok(Out::Raw(resp))
        }
        _ => Ok(Out::Raw(jsonRpcErr(id, -32601, "不支持的方法"))),
    }
}

fn sseFrame(id: &Value, result: &Value) -> String {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    });
    format!("data: {payload}\n\n")
}

fn settleTask(
    server: &A2aServer,
    taskId: &str,
    contextId: &str,
    cancel: &CancellationToken,
    outcome: anyhow::Result<Value>,
) -> Value {
    let mut guard = server.inner.lock();
    let Some(task) = guard.tasks.get_mut(taskId) else {
        return json!({
            "id": taskId,
            "contextId": contextId,
            "status": { "state": "TASK_STATE_CANCELED", "timestamp": Utc::now().to_rfc3339() },
        });
    };
    task.activeCancel = None;
    match outcome {
        Ok(value) => {
            let status = value["status"].as_str().unwrap_or("");
            let text = value["result"].as_str().unwrap_or("").to_owned();
            if status == "inputRequired" {
                task.state = "TASK_STATE_INPUT_REQUIRED".into();
                task.statusText = Some(text);
            } else if status == "completed" {
                task.state = "TASK_STATE_COMPLETED".into();
                task.statusText = Some(text.clone());
                task.artifacts.push(json!({
                    "artifactId": taskId,
                    "name": "团队结果",
                    "parts": [{ "text": text, "mediaType": "text/plain" }],
                }));
                task.runner = None;
            } else {
                task.state = "TASK_STATE_FAILED".into();
                task.statusText = Some(if text.is_empty() {
                    "团队未完成任务".into()
                } else {
                    text
                });
                task.runner = None;
            }
        }
        Err(err) => {
            task.state = if cancel.is_cancelled() {
                "TASK_STATE_CANCELED".into()
            } else {
                "TASK_STATE_FAILED".into()
            };
            task.statusText = Some(err.to_string());
            task.runner = None;
        }
    }
    task.toJson()
}
