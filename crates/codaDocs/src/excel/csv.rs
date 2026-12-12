//! `.csv` / `.tsv` 编码嗅探、分隔符识别、RFC 4180 解析与防公式注入写出（`CDE-D10`）。

use super::{
    grid::{CellValue, ChunkShape, PackedCell, SheetGrid, WorkbookModel},
    numFmt::formatCellValue,
};
use crate::error::DocError;

/// 解码 CSV/TSV 字节流：支持 UTF-8 / UTF-8 BOM / UTF-16LE / UTF-16BE，非法 UTF-8 回退 GB18030。
pub fn decodeCsvTextWithEncoding(bytes: &[u8]) -> Result<(String, String), DocError> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF])
        && let Ok(s) = std::str::from_utf8(&bytes[3..])
    {
        return Ok((s.to_owned(), "utf-8-bom".to_owned()));
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (cow, _, _) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
        return Ok((cow.into_owned(), "utf-16le".to_owned()));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (cow, _, _) = encoding_rs::UTF_16BE.decode(&bytes[2..]);
        return Ok((cow.into_owned(), "utf-16be".to_owned()));
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Ok((s.to_owned(), "utf-8".to_owned()));
    }
    let (cow, _, _) = encoding_rs::GB18030.decode(bytes);
    Ok((cow.into_owned(), "gb18030".to_owned()))
}

/// 读取 `.csv` / `.tsv` 字节流为单工作表 `WorkbookModel`。
pub fn openCsvWorkbook(bytes: &[u8], ext: &str, sheetName: &str) -> Result<WorkbookModel, DocError> {
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let (decoded, encoding) = decodeCsvTextWithEncoding(bytes)?;
    let delimiter = if lower == "tsv" {
        '\t'
    } else {
        sniffDelimiter(&decoded)
    };

    let rows = parseCsvRows(&decoded, delimiter);
    let maxCols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let shape = if maxCols <= 32 {
        ChunkShape::Narrow256x16
    } else {
        ChunkShape::Square64
    };

    let mut model = WorkbookModel {
        sheets: Vec::new(),
        activeSheet: 0,
        sourceFormat: if lower == "tsv" { "tsv" } else { "csv" }.to_owned(),
        csvDelimiter: delimiter,
        csvEncoding: encoding,
        ..WorkbookModel::default()
    };

    let mut sheet = SheetGrid::new(
        "sheet1".to_owned(),
        if sheetName.trim().is_empty() {
            "Sheet1".to_owned()
        } else {
            sheetName.trim().to_owned()
        },
        1,
        shape,
    );

    for (rIdx, row) in rows.into_iter().enumerate() {
        let r = rIdx as u32;
        for (cIdx, field) in row.into_iter().enumerate() {
            if field.is_empty() {
                continue;
            }
            let c = cIdx as u32;
            let packed = parseCsvField(&field, &mut model.strings);
            sheet.setCell(r, c, packed);
        }
    }
    sheet.loaded = true;
    model.sheets.push(sheet);

    Ok(model)
}

/// 嗅探分隔符（`,` / `\t` / `;`）：统计前 20 个非空行中字段数最一致且 > 1 的候选分隔符。
pub fn sniffDelimiter(text: &str) -> char {
    let candidates = [',', '\t', ';'];
    let sampleLines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(20)
        .collect();
    if sampleLines.is_empty() {
        return ',';
    }

    let mut bestDelim = ',';
    let mut bestScore = 0usize;
    for delim in candidates {
        let mut counts = Vec::with_capacity(sampleLines.len());
        for line in &sampleLines {
            counts.push(countUnquotedOccurrences(line, delim));
        }
        let nonZero = counts.iter().filter(|&&c| c > 0).count();
        if nonZero == 0 {
            continue;
        }
        let first = counts[0];
        let consistent = counts.iter().filter(|&&c| c == first && c > 0).count();
        let score = consistent * 100 + nonZero * 10 + first;
        if score > bestScore {
            bestScore = score;
            bestDelim = delim;
        }
    }
    bestDelim
}

fn countUnquotedOccurrences(line: &str, delim: char) -> usize {
    let mut inQuotes = false;
    let mut count = 0usize;
    for ch in line.chars() {
        if ch == '"' {
            inQuotes = !inQuotes;
        } else if !inQuotes && ch == delim {
            count += 1;
        }
    }
    count
}

/// RFC 4180 流式 CSV 解析器（支持引号内换行、双引号转义 `""` 与 CRLF/LF）。
pub fn parseCsvRows(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut inQuotes = false;
    let mut fieldStart = true;

    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if inQuotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    inQuotes = false;
                }
            } else {
                field.push(ch);
            }
            continue;
        }

        if fieldStart && ch == '"' {
            inQuotes = true;
            fieldStart = false;
            continue;
        }

        if ch == delimiter {
            row.push(std::mem::take(&mut field));
            fieldStart = true;
            continue;
        }

        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
            fieldStart = true;
            continue;
        }

        if ch == '\n' {
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
            fieldStart = true;
            continue;
        }

        field.push(ch);
        fieldStart = false;
    }

    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }

    rows
}

fn parseCsvField(raw: &str, pool: &mut super::grid::StringPool) -> PackedCell {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return PackedCell::stringId(pool.intern(raw), 0, None);
    }
    if trimmed.eq_ignore_ascii_case("true") {
        return PackedCell::boolean(true, 0, None);
    }
    if trimmed.eq_ignore_ascii_case("false") {
        return PackedCell::boolean(false, 0, None);
    }
    // 保留带前导零的编号/邮编为文本（如 "00123"）
    let looksLikeLeadingZeroId = trimmed.len() > 1
        && trimmed.starts_with('0')
        && !trimmed.starts_with("0.")
        && trimmed.bytes().all(|b| b.is_ascii_digit());
    if !looksLikeLeadingZeroId
        && !trimmed.starts_with('+')
        && let Ok(num) = trimmed.parse::<f64>()
        && num.is_finite()
    {
        return PackedCell::number(num, 0, None);
    }
    PackedCell::stringId(pool.intern(raw), 0, None)
}

/// 导出指定工作表为 CSV/TSV 字符串（跳过隐藏行）。
///
/// `escapeFormulas` 默认开启（`CDE-D10`）：对以 `=`、`+`、`-`、`@`、`\t`、`\r`、`\n` 及前导空白后接公式字符的非纯数字文本前置单引号 `'`，防止被电子表格软件当作公式注入执行。
pub fn serializeSheetToCsv(
    model: &WorkbookModel,
    sheetIdx: usize,
    delimiter: char,
    escapeFormulas: bool,
) -> String {
    serializeSheetToCsvWithOptions(model, sheetIdx, delimiter, escapeFormulas, false)
}

/// 按可选 `includeHidden` 导出 CSV/TSV：原位保存须传 `includeHidden = true` 避免筛选隐藏行被永久丢弃。
pub fn serializeSheetToCsvWithOptions(
    model: &WorkbookModel,
    sheetIdx: usize,
    delimiter: char,
    escapeFormulas: bool,
    includeHidden: bool,
) -> String {
    let Some(sheet) = model.sheets.get(sheetIdx) else {
        return String::new();
    };
    if !sheet.hasAnyCell {
        return String::new();
    }

    // 稀疏收集所有非空单元格，避免稀疏大坐标工作表产生 O(maxRow * maxCol) 空扫
    let mut rowsMap: std::collections::BTreeMap<u32, std::collections::BTreeMap<u32, PackedCell>> =
        std::collections::BTreeMap::new();
    sheet.iterAllNonEmpty(|r, c, cell| {
        if !cell.isEmpty() {
            rowsMap.entry(r).or_default().insert(c, cell);
        }
    });
    if rowsMap.is_empty() {
        return String::new();
    }

    let maxRow = if let Some(ref map) = sheet.viewRowMap {
        map.len().saturating_sub(1) as u32
    } else {
        rowsMap.keys().next_back().copied().unwrap_or(0)
    };
    // 防止单格极端行号导致输出百万空行
    const maxCsvRows: u32 = 250_000;
    let totalRows = (maxRow + 1).min(maxCsvRows);
    let mut out = String::new();

    for viewR in 0..totalRows {
        let physR = sheet.physicalRow(viewR);
        if !includeHidden && sheet.hiddenRows.contains(&physR) {
            continue;
        }
        if let Some(colsMap) = rowsMap.get(&physR) {
            let maxColInRow = colsMap.keys().next_back().copied().unwrap_or(0).min(16_383);
            let mut lastNonEmpty = 0usize;
            let mut fields = Vec::with_capacity(maxColInRow as usize + 1);
            for c in 0..=maxColInRow {
                let formatted = if let Some(&cell) = colsMap.get(&c) {
                    let val = cell.unpack(&model.strings);
                    if matches!(val, CellValue::Empty) {
                        String::new()
                    } else {
                        let code = &model.styles.get(cell.style).numFmtCode;
                        let raw = formatCellValue(&val, code, model.date1904).text;
                        if escapeFormulas {
                            sanitizeCsvFormulaInjection(&raw, matches!(val, CellValue::Number(_)))
                        } else {
                            raw
                        }
                    }
                } else {
                    String::new()
                };
                if !formatted.is_empty() {
                    lastNonEmpty = c as usize + 1;
                }
                fields.push(formatted);
            }
            for (idx, field) in fields.into_iter().take(lastNonEmpty).enumerate() {
                if idx > 0 {
                    out.push(delimiter);
                }
                writeCsvField(&mut out, &field, delimiter);
            }
        }
        out.push_str("\r\n");
    }

    out
}

/// CSV 防公式注入转义（`CDE-D10`）。
pub fn sanitizeCsvFormulaInjection(text: &str, isPureNumericCell: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    if isPureNumericCell && text.parse::<f64>().is_ok() {
        return text.to_owned();
    }
    let first = text.as_bytes()[0];
    let dangerousFirst = matches!(first, b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r' | b'\n');
    let trimmedStart = text.trim_start_matches([' ', '\t', '\r', '\n']);
    let dangerousAfterWs = trimmedStart
        .as_bytes()
        .first()
        .is_some_and(|&b| matches!(b, b'=' | b'+' | b'-' | b'@'));
    if dangerousFirst || dangerousAfterWs {
        format!("'{text}")
    } else {
        text.to_owned()
    }
}

fn writeCsvField(out: &mut String, field: &str, delimiter: char) {
    let needsQuote = field.contains(delimiter)
        || field.contains('"')
        || field.contains('\n')
        || field.contains('\r');
    if !needsQuote {
        out.push_str(field);
        return;
    }
    out.push('"');
    for ch in field.chars() {
        if ch == '"' {
            out.push_str("\"\"");
        } else {
            out.push(ch);
        }
    }
    out.push('"');
}
