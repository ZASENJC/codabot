//! 逻辑与信息类 P0 函数（17 个）：
//! `IF`, `IFS`, `IFERROR`, `IFNA`, `AND`, `OR`, `NOT`, `XOR`, `SWITCH`, `TRUE`, `FALSE`,
//! `ISBLANK`, `ISERROR`, `ISNA`, `ISNUMBER`, `ISTEXT`, `ISFORMULA`.

use crate::{
    excel::grid::{CellValue, ExcelError},
    formula::{
        eval::{EvalContext, EvalValue, coerceToBool, compareCellValues, evalExpr},
        parser::Expr,
    },
};

pub fn evalLogic(name: &str, args: &[Expr], ctx: &EvalContext<'_>) -> Option<EvalValue> {
    Some(match name {
        "IF" => fnIf(args, ctx),
        "IFS" => fnIfs(args, ctx),
        "IFERROR" => fnIfError(args, ctx, false),
        "IFNA" => fnIfError(args, ctx, true),
        "AND" => fnLogicalFold(args, ctx, LogicalOp::And),
        "OR" => fnLogicalFold(args, ctx, LogicalOp::Or),
        "XOR" => fnLogicalFold(args, ctx, LogicalOp::Xor),
        "NOT" => fnNot(args, ctx),
        "SWITCH" => fnSwitch(args, ctx),
        "TRUE" => {
            if args.is_empty() {
                EvalValue::fromBool(true)
            } else {
                EvalValue::fromError(ExcelError::Value)
            }
        }
        "FALSE" => {
            if args.is_empty() {
                EvalValue::fromBool(false)
            } else {
                EvalValue::fromError(ExcelError::Value)
            }
        }
        "ISBLANK" => fnIsCheck(args, ctx, |v| matches!(v, CellValue::Empty)),
        "ISERROR" => fnIsCheck(args, ctx, |v| matches!(v, CellValue::Error(_))),
        "ISNA" => fnIsCheck(args, ctx, |v| matches!(v, CellValue::Error(ExcelError::Na))),
        "ISNUMBER" => fnIsCheck(args, ctx, |v| matches!(v, CellValue::Number(_))),
        "ISTEXT" => fnIsCheck(args, ctx, |v| matches!(v, CellValue::Text(_))),
        "ISFORMULA" => fnIsFormula(args, ctx),
        _ => return None,
    })
}

fn fnIf(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 2 || args.len() > 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let condScalar = ctx.toScalar(evalExpr(&args[0], ctx));
    let cond = match coerceToBool(&condScalar) {
        Ok(b) => b,
        Err(e) => return EvalValue::fromError(e),
    };
    if cond {
        evalExpr(&args[1], ctx)
    } else if args.len() == 3 && !matches!(args[2], Expr::Omitted) {
        evalExpr(&args[2], ctx)
    } else {
        EvalValue::fromBool(false)
    }
}

fn fnIfs(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 2 || !args.len().is_multiple_of(2) {
        return EvalValue::fromError(ExcelError::Value);
    }
    let mut i = 0;
    while i + 1 < args.len() {
        let condScalar = ctx.toScalar(evalExpr(&args[i], ctx));
        match coerceToBool(&condScalar) {
            Ok(true) => return evalExpr(&args[i + 1], ctx),
            Ok(false) => {}
            Err(e) => return EvalValue::fromError(e),
        }
        i += 2;
    }
    EvalValue::fromError(ExcelError::Na)
}

fn fnIfError(args: &[Expr], ctx: &EvalContext<'_>, onlyNa: bool) -> EvalValue {
    if args.len() != 2 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let primary = evalExpr(&args[0], ctx);
    let scalar = ctx.toScalar(primary.clone());
    let shouldFallback = if onlyNa {
        matches!(scalar, CellValue::Error(ExcelError::Na))
    } else {
        matches!(scalar, CellValue::Error(_))
    };
    if shouldFallback {
        evalExpr(&args[1], ctx)
    } else {
        primary
    }
}

#[derive(Clone, Copy)]
enum LogicalOp {
    And,
    Or,
    Xor,
}

fn fnLogicalFold(args: &[Expr], ctx: &EvalContext<'_>, op: LogicalOp) -> EvalValue {
    if args.is_empty() {
        return EvalValue::fromError(ExcelError::Value);
    }
    let mut bools = Vec::new();
    for arg in args {
        let val = evalExpr(arg, ctx);
        match val {
            EvalValue::Scalar(v) => match coerceToBool(&v) {
                Ok(b) => bools.push(b),
                Err(e) => return EvalValue::fromError(e),
            },
            other => {
                for item in ctx.flattenValues(other, false) {
                    match item {
                        CellValue::Error(e) => return EvalValue::fromError(e),
                        CellValue::Bool(b) => bools.push(b),
                        CellValue::Number(n) => bools.push(n != 0.0),
                        _ => {}
                    }
                }
            }
        }
    }
    if bools.is_empty() {
        return EvalValue::fromError(ExcelError::Value);
    }
    let res = match op {
        LogicalOp::And => bools.into_iter().all(|b| b),
        LogicalOp::Or => bools.into_iter().any(|b| b),
        LogicalOp::Xor => bools.into_iter().filter(|&b| b).count() % 2 == 1,
    };
    EvalValue::fromBool(res)
}

fn fnNot(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    match coerceToBool(&ctx.toScalar(evalExpr(&args[0], ctx))) {
        Ok(b) => EvalValue::fromBool(!b),
        Err(e) => EvalValue::fromError(e),
    }
}

fn fnSwitch(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() < 3 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let target = ctx.toScalar(evalExpr(&args[0], ctx));
    if let CellValue::Error(e) = target {
        return EvalValue::fromError(e);
    }
    let mut i = 1;
    while i + 1 < args.len() {
        let cand = ctx.toScalar(evalExpr(&args[i], ctx));
        if !matches!(cand, CellValue::Error(_))
            && compareCellValues(&target, &cand) == std::cmp::Ordering::Equal
        {
            return evalExpr(&args[i + 1], ctx);
        }
        i += 2;
    }
    if i < args.len() {
        evalExpr(&args[i], ctx)
    } else {
        EvalValue::fromError(ExcelError::Na)
    }
}

fn fnIsCheck(
    args: &[Expr],
    ctx: &EvalContext<'_>,
    pred: impl FnOnce(&CellValue) -> bool,
) -> EvalValue {
    if args.len() != 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    let v = ctx.toScalar(evalExpr(&args[0], ctx));
    EvalValue::fromBool(pred(&v))
}

fn fnIsFormula(args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    if args.len() != 1 {
        return EvalValue::fromError(ExcelError::Value);
    }
    match evalExpr(&args[0], ctx) {
        EvalValue::Ref { sheetIndex, range } => {
            let cell = ctx.getPackedCell(sheetIndex, range.r0, range.c0);
            EvalValue::fromBool(cell.formula.is_some())
        }
        _ => EvalValue::fromError(ExcelError::Value),
    }
}
