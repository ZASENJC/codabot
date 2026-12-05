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

pub struct Navigation {
    pub policy: NavigationPolicy,
    remote: AtomicBool,
    protocolReady: AtomicBool,
    pendingProtocols: Mutex<Vec<(String, Value)>>,
}
impl Default for Navigation {
    fn default() -> Self {
        Self {
            policy: NavigationPolicy::new(false),
            remote: AtomicBool::new(false),
            protocolReady: AtomicBool::new(false),
            pendingProtocols: Mutex::new(Vec::new()),
        }
    }
}
impl Navigation {
    pub fn clear_port(&self) {
        self.policy.revoke();
    }
    pub fn port(&self) -> u16 {
        self.policy.port()
    }
    pub fn remote(&self) -> bool {
        self.remote.load(Ordering::Acquire)
    }
    pub fn set_remote(&self, remote: bool) {
        self.remote.store(remote, Ordering::Release);
    }
}

pub enum Event {
    Navigate {
        port: u16,
        remote: bool,
        open: String,
        quit: String,
    },
    Ready {
        failed: bool,
    },
}

pub fn activate(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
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
                eprintln!("處理桌面協議連結失敗：{err}");
            }
        }
        Err(_) => eprintln!("無效的 Coda 協議連結"),
    }
}

fn tray(app: &AppHandle, open: &str, quit: &str) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", open, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", quit, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &PredefinedMenuItem::separator(app)?, &quit])?;
    let icon = tauri::image::Image::from_bytes(include_bytes!(
        "../../../../brand/logo/macos/trayIcon@2x.png"
    ))?;
    TrayIconBuilder::new()
        .icon(icon)
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => activate(app),
            "quit" => app.exit(0),
            _ => (),
        })
        .build(app)?;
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
        } if port != 0 => {
            let path = if remote {
                "/?desktop=1&remote=1"
            } else {
                "/?desktop=1"
            };
            let url = loopback_url(port, path)?;
            state.protocolReady.store(false, Ordering::Release);
            state.remote.store(remote, Ordering::Release);
            state.policy.approve_loopback(port)?;
            println!("桌面服务：http://127.0.0.1:{port}");
            if let Some(main) = app.get_webview_window("main") {
                main.navigate(url)?;
            } else {
                tray(app, &open, &quit)?;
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
                            let _ = opener.opener().open_url(url.as_str(), None::<&str>);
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
                eprintln!("桌面頁面回報啟動失敗");
            } else {
                println!("桌面頁面已就緒");
            }
        }
        Event::Navigate { .. } => {
            return Err(tauri::Error::Io(std::io::Error::other("桌面連線缺少端口")));
        }
    }
    Ok(())
}
