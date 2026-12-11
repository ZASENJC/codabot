//! ACP 子进程跨平台托管：复用 `coda_core::supervisor::processGroup`（Unix 守护进程组 / Windows Job Object），
//! 确保桌面退出或异常崩溃时不遗留僵尸 ACP 内核进程（`A-D3`）。

use super::agy::augmentedPathEnv;
use parking_lot::Mutex;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const maxStderrBytes: usize = 32 * 1024;
const shutdownGraceTimeout: Duration = Duration::from_secs(2);

#[cfg(all(unix, any(target_os = "macos", target_os = "linux")))]
struct OwnedChild(coda_core::supervisor::processGroup::ShellChild);

#[cfg(windows)]
struct OwnedChild(std::process::Child, coda_core::supervisor::processGroup::Group);

#[cfg(windows)]
impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.1.terminate();
        let _ = self.0.wait();
    }
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
impl OwnedChild {
    fn spawn(command: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        {
            coda_core::supervisor::processGroup::ShellChild::spawn(command).map(Self)
        }
        #[cfg(windows)]
        {
            let (child, group) = coda_core::supervisor::processGroup::Group::spawn(command)?;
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

    fn terminate(self) {
        #[cfg(unix)]
        {
            let _ = self.0.finish();
        }
        #[cfg(windows)]
        {
            drop(self);
        }
    }
}

pub struct QuickOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// 执行短时只读探测命令（如 `agy --version` / `agy acp --help`），带硬超时与进程组回收。
pub fn runQuickCommand(binary: &Path, args: &[&str], timeout: Duration) -> io::Result<QuickOutput> {
    runQuickCommandEnv(binary, args, &[], timeout)
}

/// 同 [`runQuickCommand`]，并给子进程追加环境变量（后者覆盖默认补齐的 `PATH`，如 `dsh` 需要 `node` 在 `PATH` 上）。
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub fn runQuickCommandEnv(
    binary: &Path,
    args: &[&str],
    env: &[(String, String)],
    timeout: Duration,
) -> io::Result<QuickOutput> {
    let (outRead, outWrite) = io::pipe()?;
    let (errRead, errWrite) = io::pipe()?;
    let mut owned = {
        let mut cmd = Command::new(binary);
        cmd.args(args)
            .env("PATH", augmentedPathEnv())
            .envs(env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::null())
            .stdout(outWrite)
            .stderr(errWrite);
        OwnedChild::spawn(&mut cmd)?
    };
    let outThread = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = outRead.take(64 * 1024).read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });
    let errThread = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = errRead.take(64 * 1024).read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    let deadline = Instant::now() + timeout;
    let timedOut = loop {
        if owned.exited()? {
            break false;
        }
        if Instant::now() >= deadline {
            break true;
        }
        thread::sleep(Duration::from_millis(20));
    };

    #[cfg(unix)]
    let success = if timedOut {
        owned.terminate();
        false
    } else {
        owned.0.finish().map(|s| s.success()).unwrap_or(false)
    };
    #[cfg(windows)]
    let success = if timedOut {
        owned.terminate();
        false
    } else {
        let status = owned.0.wait().map(|s| s.success()).unwrap_or(false);
        drop(owned);
        status
    };

    let stdout = outThread.join().unwrap_or_default();
    let stderr = errThread.join().unwrap_or_default();
    if timedOut {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "探测命令超时"));
    }
    Ok(QuickOutput {
        success,
        stdout,
        stderr,
    })
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
pub fn runQuickCommandEnv(
    _binary: &Path,
    _args: &[&str],
    _env: &[(String, String)],
    _timeout: Duration,
) -> io::Result<QuickOutput> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "当前平台不支持 ACP 子进程",
    ))
}

/// 常驻 ACP 内核托管进程：行级 JSON-RPC `stdin`/`stdout` 与有界 `stderr` 环形缓冲。
pub struct ManagedAcpProcess {
    stdinTx: Mutex<Option<std::sync::mpsc::Sender<String>>>,
    stderrTail: Arc<Mutex<Vec<u8>>>,
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    child: Mutex<Option<OwnedChild>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl ManagedAcpProcess {
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    pub fn spawn(
        binary: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: Option<&Path>,
    ) -> io::Result<(Self, mpsc::UnboundedReceiver<String>)> {
        let (childIn, mut hostIn) = io::pipe()?;
        let (hostOut, childOut) = io::pipe()?;
        let (mut hostErr, childErr) = io::pipe()?;

        let owned = {
            let mut cmd = Command::new(binary);
            cmd.args(args)
                .env("PATH", augmentedPathEnv())
                .envs(env.iter().map(|(key, value)| (key, value)))
                .stdin(childIn)
                .stdout(childOut)
                .stderr(childErr);
            if let Some(dir) = cwd
                && dir.is_dir()
            {
                cmd.current_dir(dir);
            }
            OwnedChild::spawn(&mut cmd)?
        };

        let (stdinTx, stdinRx) = std::sync::mpsc::channel::<String>();
        let writerThread = thread::Builder::new()
            .name("acpStdin".into())
            .spawn(move || {
                while let Ok(line) = stdinRx.recv() {
                    if hostIn.write_all(line.as_bytes()).is_err()
                        || hostIn.write_all(b"\n").is_err()
                        || hostIn.flush().is_err()
                    {
                        break;
                    }
                }
            })?;

        let (stdoutTx, stdoutRx) = mpsc::unbounded_channel::<String>();
        let readerThread = thread::Builder::new()
            .name("acpStdout".into())
            .spawn(move || {
                let mut reader = BufReader::new(hostOut);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) => break,
                        Ok(_) => {
                            let trimmed = line.trim_end_matches(['\r', '\n']);
                            if !trimmed.is_empty() && stdoutTx.send(trimmed.to_owned()).is_err() {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            })?;

        let stderrTail = Arc::new(Mutex::new(Vec::new()));
        let stderrBuf = stderrTail.clone();
        let errThread = thread::Builder::new()
            .name("acpStderr".into())
            .spawn(move || {
                let mut chunk = [0u8; 4096];
                while let Ok(n @ 1..) = hostErr.read(&mut chunk) {
                    let mut guard = stderrBuf.lock();
                    guard.extend_from_slice(&chunk[..n]);
                    if guard.len() > maxStderrBytes {
                        let excess = guard.len() - maxStderrBytes;
                        guard.drain(..excess);
                    }
                }
            })?;

        Ok((
            Self {
                stdinTx: Mutex::new(Some(stdinTx)),
                stderrTail,
                child: Mutex::new(Some(owned)),
                threads: Mutex::new(vec![writerThread, readerThread, errThread]),
            },
            stdoutRx,
        ))
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    pub fn spawn(
        _binary: &Path,
        _args: &[String],
        _env: &[(String, String)],
        _cwd: Option<&Path>,
    ) -> io::Result<(Self, mpsc::UnboundedReceiver<String>)> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "当前平台不支持 ACP 子进程",
        ))
    }

    pub fn sendLine(&self, line: String) -> Result<(), &'static str> {
        let guard = self.stdinTx.lock();
        let Some(tx) = guard.as_ref() else {
            return Err("ACP 进程已关闭");
        };
        tx.send(line).map_err(|_| "ACP 输入管道已断开")
    }

    pub fn stderrSummary(&self) -> String {
        let guard = self.stderrTail.lock();
        String::from_utf8_lossy(&guard).trim().to_owned()
    }

    pub fn shutdown(&self) {
        // 先关闭 stdin，让子进程优雅收到 EOF 并留出短暂宽限期，随后无条件清理整个进程组 / Job Object。
        self.stdinTx.lock().take();
        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
        if let Some(mut child) = self.child.lock().take() {
            let deadline = Instant::now() + shutdownGraceTimeout;
            loop {
                match child.exited() {
                    Ok(true) | Err(_) => break,
                    Ok(false) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                    Ok(false) => break,
                }
            }
            child.terminate();
        }
        let handles: Vec<JoinHandle<()>> = std::mem::take(&mut *self.threads.lock());
        for handle in handles {
            let _ = handle.join();
        }
    }
}

impl Drop for ManagedAcpProcess {
    fn drop(&mut self) {
        self.shutdown();
    }
}
