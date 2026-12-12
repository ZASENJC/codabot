//! OLE2 / CFBF 只读探测（基于 `cfb`）：识别加密 OOXML 外壳（`EncryptedPackage` / `EncryptionInfo`）及旧版 Office 流。

use crate::error::DocError;
use std::io::{Cursor, Read, Seek};

/// CFBF 容器摘要。
#[derive(Debug, Clone, Default)]
pub struct CfbfSummary {
    pub isEncryptedOoxml: bool,
    pub hasWordStream: bool,
    pub hasExcelStream: bool,
    pub hasPptStream: bool,
    pub rootStreams: Vec<String>,
}

/// 从任意可读可寻址流只读检查 OLE2 / CFBF 容器。
pub fn inspectCfbf<R: Read + Seek>(reader: R) -> Result<CfbfSummary, DocError> {
    let comp = cfb::CompoundFile::open(reader)
        .map_err(|_| DocError::new(400, "MALFORMED", "OLE2 容器损坏或无法解析"))?;
    let mut summary = CfbfSummary::default();
    let mut hasEncryptedPackage = false;
    let mut hasEncryptionInfo = false;

    for entry in comp.read_root_storage() {
        let name = entry.name().trim_start_matches('/').to_owned();
        if name.eq_ignore_ascii_case("EncryptedPackage") {
            hasEncryptedPackage = true;
        } else if name.eq_ignore_ascii_case("EncryptionInfo") {
            hasEncryptionInfo = true;
        } else if name.eq_ignore_ascii_case("WordDocument") {
            summary.hasWordStream = true;
        } else if name.eq_ignore_ascii_case("Workbook") || name.eq_ignore_ascii_case("Book") {
            summary.hasExcelStream = true;
        } else if name.eq_ignore_ascii_case("PowerPoint Document") {
            summary.hasPptStream = true;
        }
        if summary.rootStreams.len() < 128 {
            summary.rootStreams.push(name);
        }
    }
    summary.isEncryptedOoxml = hasEncryptedPackage || hasEncryptionInfo;
    Ok(summary)
}

/// 从内存字节只读检查 OLE2 / CFBF 容器。
pub fn inspectCfbfBytes(bytes: &[u8]) -> Result<CfbfSummary, DocError> {
    inspectCfbf(Cursor::new(bytes))
}
