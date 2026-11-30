//! 三路入站（直连配对、可信 LAN HTTPS、云端接力）共用的受守卫路由分派器。
//!
//! 所有已鉴权设备流量统一经过这里：
//! 1. 复用公开网关的公共请求清洗（禁 CONNECT/Upgrade、清理 hop 头与内部身份头、拦截 `/_control`）；
//! 2. 校验当前执行设备状态与 `routes::guard::devicePolicy` 限权清单；
//! 3. 命中原生路由时直接在 Rust 进程内调用 `ControlRoutes::handleVerified`；
//! 4. 其余静态资源请求由随包静态页提供，未命中返回 404。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    desktop::Language,
    dispatch::{LocaleService, RequestSource},
    routes::{ControlRoutes, guard},
};
use axum::{
    Json,
    extract::Request,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use coda_core::gateway::{
    ExecutionDevice, NativeRoutes, mapResponse, sanitizeDeviceRequest, serveStaticAsset,
};
use parking_lot::RwLock;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock, Weak},
};

pub(crate) enum ForwardOriginMode<'a> {
    /// 直连配对：清除外部 Origin/Referer。
    Strip,
    /// 可信 LAN HTTPS 接力。
    ForceSameOrigin,
    /// 云端中继（保留来源字段以与调用方签名一致）。
    #[allow(dead_code)]
    RewriteTrusted(&'a str),
}

pub(crate) struct InboundRouter {
    controlRoutes: OnceLock<Weak<ControlRoutes>>,
    device: Arc<RwLock<ExecutionDevice>>,
    staticRoot: PathBuf,
    locale: Language,
}

impl InboundRouter {
    pub(crate) fn new(device: Arc<RwLock<ExecutionDevice>>, staticRoot: PathBuf) -> Self {
        Self {
            controlRoutes: OnceLock::new(),
            device,
            staticRoot,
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

        let _ = originMode;
        if controlRoutes.ownsForBun(req.method(), req.uri().path()) {
            let response = controlRoutes.handleVerified(req, source, true).await;
            return mapResponse(response, "", "", None);
        }

        if let Some(staticResp) =
            serveStaticAsset(self.staticRoot.clone(), req.method(), req.uri().path()).await
        {
            return staticResp;
        }

        self.jsonError(StatusCode::NOT_FOUND, "请求的资源不存在", acceptLang.as_deref())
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
