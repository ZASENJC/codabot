//! 对外 MCP（N3-B / N3-C）：公开入口的原生 `/mcp`、独立监听、页面控制与 stdio 运行信息，协议层用 rmcp。
//! 工具与资源经 [`ToolSource`] 注入；开发开关 `CODA_N3_NATIVE_MCP=1` 仍经 Bun 来源，
//! `CODA_N3_NATIVE_REGISTRY=1` 切换为原生注册与原生页面控制，去掉 Bun 来源。
#![allow(non_snake_case, non_upper_case_globals)]
pub(crate) mod access;
mod bunSource;
mod handler;
mod http;
mod listener;
mod session;
mod source;
pub use source::{CallContext, SourceFuture, ToolSource};

use crate::{
    bridge::ToolBridge,
    dispatch::LocaleService,
    registry::control::{PageControl, handleControlRoute, isControlPath},
};
use access::Access;
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::Response,
    routing::post,
};
use bunSource::{BunSource, Endpoint};
use coda_core::gateway::{NativeRoutes, PageOrigin};
use serde_json::{Value, json};
use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

/// 设置与设备状态的轮询间隔；设置保存另经控制接口立即对账。
const watchInterval: Duration = Duration::from_millis(500);

pub struct McpServer {
    data: PathBuf,
    access: Arc<Access>,
    source: Arc<dyn ToolSource>,
    bun: Option<Arc<BunSource>>,
    pageControl: Option<Arc<PageControl>>,
    stdioEntry: Option<(String, PathBuf)>,
    locale: Arc<dyn LocaleService>,
    /// 本机执行时为真；连接到其他设备或切换中不监听，与旧实现一致。
    local: Box<dyn Fn() -> bool + Send + Sync>,
    sessions: session::Sessions,
    listening: parking_lot::Mutex<listener::Listening>,
    reconciling: tokio::sync::Mutex<()>,
    ct: CancellationToken,
}

/// 宿主持有的唯一句柄；丢弃时结束监听与会话，并删除本进程的运行信息文件。
pub struct McpHost {
    server: Arc<McpServer>,
}

impl Drop for McpHost {
    fn drop(&mut self) {
        self.server.ct.cancel();
        if let Some(control) = &self.server.pageControl {
            control.resetAll("服务已关闭，控制命令已取消");
        }
        if let Some(active) = self.server.listening.lock().active.take() {
            listener::removeRuntime(&self.server.data, &active.file);
        }
    }
}

impl McpHost {
    pub fn start(
        runtime: &tokio::runtime::Handle,
        data: PathBuf,
        local: impl Fn() -> bool + Send + Sync + 'static,
    ) -> anyhow::Result<Self> {
        Self::startWithControl(runtime, data, None, None, local)
    }

    /// N3-B 配合 N4-H2：保留 `BunSource` 工具来源，同时共享原生 `PageControl` 与 stdio 入口信息。
    pub fn startWithControl(
        runtime: &tokio::runtime::Handle,
        data: PathBuf,
        pageControl: Option<Arc<PageControl>>,
        stdioEntry: Option<(String, PathBuf)>,
        local: impl Fn() -> bool + Send + Sync + 'static,
    ) -> anyhow::Result<Self> {
        let bun = Arc::new(BunSource::new()?);
        Self::startInner(
            runtime,
            data,
            bun.clone(),
            Some(bun),
            pageControl,
            stdioEntry,
            local,
        )
    }

    /// N3-C：直接使用原生 `ToolSource` 与原生 `PageControl`，不再依赖 `BunSource`。
    pub fn startWithSource(
        runtime: &tokio::runtime::Handle,
        data: PathBuf,
        source: Arc<dyn ToolSource>,
        pageControl: Arc<PageControl>,
        stdioEntry: Option<(String, PathBuf)>,
        local: impl Fn() -> bool + Send + Sync + 'static,
    ) -> anyhow::Result<Self> {
        Self::startInner(
            runtime,
            data,
            source,
            None,
            Some(pageControl),
            stdioEntry,
            local,
        )
    }

    fn startInner(
        runtime: &tokio::runtime::Handle,
        data: PathBuf,
        source: Arc<dyn ToolSource>,
        bun: Option<Arc<BunSource>>,
        pageControl: Option<Arc<PageControl>>,
        stdioEntry: Option<(String, PathBuf)>,
        local: impl Fn() -> bool + Send + Sync + 'static,
    ) -> anyhow::Result<Self> {
        let server = Arc::new(McpServer {
            access: Arc::new(Access::withPageControl(data.clone(), pageControl.clone())),
            data,
            source,
            bun,
            pageControl,
            stdioEntry,
            locale: Arc::new(crate::desktop::Language),
            local: Box::new(local),
            sessions: Default::default(),
            listening: Default::default(),
            reconciling: Default::default(),
            ct: CancellationToken::new(),
        });
        let watched = server.clone();
        runtime.spawn(async move {
            let mut seen = None;
            let mut timer = tokio::time::interval(watchInterval);
            loop {
                tokio::select! {
                    biased;
                    _ = watched.ct.cancelled() => break,
                    _ = timer.tick() => {}
                }
                let Some((settings, _)) = watched.access.current() else {
                    continue;
                };
                let next = Some((settings, (watched.local)()));
                if next != seen {
                    seen = next;
                    watched.reconcile().await;
                }
            }
        });
        Ok(Self { server })
    }

    /// 在公开入口上接管 `/mcp`，其余请求原样交给已有的原生路由。
    pub fn routes(&self, inner: Arc<dyn NativeRoutes>) -> Arc<dyn NativeRoutes> {
        Arc::new(McpRoutes {
            inner,
            server: self.server.clone(),
        })
    }

    /// 返回弱引用对账句柄：不延长 `McpHost` 寿命，供设置保存后立即触发对账。
    pub fn reconciler(&self) -> McpReconciler {
        McpReconciler {
            server: Arc::downgrade(&self.server),
        }
    }

    /// 只挂在外壳某一代的私有代理上，调用方须先核验该代代理令牌；`generation` 是该代工具桥的代标识，
    /// 该代不再是当前代时两个端点都答 503。
    pub fn controlRouter(&self, bridge: Arc<ToolBridge>, generation: String) -> Router {
        Router::new()
            .route("/_control/mcpServer/attach", post(attach))
            .route("/_control/mcpServer/reload", post(reload))
            .with_state(Control {
                server: self.server.clone(),
                bridge,
                generation,
            })
    }
}

/// 供 `routes::settings` 在不持有 `Arc<McpHost>` 的前提下立即触发对外 MCP 监听对账。
#[derive(Clone)]
pub struct McpReconciler {
    server: std::sync::Weak<McpServer>,
}

impl McpReconciler {
    pub async fn reconcile(&self) {
        if let Some(server) = self.server.upgrade() {
            server.reconcile().await;
        }
    }

    pub(crate) fn statusPayload(&self, headers: &HeaderMap) -> Option<Value> {
        self.server
            .upgrade()
            .map(|server| server.statusPayloadForHeaders(headers))
    }

    pub(crate) fn access(&self) -> Option<Arc<Access>> {
        self.server.upgrade().map(|server| server.access.clone())
    }
}

#[derive(Clone)]
struct Control {
    server: Arc<McpServer>,
    bridge: Arc<ToolBridge>,
    generation: String,
}

async fn attach(State(control): State<Control>, Json(endpoint): Json<Endpoint>) -> StatusCode {
    if !control
        .bridge
        .current()
        .is_some_and(|g| g.id() == control.generation)
    {
        return StatusCode::SERVICE_UNAVAILABLE;
    }
    let Some(bun) = &control.server.bun else {
        return StatusCode::NO_CONTENT;
    };
    if bun.attach(endpoint, control.bridge, control.generation) {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::BAD_REQUEST
    }
}

async fn reload(State(control): State<Control>) -> Result<Json<listener::Status>, StatusCode> {
    if !control
        .bridge
        .current()
        .is_some_and(|g| g.id() == control.generation)
    {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    Ok(Json(control.server.reconcile().await))
}

impl McpServer {
    fn statusPayload(&self, request: &Request) -> Value {
        self.statusPayloadForHeaders(request.headers())
    }

    pub(crate) fn statusPayloadForHeaders(&self, headers: &HeaderMap) -> Value {
        let status = self.statusSnapshot();
        let originHeader = headers
            .get(header::ORIGIN)
            .or_else(|| headers.get(header::REFERER))
            .and_then(|v| v.to_str().ok())
            .and_then(|raw| url::Url::parse(raw).ok());
        let appOrigin = originHeader.as_ref().map(|u| u.origin().ascii_serialization());
        let endpoint = match originHeader.as_ref().and_then(|u| u.host_str()) {
            Some("localhost" | "127.0.0.1" | "[::1]") | None => status.endpoint,
            Some(_) => appOrigin.as_ref().map(|o| format!("{o}/mcp")),
        };
        let stdio = match (&self.stdioEntry, &status.file) {
            (Some((command, entry)), Some(file)) if entry.exists() => Some(json!({
                "command": command,
                "args": [entry.to_string_lossy(), "--runtime", file.to_string_lossy()]
            })),
            _ => None,
        };
        json!({
            "appOrigin": appOrigin,
            "endpoint": endpoint,
            "preferredPort": status.preferredPort,
            "port": status.port,
            "error": status.error,
            "stdio": stdio,
        })
    }
}

struct McpRoutes {
    inner: Arc<dyn NativeRoutes>,
    server: Arc<McpServer>,
}

fn isMcp(path: &str) -> bool {
    let mut segments = path.split('/');
    segments.next() == Some("")
        && segments
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("mcp"))
}

impl NativeRoutes for McpRoutes {
    fn switching(&self, acceptLanguage: Option<&str>) -> Response {
        self.inner.switching(acceptLanguage)
    }

    fn owns(&self, method: &Method, path: &str) -> bool {
        isMcp(path)
            || (self.server.pageControl.is_some() && isControlPath(method, path))
            || self.inner.owns(method, path)
    }

    fn handle(
        &self,
        request: Request,
        origin: PageOrigin,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + '_>> {
        if isMcp(request.uri().path()) {
            Box::pin(http::handle(&self.server, request, http::Entrance::Gateway))
        } else if let Some(pageControl) = self.server.pageControl.clone()
            && isControlPath(request.method(), request.uri().path())
        {
            let payload = self.server.statusPayload(&request);
            Box::pin(async move {
                handleControlRoute(
                    request,
                    origin.fromApp,
                    &pageControl,
                    &self.server.access,
                    self.server.locale.as_ref(),
                    payload,
                )
                .await
            })
        } else {
            self.inner.handle(request, origin)
        }
    }
}
