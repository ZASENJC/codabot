//! stdio 子进程。进程群与 Job 沿用 `coda_core` 的终端原语：宿主异常退出时整棵进程树一并清理。
use super::config::Pairs;
use coda_core::supervisor::processGroup::ShellChild;
use parking_lot::Mutex;
use std::{
    io::{self, Read},
    path::Path,
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

const stderrCharacters: usize = 2000;
const exitGrace: Duration = Duration::from_secs(2);

/// 与旧客户端 `getDefaultEnvironment` 相同的继承名单；宿主的其他环境变量不交给外部服务。
#[cfg(windows)]
const inherited: &[&str] = &[
    "APPDATA",
    "COMSPEC",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "PATH",
    "PATHEXT",
    "PROCESSOR_ARCHITECTURE",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "SYSTEMDRIVE",
    "SYSTEMROOT",
    "TEMP",
    "USERNAME",
    "USERPROFILE",
    "WINDIR",
];
#[cfg(unix)]
const inherited: &[&str] = &[
    "HOME",
    "LOGNAME",
    "PATH",
    "SHELL",
    "TERM",
    "USER",
    #[cfg(target_os = "linux")]
    "LANG",
    #[cfg(target_os = "linux")]
    "LC_ALL",
    #[cfg(target_os = "linux")]
    "LC_CTYPE",
    #[cfg(target_os = "linux")]
    "XDG_CONFIG_HOME",
    #[cfg(target_os = "linux")]
    "XDG_DATA_HOME",
    #[cfg(target_os = "linux")]
    "XDG_CACHE_HOME",
    #[cfg(target_os = "linux")]
    "XDG_RUNTIME_DIR",
    #[cfg(target_os = "linux")]
    "DISPLAY",
    #[cfg(target_os = "linux")]
    "WAYLAND_DISPLAY",
    #[cfg(target_os = "linux")]
    "HTTP_PROXY",
    #[cfg(target_os = "linux")]
    "HTTPS_PROXY",
    #[cfg(target_os = "linux")]
    "NO_PROXY",
    #[cfg(target_os = "linux")]
    "http_proxy",
    #[cfg(target_os = "linux")]
    "https_proxy",
    #[cfg(target_os = "linux")]
    "no_proxy",
    #[cfg(target_os = "linux")]
    "SSL_CERT_FILE",
    #[cfg(target_os = "linux")]
    "NODE_EXTRA_CA_CERTS",
];

pub(super) struct Launch<'a> {
    pub command: &'a str,
    pub args: &'a [String],
    pub env: Option<&'a Pairs>,
    pub cwd: Option<&'a str>,
    /// 开发构建把子进程主目录指到隔离目录，与旧 Bun 子进程一致。
    pub home: Option<&'a Path>,
}

pub(super) struct Spawned {
    pub input: tokio::fs::File,
    pub output: tokio::fs::File,
    pub process: Process,
}

pub(super) struct Process {
    child: Option<ShellChild>,
    errors: Arc<Mutex<Vec<u8>>>,
    reader: Option<thread::JoinHandle<()>>,
}

impl Process {
    pub fn exited(&mut self) -> bool {
        self.child
            .as_mut()
            .is_none_or(|child| child.exited().unwrap_or(true))
    }

    /// stderr 末尾，最多 2000 字符；返回前须经脱敏。
    pub fn errors(&self) -> String {
        let text = String::from_utf8_lossy(&self.errors.lock()).into_owned();
        let skip = text.chars().count().saturating_sub(stderrCharacters);
        text.chars()
            .skip(skip)
            .collect::<String>()
            .trim()
            .to_owned()
    }

    /// 调用方须先关闭 stdin。给子进程 2 秒自行退出，再请求终止，最后结束整个进程群。
    pub async fn shutdown(&mut self) {
        if !self.waitExit(exitGrace).await {
            #[cfg(unix)]
            if let Some(child) = &self.child
                && let Ok(pid) = libc::pid_t::try_from(child.id())
            {
                // SAFETY: 子进程尚未被回收（waitExit 返回 false），此 PID 不会被复用。
                unsafe { libc::kill(pid, libc::SIGTERM) };
                self.waitExit(exitGrace).await;
            }
        }
        if let Some(child) = self.child.take() {
            // 即使群长已退出，仍要清掉它留下的后代。
            let _ = tokio::task::spawn_blocking(move || child.finish()).await;
        }
        let until = Instant::now() + Duration::from_millis(500);
        while self.reader.as_ref().is_some_and(|r| !r.is_finished()) && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn waitExit(&mut self, limit: Duration) -> bool {
        let until = Instant::now() + limit;
        loop {
            if self.exited() {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// Node 的 spawn 经 cross-spawn 按 PATHEXT 查找 `npx.cmd` 之类的脚本；Rust 只自动补 `.exe`。
#[cfg(windows)]
fn program(command: &str, env: Option<&Pairs>, cwd: Option<&str>) -> std::path::PathBuf {
    use std::path::PathBuf;
    let value = |name: &str| {
        env.into_iter()
            .flatten()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.clone().into())
            .or_else(|| std::env::var_os(name))
    };
    let extensions: Vec<String> = value("PATHEXT")
        .and_then(|v| v.into_string().ok())
        .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into())
        .split(';')
        .filter(|ext| !ext.is_empty())
        .map(str::to_owned)
        .collect();
    let candidates = |base: PathBuf| {
        let exact = base.extension().is_some().then(|| base.clone());
        exact
            .into_iter()
            .chain(extensions.iter().map(move |ext| {
                let mut name = base.clone().into_os_string();
                name.push(ext);
                PathBuf::from(name)
            }))
            .find(|path| path.is_file())
    };
    let found = if command.contains(['\\', '/']) {
        let base = cwd.map_or_else(
            || PathBuf::from(command),
            |dir| Path::new(dir).join(command),
        );
        candidates(base)
    } else {
        value("PATH").and_then(|path| {
            std::env::split_paths(&path).find_map(|dir| candidates(dir.join(command)))
        })
    };
    found.unwrap_or_else(|| command.into())
}

#[cfg(unix)]
fn program<'a>(command: &'a str, _: Option<&Pairs>, _: Option<&str>) -> &'a str {
    command
}

#[cfg(unix)]
fn file(pipe: impl Into<std::os::fd::OwnedFd>) -> tokio::fs::File {
    tokio::fs::File::from_std(std::fs::File::from(pipe.into()))
}

#[cfg(windows)]
fn file(pipe: impl Into<std::os::windows::io::OwnedHandle>) -> tokio::fs::File {
    tokio::fs::File::from_std(std::fs::File::from(pipe.into()))
}

pub(super) fn spawn(launch: Launch<'_>) -> io::Result<Spawned> {
    let (childInput, input) = io::pipe()?;
    let (output, childOutput) = io::pipe()?;
    let (mut errorReader, childErrors) = io::pipe()?;
    let child = {
        // 参数逐项传递，不经 shell 拼接。
        let mut command = Command::new(program(launch.command, launch.env, launch.cwd));
        command.args(launch.args).env_clear();
        for key in inherited {
            if let Some(value) = std::env::var_os(key)
                && !value.to_string_lossy().starts_with("()")
            {
                command.env(key, value);
            }
        }
        #[cfg(target_os = "linux")]
        {
            let augmented = coda_core::linuxEnv::augmentedPath(None);
            if !augmented.is_empty() {
                command.env("PATH", augmented);
            }
            coda_core::linuxEnv::stripFlatpakLibraryPath(&mut command);
        }
        if let Some(home) = launch.home {
            command.env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, home);
        }
        for (key, value) in launch.env.into_iter().flatten() {
            command.env(key, value);
        }
        if let Some(cwd) = launch.cwd.filter(|dir| !dir.is_empty()) {
            command.current_dir(cwd);
        }
        command
            .stdin(childInput)
            .stdout(childOutput)
            .stderr(childErrors);
        // `command` 在此作用域结束时释放子端句柄，子进程退出后读端才能收到 EOF。
        ShellChild::spawn(&mut command)?
    };
    #[cfg(windows)]
    crate::shell::windows::resumeShell(child.id())?;
    let errors = Arc::new(Mutex::new(Vec::new()));
    let tail = errors.clone();
    let reader = thread::Builder::new()
        .name("mcpStderr".into())
        .spawn(move || {
            let mut chunk = [0u8; 4096];
            while let Ok(read @ 1..) = errorReader.read(&mut chunk) {
                let mut tail = tail.lock();
                tail.extend_from_slice(&chunk[..read]);
                // UTF-8 每字符至多 4 字节，保留的字节足够截出末尾字符。
                let excess = tail.len().saturating_sub(stderrCharacters * 4);
                tail.drain(..excess);
            }
        })?;
    Ok(Spawned {
        input: file(input),
        output: file(output),
        process: Process {
            child: Some(child),
            errors,
            reader: Some(reader),
        },
    })
}
