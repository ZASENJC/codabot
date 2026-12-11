//! PDF AcroForm 表单字段树读取（D1 只读展示）及填写、外观流重绘与拍平（D4）。

use crate::{
    error::DocError,
    pdf::{
        annot::{pdfRectToNormalized, readPageAnnotsArray},
        outline::{buildPageIdMap, decodePdfString, dictString},
        pageOps::{
            PdfFormFillItem, appendContentStreamToPage, collectCurrentPageIds,
            encodePdfTextObject, getLatestObject, makeCompressedStream, parseRect4,
            renderUnicodeTextToPdfOps,
        },
        textLayer::NormalizedRect,
    },
    text::{HarfRustShaper, SystemFontProvider},
};
use hayro_interpret::util::TransformExt;
use hayro_syntax::{
    Pdf,
    object::{Array, Dict, Name, Object, ObjectIdentifier},
};
use lopdf::{Dictionary as LopdfDict, IncrementalDocument, Object as LopdfObj, ObjectId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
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

/// D4 AcroForm 表单增量填写与可选拍平（`docs/codaDocsPdfDesign.md` §4.2、`CDP-D7`）。
pub fn applyFormFillToIncremental(
    inc: &mut IncrementalDocument,
    items: &[PdfFormFillItem],
    flatten: bool,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) -> Result<Vec<String>, DocError> {
    if items.is_empty() && !flatten {
        return Err(DocError::bad("formFill 必须提供至少一个待填写字段或启用 flatten"));
    }

    let rootId = inc
        .new_document
        .trailer
        .get(b"Root")
        .or_else(|_| inc.get_prev_documents().trailer.get(b"Root"))
        .and_then(LopdfObj::as_reference)
        .map_err(|_| DocError::new(400, "MALFORMED", "PDF 缺少 Catalog 根对象"))?;
    let acroFormId = match getLatestObject(inc, rootId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"AcroForm").ok())
    {
        Some(LopdfObj::Reference(id)) => Some(*id),
        Some(LopdfObj::Dictionary(_)) => None,
        _ => return Err(DocError::bad("该 PDF 不包含可填写的 AcroForm 表单")),
    };

    let pageIds = collectCurrentPageIds(inc)?;
    let fieldIndex = indexLopdfFormFields(inc, rootId, acroFormId);
    let mut affected = Vec::new();
    let mut touchedFieldIds: Vec<ObjectId> = Vec::new();

    for item in items {
        let Some(entry) = findFieldEntry(&fieldIndex, &item.fieldId) else {
            return Err(DocError::notFound(format!("未找到表单字段：{}", item.fieldId)));
        };
        if entry.readOnly {
            return Err(DocError::forbidden(format!(
                "表单字段「{}」为只读状态，禁止修改",
                entry.name
            )));
        }
        if entry.kind == PdfFormFieldKind::Signature {
            return Err(DocError::forbidden("数字签名字段不支持通过表单填写修改"));
        }

        inc.opt_clone_object_to_new_document(entry.fieldObjId)
            .map_err(|_| DocError::bad("克隆表单字段对象失败"))?;

        match entry.kind {
            PdfFormFieldKind::Text | PdfFormFieldKind::Choice | PdfFormFieldKind::Unknown => {
                let textVal = jsonValueToFormString(&item.value);
                if let Ok(dict) = inc
                    .new_document
                    .get_object_mut(entry.fieldObjId)
                    .and_then(LopdfObj::as_dict_mut)
                {
                    dict.set("V", encodePdfTextObject(&textVal));
                }
                for &widgetId in &entry.widgetObjIds {
                    regenerateTextWidgetAppearance(inc, widgetId, &textVal, fontProvider, shaper)?;
                }
            }
            PdfFormFieldKind::Checkbox => {
                let checked = match &item.value {
                    Value::Bool(b) => *b,
                    Value::String(s) => {
                        let low = s.trim().to_ascii_lowercase();
                        !low.is_empty() && low != "off" && low != "false" && low != "0" && low != "no"
                    }
                    Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
                    _ => false,
                };
                let onState = discoverCheckboxOnState(inc, entry.fieldObjId, &entry.widgetObjIds);
                let stateName = if checked { onState } else { "Off".to_owned() };
                if let Ok(dict) = inc
                    .new_document
                    .get_object_mut(entry.fieldObjId)
                    .and_then(LopdfObj::as_dict_mut)
                {
                    dict.set("V", LopdfObj::Name(stateName.as_bytes().to_vec()));
                    if entry.widgetObjIds.contains(&entry.fieldObjId) {
                        dict.set("AS", LopdfObj::Name(stateName.as_bytes().to_vec()));
                    }
                }
                for &widgetId in &entry.widgetObjIds {
                    inc.opt_clone_object_to_new_document(widgetId)
                        .map_err(|_| DocError::bad("克隆复选框控件失败"))?;
                    regenerateCheckboxAppearance(inc, widgetId, checked, &stateName)?;
                }
            }
            PdfFormFieldKind::Radio => {
                let selected = jsonValueToFormString(&item.value);
                let targetName = if selected.trim().is_empty() {
                    "Off".to_owned()
                } else {
                    selected.trim().to_owned()
                };
                if let Ok(dict) = inc
                    .new_document
                    .get_object_mut(entry.fieldObjId)
                    .and_then(LopdfObj::as_dict_mut)
                {
                    dict.set("V", LopdfObj::Name(targetName.as_bytes().to_vec()));
                }
                for &widgetId in &entry.widgetObjIds {
                    let kidOn = discoverSingleWidgetOnState(inc, widgetId);
                    let isSelected = targetName != "Off" && kidOn == targetName;
                    let asVal = if isSelected {
                        targetName.clone()
                    } else {
                        "Off".to_owned()
                    };
                    inc.opt_clone_object_to_new_document(widgetId)
                        .map_err(|_| DocError::bad("克隆单选框控件失败"))?;
                    regenerateRadioAppearance(inc, widgetId, isSelected, &asVal)?;
                }
            }
            PdfFormFieldKind::Button | PdfFormFieldKind::Signature => {}
        }

        touchedFieldIds.push(entry.fieldObjId);
        affected.push(format!("field:{}", entry.fieldId));
    }

    // 拍平：将全部受影响（若 items 为空则为全部非签名字段）的控件外观流画进页面内容流，并从页面 /Annots 与 /AcroForm /Fields 移除
    if flatten {
        let flattenEntries: Vec<&IndexedFormField> = if touchedFieldIds.is_empty() {
            fieldIndex
                .iter()
                .filter(|f| f.kind != PdfFormFieldKind::Signature && f.kind != PdfFormFieldKind::Button)
                .collect()
        } else {
            fieldIndex
                .iter()
                .filter(|f| touchedFieldIds.contains(&f.fieldObjId))
                .collect()
        };

        let mut removedWidgets: HashSet<ObjectId> = HashSet::new();
        let mut removedFields: HashSet<ObjectId> = HashSet::new();
        for entry in flattenEntries {
            removedFields.insert(entry.fieldObjId);
            for &widgetId in &entry.widgetObjIds {
                removedWidgets.insert(widgetId);
                if let Some(pageId) = resolveWidgetPageId(inc, widgetId, &pageIds) {
                    paintWidgetAppearanceOntoPage(inc, pageId, widgetId)?;
                }
            }
        }

        for &pageId in &pageIds {
            let annots = readPageAnnotsArray(inc, pageId);
            let before = annots.len();
            let remaining: Vec<LopdfObj> = annots
                .into_iter()
                .filter(|a| !a.as_reference().is_ok_and(|id| removedWidgets.contains(&id)))
                .collect();
            if remaining.len() != before {
                inc.opt_clone_object_to_new_document(pageId)
                    .map_err(|_| DocError::bad("拍平表单时克隆页面失败"))?;
                if let Ok(pageDict) = inc
                    .new_document
                    .get_object_mut(pageId)
                    .and_then(LopdfObj::as_dict_mut)
                {
                    pageDict.set("Annots", LopdfObj::Array(remaining));
                }
            }
        }

        // 从 /AcroForm /Fields 移除已拍平字段
        if let Some(afId) = acroFormId {
            inc.opt_clone_object_to_new_document(afId)
                .map_err(|_| DocError::bad("拍平表单时克隆 AcroForm 失败"))?;
            if let Ok(afDict) = inc
                .new_document
                .get_object_mut(afId)
                .and_then(LopdfObj::as_dict_mut)
                && let Ok(LopdfObj::Array(fields)) = afDict.get(b"Fields").cloned()
            {
                let nextFields: Vec<LopdfObj> = fields
                    .into_iter()
                    .filter(|f| !f.as_reference().is_ok_and(|id| removedFields.contains(&id)))
                    .collect();
                afDict.set("Fields", LopdfObj::Array(nextFields));
            }
        }
        affected.push("form:flattened".to_owned());
    }

    Ok(affected)
}

#[derive(Clone)]
struct IndexedFormField {
    fieldId: String,
    name: String,
    fieldObjId: ObjectId,
    widgetObjIds: Vec<ObjectId>,
    kind: PdfFormFieldKind,
    readOnly: bool,
}

fn indexLopdfFormFields(
    inc: &IncrementalDocument,
    rootId: ObjectId,
    acroFormId: Option<ObjectId>,
) -> Vec<IndexedFormField> {
    let acroDict = match acroFormId {
        Some(id) => getLatestObject(inc, id).and_then(|o| o.as_dict().ok()),
        None => getLatestObject(inc, rootId)
            .and_then(|o| o.as_dict().ok())
            .and_then(|d| d.get(b"AcroForm").ok())
            .and_then(|o| o.as_dict().ok()),
    };
    let Some(acroDict) = acroDict else {
        return Vec::new();
    };
    let fieldsArr = match acroDict.get(b"Fields") {
        Ok(LopdfObj::Array(a)) => a.clone(),
        Ok(LopdfObj::Reference(r)) => getLatestObject(inc, *r)
            .and_then(|o| o.as_array().ok())
            .cloned()
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    let mut visited = HashSet::new();
    let mut out = Vec::new();
    for item in fieldsArr {
        if let Ok(fid) = item.as_reference() {
            walkLopdfField(inc, fid, "", None, 0, 0, &mut visited, &mut out);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn walkLopdfField(
    inc: &IncrementalDocument,
    objId: ObjectId,
    parentName: &str,
    inheritedFt: Option<&str>,
    inheritedFf: u32,
    depth: usize,
    visited: &mut HashSet<ObjectId>,
    out: &mut Vec<IndexedFormField>,
) {
    if depth >= maxFormDepth || out.len() >= maxFormFields || !visited.insert(objId) {
        return;
    }
    let Some(dict) = getLatestObject(inc, objId).and_then(|o| o.as_dict().ok()) else {
        return;
    };
    let partial = dict
        .get(b"T")
        .ok()
        .and_then(|o| o.as_str().ok())
        .map(decodePdfString)
        .unwrap_or_default();
    let fullName = match (parentName.is_empty(), partial.is_empty()) {
        (true, true) => String::new(),
        (true, false) => partial,
        (false, true) => parentName.to_owned(),
        (false, false) => format!("{parentName}.{partial}"),
    };
    let ownFt = dict
        .get(b"FT")
        .ok()
        .and_then(|o| o.as_name().ok())
        .map(|n| String::from_utf8_lossy(n).to_string());
    let effectiveFt = ownFt.as_deref().or(inheritedFt);
    let ff = dict
        .get(b"Ff")
        .ok()
        .and_then(|o| o.as_i64().ok())
        .map(|v| v.max(0) as u32)
        .unwrap_or(inheritedFf);

    let kidIds: Vec<ObjectId> = match dict.get(b"Kids") {
        Ok(LopdfObj::Array(a)) => a.iter().filter_map(|o| o.as_reference().ok()).collect(),
        Ok(LopdfObj::Reference(r)) => getLatestObject(inc, *r)
            .and_then(|o| o.as_array().ok())
            .map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let hasSubFields = kidIds.iter().any(|&kid| {
        getLatestObject(inc, kid)
            .and_then(|o| o.as_dict().ok())
            .is_some_and(|d| d.has(b"T") || d.has(b"Kids"))
    });
    if !kidIds.is_empty() && hasSubFields {
        for kid in kidIds {
            walkLopdfField(
                inc,
                kid,
                &fullName,
                effectiveFt,
                ff,
                depth + 1,
                visited,
                out,
            );
        }
        return;
    }

    let widgetObjIds = if dict.has(b"Rect") {
        vec![objId]
    } else if !kidIds.is_empty() {
        kidIds
    } else {
        vec![objId]
    };
    let fieldId = format!("f_{}", objId.0);
    let name = if fullName.is_empty() {
        fieldId.clone()
    } else {
        fullName
    };
    out.push(IndexedFormField {
        fieldId,
        name,
        fieldObjId: objId,
        widgetObjIds,
        kind: classifyFieldKind(effectiveFt, ff),
        readOnly: (ff & 1) != 0,
    });
}

fn findFieldEntry<'a>(
    fields: &'a [IndexedFormField],
    query: &str,
) -> Option<&'a IndexedFormField> {
    let q = query.trim();
    fields
        .iter()
        .find(|f| f.fieldId == q || f.name == q)
}

fn jsonValueToFormString(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => {
            if *b {
                "Yes".to_owned()
            } else {
                "Off".to_owned()
            }
        }
        other => other.to_string(),
    }
}

fn discoverSingleWidgetOnState(inc: &IncrementalDocument, widgetId: ObjectId) -> String {
    if let Some(dict) = getLatestObject(inc, widgetId).and_then(|o| o.as_dict().ok())
        && let Ok(apObj) = dict.get(b"AP")
    {
        let apDict = match apObj {
            LopdfObj::Dictionary(d) => Some(d),
            LopdfObj::Reference(r) => getLatestObject(inc, *r).and_then(|o| o.as_dict().ok()),
            _ => None,
        };
        if let Some(ap) = apDict
            && let Ok(nObj) = ap.get(b"N")
        {
            let nDict = match nObj {
                LopdfObj::Dictionary(d) => Some(d),
                LopdfObj::Reference(r) => getLatestObject(inc, *r).and_then(|o| o.as_dict().ok()),
                _ => None,
            };
            if let Some(nd) = nDict {
                for (k, _) in nd.iter() {
                    if k != b"Off" {
                        return String::from_utf8_lossy(k).to_string();
                    }
                }
            }
        }
    }
    "Yes".to_owned()
}

fn discoverCheckboxOnState(
    inc: &IncrementalDocument,
    fieldObjId: ObjectId,
    widgetObjIds: &[ObjectId],
) -> String {
    for &wid in widgetObjIds {
        let st = discoverSingleWidgetOnState(inc, wid);
        if st != "Yes" {
            return st;
        }
    }
    discoverSingleWidgetOnState(inc, fieldObjId)
}

fn regenerateTextWidgetAppearance(
    inc: &mut IncrementalDocument,
    widgetId: ObjectId,
    valueText: &str,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) -> Result<(), DocError> {
    inc.opt_clone_object_to_new_document(widgetId)
        .map_err(|_| DocError::bad("克隆表单控件失败"))?;
    let rect = getLatestObject(inc, widgetId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"Rect").ok())
        .and_then(|o| o.as_array().ok())
        .and_then(|a| parseRect4(a))
        .unwrap_or([0.0, 0.0, 120.0, 20.0]);
    let w = (rect[2] - rect[0]).abs().max(4.0);
    let h = (rect[3] - rect[1]).abs().max(4.0);
    let fontSize = (h * 0.62).clamp(8.0, 14.0);

    let mut ops = Vec::new();
    ops.extend_from_slice(b"q\n");
    if !valueText.is_empty() {
        let pad = 2.5f32;
        let topY = (h - pad).max(fontSize);
        let (textOps, _) = renderUnicodeTextToPdfOps(
            valueText,
            pad,
            topY,
            (w - pad * 2.0).max(fontSize),
            fontSize,
            [0.08, 0.09, 0.12],
            None,
            fontProvider,
            shaper,
        );
        ops.extend_from_slice(&textOps);
    }
    ops.extend_from_slice(b"Q\n");

    let mut apDict = LopdfDict::new();
    apDict.set("Type", LopdfObj::Name(b"XObject".to_vec()));
    apDict.set("Subtype", LopdfObj::Name(b"Form".to_vec()));
    apDict.set(
        "BBox",
        LopdfObj::Array(vec![
            LopdfObj::Real(0.0),
            LopdfObj::Real(0.0),
            LopdfObj::Real(w),
            LopdfObj::Real(h),
        ]),
    );
    let apId = inc
        .new_document
        .add_object(LopdfObj::Stream(makeCompressedStream(apDict, &ops)));
    if let Ok(wDict) = inc
        .new_document
        .get_object_mut(widgetId)
        .and_then(LopdfObj::as_dict_mut)
    {
        wDict.set(
            "AP",
            LopdfObj::Dictionary(LopdfDict::from_iter(vec![("N", LopdfObj::Reference(apId))])),
        );
    }
    Ok(())
}

fn regenerateCheckboxAppearance(
    inc: &mut IncrementalDocument,
    widgetId: ObjectId,
    checked: bool,
    stateName: &str,
) -> Result<(), DocError> {
    let rect = getLatestObject(inc, widgetId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"Rect").ok())
        .and_then(|o| o.as_array().ok())
        .and_then(|a| parseRect4(a))
        .unwrap_or([0.0, 0.0, 14.0, 14.0]);
    let w = (rect[2] - rect[0]).abs().max(6.0);
    let h = (rect[3] - rect[1]).abs().max(6.0);
    let ops = if checked {
        format!(
            "q 0.12 0.42 0.85 RG 1.6 w 1 J 1 j {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S Q\n",
            w * 0.2,
            h * 0.5,
            w * 0.42,
            h * 0.24,
            w * 0.82,
            h * 0.78
        )
        .into_bytes()
    } else {
        b"q Q\n".to_vec()
    };
    let mut apDict = LopdfDict::new();
    apDict.set("Type", LopdfObj::Name(b"XObject".to_vec()));
    apDict.set("Subtype", LopdfObj::Name(b"Form".to_vec()));
    apDict.set(
        "BBox",
        LopdfObj::Array(vec![
            LopdfObj::Real(0.0),
            LopdfObj::Real(0.0),
            LopdfObj::Real(w),
            LopdfObj::Real(h),
        ]),
    );
    let apId = inc
        .new_document
        .add_object(LopdfObj::Stream(makeCompressedStream(apDict, &ops)));
    if let Ok(wDict) = inc
        .new_document
        .get_object_mut(widgetId)
        .and_then(LopdfObj::as_dict_mut)
    {
        wDict.set("AS", LopdfObj::Name(stateName.as_bytes().to_vec()));
        wDict.set(
            "AP",
            LopdfObj::Dictionary(LopdfDict::from_iter(vec![(
                "N",
                LopdfObj::Dictionary(LopdfDict::from_iter(vec![(
                    stateName.as_bytes().to_vec(),
                    LopdfObj::Reference(apId),
                )])),
            )])),
        );
    }
    Ok(())
}

fn regenerateRadioAppearance(
    inc: &mut IncrementalDocument,
    widgetId: ObjectId,
    selected: bool,
    asName: &str,
) -> Result<(), DocError> {
    let rect = getLatestObject(inc, widgetId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"Rect").ok())
        .and_then(|o| o.as_array().ok())
        .and_then(|a| parseRect4(a))
        .unwrap_or([0.0, 0.0, 14.0, 14.0]);
    let w = (rect[2] - rect[0]).abs().max(6.0);
    let h = (rect[3] - rect[1]).abs().max(6.0);
    let ops = if selected {
        let cx = w * 0.5;
        let cy = h * 0.5;
        let r = (w.min(h) * 0.28).max(2.0);
        let k = r * 0.5522848;
        format!(
            "q 0.12 0.42 0.85 rg {:.2} {:.2} m \
             {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c \
             {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c \
             {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c \
             {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c f Q\n",
            cx + r, cy,
            cx + r, cy + k, cx + k, cy + r, cx, cy + r,
            cx - k, cy + r, cx - r, cy + k, cx - r, cy,
            cx - r, cy - k, cx - k, cy - r, cx, cy - r,
            cx + k, cy - r, cx + r, cy - k, cx + r, cy
        )
        .into_bytes()
    } else {
        b"q Q\n".to_vec()
    };
    let mut apDict = LopdfDict::new();
    apDict.set("Type", LopdfObj::Name(b"XObject".to_vec()));
    apDict.set("Subtype", LopdfObj::Name(b"Form".to_vec()));
    apDict.set(
        "BBox",
        LopdfObj::Array(vec![
            LopdfObj::Real(0.0),
            LopdfObj::Real(0.0),
            LopdfObj::Real(w),
            LopdfObj::Real(h),
        ]),
    );
    let apId = inc
        .new_document
        .add_object(LopdfObj::Stream(makeCompressedStream(apDict, &ops)));
    if let Ok(wDict) = inc
        .new_document
        .get_object_mut(widgetId)
        .and_then(LopdfObj::as_dict_mut)
    {
        wDict.set("AS", LopdfObj::Name(asName.as_bytes().to_vec()));
        wDict.set(
            "AP",
            LopdfObj::Dictionary(LopdfDict::from_iter(vec![(
                "N",
                LopdfObj::Dictionary(LopdfDict::from_iter(vec![(
                    asName.as_bytes().to_vec(),
                    LopdfObj::Reference(apId),
                )])),
            )])),
        );
    }
    Ok(())
}

fn resolveWidgetPageId(
    inc: &IncrementalDocument,
    widgetId: ObjectId,
    pageIds: &[ObjectId],
) -> Option<ObjectId> {
    if let Some(pRef) = getLatestObject(inc, widgetId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"P").ok())
        .and_then(|o| o.as_reference().ok())
        && pageIds.contains(&pRef)
    {
        return Some(pRef);
    }
    for &pid in pageIds {
        let annots = readPageAnnotsArray(inc, pid);
        if annots.iter().any(|a| a.as_reference().ok() == Some(widgetId)) {
            return Some(pid);
        }
    }
    None
}

fn paintWidgetAppearanceOntoPage(
    inc: &mut IncrementalDocument,
    pageId: ObjectId,
    widgetId: ObjectId,
) -> Result<(), DocError> {
    let Some(wDict) = getLatestObject(inc, widgetId).and_then(|o| o.as_dict().ok()) else {
        return Ok(());
    };
    let Some(rect) = wDict
        .get(b"Rect")
        .ok()
        .and_then(|o| o.as_array().ok())
        .and_then(|a| parseRect4(a))
    else {
        return Ok(());
    };
    let asName = wDict
        .get(b"AS")
        .ok()
        .and_then(|o| o.as_name().ok())
        .map(|n| n.to_vec());

    let apStreamId = wDict.get(b"AP").ok().and_then(|apObj| {
        let apDict = match apObj {
            LopdfObj::Dictionary(d) => Some(d),
            LopdfObj::Reference(r) => getLatestObject(inc, *r).and_then(|o| o.as_dict().ok()),
            _ => None,
        }?;
        match apDict.get(b"N").ok()? {
            LopdfObj::Reference(r) => match getLatestObject(inc, *r) {
                Some(LopdfObj::Stream(_)) => Some(*r),
                Some(LopdfObj::Dictionary(sub)) => asName
                    .as_deref()
                    .and_then(|k| sub.get(k).ok())
                    .and_then(|o| o.as_reference().ok()),
                _ => None,
            },
            LopdfObj::Dictionary(sub) => asName
                .as_deref()
                .and_then(|k| sub.get(k).ok())
                .and_then(|o| o.as_reference().ok()),
            _ => None,
        }
    });
    let Some(formId) = apStreamId else {
        return Ok(());
    };

    let x0 = rect[0].min(rect[2]);
    let y0 = rect[1].min(rect[3]);
    let xName = format!("CodaFrm{}", widgetId.0);
    inc.add_xobject(pageId, xName.as_bytes().to_vec(), formId)
        .map_err(|_| DocError::bad("拍平表单写入页面资源失败"))?;
    let cmd = format!("q 1 0 0 1 {x0:.2} {y0:.2} cm /{xName} Do Q\n");
    appendContentStreamToPage(inc, pageId, cmd.as_bytes())
}
