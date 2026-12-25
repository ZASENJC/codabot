//! 系统发来的退出（程序坞「退出」、注销关机、`osascript` 等走 `NSApplication terminate:`）：tao 没有实现
//! `applicationShouldTerminate:`，系统会不等停服直接结束进程。这里补上这个方法，先走与 ⌘Q 相同的排空，完成后再答复系统。
use crate::update::{Terminate, Updater};
use objc2::{
    MainThreadMarker,
    ffi::class_addMethod,
    msg_send,
    runtime::{AnyClass, AnyObject, Imp, Sel},
    sel,
};
use objc2_app_kit::{NSApp, NSApplicationTerminateReply};
use std::sync::OnceLock;
use tauri::{AppHandle, Manager};

static handle: OnceLock<AppHandle> = OnceLock::new();

extern "C-unwind" fn shouldTerminate(
    _this: &AnyObject,
    _cmd: Sel,
    _sender: *mut AnyObject,
) -> NSApplicationTerminateReply {
    let Some(app) = handle.get() else {
        return NSApplicationTerminateReply::TerminateNow;
    };
    match app.state::<Updater>().guard_terminate(app) {
        Terminate::Now => NSApplicationTerminateReply::TerminateNow,
        Terminate::Later => NSApplicationTerminateReply::TerminateLater,
        Terminate::Busy => NSApplicationTerminateReply::TerminateCancel,
    }
}

/// 在主线程、事件循环建立之后调用一次。
pub fn install(app: &AppHandle) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let ns = NSApp(mtm);
    let Some(delegate) = ns.delegate() else {
        tracing::warn!("没有应用代理，系统退出时不会等待停服");
        return;
    };
    if handle.set(app.clone()).is_err() {
        return;
    }
    let object: &AnyObject = (*delegate).as_ref();
    let class: *const AnyClass = object.class();
    // SAFETY: 函数签名与类型编码（NSUInteger 返回值，self、_cmd、一个对象参数）一致；类由 tao 注册，进程内一直有效。
    let added = unsafe {
        let method: Imp = std::mem::transmute::<
            extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> NSApplicationTerminateReply,
            Imp,
        >(shouldTerminate);
        class_addMethod(
            class.cast_mut(),
            sel!(applicationShouldTerminate:),
            method,
            c"Q@:@".as_ptr(),
        )
    };
    if !added.as_bool() {
        tracing::warn!("应用代理已有退出处理，沿用原有行为");
        return;
    }
    // NSApplication 在设置代理时记下它实现了哪些方法，补上方法后重新设置一次。
    ns.setDelegate(None);
    ns.setDelegate(Some(&delegate));
}

/// 答复此前返回 `Terminate::Later` 的退出请求：`true` 时系统随即结束本进程。
pub fn reply(app: &AppHandle, ok: bool) {
    let result = app.run_on_main_thread(move || {
        if let Some(mtm) = MainThreadMarker::new() {
            // SAFETY: 方法接受一个 BOOL，无返回值。
            let _: () = unsafe { msg_send![&*NSApp(mtm), replyToApplicationShouldTerminate: ok] };
        }
    });
    if let Err(error) = result {
        tracing::warn!("答复系统退出请求失败：{error}");
    }
}
