//! PPTX 字节区间局部写回与幻灯片增删/复制/重排维护器（`CDT-D2`、`docs/codaDocsPptDesign.md` §2.4、§3）。
//!
//! 关键保障：
//! - 只替换脏元素在原 `slideN.xml` 中的字节区间；未触碰的 `p:timing`、`p:transition`、SmartArt、
//!   图表、OLE、音视频、未知属性与扩展原样逐字节保留；
//! - 改文本 / 改变换 / 改样式 / 改表格单元 / 换图时优先原地修补目标子标签，不整页重序列化；
//! - 增删 / 复制 / 重排幻灯片时同步维护 `presentation.xml`（`p:sldIdLst`）、`presentation.xml.rels`、
//!   `[Content_Types].xml`、新增/复制幻灯片 `.rels` 与 `notesSlideN.xml`；
//! - 未改动的幻灯片与 `ppt/media/*` 不进入 `PatchPlan.replace`，由 `ZipPackage::writePatchedToStream` 原样拷贝。

use crate::{
    container::{PatchPlan, ZipPackage, normalizeOpcPartName},
    error::DocError,
    ooxml::{
        ContentTypes, DocProps, DocPropsPatch, Relationships, applyDocPropsPatchToPlan,
        opc::{localName, relsPathForPart, resolveOpcTarget},
        xmlPatch::{ByteReplacement, applyBytePatches, escapeXmlAttr, escapeXmlText},
    },
    ppt::{
        ir::{
            AddSlideElementSpec, BulletStyle, ElementKey, FillStyle, PptTableCell, PptTableRow,
            SlideElement, StrokeStyle, TextAlign, TextAnchor, TextAutofit, TextBodyIr,
            TransformEmu,
        },
        pptxReader::{
            LoadedSlide, ParsedPresentationShell, SlideSlot, imageRelType, notesSlideRelType,
            slideLayoutRelType, slideRelType,
        },
    },
};
use quick_xml::{Reader, events::Event};
use std::{
    collections::{BTreeMap, HashSet},
    io::{Read, Seek},
};

pub const slideContentType: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
pub const notesSlideContentType: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml";
pub const presentationMainContentType: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";
const vbaProjectRelType: &str =
    "http://schemas.microsoft.com/office/2006/relationships/vbaProject";

const maxEmbeddedImageBytes: usize = 16 * 1024 * 1024;

/// 校验新增/替换图片魔数，禁止 SVG/HTML 与超大文件，返回 `(扩展名, ContentType)`。
pub fn detectSafeImageMagic(bytes: &[u8]) -> Result<(&'static str, &'static str), DocError> {
    if bytes.is_empty() {
        return Err(DocError::bad("图片数据为空"));
    }
    if bytes.len() > maxEmbeddedImageBytes {
        return Err(DocError::tooLarge("单张内嵌图片超过 16 MiB 上限"));
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Ok(("png", "image/png"));
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Ok(("jpg", "image/jpeg"));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Ok(("gif", "image/gif"));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Ok(("webp", "image/webp"));
    }
    Err(DocError::bad(
        "仅支持 PNG / JPEG / GIF / WebP 位图格式，已拒绝非安全图片或 SVG/HTML",
    ))
}

/// 生成待写入 `ZipPackage::writePatchedToStream` 的完整 `PatchPlan`。
#[allow(clippy::too_many_arguments)]
pub fn buildPptPatchPlan<R: Read + Seek>(
    zip: &mut ZipPackage<R>,
    shell: &ParsedPresentationShell,
    presentationDirty: bool,
    removedParts: &HashSet<String>,
    pendingMedia: &BTreeMap<String, Vec<u8>>,
    pendingRawParts: &BTreeMap<String, Vec<u8>>,
    docProps: Option<&DocProps>,
    docPropsPatch: Option<&DocPropsPatch>,
    stripToStandardPptx: bool,
) -> Result<PatchPlan, DocError> {
    let mut plan = PatchPlan::default();

    let mut ctChanged = false;
    let mut contentTypes = zip
        .readEntry("[Content_Types].xml")?
        .map(|b| ContentTypes::parse(&b))
        .transpose()?
        .unwrap_or_default();

    // 1. 删除已移除部件
    for part in removedParts {
        plan.removePart(part)?;
        if contentTypes.removeOverride(part) {
            ctChanged = true;
        }
    }

    // 1b. 若目标为标准 .pptx 且源为 .pptm/.ppsm/.potx/.ppsx：剥离 VBA 宏并修正主文档 ContentType
    let mut presRelsForWrite = shell.presentationRels.clone();
    let mut presRelsChanged = presentationDirty;
    if stripToStandardPptx {
        let mut vbaParts: Vec<String> = Vec::new();
        presRelsForWrite.items.retain(|rel| {
            let isVba = rel.relType.eq_ignore_ascii_case(vbaProjectRelType)
                || rel.target.to_ascii_lowercase().contains("vbaproject");
            if isVba {
                if !rel.external
                    && let Ok(resolved) = resolveOpcTarget(&shell.presentationPart, &rel.target)
                {
                    vbaParts.push(resolved);
                }
                presRelsChanged = true;
                false
            } else {
                true
            }
        });
        for entry in zip.entries() {
            if entry.normalizedKey.ends_with("vbaproject.bin") {
                vbaParts.push(entry.originalName.clone());
            }
        }
        for vp in vbaParts {
            let _ = plan.removePart(&vp);
            if contentTypes.removeOverride(&vp) {
                ctChanged = true;
            }
        }
        if contentTypes.ensureOverride(&shell.presentationPart, presentationMainContentType)? {
            ctChanged = true;
        }
    }

    // 2. 写入新建或复制生成的原始部件（如新增/复制幻灯片、复制的备注与关系）
    for (part, bytes) in pendingRawParts {
        if removedParts.contains(part) {
            continue;
        }
        plan.setPart(part, bytes.clone())?;
        let partCt = if part.starts_with("ppt/slides/slide") && part.ends_with(".xml") {
            Some(slideContentType)
        } else if part.starts_with("ppt/notesSlides/notesSlide") && part.ends_with(".xml") {
            Some(notesSlideContentType)
        } else {
            None
        };
        if let Some(ct) = partCt
            && contentTypes.ensureOverride(part, ct)?
        {
            ctChanged = true;
        }
    }

    // 3. 写入新增图片媒体（ZipPackage 自动对已压缩媒体选用 Stored）
    for (mediaPart, bytes) in pendingMedia {
        plan.setPart(mediaPart, bytes.clone())?;
        if let Some((_, ext)) = mediaPart.rsplit_once('.') {
            let ct = match ext.to_ascii_lowercase().as_str() {
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "gif" => "image/gif",
                "webp" => "image/webp",
                _ => "application/octet-stream",
            };
            if contentTypes.ensureDefault(ext, ct)? {
                ctChanged = true;
            }
        }
    }

    // 4. 对每张脏幻灯片执行字节区间局部写回（未脏幻灯片不入 plan，原样 raw_copy_file！）
    let mut allocatedInPlan: HashSet<String> = HashSet::new();
    for slot in &shell.slideSlots {
        let Some(loaded) = shell.loadedSlides.get(&slot.slideId) else {
            continue;
        };
        let hasXmlChanges = !loaded.dirtyElementKeys.is_empty()
            || !loaded.deletedElementKeys.is_empty()
            || !loaded.addedElements.is_empty()
            || loaded.fullRebuildRequired;

        if hasXmlChanges {
            let patchedXml = patchSlideXmlBytes(loaded, &slot.partPath)?;
            plan.setPart(&slot.partPath, patchedXml)?;
            if contentTypes.ensureOverride(&slot.partPath, slideContentType)? {
                ctChanged = true;
            }
        }

        if loaded.relsDirty {
            let relsPart = relsPathForPart(&slot.partPath);
            plan.setPart(&relsPart, loaded.rels.toXmlBytes())?;
        }

        if loaded.notesDirty {
            let notesPart = slot.notesPart.clone().unwrap_or_else(|| {
                let picked = allocatePartNameUnique(
                    zip,
                    pendingRawParts,
                    &allocatedInPlan,
                    "ppt/notesSlides/notesSlide",
                    ".xml",
                );
                allocatedInPlan.insert(picked.to_ascii_lowercase());
                picked
            });
            let existingNotes = pendingRawParts
                .get(&notesPart)
                .cloned()
                .or_else(|| zip.readEntry(&notesPart).ok().flatten());
            let notesBytes = match existingNotes {
                Some(ref raw) => patchNotesXmlBytes(raw, &loaded.ir.notesText),
                None => buildMinimalNotesXml(&loaded.ir.notesText),
            };
            plan.setPart(&notesPart, notesBytes)?;
            if contentTypes.ensureOverride(&notesPart, notesSlideContentType)? {
                ctChanged = true;
            }
            // 若新建了备注部件，补齐反向 .rels 与幻灯片 .rels
            if existingNotes.is_none() {
                let notesRelsPart = relsPathForPart(&notesPart);
                let slideFileName = slot.partPath.rsplit('/').next().unwrap_or("slide1.xml");
                let mut nRels = Relationships::default();
                nRels.ensureInternalRelationship(slideRelType, &format!("../slides/{slideFileName}"));
                plan.setPart(&notesRelsPart, nRels.toXmlBytes())?;

                let mut sRels = loaded.rels.clone();
                let notesFileName = notesPart.rsplit('/').next().unwrap_or("notesSlide1.xml");
                if sRels.findByType(notesSlideRelType).is_none() {
                    sRels.ensureInternalRelationship(
                        notesSlideRelType,
                        &format!("../notesSlides/{notesFileName}"),
                    );
                    let slideRelsPart = relsPathForPart(&slot.partPath);
                    plan.setPart(&slideRelsPart, sRels.toXmlBytes())?;
                }
            }
        }
    }

    // 5. 若幻灯片列表变更（增删/复制/重排）或剥离宏关系，修补 presentation.xml / presentation.xml.rels
    if presentationDirty {
        let patchedPres = patchPresentationSldIdLst(&shell.presentationXml, &shell.slideSlots)?;
        plan.setPart(&shell.presentationPart, patchedPres)?;
    }
    if presRelsChanged {
        let presRelsPart = relsPathForPart(&shell.presentationPart);
        plan.setPart(&presRelsPart, presRelsForWrite.toXmlBytes())?;
    }

    // 6. 可选文档属性修补
    if let (Some(_), Some(patch)) = (docProps, docPropsPatch) {
        let _ = applyDocPropsPatchToPlan(zip, patch, &mut plan)?;
    }

    if ctChanged {
        plan.setPart("[Content_Types].xml", contentTypes.toXmlBytes())?;
    }

    Ok(plan)
}

/// 在原 `slideN.xml` 字节串上只替换脏元素 / 删除元素，并在 `</p:spTree>` 前插入新增元素。
pub(crate) fn patchSlideXmlBytes(loaded: &LoadedSlide, slidePart: &str) -> Result<Vec<u8>, DocError> {
    let raw = &loaded.rawXml;
    let mut replacements: Vec<ByteReplacement> = Vec::new();

    let mut elementByKey: BTreeMap<ElementKey, &SlideElement> = BTreeMap::new();
    for el in &loaded.ir.elements {
        elementByKey.insert(el.key(), el);
    }

    for span in &loaded.elementSpans {
        if span.byteEnd > raw.len() || span.byteStart > span.byteEnd {
            continue;
        }
        if loaded.deletedElementKeys.contains(&span.key) {
            replacements.push(ByteReplacement {
                start: span.byteStart,
                end: span.byteEnd,
                replacement: Vec::new(),
            });
        } else if loaded.dirtyElementKeys.contains(&span.key)
            && let Some(el) = elementByKey.get(&span.key)
        {
            let origSlice = &raw[span.byteStart..span.byteEnd];
            let patchedEl = patchElementXmlInPlace(origSlice, el, &loaded.rels, slidePart);
            replacements.push(ByteReplacement {
                start: span.byteStart,
                end: span.byteEnd,
                replacement: patchedEl,
            });
        }
    }

    if !loaded.addedElements.is_empty() {
        let insertAt = loaded.spTreeEndOffset.min(raw.len());
        let mut addedXml = Vec::new();
        for el in &loaded.addedElements {
            if loaded.deletedElementKeys.contains(&el.key()) {
                continue;
            }
            // 使用 ir.elements 中最新的状态（新增元素后续可能被修改过文本/位置）
            let current = elementByKey.get(&el.key()).copied().unwrap_or(el);
            addedXml.extend_from_slice(&serializeNewElementXml(current, &loaded.rels, slidePart));
        }
        if !addedXml.is_empty() {
            replacements.push(ByteReplacement {
                start: insertAt,
                end: insertAt,
                replacement: addedXml,
            });
        }
    }

    applyBytePatches(raw, &replacements)
}

/// 对原元素的 XML 片段做局部修补，保留未触碰的 `p:nvSpPr`、`p:style`、`a:effectLst`、`a:extLst` 等扩展标签。
fn patchElementXmlInPlace(
    origSlice: &[u8],
    el: &SlideElement,
    rels: &Relationships,
    slidePart: &str,
) -> Vec<u8> {
    match el {
        SlideElement::Shape {
            transform,
            geometry,
            fill,
            stroke,
            textBody,
            ..
        } => {
            let mut buf = origSlice.to_vec();
            // 1. 更新 p:spPr（原地替换 xfrm / prstGeom avLst / fill / ln，保留 effectLst 与 extLst）
            if let Some((spStart, spEnd)) = findDirectChildTagSpan(&buf, "spPr") {
                let patchedSpPr = patchSpPrXml(
                    &buf[spStart..spEnd],
                    *transform,
                    geometry,
                    fill.as_ref(),
                    stroke.as_ref(),
                );
                if let Ok(next) = applyBytePatches(
                    &buf,
                    &[ByteReplacement {
                        start: spStart,
                        end: spEnd,
                        replacement: patchedSpPr,
                    }],
                ) {
                    buf = next;
                }
            }
            // 2. 更新 p:txBody（保留原 a:bodyPr 与 a:lstStyle，仅替换段落区）
            if let Some(tb) = textBody {
                let newTxBody = if let Some((txStart, txEnd)) = findDirectChildTagSpan(&buf, "txBody")
                {
                    let patched = patchTxBodyXml(&buf[txStart..txEnd], tb);
                    applyBytePatches(
                        &buf,
                        &[ByteReplacement {
                            start: txStart,
                            end: txEnd,
                            replacement: patched,
                        }],
                    )
                    .ok()
                } else {
                    // 原形状没有 txBody，在结束标签前插入
                    let tagClose = findLastClosingTagStart(&buf).unwrap_or(buf.len());
                    let built = serializeTxBodyXml(tb, "p:txBody");
                    applyBytePatches(
                        &buf,
                        &[ByteReplacement {
                            start: tagClose,
                            end: tagClose,
                            replacement: built.into_bytes(),
                        }],
                    )
                    .ok()
                };
                if let Some(next) = newTxBody {
                    buf = next;
                }
            }
            buf
        }
        SlideElement::Image {
            transform,
            assetId,
            cropRect,
            ..
        } => {
            let mut buf = origSlice.to_vec();
            // 1. 更新位置尺寸 a:xfrm
            if let Some((xStart, xEnd)) = findAnyTagSpan(&buf, "xfrm") {
                let newXfrm = serializeXfrmXml(*transform);
                if let Ok(next) = applyBytePatches(
                    &buf,
                    &[ByteReplacement {
                        start: xStart,
                        end: xEnd,
                        replacement: newXfrm.into_bytes(),
                    }],
                ) {
                    buf = next;
                }
            }
            // 2. 更新 blip r:embed（按真实 slidePart + assetId 查 rels）
            if let Some(relId) = findRelIdForAsset(rels, slidePart, assetId)
                && let Some(patched) = replaceBlipEmbedAttr(&buf, &relId)
            {
                buf = patched;
            }
            // 3. 更新、新增或移除裁剪 a:srcRect
            if let Some(crop) = cropRect {
                let cropXml = format!(
                    r#"<a:srcRect l="{}" t="{}" r="{}" b="{}"/>"#,
                    (crop.left.clamp(0.0, 0.95) * 100_000.0).round() as i64,
                    (crop.top.clamp(0.0, 0.95) * 100_000.0).round() as i64,
                    (crop.right.clamp(0.0, 0.95) * 100_000.0).round() as i64,
                    (crop.bottom.clamp(0.0, 0.95) * 100_000.0).round() as i64,
                );
                if let Some((sStart, sEnd)) = findAnyTagSpan(&buf, "srcRect") {
                    if let Ok(next) = applyBytePatches(
                        &buf,
                        &[ByteReplacement {
                            start: sStart,
                            end: sEnd,
                            replacement: cropXml.into_bytes(),
                        }],
                    ) {
                        buf = next;
                    }
                } else if let Some((_, blipEnd)) = findAnyTagSpan(&buf, "blip")
                    && let Ok(next) = applyBytePatches(
                        &buf,
                        &[ByteReplacement {
                            start: blipEnd,
                            end: blipEnd,
                            replacement: cropXml.into_bytes(),
                        }],
                    )
                {
                    buf = next;
                }
            } else if let Some((sStart, sEnd)) = findAnyTagSpan(&buf, "srcRect")
                && let Ok(next) = applyBytePatches(
                    &buf,
                    &[ByteReplacement {
                        start: sStart,
                        end: sEnd,
                        replacement: Vec::new(),
                    }],
                )
            {
                buf = next;
            }
            buf
        }
        SlideElement::Table {
            transform,
            colWidthsEmu,
            rows,
            ..
        } => {
            let mut buf = origSlice.to_vec();
            if let Some((xStart, xEnd)) = findAnyTagSpan(&buf, "xfrm") {
                let newXfrm = serializeXfrmXmlWithTag(*transform, "p:xfrm");
                if let Ok(next) = applyBytePatches(
                    &buf,
                    &[ByteReplacement {
                        start: xStart,
                        end: xEnd,
                        replacement: newXfrm.into_bytes(),
                    }],
                ) {
                    buf = next;
                }
            }
            // 原地修补 <a:tbl> 内部的 <a:tr>/<a:tc>，保留 tblPr
            if let Some((tblStart, tblEnd)) = findAnyTagSpan(&buf, "tbl") {
                let patchedTbl = patchTableXml(&buf[tblStart..tblEnd], colWidthsEmu, rows);
                if let Ok(next) = applyBytePatches(
                    &buf,
                    &[ByteReplacement {
                        start: tblStart,
                        end: tblEnd,
                        replacement: patchedTbl,
                    }],
                ) {
                    buf = next;
                }
            }
            buf
        }
        SlideElement::Group { transform, .. } => {
            let mut buf = origSlice.to_vec();
            if let Some((grpStart, grpEnd)) = findDirectChildTagSpan(&buf, "grpSpPr") {
                let grpSlice = &buf[grpStart..grpEnd];
                if let Some((xStart, xEnd)) = findAnyTagSpan(grpSlice, "xfrm") {
                    let absStart = grpStart + xStart;
                    let absEnd = grpStart + xEnd;
                    let patchedXfrm =
                        patchGroupXfrmOffExt(&buf[absStart..absEnd], *transform);
                    if let Ok(next) = applyBytePatches(
                        &buf,
                        &[ByteReplacement {
                            start: absStart,
                            end: absEnd,
                            replacement: patchedXfrm,
                        }],
                    ) {
                        buf = next;
                    }
                }
            }
            buf
        }
        SlideElement::SmartArt { .. } | SlideElement::PreservedObject { .. } => {
            // 原生复杂对象永不重写内部 XML
            origSlice.to_vec()
        }
    }
}

fn patchSpPrXml(
    spPrSlice: &[u8],
    transform: TransformEmu,
    geometry: &crate::ppt::ir::ShapeGeometry,
    fill: Option<&FillStyle>,
    stroke: Option<&StrokeStyle>,
) -> Vec<u8> {
    // 保留 spPr 里的未知子元素（例如 a:effectLst / a:scene3d / a:sp3d / a:extLst）及原图片/图案/组填充
    let mut extras = Vec::new();
    let mut preservedBlipFill: Option<Vec<u8>> = None;
    let mut preservedOtherFill: Option<Vec<u8>> = None;
    let mut reader = Reader::from_reader(spPrSlice);
    let mut depth = 0usize;
    let mut capKind: Option<(&'static str, usize, usize)> = None;
    let isManaged = |local: &str| {
        matches!(
            local,
            "xfrm"
                | "prstGeom"
                | "custGeom"
                | "noFill"
                | "solidFill"
                | "gradFill"
                | "blipFill"
                | "pattFill"
                | "grpFill"
                | "ln"
        )
    };

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                if depth == 2 {
                    let qn = e.name();
                    let loc = localName(qn.as_ref());
                    if loc == "blipFill" {
                        capKind = Some(("blip", depth, findTagStart(spPrSlice, posBefore)));
                    } else if loc == "pattFill" || loc == "grpFill" {
                        capKind = Some(("otherFill", depth, findTagStart(spPrSlice, posBefore)));
                    } else if !isManaged(loc) {
                        capKind = Some(("extra", depth, findTagStart(spPrSlice, posBefore)));
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if depth == 1 {
                    let qn = e.name();
                    let loc = localName(qn.as_ref());
                    let start = findTagStart(spPrSlice, posBefore);
                    let end = reader.buffer_position() as usize;
                    if start < end && end <= spPrSlice.len() {
                        if loc == "blipFill" {
                            preservedBlipFill = Some(spPrSlice[start..end].to_vec());
                        } else if loc == "pattFill" || loc == "grpFill" {
                            preservedOtherFill = Some(spPrSlice[start..end].to_vec());
                        } else if !isManaged(loc) {
                            extras.extend_from_slice(&spPrSlice[start..end]);
                        }
                    }
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((kind, d, start)) = capKind
                    && depth == d
                {
                    if start < posAfter && posAfter <= spPrSlice.len() {
                        match kind {
                            "blip" => preservedBlipFill = Some(spPrSlice[start..posAfter].to_vec()),
                            "otherFill" => {
                                preservedOtherFill = Some(spPrSlice[start..posAfter].to_vec())
                            }
                            _ => extras.extend_from_slice(&spPrSlice[start..posAfter]),
                        }
                    }
                    capKind = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }

    let mut xml = String::from("<p:spPr>");
    xml.push_str(&serializeXfrmXml(transform));
    if geometry.isCustom
        && let Some(ref custXml) = geometry.customGeomXml
    {
        xml.push_str(custXml);
    } else {
        xml.push_str(&serializePrstGeomXml(&geometry.preset, &geometry.adjustValues));
    }
    match fill {
        Some(FillStyle::Picture { .. }) => {
            if let Some(rawBlip) = preservedBlipFill {
                xml.push_str(&String::from_utf8_lossy(&rawBlip));
            } else {
                xml.push_str("<a:noFill/>");
            }
        }
        None => {
            if let Some(rawOther) = preservedOtherFill {
                xml.push_str(&String::from_utf8_lossy(&rawOther));
            } else {
                xml.push_str("<a:noFill/>");
            }
        }
        Some(FillStyle::None) => xml.push_str("<a:noFill/>"),
        Some(f) => xml.push_str(&serializeFillXml(f)),
    }
    if let Some(st) = stroke {
        xml.push_str(&serializeStrokeXml(st));
    }
    if !extras.is_empty() {
        xml.push_str(&String::from_utf8_lossy(&extras));
    }
    xml.push_str("</p:spPr>");
    xml.into_bytes()
}

fn patchTxBodyXml(origTxBody: &[u8], tb: &TextBodyIr) -> Vec<u8> {
    // 保留原 <a:bodyPr> 与 <a:lstStyle>（如存在），仅重写段落列表
    let bodyPrRaw = findDirectChildTagSpan(origTxBody, "bodyPr")
        .map(|(s, e)| String::from_utf8_lossy(&origTxBody[s..e]).into_owned())
        .unwrap_or_else(|| serializeBodyPrXml(tb));
    let lstStyleRaw = findDirectChildTagSpan(origTxBody, "lstStyle")
        .map(|(s, e)| String::from_utf8_lossy(&origTxBody[s..e]).into_owned())
        .unwrap_or_else(|| "<a:lstStyle/>".to_owned());

    let rootTag = if origTxBody.starts_with(b"<a:txBody") {
        "a:txBody"
    } else {
        "p:txBody"
    };

    let mut out = format!("<{rootTag}>{bodyPrRaw}{lstStyleRaw}");
    if tb.paragraphs.is_empty() {
        out.push_str("<a:p><a:endParaRPr lang=\"zh-CN\"/></a:p>");
    } else {
        for p in &tb.paragraphs {
            out.push_str(&serializeParagraphXml(p));
        }
    }
    out.push_str(&format!("</{rootTag}>"));
    out.into_bytes()
}

fn patchTableXml(origTbl: &[u8], colWidthsEmu: &[i64], rows: &[PptTableRow]) -> Vec<u8> {
    let tblPrRaw = findDirectChildTagSpan(origTbl, "tblPr")
        .map(|(s, e)| String::from_utf8_lossy(&origTbl[s..e]).into_owned())
        .unwrap_or_else(|| r#"<a:tblPr firstRow="1" bandRow="1"/>"#.to_owned());

    let mut out = format!("<a:tbl>{tblPrRaw}<a:tblGrid>");
    for &w in colWidthsEmu {
        out.push_str(&format!(r#"<a:gridCol w="{}"/>"#, w.max(127_000)));
    }
    out.push_str("</a:tblGrid>");
    for row in rows {
        out.push_str(&format!(r#"<a:tr h="{}">"#, row.heightEmu.max(127_000)));
        for cell in &row.cells {
            out.push_str(&serializeTableCellXml(cell));
        }
        out.push_str("</a:tr>");
    }
    out.push_str("</a:tbl>");
    out.into_bytes()
}

fn patchGroupXfrmOffExt(origXfrm: &[u8], t: TransformEmu) -> Vec<u8> {
    let mut buf = origXfrm.to_vec();
    // 同步更新外层 <a:xfrm rot/flipH/flipV> 属性，保留内部 a:chOff / a:chExt
    if let Some(gtPos) = buf.iter().position(|&b| b == b'>') {
        let mut openTag = String::from("<a:xfrm");
        if t.rotDeg.is_finite() && t.rotDeg.abs() > 0.001 {
            openTag.push_str(&format!(r#" rot="{}""#, (t.rotDeg * 60_000.0).round() as i64));
        }
        if t.flipH {
            openTag.push_str(r#" flipH="1""#);
        }
        if t.flipV {
            openTag.push_str(r#" flipV="1""#);
        }
        let isSelfClose = gtPos > 0 && buf[gtPos - 1] == b'/';
        openTag.push_str(if isSelfClose { "/>" } else { ">" });
        if let Ok(next) = applyBytePatches(
            &buf,
            &[ByteReplacement {
                start: 0,
                end: gtPos + 1,
                replacement: openTag.into_bytes(),
            }],
        ) {
            buf = next;
        }
    }
    let offXml = format!(r#"<a:off x="{}" y="{}"/>"#, t.x, t.y);
    let extXml = format!(r#"<a:ext cx="{}" cy="{}"/>"#, t.cx.max(1), t.cy.max(1));
    if let Some((s, e)) = findDirectChildTagSpan(&buf, "off")
        && let Ok(next) = applyBytePatches(
            &buf,
            &[ByteReplacement {
                start: s,
                end: e,
                replacement: offXml.into_bytes(),
            }],
        )
    {
        buf = next;
    }
    if let Some((s, e)) = findDirectChildTagSpan(&buf, "ext")
        && let Ok(next) = applyBytePatches(
            &buf,
            &[ByteReplacement {
                start: s,
                end: e,
                replacement: extXml.into_bytes(),
            }],
        )
    {
        buf = next;
    }
    buf
}

fn replaceBlipEmbedAttr(slice: &[u8], newRelId: &str) -> Option<Vec<u8>> {
    let (bStart, bEnd) = findAnyTagSpan(slice, "blip")?;
    let blipTag = std::str::from_utf8(&slice[bStart..bEnd]).ok()?;
    let gtPos = blipTag.find('>')?;
    let openPart = &blipTag[..gtPos];
    let isSelfClose = openPart.ends_with('/');
    let head = openPart.trim_end_matches('/');

    // 解析已有属性：替换 embed/link 关系属性为 r:embed="{newRelId}"，其余属性原样保留
    let mut reader = Reader::from_str(blipTag);
    let mut keptAttrs = String::new();
    let mut tagName = "a:blip".to_owned();
    let mut found = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                tagName = e.name().as_ref().to_owned();
                for attr in e.attributes().flatten() {
                    let k = attr.key.as_ref();
                    let loc = localName(k);
                    if loc == "embed" || loc == "link" {
                        continue;
                    }
                    if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                        keptAttrs.push_str(&format!(r#" {k}="{}""#, escapeXmlAttr(&v)));
                    }
                }
                found = true;
                break;
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    if !found && head.is_empty() {
        return None;
    }
    let newOpen = format!(
        r#"<{tagName} r:embed="{}"{}{}"#,
        escapeXmlAttr(newRelId),
        keptAttrs,
        if isSelfClose { "/>" } else { ">" }
    );
    let mut out = Vec::with_capacity(slice.len() + 16);
    out.extend_from_slice(&slice[..bStart]);
    out.extend_from_slice(newOpen.as_bytes());
    out.extend_from_slice(&slice[bStart + gtPos + 1..]);
    Some(out)
}

/// 序列化新增的幻灯片元素（文本框、形状、图片、表格）为合法 DrawingML / PresentationML XML。
pub fn serializeNewElementXml(
    el: &SlideElement,
    rels: &Relationships,
    slidePart: &str,
) -> Vec<u8> {
    match el {
        SlideElement::Shape {
            key,
            name,
            transform,
            geometry,
            fill,
            stroke,
            textBody,
            isTextBox,
            ..
        } => {
            let safeName = if name.is_empty() {
                format!("Shape {}", key.shapeId)
            } else {
                name.clone()
            };
            let txBoxAttr = if *isTextBox { r#" txBox="1""# } else { "" };
            let mut out = format!(
                r#"<p:sp><p:nvSpPr><p:cNvPr id="{}" name="{}"/><p:cNvSpPr{txBoxAttr}/><p:nvPr/></p:nvSpPr><p:spPr>"#,
                key.shapeId,
                escapeXmlAttr(&safeName)
            );
            out.push_str(&serializeXfrmXml(*transform));
            out.push_str(&serializePrstGeomXml(&geometry.preset, &geometry.adjustValues));
            match fill {
                None | Some(FillStyle::None) => out.push_str("<a:noFill/>"),
                Some(f) => out.push_str(&serializeFillXml(f)),
            }
            if let Some(st) = stroke {
                out.push_str(&serializeStrokeXml(st));
            }
            out.push_str("</p:spPr>");
            if let Some(tb) = textBody {
                out.push_str(&serializeTxBodyXml(tb, "p:txBody"));
            }
            out.push_str("</p:sp>");
            out.into_bytes()
        }
        SlideElement::Image {
            key,
            name,
            transform,
            assetId,
            cropRect,
            alt,
        } => {
            let safeName = if name.is_empty() {
                format!("Picture {}", key.shapeId)
            } else {
                name.clone()
            };
            let relId =
                findRelIdForAsset(rels, slidePart, assetId).unwrap_or_else(|| "rId1".to_owned());
            let srcRect = cropRect
                .map(|c| {
                    format!(
                        r#"<a:srcRect l="{}" t="{}" r="{}" b="{}"/>"#,
                        (c.left.clamp(0.0, 0.95) * 100_000.0).round() as i64,
                        (c.top.clamp(0.0, 0.95) * 100_000.0).round() as i64,
                        (c.right.clamp(0.0, 0.95) * 100_000.0).round() as i64,
                        (c.bottom.clamp(0.0, 0.95) * 100_000.0).round() as i64,
                    )
                })
                .unwrap_or_default();
            let xml = format!(
                r#"<p:pic><p:nvPicPr><p:cNvPr id="{}" name="{}" descr="{}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="{}"/>{}<a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,
                key.shapeId,
                escapeXmlAttr(&safeName),
                escapeXmlAttr(alt),
                escapeXmlAttr(&relId),
                srcRect,
                serializeXfrmXml(*transform),
            );
            xml.into_bytes()
        }
        SlideElement::Table {
            key,
            name,
            transform,
            colWidthsEmu,
            rows,
        } => {
            let safeName = if name.is_empty() {
                format!("Table {}", key.shapeId)
            } else {
                name.clone()
            };
            let mut out = format!(
                r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{}" name="{}"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>{}<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr firstRow="1" bandRow="1"/><a:tblGrid>"#,
                key.shapeId,
                escapeXmlAttr(&safeName),
                serializeXfrmXmlWithTag(*transform, "p:xfrm"),
            );
            for &w in colWidthsEmu {
                out.push_str(&format!(r#"<a:gridCol w="{}"/>"#, w.max(127_000)));
            }
            out.push_str("</a:tblGrid>");
            for row in rows {
                out.push_str(&format!(r#"<a:tr h="{}">"#, row.heightEmu.max(127_000)));
                for cell in &row.cells {
                    out.push_str(&serializeTableCellXml(cell));
                }
                out.push_str("</a:tr>");
            }
            out.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
            out.into_bytes()
        }
        _ => Vec::new(),
    }
}

fn serializeXfrmXml(t: TransformEmu) -> String {
    serializeXfrmXmlWithTag(t, "a:xfrm")
}

fn serializeXfrmXmlWithTag(t: TransformEmu, tag: &str) -> String {
    let mut attrs = String::new();
    if t.rotDeg.abs() > 0.001 {
        attrs.push_str(&format!(r#" rot="{}""#, (t.rotDeg * 60_000.0).round() as i64));
    }
    if t.flipH {
        attrs.push_str(r#" flipH="1""#);
    }
    if t.flipV {
        attrs.push_str(r#" flipV="1""#);
    }
    format!(
        r#"<{tag}{attrs}><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></{tag}>"#,
        t.x,
        t.y,
        t.cx.max(1),
        t.cy.max(1)
    )
}

fn serializePrstGeomXml(preset: &str, adjustValues: &BTreeMap<String, i64>) -> String {
    let prst = if preset.is_empty() || preset == "custom" {
        "rect"
    } else {
        preset
    };
    let mut out = format!(r#"<a:prstGeom prst="{}"><a:avLst>"#, escapeXmlAttr(prst));
    for (k, v) in adjustValues {
        out.push_str(&format!(
            r#"<a:gd name="{}" fmla="val {}"/>"#,
            escapeXmlAttr(k),
            v
        ));
    }
    out.push_str("</a:avLst></a:prstGeom>");
    out
}

fn serializeFillXml(fill: &FillStyle) -> String {
    match fill {
        FillStyle::None => "<a:noFill/>".to_owned(),
        FillStyle::Solid { color, alpha } => {
            let hex = cleanHex6(color);
            let a = alpha.clamp(0.0, 1.0);
            if a < 0.999 {
                format!(
                    r#"<a:solidFill><a:srgbClr val="{hex}"><a:alpha val="{}"/></a:srgbClr></a:solidFill>"#,
                    (a * 100_000.0).round() as i64
                )
            } else {
                format!(r#"<a:solidFill><a:srgbClr val="{hex}"/></a:solidFill>"#)
            }
        }
        FillStyle::LinearGradient { angleDeg, stops } => {
            let mut out = String::from("<a:gradFill><a:gsLst>");
            for s in stops {
                let hex = cleanHex6(&s.color);
                out.push_str(&format!(
                    r#"<a:gs pos="{}"><a:srgbClr val="{hex}"><a:alpha val="{}"/></a:srgbClr></a:gs>"#,
                    (s.position.clamp(0.0, 1.0) * 100_000.0).round() as i64,
                    (s.alpha.clamp(0.0, 1.0) * 100_000.0).round() as i64,
                ));
            }
            out.push_str(&format!(
                r#"</a:gsLst><a:lin ang="{}" scaled="1"/></a:gradFill>"#,
                (*angleDeg * 60_000.0).round() as i64
            ));
            out
        }
        FillStyle::RadialGradient { stops } => {
            let mut out = String::from("<a:gradFill><a:gsLst>");
            for s in stops {
                let hex = cleanHex6(&s.color);
                out.push_str(&format!(
                    r#"<a:gs pos="{}"><a:srgbClr val="{hex}"/></a:gs>"#,
                    (s.position.clamp(0.0, 1.0) * 100_000.0).round() as i64
                ));
            }
            out.push_str(
                r#"</a:gsLst><a:path path="circle"><a:fillToRect l="50000" t="50000" r="50000" b="50000"/></a:path></a:gradFill>"#,
            );
            out
        }
        FillStyle::Picture { .. } => "<a:noFill/>".to_owned(),
    }
}

fn serializeStrokeXml(stroke: &StrokeStyle) -> String {
    let hex = cleanHex6(&stroke.color);
    let a = stroke.alpha.clamp(0.0, 1.0);
    let alphaXml = if a < 0.999 {
        format!(
            r#"<a:alpha val="{}"/>"#,
            (a * 100_000.0).round() as i64
        )
    } else {
        String::new()
    };
    let dashXml = if !stroke.dash.is_empty() && stroke.dash != "solid" {
        format!(r#"<a:prstDash val="{}"/>"#, escapeXmlAttr(&stroke.dash))
    } else {
        String::new()
    };
    format!(
        r#"<a:ln w="{}"><a:solidFill><a:srgbClr val="{hex}">{alphaXml}</a:srgbClr></a:solidFill>{dashXml}</a:ln>"#,
        stroke.widthEmu.max(6_350)
    )
}

fn serializeBodyPrXml(tb: &TextBodyIr) -> String {
    let anchor = match tb.anchor {
        TextAnchor::Top => "t",
        TextAnchor::Middle => "ctr",
        TextAnchor::Bottom => "b",
    };
    let wrap = if tb.wrap { "square" } else { "none" };
    let fitXml = match tb.autofit {
        TextAutofit::None => "<a:noAutofit/>".to_owned(),
        TextAutofit::NormAutofit { fontScalePct } => {
            format!(
                r#"<a:normAutofit fontScale="{}"/>"#,
                fontScalePct.clamp(10, 100).saturating_mul(1_000)
            )
        }
        TextAutofit::ShapeAutofit => "<a:spAutoFit/>".to_owned(),
    };
    format!(
        r#"<a:bodyPr wrap="{wrap}" lIns="{}" tIns="{}" rIns="{}" bIns="{}" anchor="{anchor}">{fitXml}</a:bodyPr>"#,
        tb.insetLeftEmu, tb.insetTopEmu, tb.insetRightEmu, tb.insetBottomEmu
    )
}

pub fn serializeTxBodyXml(tb: &TextBodyIr, tag: &str) -> String {
    let mut out = format!("<{tag}>{}<a:lstStyle/>", serializeBodyPrXml(tb));
    if tb.paragraphs.is_empty() {
        out.push_str("<a:p><a:endParaRPr lang=\"zh-CN\"/></a:p>");
    } else {
        for p in &tb.paragraphs {
            out.push_str(&serializeParagraphXml(p));
        }
    }
    out.push_str(&format!("</{tag}>"));
    out
}

fn serializeParagraphXml(p: &crate::ppt::ir::TextParagraphIr) -> String {
    let algn = match p.align {
        TextAlign::Left => "l",
        TextAlign::Center => "ctr",
        TextAlign::Right => "r",
        TextAlign::Justify => "just",
    };
    let mut pPrAttrs = format!(r#" algn="{algn}""#);
    if p.level > 0 {
        pPrAttrs.push_str(&format!(r#" lvl="{}""#, p.level.min(8)));
    }
    if p.marLEmu > 0 {
        pPrAttrs.push_str(&format!(r#" marL="{}""#, p.marLEmu));
    }
    if p.indentEmu != 0 {
        pPrAttrs.push_str(&format!(r#" indent="{}""#, p.indentEmu));
    }

    let mut pPrInner = String::new();
    if let Some(ls) = p.lineSpacingPct
        && ls > 0.1
    {
        pPrInner.push_str(&format!(
            r#"<a:lnSpc><a:spcPct val="{}"/></a:lnSpc>"#,
            (ls * 100_000.0).round() as i64
        ));
    }
    if p.spaceBeforePt > 0.0 {
        pPrInner.push_str(&format!(
            r#"<a:spcBef><a:spcPts val="{}"/></a:spcBef>"#,
            (p.spaceBeforePt * 100.0).round() as i64
        ));
    }
    if p.spaceAfterPt > 0.0 {
        pPrInner.push_str(&format!(
            r#"<a:spcAft><a:spcPts val="{}"/></a:spcAft>"#,
            (p.spaceAfterPt * 100.0).round() as i64
        ));
    }
    match &p.bullet {
        None | Some(BulletStyle::None) => pPrInner.push_str("<a:buNone/>"),
        Some(BulletStyle::Char { ch, font, .. }) => {
            if let Some(f) = font {
                pPrInner.push_str(&format!(r#"<a:buFont typeface="{}"/>"#, escapeXmlAttr(f)));
            }
            pPrInner.push_str(&format!(r#"<a:buChar char="{}"/>"#, escapeXmlAttr(ch)));
        }
        Some(BulletStyle::AutoNum { scheme, startAt }) => {
            pPrInner.push_str(&format!(
                r#"<a:buAutoNum type="{}" startAt="{}"/>"#,
                escapeXmlAttr(scheme),
                startAt
            ));
        }
    }

    let mut out = format!("<a:p><a:pPr{pPrAttrs}>{pPrInner}</a:pPr>");
    for run in &p.runs {
        if run.text == "\n" {
            out.push_str("<a:br/>");
            continue;
        }
        let mut rPrAttrs = String::from(r#" lang="zh-CN""#);
        if let Some(sz) = run.fontSizePt {
            let clamped = if sz.is_finite() {
                sz.clamp(1.0, 400.0)
            } else {
                16.0
            };
            rPrAttrs.push_str(&format!(r#" sz="{}""#, (clamped * 100.0).round() as i64));
        }
        if run.bold {
            rPrAttrs.push_str(r#" b="1""#);
        }
        if run.italic {
            rPrAttrs.push_str(r#" i="1""#);
        }
        if run.underline {
            rPrAttrs.push_str(r#" u="sng""#);
        }
        if run.strike {
            rPrAttrs.push_str(r#" strike="sngStrike""#);
        }
        let mut rPrInner = String::new();
        if let Some(ref c) = run.color {
            let hex = cleanHex6(c);
            rPrInner.push_str(&format!(
                r#"<a:solidFill><a:srgbClr val="{hex}"/></a:solidFill>"#
            ));
        }
        if let Some(ref f) = run.fontFamily {
            rPrInner.push_str(&format!(r#"<a:latin typeface="{}"/>"#, escapeXmlAttr(f)));
        }
        if let Some(ref fea) = run.fontFamilyEa {
            rPrInner.push_str(&format!(r#"<a:ea typeface="{}"/>"#, escapeXmlAttr(fea)));
        }
        out.push_str(&format!(
            "<a:r><a:rPr{rPrAttrs}>{rPrInner}</a:rPr><a:t>{}</a:t></a:r>",
            escapeXmlText(&run.text)
        ));
    }
    out.push_str("<a:endParaRPr lang=\"zh-CN\"/></a:p>");
    out
}

fn serializeTableCellXml(cell: &PptTableCell) -> String {
    let mut attrs = String::new();
    if cell.gridSpan > 1 {
        attrs.push_str(&format!(r#" gridSpan="{}""#, cell.gridSpan));
    }
    if cell.rowSpan > 1 {
        attrs.push_str(&format!(r#" rowSpan="{}""#, cell.rowSpan));
    }
    if cell.hMerge {
        attrs.push_str(r#" hMerge="1""#);
    }
    if cell.vMerge {
        attrs.push_str(r#" vMerge="1""#);
    }

    let mut tcPrInner = String::new();
    let borderHex = cleanHex6(cell.borderColor.as_deref().unwrap_or("#CBD5E1"));
    for side in ["lnL", "lnR", "lnT", "lnB"] {
        tcPrInner.push_str(&format!(
            r#"<a:{side} w="9525"><a:solidFill><a:srgbClr val="{borderHex}"/></a:solidFill></a:{side}>"#
        ));
    }
    if let Some(ref fill) = cell.fill {
        tcPrInner.push_str(&serializeFillXml(fill));
    }
    format!(
        "<a:tc{attrs}>{}<a:tcPr>{tcPrInner}</a:tcPr></a:tc>",
        serializeTxBodyXml(&cell.textBody, "a:txBody")
    )
}

/// 局部替换 `presentation.xml` 中的 `<p:sldIdLst>`。
fn patchPresentationSldIdLst(
    presentationXml: &[u8],
    slots: &[SlideSlot],
) -> Result<Vec<u8>, DocError> {
    let mut listXml = String::from("<p:sldIdLst>");
    for slot in slots {
        listXml.push_str(&format!(
            r#"<p:sldId id="{}" r:id="{}"/>"#,
            slot.slideId,
            escapeXmlAttr(&slot.relId)
        ));
    }
    listXml.push_str("</p:sldIdLst>");

    if let Some((start, end)) = findAnyTagSpan(presentationXml, "sldIdLst") {
        applyBytePatches(
            presentationXml,
            &[ByteReplacement {
                start,
                end,
                replacement: listXml.into_bytes(),
            }],
        )
    } else {
        let insertAt = findAnyTagSpan(presentationXml, "sldSz")
            .map(|(s, _)| s)
            .or_else(|| findLastClosingTagStart(presentationXml))
            .unwrap_or(presentationXml.len());
        applyBytePatches(
            presentationXml,
            &[ByteReplacement {
                start: insertAt,
                end: insertAt,
                replacement: listXml.into_bytes(),
            }],
        )
    }
}

/// 修补或新建演讲者备注 XML（保留 `sldImg` / `sldNum` 占位符，只更新正文 `txBody`）。
fn patchNotesXmlBytes(origNotes: &[u8], notesText: &str) -> Vec<u8> {
    let tb = TextBodyIr::fromPlainText(notesText, 12.0, "#14171D", false);
    // 查找第一个非 sldImg/sldNum 的 <p:sp> 下的 <p:txBody>
    let mut reader = Reader::from_reader(origNotes);
    let mut depth = 0usize;
    let mut inSp = false;
    let mut spDepth = 0usize;
    let mut skipSp = false;
    let mut txSpan: Option<(usize, usize)> = None;
    let mut txStart: Option<(usize, usize)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                match local {
                    "sp" if !inSp => {
                        inSp = true;
                        spDepth = depth;
                        skipSp = false;
                    }
                    "ph" if inSp => {
                        if let Some(ty) = readAttrRaw(e, "type")
                            && matches!(ty.as_str(), "sldImg" | "sldNum" | "hdr" | "ftr" | "dt")
                        {
                            skipSp = true;
                        }
                    }
                    "txBody" if inSp && !skipSp && txStart.is_none() => {
                        txStart = Some((depth, findTagStart(origNotes, posBefore)));
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let qn = e.name();
                let loc = localName(qn.as_ref());
                if inSp && loc == "ph" {
                    if let Some(ty) = readAttrRaw(e, "type")
                        && matches!(ty.as_str(), "sldImg" | "sldNum" | "hdr" | "ftr" | "dt")
                    {
                        skipSp = true;
                    }
                } else if inSp && !skipSp && loc == "txBody" && txStart.is_none() {
                    let start = findTagStart(origNotes, posBefore);
                    let end = reader.buffer_position() as usize;
                    txSpan = Some((start, end));
                    break;
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((d, start)) = txStart
                    && depth == d
                {
                    txSpan = Some((start, posAfter));
                    break;
                }
                if inSp && depth == spDepth {
                    inSp = false;
                    skipSp = false;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }

    if let Some((start, end)) = txSpan
        && let Ok(patched) = applyBytePatches(
            origNotes,
            &[ByteReplacement {
                start,
                end,
                replacement: patchTxBodyXml(&origNotes[start..end], &tb),
            }],
        )
    {
        return patched;
    }

    buildMinimalNotesXml(notesText)
}

pub fn buildMinimalNotesXml(notesText: &str) -> Vec<u8> {
    let tb = TextBodyIr::fromPlainText(notesText, 12.0, "#14171D", false);
    let bodyXml = serializeTxBodyXml(&tb, "p:txBody");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:notes xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Notes Placeholder"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/>{bodyXml}</p:sp></p:spTree></p:cSld></p:notes>"#
    )
    .into_bytes()
}

/// 生成一张空白/占位符基础幻灯片 XML（供 `ppt.slideManage(action="add")` 使用）。
pub fn buildMinimalNewSlideXml(titleText: Option<&str>) -> Vec<u8> {
    let titleSp = if let Some(t) = titleText
        && !t.trim().is_empty()
    {
        let tb = TextBodyIr::fromPlainText(t.trim(), 32.0, "#14171D", true);
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title 1"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="685800" y="457200"/><a:ext cx="10820400" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>{}</p:sp>"#,
            serializeTxBodyXml(&tb, "p:txBody")
        )
    } else {
        String::new()
    };

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>{titleSp}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#
    )
    .into_bytes()
}

/// 分配包内未占用的顺序部件名（如 `ppt/slides/slide12.xml`、`ppt/media/image7.png`）。
pub fn allocatePartName<R: Read + Seek>(
    zip: &ZipPackage<R>,
    pending: &BTreeMap<String, Vec<u8>>,
    prefix: &str,
    suffix: &str,
) -> String {
    let empty = HashSet::new();
    allocatePartNameUnique(zip, pending, &empty, prefix, suffix)
}

fn allocatePartNameUnique<R: Read + Seek>(
    zip: &ZipPackage<R>,
    pending: &BTreeMap<String, Vec<u8>>,
    alreadyAllocated: &HashSet<String>,
    prefix: &str,
    suffix: &str,
) -> String {
    let mut n = 1u32;
    loop {
        let candidate = format!("{prefix}{n}{suffix}");
        let taken = zip.entryInfo(&candidate).is_some()
            || alreadyAllocated.contains(&candidate.to_ascii_lowercase())
            || pending
                .keys()
                .any(|k| k.eq_ignore_ascii_case(&candidate));
        if !taken {
            return candidate;
        }
        n += 1;
    }
}

/// 根据 `AddSlideElementSpec` 构造待插入的 `SlideElement`（并可选写入图片媒体与关系）。
pub fn buildElementFromAddSpec<R: Read + Seek>(
    spec: AddSlideElementSpec,
    nextShapeId: u32,
    nextOrder: u32,
    slidePart: &str,
    rels: &mut Relationships,
    zip: &ZipPackage<R>,
    pendingMedia: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(SlideElement, bool), DocError> {
    let key = ElementKey {
        shapeId: nextShapeId,
        order: nextOrder,
    };
    match spec {
        AddSlideElementSpec::TextBox {
            transform,
            textBody,
            fill,
            stroke,
        } => {
            let geometry = crate::ppt::presetGeom::buildShapeGeometry(
                "rect",
                BTreeMap::new(),
                None,
                transform.cx,
                transform.cy,
            );
            Ok((
                SlideElement::Shape {
                    key,
                    name: format!("文本框 {nextShapeId}"),
                    placeholder: None,
                    transform,
                    geometry: Box::new(geometry),
                    fill,
                    stroke,
                    textBody: Some(Box::new(textBody)),
                    isTextBox: true,
                },
                false,
            ))
        }
        AddSlideElementSpec::Shape {
            transform,
            preset,
            adjustValues,
            fill,
            stroke,
            textBody,
        } => {
            let prst = if preset.trim().is_empty() {
                "rect".to_owned()
            } else {
                preset.trim().to_owned()
            };
            let geometry = crate::ppt::presetGeom::buildShapeGeometry(
                &prst,
                adjustValues,
                None,
                transform.cx,
                transform.cy,
            );
            Ok((
                SlideElement::Shape {
                    key,
                    name: format!("形状 {nextShapeId}"),
                    placeholder: None,
                    transform,
                    geometry: Box::new(geometry),
                    fill: fill.or_else(|| {
                        Some(FillStyle::Solid {
                            color: "#2F8ADC".to_owned(),
                            alpha: 1.0,
                        })
                    }),
                    stroke,
                    textBody: textBody.map(Box::new),
                    isTextBox: false,
                },
                false,
            ))
        }
        AddSlideElementSpec::Image {
            transform,
            assetBytesBase64,
            alt,
            ..
        } => {
            let b64 = assetBytesBase64
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DocError::bad("新增图片缺少有效图片数据"))?;
            use base64::{Engine as _, engine::general_purpose::STANDARD as base64Std};
            let bytes = base64Std
                .decode(b64)
                .map_err(|_| DocError::bad("图片 Base64 编码无效"))?;
            let (ext, _) = detectSafeImageMagic(&bytes)?;
            let mediaPart = allocatePartName(zip, pendingMedia, "ppt/media/image", &format!(".{ext}"));
            pendingMedia.insert(mediaPart.clone(), bytes);

            let relTarget = relativeMediaTarget(slidePart, &mediaPart);
            let _ = addInternalRelAlways(rels, imageRelType, &relTarget);
            Ok((
                SlideElement::Image {
                    key,
                    name: format!("图片 {nextShapeId}"),
                    transform,
                    assetId: mediaPart,
                    cropRect: None,
                    alt,
                },
                true,
            ))
        }
        AddSlideElementSpec::Table {
            transform,
            rows,
            cols,
            headers,
            data,
        } => {
            let rCount = rows.clamp(1, 50);
            let cCount = cols.clamp(1, 20);
            let colW = (transform.cx / cCount as i64).max(457_200);
            let rowH = (transform.cy / rCount as i64).max(320_000);
            let colWidthsEmu = vec![colW; cCount];
            let mut tableRows = Vec::with_capacity(rCount);

            for r in 0..rCount {
                let isHeader = r == 0 && !headers.is_empty();
                let mut cells = Vec::with_capacity(cCount);
                for c in 0..cCount {
                    let cellText = if isHeader {
                        headers.get(c).cloned().unwrap_or_default()
                    } else {
                        let dataRowIdx = if headers.is_empty() { r } else { r - 1 };
                        data.get(dataRowIdx)
                            .and_then(|row| row.get(c))
                            .cloned()
                            .unwrap_or_default()
                    };
                    let fill = if isHeader {
                        Some(FillStyle::Solid {
                            color: "#1E293B".to_owned(),
                            alpha: 1.0,
                        })
                    } else if r % 2 == 1 {
                        Some(FillStyle::Solid {
                            color: "#F8FAFC".to_owned(),
                            alpha: 1.0,
                        })
                    } else {
                        Some(FillStyle::Solid {
                            color: "#FFFFFF".to_owned(),
                            alpha: 1.0,
                        })
                    };
                    let txtColor = if isHeader { "#FFFFFF" } else { "#14171D" };
                    cells.push(PptTableCell {
                        textBody: TextBodyIr::fromPlainText(&cellText, 13.0, txtColor, isHeader),
                        fill,
                        gridSpan: 1,
                        rowSpan: 1,
                        hMerge: false,
                        vMerge: false,
                        borderColor: Some("#CBD5E1".to_owned()),
                    });
                }
                tableRows.push(PptTableRow {
                    heightEmu: rowH,
                    cells,
                });
            }

            Ok((
                SlideElement::Table {
                    key,
                    name: format!("表格 {nextShapeId}"),
                    transform,
                    colWidthsEmu,
                    rows: tableRows,
                },
                false,
            ))
        }
    }
}

/// 向 `.rels` 追加一条新的内部关系（即使同类型已存在也分配新 `rId`）。
pub fn addInternalRelAlways(rels: &mut Relationships, relType: &str, target: &str) -> String {
    let mut n = 1u32;
    while rels
        .items
        .iter()
        .any(|r| r.id.eq_ignore_ascii_case(&format!("rId{n}")))
    {
        n += 1;
    }
    let id = format!("rId{n}");
    rels.items.push(crate::ooxml::opc::Relationship {
        id: id.clone(),
        relType: relType.to_owned(),
        target: target.to_owned(),
        external: false,
    });
    id
}

pub fn relativeMediaTarget(slidePart: &str, mediaPart: &str) -> String {
    let file = mediaPart.rsplit('/').next().unwrap_or(mediaPart);
    if slidePart.starts_with("ppt/slides/") {
        format!("../media/{file}")
    } else {
        format!("media/{file}")
    }
}

pub fn relativeLayoutTarget(slidePart: &str, layoutPart: &str) -> String {
    let file = layoutPart.rsplit('/').next().unwrap_or("slideLayout1.xml");
    if slidePart.starts_with("ppt/slides/") {
        format!("../slideLayouts/{file}")
    } else {
        format!("slideLayouts/{file}")
    }
}

pub fn relativeSlideTargetFromPres(presPart: &str, slidePart: &str) -> String {
    let file = slidePart.rsplit('/').next().unwrap_or("slide1.xml");
    if presPart.starts_with("ppt/") {
        format!("slides/{file}")
    } else {
        slidePart.to_owned()
    }
}

pub fn ensureSlideLayoutRel(rels: &mut Relationships, slidePart: &str, layoutPart: &str) {
    if rels.findByType(slideLayoutRelType).is_none() {
        let target = relativeLayoutTarget(slidePart, layoutPart);
        let _ = addInternalRelAlways(rels, slideLayoutRelType, &target);
    }
}

fn findRelIdForAsset(rels: &Relationships, slidePart: &str, assetId: &str) -> Option<String> {
    let normAsset = normalizeOpcPartName(assetId).ok()?;
    for item in &rels.items {
        if item.external {
            continue;
        }
        if let Ok(resolved) = resolveOpcTarget(slidePart, &item.target)
            && let Ok(norm) = normalizeOpcPartName(&resolved)
            && norm == normAsset
        {
            return Some(item.id.clone());
        }
    }
    None
}

fn cleanHex6(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches('#');
    if (trimmed.len() == 6 || trimmed.len() == 8)
        && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
    {
        trimmed[0..6].to_ascii_uppercase()
    } else {
        "14171D".to_owned()
    }
}

fn findDirectChildTagSpan(xml: &[u8], targetLocal: &str) -> Option<(usize, usize)> {
    let mut reader = Reader::from_reader(xml);
    let mut depth = 0usize;
    let mut startPos: Option<usize> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                if depth == 2 && startPos.is_none() && localName(e.name().as_ref()) == targetLocal {
                    startPos = Some(findTagStart(xml, posBefore));
                }
            }
            Ok(Event::Empty(ref e)) => {
                if depth == 1 && localName(e.name().as_ref()) == targetLocal {
                    let s = findTagStart(xml, posBefore);
                    let end = reader.buffer_position() as usize;
                    return Some((s, end));
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if depth == 2
                    && let Some(s) = startPos
                {
                    return Some((s, posAfter));
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

fn findAnyTagSpan(xml: &[u8], targetLocal: &str) -> Option<(usize, usize)> {
    let mut reader = Reader::from_reader(xml);
    let mut depth = 0usize;
    let mut cap: Option<(usize, usize)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                if cap.is_none() && localName(e.name().as_ref()) == targetLocal {
                    cap = Some((depth, findTagStart(xml, posBefore)));
                }
            }
            Ok(Event::Empty(ref e)) => {
                if cap.is_none() && localName(e.name().as_ref()) == targetLocal {
                    let s = findTagStart(xml, posBefore);
                    let end = reader.buffer_position() as usize;
                    return Some((s, end));
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((d, s)) = cap
                    && depth == d
                {
                    return Some((s, posAfter));
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

fn findLastClosingTagStart(xml: &[u8]) -> Option<usize> {
    xml.windows(2).rposition(|w| w == b"</")
}

fn findTagStart(xml: &[u8], approxPos: usize) -> usize {
    let slice = &xml[approxPos.min(xml.len())..];
    match slice.iter().position(|&b| b == b'<') {
        Some(rel) => approxPos + rel,
        None => approxPos.min(xml.len()),
    }
}

fn readAttrRaw(e: &quick_xml::events::BytesStart<'_>, target: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if localName(attr.key.as_ref()) == target
            && let Ok(val) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
        {
            return Some(val.into_owned());
        }
    }
    None
}
