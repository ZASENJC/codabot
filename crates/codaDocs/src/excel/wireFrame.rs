//! Excel 视口紧凑二进制帧编解码（`EXVP`，`docs/codaDocsExcelDesign.md` §4.1，`CDE-D7`）。
//!
//! 全部整数字段采用小端序（Little-Endian），4 字节对齐，供前端 `DataView` 在 < 0.5 ms 内解码：
//! 1. 40 字节定长头：魔数 `EXVP`、版本 `u16`、保留 `u16`、`rowStart..rowEnd`、`colStart..colEnd`、
//!    `cellCount (N)`、`mergeCount (M)`、`strCount (S)`、`strBlobBytes (B)`；
//! 2. `rowHeights`: `(rowEnd - rowStart + 1) × f32`；
//! 3. `colWidths`: `(colEnd - colStart + 1) × f32`；
//! 4. `merges`: `M × (r0, c0, r1, c1)`（4 × `u32`）；
//! 5. `strOffsets`: `(S + 1) × u32`；
//! 6. `strBlob`: `B` 字节 UTF-8 连续拼接 + 0..3 字节 4 字节对齐填充；
//! 7. `cells`: `N × 16` 字节 `(relRow: u16, relCol: u16, flags: u8, rawValType: u8, reserved: u16, styleId: u32, displayStrIdx: u32)`。

use super::{
    grid::{CellRange, CellValue, RawValType, WorkbookModel},
    numFmt::formatCellValue,
};
use crate::error::DocError;
use std::collections::HashMap;

pub const exvpMagic: &[u8; 4] = b"EXVP";
pub const exvpVersion: u16 = 1;

pub const flagHasFormula: u8 = 1 << 0;
pub const flagUncalculated: u8 = 1 << 1;
pub const flagPossiblyStale: u8 = 1 << 2;
pub const flagHasComment: u8 = 1 << 3;
pub const flagCircular: u8 = 1 << 4;

#[derive(Debug, Clone, PartialEq)]
pub struct DecodedViewportCell {
    pub relRow: u16,
    pub relCol: u16,
    pub flags: u8,
    pub rawValType: u8,
    pub styleId: u32,
    pub displayText: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecodedViewportFrame {
    pub rowStart: u32,
    pub rowEnd: u32,
    pub colStart: u32,
    pub colEnd: u32,
    pub rowHeights: Vec<f32>,
    pub colWidths: Vec<f32>,
    pub merges: Vec<CellRange>,
    pub cells: Vec<DecodedViewportCell>,
}

/// 将指定工作表的 `[rowStart..=rowEnd] × [colStart..=colEnd]` 视口编码为紧凑 `EXVP` 二进制帧。
pub fn encodeViewportFrame(
    model: &WorkbookModel,
    sheetIdx: usize,
    rowStart: u32,
    rowEnd: u32,
    colStart: u32,
    colEnd: u32,
) -> Result<Vec<u8>, DocError> {
    let sheet = model
        .sheets
        .get(sheetIdx)
        .ok_or_else(|| DocError::notFound("指定的工作表不存在"))?;

    let r0 = rowStart;
    let r1 = rowEnd.max(r0).min(r0.saturating_add(500));
    let c0 = colStart;
    let c1 = colEnd.max(c0).min(c0.saturating_add(200));

    let numRows = (r1 - r0 + 1) as usize;
    let numCols = (c1 - c0 + 1) as usize;

    let mut rowHeights = Vec::with_capacity(numRows);
    for viewR in r0..=r1 {
        let physR = sheet.physicalRow(viewR);
        rowHeights.push(sheet.rowHeightPx(physR));
    }
    let mut colWidths = Vec::with_capacity(numCols);
    for c in c0..=c1 {
        colWidths.push(sheet.colWidthPx(c));
    }

    let merges = sheet.merges.inViewport(CellRange {
        r0,
        c0,
        r1,
        c1,
    });

    // 局部字符串去重表（索引 0 恒为空串）
    let mut strTable: Vec<String> = vec![String::new()];
    let mut strMap: HashMap<String, u32> = HashMap::new();
    strMap.insert(String::new(), 0);

    let mut internStr = |text: String| -> u32 {
        if text.is_empty() {
            return 0;
        }
        if let Some(&id) = strMap.get(&text) {
            return id;
        }
        let id = strTable.len() as u32;
        strMap.insert(text.clone(), id);
        strTable.push(text);
        id
    };

    struct RawCellItem {
        relRow: u16,
        relCol: u16,
        flags: u8,
        rawValType: u8,
        styleId: u32,
        displayStrIdx: u32,
    }
    let mut cells: Vec<RawCellItem> = Vec::new();

    for viewR in r0..=r1 {
        let physR = sheet.physicalRow(viewR);
        if sheet.hiddenRows.contains(&physR) {
            continue;
        }
        for c in c0..=c1 {
            if sheet.hiddenCols.contains(&c) {
                continue;
            }
            let packed = sheet.getCell(physR, c);
            let hasComment = sheet.comments.contains_key(&(physR, c));
            if packed.isTriviallyEmpty() && !hasComment {
                continue;
            }
            let val = packed.unpack(&model.strings);
            let fmtCode = &model.styles.get(packed.style).numFmtCode;
            let display = if matches!(val, CellValue::Empty) {
                String::new()
            } else {
                formatCellValue(&val, fmtCode, model.date1904).text
            };
            let displayIdx = internStr(display);

            let mut flags = 0u8;
            if let Some(fid) = packed.formula {
                flags |= flagHasFormula;
                if let Some(entry) = model.formulas.get(fid) {
                    if entry.uncalculated {
                        flags |= flagUncalculated;
                    }
                    if entry.possiblyStale {
                        flags |= flagPossiblyStale;
                    }
                    if entry.circular {
                        flags |= flagCircular;
                    }
                }
            }
            if hasComment {
                flags |= flagHasComment;
            }

            cells.push(RawCellItem {
                relRow: (viewR - r0) as u16,
                relCol: (c - c0) as u16,
                flags,
                rawValType: packed.kind() as u8,
                styleId: packed.style,
                displayStrIdx: displayIdx,
            });
        }
    }

    // 拼接字符串表
    let mut strOffsets: Vec<u32> = Vec::with_capacity(strTable.len() + 1);
    let mut strBlob: Vec<u8> = Vec::new();
    for s in &strTable {
        strOffsets.push(strBlob.len() as u32);
        strBlob.extend_from_slice(s.as_bytes());
    }
    strOffsets.push(strBlob.len() as u32);
    let strBlobRawLen = strBlob.len() as u32;
    let padLen = (4 - (strBlob.len() % 4)) % 4;

    let totalSize = 40
        + rowHeights.len() * 4
        + colWidths.len() * 4
        + merges.len() * 16
        + strOffsets.len() * 4
        + strBlob.len()
        + padLen
        + cells.len() * 16;
    let mut buf = Vec::with_capacity(totalSize);

    // 1. 40 字节头部
    buf.extend_from_slice(exvpMagic);
    buf.extend_from_slice(&exvpVersion.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&r0.to_le_bytes());
    buf.extend_from_slice(&r1.to_le_bytes());
    buf.extend_from_slice(&c0.to_le_bytes());
    buf.extend_from_slice(&c1.to_le_bytes());
    buf.extend_from_slice(&(cells.len() as u32).to_le_bytes());
    buf.extend_from_slice(&(merges.len() as u32).to_le_bytes());
    buf.extend_from_slice(&(strTable.len() as u32).to_le_bytes());
    buf.extend_from_slice(&strBlobRawLen.to_le_bytes());

    // 2. 行高与列宽
    for h in rowHeights {
        buf.extend_from_slice(&h.to_le_bytes());
    }
    for w in colWidths {
        buf.extend_from_slice(&w.to_le_bytes());
    }

    // 3. 合并区
    for m in merges {
        buf.extend_from_slice(&m.r0.to_le_bytes());
        buf.extend_from_slice(&m.c0.to_le_bytes());
        buf.extend_from_slice(&m.r1.to_le_bytes());
        buf.extend_from_slice(&m.c1.to_le_bytes());
    }

    // 4. 字符串偏移与 UTF-8 块（4 字节对齐）
    for off in strOffsets {
        buf.extend_from_slice(&off.to_le_bytes());
    }
    buf.extend_from_slice(&strBlob);
    buf.resize(buf.len() + padLen, 0);

    // 5. 单元格（每条 16 字节）
    for cell in cells {
        buf.extend_from_slice(&cell.relRow.to_le_bytes());
        buf.extend_from_slice(&cell.relCol.to_le_bytes());
        buf.push(cell.flags);
        buf.push(cell.rawValType);
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&cell.styleId.to_le_bytes());
        buf.extend_from_slice(&cell.displayStrIdx.to_le_bytes());
    }

    Ok(buf)
}

/// 解码 `EXVP` 二进制帧（供仓库外一致性验证使用）。
pub fn decodeViewportFrame(bytes: &[u8]) -> Result<DecodedViewportFrame, DocError> {
    if bytes.len() < 40 || &bytes[0..4] != exvpMagic {
        return Err(DocError::bad("无效的 EXVP 视口二进制帧"));
    }
    let readU16 = |off: usize| -> Result<u16, DocError> {
        let slice = bytes
            .get(off..off + 2)
            .ok_or_else(|| DocError::bad("EXVP 帧截断"))?;
        Ok(u16::from_le_bytes([slice[0], slice[1]]))
    };
    let readU32 = |off: usize| -> Result<u32, DocError> {
        let slice = bytes
            .get(off..off + 4)
            .ok_or_else(|| DocError::bad("EXVP 帧截断"))?;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    };
    let readF32 = |off: usize| -> Result<f32, DocError> {
        let slice = bytes
            .get(off..off + 4)
            .ok_or_else(|| DocError::bad("EXVP 帧截断"))?;
        Ok(f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    };

    let version = readU16(4)?;
    if version != exvpVersion {
        return Err(DocError::bad("不支持的 EXVP 帧版本"));
    }
    let rowStart = readU32(8)?;
    let rowEnd = readU32(12)?;
    let colStart = readU32(16)?;
    let colEnd = readU32(20)?;
    let cellCount = readU32(24)? as usize;
    let mergeCount = readU32(28)? as usize;
    let strCount = readU32(32)? as usize;
    let strBlobBytes = readU32(36)? as usize;

    if rowEnd < rowStart || colEnd < colStart {
        return Err(DocError::bad("EXVP 帧行列区间非法"));
    }

    let mut pos = 40usize;
    let numRows = (rowEnd - rowStart)
        .checked_add(1)
        .ok_or_else(|| DocError::bad("EXVP 行数溢出"))? as usize;
    let numCols = (colEnd - colStart)
        .checked_add(1)
        .ok_or_else(|| DocError::bad("EXVP 列数溢出"))? as usize;

    // 预检总字节边界，避免恶意帧头声明超大计数导致 OOM 分配
    let rowHeightsBytes = numRows
        .checked_mul(4)
        .ok_or_else(|| DocError::bad("EXVP 帧长度溢出"))?;
    let colWidthsBytes = numCols
        .checked_mul(4)
        .ok_or_else(|| DocError::bad("EXVP 帧长度溢出"))?;
    let mergesBytes = mergeCount
        .checked_mul(16)
        .ok_or_else(|| DocError::bad("EXVP 帧长度溢出"))?;
    let strOffsetsBytes = strCount
        .checked_add(1)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| DocError::bad("EXVP 帧长度溢出"))?;
    let padLen = (4 - (strBlobBytes % 4)) % 4;
    let paddedBlobBytes = strBlobBytes
        .checked_add(padLen)
        .ok_or_else(|| DocError::bad("EXVP 帧长度溢出"))?;
    let cellsBytes = cellCount
        .checked_mul(16)
        .ok_or_else(|| DocError::bad("EXVP 帧长度溢出"))?;
    let expectedTotal = 40usize
        .checked_add(rowHeightsBytes)
        .and_then(|v| v.checked_add(colWidthsBytes))
        .and_then(|v| v.checked_add(mergesBytes))
        .and_then(|v| v.checked_add(strOffsetsBytes))
        .and_then(|v| v.checked_add(paddedBlobBytes))
        .and_then(|v| v.checked_add(cellsBytes))
        .ok_or_else(|| DocError::bad("EXVP 帧长度溢出"))?;
    if expectedTotal > bytes.len() {
        return Err(DocError::bad("EXVP 帧长度截断或头部计数非法"));
    }

    let mut rowHeights = Vec::with_capacity(numRows);
    for _ in 0..numRows {
        rowHeights.push(readF32(pos)?);
        pos += 4;
    }
    let mut colWidths = Vec::with_capacity(numCols);
    for _ in 0..numCols {
        colWidths.push(readF32(pos)?);
        pos += 4;
    }
    let mut merges = Vec::with_capacity(mergeCount);
    for _ in 0..mergeCount {
        let r0 = readU32(pos)?;
        let c0 = readU32(pos + 4)?;
        let r1 = readU32(pos + 8)?;
        let c1 = readU32(pos + 12)?;
        merges.push(CellRange { r0, c0, r1, c1 });
        pos += 16;
    }

    let mut strOffsets = Vec::with_capacity(strCount + 1);
    for _ in 0..=strCount {
        strOffsets.push(readU32(pos)? as usize);
        pos += 4;
    }
    let strBlob = bytes
        .get(pos..pos + strBlobBytes)
        .ok_or_else(|| DocError::bad("EXVP 字符串区截断"))?;
    pos += paddedBlobBytes;

    let mut strings = Vec::with_capacity(strCount);
    for idx in 0..strCount {
        let s0 = strOffsets[idx];
        let s1 = strOffsets[idx + 1];
        if s0 > s1 {
            return Err(DocError::bad("EXVP 字符串偏移倒置"));
        }
        let slice = strBlob
            .get(s0..s1)
            .ok_or_else(|| DocError::bad("EXVP 字符串偏移越界"))?;
        let text = std::str::from_utf8(slice)
            .map_err(|_| DocError::bad("EXVP 字符串非 UTF-8"))?
            .to_owned();
        strings.push(text);
    }

    let mut cells = Vec::with_capacity(cellCount);
    for _ in 0..cellCount {
        let relRow = readU16(pos)?;
        let relCol = readU16(pos + 2)?;
        let flags = *bytes.get(pos + 4).ok_or_else(|| DocError::bad("EXVP 单元格截断"))?;
        let rawValType = *bytes.get(pos + 5).ok_or_else(|| DocError::bad("EXVP 单元格截断"))?;
        let styleId = readU32(pos + 8)?;
        let displayStrIdx = readU32(pos + 12)? as usize;
        let displayText = strings.get(displayStrIdx).cloned().unwrap_or_default();
        cells.push(DecodedViewportCell {
            relRow,
            relCol,
            flags,
            rawValType,
            styleId,
            displayText,
        });
        pos += 16;
    }

    Ok(DecodedViewportFrame {
        rowStart,
        rowEnd,
        colStart,
        colEnd,
        rowHeights,
        colWidths,
        merges,
        cells,
    })
}

pub fn rawValTypeLabel(code: u8) -> &'static str {
    match code {
        x if x == RawValType::Number as u8 => "number",
        x if x == RawValType::String as u8 => "string",
        x if x == RawValType::Bool as u8 => "bool",
        x if x == RawValType::Error as u8 => "error",
        _ => "empty",
    }
}
