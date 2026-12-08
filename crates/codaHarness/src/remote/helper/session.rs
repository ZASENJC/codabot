//! 助手会话：经一条 `exec` 流通道与远端助手交换 JSON 行（协议见助手包 `main.rs` 的模块说明）。
//! 请求按编号多路复用，监听事件走独立队列；任何通道故障都使会话失效，调用方据此回退无代理方案。

use super::super::RemoteError;
use super::super::link::{LinkInbound, parseInbound};
use super::super::execStream::{ExecStream, StreamInput, StreamItem};
use bytes::Bytes;
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

/// 响应头行大小上限（目录列表可能很大）。
const lineMax: usize = 256 << 20;

/// 助手调用失败：通道已断（会话作废）或助手明确拒绝（会话仍可用）。
#[derive(Clone, Debug)]
pub(crate) enum HelperError {
    Broken(String),
    Remote { code: String, message: String },
}

impl HelperError {
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Broken(reason) => reason.clone(),
            Self::Remote { code, message } => format!("助手拒绝请求（{code}）：{message}"),
        }
    }
}

impl From<HelperError> for RemoteError {
    fn from(e: HelperError) -> Self {
        RemoteError::new(502, None, e.text())
    }
}

/// 一次响应：JSON 字段与可选载荷。
pub(crate) struct Reply {
    pub fields: Value,
    pub payload: Vec<u8>,
}

/// 助手主动推送的事件。
pub(crate) enum HelperEvent {
    Watch { paths: Vec<String>, rescan: bool },
    Degraded(String),
}

type Waiter = oneshot::Sender<Result<Reply, HelperError>>;

struct Shared {
    pending: Mutex<HashMap<u64, Waiter>>,
    alive: AtomicBool,
    next: AtomicU64,
    bytesIn: AtomicU64,
    bytesOut: AtomicU64,
    /// 流结束时的退出码（`Some(None)` 表示被信号结束）。
    exit: Mutex<Option<Option<u32>>>,
    /// 监听编号 → 事件接收方（同一会话可同时监听多个根）。
    watchers: Mutex<HashMap<u64, mpsc::UnboundedSender<HelperEvent>>>,
    /// 监听根 → 编号（同一根重复监听复用助手侧已有的监听）。
    rootIds: Mutex<HashMap<String, u64>>,
    /// 远程联调的请求接收方（协议 2，`link` / `linkCancel` 事件）；会话失效时丢弃，接收方随之结束。
    link: Mutex<Option<mpsc::UnboundedSender<LinkInbound>>>,
}

pub(crate) struct HelperSession {
    input: StreamInput,
    shared: Arc<Shared>,
    writeLock: tokio::sync::Mutex<()>,
    task: JoinHandle<()>,
}

impl Drop for HelperSession {
    fn drop(&mut self) {
        // 丢弃读取任务即丢弃 `ExecStream`，通道随之关闭，远端助手读到 EOF 退出
        self.task.abort();
    }
}

/// 逐行解析输入：头行（JSON）与随后的载荷。
struct Parser {
    buffer: Vec<u8>,
    header: Option<(Value, usize)>,
}

enum Parsed {
    Reply(u64, Result<Reply, HelperError>),
    Event(u64, HelperEvent),
    Link(LinkInbound),
    Ignored,
}

impl Parser {
    fn feed(&mut self, data: &[u8]) -> Result<Vec<Parsed>, String> {
        self.buffer.extend_from_slice(data);
        let mut out = Vec::new();
        loop {
            if self.header.is_none() {
                let Some(pos) = self.buffer.iter().position(|b| *b == b'\n') else {
                    return if self.buffer.len() > lineMax { Err("助手响应行过长".to_owned()) } else { Ok(out) };
                };
                let line: Vec<u8> = self.buffer.drain(..=pos).collect();
                let value: Value = serde_json::from_slice(&line[..line.len() - 1]).map_err(|_| "助手响应不是有效的 JSON".to_owned())?;
                let payload = value.get("payload").and_then(Value::as_u64).unwrap_or(0) as usize;
                self.header = Some((value, payload));
            }
            let need = self.header.as_ref().map_or(0, |(_, n)| *n);
            if self.buffer.len() < need {
                return Ok(out);
            }
            let (value, _) = self.header.take().unwrap_or((Value::Null, 0));
            let payload: Vec<u8> = self.buffer.drain(..need).collect();
            out.push(classify(value, payload)?);
        }
    }
}

fn classify(value: Value, payload: Vec<u8>) -> Result<Parsed, String> {
    if let Some(kind) = value.get("event").and_then(Value::as_str) {
        if matches!(kind, "link" | "linkCancel") {
            return Ok(parseInbound(&value, payload).map_or(Parsed::Ignored, Parsed::Link));
        }
        let watchId = value.get("watchId").and_then(Value::as_u64).unwrap_or(0);
        return Ok(Parsed::Event(watchId, match kind {
            "watch" => {
                let paths = value.get("paths").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).filter(|p| super::super::sync::names::validRelPath(p)).map(str::to_owned).collect()).unwrap_or_default();
                HelperEvent::Watch { paths, rescan: value.get("rescan").and_then(Value::as_bool).unwrap_or(false) }
            }
            _ => HelperEvent::Degraded(value.get("reason").and_then(Value::as_str).unwrap_or("unknown").to_owned()),
        }));
    }
    let id = value.get("id").and_then(Value::as_u64).ok_or_else(|| "助手响应缺少编号".to_owned())?;
    if value.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(Parsed::Reply(id, Ok(Reply { fields: value, payload })));
    }
    let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
    Ok(Parsed::Reply(id, Err(HelperError::Remote { code: text("code"), message: text("error") })))
}

impl Shared {
    fn failAll(&self, reason: &str) {
        self.alive.store(false, Ordering::SeqCst);
        self.watchers.lock().clear();
        self.link.lock().take();
        for (_, waiter) in self.pending.lock().drain() {
            let _ = waiter.send(Err(HelperError::Broken(reason.to_owned())));
        }
    }
}

async fn readerLoop(mut stream: ExecStream, shared: Arc<Shared>) {
    let mut parser = Parser { buffer: Vec::new(), header: None };
    while let Some(item) = stream.items.recv().await {
        match item {
            StreamItem::Stdout(bytes) => {
                shared.bytesIn.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                match parser.feed(&bytes) {
                    Ok(parsed) => dispatch(&shared, parsed),
                    Err(reason) => return shared.failAll(&reason),
                }
            }
            StreamItem::Stderr => {}
            StreamItem::Exit(code) => {
                *shared.exit.lock() = Some(code);
                break;
            }
        }
    }
    shared.failAll("助手通道已关闭");
}

fn dispatch(shared: &Shared, parsed: Vec<Parsed>) {
    for item in parsed {
        match item {
            Parsed::Event(watchId, event) => {
                if let Some(sender) = shared.watchers.lock().get(&watchId) {
                    let _ = sender.send(event);
                }
            }
            Parsed::Reply(id, result) => {
                if let Some(waiter) = shared.pending.lock().remove(&id) {
                    let _ = waiter.send(result);
                }
            }
            Parsed::Link(inbound) => {
                if let Some(sender) = shared.link.lock().as_ref() {
                    let _ = sender.send(inbound);
                }
            }
            Parsed::Ignored => {}
        }
    }
}

impl HelperSession {
    pub(crate) fn start(stream: ExecStream) -> Self {
        let shared = Arc::new(Shared { pending: Mutex::new(HashMap::new()), alive: AtomicBool::new(true), next: AtomicU64::new(1), bytesIn: AtomicU64::new(0), bytesOut: AtomicU64::new(0), exit: Mutex::new(None), watchers: Mutex::new(HashMap::new()), rootIds: Mutex::new(HashMap::new()), link: Mutex::new(None) });
        let input = stream.input();
        let task = tokio::spawn(readerLoop(stream, shared.clone()));
        Self { input, shared, writeLock: tokio::sync::Mutex::new(()), task }
    }

    pub(crate) fn alive(&self) -> bool {
        self.shared.alive.load(Ordering::SeqCst)
    }

    /// 流结束时的退出码（未结束为 `None`）。
    pub(crate) fn exitCode(&self) -> Option<Option<u32>> {
        *self.shared.exit.lock()
    }

    pub(crate) fn counters(&self) -> (u64, u64) {
        (self.shared.bytesIn.load(Ordering::Relaxed), self.shared.bytesOut.load(Ordering::Relaxed))
    }

    /// 为某个监听根登记事件接收方；同一根复用同一个监听编号，新的接收方取代旧的。
    pub(crate) fn subscribe(&self, root: &str) -> (u64, mpsc::UnboundedReceiver<HelperEvent>) {
        let mut ids = self.shared.rootIds.lock();
        let next = ids.len() as u64 + 1;
        let id = *ids.entry(root.to_owned()).or_insert(next);
        let (tx, rx) = mpsc::unbounded_channel();
        self.shared.watchers.lock().insert(id, tx);
        (id, rx)
    }

    /// 登记（或撤下）联调请求的接收方；会话已失效时登记无效（接收方立即结束）。
    pub(crate) fn setLinkSink(&self, sink: Option<mpsc::UnboundedSender<LinkInbound>>) {
        let mut slot = self.shared.link.lock();
        *slot = if self.alive() { sink } else { None };
    }

    /// 发送一个请求并等待响应；超时视为通道故障（会话作废）。
    pub(crate) async fn call(&self, mut request: Value, payload: Vec<u8>, timeout: Duration) -> Result<Reply, HelperError> {
        if !self.alive() {
            return Err(HelperError::Broken("助手会话已结束".to_owned()));
        }
        let id = self.shared.next.fetch_add(1, Ordering::Relaxed);
        if let Some(map) = request.as_object_mut() {
            map.insert("id".into(), id.into());
            if !payload.is_empty() {
                map.insert("payload".into(), payload.len().into());
            }
        }
        let mut wire = serde_json::to_vec(&request).map_err(|_| HelperError::Broken("无法编码助手请求".to_owned()))?;
        wire.push(b'\n');
        wire.extend_from_slice(&payload);
        let (tx, rx) = oneshot::channel();
        self.shared.pending.lock().insert(id, tx);
        self.shared.bytesOut.fetch_add(wire.len() as u64, Ordering::Relaxed);
        let sent = {
            let _turn = self.writeLock.lock().await;
            self.input.write(Bytes::from(wire)).await
        };
        if sent.is_err() {
            self.shared.pending.lock().remove(&id);
            self.shared.failAll("写入助手通道失败");
            return Err(HelperError::Broken("写入助手通道失败".to_owned()));
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(HelperError::Broken("助手会话已结束".to_owned())),
            Err(_) => {
                self.shared.pending.lock().remove(&id);
                self.shared.failAll("助手响应超时");
                Err(HelperError::Broken("助手响应超时".to_owned()))
            }
        }
    }
}
