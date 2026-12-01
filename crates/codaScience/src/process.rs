use crate::error::{ScienceError, ScienceResult};
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
use coda_core::supervisor::processGroup;
use std::{
    process::{Command, ExitStatus},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

pub const maxProcessOutputBytes: usize = 64 * 1024;

pub struct ProcessOutput {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
    pub stdoutTruncated: bool,
    pub stderrTruncated: bool,
}

pub fn applySanitizedBaseEnv(command: &mut Command) {
    command.env_clear();
    for key in [
        "PATH",
        "HOME",
        "USERPROFILE",
        "TMPDIR",
        "TEMP",
        "TMP",
        "LANG",
        "LC_ALL",
        "SYSTEMROOT",
        "SystemRoot",
        "WINDIR",
        "COMSPEC",
    ] {
        if let Some(val) = std::env::var_os(key) {
            command.env(key, val);
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
mod desktop {
    use super::*;
    use std::{
        io::{self, Read},
        process::Stdio,
        time::Instant,
    };
    use tokio::sync::oneshot;

    #[cfg(unix)]
    struct OwnedChild(processGroup::ShellChild);

    #[cfg(windows)]
    struct OwnedChild(std::process::Child, processGroup::Group);

    #[cfg(windows)]
    impl Drop for OwnedChild {
        fn drop(&mut self) {
            let _ = self.1.terminate();
            let _ = self.0.wait();
        }
    }

    impl OwnedChild {
        fn spawn(mut command: Command) -> io::Result<Self> {
            command.stdin(Stdio::null());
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

        fn exited(&mut self) -> io::Result<bool> {
            #[cfg(unix)]
            {
                self.0.exited()
            }
            #[cfg(windows)]
            {
                Ok(self.0.try_wait()?.is_some())
            }
        }

        fn finish(self) -> io::Result<ExitStatus> {
            #[cfg(unix)]
            {
                self.0.finish()
            }
            #[cfg(windows)]
            {
                let mut this = self;
                this.1.terminate()?;
                this.0.wait()
            }
        }
    }

    fn readBoundedPipe(
        mut reader: io::PipeReader,
        limit: usize,
    ) -> oneshot::Receiver<(Vec<u8>, bool)> {
        let (tx, rx) = oneshot::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 8 * 1024];
            let mut truncated = false;
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let keep = n.min(limit.saturating_sub(buf.len()));
                        buf.extend_from_slice(&chunk[..keep]);
                        if keep < n {
                            truncated = true;
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let _ = tx.send((buf, truncated));
        });
        rx
    }

    pub async fn run(
        mut command: Command,
        timeout: Duration,
        outputLimit: usize,
        cancel: &CancellationToken,
    ) -> ScienceResult<ProcessOutput> {
        if cancel.is_cancelled() {
            return Err(ScienceError::cancelled());
        }
        let (stdoutReader, stdoutWriter) =
            io::pipe().map_err(|err| ScienceError::internal(format!("创建子进程管道失败：{err}")))?;
        let (stderrReader, stderrWriter) =
            io::pipe().map_err(|err| ScienceError::internal(format!("创建子进程管道失败：{err}")))?;
        command.stdout(stdoutWriter).stderr(stderrWriter);

        let mut child = OwnedChild::spawn(command)
            .map_err(|err| ScienceError::unavailable(format!("启动受监管子进程失败：{err}")))?;
        let stdoutRx = readBoundedPipe(stdoutReader, outputLimit);
        let stderrRx = readBoundedPipe(stderrReader, outputLimit);
        let deadline = Instant::now() + timeout;

        loop {
            if cancel.is_cancelled() {
                let _ = tokio::task::spawn_blocking(move || drop(child)).await;
                return Err(ScienceError::cancelled());
            }
            if child
                .exited()
                .map_err(|err| ScienceError::internal(format!("读取子进程状态失败：{err}")))?
            {
                break;
            }
            if Instant::now() >= deadline {
                let _ = tokio::task::spawn_blocking(move || drop(child)).await;
                return Err(ScienceError::timeout(format!(
                    "子进程执行超时（{} 秒）",
                    timeout.as_secs()
                )));
            }
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    let _ = tokio::task::spawn_blocking(move || drop(child)).await;
                    return Err(ScienceError::cancelled());
                }
                _ = tokio::time::sleep(Duration::from_millis(15)) => {}
            }
        }

        let status = tokio::task::spawn_blocking(move || child.finish())
            .await
            .map_err(|_| ScienceError::internal("回收子进程任务失败"))?
            .map_err(|err| ScienceError::internal(format!("回收子进程失败：{err}")))?;

        let (stdoutBytes, stdoutTruncated) = stdoutRx
            .await
            .map_err(|_| ScienceError::internal("读取子进程 stdout 失败"))?;
        let (stderrBytes, stderrTruncated) = stderrRx
            .await
            .map_err(|_| ScienceError::internal("读取子进程 stderr 失败"))?;

        Ok(ProcessOutput {
            status,
            stdout: String::from_utf8_lossy(&stdoutBytes).into_owned(),
            stderr: String::from_utf8_lossy(&stderrBytes).into_owned(),
            stdoutTruncated,
            stderrTruncated,
        })
    }
}

pub async fn runSupervisedProcess(
    command: Command,
    timeout: Duration,
    outputLimit: usize,
    cancel: &CancellationToken,
) -> ScienceResult<ProcessOutput> {
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    {
        desktop::run(command, timeout, outputLimit, cancel).await
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = (command, timeout, outputLimit, cancel);
        Err(ScienceError::forbidden("当前平台不支持受监管桌面子进程执行"))
    }
}
