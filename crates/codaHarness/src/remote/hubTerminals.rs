//! [`RemoteHub`] 的终端与事件流方法（路由 `/terminals*`、`/events*`）。

use super::api::{
    Launch, CloseMode, History, InputAck, OpenTerminal, OpenedBy, Persistence, Resize, Subscribe, TerminalInput, TerminalList, TerminalStatus, TerminalView,
};
use super::pty::{PtyProgram, PtySpec};
use super::procTree::pidFileExpr;
use super::remoteExec::ExecOptions;
use super::remoteShell::uploadsDirExpr;
use super::tracker;
use super::terminal::{Terminal, TerminalSpec, validateSize};
use super::ptyChannel::{ClaudeStart, LinkEnv, claudeFlags};
use super::tmux::{TmuxBinding, TmuxTarget, attachCommand, historyCommand, killSessionCommand, newSessionCommand, newSessionName, shWrap, validSessionName};
use super::{RemoteError, RemoteHub, persist, probe};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as base64Std;
use bytes::Bytes;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// 一条事件流至多订阅几个终端的中栏会话。
const maxConversationSubs: usize = 16;

/// 历史输出的字节上限（5 万行带转义序列的宽屏内容）。
const historyMaxBytes: usize = 32 * 1024 * 1024;

/// `kill-session` 的退出码是否说明会话确实不在了：0 已结束，1 本就不存在；通道中途断开（没有退出码）不算。
fn sessionGone(exitStatus: Option<u32>) -> bool {
    matches!(exitStatus, Some(0 | 1))
}

fn ptySpec(request: &OpenTerminal, cwd: Option<String>, program: PtyProgram, sessionId: Option<String>, claudeFlags: String, link: Option<LinkEnv>) -> PtySpec {
    let resume = sessionId.is_some() && request.resumeSession.is_some();
    PtySpec { cols: request.cols, rows: request.rows, launch: request.launch, cwd, term: "xterm-256color", program, sessionId, resume, claudeFlags, link }
}

/// 新建或续接 Claude Code / Antigravity 时的 `--model` / `--effort`（接入已有会话与其他程序没有）。
fn launchFlags(request: &OpenTerminal) -> Result<String, RemoteError> {
    if !matches!(request.launch, Launch::ClaudeCode | Launch::Agy) || request.attachSession.is_some() {
        return Ok(String::new());
    }
    claudeFlags(request.model.as_deref(), request.effort.as_deref())
}

/// 新建 Claude Code 终端时预先定下会话 id（`--session-id`）；续接已有会话（`resumeSession`）时
/// Claude Code 以 `--resume`、Codex 以 `resume`、`agy` 以 `--conversation` 启动。后两者新建时不传会话编号。
fn newClaudeSession(request: &OpenTerminal) -> Result<Option<String>, RemoteError> {
    if request.attachSession.is_some() {
        return Ok(None);
    }
    match request.launch {
        Launch::ClaudeCode => match request.resumeSession.as_deref() {
            Some(id) if super::transcript::validSessionId(id) => Ok(Some(id.to_owned())),
            Some(_) => Err(RemoteError::bad("要续接的会话标识无效")),
            None => Ok(Some(uuid::Uuid::new_v4().to_string())),
        },
        Launch::Agy | Launch::Codex => match request.resumeSession.as_deref() {
            Some(id) if super::transcript::validSessionId(id) => Ok(Some(id.to_owned())),
            Some(_) => Err(RemoteError::bad("要续接的会话标识无效")),
            None => Ok(None),
        },
        _ => Ok(None),
    }
}

fn terminalSpec(
    terminalId: String,
    tmux: Option<TmuxBinding>,
    request: OpenTerminal,
    openedBy: OpenedBy,
    sessionId: Option<String>,
    cwdHint: Option<String>,
) -> TerminalSpec {
    TerminalSpec {
        terminalId,
        tmux,
        hostId: request.hostId,
        launch: request.launch,
        persistence: request.persistence,
        cols: request.cols,
        rows: request.rows,
        title: request.title,
        cwd: if request.attachSession.is_some() {
            cwdHint
        } else {
            request.cwd.map(|c| c.trim().to_owned()).filter(|c| !c.is_empty())
        },
        openedBy,
        sessionId,
    }
}

/// 把 `\n` 换成 `\r\n`（`capture-pane` 只输出 LF，xterm.js 回放需要 CRLF）。
fn toCrlf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 32);
    for &b in bytes {
        if b == b'\n' {
            out.push(b'\r');
        }
        out.push(b);
    }
    out
}

/// 已打开的事件流：`lines` 产出以 `\n` 结尾的 NDJSON 行（首行为 `hello`）；路由层负责心跳，
/// 并在响应体被丢弃（客户端断开）时调用 [`RemoteHub::closeStream`]。
pub struct EventStream {
    pub streamId: String,
    pub lines: mpsc::Receiver<Bytes>,
}

impl RemoteHub {
    pub async fn listTerminals(&self) -> TerminalList {
        TerminalList { terminals: self.terminals.list() }
    }

    /// 打开终端：普通终端运行在带上传目录清理的 `sh` 包装里；tmux 终端新建或接入受管会话，断线后自动接回。
    pub async fn openTerminal(self: &Arc<Self>, request: OpenTerminal) -> Result<TerminalView, RemoteError> {
        self.openTerminalAs(request, OpenedBy::Human).await
    }

    pub(crate) async fn openTerminalAs(self: &Arc<Self>, request: OpenTerminal, openedBy: OpenedBy) -> Result<TerminalView, RemoteError> {
        validateSize(request.cols, request.rows)?;
        if request.attachSession.is_some() && request.persistence != Persistence::Tmux {
            return Err(RemoteError::bad("接入已有会话须使用 tmux 持久会话"));
        }
        persist::ensureStarted(self);
        match request.persistence {
            Persistence::Plain => self.openPlain(request, openedBy).await,
            Persistence::Tmux => self.openTmux(request, openedBy).await,
        }
    }

    async fn openPlain(self: &Arc<Self>, request: OpenTerminal, openedBy: OpenedBy) -> Result<TerminalView, RemoteError> {
        let terminalId = self.terminals.newTerminalId();
        let sessionId = newClaudeSession(&request)?;
        let flags = launchFlags(&request)?;
        let link = LinkEnv { socket: self.linkSocketName().await?, terminal: terminalId.clone(), mcp: self.linkActiveOnHost(&request.hostId) };
        let spec = ptySpec(&request, request.cwd.clone(), PtyProgram::Plain { terminalId: terminalId.clone() }, sessionId.clone(), flags, Some(link));
        let io = self.connections.openPty(&request.hostId, spec).await?;
        let term = self.terminals.adopt(terminalSpec(terminalId, None, request, openedBy, sessionId, None), io);
        tracker::start(self, &term);
        Ok(term.view())
    }

    async fn openTmux(self: &Arc<Self>, request: OpenTerminal, openedBy: OpenedBy) -> Result<TerminalView, RemoteError> {
        // 接入同一个受管会话串行进行：本机已有终端接着它时直接返回那个终端，不再开第二个内容一模一样的标签
        let _attaching = match request.attachSession.as_deref() {
            Some(name) => {
                let guard = self.attachLock.lock().await;
                if let Some(existing) = self.terminals.sessionTerminals(&request.hostId).remove(name).and_then(|id| self.terminals.find(&id)) {
                    return Ok(existing.view());
                }
                Some(guard)
            }
            None => None,
        };
        let target = self.tmuxTarget(&request.hostId).await?;
        let attachedCc = request.attachSession.as_deref().and_then(|name| self.ccSessionByTmux(&request.hostId, name));
        let sessionId = match newClaudeSession(&request)? {
            Some(id) => Some(id),
            None => attachedCc.as_ref().and_then(|s| {
                if s.adapter == super::api::Adapter::Codex && s.hasHistory == Some(false) && s.lastSessionId.is_none() {
                    None
                } else {
                    Some(s.lastSessionId.clone().unwrap_or_else(|| s.sessionId.clone()))
                }
            }),
        };
        let attachedTitle = attachedCc.as_ref().map(|s| s.title.clone()).filter(|t| !super::terminal::isDefaultTitle(t));
        let cwdHint = attachedCc.map(|s| s.cwd);
        let flags = launchFlags(&request)?;
        let resume = sessionId.is_some() && request.resumeSession.is_some();
        let (sessionName, command) = match request.attachSession.as_deref() {
            Some(name) => (name.to_owned(), self.attachExisting(&request.hostId, name, target).await?),
            None => {
                let name = newSessionName(&self.hosts.localId().await?);
                // tmux 会话跨 Coda 重启保留、终端编号会变：按会话名标出来源
                let link = LinkEnv { socket: self.linkSocketName().await?, terminal: format!("tmux:{name}"), mcp: self.linkActiveOnHost(&request.hostId) };
                let claude = ClaudeStart { sessionId: sessionId.as_deref(), resume, flags: &flags };
                let command = newSessionCommand(&name, target, request.launch, request.cwd.as_deref(), claude, Some(&link))?;
                (name, command)
            }
        };
        let terminalId = self.terminals.newTerminalId();
        let io = self.connections.openPty(&request.hostId, ptySpec(&request, None, PtyProgram::Command(command), None, String::new(), None)).await?;
        let binding = TmuxBinding { sessionName, target };
        let term = self.terminals.adopt(terminalSpec(terminalId, Some(binding), request, openedBy, sessionId, cwdHint), io);
        if let Some(title) = attachedTitle.as_deref() {
            term.setSessionTitle(title);
        }
        tracker::start(self, &term);
        Ok(term.view())
    }

    /// 接入已有会话：名字合法且会话确实存在，返回附着命令。
    async fn attachExisting(&self, hostId: &str, name: &str, target: TmuxTarget) -> Result<String, RemoteError> {
        if !validSessionName(name) {
            return Err(RemoteError::bad("会话名无效"));
        }
        if !persist::sessionExists(self, hostId, name).await? {
            return Err(RemoteError::notFound("SESSION_NOT_FOUND", "远端会话不存在，可能已结束"));
        }
        Ok(attachCommand(name, target))
    }

    /// 该主机上可用的受管 tmux 环境：探针结果按连接代次缓存；未安装或版本过低返回 409 `TMUX_UNAVAILABLE`。
    pub(super) async fn tmuxTarget(&self, hostId: &str) -> Result<TmuxTarget, RemoteError> {
        let epoch = self.connections.epoch(hostId).ok_or_else(|| RemoteError::conflict("NOT_CONNECTED", "主机尚未连接"))?;
        if let Some(target) = self.terminals.cachedTmuxTarget(hostId, epoch) {
            return Ok(target);
        }
        let data = probe::collect(&self.connections, hostId).await?;
        let target = match (data.tmuxVersion, data.tmuxUsable()) {
            (Some(version), true) => TmuxTarget { terminfo: data.terminfo, version },
            (_, _) if data.tmuxInstalled => {
                let shown = data.tmuxVersionText.as_deref().unwrap_or("未知");
                return Err(RemoteError::conflict("TMUX_UNAVAILABLE", format!("远端 tmux 版本过低（{shown}），需要 3.0 及以上")));
            }
            _ => return Err(RemoteError::conflict("TMUX_UNAVAILABLE", "远端未安装 tmux")),
        };
        self.terminals.cacheTmuxTarget(hostId, epoch, target);
        Ok(target)
    }

    /// 关闭并移除终端：普通终端结束远端进程（并补删上传目录）；tmux 终端 `detach`（缺省）只断开侧边栏，
    /// `kill` 结束远端会话（`session-closed` 钩子清扫上传目录）。
    pub async fn closeTerminal(&self, terminalId: &str, mode: Option<CloseMode>) -> Result<(), RemoteError> {
        let term = self.terminals.get(terminalId)?;
        match term.tmux().map(|b| b.sessionName.clone()) {
            Some(name) if mode == Some(CloseMode::Kill) => self.killTmuxTerminal(&term, &name).await,
            Some(_) => self.terminals.remove(terminalId).await,
            None => {
                let hostId = term.hostId().to_owned();
                self.terminals.remove(terminalId).await?;
                self.cleanPlainUploads(hostId, terminalId.to_owned());
                Ok(())
            }
        }
    }

    /// `DELETE /hosts/:hostId/sessions/:name`：结束一个受管会话。本机已有终端接入时按该终端的 `kill` 关闭处理；
    /// 否则直接在远端结束（会话已不存在视为成功，`session-closed` 钩子清扫上传目录）。
    pub async fn killSession(&self, hostId: &str, name: &str) -> Result<(), RemoteError> {
        self.hosts.get(hostId).await?;
        if !validSessionName(name) {
            return Err(RemoteError::bad("会话名无效"));
        }
        if let Some(terminalId) = self.terminals.sessionTerminals(hostId).remove(name) {
            return self.closeTerminal(&terminalId, Some(CloseMode::Kill)).await;
        }
        let options = ExecOptions { timeout: Duration::from_secs(10), ..ExecOptions::default() };
        let output = self.connections.exec(hostId, &killSessionCommand(name), options).await?;
        if sessionGone(output.exitStatus) {
            self.ccTmuxGone(hostId, name);
        }
        Ok(())
    }

    /// 先结束远端会话再移除终端；连接不通时保留终端并报错（会话已不在的 `ended` 终端除外，可直接移除）。
    async fn killTmuxTerminal(&self, term: &Arc<Terminal>, name: &str) -> Result<(), RemoteError> {
        term.setClosing(true);
        let options = ExecOptions { timeout: Duration::from_secs(10), ..ExecOptions::default() };
        let killed = self.connections.exec(term.hostId(), &killSessionCommand(name), options).await;
        if killed.as_ref().is_ok_and(|output| sessionGone(output.exitStatus)) {
            self.ccTmuxGone(term.hostId(), name);
        }
        if let Err(e) = killed
            && term.status() != TerminalStatus::Ended
        {
            term.setClosing(false);
            return Err(e);
        }
        self.terminals.remove(term.terminalId()).await
    }

    /// 普通终端本地关闭后补发一次删除（包装 shell 的 trap 已是主路径，这里兜住连接已断等情形）；失败静默。
    fn cleanPlainUploads(&self, hostId: String, terminalId: String) {
        let pool = self.connections.clone();
        tokio::spawn(async move {
            let command = shWrap(&format!("rm -rf {} \"{}\"", uploadsDirExpr(&terminalId), pidFileExpr(&terminalId)));
            let options = ExecOptions { timeout: Duration::from_secs(5), ..ExecOptions::default() };
            let _ = pool.exec(&hostId, &command, options).await;
        });
    }

    /// `GET /terminals/:terminalId/history`：tmux 可见屏幕之上的历史（`capture-pane -e -J`，至多 50000 行，行以 CRLF 结尾）。
    pub async fn history(&self, terminalId: &str) -> Result<History, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        let Some(binding) = term.tmux() else {
            return Err(RemoteError::bad("普通终端没有 tmux 历史"));
        };
        let options = ExecOptions { timeout: Duration::from_secs(20), maxOutput: historyMaxBytes, ..ExecOptions::default() };
        let output = self.connections.exec(term.hostId(), &historyCommand(&binding.sessionName), options).await?;
        if !output.success() {
            return Err(RemoteError::notFound("SESSION_NOT_FOUND", "远端会话不存在，无法取得历史"));
        }
        let crlf = toCrlf(&output.stdout);
        let lines = crlf.iter().filter(|b| **b == b'\n').count() as u32;
        Ok(History { data: base64Std.encode(&crlf), lines })
    }

    pub async fn input(&self, terminalId: &str, input: TerminalInput) -> Result<InputAck, RemoteError> {
        self.terminals.get(terminalId)?.input(input).await
    }

    /// 可信手机与本机键盘使用独立序号，接管代次由宿主签发。
    pub async fn deviceInput<P>(
        &self,
        terminalId: &str,
        epoch: uuid::Uuid,
        input: TerminalInput,
        permit: impl Fn() -> Option<P> + Send + Sync,
    ) -> Result<InputAck, RemoteError> {
        self.terminals
            .get(terminalId)?
            .writeInput(input, Some(epoch), permit)
            .await
    }

    pub async fn resize(&self, terminalId: &str, size: Resize) -> Result<(), RemoteError> {
        self.terminals.get(terminalId)?.resize(size.cols, size.rows, false).await
    }

    /// 换另一端来定尺寸（手机接管 / 交还）：正在看的各处改按新行列重画。
    pub async fn reshape(&self, terminalId: &str, size: Resize) -> Result<(), RemoteError> {
        self.terminals.get(terminalId)?.resize(size.cols, size.rows, true).await
    }

    pub fn openStream(&self) -> EventStream {
        let (streamId, lines) = self.streams.openStream();
        self.toolkit.replayTo(&streamId);
        EventStream { streamId, lines }
    }

    /// 替换该流的终端画面订阅与中栏会话订阅；中栏会话订阅的终端各起一个跟读任务（已在跑则无操作）。
    pub fn subscribe(self: &Arc<Self>, streamId: &str, request: Subscribe) -> Result<(), RemoteError> {
        if request.conversation.len() > maxConversationSubs {
            return Err(RemoteError::bad("中栏会话订阅过多"));
        }
        let conversation = request.conversation.clone();
        if !self.terminals.subscribe(streamId, request)? {
            return Ok(());
        }
        for id in conversation.iter().filter(|id| self.terminals.find(id).is_some()) {
            self.convTails.ensure(self, id);
        }
        Ok(())
    }

    pub fn closeStream(&self, streamId: &str) {
        self.streams.closeStream(streamId);
    }
}
