//! `PtyHub`：每个终端一个任务，读空 PTY 输出喂给 `vt100` 网格，作为光标位置与设备属性查询的唯一应答者，
//! 提供 now / plain / seen 屏幕视图、2000 行回滚、`frameSeq` 与 `watch` 通知，按 `inputSeq` 去重排序写入输入（设计 §4.2、§4.3）。

use super::RemoteError;
use super::adapter::{Observation, observeScreen};
use super::agentCtx::AgentCtx;
use super::api::{
    Adapter, AgentState, AgentView, ControlView, Event, InputAck, InputEncoding, InputOrigin, Launch, OpenedBy,
    Persistence, Subscribe, TerminalInput, TerminalStatus, TerminalView,
};
use super::pty::{PtyControl, PtyEvent, PtyIo};
use super::tmux::{TmuxBinding, TmuxTarget, leaveScrollKey, wheelUpKey};
use super::portHints::PortHintScanner;
use super::screen::{Screen, ScreenNow};
use super::stream::{SnapshotData, StreamRegistry};
use bytes::Bytes;
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{OwnedMutexGuard, mpsc, watch};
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
    /// 新建时请求的起始目录（接入已有会话或用默认目录时为 `None`）。
    pub cwd: Option<String>,
    pub openedBy: OpenedBy,
    /// 以 `--session-id` 启动的 Claude Code 会话 id（设计 §5.3）。
    pub sessionId: Option<String>,
}

/// 控制权持有方（设计 §5.5）：`Harness` 绑定发起接管或借用的对话回合（`runId`）。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Holder {
    Human,
    Harness { runId: String, goal: String, since: u64, borrowed: bool },
}

/// 自动终端标签标题的来源优先级：低来源（如窄屏截断分隔线名）不覆盖高来源（完整会话记录标题）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TitleSource {
    /// 程序默认名（如 `Claude Code 044c`、`终端 12ab`）。
    Default = 0,
    /// 屏幕顶分隔线上可能被窄屏截断的会话名（以 `…` 结尾）。
    ScreenTruncated = 1,
    /// 屏幕完整顶分隔线名或首条用户消息兜底标题。
    Fallback = 2,
    /// 会话记录权威标题（`custom-title` / `ai-title` / `agy` DB）或索引显式标题。
    Authoritative = 3,
}

struct TermState {
    screen: Screen,
    /// 已收到的输出字节累计偏移。
    seq: u64,
    status: TerminalStatus,
    exitCode: Option<u32>,
    title: String,
    /// 标题由程序生成（打开时未指定）：识别出的 CLI 变化时随之改名，指定过的标题不动。
    autoTitle: bool,
    titleSource: TitleSource,
    lastApplied: Option<u64>,
    lastDeviceInput: Option<(uuid::Uuid, u64)>,
    lastHumanInput: Option<Instant>,
    /// 最近一次输入（真人或 Harness）、改尺寸或接回的时间：空闲自动结束据此计时（见 `idleClose`）。
    /// 输出不在这里计：有的 TUI 空闲时也原样重画，`idleClose` 改按屏幕内容有没有变化判断。
    lastActivity: Instant,
    holder: Holder,
    agent: AgentView,
    /// CLI Agent 最近记录的工作目录与分支（见 [`TerminalView::workDir`]）；适配器变化时清空。
    work: Option<(String, Option<String>)>,
    /// CLI 当前所在的会话（见 [`TerminalView::agentSessionId`]）。
    agentSession: Option<String>,
}

/// 一次接管或借用的控制权凭据：控制权一旦变化（真人收回、交还、终端结束）即失效。
/// 发送流水线每一步写入前都经 [`Terminal::writeAsHarness`] 校验，并可 `select!` 在 [`ControlLease::lost`] 上立即停下。
pub struct ControlLease {
    term: Arc<Terminal>,
    epoch: u64,
    /// 中栏发送绑定的真实线程。等待回显、上传或排队期间可能已换会话。
    pub(super) codexThread: Option<String>,
}

impl ControlLease {
    pub fn terminal(&self) -> &Arc<Terminal> {
        &self.term
    }

    /// 控制权仍是这次取得时的那一份。
    pub fn valid(&self) -> bool {
        *self.term.controlEpoch.borrow() == self.epoch
    }

    /// 控制权变化时完成（真人收回、交还或终端结束）。
    pub async fn lost(&self) {
        let mut rx = self.term.controlEpoch.subscribe();
        let _ = rx.wait_for(|epoch| *epoch != self.epoch).await;
    }
}

/// 一个终端：屏幕视图、输入与尺寸的公开入口（后续阶段的工具直接使用）。
pub struct Terminal {
    terminalId: String,
    hostId: String,
    launch: Launch,
    persistence: Persistence,
    createdAt: u64,
    cwd: Option<String>,
    tmux: Option<TmuxBinding>,
    state: Mutex<TermState>,
    control: Mutex<Arc<dyn PtyControl>>,
    /// 本地正在关闭（`detach` / `kill`）：接回任务据此放弃。
    closing: AtomicBool,
    /// tmux 终端：滚轮上滚过（私有键），窗格可能停在回滚模式；下一次真人按键、粘贴或 Harness 写入前先退出回滚。
    scrollback: AtomicBool,
    /// 已从注册表移除（前端已收到或即将收到 `term.removed`）：此后不再广播 `term.state`，跟踪任务据此收尾。
    /// 与状态广播共用这把锁：一次广播要么在标记之前发完（排在 `term.removed` 之前），要么看到标记而放弃。
    removed: Mutex<bool>,
    /// 最近几次接回的时间，用于识别「接回即被关」的循环。
    rebinds: Mutex<VecDeque<Instant>>,
    /// tmux 终端通道关闭时通知接回任务（普通终端为 `None`，通道关闭即结束）。
    closedTx: Option<mpsc::UnboundedSender<String>>,
    frame: watch::Sender<u64>,
    streams: Arc<StreamRegistry>,
    inputGate: Arc<tokio::sync::Mutex<()>>,
    task: Mutex<Option<JoinHandle<()>>>,
    portHints: Mutex<PortHintScanner>,
    openedBy: OpenedBy,
    /// 控制权代次：每次换手加一，[`ControlLease`] 据此判断是否仍有效。
    controlEpoch: watch::Sender<u64>,
    /// 适配器运行状态（最近观察、会话记录定位、行哈希环）。
    ctx: AgentCtx,
}

fn adapterLabel(adapter: Adapter) -> &'static str {
    match adapter {
        Adapter::Generic => "终端",
        Adapter::ClaudeCode => "Claude Code",
        Adapter::Codex => "Codex",
        Adapter::Agy => "Antigravity",
    }
}

/// 生成的标题：适配器名 + 终端 id 前 4 位（同名终端可区分）。
fn defaultTitle(adapter: Adapter, terminalId: &str) -> String {
    format!("{} {}", adapterLabel(adapter), &terminalId[..4])
}

/// 判断标题是否只是未同步会话标题前的程序默认占位名（`Claude Code 044c`、`Antigravity 3e64`、`终端 abcd` 等）。
pub(crate) fn isDefaultTitle(title: &str) -> bool {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return true;
    }
    for prefix in ["Claude Code", "Antigravity", "Codex", "终端"] {
        if trimmed == prefix {
            return true;
        }
        if let Some(rest) = trimmed.strip_prefix(prefix).and_then(|s| s.strip_prefix(' '))
            && rest.len() == 4
            && rest.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return true;
        }
    }
    false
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

pub(crate) fn reclaimedError() -> RemoteError {
    RemoteError::conflict("CONTROL_RECLAIMED", "真人已收回该终端的控制权")
}

fn holderView(holder: &Holder) -> ControlView {
    match holder {
        Holder::Human => ControlView::Human,
        Holder::Harness { goal, since, borrowed, .. } => ControlView::Harness { goal: goal.clone(), since: *since, borrowed: *borrowed },
    }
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

    /// 是否已从注册表移除。
    pub(crate) fn isRemoved(&self) -> bool {
        *self.removed.lock()
    }

    /// 从注册表移除时调用：此后的状态变化（关闭时读取任务补发的「已结束」、跟踪任务的适配器与工作目录更新、接回）
    /// 都不再广播；同时唤醒等画面变化的跟踪任务，让它看到标记后收尾。
    fn markRemoved(&self) {
        *self.removed.lock() = true;
        self.frame.send_modify(|_| {});
    }

    pub fn view(&self) -> TerminalView {
        self.viewOf(&self.state.lock())
    }

    /// 给本机模型（vps* 工具输出）与授权卡用的标题：自动标题要么是默认名、要么由远端内容推出（会话切换后来源复位为
    /// 默认时也可能仍是上一会话的远端标题），一律换回程序默认名；主人起的名照用。
    pub(crate) fn agentTitle(&self) -> String {
        let st = self.state.lock();
        if st.autoTitle {
            defaultTitle(st.agent.adapter, &self.terminalId)
        } else {
            st.title.clone()
        }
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
            cwd: self.cwd.clone(),
            workDir: st.work.as_ref().map(|(dir, _)| dir.clone()),
            workBranch: st.work.as_ref().and_then(|(_, branch)| branch.clone()),
            agentSessionId: st.agentSession.clone(),
            agent: st.agent,
            control: holderView(&st.holder),
            openedBy: self.openedBy,
        }
    }

    pub fn openedBy(&self) -> OpenedBy {
        self.openedBy
    }

    /// 适配器运行状态。
    pub(crate) fn ctx(&self) -> &AgentCtx {
        &self.ctx
    }

    /// 远端程序是否开启了 bracketed paste（`?2004`）。
    pub fn bracketedPaste(&self) -> bool {
        self.state.lock().screen.bracketedPaste()
    }

    /// 远端程序是否开启了应用光标键模式（方向键发送 `ESC O x`）。
    pub fn applicationCursor(&self) -> bool {
        self.state.lock().screen.applicationCursor()
    }

    /// 普通终端的回滚历史：可见屏幕之上最近 `rows` 行（自旧到新）。
    pub fn scrollbackLines(&self, rows: usize) -> Vec<String> {
        self.state.lock().screen.scrollbackLines(rows)
    }

    /// 适配器与其状态。
    pub fn agentView(&self) -> AgentView {
        self.state.lock().agent
    }

    /// 更新适配器状态（由适配器跟踪任务调用）；有变化时广播 `term.state`。终端结束后不再变化。
    /// 生成的标题跟着适配器走：接回重启前开的会话、或在 shell 里手动启动 CLI 时，标签显示识别出的 CLI 名。
    pub(crate) fn setAgent(&self, agent: AgentView) {
        let view = {
            let mut st = self.state.lock();
            if st.agent == agent || st.status == TerminalStatus::Ended {
                return;
            }
            if st.agent.adapter != agent.adapter {
                st.work = None;
                if st.autoTitle {
                    st.title = defaultTitle(agent.adapter, &self.terminalId);
                    st.titleSource = TitleSource::Default;
                }
            }
            st.agent = agent;
            self.viewOf(&st)
        };
        self.broadcastState(view);
    }

    /// 记下 CLI Agent 最近的工作目录与分支（由适配器跟踪任务读会话记录后调用）；有变化时广播 `term.state`。
    pub(crate) fn setWorkDir(&self, work: Option<(String, Option<String>)>) {
        let view = {
            let mut st = self.state.lock();
            if st.work == work || st.status == TerminalStatus::Ended {
                return;
            }
            st.work = work;
            self.viewOf(&st)
        };
        self.broadcastState(view);
    }

    /// 终端最近采纳的会话（见 [`TerminalView::agentSessionId`]）。
    pub(crate) fn agentSession(&self) -> Option<String> {
        self.state.lock().agentSession.clone()
    }

    /// 换了适配器（CLI 退出或换了一个 CLI）：上一个进程的会话不再是这个终端的会话。
    pub(crate) fn clearAgentSession(&self) {
        let view = {
            let mut st = self.state.lock();
            if st.agentSession.take().is_none() {
                return;
            }
            self.viewOf(&st)
        };
        self.broadcastState(view);
    }

    /// 记下 CLI 当前所在的会话（定位到的会话记录）；变了才广播 `term.state`。
    pub(crate) fn setAgentSession(&self, sessionId: &str) {
        let view = {
            let mut st = self.state.lock();
            if st.agentSession.as_deref() == Some(sessionId) || st.status == TerminalStatus::Ended {
                return;
            }
            st.agentSession = Some(sessionId.to_owned());
            self.viewOf(&st)
        };
        self.broadcastState(view);
    }

    /// 是否已取得非默认占位名的会话标题（用户指定或已同步到会话标题）。
    pub(crate) fn hasSessionTitle(&self) -> bool {
        let st = self.state.lock();
        !st.autoTitle || st.titleSource >= TitleSource::Fallback
    }

    /// 当前自动标题是否已经与给定标题一致（含被窄屏省略号截断的前缀匹配）。
    pub(crate) fn titleMatches(&self, candidate: &str) -> bool {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            return false;
        }
        let st = self.state.lock();
        if st.title == trimmed {
            return true;
        }
        if let Some(prefix) = trimmed.strip_suffix('…').or_else(|| trimmed.strip_suffix("...")).map(str::trim_end) {
            return !prefix.is_empty() && st.title.starts_with(prefix);
        }
        false
    }

    /// 切换会话（`/clear` / `/resume`）后重置自动标题优先级，使新会话标题可覆盖旧会话标题。
    pub(crate) fn resetSessionTitle(&self) {
        let mut st = self.state.lock();
        if st.autoTitle {
            st.titleSource = TitleSource::Default;
        }
    }

    /// 换到另一个会话时把自动标题换回默认名：新会话还没有标题，不能先顶着上一会话的标题。
    pub(crate) fn clearSessionTitle(&self) {
        let view = {
            let mut st = self.state.lock();
            if !st.autoTitle || st.status == TerminalStatus::Ended {
                return;
            }
            st.titleSource = TitleSource::Default;
            let title = defaultTitle(st.agent.adapter, &self.terminalId);
            if st.title == title {
                return;
            }
            st.title = title;
            self.viewOf(&st)
        };
        self.broadcastState(view);
    }

    /// 按来源优先级刷新自动生成的终端标签名（仅对未手工命名的终端生效；切回普通 shell 时仍由 `setAgent` 恢复默认名）。
    pub(crate) fn setSessionTitleWith(&self, title: &str, source: TitleSource) {
        // 标题来自远端（会话记录、屏幕、agy 库）：去掉控制符、双向控制符与零宽格式符，防止伪造显示文字。
        let cleaned: String = title
            .chars()
            .filter(|c| !c.is_control() && !super::keys::isBidi(*c) && !matches!(c, '\u{00AD}' | '\u{200B}'..='\u{200D}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}'))
            .take(80)
            .collect::<String>()
            .trim()
            .to_owned();
        if cleaned.is_empty() || isDefaultTitle(&cleaned) {
            return;
        }
        let view = {
            let mut st = self.state.lock();
            if !st.autoTitle || st.status == TerminalStatus::Ended || source < st.titleSource {
                return;
            }
            st.titleSource = source;
            if st.title == cleaned {
                return;
            }
            st.title = cleaned;
            self.viewOf(&st)
        };
        self.broadcastState(view);
    }

    /// 按远端会话权威标题刷新自动生成的终端标签名。
    pub(crate) fn setSessionTitle(&self, title: &str) {
        self.setSessionTitleWith(title, TitleSource::Authoritative);
    }

    /// 当前控制权。
    pub fn controlView(&self) -> ControlView {
        holderView(&self.state.lock().holder)
    }

    /// 持有控制权的回合（我控制时为 `None`）。
    pub fn controllingRun(&self) -> Option<String> {
        match &self.state.lock().holder {
            Holder::Human => None,
            Holder::Harness { runId, .. } => Some(runId.clone()),
        }
    }

    /// 换手：`change` 返回新的持有方（`None` 表示不变）；变化时代次加一并广播 `term.state`。返回换手后的代次。
    fn changeHolder(&self, change: impl FnOnce(&Holder) -> Option<Holder>) -> (bool, u64) {
        let view = {
            let mut st = self.state.lock();
            let Some(next) = change(&st.holder) else { return (false, *self.controlEpoch.borrow()) };
            st.holder = next;
            // 接管与收回都算动静：真人按键收回时那一下不发往远端，屏幕也不变
            st.lastActivity = Instant::now();
            self.controlEpoch.send_modify(|epoch| *epoch += 1);
            self.viewOf(&st)
        };
        self.broadcastState(view);
        (true, *self.controlEpoch.borrow())
    }

    /// Harness 取得控制权：`borrowed` 为单次借用发送，否则为接管。已被另一回合持有时 409 `CONTROL_BUSY`；
    /// 同一回合已接管时再借用或再次接管只沿用现有控制权（目标随新的接管更新）。
    pub fn takeControl(self: &Arc<Self>, runId: &str, goal: &str, borrowed: bool) -> Result<ControlLease, RemoteError> {
        if self.status() == TerminalStatus::Ended {
            return Err(endedError());
        }
        let goal: String = goal.trim().chars().take(200).collect();
        let mut busy = false;
        let (_, epoch) = self.changeHolder(|holder| match holder {
            Holder::Harness { runId: held, .. } if held != runId => {
                busy = true;
                None
            }
            Holder::Harness { borrowed: false, goal: current, since, .. } => {
                (!borrowed && *current != goal).then(|| Holder::Harness { runId: runId.to_owned(), goal: goal.clone(), since: *since, borrowed: false })
            }
            _ => Some(Holder::Harness { runId: runId.to_owned(), goal: goal.clone(), since: nowMillis(), borrowed }),
        });
        if busy {
            return Err(RemoteError::conflict("CONTROL_BUSY", "该终端正由另一个对话回合接管"));
        }
        Ok(ControlLease { term: self.clone(), epoch, codexThread: None })
    }

    /// 该回合持有接管（非借用）时取得其凭据；不改变控制权，真人收回后返回 `None`。
    pub fn heldLease(self: &Arc<Self>, runId: &str) -> Option<ControlLease> {
        let st = self.state.lock();
        let held = matches!(&st.holder, Holder::Harness { runId: r, borrowed: false, .. } if r == runId);
        let epoch = *self.controlEpoch.borrow();
        drop(st);
        held.then(|| ControlLease { term: self.clone(), epoch, codexThread: None })
    }

    /// 接管换个持有键（目标与起始时间不变）：仅当由 `from` 接管（非借用）时生效；真人收回后不生效。
    pub(crate) fn rekeyControl(&self, from: &str, to: &str) -> bool {
        self.changeHolder(|holder| match holder {
            Holder::Harness { runId, goal, since, borrowed: false } if runId == from => {
                Some(Holder::Harness { runId: to.to_owned(), goal: goal.clone(), since: *since, borrowed: false })
            }
            _ => None,
        })
        .0
    }

    /// 交还控制权：仅当由该回合持有时生效。
    pub fn releaseControl(&self, runId: &str) -> bool {
        self.changeHolder(|holder| matches!(holder, Holder::Harness { runId: held, .. } if held == runId).then_some(Holder::Human)).0
    }

    /// 结束一次借用：借用期间控制权未被换手时回到「我控制」（接管不受影响）。
    pub fn endBorrow(&self, lease: &ControlLease) {
        if !lease.valid() {
            return;
        }
        self.changeHolder(|holder| matches!(holder, Holder::Harness { borrowed: true, .. }).then_some(Holder::Human));
    }

    /// 中栏以真人身份发送时的凭据（设计 harnessTermViewDesign §6.4）：Harness 接管中先收回（其当前工具调用收到
    /// `CONTROL_RECLAIMED`），再按当前代次给出凭据；之后控制权再变化（Harness 重新接管）即失效。返回（凭据，是否收回了）。
    pub(crate) fn humanLease(self: &Arc<Self>) -> (ControlLease, bool) {
        let reclaimed = self.reclaim();
        let epoch = *self.controlEpoch.borrow();
        (ControlLease { term: self.clone(), epoch, codexThread: None }, reclaimed)
    }

    /// 真人收回控制权（点「收回」或在接管期间按键）：Harness 尚未执行的动作随凭据失效而取消。
    pub fn reclaim(&self) -> bool {
        self.changeHolder(|holder| matches!(holder, Holder::Harness { .. }).then_some(Holder::Human)).0
    }

    /// 以 Harness 身份写入：持有输入闸门，写入前确认控制权仍在（否则 409 `CONTROL_RECLAIMED`）；不计为真人输入。
    pub async fn writeAsHarness(&self, lease: &ControlLease, bytes: &[u8]) -> Result<(), RemoteError> {
        let gate = self.inputGate.clone().lock_owned().await;
        if !lease.valid() {
            return Err(reclaimedError());
        }
        if self.status() == TerminalStatus::Ended {
            return Err(endedError());
        }
        if let Some(expected) = lease.codexThread.as_deref() {
            // 输入闸门内用同一帧核验每次写入，包含最后一个回车和回显重试。
            let st = self.state.lock();
            let visible = super::liveRegion::codexSessionId(&st.screen.now().contents);
            if st.agent.adapter != Adapter::Codex
                || st.agentSession.as_deref().is_some_and(|id| id != expected)
                || visible.as_deref().is_some_and(|id| id != expected)
            {
                return Err(RemoteError::conflict("AGENT_BUSY", "Codex 已切换线程，已停止输入"));
            }
        }
        self.writeWhole(gate, Bytes::from(self.leavingScrollback(bytes.to_vec()))).await?;
        self.state.lock().lastActivity = Instant::now();
        Ok(())
    }

    /// 窗格正停在 tmux 回滚模式（屏幕上是历史，不是程序当前的画面）。
    pub(crate) fn inTmuxScrollback(&self) -> bool {
        self.tmux.is_some() && self.state.lock().screen.tmuxScrollback()
    }

    /// 远端 TUI 正处在 DEC 同步输出帧（`CSI ? 2026 h` … `l`）内。
    pub(crate) fn inSyncUpdate(&self, maxAge: Duration) -> bool {
        self.state.lock().screen.inSyncUpdate(maxAge)
    }

    /// 滚轮上滚的私有键经过时记下：窗格可能进了回滚模式。
    fn noteWheel(&self, bytes: &[u8]) {
        if self.tmux.is_some() && bytes.windows(wheelUpKey.len()).any(|w| w == wheelUpKey) {
            self.scrollback.store(true, Ordering::SeqCst);
        }
    }

    /// 回滚模式会吞掉按键：滚轮上滚过或屏幕上正是回滚模式时，在这次写入前补一个退出键（tmux 终端，设计 §4.5）。
    fn leavingScrollback(&self, bytes: Vec<u8>) -> Vec<u8> {
        if self.tmux.is_none() || bytes.is_empty() {
            return bytes;
        }
        let pending = self.scrollback.swap(false, Ordering::SeqCst);
        if !pending && !self.inTmuxScrollback() {
            return bytes;
        }
        [leaveScrollKey, bytes.as_slice()].concat()
    }

    /// Harness 发送前：窗格停在 tmux 回滚模式时先退出，并等 tmux 重绘回实时画面（最多 1 秒），
    /// 之后的读屏与对话框防护看到的才是程序当前的画面。
    pub(crate) async fn leaveScrollbackAsHarness(&self, lease: &ControlLease) -> Result<(), RemoteError> {
        if self.tmux.is_none() {
            return Ok(());
        }
        let gate = self.inputGate.clone().lock_owned().await;
        if !lease.valid() {
            return Err(reclaimedError());
        }
        let pending = self.scrollback.swap(false, Ordering::SeqCst);
        if !pending && !self.inTmuxScrollback() {
            return Ok(());
        }
        let mut frames = self.frameWatch();
        drop(self.writeWhole(gate, Bytes::from_static(leaveScrollKey)).await?);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        while self.inTmuxScrollback() {
            if !matches!(timeout_at(deadline, frames.changed()).await, Ok(Ok(()))) {
                break;
            }
        }
        Ok(())
    }

    /// 把一段字节完整写进 PTY：写入放在独立任务里并带着输入闸门，调用方中途被取消（工具取消、请求断开）时
    /// 这一段照样写完再释放闸门，远端不会收到半截 bracketed paste 而一直停在粘贴状态；正常返回时交回闸门，
    /// 调用方据此在闸门内继续更新状态。
    async fn writeWhole(&self, gate: OwnedMutexGuard<()>, data: Bytes) -> Result<OwnedMutexGuard<()>, RemoteError> {
        let control = self.control();
        let task = tokio::spawn(async move { control.write(data).await.map(|()| gate) });
        task.await.unwrap_or_else(|_| Err(RemoteError::new(500, None, "写入远端终端失败")))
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

    /// 用当前屏（含单元格属性）观察适配器状态与输入框。
    pub(crate) fn observe(&self, adapter: Adapter) -> Observation {
        observeScreen(adapter, self.state.lock().screen.screen())
    }

    /// 同一帧内同时取得 `ScreenNow` 与带单元格属性的观察结果。
    pub(crate) fn observeScreen(&self, adapter: Adapter) -> (ScreenNow, Observation) {
        let st = self.state.lock();
        let now = st.screen.now();
        let obs = observeScreen(adapter, st.screen.screen());
        (now, obs)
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

    /// 经中栏或工具发出换会话的命令（`/clear`、`/new`、`/resume`）后按真人输入计时：跟读在 1.5 秒与 4 秒后按进程登记复核。
    /// 新版 Claude Code 把 `/clear` 记在新文件里，旧文件里看不到这条命令，等不到跟读读到命令再定位。
    pub(crate) fn noteSessionSwitch(&self) {
        self.state.lock().lastHumanInput = Some(Instant::now());
    }

    /// 距最近一次输入、改尺寸或接回已过去多久。
    pub(crate) fn idleFor(&self) -> Duration {
        self.state.lock().lastActivity.elapsed()
    }

    fn publishFrame(&self, st: &TermState) {
        self.frame.send_replace(st.screen.frameSeq);
    }

    fn broadcastState(&self, view: TerminalView) {
        let removed = self.removed.lock();
        if !*removed {
            self.streams.broadcast(Event::TermState { terminal: view });
        }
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

    /// 以粘贴方式写入文本：远端程序开启 bracketed paste 时包裹 `ESC[200~ … ESC[201~`；计为真人输入，接管期间先收回控制权再写入。
    pub async fn pasteText(&self, text: &str) -> Result<(), RemoteError> {
        let gate = self.inputGate.clone().lock_owned().await;
        let bracketed = {
            let st = self.state.lock();
            if st.status == TerminalStatus::Ended {
                return Err(endedError());
            }
            st.screen.bracketedPaste()
        };
        let _ = self.reclaim();
        let mut bytes = Vec::with_capacity(text.len() + 12);
        if bracketed {
            bytes.extend_from_slice(b"\x1b[200~");
        }
        bytes.extend_from_slice(text.as_bytes());
        if bracketed {
            bytes.extend_from_slice(b"\x1b[201~");
        }
        let _gate = self.writeWhole(gate, Bytes::from(self.leavingScrollback(bytes))).await?;
        let mut st = self.state.lock();
        st.lastHumanInput = Some(Instant::now());
        st.lastActivity = Instant::now();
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
            st.agent.state = AgentState::Ended;
            st.agent.dialog = None;
            if st.holder != Holder::Human {
                st.holder = Holder::Human;
                self.controlEpoch.send_modify(|epoch| *epoch += 1);
            }
            st.screen.bump();
            self.publishFrame(&st);
            self.viewOf(&st)
        };
        self.broadcastState(view);
        self.control().close().await;
    }

    /// 连接中断或被用户断开：tmux 终端进入 `reconnecting`，再次连上后接回同一会话。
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
            st.lastActivity = Instant::now();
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
        self.writeInput(input, None, || Some(())).await
    }

    pub(super) async fn writeInput<P>(
        &self,
        input: TerminalInput,
        epoch: Option<uuid::Uuid>,
        permit: impl Fn() -> Option<P> + Send + Sync,
    ) -> Result<InputAck, RemoteError> {
        let bytes = decodeInput(&input)?;
        let gate = self.inputGate.clone().lock_owned().await;
        let human = matches!(input.origin, InputOrigin::Key | InputOrigin::Paste);
        let bytes = {
            let _authority = permit().ok_or_else(reclaimedError)?;
            {
                let st = self.state.lock();
                if st.status == TerminalStatus::Ended {
                    return Err(endedError());
                }
                let applied = match epoch {
                    None => st.lastApplied,
                    Some(id) => st.lastDeviceInput.filter(|v| v.0 == id).map(|v| v.1),
                };
                if let Some(last) = applied.filter(|last| input.inputSeq <= *last) {
                    return Ok(InputAck {
                        applied: last,
                        reclaimed: false,
                    });
                }
            }
            // 真人首次按键仅收回工具控制权，不发到远端。
            if human && self.reclaim() {
                let mut st = self.state.lock();
                if let Some(id) = epoch {
                    st.lastDeviceInput = Some((id, input.inputSeq));
                } else {
                    st.lastApplied = Some(input.inputSeq);
                }
                st.lastHumanInput = Some(Instant::now());
                return Ok(InputAck {
                    applied: input.inputSeq,
                    reclaimed: true,
                });
            }
            match input.origin {
                InputOrigin::Key | InputOrigin::Paste => self.leavingScrollback(bytes),
                InputOrigin::Mouse => {
                    self.noteWheel(&bytes);
                    bytes
                }
                InputOrigin::Focus => bytes,
            }
        };
        // 设备请求不交给独立任务。等待通道可写后先复核授权，失效时不再向 SSH 提交字节。
        let _gate = if bytes.is_empty() {
            gate
        } else if epoch.is_some() {
            let control = self.control();
            let mut write = control.write(Bytes::from(bytes));
            std::future::poll_fn(|cx| {
                let Some(_authority) = permit() else {
                    return std::task::Poll::Ready(Err(reclaimedError()));
                };
                write.as_mut().poll(cx)
            })
            .await?;
            gate
        } else {
            self.writeWhole(gate, Bytes::from(bytes)).await?
        };
        let mut st = self.state.lock();
        if let Some(id) = epoch {
            st.lastDeviceInput = Some((id, input.inputSeq));
        } else {
            st.lastApplied = Some(input.inputSeq);
        }
        st.lastActivity = Instant::now();
        if human {
            st.lastHumanInput = Some(Instant::now());
        }
        Ok(InputAck {
            applied: input.inputSeq,
            reclaimed: false,
        })
    }

    /// 同步调整远端 PTY 与本地网格尺寸，并广播 `term.state`。`redraw` 用于换另一端来定尺寸（手机接管 / 交还）：
    /// 尺寸不是电脑自己改的，正在看的各处都要按新行列重画。
    pub async fn resize(&self, cols: u16, rows: u16, redraw: bool) -> Result<(), RemoteError> {
        validateSize(cols, rows)?;
        if self.state.lock().status == TerminalStatus::Ended {
            return Err(endedError());
        }
        self.control().resize(cols, rows).await?;
        let view = {
            let mut st = self.state.lock();
            st.screen.resize(cols, rows);
            self.streams.refresh(&self.terminalId, redraw, &|| Self::snapshotOf(&st));
            st.lastActivity = Instant::now();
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
        let adapter = Adapter::ofLaunch(spec.launch);
        let given = spec.title.map(|t| t.trim().chars().take(80).collect::<String>()).filter(|t| !t.is_empty());
        let autoTitle = given.is_none();
        let title = given.unwrap_or_else(|| defaultTitle(adapter, &terminalId));
        let state = TermState {
            screen: Screen::new(spec.cols, spec.rows),
            seq: 0,
            status: TerminalStatus::Running,
            exitCode: None,
            title,
            autoTitle,
            titleSource: if autoTitle { TitleSource::Default } else { TitleSource::Authoritative },
            lastApplied: None,
            lastDeviceInput: None,
            lastHumanInput: None,
            lastActivity: Instant::now(),
            holder: Holder::Human,
            agent: AgentView::initial(adapter),
            work: None,
            agentSession: None,
        };
        let term = Arc::new(Terminal {
            terminalId: terminalId.clone(),
            hostId: spec.hostId,
            launch: spec.launch,
            persistence: spec.persistence,
            createdAt: nowMillis(),
            cwd: spec.cwd,
            closedTx: spec.tmux.is_some().then(|| self.closedTx.clone()),
            tmux: spec.tmux,
            state: Mutex::new(state),
            control: Mutex::new(io.control),
            closing: AtomicBool::new(false),
            scrollback: AtomicBool::new(false),
            removed: Mutex::new(false),
            rebinds: Mutex::new(VecDeque::new()),
            frame: watch::channel(0).0,
            streams: self.streams.clone(),
            inputGate: Arc::new(tokio::sync::Mutex::new(())),
            task: Mutex::new(None),
            portHints: Mutex::new(PortHintScanner::new()),
            openedBy: spec.openedBy,
            controlEpoch: watch::channel(0).0,
            ctx: AgentCtx::new(spec.sessionId),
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

    pub(crate) fn all(&self) -> Vec<Arc<Terminal>> {
        self.terminals.lock().values().cloned().collect()
    }

    /// 回合结束（完成、出错或主人点停止）：交还该回合持有的全部控制权，远端任务照常运行。
    pub fn releaseRun(&self, runId: &str) {
        let terms: Vec<Arc<Terminal>> = self.terminals.lock().values().cloned().collect();
        for term in terms {
            term.releaseControl(runId);
        }
    }

    /// 把 `from` 持有的接管（非借用）改由 `to` 持有（远程联调的接管随联调会话延续，设计 harnessRemoteLinkDesign §9.4）。
    pub(crate) fn rekeyRun(&self, from: &str, to: &str) {
        let terms: Vec<Arc<Terminal>> = self.terminals.lock().values().cloned().collect();
        for term in terms {
            term.rekeyControl(from, to);
        }
    }

    /// 同上，只限符合条件的终端。
    pub(crate) fn rekeyRunWhere(&self, from: &str, to: &str, keep: impl Fn(&Terminal) -> bool) {
        let terms: Vec<Arc<Terminal>> = self.terminals.lock().values().filter(|t| keep(t)).cloned().collect();
        for term in terms {
            term.rekeyControl(from, to);
        }
    }

    pub fn list(&self) -> Vec<TerminalView> {
        let mut views: Vec<TerminalView> = self.terminals.lock().values().map(|t| t.view()).collect();
        views.sort_by(|a, b| a.createdAt.cmp(&b.createdAt).then_with(|| a.terminalId.cmp(&b.terminalId)));
        views
    }

    /// 关闭并移除终端，广播 `term.removed`；先打上移除标记，之后不会再有该终端的 `term.state` 发出。
    pub async fn remove(&self, terminalId: &str) -> Result<(), RemoteError> {
        let term = self.terminals.lock().remove(terminalId).ok_or_else(|| {
            RemoteError::notFound("TERMINAL_NOT_FOUND", "终端不存在")
        })?;
        term.markRemoved();
        term.close().await;
        self.streams.removeTerminal(terminalId);
        self.streams.broadcast(Event::TermRemoved { terminalId: terminalId.to_string() });
        Ok(())
    }

    /// 替换某条流的终端订阅集与中栏订阅集；新增或要求重同步的终端先发 `term.snapshot`，之后只发其后的 `term.output`。
    /// 若请求因序号过期而被丢弃则返回 `Ok(false)`。
    pub fn subscribe(&self, streamId: &str, request: Subscribe) -> Result<bool, RemoteError> {
        let Some(needSnapshot) = self.streams.applySubscribe(streamId, &request)? else {
            return Ok(false);
        };
        for id in needSnapshot {
            match self.find(&id) {
                Some(term) => term.attachStream(streamId),
                None => self.streams.dropSubscription(streamId, &id),
            }
        }
        Ok(true)
    }

    /// 关闭全部终端（应用退出）。
    pub async fn shutdown(&self) {
        let all: Vec<Arc<Terminal>> = self.terminals.lock().drain().map(|(_, t)| t).collect();
        for term in all {
            term.close().await;
        }
    }
}
