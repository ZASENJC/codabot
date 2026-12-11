//! 宿主机键鼠输入注入与防卡键状态跟踪。
#![allow(non_snake_case, non_upper_case_globals)]

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const maxTextInputChars: usize = 256;

/// 当前采集显示器在系统输入坐标系内的矩形区域。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayRect {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

#[cfg(not(windows))]
impl DisplayRect {
    fn position(self, x: f64, y: f64) -> (i32, i32) {
        (
            self.left + (x * f64::from(self.width.saturating_sub(1))).round() as i32,
            self.top + (y * f64::from(self.height.saturating_sub(1))).round() as i32,
        )
    }
}

impl Default for DisplayRect {
    fn default() -> Self {
        Self {
            left: 0,
            top: 0,
            width: 1920,
            height: 1080,
        }
    }
}

/// 鼠标按键枚举。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MouseButtonKind {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// 已映射的物理硬件扫描码条目（`extended` 表示必须设置 `KEYEVENTF_EXTENDEDKEY`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ScancodeSpec {
    pub scan: u16,
    pub extended: bool,
}

/// 宿主机桌面输入注入器，维护按下状态并在切回仅查看、失焦或析构时自动释放全部按键防止卡键。
pub struct InputInjector {
    #[cfg(target_os = "linux")]
    platform: Option<linux::XInput>,
    #[cfg(target_os = "linux")]
    portal: Option<crate::wayland::PortalInput>,
    #[cfg(target_os = "macos")]
    platform: macos::MacInput,
    displayRect: DisplayRect,
    pressedKeys: HashSet<ScancodeSpec>,
    pressedButtons: HashSet<MouseButtonKind>,
    wheelRemX: f64,
    wheelRemY: f64,
}

impl InputInjector {
    pub fn new(displayRect: DisplayRect) -> Self {
        Self {
            #[cfg(target_os = "linux")]
            platform: linux::XInput::open(),
            #[cfg(target_os = "linux")]
            portal: None,
            #[cfg(target_os = "macos")]
            platform: macos::MacInput::default(),
            displayRect,
            pressedKeys: HashSet::new(),
            pressedButtons: HashSet::new(),
            wheelRemX: 0.0,
            wheelRemY: 0.0,
        }
    }

    pub fn controlIssue(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        if crate::wayland::active() {
            // 探测只反映系统能力，首帧后必须服从本次会话实授的设备。
            return match &self.portal {
                Some(input) => (!input.allowed()).then(|| {
                    "Wayland 未提供本次共享所需的键盘、指针和坐标权限，当前仅可查看。".into()
                }),
                None => (!crate::wayland::probe().unwrap_or(false)).then(|| {
                    "当前 Wayland 门户仅支持查看，连接时需在宿主机授权窗口选择共享屏幕。".into()
                }),
            };
        }
        #[cfg(target_os = "linux")]
        if self.platform.is_none() {
            return Some("X11 未提供 XTEST 输入扩展，当前仅可查看。".into());
        }
        #[cfg(target_os = "macos")]
        if !macos::canControl() {
            return Some("当前仅可查看。请在宿主机的系统设置 → 隐私与安全性 → 辅助功能中允许 Coda Bot，再重新连接。".into());
        }
        None
    }

    pub fn setDisplayRect(&mut self, displayRect: DisplayRect) {
        self.displayRect = displayRect;
    }

    pub fn injectPointerMove(&mut self, x: f64, y: f64) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        #[cfg(windows)]
        windows::sendPointerMove(self.displayRect, x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        #[cfg(not(windows))]
        self.pointer(x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
    }

    pub fn injectMouseButton(&mut self, button: MouseButtonKind, pressed: bool, x: f64, y: f64) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        let cx = x.clamp(0.0, 1.0);
        let cy = y.clamp(0.0, 1.0);
        if pressed {
            self.pressedButtons.insert(button);
        } else {
            self.pressedButtons.remove(&button);
        }
        #[cfg(windows)]
        windows::sendMouseButton(self.displayRect, button, pressed, cx, cy);
        #[cfg(not(windows))]
        self.button(button, pressed, Some((cx, cy)));
    }

    pub fn injectWheel(&mut self, deltaX: f64, deltaY: f64, x: f64, y: f64) {
        if !deltaX.is_finite() || !deltaY.is_finite() || !x.is_finite() || !y.is_finite() {
            return;
        }
        let cx = x.clamp(0.0, 1.0);
        let cy = y.clamp(0.0, 1.0);

        // 浏览器像素滚轮约定（每格约 100 px -> Win32 WHEEL_DELTA = 120）；
        // 垂直滚动方向与 Win32 相反（deltaY > 0 为向下滚动，Win32 须传负值）。
        const browserPxPerWheelDetent: f64 = 100.0;
        let wheelUnits = if cfg!(target_os = "linux") {
            1.0
        } else if cfg!(target_os = "macos") {
            100.0
        } else {
            120.0
        };

        self.wheelRemY += (-deltaY.clamp(-2000.0, 2000.0) / browserPxPerWheelDetent) * wheelUnits;
        self.wheelRemX += (deltaX.clamp(-2000.0, 2000.0) / browserPxPerWheelDetent) * wheelUnits;

        let stepY = self.wheelRemY.trunc() as i32;
        self.wheelRemY -= f64::from(stepY);

        let stepX = self.wheelRemX.trunc() as i32;
        self.wheelRemX -= f64::from(stepX);

        if stepX != 0 || stepY != 0 {
            #[cfg(windows)]
            windows::sendMouseWheel(self.displayRect, stepX, stepY, cx, cy);
            #[cfg(not(windows))]
            self.scroll(stepX, stepY, cx, cy);
        }
    }

    pub fn injectKey(&mut self, code: &str, pressed: bool) {
        let Some(spec) = mapDomCodeToScancode(code) else {
            return;
        };
        let changed = if pressed {
            // 不对物理按下重复注入，长按重复交由查看端本机节奏或系统按键处理。
            self.pressedKeys.insert(spec)
        } else {
            self.pressedKeys.remove(&spec)
        };
        if !changed {
            return;
        }
        #[cfg(windows)]
        windows::sendScancodeKey(spec, pressed);
        #[cfg(not(windows))]
        self.key(spec, pressed);
    }

    pub fn injectText(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let truncated: String = text.chars().take(maxTextInputChars).collect();
        if truncated.is_empty() {
            return;
        }
        #[cfg(windows)]
        windows::sendUnicodeText(&truncated);
        #[cfg(not(windows))]
        self.text(&truncated);
    }

    pub fn releaseAll(&mut self) {
        self.wheelRemX = 0.0;
        self.wheelRemY = 0.0;

        if !self.pressedButtons.is_empty() {
            let buttons: Vec<MouseButtonKind> = self.pressedButtons.drain().collect();
            #[cfg(windows)]
            for button in buttons {
                windows::sendMouseButtonUpInPlace(button);
            }
            #[cfg(not(windows))]
            for button in buttons {
                self.button(button, false, None);
            }
        }

        if !self.pressedKeys.is_empty() {
            let keys: Vec<ScancodeSpec> = self.pressedKeys.drain().collect();
            #[cfg(windows)]
            for spec in keys {
                windows::sendScancodeKey(spec, false);
            }
            #[cfg(not(windows))]
            for spec in keys {
                self.key(spec, false);
            }
        }
    }
}

impl Drop for InputInjector {
    fn drop(&mut self) {
        self.releaseAll();
    }
}

fn mapDomCodeToScancode(code: &str) -> Option<ScancodeSpec> {
    let (scan, extended) = match code {
        "Escape" => (0x01, false),
        "Digit1" => (0x02, false),
        "Digit2" => (0x03, false),
        "Digit3" => (0x04, false),
        "Digit4" => (0x05, false),
        "Digit5" => (0x06, false),
        "Digit6" => (0x07, false),
        "Digit7" => (0x08, false),
        "Digit8" => (0x09, false),
        "Digit9" => (0x0A, false),
        "Digit0" => (0x0B, false),
        "Minus" => (0x0C, false),
        "Equal" => (0x0D, false),
        "Backspace" => (0x0E, false),
        "Tab" => (0x0F, false),
        "KeyQ" => (0x10, false),
        "KeyW" => (0x11, false),
        "KeyE" => (0x12, false),
        "KeyR" => (0x13, false),
        "KeyT" => (0x14, false),
        "KeyY" => (0x15, false),
        "KeyU" => (0x16, false),
        "KeyI" => (0x17, false),
        "KeyO" => (0x18, false),
        "KeyP" => (0x19, false),
        "BracketLeft" => (0x1A, false),
        "BracketRight" => (0x1B, false),
        "Enter" => (0x1C, false),
        "ControlLeft" => (0x1D, false),
        "KeyA" => (0x1E, false),
        "KeyS" => (0x1F, false),
        "KeyD" => (0x20, false),
        "KeyF" => (0x21, false),
        "KeyG" => (0x22, false),
        "KeyH" => (0x23, false),
        "KeyJ" => (0x24, false),
        "KeyK" => (0x25, false),
        "KeyL" => (0x26, false),
        "Semicolon" => (0x27, false),
        "Quote" => (0x28, false),
        "Backquote" => (0x29, false),
        "ShiftLeft" => (0x2A, false),
        "Backslash" => (0x2B, false),
        "KeyZ" => (0x2C, false),
        "KeyX" => (0x2D, false),
        "KeyC" => (0x2E, false),
        "KeyV" => (0x2F, false),
        "KeyB" => (0x30, false),
        "KeyN" => (0x31, false),
        "KeyM" => (0x32, false),
        "Comma" => (0x33, false),
        "Period" => (0x34, false),
        "Slash" => (0x35, false),
        "ShiftRight" => (0x36, false),
        "NumpadMultiply" => (0x37, false),
        "AltLeft" => (0x38, false),
        "Space" => (0x39, false),
        "CapsLock" => (0x3A, false),
        "F1" => (0x3B, false),
        "F2" => (0x3C, false),
        "F3" => (0x3D, false),
        "F4" => (0x3E, false),
        "F5" => (0x3F, false),
        "F6" => (0x40, false),
        "F7" => (0x41, false),
        "F8" => (0x42, false),
        "F9" => (0x43, false),
        "F10" => (0x44, false),
        "ScrollLock" => (0x46, false),
        "Numpad7" => (0x47, false),
        "Numpad8" => (0x48, false),
        "Numpad9" => (0x49, false),
        "NumpadSubtract" => (0x4A, false),
        "Numpad4" => (0x4B, false),
        "Numpad5" => (0x4C, false),
        "Numpad6" => (0x4D, false),
        "NumpadAdd" => (0x4E, false),
        "Numpad1" => (0x4F, false),
        "Numpad2" => (0x50, false),
        "Numpad3" => (0x51, false),
        "Numpad0" => (0x52, false),
        "NumpadDecimal" => (0x53, false),
        "IntlBackslash" => (0x56, false),
        "F11" => (0x57, false),
        "F12" => (0x58, false),
        "NumpadEqual" => (0x59, false),
        "F13" => (0x64, false),
        "F14" => (0x65, false),
        "F15" => (0x66, false),
        "F16" => (0x67, false),
        "F17" => (0x68, false),
        "F18" => (0x69, false),
        "F19" => (0x6A, false),
        "F20" => (0x6B, false),
        "F21" => (0x6C, false),
        "F22" => (0x6D, false),
        "F23" => (0x6E, false),
        "F24" => (0x76, false),
        // 扩展键（必须附带 KEYEVENTF_EXTENDEDKEY，否则会被系统当成小键盘按键）
        "NumpadEnter" => (0x1C, true),
        "ControlRight" => (0x1D, true),
        "NumpadDivide" => (0x35, true),
        "PrintScreen" => (0x37, true),
        "AltRight" => (0x38, true),
        "NumLock" => (0x45, true),
        "Home" => (0x47, true),
        "ArrowUp" => (0x48, true),
        "PageUp" => (0x49, true),
        "ArrowLeft" => (0x4B, true),
        "ArrowRight" => (0x4D, true),
        "End" => (0x4F, true),
        "ArrowDown" => (0x50, true),
        "PageDown" => (0x51, true),
        "Insert" => (0x52, true),
        "Delete" => (0x53, true),
        "MetaLeft" | "OSLeft" => (0x5B, true),
        "MetaRight" | "OSRight" => (0x5C, true),
        "ContextMenu" => (0x5D, true),
        "BrowserBack" => (0x6A, true),
        "BrowserForward" => (0x69, true),
        _ => return None,
    };
    Some(ScancodeSpec { scan, extended })
}
