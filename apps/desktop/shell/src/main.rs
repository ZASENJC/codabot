#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod child;
#[path = "processGroup.rs"]
mod group;
mod handoff;
mod layout;
mod page;
mod update;
mod window;

use tauri::{Manager, RunEvent};
use tauri_plugin_deep_link::DeepLinkExt;

fn main() {
    let transaction = std::env::var("CODA_UPDATE_TRANSACTION")
        .ok()
        .filter(|id| update::valid_transaction(id));
    // 主執行緒在 Tauri 或其他執行緒、子程序啟動前移除；交易不進入 Bun、opener 或第三方程序。
    unsafe {
        std::env::remove_var("CODA_UPDATE_TRANSACTION");
    }
    let layout = layout::Layout::load().expect("無法辨識桌面安裝位置");
    let app = tauri::Builder::default()
        .manage(child::Backend::new())
        .manage(window::Navigation::default())
        .manage(update::Updater::new(&layout, transaction))
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            window::activate(app)
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .setup(move |app| {
            let handle = app.handle();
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
            let watch_rollback = handle.state::<update::Updater>().has_transaction();
            if let Err(error) = handle.state::<child::Backend>().start(handle, layout) {
                handle.state::<update::Updater>().confirm(false);
                return Err(error.into());
            }
            if watch_rollback {
                update::Updater::watch_rollback(handle);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("無法初始化 Coda Bot");
    app.run(|app, event| match event {
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => window::activate(app),
        RunEvent::ExitRequested { api, code, .. }
            if app.state::<update::Updater>().exit_reserved()
                || app
                    .state::<update::Updater>()
                    .guard_new_exit(app, code.unwrap_or(0)) =>
        {
            api.prevent_exit()
        }
        RunEvent::Exit => {
            if let Err(error) = app.state::<child::Backend>().stop() {
                eprintln!("桌面服務退出：{error}");
            }
        }
        _ => (),
    });
}
