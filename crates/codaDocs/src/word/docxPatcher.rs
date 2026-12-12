//! DOCX 局部无损写回器与属性三方合并（`docs/codaDocsWordDesign.md` `CDW-D3`、§3.4）。
//!
//! - 未改动顶层块与 `PreservedOpaque` 块原样写出其初始 `rawXml` 字节；
//! - 脏段落执行三方合并（原 XML、基线 IR、编辑后 IR）：保留原 `<w:p ...>` 属性（`w14:paraId`/`rsid*`）、
//!   保留原 `w:pPr` 中 IR 未改动或未知子元素（含 `w:sectPr`/`w:numPr`/`w14:*`），只覆盖实际变化的属性；
//! - 新嵌入图片经魔数校验（仅 PNG/JPEG/GIF/BMP，拒 SVG）按 SHA-256 去重写至 `word/media/img_<hash>.<ext>`；
//! - 生成的 `PatchPlan` 仅替换变动部件，未修改部件经 `ZipPackage` `raw_copy_file` 逐字节与 CRC32 原样保留。

use crate::{
    container::PatchPlan,
    error::DocError,
    ooxml::{
        opc::{Relationship, Relationships, relsPathForPart},
        xmlPatch::{ByteReplacement, applyBytePatches, escapeXmlAttr, escapeXmlText, scanChildBlockSpans},
    },
    word::{
        docxReader::{BlockOrigin, ParsedDocx, detectSafeImageFormat},
        ir::{
            AnchorEdge, AnchorKind, BlockId, PageSetup, ParagraphIndent, ParagraphSpacing,
            RunStyle, TextAlign, VMergeState, WordBlock, WordInline, WordTableCell, WordTableRow,
        },
        trackChanges::{
            commentsExtRelType, commentsExtensibleRelType, commentsIdsRelType, commentsRelType,
            patchSettingsTrackRevisions, registerCommentPartsInOpc, serializeCommentThreads,
        },
    },
};
use quick_xml::{Reader, events::Event};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const imageRelType: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
pub const hyperlinkRelType: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";

/// 待写回的一个顶层块条目（绑定原 XML 与基线 IR，新建块为 `None`）。
#[derive(Debug, Clone)]
pub struct WorkingBlock {
    pub block: WordBlock,
    pub origin: Option<BlockOrigin>,
    /// 该块在会话中是否被修改过；未修改块直接原样输出 `origin.rawXml`。
    pub dirty: bool,
    /// 若块原本是 `PreservedOpaque` 且在会话中被就地解决修订，则保存新原始 XML。
    pub resolvedRawXml: Option<Vec<u8>>,
    /// 跨块删除分节段落时迁入的原始 `<w:sectPr>...</w:sectPr>` 片段。
    pub adoptedSectPrXml: Option<String>,
    /// 新建块分配的 8 位十六进制 `w14:paraId`。
    pub allocatedParaIdHex: Option<String>,
}

/// 在内存中维护完整可局部写回的 DOCX 工作集，生成 `PatchPlan`。
pub fn buildDocxPatchPlan(
    parsed: &ParsedDocx,
    workingBlocks: &[WorkingBlock],
    pageSetupDirty: bool,
    commentsDirty: bool,
    settingsDirty: bool,
    existingSettingsXml: Option<&[u8]>,
    newMedia: &BTreeMap<String, (String, String, Vec<u8>)>,
) -> Result<PatchPlan, DocError> {
    let mut plan = PatchPlan::new();
    let mut contentTypes = parsed.contentTypes.clone();
    let mut docRels = parsed.docRels.clone();
    let mut relsDirty = false;
    let mut ctDirty = false;

    // 1. 嵌入新增图片（SHA-256 去重，仅 PNG / JPEG / GIF / BMP）
    let mut assetRelIdMap: BTreeMap<String, String> = BTreeMap::new();
    for rel in &docRels.items {
        if !rel.external && rel.relType.ends_with("/image") {
            for (assetId, (partPath, _, _)) in &parsed.mediaByAssetId {
                if partPath.ends_with(&rel.target)
                    || format!("word/{}", rel.target.trim_start_matches('/')) == *partPath
                {
                    assetRelIdMap.insert(assetId.clone(), rel.id.clone());
                }
            }
        }
    }

    for (assetId, (partPath, mime, bytes)) in newMedia {
        let Some((ext, checkedMime)) = detectSafeImageFormat(bytes) else {
            return Err(DocError::new(
                400,
                "UNSUPPORTED",
                "内嵌图片格式不受支持或魔数无效（仅支持 PNG / JPEG / GIF / BMP）",
            ));
        };
        let _ = mime;
        contentTypes.ensureDefault(ext, checkedMime)?;
        ctDirty = true;
        plan.setPart(partPath, bytes.clone())?;
        let relTarget = partPath
            .strip_prefix("word/")
            .unwrap_or(partPath.as_str())
            .to_owned();
        if let Some(existing) = docRels
            .items
            .iter()
            .find(|r| !r.external && r.relType == imageRelType && r.target == relTarget)
        {
            assetRelIdMap.insert(assetId.clone(), existing.id.clone());
        } else {
            let rid = allocateRelId(&docRels);
            docRels.items.push(Relationship {
                id: rid.clone(),
                relType: imageRelType.to_owned(),
                target: relTarget,
                external: false,
            });
            assetRelIdMap.insert(assetId.clone(), rid);
            relsDirty = true;
        }
    }

    // 2. 构建更新后的 word/document.xml（保留 <w:document ...> 与 <w:body> 头尾及未改块原字节）
    let mut nextDocPrId = 1000u64;
    let bodyChanged = workingBlocks.iter().any(|wb| wb.dirty || wb.origin.is_none() || wb.resolvedRawXml.is_some() || wb.adoptedSectPrXml.is_some())
        || workingBlocks.len() != parsed.bodySpans.len()
        || pageSetupDirty;

    if bodyChanged {
        let newDocXml = rebuildDocumentXml(
            parsed,
            workingBlocks,
            &parsed.ir.pageSetup,
            pageSetupDirty,
            &mut docRels,
            &mut relsDirty,
            &assetRelIdMap,
            &mut nextDocPrId,
        )?;
        plan.setPart(&parsed.documentPartPath, newDocXml)?;
    }

    // 3. 批注线程部件写回
    if commentsDirty {
        if parsed.ir.comments.is_empty() {
            for part in [
                "word/comments.xml",
                "word/commentsExtended.xml",
                "word/commentsIds.xml",
                "word/commentsExtensible.xml",
            ] {
                plan.removePart(part)?;
                if contentTypes.removeOverride(part) {
                    ctDirty = true;
                }
            }
            let beforeRels = docRels.items.len();
            docRels.items.retain(|r| {
                !matches!(
                    r.relType.as_str(),
                    commentsRelType
                        | commentsExtRelType
                        | commentsIdsRelType
                        | commentsExtensibleRelType
                ) && !matches!(
                    r.target.to_ascii_lowercase().as_str(),
                    "comments.xml"
                        | "commentsextended.xml"
                        | "commentsids.xml"
                        | "commentsextensible.xml"
                        | "/word/comments.xml"
                        | "/word/commentsextended.xml"
                        | "/word/commentsids.xml"
                        | "/word/commentsextensible.xml"
                )
            });
            if docRels.items.len() != beforeRels {
                relsDirty = true;
            }
        } else {
            let parts = serializeCommentThreads(
                &parsed.ir.comments,
                parsed.hasCommentsExtended,
                parsed.hasCommentsIds,
                parsed.hasCommentsExtensible,
                parsed.hasPeopleXml,
            );
            plan.setPart("word/comments.xml", parts.commentsXml.clone())?;
            if let Some(ext) = &parts.commentsExtendedXml {
                plan.setPart("word/commentsExtended.xml", ext.clone())?;
            }
            if let Some(ids) = &parts.commentsIdsXml {
                plan.setPart("word/commentsIds.xml", ids.clone())?;
            }
            if let Some(ex) = &parts.commentsExtensibleXml {
                plan.setPart("word/commentsExtensible.xml", ex.clone())?;
            }
            if let Some(ppl) = &parts.peopleXml {
                plan.setPart("word/people.xml", ppl.clone())?;
            }
            registerCommentPartsInOpc(&parts, &mut contentTypes, &mut docRels)?;
            relsDirty = true;
            ctDirty = true;
        }
    }

    // 4. 修订开关 word/settings.xml 写回
    if settingsDirty {
        let patchedSettings =
            patchSettingsTrackRevisions(existingSettingsXml, parsed.ir.trackChangesEnabled)?;
        plan.setPart("word/settings.xml", patchedSettings)?;
        contentTypes.ensureOverride(
            "/word/settings.xml",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml",
        )?;
        docRels.ensureInternalRelationship(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings",
            "settings.xml",
        );
        relsDirty = true;
        ctDirty = true;
    }

    if relsDirty {
        let relsPath = relsPathForPart(&parsed.documentPartPath);
        plan.setPart(&relsPath, docRels.toXmlBytes())?;
    }
    if ctDirty {
        plan.setPart("[Content_Types].xml", contentTypes.toXmlBytes())?;
    }

    Ok(plan)
}

/// 计算去重媒体路径与 `assetId`（SHA-256 前 16 位 hex）。
pub fn prepareEmbeddedImage(bytes: &[u8]) -> Result<(String, String, &'static str), DocError> {
    if bytes.is_empty() || bytes.len() > 20 * 1024 * 1024 {
        return Err(DocError::bad("内嵌图片为空或超过 20 MB 单图上限"));
    }
    let Some((ext, mime)) = detectSafeImageFormat(bytes) else {
        return Err(DocError::new(
            400,
            "UNSUPPORTED",
            "仅支持嵌入 PNG / JPEG / GIF / BMP 图片，已拒绝 SVG 或不受支持的格式",
        ));
    };
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        hex.push_str(&format!("{b:02x}"));
    }
    let assetId = format!("img_{hex}");
    let partPath = format!("word/media/img_{hex}.{ext}");
    Ok((assetId, partPath, mime))
}

fn documentDeclaresW14Ns(xmlStr: &str) -> bool {
    if let Some(docStart) = xmlStr.find("<w:document")
        && let Some(gt) = xmlStr[docStart..].find('>')
    {
        let openTag = &xmlStr[docStart..=docStart + gt];
        return openTag.contains("xmlns:w14=");
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn rebuildDocumentXml(
    parsed: &ParsedDocx,
    workingBlocks: &[WorkingBlock],
    pageSetup: &PageSetup,
    pageSetupDirty: bool,
    docRels: &mut Relationships,
    relsDirty: &mut bool,
    assetRelIdMap: &BTreeMap<String, String>,
    nextDocPrId: &mut u64,
) -> Result<Vec<u8>, DocError> {
    let rawDocXml = parsed.rawDocumentXml.as_slice();
    let xmlStr = std::str::from_utf8(rawDocXml)
        .map_err(|_| DocError::new(400, "MALFORMED", "word/document.xml 不是有效 UTF-8"))?;
    let hasW14Ns = documentDeclaresW14Ns(xmlStr);

    // 1. 快速原位字节补丁路径：未改页面设置且块序与原 bodySpans 1:1 对齐时，仅替换脏块字节区间，
    //    原样保留所有未改动块、块间空白、XML 注释、body 级书签/批注标记与尾部 <w:sectPr>
    let canBytePatch = !pageSetupDirty
        && workingBlocks.len() == parsed.bodySpans.len()
        && workingBlocks.iter().enumerate().all(|(i, wb)| {
            wb.origin.as_ref().is_some_and(|o| {
                o.span.byteStart == parsed.bodySpans[i].byteStart
                    && o.span.byteEnd == parsed.bodySpans[i].byteEnd
            })
        });
    if canBytePatch {
        let mut patches: Vec<ByteReplacement> = Vec::new();
        for wb in workingBlocks {
            let needsReplace = wb.dirty || wb.resolvedRawXml.is_some() || wb.adoptedSectPrXml.is_some();
            if !needsReplace {
                continue;
            }
            let Some(origin) = wb.origin.as_ref() else {
                continue;
            };
            let replacement = if !wb.dirty && wb.adoptedSectPrXml.is_none() {
                if let Some(resolved) = wb.resolvedRawXml.as_ref() {
                    resolved.clone()
                } else {
                    continue;
                }
            } else if wb.block.isOpaque() {
                if let Some(resolved) = wb.resolvedRawXml.as_ref() {
                    resolved.clone()
                } else {
                    origin.rawXml.clone()
                }
            } else {
                serializeWorkingBlock(
                    wb,
                    hasW14Ns,
                    docRels,
                    relsDirty,
                    assetRelIdMap,
                    nextDocPrId,
                )
                .into_bytes()
            };
            patches.push(ByteReplacement {
                start: origin.span.byteStart,
                end: origin.span.byteEnd,
                replacement,
            });
        }
        return applyBytePatches(rawDocXml, &patches);
    }

    // 2. 结构变动路径（有块增删或页面设置变更）：重建 <w:body> 并完整回放 body 级非内容标记
    let bodyOpenStart = xmlStr
        .find("<w:body")
        .ok_or_else(|| DocError::new(400, "MALFORMED", "word/document.xml 缺少 <w:body>"))?;
    let bodyOpenEnd = xmlStr[bodyOpenStart..]
        .find('>')
        .map(|off| bodyOpenStart + off + 1)
        .ok_or_else(|| DocError::new(400, "MALFORMED", "<w:body> 标签未闭合"))?;
    let bodyCloseStart = xmlStr
        .rfind("</w:body>")
        .ok_or_else(|| DocError::new(400, "MALFORMED", "word/document.xml 缺少 </w:body>"))?;

    let prefix = &xmlStr[..bodyOpenEnd];
    let suffix = &xmlStr[bodyCloseStart..];

    // 使用 quick-xml 精确定位顶层尾部 <w:sectPr>
    let trailingSectPr = extractTrailingBodySectPr(rawDocXml);

    // 按块锚点索引 body 级非内容子元素（如裸露在 w:body 下的 bookmarkStart/End 等）
    let mut extrasBeforeId: BTreeMap<String, Vec<&[u8]>> = BTreeMap::new();
    let mut trailingExtras: Vec<&[u8]> = Vec::new();
    let survivingIds: BTreeSet<&str> = workingBlocks
        .iter()
        .map(|wb| wb.block.id().asStr())
        .collect();
    for (anchorOpt, rawBytes) in &parsed.bodyExtraChildren {
        if let Some(aid) = anchorOpt
            && survivingIds.contains(aid.asStr())
        {
            extrasBeforeId
                .entry(aid.asStr().to_owned())
                .or_default()
                .push(rawBytes.as_slice());
        } else {
            trailingExtras.push(rawBytes.as_slice());
        }
    }

    let mut out = String::with_capacity(xmlStr.len() + 1024);
    out.push_str(prefix);

    for wb in workingBlocks {
        if let Some(extras) = extrasBeforeId.remove(wb.block.id().asStr()) {
            for raw in extras {
                out.push_str(&String::from_utf8_lossy(raw));
            }
        }
        if !wb.dirty && wb.adoptedSectPrXml.is_none() {
            if let Some(resolved) = wb.resolvedRawXml.as_ref() {
                out.push_str(&String::from_utf8_lossy(resolved));
                continue;
            }
            if let Some(origin) = wb.origin.as_ref() {
                // 未改动的块 100% 逐字节原样输出
                out.push_str(&String::from_utf8_lossy(&origin.rawXml));
                continue;
            }
        }
        // PreservedOpaque 始终按原字节写出（除非已解决修订更新了 resolvedRawXml）
        if wb.block.isOpaque() {
            if let Some(resolved) = wb.resolvedRawXml.as_ref() {
                out.push_str(&String::from_utf8_lossy(resolved));
            } else if let Some(origin) = wb.origin.as_ref() {
                out.push_str(&String::from_utf8_lossy(&origin.rawXml));
            }
            continue;
        }

        let serialized = serializeWorkingBlock(
            wb,
            hasW14Ns,
            docRels,
            relsDirty,
            assetRelIdMap,
            nextDocPrId,
        );
        out.push_str(&serialized);
    }

    for raw in trailingExtras {
        out.push_str(&String::from_utf8_lossy(raw));
    }

    // 写回尾部 <w:sectPr>
    if pageSetupDirty {
        out.push_str(&patchOrBuildSectPr(trailingSectPr.as_deref(), pageSetup));
    } else if let Some(sectPr) = trailingSectPr {
        out.push_str(&sectPr);
    } else {
        out.push_str(&buildSectPrXml(pageSetup));
    }

    out.push_str(suffix);
    Ok(out.into_bytes())
}

fn extractTrailingBodySectPr(rawDocXml: &[u8]) -> Option<String> {
    let spans = scanChildBlockSpans(rawDocXml, "body", &[]).ok()?;
    let sectSpan = spans.iter().rev().find(|s| {
        let local = s
            .tagName
            .rsplit_once(':')
            .map_or(s.tagName.as_str(), |(_, l)| l);
        local == "sectPr"
    })?;
    std::str::from_utf8(&rawDocXml[sectSpan.byteStart..sectSpan.byteEnd])
        .ok()
        .map(str::to_owned)
}

fn patchOrBuildSectPr(existing: Option<&str>, setup: &PageSetup) -> String {
    let orientAttr = if setup.landscape {
        r#" w:orient="landscape""#
    } else {
        ""
    };
    let pgSz = format!(
        r#"<w:pgSz w:w="{}" w:h="{}"{orientAttr}/>"#,
        setup.widthTwips, setup.heightTwips
    );
    let pgMar = format!(
        r#"<w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="720" w:footer="720" w:gutter="0"/>"#,
        setup.marginTopTwips, setup.marginRightTwips, setup.marginBottomTwips, setup.marginLeftTwips
    );

    if let Some(orig) = existing {
        // 保留原有 headerReference / footerReference / cols 等其余 sectPr 子元素，仅替换 pgSz 与 pgMar
        let mut s = removeXmlTagSimple(orig, "w:pgSz");
        s = removeXmlTagSimple(&s, "w:pgMar");
        if let Some(close) = s.rfind("</w:sectPr>") {
            let mut merged = String::with_capacity(s.len() + pgSz.len() + pgMar.len());
            merged.push_str(&s[..close]);
            merged.push_str(&pgSz);
            merged.push_str(&pgMar);
            merged.push_str(&s[close..]);
            return merged;
        }
    }
    buildSectPrXml(setup)
}

pub(crate) fn buildSectPrXml(setup: &PageSetup) -> String {
    let orientAttr = if setup.landscape {
        r#" w:orient="landscape""#
    } else {
        ""
    };
    format!(
        r#"<w:sectPr><w:pgSz w:w="{}" w:h="{}"{orientAttr}/><w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#,
        setup.widthTwips,
        setup.heightTwips,
        setup.marginTopTwips,
        setup.marginRightTwips,
        setup.marginBottomTwips,
        setup.marginLeftTwips
    )
}

fn serializeWorkingBlock(
    wb: &WorkingBlock,
    hasW14Ns: bool,
    docRels: &mut Relationships,
    relsDirty: &mut bool,
    assetRelIdMap: &BTreeMap<String, String>,
    nextDocPrId: &mut u64,
) -> String {
    let baseRawXml = wb
        .resolvedRawXml
        .as_deref()
        .or_else(|| wb.origin.as_ref().map(|o| o.rawXml.as_slice()));

    match &wb.block {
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
            let origXmlStr = baseRawXml.and_then(|b| std::str::from_utf8(b).ok());
            let basePara = wb.origin.as_ref().map(|o| &o.baselineBlock);

            // 保留原始 <w:p ...> 开标签属性（w14:paraId / rsidR / rsidP 等）；仅当文档声明了 xmlns:w14 时为新段写入 w14:paraId
            let openTag = if let Some(orig) = origXmlStr
                && let Some(gt) = orig.find('>')
            {
                let rawOpen = &orig[..=gt];
                if let Some(stripped) = rawOpen.strip_suffix("/>") {
                    format!("{stripped}>")
                } else {
                    rawOpen.to_owned()
                }
            } else if hasW14Ns
                && let Some(pid) = wb.allocatedParaIdHex.as_deref()
            {
                format!(r#"<w:p w14:paraId="{}">"#, escapeXmlAttr(pid))
            } else {
                "<w:p>".to_owned()
            };

            let pPrXml = buildMergedPPr(
                origXmlStr,
                basePara,
                styleId.as_deref(),
                *headingLevel,
                listInfo.as_ref(),
                *align,
                indent,
                spacing,
                wb.adoptedSectPrXml.as_deref(),
            );

            let mut out = String::new();
            out.push_str(&openTag);
            out.push_str(&pPrXml);
            for inl in inlines {
                serializeInline(inl, &mut out, docRels, relsDirty, assetRelIdMap, nextDocPrId);
            }
            out.push_str("</w:p>");
            out
        }
        WordBlock::Table {
            colWidthsTwips,
            rows,
            borders,
            ..
        } => {
            let origXmlStr = baseRawXml.and_then(|b| std::str::from_utf8(b).ok());
            serializeTable(
                origXmlStr,
                hasW14Ns,
                colWidthsTwips,
                rows,
                borders,
                docRels,
                relsDirty,
                assetRelIdMap,
                nextDocPrId,
            )
        }
        WordBlock::ContentControl { children, .. } => {
            // 保留原 <w:sdtPr> 原样，仅替换 <w:sdtContent> 内部块
            let origXmlStr = baseRawXml
                .and_then(|b| std::str::from_utf8(b).ok())
                .unwrap_or("");
            let sdtHeader = if let Some(contentStart) = origXmlStr.find("<w:sdtContent>") {
                &origXmlStr[..contentStart + "<w:sdtContent>".len()]
            } else {
                "<w:sdt><w:sdtContent>"
            };
            let mut out = String::from(sdtHeader);
            for child in children {
                let childWb = WorkingBlock {
                    block: child.clone(),
                    origin: None,
                    dirty: true,
                    resolvedRawXml: None,
                    adoptedSectPrXml: None,
                    allocatedParaIdHex: None,
                };
                out.push_str(&serializeWorkingBlock(
                    &childWb,
                    hasW14Ns,
                    docRels,
                    relsDirty,
                    assetRelIdMap,
                    nextDocPrId,
                ));
            }
            out.push_str("</w:sdtContent></w:sdt>");
            out
        }
        WordBlock::PageBreak { .. } => {
            r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#.to_owned()
        }
        WordBlock::PreservedOpaque { .. } => baseRawXml
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default(),
    }
}

/// 按 ECMA-376 CT_PPr XSD 顺序返回 `<w:pPr>` 子元素的排序权重，确保写回 XML 通过 Word 严格校验。
fn pPrChildOrderRank(localName: &str) -> u16 {
    match localName {
        "pStyle" => 10,
        "keepNext" => 15,
        "keepLines" => 16,
        "pageBreakBefore" => 17,
        "framePr" => 18,
        "widowControl" => 19,
        "numPr" => 25,
        "suppressLineNumbers" => 30,
        "pBdr" => 31,
        "shd" => 32,
        "tabs" => 33,
        "suppressAutoHyphens" => 34,
        "kinsoku" => 35,
        "wordWrap" => 36,
        "overflowPunct" => 37,
        "topLinePunct" => 38,
        "autoSpaceDE" => 39,
        "autoSpaceDN" => 40,
        "bidi" => 41,
        "adjustRightInd" => 42,
        "snapToGrid" => 43,
        "spacing" => 50,
        "ind" => 60,
        "contextualSpacing" => 65,
        "mirrorIndents" => 66,
        "suppressOverlap" => 67,
        "jc" => 70,
        "textDirection" => 75,
        "textAlignment" => 76,
        "textboxTightWrap" => 77,
        "outlineLvl" => 78,
        "divId" => 79,
        "cnfStyle" => 80,
        "rPr" => 100,
        "sectPr" => 110,
        "pPrChange" => 120,
        _ => 90,
    }
}

/// 提取 `<w:pPr ...>...</w:pPr>` 的开标签及所有直接子元素 `(localName, rawXml)`。
fn parseDirectPPrChildren(pPrXml: &str) -> (String, Vec<(String, String)>) {
    let openTag = if let Some(gt) = pPrXml.find('>') {
        let rawOpen = &pPrXml[..=gt];
        if let Some(prefix) = rawOpen.strip_suffix("/>") {
            return (format!("{prefix}>"), Vec::new());
        }
        rawOpen.to_owned()
    } else {
        "<w:pPr>".to_owned()
    };

    let mut children = Vec::new();
    let mut reader = Reader::from_str(pPrXml);
    let mut depth = 0usize;
    let mut activeChild: Option<(String, usize)> = None;

    loop {
        let beforePos = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                if depth == 2 {
                    let qn = e.name();
                    let full = qn.as_ref();
                    let local = full.rsplit_once(':').map_or(full, |(_, l)| l).to_owned();
                    let start = findNextLt(pPrXml.as_bytes(), beforePos);
                    activeChild = Some((local, start));
                }
            }
            Ok(Event::Empty(ref e)) => {
                if depth == 1 {
                    let afterPos = reader.buffer_position() as usize;
                    let qn = e.name();
                    let full = qn.as_ref();
                    let local = full.rsplit_once(':').map_or(full, |(_, l)| l).to_owned();
                    let start = findNextLt(pPrXml.as_bytes(), beforePos);
                    if start <= afterPos && afterPos <= pPrXml.len() {
                        children.push((local, pPrXml[start..afterPos].to_owned()));
                    }
                }
            }
            Ok(Event::End(_)) => {
                let afterPos = reader.buffer_position() as usize;
                if depth == 2
                    && let Some((local, start)) = activeChild.take()
                    && start <= afterPos
                    && afterPos <= pPrXml.len()
                {
                    children.push((local, pPrXml[start..afterPos].to_owned()));
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    (openTag, children)
}

fn findNextLt(bytes: &[u8], fromPos: usize) -> usize {
    let start = fromPos.min(bytes.len());
    match bytes[start..].iter().position(|&b| b == b'<') {
        Some(rel) => start + rel,
        None => start,
    }
}

/// 三方合并段落属性 `<w:pPr>`：保留原 XML 中所有未变化和未知子元素（含 `w:sectPr`、`w:numPr`、`w14:*` 等），
/// 仅替换 IR 中确实发生变化的对齐、缩进、间距或样式字段，并严格按 ECMA-376 XSD 子元素顺序输出。
#[allow(clippy::too_many_arguments)]
fn buildMergedPPr(
    origXml: Option<&str>,
    baseBlock: Option<&WordBlock>,
    styleId: Option<&str>,
    headingLevel: Option<u8>,
    listInfo: Option<&crate::word::ir::ListBinding>,
    align: TextAlign,
    indent: &ParagraphIndent,
    spacing: &ParagraphSpacing,
    adoptedSectPr: Option<&str>,
) -> String {
    let origPPr = origXml.and_then(extractFirstPPr);

    let (baseStyle, baseHeading, baseAlign, baseIndent, baseSpacing, baseList) = match baseBlock {
        Some(WordBlock::Paragraph {
            styleId,
            headingLevel,
            align,
            indent,
            spacing,
            listInfo,
            ..
        }) => (
            styleId.as_deref(),
            *headingLevel,
            *align,
            Some(indent),
            Some(spacing),
            listInfo.as_ref(),
        ),
        _ => (None, None, TextAlign::Left, None, None, None),
    };

    if let Some(existingPPr) = origPPr {
        let (openTag, mut children) = parseDirectPPrChildren(&existingPPr);

        if styleId != baseStyle || headingLevel != baseHeading {
            children.retain(|(name, _)| name != "pStyle");
            if let Some(sid) = resolvedParagraphStyleId(styleId, headingLevel) {
                children.push((
                    "pStyle".to_owned(),
                    format!(r#"<w:pStyle w:val="{}"/>"#, escapeXmlAttr(&sid)),
                ));
            }
        }
        if listInfo != baseList {
            children.retain(|(name, _)| name != "numPr");
            if let Some(l) = listInfo {
                children.push((
                    "numPr".to_owned(),
                    format!(
                        r#"<w:numPr><w:ilvl w:val="{}"/><w:numId w:val="{}"/></w:numPr>"#,
                        l.ilvl, l.numId
                    ),
                ));
            }
        }
        if align != baseAlign {
            children.retain(|(name, _)| name != "jc");
            children.push(("jc".to_owned(), alignTag(align)));
        }
        if baseIndent != Some(indent) {
            children.retain(|(name, _)| name != "ind");
            let tag = indentTag(indent);
            if !tag.is_empty() {
                children.push(("ind".to_owned(), tag));
            }
        }
        if baseSpacing != Some(spacing) {
            children.retain(|(name, _)| name != "spacing");
            let tag = spacingTag(spacing);
            if !tag.is_empty() {
                children.push(("spacing".to_owned(), tag));
            }
        }
        if let Some(sectPr) = adoptedSectPr
            && !children.iter().any(|(name, _)| name == "sectPr")
        {
            children.push(("sectPr".to_owned(), sectPr.to_owned()));
        }

        if children.is_empty() {
            return String::new();
        }
        children.sort_by_key(|(name, _)| pPrChildOrderRank(name));
        let mut out = String::with_capacity(existingPPr.len() + 64);
        out.push_str(&openTag);
        for (_, raw) in children {
            out.push_str(&raw);
        }
        out.push_str("</w:pPr>");
        return out;
    }

    // 新建段落构建按 ECMA-376 XSD 顺序排列的干净 <w:pPr>
    let mut inner = String::new();
    if let Some(sid) = resolvedParagraphStyleId(styleId, headingLevel) {
        inner.push_str(&format!(r#"<w:pStyle w:val="{}"/>"#, escapeXmlAttr(&sid)));
    }
    if let Some(l) = listInfo {
        inner.push_str(&format!(
            r#"<w:numPr><w:ilvl w:val="{}"/><w:numId w:val="{}"/></w:numPr>"#,
            l.ilvl, l.numId
        ));
    }
    inner.push_str(&spacingTag(spacing));
    inner.push_str(&indentTag(indent));
    if align != TextAlign::Left {
        inner.push_str(&alignTag(align));
    }
    if let Some(sectPr) = adoptedSectPr {
        inner.push_str(sectPr);
    }
    if inner.is_empty() {
        String::new()
    } else {
        format!("<w:pPr>{inner}</w:pPr>")
    }
}

fn resolvedParagraphStyleId(styleId: Option<&str>, headingLevel: Option<u8>) -> Option<String> {
    if let Some(sid) = styleId
        && !sid.is_empty()
    {
        return Some(sid.to_owned());
    }
    headingLevel.map(|lvl| format!("Heading{}", lvl.clamp(1, 6)))
}

fn alignTag(align: TextAlign) -> String {
    let val = match align {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
        TextAlign::Justify => "both",
    };
    format!(r#"<w:jc w:val="{val}"/>"#)
}

fn indentTag(indent: &ParagraphIndent) -> String {
    if indent.leftTwips == 0
        && indent.rightTwips == 0
        && indent.firstLineTwips == 0
        && indent.hangingTwips == 0
    {
        return String::new();
    }
    let mut attrs = String::new();
    if indent.leftTwips != 0 {
        attrs.push_str(&format!(r#" w:left="{}""#, indent.leftTwips));
    }
    if indent.rightTwips != 0 {
        attrs.push_str(&format!(r#" w:right="{}""#, indent.rightTwips));
    }
    if indent.firstLineTwips != 0 {
        attrs.push_str(&format!(r#" w:firstLine="{}""#, indent.firstLineTwips));
    }
    if indent.hangingTwips != 0 {
        attrs.push_str(&format!(r#" w:hanging="{}""#, indent.hangingTwips));
    }
    format!("<w:ind{attrs}/>")
}

fn spacingTag(sp: &ParagraphSpacing) -> String {
    if sp.beforeTwips.is_none()
        && sp.afterTwips.is_none()
        && sp.lineTwips.is_none()
        && sp.lineRule.is_none()
    {
        return String::new();
    }
    let mut attrs = String::new();
    if let Some(b) = sp.beforeTwips {
        attrs.push_str(&format!(r#" w:before="{b}""#));
    }
    if let Some(a) = sp.afterTwips {
        attrs.push_str(&format!(r#" w:after="{a}""#));
    }
    if let Some(l) = sp.lineTwips {
        attrs.push_str(&format!(r#" w:line="{l}""#));
    }
    if let Some(r) = sp.lineRule.as_deref() {
        attrs.push_str(&format!(r#" w:lineRule="{}""#, escapeXmlAttr(r)));
    }
    format!("<w:spacing{attrs}/>")
}

/// 从段落 XML 提取其直接子级 `<w:pPr ...>...</w:pPr>`（使用 quick-xml 深度判定，不误匹配文本框等嵌套段落内的 `<w:pPr>`）。
pub(crate) fn extractFirstPPr(paraXml: &str) -> Option<String> {
    let mut reader = Reader::from_str(paraXml);
    let mut depth = 0usize;
    let mut pPrStart: Option<usize> = None;

    loop {
        let beforePos = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                if depth == 2 {
                    let qn = e.name();
                    let full = qn.as_ref();
                    let local = full.rsplit_once(':').map_or(full, |(_, l)| l);
                    if local == "pPr" {
                        pPrStart = Some(findNextLt(paraXml.as_bytes(), beforePos));
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if depth == 1 {
                    let afterPos = reader.buffer_position() as usize;
                    let qn = e.name();
                    let full = qn.as_ref();
                    let local = full.rsplit_once(':').map_or(full, |(_, l)| l);
                    if local == "pPr" {
                        let start = findNextLt(paraXml.as_bytes(), beforePos);
                        if start <= afterPos && afterPos <= paraXml.len() {
                            return Some(paraXml[start..afterPos].to_owned());
                        }
                    }
                }
            }
            Ok(Event::End(_)) => {
                let afterPos = reader.buffer_position() as usize;
                if depth == 2
                    && let Some(start) = pPrStart.take()
                    && start <= afterPos
                    && afterPos <= paraXml.len()
                {
                    return Some(paraXml[start..afterPos].to_owned());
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

/// 从被删除段落的原始 XML 中提取 `<w:sectPr>...</w:sectPr>` 以便迁移至保留段落。
pub fn extractParaSectPrXml(paraXml: &[u8]) -> Option<String> {
    let s = std::str::from_utf8(paraXml).ok()?;
    let pPr = extractFirstPPr(s)?;
    let start = pPr.find("<w:sectPr")?;
    let end = pPr[start..].rfind("</w:sectPr>").map(|e| start + e + 11)?;
    Some(pPr[start..end].to_owned())
}

fn removeXmlTagSimple(xml: &str, fullTag: &str) -> String {
    let openPat = format!("<{fullTag}");
    let closePat = format!("</{fullTag}>");
    let mut out = String::with_capacity(xml.len());
    let mut cursor = 0usize;
    while let Some(rel) = xml[cursor..].find(&openPat) {
        let abs = cursor + rel;
        let after = abs + openPat.len();
        if !xml
            .as_bytes()
            .get(after)
            .is_some_and(|b| matches!(b, b' ' | b'>' | b'/' | b'\t'))
        {
            out.push_str(&xml[cursor..after]);
            cursor = after;
            continue;
        }
        out.push_str(&xml[cursor..abs]);
        if let Some(gtRel) = xml[abs..].find('>') {
            let gtAbs = abs + gtRel;
            if xml.as_bytes().get(gtAbs.saturating_sub(1)) == Some(&b'/') {
                cursor = gtAbs + 1;
                continue;
            }
            if let Some(closeRel) = xml[gtAbs + 1..].find(&closePat) {
                cursor = gtAbs + 1 + closeRel + closePat.len();
                continue;
            }
        }
        cursor = after;
    }
    out.push_str(&xml[cursor..]);
    out
}

pub(crate) fn serializeInline(
    inl: &WordInline,
    out: &mut String,
    docRels: &mut Relationships,
    relsDirty: &mut bool,
    assetRelIdMap: &BTreeMap<String, String>,
    nextDocPrId: &mut u64,
) {
    serializeInlineMode(inl, out, false, docRels, relsDirty, assetRelIdMap, nextDocPrId);
}

fn serializeInlineMode(
    inl: &WordInline,
    out: &mut String,
    insideDelete: bool,
    docRels: &mut Relationships,
    relsDirty: &mut bool,
    assetRelIdMap: &BTreeMap<String, String>,
    nextDocPrId: &mut u64,
) {
    match inl {
        WordInline::Run { text, style } => {
            out.push_str("<w:r>");
            let rPr = buildRPrXml(style);
            out.push_str(&rPr);
            let tag = if insideDelete { "w:delText" } else { "w:t" };
            out.push_str(&format!(
                r#"<{tag} xml:space="preserve">{}</{tag}></w:r>"#,
                escapeXmlText(text)
            ));
        }
        WordInline::Image {
            assetId,
            relId,
            widthEmu,
            heightEmu,
            alt,
            ..
        } => {
            let resolvedRid = assetRelIdMap
                .get(assetId)
                .cloned()
                .or_else(|| relId.clone());
            if let Some(rid) = resolvedRid {
                let docPrId = *nextDocPrId;
                *nextDocPrId += 1;
                let cx = (*widthEmu).max(914_400);
                let cy = (*heightEmu).max(914_400);
                let descr = escapeXmlAttr(alt);
                out.push_str(&format!(
                    r#"<w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{docPrId}" name="Picture {docPrId}" descr="{descr}"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:nvPicPr><pic:cNvPr id="{docPrId}" name="Picture {docPrId}" descr="{descr}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
                ));
            }
        }
        WordInline::Hyperlink {
            href,
            relId,
            children,
        } => {
            if let Some(anchor) = href.strip_prefix('#') {
                out.push_str(&format!(
                    r#"<w:hyperlink w:anchor="{}">"#,
                    escapeXmlAttr(anchor)
                ));
            } else {
                // 仅当原 relId 在关系表中仍指向相同的 href 时复用，否则为新目标创建/复用关系
                let validExistingRid = relId.as_ref().and_then(|rid| {
                    docRels
                        .items
                        .iter()
                        .find(|r| r.id == *rid && r.relType == hyperlinkRelType && r.target == *href)
                        .map(|r| r.id.clone())
                });
                let rid = validExistingRid.unwrap_or_else(|| {
                    if let Some(existing) = docRels
                        .items
                        .iter()
                        .find(|r| r.external && r.relType == hyperlinkRelType && r.target == *href)
                    {
                        existing.id.clone()
                    } else {
                        let newId = allocateRelId(docRels);
                        docRels.items.push(Relationship {
                            id: newId.clone(),
                            relType: hyperlinkRelType.to_owned(),
                            target: href.clone(),
                            external: true,
                        });
                        *relsDirty = true;
                        newId
                    }
                });
                out.push_str(&format!(r#"<w:hyperlink r:id="{}">"#, escapeXmlAttr(&rid)));
            }
            for child in children {
                serializeInlineMode(
                    child,
                    out,
                    insideDelete,
                    docRels,
                    relsDirty,
                    assetRelIdMap,
                    nextDocPrId,
                );
            }
            out.push_str("</w:hyperlink>");
        }
        WordInline::RevisionIns {
            revId,
            author,
            dateIso,
            children,
        } => {
            out.push_str(&format!(
                r#"<w:ins w:id="{revId}" w:author="{}" w:date="{}">"#,
                escapeXmlAttr(author),
                escapeXmlAttr(dateIso)
            ));
            for child in children {
                serializeInlineMode(child, out, false, docRels, relsDirty, assetRelIdMap, nextDocPrId);
            }
            out.push_str("</w:ins>");
        }
        WordInline::RevisionDel {
            revId,
            author,
            dateIso,
            children,
        } => {
            out.push_str(&format!(
                r#"<w:del w:id="{revId}" w:author="{}" w:date="{}">"#,
                escapeXmlAttr(author),
                escapeXmlAttr(dateIso)
            ));
            for child in children {
                serializeInlineMode(child, out, true, docRels, relsDirty, assetRelIdMap, nextDocPrId);
            }
            out.push_str("</w:del>");
        }
        WordInline::Anchor {
            kind,
            anchorId,
            edge,
            name,
        } => match (kind, edge) {
            (AnchorKind::Bookmark, AnchorEdge::Start) => {
                let bName = name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Bookmark");
                out.push_str(&format!(
                    r#"<w:bookmarkStart w:id="{anchorId}" w:name="{}"/>"#,
                    escapeXmlAttr(bName)
                ));
            }
            (AnchorKind::Bookmark, AnchorEdge::End) => {
                out.push_str(&format!(r#"<w:bookmarkEnd w:id="{anchorId}"/>"#));
            }
            (AnchorKind::CommentRange, AnchorEdge::Start) => {
                out.push_str(&format!(r#"<w:commentRangeStart w:id="{anchorId}"/>"#));
            }
            (AnchorKind::CommentRange, AnchorEdge::End) => {
                out.push_str(&format!(r#"<w:commentRangeEnd w:id="{anchorId}"/>"#));
            }
            (AnchorKind::CommentRef, _) => {
                out.push_str(&format!(
                    r#"<w:r><w:commentReference w:id="{anchorId}"/></w:r>"#
                ));
            }
            (AnchorKind::Permission, AnchorEdge::Start) => {
                out.push_str(&format!(
                    r#"<w:permStart w:id="{anchorId}" w:edGrp="everyone"/>"#
                ));
            }
            (AnchorKind::Permission, AnchorEdge::End) => {
                out.push_str(&format!(r#"<w:permEnd w:id="{anchorId}"/>"#));
            }
            _ => {}
        },
        WordInline::FootnoteRef { id } => {
            out.push_str(&format!(r#"<w:r><w:footnoteReference w:id="{id}"/></w:r>"#));
        }
        WordInline::Tab => out.push_str("<w:r><w:tab/></w:r>"),
        WordInline::LineBreak => out.push_str("<w:r><w:br/></w:r>"),
    }
}

fn buildRPrXml(style: &RunStyle) -> String {
    if style.isEmpty() {
        return String::new();
    }
    let mut inner = String::new();
    if let Some(cid) = style.charStyleId.as_deref() {
        inner.push_str(&format!(r#"<w:rStyle w:val="{}"/>"#, escapeXmlAttr(cid)));
    }
    if let Some(font) = style.fontFamily.as_deref() {
        let escaped = escapeXmlAttr(font);
        inner.push_str(&format!(
            r#"<w:rFonts w:ascii="{escaped}" w:hAnsi="{escaped}" w:eastAsia="{escaped}"/>"#
        ));
    } else if style.code == Some(true) {
        inner.push_str(
            r#"<w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:eastAsia="Consolas"/>"#,
        );
    }
    match style.bold {
        Some(true) => inner.push_str("<w:b/>"),
        Some(false) => inner.push_str(r#"<w:b w:val="0"/>"#),
        None => {}
    }
    match style.italic {
        Some(true) => inner.push_str("<w:i/>"),
        Some(false) => inner.push_str(r#"<w:i w:val="0"/>"#),
        None => {}
    }
    match style.underline {
        Some(true) => inner.push_str(r#"<w:u w:val="single"/>"#),
        Some(false) => inner.push_str(r#"<w:u w:val="none"/>"#),
        None => {}
    }
    match style.strike {
        Some(true) => inner.push_str("<w:strike/>"),
        Some(false) => inner.push_str(r#"<w:strike w:val="0"/>"#),
        None => {}
    }
    if let Some(color) = style.color.as_deref() {
        inner.push_str(&format!(r#"<w:color w:val="{}"/>"#, escapeXmlAttr(color)));
    }
    if let Some(hl) = style.highlight.as_deref() {
        inner.push_str(&format!(r#"<w:highlight w:val="{}"/>"#, escapeXmlAttr(hl)));
    }
    if let Some(sz) = style.fontSizeHalfPt {
        inner.push_str(&format!(r#"<w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/>"#));
    }
    if style.superscript == Some(true) {
        inner.push_str(r#"<w:vertAlign w:val="superscript"/>"#);
    } else if style.subscript == Some(true) {
        inner.push_str(r#"<w:vertAlign w:val="subscript"/>"#);
    }
    if inner.is_empty() {
        String::new()
    } else {
        format!("<w:rPr>{inner}</w:rPr>")
    }
}

#[allow(clippy::too_many_arguments)]
fn serializeTable(
    origXml: Option<&str>,
    hasW14Ns: bool,
    colWidthsTwips: &[u32],
    rows: &[WordTableRow],
    borders: &crate::word::ir::TableBorders,
    docRels: &mut Relationships,
    relsDirty: &mut bool,
    assetRelIdMap: &BTreeMap<String, String>,
    nextDocPrId: &mut u64,
) -> String {
    let mut out = String::from("<w:tbl>");

    // 若原表存在 <w:tblPr>...</w:tblPr>，直接保留；否则生成干净边框
    if let Some(orig) = origXml
        && let Some(start) = orig.find("<w:tblPr>")
        && let Some(end) = orig[start..].find("</w:tblPr>")
    {
        out.push_str(&orig[start..start + end + 10]);
    } else {
        let style = escapeXmlAttr(borders.style.as_deref().unwrap_or("single"));
        let sz = borders.sizeEighthPt.unwrap_or(4);
        let color = escapeXmlAttr(borders.color.as_deref().unwrap_or("D0D7DE"));
        out.push_str(&format!(
            r#"<w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblBorders><w:top w:val="{style}" w:sz="{sz}" w:space="0" w:color="{color}"/><w:left w:val="{style}" w:sz="{sz}" w:space="0" w:color="{color}"/><w:bottom w:val="{style}" w:sz="{sz}" w:space="0" w:color="{color}"/><w:right w:val="{style}" w:sz="{sz}" w:space="0" w:color="{color}"/><w:insideH w:val="{style}" w:sz="{sz}" w:space="0" w:color="{color}"/><w:insideV w:val="{style}" w:sz="{sz}" w:space="0" w:color="{color}"/></w:tblBorders></w:tblPr>"#
        ));
    }

    if !colWidthsTwips.is_empty() {
        out.push_str("<w:tblGrid>");
        for w in colWidthsTwips {
            out.push_str(&format!(r#"<w:gridCol w:w="{w}"/>"#));
        }
        out.push_str("</w:tblGrid>");
    }

    for row in rows {
        out.push_str("<w:tr>");
        if row.isHeader {
            out.push_str("<w:trPr><w:tblHeader/></w:trPr>");
        }
        for cell in &row.cells {
            serializeTableCell(
                cell,
                hasW14Ns,
                &mut out,
                docRels,
                relsDirty,
                assetRelIdMap,
                nextDocPrId,
            );
        }
        out.push_str("</w:tr>");
    }
    out.push_str("</w:tbl>");
    out
}

fn serializeTableCell(
    cell: &WordTableCell,
    hasW14Ns: bool,
    out: &mut String,
    docRels: &mut Relationships,
    relsDirty: &mut bool,
    assetRelIdMap: &BTreeMap<String, String>,
    nextDocPrId: &mut u64,
) {
    out.push_str("<w:tc><w:tcPr>");
    if let Some(w) = cell.widthTwips {
        out.push_str(&format!(r#"<w:tcW w:w="{w}" w:type="dxa"/>"#));
    }
    if cell.gridSpan > 1 {
        out.push_str(&format!(r#"<w:gridSpan w:val="{}"/>"#, cell.gridSpan));
    }
    match cell.vMerge {
        VMergeState::Restart => out.push_str(r#"<w:vMerge w:val="restart"/>"#),
        VMergeState::Continue => out.push_str("<w:vMerge/>"),
        VMergeState::None => {}
    }
    if let Some(shd) = cell.shading.as_deref() {
        out.push_str(&format!(
            r#"<w:shd w:val="clear" w:color="auto" w:fill="{}"/>"#,
            escapeXmlAttr(shd)
        ));
    }
    out.push_str("</w:tcPr>");
    if cell.blocks.is_empty() {
        out.push_str("<w:p/>");
    } else {
        for blk in &cell.blocks {
            let wb = WorkingBlock {
                block: blk.clone(),
                origin: None,
                dirty: true,
                resolvedRawXml: None,
                adoptedSectPrXml: None,
                allocatedParaIdHex: None,
            };
            out.push_str(&serializeWorkingBlock(
                &wb,
                hasW14Ns,
                docRels,
                relsDirty,
                assetRelIdMap,
                nextDocPrId,
            ));
        }
    }
    out.push_str("</w:tc>");
}

fn allocateRelId(rels: &Relationships) -> String {
    let used: BTreeSet<&str> = rels.items.iter().map(|r| r.id.as_str()).collect();
    let mut n = 1u32;
    loop {
        let candidate = format!("rId{n}");
        if !used.contains(candidate.as_str()) {
            return candidate;
        }
        n += 1;
    }
}

/// 辅助按块 ID 在 `workingBlocks` 中查找索引。
pub fn findWorkingBlockIndex(workingBlocks: &[WorkingBlock], blockId: &BlockId) -> Option<usize> {
    workingBlocks
        .iter()
        .position(|wb| wb.block.id() == blockId)
}
