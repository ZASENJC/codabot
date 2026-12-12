//! 查找与引用类 P0 函数（14 个）：
//! `VLOOKUP`, `HLOOKUP`, `XLOOKUP`, `INDEX`, `MATCH`, `XMATCH`, `OFFSET`, `INDIRECT`,
//! `ROW`, `COLUMN`, `ROWS`, `COLUMNS`, `CHOOSE`, `HYPERLINK`.

use crate::{
    excel::grid::{CellRange, CellValue, ExcelError},
    formula::{
        eval::{
            EvalContext, EvalValue, coerceToBool, coerceToNumber, coerceToText, compareCellValues,
            evalExpr, parseIndirectRef, wildcardMatch,
        },
        parser::Expr,
    },
};
use std::cmp::Ordering;

pub fn evalLookup(name: &str, args: &[Expr], ctx: &EvalContext<'_>) -> Option<EvalValue> {
    Some(match name {
        "VLOOKUP" => fnVlookup(args, ctx),
        "HLOOKUP" => fnHlookup(args, ctx),
        "XLOOKUP" => fnXlookup(args, ctx),
        "INDEX" => fnIndex(args, ctx),
        "MATCH" => fnMatch(args, ctx),
        "XMATCH" => fnXmatch(args, ctx),
        "OFFSET" => fnOffset(args, ctx),
        "INDIRECT" => fnIndirect(args, ctx),
        "ROW" => fnRowCol(args, ctx, true),
        "COLUMN" => fnRowCol(args, ctx, false),
        "ROWS" => fnRowsCols(args, ctx, true),
        "COLUMNS" => fnRowsCols(args, ctx, false),
        "CHOOSE" => fnChoose(args, ctx),
        "HYPERLINK" => fnHyperlink(args, ctx),
        _ => return None,
    })
}

fn exactOrWildcardEq(target: &CellValue, candidate: &CellValue, allowWildcard: bool) -> bool {
    if allowWildcard
        && let CellValue::Text(pat) = target
        && (pat.contains('*') || pat.contains('?') || pat.contains('~'))
    {
        return matches!(candidate, CellValue::Text(s) if wildcardMatch(pat, s));
    }
    compareCellValues(target, candidate) == Ordering::Equal
}

fn fnVlookup(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 3 || args.len() > 4 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let lookupVal = ctx.toScalar(evalExpr(&args[0], ctx));
    if let CellValue::Error(e) = lookupVal {
        return EvalValue::fromError(e);
    }
    let table = match ctx.readMatrix(evalExpr(&args[1], ctx)) {
        Ok(m) => m,
        Err(e) => return EvalValue::fromError(e),
    };
    let colIdx = match coerceToNumber(&ctx.toScalar(evalExpr(&args[2], ctx))) {
        Ok(n) => n.trunc() as i64,
        Err(e) => return EvalValue::fromError(e),
    };
    let approx = if args.len() == 4 && !matches!(args[3], Expr::Omitted) {
        match coerceToBool(&ctx.toScalar(evalExpr(&args[3], ctx))) {
            Ok(b) => b,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        true
    };

    if colIdx < 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let col0 = (colIdx - 1) as usize;
    if table.is_empty() || col0 >= table[0].len() {
        return EvalValue::fromError(ExcelError::Ref);
    }

    if !approx {
        for row in &table {
            if exactOrWildcardEq(&lookupVal, &row[0], true) {
                return EvalValue::Scalar(row[col0].clone());
            }
        }
        return EvalValue::fromError(ExcelError::Na);
    }

    // 近似匹配：升序表中寻找 ≤ lookupVal 的最后一项
    let mut bestRow: Option<usize> = None;
    for (r, row) in table.iter().enumerate() {
        if matches!(row[0], CellValue::Empty | CellValue::Error(_)) {
            continue;
        }
        let ord = compareCellValues(&row[0], &lookupVal);
        if ord != Ordering::Greater {
            bestRow = Some(r);
        } else {
            break;
        }
    }
    match bestRow {
        Some(r) => EvalValue::Scalar(table[r][col0].clone()),
        None => EvalValue::fromError(ExcelError::Na),
    }
}

fn fnHlookup(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 3 || args.len() > 4 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let lookupVal = ctx.toScalar(evalExpr(&args[0], ctx));
    if let CellValue::Error(e) = lookupVal {
        return EvalValue::fromError(e);
    }
    let table = match ctx.readMatrix(evalExpr(&args[1], ctx)) {
        Ok(m) => m,
        Err(e) => return EvalValue::fromError(e),
    };
    let rowIdx = match coerceToNumber(&ctx.toScalar(evalExpr(&args[2], ctx))) {
        Ok(n) => n.trunc() as i64,
        Err(e) => return EvalValue::fromError(e),
    };
    let approx = if args.len() == 4 && !matches!(args[3], Expr::Omitted) {
        match coerceToBool(&ctx.toScalar(evalExpr(&args[3], ctx))) {
            Ok(b) => b,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        true
    };
    if rowIdx < 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let row0 = (rowIdx - 1) as usize;
    if table.is_empty() || row0 >= table.len() {
        return EvalValue::fromError(ExcelError::Ref);
    }
    let header = &table[0];
    if !approx {
        for (c, cell) in header.iter().enumerate() {
            if exactOrWildcardEq(&lookupVal, cell, true) {
                return EvalValue::Scalar(table[row0][c].clone());
            }
        }
        return EvalValue::fromError(ExcelError::Na);
    }
    let mut bestCol: Option<usize> = None;
    for (c, cell) in header.iter().enumerate() {
        if matches!(cell, CellValue::Empty | CellValue::Error(_)) {
            continue;
        }
        if compareCellValues(cell, &lookupVal) != Ordering::Greater {
            bestCol = Some(c);
        } else {
            break;
        }
    }
    match bestCol {
        Some(c) => EvalValue::Scalar(table[row0][c].clone()),
        None => EvalValue::fromError(ExcelError::Na),
    }
}

fn fnXlookup(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 3 || args.len() > 6 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let lookupVal = ctx.toScalar(evalExpr(&args[0], ctx));
    if let CellValue::Error(e) = lookupVal {
        return EvalValue::fromError(e);
    }
    let lookupArr = ctx.flattenValues(evalExpr(&args[1], ctx), true);
    let returnMat = match ctx.readMatrix(evalExpr(&args[2], ctx)) {
        Ok(m) => m,
        Err(e) => return EvalValue::fromError(e),
    };
    let matchMode = if args.len() >= 5 && !matches!(args[4], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[4], ctx))) {
            Ok(n) => n.trunc() as i32,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        0
    };
    let searchMode = if args.len() >= 6 && !matches!(args[5], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[5], ctx))) {
            Ok(n) => n.trunc() as i32,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        1
    };

    let foundIdx = matchIndexInSlice(&lookupVal, &lookupArr, matchMode, searchMode);
    match foundIdx {
        Some(idx) => {
            // 返回对应行或对应列
            if returnMat.len() == lookupArr.len() {
                let row = &returnMat[idx];
                if row.len() == 1 {
                    EvalValue::Scalar(row[0].clone())
                } else {
                    EvalValue::Array(vec![row.clone()])
                }
            } else if returnMat.len() == 1 && idx < returnMat[0].len() {
                EvalValue::Scalar(returnMat[0][idx].clone())
            } else {
                EvalValue::fromError(ExcelError::Value)
            }
        }
        None => {
            if args.len() >= 4 && !matches!(args[3], Expr::Omitted) {
                evalExpr(&args[3], ctx)
            } else {
                EvalValue::fromError(ExcelError::Na)
            }
        }
    }
}

fn matchIndexInSlice(
    target: &CellValue,
    slice: &[CellValue],
    matchMode: i32,
    searchMode: i32,
) -> Option<usize> {
    let indices: Vec<usize> = if searchMode == -1 {
        (0..slice.len()).rev().collect()
    } else {
        (0..slice.len()).collect()
    };

    match matchMode {
        0 => indices
            .into_iter()
            .find(|&i| exactOrWildcardEq(target, &slice[i], false)),
        2 => indices
            .into_iter()
            .find(|&i| exactOrWildcardEq(target, &slice[i], true)),
        -1 => {
            // 精确匹配，否则小于目标的最大值
            if let Some(exact) = indices
                .iter()
                .copied()
                .find(|&i| compareCellValues(&slice[i], target) == Ordering::Equal)
            {
                return Some(exact);
            }
            let mut best: Option<usize> = None;
            for i in indices {
                if compareCellValues(&slice[i], target) == Ordering::Less
                    && best.is_none_or(|b| compareCellValues(&slice[i], &slice[b]) == Ordering::Greater)
                {
                    best = Some(i);
                }
            }
            best
        }
        1 => {
            // 精确匹配，否则大于目标的最小值
            if let Some(exact) = indices
                .iter()
                .copied()
                .find(|&i| compareCellValues(&slice[i], target) == Ordering::Equal)
            {
                return Some(exact);
            }
            let mut best: Option<usize> = None;
            for i in indices {
                if compareCellValues(&slice[i], target) == Ordering::Greater
                    && best.is_none_or(|b| compareCellValues(&slice[i], &slice[b]) == Ordering::Less)
                {
                    best = Some(i);
                }
            }
            best
        }
        _ => None,
    }
}

fn fnIndex(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 2 || args.len() > 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let src = evalExpr(&args[0], ctx);
    let rowNum = if matches!(args[1], Expr::Omitted) {
        0i64
    } else {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
            Ok(n) => n.trunc() as i64,
            Err(e) => return EvalValue::fromError(e),
        }
    };
    let colNum = if args.len() == 3 && !matches!(args[2], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[2], ctx))) {
            Ok(n) => n.trunc() as i64,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        0i64
    };

    if rowNum < 0 || colNum < 0 {
        return EvalValue::fromError(ExcelError::Value);
    }

    if let EvalValue::Ref { sheetIndex, range } = src {
        let nrows = range.r1 - range.r0 + 1;
        let ncols = range.c1 - range.c0 + 1;
        // 一维水平区域只传 1 个索引时自动视作列号
        let (rIdx, cIdx) = if args.len() == 2 && nrows == 1 && ncols > 1 {
            (1i64, rowNum)
        } else {
            (rowNum, colNum)
        };
        if rIdx > nrows as i64 || cIdx > ncols as i64 {
            return EvalValue::fromError(ExcelError::Ref);
        }
        let (r0, r1) = if rIdx == 0 {
            (range.r0, range.r1)
        } else {
            let r = range.r0 + (rIdx - 1) as u32;
            (r, r)
        };
        let (c0, c1) = if cIdx == 0 {
            (range.c0, range.c1)
        } else {
            let c = range.c0 + (cIdx - 1) as u32;
            (c, c)
        };
        return EvalValue::Ref {
            sheetIndex,
            range: CellRange { r0, c0, r1, c1 },
        };
    }

    let mat = match ctx.readMatrix(src) {
        Ok(m) => m,
        Err(e) => return EvalValue::fromError(e),
    };
    let r = if rowNum == 0 { 0 } else { (rowNum - 1) as usize };
    let c = if colNum == 0 { 0 } else { (colNum - 1) as usize };
    mat.get(r)
        .and_then(|row| row.get(c))
        .cloned()
        .map(EvalValue::Scalar)
        .unwrap_or_else(|| EvalValue::fromError(ExcelError::Ref))
}

fn fnMatch(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 2 || args.len() > 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let lookupVal = ctx.toScalar(evalExpr(&args[0], ctx));
    if let CellValue::Error(e) = lookupVal {
        return EvalValue::fromError(e);
    }
    let arr = ctx.flattenValues(evalExpr(&args[1], ctx), true);
    let matchType = if args.len() == 3 && !matches!(args[2], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[2], ctx))) {
            Ok(n) => n.trunc() as i32,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        1
    };

    if matchType == 0 {
        for (i, item) in arr.iter().enumerate() {
            if exactOrWildcardEq(&lookupVal, item, true) {
                return EvalValue::fromNumber((i + 1) as f64);
            }
        }
        return EvalValue::fromError(ExcelError::Na);
    }
    if matchType > 0 {
        // 升序：最大 ≤ lookupVal
        let mut best: Option<usize> = None;
        for (i, item) in arr.iter().enumerate() {
            if matches!(item, CellValue::Empty) {
                continue;
            }
            if compareCellValues(item, &lookupVal) != Ordering::Greater {
                best = Some(i);
            } else {
                break;
            }
        }
        return best
            .map(|i| EvalValue::fromNumber((i + 1) as f64))
            .unwrap_or_else(|| EvalValue::fromError(ExcelError::Na));
    }
    // 降序：最小 ≥ lookupVal
    let mut best: Option<usize> = None;
    for (i, item) in arr.iter().enumerate() {
        if matches!(item, CellValue::Empty) {
            continue;
        }
        if compareCellValues(item, &lookupVal) != Ordering::Less {
            best = Some(i);
        } else {
            break;
        }
    }
    best.map(|i| EvalValue::fromNumber((i + 1) as f64))
        .unwrap_or_else(|| EvalValue::fromError(ExcelError::Na))
}

fn fnXmatch(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 2 || args.len() > 4 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let lookupVal = ctx.toScalar(evalExpr(&args[0], ctx));
    if let CellValue::Error(e) = lookupVal {
        return EvalValue::fromError(e);
    }
    let arr = ctx.flattenValues(evalExpr(&args[1], ctx), true);
    let matchMode = if args.len() >= 3 && !matches!(args[2], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[2], ctx))) {
            Ok(n) => n.trunc() as i32,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        0
    };
    let searchMode = if args.len() >= 4 && !matches!(args[3], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[3], ctx))) {
            Ok(n) => n.trunc() as i32,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        1
    };
    matchIndexInSlice(&lookupVal, &arr, matchMode, searchMode)
        .map(|i| EvalValue::fromNumber((i + 1) as f64))
        .unwrap_or_else(|| EvalValue::fromError(ExcelError::Na))
}

fn fnOffset(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 3 || args.len() > 5 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let EvalValue::Ref { sheetIndex, range } = evalExpr(&args[0], ctx) else {
        return EvalValue::fromError(ExcelError::Value);
    };
    let dRow = match coerceToNumber(&ctx.toScalar(evalExpr(&args[1], ctx))) {
        Ok(n) => n.trunc() as i64,
        Err(e) => return EvalValue::fromError(e),
    };
    let dCol = match coerceToNumber(&ctx.toScalar(evalExpr(&args[2], ctx))) {
        Ok(n) => n.trunc() as i64,
        Err(e) => return EvalValue::fromError(e),
    };
    let height = if args.len() >= 4 && !matches!(args[3], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[3], ctx))) {
            Ok(n) => n.trunc() as i64,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        (range.r1 - range.r0 + 1) as i64
    };
    let width = if args.len() >= 5 && !matches!(args[4], Expr::Omitted) {
        match coerceToNumber(&ctx.toScalar(evalExpr(&args[4], ctx))) {
            Ok(n) => n.trunc() as i64,
            Err(e) => return EvalValue::fromError(e),
        }
    } else {
        (range.c1 - range.c0 + 1) as i64
    };

    if height <= 0 || width <= 0 {
        return EvalValue::fromError(ExcelError::Ref);
    }
    let nr0 = range.r0 as i64 + dRow;
    let nc0 = range.c0 as i64 + dCol;
    let nr1 = nr0 + height - 1;
    let nc1 = nc0 + width - 1;
    if nr0 < 0 || nc0 < 0 || nr1 > 1_048_575 || nc1 > 16_383 {
        return EvalValue::fromError(ExcelError::Ref);
    }
    EvalValue::Ref {
        sheetIndex,
        range: CellRange {
            r0: nr0 as u32,
            c0: nc0 as u32,
            r1: nr1 as u32,
            c1: nc1 as u32,
        },
    }
}

fn fnIndirect(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.is_empty() || args.len() > 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let textVal = ctx.toScalar(evalExpr(&args[0], ctx));
    if let CellValue::Error(e) = textVal {
        return EvalValue::fromError(e);
    }
    let raw = coerceToText(&textVal);
    match parseIndirectRef(&raw, ctx) {
        Ok((sheetIndex, range)) => EvalValue::Ref { sheetIndex, range },
        Err(e) => EvalValue::fromError(e),
    }
}

fn fnRowCol(args: &[Expr], ctx: &EvalContext<'_>, isRow: bool) -> EvalValue {
    if args.is_empty() {
        return EvalValue::fromNumber(if isRow {
            (ctx.row + 1) as f64
        } else {
            (ctx.col + 1) as f64
        });
    }
    if args.len() != 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    match evalExpr(&args[0], ctx) {
        EvalValue::Ref { range, .. } => EvalValue::fromNumber(if isRow {
            (range.r0 + 1) as f64
        } else {
            (range.c0 + 1) as f64
        }),
        _ => EvalValue::fromError(ExcelError::Value),
    }
}

fn fnRowsCols(args: &[Expr], ctx: &EvalContext<'_>, isRows: bool) -> EvalValue {
    if args.len() != 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    match evalExpr(&args[0], ctx) {
        EvalValue::Ref { range, .. } => EvalValue::fromNumber(if isRows {
            (range.r1 - range.r0 + 1) as f64
        } else {
            (range.c1 - range.c0 + 1) as f64
        }),
        EvalValue::Array(rows) => EvalValue::fromNumber(if isRows {
            rows.len() as f64
        } else {
            rows.first().map(Vec::len).unwrap_or(0) as f64
        }),
        EvalValue::Scalar(CellValue::Error(e)) => EvalValue::fromError(e),
        EvalValue::Scalar(_) => EvalValue::fromNumber(1.0),
    }
}

fn fnChoose(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let idx = match coerceToNumber(&ctx.toScalar(evalExpr(&args[0], ctx))) {
        Ok(n) => n.trunc() as i64,
        Err(e) => return EvalValue::fromError(e),
    };
    if idx < 1 || idx as usize >= args.len() {
        return EvalValue::fromError(ExcelError::Value);
    }
    evalExpr(&args[idx as usize], ctx)
}

fn fnHyperlink(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.is_empty() || args.len() > 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    if args.len() == 2 && !matches!(args[1], Expr::Omitted) {
        evalExpr(&args[1], ctx)
    } else {
        evalExpr(&args[0], ctx)
    }
}
