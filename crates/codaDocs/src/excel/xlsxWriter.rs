//! 流式新建与导出 `.xlsx` 生成器（基于纯 Rust `rust_xlsxwriter 0.105`，`docs/codaDocsExcelDesign.md` §2.3 & §6）。
//!
//! - 支持任意 `WorkbookModel`（含 `.csv`/`.xls`/`.xlsb`/`.ods` 升级）写出为标准 `.xlsx`；
//! - 超大单表（> 50,000 行且无合并区）自动启用 `constant_memory` 常量内存模式；
//! - 提供结构化新建（表头样式、首行冻结、自适应列宽、汇总公式）与协作空间调研双表导出（Sheet 1「原始样本」+ Sheet 2 带真实公式「统计概览」）。

use super::{
    grid::{CellValue, WorkbookModel, colIndexToLetters, pxToExcelChars},
    style::CellStyle,
    xlsxReader::{ensureAllSheetsLoaded, restoreXlfnPrefixes},
};
use crate::error::DocError;
use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, Formula, Workbook};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 将 `WorkbookModel` 完整导出为标准 `.xlsx` 字节流。
pub fn writeWorkbookToXlsxBytes(model: &mut WorkbookModel) -> Result<Vec<u8>, DocError> {
    ensureAllSheetsLoaded(model)?;
    let mut wb = Workbook::new();

    for sheet in &model.sheets {
        let useConstMem = sheet.rowCount() > 50_000 && sheet.merges.ranges().is_empty();
        let ws = if useConstMem {
            wb.add_worksheet_with_constant_memory()
                .map_err(|e| DocError::bad(format!("初始化常量内存工作表失败：{e}")))?
        } else {
            wb.add_worksheet()
        };
        let safeName = sanitizeSheetName(&sheet.name);
        let _ = ws.set_name(&safeName);

        if sheet.freezeRows > 0 || sheet.freezeCols > 0 {
            let _ = ws.set_freeze_panes(sheet.freezeRows, sheet.freezeCols as u16);
        }

        for (&col, &px) in &sheet.colWidthsPx {
            if col <= 16_383 {
                let _ = ws.set_column_width(col as u16, f64::from(pxToExcelChars(px)));
            }
        }
        for &col in &sheet.hiddenCols {
            if col <= 16_383 {
                let _ = ws.set_column_hidden(col as u16);
            }
        }

        // 按物理行升序写出（常量内存模式要求严格按行递增）
        let mut byRow: BTreeMap<u32, Vec<(u32, super::grid::PackedCell)>> = BTreeMap::new();
        sheet.iterAllNonEmpty(|r, c, cell| {
            byRow.entry(r).or_default().push((c, cell));
        });

        let mut formatCache: BTreeMap<u32, Format> = BTreeMap::new();

        for (r, mut rowCells) in byRow {
            rowCells.sort_unstable_by_key(|&(c, _)| c);
            if let Some(&ht) = sheet.rowHeights.get(&r) {
                let _ = ws.set_row_height(r, f64::from(ht));
            }
            if sheet.hiddenRows.contains(&r) {
                let _ = ws.set_row_hidden(r);
            }
            for (c, cell) in rowCells {
                if c > 16_383 {
                    continue;
                }
                let col16 = c as u16;
                let fmt = formatCache
                    .entry(cell.style)
                    .or_insert_with(|| buildXlsxFormat(model.styles.get(cell.style)));
                writeTypedCellToWorksheet(ws, r, col16, cell, model, fmt);
            }
        }

        if !useConstMem {
            for rng in sheet.merges.ranges() {
                if rng.c1 <= 16_383 {
                    let topCell = sheet.getCell(rng.r0, rng.c0);
                    let fmt = formatCache
                        .entry(topCell.style)
                        .or_insert_with(|| buildXlsxFormat(model.styles.get(topCell.style)));
                    let _ = ws.merge_range(rng.r0, rng.c0 as u16, rng.r1, rng.c1 as u16, "", fmt);
                    // merge_range 会向锚点写入空串，紧随其后按原值/公式类型回填锚点格以保留数值与公式
                    if !topCell.isTriviallyEmpty() {
                        writeTypedCellToWorksheet(ws, rng.r0, rng.c0 as u16, topCell, model, fmt);
                    }
                }
            }
            if let Some(af) = &sheet.autoFilter
                && af.range.c1 <= 16_383
            {
                let _ = ws.autofilter(
                    af.range.r0,
                    af.range.c0 as u16,
                    af.range.r1,
                    af.range.c1 as u16,
                );
            }
        }
    }

    wb.save_to_buffer()
        .map_err(|e| DocError::bad(format!("生成 .xlsx 文件失败：{e}")))
}

fn writeTypedCellToWorksheet(
    ws: &mut rust_xlsxwriter::Worksheet,
    r: u32,
    col16: u16,
    cell: super::grid::PackedCell,
    model: &WorkbookModel,
    fmt: &Format,
) {
    let val = cell.unpack(&model.strings);
    if let Some(fid) = cell.formula
        && let Some(entry) = model.formulas.get(fid)
    {
        let xmlFormula = restoreXlfnPrefixes(&entry.source);
        let mut f = Formula::new(format!("={xmlFormula}"));
        match &val {
            CellValue::Number(n) => {
                f = f.set_result(n.to_string());
            }
            CellValue::Text(s) => {
                f = f.set_result(s);
            }
            CellValue::Bool(b) => {
                f = f.set_result(if *b { "TRUE" } else { "FALSE" });
            }
            CellValue::Error(e) => {
                f = f.set_result(e.asStr());
            }
            CellValue::Empty => {}
        }
        let _ = ws.write_formula_with_format(r, col16, f, fmt);
        return;
    }

    match val {
        CellValue::Empty => {
            if cell.style != 0 {
                let _ = ws.write_blank(r, col16, fmt);
            }
        }
        CellValue::Number(n) => {
            let _ = ws.write_number_with_format(r, col16, n, fmt);
        }
        CellValue::Bool(b) => {
            let _ = ws.write_boolean_with_format(r, col16, b, fmt);
        }
        CellValue::Text(s) => {
            let _ = ws.write_string_with_format(r, col16, &s, fmt);
        }
        CellValue::Error(e) => {
            let _ = ws.write_string_with_format(r, col16, e.asStr(), fmt);
        }
    }
}

fn buildXlsxFormat(style: &CellStyle) -> Format {
    let mut fmt = Format::new();
    if !style.font.name.is_empty() && style.font.name != "Calibri" {
        fmt = fmt.set_font_name(&style.font.name);
    }
    if style.font.sizeDeciPt != 110 {
        fmt = fmt.set_font_size(f64::from(style.font.sizeDeciPt) / 10.0);
    }
    if style.font.bold {
        fmt = fmt.set_bold();
    }
    if style.font.italic {
        fmt = fmt.set_italic();
    }
    if style.font.underline {
        fmt = fmt.set_underline(rust_xlsxwriter::FormatUnderline::Single);
    }
    if style.font.strike {
        fmt = fmt.set_font_strikethrough();
    }
    if let Some(rgb) = style.font.colorRgb.as_deref().and_then(parseHexColor) {
        fmt = fmt.set_font_color(Color::RGB(rgb));
    }
    if let Some(bg) = style.fill.bgRgb.as_deref().and_then(parseHexColor) {
        fmt = fmt.set_background_color(Color::RGB(bg));
    }
    if !style.numFmtCode.is_empty() && style.numFmtCode != "General" {
        fmt = fmt.set_num_format(&style.numFmtCode);
    }
    if let Some(h) = style.align.horizontal.as_deref() {
        match h {
            "left" => fmt = fmt.set_align(FormatAlign::Left),
            "center" => fmt = fmt.set_align(FormatAlign::Center),
            "right" => fmt = fmt.set_align(FormatAlign::Right),
            "justify" => fmt = fmt.set_align(FormatAlign::Justify),
            _ => {}
        }
    }
    if let Some(v) = style.align.vertical.as_deref() {
        match v {
            "top" => fmt = fmt.set_align(FormatAlign::Top),
            "center" => fmt = fmt.set_align(FormatAlign::VerticalCenter),
            "bottom" => fmt = fmt.set_align(FormatAlign::Bottom),
            _ => {}
        }
    }
    if style.align.wrapText {
        fmt = fmt.set_text_wrap();
    }
    if let Some(b) = &style.border.left {
        fmt = fmt.set_border_left(mapBorder(&b.style));
    }
    if let Some(b) = &style.border.right {
        fmt = fmt.set_border_right(mapBorder(&b.style));
    }
    if let Some(b) = &style.border.top {
        fmt = fmt.set_border_top(mapBorder(&b.style));
    }
    if let Some(b) = &style.border.bottom {
        fmt = fmt.set_border_bottom(mapBorder(&b.style));
    }
    fmt
}

fn mapBorder(style: &str) -> FormatBorder {
    match style {
        "medium" => FormatBorder::Medium,
        "thick" => FormatBorder::Thick,
        "dashed" => FormatBorder::Dashed,
        "dotted" => FormatBorder::Dotted,
        "double" => FormatBorder::Double,
        _ => FormatBorder::Thin,
    }
}

fn parseHexColor(s: &str) -> Option<u32> {
    let clean = s.trim().trim_start_matches('#');
    let hex6 = if clean.len() == 8 && clean.is_ascii() {
        &clean[2..8]
    } else {
        clean
    };
    if hex6.len() != 6 || !hex6.is_ascii() {
        return None;
    }
    u32::from_str_radix(hex6, 16).ok()
}

pub fn sanitizeSheetName(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | '?' | '*' | '[' | ']' | ':') {
                '_'
            } else {
                c
            }
        })
        .take(31)
        .collect();
    let trimmed = cleaned.trim().trim_matches('\'');
    if trimmed.is_empty() {
        "Sheet1".to_owned()
    } else {
        trimmed.to_owned()
    }
}

// ---------------------------------------------------------------------------
// 结构化新建 .xlsx（供 Agent docCreate 与 /api/docs/create 使用）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CreateSheetSpec {
    pub name: String,
    #[serde(default)]
    pub headers: Vec<String>,
    #[serde(default)]
    pub rows: Vec<Vec<serde_json::Value>>,
    #[serde(default = "defaultTrue")]
    pub freezeHeader: bool,
    #[serde(default)]
    pub columnFormats: Vec<Option<String>>,
}

fn defaultTrue() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CreateWorkbookSpec {
    #[serde(default)]
    pub sheets: Vec<CreateSheetSpec>,
}

/// 生成带表头样式、冻结首行、列宽自适应与公式支持的 `.xlsx`（`docs/codaDocsExcelDesign.md` §6）。
pub fn buildStructuredXlsx(spec: &CreateWorkbookSpec) -> Result<Vec<u8>, DocError> {
    let mut wb = Workbook::new();
    let headerFmt = Format::new()
        .set_bold()
        .set_background_color(Color::RGB(0xF1F5F9))
        .set_border_bottom(FormatBorder::Thin)
        .set_align(FormatAlign::VerticalCenter);

    let sheetsToWrite: Vec<CreateSheetSpec> = if spec.sheets.is_empty() {
        vec![CreateSheetSpec {
            name: "Sheet1".to_owned(),
            headers: Vec::new(),
            rows: Vec::new(),
            freezeHeader: false,
            columnFormats: Vec::new(),
        }]
    } else {
        spec.sheets.clone()
    };

    for (idx, sheetSpec) in sheetsToWrite.iter().enumerate() {
        let ws = wb.add_worksheet();
        let name = if sheetSpec.name.trim().is_empty() {
            format!("Sheet{}", idx + 1)
        } else {
            sanitizeSheetName(&sheetSpec.name)
        };
        let _ = ws.set_name(&name);

        let mut colMaxChars: Vec<usize> = Vec::new();
        let mut rowOffset = 0u32;

        if !sheetSpec.headers.is_empty() {
            for (cIdx, h) in sheetSpec.headers.iter().enumerate() {
                let _ = ws.write_string_with_format(0, cIdx as u16, h, &headerFmt);
                if colMaxChars.len() <= cIdx {
                    colMaxChars.resize(cIdx + 1, 8);
                }
                colMaxChars[cIdx] = colMaxChars[cIdx].max(displayWidthChars(h) + 4);
            }
            let _ = ws.set_row_height(0, 24.0);
            if sheetSpec.freezeHeader {
                let _ = ws.set_freeze_panes(1, 0);
            }
            rowOffset = 1;
        }

        let colFmts: Vec<Option<Format>> = sheetSpec
            .columnFormats
            .iter()
            .map(|opt| opt.as_deref().map(|code| Format::new().set_num_format(code)))
            .collect();

        for (rIdx, row) in sheetSpec.rows.iter().enumerate() {
            let r = rowOffset + rIdx as u32;
            for (cIdx, val) in row.iter().enumerate() {
                let col16 = cIdx as u16;
                let fmtOpt = colFmts.get(cIdx).and_then(Option::as_ref);
                if colMaxChars.len() <= cIdx {
                    colMaxChars.resize(cIdx + 1, 8);
                }
                match val {
                    serde_json::Value::Null => {}
                    serde_json::Value::Bool(b) => {
                        if let Some(f) = fmtOpt {
                            let _ = ws.write_boolean_with_format(r, col16, *b, f);
                        } else {
                            let _ = ws.write_boolean(r, col16, *b);
                        }
                    }
                    serde_json::Value::Number(num) => {
                        if let Some(f64Val) = num.as_f64() {
                            if let Some(f) = fmtOpt {
                                let _ = ws.write_number_with_format(r, col16, f64Val, f);
                            } else {
                                let _ = ws.write_number(r, col16, f64Val);
                            }
                            colMaxChars[cIdx] =
                                colMaxChars[cIdx].max(num.to_string().len() + 3);
                        }
                    }
                    serde_json::Value::String(s) => {
                        if let Some(body) = s.trim().strip_prefix('=') {
                            let xmlF = format!("={}", restoreXlfnPrefixes(body.trim()));
                            let formula = Formula::new(xmlF);
                            if let Some(f) = fmtOpt {
                                let _ = ws.write_formula_with_format(r, col16, formula, f);
                            } else {
                                let _ = ws.write_formula(r, col16, formula);
                            }
                        } else if let Some(f) = fmtOpt {
                            let _ = ws.write_string_with_format(r, col16, s, f);
                        } else {
                            let _ = ws.write_string(r, col16, s);
                        }
                        colMaxChars[cIdx] = colMaxChars[cIdx].max(displayWidthChars(s) + 3);
                    }
                    other => {
                        let s = other.to_string();
                        let _ = ws.write_string(r, col16, &s);
                        colMaxChars[cIdx] = colMaxChars[cIdx].max(displayWidthChars(&s) + 3);
                    }
                }
            }
        }

        for (cIdx, width) in colMaxChars.into_iter().enumerate() {
            let _ = ws.set_column_width(cIdx as u16, (width as f64).clamp(10.0, 48.0));
        }
    }

    wb.save_to_buffer()
        .map_err(|e| DocError::bad(format!("生成结构化 .xlsx 失败：{e}")))
}

fn displayWidthChars(s: &str) -> usize {
    s.chars()
        .map(|c| if c.is_ascii() { 1 } else { 2 })
        .sum::<usize>()
        .min(48)
}

// ---------------------------------------------------------------------------
// Coda for Work 协作空间调研 .xlsx 双表导出（原始样本 + 带公式统计概览）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct SurveyFieldExportSpec {
    pub id: String,
    pub label: String,
    pub fieldType: String,
    #[serde(default)]
    pub options: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SurveyExportSpec {
    pub title: String,
    #[serde(default)]
    pub includeIpColumn: bool,
    pub fields: Vec<SurveyFieldExportSpec>,
    /// 已经过服务端三档 IP 隐私策略处理的行数据：
    /// `[responseId, submittedAt, submitter, (optional ip), field1, field2, ...]`
    pub rows: Vec<Vec<serde_json::Value>>,
}

/// 生成协作空间调研双工作表 `.xlsx`（Sheet 1「原始样本」+ Sheet 2 带真实公式的「统计概览」）。
pub fn buildSurveyXlsxExport(spec: &SurveyExportSpec) -> Result<Vec<u8>, DocError> {
    let mut wb = Workbook::new();

    let headerFmt = Format::new()
        .set_bold()
        .set_background_color(Color::RGB(0xF1F5F9))
        .set_border_bottom(FormatBorder::Thin)
        .set_align(FormatAlign::VerticalCenter);
    let sectionFmt = Format::new()
        .set_bold()
        .set_font_size(12.0)
        .set_background_color(Color::RGB(0xEFF6FF));
    let pctFmt = Format::new().set_num_format("0.0%");
    let numFmt = Format::new().set_num_format("0.00");

    // Sheet 1：原始样本
    let rawSheetName = "原始样本";
    let wsRaw = wb.add_worksheet();
    let _ = wsRaw.set_name(rawSheetName);
    let _ = wsRaw.set_freeze_panes(1, 0);

    let mut headers = vec![
        "样本 ID".to_owned(),
        "提交时间".to_owned(),
        "地区 / 状态".to_owned(),
    ];
    if spec.includeIpColumn {
        headers.push("来源 IP".to_owned());
    }
    let fieldColStart = headers.len();
    for f in &spec.fields {
        headers.push(f.label.clone());
    }

    for (c, h) in headers.iter().enumerate() {
        let _ = wsRaw.write_string_with_format(0, c as u16, h, &headerFmt);
        let _ = wsRaw.set_column_width(c as u16, (displayWidthChars(h) + 6).clamp(14, 36) as f64);
    }
    let _ = wsRaw.set_row_height(0, 24.0);

    let dataRowCount = spec.rows.len() as u32;
    for (rIdx, row) in spec.rows.iter().enumerate() {
        let r = 1 + rIdx as u32;
        for (cIdx, val) in row.iter().enumerate() {
            let col16 = cIdx as u16;
            match val {
                serde_json::Value::Null => {}
                serde_json::Value::Number(n) => {
                    if let Some(f) = n.as_f64() {
                        let _ = wsRaw.write_number(r, col16, f);
                    }
                }
                serde_json::Value::Bool(b) => {
                    let _ = wsRaw.write_boolean(r, col16, *b);
                }
                serde_json::Value::String(s) => {
                    let _ = wsRaw.write_string(r, col16, s);
                }
                other => {
                    let _ = wsRaw.write_string(r, col16, other.to_string());
                }
            }
        }
    }

    // Sheet 2：统计概览（使用真实跨表汇总公式）
    let wsSum = wb.add_worksheet();
    let _ = wsSum.set_name("统计概览");
    let _ = wsSum.set_column_width(0, 28.0);
    let _ = wsSum.set_column_width(1, 24.0);
    let _ = wsSum.set_column_width(2, 16.0);
    let _ = wsSum.set_column_width(3, 16.0);

    let _ = wsSum.write_string_with_format(0, 0, format!("调研统计概览：{}", spec.title), &sectionFmt);
    let _ = wsSum.write_string_with_format(2, 0, "样本总数", &headerFmt);
    let lastDataRow = (1 + dataRowCount).max(2);
    let totalRange = format!("'{rawSheetName}'!A2:A{lastDataRow}");
    let _ = wsSum.write_formula(
        2,
        1,
        Formula::new(format!("=COUNTA({totalRange})")).set_result(dataRowCount.to_string()),
    );

    let mut curRow = 4u32;
    let _ = wsSum.write_string_with_format(curRow, 0, "题目", &headerFmt);
    let _ = wsSum.write_string_with_format(curRow, 1, "指标 / 选项", &headerFmt);
    let _ = wsSum.write_string_with_format(curRow, 2, "统计值", &headerFmt);
    let _ = wsSum.write_string_with_format(curRow, 3, "占比", &headerFmt);
    curRow += 1;

    for (fIdx, field) in spec.fields.iter().enumerate() {
        let colLetter = colIndexToLetters((fieldColStart + fIdx) as u32);
        let colRange = format!("'{rawSheetName}'!{colLetter}2:{colLetter}{lastDataRow}");

        let ft = field.fieldType.to_ascii_lowercase();
        if matches!(ft.as_str(), "number" | "rating" | "scale") {
            let _ = wsSum.write_string(curRow, 0, &field.label);
            let _ = wsSum.write_string(curRow, 1, "有效作答数");
            let _ = wsSum.write_formula(curRow, 2, Formula::new(format!("=COUNT({colRange})")));
            curRow += 1;

            let _ = wsSum.write_string(curRow, 0, &field.label);
            let _ = wsSum.write_string(curRow, 1, "平均值");
            let _ = wsSum.write_formula_with_format(
                curRow,
                2,
                Formula::new(format!("=IFERROR(AVERAGE({colRange}),0)")),
                &numFmt,
            );
            curRow += 1;

            let _ = wsSum.write_string(curRow, 0, &field.label);
            let _ = wsSum.write_string(curRow, 1, "中位数 / 最小 / 最大");
            let _ = wsSum.write_formula_with_format(
                curRow,
                2,
                Formula::new(format!("=IFERROR(MEDIAN({colRange}),0)")),
                &numFmt,
            );
            let _ = wsSum.write_formula_with_format(
                curRow,
                3,
                Formula::new(format!("=IFERROR(MAX({colRange}),0)")),
                &numFmt,
            );
            curRow += 1;
        } else if !field.options.is_empty() {
            for opt in &field.options {
                let escapedOpt = opt.replace('"', "\"\"");
                let criteria = if ft.contains("multi") || ft == "checkbox" {
                    format!("\"*{escapedOpt}*\"")
                } else {
                    format!("\"{escapedOpt}\"")
                };
                let _ = wsSum.write_string(curRow, 0, &field.label);
                let _ = wsSum.write_string(curRow, 1, opt);
                let _ = wsSum.write_formula(
                    curRow,
                    2,
                    Formula::new(format!("=COUNTIF({colRange},{criteria})")),
                );
                let row1 = curRow + 1;
                let _ = wsSum.write_formula_with_format(
                    curRow,
                    3,
                    Formula::new(format!("=IFERROR(C{row1}/$B$3,0)")),
                    &pctFmt,
                );
                curRow += 1;
            }
        } else {
            let _ = wsSum.write_string(curRow, 0, &field.label);
            let _ = wsSum.write_string(curRow, 1, "非空作答数");
            let _ = wsSum.write_formula(curRow, 2, Formula::new(format!("=COUNTA({colRange})")));
            let row1 = curRow + 1;
            let _ = wsSum.write_formula_with_format(
                curRow,
                3,
                Formula::new(format!("=IFERROR(C{row1}/$B$3,0)")),
                &pctFmt,
            );
            curRow += 1;
        }
    }

    wb.save_to_buffer()
        .map_err(|e| DocError::bad(format!("生成调研统计 .xlsx 失败：{e}")))
}
