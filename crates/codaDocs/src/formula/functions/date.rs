//! 日期与时间类 P0 函数（16 个）：
//! `TODAY`, `NOW`, `DATE`, `TIME`, `YEAR`, `MONTH`, `DAY`, `HOUR`, `MINUTE`, `SECOND`,
//! `WEEKDAY`, `DATEDIF`, `EDATE`, `EOMONTH`, `NETWORKDAYS`, `WORKDAY`.
//!
//! 严格兼容工作簿的 `date1904` 开关与 1900-02-29 Lotus 伪闰日语义（`CDE-D6`）。

use crate::{
    excel::{
        grid::{CellValue, ExcelError},
        numFmt::{serialToDateParts, ymdToSerial},
    },
    formula::{
        eval::{EvalContext, EvalValue, coerceToNumber, evalExpr},
        parser::Expr,
    },
};
use chrono::{Datelike, Local, Timelike};
use std::collections::HashSet;

pub fn evalDate(name: &str, args: &[Expr], ctx: &EvalContext<'_>) -> Option<EvalValue> {
    Some(match name {
        "TODAY" => fnTodayNow(args, ctx, false),
        "NOW" => fnTodayNow(args, ctx, true),
        "DATE" => fnDate(args, ctx),
        "TIME" => fnTime(args, ctx),
        "YEAR" => fnDatePart(args, ctx, DatePart::Year),
        "MONTH" => fnDatePart(args, ctx, DatePart::Month),
        "DAY" => fnDatePart(args, ctx, DatePart::Day),
        "HOUR" => fnDatePart(args, ctx, DatePart::Hour),
        "MINUTE" => fnDatePart(args, ctx, DatePart::Minute),
        "SECOND" => fnDatePart(args, ctx, DatePart::Second),
        "WEEKDAY" => fnWeekday(args, ctx),
        "DATEDIF" => fnDatedif(args, ctx),
        "EDATE" => fnEdateEomonth(args, ctx, false),
        "EOMONTH" => fnEdateEomonth(args, ctx, true),
        "NETWORKDAYS" => fnNetworkdays(args, ctx),
        "WORKDAY" => fnWorkday(args, ctx),
        _ => return None,
    })
}

fn fnTodayNow(args: &[Expr], ctx: &EvalContext<'_>, withTime: bool) -> EvalValue {
    if !args.is_empty() {
        return EvalValue::fromError(ExcelError::Value);
    }
    let now = Local::now();
    let Some(baseDay) = ymdToSerial(now.year(), now.month(), now.day(), ctx.workbook.date1904)
    else {
        return EvalValue::fromError(ExcelError::Num);
    };
    if !withTime {
        return EvalValue::fromNumber(baseDay);
    }
    let frac = (f64::from(now.hour()) * 3600.0
        + f64::from(now.minute()) * 60.0
        + f64::from(now.second()))
        / 86_400.0;
    EvalValue::fromNumber(baseDay + frac)
}

fn fnDate(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let mut y = match coerceToNumber(&ctx.toScalar(evalExpr(&args[0], ctx))) {
        Ok(n) => n.trunc() as i32,
        Err(e) => return EvalValue::fromError(e),
    };
    let m = match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(n) => n.trunc() as i32,
        Err(e) => return EvalValue::fromError(e),
    };
    let d = match coerceToNumber(&ctx.toScalar(evalExpr(&args[2], ctx))) {
        Ok(n) => n.trunc() as i32,
        Err(e) => return EvalValue::fromError(e),
    };

    if (0..1900).contains(&y) {
        y += 1900;
    }
    if !(1900..=9999).contains(&y) {
        return EvalValue::fromError(ExcelError::Num);
    }

    // 处理月份与日期溢出/负值（Excel DATE(2026, 13, 0) → 2026-12-31）
    let totalMonths = y * 12 + (m - 1);
    let normY = totalMonths.div_euclid(12);
    let normM = (totalMonths.rem_euclid(12) + 1) as u32;
    let Some(firstOfMonth) = ymdToSerial(normY, normM, 1, ctx.workbook.date1904) else {
        return EvalValue::fromError(ExcelError::Num);
    };
    let serial = firstOfMonth + f64::from(d - 1);
    if serial < 0.0 {
        EvalValue::fromError(ExcelError::Num)
    } else {
        EvalValue::fromNumber(serial)
    }
}

fn fnTime(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let h = match coerceToNumber(&ctx.toScalar(evalExpr(&args[0], ctx))) {
        Ok(n) => n.trunc(),
        Err(e) => return EvalValue::fromError(e),
    };
    let m = match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(n) => n.trunc(),
        Err(e) => return EvalValue::fromError(e),
    };
    let s = match coerceToNumber(&ctx.toScalar(evalExpr(&args[2], ctx))) {
        Ok(n) => n.trunc(),
        Err(e) => return EvalValue::fromError(e),
    };
    let totalSecs = h * 3600.0 + m * 60.0 + s;
    if totalSecs < 0.0 {
        return EvalValue::fromError(ExcelError::Num);
    }
    EvalValue::fromNumber((totalSecs % 86_400.0) / 86_400.0)
}

#[derive(Clone, Copy)]
enum DatePart {
    Year,
    Month,
    Day,
    Hour,
    Minute,
    Second,
}

fn fnDatePart(args: &[Expr], ctx: &EvalContext<'_>, part: DatePart) -> EvalValue {
    if args.len() != 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let serial = match coerceDateSerial(&ctx.toScalar(evalExpr(&args[0], ctx)), ctx.workbook.date1904) {
        Ok(s) => s,
        Err(e) => return EvalValue::fromError(e),
    };
    if serial < 0.0 {
        return EvalValue::fromError(ExcelError::Num);
    }
    let (y, m, d, h, min, sec, _) = serialToDateParts(serial, ctx.workbook.date1904);
    let v = match part {
        DatePart::Year => f64::from(y),
        DatePart::Month => f64::from(m),
        DatePart::Day => f64::from(d),
        DatePart::Hour => f64::from(h),
        DatePart::Minute => f64::from(min),
        DatePart::Second => f64::from(sec),
    };
    EvalValue::fromNumber(v)
}

fn fnWeekday(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.is_empty() || args.len() > 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let serial = match coerceDateSerial(&ctx.toScalar(evalExpr(&args[0], ctx)), ctx.workbook.date1904) {
        Ok(s) => s,
        Err(e) => return EvalValue::fromError(e),
    };
    if serial < 0.0 {
        return EvalValue::fromError(ExcelError::Num);
    }
    let returnType = if args.len() == 2 && !matches!(args[1], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
            Ok(n) => n.trunc() as i32,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        1
    };
    // weekday0Sun: 0=Sun, 1=Mon, ..., 6=Sat
    let (_, _, _, _, _, _, wd) = serialToDateParts(serial, ctx.workbook.date1904);
    let res = match returnType {
        1 | 17 => wd + 1,           // Sun=1..Sat=7
        2 | 11 => (wd + 6) % 7 + 1, // Mon=1..Sun=7
        3 => (wd + 6) % 7,          // Mon=0..Sun=6
        12 => (wd + 5) % 7 + 1,     // Tue=1..Mon=7
        13 => (wd + 4) % 7 + 1,     // Wed=1..Tue=7
        14 => (wd + 3) % 7 + 1,     // Thu=1..Wed=7
        15 => (wd + 2) % 7 + 1,     // Fri=1..Thu=7
        16 => (wd + 1) % 7 + 1,     // Sat=1..Fri=7
        _ => return EvalValue::fromError(ExcelError::Num),
    };
    EvalValue::fromNumber(f64::from(res))
}

fn fnDatedif(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let d1 = match coerceDateSerial(&ctx.toScalar(evalExpr(&args[0], ctx)), ctx.workbook.date1904) {
        Ok(s) => s.floor(),
        Err(e) => return EvalValue::fromError(e),
    };
    let d2 = match coerceDateSerial(&ctx.toScalar(evalExpr(&args[1], ctx)), ctx.workbook.date1904) {
        Ok(s) => s.floor(),
        Err(e) => return EvalValue::fromError(e),
    };
    if d1 > d2 {
        return EvalValue::fromError(ExcelError::Num);
    }
    let unitVal = ctx.toScalar(evalExpr(&args[2], ctx));
    if let CellValue::Error(e) = unitVal {
        return EvalValue::fromError(e);
    }
    let unit = crate::formula::eval::coerceToText(&unitVal)
        .trim()
        .to_ascii_uppercase();

    let (y1, m1, day1, _, _, _, _) = serialToDateParts(d1, ctx.workbook.date1904);
    let (y2, m2, day2, _, _, _, _) = serialToDateParts(d2, ctx.workbook.date1904);

    let res = match unit.as_str() {
        "D" => (d2 - d1) as i64,
        "Y" => {
            let mut years = y2 - y1;
            if m2 < m1 || (m2 == m1 && day2 < day1) {
                years -= 1;
            }
            i64::from(years.max(0))
        }
        "M" => {
            let mut months = (y2 - y1) * 12 + (m2 as i32 - m1 as i32);
            if day2 < day1 {
                months -= 1;
            }
            i64::from(months.max(0))
        }
        "YM" => {
            let mut months = m2 as i32 - m1 as i32;
            if day2 < day1 {
                months -= 1;
            }
            i64::from(months.rem_euclid(12))
        }
        "YD" => {
            let adjY = if m2 > m1 || (m2 == m1 && day2 >= day1) {
                y2
            } else {
                y2 - 1
            };
            let clampedDay = day1.min(daysInMonth(adjY, m1));
            let anchor = ymdToSerial(adjY, m1, clampedDay, ctx.workbook.date1904).unwrap_or(d1);
            (d2 - anchor) as i64
        }
        "MD" => {
            if day2 >= day1 {
                i64::from(day2 - day1)
            } else {
                let (prevY, prevM) = if m2 == 1 { (y2 - 1, 12) } else { (y2, m2 - 1) };
                let dim = daysInMonth(prevY, prevM);
                i64::from(dim.saturating_sub(day1) + day2)
            }
        }
        _ => return EvalValue::fromError(ExcelError::Num),
    };
    EvalValue::fromNumber(res as f64)
}

fn fnEdateEomonth(args: &[Expr], ctx: &EvalContext<'_>, endOfMonth: bool) -> EvalValue {
    if args.len() != 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let start = match coerceDateSerial(&ctx.toScalar(evalExpr(&args[0], ctx)), ctx.workbook.date1904) {
        Ok(s) => s,
        Err(e) => return EvalValue::fromError(e),
    };
    let deltaMonths = match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(n) => n.trunc() as i32,
        Err(e) => return EvalValue::fromError(e),
    };
    let (y, m, d, _, _, _, _) = serialToDateParts(start, ctx.workbook.date1904);
    let totalMonths = y * 12 + (m as i32 - 1) + deltaMonths;
    let ny = totalMonths.div_euclid(12);
    let nm = (totalMonths.rem_euclid(12) + 1) as u32;
    let maxDay = daysInMonth(ny, nm);
    let nd = if endOfMonth { maxDay } else { d.min(maxDay) };
    match ymdToSerial(ny, nm, nd, ctx.workbook.date1904) {
        Some(serial) => EvalValue::fromNumber(serial),
        None => EvalValue::fromError(ExcelError::Num),
    }
}

fn fnNetworkdays(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 2 || args.len() > 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let start = match coerceDateSerial(&ctx.toScalar(evalExpr(&args[0], ctx)), ctx.workbook.date1904) {
        Ok(s) => s.floor() as i64,
        Err(e) => return EvalValue::fromError(e),
    };
    let end = match coerceDateSerial(&ctx.toScalar(evalExpr(&args[1], ctx)), ctx.workbook.date1904) {
        Ok(s) => s.floor() as i64,
        Err(e) => return EvalValue::fromError(e),
    };
    let holidays = if args.len() == 3 && !matches!(args[2], Expr::Omitted) {
        collectHolidaySet(&args[2], ctx)
    } else {
        Ok(HashSet::new())
    };
    let holidays = match holidays {
        Ok(h) => h,
        Err(e) => return EvalValue::fromError(e),
    };

    let sign = if start <= end { 1i64 } else { -1i64 };
    let (lo, hi) = if start <= end { (start, end) } else { (end, start) };
    let mut workdays = 0i64;
    for day in lo..=hi {
        let (_, _, _, _, _, _, wd) = serialToDateParts(day as f64, ctx.workbook.date1904);
        if wd != 0 && wd != 6 && !holidays.contains(&day) {
            workdays += 1;
        }
    }
    EvalValue::fromNumber((workdays * sign) as f64)
}

fn fnWorkday(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 2 || args.len() > 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let mut cur = match coerceDateSerial(&ctx.toScalar(evalExpr(&args[0], ctx)), ctx.workbook.date1904) {
        Ok(s) => s.floor() as i64,
        Err(e) => return EvalValue::fromError(e),
    };
    let days = match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(n) => n.trunc() as i64,
        Err(e) => return EvalValue::fromError(e),
    };
    let holidays = if args.len() == 3 && !matches!(args[2], Expr::Omitted) {
        collectHolidaySet(&args[2], ctx)
    } else {
        Ok(HashSet::new())
    };
    let holidays = match holidays {
        Ok(h) => h,
        Err(e) => return EvalValue::fromError(e),
    };

    let step = if days >= 0 { 1i64 } else { -1i64 };
    let mut remaining = days.abs();
    while remaining > 0 {
        cur += step;
        let (_, _, _, _, _, _, wd) = serialToDateParts(cur as f64, ctx.workbook.date1904);
        if wd != 0 && wd != 6 && !holidays.contains(&cur) {
            remaining -= 1;
        }
    }
    EvalValue::fromNumber(cur as f64)
}

fn collectHolidaySet(arg: &Expr, ctx: &EvalContext<'_>) -> Result<HashSet<i64>, ExcelError> {
    let val = evalExpr(arg, ctx);
    let mut out = HashSet::new();
    for item in ctx.flattenValues(val, false) {
        if let CellValue::Empty = item {
            continue;
        }
        let s = coerceDateSerial(&item, ctx.workbook.date1904)?;
        out.insert(s.floor() as i64);
    }
    Ok(out)
}

fn coerceDateSerial(val: &CellValue, date1904: bool) -> Result<f64, ExcelError> {
    match val {
        CellValue::Number(n) => Ok(*n),
        CellValue::Empty => Ok(0.0),
        CellValue::Error(e) => Err(*e),
        CellValue::Text(s) => {
            if let Some(n) = crate::formula::eval::parseExcelNumberText(s) {
                return Ok(n);
            }
            parseIsoDateString(s, date1904).ok_or(ExcelError::Value)
        }
        CellValue::Bool(_) => Err(ExcelError::Value),
    }
}

fn parseIsoDateString(s: &str, date1904: bool) -> Option<f64> {
    let trimmed = s.trim();
    let sep = if trimmed.contains('-') {
        '-'
    } else if trimmed.contains('/') {
        '/'
    } else {
        return None;
    };
    let parts: Vec<&str> = trimmed.split(sep).collect();
    if parts.len() != 3 {
        return None;
    }
    let y: i32 = parts[0].parse().ok()?;
    let m: u32 = parts[1].parse().ok()?;
    let d: u32 = parts[2].split_whitespace().next()?.parse().ok()?;
    ymdToSerial(y, m, d, date1904)
}

fn daysInMonth(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
            if leap { 29 } else { 28 }
        }
        _ => 30,
    }
}
