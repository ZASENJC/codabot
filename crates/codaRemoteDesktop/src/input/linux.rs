use super::*;
use crate::wayland::{self, PortalInput};
use x11rb::{
    connection::Connection,
    protocol::{xproto::*, xtest},
    rust_connection::RustConnection,
};

pub(super) struct XInput {
    conn: RustConnection,
    root: u32,
}

impl XInput {
    pub(super) fn open() -> Option<Self> {
        if wayland::active() {
            return None;
        }
        let (conn, screen) = x11rb::connect(None).ok()?;
        xtest::get_version(&conn, 2, 2).ok()?.reply().ok()?;
        let root = conn.setup().roots[screen].root;
        Some(Self { conn, root })
    }

    fn send(&self, kind: u8, detail: u8, pos: Option<(i32, i32)>) {
        let (x, y) = pos.unwrap_or_default();
        let _ = xtest::fake_input(
            &self.conn, kind, detail, 0, self.root, x as i16, y as i16, 0,
        );
    }
    fn flush(&self) {
        let _ = self.conn.flush();
    }
}

// Xorg evdev 键码 = Linux input-event-codes + 8。扩展键与 Set 1 不同。
fn evdevCode(spec: ScancodeSpec) -> Option<u8> {
    let evdev = match (spec.extended, spec.scan) {
        (false, 0x01..=0x58) => spec.scan as u8,
        (false, 0x59) => 117,
        (false, 0x64..=0x6e) => 183 + (spec.scan - 0x64) as u8,
        (false, 0x76) => 194,
        (true, 0x1c) => 96,
        (true, 0x1d) => 97,
        (true, 0x35) => 98,
        (true, 0x37) => 99,
        (true, 0x38) => 100,
        (true, 0x45) => 69,
        (true, 0x47) => 102,
        (true, 0x48) => 103,
        (true, 0x49) => 104,
        (true, 0x4b) => 105,
        (true, 0x4d) => 106,
        (true, 0x4f) => 107,
        (true, 0x50) => 108,
        (true, 0x51) => 109,
        (true, 0x52) => 110,
        (true, 0x53) => 111,
        (true, 0x5b) => 125,
        (true, 0x5c) => 126,
        (true, 0x5d) => 127,
        (true, 0x69) => 159,
        (true, 0x6a) => 158,
        _ => return None,
    };
    Some(evdev)
}

impl InputInjector {
    pub(crate) fn bindPortal(&mut self, input: Option<PortalInput>) {
        self.portal = input;
    }

    pub(super) fn pointer(&self, x: f64, y: f64) {
        if let Some(portal) = &self.portal {
            portal.pointer(x, y);
            return;
        }
        if let Some(input) = &self.platform {
            input.send(
                MOTION_NOTIFY_EVENT,
                0,
                Some(self.displayRect.position(x, y)),
            );
            input.flush();
        }
    }

    pub(super) fn button(&self, button: MouseButtonKind, pressed: bool, pos: Option<(f64, f64)>) {
        if let Some(portal) = &self.portal {
            if let Some((x, y)) = pos {
                portal.pointer(x, y);
            }
            portal.button(button, pressed);
            return;
        }
        let Some(input) = &self.platform else { return };
        if let Some((x, y)) = pos {
            input.send(
                MOTION_NOTIFY_EVENT,
                0,
                Some(self.displayRect.position(x, y)),
            );
        }
        let detail = match button {
            MouseButtonKind::Left => 1,
            MouseButtonKind::Middle => 2,
            MouseButtonKind::Right => 3,
            MouseButtonKind::Back => 8,
            MouseButtonKind::Forward => 9,
        };
        input.send(
            if pressed {
                BUTTON_PRESS_EVENT
            } else {
                BUTTON_RELEASE_EVENT
            },
            detail,
            None,
        );
        input.flush();
    }

    pub(super) fn scroll(&self, dx: i32, dy: i32, x: f64, y: f64) {
        if let Some(portal) = &self.portal {
            portal.pointer(x, y);
            portal.scroll(dx, -dy);
            return;
        }
        let Some(input) = &self.platform else { return };
        input.send(
            MOTION_NOTIFY_EVENT,
            0,
            Some(self.displayRect.position(x, y)),
        );
        for (steps, button) in [
            (dy, if dy > 0 { 4 } else { 5 }),
            (dx, if dx > 0 { 7 } else { 6 }),
        ] {
            for _ in 0..steps.unsigned_abs() {
                input.send(BUTTON_PRESS_EVENT, button, None);
                input.send(BUTTON_RELEASE_EVENT, button, None);
            }
        }
        input.flush();
    }

    pub(super) fn key(&self, spec: ScancodeSpec, pressed: bool) {
        let Some(evdev) = evdevCode(spec) else { return };
        if let Some(portal) = &self.portal {
            portal.key(evdev, pressed);
            return;
        }
        if let Some(input) = &self.platform {
            input.send(
                if pressed {
                    KEY_PRESS_EVENT
                } else {
                    KEY_RELEASE_EVENT
                },
                evdev + 8,
                None,
            );
            input.flush();
        }
    }

    pub(super) fn text(&self, text: &str) {
        const xkShiftL: u32 = 0xffe1;
        const fallbackShiftKeycode: u8 = 50;

        // 仅使用当前布局已有字符，不改全局键盘映射、剪贴板或输入法。
        if text.is_empty() || !self.pressedKeys.is_empty() {
            return;
        }
        if let Some(portal) = &self.portal {
            portal.text(text);
            return;
        }
        let Some(input) = &self.platform else { return };
        let setup = input.conn.setup();
        let first = setup.min_keycode;
        let Ok(cookie) = get_keyboard_mapping(&input.conn, first, setup.max_keycode - first + 1)
        else {
            return;
        };
        let Ok(map) = cookie.reply() else { return };
        let stride = usize::from(map.keysyms_per_keycode);
        if stride == 0 {
            return;
        }
        let shiftKeycode = map
            .keysyms
            .chunks_exact(stride)
            .enumerate()
            .find_map(|(i, row)| {
                row.contains(&xkShiftL)
                    .then(|| u8::try_from(usize::from(first) + i).ok())
                    .flatten()
            })
            .unwrap_or(fallbackShiftKeycode);
        let mut keys = Vec::with_capacity(text.len());
        let mut skippedChars: usize = 0;
        for ch in text.chars() {
            let sym = match ch {
                '\n' | '\r' => 0xff0d,
                '\t' => 0xff09,
                c if c.is_control() => {
                    skippedChars += 1;
                    continue;
                }
                c if c as u32 <= 255 => c as u32,
                c => 0x01000000 | c as u32,
            };
            let Some((i, level)) =
                map.keysyms
                    .chunks_exact(stride)
                    .enumerate()
                    .find_map(|(i, row)| {
                        row.iter()
                            .take(2)
                            .position(|s| *s == sym)
                            .map(|level| (i, level))
                    })
            else {
                skippedChars += 1;
                continue;
            };
            if let Ok(keycode) = u8::try_from(usize::from(first) + i) {
                keys.push((keycode, level));
            } else {
                skippedChars += 1;
            }
        }
        if skippedChars > 0 {
            crate::diagStderr(format_args!(
                "[codaRemoteDesktop] X11 文本注入跳过 {skippedChars} 个当前键盘布局无法映射的字符"
            ));
        }
        if keys.is_empty() {
            return;
        }
        for (key, level) in keys {
            if level == 1 {
                input.send(KEY_PRESS_EVENT, shiftKeycode, None);
            }
            input.send(KEY_PRESS_EVENT, key, None);
            input.send(KEY_RELEASE_EVENT, key, None);
            if level == 1 {
                input.send(KEY_RELEASE_EVENT, shiftKeycode, None);
            }
        }
        input.flush();
    }
}
