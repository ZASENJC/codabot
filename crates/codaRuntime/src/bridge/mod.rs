//! Rust → Bun 工具桥（N1 过渡协议，见 N1-D 交接文档《工具桥过渡协议 v1》）。
//!
//! 只在 Rust 回合调用仍在 Bun 的旧工具时使用：沿外壳受监管的父子控制通道收发私有帧，
//! WebView、LAN 与公开 `/api` 都到不了执行端。每代 Bun 一份 `Generation`，代终止时撤销全部
//! 在途调用：未发出的报「不可用」，已发出的报「结果未知」，绝不重放；原生回合不等待握手。
//! 执行端只接收 `approval::ApprovedCall` 里复核后的参数，结果经许可统一脱敏。
#![allow(non_snake_case, non_upper_case_globals)]
mod bind;
pub use bind::{Candidate, Candidates};
mod execute;
mod wire;
pub use execute::{BoundContext, Execution, UpdateSink};

use crate::{
    approval::{ApprovedCall, redactResult},
    interactions::{PageChannel, QuestionChannel, pageCallTimeout},
    tools::{RunTarget, Source, ToolSnapshot},
};
use coda_contracts::{KernelToolResult, ToolDescriptor};
use coda_kernel::embedded::CancellationToken;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;
use wire::{Envelope, Kind, Reassembly};

/// 外壳该代 Bun stdin 的写入队列（每项是一整行）。
pub type Writer = mpsc::Sender<Vec<u8>>;

/// 绑定上下文的等待上限，与旧控制请求的 15 秒超时一致。
const bindTimeout: Duration = Duration::from_secs(15);
/// 取消后等待 Bun 收束确认的上限；超时即报「结果未知」。
const cancelAckTimeout: Duration = Duration::from_secs(15);
const eventCapacity: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BridgeError {
    /// 调用没有发出：桌面服务未连接、该代已撤销或写入队列已关闭。工具确定没有执行。
    Unavailable(String),
    /// execute 已发出但结果未知（失联、取消未获确认、帧不一致）。有副作用的工具不得重放。
    Unknown(String),
    /// Bun 确认未执行，例如未知工具、上下文失效、修订不符或负载超限。
    Rejected { code: String, message: String },
    /// 取消已获 Bun 确认，工具已收束。
    Cancelled,
}

impl std::fmt::Display for BridgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(message) => write!(f, "工具暂时不可用：{message}"),
            Self::Unknown(message) => {
                write!(f, "工具执行结果未知：{message}。不要自动重试，先向主人确认")
            }
            Self::Rejected { message, .. } => f.write_str(message),
            Self::Cancelled => f.write_str("工具调用已取消"),
        }
    }
}
impl std::error::Error for BridgeError {}

fn unavailable() -> BridgeError {
    BridgeError::Unavailable("桌面服务未连接".into())
}

/// Bun 端在挂接后报告的插件可用性。
#[derive(Clone, Debug)]
pub struct Catalog {
    generation: String,
    pub revision: u64,
    pub plugins: Vec<Value>,
}

/// 上下文里可执行的旧工具声明；与原生注册取交集、拒绝遮蔽原生保留名由 G 经 `tools::ToolCatalog` 完成。
#[derive(Clone, Debug)]
pub struct BridgeTool {
    pub label: String,
    origin: String,
    pub descriptor: ToolDescriptor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InteractionKind {
    Question,
    Canvas,
    Workbench,
}

/// 画布回调抽象：Work 回合走页面通道 `PageChannel`，对外 MCP 走页面控制 `PageControl`。
#[async_trait::async_trait]
pub trait CanvasCaller: Send + Sync {
    async fn call(
        &self,
        name: &str,
        args: Value,
        timeout: Option<Duration>,
        cancel: &CancellationToken,
    ) -> Result<Value, String>;
}

#[async_trait::async_trait]
impl CanvasCaller for PageChannel {
    async fn call(
        &self,
        name: &str,
        args: Value,
        timeout: Option<Duration>,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        let mut fields = Map::new();
        fields.insert("name".into(), json!(name));
        fields.insert("args".into(), args);
        PageChannel::call(self, fields, timeout, cancel).await
    }
}

/// 按绑定时登记的页面通道处理交互：提问卡、Work 画布与 Coda 工作台。没有对应通道的一律拒绝。
pub type AuthorizeDirectory = Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;
#[derive(Default)]
pub struct PageInteractions {
    pub singleQuestion: Option<Arc<dyn crate::approval::Asker>>,
    pub question: Option<Arc<QuestionChannel>>,
    pub canvas: Option<Arc<PageChannel>>,
    /// 对外 MCP 等无页面流通道的画布调用方（例如经 `PageControl` 执行）。
    pub canvasCaller: Option<Arc<dyn CanvasCaller>>,
    /// G 核实请求有权操作最近工程并返回规范目录。
    pub workbench: Option<(Arc<PageChannel>, AuthorizeDirectory)>,
}

impl PageInteractions {
    pub(crate) fn hasCanvas(&self) -> bool {
        self.canvas.is_some() || self.canvasCaller.is_some()
    }

    async fn handle(
        &self,
        kind: InteractionKind,
        permit: &ApprovedCall,
        ownerQuestion: bool,
        body: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        use crate::approval::Asker;
        let Value::Object(mut body) = body else {
            return Err("无效的交互请求".into());
        };
        let take = |body: &mut Map<String, Value>, keys: &[&str]| -> Map<String, Value> {
            keys.iter()
                .filter_map(|key| body.remove(*key).map(|value| ((*key).to_owned(), value)))
                .collect()
        };
        match kind {
            InteractionKind::Question => {
                let request = body.remove("request").ok_or("无效的提问")?;
                if let Some(single) = &self.singleQuestion {
                    return single.ask(permit.toolCallId(), request, cancel).await;
                }
                let question = self.question.as_ref().ok_or("此对话没有提问通道")?;
                if ownerQuestion {
                    let (answer, proof) = question
                        .askOwner(permit.toolCallId(), request, cancel)
                        .await?;
                    if let Some(proof) = proof {
                        permit.recordAnswer(proof).map_err(|e| e.to_string())?;
                    }
                    Ok(answer)
                } else {
                    question.ask(permit.toolCallId(), request, cancel).await
                }
            }
            InteractionKind::Canvas => {
                if body.get("name").and_then(Value::as_str) != Some(permit.name())
                    || body.get("args") != Some(permit.params())
                {
                    return Err("画布操作与许可不一致".into());
                }
                // ACT: 音频按实际时长播放，转写由浏览器检测停滞与收尾超时，仍接受本轮取消。
                let name = body
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let timeout = (name != "transcribeAudio").then_some(pageCallTimeout);
                if let Some(canvas) = &self.canvas {
                    canvas
                        .call(take(&mut body, &["name", "args"]), timeout, cancel)
                        .await
                } else if let Some(caller) = &self.canvasCaller {
                    let args = body.remove("args").unwrap_or_else(|| json!({}));
                    caller.call(&name, args, timeout, cancel).await
                } else {
                    Err("此对话没有打开的工作台".into())
                }
            }
            InteractionKind::Workbench => {
                let (workbench, authorize) =
                    self.workbench.as_ref().ok_or("此对话没有工作台通道")?;
                if !matches!(
                    permit.name(),
                    "getDocument" | "openDocument" | "writeDocument" | "switchPanel"
                ) {
                    return Err("未授权的文档操作".into());
                }
                let mut expected = permit.params().clone();
                let args = expected.as_object_mut().ok_or("文档参数无效")?;
                let directory = args.remove("directory").ok_or("文档目录缺失")?;
                if body.get("directory") != Some(&directory)
                    || body.get("name").and_then(Value::as_str) != Some(permit.name())
                    || body.get("args") != Some(&expected)
                {
                    return Err("文档操作与许可不一致".into());
                }
                body.insert(
                    "directory".into(),
                    json!(authorize(directory.as_str().ok_or("文档目录无效")?)?),
                );
                let fields = take(&mut body, &["directory", "name", "args"]);
                workbench.call(fields, Some(pageCallTimeout), cancel).await
            }
        }
    }
}

enum Terminal {
    Result(KernelToolResult, bool),
    Rejected { code: String, message: String },
    Unknown(String),
    Cancelled,
}

enum Inbound {
    Interaction {
        kind: InteractionKind,
        interactionId: String,
        seq: u64,
        body: Value,
    },
}

struct CallSlot {
    sessionId: String,
    runId: String,
    toolCallId: String,
    contextId: String,
    lastSeq: u64,
    scope: CancellationToken,
    deadline: tokio::time::Instant,
    approved: Arc<ApprovedCall>,
    events: mpsc::Sender<Inbound>,
    onUpdate: UpdateSink,
    terminal: Option<oneshot::Sender<Terminal>>,
}

impl CallSlot {
    fn stopping(&self) -> bool {
        use futures_util::FutureExt;
        self.scope.is_cancelled()
            || tokio::time::Instant::now() >= self.deadline
            || self.approved.cancelled().now_or_never().is_some()
    }

    fn end(&mut self, terminal: Terminal) {
        if let Some(sender) = self.terminal.take() {
            let _ = sender.send(terminal);
        }
    }
}

#[derive(Default)]
struct State {
    teamEvents: HashMap<String, mpsc::Sender<Value>>,
    calls: HashMap<String, CallSlot>,
    binds: HashMap<String, oneshot::Sender<Result<Value, BridgeError>>>,
    catalog: Option<Catalog>,
    chunks: HashMap<(String, u64), Reassembly>,
    buffered: usize,
}

/// 外壳持有的入口：每代 Bun 启动时开一代，上一代随之撤销。
#[derive(Default)]
pub struct ToolBridge {
    current: Mutex<Option<Arc<Generation>>>,
    documents: Arc<Mutex<Vec<std::path::PathBuf>>>,
}

impl ToolBridge {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    /// 生成新的代标识（写进 boot 帧）并撤销上一代的全部桥接项。
    pub fn openDocuments(&self) -> Vec<std::path::PathBuf> {
        self.documents.lock().clone()
    }

    pub fn open(&self) -> Arc<Generation> {
        let generation = Arc::new(Generation {
            id: Uuid::new_v4().to_string(),
            writer: Mutex::default(),
            documents: self.documents.clone(),
            serial: tokio::sync::Mutex::new(0),
            revoked: CancellationToken::new(),
            state: Mutex::default(),
        });
        if let Some(previous) = self.current.lock().replace(generation.clone()) {
            previous.revoke();
        }
        generation
    }

    /// 当前可用的一代；Bun 未连接或已撤销时为 None，调用方直接报「不可用」，不等待握手。
    pub fn current(&self) -> Option<Arc<Generation>> {
        self.current
            .lock()
            .as_ref()
            .filter(|g| !g.revoked.is_cancelled())
            .cloned()
    }
}

pub struct Generation {
    documents: Arc<Mutex<Vec<std::path::PathBuf>>>,
    id: String,
    serial: tokio::sync::Mutex<u64>,
    writer: Mutex<Option<Weak<Writer>>>,
    revoked: CancellationToken,
    state: Mutex<State>,
}

fn nowMs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn bridgeOrigin(reg: &crate::tools::Registration) -> Option<String> {
    let name = reg.name();
    if crate::tools::collabBridgeTool(name) {
        return (reg.source == crate::tools::Source::Host).then(|| "host".to_owned());
    }
    if matches!(
        name,
        "read"
            | "write"
            | "edit"
            | "ls"
            | "grep"
            | "glob"
            | "bash"
            | "memory"
            | "otherAgentMemory"
            | "subAgent"
            | "runTeam"
            | "runAgent"
            | "delegate"
            | "loadTools"
    ) {
        return None;
    }
    Some(match &reg.source {
        crate::tools::Source::TeamPlugin(name) => format!("teamPlugin:{name}"),
        Source::Plugin(id) => format!("plugin:{id}"),
        Source::Host => "host".into(),
        Source::ExternalMcp { enabled: true, .. } => "externalMcp".into(),
        _ => return None,
    })
}
impl Generation {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// 只保存该代写入队列的弱引用，晚到的帧不会写进下一代，也不阻止外壳关闭 stdin。
    pub fn connect(&self, writer: Weak<Writer>) {
        *self.writer.lock() = Some(writer);
    }

    pub fn catalog(&self) -> Option<Catalog> {
        self.state.lock().catalog.clone()
    }

    /// Bun 退出、重启或停服：已发出的调用报结果未知，等待中的绑定报不可用。
    pub fn revoke(&self) {
        self.revoked.cancel();
        let mut state = self.state.lock();
        for slot in state.calls.values_mut() {
            slot.end(Terminal::Unknown("桌面服务已断开".into()));
        }
        for (_, bind) in state.binds.drain() {
            let _ = bind.send(Err(unavailable()));
        }
        state.chunks.clear();
        state.buffered = 0;
    }

    fn sender(&self) -> Option<Arc<Writer>> {
        if self.revoked.is_cancelled() {
            return None;
        }
        self.writer.lock().as_ref()?.upgrade()
    }

    /// 写入一组行；只有全部入队才算发出（Bun 只在收到目标帧后才执行）。
    async fn write(&self, frame: &Envelope) -> Result<(), BridgeError> {
        let lines = wire::encode(frame).ok_or_else(|| BridgeError::Rejected {
            code: "payloadTooLarge".into(),
            message: "工具参数超过工具桥的大小上限".into(),
        })?;
        let sender = self.sender().ok_or_else(unavailable)?;
        for line in lines {
            tokio::select! {
                biased;
                _ = self.revoked.cancelled() => return Err(unavailable()),
                sent = sender.send(line) => sent.map_err(|_| unavailable())?,
            }
        }
        Ok(())
    }

    /// 非阻塞写入，用于释放上下文等无需确认的帧。
    fn post(&self, frame: &Envelope) {
        if let (Some(sender), Some(lines)) = (self.sender(), wire::encode(frame)) {
            for line in lines {
                if let Err(mpsc::error::TrySendError::Full(line)) = sender.try_send(line)
                    && let Ok(runtime) = tokio::runtime::Handle::try_current()
                {
                    let sender = sender.clone();
                    runtime.spawn(async move {
                        let _ = tokio::time::timeout(bindTimeout, sender.send(line)).await;
                    });
                }
            }
        }
    }

    fn release(&self, contextId: &str) {
        self.post(&Envelope::new(
            Kind::Release,
            &self.id,
            json!({"contextId": contextId}),
        ));
    }

    /// 外壳读取线程收到带 `type: "legacyTool"` 的控制帧时调用。不符的帧丢弃，不影响其他调用。
    pub fn receive(&self, frame: Value) {
        let Ok(mut frame) = serde_json::from_value::<Envelope>(frame) else {
            eprintln!("工具桥收到无效帧，已丢弃");
            return;
        };
        if frame.v != 1
            || frame.generation != self.id
            || !frame.validIds()
            || self.revoked.is_cancelled()
        {
            return;
        }
        let mut state = self.state.lock();
        if frame.kind == Kind::TeamEvent
            && frame.seq == 0
            && frame.sessionId.is_empty()
            && frame.runId.is_empty()
            && frame.toolCallId.is_empty()
        {
            if let Some(tx) = state.teamEvents.get(&frame.requestId)
                && tx.try_send(frame.body).is_err()
            {
                if let Some(reply) = state.binds.remove(&frame.requestId) {
                    let _ = reply.send(Err(BridgeError::Unknown("团队事件传输失败".into())));
                }
                self.release(&frame.requestId);
            }
            return;
        }
        if let Some(slot) = state.calls.get(&frame.requestId) {
            if slot.terminal.is_none()
                || frame.sessionId != slot.sessionId
                || frame.runId != slot.runId
                || frame.toolCallId != slot.toolCallId
            {
                return;
            }
            if frame.seq != slot.lastSeq + 1 {
                return self.fault(&mut state, &frame.requestId, "工具响应序号不连续");
            }
        } else if !frame.sessionId.is_empty()
            || !frame.runId.is_empty()
            || !frame.toolCallId.is_empty()
            || !(state.binds.contains_key(&frame.requestId) && frame.seq == 1
                || frame.requestId.is_empty()
                    && frame.seq == 0
                    && matches!(frame.kind, Kind::Catalog | Kind::Documents))
        {
            return;
        }
        if frame.kind == Kind::Chunk {
            self.chunk(&mut state, &frame);
            return;
        }
        if wire::isChunkedHeader(&frame.body) {
            let key = (frame.requestId.clone(), frame.seq);
            let assembled = state.chunks.remove(&key).ok_or("分块未收齐").and_then(|r| {
                state.buffered = state.buffered.saturating_sub(r.bytes.len());
                r.finish(&frame.body)
            });
            match assembled {
                Ok(body) => frame.body = body,
                Err(message) => return self.fault(&mut state, &frame.requestId, message),
            }
        }
        if let Some(slot) = state.calls.get_mut(&frame.requestId)
            && slot.stopping()
        {
            slot.lastSeq = frame.seq;
            match frame.kind {
                Kind::Result => {
                    slot.end(Terminal::Unknown("已请求取消，工具随后返回了结果".into()))
                }
                Kind::Error if frame.body["outcome"] == "notStarted" => {
                    slot.end(Terminal::Cancelled)
                }
                Kind::Error => slot.end(Terminal::Unknown("工具未确认取消".into())),
                Kind::Cancelled => slot.end(Terminal::Cancelled),
                _ => {} // 已入确认窗口，后续进度与页面交互均不发布。
            }
            return;
        }
        if frame.kind == Kind::Update {
            if let Some(slot) = state.calls.get_mut(&frame.requestId) {
                if let Ok(partial) = serde_json::from_value(frame.body["result"].take()) {
                    slot.lastSeq = frame.seq;
                    let update = slot.onUpdate.clone();
                    drop(state);
                    update(redactResult(partial));
                } else {
                    slot.end(Terminal::Unknown("工具进度格式无效".into()));
                }
            }
            return;
        }
        match frame.kind {
            Kind::Documents => {
                if let Some(values) = frame.body["paths"].as_array()
                    && values.len() <= 16384
                {
                    let paths: Option<Vec<_>> = values
                        .iter()
                        .map(|v| {
                            v.as_str()
                                .filter(|p| p.len() <= 32768)
                                .map(std::path::PathBuf::from)
                                .filter(|p| p.is_absolute())
                        })
                        .collect();
                    if let Some(paths) = paths {
                        *self.documents.lock() = paths;
                    }
                }
            }
            Kind::Catalog => {
                if let (Some(revision), Some(plugins)) = (
                    frame.body["revision"].as_u64(),
                    frame.body["plugins"].as_array(),
                ) && revision > state.catalog.as_ref().map_or(0, |catalog| catalog.revision)
                {
                    state.catalog = Some(Catalog {
                        generation: self.id.clone(),
                        revision,
                        plugins: plugins.clone(),
                    });
                }
            }
            Kind::Bound | Kind::Error if state.binds.contains_key(&frame.requestId) => {
                let reply = state.binds.remove(&frame.requestId).expect("已核对存在");
                let _ = reply.send(if frame.kind == Kind::Bound {
                    Ok(frame.body)
                } else {
                    Err(BridgeError::Unavailable(
                        frame.body["message"]
                            .as_str()
                            .unwrap_or("工具上下文绑定失败")
                            .into(),
                    ))
                });
            }
            Kind::Update
            | Kind::Result
            | Kind::Error
            | Kind::Cancelled
            | Kind::Question
            | Kind::Canvas
            | Kind::Workbench => self.callFrame(&mut state, frame),
            // Rust → Bun 方向的 kind 从 Bun 发来时一律丢弃。
            _ => {}
        }
    }

    fn chunk(&self, state: &mut State, frame: &Envelope) {
        // 只为在途调用与等待中的绑定缓存分块，其余直接丢弃。
        let lastSeq = match state.calls.get(&frame.requestId) {
            Some(slot) => slot.lastSeq,
            None if state.binds.contains_key(&frame.requestId) => 0,
            None => return,
        };
        if frame.seq <= lastSeq {
            return self.fault(state, &frame.requestId, "分块序号不递增");
        }
        let key = (frame.requestId.clone(), frame.seq);
        let pushed = state
            .chunks
            .entry(key.clone())
            .or_default()
            .push(&frame.body);
        if let Ok(bytes) = pushed {
            state.buffered += bytes;
            if state.buffered <= wire::maxBufferedBytes {
                return;
            }
        }
        if let Some(dropped) = state.chunks.remove(&key) {
            state.buffered = state.buffered.saturating_sub(dropped.bytes.len());
        }
        self.fault(state, &frame.requestId, "分块无效或超过上限");
    }

    /// 帧与在途调用不一致：按结果未知结束该调用，并请 Bun 停止它。
    fn fault(&self, state: &mut State, requestId: &str, message: &str) {
        if let Some(bind) = state.binds.remove(requestId) {
            let _ = bind.send(Err(unavailable()));
        }
        if let Some(slot) = state.calls.get_mut(requestId) {
            slot.end(Terminal::Unknown(format!("工具桥帧无效（{message}）")));
        }
    }

    fn callFrame(&self, state: &mut State, frame: Envelope) {
        let Some(slot) = state.calls.get_mut(&frame.requestId) else {
            return; // 已结束或不属于本代的帧，丢弃。
        };
        slot.lastSeq = frame.seq;
        let body = frame.body;
        let result = || serde_json::from_value::<KernelToolResult>(body["result"].clone()).ok();
        match frame.kind {
            Kind::Result => match result() {
                Some(value) => {
                    let notCreated = body["taskNotCreated"] == json!(true);
                    slot.end(Terminal::Result(value, notCreated));
                }
                None => slot.end(Terminal::Unknown("工具结果格式无效".into())),
            },
            Kind::Error => {
                let text = |key: &str| body[key].as_str().unwrap_or_default().to_owned();
                slot.end(if body["outcome"] == json!("notStarted") {
                    Terminal::Rejected {
                        code: text("code"),
                        message: text("message"),
                    }
                } else {
                    Terminal::Unknown(text("message"))
                });
            }
            Kind::Cancelled => slot.end(Terminal::Cancelled),
            kind => {
                let interaction = match kind {
                    Kind::Question => InteractionKind::Question,
                    Kind::Canvas => InteractionKind::Canvas,
                    _ => InteractionKind::Workbench,
                };
                let interactionId = body["interactionId"].as_str().map(str::to_owned);
                match interactionId {
                    Some(interactionId) if body["contextId"] == json!(slot.contextId) => {
                        let event = Inbound::Interaction {
                            kind: interaction,
                            interactionId,
                            seq: frame.seq,
                            body,
                        };
                        if slot.events.try_send(event).is_err() {
                            slot.end(Terminal::Unknown("工具交互请求过多".into()));
                        }
                    }
                    _ => slot.end(Terminal::Unknown("工具交互不属于本次调用".into())),
                }
            }
        }
    }
}
