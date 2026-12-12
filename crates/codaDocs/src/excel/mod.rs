//! 原生 Excel 电子表格引擎（D3：`codaDocs::excel`，`docs/codaDocsExcelDesign.md`）。
//!
//! - `grid`：严格 16 字节 NaN-boxing `PackedCell`、自适应分块（`64×64` / `256×16`）、字符串池与 O(1) 合并区桶索引；
//! - `style`：`xl/styles.xml` 去重样式表与主题色/色偏解析；
//! - `numFmt`：ECMA-376 数字与日期格式（1900 含伪闰日 / 1904、`[DBNum1..3]`、`[$-804]`、`aaa`/`aaaa`）；
//! - `xlsxReader`：流式按 Sheet 懒加载 `.xlsx`/`.xlsm`/`.xltx`，记录 `<row>` 字节区间与共享公式展开；
//! - `xlsxPatcher`：按行局部写回、`inlineStr`、`calcChain.xml` 删除与 `fullCalcOnLoad="1"`、`CDE-D5` 未重算缓存值保护；
//! - `xlsxWriter`：纯 Rust `rust_xlsxwriter` 流式新建/导出与协作空间调研双表公式导出；
//! - `legacyReader`：纯 Rust `calamine` 只读解析 `.xls`/`.xlsb`/`.ods`；
//! - `csv`：编码与分隔符嗅探、RFC 4180 解析与防公式注入写出；
//! - `wireFrame`：`EXVP` 紧凑视口二进制帧编解码；
//! - `WorkbookSession`：面向常驻文档会话子进程的 Excel/CSV 会话控制器。

pub mod csv;
pub mod grid;
pub mod legacyReader;
pub mod numFmt;
pub mod style;
pub mod wireFrame;
pub mod xlsxPatcher;
pub mod xlsxReader;
pub mod xlsxWriter;

use crate::{
    error::DocError,
    formula::{
        FormulaBackend, NativeFormulaEngine, RecalcReport, UserCellInput, eval::compareCellValues,
        parseUserCellInput, rewriteFormulasForAxisEdit, shiftRangeForAxisEdit,
    },
};
use grid::{
    AutoFilterState, CellRange, CellValue, ChunkShape, FilterPredicate, FormulaEntry, PackedCell,
    SheetGrid, SortSpec, WorkbookModel, formatCellRef, parseRangeRef,
};
use numFmt::formatCellValue;
use regex::RegexBuilder;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};
use style::StylePatch;

/// 按文件扩展名打开任意支持的电子表格工作簿（`.xlsx`/`.xlsm`/`.xltx`/`.xls`/`.xlsb`/`.ods`/`.csv`/`.tsv`）。
pub fn openWorkbookBytes(bytes: &[u8], fileName: &str) -> Result<WorkbookModel, DocError> {
    let ext = Path::new(fileName)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("xlsx")
        .to_ascii_lowercase();
    let stem = Path::new(fileName)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Sheet1");

    match ext.as_str() {
        "xlsx" | "xlsm" | "xltx" => xlsxReader::openXlsxWorkbook(bytes, &ext),
        "xls" | "xlsb" | "ods" => legacyReader::openLegacySpreadsheet(bytes, &ext),
        "csv" | "tsv" => csv::openCsvWorkbook(bytes, &ext, stem),
        _ => Err(DocError::new(
            400,
            "UNSUPPORTED",
            format!("不支持的电子表格扩展名：.{ext}"),
        )),
    }
}

/// 前端与 Agent 发往 `/api/docs/patch` 的全部 `excel.*` 编辑操作（`docs/codaDocsExcelDesign.md` §4.2）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum ExcelOp {
    #[serde(rename = "excel.setCells")]
    SetCells {
        sheetId: String,
        edits: Vec<CellEditItem>,
    },
    #[serde(rename = "excel.setStyle")]
    SetStyle {
        sheetId: String,
        ranges: Vec<CellRangeInput>,
        stylePatch: Box<StylePatch>,
    },
    #[serde(rename = "excel.merge")]
    Merge {
        sheetId: String,
        range: CellRangeInput,
    },
    #[serde(rename = "excel.unmerge")]
    Unmerge {
        sheetId: String,
        range: CellRangeInput,
    },
    #[serde(rename = "excel.insertRows")]
    InsertRows {
        sheetId: String,
        index: u32,
        count: u32,
    },
    #[serde(rename = "excel.deleteRows")]
    DeleteRows {
        sheetId: String,
        index: u32,
        count: u32,
    },
    #[serde(rename = "excel.insertCols")]
    InsertCols {
        sheetId: String,
        index: u32,
        count: u32,
    },
    #[serde(rename = "excel.deleteCols")]
    DeleteCols {
        sheetId: String,
        index: u32,
        count: u32,
    },
    #[serde(rename = "excel.resize")]
    Resize {
        sheetId: String,
        axis: String,
        index: u32,
        sizePx: f32,
    },
    #[serde(rename = "excel.sheetManage")]
    SheetManage {
        action: String,
        #[serde(default)]
        sheetId: Option<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        targetIndex: Option<usize>,
        #[serde(default)]
        freezeRows: Option<u32>,
        #[serde(default)]
        freezeCols: Option<u32>,
    },
    #[serde(rename = "excel.sortFilter")]
    SortFilter {
        sheetId: String,
        #[serde(default)]
        range: Option<CellRangeInput>,
        #[serde(default)]
        sortSpecs: Vec<SortSpec>,
        #[serde(default)]
        filterPredicates: Vec<FilterPredicate>,
        #[serde(default)]
        clearFilter: bool,
    },
    #[serde(rename = "excel.setRawCsvText")]
    SetRawCsvText { text: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CellEditItem {
    pub row: u32,
    pub col: u32,
    pub input: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CellRangeInput {
    A1(String),
    Coords(CellRange),
}

impl CellRangeInput {
    pub fn resolve(&self) -> Result<CellRange, DocError> {
        match self {
            Self::A1(s) => {
                parseRangeRef(s).ok_or_else(|| DocError::bad(format!("无效的区域引用：{s}")))
            }
            Self::Coords(r) => Ok(CellRange::normalized(r.r0, r.c0, r.r1, r.c1)),
        }
    }
}

/// 单个打开的电子表格会话状态（驻留在隔离会话子进程内）。
pub struct WorkbookSession {
    pub model: WorkbookModel,
    pub engine: NativeFormulaEngine,
    pub formatTag: String,
    pub fileName: String,
    pub lastRecalc: RecalcReport,
}

impl WorkbookSession {
    pub fn openFromPath(
        path: &Path,
        formatTag: &str,
        hintName: Option<&str>,
    ) -> Result<Self, DocError> {
        let bytes = std::fs::read(path).map_err(|_| DocError::bad("读取电子表格文件失败"))?;
        let name = hintName
            .map(str::to_owned)
            .or_else(|| {
                path.file_name()
                    .and_then(|s| s.to_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| format!("workbook.{formatTag}"));
        Self::openFromBytes(&bytes, &name)
    }

    pub fn openFromBytes(bytes: &[u8], fileName: &str) -> Result<Self, DocError> {
        let mut model = openWorkbookBytes(bytes, fileName)?;
        let mut engine = NativeFormulaEngine::new();
        engine.rebuildGraph(&mut model);
        let formatTag = model.sourceFormat.clone();
        Ok(Self {
            model,
            engine,
            formatTag,
            fileName: fileName.to_owned(),
            lastRecalc: RecalcReport::default(),
        })
    }

    pub fn isReadOnlyFormat(&self) -> bool {
        self.model.readOnly
    }

    pub fn readOnlyReason(&self) -> Option<String> {
        self.model.readOnlyReason.clone()
    }

    fn ensureAllSheetsLoadedAndSync(&mut self) -> Result<(), DocError> {
        let hadUnloaded = self.model.sheets.iter().any(|s| !s.loaded);
        if !hadUnloaded {
            return Ok(());
        }
        xlsxReader::ensureAllSheetsLoaded(&mut self.model)?;
        self.engine.rebuildGraph(&mut self.model);
        Ok(())
    }

    fn resolveSheetAndLoad(&mut self, sheetIdOrName: &str) -> Result<usize, DocError> {
        let idx = if sheetIdOrName.is_empty() {
            self.model.activeSheet
        } else {
            self.model
                .findSheetIndex(sheetIdOrName)
                .ok_or_else(|| DocError::notFound(format!("未找到工作表：{sheetIdOrName}")))?
        };
        let wasLoaded = self.model.sheets.get(idx).is_some_and(|s| s.loaded);
        xlsxReader::ensureSheetLoaded(&mut self.model, idx)?;
        if !wasLoaded {
            self.engine.rebuildGraph(&mut self.model);
        }
        Ok(idx)
    }

    /// 处理 `POST /api/docs/readRange` 请求（视口请求在 `wantBinary == true` 时返回 `EXVP` 二进制帧）。
    pub fn readRange(
        &mut self,
        range: &Value,
        wantBinary: bool,
    ) -> Result<(Value, Vec<u8>), DocError> {
        let kind = range
            .get("kind")
            .or_else(|| range.get("section"))
            .and_then(Value::as_str)
            .unwrap_or("excelMeta");

        match kind {
            "excelMeta" | "summary" => Ok((self.buildMetaJson(), Vec::new())),
            "excelStyles" => Ok((json!({ "styles": self.model.styles.allDtos() }), Vec::new())),
            "excelViewport" => {
                let sheetId = range.get("sheetId").and_then(Value::as_str).unwrap_or("");
                let sheetIdx = self.resolveSheetAndLoad(sheetId)?;
                let rowStart = range.get("rowStart").and_then(Value::as_u64).unwrap_or(0) as u32;
                let rowEnd = range
                    .get("rowEnd")
                    .and_then(Value::as_u64)
                    .unwrap_or(rowStart as u64 + 60) as u32;
                let colStart = range.get("colStart").and_then(Value::as_u64).unwrap_or(0) as u32;
                let colEnd = range
                    .get("colEnd")
                    .and_then(Value::as_u64)
                    .unwrap_or(colStart as u64 + 26) as u32;

                if wantBinary {
                    let frame = wireFrame::encodeViewportFrame(
                        &self.model,
                        sheetIdx,
                        rowStart,
                        rowEnd,
                        colStart,
                        colEnd,
                    )?;
                    return Ok((
                        json!({
                            "binary": true,
                            "contentType": "application/octet-stream",
                            "sizeBytes": frame.len(),
                        }),
                        frame,
                    ));
                }

                // JSON 视口回退（供调试或非二进制客户端）
                let val = self.buildJsonRange(sheetIdx, rowStart, rowEnd, colStart, colEnd);
                Ok((val, Vec::new()))
            }
            "excelCellDetail" => {
                let sheetId = range.get("sheetId").and_then(Value::as_str).unwrap_or("");
                let sheetIdx = self.resolveSheetAndLoad(sheetId)?;
                let viewRow = range.get("row").and_then(Value::as_u64).unwrap_or(0) as u32;
                let col = range.get("col").and_then(Value::as_u64).unwrap_or(0) as u32;
                let sheet = &self.model.sheets[sheetIdx];
                let physR = sheet.physicalRow(viewRow);
                let cell = sheet.getCell(physR, col);
                let val = cell.unpack(&self.model.strings);
                let fmtCode = &self.model.styles.get(cell.style).numFmtCode;
                let formatted = formatCellValue(&val, fmtCode, self.model.date1904);
                let formulaEntry = cell.formula.and_then(|fid| self.model.formulas.get(fid));
                let editInput = if let Some(entry) = formulaEntry {
                    format!("={}", entry.source)
                } else {
                    match &val {
                        CellValue::Empty => String::new(),
                        CellValue::Number(n) => numFmt::formatGeneralNumber(*n),
                        CellValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_owned(),
                        CellValue::Text(s) => s.clone(),
                        CellValue::Error(e) => e.asStr().to_owned(),
                    }
                };
                Ok((
                    json!({
                        "sheetId": sheet.id,
                        "row": viewRow,
                        "col": col,
                        "cellRef": formatCellRef(viewRow, col),
                        "input": editInput,
                        "display": formatted.text,
                        "value": val,
                        "styleId": cell.style,
                        "formula": formulaEntry.map(|e| format!("={}", e.source)),
                        "uncalculated": formulaEntry.is_some_and(|e| e.uncalculated),
                        "possiblyStale": formulaEntry.is_some_and(|e| e.possiblyStale),
                        "circular": formulaEntry.is_some_and(|e| e.circular),
                        "comment": sheet.comments.get(&(physR, col)),
                    }),
                    Vec::new(),
                ))
            }
            "excelRange" => {
                // 供 Agent `docRead` 使用的结构化 JSON 切片读取
                let sheetId = range.get("sheetId").and_then(Value::as_str).unwrap_or("");
                let sheetIdx = self.resolveSheetAndLoad(sheetId)?;
                let (r0, c0, r1, c1) = if let Some(a1) = range.get("a1Range").and_then(Value::as_str)
                    && let Some(parsed) = parseRangeRef(a1)
                {
                    (parsed.r0, parsed.c0, parsed.r1, parsed.c1)
                } else {
                    let rowStart = range.get("rowStart").and_then(Value::as_u64).unwrap_or(0) as u32;
                    let maxRows = range.get("rowLimit").and_then(Value::as_u64).unwrap_or(80).min(500) as u32;
                    let colStart = range.get("colStart").and_then(Value::as_u64).unwrap_or(0) as u32;
                    let maxCols = range.get("colLimit").and_then(Value::as_u64).unwrap_or(26).min(100) as u32;
                    let sheet = &self.model.sheets[sheetIdx];
                    let effR1 = rowStart
                        .saturating_add(maxRows.saturating_sub(1))
                        .min(sheet.maxRow);
                    let effC1 = colStart
                        .saturating_add(maxCols.saturating_sub(1))
                        .min(sheet.maxCol);
                    (rowStart, colStart, effR1, effC1)
                };
                Ok((self.buildJsonRange(sheetIdx, r0, r1, c0, c1), Vec::new()))
            }
            "excelRawText" => {
                let text = csv::serializeSheetToCsvWithOptions(
                    &self.model,
                    self.model.activeSheet,
                    self.model.csvDelimiter,
                    false,
                    true,
                );
                Ok((
                    json!({
                        "format": self.formatTag,
                        "delimiter": self.model.csvDelimiter.to_string(),
                        "encoding": self.model.csvEncoding,
                        "text": text,
                    }),
                    Vec::new(),
                ))
            }
            _ => Ok((self.buildMetaJson(), Vec::new())),
        }
    }

    fn buildMetaJson(&self) -> Value {
        let sheets: Vec<Value> = self
            .model
            .sheets
            .iter()
            .enumerate()
            .map(|(idx, s)| {
                json!({
                    "index": idx,
                    "id": s.id,
                    "name": s.name,
                    "loaded": s.loaded,
                    "hidden": s.hidden,
                    "rowCount": s.rowCount(),
                    "colCount": s.colCount(),
                    "freezeRows": s.freezeRows,
                    "freezeCols": s.freezeCols,
                    "defaultRowHeightPx": (s.defaultRowHeightPt * (96.0 / 72.0)).max(20.0),
                    "defaultColWidthPx": s.defaultColWidthPx,
                    "mergeCount": s.merges.ranges().len(),
                    "hasAutoFilter": s.autoFilter.is_some(),
                })
            })
            .collect();
        json!({
            "kind": "excel",
            "format": self.formatTag,
            "activeSheet": self.model.activeSheet,
            "date1904": self.model.date1904,
            "readOnly": self.model.readOnly,
            "readOnlyReason": self.model.readOnlyReason,
            "isTemplate": self.formatTag == "xltx",
            "isCsv": matches!(self.formatTag.as_str(), "csv" | "tsv"),
            "csvDelimiter": self.model.csvDelimiter.to_string(),
            "csvEncoding": self.model.csvEncoding,
            "hasVbaProject": self.model.hasVbaProject,
            "sheets": sheets,
        })
    }

    fn buildJsonRange(
        &self,
        sheetIdx: usize,
        r0: u32,
        r1: u32,
        c0: u32,
        c1: u32,
    ) -> Value {
        let sheet = &self.model.sheets[sheetIdx];
        let clampedR1 = r1.min(r0.saturating_add(500));
        let clampedC1 = c1.min(c0.saturating_add(100));
        let mut rowsOut = Vec::new();
        for viewR in r0..=clampedR1 {
            let physR = sheet.physicalRow(viewR);
            if sheet.hiddenRows.contains(&physR) {
                continue;
            }
            let mut cellsOut = Vec::new();
            for c in c0..=clampedC1 {
                let packed = sheet.getCell(physR, c);
                if packed.isTriviallyEmpty() {
                    continue;
                }
                let val = packed.unpack(&self.model.strings);
                let fmtCode = &self.model.styles.get(packed.style).numFmtCode;
                let display = formatCellValue(&val, fmtCode, self.model.date1904).text;
                let fEntry = packed.formula.and_then(|fid| self.model.formulas.get(fid));
                cellsOut.push(json!({
                    "row": viewR,
                    "col": c,
                    "ref": formatCellRef(viewR, c),
                    "display": display,
                    "value": val,
                    "styleId": packed.style,
                    "formula": fEntry.map(|e| format!("={}", e.source)),
                    "uncalculated": fEntry.is_some_and(|e| e.uncalculated),
                    "possiblyStale": fEntry.is_some_and(|e| e.possiblyStale),
                    "circular": fEntry.is_some_and(|e| e.circular),
                }));
            }
            if !cellsOut.is_empty() {
                rowsOut.push(json!({ "row": viewR, "cells": cellsOut }));
            }
        }
        json!({
            "sheetId": sheet.id,
            "sheetName": sheet.name,
            "rowStart": r0,
            "rowEnd": clampedR1,
            "colStart": c0,
            "colEnd": clampedC1,
            "totalRows": sheet.rowCount(),
            "totalCols": sheet.colCount(),
            "merges": sheet.merges.inViewport(CellRange { r0, c0, r1: clampedR1, c1: clampedC1 }),
            "rows": rowsOut,
        })
    }

    /// 执行单个 `ExcelOp`，返回受影响标识列表（供 `Changed`/`Recalculated` 事件与 Agent 回传）。
    pub fn applyOp(&mut self, op: &ExcelOp) -> Result<Vec<String>, DocError> {
        if self.model.readOnly {
            return Err(DocError::forbidden(
                self.model
                    .readOnlyReason
                    .clone()
                    .unwrap_or_else(|| "当前电子表格为只读模式".to_owned()),
            ));
        }

        match op {
            ExcelOp::SetCells { sheetId, edits } => {
                let sheetIdx = self.resolveSheetAndLoad(sheetId)?;
                if edits.is_empty() {
                    return Ok(Vec::new());
                }
                let mut changedCoords = Vec::with_capacity(edits.len());
                let mut touchedFormula = false;

                for edit in edits {
                    let physR = self.model.sheets[sheetIdx].physicalRow(edit.row);
                    let c = edit.col;
                    if physR > 1_048_575 || c > 16_383 {
                        return Err(DocError::bad("单元格坐标超出 Excel 上限"));
                    }

                    // 解散所属共享公式组（`CDE-D6`）
                    let prevCell = self.model.sheets[sheetIdx].getCell(physR, c);
                    if let Some(prevFid) = prevCell.formula {
                        touchedFormula = true;
                        if let Some(si) = self
                            .model
                            .formulas
                            .get(prevFid)
                            .and_then(|e| e.sharedGroup)
                        {
                            self.dissolveSharedGroup(sheetIdx, si);
                        }
                    }

                    match parseUserCellInput(&edit.input) {
                        UserCellInput::Formula(src) => {
                            touchedFormula = true;
                            let fid = self.model.formulas.insert(FormulaEntry {
                                source: src,
                                isArray: false,
                                arrayRef: None,
                                sharedGroup: None,
                                uncalculated: false,
                                possiblyStale: false,
                                circular: false,
                                cachedRawValue: None,
                                modified: true,
                            });
                            let nextCell = PackedCell {
                                bits: prevCell.bits,
                                style: prevCell.style,
                                formula: Some(fid),
                            };
                            self.model.sheets[sheetIdx].setCell(physR, c, nextCell);
                        }
                        UserCellInput::Value(val) => {
                            let packed = val.pack(&mut self.model.strings, prevCell.style, None);
                            self.model.sheets[sheetIdx].setCell(physR, c, packed);
                        }
                    }
                    self.model.sheets[sheetIdx].dirtyRows.insert(physR);
                    changedCoords.push((sheetIdx, physR, c));
                }

                // 若存在尚未加载的其他工作表，先全量加载并同步依赖图，确保跨表公式与反向依赖全部重算
                if self.model.sheets.iter().any(|s| !s.loaded) {
                    self.ensureAllSheetsLoadedAndSync()?;
                }

                let report = self.engine.recalculateChanged(&mut self.model, &changedCoords);
                if touchedFormula || !report.recalculated.is_empty() {
                    self.model.formulaTouched = true;
                }
                for &(sIdx, r, _c) in &report.recalculated {
                    if let Some(s) = self.model.sheets.get_mut(sIdx) {
                        s.dirtyRows.insert(r);
                    }
                }
                self.lastRecalc = report.clone();

                let mut affected = Vec::new();
                for &(sIdx, r, c) in changedCoords.iter().chain(report.recalculated.iter()) {
                    if let Some(s) = self.model.sheets.get(sIdx) {
                        let tag = format!("{}!{}", s.id, formatCellRef(r, c));
                        if !affected.contains(&tag) {
                            affected.push(tag);
                        }
                    }
                }
                Ok(affected)
            }
            ExcelOp::SetStyle {
                sheetId,
                ranges,
                stylePatch,
            } => {
                let sheetIdx = self.resolveSheetAndLoad(sheetId)?;
                let mut affected = Vec::new();
                for rIn in ranges {
                    let rng = rIn.resolve()?;
                    if (rng.r1 - rng.r0 + 1) as u64 * (rng.c1 - rng.c0 + 1) as u64 > 200_000 {
                        return Err(DocError::bad("单次样式修改不能超过 200,000 单元格"));
                    }
                    for r in rng.r0..=rng.r1 {
                        let physR = self.model.sheets[sheetIdx].physicalRow(r);
                        for c in rng.c0..=rng.c1 {
                            let mut cell = self.model.sheets[sheetIdx].getCell(physR, c);
                            cell.style = self.model.styles.applyPatch(cell.style, stylePatch);
                            self.model.sheets[sheetIdx].setCell(physR, c, cell);
                        }
                        self.model.sheets[sheetIdx].dirtyRows.insert(physR);
                    }
                    affected.push(format!("style:{}:{}", self.model.sheets[sheetIdx].id, rng.toA1()));
                }
                Ok(affected)
            }
            ExcelOp::Merge { sheetId, range } => {
                let sheetIdx = self.resolveSheetAndLoad(sheetId)?;
                let rng = range.resolve()?;
                self.model.sheets[sheetIdx].merges.add(rng);
                self.model.sheets[sheetIdx].structuralDirty = true;
                Ok(vec![format!("merge:{}:{}", self.model.sheets[sheetIdx].id, rng.toA1())])
            }
            ExcelOp::Unmerge { sheetId, range } => {
                let sheetIdx = self.resolveSheetAndLoad(sheetId)?;
                let rng = range.resolve()?;
                self.model.sheets[sheetIdx].merges.removeIntersecting(rng);
                self.model.sheets[sheetIdx].structuralDirty = true;
                Ok(vec![format!("unmerge:{}:{}", self.model.sheets[sheetIdx].id, rng.toA1())])
            }
            ExcelOp::InsertRows {
                sheetId,
                index,
                count,
            } => {
                let sheetIdx = self.resolveSheetAndLoad(sheetId)?;
                let cnt = (*count).clamp(1, 500);
                self.shiftSheetAxis(sheetIdx, true, *index, cnt as i64)?;
                Ok(vec![format!("insertRows:{}:{index}+{cnt}", self.model.sheets[sheetIdx].id)])
            }
            ExcelOp::DeleteRows {
                sheetId,
                index,
                count,
            } => {
                let sheetIdx = self.resolveSheetAndLoad(sheetId)?;
                let cnt = (*count).clamp(1, 500);
                self.shiftSheetAxis(sheetIdx, true, *index, -(cnt as i64))?;
                Ok(vec![format!("deleteRows:{}:{index}-{cnt}", self.model.sheets[sheetIdx].id)])
            }
            ExcelOp::InsertCols {
                sheetId,
                index,
                count,
            } => {
                let sheetIdx = self.resolveSheetAndLoad(sheetId)?;
                let cnt = (*count).clamp(1, 200);
                self.shiftSheetAxis(sheetIdx, false, *index, cnt as i64)?;
                Ok(vec![format!("insertCols:{}:{index}+{cnt}", self.model.sheets[sheetIdx].id)])
            }
            ExcelOp::DeleteCols {
                sheetId,
                index,
                count,
            } => {
                let sheetIdx = self.resolveSheetAndLoad(sheetId)?;
                let cnt = (*count).clamp(1, 200);
                self.shiftSheetAxis(sheetIdx, false, *index, -(cnt as i64))?;
                Ok(vec![format!("deleteCols:{}:{index}-{cnt}", self.model.sheets[sheetIdx].id)])
            }
            ExcelOp::Resize {
                sheetId,
                axis,
                index,
                sizePx,
            } => {
                if !sizePx.is_finite() {
                    return Err(DocError::bad("行高或列宽必须是有限数值"));
                }
                let sheetIdx = self.resolveSheetAndLoad(sheetId)?;
                let px = sizePx.clamp(14.0, 960.0);
                if axis.eq_ignore_ascii_case("row") {
                    let physR = self.model.sheets[sheetIdx].physicalRow(*index);
                    if physR > 1_048_575 {
                        return Err(DocError::bad("行号超出 Excel 上限"));
                    }
                    self.model.sheets[sheetIdx]
                        .rowHeights
                        .insert(physR, px * (72.0 / 96.0));
                    self.model.sheets[sheetIdx].dirtyRows.insert(physR);
                } else {
                    if *index > 16_383 {
                        return Err(DocError::bad("列号超出 Excel 上限"));
                    }
                    self.model.sheets[sheetIdx].colWidthsPx.insert(*index, px);
                    self.model.sheets[sheetIdx].structuralDirty = true;
                }
                Ok(vec![format!("resize:{}:{axis}:{index}", self.model.sheets[sheetIdx].id)])
            }
            ExcelOp::SheetManage {
                action,
                sheetId,
                name,
                targetIndex,
                freezeRows,
                freezeCols,
            } => self.applySheetManage(
                action,
                sheetId.as_deref(),
                name.as_deref(),
                *targetIndex,
                *freezeRows,
                *freezeCols,
            ),
            ExcelOp::SortFilter {
                sheetId,
                range,
                sortSpecs,
                filterPredicates,
                clearFilter,
            } => {
                let sheetIdx = self.resolveSheetAndLoad(sheetId)?;
                self.applySortFilter(
                    sheetIdx,
                    range.as_ref(),
                    sortSpecs,
                    filterPredicates,
                    *clearFilter,
                )
            }
            ExcelOp::SetRawCsvText { text } => {
                if !matches!(self.formatTag.as_str(), "csv" | "tsv") {
                    return Err(DocError::bad("仅 CSV / TSV 文档支持纯文本模式编辑"));
                }
                let updated = csv::openCsvWorkbook(
                    text.as_bytes(),
                    &self.formatTag,
                    self.model
                        .sheets
                        .first()
                        .map(|s| s.name.as_str())
                        .unwrap_or("Sheet1"),
                )?;
                self.model = updated;
                self.engine.rebuildGraph(&mut self.model);
                Ok(vec!["csvRawText".to_owned()])
            }
        }
    }

    fn dissolveSharedGroup(&mut self, sheetIdx: usize, si: u32) {
        let Some(group) = self.model.sheets[sheetIdx].sharedGroups.remove(&si) else {
            return;
        };
        for (r, c) in group.members {
            let cell = self.model.sheets[sheetIdx].getCell(r, c);
            if let Some(fid) = cell.formula
                && let Some(entry) = self.model.formulas.getMut(fid)
            {
                entry.sharedGroup = None;
                entry.modified = true;
            }
            self.model.sheets[sheetIdx].dirtyRows.insert(r);
        }
    }

    fn shiftSheetAxis(
        &mut self,
        sheetIdx: usize,
        isRow: bool,
        index: u32,
        delta: i64,
    ) -> Result<(), DocError> {
        // 增删行列前先加载所有未加载工作表，确保跨表引用同步改写
        self.ensureAllSheetsLoadedAndSync()?;

        // 先解散目标工作表的共享公式组（避免共享主/从偏移错位）
        let groupIds: Vec<u32> = self.model.sheets[sheetIdx]
            .sharedGroups
            .keys()
            .copied()
            .collect();
        for si in groupIds {
            self.dissolveSharedGroup(sheetIdx, si);
        }

        let shiftAxisCoord = |coord: u32, maxCoord: u32| -> Option<u32> {
            if delta > 0 {
                if coord >= index {
                    let next = coord as i64 + delta;
                    (next <= maxCoord as i64).then_some(next as u32)
                } else {
                    Some(coord)
                }
            } else {
                let del = (-delta) as u32;
                if coord >= index && coord < index.saturating_add(del) {
                    None
                } else if coord >= index.saturating_add(del) {
                    Some(coord - del)
                } else {
                    Some(coord)
                }
            }
        };

        let sheet = &mut self.model.sheets[sheetIdx];
        if sheet.viewRowMap.is_some() {
            xlsxPatcher::applyPhysicalRowOrder(sheet);
        }

        let mut movedCells = Vec::new();
        sheet.iterAllNonEmpty(|r, c, cell| {
            let nextCoord = if isRow {
                shiftAxisCoord(r, 1_048_575).map(|nr| (nr, c))
            } else {
                shiftAxisCoord(c, 16_383).map(|nc| (r, nc))
            };
            if let Some((nr, nc)) = nextCoord {
                movedCells.push((nr, nc, cell));
            }
        });

        sheet.chunks.clear();
        sheet.hasAnyCell = false;
        sheet.maxRow = 0;
        sheet.maxCol = 0;
        for (nr, nc, cell) in movedCells {
            sheet.setCell(nr, nc, cell);
        }

        // 同步平移行高/隐藏行、列宽/隐藏列、批注与自动筛选区间
        if isRow {
            let oldHeights = std::mem::take(&mut sheet.rowHeights);
            for (r, h) in oldHeights {
                if let Some(nr) = shiftAxisCoord(r, 1_048_575) {
                    sheet.rowHeights.insert(nr, h);
                }
            }
            let oldHidden = std::mem::take(&mut sheet.hiddenRows);
            for r in oldHidden {
                if let Some(nr) = shiftAxisCoord(r, 1_048_575) {
                    sheet.hiddenRows.insert(nr);
                }
            }
        } else {
            let oldWidths = std::mem::take(&mut sheet.colWidthsPx);
            for (c, w) in oldWidths {
                if let Some(nc) = shiftAxisCoord(c, 16_383) {
                    sheet.colWidthsPx.insert(nc, w);
                }
            }
            let oldHidden = std::mem::take(&mut sheet.hiddenCols);
            for c in oldHidden {
                if let Some(nc) = shiftAxisCoord(c, 16_383) {
                    sheet.hiddenCols.insert(nc);
                }
            }
        }

        let oldComments = std::mem::take(&mut sheet.comments);
        for ((r, c), text) in oldComments {
            let nextCoord = if isRow {
                shiftAxisCoord(r, 1_048_575).map(|nr| (nr, c))
            } else {
                shiftAxisCoord(c, 16_383).map(|nc| (r, nc))
            };
            if let Some(key) = nextCoord {
                sheet.comments.insert(key, text);
            }
        }

        if let Some(af) = sheet.autoFilter.take()
            && let Some(shiftedRange) = shiftRangeForAxisEdit(af.range, isRow, index, delta)
        {
            sheet.autoFilter = Some(AutoFilterState {
                range: shiftedRange,
                predicates: af.predicates,
            });
        }

        // 同步平移合并区
        let shiftedMerges: Vec<CellRange> = sheet
            .merges
            .ranges()
            .iter()
            .filter_map(|&rng| shiftRangeForAxisEdit(rng, isRow, index, delta))
            .collect();
        sheet.merges.setAll(shiftedMerges);
        sheet.structuralDirty = true;

        // 重写全工作簿受影响的公式引用并重算
        rewriteFormulasForAxisEdit(&mut self.model, sheetIdx, isRow, index, delta);
        self.model.formulaTouched = true;
        self.lastRecalc = self.engine.recalculateAll(&mut self.model);
        Ok(())
    }

    fn applySheetManage(
        &mut self,
        action: &str,
        sheetId: Option<&str>,
        name: Option<&str>,
        targetIndex: Option<usize>,
        freezeRows: Option<u32>,
        freezeCols: Option<u32>,
    ) -> Result<Vec<String>, DocError> {
        match action {
            "add" => {
                let nextIdNum = self.model.nextSheetIdNum();
                let newName = name
                    .map(xlsxWriter::sanitizeSheetName)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("Sheet{nextIdNum}"));
                let id = format!("sheet{nextIdNum}");
                let mut sheet =
                    SheetGrid::new(id.clone(), newName, nextIdNum, ChunkShape::Narrow256x16);
                sheet.structuralDirty = true;
                self.model.sheets.push(sheet);
                self.model.activeSheet = self.model.sheets.len() - 1;
                self.model.workbookMetaDirty = true;
                Ok(vec![format!("sheet:add:{id}")])
            }
            "rename" => {
                let sid = sheetId.ok_or_else(|| DocError::bad("缺少 sheetId"))?;
                let idx = self.resolveSheetAndLoad(sid)?;
                let nextName = name
                    .map(xlsxWriter::sanitizeSheetName)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| DocError::bad("工作表名称不能为空"))?;
                self.model.sheets[idx].name = nextName;
                self.model.workbookMetaDirty = true;
                Ok(vec![format!("sheet:rename:{sid}")])
            }
            "delete" => {
                if self.model.sheets.len() <= 1 {
                    return Err(DocError::bad("工作簿至少需要保留一个工作表"));
                }
                let sid = sheetId.ok_or_else(|| DocError::bad("缺少 sheetId"))?;
                let idx = self.resolveSheetAndLoad(sid)?;
                self.model.sheets.remove(idx);
                if self.model.activeSheet >= self.model.sheets.len() {
                    self.model.activeSheet = self.model.sheets.len() - 1;
                }
                self.model.workbookMetaDirty = true;
                self.engine.rebuildGraph(&mut self.model);
                Ok(vec![format!("sheet:delete:{sid}")])
            }
            "reorder" => {
                let sid = sheetId.ok_or_else(|| DocError::bad("缺少 sheetId"))?;
                let idx = self.resolveSheetAndLoad(sid)?;
                let target = targetIndex
                    .unwrap_or(0)
                    .min(self.model.sheets.len().saturating_sub(1));
                let item = self.model.sheets.remove(idx);
                self.model.sheets.insert(target, item);
                self.model.activeSheet = target;
                self.model.workbookMetaDirty = true;
                self.engine.rebuildGraph(&mut self.model);
                Ok(vec![format!("sheet:reorder:{sid}")])
            }
            "freeze" => {
                let sid = sheetId.unwrap_or("");
                let idx = self.resolveSheetAndLoad(sid)?;
                self.model.sheets[idx].freezeRows = freezeRows.unwrap_or(0).min(100);
                self.model.sheets[idx].freezeCols = freezeCols.unwrap_or(0).min(50);
                self.model.sheets[idx].structuralDirty = true;
                Ok(vec![format!("sheet:freeze:{}", self.model.sheets[idx].id)])
            }
            _ => Err(DocError::bad(format!("不支持的工作表管理动作：{action}"))),
        }
    }

    fn applySortFilter(
        &mut self,
        sheetIdx: usize,
        rangeOpt: Option<&CellRangeInput>,
        sortSpecs: &[SortSpec],
        filterPredicates: &[FilterPredicate],
        clearFilter: bool,
    ) -> Result<Vec<String>, DocError> {
        let rng = if let Some(rIn) = rangeOpt {
            rIn.resolve()?
        } else {
            let s = &self.model.sheets[sheetIdx];
            CellRange {
                r0: 0,
                c0: 0,
                r1: s.maxRow,
                c1: s.maxCol,
            }
        };

        if clearFilter {
            self.model.sheets[sheetIdx].hiddenRows.clear();
            self.model.sheets[sheetIdx].autoFilter = None;
            self.model.sheets[sheetIdx].viewRowMap = None;
            self.model.sheets[sheetIdx].structuralDirty = true;
            return Ok(vec![format!("clearFilter:{}", self.model.sheets[sheetIdx].id)]);
        }

        // 会话内排序：先构建视图行映射，保存时按 Excel 语义物理重排（§2.2）
        if !sortSpecs.is_empty() && rng.r1 > rng.r0 {
            let totalRows = self.model.sheets[sheetIdx].rowCount();
            let mut order: Vec<u32> = (0..totalRows).collect();
            let dataStart = (rng.r0 + 1) as usize;
            let dataEnd = (rng.r1 as usize + 1).min(order.len());
            if dataStart < dataEnd {
                let sheetRef = &self.model.sheets[sheetIdx];
                let poolRef = &self.model.strings;
                order[dataStart..dataEnd].sort_by(|&a, &b| {
                    for spec in sortSpecs {
                        let col = rng.c0 + spec.colOffset;
                        let va = sheetRef.getCell(a, col).unpack(poolRef);
                        let vb = sheetRef.getCell(b, col).unpack(poolRef);
                        let mut ord = compareCellValues(&va, &vb);
                        if spec.descending {
                            ord = ord.reverse();
                        }
                        if ord != std::cmp::Ordering::Equal {
                            return ord;
                        }
                    }
                    a.cmp(&b)
                });
                self.model.sheets[sheetIdx].viewRowMap = Some(order);
                self.model.sheets[sheetIdx].structuralDirty = true;
            }
        }

        // 自动筛选：按谓词更新隐藏行集合与 autoFilter 元数据
        if !filterPredicates.is_empty() {
            let mut hidden = self.model.sheets[sheetIdx].hiddenRows.clone();
            for r in (rng.r0 + 1)..=rng.r1 {
                hidden.remove(&r);
                let mut visible = true;
                for pred in filterPredicates {
                    let col = rng.c0 + pred.colOffset;
                    let cell = self.model.sheets[sheetIdx].getCell(r, col);
                    let val = cell.unpack(&self.model.strings);
                    let fmtCode = &self.model.styles.get(cell.style).numFmtCode;
                    let text = formatCellValue(&val, fmtCode, self.model.date1904).text;
                    if !pred.allowedValues.is_empty()
                        && !pred
                            .allowedValues
                            .iter()
                            .any(|allowed| allowed.eq_ignore_ascii_case(&text))
                    {
                        visible = false;
                        break;
                    }
                    if let Some(sub) = &pred.contains
                        && !sub.is_empty()
                        && !text.to_lowercase().contains(&sub.to_lowercase())
                    {
                        visible = false;
                        break;
                    }
                }
                if !visible {
                    hidden.insert(r);
                }
            }
            self.model.sheets[sheetIdx].hiddenRows = hidden;
            self.model.sheets[sheetIdx].autoFilter = Some(AutoFilterState {
                range: rng,
                predicates: filterPredicates.to_vec(),
            });
            self.model.sheets[sheetIdx].structuralDirty = true;
        }

        Ok(vec![format!("sortFilter:{}:{}", self.model.sheets[sheetIdx].id, rng.toA1())])
    }

    /// 跨全工作表检索格式化值与公式文本。
    pub fn search(
        &mut self,
        query: &str,
        regexMode: bool,
        caseSensitive: bool,
        maxHits: usize,
    ) -> Result<Value, DocError> {
        self.ensureAllSheetsLoadedAndSync()?;
        let q = query.trim();
        if q.is_empty() {
            return Ok(json!({ "hits": [], "totalHits": 0, "truncated": false }));
        }
        let limit = if maxHits == 0 { 200 } else { maxHits.min(1000) };
        let compiledRe = if regexMode {
            Some(
                RegexBuilder::new(q)
                    .case_insensitive(!caseSensitive)
                    .size_limit(2 * 1024 * 1024)
                    .build()
                    .map_err(|_| DocError::bad("搜索正则表达式语法无效"))?,
            )
        } else {
            None
        };
        let qLower = q.to_lowercase();

        let mut hits = Vec::new();
        let mut truncated = false;

        'outer: for sheet in &self.model.sheets {
            let mut entries = Vec::new();
            sheet.iterAllNonEmpty(|r, c, cell| entries.push((r, c, cell)));
            entries.sort_unstable_by_key(|&(r, c, _)| (r, c));

            for (r, c, cell) in entries {
                let val = cell.unpack(&self.model.strings);
                let fmtCode = &self.model.styles.get(cell.style).numFmtCode;
                let display = formatCellValue(&val, fmtCode, self.model.date1904).text;
                let formulaText = cell
                    .formula
                    .and_then(|fid| self.model.formulas.get(fid))
                    .map(|e| format!("={}", e.source));

                let matchesTarget = |s: &str| -> bool {
                    if let Some(re) = &compiledRe {
                        re.is_match(s)
                    } else if caseSensitive {
                        s.contains(q)
                    } else {
                        s.to_lowercase().contains(&qLower)
                    }
                };

                let matchedDisplay = matchesTarget(&display);
                let matchedFormula = formulaText.as_deref().is_some_and(matchesTarget);
                if matchedDisplay || matchedFormula {
                    hits.push(json!({
                        "sheetId": sheet.id,
                        "sheetName": sheet.name,
                        "row": r,
                        "col": c,
                        "cellRef": formatCellRef(r, c),
                        "snippet": if matchedDisplay { display } else { formulaText.clone().unwrap_or_default() },
                        "formula": formulaText,
                    }));
                    if hits.len() >= limit {
                        truncated = true;
                        break 'outer;
                    }
                }
            }
        }

        Ok(json!({
            "hits": hits,
            "totalHits": hits.len(),
            "truncated": truncated,
        }))
    }

    /// 生成供 Agent `docInspect` 使用的工作簿结构摘要（`docs/codaDocsExcelDesign.md` §6）。
    pub fn inspectSummary(&mut self) -> Value {
        let _ = self.ensureAllSheetsLoadedAndSync();
        let mut totalFormulas = 0usize;
        let mut totalUncalculated = 0usize;
        let mut sheetsInfo = Vec::new();

        for sheet in &self.model.sheets {
            let st = sheet.stats(&self.model.formulas);
            totalFormulas += st.formulaCount;
            totalUncalculated += st.uncalculatedCount;

            // 首行表头预览（最多 20 列）
            let mut headerPreview = Vec::new();
            let previewCols = sheet.colCount().min(20);
            for c in 0..previewCols {
                let cell = sheet.getCell(0, c);
                let val = cell.unpack(&self.model.strings);
                let code = &self.model.styles.get(cell.style).numFmtCode;
                headerPreview.push(formatCellValue(&val, code, self.model.date1904).text);
            }

            sheetsInfo.push(json!({
                "id": sheet.id,
                "name": sheet.name,
                "hidden": sheet.hidden,
                "rowCount": sheet.rowCount(),
                "colCount": sheet.colCount(),
                "nonEmptyCells": st.cellCount,
                "formulaCount": st.formulaCount,
                "uncalculatedCount": st.uncalculatedCount,
                "mergeCount": sheet.merges.ranges().len(),
                "freezeRows": sheet.freezeRows,
                "freezeCols": sheet.freezeCols,
                "headerPreview": headerPreview,
            }));
        }

        json!({
            "kind": "excel",
            "format": self.formatTag,
            "sheetCount": self.model.sheets.len(),
            "totalFormulas": totalFormulas,
            "totalUncalculated": totalUncalculated,
            "date1904": self.model.date1904,
            "hasVbaProject": self.model.hasVbaProject,
            "readOnly": self.model.readOnly,
            "sheets": sheetsInfo,
        })
    }

    /// 构造最近一次重算结果的受影响单元格摘要（供 `recalculated` 事件与 Agent `docEdit` 使用）。
    pub fn lastRecalcSummary(&self) -> Value {
        let mut seen = HashSet::new();
        let mut recalculatedCells = Vec::new();
        for &(sIdx, r, c) in &self.lastRecalc.recalculated {
            if !seen.insert((sIdx, r, c)) {
                continue;
            }
            if let Some(sheet) = self.model.sheets.get(sIdx) {
                let cell = sheet.getCell(r, c);
                let val = cell.unpack(&self.model.strings);
                let fmtCode = &self.model.styles.get(cell.style).numFmtCode;
                recalculatedCells.push(json!({
                    "sheetId": sheet.id,
                    "sheetName": sheet.name,
                    "row": r,
                    "col": c,
                    "ref": formatCellRef(r, c),
                    "display": formatCellValue(&val, fmtCode, self.model.date1904).text,
                    "value": val,
                }));
            }
        }
        let uncalcList: Vec<String> = self
            .lastRecalc
            .uncalculatedCells
            .iter()
            .filter_map(|&(sIdx, r, c)| {
                self.model
                    .sheets
                    .get(sIdx)
                    .map(|s| format!("{}!{}", s.name, formatCellRef(r, c)))
            })
            .collect();
        let staleList: Vec<String> = self
            .lastRecalc
            .possiblyStaleCells
            .iter()
            .filter_map(|&(sIdx, r, c)| {
                self.model
                    .sheets
                    .get(sIdx)
                    .map(|s| format!("{}!{}", s.name, formatCellRef(r, c)))
            })
            .collect();
        let circularList: Vec<String> = self
            .lastRecalc
            .circularCells
            .iter()
            .filter_map(|&(sIdx, r, c)| {
                self.model
                    .sheets
                    .get(sIdx)
                    .map(|s| format!("{}!{}", s.name, formatCellRef(r, c)))
            })
            .collect();

        json!({
            "recalculated": recalculatedCells,
            "uncalculatedCells": uncalcList,
            "possiblyStaleCells": staleList,
            "circularCells": circularList,
        })
    }

    /// 原位保存序列化：`.xlsx`/`.xlsm`/`.xltx` 走按行局部写回，`.csv`/`.tsv` 走原分隔符写出（保留隐藏行）。
    pub fn serializeInPlace(&mut self) -> Result<Vec<u8>, DocError> {
        self.serializeForTarget(None)
    }

    /// 按目标扩展名序列化保存（支持 `.xlsm`/`.xltx` 另存 `.xlsx` 自动剥离宏与修正 ContentType，及旧格式升级另存 `.xlsx`）。
    pub fn serializeForTarget(&mut self, targetFormat: Option<&str>) -> Result<Vec<u8>, DocError> {
        let targetNorm = targetFormat
            .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        if let Some(ref target) = targetNorm {
            match target.as_str() {
                "xlsx" => {
                    if self.model.originalBytes.is_some()
                        && matches!(self.formatTag.as_str(), "xlsx" | "xlsm" | "xltx")
                    {
                        return xlsxPatcher::ensureAndPatchOrExportXlsxWithTarget(
                            &mut self.model,
                            Some("xlsx"),
                        );
                    }
                    self.ensureAllSheetsLoadedAndSync()?;
                    return xlsxWriter::writeWorkbookToXlsxBytes(&mut self.model);
                }
                "csv" => {
                    let text = csv::serializeSheetToCsvWithOptions(
                        &self.model,
                        self.model.activeSheet,
                        ',',
                        false,
                        true,
                    );
                    return Ok(text.into_bytes());
                }
                "tsv" => {
                    let text = csv::serializeSheetToCsvWithOptions(
                        &self.model,
                        self.model.activeSheet,
                        '\t',
                        false,
                        true,
                    );
                    return Ok(text.into_bytes());
                }
                _ => {}
            }
        }

        match self.formatTag.as_str() {
            "csv" | "tsv" => {
                let text = csv::serializeSheetToCsvWithOptions(
                    &self.model,
                    self.model.activeSheet,
                    self.model.csvDelimiter,
                    false,
                    true,
                );
                Ok(text.into_bytes())
            }
            "xlsx" | "xlsm" | "xltx" => {
                xlsxPatcher::ensureAndPatchOrExportXlsxWithTarget(&mut self.model, None)
            }
            other => Err(DocError::forbidden(format!(
                ".{other} 为只读格式，请导出或另存为 .xlsx 副本"
            ))),
        }
    }

    /// 导出为目标格式（`.xlsx` / `.csv` / `.tsv`；CSV 导出默认开启防公式注入转义 `CDE-D10`）。
    pub fn exportAs(&mut self, targetFormat: &str) -> Result<(String, Vec<u8>), DocError> {
        let fmt = targetFormat
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase();
        match fmt.as_str() {
            "xlsx" => {
                self.ensureAllSheetsLoadedAndSync()?;
                let bytes = xlsxWriter::writeWorkbookToXlsxBytes(&mut self.model)?;
                Ok((
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".to_owned(),
                    bytes,
                ))
            }
            "csv" => {
                let text =
                    csv::serializeSheetToCsv(&self.model, self.model.activeSheet, ',', true);
                let mut out = Vec::with_capacity(text.len() + 3);
                // UTF-8 BOM 让 Excel 打开中文 CSV 不乱码
                out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
                out.extend_from_slice(text.as_bytes());
                Ok(("text/csv; charset=utf-8".to_owned(), out))
            }
            "tsv" => {
                let text =
                    csv::serializeSheetToCsv(&self.model, self.model.activeSheet, '\t', true);
                Ok(("text/tab-separated-values; charset=utf-8".to_owned(), text.into_bytes()))
            }
            _ => Err(DocError::new(
                400,
                "UNSUPPORTED",
                format!("电子表格暂不支持导出为 .{fmt}"),
            )),
        }
    }
}
