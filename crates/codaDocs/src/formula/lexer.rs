//! Excel 公式词法分析器（`docs/codaDocsExcelDesign.md` §2.1 & §3.2）。
//!
//! 支持：数字（含科学计数）、双引号字符串（`""` 转义）、布尔、Excel 错误字面量、
//! 单元格与区域引用、整行/整列引用、跨表引用（含带单引号工作表名与 `''` 转义）、
//! 外部工作簿引用标记（`[1]Sheet1!A1`）、结构化表格引用（`Sales[Amount]`）、
//! 定义名称与 `_xlfn.` / `_xlws.` 函数前缀剥离。

use crate::excel::grid::ExcelError;

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Number(f64),
    String(String),
    Bool(bool),
    Error(ExcelError),
    /// 纯标识符（函数名、单元格坐标、列字母、定义名称等）。
    Ident(String),
    /// 单引号包裹的工作表名（已反转义 `''` → `'`）。
    QuotedSheet(String),
    /// 外部工作簿引用前缀（如 `[1]Sheet1`），求值阶段按 `CDE-D5` 标记为 `uncalculated`。
    ExternalRef(String),
    /// 结构化表格列引用（如 `Table1[Amount]` 或 `Table1[@Amount]`）。
    StructuredRef {
        table: String,
        specifier: String,
    },
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Amp,
    Percent,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    LParen,
    RParen,
    Comma,
    Colon,
    Bang,
}

pub fn tokenize(raw: &str) -> Result<Vec<Token>, ExcelError> {
    let input = raw.trim().strip_prefix('=').unwrap_or(raw.trim());
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut tokens = Vec::new();

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        // 字符串字面量 `"..."`
        if b == b'"' {
            i += 1;
            let mut buf = String::new();
            let mut closed = false;
            while i < len {
                let ch = input[i..].chars().next().unwrap();
                i += ch.len_utf8();
                if ch == '"' {
                    if i < len && bytes[i] == b'"' {
                        buf.push('"');
                        i += 1;
                    } else {
                        closed = true;
                        break;
                    }
                } else {
                    buf.push(ch);
                }
            }
            if !closed {
                return Err(ExcelError::Value);
            }
            tokens.push(Token::String(buf));
            continue;
        }

        // 单引号工作表名或外部引用 `'...'`
        if b == b'\'' {
            i += 1;
            let mut buf = String::new();
            let mut closed = false;
            while i < len {
                let ch = input[i..].chars().next().unwrap();
                i += ch.len_utf8();
                if ch == '\'' {
                    if i < len && bytes[i] == b'\'' {
                        buf.push('\'');
                        i += 1;
                    } else {
                        closed = true;
                        break;
                    }
                } else {
                    buf.push(ch);
                }
            }
            if !closed {
                return Err(ExcelError::Value);
            }
            if buf.starts_with('[') && buf.contains(']') {
                tokens.push(Token::ExternalRef(buf));
            } else {
                tokens.push(Token::QuotedSheet(buf));
            }
            continue;
        }

        // 未加单引号的外部工作簿引用 `[1]Sheet1!...`
        if b == b'[' {
            let start = i;
            if let Some(relClose) = input[i..].find(']') {
                let mut end = i + relClose + 1;
                while end < len
                    && (bytes[end].is_ascii_alphanumeric()
                        || bytes[end] == b'_'
                        || bytes[end] == b'.'
                        || bytes[end] >= 0x80)
                {
                    let ch = input[end..].chars().next().unwrap();
                    end += ch.len_utf8();
                }
                tokens.push(Token::ExternalRef(input[start..end].to_owned()));
                i = end;
                continue;
            }
            return Err(ExcelError::Value);
        }

        // Excel 错误字面量 `#DIV/0!` / `#N/A` / `#REF!` 等
        if b == b'#' {
            let start = i;
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b'/' | b'!' | b'?'))
            {
                let ch = bytes[i];
                i += 1;
                if ch == b'!' || ch == b'?' {
                    break;
                }
            }
            let lit = &input[start..i];
            if let Some(err) = ExcelError::fromStr(lit) {
                tokens.push(Token::Error(err));
                continue;
            }
            return Err(ExcelError::Name);
        }

        // 数字字面量（含小数与科学计数）
        if b.is_ascii_digit() || (b == b'.' && i + 1 < len && bytes[i + 1].is_ascii_digit()) {
            let start = i;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i < len && bytes[i] == b'.' {
                i += 1;
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
                let save = i;
                i += 1;
                if i < len && (bytes[i] == b'+' || bytes[i] == b'-') {
                    i += 1;
                }
                let expDigitsStart = i;
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if i == expDigitsStart {
                    i = save;
                }
            }
            let num: f64 = input[start..i].parse().map_err(|_| ExcelError::Value)?;
            tokens.push(Token::Number(num));
            continue;
        }

        // 比较与算术运算符
        match b {
            b'+' => {
                tokens.push(Token::Plus);
                i += 1;
                continue;
            }
            b'-' => {
                tokens.push(Token::Minus);
                i += 1;
                continue;
            }
            b'*' => {
                tokens.push(Token::Star);
                i += 1;
                continue;
            }
            b'/' => {
                tokens.push(Token::Slash);
                i += 1;
                continue;
            }
            b'^' => {
                tokens.push(Token::Caret);
                i += 1;
                continue;
            }
            b'&' => {
                tokens.push(Token::Amp);
                i += 1;
                continue;
            }
            b'%' => {
                tokens.push(Token::Percent);
                i += 1;
                continue;
            }
            b'=' => {
                tokens.push(Token::Eq);
                i += 1;
                continue;
            }
            b'<' => {
                if bytes.get(i + 1) == Some(&b'>') {
                    tokens.push(Token::Ne);
                    i += 2;
                } else if bytes.get(i + 1) == Some(&b'=') {
                    tokens.push(Token::Le);
                    i += 2;
                } else {
                    tokens.push(Token::Lt);
                    i += 1;
                }
                continue;
            }
            b'>' => {
                if bytes.get(i + 1) == Some(&b'=') {
                    tokens.push(Token::Ge);
                    i += 2;
                } else {
                    tokens.push(Token::Gt);
                    i += 1;
                }
                continue;
            }
            b'(' => {
                tokens.push(Token::LParen);
                i += 1;
                continue;
            }
            b')' => {
                tokens.push(Token::RParen);
                i += 1;
                continue;
            }
            b',' => {
                tokens.push(Token::Comma);
                i += 1;
                continue;
            }
            b':' => {
                tokens.push(Token::Colon);
                i += 1;
                continue;
            }
            b'!' => {
                tokens.push(Token::Bang);
                i += 1;
                continue;
            }
            _ => {}
        }

        // 标识符 / 单元格坐标 / 函数名 / 结构化引用 / 非 ASCII 工作表名
        if b == b'$' || b == b'_' || b.is_ascii_alphabetic() || b >= 0x80 {
            let start = i;
            while i < len {
                let ch = input[i..].chars().next().unwrap();
                if ch.is_alphanumeric() || matches!(ch, '_' | '.' | '$') {
                    i += ch.len_utf8();
                } else {
                    break;
                }
            }
            let identRaw = &input[start..i];

            // 若紧跟 `[...]`，解析结构化表格引用（如 `Sales[Amount]` 或 `Sales[[#Totals],[Amount]]`）
            if i < len && bytes[i] == b'[' {
                let specStart = i + 1;
                let mut depth = 0usize;
                while i < len {
                    if bytes[i] == b'[' {
                        depth += 1;
                    } else if bytes[i] == b']' {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            let spec = input[specStart..i].to_owned();
                            i += 1;
                            tokens.push(Token::StructuredRef {
                                table: identRaw.to_owned(),
                                specifier: spec,
                            });
                            break;
                        }
                    }
                    i += 1;
                }
                if depth != 0 {
                    return Err(ExcelError::Value);
                }
                continue;
            }

            // 布尔字面量（若后面不是 '(' 且不是 '!'）
            let nextB = bytes.get(i).copied();
            if !matches!(nextB, Some(b'(' | b'!')) {
                if identRaw.eq_ignore_ascii_case("TRUE") {
                    tokens.push(Token::Bool(true));
                    continue;
                }
                if identRaw.eq_ignore_ascii_case("FALSE") {
                    tokens.push(Token::Bool(false));
                    continue;
                }
            }

            let normalized = stripFuncPrefix(identRaw);
            tokens.push(Token::Ident(normalized));
            continue;
        }

        return Err(ExcelError::Value);
    }

    Ok(tokens)
}

fn stripFuncPrefix(ident: &str) -> String {
    let low = ident.to_ascii_lowercase();
    if let Some(rest) = low.strip_prefix("_xlfn._xlws.") {
        return ident[ident.len() - rest.len()..].to_owned();
    }
    if let Some(rest) = low.strip_prefix("_xlfn.") {
        return ident[ident.len() - rest.len()..].to_owned();
    }
    ident.to_owned()
}
