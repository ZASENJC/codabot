use super::{
    Navigation,
    splash::{Splash, read_startup_appearance},
};
use crate::{layout::Layout, navigation::is_desktop_main_page};
use block2::RcBlock;
use objc2::{
    DeclaredClass, MainThreadOnly, Message, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject, ProtocolObject},
};
use objc2_app_kit::{
    NSApp, NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSEvent, NSEventMask, NSEventType, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask,
    NSWindowTabbingMode,
};
use objc2_foundation::{
    MainThreadMarker, NSDistributedNotificationCenter, NSNotification, NSObjectProtocol,
    NSOperationQueue, NSString, NSUserDefaults, ns_string,
};
use objc2_web_kit::{WKScriptMessage, WKScriptMessageHandler, WKUserContentController};
use std::{
    cell::RefCell,
    ffi::c_void,
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::NonNull,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
use tauri::{Manager, WebviewWindow, WindowEvent};

struct MacChromeIvars {
    window: WebviewWindow,
    // 僅作指標身份比對（不解參考），避免強持有 NSWindow 形成循環參考。
    ns_window_ptr: *const c_void,
    fullscreen: Arc<AtomicBool>,
    last_mouse_down: Rc<RefCell<Option<Retained<NSEvent>>>>,
    monitor: Option<Retained<AnyObject>>,
    theme_observer: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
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
        if let Some(observer) = self.theme_observer.take() {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let _ = objc2::exception::catch(AssertUnwindSafe(|| unsafe {
                    let obj =
                        &*std::ptr::from_ref::<ProtocolObject<dyn NSObjectProtocol>>(&*observer)
                            .cast::<AnyObject>();
                    NSDistributedNotificationCenter::defaultCenter().removeObserver(obj);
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
    slot.try_borrow_mut()
        .ok()
        .and_then(|mut guard| guard.take())
}

// 讀取 macOS 系統級深淺外觀（AppleInterfaceStyle），不受本程式 NSWindow/NSApp 外觀覆蓋污染。
fn system_is_dark() -> bool {
    let mut dark = false;
    let _ = objc2::exception::catch(AssertUnwindSafe(|| {
        dark = NSUserDefaults::standardUserDefaults()
            .stringForKey(ns_string!("AppleInterfaceStyle"))
            .is_some_and(|value| value.to_string().eq_ignore_ascii_case("Dark"));
    }));
    dark
}

fn dispatch_desktop_event(window: &WebviewWindow, name: &str, detail_js: &str) {
    let port = window.state::<Navigation>().port();
    if port == 0 {
        return;
    }
    let origin = format!("http://127.0.0.1:{port}");
    let _ = window.eval(format!(
        "(()=>{{const q=new URLSearchParams(location.search);if(location.origin!=='{origin}'||location.pathname!=='/'||q.get('desktop')!=='1')return;window.dispatchEvent(new CustomEvent('{name}',{{detail:{detail_js}}}));}})();"
    ));
}

fn report_system_theme(window: &WebviewWindow, dark: bool) {
    dispatch_desktop_event(window, "coda:mac-system-theme", &format!("{{dark:{dark}}}"));
}

fn report_fullscreen(window: &WebviewWindow, active: bool) {
    dispatch_desktop_event(window, "coda:window-fullscreen", &active.to_string());
}

fn report_splash_holding(window: &WebviewWindow, holding: bool) {
    dispatch_desktop_event(window, "coda:mac-splash-holding", &holding.to_string());
}

// 同步主視窗與 NSApp 外觀（1 深色、0 淺色、-1 跟隨系統），讓原生液態玻璃／毛玻璃、標題列、捲動條與原生選單即時隨主題切換。
fn apply_appearance(mtm: MainThreadMarker, ns_window: &NSWindow, appearance: i32) {
    let target = if appearance < 0 {
        None
    } else {
        let name = unsafe {
            if appearance != 0 {
                NSAppearanceNameDarkAqua
            } else {
                NSAppearanceNameAqua
            }
        };
        NSAppearance::appearanceNamed(name)
    };
    let _ = objc2::exception::catch(AssertUnwindSafe(|| {
        ns_window.setAppearance(target.as_deref());
        NSApp(mtm).setAppearance(target.as_deref());
    }));
}

// 啟用 macOS 原生全螢幕與視窗平鋪（Sequoia / Tahoe 綠燈平鋪選單），停用非預期的系統分頁合併與背景誤拖動。
fn configure_native_window(ns_window: &NSWindow) {
    let _ = objc2::exception::catch(AssertUnwindSafe(|| {
        let mut behavior = ns_window.collectionBehavior();
        behavior &= !(NSWindowCollectionBehavior::FullScreenNone
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::FullScreenDisallowsTiling);
        behavior |= NSWindowCollectionBehavior::FullScreenPrimary
            | NSWindowCollectionBehavior::Managed
            | NSWindowCollectionBehavior::FullScreenAllowsTiling;
        ns_window.setCollectionBehavior(behavior);
        ns_window.setTabbingMode(NSWindowTabbingMode::Disallowed);
        ns_window.setMovableByWindowBackground(false);
    }));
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
                let mtm = MainThreadMarker::from(this);
                match action.as_str() {
                    "appearance:light" => {
                        apply_appearance(mtm, &ns_window, 0);
                        return;
                    }
                    "appearance:dark" => {
                        apply_appearance(mtm, &ns_window, 1);
                        return;
                    }
                    "appearance:system" => {
                        apply_appearance(mtm, &ns_window, -1);
                        return;
                    }
                    "sync" => {
                        let is_fs = ns_window
                            .styleMask()
                            .contains(NSWindowStyleMask::FullScreen);
                        ivars.fullscreen.store(is_fs, Ordering::Release);
                        let splash_holding = ivars.window.state::<Splash>().is_holding_window();
                        report_fullscreen(&ivars.window, is_fs);
                        report_system_theme(&ivars.window, system_is_dark());
                        report_splash_holding(&ivars.window, splash_holding);
                        return;
                    }
                    _ => (),
                }
                if ns_window
                    .styleMask()
                    .contains(NSWindowStyleMask::FullScreen)
                {
                    replace_tracked_event(&ivars.last_mouse_down, None);
                    return;
                }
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
                        let _ =
                            objc2::exception::catch(AssertUnwindSafe(|| match pref.as_deref() {
                                Some("Minimize") => ns_window.performMiniaturize(None),
                                Some("None") => (),
                                _ => ns_window.performZoom(None),
                            }));
                    }
                    _ => (),
                }
            }));
        }
    }
);

pub fn attach(main: &WebviewWindow) -> tauri::Result<()> {
    let initial_appearance = Layout::load()
        .map(|layout| read_startup_appearance(&layout))
        .unwrap_or(1);
    let fullscreen = Arc::new(AtomicBool::new(main.is_fullscreen().unwrap_or(false)));
    let fullscreen_for_ivars = Arc::clone(&fullscreen);
    let window = main.clone();
    let (tx, rx) = mpsc::channel();
    main.with_webview(move |view| {
        let Some(mtm) = MainThreadMarker::new() else {
            let _ = tx.send(Err(io::Error::other("macOS 視窗初始化不在主執行緒")));
            return;
        };
        let controller_ptr = view.controller() as *mut WKUserContentController;
        let ns_window_ptr = view.ns_window() as *mut NSWindow;
        if controller_ptr.is_null() || ns_window_ptr.is_null() {
            let _ = tx.send(Err(io::Error::other("無法取得 macOS WebView 控制器或視窗")));
            return;
        }
        let result = unsafe {
            let ns_window = &*ns_window_ptr;
            configure_native_window(ns_window);
            apply_appearance(mtm, ns_window, initial_appearance);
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
            let window_for_theme = window.clone();
            let theme_block = RcBlock::new(move |_notification: NonNull<NSNotification>| {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    if window_for_theme.state::<Navigation>().port() != 0 {
                        report_system_theme(&window_for_theme, system_is_dark());
                    }
                }));
            });
            let theme_observer = objc2::exception::catch(AssertUnwindSafe(|| {
                let queue = NSOperationQueue::mainQueue();
                NSDistributedNotificationCenter::defaultCenter()
                    .addObserverForName_object_queue_usingBlock(
                        Some(ns_string!("AppleInterfaceThemeChangedNotification")),
                        None,
                        Some(&queue),
                        &theme_block,
                    )
            }))
            .ok();
            let handler = mtm.alloc::<MacChromeHandler>().set_ivars(MacChromeIvars {
                window,
                ns_window_ptr: ns_window_ptr.cast::<c_void>(),
                fullscreen: fullscreen_for_ivars,
                last_mouse_down,
                monitor,
                theme_observer,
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

    // 主動推送一次初始狀態，彌補 builder.build() 早期 commit 文件時 macChrome.js send("sync") 先於 codaWindow 註冊而漏失的競態。
    let initial_fs = fullscreen.load(Ordering::Acquire);
    let splash_holding = main.state::<Splash>().is_holding_window();
    report_fullscreen(main, initial_fs);
    report_system_theme(main, system_is_dark());
    report_splash_holding(main, splash_holding);

    let window = main.clone();
    main.on_window_event(move |event| match event {
        WindowEvent::Resized(_) => {
            if let Ok(next) = window.is_fullscreen()
                && fullscreen.swap(next, Ordering::AcqRel) != next
            {
                report_fullscreen(&window, next);
            }
        }
        WindowEvent::Destroyed => {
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
        _ => (),
    });
    Ok(())
}
