//! `PtyHub`：每个终端一个任务，读空 PTY 输出喂给 `vt100` 网格，作为光标位置与设备属性查询的唯一应答者，
//! 提供 now / plain / seen 屏幕视图、2000 行回滚、`frameSeq` 与 `watch` 通知，按 `inputSeq` 去重排序写入输入（设计 §4.2、§4.3）。

use super::RemoteError;
use super::api::{
    Event, InputAck, InputEncoding, InputOrigin, Launch, Persistence, Subscribe, TerminalInput, TerminalStatus,
    TerminalView,
};
use super::pty::{PtyControl, PtyEvent, PtyIo};
use super::portHints::PortHintScanner;
use super::screen::{Screen, ScreenNow};
use super::stream::{SnapshotData, StreamRegistry};
use bytes::Bytes;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::timeout_at;

/// 远端程序退出后等待其尾部输出读完的上限（设计 §4.3）。
const exitDrainLimit: Duration = Duration::from_secs(2);
/// 写回查询应答的单次上限，避免远端窗口耗尽时拖住输出读取。
const replyWriteLimit: Duration = Duration::from_secs(2);
/// 单次输入上限。
const maxInputBytes: usize = 1024 * 1024;

/// 接管一个已打开 PTY 所需的终端属性。
pub struct TerminalSpec {
    pub hostId: String,
    pub launch: Launch,
    pub persistence: Persistence,
    pub cols: u16,
    pub rows: u16,
    pub title: Option<String>,
}

struct TermState {
    screen: Screen,
    /// 已收到的输出字节累计偏移。
    seq: u64,
    status: TerminalStatus,
    exitCode: Option<u32>,
    title: String,
    lastApplied: Option<u64>,
    lastHumanInput: Option<Instant>,
}

/// 一个终端：屏幕视图、输入与尺寸的公开入口（后续阶段的工具直接使用）。
pub struct Terminal {
    terminalId: String,
    hostId: String,
    launch: Launch,
    persistence: Persistence,
    createdAt: u64,
    state: Mutex<TermState>,
    control: Arc<dyn PtyControl>,
    frame: watch::Sender<u64>,
    streams: Arc<StreamRegistry>,
    inputGate: tokio::sync::Mutex<()>,
    task: Mutex<Option<JoinHandle<()>>>,
    portHints: Mutex<PortHintScanner>,
}

fn launchLabel(launch: Launch) -> &'static str {
    match launch {
        Launch::Shell => "终端",
        Launch::ClaudeCode => "Claude Code",
        Launch::Codex => "Codex",
    }
}

fn nowMillis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn newTerminalId() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..16].to_string()
}

fn decodeInput(input: &TerminalInput) -> Result<Vec<u8>, RemoteError> {
    let bytes = match input.encoding {
        InputEncoding::Utf8 => input.data.as_bytes().to_vec(),
        InputEncoding::Binary => {
            let mut out = Vec::with_capacity(input.data.len());
            for ch in input.data.chars() {
                let code = u32::from(ch);
                if code > 0xff {
                    return Err(RemoteError::bad("二进制输入含有大于 0xFF 的字符"));
                }
                out.push(code as u8);
            }
            out
        }
    };
    if bytes.len() > maxInputBytes {
        return Err(RemoteError::new(413, None, "单次输入超过 1 MiB 上限"));
    }
    Ok(bytes)
}

fn endedError() -> RemoteError {
    RemoteError::conflict("TERMINAL_ENDED", "终端已结束")
}

impl Terminal {
    pub fn terminalId(&self) -> &str {
        &self.terminalId
    }

    pub fn view(&self) -> TerminalView {
        self.viewOf(&self.state.lock())
    }

    fn viewOf(&self, st: &TermState) -> TerminalView {
        let (cols, rows) = st.screen.size();
        TerminalView {
            terminalId: self.terminalId.clone(),
            hostId: self.hostId.clone(),
            title: st.title.clone(),
            launch: self.launch,
            persistence: self.persistence,
            cols,
            rows,
            status: st.status,
            exitCode: st.exitCode,
            createdAt: self.createdAt,
            sessionName: None,
        }
    }

    fn snapshotOf(st: &TermState) -> SnapshotData {
        let (cols, rows) = st.screen.size();
        SnapshotData { seq: st.seq, cols, rows, data: st.screen.snapshotBytes() }
    }

    /// 当前整屏快照与对应的输出偏移。
    pub fn snapshot(&self) -> SnapshotData {
        Self::snapshotOf(&self.state.lock())
    }

    /// `now` 视图：当前屏文字、光标与 `frameSeq`。
    pub fn screenNow(&self) -> ScreenNow {
        self.state.lock().screen.now()
    }

    /// `plain` 视图：自上次清屏标记以来绘制的文字（已去转义）。
    pub fn screenPlain(&self) -> String {
        self.state.lock().screen.plain()
    }

    /// `seen` 视图：`plain`，或清屏标记后 1.5 秒内无新绘制时取当前屏。
    pub fn screenSeen(&self) -> String {
        self.state.lock().screen.seen()
    }

    /// 画面变化通知：值为最新 `frameSeq`。
    pub fn frameWatch(&self) -> watch::Receiver<u64> {
        self.frame.subscribe()
    }

    /// 最近一次真人输入（`key` / `paste`）的时间，供人机同控（H1b）使用。
    pub fn lastHumanInput(&self) -> Option<Instant> {
        self.state.lock().lastHumanInput
    }

    fn publishFrame(&self, st: &TermState) {
        self.frame.send_replace(st.screen.frameSeq);
    }

    fn broadcastState(&self, view: TerminalView) {
        self.streams.broadcast(Event::TermState { terminal: view });
    }

    /// 处理一段输出：喂网格、分发给各流（同一把锁内，保证快照与输出无缺口），返回需写回的应答。
    fn onData(&self, data: &[u8]) -> Vec<u8> {
        let mut guard = self.state.lock();
        let st = &mut *guard;
        let replies = st.screen.process(data);
        st.seq += data.len() as u64;
        self.streams.pushOutput(&self.terminalId, st.seq, data, &|| Self::snapshotOf(st));
        self.publishFrame(st);
        self.scanPortHints(data);
        replies
    }

    /// 扫描输出里的本机端口地址，每个端口只提示一次（`term.portHint`）。
    fn scanPortHints(&self, data: &[u8]) {
        let found = self.portHints.lock().feed(data);
        for (port, text) in found {
            self.streams.broadcast(Event::TermPortHint { terminalId: self.terminalId.clone(), hostId: self.hostId.clone(), port, text });
        }
    }

    /// 以粘贴方式写入文本：远端程序开启 bracketed paste 时包裹 `ESC[200~ … ESC[201~`；计为真人输入。
    pub async fn pasteText(&self, text: &str) -> Result<(), RemoteError> {
        let _gate = self.inputGate.lock().await;
        let bracketed = {
            let st = self.state.lock();
            if st.status == TerminalStatus::Ended {
                return Err(endedError());
            }
            st.screen.bracketedPaste()
        };
        let mut bytes = Vec::with_capacity(text.len() + 12);
        if bracketed {
            bytes.extend_from_slice(b"\x1b[200~");
        }
        bytes.extend_from_slice(text.as_bytes());
        if bracketed {
            bytes.extend_from_slice(b"\x1b[201~");
        }
        self.control.write(Bytes::from(bytes)).await?;
        self.state.lock().lastHumanInput = Some(Instant::now());
        Ok(())
    }

    async fn writeReplies(&self, replies: Vec<u8>) {
        if replies.is_empty() {
            return;
        }
        let _ = tokio::time::timeout(replyWriteLimit, self.control.write(Bytes::from(replies))).await;
    }

    fn setExit(&self, code: Option<u32>) {
        self.state.lock().exitCode = code;
    }

    async fn markEnded(&self) {
        let view = {
            let mut st = self.state.lock();
            if st.status == TerminalStatus::Ended {
                return;
            }
            st.status = TerminalStatus::Ended;
            st.screen.bump();
            self.publishFrame(&st);
            self.viewOf(&st)
        };
        self.broadcastState(view);
        self.control.close().await;
    }

    /// 为某条流送出该终端的快照并进入实时推送。
    fn attachStream(&self, streamId: &str) {
        let st = self.state.lock();
        self.streams.deliverSnapshot(streamId, &self.terminalId, Self::snapshotOf(&st));
    }

    /// 写入输入：按 `inputSeq` 去重（`≤` 已应用的丢弃，空缺允许），同一终端内串行写入以保持顺序。
    pub async fn input(&self, input: TerminalInput) -> Result<InputAck, RemoteError> {
        let bytes = decodeInput(&input)?;
        let _gate = self.inputGate.lock().await;
        {
            let st = self.state.lock();
            if st.status == TerminalStatus::Ended {
                return Err(endedError());
            }
            if let Some(last) = st.lastApplied.filter(|last| input.inputSeq <= *last) {
                return Ok(InputAck { applied: last });
            }
        }
        if !bytes.is_empty() {
            self.control.write(Bytes::from(bytes)).await?;
        }
        let mut st = self.state.lock();
        st.lastApplied = Some(input.inputSeq);
        if matches!(input.origin, InputOrigin::Key | InputOrigin::Paste) {
            st.lastHumanInput = Some(Instant::now());
        }
        Ok(InputAck { applied: input.inputSeq })
    }

    /// 同步调整远端 PTY 与本地网格尺寸，并广播 `term.state`。
    pub async fn resize(&self, cols: u16, rows: u16) -> Result<(), RemoteError> {
        validateSize(cols, rows)?;
        if self.state.lock().status == TerminalStatus::Ended {
            return Err(endedError());
        }
        self.control.resize(cols, rows).await?;
        let view = {
            let mut st = self.state.lock();
            st.screen.resize(cols, rows);
            self.publishFrame(&st);
            self.viewOf(&st)
        };
        self.broadcastState(view);
        Ok(())
    }

    async fn close(&self) {
        self.control.close().await;
        if let Some(task) = self.task.lock().take() {
            task.abort();
        }
    }
}

pub(crate) fn validateSize(cols: u16, rows: u16) -> Result<(), RemoteError> {
    if !(2..=1000).contains(&cols) || !(2..=500).contains(&rows) {
        return Err(RemoteError::bad("终端尺寸超出范围：列 2–1000，行 2–500"));
    }
    Ok(())
}

/// 读取任务：始终及时读空 PTY 事件；远端退出后最多再等 2 秒收尾输出，然后标记 `ended`。
async fn runTask(term: Arc<Terminal>, mut events: tokio::sync::mpsc::Receiver<PtyEvent>) {
    let mut deadline: Option<tokio::time::Instant> = None;
    loop {
        let event = match deadline {
            Some(at) => timeout_at(at, events.recv()).await.ok().flatten(),
            None => events.recv().await,
        };
        match event {
            Some(PtyEvent::Data(data)) => {
                let replies = term.onData(&data);
                term.writeReplies(replies).await;
                // 让出调度：避免持续高吞吐输出把同线程上刚被唤醒的流冲刷任务饿住
                tokio::task::yield_now().await;
            }
            Some(PtyEvent::Exit(code)) => {
                term.setExit(code);
                deadline.get_or_insert_with(|| tokio::time::Instant::now() + exitDrainLimit);
            }
            Some(PtyEvent::Closed) | None => break,
        }
    }
    term.markEnded().await;
}

/// 终端注册表。
pub struct TerminalRegistry {
    streams: Arc<StreamRegistry>,
    terminals: Mutex<HashMap<String, Arc<Terminal>>>,
}

impl TerminalRegistry {
    pub fn new(streams: Arc<StreamRegistry>) -> Self {
        Self { streams, terminals: Mutex::new(HashMap::new()) }
    }

    /// 接管一个已打开的 PTY：登记终端、广播 `term.state`、派生读取任务。须在 tokio 运行时内调用。
    pub fn adopt(&self, spec: TerminalSpec, io: PtyIo) -> Arc<Terminal> {
        let terminalId = newTerminalId();
        let title = spec
            .title
            .map(|t| t.trim().chars().take(80).collect::<String>())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| format!("{} {}", launchLabel(spec.launch), &terminalId[..4]));
        let state = TermState {
            screen: Screen::new(spec.cols, spec.rows),
            seq: 0,
            status: TerminalStatus::Running,
            exitCode: None,
            title,
            lastApplied: None,
            lastHumanInput: None,
        };
        let term = Arc::new(Terminal {
            terminalId: terminalId.clone(),
            hostId: spec.hostId,
            launch: spec.launch,
            persistence: spec.persistence,
            createdAt: nowMillis(),
            state: Mutex::new(state),
            control: io.control,
            frame: watch::channel(0).0,
            streams: self.streams.clone(),
            inputGate: tokio::sync::Mutex::new(()),
            task: Mutex::new(None),
            portHints: Mutex::new(PortHintScanner::new()),
        });
        self.terminals.lock().insert(terminalId, term.clone());
        term.broadcastState(term.view());
        *term.task.lock() = Some(tokio::spawn(runTask(term.clone(), io.events)));
        term
    }

    pub fn find(&self, terminalId: &str) -> Option<Arc<Terminal>> {
        self.terminals.lock().get(terminalId).cloned()
    }

    pub fn get(&self, terminalId: &str) -> Result<Arc<Terminal>, RemoteError> {
        self.find(terminalId).ok_or_else(|| RemoteError::notFound("TERMINAL_NOT_FOUND", "终端不存在"))
    }

    pub fn list(&self) -> Vec<TerminalView> {
        let mut views: Vec<TerminalView> = self.terminals.lock().values().map(|t| t.view()).collect();
        views.sort_by(|a, b| a.createdAt.cmp(&b.createdAt).then_with(|| a.terminalId.cmp(&b.terminalId)));
        views
    }

    /// 关闭并移除终端，广播 `term.removed`。
    pub async fn remove(&self, terminalId: &str) -> Result<(), RemoteError> {
        let term = self.terminals.lock().remove(terminalId).ok_or_else(|| {
            RemoteError::notFound("TERMINAL_NOT_FOUND", "终端不存在")
        })?;
        term.close().await;
        self.streams.removeTerminal(terminalId);
        self.streams.broadcast(Event::TermRemoved { terminalId: terminalId.to_string() });
        Ok(())
    }

    /// 替换某条流的终端订阅集；新增的终端先发 `term.snapshot`，之后只发其后的 `term.output`。
    pub fn subscribe(&self, streamId: &str, request: Subscribe) -> Result<(), RemoteError> {
        let added = self.streams.setTerminals(streamId, &request.terminals, request.sync)?;
        for id in added {
            match self.find(&id) {
                Some(term) => term.attachStream(streamId),
                None => self.streams.dropSubscription(streamId, &id),
            }
        }
        Ok(())
    }

    /// 关闭全部终端（应用退出）。
    pub async fn shutdown(&self) {
        let all: Vec<Arc<Terminal>> = self.terminals.lock().drain().map(|(_, t)| t).collect();
        for term in all {
            term.close().await;
        }
    }
}
