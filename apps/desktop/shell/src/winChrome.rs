use super::Navigation;
use crate::navigation::is_desktop_main_page;
use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
use tauri::{Manager, WebviewWindow, WindowEvent};
use webview2_com::{WebMessageReceivedEventHandler, take_pwstr};

fn report_state(main: &WebviewWindow, maximized: bool) -> tauri::Result<()> {
    main.eval(format!(
        "window.dispatchEvent(new CustomEvent('coda:window-state',{{detail:{{maximized:{maximized}}}}}));"
    ))
}

pub fn attach(main: &WebviewWindow) -> tauri::Result<()> {
    let window = main.clone();
    let (tx, rx) = mpsc::channel();
    // 只訂閱主 WebView 的頂層消息，不訂閱 frame。這四個固定動作不經 Tauri invoke 或 HTTP。
    main.with_webview(move |view| unsafe {
        let result = view.controller().CoreWebView2().and_then(|webview| {
            let handler = WebMessageReceivedEventHandler::create(Box::new(move |sender, args| {
                let (Some(sender), Some(args)) = (sender, args) else {
                    return Ok(());
                };
                let mut uri = Default::default();
                args.Source(&mut uri)?;
                let port = window.state::<Navigation>().port();
                if !is_desktop_main_page(&take_pwstr(uri), port) {
                    return Ok(());
                }
                sender.Source(&mut uri)?;
                if !is_desktop_main_page(&take_pwstr(uri), port) {
                    return Ok(());
                }
                // 頁面發的是 JSON 字串（見 winChrome.js）。非字串消息不屬於這裡，回 Ok 以免擋住其他處理器。
                let mut message = Default::default();
                if args.TryGetWebMessageAsString(&mut message).is_err() {
                    return Ok(());
                }
                let message = take_pwstr(message);
                let Ok(["codaWindow", action]) = serde_json::from_str::<[&str; 2]>(&message) else {
                    return Ok(());
                };
                let result = match action {
                    "minimize" => window.minimize(),
                    "toggleMaximize" => match window.is_maximized() {
                        Ok(true) => window.unmaximize(),
                        Ok(false) => window.maximize(),
                        Err(e) => Err(e),
                    },
                    "close" => window.close(),
                    "sync" => window
                        .is_maximized()
                        .and_then(|value| report_state(&window, value)),
                    _ => return Ok(()),
                };
                if let Err(error) = result {
                    tracing::warn!("Windows 視窗操作失敗：{error}");
                }
                Ok(())
            }));
            webview.add_WebMessageReceived(&handler, &mut 0)
        });
        let _ = tx.send(result.map_err(io::Error::other));
    })?;
    rx.recv().map_err(io::Error::other)??;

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
