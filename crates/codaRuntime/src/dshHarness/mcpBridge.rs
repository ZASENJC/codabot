//! DSH 专属回环 MCP 服务（`http://127.0.0.1:<port>/mcp`）。
//!
//! 仅接受本机回环、精确 Host、无 Origin 且持有当次随机 256-bit Bearer 令牌的请求；
//! 复用宿主 `ToolSource`，并将 17 项媒体生成工具重定向至按租户与用户隔离的
//! `<data>/deepseekHarness/media/<siteId>/<userId>/.coda.json` 素材工作区。
#![allow(non_snake_case, non_upper_case_globals)]

use super::env::{createDir0700, writeFileAtomic0600};
use crate::mcpServer::{CallContext, ToolSource};
use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::Response,
    routing::any,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, DesktopAccountSnapshot, sameAccountSnapshot},
    oidc::Tenant,
};
use futures_util::stream;
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use parking_lot::Mutex;
use ring::rand::{SecureRandom, SystemRandom};
use rmcp::model::{CallToolResult, ContentBlock, JsonObject};
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    convert::Infallible,
    fs,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::oneshot, task::JoinSet};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

const maxMcpBodyBytes: usize = 32 * 1024 * 1024;
const mcpSessionHeader: HeaderName = HeaderName::from_static("mcp-session-id");
const instructionsText: &str = "先调用 getAppState 获取连接和工作区；从 tools/list 读取当前工具参数。业务工具使用 {target: {connectionId, directory}, args: {...}}。工作台与节点必须使用实时工具，禁止直接修改工作台 JSON。通过 resources/list 发现全局技能和附属资料，再以返回的 URI 调用 resources/read 读取最新内容。";

const mediaToolNames: &[&str] = &[
    "listMediaModels",
    "generateImage",
    "generateVideo",
    "generateAudio",
    "getMediaStatus",
    "generateMusic",
    "getMusicStatus",
    "recoverMusic",
    "stopMusic",
    "getMusicConnection",
    "listMusicWorks",
    "createMusicUpload",
    "sendMusicUpload",
    "getMusicUpload",
    "removeMusicUpload",
    "resolveMusicBilibili",
    "extractMusicBilibili",
];

const mediaToolExtraDesc: &str = " 使用 Coda Bot 账号的独立素材工作区，结果不会修改开发目录。引用素材路径相对该素材工作区。图片、视频、音频生成必须由调用方提供唯一 requestId；结果未知时保留同一标识查询，不要重新提交。";

fn isMediaTool(name: &str) -> bool {
    mediaToolNames.contains(&name)
}

pub fn randomToken() -> Result<Zeroizing<String>, String> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "无法生成随机令牌".to_owned())?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes)))
}

pub fn bearerMatches(headers: &HeaderMap, expected: &str) -> bool {
    let Some(actual) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let expectedFull = format!("Bearer {expected}");
    let a = actual.as_bytes();
    let b = expectedFull.as_bytes();
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

#[derive(Clone, Copy)]
struct PeerAddr(SocketAddr);

#[derive(Clone)]
struct McpBridgeState {
    port: u16,
    token: Arc<Zeroizing<String>>,
    source: Arc<dyn ToolSource>,
    account: Option<Arc<DesktopAccountAuthority>>,
    root: PathBuf,
    siteId: Tenant,
    boundSnapshot: Option<DesktopAccountSnapshot>,
    cancel: CancellationToken,
    sessions: Arc<Mutex<HashSet<String>>>,
}

pub struct DshMcpServer {
    port: u16,
    token: Arc<Zeroizing<String>>,
    cancel: CancellationToken,
    shutdownTx: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl DshMcpServer {
    pub async fn start(
        source: Arc<dyn ToolSource>,
        account: Option<Arc<DesktopAccountAuthority>>,
        root: PathBuf,
        siteId: Tenant,
        boundSnapshot: Option<DesktopAccountSnapshot>,
        cancel: CancellationToken,
    ) -> Result<Self, String> {
        let token = Arc::new(randomToken()?);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|e| format!("无法绑定 DSH MCP 回环端口：{e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("无法读取 DSH MCP 端口：{e}"))?
            .port();
        let state = McpBridgeState {
            port,
            token: token.clone(),
            source,
            account,
            root,
            siteId,
            boundSnapshot,
            cancel: cancel.clone(),
            sessions: Arc::new(Mutex::new(HashSet::new())),
        };
        let app = Router::new()
            .route("/mcp", any(handleMcp))
            .with_state(state);
        let (shutdownTx, mut shutdownRx) = oneshot::channel();
        let loopCancel = cancel.clone();
        let task = tokio::spawn(async move {
            let mut conns = JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    _ = &mut shutdownRx => break,
                    _ = loopCancel.cancelled() => break,
                    Some(_) = conns.join_next(), if !conns.is_empty() => {}
                    next = listener.accept() => {
                        let Ok((stream, peer)) = next else { break; };
                        if !peer.ip().is_loopback() {
                            continue;
                        }
                        let mut app = app.clone();
                        app = app.layer(axum::Extension(PeerAddr(peer)));
                        let service = TowerToHyperService::new(app);
                        conns.spawn(async move {
                            let _ = http1::Builder::new()
                                .timer(TokioTimer::new())
                                .serve_connection(TokioIo::new(stream), service)
                                .await;
                        });
                    }
                }
            }
            drop(listener);
            conns.shutdown().await;
        });
        Ok(Self {
            port,
            token,
            cancel,
            shutdownTx: Some(shutdownTx),
            task: Some(task),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn token(&self) -> &str {
        self.token.as_str()
    }

    pub async fn shutdown(mut self) {
        self.cancel.cancel();
        if let Some(tx) = self.shutdownTx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for DshMcpServer {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(tx) = self.shutdownTx.take() {
            let _ = tx.send(());
        }
    }
}

fn jsonResp(status: StatusCode, value: Value, sessionId: Option<&str>) -> Response {
    let mut resp = Response::new(Body::from(value.to_string()));
    *resp.status_mut() = status;
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(sid) = sessionId
        && let Ok(val) = HeaderValue::from_str(sid)
    {
        headers.insert(mcpSessionHeader, val);
    }
    resp
}

fn rpcOk(id: Value, result: Value, sessionId: Option<&str>) -> Response {
    jsonResp(
        StatusCode::OK,
        json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        sessionId,
    )
}

fn rpcErr(
    status: StatusCode,
    id: Value,
    code: i32,
    message: &str,
    sessionId: Option<&str>,
) -> Response {
    jsonResp(
        status,
        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        sessionId,
    )
}

async fn handleMcp(State(state): State<McpBridgeState>, req: Request) -> Response {
    let peerOk = req
        .extensions()
        .get::<PeerAddr>()
        .is_some_and(|c| c.0.ip().is_loopback());
    let hostOk = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|h| h == format!("127.0.0.1:{}", state.port));
    if state.cancel.is_cancelled()
        || !peerOk
        || !hostOk
        || req.headers().contains_key(header::ORIGIN)
        || !bearerMatches(req.headers(), state.token.as_str())
    {
        return Response::builder()
            .status(StatusCode::FORBIDDEN)
            .body(Body::empty())
            .expect("static response");
    }

    let method = req.method().clone();
    let sessionHeaderVal = req
        .headers()
        .get(&mcpSessionHeader)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    match method {
        Method::DELETE => {
            if let Some(ref sid) = sessionHeaderVal {
                state.sessions.lock().remove(sid);
            }
            return Response::builder()
                .status(StatusCode::NO_CONTENT)
                .body(Body::empty())
                .expect("static response");
        }
        Method::GET => {
            let Some(ref sid) = sessionHeaderVal else {
                return rpcErr(StatusCode::BAD_REQUEST, Value::Null, -32000, "缺少会话标识", None);
            };
            if !state.sessions.lock().contains(sid) {
                return rpcErr(StatusCode::NOT_FOUND, Value::Null, -32000, "会话不存在", None);
            }
            let cancel = state.cancel.clone();
            let sse = stream::unfold(cancel, |c| async move {
                tokio::select! {
                    biased;
                    _ = c.cancelled() => None,
                    _ = tokio::time::sleep(Duration::from_secs(15)) => {
                        Some((Ok::<Bytes, Infallible>(Bytes::from_static(b": keepalive\n\n")), c))
                    }
                }
            });
            return Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/event-stream")
                .header(header::CACHE_CONTROL, "no-store")
                .body(Body::from_stream(sse))
                .expect("static response");
        }
        Method::POST => {}
        _ => {
            return Response::builder()
                .status(StatusCode::METHOD_NOT_ALLOWED)
                .body(Body::empty())
                .expect("static response");
        }
    }

    let Ok(bytes) = to_bytes(req.into_body(), maxMcpBodyBytes).await else {
        return rpcErr(StatusCode::PAYLOAD_TOO_LARGE, Value::Null, -32000, "请求体过大", None);
    };
    let Ok(msg) = serde_json::from_slice::<Value>(&bytes) else {
        return rpcErr(StatusCode::BAD_REQUEST, Value::Null, -32700, "JSON 无效", None);
    };
    let Some(rpcMethod) = msg.get("method").and_then(Value::as_str) else {
        return Response::builder()
            .status(StatusCode::ACCEPTED)
            .body(Body::empty())
            .expect("static response");
    };
    let id = msg.get("id").cloned();
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

    if rpcMethod == "initialize" {
        let sid = Uuid::new_v4().to_string();
        state.sessions.lock().insert(sid.clone());
        let proto = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or("2025-03-26");
        return rpcOk(
            id.unwrap_or(Value::Null),
            json!({
                "protocolVersion": proto,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false }
                },
                "serverInfo": { "name": "coda", "version": "0.0.0" },
                "instructions": instructionsText,
            }),
            Some(&sid),
        );
    }

    // 通知（无 id）直接返回 202
    let Some(reqId) = id else {
        return Response::builder()
            .status(StatusCode::ACCEPTED)
            .body(Body::empty())
            .expect("static response");
    };

    let sid = sessionHeaderVal.unwrap_or_else(|| "dsh".to_owned());
    let ctx = CallContext {
        locale: "zh-CN".to_owned(),
        sessionId: sid.clone(),
    };

    match rpcMethod {
        "ping" => rpcOk(reqId, json!({}), Some(&sid)),
        "tools/list" => {
            let fut = state.source.listTools(ctx);
            let res = tokio::select! {
                biased;
                _ = state.cancel.cancelled() => Err("操作已取消".to_owned()),
                r = fut => r.map_err(|e| e.message.into_owned()),
            };
            match res {
                Ok(mut list) => {
                    for tool in &mut list.tools {
                        if isMediaTool(tool.name.as_ref()) {
                            let base = tool.description.as_deref().unwrap_or("");
                            tool.description = Some(format!("{base}{mediaToolExtraDesc}").into());
                        }
                    }
                    let val = serde_json::to_value(list).unwrap_or_else(|_| json!({ "tools": [] }));
                    rpcOk(reqId, val, Some(&sid))
                }
                Err(msg) => rpcErr(StatusCode::OK, reqId, -32603, &msg, Some(&sid)),
            }
        }
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return rpcErr(StatusCode::OK, reqId, -32602, "缺少工具名称", Some(&sid));
            };
            let args: JsonObject = params
                .get("arguments")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let result = executeDshTool(&state, name, args, ctx).await;
            let val = serde_json::to_value(result).unwrap_or_else(|_| json!({ "content": [], "isError": true }));
            rpcOk(reqId, val, Some(&sid))
        }
        "resources/list" => {
            let fut = state.source.listResources(ctx);
            let res = tokio::select! {
                biased;
                _ = state.cancel.cancelled() => Err("操作已取消".to_owned()),
                r = fut => r.map_err(|e| e.message.into_owned()),
            };
            match res {
                Ok(list) => {
                    let val = serde_json::to_value(list).unwrap_or_else(|_| json!({ "resources": [] }));
                    rpcOk(reqId, val, Some(&sid))
                }
                Err(msg) => rpcErr(StatusCode::OK, reqId, -32603, &msg, Some(&sid)),
            }
        }
        "resources/read" => {
            let Some(uri) = params.get("uri").and_then(Value::as_str) else {
                return rpcErr(StatusCode::OK, reqId, -32602, "缺少资源 URI", Some(&sid));
            };
            let fut = state.source.readResource(uri.to_owned(), ctx);
            let res = tokio::select! {
                biased;
                _ = state.cancel.cancelled() => Err("操作已取消".to_owned()),
                r = fut => r.map_err(|e| e.message.into_owned()),
            };
            match res {
                Ok(read) => {
                    let val = serde_json::to_value(read).unwrap_or_else(|_| json!({ "contents": [] }));
                    rpcOk(reqId, val, Some(&sid))
                }
                Err(msg) => rpcErr(StatusCode::OK, reqId, -32602, &msg, Some(&sid)),
            }
        }
        _ => rpcErr(StatusCode::OK, reqId, -32601, "Method not found", Some(&sid)),
    }
}

async fn executeDshTool(
    state: &McpBridgeState,
    name: &str,
    mut args: JsonObject,
    ctx: CallContext,
) -> CallToolResult {
    if !isMediaTool(name) {
        let fut = state.source.callTool(name.to_owned(), args, ctx);
        return tokio::select! {
            biased;
            _ = state.cancel.cancelled() => CallToolResult::error(vec![ContentBlock::text("操作已取消")]),
            r = fut => match r {
                Ok(v) => v,
                Err(e) => CallToolResult::error(vec![ContentBlock::text(e.message.into_owned())]),
            },
        };
    }

    if matches!(name, "generateImage" | "generateVideo" | "generateAudio") {
        let reqId = args
            .get("args")
            .and_then(Value::as_object)
            .and_then(|o| o.get("requestId"))
            .and_then(Value::as_str);
        if reqId.is_none_or(|s| Uuid::parse_str(s).is_err()) {
            return CallToolResult::error(vec![ContentBlock::text(
                "生成媒体必须提供唯一的 UUID requestId",
            )]);
        }
    }

    let Some(bound) = state.boundSnapshot.as_ref() else {
        return CallToolResult::error(vec![ContentBlock::text("请先登录 Coda Bot 账号并刷新模型")]);
    };
    if Uuid::parse_str(&bound.userId).is_err() {
        return CallToolResult::error(vec![ContentBlock::text("当前账号标识无效")]);
    }
    let Some(account) = state.account.as_ref() else {
        return CallToolResult::error(vec![ContentBlock::text("请先登录 Coda Bot 账号并刷新模型")]);
    };
    let Ok(current) = account.currentAccount().await else {
        return CallToolResult::error(vec![ContentBlock::text("账号已切换，请刷新模型")]);
    };
    if !current
        .snapshot
        .as_ref()
        .is_some_and(|s| sameAccountSnapshot(s, bound) && s.tenant == state.siteId)
    {
        return CallToolResult::error(vec![ContentBlock::text("账号已切换，请刷新模型")]);
    }

    let workspace = state
        .root
        .join("media")
        .join(state.siteId.asStr())
        .join(&bound.userId);
    if let Err(err) = ensureMediaWorkspaceManifest(&workspace, state.siteId, &bound.userId) {
        return CallToolResult::error(vec![ContentBlock::text(err)]);
    }
    if state.cancel.is_cancelled() {
        return CallToolResult::error(vec![ContentBlock::text("账号或模块状态已变更")]);
    }

    let workspaceStr = workspace.to_string_lossy().into_owned();
    args.insert("target".into(), json!({ "directory": workspaceStr }));
    let fut = state.source.callTool(name.to_owned(), args, ctx);
    let inner = tokio::select! {
        biased;
        _ = state.cancel.cancelled() => return CallToolResult::error(vec![ContentBlock::text("操作已取消")]),
        r = fut => match r {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(vec![ContentBlock::text(e.message.into_owned())]),
        },
    };
    if inner.is_error == Some(true) {
        return inner;
    }
    let resultVal = serde_json::to_value(&inner).unwrap_or(Value::Null);
    let wrapped = json!({ "workspace": workspaceStr, "result": resultVal });
    CallToolResult::success(vec![ContentBlock::text(wrapped.to_string())])
}

fn ensureMediaWorkspaceManifest(
    workspace: &Path,
    siteId: Tenant,
    userId: &str,
) -> Result<(), String> {
    createDir0700(workspace).map_err(|e| e.message)?;
    let manifestPath = workspace.join(".coda.json");
    if fs::symlink_metadata(&manifestPath).is_err() {
        let mut manifest = Map::new();
        manifest.insert("formatVersion".into(), json!(1));
        manifest.insert("projectId".into(), json!(Uuid::new_v4().to_string()));
        manifest.insert("origin".into(), json!("desktop"));
        manifest.insert("siteId".into(), json!(siteId.asStr()));
        manifest.insert("userId".into(), json!(userId));
        manifest.insert("canvas".into(), json!("canvas.json"));
        manifest.insert("assets".into(), json!([]));
        let text = format!("{}\n", Value::Object(manifest));
        writeFileAtomic0600(&manifestPath, text.as_bytes()).map_err(|e| e.message)?;
    }
    let meta = fs::symlink_metadata(&manifestPath)
        .map_err(|_| "素材工作区清单无法读取".to_owned())?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("素材工作区清单必须是普通文件".to_owned());
    }
    let raw = fs::read_to_string(&manifestPath)
        .map_err(|_| "素材工作区清单无法读取".to_owned())?;
    let parsed: Value =
        serde_json::from_str(&raw).map_err(|_| "素材工作区清单格式无效".to_owned())?;
    if parsed.get("siteId").and_then(Value::as_str) != Some(siteId.asStr())
        || parsed.get("userId").and_then(Value::as_str) != Some(userId)
    {
        return Err("素材工作区账号或站点不匹配".to_owned());
    }
    Ok(())
}
