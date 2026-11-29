//! Rustls 1.2+ HTTPS LAN listener and zero-buffer streaming HTTP/1.1 reverse proxy
//! to `127.0.0.1:<upstreamPort>`, with dynamic certificate rotation and instant SSE abort.
#![allow(non_snake_case, non_upper_case_globals)]

use super::{LanTlsError, LanTlsProfile, LanTlsPublicCert};
use bytes::Bytes;
use http_body_util::{BodyExt, Full, combinators::UnsyncBoxBody};
use hyper::{
    Request, Response, StatusCode, Uri,
    body::Incoming,
    client::conn::http1 as clientHttp1,
    header::{self, HeaderName, HeaderValue},
    server::conn::http1 as serverHttp1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use rustls::{
    ServerConfig,
    crypto::ring::default_provider,
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    future::Future,
    io,
    net::{Ipv4Addr, SocketAddr},
    pin::Pin,
    sync::{
        Arc, Mutex as StdMutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    task::AbortHandle,
    time::timeout,
};
use tokio_rustls::TlsAcceptor;
use uuid::Uuid;
use zeroize::Zeroizing;

const maxActiveConnections: usize = 256;
const tlsHandshakeTimeout: Duration = Duration::from_secs(10);
const upstreamConnectTimeout: Duration = Duration::from_secs(10);
const maxTagsPerConnection: usize = 8;
const maxTagLen: usize = 128;

const headerLanProxySecret: &str = "x-coda-lan-proxy-secret";
const headerLanConnId: &str = "x-coda-lan-conn-id";
const headerRelaySecret: &str = "x-coda-relay-secret";
const headerRelayEvent: &str = "x-coda-relay-event";
const headerLanTagDevice: &str = "x-coda-lan-tag-device";

type ProxyBody = UnsyncBoxBody<Bytes, io::Error>;

pub(crate) struct DynamicCertResolver {
    key: RwLock<Arc<CertifiedKey>>,
}

impl fmt::Debug for DynamicCertResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DynamicCertResolver")
            .finish_non_exhaustive()
    }
}

impl DynamicCertResolver {
    pub(crate) fn new(initial: Arc<CertifiedKey>) -> Self {
        Self {
            key: RwLock::new(initial),
        }
    }

    pub(crate) fn update(&self, next: Arc<CertifiedKey>) {
        if let Ok(mut guard) = self.key.write() {
            *guard = next;
        }
    }
}

impl ResolvesServerCert for DynamicCertResolver {
    fn resolve(&self, _clientHello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        self.key.read().ok().map(|guard| Arc::clone(&*guard))
    }
}

struct ActiveConnection {
    abortHandle: AbortHandle,
    tags: Arc<StdMutex<HashSet<String>>>,
    upstreamDrivers: Arc<StdMutex<Vec<AbortHandle>>>,
}

impl ActiveConnection {
    fn abortNow(&self) {
        self.abortHandle.abort();
        if let Ok(mut drivers) = self.upstreamDrivers.lock() {
            for handle in drivers.drain(..) {
                handle.abort();
            }
        }
    }
}

struct ConnectionCleanupGuard {
    connId: String,
    closed: Arc<AtomicBool>,
    connections: Arc<StdMutex<HashMap<String, ActiveConnection>>>,
    upstreamDrivers: Arc<StdMutex<Vec<AbortHandle>>>,
}

impl Drop for ConnectionCleanupGuard {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        if let Ok(mut map) = self.connections.lock() {
            map.remove(&self.connId);
        }
        if let Ok(mut drivers) = self.upstreamDrivers.lock() {
            for handle in drivers.drain(..) {
                handle.abort();
            }
        }
    }
}

/// 允许进程内处理器为当前 TLS 连接打上设备标签，用于撤销设备或重配对时立即中止在途连接。
#[derive(Clone)]
pub struct ConnectionTagHandle {
    tags: Arc<StdMutex<HashSet<String>>>,
}

impl ConnectionTagHandle {
    pub fn tag(&self, raw: &str) {
        let trimmed = raw.trim();
        if !isValidDeviceTag(trimmed) {
            return;
        }
        if let Ok(mut set) = self.tags.lock()
            && (set.contains(trimmed) || set.len() < maxTagsPerConnection)
        {
            set.insert(trimmed.to_owned());
        }
    }
}

/// Rust 进程内终结 TLS 后的入站处理器（替代反代给 Bun 的 loopback 链路）。
pub trait LanInboundHandler: Send + Sync {
    fn handle(
        &self,
        request: axum::extract::Request,
        connTags: ConnectionTagHandle,
    ) -> Pin<Box<dyn Future<Output = axum::response::Response> + Send + '_>>;
}

pub(crate) enum ListenerTarget {
    UpstreamProxy {
        upstreamPort: u16,
        lanProxySecret: Zeroizing<String>,
    },
    InProcess(Arc<dyn LanInboundHandler>),
}

pub(crate) struct ListenerStartConfig {
    pub profile: LanTlsProfile,
    pub preferredPort: u16,
    pub allowFallbackPort: bool,
    pub target: ListenerTarget,
    pub publicCert: LanTlsPublicCert,
    pub certifiedKey: Arc<CertifiedKey>,
}

pub(crate) struct RunningListener {
    pub port: u16,
    pub upstreamPort: Option<u16>,
    pub cert: LanTlsPublicCert,
    resolver: Arc<DynamicCertResolver>,
    acceptAbort: AbortHandle,
    connections: Arc<StdMutex<HashMap<String, ActiveConnection>>>,
}

impl RunningListener {
    pub(crate) fn updateCert(&mut self, publicCert: LanTlsPublicCert, key: Arc<CertifiedKey>) {
        self.resolver.update(key);
        self.cert = publicCert;
    }

    pub(crate) fn activeConnectionCount(&self) -> usize {
        self.connections.lock().map(|m| m.len()).unwrap_or(0)
    }

    pub(crate) fn disconnect(&self, tag: Option<&str>) -> usize {
        let toAbort: Vec<ActiveConnection> = {
            let Ok(mut map) = self.connections.lock() else {
                return 0;
            };
            match tag {
                Some(targetTag) => {
                    let matchingIds: Vec<String> = map
                        .iter()
                        .filter(|(_, conn)| {
                            conn.tags
                                .lock()
                                .map(|tags| tags.contains(targetTag))
                                .unwrap_or(false)
                        })
                        .map(|(id, _)| id.clone())
                        .collect();
                    matchingIds
                        .into_iter()
                        .filter_map(|id| map.remove(&id))
                        .collect()
                }
                None => map.drain().map(|(_, conn)| conn).collect(),
            }
        };
        let count = toAbort.len();
        for conn in toAbort {
            conn.abortNow();
        }
        count
    }

    pub(crate) fn stop(self) -> usize {
        self.acceptAbort.abort();
        self.disconnect(None)
    }
}

pub(crate) async fn startListener(
    config: ListenerStartConfig,
) -> Result<RunningListener, LanTlsError> {
    let upstreamPort = match &config.target {
        ListenerTarget::UpstreamProxy {
            upstreamPort,
            lanProxySecret,
        } => {
            if *upstreamPort == 0 {
                return Err(LanTlsError::badRequest("上游本地端口无效"));
            }
            if lanProxySecret.is_empty()
                || lanProxySecret.len() > 256
                || !lanProxySecret.bytes().all(|b| b.is_ascii_graphic())
            {
                return Err(LanTlsError::badRequest("局域网代理密钥格式无效"));
            }
            Some(*upstreamPort)
        }
        ListenerTarget::InProcess(_) => None,
    };
    if matches!(config.profile, LanTlsProfile::Direct) && config.preferredPort == 0 {
        return Err(LanTlsError::badRequest("直连模式必须指定固定监听端口"));
    }

    let listener = bindListener(
        config.profile,
        config.preferredPort,
        config.allowFallbackPort,
    )
    .await?;
    let boundPort = listener
        .local_addr()
        .map_err(|_| LanTlsError::unavailable("LISTENER_ADDR_ERROR"))?
        .port();

    let resolver = Arc::new(DynamicCertResolver::new(config.certifiedKey));
    let mut tlsConfig = ServerConfig::builder_with_provider(Arc::new(default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
        .map_err(|_| LanTlsError::unavailable("TLS_CONFIG_ERROR"))?
        .with_no_client_auth()
        .with_cert_resolver(Arc::clone(&resolver) as Arc<dyn ResolvesServerCert>);
    tlsConfig.alpn_protocols = vec![b"http/1.1".to_vec()];

    let acceptor = TlsAcceptor::from(Arc::new(tlsConfig));
    let semaphore = Arc::new(Semaphore::new(maxActiveConnections));
    let connections: Arc<StdMutex<HashMap<String, ActiveConnection>>> =
        Arc::new(StdMutex::new(HashMap::new()));
    let sharedTarget = Arc::new(config.target);

    let connectionsForAccept = Arc::clone(&connections);
    let acceptTask = tokio::spawn(async move {
        loop {
            let (tcpStream, _peerAddr) = match listener.accept().await {
                Ok(pair) => pair,
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    continue;
                }
            };
            let _ = tcpStream.set_nodelay(true);

            let Ok(permit) = Arc::clone(&semaphore).try_acquire_owned() else {
                drop(tcpStream);
                continue;
            };

            let acceptor = acceptor.clone();
            let connections = Arc::clone(&connectionsForAccept);
            let sharedTarget = Arc::clone(&sharedTarget);
            let connId = Uuid::new_v4().to_string();
            let closed = Arc::new(AtomicBool::new(false));
            let tags = Arc::new(StdMutex::new(HashSet::<String>::new()));
            let upstreamDrivers = Arc::new(StdMutex::new(Vec::<AbortHandle>::new()));

            let connIdTask = connId.clone();
            let closedTask = Arc::clone(&closed);
            let tagsTask = Arc::clone(&tags);
            let driversTask = Arc::clone(&upstreamDrivers);
            let connectionsTask = Arc::clone(&connections);

            let handle = tokio::spawn(async move {
                let _permit = permit;
                let _cleanup = ConnectionCleanupGuard {
                    connId: connIdTask.clone(),
                    closed: closedTask,
                    connections: connectionsTask,
                    upstreamDrivers: Arc::clone(&driversTask),
                };

                let tlsStream = match timeout(tlsHandshakeTimeout, acceptor.accept(tcpStream)).await
                {
                    Ok(Ok(stream)) => stream,
                    _ => return,
                };

                let io = TokioIo::new(tlsStream);
                let service = service_fn(move |req: Request<Incoming>| {
                    let connId = connIdTask.clone();
                    let target = Arc::clone(&sharedTarget);
                    let tags = Arc::clone(&tagsTask);
                    let upstreamDrivers = Arc::clone(&driversTask);
                    async move {
                        let resp = match target.as_ref() {
                            ListenerTarget::UpstreamProxy {
                                upstreamPort,
                                lanProxySecret,
                            } => {
                                proxyInboundRequest(
                                    req,
                                    *upstreamPort,
                                    lanProxySecret,
                                    &connId,
                                    tags,
                                    upstreamDrivers,
                                )
                                .await
                            }
                            ListenerTarget::InProcess(handler) => {
                                serveInProcessRequest(req, handler.as_ref(), tags).await
                            }
                        };
                        Ok::<Response<ProxyBody>, std::convert::Infallible>(resp)
                    }
                });

                let _ = serverHttp1::Builder::new()
                    .keep_alive(true)
                    .serve_connection(io, service)
                    .await;
            });

            if let Ok(mut map) = connections.lock() {
                if !closed.load(Ordering::Acquire) {
                    map.insert(
                        connId,
                        ActiveConnection {
                            abortHandle: handle.abort_handle(),
                            tags,
                            upstreamDrivers,
                        },
                    );
                }
            } else {
                handle.abort();
            }
        }
    });

    Ok(RunningListener {
        port: boundPort,
        upstreamPort,
        cert: config.publicCert,
        resolver,
        acceptAbort: acceptTask.abort_handle(),
        connections,
    })
}

async fn bindListener(
    profile: LanTlsProfile,
    preferredPort: u16,
    allowFallbackPort: bool,
) -> Result<TcpListener, LanTlsError> {
    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, preferredPort));
    match TcpListener::bind(addr).await {
        Ok(listener) => Ok(listener),
        Err(err) if err.kind() == io::ErrorKind::AddrInUse => {
            if matches!(profile, LanTlsProfile::Relay) && allowFallbackPort && preferredPort != 0 {
                TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))
                    .await
                    .map_err(|_| LanTlsError::unavailable("LISTENER_BIND_FAILED"))
            } else {
                Err(LanTlsError::conflict(
                    "PORT_IN_USE",
                    "局域网 TLS 监听端口已被占用",
                ))
            }
        }
        Err(_) => Err(LanTlsError::unavailable("LISTENER_BIND_FAILED")),
    }
}

fn staticResponse(status: StatusCode, body: &'static str) -> Response<ProxyBody> {
    let mut resp = Response::new(
        Full::new(Bytes::from_static(body.as_bytes()))
            .map_err(|never| match never {})
            .boxed_unsync(),
    );
    *resp.status_mut() = status;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn startsWithInternalPrefix(segment: &[u8]) -> bool {
    const prefix: &[u8] = b"__coda_";
    segment.len() >= prefix.len() && segment[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn isBlockedInternalPath(path: &str) -> bool {
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let b = if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
            i += 3;
            ((hi << 4) | lo) as u8
        } else {
            let raw = bytes[i];
            i += 1;
            raw
        };
        decoded.push(if b == b'\\' { b'/' } else { b });
    }

    let mut segments: Vec<&[u8]> = Vec::new();
    for seg in decoded.split(|&b| b == b'/') {
        if seg.is_empty() || seg == b"." {
            continue;
        }
        if seg == b".." {
            segments.pop();
            continue;
        }
        if segments.is_empty() && startsWithInternalPrefix(seg) {
            return true;
        }
        segments.push(seg);
    }

    segments
        .first()
        .is_some_and(|first| startsWithInternalPrefix(first))
}

fn isValidDeviceTag(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= maxTagLen
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

fn stripExternalControlHeaders(headers: &mut hyper::HeaderMap) {
    headers.remove(headerLanProxySecret);
    headers.remove(headerLanConnId);
    headers.remove(headerRelaySecret);
    headers.remove(headerRelayEvent);
    headers.remove(headerLanTagDevice);
    headers.remove(header::UPGRADE);

    // Strip any `upgrade` token from `Connection` to prevent hop-by-hop WS pass-through.
    if headers.contains_key(header::CONNECTION) {
        let mut keptTokens: Vec<String> = Vec::new();
        for val in headers.get_all(header::CONNECTION) {
            if let Ok(s) = val.to_str() {
                for token in s.split(',') {
                    let trimmed = token.trim();
                    if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("upgrade") {
                        keptTokens.push(trimmed.to_owned());
                    }
                }
            }
        }
        headers.remove(header::CONNECTION);
        if !keptTokens.is_empty()
            && let Ok(val) = HeaderValue::from_str(&keptTokens.join(", "))
        {
            headers.insert(header::CONNECTION, val);
        }
    }
}

fn sanitizeInboundHeaders(
    headers: &mut hyper::HeaderMap,
    proxySecret: &str,
    connId: &str,
) -> Result<(), ()> {
    stripExternalControlHeaders(headers);

    let secretVal = HeaderValue::from_str(proxySecret).map_err(|_| ())?;
    let connVal = HeaderValue::from_str(connId).map_err(|_| ())?;
    headers.insert(HeaderName::from_static(headerLanProxySecret), secretVal);
    headers.insert(HeaderName::from_static(headerLanConnId), connVal);
    Ok(())
}

async fn serveInProcessRequest(
    mut req: Request<Incoming>,
    handler: &dyn LanInboundHandler,
    tags: Arc<StdMutex<HashSet<String>>>,
) -> Response<ProxyBody> {
    if isBlockedInternalPath(req.uri().path()) {
        return staticResponse(StatusCode::NOT_FOUND, "Not Found");
    }

    stripExternalControlHeaders(req.headers_mut());

    let pathAndQuery = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/");
    let Ok(normalizedUri) = pathAndQuery.parse::<Uri>() else {
        return staticResponse(StatusCode::BAD_REQUEST, "Invalid Request URI");
    };
    *req.uri_mut() = normalizedUri;

    let axumReq = req.map(axum::body::Body::new);
    let resp = handler.handle(axumReq, ConnectionTagHandle { tags }).await;
    resp.map(|body| body.map_err(io::Error::other).boxed_unsync())
}

async fn proxyInboundRequest(
    mut req: Request<Incoming>,
    upstreamPort: u16,
    proxySecret: &str,
    connId: &str,
    tags: Arc<StdMutex<HashSet<String>>>,
    upstreamDrivers: Arc<StdMutex<Vec<AbortHandle>>>,
) -> Response<ProxyBody> {
    if isBlockedInternalPath(req.uri().path()) {
        return staticResponse(StatusCode::NOT_FOUND, "Not Found");
    }

    if sanitizeInboundHeaders(req.headers_mut(), proxySecret, connId).is_err() {
        return staticResponse(StatusCode::BAD_REQUEST, "Bad Request");
    }

    // Normalize request target to origin-form path[?query].
    let pathAndQuery = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/");
    let Ok(upstreamUri) = pathAndQuery.parse::<Uri>() else {
        return staticResponse(StatusCode::BAD_REQUEST, "Invalid Request URI");
    };
    *req.uri_mut() = upstreamUri;

    let upstreamAddr = SocketAddr::from((Ipv4Addr::LOCALHOST, upstreamPort));
    let upstreamTcp = match timeout(upstreamConnectTimeout, TcpStream::connect(upstreamAddr)).await
    {
        Ok(Ok(stream)) => stream,
        _ => return staticResponse(StatusCode::BAD_GATEWAY, "Upstream Unavailable"),
    };
    let _ = upstreamTcp.set_nodelay(true);

    let (mut sender, conn) =
        match clientHttp1::handshake::<_, Incoming>(TokioIo::new(upstreamTcp)).await {
            Ok(pair) => pair,
            Err(_) => return staticResponse(StatusCode::BAD_GATEWAY, "Upstream Handshake Failed"),
        };

    let driverHandle = tokio::spawn(async move {
        let _ = conn.await;
    })
    .abort_handle();

    if let Ok(mut drivers) = upstreamDrivers.lock() {
        drivers.retain(|h| !h.is_finished());
        drivers.push(driverHandle);
    }

    let mut upstreamResp = match sender.send_request(req).await {
        Ok(resp) => resp,
        Err(_) => return staticResponse(StatusCode::BAD_GATEWAY, "Upstream Request Failed"),
    };

    // Unconditionally record valid device tags (<= 8 per connection) and strip header on ALL paths.
    {
        let tagValues: Vec<String> = upstreamResp
            .headers()
            .get_all(headerLanTagDevice)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| isValidDeviceTag(s))
            .collect();
        upstreamResp.headers_mut().remove(headerLanTagDevice);

        if !tagValues.is_empty()
            && let Ok(mut tagSet) = tags.lock()
        {
            for tag in tagValues {
                if tagSet.contains(&tag) || tagSet.len() < maxTagsPerConnection {
                    tagSet.insert(tag);
                }
            }
        }
    }

    upstreamResp.map(|body| body.map_err(io::Error::other).boxed_unsync())
}
