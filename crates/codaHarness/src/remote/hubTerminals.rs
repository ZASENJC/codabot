//! [`RemoteHub`] 的终端与事件流方法（路由 `/terminals*`、`/events*`）。

use super::api::{
    CloseMode, History, InputAck, OpenTerminal, Persistence, Resize, Subscribe, TerminalInput, TerminalList, TerminalView,
};
use super::pty::PtySpec;
use super::terminal::{TerminalSpec, validateSize};
use super::{RemoteError, RemoteHub};
use bytes::Bytes;
use tokio::sync::mpsc;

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

    pub async fn openTerminal(&self, request: OpenTerminal) -> Result<TerminalView, RemoteError> {
        if request.persistence == Persistence::Tmux {
            return Err(RemoteError::bad("tmux 持久会话需 H1a-2 才支持，请先使用普通终端"));
        }
        validateSize(request.cols, request.rows)?;
        let spec = PtySpec {
            cols: request.cols,
            rows: request.rows,
            launch: request.launch,
            cwd: request.cwd,
            term: "xterm-256color",
        };
        let io = self.connections.openPty(&request.hostId, spec).await?;
        let terminal = self.terminals.adopt(
            TerminalSpec {
                hostId: request.hostId,
                launch: request.launch,
                persistence: request.persistence,
                cols: request.cols,
                rows: request.rows,
                title: request.title,
            },
            io,
        );
        Ok(terminal.view())
    }

    /// 关闭并移除终端：普通终端结束远端进程；tmux 终端 `detach`（缺省）只断开侧边栏，`kill` 结束远端会话（H1a-2 工作包 E 实现 tmux 分支）。
    pub async fn closeTerminal(&self, terminalId: &str, mode: Option<CloseMode>) -> Result<(), RemoteError> {
        let _ = mode;
        self.terminals.remove(terminalId).await
    }

    /// `GET /terminals/:terminalId/history`：tmux 可见屏幕之上的历史（H1a-2 工作包 E 实现）。
    pub async fn history(&self, terminalId: &str) -> Result<History, RemoteError> {
        let _ = terminalId;
        todo!("H1a-2 工作包 E")
    }

    pub async fn input(&self, terminalId: &str, input: TerminalInput) -> Result<InputAck, RemoteError> {
        self.terminals.get(terminalId)?.input(input).await
    }

    pub async fn resize(&self, terminalId: &str, size: Resize) -> Result<(), RemoteError> {
        self.terminals.get(terminalId)?.resize(size.cols, size.rows).await
    }

    pub fn openStream(&self) -> EventStream {
        let (streamId, lines) = self.streams.openStream();
        EventStream { streamId, lines }
    }

    pub fn subscribe(&self, streamId: &str, request: Subscribe) -> Result<(), RemoteError> {
        self.terminals.subscribe(streamId, request)
    }

    pub fn closeStream(&self, streamId: &str) {
        self.streams.closeStream(streamId);
    }
}
