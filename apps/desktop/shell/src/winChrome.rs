#![allow(non_snake_case)]
use super::{Navigation, moduleOfLabel};
use crate::navigation::is_desktop_main_page;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager, WebviewWindow, WindowEvent, ipc::CapabilityBuilder};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum WindowAction {
    Minimize,
    ToggleMaximize,
    Close,
    Sync,
}

pub fn configure(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    builder.invoke_handler(tauri::generate_handler![windowControl])
}

pub fn allowControls(app: &AppHandle, port: u16) -> tauri::Result<()> {
    app.add_capability(
        CapabilityBuilder::new("desktop-window-controls")
            .local(false)
            .remote(format!("http://127.0.0.1:{port}/"))
            .webviews(["main", "module-*"])
            .permission("allow-window-control"),
    )
}

// Tauri 根据调用来源和窗口匹配权限。切换服务后旧端口可能仍在 ACL 内，
// 因此执行时另查当前窗口地址和活动端口，不接受调用方指定目标窗口。
#[tauri::command]
async fn windowControl(
    window: WebviewWindow,
    source: String,
    action: WindowAction,
) -> Result<(), String> {
    let port = window.state::<Navigation>().port();
    if (window.label() != "main" && moduleOfLabel(window.label()).is_none())
        || !is_desktop_main_page(&source, port)
        || !window
            .url()
            .is_ok_and(|url| is_desktop_main_page(url.as_str(), port))
    {
        return Err("窗口操作仅限当前桌面主页".into());
    }
    match action {
        WindowAction::Minimize => window.minimize(),
        WindowAction::ToggleMaximize => window.is_maximized().and_then(|maximized| {
            if maximized {
                window.unmaximize()
            } else {
                window.maximize()
            }
        }),
        WindowAction::Close => window.close(),
        WindowAction::Sync => window
            .is_maximized()
            .and_then(|value| report_state(&window, value)),
    }
    .map_err(|err| err.to_string())
}

fn report_state(main: &WebviewWindow, maximized: bool) -> tauri::Result<()> {
    main.eval(format!(
        "window.dispatchEvent(new CustomEvent('coda:window-state',{{detail:{{maximized:{maximized}}}}}));"
    ))
}

pub fn attach(main: &WebviewWindow) -> tauri::Result<()> {
    let window = main.clone();
    let maximized = main.is_maximized()?;
    let last = AtomicBool::new(maximized);
    report_state(main, maximized)?;
    main.on_window_event(move |event| {
        if matches!(event, WindowEvent::Resized(_))
            && let Ok(current) = window.is_maximized()
            && last.swap(current, Ordering::Relaxed) != current
        {
            let _ = report_state(&window, current);
        }
    });
    Ok(())
}
