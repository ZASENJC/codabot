//! In-process credentialed gateway proxy (`/a/gateway/*`) and the shared helpers behind the
//! relay LAN/cloud requests of `DesktopAccountAuthority`. Authenticated with a per-caller 256-bit
//! `x-coda-vault-proxy-token`; never exposes plaintext tokens.
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    DesktopAccountAuthority, DesktopAccountError, DesktopAccountSnapshot, DesktopAudience,
    migration::sha256Hex,
    oidcAuthority::connectOrigin,
    sameAccountSnapshot, serviceUnavailableMessage,
};
use crate::oidc::Tenant;
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use bytes::Bytes;
use hyper::body::Frame;
use memchr::memmem;
use rustls::client::danger::ServerCertVerifier;
use serde_json::{Value, json};
use std::{
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::timeout,
};
use url::Url;
use zeroize::Zeroizing;

const proxyTokenHeader: &str = "x-coda-vault-proxy-token";
const accountProxyErrorHeader: &str = "x-coda-account-proxy-error";
const providerProxyErrorHeader: &str = "x-coda-provider-proxy-error";
const accountTenantHeader: &str = "x-coda-account-tenant";
const accountEpochHeader: &str = "x-coda-account-epoch";

const maxProxyBodyBytes: usize = 64 * 1024 * 1024;
const maxReplayableBodyBytes: usize = 256 * 1024;
const maxTailBytes: usize = 4096;
const gatewayStreamIdleTimeout: Duration = Duration::from_secs(300);

#[derive(Clone)]
struct AccountProxyState {
    authority: Arc<DesktopAccountAuthority>,
    proxyToken: Arc<Zeroizing<String>>,
}

/// Build the in-process credentialed model routes (`/a/gateway/*` and the online model proxy).
/// Callers reach it only through `gateway::callLocal`; it is never bound to a listener.
pub fn router(authority: Arc<DesktopAccountAuthority>, proxyToken: Arc<Zeroizing<String>>) -> Router {
    let modelRoutes =
        crate::modelProxy::onlineRouter(Arc::clone(&authority), proxyToken.as_str().to_owned());
    let state = AccountProxyState {
        authority,
        proxyToken,
    };
    Router::new()
        .route("/a/gateway/{mode}/{*tail}", any(handleGatewayProxy))
        .with_state(state)
        .merge(modelRoutes)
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

fn verifyGatewayProxyAuth(headers: &HeaderMap, expected: &str) -> bool {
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
    if let Some(googKey) = headers.get("x-goog-api-key").and_then(|v| v.to_str().ok())
        && tokenMatches(expected, googKey)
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

fn errorResponse(err: DesktopAccountError) -> Response {
    let status = StatusCode::from_u16(err.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    let mut payload = json!({
        "ok": false,
        "status": status.as_u16(),
        "code": err.code(),
        "message": err.message(),
    });
    if err.upstreamTerminal() {
        payload["upstreamTerminal"] = Value::Bool(true);
    }
    let mut response = jsonResponse(status, payload);
    response.headers_mut().insert(
        HeaderName::from_static(accountProxyErrorHeader),
        HeaderValue::from_static("1"),
    );
    response
}

// ============================================================================
// Trusted Credentialed Proxy Handlers: /a/*
// ============================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum GatewayAuthMode {
    Bearer,
    Anthropic,
    Gemini,
}

impl GatewayAuthMode {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "bearer" => Some(Self::Bearer),
            "anthropic" => Some(Self::Anthropic),
            "gemini" => Some(Self::Gemini),
            _ => None,
        }
    }
}

fn parseAccountGuards(
    headers: &HeaderMap,
) -> Result<(Option<Tenant>, Option<u64>), DesktopAccountError> {
    let requiredTenant = match headers.get(accountTenantHeader) {
        None => None,
        Some(raw) => {
            let s = raw
                .to_str()
                .map_err(|_| DesktopAccountError::badRequest("账号租户头无效"))?
                .trim();
            if s.is_empty() {
                None
            } else {
                let parsed = match s {
                    "coda" => Tenant::Coda,
                    "siteA" => Tenant::SiteA,
                    "siteB" => Tenant::SiteB,
                    _ => return Err(DesktopAccountError::badRequest("账号租户参数无效")),
                };
                Some(parsed)
            }
        }
    };
    let expectedEpoch = match headers.get(accountEpochHeader) {
        None => None,
        Some(raw) => {
            let s = raw
                .to_str()
                .map_err(|_| DesktopAccountError::badRequest("账号代次头无效"))?
                .trim();
            if s.is_empty() {
                None
            } else {
                let n = s
                    .parse::<u64>()
                    .map_err(|_| DesktopAccountError::badRequest("账号代次参数无效"))?;
                Some(n)
            }
        }
    };
    Ok((requiredTenant, expectedEpoch))
}

async fn handleGatewayProxy(State(state): State<AccountProxyState>, req: Request) -> Response {
    if !verifyGatewayProxyAuth(req.headers(), &state.proxyToken) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let method = req.method().clone();
    if !matches!(
        method,
        Method::GET | Method::POST | Method::PUT | Method::PATCH | Method::DELETE | Method::HEAD
    ) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }

    let (rawMode, rawTail) = match extractTwoPartTail(req.uri().path(), "/a/gateway/") {
        Ok(parts) => parts,
        Err(err) => return errorResponse(err),
    };
    let Some(mode) = GatewayAuthMode::parse(&rawMode) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let tail = match validateRelativeTail(rawTail) {
        Ok(t) => t,
        Err(err) => return errorResponse(err),
    };
    let cleanQuery = match sanitizeQuery(req.uri().query()) {
        Ok(q) => q,
        Err(err) => return errorResponse(err),
    };
    let (requiredTenant, expectedEpoch) = match parseAccountGuards(req.headers()) {
        Ok(v) => v,
        Err(err) => return errorResponse(err),
    };

    let (token, snapshot, _) = match state
        .authority
        .internalAccessToken(DesktopAudience::CodaGateway, requiredTenant)
        .await
    {
        Ok(v) => v,
        Err(err) => return errorResponse(err),
    };
    if let Some(expEpoch) = expectedEpoch
        && snapshot.epoch != expEpoch
    {
        return errorResponse(DesktopAccountError::conflict("登录账号已变化，请重新操作"));
    }

    let baseOrigin = state.authority.gatewayOrigin();
    let targetUrl = match buildLockedTargetUrl(baseOrigin, &tail, cleanQuery.as_deref()) {
        Ok(u) => u,
        Err(err) => return errorResponse(err),
    };

    let mut outHeaders = sanitizeUpstreamRequestHeaders(req.headers(), false);
    if mode == GatewayAuthMode::Anthropic && !outHeaders.contains_key("anthropic-version") {
        outHeaders.insert(
            reqwest::header::HeaderName::from_static("anthropic-version"),
            reqwest::header::HeaderValue::from_static("2023-06-01"),
        );
    }
    if let Err(err) = injectGatewayCredential(&mut outHeaders, mode, &token) {
        return errorResponse(err);
    }

    let reqBody = match to_bytes(req.into_body(), maxProxyBodyBytes).await {
        Ok(b) => b,
        Err(_) => return errorResponse(DesktopAccountError::badRequest("请求体超过大小限制")),
    };

    forwardViaReqwest(
        &targetUrl,
        &method,
        outHeaders,
        reqBody,
        token,
        gatewayStreamIdleTimeout,
    )
    .await
}

// ============================================================================
// Pinned LAN TLS Verification & Request Execution (aligned with lanTls.ts)
// ============================================================================

fn validateLanOrigin(raw: &str) -> Result<(String, u16, String), DesktopAccountError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(DesktopAccountError::badRequest("局域网接力地址无效"));
    }
    let url =
        Url::parse(trimmed).map_err(|_| DesktopAccountError::badRequest("局域网接力地址无效"))?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(DesktopAccountError::badRequest(
            "局域网直连仅允许 HTTPS 协议",
        ));
    }
    let port = url
        .port()
        .filter(|&p| p >= 1)
        .ok_or_else(|| DesktopAccountError::badRequest("局域网直连端口无效"))?;
    let host = url
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| DesktopAccountError::badRequest("局域网接力主机无效"))?
        .to_owned();
    Ok((host, port, url.origin().ascii_serialization()))
}

// ============================================================================
// Common Proxy Helpers (Path/Query Validation, Header Sanitization, Echo Filter)
// ============================================================================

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

fn validateRawPathSegment(rawSegment: &str) -> Result<String, DesktopAccountError> {
    if rawSegment.is_empty()
        || rawSegment == "."
        || rawSegment == ".."
        || rawSegment
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || b == b'/' || b == b'\\' || b == b'@' || b == b'#')
    {
        return Err(DesktopAccountError::badRequest("代理目标路径不允许穿越"));
    }
    let firstDecoded = percentDecodeOnce(rawSegment)
        .ok_or_else(|| DesktopAccountError::badRequest("代理目标路径编码无效"))?;
    let mut current = rawSegment.to_owned();
    for _ in 0..3 {
        let decoded = percentDecodeOnce(&current)
            .ok_or_else(|| DesktopAccountError::badRequest("代理目标路径编码无效"))?;
        if decoded.is_empty()
            || decoded == "."
            || decoded == ".."
            || decoded.contains('/')
            || decoded.contains('\\')
            || decoded.contains('@')
            || decoded.contains('#')
            || decoded.bytes().any(|b| b < 0x20 || b == 0x7f)
        {
            return Err(DesktopAccountError::badRequest("代理目标路径不允许穿越"));
        }
        if decoded == current {
            break;
        }
        current = decoded;
    }
    Ok(firstDecoded)
}

fn extractTwoPartTail<'a>(
    rawPath: &'a str,
    prefix: &str,
) -> Result<(String, &'a str), DesktopAccountError> {
    let rest = rawPath
        .strip_prefix(prefix)
        .ok_or_else(|| DesktopAccountError::badRequest("代理目标路径无效"))?;
    let (rawFirst, rawTail) = rest
        .split_once('/')
        .ok_or_else(|| DesktopAccountError::badRequest("代理目标路径无效"))?;
    let first = validateRawPathSegment(rawFirst)?;
    Ok((first, rawTail))
}

fn validateRelativeTail(rawTail: &str) -> Result<String, DesktopAccountError> {
    let tail = rawTail.trim_start_matches('/');
    if tail.is_empty() || tail.len() > maxTailBytes {
        return Err(DesktopAccountError::badRequest("代理目标路径无效"));
    }
    if tail
        .bytes()
        .any(|b| b < 0x20 || b == 0x7f || b == b'\\' || b == b'@' || b == b'#')
        || tail.contains("://")
    {
        return Err(DesktopAccountError::badRequest("代理目标路径包含非法字符"));
    }
    for segment in tail.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(DesktopAccountError::badRequest("代理目标路径不允许穿越"));
        }
        let mut current = segment.to_owned();
        for _ in 0..3 {
            let decoded = percentDecodeOnce(&current)
                .ok_or_else(|| DesktopAccountError::badRequest("代理目标路径编码无效"))?;
            if decoded == "."
                || decoded == ".."
                || decoded.contains('/')
                || decoded.contains('\\')
                || decoded.contains('@')
                || decoded.contains('#')
                || decoded.bytes().any(|b| b < 0x20 || b == 0x7f)
            {
                return Err(DesktopAccountError::badRequest("代理目标路径不允许穿越"));
            }
            if decoded == current {
                break;
            }
            current = decoded;
        }
    }
    Ok(tail.to_owned())
}

fn sanitizeQuery(rawQuery: Option<&str>) -> Result<Option<String>, DesktopAccountError> {
    let Some(query) = rawQuery else {
        return Ok(None);
    };
    if query.is_empty() {
        return Ok(None);
    }
    if query.len() > maxTailBytes
        || query
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || b == b'#' || b == b'\\')
    {
        return Err(DesktopAccountError::badRequest("查询参数无效"));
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

fn buildLockedTargetUrl(
    baseOrigin: &str,
    tail: &str,
    cleanQuery: Option<&str>,
) -> Result<Url, DesktopAccountError> {
    let targetStr = match cleanQuery {
        Some(q) => format!("{baseOrigin}/{tail}?{q}"),
        None => format!("{baseOrigin}/{tail}"),
    };
    let expectedOrigin = Url::parse(baseOrigin)
        .map_err(|_| DesktopAccountError::unavailable("ORIGIN_INVALID", serviceUnavailableMessage))?
        .origin()
        .ascii_serialization();
    let targetUrl = Url::parse(&targetStr)
        .map_err(|_| DesktopAccountError::badRequest("代理目标地址校验失败"))?;
    if (targetUrl.scheme() == "https" || targetUrl.scheme() == "http")
        && targetUrl.origin().ascii_serialization() == expectedOrigin
        && targetUrl.username().is_empty()
        && targetUrl.password().is_none()
        && targetUrl.fragment().is_none()
    {
        Ok(targetUrl)
    } else {
        Err(DesktopAccountError::badRequest("代理目标地址校验失败"))
    }
}

fn isForbiddenUpstreamRequestHeader(name: &str, keepRelayHeaders: bool) -> bool {
    if keepRelayHeaders
        && (name == "x-coda-relay-device"
            || name == "x-coda-app-version"
            || name.starts_with("x-coda-client-"))
    {
        return false;
    }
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
    ) || name.starts_with("x-forwarded-")
        || name.starts_with("x-relay-")
        || name.starts_with("sec-fetch-")
        || name.starts_with("x-coda-provider-")
        || name.starts_with("x-coda-account-")
}

fn isHopOrErrorResponseHeader(name: &str) -> bool {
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
            | accountProxyErrorHeader
            | providerProxyErrorHeader
    )
}

fn collectNominatedConnectionHeaders(incoming: &HeaderMap) -> Vec<String> {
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
    nominated
}

fn sanitizeUpstreamRequestHeaders(
    incoming: &HeaderMap,
    keepRelayHeaders: bool,
) -> reqwest::header::HeaderMap {
    let nominated = collectNominatedConnectionHeaders(incoming);
    let mut out = reqwest::header::HeaderMap::new();
    for (name, value) in incoming.iter() {
        let lower = name.as_str().to_ascii_lowercase();
        if isForbiddenUpstreamRequestHeader(&lower, keepRelayHeaders)
            || nominated.iter().any(|n| n == &lower)
        {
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

fn sanitizeHyperRequestHeaders(incoming: &HeaderMap) -> HeaderMap {
    let nominated = collectNominatedConnectionHeaders(incoming);
    let mut out = HeaderMap::new();
    for (name, value) in incoming.iter() {
        let lower = name.as_str().to_ascii_lowercase();
        if isForbiddenUpstreamRequestHeader(&lower, true) || nominated.iter().any(|n| n == &lower) {
            continue;
        }
        out.append(name.clone(), value.clone());
    }
    out.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    out
}

fn injectBearer(
    headers: &mut reqwest::header::HeaderMap,
    token: &Zeroizing<String>,
) -> Result<(), DesktopAccountError> {
    let bearer = Zeroizing::new(format!("Bearer {}", token.as_str()));
    let val = reqwest::header::HeaderValue::from_str(&bearer).map_err(|_| {
        DesktopAccountError::unavailable("CREDENTIAL_INVALID", serviceUnavailableMessage)
    })?;
    headers.insert(reqwest::header::AUTHORIZATION, val);
    Ok(())
}

fn injectGatewayCredential(
    headers: &mut reqwest::header::HeaderMap,
    mode: GatewayAuthMode,
    token: &Zeroizing<String>,
) -> Result<(), DesktopAccountError> {
    match mode {
        GatewayAuthMode::Bearer => injectBearer(headers, token),
        GatewayAuthMode::Anthropic => {
            let val = reqwest::header::HeaderValue::from_str(token.as_str()).map_err(|_| {
                DesktopAccountError::unavailable("CREDENTIAL_INVALID", serviceUnavailableMessage)
            })?;
            headers.insert(reqwest::header::HeaderName::from_static("x-api-key"), val);
            Ok(())
        }
        GatewayAuthMode::Gemini => {
            let val = reqwest::header::HeaderValue::from_str(token.as_str()).map_err(|_| {
                DesktopAccountError::unavailable("CREDENTIAL_INVALID", serviceUnavailableMessage)
            })?;
            headers.insert(
                reqwest::header::HeaderName::from_static("x-goog-api-key"),
                val,
            );
            Ok(())
        }
    }
}

fn toReqwestMethod(method: &Method) -> Option<reqwest::Method> {
    reqwest::Method::from_bytes(method.as_str().as_bytes()).ok()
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

async fn forwardViaReqwest(
    targetUrl: &Url,
    method: &Method,
    outHeaders: reqwest::header::HeaderMap,
    reqBody: Bytes,
    token: Zeroizing<String>,
    idleTimeout: Duration,
) -> Response {
    let dest = match connectOrigin(targetUrl).await {
        Ok(d) => d,
        Err(err) => return errorResponse(err),
    };
    let Some(rMethod) = toReqwestMethod(method) else {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    };
    let mut builder = dest
        .client
        .request(rMethod, targetUrl.clone())
        .headers(outHeaders);
    if !reqBody.is_empty() {
        builder = builder.body(reqBody);
    }
    let upstream = match timeout(idleTimeout, builder.send()).await {
        Ok(Ok(resp)) => resp,
        Ok(Err(_)) | Err(_) => {
            return errorResponse(DesktopAccountError::unavailable(
                "UPSTREAM_UNAVAILABLE",
                serviceUnavailableMessage,
            ));
        }
    };
    streamReqwestResponse(upstream, token, idleTimeout)
}

fn streamReqwestResponse(
    mut upstream: reqwest::Response,
    token: Zeroizing<String>,
    idleTimeout: Duration,
) -> Response {
    let status = upstream.status();
    if status.is_redirection() {
        return errorResponse(DesktopAccountError::badGateway("上游返回重定向，已拒绝"));
    }

    let tokenBytes = token.as_bytes();
    if !tokenBytes.is_empty() {
        for (_, val) in upstream.headers().iter() {
            if memmem::find(val.as_bytes(), tokenBytes).is_some() {
                return errorResponse(DesktopAccountError::badGateway(
                    "上游响应包含敏感凭据，已拦截",
                ));
            }
        }
    }

    let mut respHeaders = HeaderMap::new();
    for (name, val) in upstream.headers().iter() {
        let lower = name.as_str().to_ascii_lowercase();
        if isHopOrErrorResponseHeader(&lower) {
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
    tokio::spawn(async move {
        let holdbackLen = token.len().saturating_sub(1);
        let mut tail: Vec<u8> = Vec::with_capacity(holdbackLen);

        loop {
            let chunk = match timeout(idleTimeout, upstream.chunk()).await {
                Ok(Ok(Some(bytes))) => bytes,
                Ok(Ok(None)) => {
                    if !tail.is_empty() {
                        if !token.is_empty() && memmem::find(&tail, token.as_bytes()).is_some() {
                            let _ = tx
                                .send(Err(io::Error::other("credential echo detected")))
                                .await;
                            return;
                        }
                        let _ = tx.send(Ok(Bytes::from(tail))).await;
                    }
                    return;
                }
                Ok(Err(_)) | Err(_) => {
                    let _ = tx
                        .send(Err(io::Error::other("upstream stream failed")))
                        .await;
                    return;
                }
            };
            if chunk.is_empty() {
                continue;
            }
            if !token.is_empty() {
                let mut combined = Vec::with_capacity(tail.len() + chunk.len());
                combined.extend_from_slice(&tail);
                combined.extend_from_slice(&chunk);
                if memmem::find(&combined, token.as_bytes()).is_some() {
                    let _ = tx
                        .send(Err(io::Error::other("credential echo detected")))
                        .await;
                    return;
                }
                if combined.len() > holdbackLen {
                    let emitEnd = combined.len() - holdbackLen;
                    let emit = Bytes::copy_from_slice(&combined[..emitEnd]);
                    tail.clear();
                    tail.extend_from_slice(&combined[emitEnd..]);
                    if tx.send(Ok(emit)).await.is_err() {
                        return;
                    }
                } else {
                    tail = combined;
                }
            } else if tx.send(Ok(chunk)).await.is_err() {
                return;
            }
        }
    });

    let mut response = Response::new(Body::new(ReceiverBody { rx }));
    *response.status_mut() =
        StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    *response.headers_mut() = respHeaders;
    response
}

// ============================================================================
// Direct In-Process Relay Client Helpers (no loopback proxy hop, no token leak)
// ============================================================================

pub struct RelayUpstreamResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Body,
    pub baseOrigin: String,
    /// 为真表示本次调用内部已执行过一次 401 令牌刷新重放，调用方不得再次重放同一请求。
    pub didRetry: bool,
}

#[derive(Debug, Clone)]
pub struct RelayTransportError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub accountInvalid: bool,
    pub beforeRequestSent: bool,
}

impl RelayTransportError {
    fn fromAccount(err: DesktopAccountError) -> Self {
        let accountInvalid = matches!(err.status(), 401 | 403 | 409);
        Self {
            status: err.status(),
            code: err.code(),
            message: err.message().to_owned(),
            accountInvalid,
            beforeRequestSent: true,
        }
    }

    fn fromTls(err: crate::lanTls::client::ClientTlsError) -> Self {
        Self {
            status: err.status,
            code: err.code,
            message: err.message,
            accountInvalid: false,
            beforeRequestSent: err.beforeRequestSent,
        }
    }
}

fn formatHostHeader(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    match url.port() {
        Some(port) => Some(format!("{host}:{port}")),
        None => Some(host.to_owned()),
    }
}

fn prepareRelayHeaders(
    incoming: &HeaderMap,
    targetUrl: &Url,
    targetOrigin: &str,
    token: &Zeroizing<String>,
    body: &crate::lanTls::client::ProxyRequestBody,
    method: &Method,
) -> Result<HeaderMap, RelayTransportError> {
    let mut headers = sanitizeHyperRequestHeaders(incoming);
    if let Ok(originVal) = HeaderValue::from_str(targetOrigin) {
        headers.insert(header::ORIGIN, originVal);
    }
    if let Ok(refererVal) = HeaderValue::from_str(&format!("{targetOrigin}/")) {
        headers.insert(header::REFERER, refererVal);
    }
    let hostStr = formatHostHeader(targetUrl).ok_or_else(|| RelayTransportError {
        status: 400,
        code: "INVALID_TARGET",
        message: "目标地址无效".to_owned(),
        accountInvalid: false,
        beforeRequestSent: true,
    })?;
    let hostVal = HeaderValue::from_str(&hostStr).map_err(|_| RelayTransportError {
        status: 400,
        code: "INVALID_TARGET",
        message: "目标地址无效".to_owned(),
        accountInvalid: false,
        beforeRequestSent: true,
    })?;
    headers.insert(header::HOST, hostVal);

    let bearer = Zeroizing::new(format!("Bearer {}", token.as_str()));
    let authVal = HeaderValue::from_str(&bearer).map_err(|_| RelayTransportError {
        status: 503,
        code: "CREDENTIAL_INVALID",
        message: serviceUnavailableMessage.to_owned(),
        accountInvalid: false,
        beforeRequestSent: true,
    })?;
    headers.insert(header::AUTHORIZATION, authVal);

    match body.bufferedLen() {
        Some(len) if len > 0 || matches!(*method, Method::POST | Method::PUT | Method::PATCH) => {
            if let Ok(lenVal) = HeaderValue::from_str(&len.to_string()) {
                headers.insert(header::CONTENT_LENGTH, lenVal);
            }
        }
        Some(_) => {}
        None => {
            if !incoming.contains_key(header::TRANSFER_ENCODING)
                && let Some(rawLen) = incoming
                    .get(header::CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                && let Ok(lenVal) = HeaderValue::from_str(rawLen)
            {
                headers.insert(header::CONTENT_LENGTH, lenVal);
            }
        }
    }
    Ok(headers)
}

impl DesktopAccountAuthority {
    /// Probe a same-account peer's LAN HTTPS relay endpoint (`/api/cloud/relay/ping`)
    /// with pinned certificate verification and internal workbench bearer token injection.
    pub async fn probeRelayLan(
        &self,
        origin: &str,
        deviceId: &str,
        certificatePem: &str,
        expectedSnapshot: &DesktopAccountSnapshot,
        clientHeaders: &HeaderMap,
        probeTimeout: Duration,
    ) -> Result<Value, RelayTransportError> {
        let (_, _, normalizedOrigin) =
            validateLanOrigin(origin).map_err(RelayTransportError::fromAccount)?;
        let normalizedDeviceId = deviceId.trim().to_ascii_lowercase();
        if uuid::Uuid::parse_str(&normalizedDeviceId).is_err() {
            return Err(RelayTransportError::fromAccount(
                DesktopAccountError::badRequest("局域网接力设备标识无效"),
            ));
        }
        let expectedServerName = format!("{normalizedDeviceId}.coda.local");
        let parsedCert =
            crate::lanTls::cert::parseAndVerifyLanCertPem(certificatePem, &expectedServerName, None)
                .map_err(|err| {
                    RelayTransportError::fromAccount(DesktopAccountError::badRequest(err.message()))
                })?;

        self.assertAccountSnapshot(expectedSnapshot)
            .await
            .map_err(RelayTransportError::fromAccount)?;
        let (token, snapshot, _) = self
            .internalAccessToken(
                DesktopAudience::CodaWorkbench,
                Some(expectedSnapshot.tenant),
            )
            .await
            .map_err(RelayTransportError::fromAccount)?;
        if !sameAccountSnapshot(&snapshot, expectedSnapshot) {
            return Err(RelayTransportError::fromAccount(
                DesktopAccountError::conflict("登录账号已变化，请重新操作"),
            ));
        }

        let targetUrl = Url::parse(&normalizedOrigin).map_err(|_| {
            RelayTransportError::fromAccount(DesktopAccountError::badRequest("局域网接力地址无效"))
        })?;
        let mut reqHeaders = clientHeaders.clone();
        reqHeaders.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        if let Ok(devVal) = HeaderValue::from_str(&normalizedDeviceId) {
            reqHeaders.insert(HeaderName::from_static("x-coda-relay-device"), devVal);
        }
        let body = crate::lanTls::client::ProxyRequestBody::Buffered(Bytes::new());
        let headers = prepareRelayHeaders(
            &reqHeaders,
            &targetUrl,
            &normalizedOrigin,
            &token,
            &body,
            &Method::GET,
        )?;

        let upstream = crate::lanTls::client::sendHttpsRequest(
            &targetUrl,
            crate::lanTls::client::OutboundTlsTarget::Pinned {
                certDer: parsedCert.der,
                expectedSha256: parsedCert.sha256,
                serverName: expectedServerName,
            },
            &Method::GET,
            "/api/cloud/relay/ping",
            headers,
            body,
            probeTimeout,
            probeTimeout,
        )
        .await
        .map_err(RelayTransportError::fromTls)?;

        let status = upstream.status();
        if status == StatusCode::UNAUTHORIZED {
            let hash = sha256Hex(token.as_bytes());
            let _ = self
                .invalidateAccessToken(DesktopAudience::CodaWorkbench, Some(&hash))
                .await;
        }
        if !status.is_success() {
            return Err(RelayTransportError {
                status: status.as_u16(),
                code: "LAN_PROBE_REJECTED",
                message: format!("局域网探测返回状态 {}", status.as_u16()),
                accountInvalid: false,
                beforeRequestSent: false,
            });
        }
        let bytes = crate::lanTls::client::readHyperBodyLimited(
            upstream.into_body(),
            64 * 1024,
            probeTimeout,
        )
        .await
        .map_err(RelayTransportError::fromTls)?;
        serde_json::from_slice::<Value>(&bytes).map_err(|_| RelayTransportError {
            status: 502,
            code: "LAN_PROBE_INVALID",
            message: "局域网探测响应无效".to_owned(),
            accountInvalid: false,
            beforeRequestSent: false,
        })
    }

    /// Forward an HTTP request directly to a same-account peer over pinned LAN HTTPS,
    /// injecting the workbench bearer token strictly inside Rust memory.
    #[allow(clippy::too_many_arguments)]
    pub async fn sendRelayLanRequest(
        &self,
        origin: &str,
        deviceId: &str,
        certificatePem: &str,
        expectedSnapshot: &DesktopAccountSnapshot,
        method: &Method,
        pathAndQuery: &str,
        incomingHeaders: &HeaderMap,
        body: crate::lanTls::client::ProxyRequestBody,
        connectTimeout: Duration,
        headerTimeout: Duration,
    ) -> Result<RelayUpstreamResponse, RelayTransportError> {
        let (_, _, normalizedOrigin) =
            validateLanOrigin(origin).map_err(RelayTransportError::fromAccount)?;
        let normalizedDeviceId = deviceId.trim().to_ascii_lowercase();
        if uuid::Uuid::parse_str(&normalizedDeviceId).is_err() {
            return Err(RelayTransportError::fromAccount(
                DesktopAccountError::badRequest("局域网接力设备标识无效"),
            ));
        }
        let expectedServerName = format!("{normalizedDeviceId}.coda.local");
        let parsedCert =
            crate::lanTls::cert::parseAndVerifyLanCertPem(certificatePem, &expectedServerName, None)
                .map_err(|err| {
                    RelayTransportError::fromAccount(DesktopAccountError::badRequest(err.message()))
                })?;

        self.assertAccountSnapshot(expectedSnapshot)
            .await
            .map_err(RelayTransportError::fromAccount)?;
        let (token, snapshot, _) = self
            .internalAccessToken(
                DesktopAudience::CodaWorkbench,
                Some(expectedSnapshot.tenant),
            )
            .await
            .map_err(RelayTransportError::fromAccount)?;
        if !sameAccountSnapshot(&snapshot, expectedSnapshot) {
            return Err(RelayTransportError::fromAccount(
                DesktopAccountError::conflict("登录账号已变化，请重新操作"),
            ));
        }

        let targetUrl = Url::parse(&normalizedOrigin).map_err(|_| {
            RelayTransportError::fromAccount(DesktopAccountError::badRequest("局域网接力地址无效"))
        })?;
        let headers = prepareRelayHeaders(
            incomingHeaders,
            &targetUrl,
            &normalizedOrigin,
            &token,
            &body,
            method,
        )?;
        let upstream = crate::lanTls::client::sendHttpsRequest(
            &targetUrl,
            crate::lanTls::client::OutboundTlsTarget::Pinned {
                certDer: parsedCert.der,
                expectedSha256: parsedCert.sha256,
                serverName: expectedServerName,
            },
            method,
            pathAndQuery,
            headers,
            body,
            connectTimeout,
            headerTimeout,
        )
        .await
        .map_err(RelayTransportError::fromTls)?;

        if upstream.status() == StatusCode::UNAUTHORIZED {
            let hash = sha256Hex(token.as_bytes());
            let _ = self
                .invalidateAccessToken(DesktopAudience::CodaWorkbench, Some(&hash))
                .await;
        }

        let idleTimeout = crate::lanTls::client::responseIdleTimeout(upstream.headers());
        let (status, respHeaders, respBody) =
            crate::lanTls::client::streamFilteredIncoming(upstream, Some(token), idleTimeout)
                .map_err(RelayTransportError::fromTls)?;
        Ok(RelayUpstreamResponse {
            status,
            headers: respHeaders,
            body: respBody,
            baseOrigin: normalizedOrigin,
            didRetry: false,
        })
    }

    /// Forward an HTTP request through the SSO-configured cloud Relay worker (`workerOrigin`),
    /// with locked-origin SSRF protection, optional 401 single retry for replayable bodies, and streaming SSE.
    #[allow(clippy::too_many_arguments)]
    pub async fn sendRelayCloudRequest(
        &self,
        method: &Method,
        pathAndQuery: &str,
        incomingHeaders: &HeaderMap,
        mut body: crate::lanTls::client::ProxyRequestBody,
        expectedSnapshot: &DesktopAccountSnapshot,
        caVerifier: Arc<dyn ServerCertVerifier>,
        headerTimeout: Duration,
        allowAuthRetry: bool,
    ) -> Result<RelayUpstreamResponse, RelayTransportError> {
        let relayOrigin = self
            .relayOrigin()
            .await
            .map_err(RelayTransportError::fromAccount)?;
        let targetUrl = Url::parse(&relayOrigin).map_err(|_| {
            RelayTransportError::fromAccount(DesktopAccountError::unavailable(
                "ORIGIN_INVALID",
                serviceUnavailableMessage,
            ))
        })?;
        let isLoopback = super::oidcAuthority::isLoopbackUrl(&targetUrl);
        let allowDevLoopback = cfg!(debug_assertions) && super::oidcAuthority::isNonProduction();
        if isLoopback && !allowDevLoopback {
            return Err(RelayTransportError::fromAccount(
                DesktopAccountError::unavailable("FORBIDDEN_ORIGIN", serviceUnavailableMessage),
            ));
        }

        self.assertAccountSnapshot(expectedSnapshot)
            .await
            .map_err(RelayTransportError::fromAccount)?;
        let (mut token, initialSnap, _) = self
            .internalAccessToken(
                DesktopAudience::CodaWorkbench,
                Some(expectedSnapshot.tenant),
            )
            .await
            .map_err(RelayTransportError::fromAccount)?;
        if !sameAccountSnapshot(&initialSnap, expectedSnapshot) {
            return Err(RelayTransportError::fromAccount(
                DesktopAccountError::conflict("登录账号已变化，请重新操作"),
            ));
        }

        let canRetry = allowAuthRetry
            && body
                .bufferedLen()
                .is_some_and(|len| len <= maxReplayableBodyBytes);

        for attempt in 0..2 {
            let attemptBody = if attempt == 0 && canRetry {
                body.tryClone().unwrap_or_else(|| {
                    std::mem::replace(
                        &mut body,
                        crate::lanTls::client::ProxyRequestBody::Buffered(Bytes::new()),
                    )
                })
            } else {
                std::mem::replace(
                    &mut body,
                    crate::lanTls::client::ProxyRequestBody::Buffered(Bytes::new()),
                )
            };
            let headers = prepareRelayHeaders(
                incomingHeaders,
                &targetUrl,
                &relayOrigin,
                &token,
                &attemptBody,
                method,
            )?;

            let upstream = if isLoopback && targetUrl.scheme() == "http" {
                crate::lanTls::client::sendLoopbackHttpRequest(
                    &targetUrl,
                    method,
                    pathAndQuery,
                    headers,
                    attemptBody,
                    Duration::from_secs(10),
                    headerTimeout,
                )
                .await
            } else {
                crate::lanTls::client::sendHttpsRequest(
                    &targetUrl,
                    crate::lanTls::client::OutboundTlsTarget::SystemCa {
                        caVerifier: Arc::clone(&caVerifier),
                    },
                    method,
                    pathAndQuery,
                    headers,
                    attemptBody,
                    Duration::from_secs(10),
                    headerTimeout,
                )
                .await
            }
            .map_err(RelayTransportError::fromTls)?;

            if upstream.status() == StatusCode::UNAUTHORIZED && attempt == 0 && canRetry {
                let hash = sha256Hex(token.as_bytes());
                let _ = self
                    .invalidateAccessToken(DesktopAudience::CodaWorkbench, Some(&hash))
                    .await;
                let (freshToken, freshSnap, _) = self
                    .internalAccessToken(
                        DesktopAudience::CodaWorkbench,
                        Some(expectedSnapshot.tenant),
                    )
                    .await
                    .map_err(RelayTransportError::fromAccount)?;
                if !sameAccountSnapshot(&freshSnap, expectedSnapshot) {
                    return Err(RelayTransportError::fromAccount(
                        DesktopAccountError::conflict("登录账号已变化，请重新操作"),
                    ));
                }
                token = freshToken;
                continue;
            }

            let idleTimeout = crate::lanTls::client::responseIdleTimeout(upstream.headers());
            let (status, respHeaders, respBody) =
                crate::lanTls::client::streamFilteredIncoming(upstream, Some(token), idleTimeout)
                    .map_err(RelayTransportError::fromTls)?;
            return Ok(RelayUpstreamResponse {
                status,
                headers: respHeaders,
                body: respBody,
                baseOrigin: relayOrigin,
                didRetry: attempt > 0,
            });
        }

        Err(RelayTransportError {
            status: 503,
            code: "UPSTREAM_UNAVAILABLE",
            message: serviceUnavailableMessage.to_owned(),
            accountInvalid: false,
            beforeRequestSent: false,
        })
    }
}
