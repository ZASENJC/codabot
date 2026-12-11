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
                let stateName = if checked { onState.clone() } else { "Off".to_owned() };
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
                    regenerateCheckboxAppearance(inc, widgetId, &onState, &stateName)?;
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
                    regenerateRadioAppearance(inc, widgetId, &kidOn, &asVal)?;
                }
            }
            PdfFormFieldKind::Button | PdfFormFieldKind::Signature => {}
        }

        affected.push(format!("field:{}", entry.fieldId));
    }

    // 拍平：先为缺少 /AP 的 /NeedAppearances 控件合成外观流，再画进页面内容流，最后清理 /Annots、/AcroForm /Fields 与父 /Kids
    if flatten {
        let flattenEntries: Vec<&IndexedFormField> = fieldIndex
            .iter()
            .filter(|f| f.kind != PdfFormFieldKind::Signature && f.kind != PdfFormFieldKind::Button)
            .collect();

        let mut removedWidgets: HashSet<ObjectId> = HashSet::new();
        let mut removedFields: HashSet<ObjectId> = HashSet::new();
        for entry in &flattenEntries {
            removedFields.insert(entry.fieldObjId);
            for &widgetId in &entry.widgetObjIds {
                removedWidgets.insert(widgetId);
                ensureWidgetAppearanceBeforeFlatten(
                    inc,
                    entry,
                    widgetId,
                    fontProvider,
                    shaper,
                )?;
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

        // 从 /AcroForm /Fields（支持间接/直接 AcroForm 与间接/直接 Fields 数组）及父容器 /Kids 移除已拍平字段
        pruneFlattenedFieldsFromAcroForm(inc, rootId, acroFormId, &removedFields, &removedWidgets)?;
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

fn discoverSingleWidgetOnStateOpt(inc: &IncrementalDocument, widgetId: ObjectId) -> Option<String> {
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
                        return Some(String::from_utf8_lossy(k).to_string());
                    }
                }
            }
        }
    }
    None
}

fn discoverSingleWidgetOnState(inc: &IncrementalDocument, widgetId: ObjectId) -> String {
    discoverSingleWidgetOnStateOpt(inc, widgetId).unwrap_or_else(|| "Yes".to_owned())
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
        .and_then(|o| match o {
            LopdfObj::Array(a) => parseRect4(a),
            LopdfObj::Reference(r) => getLatestObject(inc, *r)
                .and_then(|v| v.as_array().ok())
                .and_then(|a| parseRect4(a)),
            _ => None,
        })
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
    onState: &str,
    activeState: &str,
) -> Result<(), DocError> {
    let rect = getLatestObject(inc, widgetId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"Rect").ok())
        .and_then(|o| match o {
            LopdfObj::Array(a) => parseRect4(a),
            LopdfObj::Reference(r) => getLatestObject(inc, *r)
                .and_then(|v| v.as_array().ok())
                .and_then(|a| parseRect4(a)),
            _ => None,
        })
        .unwrap_or([0.0, 0.0, 14.0, 14.0]);
    let w = (rect[2] - rect[0]).abs().max(6.0);
    let h = (rect[3] - rect[1]).abs().max(6.0);
    let onOps = format!(
        "q 0.12 0.42 0.85 RG 1.6 w 1 J 1 j {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S Q\n",
        w * 0.2,
        h * 0.5,
        w * 0.42,
        h * 0.24,
        w * 0.82,
        h * 0.78
    )
    .into_bytes();
    let offOps = b"q Q\n".to_vec();
    let makeStreamDict = || {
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
        apDict
    };
    let onApId = inc
        .new_document
        .add_object(LopdfObj::Stream(makeCompressedStream(makeStreamDict(), &onOps)));
    let offApId = inc
        .new_document
        .add_object(LopdfObj::Stream(makeCompressedStream(makeStreamDict(), &offOps)));
    let effectiveOn = if onState.is_empty() || onState == "Off" {
        if !activeState.is_empty() && activeState != "Off" {
            activeState
        } else {
            "Yes"
        }
    } else {
        onState
    };
    let mut nDict = LopdfDict::new();
    nDict.set(effectiveOn.as_bytes().to_vec(), LopdfObj::Reference(onApId));
    if !activeState.is_empty() && activeState != "Off" && activeState != effectiveOn {
        nDict.set(activeState.as_bytes().to_vec(), LopdfObj::Reference(onApId));
    }
    nDict.set("Off", LopdfObj::Reference(offApId));
    if let Ok(wDict) = inc
        .new_document
        .get_object_mut(widgetId)
        .and_then(LopdfObj::as_dict_mut)
    {
        wDict.set("AS", LopdfObj::Name(activeState.as_bytes().to_vec()));
        wDict.set(
            "AP",
            LopdfObj::Dictionary(LopdfDict::from_iter(vec![(
                "N",
                LopdfObj::Dictionary(nDict),
            )])),
        );
    }
    Ok(())
}

fn regenerateRadioAppearance(
    inc: &mut IncrementalDocument,
    widgetId: ObjectId,
    onState: &str,
    activeState: &str,
) -> Result<(), DocError> {
    let rect = getLatestObject(inc, widgetId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"Rect").ok())
        .and_then(|o| match o {
            LopdfObj::Array(a) => parseRect4(a),
            LopdfObj::Reference(r) => getLatestObject(inc, *r)
                .and_then(|v| v.as_array().ok())
                .and_then(|a| parseRect4(a)),
            _ => None,
        })
        .unwrap_or([0.0, 0.0, 14.0, 14.0]);
    let w = (rect[2] - rect[0]).abs().max(6.0);
    let h = (rect[3] - rect[1]).abs().max(6.0);
    let cx = w * 0.5;
    let cy = h * 0.5;
    let r = (w.min(h) * 0.28).max(2.0);
    let k = r * 0.5522848;
    let onOps = format!(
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
    .into_bytes();
    let offOps = b"q Q\n".to_vec();
    let makeStreamDict = || {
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
        apDict
    };
    let onApId = inc
        .new_document
        .add_object(LopdfObj::Stream(makeCompressedStream(makeStreamDict(), &onOps)));
    let offApId = inc
        .new_document
        .add_object(LopdfObj::Stream(makeCompressedStream(makeStreamDict(), &offOps)));
    let effectiveOn = if onState.is_empty() || onState == "Off" {
        if !activeState.is_empty() && activeState != "Off" {
            activeState
        } else {
            "Yes"
        }
    } else {
        onState
    };
    let mut nDict = LopdfDict::new();
    nDict.set(effectiveOn.as_bytes().to_vec(), LopdfObj::Reference(onApId));
    if !activeState.is_empty() && activeState != "Off" && activeState != effectiveOn {
        nDict.set(activeState.as_bytes().to_vec(), LopdfObj::Reference(onApId));
    }
    nDict.set("Off", LopdfObj::Reference(offApId));
    if let Ok(wDict) = inc
        .new_document
        .get_object_mut(widgetId)
        .and_then(LopdfObj::as_dict_mut)
    {
        wDict.set("AS", LopdfObj::Name(activeState.as_bytes().to_vec()));
        wDict.set(
            "AP",
            LopdfObj::Dictionary(LopdfDict::from_iter(vec![(
                "N",
                LopdfObj::Dictionary(nDict),
            )])),
        );
    }
    Ok(())
}

fn resolveWidgetAppearanceStreamId(inc: &IncrementalDocument, widgetId: ObjectId) -> Option<ObjectId> {
    let wDict = getLatestObject(inc, widgetId).and_then(|o| o.as_dict().ok())?;
    let asName = wDict
        .get(b"AS")
        .ok()
        .and_then(|o| o.as_name().ok())
        .map(|n| n.to_vec());
    let apObj = wDict.get(b"AP").ok()?;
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
}

/// 拍平前为缺少 `/AP /N` 外观流的 `/NeedAppearances` 控件从当前 `/V`/`/AS` 补建外观，避免拍平后内容消失。
fn ensureWidgetAppearanceBeforeFlatten(
    inc: &mut IncrementalDocument,
    entry: &IndexedFormField,
    widgetId: ObjectId,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) -> Result<(), DocError> {
    if resolveWidgetAppearanceStreamId(inc, widgetId).is_some() {
        return Ok(());
    }
    let fieldValObj = getLatestObject(inc, entry.fieldObjId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"V").ok())
        .cloned();
    let widgetAs = getLatestObject(inc, widgetId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"AS").ok())
        .and_then(|o| o.as_name().ok())
        .map(|n| String::from_utf8_lossy(n).to_string());

    match entry.kind {
        PdfFormFieldKind::Text | PdfFormFieldKind::Choice | PdfFormFieldKind::Unknown => {
            let textVal = match fieldValObj {
                Some(LopdfObj::String(raw, _)) => decodePdfString(&raw),
                Some(LopdfObj::Name(raw)) => String::from_utf8_lossy(&raw).to_string(),
                _ => String::new(),
            };
            if !textVal.is_empty() {
                regenerateTextWidgetAppearance(inc, widgetId, &textVal, fontProvider, shaper)?;
            }
        }
        PdfFormFieldKind::Checkbox => {
            let active = widgetAs
                .or_else(|| {
                    fieldValObj
                        .as_ref()
                        .and_then(|o| o.as_name().ok())
                        .map(|n| String::from_utf8_lossy(n).to_string())
                })
                .unwrap_or_else(|| "Off".to_owned());
            let onState = if !active.is_empty() && active != "Off" {
                active.clone()
            } else {
                discoverCheckboxOnState(inc, entry.fieldObjId, &entry.widgetObjIds)
            };
            inc.opt_clone_object_to_new_document(widgetId)
                .map_err(|_| DocError::bad("拍平复选框时克隆控件失败"))?;
            regenerateCheckboxAppearance(inc, widgetId, &onState, &active)?;
        }
        PdfFormFieldKind::Radio => {
            let discoveredOn = discoverSingleWidgetOnStateOpt(inc, widgetId);
            let fieldValName = fieldValObj
                .as_ref()
                .and_then(|o| o.as_name().ok())
                .map(|n| String::from_utf8_lossy(n).to_string());
            // 若父字段带 /Opt（ISO 32000-1 §12.7.4.2.3），按控件下标取对应导出名（含按数字下标命名的 /V）
            let widgetPos = entry.widgetObjIds.iter().position(|&id| id == widgetId);
            let optOn = widgetPos.and_then(|idx| {
                let fDict = getLatestObject(inc, entry.fieldObjId)?.as_dict().ok()?;
                let optObj = fDict.get(b"Opt").ok()?;
                let optArr = match optObj {
                    LopdfObj::Array(a) => Some(a),
                    LopdfObj::Reference(r) => getLatestObject(inc, *r)?.as_array().ok(),
                    _ => None,
                }?;
                match optArr.get(idx)? {
                    LopdfObj::String(raw, _) => Some(decodePdfString(raw)),
                    LopdfObj::Name(raw) => Some(String::from_utf8_lossy(raw).to_string()),
                    _ => None,
                }
            });
            let active = if let Some(asVal) = widgetAs.filter(|s| !s.is_empty()) {
                asVal
            } else if let Some(fv) = fieldValName.filter(|s| !s.is_empty() && s != "Off") {
                let idxMatches = optOn.is_some()
                    && widgetPos.is_some_and(|idx| fv == idx.to_string());
                if discoveredOn.as_deref() == Some(fv.as_str())
                    || optOn.as_deref() == Some(fv.as_str())
                    || idxMatches
                    || (discoveredOn.is_none() && optOn.is_none() && entry.widgetObjIds.len() == 1)
                {
                    fv
                } else {
                    "Off".to_owned()
                }
            } else {
                "Off".to_owned()
            };
            let kidOn = if !active.is_empty() && active != "Off" {
                active.clone()
            } else {
                discoveredOn
                    .or(optOn)
                    .unwrap_or_else(|| "Yes".to_owned())
            };
            inc.opt_clone_object_to_new_document(widgetId)
                .map_err(|_| DocError::bad("拍平单选框时克隆控件失败"))?;
            regenerateRadioAppearance(inc, widgetId, &kidOn, &active)?;
        }
        PdfFormFieldKind::Button | PdfFormFieldKind::Signature => {}
    }
    Ok(())
}

fn pruneFlattenedFieldsFromAcroForm(
    inc: &mut IncrementalDocument,
    rootId: ObjectId,
    acroFormId: Option<ObjectId>,
    removedFields: &HashSet<ObjectId>,
    removedWidgets: &HashSet<ObjectId>,
) -> Result<(), DocError> {
    let mut removedAll: HashSet<ObjectId> = removedFields.clone();
    removedAll.extend(removedWidgets.iter().copied());

    // 1. 递归清理保留容器字段的 /Kids 数组
    let topFields: Vec<ObjectId> = {
        let acroDict = match acroFormId {
            Some(id) => getLatestObject(inc, id).and_then(|o| o.as_dict().ok()),
            None => getLatestObject(inc, rootId)
                .and_then(|o| o.as_dict().ok())
                .and_then(|d| d.get(b"AcroForm").ok())
                .and_then(|o| o.as_dict().ok()),
        };
        match acroDict.and_then(|d| d.get(b"Fields").ok()) {
            Some(LopdfObj::Array(a)) => a.iter().filter_map(|o| o.as_reference().ok()).collect(),
            Some(LopdfObj::Reference(r)) => getLatestObject(inc, *r)
                .and_then(|o| o.as_array().ok())
                .map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    };
    let mut visited = HashSet::new();
    let mut emptyContainers = HashSet::new();
    for fid in &topFields {
        pruneKidsRecursive(inc, *fid, &removedAll, &mut visited, &mut emptyContainers, 0)?;
    }
    removedAll.extend(emptyContainers);

    // 2. 更新 /AcroForm /Fields（支持间接 AcroForm、直接内联 AcroForm，以及间接/直接 Fields 数组）
    let fieldsRefId = match acroFormId {
        Some(afId) => getLatestObject(inc, afId)
            .and_then(|o| o.as_dict().ok())
            .and_then(|d| d.get(b"Fields").ok())
            .and_then(|o| o.as_reference().ok()),
        None => getLatestObject(inc, rootId)
            .and_then(|o| o.as_dict().ok())
            .and_then(|d| d.get(b"AcroForm").ok())
            .and_then(|o| o.as_dict().ok())
            .and_then(|d| d.get(b"Fields").ok())
            .and_then(|o| o.as_reference().ok()),
    };

    if let Some(fArrId) = fieldsRefId {
        inc.opt_clone_object_to_new_document(fArrId)
            .map_err(|_| DocError::bad("拍平表单时克隆 /Fields 数组失败"))?;
        if let Ok(fieldsArr) = inc
            .new_document
            .get_object_mut(fArrId)
            .and_then(LopdfObj::as_array_mut)
        {
            fieldsArr.retain(|f| !f.as_reference().is_ok_and(|id| removedAll.contains(&id)));
        }
    } else if let Some(afId) = acroFormId {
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
                .filter(|f| !f.as_reference().is_ok_and(|id| removedAll.contains(&id)))
                .collect();
            afDict.set("Fields", LopdfObj::Array(nextFields));
            afDict.remove(b"NeedAppearances");
        }
    } else {
        inc.opt_clone_object_to_new_document(rootId)
            .map_err(|_| DocError::bad("拍平表单时克隆 Catalog 失败"))?;
        if let Ok(rootDict) = inc
            .new_document
            .get_object_mut(rootId)
            .and_then(LopdfObj::as_dict_mut)
            && let Ok(afDict) = rootDict.get_mut(b"AcroForm").and_then(LopdfObj::as_dict_mut)
            && let Ok(LopdfObj::Array(fields)) = afDict.get(b"Fields").cloned()
        {
            let nextFields: Vec<LopdfObj> = fields
                .into_iter()
                .filter(|f| !f.as_reference().is_ok_and(|id| removedAll.contains(&id)))
                .collect();
            afDict.set("Fields", LopdfObj::Array(nextFields));
            afDict.remove(b"NeedAppearances");
        }
    }
    Ok(())
}

fn pruneKidsRecursive(
    inc: &mut IncrementalDocument,
    fieldId: ObjectId,
    removedAll: &HashSet<ObjectId>,
    visited: &mut HashSet<ObjectId>,
    emptyContainers: &mut HashSet<ObjectId>,
    depth: usize,
) -> Result<(), DocError> {
    if depth >= maxFormDepth || !visited.insert(fieldId) || removedAll.contains(&fieldId) {
        return Ok(());
    }
    let kidsSpec = match getLatestObject(inc, fieldId)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"Kids").ok())
    {
        Some(LopdfObj::Array(a)) => Some((None, a.clone())),
        Some(LopdfObj::Reference(r)) => getLatestObject(inc, *r)
            .and_then(|o| o.as_array().ok())
            .cloned()
            .map(|a| (Some(*r), a)),
        _ => None,
    };
    let Some((kidsRefId, kids)) = kidsSpec else {
        return Ok(());
    };
    for kid in &kids {
        if let Ok(kidId) = kid.as_reference() {
            pruneKidsRecursive(inc, kidId, removedAll, visited, emptyContainers, depth + 1)?;
        }
    }
    let nextKids: Vec<LopdfObj> = kids
        .iter()
        .filter(|k| {
            !k.as_reference()
                .is_ok_and(|id| removedAll.contains(&id) || emptyContainers.contains(&id))
        })
        .cloned()
        .collect();
    if nextKids.len() != kids.len() {
        if nextKids.is_empty() {
            emptyContainers.insert(fieldId);
        }
        if let Some(arrId) = kidsRefId {
            inc.opt_clone_object_to_new_document(arrId)
                .map_err(|_| DocError::bad("拍平表单时克隆 /Kids 数组失败"))?;
            if let Ok(arr) = inc
                .new_document
                .get_object_mut(arrId)
                .and_then(LopdfObj::as_array_mut)
            {
                *arr = nextKids;
            }
        } else {
            inc.opt_clone_object_to_new_document(fieldId)
                .map_err(|_| DocError::bad("拍平表单时克隆父字段失败"))?;
            if let Ok(fDict) = inc
                .new_document
                .get_object_mut(fieldId)
                .and_then(LopdfObj::as_dict_mut)
            {
                fDict.set("Kids", LopdfObj::Array(nextKids));
            }
        }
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
        .and_then(|o| match o {
            LopdfObj::Array(a) => parseRect4(a),
            LopdfObj::Reference(r) => getLatestObject(inc, *r)
                .and_then(|v| v.as_array().ok())
                .and_then(|a| parseRect4(a)),
            _ => None,
        })
    else {
        return Ok(());
    };
    let Some(formId) = resolveWidgetAppearanceStreamId(inc, widgetId) else {
        return Ok(());
    };

    let rx0 = rect[0].min(rect[2]);
    let ry0 = rect[1].min(rect[3]);
    let rw = (rect[2] - rect[0]).abs();
    let rh = (rect[3] - rect[1]).abs();
    if rw < 1e-3 || rh < 1e-3 {
        return Ok(());
    }

    // 依 PDF 规范 §12.5.5：将 Form XObject 的 BBox（经可选 Matrix 变换后）精确定位并缩放到 widget Rect
    let (sx, sy, dx, dy) = computeAppearanceToRectTransform(inc, formId, rx0, ry0, rw, rh);
    let xName = format!("CodaFrm{}", widgetId.0);
    crate::pdf::pageOps::addPageXObjectIncremental(inc, pageId, xName.as_bytes(), formId)?;
    let cmd = format!("q {sx:.5} 0 0 {sy:.5} {dx:.2} {dy:.2} cm /{xName} Do Q\n");
    appendContentStreamToPage(inc, pageId, cmd.as_bytes())
}

fn computeAppearanceToRectTransform(
    inc: &IncrementalDocument,
    formId: ObjectId,
    rx0: f32,
    ry0: f32,
    rw: f32,
    rh: f32,
) -> (f32, f32, f32, f32) {
    let Some(st) = getLatestObject(inc, formId).and_then(|o| o.as_stream().ok()) else {
        return (1.0, 1.0, rx0, ry0);
    };
    let bbox = st
        .dict
        .get(b"BBox")
        .ok()
        .and_then(|o| match o {
            LopdfObj::Array(a) => parseRect4(a),
            LopdfObj::Reference(r) => getLatestObject(inc, *r)
                .and_then(|v| v.as_array().ok())
                .and_then(|a| parseRect4(a)),
            _ => None,
        })
        .unwrap_or([0.0, 0.0, rw, rh]);
    let mat = st
        .dict
        .get(b"Matrix")
        .ok()
        .and_then(|o| match o {
            LopdfObj::Array(a) => parseMatrix6(a),
            LopdfObj::Reference(r) => getLatestObject(inc, *r)
                .and_then(|v| v.as_array().ok())
                .and_then(|a| parseMatrix6(a)),
            _ => None,
        })
        .unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    let corners = [
        (bbox[0], bbox[1]),
        (bbox[2], bbox[1]),
        (bbox[0], bbox[3]),
        (bbox[2], bbox[3]),
    ];
    let mut tx0 = f32::MAX;
    let mut ty0 = f32::MAX;
    let mut tx1 = f32::MIN;
    let mut ty1 = f32::MIN;
    for (x, y) in corners {
        let nx = mat[0] * x + mat[2] * y + mat[4];
        let ny = mat[1] * x + mat[3] * y + mat[5];
        tx0 = tx0.min(nx);
        ty0 = ty0.min(ny);
        tx1 = tx1.max(nx);
        ty1 = ty1.max(ny);
    }
    let tw = (tx1 - tx0).abs();
    let th = (ty1 - ty0).abs();
    if tw < 1e-3 || th < 1e-3 {
        return (1.0, 1.0, rx0, ry0);
    }
    let sx = rw / tw;
    let sy = rh / th;
    let dx = rx0 - tx0 * sx;
    let dy = ry0 - ty0 * sy;
    (sx, sy, dx, dy)
}

fn parseMatrix6(arr: &[LopdfObj]) -> Option<[f32; 6]> {
    if arr.len() < 6 {
        return None;
    }
    let toF = |o: &LopdfObj| match o {
        LopdfObj::Real(f) => Some(*f),
        LopdfObj::Integer(i) => Some(*i as f32),
        _ => None,
    };
    Some([
        toF(&arr[0])?,
        toF(&arr[1])?,
        toF(&arr[2])?,
        toF(&arr[3])?,
        toF(&arr[4])?,
        toF(&arr[5])?,
    ])
}
