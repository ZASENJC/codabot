//! ACP 子进程跨平台托管：复用 `coda_core::supervisor::processGroup`（Unix 守护进程组 / Windows Job Object），
//! 确保桌面退出或异常崩溃时不遗留僵尸 ACP 内核进程（`A-D3`）。

use super::agy::augmentedPathEnv;
use parking_lot::Mutex;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const maxStderrBytes: usize = 32 * 1024;
const shutdownGraceTimeout: Duration = Duration::from_secs(2);
#[cfg(target_os = "linux")]
const shutdownTermTimeout: Duration = Duration::from_millis(1500);

/// 构造外部内核子进程的默认 `PATH`：目标二进制所在目录优先，随后接全量补齐的用户搜索目录。
#[cfg(target_os = "linux")]
fn pathForBinary(binary: &Path) -> std::ffi::OsString {
    let base = augmentedPathEnv();
    let Some(parent) = binary.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return base;
    };
    let mut dirs: Vec<std::path::PathBuf> = vec![parent.to_path_buf()];
    for dir in std::env::split_paths(&base) {
        if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs).unwrap_or(base)
}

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

    #[cfg(target_os = "linux")]
    fn waitExited(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            match self.exited() {
                Ok(true) | Err(_) => return true,
                Ok(false) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                Ok(false) => return false,
            }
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
    if kernelHeld(binary) || args.first().is_some_and(|first| kernelHeld(Path::new(first))) {
        return Err(io::Error::new(io::ErrorKind::ResourceBusy, "内核正在更新，请稍后再试"));
    }
    let (outRead, outWrite) = io::pipe()?;
    let (errRead, errWrite) = io::pipe()?;
    let mut owned = {
        let mut cmd = Command::new(binary);
        #[cfg(target_os = "linux")]
        let defaultPath = {
            coda_core::linuxEnv::stripFlatpakLibraryPath(&mut cmd);
            pathForBinary(binary)
        };
        #[cfg(not(target_os = "linux"))]
        let defaultPath = augmentedPathEnv();
        cmd.args(args)
            .env("PATH", defaultPath)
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

/// 执行安装类命令：逐行回调 stdout 与 stderr，可随时取消，超时或取消都回收整个进程组。
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub fn runStreamedCommand(
    binary: &Path,
    args: &[String],
    env: &[(String, String)],
    cwd: Option<&Path>,
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
    onLine: Arc<dyn Fn(&str) + Send + Sync>,
) -> io::Result<bool> {
    let (outRead, outWrite) = io::pipe()?;
    let errWrite = outWrite.try_clone()?;
    let mut owned = {
        let mut cmd = Command::new(binary);
        #[cfg(target_os = "linux")]
        let defaultPath = {
            coda_core::linuxEnv::stripFlatpakLibraryPath(&mut cmd);
            pathForBinary(binary)
        };
        #[cfg(not(target_os = "linux"))]
        let defaultPath = augmentedPathEnv();
        cmd.args(args)
            .env("PATH", defaultPath)
            .envs(env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::null())
            .stdout(outWrite)
            .stderr(errWrite);
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        OwnedChild::spawn(&mut cmd)?
    };
    let reader = thread::spawn(move || {
        let mut reader = BufReader::new(outRead);
        let mut line = Vec::new();
        loop {
            line.clear();
            // 单行上限 16 KB：异常输出不会撑大内存，超出部分按下一行处理。
            match reader.by_ref().take(16 * 1024).read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => onLine(String::from_utf8_lossy(&line).trim_end()),
            }
        }
    });
    let deadline = Instant::now() + timeout;
    let stopped = loop {
        if owned.exited()? {
            break None;
        }
        if cancelled() {
            break Some(io::ErrorKind::Interrupted);
        }
        if Instant::now() >= deadline {
            break Some(io::ErrorKind::TimedOut);
        }
        thread::sleep(Duration::from_millis(50));
    };
    let success = if stopped.is_some() {
        owned.terminate();
        false
    } else {
        #[cfg(unix)]
        {
            owned.0.finish().map(|status| status.success()).unwrap_or(false)
        }
        #[cfg(windows)]
        {
            let status = owned.0.wait().map(|status| status.success()).unwrap_or(false);
            drop(owned);
            status
        }
    };
    // 安装程序可能留下脱离进程组、仍占着输出管道的后台进程：最多再等 2 秒，不为它卡住任务。
    let drained = Instant::now() + Duration::from_secs(2);
    while !reader.is_finished() && Instant::now() < drained {
        thread::sleep(Duration::from_millis(20));
    }
    match stopped {
        Some(kind) => Err(io::Error::from(kind)),
        None => Ok(success),
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
pub fn runStreamedCommand(
    _binary: &Path,
    _args: &[String],
    _env: &[(String, String)],
    _cwd: Option<&Path>,
    _timeout: Duration,
    _cancelled: &dyn Fn() -> bool,
    _onLine: Arc<dyn Fn(&str) + Send + Sync>,
) -> io::Result<bool> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// 本应用里在跑的内核进程（程序与首个参数），以及正在被替换的程序。Harness 与 Bot 各有中枢，统一在这里核对；
/// 两者同一把锁，检查与登记一次完成，替换期间不会有新进程从旧目录启动。
#[derive(Default)]
struct KernelUse {
    live: Vec<(u64, PathBuf, PathBuf)>,
    held: Vec<(u64, Vec<PathBuf>)>,
}
static kernelUse: Mutex<KernelUse> = Mutex::new(KernelUse { live: Vec::new(), held: Vec::new() });
static nextKernelId: AtomicU64 = AtomicU64::new(1);

fn underAny(roots: &[PathBuf], program: &Path, first: &Path) -> bool {
    roots.iter().any(|root| program.starts_with(root) || first.starts_with(root))
}

/// 替换程序文件期间持有；释放后才允许再启动。
pub struct KernelHold(u64);

impl Drop for KernelHold {
    fn drop(&mut self) {
        kernelUse.lock().held.retain(|(id, _)| *id != self.0);
    }
}

/// 占住 `roots`（目录或可执行文件）；还有内核进程从里面启动时返回 `None`。
pub fn holdKernel(roots: Vec<PathBuf>) -> Option<KernelHold> {
    let mut state = kernelUse.lock();
    if state.live.iter().any(|(_, program, first)| underAny(&roots, program, first)) {
        return None;
    }
    let id = nextKernelId.fetch_add(1, Ordering::Relaxed);
    state.held.push((id, roots));
    Some(KernelHold(id))
}

/// 程序正在被替换。探测遇到时沿用上次结果，不去运行写到一半的文件。
pub fn kernelHeld(binary: &Path) -> bool {
    kernelUse.lock().held.iter().any(|(_, roots)| underAny(roots, binary, binary))
}

/// 登记一个将要启动的内核进程；程序正在被替换时拒绝。析构即注销。
struct KernelLive(u64);

impl KernelLive {
    fn enter(program: &Path, first: PathBuf) -> io::Result<Self> {
        let mut state = kernelUse.lock();
        if state.held.iter().any(|(_, roots)| underAny(roots, program, &first)) {
            return Err(io::Error::new(io::ErrorKind::ResourceBusy, "内核正在更新，请稍后再试"));
        }
        let id = nextKernelId.fetch_add(1, Ordering::Relaxed);
        state.live.push((id, program.to_path_buf(), first));
        Ok(Self(id))
    }
}

impl Drop for KernelLive {
    fn drop(&mut self) {
        kernelUse.lock().live.retain(|(id, _, _)| *id != self.0);
    }
}

/// 常驻 ACP 内核托管进程：行级 JSON-RPC `stdin`/`stdout` 与有界 `stderr` 环形缓冲。
pub struct ManagedAcpProcess {
    stdinTx: Mutex<Option<std::sync::mpsc::Sender<String>>>,
    stderrTail: Arc<Mutex<Vec<u8>>>,
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    child: Mutex<Option<OwnedChild>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    live: Mutex<Option<KernelLive>>,
}

impl ManagedAcpProcess {
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    pub fn spawn(
        binary: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: Option<&Path>,
    ) -> io::Result<(Self, mpsc::UnboundedReceiver<String>)> {
        let live = KernelLive::enter(binary, args.first().map(PathBuf::from).unwrap_or_default())?;
        let (childIn, mut hostIn) = io::pipe()?;
        let (hostOut, childOut) = io::pipe()?;
        let (mut hostErr, childErr) = io::pipe()?;

        let owned = {
            let mut cmd = Command::new(binary);
            #[cfg(target_os = "linux")]
            let defaultPath = {
                coda_core::linuxEnv::stripFlatpakLibraryPath(&mut cmd);
                pathForBinary(binary)
            };
            #[cfg(not(target_os = "linux"))]
            let defaultPath = augmentedPathEnv();
            cmd.args(args)
                .env("PATH", defaultPath)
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
                live: Mutex::new(Some(live)),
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
        // 先关闭 stdin，让子进程优雅收到 EOF 并留出短暂宽限期；
        // Linux 下若仍未退出先向进程组发送 SIGTERM 让外部内核刷盘并清理自身子进程，再回退强杀整组 / Job Object。
        self.stdinTx.lock().take();
        #[cfg(target_os = "linux")]
        if let Some(mut child) = self.child.lock().take() {
            let exited = child.waitExited(shutdownGraceTimeout);
            if !exited {
                let _ = child.0.interrupt();
                let _ = child.waitExited(shutdownTermTimeout);
            }
            child.terminate();
        }
        #[cfg(all(not(target_os = "linux"), any(target_os = "windows", target_os = "macos")))]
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
        self.live.lock().take();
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
