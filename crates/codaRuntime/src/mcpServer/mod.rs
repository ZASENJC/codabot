//! 对外 MCP（N3-B）：公开入口的原生 `/mcp`、独立监听与 stdio 运行信息，协议层用 rmcp。
//! 工具与资源经 [`ToolSource`] 注入；目前只有开发期开关会装配本模块，产品缺省仍由 Bun 提供。
#![allow(non_snake_case, non_upper_case_globals)]
mod access;
mod bunSource;
mod handler;
mod http;
mod listener;
mod session;
mod source;
pub use source::{CallContext, SourceFuture, ToolSource};

use crate::{bridge::ToolBridge, dispatch::LocaleService};
use access::Access;
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{Method, StatusCode},
    response::Response,
    routing::post,
};
use bunSource::{BunSource, Endpoint};
use coda_core::gateway::{NativeRoutes, PageOrigin};
use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

/// 设置与设备状态的轮询间隔；设置保存另经控制接口立即对账。
const watchInterval: Duration = Duration::from_millis(500);

pub struct McpServer {
    data: PathBuf,
    access: Access,
    source: Arc<dyn ToolSource>,
    bun: Arc<BunSource>,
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
        let bun = Arc::new(BunSource::new()?);
        let server = Arc::new(McpServer {
            access: Access::new(data.clone()),
            data,
            source: bun.clone(),
            bun,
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
    if control
        .server
        .bun
        .attach(endpoint, control.bridge, control.generation)
    {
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
        isMcp(path) || self.inner.owns(method, path)
    }

    fn handle(
        &self,
        request: Request,
        origin: PageOrigin,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + '_>> {
        if isMcp(request.uri().path()) {
            Box::pin(http::handle(&self.server, request, http::Entrance::Gateway))
        } else {
            self.inner.handle(request, origin)
        }
    }
}
