//! Bot 存储目录标识。没有 UUID 后缀的旧会话继续使用同一组确定性哈希。
#![allow(non_snake_case)]
use uuid::Uuid;

pub(crate) fn storeId(file: &str) -> String {
    if let Some(stem) = file.strip_suffix(".jsonl")
        && let Some(s) = stem.get(stem.len().saturating_sub(36)..)
        && s.len() == 36
        && let Ok(id) = Uuid::parse_str(s)
    {
        return format!("cd-{id}");
    }
    let hex: String = (0..4)
        .map(|seed| {
            format!(
                "{:08x}",
                file.chars()
                    .fold(0x811c9dc5u32 ^ seed, |h, c| (h ^ c as u32)
                        .wrapping_mul(0x01000193))
            )
        })
        .collect();
    format!(
        "cd-{}-{}-4{}-8{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..]
    )
}

pub(crate) fn isBotStoreId(segment: &str) -> bool {
    let Some(rest) = segment.strip_prefix("cd-") else {
        return false;
    };
    rest.len() == 36 && Uuid::parse_str(rest).is_ok()
}
