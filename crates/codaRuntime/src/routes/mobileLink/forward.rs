//! 三路入站（直连配对、可信 LAN HTTPS、云端接力）共用的受守卫路由分派器。
//!
//! 所有已鉴权设备流量统一经过这里：
//! 1. 复用公开网关的公共请求清洗（禁 CONNECT/Upgrade、清理 hop 头与内部身份头、拦截 `/_control`）；
//! 2. 校验当前执行设备状态与 `routes::guard::devicePolicy` 限权清单；
//! 3. 命中原生路由时直接在 Rust 进程内调用 `ControlRoutes::handleVerified`；
//! 4. 尚未原生的路径流式转发给 Bun 上游（带每代 `x-coda-internal-auth` 与可信来源头），
//!    保留 Range、SSE/NDJSON 流式背压与客户端断开即取消；Bun 不可用时为静态页提供回退。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    desktop::Language,
    dispatch::{LocaleService, RequestSource},
    routes::{ControlRoutes, guard},
};
use axum::{
    Json,
    body::Body,
    extract::Request,
    http::{HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use coda_core::gateway::{
    ExecutionDevice, GatewayUpstream, NativeRoutes, internalAuthHeader, mapResponse,
    sanitizeDeviceRequest, serveStaticAsset, trustedScopeHeader, trustedSourceHeader,
};
use hyper_util::{
    client::legacy::{Client, connect::HttpConnector},
    rt::TokioExecutor,
};
use parking_lot::RwLock;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock, Weak},
};

pub(crate) enum ForwardOriginMode<'a> {
    /// 直连配对：清除外部 Origin/Referer，避免触发 Bun 连接层的同源拒绝。
    Strip,
    /// 可信 LAN HTTPS 接力：与旧 `cloudRelay.ts` 一致，转发给 Bun 时设为同源。
    ForceSameOrigin,
    /// 云端中继：只保留匹配当前中继服务地址的 Origin/Referer，其余一律清除。
    RewriteTrusted(&'a str),
}

pub(crate) struct InboundRouter {
    controlRoutes: OnceLock<Weak<ControlRoutes>>,
    upstream: Arc<OnceLock<GatewayUpstream>>,
    device: Arc<RwLock<ExecutionDevice>>,
    staticRoot: PathBuf,
    client: Client<HttpConnector, Body>,
    locale: Language,
}

impl InboundRouter {
    pub(crate) fn new(
        upstream: Arc<OnceLock<GatewayUpstream>>,
        device: Arc<RwLock<ExecutionDevice>>,
        staticRoot: PathBuf,
    ) -> Self {
        Self {
            controlRoutes: OnceLock::new(),
            upstream,
            device,
            staticRoot,
            client: Client::builder(TokioExecutor::new())
                .retry_canceled_requests(false)
                .build_http(),
            locale: Language,
        }
    }

    pub(crate) fn attachControlRoutes(&self, routes: &Arc<ControlRoutes>) {
        let _ = self.controlRoutes.set(Arc::downgrade(routes));
    }

    pub(crate) fn jsonError(&self, status: StatusCode, message: &str, acceptLang: Option<&str>) -> Response {
        self.jsonEnvelope(status, status.as_u16(), Value::Null, message, acceptLang)
    }

    pub(crate) fn jsonOk(&self, data: Value, message: &str, acceptLang: Option<&str>) -> Response {
        self.jsonEnvelope(StatusCode::OK, 200, data, message, acceptLang)
    }

    pub(crate) fn jsonBadRequest(
        &self,
        data: Value,
        message: &str,
        acceptLang: Option<&str>,
    ) -> Response {
        self.jsonEnvelope(StatusCode::BAD_REQUEST, 400, data, message, acceptLang)
    }

    fn jsonEnvelope(
        &self,
        status: StatusCode,
        code: u16,
        data: Value,
        message: &str,
        acceptLang: Option<&str>,
    ) -> Response {
        let lang = self.locale.resolve(acceptLang);
        let translated = self.locale.translate(&lang, message);
        let mut resp = (
            status,
            Json(json!({
                "code": code,
                "data": data,
                "message": translated,
            })),
        )
            .into_response();
        let headers = resp.headers_mut();
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("*"),
        );
        headers.append(header::VARY, HeaderValue::from_static("Accept-Language"));
        if let Ok(v) = HeaderValue::from_str(&lang) {
            headers.insert(header::CONTENT_LANGUAGE, v);
        }
        resp
    }

    pub(crate) async fn dispatch(
        &self,
        mut req: Request,
        source: RequestSource,
        originMode: ForwardOriginMode<'_>,
    ) -> Response {
        let acceptLang = req
            .headers()
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);

        if let Err(status) = sanitizeDeviceRequest(&mut req) {
            return self.jsonError(status, "请求格式无效", acceptLang.as_deref());
        }

        // 双重拦截私有控制入口（覆盖编码与大小写写法）。
        let rawPath = req.uri().path();
        if isControlPath(rawPath) {
            return self.jsonError(
                StatusCode::FORBIDDEN,
                "共享连接不能访问本机管理接口",
                acceptLang.as_deref(),
            );
        }

        let Some(controlRoutes) = self.controlRoutes.get().and_then(Weak::upgrade) else {
            return self.jsonError(
                StatusCode::SERVICE_UNAVAILABLE,
                "服务暂时不可用，请稍后再试",
                acceptLang.as_deref(),
            );
        };

        match *self.device.read() {
            ExecutionDevice::Switching => {
                return controlRoutes.switching(acceptLang.as_deref());
            }
            ExecutionDevice::Remote => {
                return self.jsonError(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "当前设备已连接其他电脑，暂不可提供共享访问",
                    acceptLang.as_deref(),
                );
            }
            ExecutionDevice::Local | ExecutionDevice::Unknown => {}
        }

        // 统一设备限权守卫：无论后续命中原生路由还是转发给 Bun，都先在此处拦截。
        if let Err(err) = guard::devicePolicy(
            &source,
            req.method(),
            req.uri().path(),
            req.uri().query(),
        ) {
            return self.jsonError(err.status, &err.message, acceptLang.as_deref());
        }

        if controlRoutes.ownsForBun(req.method(), req.uri().path()) {
            let response = controlRoutes.handleVerified(req, source, true).await;
            return mapResponse(response, "", "", None);
        }

        // 尚未原生的路径：若 Bun 上游存在，流式转发并附带已认证来源；否则尝试提供随包静态资源。
        if let Some((bunPort, internalAuth)) = self.upstream.get().and_then(GatewayUpstream::endpoint)
        {
            return self
                .forwardToBun(req, source, originMode, bunPort, internalAuth, acceptLang.as_deref())
                .await;
        }

        if let Some(staticResp) =
            serveStaticAsset(self.staticRoot.clone(), req.method(), req.uri().path()).await
        {
            return staticResp;
        }

        self.jsonError(
            StatusCode::SERVICE_UNAVAILABLE,
            "服务暂时不可用，请稍后再试",
            acceptLang.as_deref(),
        )
    }

    async fn forwardToBun(
        &self,
        mut req: Request,
        source: RequestSource,
        originMode: ForwardOriginMode<'_>,
        bunPort: u16,
        internalAuth: Option<String>,
        acceptLang: Option<&str>,
    ) -> Response {
        let bunHost = format!("127.0.0.1:{bunPort}");
        let bunOrigin = format!("http://{bunHost}");

        let headers = req.headers_mut();
        match originMode {
            ForwardOriginMode::Strip => {
                headers.remove(header::ORIGIN);
                headers.remove(header::REFERER);
            }
            ForwardOriginMode::ForceSameOrigin => {
                if let Ok(v) = HeaderValue::from_str(&bunOrigin) {
                    headers.insert(header::ORIGIN, v);
                }
                if let Ok(v) = HeaderValue::from_str(&format!("{bunOrigin}/")) {
                    headers.insert(header::REFERER, v);
                }
            }
            ForwardOriginMode::RewriteTrusted(trusted) => {
                rewriteTrustedHeader(headers, header::ORIGIN, trusted, &bunOrigin);
                rewriteTrustedHeader(headers, header::REFERER, trusted, &bunOrigin);
            }
        }

        if let Some(ref token) = internalAuth {
            match HeaderValue::from_str(token) {
                Ok(val) => {
                    headers.insert(internalAuthHeader, val);
                }
                Err(_) => {
                    return self.jsonError(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "服务暂时不可用，请稍后再试",
                        acceptLang,
                    );
                }
            }
        }

        match &source {
            RequestSource::Paired(deviceId) => {
                headers.insert(trustedSourceHeader, HeaderValue::from_static("paired"));
                if let Ok(val) = HeaderValue::from_str(deviceId) {
                    headers.insert(trustedScopeHeader, val);
                } else {
                    return self.jsonError(StatusCode::FORBIDDEN, "设备身份不可用", acceptLang);
                }
            }
            RequestSource::Relay(scope) => {
                headers.insert(trustedSourceHeader, HeaderValue::from_static("relay"));
                if let Ok(val) = HeaderValue::from_str(scope) {
                    headers.insert(trustedScopeHeader, val);
                } else {
                    return self.jsonError(StatusCode::FORBIDDEN, "设备身份不可用", acceptLang);
                }
            }
            RequestSource::Local => {
                return self.jsonError(StatusCode::FORBIDDEN, "设备身份不可用", acceptLang);
            }
        }

        let Ok(hostVal) = HeaderValue::from_str(&bunHost) else {
            return self.jsonError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "服务暂时不可用，请稍后再试",
                acceptLang,
            );
        };
        headers.insert(header::HOST, hostVal);

        let Some(pathAndQuery) = req.uri().path_and_query().cloned() else {
            return self.jsonError(StatusCode::BAD_REQUEST, "请求路径无效", acceptLang);
        };
        let Ok(upstreamUri) = Uri::builder()
            .scheme("http")
            .authority(bunHost.as_str())
            .path_and_query(pathAndQuery)
            .build()
        else {
            return self.jsonError(StatusCode::BAD_REQUEST, "请求路径无效", acceptLang);
        };
        *req.uri_mut() = upstreamUri;

        let Ok(upstreamResp) = self.client.request(req).await else {
            return self.jsonError(
                StatusCode::SERVICE_UNAVAILABLE,
                "服务暂时不可用，请稍后再试",
                acceptLang,
            );
        };

        let mut response = mapResponse(upstreamResp.map(Body::new), "", &bunOrigin, None);
        // 若 bunOrigin 重定向根路径导致 Location 变空，归一化为 "/"。
        if response
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            == Some("")
        {
            response
                .headers_mut()
                .insert(header::LOCATION, HeaderValue::from_static("/"));
        }
        response
    }
}

fn rewriteTrustedHeader(
    headers: &mut axum::http::HeaderMap,
    name: header::HeaderName,
    trusted: &str,
    bunOrigin: &str,
) {
    let existing = headers
        .get(&name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    headers.remove(&name);
    if let Some(raw) = existing
        && !trusted.is_empty()
        && (raw == trusted
            || raw
                .strip_prefix(trusted)
                .is_some_and(|rest| rest.starts_with('/')))
    {
        let rewritten = format!("{bunOrigin}{}", &raw[trusted.len()..]);
        if let Ok(val) = HeaderValue::from_str(&rewritten) {
            headers.insert(name, val);
        }
    }
}

fn isControlPath(rawPath: &str) -> bool {
    if rawPath
        .split('/')
        .nth(1)
        .is_some_and(|seg| seg.eq_ignore_ascii_case("_control"))
    {
        return true;
    }
    let Some(norm) = guard::normalizedPath(rawPath) else {
        return true;
    };
    norm == "/_control"
        || norm.starts_with("/_control/")
        || norm
            .split('/')
            .nth(1)
            .is_some_and(|seg| seg.starts_with("__coda_"))
}
