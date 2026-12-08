#[cfg(not(any(target_os = "android", target_os = "ios")))]
use crate::navigation::NavigationPolicy;

#[cfg(target_os = "android")]
#[allow(non_snake_case)]
mod androidShell {
    use crate::navigation::NavigationPolicy;
    use coda_mobile::{
        android::MobileHandle,
        androidService::{
            AndroidHostHandler, AndroidHostStartConfig, notifyHostError, notifyHostReady,
            prepareForeground, registerHostHandler, reportActivityCount,
        },
        protocol::{CodaNavAction, HostPhase, parseCodaNavAction},
    };
    use coda_runtime::mobile::{MobileHost, MobileHostConfig, MobilePlatformBridge};
    use std::{
        collections::HashMap,
        sync::{
            Arc, Condvar, Mutex,
            atomic::{AtomicBool, AtomicU64, Ordering},
        },
    };
    use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
    use tauri_plugin_opener::OpenerExt;
    use tokio::sync::Notify;

    struct AndroidBridge {
        runId: i64,
    }

    impl MobilePlatformBridge for AndroidBridge {
        fn prepareForeground(&self) -> Result<bool, String> {
            prepareForeground(self.runId)
        }

        fn reportActivityCount(&self, count: i32, revision: i64, acceptingWork: bool) {
            reportActivityCount(self.runId, count, revision, acceptingWork);
        }
    }

    struct ActiveRun {
        cancelled: Arc<AtomicBool>,
        cancelNotify: Arc<Notify>,
        host: Option<Arc<MobileHost>>,
        done: Arc<(Mutex<bool>, Condvar)>,
    }

    fn markRunDone(done: &(Mutex<bool>, Condvar)) {
        let mut finished = done.0.lock().unwrap_or_else(|e| e.into_inner());
        *finished = true;
        done.1.notify_all();
    }

    struct AndroidHostController {
        runtime: tokio::runtime::Runtime,
        runs: Mutex<HashMap<i64, ActiveRun>>,
        lifecycle: Mutex<(i64, bool)>,
        transitionLock: Mutex<()>,
        appHandle: Mutex<Option<AppHandle>>,
        unboundActivityId: Mutex<Option<i32>>,
        windowBuildLock: Mutex<()>,
        windowLabel: Mutex<Option<String>>,
        navGeneration: AtomicU64,
        probedNavTarget: Mutex<Option<(u64, u16)>>,
    }

    struct StartRunGuard<'a> {
        runs: &'a Mutex<HashMap<i64, ActiveRun>>,
        runId: i64,
        done: Arc<(Mutex<bool>, Condvar)>,
        committed: bool,
    }

    impl Drop for StartRunGuard<'_> {
        fn drop(&mut self) {
            if self.committed {
                return;
            }
            let mut runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
            if runs
                .get(&self.runId)
                .is_some_and(|entry| entry.host.is_none())
            {
                runs.remove(&self.runId);
            }
            drop(runs);
            markRunDone(&self.done);
        }
    }

    impl AndroidHostController {
        fn new() -> Arc<Self> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("coda-mobile-rt")
                .build()
                .expect("无法创建 Android Rust 宿主异步运行时");
            Arc::new(Self {
                runtime,
                runs: Mutex::new(HashMap::new()),
                lifecycle: Mutex::new((0, false)),
                transitionLock: Mutex::new(()),
                appHandle: Mutex::new(None),
                unboundActivityId: Mutex::new(None),
                windowBuildLock: Mutex::new(()),
                windowLabel: Mutex::new(None),
                navGeneration: AtomicU64::new(0),
                probedNavTarget: Mutex::new(None),
            })
        }

        fn currentMainWindow(&self, app: &AppHandle) -> Option<tauri::WebviewWindow> {
            let label = self
                .windowLabel
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()?;
            app.get_webview_window(&label)
        }

        fn matchesMainLabel(&self, label: &str) -> bool {
            self.windowLabel
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_deref()
                == Some(label)
        }

        fn resetProbeDedupe(&self) {
            *self
                .probedNavTarget
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
        }

        fn claimProbeNavigation(&self, port: u16) -> bool {
            let generation = self.navGeneration.load(Ordering::Acquire);
            let mut target = self
                .probedNavTarget
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if *target == Some((generation, port)) {
                return false;
            }
            *target = Some((generation, port));
            true
        }

        fn setAppHandle(&self, app: AppHandle) {
            *self.appHandle.lock().unwrap_or_else(|e| e.into_inner()) = Some(app);
        }

        fn hasUnboundActivity(&self) -> bool {
            self.unboundActivityId
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some()
        }

        fn spawnEnsureMainWindow(self: &Arc<Self>, app: AppHandle) {
            let controller = self.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _ = controller.ensureMainWindow(&app);
            });
        }

        fn ensureMainWindow(&self, app: &AppHandle) -> tauri::Result<()> {
            let _guard = self
                .windowBuildLock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if self.currentMainWindow(app).is_some() {
                return Ok(());
            }
            // Wry Android 以 WebView label 为全局键保存 on_navigation / custom-protocol / IPC 处理器，
            // 且旧 Activity.onDestroy 通过 MainPipe 异步移除旧键；同进程重建窗口必须分配递增新 label，
            // 避免旧窗口延迟到达的 OnDestroy 误删新窗口的导航安全门禁与协议处理器。
            let nextGen = self.navGeneration.fetch_add(1, Ordering::AcqRel) + 1;
            let label = if nextGen == 1 {
                "main".to_owned()
            } else {
                format!("main-{nextGen}")
            };
            let navApp = app.clone();
            let _main =
                WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html".into()))
                    .on_page_load(|window, payload| {
                        if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                            window.state::<NavigationPolicy>().mark_loading();
                        }
                    })
                    .on_navigation(move |url| {
                        if let Some(action) = parseCodaNavAction(url) {
                            spawnCodaAction(&navApp, action);
                            return false;
                        }
                        if navApp.state::<NavigationPolicy>().allows_navigation(url) {
                            return true;
                        }
                        if NavigationPolicy::is_external_openable(url) {
                            let openApp = navApp.clone();
                            let target = url.as_str().to_owned();
                            tauri::async_runtime::spawn_blocking(move || {
                                let _ = openApp.opener().open_url(target, None::<&str>);
                            });
                        }
                        false
                    })
                    .build()?;
            *self.windowLabel.lock().unwrap_or_else(|e| e.into_inner()) = Some(label);
            self.resetProbeDedupe();

            let initApp = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let mobile = initApp.state::<MobileHandle<tauri::Wry>>();
                let _ = mobile.ensureService();
                if let Ok(snapshot) = mobile.snapshot()
                    && snapshot.phase == HostPhase::Ready
                {
                    spawnNavigateToReadyProbe(&initApp);
                }
            });
            Ok(())
        }

        fn runFuture<F, T>(&self, fut: F) -> T
        where
            F: std::future::Future<Output = T> + Send,
            T: Send,
        {
            if tokio::runtime::Handle::try_current().is_ok() {
                let handle = self.runtime.handle().clone();
                std::thread::scope(|scope| {
                    scope
                        .spawn(move || handle.block_on(fut))
                        .join()
                        .expect("Android 宿主异步任务线程异常")
                })
            } else {
                self.runtime.block_on(fut)
            }
        }
    }

    impl AndroidHostHandler for AndroidHostController {
        fn startHost(&self, config: AndroidHostStartConfig) {
            let runId = config.runId;
            let cancelled = Arc::new(AtomicBool::new(false));
            let cancelNotify = Arc::new(Notify::new());
            let done = Arc::new((Mutex::new(false), Condvar::new()));
            let (revision, attached) = *self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
            {
                let mut runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
                runs.insert(
                    runId,
                    ActiveRun {
                        cancelled: cancelled.clone(),
                        cancelNotify: cancelNotify.clone(),
                        host: None,
                        done: done.clone(),
                    },
                );
            }
            let mut runGuard = StartRunGuard {
                runs: &self.runs,
                runId,
                done: done.clone(),
                committed: false,
            };

            let transition = self.transitionLock.lock().unwrap_or_else(|e| e.into_inner());

            let bridge: Arc<dyn MobilePlatformBridge> = Arc::new(AndroidBridge { runId });
            let hostConfig = MobileHostConfig {
                dataDir: config.dataDir,
                botHome: config.botHome,
                exportDir: config.exportDir,
                webRoot: config.webRoot,
                deviceName: config.deviceName,
                deviceUniqueId: config.deviceUniqueId,
                appVersion: config.appVersion,
                initialLifecycleRevision: revision,
                initialAttached: attached,
                bridge,
            };

            let startResult = self.runFuture(async {
                if cancelled.load(Ordering::Acquire) {
                    return Err(std::io::Error::other("本地服务启动已取消"));
                }
                tokio::select! {
                    _ = cancelNotify.notified() => Err(std::io::Error::other("本地服务启动已取消")),
                    res = MobileHost::start(hostConfig) => res,
                }
            });

            match startResult {
                Ok(host) => {
                    let (latestRev, latestAttached) =
                        *self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
                    host.setLifecycle(latestRev, latestAttached);
                    let stillActive = {
                        let mut runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(entry) = runs.get_mut(&runId) {
                            if entry.cancelled.load(Ordering::Acquire) {
                                runs.remove(&runId);
                                false
                            } else {
                                entry.host = Some(host.clone());
                                true
                            }
                        } else {
                            false
                        }
                    };
                    if stillActive {
                        runGuard.committed = true;
                        drop(transition);
                        let _ = notifyHostReady(runId, host.bootstrapUrl());
                    } else {
                        self.runFuture(host.shutdown());
                        runGuard.committed = true;
                        markRunDone(&done);
                        drop(transition);
                    }
                }
                Err(err) => {
                    let shouldReport = {
                        let mut runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
                        let wasCancelled = runs
                            .remove(&runId)
                            .is_some_and(|entry| entry.cancelled.load(Ordering::Acquire));
                        !wasCancelled
                    };
                    runGuard.committed = true;
                    markRunDone(&done);
                    drop(transition);
                    if shouldReport {
                        let _ = notifyHostError(runId, &format!("无法启动本地服务：{err}"));
                    }
                }
            }
        }

        fn stopHost(&self, runId: i64) {
            // 先置位取消并唤醒正在 `tokio::select!` 中启动的宿主，再竞争 `transitionLock`，避免与 `startHost` 互锁。
            let (hostToStop, waitDone) = {
                let mut runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(entry) = runs.get_mut(&runId) {
                    entry.cancelled.store(true, Ordering::Release);
                    entry.cancelNotify.notify_waiters();
                    let done = entry.done.clone();
                    if let Some(host) = entry.host.take() {
                        runs.remove(&runId);
                        (Some(host), Some(done))
                    } else {
                        (None, Some(done))
                    }
                } else {
                    (None, None)
                }
            };
            if let Some(host) = hostToStop {
                let _transition = self.transitionLock.lock().unwrap_or_else(|e| e.into_inner());
                self.runFuture(host.shutdown());
                if let Some(done) = waitDone {
                    markRunDone(&done);
                }
            } else if let Some(done) = waitDone {
                let mut finished = done.0.lock().unwrap_or_else(|e| e.into_inner());
                while !*finished {
                    finished = done.1.wait(finished).unwrap_or_else(|e| e.into_inner());
                }
            }
        }

        fn setLifecycle(&self, revision: i64, attached: bool) {
            {
                let mut lc = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
                if revision <= lc.0 {
                    return;
                }
                *lc = (revision, attached);
            }
            let activeHosts: Vec<Arc<MobileHost>> = self
                .runs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .filter_map(|entry| entry.host.clone())
                .collect();
            for host in activeHosts {
                host.setLifecycle(revision, attached);
            }
        }

        fn onActivityCreated(&self, activityId: i32) {
            *self
                .unboundActivityId
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(activityId);
            let app = self
                .appHandle
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(appHandle) = app {
                if self.currentMainWindow(&appHandle).is_some() {
                    self.navGeneration.fetch_add(1, Ordering::AcqRel);
                    self.resetProbeDedupe();
                }
                if let Some(controller) = appHandle.try_state::<Arc<AndroidHostController>>() {
                    controller.spawnEnsureMainWindow(appHandle.clone());
                }
            }
        }

        fn onActivityWebViewReady(&self, activityId: i32) {
            let mut unbound = self
                .unboundActivityId
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if *unbound == Some(activityId) {
                *unbound = None;
            }
        }

        fn onActivityDestroyed(&self, activityId: i32, changingConfigurations: bool) {
            if changingConfigurations {
                return;
            }
            let mut unbound = self
                .unboundActivityId
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if *unbound == Some(activityId) {
                *unbound = None;
            }
        }
    }

    fn activeMainWindow(app: &AppHandle) -> Option<tauri::WebviewWindow> {
        app.try_state::<Arc<AndroidHostController>>()
            .and_then(|ctrl| ctrl.currentMainWindow(app))
    }

    // `listenHostState` 与 `on_navigation` 均在 Android UI 主线程回调；任何调用 `run_mobile_plugin` 或
    // `win.url()`（经 `MainPipe` 等待 UI 主线程应答）的操作都必须投递到后台异步运行时，绝不能阻塞主线程。
    fn spawnNavigateToReadyProbe(app: &AppHandle) {
        let appHandle = app.clone();
        tauri::async_runtime::spawn(async move {
            let handle = appHandle.state::<MobileHandle<tauri::Wry>>();
            let Ok(Some(probeUrl)) = handle.probeUrlAsync().await else {
                return;
            };
            let Some(port) = probeUrl.port() else {
                return;
            };
            if let Some(controller) = appHandle.try_state::<Arc<AndroidHostController>>()
                && !controller.claimProbeNavigation(port)
            {
                return;
            }
            let policy = appHandle.state::<NavigationPolicy>();
            if policy.approve_loopback(port).is_err() {
                return;
            }
            if let Some(window) = activeMainWindow(&appHandle) {
                let _ = window.navigate(probeUrl);
            }
        });
    }

    fn navigateToError(app: &AppHandle, message: Option<&str>) {
        if let Some(controller) = app.try_state::<Arc<AndroidHostController>>() {
            controller.resetProbeDedupe();
        }
        app.state::<NavigationPolicy>().revoke();
        let Some(window) = activeMainWindow(app) else {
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

    fn spawnCodaAction(app: &AppHandle, action: CodaNavAction) {
        let appHandle = app.clone();
        tauri::async_runtime::spawn(async move {
            let checkApp = appHandle.clone();
            let currentAllowed = tauri::async_runtime::spawn_blocking(move || {
                let policy = checkApp.state::<NavigationPolicy>();
                activeMainWindow(&checkApp)
                    .and_then(|win| win.url().ok())
                    .is_some_and(|current| policy.allows_navigation(&current))
            })
            .await
            .unwrap_or(false);
            if !currentAllowed {
                return;
            }

            let mobile = appHandle.state::<MobileHandle<tauri::Wry>>();
            match action {
                CodaNavAction::Restart => {
                    if let Some(controller) =
                        appHandle.try_state::<Arc<AndroidHostController>>()
                    {
                        controller.resetProbeDedupe();
                    }
                    appHandle.state::<NavigationPolicy>().revoke();
                    let _ = mobile.restartAsync().await;
                }
                CodaNavAction::Exit => {
                    let _ = mobile.exitAsync().await;
                }
                CodaNavAction::SystemBars { dark } => {
                    let _ = mobile.systemBarsAsync(dark).await;
                }
                CodaNavAction::Haptic(kind) => {
                    let _ = mobile.hapticAsync(kind).await;
                }
                CodaNavAction::SaveExport(request) => {
                    let _ = mobile.saveExport(&request).await;
                }
            }
        });
    }

    pub(super) fn run() {
        let controller = AndroidHostController::new();
        registerHostHandler(controller.clone());
        let setupController = controller.clone();
        let app = tauri::Builder::default()
            .manage(NavigationPolicy::new(true))
            .manage(controller.clone())
            .plugin(coda_mobile::android::init())
            .plugin(
                tauri_plugin_opener::Builder::new()
                    .open_js_links_on_click(false)
                    .build(),
            )
            .setup(move |app| {
                let handle = app.handle().clone();
                let listenerApp = handle.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let eventApp = listenerApp.clone();
                    let mobile = listenerApp.state::<MobileHandle<tauri::Wry>>();
                    let _ = mobile.listenHostState(move |event| match event.phase {
                        HostPhase::Ready => spawnNavigateToReadyProbe(&eventApp),
                        HostPhase::Restarting => {
                            if let Some(ctrl) =
                                eventApp.try_state::<Arc<AndroidHostController>>()
                            {
                                ctrl.resetProbeDedupe();
                            }
                            eventApp.state::<NavigationPolicy>().revoke();
                        }
                        HostPhase::Error => navigateToError(&eventApp, event.error.as_deref()),
                        HostPhase::Starting => {}
                    });
                });
                setupController.ensureMainWindow(&handle)?;
                setupController.setAppHandle(handle);
                Ok(())
            })
            .build(tauri::generate_context!())
            .expect("無法初始化 Coda Bot Android 行動端");

        // Android 进程生命周期由系统与 mobileService 管理：Activity 销毁时不得让 tao 调用
        // std::process::exit(0)（会在 Chromium WebView 线程仍存活时运行 C++ 静态析构触发
        // FORTIFY destroyed mutex 崩溃，且会中断后台前台服务）；同进程新建 MainActivity 时由
        // onActivityCreated（及旧窗口刚完成销毁的兜底分支）按需重建主窗口。
        let _ = app.run_return(move |appHandle, event| match event {
            tauri::RunEvent::ExitRequested { api, .. } => {
                api.prevent_exit();
            }
            tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::Destroyed,
                ..
            } if controller.matchesMainLabel(&label) && controller.hasUnboundActivity() => {
                controller.spawnEnsureMainWindow(appHandle.clone());
            }
            _ => {}
        });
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
