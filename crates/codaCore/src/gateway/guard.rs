//! 入口请求的公共验证与响应映射。网关原生分派、开发上游转发，以及经已验证连接进入的设备流量共用这一处。
#![allow(non_snake_case, non_upper_case_globals)]
use axum::{
    extract::Request,
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};

pub const internalAuthHeader: HeaderName = HeaderName::from_static("x-coda-internal-auth");
pub const trustedSourceHeader: HeaderName = HeaderName::from_static("x-coda-trusted-source");
pub const trustedScopeHeader: HeaderName = HeaderName::from_static("x-coda-trusted-scope");

const internalIdentityHeaders: &[&str] = &[
    "x-coda-lan-proxy-secret",
    "x-coda-lan-conn-id",
    "x-coda-lan-tag-device",
    "x-coda-relay-secret",
    "x-coda-relay-event",
    "x-coda-relay-control",
    "x-coda-vault-proxy-token",
    "x-coda-native-source",
    "x-coda-native-scope",
    "x-coda-trusted-source",
    "x-coda-trusted-scope",
];
const tauriWebviewOrigins: &[&str] = &[
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
];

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

pub(crate) fn unavailableResponse() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        r#"{"code":503,"data":null,"message":"服务暂时不可用，请稍后再试"}"#,
    )
        .into_response()
}

pub(crate) fn stripHopHeaders(headers: &mut HeaderMap, request: bool) -> Result<(), StatusCode> {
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

pub(super) fn singleHeader(headers: &HeaderMap, name: HeaderName) -> Result<Option<&str>, StatusCode> {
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

/// 公开入口核验后的来源信息；原生分派与旧代理都据此判断页面来源。
pub struct ValidatedRequest {
    pub origin: Option<String>,
    pub refererSuffix: Option<String>,
    pub foreignReferer: bool,
}

/// 公共请求验证：Host/Origin/Referer 核对、拒绝升级与隧道、清理 hop 头与全部内部身份头。
/// 外来请求头永远不能自行声明主人、本机或接力身份。
pub fn validateRequest(
    publicHost: &str,
    publicOrigin: &str,
    req: &mut Request,
) -> Result<ValidatedRequest, StatusCode> {
    if req.method() == Method::CONNECT
        || req.uri().authority().is_some()
        || !req.uri().path().starts_with('/')
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let headers = req.headers_mut();
    if singleHeader(headers, header::HOST)? != Some(publicHost) {
        return Err(StatusCode::FORBIDDEN);
    }
    let origin = singleHeader(headers, header::ORIGIN)?;
    if origin.is_some_and(|s| s != publicOrigin && !tauriWebviewOrigins.contains(&s)) {
        return Err(StatusCode::FORBIDDEN);
    }
    let referer = singleHeader(headers, header::REFERER)?;
    let suffix = referer
        .and_then(|s| s.strip_prefix(publicOrigin))
        .filter(|s| s.starts_with('/'));
    let validated = ValidatedRequest {
        origin: origin.map(String::from),
        refererSuffix: suffix.map(String::from),
        foreignReferer: referer.is_some() && suffix.is_none(),
    };
    // 普通路由禁止 WebSocket 升级（回环常驻流多路复用仅限专用路径 `/_coda/streamMux`，由网关入口单独校验并处理）。
    if headers.contains_key(header::UPGRADE) {
        return Err(StatusCode::BAD_REQUEST);
    }
    stripHopHeaders(headers, true)?;
    stripInternalHeaders(headers);
    Ok(validated)
}

pub(super) fn stripInternalHeaders(headers: &mut HeaderMap) {
    headers.remove(internalAuthHeader);
    for &name in internalIdentityHeaders {
        headers.remove(name);
    }
}

/// 已认证设备入站（直连配对 / 可信 LAN HTTPS / 云端接力）的公共请求清洗：
/// 与公开回环入口共用同一套请求行校验、禁隧道、hop 头与内部身份头清理，确保外来头不能自行声明主人或本机身份。
pub fn sanitizeDeviceRequest(req: &mut Request) -> Result<(), StatusCode> {
    if req.method() == Method::CONNECT
        || req.uri().authority().is_some()
        || !req.uri().path().starts_with('/')
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let headers = req.headers_mut();
    if headers.contains_key(header::UPGRADE) {
        return Err(StatusCode::BAD_REQUEST);
    }
    stripHopHeaders(headers, true)?;
    stripInternalHeaders(headers);
    Ok(())
}

pub(crate) fn statusResponse(status: StatusCode) -> Response {
    (status, status.canonical_reason().unwrap_or("")).into_response()
}

pub fn mapResponse(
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
    if !servingOrigin.is_empty()
        && let Some(location) = headers.get(header::LOCATION).and_then(|v| v.to_str().ok())
        && let Some(suffix) = location.strip_prefix(servingOrigin)
        && (suffix.is_empty() || suffix.starts_with(['/', '?', '#']))
    {
        headers.insert(
            header::LOCATION,
            format!("{publicOrigin}{suffix}").parse().unwrap(),
        );
    }
    if !servingOrigin.is_empty()
        && headers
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
