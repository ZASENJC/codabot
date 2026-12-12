//! PDF D4 编辑操作模型、页面操作（旋转/重排/删除/水印/书签/元数据）与公共几何/文字轮廓辅助（`docs/codaDocsPdfDesign.md` §4.2）。
//!
//! 明确边界：
//! - 水印、矩形与各类批注均为视觉叠加层，**不是脱敏（Redaction）**，不会删除底层文字或图像；
//! - 所有文字外观流与水印通过 `codaDocs::text` 整形与 `skrifa` 轮廓转为矢量路径，保证中英文在各类 PDF 阅读器中零缺字一致显示。

use crate::{
    error::DocError,
    pdf::{
        outline::PdfOutlineNode,
        signature::PdfEditImpact,
        textLayer::NormalizedRect,
    },
    text::{
        FontDescriptor, FontStyleKind, HarfRustShaper, LineBreakOptions, Shaper,
        SystemFontProvider, layoutParagraph, pickFontSampleChar,
    },
};
use base64::{Engine, engine::general_purpose::STANDARD as base64Standard};
use flate2::{Compression, write::ZlibEncoder};
use kurbo::PathEl;
use lopdf::{Dictionary, IncrementalDocument, Object, ObjectId, Stream, StringFormat};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Write;

pub const maxPdfStampImageBytes: usize = 16 * 1024 * 1024;
pub const maxPdfStampImageDim: u32 = 4096;
const maxPdfStampImagePixels: u64 = 16_777_216;
const maxPdfImageDecodeAllocBytes: u64 = 128 * 1024 * 1024;
const maxPdfOutlineTextChars: usize = 4096;
const maxPdfWatermarkTextChars: usize = 256;
const maxPdfOutlineTotalNodes: usize = 4096;

/// PDF 标准批注子类型（对应 `docs/codaDocsPdfDesign.md` §4.2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PdfAnnotKind {
    Highlight,
    Underline,
    Strikeout,
    Ink,
    FreeText,
    Rect,
    Ellipse,
    Line,
    Stamp,
    Note,
}

impl PdfAnnotKind {
    pub fn pdfSubtype(self) -> &'static [u8] {
        match self {
            Self::Highlight => b"Highlight",
            Self::Underline => b"Underline",
            Self::Strikeout => b"StrikeOut",
            Self::Ink => b"Ink",
            Self::FreeText => b"FreeText",
            Self::Rect => b"Square",
            Self::Ellipse => b"Circle",
            Self::Line => b"Line",
            Self::Stamp => b"Stamp",
            Self::Note => b"Text",
        }
    }
}

/// 表单填写单项。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfFormFillItem {
    pub fieldId: String,
    pub value: Value,
}

/// 删除页面写回模式（`CDP-D5`：默认 `Rewrite` 整份重写彻底清除页面内容；`Fast` 仅增量逻辑移除）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PdfPageDeleteMode {
    #[default]
    Rewrite,
    Fast,
}

/// 批注修改补丁。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfAnnotPatch {
    pub rect: Option<NormalizedRect>,
    pub color: Option<[f32; 3]>,
    pub opacity: Option<f32>,
    pub content: Option<String>,
    pub author: Option<String>,
    pub fontSizePt: Option<f32>,
    pub borderWidth: Option<f32>,
}

/// 统一 PDF 编辑操作枚举（与 `POST /api/docs/patch` 及 Agent `docEdit` 的 `pdf.*` 同构）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum PdfOp {
    #[serde(rename = "pdf.annotAdd")]
    AnnotAdd {
        page: u32,
        kind: PdfAnnotKind,
        #[serde(default)]
        rect: Option<NormalizedRect>,
        #[serde(default)]
        quads: Vec<NormalizedRect>,
        #[serde(default)]
        points: Vec<Vec<[f32; 2]>>,
        #[serde(default)]
        color: Option<[f32; 3]>,
        #[serde(default)]
        opacity: Option<f32>,
        #[serde(default)]
        content: Option<String>,
        #[serde(default)]
        author: Option<String>,
        #[serde(default)]
        fontSizePt: Option<f32>,
        #[serde(default)]
        borderWidth: Option<f32>,
        /// 图片印章 Base64 数据（PNG/JPEG，支持带 `data:image/...;base64,` 前缀）。
        #[serde(default)]
        imageBase64: Option<String>,
    },
    #[serde(rename = "pdf.annotUpdate")]
    AnnotUpdate {
        page: u32,
        annotId: String,
        patch: PdfAnnotPatch,
    },
    #[serde(rename = "pdf.annotDelete")]
    AnnotDelete { page: u32, annotId: String },
    #[serde(rename = "pdf.formFill")]
    FormFill {
        fields: Vec<PdfFormFillItem>,
        #[serde(default)]
        flatten: bool,
    },
    #[serde(rename = "pdf.pageRotate")]
    PageRotate {
        pages: Vec<u32>,
        deltaDegrees: i32,
    },
    #[serde(rename = "pdf.pageReorder")]
    PageReorder { newOrder: Vec<u32> },
    #[serde(rename = "pdf.pageDelete")]
    PageDelete {
        pages: Vec<u32>,
        #[serde(default)]
        mode: PdfPageDeleteMode,
    },
    #[serde(rename = "pdf.watermark")]
    Watermark {
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        imageBase64: Option<String>,
        #[serde(default)]
        opacity: Option<f32>,
        #[serde(default)]
        angle: Option<f32>,
        #[serde(default)]
        fontSizePt: Option<f32>,
        #[serde(default)]
        color: Option<[f32; 3]>,
        /// 目标页码列表（1-based）；为空时作用于全部页面。
        #[serde(default)]
        pages: Vec<u32>,
    },
    #[serde(rename = "pdf.outlineUpdate")]
    OutlineUpdate { items: Vec<PdfOutlineNode> },
    #[serde(rename = "pdf.metaUpdate")]
    MetaUpdate {
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        author: Option<String>,
        #[serde(default)]
        subject: Option<String>,
        #[serde(default)]
        keywords: Option<String>,
        #[serde(default)]
        creator: Option<String>,
    },
}

impl PdfOp {
    /// 解析 `CommittedOp::Custom(Value)` 或 `SetDocProps` 为强类型 `PdfOp`。
    pub fn fromJsonValue(val: &Value) -> Result<Self, DocError> {
        serde_json::from_value::<Self>(val.clone())
            .map_err(|e| DocError::bad(format!("PDF 编辑操作参数无效：{e}")))
    }

    /// 返回该操作对数字签名 DocMDP 的影响级别。
    pub fn signatureImpact(&self) -> PdfEditImpact {
        match self {
            Self::FormFill { flatten: false, .. } => PdfEditImpact::FormFillOnly,
            Self::AnnotAdd { .. } | Self::AnnotUpdate { .. } | Self::AnnotDelete { .. } => {
                PdfEditImpact::AnnotAndForm
            }
            Self::FormFill { flatten: true, .. }
            | Self::PageRotate { .. }
            | Self::PageReorder { .. }
            | Self::PageDelete { .. }
            | Self::Watermark { .. }
            | Self::OutlineUpdate { .. }
            | Self::MetaUpdate { .. } => PdfEditImpact::StructuralOrContent,
        }
    }

    pub fn requiresFullRewrite(&self) -> bool {
        matches!(
            self,
            Self::PageDelete {
                mode: PdfPageDeleteMode::Rewrite,
                ..
            }
        )
    }

    pub fn isFastPageDelete(&self) -> bool {
        matches!(
            self,
            Self::PageDelete {
                mode: PdfPageDeleteMode::Fast,
                ..
            }
        )
    }
}

/// 单页有效区域与旋转角（用于归一化 0..1 坐标与 PDF 用户空间互转）。
#[derive(Debug, Clone, Copy)]
pub struct PdfPageGeometry {
    pub boxRect: [f32; 4], // [x0, y0, x1, y1]
    pub rotation: i32,     // 0 | 90 | 180 | 270
}

impl PdfPageGeometry {
    pub fn width(self) -> f32 {
        (self.boxRect[2] - self.boxRect[0]).abs().max(1.0)
    }

    pub fn height(self) -> f32 {
        (self.boxRect[3] - self.boxRect[1]).abs().max(1.0)
    }

    /// 归一化视口坐标 `(nx, ny)`（0..1，左上角原点，已含页面旋转）转 PDF 用户空间 `(px, py)`。
    pub fn normalizedPointToPdf(self, nx: f32, ny: f32) -> (f32, f32) {
        let nx = nx.clamp(0.0, 1.0);
        let ny = ny.clamp(0.0, 1.0);
        let [bx0, by0, bx1, by1] = self.boxRect;
        let bw = bx1 - bx0;
        let bh = by1 - by0;
        match self.rotation.rem_euclid(360) {
            90 => (bx0 + ny * bw, by0 + nx * bh),
            180 => (bx1 - nx * bw, by0 + ny * bh),
            270 => (bx1 - ny * bw, by1 - nx * bh),
            _ => (bx0 + nx * bw, by1 - ny * bh),
        }
    }

    /// 归一化视口矩形转 PDF `[x0, y0, x1, y1]`（规范化确保 `x0 <= x1 && y0 <= y1`）。
    pub fn normalizedRectToPdf(self, r: &NormalizedRect) -> [f32; 4] {
        let (ax, ay) = self.normalizedPointToPdf(r.x, r.y);
        let (bx, by) = self.normalizedPointToPdf(r.x + r.w, r.y + r.h);
        [ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)]
    }

    /// 归一化矩形转 PDF QuadPoints 8 浮点数（按 PDF 规范顺序：左上、右上、左下、右下）。
    pub fn normalizedRectToQuadPoints(self, r: &NormalizedRect) -> [f32; 8] {
        let (tlx, tly) = self.normalizedPointToPdf(r.x, r.y);
        let (trx, try_) = self.normalizedPointToPdf(r.x + r.w, r.y);
        let (blx, bly) = self.normalizedPointToPdf(r.x, r.y + r.h);
        let (brx, bry) = self.normalizedPointToPdf(r.x + r.w, r.y + r.h);
        [tlx, tly, trx, try_, blx, bly, brx, bry]
    }
}

/// 从增量文档（优先查 `new_document`，回退查 `prev_documents`）读取对象引用。
pub fn getLatestObject(inc: &IncrementalDocument, id: ObjectId) -> Option<&Object> {
    inc.new_document
        .objects
        .get(&id)
        .or_else(|| inc.get_prev_documents().objects.get(&id))
}

/// 沿 `/Parent` 链继承查询页面属性（如 `/MediaBox`、`/CropBox`、`/Rotate`）。
pub fn resolveInheritedPageGeometry(
    inc: &IncrementalDocument,
    pageId: ObjectId,
) -> PdfPageGeometry {
    let mut cropBox: Option<[f32; 4]> = None;
    let mut mediaBox: Option<[f32; 4]> = None;
    let mut rotation: Option<i32> = None;

    let mut current = Some(pageId);
    let mut guard = 0usize;
    while let Some(id) = current
        && guard < 64
    {
        guard += 1;
        let Some(dict) = getLatestObject(inc, id).and_then(|o| o.as_dict().ok()) else {
            break;
        };
        if cropBox.is_none()
            && let Some(arr) = dict.get(b"CropBox").ok().and_then(|o| resolveArray(inc, o))
        {
            cropBox = parseRect4(arr);
        }
        if mediaBox.is_none()
            && let Some(arr) = dict.get(b"MediaBox").ok().and_then(|o| resolveArray(inc, o))
        {
            mediaBox = parseRect4(arr);
        }
        if rotation.is_none()
            && let Some(r) = dict.get(b"Rotate").ok().and_then(|o| resolveInt(inc, o))
        {
            rotation = Some(r as i32);
        }
        if (cropBox.is_some() || mediaBox.is_some()) && rotation.is_some() {
            break;
        }
        current = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }

    let boxRect = cropBox
        .or(mediaBox)
        .unwrap_or([0.0, 0.0, 595.28, 841.89]);
    let normBox = [
        boxRect[0].min(boxRect[2]),
        boxRect[1].min(boxRect[3]),
        boxRect[0].max(boxRect[2]),
        boxRect[1].max(boxRect[3]),
    ];
    PdfPageGeometry {
        boxRect: normBox,
        rotation: rotation.unwrap_or(0).rem_euclid(360),
    }
}

fn resolveArray<'a>(inc: &'a IncrementalDocument, obj: &'a Object) -> Option<&'a [Object]> {
    match obj {
        Object::Array(a) => Some(a.as_slice()),
        Object::Reference(id) => getLatestObject(inc, *id)?
            .as_array()
            .ok()
            .map(Vec::as_slice),
        _ => None,
    }
}

fn resolveInt(inc: &IncrementalDocument, obj: &Object) -> Option<i64> {
    match obj {
        Object::Integer(i) => Some(*i),
        Object::Real(f) => Some(*f as i64),
        Object::Reference(id) => match getLatestObject(inc, *id) {
            Some(Object::Integer(i)) => Some(*i),
            Some(Object::Real(f)) => Some(*f as i64),
            _ => None,
        },
        _ => None,
    }
}

pub fn parseRect4(arr: &[Object]) -> Option<[f32; 4]> {
    if arr.len() < 4 {
        return None;
    }
    let toF = |o: &Object| match o {
        Object::Real(f) => Some(*f),
        Object::Integer(i) => Some(*i as f32),
        _ => None,
    };
    Some([toF(&arr[0])?, toF(&arr[1])?, toF(&arr[2])?, toF(&arr[3])?])
}

/// 获取当前增量文档中的有序页面列表（遍历最新 `/Root /Pages` 页树，反映重排与删除）。
pub fn collectCurrentPageIds(inc: &IncrementalDocument) -> Result<Vec<ObjectId>, DocError> {
    let rootId = inc
        .new_document
        .trailer
        .get(b"Root")
        .or_else(|_| inc.get_prev_documents().trailer.get(b"Root"))
        .and_then(Object::as_reference)
        .map_err(|_| DocError::new(400, "MALFORMED", "PDF 缺少 Catalog 根对象"))?;
    let pagesId = getLatestObject(inc, rootId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"Pages").ok())
        .and_then(|o| o.as_reference().ok())
        .ok_or_else(|| DocError::new(400, "MALFORMED", "PDF 缺少 /Pages 页树根对象"))?;

    let mut out = Vec::new();
    let mut visited = std::collections::HashSet::new();
    walkPagesTree(inc, pagesId, 0, &mut visited, &mut out)?;
    Ok(out)
}

fn walkPagesTree(
    inc: &IncrementalDocument,
    nodeId: ObjectId,
    depth: usize,
    visited: &mut std::collections::HashSet<ObjectId>,
    out: &mut Vec<ObjectId>,
) -> Result<(), DocError> {
    if depth >= 64 || !visited.insert(nodeId) {
        return Err(DocError::new(
            400,
            "MALFORMED",
            "PDF 页树存在非法循环引用或超过最大深度限制",
        ));
    }
    if out.len() >= 100_000 {
        return Err(DocError::new(400, "RESOURCE_LIMIT", "PDF 页数超过安全上限"));
    }
    let Some(dict) = getLatestObject(inc, nodeId).and_then(|o| o.as_dict().ok()) else {
        return Ok(());
    };
    let nodeType = dict
        .get(b"Type")
        .ok()
        .and_then(|o| o.as_name().ok())
        .unwrap_or(b"");
    if nodeType == b"Page" {
        out.push(nodeId);
        return Ok(());
    }
    if let Ok(kidsObj) = dict.get(b"Kids")
        && let Some(kids) = resolveArray(inc, kidsObj)
    {
        for kid in kids {
            if let Ok(kidId) = kid.as_reference() {
                walkPagesTree(inc, kidId, depth + 1, visited, out)?;
            }
        }
    }
    Ok(())
}

/// 将字符串编码为 PDF 文本字符串（非 ASCII 自动采用 UTF-16BE + BOM `\xFE\xFF`）。
pub fn encodePdfTextObject(text: &str) -> Object {
    if text.is_ascii() {
        Object::String(text.as_bytes().to_vec(), StringFormat::Literal)
    } else {
        let mut bytes = Vec::with_capacity(2 + text.len() * 2);
        bytes.push(0xFE);
        bytes.push(0xFF);
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        Object::String(bytes, StringFormat::Hexadecimal)
    }
}

/// 用 FlateDecode 压缩流字节并构造 `lopdf::Stream`。
pub fn makeCompressedStream(mut dict: Dictionary, raw: &[u8]) -> Stream {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    if encoder.write_all(raw).is_ok()
        && let Ok(compressed) = encoder.finish()
        && compressed.len() < raw.len()
    {
        dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        return Stream::new(dict, compressed);
    }
    Stream::new(dict, raw.to_vec())
}

/// 使用 `codaDocs::text` 排版并将 Unicode/中文文本转为 PDF 矢量轮廓填充操作符（`m`/`l`/`c`/`h`/`f`）。
///
/// 坐标原点为 `(originX, topY)`（PDF Y-up 坐标，`topY` 为文本框顶边），按 `maxWidth` 自动折行。
/// 返回 `(PDF 操作符字节, 实际排版高度)`。
#[allow(clippy::too_many_arguments)]
pub fn renderUnicodeTextToPdfOps(
    text: &str,
    originX: f32,
    topY: f32,
    maxWidth: f32,
    fontSizePt: f32,
    color: [f32; 3],
    centerInWidth: Option<f32>,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) -> (Vec<u8>, f32) {
    let mut ops = String::new();
    let normalized = text.replace("\r\n", "\n");
    let trimmed: String = normalized.chars().take(maxPdfOutlineTextChars).collect();
    if trimmed.is_empty() {
        return (Vec::new(), 0.0);
    }
    let size = if fontSizePt.is_finite() {
        fontSizePt.clamp(4.0, 240.0)
    } else {
        12.0
    };
    let lineHeight = size * 1.32;
    let desc = FontDescriptor {
        family: String::new(),
        weight: 400,
        style: FontStyleKind::Normal,
        sampleChar: pickFontSampleChar(&trimmed),
    };
    let lbOpts = LineBreakOptions {
        maxWidth: maxWidth.max(size),
        fontSize: size,
        lineHeight,
        ..Default::default()
    };

    ops.push_str(&format!(
        "q {:.4} {:.4} {:.4} rg\n",
        color[0].clamp(0.0, 1.0),
        color[1].clamp(0.0, 1.0),
        color[2].clamp(0.0, 1.0)
    ));

    let mut yDrop = 0.0f32;
    for rawLine in trimmed.split('\n') {
        if rawLine.is_empty() {
            yDrop += lineHeight;
            continue;
        }
        let lines = layoutParagraph(rawLine, &desc, fontProvider, shaper, &lbOpts);
        if lines.is_empty() {
            yDrop += lineHeight;
            continue;
        }
        for line in &lines {
            let baselineY = topY - yDrop - line.ascent.max(size * 0.8);
            let lineStartX = if let Some(boxW) = centerInWidth {
                originX + ((boxW - line.width) * 0.5).max(0.0)
            } else {
                originX
            };
            for run in &line.runs {
                let mut gx = lineStartX + run.xOffset;
                for glyph in &run.shaped.glyphs {
                    if let Some(bez) = shaper.glyphOutline(
                        &run.shaped.font,
                        glyph.glyphId,
                        run.shaped.fontSize,
                        0.0,
                    ) {
                        let baseX = (gx + glyph.xOffset) as f64;
                        let baseY = (baselineY + glyph.yOffset) as f64;
                        emitBezPathToPdfOps(&bez, baseX, baseY, &mut ops);
                    }
                    gx += glyph.xAdvance;
                }
            }
            yDrop += line.height.max(lineHeight);
        }
    }
    ops.push_str("Q\n");
    (ops.into_bytes(), yDrop)
}

fn emitBezPathToPdfOps(bez: &kurbo::BezPath, baseX: f64, baseY: f64, out: &mut String) {
    let mut hasOps = false;
    let mut cur = (0.0f64, 0.0f64);
    for el in bez.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                // KurboPen 存的是屏幕 Y-down（-y），转回 PDF Y-up 需再取反：baseY - p.y
                let x = baseX + p.x;
                let y = baseY - p.y;
                out.push_str(&format!("{x:.2} {y:.2} m "));
                cur = (x, y);
                hasOps = true;
            }
            PathEl::LineTo(p) => {
                let x = baseX + p.x;
                let y = baseY - p.y;
                out.push_str(&format!("{x:.2} {y:.2} l "));
                cur = (x, y);
                hasOps = true;
            }
            PathEl::QuadTo(q1, q2) => {
                let q1x = baseX + q1.x;
                let q1y = baseY - q1.y;
                let q2x = baseX + q2.x;
                let q2y = baseY - q2.y;
                // 二次 Bezier 精确升阶为三次 Bezier
                let c1x = cur.0 + (2.0 / 3.0) * (q1x - cur.0);
                let c1y = cur.1 + (2.0 / 3.0) * (q1y - cur.1);
                let c2x = q2x + (2.0 / 3.0) * (q1x - q2x);
                let c2y = q2y + (2.0 / 3.0) * (q1y - q2y);
                out.push_str(&format!(
                    "{c1x:.2} {c1y:.2} {c2x:.2} {c2y:.2} {q2x:.2} {q2y:.2} c "
                ));
                cur = (q2x, q2y);
                hasOps = true;
            }
            PathEl::CurveTo(p1, p2, p3) => {
                let x1 = baseX + p1.x;
                let y1 = baseY - p1.y;
                let x2 = baseX + p2.x;
                let y2 = baseY - p2.y;
                let x3 = baseX + p3.x;
                let y3 = baseY - p3.y;
                out.push_str(&format!("{x1:.2} {y1:.2} {x2:.2} {y2:.2} {x3:.2} {y3:.2} c "));
                cur = (x3, y3);
                hasOps = true;
            }
            PathEl::ClosePath => {
                out.push_str("h ");
            }
        }
    }
    if hasOps {
        out.push_str("f\n");
    }
}

/// 解码 Base64 PNG/JPEG 图像并构造 PDF RGB Image XObject（含可选 SMask 透明通道）。
pub fn decodeImageToPdfXObject(
    inc: &mut IncrementalDocument,
    rawBase64: &str,
) -> Result<(ObjectId, u32, u32), DocError> {
    let clean = rawBase64
        .trim()
        .split_once(";base64,")
        .map(|(_, b64)| b64)
        .unwrap_or(rawBase64.trim());
    if clean.len() > (maxPdfStampImageBytes * 4 / 3) + 64 {
        return Err(DocError::tooLarge("图片体积超过 16 MiB 上限"));
    }
    let decoded = base64Standard
        .decode(clean)
        .map_err(|_| DocError::bad("图片 Base64 编码无效"))?;
    if decoded.is_empty() || decoded.len() > maxPdfStampImageBytes {
        return Err(DocError::tooLarge("图片体积超过 16 MiB 上限"));
    }
    // 明确拒绝 SVG / HTML
    let head = decoded.iter().take(64).copied().collect::<Vec<u8>>();
    let headLower = String::from_utf8_lossy(&head).to_ascii_lowercase();
    if headLower.contains("<svg") || headLower.contains("<html") || headLower.contains("<!doctype") {
        return Err(DocError::forbidden("不允许在 PDF 印章或水印中嵌入 SVG/HTML"));
    }

    // 先按文件头探测格式并只读尺寸（绝不在检查 4096×4096 前解码像素缓冲，防止解压炸弹 OOM）
    let guessed = image::ImageReader::new(std::io::Cursor::new(&decoded))
        .with_guessed_format()
        .map_err(|_| DocError::bad("无法识别图片格式（仅支持 PNG / JPEG）"))?;
    let fmt = match guessed.format() {
        Some(f @ (image::ImageFormat::Png | image::ImageFormat::Jpeg)) => f,
        _ => return Err(DocError::bad("仅支持 PNG 或 JPEG 格式图片")),
    };
    let (width, height) = image::ImageReader::with_format(std::io::Cursor::new(&decoded), fmt)
        .into_dimensions()
        .map_err(|_| DocError::bad("无法读取图片尺寸（仅支持 PNG / JPEG）"))?;
    if width == 0
        || height == 0
        || width > maxPdfStampImageDim
        || height > maxPdfStampImageDim
        || u64::from(width).saturating_mul(u64::from(height)) > maxPdfStampImagePixels
    {
        return Err(DocError::bad("图片尺寸超出限制（最大 4096×4096）"));
    }

    let mut decodeReader = image::ImageReader::with_format(std::io::Cursor::new(&decoded), fmt);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(maxPdfStampImageDim);
    limits.max_image_height = Some(maxPdfStampImageDim);
    limits.max_alloc = Some(maxPdfImageDecodeAllocBytes);
    decodeReader.limits(limits);
    let dynImg = decodeReader
        .decode()
        .map_err(|_| DocError::bad("无法解码图片（仅支持 PNG / JPEG 且需满足解码内存限制）"))?;

    let rgba = dynImg.to_rgba8();
    let pixelCount = (width as usize).saturating_mul(height as usize);
    let mut rgbBytes = Vec::with_capacity(pixelCount * 3);
    let mut alphaBytes = Vec::with_capacity(pixelCount);
    let mut hasAlpha = false;
    for px in rgba.pixels() {
        rgbBytes.push(px[0]);
        rgbBytes.push(px[1]);
        rgbBytes.push(px[2]);
        alphaBytes.push(px[3]);
        if px[3] < 255 {
            hasAlpha = true;
        }
    }

    let smaskId = if hasAlpha {
        let mut smDict = Dictionary::new();
        smDict.set("Type", Object::Name(b"XObject".to_vec()));
        smDict.set("Subtype", Object::Name(b"Image".to_vec()));
        smDict.set("Width", Object::Integer(i64::from(width)));
        smDict.set("Height", Object::Integer(i64::from(height)));
        smDict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
        smDict.set("BitsPerComponent", Object::Integer(8));
        let smStream = makeCompressedStream(smDict, &alphaBytes);
        Some(inc.new_document.add_object(Object::Stream(smStream)))
    } else {
        None
    };

    let mut imgDict = Dictionary::new();
    imgDict.set("Type", Object::Name(b"XObject".to_vec()));
    imgDict.set("Subtype", Object::Name(b"Image".to_vec()));
    imgDict.set("Width", Object::Integer(i64::from(width)));
    imgDict.set("Height", Object::Integer(i64::from(height)));
    imgDict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    imgDict.set("BitsPerComponent", Object::Integer(8));
    if let Some(sid) = smaskId {
        imgDict.set("SMask", Object::Reference(sid));
    }
    let imgStream = makeCompressedStream(imgDict, &rgbBytes);
    let imgId = inc.new_document.add_object(Object::Stream(imgStream));
    Ok((imgId, width, height))
}

/// 增量执行页面旋转（`deltaDegrees` 须为 90 的倍数）。
pub fn applyPageRotateIncremental(
    inc: &mut IncrementalDocument,
    pages: &[u32],
    deltaDegrees: i32,
) -> Result<Vec<String>, DocError> {
    if deltaDegrees % 90 != 0 {
        return Err(DocError::bad("页面旋转角度必须为 90 的整数倍"));
    }
    let pageIds = collectCurrentPageIds(inc)?;
    if pageIds.is_empty() {
        return Err(DocError::bad("PDF 不包含可旋转的页面"));
    }
    let mut affected = Vec::new();
    let targets: Vec<u32> = if pages.is_empty() {
        (1..=pageIds.len() as u32).collect()
    } else {
        pages.to_vec()
    };
    for pNum in targets {
        if pNum == 0 || (pNum as usize) > pageIds.len() {
            return Err(DocError::bad(format!("无效页码：{pNum}")));
        }
        let pageId = pageIds[(pNum - 1) as usize];
        let geom = resolveInheritedPageGeometry(inc, pageId);
        let nextRot = (geom.rotation + deltaDegrees).rem_euclid(360);
        inc.opt_clone_object_to_new_document(pageId)
            .map_err(|_| DocError::bad("克隆 PDF 页面对象失败"))?;
        let pageDict = inc
            .new_document
            .get_object_mut(pageId)
            .and_then(Object::as_dict_mut)
            .map_err(|_| DocError::bad("PDF 页面对象格式无效"))?;
        pageDict.set("Rotate", Object::Integer(i64::from(nextRot)));
        affected.push(format!("page:{pNum}"));
    }
    Ok(affected)
}

/// 增量执行页面重排（`newOrder` 为 1..=N 的全排列，扁平化重写根 `/Pages` `/Kids` 与各页 `/Parent`）。
pub fn applyPageReorderIncremental(
    inc: &mut IncrementalDocument,
    newOrder: &[u32],
) -> Result<Vec<String>, DocError> {
    let pageIds = collectCurrentPageIds(inc)?;
    let count = pageIds.len();
    if newOrder.len() != count {
        return Err(DocError::bad(format!(
            "重排页序长度（{}）与文档总页数（{}）不一致",
            newOrder.len(),
            count
        )));
    }
    let mut seen = vec![false; count];
    let mut reordered = Vec::with_capacity(count);
    for &p in newOrder {
        if p == 0 || (p as usize) > count {
            return Err(DocError::bad(format!("重排页序包含越界页码：{p}")));
        }
        let idx = (p - 1) as usize;
        if seen[idx] {
            return Err(DocError::bad(format!("重排页序包含重复页码：{p}")));
        }
        seen[idx] = true;
        reordered.push(pageIds[idx]);
    }
    rewriteRootPagesKids(inc, &reordered)?;
    Ok(vec!["pages:reordered".to_owned()])
}

/// 增量执行快速逻辑删除（`mode: "fast"`）；`mode: "rewrite"` 的物理清除由 `rewrite.rs` 在保存阶段执行，
/// 但在内存会话中同步更新页树，确保前端实时预览与后续操作立即看到删除后的页面序列。
pub fn applyPageDeleteLogical(
    inc: &mut IncrementalDocument,
    pagesToDelete: &[u32],
) -> Result<Vec<String>, DocError> {
    let pageIds = collectCurrentPageIds(inc)?;
    if pageIds.is_empty() {
        return Err(DocError::bad("PDF 不包含页面"));
    }
    let mut deleteSet = std::collections::BTreeSet::new();
    for &p in pagesToDelete {
        if p == 0 || (p as usize) > pageIds.len() {
            return Err(DocError::bad(format!("待删除页码越界：{p}")));
        }
        deleteSet.insert(p);
    }
    if deleteSet.is_empty() {
        return Err(DocError::bad("请至少指定一个待删除页码"));
    }
    if deleteSet.len() >= pageIds.len() {
        return Err(DocError::bad("不能删除 PDF 的全部页面，至少需保留 1 页"));
    }
    let remaining: Vec<ObjectId> = pageIds
        .iter()
        .enumerate()
        .filter_map(|(idx, &id)| (!deleteSet.contains(&((idx + 1) as u32))).then_some(id))
        .collect();
    rewriteRootPagesKids(inc, &remaining)?;
    Ok(deleteSet.into_iter().map(|p| format!("pageDelete:{p}")).collect())
}

fn rewriteRootPagesKids(
    inc: &mut IncrementalDocument,
    orderedPages: &[ObjectId],
) -> Result<(), DocError> {
    let rootId = inc
        .new_document
        .trailer
        .get(b"Root")
        .or_else(|_| inc.get_prev_documents().trailer.get(b"Root"))
        .and_then(Object::as_reference)
        .map_err(|_| DocError::new(400, "MALFORMED", "PDF 缺少 Catalog 对象"))?;
    let pagesId = getLatestObject(inc, rootId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"Pages").ok())
        .and_then(|o| o.as_reference().ok())
        .ok_or_else(|| DocError::new(400, "MALFORMED", "PDF 缺少 /Pages 对象"))?;

    // 在扁平化页树之前把各页从中间节点继承的 MediaBox/CropBox/Rotate/Resources 固化到页自身，防止重排丢失属性
    for &pid in orderedPages {
        let geom = resolveInheritedPageGeometry(inc, pid);
        let inheritedMediaBox = resolveInheritedObject(inc, pid, b"MediaBox");
        let inheritedCropBox = resolveInheritedObject(inc, pid, b"CropBox");
        let inheritedResources = resolveInheritedResources(inc, pid);
        inc.opt_clone_object_to_new_document(pid)
            .map_err(|_| DocError::bad("克隆页面对象失败"))?;
        if let Ok(pDict) = inc
            .new_document
            .get_object_mut(pid)
            .and_then(Object::as_dict_mut)
        {
            if !pDict.has(b"MediaBox") {
                if let Some(mb) = inheritedMediaBox {
                    pDict.set("MediaBox", mb);
                } else {
                    pDict.set(
                        "MediaBox",
                        Object::Array(geom.boxRect.iter().map(|&v| Object::Real(v)).collect()),
                    );
                }
            }
            if !pDict.has(b"CropBox")
                && let Some(cb) = inheritedCropBox
            {
                pDict.set("CropBox", cb);
            }
            if !pDict.has(b"Rotate") && geom.rotation != 0 {
                pDict.set("Rotate", Object::Integer(i64::from(geom.rotation)));
            }
            if !pDict.has(b"Resources")
                && let Some(res) = inheritedResources
            {
                pDict.set("Resources", res);
            }
            pDict.set("Parent", Object::Reference(pagesId));
        }
    }

    inc.opt_clone_object_to_new_document(pagesId)
        .map_err(|_| DocError::bad("克隆 /Pages 根对象失败"))?;
    let pagesDict = inc
        .new_document
        .get_object_mut(pagesId)
        .and_then(Object::as_dict_mut)
        .map_err(|_| DocError::bad("/Pages 对象格式无效"))?;
    pagesDict.set(
        "Kids",
        Object::Array(orderedPages.iter().map(|&id| Object::Reference(id)).collect()),
    );
    pagesDict.set("Count", Object::Integer(orderedPages.len() as i64));
    Ok(())
}

fn resolveInheritedObject(
    inc: &IncrementalDocument,
    pageId: ObjectId,
    key: &[u8],
) -> Option<Object> {
    let mut current = Some(pageId);
    let mut guard = 0usize;
    while let Some(id) = current
        && guard < 64
    {
        guard += 1;
        let dict = getLatestObject(inc, id).and_then(|o| o.as_dict().ok())?;
        if let Ok(val) = dict.get(key) {
            return Some(val.clone());
        }
        current = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }
    None
}

fn resolveInheritedResources(inc: &IncrementalDocument, pageId: ObjectId) -> Option<Object> {
    resolveInheritedObject(inc, pageId, b"Resources")
}

/// 安全向页面 `/Resources /XObject` 注册新 XObject 引用：
/// - 若页面未声明 `/Resources`，先沿 `/Parent` 链固化继承的 `/Resources`，不覆盖原字体与图像资源；
/// - 完整兼容直接/间接 `/Resources` 字典及直接/间接 `/XObject` 字典（替代会误覆写继承资源的 `lopdf::IncrementalDocument::add_xobject`）。
pub fn addPageXObjectIncremental(
    inc: &mut IncrementalDocument,
    pageId: ObjectId,
    xobjName: &[u8],
    xobjId: ObjectId,
) -> Result<(), DocError> {
    let inheritedRes = resolveInheritedResources(inc, pageId);
    inc.opt_clone_object_to_new_document(pageId)
        .map_err(|_| DocError::bad("克隆页面对象失败"))?;

    let pageRes = getLatestObject(inc, pageId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"Resources").ok())
        .cloned()
        .or(inheritedRes);

    match pageRes {
        Some(Object::Reference(resId)) => {
            // 若页面原本靠继承才拿到该间接 Resources，需在页面字典写明引用（确保后续访问一致）
            if let Ok(pDict) = inc
                .new_document
                .get_object_mut(pageId)
                .and_then(Object::as_dict_mut)
                && !pDict.has(b"Resources")
            {
                pDict.set("Resources", Object::Reference(resId));
            }
            inc.opt_clone_object_to_new_document(resId)
                .map_err(|_| DocError::bad("克隆页面 /Resources 对象失败"))?;
            let existingXObj = getLatestObject(inc, resId)
                .and_then(|o| o.as_dict().ok())
                .and_then(|d| d.get(b"XObject").ok())
                .cloned();
            match existingXObj {
                Some(Object::Reference(xdictId)) => {
                    inc.opt_clone_object_to_new_document(xdictId)
                        .map_err(|_| DocError::bad("克隆页面 /XObject 字典对象失败"))?;
                    let xdict = inc
                        .new_document
                        .get_object_mut(xdictId)
                        .and_then(Object::as_dict_mut)
                        .map_err(|_| DocError::bad("页面 /XObject 间接对象不是字典"))?;
                    xdict.set(xobjName.to_vec(), Object::Reference(xobjId));
                }
                Some(Object::Dictionary(mut xdict)) => {
                    xdict.set(xobjName.to_vec(), Object::Reference(xobjId));
                    let resDict = inc
                        .new_document
                        .get_object_mut(resId)
                        .and_then(Object::as_dict_mut)
                        .map_err(|_| DocError::bad("页面 /Resources 对象不是字典"))?;
                    resDict.set("XObject", Object::Dictionary(xdict));
                }
                _ => {
                    let mut xdict = Dictionary::new();
                    xdict.set(xobjName.to_vec(), Object::Reference(xobjId));
                    let resDict = inc
                        .new_document
                        .get_object_mut(resId)
                        .and_then(Object::as_dict_mut)
                        .map_err(|_| DocError::bad("页面 /Resources 对象不是字典"))?;
                    resDict.set("XObject", Object::Dictionary(xdict));
                }
            }
        }
        Some(Object::Dictionary(mut resDict)) => {
            let existingXObj = resDict.get(b"XObject").ok().cloned();
            match existingXObj {
                Some(Object::Reference(xdictId)) => {
                    inc.opt_clone_object_to_new_document(xdictId)
                        .map_err(|_| DocError::bad("克隆页面 /XObject 字典对象失败"))?;
                    let xdict = inc
                        .new_document
                        .get_object_mut(xdictId)
                        .and_then(Object::as_dict_mut)
                        .map_err(|_| DocError::bad("页面 /XObject 间接对象不是字典"))?;
                    xdict.set(xobjName.to_vec(), Object::Reference(xobjId));
                }
                Some(Object::Dictionary(mut xdict)) => {
                    xdict.set(xobjName.to_vec(), Object::Reference(xobjId));
                    resDict.set("XObject", Object::Dictionary(xdict));
                }
                _ => {
                    let mut xdict = Dictionary::new();
                    xdict.set(xobjName.to_vec(), Object::Reference(xobjId));
                    resDict.set("XObject", Object::Dictionary(xdict));
                }
            }
            let pDict = inc
                .new_document
                .get_object_mut(pageId)
                .and_then(Object::as_dict_mut)
                .map_err(|_| DocError::bad("页面对象不是字典"))?;
            pDict.set("Resources", Object::Dictionary(resDict));
        }
        _ => {
            let mut xdict = Dictionary::new();
            xdict.set(xobjName.to_vec(), Object::Reference(xobjId));
            let mut resDict = Dictionary::new();
            resDict.set("XObject", Object::Dictionary(xdict));
            let pDict = inc
                .new_document
                .get_object_mut(pageId)
                .and_then(Object::as_dict_mut)
                .map_err(|_| DocError::bad("页面对象不是字典"))?;
            pDict.set("Resources", Object::Dictionary(resDict));
        }
    }
    Ok(())
}

/// 增量追加文字或图片水印（仅视觉叠加，不是脱敏）。
#[allow(clippy::too_many_arguments)]
pub fn applyWatermarkIncremental(
    inc: &mut IncrementalDocument,
    text: Option<&str>,
    imageBase64: Option<&str>,
    opacity: f32,
    angleDeg: f32,
    fontSizePt: f32,
    color: [f32; 3],
    pages: &[u32],
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) -> Result<Vec<String>, DocError> {
    let hasText = text.is_some_and(|t| !t.trim().is_empty());
    let hasImage = imageBase64.is_some_and(|s| !s.trim().is_empty());
    if !hasText && !hasImage {
        return Err(DocError::bad("水印必须提供文字或图片内容"));
    }

    let pageIds = collectCurrentPageIds(inc)?;
    if pageIds.is_empty() {
        return Err(DocError::bad("PDF 不包含页面"));
    }
    let targetPages: Vec<u32> = if pages.is_empty() {
        (1..=pageIds.len() as u32).collect()
    } else {
        pages.to_vec()
    };

    let alpha = if opacity.is_finite() {
        opacity.clamp(0.05, 1.0)
    } else {
        0.22
    };
    let safeAngleDeg = if angleDeg.is_finite() { angleDeg } else { 45.0 };
    let safeFontSizePt = if fontSizePt.is_finite() {
        fontSizePt.clamp(8.0, 180.0)
    } else {
        42.0
    };
    let gsDict = Dictionary::from_iter(vec![
        ("Type", Object::Name(b"ExtGState".to_vec())),
        ("ca", Object::Real(alpha)),
        ("CA", Object::Real(alpha)),
    ]);
    let gsId = inc.new_document.add_object(Object::Dictionary(gsDict));

    let imgXObj = if let Some(b64) = imageBase64.filter(|s| !s.trim().is_empty()) {
        Some(decodeImageToPdfXObject(inc, b64)?)
    } else {
        None
    };

    let wmSuffix = inc.new_document.max_id.saturating_add(1);
    let gsName = format!("CodaWmGs{wmSuffix}");

    let mut affected = Vec::new();
    for (idx, pNum) in targetPages.into_iter().enumerate() {
        if pNum == 0 || (pNum as usize) > pageIds.len() {
            return Err(DocError::bad(format!("水印目标页码越界：{pNum}")));
        }
        let xobjName = format!("CodaWm{wmSuffix}_{idx}");
        let pageId = pageIds[(pNum - 1) as usize];
        let geom = resolveInheritedPageGeometry(inc, pageId);
        let [bx0, by0, bx1, by1] = geom.boxRect;
        let pw = (bx1 - bx0).max(1.0);
        let ph = (by1 - by0).max(1.0);
        let cx = bx0 + pw * 0.5;
        let cy = by0 + ph * 0.5;
        let rad = safeAngleDeg.to_radians();
        let cosA = rad.cos();
        let sinA = rad.sin();

        let mut wmOps = Vec::new();
        let mut formRes = Dictionary::new();
        formRes.set(
            "ExtGState",
            Object::Dictionary(Dictionary::from_iter(vec![(
                gsName.as_bytes().to_vec(),
                Object::Reference(gsId),
            )])),
        );

        let header = format!(
            "q /{gsName} gs 1 0 0 1 {cx:.2} {cy:.2} cm {cosA:.5} {sinA:.5} {:.5} {cosA:.5} 0 0 cm\n",
            -sinA
        );
        wmOps.extend_from_slice(header.as_bytes());

        if let Some((imgId, iw, ih)) = imgXObj {
            let maxW = pw * 0.55;
            let maxH = ph * 0.55;
            let scale = (maxW / (iw as f32)).min(maxH / (ih as f32)).min(1.0);
            let dw = (iw as f32) * scale;
            let dh = (ih as f32) * scale;
            let imgKey = format!("ImWm{wmSuffix}");
            formRes.set(
                "XObject",
                Object::Dictionary(Dictionary::from_iter(vec![(
                    imgKey.as_bytes().to_vec(),
                    Object::Reference(imgId),
                )])),
            );
            let drawCmd = format!(
                "q {dw:.2} 0 0 {dh:.2} {:.2} {:.2} cm /{imgKey} Do Q\n",
                -dw * 0.5,
                -dh * 0.5
            );
            wmOps.extend_from_slice(drawCmd.as_bytes());
        } else if let Some(txt) = text.filter(|t| !t.trim().is_empty()) {
            let maxW = pw * 0.9;
            let cappedTxt: String = txt.trim().chars().take(maxPdfWatermarkTextChars).collect();
            let (textOps, textH) = renderUnicodeTextToPdfOps(
                &cappedTxt,
                -maxW * 0.5,
                safeFontSizePt * 0.65,
                maxW,
                safeFontSizePt,
                color,
                Some(maxW),
                fontProvider,
                shaper,
            );
            let _ = textH;
            wmOps.extend_from_slice(&textOps);
        }
        wmOps.extend_from_slice(b"Q\n");

        let mut formDict = Dictionary::new();
        formDict.set("Type", Object::Name(b"XObject".to_vec()));
        formDict.set("Subtype", Object::Name(b"Form".to_vec()));
        formDict.set(
            "BBox",
            Object::Array(vec![
                Object::Real(bx0),
                Object::Real(by0),
                Object::Real(bx1),
                Object::Real(by1),
            ]),
        );
        formDict.set("Resources", Object::Dictionary(formRes));
        let formStream = makeCompressedStream(formDict, &wmOps);
        let formId = inc.new_document.add_object(Object::Stream(formStream));

        addPageXObjectIncremental(inc, pageId, xobjName.as_bytes(), formId)?;
        appendContentStreamToPage(inc, pageId, format!("q /{xobjName} Do Q\n").as_bytes())?;
        affected.push(format!("page:{pNum}"));
    }

    Ok(affected)
}

/// 向页面 `/Contents` 安全追加一段独立内容流（外包独立保存/恢复状态，兼容单流与流数组，不改写既有内容流）。
pub fn appendContentStreamToPage(
    inc: &mut IncrementalDocument,
    pageId: ObjectId,
    extraOps: &[u8],
) -> Result<(), DocError> {
    inc.opt_clone_object_to_new_document(pageId)
        .map_err(|_| DocError::bad("克隆页面对象失败"))?;

    let existingContents = getLatestObject(inc, pageId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"Contents").ok())
        .cloned();

    let mut nextArr: Vec<Object> = Vec::new();
    match existingContents {
        Some(Object::Reference(r)) => {
            // 防止原内容流未配平 q/Q 污染新追加内容流：先放独立前置 q、尾置 Q 包装流
            let pushQId = inc
                .new_document
                .add_object(Object::Stream(Stream::new(Dictionary::new(), b"q\n".to_vec())));
            let mut wrapped = Vec::with_capacity(extraOps.len() + 8);
            wrapped.extend_from_slice(b"\nQ\n");
            wrapped.extend_from_slice(extraOps);
            let tailStreamId = inc
                .new_document
                .add_object(Object::Stream(makeCompressedStream(Dictionary::new(), &wrapped)));
            if let Some(Object::Array(arr)) = getLatestObject(inc, r) {
                nextArr.push(Object::Reference(pushQId));
                nextArr.extend(arr.iter().cloned());
            } else {
                nextArr.push(Object::Reference(pushQId));
                nextArr.push(Object::Reference(r));
            }
            nextArr.push(Object::Reference(tailStreamId));
        }
        Some(Object::Array(arr)) => {
            let pushQId = inc
                .new_document
                .add_object(Object::Stream(Stream::new(Dictionary::new(), b"q\n".to_vec())));
            let mut wrapped = Vec::with_capacity(extraOps.len() + 8);
            wrapped.extend_from_slice(b"\nQ\n");
            wrapped.extend_from_slice(extraOps);
            let tailStreamId = inc
                .new_document
                .add_object(Object::Stream(makeCompressedStream(Dictionary::new(), &wrapped)));
            nextArr.push(Object::Reference(pushQId));
            nextArr.extend(arr);
            nextArr.push(Object::Reference(tailStreamId));
        }
        _ => {
            let directId = inc.new_document.add_object(Object::Stream(makeCompressedStream(
                Dictionary::new(),
                extraOps,
            )));
            nextArr.push(Object::Reference(directId));
        }
    }

    let pageDict = inc
        .new_document
        .get_object_mut(pageId)
        .and_then(Object::as_dict_mut)
        .map_err(|_| DocError::bad("PDF 页面字典无效"))?;
    pageDict.set("Contents", Object::Array(nextArr));
    Ok(())
}

/// 增量重写 `/Outlines` 书签树。
pub fn applyOutlineUpdateIncremental(
    inc: &mut IncrementalDocument,
    items: &[PdfOutlineNode],
) -> Result<Vec<String>, DocError> {
    let pageIds = collectCurrentPageIds(inc)?;
    let rootId = inc
        .new_document
        .trailer
        .get(b"Root")
        .or_else(|_| inc.get_prev_documents().trailer.get(b"Root"))
        .and_then(Object::as_reference)
        .map_err(|_| DocError::new(400, "MALFORMED", "PDF 缺少 Catalog 对象"))?;

    inc.opt_clone_object_to_new_document(rootId)
        .map_err(|_| DocError::bad("克隆 Catalog 对象失败"))?;

    if items.is_empty() {
        if let Ok(rootDict) = inc
            .new_document
            .get_object_mut(rootId)
            .and_then(Object::as_dict_mut)
        {
            rootDict.remove(b"Outlines");
        }
        return Ok(vec!["outline".to_owned()]);
    }

    let outlinesId = inc.new_document.new_object_id();
    let mut remainingNodes = maxPdfOutlineTotalNodes;
    let (firstId, lastId, totalCount) =
        buildOutlineLevel(inc, items, outlinesId, &pageIds, 0, &mut remainingNodes)?;

    let mut outlinesDict = Dictionary::new();
    outlinesDict.set("Type", Object::Name(b"Outlines".to_vec()));
    if let Some(f) = firstId {
        outlinesDict.set("First", Object::Reference(f));
    }
    if let Some(l) = lastId {
        outlinesDict.set("Last", Object::Reference(l));
    }
    outlinesDict.set("Count", Object::Integer(totalCount as i64));
    inc.new_document
        .set_object(outlinesId, Object::Dictionary(outlinesDict));

    if let Ok(rootDict) = inc
        .new_document
        .get_object_mut(rootId)
        .and_then(Object::as_dict_mut)
    {
        rootDict.set("Outlines", Object::Reference(outlinesId));
    }
    Ok(vec!["outline".to_owned()])
}

fn buildOutlineLevel(
    inc: &mut IncrementalDocument,
    nodes: &[PdfOutlineNode],
    parentId: ObjectId,
    pageIds: &[ObjectId],
    depth: usize,
    remainingNodes: &mut usize,
) -> Result<(Option<ObjectId>, Option<ObjectId>, usize), DocError> {
    if depth >= 32 || nodes.is_empty() || *remainingNodes == 0 {
        return Ok((None, None, 0));
    }
    let takeCount = nodes.len().min(*remainingNodes);
    *remainingNodes -= takeCount;
    let ids: Vec<ObjectId> = (0..takeCount)
        .map(|_| inc.new_document.new_object_id())
        .collect();
    let mut totalCount = 0usize;

    for (idx, (node, &nodeId)) in nodes.iter().take(takeCount).zip(ids.iter()).enumerate() {
        let (childFirst, childLast, childCount) =
            buildOutlineLevel(inc, &node.children, nodeId, pageIds, depth + 1, remainingNodes)?;
        let mut dict = Dictionary::new();
        dict.set("Title", encodePdfTextObject(&node.title));
        dict.set("Parent", Object::Reference(parentId));
        if idx > 0 {
            dict.set("Prev", Object::Reference(ids[idx - 1]));
        }
        if idx + 1 < ids.len() {
            dict.set("Next", Object::Reference(ids[idx + 1]));
        }
        if let Some(cf) = childFirst {
            dict.set("First", Object::Reference(cf));
        }
        if let Some(cl) = childLast {
            dict.set("Last", Object::Reference(cl));
        }
        if childCount > 0 {
            dict.set("Count", Object::Integer(childCount as i64));
        }
        if let Some(pageNum) = node.page
            && pageNum >= 1
            && let Some(&targetPageId) = pageIds.get((pageNum - 1) as usize)
        {
            dict.set(
                "Dest",
                Object::Array(vec![
                    Object::Reference(targetPageId),
                    Object::Name(b"Fit".to_vec()),
                ]),
            );
        }
        inc.new_document
            .set_object(nodeId, Object::Dictionary(dict));
        totalCount += 1 + childCount;
    }

    Ok((ids.first().copied(), ids.last().copied(), totalCount))
}

/// 增量更新 `/Info` 文档元数据（标题、作者、主题、关键词、创建程序）。
pub fn applyMetaUpdateIncremental(
    inc: &mut IncrementalDocument,
    title: Option<&str>,
    author: Option<&str>,
    subject: Option<&str>,
    keywords: Option<&str>,
    creator: Option<&str>,
) -> Result<Vec<String>, DocError> {
    let existingInfoId = inc
        .new_document
        .trailer
        .get(b"Info")
        .or_else(|_| inc.get_prev_documents().trailer.get(b"Info"))
        .ok()
        .and_then(|o| o.as_reference().ok());

    let infoId = if let Some(id) = existingInfoId {
        inc.opt_clone_object_to_new_document(id)
            .map_err(|_| DocError::bad("克隆 PDF /Info 元数据对象失败"))?;
        id
    } else {
        let id = inc
            .new_document
            .add_object(Object::Dictionary(Dictionary::new()));
        inc.new_document.trailer.set("Info", Object::Reference(id));
        id
    };

    let infoDict = inc
        .new_document
        .get_object_mut(infoId)
        .and_then(Object::as_dict_mut)
        .map_err(|_| DocError::bad("PDF /Info 元数据字典格式无效"))?;

    let setField = |d: &mut Dictionary, key: &str, val: Option<&str>| {
        if let Some(v) = val {
            let trimmed = v.trim();
            if trimmed.is_empty() {
                d.remove(key.as_bytes());
            } else {
                d.set(key, encodePdfTextObject(trimmed));
            }
        }
    };
    setField(infoDict, "Title", title);
    setField(infoDict, "Author", author);
    setField(infoDict, "Subject", subject);
    setField(infoDict, "Keywords", keywords);
    setField(infoDict, "Creator", creator);
    infoDict.set("Producer", encodePdfTextObject("Coda Docs Native PDF Engine"));

    Ok(vec!["docProps".to_owned()])
}
