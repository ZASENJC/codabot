//! 模型桥公共核心：懒启动的 `127.0.0.1:0` 监听、令牌表、`Host` / `Origin` 校验、请求体上限与日志口径。
//! 不是 WebView 入口、不挂任何 `/api` 路由；各入口（`dsh`，将来的本机 CC）实现 `Entrance`，各自只认自己路径前缀下的令牌。
//! 日志只记路由、状态码与耗时，绝不记令牌与请求体。

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::Bytes;
use coda_kernel::embedded::BoxFuture;
use futures_util::Stream;
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use parking_lot::Mutex;
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::json;
use std::{
    net::Ipv4Addr,
    sync::{Arc, atomic::AtomicUsize},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::{
    net::TcpListener,
    sync::{OnceCell, Semaphore},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;
use zeroize::{Zeroize, Zeroizing};

/// 同时打开的连接数上限（登记数 × 每个登记的流与生成数之外留足余量）。
const maxConnections: usize = 256;
const headerReadTimeout: Duration = Duration::from_secs(10);
const bodyReadTimeout: Duration = Duration::from_secs(60);
/// 每个令牌同时进行的生成数上限。
const maxGenerating: usize = 4;

/// 入口种类；令牌只能访问自己入口的路径前缀。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Dsh,
    Codex,
}

impl Kind {
    fn prefix(self) -> &'static str {
        match self {
            Self::Dsh => "/dsh/v1/",
            Self::Codex => "/codex/v1/",
        }
    }
}

/// 令牌背后的授权：属主登记号、并发许可与吊销信号。
#[derive(Clone)]
pub(super) struct Grant {
    pub kind: Kind,
    pub owner: String,
    pub permits: Arc<Semaphore>,
    /// 正在排队等并发名额的请求数（有上限，见 `generate`）。
    pub waiting: Arc<AtomicUsize>,
    pub cancel: CancellationToken,
}

impl Grant {
    pub fn new(kind: Kind, owner: String) -> Self {
        Self { kind, owner, permits: Arc::new(Semaphore::new(maxGenerating)), waiting: Arc::new(AtomicUsize::new(0)), cancel: CancellationToken::new() }
    }
}

/// 通过公共校验的一次请求。
pub(super) struct Call {
    pub method: Method,
    pub path: String,
    pub body: Bytes,
    /// 要求令牌的路径一定有；`isOpen` 的路径为 `None`。
    pub grant: Option<Grant>,
}

pub(super) trait Entrance: Send + Sync + 'static {
    fn kind(&self) -> Kind;
    /// 不要求令牌的路径（引导令牌换取）。
    fn isOpen(&self, method: &Method, path: &str) -> bool;
    fn bodyLimit(&self, path: &str) -> usize;
    fn handle(self: Arc<Self>, call: Call) -> BoxFuture<'static, Response>;
}

#[derive(Default)]
pub(super) struct Server {
    tokens: Mutex<Vec<(Zeroizing<String>, Grant)>>,
    bound: OnceCell<u16>,
    stop: CancellationToken,
}

/// 256 位随机令牌（base64url，43 字符）。
pub(super) fn randomToken() -> Result<Zeroizing<String>, String> {
    let mut bytes = [0u8; 32];
    SystemRandom::new().fill(&mut bytes).map_err(|_| "无法生成随机令牌".to_owned())?;
    let token = Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes));
    bytes.zeroize();
    Ok(token)
}

/// 常量时间比较（长度不同时直接不等，长度不是秘密）。
pub(super) fn sameToken(expected: &str, provided: &str) -> bool {
    bool::from(expected.as_bytes().ct_eq(provided.as_bytes()))
}

impl Server {
    /// 首次调用时在 `127.0.0.1:0` 起监听并返回端口；之后直接返回同一端口。
    pub async fn listen(self: &Arc<Self>, entrances: Vec<Arc<dyn Entrance>>) -> Result<u16, String> {
        self.bound
            .get_or_try_init(|| async {
                let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
                    .await
                    .map_err(|error| format!("无法启动模型桥监听：{error}"))?;
                let port = socket.local_addr().map_err(|error| format!("无法读取模型桥端口：{error}"))?.port();
                tokio::spawn(serve(self.clone(), socket, port, Arc::new(entrances)));
                Ok(port)
            })
            .await
            .copied()
    }

    /// 为授权签发一枚运行令牌。
    pub fn issue(&self, grant: &Grant) -> Result<Zeroizing<String>, String> {
        let token = randomToken()?;
        self.tokens.lock().push((token.clone(), grant.clone()));
        Ok(token)
    }

    /// 吊销属主名下的全部令牌（取消授权上的在途请求由调用方触发 `grant.cancel`）。
    pub fn revoke(&self, owner: &str) {
        self.tokens.lock().retain(|(_, grant)| grant.owner != owner);
    }

    /// 校验 `Authorization: Bearer`：逐个常量时间比较、不提前退出；令牌只认自己入口的路径前缀。
    fn authorize(&self, headers: &HeaderMap, path: &str) -> Option<Grant> {
        let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
        let (scheme, provided) = value.split_once(' ')?;
        if !scheme.eq_ignore_ascii_case("bearer") {
            return None;
        }
        let tokens = self.tokens.lock();
        let mut found = None;
        for (token, grant) in tokens.iter() {
            if sameToken(token, provided.trim()) {
                found = Some(grant);
            }
        }
        found.filter(|grant| path.starts_with(grant.kind.prefix())).cloned()
    }

    /// 停监听并取消全部授权。
    pub fn shutdown(&self) {
        self.stop.cancel();
        for (_, grant) in self.tokens.lock().drain(..) {
            grant.cancel.cancel();
        }
    }

    async fn dispatch(self: Arc<Self>, request: Request, port: u16, entrances: Arc<Vec<Arc<dyn Entrance>>>) -> Response {
        let started = Instant::now();
        let path = request.uri().path().to_owned();
        let response = self.checked(request, port, &entrances).await;
        let (status, ms) = (response.status().as_u16(), started.elapsed().as_millis() as u64);
        if status >= 400 {
            tracing::warn!(route = %path, status, ms, "模型桥拒绝或失败");
        } else {
            tracing::debug!(route = %path, status, ms, "模型桥请求");
        }
        response
    }

    async fn checked(&self, request: Request, port: u16, entrances: &[Arc<dyn Entrance>]) -> Response {
        let host = request.headers().get(header::HOST).and_then(|value| value.to_str().ok());
        if host != Some(format!("127.0.0.1:{port}").as_str()) {
            return errorResponse(StatusCode::FORBIDDEN, "FORBIDDEN", "请求来源不被允许", None);
        }
        // 浏览器页面发起的请求（含 DNS 重绑定）一律拒绝，也不提供 CORS。
        if request.headers().contains_key(header::ORIGIN) {
            return errorResponse(StatusCode::FORBIDDEN, "FORBIDDEN", "请求来源不被允许", None);
        }
        let path = request.uri().path().to_owned();
        let Some(entrance) = entrances.iter().find(|e| path.starts_with(e.kind().prefix())) else {
            return errorResponse(StatusCode::NOT_FOUND, "NOT_FOUND", "没有这个接口", None);
        };
        let grant = if entrance.isOpen(request.method(), &path) {
            None
        } else {
            match self.authorize(request.headers(), &path) {
                Some(grant) if grant.kind == entrance.kind() => Some(grant),
                _ => return errorResponse(StatusCode::UNAUTHORIZED, "AUTH", "令牌无效或已吊销", None),
            }
        };
        let limit = entrance.bodyLimit(&path);
        let declared = request
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<usize>().ok());
        if declared.is_some_and(|length| length > limit) {
            return errorResponse(StatusCode::PAYLOAD_TOO_LARGE, "INVALID_REQUEST", "请求体过大", None);
        }
        let (parts, body) = request.into_parts();
        let body = match tokio::time::timeout(bodyReadTimeout, to_bytes(body, limit)).await {
            Ok(Ok(bytes)) => bytes,
            _ => return errorResponse(StatusCode::PAYLOAD_TOO_LARGE, "INVALID_REQUEST", "请求体过大或读取失败", None),
        };
        entrance.clone().handle(Call { method: parts.method, path, body, grant }).await
    }
}

async fn serve(server: Arc<Server>, socket: TcpListener, port: u16, entrances: Arc<Vec<Arc<dyn Entrance>>>) {
    let app = {
        let server = server.clone();
        Router::new().fallback(move |request: Request| {
            let (server, entrances) = (server.clone(), entrances.clone());
            async move { server.dispatch(request, port, entrances).await }
        })
    };
    let limit = Arc::new(Semaphore::new(maxConnections));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = server.stop.cancelled() => break,
            Some(_) = connections.join_next(), if !connections.is_empty() => {},
            next = socket.accept() => {
                let Ok((stream, peer)) = next else {
                    // 描述符耗尽等持续错误不能让接收循环空转。
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                if peer.ip() != Ipv4Addr::LOCALHOST {
                    continue;
                }
                let Ok(permit) = limit.clone().try_acquire_owned() else { continue };
                let service = TowerToHyperService::new(app.clone());
                connections.spawn(async move {
                    let _permit = permit;
                    let _ = http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(headerReadTimeout)
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        }
    }
    drop(socket);
    connections.shutdown().await;
}

/// 错误响应：`{ "error": { "message", "code", "retryAfterMs"? } }`，带 `Retry-After`（秒）。
pub(super) fn errorResponse(status: StatusCode, code: &str, message: &str, retryAfterMs: Option<u64>) -> Response {
    let mut error = json!({ "message": message, "code": code });
    if let Some(ms) = retryAfterMs {
        error["retryAfterMs"] = json!(ms);
    }
    let mut response = (status, axum::Json(json!({ "error": error }))).into_response();
    if let Some(ms) = retryAfterMs
        && let Ok(value) = HeaderValue::from_str(&ms.div_ceil(1000).max(1).to_string())
    {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}

/// 流式响应（NDJSON / SSE）：关缓存，不缓冲。
pub(super) fn streamResponse(
    contentType: &'static str,
    stream: impl Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static,
) -> Response {
    let mut response = Response::new(Body::from_stream(stream));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(contentType));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-transform"));
    response
}

/// 响应体或处理 future 被丢弃（客户端断开）时取消上游请求。
pub(super) struct DropCancel(pub CancellationToken);

impl Drop for DropCancel {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
