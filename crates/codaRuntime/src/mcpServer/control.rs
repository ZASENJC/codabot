//! MCP 页面控制 HTTP 适配。连接、命令与状态均交给宿主共用的页面控制实例。
use super::access::Access;
use crate::{
    pageControl::{ControlState, PageControl},
    request::LocaleService,
};
use axum::{
    Json,
    body::{Body, Bytes, to_bytes},
    extract::Request,
    http::{HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::stream;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{convert::Infallible, sync::Arc, time::Duration};
use uuid::Uuid;

const keepAliveInterval: Duration = Duration::from_secs(20);
const maxControlBodyBytes: usize = 32 * 1024 * 1024;
const maxErrorBytes: usize = 20000;

struct DisconnectGuard {
    control: Arc<PageControl>,
    id: String,
    instanceId: Uuid,
}

impl Drop for DisconnectGuard {
    fn drop(&mut self) {
        self.control.disconnect(&self.id, self.instanceId);
    }
}

fn readHeader<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request.headers().get(name).and_then(|v| v.to_str().ok())
}

fn readLease(request: &Request) -> Option<String> {
    readHeader(request, "x-coda-lease")
        .filter(|s| !s.is_empty() && s.len() <= 128 && !s.bytes().any(|b| b < 0x20 || b == 0x7f))
        .map(str::to_owned)
}

fn jsonEnvelope(status: StatusCode, code: u16, data: Value, message: String) -> Response {
    (
        status,
        Json(json!({ "code": code, "data": data, "message": message })),
    )
        .into_response()
}

pub(crate) fn isControlPath(method: &Method, path: &str) -> bool {
    let normalized = path.strip_suffix('/').unwrap_or(path);
    matches!(
        (method, normalized),
        (&Method::GET, "/api/mcp/control/events")
            | (&Method::POST, "/api/mcp/control/state")
            | (&Method::POST, "/api/mcp/control/result")
            | (&Method::GET, "/api/mcp/status")
    )
}

/// 处理 `/api/mcp/control/{events,state,result}` 与 `/api/mcp/status`。
pub(crate) async fn handleControlRoute(
    request: Request,
    fromApp: bool,
    pageControl: &Arc<PageControl>,
    access: &Access,
    locale: &dyn LocaleService,
    runtimeStatus: Value,
) -> Response {
    let language = locale.resolve(readHeader(&request, "accept-language"));
    let translate = |msg: &str| locale.translate(&language, msg);
    let path = request
        .uri()
        .path()
        .strip_suffix('/')
        .unwrap_or(request.uri().path())
        .to_ascii_lowercase();
    let method = request.method().clone();
    let workspaceHeader = readHeader(&request, "x-coda-workspace") == Some("1");

    let mut response = if !fromApp || !workspaceHeader {
        jsonEnvelope(
            StatusCode::FORBIDDEN,
            403,
            Value::Null,
            translate("只允许 Coda Bot 页面访问控制连接"),
        )
    } else if method == Method::GET && path == "/api/mcp/status" {
        let enabled = access.current().is_some_and(|(s, _)| s.enabled);
        let mut payload = runtimeStatus;
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("enabled".into(), json!(enabled));
            obj.insert("connections".into(), json!(pageControl.listConnections()));
        }
        let mut resp = jsonEnvelope(StatusCode::OK, 200, payload, translate("成功"));
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        resp
    } else if access.authorize(request.headers(), false).is_none() {
        jsonEnvelope(
            StatusCode::FORBIDDEN,
            403,
            Value::Null,
            translate("MCP 未开启或访问凭证无效"),
        )
    } else {
        let lease = readLease(&request);
        match (method, path.as_str()) {
            (Method::GET, "/api/mcp/control/events") => {
                let connId = url::form_urlencoded::parse(
                    request.uri().query().unwrap_or_default().as_bytes(),
                )
                .find(|(k, _)| k == "connectionId")
                .map(|(_, v)| v.into_owned());
                match connId.filter(|id| Uuid::parse_str(id).is_ok()) {
                    None => jsonEnvelope(
                        StatusCode::BAD_REQUEST,
                        400,
                        json!(["字段 connectionId 参数无效"]),
                        translate("参数错误"),
                    ),
                    Some(id) => match pageControl.connect(id.clone(), lease) {
                        Err((status, msg)) => {
                            jsonEnvelope(status, status.as_u16(), Value::Null, translate(&msg))
                        }
                        Ok((instanceId, receiver)) => {
                            let guard = DisconnectGuard {
                                control: pageControl.clone(),
                                id,
                                instanceId,
                            };
                            let body = stream::unfold(
                                (receiver, guard),
                                |(mut rx, guard)| async move {
                                    let frame =
                                        match tokio::time::timeout(keepAliveInterval, rx.recv())
                                            .await
                                        {
                                            Err(_) => ": keepalive\n\n".to_owned(),
                                            Ok(Some(line)) => line,
                                            Ok(None) => return None,
                                        };
                                    Some((Ok::<_, Infallible>(Bytes::from(frame)), (rx, guard)))
                                },
                            );
                            let mut resp = Response::new(Body::from_stream(body));
                            *resp.status_mut() = StatusCode::OK;
                            let headers = resp.headers_mut();
                            headers.insert(
                                header::CONTENT_TYPE,
                                HeaderValue::from_static("text/event-stream"),
                            );
                            headers.insert(
                                header::CACHE_CONTROL,
                                HeaderValue::from_static("no-cache, no-transform"),
                            );
                            headers.insert(
                                HeaderName::from_static("x-accel-buffering"),
                                HeaderValue::from_static("no"),
                            );
                            resp
                        }
                    },
                }
            }
            (Method::POST, "/api/mcp/control/state") => {
                handleStatePost(request, pageControl, lease.as_deref(), &translate).await
            }
            (Method::POST, "/api/mcp/control/result") => {
                handleResultPost(request, pageControl, lease.as_deref(), &translate).await
            }
            _ => jsonEnvelope(
                StatusCode::NOT_FOUND,
                404,
                Value::Null,
                translate("接口不存在"),
            ),
        }
    };

    let headers = response.headers_mut();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.append(header::VARY, HeaderValue::from_static("Accept-Language"));
    if let Ok(value) = HeaderValue::from_str(&language) {
        headers.insert(header::CONTENT_LANGUAGE, value);
    }
    response
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateRequest {
    connectionId: String,
    revision: u64,
    state: ControlState,
}

async fn handleStatePost(
    request: Request,
    pageControl: &PageControl,
    lease: Option<&str>,
    translate: &(dyn Fn(&str) -> String + Sync),
) -> Response {
    let Ok(bytes) = to_bytes(request.into_body(), maxControlBodyBytes).await else {
        return jsonEnvelope(
            StatusCode::PAYLOAD_TOO_LARGE,
            413,
            Value::Null,
            translate("请求正文过大"),
        );
    };
    let Ok(parsed) = serde_json::from_slice::<StateRequest>(&bytes) else {
        return jsonEnvelope(
            StatusCode::BAD_REQUEST,
            400,
            Value::Null,
            translate("参数错误"),
        );
    };
    if Uuid::parse_str(&parsed.connectionId).is_err() || parsed.revision == 0 {
        return jsonEnvelope(
            StatusCode::BAD_REQUEST,
            400,
            Value::Null,
            translate("参数错误"),
        );
    }
    if let Err(err) = parsed.state.validate() {
        return jsonEnvelope(
            StatusCode::BAD_REQUEST,
            400,
            json!([err]),
            translate("参数错误"),
        );
    }
    match pageControl.updateState(&parsed.connectionId, parsed.revision, parsed.state, lease) {
        Ok(()) => jsonEnvelope(StatusCode::OK, 200, Value::Null, translate("成功")),
        Err((status, msg)) => jsonEnvelope(status, status.as_u16(), Value::Null, translate(&msg)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultRequest {
    connectionId: String,
    callId: String,
    result: Option<Value>,
    error: Option<String>,
}

async fn handleResultPost(
    request: Request,
    pageControl: &PageControl,
    lease: Option<&str>,
    translate: &(dyn Fn(&str) -> String + Sync),
) -> Response {
    let Ok(bytes) = to_bytes(request.into_body(), maxControlBodyBytes).await else {
        return jsonEnvelope(
            StatusCode::PAYLOAD_TOO_LARGE,
            413,
            Value::Null,
            translate("请求正文过大"),
        );
    };
    let Ok(parsed) = serde_json::from_slice::<ResultRequest>(&bytes) else {
        return jsonEnvelope(
            StatusCode::BAD_REQUEST,
            400,
            Value::Null,
            translate("参数错误"),
        );
    };
    if Uuid::parse_str(&parsed.connectionId).is_err()
        || Uuid::parse_str(&parsed.callId).is_err()
        || parsed
            .error
            .as_deref()
            .is_some_and(|e| e.encode_utf16().count() > maxErrorBytes)
    {
        return jsonEnvelope(
            StatusCode::BAD_REQUEST,
            400,
            Value::Null,
            translate("参数错误"),
        );
    }
    match pageControl.finishCall(
        &parsed.connectionId,
        &parsed.callId,
        parsed.result,
        parsed.error,
        lease,
    ) {
        Ok(()) => jsonEnvelope(StatusCode::OK, 200, Value::Null, translate("成功")),
        Err((status, msg)) => jsonEnvelope(status, status.as_u16(), Value::Null, translate(&msg)),
    }
}
