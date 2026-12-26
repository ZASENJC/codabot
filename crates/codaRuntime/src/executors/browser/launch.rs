//! 查找并启动本机 Chromium 内核浏览器，每次使用独立临时 profile，经 `--remote-debugging-pipe` 匿名管道通信。
use super::super::{failure, internal, invalid, process::Owned};
use coda_contracts::HostFailure;
#[cfg(target_os = "linux")]
use std::{
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};
use std::{
    ffi::OsString,
    io::{self, PipeReader, PipeWriter, Read},
    path::{Path, PathBuf},
};
use tokio::{runtime::Handle, task::JoinHandle};

#[cfg(target_os = "linux")]
const stderrTailLimit: usize = 4096;
#[cfg(target_os = "linux")]
const stderrDrainWait: Duration = Duration::from_millis(100);

#[cfg(target_os = "linux")]
struct StderrTail {
    bytes: Mutex<Vec<u8>>,
    done: (Mutex<bool>, Condvar),
}

#[cfg(target_os = "linux")]
impl StderrTail {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            bytes: Mutex::new(Vec::new()),
            done: (Mutex::new(false), Condvar::new()),
        })
    }

    fn markDone(&self) {
        let (lock, cvar) = &self.done;
        let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
        *done = true;
        cvar.notify_all();
    }

    /// 短暂等待后台排空线程收尾，超时立即返回已收集内容，避免孙进程持有 stderr 写端时永久阻塞回收。
    fn waitBrief(&self, timeout: Duration) {
        let (lock, cvar) = &self.done;
        let deadline = Instant::now() + timeout;
        let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !*done {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let (next, result) = cvar
                .wait_timeout(done, remaining)
                .unwrap_or_else(|e| e.into_inner());
            done = next;
            if result.timed_out() {
                break;
            }
        }
    }
}

#[cfg(target_os = "linux")]
struct ProcessParts {
    owned: Owned,
    profile: tempfile::TempDir,
    stderrTail: Arc<StderrTail>,
}

/// 浏览器进程与临时 profile。释放顺序：先结束进程树，再删除 profile。
#[cfg(target_os = "linux")]
pub(super) struct Process(Option<ProcessParts>);

/// 浏览器进程与临时 profile。元组顺序即释放顺序：先结束进程树，再删除 profile。
#[cfg(not(target_os = "linux"))]
pub(super) struct Process(Option<(Owned, tempfile::TempDir)>);

#[cfg(target_os = "linux")]
impl Process {
    /// 浏览器主进程是否已退出（已回收或查询失败也算退出）；不阻塞。
    pub fn exited(&mut self) -> bool {
        self.0
            .as_mut()
            .is_none_or(|parts| parts.owned.exited().unwrap_or(true))
    }

    /// 等待子进程与删除 profile 都会阻塞，交给阻塞线程；返回值可用来等回收完成。
    pub fn reap(&mut self) -> Option<JoinHandle<()>> {
        let parts = self.0.take()?;
        let cleanup = move || {
            let ProcessParts {
                mut owned,
                profile,
                stderrTail,
            } = parts;
            let crashed = owned.exited().unwrap_or(false);
            let status = owned.finish().ok();
            if crashed {
                stderrTail.waitBrief(stderrDrainWait);
                let diag = formatStderrTail(&stderrTail);
                if !diag.is_empty() {
                    tracing::warn!(
                        exitCode = ?status.and_then(|s| s.code()),
                        stderr = %diag,
                        "受控浏览器进程异常退出"
                    );
                }
            }
            drop(profile);
        };
        match Handle::try_current() {
            Ok(runtime) => Some(runtime.spawn_blocking(cleanup)),
            Err(_) => {
                cleanup();
                None
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
impl Process {
    /// 浏览器主进程是否已退出（已回收或查询失败也算退出）；不阻塞。
    pub fn exited(&mut self) -> bool {
        self.0
            .as_mut()
            .is_none_or(|(owned, _)| owned.exited().unwrap_or(true))
    }

    /// 等待子进程与删除 profile 都会阻塞，交给阻塞线程；返回值可用来等回收完成。
    pub fn reap(&mut self) -> Option<JoinHandle<()>> {
        let parts = self.0.take()?;
        match Handle::try_current() {
            Ok(runtime) => Some(runtime.spawn_blocking(move || drop(parts))),
            Err(_) => {
                drop(parts);
                None
            }
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.reap();
    }
}

/// 宿主侧持有的 `--remote-debugging-pipe` 双向匿名管道端点。
pub(super) struct CdpPipe {
    pub reader: PipeReader, // 宿主读（对端为浏览器 fd 4）
    pub writer: PipeWriter, // 宿主写（对端为浏览器 fd 3）
}

fn usable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn candidates() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        ["PROGRAMFILES(X86)", "PROGRAMFILES", "LOCALAPPDATA"]
            .iter()
            .filter_map(std::env::var_os)
            .flat_map(|root| {
                [
                    "Microsoft\\Edge\\Application\\msedge.exe",
                    "Google\\Chrome\\Application\\chrome.exe",
                    "Chromium\\Application\\chrome.exe",
                ]
                .map(|name| PathBuf::from(&root).join(name))
            })
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        std::iter::once(PathBuf::from("/Applications"))
            .chain(std::env::home_dir().map(|home| home.join("Applications")))
            .flat_map(|root| {
                [
                    "Google Chrome.app/Contents/MacOS/Google Chrome",
                    "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
                    "Chromium.app/Contents/MacOS/Chromium",
                ]
                .map(|name| root.join(name))
            })
            .collect()
    }
    #[cfg(target_os = "linux")]
    {
        const pathNames: &[&str] = &[
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
            "microsoft-edge",
            "microsoft-edge-stable",
        ];
        // 仅自动探测原生浏览器与 Snap Chromium；Flatpak 导出脚本由 bwrap 隔离文件描述符，
        // 无法透传 `--remote-debugging-pipe` 依赖的裸 fd 3/4，不纳入自动候选。
        let mut list = Vec::new();
        let path = coda_core::linuxEnv::augmentedPath(None);
        for root in std::env::split_paths(&path).filter(|p| !p.as_os_str().is_empty()) {
            for name in pathNames {
                list.push(root.join(name));
            }
        }
        let snapChromium = PathBuf::from("/snap/bin/chromium");
        if !list.contains(&snapChromium) {
            list.push(snapChromium);
        }
        list
    }
}

fn executable(configured: Option<&Path>) -> Result<PathBuf, HostFailure> {
    match configured {
        Some(path) if !path.is_absolute() => Err(invalid("executablePath 必须是浏览器程序的绝对路径")),
        Some(path) if usable(path) => Ok(path.to_owned()),
        Some(_) => Err(invalid("浏览器程序不存在或不可执行，请检查 executablePath")),
        None => candidates().into_iter().find(|path| usable(path)).ok_or_else(|| {
            failure(
                424,
                "BROWSER_REQUIRED",
                "未找到 Chrome、Chromium 或 Edge，请先安装浏览器，或在工具配置中填写 executablePath",
            )
        }),
    }
}

fn buildArgs(profilePath: &Path, proxyUrl: Option<&str>) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "--headless=new",
        "--remote-debugging-pipe",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-blink-features=AutomationControlled",
        "--window-size=1280,800",
        "--screen-info={1280x800}",
        "--disable-background-networking",
        "--disable-background-timer-throttling",
        "--disable-backgrounding-occluded-windows",
        "--disable-renderer-backgrounding",
        "--disable-breakpad",
        "--disable-component-update",
        "--disable-default-apps",
        "--disable-extensions",
        "--disable-sync",
        "--metrics-recording-only",
        "--password-store=basic",
        "--use-mock-keychain",
        "--hide-scrollbars",
        "--mute-audio",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    let mut userDataArg = OsString::from("--user-data-dir=");
    userDataArg.push(profilePath);
    args.push(userDataArg);
    if let Some(proxy) = proxyUrl {
        args.push(OsString::from(format!("--proxy-server={proxy}")));
        args.push(OsString::from("--proxy-bypass-list=<-loopback>"));
        args.push(OsString::from("--disable-quic"));
        args.push(OsString::from(
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        ));
    }
    #[cfg(target_os = "linux")]
    {
        args.push(OsString::from("--disable-dev-shm-usage"));
        // 与旧实现一致：仅 root 下关闭沙箱，否则 Chromium 无法启动。
        if unsafe { libc::getuid() } == 0 {
            args.push(OsString::from("--no-sandbox"));
            args.push(OsString::from("--disable-setuid-sandbox"));
        }
    }
    args.push(OsString::from("about:blank"));
    args
}

#[cfg(target_os = "linux")]
struct DrainDoneGuard(Arc<StderrTail>);

#[cfg(target_os = "linux")]
impl Drop for DrainDoneGuard {
    fn drop(&mut self) {
        self.0.markDone();
    }
}

/// 后台排空浏览器 stderr，避免管道缓冲区写满导致子进程阻塞，并保留最后 4 KiB 供启动或异常退出诊断。
/// 线程随子进程管道写端关闭自然退出，不在 `start`/`reap` 中做无界 `join()`。
#[cfg(target_os = "linux")]
fn drainStderr(mut reader: PipeReader) -> Arc<StderrTail> {
    let tail = StderrTail::new();
    let shared = Arc::clone(&tail);
    let spawned = std::thread::Builder::new()
        .name("coda-browser-stderr".to_owned())
        .spawn(move || {
            let _doneGuard = DrainDoneGuard(Arc::clone(&shared));
            let mut buffer = [0u8; 4096];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        let mut guard = shared.bytes.lock().unwrap_or_else(|e| e.into_inner());
                        guard.extend_from_slice(&buffer[..count]);
                        let excess = guard.len().saturating_sub(stderrTailLimit);
                        if excess > 0 {
                            guard.drain(..excess);
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });
    if spawned.is_err() {
        tail.markDone();
    }
    tail
}

/// 后台排空浏览器 stderr，避免管道缓冲区写满导致子进程阻塞。
#[cfg(not(target_os = "linux"))]
fn drainStderr(mut reader: PipeReader) {
    std::thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    });
}

#[cfg(target_os = "linux")]
fn formatStderrTail(tail: &StderrTail) -> String {
    let bytes = tail.bytes.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if bytes.is_empty() {
        return String::new();
    }
    let raw = String::from_utf8_lossy(&bytes);
    let redacted = coda_core::redact::redactTokens(&raw);
    let compact = redacted
        .lines()
        .map(|line| line.replace(char::is_control, " "))
        .map(|line| line.trim().to_owned())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" | ");
    const maxDiagChars: usize = 600;
    let total = compact.chars().count();
    if total <= maxDiagChars {
        compact
    } else {
        let suffix: String = compact.chars().skip(total - maxDiagChars).collect();
        format!("…{suffix}")
    }
}

#[cfg(target_os = "linux")]
fn isSnapBrowser(program: &Path) -> bool {
    program.to_string_lossy().contains("/snap/")
        || std::fs::canonicalize(program)
            .is_ok_and(|real| real.to_string_lossy().contains("/snap/"))
}

#[cfg(target_os = "linux")]
fn linuxProfileBase(program: &Path) -> Option<PathBuf> {
    let base = if isSnapBrowser(program) {
        // Snap Chromium 的 AppArmor 策略拒绝访问 `~/.cache`，临时 profile 需置于 Snap 可写目录。
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())?
            .join("snap")
            .join("chromium")
            .join("common")
            .join("coda-browser")
    } else {
        let cacheHome = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .map(|home| home.join(".cache"))
            })?;
        cacheHome.join("coda-browser")
    };
    if std::fs::symlink_metadata(&base)
        .is_ok_and(|meta| meta.file_type().is_symlink() || !meta.is_dir())
    {
        return None;
    }
    if std::fs::create_dir_all(&base).is_err() {
        return None;
    }
    std::fs::symlink_metadata(&base)
        .is_ok_and(|meta| meta.is_dir() && !meta.file_type().is_symlink())
        .then_some(base)
}

#[cfg(target_os = "linux")]
fn createProfileDir(program: &Path) -> io::Result<tempfile::TempDir> {
    if let Some(base) = linuxProfileBase(program)
        && let Ok(dir) = tempfile::Builder::new()
            .prefix("codaBrowser")
            .tempdir_in(&base)
    {
        return Ok(dir);
    }
    tempfile::Builder::new().prefix("codaBrowser").tempdir()
}

#[cfg(unix)]
fn dup2Retry(src: libc::c_int, dst: libc::c_int) -> io::Result<()> {
    loop {
        if unsafe { libc::dup2(src, dst) } >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EINTR) {
            return Err(error);
        }
    }
}

#[cfg(unix)]
fn clearCloexec(fd: libc::c_int) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    if flags & libc::FD_CLOEXEC != 0
        && unsafe { libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn spawnUnix(program: &Path, args: &[OsString]) -> io::Result<(Owned, CdpPipe, PipeReader)> {
    use std::{
        os::unix::{io::AsRawFd, process::CommandExt},
        process::{Command, Stdio},
    };
    let (childRead, hostWrite) = io::pipe()?;
    let (hostRead, childWrite) = io::pipe()?;
    let (stderrReader, stderrWriter) = io::pipe()?;
    let rawRead = childRead.as_raw_fd();
    let rawWrite = childWrite.as_raw_fd();
    let mut command = Command::new(program);
    command
        .args(args)
        .stdout(Stdio::null())
        .stderr(stderrWriter);
    #[cfg(target_os = "linux")]
    coda_core::linuxEnv::stripFlatpakLibraryPath(&mut command);
    // SAFETY: pre_exec 仅调用异步信号安全的 fcntl/dup2/close，不分配内存；
    // childRead/childWrite 在下方 spawn 返回前保持有效。
    unsafe {
        command.pre_exec(move || {
            let srcRead = rawRead;
            let mut srcWrite = rawWrite;
            // 若 srcWrite 恰好占用 fd 3，先复制到 >= 5 的临时 fd，防止被 dup2(_, 3) 覆盖。
            if srcWrite == 3 {
                let moved = libc::fcntl(srcWrite, libc::F_DUPFD_CLOEXEC, 5);
                if moved < 0 {
                    return Err(io::Error::last_os_error());
                }
                srcWrite = moved;
            }
            if srcRead != 3 {
                dup2Retry(srcRead, 3)?;
                if srcRead > 4 {
                    let _ = libc::close(srcRead);
                }
            } else {
                clearCloexec(3)?;
            }
            if srcWrite != 4 {
                dup2Retry(srcWrite, 4)?;
                if srcWrite > 4 {
                    let _ = libc::close(srcWrite);
                }
            } else {
                clearCloexec(4)?;
            }
            Ok(())
        });
    }
    let spawned = Owned::spawn(command);
    // 无论启动是否成功，立即丢弃父进程持有的子端描述符，确保子进程退出后能收到 EOF。
    drop(childRead);
    drop(childWrite);
    let child = spawned?;
    Ok((
        child,
        CdpPipe {
            reader: hostRead,
            writer: hostWrite,
        },
        stderrReader,
    ))
}

#[cfg(windows)]
mod win {
    use super::{CdpPipe, Owned};
    use coda_core::supervisor::processGroup;
    use std::{
        ffi::{OsStr, OsString},
        io::{self, PipeReader},
        mem::{self, size_of},
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
        },
        path::Path,
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{
            ERROR_INSUFFICIENT_BUFFER, GENERIC_READ, GENERIC_WRITE, HANDLE, HANDLE_FLAG_INHERIT,
            INVALID_HANDLE_VALUE, SetHandleInformation,
        },
        Security::SECURITY_ATTRIBUTES,
        Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        },
        System::Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
            DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
            InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION, ResumeThread,
            STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute,
            WaitForSingleObject,
        },
    };

    const crtHandleCount: u32 = 5;
    // MSVCRT 标志：FOPEN (0x01) | FPIPE (0x08)。
    const crtOpenPipe: u8 = 0x01 | 0x08;

    struct AttrList(Vec<usize>);

    impl AttrList {
        fn new(attributeCount: u32) -> io::Result<Self> {
            let mut size = 0usize;
            let firstOk = unsafe {
                InitializeProcThreadAttributeList(ptr::null_mut(), attributeCount, 0, &mut size)
            };
            if firstOk == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
                    return Err(error);
                }
            }
            if size == 0 {
                return Err(io::Error::other("无法分配进程线程属性列表"));
            }
            let words = size.div_ceil(size_of::<usize>());
            let mut buffer = vec![0usize; words];
            if unsafe {
                InitializeProcThreadAttributeList(
                    buffer.as_mut_ptr().cast(),
                    attributeCount,
                    0,
                    &mut size,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(buffer))
        }

        fn asPtr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
            self.0.as_mut_ptr().cast()
        }
    }

    impl Drop for AttrList {
        fn drop(&mut self) {
            unsafe { DeleteProcThreadAttributeList(self.asPtr()) };
        }
    }

    fn openNulInheritable() -> io::Result<OwnedHandle> {
        let path: Vec<u16> = r"\\.\NUL".encode_utf16().chain(Some(0)).collect();
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: ptr::null_mut(),
            bInheritHandle: 1,
        };
        let raw = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                &security,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                0,
            )
        };
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: CreateFileW 成功返回有效独占句柄，交由 OwnedHandle 托管释放。
        Ok(unsafe { OwnedHandle::from_raw_handle(raw as _) })
    }

    fn setInheritable(handle: RawHandle, inherit: bool) -> io::Result<()> {
        let flags = if inherit { HANDLE_FLAG_INHERIT } else { 0 };
        if unsafe { SetHandleInformation(handle as HANDLE, HANDLE_FLAG_INHERIT, flags) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn encodeWideNull(value: &OsStr) -> io::Result<Vec<u16>> {
        let mut wide = Vec::with_capacity(value.len() + 1);
        for unit in value.encode_wide() {
            if unit == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "命令行参数包含非法空字符",
                ));
            }
            wide.push(unit);
        }
        wide.push(0);
        Ok(wide)
    }

    fn appendWindowsArg(cmd: &mut Vec<u16>, arg: &OsStr, forceQuote: bool) -> io::Result<()> {
        let mut wide = Vec::new();
        for unit in arg.encode_wide() {
            if unit == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "命令行参数包含非法空字符",
                ));
            }
            wide.push(unit);
        }
        let quote = forceQuote
            || wide.is_empty()
            || wide
                .iter()
                .any(|&unit| unit == b' ' as u16 || unit == b'\t' as u16 || unit == b'"' as u16);
        if !quote {
            cmd.extend_from_slice(&wide);
            return Ok(());
        }
        cmd.push(b'"' as u16);
        let mut backslashes = 0usize;
        for unit in wide {
            if unit == b'\\' as u16 {
                backslashes += 1;
            } else if unit == b'"' as u16 {
                for _ in 0..backslashes * 2 + 1 {
                    cmd.push(b'\\' as u16);
                }
                cmd.push(b'"' as u16);
                backslashes = 0;
            } else {
                for _ in 0..backslashes {
                    cmd.push(b'\\' as u16);
                }
                backslashes = 0;
                cmd.push(unit);
            }
        }
        for _ in 0..backslashes * 2 {
            cmd.push(b'\\' as u16);
        }
        cmd.push(b'"' as u16);
        Ok(())
    }

    fn buildCommandLine(program: &OsStr, args: &[OsString]) -> io::Result<Vec<u16>> {
        let mut cmd = Vec::new();
        appendWindowsArg(&mut cmd, program, true)?;
        for arg in args {
            cmd.push(b' ' as u16);
            appendWindowsArg(&mut cmd, arg.as_os_str(), false)?;
        }
        cmd.push(0);
        Ok(cmd)
    }

    /// 仅在当前进程存在 `FFREPORT` 时构造剔除该变量的 Unicode 环境块；否则直接继承当前环境。
    fn buildEnvironmentWithoutFfreport() -> Option<Vec<u16>> {
        let vars: Vec<(OsString, OsString)> = std::env::vars_os().collect();
        let hasFfreport = vars
            .iter()
            .any(|(key, _)| key.to_string_lossy().eq_ignore_ascii_case("FFREPORT"));
        if !hasFfreport {
            return None;
        }
        let mut entries: Vec<(Vec<u16>, Vec<u16>, Vec<u16>)> = Vec::with_capacity(vars.len());
        for (key, value) in vars {
            if key.to_string_lossy().eq_ignore_ascii_case("FFREPORT") {
                continue;
            }
            let keyWide: Vec<u16> = key.encode_wide().collect();
            let valueWide: Vec<u16> = value.encode_wide().collect();
            if keyWide.contains(&0) || valueWide.contains(&0) {
                continue;
            }
            let sortKey: Vec<u16> = key
                .to_string_lossy()
                .to_uppercase()
                .encode_utf16()
                .collect();
            entries.push((sortKey, keyWide, valueWide));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let mut block = Vec::new();
        for (_, key, value) in entries {
            block.extend_from_slice(&key);
            block.push(b'=' as u16);
            block.extend_from_slice(&value);
            block.push(0);
        }
        if block.is_empty() {
            block.push(0);
        }
        block.push(0);
        Some(block)
    }

    pub(super) fn spawn(
        program: &Path,
        args: &[OsString],
    ) -> io::Result<(Owned, CdpPipe, PipeReader)> {
        let (childRead, hostWrite) = io::pipe()?;
        let (hostRead, childWrite) = io::pipe()?;
        let (stderrReader, stderrWriter) = io::pipe()?;
        let nulHandle = openNulInheritable()?;

        // 仅允许白名单内的子端句柄继承；宿主保留端显式取消继承位。
        setInheritable(hostWrite.as_raw_handle(), false)?;
        setInheritable(hostRead.as_raw_handle(), false)?;
        setInheritable(stderrReader.as_raw_handle(), false)?;
        setInheritable(nulHandle.as_raw_handle(), true)?;
        setInheritable(stderrWriter.as_raw_handle(), true)?;
        setInheritable(childRead.as_raw_handle(), true)?;
        setInheritable(childWrite.as_raw_handle(), true)?;

        // 构造 MSVCRT STARTUPINFOW::lpReserved2 继承块：fd 0..2 置 0x00 令 CRT 沿用
        // STARTF_USESTDHANDLES，fd 3 与 fd 4 直接绑定 CDP 读写管道句柄。
        let mut reserved = Vec::with_capacity(4 + 5 + 5 * size_of::<isize>());
        reserved.extend_from_slice(&crtHandleCount.to_le_bytes());
        reserved.extend_from_slice(&[0x00, 0x00, 0x00, crtOpenPipe, crtOpenPipe]);
        let invalidHandle = INVALID_HANDLE_VALUE;
        reserved.extend_from_slice(&invalidHandle.to_le_bytes());
        reserved.extend_from_slice(&invalidHandle.to_le_bytes());
        reserved.extend_from_slice(&invalidHandle.to_le_bytes());
        reserved.extend_from_slice(&(childRead.as_raw_handle() as isize).to_le_bytes());
        reserved.extend_from_slice(&(childWrite.as_raw_handle() as isize).to_le_bytes());

        let mut inheritHandles: Vec<HANDLE> = Vec::with_capacity(4);
        for handle in [
            nulHandle.as_raw_handle() as HANDLE,
            stderrWriter.as_raw_handle() as HANDLE,
            childRead.as_raw_handle() as HANDLE,
            childWrite.as_raw_handle() as HANDLE,
        ] {
            if !inheritHandles.contains(&handle) {
                inheritHandles.push(handle);
            }
        }

        let mut attrList = AttrList::new(1)?;
        // SAFETY: attrList 已初始化；inheritHandles 在 CreateProcessW 返回前保持有效且不移动。
        if unsafe {
            UpdateProcThreadAttribute(
                attrList.asPtr(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                inheritHandles.as_ptr().cast(),
                inheritHandles.len() * size_of::<HANDLE>(),
                ptr::null_mut(),
                ptr::null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }

        let mut startup: STARTUPINFOEXW = unsafe { mem::zeroed() };
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = nulHandle.as_raw_handle() as HANDLE;
        startup.StartupInfo.hStdOutput = nulHandle.as_raw_handle() as HANDLE;
        startup.StartupInfo.hStdError = stderrWriter.as_raw_handle() as HANDLE;
        startup.StartupInfo.cbReserved2 = reserved.len() as u16;
        startup.StartupInfo.lpReserved2 = reserved.as_mut_ptr();
        startup.lpAttributeList = attrList.asPtr();

        let programWide = encodeWideNull(program.as_os_str())?;
        let mut cmdLine = buildCommandLine(program.as_os_str(), args)?;
        let envBlock = buildEnvironmentWithoutFfreport();
        let mut creationFlags =
            CREATE_NO_WINDOW | CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT;
        let envPtr = match envBlock.as_ref() {
            Some(block) => {
                creationFlags |= CREATE_UNICODE_ENVIRONMENT;
                block.as_ptr().cast()
            }
            None => ptr::null(),
        };

        let mut procInfo: PROCESS_INFORMATION = unsafe { mem::zeroed() };
        // SAFETY: 所有指针指向当前栈帧与存活缓冲区，在 CreateProcessW 返回前保持有效。
        let created = unsafe {
            CreateProcessW(
                programWide.as_ptr(),
                cmdLine.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                1,
                creationFlags,
                envPtr,
                ptr::null(),
                (&raw const startup).cast(),
                &mut procInfo,
            )
        };
        drop(attrList);
        drop(inheritHandles);
        drop(reserved);
        drop(envBlock);
        if created == 0 {
            return Err(io::Error::last_os_error());
        }

        // SAFETY: CreateProcessW 成功返回有效句柄，立即交由 OwnedHandle 托管释放。
        let processHandle = unsafe { OwnedHandle::from_raw_handle(procInfo.hProcess as _) };
        let threadHandle = unsafe { OwnedHandle::from_raw_handle(procInfo.hThread as _) };
        // 立即释放父进程侧子端句柄，避免子进程退出后管道写端未关闭。
        drop(childRead);
        drop(childWrite);
        drop(stderrWriter);
        drop(nulHandle);

        let group = match processGroup::Group::create().and_then(|group| {
            group.assignHandle(processHandle.as_raw_handle())?;
            Ok(group)
        }) {
            Ok(group) => group,
            Err(error) => {
                unsafe {
                    let _ = TerminateProcess(processHandle.as_raw_handle() as HANDLE, 1);
                    let _ = WaitForSingleObject(processHandle.as_raw_handle() as HANDLE, 1000);
                }
                return Err(error);
            }
        };

        if unsafe { ResumeThread(threadHandle.as_raw_handle() as HANDLE) } == u32::MAX {
            let error = io::Error::last_os_error();
            let _ = group.terminate();
            unsafe {
                let _ = TerminateProcess(processHandle.as_raw_handle() as HANDLE, 1);
                let _ = WaitForSingleObject(processHandle.as_raw_handle() as HANDLE, 1000);
            }
            return Err(error);
        }
        drop(threadHandle);

        let owned = Owned::fromWindowsProcess(processHandle, group);
        Ok((
            owned,
            CdpPipe {
                reader: hostRead,
                writer: hostWrite,
            },
            stderrReader,
        ))
    }
}

/// 启动受托管浏览器并返回进程句柄与 `--remote-debugging-pipe` 匿名管道。
#[cfg(target_os = "linux")]
pub(super) async fn start(
    configured: Option<&Path>,
    proxyUrl: Option<&str>,
) -> Result<(Process, CdpPipe), HostFailure> {
    let program = executable(configured)?;
    let profile = createProfileDir(&program).map_err(|_| internal("无法创建浏览器临时目录"))?;
    let args = buildArgs(profile.path(), proxyUrl);
    let (mut child, pipe, stderrReader) = spawnUnix(&program, &args).map_err(|error| {
        tracing::warn!(program = %program.display(), error = %error, "无法启动受控浏览器");
        internal(format!("无法启动浏览器：{error}"))
    })?;
    let stderrTail = drainStderr(stderrReader);
    if child.exited().unwrap_or(false) {
        let tailForWait = Arc::clone(&stderrTail);
        let status = tokio::task::spawn_blocking(move || {
            let status = child.finish().ok();
            tailForWait.waitBrief(stderrDrainWait);
            drop(profile);
            status
        })
        .await
        .ok()
        .flatten();
        let diag = formatStderrTail(&stderrTail);
        tracing::warn!(
            program = %program.display(),
            exitCode = ?status.and_then(|s| s.code()),
            stderr = %diag,
            "受控浏览器启动后立即退出"
        );
        let message = if diag.is_empty() {
            "浏览器启动后立即退出，请检查本机浏览器安装与运行环境".to_owned()
        } else {
            format!("浏览器启动后立即退出：{diag}")
        };
        return Err(internal(message));
    }
    Ok((
        Process(Some(ProcessParts {
            owned: child,
            profile,
            stderrTail,
        })),
        pipe,
    ))
}

/// 启动受托管浏览器并返回进程句柄与 `--remote-debugging-pipe` 匿名管道。
#[cfg(not(target_os = "linux"))]
pub(super) async fn start(
    configured: Option<&Path>,
    proxyUrl: Option<&str>,
) -> Result<(Process, CdpPipe), HostFailure> {
    let program = executable(configured)?;
    let profile = tempfile::Builder::new()
        .prefix("codaBrowser")
        .tempdir()
        .map_err(|_| internal("无法创建浏览器临时目录"))?;
    let args = buildArgs(profile.path(), proxyUrl);
    #[cfg(unix)]
    let (child, pipe, stderrReader) =
        spawnUnix(&program, &args).map_err(|_| internal("无法启动浏览器"))?;
    #[cfg(windows)]
    let (child, pipe, stderrReader) =
        win::spawn(&program, &args).map_err(|_| internal("无法启动浏览器"))?;
    drainStderr(stderrReader);
    Ok((Process(Some((child, profile))), pipe))
}
