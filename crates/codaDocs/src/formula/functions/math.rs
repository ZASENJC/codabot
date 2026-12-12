//! 数学与三角类 P0 函数（19 个）：
//! `SUM`, `SUMIF`, `SUMIFS`, `SUMPRODUCT`, `ROUND`, `ROUNDUP`, `ROUNDDOWN`, `INT`, `ABS`,
//! `MOD`, `POWER`, `SQRT`, `CEILING` (+ `CEILING.MATH`), `FLOOR` (+ `FLOOR.MATH`),
//! `MAX`, `MIN`, `RAND`, `RANDBETWEEN`, `SUBTOTAL`.

use crate::{
    excel::grid::{CellValue, ExcelError},
    formula::{
        eval::{EvalContext, EvalValue, coerceToNumber, evalExpr, matchesCriteria},
        parser::Expr,
    },
};
use std::sync::atomic::{AtomicU64, Ordering};

static rngState: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);

fn nextUnitRandom() -> f64 {
    // 确定性非阻塞 xorshift64*，兼顾高吞吐与无锁并发
    let mut x = rngState.load(Ordering::Relaxed);
    loop {
        let mut next = x ^ (x >> 12);
        next ^= next << 25;
        next ^= next >> 27;
        match rngState.compare_exchange_weak(x, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => {
                let mixed = next.wrapping_mul(0x2545_F491_4F6C_DD1D);
                return ((mixed >> 11) as f64) / ((1u64 << 53) as f64);
            }
            Err(cur) => x = cur,
        }
    }
}

pub fn evalMath(name: &str, args: &[Expr], ctx: &EvalContext<'_>) -> Option<EvalValue> {
    Some(match name {
        "SUM" => fnSum(args, ctx),
        "SUMIF" => fnSumIf(args, ctx),
        "SUMIFS" => fnSumIfs(args, ctx),
        "SUMPRODUCT" => fnSumProduct(args, ctx),
        "ROUND" => fnRound(args, ctx, RoundMode::Nearest),
        "ROUNDUP" => fnRound(args, ctx, RoundMode::Up),
        "ROUNDDOWN" => fnRound(args, ctx, RoundMode::Down),
        "INT" => fnUnaryNum(args, ctx, |n| Ok(n.floor())),
        "ABS" => fnUnaryNum(args, ctx, |n| Ok(n.abs())),
        "MOD" => fnMod(args, ctx),
        "POWER" => fnPower(args, ctx),
        "SQRT" => fnUnaryNum(args, ctx, |n| {
            if n < 0.0 { Err(ExcelError::Num) } else { Ok(n.sqrt()) }
        }),
        "CEILING" | "CEILING.MATH" | "CEILING.PRECISE" => fnCeiling(args, ctx),
        "FLOOR" | "FLOOR.MATH" | "FLOOR.PRECISE" => fnFloor(args, ctx),
        "MAX" => fnMinMax(args, ctx, true),
        "MIN" => fnMinMax(args, ctx, false),
        "RAND" => {
            if !args.is_empty() {
                EvalValue::fromError(ExcelError::Value)
            } else {
                EvalValue::fromNumber(nextUnitRandom())
            }
        }
        "RANDBETWEEN" => fnRandBetween(args, ctx),
        "SUBTOTAL" => fnSubtotal(args, ctx),
        _ => return None,
    })
}

/// 供 `SUM`/`AVERAGE`/`MAX`/`MIN`/`STDEV` 等复用的数值收集器：
/// 区域内的文本与布尔按 Excel 语义忽略，直接传入的标量参数尝试隐式转数值；错误立返。
pub fn collectNumericArgs(
    args: &[Expr],
    ctx: &EvalContext<'_>,
) -> Result<Vec<f64>, ExcelError> {
    let mut nums = Vec::new();
    for arg in args {
        if matches!(arg, Expr::Omitted) {
            continue;
        }
        let val = evalExpr(arg, ctx);
        match val {
            EvalValue::Scalar(v) => match v {
                CellValue::Error(e) => return Err(e),
                CellValue::Empty => {}
                other => nums.push(coerceToNumber(&other)?),
            },
            EvalValue::Ref { .. } | EvalValue::Array(_) => {
                for item in ctx.flattenValues(val, false) {
                    match item {
                        CellValue::Error(e) => return Err(e),
                        CellValue::Number(n) => nums.push(n),
                        _ => {}
                    }
                }
            }
        }
    }
    Ok(nums)
}

fn fnSum(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    match collectNumericArgs(args, ctx) {
        Ok(nums) => EvalValue::fromNumber(nums.into_iter().sum()),
        Err(e) => EvalValue::fromError(e),
    }
}

fn fnSumIf(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 2 || args.len() > 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let critRange = evalExpr(&args[0], ctx);
    let critVal = ctx.toScalar(evalExpr(&args[1], ctx));
    let sumRange = if args.len() == 3 && !matches!(args[2], Expr::Omitted) {
        evalExpr(&args[2], ctx)
    } else {
        critRange.clone()
    };

    let critMat = match ctx.readMatrix(critRange) {
        Ok(m) => m,
        Err(e) => return EvalValue::fromError(e),
    };
    let sumMat = match ctx.readMatrix(sumRange) {
        Ok(m) => m,
        Err(e) => return EvalValue::fromError(e),
    };

    let mut total = 0.0;
    for (r, row) in critMat.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            if matchesCriteria(cell, &critVal)
                && let Some(CellValue::Number(n)) = sumMat.get(r).and_then(|sr| sr.get(c))
            {
                total += *n;
            }
        }
    }
    EvalValue::fromNumber(total)
}

fn fnSumIfs(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 3 || !(args.len() - 1).is_multiple_of(2) {
        return EvalValue::fromError(ExcelError::Value);
    }
    let sumMat = match ctx.readMatrix(evalExpr(&args[0], ctx)) {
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
        if cMat.len() != sumMat.len()
            || cMat.first().map(Vec::len) != sumMat.first().map(Vec::len)
        {
            return EvalValue::fromError(ExcelError::Value);
        }
        let cVal = ctx.toScalar(evalExpr(&args[i + 1], ctx));
        pairs.push((cMat, cVal));
        i += 2;
    }

    let mut total = 0.0;
    for (r, row) in sumMat.iter().enumerate() {
        for (c, sv) in row.iter().enumerate() {
            let allMatch = pairs
                .iter()
                .all(|(cm, cv)| matchesCriteria(&cm[r][c], cv));
            if allMatch && let CellValue::Number(n) = sv {
                total += *n;
            }
        }
    }
    EvalValue::fromNumber(total)
}

fn fnSumProduct(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.is_empty() {
        return EvalValue::fromError(ExcelError::Value);
    }
    let mut matrices = Vec::with_capacity(args.len());
    for arg in args {
        match ctx.readMatrix(evalExpr(arg, ctx)) {
            Ok(m) => matrices.push(m),
            Err(e) => return EvalValue::fromError(e),
        }
    }
    let rows = matrices[0].len();
    let cols = matrices[0].first().map(Vec::len).unwrap_or(0);
    for m in &matrices[1..] {
        if m.len() != rows || m.first().map(Vec::len).unwrap_or(0) != cols {
            return EvalValue::fromError(ExcelError::Value);
        }
    }
    let mut sum = 0.0;
    for r in 0..rows {
        for c in 0..cols {
            let mut prod = 1.0;
            for m in &matrices {
                match &m[r][c] {
                    CellValue::Error(e) => return EvalValue::fromError(*e),
                    CellValue::Number(n) => prod *= *n,
                    _ => prod = 0.0,
                }
            }
            sum += prod;
        }
    }
    EvalValue::fromNumber(sum)
}

#[derive(Clone, Copy)]
enum RoundMode {
    Nearest,
    Up,
    Down,
}

fn fnRound(args: &[Expr], ctx: &EvalContext<'_>, mode: RoundMode) -> EvalValue {
    if args.len() != 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let num = match coerceToNumber(&ctx.toScalar(evalExpr(&args[0], ctx))) {
        Ok(n) => n,
        Err(e) => return EvalValue::fromError(e),
    };
    let digits = match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(n) => n.trunc() as i32,
        Err(e) => return EvalValue::fromError(e),
    };
    let factor = 10_f64.powi(digits);
    let scaled = num * factor;
    let res = match mode {
        // Excel HALF AWAY FROM ZERO
        RoundMode::Nearest => {
            if scaled >= 0.0 {
                (scaled + 0.5 + 1e-12).floor()
            } else {
                (scaled - 0.5 - 1e-12).ceil()
            }
        }
        RoundMode::Up => {
            if scaled >= 0.0 {
                (scaled - 1e-12).ceil()
            } else {
                (scaled + 1e-12).floor()
            }
        }
        RoundMode::Down => scaled.trunc(),
    };
    EvalValue::fromNumber(res / factor)
}

fn fnUnaryNum(
    args: &[Expr],
    ctx: &EvalContext<'_>,
    f: impl FnOnce(f64) -> Result<f64, ExcelError>,
) -> EvalValue {
    if args.len() != 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let val = ctx.toScalar(evalExpr(&args[0], ctx));
    match coerceToNumber(&val).and_then(f) {
        Ok(n) => EvalValue::fromNumber(n),
        Err(e) => EvalValue::fromError(e),
    }
}

fn fnMod(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let n = match coerceToNumber(&ctx.toScalar(evalExpr(&args[0], ctx))) {
        Ok(v) => v,
        Err(e) => return EvalValue::fromError(e),
    };
    let d = match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(v) => v,
        Err(e) => return EvalValue::fromError(e),
    };
    if d == 0.0 {
        return EvalValue::fromError(ExcelError::Div0);
    }
    // Excel MOD 结果符号与除数一致：n - d * floor(n / d)
    EvalValue::fromNumber(n - d * (n / d).floor())
}

fn fnPower(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let a = match coerceToNumber(&ctx.toScalar(evalExpr(&args[0], ctx))) {
        Ok(v) => v,
        Err(e) => return EvalValue::fromError(e),
    };
    let b = match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(v) => v,
        Err(e) => return EvalValue::fromError(e),
    };
    if a == 0.0 && b == 0.0 {
        return EvalValue::fromError(ExcelError::Num);
    }
    EvalValue::fromNumber(a.powf(b))
}

fn fnCeiling(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.is_empty() || args.len() > 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let num = match coerceToNumber(&ctx.toScalar(evalExpr(&args[0], ctx))) {
        Ok(v) => v,
        Err(e) => return EvalValue::fromError(e),
    };
    let sig = if args.len() >= 2 && !matches!(args[1], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
            Ok(v) => v,
            Err(e) => return EvalValue::fromError(e),
        }
    } else if num < 0.0 {
        -1.0
    } else {
        1.0
    };
    if sig == 0.0 {
        return EvalValue::fromNumber(0.0);
    }
    if num > 0.0 && sig < 0.0 {
        return EvalValue::fromError(ExcelError::Num);
    }
    EvalValue::fromNumber((num / sig).ceil() * sig)
}

fn fnFloor(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.is_empty() || args.len() > 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let num = match coerceToNumber(&ctx.toScalar(evalExpr(&args[0], ctx))) {
        Ok(v) => v,
        Err(e) => return EvalValue::fromError(e),
    };
    let sig = if args.len() >= 2 && !matches!(args[1], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
            Ok(v) => v,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        1.0
    };
    if sig == 0.0 {
        return EvalValue::fromError(ExcelError::Div0);
    }
    if num > 0.0 && sig < 0.0 {
        return EvalValue::fromError(ExcelError::Num);
    }
    EvalValue::fromNumber((num / sig).floor() * sig)
}

fn fnMinMax(args: &[Expr], ctx: &EvalContext<'_>, isMax: bool) -> EvalValue {
    match collectNumericArgs(args, ctx) {
        Ok(nums) => {
            if nums.is_empty() {
                EvalValue::fromNumber(0.0)
            } else if isMax {
                EvalValue::fromNumber(nums.into_iter().fold(f64::NEG_INFINITY, f64::max))
            } else {
                EvalValue::fromNumber(nums.into_iter().fold(f64::INFINITY, f64::min))
            }
        }
        Err(e) => EvalValue::fromError(e),
    }
}

fn fnRandBetween(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let lo = match coerceToNumber(&ctx.toScalar(evalExpr(&args[0], ctx))) {
        Ok(v) => v.ceil() as i64,
        Err(e) => return EvalValue::fromError(e),
    };
    let hi = match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(v) => v.floor() as i64,
        Err(e) => return EvalValue::fromError(e),
    };
    if lo > hi {
        return EvalValue::fromError(ExcelError::Num);
    }
    let span = (hi - lo + 1) as f64;
    let pick = lo + (nextUnitRandom() * span).floor() as i64;
    EvalValue::fromNumber(pick.min(hi) as f64)
}

fn fnSubtotal(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let code = match coerceToNumber(&ctx.toScalar(evalExpr(&args[0], ctx))) {
        Ok(v) => v.trunc() as i32,
        Err(e) => return EvalValue::fromError(e),
    };
    let ignoreHidden = (101..=111).contains(&code);
    let baseCode = if ignoreHidden { code - 100 } else { code };
    if !(1..=11).contains(&baseCode) {
        return EvalValue::fromError(ExcelError::Value);
    }

    let mut nums = Vec::new();
    let mut nonEmptyCount = 0usize;
    for arg in &args[1..] {
        let val = evalExpr(arg, ctx);
        match val {
            EvalValue::Ref { sheetIndex, range } => {
                let eff = ctx.effectiveRange(sheetIndex, range);
                let Some(sheet) = ctx.workbook.sheets.get(sheetIndex) else {
                    return EvalValue::fromError(ExcelError::Ref);
                };
                let mut foundErr: Option<ExcelError> = None;
                sheet.iterRangeNonEmpty(eff.r0, eff.r1, eff.c0, eff.c1, |r, _c, cell| {
                    if foundErr.is_some() {
                        return;
                    }
                    if ignoreHidden && sheet.hiddenRows.contains(&r) {
                        return;
                    }
                    match cell.unpack(&ctx.workbook.strings) {
                        CellValue::Error(e) => foundErr = Some(e),
                        CellValue::Empty => {}
                        CellValue::Number(n) => {
                            nonEmptyCount += 1;
                            nums.push(n);
                        }
                        _ => nonEmptyCount += 1,
                    }
                });
                if let Some(e) = foundErr {
                    return EvalValue::fromError(e);
                }
            }
            other => {
                for item in ctx.flattenValues(other, false) {
                    match item {
                        CellValue::Error(e) => return EvalValue::fromError(e),
                        CellValue::Number(n) => {
                            nonEmptyCount += 1;
                            nums.push(n);
                        }
                        CellValue::Empty => {}
                        _ => nonEmptyCount += 1,
                    }
                }
            }
        }
    }

    match baseCode {
        1 => {
            if nums.is_empty() {
                EvalValue::fromError(ExcelError::Div0)
            } else {
                EvalValue::fromNumber(nums.iter().sum::<f64>() / nums.len() as f64)
            }
        }
        2 => EvalValue::fromNumber(nums.len() as f64),
        3 => EvalValue::fromNumber(nonEmptyCount as f64),
        4 => EvalValue::fromNumber(
            nums.into_iter()
                .reduce(f64::max)
                .unwrap_or(0.0),
        ),
        5 => EvalValue::fromNumber(
            nums.into_iter()
                .reduce(f64::min)
                .unwrap_or(0.0),
        ),
        6 => EvalValue::fromNumber(if nums.is_empty() {
            0.0
        } else {
            nums.into_iter().product()
        }),
        7 => super::stat::sampleStdev(&nums),
        8 => super::stat::popStdev(&nums),
        9 => EvalValue::fromNumber(nums.into_iter().sum()),
        10 => super::stat::sampleVar(&nums),
        11 => super::stat::popVar(&nums),
        _ => EvalValue::fromError(ExcelError::Value),
    }
}
