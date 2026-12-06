//! Streamable HTTP 入口。状态码、错误帧与 SSE 帧对照旧的 `@coda/mcp`（TypeScript SDK）。
use super::{
    McpServer,
    access::Identity,
    handler::{Admission, Handler, supportedVersions},
    session::{self, Session},
};
use axum::{
    body::{Body, Bytes, to_bytes},
    extract::Request,
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::Response,
};
use rmcp::model::{ClientJsonRpcMessage, ClientRequest, GetExtensions};
use serde_json::{Value, json};
use std::{convert::Infallible, sync::Arc, time::Duration};
use tokio::sync::mpsc;
use uuid::Uuid;

const maxBodyBytes: usize = 100 * 1024 * 1024;
const maxBatch: usize = 100;
const keepAlive: Duration = Duration::from_secs(15);
const sessionHeader: HeaderName = HeaderName::from_static("mcp-session-id");

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Entrance {
    /// 公开回环入口：Host 与浏览器来源已由网关核验。
    Gateway,
    /// 独立监听：只挂 `/mcp`，来源在这里核验。
    Listener,
}

fn response(status: StatusCode, contentType: &str, body: Body) -> Response {
    let mut response = Response::new(body);
    *response.status_mut() = status;
    if !contentType.is_empty()
        && let Ok(value) = HeaderValue::from_str(contentType)
    {
        response.headers_mut().insert(header::CONTENT_TYPE, value);
    }
    response
}

fn jsonError(status: StatusCode, contentType: &str, code: i32, message: &str) -> Response {
    let body = json!({"jsonrpc":"2.0","error":{"code":code,"message":message},"id":null});
    response(status, contentType, Body::from(body.to_string()))
}

/// 传输层错误，文案固定为英文。
fn rejected(status: StatusCode, code: i32, message: &str) -> Response {
    jsonError(status, "application/json", code, message)
}

fn empty(status: StatusCode) -> Response {
    response(status, "", Body::empty())
}

pub(super) async fn handle(
    server: &Arc<McpServer>,
    request: Request,
    entrance: Entrance,
) -> Response {
    let locale = server.locale.resolve(
        request
            .headers()
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok()),
    );
    let requested = request
        .headers()
        .get(header::ACCESS_CONTROL_REQUEST_HEADERS)
        .cloned();
    let preflight = request.method() == Method::OPTIONS;
    let mut result = if preflight {
        empty(StatusCode::NO_CONTENT)
    } else {
        route(server, request, entrance, &locale).await
    };
    let headers = result.headers_mut();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.append(header::VARY, HeaderValue::from_static("Accept-Language"));
    if let Ok(value) = HeaderValue::from_str(&locale) {
        headers.insert(header::CONTENT_LANGUAGE, value);
    }
    if preflight {
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET,HEAD,PUT,PATCH,POST,DELETE"),
        );
        headers.append(
            header::VARY,
            HeaderValue::from_static("Access-Control-Request-Headers"),
        );
        if let Some(requested) = requested {
            headers.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, requested);
        }
    }
    // 公开入口原先由连接层统一加 no-store；SSE 保留自己的缓存声明。
    if entrance == Entrance::Gateway {
        headers
            .entry(header::CACHE_CONTROL)
            .or_insert(HeaderValue::from_static("no-store"));
    }
    result
}

fn mediaType(headers: &HeaderMap) -> String {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

async fn route(
    server: &Arc<McpServer>,
    request: Request,
    entrance: Entrance,
    locale: &str,
) -> Response {
    let translate = |text| server.locale.translate(locale, text);
    let routerError = |status, code, text| {
        jsonError(
            status,
            "application/json; charset=utf-8",
            code,
            &translate(text),
        )
    };
    // 先鉴权再读正文：未授权请求不解析任何内容。
    let Some(admit) = server
        .access
        .authorizeMcp(request.headers(), entrance == Entrance::Gateway)
    else {
        let mut response =
            routerError(StatusCode::UNAUTHORIZED, -32001, "MCP 未开启或访问凭证无效");
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Bearer realm=\"Coda Bot\""),
        );
        return response;
    };
    let (parts, body) = request.into_parts();
    let isJson = mediaType(&parts.headers) == "application/json";
    let parsed = if isJson {
        let Ok(bytes) = to_bytes(body, maxBodyBytes).await else {
            return hostError(StatusCode::PAYLOAD_TOO_LARGE, &translate("请求正文过大"));
        };
        if bytes.is_empty() {
            None
        } else {
            match serde_json::from_slice::<Value>(&bytes) {
                Ok(value) if value.is_object() || value.is_array() => Some(value),
                _ => return hostError(StatusCode::BAD_REQUEST, &translate("参数错误")),
            }
        }
    } else {
        None
    };
    let sessionId = parts
        .headers
        .get(&sessionHeader)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty());
    // 会话与建立它的凭据身份绑定：换了身份的请求当作会话不存在，不能混用升级。
    let existing = sessionId
        .and_then(|id| server.sessions.lock().get(id).cloned())
        .filter(|session| session.grantId.as_deref() == admit.identity.grantId());
    let initialize = sessionId.is_none() && parsed.as_ref().is_some_and(isInitialize);
    if existing.is_none() && !initialize {
        let status = if sessionId.is_some() {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::BAD_REQUEST
        };
        return routerError(status, -32000, "MCP 会话不存在，请重新连接");
    }
    let admission = Admission {
        locale: locale.to_owned(),
        epoch: admit.epoch,
    };
    let current = existing.zip(sessionId.map(str::to_owned));
    match parts.method {
        Method::POST => post(server, &parts.headers, parsed, current, admission, admit.identity).await,
        Method::GET => stream(&parts.headers, current),
        Method::DELETE => close(server, &parts.headers, current),
        _ => {
            let mut response = rejected(
                StatusCode::METHOD_NOT_ALLOWED,
                -32000,
                "Method not allowed.",
            );
            response
                .headers_mut()
                .insert(header::ALLOW, HeaderValue::from_static("GET, POST, DELETE"));
            response
        }
    }
}

fn hostError(status: StatusCode, message: &str) -> Response {
    let body = json!({"code":status.as_u16(),"data":null,"message":message});
    response(
        status,
        "application/json; charset=utf-8",
        Body::from(body.to_string()),
    )
}

fn isInitialize(value: &Value) -> bool {
    value["method"] == "initialize"
        && value.get("id").is_some()
        && value["params"]["protocolVersion"].is_string()
        && value["params"]["capabilities"].is_object()
        && value["params"]["clientInfo"]["name"].is_string()
        && value["params"]["clientInfo"]["version"].is_string()
}

fn validMessage(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let only = |keys: &[&str]| object.keys().all(|k| keys.contains(&k.as_str()));
    let id = object
        .get("id")
        .map(|id| id.is_string() || id.is_i64() || id.is_u64());
    if object.get("jsonrpc").is_none_or(|v| v != "2.0") {
        return false;
    }
    if let Some(method) = object.get("method") {
        return method.is_string()
            && id != Some(false)
            && object.get("params").is_none_or(Value::is_object)
            && only(&["jsonrpc", "id", "method", "params"]);
    }
    if object.contains_key("result") {
        return id == Some(true)
            && value["result"].is_object()
            && only(&["jsonrpc", "id", "result"]);
    }
    id != Some(false)
        && value["error"]["code"].is_i64()
        && value["error"]["message"].is_string()
        && only(&["jsonrpc", "id", "error"])
}

fn validateSession(headers: &HeaderMap) -> Option<Response> {
    let version = headers.get("mcp-protocol-version")?;
    let version = String::from_utf8_lossy(version.as_bytes());
    let supported = supportedVersions();
    (!supported.contains(&version.as_ref())).then(|| {
        rejected(
            StatusCode::BAD_REQUEST,
            -32000,
            &format!(
                "Bad Request: Unsupported protocol version: {version} (supported versions: {})",
                supported.join(", ")
            ),
        )
    })
}

fn accepts(headers: &HeaderMap, kind: &str) -> bool {
    headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains(kind))
}

fn uninitialized() -> Response {
    rejected(
        StatusCode::BAD_REQUEST,
        -32000,
        "Bad Request: Server not initialized",
    )
}

type Current = Option<(Arc<Session>, String)>;

async fn post(
    server: &Arc<McpServer>,
    headers: &HeaderMap,
    parsed: Option<Value>,
    current: Current,
    admission: Admission,
    identity: Identity,
) -> Response {
    if !accepts(headers, "application/json") || !accepts(headers, "text/event-stream") {
        return rejected(
            StatusCode::NOT_ACCEPTABLE,
            -32000,
            "Not Acceptable: Client must accept both application/json and text/event-stream",
        );
    }
    if mediaType(headers) != "application/json" {
        return rejected(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            -32000,
            "Unsupported Media Type: Content-Type must be application/json",
        );
    }
    let batch = match parsed {
        Some(Value::Array(items)) => items,
        Some(value) => vec![value],
        None => vec![Value::Null],
    };
    if batch.len() > maxBatch {
        return rejected(
            StatusCode::BAD_REQUEST,
            -32600,
            "Invalid Request: Batch must not exceed 100 messages",
        );
    }
    let invalid = || {
        rejected(
            StatusCode::BAD_REQUEST,
            -32700,
            "Parse error: Invalid JSON-RPC message",
        )
    };
    let initialize = batch.iter().any(isInitialize);
    let mut messages = Vec::with_capacity(batch.len());
    for value in batch {
        if !validMessage(&value) {
            return invalid();
        }
        // 请求 ID 仅请求带有；通知与客户端应答不占响应流。
        let request = value
            .get("method")
            .and(value.get("id"))
            .map(Value::to_string);
        let Ok(mut message) = serde_json::from_value::<ClientJsonRpcMessage>(value) else {
            return invalid();
        };
        if let ClientJsonRpcMessage::Request(item) = &mut message {
            item.request.extensions_mut().insert(admission.clone());
        }
        messages.push((request, message));
    }
    let (session, id) = match current {
        Some(current) => {
            if initialize {
                return rejected(
                    StatusCode::BAD_REQUEST,
                    -32600,
                    "Invalid Request: Server already initialized",
                );
            }
            if let Some(error) = validateSession(headers) {
                return error;
            }
            current
        }
        None => {
            let accepted = matches!(
                messages.first(),
                Some((_, ClientJsonRpcMessage::Request(item)))
                    if matches!(item.request, ClientRequest::InitializeRequest(_))
            );
            if !accepted {
                return invalid();
            }
            let id = Uuid::new_v4().to_string();
            let ct = server.ct.child_token();
            let (source, grantId) = match &identity {
                Identity::Global => (server.source.clone(), None),
                Identity::Grant(grant) => {
                    // 授权吊销即结束该会话：在途调用中止，远程工具包交还该会话持有的接管。
                    let (revoked, ended, sessions, key) =
                        (grant.revoked.clone(), ct.clone(), server.sessions.clone(), id.clone());
                    tokio::spawn(async move {
                        tokio::select! {
                            _ = revoked.cancelled() => {
                                sessions.lock().remove(&key);
                                ended.cancel();
                            }
                            _ = ended.cancelled() => {}
                        }
                    });
                    (grant.source.clone(), Some(grant.grantId.clone()))
                }
            };
            let handler = Handler {
                source,
                sessionId: id.clone(),
                ended: ct.clone(),
            };
            let session = session::open(&server.sessions, id.clone(), handler, ct, grantId);
            (session, id)
        }
    };
    // ACT: 响应流只收本批请求的应答（每批至多 100 条），且未声明 listChanged/订阅，不会有服务端推送，
    // 实际有界；若以后加入推送，改为有界通道并按客户端读取速度背压。
    let (sender, receiver) = mpsc::unbounded_channel();
    let mut waiting = false;
    {
        let mut streams = session.streams.lock();
        for (request, _) in &messages {
            if let Some(request) = request {
                streams.pending.insert(request.clone(), sender.clone());
                waiting = true;
            }
        }
    }
    drop(sender);
    for (_, message) in messages {
        if session.inbound.send(message).await.is_err() {
            return rejected(StatusCode::NOT_FOUND, -32001, "Session not found");
        }
    }
    if waiting {
        events(receiver, &id, session.ct.clone())
    } else {
        empty(StatusCode::ACCEPTED)
    }
}

fn stream(headers: &HeaderMap, current: Current) -> Response {
    if !accepts(headers, "text/event-stream") {
        return rejected(
            StatusCode::NOT_ACCEPTABLE,
            -32000,
            "Not Acceptable: Client must accept text/event-stream",
        );
    }
    let Some((session, id)) = current else {
        return uninitialized();
    };
    if let Some(error) = validateSession(headers) {
        return error;
    }
    let mut streams = session.streams.lock();
    if streams.standalone.as_ref().is_some_and(|s| !s.is_closed()) {
        return rejected(
            StatusCode::CONFLICT,
            -32000,
            "Conflict: Only one SSE stream is allowed per session",
        );
    }
    // ACT: 独立流只在服务端主动推送时才有数据，目前没有推送源，实际为空；理由同 `post`。
    let (sender, receiver) = mpsc::unbounded_channel();
    streams.standalone = Some(sender);
    events(receiver, &id, session.ct.clone())
}

fn close(server: &McpServer, headers: &HeaderMap, current: Current) -> Response {
    let Some((session, id)) = current else {
        return uninitialized();
    };
    if let Some(error) = validateSession(headers) {
        return error;
    }
    server.sessions.lock().remove(&id);
    session.ct.cancel();
    empty(StatusCode::OK)
}

fn events(
    receiver: mpsc::UnboundedReceiver<Value>,
    sessionId: &str,
    ct: tokio_util::sync::CancellationToken,
) -> Response {
    let body = futures_util::stream::unfold((receiver, ct), |(mut receiver, ct)| async move {
        let frame = tokio::select! {
            biased;
            _ = ct.cancelled() => return None,
            next = tokio::time::timeout(keepAlive, receiver.recv()) => match next {
                Err(_) => ": keepalive\n\n".to_owned(),
                Ok(Some(value)) => format!("event: message\ndata: {value}\n\n"),
                Ok(None) => return None,
            },
        };
        Some((Ok::<_, Infallible>(Bytes::from(frame)), (receiver, ct)))
    });
    let mut result = response(StatusCode::OK, "text/event-stream", Body::from_stream(body));
    let headers = result.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    headers.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    if let Ok(value) = HeaderValue::from_str(sessionId) {
        headers.insert(sessionHeader, value);
    }
    result
}
