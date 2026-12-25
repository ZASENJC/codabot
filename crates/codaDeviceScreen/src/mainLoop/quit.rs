//! 本进程与 Coda 主程序是同一个 `.app`，按应用标识发来的退出请求可能落到这里：转告宿主退出，再收尾结束。
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::{NSApplication, NSApplicationDelegate, NSApplicationTerminateReply};
use objc2_foundation::{NSObject, NSObjectProtocol};

define_class!(
    // SAFETY: NSObject 没有子类化要求；QuitDelegate 不实现 Drop。
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct QuitDelegate;

    unsafe impl NSObjectProtocol for QuitDelegate {}

    unsafe impl NSApplicationDelegate for QuitDelegate {
        #[unsafe(method(applicationShouldTerminate:))]
        fn shouldTerminate(&self, _app: &NSApplication) -> NSApplicationTerminateReply {
            crate::worker::quitRequested();
            NSApplicationTerminateReply::TerminateNow
        }
    }
);

/// 装好代理。`NSApplication` 不持有代理，返回值须保留到事件循环结束。
pub fn install(app: &NSApplication, mtm: MainThreadMarker) -> impl Sized {
    let delegate: Retained<QuitDelegate> = unsafe { msg_send![QuitDelegate::alloc(mtm), init] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    delegate
}
