//! 远端客户端反向代理（直连配对 TLS + 同账号局域网/云端自适应接力）与本机降级错误页。
//!
//! 规则：
//! - 拦截本机专属路径（`/api/desktop/*`、`/api/mobilelink/*`、`/mcp`、`/a2a`），绝不转发给远端；
//! - 256 KiB 以内请求体可缓冲重放（支持 LAN 握手失败或入口拒绝时零副作用回退云端中继与 401/503 单次重试），
//!   大于 256 KiB 或分块上传保持流式透传；
//! - 响应过滤 hop 头与上游安全头（保留素材响应的 `Content-Security-Policy: sandbox`），
//!   校验并重写同源 `Location`（拒绝跨站重定向），并拦截凭据回显；
//! - 首页连接失败时返回本机 200 HTML 恢复页（含“重试”与“断开并独立运行”按钮，且通知桌面外壳结束启动页）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    runtime::{RemoteClient, formatHostHeader},
    store::{DirectRemoteConnection, RelayRemoteConnection, RemoteConnection, buildLanCandidates, isHttpsLanAddress, isSameOriginAddress, relayServerUrl},
};
use crate::{
    desktop::Language,
    dispatch::LocaleService,
    routes::guard,
};
use axum::{
    Json,
    body::{Body, to_bytes},
    extract::Request,
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use coda_core::{
    desktopAccount::sameAccountSnapshot,
    lanTls::client::{
        ProxyRequestBody, responseIdleTimeout, sendHttpsRequest, streamFilteredIncoming,
    },
};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use url::Url;

const maxReplayableBodyBytes: usize = 256 * 1024;
const directConnectTimeout: Duration = Duration::from_secs(10);
const lanConnectTimeout: Duration = Duration::from_secs(2);
const lanEmptyBodyHeaderTimeout: Duration = Duration::from_secs(3);
const upstreamHeaderTimeout: Duration = Duration::from_secs(20);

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

fn matchesPrefix(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn isBlockedLocalPrefixWhenRemote(normPath: &str) -> bool {
    matchesPrefix(normPath, "/api/connection")
        || matchesPrefix(normPath, "/api/desktop")
        || matchesPrefix(normPath, "/api/mobilelink")
        || matchesPrefix(normPath, "/mcp")
        || matchesPrefix(normPath, "/a2a")
}

fn collectNominatedHeaders(headers: &HeaderMap) -> Vec<String> {
    let mut nominated = Vec::new();
    for val in headers.get_all(header::CONNECTION) {
        if let Ok(s) = val.to_str() {
            for token in s.split(',') {
                let lower = token.trim().to_ascii_lowercase();
                if !lower.is_empty() && lower != "close" {
                    nominated.push(lower);
                }
            }
        }
    }
    nominated
}

fn sanitizeProxyRequestHeaders(incoming: &HeaderMap) -> HeaderMap {
    let nominated = collectNominatedHeaders(incoming);
    let mut out = HeaderMap::new();
    for (name, value) in incoming.iter() {
        let lower = name.as_str().to_ascii_lowercase();
        let skip = hopHeaders.contains(&lower.as_str())
            || nominated.iter().any(|n| n == &lower)
            || matches!(
                lower.as_str(),
                "cookie"
                    | "host"
                    | "origin"
                    | "referer"
                    | "forwarded"
                    | "content-length"
                    | "accept-encoding"
                    | "authorization"
                    | "x-coda-desktop"
                    | "x-coda-local-client"
                    | "x-coda-device-token"
                    | "x-coda-internal-auth"
                    | "x-coda-trusted-source"
                    | "x-coda-trusted-scope"
                    | "x-coda-lan-proxy-secret"
                    | "x-coda-lan-conn-id"
                    | "x-coda-lan-tag-device"
                    | "x-coda-relay-secret"
                    | "x-coda-relay-event"
                    | "x-coda-relay-control"
                    | "x-coda-vault-proxy-token"
                    | "x-coda-native-source"
                    | "x-coda-native-scope"
            )
            || lower.starts_with("x-forwarded-");
        if skip {
            continue;
        }
        out.append(name.clone(), value.clone());
    }
    out.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    out
}

fn singleContentLength(headers: &HeaderMap) -> Option<usize> {
    let mut iter = headers.get_all(header::CONTENT_LENGTH).iter();
    let first = iter.next()?.to_str().ok()?.trim().parse::<usize>().ok()?;
    if iter.next().is_some() {
        return None;
    }
    Some(first)
}

async fn extractProxyBody(
    method: &Method,
    headers: &HeaderMap,
    body: Body,
) -> Result<ProxyRequestBody, StatusCode> {
    let hasTe = headers.contains_key(header::TRANSFER_ENCODING);
    let hasCl = headers.contains_key(header::CONTENT_LENGTH);
    if !hasTe
        && let Some(len) = singleContentLength(headers)
        && len <= maxReplayableBodyBytes
    {
        let bytes = to_bytes(body, maxReplayableBodyBytes)
            .await
            .map_err(|err| {
                if std::error::Error::source(&err)
                    .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
                {
                    StatusCode::PAYLOAD_TOO_LARGE
                } else {
                    StatusCode::BAD_REQUEST
                }
            })?;
        return Ok(ProxyRequestBody::Buffered(bytes));
    }
    if !hasTe && !hasCl && matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return Ok(ProxyRequestBody::Buffered(bytes::Bytes::new()));
    }
    Ok(ProxyRequestBody::Stream(body))
}

fn escapeHtml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn showConnectionError(message: &str, page: bool, acceptLang: Option<&str>) -> Response {
    let locale = Language.resolve(acceptLang);
    let translated = Language.translate(&locale, message);
    if !page {
        let mut resp = (StatusCode::BAD_GATEWAY, Json(json!({ "message": translated }))).into_response();
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return resp;
    }
    let title = escapeHtml(&Language.translate(&locale, "连接未完成"));
    let bodyMsg = escapeHtml(&translated);
    let retry = escapeHtml(&Language.translate(&locale, "重试"));
    let disconnect = escapeHtml(&Language.translate(&locale, "断开并独立运行"));
    let failure = escapeHtml(&Language.translate(&locale, "切换失败，请重试"));
    let safeLocale = escapeHtml(&locale);
    let html = format!(
        r#"<!doctype html><html lang="{safeLocale}" dir="ltr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Coda Bot</title><style>body{{font:16px system-ui;background:#fff;color:#303133;text-align:center;padding:8vh 24px}}button{{padding:12px 20px;margin:12px;border:1px solid #dcdfe6;border-radius:8px;background:#fff;color:#409eff;font:inherit;cursor:pointer}}</style></head><body><h2>{title}</h2><p>{bodyMsg}</p><button onclick="location.reload()">{retry}</button><button data-error="{failure}" onclick="this.disabled=true;fetch('/api/connection/disconnect',{{method:'POST',headers:{{'x-coda-workspace':'1','Accept-Language':'{safeLocale}'}}}}).then(async r=>{{if(!r.ok)throw Error();const d=await r.json();if(d.restart==='mobile')location.href='coda://restart';else if(d.restart==='reload')location.href=new URLSearchParams(location.search).get('mobile')==='1'?'/?mobile=1':'/?desktop=1'}}).catch(()=>{{this.disabled=false;alert(this.dataset.error)}})">{disconnect}</button><script>if(new URLSearchParams(location.search).get("desktop")==="1"){{if(window.top===window&&location.pathname==="/")Object.defineProperty(window,"__codaDesktopPage",{{value:Object.freeze({{id:crypto.randomUUID(),ready:"failed",leave:"",approved:false}})}});fetch("/api/desktop/ready",{{method:"POST",headers:{{"x-coda-desktop":"1","Content-Type":"application/json"}},body:JSON.stringify({{failed:true}})}}).catch(()=>{{}});}}</script></body></html>"#
    );
    let mut resp = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn localForbidden(acceptLang: Option<&str>) -> Response {
    let locale = Language.resolve(acceptLang);
    let msg = Language.translate(&locale, "请先断开设备连接，再管理本机功能");
    let mut resp = (StatusCode::FORBIDDEN, Json(json!({ "message": msg }))).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

struct ResponseMapping<'a> {
    isRoot: bool,
    localOrigin: &'a str,
    targetBaseOrigin: &'a str,
    connectionOrigin: &'a str,
    acceptLang: Option<&'a str>,
}

fn finishUpstreamResponse(
    status: StatusCode,
    upstreamHeaders: HeaderMap,
    upstreamBody: Body,
    mapping: ResponseMapping<'_>,
) -> Response {
    let ResponseMapping {
        isRoot,
        localOrigin,
        targetBaseOrigin,
        connectionOrigin,
        acceptLang,
    } = mapping;
    if isRoot && status.as_u16() >= 400 {
        let msg = if status == StatusCode::UNAUTHORIZED {
            "连接已失效，请切回本机后重新连接。"
        } else {
            "服务器暂时不可用。"
        };
        return showConnectionError(msg, true, acceptLang);
    }

    let mut rewrittenLocation: Option<String> = None;
    if let Some(rawLoc) = upstreamHeaders
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
    {
        let resolved = Url::parse(targetBaseOrigin)
            .ok()
            .and_then(|base| base.join(rawLoc).ok());
        let Some(redirect) = resolved else {
            return showConnectionError(
                "服务器返回了其他地址，请重新连接。",
                isRoot,
                acceptLang,
            );
        };
        let redOrigin = redirect.origin().ascii_serialization();
        if !isSameOriginAddress(&redOrigin, targetBaseOrigin)
            && !isSameOriginAddress(&redOrigin, connectionOrigin)
        {
            return showConnectionError(
                "服务器返回了其他地址，请重新连接。",
                isRoot,
                acceptLang,
            );
        }
        let Some(normTarget) = guard::normalizedPath(redirect.path()) else {
            return showConnectionError(
                "服务器返回了其他地址，请重新连接。",
                isRoot,
                acceptLang,
            );
        };
        if isBlockedLocalPrefixWhenRemote(&normTarget) {
            return showConnectionError(
                "服务器返回了其他地址，请重新连接。",
                isRoot,
                acceptLang,
            );
        }
        let mut nextLoc = format!("{localOrigin}{}", redirect.path());
        if let Some(q) = redirect.query() {
            nextLoc.push('?');
            nextLoc.push_str(q);
        }
        if let Some(f) = redirect.fragment() {
            nextLoc.push('#');
            nextLoc.push_str(f);
        }
        rewrittenLocation = Some(nextLoc);
    }

    let nominated = collectNominatedHeaders(&upstreamHeaders);
    let mut outHeaders = HeaderMap::new();
    for (name, value) in upstreamHeaders.iter() {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "location" {
            continue;
        }
        // 上游页面 CSP 不转发，唯独保留素材隔离策略 `sandbox`。
        if lower == "content-security-policy" {
            if value.to_str().ok().map(str::trim) == Some("sandbox") {
                outHeaders.append(name.clone(), value.clone());
            }
            continue;
        }
        let skip = hopHeaders.contains(&lower.as_str())
            || nominated.iter().any(|n| n == &lower)
            || matches!(
                lower.as_str(),
                "set-cookie"
                    | "cache-control"
                    | "strict-transport-security"
                    | "referrer-policy"
                    | "content-security-policy-report-only"
                    | "access-control-allow-origin"
                    | "access-control-allow-credentials"
                    | "access-control-allow-headers"
                    | "access-control-allow-methods"
                    | "access-control-expose-headers"
                    | "x-coda-account-proxy-error"
                    | "x-coda-provider-proxy-error"
                    | "x-coda-relay-reject"
                    | "x-relay-offline"
            );
        if skip {
            continue;
        }
        outHeaders.append(name.clone(), value.clone());
    }
    if let Some(loc) = rewrittenLocation
        && let Ok(val) = HeaderValue::from_str(&loc)
    {
        outHeaders.insert(header::LOCATION, val);
    }
    outHeaders.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));

    let mut resp = Response::new(upstreamBody);
    *resp.status_mut() = status;
    *resp.headers_mut() = outHeaders;
    resp
}

impl RemoteClient {
    pub async fn handleRemoteRequest(
        self: &Arc<Self>,
        req: Request,
        publicOrigin: &str,
    ) -> Response {
        self.requestForDevice(req, publicOrigin, None).await
    }

    pub(crate) async fn requestForDevice(
        self: &Arc<Self>,
        req: Request,
        publicOrigin: &str,
        target: Option<&str>,
    ) -> Response {
        let acceptLang = req
            .headers()
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let rawPath = req.uri().path();
        let isRoot = rawPath == "/";

        let Some(normPath) = guard::normalizedPath(rawPath) else {
            return localForbidden(acceptLang.as_deref());
        };
        if isBlockedLocalPrefixWhenRemote(&normPath) {
            return localForbidden(acceptLang.as_deref());
        }

        let Some(connection) = self.state.lock().active.clone() else {
            return showConnectionError("当前未连接远端设备。", isRoot, acceptLang.as_deref());
        };

        if let Some(id) = target
            && !matches!(&connection, RemoteConnection::Relay(r) if r.deviceId == id)
        {
            return (StatusCode::CONFLICT, Json(json!({"message":"连接的电脑已变化，请重新打开"}))).into_response();
        }

        let pathAndQuery = req
            .uri()
            .path_and_query()
            .map(|pq| pq.as_str().to_owned())
            .unwrap_or_else(|| "/".to_owned());
        let (parts, body) = req.into_parts();
        let method = parts.method;
        let isSafeMethod = matches!(method, Method::GET | Method::HEAD | Method::OPTIONS);
        let incomingHeaders = parts.headers;
        let proxyBody = match extractProxyBody(&method, &incomingHeaders, body).await {
            Ok(b) => b,
            Err(status) => {
                let msg = if status == StatusCode::PAYLOAD_TOO_LARGE {
                    "请求正文过大"
                } else {
                    "读取请求正文失败"
                };
                let mut resp = (status, Json(json!({ "message": msg }))).into_response();
                resp.headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                return resp;
            }
        };

        match connection {
            RemoteConnection::Direct(direct) => {
                self.proxyDirect(
                    &direct,
                    &method,
                    &pathAndQuery,
                    &incomingHeaders,
                    proxyBody,
                    isRoot,
                    publicOrigin,
                    acceptLang.as_deref(),
                )
                .await
            }
            RemoteConnection::Relay(relay) => {
                self.proxyRelay(
                    relay,
                    &method,
                    &pathAndQuery,
                    &incomingHeaders,
                    proxyBody,
                    isSafeMethod,
                    isRoot,
                    publicOrigin,
                    acceptLang.as_deref(),
                )
                .await
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn proxyDirect(
        &self,
        direct: &DirectRemoteConnection,
        method: &Method,
        pathAndQuery: &str,
        incomingHeaders: &HeaderMap,
        body: ProxyRequestBody,
        isRoot: bool,
        localOrigin: &str,
        acceptLang: Option<&str>,
    ) -> Response {
        let Ok(targetUrl) = Url::parse(&direct.url) else {
            return showConnectionError(
                "无法验证对方设备的加密连接，请重新扫码或输入配对码连接。",
                isRoot,
                acceptLang,
            );
        };
        let Ok(tlsTarget) = self.directTlsTarget(direct) else {
            return showConnectionError(
                "无法验证对方设备的加密连接，请重新扫码或输入配对码连接。",
                isRoot,
                acceptLang,
            );
        };

        let mut headers = sanitizeProxyRequestHeaders(incomingHeaders);
        let Some(hostStr) = formatHostHeader(&targetUrl) else {
            return showConnectionError("连接地址无效。", isRoot, acceptLang);
        };
        if let Ok(v) = HeaderValue::from_str(&hostStr) {
            headers.insert(header::HOST, v);
        }
        if let Ok(v) = HeaderValue::from_str(&direct.url) {
            headers.insert(header::ORIGIN, v);
        }
        if let Ok(v) = HeaderValue::from_str(&format!("{}/", direct.url)) {
            headers.insert(header::REFERER, v);
        }
        if let Ok(v) = HeaderValue::from_str(direct.token.as_str()) {
            headers.insert(HeaderName::from_static("x-coda-device-token"), v);
        }
        if let Ok(v) = HeaderValue::from_str(&self.localDeviceId) {
            headers.insert(HeaderName::from_static("x-coda-client-id"), v);
        }
        if let Ok(v) = HeaderValue::from_str(self.appVersion.as_deref().unwrap_or("")) {
            headers.insert(HeaderName::from_static("x-coda-app-version"), v);
        }
        match body.bufferedLen() {
            Some(len) if len > 0 || matches!(*method, Method::POST | Method::PUT | Method::PATCH) => {
                if let Ok(v) = HeaderValue::from_str(&len.to_string()) {
                    headers.insert(header::CONTENT_LENGTH, v);
                }
            }
            Some(_) => {}
            None => {
                if !incomingHeaders.contains_key(header::TRANSFER_ENCODING)
                    && let Some(rawLen) = incomingHeaders
                        .get(header::CONTENT_LENGTH)
                        .and_then(|v| v.to_str().ok())
                        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                    && let Ok(v) = HeaderValue::from_str(rawLen)
                {
                    headers.insert(header::CONTENT_LENGTH, v);
                }
            }
        }

        let upstream = match sendHttpsRequest(
            &targetUrl,
            tlsTarget,
            method,
            pathAndQuery,
            headers,
            body,
            directConnectTimeout,
            upstreamHeaderTimeout,
        )
        .await
        {
            Ok(resp) => resp,
            Err(_) => {
                return showConnectionError(
                    "无法连接服务器，请检查电脑是否运行、网络和防火墙设置。",
                    isRoot,
                    acceptLang,
                );
            }
        };

        let tokenForFilter = (*direct.token).clone();
        let idleTimeout = responseIdleTimeout(upstream.headers());
        let (status, respHeaders, respBody) =
            match streamFilteredIncoming(upstream, Some(tokenForFilter), idleTimeout) {
                Ok(parts) => parts,
                Err(_) => {
                    return showConnectionError(
                        "上游响应包含敏感凭据，已拦截。",
                        isRoot,
                        acceptLang,
                    );
                }
            };

        if status.as_u16() < 500 && status != StatusCode::UNAUTHORIZED {
            self.markProxySuccess(None);
        }

        finishUpstreamResponse(
            status,
            respHeaders,
            respBody,
            ResponseMapping {
                isRoot,
                localOrigin,
                targetBaseOrigin: &direct.url,
                connectionOrigin: &direct.url,
                acceptLang,
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    async fn proxyRelay(
        self: &Arc<Self>,
        mut relay: RelayRemoteConnection,
        method: &Method,
        pathAndQuery: &str,
        incomingHeaders: &HeaderMap,
        mut body: ProxyRequestBody,
        isSafeMethod: bool,
        isRoot: bool,
        localOrigin: &str,
        acceptLang: Option<&str>,
    ) -> Response {
        let Some(account) = self.account.clone() else {
            return showConnectionError(
                "登录状态已失效，请切回本机重新登录账号。",
                isRoot,
                acceptLang,
            );
        };
        let snapshot = match account.currentAccount().await {
            Ok(view) if view.signedIn && view.snapshot.is_some() => view.snapshot.unwrap(),
            Ok(_) => {
                return showConnectionError(
                    "登录状态已失效，请切回本机重新登录账号。",
                    isRoot,
                    acceptLang,
                );
            }
            Err(err) => {
                let msg = if matches!(err.status(), 401 | 403) {
                    "登录状态已失效，请切回本机重新登录账号。"
                } else {
                    "网络暂时不可用，正在恢复接力连接，请稍后重试。"
                };
                return showConnectionError(msg, isRoot, acceptLang);
            }
        };

        if let Ok(freshOrigin) = account.relayOrigin().await
            && let Ok(validOrigin) = relayServerUrl(&freshOrigin)
            && validOrigin != relay.url
        {
            relay.url = validOrigin.clone();
            let mut st = self.state.lock();
            if let Some(RemoteConnection::Relay(ref mut r)) = st.active
                && r.deviceId == relay.deviceId
            {
                r.url = validOrigin;
            }
        }

        let trustedLanCert = relay.trustedLanCertificate(&snapshot);
        if trustedLanCert.is_none() {
            self.clearActiveLanUrl();
            let me = Arc::clone(self);
            tokio::spawn(async move {
                me.refreshConnection().await;
            });
        }

        if account.assertAccountSnapshot(&snapshot).await.is_err() {
            return showConnectionError("登录账号已变化，请重新连接。", isRoot, acceptLang);
        }

        let mut baseHeaders = sanitizeProxyRequestHeaders(incomingHeaders);
        if let Ok(v) = HeaderValue::from_str(&relay.deviceId) {
            baseHeaders.insert(HeaderName::from_static("x-coda-relay-device"), v);
        }
        self.clientMeta().appendRelayHeaders(&mut baseHeaders);
        // 保留大文件流式上传的 Content-Length 供内部代理透传。
        if !body.isBuffered()
            && !incomingHeaders.contains_key(header::TRANSFER_ENCODING)
            && let Some(rawLen) = incomingHeaders.get(header::CONTENT_LENGTH)
        {
            baseHeaders.insert(header::CONTENT_LENGTH, rawLen.clone());
        }

        let mut initialLanUrl = if trustedLanCert.is_some() {
            self.state
                .lock()
                .activeLanUrl
                .clone()
                .filter(|u| isHttpsLanAddress(u))
        } else {
            None
        };
        if let Some(ref cert) = trustedLanCert
            && initialLanUrl.is_none()
        {
            let candidates =
                buildLanCandidates(Some(&relay.name), &relay.lanAddresses, None, false);
            if !candidates.is_empty() {
                if self.shouldWaitInitialLanProbe() {
                    if let Some(hit) = self
                        .runActiveLanProbe(&candidates, cert, &snapshot, false, None)
                        .await
                    {
                        initialLanUrl = Some(hit.url);
                    }
                } else {
                    let me = Arc::clone(self);
                    let certClone = cert.clone();
                    let snapClone = snapshot.clone();
                    tokio::spawn(async move {
                        let _ = me
                            .runActiveLanProbe(&candidates, &certClone, &snapClone, false, None)
                            .await;
                    });
                }
            }
        }

        let canReplay = body.isBuffered();
        // 每个请求跨 LAN→Cloud 回退、401 刷新与 503 唤醒合计最多重放一次，避免非幂等写请求重复提交。
        let mut replayed = false;

        // 1. 尝试可信局域网直连（失败且未产生写副作用时自动无缝回退云端中继）。
        if let (Some(lanUrl), Some(certPem)) = (initialLanUrl, trustedLanCert) {
            let lanBody = if canReplay {
                body.tryClone().unwrap_or_else(|| {
                    std::mem::replace(&mut body, ProxyRequestBody::Buffered(bytes::Bytes::new()))
                })
            } else {
                std::mem::replace(&mut body, ProxyRequestBody::Buffered(bytes::Bytes::new()))
            };
            let headerTimeout = if lanBody.isEmpty() {
                lanEmptyBodyHeaderTimeout
            } else {
                upstreamHeaderTimeout
            };
            match account
                .sendRelayLanRequest(
                    &lanUrl,
                    &relay.deviceId,
                    &certPem,
                    &snapshot,
                    method,
                    pathAndQuery,
                    &baseHeaders,
                    lanBody,
                    lanConnectTimeout,
                    headerTimeout,
                )
                .await
            {
                Ok(upstream) => {
                    let isLanReject = upstream
                        .headers
                        .get("x-coda-relay-reject")
                        .and_then(|v| v.to_str().ok())
                        == Some("1");
                    if isLanReject && canReplay && !replayed {
                        replayed = true;
                        self.clearActiveLanUrl();
                        if upstream.status == StatusCode::UNAUTHORIZED {
                            let stillSame = account
                                .currentAccount()
                                .await
                                .ok()
                                .and_then(|v| v.snapshot)
                                .is_some_and(|s| sameAccountSnapshot(&s, &snapshot));
                            if !stillSame {
                                return showConnectionError(
                                    "登录账号已变化，请重新连接。",
                                    isRoot,
                                    acceptLang,
                                );
                            }
                        }
                        // 回退到下方云端中继分支。
                    } else {
                        if upstream.status.as_u16() < 500
                            && upstream.status != StatusCode::UNAUTHORIZED
                        {
                            self.markProxySuccess(Some(&lanUrl));
                        }
                        return finishUpstreamResponse(
                            upstream.status,
                            upstream.headers,
                            upstream.body,
                            ResponseMapping {
                                isRoot,
                                localOrigin,
                                targetBaseOrigin: &upstream.baseOrigin,
                                connectionOrigin: &relay.url,
                                acceptLang,
                            },
                        );
                    }
                }
                Err(err) => {
                    if err.accountInvalid {
                        return showConnectionError(
                            "登录账号已变化，请重新连接。",
                            isRoot,
                            acceptLang,
                        );
                    }
                    self.clearActiveLanUrl();
                    let me = Arc::clone(self);
                    tokio::spawn(async move {
                        me.refreshConnection().await;
                    });
                    if !(canReplay && !replayed && (isSafeMethod || err.beforeRequestSent)) {
                        return showConnectionError(
                            "无法连接服务器，请检查电脑是否运行、网络和防火墙设置。",
                            isRoot,
                            acceptLang,
                        );
                    }
                    replayed = true;
                    // 允许安全重放：继续走云端中继。
                }
            }
        }

        // 2. 云端中继（与 LAN 回退共用最多 1 次重放额度；非安全方法 503 仅在中继入口明确标明 x-relay-offline: 1 时唤醒重放）。
        loop {
            let allowRetryThisRound = canReplay && !replayed;
            let attemptBody = if allowRetryThisRound {
                body.tryClone().unwrap_or_else(|| {
                    std::mem::replace(&mut body, ProxyRequestBody::Buffered(bytes::Bytes::new()))
                })
            } else {
                std::mem::replace(&mut body, ProxyRequestBody::Buffered(bytes::Bytes::new()))
            };
            match account
                .sendRelayCloudRequest(
                    method,
                    pathAndQuery,
                    &baseHeaders,
                    attemptBody,
                    &snapshot,
                    Arc::clone(&self.caVerifier),
                    upstreamHeaderTimeout,
                    allowRetryThisRound,
                )
                .await
            {
                Ok(upstream) => {
                    if upstream.didRetry {
                        replayed = true;
                    }
                    if upstream.status == StatusCode::UNAUTHORIZED {
                        return showConnectionError(
                            "登录状态已失效，请切回本机重新登录账号。",
                            isRoot,
                            acceptLang,
                        );
                    }
                    let isRelayOffline = upstream
                        .headers
                        .get("x-relay-offline")
                        .and_then(|v| v.to_str().ok())
                        == Some("1");
                    if upstream.status == StatusCode::SERVICE_UNAVAILABLE
                        && canReplay
                        && !replayed
                        && (isSafeMethod || isRelayOffline)
                    {
                        replayed = true;
                        let enabled = account
                            .enableRelayDevice(&relay.deviceId, Some(&snapshot))
                            .await
                            .ok();
                        if enabled.is_some_and(|d| d.online) {
                            continue;
                        }
                        if isRelayOffline {
                            return showConnectionError(
                                "这台电脑当前不在线或未开启接力，请确认电脑端 Coda Bot 正在运行。",
                                isRoot,
                                acceptLang,
                            );
                        }
                    }
                    if upstream.status == StatusCode::SERVICE_UNAVAILABLE && isRelayOffline {
                        return showConnectionError(
                            "这台电脑当前不在线或未开启接力，请确认电脑端 Coda Bot 正在运行。",
                            isRoot,
                            acceptLang,
                        );
                    }
                    if upstream.status.as_u16() < 500
                        && upstream.status != StatusCode::UNAUTHORIZED
                    {
                        self.markProxySuccess(None);
                    }
                    return finishUpstreamResponse(
                        upstream.status,
                        upstream.headers,
                        upstream.body,
                        ResponseMapping {
                            isRoot,
                            localOrigin,
                            targetBaseOrigin: &upstream.baseOrigin,
                            connectionOrigin: &relay.url,
                            acceptLang,
                        },
                    );
                }
                Err(err) => {
                    if err.accountInvalid {
                        return showConnectionError(
                            "登录状态已失效，请切回本机重新登录账号。",
                            isRoot,
                            acceptLang,
                        );
                    }
                    return showConnectionError(
                        "无法连接服务器，请检查电脑是否运行、网络和防火墙设置。",
                        isRoot,
                        acceptLang,
                    );
                }
            }
        }
    }
}
