//! Unified loopback HTTP/SSE proxy and control plane for `ModelGateway`
//! (online gateway via `desktopAccount` and offline custom providers via `offlineProviders`).
//! Mounted onto the shared `127.0.0.1:0` Axum server with constant-time `x-coda-vault-proxy-token`
//! verification; never exposes plaintext tokens or API keys to callers.
#![allow(non_snake_case, non_upper_case_globals)]

use crate::model::{
    CancellationGuard, ModelCallPlan, ModelCallTarget, ModelCancellationRegistry, ModelError,
    ModelGateway, ModelProtocol, ModelRouteFamily, SecretRedactingFilter, extractJsonTopLevelModel,
    maxModelBodyBytes, maxUpstreamErrorBytes, redactAndParseUpstreamError,
};
#[cfg(feature = "desktopAccount")]
use crate::{
    desktopAccount::{
        DesktopAccountAuthority, DesktopAccountError, DesktopAudience, connectOrigin,
        serviceUnavailableMessage,
    },
    oidc::Tenant,
};
#[cfg(feature = "offlineProviders")]
use crate::{
    model::DeviceAccess,
    offlineProviders::{
        OfflineProviderError, OfflineProviderProtocol, OfflineProviderStore, stripTrailingV1,
        toOpenAiV1BaseUrl,
    },
};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use bytes::Bytes;
use hyper::body::Frame;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{sync::mpsc, time::timeout};
use url::Url;
use zeroize::Zeroizing;

const proxyTokenHeader: &str = "x-coda-vault-proxy-token";
const modelErrorCodeHeader: &str = "x-coda-model-error-code";
const modelNoChargeHeader: &str = "x-coda-model-no-charge";
const modelIdHeader: &str = "x-coda-model-id";
const modelRequestIdHeader: &str = "x-coda-model-request-id";
#[cfg(feature = "desktopAccount")]
const accountTenantHeader: &str = "x-coda-account-tenant";
#[cfg(feature = "desktopAccount")]
const accountEpochHeader: &str = "x-coda-account-epoch";
#[cfg(feature = "offlineProviders")]
const deviceAccessHeader: &str = "x-coda-device-access";

const maxControlBodyBytes: usize = 64 * 1024;
const maxQueryBytes: usize = 4096;
#[cfg(feature = "offlineProviders")]
const upstreamConnectTimeout: Duration = Duration::from_secs(30);
const modelStreamIdleTimeout: Duration = Duration::from_secs(300);
const upstreamErrorReadTimeout: Duration = Duration::from_secs(15);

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

fn verifyModelProxyAuth(headers: &HeaderMap, expected: &str) -> bool {
    if verifyControlAuth(headers, expected) {
        return true;
    }
    if let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        && let Some(bearer) = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
        && tokenMatches(expected, bearer)
    {
        return true;
    }
    if let Some(apiKey) = headers.get("x-api-key").and_then(|v| v.to_str().ok())
        && tokenMatches(expected, apiKey)
    {
        return true;
    }
    false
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

fn modelErrorResponse(err: ModelError, message: &str) -> Response {
    let status = StatusCode::from_u16(err.status()).unwrap_or(StatusCode::BAD_GATEWAY);
    jsonResponse(
        status,
        json!({
            "ok": false,
            "status": status.as_u16(),
            "code": err.code(),
            "message": message,
        }),
    )
}

fn modelErrorDefaultMessage(err: &ModelError) -> &'static str {
    match err {
        ModelError::Invalid => "模型请求参数无效",
        ModelError::Denied => "模型请求被拒绝",
        ModelError::Conflict => "请求标识冲突或状态已变化",
        ModelError::TooLarge => "请求体超过 32 MiB 大小限制",
        ModelError::Busy => "并发模型请求数已达上限，请稍后再试",
        ModelError::Cancelled => "请求已取消",
        ModelError::Protocol => "上游模型响应异常",
        ModelError::Http(_) | ModelError::Upstream { .. } => "上游模型服务返回错误",
        ModelError::Vault(_) => "服务暂时不可用，请稍后再试",
    }
}

fn registerCancellation(headers: &HeaderMap) -> Result<CancellationGuard, ModelError> {
    if let Some(rawId) = headers
        .get(modelRequestIdHeader)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        ModelCancellationRegistry::global().register(rawId)
    } else {
        Ok(CancellationGuard::anonymous())
    }
}

fn percentDecodeOnce(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn sanitizeQuery(rawQuery: Option<&str>) -> Result<Option<String>, ModelError> {
    let Some(query) = rawQuery else {
        return Ok(None);
    };
    if query.is_empty() {
        return Ok(None);
    }
    if query.len() > maxQueryBytes
        || query
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || b == b'#' || b == b'\\')
    {
        return Err(ModelError::Invalid);
    }
    let mut kept = Vec::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let keyPart = pair.split('=').next().unwrap_or("");
        let decodedKey =
            percentDecodeOnce(&keyPart.replace('+', " ")).unwrap_or_else(|| keyPart.to_owned());
        if keyPart.eq_ignore_ascii_case("key") || decodedKey.trim().eq_ignore_ascii_case("key") {
            continue;
        }
        kept.push(pair);
    }
    if kept.is_empty() {
        Ok(None)
    } else {
        Ok(Some(kept.join("&")))
    }
}

fn isHopOrInternalResponseHeader(name: &str) -> bool {
    matches!(
        name,
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "proxy-connection"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "set-cookie"
            | "content-length"
            | "x-coda-account-proxy-error"
            | "x-coda-provider-proxy-error"
            | modelErrorCodeHeader
            | modelNoChargeHeader
    )
}

struct ReceiverBody {
    rx: mpsc::Receiver<Result<Bytes, io::Error>>,
}

impl hyper::body::Body for ReceiverBody {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(Ok(bytes))) => Poll::Ready(Some(Ok(Frame::data(bytes)))),
            Poll::Ready(Some(Err(err))) => Poll::Ready(Some(Err(err))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

async fn readBoundedErrorBody(
    upstream: &mut reqwest::Response,
    cancel: &crate::model::Cancellation,
) -> Result<Vec<u8>, ModelError> {
    let mut buf = Vec::with_capacity(1024);
    let readFuture = async {
        while buf.len() < maxUpstreamErrorBytes {
            match upstream.chunk().await {
                Ok(Some(chunk)) => {
                    let remaining = maxUpstreamErrorBytes - buf.len();
                    let take = chunk.len().min(remaining);
                    buf.extend_from_slice(&chunk[..take]);
                    if buf.len() >= maxUpstreamErrorBytes {
                        break;
                    }
                }
                Ok(None) | Err(_) => break,
            }
        }
    };
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(ModelError::Cancelled),
        _ = timeout(upstreamErrorReadTimeout, readFuture) => Ok(buf),
    }
}

/// 进程内调用者可在丢弃响应体后等待流转发任务释放上游连接。
#[derive(Clone)]
pub struct ModelStreamFinished(pub crate::model::Cancellation);

fn safeAsciiHeader(headers: &reqwest::header::HeaderMap, name: &str, maxLen: usize) -> Option<HeaderValue> {
    let raw = headers.get(name)?.to_str().ok()?.trim();
    if raw.is_empty()
        || raw.len() > maxLen
        || raw.bytes().any(|b| !(0x20..0x7f).contains(&b))
    {
        return None;
    }
    HeaderValue::from_str(raw).ok()
}

fn sanitizedErrorResponse(
    sanitized: crate::model::SanitizedUpstreamError,
    upstreamHeaders: Option<&reqwest::header::HeaderMap>,
) -> Response {
    let respStatus = StatusCode::from_u16(sanitized.status).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut response = (
        respStatus,
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        sanitized.bodyJson,
    )
        .into_response();
    if let Some(ref code) = sanitized.code
        && let Ok(val) = HeaderValue::from_str(code)
    {
        response
            .headers_mut()
            .insert(HeaderName::from_static(modelErrorCodeHeader), val);
    }
    if sanitized.noCharge {
        response.headers_mut().insert(
            HeaderName::from_static(modelNoChargeHeader),
            HeaderValue::from_static("1"),
        );
    }
    if let Some(headers) = upstreamHeaders
        && let Some(retryAfter) = safeAsciiHeader(headers, "retry-after", 64)
    {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, retryAfter);
    }
    response
}

#[cfg(feature = "desktopAccount")]
fn gatewayErrorResponse(
    statusCode: u16,
    upstreamHeaders: &reqwest::header::HeaderMap,
    rawErrBody: &[u8],
    sanitized: &crate::model::SanitizedUpstreamError,
    secretRefs: &[&str],
) -> Response {
    let respStatus = StatusCode::from_u16(statusCode).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut filter = SecretRedactingFilter::new(secretRefs);
    let mut scrubbed = filter.push(rawErrBody);
    scrubbed.extend_from_slice(&filter.finish());
    let bodyBytes = if serde_json::from_slice::<Value>(&scrubbed).is_ok() {
        scrubbed
    } else {
        sanitized.bodyJson.clone()
    };
    let mut response = (
        respStatus,
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bodyBytes,
    )
        .into_response();
    if let Some(ref code) = sanitized.code
        && let Ok(val) = HeaderValue::from_str(code)
    {
        response
            .headers_mut()
            .insert(HeaderName::from_static(modelErrorCodeHeader), val);
    }
    if sanitized.noCharge {
        response.headers_mut().insert(
            HeaderName::from_static(modelNoChargeHeader),
            HeaderValue::from_static("1"),
        );
    }
    if let Some(noChargeHdr) = safeAsciiHeader(upstreamHeaders, "x-coda-no-charge", 16) {
        response.headers_mut().insert(
            HeaderName::from_static("x-coda-no-charge"),
            noChargeHdr,
        );
    }
    if let Some(retryAfter) = safeAsciiHeader(upstreamHeaders, "retry-after", 64) {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, retryAfter);
    }
    if let Some(requestId) = safeAsciiHeader(upstreamHeaders, "x-request-id", 128) {
        response.headers_mut().insert(
            HeaderName::from_static("x-request-id"),
            requestId,
        );
    }
    response
}

async fn handleUpstreamResponse(
    mut upstream: reqwest::Response,
    secrets: Vec<Zeroizing<String>>,
    cancelGuard: CancellationGuard,
    keepAlive: Option<Box<dyn std::any::Any + Send>>,
) -> Response {
    let status = upstream.status();
    if status.is_redirection() {
        return modelErrorResponse(ModelError::Protocol, "上游返回重定向，已拒绝");
    }

    let secretRefs: Vec<&str> = secrets.iter().map(|s| s.as_str()).collect();
    let cancelToken = cancelGuard.token();

    if !status.is_success() {
        let rawErrBody = match readBoundedErrorBody(&mut upstream, &cancelToken).await {
            Ok(b) => b,
            Err(err) => return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err)),
        };
        let sanitized = redactAndParseUpstreamError(
            status.as_u16(),
            upstream.headers(),
            &rawErrBody,
            &secretRefs,
        );
        return sanitizedErrorResponse(sanitized, Some(upstream.headers()));
    }

    let filter = SecretRedactingFilter::new(&secretRefs);
    for (_, val) in upstream.headers().iter() {
        if filter.containsSecretBytes(val.as_bytes()) {
            return modelErrorResponse(ModelError::Protocol, "上游响应包含敏感凭据，已拦截");
        }
    }

    let mut respHeaders = HeaderMap::new();
    for (name, val) in upstream.headers().iter() {
        let lower = name.as_str().to_ascii_lowercase();
        if isHopOrInternalResponseHeader(&lower) {
            continue;
        }
        if let (Ok(hName), Ok(hVal)) = (
            HeaderName::from_bytes(name.as_str().as_bytes()),
            HeaderValue::from_bytes(val.as_bytes()),
        ) {
            respHeaders.append(hName, hVal);
        }
    }
    respHeaders.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));

    let (tx, rx) = mpsc::channel::<Result<Bytes, io::Error>>(16);
    let finished = crate::model::Cancellation::new();
    let notify = finished.clone().drop_guard();
    tokio::spawn(async move {
        let _notify = notify;
        let _keepAlive = keepAlive;
        let _secrets = secrets;
        let mut filter = filter;
        let cancelToken = cancelGuard.token();

        loop {
            let nextChunk = tokio::select! {
                biased;
                _ = cancelToken.cancelled() => {
                    drop(upstream);
                    return;
                }
                _ = tx.closed() => {
                    drop(upstream);
                    return;
                }
                res = timeout(modelStreamIdleTimeout, upstream.chunk()) => res,
            };
            match nextChunk {
                Ok(Ok(Some(bytes))) => {
                    if bytes.is_empty() {
                        continue;
                    }
                    let out = filter.push(&bytes);
                    if !out.is_empty() && tx.send(Ok(Bytes::from(out))).await.is_err() {
                        drop(upstream);
                        return;
                    }
                }
                Ok(Ok(None)) => {
                    let tail = filter.finish();
                    if !tail.is_empty() {
                        let _ = tx.send(Ok(Bytes::from(tail))).await;
                    }
                    return;
                }
                Ok(Err(_)) | Err(_) => {
                    let _ = tx
                        .send(Err(io::Error::other("upstream stream failed")))
                        .await;
                    drop(upstream);
                    return;
                }
            }
        }
    });

    let mut response = Response::new(Body::new(ReceiverBody { rx }));
    response
        .extensions_mut()
        .insert(ModelStreamFinished(finished));
    *response.status_mut() =
        StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    *response.headers_mut() = respHeaders;
    response
}

// ============================================================================
// Online Model Gateway Router (feature = "desktopAccount")
// ============================================================================

#[cfg(feature = "desktopAccount")]
#[derive(Clone)]
struct OnlineModelState {
    authority: Arc<DesktopAccountAuthority>,
    proxyToken: Arc<Zeroizing<String>>,
}

#[cfg(feature = "desktopAccount")]
pub fn onlineRouter(authority: Arc<DesktopAccountAuthority>, proxyToken: String) -> Router {
    let state = OnlineModelState {
        authority,
        proxyToken: Arc::new(Zeroizing::new(proxyToken)),
    };
    Router::new()
        .route(
            "/_control/model/online/preflight",
            post(handleOnlinePreflight),
        )
        .route(
            "/m/online/v1/{*tail}",
            post(handleOnlineProxy).delete(handleOnlineProxy),
        )
        .with_state(state)
}

#[cfg(feature = "desktopAccount")]
fn deserializeEpochString<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum EpochVal {
        Str(String),
        Num(u64),
    }
    match EpochVal::deserialize(deserializer)? {
        EpochVal::Str(s) => Ok(s),
        EpochVal::Num(n) => Ok(n.to_string()),
    }
}

#[cfg(feature = "desktopAccount")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OnlinePreflightInput {
    #[serde(default)]
    modelId: Option<String>,
    tenant: String,
    #[serde(deserialize_with = "deserializeEpochString")]
    epoch: String,
    protocol: ModelProtocol,
    #[serde(default)]
    customProviderId: Option<String>,
    #[serde(default)]
    bodyLen: Option<usize>,
}

#[cfg(feature = "desktopAccount")]
fn accountErrorResponse(err: DesktopAccountError) -> Response {
    let status = StatusCode::from_u16(err.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    jsonResponse(
        status,
        json!({
            "ok": false,
            "status": status.as_u16(),
            "code": err.code(),
            "message": err.message(),
        }),
    )
}

#[cfg(feature = "desktopAccount")]
fn epochMismatchResponse() -> Response {
    jsonResponse(
        StatusCode::CONFLICT,
        json!({
            "ok": false,
            "status": 409,
            "code": "ACCOUNT_EPOCH_MISMATCH",
            "message": "登录账号或会话状态已变化，请重新操作",
        }),
    )
}

#[cfg(feature = "desktopAccount")]
fn parseTenantStr(raw: &str) -> Option<Tenant> {
    match raw {
        "coda" => Some(Tenant::Coda),
        "siteA" => Some(Tenant::SiteA),
        "siteB" => Some(Tenant::SiteB),
        _ => None,
    }
}

#[cfg(feature = "desktopAccount")]
async fn verifyOnlineSessionLocal(
    authority: &DesktopAccountAuthority,
    expectedTenant: &str,
    expectedEpoch: &str,
) -> Option<Response> {
    let current = match authority.currentAccount().await {
        Ok(c) => c,
        Err(err) => return Some(accountErrorResponse(err)),
    };
    let Some(snapshot) = current.snapshot else {
        return Some(epochMismatchResponse());
    };
    let Some(activeTenant) = current.tenant else {
        return Some(epochMismatchResponse());
    };
    if !current.signedIn
        || activeTenant.asStr() != expectedTenant
        || snapshot.epoch.to_string() != expectedEpoch.trim()
    {
        return Some(epochMismatchResponse());
    }
    None
}

#[cfg(feature = "desktopAccount")]
async fn handleOnlinePreflight(State(state): State<OnlineModelState>, req: Request) -> Response {
    if !verifyControlAuth(req.headers(), &state.proxyToken) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let body = match to_bytes(req.into_body(), maxControlBodyBytes).await {
        Ok(b) => b,
        Err(_) => {
            return modelErrorResponse(ModelError::TooLarge, "预检请求体超过大小限制");
        }
    };
    let input: OnlinePreflightInput = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => return modelErrorResponse(ModelError::Invalid, "在线模型预检参数格式无效"),
    };
    if input.customProviderId.is_some() {
        return modelErrorResponse(ModelError::Denied, "在线模型请求禁止携带自定义供应商标识");
    }

    let plan = ModelCallPlan {
        target: ModelCallTarget::Online {
            tenant: &input.tenant,
            epoch: &input.epoch,
        },
        protocol: input.protocol,
        expectedModelId: input.modelId.as_deref(),
        bodyLen: input.bodyLen.unwrap_or(0),
        bodyModelId: input.modelId.as_deref(),
    };
    if let Err(err) = ModelGateway::preflightCall(&plan) {
        return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err));
    }

    if let Some(resp) =
        verifyOnlineSessionLocal(&state.authority, &input.tenant, &input.epoch).await
    {
        return resp;
    }

    jsonResponse(StatusCode::OK, json!({ "ok": true }))
}

#[cfg(feature = "desktopAccount")]
fn sanitizeOnlineRequestHeaders(incoming: &HeaderMap) -> reqwest::header::HeaderMap {
    const allowed: &[&str] = &[
        "content-type",
        "accept",
        "x-coda-session-id",
        "x-coda-compact",
        "idempotency-key",
        "user-agent",
        "anthropic-version",
        "anthropic-beta",
        "openai-beta",
        "x-request-id",
    ];
    let mut out = reqwest::header::HeaderMap::new();
    for (name, value) in incoming.iter() {
        let lower = name.as_str().to_ascii_lowercase();
        if !allowed.iter().any(|&a| a == lower) {
            continue;
        }
        let Ok(rName) = reqwest::header::HeaderName::from_bytes(name.as_str().as_bytes()) else {
            continue;
        };
        let Ok(rVal) = reqwest::header::HeaderValue::from_bytes(value.as_bytes()) else {
            continue;
        };
        out.append(rName, rVal);
    }
    out.insert(
        reqwest::header::ACCEPT_ENCODING,
        reqwest::header::HeaderValue::from_static("identity"),
    );
    out
}

#[cfg(feature = "desktopAccount")]
async fn handleOnlineProxy(State(state): State<OnlineModelState>, req: Request) -> Response {
    if !verifyModelProxyAuth(req.headers(), &state.proxyToken) {
        return StatusCode::FORBIDDEN.into_response();
    }

    let method = req.method().clone();
    if method != Method::POST && method != Method::DELETE {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }

    let rawTail = match req.uri().path().strip_prefix("/m/online/v1/") {
        Some(t) => t,
        None => return modelErrorResponse(ModelError::Denied, "模型代理路径无效"),
    };
    let family = if method == Method::POST && rawTail == "messages" {
        ModelRouteFamily::Anthropic
    } else {
        ModelRouteFamily::OpenAi
    };
    let (protocol, fileId) = match ModelProtocol::resolve(family, method.as_str(), rawTail) {
        Ok(res) => res,
        Err(err) => return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err)),
    };
    let cleanQuery = match sanitizeQuery(req.uri().query()) {
        Ok(q) => q,
        Err(err) => return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err)),
    };

    let tenant = req
        .headers()
        .get(accountTenantHeader)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    let epoch = req
        .headers()
        .get(accountEpochHeader)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    let expectedModelId = req
        .headers()
        .get(modelIdHeader)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_owned());

    let outHeadersBase = sanitizeOnlineRequestHeaders(req.headers());
    let cancelGuard = match registerCancellation(req.headers()) {
        Ok(g) => g,
        Err(err) => return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err)),
    };

    let reqBody = match to_bytes(req.into_body(), maxModelBodyBytes).await {
        Ok(b) => b,
        Err(_) => return modelErrorResponse(ModelError::TooLarge, "请求体超过 32 MiB 大小限制"),
    };

    let bodyModelId = if protocol.requiresJsonModel() {
        extractJsonTopLevelModel(&reqBody)
    } else {
        None
    };

    let plan = ModelCallPlan {
        target: ModelCallTarget::Online {
            tenant: &tenant,
            epoch: &epoch,
        },
        protocol,
        expectedModelId: expectedModelId.as_deref(),
        bodyLen: reqBody.len(),
        bodyModelId: bodyModelId.as_deref(),
    };
    if let Err(err) = ModelGateway::preflightCall(&plan) {
        return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err));
    }

    // 先校验本机选定的完整条目，再还原单个来源的网关编号。解析失败绝不换成官方令牌。
    let selection =
        match crate::desktopAccount::sources::Choice::parse(bodyModelId.as_deref().unwrap_or("")) {
            Ok(value) => value,
            Err(error) => return accountErrorResponse(error),
        };
    let reqBody = if let Some(choice) = &selection {
        if tenant != "coda" || !protocol.requiresJsonModel() {
            return modelErrorResponse(ModelError::Denied, "该来源仅支持主账号的文本调用");
        }
        let Ok(mut body) = serde_json::from_slice::<serde_json::Value>(&reqBody) else {
            return modelErrorResponse(ModelError::Invalid, "模型请求格式无效");
        };
        body["model"] = serde_json::Value::String(choice.entry.clone());
        let Ok(raw) = serde_json::to_vec(&body) else {
            return modelErrorResponse(ModelError::Invalid, "模型请求格式无效");
        };
        Bytes::from(raw)
    } else {
        reqBody
    };
    let mut outHeadersBase = outHeadersBase;
    if !outHeadersBase.contains_key("idempotency-key")
        && !outHeadersBase.contains_key("x-request-id")
    {
        let requestId = uuid::Uuid::new_v4().to_string();
        if let Ok(id) = reqwest::header::HeaderValue::from_str(&requestId) {
            outHeadersBase.insert("idempotency-key", id);
        }
    }

    // Pure local session/epoch check before touching keychain or network.
    if let Some(resp) = verifyOnlineSessionLocal(&state.authority, &tenant, &epoch).await {
        return resp;
    }

    let Some(parsedTenant) = parseTenantStr(&tenant) else {
        return modelErrorResponse(ModelError::Denied, "无效的租户标识");
    };

    let upstreamPath = match protocol.upstreamPath(fileId.as_deref()) {
        Ok(p) => p,
        Err(err) => return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err)),
    };
    let baseOrigin = state.authority.gatewayOrigin();
    let targetStr = match cleanQuery {
        Some(ref q) => format!("{baseOrigin}/v1/{upstreamPath}?{q}"),
        None => format!("{baseOrigin}/v1/{upstreamPath}"),
    };
    let expectedOrigin = match Url::parse(baseOrigin) {
        Ok(u) => u.origin().ascii_serialization(),
        Err(_) => {
            return accountErrorResponse(DesktopAccountError::unavailable(
                "ORIGIN_INVALID",
                serviceUnavailableMessage,
            ));
        }
    };
    let targetUrl = match Url::parse(&targetStr) {
        Ok(u)
            if (u.scheme() == "https" || u.scheme() == "http")
                && u.origin().ascii_serialization() == expectedOrigin
                && u.username().is_empty()
                && u.password().is_none()
                && u.fragment().is_none() =>
        {
            u
        }
        _ => return modelErrorResponse(ModelError::Denied, "网关目标地址校验失败"),
    };

    let rMethod = match method {
        Method::POST => reqwest::Method::POST,
        Method::DELETE => reqwest::Method::DELETE,
        _ => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
    };

    let cancelToken = cancelGuard.token();
    for attempt in 0..2 {
        // 取消只结束当前请求的等待，不能中断已经开始的刷新令牌轮换和钥匙串写回。
        let authority = state.authority.clone();
        let choice = selection.clone();
        let tokenResult = tokio::select! {
            biased;
            _ = cancelToken.cancelled() => {
                return modelErrorResponse(ModelError::Cancelled, "请求已取消");
            }
            res = tokio::spawn(async move { authority.textAccess(parsedTenant, choice.as_ref()).await }) => {
                match res {
                    Ok(result) => result,
                    Err(_) => return modelErrorResponse(ModelError::Denied, "登录状态不可用"),
                }
            }
        };
        let (token, snapshot, _) = match tokenResult {
            Ok(v) => v,
            Err(err) => return accountErrorResponse(err),
        };
        if snapshot.epoch.to_string() != epoch {
            return epochMismatchResponse();
        }

        let mut outHeaders = outHeadersBase.clone();
        match protocol {
            ModelProtocol::AnthropicMessages => {
                if !outHeaders.contains_key("anthropic-version") {
                    outHeaders.insert(
                        reqwest::header::HeaderName::from_static("anthropic-version"),
                        reqwest::header::HeaderValue::from_static("2023-06-01"),
                    );
                }
                let Ok(val) = reqwest::header::HeaderValue::from_str(token.as_str()) else {
                    return accountErrorResponse(DesktopAccountError::unavailable(
                        "CREDENTIAL_INVALID",
                        serviceUnavailableMessage,
                    ));
                };
                outHeaders.insert(reqwest::header::HeaderName::from_static("x-api-key"), val);
            }
            _ => {
                let bearer = Zeroizing::new(format!("Bearer {}", token.as_str()));
                let Ok(val) = reqwest::header::HeaderValue::from_str(&bearer) else {
                    return accountErrorResponse(DesktopAccountError::unavailable(
                        "CREDENTIAL_INVALID",
                        serviceUnavailableMessage,
                    ));
                };
                outHeaders.insert(reqwest::header::AUTHORIZATION, val);
            }
        }

        let dest = match tokio::select! {
            biased;
            _ = cancelToken.cancelled() => {
                return modelErrorResponse(ModelError::Cancelled, "请求已取消");
            }
            res = connectOrigin(&targetUrl) => res,
        } {
            Ok(d) => d,
            Err(err) => return accountErrorResponse(err),
        };

        let mut builder = dest
            .client
            .request(rMethod.clone(), targetUrl.clone())
            .headers(outHeaders);
        if !reqBody.is_empty() {
            builder = builder.body(reqBody.clone());
        }

        let mut upstream = match tokio::select! {
            biased;
            _ = cancelToken.cancelled() => {
                return modelErrorResponse(ModelError::Cancelled, "请求已取消");
            }
            res = timeout(modelStreamIdleTimeout, builder.send()) => res,
        } {
            Ok(Ok(resp)) => resp,
            Ok(Err(_)) | Err(_) => {
                return accountErrorResponse(DesktopAccountError::unavailable(
                    "UPSTREAM_UNAVAILABLE",
                    serviceUnavailableMessage,
                ));
            }
        };

        if !upstream
            .remote_addr()
            .is_some_and(|addr| dest.addresses.contains(&addr))
        {
            return modelErrorResponse(ModelError::Denied, "上游连接地址校验失败");
        }

        let status = upstream.status();
        if status.is_redirection() {
            return modelErrorResponse(ModelError::Protocol, "上游返回重定向，已拒绝");
        }
        let statusCode = status.as_u16();
        if !status.is_success() {
            let rawErrBody = match readBoundedErrorBody(&mut upstream, &cancelToken).await {
                Ok(b) => b,
                Err(err) => return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err)),
            };
            let secretRefs = [token.as_str()];
            let sanitized = redactAndParseUpstreamError(
                statusCode,
                upstream.headers(),
                &rawErrBody,
                &secretRefs,
            );
            if let Some(choice) = &selection {
                if matches!(statusCode, 401 | 403 | 404) {
                    state.authority.forgetSource(choice, &token).await;
                }
                // 站点会话失败不影响主账号。仅网关明确未受理的过期令牌可以原请求号重试。
                if attempt == 0
                    && statusCode == 401
                    && sanitized.code.as_deref() == Some("source_token_expired")
                    && upstream
                        .headers()
                        .get("x-coda-no-charge")
                        .is_some_and(|v| v == "true")
                {
                    continue;
                }
                return gatewayErrorResponse(
                    statusCode,
                    upstream.headers(),
                    &rawErrBody,
                    &sanitized,
                    &secretRefs,
                );
            }
            if statusCode == 401 {
                match sanitized.code.as_deref() {
                    Some("session_revoked") => {
                        state.authority.handleSessionRevoked(snapshot.epoch).await;
                        return gatewayErrorResponse(
                            statusCode,
                            upstream.headers(),
                            &rawErrBody,
                            &sanitized,
                            &secretRefs,
                        );
                    }
                    Some("missing_api_key" | "invalid_api_key") => {
                        let hash = crate::desktopAccount::migration::sha256Hex(token.as_bytes());
                        let _ = state
                            .authority
                            .invalidateAccessToken(DesktopAudience::CodaGateway, Some(&hash))
                            .await;
                        if attempt == 0 {
                            continue;
                        }
                        return gatewayErrorResponse(
                            statusCode,
                            upstream.headers(),
                            &rawErrBody,
                            &sanitized,
                            &secretRefs,
                        );
                    }
                    _ => {
                        return gatewayErrorResponse(
                            statusCode,
                            upstream.headers(),
                            &rawErrBody,
                            &sanitized,
                            &secretRefs,
                        );
                    }
                }
            }
            if statusCode == 404 && sanitized.code.as_deref() == Some("model_not_found") {
                state.authority.invalidateGatewayModelsCache().await;
            }
            return gatewayErrorResponse(
                statusCode,
                upstream.headers(),
                &rawErrBody,
                &sanitized,
                &secretRefs,
            );
        }

        return handleUpstreamResponse(upstream, vec![token], cancelGuard, Some(Box::new(dest)))
            .await;
    }

    accountErrorResponse(DesktopAccountError::unauthorized(
        "登录凭证已过期，请重新登录",
    ))
}

// ============================================================================
// Offline Custom Provider Model Router (feature = "offlineProviders")
// ============================================================================

#[cfg(feature = "offlineProviders")]
mod magpie;
#[cfg(feature = "offlineProviders")]
pub use magpie::MagpieBridge;

#[cfg(feature = "offlineProviders")]
#[derive(Clone)]
struct CustomModelState {
    store: Arc<OfflineProviderStore>,
    proxyToken: Arc<Zeroizing<String>>,
    client: reqwest::Client,
}

#[cfg(feature = "offlineProviders")]
pub fn customRouter(store: Arc<OfflineProviderStore>, proxyToken: String) -> Router {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .resolve_to_addrs(
            "localhost",
            &[
                std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, 0)),
                std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 0)),
            ],
        )
        .connect_timeout(upstreamConnectTimeout)
        .build()
        .expect("failed to build custom model proxy HTTP client");
    let state = CustomModelState {
        store,
        proxyToken: Arc::new(Zeroizing::new(proxyToken)),
        client,
    };
    Router::new()
        .route(
            "/_control/model/custom/preflight",
            post(handleCustomPreflight),
        )
        .route(
            "/m/custom/{providerId}/{family}/{*tail}",
            post(handleCustomProxy).delete(handleCustomProxy),
        )
        .with_state(state)
}

#[cfg(feature = "offlineProviders")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CustomPreflightInput {
    providerId: String,
    #[serde(default)]
    modelId: Option<String>,
    protocol: ModelProtocol,
    #[serde(default)]
    deviceAccess: Option<String>,
    #[serde(default)]
    bodyLen: Option<usize>,
}

#[cfg(feature = "offlineProviders")]
fn parseDeviceAccess(raw: Option<&str>) -> DeviceAccess {
    match raw.map(str::trim) {
        Some("localOwner") => DeviceAccess::LocalOwner,
        _ => DeviceAccess::Remote,
    }
}

#[cfg(feature = "offlineProviders")]
fn providerErrorResponse(err: OfflineProviderError) -> Response {
    let status = StatusCode::from_u16(err.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    jsonResponse(
        status,
        json!({
            "ok": false,
            "status": status.as_u16(),
            "code": err.code(),
            "message": err.message(),
        }),
    )
}

#[cfg(feature = "offlineProviders")]
fn checkProviderProtocolCompat(
    providerProto: OfflineProviderProtocol,
    family: ModelRouteFamily,
) -> Result<(), OfflineProviderError> {
    match (providerProto, family) {
        (OfflineProviderProtocol::Anthropic, ModelRouteFamily::OpenAi) => Err(
            OfflineProviderError::badRequest("Anthropic 协议供应商不支持 OpenAI 模型路径"),
        ),
        (proto, ModelRouteFamily::Anthropic) if proto != OfflineProviderProtocol::Anthropic => Err(
            OfflineProviderError::badRequest("非 Anthropic 协议供应商不支持 Anthropic 模型路径"),
        ),
        _ => Ok(()),
    }
}

#[cfg(feature = "offlineProviders")]
async fn handleCustomPreflight(
    State(state): State<CustomModelState>,
    mut req: Request,
) -> Response {
    let bridge = req.extensions_mut().remove::<MagpieBridge>();
    let embedded = req
        .extensions_mut()
        .remove::<crate::offlineProviders::EmbeddedTextModel>();
    if !verifyControlAuth(req.headers(), &state.proxyToken) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let body = match to_bytes(req.into_body(), maxControlBodyBytes).await {
        Ok(b) => b,
        Err(_) => return modelErrorResponse(ModelError::TooLarge, "预检请求体超过大小限制"),
    };
    let input: CustomPreflightInput = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => return modelErrorResponse(ModelError::Invalid, "自定义供应商预检参数格式无效"),
    };

    let deviceAccess = parseDeviceAccess(input.deviceAccess.as_deref());
    let plan = ModelCallPlan {
        target: ModelCallTarget::Custom {
            providerId: &input.providerId,
            deviceAccess,
        },
        protocol: input.protocol,
        expectedModelId: input.modelId.as_deref(),
        bodyLen: input.bodyLen.unwrap_or(0),
        bodyModelId: input.modelId.as_deref(),
    };
    if let Err(err) = ModelGateway::preflightCall(&plan) {
        return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err));
    }

    if let Some(bridge) = bridge {
        if let Err(err) = bridge.authorize(
            &input.providerId,
            input.modelId.as_deref(),
            input.protocol,
            embedded.as_ref(),
        ) {
            return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err));
        }
        return jsonResponse(StatusCode::OK, json!({ "ok": true }));
    }
    // Pure local metadata check; never reads OS keychain.
    let record = match state
        .store
        .inspectForPreflight(&input.providerId, embedded.as_ref())
        .await
    {
        Ok(r) => r,
        Err(err) => return providerErrorResponse(err),
    };
    if !record.enabled {
        return providerErrorResponse(OfflineProviderError::forbidden("目标供应商已停用"));
    }
    if let Err(err) = checkProviderProtocolCompat(record.protocol, input.protocol.family()) {
        return providerErrorResponse(err);
    }
    if Url::parse(&record.baseUrl).is_err() {
        return providerErrorResponse(OfflineProviderError::unavailable(
            "PROVIDER_URL_INVALID",
            "服务暂时不可用，请稍后再试",
        ));
    }

    jsonResponse(StatusCode::OK, json!({ "ok": true }))
}

#[cfg(feature = "offlineProviders")]
fn isForbiddenCustomRequestHeader(name: &str) -> bool {
    matches!(
        name,
        "host"
            | "authorization"
            | "x-api-key"
            | "x-goog-api-key"
            | "proxy-authorization"
            | "proxy-authenticate"
            | "proxy-connection"
            | "connection"
            | "keep-alive"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "forwarded"
            | "cookie"
            | "origin"
            | "referer"
            | "content-length"
            | "accept-encoding"
            | "x-coda-vault-proxy-token"
            | "x-coda-relay-secret"
            | deviceAccessHeader
    ) || name.starts_with("x-forwarded-")
        || name.starts_with("x-relay-")
        || name.starts_with("sec-fetch-")
        || name.starts_with("x-coda-provider-")
        || name.starts_with("x-coda-account-")
        || name.starts_with("x-coda-model-")
}

#[cfg(feature = "offlineProviders")]
fn sanitizeCustomRequestHeaders(incoming: &HeaderMap) -> reqwest::header::HeaderMap {
    let mut nominated = Vec::new();
    for value in incoming.get_all(header::CONNECTION) {
        if let Ok(s) = value.to_str() {
            for token in s.split(',') {
                let t = token.trim().to_ascii_lowercase();
                if !t.is_empty() && t != "close" {
                    nominated.push(t);
                }
            }
        }
    }
    let mut out = reqwest::header::HeaderMap::new();
    for (name, value) in incoming.iter() {
        let lower = name.as_str().to_ascii_lowercase();
        if isForbiddenCustomRequestHeader(&lower) || nominated.iter().any(|n| n == &lower) {
            continue;
        }
        let Ok(rName) = reqwest::header::HeaderName::from_bytes(name.as_str().as_bytes()) else {
            continue;
        };
        let Ok(rVal) = reqwest::header::HeaderValue::from_bytes(value.as_bytes()) else {
            continue;
        };
        out.append(rName, rVal);
    }
    out.insert(
        reqwest::header::ACCEPT_ENCODING,
        reqwest::header::HeaderValue::from_static("identity"),
    );
    out
}

#[cfg(feature = "offlineProviders")]
fn parseCustomProxyPath(rawPath: &str) -> Result<(&str, ModelRouteFamily, &str), ModelError> {
    let rest = rawPath
        .strip_prefix("/m/custom/")
        .ok_or(ModelError::Denied)?;
    let (providerId, afterId) = rest.split_once('/').ok_or(ModelError::Denied)?;
    let (rawFamily, rawTail) = afterId.split_once('/').ok_or(ModelError::Denied)?;
    if providerId.is_empty()
        || providerId.contains('%')
        || providerId.contains("..")
        || providerId.contains('\\')
    {
        return Err(ModelError::Invalid);
    }
    let family = match rawFamily {
        "openai" => ModelRouteFamily::OpenAi,
        "anthropic" => ModelRouteFamily::Anthropic,
        _ => return Err(ModelError::Denied),
    };
    Ok((providerId, family, rawTail))
}

#[cfg(feature = "offlineProviders")]
async fn handleCustomProxy(State(state): State<CustomModelState>, mut req: Request) -> Response {
    let bridge = req.extensions_mut().remove::<MagpieBridge>();
    let embedded = req
        .extensions_mut()
        .remove::<crate::offlineProviders::EmbeddedTextModel>();
    if !verifyModelProxyAuth(req.headers(), &state.proxyToken) {
        return StatusCode::FORBIDDEN.into_response();
    }

    let method = req.method().clone();
    if method != Method::POST && method != Method::DELETE {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }

    let rawPath = req.uri().path().to_owned();
    let (providerId, family, rawTail) = match parseCustomProxyPath(&rawPath) {
        Ok(parts) => parts,
        Err(err) => return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err)),
    };
    let (protocol, fileId) = match ModelProtocol::resolve(family, method.as_str(), rawTail) {
        Ok(res) => res,
        Err(err) => return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err)),
    };
    let cleanQuery = match sanitizeQuery(req.uri().query()) {
        Ok(q) => q,
        Err(err) => return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err)),
    };

    let deviceAccess = parseDeviceAccess(
        req.headers()
            .get(deviceAccessHeader)
            .and_then(|v| v.to_str().ok()),
    );
    let expectedModelId = req
        .headers()
        .get(modelIdHeader)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_owned());

    let mut outHeaders = sanitizeCustomRequestHeaders(req.headers());
    let cancelGuard = match registerCancellation(req.headers()) {
        Ok(g) => g,
        Err(err) => return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err)),
    };

    let reqBody = match to_bytes(req.into_body(), maxModelBodyBytes).await {
        Ok(b) => b,
        Err(_) => return modelErrorResponse(ModelError::TooLarge, "请求体超过 32 MiB 大小限制"),
    };

    let bodyModelId = if protocol.requiresJsonModel() {
        extractJsonTopLevelModel(&reqBody)
    } else {
        None
    };

    let plan = ModelCallPlan {
        target: ModelCallTarget::Custom {
            providerId,
            deviceAccess,
        },
        protocol,
        expectedModelId: expectedModelId.as_deref(),
        bodyLen: reqBody.len(),
        bodyModelId: bodyModelId.as_deref(),
    };
    if let Err(err) = ModelGateway::preflightCall(&plan) {
        return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err));
    }

    let (baseUrl, secretBytes) = if let Some(bridge) = bridge {
        if let Err(err) = bridge.authorize(
            providerId,
            expectedModelId.as_deref(),
            protocol,
            embedded.as_ref(),
        ) {
            return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err));
        }
        let Ok(userAgent) = HeaderValue::from_str(&bridge.userAgent) else {
            return modelErrorResponse(ModelError::Invalid, "桥接客户端标识无效");
        };
        outHeaders.insert(header::USER_AGENT, userAgent);
        (
            bridge.v1BaseUrl,
            Some(Zeroizing::new(bridge.apiKey.as_bytes().to_vec())),
        )
    } else {
        let (record, secretBytes) = match state
            .store
            .resolveForProxy(providerId, embedded.as_ref())
            .await
        {
            Ok(pair) => pair,
            Err(err) => return providerErrorResponse(err),
        };
        if !record.enabled {
            return providerErrorResponse(OfflineProviderError::forbidden("目标供应商已停用"));
        }
        if let Err(err) = checkProviderProtocolCompat(record.protocol, family) {
            return providerErrorResponse(err);
        }
        (record.baseUrl, secretBytes)
    };

    let upstreamPath = match protocol.upstreamPath(fileId.as_deref()) {
        Ok(p) => p,
        Err(err) => return modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err)),
    };
    let base = match family {
        ModelRouteFamily::OpenAi => match toOpenAiV1BaseUrl(&baseUrl) {
            Ok(b) => b,
            Err(err) => return providerErrorResponse(err),
        },
        ModelRouteFamily::Anthropic => format!("{}/v1", stripTrailingV1(&baseUrl)),
    };
    let targetStr = match cleanQuery {
        Some(ref q) => format!("{base}/{upstreamPath}?{q}"),
        None => format!("{base}/{upstreamPath}"),
    };
    let expectedOrigin = match Url::parse(&baseUrl) {
        Ok(u) => u.origin().ascii_serialization(),
        Err(_) => {
            return providerErrorResponse(OfflineProviderError::unavailable(
                "PROVIDER_URL_INVALID",
                "服务暂时不可用，请稍后再试",
            ));
        }
    };
    let targetUrl = match Url::parse(&targetStr) {
        Ok(u)
            if (u.scheme() == "http" || u.scheme() == "https")
                && u.origin().ascii_serialization() == expectedOrigin
                && u.username().is_empty()
                && u.password().is_none()
                && u.fragment().is_none() =>
        {
            u
        }
        _ => {
            return providerErrorResponse(OfflineProviderError::badRequest("代理目标地址校验失败"));
        }
    };

    if family == ModelRouteFamily::Anthropic && !outHeaders.contains_key("anthropic-version") {
        outHeaders.insert(
            reqwest::header::HeaderName::from_static("anthropic-version"),
            reqwest::header::HeaderValue::from_static("2023-06-01"),
        );
    }

    let mut secrets: Vec<Zeroizing<String>> = Vec::new();
    if let Some(ref keyBytes) = secretBytes
        && !keyBytes.is_empty()
    {
        let Ok(keyStr) = std::str::from_utf8(keyBytes) else {
            return providerErrorResponse(OfflineProviderError::unavailable(
                "CREDENTIAL_INVALID",
                "服务暂时不可用，请稍后再试",
            ));
        };
        if keyStr.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
            return providerErrorResponse(OfflineProviderError::badRequest(
                "供应商凭据包含非法字符",
            ));
        }
        let (name, val) = match crate::offlineProviders::providerAuthHeader(
            matches!(family, ModelRouteFamily::Anthropic),
            keyStr,
        ) {
            Ok(pair) => pair,
            Err(_) => {
                return providerErrorResponse(OfflineProviderError::badRequest(
                    "供应商凭据格式无效",
                ));
            }
        };
        outHeaders.insert(name, val);
        secrets.push(Zeroizing::new(keyStr.to_owned()));
    }

    let rMethod = match method {
        Method::POST => reqwest::Method::POST,
        Method::DELETE => reqwest::Method::DELETE,
        _ => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
    };
    let mut builder = state.client.request(rMethod, targetUrl).headers(outHeaders);
    if !reqBody.is_empty() {
        builder = builder.body(reqBody);
    }

    let cancelToken = cancelGuard.token();
    let upstream = match tokio::select! {
        biased;
        _ = cancelToken.cancelled() => {
            return modelErrorResponse(ModelError::Cancelled, "请求已取消");
        }
        res = timeout(modelStreamIdleTimeout, builder.send()) => res,
    } {
        Ok(Ok(resp)) => resp,
        Ok(Err(_)) | Err(_) => {
            return providerErrorResponse(OfflineProviderError::unavailable(
                "UPSTREAM_UNAVAILABLE",
                "服务暂时不可用，请稍后再试",
            ));
        }
    };

    handleUpstreamResponse(upstream, secrets, cancelGuard, None).await
}
