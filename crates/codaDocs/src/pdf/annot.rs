//! PDF 页面批注与链接提取（D1 只读展示）及创建、编辑、删除与标准外观流 `/AP /N` 生成（D4）。
//!
//! 安全红线（`docs/codaDocsPdfDesign.md` §5）：
//! - 严格忽略 `/JS`、`/JavaScript`、`/Launch`、`/SubmitForm`、`/ImportData` 动作；
//! - 外部 URI 仅限 `http://`、`https://`、`mailto:` 安全协议，只在主人点击时交给系统浏览器打开；
//! - 矩形/图形/印章批注仅作视觉叠加，不是脱敏，不会移除底层文字或图像。

use crate::{
    error::DocError,
    pdf::{
        outline::{dictString, resolveDestPage},
        pageOps::{
            PdfAnnotKind, PdfAnnotPatch, PdfPageGeometry, collectCurrentPageIds,
            decodeImageToPdfXObject, encodePdfTextObject, getLatestObject, makeCompressedStream,
            parseRect4, renderUnicodeTextToPdfOps, resolveInheritedPageGeometry,
        },
        textLayer::NormalizedRect,
    },
    text::{HarfRustShaper, SystemFontProvider},
};
use hayro_interpret::util::TransformExt;
use hayro_syntax::{
    object::{Array, Dict, Name, ObjectIdentifier},
    page::Page,
    xref::XRef,
};
use kurbo::{Affine, Point};
use lopdf::{Dictionary, IncrementalDocument, Object, ObjectId};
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

/// D4 新增批注参数集合。
pub struct AnnotAddParams<'a> {
    pub page: u32,
    pub kind: PdfAnnotKind,
    pub rect: Option<&'a NormalizedRect>,
    pub quads: &'a [NormalizedRect],
    pub points: &'a [Vec<[f32; 2]>],
    pub color: Option<[f32; 3]>,
    pub opacity: Option<f32>,
    pub content: Option<&'a str>,
    pub author: Option<&'a str>,
    pub fontSizePt: Option<f32>,
    pub borderWidth: Option<f32>,
    pub imageBase64: Option<&'a str>,
}

/// 在增量文档的指定页面新增标准 PDF 批注并生成 `/AP /N` 外观流（`CDP-D7`）。
pub fn addAnnotationToIncremental(
    inc: &mut IncrementalDocument,
    params: &AnnotAddParams<'_>,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) -> Result<(String, Vec<String>), DocError> {
    let pageIds = collectCurrentPageIds(inc)?;
    if params.page == 0 || (params.page as usize) > pageIds.len() {
        return Err(DocError::bad(format!("批注目标页码越界：{}", params.page)));
    }
    let pageId = pageIds[(params.page - 1) as usize];
    let geom = resolveInheritedPageGeometry(inc, pageId);

    let defaultColor = match params.kind {
        PdfAnnotKind::Highlight => [1.0, 0.92, 0.23],
        PdfAnnotKind::Underline => [0.12, 0.53, 0.90],
        PdfAnnotKind::Strikeout => [0.90, 0.22, 0.21],
        PdfAnnotKind::Note => [1.0, 0.84, 0.25],
        PdfAnnotKind::FreeText => [0.12, 0.14, 0.18],
        PdfAnnotKind::Stamp => [0.80, 0.14, 0.16],
        PdfAnnotKind::Ink | PdfAnnotKind::Rect | PdfAnnotKind::Ellipse | PdfAnnotKind::Line => {
            [0.86, 0.18, 0.18]
        }
    };
    let color = params.color.unwrap_or(defaultColor);
    let defaultOpacity = match params.kind {
        PdfAnnotKind::Highlight => 0.42,
        _ => 1.0,
    };
    let opacity = params.opacity.unwrap_or(defaultOpacity).clamp(0.05, 1.0);
    let borderWidth = params.borderWidth.unwrap_or(1.8).clamp(0.5, 16.0);
    let fontSizePt = params.fontSizePt.unwrap_or(12.0).clamp(6.0, 96.0);

    // 计算 PDF 坐标系矩形、QuadPoints 与 Ink 路径点
    let pdfQuads: Vec<[f32; 8]> = params
        .quads
        .iter()
        .take(256)
        .map(|q| geom.normalizedRectToQuadPoints(q))
        .collect();
    let pdfStrokes: Vec<Vec<(f32, f32)>> = params
        .points
        .iter()
        .take(256)
        .filter(|s| !s.is_empty())
        .map(|stroke| {
            stroke
                .iter()
                .take(4096)
                .map(|pt| geom.normalizedPointToPdf(pt[0], pt[1]))
                .collect()
        })
        .collect();

    let pdfRect = computeAnnotPdfRect(
        params.kind,
        params.rect,
        &pdfQuads,
        &pdfStrokes,
        geom,
        borderWidth,
    )?;

    let mut annotDict = Dictionary::new();
    annotDict.set("Type", Object::Name(b"Annot".to_vec()));
    annotDict.set("Subtype", Object::Name(params.kind.pdfSubtype().to_vec()));
    annotDict.set(
        "Rect",
        Object::Array(pdfRect.iter().map(|&v| Object::Real(v)).collect()),
    );
    annotDict.set("F", Object::Integer(4)); // Print flag
    annotDict.set("P", Object::Reference(pageId));
    annotDict.set(
        "C",
        Object::Array(
            color
                .iter()
                .map(|&c| Object::Real(c.clamp(0.0, 1.0)))
                .collect(),
        ),
    );
    annotDict.set("CA", Object::Real(opacity));
    if let Some(txt) = params.content.map(str::trim).filter(|s| !s.is_empty()) {
        annotDict.set("Contents", encodePdfTextObject(txt));
    }
    let author = params
        .author
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Coda");
    annotDict.set("T", encodePdfTextObject(author));

    match params.kind {
        PdfAnnotKind::Highlight | PdfAnnotKind::Underline | PdfAnnotKind::Strikeout => {
            let mut flatQuads = Vec::with_capacity(pdfQuads.len() * 8);
            if pdfQuads.is_empty() {
                let [x0, y0, x1, y1] = pdfRect;
                flatQuads.extend_from_slice(&[x0, y1, x1, y1, x0, y0, x1, y0]);
            } else {
                for q in &pdfQuads {
                    flatQuads.extend_from_slice(q);
                }
            }
            annotDict.set(
                "QuadPoints",
                Object::Array(flatQuads.into_iter().map(Object::Real).collect()),
            );
        }
        PdfAnnotKind::Ink => {
            let inkList: Vec<Object> = pdfStrokes
                .iter()
                .map(|stroke| {
                    let mut nums = Vec::with_capacity(stroke.len() * 2);
                    for &(x, y) in stroke {
                        nums.push(Object::Real(x));
                        nums.push(Object::Real(y));
                    }
                    Object::Array(nums)
                })
                .collect();
            annotDict.set("InkList", Object::Array(inkList));
            annotDict.set(
                "BS",
                Object::Dictionary(Dictionary::from_iter(vec![
                    ("W", Object::Real(borderWidth)),
                    ("S", Object::Name(b"S".to_vec())),
                ])),
            );
        }
        PdfAnnotKind::Line => {
            let (p0, p1) = extractLineEndpoints(&pdfStrokes, pdfRect);
            annotDict.set(
                "L",
                Object::Array(vec![
                    Object::Real(p0.0),
                    Object::Real(p0.1),
                    Object::Real(p1.0),
                    Object::Real(p1.1),
                ]),
            );
            annotDict.set(
                "BS",
                Object::Dictionary(Dictionary::from_iter(vec![
                    ("W", Object::Real(borderWidth)),
                    ("S", Object::Name(b"S".to_vec())),
                ])),
            );
        }
        PdfAnnotKind::Rect | PdfAnnotKind::Ellipse => {
            annotDict.set(
                "BS",
                Object::Dictionary(Dictionary::from_iter(vec![
                    ("W", Object::Real(borderWidth)),
                    ("S", Object::Name(b"S".to_vec())),
                ])),
            );
        }
        PdfAnnotKind::FreeText => {
            let da = format!(
                "/Helv {fontSizePt:.1} Tf {:.3} {:.3} {:.3} rg",
                color[0].clamp(0.0, 1.0),
                color[1].clamp(0.0, 1.0),
                color[2].clamp(0.0, 1.0)
            );
            annotDict.set("DA", encodePdfTextObject(&da));
        }
        PdfAnnotKind::Note => {
            annotDict.set("Name", Object::Name(b"Comment".to_vec()));
        }
        PdfAnnotKind::Stamp => {
            annotDict.set("Name", Object::Name(b"Draft".to_vec()));
        }
    }

    // 生成标准 /AP /N 外观流
    let apId = buildAnnotationAppearance(
        inc,
        params.kind,
        pdfRect,
        &pdfQuads,
        &pdfStrokes,
        color,
        opacity,
        borderWidth,
        fontSizePt,
        params.content,
        params.imageBase64,
        fontProvider,
        shaper,
    )?;
    annotDict.set(
        "AP",
        Object::Dictionary(Dictionary::from_iter(vec![("N", Object::Reference(apId))])),
    );

    let annotId = inc.new_document.add_object(Object::Dictionary(annotDict));
    let idStr = format!("p{}_o{}", params.page, annotId.0);
    if let Ok(d) = inc
        .new_document
        .get_object_mut(annotId)
        .and_then(Object::as_dict_mut)
    {
        d.set("NM", encodePdfTextObject(&idStr));
    }

    attachAnnotRefToPage(inc, pageId, annotId)?;
    Ok((idStr, vec![format!("page:{}", params.page)]))
}

/// 增量修改指定页面上已有批注（支持内容、颜色、透明度、位置，自动重建 `/AP /N` 外观流；禁止篡改 Widget/Link/Popup）。
pub fn updateAnnotationInIncremental(
    inc: &mut IncrementalDocument,
    page: u32,
    annotId: &str,
    patch: &PdfAnnotPatch,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) -> Result<Vec<String>, DocError> {
    let pageIds = collectCurrentPageIds(inc)?;
    if page == 0 || (page as usize) > pageIds.len() {
        return Err(DocError::bad(format!("批注页码越界：{page}")));
    }
    let pageId = pageIds[(page - 1) as usize];
    let targetObjId = locatePageAnnotObjectId(inc, pageId, annotId)?;
    let subtypeName = ensureEditableAnnotSubtype(inc, targetObjId)?;
    let geom = resolveInheritedPageGeometry(inc, pageId);

    inc.opt_clone_object_to_new_document(targetObjId)
        .map_err(|_| DocError::bad("克隆批注对象失败"))?;

    let (
        oldPdfRect,
        mut color,
        mut opacity,
        mut content,
        borderWidth,
        fontSizePt,
        mut existingQuads,
        mut existingStrokes,
        isImageStamp,
    ) = {
        let dict = getLatestObject(inc, targetObjId)
            .and_then(|o| o.as_dict().ok())
            .ok_or_else(|| DocError::bad("批注对象格式无效"))?;
        let rect = dict
            .get(b"Rect")
            .ok()
            .and_then(|o| derefLatest(inc, o))
            .and_then(|o| o.as_array().ok())
            .and_then(|a| parseRect4(a))
            .unwrap_or([72.0, 72.0, 172.0, 100.0]);
        let col = dict
            .get(b"C")
            .ok()
            .and_then(|o| derefLatest(inc, o))
            .and_then(|o| o.as_array().ok())
            .and_then(|a| parseRgb3(a))
            .unwrap_or([1.0, 0.88, 0.25]);
        let op = dict
            .get(b"CA")
            .ok()
            .and_then(|o| derefLatest(inc, o))
            .and_then(objectAsF32)
            .unwrap_or(1.0)
            .clamp(0.05, 1.0);
        let cont = dict
            .get(b"Contents")
            .ok()
            .and_then(|o| derefLatest(inc, o))
            .and_then(|o| o.as_str().ok())
            .map(crate::pdf::outline::decodePdfString);
        let bw = dict
            .get(b"BS")
            .ok()
            .and_then(|o| derefLatest(inc, o))
            .and_then(|o| o.as_dict().ok())
            .and_then(|d| d.get(b"W").ok())
            .and_then(|o| derefLatest(inc, o))
            .and_then(objectAsF32)
            .unwrap_or(1.8);
        let quads = extractLopdfQuads(inc, dict);
        let strokes = extractLopdfStrokes(inc, dict);
        let hasImgStamp = subtypeName == "Stamp" && stampAppearanceHasImageXObject(inc, dict);
        (
            rect,
            col,
            op,
            cont,
            patch.borderWidth.unwrap_or(bw).clamp(0.5, 16.0),
            patch.fontSizePt.unwrap_or(12.0).clamp(6.0, 96.0),
            quads,
            strokes,
            hasImgStamp,
        )
    };

    let mut pdfRect = oldPdfRect;
    let mut geometryMapped = false;
    if let Some(ref nr) = patch.rect {
        pdfRect = geom.normalizedRectToPdf(nr);
        if (!existingQuads.is_empty() || !existingStrokes.is_empty())
            && mapAnnotGeometryToRect(oldPdfRect, pdfRect, &mut existingQuads, &mut existingStrokes)
        {
            geometryMapped = true;
        }
    }
    if let Some(c) = patch.color {
        color = [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)];
    }
    if let Some(op) = patch.opacity {
        opacity = op.clamp(0.05, 1.0);
    }
    if let Some(ref c) = patch.content {
        content = Some(c.clone());
    }

    let kindOpt = match subtypeName.as_str() {
        "Highlight" => Some(PdfAnnotKind::Highlight),
        "Underline" => Some(PdfAnnotKind::Underline),
        "StrikeOut" => Some(PdfAnnotKind::Strikeout),
        "Ink" => Some(PdfAnnotKind::Ink),
        "FreeText" => Some(PdfAnnotKind::FreeText),
        "Square" => Some(PdfAnnotKind::Rect),
        "Circle" => Some(PdfAnnotKind::Ellipse),
        "Line" => Some(PdfAnnotKind::Line),
        "Text" => Some(PdfAnnotKind::Note),
        "Stamp" => Some(PdfAnnotKind::Stamp),
        _ => None,
    };

    // 图片印章保留原图 XObject /AP /N；文字印章与其他可编辑批注重建 /AP /N
    let newApId = if let Some(kind) = kindOpt
        && !(kind == PdfAnnotKind::Stamp && isImageStamp)
    {
        Some(buildAnnotationAppearance(
            inc,
            kind,
            pdfRect,
            &existingQuads,
            &existingStrokes,
            color,
            opacity,
            borderWidth,
            fontSizePt,
            content.as_deref(),
            None,
            fontProvider,
            shaper,
        )?)
    } else {
        None
    };

    let dict = inc
        .new_document
        .get_object_mut(targetObjId)
        .and_then(Object::as_dict_mut)
        .map_err(|_| DocError::bad("更新批注字典失败"))?;
    if patch.rect.is_some() {
        dict.set(
            "Rect",
            Object::Array(pdfRect.iter().map(|&v| Object::Real(v)).collect()),
        );
        if geometryMapped {
            if !existingQuads.is_empty() {
                let mut flat = Vec::with_capacity(existingQuads.len() * 8);
                for q in &existingQuads {
                    flat.extend_from_slice(q);
                }
                dict.set(
                    "QuadPoints",
                    Object::Array(flat.into_iter().map(Object::Real).collect()),
                );
            }
            if subtypeName == "Ink" && !existingStrokes.is_empty() {
                let inkList: Vec<Object> = existingStrokes
                    .iter()
                    .map(|stroke| {
                        let mut nums = Vec::with_capacity(stroke.len() * 2);
                        for &(x, y) in stroke {
                            nums.push(Object::Real(x));
                            nums.push(Object::Real(y));
                        }
                        Object::Array(nums)
                    })
                    .collect();
                dict.set("InkList", Object::Array(inkList));
            } else if subtypeName == "Line" && !existingStrokes.is_empty() {
                let (p0, p1) = extractLineEndpoints(&existingStrokes, pdfRect);
                dict.set(
                    "L",
                    Object::Array(vec![
                        Object::Real(p0.0),
                        Object::Real(p0.1),
                        Object::Real(p1.0),
                        Object::Real(p1.1),
                    ]),
                );
            }
        }
    }
    if patch.color.is_some() {
        dict.set(
            "C",
            Object::Array(color.iter().map(|&c| Object::Real(c)).collect()),
        );
    }
    if patch.opacity.is_some() {
        dict.set("CA", Object::Real(opacity));
    }
    if let Some(ref text) = patch.content {
        dict.set("Contents", encodePdfTextObject(text));
    }
    if let Some(ref author) = patch.author {
        dict.set("T", encodePdfTextObject(author));
    }
    if let Some(apId) = newApId {
        dict.set(
            "AP",
            Object::Dictionary(Dictionary::from_iter(vec![("N", Object::Reference(apId))])),
        );
    }

    Ok(vec![format!("page:{page}")])
}

/// 增量删除指定页面上的一条批注（从页面 `/Annots` 移除引用；禁止删除 Widget/Link/Popup）。
pub fn deleteAnnotationInIncremental(
    inc: &mut IncrementalDocument,
    page: u32,
    annotId: &str,
) -> Result<Vec<String>, DocError> {
    let pageIds = collectCurrentPageIds(inc)?;
    if page == 0 || (page as usize) > pageIds.len() {
        return Err(DocError::bad(format!("批注页码越界：{page}")));
    }
    let pageId = pageIds[(page - 1) as usize];
    let targetObjId = locatePageAnnotObjectId(inc, pageId, annotId)?;
    let _ = ensureEditableAnnotSubtype(inc, targetObjId)?;

    inc.opt_clone_object_to_new_document(pageId)
        .map_err(|_| DocError::bad("克隆页面对象失败"))?;

    let existingArr = readPageAnnotsArray(inc, pageId);
    let filtered: Vec<Object> = existingArr
        .into_iter()
        .filter(|item| item.as_reference().ok() != Some(targetObjId))
        .collect();

    let pageDict = inc
        .new_document
        .get_object_mut(pageId)
        .and_then(Object::as_dict_mut)
        .map_err(|_| DocError::bad("页面字典格式无效"))?;
    pageDict.set("Annots", Object::Array(filtered));
    Ok(vec![format!("page:{page}")])
}

fn derefLatest<'a>(inc: &'a IncrementalDocument, obj: &'a Object) -> Option<&'a Object> {
    match obj {
        Object::Reference(r) => getLatestObject(inc, *r),
        other => Some(other),
    }
}

/// 严禁经批注更新/删除接口篡改表单控件（含数字签名控件 `/Subtype /Widget`）、链接或弹窗批注。
fn ensureEditableAnnotSubtype(
    inc: &IncrementalDocument,
    objId: ObjectId,
) -> Result<String, DocError> {
    let dict = getLatestObject(inc, objId)
        .and_then(|o| o.as_dict().ok())
        .ok_or_else(|| DocError::bad("批注对象格式无效"))?;
    let subtype = dict
        .get(b"Subtype")
        .ok()
        .and_then(|o| derefLatest(inc, o))
        .and_then(|o| o.as_name().ok())
        .map(|n| String::from_utf8_lossy(n).to_string())
        .unwrap_or_default();
    match subtype.as_str() {
        "Widget" | "Link" | "Popup" => Err(DocError::forbidden(format!(
            "不允许通过批注接口修改或删除 /{subtype} 对象"
        ))),
        "Highlight" | "Underline" | "StrikeOut" | "Squiggly" | "Ink" | "FreeText" | "Square"
        | "Circle" | "Line" | "Polygon" | "PolyLine" | "Text" | "Stamp" | "Caret" => Ok(subtype),
        _ => Err(DocError::forbidden(format!(
            "不支持通过批注接口修改或删除类型为 /{subtype} 的对象"
        ))),
    }
}

fn stampAppearanceHasImageXObject(inc: &IncrementalDocument, dict: &Dictionary) -> bool {
    let Some(apDict) = dict
        .get(b"AP")
        .ok()
        .and_then(|o| derefLatest(inc, o))
        .and_then(|o| o.as_dict().ok())
    else {
        return false;
    };
    let Some(nStream) = apDict
        .get(b"N")
        .ok()
        .and_then(|o| derefLatest(inc, o))
        .and_then(|o| o.as_stream().ok())
    else {
        return false;
    };
    let Some(resDict) = nStream
        .dict
        .get(b"Resources")
        .ok()
        .and_then(|o| derefLatest(inc, o))
        .and_then(|o| o.as_dict().ok())
    else {
        return false;
    };
    resDict
        .get(b"XObject")
        .ok()
        .and_then(|o| derefLatest(inc, o))
        .and_then(|o| o.as_dict().ok())
        .is_some_and(|xobj| !xobj.is_empty())
}

fn mapAnnotGeometryToRect(
    oldRect: [f32; 4],
    newRect: [f32; 4],
    quads: &mut [[f32; 8]],
    strokes: &mut [Vec<(f32, f32)>],
) -> bool {
    let oldX0 = oldRect[0].min(oldRect[2]);
    let oldY0 = oldRect[1].min(oldRect[3]);
    let oldW = (oldRect[2] - oldRect[0]).abs();
    let oldH = (oldRect[3] - oldRect[1]).abs();
    let newX0 = newRect[0].min(newRect[2]);
    let newY0 = newRect[1].min(newRect[3]);
    let newW = (newRect[2] - newRect[0]).abs();
    let newH = (newRect[3] - newRect[1]).abs();
    if oldW < 1e-3 || oldH < 1e-3 || newW < 1e-3 || newH < 1e-3 {
        return false;
    }
    let sx = newW / oldW;
    let sy = newH / oldH;
    let mapPt = |x: f32, y: f32| (newX0 + (x - oldX0) * sx, newY0 + (y - oldY0) * sy);
    for q in quads.iter_mut() {
        for idx in (0..8).step_by(2) {
            let (nx, ny) = mapPt(q[idx], q[idx + 1]);
            q[idx] = nx;
            q[idx + 1] = ny;
        }
    }
    for stroke in strokes.iter_mut() {
        for pt in stroke.iter_mut() {
            *pt = mapPt(pt.0, pt.1);
        }
    }
    true
}

fn attachAnnotRefToPage(
    inc: &mut IncrementalDocument,
    pageId: ObjectId,
    annotId: ObjectId,
) -> Result<(), DocError> {
    inc.opt_clone_object_to_new_document(pageId)
        .map_err(|_| DocError::bad("克隆页面对象失败"))?;
    let mut annots = readPageAnnotsArray(inc, pageId);
    annots.push(Object::Reference(annotId));
    let pageDict = inc
        .new_document
        .get_object_mut(pageId)
        .and_then(Object::as_dict_mut)
        .map_err(|_| DocError::bad("页面字典格式无效"))?;
    pageDict.set("Annots", Object::Array(annots));
    Ok(())
}

pub(crate) fn readPageAnnotsArray(inc: &IncrementalDocument, pageId: ObjectId) -> Vec<Object> {
    let Some(pageDict) = getLatestObject(inc, pageId).and_then(|o| o.as_dict().ok()) else {
        return Vec::new();
    };
    let Ok(annotsObj) = pageDict.get(b"Annots") else {
        return Vec::new();
    };
    match annotsObj {
        Object::Array(a) => a.clone(),
        Object::Reference(r) => getLatestObject(inc, *r)
            .and_then(|o| o.as_array().ok())
            .cloned()
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn locatePageAnnotObjectId(
    inc: &IncrementalDocument,
    pageId: ObjectId,
    annotId: &str,
) -> Result<ObjectId, DocError> {
    let annots = readPageAnnotsArray(inc, pageId);
    // 优先匹配 `p{page}_o{objNum}` 稳定对象号
    if let Some((_, objStr)) = annotId.rsplit_once("_o")
        && let Ok(targetNum) = objStr.parse::<u32>()
    {
        for item in &annots {
            if let Ok(refId) = item.as_reference()
                && refId.0 == targetNum
            {
                return Ok(refId);
            }
        }
    }
    // 其次匹配批注字典 `/NM` 唯一名
    for item in &annots {
        if let Ok(refId) = item.as_reference()
            && let Some(dict) = getLatestObject(inc, refId).and_then(|o| o.as_dict().ok())
            && let Ok(Object::String(raw, _)) = dict.get(b"NM")
            && crate::pdf::outline::decodePdfString(raw) == annotId
        {
            return Ok(refId);
        }
    }
    Err(DocError::notFound(format!("未在指定页面找到批注：{annotId}")))
}

fn computeAnnotPdfRect(
    kind: PdfAnnotKind,
    rect: Option<&NormalizedRect>,
    pdfQuads: &[[f32; 8]],
    pdfStrokes: &[Vec<(f32, f32)>],
    geom: PdfPageGeometry,
    borderWidth: f32,
) -> Result<[f32; 4], DocError> {
    if let Some(r) = rect {
        let mut pr = geom.normalizedRectToPdf(r);
        if kind == PdfAnnotKind::Note {
            // 便签保证最小可点选尺寸 22×22 pt
            if (pr[2] - pr[0]) < 18.0 {
                pr[2] = pr[0] + 22.0;
            }
            if (pr[3] - pr[1]) < 18.0 {
                pr[1] = (pr[3] - 22.0).max(geom.boxRect[1]);
            }
        }
        return Ok(pr);
    }
    if !pdfQuads.is_empty() {
        let mut minX = f32::MAX;
        let mut minY = f32::MAX;
        let mut maxX = f32::MIN;
        let mut maxY = f32::MIN;
        for q in pdfQuads {
            for pair in [(q[0], q[1]), (q[2], q[3]), (q[4], q[5]), (q[6], q[7])] {
                minX = minX.min(pair.0);
                minY = minY.min(pair.1);
                maxX = maxX.max(pair.0);
                maxY = maxY.max(pair.1);
            }
        }
        return Ok([minX, minY, maxX, maxY]);
    }
    if !pdfStrokes.is_empty() {
        let mut minX = f32::MAX;
        let mut minY = f32::MAX;
        let mut maxX = f32::MIN;
        let mut maxY = f32::MIN;
        for s in pdfStrokes {
            for &(x, y) in s {
                minX = minX.min(x);
                minY = minY.min(y);
                maxX = maxX.max(x);
                maxY = maxY.max(y);
            }
        }
        let pad = borderWidth + 2.0;
        return Ok([minX - pad, minY - pad, maxX + pad, maxY + pad]);
    }
    Err(DocError::bad("批注必须提供 rect、quads 或 points 几何坐标"))
}

fn extractLineEndpoints(strokes: &[Vec<(f32, f32)>], pdfRect: [f32; 4]) -> ((f32, f32), (f32, f32)) {
    if let Some(firstStroke) = strokes.first()
        && firstStroke.len() >= 2
    {
        return (firstStroke[0], *firstStroke.last().unwrap());
    }
    ((pdfRect[0], pdfRect[1]), (pdfRect[2], pdfRect[3]))
}

#[allow(clippy::too_many_arguments)]
fn buildAnnotationAppearance(
    inc: &mut IncrementalDocument,
    kind: PdfAnnotKind,
    pdfRect: [f32; 4],
    pdfQuads: &[[f32; 8]],
    pdfStrokes: &[Vec<(f32, f32)>],
    color: [f32; 3],
    opacity: f32,
    borderWidth: f32,
    fontSizePt: f32,
    content: Option<&str>,
    imageBase64: Option<&str>,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) -> Result<ObjectId, DocError> {
    let w = (pdfRect[2] - pdfRect[0]).abs().max(1.0);
    let h = (pdfRect[3] - pdfRect[1]).abs().max(1.0);
    let r = color[0].clamp(0.0, 1.0);
    let g = color[1].clamp(0.0, 1.0);
    let b = color[2].clamp(0.0, 1.0);

    let mut gsDict = Dictionary::new();
    gsDict.set("Type", Object::Name(b"ExtGState".to_vec()));
    gsDict.set("ca", Object::Real(opacity));
    gsDict.set("CA", Object::Real(opacity));
    if kind == PdfAnnotKind::Highlight {
        gsDict.set("BM", Object::Name(b"Multiply".to_vec()));
    }
    let gsId = inc.new_document.add_object(Object::Dictionary(gsDict));

    let mut resDict = Dictionary::new();
    resDict.set(
        "ExtGState",
        Object::Dictionary(Dictionary::from_iter(vec![("GS0", Object::Reference(gsId))])),
    );

    let mut ops = Vec::<u8>::new();
    ops.extend_from_slice(b"q /GS0 gs\n");

    let [rx0, ry0, _, _] = pdfRect;
    match kind {
        PdfAnnotKind::Highlight => {
            ops.extend_from_slice(format!("{r:.4} {g:.4} {b:.4} rg\n").as_bytes());
            if pdfQuads.is_empty() {
                ops.extend_from_slice(format!("0 0 {w:.2} {h:.2} re f\n").as_bytes());
            } else {
                for q in pdfQuads {
                    let cmd = format!(
                        "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h f\n",
                        q[0] - rx0,
                        q[1] - ry0,
                        q[2] - rx0,
                        q[3] - ry0,
                        q[6] - rx0,
                        q[7] - ry0,
                        q[4] - rx0,
                        q[5] - ry0
                    );
                    ops.extend_from_slice(cmd.as_bytes());
                }
            }
        }
        PdfAnnotKind::Underline => {
            ops.extend_from_slice(format!("{r:.4} {g:.4} {b:.4} RG 1.2 w\n").as_bytes());
            if pdfQuads.is_empty() {
                ops.extend_from_slice(format!("0 1.2 m {w:.2} 1.2 l S\n").as_bytes());
            } else {
                for q in pdfQuads {
                    let cmd = format!(
                        "{:.2} {:.2} m {:.2} {:.2} l S\n",
                        q[4] - rx0,
                        q[5] - ry0 + 1.0,
                        q[6] - rx0,
                        q[7] - ry0 + 1.0
                    );
                    ops.extend_from_slice(cmd.as_bytes());
                }
            }
        }
        PdfAnnotKind::Strikeout => {
            ops.extend_from_slice(format!("{r:.4} {g:.4} {b:.4} RG 1.2 w\n").as_bytes());
            if pdfQuads.is_empty() {
                let midY = h * 0.5;
                ops.extend_from_slice(format!("0 {midY:.2} m {w:.2} {midY:.2} l S\n").as_bytes());
            } else {
                for q in pdfQuads {
                    let sx = ((q[0] + q[4]) * 0.5) - rx0;
                    let sy = ((q[1] + q[5]) * 0.5) - ry0;
                    let ex = ((q[2] + q[6]) * 0.5) - rx0;
                    let ey = ((q[3] + q[7]) * 0.5) - ry0;
                    ops.extend_from_slice(format!("{sx:.2} {sy:.2} m {ex:.2} {ey:.2} l S\n").as_bytes());
                }
            }
        }
        PdfAnnotKind::Ink => {
            ops.extend_from_slice(
                format!("{r:.4} {g:.4} {b:.4} RG {borderWidth:.2} w 1 J 1 j\n").as_bytes(),
            );
            for stroke in pdfStrokes {
                if stroke.is_empty() {
                    continue;
                }
                let local: Vec<(f32, f32)> = stroke.iter().map(|&(x, y)| (x - rx0, y - ry0)).collect();
                emitSmoothInkStroke(&local, &mut ops);
            }
        }
        PdfAnnotKind::Rect => {
            let half = borderWidth * 0.5;
            ops.extend_from_slice(
                format!(
                    "{r:.4} {g:.4} {b:.4} RG {borderWidth:.2} w {half:.2} {half:.2} {:.2} {:.2} re S\n",
                    (w - borderWidth).max(1.0),
                    (h - borderWidth).max(1.0)
                )
                .as_bytes(),
            );
        }
        PdfAnnotKind::Ellipse => {
            let cx = w * 0.5;
            let cy = h * 0.5;
            let rx = ((w - borderWidth) * 0.5).max(0.5);
            let ry = ((h - borderWidth) * 0.5).max(0.5);
            let k = 0.5522848f32;
            let kx = rx * k;
            let ky = ry * k;
            let cmd = format!(
                "{r:.4} {g:.4} {b:.4} RG {borderWidth:.2} w \
                 {:.2} {:.2} m \
                 {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c \
                 {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c \
                 {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c \
                 {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c S\n",
                cx + rx, cy,
                cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry,
                cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy,
                cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry,
                cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy
            );
            ops.extend_from_slice(cmd.as_bytes());
        }
        PdfAnnotKind::Line => {
            let (p0, p1) = extractLineEndpoints(pdfStrokes, pdfRect);
            ops.extend_from_slice(
                format!(
                    "{r:.4} {g:.4} {b:.4} RG {borderWidth:.2} w 1 J {:.2} {:.2} m {:.2} {:.2} l S\n",
                    p0.0 - rx0,
                    p0.1 - ry0,
                    p1.0 - rx0,
                    p1.1 - ry0
                )
                .as_bytes(),
            );
        }
        PdfAnnotKind::Note => {
            // 绘制标准便签图标（圆角填充块 + 文本线条）
            let cmd = format!(
                "{r:.4} {g:.4} {b:.4} rg 0.35 0.25 0.05 RG 1.0 w \
                 1 1 {:.2} {:.2} re B \
                 {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} m {:.2} {:.2} l S\n",
                (w - 2.0).max(4.0),
                (h - 2.0).max(4.0),
                w * 0.22,
                h * 0.65,
                w * 0.78,
                h * 0.65,
                w * 0.22,
                h * 0.38,
                w * 0.68,
                h * 0.38,
            );
            ops.extend_from_slice(cmd.as_bytes());
        }
        PdfAnnotKind::FreeText => {
            // 淡白半透底 + 细框 + 矢量 Unicode 文字
            ops.extend_from_slice(
                format!(
                    "1 1 1 rg {r:.4} {g:.4} {b:.4} RG 0.8 w 0.5 0.5 {:.2} {:.2} re B\n",
                    (w - 1.0).max(2.0),
                    (h - 1.0).max(2.0)
                )
                .as_bytes(),
            );
            if let Some(txt) = content.map(str::trim).filter(|s| !s.is_empty()) {
                let pad = 4.0f32;
                let (textOps, _) = renderUnicodeTextToPdfOps(
                    txt,
                    pad,
                    (h - pad).max(fontSizePt),
                    (w - pad * 2.0).max(fontSizePt),
                    fontSizePt,
                    color,
                    None,
                    fontProvider,
                    shaper,
                );
                ops.extend_from_slice(&textOps);
            }
        }
        PdfAnnotKind::Stamp => {
            if let Some(b64) = imageBase64.filter(|s| !s.trim().is_empty()) {
                let (imgId, _, _) = decodeImageToPdfXObject(inc, b64)?;
                resDict.set(
                    "XObject",
                    Object::Dictionary(Dictionary::from_iter(vec![("Im0", Object::Reference(imgId))])),
                );
                ops.extend_from_slice(format!("q {w:.2} 0 0 {h:.2} 0 0 cm /Im0 Do Q\n").as_bytes());
            } else {
                // 文字印章：双边框 + 居中文字
                ops.extend_from_slice(
                    format!(
                        "{r:.4} {g:.4} {b:.4} RG 2.0 w 1.5 1.5 {:.2} {:.2} re S\n",
                        (w - 3.0).max(4.0),
                        (h - 3.0).max(4.0)
                    )
                    .as_bytes(),
                );
                let label = content
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("已审阅");
                let stampSize = (h * 0.45).clamp(10.0, fontSizePt.max(18.0));
                let (textOps, _) = renderUnicodeTextToPdfOps(
                    label,
                    4.0,
                    h * 0.72,
                    (w - 8.0).max(12.0),
                    stampSize,
                    color,
                    Some((w - 8.0).max(12.0)),
                    fontProvider,
                    shaper,
                );
                ops.extend_from_slice(&textOps);
            }
        }
    }

    ops.extend_from_slice(b"Q\n");

    let mut formDict = Dictionary::new();
    formDict.set("Type", Object::Name(b"XObject".to_vec()));
    formDict.set("Subtype", Object::Name(b"Form".to_vec()));
    formDict.set(
        "BBox",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(w),
            Object::Real(h),
        ]),
    );
    formDict.set("Resources", Object::Dictionary(resDict));
    let stream = makeCompressedStream(formDict, &ops);
    Ok(inc.new_document.add_object(Object::Stream(stream)))
}

/// Catmull-Rom 转平滑三次 Bezier 墨迹曲线（`docs/codaDocsPdfDesign.md` §4.5）。
fn emitSmoothInkStroke(pts: &[(f32, f32)], out: &mut Vec<u8>) {
    if pts.len() == 1 {
        let (x, y) = pts[0];
        out.extend_from_slice(format!("{x:.2} {y:.2} m {:.2} {:.2} l S\n", x + 0.5, y + 0.5).as_bytes());
        return;
    }
    out.extend_from_slice(format!("{:.2} {:.2} m ", pts[0].0, pts[0].1).as_bytes());
    if pts.len() == 2 {
        out.extend_from_slice(format!("{:.2} {:.2} l S\n", pts[1].0, pts[1].1).as_bytes());
        return;
    }
    for i in 0..pts.len() - 1 {
        let p0 = if i == 0 { pts[0] } else { pts[i - 1] };
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = if i + 2 < pts.len() { pts[i + 2] } else { p2 };
        let c1x = p1.0 + (p2.0 - p0.0) / 6.0;
        let c1y = p1.1 + (p2.1 - p0.1) / 6.0;
        let c2x = p2.0 - (p3.0 - p1.0) / 6.0;
        let c2y = p2.1 - (p3.1 - p1.1) / 6.0;
        out.extend_from_slice(
            format!("{c1x:.2} {c1y:.2} {c2x:.2} {c2y:.2} {:.2} {:.2} c ", p2.0, p2.1).as_bytes(),
        );
    }
    out.extend_from_slice(b"S\n");
}

fn objectAsF32(obj: &Object) -> Option<f32> {
    match obj {
        Object::Real(f) => Some(*f),
        Object::Integer(i) => Some(*i as f32),
        _ => None,
    }
}

fn parseRgb3(arr: &[Object]) -> Option<[f32; 3]> {
    let vals: Vec<f32> = arr.iter().filter_map(objectAsF32).collect();
    match vals.as_slice() {
        [g] => Some([*g, *g, *g]),
        [r, g, b] => Some([*r, *g, *b]),
        _ => None,
    }
}

fn extractLopdfQuads(inc: &IncrementalDocument, dict: &Dictionary) -> Vec<[f32; 8]> {
    let Some(arr) = dict
        .get(b"QuadPoints")
        .ok()
        .and_then(|o| derefLatest(inc, o))
        .and_then(|o| o.as_array().ok())
    else {
        return Vec::new();
    };
    let nums: Vec<f32> = arr.iter().filter_map(objectAsF32).take(1024).collect();
    nums.as_chunks::<8>().0.to_vec()
}

fn extractLopdfStrokes(inc: &IncrementalDocument, dict: &Dictionary) -> Vec<Vec<(f32, f32)>> {
    if let Some(arr) = dict
        .get(b"InkList")
        .ok()
        .and_then(|o| derefLatest(inc, o))
        .and_then(|o| o.as_array().ok())
    {
        return arr
            .iter()
            .filter_map(|o| derefLatest(inc, o).and_then(|v| v.as_array().ok()))
            .map(|pts| {
                let nums: Vec<f32> = pts.iter().filter_map(objectAsF32).collect();
                nums.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect()
            })
            .collect();
    }
    if let Some(arr) = dict
        .get(b"L")
        .ok()
        .and_then(|o| derefLatest(inc, o))
        .and_then(|o| o.as_array().ok())
    {
        let nums: Vec<f32> = arr.iter().filter_map(objectAsF32).collect();
        if nums.len() >= 4 {
            return vec![vec![(nums[0], nums[1]), (nums[2], nums[3])]];
        }
    }
    Vec::new()
}
