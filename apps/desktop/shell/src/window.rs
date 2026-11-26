use crate::{
    child::Backend,
    navigation::{NavigationPolicy, loopback_url},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use tauri::{
    AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent,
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
    queue: Mutex<Vec<String>>,
}
impl Default for Navigation {
    fn default() -> Self {
        Self {
            policy: NavigationPolicy::new(false),
            remote: AtomicBool::new(false),
            queue: Mutex::new(Vec::new()),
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
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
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
    Activate,
    Update {
        id: String,
        op: crate::update::Op,
        base: String,
        sha: String,
    },
    ApplyResponse {
        id: String,
        ok: bool,
    },
    Dispatch {
        action: String,
        detail: Value,
    },
}

pub fn activate(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
    }
}

#[cfg(not(debug_assertions))]
pub fn protocol(app: &AppHandle, url: String) {
    if url.len() > 8192 || !url.starts_with("coda://") {
        return;
    }
    let state = app.state::<Navigation>();
    let mut queue = state.queue.lock().unwrap();
    if state.port() != 0 {
        let _ = app
            .state::<Backend>()
            .send(json!({"type":"protocol","url":url}));
    } else if queue.len() < 20 && !queue.contains(&url) {
        queue.push(url);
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
                    .title("Coda Bot")
                    .incognito(cfg!(debug_assertions))
                    .on_page_load(|window, payload| {
                        if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                            window.state::<Navigation>().policy.mark_loading();
                            let _ = window.state::<Backend>().send(json!({"type":"loading"}));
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
                    let profile = if cfg!(debug_assertions) {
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
                main.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                });
                #[cfg(any(windows, target_os = "macos"))]
                chrome::attach(&main)?;
                if holding_splash {
                    app.state::<splash::Splash>()
                        .ensure_visible_if_revealed(app);
                }
            }
            for url in state.queue.lock().unwrap().drain(..) {
                let _ = app
                    .state::<Backend>()
                    .send(json!({"type":"protocol","url":url}));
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
        Event::Activate => activate(app),
        Event::Update { id, op, base, sha } => {
            crate::update::Updater::request(app, id, op, base, sha)
        }
        Event::ApplyResponse { id, ok } => {
            let app = app.clone();
            std::thread::spawn(move || crate::update::Updater::responded(&app, &id, ok));
        }
        Event::Dispatch { action, detail } => {
            let event = match action.as_str() {
                "login" => "coda:account-login",
                "install" => "coda:install-plugin",
                _ => return Ok(()),
            };
            if let Some(main) = app.get_webview_window("main") {
                activate(app);
                main.eval(format!("window.dispatchEvent(new CustomEvent('{event}',{{cancelable:true,detail:{detail}}}))"))?;
            }
        }
        Event::Navigate { .. } => {
            return Err(tauri::Error::Io(std::io::Error::other("桌面連線缺少端口")));
        }
    }
    Ok(())
}
