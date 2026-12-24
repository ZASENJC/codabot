use super::{Output, Phase, Touch, currentTarget};
use crate::display::unit;
use std::{
    cell::Cell,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

/// 标记本进程注入的事件，避免再被自己接管。
const marker: usize = 0x434f_4453;
/// 滚轮一格对应的滚动距离，按逻辑点计。多数应用滚三行，约这么长。
const notch: f64 = 100.0;

static touches: OnceLock<mpsc::Sender<Touch>> = OnceLock::new();
static listening: AtomicBool = AtomicBool::new(false);
/// 按下被接管后，直到抬起都继续接管，手指滑出屏幕也一样。
static tracking: AtomicBool = AtomicBool::new(false);

/// 在独立线程上监听鼠标。回调一慢会拖住整机鼠标，因此不与主线程共用。
pub fn listen(sender: &mpsc::Sender<Touch>) -> bool {
    if listening.load(Ordering::Acquire) {
        return true;
    }
    touches.get_or_init(|| sender.clone());
    let (ready, started) = mpsc::channel();
    std::thread::spawn(move || {
        let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(intercept), None, 0) };
        listening.store(hook.is_ok(), Ordering::Release);
        let _ = ready.send(hook.is_ok());
        // 钩子经本线程的消息循环回调。
        let mut message = MSG::default();
        while hook.is_ok() && unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {}
    });
    started.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
}

/// 返回非 0 即拦下事件。
unsafe extern "system" fn intercept(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    let pass = || unsafe { CallNextHookEx(None, code, message, data) };
    let phase = match message.0 as u32 {
        WM_LBUTTONDOWN => Phase::Down,
        WM_MOUSEMOVE => Phase::Move,
        WM_LBUTTONUP => Phase::Up,
        _ => return pass(),
    };
    if code != HC_ACTION as i32 {
        return pass();
    }
    let Some(target) = currentTarget() else {
        tracking.store(false, Ordering::Relaxed);
        return pass();
    };
    // SAFETY: 系统保证回调期间事件有效。
    let event = unsafe { &*(data.0 as *const MSLLHOOKSTRUCT) };
    // 系统不提供注入者，只能排除实体鼠标和自己发出的事件。
    if event.flags & LLMHF_INJECTED == 0 || event.dwExtraInfo == marker {
        return pass();
    }
    let (x, y) = (f64::from(event.pt.x), f64::from(event.pt.y));
    let taken = match phase {
        Phase::Down => {
            let inside = target.bounds.contains(x, y);
            tracking.store(inside, Ordering::Relaxed);
            inside
        }
        Phase::Move => tracking.load(Ordering::Relaxed),
        Phase::Up => tracking.swap(false, Ordering::Relaxed),
    };
    let touch = Touch { phase, x, y, at: Instant::now() };
    if taken && touches.get().is_some_and(|sender| sender.send(touch).is_ok()) {
        return LRESULT(1);
    }
    pass()
}

pub fn inject(output: &Output) {
    match *output {
        Output::MoveTo { x, y } | Output::Drag { x, y } => send(&[at(x, y, MOUSE_EVENT_FLAGS(0))]),
        // 连击由系统按时间和位置判断。
        Output::Press { x, y, .. } => send(&[at(x, y, MOUSEEVENTF_LEFTDOWN)]),
        Output::Release { x, y, .. } => send(&[at(x, y, MOUSEEVENTF_LEFTUP)]),
        Output::RightClick { x, y } => {
            send(&[at(x, y, MOUSEEVENTF_RIGHTDOWN), at(x, y, MOUSEEVENTF_RIGHTUP)]);
        }
        // 横向滚轮以向右为正，与内容移动方向相反。
        Output::Scroll { dx, dy } => {
            let (across, down) = (wheel(&restX, -dx), wheel(&restY, dy));
            let events = [(MOUSEEVENTF_WHEEL, down), (MOUSEEVENTF_HWHEEL, across)];
            let events: Vec<_> = events
                .into_iter()
                .filter(|(_, amount)| *amount != 0)
                .map(|(flags, amount)| input(0, 0, amount, flags))
                .collect();
            send(&events);
        }
    }
}

thread_local! {
    /// 换算成滚轮量后不足一个单位的余量。手势只在一条线程上注入。
    static restX: Cell<f64> = const { Cell::new(0.0) };
    static restY: Cell<f64> = const { Cell::new(0.0) };
}

fn wheel(rest: &'static std::thread::LocalKey<Cell<f64>>, distance: i32) -> i32 {
    let total = rest.get() + f64::from(distance) * f64::from(WHEEL_DELTA) / (notch * unit);
    rest.set(total.fract());
    total as i32
}

/// 绝对坐标以整个虚拟桌面为 65536 格，取像素中心避免舍入到邻格。
fn at(x: f64, y: f64, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    let scale = |value: f64, start, length| unsafe {
        ((value - f64::from(GetSystemMetrics(start)) + 0.5) * 65536.0 / f64::from(GetSystemMetrics(length))) as i32
    };
    input(
        scale(x, SM_XVIRTUALSCREEN, SM_CXVIRTUALSCREEN),
        scale(y, SM_YVIRTUALSCREEN, SM_CYVIRTUALSCREEN),
        0,
        flags | MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    )
}

fn input(dx: i32, dy: i32, amount: i32, dwFlags: MOUSE_EVENT_FLAGS) -> INPUT {
    let mi = MOUSEINPUT { dx, dy, mouseData: amount as u32, dwFlags, time: 0, dwExtraInfo: marker };
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } }
}

fn send(events: &[INPUT]) {
    if !events.is_empty() {
        unsafe { SendInput(events, size_of::<INPUT>() as i32) };
    }
}
