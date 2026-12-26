#![allow(non_snake_case, non_upper_case_globals)]
use crate::{child, layout, update, window};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager, RunEvent};
#[cfg(not(debug_assertions))]
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

static smokeMode: AtomicBool = AtomicBool::new(false);

pub(crate) fn isSmoke() -> bool {
    smokeMode.load(Ordering::Acquire)
}

fn readConfiguredStartHidden(layout: &layout::Layout) -> bool {
    let Ok((roots, _, _)) = layout.resolve_data_roots() else {
        return false;
    };
    let Ok(raw) = std::fs::read(roots.data.join("settings.json")) else {
        return false;
    };
    let Ok(parsed) = serde_json::from_slice::<serde_json::Value>(&raw) else {
        return false;
    };
    parsed
        .get("settings")
        .and_then(|s| s.get("deviceLink"))
        .and_then(|d| d.get("startHidden"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// 啟動時安裝在背景執行緒進行，不阻塞事件迴圈（macOS 啟動字標照常顯示）；未能交接時照常啟動原生服務。
fn install_or_start(
    app: &AppHandle,
    staged: &update::Staged,
    layout: layout::Layout,
    startHidden: bool,
) {
    match app.state::<update::Updater>().install_staged(app, staged) {
        Ok(()) => return,
        Err(fault) => tracing::warn!(
            "啟動時安裝 {} 未完成，照常啟動：{fault:?}",
            staged.version()
        ),
    }
    if let Err(error) = app
        .state::<child::Backend>()
        .startWithHidden(app, layout, startHidden)
    {
        app.state::<window::splash::Splash>().cancel_now(app);
        tracing::error!("桌面服務啟動失敗：{error}");
        let app_name = crate::native::currentAppName();
        app.dialog()
            .message(format!("無法啟動 {app_name}：{error}"))
            .title(app_name)
            .kind(MessageDialogKind::Error)
            .blocking_show();
        app.exit(1);
    }
}

fn initDiagnostics(app: &AppHandle, layout: &layout::Layout) {
    let Ok((roots, _, _)) = layout.resolve_data_roots() else {
        return;
    };
    let version = app.package_info().version.to_string();
    let options = coda_core::diagnostics::Options {
        dir: roots.data.join("logs"),
        home: layout::user_home_dir().ok(),
        totalBytes: coda_core::diagnostics::desktopTotalBytes,
        development: cfg!(debug_assertions),
        trackExit: true,
        version: version.clone(),
    };
    if coda_core::diagnostics::init(options).is_ok() {
        tracing::info!(
            version,
            product = crate::native::currentAppProduct(),
            os = std::env::consts::OS,
            arch = std::env::consts::ARCH,
            "Coda 启动"
        );
    }
}

#[cfg(target_os = "linux")]
fn initLinuxAppIdentity() {
    let prgName = std::env::var("FLATPAK_ID")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| crate::native::linuxPkgSlug().to_owned());
    glib::set_prgname(Some(&prgName));
    glib::set_application_name(crate::native::currentAppName());
}

#[cfg(target_os = "linux")]
fn installUnixSignalHandlers(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = match signal(SignalKind::terminate()) {
            Ok(sig) => Some(sig),
            Err(err) => {
                tracing::warn!("注册 SIGTERM 处理器失败：{err}");
                None
            }
        };
        let mut sigint = match signal(SignalKind::interrupt()) {
            Ok(sig) => Some(sig),
            Err(err) => {
                tracing::warn!("注册 SIGINT 处理器失败：{err}");
                None
            }
        };
        if sigterm.is_none() && sigint.is_none() {
            return;
        }
        let signalName = tokio::select! {
            _ = async {
                if let Some(sig) = sigterm.as_mut() {
                    sig.recv().await
                } else {
                    std::future::pending::<Option<()>>().await
                }
            } => "SIGTERM",
            _ = async {
                if let Some(sig) = sigint.as_mut() {
                    sig.recv().await
                } else {
                    std::future::pending::<Option<()>>().await
                }
            } => "SIGINT",
        };
        tracing::info!(signal = signalName, "收到系统终止信号，开始优雅退出");
        app.exit(0);
    });
}

pub(crate) fn run(options: crate::LaunchOptions) {
    #[cfg(target_os = "linux")]
    initLinuxAppIdentity();
    let transaction = std::env::var("CODA_UPDATE_TRANSACTION")
        .ok()
        .filter(|id| update::valid_transaction(id));
    let dataDir = std::env::var("CODA_DATA_DIR")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty());
    let smoke = std::env::var("CODA_SMOKE_ISOLATED")
        .ok()
        .is_some_and(|v| v.trim() == "1")
        && dataDir.is_some();
    smokeMode.store(smoke, Ordering::Release);
    // 主執行緒在 Tauri 或其他執行緒、子程序啟動前移除；交易與啟動檢查標記不進入 opener 或第三方程序。
    unsafe {
        std::env::remove_var("CODA_UPDATE_TRANSACTION");
        std::env::remove_var("CODA_SMOKE_ISOLATED");
    }
    let layout = layout::Layout::load().expect("無法辨識桌面安裝位置");
    // tauri 生成的上下文代码内含 eprintln!，不是本仓库的日志点。
    #[allow(clippy::disallowed_macros)]
    let mut context = tauri::generate_context!();
    if cfg!(debug_assertions) || smoke {
        context.config_mut().identifier.push_str(if cfg!(debug_assertions) {
            ".dev"
        } else {
            ".smoke"
        });
        if let Some(trimmed) = dataDir.as_deref() {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for &b in trimmed.as_bytes() {
                hash ^= u64::from(b);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
            // Linux 的单实例锁用标识拼 D-Bus 名称，每段不能以数字开头：十六进制哈希前加字母 `h`。
            let lead = if cfg!(target_os = "linux") { "h" } else { "" };
            context
                .config_mut()
                .identifier
                .push_str(&format!(".{lead}{hash:016x}"));
        }
    }
    let builder = tauri::Builder::default()
        .manage(child::Backend::new())
        .manage(window::Navigation::default())
        .manage(window::splash::Splash::default())
        .manage(update::Updater::new(&layout, transaction));
    #[cfg(windows)]
    let builder = window::chrome::configure(builder);
    let builder = if smoke {
        builder
    } else {
        builder.plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if !crate::LaunchOptions::fromArgs(args.into_iter().skip(1)).startHidden {
                window::activate(app);
            }
        }))
    };
    #[cfg(not(debug_assertions))]
    let builder = builder.plugin(tauri_plugin_deep_link::init());
    let app = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .setup(move |app| {
            let handle = app.handle();
            // 单实例已确立：此后本进程是该数据目录日志的唯一写入者。
            initDiagnostics(handle, &layout);
            #[cfg(target_os = "linux")]
            window::applyLinuxGtkTheme(&layout);
            #[cfg(target_os = "linux")]
            installUnixSignalHandlers(handle.clone());
            #[cfg(target_os = "macos")]
            window::menu::install(handle)?;
            #[cfg(target_os = "macos")]
            window::notify::install(handle);
            #[cfg(target_os = "macos")]
            window::terminate::install(handle);
            #[cfg(not(debug_assertions))]
            let opened_by_url = {
                let opened = handle.clone();
                app.deep_link().on_open_url(move |event| {
                    for url in event.urls() {
                        window::protocol(&opened, url.into());
                    }
                });
                let urls = app.deep_link().get_current()?.unwrap_or_default();
                let opened_by_url = !urls.is_empty();
                for url in urls {
                    window::protocol(handle, url.into());
                }
                opened_by_url
            };
            #[cfg(debug_assertions)]
            let opened_by_url = false;
            let watch_rollback = handle.state::<update::Updater>().has_transaction();
            let configuredStartHidden = !smoke && readConfiguredStartHidden(&layout);
            let startHidden =
                !opened_by_url && !watch_rollback && (options.startHidden || configuredStartHidden);
            if !startHidden {
                handle
                    .state::<window::splash::Splash>()
                    .start(handle, &layout);
            }
            // 上次已在背景下載好更新但未重啟就退出：單實例已確立、原生服務尚未啟動，直接交給更新助手安裝。
            // 經 coda:// 連結開啟時先照常處理連結，更新留給頁面提示。
            if !smoke && !opened_by_url && let Some(staged) = handle.state::<update::Updater>().staged() {
                let app = handle.clone();
                std::thread::spawn(move || install_or_start(&app, &staged, layout, startHidden));
                return Ok(());
            }
            if let Err(error) = handle
                .state::<child::Backend>()
                .startWithHidden(handle, layout, startHidden)
            {
                handle.state::<window::splash::Splash>().cancel_now(handle);
                handle.state::<update::Updater>().confirm(false);
                return Err(error.into());
            }
            if watch_rollback {
                update::Updater::watch_rollback(handle);
            }
            Ok(())
        })
        .build(context)
        .expect("無法初始化 Coda Bot");
    app.run(|app, event| match event {
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => window::activate(app),
        RunEvent::ExitRequested { api, code, .. }
            if {
                app.state::<window::splash::Splash>().cancel_now(app);
                app.state::<update::Updater>()
                    .guard_new_exit(app, code.unwrap_or(0))
            } =>
        {
            api.prevent_exit()
        }
        RunEvent::Exit => {
            app.state::<window::splash::Splash>().cancel_now(app);
            if app.state::<child::Backend>().isRunning() {
                // 排空未完成（如普通退出超时）：保留运行标记，下次启动照常提示上次没有正常退出。
                tracing::warn!("桌面宿主在退出确认前结束");
                coda_core::diagnostics::flush();
            } else {
                coda_core::diagnostics::markCleanExit();
            }
        }
        _ => (),
    });
}
