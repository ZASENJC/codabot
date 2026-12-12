//! 统计类 P0 函数（16 个）：
//! `AVERAGE`, `AVERAGEIF`, `AVERAGEIFS`, `COUNT`, `COUNTA`, `COUNTBLANK`, `COUNTIF`, `COUNTIFS`,
//! `MEDIAN`, `STDEV.S` (+`STDEV`), `STDEV.P` (+`STDEVP`), `VAR.S` (+`VAR`), `RANK` (+`RANK.EQ`),
//! `LARGE`, `SMALL`, `PERCENTILE` (+`PERCENTILE.INC`).

use super::math::collectNumericArgs;
use crate::{
    excel::grid::{CellValue, ExcelError},
    formula::{
        eval::{EvalContext, EvalValue, coerceToNumber, evalExpr, matchesCriteria},
        parser::Expr,
    },
};

pub fn evalStat(name: &str, args: &[Expr], ctx: &EvalContext<'_>) -> Option<EvalValue> {
    Some(match name {
        "AVERAGE" => fnAverage(args, ctx),
        "AVERAGEIF" => fnAverageIf(args, ctx),
        "AVERAGEIFS" => fnAverageIfs(args, ctx),
        "COUNT" => fnCount(args, ctx),
        "COUNTA" => fnCountA(args, ctx),
        "COUNTBLANK" => fnCountBlank(args, ctx),
        "COUNTIF" => fnCountIf(args, ctx),
        "COUNTIFS" => fnCountIfs(args, ctx),
        "MEDIAN" => fnMedian(args, ctx),
        "STDEV.S" | "STDEV" => match collectNumericArgs(args, ctx) {
            Ok(nums) => sampleStdev(&nums),
            Err(e) => EvalValue::fromError(e),
        },
        "STDEV.P" | "STDEVP" => match collectNumericArgs(args, ctx) {
            Ok(nums) => popStdev(&nums),
            Err(e) => EvalValue::fromError(e),
        },
        "VAR.S" | "VAR" => match collectNumericArgs(args, ctx) {
            Ok(nums) => sampleVar(&nums),
            Err(e) => EvalValue::fromError(e),
        },
        "VAR.P" | "VARP" => match collectNumericArgs(args, ctx) {
            Ok(nums) => popVar(&nums),
            Err(e) => EvalValue::fromError(e),
        },
        "RANK" | "RANK.EQ" => fnRank(args, ctx),
        "LARGE" => fnOrderStat(args, ctx, true),
        "SMALL" => fnOrderStat(args, ctx, false),
        "PERCENTILE" | "PERCENTILE.INC" => fnPercentile(args, ctx),
        _ => return None,
    })
}

pub fn sampleVar(nums: &[f64]) -> EvalValue {
    if nums.len() < 2 {
        return EvalValue::fromError(ExcelError::Div0);
    }
    let mean = nums.iter().sum::<f64>() / nums.len() as f64;
    let ss: f64 = nums.iter().map(|x| (x - mean).powi(2)).sum();
    EvalValue::fromNumber(ss / (nums.len() - 1) as f64)
}

pub fn popVar(nums: &[f64]) -> EvalValue {
    if nums.is_empty() {
        return EvalValue::fromError(ExcelError::Div0);
    }
    let mean = nums.iter().sum::<f64>() / nums.len() as f64;
    let ss: f64 = nums.iter().map(|x| (x - mean).powi(2)).sum();
    EvalValue::fromNumber(ss / nums.len() as f64)
}

pub fn sampleStdev(nums: &[f64]) -> EvalValue {
    match sampleVar(nums) {
        EvalValue::Scalar(CellValue::Number(v)) => EvalValue::fromNumber(v.sqrt()),
        other => other,
    }
}

pub fn popStdev(nums: &[f64]) -> EvalValue {
    match popVar(nums) {
        EvalValue::Scalar(CellValue::Number(v)) => EvalValue::fromNumber(v.sqrt()),
        other => other,
    }
}

fn fnAverage(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    match collectNumericArgs(args, ctx) {
        Ok(nums) => {
            if nums.is_empty() {
                EvalValue::fromError(ExcelError::Div0)
            } else {
                EvalValue::fromNumber(nums.iter().sum::<f64>() / nums.len() as f64)
            }
        }
        Err(e) => EvalValue::fromError(e),
    }
}

fn fnAverageIf(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 2 || args.len() > 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let critRange = evalExpr(&args[0], ctx);
    let critVal = ctx.toScalar(evalExpr(&args[1], ctx));
    let avgRange = if args.len() == 3 && !matches!(args[2], Expr::Omitted) {
        evalExpr(&args[2], ctx)
    } else {
        critRange.clone()
    };
    let critMat = match ctx.readMatrix(critRange) {
        Ok(m) => m,
        Err(e) => return EvalValue::fromError(e),
    };
    let avgMat = match ctx.readMatrix(avgRange) {
        Ok(m) => m,
        Err(e) => return EvalValue::fromError(e),
    };

    let mut sum = 0.0;
    let mut cnt = 0usize;
    for (r, row) in critMat.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            if matchesCriteria(cell, &critVal)
                && let Some(CellValue::Number(n)) = avgMat.get(r).and_then(|ar| ar.get(c))
            {
                sum += *n;
                cnt += 1;
            }
        }
    }
    if cnt == 0 {
        EvalValue::fromError(ExcelError::Div0)
    } else {
        EvalValue::fromNumber(sum / cnt as f64)
    }
}

fn fnAverageIfs(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 3 || !(args.len() - 1).is_multiple_of(2) {
        return EvalValue::fromError(ExcelError::Value);
    }
    let avgMat = match ctx.readMatrix(evalExpr(&args[0], ctx)) {
        Ok(m) => m,
        Err(e) => return EvalValue::fromError(e),
    };
    let mut pairs = Vec::new();
    let mut i = 1;
    while i + 1 < args.len() {
        let cMat = match ctx.readMatrix(evalExpr(&args[i], ctx)) {
            Ok(m) => m,
            Err(e) => return EvalValue::fromError(e),
        };
        if cMat.len() != avgMat.len()
            || cMat.first().map(Vec::len) != avgMat.first().map(Vec::len)
        {
            return EvalValue::fromError(ExcelError::Value);
        }
        let cVal = ctx.toScalar(evalExpr(&args[i + 1], ctx));
        pairs.push((cMat, cVal));
        i += 2;
    }

    let mut sum = 0.0;
    let mut cnt = 0usize;
    for (r, row) in avgMat.iter().enumerate() {
        for (c, av) in row.iter().enumerate() {
            if pairs
                .iter()
                .all(|(cm, cv)| matchesCriteria(&cm[r][c], cv))
                && let CellValue::Number(n) = av
            {
                sum += *n;
                cnt += 1;
            }
        }
    }
    if cnt == 0 {
        EvalValue::fromError(ExcelError::Div0)
    } else {
        EvalValue::fromNumber(sum / cnt as f64)
    }
}

fn fnCount(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    let mut cnt = 0usize;
    for arg in args {
        let val = evalExpr(arg, ctx);
        match val {
            EvalValue::Scalar(v) => {
                if matches!(v, CellValue::Number(_) | CellValue::Bool(_))
                    || matches!(&v, CellValue::Text(s) if crate::formula::eval::parseExcelNumberText(s).is_some())
                {
                    cnt += 1;
                }
            }
            other => {
                for item in ctx.flattenValues(other, false) {
                    if matches!(item, CellValue::Number(_)) {
                        cnt += 1;
                    }
                }
            }
        }
    }
    EvalValue::fromNumber(cnt as f64)
}

fn fnCountA(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    let mut cnt = 0usize;
    for arg in args {
        if matches!(arg, Expr::Omitted) {
            continue;
        }
        let val = evalExpr(arg, ctx);
        for item in ctx.flattenValues(val, false) {
            if !matches!(item, CellValue::Empty) {
                cnt += 1;
            }
        }
    }
    EvalValue::fromNumber(cnt as f64)
}

fn fnCountBlank(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let val = evalExpr(&args[0], ctx);
    match val {
        EvalValue::Ref { sheetIndex, range } => {
            let eff = ctx.effectiveRange(sheetIndex, range);
            let total = (eff.r1 - eff.r0 + 1) as u64 * (eff.c1 - eff.c0 + 1) as u64;
            let Some(sheet) = ctx.workbook.sheets.get(sheetIndex) else {
                return EvalValue::fromError(ExcelError::Ref);
            };
            let mut nonBlank = 0u64;
            sheet.iterRangeNonEmpty(eff.r0, eff.r1, eff.c0, eff.c1, |_, _, cell| {
                let v = cell.unpack(&ctx.workbook.strings);
                match v {
                    CellValue::Empty => {}
                    CellValue::Text(s) if s.is_empty() => {}
                    _ => nonBlank += 1,
                }
            });
            EvalValue::fromNumber(total.saturating_sub(nonBlank) as f64)
        }
        other => {
            let blanks = ctx
                .flattenValues(other, true)
                .into_iter()
                .filter(|v| matches!(v, CellValue::Empty) || matches!(v, CellValue::Text(s) if s.is_empty()))
                .count();
            EvalValue::fromNumber(blanks as f64)
        }
    }
}

fn fnCountIf(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let rangeVal = evalExpr(&args[0], ctx);
    let critVal = ctx.toScalar(evalExpr(&args[1], ctx));
    let items = ctx.flattenValues(rangeVal, true);
    let cnt = items.iter().filter(|v| matchesCriteria(v, &critVal)).count();
    EvalValue::fromNumber(cnt as f64)
}

fn fnCountIfs(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 2 || !args.len().is_multiple_of(2) {
        return EvalValue::fromError(ExcelError::Value);
    }
    let mut pairs = Vec::new();
    let mut i = 0;
    while i + 1 < args.len() {
        let mat = match ctx.readMatrix(evalExpr(&args[i], ctx)) {
            Ok(m) => m,
            Err(e) => return EvalValue::fromError(e),
        };
        let cv = ctx.toScalar(evalExpr(&args[i + 1], ctx));
        pairs.push((mat, cv));
        i += 2;
    }
    let rows = pairs[0].0.len();
    let cols = pairs[0].0.first().map(Vec::len).unwrap_or(0);
    for (m, _) in &pairs[1..] {
        if m.len() != rows || m.first().map(Vec::len).unwrap_or(0) != cols {
            return EvalValue::fromError(ExcelError::Value);
        }
    }
    let mut cnt = 0usize;
    for r in 0..rows {
        for c in 0..cols {
            if pairs
                .iter()
                .all(|(m, cv)| matchesCriteria(&m[r][c], cv))
            {
                cnt += 1;
            }
        }
    }
    EvalValue::fromNumber(cnt as f64)
}

fn fnMedian(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    let mut nums = match collectNumericArgs(args, ctx) {
        Ok(v) => v,
        Err(e) => return EvalValue::fromError(e),
    };
    if nums.is_empty() {
        return EvalValue::fromError(ExcelError::Num);
    }
    nums.sort_by(|a, b| a.total_cmp(b));
    let n = nums.len();
    let med = if n.is_multiple_of(2) {
        (nums[n / 2 - 1] + nums[n / 2]) / 2.0
    } else {
        nums[n / 2]
    };
    EvalValue::fromNumber(med)
}

fn fnRank(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 2 || args.len() > 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let target = match coerceToNumber(&ctx.toScalar(evalExpr(&args[0], ctx))) {
        Ok(n) => n,
        Err(e) => return EvalValue::fromError(e),
    };
    let nums = match collectNumericArgs(&args[1..2], ctx) {
        Ok(v) => v,
        Err(e) => return EvalValue::fromError(e),
    };
    let ascending = if args.len() == 3 && !matches!(args[2], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[2], ctx))) {
            Ok(n) => n != 0.0,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        false
    };

    if !nums.iter().any(|&x| (x - target).abs() < 1e-12) {
        return EvalValue::fromError(ExcelError::Na);
    }
    let betterCount = nums
        .iter()
        .filter(|&&x| {
            if ascending {
                x < target - 1e-12
            } else {
                x > target + 1e-12
            }
        })
        .count();
    EvalValue::fromNumber((betterCount + 1) as f64)
}

fn fnOrderStat(args: &[Expr], ctx: &EvalContext<'_>, isLarge: bool) -> EvalValue {
    if args.len() != 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let mut nums = match collectNumericArgs(&args[0..1], ctx) {
        Ok(v) => v,
        Err(e) => return EvalValue::fromError(e),
    };
    let k = match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(n) => n.ceil() as usize,
        Err(e) => return EvalValue::fromError(e),
    };
    if k == 0 || k > nums.len() {
        return EvalValue::fromError(ExcelError::Num);
    }
    if isLarge {
        nums.sort_by(|a, b| b.total_cmp(a));
    } else {
        nums.sort_by(|a, b| a.total_cmp(b));
    }
    EvalValue::fromNumber(nums[k - 1])
}

fn fnPercentile(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let mut nums = match collectNumericArgs(&args[0..1], ctx) {
        Ok(v) => v,
        Err(e) => return EvalValue::fromError(e),
    };
    let k = match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(n) => n,
        Err(e) => return EvalValue::fromError(e),
    };
    if nums.is_empty() || !(0.0..=1.0).contains(&k) {
        return EvalValue::fromError(ExcelError::Num);
    }
    nums.sort_by(|a, b| a.total_cmp(b));
    let pos = k * (nums.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    EvalValue::fromNumber(nums[lo] + frac * (nums[hi] - nums[lo]))
}
