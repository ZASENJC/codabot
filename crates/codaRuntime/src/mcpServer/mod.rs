//! 对外 MCP（N3-B / N3-C）：公开入口的原生 `/mcp`、独立监听、页面控制与 stdio 运行信息，协议层用 rmcp。
//! 桌面缺省经 [`ToolSource`] 对接原生工具注册与原生页面控制。
#![allow(non_snake_case, non_upper_case_globals)]
pub(crate) mod access;
pub(crate) mod control;
mod handler;
mod http;
mod listener;
mod session;
mod source;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
mod stdio;
pub(crate) use source::toMcpCallToolResult;
pub use source::{CallContext, SourceFuture, ToolSource};
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub use stdio::{stdioWorkerArg, tryRunStdioWorker};

use crate::{
    pageControl::PageControl,
    request::{Language, LocaleService},
};
use access::Access;
use control::{handleControlRoute, isControlPath};
use axum::{
    extract::Request,
    http::{HeaderMap, Method, header},
    response::Response,
};
use coda_core::gateway::{NativeRoutes, PageOrigin};
use serde_json::{Value, json};
use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

/// 设置与设备状态的轮询间隔；设置保存另经控制接口立即对账。
const watchInterval: Duration = Duration::from_millis(500);

/// 原生 stdio 入口配置：宿主可执行文件绝对路径与固定前置参数。
#[derive(Clone, Debug)]
pub struct StdioEntry {
    pub command: PathBuf,
    pub args: Vec<String>,
}

impl StdioEntry {
    /// 以当前桌面可执行文件与 `--coda-mcp-stdio` 参数构造原生 stdio 入口。
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    pub fn currentExe() -> Option<Self> {
        let raw = std::env::current_exe().ok()?;
        let simplified = dunce::simplified(&raw).to_path_buf();
        let command = if simplified.is_absolute() {
            simplified
        } else {
            dunce::canonicalize(&raw).ok()?
        };
        Some(Self {
            command,
            args: vec![stdioWorkerArg.to_owned()],
        })
    }
}

pub struct McpServer {
    data: PathBuf,
    access: Arc<Access>,
    source: Arc<dyn ToolSource>,
    pageControl: Option<Arc<PageControl>>,
    stdioEntry: Option<StdioEntry>,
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
    /// 直接使用原生 `ToolSource` 与原生 `PageControl` 启动对外 MCP 服务。
    pub fn startWithSource(
        runtime: &tokio::runtime::Handle,
        data: PathBuf,
        source: Arc<dyn ToolSource>,
        pageControl: Arc<PageControl>,
        stdioEntry: Option<StdioEntry>,
        local: impl Fn() -> bool + Send + Sync + 'static,
    ) -> anyhow::Result<Self> {
        let server = Arc::new(McpServer {
            access: Arc::new(Access::withPageControl(
                data.clone(),
                Some(pageControl.clone()),
            )),
            data,
            source,
            pageControl: Some(pageControl),
            stdioEntry,
            locale: Arc::new(Language),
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
            (Some(entry), Some(file)) if entry.command.exists() => {
                let mut args = entry.args.clone();
                args.push("--runtime".to_owned());
                args.push(file.to_string_lossy().into_owned());
                Some(json!({
                    "command": entry.command.to_string_lossy(),
                    "args": args,
                }))
            }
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
