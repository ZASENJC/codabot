//! 会话：识别连入的设备、建屏、铺放窗口，断开后还原。会话状态只在这里维护。
use crate::{
    display::{self, Surroundings, VirtualDisplay},
    gesture,
    protocol::{Command, Device, Rect, Reply, ScreenInfo, Settings, State},
    size::Ladder,
    uu::Observation,
    window::{self, Original, Window},
};
use std::{
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};

/// 连续这么久没有信号才算断开。
const lostTime: Duration = Duration::from_millis(1500);
/// 自己加撤屏会让 UU 短暂重建窗口与推流，期间不判断开。
const quietTime: Duration = Duration::from_secs(5);
/// 断开后保留屏幕等待重连。
const graceTime: Duration = Duration::from_secs(15);
/// 连入后等待读到设备名称的时间，过后沿用上次的设备。名称每 2 秒读一次。
const nameTime: Duration = Duration::from_secs(3);
/// 底部横条在 540 点短边上的高度。
const barHeight: f64 = 28.0;
const designWidth: f64 = 540.0;
/// 实际大小超出可用区域不到此值，视为已铺满。
const fitTolerance: f64 = 2.0;
/// 窗口左上角允许偏出虚拟屏的距离。
const positionTolerance: f64 = 10.0;
/// 一次会话内最多几次把被系统隐藏的电脑屏幕设回来，避免与系统来回争抢、反复闪黑。
const revealLimit: u32 = 3;
/// 建屏后等待 UU 切到虚拟屏的时间，过后不论是否切换都取消镜像。
const pullTime: Duration = Duration::from_secs(4);

struct Screen {
    display: VirtualDisplay,
    name: String,
    ladder: Ladder,
    landscape: bool,
    width: u32,
}

struct Active {
    device: Device,
    /// 名称没读到，沿用了上次的设备
    assumed: bool,
    /// 用户手动开始，识别到其他设备也不换
    manual: bool,
    screens: Vec<Screen>,
    current: usize,
    revealed: u32,
    /// 正以镜像让 UU 切到虚拟屏，值为开始时间
    pulling: Option<Instant>,
}

struct Placed {
    window: Window,
    /// 装下窗口本身所需的档位，弹出面板收起后据此换回
    width: u32,
    area: Rect,
}

#[derive(Default)]
struct Link {
    connected: bool,
    connectedAt: Option<Instant>,
    lastSeen: Option<Instant>,
    lostAt: Option<Instant>,
    quietUntil: Option<Instant>,
}

pub struct Session {
    recordPath: PathBuf,
    settings: Settings,
    observed: Observation,
    link: Link,
    active: Option<Active>,
    /// 建屏前的其他屏幕布局，全部撤屏下线后还原
    surroundings: Option<Surroundings>,
    /// 已释放、尚未下线的屏
    leaving: Vec<u32>,
    placed: Option<Placed>,
    moved: Vec<Original>,
    /// 撤屏或启动后还原一次窗口。没放回的留在记录里，下次再试
    restoring: bool,
    listVisible: bool,
    /// 用户结束或准备失败后，本次连接内不再自动准备
    held: bool,
    message: Option<String>,
    checkedAt: Instant,
}

impl Session {
    pub fn new(directory: PathBuf) -> Self {
        let recordPath = directory.join("windows.json");
        // 上次异常退出时留下的记录：先把窗口放回去。
        let moved = std::fs::read(&recordPath)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let mut session = Self {
            recordPath,
            settings: Settings::default(),
            observed: Observation::default(),
            link: Link::default(),
            active: None,
            surroundings: None,
            leaving: Vec::new(),
            placed: None,
            moved,
            restoring: true,
            listVisible: true,
            held: false,
            message: None,
            checkedAt: Instant::now(),
        };
        session.restoreWindows();
        session
    }

    pub fn handle(&mut self, command: Command) -> Result<Reply, String> {
        match command {
            Command::Configure { settings } => {
                if settings != self.settings {
                    let mainChanged = settings.mainScreen != self.settings.mainScreen;
                    self.settings = settings;
                    self.held = false;
                    self.decide();
                    if mainChanged {
                        self.arrange();
                    }
                }
            }
            Command::Start { device } => {
                if !self.settings.enabled {
                    return Err("请先开启设备屏幕".into());
                }
                let device = self.device(&device).cloned().ok_or("没有这台设备的配置")?;
                self.begin(device, false, true)?;
                self.held = false;
            }
            Command::Stop => {
                self.end();
                self.held = self.link.connected || self.settings.mainScreen;
            }
            Command::Windows => {
                let windows = window::list().into_iter().map(|window| window.info).collect();
                return Ok(Reply::Windows { windows });
            }
            Command::Apps => return Ok(Reply::Apps { apps: window::apps() }),
            Command::Place { window } => {
                self.place(window::find(window).ok_or("窗口已关闭")?)?;
            }
            Command::Open { path } => {
                self.active.as_ref().ok_or(notActive)?;
                self.place(window::open(&path)?)?;
            }
            Command::ShowList => self.listVisible = true,
        }
        Ok(Reply::Done)
    }

    pub fn observe(&mut self, observed: Observation) {
        self.observed = observed;
        let now = Instant::now();
        if self.observed.present {
            self.link.lastSeen = Some(now);
            self.link.lostAt = None;
            if !self.link.connected {
                self.link.connected = true;
                self.link.connectedAt = Some(now);
            }
        } else if self.link.connected
            && self.link.lastSeen.is_none_or(|at| now.saturating_duration_since(at) > lostTime)
            && self.link.quietUntil.is_none_or(|until| now > until)
        {
            self.link.connected = false;
            self.link.lostAt = Some(now);
            tracing::info!("UU 已断开");
            self.held = false;
            self.message = None;
            if let Some(active) = &mut self.active {
                active.manual = false;
            }
        }
        self.decide();
        self.settle();
        self.follow();
        self.finishPull();
        if now.saturating_duration_since(self.checkedAt) >= Duration::from_secs(1) {
            self.checkedAt = now;
            self.reveal();
            self.refit();
        }
        self.updateGesture();
    }

    fn device(&self, name: &str) -> Option<&Device> {
        self.settings.devices.iter().find(|device| device.name == name)
    }

    /// 读不到名称时使用的设备：上次用的，没有则取第一台。
    fn fallback(&self) -> Option<&Device> {
        let last = self.settings.lastDevice.as_deref().and_then(|name| self.device(name));
        last.or(self.settings.devices.first())
    }

    /// 有人连入，但既读不到名称，也没有任何设备配置可用。
    fn unnamed(&self) -> bool {
        self.link.connected
            && !self.held
            && self.settings.devices.is_empty()
            && self.observed.controllers.is_empty()
            && self.link.connectedAt.is_some_and(|at| at.elapsed() >= nameTime)
    }

    /// 接管时列表可能短暂列出多台，正在用的那台仍在就不换。
    fn controller(&self) -> Option<&str> {
        let names = &self.observed.controllers;
        let current = self.active.as_ref().map(|active| &active.device.name);
        names.iter().find(|name| Some(*name) == current).or(names.first()).map(String::as_str)
    }

    /// 按设置与连接状态决定建屏、换屏或撤屏。
    fn decide(&mut self) {
        if !self.settings.enabled {
            return self.end();
        }
        let expired = self.link.lostAt.is_none_or(|at| at.elapsed() > graceTime);
        if !self.link.connected && !self.settings.mainScreen {
            if expired && self.active.as_ref().is_some_and(|active| !active.manual) {
                self.end();
            }
            if self.active.is_none() {
                return;
            }
        }
        if self.held {
            return;
        }
        let controller = self.controller().map(str::to_owned);
        let (name, assumed) = match (&self.active, controller) {
            // 手动选定的，或沿用上次而后读到别的名称的，由用户决定换不换。
            (Some(active), read) if active.manual || active.assumed => {
                (active.device.name.clone(), active.assumed && read.as_ref() != Some(&active.device.name))
            }
            (Some(active), None) => (active.device.name.clone(), false),
            (_, Some(name)) => (name, false),
            (None, None) if self.link.connected
                && self.link.connectedAt.is_some_and(|at| at.elapsed() < nameTime) =>
            {
                return;
            }
            (None, None) => match self.fallback() {
                Some(device) => (device.name.clone(), true),
                // 连入时由宿主建一份默认配置后重新下发，见 `State::unnamed`。
                None => return,
            },
        };
        // 新设备由宿主按名称生成配置后重新下发；配置被删除时撤屏。
        let Some(device) = self.device(&name).cloned() else {
            if self.active.as_ref().is_some_and(|active| active.device.name == name) {
                self.end();
            }
            return;
        };
        // 用户补上权限或退出 Snug 后自动继续，不必重新连接。
        if self.active.is_none() && let Some(message) = blocked() {
            self.message = Some(message.into());
            return;
        }
        let manual = self.active.as_ref().is_some_and(|active| active.manual);
        if let Err(message) = self.begin(device, assumed, manual) {
            tracing::warn!("准备虚拟屏失败：{message}");
            self.message = Some(message);
            self.held = true;
        }
    }

    fn begin(&mut self, device: Device, assumed: bool, manual: bool) -> Result<(), String> {
        if let Some(active) = &mut self.active {
            let same = Device { confirmed: device.confirmed, ..active.device.clone() } == device;
            if same {
                (active.device, active.assumed, active.manual) = (device, assumed, manual);
                return Ok(());
            }
        }
        if let Some(message) = blocked() {
            return Err(message.into());
        }
        self.releaseScreens();
        // 新旧两块屏可能共用编号或身份，等旧屏下线再建。
        crate::mainLoop::waitUntil(Duration::from_secs(5), || {
            self.leaving.retain(|&id| display::isOnline(id));
            self.leaving.is_empty()
        });
        // 上次撤下的屏还没下线时，沿用当时记录的布局。
        if self.surroundings.is_none() {
            self.surroundings = Some(Surroundings::capture(&self.leaving));
        }
        let mut screens = Vec::new();
        for landscape in [false, true] {
            let wanted = match device.kind {
                crate::protocol::DeviceKind::Computer => !landscape,
                _ if landscape => device.landscape,
                _ => device.portrait,
            };
            if !wanted {
                continue;
            }
            let ladder = Ladder::new(&device, landscape);
            let name = match (device.portrait && device.landscape, landscape) {
                (false, _) => device.name.clone(),
                (true, false) => format!("{} 竖屏", device.name),
                (true, true) => format!("{} 横屏", device.name),
            };
            let serial = device.serial * 2 + u32::from(landscape);
            match VirtualDisplay::create(&name, serial, &ladder) {
                Ok(display) => {
                    let width = ladder.base();
                    screens.push(Screen { display, name, ladder, landscape, width });
                }
                Err(message) => {
                    self.leaving.extend(screens.iter().map(|screen: &Screen| screen.display.id));
                    drop(screens);
                    self.quiet();
                    return Err(message);
                }
            }
        }
        self.active = Some(Active { device, assumed, manual, screens, current: 0, revealed: 0, pulling: None });
        self.listVisible = true;
        self.message = None;
        self.arrange();
        self.pull();
        self.follow();
        Ok(())
    }

    /// UU 正在推送虚拟屏。
    fn streamed(&self) -> bool {
        self.active.as_ref().is_some_and(|active| {
            active.screens.iter().any(|screen| Some(screen.display.id) == self.observed.streaming)
        })
    }

    /// UU 连入时推的是主屏，建屏后不会自行切换。每次建屏只引导一次，之后用户可在 UU 里自由切屏。
    fn pull(&mut self) {
        if !self.link.connected || self.observed.streaming.is_none() || self.streamed() {
            return;
        }
        let (Some(active), Some(surroundings)) = (&mut self.active, &self.surroundings) else { return };
        match surroundings.mirror(active.screens[0].display.id) {
            Ok(true) => active.pulling = Some(Instant::now()),
            Ok(false) => return,
            Err(message) => {
                tracing::warn!("无法让 UU 切到虚拟屏：{message}");
                // 超时的布局修改可能已生效一半。
                return self.arrange();
            }
        }
        self.quiet();
    }

    /// UU 已切到虚拟屏或等待超时后取消镜像。
    fn finishPull(&mut self) {
        let streamed = self.streamed();
        let Some(active) = &mut self.active else { return };
        let Some(since) = active.pulling else { return };
        if !streamed && since.elapsed() < pullTime {
            return;
        }
        active.pulling = None;
        if streamed {
            tracing::info!("UU 已切到虚拟屏");
        } else {
            tracing::warn!("UU 没有切到虚拟屏，须在 UU 中手动切换");
        }
        self.arrange();
    }

    /// 加屏时系统可能改动其他屏幕，先设回原样，再按设置决定主屏。
    fn arrange(&mut self) {
        let Some(active) = &self.active else { return };
        let restored = self.surroundings.as_ref().map_or(Ok(()), Surroundings::restore);
        let arranged = restored.and_then(|()| {
            if self.settings.mainScreen { display::setMain(active.screens[0].display.id) } else { Ok(()) }
        });
        if let Err(message) = arranged {
            tracing::warn!("调整屏幕布局失败：{message}");
            self.message = Some(format!("调整屏幕布局失败：{message}"));
        }
        self.quiet();
    }

    /// UU 开始抓屏后系统仍可能隐藏电脑屏幕，发现后重新布局。
    fn reveal(&mut self) {
        let Some(active) = &mut self.active else { return };
        if active.revealed > revealLimit || !self.surroundings.as_ref().is_some_and(Surroundings::hidden) {
            return;
        }
        active.revealed += 1;
        if active.revealed > revealLimit {
            tracing::warn!("系统反复隐藏电脑屏幕，不再处理");
            self.message = Some("系统反复关闭电脑屏幕，结束后会恢复".into());
            return;
        }
        self.arrange();
    }

    fn quiet(&mut self) {
        self.link.quietUntil = Some(Instant::now() + quietTime);
    }

    fn releaseScreens(&mut self) {
        let Some(active) = self.active.take() else { return };
        gesture::setTarget(None);
        self.placed = None;
        self.restoring = true;
        for screen in active.screens {
            display::rescuePointer(screen.display.id);
            self.leaving.push(screen.display.id);
        }
        self.quiet();
    }

    /// 结束会话。布局和窗口在屏幕真正下线后由 `settle` 还原。
    fn end(&mut self) {
        self.releaseScreens();
        self.settle();
    }

    fn settle(&mut self) {
        self.leaving.retain(|&id| display::isOnline(id));
        if self.active.is_some() || !self.leaving.is_empty() {
            return;
        }
        if let Some(surroundings) = self.surroundings.take() {
            tracing::info!("虚拟屏已撤掉");
            if let Err(message) = surroundings.restore() {
                tracing::warn!("还原其他屏幕布局失败：{message}");
            }
        }
        self.restoreWindows();
    }

    fn restoreWindows(&mut self) {
        // 没有权限时保留记录，下次再还原。
        if !self.restoring || self.moved.is_empty() || !window::permitted() {
            return;
        }
        self.restoring = false;
        for original in std::mem::take(&mut self.moved) {
            if let Err(message) = window::restore(&original) {
                tracing::warn!("窗口没有放回原位：{message}");
                self.message = Some(format!("有窗口没有放回原位：{message}"));
                self.moved.push(original);
            }
        }
        if self.moved.is_empty() {
            let _ = std::fs::remove_file(&self.recordPath);
        } else if let Err(e) = self.saveMoved() {
            tracing::warn!("无法更新窗口记录：{e}");
        }
    }

    /// 没能放上虚拟屏的窗口当场放回原位，放不回的留到撤屏时再试。
    fn putBack(&mut self, id: u32) {
        let Some(index) = self.moved.iter().position(|original| original.window == id) else { return };
        if let Err(message) = window::restore(&self.moved[index]) {
            tracing::warn!("窗口没有放回原位：{message}");
            return;
        }
        self.moved.remove(index);
        if let Err(e) = self.saveMoved() {
            tracing::warn!("无法更新窗口记录：{e}");
        }
    }

    /// 退出前同步收尾。
    pub fn shutdown(&mut self) {
        self.end();
        crate::mainLoop::waitUntil(Duration::from_secs(3), || {
            self.leaving.iter().all(|&id| !display::isOnline(id))
        });
        self.leaving.clear();
        self.settle();
    }

    /// 用户在 UU 中切到另一块屏时，把当前窗口带过去。
    fn follow(&mut self) {
        let Some(active) = &mut self.active else { return };
        let streaming = self.observed.streaming;
        let next = active.screens.iter().position(|screen| Some(screen.display.id) == streaming);
        let Some(next) = next.filter(|&next| next != active.current) else { return };
        active.current = next;
        if let Some(placed) = self.placed.take()
            && let Err(message) = self.place(placed.window)
        {
            self.message = Some(message);
        }
    }

    fn place(&mut self, window: Window) -> Result<(), String> {
        self.active.as_ref().ok_or(notActive)?;
        if !self.moved.iter().any(|original| original.window == window.info.id) {
            self.moved.push(window.original().ok_or("读不到窗口位置")?);
            if let Err(e) = self.saveMoved() {
                self.moved.pop();
                return Err(format!("无法记录窗口原位，未移动窗口：{e}"));
            }
        }
        self.placed = None;
        self.listVisible = true;
        let area = match self.fill(&window) {
            Ok(area) => area,
            Err(message) => {
                self.putBack(window.info.id);
                return Err(message);
            }
        };
        window.activate();
        self.placed = Some(Placed { window, width: self.width(), area });
        self.listVisible = false;
        self.message = None;
        self.updateGesture();
        Ok(())
    }

    /// 把窗口铺满当前屏，返回所占区域。
    fn fill(&mut self, window: &Window) -> Result<Rect, String> {
        window.unfold()?;
        self.resize(self.baseWidth())?;
        let area = self.area();
        let factor = excess(self.moveTo(window, area)?, area);
        if factor <= 1.0 {
            return Ok(area);
        }
        // 应用不允许缩到这么小时，换到装得下的一档再铺一次。
        self.resize(self.widthFor(factor))?;
        let area = self.area();
        self.moveTo(window, area)?;
        Ok(area)
    }

    /// 移动后核对窗口确实到了当前屏。
    fn moveTo(&self, window: &Window, area: Rect) -> Result<Rect, String> {
        let bounds = self.screen().map(|s| display::bounds(s.display.id)).unwrap_or_default();
        let frame = window.setFrame(area).ok_or("应用没有响应，窗口没有移动")?;
        let slack = positionTolerance * display::unit;
        if bounds.contains(frame.x + slack, frame.y + slack) {
            return Ok(frame);
        }
        tracing::warn!(?bounds, ?area, ?frame, "窗口没有移到虚拟屏");
        Err("窗口没有移到虚拟屏，请再试一次".into())
    }

    fn saveMoved(&self) -> std::io::Result<()> {
        let directory = self.recordPath.parent().ok_or(std::io::ErrorKind::NotFound)?;
        std::fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        file.write_all(&serde_json::to_vec(&self.moved)?)?;
        file.as_file().sync_all()?;
        file.persist(&self.recordPath)?;
        Ok(())
    }

    /// 窗口弹出面板或可用区域变化时重新铺放，窗口关闭后回到列表。
    fn refit(&mut self) {
        let Some(placed) = &self.placed else { return };
        if !placed.window.exists() {
            self.placed = None;
            self.listVisible = true;
            return;
        }
        let area = self.area();
        let wanted = match placed.window.sheet() {
            // 面板所需档位按当前档换算，不小于窗口本身所需。
            Some(sheet) => placed.width.max(self.widthFor(excess(sheet, area))),
            None => placed.width,
        };
        let changed = wanted != self.width();
        if changed && let Err(message) = self.resize(wanted) {
            tracing::warn!("换档失败：{message}");
            return;
        }
        let area = self.area();
        if let Some(placed) = &mut self.placed
            && (changed || area != placed.area)
        {
            placed.window.setFrame(area);
            placed.area = area;
        }
    }

    fn screen(&self) -> Option<&Screen> {
        self.active.as_ref().map(|active| &active.screens[active.current])
    }

    fn width(&self) -> u32 {
        self.screen().map_or(0, |screen| screen.width)
    }

    fn baseWidth(&self) -> u32 {
        self.screen().map_or(0, |screen| screen.ladder.base())
    }

    fn widthFor(&self, factor: f64) -> u32 {
        self.screen().map_or(0, |screen| screen.ladder.widthFor(screen.width, factor))
    }

    fn resize(&mut self, width: u32) -> Result<(), String> {
        let Some(active) = &mut self.active else { return Ok(()) };
        let screen = &mut active.screens[active.current];
        if screen.width != width {
            screen.display.resize(&screen.ladder, width)?;
            screen.width = width;
            self.quiet();
        }
        Ok(())
    }

    /// 触摸模式下为底部横条留出位置，横条随档位放大，在设备上大小不变。
    fn bar(&self) -> f64 {
        match (&self.active, self.screen()) {
            (Some(active), Some(screen)) if active.device.touch => {
                (barHeight * shortSide(screen) / designWidth * display::unit).round()
            }
            _ => 0.0,
        }
    }

    fn area(&self) -> Rect {
        let area = self.screen().map(|s| display::workArea(s.display.id)).unwrap_or_default();
        Rect { height: area.height - self.bar(), ..area }
    }

    fn surface(&self) -> Option<Rect> {
        let bar = self.bar();
        if bar == 0.0 {
            return None;
        }
        let area = self.area();
        Some(if self.listVisible {
            Rect { height: area.height + bar, ..area }
        } else {
            Rect { y: area.y + area.height, height: bar, ..area }
        })
    }

    fn updateGesture(&self) {
        let target = match (&self.active, self.screen()) {
            (Some(active), Some(screen)) if active.device.touch => Some(gesture::Target {
                bounds: display::bounds(screen.display.id),
                scale: shortSide(screen) / designWidth * display::unit,
                injector: self.observed.injector,
            }),
            _ => None,
        };
        gesture::setTarget(target);
    }

    pub fn state(&self) -> State {
        let screens = self.active.iter().flat_map(|active| &active.screens);
        let current = self.screen().map(|screen| screen.display.id);
        State {
            permitted: window::permitted(),
            uuRunning: self.observed.running,
            connected: self.link.connected,
            controller: self.controller().map(str::to_owned),
            unnamed: self.unnamed(),
            device: self.active.as_ref().map(|active| active.device.name.clone()),
            assumed: self.active.as_ref().is_some_and(|active| active.assumed),
            screens: screens
                .map(|screen| ScreenInfo {
                    id: screen.display.id,
                    name: screen.name.clone(),
                    landscape: screen.landscape,
                    bounds: display::bounds(screen.display.id),
                })
                .collect(),
            current,
            selected: current.is_some() && self.observed.streaming == current,
            touch: self.active.as_ref().is_some_and(|active| active.device.touch),
            listVisible: self.listVisible,
            window: self.placed.as_ref().map(|placed| placed.window.info.clone()),
            surface: self.surface(),
            message: self.message.clone(),
        }
    }
}

/// 暂时不能建屏的原因。
fn blocked() -> Option<&'static str> {
    if !window::permitted() {
        return Some("没有辅助功能权限，请在系统设置中允许 Coda Bot");
    }
    window::conflicting().then_some("Snug 正在运行，两者不能同时使用，请先退出 Snug")
}

const notActive: &str = "还没有准备好屏幕";

fn shortSide(screen: &Screen) -> f64 {
    f64::from(screen.width.min(screen.ladder.height(screen.width)))
}

/// 内容超出区域的倍数，放得下时为 1。
fn excess(content: Rect, area: Rect) -> f64 {
    if content.width <= area.width + fitTolerance && content.height <= area.height + fitTolerance {
        return 1.0;
    }
    (content.width / area.width).max(content.height / area.height)
}
