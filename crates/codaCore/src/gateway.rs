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

mod dispatch;
mod staticPage;
use dispatch::Dispatch;
pub use dispatch::{ExecutionDevice, NativeRoutes, PageOrigin};

/// 将宿主已经授权的请求交给同进程路由；不监听端口，认证仍由被调用的 router 执行。
pub async fn callLocal(router: Router, request: Request) -> Response {
    hyper::service::Service::call(&TowerToHyperService::new(router), request)
        .await
        .unwrap_or_else(|never| match never {})
}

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
    dispatch: Option<Dispatch>,
    staticPage: Option<staticPage::Page>,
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
            dispatch: None,
            staticPage: None,
        })
    }

    /// 组合根在启动前登记已接管的路由。设备状态由受信连接管理器提供，每次请求重新读取。
    pub fn withNativeRoutes(
        mut self,
        routes: Arc<dyn NativeRoutes>,
        device: impl Fn() -> ExecutionDevice + Send + Sync + 'static,
    ) -> Self {
        self.dispatch = Some(Dispatch {
            routes,
            device: Arc::new(device),
        });
        self
    }

    pub fn withStaticPage(
        mut self,
        root: std::path::PathBuf,
        ready: impl Fn(bool) + Send + Sync + 'static,
    ) -> Self {
        self.staticPage = Some(staticPage::Page {
            root,
            ready: Arc::new(ready),
        });
        self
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
            dispatch: self.dispatch,
            staticPage: self.staticPage,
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
    dispatch: Option<Dispatch>,
    staticPage: Option<staticPage::Page>,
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

struct ValidatedRequest {
    origin: Option<String>,
    refererSuffix: Option<String>,
    foreignReferer: bool,
}

fn validateRequest(
    state: &GatewayState,
    req: &mut Request,
) -> Result<ValidatedRequest, StatusCode> {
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
    let origin = singleHeader(headers, header::ORIGIN)?;
    if origin.is_some_and(|s| s != state.publicOrigin && !tauriWebviewOrigins.contains(&s)) {
        return Err(StatusCode::FORBIDDEN);
    }
    let referer = singleHeader(headers, header::REFERER)?;
    let suffix = referer
        .and_then(|s| s.strip_prefix(&state.publicOrigin))
        .filter(|s| s.starts_with('/'));
    let validated = ValidatedRequest {
        origin: origin.map(String::from),
        refererSuffix: suffix.map(String::from),
        foreignReferer: referer.is_some() && suffix.is_none(),
    };
    // No C4 route requires a WebSocket upgrade. Do not open a general-purpose tunnel.
    if headers.contains_key(header::UPGRADE) {
        return Err(StatusCode::BAD_REQUEST);
    }
    stripHopHeaders(headers, true)?;
    // Always strip any caller-supplied internal auth header before injecting the host token.
    headers.remove(internalAuthHeader);
    for name in [
        "x-coda-lan-proxy-secret",
        "x-coda-lan-conn-id",
        "x-coda-lan-tag-device",
        "x-coda-relay-secret",
        "x-coda-vault-proxy-token",
        "x-coda-native-source",
        "x-coda-native-scope",
    ] {
        headers.remove(name);
    }
    Ok(validated)
}

fn routeUpstream(
    req: &mut Request,
    upstream: &UpstreamTarget,
    validated: &ValidatedRequest,
) -> Result<(), StatusCode> {
    let headers = req.headers_mut();
    if validated.origin.is_some() {
        headers.insert(header::ORIGIN, upstream.bunOrigin.parse().unwrap());
    }
    if let Some(suffix) = &validated.refererSuffix {
        headers.insert(
            header::REFERER,
            format!("{}{suffix}", upstream.bunOrigin).parse().unwrap(),
        );
    } else if validated.foreignReferer {
        // 旧代理保留不透明的外站 Referer，让桌面或手机继续按各自策略判定。
        headers.insert(header::REFERER, HeaderValue::from_static("about:invalid"));
    }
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
    Ok(())
}

fn statusResponse(status: StatusCode) -> Response {
    (status, status.canonical_reason().unwrap_or("")).into_response()
}

async fn proxy(State(state): State<Arc<GatewayState>>, mut req: Request) -> Response {
    let upstream = state.upstream.read().unwrap().clone();
    if state.dispatch.is_none() && upstream.is_none() {
        return unavailableResponse();
    }
    let validated = match validateRequest(&state, &mut req) {
        Ok(value) => value,
        Err(status) => return statusResponse(status),
    };
    if req
        .uri()
        .path()
        .split('/')
        .nth(1)
        .is_some_and(|p| p.eq_ignore_ascii_case("_control"))
    {
        return statusResponse(StatusCode::FORBIDDEN);
    }
    if let Some(dispatch) = &state.dispatch {
        let device = (dispatch.device)();
        if device == ExecutionDevice::Switching {
            if validated.foreignReferer {
                return statusResponse(StatusCode::FORBIDDEN);
            }
            return dispatch.routes.switching(
                req.headers()
                    .get(header::ACCEPT_LANGUAGE)
                    .and_then(|v| v.to_str().ok()),
            );
        }
        if upstream.is_none()
            && device == ExecutionDevice::Local
            && let Some(staticPage) = &state.staticPage
        {
            if validated.foreignReferer {
                return statusResponse(StatusCode::FORBIDDEN);
            }
            if req.method() == Method::POST && req.uri().path() == "/api/desktop/ready" {
                if validated.origin.is_none() && validated.refererSuffix.is_none()
                    || req.headers().get("x-coda-desktop").is_none_or(|v| v != "1")
                {
                    return statusResponse(StatusCode::FORBIDDEN);
                }
                return staticPage.ready(req).await;
            }
            if let Some(file) = staticPage::asset(req.method(), req.uri().path()) {
                return staticPage::serve(
                    staticPage.root.clone(),
                    file,
                    req.method() == Method::HEAD,
                )
                .await;
            }
        }
        if device.executesLocally(req.method(), req.uri().path())
            && dispatch.routes.owns(req.method(), req.uri().path())
        {
            if validated.foreignReferer {
                return statusResponse(StatusCode::FORBIDDEN);
            }
            let page = PageOrigin {
                fromApp: validated.origin.is_some() || validated.refererSuffix.is_some(),
            };
            let response = dispatch.routes.handle(req, page).await;
            return mapResponse(
                response,
                &state.publicOrigin,
                &state.publicOrigin,
                validated.origin.as_deref(),
            );
        }
    }
    let Some(upstream) = upstream else {
        return unavailableResponse();
    };
    if let Err(status) = routeUpstream(&mut req, &upstream, &validated) {
        return statusResponse(status);
    }
    let Ok(response) = state.client.request(req).await else {
        return unavailableResponse();
    };
    mapResponse(
        response.map(Body::new),
        &state.publicOrigin,
        &upstream.bunOrigin,
        validated.origin.as_deref(),
    )
}

fn mapResponse(
    mut response: Response,
    publicOrigin: &str,
    servingOrigin: &str,
    matchedOrigin: Option<&str>,
) -> Response {
    let headers = response.headers_mut();
    if stripHopHeaders(headers, false).is_err() {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    headers.remove(internalAuthHeader);
    if let Some(location) = headers.get(header::LOCATION).and_then(|v| v.to_str().ok())
        && let Some(suffix) = location.strip_prefix(servingOrigin)
        && (suffix.is_empty() || suffix.starts_with(['/', '?', '#']))
    {
        headers.insert(
            header::LOCATION,
            format!("{publicOrigin}{suffix}").parse().unwrap(),
        );
    }
    if headers
        .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        .is_some_and(|v| v == servingOrigin)
    {
        let restored = matchedOrigin.unwrap_or(publicOrigin);
        if let Ok(value) = restored.parse() {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        }
    }
    response
}
