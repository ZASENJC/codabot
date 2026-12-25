//! 设备屏幕的宿主侧：保存设置，启停工作进程，转发指令与状态。会话由工作进程自行维护。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::routes::Shell;
use coda_device_screen::{
    changeDriver, driverStatus,
    protocol::{Command, Device, DriverStatus, Event, Rect, Reply, Request, Settings, State},
    supported, workerArg,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{self, BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Stdio},
    sync::{Arc, Weak},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

/// 工作进程撤屏并还原窗口的最长时间，超时强制结束，下次启动时再还原。
const stopTimeout: Duration = Duration::from_secs(30);
/// 应用退出时最多等这么久，之后由工作进程自行收尾。
const exitTimeout: Duration = Duration::from_secs(8);
/// 打开应用、搬窗口都在其中，最慢的一步约 20 秒。
const replyTimeout: Duration = Duration::from_secs(40);
/// 工作进程意外退出后隔这么久重启。运行不足 `stableTime` 连续退出 3 次则停止。
const restartDelay: Duration = Duration::from_secs(3);
const stableTime: Duration = Duration::from_secs(60);
const maxCrashes: u32 = 3;
/// 读不到控制设备名称、又没有任何设备时建的配置，按手机尺寸。
const defaultDevice: &str = "默认设备";

#[cfg(unix)]
const allowedEnvKeys: &[&str] = &["PATH", "HOME", "TMPDIR", "USER", "LANG"];
#[cfg(windows)]
const allowedEnvKeys: &[&str] = &[
    "SystemRoot",
    "SystemDrive",
    "TEMP",
    "TMP",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "USERPROFILE",
];

#[derive(Serialize)]
pub struct View {
    supported: bool,
    /// 仅 Windows 需要驱动
    driver: Option<DriverStatus>,
    settings: Settings,
    /// 工作进程未运行时为空
    state: Option<State>,
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    enabled: Option<bool>,
    mainScreen: Option<bool>,
    devices: Option<Vec<Device>>,
}

pub struct Manager {
    directory: PathBuf,
    shell: Arc<dyn Shell>,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    settings: Settings,
    state: Option<State>,
    error: Option<String>,
    worker: Option<Worker>,
    /// 每次启动加一，旧进程的读取线程据此停止更新状态
    generation: u64,
    crashes: u32,
    /// 正在安装或卸载驱动，期间不启动工作进程
    changingDriver: bool,
    closed: bool,
}

struct Worker {
    child: Child,
    stdin: ChildStdin,
    startedAt: Instant,
    nextId: u64,
    waiting: HashMap<u64, oneshot::Sender<Reply>>,
}

impl Worker {
    fn send(&mut self, command: Command) -> io::Result<oneshot::Receiver<Reply>> {
        self.nextId += 1;
        let (tx, rx) = oneshot::channel();
        let mut line = serde_json::to_vec(&Request { id: self.nextId, command })?;
        line.push(b'\n');
        self.stdin.write_all(&line)?;
        self.waiting.insert(self.nextId, tx);
        Ok(rx)
    }

    /// 关闭输入管道即通知工作进程收尾退出。
    fn finish(self, limit: Duration) -> Result<(), Child> {
        let Self { mut child, stdin, .. } = self;
        drop(stdin);
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            if !matches!(child.try_wait(), Ok(None)) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(child)
    }

    fn stop(self) {
        if let Err(mut child) = self.finish(stopTimeout) {
            tracing::warn!("设备屏幕工作进程没有按时退出，强制结束");
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Manager {
    pub fn new(directory: PathBuf, shell: Arc<dyn Shell>) -> Arc<Self> {
        let settings = match std::fs::read(directory.join("settings.json")) {
            Ok(data) => serde_json::from_slice(&data).unwrap_or_else(|e| {
                tracing::warn!("设备屏幕设置无法读取，使用默认设置：{e}");
                Settings::default()
            }),
            Err(_) => Settings::default(),
        };
        let manager = Arc::new(Self {
            directory,
            shell,
            inner: Mutex::new(Inner { settings, ..Inner::default() }),
        });
        manager.apply(&mut manager.inner.lock());
        manager
    }

    pub fn view(&self) -> View {
        let driver = driverStatus();
        let inner = self.inner.lock();
        View {
            supported,
            driver,
            settings: inner.settings.clone(),
            state: inner.state.clone(),
            error: inner.error.clone(),
        }
    }

    pub fn update(self: &Arc<Self>, patch: Patch) -> Result<View, String> {
        if !supported {
            return Err("当前系统不支持设备屏幕".into());
        }
        let stopped = {
            let mut inner = self.inner.lock();
            let mut next = inner.settings.clone();
            next.enabled = patch.enabled.unwrap_or(next.enabled);
            next.mainScreen = patch.mainScreen.unwrap_or(next.mainScreen);
            if let Some(devices) = patch.devices {
                next.devices.clear();
                for mut device in devices {
                    device.validate()?;
                    if next.devices.iter().any(|known| known.name == device.name) {
                        return Err(format!("设备「{}」重复", device.name));
                    }
                    let known = inner.settings.devices.iter().find(|known| known.name == device.name);
                    device.serial = known.map_or_else(|| takeSerial(&mut next), |known| known.serial);
                    next.devices.push(device);
                }
            }
            self.save(&next)?;
            inner.settings = next;
            inner.crashes = 0;
            inner.error = None;
            self.apply(&mut inner)
        };
        if let Some(worker) = stopped {
            self.show(None);
            worker.stop();
        }
        Ok(self.view())
    }

    /// 安装（含更新）或卸载驱动。驱动被占用时无法替换，先停下工作进程。
    pub fn changeDriver(self: &Arc<Self>, install: bool) -> Result<View, String> {
        let worker = {
            let mut inner = self.inner.lock();
            if std::mem::replace(&mut inner.changingDriver, true) {
                return Err("正在安装或卸载驱动".into());
            }
            self.apply(&mut inner)
        };
        if let Some(worker) = worker {
            self.show(None);
            worker.stop();
        }
        let result = changeDriver(install);
        let mut inner = self.inner.lock();
        inner.changingDriver = false;
        inner.crashes = 0;
        inner.error = None;
        self.apply(&mut inner);
        drop(inner);
        result.map(|()| self.view())
    }

    pub async fn run(&self, command: Command) -> Result<Reply, String> {
        let reply = {
            let mut inner = self.inner.lock();
            let worker = inner.worker.as_mut().ok_or("请先开启设备屏幕")?;
            worker.send(command).map_err(|_| "设备屏幕没有响应")?
        };
        match tokio::time::timeout(replyTimeout, reply).await {
            Ok(Ok(Reply::Failed { message })) => Err(message),
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err(_)) => Err("设备屏幕已停止".into()),
            Err(_) => Err("设备屏幕响应超时".into()),
        }
    }

    pub fn shutdown(&self) {
        let worker = {
            let mut inner = self.inner.lock();
            inner.closed = true;
            inner.generation += 1;
            inner.worker.take()
        };
        if let Some(worker) = worker
            && worker.finish(exitTimeout).is_err()
        {
            tracing::warn!("设备屏幕仍在收尾，应用先行退出");
        }
    }

    fn save(&self, settings: &Settings) -> Result<(), String> {
        let write = || -> io::Result<()> {
            std::fs::create_dir_all(&self.directory)?;
            let mut file = tempfile::NamedTempFile::new_in(&self.directory)?;
            file.write_all(&serde_json::to_vec_pretty(settings)?)?;
            file.as_file().sync_all()?;
            file.persist(self.directory.join("settings.json"))?;
            Ok(())
        };
        write().map_err(|e| format!("无法保存设备屏幕设置：{e}"))
    }

    /// 按设置启停工作进程并下发配置。返回需要在锁外等待退出的进程。
    fn apply(self: &Arc<Self>, inner: &mut Inner) -> Option<Worker> {
        if !supported || !inner.settings.enabled || inner.changingDriver || inner.closed {
            inner.generation += 1;
            inner.state = None;
            return inner.worker.take();
        }
        if inner.worker.is_none() {
            match self.spawn(inner.generation + 1) {
                Ok(worker) => {
                    inner.generation += 1;
                    inner.worker = Some(worker);
                }
                Err(e) => {
                    tracing::warn!("设备屏幕工作进程启动失败：{e}");
                    inner.error = Some("设备屏幕启动失败".into());
                    return None;
                }
            }
        }
        let command = Command::Configure { settings: inner.settings.clone() };
        if let Some(worker) = &mut inner.worker
            && let Err(e) = worker.send(command)
        {
            // 进程已退出，由读取线程处理重启。
            tracing::warn!("设备屏幕配置下发失败：{e}");
        }
        None
    }

    fn spawn(self: &Arc<Self>, generation: u64) -> io::Result<Worker> {
        let (stderrReader, stderrWriter) = io::pipe()?;
        coda_core::diagnostics::forwardStderr("deviceScreen", stderrReader);
        let mut command = std::process::Command::new(std::env::current_exe()?);
        command
            .arg(workerArg)
            .arg(&self.directory)
            .env_clear()
            .envs(allowedEnvKeys.iter().filter_map(|key| Some((key, std::env::var_os(key)?))))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderrWriter);
        let mut child = command.spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        let manager = Arc::downgrade(self);
        std::thread::Builder::new().name("coda-device-screen".into()).spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Some(manager) = manager.upgrade() else { return };
                match serde_json::from_str(&line) {
                    Ok(event) => manager.receive(generation, event),
                    Err(e) => tracing::warn!("设备屏幕事件无法识别：{e}"),
                }
            }
            exited(&manager, generation);
        })?;
        Ok(Worker { child, stdin, startedAt: Instant::now(), nextId: 0, waiting: HashMap::new() })
    }

    fn receive(self: &Arc<Self>, generation: u64, event: Event) {
        let mut inner = self.inner.lock();
        if inner.generation != generation {
            return;
        }
        match event {
            Event::Reply { id, reply } => {
                if let Some(waiting) = inner.worker.as_mut().and_then(|w| w.waiting.remove(&id)) {
                    let _ = waiting.send(reply);
                }
            }
            Event::Quit => {
                // 工作进程随即自行结束，不算意外退出，也不再重启。
                inner.closed = true;
                drop(inner);
                tracing::info!("设备屏幕工作进程收到系统退出请求，退出应用");
                self.shell.quitApp();
            }
            Event::State { state } => {
                self.remember(&mut inner, &state);
                let surface = state.surface;
                let moved = inner.state.as_ref().is_none_or(|last| last.surface != surface);
                inner.state = Some(state);
                drop(inner);
                // 建窗口会等待主线程，不能持锁。
                if moved {
                    self.show(surface);
                }
            }
        }
    }

    /// 为新见到的设备建配置，并记住上次使用的设备。
    fn remember(self: &Arc<Self>, inner: &mut Inner, state: &State) {
        let mut next = inner.settings.clone();
        let name = state.controller.as_deref().or(state.unnamed.then_some(defaultDevice));
        if let Some(name) = name
            && !next.devices.iter().any(|device| device.name == name)
        {
            let mut device = Device::guess(name);
            if device.validate().is_err() {
                return;
            }
            device.serial = takeSerial(&mut next);
            next.devices.push(device);
        }
        if state.device.is_some() && !state.assumed {
            next.lastDevice = state.device.clone();
        }
        if next == inner.settings {
            return;
        }
        if let Err(message) = self.save(&next) {
            tracing::warn!("{message}");
        }
        inner.settings = next;
        self.apply(inner);
    }

    fn show(&self, bounds: Option<Rect>) {
        if let Err(e) = self.shell.showDeviceScreen(bounds) {
            tracing::warn!("虚拟屏界面显示失败：{e}");
        }
    }
}

fn takeSerial(settings: &mut Settings) -> u32 {
    settings.nextSerial += 1;
    settings.nextSerial
}

/// 工作进程的输出已关闭。不是主动停止时，稍后重启。
fn exited(manager: &Weak<Manager>, generation: u64) {
    let Some(strong) = manager.upgrade() else { return };
    let retry = {
        let mut inner = strong.inner.lock();
        if inner.generation != generation {
            return;
        }
        inner.state = None;
        if let Some(mut worker) = inner.worker.take() {
            inner.crashes =
                if worker.startedAt.elapsed() > stableTime { 1 } else { inner.crashes + 1 };
            if inner.closed {
                let _ = worker.child.wait();
                return;
            }
            let _ = worker.child.kill();
            tracing::warn!(status = ?worker.child.wait(), "设备屏幕工作进程意外退出");
        }
        let retry = inner.crashes < maxCrashes;
        if !retry {
            inner.error = Some("设备屏幕多次异常退出，已停止。可关闭后重新开启".into());
        }
        retry
    };
    strong.show(None);
    drop(strong);
    if retry {
        std::thread::sleep(restartDelay);
        if let Some(manager) = manager.upgrade() {
            let mut inner = manager.inner.lock();
            if inner.generation == generation {
                manager.apply(&mut inner);
            }
        }
    }
}
