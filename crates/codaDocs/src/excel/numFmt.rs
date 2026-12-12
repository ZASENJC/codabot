//! Excel 数字格式化器（`docs/codaDocsExcelDesign.md` `CDE-D9`）。
//!
//! 支持：
//! - 全部 ECMA-376 内置格式 ID（0..=49 及中文本地化 ID 55..=58）；
//! - 四段条件格式（正数；负数；零；文本）及 `[>=N]` / `[<N]` 等条件括号；
//! - 千分位、小数位、百分比、科学计数、货币、分数、`@` 文本占位、颜色提示（`[Red]` 等）；
//! - 1900（含 1900-02-29 Lotus 兼容闰日）与 1904 日期系统；
//! - 中文本地化：`[DBNum1]`（中文小写）、`[DBNum2]`（中文财务大写）、`[DBNum3]`（全角数字）、
//!   区域代码 `[$-804]`、中文星期 `aaa`（一..日）/ `aaaa`（星期一..星期日）。

use super::grid::CellValue;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedCell {
    pub text: String,
    pub colorRgb: Option<String>,
}

/// ECMA-376 内置数字格式 ID 映射表。
pub fn builtinNumFmtCode(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 => "$#,##0;($#,##0)",
        6 => "$#,##0;[Red]($#,##0)",
        7 => "$#,##0.00;($#,##0.00)",
        8 => "$#,##0.00;[Red]($#,##0.00)",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 => "yyyy-mm-dd",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "yyyy-mm-dd h:mm",
        27 | 31 => "yyyy\"年\"m\"月\"d\"日\"",
        28 | 29 => "m\"月\"d\"日\"",
        30 => "m/d/yy",
        32 => "h\"时\"mm\"分\"",
        33 => "h\"时\"mm\"分\"ss\"秒\"",
        34 => "上午/下午h\"时\"mm\"分\"",
        35 => "上午/下午h\"时\"mm\"分\"ss\"秒\"",
        37 => "#,##0;(#,##0)",
        38 => "#,##0;[Red](#,##0)",
        39 => "#,##0.00;(#,##0.00)",
        40 => "#,##0.00;[Red](#,##0.00)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mmss.0",
        48 => "##0.0E+0",
        49 => "@",
        55 => "上午/下午h\"时\"mm\"分\"",
        56 => "上午/下午h\"时\"mm\"分\"ss\"秒\"",
        57 => "yyyy\"年\"m\"月\"",
        58 => "m\"月\"d\"日\"",
        _ => return None,
    })
}

/// 格式化任意 `CellValue`（供视口下发、搜索与 `TEXT()` 公式函数复用）。
pub fn formatCellValue(value: &CellValue, formatCode: &str, date1904: bool) -> FormattedCell {
    match value {
        CellValue::Empty => FormattedCell {
            text: String::new(),
            colorRgb: None,
        },
        CellValue::Bool(b) => FormattedCell {
            text: if *b { "TRUE" } else { "FALSE" }.to_owned(),
            colorRgb: None,
        },
        CellValue::Error(e) => FormattedCell {
            text: e.asStr().to_owned(),
            colorRgb: None,
        },
        CellValue::Text(s) => formatTextSection(s, formatCode),
        CellValue::Number(n) => formatNumberValue(*n, formatCode, date1904),
    }
}

fn formatTextSection(text: &str, formatCode: &str) -> FormattedCell {
    let sections = splitFormatSections(formatCode);
    if sections.len() >= 4 {
        let sec = sections[3];
        let (clean, meta) = extractSectionMeta(sec);
        let rendered = if clean.contains('@') {
            replaceAtUnquoted(&clean, text)
        } else {
            stripFormatDecorations(&clean)
        };
        return FormattedCell {
            text: rendered,
            colorRgb: meta.colorRgb,
        };
    }
    if sections.len() == 1 && sections[0].contains('@') {
        let (clean, meta) = extractSectionMeta(sections[0]);
        return FormattedCell {
            text: replaceAtUnquoted(&clean, text),
            colorRgb: meta.colorRgb,
        };
    }
    FormattedCell {
        text: text.to_owned(),
        colorRgb: None,
    }
}

fn formatNumberValue(num: f64, formatCode: &str, date1904: bool) -> FormattedCell {
    if !num.is_finite() {
        return FormattedCell {
            text: "#NUM!".to_owned(),
            colorRgb: None,
        };
    }
    let code = formatCode.trim();
    if code.is_empty() || code.eq_ignore_ascii_case("general") {
        return FormattedCell {
            text: formatGeneralNumber(num),
            colorRgb: None,
        };
    }

    let sections = splitFormatSections(code);
    let (chosenSection, implicitNegSign) = selectNumericSection(&sections, num);
    let (clean, meta) = extractSectionMeta(chosenSection);

    if clean.trim().eq_ignore_ascii_case("general") || clean.trim().is_empty() {
        let mut s = formatGeneralNumber(if implicitNegSign { num.abs() } else { num });
        if let Some(db) = meta.dbNum {
            s = applyDbNum(&s, db);
        }
        return FormattedCell {
            text: s,
            colorRgb: meta.colorRgb,
        };
    }

    if isDateTimeFormat(&clean) {
        let mut rendered = formatDateTimeSerial(num, &clean, date1904, meta.isZhLocale);
        if let Some(db) = meta.dbNum {
            rendered = applyDbNum(&rendered, db);
        }
        return FormattedCell {
            text: rendered,
            colorRgb: meta.colorRgb,
        };
    }

    let effVal = if implicitNegSign { num.abs() } else { num };
    let mut rendered = formatNumericSection(effVal, &clean, meta.currencyPrefix.as_deref());
    if let Some(db) = meta.dbNum {
        rendered = applyDbNum(&rendered, db);
    }
    FormattedCell {
        text: rendered,
        colorRgb: meta.colorRgb,
    }
}

/// 按 Excel `General` 规则格式化浮点数（有效数字截尾、超大超小转科学计数）。
pub fn formatGeneralNumber(val: f64) -> String {
    if val == 0.0 {
        return "0".to_owned();
    }
    let abs = val.abs();
    if !(1e-4..1e11).contains(&abs) {
        let s = format!("{val:.5E}");
        return normalizeExpFormat(&s);
    }
    // 消除 IEEE-754 尾差（如 0.1 + 0.2 = 0.30000000000000004）
    let s = format!("{val:.10}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn normalizeExpFormat(raw: &str) -> String {
    if let Some((mantissa, exp)) = raw.split_once('E') {
        let m = mantissa.trim_end_matches('0').trim_end_matches('.');
        let expNum: i32 = exp.parse().unwrap_or(0);
        if expNum >= 0 {
            format!("{m}E+{expNum:02}")
        } else {
            format!("{m}E-{:02}", expNum.abs())
        }
    } else {
        raw.to_owned()
    }
}

#[derive(Debug, Default)]
struct SectionMeta {
    colorRgb: Option<String>,
    dbNum: Option<u8>,
    isZhLocale: bool,
    currencyPrefix: Option<String>,
    condition: Option<(CondOp, f64)>,
}

#[derive(Debug, Clone, Copy)]
enum CondOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl CondOp {
    fn eval(self, val: f64, rhs: f64) -> bool {
        match self {
            Self::Eq => (val - rhs).abs() < 1e-12,
            Self::Ne => (val - rhs).abs() >= 1e-12,
            Self::Lt => val < rhs,
            Self::Le => val <= rhs,
            Self::Gt => val > rhs,
            Self::Ge => val >= rhs,
        }
    }
}

fn splitFormatSections(code: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = code.as_bytes();
    let mut start = 0usize;
    let mut inQuotes = false;
    let mut inBrackets = false;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 1;
                if i < bytes.len() {
                    let chLen = code[i..].chars().next().map_or(1, char::len_utf8);
                    i += chLen;
                }
            }
            b'"' => {
                inQuotes = !inQuotes;
                i += 1;
            }
            b'[' if !inQuotes => {
                inBrackets = true;
                i += 1;
            }
            b']' if !inQuotes => {
                inBrackets = false;
                i += 1;
            }
            b';' if !inQuotes && !inBrackets => {
                out.push(&code[start..i]);
                start = i + 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    out.push(&code[start..]);
    out
}

fn selectNumericSection<'a>(sections: &[&'a str], val: f64) -> (&'a str, bool) {
    // 若带显式条件括号 `[>=100]`，按前两段条件优先匹配
    let mut hasCond = false;
    for (idx, &sec) in sections.iter().take(3).enumerate() {
        let (_, meta) = extractSectionMeta(sec);
        if let Some((op, rhs)) = meta.condition {
            hasCond = true;
            if op.eval(val, rhs) {
                return (sec, idx == 1 && val < 0.0);
            }
        }
    }
    if hasCond {
        return (sections.last().copied().unwrap_or("General"), false);
    }

    match sections.len() {
        0 => ("General", false),
        1 => (sections[0], false),
        2 => {
            if val < 0.0 {
                (sections[1], true)
            } else {
                (sections[0], false)
            }
        }
        _ => {
            if val > 0.0 {
                (sections[0], false)
            } else if val < 0.0 {
                (sections[1], true)
            } else {
                (sections[2], false)
            }
        }
    }
}

fn extractSectionMeta(sec: &str) -> (String, SectionMeta) {
    let mut meta = SectionMeta::default();
    let mut out = String::with_capacity(sec.len());
    let chars: Vec<char> = sec.chars().collect();
    let mut i = 0usize;
    let mut inQuotes = false;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            out.push(ch);
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if ch == '"' {
            inQuotes = !inQuotes;
            out.push(ch);
            i += 1;
            continue;
        }
        if ch == '['
            && !inQuotes
            && let Some(relEnd) = chars[i + 1..].iter().position(|&c| c == ']')
        {
            let inner: String = chars[i + 1..i + 1 + relEnd].iter().collect();
            let lower = inner.to_ascii_lowercase();
            if lower == "h" || lower == "hh" || lower == "m" || lower == "mm" || lower == "s" || lower == "ss" {
                // 保留累计时长标记 `[h]` / `[m]` / `[s]`
                out.push('[');
                out.push_str(&inner);
                out.push(']');
            } else if lower == "dbnum1" {
                meta.dbNum = Some(1);
            } else if lower == "dbnum2" {
                meta.dbNum = Some(2);
            } else if lower == "dbnum3" {
                meta.dbNum = Some(3);
            } else if let Some(rest) = inner.strip_prefix('$') {
                // 货币与区域码：如 `[$¥-804]` 或 `[$-804]`
                let (curr, locale) = rest.split_once('-').unwrap_or((rest, ""));
                if !curr.is_empty() {
                    meta.currencyPrefix = Some(curr.to_owned());
                    out.push('"');
                    out.push_str(curr);
                    out.push('"');
                }
                let locUpper = locale.to_ascii_uppercase();
                if locUpper.ends_with("804") || locUpper.ends_with("404") || locUpper.ends_with("0804") {
                    meta.isZhLocale = true;
                }
            } else if let Some(rgb) = namedColorRgb(&lower) {
                meta.colorRgb = Some(rgb.to_owned());
            } else if let Some(cond) = parseConditionBracket(&inner) {
                meta.condition = Some(cond);
            }
            i += relEnd + 2;
            continue;
        }
        out.push(ch);
        i += 1;
    }

    (out, meta)
}

fn namedColorRgb(name: &str) -> Option<&'static str> {
    Some(match name {
        "red" => "#DC2626",
        "green" => "#16A34A",
        "blue" => "#2563EB",
        "black" => "#111827",
        "white" => "#FFFFFF",
        "yellow" => "#CA8A04",
        "cyan" => "#0891B2",
        "magenta" => "#C026D3",
        _ => return None,
    })
}

fn parseConditionBracket(inner: &str) -> Option<(CondOp, f64)> {
    let s = inner.trim();
    let (op, rest) = if let Some(r) = s.strip_prefix(">=") {
        (CondOp::Ge, r)
    } else if let Some(r) = s.strip_prefix("<=") {
        (CondOp::Le, r)
    } else if let Some(r) = s.strip_prefix("<>") {
        (CondOp::Ne, r)
    } else if let Some(r) = s.strip_prefix('>') {
        (CondOp::Gt, r)
    } else if let Some(r) = s.strip_prefix('<') {
        (CondOp::Lt, r)
    } else {
        let r = s.strip_prefix('=')?;
        (CondOp::Eq, r)
    };
    let num: f64 = rest.trim().parse().ok()?;
    Some((op, num))
}

fn replaceAtUnquoted(code: &str, text: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = code.chars().collect();
    let mut i = 0;
    let mut inQuotes = false;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if ch == '"' {
            inQuotes = !inQuotes;
            i += 1;
            continue;
        }
        if !inQuotes && ch == '@' {
            out.push_str(text);
        } else if !inQuotes && (ch == '_' || ch == '*') {
            i += 2;
            continue;
        } else {
            out.push(ch);
        }
        i += 1;
    }
    out
}

fn stripFormatDecorations(code: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = code.chars().collect();
    let mut i = 0;
    let mut inQuotes = false;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if ch == '"' {
            inQuotes = !inQuotes;
            i += 1;
            continue;
        }
        if !inQuotes && (ch == '_' || ch == '*') {
            i += 2;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// 判断格式串是否为日期/时间格式。
pub fn isDateTimeFormat(clean: &str) -> bool {
    let chars: Vec<char> = clean.chars().collect();
    let mut i = 0;
    let mut inQuotes = false;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' {
            i += 2;
            continue;
        }
        if ch == '"' {
            inQuotes = !inQuotes;
            i += 1;
            continue;
        }
        if !inQuotes {
            let low = ch.to_ascii_lowercase();
            if matches!(low, 'y' | 'm' | 'd' | 'h' | 's') {
                return true;
            }
            if low == 'a'
                && i + 2 < chars.len()
                && chars[i + 1].eq_ignore_ascii_case(&'a')
                && chars[i + 2].eq_ignore_ascii_case(&'a')
            {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Excel 序列号转日期时间部件：`(year, month, day, hour, minute, second, weekday0Sun)`。
///
/// 1900 日期系统严格兼容 Lotus 1-2-3 闰日（序列号 60 = 1900-02-29）；
/// 1904 日期系统以 1904-01-01 为 0。
pub fn serialToDateParts(serial: f64, date1904: bool) -> (i32, u32, u32, u32, u32, u32, u32) {
    let totalDays = serial.floor() as i64;
    let frac = (serial - serial.floor()).clamp(0.0, 1.0);
    let totalSecs = (frac * 86_400.0).round() as u32;
    let (extraDay, secsInDay) = if totalSecs >= 86_400 {
        (1i64, totalSecs - 86_400)
    } else {
        (0i64, totalSecs)
    };
    let dayIdx = totalDays + extraDay;
    let hour = secsInDay / 3600;
    let minute = (secsInDay % 3600) / 60;
    let second = secsInDay % 60;

    if !date1904 && dayIdx == 60 {
        // Excel 1900 兼容伪闰日 1900-02-29（星期三）
        return (1900, 2, 29, hour, minute, second, 3);
    }

    // Howard Hinnant civil_from_days 基准为 1970-01-01 (unix day 0)
    // 1900-01-01 距离 1970-01-01 为 -25567 天；
    // Excel 1900 序列号 1 = 1900-01-01，且因 60 是伪闰日，>60 须减 1，故 unixDays = dayIdx - 25569（dayIdx > 60）或 dayIdx - 25568（dayIdx < 60）
    let unixDays = if date1904 {
        // 1904-01-01 距离 1970-01-01 为 -24107 天（1904 年 serial 0 = 1904-01-01）
        dayIdx - 24_107
    } else if dayIdx > 60 {
        dayIdx - 25_569
    } else {
        dayIdx - 25_568
    };

    let (y, m, d) = civilFromUnixDays(unixDays);
    // 1970-01-01 是星期四 (4)
    let weekday = ((unixDays + 4).rem_euclid(7)) as u32;
    (y, m, d, hour, minute, second, weekday)
}

/// 公历 `(year, month, day)` 转 Excel 序列号。
pub fn ymdToSerial(year: i32, month: u32, day: u32, date1904: bool) -> Option<f64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if !date1904 && year == 1900 && month == 2 && day == 29 {
        return Some(60.0);
    }
    let unixDays = unixDaysFromCivil(year, month, day);
    let serial = if date1904 {
        unixDays + 24_107
    } else {
        let s = unixDays + 25_569;
        if s <= 60 { s - 1 } else { s }
    };
    Some(serial as f64)
}

fn civilFromUnixDays(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year as i32, m as u32, d as u32)
}

pub fn unixDaysFromCivil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn formatDateTimeSerial(serial: f64, clean: &str, date1904: bool, isZhLocale: bool) -> String {
    if serial < 0.0 {
        return "########".to_owned();
    }
    let (year, month, day, hour, minute, second, weekday) = serialToDateParts(serial, date1904);
    let hasAmPm = clean.to_ascii_lowercase().contains("am/pm") || clean.contains("上午/下午");
    let displayHour12 = match hour % 12 {
        0 => 12,
        h => h,
    };

    const enMonthsShort: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const enMonthsFull: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September",
        "October", "November", "December",
    ];
    const enDaysShort: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const enDaysFull: [&str; 7] = [
        "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
    ];
    const zhDaysShort: [&str; 7] = ["日", "一", "二", "三", "四", "五", "六"];
    const zhDaysFull: [&str; 7] = [
        "星期日", "星期一", "星期二", "星期三", "星期四", "星期五", "星期六",
    ];

    let chars: Vec<char> = clean.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut inQuotes = false;
    let mut prevWasHour = false;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if ch == '"' {
            inQuotes = !inQuotes;
            i += 1;
            continue;
        }
        if inQuotes {
            out.push(ch);
            i += 1;
            continue;
        }
        if ch == '_' || ch == '*' {
            i += 2;
            continue;
        }

        // 处理累计时长 `[h]` / `[m]` / `[s]`
        if ch == '['
            && let Some(relEnd) = chars[i + 1..].iter().position(|&c| c == ']')
        {
            let inner: String = chars[i + 1..i + 1 + relEnd].iter().collect();
            let low = inner.to_ascii_lowercase();
            if low == "h" || low == "hh" {
                let totalH = (serial * 24.0).floor() as i64;
                if low.len() == 2 {
                    out.push_str(&format!("{totalH:02}"));
                } else {
                    out.push_str(&totalH.to_string());
                }
                prevWasHour = true;
            } else if low == "m" || low == "mm" {
                let totalM = (serial * 1440.0).floor() as i64;
                if low.len() == 2 {
                    out.push_str(&format!("{totalM:02}"));
                } else {
                    out.push_str(&totalM.to_string());
                }
                prevWasHour = false;
            } else if low == "s" || low == "ss" {
                let totalS = (serial * 86_400.0).round() as i64;
                if low.len() == 2 {
                    out.push_str(&format!("{totalS:02}"));
                } else {
                    out.push_str(&totalS.to_string());
                }
                prevWasHour = false;
            }
            i += relEnd + 2;
            continue;
        }

        // 上午/下午
        let remaining: String = chars[i..].iter().collect();
        if remaining.starts_with("上午/下午") {
            out.push_str(if hour < 12 { "上午" } else { "下午" });
            i += 5;
            continue;
        }
        if remaining
            .as_bytes()
            .get(..5)
            .is_some_and(|b| b.eq_ignore_ascii_case(b"am/pm"))
        {
            out.push_str(if hour < 12 { "AM" } else { "PM" });
            i += 5;
            continue;
        }

        let low = ch.to_ascii_lowercase();
        if matches!(low, 'y' | 'm' | 'd' | 'h' | 's' | 'a') {
            let mut count = 1usize;
            while i + count < chars.len() && chars[i + count].to_ascii_lowercase() == low {
                count += 1;
            }
            match low {
                'y' => {
                    if count >= 4 {
                        out.push_str(&format!("{year:04}"));
                    } else {
                        out.push_str(&format!("{:02}", year.rem_euclid(100)));
                    }
                    prevWasHour = false;
                }
                'm' => {
                    // 紧跟小时或在秒之前解释为分钟，否则为月份
                    let nextIsSec = lookaheadNextDateToken(&chars, i + count) == Some('s');
                    if prevWasHour || nextIsSec {
                        if count >= 2 {
                            out.push_str(&format!("{minute:02}"));
                        } else {
                            out.push_str(&minute.to_string());
                        }
                        prevWasHour = false;
                    } else {
                        match count {
                            1 => out.push_str(&month.to_string()),
                            2 => out.push_str(&format!("{month:02}")),
                            3 => {
                                if isZhLocale {
                                    out.push_str(&format!("{month}月"));
                                } else {
                                    out.push_str(enMonthsShort[(month as usize - 1).min(11)]);
                                }
                            }
                            _ => {
                                if isZhLocale {
                                    out.push_str(&format!("{month}月"));
                                } else {
                                    out.push_str(enMonthsFull[(month as usize - 1).min(11)]);
                                }
                            }
                        }
                    }
                }
                'd' => {
                    match count {
                        1 => out.push_str(&day.to_string()),
                        2 => out.push_str(&format!("{day:02}")),
                        3 => out.push_str(if isZhLocale {
                            zhDaysShort[weekday as usize % 7]
                        } else {
                            enDaysShort[weekday as usize % 7]
                        }),
                        _ => out.push_str(if isZhLocale {
                            zhDaysFull[weekday as usize % 7]
                        } else {
                            enDaysFull[weekday as usize % 7]
                        }),
                    }
                    prevWasHour = false;
                }
                'a' => {
                    if count == 3 {
                        out.push_str(zhDaysShort[weekday as usize % 7]);
                    } else if count >= 4 {
                        out.push_str(zhDaysFull[weekday as usize % 7]);
                    } else {
                        for k in 0..count {
                            out.push(chars[i + k]);
                        }
                    }
                    prevWasHour = false;
                }
                'h' => {
                    let h = if hasAmPm { displayHour12 } else { hour };
                    if count >= 2 {
                        out.push_str(&format!("{h:02}"));
                    } else {
                        out.push_str(&h.to_string());
                    }
                    prevWasHour = true;
                }
                's' => {
                    if count >= 2 {
                        out.push_str(&format!("{second:02}"));
                    } else {
                        out.push_str(&second.to_string());
                    }
                    prevWasHour = false;
                }
                _ => {}
            }
            i += count;
            continue;
        }

        out.push(ch);
        i += 1;
    }

    out
}

fn lookaheadNextDateToken(chars: &[char], mut i: usize) -> Option<char> {
    let mut inQuotes = false;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '"' {
            inQuotes = !inQuotes;
            i += 1;
            continue;
        }
        if !inQuotes {
            let low = ch.to_ascii_lowercase();
            if matches!(low, 'y' | 'm' | 'd' | 'h' | 's') {
                return Some(low);
            }
        }
        i += 1;
    }
    None
}

fn formatNumericSection(mut val: f64, clean: &str, _currencyPrefix: Option<&str>) -> String {
    // 抽取前缀字面量、核心数字占位、后缀字面量
    let isPercent = hasUnquotedChar(clean, '%');
    if isPercent {
        val *= 100.0;
    }

    // 检查科学计数格式（如 0.00E+00）
    if hasUnquotedSci(clean) {
        let decPlaces = countFractionPlaceholders(clean);
        let formatted = format!("{val:.decPlaces$E}");
        return normalizeExpFormat(&formatted);
    }

    // 检查分数格式（如 `# ?/?`）
    if hasUnquotedChar(clean, '/') && hasUnquotedChar(clean, '?') {
        return formatFraction(val);
    }

    let (prefix, core, suffix) = splitPrefixCoreSuffix(clean);

    // 检查尾部缩放逗号（如 `#,##0,` 表示千位缩略）
    let mut trailingCommas = 0usize;
    let coreTrimmed = core.trim_end_matches(|c| {
        if c == ',' {
            trailingCommas += 1;
            true
        } else {
            false
        }
    });
    if trailingCommas > 0 {
        val /= 1000_f64.powi(trailingCommas as i32);
    }

    let useGrouping = coreTrimmed.contains(',');
    let (intPartFmt, fracPartFmt) = coreTrimmed.split_once('.').unwrap_or((coreTrimmed, ""));
    let minIntDigits = intPartFmt.chars().filter(|&c| c == '0').count().max(usize::from(fracPartFmt.is_empty()));
    let maxFracDigits = fracPartFmt
        .chars()
        .filter(|&c| matches!(c, '0' | '#' | '?'))
        .count();
    let minFracDigits = fracPartFmt.chars().filter(|&c| c == '0').count();

    let isNeg = val < 0.0;
    let absVal = val.abs();
    let rounded = format!("{absVal:.maxFracDigits$}");
    let (rawInt, rawFrac) = rounded.split_once('.').unwrap_or((rounded.as_str(), ""));

    let mut intStr = rawInt.to_owned();
    if intStr == "0" && minIntDigits == 0 && !rawFrac.is_empty() {
        intStr.clear();
    } else if intStr.len() < minIntDigits {
        intStr = format!("{}{intStr}", "0".repeat(minIntDigits - intStr.len()));
    }
    if useGrouping && intStr.len() > 3 {
        intStr = insertThousandsCommas(&intStr);
    }

    let mut fracStr = rawFrac.to_owned();
    while fracStr.len() > minFracDigits && fracStr.ends_with('0') {
        fracStr.pop();
    }

    let mut numText = String::new();
    if isNeg {
        numText.push('-');
    }
    numText.push_str(&intStr);
    if !fracStr.is_empty() {
        numText.push('.');
        numText.push_str(&fracStr);
    }

    let mut out = String::new();
    out.push_str(&stripFormatDecorations(&prefix));
    out.push_str(&numText);
    out.push_str(&stripFormatDecorations(&suffix));
    out
}

fn splitPrefixCoreSuffix(clean: &str) -> (String, String, String) {
    let chars: Vec<char> = clean.chars().collect();
    let mut inQuotes = false;
    let mut firstCore: Option<usize> = None;
    let mut lastCore: Option<usize> = None;

    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' {
            i += 2;
            continue;
        }
        if ch == '"' {
            inQuotes = !inQuotes;
            i += 1;
            continue;
        }
        if !inQuotes && matches!(ch, '0' | '#' | '?' | '.' | ',') {
            if firstCore.is_none() {
                firstCore = Some(i);
            }
            lastCore = Some(i);
        }
        i += 1;
    }

    let (Some(start), Some(end)) = (firstCore, lastCore) else {
        return (String::new(), clean.to_owned(), String::new());
    };
    (
        chars[..start].iter().collect(),
        chars[start..=end].iter().collect(),
        chars[end + 1..].iter().collect(),
    )
}

fn insertThousandsCommas(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    let len = digits.len();
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn hasUnquotedChar(s: &str, target: char) -> bool {
    let mut inQuotes = false;
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            let _ = chars.next();
            continue;
        }
        if ch == '"' {
            inQuotes = !inQuotes;
            continue;
        }
        if !inQuotes && ch == target {
            return true;
        }
    }
    false
}

fn hasUnquotedSci(s: &str) -> bool {
    let chars: Vec<char> = s.chars().collect();
    let mut inQuotes = false;
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' {
            i += 2;
            continue;
        }
        if ch == '"' {
            inQuotes = !inQuotes;
            i += 1;
            continue;
        }
        if !inQuotes
            && (ch == 'E' || ch == 'e')
            && i + 1 < chars.len()
            && matches!(chars[i + 1], '+' | '-')
        {
            return true;
        }
        i += 1;
    }
    false
}

fn countFractionPlaceholders(s: &str) -> usize {
    let beforeE = s.split(['E', 'e']).next().unwrap_or(s);
    if let Some((_, frac)) = beforeE.split_once('.') {
        frac.chars().filter(|&c| matches!(c, '0' | '#' | '?')).count()
    } else {
        0
    }
}

fn formatFraction(val: f64) -> String {
    let neg = val < 0.0;
    let abs = val.abs();
    let whole = abs.floor() as i64;
    let frac = abs - whole as f64;
    if frac < 1e-6 {
        return if neg && whole > 0 {
            format!("-{whole}")
        } else {
            whole.to_string()
        };
    }
    let mut bestNum = 0i64;
    let mut bestDen = 1i64;
    let mut bestErr = f64::MAX;
    for den in 1..=99i64 {
        let num = (frac * den as f64).round() as i64;
        let err = (frac - num as f64 / den as f64).abs();
        if err < bestErr {
            bestErr = err;
            bestNum = num;
            bestDen = den;
        }
    }
    let sign = if neg { "-" } else { "" };
    if whole == 0 {
        format!("{sign}{bestNum}/{bestDen}")
    } else {
        format!("{sign}{whole} {bestNum}/{bestDen}")
    }
}

/// 应用中文数字格式：`[DBNum1]` 小写、`[DBNum2]` 财务大写、`[DBNum3]` 全角数字。
pub fn applyDbNum(rendered: &str, dbNum: u8) -> String {
    match dbNum {
        3 => rendered
            .chars()
            .map(|c| match c {
                '0'..='9' => char::from_u32('０' as u32 + (c as u32 - '0' as u32)).unwrap_or(c),
                _ => c,
            })
            .collect(),
        1 | 2 => {
            // 仅对连续纯数字片段做中文读数/映射，保留年/月/日/货币等其余字符
            let upper = dbNum == 2;
            let mut out = String::new();
            let chars: Vec<char> = rendered.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                if chars[i].is_ascii_digit() {
                    let start = i;
                    while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == ',') {
                        i += 1;
                    }
                    let token: String = chars[start..i]
                        .iter()
                        .filter(|&&c| c.is_ascii_digit())
                        .collect();
                    // 若紧跟 "年" 则逐位读数（如 2026年 → 二〇二六年 / 贰零贰陆年）
                    let isYear = chars.get(i) == Some(&'年');
                    if isYear {
                        out.push_str(&digitsByPosition(&token, upper));
                    } else if let Ok(n) = token.parse::<u64>() {
                        out.push_str(&numberToChinese(n, upper));
                    } else {
                        out.push_str(&digitsByPosition(&token, upper));
                    }
                } else {
                    out.push(chars[i]);
                    i += 1;
                }
            }
            out
        }
        _ => rendered.to_owned(),
    }
}

fn digitsByPosition(digits: &str, upper: bool) -> String {
    const lowDigits: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    const highDigits: [char; 10] = ['零', '壹', '贰', '叁', '肆', '伍', '陆', '柒', '捌', '玖'];
    let table = if upper { &highDigits } else { &lowDigits };
    digits
        .bytes()
        .map(|b| table[(b - b'0') as usize])
        .collect()
}

fn numberToChinese(mut n: u64, upper: bool) -> String {
    const lowDigits: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    const highDigits: [char; 10] = ['零', '壹', '贰', '叁', '肆', '伍', '陆', '柒', '捌', '玖'];
    const lowSmallUnits: [&str; 4] = ["", "十", "百", "千"];
    const highSmallUnits: [&str; 4] = ["", "拾", "佰", "仟"];
    const bigUnits: [&str; 4] = ["", "万", "亿", "万亿"];

    let digits = if upper { &highDigits } else { &lowDigits };
    let smallUnits = if upper { &highSmallUnits } else { &lowSmallUnits };
    let zeroChar = if upper { '零' } else { '〇' };

    if n == 0 {
        return zeroChar.to_string();
    }

    let mut groups = Vec::new();
    while n > 0 {
        groups.push((n % 10_000) as u32);
        n /= 10_000;
    }

    let mut out = String::new();
    let mut needZero = false;
    for gIdx in (0..groups.len()).rev() {
        let g = groups[gIdx];
        if g == 0 {
            needZero = true;
            continue;
        }
        if needZero && !out.is_empty() {
            out.push(zeroChar);
            needZero = false;
        } else if !out.is_empty() && g < 1000 {
            out.push(zeroChar);
        }
        let mut groupStr = String::new();
        let mut prevZero = false;
        let parts = [g / 1000, (g / 100) % 10, (g / 10) % 10, g % 10];
        for (pos, &d) in parts.iter().enumerate() {
            if d == 0 {
                if !groupStr.is_empty() {
                    prevZero = true;
                }
            } else {
                if prevZero {
                    groupStr.push(zeroChar);
                    prevZero = false;
                }
                let unitIdx = 3 - pos;
                // 中文小写 10..19 省去首位「一」（如 12 → 十二）；财务大写保留「壹拾」
                if !upper && g < 20 && out.is_empty() && unitIdx == 1 && d == 1 {
                    groupStr.push_str(smallUnits[unitIdx]);
                } else {
                    groupStr.push(digits[d as usize]);
                    groupStr.push_str(smallUnits[unitIdx]);
                }
            }
        }
        out.push_str(&groupStr);
        if let Some(bu) = bigUnits.get(gIdx) {
            out.push_str(bu);
        }
    }
    out
}
