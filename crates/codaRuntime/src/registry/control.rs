//! 原生页面控制。
//!
//! 维护已连接页面的 SSE 控制通道、状态快照与修订号、打开文档列表与调用时重核：
//! 页面断开、切换工作区或切换工作台时，旧命令与旧结果立即失效。
use crate::{
    dispatch::LocaleService,
    interactions::{CanvasCaller, PageFailure},
    mcpServer::access::Access,
};
use axum::{
    Json,
    body::{Body, Bytes, to_bytes},
    extract::Request,
    http::{HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::stream;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    convert::Infallible,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const keepAliveInterval: Duration = Duration::from_secs(20);
const defaultCallTimeout: Duration = Duration::from_secs(120);
const maxControlBodyBytes: usize = 32 * 1024 * 1024;
const maxStateProjects: usize = 1000;
const maxStateTools: usize = 10000;
const maxErrorBytes: usize = 20000;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ProjectItem {
    pub directory: String,
    pub name: String,
    pub lastOpenedAt: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NodeToolInfo {
    pub nodeId: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nodeLabel: Option<String>,
    pub description: String,
    pub parameters: Map<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlState {
    pub directory: Option<String>,
    pub canvasId: Option<String>,
    pub panel: String,
    pub projectList: Vec<ProjectItem>,
    pub tools: Vec<NodeToolInfo>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for ControlState {
    fn default() -> Self {
        Self {
            directory: None,
            canvasId: None,
            panel: "home".into(),
            projectList: vec![],
            tools: vec![],
            extra: Map::new(),
        }
    }
}

impl ControlState {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(dir) = &self.directory
            && dir.encode_utf16().count() > 4096
        {
            return Err("字段 state.directory 参数无效".into());
        }
        if let Some(canvas) = &self.canvasId
            && canvas.encode_utf16().count() > 256
        {
            return Err("字段 state.canvasId 参数无效".into());
        }
        if self.panel.encode_utf16().count() > 32 {
            return Err("字段 state.panel 参数无效".into());
        }
        if self.projectList.len() > maxStateProjects {
            return Err("字段 state.projectList 参数无效".into());
        }
        for item in &self.projectList {
            if item.directory.encode_utf16().count() > 4096
                || item.name.encode_utf16().count() > 256
                || !item.lastOpenedAt.is_finite()
            {
                return Err("字段 state.projectList 参数无效".into());
            }
        }
        if self.tools.len() > maxStateTools {
            return Err("字段 state.tools 参数无效".into());
        }
        for tool in &self.tools {
            if tool.nodeId.encode_utf16().count() > 256
                || !tool.name.starts_with("node:")
                || tool
                    .nodeLabel
                    .as_deref()
                    .is_some_and(|l| l.encode_utf16().count() > 200)
                || tool.description.encode_utf16().count() > 4000
            {
                return Err("字段 state.tools 参数无效".into());
            }
        }
        Ok(())
    }

    /// 提取当前打开的工作台与文档路径，供原生文件工具写前保护使用。
    fn openPaths(&self, out: &mut HashSet<PathBuf>) {
        let Some(dir) = self.directory.as_deref() else {
            return;
        };
        let base = Path::new(dir);
        if !base.is_absolute() {
            return;
        }
        let docSelection = self
            .extra
            .get("document")
            .and_then(|d| d.get("selection"));
        let candidates = [
            self.canvasId.as_deref(),
            docSelection
                .and_then(|s| s.get("filePath"))
                .and_then(Value::as_str),
            docSelection
                .and_then(|s| s.get("canvasPath"))
                .and_then(Value::as_str),
        ];
        for path in candidates.into_iter().flatten() {
            if !path.is_empty() && path.encode_utf16().count() <= 4096 {
                out.insert(base.join(path));
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct ConnectionSnapshot {
    pub id: String,
    pub instanceId: Uuid,
    pub revision: u64,
    pub leaseClient: Option<String>,
    pub state: ControlState,
}

struct PendingCall {
    id: String,
    directory: Option<String>,
    canvasId: Option<String>,
    finish: oneshot::Sender<Result<Value, PageFailure>>,
}

impl PendingCall {
    fn interrupt(self, reason: &str) {
        let _ = self
            .finish
            .send(Err(PageFailure::Interrupted(reason.into())));
    }
}

struct Connection {
    id: String,
    instanceId: Uuid,
    leaseClient: Option<String>,
    revision: u64,
    state: ControlState,
    sender: mpsc::UnboundedSender<String>,
    pending: Option<PendingCall>,
}

impl Connection {
    fn snapshot(&self) -> ConnectionSnapshot {
        ConnectionSnapshot {
            id: self.id.clone(),
            instanceId: self.instanceId,
            revision: self.revision,
            leaseClient: self.leaseClient.clone(),
            state: self.state.clone(),
        }
    }
}

/// 单进程内全部已连接页面的控制注册表；不持久化在途命令，断线即取消。
// ACT: 控制连接只属于当前单进程，重连重新注册，不持久化运行中的命令。
#[derive(Default)]
pub struct PageControl {
    connections: Mutex<HashMap<String, Connection>>,
}

impl PageControl {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    pub fn listConnections(&self) -> Vec<Value> {
        self.connections
            .lock()
            .values()
            .map(|c| json!({ "id": c.id, "state": c.state }))
            .collect()
    }

    pub fn openDocuments(&self) -> Vec<PathBuf> {
        let mut paths = HashSet::new();
        for conn in self.connections.lock().values() {
            conn.state.openPaths(&mut paths);
        }
        paths.into_iter().collect()
    }

    /// 按 `connectionId` 与目录查找页面连接，语义与 `utils/mcp/control.ts::getConnection` 一致。
    pub fn getConnection(
        &self,
        id: Option<&str>,
        directory: Option<&str>,
    ) -> Result<Option<ConnectionSnapshot>, String> {
        let table = self.connections.lock();
        if let Some(id) = id {
            let conn = table
                .get(id)
                .ok_or_else(|| "Coda Bot 页面已断开，请重新调用 getAppState".to_owned())?;
            return Ok(Some(conn.snapshot()));
        }
        let matches: Vec<ConnectionSnapshot> = table
            .values()
            .filter(|c| directory.is_none_or(|dir| sameDirectory(c.state.directory.as_deref(), dir)))
            .map(Connection::snapshot)
            .collect();
        if matches.len() > 1 {
            return Err("存在多个 Coda Bot 页面，请用 target.connectionId 指定操作目标".into());
        }
        Ok(matches.into_iter().next())
    }

    /// 为 Work 原生回合匹配发起页面：优先按同一租约客户端 ID，其次按唯一目录匹配。
    pub fn findForWork(
        &self,
        directory: &str,
        leaseClient: Option<&str>,
    ) -> Option<ConnectionSnapshot> {
        let table = self.connections.lock();
        if let Some(lease) = leaseClient.filter(|s| !s.is_empty())
            && let Some(conn) = table.values().find(|c| {
                c.leaseClient.as_deref() == Some(lease)
                    && sameDirectory(c.state.directory.as_deref(), directory)
            })
        {
            return Some(conn.snapshot());
        }
        let mut matches = table
            .values()
            .filter(|c| sameDirectory(c.state.directory.as_deref(), directory));
        let first = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        Some(first.snapshot())
    }

    /// 核实先前绑定的连接实例仍在且未切换目录。
    pub fn verifyPinned(
        &self,
        connectionId: &str,
        instanceId: Uuid,
        directory: &str,
    ) -> Result<(), String> {
        let table = self.connections.lock();
        let Some(conn) = table.get(connectionId) else {
            return Err("发起对话的工作台页面已断开或切换目录".into());
        };
        if conn.instanceId != instanceId
            || !sameDirectory(conn.state.directory.as_deref(), directory)
        {
            return Err("发起对话的工作台页面已断开或切换目录".into());
        }
        Ok(())
    }

    pub fn connect(
        self: &Arc<Self>,
        id: String,
        leaseClient: Option<String>,
    ) -> Result<(Uuid, mpsc::UnboundedReceiver<String>), (StatusCode, String)> {
        let mut table = self.connections.lock();
        if table.contains_key(&id) {
            return Err((StatusCode::CONFLICT, "控制连接已存在".into()));
        }
        let (tx, rx) = mpsc::unbounded_channel();
        let instanceId = Uuid::new_v4();
        let _ = tx.send(format!("data: {}\n\n", json!({ "type": "ready" })));
        table.insert(
            id.clone(),
            Connection {
                id,
                instanceId,
                leaseClient,
                revision: 0,
                state: ControlState::default(),
                sender: tx,
                pending: None,
            },
        );
        Ok((instanceId, rx))
    }

    pub fn disconnect(&self, id: &str, instanceId: Uuid) {
        let mut table = self.connections.lock();
        let remove = table
            .get(id)
            .is_some_and(|conn| conn.instanceId == instanceId);
        if !remove {
            return;
        }
        if let Some(mut conn) = table.remove(id)
            && let Some(pending) = conn.pending.take()
        {
            pending.interrupt("Coda Bot 页面已断开，操作已取消");
        }
    }

    pub fn updateState(
        &self,
        id: &str,
        revision: u64,
        state: ControlState,
        leaseClient: Option<&str>,
    ) -> Result<(), (StatusCode, String)> {
        let mut table = self.connections.lock();
        let Some(conn) = table.get_mut(id) else {
            return Err((
                StatusCode::BAD_REQUEST,
                "Coda Bot 页面已断开，请重新调用 getAppState".into(),
            ));
        };
        if let Some(expected) = conn.leaseClient.as_deref()
            && leaseClient.is_some_and(|actual| actual != expected)
        {
            return Err((StatusCode::FORBIDDEN, "控制连接身份不匹配".into()));
        }
        if revision <= conn.revision {
            return Ok(());
        }
        conn.revision = revision;
        // 页面切换项目或工作台时，立即使绑定旧目录/旧画布的在途命令失效。
        let dirChanged = conn
            .pending
            .as_ref()
            .and_then(|p| p.directory.as_deref())
            .is_some_and(|dir| !sameDirectory(state.directory.as_deref(), dir));
        let canvasChanged = conn
            .pending
            .as_ref()
            .and_then(|p| p.canvasId.as_deref())
            .is_some_and(|canvas| state.canvasId.as_deref() != Some(canvas));
        conn.state = state;
        if (dirChanged || canvasChanged)
            && let Some(pending) = conn.pending.take()
        {
            let _ = conn.sender.send(format!(
                "data: {}\n\n",
                json!({ "type": "cancel", "callId": pending.id })
            ));
            let reason = if dirChanged {
                "工作区已切换，请重新调用 getAppState"
            } else {
                "目标工作台已切换，请重新获取 getAppState"
            };
            pending.interrupt(reason);
        }
        Ok(())
    }

    pub fn finishCall(
        &self,
        connectionId: &str,
        callId: &str,
        result: Option<Value>,
        error: Option<String>,
        leaseClient: Option<&str>,
    ) -> Result<(), (StatusCode, String)> {
        let mut table = self.connections.lock();
        let Some(conn) = table.get_mut(connectionId) else {
            return Err((
                StatusCode::BAD_REQUEST,
                "Coda Bot 页面已断开，请重新调用 getAppState".into(),
            ));
        };
        if let Some(expected) = conn.leaseClient.as_deref()
            && leaseClient.is_some_and(|actual| actual != expected)
        {
            return Err((StatusCode::FORBIDDEN, "控制连接身份不匹配".into()));
        }
        if conn.pending.as_ref().is_none_or(|p| p.id != callId) {
            return Err((StatusCode::NOT_FOUND, "控制命令已取消或不存在".into()));
        }
        let pending = conn.pending.take().expect("已核对存在");
        if let Some(dir) = pending.directory.as_deref()
            && !sameDirectory(conn.state.directory.as_deref(), dir)
        {
            pending.interrupt("工作区已切换，请重新调用 getAppState");
            return Ok(());
        }
        if let Some(canvas) = pending.canvasId.as_deref()
            && conn.state.canvasId.as_deref() != Some(canvas)
        {
            pending.interrupt("目标工作台已切换，请重新获取 getAppState");
            return Ok(());
        }
        let outcome = match error {
            Some(message) => Err(PageFailure::Rejected(message)),
            None => Ok(result.unwrap_or(Value::Null)),
        };
        let _ = pending.finish.send(outcome);
        Ok(())
    }

    /// MCP 开关关闭或凭证轮换时断开全部控制连接并中止在途命令。
    pub fn resetAll(&self, reason: &str) {
        let drained: Vec<Connection> = self.connections.lock().drain().map(|(_, v)| v).collect();
        for mut conn in drained {
            if let Some(pending) = conn.pending.take() {
                pending.interrupt(reason);
            }
            drop(conn.sender);
        }
    }

    /// 向指定页面发送控制命令并等待回传；调用前重核连接实例、活动目录与工作台标识。
    pub async fn callControlSimple(
        &self,
        connectionId: &str,
        name: &str,
        args: Value,
        directory: Option<&str>,
    ) -> Result<Value, String> {
        let cancel = CancellationToken::new();
        self.callControl(connectionId, None, name, args, directory, None, &cancel)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn callControl(
        &self,
        connectionId: &str,
        expectedInstance: Option<Uuid>,
        name: &str,
        args: Value,
        directory: Option<&str>,
        expectedCanvasId: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        self.callPage(
            connectionId,
            expectedInstance,
            name,
            args,
            directory,
            expectedCanvasId,
            cancel,
        )
        .await
        .map_err(String::from)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn callPage(
        &self,
        connectionId: &str,
        expectedInstance: Option<Uuid>,
        name: &str,
        args: Value,
        directory: Option<&str>,
        expectedCanvasId: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Value, PageFailure> {
        if cancel.is_cancelled() {
            return Err("控制命令已取消或超时".into());
        }
        let callId = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut table = self.connections.lock();
            let Some(conn) = table.get_mut(connectionId) else {
                return Err("Coda Bot 页面已断开，请重新调用 getAppState".into());
            };
            if expectedInstance.is_some_and(|inst| conn.instanceId != inst) {
                return Err("发起对话的工作台页面已断开或切换目录".into());
            }
            if conn.pending.is_some() {
                return Err("此页面正在执行另一条控制命令，请等待完成".into());
            }
            if let Some(dir) = directory
                && !sameDirectory(conn.state.directory.as_deref(), dir)
            {
                return Err("工作区已切换，请重新调用 getAppState".into());
            }
            if let Some(canvas) = expectedCanvasId
                && conn.state.canvasId.as_deref() != Some(canvas)
            {
                return Err("目标工作台已切换，请重新获取 getAppState".into());
            }
            let payload = if let Some(dir) = directory {
                json!({ "type": "call", "callId": callId, "name": name, "args": args, "directory": dir })
            } else {
                json!({ "type": "call", "callId": callId, "name": name, "args": args })
            };
            if conn
                .sender
                .send(format!("data: {}\n\n", payload))
                .is_err()
            {
                return Err("Coda Bot 页面已断开，操作已取消".into());
            }
            conn.pending = Some(PendingCall {
                id: callId.clone(),
                directory: directory.map(str::to_owned),
                canvasId: expectedCanvasId.map(str::to_owned),
                finish: tx,
            });
        }

        // future 被丢弃（如外部 MCP 取消或连接关闭）时，同步向页面发 cancel 并释放 pending 槽位。
        struct CallGuard<'a> {
            control: &'a PageControl,
            connectionId: &'a str,
            callId: String,
            armed: bool,
        }
        impl Drop for CallGuard<'_> {
            fn drop(&mut self) {
                if !self.armed {
                    return;
                }
                let mut table = self.control.connections.lock();
                if let Some(conn) = table.get_mut(self.connectionId)
                    && conn.pending.as_ref().is_some_and(|p| p.id == self.callId)
                {
                    conn.pending.take();
                    let _ = conn.sender.send(format!(
                        "data: {}\n\n",
                        json!({ "type": "cancel", "callId": self.callId })
                    ));
                }
            }
        }
        let mut guard = CallGuard {
            control: self,
            connectionId,
            callId,
            armed: true,
        };

        // ACT: A2A/MCP 的转写与 Agent 共用浏览器 ASR 超时，避免长音频在两分钟时被截断。
        let noTimeout = name == "transcribeAudio";
        let outcome = if noTimeout {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => None,
                res = rx => Some(res),
            }
        } else {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => None,
                _ = tokio::time::sleep(defaultCallTimeout) => None,
                res = rx => Some(res),
            }
        };
        match outcome {
            Some(Ok(result)) => {
                guard.armed = false;
                result
            }
            Some(Err(_)) => {
                guard.armed = false;
                Err(PageFailure::Interrupted(
                    "Coda Bot 页面已断开，操作已取消".into(),
                ))
            }
            None => {
                // guard drop 负责发送 cancel 帧并清理 pending。
                Err(PageFailure::Interrupted("控制命令已取消或超时".into()))
            }
        }
    }
}

pub(crate) fn sameDirectory(actual: Option<&str>, expected: &str) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    let cleanActual = coda_core::path::normalizeDirectoryInput(actual);
    let cleanExpected = coda_core::path::normalizeDirectoryInput(expected);
    if cleanActual == cleanExpected {
        return true;
    }
    match (
        coda_core::path::canonicalizePath(Path::new(&cleanActual)),
        coda_core::path::canonicalizePath(Path::new(&cleanExpected)),
    ) {
        (Ok(a), Ok(b)) => {
            coda_core::path::isSameOrWithinPath(&a, &b)
                && coda_core::path::isSameOrWithinPath(&b, &a)
        }
        _ => false,
    }
}

/// 将原生 `canvas` 插件的回调转发到原生 `PageControl`，调用时重核连接、目录与画布。
pub struct PageControlCanvasCaller {
    pub control: Arc<PageControl>,
    pub connectionId: String,
    pub instanceId: Uuid,
    pub directory: String,
    pub canvasId: Option<String>,
}

#[async_trait::async_trait]
impl CanvasCaller for PageControlCanvasCaller {
    async fn call(
        &self,
        name: &str,
        args: Value,
        _timeout: Option<Duration>,
        cancel: &CancellationToken,
    ) -> Result<Value, PageFailure> {
        self.control
            .callPage(
                &self.connectionId,
                Some(self.instanceId),
                name,
                args,
                Some(&self.directory),
                self.canvasId.as_deref(),
                cancel,
            )
            .await
    }
}

struct DisconnectGuard {
    control: Arc<PageControl>,
    id: String,
    instanceId: Uuid,
}

impl Drop for DisconnectGuard {
    fn drop(&mut self) {
        self.control.disconnect(&self.id, self.instanceId);
    }
}

fn readHeader<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request.headers().get(name).and_then(|v| v.to_str().ok())
}

fn readLease(request: &Request) -> Option<String> {
    readHeader(request, "x-coda-lease")
        .filter(|s| !s.is_empty() && s.len() <= 128 && !s.bytes().any(|b| b < 0x20 || b == 0x7f))
        .map(str::to_owned)
}

fn jsonEnvelope(status: StatusCode, code: u16, data: Value, message: String) -> Response {
    (
        status,
        Json(json!({ "code": code, "data": data, "message": message })),
    )
        .into_response()
}

pub(crate) fn isControlPath(method: &Method, path: &str) -> bool {
    let normalized = path.strip_suffix('/').unwrap_or(path);
    matches!(
        (method, normalized),
        (&Method::GET, "/api/mcp/control/events")
            | (&Method::POST, "/api/mcp/control/state")
            | (&Method::POST, "/api/mcp/control/result")
            | (&Method::GET, "/api/mcp/status")
    )
}

/// 处理 `/api/mcp/control/{events,state,result}` 与 `/api/mcp/status`。
pub(crate) async fn handleControlRoute(
    request: Request,
    fromApp: bool,
    pageControl: &Arc<PageControl>,
    access: &Access,
    locale: &dyn LocaleService,
    runtimeStatus: Value,
) -> Response {
    let language = locale.resolve(readHeader(&request, "accept-language"));
    let translate = |msg: &str| locale.translate(&language, msg);
    let path = request
        .uri()
        .path()
        .strip_suffix('/')
        .unwrap_or(request.uri().path())
        .to_ascii_lowercase();
    let method = request.method().clone();
    let workspaceHeader = readHeader(&request, "x-coda-workspace") == Some("1");

    let mut response = if !fromApp || !workspaceHeader {
        jsonEnvelope(
            StatusCode::FORBIDDEN,
            403,
            Value::Null,
            translate("只允许 Coda Bot 页面访问控制连接"),
        )
    } else if method == Method::GET && path == "/api/mcp/status" {
        let enabled = access.current().is_some_and(|(s, _)| s.enabled);
        let mut payload = runtimeStatus;
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("enabled".into(), json!(enabled));
            obj.insert("connections".into(), json!(pageControl.listConnections()));
        }
        let mut resp = jsonEnvelope(StatusCode::OK, 200, payload, translate("成功"));
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        resp
    } else if access.authorize(request.headers(), false).is_none() {
        jsonEnvelope(
            StatusCode::FORBIDDEN,
            403,
            Value::Null,
            translate("MCP 未开启或访问凭证无效"),
        )
    } else {
        let lease = readLease(&request);
        match (method, path.as_str()) {
            (Method::GET, "/api/mcp/control/events") => {
                let connId = url::form_urlencoded::parse(
                    request.uri().query().unwrap_or_default().as_bytes(),
                )
                .find(|(k, _)| k == "connectionId")
                .map(|(_, v)| v.into_owned());
                match connId.filter(|id| Uuid::parse_str(id).is_ok()) {
                    None => jsonEnvelope(
                        StatusCode::BAD_REQUEST,
                        400,
                        json!(["字段 connectionId 参数无效"]),
                        translate("参数错误"),
                    ),
                    Some(id) => match pageControl.connect(id.clone(), lease) {
                        Err((status, msg)) => {
                            jsonEnvelope(status, status.as_u16(), Value::Null, translate(&msg))
                        }
                        Ok((instanceId, receiver)) => {
                            let guard = DisconnectGuard {
                                control: pageControl.clone(),
                                id,
                                instanceId,
                            };
                            let body = stream::unfold(
                                (receiver, guard),
                                |(mut rx, guard)| async move {
                                    let frame =
                                        match tokio::time::timeout(keepAliveInterval, rx.recv())
                                            .await
                                        {
                                            Err(_) => ": keepalive\n\n".to_owned(),
                                            Ok(Some(line)) => line,
                                            Ok(None) => return None,
                                        };
                                    Some((Ok::<_, Infallible>(Bytes::from(frame)), (rx, guard)))
                                },
                            );
                            let mut resp = Response::new(Body::from_stream(body));
                            *resp.status_mut() = StatusCode::OK;
                            let headers = resp.headers_mut();
                            headers.insert(
                                header::CONTENT_TYPE,
                                HeaderValue::from_static("text/event-stream"),
                            );
                            headers.insert(
                                header::CACHE_CONTROL,
                                HeaderValue::from_static("no-cache, no-transform"),
                            );
                            headers.insert(
                                HeaderName::from_static("x-accel-buffering"),
                                HeaderValue::from_static("no"),
                            );
                            resp
                        }
                    },
                }
            }
            (Method::POST, "/api/mcp/control/state") => {
                handleStatePost(request, pageControl, lease.as_deref(), &translate).await
            }
            (Method::POST, "/api/mcp/control/result") => {
                handleResultPost(request, pageControl, lease.as_deref(), &translate).await
            }
            _ => jsonEnvelope(
                StatusCode::NOT_FOUND,
                404,
                Value::Null,
                translate("接口不存在"),
            ),
        }
    };

    let headers = response.headers_mut();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.append(header::VARY, HeaderValue::from_static("Accept-Language"));
    if let Ok(value) = HeaderValue::from_str(&language) {
        headers.insert(header::CONTENT_LANGUAGE, value);
    }
    response
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateRequest {
    connectionId: String,
    revision: u64,
    state: ControlState,
}

async fn handleStatePost(
    request: Request,
    pageControl: &PageControl,
    lease: Option<&str>,
    translate: &(dyn Fn(&str) -> String + Sync),
) -> Response {
    let Ok(bytes) = to_bytes(request.into_body(), maxControlBodyBytes).await else {
        return jsonEnvelope(
            StatusCode::PAYLOAD_TOO_LARGE,
            413,
            Value::Null,
            translate("请求正文过大"),
        );
    };
    let Ok(parsed) = serde_json::from_slice::<StateRequest>(&bytes) else {
        return jsonEnvelope(
            StatusCode::BAD_REQUEST,
            400,
            Value::Null,
            translate("参数错误"),
        );
    };
    if Uuid::parse_str(&parsed.connectionId).is_err() || parsed.revision == 0 {
        return jsonEnvelope(
            StatusCode::BAD_REQUEST,
            400,
            Value::Null,
            translate("参数错误"),
        );
    }
    if let Err(err) = parsed.state.validate() {
        return jsonEnvelope(
            StatusCode::BAD_REQUEST,
            400,
            json!([err]),
            translate("参数错误"),
        );
    }
    match pageControl.updateState(&parsed.connectionId, parsed.revision, parsed.state, lease) {
        Ok(()) => jsonEnvelope(StatusCode::OK, 200, Value::Null, translate("成功")),
        Err((status, msg)) => jsonEnvelope(status, status.as_u16(), Value::Null, translate(&msg)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultRequest {
    connectionId: String,
    callId: String,
    result: Option<Value>,
    error: Option<String>,
}

async fn handleResultPost(
    request: Request,
    pageControl: &PageControl,
    lease: Option<&str>,
    translate: &(dyn Fn(&str) -> String + Sync),
) -> Response {
    let Ok(bytes) = to_bytes(request.into_body(), maxControlBodyBytes).await else {
        return jsonEnvelope(
            StatusCode::PAYLOAD_TOO_LARGE,
            413,
            Value::Null,
            translate("请求正文过大"),
        );
    };
    let Ok(parsed) = serde_json::from_slice::<ResultRequest>(&bytes) else {
        return jsonEnvelope(
            StatusCode::BAD_REQUEST,
            400,
            Value::Null,
            translate("参数错误"),
        );
    };
    if Uuid::parse_str(&parsed.connectionId).is_err()
        || Uuid::parse_str(&parsed.callId).is_err()
        || parsed
            .error
            .as_deref()
            .is_some_and(|e| e.encode_utf16().count() > maxErrorBytes)
    {
        return jsonEnvelope(
            StatusCode::BAD_REQUEST,
            400,
            Value::Null,
            translate("参数错误"),
        );
    }
    match pageControl.finishCall(
        &parsed.connectionId,
        &parsed.callId,
        parsed.result,
        parsed.error,
        lease,
    ) {
        Ok(()) => jsonEnvelope(StatusCode::OK, 200, Value::Null, translate("成功")),
        Err((status, msg)) => jsonEnvelope(status, status.as_u16(), Value::Null, translate(&msg)),
    }
}
