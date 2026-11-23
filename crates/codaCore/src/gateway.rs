//! Stable loopback origin owned by the desktop shell, with hot-swappable Bun upstream.
#![allow(non_snake_case, non_upper_case_globals)]
use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use hyper::server::conn::http1;
use hyper_util::{
    client::legacy::{Client, connect::HttpConnector},
    rt::{TokioExecutor, TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use std::{
    future::Future,
    io,
    net::Ipv4Addr,
    num::NonZeroU16,
    sync::{Arc, RwLock},
};
use tokio::{net::TcpListener, task::JoinSet};
use zeroize::Zeroizing;

const internalAuthHeader: HeaderName = HeaderName::from_static("x-coda-internal-auth");
const tauriWebviewOrigins: &[&str] = &[
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
];

#[derive(Clone)]
struct UpstreamTarget {
    bunPort: u16,
    bunHost: String,
    bunOrigin: String,
    internalAuthToken: Option<Arc<Zeroizing<String>>>,
}

/// Cloneable handle to hot-swap or detach the Bun upstream target while keeping the public port stable.
#[derive(Clone)]
pub struct GatewayUpstream {
    publicPort: u16,
    target: Arc<RwLock<Option<UpstreamTarget>>>,
}

impl GatewayUpstream {
    pub fn setUpstream(&self, bunPort: u16, internalAuthToken: Option<String>) -> io::Result<()> {
        if bunPort == 0 || bunPort == self.publicPort {
            return Err(io::Error::other("Bun 上游與入口不能使用無效或同一個埠"));
        }
        let token = match internalAuthToken {
            Some(raw) => {
                if raw.is_empty() || HeaderValue::from_str(&raw).is_err() {
                    return Err(io::Error::other("內部認證權杖格式無效"));
                }
                Some(Arc::new(Zeroizing::new(raw)))
            }
            None => None,
        };
        let bunHost = format!("127.0.0.1:{bunPort}");
        let bunOrigin = format!("http://{bunHost}");
        *self.target.write().unwrap() = Some(UpstreamTarget {
            bunPort,
            bunHost,
            bunOrigin,
            internalAuthToken: token,
        });
        Ok(())
    }

    pub fn clearUpstream(&self) {
        *self.target.write().unwrap() = None;
    }

    pub fn currentPort(&self) -> Option<u16> {
        self.target.read().unwrap().as_ref().map(|u| u.bunPort)
    }
}

pub struct Gateway {
    listener: TcpListener,
    publicPort: u16,
    upstream: GatewayUpstream,
}

impl Gateway {
    /// `bunPort` comes from the host's private sidecar channel, never from HTTP.
    pub async fn bind(bunPort: NonZeroU16) -> io::Result<Self> {
        Self::bindWithAuth(bunPort, None).await
    }

    /// Binds a loopback listener with an initial Bun upstream and optional internal auth token.
    pub async fn bindWithAuth(
        bunPort: NonZeroU16,
        internalAuthToken: Option<String>,
    ) -> io::Result<Self> {
        let gateway = Self::bindDetached().await?;
        gateway
            .upstream
            .setUpstream(bunPort.get(), internalAuthToken)?;
        Ok(gateway)
    }

    /// Binds a stable loopback listener with no attached upstream yet (returns 503 until attached).
    pub async fn bindDetached() -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let publicPort = listener.local_addr()?.port();
        let upstream = GatewayUpstream {
            publicPort,
            target: Arc::new(RwLock::new(None)),
        };
        Ok(Self {
            listener,
            publicPort,
            upstream,
        })
    }

    pub fn port(&self) -> u16 {
        self.publicPort
    }

    pub fn upstream(&self) -> GatewayUpstream {
        self.upstream.clone()
    }

    /// On shutdown, close old keep-alive connections and streams, not just the listener.
    pub async fn serve(self, shutdown: impl Future<Output = ()>) -> io::Result<()> {
        let publicHost = format!("127.0.0.1:{}", self.publicPort);
        let state = Arc::new(GatewayState {
            publicOrigin: format!("http://{publicHost}"),
            publicHost,
            upstream: self.upstream.target,
            client: Client::builder(TokioExecutor::new())
                .retry_canceled_requests(false)
                .build_http(),
        });
        let app = Router::new().fallback(proxy).with_state(state);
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
                    if peer.ip() != Ipv4Addr::LOCALHOST { continue; }
                    let service = TowerToHyperService::new(app.clone());
                    connections.spawn(async move {
                        let _ = http1::Builder::new().timer(TokioTimer::new())
                            .serve_connection(TokioIo::new(stream), service).await;
                    });
                }
            }
        }
        drop(self.listener);
        connections.shutdown().await;
        Ok(())
    }
}

struct GatewayState {
    publicHost: String,
    publicOrigin: String,
    upstream: Arc<RwLock<Option<UpstreamTarget>>>,
    client: Client<HttpConnector, Body>,
}

const hopHeaders: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

fn unavailableResponse() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        r#"{"code":503,"data":null,"message":"服务暂时不可用，请稍后再试"}"#,
    )
        .into_response()
}

fn stripHopHeaders(headers: &mut HeaderMap, request: bool) -> Result<(), StatusCode> {
    let mut nominated = Vec::new();
    for value in headers.get_all(header::CONNECTION) {
        for token in value
            .to_str()
            .map_err(|_| StatusCode::BAD_REQUEST)?
            .split(',')
        {
            let token = token.trim();
            if token.is_empty() || token.eq_ignore_ascii_case("close") {
                continue;
            }
            let name =
                HeaderName::from_bytes(token.as_bytes()).map_err(|_| StatusCode::BAD_REQUEST)?;
            // A sender must not turn an end-to-end identity/authorization field into a hop header.
            if request && !hopHeaders.contains(&name.as_str()) {
                return Err(StatusCode::BAD_REQUEST);
            }
            nominated.push(name);
        }
    }
    for name in nominated {
        headers.remove(name);
    }
    for &name in hopHeaders {
        headers.remove(name);
    }
    Ok(())
}

fn singleHeader(headers: &HeaderMap, name: HeaderName) -> Result<Option<&str>, StatusCode> {
    let mut values = headers.get_all(name).iter();
    let first = values
        .next()
        .map(HeaderValue::to_str)
        .transpose()
        .map_err(|_| StatusCode::FORBIDDEN)?;
    if values.next().is_some() {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(first)
}

fn routeRequest(
    state: &GatewayState,
    upstream: &UpstreamTarget,
    req: &mut Request,
) -> Result<Option<String>, StatusCode> {
    if req.method() == Method::CONNECT
        || req.uri().authority().is_some()
        || !req.uri().path().starts_with('/')
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let headers = req.headers_mut();
    if singleHeader(headers, header::HOST)? != Some(&state.publicHost) {
        return Err(StatusCode::FORBIDDEN);
    }
    let mut matchedOrigin = None;
    if let Some(origin) = singleHeader(headers, header::ORIGIN)? {
        if origin == state.publicOrigin || tauriWebviewOrigins.contains(&origin) {
            matchedOrigin = Some(origin.to_owned());
            headers.insert(header::ORIGIN, upstream.bunOrigin.parse().unwrap());
        } else {
            return Err(StatusCode::FORBIDDEN);
        }
    }
    if let Some(referer) = singleHeader(headers, header::REFERER)? {
        let mapped = referer
            .strip_prefix(&state.publicOrigin)
            .filter(|s| s.starts_with('/'))
            .map(|suffix| format!("{}{suffix}", upstream.bunOrigin).parse().unwrap())
            // Desktop rejects foreign Referers; Android lets its cookie and route decide.
            // Keep it present but opaque, so even a reference to the private port grants nothing.
            .unwrap_or_else(|| HeaderValue::from_static("about:invalid"));
        headers.insert(header::REFERER, mapped);
    }
    // No C4 route requires a WebSocket upgrade. Do not open a general-purpose tunnel.
    if headers.contains_key(header::UPGRADE) {
        return Err(StatusCode::BAD_REQUEST);
    }
    stripHopHeaders(headers, true)?;
    // Always strip any caller-supplied internal auth header before injecting the host token.
    headers.remove(internalAuthHeader);
    if let Some(ref token) = upstream.internalAuthToken {
        let value =
            HeaderValue::from_str(token.as_str()).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        headers.insert(internalAuthHeader, value);
    }
    headers.insert(header::HOST, upstream.bunHost.parse().unwrap());
    *req.uri_mut() = Uri::builder()
        .scheme("http")
        .authority(upstream.bunHost.as_str())
        .path_and_query(
            req.uri()
                .path_and_query()
                .ok_or(StatusCode::BAD_REQUEST)?
                .clone(),
        )
        .build()
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    Ok(matchedOrigin)
}

async fn proxy(State(state): State<Arc<GatewayState>>, mut req: Request) -> Response {
    let Some(upstream) = state.upstream.read().unwrap().clone() else {
        return unavailableResponse();
    };
    let matchedOrigin = match routeRequest(&state, &upstream, &mut req) {
        Ok(origin) => origin,
        Err(status) => return (status, status.canonical_reason().unwrap_or("")).into_response(),
    };
    let Ok(mut response) = state.client.request(req).await else {
        return unavailableResponse();
    };
    let headers = response.headers_mut();
    if stripHopHeaders(headers, false).is_err() {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    headers.remove(internalAuthHeader);
    if let Some(location) = headers.get(header::LOCATION).and_then(|v| v.to_str().ok())
        && let Some(suffix) = location.strip_prefix(&upstream.bunOrigin)
        && (suffix.is_empty() || suffix.starts_with(['/', '?', '#']))
    {
        headers.insert(
            header::LOCATION,
            format!("{}{suffix}", state.publicOrigin).parse().unwrap(),
        );
    }
    if headers
        .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        .is_some_and(|v| v == upstream.bunOrigin.as_str())
    {
        let restored = matchedOrigin.as_deref().unwrap_or(&state.publicOrigin);
        if let Ok(value) = restored.parse() {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        }
    }
    response.map(Body::new)
}
