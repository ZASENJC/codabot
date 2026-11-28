//! Loopback-only credentialed HTTP proxy and control plane for offline custom providers.
//! Authenticated with a per-launch 256-bit random token handed to the trusted Bun sidecar
//! over the private boot channel; never exposes plaintext API keys to callers.
#![allow(non_snake_case, non_upper_case_globals)]

use crate::offlineProviders::{
    OfflineProviderError, OfflineProviderProtocol, OfflineProviderStore, SaveOfflineProviderInput,
    stripTrailingV1, toOpenAiV1BaseUrl,
};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{any, get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::Bytes;
use hyper::{body::Frame, server::conn::http1};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use memchr::memmem;
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use serde_json::json;
use std::{
    io,
    net::Ipv4Addr,
    path::PathBuf,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot},
    task::JoinSet,
};
use url::Url;
use zeroize::Zeroizing;

const proxyTokenHeader: &str = "x-coda-vault-proxy-token";
const proxyErrorHeader: &str = "x-coda-provider-proxy-error";
const maxControlBodyBytes: usize = 8 * 1024 * 1024;
const maxRemoveBodyBytes: usize = 64 * 1024;
const maxProxyBodyBytes: usize = 64 * 1024 * 1024;
const maxTailBytes: usize = 4096;
const upstreamConnectTimeout: Duration = Duration::from_secs(30);
const upstreamStreamIdleTimeout: Duration = Duration::from_secs(180);

pub struct ProxyConfig {
    pub dataDir: PathBuf,
    pub isolatedProfile: bool,
}

#[derive(Clone)]
struct ProxyState {
    store: Arc<OfflineProviderStore>,
    proxyToken: Arc<Zeroizing<String>>,
    client: reqwest::Client,
}

pub struct OfflineProviderProxy {
    port: u16,
    token: Zeroizing<String>,
    profile: String,
    shutdownTx: Option<oneshot::Sender<()>>,
    serverTask: Option<tokio::task::JoinHandle<()>>,
}

impl OfflineProviderProxy {
    pub async fn start(config: ProxyConfig) -> Result<Self, OfflineProviderError> {
        Self::startWithExtensions(config, |_, router| router).await
    }

    /// Start the loopback proxy server and allow mounting additional control/proxy routes
    /// (such as `desktopAccount` and `relayAgent`) onto the same `127.0.0.1:0` Axum `Router`,
    /// sharing the same per-launch 256-bit `x-coda-vault-proxy-token` and server lifecycle.
    pub async fn startWithExtensions<F>(
        config: ProxyConfig,
        extend: F,
    ) -> Result<Self, OfflineProviderError>
    where
        F: FnOnce(Arc<Zeroizing<String>>, Router) -> Router,
    {
        let store = OfflineProviderStore::open(&config.dataDir, config.isolatedProfile)?;
        Self::startWithStore(store, extend).await
    }

    /// Same as `startWithExtensions`, but serves the host's single process-wide store so native
    /// turns and every Bun generation read and write one vault state. Each call still mints a
    /// fresh per-generation proxy token; the store never hands plaintext keys to callers.
    pub async fn startWithStore<F>(
        store: Arc<OfflineProviderStore>,
        extend: F,
    ) -> Result<Self, OfflineProviderError>
    where
        F: FnOnce(Arc<Zeroizing<String>>, Router) -> Router,
    {
        let profile = store.profile().to_owned();
        let mut tokenBytes = [0u8; 32];
        SystemRandom::new().fill(&mut tokenBytes).map_err(|_| {
            OfflineProviderError::unavailable("RNG_FAILED", "服务暂时不可用，请稍后再试")
        })?;
        let token = Zeroizing::new(URL_SAFE_NO_PAD.encode(tokenBytes));
        let sharedToken = Arc::new(token.clone());

        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(upstreamConnectTimeout)
            .build()
            .map_err(|_| {
                OfflineProviderError::unavailable("HTTP_CLIENT_INIT", "服务暂时不可用，请稍后再试")
            })?;

        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| {
                OfflineProviderError::unavailable("PROXY_BIND_FAILED", "服务暂时不可用，请稍后再试")
            })?;
        let port = listener
            .local_addr()
            .map_err(|_| {
                OfflineProviderError::unavailable("PROXY_BIND_FAILED", "服务暂时不可用，请稍后再试")
            })?
            .port();

        let customModelRouter =
            crate::modelProxy::customRouter(Arc::clone(&store), sharedToken.as_str().to_owned());
        let cancelModelRouter = crate::modelProxy::cancelRouter(sharedToken.as_str().to_owned());
        let state = ProxyState {
            store,
            proxyToken: Arc::clone(&sharedToken),
            client,
        };

        let baseRouter = Router::new()
            .route("/_control/providers", get(handleList))
            .route("/_control/providers/save", post(handleSave))
            .route("/_control/providers/remove", post(handleRemove))
            .route("/p/{id}/{mode}/{*tail}", any(handleProxy))
            .with_state(state)
            .merge(customModelRouter)
            .merge(cancelModelRouter);
        let app = extend(sharedToken, baseRouter);

        let (shutdownTx, mut shutdownRx) = oneshot::channel::<()>();
        let serverTask = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    _ = &mut shutdownRx => break,
                    Some(_) = connections.join_next(), if !connections.is_empty() => {},
                    next = listener.accept() => {
                        let (stream, peer) = match next {
                            Ok(pair) => pair,
                            Err(err) if err.kind() == io::ErrorKind::ConnectionAborted => continue,
                            Err(_) => break,
                        };
                        if peer.ip() != Ipv4Addr::LOCALHOST {
                            continue;
                        }
                        let service = TowerToHyperService::new(app.clone());
                        connections.spawn(async move {
                            let _ = http1::Builder::new()
                                .timer(TokioTimer::new())
                                .serve_connection(TokioIo::new(stream), service)
                                .await;
                        });
                    }
                }
            }
            drop(listener);
            connections.shutdown().await;
        });

        Ok(Self {
            port,
            token,
            profile,
            shutdownTx: Some(shutdownTx),
            serverTask: Some(serverTask),
        })
    }

    pub fn baseUrl(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn proxyToken(&self) -> &str {
        &self.token
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdownTx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.serverTask.take() {
            let _ = task.await;
        }
    }
}

impl Drop for OfflineProviderProxy {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdownTx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.serverTask.take() {
            task.abort();
        }
    }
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

fn verifyProxyAuth(headers: &HeaderMap, expected: &str) -> bool {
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

fn jsonResponse(status: StatusCode, value: serde_json::Value) -> Response {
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

fn errorResponse(err: OfflineProviderError) -> Response {
    let status = StatusCode::from_u16(err.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    let mut response = jsonResponse(
        status,
        json!({
            "ok": false,
            "status": status.as_u16(),
            "code": err.code(),
            "message": err.message(),
        }),
    );
    response.headers_mut().insert(
        HeaderName::from_static(proxyErrorHeader),
        HeaderValue::from_static("1"),
    );
    response
}

async fn handleList(State(state): State<ProxyState>, headers: HeaderMap) -> Response {
    if !verifyControlAuth(&headers, &state.proxyToken) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match state.store.list().await {
        Ok(list) => jsonResponse(StatusCode::OK, json!({ "ok": true, "value": list })),
        Err(err) => errorResponse(err),
    }
}

async fn handleSave(State(state): State<ProxyState>, req: Request) -> Response {
    if !verifyControlAuth(req.headers(), &state.proxyToken) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let body = match to_bytes(req.into_body(), maxControlBodyBytes).await {
        Ok(b) => b,
        Err(_) => {
            return errorResponse(OfflineProviderError::badRequest("请求体过大或无法读取"));
        }
    };
    let input: SaveOfflineProviderInput = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return errorResponse(OfflineProviderError::badRequest("供应商配置参数格式无效"));
        }
    };
    match state.store.save(input).await {
        Ok(saved) => jsonResponse(StatusCode::OK, json!({ "ok": true, "value": saved })),
        Err(err) => errorResponse(err),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoveInput {
    id: String,
}

async fn handleRemove(State(state): State<ProxyState>, req: Request) -> Response {
    if !verifyControlAuth(req.headers(), &state.proxyToken) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let body = match to_bytes(req.into_body(), maxRemoveBodyBytes).await {
        Ok(b) => b,
        Err(_) => {
            return errorResponse(OfflineProviderError::badRequest("请求体过大或无法读取"));
        }
    };
    let input: RemoveInput = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return errorResponse(OfflineProviderError::badRequest("供应商参数格式无效"));
        }
    };
    match state.store.remove(&input.id).await {
        Ok(removed) => jsonResponse(
            StatusCode::OK,
            json!({ "ok": true, "value": { "removed": removed } }),
        ),
        Err(err) => errorResponse(err),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProxyMode {
    OpenAiV1,
    Base,
    Media,
    Anthropic,
}

impl ProxyMode {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "openai-v1" => Some(Self::OpenAiV1),
            "base" => Some(Self::Base),
            "media" => Some(Self::Media),
            "anthropic" => Some(Self::Anthropic),
            _ => None,
        }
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

fn validateRelativeTail(rawTail: &str) -> Result<String, OfflineProviderError> {
    let tail = rawTail.trim_start_matches('/');
    if tail.is_empty() || tail.len() > maxTailBytes {
        return Err(OfflineProviderError::badRequest("代理目标路径无效"));
    }
    if tail
        .bytes()
        .any(|b| b < 0x20 || b == 0x7f || b == b'\\' || b == b'@' || b == b'#')
        || tail.contains("://")
    {
        return Err(OfflineProviderError::badRequest("代理目标路径包含非法字符"));
    }
    for segment in tail.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(OfflineProviderError::badRequest("代理目标路径不允许穿越"));
        }
        // Reject encoded slashes, backslashes, NUL, or dot-segments even under multi-encoding.
        let mut current = segment.to_owned();
        for _ in 0..3 {
            let decoded = percentDecodeOnce(&current)
                .ok_or_else(|| OfflineProviderError::badRequest("代理目标路径编码无效"))?;
            if decoded == "."
                || decoded == ".."
                || decoded.contains('/')
                || decoded.contains('\\')
                || decoded.contains('@')
                || decoded.contains('#')
                || decoded.bytes().any(|b| b < 0x20 || b == 0x7f)
            {
                return Err(OfflineProviderError::badRequest("代理目标路径不允许穿越"));
            }
            if decoded == current {
                break;
            }
            current = decoded;
        }
    }
    Ok(tail.to_owned())
}

fn sanitizeQuery(rawQuery: Option<&str>) -> Result<Option<String>, OfflineProviderError> {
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
        return Err(OfflineProviderError::badRequest("查询参数无效"));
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

fn isForbiddenUpstreamRequestHeader(name: &str) -> bool {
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
    ) || name.starts_with("x-forwarded-")
        || name.starts_with("x-relay-")
        || name.starts_with("sec-fetch-")
        || name.starts_with("x-coda-provider-")
}

fn isHopResponseHeader(name: &str) -> bool {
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
    )
}

fn sanitizeUpstreamRequestHeaders(
    incoming: &HeaderMap,
) -> Result<reqwest::header::HeaderMap, OfflineProviderError> {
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
        if isForbiddenUpstreamRequestHeader(&lower) || nominated.iter().any(|n| n == &lower) {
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
    // Force identity encoding so streaming credential-echo detection inspects plain bytes.
    out.insert(
        reqwest::header::ACCEPT_ENCODING,
        reqwest::header::HeaderValue::from_static("identity"),
    );
    Ok(out)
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

fn validateRawPathSegment(rawSegment: &str) -> Result<String, OfflineProviderError> {
    if rawSegment.is_empty()
        || rawSegment == "."
        || rawSegment == ".."
        || rawSegment
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || b == b'/' || b == b'\\' || b == b'@' || b == b'#')
    {
        return Err(OfflineProviderError::badRequest("代理目标路径不允许穿越"));
    }
    let firstDecoded = percentDecodeOnce(rawSegment)
        .ok_or_else(|| OfflineProviderError::badRequest("代理目标路径编码无效"))?;
    let mut current = rawSegment.to_owned();
    for _ in 0..3 {
        let decoded = percentDecodeOnce(&current)
            .ok_or_else(|| OfflineProviderError::badRequest("代理目标路径编码无效"))?;
        if decoded.is_empty()
            || decoded == "."
            || decoded == ".."
            || decoded.contains('/')
            || decoded.contains('\\')
            || decoded.contains('@')
            || decoded.contains('#')
            || decoded.bytes().any(|b| b < 0x20 || b == 0x7f)
        {
            return Err(OfflineProviderError::badRequest("代理目标路径不允许穿越"));
        }
        if decoded == current {
            break;
        }
        current = decoded;
    }
    Ok(firstDecoded)
}

fn extractRawProxyPath(rawPath: &str) -> Result<(String, &str, &str), OfflineProviderError> {
    let rest = rawPath
        .strip_prefix("/p/")
        .ok_or_else(|| OfflineProviderError::badRequest("代理目标路径无效"))?;
    let (rawProviderId, afterId) = rest
        .split_once('/')
        .ok_or_else(|| OfflineProviderError::badRequest("代理目标路径无效"))?;
    let (rawMode, rawTail) = afterId
        .split_once('/')
        .ok_or_else(|| OfflineProviderError::badRequest("代理目标路径无效"))?;
    let providerId = validateRawPathSegment(rawProviderId)?;
    let _ = validateRawPathSegment(rawMode)?;
    Ok((providerId, rawMode, rawTail))
}

async fn handleProxy(State(state): State<ProxyState>, req: Request) -> Response {
    if !verifyProxyAuth(req.headers(), &state.proxyToken) {
        return StatusCode::FORBIDDEN.into_response();
    }

    let method = req.method().clone();
    if method != Method::GET && method != Method::POST && method != Method::DELETE {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }

    let (providerId, rawMode, rawTail) = match extractRawProxyPath(req.uri().path()) {
        Ok(parts) => parts,
        Err(err) => return errorResponse(err),
    };

    let Some(mode) = ProxyMode::parse(rawMode) else {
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

    let (record, secret) = match state.store.resolveForProxy(&providerId, None).await {
        Ok(pair) => pair,
        Err(err) => return errorResponse(err),
    };

    match (record.protocol, mode) {
        (OfflineProviderProtocol::Anthropic, ProxyMode::Media) => {
            return errorResponse(OfflineProviderError::badRequest(
                "Anthropic 协议供应商不支持媒体接口",
            ));
        }
        (OfflineProviderProtocol::Anthropic, ProxyMode::OpenAiV1 | ProxyMode::Base) => {
            return errorResponse(OfflineProviderError::badRequest(
                "Anthropic 协议供应商不支持 OpenAI 代理模式",
            ));
        }
        (protocol, ProxyMode::Anthropic) if protocol != OfflineProviderProtocol::Anthropic => {
            return errorResponse(OfflineProviderError::badRequest(
                "非 Anthropic 协议供应商不支持 Anthropic 代理模式",
            ));
        }
        _ => {}
    }

    // Disabled providers may only be queried for model listing (matching providers.ts).
    if !record.enabled {
        let isModelList = method == Method::GET
            && cleanQuery.is_none()
            && (tail == "models" || tail == "v1/models");
        if !isModelList {
            return errorResponse(OfflineProviderError::forbidden("目标供应商已停用"));
        }
    }

    let base = match mode {
        ProxyMode::OpenAiV1 => match toOpenAiV1BaseUrl(&record.baseUrl) {
            Ok(b) => b,
            Err(err) => return errorResponse(err),
        },
        ProxyMode::Base => record.baseUrl.clone(),
        ProxyMode::Media | ProxyMode::Anthropic => stripTrailingV1(&record.baseUrl),
    };

    let targetStr = match cleanQuery {
        Some(ref q) => format!("{base}/{tail}?{q}"),
        None => format!("{base}/{tail}"),
    };
    let expectedOrigin = match Url::parse(&record.baseUrl) {
        Ok(u) => u.origin().ascii_serialization(),
        Err(_) => {
            return errorResponse(OfflineProviderError::unavailable(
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
        _ => return errorResponse(OfflineProviderError::badRequest("代理目标地址校验失败")),
    };

    let mut outHeaders = match sanitizeUpstreamRequestHeaders(req.headers()) {
        Ok(h) => h,
        Err(err) => return errorResponse(err),
    };

    if mode == ProxyMode::Anthropic && !outHeaders.contains_key("anthropic-version") {
        outHeaders.insert(
            reqwest::header::HeaderName::from_static("anthropic-version"),
            reqwest::header::HeaderValue::from_static("2023-06-01"),
        );
    }

    if let Some(ref keyBytes) = secret {
        let Ok(keyStr) = std::str::from_utf8(keyBytes) else {
            return errorResponse(OfflineProviderError::unavailable(
                "CREDENTIAL_INVALID",
                "服务暂时不可用，请稍后再试",
            ));
        };
        if keyStr.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
            return errorResponse(OfflineProviderError::badRequest("供应商凭据包含非法字符"));
        }
        match mode {
            ProxyMode::Anthropic => {
                let Ok(val) = reqwest::header::HeaderValue::from_str(keyStr) else {
                    return errorResponse(OfflineProviderError::badRequest("供应商凭据格式无效"));
                };
                outHeaders.insert(reqwest::header::HeaderName::from_static("x-api-key"), val);
            }
            ProxyMode::OpenAiV1 | ProxyMode::Base | ProxyMode::Media => {
                let bearer = Zeroizing::new(format!("Bearer {keyStr}"));
                let Ok(val) = reqwest::header::HeaderValue::from_str(&bearer) else {
                    return errorResponse(OfflineProviderError::badRequest("供应商凭据格式无效"));
                };
                outHeaders.insert(reqwest::header::AUTHORIZATION, val);
            }
        }
    }

    let reqBody = match to_bytes(req.into_body(), maxProxyBodyBytes).await {
        Ok(b) => b,
        Err(_) => return errorResponse(OfflineProviderError::badRequest("请求体超过大小限制")),
    };

    let rMethod = match method {
        Method::GET => reqwest::Method::GET,
        Method::POST => reqwest::Method::POST,
        Method::DELETE => reqwest::Method::DELETE,
        _ => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
    };

    let mut builder = state.client.request(rMethod, targetUrl).headers(outHeaders);
    if !reqBody.is_empty() {
        builder = builder.body(reqBody);
    }

    let mut upstream = match tokio::time::timeout(upstreamStreamIdleTimeout, builder.send()).await {
        Ok(Ok(resp)) => resp,
        Ok(Err(_)) | Err(_) => {
            return errorResponse(OfflineProviderError::unavailable(
                "UPSTREAM_UNAVAILABLE",
                "服务暂时不可用，请稍后再试",
            ));
        }
    };

    let status = upstream.status();
    if status.is_redirection() {
        return errorResponse(OfflineProviderError::badGateway("上游返回重定向，已拒绝"));
    }

    // Reject if any upstream response header echoes the plaintext API key.
    if let Some(ref keyBytes) = secret
        && !keyBytes.is_empty()
    {
        for (_, val) in upstream.headers().iter() {
            if memmem::find(val.as_bytes(), keyBytes).is_some() {
                return errorResponse(OfflineProviderError::badGateway(
                    "上游响应包含敏感凭据，已拦截",
                ));
            }
        }
    }

    let mut respHeaders = HeaderMap::new();
    for (name, val) in upstream.headers().iter() {
        let lower = name.as_str().to_ascii_lowercase();
        // Strip hop-by-hop headers and the proxy-owned error marker so upstream cannot forge proxy 503s.
        if isHopResponseHeader(&lower) || lower == proxyErrorHeader {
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
        let needle = secret.filter(|s| !s.is_empty());
        let holdbackLen = needle
            .as_ref()
            .map(|s| s.len().saturating_sub(1))
            .unwrap_or(0);
        let mut tail: Vec<u8> = Vec::with_capacity(holdbackLen);

        loop {
            let chunkRes = tokio::time::timeout(upstreamStreamIdleTimeout, upstream.chunk()).await;
            let chunk = match chunkRes {
                Ok(Ok(Some(bytes))) => bytes,
                Ok(Ok(None)) => {
                    if !tail.is_empty() {
                        if let Some(ref s) = needle
                            && memmem::find(&tail, s).is_some()
                        {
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
            if let Some(ref s) = needle {
                let mut combined = Vec::with_capacity(tail.len() + chunk.len());
                combined.extend_from_slice(&tail);
                combined.extend_from_slice(&chunk);
                if memmem::find(&combined, s).is_some() {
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
