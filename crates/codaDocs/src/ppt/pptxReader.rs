//! OOXML PresentationML（`.pptx` / `.pptm` / `.ppsx` / `.ppsm` / `.potx`）安全读取器。
//!
//! 职责：
//! - 经 `ZipPackage` 与 `validateSafeXml` 解析 `presentation.xml`、主题、母版、版式建立四级继承索引；
//! - 按页懒加载单张幻灯片与演讲者备注（`CDT-D8`），记录 `p:spTree` 顶层元素的原字节区间（`CDT-D2`）；
//! - 正确处理同页重复 `shapeId`（`CDT-D3`）、SmartArt 已排版图形部件（`CDT-D5`）与 `mc:AlternateContent` / 图表 / OLE 回退预览图。

use crate::{
    container::{ZipPackage, normalizeOpcPartName},
    error::DocError,
    ooxml::{
        opc::{Relationships, localName, relsPathForPart, resolveOpcTarget, validateSafeXml},
        theme::{ColorTransform, Rgba, Theme, parseThemeXml},
    },
    ppt::{
        cascade::{
            ColorMap, ColorTransformOp, LayoutCascade, MasterCascade, PlaceholderDef,
            PresentationCascade, RawColorBase, RawColorSpec, SlideResolveContext, TextLevelStyle,
            TextStyleLevels, resolveThemeFont, rgbaAlpha, rgbaToHex,
        },
        ir::{
            BulletStyle, ChildTransformSpace, CropRect, ElementKey, FillStyle, PlaceholderRef,
            PptTableCell, PptTableRow, SlideBackground, SlideElement, SlideIr, SlideLayoutSummary,
            SlideSummary, StrokeStyle, TextAlign, TextAnchor, TextAutofit, TextBodyIr,
            TextParagraphIr, TextRunIr, TransformEmu, defaultSlideHeightEmu, defaultSlideWidthEmu,
        },
        presetGeom::buildShapeGeometry,
        smartArt::loadSmartArtDrawingElements,
    },
};
use quick_xml::{
    Reader, XmlVersion,
    events::{BytesStart, Event},
};
use std::{
    collections::{BTreeMap, HashSet},
    io::{Read, Seek},
};

pub const officeDocRelType: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
pub const slideRelType: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";
pub const slideMasterRelType: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster";
pub const slideLayoutRelType: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout";
pub const themeRelType: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme";
pub const notesSlideRelType: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide";
pub const imageRelType: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";

/// 打开阶段预解析的首页幻灯片数量（`CDT-D8`：打开时只解析前 3 页，其余按需懒加载）。
pub const initialEagerSlideCount: usize = 3;

/// 单页中顶层图形元素在原 `slideN.xml` 里的字节区间记录（用于局部写回）。
#[derive(Debug, Clone)]
pub struct ElementSpanRecord {
    pub key: ElementKey,
    pub tagName: String,
    pub byteStart: usize,
    pub byteEnd: usize,
}

/// 单张幻灯片的包内定位槽位。
#[derive(Debug, Clone)]
pub struct SlideSlot {
    pub slideId: u32,
    pub relId: String,
    pub partPath: String,
    pub layoutPart: Option<String>,
    pub notesPart: Option<String>,
}

/// 单张已解析的幻灯片状态（含局部写回所需的原始 XML 与元素字节区间）。
#[derive(Debug, Clone)]
pub struct LoadedSlide {
    pub ir: SlideIr,
    pub rawXml: Vec<u8>,
    pub rels: Relationships,
    pub elementSpans: Vec<ElementSpanRecord>,
    pub spTreeEndOffset: usize,
    pub dirtyElementKeys: HashSet<ElementKey>,
    pub deletedElementKeys: HashSet<ElementKey>,
    pub addedElements: Vec<SlideElement>,
    pub notesDirty: bool,
    pub relsDirty: bool,
    pub fullRebuildRequired: bool,
}

/// 打开 `.pptx` 后建立的顶层骨架结构（不含全部幻灯片正文）。
#[derive(Debug, Clone)]
pub struct ParsedPresentationShell {
    pub presentationPart: String,
    pub presentationXml: Vec<u8>,
    pub presentationRels: Relationships,
    pub slideWidthEmu: i64,
    pub slideHeightEmu: i64,
    pub cascade: PresentationCascade,
    pub layouts: Vec<SlideLayoutSummary>,
    pub slideSlots: Vec<SlideSlot>,
    pub slideSummaries: Vec<SlideSummary>,
    pub loadedSlides: BTreeMap<u32, LoadedSlide>,
}

/// 解析 `.pptx` 顶层结构、四级继承树与前 3 页幻灯片（`CDT-D8`）。
pub fn parsePresentationShell<R: Read + Seek>(
    zip: &mut ZipPackage<R>,
) -> Result<ParsedPresentationShell, DocError> {
    // 1. 查找 presentation.xml
    let rootRels = zip
        .readEntry("_rels/.rels")
        .ok()
        .flatten()
        .and_then(|b| Relationships::parse(&b).ok())
        .unwrap_or_default();

    let presentationPart = rootRels
        .findByType(officeDocRelType)
        .filter(|r| !r.external)
        .and_then(|r| resolveOpcTarget("", &r.target).ok())
        .filter(|p| zip.entryInfo(p).is_some())
        .unwrap_or_else(|| "ppt/presentation.xml".to_owned());

    let presentationXml = zip.readEntry(&presentationPart)?.ok_or_else(|| {
        DocError::new(
            400,
            "MALFORMED",
            "演示文稿缺少核心部件 ppt/presentation.xml",
        )
    })?;
    validateSafeXml(&presentationXml)?;
    let presRelsPart = relsPathForPart(&presentationPart);
    let presentationRels = zip
        .readEntry(&presRelsPart)
        .ok()
        .flatten()
        .and_then(|b| Relationships::parse(&b).ok())
        .unwrap_or_default();

    let presInfo = parsePresentationXml(&presentationXml)?;

    // 2. 加载母版、主题与版式，构建四级继承索引
    let mut cascade = PresentationCascade {
        defaultTextStyle: presInfo.defaultTextStyle,
        ..Default::default()
    };

    let mut masterParts: Vec<String> = Vec::new();
    for mRelId in &presInfo.masterRelIds {
        if let Some(rel) = presentationRels.findById(mRelId)
            && !rel.external
            && let Ok(part) = resolveOpcTarget(&presentationPart, &rel.target)
            && zip.entryInfo(&part).is_some()
            && !masterParts.contains(&part)
        {
            masterParts.push(part);
        }
    }
    if masterParts.is_empty() {
        for rel in &presentationRels.items {
            if !rel.external
                && rel.relType.eq_ignore_ascii_case(slideMasterRelType)
                && let Ok(part) = resolveOpcTarget(&presentationPart, &rel.target)
                && zip.entryInfo(&part).is_some()
                && !masterParts.contains(&part)
            {
                masterParts.push(part);
            }
        }
    }

    for masterPart in &masterParts {
        if let Ok((master, layoutParts)) = parseSlideMaster(zip, masterPart) {
            for lp in layoutParts {
                if let Ok(layout) = parseSlideLayout(zip, &lp, masterPart, &master) {
                    cascade.layoutOrder.push(lp.clone());
                    cascade.layouts.insert(lp, layout);
                }
            }
            cascade.masters.insert(masterPart.clone(), master);
        }
    }

    // 若未挂接任何母版但包内存在主题，仍尽量加载主题
    if cascade.masters.is_empty() {
        let mut fallbackMaster = MasterCascade {
            partPath: "ppt/slideMasters/slideMaster1.xml".to_owned(),
            ..Default::default()
        };
        if let Some(rel) = presentationRels.findByType(themeRelType)
            && !rel.external
            && let Ok(tPart) = resolveOpcTarget(&presentationPart, &rel.target)
            && let Ok(Some(tBytes)) = zip.readEntry(&tPart)
            && let Ok(theme) = parseThemeXml(&tBytes)
        {
            fallbackMaster.theme = theme;
        }
        cascade
            .masters
            .insert(fallbackMaster.partPath.clone(), fallbackMaster);
    }

    let layouts: Vec<SlideLayoutSummary> = cascade
        .layoutOrder
        .iter()
        .filter_map(|p| cascade.layouts.get(p))
        .map(|l| SlideLayoutSummary {
            id: l.partPath.clone(),
            name: if l.name.is_empty() {
                l.kind.clone()
            } else {
                l.name.clone()
            },
            kind: l.kind.clone(),
        })
        .collect();

    // 3. 构建幻灯片槽位列表（对异常 presentation.xml 中重复的 slideId 去重重分配，避免 loadedSlides 键碰撞）
    let mut slideSlots = Vec::with_capacity(presInfo.slideEntries.len());
    let mut usedSlideIds: HashSet<u32> = HashSet::new();
    let mut nextFallbackSlideId: u32 = presInfo
        .slideEntries
        .iter()
        .map(|(id, _)| *id)
        .max()
        .unwrap_or(255)
        .checked_add(1)
        .unwrap_or(256)
        .max(256);
    for (rawSlideId, relId) in presInfo.slideEntries {
        let slideId = if usedSlideIds.insert(rawSlideId) {
            rawSlideId
        } else {
            while !usedSlideIds.insert(nextFallbackSlideId) {
                nextFallbackSlideId = if nextFallbackSlideId == u32::MAX {
                    256
                } else {
                    nextFallbackSlideId + 1
                };
            }
            let assigned = nextFallbackSlideId;
            nextFallbackSlideId = if nextFallbackSlideId == u32::MAX {
                256
            } else {
                nextFallbackSlideId + 1
            };
            assigned
        };
        if let Some(rel) = presentationRels.findById(&relId)
            && !rel.external
            && let Ok(partPath) = resolveOpcTarget(&presentationPart, &rel.target)
            && zip.entryInfo(&partPath).is_some()
        {
            let slideRelsPart = relsPathForPart(&partPath);
            let slideRels = zip
                .readEntry(&slideRelsPart)
                .ok()
                .flatten()
                .and_then(|b| Relationships::parse(&b).ok())
                .unwrap_or_default();
            let layoutPart = slideRels
                .findByType(slideLayoutRelType)
                .filter(|r| !r.external)
                .and_then(|r| resolveOpcTarget(&partPath, &r.target).ok());
            let notesPart = slideRels
                .findByType(notesSlideRelType)
                .filter(|r| !r.external)
                .and_then(|r| resolveOpcTarget(&partPath, &r.target).ok())
                .filter(|p| zip.entryInfo(p).is_some());

            slideSlots.push(SlideSlot {
                slideId,
                relId,
                partPath,
                layoutPart,
                notesPart,
            });
        }
    }

    // 4. 按 CDT-D8 仅预加载前 3 页，其余页只建轻量摘要
    let mut loadedSlides = BTreeMap::new();
    let mut slideSummaries = Vec::with_capacity(slideSlots.len());
    for (idx, slot) in slideSlots.iter().enumerate() {
        let layoutName = slot
            .layoutPart
            .as_deref()
            .and_then(|lp| cascade.layouts.get(lp))
            .map(|l| {
                if l.name.is_empty() {
                    l.kind.clone()
                } else {
                    l.name.clone()
                }
            })
            .unwrap_or_else(|| "默认版式".to_owned());

        if idx < initialEagerSlideCount {
            let loaded = loadSlideFromZip(zip, slot, idx, &cascade)?;
            let summary = buildSlideSummary(&loaded.ir);
            slideSummaries.push(summary);
            loadedSlides.insert(slot.slideId, loaded);
        } else {
            slideSummaries.push(SlideSummary {
                slideId: slot.slideId,
                index: idx,
                titlePreview: format!("幻灯片 {}", idx + 1),
                hasNotes: slot.notesPart.is_some(),
                layoutName,
                hasPreservedAnimations: false,
                preservedObjectCount: 0,
            });
        }
    }

    Ok(ParsedPresentationShell {
        presentationPart,
        presentationXml,
        presentationRels,
        slideWidthEmu: presInfo.slideWidthEmu,
        slideHeightEmu: presInfo.slideHeightEmu,
        cascade,
        layouts,
        slideSlots,
        slideSummaries,
        loadedSlides,
    })
}

/// 由已加载的 `SlideIr` 提取单页轻量摘要。
pub fn buildSlideSummary(slide: &SlideIr) -> SlideSummary {
    let mut titlePreview = String::new();
    let mut preservedCount = 0usize;

    for el in &slide.elements {
        match el {
            SlideElement::Shape {
                placeholder,
                textBody: Some(tb),
                ..
            } => {
                let text = tb.plainText();
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let isTitle = placeholder
                    .as_ref()
                    .and_then(|p| p.phType.as_deref())
                    .is_some_and(|t| matches!(t, "title" | "ctrTitle"));
                if isTitle {
                    titlePreview = firstLineTruncated(trimmed, 80);
                    break;
                } else if titlePreview.is_empty() {
                    titlePreview = firstLineTruncated(trimmed, 80);
                }
            }
            SlideElement::SmartArt { .. } | SlideElement::PreservedObject { .. } => {
                preservedCount += 1;
            }
            _ => {}
        }
    }
    if titlePreview.is_empty() {
        titlePreview = format!("幻灯片 {}", slide.index + 1);
    }

    SlideSummary {
        slideId: slide.slideId,
        index: slide.index,
        titlePreview,
        hasNotes: !slide.notesText.trim().is_empty(),
        layoutName: slide.layoutName.clone(),
        hasPreservedAnimations: slide.hasPreservedAnimations,
        preservedObjectCount: preservedCount,
    }
}

fn firstLineTruncated(s: &str, maxChars: usize) -> String {
    let line = s.lines().find(|l| !l.trim().is_empty()).unwrap_or(s).trim();
    let mut out = String::new();
    for (i, ch) in line.chars().enumerate() {
        if i >= maxChars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// 懒加载单张幻灯片及其备注与元素字节区间。
pub fn loadSlideFromZip<R: Read + Seek>(
    zip: &mut ZipPackage<R>,
    slot: &SlideSlot,
    index: usize,
    cascade: &PresentationCascade,
) -> Result<LoadedSlide, DocError> {
    let rawXml = zip.readEntry(&slot.partPath)?.ok_or_else(|| {
        DocError::new(404, "NOT_FOUND", format!("缺少幻灯片部件：{}", slot.partPath))
    })?;
    validateSafeXml(&rawXml)?;

    let slideRelsPart = relsPathForPart(&slot.partPath);
    let rels = zip
        .readEntry(&slideRelsPart)
        .ok()
        .flatten()
        .and_then(|b| Relationships::parse(&b).ok())
        .unwrap_or_default();

    let (slideClrMapOvr, hasPreservedAnimations, spTreeEndOffset) =
        inspectSlideTopLevelMeta(&rawXml)?;

    let ctx = cascade.resolveContext(slot.layoutPart.as_deref(), slideClrMapOvr.as_ref());
    let slideBg = parseBackgroundInXml(&rawXml, &slot.partPath, &rels, &ctx);
    let background = ctx.resolveBackground(slideBg);

    let (elements, elementSpans, hasDuplicateShapeIds) =
        parseShapeTreeXml(&rawXml, &slot.partPath, &rels, zip, &ctx, false)?;

    let notesText = slot
        .notesPart
        .as_deref()
        .and_then(|np| zip.readEntry(np).ok().flatten())
        .and_then(|b| parseNotesXml(&b).ok())
        .unwrap_or_default();

    let layoutName = slot
        .layoutPart
        .as_deref()
        .and_then(|lp| cascade.layouts.get(lp))
        .map(|l| {
            if l.name.is_empty() {
                l.kind.clone()
            } else {
                l.name.clone()
            }
        })
        .unwrap_or_else(|| "默认版式".to_owned());

    let ir = SlideIr {
        slideId: slot.slideId,
        index,
        layoutName,
        background,
        elements,
        notesText,
        hasPreservedAnimations,
        hasDuplicateShapeIds,
    };

    Ok(LoadedSlide {
        ir,
        rawXml,
        rels,
        elementSpans,
        spTreeEndOffset,
        dirtyElementKeys: HashSet::new(),
        deletedElementKeys: HashSet::new(),
        addedElements: Vec::new(),
        notesDirty: false,
        relsDirty: false,
        fullRebuildRequired: false,
    })
}

struct ParsedPresentationMeta {
    slideWidthEmu: i64,
    slideHeightEmu: i64,
    slideEntries: Vec<(u32, String)>,
    masterRelIds: Vec<String>,
    defaultTextStyle: TextStyleLevels,
}

fn parsePresentationXml(xml: &[u8]) -> Result<ParsedPresentationMeta, DocError> {
    let mut reader = Reader::from_reader(xml);
    let mut slideWidthEmu = defaultSlideWidthEmu;
    let mut slideHeightEmu = defaultSlideHeightEmu;
    let mut slideEntries = Vec::new();
    let mut masterRelIds = Vec::new();
    let mut defaultTextStyle = TextStyleLevels::default();

    let mut inDefaultTextStyle = false;
    let mut defaultStyleStart: Option<usize> = None;
    let mut depth = 0usize;
    let mut defaultStyleDepth = 0usize;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let name = localName(qn.as_ref());
                match name {
                    "sldSz" => {
                        if let Some(cx) = readAttr(e, "cx").and_then(|s| s.parse::<i64>().ok())
                            && cx > 0
                        {
                            slideWidthEmu = cx;
                        }
                        if let Some(cy) = readAttr(e, "cy").and_then(|s| s.parse::<i64>().ok())
                            && cy > 0
                        {
                            slideHeightEmu = cy;
                        }
                    }
                    "sldId" => {
                        if let (Some(id), Some(rid)) = (
                            readExactAttr(e, "id").and_then(|s| s.parse::<u32>().ok()),
                            readRelIdAttr(e),
                        ) {
                            slideEntries.push((id, rid));
                        }
                    }
                    "sldMasterId" => {
                        if let Some(rid) = readRelIdAttr(e) {
                            masterRelIds.push(rid);
                        }
                    }
                    "defaultTextStyle" if !inDefaultTextStyle => {
                        inDefaultTextStyle = true;
                        defaultStyleDepth = depth;
                        defaultStyleStart = Some(findTagStart(xml, posBefore));
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let qn = e.name();
                let name = localName(qn.as_ref());
                match name {
                    "sldSz" => {
                        if let Some(cx) = readAttr(e, "cx").and_then(|s| s.parse::<i64>().ok())
                            && cx > 0
                        {
                            slideWidthEmu = cx;
                        }
                        if let Some(cy) = readAttr(e, "cy").and_then(|s| s.parse::<i64>().ok())
                            && cy > 0
                        {
                            slideHeightEmu = cy;
                        }
                    }
                    "sldId" => {
                        if let (Some(id), Some(rid)) = (
                            readExactAttr(e, "id").and_then(|s| s.parse::<u32>().ok()),
                            readRelIdAttr(e),
                        ) {
                            slideEntries.push((id, rid));
                        }
                    }
                    "sldMasterId" => {
                        if let Some(rid) = readRelIdAttr(e) {
                            masterRelIds.push(rid);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if inDefaultTextStyle && depth == defaultStyleDepth {
                    if let Some(start) = defaultStyleStart.take()
                        && start < posAfter
                        && posAfter <= xml.len()
                    {
                        defaultTextStyle = parseTextStyleLevelsXml(&xml[start..posAfter]);
                    }
                    inDefaultTextStyle = false;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => {
                return Err(DocError::new(
                    400,
                    "MALFORMED",
                    "presentation.xml 解析失败",
                ));
            }
        }
    }

    Ok(ParsedPresentationMeta {
        slideWidthEmu,
        slideHeightEmu,
        slideEntries,
        masterRelIds,
        defaultTextStyle,
    })
}

fn parseSlideMaster<R: Read + Seek>(
    zip: &mut ZipPackage<R>,
    masterPart: &str,
) -> Result<(MasterCascade, Vec<String>), DocError> {
    let xml = zip
        .readEntry(masterPart)?
        .ok_or_else(|| DocError::bad(format!("缺少母版部件：{masterPart}")))?;
    validateSafeXml(&xml)?;
    let relsPart = relsPathForPart(masterPart);
    let rels = zip
        .readEntry(&relsPart)
        .ok()
        .flatten()
        .and_then(|b| Relationships::parse(&b).ok())
        .unwrap_or_default();

    let theme = rels
        .findByType(themeRelType)
        .filter(|r| !r.external)
        .and_then(|r| resolveOpcTarget(masterPart, &r.target).ok())
        .and_then(|tp| zip.readEntry(&tp).ok().flatten())
        .and_then(|bytes| parseThemeXml(&bytes).ok())
        .unwrap_or_default();

    let layoutParts: Vec<String> = rels
        .items
        .iter()
        .filter(|r| !r.external && r.relType.eq_ignore_ascii_case(slideLayoutRelType))
        .filter_map(|r| resolveOpcTarget(masterPart, &r.target).ok())
        .filter(|p| zip.entryInfo(p).is_some())
        .collect();

    let mut master = MasterCascade {
        partPath: masterPart.to_owned(),
        theme,
        clrMap: ColorMap::default(),
        background: None,
        titleStyle: TextStyleLevels::default(),
        bodyStyle: TextStyleLevels::default(),
        otherStyle: TextStyleLevels::default(),
        placeholders: Vec::new(),
    };

    // 提取 clrMap 与 txStyles（titleStyle / bodyStyle / otherStyle）
    let mut reader = Reader::from_reader(xml.as_slice());
    let mut depth = 0usize;
    let mut captureTag: Option<(&'static str, usize, usize)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let name = localName(qn.as_ref());
                match name {
                    "clrMap" => master.clrMap = ColorMap::fromXmlElement(e),
                    "titleStyle" if captureTag.is_none() => {
                        captureTag = Some(("titleStyle", depth, findTagStart(&xml, posBefore)));
                    }
                    "bodyStyle" if captureTag.is_none() => {
                        captureTag = Some(("bodyStyle", depth, findTagStart(&xml, posBefore)));
                    }
                    "otherStyle" if captureTag.is_none() => {
                        captureTag = Some(("otherStyle", depth, findTagStart(&xml, posBefore)));
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                if localName(e.name().as_ref()) == "clrMap" {
                    master.clrMap = ColorMap::fromXmlElement(e);
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((kind, startDepth, startByte)) = captureTag
                    && depth == startDepth
                {
                    if startByte < posAfter && posAfter <= xml.len() {
                        let styles = parseTextStyleLevelsXml(&xml[startByte..posAfter]);
                        match kind {
                            "titleStyle" => master.titleStyle = styles,
                            "bodyStyle" => master.bodyStyle = styles,
                            "otherStyle" => master.otherStyle = styles,
                            _ => {}
                        }
                    }
                    captureTag = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    let emptyDefault = TextStyleLevels::default();
    let ctx = SlideResolveContext {
        master: Some(&master),
        layout: None,
        clrMap: Some(&master.clrMap),
        defaultTextStyle: &emptyDefault,
    };
    let bg = parseBackgroundInXml(&xml, masterPart, &rels, &ctx);
    let placeholders = parsePlaceholderDefsInXml(&xml, masterPart, &rels, &ctx);
    master.background = bg;
    master.placeholders = placeholders;

    Ok((master, layoutParts))
}

fn parseSlideLayout<R: Read + Seek>(
    zip: &mut ZipPackage<R>,
    layoutPart: &str,
    masterPart: &str,
    master: &MasterCascade,
) -> Result<LayoutCascade, DocError> {
    let xml = zip
        .readEntry(layoutPart)?
        .ok_or_else(|| DocError::bad(format!("缺少版式部件：{layoutPart}")))?;
    validateSafeXml(&xml)?;
    let relsPart = relsPathForPart(layoutPart);
    let rels = zip
        .readEntry(&relsPart)
        .ok()
        .flatten()
        .and_then(|b| Relationships::parse(&b).ok())
        .unwrap_or_default();

    let mut name = String::new();
    let mut kind = String::new();
    let mut clrMapOvr: Option<ColorMap> = None;

    let mut reader = Reader::from_reader(xml.as_slice());
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e) | Event::Empty(ref e)) => {
                let qn = e.name();
                match localName(qn.as_ref()) {
                    "sldLayout" => {
                        if let Some(t) = readAttr(e, "type") {
                            kind = t;
                        }
                    }
                    "cSld" => {
                        if let Some(n) = readAttr(e, "name") {
                            name = n;
                        }
                    }
                    "overrideClrMapping" => {
                        clrMapOvr = Some(ColorMap::fromXmlElement(e));
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    let emptyDefault = TextStyleLevels::default();
    let effMap = clrMapOvr.as_ref().unwrap_or(&master.clrMap);
    let ctx = SlideResolveContext {
        master: Some(master),
        layout: None,
        clrMap: Some(effMap),
        defaultTextStyle: &emptyDefault,
    };
    let background = parseBackgroundInXml(&xml, layoutPart, &rels, &ctx);
    let placeholders = parsePlaceholderDefsInXml(&xml, layoutPart, &rels, &ctx);

    Ok(LayoutCascade {
        partPath: layoutPart.to_owned(),
        name,
        kind,
        masterPart: masterPart.to_owned(),
        clrMapOvr,
        background,
        placeholders,
    })
}

fn inspectSlideTopLevelMeta(xml: &[u8]) -> Result<(Option<ColorMap>, bool, usize), DocError> {
    let mut reader = Reader::from_reader(xml);
    let mut clrMapOvr = None;
    let mut hasPreservedAnimations = false;
    let mut spTreeEndOffset = xml.len();
    let mut depth = 0usize;
    let mut spTreeDepth: Option<usize> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                match localName(qn.as_ref()) {
                    "overrideClrMapping" => clrMapOvr = Some(ColorMap::fromXmlElement(e)),
                    "timing" | "transition" => hasPreservedAnimations = true,
                    "spTree" if spTreeDepth.is_none() => spTreeDepth = Some(depth),
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let qn = e.name();
                match localName(qn.as_ref()) {
                    "overrideClrMapping" => clrMapOvr = Some(ColorMap::fromXmlElement(e)),
                    "timing" | "transition" => hasPreservedAnimations = true,
                    _ => {}
                }
            }
            Ok(Event::End(_)) => {
                if let Some(d) = spTreeDepth
                    && depth == d
                {
                    spTreeEndOffset = findTagStart(xml, posBefore);
                    spTreeDepth = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => {
                return Err(DocError::bad("幻灯片 XML 扫描失败"));
            }
        }
    }

    Ok((clrMapOvr, hasPreservedAnimations, spTreeEndOffset))
}

/// 解析 `<p:spTree>` 或 `<dsp:spTree>`（SmartArt drawing）的顶层图形树，并返回每个顶层元素的原字节区间。
pub fn parseShapeTreeXml<R: Read + Seek>(
    xml: &[u8],
    partPath: &str,
    rels: &Relationships,
    zip: &mut ZipPackage<R>,
    ctx: &SlideResolveContext<'_>,
    isSmartArtDrawing: bool,
) -> Result<(Vec<SlideElement>, Vec<ElementSpanRecord>, bool), DocError> {
    let mut reader = Reader::from_reader(xml);
    let mut depth = 0usize;
    let mut spTreeDepth: Option<usize> = None;
    let mut activeChild: Option<(String, usize)> = None;
    let mut rawChildren: Vec<(String, usize, usize)> = Vec::new();

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let rawTag = e.name().as_ref().to_owned();
                let local = localName(&rawTag);
                depth += 1;
                if spTreeDepth.is_none() && local == "spTree" {
                    spTreeDepth = Some(depth);
                } else if let Some(td) = spTreeDepth
                    && depth == td + 1
                    && isDrawableTreeTag(local)
                {
                    activeChild = Some((rawTag, findTagStart(xml, posBefore)));
                }
            }
            Ok(Event::Empty(ref e)) => {
                let rawTag = e.name().as_ref().to_owned();
                let local = localName(&rawTag);
                if let Some(td) = spTreeDepth
                    && depth == td
                    && isDrawableTreeTag(local)
                {
                    let start = findTagStart(xml, posBefore);
                    let end = reader.buffer_position() as usize;
                    rawChildren.push((rawTag, start, end));
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some(td) = spTreeDepth {
                    if depth == td + 1
                        && let Some((tag, start)) = activeChild.take()
                    {
                        rawChildren.push((tag, start, posAfter));
                    } else if depth == td {
                        spTreeDepth = None;
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return Err(DocError::bad("幻灯片图形树 XML 解析失败")),
        }
    }

    let mut elements = Vec::with_capacity(rawChildren.len());
    let mut spans = Vec::with_capacity(rawChildren.len());
    let mut seenShapeIds = HashSet::new();
    let mut hasDuplicateShapeIds = false;

    for (orderIdx, (tagName, byteStart, byteEnd)) in rawChildren.into_iter().enumerate() {
        if byteStart >= byteEnd || byteEnd > xml.len() {
            continue;
        }
        let slice = &xml[byteStart..byteEnd];
        let local = localName(&tagName);
        if let Some(el) = parseSingleElementSlice(
            local,
            slice,
            orderIdx as u32,
            partPath,
            rels,
            zip,
            ctx,
            isSmartArtDrawing,
            0,
        ) {
            let key = el.key();
            if !seenShapeIds.insert(key.shapeId) {
                hasDuplicateShapeIds = true;
            }
            spans.push(ElementSpanRecord {
                key,
                tagName,
                byteStart,
                byteEnd,
            });
            elements.push(el);
        }
    }

    Ok((elements, spans, hasDuplicateShapeIds))
}

fn isDrawableTreeTag(local: &str) -> bool {
    matches!(
        local,
        "sp" | "cxnSp" | "pic" | "graphicFrame" | "grpSp" | "AlternateContent"
    )
}

const maxGroupNestingDepth: usize = 32;

#[allow(clippy::too_many_arguments)]
fn parseSingleElementSlice<R: Read + Seek>(
    localTag: &str,
    slice: &[u8],
    order: u32,
    partPath: &str,
    rels: &Relationships,
    zip: &mut ZipPackage<R>,
    ctx: &SlideResolveContext<'_>,
    isSmartArtDrawing: bool,
    groupDepth: usize,
) -> Option<SlideElement> {
    if groupDepth > maxGroupNestingDepth {
        return None;
    }
    match localTag {
        "sp" | "cxnSp" => parseShapeElement(slice, order, partPath, rels, ctx, localTag == "cxnSp"),
        "pic" => parsePicElement(slice, order, partPath, rels),
        "graphicFrame" => {
            parseGraphicFrameElement(slice, order, partPath, rels, zip, ctx, isSmartArtDrawing)
        }
        "grpSp" => parseGroupElement(
            slice,
            order,
            partPath,
            rels,
            zip,
            ctx,
            isSmartArtDrawing,
            groupDepth + 1,
        ),
        "AlternateContent" => {
            parseAlternateContentElement(slice, order, partPath, rels, zip, ctx, isSmartArtDrawing)
        }
        _ => None,
    }
}

fn parseShapeElement(
    slice: &[u8],
    order: u32,
    partPath: &str,
    rels: &Relationships,
    ctx: &SlideResolveContext<'_>,
    isConnector: bool,
) -> Option<SlideElement> {
    let mut reader = Reader::from_reader(slice);
    let mut shapeId = order + 1;
    let mut name = String::new();
    let mut isTextBox = false;
    let mut placeholder: Option<PlaceholderRef> = None;

    let mut spPrBytes: Option<&[u8]> = None;
    let mut styleBytes: Option<&[u8]> = None;
    let mut txBodyBytes: Option<&[u8]> = None;

    let mut depth = 0usize;
    let mut capture: Option<(&str, usize, usize)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if capture.is_none() {
                    match local {
                        "cNvPr" => {
                            if let Some(id) = readAttr(e, "id").and_then(|s| s.parse::<u32>().ok())
                            {
                                shapeId = id;
                            }
                            if let Some(n) = readAttr(e, "name") {
                                name = n;
                            }
                        }
                        "cNvSpPr" => {
                            if readAttr(e, "txBox").is_some_and(|v| v == "1" || v == "true") {
                                isTextBox = true;
                            }
                        }
                        "ph" => {
                            placeholder = Some(PlaceholderRef {
                                phType: readAttr(e, "type"),
                                phIdx: readAttr(e, "idx").and_then(|s| s.parse::<u32>().ok()),
                            });
                        }
                        "spPr" if depth == 2 => {
                            capture = Some(("spPr", depth, findTagStart(slice, posBefore)));
                        }
                        "style" if depth == 2 => {
                            capture = Some(("style", depth, findTagStart(slice, posBefore)));
                        }
                        "txBody" if depth == 2 => {
                            capture = Some(("txBody", depth, findTagStart(slice, posBefore)));
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if capture.is_none() {
                    let qn = e.name();
                    match localName(qn.as_ref()) {
                        "cNvPr" => {
                            if let Some(id) = readAttr(e, "id").and_then(|s| s.parse::<u32>().ok())
                            {
                                shapeId = id;
                            }
                            if let Some(n) = readAttr(e, "name") {
                                name = n;
                            }
                        }
                        "cNvSpPr" => {
                            if readAttr(e, "txBox").is_some_and(|v| v == "1" || v == "true") {
                                isTextBox = true;
                            }
                        }
                        "ph" => {
                            placeholder = Some(PlaceholderRef {
                                phType: readAttr(e, "type"),
                                phIdx: readAttr(e, "idx").and_then(|s| s.parse::<u32>().ok()),
                            });
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((tag, startDepth, startPos)) = capture
                    && depth == startDepth
                {
                    if startPos < posAfter && posAfter <= slice.len() {
                        let sub = &slice[startPos..posAfter];
                        match tag {
                            "spPr" => spPrBytes = Some(sub),
                            "style" => styleBytes = Some(sub),
                            "txBody" => txBodyBytes = Some(sub),
                            _ => {}
                        }
                    }
                    capture = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return None,
        }
    }

    let styleRefs = styleBytes.map(|b| parseShapeStyleRefs(b, ctx));
    let spProps = spPrBytes
        .map(|b| parseSpPrXml(b, partPath, rels, ctx))
        .unwrap_or_default();

    let transform = spProps
        .transform
        .or_else(|| {
            placeholder
                .as_ref()
                .and_then(|ph| ctx.resolvePlaceholderTransform(ph))
        })
        .unwrap_or_default();

    // 填充继承优先级：spPr 显式 > p:style/a:fillRef > 占位符继承 > None
    let fill = if spProps.explicitNoFill {
        None
    } else {
        spProps
            .fill
            .or_else(|| styleRefs.as_ref().and_then(|s| s.fill.clone()))
            .or_else(|| {
                placeholder
                    .as_ref()
                    .and_then(|ph| ctx.resolvePlaceholderFill(ph))
            })
    };

    // 描边继承优先级：spPr 显式 > p:style/a:lnRef > 占位符继承 > None
    let stroke = if spProps.explicitNoLine {
        None
    } else {
        spProps
            .stroke
            .or_else(|| styleRefs.as_ref().and_then(|s| s.stroke.clone()))
            .or_else(|| {
                placeholder
                    .as_ref()
                    .and_then(|ph| ctx.resolvePlaceholderStroke(ph))
            })
    };

    let presetName = spProps
        .presetGeom
        .or_else(|| {
            if isConnector {
                Some("line".to_owned())
            } else {
                None
            }
        })
        .unwrap_or_else(|| "rect".to_owned());

    let geometry = buildShapeGeometry(
        &presetName,
        spProps.adjustValues,
        spProps.customGeomXml,
        transform.cx,
        transform.cy,
    );

    let styleFontColor = styleRefs.as_ref().and_then(|s| s.fontColor);
    let textBody = txBodyBytes.map(|b| {
        parseTextBodyXml(b, placeholder.as_ref(), ctx, styleFontColor)
    });

    Some(SlideElement::Shape {
        key: ElementKey { shapeId, order },
        name,
        placeholder,
        transform,
        geometry: Box::new(geometry),
        fill,
        stroke,
        textBody: textBody.map(Box::new),
        isTextBox,
    })
}

fn parsePicElement(
    slice: &[u8],
    order: u32,
    partPath: &str,
    rels: &Relationships,
) -> Option<SlideElement> {
    let mut reader = Reader::from_reader(slice);
    let mut shapeId = order + 1;
    let mut name = String::new();
    let mut alt = String::new();
    let mut embedRelId: Option<String> = None;
    let mut cropRect: Option<CropRect> = None;
    let mut spPrBytes: Option<&[u8]> = None;

    let mut depth = 0usize;
    let mut spPrCapture: Option<(usize, usize)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if spPrCapture.is_none() {
                    match local {
                        "cNvPr" => {
                            if let Some(id) = readAttr(e, "id").and_then(|s| s.parse::<u32>().ok())
                            {
                                shapeId = id;
                            }
                            if let Some(n) = readAttr(e, "name") {
                                name = n;
                            }
                            if let Some(d) = readAttr(e, "descr") {
                                alt = d;
                            }
                        }
                        "blip" => {
                            if let Some(r) = readAttr(e, "embed") {
                                embedRelId = Some(r);
                            }
                        }
                        "srcRect" => {
                            cropRect = parseCropRect(e);
                        }
                        "spPr" if depth == 2 => {
                            spPrCapture = Some((depth, findTagStart(slice, posBefore)));
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if spPrCapture.is_none() {
                    let qn = e.name();
                    match localName(qn.as_ref()) {
                        "cNvPr" => {
                            if let Some(id) = readAttr(e, "id").and_then(|s| s.parse::<u32>().ok())
                            {
                                shapeId = id;
                            }
                            if let Some(n) = readAttr(e, "name") {
                                name = n;
                            }
                            if let Some(d) = readAttr(e, "descr") {
                                alt = d;
                            }
                        }
                        "blip" => {
                            if let Some(r) = readAttr(e, "embed") {
                                embedRelId = Some(r);
                            }
                        }
                        "srcRect" => {
                            cropRect = parseCropRect(e);
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((sd, sp)) = spPrCapture
                    && depth == sd
                {
                    if sp < posAfter && posAfter <= slice.len() {
                        spPrBytes = Some(&slice[sp..posAfter]);
                    }
                    spPrCapture = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return None,
        }
    }

    let transform = spPrBytes
        .and_then(parseTransformInXml)
        .unwrap_or_default();

    let assetId = embedRelId
        .as_deref()
        .and_then(|rid| resolveSafeMediaAsset(partPath, rels, rid))
        .unwrap_or_default();

    if assetId.is_empty() {
        return Some(SlideElement::PreservedObject {
            key: ElementKey { shapeId, order },
            name,
            transform,
            kindLabel: "媒体对象（已保留，保存时不丢失）".to_owned(),
            fallbackAssetId: None,
        });
    }

    Some(SlideElement::Image {
        key: ElementKey { shapeId, order },
        name,
        transform,
        assetId,
        cropRect,
        alt,
    })
}

fn parseGraphicFrameElement<R: Read + Seek>(
    slice: &[u8],
    order: u32,
    partPath: &str,
    rels: &Relationships,
    zip: &mut ZipPackage<R>,
    ctx: &SlideResolveContext<'_>,
    isSmartArtDrawing: bool,
) -> Option<SlideElement> {
    let mut reader = Reader::from_reader(slice);
    let mut shapeId = order + 1;
    let mut name = String::new();
    let mut graphicUri = String::new();
    let mut diagramDmRelId: Option<String> = None;
    let mut fallbackBlipRelId: Option<String> = None;
    let mut tblBytes: Option<&[u8]> = None;

    let mut depth = 0usize;
    let mut tblCapture: Option<(usize, usize)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if tblCapture.is_none() {
                    match local {
                        "cNvPr" => {
                            if let Some(id) = readAttr(e, "id").and_then(|s| s.parse::<u32>().ok())
                            {
                                shapeId = id;
                            }
                            if let Some(n) = readAttr(e, "name") {
                                name = n;
                            }
                        }
                        "graphicData" => {
                            if let Some(u) = readAttr(e, "uri") {
                                graphicUri = u;
                            }
                        }
                        "tbl" => {
                            tblCapture = Some((depth, findTagStart(slice, posBefore)));
                        }
                        "relIds" => {
                            if let Some(dm) = readAttr(e, "dm") {
                                diagramDmRelId = Some(dm);
                            }
                        }
                        "blip" => {
                            if fallbackBlipRelId.is_none()
                                && let Some(r) = readAttr(e, "embed")
                            {
                                fallbackBlipRelId = Some(r);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if tblCapture.is_none() {
                    let qn = e.name();
                    match localName(qn.as_ref()) {
                        "cNvPr" => {
                            if let Some(id) = readAttr(e, "id").and_then(|s| s.parse::<u32>().ok())
                            {
                                shapeId = id;
                            }
                            if let Some(n) = readAttr(e, "name") {
                                name = n;
                            }
                        }
                        "graphicData" => {
                            if let Some(u) = readAttr(e, "uri") {
                                graphicUri = u;
                            }
                        }
                        "relIds" => {
                            if let Some(dm) = readAttr(e, "dm") {
                                diagramDmRelId = Some(dm);
                            }
                        }
                        "blip" => {
                            if fallbackBlipRelId.is_none()
                                && let Some(r) = readAttr(e, "embed")
                            {
                                fallbackBlipRelId = Some(r);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((td, start)) = tblCapture
                    && depth == td
                {
                    if start < posAfter && posAfter <= slice.len() {
                        tblBytes = Some(&slice[start..posAfter]);
                    }
                    tblCapture = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return None,
        }
    }

    let transform = parseTransformInXml(slice).unwrap_or_default();

    // 1. 表格
    if let Some(tb) = tblBytes {
        let (colWidthsEmu, rows) = parseTableXml(tb, partPath, rels, ctx);
        return Some(SlideElement::Table {
            key: ElementKey { shapeId, order },
            name,
            transform,
            colWidthsEmu,
            rows,
        });
    }

    // 2. SmartArt（CDT-D5）
    if !isSmartArtDrawing
        && (graphicUri.contains("/diagram") || diagramDmRelId.is_some())
    {
        let drawing = loadSmartArtDrawingElements(
            zip,
            partPath,
            rels,
            diagramDmRelId.as_deref(),
            ctx,
        );
        return Some(SlideElement::SmartArt {
            key: ElementKey { shapeId, order },
            name,
            transform,
            drawing,
        });
    }

    // 3. 图表 / OLE / 其他原生对象
    let kindLabel = if graphicUri.contains("/chart") {
        "图表对象（原生对象，已保留，保存时不丢失）"
    } else if graphicUri.contains("/oleObject") {
        "OLE 嵌入对象（原生对象，已保留，保存时不丢失）"
    } else {
        "原生对象（已保留，保存时不丢失）"
    };

    let fallbackAssetId = fallbackBlipRelId
        .as_deref()
        .and_then(|rid| resolveSafeMediaAsset(partPath, rels, rid));

    Some(SlideElement::PreservedObject {
        key: ElementKey { shapeId, order },
        name,
        transform,
        kindLabel: kindLabel.to_owned(),
        fallbackAssetId,
    })
}

#[allow(clippy::too_many_arguments)]
fn parseGroupElement<R: Read + Seek>(
    slice: &[u8],
    order: u32,
    partPath: &str,
    rels: &Relationships,
    zip: &mut ZipPackage<R>,
    ctx: &SlideResolveContext<'_>,
    isSmartArtDrawing: bool,
    groupDepth: usize,
) -> Option<SlideElement> {
    if groupDepth > maxGroupNestingDepth {
        return None;
    }
    let mut reader = Reader::from_reader(slice);
    let mut shapeId = order + 1;
    let mut name = String::new();
    let mut grpSpPrBytes: Option<&[u8]> = None;
    let mut childSlices: Vec<(String, usize, usize)> = Vec::new();

    let mut depth = 0usize;
    let mut activeChild: Option<(String, usize)> = None;
    let mut grpSpPrCapture: Option<(usize, usize)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let rawTag = e.name().as_ref().to_owned();
                let local = localName(&rawTag);
                depth += 1;
                if depth == 2 && local == "grpSpPr" {
                    grpSpPrCapture = Some((depth, findTagStart(slice, posBefore)));
                } else if depth == 2 && isDrawableTreeTag(local) {
                    activeChild = Some((rawTag, findTagStart(slice, posBefore)));
                } else if depth <= 3 && activeChild.is_none() && local == "cNvPr" {
                    if let Some(id) = readAttr(e, "id").and_then(|s| s.parse::<u32>().ok()) {
                        shapeId = id;
                    }
                    if let Some(n) = readAttr(e, "name") {
                        name = n;
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                let rawTag = e.name().as_ref().to_owned();
                let local = localName(&rawTag);
                if depth <= 2 && activeChild.is_none() && local == "cNvPr" {
                    if let Some(id) = readAttr(e, "id").and_then(|s| s.parse::<u32>().ok()) {
                        shapeId = id;
                    }
                    if let Some(n) = readAttr(e, "name") {
                        name = n;
                    }
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((gd, start)) = grpSpPrCapture
                    && depth == gd
                {
                    if start < posAfter && posAfter <= slice.len() {
                        grpSpPrBytes = Some(&slice[start..posAfter]);
                    }
                    grpSpPrCapture = None;
                } else if depth == 2
                    && let Some((tag, start)) = activeChild.take()
                {
                    childSlices.push((tag, start, posAfter));
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return None,
        }
    }

    let (transform, childSpace) = grpSpPrBytes
        .map(parseGroupTransformInXml)
        .unwrap_or_else(|| {
            (
                TransformEmu::default(),
                ChildTransformSpace {
                    chX: 0,
                    chY: 0,
                    chCx: defaultSlideWidthEmu,
                    chCy: defaultSlideHeightEmu,
                },
            )
        });

    let mut children = Vec::with_capacity(childSlices.len());
    for (idx, (tag, start, end)) in childSlices.into_iter().enumerate() {
        if start < end
            && end <= slice.len()
            && let Some(el) = parseSingleElementSlice(
                localName(&tag),
                &slice[start..end],
                idx as u32,
                partPath,
                rels,
                zip,
                ctx,
                isSmartArtDrawing,
                groupDepth,
            )
        {
            children.push(el);
        }
    }

    Some(SlideElement::Group {
        key: ElementKey { shapeId, order },
        name,
        transform,
        childSpace,
        children,
    })
}

fn parseAlternateContentElement<R: Read + Seek>(
    slice: &[u8],
    order: u32,
    partPath: &str,
    rels: &Relationships,
    zip: &mut ZipPackage<R>,
    ctx: &SlideResolveContext<'_>,
    isSmartArtDrawing: bool,
) -> Option<SlideElement> {
    // 提取 mc:Fallback 中的回退预览图（如有）与边界框；始终返回 PreservedObject 以确保原 AlternateContent XML 写回不丢件
    let mut reader = Reader::from_reader(slice);
    let mut shapeId = order + 1;
    let mut name = String::new();
    let mut fallbackBlipRelId: Option<String> = None;
    let mut inFallback = false;
    let mut fallbackChild: Option<(String, usize, usize)> = None;
    let mut depth = 0usize;
    let mut fbDepth = 0usize;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let rawTag = e.name().as_ref().to_owned();
                let local = localName(&rawTag);
                if local == "Fallback" {
                    inFallback = true;
                    fbDepth = depth;
                } else if inFallback && depth == fbDepth + 1 && isDrawableTreeTag(local) && fallbackChild.is_none() {
                    fallbackChild = Some((rawTag, depth, findTagStart(slice, posBefore)));
                } else if local == "cNvPr" {
                    if let Some(id) = readAttr(e, "id").and_then(|s| s.parse::<u32>().ok()) {
                        shapeId = id;
                    }
                    if name.is_empty()
                        && let Some(n) = readAttr(e, "name")
                    {
                        name = n;
                    }
                } else if inFallback
                    && local == "blip"
                    && fallbackBlipRelId.is_none()
                    && let Some(r) = readAttr(e, "embed")
                {
                    fallbackBlipRelId = Some(r);
                }
            }
            Ok(Event::Empty(ref e)) => {
                let qn = e.name();
                let local = localName(qn.as_ref());
                if local == "cNvPr" {
                    if let Some(id) = readAttr(e, "id").and_then(|s| s.parse::<u32>().ok()) {
                        shapeId = id;
                    }
                    if name.is_empty()
                        && let Some(n) = readAttr(e, "name")
                    {
                        name = n;
                    }
                } else if inFallback
                    && local == "blip"
                    && fallbackBlipRelId.is_none()
                    && let Some(r) = readAttr(e, "embed")
                {
                    fallbackBlipRelId = Some(r);
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((tag, cd, start)) = fallbackChild.clone()
                    && depth == cd
                {
                    // 仅当 mc:Fallback 解析出只读的 SmartArt 时透传；表格等可编辑元素必须保持 PreservedObject，避免误删或写坏 mc:Choice
                    if localName(&tag) == "graphicFrame"
                        && start < posAfter
                        && posAfter <= slice.len()
                        && let Some(el @ SlideElement::SmartArt { .. }) = parseGraphicFrameElement(
                            &slice[start..posAfter],
                            order,
                            partPath,
                            rels,
                            zip,
                            ctx,
                            isSmartArtDrawing,
                        )
                    {
                        return Some(el);
                    }
                    fallbackChild = None;
                }
                if inFallback && depth == fbDepth {
                    inFallback = false;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    let transform = parseTransformInXml(slice).unwrap_or_default();
    let fallbackAssetId = fallbackBlipRelId
        .as_deref()
        .and_then(|rid| resolveSafeMediaAsset(partPath, rels, rid));

    Some(SlideElement::PreservedObject {
        key: ElementKey { shapeId, order },
        name,
        transform,
        kindLabel: "扩展原生对象（AlternateContent，已保留）".to_owned(),
        fallbackAssetId,
    })
}

fn parseTableXml(
    slice: &[u8],
    partPath: &str,
    rels: &Relationships,
    ctx: &SlideResolveContext<'_>,
) -> (Vec<i64>, Vec<PptTableRow>) {
    let mut reader = Reader::from_reader(slice);
    let mut colWidthsEmu = Vec::new();
    let mut rows = Vec::new();

    let mut depth = 0usize;
    let mut currentRowHeight = 370_840i64;
    let mut currentRowCells: Vec<PptTableCell> = Vec::new();
    let mut inRow = false;
    let mut tcCapture: Option<(usize, usize, u32, u32, bool, bool)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if tcCapture.is_none() {
                    match local {
                        "gridCol" => {
                            if let Some(w) = readAttr(e, "w").and_then(|s| s.parse::<i64>().ok()) {
                                colWidthsEmu.push(w.max(127_000));
                            }
                        }
                        "tr" => {
                            inRow = true;
                            currentRowCells.clear();
                            currentRowHeight = readAttr(e, "h")
                                .and_then(|s| s.parse::<i64>().ok())
                                .unwrap_or(370_840)
                                .max(127_000);
                        }
                        "tc" if inRow => {
                            let gridSpan = readAttr(e, "gridSpan")
                                .and_then(|s| s.parse::<u32>().ok())
                                .unwrap_or(1)
                                .max(1);
                            let rowSpan = readAttr(e, "rowSpan")
                                .and_then(|s| s.parse::<u32>().ok())
                                .unwrap_or(1)
                                .max(1);
                            let hMerge =
                                readAttr(e, "hMerge").is_some_and(|v| v == "1" || v == "true");
                            let vMerge =
                                readAttr(e, "vMerge").is_some_and(|v| v == "1" || v == "true");
                            tcCapture = Some((
                                depth,
                                findTagStart(slice, posBefore),
                                gridSpan,
                                rowSpan,
                                hMerge,
                                vMerge,
                            ));
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if tcCapture.is_none() {
                    let qn = e.name();
                    let local = localName(qn.as_ref());
                    if local == "gridCol"
                        && let Some(w) = readAttr(e, "w").and_then(|s| s.parse::<i64>().ok())
                    {
                        colWidthsEmu.push(w.max(127_000));
                    } else if local == "tc" && inRow {
                        currentRowCells.push(PptTableCell {
                            textBody: TextBodyIr::default(),
                            fill: None,
                            gridSpan: 1,
                            rowSpan: 1,
                            hMerge: readAttr(e, "hMerge")
                                .is_some_and(|v| v == "1" || v == "true"),
                            vMerge: readAttr(e, "vMerge")
                                .is_some_and(|v| v == "1" || v == "true"),
                            borderColor: None,
                        });
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let posAfter = reader.buffer_position() as usize;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if let Some((td, start, gridSpan, rowSpan, hMerge, vMerge)) = tcCapture
                    && depth == td
                {
                    if start < posAfter && posAfter <= slice.len() {
                        let cellSlice = &slice[start..posAfter];
                        let cell = parseTableCellXml(
                            cellSlice, partPath, rels, ctx, gridSpan, rowSpan, hMerge, vMerge,
                        );
                        currentRowCells.push(cell);
                    }
                    tcCapture = None;
                } else if local == "tr" && inRow {
                    rows.push(PptTableRow {
                        heightEmu: currentRowHeight,
                        cells: std::mem::take(&mut currentRowCells),
                    });
                    inRow = false;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    (colWidthsEmu, rows)
}

#[allow(clippy::too_many_arguments)]
fn parseTableCellXml(
    slice: &[u8],
    partPath: &str,
    rels: &Relationships,
    ctx: &SlideResolveContext<'_>,
    gridSpan: u32,
    rowSpan: u32,
    hMerge: bool,
    vMerge: bool,
) -> PptTableCell {
    let mut reader = Reader::from_reader(slice);
    let mut txBodySlice: Option<&[u8]> = None;
    let mut tcPrSlice: Option<&[u8]> = None;
    let mut depth = 0usize;
    let mut cap: Option<(&str, usize, usize)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                if cap.is_none() && depth == 2 {
                    let qn = e.name();
                    match localName(qn.as_ref()) {
                        "txBody" => cap = Some(("txBody", depth, findTagStart(slice, posBefore))),
                        "tcPr" => cap = Some(("tcPr", depth, findTagStart(slice, posBefore))),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((tag, d, start)) = cap
                    && depth == d
                {
                    if start < posAfter && posAfter <= slice.len() {
                        match tag {
                            "txBody" => txBodySlice = Some(&slice[start..posAfter]),
                            "tcPr" => tcPrSlice = Some(&slice[start..posAfter]),
                            _ => {}
                        }
                    }
                    cap = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    let textBody = txBodySlice
        .map(|b| parseTextBodyXml(b, None, ctx, None))
        .unwrap_or_default();
    let (fill, borderColor) = tcPrSlice
        .map(|b| {
            let f = parseFirstFillInXml(b, partPath, rels, ctx);
            let bc = parseFirstStrokeInXml(b, ctx).map(|s| s.color);
            (f, bc)
        })
        .unwrap_or((None, None));

    PptTableCell {
        textBody,
        fill,
        gridSpan,
        rowSpan,
        hMerge,
        vMerge,
        borderColor,
    }
}

struct ShapeStyleRefs {
    fill: Option<FillStyle>,
    stroke: Option<StrokeStyle>,
    fontColor: Option<Rgba>,
}

fn parseShapeStyleRefs(slice: &[u8], ctx: &SlideResolveContext<'_>) -> ShapeStyleRefs {
    let mut reader = Reader::from_reader(slice);
    let mut out = ShapeStyleRefs {
        fill: None,
        stroke: None,
        fontColor: None,
    };
    let mut depth = 0usize;
    let mut activeRef: Option<(&str, usize, usize, u32)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                if activeRef.is_none() {
                    let qn = e.name();
                    let local = localName(qn.as_ref());
                    if matches!(local, "fillRef" | "lnRef" | "fontRef") {
                        let idx = readAttr(e, "idx")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0);
                        activeRef = Some((
                            match local {
                                "fillRef" => "fillRef",
                                "lnRef" => "lnRef",
                                _ => "fontRef",
                            },
                            depth,
                            findTagStart(slice, posBefore),
                            idx,
                        ));
                    }
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((tag, d, start, idx)) = activeRef
                    && depth == d
                {
                    if start < posAfter
                        && posAfter <= slice.len()
                        && let Some(colorSpec) = parseFirstColorInXml(&slice[start..posAfter])
                    {
                        let rgba = ctx.resolveColor(&colorSpec, None);
                        match tag {
                            "fillRef" if idx > 0 => {
                                out.fill = Some(FillStyle::Solid {
                                    color: rgbaToHex(rgba),
                                    alpha: rgbaAlpha(rgba),
                                });
                            }
                            "lnRef" if idx > 0 => {
                                out.stroke = Some(StrokeStyle {
                                    color: rgbaToHex(rgba),
                                    alpha: rgbaAlpha(rgba),
                                    widthEmu: 12_700,
                                    dash: "solid".to_owned(),
                                });
                            }
                            "fontRef" => {
                                out.fontColor = Some(rgba);
                            }
                            _ => {}
                        }
                    }
                    activeRef = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    out
}

#[derive(Default)]
struct ParsedSpPr {
    transform: Option<TransformEmu>,
    presetGeom: Option<String>,
    adjustValues: BTreeMap<String, i64>,
    customGeomXml: Option<String>,
    fill: Option<FillStyle>,
    explicitNoFill: bool,
    stroke: Option<StrokeStyle>,
    explicitNoLine: bool,
}

fn parseSpPrXml(
    slice: &[u8],
    partPath: &str,
    rels: &Relationships,
    ctx: &SlideResolveContext<'_>,
) -> ParsedSpPr {
    let mut out = ParsedSpPr {
        transform: parseTransformInXml(slice),
        ..Default::default()
    };

    let mut reader = Reader::from_reader(slice);
    let mut depth = 0usize;
    let mut inPrstGeom = false;
    let mut capture: Option<(&str, usize, usize)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if capture.is_none() {
                    match local {
                        "prstGeom" if depth == 2 => {
                            out.presetGeom = readAttr(e, "prst");
                            inPrstGeom = true;
                        }
                        "custGeom" if depth == 2 => {
                            capture = Some(("custGeom", depth, findTagStart(slice, posBefore)));
                        }
                        "solidFill" | "gradFill" | "blipFill" if depth == 2 => {
                            capture = Some(("fill", depth, findTagStart(slice, posBefore)));
                        }
                        "ln" if depth == 2 => {
                            capture = Some(("ln", depth, findTagStart(slice, posBefore)));
                        }
                        "noFill" if depth == 2 => {
                            out.explicitNoFill = true;
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if capture.is_none() {
                    let qn = e.name();
                    let local = localName(qn.as_ref());
                    match local {
                        "prstGeom" if depth == 1 => {
                            out.presetGeom = readAttr(e, "prst");
                        }
                        "gd" if inPrstGeom => {
                            if let (Some(n), Some(f)) = (readAttr(e, "name"), readAttr(e, "fmla"))
                                && let Some(v) =
                                    f.strip_prefix("val ").and_then(|r| r.trim().parse::<i64>().ok())
                            {
                                out.adjustValues.insert(n, v);
                            }
                        }
                        "noFill" if depth == 1 => {
                            out.explicitNoFill = true;
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let posAfter = reader.buffer_position() as usize;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if local == "prstGeom" && depth == 2 {
                    inPrstGeom = false;
                }
                if let Some((tag, d, start)) = capture
                    && depth == d
                {
                    if start < posAfter && posAfter <= slice.len() {
                        let sub = &slice[start..posAfter];
                        match tag {
                            "custGeom" => {
                                out.customGeomXml =
                                    Some(String::from_utf8_lossy(sub).into_owned());
                            }
                            "fill" => {
                                out.fill = parseFirstFillInXml(sub, partPath, rels, ctx);
                            }
                            "ln" => {
                                if containsLocalTag(sub, "noFill") {
                                    out.explicitNoLine = true;
                                } else {
                                    out.stroke = parseFirstStrokeInXml(sub, ctx);
                                }
                            }
                            _ => {}
                        }
                    }
                    capture = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    out
}

fn containsLocalTag(xml: &[u8], expected: &str) -> bool {
    let mut reader = Reader::from_reader(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e) | Event::Empty(ref e)) => {
                if localName(e.name().as_ref()) == expected {
                    return true;
                }
            }
            Ok(Event::Eof) | Err(_) => return false,
            Ok(_) => {}
        }
    }
}

fn parsePlaceholderDefsInXml(
    xml: &[u8],
    partPath: &str,
    rels: &Relationships,
    ctx: &SlideResolveContext<'_>,
) -> Vec<PlaceholderDef> {
    let mut reader = Reader::from_reader(xml);
    let mut depth = 0usize;
    let mut spTreeDepth: Option<usize> = None;
    let mut activeSp: Option<(usize, usize)> = None;
    let mut out = Vec::new();

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if spTreeDepth.is_none() && local == "spTree" {
                    spTreeDepth = Some(depth);
                } else if let Some(td) = spTreeDepth
                    && depth == td + 1
                    && local == "sp"
                {
                    activeSp = Some((depth, findTagStart(xml, posBefore)));
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((sd, start)) = activeSp
                    && depth == sd
                {
                    if start < posAfter
                        && posAfter <= xml.len()
                        && let Some(def) =
                            parseSinglePlaceholderDef(&xml[start..posAfter], partPath, rels, ctx)
                    {
                        out.push(def);
                    }
                    activeSp = None;
                } else if let Some(td) = spTreeDepth
                    && depth == td
                {
                    spTreeDepth = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    out
}

fn parseSinglePlaceholderDef(
    slice: &[u8],
    partPath: &str,
    rels: &Relationships,
    ctx: &SlideResolveContext<'_>,
) -> Option<PlaceholderDef> {
    let mut reader = Reader::from_reader(slice);
    let mut ph: Option<PlaceholderRef> = None;
    let mut spPrBytes: Option<&[u8]> = None;
    let mut lstStyleBytes: Option<&[u8]> = None;
    let mut anchor: Option<TextAnchor> = None;
    let mut insets: Option<[i64; 4]> = None;
    let mut depth = 0usize;
    let mut cap: Option<(&str, usize, usize)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if cap.is_none() {
                    match local {
                        "ph" => {
                            ph = Some(PlaceholderRef {
                                phType: readAttr(e, "type"),
                                phIdx: readAttr(e, "idx").and_then(|s| s.parse::<u32>().ok()),
                            });
                        }
                        "spPr" if depth == 2 => {
                            cap = Some(("spPr", depth, findTagStart(slice, posBefore)));
                        }
                        "lstStyle" => {
                            cap = Some(("lstStyle", depth, findTagStart(slice, posBefore)));
                        }
                        "bodyPr" => {
                            let (a, ins, _) = parseBodyPrAttrs(e);
                            anchor = a;
                            insets = ins;
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if cap.is_none() {
                    let qn = e.name();
                    match localName(qn.as_ref()) {
                        "ph" => {
                            ph = Some(PlaceholderRef {
                                phType: readAttr(e, "type"),
                                phIdx: readAttr(e, "idx").and_then(|s| s.parse::<u32>().ok()),
                            });
                        }
                        "bodyPr" => {
                            let (a, ins, _) = parseBodyPrAttrs(e);
                            anchor = a;
                            insets = ins;
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((tag, d, start)) = cap
                    && depth == d
                {
                    if start < posAfter && posAfter <= slice.len() {
                        match tag {
                            "spPr" => spPrBytes = Some(&slice[start..posAfter]),
                            "lstStyle" => lstStyleBytes = Some(&slice[start..posAfter]),
                            _ => {}
                        }
                    }
                    cap = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    let phRef = ph?;
    let spPr = spPrBytes
        .map(|b| parseSpPrXml(b, partPath, rels, ctx))
        .unwrap_or_default();
    let lstStyle = lstStyleBytes
        .map(parseTextStyleLevelsXml)
        .unwrap_or_default();

    Some(PlaceholderDef {
        phType: phRef.phType,
        phIdx: phRef.phIdx,
        transform: spPr.transform,
        anchor,
        insets,
        lstStyle,
        fill: spPr.fill,
        stroke: spPr.stroke,
        presetGeom: spPr.presetGeom,
    })
}

fn parseBackgroundInXml(
    xml: &[u8],
    partPath: &str,
    rels: &Relationships,
    ctx: &SlideResolveContext<'_>,
) -> Option<SlideBackground> {
    let mut reader = Reader::from_reader(xml);
    let mut depth = 0usize;
    let mut bgCap: Option<(usize, usize)> = None;
    let mut bgSlice: Option<&[u8]> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                if bgCap.is_none() && localName(e.name().as_ref()) == "bg" {
                    bgCap = Some((depth, findTagStart(xml, posBefore)));
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((d, start)) = bgCap
                    && depth == d
                {
                    if start < posAfter && posAfter <= xml.len() {
                        bgSlice = Some(&xml[start..posAfter]);
                    }
                    break;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    let slice = bgSlice?;
    // 1. bgPr（显式 solidFill / gradFill / blipFill）
    if let Some(fill) = parseFirstFillInXml(slice, partPath, rels, ctx) {
        return match fill {
            FillStyle::Solid { color, alpha } => Some(SlideBackground::Solid { color, alpha }),
            FillStyle::LinearGradient { angleDeg, stops } => {
                Some(SlideBackground::LinearGradient { angleDeg, stops })
            }
            FillStyle::RadialGradient { stops } => Some(SlideBackground::RadialGradient { stops }),
            FillStyle::Picture { assetId, alpha } => {
                Some(SlideBackground::Image { assetId, alpha })
            }
            FillStyle::None => None,
        };
    }

    // 2. bgRef（引用主题填充颜色）
    if let Some(colorSpec) = parseFirstColorInXml(slice) {
        let rgba = ctx.resolveColor(&colorSpec, None);
        return Some(SlideBackground::Solid {
            color: rgbaToHex(rgba),
            alpha: rgbaAlpha(rgba),
        });
    }

    None
}

fn parseFirstFillInXml(
    slice: &[u8],
    partPath: &str,
    rels: &Relationships,
    ctx: &SlideResolveContext<'_>,
) -> Option<FillStyle> {
    let mut reader = Reader::from_reader(slice);
    let mut depth = 0usize;
    let mut cap: Option<(&str, usize, usize)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                if cap.is_none() {
                    let qn = e.name();
                    let local = localName(qn.as_ref());
                    match local {
                        "solidFill" => {
                            cap = Some(("solidFill", depth, findTagStart(slice, posBefore)));
                        }
                        "gradFill" => {
                            cap = Some(("gradFill", depth, findTagStart(slice, posBefore)));
                        }
                        "blipFill" => {
                            cap = Some(("blipFill", depth, findTagStart(slice, posBefore)));
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((tag, d, start)) = cap
                    && depth == d
                {
                    if start < posAfter && posAfter <= slice.len() {
                        let sub = &slice[start..posAfter];
                        return match tag {
                            "solidFill" => parseFirstColorInXml(sub).map(|spec| {
                                let rgba = ctx.resolveColor(&spec, None);
                                FillStyle::Solid {
                                    color: rgbaToHex(rgba),
                                    alpha: rgbaAlpha(rgba),
                                }
                            }),
                            "gradFill" => parseGradFillXml(sub, ctx),
                            "blipFill" => parseBlipFillXml(sub, partPath, rels),
                            _ => None,
                        };
                    }
                    cap = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    None
}

fn parseGradFillXml(slice: &[u8], ctx: &SlideResolveContext<'_>) -> Option<FillStyle> {
    let mut reader = Reader::from_reader(slice);
    let mut stops = Vec::new();
    let mut angleDeg = 0.0f32;
    let mut isRadial = false;
    let mut depth = 0usize;
    let mut gsCap: Option<(usize, usize, f32)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if gsCap.is_none() {
                    match local {
                        "gs" => {
                            let pos = readAttr(e, "pos")
                                .and_then(|s| s.parse::<f32>().ok())
                                .unwrap_or(0.0)
                                / 100_000.0;
                            gsCap = Some((depth, findTagStart(slice, posBefore), pos));
                        }
                        "lin" => {
                            if let Some(ang) = readAttr(e, "ang").and_then(|s| s.parse::<f32>().ok())
                            {
                                angleDeg = ang / 60_000.0;
                            }
                        }
                        "path" => {
                            isRadial = true;
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if gsCap.is_none() {
                    let qn = e.name();
                    match localName(qn.as_ref()) {
                        "lin" => {
                            if let Some(ang) = readAttr(e, "ang").and_then(|s| s.parse::<f32>().ok())
                            {
                                angleDeg = ang / 60_000.0;
                            }
                        }
                        "path" => isRadial = true,
                        _ => {}
                    }
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((d, start, pos)) = gsCap
                    && depth == d
                {
                    if start < posAfter
                        && posAfter <= slice.len()
                        && let Some(spec) = parseFirstColorInXml(&slice[start..posAfter])
                    {
                        stops.push(ctx.resolveGradientStop(pos, &spec, None));
                    }
                    gsCap = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    if stops.is_empty() {
        return None;
    }
    stops.sort_by(|a, b| a.position.total_cmp(&b.position));
    if isRadial {
        Some(FillStyle::RadialGradient { stops })
    } else {
        Some(FillStyle::LinearGradient { angleDeg, stops })
    }
}

fn parseBlipFillXml(slice: &[u8], partPath: &str, rels: &Relationships) -> Option<FillStyle> {
    let mut reader = Reader::from_reader(slice);
    let mut embedId: Option<String> = None;
    let mut alpha = 1.0f32;
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e) | Event::Empty(ref e)) => {
                let qn = e.name();
                match localName(qn.as_ref()) {
                    "blip" => {
                        if let Some(r) = readAttr(e, "embed") {
                            embedId = Some(r);
                        }
                    }
                    "alphaModFix" => {
                        if let Some(amt) = readAttr(e, "amt").and_then(|s| s.parse::<f32>().ok()) {
                            alpha = (amt / 100_000.0).clamp(0.0, 1.0);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    let assetId = embedId
        .as_deref()
        .and_then(|rid| resolveSafeMediaAsset(partPath, rels, rid))?;
    Some(FillStyle::Picture { assetId, alpha })
}

fn parseFirstStrokeInXml(slice: &[u8], ctx: &SlideResolveContext<'_>) -> Option<StrokeStyle> {
    let mut reader = Reader::from_reader(slice);
    let mut widthEmu = 12_700i64;
    let mut dash = "solid".to_owned();
    let mut hasNoFill = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e) | Event::Empty(ref e)) => {
                let qn = e.name();
                match localName(qn.as_ref()) {
                    "ln" | "lnL" | "lnR" | "lnT" | "lnB" => {
                        if let Some(w) = readAttr(e, "w").and_then(|s| s.parse::<i64>().ok()) {
                            widthEmu = w.max(0);
                        }
                    }
                    "prstDash" => {
                        if let Some(v) = readAttr(e, "val") {
                            dash = v;
                        }
                    }
                    "noFill" => hasNoFill = true,
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }

    if hasNoFill {
        return None;
    }
    let colorSpec = parseFirstColorInXml(slice)?;
    let rgba = ctx.resolveColor(&colorSpec, None);
    Some(StrokeStyle {
        color: rgbaToHex(rgba),
        alpha: rgbaAlpha(rgba),
        widthEmu: widthEmu.max(6_350),
        dash,
    })
}

fn parseFirstColorInXml(slice: &[u8]) -> Option<RawColorSpec> {
    let mut reader = Reader::from_reader(slice);
    let mut base: Option<RawColorBase> = None;
    let mut transforms = Vec::new();
    let mut depth = 0usize;
    let mut colorDepth: Option<usize> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if base.is_none() {
                    if let Some(b) = parseColorStartElement(local, e) {
                        base = Some(b);
                        colorDepth = Some(depth);
                    }
                } else if colorDepth.is_some()
                    && let Some(op) = parseColorTransformElement(local, e)
                {
                    transforms.push(op);
                }
            }
            Ok(Event::Empty(ref e)) => {
                let qn = e.name();
                let local = localName(qn.as_ref());
                if base.is_none() {
                    if let Some(b) = parseColorStartElement(local, e) {
                        return Some(RawColorSpec {
                            base: b,
                            transforms: Vec::new(),
                        });
                    }
                } else if colorDepth.is_some()
                    && let Some(op) = parseColorTransformElement(local, e)
                {
                    transforms.push(op);
                }
            }
            Ok(Event::End(_)) => {
                if let Some(cd) = colorDepth
                    && depth == cd
                {
                    return base.map(|b| RawColorSpec {
                        base: b,
                        transforms,
                    });
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }

    base.map(|b| RawColorSpec {
        base: b,
        transforms,
    })
}

fn parseColorStartElement(local: &str, e: &BytesStart<'_>) -> Option<RawColorBase> {
    match local {
        "srgbClr" => readAttr(e, "val")
            .and_then(|v| Rgba::fromHex(&v))
            .map(RawColorBase::Srgb),
        "schemeClr" => readAttr(e, "val").map(RawColorBase::Scheme),
        "prstClr" => readAttr(e, "val").map(RawColorBase::Preset),
        "sysClr" => readAttr(e, "lastClr")
            .and_then(|v| Rgba::fromHex(&v))
            .map(RawColorBase::Sys),
        _ => None,
    }
}

fn parseColorTransformElement(local: &str, e: &BytesStart<'_>) -> Option<ColorTransformOp> {
    let val = readAttr(e, "val").and_then(|s| s.parse::<i32>().ok());
    match local {
        "tint" => val.map(|v| ColorTransformOp::Base(ColorTransform::Tint(v))),
        "shade" => val.map(|v| ColorTransformOp::Base(ColorTransform::Shade(v))),
        "lumMod" => val.map(|v| ColorTransformOp::Base(ColorTransform::LumMod(v))),
        "lumOff" => val.map(|v| ColorTransformOp::Base(ColorTransform::LumOff(v))),
        "satMod" => val.map(|v| ColorTransformOp::Base(ColorTransform::SatMod(v))),
        "satOff" => val.map(ColorTransformOp::SatOff),
        "alpha" => val.map(|v| ColorTransformOp::Base(ColorTransform::Alpha(v))),
        "alphaMod" => val.map(ColorTransformOp::AlphaMod),
        "alphaOff" => val.map(ColorTransformOp::AlphaOff),
        "comp" => Some(ColorTransformOp::Comp),
        "inv" => Some(ColorTransformOp::Inv),
        _ => None,
    }
}

fn parseTransformInXml(slice: &[u8]) -> Option<TransformEmu> {
    let mut reader = Reader::from_reader(slice);
    let mut found = false;
    let mut t = TransformEmu::default();
    let mut inXfrm = false;
    let mut depth = 0usize;
    let mut xfrmDepth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if !inXfrm && local == "xfrm" {
                    inXfrm = true;
                    found = true;
                    xfrmDepth = depth;
                    applyXfrmAttrs(e, &mut t);
                } else if inXfrm {
                    applyOffExtAttrs(local, e, &mut t);
                }
            }
            Ok(Event::Empty(ref e)) => {
                let qn = e.name();
                let local = localName(qn.as_ref());
                if inXfrm {
                    applyOffExtAttrs(local, e, &mut t);
                }
            }
            Ok(Event::End(_)) => {
                if inXfrm && depth == xfrmDepth {
                    break;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }

    if found { Some(t) } else { None }
}

fn parseGroupTransformInXml(slice: &[u8]) -> (TransformEmu, ChildTransformSpace) {
    let mut reader = Reader::from_reader(slice);
    let mut t = TransformEmu::default();
    let mut cs = ChildTransformSpace {
        chX: 0,
        chY: 0,
        chCx: 0,
        chCy: 0,
    };
    let mut inXfrm = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e) | Event::Empty(ref e)) => {
                let qn = e.name();
                let local = localName(qn.as_ref());
                if local == "xfrm" {
                    inXfrm = true;
                    applyXfrmAttrs(e, &mut t);
                } else if inXfrm {
                    match local {
                        "off" | "ext" => applyOffExtAttrs(local, e, &mut t),
                        "chOff" => {
                            if let Some(x) = readAttr(e, "x").and_then(|s| s.parse::<i64>().ok()) {
                                cs.chX = x;
                            }
                            if let Some(y) = readAttr(e, "y").and_then(|s| s.parse::<i64>().ok()) {
                                cs.chY = y;
                            }
                        }
                        "chExt" => {
                            if let Some(cx) = readAttr(e, "cx").and_then(|s| s.parse::<i64>().ok())
                            {
                                cs.chCx = cx;
                            }
                            if let Some(cy) = readAttr(e, "cy").and_then(|s| s.parse::<i64>().ok())
                            {
                                cs.chCy = cy;
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }

    if cs.chCx <= 0 {
        cs.chCx = t.cx.max(1);
    }
    if cs.chCy <= 0 {
        cs.chCy = t.cy.max(1);
    }
    (t, cs)
}

fn applyXfrmAttrs(e: &BytesStart<'_>, t: &mut TransformEmu) {
    if let Some(rot) = readAttr(e, "rot").and_then(|s| s.parse::<f32>().ok()) {
        t.rotDeg = rot / 60_000.0;
    }
    if let Some(fh) = readAttr(e, "flipH") {
        t.flipH = fh == "1" || fh.eq_ignore_ascii_case("true");
    }
    if let Some(fv) = readAttr(e, "flipV") {
        t.flipV = fv == "1" || fv.eq_ignore_ascii_case("true");
    }
}

fn applyOffExtAttrs(local: &str, e: &BytesStart<'_>, t: &mut TransformEmu) {
    match local {
        "off" => {
            if let Some(x) = readAttr(e, "x").and_then(|s| s.parse::<i64>().ok()) {
                t.x = x;
            }
            if let Some(y) = readAttr(e, "y").and_then(|s| s.parse::<i64>().ok()) {
                t.y = y;
            }
        }
        "ext" => {
            if let Some(cx) = readAttr(e, "cx").and_then(|s| s.parse::<i64>().ok()) {
                t.cx = cx;
            }
            if let Some(cy) = readAttr(e, "cy").and_then(|s| s.parse::<i64>().ok()) {
                t.cy = cy;
            }
        }
        _ => {}
    }
}

fn parseCropRect(e: &BytesStart<'_>) -> Option<CropRect> {
    let parsePct = |k: &str| {
        readAttr(e, k)
            .and_then(|s| s.parse::<f32>().ok())
            .map(|v| (v / 100_000.0).clamp(0.0, 0.95))
            .unwrap_or(0.0)
    };
    let l = parsePct("l");
    let t = parsePct("t");
    let r = parsePct("r");
    let b = parsePct("b");
    if l == 0.0 && t == 0.0 && r == 0.0 && b == 0.0 {
        None
    } else {
        Some(CropRect {
            left: l,
            top: t,
            right: r,
            bottom: b,
        })
    }
}

fn parseBodyPrAttrs(e: &BytesStart<'_>) -> (Option<TextAnchor>, Option<[i64; 4]>, Option<bool>) {
    let anchor = readAttr(e, "anchor").map(|a| match a.as_str() {
        "ctr" => TextAnchor::Middle,
        "b" => TextAnchor::Bottom,
        _ => TextAnchor::Top,
    });
    let l = readAttr(e, "lIns").and_then(|s| s.parse::<i64>().ok());
    let t = readAttr(e, "tIns").and_then(|s| s.parse::<i64>().ok());
    let r = readAttr(e, "rIns").and_then(|s| s.parse::<i64>().ok());
    let b = readAttr(e, "bIns").and_then(|s| s.parse::<i64>().ok());
    let insets = if l.is_some() || t.is_some() || r.is_some() || b.is_some() {
        Some([
            l.unwrap_or(91_440),
            t.unwrap_or(45_720),
            r.unwrap_or(91_440),
            b.unwrap_or(45_720),
        ])
    } else {
        None
    };
    let wrap = readAttr(e, "wrap").map(|w| w != "none");
    (anchor, insets, wrap)
}

fn parseTextStyleLevelsXml(slice: &[u8]) -> TextStyleLevels {
    let mut reader = Reader::from_reader(slice);
    let mut out = TextStyleLevels::default();
    let mut depth = 0usize;
    let mut cap: Option<(usize, usize, Option<usize>)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                if cap.is_none() {
                    let qn = e.name();
                    let local = localName(qn.as_ref());
                    if local == "defPPr" {
                        cap = Some((depth, findTagStart(slice, posBefore), None));
                    } else if let Some(lvlIdx) = parseLvlPPrIndex(local) {
                        cap = Some((depth, findTagStart(slice, posBefore), Some(lvlIdx)));
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if cap.is_none() {
                    let qn = e.name();
                    let local = localName(qn.as_ref());
                    let start = findTagStart(slice, posBefore);
                    let end = reader.buffer_position() as usize;
                    if start < end && end <= slice.len() {
                        if local == "defPPr" {
                            out.def = parseParagraphStyleLevelXml(&slice[start..end]);
                        } else if let Some(lvlIdx) = parseLvlPPrIndex(local) {
                            out.levels[lvlIdx] = parseParagraphStyleLevelXml(&slice[start..end]);
                        }
                    }
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((d, start, lvlOpt)) = cap
                    && depth == d
                {
                    if start < posAfter && posAfter <= slice.len() {
                        let parsed = parseParagraphStyleLevelXml(&slice[start..posAfter]);
                        match lvlOpt {
                            None => out.def = parsed,
                            Some(idx) => out.levels[idx] = parsed,
                        }
                    }
                    cap = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    out
}

fn parseLvlPPrIndex(local: &str) -> Option<usize> {
    match local {
        "lvl1pPr" => Some(0),
        "lvl2pPr" => Some(1),
        "lvl3pPr" => Some(2),
        "lvl4pPr" => Some(3),
        "lvl5pPr" => Some(4),
        "lvl6pPr" => Some(5),
        "lvl7pPr" => Some(6),
        "lvl8pPr" => Some(7),
        "lvl9pPr" => Some(8),
        _ => None,
    }
}

fn parseParagraphStyleLevelXml(slice: &[u8]) -> TextLevelStyle {
    let mut reader = Reader::from_reader(slice);
    let mut st = TextLevelStyle::default();
    let mut depth = 0usize;
    let mut defRPrCap: Option<(usize, usize)> = None;
    let mut inSpcBef = false;
    let mut inSpcAft = false;
    let mut inLnSpc = false;
    let mut bulletColor: Option<String> = None;
    let mut bulletFont: Option<String> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if depth == 1 {
                    applyPPrAttrs(e, &mut st);
                } else if defRPrCap.is_none() {
                    match local {
                        "defRPr" => defRPrCap = Some((depth, findTagStart(slice, posBefore))),
                        "spcBef" => inSpcBef = true,
                        "spcAft" => inSpcAft = true,
                        "lnSpc" => inLnSpc = true,
                        "buNone" => st.bullet = Some(BulletStyle::None),
                        "buFont" => bulletFont = readAttr(e, "typeface"),
                        "buChar" => {
                            if let Some(ch) = readAttr(e, "char") {
                                st.bullet = Some(BulletStyle::Char {
                                    ch,
                                    font: bulletFont.clone(),
                                    color: bulletColor.clone(),
                                });
                            }
                        }
                        "buAutoNum" => {
                            st.bullet = Some(BulletStyle::AutoNum {
                                scheme: readAttr(e, "type")
                                    .unwrap_or_else(|| "arabicPeriod".to_owned()),
                                startAt: readAttr(e, "startAt")
                                    .and_then(|s| s.parse::<u32>().ok())
                                    .unwrap_or(1),
                            });
                        }
                        "srgbClr" if !inSpcBef && !inSpcAft => {
                            if let Some(v) = readAttr(e, "val") {
                                bulletColor = Some(format!("#{v}"));
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                let qn = e.name();
                let local = localName(qn.as_ref());
                if depth == 0 {
                    applyPPrAttrs(e, &mut st);
                } else if defRPrCap.is_none() {
                    match local {
                        "defRPr" => {
                            let start = findTagStart(slice, posBefore);
                            let end = reader.buffer_position() as usize;
                            if start < end && end <= slice.len() {
                                applyDefRPrXml(&slice[start..end], &mut st);
                            }
                        }
                        "spcPts" => {
                            if let Some(v) = readAttr(e, "val").and_then(|s| s.parse::<f32>().ok())
                            {
                                let pt = v / 100.0;
                                if inSpcBef {
                                    st.spaceBeforePt = Some(pt);
                                } else if inSpcAft {
                                    st.spaceAfterPt = Some(pt);
                                }
                            }
                        }
                        "spcPct" => {
                            if let Some(v) = readAttr(e, "val").and_then(|s| s.parse::<f32>().ok())
                                && inLnSpc
                            {
                                st.lineSpacingPct = Some(v / 100_000.0);
                            }
                        }
                        "buNone" => st.bullet = Some(BulletStyle::None),
                        "buFont" => bulletFont = readAttr(e, "typeface"),
                        "buChar" => {
                            if let Some(ch) = readAttr(e, "char") {
                                st.bullet = Some(BulletStyle::Char {
                                    ch,
                                    font: bulletFont.clone(),
                                    color: bulletColor.clone(),
                                });
                            }
                        }
                        "buAutoNum" => {
                            st.bullet = Some(BulletStyle::AutoNum {
                                scheme: readAttr(e, "type")
                                    .unwrap_or_else(|| "arabicPeriod".to_owned()),
                                startAt: readAttr(e, "startAt")
                                    .and_then(|s| s.parse::<u32>().ok())
                                    .unwrap_or(1),
                            });
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let posAfter = reader.buffer_position() as usize;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if let Some((d, start)) = defRPrCap
                    && depth == d
                {
                    if start < posAfter && posAfter <= slice.len() {
                        applyDefRPrXml(&slice[start..posAfter], &mut st);
                    }
                    defRPrCap = None;
                }
                match local {
                    "spcBef" => inSpcBef = false,
                    "spcAft" => inSpcAft = false,
                    "lnSpc" => inLnSpc = false,
                    _ => {}
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    st
}

fn applyPPrAttrs(e: &BytesStart<'_>, st: &mut TextLevelStyle) {
    if let Some(algn) = readAttr(e, "algn") {
        st.align = Some(match algn.as_str() {
            "ctr" => TextAlign::Center,
            "r" => TextAlign::Right,
            "just" | "dist" => TextAlign::Justify,
            _ => TextAlign::Left,
        });
    }
    if let Some(ml) = readAttr(e, "marL").and_then(|s| s.parse::<i64>().ok()) {
        st.marLEmu = Some(ml);
    }
    if let Some(ind) = readAttr(e, "indent").and_then(|s| s.parse::<i64>().ok()) {
        st.indentEmu = Some(ind);
    }
}

fn applyDefRPrXml(slice: &[u8], st: &mut TextLevelStyle) {
    let mut reader = Reader::from_reader(slice);
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e) | Event::Empty(ref e)) => {
                let qn = e.name();
                match localName(qn.as_ref()) {
                    "defRPr" | "rPr" => {
                        if let Some(sz) = readAttr(e, "sz").and_then(|s| s.parse::<f32>().ok()) {
                            st.fontSizePt = Some(sz / 100.0);
                        }
                        if let Some(b) = readAttr(e, "b") {
                            st.bold = Some(b == "1" || b.eq_ignore_ascii_case("true"));
                        }
                        if let Some(i) = readAttr(e, "i") {
                            st.italic = Some(i == "1" || i.eq_ignore_ascii_case("true"));
                        }
                    }
                    "latin" => {
                        if let Some(tf) = readAttr(e, "typeface") {
                            st.fontLatin = Some(tf);
                        }
                    }
                    "ea" => {
                        if let Some(tf) = readAttr(e, "typeface") {
                            st.fontEa = Some(tf);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    if let Some(col) = parseFirstColorInXml(slice) {
        st.color = Some(col);
    }
}

fn parseTextBodyXml(
    slice: &[u8],
    placeholder: Option<&PlaceholderRef>,
    ctx: &SlideResolveContext<'_>,
    styleFontColor: Option<Rgba>,
) -> TextBodyIr {
    let mut reader = Reader::from_reader(slice);
    let mut body = TextBodyIr::default();
    let mut shapeLstStyle = TextStyleLevels::default();
    let mut paraSlices: Vec<(usize, usize)> = Vec::new();
    let mut depth = 0usize;
    let mut cap: Option<(&str, usize, usize)> = None;
    let mut inBodyPr = false;

    if let Some(ph) = placeholder {
        if let Some(a) = ctx.resolvePlaceholderAnchor(ph) {
            body.anchor = a;
        }
        let (lPh, mPh) = ctx.findPlaceholderPair(ph);
        if let Some(ins) = lPh.and_then(|p| p.insets).or_else(|| mPh.and_then(|p| p.insets)) {
            body.insetLeftEmu = ins[0];
            body.insetTopEmu = ins[1];
            body.insetRightEmu = ins[2];
            body.insetBottomEmu = ins[3];
        }
    }

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if cap.is_none() {
                    match local {
                        "bodyPr" if depth == 2 => {
                            inBodyPr = true;
                            let (a, ins, wrap) = parseBodyPrAttrs(e);
                            if let Some(v) = a {
                                body.anchor = v;
                            }
                            if let Some(v) = ins {
                                body.insetLeftEmu = v[0];
                                body.insetTopEmu = v[1];
                                body.insetRightEmu = v[2];
                                body.insetBottomEmu = v[3];
                            }
                            if let Some(v) = wrap {
                                body.wrap = v;
                            }
                        }
                        "lstStyle" if depth == 2 => {
                            cap = Some(("lstStyle", depth, findTagStart(slice, posBefore)));
                        }
                        "p" if depth == 2 => {
                            cap = Some(("p", depth, findTagStart(slice, posBefore)));
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if cap.is_none() {
                    let qn = e.name();
                    let local = localName(qn.as_ref());
                    match local {
                        "bodyPr" if depth == 1 => {
                            let (a, ins, wrap) = parseBodyPrAttrs(e);
                            if let Some(v) = a {
                                body.anchor = v;
                            }
                            if let Some(v) = ins {
                                body.insetLeftEmu = v[0];
                                body.insetTopEmu = v[1];
                                body.insetRightEmu = v[2];
                                body.insetBottomEmu = v[3];
                            }
                            if let Some(v) = wrap {
                                body.wrap = v;
                            }
                        }
                        "normAutofit" if inBodyPr => {
                            let pct = readAttr(e, "fontScale")
                                .and_then(|s| s.parse::<u32>().ok())
                                .unwrap_or(100_000);
                            body.autofit = TextAutofit::NormAutofit {
                                fontScalePct: (pct / 1_000).clamp(25, 100),
                            };
                        }
                        "spAutoFit" if inBodyPr => {
                            body.autofit = TextAutofit::ShapeAutofit;
                        }
                        "noAutofit" if inBodyPr => {
                            body.autofit = TextAutofit::None;
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let posAfter = reader.buffer_position() as usize;
                if localName(e.name().as_ref()) == "bodyPr" && depth == 2 {
                    inBodyPr = false;
                }
                if let Some((tag, d, start)) = cap
                    && depth == d
                {
                    if start < posAfter && posAfter <= slice.len() {
                        match tag {
                            "lstStyle" => {
                                shapeLstStyle = parseTextStyleLevelsXml(&slice[start..posAfter]);
                            }
                            "p" => paraSlices.push((start, posAfter)),
                            _ => {}
                        }
                    }
                    cap = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }

    let theme = ctx.effectiveTheme();
    for (start, end) in paraSlices {
        body.paragraphs.push(parseParagraphXml(
            &slice[start..end],
            placeholder,
            &shapeLstStyle,
            ctx,
            &theme,
            styleFontColor,
        ));
    }

    body
}

fn parseParagraphXml(
    slice: &[u8],
    placeholder: Option<&PlaceholderRef>,
    shapeLstStyle: &TextStyleLevels,
    ctx: &SlideResolveContext<'_>,
    theme: &Theme,
    styleFontColor: Option<Rgba>,
) -> TextParagraphIr {
    let mut reader = Reader::from_reader(slice);
    let mut level = 0u8;
    let mut pPrSlice: Option<&[u8]> = None;
    let mut runEntries: Vec<(bool, usize, usize)> = Vec::new();
    let mut depth = 0usize;
    let mut cap: Option<(&str, usize, usize)> = None;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if cap.is_none() && depth == 2 {
                    match local {
                        "pPr" => {
                            if let Some(l) = readAttr(e, "lvl").and_then(|s| s.parse::<u8>().ok()) {
                                level = l.min(8);
                            }
                            cap = Some(("pPr", depth, findTagStart(slice, posBefore)));
                        }
                        "r" | "fld" => {
                            cap = Some(("r", depth, findTagStart(slice, posBefore)));
                        }
                        "br" => {
                            runEntries.push((true, 0, 0));
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if cap.is_none() && depth == 1 {
                    let qn = e.name();
                    let local = localName(qn.as_ref());
                    if local == "pPr" {
                        if let Some(l) = readAttr(e, "lvl").and_then(|s| s.parse::<u8>().ok()) {
                            level = l.min(8);
                        }
                        let start = findTagStart(slice, posBefore);
                        let end = reader.buffer_position() as usize;
                        if start < end && end <= slice.len() {
                            pPrSlice = Some(&slice[start..end]);
                        }
                    } else if local == "br" {
                        runEntries.push((true, 0, 0));
                    }
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some((tag, d, start)) = cap
                    && depth == d
                {
                    if start < posAfter && posAfter <= slice.len() {
                        match tag {
                            "pPr" => pPrSlice = Some(&slice[start..posAfter]),
                            "r" => runEntries.push((false, start, posAfter)),
                            _ => {}
                        }
                    }
                    cap = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }

    let inherited = ctx.resolveTextLevel(placeholder, shapeLstStyle, level);
    let localPPr = pPrSlice.map(parseParagraphStyleLevelXml).unwrap_or_default();
    let merged = localPPr.mergeOver(&inherited);

    let defaultColorRgba = merged
        .color
        .as_ref()
        .map(|spec| ctx.resolveColor(spec, styleFontColor))
        .or(styleFontColor)
        .unwrap_or(Rgba::new(20, 23, 29, 255));
    let defaultFontLatin =
        resolveThemeFont(merged.fontLatin.as_deref(), theme, false)
            .or_else(|| theme.fonts.minorLatin.clone());
    let defaultFontEa = resolveThemeFont(merged.fontEa.as_deref(), theme, true)
        .or_else(|| theme.fonts.minorEa.clone());

    let mut runs = Vec::with_capacity(runEntries.len());
    for (isBreak, start, end) in runEntries {
        if isBreak {
            runs.push(TextRunIr {
                text: "\n".to_owned(),
                fontFamily: defaultFontLatin.clone(),
                fontFamilyEa: defaultFontEa.clone(),
                fontSizePt: merged.fontSizePt,
                bold: merged.bold.unwrap_or(false),
                italic: merged.italic.unwrap_or(false),
                underline: false,
                strike: false,
                color: Some(rgbaToHex(defaultColorRgba)),
                alpha: rgbaAlpha(defaultColorRgba),
            });
            continue;
        }
        let run = parseRunXml(
            &slice[start..end],
            &merged,
            defaultColorRgba,
            defaultFontLatin.as_deref(),
            defaultFontEa.as_deref(),
            ctx,
            theme,
        );
        runs.push(run);
    }

    let bullet = match merged.bullet {
        Some(BulletStyle::None) => None,
        other => other,
    };

    TextParagraphIr {
        level,
        align: merged.align.unwrap_or(TextAlign::Left),
        bullet,
        spaceBeforePt: merged.spaceBeforePt.unwrap_or(0.0),
        spaceAfterPt: merged.spaceAfterPt.unwrap_or(4.0),
        lineSpacingPct: merged.lineSpacingPct,
        marLEmu: merged.marLEmu.unwrap_or(0),
        indentEmu: merged.indentEmu.unwrap_or(0),
        runs,
    }
}

fn parseRunXml(
    slice: &[u8],
    paraStyle: &TextLevelStyle,
    defaultColor: Rgba,
    defaultFontLatin: Option<&str>,
    defaultFontEa: Option<&str>,
    ctx: &SlideResolveContext<'_>,
    theme: &Theme,
) -> TextRunIr {
    let mut reader = Reader::from_reader(slice);
    let mut text = String::new();
    let mut fontSizePt = paraStyle.fontSizePt;
    let mut bold = paraStyle.bold.unwrap_or(false);
    let mut italic = paraStyle.italic.unwrap_or(false);
    let mut underline = false;
    let mut strike = false;
    let mut fontLatin: Option<String> = None;
    let mut fontEa: Option<String> = None;
    let mut rPrSlice: Option<&[u8]> = None;

    let mut depth = 0usize;
    let mut rPrCap: Option<(usize, usize)> = None;
    let mut inText = false;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if local == "rPr" && depth == 2 {
                    applyRPrAttrs(
                        e,
                        &mut fontSizePt,
                        &mut bold,
                        &mut italic,
                        &mut underline,
                        &mut strike,
                    );
                    rPrCap = Some((depth, findTagStart(slice, posBefore)));
                } else if local == "t" && rPrCap.is_none() {
                    inText = true;
                } else if rPrCap.is_some() {
                    if local == "latin" {
                        fontLatin = readAttr(e, "typeface");
                    } else if local == "ea" {
                        fontEa = readAttr(e, "typeface");
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                let qn = e.name();
                let local = localName(qn.as_ref());
                if local == "rPr" && depth == 1 {
                    applyRPrAttrs(
                        e,
                        &mut fontSizePt,
                        &mut bold,
                        &mut italic,
                        &mut underline,
                        &mut strike,
                    );
                } else if rPrCap.is_some() {
                    if local == "latin" {
                        fontLatin = readAttr(e, "typeface");
                    } else if local == "ea" {
                        fontEa = readAttr(e, "typeface");
                    }
                }
            }
            Ok(Event::Text(ref e)) if inText => {
                text.push_str(&e.xml10_content());
            }
            Ok(Event::GeneralRef(entity)) if inText => {
                if let Ok(Some(ch)) = entity.resolve_char_ref() {
                    text.push(ch);
                } else {
                    match entity.as_ref() {
                        "lt" => text.push('<'),
                        "gt" => text.push('>'),
                        "amp" => text.push('&'),
                        "quot" => text.push('"'),
                        "apos" => text.push('\''),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let posAfter = reader.buffer_position() as usize;
                let qn = e.name();
                let local = localName(qn.as_ref());
                if local == "t" {
                    inText = false;
                }
                if let Some((d, start)) = rPrCap
                    && depth == d
                {
                    if start < posAfter && posAfter <= slice.len() {
                        rPrSlice = Some(&slice[start..posAfter]);
                    }
                    rPrCap = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }

    let resolvedColor = rPrSlice
        .and_then(parseFirstColorInXml)
        .map(|spec| ctx.resolveColor(&spec, Some(defaultColor)))
        .unwrap_or(defaultColor);

    let resolvedLatin = resolveThemeFont(fontLatin.as_deref(), theme, false)
        .or_else(|| defaultFontLatin.map(str::to_owned));
    let resolvedEa = resolveThemeFont(fontEa.as_deref(), theme, true)
        .or_else(|| defaultFontEa.map(str::to_owned));

    TextRunIr {
        text,
        fontFamily: resolvedLatin,
        fontFamilyEa: resolvedEa,
        fontSizePt,
        bold,
        italic,
        underline,
        strike,
        color: Some(rgbaToHex(resolvedColor)),
        alpha: rgbaAlpha(resolvedColor),
    }
}

fn applyRPrAttrs(
    e: &BytesStart<'_>,
    fontSizePt: &mut Option<f32>,
    bold: &mut bool,
    italic: &mut bool,
    underline: &mut bool,
    strike: &mut bool,
) {
    if let Some(sz) = readAttr(e, "sz").and_then(|s| s.parse::<f32>().ok()) {
        *fontSizePt = Some(sz / 100.0);
    }
    if let Some(b) = readAttr(e, "b") {
        *bold = b == "1" || b.eq_ignore_ascii_case("true");
    }
    if let Some(i) = readAttr(e, "i") {
        *italic = i == "1" || i.eq_ignore_ascii_case("true");
    }
    if let Some(u) = readAttr(e, "u") {
        *underline = !u.eq_ignore_ascii_case("none") && !u.is_empty();
    }
    if let Some(st) = readAttr(e, "strike") {
        *strike = !st.eq_ignore_ascii_case("noStrike") && !st.is_empty();
    }
}

/// 解析演讲者备注 XML（跳过页码占位符 `sldNum`，仅拼接正文文本）。
pub fn parseNotesXml(xml: &[u8]) -> Result<String, DocError> {
    validateSafeXml(xml)?;
    let mut reader = Reader::from_reader(xml);
    let mut lines: Vec<String> = Vec::new();
    let mut currentLine = String::new();
    let mut inSp = false;
    let mut spDepth = 0usize;
    let mut skipSp = false;
    let mut inText = false;
    let mut depth = 0usize;

    loop {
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
                        if let Some(ty) = readAttr(e, "type")
                            && matches!(ty.as_str(), "sldImg" | "sldNum" | "hdr" | "ftr" | "dt")
                        {
                            skipSp = true;
                        }
                    }
                    "t" if inSp && !skipSp => inText = true,
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                if inSp && localName(e.name().as_ref()) == "ph"
                    && let Some(ty) = readAttr(e, "type")
                    && matches!(ty.as_str(), "sldImg" | "sldNum" | "hdr" | "ftr" | "dt")
                {
                    skipSp = true;
                }
            }
            Ok(Event::Text(ref e)) if inText => {
                currentLine.push_str(&e.xml10_content());
            }
            Ok(Event::GeneralRef(entity)) if inText => {
                if let Ok(Some(ch)) = entity.resolve_char_ref() {
                    currentLine.push(ch);
                } else {
                    match entity.as_ref() {
                        "lt" => currentLine.push('<'),
                        "gt" => currentLine.push('>'),
                        "amp" => currentLine.push('&'),
                        "quot" => currentLine.push('"'),
                        "apos" => currentLine.push('\''),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let qn = e.name();
                let local = localName(qn.as_ref());
                if local == "t" {
                    inText = false;
                } else if local == "p" && inSp && !skipSp {
                    lines.push(std::mem::take(&mut currentLine));
                } else if inSp && depth == spDepth {
                    inSp = false;
                    skipSp = false;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return Err(DocError::bad("备注 XML 解析失败")),
        }
    }

    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    Ok(lines.join("\n"))
}

/// 解析媒体关系并校验安全类型（拒绝外部链接、SVG 与 HTML）。
pub fn resolveSafeMediaAsset(
    partPath: &str,
    rels: &Relationships,
    relId: &str,
) -> Option<String> {
    let rel = rels.findById(relId)?;
    if rel.external {
        return None;
    }
    let resolved = resolveOpcTarget(partPath, &rel.target).ok()?;
    let norm = normalizeOpcPartName(&resolved).ok()?;
    if norm.ends_with(".svg")
        || norm.ends_with(".svgz")
        || norm.ends_with(".html")
        || norm.ends_with(".htm")
        || norm.ends_with(".xhtml")
    {
        return None;
    }
    Some(resolved)
}

fn readExactAttr(e: &BytesStart<'_>, exactKey: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.as_ref() == exactKey
            && let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0)
        {
            return Some(val.into_owned());
        }
    }
    None
}

fn readAttr(e: &BytesStart<'_>, target: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if localName(attr.key.as_ref()) == target
            && let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0)
        {
            return Some(val.into_owned());
        }
    }
    None
}

fn readRelIdAttr(e: &BytesStart<'_>) -> Option<String> {
    for attr in e.attributes().flatten() {
        let keyStr = attr.key.as_ref();
        if (keyStr == "r:id"
            || keyStr.ends_with(":id")
            || keyStr == "http://schemas.openxmlformats.org/officeDocument/2006/relationships:id")
            && let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0)
        {
            return Some(val.into_owned());
        }
    }
    None
}

fn findTagStart(xml: &[u8], approxPos: usize) -> usize {
    let slice = &xml[approxPos.min(xml.len())..];
    match slice.iter().position(|&b| b == b'<') {
        Some(rel) => approxPos + rel,
        None => approxPos.min(xml.len()),
    }
}
