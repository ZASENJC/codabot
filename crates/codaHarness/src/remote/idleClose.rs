//! 空闲终端自动结束与中栏缓存的后台定时同步（设计 harnessRemoteDesign §5.7、harnessTermViewDesign `TV-D18` / `TV-D20`）。
//!
//! 每分钟巡检一次本机接着的远程终端：屏幕内容没有变化（按巡检时的内容哈希比对，原样重画不算）、也没有输入
//! （真人或 Harness）、改尺寸、接回与控制权换手，持续超过该主机设置的时长（缺省 2 小时，可关）后，只在确认没在干活时结束它：
//! Harness 没在接管；CLI Agent 须是空闲态、输入框里没有没发出的草稿、页脚没有后台任务；远端进程树须确认没有别的作业
//! （见 `procTree::quietForIdleClose`，取不到或看不懂按忙）。tmux 终端连同远端会话一起结束，普通终端关闭通道。
//! 中栏会话结束前先把最新记录同步进本机缓存，结束后在左栏照常留作历史、可续接。
//! 同一循环里还负责：开着的中栏会话有新动静时每 2 分钟把记录追平到本机缓存，终端结束后补同步最后一次，每小时清理缓存。

use super::RemoteHub;
use super::api::{AgentState, Adapter, CloseMode, Event, TerminalStatus};
use super::liveRegion::footerBackground;
use super::procTree;
use super::terminal::Terminal;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// 未设置时的空闲时长（分钟）。
pub(crate) const defaultMinutes: u32 = 120;
/// 可设置的范围（分钟）；`0` 表示不自动结束。
pub(crate) const minMinutes: u32 = 10;
pub(crate) const maxMinutes: u32 = 7 * 24 * 60;
/// 巡检间隔。
const tick: Duration = Duration::from_secs(60);
/// 到点核对时发现还在干活：过这么久再核对一次（期间有新动静则重新计时）。
const busyRecheck: Duration = Duration::from_secs(15 * 60);
/// 结束前同步中栏缓存的最长等待。
const finalSyncLimit: Duration = Duration::from_secs(60);
/// 会话开着且有新动静时两次缓存同步的最短间隔。
const cacheSyncGap: Duration = Duration::from_secs(120);
/// 缓存清理间隔。
const pruneInterval: Duration = Duration::from_secs(3600);

/// 主机档案里的设置换算成生效的分钟数。
pub(crate) fn effectiveMinutes(stored: Option<u32>) -> u32 {
    stored.unwrap_or(defaultMinutes)
}

fn limitOf(minutes: u32) -> Duration {
    Duration::from_secs(u64::from(minutes) * 60)
}

#[derive(Default)]
struct Ticker {
    /// 各终端最近一次巡检时的屏幕内容哈希与内容上次变化的时间。
    screens: HashMap<String, (u64, Instant)>,
    /// 到点核对过但还在干活的终端：下次核对的最早时间。
    recheck: HashMap<String, Instant>,
    /// 中栏会话最近一次后台同步缓存的时间。
    synced: HashMap<String, Instant>,
    /// 上一轮终端还开着的中栏会话（终端结束后补同步一次）。
    open: HashSet<String>,
    pruned: Option<Instant>,
}

/// 启动巡检循环（须在 tokio 运行时内）。
pub(super) fn start(weak: Weak<RemoteHub>) {
    tokio::spawn(async move {
        let mut ticker = Ticker::default();
        loop {
            tokio::time::sleep(tick).await;
            let Some(hub) = weak.upgrade() else { break };
            sweepIdle(&hub, &mut ticker).await;
            syncCaches(&hub, &mut ticker);
            if ticker.pruned.is_none_or(|at| at.elapsed() >= pruneInterval) {
                ticker.pruned = Some(Instant::now());
                let pruner = Arc::clone(&hub);
                let _ = tokio::task::spawn_blocking(move || pruner.pruneConvCache()).await;
            }
        }
    });
}

fn screenHash(term: &Terminal) -> u64 {
    let mut hasher = DefaultHasher::new();
    term.screenNow().contents.hash(&mut hasher);
    hasher.finish()
}

impl Ticker {
    /// 记下这一轮的屏幕内容，返回终端已空闲多久：内容上次变化与最近一次输入里较近的那个。
    fn observe(&mut self, term: &Terminal) -> Duration {
        let hash = screenHash(term);
        let changedAt = match self.screens.get(term.terminalId()) {
            Some((seen, at)) if *seen == hash => *at,
            _ => {
                let now = Instant::now();
                self.screens.insert(term.terminalId().to_owned(), (hash, now));
                now
            }
        };
        term.idleFor().min(changedAt.elapsed())
    }
}

/// 只看本机状态：仍在运行、没有 Harness 接管；CLI Agent 还须空闲、输入框为空（幽灵补全不算）且页脚没有后台任务。
/// 普通 shell 敲了没回车的命令行在本机看不出来，只能交给远端进程树判断有没有作业。
fn quietLocally(term: &Terminal) -> bool {
    if term.status() != TerminalStatus::Running || term.isClosing() || term.controllingRun().is_some() {
        return false;
    }
    let agent = term.agentView();
    match agent.adapter {
        Adapter::Generic => true,
        // Codex 的后台终端在页脚上还认不出来（TV6 之前）：不自动结束
        Adapter::Codex => false,
        adapter => {
            agent.state == AgentState::Idle
                && term.observe(adapter).prompt.is_some_and(|p| p.empty)
                && footerBackground(adapter, &term.screenNow().contents).is_empty()
        }
    }
}

async fn sweepIdle(hub: &Arc<RemoteHub>, ticker: &mut Ticker) {
    let Ok(records) = hub.hosts.records().await else { return };
    let limits: HashMap<String, u32> = records.into_iter().map(|r| (r.hostId, effectiveMinutes(r.idleCloseMinutes))).collect();
    let terminals = hub.terminals.all();
    ticker.recheck.retain(|id, _| terminals.iter().any(|t| t.terminalId() == id));
    ticker.screens.retain(|id, _| terminals.iter().any(|t| t.terminalId() == id));
    for term in terminals {
        let idle = ticker.observe(&term);
        let minutes = limits.get(term.hostId()).copied().unwrap_or(0);
        if minutes == 0 {
            continue;
        }
        let limit = limitOf(minutes);
        let id = term.terminalId().to_owned();
        if idle < limit {
            ticker.recheck.remove(&id);
            continue;
        }
        if ticker.recheck.get(&id).is_some_and(|at| Instant::now() < *at) {
            continue;
        }
        if !quietLocally(&term) || !procTree::quietForIdleClose(hub, &term, term.agentView().adapter).await || ticker.observe(&term) < limit {
            ticker.recheck.insert(id, Instant::now() + busyRecheck);
            continue;
        }
        closeIdle(hub, &term, minutes).await;
    }
}

async fn closeIdle(hub: &Arc<RemoteHub>, term: &Arc<Terminal>, minutes: u32) {
    let terminalId = term.terminalId().to_owned();
    let screen = screenHash(term);
    let session = hub.ccSessionOfTerminal(&terminalId);
    if let Some(session) = session.clone() {
        // 放进单独的任务里等：超时只是不再等，同步本身照常跑完（占位随任务释放，不会与下一次同步并发写同一文件）
        let syncer = Arc::clone(hub);
        let _ = tokio::time::timeout(finalSyncLimit, tokio::spawn(async move { syncer.syncConvCache(&session).await })).await;
    }
    // 同步期间又有了动静（真人回来了、屏幕变了）就不结束
    if !quietLocally(term) || term.idleFor() < limitOf(minutes) || screenHash(term) != screen {
        return;
    }
    let title = term.view().title;
    let hostId = term.hostId().to_owned();
    let mode = term.tmux().is_some().then_some(CloseMode::Kill);
    match hub.closeTerminal(&terminalId, mode).await {
        Ok(()) => {
            tracing::info!(terminal = %terminalId, minutes, "空闲超时，已自动结束远程终端");
            hub.streams.broadcast(Event::TermIdleClosed { terminalId, hostId, title, idleMinutes: minutes, sessionId: session.map(|s| s.sessionId) });
        }
        Err(error) => tracing::warn!(terminal = %terminalId, error = %error, "空闲终端自动结束失败"),
    }
}

/// 开着的中栏会话有新动静（屏幕变化或输入）时把记录追平到本机缓存；终端结束后补同步一次（主机不在线就等它连上再补）。
fn syncCaches(hub: &Arc<RemoteHub>, ticker: &mut Ticker) {
    let Ok(list) = hub.ccSessions() else { return };
    let mut open = HashSet::new();
    for session in list.sessions {
        let term = session.terminalId.as_deref().and_then(|id| hub.terminals.find(id)).filter(|t| t.status() != TerminalStatus::Ended);
        let due = match term {
            Some(term) => {
                open.insert(session.sessionId.clone());
                let idle = ticker.observe(&term);
                let last = ticker.synced.get(&session.sessionId);
                last.is_none_or(|at| at.elapsed() >= cacheSyncGap && idle < at.elapsed())
            }
            None => ticker.open.contains(&session.sessionId),
        };
        if !due {
            continue;
        }
        if hub.connections.epoch(&session.hostId).is_none() {
            // 终端结束时主机正好不在线（普通终端断线即结束）：留着等下次连上再补
            open.insert(session.sessionId.clone());
            continue;
        }
        ticker.synced.insert(session.sessionId.clone(), Instant::now());
        let hub = Arc::clone(hub);
        tokio::spawn(async move { hub.syncConvCache(&session).await });
    }
    ticker.synced.retain(|id, _| open.contains(id));
    ticker.open = open;
}
