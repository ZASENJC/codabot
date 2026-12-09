//! 连接与连接池。每个服务一条连接，配置一变即关闭；宿主退出时统一收尾。
use super::{
    McpError,
    config::{self, Endpoint, Server},
    http,
    redaction::mcpError,
    sse::SseTransport,
};
use parking_lot::Mutex;
use rmcp::{
    RoleClient,
    model::{
        CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, Implementation,
        Tool,
    },
    service::{Peer, RunningService},
};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

const connectTimeout: Duration = Duration::from_secs(15);
const listTimeout: Duration = Duration::from_secs(15);
const callTimeout: Duration = Duration::from_secs(30 * 60);
/// 结束协议层的上限；Streamable HTTP 的会话删除在此时限内完成。
const closeTimeout: Duration = Duration::from_secs(1);
const watchInterval: Duration = Duration::from_secs(1);
const changed: &str = "MCP 配置已修改，请重新连接";
const disconnected: &str = "MCP 连接已断开，下次使用时重新连接";

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
type Process = super::stdio::Process;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
type Process = std::convert::Infallible;

pub(super) struct Connection {
    peer: Peer<RoleClient>,
    service: tokio::sync::Mutex<Option<RunningService<RoleClient, ClientConfig>>>,
    process: tokio::sync::Mutex<Option<Process>>,
}

impl Connection {
    fn new(service: RunningService<RoleClient, ClientConfig>, process: Option<Process>) -> Self {
        Self {
            peer: service.peer().clone(),
            service: tokio::sync::Mutex::new(Some(service)),
            process: tokio::sync::Mutex::new(process),
        }
    }

    fn alive(&self) -> bool {
        if self.peer.is_transport_closed() {
            return false;
        }
        // 正在关闭时拿不到锁，视为不可再用。
        let Ok(mut process) = self.process.try_lock() else {
            return false;
        };
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if process.as_mut().is_some_and(|process| process.exited()) {
            return false;
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        let _ = &mut process;
        true
    }

    pub async fn close(&self) {
        if let Some(mut service) = self.service.lock().await.take() {
            let _ = service.close_with_timeout(closeTimeout).await;
        }
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if let Some(mut process) = self.process.lock().await.take() {
            process.shutdown().await;
        }
    }

    pub fn serverName(&self) -> Option<String> {
        self.peer
            .peer_info()?
            .server_info
            .as_ref()
            .map(|info| info.name.clone())
    }

    pub async fn tools(&self) -> Result<Vec<Tool>, String> {
        let info = self.peer.peer_info();
        if info.is_none_or(|info| info.capabilities.tools.is_none()) {
            return Ok(Vec::new());
        }
        tokio::time::timeout(listTimeout, self.peer.list_all_tools())
            .await
            .map_err(|_| "MCP 列出工具超时（15 秒）".to_owned())?
            .map_err(|error| error.to_string())
    }

    /// 取消或超时时丢弃请求，`rmcp` 随即向服务发送 `notifications/cancelled`。
    pub async fn call(
        &self,
        name: String,
        arguments: Map<String, Value>,
        cancel: impl Future<Output = ()>,
    ) -> Result<CallToolResult, String> {
        let params = CallToolRequestParams::new(name).with_arguments(arguments);
        tokio::select! {
            biased;
            _ = cancel => Err("工具调用已取消".to_owned()),
            result = tokio::time::timeout(callTimeout, self.peer.call_tool(params)) => result
                .map_err(|_| "MCP 工具调用超时（30 分钟）".to_owned())?
                .map_err(|error| error.to_string()),
        }
    }
}

fn clientInfo() -> ClientConfig {
    ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("coda", "0.0.0"),
    )
}

fn timedOut() -> String {
    "MCP 连接超时（15 秒），请检查启动命令或服务地址".to_owned()
}

async fn handshake<T, E, A>(
    transport: T,
) -> Result<RunningService<RoleClient, ClientConfig>, String>
where
    T: rmcp::transport::IntoTransport<RoleClient, E, A>,
    E: std::error::Error + Send + Sync + 'static,
{
    rmcp::serve_client(clientInfo(), transport)
        .await
        .map_err(|error| error.to_string())
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
async fn stdio(server: &Server, home: &Path) -> Result<Connection, String> {
    let Endpoint::Stdio {
        command,
        args,
        env,
        cwd,
    } = &server.endpoint
    else {
        return Err("不是本地 MCP".to_owned());
    };
    let spawned = super::stdio::spawn(super::stdio::Launch {
        command,
        args: args.as_deref().unwrap_or_default(),
        env: env.as_ref(),
        cwd: cwd.as_deref(),
        home: Some(home),
    })
    .map_err(|error| mcpError(&format!("无法启动 {command}：{error}"), server))?;
    let mut process = spawned.process;
    let result = tokio::time::timeout(connectTimeout, handshake((spawned.output, spawned.input)))
        .await
        .unwrap_or_else(|_| Err(timedOut()));
    match result {
        Ok(service) => Ok(Connection::new(service, Some(process))),
        Err(error) => {
            process.shutdown().await;
            let errors = process.errors();
            let mut message = mcpError(&error, server);
            if !errors.is_empty() {
                message.push('\n');
                message.push_str(&mcpError(&errors, server));
            }
            Err(message)
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
async fn stdio(_: &Server, _: &Path) -> Result<Connection, String> {
    Err("当前移动端不支持启动本地 MCP，请添加远程 MCP".to_owned())
}

async fn remote(server: &Server) -> Result<Connection, String> {
    let attempt = async {
        let service = match &server.endpoint {
            Endpoint::Http { url, headers } => {
                handshake(http::streamable(url, headers.as_ref())?).await?
            }
            Endpoint::Sse { url, headers } => {
                let transport =
                    SseTransport::connect(http::client()?, url, http::headers(headers.as_ref()))
                        .await
                        .map_err(|error| error.to_string())?;
                handshake(transport).await?
            }
            Endpoint::Stdio { .. } => return Err("不是远程 MCP".to_owned()),
        };
        Ok(Connection::new(service, None))
    };
    tokio::time::timeout(connectTimeout, attempt)
        .await
        .unwrap_or_else(|_| Err(timedOut()))
        .map_err(|error| mcpError(&error, server))
}

/// 建立一条新连接。返回的错误已脱敏。
async fn connect(server: &Server, home: &Path) -> Result<Connection, String> {
    match server.endpoint {
        Endpoint::Stdio { .. } => stdio(server, home).await,
        Endpoint::Http { .. } | Endpoint::Sse { .. } => remote(server).await,
    }
}

struct Entry {
    server: Server,
    /// 连接结果（含失败）只算一次：并发等待者拿到同一个错误，不各自重连再各等 15 秒。
    connection: OnceCell<Result<Arc<Connection>, String>>,
    closed: CancellationToken,
}

impl Entry {
    fn connected(&self) -> Option<&Arc<Connection>> {
        self.connection
            .get()
            .and_then(|result| result.as_ref().ok())
    }

    /// 已失败的条目不再复用；新调用建新条目重连。
    fn usable(&self, server: &Server) -> bool {
        self.server.sameConnection(server)
            && match self.connection.get() {
                None => true,
                Some(result) => result.as_ref().is_ok_and(|current| current.alive()),
            }
    }

    async fn close(&self) {
        self.closed.cancel();
        if let Some(connection) = self.connected() {
            connection.close().await;
        }
    }
}

#[derive(Clone)]
pub(super) struct State {
    pub toolCount: Option<usize>,
    pub loadError: Option<String>,
}

pub struct McpClients {
    pub(crate) data: PathBuf,
    /// 子进程主目录与 DXT 目录变量的来源。
    pub(crate) home: PathBuf,
    entries: Mutex<HashMap<String, Arc<Entry>>>,
    states: Mutex<HashMap<String, State>>,
    watching: AtomicBool,
}

impl McpClients {
    pub fn new(data: PathBuf, home: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            data,
            home,
            entries: Default::default(),
            states: Default::default(),
            watching: AtomicBool::new(false),
        })
    }

    /// 快照里仍是同一份启用中的配置时返回它的最新版本。
    pub(super) fn current(&self, server: &Server) -> Result<Server, String> {
        config::snapshot(&self.data)
            .map_err(|error| error.message)?
            .into_iter()
            .find(|saved| saved.id == server.id())
            .and_then(|saved| saved.server.ok())
            .filter(|current| current.enabled && current.sameConnection(server))
            .ok_or_else(|| changed.to_owned())
    }

    pub(super) async fn connection(
        self: &Arc<Self>,
        server: &Server,
    ) -> Result<Arc<Connection>, String> {
        self.current(server)?;
        let id = server.id().to_owned();
        let (entry, stale) = {
            let mut entries = self.entries.lock();
            match entries.get(&id).filter(|entry| entry.usable(server)) {
                Some(entry) => (entry.clone(), None),
                None => {
                    let entry = Arc::new(Entry {
                        server: server.clone(),
                        connection: OnceCell::new(),
                        closed: CancellationToken::new(),
                    });
                    let stale = entries.insert(id.clone(), entry.clone());
                    (entry, stale)
                }
            }
        };
        if let Some(stale) = stale {
            stale.close().await;
        }
        self.watch();
        let result = entry
            .connection
            .get_or_init(|| async {
                tokio::select! {
                    _ = entry.closed.cancelled() => Err(changed.to_owned()),
                    result = connect(&entry.server, &self.home) => {
                        match &result {
                            Ok(_) => tracing::info!(server = %entry.server.name, "外部 MCP 已连接"),
                            Err(error) => tracing::warn!(server = %entry.server.name, "外部 MCP 连接失败：{error}"),
                        }
                        result.map(Arc::new)
                    }
                }
            })
            .await
            .clone();
        let current = self
            .entries
            .lock()
            .get(&id)
            .is_some_and(|current| Arc::ptr_eq(current, &entry));
        match result {
            Ok(connection) if current && !entry.closed.is_cancelled() => Ok(connection),
            Ok(connection) => {
                connection.close().await;
                Err(changed.to_owned())
            }
            Err(error) => {
                let mut entries = self.entries.lock();
                if entries.get(&id).is_some_and(|e| Arc::ptr_eq(e, &entry)) {
                    entries.remove(&id);
                }
                Err(error)
            }
        }
    }

    pub(super) fn record(&self, id: &str, state: State) {
        self.states.lock().insert(id.to_owned(), state);
    }

    /// 设置页的连接状态，只含启用且尝试连接过的服务。
    pub fn status(&self) -> Value {
        Value::Object(
            self.states
                .lock()
                .iter()
                .map(|(id, state)| {
                    let value = match (&state.loadError, state.toolCount) {
                        (Some(error), _) => json!({"status":"error","loadError":error}),
                        (None, count) => json!({"status":"connected","toolCount":count}),
                    };
                    (id.clone(), value)
                })
                .collect(),
        )
    }

    /// 关闭已删除、停用、改过配置或已断开的连接。
    pub async fn reconcile(&self) -> Result<(), McpError> {
        let saved = config::snapshot(&self.data)?;
        let enabled = |id: &str| saved.iter().find(|s| s.id == id && s.enabled);
        let mut closing = Vec::new();
        {
            let mut entries = self.entries.lock();
            let mut states = self.states.lock();
            states.retain(|id, _| enabled(id).is_some());
            entries.retain(|id, entry| {
                let same = enabled(id)
                    .and_then(|saved| saved.server.as_ref().ok())
                    .is_some_and(|server| entry.server.sameConnection(server));
                let dead = entry.connected().is_some_and(|c| !c.alive());
                if same && !dead {
                    return true;
                }
                if same {
                    states.insert(
                        id.clone(),
                        State {
                            toolCount: None,
                            loadError: Some(disconnected.to_owned()),
                        },
                    );
                } else {
                    states.remove(id);
                }
                closing.push(entry.clone());
                false
            });
        }
        futures_util::future::join_all(closing.iter().map(|entry| entry.close())).await;
        Ok(())
    }

    pub async fn shutdown(&self) {
        let closing: Vec<_> = self
            .entries
            .lock()
            .drain()
            .map(|(_, entry)| entry)
            .collect();
        self.states.lock().clear();
        futures_util::future::join_all(closing.iter().map(|entry| entry.close())).await;
    }

    /// ACT: 设置由 Bun 写盘，这里每秒对照一次快照（Bun 保存后另会主动要求对照）；N4-D 接管 conf 写者后改为订阅变更。
    fn watch(self: &Arc<Self>) {
        if self.watching.swap(true, Ordering::AcqRel) {
            return;
        }
        let clients: Weak<Self> = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(watchInterval).await;
                let Some(clients) = clients.upgrade() else {
                    break;
                };
                if !clients.entries.lock().is_empty() {
                    // 快照暂时读不到时保留现有连接，调用前仍会重核配置。
                    let _ = clients.reconcile().await;
                }
            }
        });
    }

    /// 用尚未保存的配置试连一次，结束后立即关闭。
    pub async fn test(&self, value: &Value) -> Result<Value, McpError> {
        let server = config::parse(value)
            .map_err(|field| McpError::invalid(format!("MCP 配置的 {field} 格式无效")))?;
        server.checkPlatform()?;
        let connection = connect(&server, &self.home)
            .await
            .map_err(McpError::invalid)?;
        let tools = connection.tools().await;
        let serverName = connection.serverName();
        connection.close().await;
        let tools: Vec<_> = tools
            .map_err(|error| McpError::invalid(mcpError(&error, &server)))?
            .into_iter()
            .map(
                |tool| json!({"name":tool.name,"description":tool.description.unwrap_or_default()}),
            )
            .collect();
        Ok(json!({"serverName":serverName,"tools":tools}))
    }
}
