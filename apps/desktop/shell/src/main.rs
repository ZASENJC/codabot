#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod child;
mod layout;
mod window;

use tauri::{Manager, RunEvent};
use tauri_plugin_deep_link::DeepLinkExt;

fn main() {
    let app = tauri::Builder::default()
        .manage(child::Backend::new())
        .manage(window::Navigation::default())
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            window::activate(app)
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .setup(|app| {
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
            handle
                .state::<child::Backend>()
                .start(handle, layout::Layout::load()?)?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("無法初始化 Coda Bot");
    app.run(|app, event| match event {
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => window::activate(app),
        RunEvent::Exit => app.state::<child::Backend>().stop(),
        _ => (),
    });
}
