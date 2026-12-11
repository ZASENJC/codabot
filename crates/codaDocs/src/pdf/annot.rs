//! PDF 页面只读批注与链接提取（D1 只读展示；D4 将在此模块扩展创建与外观流）。
//!
//! 安全红线（`docs/codaDocsPdfDesign.md` §5）：
//! - 严格忽略 `/JS`、`/JavaScript`、`/Launch`、`/SubmitForm`、`/ImportData` 动作；
//! - 外部 URI 仅限 `http://`、`https://`、`mailto:` 安全协议，只在主人点击时交给系统浏览器打开。

use crate::pdf::{
    outline::{dictString, resolveDestPage},
    textLayer::NormalizedRect,
};
use hayro_interpret::util::TransformExt;
use hayro_syntax::{
    object::{Array, Dict, Name, ObjectIdentifier},
    page::Page,
    xref::XRef,
};
use kurbo::{Affine, Point};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const maxAnnotsPerPage: usize = 512;

/// 链接跳转目标（页内跳转或安全外部 URI）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PdfLinkTarget {
    InternalPage { page: u32 },
    ExternalUri { uri: String },
}

/// 文本层上的可点击链接区域（归一化 0..1 坐标）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfLinkRegion {
    pub rect: NormalizedRect,
    pub target: PdfLinkTarget,
}

/// 页面只读批注摘要。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfAnnotation {
    pub id: String,
    pub subtype: String,
    pub rect: NormalizedRect,
    pub quadRects: Vec<NormalizedRect>,
    pub contents: Option<String>,
    pub author: Option<String>,
    pub color: Option<[f32; 3]>,
    pub opacity: f32,
}

/// 提取指定页面的全部只读批注与安全链接区域。
pub fn extractPageAnnotationsAndLinks(
    page: &Page<'_>,
    pageNum: u32,
    xref: &XRef,
    pageMap: &HashMap<ObjectIdentifier, u32>,
    namedDests: &HashMap<String, u32>,
) -> (Vec<PdfAnnotation>, Vec<PdfLinkRegion>) {
    let mut annots = Vec::new();
    let mut links = Vec::new();

    let Some(annotsArr) = page.raw().get::<Array<'_>>(b"Annots") else {
        return (annots, links);
    };
    let (renderW, renderH) = page.render_dimensions();
    if renderW <= 0.0 || renderH <= 0.0 {
        return (annots, links);
    }
    let pageTransform = page.initial_transform(true).to_kurbo();

    for (idx, dict) in annotsArr.iter::<Dict<'_>>().take(maxAnnotsPerPage).enumerate() {
        let subtype = dict
            .get::<Name<'_>>(b"Subtype")
            .map(|n| n.as_str().to_owned())
            .unwrap_or_default();
        if subtype.is_empty() || subtype == "Popup" {
            continue;
        }
        let Some(rawRect) = dict.get::<[f32; 4]>(b"Rect") else {
            continue;
        };
        let normRect = pdfRectToNormalized(rawRect, pageTransform, renderW, renderH);

        if subtype == "Link" {
            if let Some(target) = extractSafeLinkTarget(&dict, xref, pageMap, namedDests) {
                links.push(PdfLinkRegion {
                    rect: normRect,
                    target,
                });
            }
            continue;
        }
        if subtype == "Widget" {
            // 表单控件由 form.rs 单独结构化提取
            continue;
        }

        let quadRects = extractQuadRects(&dict, pageTransform, renderW, renderH);
        let contents = dictString(&dict, b"Contents");
        let author = dictString(&dict, b"T");
        let color = extractRgbColor(&dict);
        let opacity = dict.get::<f32>(b"CA").unwrap_or(1.0).clamp(0.05, 1.0);
        let id = dict
            .obj_id()
            .map(|o| format!("p{pageNum}_o{}", o.obj_number))
            .unwrap_or_else(|| format!("p{pageNum}_a{idx}"));

        annots.push(PdfAnnotation {
            id,
            subtype,
            rect: normRect,
            quadRects,
            contents,
            author,
            color,
            opacity,
        });
    }

    (annots, links)
}

fn extractSafeLinkTarget(
    dict: &Dict<'_>,
    xref: &XRef,
    pageMap: &HashMap<ObjectIdentifier, u32>,
    namedDests: &HashMap<String, u32>,
) -> Option<PdfLinkTarget> {
    if let Some(page) = resolveDestPage(dict, xref, pageMap, namedDests) {
        return Some(PdfLinkTarget::InternalPage { page });
    }
    let action = dict.get::<Dict<'_>>(b"A")?;
    let actionType = action
        .get::<Name<'_>>(b"S")
        .map(|n| n.as_str().to_owned())
        .unwrap_or_default();
    match actionType.as_str() {
        "URI" => {
            let uri = dictString(&action, b"URI")?;
            let lower = uri.to_ascii_lowercase();
            if lower.starts_with("https://")
                || lower.starts_with("http://")
                || lower.starts_with("mailto:")
            {
                Some(PdfLinkTarget::ExternalUri { uri })
            } else {
                None
            }
        }
        // 明确拒绝 JavaScript / Launch / SubmitForm / ImportData 等危险动作
        _ => None,
    }
}

pub fn pdfRectToNormalized(
    raw: [f32; 4],
    pageTransform: Affine,
    renderW: f32,
    renderH: f32,
) -> NormalizedRect {
    let corners = [
        pageTransform * Point::new(raw[0] as f64, raw[1] as f64),
        pageTransform * Point::new(raw[2] as f64, raw[1] as f64),
        pageTransform * Point::new(raw[0] as f64, raw[3] as f64),
        pageTransform * Point::new(raw[2] as f64, raw[3] as f64),
    ];
    let mut minX = f64::MAX;
    let mut minY = f64::MAX;
    let mut maxX = f64::MIN;
    let mut maxY = f64::MIN;
    for pt in corners {
        minX = minX.min(pt.x);
        minY = minY.min(pt.y);
        maxX = maxX.max(pt.x);
        maxY = maxY.max(pt.y);
    }
    let x = (minX as f32 / renderW).clamp(0.0, 1.0);
    let y = (minY as f32 / renderH).clamp(0.0, 1.0);
    let x2 = (maxX as f32 / renderW).clamp(0.0, 1.0);
    let y2 = (maxY as f32 / renderH).clamp(0.0, 1.0);
    NormalizedRect {
        x,
        y,
        w: (x2 - x).max(0.0),
        h: (y2 - y).max(0.0),
    }
}

fn extractQuadRects(
    dict: &Dict<'_>,
    pageTransform: Affine,
    renderW: f32,
    renderH: f32,
) -> Vec<NormalizedRect> {
    let Some(arr) = dict.get::<Array<'_>>(b"QuadPoints") else {
        return Vec::new();
    };
    let nums: Vec<f32> = arr.iter::<f32>().take(1024).collect();
    let mut out = Vec::new();
    for quad in nums.as_chunks::<8>().0 {
        let xs = [quad[0], quad[2], quad[4], quad[6]];
        let ys = [quad[1], quad[3], quad[5], quad[7]];
        let minX = xs.iter().copied().fold(f32::MAX, f32::min);
        let maxX = xs.iter().copied().fold(f32::MIN, f32::max);
        let minY = ys.iter().copied().fold(f32::MAX, f32::min);
        let maxY = ys.iter().copied().fold(f32::MIN, f32::max);
        out.push(pdfRectToNormalized(
            [minX, minY, maxX, maxY],
            pageTransform,
            renderW,
            renderH,
        ));
    }
    out
}

fn extractRgbColor(dict: &Dict<'_>) -> Option<[f32; 3]> {
    let arr = dict.get::<Array<'_>>(b"C")?;
    let vals: Vec<f32> = arr.iter::<f32>().take(4).collect();
    match vals.as_slice() {
        [g] => {
            let v = g.clamp(0.0, 1.0);
            Some([v, v, v])
        }
        [r, g, b] => Some([r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]),
        [c, m, y, k] => {
            let r = (1.0 - c.clamp(0.0, 1.0)) * (1.0 - k.clamp(0.0, 1.0));
            let g = (1.0 - m.clamp(0.0, 1.0)) * (1.0 - k.clamp(0.0, 1.0));
            let b = (1.0 - y.clamp(0.0, 1.0)) * (1.0 - k.clamp(0.0, 1.0));
            Some([r, g, b])
        }
        _ => None,
    }
}
