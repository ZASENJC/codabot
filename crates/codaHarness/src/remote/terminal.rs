//! `PtyHub`：每个终端一个任务，读空 PTY 输出喂给 `vt100` 网格，作为光标位置与设备属性查询的唯一应答者，
//! 提供 now / plain / seen 屏幕视图、2000 行回滚、`frameSeq` 与 `watch` 通知，按 `inputSeq` 去重排序写入输入（设计 §4.2、§4.3）。

use super::RemoteError;
use super::api::{
    Event, InputAck, InputEncoding, InputOrigin, Launch, Persistence, Subscribe, TerminalInput, TerminalStatus,
    TerminalView,
};
use super::pty::{PtyControl, PtyEvent, PtyIo};
use super::tmux::{TmuxBinding, TmuxTarget};
use super::portHints::PortHintScanner;
use super::screen::{Screen, ScreenNow};
use super::stream::{SnapshotData, StreamRegistry};
use bytes::Bytes;
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::timeout_at;

/// 远端程序退出后等待其尾部输出读完的上限（设计 §4.3）。
const exitDrainLimit: Duration = Duration::from_secs(2);
/// 写回查询应答的单次上限，避免远端窗口耗尽时拖住输出读取。
const replyWriteLimit: Duration = Duration::from_secs(2);
/// 单次输入上限。
const maxInputBytes: usize = 1024 * 1024;

/// 短时间内连续接回的次数上限：超过说明接回后立刻又被关闭（如 tmux 无法附着），不再无限重试。
const rebindBurstMax: usize = 5;
const rebindBurstWindow: Duration = Duration::from_secs(30);

/// 接管一个已打开 PTY 所需的终端属性（`terminalId` 须由 [`TerminalRegistry::newTerminalId`] 在打开 PTY 前取得）。
pub struct TerminalSpec {
    pub terminalId: String,
    /// tmux 终端绑定的受管会话；普通终端为 `None`。
    pub(crate) tmux: Option<TmuxBinding>,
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
    tmux: Option<TmuxBinding>,
    state: Mutex<TermState>,
    control: Mutex<Arc<dyn PtyControl>>,
    /// 本地正在关闭（`detach` / `kill`）：接回任务据此放弃。
    closing: AtomicBool,
    /// 最近几次接回的时间，用于识别「接回即被关」的循环。
    rebinds: Mutex<VecDeque<Instant>>,
    /// tmux 终端通道关闭时通知接回任务（普通终端为 `None`，通道关闭即结束）。
    closedTx: Option<mpsc::UnboundedSender<String>>,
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

    pub fn hostId(&self) -> &str {
        &self.hostId
    }

    pub fn launch(&self) -> Launch {
        self.launch
    }

    pub(crate) fn tmux(&self) -> Option<&TmuxBinding> {
        self.tmux.as_ref()
    }

    /// 当前 PTY 通道的控制句柄（接回后会换成新通道）。
    pub(crate) fn control(&self) -> Arc<dyn PtyControl> {
        self.control.lock().clone()
    }

    pub fn status(&self) -> TerminalStatus {
        self.state.lock().status
    }

    pub(crate) fn isClosing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    pub(crate) fn setClosing(&self, closing: bool) {
        self.closing.store(closing, Ordering::SeqCst);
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
            sessionName: self.tmux.as_ref().map(|t| t.sessionName.clone()),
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
        self.control().write(Bytes::from(bytes)).await?;
        self.state.lock().lastHumanInput = Some(Instant::now());
        Ok(())
    }

    async fn writeReplies(&self, replies: Vec<u8>) {
        if replies.is_empty() {
            return;
        }
        let control = self.control();
        let _ = tokio::time::timeout(replyWriteLimit, control.write(Bytes::from(replies))).await;
    }

    fn setExit(&self, code: Option<u32>) {
        self.state.lock().exitCode = code;
    }

    pub(crate) async fn markEnded(&self) {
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
        self.control().close().await;
    }

    /// 连接中断：tmux 终端进入「重连中」，重连后接回同一会话。
    pub(crate) fn setReconnecting(&self) {
        let view = {
            let mut st = self.state.lock();
            if st.status != TerminalStatus::Running && st.status != TerminalStatus::Starting {
                return;
            }
            st.status = TerminalStatus::Reconnecting;
            self.viewOf(&st)
        };
        self.broadcastState(view);
    }

    /// 是否在短时间内已接回过太多次。
    pub(crate) fn rebindStorm(&self) -> bool {
        let mut recent = self.rebinds.lock();
        while recent.front().is_some_and(|t| t.elapsed() > rebindBurstWindow) {
            recent.pop_front();
        }
        recent.len() >= rebindBurstMax
    }

    /// 把终端接到新打开的 PTY（同一 `terminalId`、`seq` 继续增长）：换掉通道、启动读取任务、状态回到 `running`。
    /// 新通道以终端当前的列行数打开，tmux 附着后会重绘整屏。
    pub(crate) fn rebind(self: &Arc<Self>, io: PtyIo) {
        *self.control.lock() = io.control;
        self.rebinds.lock().push_back(Instant::now());
        let view = {
            let mut st = self.state.lock();
            st.status = TerminalStatus::Running;
            st.screen.bump();
            self.publishFrame(&st);
            self.viewOf(&st)
        };
        self.broadcastState(view);
        let task = tokio::spawn(runTask(self.clone(), io.events));
        if let Some(old) = self.task.lock().replace(task) {
            old.abort();
        }
    }

    /// 当前屏幕尺寸（接回时按它重新打开 PTY）。
    pub(crate) fn size(&self) -> (u16, u16) {
        self.state.lock().screen.size()
    }

    /// 强制关闭当前通道（连接已失效时让读取任务立即收尾），最多等 1 秒。
    pub(crate) async fn forceClose(&self) {
        let control = self.control();
        let _ = tokio::time::timeout(Duration::from_secs(1), control.close()).await;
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
            self.control().write(Bytes::from(bytes)).await?;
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
        self.control().resize(cols, rows).await?;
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
        self.control().close().await;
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

/// 读取任务：始终及时读空 PTY 事件；远端退出后最多再等 2 秒收尾输出，然后标记 `ended`（tmux 终端改为通知接回任务）。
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
                // tmux 终端的退出码只是 tmux 客户端的，不代表远端程序
                if term.tmux.is_none() {
                    term.setExit(code);
                }
                deadline.get_or_insert_with(|| tokio::time::Instant::now() + exitDrainLimit);
            }
            Some(PtyEvent::Closed) | None => break,
        }
    }
    // tmux 终端通道关闭不等于结束：交给接回任务判断是连接中断、被分离还是会话已退出
    if let Some(tx) = term.closedTx.as_ref().filter(|_| term.status() != TerminalStatus::Ended) {
        let _ = tx.send(term.terminalId.clone());
        return;
    }
    term.markEnded().await;
}

/// 终端注册表。
pub struct TerminalRegistry {
    streams: Arc<StreamRegistry>,
    terminals: Mutex<HashMap<String, Arc<Terminal>>>,
    closedTx: mpsc::UnboundedSender<String>,
    closedRx: Mutex<Option<mpsc::UnboundedReceiver<String>>>,
    /// 各主机已探明可用的 tmux 环境（按连接代次，连接变化即失效）。
    tmuxTargets: Mutex<HashMap<String, (u64, TmuxTarget)>>,
}

impl TerminalRegistry {
    pub fn new(streams: Arc<StreamRegistry>) -> Self {
        let (closedTx, closedRx) = mpsc::unbounded_channel();
        Self { streams, terminals: Mutex::new(HashMap::new()), closedTx, closedRx: Mutex::new(Some(closedRx)), tmuxTargets: Mutex::new(HashMap::new()) }
    }

    /// 打开 PTY 之前先取得终端 id（普通终端的上传目录清理要用它）。
    pub fn newTerminalId(&self) -> String {
        newTerminalId()
    }

    /// 取走 tmux 终端「通道关闭」通知的接收端（只会成功一次，由接回任务持有）。
    pub(crate) fn takeClosedRx(&self) -> Option<mpsc::UnboundedReceiver<String>> {
        self.closedRx.lock().take()
    }

    pub(crate) fn cachedTmuxTarget(&self, hostId: &str, epoch: u64) -> Option<TmuxTarget> {
        self.tmuxTargets.lock().get(hostId).filter(|(e, _)| *e == epoch).map(|(_, t)| *t)
    }

    pub(crate) fn cacheTmuxTarget(&self, hostId: &str, epoch: u64, target: TmuxTarget) {
        self.tmuxTargets.lock().insert(hostId.to_owned(), (epoch, target));
    }

    /// 某主机上的全部终端。
    pub(crate) fn ofHost(&self, hostId: &str) -> Vec<Arc<Terminal>> {
        self.terminals.lock().values().filter(|t| t.hostId == hostId).cloned().collect()
    }

    /// 某主机上仍在使用的 tmux 终端：会话名 → 终端 id。
    pub(crate) fn sessionTerminals(&self, hostId: &str) -> HashMap<String, String> {
        self.ofHost(hostId)
            .into_iter()
            .filter(|t| t.status() != TerminalStatus::Ended)
            .filter_map(|t| t.tmux.as_ref().map(|b| (b.sessionName.clone(), t.terminalId.clone())))
            .collect()
    }

    /// 接管一个已打开的 PTY：登记终端、广播 `term.state`、派生读取任务。须在 tokio 运行时内调用。
    pub fn adopt(&self, spec: TerminalSpec, io: PtyIo) -> Arc<Terminal> {
        let terminalId = spec.terminalId;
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
            closedTx: spec.tmux.is_some().then(|| self.closedTx.clone()),
            tmux: spec.tmux,
            state: Mutex::new(state),
            control: Mutex::new(io.control),
            closing: AtomicBool::new(false),
            rebinds: Mutex::new(VecDeque::new()),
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
