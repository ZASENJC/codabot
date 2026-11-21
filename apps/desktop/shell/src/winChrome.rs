use super::Navigation;
use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
use tauri::{Manager, Url, WebviewWindow, WindowEvent};
use webview2_com::{WebMessageReceivedEventHandler, take_pwstr};

fn is_main_page(source: &str, port: u16) -> bool {
    Url::parse(source).is_ok_and(|url| {
        port != 0
            && url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.port() == Some(port)
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query_pairs().any(|(k, v)| k == "desktop" && v == "1")
    })
}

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
                let port = *window.state::<Navigation>().port.lock().unwrap();
                if !is_main_page(&take_pwstr(uri), port) {
                    return Ok(());
                }
                sender.Source(&mut uri)?;
                if !is_main_page(&take_pwstr(uri), port) {
                    return Ok(());
                }
                let mut message = Default::default();
                args.WebMessageAsJson(&mut message)?;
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
                    eprintln!("Windows 視窗操作失敗：{error}");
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
