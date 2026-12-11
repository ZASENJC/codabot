#![allow(non_snake_case, non_upper_case_globals)]

use super::{DisplayRect, MouseButtonKind, ScancodeSpec};
use std::mem::size_of;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE,
    MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, SendInput, VIRTUAL_KEY,
};

const xButton1Data: u32 = 0x0001;
const xButton2Data: u32 = 0x0002;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

fn toVirtualScreenNormalized(rect: DisplayRect, normX: f64, normY: f64) -> (i32, i32) {
    let (vx, vy, vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
        )
    };
    let localX = normX.clamp(0.0, 1.0) * (rect.width.saturating_sub(1) as f64);
    let localY = normY.clamp(0.0, 1.0) * (rect.height.saturating_sub(1) as f64);
    let physX = f64::from(rect.left) + localX + 0.5;
    let physY = f64::from(rect.top) + localY + 0.5;

    let absX = (((physX - f64::from(vx)) * 65536.0) / f64::from(vw))
        .floor()
        .clamp(0.0, 65535.0) as i32;
    let absY = (((physY - f64::from(vy)) * 65536.0) / f64::from(vh))
        .floor()
        .clamp(0.0, 65535.0) as i32;
    (absX, absY)
}

fn makeMouseMoveInput(rect: DisplayRect, normX: f64, normY: f64) -> INPUT {
    let (dx, dy) = toVirtualScreenNormalized(rect, normX, normY);
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn mouseButtonFlags(button: MouseButtonKind, pressed: bool) -> (MOUSE_EVENT_FLAGS, u32) {
    match (button, pressed) {
        (MouseButtonKind::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
        (MouseButtonKind::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
        (MouseButtonKind::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
        (MouseButtonKind::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
        (MouseButtonKind::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
        (MouseButtonKind::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
        (MouseButtonKind::Back, true) => (MOUSEEVENTF_XDOWN, xButton1Data),
        (MouseButtonKind::Back, false) => (MOUSEEVENTF_XUP, xButton1Data),
        (MouseButtonKind::Forward, true) => (MOUSEEVENTF_XDOWN, xButton2Data),
        (MouseButtonKind::Forward, false) => (MOUSEEVENTF_XUP, xButton2Data),
    }
}

fn dispatchInputs(inputs: &[INPUT]) {
    if inputs.is_empty() {
        return;
    }
    unsafe {
        let _ = SendInput(inputs, size_of::<INPUT>() as i32);
    }
}

pub(crate) fn sendPointerMove(rect: DisplayRect, normX: f64, normY: f64) {
    let moveInput = makeMouseMoveInput(rect, normX, normY);
    dispatchInputs(&[moveInput]);
}

pub(crate) fn sendMouseButton(
    rect: DisplayRect,
    button: MouseButtonKind,
    pressed: bool,
    normX: f64,
    normY: f64,
) {
    // 始终先移到事件携带的绝对坐标再点击，避免 pointer 与 input 通道竞态导致点错位置。
    let moveInput = makeMouseMoveInput(rect, normX, normY);
    let (flags, mouseData) = mouseButtonFlags(button, pressed);
    let buttonInput = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    dispatchInputs(&[moveInput, buttonInput]);
}

pub(crate) fn sendMouseButtonUpInPlace(button: MouseButtonKind) {
    let (flags, mouseData) = mouseButtonFlags(button, false);
    let upInput = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    dispatchInputs(&[upInput]);
}

pub(crate) fn sendMouseWheel(
    rect: DisplayRect,
    stepX: i32,
    stepY: i32,
    normX: f64,
    normY: f64,
) {
    let mut batch = Vec::with_capacity(3);
    batch.push(makeMouseMoveInput(rect, normX, normY));
    if stepY != 0 {
        batch.push(INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: stepY as u32,
                    dwFlags: MOUSEEVENTF_WHEEL,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    if stepX != 0 {
        batch.push(INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: stepX as u32,
                    dwFlags: MOUSEEVENTF_HWHEEL,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    dispatchInputs(&batch);
}

pub(crate) fn sendScancodeKey(spec: ScancodeSpec, pressed: bool) {
    let mut flags: KEYBD_EVENT_FLAGS = KEYEVENTF_SCANCODE;
    if spec.extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !pressed {
        flags |= KEYEVENTF_KEYUP;
    }
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: spec.scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    dispatchInputs(&[input]);
}

pub(crate) fn sendUnicodeText(text: &str) {
    let mut batch = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        batch.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
        batch.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    dispatchInputs(&batch);
}
