//! 把 UU 发来的单指鼠标操作翻译成触摸手势。只处理触摸模式屏内由 UU 注入的左键。
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

use crate::protocol::Rect;
use std::{
    sync::{Mutex, OnceLock, mpsc},
    time::{Duration, Instant},
};

/// 手指移动超过此距离视为滑动，按基准档的点计。
const slideDistance: f64 = 10.0;
const holdTime: Duration = Duration::from_millis(500);
const doubleTapTime: Duration = Duration::from_millis(350);
const doubleTapDistance: f64 = 20.0;
/// 松手前停顿超过此时间，不带惯性。
const restTime: Duration = Duration::from_millis(80);
const frame: Duration = Duration::from_millis(8);
/// 惯性速度衰减到 1/e 所需的秒数，与停止时的速度（点/秒）。
const decay: f64 = 0.325;
const minSpeed: f64 = 20.0;

/// 翻译手势的范围。
#[derive(Clone, Copy)]
pub struct Target {
    pub bounds: Rect,
    /// 当前档相对基准档的倍数，距离阈值随之放大
    pub scale: f64,
    /// 注入鼠标的进程，Windows 无法取得
    #[cfg_attr(windows, allow(dead_code))]
    pub injector: Option<i32>,
}

static target: Mutex<Option<Target>> = Mutex::new(None);

/// 设定范围，`None` 为停用。首次启用时开始监听，返回监听是否可用。
pub fn setTarget(next: Option<Target>) -> bool {
    static sender: OnceLock<mpsc::Sender<Touch>> = OnceLock::new();
    let enabled = next.is_some();
    *target.lock().unwrap_or_else(|e| e.into_inner()) = next;
    if !enabled {
        return true;
    }
    let touches = sender.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || translate(&rx));
        tx
    });
    platform::listen(touches)
}

fn currentTarget() -> Option<Target> {
    *target.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Down,
    Move,
    Up,
}

struct Touch {
    phase: Phase,
    x: f64,
    y: f64,
    at: Instant,
}

/// 翻译后要注入的鼠标操作。Windows 自行判断连击，不用 `clicks`。
#[cfg_attr(windows, allow(dead_code))]
enum Output {
    MoveTo { x: f64, y: f64 },
    Press { x: f64, y: f64, clicks: u32 },
    Drag { x: f64, y: f64 },
    Release { x: f64, y: f64, clicks: u32 },
    RightClick { x: f64, y: f64 },
    /// 内容随手指移动的距离
    Scroll { dx: i32, dy: i32 },
}

/// 逐个识别并注入。没有新操作时按识别器要求的时间醒来，处理长按与惯性。
fn translate(touches: &mpsc::Receiver<Touch>) {
    let mut recognizer = Recognizer::default();
    loop {
        let outputs = match recognizer.wait() {
            Some(wait) => match touches.recv_timeout(wait) {
                Ok(touch) => recognizer.feed(&touch, currentTarget().map_or(1.0, |t| t.scale)),
                Err(mpsc::RecvTimeoutError::Timeout) => recognizer.tick(Instant::now()),
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            },
            None => match touches.recv() {
                Ok(touch) => recognizer.feed(&touch, currentTarget().map_or(1.0, |t| t.scale)),
                Err(_) => return,
            },
        };
        outputs.iter().for_each(platform::inject);
    }
}

#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    /// `quiet`：这一按只用来停住惯性滚动，松手不点击
    Pressed { x: f64, y: f64, at: Instant, quiet: bool },
    Held { x: f64, y: f64 },
    Dragging,
    Sliding { x: f64, y: f64, at: Instant, speed: (f64, f64) },
    Coasting { at: Instant, speed: (f64, f64) },
}

#[derive(Default)]
struct Recognizer {
    stage: Stage,
    /// 不足一个单位的滚动余量
    rest: (f64, f64),
    lastTap: Option<(f64, f64, Instant, u32)>,
}

impl Recognizer {
    fn wait(&self) -> Option<Duration> {
        match self.stage {
            Stage::Pressed { at, .. } => Some(holdTime.saturating_sub(at.elapsed())),
            Stage::Coasting { .. } => Some(frame),
            _ => None,
        }
    }

    fn feed(&mut self, touch: &Touch, scale: f64) -> Vec<Output> {
        let &Touch { phase, x, y, at } = touch;
        match (phase, &self.stage) {
            (Phase::Down, stage) => {
                let quiet = matches!(stage, Stage::Coasting { .. });
                self.stage = Stage::Pressed { x, y, at, quiet };
                vec![Output::MoveTo { x, y }]
            }
            (Phase::Move, &Stage::Pressed { x: startX, y: startY, at: startAt, .. }) => {
                if (x - startX).hypot(y - startY) < slideDistance * scale {
                    return Vec::new();
                }
                if at.saturating_duration_since(startAt) >= holdTime {
                    return self.startDrag(startX, startY, x, y);
                }
                self.rest = (0.0, 0.0);
                self.stage = Stage::Sliding { x, y, at, speed: (0.0, 0.0) };
                self.scroll(x - startX, y - startY)
            }
            (Phase::Move, &Stage::Held { x: startX, y: startY }) => {
                if (x - startX).hypot(y - startY) < slideDistance * scale / 2.0 {
                    return Vec::new();
                }
                self.startDrag(startX, startY, x, y)
            }
            (Phase::Move, Stage::Dragging) => vec![Output::Drag { x, y }],
            (Phase::Move, &Stage::Sliding { x: lastX, y: lastY, at: lastAt, speed }) => {
                let seconds = at.saturating_duration_since(lastAt).as_secs_f64().max(0.001);
                // 与上次速度平均，避免最后一两个事件抖动决定惯性。
                let blend = |last: f64, moved: f64| last * 0.6 + moved / seconds * 0.4;
                let speed = (blend(speed.0, x - lastX), blend(speed.1, y - lastY));
                self.stage = Stage::Sliding { x, y, at, speed };
                self.scroll(x - lastX, y - lastY)
            }
            (Phase::Up, &Stage::Pressed { at: startAt, .. })
                if at.saturating_duration_since(startAt) >= holdTime =>
            {
                self.stage = Stage::Idle;
                vec![Output::RightClick { x, y }]
            }
            (Phase::Up, &Stage::Pressed { x, y, quiet, .. }) => {
                self.stage = Stage::Idle;
                if quiet { Vec::new() } else { self.tap(x, y, at, scale) }
            }
            (Phase::Up, &Stage::Held { x, y }) => {
                self.stage = Stage::Idle;
                vec![Output::RightClick { x, y }]
            }
            (Phase::Up, Stage::Dragging) => {
                self.stage = Stage::Idle;
                vec![Output::Release { x, y, clicks: 1 }]
            }
            (Phase::Up, &Stage::Sliding { at: lastAt, speed, .. }) => {
                let resting = at.saturating_duration_since(lastAt) > restTime;
                self.stage = if resting { Stage::Idle } else { Stage::Coasting { at, speed } };
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn tick(&mut self, now: Instant) -> Vec<Output> {
        match self.stage {
            Stage::Pressed { x, y, at, .. } if now.saturating_duration_since(at) >= holdTime => {
                self.stage = Stage::Held { x, y };
                Vec::new()
            }
            Stage::Coasting { at, speed } => {
                let seconds = now.saturating_duration_since(at).as_secs_f64();
                let fade = (-seconds / decay).exp();
                let next = (speed.0 * fade, speed.1 * fade);
                self.stage = if next.0.hypot(next.1) < minSpeed {
                    Stage::Idle
                } else {
                    Stage::Coasting { at: now, speed: next }
                };
                self.scroll(speed.0 * seconds, speed.1 * seconds)
            }
            _ => Vec::new(),
        }
    }

    fn startDrag(&mut self, startX: f64, startY: f64, x: f64, y: f64) -> Vec<Output> {
        self.stage = Stage::Dragging;
        vec![Output::Press { x: startX, y: startY, clicks: 1 }, Output::Drag { x, y }]
    }

    fn tap(&mut self, x: f64, y: f64, at: Instant, scale: f64) -> Vec<Output> {
        let clicks = match self.lastTap {
            Some((lastX, lastY, lastAt, clicks))
                if at.saturating_duration_since(lastAt) < doubleTapTime
                    && (x - lastX).hypot(y - lastY) < doubleTapDistance * scale =>
            {
                clicks % 3 + 1
            }
            _ => 1,
        };
        self.lastTap = Some((x, y, at, clicks));
        vec![Output::Press { x, y, clicks }, Output::Release { x, y, clicks }]
    }

    fn scroll(&mut self, dx: f64, dy: f64) -> Vec<Output> {
        let total = (self.rest.0 + dx, self.rest.1 + dy);
        let whole = (total.0.trunc(), total.1.trunc());
        self.rest = (total.0 - whole.0, total.1 - whole.1);
        if whole == (0.0, 0.0) {
            return Vec::new();
        }
        vec![Output::Scroll { dx: whole.0 as i32, dy: whole.1 as i32 }]
    }
}
