//! 原生页面控制。
//!
//! 维护已连接页面的 SSE 控制通道、状态快照与修订号、打开文档列表与调用时重核：
//! 页面断开、切换工作区或切换工作台时，旧命令与旧结果立即失效。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{interactions::PageFailure, request::sameDirectory};
use axum::http::StatusCode;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const defaultCallTimeout: Duration = Duration::from_secs(120);
const maxStateProjects: usize = 1000;
const maxStateTools: usize = 10000;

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
