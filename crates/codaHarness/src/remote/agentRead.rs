//! 本地 Harness 的只读与等待类工具（设计 §5.3–§5.5、§8.2）：读屏 `vpsTerminalSnapshot`、
//! 零轮询等待 `vpsTerminalWait`、会话记录 `vpsAgentTranscript` 与非交互执行 `vpsExec`。

use super::adapter::observe;
use super::agentApi::{
    AgentSnapshot, ChangedRow, Cursor, ExecRequest, ExecResult, SnapshotRequest, SnapshotView, TranscriptPage, TranscriptRequest, WaitFor,
    WaitReason, WaitRequest, WaitResult, historyLinesMax, waitDefaultMs, waitMaxMs,
};
use super::api::{Adapter, AgentState, TerminalStatus};
use super::procTree;
use super::remoteExec::ExecOptions;
use super::remoteShell::shellQuote;
use super::terminal::{ControlLease, Terminal};
use super::tmux::historyTailCommand;
use super::tracker::transcriptFor;
use super::transcript::{TranscriptRef, fileSize, readPage, transcriptUnavailable};
use super::{RemoteError, RemoteHub};
use regex::RegexBuilder;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// `history` 缺省行数。
const historyDefault: u32 = 100;
/// 空闲判定的稳定时长：避免回合结束瞬间的重绘闪烁与「刚发送尚未进入忙碌」的竞态。
const idleSettle: Duration = Duration::from_millis(500);
/// 屏幕尾部行数。
const tailLines: usize = 20;
/// 等待结果里会话记录增量的条目上限。
const waitTranscriptLimit: u32 = 100;
/// `vpsExec`：缺省与最长超时、单路输出上限。
const execDefaultMs: u64 = 30_000;
const execMaxMs: u64 = 120_000;
const execOutputMax: usize = 64 * 1024;
/// 匹配正则的编译体积上限。
const regexSizeLimit: usize = 1 << 20;

fn screenRows(contents: &str) -> Vec<&str> {
    contents.split('\n').collect()
}

/// 当前屏最后若干行非空文字。
fn tailOf(contents: &str) -> String {
    let rows: Vec<&str> = contents.split('\n').map(str::trim_end).filter(|r| !r.trim().is_empty()).collect();
    rows[rows.len().saturating_sub(tailLines)..].join("\n")
}

impl RemoteHub {
    /// `vpsTerminalSnapshot`
    pub async fn agentSnapshot(&self, terminalId: &str, request: SnapshotRequest) -> Result<AgentSnapshot, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        let now = term.screenNow();
        let rows = screenRows(&now.contents);
        let changedRows = request.sinceFrameSeq.and_then(|since| term.ctx().changedSince(since, &rows)).map(|idx| {
            idx.into_iter().filter_map(|i| rows.get(i).map(|text| ChangedRow { row: i as u16, text: (*text).to_owned() })).collect()
        });
        term.ctx().recordRows(now.frameSeq, &rows);
        let text = match request.view {
            SnapshotView::Screen => now.contents.clone(),
            SnapshotView::History => {
                let lines = request.historyLines.unwrap_or(historyDefault).clamp(1, historyLinesMax);
                let history = self.historyText(&term, lines).await?;
                if history.is_empty() { now.contents.clone() } else { format!("{history}\n{}", now.contents) }
            }
        };
        let adapter = term.agentView().adapter;
        let dialog = (adapter != Adapter::Generic).then(|| observe(adapter, &now.contents).dialog).flatten();
        Ok(AgentSnapshot {
            terminalId: terminalId.to_owned(),
            text,
            changedRows,
            cursor: Cursor { row: now.cursorRow, col: now.cursorCol, hidden: now.cursorHidden },
            cols: now.cols,
            rows: now.rows,
            frameSeq: now.frameSeq,
            agent: term.agentView(),
            control: term.controlView(),
            dialog,
        })
    }

    /// 可见屏幕之上的历史：tmux 经 `capture-pane`（去转义），普通终端取 `vt100` 回滚。
    async fn historyText(&self, term: &Arc<Terminal>, lines: u32) -> Result<String, RemoteError> {
        let Some(binding) = term.tmux() else {
            return Ok(term.scrollbackLines(lines as usize).join("\n"));
        };
        let options = ExecOptions { timeout: Duration::from_secs(15), maxOutput: 512 * 1024, ..ExecOptions::default() };
        let output = self.connections.exec(term.hostId(), &historyTailCommand(&binding.sessionName, lines), options).await?;
        if !output.success() {
            return Err(RemoteError::notFound("SESSION_NOT_FOUND", "远端会话不存在，无法取得历史"));
        }
        let text = output.stdoutText();
        let kept: Vec<&str> = text.trim_end_matches('\n').split('\n').map(str::trim_end).collect();
        Ok(kept[kept.len().saturating_sub(lines as usize)..].join("\n"))
    }

    /// `vpsAgentTranscript`
    pub async fn agentTranscript(&self, terminalId: &str, request: TranscriptRequest) -> Result<TranscriptPage, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        let tr = transcriptFor(self, &term).await.ok_or_else(transcriptUnavailable)?;
        let read = readPage(self, term.hostId(), &tr, request.sinceOffset.unwrap_or(0), request.limit).await.map_err(|_| transcriptUnavailable())?;
        Ok(read.page)
    }

    /// `vpsTerminalWait`：零轮询等待；`runId` 持有接管时真人收回即返回 `controlReclaimed`。
    pub async fn agentWait(&self, terminalId: &str, runId: &str, request: WaitRequest) -> Result<WaitResult, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        let pattern = compilePattern(&request)?;
        let timeout = Duration::from_millis(request.timeoutMs.unwrap_or(waitDefaultMs).clamp(1, waitMaxMs));
        let lease = term.heldLease(runId);
        let startOffset = self.waitBaseline(&term).await;
        let mut wait = Waiter { term: &term, lease: lease.as_ref(), kind: request.waitFor, pattern, idleSince: None };
        let reason = wait.run(Instant::now() + timeout).await;
        self.nudgeSync(term.hostId());
        self.waitResult(&term, reason, startOffset).await
    }

    /// 等待的会话记录起点（有会话记录的适配器）：从上次交给 Harness 的位置接着读，
    /// 回复可能在发送与等待两次调用之间就已写入；没有记录或文件变短时从当前末尾读起。
    async fn waitBaseline(&self, term: &Arc<Terminal>) -> Option<u64> {
        let tr = transcriptFor(self, term).await?;
        let size = fileSize(self, term.hostId(), &tr.path).await?;
        Some(term.ctx().deliveredFor(&tr.path).filter(|offset| *offset <= size).unwrap_or(size))
    }

    async fn waitResult(&self, term: &Arc<Terminal>, reason: WaitReason, startOffset: Option<u64>) -> Result<WaitResult, RemoteError> {
        let screen = term.screenNow();
        let transcript = match (startOffset, term.ctx().transcript()) {
            (Some(offset), Some(tr)) => self.waitTranscript(term, &tr, offset).await,
            _ => None,
        };
        let waitingOn = if reason == WaitReason::Timeout && term.status() != TerminalStatus::Ended {
            procTree::snapshot(self, term).await.ok().map(|s| s.waitingOn()).filter(|w| !w.is_empty())
        } else {
            None
        };
        Ok(WaitResult { reason, agent: term.agentView(), frameSeq: screen.frameSeq, screenTail: tailOf(&screen.contents), transcript, waitingOn })
    }

    /// 读取等待期间（及上次交付以来）的会话记录，并把交付位置推进到读到的末尾。
    async fn waitTranscript(&self, term: &Arc<Terminal>, tr: &TranscriptRef, offset: u64) -> Option<TranscriptPage> {
        let page = readPage(self, term.hostId(), tr, offset, Some(waitTranscriptLimit)).await.ok()?.page;
        term.ctx().markDelivered(&tr.path, page.nextOffset, false);
        (!page.entries.is_empty()).then_some(page)
    }

    /// `vpsExec`：经同一连接非交互执行，输出各截至 64 KiB。
    pub async fn remoteExec(&self, request: ExecRequest) -> Result<ExecResult, RemoteError> {
        if request.command.trim().is_empty() || request.command.contains('\0') {
            return Err(RemoteError::bad("命令为空或含非法字符"));
        }
        if request.cwd.as_deref().is_some_and(|c| c.contains(['\0', '\n'])) {
            return Err(RemoteError::bad("工作目录含非法字符"));
        }
        let script = match request.cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            Some(cwd) => format!("cd -- {} || exit 126\n{}", cdTarget(cwd), request.command),
            None => request.command.clone(),
        };
        let timeout = Duration::from_millis(request.timeoutMs.unwrap_or(execDefaultMs).clamp(1, execMaxMs));
        let options = ExecOptions { timeout, maxOutput: execOutputMax, stdin: None };
        let command = format!("/bin/sh -c {}", shellQuote(&script));
        let finished = self.connections.exec(&request.hostId, &command, options).await;
        self.nudgeSync(&request.hostId);
        match finished {
            Ok(out) => Ok(ExecResult { stdout: out.stdoutText(), stderr: String::from_utf8_lossy(&out.stderr).into_owned(), exitCode: out.exitStatus, truncated: out.truncated, timedOut: false }),
            Err(e) if e.status == 504 => Ok(ExecResult { stdout: String::new(), stderr: String::new(), exitCode: None, truncated: false, timedOut: true }),
            Err(e) => Err(e),
        }
    }
}

/// `~`、`~/x` 依赖远端 `$HOME` 展开，其余整体加引号。
fn cdTarget(cwd: &str) -> String {
    match cwd {
        "~" => "\"$HOME\"".to_owned(),
        c if c.starts_with("~/") => format!("\"$HOME\"/{}", shellQuote(&c[2..])),
        c => shellQuote(c),
    }
}

fn compilePattern(request: &WaitRequest) -> Result<Option<regex::Regex>, RemoteError> {
    if request.waitFor != WaitFor::Text {
        return Ok(None);
    }
    let source = request.matchPattern.as_deref().filter(|p| !p.is_empty()).ok_or_else(|| RemoteError::bad("waitFor 为 text 时必须提供 matchPattern"))?;
    let regex = RegexBuilder::new(source).size_limit(regexSizeLimit).build().map_err(|_| RemoteError::bad("matchPattern 不是有效的正则表达式"))?;
    Ok(Some(regex))
}

/// 一次等待：监听画面、适配器状态与控制权变化，直到条件满足、终端结束、被收回或超时。
struct Waiter<'a> {
    term: &'a Arc<Terminal>,
    lease: Option<&'a ControlLease>,
    kind: WaitFor,
    pattern: Option<regex::Regex>,
    /// 空闲状态开始持续的时刻。
    idleSince: Option<Instant>,
}

impl Waiter<'_> {
    async fn run(&mut self, deadline: Instant) -> WaitReason {
        let mut frames = self.term.frameWatch();
        let mut agent = self.term.ctx().watch();
        frames.borrow_and_update();
        agent.borrow_and_update();
        loop {
            if self.term.status() == TerminalStatus::Ended {
                return WaitReason::Ended;
            }
            if self.lease.is_some_and(|l| !l.valid()) {
                return WaitReason::ControlReclaimed;
            }
            let (matched, settleAt) = self.evaluate();
            if matched {
                return WaitReason::Matched;
            }
            let now = Instant::now();
            if now >= deadline {
                return WaitReason::Timeout;
            }
            let wake = settleAt.map_or(deadline, |at| at.min(deadline));
            let changed = tokio::select! {
                _ = frames.changed() => true,
                _ = agent.changed() => false,
                () = self.controlLost() => false,
                () = tokio::time::sleep_until(wake.into()) => false,
            };
            if changed && self.kind == WaitFor::Change {
                return WaitReason::Matched;
            }
        }
    }

    async fn controlLost(&self) {
        match self.lease {
            Some(lease) => lease.lost().await,
            None => std::future::pending::<()>().await,
        }
    }

    /// 条件是否已满足；空闲需持续 [`idleSettle`]，未到时返回应再检查的时刻。
    fn evaluate(&mut self) -> (bool, Option<Instant>) {
        let state = self.term.agentView().state;
        match self.kind {
            WaitFor::AwaitingHuman => (state == AgentState::AwaitingHuman, None),
            WaitFor::Text => (self.pattern.as_ref().is_some_and(|re| re.is_match(&self.term.screenNow().contents)), None),
            WaitFor::Change => (false, None),
            WaitFor::Idle => {
                if state != AgentState::Idle {
                    self.idleSince = None;
                    return (false, None);
                }
                let since = *self.idleSince.get_or_insert_with(Instant::now);
                let ready = since + idleSettle;
                (Instant::now() >= ready, Some(ready))
            }
        }
    }
}
