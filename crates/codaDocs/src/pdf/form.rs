//! PDF AcroForm 表单字段树只读提取（D1 只读展示；D4 在此扩展填写与拍平）。

use crate::pdf::{
    annot::pdfRectToNormalized,
    outline::{buildPageIdMap, decodePdfString, dictString},
    textLayer::NormalizedRect,
};
use hayro_interpret::util::TransformExt;
use hayro_syntax::{
    Pdf,
    object::{Array, Dict, Name, Object, ObjectIdentifier},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const maxFormDepth: usize = 64;
const maxFormFields: usize = 2048;

/// AcroForm 控件类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PdfFormFieldKind {
    Text,
    Checkbox,
    Radio,
    Choice,
    Signature,
    Button,
    Unknown,
}

/// 单个表单字段的只读描述。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfFormField {
    pub fieldId: String,
    pub name: String,
    pub kind: PdfFormFieldKind,
    pub value: Option<String>,
    pub options: Vec<String>,
    pub readOnly: bool,
    pub required: bool,
    pub page: Option<u32>,
    pub rect: Option<NormalizedRect>,
}

/// 遍历 `/AcroForm /Fields` 字段树，输出全部表单字段摘要（含循环与深度保护）。
pub fn extractAcroFormFields(pdf: &Pdf) -> Vec<PdfFormField> {
    let xref = pdf.xref();
    let Some(root) = xref.get::<Dict<'_>>(xref.root_id()) else {
        return Vec::new();
    };
    let Some(acroForm) = root.get::<Dict<'_>>(b"AcroForm") else {
        return Vec::new();
    };
    let Some(fieldsArr) = acroForm.get::<Array<'_>>(b"Fields") else {
        return Vec::new();
    };

    let pageMap = buildPageIdMap(pdf);
    let mut visited = HashSet::new();
    let mut out = Vec::new();

    for field in fieldsArr.iter::<Dict<'_>>() {
        walkFieldNode(
            pdf,
            &field,
            "",
            None,
            0,
            0,
            &pageMap,
            &mut visited,
            &mut out,
        );
        if out.len() >= maxFormFields {
            break;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn walkFieldNode(
    pdf: &Pdf,
    dict: &Dict<'_>,
    parentName: &str,
    inheritedFt: Option<&str>,
    inheritedFf: u32,
    depth: usize,
    pageMap: &HashMap<ObjectIdentifier, u32>,
    visited: &mut HashSet<ObjectIdentifier>,
    out: &mut Vec<PdfFormField>,
) {
    if depth >= maxFormDepth || out.len() >= maxFormFields {
        return;
    }
    if let Some(id) = dict.obj_id()
        && !visited.insert(id)
    {
        return;
    }

    let partial = dictString(dict, b"T").unwrap_or_default();
    let fullName = match (parentName.is_empty(), partial.is_empty()) {
        (true, true) => String::new(),
        (true, false) => partial,
        (false, true) => parentName.to_owned(),
        (false, false) => format!("{parentName}.{partial}"),
    };

    let ownFt = dict.get::<Name<'_>>(b"FT").map(|n| n.as_str().to_owned());
    let effectiveFt = ownFt.as_deref().or(inheritedFt);
    let ff = dict.get::<u32>(b"Ff").unwrap_or(inheritedFf);

    let kids = dict.get::<Array<'_>>(b"Kids");
    let hasSubFields = kids.as_ref().is_some_and(|arr| {
        arr.iter::<Dict<'_>>()
            .any(|k| k.contains_key(b"T") || k.contains_key(b"Kids"))
    });

    if let Some(ref arr) = kids
        && hasSubFields
    {
        for kid in arr.iter::<Dict<'_>>() {
            walkFieldNode(
                pdf,
                &kid,
                &fullName,
                effectiveFt,
                ff,
                depth + 1,
                pageMap,
                visited,
                out,
            );
            if out.len() >= maxFormFields {
                break;
            }
        }
        return;
    }

    let kind = classifyFieldKind(effectiveFt, ff);
    let value = extractFieldValue(dict);
    let options = extractFieldOptions(dict);
    let readOnly = (ff & 1) != 0;
    let required = (ff & 2) != 0;

    // 定位该字段对应页码与归一化矩形（自身为 Widget 或取第一个 Widget 子项）
    let widget = if dict.contains_key(b"Rect") {
        Some(dict.clone())
    } else {
        kids.and_then(|arr| arr.iter::<Dict<'_>>().next())
    };
    let (page, rect) = widget
        .as_ref()
        .map(|w| resolveWidgetPlacement(pdf, w, pageMap))
        .unwrap_or((None, None));

    let fieldId = dict
        .obj_id()
        .map(|id| format!("f_{}", id.obj_number))
        .unwrap_or_else(|| format!("f_idx_{}", out.len()));

    let name = if fullName.is_empty() {
        fieldId.clone()
    } else {
        fullName
    };
    out.push(PdfFormField {
        fieldId,
        name,
        kind,
        value,
        options,
        readOnly,
        required,
        page,
        rect,
    });
}

fn classifyFieldKind(ft: Option<&str>, ff: u32) -> PdfFormFieldKind {
    match ft {
        Some("Tx") => PdfFormFieldKind::Text,
        Some("Ch") => PdfFormFieldKind::Choice,
        Some("Sig") => PdfFormFieldKind::Signature,
        Some("Btn") => {
            if (ff & (1 << 16)) != 0 {
                PdfFormFieldKind::Button
            } else if (ff & (1 << 15)) != 0 {
                PdfFormFieldKind::Radio
            } else {
                PdfFormFieldKind::Checkbox
            }
        }
        _ => PdfFormFieldKind::Unknown,
    }
}

fn extractFieldValue(dict: &Dict<'_>) -> Option<String> {
    let val = dict.get::<Object<'_>>(b"V")?;
    match val {
        Object::String(s) => Some(decodePdfString(s.as_bytes())),
        Object::Name(n) => Some(n.as_str().to_owned()),
        Object::Array(arr) => {
            let parts: Vec<String> = arr
                .iter::<Object<'_>>()
                .filter_map(|o| match o {
                    Object::String(s) => Some(decodePdfString(s.as_bytes())),
                    Object::Name(n) => Some(n.as_str().to_owned()),
                    _ => None,
                })
                .collect();
            (!parts.is_empty()).then(|| parts.join(", "))
        }
        _ => None,
    }
}

fn extractFieldOptions(dict: &Dict<'_>) -> Vec<String> {
    let Some(arr) = dict.get::<Array<'_>>(b"Opt") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr.iter::<Object<'_>>().take(128) {
        match item {
            Object::String(s) => out.push(decodePdfString(s.as_bytes())),
            Object::Array(pair) => {
                let mut iter = pair.iter::<Object<'_>>();
                let first = iter.next();
                let second = iter.next();
                let chosen = second.or(first);
                if let Some(Object::String(s)) = chosen {
                    out.push(decodePdfString(s.as_bytes()));
                }
            }
            _ => {}
        }
    }
    out
}

fn resolveWidgetPlacement(
    pdf: &Pdf,
    widget: &Dict<'_>,
    pageMap: &HashMap<ObjectIdentifier, u32>,
) -> (Option<u32>, Option<NormalizedRect>) {
    let pageNum = widget
        .get_ref(b"P")
        .and_then(|r| pageMap.get(&r.into()).copied());
    let rawRect = widget.get::<[f32; 4]>(b"Rect");
    let rect = match (pageNum, rawRect) {
        (Some(p), Some(raw)) => pdf.pages().get((p - 1) as usize).and_then(|page| {
            let (w, h) = page.render_dimensions();
            if w > 0.0 && h > 0.0 {
                let tf = page.initial_transform(true).to_kurbo();
                Some(pdfRectToNormalized(raw, tf, w, h))
            } else {
                None
            }
        }),
        _ => None,
    };
    (pageNum, rect)
}
