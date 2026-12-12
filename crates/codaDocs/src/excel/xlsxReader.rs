//! 流式按 Sheet 懒加载 `.xlsx` / `.xlsm` / `.xltx` 读取器（`docs/codaDocsExcelDesign.md` §2.2）。
//!
//! - 复用 `codaDocs::container::ZipPackage` 与 `ooxml::opc::validateSafeXml` 全部安全预检；
//! - 打开时仅解析 `workbook.xml`、`styles.xml`、`sharedStrings.xml` 与激活的工作表，其余 Sheet 在切换或被公式跨表引用时按需加载；
//! - 在 `sheetN.xml` 中精确记录每一行 `<row>...</row>` 的字节区间，供 `xlsxPatcher` 做按行局部写回；
//! - 展开 `t="shared"` 共享公式，记录 `t="array"` 数组公式区域，解析公式时剥离 `_xlfn.` / `_xlws.` 前缀并留存原始缓存 `<v>`。

use super::{
    grid::{
        AutoFilterState, CachedXmlValue, CellRange, ChunkShape, ExcelError, FormulaEntry,
        PackedCell, SharedFormulaGroup, SheetGrid, TableDef, WorkbookModel, excelCharsToPx,
        parseCellRef, parseRangeRef, shiftFormulaRelative,
    },
    style::StyleTable,
};
use crate::{
    container::ZipPackage,
    error::DocError,
    ooxml::{
        opc::{Relationships, localName, resolveOpcTarget, validateSafeXml},
        theme::parseThemeXml,
    },
};
use quick_xml::{Reader, XmlVersion, events::Event};
use std::{
    collections::{BTreeMap, HashMap},
    io::Cursor,
};

/// 打开 `.xlsx` / `.xlsm` / `.xltx` 字节流（只立即解析激活工作表，其余按需懒加载）。
pub fn openXlsxWorkbook(bytes: &[u8], sourceFormat: &str) -> Result<WorkbookModel, DocError> {
    let mut pkg = ZipPackage::open(Cursor::new(bytes))?;
    let hasVbaProject = pkg.entryInfo("xl/vbaProject.bin").is_some();

    // 1. 解析 workbook.xml 路径（通过根 _rels/.rels 查找，缺省回退 xl/workbook.xml）
    let wbPath = resolveWorkbookPath(&mut pkg)?;
    let wbBytes = pkg
        .readEntry(&wbPath)?
        .ok_or_else(|| DocError::new(400, "MALFORMED", "工作簿缺少主部件"))?;
    validateSafeXml(&wbBytes)?;
    let wbRels = readRelsIfPresent(&mut pkg, &wbPath)?;

    let mut model = WorkbookModel {
        sheets: Vec::new(),
        activeSheet: 0,
        sourceFormat: sourceFormat.to_owned(),
        originalBytes: Some(bytes.to_vec()),
        hasVbaProject,
        ..WorkbookModel::default()
    };

    // 2. 解析 workbook.xml（Sheet 清单、activeTab、date1904、calcPr、definedNames）
    parseWorkbookXml(&wbBytes, &wbPath, &wbRels, &mut model)?;
    if model.sheets.is_empty() {
        model.sheets.push(SheetGrid::new(
            "sheet1".to_owned(),
            "Sheet1".to_owned(),
            1,
            ChunkShape::Narrow256x16,
        ));
    }
    if model.activeSheet >= model.sheets.len() {
        model.activeSheet = 0;
    }

    // 3. 解析主题、样式表与共享字符串表
    let theme = findRelByTypeSuffix(&wbRels, "/theme")
        .and_then(|t| resolveOpcTarget(&wbPath, t).ok())
        .and_then(|p| pkg.readEntry(&p).ok().flatten())
        .and_then(|b| parseThemeXml(&b).ok());

    if let Some(stylesTarget) = findRelByTypeSuffix(&wbRels, "/styles")
        && let Ok(stylesPath) = resolveOpcTarget(&wbPath, stylesTarget)
        && let Ok(Some(stylesBytes)) = pkg.readEntry(&stylesPath)
    {
        model.styles = StyleTable::parseStylesXml(&stylesBytes, theme.as_ref())?;
    }

    if let Some(sstTarget) = findRelByTypeSuffix(&wbRels, "/sharedStrings")
        && let Ok(sstPath) = resolveOpcTarget(&wbPath, sstTarget)
        && let Ok(Some(sstBytes)) = pkg.readEntry(&sstPath)
    {
        model.sharedStringsRaw = parseSharedStringsXml(&sstBytes)?;
    }

    // 4. 仅解析激活的 Sheet（其余 Sheet 保持 loaded = false 等待按需加载）
    let activeIdx = model.activeSheet;
    loadSheetIntoModel(&mut pkg, &mut model, activeIdx)?;

    Ok(model)
}

/// 确保第 `sheetIdx` 个工作表已加载（懒加载入口）。
pub fn ensureSheetLoaded(model: &mut WorkbookModel, sheetIdx: usize) -> Result<(), DocError> {
    if model.sheets.get(sheetIdx).is_none_or(|s| s.loaded) {
        return Ok(());
    }
    let Some(bytes) = model.originalBytes.clone() else {
        if let Some(s) = model.sheets.get_mut(sheetIdx) {
            s.loaded = true;
        }
        return Ok(());
    };
    let mut pkg = ZipPackage::open(Cursor::new(&bytes))?;
    loadSheetIntoModel(&mut pkg, model, sheetIdx)
}

/// 确保所有工作表均已加载（全文检索、导出或跨表引用前调用）。
pub fn ensureAllSheetsLoaded(model: &mut WorkbookModel) -> Result<(), DocError> {
    if model.sheets.iter().all(|s| s.loaded) {
        return Ok(());
    }
    let Some(bytes) = model.originalBytes.clone() else {
        for s in &mut model.sheets {
            s.loaded = true;
        }
        return Ok(());
    };
    let mut pkg = ZipPackage::open(Cursor::new(&bytes))?;
    for idx in 0..model.sheets.len() {
        if !model.sheets[idx].loaded {
            loadSheetIntoModel(&mut pkg, model, idx)?;
        }
    }
    Ok(())
}

fn resolveWorkbookPath<R: std::io::Read + std::io::Seek>(
    pkg: &mut ZipPackage<R>,
) -> Result<String, DocError> {
    if let Ok(Some(relBytes)) = pkg.readEntry("_rels/.rels")
        && let Ok(rels) = Relationships::parse(&relBytes)
    {
        for item in &rels.items {
            if !item.external
                && item.relType.ends_with("/officeDocument")
                && let Ok(target) = resolveOpcTarget("", &item.target)
                && pkg.entryInfo(&target).is_some()
            {
                return Ok(target);
            }
        }
    }
    if pkg.entryInfo("xl/workbook.xml").is_some() {
        return Ok("xl/workbook.xml".to_owned());
    }
    Err(DocError::new(
        400,
        "MALFORMED",
        "工作簿缺少 xl/workbook.xml 主部件",
    ))
}

fn readRelsIfPresent<R: std::io::Read + std::io::Seek>(
    pkg: &mut ZipPackage<R>,
    partPath: &str,
) -> Result<Relationships, DocError> {
    let relsPath = relsPathForPart(partPath);
    let Some(bytes) = pkg.readEntry(&relsPath)? else {
        return Ok(Relationships::default());
    };
    Relationships::parse(&bytes)
}

pub fn relsPathForPart(partPath: &str) -> String {
    if let Some((dir, file)) = partPath.rsplit_once('/') {
        format!("{dir}/_rels/{file}.rels")
    } else {
        format!("_rels/{partPath}.rels")
    }
}

fn findRelByTypeSuffix<'a>(rels: &'a Relationships, suffix: &str) -> Option<&'a str> {
    rels.items
        .iter()
        .find(|item| !item.external && item.relType.ends_with(suffix))
        .map(|item| item.target.as_str())
}

fn parseWorkbookXml(
    xml: &[u8],
    wbPath: &str,
    wbRels: &Relationships,
    model: &mut WorkbookModel,
) -> Result<(), DocError> {
    let text = std::str::from_utf8(xml)
        .map_err(|_| DocError::new(400, "MALFORMED", "workbook.xml 不是合法 UTF-8"))?;
    let mut reader = Reader::from_str(text);

    let mut inDefinedName: Option<String> = None;
    let mut definedBuf = String::new();
    let mut sheetCounter = 0u32;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let qn = e.name();
                let name = localName(qn.as_ref()).as_bytes();
                match name {
                    b"workbookPr" => applyWorkbookPr(e, model),
                    b"workbookView" => {
                        if let Some(tab) = attrStr(e, b"activeTab").and_then(|s| s.parse::<usize>().ok()) {
                            model.activeSheet = tab;
                        }
                    }
                    b"calcPr" => applyCalcPr(e, model),
                    b"sheet" => {
                        sheetCounter += 1;
                        if let Some(grid) = buildSheetMeta(e, wbPath, wbRels, sheetCounter) {
                            model.sheets.push(grid);
                        }
                    }
                    b"definedName" => {
                        inDefinedName = attrStr(e, b"name");
                        definedBuf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let qn = e.name();
                let name = localName(qn.as_ref()).as_bytes();
                match name {
                    b"workbookPr" => applyWorkbookPr(e, model),
                    b"workbookView" => {
                        if let Some(tab) = attrStr(e, b"activeTab").and_then(|s| s.parse::<usize>().ok()) {
                            model.activeSheet = tab;
                        }
                    }
                    b"calcPr" => applyCalcPr(e, model),
                    b"sheet" => {
                        sheetCounter += 1;
                        if let Some(grid) = buildSheetMeta(e, wbPath, wbRels, sheetCounter) {
                            model.sheets.push(grid);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(ref t)) => {
                if inDefinedName.is_some() {
                    definedBuf.push_str(&t.xml10_content());
                }
            }
            Ok(Event::GeneralRef(ref r)) => {
                if inDefinedName.is_some()
                    && let Some(decoded) = decodeXmlGeneralRef(r)
                {
                    definedBuf.push_str(&decoded);
                }
            }
            Ok(Event::CData(ref c)) => {
                if inDefinedName.is_some() {
                    definedBuf.push_str(c.as_ref());
                }
            }
            Ok(Event::End(ref e)) => {
                if localName(e.name().as_ref()).as_bytes() == b"definedName" {
                    if let Some(name) = inDefinedName.take() {
                        let expr = definedBuf.trim().to_owned();
                        if !name.is_empty() && !expr.is_empty() {
                            model.definedNames.insert(name.to_ascii_uppercase(), expr);
                        }
                    }
                    definedBuf.clear();
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    Ok(())
}

fn applyWorkbookPr(e: &quick_xml::events::BytesStart<'_>, model: &mut WorkbookModel) {
    if matches!(
        attrStr(e, b"date1904").as_deref(),
        Some("1") | Some("true") | Some("TRUE")
    ) {
        model.date1904 = true;
    }
}

fn applyCalcPr(e: &quick_xml::events::BytesStart<'_>, model: &mut WorkbookModel) {
    if matches!(
        attrStr(e, b"iterate").as_deref(),
        Some("1") | Some("true") | Some("TRUE")
    ) {
        model.iterativeCalc = true;
    }
    if let Some(cnt) = attrStr(e, b"iterateCount").and_then(|s| s.parse::<u32>().ok()) {
        model.iterativeMaxCount = cnt.clamp(1, 1000);
    }
    if let Some(delta) = attrStr(e, b"iterateDelta").and_then(|s| s.parse::<f64>().ok())
        && delta > 0.0
    {
        model.iterativeMaxChange = delta;
    }
}

fn buildSheetMeta(
    e: &quick_xml::events::BytesStart<'_>,
    wbPath: &str,
    wbRels: &Relationships,
    ordinal: u32,
) -> Option<SheetGrid> {
    let name = attrStr(e, b"name").unwrap_or_else(|| format!("Sheet{ordinal}"));
    let sheetIdNum = attrStr(e, b"sheetId")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(ordinal);
    let relId = attrStr(e, b"id");
    let state = attrStr(e, b"state").unwrap_or_default();
    let hidden = state.eq_ignore_ascii_case("hidden") || state.eq_ignore_ascii_case("veryHidden");

    let partPath = relId.as_deref().and_then(|rid| {
        wbRels
            .items
            .iter()
            .find(|item| !item.external && item.id == rid)
            .and_then(|item| resolveOpcTarget(wbPath, &item.target).ok())
    });

    let mut grid = SheetGrid::new(
        format!("sheet{sheetIdNum}"),
        name,
        sheetIdNum,
        ChunkShape::Square64,
    );
    grid.relId = relId;
    grid.partPath = partPath;
    grid.hidden = hidden;
    grid.loaded = false;
    Some(grid)
}

fn parseSharedStringsXml(xml: &[u8]) -> Result<Vec<String>, DocError> {
    validateSafeXml(xml)?;
    let text = std::str::from_utf8(xml)
        .map_err(|_| DocError::new(400, "MALFORMED", "sharedStrings.xml 不是合法 UTF-8"))?;
    let mut reader = Reader::from_str(text);
    let mut out = Vec::new();
    let mut inSi = false;
    let mut inT = false;
    let mut inPhonetic = false;
    let mut buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let qn = e.name();
                let name = localName(qn.as_ref()).as_bytes();
                match name {
                    b"si" => {
                        inSi = true;
                        buf.clear();
                    }
                    b"rPh" => inPhonetic = true,
                    b"t" if inSi && !inPhonetic => inT = true,
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                if localName(e.name().as_ref()).as_bytes() == b"si" {
                    out.push(String::new());
                }
            }
            Ok(Event::Text(ref t)) => {
                if inT {
                    buf.push_str(&t.xml10_content());
                }
            }
            Ok(Event::GeneralRef(ref r)) => {
                if inT
                    && let Some(decoded) = decodeXmlGeneralRef(r)
                {
                    buf.push_str(&decoded);
                }
            }
            Ok(Event::CData(ref c)) => {
                if inT {
                    buf.push_str(c.as_ref());
                }
            }
            Ok(Event::End(ref e)) => {
                let qn = e.name();
                let name = localName(qn.as_ref()).as_bytes();
                match name {
                    b"si" => {
                        out.push(std::mem::take(&mut buf));
                        inSi = false;
                        inT = false;
                        inPhonetic = false;
                    }
                    b"rPh" => inPhonetic = false,
                    b"t" => inT = false,
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    Ok(out)
}

/// 解析单个工作表 XML（含 `<row>` 字节区间记录、自适应分块选择、共享公式展开、合并区、冻结、批注与结构化表格）。
fn loadSheetIntoModel<R: std::io::Read + std::io::Seek>(
    pkg: &mut ZipPackage<R>,
    model: &mut WorkbookModel,
    sheetIdx: usize,
) -> Result<(), DocError> {
    let Some(partPath) = model
        .sheets
        .get(sheetIdx)
        .and_then(|s| s.partPath.clone())
    else {
        if let Some(s) = model.sheets.get_mut(sheetIdx) {
            s.loaded = true;
        }
        return Ok(());
    };

    let Some(sheetBytes) = pkg.readEntry(&partPath)? else {
        if let Some(s) = model.sheets.get_mut(sheetIdx) {
            s.loaded = true;
        }
        return Ok(());
    };
    validateSafeXml(&sheetBytes)?;
    let xmlText = std::str::from_utf8(&sheetBytes)
        .map_err(|_| DocError::new(400, "MALFORMED", "工作表 XML 不是合法 UTF-8"))?;

    // 预读 dimension 以决定自适应分块形状（列数 ≤ 32 选 256×16 窄块，`CDE-D2`）
    let shape = detectChunkShapeFromXml(xmlText);
    if let Some(sheet) = model.sheets.get_mut(sheetIdx) {
        sheet.shape = shape;
        sheet.chunks.clear();
        sheet.rowSpans.clear();
        sheet.sharedGroups.clear();
        sheet.merges.setAll(Vec::new());
    }

    // 暂存当前 Sheet 数据并在解析后装回 model.sheets[sheetIdx]
    let mut sheet = model.sheets[sheetIdx].clone();
    let mut pendingSharedSlaves: Vec<(u32, u32, u32, Option<CachedXmlValue>, u32, PackedCell)> =
        Vec::new();

    let mut reader = Reader::from_str(xmlText);
    let mut curRowIdx: Option<u32> = None;
    let mut curRowStartByte: usize = 0;
    let mut nextColInRow: u32 = 0;

    // 当前单元格状态
    struct CellAcc {
        r: u32,
        c: u32,
        styleId: u32,
        cellType: String,
        valBuf: String,
        inlineBuf: String,
        hasFormula: bool,
        formulaText: String,
        formulaType: String,
        formulaSi: Option<u32>,
        formulaRef: Option<String>,
    }
    let mut curCell: Option<CellAcc> = None;
    let mut inV = false;
    let mut inF = false;
    let mut inIs = false;
    let mut inIsT = false;
    let mut mergesVec = Vec::new();
    let mut sharedMasters: HashMap<u32, (u32, u32, String)> = HashMap::new();

    loop {
        let beforePos = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let qn = e.name();
                let name = localName(qn.as_ref()).as_bytes();
                match name {
                    b"sheetFormatPr" => {
                        if let Some(h) = attrStr(e, b"defaultRowHeight").and_then(|s| s.parse::<f32>().ok())
                            && h > 0.0
                        {
                            sheet.defaultRowHeightPt = h;
                        }
                    }
                    b"pane" => applyFreezePane(e, &mut sheet),
                    b"col" => applyColWidth(e, &mut sheet),
                    b"row" => {
                        let r1 = attrStr(e, b"r")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or_else(|| curRowIdx.map(|p| p + 2).unwrap_or(1));
                        let r0 = r1.saturating_sub(1);
                        curRowIdx = Some(r0);
                        curRowStartByte = findTagStartFrom(xmlText, beforePos);
                        nextColInRow = 0;
                        applyRowProps(e, r0, &mut sheet);
                    }
                    b"c" => {
                        let r0 = curRowIdx.unwrap_or(0);
                        let (r, c) = attrStr(e, b"r")
                            .and_then(|s| parseCellRef(&s))
                            .unwrap_or((r0, nextColInRow));
                        nextColInRow = c + 1;
                        let styleId = attrStr(e, b"s")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0);
                        let cellType = attrStr(e, b"t").unwrap_or_else(|| "n".to_owned());
                        curCell = Some(CellAcc {
                            r,
                            c,
                            styleId,
                            cellType,
                            valBuf: String::new(),
                            inlineBuf: String::new(),
                            hasFormula: false,
                            formulaText: String::new(),
                            formulaType: String::new(),
                            formulaSi: None,
                            formulaRef: None,
                        });
                    }
                    b"v" if curCell.is_some() => inV = true,
                    b"f" if curCell.is_some() => {
                        inF = true;
                        if let Some(cell) = curCell.as_mut() {
                            cell.hasFormula = true;
                            cell.formulaType = attrStr(e, b"t").unwrap_or_default();
                            cell.formulaSi = attrStr(e, b"si").and_then(|s| s.parse::<u32>().ok());
                            cell.formulaRef = attrStr(e, b"ref");
                        }
                    }
                    b"is" if curCell.is_some() => inIs = true,
                    b"t" if inIs => inIsT = true,
                    b"mergeCell" => {
                        if let Some(refAttr) = attrStr(e, b"ref")
                            && let Some(rng) = parseRangeRef(&refAttr)
                        {
                            mergesVec.push(rng);
                        }
                    }
                    b"autoFilter" => {
                        if let Some(refAttr) = attrStr(e, b"ref")
                            && let Some(rng) = parseRangeRef(&refAttr)
                        {
                            sheet.autoFilter = Some(AutoFilterState {
                                range: rng,
                                predicates: Vec::new(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let afterPos = reader.buffer_position() as usize;
                let qn = e.name();
                let name = localName(qn.as_ref()).as_bytes();
                match name {
                    b"sheetFormatPr" => {
                        if let Some(h) = attrStr(e, b"defaultRowHeight").and_then(|s| s.parse::<f32>().ok())
                            && h > 0.0
                        {
                            sheet.defaultRowHeightPt = h;
                        }
                    }
                    b"pane" => applyFreezePane(e, &mut sheet),
                    b"col" => applyColWidth(e, &mut sheet),
                    b"row" => {
                        let r1 = attrStr(e, b"r")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or_else(|| curRowIdx.map(|p| p + 2).unwrap_or(1));
                        let r0 = r1.saturating_sub(1);
                        let startByte = findTagStartFrom(xmlText, beforePos);
                        applyRowProps(e, r0, &mut sheet);
                        sheet.rowSpans.insert(r0, (startByte, afterPos));
                        curRowIdx = Some(r0);
                    }
                    b"c" => {
                        let r0 = curRowIdx.unwrap_or(0);
                        let (r, c) = attrStr(e, b"r")
                            .and_then(|s| parseCellRef(&s))
                            .unwrap_or((r0, nextColInRow));
                        nextColInRow = c + 1;
                        let styleId = attrStr(e, b"s")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0);
                        if styleId != 0 {
                            sheet.setCell(r, c, PackedCell::emptyWithStyle(styleId));
                        }
                    }
                    b"f" if curCell.is_some() => {
                        if let Some(cell) = curCell.as_mut() {
                            cell.hasFormula = true;
                            cell.formulaType = attrStr(e, b"t").unwrap_or_default();
                            cell.formulaSi = attrStr(e, b"si").and_then(|s| s.parse::<u32>().ok());
                            cell.formulaRef = attrStr(e, b"ref");
                        }
                    }
                    b"mergeCell" => {
                        if let Some(refAttr) = attrStr(e, b"ref")
                            && let Some(rng) = parseRangeRef(&refAttr)
                        {
                            mergesVec.push(rng);
                        }
                    }
                    b"autoFilter" => {
                        if let Some(refAttr) = attrStr(e, b"ref")
                            && let Some(rng) = parseRangeRef(&refAttr)
                        {
                            sheet.autoFilter = Some(AutoFilterState {
                                range: rng,
                                predicates: Vec::new(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(ref t)) => {
                if let Some(cell) = curCell.as_mut() {
                    let s = t.xml10_content();
                    if inV {
                        cell.valBuf.push_str(&s);
                    } else if inF {
                        cell.formulaText.push_str(&s);
                    } else if inIsT {
                        cell.inlineBuf.push_str(&s);
                    }
                }
            }
            Ok(Event::GeneralRef(ref r)) => {
                if let Some(cell) = curCell.as_mut()
                    && let Some(s) = decodeXmlGeneralRef(r)
                {
                    if inV {
                        cell.valBuf.push_str(&s);
                    } else if inF {
                        cell.formulaText.push_str(&s);
                    } else if inIsT {
                        cell.inlineBuf.push_str(&s);
                    }
                }
            }
            Ok(Event::CData(ref c)) => {
                if let Some(cell) = curCell.as_mut() {
                    let s: &str = c.as_ref();
                    if inV {
                        cell.valBuf.push_str(s);
                    } else if inF {
                        cell.formulaText.push_str(s);
                    } else if inIsT {
                        cell.inlineBuf.push_str(s);
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let afterPos = reader.buffer_position() as usize;
                let qn = e.name();
                let name = localName(qn.as_ref()).as_bytes();
                match name {
                    b"v" => inV = false,
                    b"f" => inF = false,
                    b"t" if inIs => inIsT = false,
                    b"is" => {
                        inIs = false;
                        inIsT = false;
                    }
                    b"c" => {
                        if let Some(cell) = curCell.take() {
                            let packedBase = decodeCellValue(
                                &cell.cellType,
                                &cell.valBuf,
                                &cell.inlineBuf,
                                cell.styleId,
                                &model.sharedStringsRaw,
                                &mut model.strings,
                            );
                            let cachedRaw = if cell.hasFormula {
                                Some(CachedXmlValue {
                                    cellTypeAttr: Some(cell.cellType.clone()),
                                    rawV: (!cell.valBuf.is_empty()).then(|| cell.valBuf.clone()),
                                })
                            } else {
                                None
                            };

                            if cell.hasFormula {
                                let isShared = cell.formulaType.eq_ignore_ascii_case("shared");
                                let isArray = cell.formulaType.eq_ignore_ascii_case("array");
                                let stripped = stripXlfnPrefixes(cell.formulaText.trim());
                                if isShared && stripped.is_empty() {
                                    if let Some(si) = cell.formulaSi {
                                        pendingSharedSlaves.push((
                                            cell.r,
                                            cell.c,
                                            si,
                                            cachedRaw,
                                            cell.styleId,
                                            packedBase,
                                        ));
                                    } else {
                                        sheet.setCell(cell.r, cell.c, packedBase);
                                    }
                                } else {
                                    let siOpt = if isShared { cell.formulaSi } else { None };
                                    if let Some(si) = siOpt {
                                        sharedMasters.insert(si, (cell.r, cell.c, stripped.clone()));
                                        let groupRange = cell
                                            .formulaRef
                                            .as_deref()
                                            .and_then(parseRangeRef);
                                        sheet.sharedGroups.insert(
                                            si,
                                            SharedFormulaGroup {
                                                si,
                                                masterRow: cell.r,
                                                masterCol: cell.c,
                                                masterFormula: stripped.clone(),
                                                range: groupRange,
                                                members: vec![(cell.r, cell.c)],
                                            },
                                        );
                                    }
                                    let arrayRef = if isArray {
                                        cell.formulaRef.as_deref().and_then(parseRangeRef)
                                    } else {
                                        None
                                    };
                                    let fid = model.formulas.insert(FormulaEntry {
                                        source: stripped,
                                        isArray,
                                        arrayRef,
                                        sharedGroup: siOpt,
                                        uncalculated: false,
                                        possiblyStale: false,
                                        circular: false,
                                        cachedRawValue: cachedRaw,
                                        modified: false,
                                    });
                                    let mut packed = packedBase;
                                    packed.formula = Some(fid);
                                    sheet.setCell(cell.r, cell.c, packed);
                                }
                            } else {
                                sheet.setCell(cell.r, cell.c, packedBase);
                            }
                        }
                    }
                    b"row" => {
                        if let Some(r0) = curRowIdx {
                            sheet.rowSpans.insert(r0, (curRowStartByte, afterPos));
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    // 展开共享公式从属单元格（`t="shared" si="..."` 无文本者）
    for (r, c, si, cachedRaw, _styleId, mut packedBase) in pendingSharedSlaves {
        if let Some((mr, mc, masterFormula)) = sharedMasters.get(&si) {
            let expanded = shiftFormulaRelative(
                masterFormula,
                r as i64 - *mr as i64,
                c as i64 - *mc as i64,
            );
            let fid = model.formulas.insert(FormulaEntry {
                source: expanded,
                isArray: false,
                arrayRef: None,
                sharedGroup: Some(si),
                uncalculated: false,
                possiblyStale: false,
                circular: false,
                cachedRawValue: cachedRaw,
                modified: false,
            });
            packedBase.formula = Some(fid);
            if let Some(group) = sheet.sharedGroups.get_mut(&si) {
                group.members.push((r, c));
            }
        }
        sheet.setCell(r, c, packedBase);
    }

    sheet.merges.setAll(mergesVec);

    // 解析关联批注（xl/commentsN.xml）与结构化表格（xl/tables/tableN.xml）
    let sheetRels = readRelsIfPresent(pkg, &partPath).unwrap_or_default();
    if let Some(commentTarget) = findRelByTypeSuffix(&sheetRels, "/comments")
        && let Ok(commentPath) = resolveOpcTarget(&partPath, commentTarget)
        && let Ok(Some(commentBytes)) = pkg.readEntry(&commentPath)
        && let Ok(parsedComments) = parseSheetCommentsXml(&commentBytes)
    {
        sheet.comments = parsedComments;
    }

    for rel in &sheetRels.items {
        if !rel.external
            && rel.relType.ends_with("/table")
            && let Ok(tablePath) = resolveOpcTarget(&partPath, &rel.target)
            && let Ok(Some(tableBytes)) = pkg.readEntry(&tablePath)
            && let Ok(Some(tbl)) = parseTableXml(&tableBytes, sheetIdx)
        {
            model.tables.push(tbl);
        }
    }

    sheet.loaded = true;
    model.sheets[sheetIdx] = sheet;
    Ok(())
}

fn detectChunkShapeFromXml(xmlText: &str) -> ChunkShape {
    // 扫描前 4096 字节中的 <dimension ref="A1:Z100000"/> 决定窄表 256×16 或宽表 64×64
    let mut end = xmlText.len().min(4096);
    while end > 0 && !xmlText.is_char_boundary(end) {
        end -= 1;
    }
    let prefix = &xmlText[..end];
    if let Some(dimPos) = prefix.find("dimension")
        && let Some(refPos) = prefix[dimPos..].find("ref=\"")
    {
        let start = dimPos + refPos + 5;
        if let Some(end) = prefix[start..].find('"')
            && let Some(rng) = parseRangeRef(&prefix[start..start + end])
            && rng.c1 < 32
        {
            return ChunkShape::Narrow256x16;
        }
    }
    ChunkShape::Square64
}

fn findTagStartFrom(xml: &str, beforePos: usize) -> usize {
    let bytes = xml.as_bytes();
    let start = beforePos.min(bytes.len());
    match bytes[start..].iter().position(|&b| b == b'<') {
        Some(rel) => start + rel,
        None => start,
    }
}

fn applyFreezePane(e: &quick_xml::events::BytesStart<'_>, sheet: &mut SheetGrid) {
    let state = attrStr(e, b"state").unwrap_or_default();
    if state.eq_ignore_ascii_case("frozen") || state.eq_ignore_ascii_case("frozenSplit") {
        if let Some(y) = attrStr(e, b"ySplit").and_then(|s| s.parse::<f32>().ok()) {
            sheet.freezeRows = y.max(0.0).round() as u32;
        }
        if let Some(x) = attrStr(e, b"xSplit").and_then(|s| s.parse::<f32>().ok()) {
            sheet.freezeCols = x.max(0.0).round() as u32;
        }
    }
}

fn applyColWidth(e: &quick_xml::events::BytesStart<'_>, sheet: &mut SheetGrid) {
    let Some(minCol) = attrStr(e, b"min").and_then(|s| s.parse::<u32>().ok()) else {
        return;
    };
    let maxCol = attrStr(e, b"max")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(minCol)
        .min(minCol.saturating_add(1024));
    let hidden = matches!(
        attrStr(e, b"hidden").as_deref(),
        Some("1") | Some("true") | Some("TRUE")
    );
    let width = attrStr(e, b"width").and_then(|s| s.parse::<f32>().ok());
    for c1 in minCol..=maxCol {
        let c0 = c1.saturating_sub(1);
        if hidden {
            sheet.hiddenCols.insert(c0);
        }
        if let Some(w) = width
            && w > 0.0
        {
            sheet.colWidthsPx.insert(c0, excelCharsToPx(w));
        }
    }
}

fn applyRowProps(e: &quick_xml::events::BytesStart<'_>, r0: u32, sheet: &mut SheetGrid) {
    if let Some(ht) = attrStr(e, b"ht").and_then(|s| s.parse::<f32>().ok())
        && ht > 0.0
    {
        sheet.rowHeights.insert(r0, ht);
    }
    if matches!(
        attrStr(e, b"hidden").as_deref(),
        Some("1") | Some("true") | Some("TRUE")
    ) {
        sheet.hiddenRows.insert(r0);
    }
}

fn decodeCellValue(
    cellType: &str,
    valBuf: &str,
    inlineBuf: &str,
    styleId: u32,
    sharedStringsRaw: &[String],
    pool: &mut super::grid::StringPool,
) -> PackedCell {
    match cellType {
        "s" => {
            if let Ok(idx) = valBuf.trim().parse::<usize>()
                && let Some(s) = sharedStringsRaw.get(idx)
            {
                let id = pool.intern(s);
                return PackedCell::stringId(id, styleId, None);
            }
            PackedCell::emptyWithStyle(styleId)
        }
        "inlineStr" => {
            let id = pool.intern(inlineBuf);
            PackedCell::stringId(id, styleId, None)
        }
        "str" => {
            let id = pool.intern(valBuf);
            PackedCell::stringId(id, styleId, None)
        }
        "b" => {
            let b = matches!(valBuf.trim(), "1" | "true" | "TRUE");
            PackedCell::boolean(b, styleId, None)
        }
        "e" => {
            let err = ExcelError::fromStr(valBuf).unwrap_or(ExcelError::Value);
            PackedCell::error(err, styleId, None)
        }
        _ => {
            let trimmed = valBuf.trim();
            if trimmed.is_empty() {
                PackedCell::emptyWithStyle(styleId)
            } else if let Ok(num) = trimmed.parse::<f64>() {
                PackedCell::number(num, styleId, None)
            } else {
                let id = pool.intern(valBuf);
                PackedCell::stringId(id, styleId, None)
            }
        }
    }
}

/// 剥离 `_xlfn._xlws.` 与 `_xlfn.` 前缀用于展示和求值（`CDE-D6`）。
pub fn stripXlfnPrefixes(formula: &str) -> String {
    formula
        .replace("_xlfn._xlws.", "")
        .replace("_xlfn.", "")
        .replace("_XLFN._XLWS.", "")
        .replace("_XLFN.", "")
}

/// 写回 XML 时为 Excel 2010+ 扩展函数恢复 `_xlfn.` / `_xlws.` 前缀（`CDE-D6`）。
pub fn restoreXlfnPrefixes(formula: &str) -> String {
    const xlfnFuncs: &[&str] = &[
        "XLOOKUP",
        "XMATCH",
        "IFS",
        "SWITCH",
        "CONCAT",
        "TEXTJOIN",
        "STDEV.S",
        "STDEV.P",
        "VAR.S",
        "VAR.P",
        "XOR",
        "IFNA",
        "PERCENTILE.INC",
        "RANK.EQ",
        "CEILING.MATH",
        "FLOOR.MATH",
        "TEXTSPLIT",
        "SEQUENCE",
        "LET",
        "LAMBDA",
    ];
    const xlwsFuncs: &[&str] = &["FILTER", "SORT", "UNIQUE"];

    let mut out = String::with_capacity(formula.len() + 16);
    let bytes = formula.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        let b = bytes[i];
        if b == b'"' {
            out.push('"');
            i += 1;
            while i < len {
                let ch = formula[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
                if ch == '"' {
                    if i < len && bytes[i] == b'"' {
                        out.push('"');
                        i += 1;
                        continue;
                    }
                    break;
                }
            }
            continue;
        }
        if b == b'\'' {
            out.push('\'');
            i += 1;
            while i < len {
                let ch = formula[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
                if ch == '\'' {
                    if i < len && bytes[i] == b'\'' {
                        out.push('\'');
                        i += 1;
                        continue;
                    }
                    break;
                }
            }
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
            {
                i += 1;
            }
            let ident = &formula[start..i];
            let followedByParen = bytes.get(i) == Some(&b'(');
            if followedByParen && !ident.to_ascii_lowercase().starts_with("_xlfn.") {
                let upper = ident.to_ascii_uppercase();
                if xlwsFuncs.contains(&upper.as_str()) {
                    out.push_str("_xlfn._xlws.");
                    out.push_str(&upper);
                    continue;
                }
                if xlfnFuncs.contains(&upper.as_str()) {
                    out.push_str("_xlfn.");
                    out.push_str(&upper);
                    continue;
                }
            }
            out.push_str(ident);
            continue;
        }
        let ch = formula[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn parseSheetCommentsXml(xml: &[u8]) -> Result<HashMap<(u32, u32), String>, DocError> {
    validateSafeXml(xml)?;
    let text = std::str::from_utf8(xml)
        .map_err(|_| DocError::new(400, "MALFORMED", "comments.xml 不是合法 UTF-8"))?;
    let mut reader = Reader::from_str(text);
    let mut out = HashMap::new();
    let mut curRef: Option<(u32, u32)> = None;
    let mut inT = false;
    let mut buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let qn = e.name();
                let name = localName(qn.as_ref()).as_bytes();
                if name == b"comment" {
                    curRef = attrStr(e, b"ref").and_then(|s| parseCellRef(&s));
                    buf.clear();
                } else if name == b"t" && curRef.is_some() {
                    inT = true;
                }
            }
            Ok(Event::Text(ref t)) => {
                if inT {
                    buf.push_str(&t.xml10_content());
                }
            }
            Ok(Event::GeneralRef(ref r)) => {
                if inT
                    && let Some(decoded) = decodeXmlGeneralRef(r)
                {
                    buf.push_str(&decoded);
                }
            }
            Ok(Event::CData(ref c)) => {
                if inT {
                    buf.push_str(c.as_ref());
                }
            }
            Ok(Event::End(ref e)) => {
                let qn = e.name();
                let name = localName(qn.as_ref()).as_bytes();
                if name == b"t" {
                    inT = false;
                } else if name == b"comment" {
                    if let Some(rc) = curRef.take() {
                        let cleaned = buf.trim().to_owned();
                        if !cleaned.is_empty() {
                            out.insert(rc, cleaned);
                        }
                    }
                    buf.clear();
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    Ok(out)
}

fn parseTableXml(xml: &[u8], sheetIndex: usize) -> Result<Option<TableDef>, DocError> {
    validateSafeXml(xml)?;
    let text = std::str::from_utf8(xml)
        .map_err(|_| DocError::new(400, "MALFORMED", "table.xml 不是合法 UTF-8"))?;
    let mut reader = Reader::from_str(text);
    let mut tableName = String::new();
    let mut range: Option<CellRange> = None;
    let mut headerRows = 1u32;
    let mut totalsRows = 0u32;
    let mut columns = Vec::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                let qn = e.name();
                let name = localName(qn.as_ref()).as_bytes();
                if name == b"table" {
                    tableName = attrStr(e, b"name")
                        .or_else(|| attrStr(e, b"displayName"))
                        .unwrap_or_default();
                    range = attrStr(e, b"ref").and_then(|s| parseRangeRef(&s));
                    if let Some(h) = attrStr(e, b"headerRowCount").and_then(|s| s.parse::<u32>().ok()) {
                        headerRows = h;
                    }
                    if let Some(t) = attrStr(e, b"totalsRowCount").and_then(|s| s.parse::<u32>().ok()) {
                        totalsRows = t;
                    }
                } else if name == b"tableColumn"
                    && let Some(colName) = attrStr(e, b"name")
                {
                    columns.push(colName);
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    let Some(range) = range else {
        return Ok(None);
    };
    if tableName.is_empty() {
        return Ok(None);
    }
    Ok(Some(TableDef {
        name: tableName,
        sheetIndex,
        range,
        headerRows,
        totalsRows,
        columns,
    }))
}

fn decodeXmlGeneralRef(r: &quick_xml::events::BytesRef<'_>) -> Option<String> {
    let raw: &str = r.as_ref();
    match raw {
        "lt" => Some("<".to_owned()),
        "gt" => Some(">".to_owned()),
        "amp" => Some("&".to_owned()),
        "quot" => Some("\"".to_owned()),
        "apos" => Some("'".to_owned()),
        _ => r
            .resolve_char_ref()
            .ok()
            .flatten()
            .map(|ch| ch.to_string()),
    }
}

fn attrStr(e: &quick_xml::events::BytesStart<'_>, target: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if localName(attr.key.as_ref()).as_bytes() == target
            && let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0)
        {
            return Some(val.into_owned());
        }
    }
    None
}

/// 供 `xlsxPatcher` 复用的工作簿已解析部件信息。
pub struct WorkbookXmlInventory {
    pub wbPath: String,
    pub sheetPaths: BTreeMap<u32, String>,
    pub stylesPath: Option<String>,
    pub calcChainPath: Option<String>,
    pub calcChainRelId: Option<String>,
}

pub fn inspectWorkbookInventory<R: std::io::Read + std::io::Seek>(
    pkg: &mut ZipPackage<R>,
) -> Result<WorkbookXmlInventory, DocError> {
    let wbPath = resolveWorkbookPath(pkg)?;
    let wbRels = readRelsIfPresent(pkg, &wbPath)?;
    let stylesPath = findRelByTypeSuffix(&wbRels, "/styles")
        .and_then(|t| resolveOpcTarget(&wbPath, t).ok());
    let (calcChainRelId, calcChainPath) = wbRels
        .items
        .iter()
        .find(|item| !item.external && item.relType.ends_with("/calcChain"))
        .map(|item| {
            (
                Some(item.id.clone()),
                resolveOpcTarget(&wbPath, &item.target).ok(),
            )
        })
        .unwrap_or((None, None));
    Ok(WorkbookXmlInventory {
        wbPath,
        sheetPaths: BTreeMap::new(),
        stylesPath,
        calcChainPath,
        calcChainRelId,
    })
}
