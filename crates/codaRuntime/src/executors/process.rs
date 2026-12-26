//! 受监管的子进程：参数数组启动，独占进程组或 Job，丢弃即终止整棵进程树。
use super::{failure, internal};
use coda_contracts::HostFailure;
use coda_core::supervisor::processGroup;
use std::{
    io::{self, Read},
    process::{Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

#[cfg(unix)]
pub(crate) struct Owned(processGroup::ShellChild);

#[cfg(windows)]
enum WinProcess {
    Child(std::process::Child),
    Raw(std::os::windows::io::OwnedHandle),
}

#[cfg(windows)]
impl WinProcess {
    fn exited(&mut self) -> io::Result<bool> {
        match self {
            Self::Child(child) => Ok(child.try_wait()?.is_some()),
            Self::Raw(handle) => {
                use std::os::windows::io::AsRawHandle;
                use windows_sys::Win32::{
                    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
                    System::Threading::WaitForSingleObject,
                };
                match unsafe { WaitForSingleObject(handle.as_raw_handle() as _, 0) } {
                    WAIT_OBJECT_0 => Ok(true),
                    WAIT_TIMEOUT => Ok(false),
                    _ => Err(io::Error::last_os_error()),
                }
            }
        }
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        match self {
            Self::Child(child) => child.wait(),
            Self::Raw(handle) => {
                use std::os::windows::{io::AsRawHandle, process::ExitStatusExt};
                use windows_sys::Win32::{
                    Foundation::WAIT_OBJECT_0,
                    System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
                };
                let raw = handle.as_raw_handle() as _;
                if unsafe { WaitForSingleObject(raw, INFINITE) } != WAIT_OBJECT_0 {
                    return Err(io::Error::last_os_error());
                }
                let mut code = 0u32;
                if unsafe { GetExitCodeProcess(raw, &mut code) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(ExitStatus::from_raw(code))
            }
        }
    }
}

#[cfg(windows)]
pub(crate) struct Owned(WinProcess, processGroup::Group);

impl Owned {
    /// `command` 按值传入：启动后立即丢弃，宿主不再持有管道写端。
    pub fn spawn(mut command: Command) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        coda_core::linuxEnv::stripFlatpakLibraryPath(&mut command);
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
            Ok(Self(WinProcess::Child(child), group))
        }
    }

    /// 接管已加入 Job Object 的原生 Windows 进程句柄（如挂起启动后绑定的浏览器主进程）。
    #[cfg(windows)]
    pub fn fromWindowsProcess(
        processHandle: std::os::windows::io::OwnedHandle,
        group: processGroup::Group,
    ) -> Self {
        Self(WinProcess::Raw(processHandle), group)
    }

    pub fn exited(&mut self) -> io::Result<bool> {
        self.0.exited()
    }

    /// 清理残余后代并返回退出状态。
    #[cfg(unix)]
    pub fn finish(self) -> io::Result<ExitStatus> {
        self.0.finish()
    }

    #[cfg(windows)]
    pub fn finish(mut self) -> io::Result<ExitStatus> {
        self.1.terminate()?;
        let status = self.0.wait()?;
        self.waitJobDrained();
        Ok(status)
    }

    #[cfg(windows)]
    fn waitJobDrained(&self) {
        let until = Instant::now() + Duration::from_secs(2);
        while self.1.active().unwrap_or(false) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(windows)]
impl Drop for Owned {
    fn drop(&mut self) {
        let _ = self.1.terminate();
        let _ = self.0.wait();
        self.waitJobDrained();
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

/// 运行到退出。指定 `timeout` 且超时返回 504；为 `None` 时不设运行期限，仅由退出或丢弃终止进程树。
pub(crate) async fn run(
    mut command: Command,
    stdoutLimit: usize,
    timeout: impl Into<Option<Duration>>,
) -> Result<Output, HostFailure> {
    let timeout = timeout.into();
    let spawnFailed = |_| internal("无法启动本机程序");
    let (stdoutReader, stdoutWriter) = io::pipe().map_err(spawnFailed)?;
    let (stderrReader, stderrWriter) = io::pipe().map_err(spawnFailed)?;
    command.stdout(stdoutWriter).stderr(stderrWriter);
    let mut child = Owned::spawn(command).map_err(spawnFailed)?;
    let stdout = collect(stdoutReader, stdoutLimit);
    let stderr = collect(stderrReader, stderrWindow);
    let started = Instant::now();
    while !child.exited().map_err(|_| internal("无法读取子进程状态"))? {
        if timeout.is_some_and(|limit| started.elapsed() >= limit) {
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

pub(crate) enum StreamError {
    Cancelled,
    Timeout,
    Failed(HostFailure),
}

const maxStderrLineBytes: usize = 64 * 1024;

fn collectLines(
    mut reader: io::PipeReader,
    sender: mpsc::UnboundedSender<String>,
) -> oneshot::Receiver<(String, String)> {
    let (doneTx, doneRx) = oneshot::channel();
    std::thread::spawn(move || {
        let (mut head, mut tail) = (Vec::new(), Vec::new());
        let mut pending = Vec::new();
        let mut buffer = [0u8; 8 * 1024];
        let flush = |line: &mut Vec<u8>, sender: &mpsc::UnboundedSender<String>| {
            if !line.is_empty() {
                let text = String::from_utf8_lossy(line).into_owned();
                let _ = sender.send(text);
                line.clear();
            }
        };
        loop {
            let count = match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            let chunk = &buffer[..count];
            let keep = count.min(stderrWindow.saturating_sub(head.len()));
            head.extend_from_slice(&chunk[..keep]);
            tail.extend_from_slice(chunk);
            let excess = tail.len().saturating_sub(stderrWindow);
            tail.drain(..excess);
            for &byte in chunk {
                if byte == b'\n' || byte == b'\r' {
                    flush(&mut pending, &sender);
                } else if pending.len() < maxStderrLineBytes {
                    pending.push(byte);
                }
            }
        }
        flush(&mut pending, &sender);
        let _ = doneTx.send((
            String::from_utf8_lossy(&head).into_owned(),
            String::from_utf8_lossy(&tail).into_owned(),
        ));
    });
    doneRx
}

/// 流式运行子进程：实时按 `\r`/`\n` 分行回传 stderr，支持显式取消并保证退出后才返回。
/// `timeout` 为 `None` 时不设运行期限，仅由退出、取消或断开回收。
pub(crate) async fn runStreaming(
    mut command: Command,
    stdoutLimit: usize,
    timeout: Option<Duration>,
    cancel: CancellationToken,
    stderrLines: mpsc::UnboundedSender<String>,
) -> Result<Output, StreamError> {
    if cancel.is_cancelled() {
        return Err(StreamError::Cancelled);
    }
    let spawnFailed = |_| StreamError::Failed(internal("无法启动本机程序"));
    let (stdoutReader, stdoutWriter) = io::pipe().map_err(spawnFailed)?;
    let (stderrReader, stderrWriter) = io::pipe().map_err(spawnFailed)?;
    command.stdout(stdoutWriter).stderr(stderrWriter);
    let mut child = Owned::spawn(command).map_err(spawnFailed)?;
    let stdout = collect(stdoutReader, stdoutLimit);
    let stderr = collectLines(stderrReader, stderrLines);
    let started = Instant::now();
    loop {
        if cancel.is_cancelled() {
            let _ = tokio::task::spawn_blocking(move || drop(child)).await;
            return Err(StreamError::Cancelled);
        }
        if child
            .exited()
            .map_err(|_| StreamError::Failed(internal("无法读取子进程状态")))?
        {
            break;
        }
        if timeout.is_some_and(|limit| started.elapsed() >= limit) {
            let _ = tokio::task::spawn_blocking(move || drop(child)).await;
            return Err(StreamError::Timeout);
        }
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                let _ = tokio::task::spawn_blocking(move || drop(child)).await;
                return Err(StreamError::Cancelled);
            }
            _ = tokio::time::sleep(Duration::from_millis(15)) => {}
        }
    }
    let status = tokio::task::spawn_blocking(move || child.finish())
        .await
        .map_err(|_| StreamError::Failed(internal("无法回收子进程")))?
        .map_err(|_| StreamError::Failed(internal("无法回收子进程")))?;
    let lost = |_| StreamError::Failed(internal("无法读取子进程输出"));
    let (stdout, _, stdoutTruncated) = stdout.await.map_err(lost)?;
    let (stderrHead, stderrTail) = stderr.await.map_err(lost)?;
    Ok(Output {
        status,
        stdout,
        stdoutTruncated,
        stderrHead,
        stderrTail,
    })
}
