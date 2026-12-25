use std::{
    collections::VecDeque,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE,
    System::Threading::{CreateEventW, INFINITE, SetEvent},
    UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW,
        QS_ALLINPUT, TranslateMessage,
    },
};

type Work = Box<dyn FnOnce() + Send>;

static queue: Mutex<VecDeque<Work>> = Mutex::new(VecDeque::new());

/// 有新任务时置位的系统事件，进程内一直有效。
fn wake() -> Option<HANDLE> {
    static event: OnceLock<Option<usize>> = OnceLock::new();
    let create = || unsafe { CreateEventW(None, false, false, None) }.ok().map(|handle| handle.0 as usize);
    event.get_or_init(create).map(|handle| HANDLE(handle as *mut _))
}

fn next() -> Option<Work> {
    queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
}

/// 在主线程上依次执行。
pub fn post(work: impl FnOnce() + Send + 'static) {
    queue.lock().unwrap_or_else(|e| e.into_inner()).push_back(Box::new(work));
    if let Some(wake) = wake() {
        let _ = unsafe { SetEvent(wake) };
    }
}

/// 运行消息循环，直到进程退出。
pub fn run() {
    let Some(wake) = wake() else { return };
    loop {
        while let Some(work) = next() {
            work();
        }
        waitMessages(&[wake], INFINITE);
    }
}

/// 处理系统消息一小段时间，不执行 `post` 的任务。
pub fn pump(duration: Duration) {
    let deadline = Instant::now() + duration;
    loop {
        let rest = deadline.saturating_duration_since(Instant::now());
        waitMessages(&[], rest.as_millis() as u32);
        if rest.is_zero() {
            return;
        }
    }
}

fn waitMessages(handles: &[HANDLE], milliseconds: u32) {
    let mut message = MSG::default();
    unsafe {
        let _ = MsgWaitForMultipleObjectsEx(Some(handles), milliseconds, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
