//! 手机端本机回环 HTTP 网关（`127.0.0.1:0`），替代原 `apps/desktop/mobile/src/server.ts`。
//!
//! 守卫契约：
//! - 严格校验 `Host == 127.0.0.1:<port>` 及 `Origin`（若存在则必须等于 `http://127.0.0.1:<port>`）；
//! - 启动票据 `GET /?token=<token>` 常量时间核对后种下 `codaMobile=<token>; HttpOnly; SameSite=Strict; Path=/` 并 302 跳转；
//! - 其余全部请求须携带有效 `codaMobile` Cookie（常量时间比对），缺失或无效返回 401；
//! - 统一附加 `Content-Security-Policy`、`Referrer-Policy` 与缺省 `Cache-Control: no-store`；
//! - `/mcp*`、`/a2a*` 始终返回 403；`/api/mobile/*` 与 `/api/connection/*` 始终本机处理；
//!   已连接远端电脑时，仅 `/api/desktop/account/*` 与 `/api/desktop/providers/*` 留本机，其余 `/api/desktop*` 返回 403，
//!   其余 `/api/*` 经 `RemoteClient` 反向代理；未连接时严格按手机端白名单过滤后交给 `ControlRoutes`。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{exports::ExportStore, studio::StudioStateStore, update::handleUpdate};
use crate::{
    desktop::Language,
    dispatch::{LocaleService, RequestSource},
    routes::{ControlRoutes, RemoteClient, normalizedPath},
};
use axum::{
    Json,
    body::Body,
    extract::Request,
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use coda_core::gateway::{sanitizeDeviceRequest, serveStaticAsset};
use hyper::{server::conn::http1, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    convert::Infallible,
    future::Future,
    io,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, task::JoinSet};
use url::form_urlencoded;
use uuid::Uuid;

const browserProbeJs: &str = include_str!(concat!(env!("OUT_DIR"), "/browserProbe.js"));
const cspHeaderValue: &str = "frame-ancestors 'none'; object-src 'none'; base-uri 'self'";
const referrerHeaderValue: &str = "strict-origin-when-cross-origin";

static mobileLocalApiAllowlist: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^/api/(?:bot(?:/(?:state|list|create|remove|removepreview|clearLocalHistory|intro|avatar/save|model/save|members/save|dock/order|folder/(?:save|remove|move)|timer/(?:save|remove)))?|agent/(?:get|rename|message|answer)|ai/models|usage/(?:daily|activity)|diagnostics/(?:logs|recent|status|export|clear|verbose|previousExit)|ai/media/(?:models|generate|tasks/(?:status|list|cancel|recover))|assets/read|settings/(?:get|save|personalization/(?:get|save|clearmemories|embeddingmodels))|desktop/(?:account/(?:avatar/save|[^/]+)|providers/[^/]+)|workspaces/files/[^/]+)$",
    )
    .expect("valid mobile api regex")
});

#[derive(Clone)]
pub(super) struct GatewayState {
    pub publicHost: String,
    pub publicOrigin: String,
    pub token: String,
    pub webRoot: PathBuf,
    pub appVersion: String,
    pub studio: Arc<StudioStateStore>,
    pub exports: Arc<ExportStore>,
    pub remoteClient: Arc<RemoteClient>,
    pub controlRoutes: Arc<ControlRoutes>,
}

pub(super) struct BoundMobileGateway {
    listener: TcpListener,
    pub port: u16,
    pub token: String,
}

impl BoundMobileGateway {
    pub(super) async fn bind() -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let token = Uuid::new_v4().to_string();
        Ok(Self {
            listener,
            port,
            token,
        })
    }

    pub(super) async fn serve(
        self,
        state: Arc<GatewayState>,
        shutdown: impl Future<Output = ()>,
    ) -> io::Result<()> {
        let mut connections = JoinSet::new();
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                _ = &mut shutdown => break,
                accepted = self.listener.accept() => {
                    let Ok((stream, _)) = accepted else {
                        continue;
                    };
                    let connState = Arc::clone(&state);
                    connections.spawn(async move {
                        let service = service_fn(move |req: Request<hyper::body::Incoming>| {
                            let reqState = Arc::clone(&connState);
                            async move {
                                let mapped = req.map(Body::new);
                                Ok::<_, Infallible>(handleHttp(reqState, mapped).await)
                            }
                        });
                        let _ = http1::Builder::new()
                            .keep_alive(true)
                            .timer(TokioTimer::new())
                            .serve_connection(TokioIo::new(stream), service)
                            .with_upgrades()
                            .await;
                    });
                }
            }
        }
        connections.abort_all();
        while connections.join_next().await.is_some() {}
        Ok(())
    }
}

fn constantTimeEqStr(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

fn singleHeader(headers: &HeaderMap, name: header::HeaderName) -> Result<Option<&str>, ()> {
    let mut values = headers.get_all(name).iter();
    let first = values.next().map(HeaderValue::to_str).transpose().map_err(|_| ())?;
    if values.next().is_some() {
        return Err(());
    }
    Ok(first)
}

fn hasValidMobileCookie(headers: &HeaderMap, expectedToken: &str) -> bool {
    for rawHeader in headers.get_all(header::COOKIE) {
        let Ok(text) = rawHeader.to_str() else {
            continue;
        };
        for pair in text.split(';') {
            if let Some(val) = pair.trim().strip_prefix("codaMobile=")
                && constantTimeEqStr(val, expectedToken)
            {
                return true;
            }
        }
    }
    false
}

fn queryValue(query: &str, targetKey: &str) -> Option<String> {
    form_urlencoded::parse(query.as_bytes())
        .find(|(k, _)| k == targetKey)
        .map(|(_, v)| v.into_owned())
}

fn attachSecurityHeaders(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static(cspHeaderValue),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static(referrerHeaderValue),
    );
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert_with(|| HeaderValue::from_static("no-store"));
    response
}

fn chatOnlyForbidden() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "code": 403,
            "data": null,
            "message": "手机首版仅提供 Coda 聊天"
        })),
    )
        .into_response()
}

fn redirectResponse(location: &str, cookieToken: Option<&str>) -> Response {
    let mut resp = StatusCode::FOUND.into_response();
    if let Ok(loc) = HeaderValue::from_str(location) {
        resp.headers_mut().insert(header::LOCATION, loc);
    }
    if let Some(token) = cookieToken
        && let Ok(cookie) = HeaderValue::from_str(&format!(
            "codaMobile={token}; HttpOnly; SameSite=Strict; Path=/"
        ))
    {
        resp.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    resp
}

fn browserProbeHtml() -> Response {
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Coda Bot</title></head><body><script>window.codaBrowserProbe={{missing:[\"Browser capability probe\"],userAgent:navigator.userAgent}};</script><script>window.codaBrowserProbe={{missing:({browserProbeJs})(),userAgent:navigator.userAgent}};</script></body></html>"
    );
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response()
}

fn runtimeInfoResponse() -> Response {
    Json(json!({
        "runtime": "rust",
        "bun": Value::Null,
        "platform": "android",
        "arch": std::env::consts::ARCH,
        "environment": "mobile",
    }))
    .into_response()
}

async fn handleHttp(state: Arc<GatewayState>, mut req: Request) -> Response {
    let resp = dispatchHttp(&state, &mut req).await;
    let _ = req;
    attachSecurityHeaders(resp)
}

async fn dispatchHttp(state: &Arc<GatewayState>, req: &mut Request) -> Response {
    let headers = req.headers();
    let Ok(host) = singleHeader(headers, header::HOST) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    if host != Some(state.publicHost.as_str()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(origin) = singleHeader(headers, header::ORIGIN) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    if origin.is_some_and(|o| o != state.publicOrigin) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Err(status) = sanitizeDeviceRequest(req) {
        return status.into_response();
    }

    let method = req.method().clone();
    let path = req.uri().path().to_owned();
    let query = req.uri().query().unwrap_or("").to_owned();

    if method == Method::GET
        && path == "/"
        && queryValue(&query, "token").is_some_and(|t| constantTimeEqStr(&t, &state.token))
    {
        let target = if queryValue(&query, "probe").as_deref() == Some("1") {
            "/?mobile=1&probe=1".to_owned()
        } else if state.remoteClient.isRemote() {
            "/?mobile=1&remote=1".to_owned()
        } else {
            "/?mobile=1".to_owned()
        };
        return redirectResponse(&target, Some(&state.token));
    }

    if !hasValidMobileCookie(req.headers(), &state.token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    if method == Method::GET && path == "/" {
        if queryValue(&query, "probe").as_deref() == Some("1") {
            return browserProbeHtml();
        }
        if state.remoteClient.isRemote() && queryValue(&query, "remote").as_deref() != Some("1") {
            let mut pairs: Vec<(String, String)> = form_urlencoded::parse(query.as_bytes())
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .filter(|(k, _)| k != "mobile" && k != "remote")
                .collect();
            pairs.push(("mobile".into(), "1".into()));
            pairs.push(("remote".into(), "1".into()));
            let mut serializer = form_urlencoded::Serializer::new(String::new());
            for (k, v) in pairs {
                serializer.append_pair(&k, &v);
            }
            let nextQuery = serializer.finish();
            return redirectResponse(&format!("/?{nextQuery}"), None);
        }
    }

    let acceptLang = req
        .headers()
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    if let Some(normPath) = normalizedPath(&path) {
        let lowerPath = normPath.to_ascii_lowercase();
        let trimmedLower = lowerPath.strip_suffix('/').unwrap_or(&lowerPath);

        if trimmedLower == "/api/mobile/runtime" && method == Method::GET {
            return runtimeInfoResponse();
        }
        if trimmedLower == "/api/mobile/studio/state" {
            if method == Method::GET {
                return state.studio.handleGet(acceptLang.as_deref()).await;
            }
            if method == Method::POST {
                let ownedReq = takeRequest(req);
                return state.studio.handlePost(ownedReq, acceptLang.as_deref()).await;
            }
        }
        if trimmedLower == "/api/mobile/exports" && method == Method::POST {
            let ownedReq = takeRequest(req);
            return state
                .exports
                .handleCreate(ownedReq, acceptLang.as_deref())
                .await;
        }
        if let Some(rawId) = path
            .strip_suffix('/')
            .unwrap_or(&path)
            .strip_prefix("/api/mobile/exports/")
            .filter(|rest| !rest.is_empty() && !rest.contains('/'))
        {
            if method == Method::GET || method == Method::HEAD {
                return state.exports.handleGet(rawId, method == Method::HEAD).await;
            }
            if method == Method::DELETE {
                return state.exports.handleDelete(rawId).await;
            }
        }
        if trimmedLower.starts_with("/api/mobile/exports/")
            && matches!(method, Method::GET | Method::HEAD | Method::DELETE)
        {
            return StatusCode::BAD_REQUEST.into_response();
        }
        if trimmedLower == "/api/mobile/update" && method == Method::GET {
            return handleUpdate(&state.appVersion, acceptLang.as_deref()).await;
        }

        if trimmedLower == "/mcp"
            || trimmedLower.starts_with("/mcp/")
            || trimmedLower == "/a2a"
            || trimmedLower.starts_with("/a2a/")
        {
            return chatOnlyForbidden();
        }

        if trimmedLower == "/api/connection" || trimmedLower.starts_with("/api/connection/") {
            let ownedReq = takeRequest(req);
            return state
                .controlRoutes
                .handleVerified(ownedReq, RequestSource::Local, true)
                .await;
        }

        if state.remoteClient.isRemote() {
            let isApi = trimmedLower == "/api" || trimmedLower.starts_with("/api/");
            if !isApi {
                return serveStaticOrNotFound(&state.webRoot, &method, &path).await;
            }
            if trimmedLower == "/api/bot/clearlocalhistory"
                || trimmedLower.starts_with("/api/desktop/account/")
                || trimmedLower.starts_with("/api/desktop/providers/")
            {
                let ownedReq = takeRequest(req);
                return state
                    .controlRoutes
                    .handleVerified(ownedReq, RequestSource::Local, true)
                    .await;
            }
            if trimmedLower == "/api/desktop" || trimmedLower.starts_with("/api/desktop/") {
                let locale = Language.resolve(acceptLang.as_deref());
                let msg = Language.translate(&locale, "请先断开设备连接，再管理本机功能");
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "code": 403, "data": null, "message": msg })),
                )
                    .into_response();
            }
            let ownedReq = takeRequest(req);
            return state
                .remoteClient
                .handleRemoteRequest(ownedReq, &state.publicOrigin)
                .await;
        }

        let isApi = trimmedLower == "/api" || trimmedLower.starts_with("/api/");
        if isApi {
            if !mobileLocalApiAllowlist.is_match(trimmedLower) {
                return chatOnlyForbidden();
            }
            let ownedReq = takeRequest(req);
            return state
                .controlRoutes
                .handleVerified(ownedReq, RequestSource::Local, true)
                .await;
        }
        return serveStaticOrNotFound(&state.webRoot, &method, &path).await;
    }

    if path == "/api" || path.starts_with("/api/") {
        return chatOnlyForbidden();
    }
    StatusCode::NOT_FOUND.into_response()
}

fn takeRequest(req: &mut Request) -> Request {
    std::mem::replace(req, Request::new(Body::empty()))
}

async fn serveStaticOrNotFound(webRoot: &Path, method: &Method, path: &str) -> Response {
    match serveStaticAsset(webRoot.to_path_buf(), method, path).await {
        Some(resp) => resp,
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
