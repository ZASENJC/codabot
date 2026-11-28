//! 按键与鼠标事件。
use super::super::invalid;
use coda_contracts::HostFailure;
use serde_json::{Value, json};

pub(super) fn modifierBit(key: &str) -> Option<u8> {
    match key {
        "Alt" => Some(1),
        "Control" => Some(2),
        "Meta" => Some(4),
        "Shift" => Some(8),
        _ => None,
    }
}

pub(super) fn modifierMask<'a>(held: impl IntoIterator<Item = &'a String>) -> u8 {
    held.into_iter()
        .filter_map(|key| modifierBit(key))
        .fold(0, |mask, bit| mask | bit)
}

/// ACT: 只覆盖常用功能键与单个可打印字符；需要小键盘等时按 US 键盘表补充。
fn definition(key: &str) -> Option<(String, String, u32, Option<String>)> {
    let named = |code: &str, virtualKey: u32, text: Option<&str>| {
        Some((
            key.to_owned(),
            code.to_owned(),
            virtualKey,
            text.map(str::to_owned),
        ))
    };
    match key {
        "Enter" => named("Enter", 13, Some("\r")),
        "Tab" => named("Tab", 9, None),
        "Escape" => named("Escape", 27, None),
        "Backspace" => named("Backspace", 8, None),
        "Delete" => named("Delete", 46, None),
        "Insert" => named("Insert", 45, None),
        "ArrowLeft" => named("ArrowLeft", 37, None),
        "ArrowUp" => named("ArrowUp", 38, None),
        "ArrowRight" => named("ArrowRight", 39, None),
        "ArrowDown" => named("ArrowDown", 40, None),
        "Home" => named("Home", 36, None),
        "End" => named("End", 35, None),
        "PageUp" => named("PageUp", 33, None),
        "PageDown" => named("PageDown", 34, None),
        "Shift" => named("ShiftLeft", 16, None),
        "Control" => named("ControlLeft", 17, None),
        "Alt" => named("AltLeft", 18, None),
        "Meta" => named("MetaLeft", 91, None),
        " " | "Space" => Some((" ".into(), "Space".into(), 32, Some(" ".into()))),
        _ => {
            if let Some(number) = key.strip_prefix('F').and_then(|n| n.parse::<u32>().ok())
                && (1..=12).contains(&number)
            {
                return named(key, 111 + number, None);
            }
            let mut characters = key.chars();
            let (character, None) = (characters.next()?, characters.next()) else {
                return None;
            };
            let upper = character.to_ascii_uppercase();
            let (code, virtualKey) = match upper {
                'A'..='Z' => (format!("Key{upper}"), upper as u32),
                '0'..='9' => (format!("Digit{upper}"), upper as u32),
                _ => (String::new(), 0),
            };
            Some((key.to_owned(), code, virtualKey, Some(key.to_owned())))
        }
    }
}

pub(super) fn keyEvent(key: &str, down: bool, modifiers: u8) -> Result<Value, HostFailure> {
    let (key, code, virtualKey, text) = definition(key).ok_or_else(|| {
        invalid("不支持此按键，请使用 Enter、Backspace、方向键或 Control+A 等组合")
    })?;
    // 带 Control/Meta/Alt 的组合不产生文字。
    let text = text.filter(|_| down && modifiers & 0b0111 == 0);
    let kind = match (down, &text) {
        (false, _) => "keyUp",
        (true, Some(_)) => "keyDown",
        (true, None) => "rawKeyDown",
    };
    let mut event = json!({
        "type": kind, "key": key, "code": code,
        "windowsVirtualKeyCode": virtualKey, "modifiers": modifiers,
    });
    if let Some(text) = text {
        event["text"] = json!(text);
    }
    Ok(event)
}

/// `Control+A` 一类的组合：返回修饰键与主键。
pub(super) fn combination(raw: &str) -> Result<(Vec<String>, String), HostFailure> {
    let alias = |key: &str| match key {
        "Ctrl" => "Control".to_owned(),
        "Cmd" | "Command" => "Meta".to_owned(),
        other => other.to_owned(),
    };
    let mut keys: Vec<String> = match raw {
        "+" => vec![raw.to_owned()],
        _ => raw.split('+').map(alias).collect(),
    };
    let last = keys
        .pop()
        .filter(|key| !key.is_empty())
        .filter(|_| keys.iter().all(|key| modifierBit(key).is_some()))
        .ok_or_else(|| invalid("按键格式无效，例如 Enter 或 Control+A"))?;
    Ok((keys, last))
}
