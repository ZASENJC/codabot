use super::*;
use crate::{
    approval::ToolCall,
    history::{RecoveryGate, WorkHistory, toolStart},
    steering::SteeringHistory,
};
use coda_kernel::ToolDispatch;
use std::sync::mpsc::{self, Sender};
use uuid::Uuid;

enum Command {
    Abandon,
    View(Sender<Result<(WorkHistory, Option<String>)>>),
    Append(Option<Uuid>, Value, Sender<Result<String>>),
    Start(String, ToolCall, Sender<Result<Arc<ToolDispatch>>>),
    Close(Sender<Result<History>>),
}

/// 独占 B 会话及其可变借用；磁盘 I/O 在所属线程串行，内核回调不持工作区锁等待自己。
#[derive(Clone)]
pub struct DriverHistory(Arc<Channel>);
struct Channel {
    sender: Sender<Command>,
    gate: Option<RecoveryGate>,
    dispatch: parking_lot::Mutex<Option<Arc<ToolDispatch>>>,
    delivered: parking_lot::Mutex<std::collections::HashSet<String>>,
    initialUserDelivered: AtomicBool,
    initialUserText: parking_lot::Mutex<Option<String>>,
    suppressNextUser: AtomicBool,
    closed: AtomicBool,
    repairing: AtomicBool,
    workspace: Arc<str>,
}
pub(super) struct WeakHistory(std::sync::Weak<Channel>);
impl WeakHistory {
    pub(super) fn upgrade(&self) -> Option<DriverHistory> {
        self.0.upgrade().map(DriverHistory)
    }
}
impl DriverHistory {
    pub(super) fn downgrade(&self) -> WeakHistory {
        WeakHistory(Arc::downgrade(&self.0))
    }
    pub(super) fn abandon(&self) {
        if !self.0.repairing.load(Ordering::Acquire) {
            let _ = self.0.sender.send(Command::Abandon);
        }
    }
    pub(super) fn open(
        mut doc: History,
        model: Arc<dyn e::ModelTransport>,
        tools: Arc<dyn e::ToolHost>,
        track: bool,
    ) -> Result<(Self, Kernel)> {
        let initial = doc.work()?;
        // 持有 Owner 期间只有本回合能追加，旧决议不变。新派发须等 Store 的 CAS 成功才能放行。
        let gate = track
            .then(|| initial.recoveryGate(doc.leaf()))
            .transpose()?;
        let delivered = initial
            .branch(doc.leaf())?
            .into_iter()
            .filter_map(|r| r["id"].as_str().map(String::from))
            .collect();
        let (tx, rx) = mpsc::channel();
        let (ready, kernel) = mpsc::channel();
        std::thread::Builder::new()
            .name("codaHistory".into())
            .spawn(move || {
                let mut native = match doc.beginNative(model, tools) {
                    Ok(native) => native,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                if ready.send(Ok(native.kernel().clone())).is_err() {
                    return;
                }
                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        Command::Abandon => return,
                        Command::View(reply) => {
                            let _ = reply.send(native.view().map_err(Into::into));
                        }
                        Command::Start(run, call, reply) => {
                            let result = (|| {
                                let session = native.sessionId();
                                let dispatch = native.kernel().prepareDispatch(
                                    session,
                                    &run,
                                    &call.toolCallId,
                                    &call.name,
                                    &call.params,
                                )?;
                                let row = toolStart(
                                    session,
                                    dispatch.intentId(),
                                    &call.toolCallId,
                                    &call.name,
                                );
                                native.appendToolStart(row)?;
                                Ok(dispatch)
                            })();
                            let _ = reply.send(result);
                        }
                        Command::Append(id, body, reply) => {
                            let result = match id {
                                Some(id) => (|| {
                                    let (view, _) = native.view()?;
                                    let mut body = body;
                                    if let Some(id) = marked(&view, id, &mut body)? {
                                        return Ok(id);
                                    }
                                    native.appendHost(body)
                                })(),
                                None => native.appendHost(body),
                            };
                            let _ = reply.send(result.map_err(Into::into));
                        }
                        Command::Close(reply) => {
                            let result = native.finish().map(|_| doc).map_err(Into::into);
                            let _ = reply.send(result);
                            return;
                        }
                    }
                }
            })?;
        let kernel = kernel.recv()??;
        Ok((
            Self(Arc::new(Channel {
                sender: tx,
                gate,
                dispatch: Default::default(),
                delivered: parking_lot::Mutex::new(delivered),
                initialUserDelivered: AtomicBool::new(false),
                initialUserText: parking_lot::Mutex::new(None),
                suppressNextUser: AtomicBool::new(false),
                closed: AtomicBool::new(false),
                repairing: AtomicBool::new(false),
                workspace: kernel.workspaceRoot().into(),
            })),
            kernel,
        ))
    }
    fn call<T>(&self, command: impl FnOnce(Sender<Result<T>>) -> Command) -> Result<T> {
        let (tx, rx) = mpsc::channel();
        self.0
            .sender
            .send(command(tx))
            .map_err(|_| anyhow!("SESSION_CLOSED"))?;
        rx.recv()?
    }
    pub fn view(&self) -> Result<(WorkHistory, Option<String>)> {
        self.call(Command::View)
    }
    pub fn append(&self, body: Value) -> Result<String> {
        self.call(|reply| Command::Append(None, body, reply))
    }
    pub(super) fn checkRecovery(&self) -> crate::history::Result<()> {
        if self.0.dispatch.lock().as_ref().is_some_and(|d| !d.saved()) {
            return Err(KernelError("TOOL_RECOVERY_REQUIRED"));
        }
        Ok(())
    }
    pub(super) fn checkCall(
        &self,
        call: &ToolCall,
        effect: ToolEffect,
        host: &dyn DriverHost,
    ) -> crate::history::Result<()> {
        if effect != ToolEffect::ReadOnly {
            self.checkRecovery()?;
        }
        if effect == ToolEffect::External {
            host.checkInheritedReplay(&call.name, &call.params)?;
            if let Some(gate) = &self.0.gate {
                gate.checkReplay(&call.name, &call.params)?;
            }
        }
        Ok(())
    }
    pub(super) fn start(
        &self,
        run: &str,
        call: &ToolCall,
        effect: ToolEffect,
        host: &dyn DriverHost,
    ) -> Result<Option<Arc<ToolDispatch>>> {
        self.checkCall(call, effect, host)?;
        if effect != ToolEffect::External || self.0.gate.is_none() {
            return Ok(None);
        }
        let dispatch = self.call(|reply| Command::Start(run.to_owned(), call.clone(), reply))?;
        *self.0.dispatch.lock() = Some(dispatch.clone());
        Ok(Some(dispatch))
    }
    pub(super) fn prepareRepair(&self) {
        self.0.repairing.store(true, Ordering::Release);
    }
    pub(super) fn hasDeliveredInitialUser(&self) -> bool {
        self.0.initialUserDelivered.load(Ordering::Acquire)
    }
    pub(super) fn suppressNextUser(&self) {
        self.0.suppressNextUser.store(true, Ordering::Release);
    }
    pub(super) fn clearSuppressNextUser(&self) {
        self.0.suppressNextUser.store(false, Ordering::Release);
    }
    pub(super) fn finish(&self) -> Result<History> {
        let history = self.call(Command::Close)?;
        self.0.closed.store(true, Ordering::Release);
        Ok(history)
    }
}

fn marked(
    view: &WorkHistory,
    id: Uuid,
    body: &mut Value,
) -> crate::history::Result<Option<String>> {
    let key = id.to_string();
    // `WorkHistory::rows()` 经 `restorePiEntry` 展开 `metadata.pi.entry`，同时兼容未展开的原始行路径。
    if let Some(row) = view.rows().iter().find(|r| {
        r["codaSteeringId"] == key
            || r.pointer("/metadata/pi/entry/codaSteeringId")
                .and_then(Value::as_str)
                == Some(key.as_str())
    }) {
        return row["id"]
            .as_str()
            .map(|s| Some(s.into()))
            .ok_or(KernelError("INVALID_ENTRY"));
    }
    body["codaSteeringId"] = json!(key);
    Ok(None)
}
/// Turns 的 repair 可能在驱动返回后重试；内核、输入批次和 B 的唯一锁保持配对到修复确认。
pub(super) struct SteeringLog {
    pub(super) history: DriverHistory,
}
impl std::ops::Deref for SteeringLog {
    type Target = DriverHistory;
    fn deref(&self) -> &Self::Target {
        &self.history
    }
}
impl Drop for SteeringLog {
    fn drop(&mut self) {
        if self.history.0.repairing.load(Ordering::Acquire) {
            let _ = self.history.0.sender.send(Command::Abandon);
        }
    }
}
impl SteeringHistory for SteeringLog {
    fn settled(&self) -> Result<()> {
        if self.history.0.repairing.load(Ordering::Acquire)
            && !self.history.0.closed.load(Ordering::Acquire)
        {
            self.history.finish()?;
        }
        Ok(())
    }
    fn appendOnce(&self, id: Uuid, input: &e::SteeringMessage) -> Result<()> {
        // 内核未确认的插话由宿主补写，媒体路径与内核提交时同样核对。
        let parts = |content: &[e::Content]| -> Result<Vec<Value>> {
            coda_kernel::media::checkContent(&self.0.workspace, content)?;
            content
                .iter()
                .map(|part| {
                    Ok(match part {
                        e::Content::Text { text } => json!({"type":"text","text":text}),
                        e::Content::Image { mime_type, data } => {
                            json!({"type":"image","mimeType":mime_type,"data":data})
                        }
                        e::Content::Audio { .. }
                        | e::Content::Video { .. }
                        | e::Content::Resource { .. } => {
                            coda_kernel::media::row(part).ok_or_else(|| anyhow!("INVALID_MEDIA"))?
                        }
                    })
                })
                .collect()
        };
        let body = match input {
            e::SteeringMessage::User { content } => {
                json!({
                    "type": "message",
                    "message": {
                        "role": "user",
                        "content": parts(content)?,
                        "timestamp": chrono::Utc::now().timestamp_millis(),
                    }
                })
            }
            e::SteeringMessage::Custom(custom) => {
                json!({"type":"custom_message","customType":custom.custom_type,"display":custom.display,"details":custom.details,"content":parts(&custom.content)?})
            }
        };
        self.call(|reply| Command::Append(Some(id), body, reply))
            .map(|_| ())
    }
    fn deliveredSince(&self, cursor: &mut Option<String>) -> Result<Vec<Value>> {
        if self.history.0.closed.load(Ordering::Acquire) {
            return Ok(Vec::new());
        }
        let mut delivered = self.history.0.delivered.lock();
        let (view, leaf) = self.view()?;
        let rows = view.branch(leaf.as_deref())?;
        let mut events = Vec::new();
        for row in &rows {
            let id = row["id"].as_str().ok_or(KernelError("INVALID_ENTRY"))?;
            if delivered.contains(id) {
                continue;
            }
            let text = |parts: &Value| {
                parts.as_str().map(str::to_owned).unwrap_or_else(|| {
                    parts
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|b| b["type"] == "text")
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
            };
            if row["type"] == "message" && row["message"]["role"] == "user" {
                delivered.insert(id.into());
                let contentText = text(&row["message"]["content"]);
                // 双保险：仅抑制非插话（无 codaSteeringId）且正文匹配首条初始用户消息的重复投递行。
                let isSteeringRow = row.get("codaSteeringId").is_some()
                    || row.pointer("/metadata/pi/entry/codaSteeringId").is_some();
                let matchesInitial = !isSteeringRow
                    && self.history.0.initialUserText.lock().as_deref()
                        == Some(contentText.as_str());
                if matchesInitial
                    && self
                        .history
                        .0
                        .suppressNextUser
                        .swap(false, Ordering::AcqRel)
                {
                    continue;
                }
                if !self
                    .history
                    .0
                    .initialUserDelivered
                    .swap(true, Ordering::AcqRel)
                {
                    *self.history.0.initialUserText.lock() = Some(contentText.clone());
                }
                let mut event = json!({"type":"userMessage","id":row["id"],"content":contentText});
                if let Some(original) = rows.iter().rev().find(|r| {
                    r["customType"] == "codaUserMessage" && r["data"]["messageId"] == row["id"]
                }) {
                    for key in ["content", "attachments", "mentions"] {
                        if let Some(v) = original["data"].get(key) {
                            event[key] = v.clone();
                        }
                    }
                }
                events.push(event);
            } else if row["type"] == "custom_message"
                && matches!(
                    row["customType"].as_str(),
                    Some("subAgentReport" | "codaGroupReport")
                )
                && row["display"] == true
            {
                let mut event = row["details"].as_object().cloned().unwrap_or_default();
                event.insert("type".into(), json!("report"));
                event
                    .entry("content")
                    .or_insert_with(|| json!(text(&row["content"])));
                delivered.insert(id.into());
                events.push(Value::Object(event));
            }
        }
        *cursor = leaf;
        Ok(events)
    }
}
