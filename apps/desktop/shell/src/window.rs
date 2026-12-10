#![allow(non_snake_case, non_upper_case_globals)]
use crate::navigation::{NavigationPolicy, loopback_url};
use serde_json::Value;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use tauri::{
    AppHandle, DragDropEvent, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    webview::NewWindowResponse,
};
#[cfg(not(target_os = "macos"))]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
use tauri_plugin_opener::OpenerExt;

#[cfg(windows)]
#[path = "winChrome.rs"]
mod chrome;
#[cfg(target_os = "macos")]
#[path = "macChrome.rs"]
mod chrome;
#[cfg(target_os = "macos")]
#[path = "macMenu.rs"]
pub mod menu;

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
    deferredTarget: Mutex<Option<(u16, bool)>>,
    creatingWindow: AtomicBool,
    pendingActivate: AtomicBool,
}
impl Default for Navigation {
    fn default() -> Self {
        Self {
            policy: NavigationPolicy::new(false),
            remote: AtomicBool::new(false),
            protocolReady: AtomicBool::new(false),
            pendingProtocols: Mutex::new(Vec::new()),
            trayCreated: AtomicBool::new(false),
            deferredTarget: Mutex::new(None),
            creatingWindow: AtomicBool::new(false),
            pendingActivate: AtomicBool::new(false),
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
    let builder = TrayIconBuilder::new()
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

fn navigateUrl(port: u16, remote: bool) -> std::io::Result<tauri::Url> {
    let path = if remote {
        "/?desktop=1&remote=1"
    } else {
        "/?desktop=1"
    };
    loopback_url(port, path)
}

fn buildMainWindow(app: &AppHandle, port: u16, remote: bool) -> tauri::Result<()> {
    let url = navigateUrl(port, remote)?;
    let handle = app.clone();
    let opener = app.clone();
    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
        .title(crate::native::currentAppName())
        .incognito(cfg!(debug_assertions) || crate::desktop::isSmoke())
        .on_page_load(|window, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                let nav = window.state::<Navigation>();
                nav.protocolReady.store(false, Ordering::Release);
                nav.policy.mark_loading();
            }
        })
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
        let layout = crate::layout::Layout::load()?;
        let profile = if cfg!(debug_assertions) || crate::desktop::isSmoke() {
            layout.resolve_data_roots()?.0.data
        } else {
            layout.install
        };
        builder = builder
            .decorations(false)
            .transparent(true)
            .initialization_script(include_str!("winChrome.js"))
            .data_directory(profile.join("WebView2"))
            .effects(EffectsBuilder::new().effect(Effect::Mica).build());
    }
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
            let _ = window.hide();
        }
        WindowEvent::DragDrop(drop) => forwardFileDrop(&window, drop),
        _ => (),
    });
    #[cfg(any(windows, target_os = "macos"))]
    chrome::attach(&main)?;
    if holding_splash {
        app.state::<splash::Splash>()
            .ensure_visible_if_revealed(app);
    }
    Ok(())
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
            let url = navigateUrl(port, remote)?;
            state.protocolReady.store(false, Ordering::Release);
            state.remote.store(remote, Ordering::Release);
            state.policy.approve_loopback(port)?;
            // 发布前启动检查（smokeLaunch.ts）从 stdout 读取这一行拿端口，保留终端输出。
            #[allow(clippy::disallowed_macros)]
            {
                println!("桌面服务：http://127.0.0.1:{port}");
            }
            tracing::info!(port, "桌面服务已启动");
            if !state.trayCreated.swap(true, Ordering::AcqRel)
                && let Err(err) = tray(app, &open, &quit)
            {
                state.trayCreated.store(false, Ordering::Release);
                return Err(err);
            }
            let mut activateRequested = state.pendingActivate.swap(false, Ordering::SeqCst);
            let effectiveHidden = startHidden && !activateRequested;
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
