//! 在已认证连接上打开 PTY 会话通道，并把它包装成 [`PtyIo`]：读循环始终及时读空 SSH 通道，
//! 写入、改尺寸与关闭经 [`PtyControl`]。

use super::api::Launch;
use super::pty::{BoxFuture, PtyControl, PtyEvent, PtyIo, PtySpec};
use super::transport::ClientHandler;
use super::RemoteError;
use bytes::Bytes;
use russh::client::{Handle, Msg};
use russh::{ChannelMsg, ChannelReadHalf, ChannelWriteHalf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{mpsc, watch};

/// 读循环到终端层的事件队列容量。
/// 终端层来不及消费时，若读循环阻塞在 `send`，russh 的每通道队列会写满并把背压传到整条 TCP 连接，
/// 拖慢同一主机上的其他终端与后续的 SFTP；所以这里用大容量队列把「读空 SSH 通道」与「终端层处理速度」解耦。
/// 单个事件至多一个 SSH 包（32 KiB），4096 条足以吸收数 MiB 的突发输出。
const eventQueueCapacity: usize = 4096;

/// 通道打开失败的分类：`Refused` 为服务器拒绝开通道（配额用尽），其余为已翻译好的错误。
pub(super) enum OpenFail {
    Refused,
    Other(RemoteError),
}

fn failed(message: &str) -> OpenFail {
    OpenFail::Other(RemoteError::new(502, Some("CONNECT_FAILED"), message))
}

/// 单引号转义：`'` → `'\''`，使任意路径作为单个 shell 词安全传递。
pub(super) fn shellQuote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// 起始目录的 shell 片段：`~`、`~/x` 依赖远端 `$HOME` 展开，其余整体加引号。
fn cdPart(cwd: &str) -> String {
    let target = match cwd {
        "~" => "\"$HOME\"".to_owned(),
        c if c.starts_with("~/") => format!("\"$HOME\"/{}", shellQuote(&c[2..])),
        c => shellQuote(c),
    };
    format!("cd -- {target} 2>/dev/null || printf '无法进入目录，已停留在登录目录\\r\\n' >&2; ")
}

/// `shell` 且无起始目录时直接 `request_shell`；否则返回要 `exec` 的命令。
/// `claudeCode` / `codex` 经登录且交互式的 shell 运行，使 rc 文件里的 PATH 生效；程序退出即 shell 退出、通道结束。
fn launchCommand(spec: &PtySpec) -> Result<Option<String>, RemoteError> {
    let cwd = spec.cwd.as_deref().map(str::trim).filter(|c| !c.is_empty());
    if cwd.is_some_and(|c| c.chars().any(|ch| ch == '\0' || ch == '\n' || ch == '\r')) {
        return Err(RemoteError::bad("起始目录包含非法字符"));
    }
    let cd = cwd.map(cdPart).unwrap_or_default();
    let sh = "exec \"${SHELL:-/bin/sh}\" -l";
    Ok(match spec.launch {
        Launch::Shell if cwd.is_none() => None,
        Launch::Shell => Some(format!("{cd}{sh}")),
        Launch::ClaudeCode => Some(format!("{cd}{sh} -i -c claude")),
        Launch::Codex => Some(format!("{cd}{sh} -i -c codex")),
    })
}

struct ChannelControl {
    write: ChannelWriteHalf<Msg>,
    closed: AtomicBool,
    /// 本端发起关闭的信号：russh 在本端先发 `close` 后不会再向读端投递 `Close`，读循环必须靠它自行结束。
    closeSignal: watch::Sender<bool>,
}

impl PtyControl for ChannelControl {
    fn write(&self, data: Bytes) -> BoxFuture<'_, Result<(), RemoteError>> {
        Box::pin(async move { self.write.data_bytes(data).await.map_err(|_| RemoteError::new(409, Some("NOT_CONNECTED"), "远端通道已关闭")) })
    }

    fn resize(&self, cols: u16, rows: u16) -> BoxFuture<'_, Result<(), RemoteError>> {
        Box::pin(async move { self.write.window_change(u32::from(cols), u32::from(rows), 0, 0).await.map_err(|_| RemoteError::new(409, Some("NOT_CONNECTED"), "远端通道已关闭")) })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if self.closed.swap(true, Ordering::SeqCst) {
                return;
            }
            let _ = self.write.eof().await;
            let _ = self.write.close().await;
            let _ = self.closeSignal.send(true);
        })
    }
}

/// 打开会话通道、申请 PTY 并启动程序。`onClose` 在通道结束时调用一次（释放会话配额）。
pub(super) async fn open(handle: &Handle<ClientHandler>, spec: &PtySpec, onClose: Box<dyn FnOnce() + Send>) -> Result<PtyIo, OpenFail> {
    let command = launchCommand(spec).map_err(OpenFail::Other)?;
    let channel = handle.channel_open_session().await.map_err(|e| match e {
        russh::Error::ChannelOpenFailure(_) => OpenFail::Refused,
        _ => failed("打开远端会话通道失败"),
    })?;
    let (mut read, write) = channel.split();
    let mut early = Vec::new();
    write.request_pty(true, spec.term, u32::from(spec.cols), u32::from(spec.rows), 0, 0, &[]).await.map_err(|_| failed("申请远端终端失败"))?;
    awaitReply(&mut read, &mut early, "服务器拒绝分配终端").await?;
    match command {
        Some(cmd) => write.exec(true, cmd).await,
        None => write.request_shell(true).await,
    }
    .map_err(|_| failed("启动远端程序失败"))?;
    awaitReply(&mut read, &mut early, "服务器拒绝启动程序").await?;
    let (closeSignal, closeRx) = watch::channel(false);
    let control = Arc::new(ChannelControl { write, closed: AtomicBool::new(false), closeSignal });
    let (tx, rx) = mpsc::channel(eventQueueCapacity);
    tokio::spawn(pump(read, control.clone(), closeRx, tx, early, onClose));
    Ok(PtyIo { events: rx, control })
}

/// 等待请求的成功或失败回复；其间到达的输出先缓存，不丢。
async fn awaitReply(read: &mut ChannelReadHalf, early: &mut Vec<PtyEvent>, refused: &str) -> Result<(), OpenFail> {
    loop {
        match read.wait().await {
            Some(ChannelMsg::Success) => return Ok(()),
            Some(ChannelMsg::Failure) => return Err(failed(refused)),
            Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => early.push(PtyEvent::Data(data)),
            Some(ChannelMsg::Close) | None => return Err(failed("远端通道在启动时被关闭")),
            Some(_) => {}
        }
    }
}

/// 读循环：把通道消息转成 [`PtyEvent`]。终端层丢弃接收端时主动关闭通道。
async fn pump(
    mut read: ChannelReadHalf,
    control: Arc<ChannelControl>,
    mut closeRx: watch::Receiver<bool>,
    tx: mpsc::Sender<PtyEvent>,
    early: Vec<PtyEvent>,
    onClose: Box<dyn FnOnce() + Send>,
) {
    for event in early {
        if tx.send(event).await.is_err() {
            break;
        }
    }
    loop {
        let msg = tokio::select! {
            msg = read.wait() => msg,
            () = tx.closed() => {
                control.close().await;
                break;
            }
            () = async { let _ = closeRx.wait_for(|c| *c).await; } => break,
        };
        let event = match msg {
            Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => PtyEvent::Data(data),
            Some(ChannelMsg::ExitStatus { exit_status }) => PtyEvent::Exit(Some(exit_status)),
            Some(ChannelMsg::ExitSignal { .. }) => PtyEvent::Exit(None),
            Some(ChannelMsg::Close) | None => break,
            Some(_) => continue,
        };
        if tx.send(event).await.is_err() {
            control.close().await;
            break;
        }
    }
    let _ = tx.send(PtyEvent::Closed).await;
    onClose();
}
