//! OOXML 公共核心：OPC 关系与内容类型、XML 安全扫描、字节区间局部写回、文档属性与主题单位换算。

pub mod docProps;
pub mod opc;
pub mod theme;
pub mod xmlPatch;

pub use docProps::{
    DocProps, DocPropsPatch, applyDocPropsPatchToPlan, patchCorePropsXml, readDocProps,
};
pub use opc::{
    ContentTypes, Relationship, Relationships, maxXmlAttributes, maxXmlDepth, relsPathForPart,
    resolveOpcTarget, validateSafeXml,
};
pub use theme::{
    ColorTransform, Rgba, Theme, ThemeColorScheme, ThemeFontScheme, emuPerInch, emuPerPt, emuToPt,
    emuToPx, parseThemeXml, ptToEmu, ptToPx, ptToTwip, twipPerPt, twipToPt,
};
pub use xmlPatch::{
    BlockSpan, ByteReplacement, CrossBlockConflict, CrossBlockMarker, applyBytePatches,
    checkSafeBlockDeletion, escapeXmlAttr, escapeXmlText, mergeAttributesThreeWay,
    scanChildBlockSpans,
};
