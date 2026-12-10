//! iOS thin-client local loopback adapter for same-account cloud Relay.
//!
//! Serves static UI assets exclusively from the app bundle and forwards only
//! allowlisted Coda data APIs over a trusted `RelayTransport` (designed to wrap
//! `coda_core::oidc::WorkbenchTarget` without exposing plaintext tokens to JS
//! or writing plaintext credential files).
#![allow(non_snake_case, non_upper_case_globals)]

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use futures_core::Stream;
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fmt,
    future::Future,
    io,
    net::Ipv4Addr,
    path::{Component, Path, PathBuf},
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    task::{Context, Poll},
};
use tokio::{net::TcpListener, sync::Mutex as AsyncMutex, task::JoinSet};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const cookieName: &str = "codaIos";
const maxPathBytes: usize = 4096;
const maxControlBodyBytes: usize = 8 * 1024;
const maxForwardBodyBytes: usize = 64 * 1024 * 1024;
const maxControlResponseBytes: usize = 512 * 1024;
const maxHeaderNameBytes: usize = 64;
const maxHeaderValueBytes: usize = 4096;
const strictCsp: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self'; font-src 'self' data:; frame-ancestors 'none'; object-src 'none'; base-uri 'self'";
const unavailableText: &str = "服务暂时不可用，请稍后再试";

/// Allowed HTTP methods for trusted cloud Relay calls (mirrors `coda_core::oidc::WorkbenchMethod`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayMethod {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
}

impl RelayMethod {
    fn fromHttp(method: &Method) -> Option<Self> {
        match *method {
            Method::GET => Some(Self::Get),
            Method::HEAD => Some(Self::Head),
            Method::POST => Some(Self::Post),
            Method::PUT => Some(Self::Put),
            Method::PATCH => Some(Self::Patch),
            Method::DELETE => Some(Self::Delete),
            _ => None,
        }
    }

    pub fn isWrite(self) -> bool {
        matches!(self, Self::Post | Self::Put | Self::Patch | Self::Delete)
    }
}

/// Outbound request handed to `RelayTransport`.
/// Bearer tokens and Relay `Origin` are injected solely inside trusted Rust (`WorkbenchTarget`).
#[derive(Clone, Debug)]
pub struct RelayRequest {
    pub method: RelayMethod,
    pub pathAndQuery: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

/// Response status and filtered headers returned by `RelayTransport`.
#[derive(Clone, Debug)]
pub struct RelayResponseHead {
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

impl RelayResponseHead {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

pub type RelayFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Streaming body returned by `RelayTransport` (wraps `WorkbenchResponse::nextChunk`).
pub trait RelayBodyStream: Send {
    fn nextChunk(&mut self) -> RelayFuture<'_, Result<Option<Bytes>, RelayError>>;
}

/// Empty body stream for responses without payload (e.g. HEAD or 204).
pub struct EmptyRelayBody;

impl RelayBodyStream for EmptyRelayBody {
    fn nextChunk(&mut self) -> RelayFuture<'_, Result<Option<Bytes>, RelayError>> {
        Box::pin(async { Ok(None) })
    }
}

/// Full upstream response from `RelayTransport`.
pub struct RelayResponse {
    pub head: RelayResponseHead,
    pub body: Box<dyn RelayBodyStream>,
}

/// Non-sensitive login channel metadata discovered from SSO `GET /api/meta`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelaySiteView {
    pub id: String,
    pub label: String,
    pub available: bool,
}

/// Non-sensitive account snapshot returned by trusted auth state (never contains tokens).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayAccountView {
    pub signedIn: bool,
    pub tenant: Option<String>,
    pub subject: Option<String>,
    pub relayOrigin: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub displayName: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub keychainUnavailable: bool,
    #[serde(default)]
    pub sites: Vec<RelaySiteView>,
}

/// Non-sensitive OIDC authorization start response handed to the UI / native SFSafariViewController.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayStartLoginView {
    pub authorizeUrl: String,
    pub expiresAt: u64,
}

/// Non-sensitive user profile returned after OIDC login completes (never contains tokens).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayUserView {
    pub tenant: String,
    pub subject: String,
    pub username: Option<String>,
    pub displayName: Option<String>,
    pub email: Option<String>,
}

/// OIDC login polling state aligned with `/api/desktop/account/poll`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum RelayPollLoginView {
    Pending {
        #[serde(rename = "expiresAt")]
        expiresAt: u64,
    },
    Authenticated {
        tenant: String,
        user: RelayUserView,
        #[serde(skip_serializing_if = "Option::is_none")]
        completed: Option<bool>,
    },
    Failed {
        code: String,
        message: String,
    },
    Cancelled,
    Expired,
}

/// Non-sensitive logout confirmation returned by `/api/desktop/account/logout`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayLogoutView {
    pub upstreamSignedOut: bool,
}

/// Transport and adapter errors mapped onto C4 status codes without leaking internal details.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelayError {
    /// Local access token missing/expired or Relay gateway rejected credentials before forwarding.
    Unauthenticated,
    /// Action or target is forbidden by policy or tenant/account isolation.
    Forbidden,
    /// State conflict such as attempting to start login while another account is signed in.
    Conflict(&'static str),
    /// Target computer is offline or cloud relay is disabled.
    Offline,
    /// Request path, method, header, or body is invalid.
    Invalid(&'static str),
    /// Request body exceeds the 64 MiB limit.
    PayloadTooLarge,
    /// Upstream timed out (indeterminate outcome: never auto-replay).
    Timeout,
    /// Upstream unreachable or protocol error (indeterminate outcome: never auto-replay).
    Unavailable,
    /// Request cancelled due to disconnect, device switch, account switch, or shutdown.
    Cancelled,
}

impl fmt::Display for RelayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unauthenticated => f.write_str("登录状态已失效，请重新登录"),
            Self::Forbidden => f.write_str("当前操作不被允许"),
            Self::Conflict(msg) => f.write_str(msg),
            Self::Offline => f.write_str("这台电脑当前不在线或未开启接力"),
            Self::Invalid(msg) => f.write_str(msg),
            Self::PayloadTooLarge => f.write_str("请求体过大"),
            Self::Timeout => f.write_str(unavailableText),
            Self::Unavailable => f.write_str(unavailableText),
            Self::Cancelled => f.write_str("请求已取消"),
        }
    }
}

impl std::error::Error for RelayError {}

/// Optional trusted Rust authentication controller for `/api/desktop/account/{start,poll,cancel,logout}`.
pub trait RelayAuthHandler: Send + Sync {
    fn startLogin(
        &self,
        tenantHint: Option<String>,
    ) -> RelayFuture<'_, Result<RelayStartLoginView, RelayError>>;

    fn pollLogin(&self) -> RelayFuture<'_, Result<RelayPollLoginView, RelayError>>;

    fn cancelLogin(&self) -> RelayFuture<'_, ()>;

    fn logout(&self) -> RelayFuture<'_, Result<RelayLogoutView, RelayError>>;
}

/// Trusted Rust transport abstraction backed by `coda_core::oidc::OidcClient` + `WorkbenchTarget`.
/// Implementations must inject `aud=codaWorkbench` Bearer tokens and exact Relay `Origin` internally,
/// never persist tokens to plaintext files, and never automatically retry indeterminate writes.
pub trait RelayTransport: Send + Sync {
    /// Reads current non-sensitive account state.
    fn accountStatus(&self) -> RelayFuture<'_, Result<RelayAccountView, RelayError>>;

    /// Calls a Relay control endpoint such as `GET /__relay/devices` or `POST /__relay/toggle`.
    fn sendControl(
        &self,
        request: RelayRequest,
        cancel: CancellationToken,
    ) -> RelayFuture<'_, Result<RelayResponse, RelayError>>;

    /// Calls the Relay App data channel for `deviceId` (adds `x-coda-relay-device: <deviceId>`).
    fn sendDevice(
        &self,
        deviceId: &str,
        request: RelayRequest,
        cancel: CancellationToken,
    ) -> RelayFuture<'_, Result<RelayResponse, RelayError>>;

    /// Serialized refresh invoked only on explicit pre-forward authentication expiry.
    /// Returns `Ok(true)` when a fresh `codaWorkbench` token for the same account was acquired.
    fn refreshIfExpired(&self) -> RelayFuture<'_, Result<bool, RelayError>>;
}

/// Currently selected remote computer for this thin-client session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectedDevice {
    pub deviceId: String,
    pub name: Option<String>,
}

struct SessionState {
    generation: u64,
    bootstrapToken: String,
    bootstrapConsumed: AtomicBool,
    sessionCookie: String,
    sessionCancel: CancellationToken,
    selectedDevice: Option<SelectedDevice>,
    manualDisconnect: bool,
}

impl SessionState {
    fn new(generation: u64) -> Self {
        Self {
            generation,
            bootstrapToken: Uuid::new_v4().simple().to_string(),
            bootstrapConsumed: AtomicBool::new(false),
            sessionCookie: Uuid::new_v4().simple().to_string(),
            sessionCancel: CancellationToken::new(),
            selectedDevice: None,
            manualDisconnect: false,
        }
    }
}

struct AdapterInner {
    port: u16,
    publicHost: String,
    publicOrigin: String,
    bundleRoot: PathBuf,
    transport: Arc<dyn RelayTransport>,
    auth: Option<Arc<dyn RelayAuthHandler>>,
    state: Mutex<SessionState>,
    refreshLock: AsyncMutex<()>,
    refreshEpoch: AtomicU64,
}

/// Thread-safe handle owned by the trusted mobile shell to manage session/account/device lifecycle.
#[derive(Clone)]
pub struct RelayHandle {
    inner: Arc<AdapterInner>,
}

impl RelayHandle {
    pub fn port(&self) -> u16 {
        self.inner.port
    }

    pub fn origin(&self) -> &str {
        &self.inner.publicOrigin
    }

    /// One-time loopback bootstrap URL for the trusted shell to load in WKWebView.
    pub fn bootstrapUrl(&self) -> String {
        let state = lockState(&self.inner.state);
        format!(
            "{}/?token={}",
            self.inner.publicOrigin, state.bootstrapToken
        )
    }

    pub fn generation(&self) -> u64 {
        lockState(&self.inner.state).generation
    }

    pub fn selectedDevice(&self) -> Option<SelectedDevice> {
        lockState(&self.inner.state).selectedDevice.clone()
    }

    /// Selects a validated device UUID and cancels in-flight streams bound to any previous device.
    pub fn selectDevice(
        &self,
        deviceId: &str,
        name: Option<String>,
    ) -> Result<SelectedDevice, RelayError> {
        let normalized = validateDeviceUuid(deviceId)?;
        let sanitizedName = sanitizeDeviceName(name);
        let selected = SelectedDevice {
            deviceId: normalized,
            name: sanitizedName,
        };
        let mut state = lockState(&self.inner.state);
        let changed = state
            .selectedDevice
            .as_ref()
            .is_some_and(|current| current.deviceId != selected.deviceId);
        if changed {
            state.sessionCancel.cancel();
            state.sessionCancel = CancellationToken::new();
        }
        state.selectedDevice = Some(selected.clone());
        state.manualDisconnect = false;
        Ok(selected)
    }

    /// Clears the active device selection and cancels in-flight device requests.
    pub fn disconnect(&self, manual: bool) {
        let mut state = lockState(&self.inner.state);
        state.selectedDevice = None;
        state.manualDisconnect = manual;
        state.sessionCancel.cancel();
        state.sessionCancel = CancellationToken::new();
    }

    /// Cancels all in-flight requests, clears device selection, rotates session cookie + bootstrap
    /// token, and advances generation. Call on account switch or logout so stale pages cannot act.
    pub fn resetSession(&self) -> String {
        let mut state = lockState(&self.inner.state);
        state.sessionCancel.cancel();
        let nextGeneration = state.generation.saturating_add(1);
        *state = SessionState::new(nextGeneration);
        format!(
            "{}/?token={}",
            self.inner.publicOrigin, state.bootstrapToken
        )
    }
}

/// Bound local loopback HTTP/1.1 adapter for the iOS thin client.
pub struct RelayAdapter {
    listener: TcpListener,
    inner: Arc<AdapterInner>,
}

impl RelayAdapter {
    /// Binds `127.0.0.1:0` and validates `bundleDir` as an existing directory of bundled UI assets.
    pub async fn bind(bundleDir: PathBuf, transport: Arc<dyn RelayTransport>) -> io::Result<Self> {
        Self::bindInternal(bundleDir, transport, None).await
    }

    /// Binds `127.0.0.1:0` with an optional trusted `RelayAuthHandler` for `/api/desktop/account/*`.
    pub async fn bindWithAuth(
        bundleDir: PathBuf,
        transport: Arc<dyn RelayTransport>,
        auth: Arc<dyn RelayAuthHandler>,
    ) -> io::Result<Self> {
        Self::bindInternal(bundleDir, transport, Some(auth)).await
    }

    async fn bindInternal(
        bundleDir: PathBuf,
        transport: Arc<dyn RelayTransport>,
        auth: Option<Arc<dyn RelayAuthHandler>>,
    ) -> io::Result<Self> {
        let bundleRoot = tokio::fs::canonicalize(&bundleDir).await?;
        let metadata = tokio::fs::metadata(&bundleRoot).await?;
        if !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "內建靜態資源目錄無效",
            ));
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let publicHost = format!("127.0.0.1:{port}");
        let publicOrigin = format!("http://{publicHost}");
        let inner = Arc::new(AdapterInner {
            port,
            publicHost,
            publicOrigin,
            bundleRoot,
            transport,
            auth,
            state: Mutex::new(SessionState::new(1)),
            refreshLock: AsyncMutex::new(()),
            refreshEpoch: AtomicU64::new(0),
        });
        Ok(Self { listener, inner })
    }

    pub fn port(&self) -> u16 {
        self.inner.port
    }

    pub fn handle(&self) -> RelayHandle {
        RelayHandle {
            inner: Arc::clone(&self.inner),
        }
    }

    /// Serves loopback connections until `shutdown` resolves, then aborts active streams/connections.
    pub async fn serve(self, shutdown: impl Future<Output = ()>) -> io::Result<()> {
        let app = Router::new()
            .fallback(handleRequest)
            .with_state(Arc::clone(&self.inner));
        let mut connections = JoinSet::new();
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                biased;
                _ = &mut shutdown => break,
                Some(_) = connections.join_next(), if !connections.is_empty() => {},
                next = self.listener.accept() => {
                    let (stream, peer) = match next {
                        Err(error) if error.kind() == io::ErrorKind::ConnectionAborted => continue,
                        result => result?,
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
        drop(self.listener);
        lockState(&self.inner.state).sessionCancel.cancel();
        connections.shutdown().await;
        Ok(())
    }
}

fn lockState(mutex: &Mutex<SessionState>) -> std::sync::MutexGuard<'_, SessionState> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn constantTimeEq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn attachSecurityHeaders(response: &mut Response) {
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(strictCsp),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
}

fn jsonResponse(status: StatusCode, body: Value) -> Response {
    let mut response = (
        status,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        body.to_string(),
    )
        .into_response();
    attachSecurityHeaders(&mut response);
    response
}

fn apiErrorResponse(status: StatusCode, message: &str) -> Response {
    jsonResponse(
        status,
        json!({
            "code": status.as_u16(),
            "data": Value::Null,
            "message": message,
        }),
    )
}

fn errorToResponse(error: &RelayError) -> Response {
    let status = match error {
        RelayError::Unauthenticated => StatusCode::UNAUTHORIZED,
        RelayError::Forbidden => StatusCode::FORBIDDEN,
        RelayError::Conflict(_) => StatusCode::CONFLICT,
        RelayError::Offline => StatusCode::SERVICE_UNAVAILABLE,
        RelayError::Invalid(_) => StatusCode::BAD_REQUEST,
        RelayError::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        RelayError::Timeout => StatusCode::GATEWAY_TIMEOUT,
        RelayError::Unavailable | RelayError::Cancelled => StatusCode::SERVICE_UNAVAILABLE,
    };
    apiErrorResponse(status, &error.to_string())
}

fn checkHostAndOrigin(inner: &AdapterInner, method: &Method, headers: &HeaderMap) -> bool {
    let hostOk = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|host| host == inner.publicHost);
    if !hostOk {
        return false;
    }
    if let Some(origin) = headers.get(header::ORIGIN) {
        if origin.to_str().ok() != Some(inner.publicOrigin.as_str()) {
            return false;
        }
    } else if matches!(
        *method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    ) {
        let sameOriginFetch = headers
            .get("sec-fetch-site")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value == "same-origin");
        if !sameOriginFetch {
            return false;
        }
    }
    true
}

fn hasValidSessionCookie(headers: &HeaderMap, expectedCookie: &str) -> bool {
    let expected = format!("{cookieName}={expectedCookie}");
    headers.get_all(header::COOKIE).iter().any(|headerVal| {
        headerVal.to_str().ok().is_some_and(|raw| {
            raw.split(';')
                .any(|part| constantTimeEq(part.trim().as_bytes(), expected.as_bytes()))
        })
    })
}

fn tryConsumeBootstrap(inner: &AdapterInner, method: &Method, uri: &Uri) -> Option<Response> {
    if *method != Method::GET || uri.path() != "/" {
        return None;
    }
    let query = uri.query()?;
    let mut providedToken: Option<String> = None;
    let mut probe = false;
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if key == "token" && providedToken.is_none() {
            providedToken = Some(value.into_owned());
        } else if key == "probe" && value == "1" {
            probe = true;
        } else {
            return None;
        }
    }
    let provided = providedToken?;
    let (cookieValue, remoteSelected) = {
        let state = lockState(&inner.state);
        if !constantTimeEq(provided.as_bytes(), state.bootstrapToken.as_bytes()) {
            return Some(apiErrorResponse(StatusCode::UNAUTHORIZED, "启动凭据无效"));
        }
        if state
            .bootstrapConsumed
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Some(apiErrorResponse(StatusCode::UNAUTHORIZED, "启动凭据已失效"));
        }
        (state.sessionCookie.clone(), state.selectedDevice.is_some())
    };

    let target = if probe {
        "/?mobile=1&probe=1"
    } else if remoteSelected {
        "/?mobile=1&remote=1"
    } else {
        "/?mobile=1"
    };
    let cookieHeader = format!("{cookieName}={cookieValue}; HttpOnly; SameSite=Strict; Path=/");
    let mut response = StatusCode::FOUND.into_response();
    if let Ok(location) = HeaderValue::from_str(target) {
        response.headers_mut().insert(header::LOCATION, location);
    }
    if let Ok(cookie) = HeaderValue::from_str(&cookieHeader) {
        response.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    attachSecurityHeaders(&mut response);
    Some(response)
}

async fn handleRequest(State(inner): State<Arc<AdapterInner>>, request: Request) -> Response {
    if !checkHostAndOrigin(&inner, request.method(), request.headers()) {
        return apiErrorResponse(StatusCode::FORBIDDEN, "请求来源无效");
    }

    if let Some(bootstrapResponse) = tryConsumeBootstrap(&inner, request.method(), request.uri()) {
        return bootstrapResponse;
    }

    let expectedCookie = lockState(&inner.state).sessionCookie.clone();
    if !hasValidSessionCookie(request.headers(), &expectedCookie) {
        return apiErrorResponse(StatusCode::UNAUTHORIZED, "缺少有效本机会话凭据");
    }

    let rawPath = request.uri().path();
    let normalized = match normalizeRequestPath(rawPath) {
        Ok(path) => path,
        Err(error) => return errorToResponse(&error),
    };

    // Browser pages may never call raw /__relay/* directly; control flows through /api/connection/*.
    if matchesPrefix(&normalized, "/__relay") {
        return apiErrorResponse(StatusCode::FORBIDDEN, "禁止直接访问接力控制接口");
    }

    if matchesPrefix(&normalized, "/api")
        || matchesPrefix(&normalized, "/mcp")
        || matchesPrefix(&normalized, "/a2a")
    {
        return handleApiRequest(inner, request, &normalized).await;
    }

    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return apiErrorResponse(StatusCode::METHOD_NOT_ALLOWED, "静态资源只允许读取");
    }
    serveBundledStatic(&inner.bundleRoot, request.method() == Method::HEAD, rawPath).await
}

async fn handleApiRequest(
    inner: Arc<AdapterInner>,
    request: Request,
    normalizedLower: &str,
) -> Response {
    if normalizedLower == "/api/mobile/runtime" && *request.method() == Method::GET {
        return jsonResponse(
            StatusCode::OK,
            json!({
                "platform": "ios",
                "mode": "thinRelay",
                "localAgent": false,
                "workbench": false,
            }),
        );
    }

    if matchesPrefix(normalizedLower, "/api/desktop/account") {
        return handleAccountApi(inner, request, normalizedLower).await;
    }

    if matchesPrefix(normalizedLower, "/api/connection") {
        return handleConnectionApi(inner, request, normalizedLower).await;
    }

    if !isAllowedDeviceApi(normalizedLower) {
        return apiErrorResponse(StatusCode::FORBIDDEN, "iOS 瘦客户端不支持此接口");
    }

    forwardDeviceApi(inner, request).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct AccountSiteBody {
    siteId: Option<String>,
}

async fn handleAccountApi(
    inner: Arc<AdapterInner>,
    request: Request,
    normalizedLower: &str,
) -> Response {
    match (request.method(), normalizedLower) {
        (&Method::GET, "/api/desktop/account/status") => {
            match inner.transport.accountStatus().await {
                Ok(account) => jsonResponse(
                    StatusCode::OK,
                    json!({
                        "signedIn": account.signedIn,
                        "tenant": account.tenant,
                        "subject": account.subject,
                        "username": account.username,
                        "displayName": account.displayName,
                        "email": account.email,
                        "keychainUnavailable": account.keychainUnavailable,
                        "sites": account.sites,
                    }),
                ),
                Err(error) => errorToResponse(&error),
            }
        }
        (&Method::POST, "/api/desktop/account/start") => {
            if !hasWorkspaceHeader(request.headers()) {
                return apiErrorResponse(StatusCode::FORBIDDEN, "缺少本机操作确认头");
            }
            let Some(auth) = inner.auth.as_ref() else {
                return apiErrorResponse(StatusCode::FORBIDDEN, "当前环境不支持此账号操作");
            };
            let bodyBytes = match to_bytes(request.into_body(), maxControlBodyBytes).await {
                Ok(bytes) => bytes,
                Err(_) => {
                    return apiErrorResponse(StatusCode::BAD_REQUEST, "登录请求体过大或无法读取");
                }
            };
            let tenantHint = if bodyBytes.iter().all(|b| b.is_ascii_whitespace()) {
                None
            } else {
                match serde_json::from_slice::<AccountSiteBody>(&bodyBytes) {
                    Ok(body) => {
                        if let Some(ref site) = body.siteId
                            && !matches!(site.as_str(), "coda" | "siteA" | "siteB")
                        {
                            return apiErrorResponse(StatusCode::BAD_REQUEST, "租户标识无效");
                        }
                        body.siteId
                    }
                    Err(_) => return apiErrorResponse(StatusCode::BAD_REQUEST, "登录请求格式无效"),
                }
            };
            match auth.startLogin(tenantHint).await {
                Ok(started) => jsonResponse(StatusCode::OK, json!(started)),
                Err(error) => errorToResponse(&error),
            }
        }
        (&Method::POST, "/api/desktop/account/poll") => {
            if !hasWorkspaceHeader(request.headers()) {
                return apiErrorResponse(StatusCode::FORBIDDEN, "缺少本机操作确认头");
            }
            let Some(auth) = inner.auth.as_ref() else {
                return apiErrorResponse(StatusCode::FORBIDDEN, "当前环境不支持此账号操作");
            };
            match auth.pollLogin().await {
                Ok(status) => jsonResponse(StatusCode::OK, json!(status)),
                Err(error) => errorToResponse(&error),
            }
        }
        (&Method::POST, "/api/desktop/account/cancel") => {
            if !hasWorkspaceHeader(request.headers()) {
                return apiErrorResponse(StatusCode::FORBIDDEN, "缺少本机操作确认头");
            }
            let Some(auth) = inner.auth.as_ref() else {
                return apiErrorResponse(StatusCode::FORBIDDEN, "当前环境不支持此账号操作");
            };
            auth.cancelLogin().await;
            jsonResponse(StatusCode::OK, json!({ "cancelled": true }))
        }
        (&Method::POST, "/api/desktop/account/logout") => {
            if !hasWorkspaceHeader(request.headers()) {
                return apiErrorResponse(StatusCode::FORBIDDEN, "缺少本机操作确认头");
            }
            let Some(auth) = inner.auth.as_ref() else {
                return apiErrorResponse(StatusCode::FORBIDDEN, "当前环境不支持此账号操作");
            };
            match auth.logout().await {
                Ok(result) => jsonResponse(
                    StatusCode::OK,
                    json!({
                        "upstreamSignedOut": result.upstreamSignedOut,
                        "restart": "reload",
                    }),
                ),
                Err(error) => errorToResponse(&error),
            }
        }
        _ => apiErrorResponse(StatusCode::FORBIDDEN, "iOS 瘦客户端不支持此账号操作"),
    }
}

async fn handleConnectionApi(
    inner: Arc<AdapterInner>,
    request: Request,
    normalizedLower: &str,
) -> Response {
    match (request.method(), normalizedLower) {
        (&Method::GET, "/api/connection/connection") => {
            let (selected, manualDisconnect) = {
                let state = lockState(&inner.state);
                (state.selectedDevice.clone(), state.manualDisconnect)
            };
            match selected {
                Some(device) => jsonResponse(
                    StatusCode::OK,
                    json!({
                        "mode": "remote",
                        "kind": "relay",
                        "thinClient": true,
                        "deviceId": device.deviceId,
                        "name": device.name,
                        "manualDisconnect": manualDisconnect,
                    }),
                ),
                None => jsonResponse(
                    StatusCode::OK,
                    json!({
                        "mode": "local",
                        "thinClient": true,
                        "online": false,
                        "manualDisconnect": manualDisconnect,
                    }),
                ),
            }
        }
        (&Method::GET, "/api/connection/devices") => handleListDevices(inner).await,
        (&Method::POST, "/api/connection/connect") => handleConnectDevice(inner, request).await,
        (&Method::POST, "/api/connection/disconnect") => {
            if !hasWorkspaceHeader(request.headers()) {
                return apiErrorResponse(StatusCode::FORBIDDEN, "缺少本机操作确认头");
            }
            RelayHandle { inner }.disconnect(true);
            jsonResponse(
                StatusCode::OK,
                json!({
                    "restart": "reload",
                    "mode": "local",
                }),
            )
        }
        _ => apiErrorResponse(StatusCode::FORBIDDEN, "iOS 瘦客户端不支持此连接操作"),
    }
}

fn hasWorkspaceHeader(headers: &HeaderMap) -> bool {
    headers
        .get("x-coda-workspace")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == "1")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelayDevicesPayload {
    #[serde(default)]
    devices: Vec<RelayDeviceItem>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct RelayDeviceItem {
    #[serde(default)]
    deviceId: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    online: bool,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    platform: Option<String>,
    #[serde(default)]
    appVersion: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectBody {
    deviceId: Option<String>,
    qrCode: Option<Value>,
    url: Option<Value>,
    code: Option<Value>,
    useSavedDirect: Option<Value>,
    clearSavedDirect: Option<Value>,
}

async fn handleListDevices(inner: Arc<AdapterInner>) -> Response {
    let account = match inner.transport.accountStatus().await {
        Ok(account) => account,
        Err(error) => return errorToResponse(&error),
    };
    if !account.signedIn {
        return jsonResponse(
            StatusCode::OK,
            json!({
                "signedIn": false,
                "tenant": Value::Null,
                "devices": [],
            }),
        );
    }

    let (generation, cancel) = snapshotSession(&inner);
    let response = match sendControlWithRefresh(
        &inner,
        generation,
        cancel,
        RelayRequest {
            method: RelayMethod::Get,
            pathAndQuery: "/__relay/devices".to_owned(),
            headers: vec![("accept".to_owned(), "application/json".to_owned())],
            body: None,
        },
    )
    .await
    {
        Ok(response) => response,
        Err(error) => return errorToResponse(&error),
    };

    if response.head.status != StatusCode::OK.as_u16() {
        let status = StatusCode::from_u16(response.head.status).unwrap_or(StatusCode::BAD_GATEWAY);
        return apiErrorResponse(status, "无法获取账号设备列表");
    }

    let bytes = match readLimitedBody(response.body, maxControlResponseBytes).await {
        Ok(bytes) => bytes,
        Err(error) => return errorToResponse(&error),
    };
    let parsed: RelayDevicesPayload = match serde_json::from_slice(&bytes) {
        Ok(payload) => payload,
        Err(_) => return apiErrorResponse(StatusCode::BAD_GATEWAY, "中继设备列表格式无效"),
    };
    let devices: Vec<RelayDeviceItem> = parsed
        .devices
        .into_iter()
        .filter_map(|mut item| {
            let id = validateDeviceUuid(&item.deviceId).ok()?;
            item.deviceId = id;
            item.name = sanitizeDeviceName(item.name);
            Some(item)
        })
        .collect();

    jsonResponse(
        StatusCode::OK,
        json!({
            "signedIn": true,
            "tenant": account.tenant,
            "devices": devices,
        }),
    )
}

async fn handleConnectDevice(inner: Arc<AdapterInner>, request: Request) -> Response {
    if !hasWorkspaceHeader(request.headers()) {
        return apiErrorResponse(StatusCode::FORBIDDEN, "缺少本机操作确认头");
    }
    let bodyBytes = match to_bytes(request.into_body(), maxControlBodyBytes).await {
        Ok(bytes) => bytes,
        Err(_) => return apiErrorResponse(StatusCode::BAD_REQUEST, "连接请求体过大或无法读取"),
    };
    let payload: ConnectBody = match serde_json::from_slice(&bodyBytes) {
        Ok(body) => body,
        Err(_) => return apiErrorResponse(StatusCode::BAD_REQUEST, "连接请求格式无效"),
    };
    if payload.qrCode.is_some()
        || payload.url.is_some()
        || payload.code.is_some()
        || payload.useSavedDirect.is_some()
        || payload.clearSavedDirect.is_some()
    {
        return apiErrorResponse(
            StatusCode::BAD_REQUEST,
            "iOS 首版仅支持同账号云端接力，请选择在线电脑",
        );
    }
    let Some(rawDeviceId) = payload.deviceId else {
        return apiErrorResponse(StatusCode::BAD_REQUEST, "请选择要连接的电脑");
    };
    let deviceId = match validateDeviceUuid(&rawDeviceId) {
        Ok(id) => id,
        Err(error) => return errorToResponse(&error),
    };

    let account = match inner.transport.accountStatus().await {
        Ok(account) => account,
        Err(error) => return errorToResponse(&error),
    };
    if !account.signedIn {
        return apiErrorResponse(StatusCode::UNAUTHORIZED, "请先登录账号后再连接电脑");
    }

    let (generation, cancel) = snapshotSession(&inner);
    let listResponse = match sendControlWithRefresh(
        &inner,
        generation,
        cancel.clone(),
        RelayRequest {
            method: RelayMethod::Get,
            pathAndQuery: "/__relay/devices".to_owned(),
            headers: vec![("accept".to_owned(), "application/json".to_owned())],
            body: None,
        },
    )
    .await
    {
        Ok(response) => response,
        Err(error) => return errorToResponse(&error),
    };
    if listResponse.head.status != StatusCode::OK.as_u16() {
        let status =
            StatusCode::from_u16(listResponse.head.status).unwrap_or(StatusCode::BAD_GATEWAY);
        return apiErrorResponse(status, "无法核验目标电脑状态");
    }
    let bytes = match readLimitedBody(listResponse.body, maxControlResponseBytes).await {
        Ok(bytes) => bytes,
        Err(error) => return errorToResponse(&error),
    };
    let parsed: RelayDevicesPayload = match serde_json::from_slice(&bytes) {
        Ok(payload) => payload,
        Err(_) => return apiErrorResponse(StatusCode::BAD_GATEWAY, "中继设备列表格式无效"),
    };
    let Some(device) = parsed
        .devices
        .into_iter()
        .find(|item| item.deviceId.eq_ignore_ascii_case(&deviceId))
    else {
        return apiErrorResponse(StatusCode::NOT_FOUND, "未找到该电脑，请刷新设备列表");
    };
    if !device.online {
        return apiErrorResponse(
            StatusCode::SERVICE_UNAVAILABLE,
            "这台电脑当前不在线，请确认电脑上的 Coda Bot 已打开并登录同一账号",
        );
    }

    if !device.enabled {
        let toggleBody = json!({ "deviceId": deviceId, "enabled": true }).to_string();
        let toggleResponse = match sendControlWithRefresh(
            &inner,
            generation,
            cancel,
            RelayRequest {
                method: RelayMethod::Post,
                pathAndQuery: "/__relay/toggle".to_owned(),
                headers: vec![
                    ("content-type".to_owned(), "application/json".to_owned()),
                    ("accept".to_owned(), "application/json".to_owned()),
                ],
                body: Some(toggleBody.into_bytes()),
            },
        )
        .await
        {
            Ok(response) => response,
            Err(error) => return errorToResponse(&error),
        };
        if toggleResponse.head.status != StatusCode::OK.as_u16() {
            let status =
                StatusCode::from_u16(toggleResponse.head.status).unwrap_or(StatusCode::BAD_GATEWAY);
            return apiErrorResponse(status, "无法开启目标电脑的云端接力");
        }
    }

    let handle = RelayHandle {
        inner: Arc::clone(&inner),
    };
    if handle.generation() != generation {
        return apiErrorResponse(StatusCode::CONFLICT, "账号状态已变更，请重试");
    }
    let selected = match handle.selectDevice(&deviceId, device.name) {
        Ok(selected) => selected,
        Err(error) => return errorToResponse(&error),
    };

    jsonResponse(
        StatusCode::OK,
        json!({
            "restart": "reload",
            "mode": "remote",
            "deviceId": selected.deviceId,
            "name": selected.name,
        }),
    )
}

async fn forwardDeviceApi(inner: Arc<AdapterInner>, request: Request) -> Response {
    let Some(method) = RelayMethod::fromHttp(request.method()) else {
        return apiErrorResponse(StatusCode::METHOD_NOT_ALLOWED, "不支持的请求方法");
    };
    let pathAndQuery = match validatePathAndQuery(request.uri()) {
        Ok(value) => value,
        Err(error) => return errorToResponse(&error),
    };
    let forwardHeaders = match extractForwardHeaders(request.headers()) {
        Ok(headers) => headers,
        Err(error) => return errorToResponse(&error),
    };

    let (generation, sessionCancel, selectedDevice) = {
        let state = lockState(&inner.state);
        (
            state.generation,
            state.sessionCancel.clone(),
            state.selectedDevice.clone(),
        )
    };
    let Some(device) = selectedDevice else {
        return apiErrorResponse(
            StatusCode::SERVICE_UNAVAILABLE,
            "尚未连接电脑，请先登录并选择在线电脑",
        );
    };

    let body = if method.isWrite() {
        let collected = match to_bytes(request.into_body(), maxForwardBodyBytes).await {
            Ok(bytes) => bytes,
            Err(_) => return errorToResponse(&RelayError::PayloadTooLarge),
        };
        if collected.is_empty() {
            None
        } else {
            Some(collected.to_vec())
        }
    } else {
        None
    };

    let requestCancel = sessionCancel.child_token();
    let outbound = RelayRequest {
        method,
        pathAndQuery,
        headers: forwardHeaders,
        body,
    };

    let upstreamResponse = match sendDeviceWithSafeRefresh(
        &inner,
        generation,
        &device.deviceId,
        requestCancel.clone(),
        outbound,
    )
    .await
    {
        Ok(response) => response,
        Err(error) => return errorToResponse(&error),
    };

    buildForwardResponse(upstreamResponse, requestCancel)
}

fn snapshotSession(inner: &AdapterInner) -> (u64, CancellationToken) {
    let state = lockState(&inner.state);
    (state.generation, state.sessionCancel.child_token())
}

fn isRelayGatewayAuthFailure(response: &RelayResponseHead) -> bool {
    response.status == StatusCode::UNAUTHORIZED.as_u16()
        && response.header("x-coda-relay-reject").is_none()
}

async fn trySerializedRefresh(
    inner: &AdapterInner,
    expectedGeneration: u64,
    cancel: &CancellationToken,
) -> Result<bool, RelayError> {
    if cancel.is_cancelled() || lockState(&inner.state).generation != expectedGeneration {
        return Err(RelayError::Cancelled);
    }
    let observedEpoch = inner.refreshEpoch.load(Ordering::Acquire);
    let _guard = inner.refreshLock.lock().await;
    if cancel.is_cancelled() || lockState(&inner.state).generation != expectedGeneration {
        return Err(RelayError::Cancelled);
    }
    if inner.refreshEpoch.load(Ordering::Acquire) != observedEpoch {
        return Ok(true);
    }
    let refreshed = inner.transport.refreshIfExpired().await?;
    if refreshed {
        inner.refreshEpoch.fetch_add(1, Ordering::AcqRel);
    }
    Ok(refreshed && lockState(&inner.state).generation == expectedGeneration)
}

async fn sendControlWithRefresh(
    inner: &AdapterInner,
    generation: u64,
    cancel: CancellationToken,
    request: RelayRequest,
) -> Result<RelayResponse, RelayError> {
    let first = inner
        .transport
        .sendControl(request.clone(), cancel.clone())
        .await;
    let shouldRefresh = match &first {
        Err(RelayError::Unauthenticated) => true,
        Ok(resp) if isRelayGatewayAuthFailure(&resp.head) => true,
        _ => false,
    };
    if !shouldRefresh {
        return first;
    }
    if !trySerializedRefresh(inner, generation, &cancel).await? {
        return first;
    }
    inner.transport.sendControl(request, cancel).await
}

/// Sends a device request. Never retries on indeterminate errors (timeout, disconnect, 5xx).
/// Only refreshes once when authentication explicitly failed before reaching the remote computer.
async fn sendDeviceWithSafeRefresh(
    inner: &AdapterInner,
    generation: u64,
    deviceId: &str,
    cancel: CancellationToken,
    request: RelayRequest,
) -> Result<RelayResponse, RelayError> {
    let first = inner
        .transport
        .sendDevice(deviceId, request.clone(), cancel.clone())
        .await;
    let shouldRefresh = match &first {
        Err(RelayError::Unauthenticated) => true,
        Ok(resp) if isRelayGatewayAuthFailure(&resp.head) => true,
        _ => false,
    };
    if !shouldRefresh {
        return first;
    }
    if !trySerializedRefresh(inner, generation, &cancel).await? {
        return first;
    }
    inner.transport.sendDevice(deviceId, request, cancel).await
}

fn buildForwardResponse(upstream: RelayResponse, cancel: CancellationToken) -> Response {
    let forbiddenContentType = upstream.head.headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("content-type") && isForbiddenRemoteCodeContentType(value)
    });
    if forbiddenContentType {
        cancel.cancel();
        return apiErrorResponse(
            StatusCode::BAD_GATEWAY,
            "已拦截远程代码内容，iOS 仅允许接收数据响应",
        );
    }

    let status = StatusCode::from_u16(upstream.head.status).unwrap_or(StatusCode::BAD_GATEWAY);
    let stream = UpstreamBodyStream::new(upstream.body, cancel);
    let mut response = Response::new(Body::from_stream(stream));
    *response.status_mut() = status;

    let headers = response.headers_mut();
    let mut contentTypeWritten = false;
    for (rawName, rawValue) in &upstream.head.headers {
        let lower = rawName.to_ascii_lowercase();
        if !isAllowedResponseHeader(&lower) {
            continue;
        }
        if lower == "content-type" {
            if contentTypeWritten {
                continue;
            }
            contentTypeWritten = true;
        }
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(lower.as_bytes()),
            HeaderValue::from_str(rawValue),
        ) {
            headers.append(name, value);
        }
    }
    attachSecurityHeaders(&mut response);
    response
}

type NextChunkFuture = Pin<
    Box<dyn Future<Output = (Box<dyn RelayBodyStream>, Result<Option<Bytes>, RelayError>)> + Send>,
>;

struct UpstreamBodyStream {
    stream: Option<Box<dyn RelayBodyStream>>,
    inFlight: Option<NextChunkFuture>,
    cancel: CancellationToken,
    done: bool,
}

impl UpstreamBodyStream {
    fn new(stream: Box<dyn RelayBodyStream>, cancel: CancellationToken) -> Self {
        Self {
            stream: Some(stream),
            inFlight: None,
            cancel,
            done: false,
        }
    }
}

impl Drop for UpstreamBodyStream {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Stream for UpstreamBodyStream {
    type Item = Result<Bytes, io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.done {
            return Poll::Ready(None);
        }
        if self.cancel.is_cancelled() {
            self.done = true;
            self.inFlight = None;
            self.stream = None;
            return Poll::Ready(None);
        }
        if self.inFlight.is_none() {
            let Some(mut stream) = self.stream.take() else {
                self.done = true;
                return Poll::Ready(None);
            };
            let cancel = self.cancel.clone();
            self.inFlight = Some(Box::pin(async move {
                let next = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Ok(None),
                    res = stream.nextChunk() => res,
                };
                (stream, next)
            }));
        }
        let Some(future) = self.inFlight.as_mut() else {
            self.done = true;
            return Poll::Ready(None);
        };
        match future.as_mut().poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready((stream, result)) => {
                self.inFlight = None;
                match result {
                    Ok(Some(chunk)) => {
                        self.stream = Some(stream);
                        Poll::Ready(Some(Ok(chunk)))
                    }
                    Ok(None) => {
                        self.done = true;
                        Poll::Ready(None)
                    }
                    Err(error) => {
                        self.done = true;
                        Poll::Ready(Some(Err(io::Error::other(error.to_string()))))
                    }
                }
            }
        }
    }
}

async fn readLimitedBody(
    mut stream: Box<dyn RelayBodyStream>,
    maxBytes: usize,
) -> Result<Vec<u8>, RelayError> {
    let mut out = Vec::new();
    while let Some(chunk) = stream.nextChunk().await? {
        if out.len().saturating_add(chunk.len()) > maxBytes {
            return Err(RelayError::Unavailable);
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn serveBundledStatic(bundleRoot: &Path, headOnly: bool, rawPath: &str) -> Response {
    let relative = match decodeStaticRelativePath(rawPath) {
        Ok(rel) => rel,
        Err(_) => return apiErrorResponse(StatusCode::BAD_REQUEST, "静态资源路径无效"),
    };

    let candidate = if relative.as_os_str().is_empty() {
        bundleRoot.join("index.html")
    } else {
        bundleRoot.join(&relative)
    };

    let resolved = match resolveInsideBundle(bundleRoot, &candidate).await {
        Some(path) => path,
        None => {
            if isSpaFallbackEligible(rawPath, &relative) {
                match resolveInsideBundle(bundleRoot, &bundleRoot.join("index.html")).await {
                    Some(indexPath) => indexPath,
                    None => return apiErrorResponse(StatusCode::NOT_FOUND, "内置页面缺失"),
                }
            } else {
                return apiErrorResponse(StatusCode::NOT_FOUND, "资源不存在");
            }
        }
    };

    let contentType = mimeForPath(&resolved);
    let data = match tokio::fs::read(&resolved).await {
        Ok(bytes) => bytes,
        Err(_) => return apiErrorResponse(StatusCode::NOT_FOUND, "无法读取内置资源"),
    };

    let len = data.len();
    let body = if headOnly {
        Body::empty()
    } else {
        Body::from(data)
    };
    let mut response = Response::new(body);
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(contentType));
    if let Ok(lenValue) = HeaderValue::from_str(&len.to_string()) {
        headers.insert(header::CONTENT_LENGTH, lenValue);
    }
    attachSecurityHeaders(&mut response);
    response
}

async fn resolveInsideBundle(bundleRoot: &Path, candidate: &Path) -> Option<PathBuf> {
    let canonical = tokio::fs::canonicalize(candidate).await.ok()?;
    if !canonical.starts_with(bundleRoot) {
        return None;
    }
    let metadata = tokio::fs::metadata(&canonical).await.ok()?;
    if !metadata.is_file() {
        return None;
    }
    Some(canonical)
}

fn isSpaFallbackEligible(rawPath: &str, relative: &Path) -> bool {
    if rawPath == "/" {
        return true;
    }
    let lower = rawPath.to_ascii_lowercase();
    if lower.starts_with("/assets/") {
        return false;
    }
    relative.extension().is_none()
}

fn decodeStaticRelativePath(rawPath: &str) -> Result<PathBuf, RelayError> {
    let decoded = percentDecodeStrict(rawPath)?;
    if !decoded.starts_with('/') || decoded.contains('\\') {
        return Err(RelayError::Invalid("静态资源路径无效"));
    }
    let trimmed = decoded.trim_start_matches('/');
    if trimmed.is_empty() {
        return Ok(PathBuf::new());
    }
    let mut out = PathBuf::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(RelayError::Invalid("静态资源路径包含非法段"));
        }
        let pathSeg = Path::new(segment);
        let mut components = pathSeg.components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(part)), None) => out.push(part),
            _ => return Err(RelayError::Invalid("静态资源路径非法")),
        }
    }
    Ok(out)
}

fn mimeForPath(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// Validates and normalizes an incoming HTTP path for allowlist matching (lowercase, no trailing `/`).
pub fn normalizeRequestPath(rawPath: &str) -> Result<String, RelayError> {
    if rawPath.is_empty() || rawPath.len() > maxPathBytes || !rawPath.starts_with('/') {
        return Err(RelayError::Invalid("请求路径无效"));
    }
    let decoded = percentDecodeStrict(rawPath)?;
    if decoded.contains('\\') || decoded.contains('#') {
        return Err(RelayError::Invalid("请求路径包含非法字符"));
    }
    let mut segments: Vec<&str> = Vec::new();
    for segment in decoded.split('/') {
        if segment.is_empty() {
            continue;
        }
        if segment == "." || segment == ".." {
            return Err(RelayError::Invalid("请求路径不允许相对跳转"));
        }
        segments.push(segment);
    }
    if segments.is_empty() {
        return Ok("/".to_owned());
    }
    Ok(format!("/{}", segments.join("/").to_ascii_lowercase()))
}

fn percentDecodeStrict(input: &str) -> Result<String, RelayError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte < 0x20 || byte == 0x7f {
            return Err(RelayError::Invalid("请求路径包含控制字符"));
        }
        if byte == b'%' {
            if i + 2 >= bytes.len() {
                return Err(RelayError::Invalid("请求路径编码无效"));
            }
            let hi = fromHex(bytes[i + 1]).ok_or(RelayError::Invalid("请求路径编码无效"))?;
            let lo = fromHex(bytes[i + 2]).ok_or(RelayError::Invalid("请求路径编码无效"))?;
            let decoded = (hi << 4) | lo;
            if decoded < 0x20 || decoded == 0x7f {
                return Err(RelayError::Invalid("请求路径解码包含控制字符"));
            }
            out.push(decoded);
            i += 3;
        } else {
            out.push(byte);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| RelayError::Invalid("请求路径非有效 UTF-8"))
}

fn fromHex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn validatePathAndQuery(uri: &Uri) -> Result<String, RelayError> {
    let raw = uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or(uri.path());
    if raw.is_empty()
        || raw.len() > maxPathBytes
        || !raw.starts_with('/')
        || raw.starts_with("//")
        || raw
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || b == b'#' || b == b'\\')
    {
        return Err(RelayError::Invalid("转发路径无效"));
    }
    Ok(raw.to_owned())
}

fn matchesPrefix(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Strict allowlist of remote Coda data APIs reachable from the iOS thin client.
/// Explicitly excludes Work, plugins, remote scripts, MCP, A2A, browser control, FFmpeg, and local desktop/provider management.
pub fn isAllowedDeviceApi(normalizedLowerPath: &str) -> bool {
    const deniedExactOrPrefix: &[&str] = &[
        "/api/bot/workbenchresult",
        "/api/agent/canvasresult",
        "/api/agent/skills",
        "/api/workspaces/files/open",
        "/api/workspaces/files/reveal",
        "/api/workspaces/selectdirectory",
    ];
    if deniedExactOrPrefix
        .iter()
        .any(|prefix| matchesPrefix(normalizedLowerPath, prefix))
    {
        return false;
    }

    const allowedPrefixes: &[&str] = &[
        "/api/bot",
        "/api/agent",
        "/api/workspaces/files/read",
        "/api/workspaces/files/list",
        "/api/workspaces/files/write",
        "/api/workspaces/files/mkdir",
        "/api/workspaces/files/copy",
        "/api/workspaces/files/rename",
        "/api/workspaces/files/remove",
        "/api/workspaces/files/importimage",
        "/api/ai/models",
        "/api/ai/media/models",
        "/api/ai/media/price",
        "/api/ai/media/generate",
        "/api/ai/media/tasks/list",
        "/api/ai/media/tasks/status",
        "/api/ai/media/tasks/cancel",
        "/api/ai/media/tasks/recover",
        "/api/settings/get",
        "/api/settings/save",
    ];
    allowedPrefixes
        .iter()
        .any(|prefix| matchesPrefix(normalizedLowerPath, prefix))
}

fn extractForwardHeaders(headers: &HeaderMap) -> Result<Vec<(String, String)>, RelayError> {
    const allowedRequestHeaders: &[&str] = &[
        "accept",
        "accept-language",
        "content-type",
        "range",
        "if-none-match",
        "if-modified-since",
        "last-event-id",
        "x-coda-user",
        "x-coda-workspace",
        "x-coda-request-id",
    ];
    let mut out = Vec::new();
    for (name, value) in headers {
        let lower = name.as_str().to_ascii_lowercase();
        if !allowedRequestHeaders.contains(&lower.as_str()) {
            continue;
        }
        if lower.len() > maxHeaderNameBytes {
            return Err(RelayError::Invalid("请求头名称过长"));
        }
        let valStr = value
            .to_str()
            .map_err(|_| RelayError::Invalid("请求头值编码无效"))?;
        if valStr.len() > maxHeaderValueBytes
            || valStr.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
        {
            return Err(RelayError::Invalid("请求头值无效"));
        }
        out.push((lower, valStr.to_owned()));
    }
    Ok(out)
}

fn isAllowedResponseHeader(lowerName: &str) -> bool {
    matches!(
        lowerName,
        "content-type"
            | "content-length"
            | "content-disposition"
            | "content-range"
            | "accept-ranges"
            | "etag"
            | "last-modified"
            | "x-coda-identity"
            | "x-coda-gateway-models"
            | "x-coda-no-charge"
            | "x-accel-buffering"
            | "retry-after"
    )
}

/// Blocks executable/markup/style/WASM responses from entering WKWebView over the data channel (App Store 2.5.2).
pub fn isForbiddenRemoteCodeContentType(contentType: &str) -> bool {
    let mediaType = contentType
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(
        mediaType.as_str(),
        "text/html"
            | "application/xhtml+xml"
            | "text/javascript"
            | "application/javascript"
            | "application/x-javascript"
            | "application/ecmascript"
            | "text/ecmascript"
            | "text/css"
            | "application/wasm"
    )
}

/// Validates and canonicalizes a lowercase hyphenated UUID device identifier.
pub fn validateDeviceUuid(raw: &str) -> Result<String, RelayError> {
    let trimmed = raw.trim();
    let parsed =
        Uuid::parse_str(trimmed).map_err(|_| RelayError::Invalid("目标电脑设备标识无效"))?;
    Ok(parsed.hyphenated().to_string())
}

fn sanitizeDeviceName(raw: Option<String>) -> Option<String> {
    let name = raw?;
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cleaned: String = trimmed
        .chars()
        .filter(|ch| !ch.is_control())
        .take(128)
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}
