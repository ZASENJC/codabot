use crate::{child, layout, update, window};
use tauri::{Manager, RunEvent};
#[cfg(not(debug_assertions))]
use tauri_plugin_deep_link::DeepLinkExt;

pub(crate) fn run() {
    let transaction = std::env::var("CODA_UPDATE_TRANSACTION")
        .ok()
        .filter(|id| update::valid_transaction(id));
    // 主執行緒在 Tauri 或其他執行緒、子程序啟動前移除；交易不進入 Bun、opener 或第三方程序。
    unsafe {
        std::env::remove_var("CODA_UPDATE_TRANSACTION");
    }
    let layout = layout::Layout::load().expect("無法辨識桌面安裝位置");
    let mut context = tauri::generate_context!();
    if cfg!(debug_assertions) {
        context.config_mut().identifier.push_str(".dev");
        if let Ok(data_dir) = std::env::var("CODA_DATA_DIR") {
            let trimmed = data_dir.trim();
            if !trimmed.is_empty() {
                let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
                for &b in trimmed.as_bytes() {
                    hash ^= u64::from(b);
                    hash = hash.wrapping_mul(0x0100_0000_01b3);
                }
                context
                    .config_mut()
                    .identifier
                    .push_str(&format!(".{hash:016x}"));
            }
        }
    }
    let builder = tauri::Builder::default()
        .manage(child::Backend::new())
        .manage(window::Navigation::default())
        .manage(window::splash::Splash::default())
        .manage(update::Updater::new(&layout, transaction))
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            window::activate(app)
        }));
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
            #[cfg(target_os = "macos")]
            window::menu::install(handle)?;
            #[cfg(not(debug_assertions))]
            {
                let opened = handle.clone();
                app.deep_link().on_open_url(move |event| {
                    for url in event.urls() {
                        window::protocol(&opened, url.into());
                    }
                });
                if let Some(urls) = app.deep_link().get_current()? {
                    for url in urls {
                        window::protocol(handle, url.into());
                    }
                }
            }
            handle
                .state::<window::splash::Splash>()
                .start(handle, &layout);
            let watch_rollback = handle.state::<update::Updater>().has_transaction();
            if let Err(error) = handle.state::<child::Backend>().start(handle, layout) {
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
                eprintln!("桌面宿主在退出确认前结束");
            }
        }
        _ => (),
    });
}
