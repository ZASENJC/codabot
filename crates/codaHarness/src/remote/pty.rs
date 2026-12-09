//! 连接层与终端层之间唯一的 PTY 接口：连接层（`connection`）按 [`PtySpec`] 打开远端 PTY 会话通道，
//! 终端层（`terminal`）经 [`PtyIo`] 读取输出并写入输入、调整尺寸。

use super::RemoteError;
use super::api::Launch;
use bytes::Bytes;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::mpsc;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 远端要运行的程序。
#[derive(Clone, Debug)]
pub enum PtyProgram {
    /// 普通终端：运行在小型 `sh` 包装里，程序退出或挂断时删除该终端的上传目录并保留程序退出码。
    Plain { terminalId: String },
    /// 已拼好的整条远端命令（受管 tmux 的新建或接入命令）。
    Command(String),
}

/// 打开 PTY 的参数。
#[derive(Clone, Debug)]
pub struct PtySpec {
    pub cols: u16,
    pub rows: u16,
    /// `shell`：登录 shell；`claudeCode` / `codex` / `agy`：在登录 shell 中运行对应 CLI，程序退出即通道结束。
    pub launch: Launch,
    /// 远端起始目录（缺省为登录目录；`Command` 程序已自带，忽略此项）。
    pub cwd: Option<String>,
    /// `TERM` 取值，固定 `xterm-256color`。
    pub term: &'static str,
    pub program: PtyProgram,
    /// `claudeCode` 以 `--session-id` 启动时使用的会话 id（设计 §5.3）。
    pub sessionId: Option<String>,
    /// `sessionId` 是要续接的已有会话（`claude --resume`），不是新建。
    pub resume: bool,
    /// `claudeCode` 追加的启动参数（`--model` / `--effort`，已校验，见 [`super::ptyChannel::claudeFlags`]）。
    pub claudeFlags: String,
    /// 远程联调的终端环境（新开普通终端时导出；附着已有会话时缺省）。
    pub link: Option<super::ptyChannel::LinkEnv>,
}

/// 远端 PTY 通道的输出事件（连接层须始终及时读空 SSH 通道，不得因终端层慢而阻塞连接读循环）。
#[derive(Clone, Debug)]
pub enum PtyEvent {
    /// 标准输出与标准错误（PTY 下二者合流）。
    Data(Bytes),
    /// 远端程序退出码（信号退出时为 `None`）。
    Exit(Option<u32>),
    /// 通道已关闭（含连接断开）；之后不再有事件。
    Closed,
}

/// 远端 PTY 通道的写入与控制。
pub trait PtyControl: Send + Sync {
    fn write(&self, data: Bytes) -> BoxFuture<'_, Result<(), RemoteError>>;
    fn resize(&self, cols: u16, rows: u16) -> BoxFuture<'_, Result<(), RemoteError>>;
    /// 关闭通道（发送 EOF 与 close）；重复调用无副作用。
    fn close(&self) -> BoxFuture<'_, ()>;
}

/// 已打开的 PTY 会话：通道关闭时连接层释放会话配额。
pub struct PtyIo {
    pub events: mpsc::Receiver<PtyEvent>,
    pub control: Arc<dyn PtyControl>,
}
