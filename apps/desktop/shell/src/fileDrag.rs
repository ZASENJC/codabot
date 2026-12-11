#![allow(non_snake_case, non_upper_case_globals)]
//! 系统原生文件拖出（拖到 Finder / 资源管理器等）；仅 macOS 与 Windows，其余平台走 `Shell` 默认的「不支持」。
//!
//! 页面是外部 URL、没有 Tauri JS API，所以由本地运行时 HTTP 路由调到这里。拖拽必须在主线程发起；
//! 本函数在拖拽会话结束（放下或取消）时才返回，并带安全超时，避免会话没有真正开始时永远挂起。
use drag::{DragItem, DragResult, Image, Options};
use parking_lot::Mutex;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tauri::AppHandle;
use tokio::sync::oneshot;

/// 拖拽预览图（内嵌小 PNG，避免用大尺寸应用图标）。
const dragIcon: &[u8] = include_bytes!("../assets/dragIcon.png");
/// 单次拖拽会话的安全上限；正常几秒内结束。
const dragTimeout: Duration = Duration::from_secs(300);

type Outcome = Result<(), String>;
type Slot = Arc<Mutex<Option<oneshot::Sender<Outcome>>>>;

/// 只回报一次结果：放下 / 取消 / 启动失败谁先到谁生效。
fn settle(slot: &Slot, outcome: Outcome) {
    if let Some(tx) = slot.lock().take() {
        let _ = tx.send(outcome);
    }
}

/// macOS 只有在鼠标左键仍按下时才能开始拖拽会话；松开后调用会静默失败且没有回调。
#[cfg(target_os = "macos")]
fn leftButtonHeld() -> bool {
    objc2_app_kit::NSEvent::pressedMouseButtons() & 1 == 1
}

#[cfg(not(target_os = "macos"))]
fn leftButtonHeld() -> bool {
    true
}

/// 在主线程发起拖拽；Windows 上 `start_drag` 会阻塞到拖拽结束，macOS 上立即返回、结束时走回调。
fn begin(app: &AppHandle, paths: Vec<PathBuf>, slot: &Slot) -> Outcome {
    // 拖拽从当前聚焦的页面窗口发起（模块独立窗口或主窗口）。
    let window = crate::window::focusedPageWindow(app).ok_or("主窗口不可用")?;
    if !leftButtonHeld() {
        return Err("鼠标已松开，无法开始拖拽".to_owned());
    }
    let onEnd = slot.clone();
    drag::start_drag(
        &window,
        DragItem::Files(paths),
        Image::Raw(dragIcon.to_vec()),
        move |_: DragResult, _| settle(&onEnd, Ok(())),
        Options::default(),
    )
    .map_err(|e| e.to_string())
}

pub(crate) async fn start(app: &AppHandle, paths: Vec<PathBuf>) -> Outcome {
    let (tx, rx) = oneshot::channel();
    let slot: Slot = Arc::new(Mutex::new(Some(tx)));
    let handle = app.clone();
    let onMain = slot.clone();
    app.run_on_main_thread(move || {
        if let Err(message) = begin(&handle, paths, &onMain) {
            settle(&onMain, Err(message));
        }
    })
    .map_err(|e| e.to_string())?;
    match tokio::time::timeout(dragTimeout, rx).await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(_)) => Err("拖拽会话已中断".to_owned()),
        Err(_) => Err("拖拽会话超时".to_owned()),
    }
}
