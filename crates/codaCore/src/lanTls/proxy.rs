//! Loopback-only private control plane (`/_control/lanTls/*`) mounted onto the shared
//! `127.0.0.1:0` Axum server. Authenticated via per-launch 256-bit `x-coda-vault-proxy-token`;
//! never exposes private keys.
#![allow(non_snake_case, non_upper_case_globals)]

use super::{LanTlsError, LanTlsManager, LanTlsProfile, StartListenerOptions};
use axum::{
    Router,
    body::to_bytes,
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use zeroize::Zeroizing;

const proxyTokenHeader: &str = "x-coda-vault-proxy-token";
const lanTlsProxyErrorHeader: &str = "x-coda-lantls-proxy-error";
const maxControlBodyBytes: usize = 256 * 1024;

#[derive(Clone)]
struct LanTlsProxyState {
    manager: Arc<LanTlsManager>,
    proxyToken: Arc<Zeroizing<String>>,
}

/// Build the `/_control/lanTls/*` control plane `Router` to be `.merge(...)`d into the
/// shared loopback proxy server.
pub fn router(manager: Arc<LanTlsManager>, proxyToken: Arc<Zeroizing<String>>) -> Router {
    let state = LanTlsProxyState {
        manager,
        proxyToken,
    };

    Router::new()
        .route("/_control/lanTls/ensure", post(handleEnsure))
        .route("/_control/lanTls/listener/start", post(handleListenerStart))
        .route("/_control/lanTls/listener/stop", post(handleListenerStop))
        .route(
            "/_control/lanTls/listener/disconnect",
            post(handleListenerDisconnect),
        )
        .route("/_control/lanTls/status", get(handleStatus))
        .with_state(state)
}

fn tokenMatches(expected: &str, candidate: &str) -> bool {
    let a = expected.as_bytes();
    let b = candidate.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

fn verifyControlAuth(headers: &HeaderMap, expected: &str) -> bool {
    headers
        .get(proxyTokenHeader)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| tokenMatches(expected, v))
}

fn jsonResponse(status: StatusCode, value: Value) -> Response {
    let body = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
    (
        status,
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

fn okResponse<T: serde::Serialize>(value: T) -> Response {
    jsonResponse(StatusCode::OK, json!({ "ok": true, "value": value }))
}

fn errorResponse(err: LanTlsError) -> Response {
    let status = StatusCode::from_u16(err.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    let payload = json!({
        "ok": false,
        "status": status.as_u16(),
        "code": err.code(),
        "message": err.message(),
    });
    let mut response = jsonResponse(status, payload);
    response.headers_mut().insert(
        HeaderName::from_static(lanTlsProxyErrorHeader),
        HeaderValue::from_static("1"),
    );
    response
}

fn unauthorizedResponse() -> Response {
    errorResponse(LanTlsError::unauthorized())
}

async fn readControlJson<T: serde::de::DeserializeOwned>(req: Request) -> Result<T, LanTlsError> {
    let body = to_bytes(req.into_body(), maxControlBodyBytes)
        .await
        .map_err(|_| LanTlsError::badRequest("请求体过大或无法读取"))?;
    if body.is_empty() {
        return serde_json::from_slice(b"{}")
            .map_err(|_| LanTlsError::badRequest("请求参数格式无效"));
    }
    serde_json::from_slice(&body).map_err(|_| LanTlsError::badRequest("请求参数格式无效"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnsureInput {
    profile: LanTlsProfile,
    #[serde(default)]
    deviceId: Option<String>,
    #[serde(default)]
    forceRotate: bool,
}

async fn handleEnsure(State(state): State<LanTlsProxyState>, req: Request) -> Response {
    if !verifyControlAuth(req.headers(), &state.proxyToken) {
        return unauthorizedResponse();
    }
    let input: EnsureInput = match readControlJson(req).await {
        Ok(v) => v,
        Err(err) => return errorResponse(err),
    };
    match state
        .manager
        .ensure(input.profile, input.deviceId.as_deref(), input.forceRotate)
        .await
    {
        Ok(cert) => okResponse(cert),
        Err(err) => errorResponse(err),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListenerStartInput {
    profile: LanTlsProfile,
    #[serde(default)]
    deviceId: Option<String>,
    preferredPort: u16,
    #[serde(default)]
    allowFallbackPort: bool,
    upstreamPort: u16,
    lanProxySecret: String,
    #[serde(default)]
    forceRotate: bool,
}

async fn handleListenerStart(State(state): State<LanTlsProxyState>, req: Request) -> Response {
    if !verifyControlAuth(req.headers(), &state.proxyToken) {
        return unauthorizedResponse();
    }
    let input: ListenerStartInput = match readControlJson(req).await {
        Ok(v) => v,
        Err(err) => return errorResponse(err),
    };
    let options = StartListenerOptions {
        profile: input.profile,
        deviceId: input.deviceId,
        preferredPort: input.preferredPort,
        allowFallbackPort: input.allowFallbackPort,
        upstreamPort: input.upstreamPort,
        lanProxySecret: Zeroizing::new(input.lanProxySecret),
        forceRotate: input.forceRotate,
    };
    match state.manager.startListener(options).await {
        Ok(status) => okResponse(status),
        Err(err) => errorResponse(err),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListenerStopInput {
    profile: LanTlsProfile,
}

async fn handleListenerStop(State(state): State<LanTlsProxyState>, req: Request) -> Response {
    if !verifyControlAuth(req.headers(), &state.proxyToken) {
        return unauthorizedResponse();
    }
    let input: ListenerStopInput = match readControlJson(req).await {
        Ok(v) => v,
        Err(err) => return errorResponse(err),
    };
    let disconnected = state.manager.stopListener(input.profile).await;
    okResponse(json!({
        "profile": input.profile,
        "stopped": true,
        "disconnected": disconnected,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListenerDisconnectInput {
    profile: LanTlsProfile,
    #[serde(default)]
    tag: Option<String>,
}

async fn handleListenerDisconnect(
    State(state): State<LanTlsProxyState>,
    req: Request,
) -> Response {
    if !verifyControlAuth(req.headers(), &state.proxyToken) {
        return unauthorizedResponse();
    }
    let input: ListenerDisconnectInput = match readControlJson(req).await {
        Ok(v) => v,
        Err(err) => return errorResponse(err),
    };
    let disconnected = state
        .manager
        .disconnect(input.profile, input.tag.as_deref())
        .await;
    okResponse(json!({
        "profile": input.profile,
        "disconnected": disconnected,
    }))
}

async fn handleStatus(State(state): State<LanTlsProxyState>, headers: HeaderMap) -> Response {
    if !verifyControlAuth(&headers, &state.proxyToken) {
        return unauthorizedResponse();
    }
    let status = state.manager.status().await;
    okResponse(status)
}
