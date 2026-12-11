//! 文字底座：系统字体发现与回退、字形整形与轮廓缓存、双向文本与断行排版。
//!
//! 遵循 `docs/codaDocsCoreDesign.md` §8.2–§8.3：
//! - `FontProvider` trait：跨平台系统字体目录扫描（不链接 fontconfig）、mtime 持久化缓存、
//!   文档内嵌字体优先与度量等价别名回退链；
//! - `Shaper` trait：基于 `harfrust` + `skrifa` 的字形整形与轮廓提取，内建有界字形缓存；
//! - `layout`：`unicode-linebreak`（UAX #14）+ `unicode-bidi`（UAX #9）+ 中文避头尾与标点挤压。

pub mod fontProvider;
pub mod layout;
pub mod shaper;

pub use fontProvider::{
    CachedFontEntry, CidCollection, FontDataRef, FontDescriptor, FontProvider, FontStyleKind,
    SystemFontProvider,
};
pub use layout::{
    LayoutLine, LayoutRun, LineBreakOptions, TextDirection, hasStrongNonLatinScript,
    isStrongNonLatinChar, layoutParagraph, pickFontSampleChar,
};
pub use shaper::{FontMetrics, GlyphCacheKey, HarfRustShaper, ShapedGlyph, ShapedRun, Shaper};
