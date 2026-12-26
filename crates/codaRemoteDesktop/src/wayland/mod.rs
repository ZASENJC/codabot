//! Wayland 宿主仅使用当前 Portal 会话授权的流与输入设备。
mod pipewire;

use crate::{
    capture::{CapturePoll, CapturedFrame, ScreenCapturer},
    cursor::CursorSnapshot,
    input::MouseButtonKind,
};
use async_io::Timer;
use futures_lite::{StreamExt, future};
use std::{
    collections::{HashMap, VecDeque},
    io::Read,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use zbus::{
    Connection, Proxy, fdo,
    zvariant::{DynamicType, OwnedFd, OwnedObjectPath, OwnedValue, Value},
};

const service: &str = "org.freedesktop.portal.Desktop";
const desktopPath: &str = "/org/freedesktop/portal/desktop";
const screenCast: &str = "org.freedesktop.portal.ScreenCast";
const remoteDesktop: &str = "org.freedesktop.portal.RemoteDesktop";
const keyboardAndPointer: u32 = 1 | 2;
const monitor: u32 = 1;
const hiddenCursor: u32 = 1;
const embeddedCursor: u32 = 2;
const metadataCursor: u32 = 4;
const portalInputTimeout: Duration = Duration::from_millis(300);
const portalCloseTimeout: Duration = Duration::from_millis(150);
const portalInputChannelCapacity: usize = 128;
const portalInputReleaseHardLimit: usize = 512;
const portalInputWaitSlice: Duration = Duration::from_millis(50);
const portalPermanentFailureLimit: u32 = 3;
const unavailable: &str =
    "无法连接 Wayland 桌面门户，请检查用户会话总线和 xdg-desktop-portal 后端。";
const revoked: &str = "Wayland 共享已终止，请重新连接并授权。";
type Options = HashMap<&'static str, Value<'static>>;
type Results = HashMap<String, OwnedValue>;

pub(crate) fn active() -> bool {
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s.eq_ignore_ascii_case("wayland"))
        || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|s| !s.is_empty())
}

async fn desktop(conn: &Connection, interface: &'static str) -> Result<Proxy<'static>, String> {
    Proxy::new(conn, service, desktopPath, interface)
        .await
        .map_err(|_| unavailable.into())
}

async fn devices(conn: &Connection) -> Option<Proxy<'static>> {
    let remote = desktop(conn, remoteDesktop).await.ok()?;
    let flags = remote
        .get_property::<u32>("AvailableDeviceTypes")
        .await
        .ok()?;
    (flags & keyboardAndPointer == keyboardAndPointer).then_some(remote)
}

#[derive(Clone, Copy)]
struct ProbeInfo {
    control: bool,
    cursorMode: u32,
}

fn selectCursorMode(available: u32) -> Option<u32> {
    if available & embeddedCursor != 0 {
        Some(embeddedCursor)
    } else if available & hiddenCursor != 0 {
        Some(hiddenCursor)
    } else if available & metadataCursor != 0 {
        Some(metadataCursor)
    } else {
        None
    }
}

// 每个工作进程仅服务一个会话。缓存的是后端能力，绝不缓存用户授权。
fn probeInfo() -> Result<ProbeInfo, String> {
    static result: OnceLock<Result<ProbeInfo, String>> = OnceLock::new();
    result
        .get_or_init(|| {
            future::block_on(future::or(
                async {
                    pipewire::probe()?;
                    let conn = Connection::session().await.map_err(|_| unavailable)?;
                    let screen = desktop(&conn, screenCast).await?;
                    if screen
                        .get_property::<u32>("AvailableSourceTypes")
                        .await
                        .unwrap_or(0)
                        & monitor
                        == 0
                    {
                        return Err("当前 Wayland 门户未提供 ScreenCast 显示器共享。".into());
                    }
                    let cursorModes = screen
                        .get_property::<u32>("AvailableCursorModes")
                        .await
                        .unwrap_or(0);
                    let Some(cursorMode) = selectCursorMode(cursorModes) else {
                        return Err("当前 Wayland 门户不支持可用的光标共享模式。".into());
                    };
                    if cursorMode != embeddedCursor {
                        crate::diagStderr(format_args!(
                            "[codaRemoteDesktop] Wayland 门户不支持嵌入光标模式，已回退 cursor_mode={cursorMode}"
                        ));
                    }
                    Ok(ProbeInfo {
                        control: devices(&conn).await.is_some(),
                        cursorMode,
                    })
                },
                async {
                    Timer::after(Duration::from_secs(3)).await;
                    Err(unavailable.into())
                },
            ))
        })
        .clone()
}

pub(crate) fn probe() -> Result<bool, String> {
    probeInfo().map(|info| info.control)
}

fn token() -> Result<String, String> {
    let mut bytes = [0; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| "无法为系统共享请求生成标识。")?;
    Ok(format!("coda{:032x}", u128::from_ne_bytes(bytes)))
}

fn sendNoReply(
    proxy: &Proxy<'_>,
    method: &str,
    args: &(impl DynamicType + serde::Serialize),
    timeout: Duration,
) -> bool {
    future::block_on(future::or(
        async { proxy.call_noreply(method, args).await.is_ok() },
        async {
            Timer::after(timeout).await;
            false
        },
    ))
}

struct CloseOnDrop(Option<Proxy<'static>>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        if let Some(proxy) = &self.0 {
            sendNoReply(proxy, "Close", &(), portalCloseTimeout);
        }
    }
}

fn objectPath(conn: &Connection, kind: &str, handle: &str) -> Result<String, String> {
    let sender = conn
        .unique_name()
        .ok_or(unavailable)?
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    Ok(format!("{desktopPath}/{kind}/{sender}/{handle}"))
}

// 先订阅本连接独有的 Request 路径，再调用方法，避免错过同步完成的 Response。
// 被停止、超时、拒绝或掉线时，挂起的选择器和已创建的会话均由守卫关闭。
async fn request(
    proxy: &Proxy<'_>,
    method: &'static str,
    session: Option<&OwnedObjectPath>,
    mut options: Options,
) -> Result<Results, String> {
    let handle = token()?;
    let conn = proxy.connection();
    let path = objectPath(conn, "request", &handle)?;
    let pending = Proxy::new(
        conn,
        service,
        path.clone(),
        "org.freedesktop.portal.Request",
    )
    .await
    .map_err(|_| unavailable)?;
    let mut responses = pending
        .receive_signal("Response")
        .await
        .map_err(|_| unavailable)?;
    let mut closer = CloseOnDrop(Some(pending));
    options.insert("handle_token", handle.into());
    let actual: OwnedObjectPath = match session {
        None => proxy.call(method, &(options,)).await,
        Some(session) if method == "Start" => proxy.call(method, &(session, "", options)).await,
        Some(session) => proxy.call(method, &(session, options)).await,
    }
    .map_err(|_| "Wayland 门户未接受共享请求，请检查桌面后端是否支持所选模式。")?;
    if actual.as_str() != path {
        return Err("Wayland 门户返回了不匹配的请求标识。".into());
    }
    let response = responses.next().await.ok_or(revoked)?;
    closer.0 = None;
    let (code, values): (u32, Results) = response.body().deserialize().map_err(|_| unavailable)?;
    match code {
        0 => Ok(values),
        1 => Err("宿主机已取消 Wayland 屏幕共享。".into()),
        _ => Err("宿主机未授权 Wayland 屏幕共享，或桌面后端不支持此请求。".into()),
    }
}

fn packSize(width: u32, height: u32) -> u64 {
    (u64::from(width) << 32) | u64::from(height)
}

fn unpackSize(packed: u64) -> (u32, u32) {
    ((packed >> 32) as u32, packed as u32)
}

enum PortalInputEvent {
    Button {
        code: i32,
        pressed: bool,
        pointer: Option<(u32, f64, f64)>,
    },
    Scroll {
        dx: i32,
        dy: i32,
        pointer: Option<(u32, f64, f64)>,
    },
    Keycode {
        evdev: u8,
        pressed: bool,
    },
    Text {
        keysyms: Vec<i32>,
    },
}

impl PortalInputEvent {
    fn isRelease(&self) -> bool {
        matches!(
            self,
            Self::Button { pressed: false, .. } | Self::Keycode { pressed: false, .. }
        )
    }
}

#[derive(Default)]
struct DiscreteInputQueue {
    events: VecDeque<PortalInputEvent>,
    pointerPending: bool,
    shutdown: bool,
}

#[derive(Clone)]
struct PortalInputChannel {
    node: u32,
    latestPointer: Arc<Mutex<Option<(u32, f64, f64)>>>,
    queue: Arc<(Mutex<DiscreteInputQueue>, Condvar)>,
    workerAlive: Arc<AtomicBool>,
}

enum WorkerAction {
    Event(PortalInputEvent),
    FlushPointer,
}

struct WorkerAliveGuard(Arc<AtomicBool>);

impl Drop for WorkerAliveGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

enum DbusCallOutcome {
    Ok,
    Timeout,
    Error(zbus::Error),
}

fn isPermanentSessionError(err: &zbus::Error) -> bool {
    match err {
        zbus::Error::MethodError(name, _, _) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.UnknownObject"
                | "org.freedesktop.DBus.Error.NoReply"
                | "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
                | "org.freedesktop.DBus.Error.Disconnected"
        ),
        zbus::Error::FDO(fdoErr) => matches!(
            fdoErr.as_ref(),
            fdo::Error::UnknownObject(_)
                | fdo::Error::NoReply(_)
                | fdo::Error::ServiceUnknown(_)
                | fdo::Error::NameHasNoOwner(_)
                | fdo::Error::Disconnected(_)
        ),
        zbus::Error::InputOutput(_) => true,
        _ => false,
    }
}

fn isSessionGoneError(err: &zbus::Error) -> bool {
    match err {
        zbus::Error::MethodError(name, _, _) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.UnknownObject"
                | "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
                | "org.freedesktop.DBus.Error.Disconnected"
        ),
        zbus::Error::FDO(fdoErr) => matches!(
            fdoErr.as_ref(),
            fdo::Error::UnknownObject(_)
                | fdo::Error::ServiceUnknown(_)
                | fdo::Error::NameHasNoOwner(_)
                | fdo::Error::Disconnected(_)
        ),
        _ => false,
    }
}

struct PortalInputWorker {
    remote: Proxy<'static>,
    path: OwnedObjectPath,
    latestPointer: Arc<Mutex<Option<(u32, f64, f64)>>>,
    queue: Arc<(Mutex<DiscreteInputQueue>, Condvar)>,
    workerAlive: Arc<AtomicBool>,
    live: Arc<AtomicBool>,
    inputEnabled: Arc<AtomicBool>,
    consecutivePermanentErrors: u32,
}

impl PortalInputWorker {
    fn run(mut self) {
        let _aliveGuard = WorkerAliveGuard(Arc::clone(&self.workerAlive));
        loop {
            if !self.live.load(Ordering::Acquire) || !self.inputEnabled.load(Ordering::Acquire) {
                break;
            }
            let nextAction = {
                let (lock, cvar) = &*self.queue;
                let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                if guard.shutdown
                    || !self.live.load(Ordering::Acquire)
                    || !self.inputEnabled.load(Ordering::Acquire)
                {
                    break;
                }
                // 优先消费离散队列，再刷独立最新指针槽，确保点击、按键、松键与 releaseAll 不被高频鼠标移动淹没。
                if let Some(event) = guard.events.pop_front() {
                    Some(WorkerAction::Event(event))
                } else if guard.pointerPending {
                    guard.pointerPending = false;
                    Some(WorkerAction::FlushPointer)
                } else {
                    let (mut guard, _) = cvar
                        .wait_timeout(guard, portalInputWaitSlice)
                        .unwrap_or_else(|e| e.into_inner());
                    if guard.shutdown
                        || !self.live.load(Ordering::Acquire)
                        || !self.inputEnabled.load(Ordering::Acquire)
                    {
                        break;
                    }
                    if let Some(event) = guard.events.pop_front() {
                        Some(WorkerAction::Event(event))
                    } else if guard.pointerPending {
                        guard.pointerPending = false;
                        Some(WorkerAction::FlushPointer)
                    } else {
                        None
                    }
                }
            };

            let Some(action) = nextAction else {
                continue;
            };
            let keepGoing = match action {
                WorkerAction::Event(event) => future::block_on(self.dispatch(event)),
                WorkerAction::FlushPointer => {
                    let latest = self
                        .latestPointer
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take();
                    match latest {
                        Some((node, x, y)) => future::block_on(self.dispatchPointer(node, x, y)),
                        None => true,
                    }
                }
            };
            if !keepGoing {
                break;
            }
        }
    }

    async fn confirmSessionClosed(&self) -> bool {
        if !self.live.load(Ordering::Acquire) {
            return true;
        }
        future::or(
            async {
                match self
                    .remote
                    .connection()
                    .call_method(
                        Some(service),
                        self.path.as_str(),
                        Some("org.freedesktop.DBus.Properties"),
                        "GetAll",
                        &("org.freedesktop.portal.Session",),
                    )
                    .await
                {
                    Ok(_) => false,
                    Err(err) => isSessionGoneError(&err),
                }
            },
            async {
                Timer::after(portalInputTimeout).await;
                false
            },
        )
        .await
    }

    async fn sendCall(
        &mut self,
        method: &str,
        args: &(impl DynamicType + serde::Serialize),
    ) -> bool {
        if !self.live.load(Ordering::Acquire) || !self.inputEnabled.load(Ordering::Acquire) {
            return false;
        }
        let outcome = future::or(
            async {
                match self.remote.call_method(method, args).await {
                    Ok(_) => DbusCallOutcome::Ok,
                    Err(err) => DbusCallOutcome::Error(err),
                }
            },
            async {
                Timer::after(portalInputTimeout).await;
                DbusCallOutcome::Timeout
            },
        )
        .await;
        match outcome {
            DbusCallOutcome::Ok => {
                self.consecutivePermanentErrors = 0;
                true
            }
            DbusCallOutcome::Timeout => {
                // 单次超时仅记录告警并丢弃过时事件，绝不置位与视频采集共用的 live 标志。
                crate::diagStderr(format_args!(
                    "[codaRemoteDesktop] Wayland Portal 输入调用超时 ({method})，已丢弃过时事件"
                ));
                true
            }
            DbusCallOutcome::Error(err) => {
                crate::diagStderr(format_args!("[codaRemoteDesktop] Wayland Portal 输入调用失败 ({method}): {err}"));
                if isPermanentSessionError(&err) {
                    self.consecutivePermanentErrors =
                        self.consecutivePermanentErrors.saturating_add(1);
                    if self.consecutivePermanentErrors >= portalPermanentFailureLimit {
                        if self.confirmSessionClosed().await {
                            crate::diagStderr(format_args!(
                                "[codaRemoteDesktop] Wayland Portal 会话已关闭，已停用远程输入"
                            ));
                            self.inputEnabled.store(false, Ordering::Release);
                            return false;
                        }
                        self.consecutivePermanentErrors = 0;
                    }
                } else {
                    self.consecutivePermanentErrors = 0;
                }
                true
            }
        }
    }

    async fn dispatchPointer(&mut self, node: u32, x: f64, y: f64) -> bool {
        let path = self.path.clone();
        self.sendCall(
            "NotifyPointerMotionAbsolute",
            &(&path, Options::new(), node, x, y),
        )
        .await
    }

    async fn dispatch(&mut self, event: PortalInputEvent) -> bool {
        match event {
            PortalInputEvent::Button {
                code,
                pressed,
                pointer,
            } => {
                if let Some((node, x, y)) = pointer
                    && !self.dispatchPointer(node, x, y).await
                {
                    return false;
                }
                let path = self.path.clone();
                self.sendCall(
                    "NotifyPointerButton",
                    &(&path, Options::new(), code, u32::from(pressed)),
                )
                .await
            }
            PortalInputEvent::Scroll { dx, dy, pointer } => {
                if let Some((node, x, y)) = pointer
                    && !self.dispatchPointer(node, x, y).await
                {
                    return false;
                }
                let path = self.path.clone();
                for (axis, count) in [(0u32, dy), (1u32, dx)] {
                    if count != 0
                        && !self
                            .sendCall(
                                "NotifyPointerAxisDiscrete",
                                &(&path, Options::new(), axis, count),
                            )
                            .await
                    {
                        return false;
                    }
                }
                true
            }
            PortalInputEvent::Keycode { evdev, pressed } => {
                let path = self.path.clone();
                self.sendCall(
                    "NotifyKeyboardKeycode",
                    &(&path, Options::new(), i32::from(evdev), u32::from(pressed)),
                )
                .await
            }
            PortalInputEvent::Text { keysyms } => {
                let path = self.path.clone();
                for sym in keysyms {
                    for state in [1u32, 0u32] {
                        if !self
                            .sendCall("NotifyKeyboardKeysym", &(&path, Options::new(), sym, state))
                            .await
                        {
                            return false;
                        }
                    }
                }
                true
            }
        }
    }
}

fn spawnInputWorker(
    remote: Proxy<'static>,
    path: OwnedObjectPath,
    node: u32,
    live: Arc<AtomicBool>,
    inputEnabled: Arc<AtomicBool>,
) -> Result<PortalInputChannel, String> {
    let latestPointer = Arc::new(Mutex::new(None));
    let queue = Arc::new((Mutex::new(DiscreteInputQueue::default()), Condvar::new()));
    let workerAlive = Arc::new(AtomicBool::new(true));
    let worker = PortalInputWorker {
        remote,
        path,
        latestPointer: Arc::clone(&latestPointer),
        queue: Arc::clone(&queue),
        workerAlive: Arc::clone(&workerAlive),
        live,
        inputEnabled,
        consecutivePermanentErrors: 0,
    };
    thread::Builder::new()
        .name("coda-portal-input".to_owned())
        .spawn(move || worker.run())
        .map_err(|e| format!("启动 Wayland 输入后台线程失败：{e}"))?;
    Ok(PortalInputChannel {
        node,
        latestPointer,
        queue,
        workerAlive,
    })
}

#[derive(Clone)]
pub struct PortalInput {
    channel: Option<PortalInputChannel>,
    size: Arc<AtomicU64>,
    portalSize: Option<(u32, u32)>,
    initialStreamSize: Arc<AtomicU64>,
    live: Arc<AtomicBool>,
    inputEnabled: Arc<AtomicBool>,
    queueFullWarned: Arc<AtomicBool>,
}

impl PortalInput {
    pub(crate) fn live(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }

    pub(crate) fn allowed(&self) -> bool {
        self.channel
            .as_ref()
            .is_some_and(|ch| ch.workerAlive.load(Ordering::Acquire))
            && self.live()
            && self.inputEnabled.load(Ordering::Acquire)
    }

    fn currentSize(&self) -> (u32, u32) {
        unpackSize(self.size.load(Ordering::Acquire))
    }

    fn updateStreamSize(&self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        let packed = packSize(width, height);
        let prevInitial = self
            .initialStreamSize
            .compare_exchange(0, packed, Ordering::AcqRel, Ordering::Acquire)
            .unwrap_or_else(|v| v);
        match self.portalSize {
            None => {
                // Start 响应未提供可选 size/logical_size 时，使用 PipeWire 协商尺寸映射流内坐标。
                self.size.store(packed, Ordering::Release);
            }
            Some((portW, portH)) => {
                if prevInitial == 0 {
                    return;
                }
                let (initW, initH) = unpackSize(prevInitial);
                if initW == 0 || initH == 0 {
                    self.size.store(packed, Ordering::Release);
                    return;
                }
                let scaledW = ((u64::from(portW) * u64::from(width) + u64::from(initW) / 2)
                    / u64::from(initW))
                .max(1) as u32;
                let scaledH = ((u64::from(portH) * u64::from(height) + u64::from(initH) / 2)
                    / u64::from(initH))
                .max(1) as u32;
                self.size
                    .store(packSize(scaledW, scaledH), Ordering::Release);
            }
        }
    }

    fn takePendingPointer(&self) -> Option<(u32, f64, f64)> {
        let channel = self.channel.as_ref()?;
        channel
            .latestPointer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    fn restorePendingPointerIfEmpty(&self, pointer: (u32, f64, f64)) {
        let Some(channel) = &self.channel else { return };
        let restored = {
            let mut slot = channel
                .latestPointer
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if slot.is_none() {
                *slot = Some(pointer);
                true
            } else {
                false
            }
        };
        if restored {
            let (lock, cvar) = &*channel.queue;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.shutdown {
                guard.pointerPending = true;
                cvar.notify_one();
            }
        }
    }

    fn enqueue(&self, event: PortalInputEvent) {
        if !self.allowed() {
            return;
        }
        let Some(channel) = &self.channel else { return };
        let isRelease = event.isRelease();
        let droppedPointer = {
            let (lock, cvar) = &*channel.queue;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            if guard.shutdown {
                return;
            }
            // 松键/松鼠标（含 releaseAll）允许突破常规队列软上限，绝不因队列积压被丢弃导致远端卡键。
            let capacity = if isRelease {
                portalInputReleaseHardLimit
            } else {
                portalInputChannelCapacity
            };
            if guard.events.len() < capacity {
                guard.events.push_back(event);
                self.queueFullWarned.store(false, Ordering::Release);
                cvar.notify_one();
                None
            } else {
                if !self.queueFullWarned.swap(true, Ordering::AcqRel) {
                    crate::diagStderr(format_args!(
                        "[codaRemoteDesktop] Wayland Portal 离散输入队列已满，已丢弃过时事件"
                    ));
                }
                match event {
                    PortalInputEvent::Button { pointer, .. }
                    | PortalInputEvent::Scroll { pointer, .. } => pointer,
                    _ => None,
                }
            }
        };
        if let Some(pointer) = droppedPointer {
            self.restorePendingPointerIfEmpty(pointer);
        }
    }

    fn shutdown(&self) {
        if let Some(channel) = &self.channel {
            let (lock, cvar) = &*channel.queue;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.shutdown = true;
            cvar.notify_one();
        }
    }

    pub(crate) fn pointer(&self, x: f64, y: f64) {
        if !self.allowed() {
            return;
        }
        let Some(channel) = &self.channel else { return };
        // NotifyPointerMotionAbsolute 使用流内逻辑坐标，不能叠加多屏布局原点或使用编码尺寸。
        let (w, h) = self.currentSize();
        if w == 0 || h == 0 {
            return;
        }
        let absX = f64::from(w.saturating_sub(1)) * x;
        let absY = f64::from(h.saturating_sub(1)) * y;
        {
            let mut slot = channel
                .latestPointer
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *slot = Some((channel.node, absX, absY));
        }
        let (lock, cvar) = &*channel.queue;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.shutdown {
            guard.pointerPending = true;
            cvar.notify_one();
        }
    }

    pub(crate) fn button(&self, button: MouseButtonKind, pressed: bool) {
        if !self.allowed() {
            return;
        }
        let code: i32 = match button {
            MouseButtonKind::Left => 0x110,
            MouseButtonKind::Right => 0x111,
            MouseButtonKind::Middle => 0x112,
            MouseButtonKind::Back => 0x113,
            MouseButtonKind::Forward => 0x114,
        };
        let pointer = self.takePendingPointer();
        self.enqueue(PortalInputEvent::Button {
            code,
            pressed,
            pointer,
        });
    }

    pub(crate) fn scroll(&self, dx: i32, dy: i32) {
        if (dx != 0 || dy != 0) && self.allowed() {
            let pointer = self.takePendingPointer();
            self.enqueue(PortalInputEvent::Scroll { dx, dy, pointer });
        }
    }

    pub(crate) fn key(&self, evdev: u8, pressed: bool) {
        self.enqueue(PortalInputEvent::Keycode { evdev, pressed });
    }

    pub(crate) fn text(&self, text: &str) {
        let keysyms: Vec<i32> = text
            .chars()
            .filter_map(|c| match c {
                '\r' | '\n' => Some(0xff0d),
                '\t' => Some(0xff09),
                c if c.is_control() => None,
                c if c as u32 <= 255 => Some(c as i32),
                c => Some(0x01000000 | c as i32),
            })
            .collect();
        if keysyms.is_empty() {
            return;
        }
        self.enqueue(PortalInputEvent::Text { keysyms });
    }
}

struct Session {
    input: PortalInput,
    node: u32,
    serial: Option<u64>,
    _watch: zbus::Task<()>,
    _close: CloseOnDrop,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.input.live.store(false, Ordering::Release);
        self.input.inputEnabled.store(false, Ordering::Release);
        self.input.shutdown();
    }
}

async fn authorize(
    controlAllowed: bool,
    cursorMode: u32,
    live: Arc<AtomicBool>,
) -> Result<(Session, OwnedFd), String> {
    let conn = Connection::session().await.map_err(|_| unavailable)?;
    let screen = desktop(&conn, screenCast).await?;
    let remote = if controlAllowed {
        devices(&conn).await
    } else {
        None
    };
    let owner = remote.as_ref().unwrap_or(&screen);
    let handle = token()?;
    let expected = objectPath(&conn, "session", &handle)?;
    let mut created = request(
        owner,
        "CreateSession",
        None,
        Options::from([("session_handle_token", handle.into())]),
    )
    .await?;
    // ScreenCast 历史上以 s 返回路径，兼容直接返回 o 的后端。
    let actual = created.remove("session_handle").ok_or(unavailable)?;
    let path = match <&str>::try_from(&actual) {
        Ok(s) => OwnedObjectPath::try_from(s),
        Err(_) => OwnedObjectPath::try_from(actual),
    }
    .map_err(|_| unavailable)?;
    if path.as_str() != expected {
        return Err("Wayland 门户返回了不匹配的会话标识。".into());
    }
    let session = Proxy::new(
        &conn,
        service,
        path.clone(),
        "org.freedesktop.portal.Session",
    )
    .await
    .map_err(|_| unavailable)?;
    let close = CloseOnDrop(Some(session.clone()));
    let mut closed = session
        .receive_signal("Closed")
        .await
        .map_err(|_| unavailable)?;
    let mut changed = session
        .receive_owner_changed()
        .await
        .map_err(|_| unavailable)?;
    let current = Arc::clone(&live);
    let watch = conn.executor().spawn(
        async move {
            future::or(
                async {
                    closed.next().await;
                },
                async {
                    changed.next().await;
                },
            )
            .await;
            current.store(false, Ordering::Release);
        },
        "coda-portal-session",
    );

    if let Some(remote) = &remote {
        request(
            remote,
            "SelectDevices",
            Some(&path),
            Options::from([("types", keyboardAndPointer.into())]),
        )
        .await?;
    }
    request(
        &screen,
        "SelectSources",
        Some(&path),
        Options::from([
            ("types", monitor.into()),
            ("multiple", false.into()),
            ("cursor_mode", cursorMode.into()),
        ]),
    )
    .await?;
    let mut result = request(owner, "Start", Some(&path), Options::new()).await?;
    let granted = result
        .remove("devices")
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    let mut streams = Vec::<(u32, Results)>::try_from(result.remove("streams").ok_or(revoked)?)
        .map_err(|_| "无法读取 Wayland 共享流。")?;
    if streams.len() != 1 {
        return Err("请只选择一个 Wayland 共享屏幕。".into());
    }
    let (node, mut properties) = streams.remove(0);
    if matches!(node, 0 | u32::MAX)
        || properties
            .get("source_type")
            .is_some_and(|v| u32::try_from(v) != Ok(monitor))
    {
        return Err("Wayland 共享源无效。".into());
    }
    let serial = properties
        .remove("pipewire-serial")
        .map(u64::try_from)
        .transpose()
        .map_err(|_| unavailable)?;
    let size = properties
        .remove("logical_size")
        .or_else(|| properties.remove("size"))
        .and_then(|s| <(i32, i32)>::try_from(s).ok())
        .filter(|&(w, h)| w > 0 && h > 0)
        .map(|(w, h)| (w as u32, h as u32));
    let fd: OwnedFd = screen
        .call("OpenPipeWireRemote", &(&path, Options::new()))
        .await
        .map_err(|_| "无法打开 Wayland 门户授权的 PipeWire 连接。")?;
    let inputEnabled = Arc::new(AtomicBool::new(false));
    let channel = if let Some(remoteProxy) =
        remote.filter(|_| granted & keyboardAndPointer == keyboardAndPointer)
    {
        inputEnabled.store(true, Ordering::Release);
        match spawnInputWorker(remoteProxy, path, node, live.clone(), inputEnabled.clone()) {
            Ok(ch) => Some(ch),
            Err(err) => {
                crate::diagStderr(format_args!("[codaRemoteDesktop] {err}，已降级为仅查看模式"));
                inputEnabled.store(false, Ordering::Release);
                None
            }
        }
    } else {
        None
    };
    let input = PortalInput {
        channel,
        size: Arc::new(AtomicU64::new(size.map_or(0, |(w, h)| packSize(w, h)))),
        portalSize: size,
        initialStreamSize: Arc::new(AtomicU64::new(0)),
        live,
        inputEnabled,
        queueFullWarned: Arc::new(AtomicBool::new(false)),
    };
    Ok((
        Session {
            input,
            node,
            serial,
            _watch: watch,
            _close: close,
        },
        fd,
    ))
}

pub(crate) fn open(
    controlAllowed: bool,
    stop: &AtomicBool,
) -> Result<Box<dyn ScreenCapturer>, String> {
    let probe = probeInfo()?;
    if stop.load(Ordering::Acquire) {
        return Err(revoked.into());
    }
    let live = Arc::new(AtomicBool::new(true));
    let (session, fd) = future::block_on(future::or(
        authorize(controlAllowed, probe.cursorMode, live.clone()),
        async {
            let start = Instant::now();
            while !stop.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(90) {
                if !live.load(Ordering::Acquire) {
                    return Err(revoked.into());
                }
                Timer::after(Duration::from_millis(30)).await;
            }
            Err("Wayland 共享请求已停止或超时。".into())
        },
    ))?;
    if stop.load(Ordering::Acquire) || !session.input.live() {
        return Err(revoked.into());
    }
    let mut stream = pipewire::Stream::open(
        fd.into(),
        session.node,
        session.serial,
        session.input.live.clone(),
    )?;
    // 首帧的协商像素尺寸可能和 Portal 返回的逻辑尺寸不同。
    let start = Instant::now();
    let first = loop {
        if stop.load(Ordering::Acquire) || !session.input.live() {
            return Err(revoked.into());
        }
        if start.elapsed() >= Duration::from_secs(10) {
            return Err("PipeWire 未交付首帧，请检查桌面共享和 CPU 可读的视频格式。".into());
        }
        match stream.next(Duration::from_millis(40))? {
            CapturePoll::Frame(frame) => break frame,
            CapturePoll::Unchanged | CapturePoll::ModeChanged { .. } => {}
        }
    };
    session.input.updateStreamSize(first.width, first.height);
    Ok(Box::new(Wayland {
        stream,
        session,
        width: first.width,
        height: first.height,
        first: Some(first),
    }))
}

struct Wayland {
    stream: pipewire::Stream,
    session: Session,
    width: u32,
    height: u32,
    first: Option<CapturedFrame>,
}

impl ScreenCapturer for Wayland {
    fn width(&self) -> u32 {
        self.width
    }
    fn height(&self) -> u32 {
        self.height
    }
    fn desktopRect(&self) -> (i32, i32, u32, u32) {
        let (w, h) = self.session.input.currentSize();
        if w == 0 || h == 0 {
            (0, 0, self.width, self.height)
        } else {
            (0, 0, w, h)
        }
    }
    fn backendName(&self) -> &'static str {
        "Wayland / PipeWire"
    }
    fn portalInput(&self) -> Option<PortalInput> {
        Some(self.session.input.clone())
    }
    fn nextFrame(&mut self, timeout: Duration) -> Result<CapturePoll, String> {
        if let Some(first) = self.first.take() {
            if !self.session.input.live() {
                return Err(revoked.into());
            }
            return Ok(CapturePoll::Frame(first));
        }
        let poll = self.stream.next(timeout)?;
        if !self.session.input.live() {
            return Err(revoked.into());
        }
        if let CapturePoll::ModeChanged { width, height } = poll {
            self.width = width;
            self.height = height;
            self.session.input.updateStreamSize(width, height);
        }
        Ok(poll)
    }
    // 光标由系统合成进画面，禁止额外从 XWayland 读取。
    fn setCursorSeparated(&mut self, _: bool) {}
    fn takeCursorUpdate(&mut self) -> Option<CursorSnapshot> {
        None
    }
}
