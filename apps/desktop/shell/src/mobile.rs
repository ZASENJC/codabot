#[cfg(not(any(target_os = "android", target_os = "ios")))]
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

#[cfg(target_os = "ios")]
#[allow(non_snake_case, non_upper_case_globals)]
mod iosShell {
    use crate::navigation::NavigationPolicy;
    use coda_mobile::{
        ios::IosHandle,
        iosRelay::{OidcRelayConfig, OidcRelayTransport},
        relay::{RelayAdapter, RelayAuthHandler, RelayTransport},
    };
    use std::sync::Arc;
    use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder};
    use tauri_plugin_opener::OpenerExt;

    const defaultAccountOrigin: &str = "https://auth.codabot.app";

    fn configuredAccountOrigin() -> String {
        option_env!("CODA_DESKTOP_ACCOUNT_ORIGIN")
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or(defaultAccountOrigin)
            .to_owned()
    }

    fn navigateToBootstrap(app: &AppHandle, port: u16, bootstrapUrl: &str) {
        let Ok(url) = Url::parse(bootstrapUrl) else {
            return;
        };
        if app
            .state::<NavigationPolicy>()
            .approve_loopback(port)
            .is_err()
        {
            return;
        }
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.navigate(url);
        }
    }

    pub(super) fn run() {
        tauri::Builder::default()
            .manage(NavigationPolicy::new(false))
            .plugin(coda_mobile::ios::init())
            .plugin(
                tauri_plugin_opener::Builder::new()
                    .open_js_links_on_click(false)
                    .build(),
            )
            .setup(|app| {
                let resourceDir = app.path().resource_dir()?;
                let bundleDir = resourceDir.join("iosAssets");
                let localDataDir = app.path().app_local_data_dir()?;
                let metaPath = localDataDir.join("iosSessionMeta.json");

                let ssoOrigin = configuredAccountOrigin();
                #[cfg(debug_assertions)]
                let localDev = ssoOrigin.starts_with("http://127.0.0.1:");

                let transport = OidcRelayTransport::new(OidcRelayConfig {
                    profile: "ios".to_owned(),
                    ssoOrigin,
                    issuer: None,
                    metaPath: Some(metaPath),
                    #[cfg(debug_assertions)]
                    localDev,
                })
                .map_err(|err| {
                    std::io::Error::other(format!("無法初始化 iOS 認證傳輸層: {err}"))
                })?;

                let transportTrait: Arc<dyn RelayTransport> = transport.clone();
                let authTrait: Arc<dyn RelayAuthHandler> = Arc::new(transport.clone());

                let adapter = tauri::async_runtime::block_on(async {
                    let _ = transport.restoreFromKeychain().await;
                    RelayAdapter::bindWithAuth(bundleDir, transportTrait, authTrait).await
                })?;

                let port = adapter.port();
                let relayHandle = adapter.handle();
                let initialBootstrapUrl = relayHandle.bootstrapUrl();
                transport.attachRelayHandle(relayHandle);

                let loginOpenApp = app.handle().clone();
                transport.setLoginStartedCallback(move |authorizeUrl| {
                    let appHandle = loginOpenApp.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        let _ = appHandle
                            .state::<IosHandle<tauri::Wry>>()
                            .openAuthSession(&authorizeUrl);
                    });
                });

                let loginCloseApp = app.handle().clone();
                transport.setLoginFinishedCallback(move || {
                    let appHandle = loginCloseApp.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        let _ = appHandle
                            .state::<IosHandle<tauri::Wry>>()
                            .dismissAuthSession();
                    });
                });

                let resetApp = app.handle().clone();
                transport.setSessionResetCallback(move |nextBootstrapUrl| {
                    navigateToBootstrap(&resetApp, port, &nextBootstrapUrl);
                });

                let dismissTransport = transport.clone();
                let _ = app
                    .state::<IosHandle<tauri::Wry>>()
                    .listenAuthDismissed(move || {
                        let t = dismissTransport.clone();
                        tauri::async_runtime::spawn(async move {
                            t.cancelPendingLogin().await;
                        });
                    });

                tauri::async_runtime::spawn(async move {
                    let _ = adapter.serve(std::future::pending()).await;
                });

                app.state::<NavigationPolicy>().approve_loopback(port)?;
                let startUrl = Url::parse(&initialBootstrapUrl)
                    .map_err(|_| std::io::Error::other("本機回環啟動地址無效"))?;

                let navApp = app.handle().clone();
                let _main = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(startUrl))
                    .on_page_load(|window, payload| {
                        if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                            window.state::<NavigationPolicy>().mark_loading();
                        }
                    })
                    .on_navigation(move |url| {
                        if navApp.state::<NavigationPolicy>().allows_navigation(url) {
                            return true;
                        }
                        if NavigationPolicy::is_external_openable(url) {
                            let _ = navApp.opener().open_url(url.as_str(), None::<&str>);
                        }
                        false
                    })
                    .build()?;

                Ok(())
            })
            .run(tauri::generate_context!())
            .expect("無法初始化 Coda Bot iOS 行動端");
    }
}

pub(crate) fn run() {
    #[cfg(target_os = "android")]
    androidShell::run();

    #[cfg(target_os = "ios")]
    iosShell::run();

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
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
