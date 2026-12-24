//! 路径与文件名校验（设计 §6.7、§6.8）：拒绝穿越、非法名与 Windows 保留名，并识别大小写、Unicode 形式碰撞。

use super::super::syncApi::SyncConflictReason;
use std::collections::HashMap;
use unicode_normalization::UnicodeNormalization;

/// 相对路径总长上限（字节）。
const pathMax: usize = 4096;
const componentMax: usize = 255;

const windowsReserved: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8",
    "LPT9",
];

/// 同步相对路径的结构校验：非空、不绝对、无 `..` / `.` / 空段 / NUL / 控制字符，与平台无关。
pub(crate) fn validRelPath(rel: &str) -> bool {
    if rel.is_empty() || rel.len() > pathMax || rel.starts_with('/') || rel.contains('\\') && cfg!(windows) {
        return false;
    }
    rel.split('/').all(|part| !part.is_empty() && part != "." && part != ".." && part.len() <= componentMax && !part.chars().any(|c| c.is_control()))
}

/// Windows 不允许的文件名：保留设备名（含扩展名形式）、非法字符、末尾的点或空格。
pub(crate) fn windowsInvalidName(part: &str) -> bool {
    if part.chars().any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\\') || (c as u32) < 0x20) {
        return true;
    }
    if part.ends_with('.') || part.ends_with(' ') {
        return true;
    }
    let stem = part.split('.').next().unwrap_or("").trim_end_matches(' ').to_ascii_uppercase();
    windowsReserved.contains(&stem.as_str())
}

/// 本机系统不允许落地的相对路径（`cfg!(windows)` 时按 Windows 规则）。
pub(crate) fn localInvalid(rel: &str, windows: bool) -> bool {
    !validRelPath(rel) || (windows && rel.split('/').any(windowsInvalidName))
}

pub(crate) fn caseKey(rel: &str, caseInsensitive: bool) -> String {
    let nfc: String = rel.nfc().collect();
    if caseInsensitive { nfc.to_lowercase() } else { nfc }
}

/// 在一批路径内找出碰撞：Unicode NFC 相同但字节不同 → `UnicodeCollision`；
/// 大小写不敏感时仅大小写不同 → `CaseCollision`。返回的每条路径都是参与碰撞的成员（不自动改名）。
pub(crate) fn findCollisions<'a>(paths: impl Iterator<Item = &'a str>, caseInsensitive: bool) -> HashMap<String, SyncConflictReason> {
    let mut groups: HashMap<String, Vec<&str>> = HashMap::new();
    for rel in paths {
        groups.entry(caseKey(rel, caseInsensitive)).or_default().push(rel);
    }
    let mut out = HashMap::new();
    for members in groups.into_values().filter(|m| m.len() > 1) {
        let nfcSame = members.iter().map(|m| m.nfc().collect::<String>()).collect::<std::collections::HashSet<_>>().len() == 1;
        let reason = if nfcSame && members.iter().any(|m| m.nfc().collect::<String>() != *m) { SyncConflictReason::UnicodeCollision } else { SyncConflictReason::CaseCollision };
        for member in members {
            out.insert(member.to_owned(), reason);
        }
    }
    out
}

/// 单个路径是否与已存在的同目录条目碰撞（大小写或 Unicode 形式）；`siblings` 为该目录现有的文件名。
pub(crate) fn collidesWith(name: &str, siblings: &[String], caseInsensitive: bool) -> Option<SyncConflictReason> {
    let key = caseKey(name, caseInsensitive);
    siblings.iter().filter(|s| s.as_str() != name).find(|s| caseKey(s, caseInsensitive) == key).map(|s| {
        let nfcA: String = s.nfc().collect();
        let nfcB: String = name.nfc().collect();
        if nfcA == nfcB && s.as_str() != name { SyncConflictReason::UnicodeCollision } else { SyncConflictReason::CaseCollision }
    })
}

/// 符号链接目标须为同步根内的相对路径：非绝对、逐段解析后不越过根。
pub(crate) fn linkTargetInside(rel: &str, target: &str) -> bool {
    if target.is_empty() || target.starts_with('/') || target.contains('\\') || target.contains('\0') {
        return false;
    }
    let mut depth = rel.split('/').count() as i64 - 1;
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => depth -= 1,
            _ => depth += 1,
        }
        if depth < 0 {
            return false;
        }
    }
    true
}
