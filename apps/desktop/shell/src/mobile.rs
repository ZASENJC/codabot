use crate::navigation::NavigationPolicy;

pub(crate) fn run() {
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
