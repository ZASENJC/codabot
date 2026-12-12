//! Excel 公式 Pratt 优先级解析器与静态依赖提取器（`docs/codaDocsExcelDesign.md` §3.1 & §3.2）。

use super::lexer::{Token, tokenize};
use crate::excel::grid::{
    CellRange, ExcelError, lettersToColIndex, parseCellRefDetailed,
};

/// 单元格坐标引用（保留绝对标志供重写参考）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellRefAst {
    pub sheet: Option<String>,
    pub row: u32,
    pub col: u32,
    pub absRow: bool,
    pub absCol: bool,
}

/// 区域引用（可跨工作表，含整行/整列）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeRefAst {
    pub sheet: Option<String>,
    pub range: CellRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Plus,
    Neg,
    Percent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Number(f64),
    String(String),
    Bool(bool),
    Error(ExcelError),
    CellRef(CellRefAst),
    RangeRef(RangeRefAst),
    Name(String),
    StructuredRef {
        table: String,
        specifier: String,
    },
    ExternalRef(String),
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
    /// 省略参数（如 `INDEX(A1:C3, , 2)` 中的空位）。
    Omitted,
}

/// 静态依赖摘要（用于 `graph.rs` O(公式数) 区域索引建图与 `CDE-D5` 未支持检测）。
#[derive(Debug, Clone, Default)]
pub struct FormulaStaticInfo {
    pub directCells: Vec<(Option<String>, u32, u32)>,
    pub ranges: Vec<(Option<String>, CellRange)>,
    pub structuredTables: Vec<String>,
    pub definedNames: Vec<String>,
    pub isVolatile: bool,
    pub hasExternalRef: bool,
    pub hasNetworkFunc: bool,
    pub unknownFunctions: Vec<String>,
}

const maxFormulaDepth: usize = 128;

/// 解析公式字符串为紧凑 AST。
pub fn parseFormula(raw: &str) -> Result<Expr, ExcelError> {
    let tokens = tokenize(raw)?;
    if tokens.is_empty() {
        return Ok(Expr::Number(0.0));
    }
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
        depth: 0,
    };
    let expr = parser.parseBp(0)?;
    if parser.pos < parser.tokens.len() {
        return Err(ExcelError::Value);
    }
    Ok(expr)
}

/// 遍历 AST 提取直接/区域依赖、易变性与不支持函数标记。
pub fn analyzeFormula(
    expr: &Expr,
    isSupportedFunc: &impl Fn(&str) -> bool,
) -> FormulaStaticInfo {
    let mut info = FormulaStaticInfo::default();
    collectInfo(expr, &mut info, isSupportedFunc, 0);
    info
}

fn collectInfo(
    expr: &Expr,
    info: &mut FormulaStaticInfo,
    isSupportedFunc: &impl Fn(&str) -> bool,
    depth: usize,
) {
    if depth >= maxFormulaDepth {
        return;
    }
    match expr {
        Expr::CellRef(c) => info.directCells.push((c.sheet.clone(), c.row, c.col)),
        Expr::RangeRef(r) => info.ranges.push((r.sheet.clone(), r.range)),
        Expr::Name(n) => info.definedNames.push(n.to_ascii_uppercase()),
        Expr::StructuredRef { table, .. } => {
            info.structuredTables.push(table.to_ascii_uppercase());
            info.isVolatile = true;
        }
        Expr::ExternalRef(_) => {
            info.hasExternalRef = true;
        }
        Expr::Unary { expr, .. } => collectInfo(expr, info, isSupportedFunc, depth + 1),
        Expr::Binary { left, right, .. } => {
            collectInfo(left, info, isSupportedFunc, depth + 1);
            collectInfo(right, info, isSupportedFunc, depth + 1);
        }
        Expr::Call { name, args } => {
            let upper = name.to_ascii_uppercase();
            if matches!(
                upper.as_str(),
                "TODAY" | "NOW" | "RAND" | "RANDBETWEEN" | "OFFSET" | "INDIRECT"
            ) {
                info.isVolatile = true;
            }
            if matches!(
                upper.as_str(),
                "WEBSERVICE" | "STOCKHISTORY" | "RTD" | "FILTERXML"
            ) {
                info.hasNetworkFunc = true;
            } else if !isSupportedFunc(&upper) {
                info.unknownFunctions.push(upper);
            }
            for arg in args {
                collectInfo(arg, info, isSupportedFunc, depth + 1);
            }
        }
        Expr::Number(_) | Expr::String(_) | Expr::Bool(_) | Expr::Error(_) | Expr::Omitted => {}
    }
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.pos)
    }

    fn peekAt(&self, offset: usize) -> Option<&'a Token> {
        self.tokens.get(self.pos + offset)
    }

    fn next(&mut self) -> Option<&'a Token> {
        let tok = self.tokens.get(self.pos)?;
        self.pos += 1;
        Some(tok)
    }

    fn parseBp(&mut self, minBp: u8) -> Result<Expr, ExcelError> {
        if self.depth >= maxFormulaDepth {
            return Err(ExcelError::Calc);
        }
        self.depth += 1;
        let res = self.parseBpInner(minBp);
        self.depth -= 1;
        res
    }

    fn parseBpInner(&mut self, minBp: u8) -> Result<Expr, ExcelError> {
        let mut lhs = self.parsePrefix()?;

        loop {
            // 后缀 `%`（最高优先级 90）
            if matches!(self.peek(), Some(Token::Percent)) {
                if 90 < minBp {
                    break;
                }
                self.next();
                lhs = Expr::Unary {
                    op: UnaryOp::Percent,
                    expr: Box::new(lhs),
                };
                continue;
            }

            let Some((op, lBp, rBp)) = self.peek().and_then(infixBindingPower) else {
                break;
            };
            if lBp < minBp {
                break;
            }
            self.next();
            let rhs = self.parseBp(rBp)?;
            lhs = Expr::Binary {
                op,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }

        Ok(lhs)
    }

    fn parsePrefix(&mut self) -> Result<Expr, ExcelError> {
        let Some(tok) = self.next() else {
            return Err(ExcelError::Value);
        };
        match tok {
            Token::Number(n) => {
                // 整行区域引用如 `1:10`
                if matches!(self.peek(), Some(Token::Colon))
                    && n.fract() == 0.0
                    && *n >= 1.0
                    && *n <= 1_048_576.0
                {
                    let r0 = (*n as u32) - 1;
                    self.next();
                    if let Some(Token::Number(n2)) = self.next()
                        && n2.fract() == 0.0
                        && *n2 >= 1.0
                        && *n2 <= 1_048_576.0
                    {
                        let r1 = (*n2 as u32) - 1;
                        return Ok(Expr::RangeRef(RangeRefAst {
                            sheet: None,
                            range: CellRange::normalized(r0, 0, r1, 16_383),
                        }));
                    }
                    return Err(ExcelError::Ref);
                }
                Ok(Expr::Number(*n))
            }
            Token::String(s) => Ok(Expr::String(s.clone())),
            Token::Bool(b) => Ok(Expr::Bool(*b)),
            Token::Error(e) => Ok(Expr::Error(*e)),
            Token::Plus => {
                let expr = self.parseBp(80)?;
                Ok(Expr::Unary {
                    op: UnaryOp::Plus,
                    expr: Box::new(expr),
                })
            }
            Token::Minus => {
                let expr = self.parseBp(80)?;
                Ok(Expr::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(expr),
                })
            }
            Token::LParen => {
                let inner = self.parseBp(0)?;
                match self.next() {
                    Some(Token::RParen) => Ok(inner),
                    _ => Err(ExcelError::Value),
                }
            }
            Token::ExternalRef(ext) => {
                // 消费后续 `!A1:B2`（外部工作簿引用整体标记为 ExternalRef，求值保留缓存值）
                let mut desc = ext.clone();
                if matches!(self.peek(), Some(Token::Bang)) {
                    self.next();
                    desc.push('!');
                    if let Some(Token::Ident(a)) = self.next() {
                        desc.push_str(a);
                        if matches!(self.peek(), Some(Token::Colon)) {
                            self.next();
                            desc.push(':');
                            if let Some(Token::Ident(b)) = self.next() {
                                desc.push_str(b);
                            }
                        }
                    }
                }
                Ok(Expr::ExternalRef(desc))
            }
            Token::StructuredRef { table, specifier } => Ok(Expr::StructuredRef {
                table: table.clone(),
                specifier: specifier.clone(),
            }),
            Token::QuotedSheet(sheetName) => {
                if !matches!(self.next(), Some(Token::Bang)) {
                    return Err(ExcelError::Ref);
                }
                self.parseSheetTargetRef(Some(sheetName.clone()))
            }
            Token::Ident(ident) => {
                // 1. 跨表引用：`Sheet1!A1` 或 `Sheet1!A1:B5`
                if matches!(self.peek(), Some(Token::Bang)) {
                    self.next();
                    return self.parseSheetTargetRef(Some(ident.clone()));
                }
                // 2. 函数调用：`SUM(...)`
                if matches!(self.peek(), Some(Token::LParen)) {
                    self.next();
                    let args = self.parseCallArgs()?;
                    return Ok(Expr::Call {
                        name: ident.to_ascii_uppercase(),
                        args,
                    });
                }
                // 3. 本地单元格 / 区域 / 整列引用或定义名称
                self.parseLocalIdentOrRange(None, ident)
            }
            _ => Err(ExcelError::Value),
        }
    }

    fn parseSheetTargetRef(&mut self, sheet: Option<String>) -> Result<Expr, ExcelError> {
        match self.next() {
            Some(Token::Ident(ident)) => self.parseLocalIdentOrRange(sheet, ident),
            Some(Token::Number(n)) if n.fract() == 0.0 && *n >= 1.0 => {
                let r0 = (*n as u32) - 1;
                if matches!(self.next(), Some(Token::Colon))
                    && let Some(Token::Number(n2)) = self.next()
                    && n2.fract() == 0.0
                    && *n2 >= 1.0
                {
                    let r1 = (*n2 as u32) - 1;
                    return Ok(Expr::RangeRef(RangeRefAst {
                        sheet,
                        range: CellRange::normalized(r0, 0, r1, 16_383),
                    }));
                }
                Err(ExcelError::Ref)
            }
            Some(Token::Error(e)) => Ok(Expr::Error(*e)),
            _ => Err(ExcelError::Ref),
        }
    }

    fn parseLocalIdentOrRange(
        &mut self,
        sheet: Option<String>,
        ident: &str,
    ) -> Result<Expr, ExcelError> {
        // 先检查是否是单元格坐标
        if let Some((r0, c0, absR, absC)) = parseCellRefDetailed(ident) {
            if matches!(self.peek(), Some(Token::Colon)) {
                self.next();
                if let Some(Token::Ident(rhsIdent)) = self.next()
                    && let Some((r1, c1, _, _)) = parseCellRefDetailed(rhsIdent)
                {
                    return Ok(Expr::RangeRef(RangeRefAst {
                        sheet,
                        range: CellRange::normalized(r0, c0, r1, c1),
                    }));
                }
                return Err(ExcelError::Ref);
            }
            return Ok(Expr::CellRef(CellRefAst {
                sheet,
                row: r0,
                col: c0,
                absRow: absR,
                absCol: absC,
            }));
        }

        // 整列引用如 `A:C` 或 `$B:$D`
        let cleanCol = ident.trim_start_matches('$');
        if matches!(self.peek(), Some(Token::Colon))
            && let Some(c0) = lettersToColIndex(cleanCol)
            && let Some(Token::Ident(rhsIdent)) = self.peekAt(1)
            && let Some(c1) = lettersToColIndex(rhsIdent.trim_start_matches('$'))
        {
            self.next();
            self.next();
            return Ok(Expr::RangeRef(RangeRefAst {
                sheet,
                range: CellRange::normalized(0, c0, 1_048_575, c1),
            }));
        }

        if sheet.is_some() {
            // 跨表定义名称
            return Ok(Expr::Name(ident.to_ascii_uppercase()));
        }
        Ok(Expr::Name(ident.to_ascii_uppercase()))
    }

    fn parseCallArgs(&mut self) -> Result<Vec<Expr>, ExcelError> {
        let mut args = Vec::new();
        if matches!(self.peek(), Some(Token::RParen)) {
            self.next();
            return Ok(args);
        }
        loop {
            if matches!(self.peek(), Some(Token::Comma)) {
                args.push(Expr::Omitted);
                self.next();
                continue;
            }
            if matches!(self.peek(), Some(Token::RParen)) {
                args.push(Expr::Omitted);
                self.next();
                break;
            }
            let arg = self.parseBp(0)?;
            args.push(arg);
            match self.peek() {
                Some(Token::Comma) => {
                    self.next();
                }
                Some(Token::RParen) => {
                    self.next();
                    break;
                }
                _ => return Err(ExcelError::Value),
            }
        }
        Ok(args)
    }
}

fn infixBindingPower(tok: &Token) -> Option<(BinaryOp, u8, u8)> {
    Some(match tok {
        // 比较运算符（最低优先级）
        Token::Eq => (BinaryOp::Eq, 10, 11),
        Token::Ne => (BinaryOp::Ne, 10, 11),
        Token::Lt => (BinaryOp::Lt, 10, 11),
        Token::Le => (BinaryOp::Le, 10, 11),
        Token::Gt => (BinaryOp::Gt, 10, 11),
        Token::Ge => (BinaryOp::Ge, 10, 11),
        // 字符串拼接 `&`
        Token::Amp => (BinaryOp::Concat, 20, 21),
        // 加减
        Token::Plus => (BinaryOp::Add, 30, 31),
        Token::Minus => (BinaryOp::Sub, 30, 31),
        // 乘除
        Token::Star => (BinaryOp::Mul, 40, 41),
        Token::Slash => (BinaryOp::Div, 40, 41),
        // 乘幂（左结合，符合 Excel 惯例）
        Token::Caret => (BinaryOp::Pow, 70, 71),
        _ => return None,
    })
}
