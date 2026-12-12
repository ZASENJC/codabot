//! PDF 扫描页判定（基于可提取字符数与页面位图覆盖比例）。

use serde::{Deserialize, Serialize};

/// 单页扫描检测统计信息。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfScanStats {
    pub nonWhitespaceChars: usize,
    pub imageCount: usize,
    pub maxImageCoverage: f32,
    pub totalImageCoverage: f32,
    pub suspectedScan: bool,
}

/// 判定单页是否为疑似扫描页：
/// - 几乎无可提取文字（< 20 非空白字符）且图像总覆盖率 ≥ 45%；或
/// - 完全无文字（0 字符）且存在至少一张覆盖 ≥ 20% 页面的大图。
pub fn evaluateScanPage(
    nonWhitespaceChars: usize,
    imageCount: usize,
    maxImageCoverage: f32,
    totalImageCoverage: f32,
) -> PdfScanStats {
    let clampedMax = maxImageCoverage.clamp(0.0, 1.0);
    let clampedTotal = totalImageCoverage.clamp(0.0, 1.0);
    let suspectedScan = (nonWhitespaceChars < 20 && clampedTotal >= 0.45)
        || (nonWhitespaceChars == 0 && imageCount > 0 && clampedMax >= 0.20);
    PdfScanStats {
        nonWhitespaceChars,
        imageCount,
        maxImageCoverage: clampedMax,
        totalImageCoverage: clampedTotal,
        suspectedScan,
    }
}
