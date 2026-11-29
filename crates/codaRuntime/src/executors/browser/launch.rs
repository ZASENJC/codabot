//! 查找并启动本机 Chromium 内核浏览器，每次使用独立临时 profile。
use super::super::{failure, internal, invalid, process::Owned};
use coda_contracts::HostFailure;
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{runtime::Handle, sync::oneshot, task::JoinHandle};

/// 浏览器进程与临时 profile。元组顺序即释放顺序：先结束进程树，再删除 profile。
pub(super) struct Process(Option<(Owned, tempfile::TempDir)>);

impl Process {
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
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path)
            .flat_map(|root| {
                [
                    "google-chrome",
                    "google-chrome-stable",
                    "chromium",
                    "chromium-browser",
                    "microsoft-edge",
                    "microsoft-edge-stable",
                ]
                .map(|name| root.join(name))
            })
            .collect()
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

/// 返回进程与仅监听回环的 DevTools 地址。
pub(super) async fn start(configured: Option<&Path>) -> Result<(Process, String), HostFailure> {
    let program = executable(configured)?;
    let profile = tempfile::Builder::new()
        .prefix("codaBrowser")
        .tempdir()
        .map_err(|_| internal("无法创建浏览器临时目录"))?;
    let (reader, writer) = std::io::pipe().map_err(|_| internal("无法启动浏览器"))?;
    let mut command = Command::new(program);
    command
        .args([
            "--headless=new",
            "--remote-debugging-port=0",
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
        ])
        .arg(format!("--user-data-dir={}", profile.path().display()))
        .stdout(Stdio::null())
        .stderr(writer);
    #[cfg(target_os = "linux")]
    {
        command.arg("--disable-dev-shm-usage");
        // 与旧实现一致：仅 root 下关闭沙箱，否则 Chromium 无法启动。
        if unsafe { libc::getuid() } == 0 {
            command.args(["--no-sandbox", "--disable-setuid-sandbox"]);
        }
    }
    command.arg("about:blank");
    let child = Owned::spawn(command).map_err(|_| internal("无法启动浏览器"))?;
    let process = Process(Some((child, profile)));
    let (sender, receiver) = oneshot::channel();
    std::thread::spawn(move || {
        let mut sender = Some(sender);
        // 读到进程退出为止，避免浏览器因管道写满而阻塞。
        for line in BufReader::new(reader).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            if let Some(endpoint) = line.trim().strip_prefix("DevTools listening on ")
                && let Some(sender) = sender.take()
            {
                let _ = sender.send(endpoint.to_owned());
            }
        }
    });
    let endpoint = tokio::time::timeout(Duration::from_secs(15), receiver)
        .await
        .ok()
        .and_then(Result::ok)
        .ok_or_else(|| failure(504, "TIMEOUT", "浏览器启动超时"))?;
    Ok((process, endpoint))
}
