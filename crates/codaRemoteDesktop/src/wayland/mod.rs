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
    collections::HashMap,
    io::Read,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use zbus::{
    Connection, Proxy,
    zvariant::{DynamicType, OwnedFd, OwnedObjectPath, OwnedValue, Value},
};

const service: &str = "org.freedesktop.portal.Desktop";
const desktopPath: &str = "/org/freedesktop/portal/desktop";
const screenCast: &str = "org.freedesktop.portal.ScreenCast";
const remoteDesktop: &str = "org.freedesktop.portal.RemoteDesktop";
const keyboardAndPointer: u32 = 1 | 2;
const monitor: u32 = 1;
const embeddedCursor: u32 = 2;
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

// 每个工作进程仅服务一个会话。缓存的是后端能力，绝不缓存用户授权。
pub(crate) fn probe() -> Result<bool, String> {
    static result: OnceLock<Result<bool, String>> = OnceLock::new();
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
                    if screen
                        .get_property::<u32>("AvailableCursorModes")
                        .await
                        .unwrap_or(0)
                        & embeddedCursor
                        == 0
                    {
                        return Err("当前 Wayland 门户不支持将光标嵌入共享画面。".into());
                    }
                    Ok(devices(&conn).await.is_some())
                },
                async {
                    Timer::after(Duration::from_secs(3)).await;
                    Err(unavailable.into())
                },
            ))
        })
        .clone()
}

fn token() -> Result<String, String> {
    let mut bytes = [0; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| "无法为系统共享请求生成标识。")?;
    Ok(format!("coda{:032x}", u128::from_ne_bytes(bytes)))
}

fn send(proxy: &Proxy<'_>, method: &str, args: &(impl DynamicType + serde::Serialize)) -> bool {
    // 只等待本地总线接收消息，避免桌面环境卡住时阻塞 WebRTC。
    future::block_on(future::or(
        async { proxy.call_noreply(method, args).await.is_ok() },
        async {
            Timer::after(Duration::from_millis(50)).await;
            false
        },
    ))
}

struct CloseOnDrop(Option<Proxy<'static>>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        if let Some(proxy) = &self.0 {
            send(proxy, "Close", &());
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

#[derive(Clone)]
pub struct PortalInput {
    remote: Option<Proxy<'static>>,
    path: OwnedObjectPath,
    node: u32,
    size: (u32, u32),
    live: Arc<AtomicBool>,
}

impl PortalInput {
    pub(crate) fn live(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }

    pub(crate) fn allowed(&self) -> bool {
        self.remote.is_some() && self.live()
    }

    fn notify(&self, method: &str, args: &(impl DynamicType + serde::Serialize)) {
        if let Some(remote) = &self.remote
            && self.live()
            && !send(remote, method, args)
        {
            self.live.store(false, Ordering::Release);
        }
    }

    pub(crate) fn pointer(&self, x: f64, y: f64) {
        // NotifyPointerMotionAbsolute 使用流内逻辑坐标，不能叠加多屏布局原点或使用编码尺寸。
        let x = f64::from(self.size.0.saturating_sub(1)) * x;
        let y = f64::from(self.size.1.saturating_sub(1)) * y;
        self.notify(
            "NotifyPointerMotionAbsolute",
            &(&self.path, Options::new(), self.node, x, y),
        );
    }

    pub(crate) fn button(&self, button: MouseButtonKind, pressed: bool) {
        let code: i32 = match button {
            MouseButtonKind::Left => 0x110,
            MouseButtonKind::Right => 0x111,
            MouseButtonKind::Middle => 0x112,
            MouseButtonKind::Back => 0x113,
            MouseButtonKind::Forward => 0x114,
        };
        self.notify(
            "NotifyPointerButton",
            &(&self.path, Options::new(), code, u32::from(pressed)),
        );
    }

    pub(crate) fn scroll(&self, dx: i32, dy: i32) {
        for (axis, count) in [(0u32, dy), (1u32, dx)] {
            if count != 0 {
                self.notify(
                    "NotifyPointerAxisDiscrete",
                    &(&self.path, Options::new(), axis, count),
                );
            }
        }
    }

    pub(crate) fn key(&self, evdev: u8, pressed: bool) {
        self.notify(
            "NotifyKeyboardKeycode",
            &(
                &self.path,
                Options::new(),
                i32::from(evdev),
                u32::from(pressed),
            ),
        );
    }

    pub(crate) fn text(&self, text: &str) {
        let keys: Option<Vec<i32>> = text
            .chars()
            .map(|c| match c {
                '\r' | '\n' => Some(0xff0d),
                '\t' => Some(0xff09),
                c if c.is_control() => None,
                c if c as u32 <= 255 => Some(c as i32),
                c => Some(0x01000000 | c as i32),
            })
            .collect();
        let Some(keys) = keys else { return };
        for sym in keys {
            for state in [1u32, 0u32] {
                self.notify(
                    "NotifyKeyboardKeysym",
                    &(&self.path, Options::new(), sym, state),
                );
            }
        }
    }
}

struct Session {
    input: PortalInput,
    serial: Option<u64>,
    _watch: zbus::Task<()>,
    _close: CloseOnDrop,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.input.live.store(false, Ordering::Release);
    }
}

async fn authorize(
    controlAllowed: bool,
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
            ("cursor_mode", embeddedCursor.into()),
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
    let input = PortalInput {
        remote: remote
            .filter(|_| granted & keyboardAndPointer == keyboardAndPointer && size.is_some()),
        path,
        node,
        size: size.unwrap_or_default(),
        live,
    };
    Ok((
        Session {
            input,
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
    probe()?;
    if stop.load(Ordering::Acquire) {
        return Err(revoked.into());
    }
    let live = Arc::new(AtomicBool::new(true));
    let (session, fd) =
        future::block_on(future::or(authorize(controlAllowed, live.clone()), async {
            let start = Instant::now();
            while !stop.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(90) {
                if !live.load(Ordering::Acquire) {
                    return Err(revoked.into());
                }
                Timer::after(Duration::from_millis(30)).await;
            }
            Err("Wayland 共享请求已停止或超时。".into())
        }))?;
    if stop.load(Ordering::Acquire) || !session.input.live() {
        return Err(revoked.into());
    }
    let mut stream = pipewire::Stream::open(
        fd.into(),
        session.input.node,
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
        if let Some(frame) = stream.next(Duration::from_millis(40))? {
            break frame;
        }
    };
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
        let (w, h) = self.session.input.size;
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
        let frame = match self.first.take() {
            Some(first) => Some(first),
            None => self.stream.next(timeout)?,
        };
        if !self.session.input.live() {
            return Err(revoked.into());
        }
        Ok(frame.map_or(CapturePoll::Unchanged, CapturePoll::Frame))
    }
    // 光标由系统合成进画面，禁止额外从 XWayland 读取。
    fn setCursorSeparated(&mut self, _: bool) {}
    fn takeCursorUpdate(&mut self) -> Option<CursorSnapshot> {
        None
    }
}
