//! 适配器状态跟踪（设计 §5.3）：每个终端一个轻量任务，画面变化经短去抖后由当前屏判定 `AgentView`，
//! 并识别用户在 shell 里手动启动的 `claude` / `codex` / `agy`；同时负责定位会话记录文件。

use super::RemoteHub;
use super::adapter::Observation;
use super::api::{Adapter, AgentState, AgentView, TerminalStatus};
use super::procTree::{self, ProcSnapshot};
use super::terminal::Terminal;
use super::transcript::{self, Format, TranscriptRef};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// 画面静止这么久才判定一次状态（持续高频重绘时至多等 [`debounceMax`]）。
const debounceQuiet: Duration = Duration::from_millis(120);
const debounceMax: Duration = Duration::from_millis(500);
/// 刚启动的适配器在屏幕特征出现之前保持 `starting` 的时长。
const startingGrace: Duration = Duration::from_secs(20);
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
        hub.noteTerminalGone(&term);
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

/// 把观察结果折算成对外状态：屏幕特征未识别时，刚启动保持 `starting`，其余为 `unknown`（不猜测）。
fn decide(term: &Terminal, obs: &Observation) -> AgentView {
    let current = term.agentView();
    if obs.recognized || current.adapter == Adapter::Generic {
        return obs.view;
    }
    let starting = current.state == AgentState::Starting && term.ctx().age() < startingGrace;
    let state = if starting { AgentState::Starting } else { AgentState::Unknown };
    AgentView { adapter: current.adapter, state, dialog: None }
}

/// 观察当前屏并发布；返回屏幕特征是否被识别。
fn observeNow(term: &Terminal) -> (bool, u64) {
    let adapter = term.agentView().adapter;
    let (screen, mut obs) = term.observeScreen(adapter);
    let rows: Vec<&str> = screen.contents.split('\n').collect();
    term.ctx().recordRows(screen.frameSeq, &rows);
    obs.view = decide(term, &obs);
    let recognized = obs.recognized;
    let view = obs.view;
    term.ctx().publish(obs);
    term.setAgent(view);
    (recognized, screen.frameSeq)
}

/// 一次判定；返回被节流的进程探测应再试的时间。
async fn step(hub: &Arc<RemoteHub>, term: &Arc<Terminal>) -> Option<Duration> {
    let before = term.agentView().state;
    let (recognized, frameSeq) = observeNow(term);
    if before == AgentState::Working && term.agentView().state == AgentState::Idle {
        // 适配器 `working → idle`：远端可能刚写完文件，立即检查一次同步（设计 §6.5 第 3 步）
        hub.nudgeSync(term.hostId());
    }
    let now = term.agentView().state;
    if before != now && (before == AgentState::Working || now == AgentState::Working) {
        // 进入或离开 `working`：实时双向绑定据此提示「把写者交回远端」（设计 §6.2）
        hub.noteTerminalWorking(term, now == AgentState::Working);
    }
    let adapter = term.agentView().adapter;
    if before != now && matches!(now, AgentState::Idle | AgentState::AwaitingHuman) && adapter != Adapter::Agy {
        // 一轮结束或停下等人（含刚接入时第一次认出）：Agent 可能换了工作树，重读会话记录里的当前目录（`agy` 会话记录不带 `cwd`）
        refreshWorkDir(hub, term);
    }
    if !(adapter == Adapter::Generic || !recognized || term.ctx().isManual()) || term.status() != TerminalStatus::Running {
        return None;
    }
    let typing = term.lastHumanInput().is_some_and(|at| at.elapsed() < Duration::from_secs(2));
    match term.ctx().probeDue(frameSeq, if typing { probeGapTyping } else { probeGap }) {
        Ok(()) => {
            if detect(hub, term, adapter).await {
                observeNow(term);
            }
            None
        }
        Err(left) => left,
    }
}

/// 后台读 CLI Agent 最近的工作目录：同一终端同时只有一次读取，读的过程中再来的请求合并成读完后再读一次。
fn refreshWorkDir(hub: &Arc<RemoteHub>, term: &Arc<Terminal>) {
    if !term.ctx().beginWorkRead() {
        return;
    }
    let (hub, term) = (hub.clone(), term.clone());
    tokio::spawn(async move {
        loop {
            readWorkDirOnce(&hub, &term).await;
            if !term.ctx().endWorkRead() {
                break;
            }
        }
    });
}

/// 读一次；会话记录刚启动时可能还没定位到，稍后重试几次。读不到时保留上次的结果。
async fn readWorkDirOnce(hub: &Arc<RemoteHub>, term: &Arc<Terminal>) {
    for attempt in 0..workReadRetries {
        if attempt > 0 {
            tokio::time::sleep(workReadRetryGap).await;
        }
        if term.status() != TerminalStatus::Running {
            return;
        }
        let Some(tr) = transcriptFor(hub, term).await else { continue };
        let (work, title) = tokio::join!(
            transcript::readWorkDir(hub, term.hostId(), &tr),
            transcript::readSessionTitle(hub, term.hostId(), &tr),
        );
        if let Some(work) = work {
            term.setWorkDir(Some((work.path, work.branch)));
        }
        if let Some(title) = title {
            term.setSessionTitle(&title);
        }
        return;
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
    term.ctx().restart();
    term.setAgent(AgentView::initial(adapter));
}

// ---- 会话记录定位 ----

/// 终端当前适配器的会话记录；尚未定位时按需单飞定位（带节流），没有会话记录的适配器返回 `None`。
pub(crate) async fn transcriptFor(hub: &RemoteHub, term: &Terminal) -> Option<TranscriptRef> {
    let ctx = term.ctx();
    if let Some(found) = ctx.transcript() {
        return Some(found);
    }
    let adapter = term.agentView().adapter;
    Format::of(adapter)?;
    // 单飞合并：同时到达的 `conversationPage` 与 `transcriptTail` 共享同一次定位结果，避免后者撞节流误报 `404`
    let _guard = ctx.locateLock.lock().await;
    if let Some(found) = ctx.transcript() {
        return Some(found);
    }
    if !ctx.locateDue(locateGap) {
        return None;
    }
    let found = locate(hub, term, adapter).await?;
    ctx.setTranscript(Some(found.clone()));
    Some(found)
}

async fn locate(hub: &RemoteHub, term: &Terminal, adapter: Adapter) -> Option<TranscriptRef> {
    let hostId = term.hostId();
    if adapter == Adapter::ClaudeCode
        && let Some(sid) = term.ctx().sessionId.as_deref()
    {
        let view = term.view();
        let cwd = view.workDir.as_deref().or(view.cwd.as_deref());
        return transcript::locateClaudeBySessionHint(hub, hostId, sid, cwd).await;
    }
    if adapter == Adapter::Agy
        && let Some(sid) = term.ctx().sessionId.as_deref()
        && let Some(found) = transcript::locateAgyBySessionId(hub, hostId, sid).await
    {
        return Some(found);
    }
    let snap = procTree::snapshot(hub, term).await.ok()?;
    let (found, proc) = snap.findAgent()?;
    if found != adapter {
        return None;
    }
    let startedAt = startOf(&snap, proc.elapsed);
    match adapter {
        Adapter::ClaudeCode => transcript::locateClaudeByProcess(hub, hostId, proc.pid, startedAt).await,
        Adapter::Codex => {
            let cwd = procTree::processCwd(hub, hostId, proc.pid).await?;
            transcript::locateCodex(hub, hostId, &cwd, startedAt).await
        }
        Adapter::Agy => transcript::locateAgy(hub, hostId, proc.pid, startedAt).await,
        Adapter::Generic => None,
    }
}

/// 进程启动时刻（远端 Unix 秒），留 2 秒余量。
fn startOf(snap: &ProcSnapshot, elapsed: u64) -> u64 {
    snap.now.saturating_sub(elapsed).saturating_sub(2)
}
