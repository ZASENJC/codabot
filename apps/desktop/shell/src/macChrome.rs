use super::Navigation;
use crate::navigation::is_desktop_main_page;
use block2::RcBlock;
use objc2::{
    DeclaredClass, MainThreadOnly, Message, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject, ProtocolObject},
};
use objc2_app_kit::{NSApp, NSEvent, NSEventMask, NSEventType, NSWindowStyleMask};
use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSString, NSUserDefaults, ns_string};
use objc2_web_kit::{WKScriptMessage, WKScriptMessageHandler, WKUserContentController};
use std::{
    cell::RefCell,
    ffi::c_void,
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::NonNull,
    rc::Rc,
    sync::mpsc,
};
use tauri::{Manager, WebviewWindow, WindowEvent};

struct MacChromeIvars {
    window: WebviewWindow,
    // 僅作指標身份比對（不解參考），避免強持有 NSWindow 形成循環參考。
    ns_window_ptr: *const c_void,
    last_mouse_down: Rc<RefCell<Option<Retained<NSEvent>>>>,
    monitor: Option<Retained<AnyObject>>,
}

impl Drop for MacChromeIvars {
    fn drop(&mut self) {
        if let Some(monitor) = self.monitor.take() {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let _ = objc2::exception::catch(AssertUnwindSafe(|| unsafe {
                    NSEvent::removeMonitor(&monitor);
                }));
            }));
        }
    }
}

fn replace_tracked_event(
    slot: &RefCell<Option<Retained<NSEvent>>>,
    next: Option<Retained<NSEvent>>,
) {
    let previous = match slot.try_borrow_mut() {
        Ok(mut guard) => std::mem::replace(&mut *guard, next),
        Err(_) => next,
    };
    drop(previous);
}

fn take_tracked_event(slot: &RefCell<Option<Retained<NSEvent>>>) -> Option<Retained<NSEvent>> {
    slot.try_borrow_mut().ok().and_then(|mut guard| guard.take())
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = MacChromeIvars]
    struct MacChromeHandler;

    unsafe impl NSObjectProtocol for MacChromeHandler {}

    unsafe impl WKScriptMessageHandler for MacChromeHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(
            this: &MacChromeHandler,
            _controller: &WKUserContentController,
            msg: &WKScriptMessage,
        ) {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let ivars = this.ivars();
                let port = ivars.window.state::<Navigation>().port();
                if port == 0 {
                    return;
                }
                let (frame_ok, webview, action) = unsafe {
                    let frame_info = msg.frameInfo();
                    if !frame_info.isMainFrame() {
                        return;
                    }
                    let frame_url = frame_info
                        .request()
                        .URL()
                        .and_then(|url| url.absoluteString())
                        .map(|url| url.to_string());
                    let Some(webview) = msg.webView() else {
                        return;
                    };
                    let webview_url = webview
                        .URL()
                        .and_then(|url| url.absoluteString())
                        .map(|url| url.to_string());
                    let ok = frame_url
                        .as_deref()
                        .is_some_and(|url| is_desktop_main_page(url, port))
                        && webview_url
                            .as_deref()
                            .is_some_and(|url| is_desktop_main_page(url, port));
                    let Ok(body) = msg.body().downcast::<NSString>() else {
                        return;
                    };
                    (ok, webview, body.to_string())
                };
                if !frame_ok {
                    return;
                }
                let Some(ns_window) = webview.window() else {
                    return;
                };
                if Retained::as_ptr(&ns_window).cast::<c_void>() != ivars.ns_window_ptr {
                    return;
                }
                if ns_window.styleMask().contains(NSWindowStyleMask::FullScreen) {
                    replace_tracked_event(&ivars.last_mouse_down, None);
                    return;
                }
                let mtm = MainThreadMarker::from(this);
                match action.as_str() {
                    "startDragging" => {
                        // 僅在左鍵仍按下時啟動原生拖動，避免 IPC 延遲到鬆手後才觸發殘留拖動。
                        if (NSEvent::pressedMouseButtons() & 1) == 0 {
                            replace_tracked_event(&ivars.last_mouse_down, None);
                            return;
                        }
                        let window_number = ns_window.windowNumber();
                        let saved_event = take_tracked_event(&ivars.last_mouse_down)
                            .filter(|event| event.windowNumber() == window_number);
                        let drag_event = saved_event.or_else(|| {
                            NSApp(mtm).currentEvent().filter(|event| {
                                event.windowNumber() == window_number
                                    && matches!(
                                        event.r#type(),
                                        NSEventType::LeftMouseDown | NSEventType::LeftMouseDragged
                                    )
                            })
                        });
                        if let Some(event) = drag_event
                            && objc2::exception::catch(AssertUnwindSafe(|| {
                                ns_window.performWindowDragWithEvent(&event);
                            }))
                            .is_err()
                        {
                            eprintln!("macOS 視窗拖動例外");
                        }
                    }
                    "titlebarDoubleClick" => {
                        replace_tracked_event(&ivars.last_mouse_down, None);
                        let pref = NSUserDefaults::standardUserDefaults()
                            .stringForKey(ns_string!("AppleActionOnDoubleClick"))
                            .map(|value| value.to_string());
                        let _ = objc2::exception::catch(AssertUnwindSafe(|| {
                            match pref.as_deref() {
                                Some("Minimize") => ns_window.performMiniaturize(None),
                                Some("None") => (),
                                _ => ns_window.performZoom(None),
                            }
                        }));
                    }
                    _ => (),
                }
            }));
        }
    }
);

pub fn attach(main: &WebviewWindow) -> tauri::Result<()> {
    let window = main.clone();
    let (tx, rx) = mpsc::channel();
    main.with_webview(move |view| {
        let Some(mtm) = MainThreadMarker::new() else {
            let _ = tx.send(Err(io::Error::other("macOS 視窗初始化不在主執行緒")));
            return;
        };
        let controller_ptr = view.controller() as *mut WKUserContentController;
        let ns_window_ptr = view.ns_window() as *const c_void;
        if controller_ptr.is_null() || ns_window_ptr.is_null() {
            let _ = tx.send(Err(io::Error::other("無法取得 macOS WebView 控制器或視窗")));
            return;
        }
        let result = unsafe {
            let controller = &*controller_ptr;
            let last_mouse_down: Rc<RefCell<Option<Retained<NSEvent>>>> =
                Rc::new(RefCell::new(None));
            let tracked = Rc::clone(&last_mouse_down);
            // 不快取初始 windowNumber（關窗隱藏再顯示後可能改變）；於 did_receive 比對當下視窗編號。
            let block = RcBlock::new(move |event_ptr: NonNull<NSEvent>| -> *mut NSEvent {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    let event = event_ptr.as_ref();
                    match event.r#type() {
                        NSEventType::LeftMouseDown => {
                            replace_tracked_event(&tracked, Some(event.retain()));
                        }
                        NSEventType::LeftMouseUp => {
                            replace_tracked_event(&tracked, None);
                        }
                        _ => (),
                    }
                }));
                event_ptr.as_ptr()
            });
            let mask = NSEventMask::LeftMouseDown | NSEventMask::LeftMouseUp;
            let monitor = NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block);
            let handler = mtm.alloc::<MacChromeHandler>().set_ivars(MacChromeIvars {
                window,
                ns_window_ptr,
                last_mouse_down,
                monitor,
            });
            let handler: Retained<MacChromeHandler> = msg_send![super(handler), init];
            let proto = ProtocolObject::from_ref(&*handler);
            let name = ns_string!("codaWindow");
            objc2::exception::catch(AssertUnwindSafe(|| {
                controller.addScriptMessageHandler_name(proto, name);
            }))
            .map_err(|_| io::Error::other("註冊 macOS 視窗拖動處理器失敗"))
        };
        let _ = tx.send(result);
    })?;
    rx.recv().map_err(io::Error::other)??;

    let window = main.clone();
    main.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            let _ = window.with_webview(|view| unsafe {
                let controller_ptr = view.controller() as *mut WKUserContentController;
                if !controller_ptr.is_null() {
                    let controller = &*controller_ptr;
                    let _ = objc2::exception::catch(AssertUnwindSafe(|| {
                        controller.removeScriptMessageHandlerForName(ns_string!("codaWindow"));
                    }));
                }
            });
        }
    });
    Ok(())
}
