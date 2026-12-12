//! 旧版电子表格格式（`.xls` / `.xlsb` / `.ods`）只读解析器（基于纯 Rust `calamine 0.40`）。
//!
//! 只读预览全部 Sheet 的值、公式文本与合并区，可由 `xlsxWriter` 升级另存为标准 `.xlsx` 副本后编辑。

use super::{
    grid::{
        CellRange, ChunkShape, ExcelError, FormulaEntry, PackedCell, SheetGrid, WorkbookModel,
    },
    xlsxReader::stripXlfnPrefixes,
};
use crate::{
    container::ZipPackage,
    error::DocError,
    ooxml::opc::validateSafeXml,
};
use calamine::{Data, Ods, Reader, Xls, Xlsb};
use std::io::Cursor;

pub fn openLegacySpreadsheet(bytes: &[u8], ext: &str) -> Result<WorkbookModel, DocError> {
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    match lower.as_str() {
        "xls" => {
            let mut wb: Xls<_> = Xls::new(Cursor::new(bytes))
                .map_err(|e| DocError::new(400, "MALFORMED", format!("无法解析 .xls 工作簿：{e}")))?;
            let mut model = extractFromCalamine(&mut wb, "xls")?;
            for sheet in &mut model.sheets {
                if let Ok(merged) = wb.merge_cells_by_sheet_name(&sheet.name) {
                    let ranges = merged
                        .into_iter()
                        .map(|dim| {
                            CellRange::normalized(dim.start.0, dim.start.1, dim.end.0, dim.end.1)
                        })
                        .collect();
                    sheet.merges.setAll(ranges);
                }
            }
            Ok(model)
        }
        "xlsb" => {
            // 先过统一安全 ZIP 容器边界检查（条目数、解压比、总解压体积、路径穿越）
            let _pkg = ZipPackage::open(Cursor::new(bytes))?;
            let mut wb: Xlsb<_> = Xlsb::new(Cursor::new(bytes))
                .map_err(|e| DocError::new(400, "MALFORMED", format!("无法解析 .xlsb 工作簿：{e}")))?;
            extractFromCalamine(&mut wb, "xlsb")
        }
        "ods" => {
            // 先过统一安全 ZIP 容器与 XML XXE/DOCTYPE 预检
            let mut pkg = ZipPackage::open(Cursor::new(bytes))?;
            for xmlPart in ["content.xml", "styles.xml"] {
                if let Some(partBytes) = pkg.readEntry(xmlPart)? {
                    validateSafeXml(&partBytes)?;
                }
            }
            let mut wb: Ods<_> = Ods::new(Cursor::new(bytes))
                .map_err(|e| DocError::new(400, "MALFORMED", format!("无法解析 .ods 电子表格：{e}")))?;
            extractFromCalamine(&mut wb, "ods")
        }
        _ => Err(DocError::new(
            400,
            "UNSUPPORTED",
            format!("不支持的旧版表格格式：.{lower}"),
        )),
    }
}

fn extractFromCalamine<R, RS>(wb: &mut R, format: &str) -> Result<WorkbookModel, DocError>
where
    RS: std::io::Read + std::io::Seek,
    R: Reader<RS>,
{
    let names = wb.sheet_names();
    let mut model = WorkbookModel {
        sheets: Vec::new(),
        activeSheet: 0,
        sourceFormat: format.to_owned(),
        readOnly: true,
        readOnlyReason: Some(format!(
            "旧版 .{format} 格式为只读预览，请导出或另存为 .xlsx 副本后编辑"
        )),
        ..WorkbookModel::default()
    };

    for (idx, name) in names.iter().enumerate() {
        let range = wb.worksheet_range(name).ok();
        let formulasRange = wb.worksheet_formula(name).ok();

        let (startRow, startCol, widthCols) = range
            .as_ref()
            .map(|r| {
                let (sr, sc) = r.start().unwrap_or((0, 0));
                (sr, sc, r.width())
            })
            .unwrap_or((0, 0, 0));

        let shape = if startCol as usize + widthCols <= 32 {
            ChunkShape::Narrow256x16
        } else {
            ChunkShape::Square64
        };
        let mut sheet = SheetGrid::new(
            format!("sheet{}", idx + 1),
            name.clone(),
            (idx + 1) as u32,
            shape,
        );

        if let Some(rng) = range {
            for (relR, row) in rng.rows().enumerate() {
                let r = startRow + relR as u32;
                for (relC, val) in row.iter().enumerate() {
                    let c = startCol + relC as u32;
                    let packed = convertCalamineData(val, &mut model.strings);
                    if !packed.isTriviallyEmpty() {
                        sheet.setCell(r, c, packed);
                    }
                }
            }
        }

        if let Some(fRng) = formulasRange {
            let (fsr, fsc) = fRng.start().unwrap_or((0, 0));
            for (relR, row) in fRng.rows().enumerate() {
                let r = fsr + relR as u32;
                for (relC, fStr) in row.iter().enumerate() {
                    let trimmed = fStr.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let c = fsc + relC as u32;
                    let cleaned = stripXlfnPrefixes(trimmed.trim_start_matches('='));
                    let fid = model.formulas.insert(FormulaEntry {
                        source: cleaned,
                        isArray: false,
                        arrayRef: None,
                        sharedGroup: None,
                        uncalculated: false,
                        possiblyStale: false,
                        circular: false,
                        cachedRawValue: None,
                        modified: false,
                    });
                    let mut existing = sheet.getCell(r, c);
                    existing.formula = Some(fid);
                    sheet.setCell(r, c, existing);
                }
            }
        }

        sheet.loaded = true;
        model.sheets.push(sheet);
    }

    if model.sheets.is_empty() {
        model.sheets.push(SheetGrid::new(
            "sheet1".to_owned(),
            "Sheet1".to_owned(),
            1,
            ChunkShape::Narrow256x16,
        ));
    }

    Ok(model)
}

fn convertCalamineData(val: &Data, pool: &mut super::grid::StringPool) -> PackedCell {
    match val {
        Data::Empty => PackedCell::empty(),
        Data::Int(i) => PackedCell::number(*i as f64, 0, None),
        Data::Float(f) => PackedCell::number(*f, 0, None),
        Data::Bool(b) => PackedCell::boolean(*b, 0, None),
        Data::String(s) => PackedCell::stringId(pool.intern(s), 0, None),
        Data::DateTime(dt) => PackedCell::number(dt.as_f64(), 0, None),
        Data::DateTimeIso(s) | Data::DurationIso(s) => PackedCell::stringId(pool.intern(s), 0, None),
        Data::Error(err) => {
            let s = err.to_string();
            let code = ExcelError::fromStr(&s).unwrap_or(ExcelError::Value);
            PackedCell::error(code, 0, None)
        }
    }
}
