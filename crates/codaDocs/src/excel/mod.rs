//! 原生 Excel 电子表格引擎（D3：`codaDocs::excel`，`docs/codaDocsExcelDesign.md`）。
//!
//! - `grid`：严格 16 字节 NaN-boxing `PackedCell`、自适应分块（`64×64` / `256×16`）、字符串池与 O(1) 合并区桶索引；
//! - `style`：`xl/styles.xml` 去重样式表与主题色/色偏解析；
//! - `numFmt`：ECMA-376 数字与日期格式（1900 含伪闰日 / 1904、`[DBNum1..3]`、`[$-804]`、`aaa`/`aaaa`）；
//! - `xlsxReader`：流式按 Sheet 懒加载 `.xlsx`/`.xlsm`/`.xltx`，记录 `<row>` 字节区间与共享公式展开；
//! - `legacyReader`：纯 Rust `calamine` 只读解析 `.xls`/`.xlsb`/`.ods`；
//! - `csv`：编码与分隔符嗅探、RFC 4180 解析与防公式注入写出。

pub mod csv;
pub mod grid;
pub mod legacyReader;
pub mod numFmt;
pub mod style;
pub mod xlsxReader;

use crate::error::DocError;
use grid::WorkbookModel;

/// 按文件扩展名打开任意支持的电子表格工作簿（`.xlsx`/`.xlsm`/`.xltx`/`.xls`/`.xlsb`/`.ods`/`.csv`/`.tsv`）。
pub fn openWorkbookBytes(bytes: &[u8], fileName: &str) -> Result<WorkbookModel, DocError> {
    let ext = std::path::Path::new(fileName)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("xlsx")
        .to_ascii_lowercase();
    let stem = std::path::Path::new(fileName)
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
