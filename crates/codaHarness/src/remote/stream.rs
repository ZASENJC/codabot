//! 单条多路复用事件流：每个页面一条 NDJSON 流，按订阅推送终端输出，主机与终端列表事件全量广播；
//! 单终端积压超过 1 MiB 时丢弃积压并改发一次 `term.snapshot`（设计 §4.2）。
//!
//! 并发模型：PtyHub 任务只做「加锁、追加到待发缓冲」，绝不等待；每条流一个冲刷任务，约 16 ms 合批后
//! 编码并 `send().await` 到该流的行通道，慢读只会拖住自己的冲刷任务。
//! 内存上界（每条流）：每个订阅终端待发输出 ≤ 1 MiB（超限即换成快照，快照大小由屏幕尺寸决定）；
//! 控制行（`term.state` 等）≤ 4096 行，超限视为客户端失联并关闭该流；
//! 行通道 64 行，单行 ≤ 约 64 KiB（输出按 48 KiB 原始字节分块）。冲刷任务手中还会持有一批同量级数据。

use super::RemoteError;
use super::api::{Event, Subscribe};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as base64Std;
use bytes::Bytes;
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, mpsc};

const batchWindow: Duration = Duration::from_millis(16);
const maxPendingPerTerminal: usize = 1024 * 1024;
const maxControlLines: usize = 4096;
const lineChannelCapacity: usize = 64;
const outputChunkBytes: usize = 48 * 1024;

/// 整屏快照数据（字节可直接写入刚 `reset()` 的同尺寸 xterm.js）。
#[derive(Clone, Debug)]
pub struct SnapshotData {
    pub seq: u64,
    pub cols: u16,
    pub rows: u16,
    pub data: Vec<u8>,
}

/// 某流对某终端的订阅状态：`live` 为假表示快照尚未送出，此前的输出由快照覆盖，丢弃即可。
#[derive(Default)]
struct Subscription {
    live: bool,
    snapshot: Option<SnapshotData>,
    out: Vec<u8>,
    endSeq: u64,
}

#[derive(Default)]
struct StreamInner {
    closed: bool,
    sync: bool,
    follow: bool,
    lastSubSeq: u64,
    control: VecDeque<Bytes>,
    subs: HashMap<String, Subscription>,
    /// 订阅了中栏会话（`term.transcript` / `term.live`）的终端，与终端画面订阅相互独立。
    conv: HashSet<String>,
}

struct StreamShared {
    inner: Mutex<StreamInner>,
    wake: Notify,
    closeSignal: Notify,
}

/// 冲刷任务从流里取出、待编码发送的条目（编码在锁外进行）。
enum Pending {
    Line(Bytes),
    Snapshot(String, SnapshotData),
    Output(String, u64, Vec<u8>),
}

fn encodeLine(event: &Event) -> Option<Bytes> {
    let mut line = serde_json::to_vec(event).ok()?;
    line.push(b'\n');
    Some(Bytes::from(line))
}

impl StreamShared {
    fn takePending(&self) -> Vec<Pending> {
        let mut inner = self.inner.lock();
        let mut items: Vec<Pending> = inner.control.drain(..).map(Pending::Line).collect();
        for (id, sub) in inner.subs.iter_mut() {
            if let Some(snap) = sub.snapshot.take() {
                items.push(Pending::Snapshot(id.clone(), snap));
            }
            if !sub.out.is_empty() {
                items.push(Pending::Output(id.clone(), sub.endSeq, std::mem::take(&mut sub.out)));
            }
        }
        items
    }

    fn isClosed(&self) -> bool {
        self.inner.lock().closed
    }

    fn markClosed(&self) {
        self.inner.lock().closed = true;
        self.wake.notify_one();
        self.closeSignal.notify_one();
    }
}

fn encodePending(item: Pending) -> Vec<Bytes> {
    match item {
        Pending::Line(line) => vec![line],
        Pending::Snapshot(terminalId, snap) => {
            let event = Event::TermSnapshot {
                terminalId,
                seq: snap.seq,
                cols: snap.cols,
                rows: snap.rows,
                data: base64Std.encode(&snap.data),
            };
            encodeLine(&event).into_iter().collect()
        }
        Pending::Output(terminalId, endSeq, data) => encodeOutput(&terminalId, endSeq, &data),
    }
}

/// 把一批输出按块编码；每行的 `seq` 为该块末尾的字节偏移。
fn encodeOutput(terminalId: &str, endSeq: u64, data: &[u8]) -> Vec<Bytes> {
    let mut lines = Vec::new();
    let mut seq = endSeq - data.len() as u64;
    for chunk in data.chunks(outputChunkBytes) {
        seq += chunk.len() as u64;
        let event = Event::TermOutput {
            terminalId: terminalId.to_string(),
            seq,
            data: base64Std.encode(chunk),
        };
        lines.extend(encodeLine(&event));
    }
    lines
}

pub struct StreamRegistry {
    streams: RwLock<HashMap<String, Arc<StreamShared>>>,
}

impl Default for StreamRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamRegistry {
    pub fn new() -> Self {
        Self { streams: RwLock::new(HashMap::new()) }
    }

    /// 新开一条流：行通道首行为 `hello`；返回 `(streamId, 行接收端)`。须在 tokio 运行时内调用（会派生冲刷任务）。
    pub fn openStream(self: &Arc<Self>) -> (String, mpsc::Receiver<Bytes>) {
        let streamId = uuid::Uuid::new_v4().simple().to_string();
        let shared = Arc::new(StreamShared { inner: Mutex::new(StreamInner::default()), wake: Notify::new(), closeSignal: Notify::new() });
        if let Some(hello) = encodeLine(&Event::Hello { streamId: streamId.clone() }) {
            shared.inner.lock().control.push_back(hello);
        }
        let (tx, rx) = mpsc::channel(lineChannelCapacity);
        self.streams.write().insert(streamId.clone(), shared.clone());
        shared.wake.notify_one();
        let registry = self.clone();
        let id = streamId.clone();
        tokio::spawn(async move {
            flushLoop(&shared, tx).await;
            registry.streams.write().remove(&id);
        });
        (streamId, rx)
    }

    /// 关闭一条流（客户端断开时由路由层调用）；重复调用无副作用。
    pub fn closeStream(&self, streamId: &str) {
        if let Some(shared) = self.streams.write().remove(streamId) {
            shared.markClosed();
        }
    }

    /// 向所有流广播（`host.state`、`term.state`、`term.removed`）；永不阻塞。
    pub fn broadcast(&self, event: Event) {
        let Some(line) = encodeLine(&event) else { return };
        let streams = self.streams.read();
        for shared in streams.values() {
            let overflow = {
                let mut inner = shared.inner.lock();
                inner.control.push_back(line.clone());
                inner.control.len() > maxControlLines
            };
            if overflow {
                shared.markClosed();
            } else {
                shared.wake.notify_one();
            }
        }
    }

    /// 是否还有流订阅着该终端的中栏会话（跟读任务据此决定是否继续）。
    pub(crate) fn wantsConversation(&self, terminalId: &str) -> bool {
        self.streams.read().values().any(|s| {
            let inner = s.inner.lock();
            !inner.closed && inner.conv.contains(terminalId)
        })
    }

    /// 只发给订阅了该终端中栏会话的流；永不阻塞，积压超限的流被关闭（客户端重连后重新拉取）。
    pub(crate) fn sendConversation(&self, terminalId: &str, event: &Event) {
        let Some(line) = encodeLine(event) else { return };
        for shared in self.streams.read().values() {
            let overflow = {
                let mut inner = shared.inner.lock();
                if !inner.conv.contains(terminalId) {
                    continue;
                }
                inner.control.push_back(line.clone());
                inner.control.len() > maxControlLines
            };
            if overflow {
                shared.markClosed();
            } else {
                shared.wake.notify_one();
            }
        }
    }

    /// 当前打开中的流数（外部授权收件箱据此判断有没有页面能接住卡片）。
    pub fn count(&self) -> usize {
        self.streams.read().len()
    }

    /// 只向一条流推送（新开的流补发待批卡片）；流不存在时忽略。
    pub(crate) fn sendTo(&self, streamId: &str, event: &Event) {
        let Some(line) = encodeLine(event) else { return };
        let Some(shared) = self.streams.read().get(streamId).cloned() else { return };
        shared.inner.lock().control.push_back(line);
        shared.wake.notify_one();
    }

    /// 该流是否订阅了同步事件（`sync` 事件由后续阶段使用）。
    pub fn wantsSync(&self, streamId: &str) -> bool {
        self.streams.read().get(streamId).is_some_and(|s| s.inner.lock().sync)
    }

    fn get(&self, streamId: &str) -> Result<Arc<StreamShared>, RemoteError> {
        self.streams
            .read()
            .get(streamId)
            .cloned()
            .ok_or_else(|| RemoteError::notFound("STREAM_NOT_FOUND", "事件流不存在或已关闭"))
    }

    /// 原子替换该流的终端画面订阅、中栏会话订阅与同步开关，按单调 `seq` 丢弃乱序旧请求；
    /// 返回需要补发 `term.snapshot` 的终端（新订阅或命中 `resync` 的已订阅终端）。
    pub(crate) fn applySubscribe(&self, streamId: &str, request: &Subscribe) -> Result<Option<Vec<String>>, RemoteError> {
        let shared = self.get(streamId)?;
        let mut inner = shared.inner.lock();
        if let Some(seq) = request.seq {
            if seq == 0 || seq <= inner.lastSubSeq {
                return Ok(None);
            }
            inner.lastSubSeq = seq;
        }
        inner.sync = request.sync;
        inner.follow = request.follow;
        inner.conv = request.conversation.iter().cloned().collect();
        let wanted: HashSet<&str> = request.terminals.iter().map(String::as_str).collect();
        let resync: HashSet<&str> = request.resync.iter().map(String::as_str).collect();
        inner.subs.retain(|id, _| wanted.contains(id.as_str()));
        let mut needSnapshot = Vec::new();
        let mut seen = HashSet::new();
        for id in &request.terminals {
            if !seen.insert(id.as_str()) {
                continue;
            }
            match inner.subs.get_mut(id) {
                Some(sub) => {
                    if resync.contains(id.as_str()) {
                        sub.live = false;
                        sub.out.clear();
                        sub.snapshot = None;
                        needSnapshot.push(id.clone());
                    }
                }
                None => {
                    inner.subs.insert(id.clone(), Subscription::default());
                    needSnapshot.push(id.clone());
                }
            }
        }
        Ok(Some(needSnapshot))
    }

    /// 送出快照并使该订阅进入实时状态；调用方须在持有终端状态锁时调用，保证快照与后续输出无缺口。
    pub(crate) fn deliverSnapshot(&self, streamId: &str, terminalId: &str, snap: SnapshotData) {
        let Ok(shared) = self.get(streamId) else { return };
        {
            let mut inner = shared.inner.lock();
            let Some(sub) = inner.subs.get_mut(terminalId) else { return };
            sub.live = true;
            sub.out.clear();
            sub.endSeq = snap.seq;
            sub.snapshot = Some(snap);
        }
        shared.wake.notify_one();
    }

    /// 终端换了行列：给 `follow` 的流（`all` 时为全部）补发 `snapshot()`。须在持有终端状态锁时调用。
    /// 积压的输出先送完，前端据序号看出没有遗漏，只重画可见屏、留住回滚。
    pub(crate) fn refresh(&self, terminalId: &str, all: bool, snapshot: &dyn Fn() -> SnapshotData) {
        for shared in self.streams.read().values() {
            {
                let mut inner = shared.inner.lock();
                if !all && !inner.follow {
                    continue;
                }
                let Some(sub) = inner.subs.get_mut(terminalId).filter(|sub| sub.live) else { continue };
                let snap = snapshot();
                let out = std::mem::take(&mut sub.out);
                // 上一份快照还没送出：其后的输出由新快照覆盖
                let lines = if sub.snapshot.is_none() { encodeOutput(terminalId, sub.endSeq, &out) } else { vec![] };
                sub.endSeq = snap.seq;
                sub.snapshot = Some(snap);
                inner.control.extend(lines);
            }
            shared.wake.notify_one();
        }
    }

    pub(crate) fn dropSubscription(&self, streamId: &str, terminalId: &str) {
        if let Ok(shared) = self.get(streamId) {
            shared.inner.lock().subs.remove(terminalId);
        }
    }

    /// 终端被移除：所有流都丢弃其订阅。
    pub(crate) fn removeTerminal(&self, terminalId: &str) {
        for shared in self.streams.read().values() {
            shared.inner.lock().subs.remove(terminalId);
        }
    }

    /// 分发终端新输出（`endSeq` 为这批字节之后的累计偏移）。积压超限时丢弃积压，以 `snapshot()` 的新快照代替。
    /// 须在持有终端状态锁时调用；不阻塞、不做编码。
    pub(crate) fn pushOutput(&self, terminalId: &str, endSeq: u64, bytes: &[u8], snapshot: &dyn Fn() -> SnapshotData) {
        let streams = self.streams.read();
        for shared in streams.values() {
            let wake = {
                let mut inner = shared.inner.lock();
                match inner.subs.get_mut(terminalId) {
                    Some(sub) if sub.live => {
                        appendOutput(sub, endSeq, bytes, snapshot);
                        true
                    }
                    _ => false,
                }
            };
            if wake {
                shared.wake.notify_one();
            }
        }
    }
}

fn appendOutput(sub: &mut Subscription, endSeq: u64, bytes: &[u8], snapshot: &dyn Fn() -> SnapshotData) {
    if sub.out.len() + bytes.len() > maxPendingPerTerminal {
        sub.out.clear();
        sub.snapshot = Some(snapshot());
    } else {
        sub.out.extend_from_slice(bytes);
    }
    sub.endSeq = endSeq;
}

/// 每流一个：等待唤醒，合批 16 ms，编码后依序送入行通道；接收端关闭或流被关闭即退出。
async fn flushLoop(shared: &StreamShared, tx: mpsc::Sender<Bytes>) {
    loop {
        tokio::select! {
            _ = shared.wake.notified() => {}
            _ = tx.closed() => return,
        }
        if shared.isClosed() {
            return;
        }
        tokio::time::sleep(batchWindow).await;
        for item in shared.takePending() {
            for line in encodePending(item) {
                tokio::select! {
                    sent = tx.send(line) => if sent.is_err() { return },
                    _ = shared.closeSignal.notified() => return,
                }
            }
        }
        if shared.isClosed() {
            return;
        }
    }
}
