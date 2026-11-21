//! One loopback origin per Bun sidecar generation. The shell owns its lifetime.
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
use std::{future::Future, io, net::Ipv4Addr, num::NonZeroU16, sync::Arc};
use tokio::{net::TcpListener, task::JoinSet};

pub struct Gateway {
    listener: TcpListener,
    publicPort: u16,
    bunPort: NonZeroU16,
}

impl Gateway {
    /// `bunPort` comes from the host's private sidecar channel, never from HTTP.
    pub async fn bind(bunPort: NonZeroU16) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let publicPort = listener.local_addr()?.port();
        if publicPort == bunPort.get() {
            return Err(io::Error::other("Bun 上游與入口不能使用同一個埠"));
        }
        Ok(Self {
            listener,
            publicPort,
            bunPort,
        })
    }

    pub fn port(&self) -> u16 {
        self.publicPort
    }

    /// On shutdown, close old keep-alive connections and streams, not just the listener.
    pub async fn serve(self, shutdown: impl Future<Output = ()>) -> io::Result<()> {
        let publicHost = format!("127.0.0.1:{}", self.publicPort);
        let bunHost = format!("127.0.0.1:{}", self.bunPort);
        let target = Arc::new(Target {
            publicOrigin: format!("http://{publicHost}"),
            bunOrigin: format!("http://{bunHost}"),
            publicHost,
            bunHost,
            client: Client::builder(TokioExecutor::new())
                .retry_canceled_requests(false)
                .build_http(),
        });
        let app = Router::new().fallback(proxy).with_state(target);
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

struct Target {
    publicHost: String,
    publicOrigin: String,
    bunHost: String,
    bunOrigin: String,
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

fn routeRequest(target: &Target, req: &mut Request) -> Result<(), StatusCode> {
    if req.method() == Method::CONNECT
        || req.uri().authority().is_some()
        || !req.uri().path().starts_with('/')
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let headers = req.headers_mut();
    if singleHeader(headers, header::HOST)? != Some(&target.publicHost) {
        return Err(StatusCode::FORBIDDEN);
    }
    if let Some(origin) = singleHeader(headers, header::ORIGIN)? {
        if origin == target.publicOrigin {
            headers.insert(header::ORIGIN, target.bunOrigin.parse().unwrap());
        } else if !origin.is_empty() {
            return Err(StatusCode::FORBIDDEN);
        }
    }
    if let Some(referer) = singleHeader(headers, header::REFERER)? {
        let mapped = referer
            .strip_prefix(&target.publicOrigin)
            .filter(|s| s.starts_with('/'))
            .map(|suffix| format!("{}{suffix}", target.bunOrigin).parse().unwrap())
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
    headers.insert(header::HOST, target.bunHost.parse().unwrap());
    *req.uri_mut() = Uri::builder()
        .scheme("http")
        .authority(target.bunHost.as_str())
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

async fn proxy(State(target): State<Arc<Target>>, mut req: Request) -> Response {
    if let Err(status) = routeRequest(&target, &mut req) {
        return (status, status.canonical_reason().unwrap_or("")).into_response();
    }
    let Ok(mut response) = target.client.request(req).await else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            r#"{"code":503,"data":null,"message":"服务暂时不可用，请稍后再试"}"#,
        )
            .into_response();
    };
    let headers = response.headers_mut();
    if stripHopHeaders(headers, false).is_err() {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    if let Some(location) = headers.get(header::LOCATION).and_then(|v| v.to_str().ok())
        && let Some(suffix) = location.strip_prefix(&target.bunOrigin)
        && (suffix.is_empty() || suffix.starts_with(['/', '?', '#']))
    {
        headers.insert(
            header::LOCATION,
            format!("{}{suffix}", target.publicOrigin).parse().unwrap(),
        );
    }
    if headers
        .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        .is_some_and(|v| v == target.bunOrigin.as_str())
    {
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            target.publicOrigin.parse().unwrap(),
        );
    }
    response.map(Body::new)
}
