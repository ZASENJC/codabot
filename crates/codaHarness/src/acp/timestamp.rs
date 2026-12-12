//! ACP 协议时间与历史日志时间统一转为毫秒。
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn nowMs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(super) fn parseTimestampValue(value: &Value) -> Option<u64> {
    if let Some(n) = value.as_u64() {
        return (n > 0).then(|| if n < 10_000_000_000 { n * 1000 } else { n });
    }
    if let Some(f) = value.as_f64()
        && f.is_finite()
        && f > 0.0
    {
        let n = f as u64;
        return Some(if n < 10_000_000_000 { n * 1000 } else { n });
    }
    let raw = value.as_str()?.trim();
    parseRfc3339Ms(raw)
}

pub(super) fn parseRfc3339Ms(raw: &str) -> Option<u64> {
    // 解析标准 YYYY-MM-DDTHH:MM:SS(.fff)?(Z|+HH:MM|-HH:MM)
    let bytes = raw.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let year: i64 = raw.get(0..4)?.parse().ok()?;
    let month: u32 = raw.get(5..7)?.parse().ok()?;
    let day: u32 = raw.get(8..10)?.parse().ok()?;
    let hour: u32 = raw.get(11..13)?.parse().ok()?;
    let minute: u32 = raw.get(14..16)?.parse().ok()?;
    let second: u32 = raw.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut pos = 19usize;
    let mut millis: i64 = 0;
    if bytes.get(pos) == Some(&b'.') {
        pos += 1;
        let fracStart = pos;
        while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
            pos += 1;
        }
        let frac = raw.get(fracStart..pos)?;
        if frac.is_empty() {
            return None;
        }
        let mut scale = 100i64;
        for b in frac.bytes().take(3) {
            millis += i64::from(b - b'0') * scale;
            scale /= 10;
        }
    }
    let tz = raw.get(pos..)?;
    let offsetSec: i64 = if tz == "Z" || tz == "z" {
        0
    } else if tz.len() == 6 && matches!(tz.as_bytes()[0], b'+' | b'-') && tz.as_bytes()[3] == b':' {
        let sign = if tz.as_bytes()[0] == b'-' { -1 } else { 1 };
        let tzH: i64 = tz.get(1..3)?.parse().ok()?;
        let tzM: i64 = tz.get(4..6)?.parse().ok()?;
        if tzH > 23 || tzM > 59 {
            return None;
        }
        sign * (tzH * 3600 + tzM * 60)
    } else {
        return None;
    };
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let secs = days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second)
        - offsetSec;
    u64::try_from(secs.checked_mul(1000)?.checked_add(millis)?).ok()
}

pub(super) fn extractUpdateTimestamp(update: &serde_json::Map<String, Value>) -> Option<u64> {
    update
        .get("timestamp")
        .and_then(parseTimestampValue)
        .or_else(|| update.get("createdAt").and_then(parseTimestampValue))
        .or_else(|| {
            update
                .get("_meta")
                .and_then(Value::as_object)
                .and_then(|meta| {
                    meta.get("timestamp")
                        .and_then(parseTimestampValue)
                        .or_else(|| meta.get("createdAt").and_then(parseTimestampValue))
                })
        })
}
