//! 结构化短命令通道（设计 §4.1 第 2 类）：短生命周期 `exec`，供探针、`tmux` 管理、`capture-pane`、
//! 上传目录清扫与痕迹统计使用，不干扰 TUI 画面。读取方始终及时读空通道（输出超限后继续读但丢弃）。

use super::RemoteError;
use bytes::Bytes;
use russh::client::Msg;
use russh::{Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf};
use std::time::Duration;

/// 短命令选项。
pub(crate) struct ExecOptions {
    /// 整条命令（含排队等待配额）的时限。
    pub timeout: Duration,
    /// stdout 与 stderr 各自保留的最大字节数，超出部分读取后丢弃。
    pub maxOutput: usize,
    /// 写入 stdin 后发送 EOF；缺省时直接 EOF。
    pub stdin: Option<Bytes>,
}

impl Default for ExecOptions {
    fn default() -> Self {
        Self { timeout: Duration::from_secs(15), maxOutput: 1024 * 1024, stdin: None }
    }
}

/// 短命令结果。
pub(crate) struct ExecOutput {
    /// 远端退出码；被信号结束或服务器未报告时为 `None`。
    pub exitStatus: Option<u32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// 任一输出超出 `maxOutput` 被截断。
    pub truncated: bool,
}

impl ExecOutput {
    pub(crate) fn success(&self) -> bool {
        self.exitStatus == Some(0)
    }

    pub(crate) fn stdoutText(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
}

pub(crate) fn execTimeout() -> RemoteError {
    RemoteError::new(504, None, "远端命令超时")
}

fn execFailed(message: &str) -> RemoteError {
    RemoteError::new(502, Some("CONNECT_FAILED"), message)
}

/// 在已打开的会话通道上执行命令并收集输出；超时则关闭通道。
pub(super) async fn run(channel: Channel<Msg>, command: &str, options: &ExecOptions, timeout: Duration) -> Result<ExecOutput, RemoteError> {
    let (mut read, write) = channel.split();
    let result = tokio::time::timeout(timeout, drive(&mut read, &write, command, options)).await;
    match result {
        Ok(output) => output,
        Err(_) => {
            let _ = write.close().await;
            Err(execTimeout())
        }
    }
}

async fn drive(read: &mut ChannelReadHalf, write: &ChannelWriteHalf<Msg>, command: &str, options: &ExecOptions) -> Result<ExecOutput, RemoteError> {
    write.exec(true, command).await.map_err(|_| execFailed("启动远端命令失败"))?;
    if let Some(stdin) = &options.stdin {
        write.data_bytes(stdin.clone()).await.map_err(|_| execFailed("写入远端命令输入失败"))?;
    }
    let _ = write.eof().await;
    let mut output = ExecOutput { exitStatus: None, stdout: Vec::new(), stderr: Vec::new(), truncated: false };
    loop {
        match read.wait().await {
            Some(ChannelMsg::Data { data }) => append(&mut output.stdout, &data, options.maxOutput, &mut output.truncated),
            Some(ChannelMsg::ExtendedData { data, ext: 1 }) => append(&mut output.stderr, &data, options.maxOutput, &mut output.truncated),
            Some(ChannelMsg::ExitStatus { exit_status }) => output.exitStatus = Some(exit_status),
            Some(ChannelMsg::Failure) => return Err(execFailed("服务器拒绝执行命令")),
            Some(ChannelMsg::Close) | None => break,
            Some(_) => {}
        }
    }
    Ok(output)
}

fn append(buffer: &mut Vec<u8>, data: &[u8], limit: usize, truncated: &mut bool) {
    let room = limit.saturating_sub(buffer.len());
    if data.len() > room {
        *truncated = true;
    }
    buffer.extend_from_slice(&data[..data.len().min(room)]);
}
