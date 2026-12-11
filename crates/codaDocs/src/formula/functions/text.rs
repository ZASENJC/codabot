//! 文本类 P0 函数（18 个）：
//! `CONCAT`, `CONCATENATE`, `TEXTJOIN`, `LEFT`, `RIGHT`, `MID`, `LEN`, `FIND`, `SEARCH`,
//! `REPLACE`, `SUBSTITUTE`, `TRIM`, `CLEAN`, `UPPER`, `LOWER`, `PROPER`, `TEXT`, `VALUE`.

use crate::{
    excel::{
        grid::{CellValue, ExcelError},
        numFmt::formatCellValue,
    },
    formula::{
        eval::{
            EvalContext, EvalValue, coerceToBool, coerceToNumber, coerceToText, evalExpr,
            parseExcelNumberText, wildcardMatch,
        },
        parser::Expr,
    },
};

pub fn evalText(name: &str, args: &[Expr], ctx: &EvalContext<'_>) -> Option<EvalValue> {
    Some(match name {
        "CONCAT" => fnConcat(args, ctx, true),
        "CONCATENATE" => fnConcat(args, ctx, false),
        "TEXTJOIN" => fnTextJoin(args, ctx),
        "LEFT" => fnLeftRight(args, ctx, true),
        "RIGHT" => fnLeftRight(args, ctx, false),
        "MID" => fnMid(args, ctx),
        "LEN" => fnLen(args, ctx),
        "FIND" => fnFindSearch(args, ctx, true),
        "SEARCH" => fnFindSearch(args, ctx, false),
        "REPLACE" => fnReplace(args, ctx),
        "SUBSTITUTE" => fnSubstitute(args, ctx),
        "TRIM" => fnUnaryText(args, ctx, excelTrim),
        "CLEAN" => fnUnaryText(args, ctx, |s| {
            s.chars().filter(|&c| (c as u32) >= 32).collect()
        }),
        "UPPER" => fnUnaryText(args, ctx, |s| s.to_uppercase()),
        "LOWER" => fnUnaryText(args, ctx, |s| s.to_lowercase()),
        "PROPER" => fnUnaryText(args, ctx, toProperCase),
        "TEXT" => fnText(args, ctx),
        "VALUE" => fnValue(args, ctx),
        _ => return None,
    })
}

fn fnConcat(args: &[Expr], ctx: &EvalContext<'_>, flattenRanges: bool) -> EvalValue {
    let mut out = String::new();
    for arg in args {
        let val = evalExpr(arg, ctx);
        if flattenRanges {
            for item in ctx.flattenValues(val, true) {
                if let CellValue::Error(e) = item {
                    return EvalValue::fromError(e);
                }
                out.push_str(&coerceToText(&item));
            }
        } else {
            let s = ctx.toScalar(val);
            if let CellValue::Error(e) = s {
                return EvalValue::fromError(e);
            }
            out.push_str(&coerceToText(&s));
        }
    }
    EvalValue::fromText(out)
}

fn fnTextJoin(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let delimVal = ctx.toScalar(evalExpr(&args[0], ctx));
    if let CellValue::Error(e) = delimVal {
        return EvalValue::fromError(e);
    }
    let delim = coerceToText(&delimVal);
    let ignoreEmpty = match coerceToBool(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(b) => b,
        Err(e) => return EvalValue::fromError(e),
    };

    let mut parts = Vec::new();
    for arg in &args[2..] {
        let val = evalExpr(arg, ctx);
        for item in ctx.flattenValues(val, true) {
            if let CellValue::Error(e) = item {
                return EvalValue::fromError(e);
            }
            let s = coerceToText(&item);
            if ignoreEmpty && s.is_empty() {
                continue;
            }
            parts.push(s);
        }
    }
    EvalValue::fromText(parts.join(&delim))
}

fn fnLeftRight(args: &[Expr], ctx: &EvalContext<'_>, isLeft: bool) -> EvalValue {
    if args.is_empty() || args.len() > 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let textVal = ctx.toScalar(evalExpr(&args[0], ctx));
    if let CellValue::Error(e) = textVal {
        return EvalValue::fromError(e);
    }
    let count = if args.len() == 2 && !matches!(args[1], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
            Ok(n) if n < 0.0 => return EvalValue::fromError(ExcelError::Value),
            Ok(n) => n.trunc() as usize,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        1
    };
    let chars: Vec<char> = coerceToText(&textVal).chars().collect();
    let sliced: String = if isLeft {
        chars.into_iter().take(count).collect()
    } else {
        let start = chars.len().saturating_sub(count);
        chars[start..].iter().collect()
    };
    EvalValue::fromText(sliced)
}

fn fnMid(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let textVal = ctx.toScalar(evalExpr(&args[0], ctx));
    if let CellValue::Error(e) = textVal {
        return EvalValue::fromError(e);
    }
    let startNum = match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(n) if !n.is_finite() || n < 1.0 => return EvalValue::fromError(ExcelError::Value),
        Ok(n) => (n.trunc().min(usize::MAX as f64) as usize).saturating_sub(1),
        Err(e) => return EvalValue::fromError(e),
    };
    let numChars = match coerceToNumber(&ctx.toScalar(evalExpr(&args[2], ctx))) {
        Ok(n) if !n.is_finite() || n < 0.0 => return EvalValue::fromError(ExcelError::Value),
        Ok(n) => n.trunc().min(usize::MAX as f64) as usize,
        Err(e) => return EvalValue::fromError(e),
    };
    let chars: Vec<char> = coerceToText(&textVal).chars().collect();
    if startNum >= chars.len() {
        return EvalValue::fromText(String::new());
    }
    let end = startNum.saturating_add(numChars).min(chars.len());
    EvalValue::fromText(chars[startNum..end].iter().collect::<String>())
}

fn fnLen(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let v = ctx.toScalar(evalExpr(&args[0], ctx));
    if let CellValue::Error(e) = v {
        return EvalValue::fromError(e);
    }
    EvalValue::fromNumber(coerceToText(&v).chars().count() as f64)
}

fn fnFindSearch(args: &[Expr], ctx: &EvalContext<'_>, caseSensitive: bool) -> EvalValue {
    if args.len() < 2 || args.len() > 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let needleVal = ctx.toScalar(evalExpr(&args[0], ctx));
    let hayVal = ctx.toScalar(evalExpr(&args[1], ctx));
    if let CellValue::Error(e) = needleVal {
        return EvalValue::fromError(e);
    }
    if let CellValue::Error(e) = hayVal {
        return EvalValue::fromError(e);
    }
    let start1 = if args.len() == 3 && !matches!(args[2], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[2], ctx))) {
            Ok(n) if n < 1.0 => return EvalValue::fromError(ExcelError::Value),
            Ok(n) => n.trunc() as usize,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        1
    };

    let needle = coerceToText(&needleVal);
    let hay = coerceToText(&hayVal);
    let hayChars: Vec<char> = hay.chars().collect();
    if start1 > hayChars.len() + 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    if needle.is_empty() {
        return EvalValue::fromNumber(start1 as f64);
    }

    let startIdx = start1 - 1;
    if caseSensitive {
        let needleChars: Vec<char> = needle.chars().collect();
        if needleChars.len() > hayChars.len().saturating_sub(startIdx) {
            return EvalValue::fromError(ExcelError::Value);
        }
        for i in startIdx..=(hayChars.len() - needleChars.len()) {
            if hayChars[i..i + needleChars.len()] == needleChars[..] {
                return EvalValue::fromNumber((i + 1) as f64);
            }
        }
        return EvalValue::fromError(ExcelError::Value);
    }

    // SEARCH 支持大小写不敏感与通配符 `*` / `?`
    let hasWildcard = needle.contains('*') || needle.contains('?') || needle.contains('~');
    if !hasWildcard {
        let nChars: Vec<char> = needle.to_lowercase().chars().collect();
        let hChars: Vec<char> = hay.to_lowercase().chars().collect();
        if nChars.len() > hChars.len().saturating_sub(startIdx) {
            return EvalValue::fromError(ExcelError::Value);
        }
        for i in startIdx..=(hChars.len() - nChars.len()) {
            if hChars[i..i + nChars.len()] == nChars[..] {
                return EvalValue::fromNumber((i + 1) as f64);
            }
        }
        return EvalValue::fromError(ExcelError::Value);
    }

    for i in startIdx..=hayChars.len() {
        let sub: String = hayChars[i..].iter().collect();
        let anchored = format!("{needle}*");
        if wildcardMatch(&anchored, &sub) {
            return EvalValue::fromNumber((i + 1) as f64);
        }
    }
    EvalValue::fromError(ExcelError::Value)
}

fn fnReplace(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 4 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let oldVal = ctx.toScalar(evalExpr(&args[0], ctx));
    if let CellValue::Error(e) = oldVal {
        return EvalValue::fromError(e);
    }
    let start = match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(n) if n < 1.0 => return EvalValue::fromError(ExcelError::Value),
        Ok(n) => (n.trunc() as usize) - 1,
        Err(e) => return EvalValue::fromError(e),
    };
    let numChars = match coerceToNumber(&ctx.toScalar(evalExpr(&args[2], ctx))) {
        Ok(n) if n < 0.0 => return EvalValue::fromError(ExcelError::Value),
        Ok(n) => n.trunc() as usize,
        Err(e) => return EvalValue::fromError(e),
    };
    let newVal = ctx.toScalar(evalExpr(&args[3], ctx));
    if let CellValue::Error(e) = newVal {
        return EvalValue::fromError(e);
    }

    let chars: Vec<char> = coerceToText(&oldVal).chars().collect();
    let prefix: String = chars.iter().take(start).collect();
    let suffix: String = chars.iter().skip(start.saturating_add(numChars)).collect();
    EvalValue::fromText(format!("{prefix}{}{suffix}", coerceToText(&newVal)))
}

fn fnSubstitute(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 3 || args.len() > 4 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let textVal = ctx.toScalar(evalExpr(&args[0], ctx));
    let oldVal = ctx.toScalar(evalExpr(&args[1], ctx));
    let newVal = ctx.toScalar(evalExpr(&args[2], ctx));
    for v in [&textVal, &oldVal, &newVal] {
        if let CellValue::Error(e) = v {
            return EvalValue::fromError(*e);
        }
    }
    let text = coerceToText(&textVal);
    let oldStr = coerceToText(&oldVal);
    let newStr = coerceToText(&newVal);
    if oldStr.is_empty() {
        return EvalValue::fromText(text);
    }

    if args.len() == 4 && !matches!(args[3], Expr::Omitted) {
        let instance = match coerceToNumber(&ctx.toScalar(evalExpr(&args[3], ctx))) {
            Ok(n) if n < 1.0 => return EvalValue::fromError(ExcelError::Value),
            Ok(n) => n.trunc() as usize,
            Err(e) => return EvalValue::fromError(e),
        };
        let mut count = 0usize;
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(pos) = rest.find(&oldStr) {
            count += 1;
            out.push_str(&rest[..pos]);
            if count == instance {
                out.push_str(&newStr);
                out.push_str(&rest[pos + oldStr.len()..]);
                return EvalValue::fromText(out);
            }
            out.push_str(&oldStr);
            rest = &rest[pos + oldStr.len()..];
        }
        out.push_str(rest);
        return EvalValue::fromText(out);
    }

    EvalValue::fromText(text.replace(&oldStr, &newStr))
}

fn fnUnaryText(
    args: &[Expr],
    ctx: &EvalContext<'_>,
    f: impl FnOnce(&str) -> String,
) -> EvalValue {
    if args.len() != 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let v = ctx.toScalar(evalExpr(&args[0], ctx));
    if let CellValue::Error(e) = v {
        return EvalValue::fromError(e);
    }
    EvalValue::fromText(f(&coerceToText(&v)))
}

fn excelTrim(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prevSpace = false;
    for ch in s.trim_matches(' ').chars() {
        if ch == ' ' {
            if !prevSpace {
                out.push(' ');
                prevSpace = true;
            }
        } else {
            out.push(ch);
            prevSpace = false;
        }
    }
    out
}

fn toProperCase(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut startOfWord = true;
    for ch in s.chars() {
        if ch.is_alphabetic() {
            if startOfWord {
                for u in ch.to_uppercase() {
                    out.push(u);
                }
                startOfWord = false;
            } else {
                for l in ch.to_lowercase() {
                    out.push(l);
                }
            }
        } else {
            out.push(ch);
            startOfWord = true;
        }
    }
    out
}

fn fnText(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let val = ctx.toScalar(evalExpr(&args[0], ctx));
    let fmtVal = ctx.toScalar(evalExpr(&args[1], ctx));
    if let CellValue::Error(e) = val {
        return EvalValue::fromError(e);
    }
    if let CellValue::Error(e) = fmtVal {
        return EvalValue::fromError(e);
    }
    let fmtCode = coerceToText(&fmtVal);
    let rendered = formatCellValue(&val, &fmtCode, ctx.workbook.date1904).text;
    EvalValue::fromText(rendered)
}

fn fnValue(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let val = ctx.toScalar(evalExpr(&args[0], ctx));
    match val {
        CellValue::Error(e) => EvalValue::fromError(e),
        CellValue::Number(n) => EvalValue::fromNumber(n),
        CellValue::Empty => EvalValue::fromNumber(0.0),
        CellValue::Text(s) => {
            let clean = s
                .trim()
                .trim_start_matches(['$', '¥', '￥', '€', '£']);
            parseExcelNumberText(clean)
                .map(EvalValue::fromNumber)
                .unwrap_or_else(|| EvalValue::fromError(ExcelError::Value))
        }
        CellValue::Bool(_) => EvalValue::fromError(ExcelError::Value),
    }
}
