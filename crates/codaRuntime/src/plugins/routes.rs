//! N2-B2：实例级回环路由能力（`routes.register` / `routes.reply` / `routes.chunk` / `routes.remove`）。
//!
//! 只绑定 `127.0.0.1:0`，每次注册生成独立 256-bit 随机令牌（`Zeroizing`、常量时间比对，
//! 经 `/_r/<token>` 路径前缀或 `x-coda-route-token` 头核验，不进日志、不进 Bun），
//! 严格限制路由数、请求/响应体与 SSE 流体积及并发数，并在 `routes.remove`、
//! `InstanceSession::revoke()` 或 `InstanceLifecycle::unloaded()` 时立即关闭监听与在途连接。
use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderName, HeaderValue, Method, StatusCode, header},
    response::Response,
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use bytes::Bytes;
use coda_contracts::{
    HostEvent, HostEventRequest, HostFailure, HostId, HostRoutesChunkInput,
    HostRoutesRegisterInput, HostRoutesRegisterInputMode, HostRoutesRegisterOutput,
    HostRoutesRemoveInput, HostRoutesReplyInput, HttpMethod,
};
use coda_host::{
    BoxFuture, InstanceEventEmitter, InstanceSession, RouteBridge, RouteContext,
    maxRouteChunkBytes, maxRouteReplyBodyBytes,
};
use futures_util::StreamExt;
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use parking_lot::Mutex;
use ring::rand::{SecureRandom, SystemRandom};
use subtle::ConstantTimeEq;
#[cfg(target_os = "linux")]
use std::{
    io,
    net::{IpAddr, Ipv6Addr},
};
use std::{
    collections::{HashMap, HashSet},
    convert::Infallible,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

// ACT: 实例级回环路由硬上限，防止插件耗尽本地端口、内存或 SSE 连接。
const maxRegistrationsPerInstance: usize = 4;
const maxTotalRegistrations: usize = 32;
const maxPendingRequestsPerRegistration: usize = 16;
const maxActiveStreamsPerRegistration: usize = 8;
const maxRequestBodyBytes: usize = 1024 * 1024;
const maxStreamTotalBytes: usize = 16 * 1024 * 1024;
const maxStreamChunks: usize = 4096;
const replyTimeout: Duration = Duration::from_secs(30);
const oauthCallbackTtl: Duration = Duration::from_secs(5 * 60);
const streamIdleTimeout: Duration = Duration::from_secs(5 * 60);
const routeTokenHeader: &str = "x-coda-route-token";
#[cfg(target_os = "linux")]
const maxDualStackBindAttempts: usize = 16;

fn fail(status: i64, code: &str, message: impl Into<String>) -> HostFailure {
    HostFailure {
        status,
        code: HostId::try_from(code).expect("static host code"),
        message: message.into(),
    }
}

#[cfg(target_os = "linux")]
fn isIpv6UnavailableError(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::AddrNotAvailable | io::ErrorKind::Unsupported
    ) || matches!(
        error.raw_os_error(),
        Some(libc::EAFNOSUPPORT | libc::EPROTONOSUPPORT | libc::EADDRNOTAVAIL)
    )
}

#[cfg(target_os = "linux")]
fn isAddrInUseError(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::AddrInUse || error.raw_os_error() == Some(libc::EADDRINUSE)
}

/// 尝试在相同随机端口同时绑定 `127.0.0.1` 与 `[::1]`：
/// - 仅当系统不支持 IPv6 时允许降级为单 IPv4 监听；
/// - 若 `[::1]:port` 已被其他本机进程占用（`AddrInUse`），放弃当前端口并重试（最多 16 次），
///   杜绝 Linux 将 `localhost` 解析为 `::1` 时 OAuth 回调被其他进程劫持。
#[cfg(target_os = "linux")]
async fn bindLocalhostDualStack() -> Result<(TcpListener, Option<TcpListener>, u16), HostFailure> {
    // 暂存本轮冲突的 IPv4 监听器，避免重试时内核立刻重新分配刚冲突的端口，返回前自动全部释放。
    let mut rejected = Vec::new();
    for _ in 0..maxDualStackBindAttempts {
        let socketV4 = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .await
            .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法绑定本地回环端口"))?;
        let port = socketV4
            .local_addr()
            .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法读取本地回环端口"))?
            .port();
        match TcpListener::bind(SocketAddr::from((Ipv6Addr::LOCALHOST, port))).await {
            Ok(socketV6) => return Ok((socketV4, Some(socketV6), port)),
            Err(error) if isIpv6UnavailableError(&error) => {
                return Ok((socketV4, None, port));
            }
            Err(error) if isAddrInUseError(&error) => {
                rejected.push(socketV4);
                continue;
            }
            Err(_) => {
                return Err(fail(
                    503,
                    "SERVICE_UNAVAILABLE",
                    "无法绑定本地 IPv6 回环端口",
                ));
            }
        }
    }
    Err(fail(
        503,
        "SERVICE_UNAVAILABLE",
        "重试后仍无法找到同时可用的本地 IPv4/IPv6 回环端口",
    ))
}

fn generateToken() -> Result<Zeroizing<String>, HostFailure> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法生成回环路由随机令牌"))?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes)))
}

fn verifyToken(expected: &str, provided: &str) -> bool {
    !expected.is_empty() && bool::from(expected.as_bytes().ct_eq(provided.as_bytes()))
}

fn mapHttpMethod(method: &Method) -> Option<HttpMethod> {
    match *method {
        Method::GET => Some(HttpMethod::Get),
        Method::HEAD => Some(HttpMethod::Head),
        Method::POST => Some(HttpMethod::Post),
        Method::PUT => Some(HttpMethod::Put),
        Method::PATCH => Some(HttpMethod::Patch),
        Method::DELETE => Some(HttpMethod::Delete),
        Method::OPTIONS => Some(HttpMethod::Options),
        _ => None,
    }
}

fn isSensitiveRequestHeader(name: &str) -> bool {
    matches!(
        name,
        "x-coda-route-token"
            | "x-coda-internal-auth"
            | "x-coda-vault-proxy-token"
            | "cookie"
            | "authorization"
    )
}

fn isBlockedResponseHeader(name: &str) -> bool {
    matches!(
        name,
        "transfer-encoding" | "connection" | "keep-alive" | "host" | "upgrade"
    )
}

fn plainResponse(status: StatusCode, body: &'static str) -> Response {
    let mut out = Response::new(Body::from(body));
    *out.status_mut() = status;
    out.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    out.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    out
}

enum ReplyPayload {
    Single {
        status: u16,
        headers: HashMap<String, String>,
        body: Bytes,
    },
    Stream {
        status: u16,
        headers: HashMap<String, String>,
        first: Bytes,
        chunks: mpsc::Receiver<Bytes>,
    },
}

struct ActiveStream {
    instanceId: String,
    registrationId: String,
    tx: mpsc::Sender<Bytes>,
    sentBytes: usize,
    sentChunks: usize,
}

struct PendingRequest {
    instanceId: String,
    registrationId: String,
    replyTx: oneshot::Sender<ReplyPayload>,
}

struct RegistrationState {
    id: HostId,
    instanceId: String,
    mode: HostRoutesRegisterInputMode,
    port: u16,
    origin: String,
    token: Zeroizing<String>,
    routes: HashSet<(HttpMethod, String)>,
    session: Arc<InstanceSession>,
    emitter: InstanceEventEmitter,
    stop: CancellationToken,
    pendingCount: Arc<AtomicUsize>,
    streamCount: Arc<AtomicUsize>,
    manager: Arc<ManagerInner>,
}

struct RegistrationSlot {
    instanceId: String,
    stop: CancellationToken,
    server: tokio::task::JoinHandle<()>,
    ttl: Option<tokio::task::JoinHandle<()>>,
}

struct ManagerInner {
    registrations: Mutex<HashMap<String, RegistrationSlot>>,
    pending: Mutex<HashMap<String, PendingRequest>>,
    streams: Mutex<HashMap<String, ActiveStream>>,
}

impl ManagerInner {
    fn removeRegistration(&self, registrationId: &str) -> Option<RegistrationSlot> {
        let slot = self.registrations.lock().remove(registrationId)?;
        slot.stop.cancel();
        if let Some(ttl) = &slot.ttl {
            ttl.abort();
        }
        self.pending
            .lock()
            .retain(|_, req| req.registrationId != registrationId);
        self.streams
            .lock()
            .retain(|_, st| st.registrationId != registrationId);
        Some(slot)
    }

    fn revokeInstance(&self, instanceId: &str) -> Vec<RegistrationSlot> {
        let ids: Vec<String> = self
            .registrations
            .lock()
            .iter()
            .filter(|(_, slot)| slot.instanceId == instanceId)
            .map(|(id, _)| id.clone())
            .collect();
        let mut removed = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(slot) = self.removeRegistration(&id) {
                removed.push(slot);
            }
        }
        removed
    }

    fn revokeAll(&self) -> Vec<RegistrationSlot> {
        let ids: Vec<String> = self.registrations.lock().keys().cloned().collect();
        let mut removed = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(slot) = self.removeRegistration(&id) {
                removed.push(slot);
            }
        }
        removed
    }
}

/// 进程级实例回环路由管理器，供 `PluginRuntime` 与独立模块共用。
#[derive(Clone)]
pub struct LoopbackRouteManager {
    inner: Arc<ManagerInner>,
}

impl Default for LoopbackRouteManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "bot")]
pub(crate) type OauthCallbackHandler = Arc<
    dyn Fn(HashMap<String, String>) -> BoxFuture<'static, (StatusCode, String)> + Send + Sync,
>;

impl LoopbackRouteManager {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(ManagerInner {
                registrations: Mutex::new(HashMap::new()),
                pending: Mutex::new(HashMap::new()),
                streams: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// 立即撤销某个插件/模块实例持有的全部回环监听与活跃流，并等待监听任务退出。
    pub async fn revokeInstance(&self, instanceId: &str) {
        let removed = self.inner.revokeInstance(instanceId);
        for slot in removed {
            let _ = slot.server.await;
        }
    }

    /// 宿主退出时关闭全部回环监听。
    pub async fn shutdown(&self) {
        let removed = self.inner.revokeAll();
        for slot in removed {
            let _ = slot.server.await;
        }
    }

    /// 检查实例当前是否有活跃回环路由。
    pub fn activeCountFor(&self, instanceId: &str) -> usize {
        self.inner
            .registrations
            .lock()
            .values()
            .filter(|slot| slot.instanceId == instanceId)
            .count()
    }

    /// 供宿主原生 OAuth 流程（如 `mailbox`）复用同一套回环监听与即时撤销机制。
    /// OAuth 回调不把令牌放进路径，主机名与路径与上游应用注册保持一致（如 Outlook 为 `localhost:{port}/mailbox`，
    /// Gmail 为 `127.0.0.1:{port}`）；Linux 下当主机名为 `localhost` 时在同端口严格并绑 `127.0.0.1` 与 `[::1]`
    ///（`[::1]:port` 被其他进程占用时自动换端口重试，仅 IPv6 不可用时降级为单 IPv4），其他平台保持单绑 `127.0.0.1:0`，
    /// 安全由一次性 256-bit `state` + PKCE + 单次回调关闭 + 5 分钟 TTL 保证。
    #[cfg(feature = "bot")]
    pub(crate) async fn openOauthCallback(
        &self,
        instanceId: &str,
        hostName: &str,
        routePath: &str,
        onCallback: OauthCallbackHandler,
    ) -> Result<HostOauthCallback, HostFailure> {
        if instanceId.is_empty()
            || !matches!(hostName, "127.0.0.1" | "localhost")
            || !routePath.starts_with('/')
        {
            return Err(fail(400, "INVALID_INPUT", "无效的 OAuth 回调路由"));
        }
        let (instanceCount, totalCount) = {
            let guard = self.inner.registrations.lock();
            let inst = guard
                .values()
                .filter(|slot| slot.instanceId == instanceId)
                .count();
            (inst, guard.len())
        };
        if instanceCount >= maxRegistrationsPerInstance || totalCount >= maxTotalRegistrations {
            return Err(fail(429, "BUSY", "已达到本地回环路由数量上限"));
        }
        #[cfg(target_os = "linux")]
        let (socket, socketV6, port) = if hostName == "localhost" {
            bindLocalhostDualStack().await?
        } else {
            let socket = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                .await
                .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法绑定本地 OAuth 回调端口"))?;
            let port = socket
                .local_addr()
                .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法读取本地 OAuth 回调端口"))?
                .port();
            (socket, None, port)
        };
        #[cfg(not(target_os = "linux"))]
        let (socket, port) = {
            let socket = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                .await
                .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法绑定本地 OAuth 回调端口"))?;
            let port = socket
                .local_addr()
                .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法读取本地 OAuth 回调端口"))?
                .port();
            (socket, port)
        };
        let registrationId = format!("rt-{}", Uuid::new_v4().simple());
        let expectedOrigin = format!("http://{hostName}:{port}");
        let callbackUrl = if routePath == "/" {
            expectedOrigin.clone()
        } else {
            format!("{expectedOrigin}{routePath}")
        };
        let stop = CancellationToken::new();
        let state = Arc::new(HostOauthState {
            expectedHost: format!("{hostName}:{port}"),
            origin: expectedOrigin,
            routePath: routePath.to_owned(),
            onCallback,
        });
        let serverStop = stop.clone();
        #[cfg(target_os = "linux")]
        let server = tokio::spawn(serveHostOauth(socket, socketV6, state, serverStop));
        #[cfg(not(target_os = "linux"))]
        let server = tokio::spawn(serveHostOauth(socket, state, serverStop));
        let innerForTtl = self.inner.clone();
        let regForTtl = registrationId.clone();
        let ttlStop = stop.clone();
        let ttl = tokio::spawn(async move {
            tokio::select! {
                _ = ttlStop.cancelled() => {},
                _ = tokio::time::sleep(oauthCallbackTtl) => {
                    let _ = innerForTtl.removeRegistration(&regForTtl);
                }
            }
        });
        self.inner.registrations.lock().insert(
            registrationId.clone(),
            RegistrationSlot {
                instanceId: instanceId.to_owned(),
                stop,
                server,
                ttl: Some(ttl),
            },
        );
        Ok(HostOauthCallback {
            registrationId,
            callbackUrl,
            manager: self.clone(),
        })
    }

    #[cfg(feature = "bot")]
    pub(crate) async fn removeRegistrationById(&self, registrationId: &str) -> bool {
        let removed = self.inner.removeRegistration(registrationId);
        if let Some(slot) = removed {
            let _ = slot.server.await;
            true
        } else {
            false
        }
    }
}

#[cfg(feature = "bot")]
pub(crate) struct HostOauthCallback {
    pub registrationId: String,
    pub callbackUrl: String,
    manager: LoopbackRouteManager,
}

#[cfg(feature = "bot")]
impl HostOauthCallback {
    pub async fn close(&self) {
        let _ = self.manager.removeRegistrationById(&self.registrationId).await;
    }
}

#[cfg(feature = "bot")]
struct HostOauthState {
    expectedHost: String,
    origin: String,
    routePath: String,
    onCallback: OauthCallbackHandler,
}

fn verifyAndStripRoutePath<'a>(
    rawPath: &'a str,
    headerToken: Option<&str>,
    expectedToken: &str,
) -> Option<&'a str> {
    if let Some(rest) = rawPath.strip_prefix("/_r/") {
        let (candidate, tail) = match rest.split_once('/') {
            Some((tok, after)) => (tok, Some(after)),
            None => (rest, None),
        };
        if verifyToken(expectedToken, candidate) {
            return Some(match tail {
                Some(after) if !after.is_empty() => &rawPath[4 + candidate.len()..],
                _ => "/",
            });
        }
        return None;
    }
    if let Some(tok) = headerToken
        && verifyToken(expectedToken, tok)
    {
        return Some(rawPath);
    }
    None
}

#[cfg(feature = "bot")]
async fn handleHostOauth(State(state): State<Arc<HostOauthState>>, request: Request) -> Response {
    let headers = request.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let originOk = headers
        .get(header::ORIGIN)
        .is_none_or(|v| v.to_str().ok() == Some(state.origin.as_str()));
    if host != state.expectedHost || !originOk {
        return plainResponse(StatusCode::FORBIDDEN, "Forbidden");
    }
    if *request.method() != Method::GET {
        return plainResponse(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed");
    }
    let rawPath = request.uri().path();
    let normalized = if rawPath.len() > 1 {
        rawPath.trim_end_matches('/')
    } else {
        rawPath
    };
    if normalized != state.routePath {
        return plainResponse(StatusCode::BAD_REQUEST, "无效的邮箱授权回调");
    }
    let query: HashMap<String, String> = request
        .uri()
        .query()
        .map(|q| {
            url::form_urlencoded::parse(q.as_bytes())
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect()
        })
        .unwrap_or_default();
    let (status, text) = (state.onCallback)(query).await;
    let mut out = Response::new(Body::from(text));
    *out.status_mut() = status;
    out.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    out.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    out
}

#[cfg(target_os = "linux")]
fn isLoopbackPeer(peer: SocketAddr) -> bool {
    match peer.ip() {
        IpAddr::V4(v4) => v4 == Ipv4Addr::LOCALHOST,
        IpAddr::V6(v6) => {
            v6 == Ipv6Addr::LOCALHOST || v6.to_ipv4_mapped() == Some(Ipv4Addr::LOCALHOST)
        }
    }
}

#[cfg(target_os = "linux")]
async fn acceptOptional(
    socket: Option<&TcpListener>,
) -> std::io::Result<(tokio::net::TcpStream, SocketAddr)> {
    match socket {
        Some(listener) => listener.accept().await,
        None => std::future::pending().await,
    }
}

#[cfg(all(feature = "bot", target_os = "linux"))]
async fn serveHostOauth(
    socket: TcpListener,
    socketV6: Option<TcpListener>,
    state: Arc<HostOauthState>,
    stop: CancellationToken,
) {
    let app = Router::new().fallback(handleHostOauth).with_state(state);
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = stop.cancelled() => break,
            Some(_) = connections.join_next(), if !connections.is_empty() => {},
            next = socket.accept() => {
                let Ok((stream, peer)) = next else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                if !isLoopbackPeer(peer) {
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
            next = acceptOptional(socketV6.as_ref()), if socketV6.is_some() => {
                let Ok((stream, peer)) = next else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                if !isLoopbackPeer(peer) {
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
    drop(socket);
    drop(socketV6);
    connections.shutdown().await;
}

#[cfg(all(feature = "bot", not(target_os = "linux")))]
async fn serveHostOauth(
    socket: TcpListener,
    state: Arc<HostOauthState>,
    stop: CancellationToken,
) {
    let app = Router::new().fallback(handleHostOauth).with_state(state);
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = stop.cancelled() => break,
            Some(_) = connections.join_next(), if !connections.is_empty() => {},
            next = socket.accept() => {
                let Ok((stream, peer)) = next else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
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
    drop(socket);
    connections.shutdown().await;
}

struct CounterGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for CounterGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

fn tryIncrement(counter: &Arc<AtomicUsize>, limit: usize) -> Option<CounterGuard> {
    let mut cur = counter.load(Ordering::Acquire);
    loop {
        if cur >= limit {
            return None;
        }
        match counter.compare_exchange(cur, cur + 1, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => {
                return Some(CounterGuard {
                    counter: counter.clone(),
                });
            }
            Err(observed) => cur = observed,
        }
    }
}

async fn handlePluginRoute(
    State(state): State<Arc<RegistrationState>>,
    request: Request,
) -> Response {
    if state.stop.is_cancelled() || state.session.isRevoked() {
        return plainResponse(StatusCode::SERVICE_UNAVAILABLE, "Route closed");
    }
    let headers = request.headers();
    let expectedIpHost = format!("127.0.0.1:{}", state.port);
    let expectedLocalHost = format!("localhost:{}", state.port);
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let isOauth = state.mode == HostRoutesRegisterInputMode::OauthCallback;
    let hostOk = if isOauth {
        host == expectedIpHost || host == expectedLocalHost
    } else {
        host == expectedIpHost
    };
    let originOk = headers.get(header::ORIGIN).is_none_or(|v| {
        let val = v.to_str().ok();
        val == Some(state.origin.as_str())
            || (isOauth && val == Some(format!("http://{expectedLocalHost}").as_str()))
    });
    if !hostOk || !originOk {
        return plainResponse(StatusCode::FORBIDDEN, "Forbidden");
    }
    let rawPath = request.uri().path().to_owned();
    let stripped = if isOauth {
        rawPath.as_str()
    } else {
        let headerToken = headers
            .get(routeTokenHeader)
            .and_then(|v| v.to_str().ok());
        let Some(s) = verifyAndStripRoutePath(&rawPath, headerToken, &state.token) else {
            return plainResponse(StatusCode::FORBIDDEN, "Forbidden");
        };
        s
    };
    let normalized = if stripped.len() > 1 {
        stripped.trim_end_matches('/')
    } else {
        stripped
    };
    let Some(method) = mapHttpMethod(request.method()) else {
        return plainResponse(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed");
    };
    if !state.routes.contains(&(method, normalized.to_owned())) {
        return plainResponse(StatusCode::NOT_FOUND, "Not Found");
    }
    let Some(_pendingGuard) = tryIncrement(&state.pendingCount, maxPendingRequestsPerRegistration)
    else {
        return plainResponse(StatusCode::TOO_MANY_REQUESTS, "Too Many Requests");
    };

    let query: HashMap<String, String> = request
        .uri()
        .query()
        .map(|q| {
            url::form_urlencoded::parse(q.as_bytes())
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect()
        })
        .unwrap_or_default();
    let mut safeHeaders = HashMap::new();
    for (name, value) in headers {
        let lower = name.as_str().to_ascii_lowercase();
        if isSensitiveRequestHeader(&lower) {
            continue;
        }
        if let Ok(text) = value.to_str() {
            safeHeaders.insert(lower, text.to_owned());
        }
    }
    let bodyBytes = match axum::body::to_bytes(request.into_body(), maxRequestBodyBytes).await {
        Ok(bytes) => bytes,
        Err(_) => return plainResponse(StatusCode::PAYLOAD_TOO_LARGE, "Payload Too Large"),
    };
    let reqIdStr = format!("req-{}", Uuid::new_v4().simple());
    let Ok(requestId) = HostId::try_from(reqIdStr.as_str()) else {
        return plainResponse(StatusCode::INTERNAL_SERVER_ERROR, "Internal Error");
    };
    if !state.session.registerRoute(requestId.clone()) {
        return plainResponse(StatusCode::SERVICE_UNAVAILABLE, "Route closed");
    }
    let (replyTx, replyRx) = oneshot::channel();
    state.manager.pending.lock().insert(
        reqIdStr.clone(),
        PendingRequest {
            instanceId: state.instanceId.clone(),
            registrationId: state.id.as_str().to_owned(),
            replyTx,
        },
    );

    let encodedBody = coda_contracts::WireBytes::try_from(STANDARD.encode(&bodyBytes))
        .map_err(|_| ())
        .unwrap_or_else(|()| coda_contracts::WireBytes::try_from("").expect("empty wire bytes"));
    let event = HostEvent::RouteRequest {
        request: HostEventRequest {
            registration: state.id.clone(),
            request_id: requestId.clone(),
            method,
            path: normalized.to_owned(),
            query,
            headers: safeHeaders,
            body: encodedBody,
        },
    };
    match state.emitter.emitOwned(event) {
        coda_host::EmitOutcome::Delivered => {}
        _ => {
            state.manager.pending.lock().remove(&reqIdStr);
            state.session.unregisterRoute(&requestId);
            return plainResponse(StatusCode::SERVICE_UNAVAILABLE, "Plugin listener unavailable");
        }
    }

    let reply = tokio::select! {
        _ = state.stop.cancelled() => {
            state.manager.pending.lock().remove(&reqIdStr);
            let _ = state.emitter.emitOwned(HostEvent::RouteClosed { request_id: requestId });
            return plainResponse(StatusCode::SERVICE_UNAVAILABLE, "Route closed");
        }
        res = tokio::time::timeout(replyTimeout, replyRx) => match res {
            Ok(Ok(payload)) => payload,
            Ok(Err(_)) => {
                let _ = state.emitter.emitOwned(HostEvent::RouteClosed { request_id: requestId });
                return plainResponse(StatusCode::BAD_GATEWAY, "Plugin closed request");
            }
            Err(_) => {
                state.manager.pending.lock().remove(&reqIdStr);
                let _ = state.emitter.emitOwned(HostEvent::RouteClosed { request_id: requestId });
                return plainResponse(StatusCode::GATEWAY_TIMEOUT, "Plugin reply timeout");
            }
        }
    };

    if state.mode == HostRoutesRegisterInputMode::OauthCallback {
        // OAuth 回调单次应答后立即撤销监听。
        let manager = state.manager.clone();
        let regId = state.id.as_str().to_owned();
        tokio::spawn(async move {
            let _ = manager.removeRegistration(&regId);
        });
    }

    match reply {
        ReplyPayload::Single {
            status,
            headers: respHeaders,
            body,
        } => {
            state.session.unregisterRoute(&requestId);
            buildHttpResponse(status, respHeaders, Body::from(body))
        }
        ReplyPayload::Stream {
            status,
            headers: respHeaders,
            first,
            chunks,
        } => {
            let Some(streamGuard) =
                tryIncrement(&state.streamCount, maxActiveStreamsPerRegistration)
            else {
                state.manager.streams.lock().remove(&reqIdStr);
                let _ = state
                    .emitter
                    .emitOwned(HostEvent::RouteClosed { request_id: requestId });
                return plainResponse(StatusCode::TOO_MANY_REQUESTS, "Too many active streams");
            };
            let cleanup = StreamDropGuard {
                manager: state.manager.clone(),
                emitter: state.emitter.clone(),
                requestId,
                reqKey: reqIdStr,
                _counter: streamGuard,
            };
            let stop = state.stop.clone();
            let tail = futures_util::stream::unfold(
                (chunks, stop, cleanup),
                |(mut rx, stop, cleanup)| async move {
                    tokio::select! {
                        _ = stop.cancelled() => None,
                        res = tokio::time::timeout(streamIdleTimeout, rx.recv()) => match res {
                            Ok(Some(chunk)) => Some((Ok::<Bytes, Infallible>(chunk), (rx, stop, cleanup))),
                            _ => None,
                        }
                    }
                },
            );
            let body = if first.is_empty() {
                Body::from_stream(tail)
            } else {
                Body::from_stream(
                    futures_util::stream::once(async move { Ok::<_, Infallible>(first) })
                        .chain(tail),
                )
            };
            buildHttpResponse(status, respHeaders, body)
        }
    }
}

struct StreamDropGuard {
    manager: Arc<ManagerInner>,
    emitter: InstanceEventEmitter,
    requestId: HostId,
    reqKey: String,
    _counter: CounterGuard,
}

impl Drop for StreamDropGuard {
    fn drop(&mut self) {
        self.manager.streams.lock().remove(&self.reqKey);
        let _ = self.emitter.emitOwned(HostEvent::RouteClosed {
            request_id: self.requestId.clone(),
        });
    }
}

fn buildHttpResponse(status: u16, respHeaders: HashMap<String, String>, body: Body) -> Response {
    let mut out = Response::new(body);
    *out.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
    for (name, value) in respHeaders {
        let lower = name.to_ascii_lowercase();
        if isBlockedResponseHeader(&lower) {
            continue;
        }
        if let (Ok(hName), Ok(hVal)) = (
            HeaderName::from_bytes(lower.as_bytes()),
            HeaderValue::from_str(&value),
        ) {
            out.headers_mut().insert(hName, hVal);
        }
    }
    if !out.headers().contains_key(header::CACHE_CONTROL) {
        out.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    out
}

#[cfg(target_os = "linux")]
async fn servePluginRoute(
    socket: TcpListener,
    socketV6: Option<TcpListener>,
    state: Arc<RegistrationState>,
) {
    let app = Router::new()
        .fallback(handlePluginRoute)
        .with_state(state.clone());
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = state.stop.cancelled() => break,
            Some(_) = connections.join_next(), if !connections.is_empty() => {},
            next = socket.accept() => {
                let Ok((stream, peer)) = next else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                if !isLoopbackPeer(peer) {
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
            next = acceptOptional(socketV6.as_ref()), if socketV6.is_some() => {
                let Ok((stream, peer)) = next else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                if !isLoopbackPeer(peer) {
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
    drop(socket);
    drop(socketV6);
    connections.shutdown().await;
}

#[cfg(not(target_os = "linux"))]
async fn servePluginRoute(socket: TcpListener, state: Arc<RegistrationState>) {
    let app = Router::new()
        .fallback(handlePluginRoute)
        .with_state(state.clone());
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = state.stop.cancelled() => break,
            Some(_) = connections.join_next(), if !connections.is_empty() => {},
            next = socket.accept() => {
                let Ok((stream, peer)) = next else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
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
    drop(socket);
    connections.shutdown().await;
}

impl RouteBridge for LoopbackRouteManager {
    fn register<'a>(
        &'a self,
        context: &'a RouteContext,
        session: &'a Arc<InstanceSession>,
        input: HostRoutesRegisterInput,
    ) -> BoxFuture<'a, Result<HostRoutesRegisterOutput, HostFailure>> {
        Box::pin(async move {
            if context.restricted || session.isRevoked() {
                return Err(fail(403, "FORBIDDEN", "当前上下文不允许注册本地路由"));
            }
            if !matches!(
                input.mode,
                HostRoutesRegisterInputMode::Loopback
                    | HostRoutesRegisterInputMode::OauthCallback
            ) {
                // ACT: `app` 与 `mcp` 模式由宿主专用路由层承载，实例级回环路由仅开放 `loopback` 与 `oauthCallback`。
                return Err(fail(
                    403,
                    "FORBIDDEN",
                    "当前仅支持 loopback 与 oauthCallback 回环路由模式",
                ));
            }
            let (instCount, totalCount) = {
                let guard = self.inner.registrations.lock();
                let inst = guard
                    .values()
                    .filter(|slot| slot.instanceId == context.instanceId)
                    .count();
                (inst, guard.len())
            };
            if instCount >= maxRegistrationsPerInstance || totalCount >= maxTotalRegistrations {
                return Err(fail(429, "BUSY", "本地回环路由注册数量已达上限"));
            }
            let token = generateToken()?;
            #[cfg(target_os = "linux")]
            let (socket, socketV6, port) =
                if input.mode == HostRoutesRegisterInputMode::OauthCallback {
                    bindLocalhostDualStack().await?
                } else {
                    let socket = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                        .await
                        .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法监听本地回环端口"))?;
                    let port = socket
                        .local_addr()
                        .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法读取本地回环端口"))?
                        .port();
                    (socket, None, port)
                };
            #[cfg(not(target_os = "linux"))]
            let (socket, port) = {
                let socket = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                    .await
                    .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法监听本地回环端口"))?;
                let port = socket
                    .local_addr()
                    .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法读取本地回环端口"))?
                    .port();
                (socket, port)
            };
            let regStr = format!("rt-{}", Uuid::new_v4().simple());
            let registration = HostId::try_from(regStr.as_str())
                .map_err(|_| fail(500, "INTERNAL", "无效的路由注册标识"))?;
            let baseUrl = if input.mode == HostRoutesRegisterInputMode::OauthCallback {
                format!("http://127.0.0.1:{port}")
            } else {
                format!("http://127.0.0.1:{port}/_r/{}", token.as_str())
            };
            let routes: HashSet<(HttpMethod, String)> = input
                .routes
                .into_iter()
                .map(|r| {
                    let p = r.path.as_str();
                    let norm = if p.len() > 1 {
                        p.trim_end_matches('/').to_owned()
                    } else {
                        p.to_owned()
                    };
                    (r.method, norm)
                })
                .collect();
            let stop = CancellationToken::new();
            let state = Arc::new(RegistrationState {
                id: registration.clone(),
                instanceId: context.instanceId.clone(),
                mode: input.mode,
                port,
                origin: format!("http://127.0.0.1:{port}"),
                token,
                routes,
                session: session.clone(),
                emitter: session.emitter(),
                stop: stop.clone(),
                pendingCount: Arc::new(AtomicUsize::new(0)),
                streamCount: Arc::new(AtomicUsize::new(0)),
                manager: self.inner.clone(),
            });
            #[cfg(target_os = "linux")]
            let server = tokio::spawn(servePluginRoute(socket, socketV6, state));
            #[cfg(not(target_os = "linux"))]
            let server = tokio::spawn(servePluginRoute(socket, state));
            let ttl = if input.mode == HostRoutesRegisterInputMode::OauthCallback {
                let innerForTtl = self.inner.clone();
                let regForTtl = regStr.clone();
                let ttlStop = stop.clone();
                Some(tokio::spawn(async move {
                    tokio::select! {
                        _ = ttlStop.cancelled() => {},
                        _ = tokio::time::sleep(oauthCallbackTtl) => {
                            let _ = innerForTtl.removeRegistration(&regForTtl);
                        }
                    }
                }))
            } else {
                None
            };
            self.inner.registrations.lock().insert(
                regStr.clone(),
                RegistrationSlot {
                    instanceId: context.instanceId.clone(),
                    stop,
                    server,
                    ttl,
                },
            );
            // 绑定到实例生命周期：实例停用、卸载或被撤销时立即关闭回环监听与所有活跃连接。
            let innerForRevoke = self.inner.clone();
            let regForRevoke = regStr;
            session.onRevoke(move || {
                let _ = innerForRevoke.removeRegistration(&regForRevoke);
            });
            Ok(HostRoutesRegisterOutput {
                registration,
                base_url: baseUrl,
            })
        })
    }

    fn reply<'a>(
        &'a self,
        context: &'a RouteContext,
        input: HostRoutesReplyInput,
    ) -> BoxFuture<'a, Result<(), HostFailure>> {
        Box::pin(async move {
            let reqKey = input.request_id.as_str().to_owned();
            let pending = {
                let mut guard = self.inner.pending.lock();
                match guard.get(&reqKey) {
                    Some(req) if req.instanceId == context.instanceId => guard.remove(&reqKey),
                    Some(_) => return Err(fail(403, "FORBIDDEN", "无权应答其他实例的路由请求")),
                    None => return Err(fail(404, "NOT_FOUND", "路由请求不存在或已超时")),
                }
            }
            .ok_or_else(|| fail(404, "NOT_FOUND", "路由请求不存在或已超时"))?;

            let bodyBytes = STANDARD
                .decode(input.response.body.as_str().as_bytes())
                .map_err(|_| fail(400, "INVALID_INPUT", "响应体 base64 无效"))?;
            if bodyBytes.len() > maxRouteReplyBodyBytes {
                return Err(fail(413, "BODY_LIMIT", "响应体超过上限"));
            }
            let status = u16::try_from(input.response.status)
                .map_err(|_| fail(400, "INVALID_INPUT", "无效的 HTTP 状态码"))?;
            if input.stream == Some(true) {
                let (tx, rx) = mpsc::channel(16);
                let firstLen = bodyBytes.len();
                self.inner.streams.lock().insert(
                    reqKey,
                    ActiveStream {
                        instanceId: context.instanceId.clone(),
                        registrationId: pending.registrationId,
                        tx,
                        sentBytes: firstLen,
                        sentChunks: usize::from(firstLen > 0),
                    },
                );
                let payload = ReplyPayload::Stream {
                    status,
                    headers: input.response.headers,
                    first: Bytes::from(bodyBytes),
                    chunks: rx,
                };
                pending
                    .replyTx
                    .send(payload)
                    .map_err(|_| fail(409, "CANCELLED", "客户端已断开连接"))?;
            } else {
                let payload = ReplyPayload::Single {
                    status,
                    headers: input.response.headers,
                    body: Bytes::from(bodyBytes),
                };
                pending
                    .replyTx
                    .send(payload)
                    .map_err(|_| fail(409, "CANCELLED", "客户端已断开连接"))?;
            }
            Ok(())
        })
    }

    fn chunk<'a>(
        &'a self,
        context: &'a RouteContext,
        input: HostRoutesChunkInput,
    ) -> BoxFuture<'a, Result<(), HostFailure>> {
        Box::pin(async move {
            let reqKey = input.request_id.as_str().to_owned();
            let data = STANDARD
                .decode(input.data.as_str().as_bytes())
                .map_err(|_| fail(400, "INVALID_INPUT", "流式分块 base64 无效"))?;
            if data.len() > maxRouteChunkBytes {
                return Err(fail(413, "BODY_LIMIT", "流式分块超过上限"));
            }
            let tx = {
                let mut guard = self.inner.streams.lock();
                let Some(active) = guard.get_mut(&reqKey) else {
                    return Err(fail(404, "NOT_FOUND", "路由响应流不存在或已关闭"));
                };
                if active.instanceId != context.instanceId {
                    return Err(fail(403, "FORBIDDEN", "无权写入其他实例的路由响应流"));
                }
                if active.sentBytes.saturating_add(data.len()) > maxStreamTotalBytes
                    || active.sentChunks >= maxStreamChunks
                {
                    guard.remove(&reqKey);
                    return Err(fail(413, "BODY_LIMIT", "流式响应超过总容量或分块上限"));
                }
                active.sentBytes += data.len();
                active.sentChunks += 1;
                let tx = active.tx.clone();
                if input.end {
                    guard.remove(&reqKey);
                }
                tx
            };
            if !data.is_empty() && tx.send(Bytes::from(data)).await.is_err() {
                self.inner.streams.lock().remove(&reqKey);
                return Err(fail(409, "CANCELLED", "客户端已断开连接"));
            }
            Ok(())
        })
    }

    fn remove<'a>(
        &'a self,
        context: &'a RouteContext,
        input: HostRoutesRemoveInput,
    ) -> BoxFuture<'a, Result<(), HostFailure>> {
        Box::pin(async move {
            let regKey = input.registration.as_str();
            let allowed = self
                .inner
                .registrations
                .lock()
                .get(regKey)
                .map(|slot| slot.instanceId == context.instanceId);
            match allowed {
                Some(true) => {
                    if let Some(slot) = self.inner.removeRegistration(regKey) {
                        let _ = slot.server.await;
                    }
                    Ok(())
                }
                Some(false) => Err(fail(403, "FORBIDDEN", "无权撤销其他实例的回环路由")),
                None => Ok(()),
            }
        })
    }
}
