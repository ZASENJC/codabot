//! [`RemoteHub`] 的终端与事件流方法（路由 `/terminals*`、`/events*`）。
//! 骨架：由 H1a-1 工作包 B 实现（实现时删除下一行的 allow）。
#![allow(unused_variables)]

use super::api::{InputAck, OpenTerminal, Resize, Subscribe, TerminalInput, TerminalList, TerminalView};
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
        todo!("H1a-1 工作包 B")
    }

    pub async fn openTerminal(&self, request: OpenTerminal) -> Result<TerminalView, RemoteError> {
        todo!("H1a-1 工作包 B")
    }

    /// 关闭并移除终端（H1a-1 普通终端：结束远端进程）。
    pub async fn closeTerminal(&self, terminalId: &str) -> Result<(), RemoteError> {
        todo!("H1a-1 工作包 B")
    }

    pub async fn input(&self, terminalId: &str, input: TerminalInput) -> Result<InputAck, RemoteError> {
        todo!("H1a-1 工作包 B")
    }

    pub async fn resize(&self, terminalId: &str, size: Resize) -> Result<(), RemoteError> {
        todo!("H1a-1 工作包 B")
    }

    pub fn openStream(&self) -> EventStream {
        todo!("H1a-1 工作包 B")
    }

    pub fn subscribe(&self, streamId: &str, request: Subscribe) -> Result<(), RemoteError> {
        todo!("H1a-1 工作包 B")
    }

    pub fn closeStream(&self, streamId: &str) {
        todo!("H1a-1 工作包 B")
    }
}
