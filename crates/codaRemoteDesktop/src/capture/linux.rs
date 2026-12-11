use super::*;
use crate::cursor::{CursorShape, maxCursorSide};
use crate::wayland;
use std::{
    sync::{Arc, atomic::AtomicBool},
    thread,
};
use x11rb::{
    connection::Connection,
    protocol::{
        Event, damage, randr, screensaver, xfixes,
        xproto::{self, ImageFormat, ImageOrder},
    },
    rust_connection::RustConnection,
};

fn unavailable<T>(_: T) -> String {
    "无法访问 X11 桌面，请检查显示器和图形会话权限".into()
}

struct Desktop {
    conn: RustConnection,
    root: u32,
    monitors: Vec<randr::MonitorInfo>,
}

fn desktop() -> Result<Desktop, String> {
    if std::env::var_os("DISPLAY").is_none_or(|v| v.is_empty()) {
        return Err("未检测到活动 X11 桌面，请先登录图形会话。".into());
    }
    let (conn, screen) = x11rb::connect(None).map_err(unavailable)?;
    let setup = conn.setup();
    let screen = &setup.roots[screen];
    let root = screen.root;
    let visual = screen
        .allowed_depths
        .iter()
        .flat_map(|d| &d.visuals)
        .find(|v| v.visual_id == screen.root_visual);
    if setup.image_byte_order != ImageOrder::LSB_FIRST
        || !setup
            .pixmap_formats
            .iter()
            .any(|f| f.depth == screen.root_depth && f.bits_per_pixel == 32)
        || !visual
            .is_some_and(|v| (v.red_mask, v.green_mask, v.blue_mask) == (0xff0000, 0xff00, 0xff))
    {
        return Err("X11 需要 32 位存储的 RGB 真彩色桌面".into());
    }
    randr::query_version(&conn, 1, 5)
        .map_err(unavailable)?
        .reply()
        .map_err(unavailable)?;
    xfixes::query_version(&conn, 5, 0)
        .map_err(unavailable)?
        .reply()
        .map_err(unavailable)?;
    damage::query_version(&conn, 1, 1)
        .map_err(unavailable)?
        .reply()
        .map_err(unavailable)?;
    let mut monitors = randr::get_monitors(&conn, root, true)
        .map_err(unavailable)?
        .reply()
        .map_err(|_| "远程控制需要 XRandR 1.5 或更高版本")?
        .monitors;
    monitors.retain(|m| {
        m.width >= 64 && m.height >= 64 && u32::from(m.width) * u32::from(m.height) <= 33_554_432
    });
    monitors.sort_by_key(|m| !m.primary);
    if monitors.is_empty() {
        return Err("没有可采集的 X11 显示器".into());
    }
    Ok(Desktop {
        conn,
        root,
        monitors,
    })
}

fn id(m: &randr::MonitorInfo) -> String {
    format!("x11-{}", m.name)
}

pub fn probeDisplays() -> Result<Vec<DisplayDescriptor>, String> {
    if wayland::active() {
        // 系统选择器只在已认证的会话内展示物理屏，探测绝不借用 XWayland。
        wayland::probe()?;
        return Ok(Vec::new());
    }
    Ok(desktop()?
        .monitors
        .iter()
        .enumerate()
        .map(|(i, m)| DisplayDescriptor {
            id: id(m),
            name: format!("显示器 {}", i + 1),
            width: m.width.into(),
            height: m.height.into(),
            scale: 1.0,
            primary: i == 0,
            adapterLuid: 0,
            outputIndex: i as u32,
        })
        .collect())
}

pub fn listDisplays() -> Vec<DisplayDescriptor> {
    probeDisplays().unwrap_or_default()
}

pub fn openCapturer(
    displayId: Option<&str>,
    controlAllowed: bool,
    stop: &AtomicBool,
) -> Result<Box<dyn ScreenCapturer>, String> {
    if wayland::active() {
        if displayId.is_some() {
            return Err("Wayland 仅允许宿主机在系统弹窗中选择共享屏幕。".into());
        }
        return wayland::open(controlAllowed, stop);
    }
    let Desktop {
        conn,
        root,
        monitors,
    } = desktop()?;
    let monitor = monitors
        .into_iter()
        .find(|m| displayId.is_none_or(|s| s == id(m)))
        .ok_or("指定的 X11 显示器已断开")?;
    let mask = randr::NotifyMask::SCREEN_CHANGE
        | randr::NotifyMask::CRTC_CHANGE
        | randr::NotifyMask::OUTPUT_CHANGE;
    randr::select_input(&conn, root, mask)
        .map_err(unavailable)?
        .check()
        .map_err(unavailable)?;
    // 挂起状态随采集连接释放。没有屏保扩展的 X Server 仍可采集。
    if let Ok(version) = screensaver::query_version(&conn, 1, 1)
        && version.reply().is_ok()
    {
        let _ = screensaver::suspend(&conn, 1);
    }
    let damageId = conn.generate_id().map_err(unavailable)?;
    damage::create(&conn, damageId, root, damage::ReportLevel::NON_EMPTY)
        .map_err(unavailable)?
        .check()
        .map_err(unavailable)?;
    Ok(Box::new(X11 {
        conn,
        root,
        monitor,
        damageId,
        dirty: true,
        separated: false,
        serial: None,
        cursor: CursorSnapshot::hidden(),
        pending: None,
        lastPoll: None,
        lastFrame: None,
        seq: 0,
    }))
}

struct X11 {
    conn: RustConnection,
    root: u32,
    monitor: randr::MonitorInfo,
    damageId: u32,
    dirty: bool,
    separated: bool,
    serial: Option<u32>,
    cursor: CursorSnapshot,
    pending: Option<CursorSnapshot>,
    lastPoll: Option<Instant>,
    lastFrame: Option<Instant>,
    seq: u64,
}

impl X11 {
    fn pollCursor(&mut self) -> Result<(), String> {
        let image = xfixes::get_cursor_image(&self.conn)
            .map_err(unavailable)?
            .reply()
            .map_err(unavailable)?;
        let (w, h) = (u32::from(image.width), u32::from(image.height));
        let shape = if self.serial == Some(image.cursor_serial) {
            self.cursor.shape.clone()
        } else if w.max(h) <= maxCursorSide
            && w.min(h) > 0
            && image.cursor_image.iter().any(|p| p >> 24 != 0)
        {
            // XFixes 使用预乘 ARGB，查看端 PNG 使用直通 RGBA。
            let mut rgba = Vec::with_capacity(image.cursor_image.len() * 4);
            for pixel in image.cursor_image {
                let [a, r, g, b] = pixel.to_be_bytes();
                let straight = |c: u8| (u32::from(c) * 255 / u32::from(a.max(1))).min(255) as u8;
                rgba.extend([straight(r), straight(g), straight(b), a]);
            }
            Some(Arc::new(CursorShape {
                width: w,
                height: h,
                hotX: u32::from(image.xhot).min(w - 1),
                hotY: u32::from(image.yhot).min(h - 1),
                rgba,
            }))
        } else {
            None
        };
        self.serial = Some(image.cursor_serial);
        let x = i32::from(image.x) - i32::from(self.monitor.x);
        let y = i32::from(image.y) - i32::from(self.monitor.y);
        let visible = shape.is_some()
            && (0..self.width() as i32).contains(&x)
            && (0..self.height() as i32).contains(&y);
        let next = CursorSnapshot {
            visible,
            x,
            y,
            shape,
        };
        if !self.cursor.sameAs(&next) || self.lastFrame.is_none() {
            if self.separated {
                self.pending = Some(next.clone());
            } else {
                self.dirty = true;
            }
        }
        self.cursor = next;
        Ok(())
    }

    fn composite(&self, bgra: &mut [u8]) {
        let Some(shape) = self.cursor.shape.as_ref().filter(|_| self.cursor.visible) else {
            return;
        };
        for (i, pixel) in shape.rgba.as_chunks::<4>().0.iter().enumerate() {
            let x = self.cursor.x + (i as u32 % shape.width) as i32 - shape.hotX as i32;
            let y = self.cursor.y + (i as u32 / shape.width) as i32 - shape.hotY as i32;
            if x < 0 || y < 0 || x >= self.width() as i32 || y >= self.height() as i32 {
                continue;
            }
            let offset = (y as usize * self.width() as usize + x as usize) * 4;
            let a = u16::from(pixel[3]);
            for c in 0..3 {
                bgra[offset + c] = ((u16::from(bgra[offset + c]) * (255 - a)
                    + u16::from(pixel[2 - c]) * a)
                    / 255) as u8;
            }
        }
    }
}

impl ScreenCapturer for X11 {
    fn width(&self) -> u32 {
        self.monitor.width.into()
    }
    fn height(&self) -> u32 {
        self.monitor.height.into()
    }
    fn desktopRect(&self) -> (i32, i32, u32, u32) {
        (
            self.monitor.x.into(),
            self.monitor.y.into(),
            self.width(),
            self.height(),
        )
    }
    fn displayId(&self) -> Option<String> {
        Some(id(&self.monitor))
    }
    fn backendName(&self) -> &'static str {
        "X11 / XDamage"
    }
    fn setCursorSeparated(&mut self, separated: bool) {
        if self.separated != separated {
            self.separated = separated;
            self.dirty = true;
            self.lastFrame = None;
            self.pending = None;
        }
    }
    fn takeCursorUpdate(&mut self) -> Option<CursorSnapshot> {
        self.pending.take()
    }
    fn nextFrame(&mut self, timeout: Duration) -> Result<CapturePoll, String> {
        if let Some(last) = self.lastPoll {
            thread::sleep(timeout.min(Duration::from_millis(12).saturating_sub(last.elapsed())));
        }
        self.lastPoll = Some(Instant::now());
        self.pollCursor()?;
        while let Some(event) = self.conn.poll_for_event().map_err(unavailable)? {
            match event {
                Event::DamageNotify(_) => self.dirty = true,
                Event::RandrNotify(_) | Event::RandrScreenChangeNotify(_) => {
                    return Ok(CapturePoll::ModeChanged {
                        width: self.width(),
                        height: self.height(),
                    });
                }
                Event::Error(e) => return Err(unavailable(e)),
                _ => {}
            }
        }
        if !self.dirty
            || self
                .lastFrame
                .is_some_and(|t| t.elapsed() < Duration::from_millis(33))
        {
            return Ok(CapturePoll::Unchanged);
        }
        // 先清除累计损坏区，截图期间产生的更新会触发下一次通知。
        damage::subtract(&self.conn, self.damageId, 0u32, 0u32).map_err(unavailable)?;
        let m = &self.monitor;
        let capturedAt = Instant::now();
        let mut bgra = xproto::get_image(
            &self.conn,
            ImageFormat::Z_PIXMAP,
            self.root,
            m.x,
            m.y,
            m.width,
            m.height,
            u32::MAX,
        )
        .map_err(unavailable)?
        .reply()
        .map_err(unavailable)?
        .data;
        if bgra.len() != self.width() as usize * self.height() as usize * 4 {
            return Err("X11 采集帧长度异常".into());
        }
        if !self.separated {
            self.composite(&mut bgra);
        }
        self.dirty = false;
        self.lastFrame = Some(capturedAt);
        self.seq += 1;
        Ok(CapturePoll::Frame(CapturedFrame {
            width: self.width(),
            height: self.height(),
            stride: self.width() * 4,
            bgra,
            capturedAt,
            seq: self.seq,
            isDxgi: false,
        }))
    }
}
