//! tmux 终端的断线存活（设计 §4.4）：通道关闭时判断是连接中断、被分离还是会话已退出，
//! 连接恢复后在同一 `Terminal` 上接回同一个 tmux 会话（`terminalId` 不变、输出序号继续增长）。

use super::api::{ConnectionStatus, TerminalStatus};
use super::connection::PoolEvent;
use super::pty::{PtyProgram, PtySpec};
use super::remoteExec::ExecOptions;
use super::terminal::Terminal;
use super::tmux::{attachCommand, hasSessionCommand};
use super::{RemoteError, RemoteHub};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};

/// 等待连接恢复时的巡检间隔（事件之外的兜底，避免漏事件后永远卡在重连中）。
const pollInterval: Duration = Duration::from_secs(3);
/// 连接正常却反复接不回（`has-session` 失败、通道开不出）的最多尝试次数。
const attemptsMax: u32 = 5;
const attemptGap: Duration = Duration::from_secs(1);

/// 一次接回尝试的结果。
enum Step {
    Done,
    Ended,
    Retry,
}

/// 启动后台任务（只启动一次）：接收 tmux 终端的「通道关闭」通知，并在连接中断时强制关闭该主机上的旧通道。
pub(super) fn ensureStarted(hub: &Arc<RemoteHub>) {
    let Some(closed) = hub.terminals.takeClosedRx() else { return };
    tokio::spawn(supervise(Arc::downgrade(hub), closed, hub.connections.events()));
}

async fn supervise(hub: Weak<RemoteHub>, mut closed: mpsc::UnboundedReceiver<String>, mut events: broadcast::Receiver<PoolEvent>) {
    loop {
        tokio::select! {
            note = closed.recv() => {
                let (Some(terminalId), Some(hub)) = (note, hub.upgrade()) else { break };
                tokio::spawn(recover(hub, terminalId));
            }
            event = events.recv() => match event {
                Ok(PoolEvent::Lost { hostId, .. } | PoolEvent::Disconnected { hostId }) => {
                    let Some(hub) = hub.upgrade() else { break };
                    tokio::spawn(async move { forceCloseHost(&hub, &hostId).await });
                }
                Ok(PoolEvent::Connected { .. }) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    }
}

/// 连接已失效：立刻关掉该主机上终端的旧通道。半死连接上的通道不会自己关闭，
/// 不强关的话终端要等 SSH 保活超时（数十秒）才发现，「睡眠唤醒后数秒恢复」就落空了。
async fn forceCloseHost(hub: &RemoteHub, hostId: &str) {
    for term in hub.terminals.ofHost(hostId) {
        if term.status() != TerminalStatus::Ended {
            term.forceClose().await;
        }
    }
}

/// 某个 tmux 终端的通道关闭后的善后循环。
async fn recover(hub: Arc<RemoteHub>, terminalId: String) {
    let Some(term) = hub.terminals.find(&terminalId) else { return };
    let mut failures = 0;
    loop {
        if term.isClosing() || term.status() == TerminalStatus::Ended || hub.terminals.find(&terminalId).is_none() {
            return;
        }
        let mut events = hub.connections.events();
        match hub.connections.status(term.hostId()) {
            Some(ConnectionStatus::Connected) => match attempt(&hub, &term).await {
                Step::Done => return,
                Step::Ended => return term.markEnded().await,
                Step::Retry => {
                    failures += 1;
                    if failures >= attemptsMax {
                        return term.markEnded().await;
                    }
                    term.setReconnecting();
                    tokio::time::sleep(attemptGap).await;
                }
            },
            Some(ConnectionStatus::Reconnecting | ConnectionStatus::Connecting) => {
                term.setReconnecting();
                if waitHostEvent(&mut events, term.hostId()).await == Signal::GaveUp {
                    return term.markEnded().await;
                }
            }
            // 连接已放弃或被用户断开：远端会话仍在运行，可稍后经会话列表重新接入
            _ => return term.markEnded().await,
        }
    }
}

/// 等待期间收到的与该主机有关的信号。
#[derive(PartialEq)]
enum Signal {
    /// 连接已放弃或被用户断开。
    GaveUp,
    /// 其他变化或超时：回头再看一次连接状态。
    Recheck,
}

/// 最多等 `pollInterval`，等该主机的连接事件；事件丢失或无关时由超时兜底。
async fn waitHostEvent(events: &mut broadcast::Receiver<PoolEvent>, hostId: &str) -> Signal {
    let wait = async {
        loop {
            match events.recv().await {
                Ok(PoolEvent::Lost { hostId: id, retrying: false } | PoolEvent::Disconnected { hostId: id }) if id == hostId => return Signal::GaveUp,
                Ok(PoolEvent::Connected { hostId: id } | PoolEvent::Lost { hostId: id, .. }) if id == hostId => return Signal::Recheck,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return Signal::Recheck,
            }
        }
    };
    tokio::time::timeout(pollInterval, wait).await.unwrap_or(Signal::Recheck)
}

async fn attempt(hub: &Arc<RemoteHub>, term: &Arc<Terminal>) -> Step {
    let Some(binding) = term.tmux() else { return Step::Ended };
    match sessionExists(hub, term.hostId(), &binding.sessionName).await {
        Ok(true) => {}
        Ok(false) => {
            hub.ccTmuxGone(term.hostId(), &binding.sessionName);
            return Step::Ended;
        }
        Err(_) => return Step::Retry,
    }
    if term.rebindStorm() {
        return Step::Ended;
    }
    match reopen(hub, term).await {
        Ok(()) => Step::Done,
        Err(_) => Step::Retry,
    }
}

/// 会话是否仍在受管 tmux 上：`has-session` 退出码 0 存在、1 不存在；其他情况（含执行失败）视为暂时不可知。
pub(super) async fn sessionExists(hub: &RemoteHub, hostId: &str, name: &str) -> Result<bool, RemoteError> {
    let options = ExecOptions { timeout: Duration::from_secs(10), ..ExecOptions::default() };
    let output = hub.connections.exec(hostId, &hasSessionCommand(name), options).await?;
    match output.exitStatus {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(RemoteError::new(502, None, "无法确认远端会话状态")),
    }
}

/// 以终端当前的列行数重新附着该会话并接回终端。
async fn reopen(hub: &Arc<RemoteHub>, term: &Arc<Terminal>) -> Result<(), RemoteError> {
    let binding = term.tmux().ok_or_else(|| RemoteError::bad("不是 tmux 终端"))?;
    let (cols, rows) = term.size();
    let spec = PtySpec {
        cols,
        rows,
        launch: term.launch(),
        cwd: None,
        term: "xterm-256color",
        program: PtyProgram::Command(attachCommand(&binding.sessionName, binding.target)),
        sessionId: None,
        resume: false,
        claudeFlags: String::new(),
        link: None,
    };
    let io = hub.connections.openPty(term.hostId(), spec).await?;
    // 打开期间终端可能已被用户关闭：不再接回，直接放掉新通道
    if term.isClosing() || hub.terminals.find(term.terminalId()).is_none() {
        io.control.close().await;
        return Ok(());
    }
    term.rebind(io);
    Ok(())
}
