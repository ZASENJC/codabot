//! 适配器状态跟踪（设计 §5.3）：每个终端一个轻量任务，画面变化经短去抖后由当前屏判定 `AgentView`，
//! 并识别用户在 shell 里手动启动的 `claude` / `codex` / `agy`；同时负责定位会话记录文件。

use super::RemoteHub;
use super::adapter::Observation;
use super::api::{Adapter, AgentState, AgentView, TerminalStatus};
use super::hubConversation::sessionIdOf;
use super::procTree::{self, ProcSnapshot};
use super::terminal::{Terminal, TitleSource};
use super::transcript::{self, Format, TranscriptRef};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// 画面静止这么久才判定一次状态（持续高频重绘时至多等 [`debounceMax`]）。
const debounceQuiet: Duration = Duration::from_millis(120);
const debounceMax: Duration = Duration::from_millis(500);
/// 刚启动的适配器在屏幕特征出现之前保持 `starting` 的时长。
const startingGrace: Duration = Duration::from_secs(20);
/// 已识别的活动态遇到 Ink 重绘中间帧时保持原状态的短暂宽限，避免终端栏闪烁「状态未知」。
const unrecognizedGrace: Duration = Duration::from_millis(1200);
/// 进程探测的基础间隔；真人刚输入过时缩短，便于及时发现手动启动的 CLI。
const probeGap: Duration = Duration::from_secs(3);
const probeGapTyping: Duration = Duration::from_millis(1200);
/// 两次定位会话记录之间的最短间隔。
const locateGap: Duration = Duration::from_millis(1500);
/// 会话记录还没定位到（刚启动、还没写下第一条）时读工作目录的重试次数与间隔。
const workReadRetries: u32 = 3;
const workReadRetryGap: Duration = Duration::from_secs(2);

/// 为刚接管的终端启动跟踪任务（终端结束或被移除时自行退出；接回重连不影响）。
pub(super) fn start(hub: &Arc<RemoteHub>, term: &Arc<Terminal>) {
    tokio::spawn(run(Arc::downgrade(hub), term.clone()));
}

async fn run(hub: Weak<RemoteHub>, term: Arc<Terminal>) {
    let mut frames = term.frameWatch();
    let mut first = true;
    let mut retry: Option<Duration> = None;
    loop {
        if !first {
            // 探测被节流时到点再试一次：画面静止后不会再有新帧来触发
            let woke = match retry.take() {
                Some(left) => tokio::time::timeout(left, frames.changed()).await.ok(),
                None => Some(frames.changed().await),
            };
            if woke.is_some_and(|r| r.is_err()) {
                break;
            }
        }
        first = false;
        settle(&mut frames).await;
        // 被移除的 tmux 终端（断开侧边栏）仍是运行状态，不能只看「已结束」，否则任务一直挂着、持有终端
        if term.status() == TerminalStatus::Ended || term.isRemoved() {
            break;
        }
        // 用户滚进了 tmux 回滚模式：屏幕上是历史，不据此判定，等退出回滚、tmux 重绘回实时画面再看
        if term.inTmuxScrollback() {
            retry = None;
            continue;
        }
        let Some(hub) = hub.upgrade() else { break };
        retry = step(&hub, &term).await;
    }
    if let Some(hub) = hub.upgrade() {
        hub.convTails.forget(term.terminalId());
    }
}

/// 去抖：等到画面静止一小段时间；持续重绘则最多等 [`debounceMax`]。
async fn settle(frames: &mut watch::Receiver<u64>) {
    let deadline = Instant::now() + debounceMax;
    loop {
        match tokio::time::timeout(debounceQuiet, frames.changed()).await {
            Ok(Ok(())) if Instant::now() < deadline => {}
            _ => return,
        }
    }
}

/// 把观察结果折算成对外状态：屏幕特征未识别时，刚启动保持 `starting`，已识别的活动态在重绘宽限期内保持原状态并安排复核，其余为 `unknown`（不猜测）。
fn decide(term: &Terminal, obs: &Observation) -> (AgentView, Option<Duration>) {
    let current = term.agentView();
    if obs.recognized || current.adapter == Adapter::Generic {
        term.ctx().noteRecognized();
        // 一轮中途的压缩仍算这一轮
        let compacting = obs.view.compacting && !current.inTurn();
        return (AgentView { compacting, ..obs.view }, None);
    }
    if current.state == AgentState::Starting {
        let age = term.ctx().age();
        if age < startingGrace {
            return (current, Some(startingGrace.saturating_sub(age)));
        }
    }
    if matches!(current.state, AgentState::Idle | AgentState::Working | AgentState::AwaitingHuman) {
        let elapsed = term.ctx().unrecognizedElapsed();
        if elapsed < unrecognizedGrace {
            return (current, Some(unrecognizedGrace.saturating_sub(elapsed)));
        }
    }
    (AgentView { adapter: current.adapter, state: AgentState::Unknown, dialog: None, compacting: false }, None)
}

/// 观察当前屏并发布；返回（是否识别、帧序号、重绘宽限剩余复核时长、是否观察到输入框顶分隔线、顶分隔线会话名）。
fn observeNow(term: &Terminal) -> (bool, u64, Option<Duration>, bool, Option<String>) {
    let adapter = term.agentView().adapter;
    let (screen, mut obs) = term.observeScreen(adapter);
    let rows: Vec<&str> = screen.contents.split('\n').collect();
    term.ctx().recordRows(screen.frameSeq, &rows);
    let hasBox = obs.prompt.is_some();
    let screenTitle = obs.sessionTitle.clone();
    let (view, graceLeft) = decide(term, &obs);
    obs.view = view;
    let recognized = obs.recognized;
    term.ctx().publish(obs);
    term.setAgent(view);
    (recognized, screen.frameSeq, graceLeft, hasBox, screenTitle)
}

pub(crate) fn codexScreenId(term: &Terminal) -> Option<String> {
    if term.agentView().adapter != Adapter::Codex || term.inTmuxScrollback() {
        return None;
    }
    super::liveRegion::codexSessionId(&term.screenNow().contents)
}

/// 手动启动的 CLI 不一定配置状态栏。只能按当前交互进程持有的记录确认线程。
pub(crate) async fn codexProcessThread(hub: &RemoteHub, term: &Terminal) -> Option<String> {
    let snap = procTree::snapshot(hub, term).await.ok()?;
    let (Adapter::Codex, proc) = snap.findAgent()? else { return None };
    let tr = transcript::codexOfPid(hub, term.hostId(), proc.pid).await?;
    transcript::codexSessionIdOf(&tr.path).map(str::to_owned)
}

// 新线程还没写出首条消息时也要立即停读旧文件。调用方持有 locateLock。
fn bindCodex(hub: &RemoteHub, term: &Terminal, sid: &str) {
    if term.agentSession().as_deref() != Some(sid) {
        term.ctx().setTranscript(None);
        hub.ccFollowTranscript(term, sid);
    }
}

/// 将 Claude Code 输入框顶分隔线上观察到的会话名同步到终端标签；仅在确实看到输入框时更新，避免 `/usage` 等全屏浮层误判为标题消失。
fn applyScreenTitle(hub: &Arc<RemoteHub>, term: &Arc<Terminal>, hasBox: bool, screenTitle: Option<&str>) {
    if term.agentView().adapter != Adapter::ClaudeCode || !hasBox {
        return;
    }
    let changed = term.ctx().updateScreenTitle(screenTitle);
    if let Some(label) = screenTitle {
        let truncated = label.ends_with('…') || label.ends_with("...");
        if changed {
            if !term.titleMatches(label) {
                let source = if truncated { TitleSource::ScreenTruncated } else { TitleSource::Fallback };
                if !truncated {
                    term.resetSessionTitle();
                }
                term.setSessionTitleWith(label, source);
                refreshWorkDir(hub, term, true);
            }
        } else if !term.hasSessionTitle() {
            let source = if truncated { TitleSource::ScreenTruncated } else { TitleSource::Fallback };
            term.setSessionTitleWith(label, source);
        }
    } else if changed {
        // 顶分隔线会话名消失（如执行了 `/clear`）：重查进程会话与标题
        refreshWorkDir(hub, term, true);
    }
}

fn minWait(a: Option<Duration>, b: Option<Duration>) -> Option<Duration> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

/// 一次判定；返回宽限复核或被节流的进程探测应再试的时间。
async fn step(hub: &Arc<RemoteHub>, term: &Arc<Terminal>) -> Option<Duration> {
    let last = term.agentView();
    let before = last.state;
    let (recognized, frameSeq, mut nextWait, hasBox, screenTitle) = observeNow(term);
    if before == AgentState::Working && term.agentView().state == AgentState::Idle {
        // 适配器 `working → idle`：远端可能刚写完文件，立即检查一次远端改动（设计 §6.5 第 3 步）
        hub.nudgeSync(term.hostId());
    }
    let now = term.agentView().state;
    let adapter = term.agentView().adapter;
    applyScreenTitle(hub, term, hasBox, screenTitle.as_deref());
    if adapter == Adapter::Codex && hasBox
        && let Ok(_guard) = term.ctx().locateLock.try_lock()
        && let Some(id) = codexScreenId(term)
    {
        bindCodex(hub, term, &id);
    }
    if before != now && adapter != Adapter::Generic {
        if last.inTurn() || term.agentView().inTurn() {
            hub.ccTouch(term);
        }
        if matches!(now, AgentState::Idle | AgentState::AwaitingHuman) {
            // 一轮结束或停下等人（含刚接入时第一次认出）：刷新会话记录中的工作目录与会话标题
            let relocate = before == AgentState::Working && adapter == Adapter::ClaudeCode;
            refreshWorkDir(hub, term, relocate);
        } else if now == AgentState::Working && (matches!(before, AgentState::Starting | AgentState::Unknown) || !term.hasSessionTitle()) {
            // 刚接入时即处于运行中，或新建会话发出首条消息进入运行中：立即后台读取会话标题与目录
            refreshWorkDir(hub, term, false);
        }
    }
    if !(adapter == Adapter::Generic || !recognized || term.ctx().isManual()) || term.status() != TerminalStatus::Running {
        return nextWait;
    }
    let typing = term.lastHumanInput().is_some_and(|at| at.elapsed() < Duration::from_secs(2));
    match term.ctx().probeDue(frameSeq, if typing { probeGapTyping } else { probeGap }) {
        Ok(()) => {
            if detect(hub, term, adapter).await {
                let (_, _, afterGrace, afterHasBox, afterScreenTitle) = observeNow(term);
                nextWait = minWait(nextWait, afterGrace);
                applyScreenTitle(hub, term, afterHasBox, afterScreenTitle.as_deref());
                let after = term.agentView();
                if after.adapter != Adapter::Generic && matches!(after.state, AgentState::Idle | AgentState::Working | AgentState::AwaitingHuman) {
                    refreshWorkDir(hub, term, false);
                }
            }
            nextWait
        }
        Err(left) => minWait(nextWait, left),
    }
}

/// 后台读 CLI Agent 最近的工作目录与会话标题：同一终端同时只有一次读取，读的过程中再来的请求合并成读完后再读一次。
fn refreshWorkDir(hub: &Arc<RemoteHub>, term: &Arc<Terminal>, relocate: bool) {
    if !term.ctx().beginWorkRead(relocate) {
        return;
    }
    let (hub, term) = (hub.clone(), term.clone());
    tokio::spawn(async move {
        let mut needRelocate = relocate;
        loop {
            readWorkDirOnce(&hub, &term, needRelocate).await;
            match term.ctx().endWorkRead() {
                Some(nextRelocate) => needRelocate = nextRelocate,
                None => break,
            }
        }
    });
}

/// 核对 Claude Code 进程是否因 `/clear` 或 `/resume` 切换了会话文件；切换时更新缓存并重置自动标题优先级。
pub(crate) async fn relocateClaudeIfSwitched(hub: &RemoteHub, term: &Terminal) {
    if term.agentView().adapter != Adapter::ClaudeCode {
        return;
    }
    let Some(current) = term.ctx().transcript() else { return };
    let Ok(snap) = procTree::snapshot(hub, term).await else { return };
    let Some((Adapter::ClaudeCode, proc)) = snap.findAgent() else { return };
    let Some(sid) = transcript::claudeSessionOfPid(hub, term.hostId(), proc.pid).await else { return };
    if current.path.ends_with(&format!("/{sid}.jsonl")) {
        return;
    }
    let view = term.view();
    let cwd = view.workDir.as_deref().or(view.cwd.as_deref());
    let found = transcript::locateClaudeBySessionHint(hub, term.hostId(), &sid, cwd).await;
    adoptTranscript(hub, term, found);
    term.resetSessionTitle();
}

/// 读一次；会话记录刚启动时可能还没定位到或标题尚未异步写入，稍后重试几次。读不到时保留上次的结果。
async fn readWorkDirOnce(hub: &RemoteHub, term: &Arc<Terminal>, relocate: bool) {
    if relocate {
        relocateClaudeIfSwitched(hub, term).await;
    }
    let adapter = term.agentView().adapter;
    for attempt in 0..workReadRetries {
        if attempt > 0 {
            tokio::time::sleep(workReadRetryGap).await;
        }
        if term.status() != TerminalStatus::Running {
            return;
        }
        let Some(tr) = transcriptFor(hub, term).await else { continue };
        let (work, title) = if adapter == Adapter::Agy {
            (None, transcript::readSessionTitle(hub, term.hostId(), &tr).await)
        } else {
            tokio::join!(
                transcript::readWorkDir(hub, term.hostId(), &tr),
                transcript::readSessionTitle(hub, term.hostId(), &tr),
            )
        };
        if let Some(work) = work {
            hub.ccLearnCwd(term, transcript::launchDir(&tr, &work.path));
            term.setWorkDir(Some((work.path, work.branch)));
        }
        if let Some(title) = title {
            term.setSessionTitle(&title);
            return;
        }
        if !matches!(tr.format, Format::Claude | Format::Agy) {
            return;
        }
    }
}

/// 进程探测：发现手动启动的 CLI 就切换适配器；手动切换过的适配器在 CLI 退出后切回 `generic`。
async fn detect(hub: &RemoteHub, term: &Terminal, adapter: Adapter) -> bool {
    let Ok(snap) = procTree::snapshot(hub, term).await else { return false };
    let found = snap.findAgent().map(|(a, _)| a);
    term.ctx().probeResult(found.is_some());
    match found {
        Some(a) if a != adapter => {
            switchTo(term, a, true);
            true
        }
        None if term.ctx().isManual() && snap.root.is_some() => {
            switchTo(term, Adapter::Generic, false);
            true
        }
        _ => false,
    }
}

fn switchTo(term: &Terminal, adapter: Adapter, manual: bool) {
    term.ctx().setManual(manual);
    term.ctx().setTranscript(None);
    term.clearAgentSession();
    term.ctx().restart();
    term.setAgent(AgentView::initial(adapter));
}

// ---- 会话记录定位 ----

/// 终端当前适配器的会话记录；尚未定位时按需单飞定位（带节流），没有会话记录的适配器返回 `None`。
pub(crate) async fn transcriptFor(hub: &RemoteHub, term: &Terminal) -> Option<TranscriptRef> {
    let ctx = term.ctx();
    let adapter = term.agentView().adapter;
    if adapter != Adapter::Codex && let Some(found) = ctx.transcript() {
        return Some(found);
    }
    Format::of(adapter)?;
    // 单飞合并：同时到达的 `conversationPage` 与 `transcriptTail` 共享同一次定位结果，避免后者撞节流误报 `404`
    let _guard = ctx.locateLock.lock().await;
    if adapter == Adapter::Codex && let Some(id) = codexScreenId(term) {
        bindCodex(hub, term, &id);
    }
    if let Some(found) = ctx.transcript() {
        return Some(found);
    }
    if !ctx.locateDue(locateGap) {
        return None;
    }
    let found = locate(hub, term, adapter).await?;
    if term.agentView().adapter != adapter { return None; }
    if adapter == Adapter::Codex && let Some(id) = codexScreenId(term)
        && transcript::codexSessionIdOf(&found.path) != Some(id.as_str())
    {
        bindCodex(hub, term, &id);
        return None;
    }
    adoptTranscript(hub, term, Some(found.clone()));
    Some(found)
}

/// 换上定位到的会话记录；会话换了时先由中栏会话索引拆分（[`RemoteHub::ccFollowTranscript`]）。
pub(crate) fn adoptTranscript(hub: &RemoteHub, term: &Terminal, found: Option<TranscriptRef>) {
    if let Some(tr) = &found
        && matches!(tr.format, Format::Claude | Format::Agy | Format::Codex)
    {
        hub.ccFollowTranscript(term, &sessionIdOf(&tr.path));
    }
    term.ctx().setTranscript(found);
}

fn peerTranscriptHints(hub: &RemoteHub, term: &Terminal) -> (Vec<String>, Vec<String>) {
    let mut paths = Vec::new();
    let mut sids = Vec::new();
    for other in hub.terminals.ofHost(term.hostId()) {
        if other.terminalId() == term.terminalId() {
            continue;
        }
        if let Some(tr) = other.ctx().transcript() {
            paths.push(tr.path);
        }
        if let Some(sid) = other.ctx().sessionId.as_deref().filter(|s| transcript::validSessionId(s)) {
            sids.push(sid.to_owned());
        }
    }
    (paths, sids)
}

/// 按会话 id 找会话记录（Claude Code 先试工作目录对应的项目目录）。
async fn locateById(hub: &RemoteHub, term: &Terminal, adapter: Adapter, sid: &str) -> Option<TranscriptRef> {
    match adapter {
        Adapter::ClaudeCode => {
            let view = term.view();
            let cwd = view.workDir.as_deref().or(view.cwd.as_deref());
            transcript::locateClaudeBySessionHint(hub, term.hostId(), sid, cwd).await
        }
        Adapter::Codex => {
            let view = term.view();
            transcript::locateCodexBySession(hub,term.hostId(),sid,view.workDir.as_deref().or(view.cwd.as_deref())).await
        }
        Adapter::Agy => transcript::locateAgyBySessionId(hub, term.hostId(), sid).await,
        _ => None,
    }
}

async fn locate(hub: &RemoteHub, term: &Terminal, adapter: Adapter) -> Option<TranscriptRef> {
    let hostId = term.hostId();
    // 已知的会话：终端最近采纳过的优先，其次是启动或接回时的 id（后者不随 `/clear`、`/new`、`/resume` 更新）
    let hint = term.agentSession().or_else(|| term.ctx().sessionId.clone()).filter(|_| matches!(adapter, Adapter::ClaudeCode | Adapter::Agy | Adapter::Codex));
    if let Some(sid) = codexScreenId(term) {
        return locateById(hub,term,adapter,&sid).await;
    }
    let snap = procTree::snapshot(hub, term).await.ok();
    let agent = snap.as_ref().and_then(|s| s.findAgent()).filter(|(found, _)| *found == adapter).map(|(_, proc)| proc);
    if adapter == Adapter::Codex && let Some(proc) = agent
        && let Some(found) = transcript::codexOfPid(hub, hostId, proc.pid).await
    {
        return Some(found);
    }
    if let Some(sid) = hint.as_deref() {
        // 老会话文件在换会话后仍在：进程已登记当前会话就只认登记的（新文件尚未落盘就先不定位，§13），
        // 读不到登记（旧版 CLI、一时读失败）才按已知会话找
        if let Some(proc) = agent {
            match adapter {
                Adapter::ClaudeCode => {
                    let view = term.view();
                    let cwd = view.workDir.as_deref().or(view.cwd.as_deref());
                    if let Some((_, found)) = transcript::claudeCurrentOfPid(hub, hostId, proc.pid, cwd).await {
                        return found;
                    }
                }
                Adapter::Agy => {
                    if let Some(current) = transcript::agySessionOfPid(hub, hostId, proc.pid).await {
                        return locateById(hub, term, adapter, &current).await;
                    }
                }
                _ => {}
            }
        }
        if let Some(found) = locateById(hub, term, adapter, sid).await {
            return Some(found);
        }
    }
    let hasKnownSession = hint.is_some();
    let proc = agent?;
    let startedAt = startOf(snap.as_ref()?, proc.elapsed);
    let (excludePaths, excludeSids) = peerTranscriptHints(hub, term);
    let hint = transcript::ProcessLocate {
        pid: proc.pid,
        startedAt,
        elapsed: proc.elapsed,
        allowDirFallback: !hasKnownSession,
        excludePaths: &excludePaths,
        excludeSids: &excludeSids,
    };
    match adapter {
        Adapter::ClaudeCode => transcript::locateClaudeByProcess(hub, hostId, &hint).await,
        // 共享目录内的其他终端可能同时落盘，禁止按目录和时间猜测 Codex 线程。
        Adapter::Codex => None,
        Adapter::Agy => transcript::locateAgy(hub, hostId, &hint).await,
        Adapter::Generic => None,
    }
}

/// 进程启动时刻（远端 Unix 秒），留 2 秒余量。
fn startOf(snap: &ProcSnapshot, elapsed: u64) -> u64 {
    snap.now.saturating_sub(elapsed).saturating_sub(2)
}
