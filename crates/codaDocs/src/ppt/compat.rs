//! 旧版 `.ppt` / `.pps` / `.pot` 与 `.odp` 只读大纲解析与 `.pptx` 升级（`docs/codaDocsPptDesign.md` §1.1）。
//!
//! - `.odp`：经安全 `ZipPackage` 与 `validateSafeXml` 读取 `content.xml` 中的 `draw:page`、
//!   `draw:frame`（标题 / 正文 / 表格）与 `presentation:notes`；
//! - `.ppt` / `.pps` / `.pot`：经 `container::cfbf` 校验 OLE2 容器与加密标记，提取 `PowerPoint Document`
//!   流中的 `TextCharsAtom`（UTF-16LE）与 `TextBytesAtom`（ASCII/Latin-1）按幻灯片边界汇总为逐页大纲；
//! - 输出只读幻灯片列表，可直接渲染预览、检索，并经 `pptxGenerator` 一键升级为可编辑 `.pptx` 副本。

use crate::{
    container::{ZipPackage, inspectCfbf},
    error::DocError,
    ooxml::opc::{localName, validateSafeXml},
    ppt::{
        ir::{
            ElementKey, FillStyle, PlaceholderRef, SlideBackground, SlideElement, SlideIr,
            SlideSummary, TextAlign, TextBodyIr, TextParagraphIr, TextRunIr, ThemePalette,
            TransformEmu, defaultSlideHeightEmu, defaultSlideWidthEmu,
        },
        presetGeom::buildShapeGeometry,
    },
};
use quick_xml::{Reader, XmlVersion, events::Event};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

/// 只读兼容演示文稿的一页大纲数据。
#[derive(Debug, Clone)]
pub struct LegacySlideOutline {
    pub title: String,
    pub bodyLines: Vec<String>,
    pub notesText: String,
}

/// 解析出的只读兼容演示文稿结构。
#[derive(Debug, Clone)]
pub struct LegacyPresentation {
    pub format: String,
    pub slides: Vec<LegacySlideOutline>,
}

impl LegacyPresentation {
    /// 将逐页大纲转换为标准只读 `SlideIr` 列表（可直接走 `pptxRender` 渲染与前端预览）。
    pub fn toReadOnlySlides(&self) -> (Vec<SlideSummary>, Vec<SlideIr>) {
        let mut summaries = Vec::with_capacity(self.slides.len());
        let mut slides = Vec::with_capacity(self.slides.len());

        for (idx, item) in self.slides.iter().enumerate() {
            let slideId = 256 + idx as u32;
            let titleText = if item.title.trim().is_empty() {
                format!("幻灯片 {}", idx + 1)
            } else {
                item.title.trim().to_owned()
            };

            let mut elements = Vec::new();
            let titleTransform = TransformEmu {
                x: 685_800,
                y: 457_200,
                cx: defaultSlideWidthEmu - 1_371_600,
                cy: 1_000_000,
                ..Default::default()
            };
            elements.push(SlideElement::Shape {
                key: ElementKey {
                    shapeId: 2,
                    order: 0,
                },
                name: "标题".to_owned(),
                placeholder: Some(PlaceholderRef {
                    phType: Some("title".to_owned()),
                    phIdx: Some(0),
                }),
                transform: titleTransform,
                geometry: Box::new(buildShapeGeometry(
                    "rect",
                    BTreeMap::new(),
                    None,
                    titleTransform.cx,
                    titleTransform.cy,
                )),
                fill: None,
                stroke: None,
                textBody: Some(Box::new(TextBodyIr::fromPlainText(
                    &titleText, 30.0, "#14171D", true,
                ))),
                isTextBox: true,
            });

            if !item.bodyLines.is_empty() {
                let bodyTransform = TransformEmu {
                    x: 685_800,
                    y: 1_645_920,
                    cx: defaultSlideWidthEmu - 1_371_600,
                    cy: defaultSlideHeightEmu - 2_200_000,
                    ..Default::default()
                };
                let paragraphs: Vec<TextParagraphIr> = item
                    .bodyLines
                    .iter()
                    .map(|line| TextParagraphIr {
                        level: 0,
                        align: TextAlign::Left,
                        bullet: None,
                        spaceBeforePt: 0.0,
                        spaceAfterPt: 8.0,
                        lineSpacingPct: Some(1.25),
                        marLEmu: 0,
                        indentEmu: 0,
                        runs: vec![TextRunIr {
                            text: line.clone(),
                            fontFamily: Some("Calibri".to_owned()),
                            fontFamilyEa: Some("PingFang SC".to_owned()),
                            fontSizePt: Some(18.0),
                            bold: false,
                            italic: false,
                            underline: false,
                            strike: false,
                            color: Some("#334155".to_owned()),
                            alpha: 1.0,
                        }],
                    })
                    .collect();
                elements.push(SlideElement::Shape {
                    key: ElementKey {
                        shapeId: 3,
                        order: 1,
                    },
                    name: "正文".to_owned(),
                    placeholder: Some(PlaceholderRef {
                        phType: Some("body".to_owned()),
                        phIdx: Some(1),
                    }),
                    transform: bodyTransform,
                    geometry: Box::new(buildShapeGeometry(
                        "rect",
                        BTreeMap::new(),
                        None,
                        bodyTransform.cx,
                        bodyTransform.cy,
                    )),
                    fill: Some(FillStyle::Solid {
                        color: "#F8FAFC".to_owned(),
                        alpha: 1.0,
                    }),
                    stroke: None,
                    textBody: Some(Box::new(TextBodyIr {
                        paragraphs,
                        ..Default::default()
                    })),
                    isTextBox: true,
                });
            }

            summaries.push(SlideSummary {
                slideId,
                index: idx,
                titlePreview: titleText.chars().take(80).collect(),
                hasNotes: !item.notesText.trim().is_empty(),
                layoutName: format!("只读大纲（{}）", self.format.to_ascii_uppercase()),
                hasPreservedAnimations: false,
                preservedObjectCount: 0,
            });

            slides.push(SlideIr {
                slideId,
                index: idx,
                layoutName: format!("只读大纲（{}）", self.format.to_ascii_uppercase()),
                background: SlideBackground::Solid {
                    color: "#FFFFFF".to_owned(),
                    alpha: 1.0,
                },
                elements,
                notesText: item.notesText.clone(),
                hasPreservedAnimations: false,
                hasDuplicateShapeIds: false,
            });
        }

        (summaries, slides)
    }

    pub fn themePalette(&self) -> ThemePalette {
        ThemePalette::default()
    }
}

/// 解析 `.odp`（OpenDocument Presentation）为只读逐页大纲。
pub fn readOdpOutline(path: &Path) -> Result<LegacyPresentation, DocError> {
    let file = std::fs::File::open(path)
        .map_err(|_| DocError::new(404, "NOT_FOUND", "无法读取 ODP 文件"))?;
    let mut zip = ZipPackage::open(file)?;
    let xml = zip.readEntry("content.xml")?.ok_or_else(|| {
        DocError::new(400, "MALFORMED", "ODP 演示文稿缺少 content.xml")
    })?;
    validateSafeXml(&xml)?;

    let mut reader = Reader::from_reader(xml.as_slice());
    let mut slides: Vec<LegacySlideOutline> = Vec::new();
    let mut currentSlide: Option<LegacySlideOutline> = None;
    let mut inNotes = false;
    let mut inTitleFrame = false;
    let mut inParagraph = false;
    let mut currentPara = String::new();
    let mut depth = 0usize;
    let mut notesDepth = 0usize;
    let mut frameDepth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let qn = e.name();
                let local = localName(qn.as_ref());
                match local {
                    "page" if qn.as_ref() == "draw:page" || !qn.as_ref().contains(':') => {
                        if slides.len() >= 500 {
                            break;
                        }
                        let pageName = readAttr(e, "name").unwrap_or_default();
                        currentSlide = Some(LegacySlideOutline {
                            title: String::new(),
                            bodyLines: Vec::new(),
                            notesText: String::new(),
                        });
                        if !pageName.is_empty()
                            && !pageName.starts_with("page")
                            && let Some(s) = currentSlide.as_mut()
                        {
                            s.title = pageName;
                        }
                    }
                    "notes" => {
                        inNotes = true;
                        notesDepth = depth;
                    }
                    "frame" => {
                        frameDepth = depth;
                        inTitleFrame = readAttr(e, "class")
                            .is_some_and(|c| c == "title" || c == "subtitle");
                    }
                    "p" | "h" => {
                        inParagraph = true;
                        currentPara.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(ref e)) if inParagraph => {
                currentPara.push_str(&e.xml10_content());
            }
            Ok(Event::GeneralRef(entity)) if inParagraph => {
                if let Ok(Some(ch)) = entity.resolve_char_ref() {
                    currentPara.push(ch);
                } else {
                    match entity.as_ref() {
                        "lt" => currentPara.push('<'),
                        "gt" => currentPara.push('>'),
                        "amp" => currentPara.push('&'),
                        "quot" => currentPara.push('"'),
                        "apos" => currentPara.push('\''),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let qn = e.name();
                let local = localName(qn.as_ref());
                if (local == "p" || local == "h") && inParagraph {
                    let trimmed = currentPara.trim().to_owned();
                    if !trimmed.is_empty()
                        && let Some(slide) = currentSlide.as_mut()
                    {
                        if inNotes {
                            if slide.notesText.len() < 32_768 {
                                if !slide.notesText.is_empty() {
                                    slide.notesText.push('\n');
                                }
                                slide.notesText.push_str(&trimmed);
                            }
                        } else if slide.title.is_empty()
                            && (inTitleFrame || slide.bodyLines.is_empty())
                        {
                            slide.title = trimmed;
                        } else if slide.bodyLines.len() < maxLegacyLinesPerSlide {
                            slide.bodyLines.push(trimmed);
                        }
                    }
                    inParagraph = false;
                    currentPara.clear();
                } else if local == "frame" && depth == frameDepth {
                    inTitleFrame = false;
                } else if local == "notes" && depth == notesDepth {
                    inNotes = false;
                } else if (qn.as_ref() == "draw:page" || !qn.as_ref().contains(':'))
                    && local == "page"
                    && let Some(s) = currentSlide.take()
                {
                    slides.push(s);
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return Err(DocError::bad("ODP content.xml 解析失败")),
        }
    }

    if slides.is_empty() {
        slides.push(LegacySlideOutline {
            title: "空演示文稿".to_owned(),
            bodyLines: Vec::new(),
            notesText: String::new(),
        });
    }

    Ok(LegacyPresentation {
        format: "odp".to_owned(),
        slides,
    })
}

/// 解析旧版二进制 OLE2 `.ppt` / `.pps` / `.pot` 为只读逐页大纲。
pub fn readLegacyPptOutline(path: &Path, formatTag: &str) -> Result<LegacyPresentation, DocError> {
    let probeFile = std::fs::File::open(path)
        .map_err(|_| DocError::new(404, "NOT_FOUND", "无法读取旧版 PPT 文件"))?;
    let info = inspectCfbf(probeFile)?;
    if info.isEncryptedOoxml {
        return Err(DocError::new(
            403,
            "ENCRYPTED",
            "演示文稿已加密，请先解除密码保护后重试",
        ));
    }

    let file = std::fs::File::open(path)
        .map_err(|_| DocError::new(404, "NOT_FOUND", "无法读取旧版 PPT 文件"))?;
    let mut comp = cfb::CompoundFile::open(file)
        .map_err(|_| DocError::new(400, "MALFORMED", "旧版 PPT 文件不是有效的 OLE2 容器"))?;

    const maxStreamBytes: u64 = 64 * 1024 * 1024;
    let mut streamBytes = Vec::new();
    if comp.exists("PowerPoint Document") {
        let stream = comp
            .open_stream("PowerPoint Document")
            .map_err(|_| DocError::bad("无法读取 PowerPoint Document 流"))?;
        stream
            .take(maxStreamBytes + 1)
            .read_to_end(&mut streamBytes)
            .map_err(|_| DocError::bad("读取 PowerPoint Document 流失败"))?;
        if streamBytes.len() as u64 > maxStreamBytes {
            return Err(DocError::new(
                400,
                "LIMIT_EXCEEDED",
                "旧版 PPT 流体积超过 64 MiB 解析上限",
            ));
        }
    } else {
        return Err(DocError::new(
            400,
            "MALFORMED",
            "OLE2 容器中缺少 PowerPoint Document 流",
        ));
    }

    // 扫描 MS-PPT 记录流：
    // - 0x03EE (SlideContainer) / 0x03F0 (NotesContainer) / 0x0FF0 (SlidePersistAtom)
    // - 0x0FA0 (TextCharsAtom, UTF-16LE)
    // - 0x0FA8 (TextBytesAtom, ASCII/Windows-1252)
    // - 0x0F9F (TextHeaderAtom: 0=Title, 1=Body, 2=Notes, 6=CenterTitle)
    let slides = parsePptRecordStream(&streamBytes);

    Ok(LegacyPresentation {
        format: formatTag.to_owned(),
        slides,
    })
}

const maxLegacySlides: usize = 500;
const maxLegacyLinesPerSlide: usize = 500;
const maxLegacyTotalChars: usize = 2_000_000;

fn parsePptRecordStream(data: &[u8]) -> Vec<LegacySlideOutline> {
    let mut slides: Vec<LegacySlideOutline> = Vec::new();
    let mut totalChars = 0usize;
    let mut current = LegacySlideOutline {
        title: String::new(),
        bodyLines: Vec::new(),
        notesText: String::new(),
    };
    let mut lastTextType: u32 = 1;
    let mut inNotes = false;

    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        if slides.len() >= maxLegacySlides || totalChars >= maxLegacyTotalChars {
            break;
        }
        let verInst = u16::from_le_bytes([data[pos], data[pos + 1]]);
        let recType = u16::from_le_bytes([data[pos + 2], data[pos + 3]]);
        let recLen = u32::from_le_bytes([
            data[pos + 4],
            data[pos + 5],
            data[pos + 6],
            data[pos + 7],
        ]) as usize;
        let recVer = verInst & 0x000F;
        let payloadStart = pos + 8;

        // 容器记录（recVer == 0x0F）：步入子记录
        if recVer == 0x0F {
            if recType == 0x03EE {
                // SlideContainer：开启新一页
                if !current.title.is_empty() || !current.bodyLines.is_empty() {
                    slides.push(std::mem::replace(
                        &mut current,
                        LegacySlideOutline {
                            title: String::new(),
                            bodyLines: Vec::new(),
                            notesText: String::new(),
                        },
                    ));
                    if slides.len() >= maxLegacySlides {
                        break;
                    }
                }
                inNotes = false;
            } else if recType == 0x03F0 {
                inNotes = true;
            }
            pos = payloadStart;
            continue;
        }

        let Some(payloadEnd) = payloadStart.checked_add(recLen) else {
            break;
        };
        if payloadEnd > data.len() {
            break;
        }
        let payload = &data[payloadStart..payloadEnd];

        match recType {
            0x0F9F if payload.len() >= 4 => {
                lastTextType =
                    u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
            }
            0x0FA0 => {
                // TextCharsAtom (UTF-16LE)
                let units: Vec<u16> = payload
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                let text = String::from_utf16_lossy(&units);
                totalChars = totalChars.saturating_add(text.len());
                if current.bodyLines.len() < maxLegacyLinesPerSlide {
                    pushLegacyText(&mut current, &text, lastTextType, inNotes);
                }
            }
            0x0FA8 => {
                // TextBytesAtom (single-byte)
                let text: String = payload.iter().map(|&b| char::from(b)).collect();
                totalChars = totalChars.saturating_add(text.len());
                if current.bodyLines.len() < maxLegacyLinesPerSlide {
                    pushLegacyText(&mut current, &text, lastTextType, inNotes);
                }
            }
            _ => {}
        }
        pos = payloadEnd;
    }

    if slides.len() < maxLegacySlides
        && (!current.title.is_empty()
            || !current.bodyLines.is_empty()
            || !current.notesText.is_empty())
    {
        slides.push(current);
    }

    if slides.is_empty() {
        slides.push(LegacySlideOutline {
            title: "旧版演示文稿（无可提取文字大纲）".to_owned(),
            bodyLines: Vec::new(),
            notesText: String::new(),
        });
    }
    slides
}

fn pushLegacyText(
    slide: &mut LegacySlideOutline,
    raw: &str,
    textType: u32,
    inNotes: bool,
) {
    let cleaned = raw.replace(['\r', '\u{000B}'], "\n").replace('\0', "");
    for line in cleaned.lines() {
        let t = line.trim();
        if t.is_empty() || t == "*" {
            continue;
        }
        if inNotes || textType == 2 {
            if !slide.notesText.is_empty() {
                slide.notesText.push('\n');
            }
            slide.notesText.push_str(t);
        } else if slide.title.is_empty()
            && (textType == 0 || textType == 6 || slide.bodyLines.is_empty())
        {
            slide.title = t.to_owned();
        } else {
            slide.bodyLines.push(t.to_owned());
        }
    }
}

fn readAttr(e: &quick_xml::events::BytesStart<'_>, target: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if localName(attr.key.as_ref()) == target
            && let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0)
        {
            return Some(val.into_owned());
        }
    }
    None
}
