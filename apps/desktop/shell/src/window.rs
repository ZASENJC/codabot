#![allow(non_snake_case, non_upper_case_globals)]
use crate::navigation::{NavigationPolicy, loopback_url};
use coda_runtime::routes::{ModuleWindowInfo, ModuleWindowOpen, WindowBounds, isModuleWindowId};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{
    AppHandle, DragDropEvent, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    webview::NewWindowResponse,
};
#[cfg(not(target_os = "macos"))]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
use tauri_plugin_opener::OpenerExt;

#[cfg(windows)]
#[path = "winChrome.rs"]
pub(super) mod chrome;
#[cfg(target_os = "macos")]
#[path = "macChrome.rs"]
mod chrome;
#[cfg(target_os = "macos")]
#[path = "macMenu.rs"]
pub mod menu;
#[cfg(target_os = "macos")]
#[path = "macNotify.rs"]
pub mod notify;
#[cfg(target_os = "macos")]
#[path = "macTerminate.rs"]
pub mod terminate;

#[cfg(target_os = "macos")]
#[path = "macSplash.rs"]
pub mod splash;
#[cfg(not(target_os = "macos"))]
pub mod splash {
    use crate::layout::Layout;
    use tauri::AppHandle;

    // 与 macOS 的 Splash 共用 `Splash::default()` 构造；写成空花括号结构体，避免 Clippy 把它当作单元结构体报错。
    #[derive(Default)]
    pub struct Splash {}

    impl Splash {
        pub fn start(&self, _app: &AppHandle, _layout: &Layout) {}
        pub fn is_holding_window(&self) -> bool {
            false
        }
        pub fn ensure_visible_if_revealed(&self, _app: &AppHandle) {}
        pub fn finish(&self, _app: &AppHandle) {}
        pub fn cancel_now(&self, _app: &AppHandle) {}
    }
}

/// 模块独立窗口的标签前缀：每个模块最多一个窗口，标签为 `module-<模块 ID>`（`docs/moduleSplitDesign.md` MS-D8）。
const moduleLabelPrefix: &str = "module-";
#[cfg(target_os = "linux")]
const mainDefaultSize: (f64, f64) = (1200.0, 820.0);
#[cfg(target_os = "linux")]
const mainMinSize: (f64, f64) = (680.0, 500.0);
const moduleDefaultSize: (f64, f64) = (1100.0, 780.0);
const moduleMinSize: (f64, f64) = (480.0, 360.0);
/// 页面没有接住关闭请求时，同一窗口在这段时间内再次请求关闭就直接关闭。
const moduleCloseRetry: Duration = Duration::from_secs(3);
/// 页面接手关闭请求（走离开确认）后，这段时间内重复的关闭请求只交给页面，不强制关闭；超时视为页面卡住，恢复兜底规则。
const moduleCloseHold: Duration = Duration::from_secs(120);

/// 当前是否运行在 Linux Wayland 会话（`WAYLAND_DISPLAY` 非空或 `XDG_SESSION_TYPE=wayland`）。
#[cfg(target_os = "linux")]
pub(crate) fn isWayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var("XDG_SESSION_TYPE")
            .ok()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("wayland"))
}

/// 模块窗口最近一次记录的位置尺寸与上次关闭请求时间。
#[derive(Default)]
struct ModuleWindowState {
    bounds: Option<WindowBounds>,
    /// 每次移动 / 缩放加一；停下 `moduleBoundsSettle` 后仍未变才把位置转告主窗口（拖动过程中不连发）。
    boundsRevision: u64,
    closeRequestedAt: Option<Instant>,
    closeHeldAt: Option<Instant>,
}

struct CreatingWindowGuard<'a>(&'a AtomicBool);
impl Drop for CreatingWindowGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub struct Navigation {
    pub policy: NavigationPolicy,
    remote: AtomicBool,
    protocolReady: AtomicBool,
    pendingProtocols: Mutex<Vec<(String, Value)>>,
    trayCreated: AtomicBool,
    #[cfg(target_os = "linux")]
    trayAvailable: AtomicBool,
    deferredTarget: Mutex<Option<(u16, bool)>>,
    creatingWindow: AtomicBool,
    pendingActivate: AtomicBool,
    moduleWindows: Mutex<HashMap<String, ModuleWindowState>>,
    creatingModules: Mutex<HashSet<String>>,
}
impl Default for Navigation {
    fn default() -> Self {
        Self {
            policy: NavigationPolicy::new(false),
            remote: AtomicBool::new(false),
            protocolReady: AtomicBool::new(false),
            pendingProtocols: Mutex::new(Vec::new()),
            trayCreated: AtomicBool::new(false),
            #[cfg(target_os = "linux")]
            trayAvailable: AtomicBool::new(false),
            deferredTarget: Mutex::new(None),
            creatingWindow: AtomicBool::new(false),
            pendingActivate: AtomicBool::new(false),
            moduleWindows: Mutex::new(HashMap::new()),
            creatingModules: Mutex::new(HashSet::new()),
        }
    }
}
impl Navigation {
    pub fn clear_port(&self) {
        self.policy.revoke();
        *self.deferredTarget.lock().unwrap() = None;
    }
    pub fn port(&self) -> u16 {
        self.policy.port()
    }
    pub fn remote(&self) -> bool {
        self.remote.load(Ordering::Acquire)
    }
    pub fn set_remote(&self, remote: bool) {
        self.remote.store(remote, Ordering::Release);
        if let Some((_, targetRemote)) = self.deferredTarget.lock().unwrap().as_mut() {
            *targetRemote = remote;
        }
    }
}

pub enum Event {
    Navigate {
        port: u16,
        remote: bool,
        open: String,
        quit: String,
        startHidden: bool,
    },
    Ready {
        failed: bool,
    },
}

fn focusExistingMainWindow(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(main) = handle.get_webview_window("main") {
            let _ = main.unminimize();
            let _ = main.show();
            let _ = main.set_focus();
        }
    });
}

pub fn activate(app: &AppHandle) {
    if app.get_webview_window("main").is_some() {
        focusExistingMainWindow(app);
        return;
    }
    let state = app.state::<Navigation>();
    let target = match *state.deferredTarget.lock().unwrap() {
        Some(target) => target,
        None => {
            state.pendingActivate.store(true, Ordering::SeqCst);
            match *state.deferredTarget.lock().unwrap() {
                Some(target) => target,
                None => return,
            }
        }
    };
    if state
        .creatingWindow
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        state.pendingActivate.store(true, Ordering::Release);
        return;
    }
    let handle = app.clone();
    let (port, remote) = target;
    if let Err(err) = std::thread::Builder::new()
        .name("coda-main-window".to_owned())
        .spawn(move || {
            let nav = handle.state::<Navigation>();
            let _guard = CreatingWindowGuard(&nav.creatingWindow);
            if handle.get_webview_window("main").is_some() {
                nav.pendingActivate.store(false, Ordering::Release);
                focusExistingMainWindow(&handle);
                return;
            }
            if let Err(err) = buildMainWindow(&handle, port, remote) {
                tracing::error!("建立主視窗失敗：{err}");
                return;
            }
            if let Some((latestPort, latestRemote)) = *nav.deferredTarget.lock().unwrap()
                && (latestPort != port || latestRemote != remote)
                && let Some(main) = handle.get_webview_window("main")
                && let Ok(url) = navigateUrl(latestPort, latestRemote)
            {
                let _ = main.navigate(url);
            }
            nav.pendingActivate.store(false, Ordering::Release);
            focusExistingMainWindow(&handle);
        })
    {
        state.creatingWindow.store(false, Ordering::Release);
        tracing::error!("啟動主視窗建立執行緒失敗：{err}");
    }
}

pub fn openDevTools(app: &AppHandle) -> Result<(), String> {
    #[cfg(debug_assertions)]
    {
        let main = app
            .get_webview_window("main")
            .ok_or_else(|| "主窗口尚未就绪".to_owned())?;
        main.open_devtools();
        Ok(())
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = app;
        Err("当前版本未启用开发者工具".to_owned())
    }
}

fn sendProtocolEvent(app: &AppHandle, action: &str, detail: &Value) -> tauri::Result<()> {
    let eventName = match action {
        "login" => "coda:account-login",
        "install" => "coda:install-plugin",
        _ => return Ok(()),
    };
    if let Some(main) = app.get_webview_window("main") {
        activate(app);
        main.eval(format!(
            "window.dispatchEvent(new CustomEvent('{eventName}',{{cancelable:true,detail:{detail}}}))"
        ))?;
    }
    Ok(())
}

// 外壳接管系统拖放后，页面收不到原生文件拖放；把阶段、本机路径与物理像素坐标转发给本机页面（远程页面不转发，避免泄露路径）。
fn forwardFileDrop(window: &tauri::WebviewWindow, drop: &DragDropEvent) {
    if window.state::<Navigation>().remote() {
        return;
    }
    let names = |paths: &[std::path::PathBuf]| {
        paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    let detail = match drop {
        DragDropEvent::Enter { paths, position } => {
            serde_json::json!({ "phase": "enter", "paths": names(paths), "x": position.x, "y": position.y })
        }
        DragDropEvent::Over { position } => {
            serde_json::json!({ "phase": "over", "paths": [], "x": position.x, "y": position.y })
        }
        DragDropEvent::Drop { paths, position } => {
            serde_json::json!({ "phase": "drop", "paths": names(paths), "x": position.x, "y": position.y })
        }
        DragDropEvent::Leave => {
            serde_json::json!({ "phase": "leave", "paths": [], "x": 0, "y": 0 })
        }
        _ => return,
    };
    let _ = window.eval(format!(
        "window.dispatchEvent(new CustomEvent('coda:file-drop',{{detail:{detail}}}))"
    ));
}

pub fn dispatchProtocol(app: &AppHandle, action: &str, detail: Value) -> Result<(), String> {
    let state = app.state::<Navigation>();
    let mut pending = state.pendingProtocols.lock().unwrap();
    if state.protocolReady.load(Ordering::Acquire) {
        drop(pending);
        let _ = sendProtocolEvent(app, action, &detail);
        return Ok(());
    }
    let key = (action.to_owned(), detail);
    if !pending.contains(&key) {
        if pending.len() >= 20 {
            return Err("待處理的桌面連結過多".to_owned());
        }
        pending.push(key);
    }
    drop(pending);
    if app.get_webview_window("main").is_none() {
        activate(app);
    }
    Ok(())
}

pub fn pageReady(app: &AppHandle, failed: bool) -> tauri::Result<()> {
    let state = app.state::<Navigation>();
    let remote = state.remote();
    let ready = !failed && !remote;
    let queued = {
        let mut pending = state.pendingProtocols.lock().unwrap();
        state.protocolReady.store(ready, Ordering::Release);
        if ready {
            std::mem::take(&mut *pending)
        } else {
            Vec::new()
        }
    };
    event(
        app,
        Event::Ready {
            failed: failed && !remote,
        },
    )?;
    for (action, detail) in queued {
        let _ = sendProtocolEvent(app, &action, &detail);
    }
    Ok(())
}

#[cfg(not(debug_assertions))]
pub fn protocol(app: &AppHandle, url: String) {
    if url.len() > 8192 || !url.starts_with("coda://") {
        return;
    }
    match coda_runtime::routes::parseProtocolUrl(&url) {
        Ok(parsed) => {
            if let Err(err) = dispatchProtocol(app, parsed.action, parsed.detail) {
                tracing::warn!("處理桌面協議連結失敗：{err}");
            }
        }
        Err(_) => tracing::warn!("無效的 Coda 協議連結"),
    }
}

fn tray(app: &AppHandle, open: &str, quit: &str) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", open, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", quit, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &PredefinedMenuItem::separator(app)?, &quit])?;
    let icon = tauri::image::Image::from_bytes(include_bytes!(
        "../../../../brand/logo/macos/trayIcon@2x.png"
    ))?;
    #[cfg(target_os = "linux")]
    let builder = {
        let trayId = format!("coda-tray-{}", crate::native::currentAppProduct());
        TrayIconBuilder::with_id(trayId).tooltip(crate::native::currentAppName())
    };
    #[cfg(not(target_os = "linux"))]
    let builder = TrayIconBuilder::new();
    let builder = builder
        .icon(icon)
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => activate(app),
            "quit" => app.exit(0),
            _ => (),
        });
    #[cfg(not(target_os = "macos"))]
    let builder = builder
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                activate(tray.app_handle());
            }
        });
    builder.build(app)?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn shouldHideMainWindowOnClose(app: &AppHandle) -> bool {
    app.state::<Navigation>()
        .trayAvailable
        .load(Ordering::Acquire)
}

#[cfg(target_os = "linux")]
fn isVanillaGnomeDesktop() -> bool {
    let Ok(raw) = std::env::var("XDG_CURRENT_DESKTOP") else {
        return false;
    };
    let mut hasGnome = false;
    let mut hasTrayVariant = false;
    for part in raw.split(':') {
        let lower = part.trim().to_ascii_lowercase();
        if lower == "gnome" || lower.starts_with("gnome-") {
            hasGnome = true;
        }
        if matches!(
            lower.as_str(),
            "ubuntu"
                | "pop"
                | "zorin"
                | "budgie"
                | "cinnamon"
                | "flashback"
                | "kde"
                | "xfce"
                | "mate"
                | "lxqt"
                | "deepin"
                | "ukui"
        ) {
            hasTrayVariant = true;
        }
    }
    hasGnome && !hasTrayVariant
}

#[cfg(target_os = "linux")]
fn probeStatusNotifierWatcher() -> bool {
    use std::process::{Command, Stdio};

    let mut gdbus = Command::new("gdbus");
    coda_core::linuxEnv::stripFlatpakLibraryPath(&mut gdbus);
    gdbus
        .args([
            "call",
            "--session",
            "--timeout",
            "2",
            "--dest",
            "org.freedesktop.DBus",
            "--object-path",
            "/org/freedesktop/DBus",
            "--method",
            "org.freedesktop.DBus.NameHasOwner",
            "org.kde.StatusNotifierWatcher",
        ])
        .stdin(Stdio::null());
    if let Ok(output) = gdbus.output()
        && output.status.success()
    {
        return String::from_utf8_lossy(&output.stdout).contains("true");
    }

    let mut dbusSend = Command::new("dbus-send");
    coda_core::linuxEnv::stripFlatpakLibraryPath(&mut dbusSend);
    dbusSend
        .args([
            "--session",
            "--print-reply=literal",
            "--reply-timeout=2000",
            "--dest=org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus.NameHasOwner",
            "string:org.kde.StatusNotifierWatcher",
        ])
        .stdin(Stdio::null());
    if let Ok(output) = dbusSend.output()
        && output.status.success()
    {
        return String::from_utf8_lossy(&output.stdout).contains("true");
    }
    false
}

#[cfg(target_os = "linux")]
fn markTrayReady(app: &AppHandle, waitForProbe: bool) {
    if !isVanillaGnomeDesktop() {
        app.state::<Navigation>()
            .trayAvailable
            .store(true, Ordering::Release);
        return;
    }
    // 原生 GNOME 默认没有 AppIndicator 托盘扩展：先保守标记不可用，再后台探测是否存在活跃的
    // StatusNotifierWatcher（例如用户自行安装了 AppIndicator 扩展）。
    app.state::<Navigation>()
        .trayAvailable
        .store(false, Ordering::Release);
    let handle = app.clone();
    let (tx, rx) = std::sync::mpsc::sync_channel::<bool>(1);
    let _ = std::thread::Builder::new()
        .name("coda-tray-probe".to_owned())
        .spawn(move || {
            let available = probeStatusNotifierWatcher();
            handle
                .state::<Navigation>()
                .trayAvailable
                .store(available, Ordering::Release);
            if !available {
                tracing::info!(
                    "检测到原生 GNOME 桌面且未启用 StatusNotifierWatcher 托盘服务，关闭主窗口将直接退出应用"
                );
            }
            let _ = tx.send(available);
        });
    if waitForProbe {
        let _ = rx.recv_timeout(Duration::from_millis(150));
    }
}

fn navigateUrl(port: u16, remote: bool) -> std::io::Result<tauri::Url> {
    let path = if remote {
        "/?desktop=1&remote=1"
    } else {
        "/?desktop=1"
    };
    loopback_url(port, path)
}

/// 全部页面窗口共用的 WebView2 数据目录。
#[cfg(windows)]
fn webviewDataDirectory() -> std::io::Result<std::path::PathBuf> {
    let layout = crate::layout::Layout::load()?;
    let profile = if cfg!(debug_assertions) || crate::desktop::isSmoke() {
        layout.resolve_data_roots()?.0.data
    } else {
        layout.install
    };
    Ok(profile.join("WebView2"))
}

/// 主窗口与模块窗口共用的构建部分：导航策略、外链交给系统打开、macOS / Windows 自绘外观注入。
fn pageWindowBuilder<'a>(
    app: &'a AppHandle,
    label: &str,
    url: tauri::Url,
    title: &str,
) -> tauri::Result<WebviewWindowBuilder<'a, tauri::Wry, AppHandle>> {
    let handle = app.clone();
    let opener = app.clone();
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::External(url))
        .title(title)
        .incognito(cfg!(debug_assertions) || crate::desktop::isSmoke())
        .on_navigation(move |url| {
            handle.state::<Navigation>().policy.allows_navigation(url)
        })
        .on_new_window(move |url, _| {
            if NavigationPolicy::is_external_openable(&url) {
                let opener = opener.clone();
                let target = url.as_str().to_owned();
                tauri::async_runtime::spawn_blocking(move || {
                    if let Err(err) = opener.opener().open_url(&target, None::<&str>) {
                        tracing::warn!("打開外部連結失敗：{err}");
                    }
                });
            }
            NewWindowResponse::Deny
        });
    #[cfg(target_os = "macos")]
    {
        use tauri::{
            TitleBarStyle,
            window::{Effect, EffectsBuilder},
        };
        builder = builder
            .transparent(true)
            .hidden_title(true)
            .title_bar_style(TitleBarStyle::Overlay)
            .initialization_script(include_str!("macChrome.js"))
            .effects(
                EffectsBuilder::new()
                    .effect(Effect::LiquidGlassRegular)
                    .effect(Effect::UnderWindowBackground)
                    .build(),
            );
    }
    #[cfg(windows)]
    {
        use tauri::window::{Effect, EffectsBuilder};
        // 模块窗口与主窗口共用同一 WebView2 数据目录，页面本地存储与登录态一致。
        builder = builder
            .decorations(false)
            .transparent(true)
            .initialization_script(include_str!("winChrome.js"))
            .data_directory(webviewDataDirectory()?)
            .effects(EffectsBuilder::new().effect(Effect::Mica).build());
    }
    Ok(builder)
}

fn buildMainWindow(app: &AppHandle, port: u16, remote: bool) -> tauri::Result<()> {
    let url = navigateUrl(port, remote)?;
    // 只有主窗口的页面加载会重置协议就绪与页面世代状态；模块窗口不碰这两项。
    let mut builder = pageWindowBuilder(app, "main", url, crate::native::currentAppName())?
        .on_page_load(|window, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                let nav = window.state::<Navigation>();
                nav.protocolReady.store(false, Ordering::Release);
                nav.policy.mark_loading();
            }
        });
    #[cfg(target_os = "linux")]
    {
        let monitor = match app.primary_monitor()? {
            Some(monitor) => Some(monitor),
            None => app.available_monitors()?.into_iter().next(),
        };
        if let Some(monitor) = monitor {
            let area = monitor.work_area();
            let size = area.size.to_logical::<f64>(monitor.scale_factor());
            let origin = area.position.to_logical::<f64>(monitor.scale_factor());
            if size.width > 0.0 && size.height > 0.0 {
                let min = (mainMinSize.0.min(size.width), mainMinSize.1.min(size.height));
                let w = (size.width - 64.0).clamp(min.0, 1280.0);
                let h = (size.height - 64.0).clamp(min.1, 960.0);
                builder = builder.inner_size(w, h).min_inner_size(min.0, min.1);
                if !isWayland() {
                    builder = builder.position(
                        origin.x + (size.width - w) / 2.0,
                        origin.y + (size.height - h) / 2.0,
                    );
                }
            } else {
                builder = builder
                    .inner_size(mainDefaultSize.0, mainDefaultSize.1)
                    .min_inner_size(mainMinSize.0, mainMinSize.1);
            }
        } else {
            builder = builder
                .inner_size(mainDefaultSize.0, mainDefaultSize.1)
                .min_inner_size(mainMinSize.0, mainMinSize.1);
        }
    }
    #[cfg(not(target_os = "linux"))]
    if let Some(monitor) = app.primary_monitor()? {
        let area = monitor.work_area();
        let size = area.size.to_logical::<f64>(monitor.scale_factor());
        let origin = area.position.to_logical::<f64>(monitor.scale_factor());
        let min = (680.0f64.min(size.width), 500.0f64.min(size.height));
        let w = (size.width - 64.0).clamp(min.0, 1280.0);
        let h = (size.height - 64.0).clamp(min.1, 960.0);
        builder = builder
            .inner_size(w, h)
            .min_inner_size(min.0, min.1)
            .position(
                origin.x + (size.width - w) / 2.0,
                origin.y + (size.height - h) / 2.0,
            );
    }
    let holding_splash = app.state::<splash::Splash>().is_holding_window();
    if holding_splash {
        builder = builder.visible(false);
    }
    let main = builder.build()?;
    let window = main.clone();
    main.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            #[cfg(target_os = "linux")]
            if shouldHideMainWindowOnClose(window.app_handle()) {
                let _ = window.hide();
            } else {
                window.app_handle().exit(0);
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = window.hide();
            }
        }
        WindowEvent::DragDrop(drop) => forwardFileDrop(&window, drop),
        _ => (),
    });
    #[cfg(any(windows, target_os = "macos"))]
    chrome::attach(&main)?;
    #[cfg(target_os = "linux")]
    configureLinuxWebView(&main);
    if holding_splash {
        app.state::<splash::Splash>()
            .ensure_visible_if_revealed(app);
    }
    Ok(())
}

/// WebKitGTK 不处理授权请求时默认拒绝，页面的网页通知与麦克风录音请求都会静默失败；
/// 这里仅对受控本机回环源放行网页通知与纯音频麦克风授权（拒绝摄像头与屏幕采集），并挂接通知点击信号以唤起聚焦主窗口。
#[cfg(target_os = "linux")]
fn configureLinuxWebView(window: &WebviewWindow) {
    let appHandle = window.app_handle().clone();
    let _ = window.with_webview(move |view| {
        use glib::prelude::*;
        use webkit2gtk::{
            NotificationPermissionRequest, PermissionRequestExt, UserMediaPermissionRequest,
            UserMediaPermissionRequestExt, WebViewExt,
        };
        let webview = view.inner();
        let permApp = appHandle.clone();
        webview.connect_permission_request(move |view, request| {
            let allowedOrigin = view
                .uri()
                .and_then(|raw| tauri::Url::parse(raw.as_str()).ok())
                .is_some_and(|url| permApp.state::<Navigation>().policy.allows_navigation(&url));
            if !allowedOrigin {
                return false;
            }
            if request.is::<NotificationPermissionRequest>() {
                request.allow();
                return true;
            }
            if let Some(mediaReq) = request.downcast_ref::<UserMediaPermissionRequest>() {
                let isDisplay = mediaReq
                    .has_property("is-for-display-device", Some(bool::static_type()))
                    && mediaReq.property::<bool>("is-for-display-device");
                if mediaReq.is_for_audio_device() && !mediaReq.is_for_video_device() && !isDisplay {
                    request.allow();
                    return true;
                }
            }
            false
        });
        webview.connect_show_notification(move |_, notification| {
            let app = appHandle.clone();
            notification.connect_local("clicked", false, move |_| {
                activate(&app);
                None
            });
            false
        });
    });
}

#[cfg(target_os = "linux")]
fn readLinuxPreferDarkTheme(layout: &crate::layout::Layout) -> Option<bool> {
    let Ok((roots, _, _)) = layout.resolve_data_roots() else {
        return Some(true);
    };
    let Ok(raw) = std::fs::read(roots.data.join("settings.json")) else {
        return Some(true);
    };
    let Ok(parsed) = serde_json::from_slice::<Value>(&raw) else {
        return Some(true);
    };
    match parsed
        .get("settings")
        .and_then(|s| s.get("ui"))
        .and_then(|u| u.get("theme"))
        .and_then(Value::as_str)
    {
        Some("light") => Some(false),
        Some("system") => None,
        _ => Some(true),
    }
}

/// 启动时按 `settings.json` 中的 `ui.theme`（缺省暗色）同步 GTK 暗色标题栏偏好，
/// 避免浅色 KDE / GNOME 系统主题下出现白标题栏配深色页面的割裂观感。
#[cfg(target_os = "linux")]
pub(crate) fn applyLinuxGtkTheme(layout: &crate::layout::Layout) {
    use glib::prelude::ObjectExt;

    let Some(preferDark) = readLinuxPreferDarkTheme(layout) else {
        return;
    };
    if let Some(settings) = gtk::Settings::default() {
        settings.set_property("gtk-application-prefer-dark-theme", preferDark);
    }
}

fn moduleLabel(module: &str) -> String {
    format!("{moduleLabelPrefix}{module}")
}

fn moduleOfLabel(label: &str) -> Option<&str> {
    label
        .strip_prefix(moduleLabelPrefix)
        .filter(|module| isModuleWindowId(module))
}

fn focusWindow(window: &WebviewWindow) {
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// 嵌入脚本的 JSON：另行转义 U+2028 / U+2029，避免旧引擎把它们当作换行。
fn scriptJson(value: &Value) -> String {
    value
        .to_string()
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn dispatchPageEvent(window: &WebviewWindow, name: &str, detail: &Value) -> tauri::Result<()> {
    window.eval(format!(
        "window.dispatchEvent(new CustomEvent('{name}',{{detail:{}}}))",
        scriptJson(detail)
    ))
}

/// 在主窗口派发 `coda:module-window`（`closed` / `focused`）。
fn notifyMainWindow(app: &AppHandle, detail: &Value) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = dispatchPageEvent(&main, "coda:module-window", detail);
    }
}

/// 当前聚焦的页面窗口：模块窗口聚焦时返回它，否则返回主窗口（供 macOS 原生菜单与系统文件拖出使用）。
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn focusedPageWindow(app: &AppHandle) -> Option<WebviewWindow> {
    app.webview_windows()
        .into_iter()
        .find(|(label, window)| {
            moduleOfLabel(label).is_some() && window.is_focused().unwrap_or(false)
        })
        .map(|(_, window)| window)
        .or_else(|| app.get_webview_window("main"))
}

/// 窗口当前的位置尺寸（逻辑像素）；最小化、最大化或全屏时不记录，保留上一次的普通位置。
/// 位置取外框左上角，尺寸取内容区（与打开时的 `inner_size` 对应；macOS 叠加标题栏与 Windows 无边框窗口两者相同）。
/// Linux Wayland 不提供全局窗口坐标，仅采集有效宽高，不读取无意义的 `(0, 0)` 坐标。
#[cfg(target_os = "linux")]
fn normalBounds(window: &WebviewWindow) -> Option<WindowBounds> {
    let wayland = isWayland();
    let minimized = if wayland {
        window.is_minimized().unwrap_or(false)
    } else {
        window.is_minimized().unwrap_or(true)
    };
    if minimized
        || window.is_maximized().unwrap_or(false)
        || window.is_fullscreen().unwrap_or(false)
    {
        return None;
    }
    let scale = window.scale_factor().ok()?;
    let size = window.inner_size().ok()?.to_logical::<f64>(scale);
    if size.width <= 0.0 || size.height <= 0.0 {
        return None;
    }
    if wayland {
        return Some(WindowBounds {
            x: 0.0,
            y: 0.0,
            width: size.width,
            height: size.height,
        });
    }
    let position = window.outer_position().ok()?.to_logical::<f64>(scale);
    Some(WindowBounds {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    })
}

#[cfg(not(target_os = "linux"))]
fn normalBounds(window: &WebviewWindow) -> Option<WindowBounds> {
    if window.is_minimized().unwrap_or(true)
        || window.is_maximized().unwrap_or(false)
        || window.is_fullscreen().unwrap_or(false)
    {
        return None;
    }
    let scale = window.scale_factor().ok()?;
    let position = window.outer_position().ok()?.to_logical::<f64>(scale);
    let size = window.inner_size().ok()?.to_logical::<f64>(scale);
    (size.width > 0.0 && size.height > 0.0).then_some(WindowBounds {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    })
}

const moduleBoundsSettle: Duration = Duration::from_millis(600);

/// 记下模块窗口的普通位置尺寸，停下后转告主窗口保存：应用直接退出时收不到 `closed`，重启只能靠这份记录恢复位置。
fn recordModuleBounds(window: &WebviewWindow, module: &str) {
    #[allow(unused_mut)]
    let Some(mut bounds) = normalBounds(window) else {
        return;
    };
    let revision = {
        let nav = window.state::<Navigation>();
        let mut windows = nav.moduleWindows.lock().unwrap();
        let state = windows.entry(module.to_owned()).or_default();
        #[cfg(target_os = "linux")]
        if isWayland()
            && let Some(prev) = state.bounds
        {
            // Wayland 下不覆写历史坐标，仅保留宽高变更。
            bounds.x = prev.x;
            bounds.y = prev.y;
        }
        if state.bounds == Some(bounds) {
            return;
        }
        state.bounds = Some(bounds);
        state.boundsRevision += 1;
        state.boundsRevision
    };
    let app = window.app_handle().clone();
    let module = module.to_owned();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(moduleBoundsSettle).await;
        let settled = app
            .state::<Navigation>()
            .moduleWindows
            .lock()
            .unwrap()
            .get(&module)
            .filter(|state| state.boundsRevision == revision)
            .and_then(|state| state.bounds);
        if let Some(bounds) = settled {
            notifyMainWindow(
                &app,
                &json!({ "type": "moved", "module": module, "bounds": bounds }),
            );
        }
    });
}

/// 关闭请求是否交给页面确认：页面已接手（正在走离开确认）时总是交给页面；否则 3 秒内第二次请求时放行，直接关闭。
fn deferModuleClose(window: &WebviewWindow, module: &str) -> bool {
    let nav = window.state::<Navigation>();
    let mut windows = nav.moduleWindows.lock().unwrap();
    let state = windows.entry(module.to_owned()).or_default();
    let now = Instant::now();
    if state
        .closeHeldAt
        .is_some_and(|at| now.duration_since(at) < moduleCloseHold)
    {
        return true;
    }
    if state
        .closeRequestedAt
        .is_some_and(|at| now.duration_since(at) < moduleCloseRetry)
    {
        return false;
    }
    state.closeRequestedAt = Some(now);
    true
}

#[derive(Clone, Copy)]
struct LogicalArea {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

fn workAreas(app: &AppHandle) -> (Vec<LogicalArea>, Option<LogicalArea>) {
    let logical = |monitor: &tauri::Monitor| {
        let scale = monitor.scale_factor();
        let area = monitor.work_area();
        let origin = area.position.to_logical::<f64>(scale);
        let size = area.size.to_logical::<f64>(scale);
        LogicalArea {
            x: origin.x,
            y: origin.y,
            width: size.width,
            height: size.height,
        }
    };
    let all = app
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(logical)
        .collect::<Vec<_>>();
    let primary = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|monitor| logical(&monitor))
        .or_else(|| all.first().copied());
    (all, primary)
}

/// 新模块窗口的位置尺寸：页面给的位置能落在某个显示器工作区内（标题栏可见、横向至少露出 120 像素）就用它，
/// 否则在主显示器工作区居中；没有位置时默认 1100×780 居中。
fn moduleWindowPlacement(app: &AppHandle, requested: Option<WindowBounds>) -> Option<WindowBounds> {
    const titleStrip: f64 = 32.0;
    let (areas, primary) = workAreas(app);
    if let Some(bounds) = requested {
        let width = bounds.width.max(moduleMinSize.0);
        let height = bounds.height.max(moduleMinSize.1);
        let visible = areas.iter().find(|area| {
            let overlap = (bounds.x + width).min(area.x + area.width) - bounds.x.max(area.x);
            overlap >= width.min(120.0)
                && bounds.y >= area.y
                && bounds.y + titleStrip <= area.y + area.height
        });
        if let Some(area) = visible {
            return Some(WindowBounds {
                x: bounds.x,
                y: bounds.y,
                width: width.min(area.width.max(moduleMinSize.0)),
                height: height.min(area.height.max(moduleMinSize.1)),
            });
        }
    }
    let area = primary?;
    let (preferredWidth, preferredHeight) = requested
        .map(|bounds| (bounds.width, bounds.height))
        .unwrap_or(moduleDefaultSize);
    let width = preferredWidth
        .min(area.width - 32.0)
        .max(moduleMinSize.0.min(area.width));
    let height = preferredHeight
        .min(area.height - 32.0)
        .max(moduleMinSize.1.min(area.height));
    Some(WindowBounds {
        x: area.x + (area.width - width) / 2.0,
        y: area.y + (area.height - height) / 2.0,
        width,
        height,
    })
}

struct CreatingModuleGuard<'a> {
    nav: &'a Navigation,
    module: String,
}
impl Drop for CreatingModuleGuard<'_> {
    fn drop(&mut self) {
        self.nav.creatingModules.lock().unwrap().remove(&self.module);
    }
}

/// 打开模块独立窗口（已开则带到前台）。会阻塞到窗口建好，须在后台线程调用。
pub fn openModuleWindow(app: &AppHandle, request: &ModuleWindowOpen) -> Result<(), String> {
    let module = request.module.as_str();
    if !isModuleWindowId(module) {
        return Err("该模块不能在独立窗口中打开".to_owned());
    }
    let label = moduleLabel(module);
    if let Some(window) = app.get_webview_window(&label) {
        focusWindow(&window);
        return Ok(());
    }
    let nav = app.state::<Navigation>();
    if !nav.creatingModules.lock().unwrap().insert(module.to_owned()) {
        // 同一模块的窗口正在建立，建好后会自行获得焦点。
        return Ok(());
    }
    let _creating = CreatingModuleGuard {
        nav: &nav,
        module: module.to_owned(),
    };
    if let Some(window) = app.get_webview_window(&label) {
        focusWindow(&window);
        return Ok(());
    }
    let port = nav.port();
    if port == 0 {
        return Err("本机服务尚未就绪".to_owned());
    }
    let remote = if nav.remote() { "&remote=1" } else { "" };
    let mut url = loopback_url(port, &format!("/?desktop=1&window={module}{remote}"))
        .map_err(|err| err.to_string())?;
    url.set_fragment(Some(&request.route));
    nav.moduleWindows.lock().unwrap().remove(module);
    let window = buildModuleWindow(app, &label, url, request).map_err(|err| {
        tracing::warn!(module, "建立模块独立窗口失败：{err}");
        "无法打开独立窗口".to_owned()
    })?;
    tracing::info!(module, "已打开模块独立窗口");
    focusWindow(&window);
    Ok(())
}

fn buildModuleWindow(
    app: &AppHandle,
    label: &str,
    url: tauri::Url,
    request: &ModuleWindowOpen,
) -> tauri::Result<WebviewWindow> {
    #[cfg(target_os = "linux")]
    let (window, wayland) = {
        let wayland = isWayland();
        let mut builder = pageWindowBuilder(app, label, url, &request.title)?;
        if wayland {
            // Wayland 下不应用屏幕坐标，仅按工作区与最小尺寸安全约束宽高。
            let (_, primary) = workAreas(app);
            let (preferredWidth, preferredHeight) = request
                .bounds
                .map(|bounds| (bounds.width, bounds.height))
                .unwrap_or(moduleDefaultSize);
            let (minSize, width, height) =
                match primary.filter(|area| area.width > 0.0 && area.height > 0.0) {
                    Some(area) => {
                        let min = (
                            moduleMinSize.0.min(area.width),
                            moduleMinSize.1.min(area.height),
                        );
                        let width = preferredWidth
                            .min((area.width - 32.0).max(min.0))
                            .max(min.0);
                        let height = preferredHeight
                            .min((area.height - 32.0).max(min.1))
                            .max(min.1);
                        (min, width, height)
                    }
                    None => (
                        moduleMinSize,
                        preferredWidth.max(moduleMinSize.0),
                        preferredHeight.max(moduleMinSize.1),
                    ),
                };
            builder = builder
                .min_inner_size(minSize.0, minSize.1)
                .inner_size(width, height);
        } else {
            builder = builder.min_inner_size(moduleMinSize.0, moduleMinSize.1);
            builder = match moduleWindowPlacement(app, request.bounds) {
                Some(bounds) => builder
                    .inner_size(bounds.width, bounds.height)
                    .position(bounds.x, bounds.y),
                None => {
                    let (width, height) = request
                        .bounds
                        .map(|bounds| {
                            (
                                bounds.width.max(moduleMinSize.0),
                                bounds.height.max(moduleMinSize.1),
                            )
                        })
                        .unwrap_or(moduleDefaultSize);
                    builder.inner_size(width, height)
                }
            };
        }
        let window = builder.build()?;
        if wayland
            && let Some(prev) = request.bounds
            && (prev.x != 0.0 || prev.y != 0.0)
        {
            let nav = window.state::<Navigation>();
            let mut windows = nav.moduleWindows.lock().unwrap();
            windows.entry(request.module.clone()).or_default().bounds = Some(prev);
        }
        (window, wayland)
    };
    #[cfg(not(target_os = "linux"))]
    let window = {
        let mut builder = pageWindowBuilder(app, label, url, &request.title)?
            .min_inner_size(moduleMinSize.0, moduleMinSize.1);
        builder = match moduleWindowPlacement(app, request.bounds) {
            Some(bounds) => builder
                .inner_size(bounds.width, bounds.height)
                .position(bounds.x, bounds.y),
            None => builder.inner_size(moduleDefaultSize.0, moduleDefaultSize.1),
        };
        builder.build()?
    };
    let module = request.module.clone();
    let handle = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            if deferModuleClose(&handle, &module) {
                api.prevent_close();
                let _ = handle
                    .eval("window.dispatchEvent(new CustomEvent('coda:window-close-requested'))");
            }
        }
        #[cfg(target_os = "linux")]
        WindowEvent::Moved(_) if !wayland => recordModuleBounds(&handle, &module),
        #[cfg(not(target_os = "linux"))]
        WindowEvent::Moved(_) => recordModuleBounds(&handle, &module),
        WindowEvent::Resized(_) => recordModuleBounds(&handle, &module),
        WindowEvent::Focused(true) => notifyMainWindow(
            handle.app_handle(),
            &json!({ "type": "focused", "module": module }),
        ),
        WindowEvent::DragDrop(drop) => forwardFileDrop(&handle, drop),
        WindowEvent::Destroyed => {
            let bounds = handle
                .state::<Navigation>()
                .moduleWindows
                .lock()
                .unwrap()
                .remove(&module)
                .and_then(|state| state.bounds);
            tracing::info!(module, "模块独立窗口已关闭");
            notifyMainWindow(
                handle.app_handle(),
                &json!({ "type": "closed", "module": module, "bounds": bounds }),
            );
        }
        _ => (),
    });
    recordModuleBounds(&window, &request.module);
    #[cfg(target_os = "linux")]
    configureLinuxWebView(&window);
    #[cfg(any(windows, target_os = "macos"))]
    if let Err(err) = chrome::attach(&window) {
        let _ = window.destroy();
        return Err(err);
    }
    Ok(window)
}

#[cfg(feature = "product-bot")]
const deviceScreenLabel: &str = "deviceScreen";

/// 在虚拟屏上显示窗口列表或底部横条，两者共用一个置顶无边框窗口，页面按状态切换内容。
#[cfg(feature = "product-bot")]
pub fn showDeviceScreen(
    app: &AppHandle,
    bounds: Option<coda_device_screen::protocol::Rect>,
) -> Result<(), String> {
    let existing = app.get_webview_window(deviceScreenLabel);
    let Some(bounds) = bounds else {
        return existing.map_or(Ok(()), |window| window.destroy().map_err(|err| err.to_string()));
    };
    // 工作进程在 macOS 给逻辑点，在 Windows 给物理像素。
    #[cfg(windows)]
    let (position, size) = (
        tauri::PhysicalPosition::new(bounds.x, bounds.y),
        tauri::PhysicalSize::new(bounds.width, bounds.height),
    );
    #[cfg(not(windows))]
    let (position, size) = (
        tauri::LogicalPosition::new(bounds.x, bounds.y),
        tauri::LogicalSize::new(bounds.width, bounds.height),
    );
    let window = match existing {
        Some(window) => window,
        None => {
            let port = app.state::<Navigation>().port();
            if port == 0 {
                return Err("本机服务尚未就绪".to_owned());
            }
            let url = loopback_url(port, "/deviceScreen.html?desktop=1").map_err(|err| err.to_string())?;
            let handle = app.clone();
            let builder = WebviewWindowBuilder::new(app, deviceScreenLabel, WebviewUrl::External(url))
                .title(coda_device_screen::protocol::surfaceTitle)
                .decorations(false)
                .shadow(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .focused(false)
                .accept_first_mouse(true)
                .visible(false)
                .on_navigation(move |url| handle.state::<Navigation>().policy.allows_navigation(url))
                .on_new_window(|_, _| NewWindowResponse::Deny);
            #[cfg(windows)]
            let builder = builder
                .data_directory(webviewDataDirectory().map_err(|err| err.to_string())?);
            builder.build().map_err(|err| err.to_string())?
        }
    };
    let place = || {
        // 移到另一块屏后缩放比例可能变化，大小须在移动之后设定。
        window.set_position(position)?;
        window.set_size(size)?;
        // macOS 改大小时固定左下角，须再放回原位。
        window.set_position(position)?;
        window.show()
    };
    place().map_err(|err: tauri::Error| err.to_string())
}

/// 聚焦模块独立窗口；`"main"` 聚焦（必要时建立）主窗口。
pub fn focusModuleWindow(app: &AppHandle, module: &str) -> Result<(), String> {
    if module == "main" {
        activate(app);
        return Ok(());
    }
    let window = app
        .get_webview_window(&moduleLabel(module))
        .ok_or_else(|| "独立窗口不存在".to_owned())?;
    focusWindow(&window);
    Ok(())
}

/// 页面接手 / 放弃关闭请求；放弃时同时清掉上次请求时间，下一次关闭重新交给页面确认。
pub fn holdModuleWindowClose(app: &AppHandle, module: &str, hold: bool) {
    let nav = app.state::<Navigation>();
    let mut windows = nav.moduleWindows.lock().unwrap();
    let state = windows.entry(module.to_owned()).or_default();
    state.closeHeldAt = hold.then(Instant::now);
    if !hold {
        state.closeRequestedAt = None;
    }
}

/// 直接关闭模块独立窗口（页面已完成离开确认）；窗口已不存在视为成功。
pub fn closeModuleWindow(app: &AppHandle, module: &str) -> Result<(), String> {
    match app.get_webview_window(&moduleLabel(module)) {
        Some(window) => window.destroy().map_err(|err| err.to_string()),
        None => Ok(()),
    }
}

/// 关闭全部模块独立窗口（主窗口重新导航或切换连接设备时，旧页面已不对应当前服务）。
pub fn closeModuleWindows(app: &AppHandle) {
    for (label, window) in app.webview_windows() {
        if moduleOfLabel(&label).is_some()
            && let Err(err) = window.destroy()
        {
            tracing::warn!(label, "关闭模块独立窗口失败：{err}");
        }
    }
}

pub fn listModuleWindows(app: &AppHandle) -> Vec<ModuleWindowInfo> {
    let nav = app.state::<Navigation>();
    let mut list = app
        .webview_windows()
        .into_iter()
        .filter_map(|(label, window)| {
            let module = moduleOfLabel(&label)?.to_owned();
            let bounds = normalBounds(&window).or_else(|| {
                nav.moduleWindows
                    .lock()
                    .unwrap()
                    .get(&module)
                    .and_then(|state| state.bounds)
            });
            Some(ModuleWindowInfo {
                focused: window.is_focused().unwrap_or(false),
                module,
                bounds,
            })
        })
        .collect::<Vec<_>>();
    list.sort_by(|a, b| a.module.cmp(&b.module));
    list
}

/// 把消息投递到目标窗口（`"main"` 或模块 ID），页面收到 `coda:window-message` 事件。
pub fn postWindowMessage(app: &AppHandle, target: &str, message: &Value) -> Result<(), String> {
    let label = if target == "main" {
        "main".to_owned()
    } else {
        moduleLabel(target)
    };
    let window = app
        .get_webview_window(&label)
        .ok_or_else(|| "目标窗口不存在".to_owned())?;
    dispatchPageEvent(&window, "coda:window-message", message).map_err(|err| err.to_string())
}

pub fn event(app: &AppHandle, event: Event) -> tauri::Result<()> {
    let state = app.state::<Navigation>();
    match event {
        Event::Navigate {
            port,
            remote,
            open,
            quit,
            startHidden,
        } if port != 0 => {
            // 服务换了端口或连接设备，旧模块窗口里的页面已不对应当前服务。
            closeModuleWindows(app);
            let url = navigateUrl(port, remote)?;
            state.protocolReady.store(false, Ordering::Release);
            state.remote.store(remote, Ordering::Release);
            #[cfg(windows)]
            if state.port() != port {
                chrome::allowControls(app, port)?;
            }
            state.policy.approve_loopback(port)?;
            // 发布前启动检查（smokeLaunch.ts）从 stdout 读取这一行拿端口，保留终端输出。
            #[allow(clippy::disallowed_macros)]
            {
                println!("桌面服务：http://127.0.0.1:{port}");
            }
            tracing::info!(port, "桌面服务已启动");
            #[cfg(target_os = "linux")]
            let (mut activateRequested, effectiveHidden) = {
                if !state.trayCreated.swap(true, Ordering::AcqRel) {
                    match tray(app, &open, &quit) {
                        Ok(()) => markTrayReady(app, startHidden),
                        Err(err) => {
                            state.trayAvailable.store(false, Ordering::Release);
                            tracing::warn!("系統托盤初始化失敗，將以降級模式運行：{err}");
                        }
                    }
                }
                let activateRequested = state.pendingActivate.swap(false, Ordering::SeqCst);
                let canHideToTray = shouldHideMainWindowOnClose(app);
                let effectiveHidden = startHidden && !activateRequested && canHideToTray;
                if startHidden && !activateRequested && !canHideToTray {
                    tracing::info!("当前桌面环境无可用系统托盘，已取消无窗常驻并直接显示主窗口");
                }
                (activateRequested, effectiveHidden)
            };
            #[cfg(not(target_os = "linux"))]
            let (mut activateRequested, effectiveHidden) = {
                if !state.trayCreated.swap(true, Ordering::AcqRel)
                    && let Err(err) = tray(app, &open, &quit)
                {
                    state.trayCreated.store(false, Ordering::Release);
                    return Err(err);
                }
                let activateRequested = state.pendingActivate.swap(false, Ordering::SeqCst);
                let effectiveHidden = startHidden && !activateRequested;
                (activateRequested, effectiveHidden)
            };
            if let Some(main) = app.get_webview_window("main") {
                *state.deferredTarget.lock().unwrap() = Some((port, remote));
                main.navigate(url)?;
                if activateRequested {
                    activate(app);
                }
            } else {
                let mut shouldCreate = !effectiveHidden;
                if effectiveHidden {
                    *state.deferredTarget.lock().unwrap() = Some((port, remote));
                    if state.pendingActivate.swap(false, Ordering::SeqCst) {
                        activateRequested = true;
                        shouldCreate = true;
                    } else {
                        tracing::info!("桌面服务已无窗常驻（托盘）");
                    }
                }
                if shouldCreate {
                    if state
                        .creatingWindow
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                    {
                        *state.deferredTarget.lock().unwrap() = Some((port, remote));
                        return Ok(());
                    }
                    let _guard = CreatingWindowGuard(&state.creatingWindow);
                    if let Some(main) = app.get_webview_window("main") {
                        *state.deferredTarget.lock().unwrap() = Some((port, remote));
                        main.navigate(url)?;
                        if activateRequested {
                            focusExistingMainWindow(app);
                        }
                    } else {
                        buildMainWindow(app, port, remote)?;
                        *state.deferredTarget.lock().unwrap() = Some((port, remote));
                        if state.pendingActivate.swap(false, Ordering::SeqCst)
                            && !app.state::<splash::Splash>().is_holding_window()
                        {
                            focusExistingMainWindow(app);
                        }
                    }
                }
            }
        }
        Event::Ready { failed } => {
            app.state::<splash::Splash>().finish(app);
            let generation = state.policy.generation();
            let updater = app.state::<crate::update::Updater>();
            if updater.has_transaction() || updater.is_recovering() {
                if let Ok(ok) = crate::page::startup(app, failed) {
                    state.policy.mark_ready(generation, ok);
                    updater.recovered(app, ok);
                    updater.confirm(ok);
                }
            } else {
                state.policy.mark_ready(generation, !failed);
            }
            if failed {
                tracing::error!("桌面頁面回報啟動失敗");
            } else {
                tracing::info!("桌面頁面已就緒");
            }
        }
        Event::Navigate { .. } => {
            return Err(tauri::Error::Io(std::io::Error::other("桌面連線缺少端口")));
        }
    }
    Ok(())
}
