//! 从零生成标准 `.docx`（支持 `WordDocumentIr` 与 Markdown 输入，含可选原生修订与内嵌图片）。

use crate::{
    error::DocError,
    ooxml::{
        opc::{ContentTypes, Relationship, Relationships},
        xmlPatch::{escapeXmlAttr, escapeXmlText},
    },
    word::{
        docxPatcher::{buildSectPrXml, prepareEmbeddedImage, serializeInline},
        ir::{
            BlockId, ListBinding, PageSetup, ParagraphIndent, ParagraphSpacing, RunStyle,
            TableBorders, TextAlign, VMergeState, WordBlock, WordCommentEntry, WordCommentThread,
            WordDocumentIr, WordInline, WordTableCell, WordTableRow,
        },
        trackChanges::{
            TrackChangeProposal, applyProposalToParagraphInlines, patchSettingsTrackRevisions,
            registerCommentPartsInOpc, serializeCommentThreads,
        },
    },
};
use std::{
    collections::BTreeMap,
    io::{Cursor, Write},
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

/// 从结构化 `WordDocumentIr` 与可选内嵌图片字节生成标准 `.docx` 字节流。
pub fn buildDocxFromIr(
    ir: &WordDocumentIr,
    title: Option<&str>,
    mediaBytes: &BTreeMap<String, (String, String, Vec<u8>)>,
) -> Result<Vec<u8>, DocError> {
    let mut contentTypes = defaultContentTypes();
    let mut docRels = defaultDocRels();
    let mut relsDirty = false;
    let mut assetRelIdMap: BTreeMap<String, String> = BTreeMap::new();
    let mut mediaParts: Vec<(String, Vec<u8>)> = Vec::new();

    for (assetId, (partPath, _, bytes)) in mediaBytes {
        let (_, _, checkedMime) = prepareEmbeddedImage(bytes)?;
        let ext = partPath.rsplit_once('.').map_or("png", |(_, e)| e);
        contentTypes.ensureDefault(ext, checkedMime)?;
        let relTarget = partPath
            .strip_prefix("word/")
            .unwrap_or(partPath.as_str())
            .to_owned();
        let rid = format!("rId{}", docRels.items.len() + 10);
        docRels.items.push(Relationship {
            id: rid.clone(),
            relType: crate::word::docxPatcher::imageRelType.to_owned(),
            target: relTarget,
            external: false,
        });
        assetRelIdMap.insert(assetId.clone(), rid);
        mediaParts.push((partPath.clone(), bytes.clone()));
    }

    let mut bodyXml = String::new();
    let mut nextDocPrId = 1u64;
    let mut paraSeed = 0x2000_0001u32;

    for block in &ir.blocks {
        serializeFreshBlock(
            block,
            &mut bodyXml,
            &mut docRels,
            &mut relsDirty,
            &assetRelIdMap,
            &mut nextDocPrId,
            &mut paraSeed,
        );
    }
    if ir.blocks.is_empty() {
        bodyXml.push_str(r#"<w:p w14:paraId="20000001"/>"#);
    }
    bodyXml.push_str(&buildSectPrXml(&ir.pageSetup));

    let documentXml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><w:body>{bodyXml}</w:body></w:document>"#
    );

    let settingsXml = patchSettingsTrackRevisions(None, ir.trackChangesEnabled)?;

    let commentsParts = if !ir.comments.is_empty() {
        let parts = serializeCommentThreads(&ir.comments, false, false, false, false);
        registerCommentPartsInOpc(&parts, &mut contentTypes, &mut docRels)?;
        Some(parts)
    } else {
        None
    };

    let coreTitle = escapeXmlText(title.unwrap_or(""));
    let coreXml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/"><dc:title>{coreTitle}</dc:title><dc:creator>Coda</dc:creator></cp:coreProperties>"#
    );
    let appXml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Coda Docs</Application></Properties>"#;
    let rootRelsXml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/></Relationships>"#;

    let mut zipBuf = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut zipBuf);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

        writeZipPart(&mut writer, "[Content_Types].xml", &contentTypes.toXmlBytes(), deflated)?;
        writeZipPart(&mut writer, "_rels/.rels", rootRelsXml.as_bytes(), deflated)?;
        writeZipPart(&mut writer, "docProps/core.xml", coreXml.as_bytes(), deflated)?;
        writeZipPart(&mut writer, "docProps/app.xml", appXml.as_bytes(), deflated)?;
        writeZipPart(&mut writer, "word/document.xml", documentXml.as_bytes(), deflated)?;
        writeZipPart(&mut writer, "word/_rels/document.xml.rels", &docRels.toXmlBytes(), deflated)?;
        writeZipPart(&mut writer, "word/styles.xml", defaultStylesXml().as_bytes(), deflated)?;
        writeZipPart(&mut writer, "word/numbering.xml", defaultNumberingXml().as_bytes(), deflated)?;
        writeZipPart(&mut writer, "word/settings.xml", &settingsXml, deflated)?;

        if let Some(cp) = commentsParts {
            writeZipPart(&mut writer, "word/comments.xml", &cp.commentsXml, deflated)?;
            if let Some(ext) = cp.commentsExtendedXml {
                writeZipPart(&mut writer, "word/commentsExtended.xml", &ext, deflated)?;
            }
            if let Some(ids) = cp.commentsIdsXml {
                writeZipPart(&mut writer, "word/commentsIds.xml", &ids, deflated)?;
            }
        }
        for (path, bytes) in mediaParts {
            writeZipPart(&mut writer, &path, &bytes, stored)?;
        }
        writer
            .finish()
            .map_err(|_| DocError::bad("封装新建 DOCX 归档失败"))?;
    }
    Ok(zipBuf.into_inner())
}

/// 从 Markdown（含标题、列表、表格、粗体/斜体/行内代码/删除线、超链接与分隔线）生成 `WordDocumentIr`。
pub fn markdownToWordIr(markdown: &str) -> WordDocumentIr {
    let mut blocks: Vec<WordBlock> = Vec::new();
    markdownToWordIrOwned(markdown, &mut blocks);
    WordDocumentIr {
        pageSetup: PageSetup::default(),
        blocks,
        ..WordDocumentIr::default()
    }
}

fn markdownToWordIrOwned(markdown: &str, blocks: &mut Vec<WordBlock>) {
    let normalized = markdown.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut i = 0usize;
    let mut inCodeFence = false;
    let mut codeLines: Vec<&str> = Vec::new();

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.starts_with("```") {
            if inCodeFence {
                inCodeFence = false;
                let codeText = codeLines.join("\n");
                codeLines.clear();
                let idx = blocks.len();
                blocks.push(WordBlock::Paragraph {
                    id: BlockId(format!("o:{idx}")),
                    styleId: None,
                    headingLevel: None,
                    listInfo: None,
                    align: TextAlign::Left,
                    indent: ParagraphIndent {
                        leftTwips: 360,
                        ..ParagraphIndent::default()
                    },
                    spacing: ParagraphSpacing::default(),
                    sectionBreak: false,
                    inlines: vec![WordInline::Run {
                        text: codeText,
                        style: RunStyle {
                            code: Some(true),
                            fontSizeHalfPt: Some(20),
                            ..RunStyle::default()
                        },
                    }],
                });
            } else {
                inCodeFence = true;
                codeLines.clear();
            }
            i += 1;
            continue;
        }
        if inCodeFence {
            codeLines.push(line);
            i += 1;
            continue;
        }

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // 水平分隔线 / 分页符
        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            let idx = blocks.len();
            blocks.push(WordBlock::PageBreak {
                id: BlockId(format!("o:{idx}")),
            });
            i += 1;
            continue;
        }

        // 标题 # .. ######
        if let Some((level, rest)) = parseMarkdownHeading(trimmed) {
            let idx = blocks.len();
            blocks.push(WordBlock::Paragraph {
                id: BlockId(format!("o:{idx}")),
                styleId: Some(format!("Heading{level}")),
                headingLevel: Some(level),
                listInfo: None,
                align: TextAlign::Left,
                indent: ParagraphIndent::default(),
                spacing: ParagraphSpacing::default(),
                sectionBreak: false,
                inlines: parseMarkdownInlines(rest),
            });
            i += 1;
            continue;
        }

        // GFM 表格
        if trimmed.starts_with('|')
            && i + 1 < lines.len()
            && isMarkdownTableSeparator(lines[i + 1].trim())
        {
            let mut rows = Vec::new();
            let headerCells = splitMarkdownTableRow(trimmed);
            rows.push(buildTableRowFromCells(&headerCells, true, blocks.len(), 0));
            i += 2;
            let mut rowIdx = 1usize;
            while i < lines.len() && lines[i].trim().starts_with('|') {
                let rowCells = splitMarkdownTableRow(lines[i].trim());
                rows.push(buildTableRowFromCells(&rowCells, false, blocks.len(), rowIdx));
                rowIdx += 1;
                i += 1;
            }
            let idx = blocks.len();
            blocks.push(WordBlock::Table {
                id: BlockId(format!("o:{idx}")),
                colWidthsTwips: Vec::new(),
                rows,
                borders: TableBorders::default(),
            });
            continue;
        }

        // 无序/有序列表项
        if let Some((ordered, ilvl, body)) = parseMarkdownListItem(line) {
            let idx = blocks.len();
            blocks.push(WordBlock::Paragraph {
                id: BlockId(format!("o:{idx}")),
                styleId: Some("ListParagraph".to_owned()),
                headingLevel: None,
                listInfo: Some(ListBinding {
                    numId: if ordered { 2 } else { 1 },
                    ilvl,
                    ordered,
                    format: Some(if ordered { "decimal" } else { "bullet" }.to_owned()),
                }),
                align: TextAlign::Left,
                indent: ParagraphIndent::default(),
                spacing: ParagraphSpacing::default(),
                sectionBreak: false,
                inlines: parseMarkdownInlines(body),
            });
            i += 1;
            continue;
        }

        // 引用块
        if let Some(quoted) = trimmed.strip_prefix("> ") {
            let idx = blocks.len();
            blocks.push(WordBlock::Paragraph {
                id: BlockId(format!("o:{idx}")),
                styleId: None,
                headingLevel: None,
                listInfo: None,
                align: TextAlign::Left,
                indent: ParagraphIndent {
                    leftTwips: 720,
                    ..ParagraphIndent::default()
                },
                spacing: ParagraphSpacing::default(),
                sectionBreak: false,
                inlines: parseMarkdownInlines(quoted),
            });
            i += 1;
            continue;
        }

        // 普通段落：合并相邻非空普通行
        let mut paraLines = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let next = lines[i].trim();
            if next.is_empty()
                || next.starts_with('#')
                || next.starts_with("```")
                || next.starts_with('|')
                || next.starts_with("> ")
                || next == "---"
                || parseMarkdownListItem(lines[i]).is_some()
            {
                break;
            }
            paraLines.push(next);
            i += 1;
        }
        let joined = paraLines.join(" ");
        let idx = blocks.len();
        blocks.push(WordBlock::Paragraph {
            id: BlockId(format!("o:{idx}")),
            styleId: None,
            headingLevel: None,
            listInfo: None,
            align: TextAlign::Left,
            indent: ParagraphIndent::default(),
            spacing: ParagraphSpacing::default(),
            sectionBreak: false,
            inlines: parseMarkdownInlines(&joined),
        });
    }
}

/// 从 Markdown（以及可选修订建议列表）直接生成标准 `.docx` 字节流。
pub fn buildDocxFromMarkdown(
    markdown: &str,
    title: Option<&str>,
    proposals: &[TrackChangeProposal],
) -> Result<(Vec<u8>, usize, Vec<usize>), DocError> {
    let mut ir = WordDocumentIr::default();
    markdownToWordIrOwned(markdown, &mut ir.blocks);

    let mut appliedIndices = Vec::new();
    let mut nextRevId = 1u64;
    let mut nextCommentId = 1u64;

    if !proposals.is_empty() {
        ir.trackChangesEnabled = true;
        for (idx, proposal) in proposals.iter().enumerate() {
            let mut matched = false;
            for block in &mut ir.blocks {
                if let WordBlock::Paragraph { id, inlines, .. } = block {
                    let commentId = if !proposal.rationale.trim().is_empty() {
                        Some(nextCommentId)
                    } else {
                        None
                    };
                    if applyProposalToParagraphInlines(
                        inlines,
                        proposal,
                        nextRevId,
                        nextRevId + 1,
                        commentId,
                    ) {
                        nextRevId += 2;
                        if let Some(cid) = commentId {
                            nextCommentId += 1;
                            let paraId = format!("{:08X}", 0x5000_0000u32 + cid as u32);
                            ir.comments.push(WordCommentThread {
                                id: cid,
                                root: WordCommentEntry {
                                    id: cid,
                                    author: if proposal.author.is_empty() {
                                        "Coda".to_owned()
                                    } else {
                                        proposal.author.clone()
                                    },
                                    initials: None,
                                    dateIso: if proposal.dateIso.is_empty() {
                                        "2026-01-01T00:00:00Z".to_owned()
                                    } else {
                                        proposal.dateIso.clone()
                                    },
                                    text: proposal.rationale.clone(),
                                    paraId: Some(paraId),
                                    durableId: None,
                                },
                                replies: Vec::new(),
                                resolved: false,
                                anchorBlockId: Some(id.clone()),
                            });
                        }
                        matched = true;
                        break;
                    }
                }
            }
            if matched {
                appliedIndices.push(idx);
            }
        }
    }

    let bytes = buildDocxFromIr(&ir, title, &BTreeMap::new())?;
    let count = appliedIndices.len();
    Ok((bytes, count, appliedIndices))
}

fn serializeFreshBlock(
    block: &WordBlock,
    out: &mut String,
    docRels: &mut Relationships,
    relsDirty: &mut bool,
    assetRelIdMap: &BTreeMap<String, String>,
    nextDocPrId: &mut u64,
    paraSeed: &mut u32,
) {
    match block {
        WordBlock::Paragraph {
            styleId,
            headingLevel,
            listInfo,
            align,
            indent,
            spacing,
            inlines,
            ..
        } => {
            let pid = format!("{:08X}", *paraSeed);
            *paraSeed = paraSeed.wrapping_add(2);
            out.push_str(&format!(r#"<w:p w14:paraId="{pid}">"#));
            let mut pPr = String::new();
            if let Some(sid) = styleId
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| headingLevel.map(|l| format!("Heading{}", l.clamp(1, 6))))
            {
                pPr.push_str(&format!(r#"<w:pStyle w:val="{}"/>"#, escapeXmlAttr(&sid)));
            }
            if let Some(l) = listInfo {
                pPr.push_str(&format!(
                    r#"<w:numPr><w:ilvl w:val="{}"/><w:numId w:val="{}"/></w:numPr>"#,
                    l.ilvl, l.numId
                ));
            }
            if *align != TextAlign::Left {
                let v = match align {
                    TextAlign::Center => "center",
                    TextAlign::Right => "right",
                    TextAlign::Justify => "both",
                    TextAlign::Left => "left",
                };
                pPr.push_str(&format!(r#"<w:jc w:val="{v}"/>"#));
            }
            if indent.leftTwips != 0 || indent.firstLineTwips != 0 {
                pPr.push_str(&format!(
                    r#"<w:ind w:left="{}" w:firstLine="{}"/>"#,
                    indent.leftTwips, indent.firstLineTwips
                ));
            }
            if spacing.beforeTwips.is_some() || spacing.afterTwips.is_some() {
                pPr.push_str(&format!(
                    r#"<w:spacing w:before="{}" w:after="{}"/>"#,
                    spacing.beforeTwips.unwrap_or(0),
                    spacing.afterTwips.unwrap_or(120)
                ));
            }
            if !pPr.is_empty() {
                out.push_str(&format!("<w:pPr>{pPr}</w:pPr>"));
            }
            for inl in inlines {
                serializeInline(inl, out, docRels, relsDirty, assetRelIdMap, nextDocPrId);
            }
            out.push_str("</w:p>");
        }
        WordBlock::Table { rows, borders, .. } => {
            let style = escapeXmlAttr(borders.style.as_deref().unwrap_or("single"));
            let sz = borders.sizeEighthPt.unwrap_or(4);
            let color = escapeXmlAttr(borders.color.as_deref().unwrap_or("D0D7DE"));
            out.push_str(&format!(
                r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblBorders><w:top w:val="{style}" w:sz="{sz}" w:space="0" w:color="{color}"/><w:left w:val="{style}" w:sz="{sz}" w:space="0" w:color="{color}"/><w:bottom w:val="{style}" w:sz="{sz}" w:space="0" w:color="{color}"/><w:right w:val="{style}" w:sz="{sz}" w:space="0" w:color="{color}"/><w:insideH w:val="{style}" w:sz="{sz}" w:space="0" w:color="{color}"/><w:insideV w:val="{style}" w:sz="{sz}" w:space="0" w:color="{color}"/></w:tblBorders></w:tblPr>"#
            ));
            for row in rows {
                out.push_str("<w:tr>");
                if row.isHeader {
                    out.push_str("<w:trPr><w:tblHeader/></w:trPr>");
                }
                for cell in &row.cells {
                    out.push_str("<w:tc><w:tcPr>");
                    if cell.gridSpan > 1 {
                        out.push_str(&format!(r#"<w:gridSpan w:val="{}"/>"#, cell.gridSpan));
                    }
                    match cell.vMerge {
                        VMergeState::Restart => out.push_str(r#"<w:vMerge w:val="restart"/>"#),
                        VMergeState::Continue => out.push_str("<w:vMerge/>"),
                        VMergeState::None => {}
                    }
                    out.push_str("</w:tcPr>");
                    if cell.blocks.is_empty() {
                        out.push_str("<w:p/>");
                    } else {
                        for child in &cell.blocks {
                            serializeFreshBlock(
                                child,
                                out,
                                docRels,
                                relsDirty,
                                assetRelIdMap,
                                nextDocPrId,
                                paraSeed,
                            );
                        }
                    }
                    out.push_str("</w:tc>");
                }
                out.push_str("</w:tr>");
            }
            out.push_str("</w:tbl>");
        }
        WordBlock::ContentControl { children, .. } => {
            for child in children {
                serializeFreshBlock(
                    child,
                    out,
                    docRels,
                    relsDirty,
                    assetRelIdMap,
                    nextDocPrId,
                    paraSeed,
                );
            }
        }
        WordBlock::PageBreak { .. } => {
            out.push_str(r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#);
        }
        WordBlock::PreservedOpaque { fallbackText, .. } => {
            if let Some(txt) = fallbackText {
                out.push_str(&format!(
                    r#"<w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                    escapeXmlText(txt)
                ));
            }
        }
    }
}

fn parseMarkdownHeading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &line[hashes..];
        if let Some(afterSpace) = rest.strip_prefix(' ') {
            return Some((hashes as u8, afterSpace.trim()));
        }
    }
    None
}

fn parseMarkdownListItem(line: &str) -> Option<(bool, u8, &str)> {
    let indentSpaces = line.bytes().take_while(|&b| b == b' ').count();
    let ilvl = (indentSpaces / 2).min(6) as u8;
    let trimmed = &line[indentSpaces..];
    if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        return Some((false, ilvl, rest.trim()));
    }
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0
        && let Some(rest) = trimmed[digits..].strip_prefix(". ")
    {
        return Some((true, ilvl, rest.trim()));
    }
    None
}

fn isMarkdownTableSeparator(line: &str) -> bool {
    line.starts_with('|')
        && line.contains('-')
        && line
            .bytes()
            .all(|b| matches!(b, b'|' | b'-' | b':' | b' ' | b'\t'))
}

fn splitMarkdownTableRow(line: &str) -> Vec<String> {
    let trimmed = line.trim().trim_start_matches('|').trim_end_matches('|');
    trimmed
        .split('|')
        .map(|s| s.trim().replace("\\|", "|"))
        .collect()
}

fn buildTableRowFromCells(
    cells: &[String],
    isHeader: bool,
    tableIdx: usize,
    rowIdx: usize,
) -> WordTableRow {
    WordTableRow {
        isHeader,
        cells: cells
            .iter()
            .enumerate()
            .map(|(colIdx, text)| WordTableCell {
                blocks: vec![WordBlock::Paragraph {
                    id: BlockId(format!("o:{tableIdx}:r{rowIdx}c{colIdx}b0")),
                    styleId: None,
                    headingLevel: None,
                    listInfo: None,
                    align: TextAlign::Left,
                    indent: ParagraphIndent::default(),
                    spacing: ParagraphSpacing::default(),
                    sectionBreak: false,
                    inlines: parseMarkdownInlines(text),
                }],
                gridSpan: 1,
                vMerge: VMergeState::None,
                widthTwips: None,
                shading: None,
            })
            .collect(),
    }
}

/// 轻量行内 Markdown 解析（`**粗体**`、`*斜体*`、`` `代码` ``、`~~删除线~~`、`[文本](链接)`）。
pub fn parseMarkdownInlines(input: &str) -> Vec<WordInline> {
    let mut out = Vec::new();
    let mut rest = input;
    let mut plain = String::new();

    let flushPlain = |plain: &mut String, out: &mut Vec<WordInline>| {
        if !plain.is_empty() {
            out.push(WordInline::Run {
                text: std::mem::take(plain),
                style: RunStyle::default(),
            });
        }
    };

    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
            && end > 0
        {
            flushPlain(&mut plain, &mut out);
            out.push(WordInline::Run {
                text: after[..end].to_owned(),
                style: RunStyle {
                    bold: Some(true),
                    ..RunStyle::default()
                },
            });
            rest = &after[end + 2..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("~~")
            && let Some(end) = after.find("~~")
            && end > 0
        {
            flushPlain(&mut plain, &mut out);
            out.push(WordInline::Run {
                text: after[..end].to_owned(),
                style: RunStyle {
                    strike: Some(true),
                    ..RunStyle::default()
                },
            });
            rest = &after[end + 2..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
            && end > 0
        {
            flushPlain(&mut plain, &mut out);
            out.push(WordInline::Run {
                text: after[..end].to_owned(),
                style: RunStyle {
                    code: Some(true),
                    ..RunStyle::default()
                },
            });
            rest = &after[end + 1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('*')
            && !after.starts_with('*')
            && let Some(end) = after.find('*')
            && end > 0
        {
            flushPlain(&mut plain, &mut out);
            out.push(WordInline::Run {
                text: after[..end].to_owned(),
                style: RunStyle {
                    italic: Some(true),
                    ..RunStyle::default()
                },
            });
            rest = &after[end + 1..];
            continue;
        }
        if let Some(afterBracket) = rest.strip_prefix('[')
            && let Some(closeBracket) = afterBracket.find("](")
        {
            let afterParen = &afterBracket[closeBracket + 2..];
            if let Some(closeParen) = afterParen.find(')') {
                let label = &afterBracket[..closeBracket];
                let href = &afterParen[..closeParen];
                flushPlain(&mut plain, &mut out);
                out.push(WordInline::Hyperlink {
                    href: href.to_owned(),
                    relId: None,
                    children: vec![WordInline::Run {
                        text: label.to_owned(),
                        style: RunStyle {
                            color: Some("0969DA".to_owned()),
                            underline: Some(true),
                            ..RunStyle::default()
                        },
                    }],
                });
                rest = &afterParen[closeParen + 1..];
                continue;
            }
        }
        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            plain.push(ch);
            rest = chars.as_str();
        }
    }
    flushPlain(&mut plain, &mut out);
    out
}

fn defaultContentTypes() -> ContentTypes {
    let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/><Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/></Types>"#;
    ContentTypes::parse(xml.as_bytes()).unwrap_or_default()
}

fn defaultDocRels() -> Relationships {
    Relationships {
        items: vec![
            Relationship {
                id: "rId1".to_owned(),
                relType: "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles"
                    .to_owned(),
                target: "styles.xml".to_owned(),
                external: false,
            },
            Relationship {
                id: "rId2".to_owned(),
                relType:
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering"
                        .to_owned(),
                target: "numbering.xml".to_owned(),
                external: false,
            },
            Relationship {
                id: "rId3".to_owned(),
                relType:
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings"
                        .to_owned(),
                target: "settings.xml".to_owned(),
                external: false,
            },
        ],
    }
}

fn defaultStylesXml() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:eastAsia="SimSun" w:hAnsi="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="120" w:line="276" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="240" w:after="120"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="36"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="200" w:after="100"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:sz w:val="30"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="160" w:after="80"/><w:outlineLvl w:val="2"/></w:pPr><w:rPr><w:b/><w:sz w:val="26"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:pPr><w:ind w:left="720"/></w:pPr></w:style></w:styles>"#
}

fn defaultNumberingXml() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
}

fn writeZipPart<W: Write + std::io::Seek>(
    writer: &mut ZipWriter<W>,
    name: &str,
    data: &[u8],
    options: SimpleFileOptions,
) -> Result<(), DocError> {
    writer
        .start_file(name, options)
        .map_err(|_| DocError::bad("创建 DOCX 内部部件失败"))?;
    writer
        .write_all(data)
        .map_err(|_| DocError::bad("写入 DOCX 内部部件失败"))
}
