#[cfg(not(target_os = "android"))]
use crate::navigation::NavigationPolicy;

#[cfg(target_os = "android")]
#[allow(non_snake_case)]
mod androidShell {
    use crate::navigation::NavigationPolicy;
    use coda_mobile::{
        android::MobileHandle,
        protocol::{BunPhase, CodaNavAction, parseCodaNavAction},
    };
    use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
    use tauri_plugin_opener::OpenerExt;

    fn navigateToReadyProbe(app: &AppHandle) {
        let handle = app.state::<MobileHandle<tauri::Wry>>();
        let Ok(Some(probeUrl)) = handle.probeUrl() else {
            return;
        };
        let Some(port) = probeUrl.port() else {
            return;
        };
        let policy = app.state::<NavigationPolicy>();
        if policy.approve_loopback(port).is_err() {
            return;
        }
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.navigate(probeUrl);
        }
    }

    fn navigateToError(app: &AppHandle, message: Option<&str>) {
        app.state::<NavigationPolicy>().revoke();
        let Some(window) = app.get_webview_window("main") else {
            return;
        };
        let text = message
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("本地服务启动失败，请重试");
        let encoded: String = text
            .chars()
            .take(500)
            .flat_map(|ch| {
                let mut buf = [0u8; 4];
                let slice = ch.encode_utf8(&mut buf);
                if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
                    vec![ch]
                } else {
                    slice
                        .as_bytes()
                        .iter()
                        .flat_map(|b| format!("%{b:02X}").chars().collect::<Vec<_>>())
                        .collect()
                }
            })
            .collect();
        if let Ok(url) = tauri::Url::parse(&format!(
            "http://tauri.localhost/index.html?error={encoded}"
        )) {
            let _ = window.navigate(url);
        }
    }

    fn handleCodaAction(app: &AppHandle, action: CodaNavAction) {
        let policy = app.state::<NavigationPolicy>();
        let currentAllowed = app
            .get_webview_window("main")
            .and_then(|win| win.url().ok())
            .is_some_and(|current| policy.allows_navigation(&current));
        if !currentAllowed {
            return;
        }

        match action {
            CodaNavAction::Restart => {
                policy.revoke();
                let _ = app.state::<MobileHandle<tauri::Wry>>().restart();
            }
            CodaNavAction::Exit => {
                let _ = app.state::<MobileHandle<tauri::Wry>>().exit();
            }
            CodaNavAction::SystemBars { dark } => {
                let _ = app.state::<MobileHandle<tauri::Wry>>().systemBars(dark);
            }
            CodaNavAction::Haptic(kind) => {
                let _ = app.state::<MobileHandle<tauri::Wry>>().haptic(kind);
            }
            CodaNavAction::SaveExport(request) => {
                let appHandle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = appHandle
                        .state::<MobileHandle<tauri::Wry>>()
                        .saveExport(&request)
                        .await;
                });
            }
        }
    }

    pub(super) fn run() {
        tauri::Builder::default()
            .manage(NavigationPolicy::new(true))
            .plugin(coda_mobile::android::init())
            .plugin(
                tauri_plugin_opener::Builder::new()
                    .open_js_links_on_click(false)
                    .build(),
            )
            .setup(|app| {
                let navApp = app.handle().clone();
                let _main =
                    WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                        .on_page_load(|window, payload| {
                            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                                window.state::<NavigationPolicy>().mark_loading();
                            }
                        })
                        .on_navigation(move |url| {
                            if let Some(action) = parseCodaNavAction(url) {
                                handleCodaAction(&navApp, action);
                                return false;
                            }
                            if navApp.state::<NavigationPolicy>().allows_navigation(url) {
                                return true;
                            }
                            if NavigationPolicy::is_external_openable(url) {
                                let _ = navApp.opener().open_url(url.as_str(), None::<&str>);
                            }
                            false
                        })
                        .build()?;

                let eventApp = app.handle().clone();
                let mobile = app.state::<MobileHandle<tauri::Wry>>();
                let _ = mobile.listenBunState(move |event| match event.phase {
                    BunPhase::Ready => navigateToReadyProbe(&eventApp),
                    BunPhase::Restarting => eventApp.state::<NavigationPolicy>().revoke(),
                    BunPhase::Error => navigateToError(&eventApp, event.error.as_deref()),
                    BunPhase::Starting => {}
                });
                let _ = mobile.ensureService();
                if let Ok(snapshot) = mobile.snapshot()
                    && snapshot.phase == BunPhase::Ready
                {
                    navigateToReadyProbe(app.handle());
                }
                Ok(())
            })
            .run(tauri::generate_context!())
            .expect("無法初始化 Coda Bot Android 行動端");
    }
}

pub(crate) fn run() {
    #[cfg(target_os = "android")]
    androidShell::run();

    #[cfg(not(target_os = "android"))]
    tauri::Builder::default()
        .manage(NavigationPolicy::new(true))
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .run(tauri::generate_context!())
        .expect("無法初始化 Coda Bot 行動端");
}
