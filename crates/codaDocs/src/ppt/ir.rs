//! 原生 PPT 引擎核心中间表示（SlideIR）与编辑操作契约（`docs/codaDocsPptDesign.md` §2.3、§3）。
//!
//! 遵循：
//! - `CDT-D3`：元素寻址 `ElementKey { shapeId, order }`（`order` 仅在同页 `p:cNvPr/@id` 重复时参与消歧）；
//! - `CDT-D4`：预设几何携带 `preset`、`adjustValues` 及由 Rust 预计算的 SVG 路径供前端矢量交互层使用；
//! - `CDT-D5`：`SmartArt` 与 `PreservedObject` 完整保留原生 XML 与关系，删除需显式 `confirmPreserved: true`。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 默认 16:9 宽屏幻灯片尺寸（13.333 × 7.5 英寸 = 12,192,000 × 6,858,000 EMU）。
pub const defaultSlideWidthEmu: i64 = 12_192_000;
pub const defaultSlideHeightEmu: i64 = 6_858_000;

/// 演示文稿顶层摘要 IR（打开时返回，单页详情按需懒加载，`CDT-D8`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresentationIr {
    pub slideWidthEmu: i64,
    pub slideHeightEmu: i64,
    pub themePalette: ThemePalette,
    pub layouts: Vec<SlideLayoutSummary>,
    pub slides: Vec<SlideSummary>,
    #[serde(default)]
    pub isTemplate: bool,
    #[serde(default)]
    pub isLegacyReadOnly: bool,
    pub format: String,
}

/// 主题色板与字体摘要（供前端属性栏色板与模板选择使用）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemePalette {
    pub name: String,
    pub dk1: String,
    pub lt1: String,
    pub dk2: String,
    pub lt2: String,
    pub accent1: String,
    pub accent2: String,
    pub accent3: String,
    pub accent4: String,
    pub accent5: String,
    pub accent6: String,
    pub hlink: String,
    pub folHlink: String,
    pub majorFontLatin: String,
    pub majorFontEa: String,
    pub minorFontLatin: String,
    pub minorFontEa: String,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self {
            name: "Office".to_owned(),
            dk1: "#14171D".to_owned(),
            lt1: "#FFFFFF".to_owned(),
            dk2: "#334155".to_owned(),
            lt2: "#F1F5F9".to_owned(),
            accent1: "#2563EB".to_owned(),
            accent2: "#0EA5E9".to_owned(),
            accent3: "#10B981".to_owned(),
            accent4: "#F59E0B".to_owned(),
            accent5: "#8B5CF6".to_owned(),
            accent6: "#EC4899".to_owned(),
            hlink: "#2563EB".to_owned(),
            folHlink: "#7C3AED".to_owned(),
            majorFontLatin: "Calibri Light".to_owned(),
            majorFontEa: "PingFang SC".to_owned(),
            minorFontLatin: "Calibri".to_owned(),
            minorFontEa: "PingFang SC".to_owned(),
        }
    }
}

/// 可选幻灯片版式摘要（供新增页面下拉选择）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideLayoutSummary {
    pub id: String,
    pub name: String,
    pub kind: String,
}

/// 单张幻灯片轻量摘要（列表与大纲使用）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideSummary {
    pub slideId: u32,
    pub index: usize,
    pub titlePreview: String,
    pub hasNotes: bool,
    pub layoutName: String,
    #[serde(default)]
    pub hasPreservedAnimations: bool,
    #[serde(default)]
    pub preservedObjectCount: usize,
}

/// 单张幻灯片完整 IR。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideIr {
    pub slideId: u32,
    pub index: usize,
    pub layoutName: String,
    pub background: SlideBackground,
    pub elements: Vec<SlideElement>,
    pub notesText: String,
    #[serde(default)]
    pub hasPreservedAnimations: bool,
    #[serde(default)]
    pub hasDuplicateShapeIds: bool,
}

/// 幻灯片背景（经 Slide → Layout → Master 继承解析后的最终值）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SlideBackground {
    Solid {
        color: String,
        #[serde(default = "defaultAlpha")]
        alpha: f32,
    },
    LinearGradient {
        angleDeg: f32,
        stops: Vec<GradientStopIr>,
    },
    RadialGradient {
        stops: Vec<GradientStopIr>,
    },
    Image {
        assetId: String,
        #[serde(default = "defaultAlpha")]
        alpha: f32,
    },
}

impl Default for SlideBackground {
    fn default() -> Self {
        Self::Solid {
            color: "#FFFFFF".to_owned(),
            alpha: 1.0,
        }
    }
}

fn defaultAlpha() -> f32 {
    1.0
}

fn defaultTrue() -> bool {
    true
}

/// 渐变色标（位置 `0.0..=1.0`，sRGB `#RRGGBB` + 透明度 `0.0..=1.0`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradientStopIr {
    pub position: f32,
    pub color: String,
    #[serde(default = "defaultAlpha")]
    pub alpha: f32,
}

/// 元素稳定寻址键（`CDT-D3`：`order` 在同页 `shapeId` 重复时参与消歧）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElementKey {
    pub shapeId: u32,
    #[serde(default)]
    pub order: u32,
}

/// EMU 坐标与旋转翻转变换。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransformEmu {
    pub x: i64,
    pub y: i64,
    pub cx: i64,
    pub cy: i64,
    #[serde(default)]
    pub rotDeg: f32,
    #[serde(default)]
    pub flipH: bool,
    #[serde(default)]
    pub flipV: bool,
}

impl Default for TransformEmu {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            cx: 2_286_000,
            cy: 914_400,
            rotDeg: 0.0,
            flipH: false,
            flipV: false,
        }
    }
}

/// 组内子坐标系映射（`a:chOff` / `a:chExt`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildTransformSpace {
    pub chX: i64,
    pub chY: i64,
    pub chCx: i64,
    pub chCy: i64,
}

/// 子路径填充明暗模式（对应 ECMA-376 `ST_PathFillMode`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PathFillMode {
    #[default]
    Norm,
    None,
    Lighten,
    LightenLess,
    Darken,
    DarkenLess,
}

/// Rust 端求值完成后的矢量路径（坐标系为 `0..widthPx × 0..heightPx`，即 `viewBox="0 0 w h"`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputedSubPath {
    pub d: String,
    #[serde(default)]
    pub fillMode: PathFillMode,
    #[serde(default = "defaultTrue")]
    pub stroke: bool,
}

/// 文本归一化内切框（`0.0..=1.0`）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedRectBox {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

impl Default for NormalizedRectBox {
    fn default() -> Self {
        Self {
            l: 0.0,
            t: 0.0,
            r: 1.0,
            b: 1.0,
        }
    }
}

/// 形状几何信息（预设名 + 调整值 + Rust 端预计算路径 + 可选自定义几何）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapeGeometry {
    /// ECMA-376 预设几何名（如 `"rect"`, `"roundRect"`, `"rightArrow"`），自定义几何时为 `"custom"`。
    pub preset: String,
    /// 调整参数映射（如 `adj -> 16667`），单位与 ECMA-376 `avLst` 一致。
    #[serde(default)]
    pub adjustValues: BTreeMap<String, i64>,
    /// Rust 端针对当前 `cx/cy` 求值后的矢量路径（以 `viewBoxW × viewBoxH` 像素坐标系表达）。
    #[serde(default)]
    pub paths: Vec<ComputedSubPath>,
    #[serde(default)]
    pub viewBoxW: f32,
    #[serde(default)]
    pub viewBoxH: f32,
    #[serde(default)]
    pub textRect: NormalizedRectBox,
    #[serde(default)]
    pub isCustom: bool,
    /// 自定义几何原始 `<a:custGeom>` XML（不直接下发前端以减小负载）。
    #[serde(skip)]
    pub customGeomXml: Option<String>,
}

impl Default for ShapeGeometry {
    fn default() -> Self {
        Self {
            preset: "rect".to_owned(),
            adjustValues: BTreeMap::new(),
            paths: Vec::new(),
            viewBoxW: 100.0,
            viewBoxH: 100.0,
            textRect: NormalizedRectBox::default(),
            isCustom: false,
            customGeomXml: None,
        }
    }
}

/// 形状或单元格填充样式。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FillStyle {
    None,
    Solid {
        color: String,
        #[serde(default = "defaultAlpha")]
        alpha: f32,
    },
    LinearGradient {
        angleDeg: f32,
        stops: Vec<GradientStopIr>,
    },
    RadialGradient {
        stops: Vec<GradientStopIr>,
    },
    Picture {
        assetId: String,
        #[serde(default = "defaultAlpha")]
        alpha: f32,
    },
}

/// 形状描边样式。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrokeStyle {
    pub color: String,
    #[serde(default = "defaultAlpha")]
    pub alpha: f32,
    pub widthEmu: i64,
    #[serde(default)]
    pub dash: String,
}

/// 文本水平对齐。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// 文本框垂直锚定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextAnchor {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// 文本框自动缩放模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextAutofit {
    #[default]
    None,
    NormAutofit {
        fontScalePct: u32,
    },
    ShapeAutofit,
}

/// 段落项目符号。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BulletStyle {
    None,
    Char {
        ch: String,
        #[serde(default)]
        font: Option<String>,
        #[serde(default)]
        color: Option<String>,
    },
    AutoNum {
        scheme: String,
        #[serde(default = "defaultStartAt")]
        startAt: u32,
    },
}

fn defaultStartAt() -> u32 {
    1
}

/// 文本框内单个文本片段（`a:r`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextRunIr {
    pub text: String,
    #[serde(default)]
    pub fontFamily: Option<String>,
    #[serde(default)]
    pub fontFamilyEa: Option<String>,
    #[serde(default)]
    pub fontSizePt: Option<f32>,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub underline: bool,
    #[serde(default)]
    pub strike: bool,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default = "defaultAlpha")]
    pub alpha: f32,
}

/// 文本框内单个段落（`a:p`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextParagraphIr {
    #[serde(default)]
    pub level: u8,
    #[serde(default)]
    pub align: TextAlign,
    #[serde(default)]
    pub bullet: Option<BulletStyle>,
    #[serde(default)]
    pub spaceBeforePt: f32,
    #[serde(default)]
    pub spaceAfterPt: f32,
    #[serde(default)]
    pub lineSpacingPct: Option<f32>,
    #[serde(default)]
    pub marLEmu: i64,
    #[serde(default)]
    pub indentEmu: i64,
    #[serde(default)]
    pub runs: Vec<TextRunIr>,
}

/// 文本框正文结构（`p:txBody` / `a:txBody`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextBodyIr {
    #[serde(default)]
    pub anchor: TextAnchor,
    #[serde(default)]
    pub autofit: TextAutofit,
    #[serde(default = "defaultInsetH")]
    pub insetLeftEmu: i64,
    #[serde(default = "defaultInsetH")]
    pub insetRightEmu: i64,
    #[serde(default = "defaultInsetV")]
    pub insetTopEmu: i64,
    #[serde(default = "defaultInsetV")]
    pub insetBottomEmu: i64,
    #[serde(default = "defaultTrue")]
    pub wrap: bool,
    #[serde(default)]
    pub paragraphs: Vec<TextParagraphIr>,
}

fn defaultInsetH() -> i64 {
    91_440
}

fn defaultInsetV() -> i64 {
    45_720
}

impl Default for TextBodyIr {
    fn default() -> Self {
        Self {
            anchor: TextAnchor::Top,
            autofit: TextAutofit::None,
            insetLeftEmu: defaultInsetH(),
            insetRightEmu: defaultInsetH(),
            insetTopEmu: defaultInsetV(),
            insetBottomEmu: defaultInsetV(),
            wrap: true,
            paragraphs: Vec::new(),
        }
    }
}

impl TextBodyIr {
    pub fn plainText(&self) -> String {
        let mut lines = Vec::with_capacity(self.paragraphs.len());
        for p in &self.paragraphs {
            let mut s = String::new();
            for r in &p.runs {
                s.push_str(&r.text);
            }
            lines.push(s);
        }
        lines.join("\n")
    }

    pub fn fromPlainText(text: &str, fontSizePt: f32, color: &str, bold: bool) -> Self {
        let paragraphs = text
            .split('\n')
            .map(|line| TextParagraphIr {
                level: 0,
                align: TextAlign::Left,
                bullet: None,
                spaceBeforePt: 0.0,
                spaceAfterPt: 4.0,
                lineSpacingPct: None,
                marLEmu: 0,
                indentEmu: 0,
                runs: vec![TextRunIr {
                    text: line.to_owned(),
                    fontFamily: None,
                    fontFamilyEa: None,
                    fontSizePt: Some(fontSizePt),
                    bold,
                    italic: false,
                    underline: false,
                    strike: false,
                    color: Some(color.to_owned()),
                    alpha: 1.0,
                }],
            })
            .collect();
        Self {
            paragraphs,
            ..Default::default()
        }
    }
}

/// 图片裁剪比例（`0.0..=1.0`，对应 DrawingML `a:srcRect` `1/100000` 单位）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CropRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// PPT 表格单元格。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PptTableCell {
    pub textBody: TextBodyIr,
    #[serde(default)]
    pub fill: Option<FillStyle>,
    #[serde(default = "defaultSpan")]
    pub gridSpan: u32,
    #[serde(default = "defaultSpan")]
    pub rowSpan: u32,
    #[serde(default)]
    pub hMerge: bool,
    #[serde(default)]
    pub vMerge: bool,
    #[serde(default)]
    pub borderColor: Option<String>,
}

fn defaultSpan() -> u32 {
    1
}

/// PPT 表格行。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PptTableRow {
    pub heightEmu: i64,
    pub cells: Vec<PptTableCell>,
}

/// 占位符绑定元信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceholderRef {
    pub phType: Option<String>,
    pub phIdx: Option<u32>,
}

/// 幻灯片内单个按 Z 序排列的图形元素（`docs/codaDocsPptDesign.md` §2.3）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SlideElement {
    Shape {
        key: ElementKey,
        #[serde(default)]
        name: String,
        #[serde(default)]
        placeholder: Option<PlaceholderRef>,
        transform: TransformEmu,
        geometry: Box<ShapeGeometry>,
        #[serde(default)]
        fill: Option<FillStyle>,
        #[serde(default)]
        stroke: Option<StrokeStyle>,
        #[serde(default)]
        textBody: Option<Box<TextBodyIr>>,
        #[serde(default)]
        isTextBox: bool,
    },
    Image {
        key: ElementKey,
        #[serde(default)]
        name: String,
        transform: TransformEmu,
        assetId: String,
        #[serde(default)]
        cropRect: Option<CropRect>,
        #[serde(default)]
        alt: String,
    },
    Table {
        key: ElementKey,
        #[serde(default)]
        name: String,
        transform: TransformEmu,
        colWidthsEmu: Vec<i64>,
        rows: Vec<PptTableRow>,
    },
    Group {
        key: ElementKey,
        #[serde(default)]
        name: String,
        transform: TransformEmu,
        childSpace: ChildTransformSpace,
        children: Vec<SlideElement>,
    },
    SmartArt {
        key: ElementKey,
        #[serde(default)]
        name: String,
        transform: TransformEmu,
        #[serde(default)]
        drawing: Option<Vec<SlideElement>>,
    },
    /// 图表、OLE、3D、音视频等：写回时整段 XML 与关系原样保留。
    PreservedObject {
        key: ElementKey,
        #[serde(default)]
        name: String,
        transform: TransformEmu,
        kindLabel: String,
        #[serde(default)]
        fallbackAssetId: Option<String>,
    },
}

impl SlideElement {
    pub fn key(&self) -> ElementKey {
        match self {
            Self::Shape { key, .. }
            | Self::Image { key, .. }
            | Self::Table { key, .. }
            | Self::Group { key, .. }
            | Self::SmartArt { key, .. }
            | Self::PreservedObject { key, .. } => *key,
        }
    }

    pub fn transform(&self) -> TransformEmu {
        match self {
            Self::Shape { transform, .. }
            | Self::Image { transform, .. }
            | Self::Table { transform, .. }
            | Self::Group { transform, .. }
            | Self::SmartArt { transform, .. }
            | Self::PreservedObject { transform, .. } => *transform,
        }
    }

    pub fn isProtectedNative(&self) -> bool {
        match self {
            Self::SmartArt { .. } | Self::PreservedObject { .. } => true,
            Self::Group { children, .. } => children.iter().any(Self::isProtectedNative),
            _ => false,
        }
    }
}

/// 新增元素载荷（供 `ppt.addElement` 使用）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AddSlideElementSpec {
    TextBox {
        transform: TransformEmu,
        textBody: TextBodyIr,
        #[serde(default)]
        fill: Option<FillStyle>,
        #[serde(default)]
        stroke: Option<StrokeStyle>,
    },
    Shape {
        transform: TransformEmu,
        preset: String,
        #[serde(default)]
        adjustValues: BTreeMap<String, i64>,
        #[serde(default)]
        fill: Option<FillStyle>,
        #[serde(default)]
        stroke: Option<StrokeStyle>,
        #[serde(default)]
        textBody: Option<TextBodyIr>,
    },
    Image {
        transform: TransformEmu,
        #[serde(default)]
        assetBytesBase64: Option<String>,
        #[serde(default)]
        mimeType: Option<String>,
        #[serde(default)]
        alt: String,
    },
    Table {
        transform: TransformEmu,
        rows: usize,
        cols: usize,
        #[serde(default)]
        headers: Vec<String>,
        #[serde(default)]
        data: Vec<Vec<String>>,
    },
}

/// 幻灯片全文搜索命中项。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PptSearchHit {
    pub slideId: u32,
    pub slideIndex: usize,
    pub source: String,
    #[serde(default)]
    pub key: Option<ElementKey>,
    pub snippet: String,
    pub matchText: String,
}
