//! Excel 公式求值引擎与隐式类型转换规则（`docs/codaDocsExcelDesign.md` §3.2）。

use super::{
    functions,
    parser::{BinaryOp, Expr, UnaryOp, parseFormula},
};
use crate::excel::grid::{
    CellRange, CellValue, ExcelError, PackedCell, WorkbookModel, parseCellRef, parseRangeRef,
};
use std::cell::Cell;

/// 求值结果既可能是标量 `CellValue`，也可能是可供 `SUM`/`INDEX`/`MATCH`/`OFFSET` 消费的矩形区域引用。
#[derive(Debug, Clone)]
pub enum EvalValue {
    Scalar(CellValue),
    Ref {
        sheetIndex: usize,
        range: CellRange,
    },
    /// 内存中构造的 2D 数组（供 `OFFSET` / 运算结果等传递）。
    Array(Vec<Vec<CellValue>>),
}

impl EvalValue {
    pub fn fromNumber(n: f64) -> Self {
        if n.is_finite() {
            Self::Scalar(CellValue::Number(n))
        } else {
            Self::Scalar(CellValue::Error(ExcelError::Num))
        }
    }

    pub fn fromError(err: ExcelError) -> Self {
        Self::Scalar(CellValue::Error(err))
    }

    pub fn fromBool(b: bool) -> Self {
        Self::Scalar(CellValue::Bool(b))
    }

    pub fn fromText(s: impl Into<String>) -> Self {
        Self::Scalar(CellValue::Text(s.into()))
    }
}

/// 求值上下文（当前求值格坐标 + 递归深度保护 + 动态未支持/外部标志）。
pub struct EvalContext<'a> {
    pub workbook: &'a WorkbookModel,
    pub sheetIndex: usize,
    pub row: u32,
    pub col: u32,
    pub depth: Cell<u32>,
    pub hitUncalculated: Cell<bool>,
}

impl<'a> EvalContext<'a> {
    pub fn new(workbook: &'a WorkbookModel, sheetIndex: usize, row: u32, col: u32) -> Self {
        Self {
            workbook,
            sheetIndex,
            row,
            col,
            depth: Cell::new(0),
            hitUncalculated: Cell::new(false),
        }
    }

    pub fn resolveSheetIndex(&self, sheetName: Option<&str>) -> Result<usize, ExcelError> {
        let Some(name) = sheetName else {
            return Ok(self.sheetIndex);
        };
        self.workbook
            .sheets
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(name))
            .ok_or(ExcelError::Ref)
    }

    pub fn getCellValue(&self, sheetIdx: usize, r: u32, c: u32) -> CellValue {
        let Some(sheet) = self.workbook.sheets.get(sheetIdx) else {
            return CellValue::Error(ExcelError::Ref);
        };
        sheet.getCell(r, c).unpack(&self.workbook.strings)
    }

    pub fn getPackedCell(&self, sheetIdx: usize, r: u32, c: u32) -> PackedCell {
        self.workbook
            .sheets
            .get(sheetIdx)
            .map(|s| s.getCell(r, c))
            .unwrap_or_else(PackedCell::empty)
    }

    /// 裁剪区域至工作表有效边界（处理整列 `A:A` / 整行 `1:1` 避免遍历 104 万空行）。
    pub fn effectiveRange(&self, sheetIdx: usize, range: CellRange) -> CellRange {
        let Some(sheet) = self.workbook.sheets.get(sheetIdx) else {
            return range;
        };
        if !sheet.hasAnyCell {
            return CellRange {
                r0: range.r0,
                c0: range.c0,
                r1: range.r0,
                c1: range.c0,
            };
        }
        let maxR = if range.r1 >= 1_000_000 {
            sheet.maxRow.max(range.r0)
        } else {
            range.r1
        };
        let maxC = if range.c1 >= 16_000 {
            sheet.maxCol.max(range.c0)
        } else {
            range.c1
        };
        CellRange {
            r0: range.r0,
            c0: range.c0,
            r1: maxR.min(range.r1),
            c1: maxC.min(range.c1),
        }
    }

    /// 按标量求值（隐式交集 / 单格解包）。
    pub fn toScalar(&self, val: EvalValue) -> CellValue {
        match val {
            EvalValue::Scalar(v) => v,
            EvalValue::Ref { sheetIndex, range } => {
                if range.r0 == range.r1 && range.c0 == range.c1 {
                    return self.getCellValue(sheetIndex, range.r0, range.c0);
                }
                // Excel 隐式交集：同列单列取当前行，同行单行取当前列，否则取左上角
                if range.c0 == range.c1 && self.row >= range.r0 && self.row <= range.r1 {
                    self.getCellValue(sheetIndex, self.row, range.c0)
                } else if range.r0 == range.r1 && self.col >= range.c0 && self.col <= range.c1 {
                    self.getCellValue(sheetIndex, range.r0, self.col)
                } else {
                    self.getCellValue(sheetIndex, range.r0, range.c0)
                }
            }
            EvalValue::Array(rows) => rows
                .first()
                .and_then(|r| r.first())
                .cloned()
                .unwrap_or(CellValue::Empty),
        }
    }

    /// 展开为扁平值列表（供 `SUM`/`AVERAGE`/`MAX`/`MIN`/`COUNT` 等聚合函数使用）。
    pub fn flattenValues(&self, val: EvalValue, includeEmpty: bool) -> Vec<CellValue> {
        match val {
            EvalValue::Scalar(v) => vec![v],
            EvalValue::Array(rows) => rows.into_iter().flatten().collect(),
            EvalValue::Ref { sheetIndex, range } => {
                let eff = self.effectiveRange(sheetIndex, range);
                let Some(sheet) = self.workbook.sheets.get(sheetIndex) else {
                    return vec![CellValue::Error(ExcelError::Ref)];
                };
                if !includeEmpty {
                    let mut out = Vec::new();
                    sheet.iterRangeNonEmpty(eff.r0, eff.r1, eff.c0, eff.c1, |_, _, cell| {
                        let v = cell.unpack(&self.workbook.strings);
                        if !matches!(v, CellValue::Empty) {
                            out.push(v);
                        }
                    });
                    return out;
                }
                let cellCount = (eff.r1 - eff.r0 + 1) as usize * (eff.c1 - eff.c0 + 1) as usize;
                let cappedRows = if cellCount > 200_000 {
                    eff.r0 + (200_000 / (eff.c1 - eff.c0 + 1).max(1) as usize) as u32
                } else {
                    eff.r1
                };
                let mut out = Vec::with_capacity(cellCount.min(200_000));
                for r in eff.r0..=cappedRows {
                    for c in eff.c0..=eff.c1 {
                        out.push(self.getCellValue(sheetIndex, r, c));
                    }
                }
                out
            }
        }
    }

    /// 读取 2D 区域值矩阵（供 `VLOOKUP`/`HLOOKUP`/`INDEX`/`MATCH`/`SUMPRODUCT` 等使用）。
    pub fn readMatrix(&self, val: EvalValue) -> Result<Vec<Vec<CellValue>>, ExcelError> {
        match val {
            EvalValue::Scalar(CellValue::Error(e)) => Err(e),
            EvalValue::Scalar(v) => Ok(vec![vec![v]]),
            EvalValue::Array(rows) => Ok(rows),
            EvalValue::Ref { sheetIndex, range } => {
                let eff = self.effectiveRange(sheetIndex, range);
                let nrows = (eff.r1 - eff.r0 + 1) as usize;
                let ncols = (eff.c1 - eff.c0 + 1) as usize;
                if nrows.saturating_mul(ncols) > 500_000 {
                    return Err(ExcelError::Num);
                }
                let mut rows = Vec::with_capacity(nrows);
                for r in eff.r0..=eff.r1 {
                    let mut row = Vec::with_capacity(ncols);
                    for c in eff.c0..=eff.c1 {
                        row.push(self.getCellValue(sheetIndex, r, c));
                    }
                    rows.push(row);
                }
                Ok(rows)
            }
        }
    }
}

/// 顶层表达式求值入口。
pub fn evalExpr(expr: &Expr, ctx: &EvalContext<'_>) -> EvalValue {
    let cur = ctx.depth.get();
    if cur > 64 {
        return EvalValue::fromError(ExcelError::Calc);
    }
    ctx.depth.set(cur + 1);
    let res = evalExprInner(expr, ctx);
    ctx.depth.set(cur);
    res
}

fn evalExprInner(expr: &Expr, ctx: &EvalContext<'_>) -> EvalValue {
    match expr {
        Expr::Number(n) => EvalValue::fromNumber(*n),
        Expr::String(s) => EvalValue::fromText(s.clone()),
        Expr::Bool(b) => EvalValue::fromBool(*b),
        Expr::Error(e) => EvalValue::fromError(*e),
        Expr::Omitted => EvalValue::Scalar(CellValue::Empty),
        Expr::ExternalRef(_) => {
            ctx.hitUncalculated.set(true);
            EvalValue::fromError(ExcelError::Ref)
        }
        Expr::CellRef(c) => match ctx.resolveSheetIndex(c.sheet.as_deref()) {
            Ok(sheetIndex) => EvalValue::Ref {
                sheetIndex,
                range: CellRange {
                    r0: c.row,
                    c0: c.col,
                    r1: c.row,
                    c1: c.col,
                },
            },
            Err(e) => EvalValue::fromError(e),
        },
        Expr::RangeRef(r) => match ctx.resolveSheetIndex(r.sheet.as_deref()) {
            Ok(sheetIndex) => EvalValue::Ref {
                sheetIndex,
                range: r.range,
            },
            Err(e) => EvalValue::fromError(e),
        },
        Expr::Name(name) => {
            let key = name.to_ascii_uppercase();
            if let Some(defExpr) = ctx.workbook.definedNames.get(&key) {
                match parseFormula(defExpr) {
                    Ok(ast) => evalExpr(&ast, ctx),
                    Err(e) => EvalValue::fromError(e),
                }
            } else {
                EvalValue::fromError(ExcelError::Name)
            }
        }
        Expr::StructuredRef { table, specifier } => {
            resolveStructuredRef(table, specifier, ctx)
        }
        Expr::Unary { op, expr } => {
            let v = ctx.toScalar(evalExpr(expr, ctx));
            match coerceToNumber(&v) {
                Ok(n) => match op {
                    UnaryOp::Plus => EvalValue::fromNumber(n),
                    UnaryOp::Neg => EvalValue::fromNumber(-n),
                    UnaryOp::Percent => EvalValue::fromNumber(n / 100.0),
                },
                Err(e) => EvalValue::fromError(e),
            }
        }
        Expr::Binary { op, left, right } => {
            let lv = ctx.toScalar(evalExpr(left, ctx));
            let rv = ctx.toScalar(evalExpr(right, ctx));
            evalBinary(*op, &lv, &rv)
        }
        Expr::Call { name, args } => functions::evalFunction(name, args, ctx),
    }
}

fn resolveStructuredRef(table: &str, specifier: &str, ctx: &EvalContext<'_>) -> EvalValue {
    let Some(tbl) = ctx
        .workbook
        .tables
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(table))
    else {
        return EvalValue::fromError(ExcelError::Name);
    };
    let clean = specifier.trim().trim_matches(['[', ']']);
    let dataR0 = tbl.range.r0 + tbl.headerRows;
    let dataR1 = tbl.range.r1.saturating_sub(tbl.totalsRows);
    if clean.eq_ignore_ascii_case("#All") {
        return EvalValue::Ref {
            sheetIndex: tbl.sheetIndex,
            range: tbl.range,
        };
    }
    if clean.eq_ignore_ascii_case("#Data") || clean.is_empty() {
        return EvalValue::Ref {
            sheetIndex: tbl.sheetIndex,
            range: CellRange::normalized(dataR0, tbl.range.c0, dataR1, tbl.range.c1),
        };
    }
    let isThisRow = clean.starts_with('@');
    let colName = clean.trim_start_matches('@').trim();
    if let Some(colIdx) = tbl
        .columns
        .iter()
        .position(|c| c.eq_ignore_ascii_case(colName))
    {
        let c = tbl.range.c0 + colIdx as u32;
        if isThisRow {
            return EvalValue::Ref {
                sheetIndex: tbl.sheetIndex,
                range: CellRange {
                    r0: ctx.row,
                    c0: c,
                    r1: ctx.row,
                    c1: c,
                },
            };
        }
        return EvalValue::Ref {
            sheetIndex: tbl.sheetIndex,
            range: CellRange::normalized(dataR0, c, dataR1, c),
        };
    }
    EvalValue::fromError(ExcelError::Ref)
}

fn evalBinary(op: BinaryOp, lv: &CellValue, rv: &CellValue) -> EvalValue {
    if let CellValue::Error(e) = lv {
        return EvalValue::fromError(*e);
    }
    if let CellValue::Error(e) = rv {
        return EvalValue::fromError(*e);
    }

    match op {
        BinaryOp::Concat => {
            let ls = coerceToText(lv);
            let rs = coerceToText(rv);
            EvalValue::fromText(format!("{ls}{rs}"))
        }
        BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
            let ord = compareCellValues(lv, rv);
            let res = match op {
                BinaryOp::Eq => ord == std::cmp::Ordering::Equal,
                BinaryOp::Ne => ord != std::cmp::Ordering::Equal,
                BinaryOp::Lt => ord == std::cmp::Ordering::Less,
                BinaryOp::Le => ord != std::cmp::Ordering::Greater,
                BinaryOp::Gt => ord == std::cmp::Ordering::Greater,
                BinaryOp::Ge => ord != std::cmp::Ordering::Less,
                _ => false,
            };
            EvalValue::fromBool(res)
        }
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Pow => {
            let a = match coerceToNumber(lv) {
                Ok(n) => n,
                Err(e) => return EvalValue::fromError(e),
            };
            let b = match coerceToNumber(rv) {
                Ok(n) => n,
                Err(e) => return EvalValue::fromError(e),
            };
            let val = match op {
                BinaryOp::Add => a + b,
                BinaryOp::Sub => a - b,
                BinaryOp::Mul => a * b,
                BinaryOp::Div => {
                    if b == 0.0 {
                        return EvalValue::fromError(ExcelError::Div0);
                    }
                    a / b
                }
                BinaryOp::Pow => {
                    if a == 0.0 && b == 0.0 {
                        return EvalValue::fromError(ExcelError::Num);
                    }
                    a.powf(b)
                }
                _ => 0.0,
            };
            EvalValue::fromNumber(val)
        }
    }
}

/// Excel 算术上下文隐式转数字（空 → 0，布尔 → 1/0，可解析数字字符串 → 数字，否则 `#VALUE!`）。
pub fn coerceToNumber(v: &CellValue) -> Result<f64, ExcelError> {
    match v {
        CellValue::Empty => Ok(0.0),
        CellValue::Number(n) => Ok(*n),
        CellValue::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        CellValue::Text(s) => parseExcelNumberText(s).ok_or(ExcelError::Value),
        CellValue::Error(e) => Err(*e),
    }
}

/// 尝试将数字字符串（含千分位、百分号）解析为 `f64`。
pub fn parseExcelNumberText(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(pct) = s.strip_suffix('%') {
        let clean = pct.trim().replace(',', "");
        return clean.parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| n / 100.0);
    }
    let clean = s.replace(',', "");
    clean.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Excel 逻辑上下文隐式转布尔。
pub fn coerceToBool(v: &CellValue) -> Result<bool, ExcelError> {
    match v {
        CellValue::Empty => Ok(false),
        CellValue::Bool(b) => Ok(*b),
        CellValue::Number(n) => Ok(*n != 0.0),
        CellValue::Text(s) => {
            if s.eq_ignore_ascii_case("TRUE") {
                Ok(true)
            } else if s.eq_ignore_ascii_case("FALSE") {
                Ok(false)
            } else {
                Err(ExcelError::Value)
            }
        }
        CellValue::Error(e) => Err(*e),
    }
}

/// Excel 文本上下文隐式转字符串。
pub fn coerceToText(v: &CellValue) -> String {
    match v {
        CellValue::Empty => String::new(),
        CellValue::Number(n) => crate::excel::numFmt::formatGeneralNumber(*n),
        CellValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_owned(),
        CellValue::Text(s) => s.clone(),
        CellValue::Error(e) => e.asStr().to_owned(),
    }
}

/// Excel 值比较顺序：数字 < 文本（大小写不敏感） < 布尔；空值与对方类型对齐（与数字比作 0，与文本比作 ""，与布尔比作 FALSE）。
pub fn compareCellValues(a: &CellValue, b: &CellValue) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (CellValue::Empty, CellValue::Empty) => Ordering::Equal,
        (CellValue::Empty, CellValue::Number(y)) => floatOrd(0.0, *y),
        (CellValue::Number(x), CellValue::Empty) => floatOrd(*x, 0.0),
        (CellValue::Empty, CellValue::Text(y)) => "".cmp(y.as_str()),
        (CellValue::Text(x), CellValue::Empty) => x.as_str().cmp(""),
        (CellValue::Empty, CellValue::Bool(y)) => false.cmp(y),
        (CellValue::Bool(x), CellValue::Empty) => x.cmp(&false),
        (CellValue::Number(x), CellValue::Number(y)) => floatOrd(*x, *y),
        (CellValue::Text(x), CellValue::Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        (CellValue::Bool(x), CellValue::Bool(y)) => x.cmp(y),
        (CellValue::Number(_), CellValue::Text(_)) => Ordering::Less,
        (CellValue::Text(_), CellValue::Number(_)) => Ordering::Greater,
        (CellValue::Number(_), CellValue::Bool(_)) => Ordering::Less,
        (CellValue::Bool(_), CellValue::Number(_)) => Ordering::Greater,
        (CellValue::Text(_), CellValue::Bool(_)) => Ordering::Less,
        (CellValue::Bool(_), CellValue::Text(_)) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

fn floatOrd(a: f64, b: f64) -> std::cmp::Ordering {
    if (a - b).abs() < 1e-12 {
        std::cmp::Ordering::Equal
    } else {
        a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
    }
}

/// Excel 通配符匹配（`*` 任意串、`?` 单字符、`~` 转义，大小写不敏感）。
pub fn wildcardMatch(pattern: &str, text: &str) -> bool {
    let pChars: Vec<char> = pattern.to_lowercase().chars().collect();
    let tChars: Vec<char> = text.to_lowercase().chars().collect();
    wildcardRec(&pChars, &tChars)
}

fn wildcardRec(p: &[char], t: &[char]) -> bool {
    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut starP: Option<usize> = None;
    let mut starT = 0usize;

    while ti < t.len() {
        if pi < p.len() && p[pi] == '~' && pi + 1 < p.len() {
            if p[pi + 1] == t[ti] {
                pi += 2;
                ti += 1;
            } else if let Some(sp) = starP {
                pi = sp + 1;
                starT += 1;
                ti = starT;
            } else {
                return false;
            }
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            starP = Some(pi);
            starT = ti;
            pi += 1;
        } else if let Some(sp) = starP {
            pi = sp + 1;
            starT += 1;
            ti = starT;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// `SUMIF` / `COUNTIF` / `AVERAGEIF` / `*IFS` 条件匹配器。
pub fn matchesCriteria(val: &CellValue, criteria: &CellValue) -> bool {
    match criteria {
        CellValue::Empty => matches!(val, CellValue::Empty)
            || matches!(val, CellValue::Number(n) if *n == 0.0),
        CellValue::Number(cn) => match val {
            CellValue::Number(vn) => (*vn - *cn).abs() < 1e-12,
            CellValue::Text(s) => parseExcelNumberText(s).is_some_and(|vn| (vn - *cn).abs() < 1e-12),
            _ => false,
        },
        CellValue::Bool(cb) => matches!(val, CellValue::Bool(vb) if vb == cb),
        CellValue::Error(ce) => matches!(val, CellValue::Error(ve) if ve == ce),
        CellValue::Text(raw) => {
            let s = raw.as_str();
            if let Some(rest) = s.strip_prefix(">=") {
                return compareWithParsed(val, rest, |o| o != std::cmp::Ordering::Less);
            }
            if let Some(rest) = s.strip_prefix("<=") {
                return compareWithParsed(val, rest, |o| o != std::cmp::Ordering::Greater);
            }
            if let Some(rest) = s.strip_prefix("<>") {
                if rest.is_empty() {
                    return !matches!(val, CellValue::Empty);
                }
                return !matchesCriteria(val, &parseCriteriaAtom(rest));
            }
            if let Some(rest) = s.strip_prefix('>') {
                return compareWithParsed(val, rest, |o| o == std::cmp::Ordering::Greater);
            }
            if let Some(rest) = s.strip_prefix('<') {
                return compareWithParsed(val, rest, |o| o == std::cmp::Ordering::Less);
            }
            if let Some(rest) = s.strip_prefix('=') {
                if rest.is_empty() {
                    return matches!(val, CellValue::Empty);
                }
                return matchesCriteria(val, &parseCriteriaAtom(rest));
            }
            // 纯文本或数字文本匹配（含通配符）
            if let Some(cn) = parseExcelNumberText(s)
                && let CellValue::Number(vn) = val
            {
                return (*vn - cn).abs() < 1e-12;
            }
            let textVal = coerceToText(val);
            wildcardMatch(s, &textVal)
        }
    }
}

fn parseCriteriaAtom(raw: &str) -> CellValue {
    if let Some(n) = parseExcelNumberText(raw) {
        CellValue::Number(n)
    } else if raw.eq_ignore_ascii_case("TRUE") {
        CellValue::Bool(true)
    } else if raw.eq_ignore_ascii_case("FALSE") {
        CellValue::Bool(false)
    } else {
        CellValue::Text(raw.to_owned())
    }
}

fn compareWithParsed(
    val: &CellValue,
    rhsStr: &str,
    pred: impl FnOnce(std::cmp::Ordering) -> bool,
) -> bool {
    if matches!(val, CellValue::Empty) {
        return false;
    }
    if let Some(rn) = parseExcelNumberText(rhsStr) {
        if let CellValue::Number(vn) = val {
            return pred(floatOrd(*vn, rn));
        }
        return false;
    }
    if let CellValue::Text(vt) = val {
        return pred(vt.to_lowercase().cmp(&rhsStr.to_lowercase()));
    }
    false
}

/// 解析 `INDIRECT` 传入的 A1 文本引用（支持可选工作表名 `Sheet2!A1:B3`）。
pub fn parseIndirectRef(raw: &str, ctx: &EvalContext<'_>) -> Result<(usize, CellRange), ExcelError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ExcelError::Ref);
    }
    let (sheetOpt, refPart) = if let Some((sPart, rPart)) = trimmed.split_once('!') {
        let cleanSheet = sPart.trim().trim_matches('\'').replace("''", "'");
        (Some(cleanSheet), rPart.trim())
    } else {
        (None, trimmed)
    };
    let sheetIdx = ctx.resolveSheetIndex(sheetOpt.as_deref())?;
    if let Some(rng) = parseRangeRef(refPart) {
        return Ok((sheetIdx, rng));
    }
    if let Some((r, c)) = parseCellRef(refPart) {
        return Ok((
            sheetIdx,
            CellRange {
                r0: r,
                c0: c,
                r1: r,
                c1: c,
            },
        ));
    }
    Err(ExcelError::Ref)
}
