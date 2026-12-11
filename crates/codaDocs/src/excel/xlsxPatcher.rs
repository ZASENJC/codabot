//! `.xlsx` / `.xlsm` / `.xltx` 按行局部写回引擎（`docs/codaDocsExcelDesign.md` §2.3，`CDE-D3`、`CDE-D4`、`CDE-D5`）。
//!
//! - 未改的工作表、图表（`xl/charts/*`）、透视表（`xl/pivotTables/*`）、媒体（`xl/media/*`）、
//!   VBA 宏（`xl/vbaProject.bin`）与 `xl/sharedStrings.xml` 均经 `ZipPackage` 原样拷贝；
//! - 改动工作表仅替换脏 `<row>` 的字节区间（结构修改时仅替换 `<sheetData>`/`<mergeCells>`/`<cols>`/`<sheetViews>`/`<autoFilter>`，
//!   `<conditionalFormatting>`/`<dataValidations>`/`<drawing>`/`<tableParts>`/`<pageSetup>`/`<extLst>` 原样保留）；
//! - 新增或编辑的字符串写入 `t="inlineStr"`，绝不重写 `sharedStrings.xml`；
//! - `CDE-D5`：未支持/外部/联网公式单元格的 `<v>` 与 `t` 属性原样保留；
//! - `CDE-D4`：触碰公式或公式输入时删除 `xl/calcChain.xml`（含关系与内容类型），并在 `workbook.xml` 置 `fullCalcOnLoad="1"`。

use super::{
    grid::{
        CellRange, CellValue, PackedCell, SheetGrid, WorkbookModel, formatCellRef, pxToExcelChars,
    },
    style::CellStyle,
    xlsxReader::{
        ensureAllSheetsLoaded, inspectWorkbookInventory, relsPathForPart, restoreXlfnPrefixes,
    },
};
use crate::{
    container::{PatchPlan, ZipPackage},
    error::DocError,
    ooxml::{
        ContentTypes, Relationships,
        xmlPatch::{ByteReplacement, applyBytePatches, escapeXmlAttr, escapeXmlText},
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Cursor,
};

/// 将工作簿的会话变更按行局部写回至原 `.xlsx`/`.xlsm`/`.xltx` 容器字节流。
pub fn patchWorkbookBytes(model: &mut WorkbookModel) -> Result<Vec<u8>, DocError> {
    patchWorkbookBytesWithTarget(model, None)
}

/// 将工作簿按行局部写回至原容器字节流；若 `targetFormat` 为 `Some("xlsx")` 且原格式为 `.xlsm`/`.xltx`，自动剥离 VBA 宏并更新主部件 ContentType。
pub fn patchWorkbookBytesWithTarget(
    model: &mut WorkbookModel,
    targetFormat: Option<&str>,
) -> Result<Vec<u8>, DocError> {
    let Some(origBytes) = model.originalBytes.clone() else {
        return super::xlsxWriter::writeWorkbookToXlsxBytes(model);
    };

    // 若有工作表需要按排序视图物理重排行，先落盘物理顺序
    for sheet in &mut model.sheets {
        if sheet.viewRowMap.is_some() {
            applyPhysicalRowOrder(sheet);
        }
    }

    let mut pkg = ZipPackage::open(Cursor::new(&origBytes))?;
    let inv = inspectWorkbookInventory(&mut pkg)?;
    let mut plan = PatchPlan::new();

    let mut contentTypes = pkg
        .readEntry("[Content_Types].xml")?
        .map(|b| ContentTypes::parse(&b))
        .transpose()?
        .unwrap_or_default();
    let mut ctDirty = false;

    let wbRelsPath = relsPathForPart(&inv.wbPath);
    let mut wbRels = pkg
        .readEntry(&wbRelsPath)?
        .map(|b| Relationships::parse(&b))
        .transpose()?
        .unwrap_or_default();
    let mut wbRelsDirty = false;

    // 0. 另存为 .xlsx 时剥离 .xlsm VBA 宏部件并修正主部件 ContentType（含 .xltx -> .xlsx）
    let targetIsXlsx = targetFormat.is_some_and(|t| {
        t.trim()
            .trim_start_matches('.')
            .eq_ignore_ascii_case("xlsx")
    });
    if targetIsXlsx {
        let mut removedMacroParts: BTreeSet<String> = BTreeSet::new();
        for entry in pkg.entries() {
            let low = entry.originalName.to_ascii_lowercase();
            let isMacroPart = low.ends_with("/vbaproject.bin")
                || low == "vbaproject.bin"
                || low.ends_with("/vbadata.xml")
                || low == "vbadata.xml"
                || low.ends_with("/vbaprojectsignature.bin")
                || low == "vbaprojectsignature.bin";
            if isMacroPart {
                removedMacroParts.insert(entry.originalName.clone());
            }
        }
        for part in &removedMacroParts {
            plan.removePart(part)?;
            if contentTypes.removeOverride(part) {
                ctDirty = true;
            }
        }
        if !removedMacroParts.is_empty() {
            let beforeDefaults = contentTypes.defaults.len();
            contentTypes.defaults.retain(|ext, ct| {
                !(ext.eq_ignore_ascii_case("bin")
                    && ct.to_ascii_lowercase().contains("vbaproject"))
            });
            if contentTypes.defaults.len() != beforeDefaults {
                ctDirty = true;
            }
            let removedLower: BTreeSet<String> = removedMacroParts
                .iter()
                .map(|p| p.to_ascii_lowercase())
                .collect();
            let beforeRels = wbRels.items.len();
            wbRels.items.retain(|rel| {
                let lowType = rel.relType.to_ascii_lowercase();
                if lowType.contains("vbaproject") || lowType.contains("vbadata") {
                    return false;
                }
                if !rel.external
                    && let Ok(resolved) =
                        crate::ooxml::opc::resolveOpcTarget(&inv.wbPath, &rel.target)
                    && removedLower.contains(&resolved.to_ascii_lowercase())
                {
                    return false;
                }
                true
            });
            if wbRels.items.len() != beforeRels {
                wbRelsDirty = true;
            }
        }
        let mainCt = contentTypes
            .contentTypeFor(&inv.wbPath)
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if (mainCt.contains("macroenabled") || mainCt.contains("template"))
            && contentTypes.ensureOverride(
                &inv.wbPath,
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
            )?
        {
            ctDirty = true;
        }
    }

    // 1. CDE-D4：改过公式或公式输入时删除 calcChain.xml 并置 fullCalcOnLoad="1"
    if model.formulaTouched {
        let calcPathOwned = inv
            .calcChainPath
            .clone()
            .or_else(|| pkg.entryInfo("xl/calcChain.xml").map(|e| e.originalName.clone()));
        if let Some(calcPath) = calcPathOwned.as_deref() {
            plan.removePart(calcPath)?;
            if contentTypes.removeOverride(calcPath) {
                ctDirty = true;
            }
        }
        if let Some(relId) = inv.calcChainRelId.as_deref() {
            let before = wbRels.items.len();
            wbRels.items.retain(|r| r.id != relId);
            if wbRels.items.len() != before {
                wbRelsDirty = true;
            }
        }
    }

    // 2. 局部追加新增样式到 xl/styles.xml
    let newStyles = model.styles.newStylesSinceOpen();
    if !newStyles.is_empty()
        && let Some(stylesPath) = inv.stylesPath.as_deref()
        && let Some(origStylesBytes) = pkg.readEntry(stylesPath)?
    {
        let patchedStyles = patchStylesXml(
            &origStylesBytes,
            newStyles,
            &model.styles.customNumFmts,
        )?;
        plan.setPart(stylesPath, patchedStyles)?;
    }

    // 3. 逐个工作表处理：仅写出修改过的 Sheet，其余原样拷贝
    let mut nextSheetFileNum = findNextWorksheetNumber(&pkg);
    for sheetIdx in 0..model.sheets.len() {
        let isNewSheet = model.sheets[sheetIdx].partPath.is_none();
        let needsWrite = isNewSheet
            || !model.sheets[sheetIdx].dirtyRows.is_empty()
            || model.sheets[sheetIdx].structuralDirty;
        if !needsWrite {
            continue;
        }

        if isNewSheet {
            let partPath = format!("xl/worksheets/sheet{nextSheetFileNum}.xml");
            nextSheetFileNum += 1;
            let relTarget = format!("worksheets/sheet{}.xml", nextSheetFileNum - 1);
            let relId = nextRelId(&wbRels);
            wbRels.items.push(crate::ooxml::opc::Relationship {
                id: relId.clone(),
                relType: "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet"
                    .to_owned(),
                target: relTarget,
                external: false,
            });
            wbRelsDirty = true;
            contentTypes.ensureOverride(
                &format!("/{partPath}"),
                "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml",
            )?;
            ctDirty = true;
            model.sheets[sheetIdx].partPath = Some(partPath.clone());
            model.sheets[sheetIdx].relId = Some(relId);
            model.workbookMetaDirty = true;

            let xml = buildMinimalWorksheetXml(&model.sheets[sheetIdx], model);
            plan.setPart(&partPath, xml.into_bytes())?;
            continue;
        }

        let partPath = model.sheets[sheetIdx].partPath.clone().unwrap();
        let Some(origSheetBytes) = pkg.readEntry(&partPath)? else {
            let xml = buildMinimalWorksheetXml(&model.sheets[sheetIdx], model);
            plan.setPart(&partPath, xml.into_bytes())?;
            continue;
        };
        let origXml = std::str::from_utf8(&origSheetBytes)
            .map_err(|_| DocError::new(400, "MALFORMED", "原工作表 XML 不是合法 UTF-8"))?;
        let patchedXml = patchWorksheetXml(origXml, &model.sheets[sheetIdx], model)?;
        plan.setPart(&partPath, patchedXml.into_bytes())?;
    }

    // 4. 若 workbook 元信息变化或需要置 fullCalcOnLoad="1"，局部修补 xl/workbook.xml
    if (model.formulaTouched || model.workbookMetaDirty)
        && let Some(wbBytes) = pkg.readEntry(&inv.wbPath)?
    {
        let wbXml = std::str::from_utf8(&wbBytes)
            .map_err(|_| DocError::new(400, "MALFORMED", "workbook.xml 不是合法 UTF-8"))?;
        let patchedWb = patchWorkbookXml(wbXml, model)?;
        plan.setPart(&inv.wbPath, patchedWb.into_bytes())?;
    }

    if wbRelsDirty {
        plan.setPart(&wbRelsPath, wbRels.toXmlBytes())?;
    }
    if ctDirty {
        plan.setPart("[Content_Types].xml", contentTypes.toXmlBytes())?;
    }

    let mut out = Cursor::new(Vec::with_capacity(origBytes.len()));
    pkg.writePatchedTo(&plan, &mut out)?;
    Ok(out.into_inner())
}

/// 将会话内视图排序映射按 Excel 语义物理重排进 `SheetGrid` 并标脏。
pub fn applyPhysicalRowOrder(sheet: &mut SheetGrid) {
    let Some(map) = sheet.viewRowMap.take() else {
        return;
    };
    if !sheet.hasAnyCell || map.is_empty() {
        return;
    }
    let mut rowBuckets: BTreeMap<u32, Vec<(u32, PackedCell)>> = BTreeMap::new();
    sheet.iterAllNonEmpty(|r, c, cell| {
        rowBuckets.entry(r).or_default().push((c, cell));
    });
    let origHeights = sheet.rowHeights.clone();
    let origHidden = sheet.hiddenRows.clone();

    sheet.chunks.clear();
    sheet.rowHeights.clear();
    sheet.hiddenRows.clear();
    sheet.hasAnyCell = false;
    sheet.maxRow = 0;
    sheet.maxCol = 0;

    let mut placedOrig = BTreeSet::new();
    for (newR, &origR) in map.iter().enumerate() {
        placedOrig.insert(origR);
        let nr = newR as u32;
        if let Some(cells) = rowBuckets.remove(&origR) {
            for (c, cell) in cells {
                sheet.setCell(nr, c, cell);
            }
        }
        if let Some(&h) = origHeights.get(&origR) {
            sheet.rowHeights.insert(nr, h);
        }
        if origHidden.contains(&origR) {
            sheet.hiddenRows.insert(nr);
        }
        sheet.dirtyRows.insert(nr);
    }
    // 未落入排序区间的剩余行保留在原物理行号
    for (origR, cells) in rowBuckets {
        if !placedOrig.contains(&origR) {
            for (c, cell) in cells {
                sheet.setCell(origR, c, cell);
            }
            if let Some(&h) = origHeights.get(&origR) {
                sheet.rowHeights.insert(origR, h);
            }
            if origHidden.contains(&origR) {
                sheet.hiddenRows.insert(origR);
            }
        }
    }
    sheet.structuralDirty = true;
}

/// 工作表局部修补：优先按 `<row>` 字节区间替换；发生结构变动时仅替换对应节，完整保留图表/条件格式/数据验证/extLst。
fn patchWorksheetXml(
    origXml: &str,
    sheet: &SheetGrid,
    model: &WorkbookModel,
) -> Result<String, DocError> {
    let canFastRowPatch = !sheet.structuralDirty && !sheet.rowSpans.is_empty();

    let mut xml = if canFastRowPatch {
        applyFastRowSpanPatches(origXml, sheet, model)?
    } else {
        replaceSheetDataSection(origXml, sheet, model)?
    };

    // 同步 <dimension ref="..."/>
    if sheet.hasAnyCell {
        let dimRef = CellRange {
            r0: 0,
            c0: 0,
            r1: sheet.maxRow,
            c1: sheet.maxCol,
        }
        .toA1();
        xml = updateDimensionAttr(&xml, &dimRef);
    }

    if sheet.structuralDirty {
        xml = patchFreezePaneXml(&xml, sheet.freezeRows, sheet.freezeCols);
        xml = patchColsXml(&xml, sheet);
        xml = patchMergeCellsXml(&xml, sheet.merges.ranges());
        xml = patchAutoFilterXml(&xml, sheet.autoFilter.as_ref().map(|af| af.range));
    }

    Ok(xml)
}

/// 快速路径：仅替换脏 `<row>` 的原始字节区间，并按行序插入新增行，未改行逐字节不动。
fn applyFastRowSpanPatches(
    origXml: &str,
    sheet: &SheetGrid,
    model: &WorkbookModel,
) -> Result<String, DocError> {
    let mut patches: Vec<ByteReplacement> = Vec::new();
    let mut newRowsToInsert: Vec<u32> = Vec::new();

    for &r in &sheet.dirtyRows {
        if let Some(&(start, end)) = sheet.rowSpans.get(&r)
            && start <= end
            && end <= origXml.len()
        {
            let replacement = serializeRowXml(r, sheet, model).into_bytes();
            patches.push(ByteReplacement {
                start,
                end,
                replacement,
            });
        } else {
            newRowsToInsert.push(r);
        }
    }

    // 新增行按升序插入到首个行号更大的已有 `<row>` 之前，或插入到 `</sheetData>` 之前
    if !newRowsToInsert.is_empty() {
        let mut insertBuckets: BTreeMap<usize, String> = BTreeMap::new();
        let sheetDataEnd = origXml.find("</sheetData>");
        let emptySheetData = origXml.find("<sheetData/>");

        if let Some(pos) = emptySheetData {
            let mut rowsXml = String::new();
            for r in newRowsToInsert {
                rowsXml.push_str(&serializeRowXml(r, sheet, model));
            }
            patches.push(ByteReplacement {
                start: pos,
                end: pos + "<sheetData/>".len(),
                replacement: format!("<sheetData>{rowsXml}</sheetData>").into_bytes(),
            });
        } else if let Some(endPos) = sheetDataEnd {
            for r in newRowsToInsert {
                let rowXml = serializeRowXml(r, sheet, model);
                if rowXml.is_empty() {
                    continue;
                }
                let anchor = sheet
                    .rowSpans
                    .range((r + 1)..)
                    .next()
                    .map(|(_, &(start, _))| start)
                    .unwrap_or(endPos);
                insertBuckets.entry(anchor).or_default().push_str(&rowXml);
            }
            for (pos, snippet) in insertBuckets {
                // 若该锚点恰好也是被替换行的起点，拼接到已有 patch 前面避免区间重叠
                if let Some(existing) = patches.iter_mut().find(|p| p.start == pos) {
                    let mut combined = snippet.into_bytes();
                    combined.extend_from_slice(&existing.replacement);
                    existing.replacement = combined;
                } else {
                    patches.push(ByteReplacement {
                        start: pos,
                        end: pos,
                        replacement: snippet.into_bytes(),
                    });
                }
            }
        }
    }

    if patches.is_empty() {
        return Ok(origXml.to_owned());
    }
    let outBytes = applyBytePatches(origXml.as_bytes(), &patches)?;
    String::from_utf8(outBytes)
        .map_err(|_| DocError::bad("按行局部修补工作表 XML 产生非法 UTF-8"))
}

/// 结构变更路径：仅替换 `<sheetData>...</sheetData>` 区间，保留后续图表/条件格式/数据验证/extLst。
fn replaceSheetDataSection(
    origXml: &str,
    sheet: &SheetGrid,
    model: &WorkbookModel,
) -> Result<String, DocError> {
    let newSheetData = serializeAllSheetData(sheet, model);
    if let Some(start) = origXml.find("<sheetData") {
        if let Some(endClose) = origXml[start..].find("</sheetData>") {
            let end = start + endClose + "</sheetData>".len();
            let mut out = String::with_capacity(origXml.len() + newSheetData.len());
            out.push_str(&origXml[..start]);
            out.push_str(&newSheetData);
            out.push_str(&origXml[end..]);
            return Ok(out);
        }
        if let Some(selfEnd) = origXml[start..].find("/>") {
            let end = start + selfEnd + 2;
            let mut out = String::with_capacity(origXml.len() + newSheetData.len());
            out.push_str(&origXml[..start]);
            out.push_str(&newSheetData);
            out.push_str(&origXml[end..]);
            return Ok(out);
        }
    }
    Ok(buildMinimalWorksheetXml(sheet, model))
}

fn serializeAllSheetData(sheet: &SheetGrid, model: &WorkbookModel) -> String {
    let mut rowIndices: BTreeSet<u32> = BTreeSet::new();
    sheet.iterAllNonEmpty(|r, _, _| {
        rowIndices.insert(r);
    });
    for &r in sheet.rowHeights.keys() {
        rowIndices.insert(r);
    }
    for &r in &sheet.hiddenRows {
        rowIndices.insert(r);
    }

    if rowIndices.is_empty() {
        return "<sheetData/>".to_owned();
    }
    let mut out = String::from("<sheetData>");
    for r in rowIndices {
        out.push_str(&serializeRowXml(r, sheet, model));
    }
    out.push_str("</sheetData>");
    out
}

/// 序列化单行 `<row r="...">...</row>`（遵循 `CDE-D3` inlineStr 与 `CDE-D5` 未重算缓存值原样保留）。
fn serializeRowXml(r: u32, sheet: &SheetGrid, model: &WorkbookModel) -> String {
    let cells = sheet.collectRowCells(r);
    let height = sheet.rowHeights.get(&r).copied();
    let hidden = sheet.hiddenRows.contains(&r);
    if cells.is_empty() && height.is_none() && !hidden {
        return String::new();
    }

    let mut out = format!("<row r=\"{}\"", r + 1);
    if let Some(h) = height {
        out.push_str(&format!(" ht=\"{h:.2}\" customHeight=\"1\""));
    }
    if hidden {
        out.push_str(" hidden=\"1\"");
    }
    if cells.is_empty() {
        out.push_str("/>");
        return out;
    }
    out.push('>');

    for (c, cell) in cells {
        let cellRef = formatCellRef(r, c);
        if let Some(fid) = cell.formula
            && let Some(entry) = model.formulas.get(fid)
        {
            // CDE-D5：未支持/外部/联网公式原样保留磁盘 <v> 与 t 属性
            let usePreservedCached =
                entry.uncalculated && !entry.modified && entry.cachedRawValue.is_some();
            let val = cell.unpack(&model.strings);
            let typeAttr: Option<&str> = if usePreservedCached {
                entry
                    .cachedRawValue
                    .as_ref()
                    .and_then(|cv| cv.cellTypeAttr.as_deref())
                    .filter(|&t| !t.is_empty() && t != "n")
            } else {
                match &val {
                    CellValue::Text(_) => Some("str"),
                    CellValue::Bool(_) => Some("b"),
                    CellValue::Error(_) => Some("e"),
                    CellValue::Number(_) | CellValue::Empty => None,
                }
            };

            out.push_str(&format!("<c r=\"{cellRef}\""));
            if cell.style != 0 {
                out.push_str(&format!(" s=\"{}\"", cell.style));
            }
            if let Some(t) = typeAttr {
                out.push_str(&format!(" t=\"{}\"", escapeXmlAttr(t)));
            }
            out.push('>');

            let xmlFormula = restoreXlfnPrefixes(&entry.source);
            if entry.isArray
                && let Some(arrRef) = entry.arrayRef
            {
                out.push_str(&format!(
                    "<f t=\"array\" ref=\"{}\">{}</f>",
                    arrRef.toA1(),
                    escapeXmlText(&xmlFormula)
                ));
            } else {
                out.push_str(&format!("<f>{}</f>", escapeXmlText(&xmlFormula)));
            }

            if usePreservedCached {
                if let Some(rawV) = entry
                    .cachedRawValue
                    .as_ref()
                    .and_then(|cv| cv.rawV.as_deref())
                {
                    out.push_str(&format!("<v>{}</v>", escapeXmlText(rawV)));
                }
            } else {
                match &val {
                    CellValue::Number(n) => out.push_str(&format!("<v>{n}</v>")),
                    CellValue::Bool(b) => out.push_str(if *b { "<v>1</v>" } else { "<v>0</v>" }),
                    CellValue::Error(e) => {
                        out.push_str(&format!("<v>{}</v>", escapeXmlText(e.asStr())))
                    }
                    CellValue::Text(s) => out.push_str(&format!("<v>{}</v>", escapeXmlText(s))),
                    CellValue::Empty => {}
                }
            }
            out.push_str("</c>");
            continue;
        }

        // 非公式单元格
        let val = cell.unpack(&model.strings);
        match val {
            CellValue::Empty => {
                if cell.style != 0 {
                    out.push_str(&format!("<c r=\"{cellRef}\" s=\"{}\"/>", cell.style));
                }
            }
            CellValue::Number(n) => {
                out.push_str(&format!("<c r=\"{cellRef}\""));
                if cell.style != 0 {
                    out.push_str(&format!(" s=\"{}\"", cell.style));
                }
                out.push_str(&format!("><v>{n}</v></c>"));
            }
            CellValue::Bool(b) => {
                out.push_str(&format!("<c r=\"{cellRef}\""));
                if cell.style != 0 {
                    out.push_str(&format!(" s=\"{}\"", cell.style));
                }
                out.push_str(if b { " t=\"b\"><v>1</v></c>" } else { " t=\"b\"><v>0</v></c>" });
            }
            CellValue::Error(e) => {
                out.push_str(&format!("<c r=\"{cellRef}\""));
                if cell.style != 0 {
                    out.push_str(&format!(" s=\"{}\"", cell.style));
                }
                out.push_str(&format!(" t=\"e\"><v>{}</v></c>", escapeXmlText(e.asStr())));
            }
            CellValue::Text(s) => {
                // CDE-D3：新字符串直接写成 inlineStr，不重写 sharedStrings.xml
                out.push_str(&format!("<c r=\"{cellRef}\""));
                if cell.style != 0 {
                    out.push_str(&format!(" s=\"{}\"", cell.style));
                }
                out.push_str(&format!(
                    " t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                    escapeXmlText(&s)
                ));
            }
        }
    }

    out.push_str("</row>");
    out
}

fn buildMinimalWorksheetXml(sheet: &SheetGrid, model: &WorkbookModel) -> String {
    let dim = if sheet.hasAnyCell {
        CellRange {
            r0: 0,
            c0: 0,
            r1: sheet.maxRow,
            c1: sheet.maxCol,
        }
        .toA1()
    } else {
        "A1".to_owned()
    };
    let paneXml = if sheet.freezeRows > 0 || sheet.freezeCols > 0 {
        let topLeft = formatCellRef(sheet.freezeRows, sheet.freezeCols);
        format!(
            "<pane xSplit=\"{}\" ySplit=\"{}\" topLeftCell=\"{topLeft}\" activePane=\"bottomRight\" state=\"frozen\"/>",
            sheet.freezeCols, sheet.freezeRows
        )
    } else {
        String::new()
    };
    let colsXml = serializeColsXml(sheet);
    let dataXml = serializeAllSheetData(sheet, model);
    let mergesXml = serializeMergeCellsXml(sheet.merges.ranges());
    let afXml = sheet
        .autoFilter
        .as_ref()
        .map(|af| format!("<autoFilter ref=\"{}\"/>", af.range.toA1()))
        .unwrap_or_default();

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
<dimension ref=\"{dim}\"/>\
<sheetViews><sheetView workbookViewId=\"0\">{paneXml}</sheetView></sheetViews>\
<sheetFormatPr defaultRowHeight=\"{:.2}\"/>\
{colsXml}{dataXml}{afXml}{mergesXml}</worksheet>",
        sheet.defaultRowHeightPt
    )
}

fn serializeColsXml(sheet: &SheetGrid) -> String {
    let mut cols: BTreeSet<u32> = sheet.colWidthsPx.keys().copied().collect();
    cols.extend(sheet.hiddenCols.iter().copied());
    if cols.is_empty() {
        return String::new();
    }
    let mut out = String::from("<cols>");
    for c in cols {
        let c1 = c + 1;
        let widthChars = sheet
            .colWidthsPx
            .get(&c)
            .map(|&px| pxToExcelChars(px))
            .unwrap_or(11.0);
        let hidden = if sheet.hiddenCols.contains(&c) {
            " hidden=\"1\""
        } else {
            ""
        };
        out.push_str(&format!(
            "<col min=\"{c1}\" max=\"{c1}\" width=\"{widthChars:.2}\" customWidth=\"1\"{hidden}/>"
        ));
    }
    out.push_str("</cols>");
    out
}

fn serializeMergeCellsXml(merges: &[CellRange]) -> String {
    if merges.is_empty() {
        return String::new();
    }
    let mut out = format!("<mergeCells count=\"{}\">", merges.len());
    for rng in merges {
        out.push_str(&format!("<mergeCell ref=\"{}\"/>", rng.toA1()));
    }
    out.push_str("</mergeCells>");
    out
}

fn updateDimensionAttr(xml: &str, dimRef: &str) -> String {
    if let Some(pos) = xml.find("<dimension ")
        && let Some(end) = xml[pos..].find("/>")
    {
        let mut out = String::with_capacity(xml.len() + 16);
        out.push_str(&xml[..pos]);
        out.push_str(&format!("<dimension ref=\"{dimRef}\"/>"));
        out.push_str(&xml[pos + end + 2..]);
        return out;
    }
    xml.to_owned()
}

fn patchFreezePaneXml(xml: &str, freezeRows: u32, freezeCols: u32) -> String {
    let paneXml = if freezeRows > 0 || freezeCols > 0 {
        let topLeft = formatCellRef(freezeRows, freezeCols);
        format!(
            "<pane xSplit=\"{freezeCols}\" ySplit=\"{freezeRows}\" topLeftCell=\"{topLeft}\" activePane=\"bottomRight\" state=\"frozen\"/>"
        )
    } else {
        String::new()
    };

    // 先清除旧的 <pane .../>
    let mut cleaned = xml.to_owned();
    if let Some(pStart) = cleaned.find("<pane ")
        && let Some(pEnd) = cleaned[pStart..].find("/>")
    {
        cleaned.replace_range(pStart..pStart + pEnd + 2, "");
    }
    if paneXml.is_empty() {
        return cleaned;
    }
    if let Some(svPos) = cleaned.find("<sheetView ")
        && let Some(gt) = cleaned[svPos..].find('>')
    {
        let tagSlice = &cleaned[svPos..svPos + gt + 1];
        if let Some(prefix) = tagSlice.strip_suffix("/>") {
            let openTag = format!("{prefix}>");
            cleaned.replace_range(
                svPos..svPos + gt + 1,
                &format!("{openTag}{paneXml}</sheetView>"),
            );
        } else {
            cleaned.insert_str(svPos + gt + 1, &paneXml);
        }
    }
    cleaned
}

fn patchColsXml(xml: &str, sheet: &SheetGrid) -> String {
    let colsXml = serializeColsXml(sheet);
    if let Some(start) = xml.find("<cols>")
        && let Some(endRel) = xml[start..].find("</cols>")
    {
        let mut out = xml.to_owned();
        out.replace_range(start..start + endRel + "</cols>".len(), &colsXml);
        return out;
    }
    if colsXml.is_empty() {
        return xml.to_owned();
    }
    if let Some(sdPos) = xml.find("<sheetData") {
        let mut out = xml.to_owned();
        out.insert_str(sdPos, &colsXml);
        return out;
    }
    xml.to_owned()
}

fn patchMergeCellsXml(xml: &str, merges: &[CellRange]) -> String {
    let mergesXml = serializeMergeCellsXml(merges);
    if let Some(start) = xml.find("<mergeCells")
        && let Some(endRel) = xml[start..].find("</mergeCells>")
    {
        let mut out = xml.to_owned();
        out.replace_range(start..start + endRel + "</mergeCells>".len(), &mergesXml);
        return out;
    }
    if mergesXml.is_empty() {
        return xml.to_owned();
    }
    if let Some(sdEnd) = xml.find("</sheetData>") {
        let pos = sdEnd + "</sheetData>".len();
        let mut out = xml.to_owned();
        out.insert_str(pos, &mergesXml);
        return out;
    }
    xml.to_owned()
}

fn patchAutoFilterXml(xml: &str, range: Option<CellRange>) -> String {
    let afXml = range
        .map(|r| format!("<autoFilter ref=\"{}\"/>", r.toA1()))
        .unwrap_or_default();
    if let Some(start) = xml.find("<autoFilter") {
        if let Some(endRel) = xml[start..].find("</autoFilter>") {
            let mut out = xml.to_owned();
            out.replace_range(start..start + endRel + "</autoFilter>".len(), &afXml);
            return out;
        }
        if let Some(endRel) = xml[start..].find("/>") {
            let mut out = xml.to_owned();
            out.replace_range(start..start + endRel + 2, &afXml);
            return out;
        }
    }
    if afXml.is_empty() {
        return xml.to_owned();
    }
    if let Some(sdEnd) = xml.find("</sheetData>") {
        let pos = sdEnd + "</sheetData>".len();
        let mut out = xml.to_owned();
        out.insert_str(pos, &afXml);
        return out;
    }
    xml.to_owned()
}

/// 局部修补 `xl/workbook.xml`：置 `fullCalcOnLoad="1"`（`CDE-D4`）并在工作表管理变更时同步 `<sheets>`。
fn patchWorkbookXml(wbXml: &str, model: &WorkbookModel) -> Result<String, DocError> {
    let mut out = wbXml.to_owned();

    if model.workbookMetaDirty
        && let Some(start) = out.find("<sheets>")
        && let Some(endRel) = out[start..].find("</sheets>")
    {
        let mut sheetsXml = String::from("<sheets>");
        for sheet in &model.sheets {
            let relId = sheet.relId.as_deref().unwrap_or("rId1");
            let stateAttr = if sheet.hidden { " state=\"hidden\"" } else { "" };
            sheetsXml.push_str(&format!(
                "<sheet name=\"{}\" sheetId=\"{}\" r:id=\"{}\"{stateAttr}/>",
                escapeXmlAttr(&sheet.name),
                sheet.sheetIdNum,
                escapeXmlAttr(relId)
            ));
        }
        sheetsXml.push_str("</sheets>");
        out.replace_range(start..start + endRel + "</sheets>".len(), &sheetsXml);
    }

    if model.formulaTouched {
        if let Some(cpStart) = out.find("<calcPr")
            && let Some(gtRel) = out[cpStart..].find('>')
        {
            let tagEnd = cpStart + gtRel + 1;
            let tag = &out[cpStart..tagEnd];
            let updated = if tag.contains("fullCalcOnLoad=") {
                replaceAttrValue(tag, "fullCalcOnLoad", "1")
            } else if let Some(prefix) = tag.strip_suffix("/>") {
                format!("{prefix} fullCalcOnLoad=\"1\"/>")
            } else if let Some(prefix) = tag.strip_suffix('>') {
                format!("{prefix} fullCalcOnLoad=\"1\">")
            } else {
                tag.to_owned()
            };
            out.replace_range(cpStart..tagEnd, &updated);
        } else if let Some(closePos) = out.rfind("</workbook>") {
            out.insert_str(closePos, "<calcPr fullCalcOnLoad=\"1\"/>");
        }
    }

    Ok(out)
}

fn replaceAttrValue(tag: &str, attrName: &str, newVal: &str) -> String {
    for quote in ['"', '\''] {
        let needle = format!("{attrName}={quote}");
        if let Some(pos) = tag.find(&needle) {
            let valStart = pos + needle.len();
            if let Some(valEndRel) = tag[valStart..].find(quote) {
                let mut s = tag.to_owned();
                s.replace_range(valStart..valStart + valEndRel, newVal);
                return s;
            }
        }
    }
    tag.to_owned()
}

fn normalizeArgbHex(raw: &str) -> Option<String> {
    let clean = raw.trim().trim_start_matches('#');
    if !clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match clean.len() {
        6 => Some(format!("FF{}", clean.to_ascii_uppercase())),
        8 => Some(clean.to_ascii_uppercase()),
        _ => None,
    }
}

/// 将新增的自定义数字格式、字体、填充、边框与 `cellXfs` 条目追加到 `xl/styles.xml` 表尾（保留原未知元素）。
fn patchStylesXml(
    origBytes: &[u8],
    newStyles: &[CellStyle],
    customNumFmts: &BTreeMap<u32, String>,
) -> Result<Vec<u8>, DocError> {
    let mut xml = std::str::from_utf8(origBytes)
        .map_err(|_| DocError::new(400, "MALFORMED", "styles.xml 不是合法 UTF-8"))?
        .to_owned();

    let baseFonts = countElementsInSection(&xml, "<fonts", "</fonts>", "<font");
    let baseFills = countElementsInSection(&xml, "<fills", "</fills>", "<fill");
    let baseBorders = countElementsInSection(&xml, "<borders", "</borders>", "<border");
    let baseXfs = countElementsInSection(&xml, "<cellXfs", "</cellXfs>", "<xf");

    let mut addFonts = String::new();
    let mut addFills = String::new();
    let mut addBorders = String::new();
    let mut addXfs = String::new();

    for (idx, style) in newStyles.iter().enumerate() {
        let fontId = baseFonts + idx;
        let fillId = baseFills + idx;
        let borderId = baseBorders + idx;

        // Font
        let sz = f32::from(style.font.sizeDeciPt) / 10.0;
        let mut fXml = format!(
            "<font>{}{}{}{}<sz val=\"{sz:.1}\"/><name val=\"{}\"/>",
            if style.font.bold { "<b/>" } else { "" },
            if style.font.italic { "<i/>" } else { "" },
            if style.font.underline { "<u/>" } else { "" },
            if style.font.strike { "<strike/>" } else { "" },
            escapeXmlAttr(&style.font.name),
        );
        if let Some(rgb) = style.font.colorRgb.as_deref().and_then(normalizeArgbHex) {
            fXml.push_str(&format!("<color rgb=\"{rgb}\"/>"));
        }
        fXml.push_str("</font>");
        addFonts.push_str(&fXml);

        // Fill
        if let Some(bg) = style.fill.bgRgb.as_deref().and_then(normalizeArgbHex) {
            addFills.push_str(&format!(
                "<fill><patternFill patternType=\"solid\"><fgColor rgb=\"{bg}\"/></patternFill></fill>"
            ));
        } else {
            addFills.push_str("<fill><patternFill patternType=\"none\"/></fill>");
        }

        // Border
        addBorders.push_str(&serializeBorderXml(&style.border));

        // XF
        let mut alignXml = String::new();
        if style.align.horizontal.is_some()
            || style.align.vertical.is_some()
            || style.align.wrapText
        {
            alignXml.push_str("<alignment");
            if let Some(h) = &style.align.horizontal {
                alignXml.push_str(&format!(" horizontal=\"{}\"", escapeXmlAttr(h)));
            }
            if let Some(v) = &style.align.vertical {
                alignXml.push_str(&format!(" vertical=\"{}\"", escapeXmlAttr(v)));
            }
            if style.align.wrapText {
                alignXml.push_str(" wrapText=\"1\"");
            }
            alignXml.push_str("/>");
        }
        let applyAlign = if alignXml.is_empty() { "" } else { " applyAlignment=\"1\"" };
        addXfs.push_str(&format!(
            "<xf numFmtId=\"{}\" fontId=\"{fontId}\" fillId=\"{fillId}\" borderId=\"{borderId}\" xfId=\"0\" applyNumberFormat=\"1\" applyFont=\"1\" applyFill=\"1\" applyBorder=\"1\"{applyAlign}>{alignXml}</xf>",
            style.numFmtId
        ));
    }

    // 补充新自定义数字格式
    let mut newNumFmtXml = String::new();
    for (&id, code) in customNumFmts {
        let marker = format!("numFmtId=\"{id}\"");
        if !xml.contains(&marker) {
            newNumFmtXml.push_str(&format!(
                "<numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>",
                escapeXmlAttr(code)
            ));
        }
    }
    if !newNumFmtXml.is_empty() {
        let addedCount = newNumFmtXml.matches("<numFmt ").count();
        let existingNf = countElementsInSection(&xml, "<numFmts", "</numFmts>", "<numFmt");
        if !appendItemsToXmlSection(&mut xml, "numFmts", &newNumFmtXml, existingNf + addedCount)
            && let Some(fontsPos) = xml.find("<fonts")
        {
            xml.insert_str(
                fontsPos,
                &format!("<numFmts count=\"{addedCount}\">{newNumFmtXml}</numFmts>"),
            );
        }
    }

    appendItemsToXmlSection(&mut xml, "fonts", &addFonts, baseFonts + newStyles.len());
    appendItemsToXmlSection(&mut xml, "fills", &addFills, baseFills + newStyles.len());
    appendItemsToXmlSection(&mut xml, "borders", &addBorders, baseBorders + newStyles.len());
    appendItemsToXmlSection(&mut xml, "cellXfs", &addXfs, baseXfs + newStyles.len());

    Ok(xml.into_bytes())
}

/// 向 `<tagName ...>...</tagName>` 或自闭合 `<tagName .../>` 尾部追加子项并更新 `count` 属性。
fn appendItemsToXmlSection(
    xml: &mut String,
    tagName: &str,
    itemsXml: &str,
    newCount: usize,
) -> bool {
    let openPrefix = format!("<{tagName}");
    let closeTag = format!("</{tagName}>");
    if let Some(pos) = xml.find(&closeTag) {
        xml.insert_str(pos, itemsXml);
        *xml = updateSectionCountAttr(xml, &openPrefix, newCount);
        return true;
    }
    // 处理自闭合标签如 `<fonts count="0"/>` / `<borders/>`
    let mut searchStart = 0usize;
    while let Some(rel) = xml[searchStart..].find(&openPrefix) {
        let start = searchStart + rel;
        let after = xml.as_bytes().get(start + openPrefix.len()).copied();
        if matches!(after, Some(b' ' | b'/' | b'>')) {
            if let Some(gtRel) = xml[start..].find('>') {
                let tagEnd = start + gtRel + 1;
                let tag = &xml[start..tagEnd];
                if let Some(prefix) = tag.strip_suffix("/>") {
                    let openWithCount = if prefix.contains("count=") {
                        format!("{}>", replaceAttrValue(prefix, "count", &newCount.to_string()))
                    } else {
                        format!("{prefix} count=\"{newCount}\">")
                    };
                    xml.replace_range(start..tagEnd, &format!("{openWithCount}{itemsXml}{closeTag}"));
                    return true;
                }
            }
            break;
        }
        searchStart = start + openPrefix.len();
    }
    false
}

fn serializeBorderXml(b: &super::style::BorderStyle) -> String {
    let edge = |name: &str, e: &Option<super::style::BorderEdge>| -> String {
        match e {
            None => format!("<{name}/>"),
            Some(ed) => {
                if let Some(rgb) = ed.colorRgb.as_deref().and_then(normalizeArgbHex) {
                    format!(
                        "<{name} style=\"{}\"><color rgb=\"{rgb}\"/></{name}>",
                        escapeXmlAttr(&ed.style)
                    )
                } else {
                    format!("<{name} style=\"{}\"/>", escapeXmlAttr(&ed.style))
                }
            }
        }
    };
    format!(
        "<border>{}{}{}{}<diagonal/></border>",
        edge("left", &b.left),
        edge("right", &b.right),
        edge("top", &b.top),
        edge("bottom", &b.bottom),
    )
}

fn countElementsInSection(xml: &str, openTag: &str, closeTag: &str, itemPrefix: &str) -> usize {
    let Some(start) = xml.find(openTag) else {
        return 0;
    };
    let Some(endRel) = xml[start..].find(closeTag) else {
        return 0;
    };
    let slice = &xml[start..start + endRel];
    // 跳过容器标签本身
    let bodyStart = slice.find('>').map(|i| i + 1).unwrap_or(0);
    let body = &slice[bodyStart..];
    let mut count = 0usize;
    let mut rest = body;
    while let Some(p) = rest.find(itemPrefix) {
        let after = rest.as_bytes().get(p + itemPrefix.len()).copied();
        if matches!(after, Some(b' ' | b'>' | b'/')) {
            count += 1;
        }
        rest = &rest[p + itemPrefix.len()..];
    }
    count
}

fn updateSectionCountAttr(xml: &str, openTag: &str, newCount: usize) -> String {
    let Some(start) = xml.find(openTag) else {
        return xml.to_owned();
    };
    let Some(gtRel) = xml[start..].find('>') else {
        return xml.to_owned();
    };
    let tag = &xml[start..start + gtRel + 1];
    let nextTag = if tag.contains("count=\"") {
        replaceAttrValue(tag, "count", &newCount.to_string())
    } else {
        format!("{} count=\"{newCount}\">", &tag[..tag.len() - 1])
    };
    let mut out = xml.to_owned();
    out.replace_range(start..start + gtRel + 1, &nextTag);
    out
}

fn findNextWorksheetNumber<R: std::io::Read + std::io::Seek>(pkg: &ZipPackage<R>) -> u32 {
    let mut maxNum = 0u32;
    for entry in pkg.entries() {
        let low = entry.originalName.to_ascii_lowercase();
        if let Some(rest) = low.strip_prefix("xl/worksheets/sheet")
            && let Some(numStr) = rest.strip_suffix(".xml")
            && let Ok(n) = numStr.parse::<u32>()
            && n > maxNum
        {
            maxNum = n;
        }
    }
    maxNum + 1
}

fn nextRelId(rels: &Relationships) -> String {
    let mut maxId = 0u32;
    for item in &rels.items {
        if let Some(rest) = item.id.strip_prefix("rId")
            && let Ok(n) = rest.parse::<u32>()
            && n > maxId
        {
            maxId = n;
        }
    }
    format!("rId{}", maxId + 1)
}

/// 供 `WorkbookSession::exportAs("xlsx")` 或 `saveAs` 调用：原位或按目标格式导出完整 `.xlsx`。
pub fn ensureAndPatchOrExportXlsx(model: &mut WorkbookModel) -> Result<Vec<u8>, DocError> {
    ensureAndPatchOrExportXlsxWithTarget(model, None)
}

/// 按目标格式（如 `Some("xlsx")` 从 `.xlsm`/`.xltx` 另存）执行局部写回或流式新建导出。
pub fn ensureAndPatchOrExportXlsxWithTarget(
    model: &mut WorkbookModel,
    targetFormat: Option<&str>,
) -> Result<Vec<u8>, DocError> {
    if model.originalBytes.is_some()
        && matches!(model.sourceFormat.as_str(), "xlsx" | "xlsm" | "xltx")
    {
        return patchWorkbookBytesWithTarget(model, targetFormat);
    }
    ensureAllSheetsLoaded(model)?;
    super::xlsxWriter::writeWorkbookToXlsxBytes(model)
}
