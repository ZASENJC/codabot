use super::*;
use core_graphics::{
    event::{
        CGEvent, CGEventFlags as Flags, CGEventTapLocation, CGEventType as Kind, CGMouseButton,
        EventField, ScrollEventUnit,
    },
    event_source::{CGEventSource, CGEventSourceStateID},
    geometry::CGPoint,
};
use objc2_app_kit::NSEvent;
use std::time::Instant;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

pub(super) fn canControl() -> bool {
    unsafe { AXIsProcessTrusted() }
}

#[derive(Default)]
pub(super) struct MacInput {
    click: Option<(MouseButtonKind, CGPoint, Instant, i64)>,
}

fn source() -> Option<CGEventSource> {
    CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok()
}

// Set 1 物理位置 → macOS ANSI 虚拟键码，修饰键区分左右。
fn virtualKey(key: ScancodeSpec) -> Option<u16> {
    if key.extended {
        return Some(match key.scan {
            0x1c => 76,
            0x1d => 62,
            0x35 => 75,
            0x38 => 61,
            0x45 => 71,
            0x47 => 115,
            0x48 => 126,
            0x49 => 116,
            0x4b => 123,
            0x4d => 124,
            0x4f => 119,
            0x50 => 125,
            0x51 => 121,
            0x52 => 114,
            0x53 => 117,
            0x5b => 55,
            0x5c => 54,
            _ => return None,
        });
    }
    let scan = key.scan;
    Some(match scan {
        0x01 => 53,
        0x02..=0x0d => [18, 19, 20, 21, 23, 22, 26, 28, 25, 29, 27, 24][(scan - 2) as usize],
        0x0e => 51,
        0x0f => 48,
        0x10..=0x1b => [12, 13, 14, 15, 17, 16, 32, 34, 31, 35, 33, 30][(scan - 0x10) as usize],
        0x1c => 36,
        0x1d => 59,
        0x1e..=0x29 => [0, 1, 2, 3, 5, 4, 38, 40, 37, 41, 39, 50][(scan - 0x1e) as usize],
        0x2a => 56,
        0x2b => 42,
        0x2c..=0x35 => [6, 7, 8, 9, 11, 45, 46, 43, 47, 44][(scan - 0x2c) as usize],
        0x36 => 60,
        0x37 => 67,
        0x38 => 58,
        0x39 => 49,
        0x3a => 57,
        0x3b..=0x44 => [122, 120, 99, 118, 96, 97, 98, 100, 101, 109][(scan - 0x3b) as usize],
        0x47..=0x53 => [89, 91, 92, 78, 86, 87, 88, 69, 83, 84, 85, 82, 65][(scan - 0x47) as usize],
        0x56 => 10,
        0x57 => 103,
        0x58 => 111,
        0x59 => 81,
        0x64..=0x6b => [105, 107, 113, 106, 64, 79, 80, 90][(scan - 0x64) as usize],
        _ => return None,
    })
}

impl InputInjector {
    fn post(&self, event: CGEvent) {
        let mut flags = Flags::empty();
        for key in self.pressedKeys.iter().copied().filter_map(virtualKey) {
            flags |= match key {
                54 | 55 => Flags::CGEventFlagCommand,
                56 | 60 => Flags::CGEventFlagShift,
                57 => Flags::CGEventFlagAlphaShift,
                58 | 61 => Flags::CGEventFlagAlternate,
                59 | 62 => Flags::CGEventFlagControl,
                _ => Flags::empty(),
            };
        }
        event.set_flags(flags);
        event.post(CGEventTapLocation::HID);
    }
    fn point(&self, x: f64, y: f64) -> CGPoint {
        let (x, y) = self.displayRect.position(x, y);
        CGPoint::new(x.into(), y.into())
    }
    pub(super) fn pointer(&self, x: f64, y: f64) {
        let Some(src) = source() else { return };
        let (kind, button) = if self.pressedButtons.contains(&MouseButtonKind::Left) {
            (Kind::LeftMouseDragged, CGMouseButton::Left)
        } else if self.pressedButtons.contains(&MouseButtonKind::Right) {
            (Kind::RightMouseDragged, CGMouseButton::Right)
        } else if self.pressedButtons.contains(&MouseButtonKind::Middle) {
            (Kind::OtherMouseDragged, CGMouseButton::Center)
        } else {
            (Kind::MouseMoved, CGMouseButton::Left)
        };
        if let Ok(event) = CGEvent::new_mouse_event(src, kind, self.point(x, y), button) {
            self.post(event);
        }
    }

    pub(super) fn button(
        &mut self,
        button: MouseButtonKind,
        pressed: bool,
        pos: Option<(f64, f64)>,
    ) {
        let point = if let Some((x, y)) = pos {
            self.point(x, y)
        } else {
            let Some(current) = source().and_then(|src| CGEvent::new(src).ok()) else {
                return;
            };
            current.location()
        };
        let Some(src) = source() else { return };
        let (down, up, which, number) = match button {
            MouseButtonKind::Left => (
                Kind::LeftMouseDown,
                Kind::LeftMouseUp,
                CGMouseButton::Left,
                0,
            ),
            MouseButtonKind::Right => (
                Kind::RightMouseDown,
                Kind::RightMouseUp,
                CGMouseButton::Right,
                1,
            ),
            _ => (
                Kind::OtherMouseDown,
                Kind::OtherMouseUp,
                CGMouseButton::Center,
                match button {
                    MouseButtonKind::Back => 3,
                    MouseButtonKind::Forward => 4,
                    _ => 2,
                },
            ),
        };
        if let Ok(event) =
            CGEvent::new_mouse_event(src, if pressed { down } else { up }, point, which)
        {
            if pressed {
                let count = self
                    .platform
                    .click
                    .filter(|(b, p, t, _)| {
                        *b == button
                            && t.elapsed().as_secs_f64() < NSEvent::doubleClickInterval()
                            && (p.x - point.x).hypot(p.y - point.y) < 8.0
                    })
                    .map_or(1, |c| c.3 + 1);
                self.platform.click = Some((button, point, Instant::now(), count));
            }
            event.set_integer_value_field(
                EventField::MOUSE_EVENT_CLICK_STATE,
                self.platform.click.map_or(1, |c| c.3),
            );
            event.set_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER, number);
            self.post(event);
        }
    }
    pub(super) fn scroll(&self, dx: i32, dy: i32, x: f64, y: f64) {
        self.pointer(x, y);
        if let Some(src) = source()
            && let Ok(event) = CGEvent::new_scroll_event(src, ScrollEventUnit::PIXEL, 2, dy, -dx, 0)
        {
            event.set_location(self.point(x, y));
            self.post(event);
        }
    }
    pub(super) fn key(&self, key: ScancodeSpec, pressed: bool) {
        if let (Some(src), Some(code)) = (source(), virtualKey(key))
            && let Ok(event) = CGEvent::new_keyboard_event(src, code, pressed)
        {
            // macOS 用 flagsChanged 表达左右 Command、Option、Control、Shift 和大写锁定。
            if (54..=62).contains(&code) {
                event.set_type(Kind::FlagsChanged);
            }
            self.post(event);
        }
    }
    pub(super) fn text(&self, text: &str) {
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if matches!(ch, '\r' | '\n' | '\t') {
                if ch == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                let scan = if ch == '\t' { 0x0f } else { 0x1c };
                let key = ScancodeSpec {
                    scan,
                    extended: false,
                };
                if !self.pressedKeys.contains(&key) {
                    self.key(key, true);
                    self.key(key, false);
                }
                continue;
            }
            let mut units = [0; 2];
            let value = ch.encode_utf16(&mut units);
            for pressed in [true, false] {
                if let Some(src) = source()
                    && let Ok(event) = CGEvent::new_keyboard_event(src, 0, pressed)
                {
                    event.set_string_from_utf16_unchecked(value);
                    self.post(event);
                }
            }
        }
    }
}
