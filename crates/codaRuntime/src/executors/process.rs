//! 受监管的子进程：参数数组启动，独占进程组或 Job，丢弃即终止整棵进程树。
use super::{failure, internal};
use coda_contracts::HostFailure;
use coda_core::supervisor::processGroup;
use std::{
    io::{self, Read},
    process::{Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

#[cfg(unix)]
pub(crate) struct Owned(processGroup::ShellChild);

// ACT: Windows 上进程启动后才加入 Job，浏览器极早派生的后代理论上可能漏出；
// 需要收紧时改用挂起启动（终端的 `ShellChild` 做法）并在加入后恢复主线程。
#[cfg(windows)]
pub(crate) struct Owned(std::process::Child, processGroup::Group);

impl Owned {
    /// `command` 按值传入：启动后立即丢弃，宿主不再持有管道写端。
    pub fn spawn(mut command: Command) -> io::Result<Self> {
        command.stdin(Stdio::null());
        // FFREPORT 即使没有 -report 也会让 ffmpeg 写日志，不能继承到媒体子进程。
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().eq_ignore_ascii_case("FFREPORT") {
                command.env_remove(key);
            }
        }
        #[cfg(unix)]
        {
            processGroup::ShellChild::spawn(&mut command).map(Self)
        }
        #[cfg(windows)]
        {
            let (child, group) = processGroup::Group::spawn(&mut command)?;
            Ok(Self(child, group))
        }
    }

    pub fn exited(&mut self) -> io::Result<bool> {
        #[cfg(unix)]
        {
            self.0.exited()
        }
        #[cfg(windows)]
        {
            Ok(self.0.try_wait()?.is_some())
        }
    }

    /// 清理残余后代并返回退出状态。
    #[cfg(unix)]
    pub fn finish(self) -> io::Result<ExitStatus> {
        self.0.finish()
    }

    #[cfg(windows)]
    pub fn finish(mut self) -> io::Result<ExitStatus> {
        self.1.terminate()?;
        self.0.wait()
    }
}

#[cfg(windows)]
impl Drop for Owned {
    fn drop(&mut self) {
        let _ = self.1.terminate();
        let _ = self.0.wait();
    }
}

pub(crate) struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stdoutTruncated: bool,
    /// stderr 的开头（编解码信息）与结尾（错误信息）。
    pub stderrHead: String,
    pub stderrTail: String,
}

const stderrWindow: usize = 64 * 1024;

fn collect(
    mut reader: io::PipeReader,
    limit: usize,
) -> oneshot::Receiver<(Vec<u8>, Vec<u8>, bool)> {
    let (sender, receiver) = oneshot::channel();
    std::thread::spawn(move || {
        let (mut head, mut tail, mut truncated) = (Vec::new(), Vec::new(), false);
        let mut buffer = [0u8; 16 * 1024];
        loop {
            let count = match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            let keep = count.min(limit.saturating_sub(head.len()));
            head.extend_from_slice(&buffer[..keep]);
            truncated |= keep < count;
            tail.extend_from_slice(&buffer[..count]);
            let excess = tail.len().saturating_sub(stderrWindow);
            tail.drain(..excess);
        }
        let _ = sender.send((head, tail, truncated));
    });
    receiver
}

/// 运行到退出。超过 `timeout` 返回 504；丢弃返回的 future 同样终止进程树。
pub(crate) async fn run(
    mut command: Command,
    stdoutLimit: usize,
    timeout: Duration,
) -> Result<Output, HostFailure> {
    let spawnFailed = |_| internal("无法启动本机程序");
    let (stdoutReader, stdoutWriter) = io::pipe().map_err(spawnFailed)?;
    let (stderrReader, stderrWriter) = io::pipe().map_err(spawnFailed)?;
    command.stdout(stdoutWriter).stderr(stderrWriter);
    let mut child = Owned::spawn(command).map_err(spawnFailed)?;
    let stdout = collect(stdoutReader, stdoutLimit);
    let stderr = collect(stderrReader, stderrWindow);
    let started = Instant::now();
    while !child.exited().map_err(|_| internal("无法读取子进程状态"))? {
        if started.elapsed() >= timeout {
            return Err(failure(504, "TIMEOUT", "本机程序执行超时"));
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    // finish 会轮询等待后代退出，放到阻塞线程。超时与取消路径仍在 drop 时同步终止，
    // 保证调用方清理半成品时进程已经结束。
    let status = tokio::task::spawn_blocking(move || child.finish())
        .await
        .map_err(|_| internal("无法回收子进程"))?
        .map_err(|_| internal("无法回收子进程"))?;
    let lost = |_| internal("无法读取子进程输出");
    let (stdout, _, stdoutTruncated) = stdout.await.map_err(lost)?;
    let (stderrHead, stderrTail, _) = stderr.await.map_err(lost)?;
    Ok(Output {
        status,
        stdout,
        stdoutTruncated,
        stderrHead: String::from_utf8_lossy(&stderrHead).into_owned(),
        stderrTail: String::from_utf8_lossy(&stderrTail).into_owned(),
    })
}
