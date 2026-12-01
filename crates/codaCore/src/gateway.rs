//! Stable loopback origin owned by the desktop shell, with hot-swappable Bun upstream.
#![allow(non_snake_case, non_upper_case_globals)]
use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, Uri, header},
    response::Response,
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
mod guard;
mod staticPage;
use dispatch::Dispatch;
pub use dispatch::{ExecutionDevice, NativeRoutes, PageOrigin};
pub use guard::{
    ValidatedRequest, internalAuthHeader, mapResponse, sanitizeDeviceRequest, trustedScopeHeader,
    trustedSourceHeader, validateRequest,
};
use guard::{statusResponse, unavailableResponse};

/// 断 Bun 期间为已认证入站提供随包静态资源（与公开回环网关共用白名单）。
pub async fn serveStaticAsset(
    root: std::path::PathBuf,
    method: &Method,
    path: &str,
) -> Option<Response> {
    let file = staticPage::asset(method, path)?;
    Some(staticPage::serve(root, file, *method == Method::HEAD).await)
}

/// 将宿主已经授权的请求交给同进程路由；不监听端口，认证仍由被调用的 router 执行。
pub async fn callLocal(router: Router, request: Request) -> Response {
    hyper::service::Service::call(&TowerToHyperService::new(router), request)
        .await
        .unwrap_or_else(|never| match never {})
}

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

    /// 当前 Bun 上游的回环端口与内部认证令牌，只给宿主进程内的受信适配器使用。
    pub fn endpoint(&self) -> Option<(u16, Option<String>)> {
        self.target.read().unwrap().as_ref().map(|u| {
            (
                u.bunPort,
                u.internalAuthToken.as_ref().map(|t| t.to_string()),
            )
        })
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

    pub fn withStaticPage(mut self, root: std::path::PathBuf) -> Self {
        self.staticPage = Some(staticPage::Page { root });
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

fn rootRedirectIfNeeded(uri: &Uri, remote: bool) -> Option<String> {
    if uri.path() != "/" {
        return None;
    }
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(
        uri.query().unwrap_or_default().as_bytes(),
    )
    .map(|(k, v)| (k.into_owned(), v.into_owned()))
    .collect();
    let hasDesktopOne = pairs.iter().any(|(k, v)| k == "desktop" && v == "1");
    let hasRemoteOne = pairs.iter().any(|(k, v)| k == "remote" && v == "1");
    let hasAnyRemote = pairs.iter().any(|(k, _)| k == "remote");
    let hasAnyMobile = pairs.iter().any(|(k, _)| k == "mobile");

    let needsRedirect = if remote {
        !hasDesktopOne || !hasRemoteOne || hasAnyMobile
    } else {
        !hasDesktopOne || hasAnyRemote || hasAnyMobile
    };
    if !needsRedirect {
        return None;
    }

    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in &pairs {
        if k == "desktop" || k == "mobile" || k == "remote" {
            continue;
        }
        serializer.append_pair(k, v);
    }
    serializer.append_pair("desktop", "1");
    if remote {
        serializer.append_pair("remote", "1");
    }
    Some(format!("/?{}", serializer.finish()))
}

fn redirectResponse(location: &str) -> Response {
    let mut resp = statusResponse(StatusCode::FOUND);
    if let Ok(val) = HeaderValue::from_str(location) {
        resp.headers_mut().insert(header::LOCATION, val);
    }
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn proxy(State(state): State<Arc<GatewayState>>, mut req: Request) -> Response {
    let upstream = state.upstream.read().unwrap().clone();
    if state.dispatch.is_none() && upstream.is_none() {
        return unavailableResponse();
    }
    let validated = match validateRequest(&state.publicHost, &state.publicOrigin, &mut req) {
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
        if req.method() == Method::OPTIONS {
            if validated.foreignReferer {
                return statusResponse(StatusCode::FORBIDDEN);
            }
            let mut resp = statusResponse(StatusCode::NO_CONTENT);
            let headers = resp.headers_mut();
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_static("*"),
            );
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET,HEAD,PUT,PATCH,POST,DELETE"),
            );
            if let Some(reqHeaders) = req.headers().get(header::ACCESS_CONTROL_REQUEST_HEADERS) {
                headers.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, reqHeaders.clone());
            }
            return resp;
        }
        if device == ExecutionDevice::Remote {
            if validated.foreignReferer {
                return statusResponse(StatusCode::FORBIDDEN);
            }
            if req.method() == Method::GET
                && let Some(location) = rootRedirectIfNeeded(req.uri(), true)
            {
                return redirectResponse(&location);
            }
            let page = PageOrigin {
                fromApp: validated.origin.is_some() || validated.refererSuffix.is_some(),
            };
            let response = dispatch
                .routes
                .handleRemote(req, &state.publicOrigin, page)
                .await;
            return mapResponse(
                response,
                &state.publicOrigin,
                &state.publicOrigin,
                validated.origin.as_deref(),
            );
        }
        if device == ExecutionDevice::Local
            && req.method() == Method::GET
            && !validated.foreignReferer
            && let Some(location) = rootRedirectIfNeeded(req.uri(), false)
        {
            return redirectResponse(&location);
        }
        if upstream.is_none()
            && device == ExecutionDevice::Local
            && let Some(staticPage) = &state.staticPage
        {
            if validated.foreignReferer {
                return statusResponse(StatusCode::FORBIDDEN);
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
    }
    let Some(upstream) = upstream else {
        return if state.dispatch.is_some() {
            statusResponse(StatusCode::NOT_FOUND)
        } else {
            unavailableResponse()
        };
    };
    // 仅开发模式挂载 Vite 前端上游：绝不将未命中的 API/MCP/A2A 写请求或非 GET/HEAD 请求转发到前端开发服务。
    if state.dispatch.is_some() {
        let path = req.uri().path();
        let reserved = path
            .split('/')
            .nth(1)
            .is_some_and(|seg| {
                seg.eq_ignore_ascii_case("api")
                    || seg.eq_ignore_ascii_case("mcp")
                    || seg.eq_ignore_ascii_case("a2a")
            });
        if reserved || !matches!(*req.method(), Method::GET | Method::HEAD) {
            return statusResponse(StatusCode::NOT_FOUND);
        }
    }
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
