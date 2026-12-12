//! 桌面回环网关的单一 WebSocket 常驻流多路复用通道（`GET /_coda/streamMux`）。
//!
//! 桌面 WebView（macOS WKWebView / Windows WebView2 / Linux WebKitGTK）对明文 `http://127.0.0.1:<port>`
//! 仅使用 HTTP/1.1 且受同源 6 并发连接上限约束；当 `/harness`、`/news`、`/coda` 等后台保活页面同时维持多条
//! SSE / NDJSON 常驻流时，普通接口请求会被连接池饿死。
//! 本模块在同一条回环 WebSocket 上多路复用全部只读 `GET` 常驻事件流，每条虚拟流仍按网关原有守卫清洗请求头、
//! 核验来源并经 `NativeRoutes` 原样分派（`Local` / `Remote` / `Switching`），保持原有权限边界与断连清理语义不变。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    GatewayState,
    dispatch::{ExecutionDevice, PageOrigin},
    guard::{
        mapResponse, singleHeader, statusResponse, stripHopHeaders, stripInternalHeaders,
        unavailableResponse,
    },
};
use axum::{
    body::Body,
    extract::Request,
    http::{HeaderName, HeaderValue, Method, StatusCode, Uri, header},
    response::Response,
};
use base64::{Engine, engine::general_purpose::STANDARD as base64Std};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use hyper_util::rt::TokioIo;
use ring::digest;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, mpsc},
    time::{MissedTickBehavior, interval, timeout},
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Message,
        protocol::{Role, WebSocketConfig},
    },
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

/// 桌面回环常驻流多路复用专用路径；仅此路径接受 WebSocket 升级。
pub(super) const muxPath: &str = "/_coda/streamMux";

const wsAcceptGuid: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
/// 同一回环网关允许并存的复用 WebSocket 上限（桌面主窗 + 重载交叠留足余量）。
pub(super) const maxMuxConnections: usize = 16;
const maxStreamsPerMux: usize = 64;
const maxClientFrameBytes: usize = 64 * 1024;
const maxPathBytes: usize = 4096;
const maxClientHeaders: usize = 24;
const maxHeaderNameBytes: usize = 64;
const maxHeaderValueBytes: usize = 4096;
const maxBinaryChunkBytes: usize = 256 * 1024;
const outboundQueueCapacity: usize = 256;
const pingInterval: Duration = Duration::from_secs(30);
const writeTimeout: Duration = Duration::from_secs(30);

const forbiddenClientHeaders: &[&str] = &[
    "host",
    "origin",
    "referer",
    "cookie",
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "content-length",
];

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum ClientCommand {
    Open {
        id: u32,
        path: String,
        #[serde(default)]
        headers: HashMap<String, String>,
    },
    Close {
        id: u32,
    },
    Ping,
}

/// 仅放行只读 `/api/...` 常驻事件流路径（`.../events`、`.../stream` 与 `/api/desktop/musicPulse`）。
pub(super) fn isAllowedMuxPath(path: &str) -> bool {
    if path.is_empty()
        || path.contains(['%', '\\'])
        || path.bytes().any(|b| b < 0x20 || b == 0x7f)
        || path.split('/').any(|part| part == "." || part == "..")
    {
        return false;
    }
    let trimmed = path.trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("/api/") {
        return false;
    }
    lower.ends_with("/events")
        || lower.ends_with("/stream")
        || lower == "/api/desktop/musicpulse"
}

fn hasUpgradeToken(headers: &axum::http::HeaderMap) -> bool {
    headers.get_all(header::CONNECTION).iter().any(|value| {
        value.to_str().is_ok_and(|text| {
            text.split(',')
                .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
        })
    })
}

fn computeAcceptKey(clientKey: &str) -> Option<String> {
    let decoded = base64Std.decode(clientKey.as_bytes()).ok()?;
    if decoded.len() != 16 {
        return None;
    }
    let mut ctx = digest::Context::new(&digest::SHA1_FOR_LEGACY_USE_ONLY);
    ctx.update(clientKey.as_bytes());
    ctx.update(wsAcceptGuid.as_bytes());
    Some(base64Std.encode(ctx.finish().as_ref()))
}

/// 校验并接受回环常驻流多路复用 WebSocket 握手。
/// 严格要求 `Host == publicHost` 且 `Origin == publicOrigin`（禁止缺省 Origin 与跨站 Origin），防跨站 WebSocket 劫持。
pub(super) fn handleUpgrade(
    state: Arc<GatewayState>,
    mut req: Request,
) -> Response {
    if req.method() != Method::GET {
        return statusResponse(StatusCode::METHOD_NOT_ALLOWED);
    }
    if state.dispatch.is_none() || state.shutdown.is_cancelled() {
        return unavailableResponse();
    }
    if req.uri().authority().is_some() {
        return statusResponse(StatusCode::BAD_REQUEST);
    }
    let headers = req.headers();
    if singleHeader(headers, header::HOST).ok().flatten() != Some(state.publicHost.as_str()) {
        return statusResponse(StatusCode::FORBIDDEN);
    }
    // 浏览器发起 WebSocket 必带 Origin；严格要求与当前回环页同源，杜绝跨站劫持与无 Origin 探测。
    if singleHeader(headers, header::ORIGIN).ok().flatten() != Some(state.publicOrigin.as_str()) {
        return statusResponse(StatusCode::FORBIDDEN);
    }
    match singleHeader(headers, header::REFERER) {
        Ok(Some(referer))
            if referer
                .strip_prefix(state.publicOrigin.as_str())
                .is_none_or(|rest| !rest.starts_with('/')) =>
        {
            return statusResponse(StatusCode::FORBIDDEN);
        }
        Err(status) => return statusResponse(status),
        _ => {}
    }
    let upgradeOk = singleHeader(headers, header::UPGRADE)
        .ok()
        .flatten()
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let versionOk = singleHeader(headers, header::SEC_WEBSOCKET_VERSION)
        .ok()
        .flatten()
        == Some("13");
    if !upgradeOk || !versionOk || !hasUpgradeToken(headers) {
        return statusResponse(StatusCode::BAD_REQUEST);
    }
    let Some(acceptKey) = singleHeader(headers, header::SEC_WEBSOCKET_KEY)
        .ok()
        .flatten()
        .and_then(computeAcceptKey)
    else {
        return statusResponse(StatusCode::BAD_REQUEST);
    };
    let Ok(permit) = state.muxSlots.clone().try_acquire_owned() else {
        return statusResponse(StatusCode::SERVICE_UNAVAILABLE);
    };

    let onUpgrade = hyper::upgrade::on(&mut req);
    let taskState = state.clone();
    state.muxTasks.spawn(async move {
        let _permit: OwnedSemaphorePermit = permit;
        let upgraded = match tokio::select! {
            biased;
            _ = taskState.shutdown.cancelled() => return,
            res = onUpgrade => res,
        } {
            Ok(upgraded) => upgraded,
            Err(error) => {
                tracing::debug!(error = %error, "回环流多路复用 WebSocket 升级失败");
                return;
            }
        };
        let mut config = WebSocketConfig::default();
        config.max_message_size = Some(maxClientFrameBytes);
        config.max_frame_size = Some(maxClientFrameBytes);
        let ws = WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, Some(config))
            .await;
        runMuxSession(taskState, ws).await;
    });

    Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(header::CONNECTION, "upgrade")
        .header(header::UPGRADE, "websocket")
        .header(header::SEC_WEBSOCKET_ACCEPT, acceptKey)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::empty())
        .unwrap_or_else(|_| statusResponse(StatusCode::INTERNAL_SERVER_ERROR))
}

struct ActiveStream {
    generation: u64,
    cancel: CancellationToken,
}

struct StreamSlotGuard {
    streams: Arc<Mutex<HashMap<u32, ActiveStream>>>,
    id: u32,
    generation: u64,
}

impl Drop for StreamSlotGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.streams.lock()
            && map
                .get(&self.id)
                .is_some_and(|entry| entry.generation == self.generation)
        {
            map.remove(&self.id);
        }
    }
}

async fn sendMsg(tx: &mpsc::Sender<Message>, cancel: &CancellationToken, msg: Message) -> bool {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => false,
        res = tx.send(msg) => res.is_ok(),
    }
}

fn textJson(value: serde_json::Value) -> Message {
    Message::text(value.to_string())
}

async fn runMuxSession<S>(state: Arc<GatewayState>, ws: WebSocketStream<S>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut wsSink, mut wsStream) = ws.split();
    let (outTx, mut outRx) = mpsc::channel::<Message>(outboundQueueCapacity);
    let connCancel = state.shutdown.child_token();
    let streams: Arc<Mutex<HashMap<u32, ActiveStream>>> = Arc::new(Mutex::new(HashMap::new()));
    let streamTasks = TaskTracker::new();
    let mut nextGen: u64 = 0;

    let writerCancel = connCancel.clone();
    let gatewayShutdown = state.shutdown.clone();
    let writer = tokio::spawn(async move {
        let mut ticker = interval(pingInterval);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        // 跳过首拍立即触发
        ticker.tick().await;
        loop {
            let next = tokio::select! {
                biased;
                _ = writerCancel.cancelled() => break,
                msg = outRx.recv() => match msg {
                    Some(msg) => msg,
                    None => break,
                },
                _ = ticker.tick() => Message::Ping(Bytes::new()),
            };
            match timeout(writeTimeout, wsSink.send(next)).await {
                Ok(Ok(())) => {}
                _ => {
                    writerCancel.cancel();
                    break;
                }
            }
        }
        if !gatewayShutdown.is_cancelled() {
            let _ = timeout(Duration::from_millis(200), wsSink.close()).await;
        }
    });

    loop {
        let frame = tokio::select! {
            biased;
            _ = connCancel.cancelled() => break,
            item = wsStream.next() => match item {
                Some(Ok(msg)) => msg,
                Some(Err(_)) | None => break,
            },
        };
        match frame {
            Message::Text(text) => {
                let Ok(cmd) = serde_json::from_str::<ClientCommand>(text.as_str()) else {
                    continue;
                };
                match cmd {
                    ClientCommand::Ping => {
                        let _ = outTx.try_send(textJson(json!({ "type": "pong" })));
                    }
                    ClientCommand::Close { id } => {
                        let removed = streams.lock().ok().and_then(|mut map| map.remove(&id));
                        if let Some(entry) = removed {
                            entry.cancel.cancel();
                        }
                    }
                    ClientCommand::Open { id, path, headers } => {
                        if id == 0 {
                            continue;
                        }
                        let streamCancel = connCancel.child_token();
                        nextGen = nextGen.wrapping_add(1);
                        let generation = nextGen;
                        let accepted = {
                            let Ok(mut map) = streams.lock() else {
                                continue;
                            };
                            if map.contains_key(&id) || map.len() >= maxStreamsPerMux {
                                false
                            } else {
                                map.insert(
                                    id,
                                    ActiveStream {
                                        generation,
                                        cancel: streamCancel.clone(),
                                    },
                                );
                                true
                            }
                        };
                        if !accepted {
                            if streamTasks.len() < maxStreamsPerMux * 2 {
                                let tx = outTx.clone();
                                let cancel = connCancel.clone();
                                streamTasks.spawn(async move {
                                    let _ = sendMsg(
                                        &tx,
                                        &cancel,
                                        textJson(json!({
                                            "type": "error",
                                            "id": id,
                                            "message": "虚拟流数量已达上限或标识冲突"
                                        })),
                                    )
                                    .await;
                                });
                            }
                            continue;
                        }
                        let taskState = state.clone();
                        let taskTx = outTx.clone();
                        let taskStreams = streams.clone();
                        streamTasks.spawn(async move {
                            let _slotGuard = StreamSlotGuard {
                                streams: taskStreams,
                                id,
                                generation,
                            };
                            serveVirtualStream(taskState, taskTx, streamCancel, id, path, headers)
                                .await;
                        });
                    }
                }
            }
            Message::Ping(payload) => {
                let _ = outTx.try_send(Message::Pong(payload));
            }
            Message::Pong(_) => {}
            Message::Close(_) => break,
            Message::Binary(_) | Message::Frame(_) => {}
        }
    }

    connCancel.cancel();
    if let Ok(mut map) = streams.lock() {
        for (_, entry) in map.drain() {
            entry.cancel.cancel();
        }
    }
    drop(outTx);
    streamTasks.close();
    let _ = timeout(Duration::from_secs(2), async {
        streamTasks.wait().await;
        let _ = writer.await;
    })
    .await;
}

fn buildVirtualRequest(
    state: &GatewayState,
    rawPath: &str,
    clientHeaders: HashMap<String, String>,
) -> Result<Request, StatusCode> {
    if rawPath.is_empty()
        || rawPath.len() > maxPathBytes
        || rawPath.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let uri: Uri = rawPath.parse().map_err(|_| StatusCode::BAD_REQUEST)?;
    if uri.scheme().is_some() || uri.authority().is_some() {
        return Err(StatusCode::BAD_REQUEST);
    }
    if !isAllowedMuxPath(uri.path()) {
        return Err(StatusCode::FORBIDDEN);
    }
    if clientHeaders.len() > maxClientHeaders {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    let headers = builder
        .headers_mut()
        .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    for (rawName, rawValue) in clientHeaders {
        if rawName.is_empty()
            || rawName.len() > maxHeaderNameBytes
            || rawValue.len() > maxHeaderValueBytes
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        let name = HeaderName::from_bytes(rawName.as_bytes()).map_err(|_| StatusCode::BAD_REQUEST)?;
        if forbiddenClientHeaders.contains(&name.as_str()) {
            continue;
        }
        let value = HeaderValue::from_str(&rawValue).map_err(|_| StatusCode::BAD_REQUEST)?;
        headers.append(name, value);
    }
    stripHopHeaders(headers, true)?;
    stripInternalHeaders(headers);
    headers.insert(
        header::HOST,
        HeaderValue::from_str(&state.publicHost).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
    );
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_str(&state.publicOrigin)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
    );
    builder
        .body(Body::empty())
        .map_err(|_| StatusCode::BAD_REQUEST)
}

async fn dispatchVirtual(state: &GatewayState, req: Request) -> Response {
    let Some(dispatch) = &state.dispatch else {
        return unavailableResponse();
    };
    let device = (dispatch.device)();
    if device == ExecutionDevice::Switching {
        return dispatch.routes.switching(
            req.headers()
                .get(header::ACCEPT_LANGUAGE)
                .and_then(|v| v.to_str().ok()),
        );
    }
    let page = PageOrigin { fromApp: true };
    if device.executesLocally(req.method(), req.uri().path())
        && dispatch.routes.owns(req.method(), req.uri().path())
    {
        let response = dispatch.routes.handle(req, page).await;
        return mapResponse(
            response,
            &state.publicOrigin,
            &state.publicOrigin,
            Some(state.publicOrigin.as_str()),
        );
    }
    if device == ExecutionDevice::Remote {
        let response = dispatch
            .routes
            .handleRemote(req, &state.publicOrigin, page)
            .await;
        return mapResponse(
            response,
            &state.publicOrigin,
            &state.publicOrigin,
            Some(state.publicOrigin.as_str()),
        );
    }
    statusResponse(StatusCode::NOT_FOUND)
}

async fn serveVirtualStream(
    state: Arc<GatewayState>,
    outTx: mpsc::Sender<Message>,
    cancel: CancellationToken,
    id: u32,
    rawPath: String,
    clientHeaders: HashMap<String, String>,
) {
    let response = match buildVirtualRequest(&state, &rawPath, clientHeaders) {
        Ok(req) => tokio::select! {
            biased;
            _ = cancel.cancelled() => return,
            resp = dispatchVirtual(&state, req) => resp,
        },
        Err(status) => statusResponse(status),
    };
    if cancel.is_cancelled() {
        return;
    }

    let status = response.status().as_u16();
    let headerPairs: Vec<[String; 2]> = response
        .headers()
        .iter()
        .filter(|(name, _)| *name != header::SET_COOKIE)
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|val| [name.as_str().to_owned(), val.to_owned()])
        })
        .collect();
    if !sendMsg(
        &outTx,
        &cancel,
        textJson(json!({
            "type": "head",
            "id": id,
            "status": status,
            "headers": headerPairs,
        })),
    )
    .await
    {
        return;
    }

    let mut body = response.into_body();
    let idPrefix = id.to_be_bytes();
    loop {
        let nextFrame = tokio::select! {
            biased;
            _ = cancel.cancelled() => return,
            frame = body.frame() => frame,
        };
        match nextFrame {
            None => {
                let _ = sendMsg(&outTx, &cancel, textJson(json!({ "type": "end", "id": id }))).await;
                return;
            }
            Some(Err(_)) => {
                let _ = sendMsg(
                    &outTx,
                    &cancel,
                    textJson(json!({ "type": "error", "id": id, "message": "事件流读取中断" })),
                )
                .await;
                return;
            }
            Some(Ok(frame)) => {
                let Ok(data) = frame.into_data() else {
                    continue;
                };
                if data.is_empty() {
                    continue;
                }
                for chunk in data.chunks(maxBinaryChunkBytes) {
                    let mut payload = Vec::with_capacity(4 + chunk.len());
                    payload.extend_from_slice(&idPrefix);
                    payload.extend_from_slice(chunk);
                    if !sendMsg(&outTx, &cancel, Message::binary(payload)).await {
                        return;
                    }
                }
            }
        }
    }
}
