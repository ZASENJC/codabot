//! 原生 DOCX / DOCM / DOTX 读取器（`docs/codaDocsWordDesign.md` §3.2–§3.6）。
//!
//! 经 `codaDocs::container::ZipPackage` 安全解包与 `validateSafeXml` 预检后：
//! - 扫描 `w:body` 顶层块字节区间（`scanChildBlockSpans`），绑定原字节区间与 `BlockId`；
//! - 级联解析 `styles.xml`、`numbering.xml`、页眉/页脚、脚注/尾注与 `settings.xml`；
//! - 重建批注线程（`comments.xml` + `commentsExtended.xml` + `commentsIds.xml` + `commentsExtensible.xml` + `people.xml`）；
//! - 识别 `PreservedOpaque`（SmartArt / OMML / OLE / Chart / 格式修订 / 表格修订 / 移动修订 / 跨段复杂域）；
//! - 拒绝嵌入 SVG / HTML 资源，禁止解析时触发任何外部网络访问。

use crate::{
    container::ZipPackage,
    error::DocError,
    ooxml::{
        opc::{ContentTypes, Relationships, relsPathForPart, resolveOpcTarget, validateSafeXml},
        xmlPatch::{BlockSpan, scanChildBlockSpans},
    },
    word::{
        ids::{BlockIdAllocator, normalizeParaId},
        ir::{
            AnchorEdge, AnchorKind, BlockId, FootnoteItem, HeaderFooterKind, HeaderFooterPart,
            ListBinding, PageSetup, ParagraphIndent, ParagraphSpacing, ParagraphStyleProps,
            PreservedReason, RevisionKind, RunStyle, TableBorders, TextAlign, VMergeState,
            WordAssetMeta, WordBlock, WordCommentEntry, WordCommentThread, WordDocumentIr,
            WordInline, WordRevisionMeta, WordTableCell, WordTableRow, blockPlainText,
        },
        styles::{StyleRegistry, applyParaPropTag, applyRunPropTag, attrVal},
    },
};
use quick_xml::{Reader, events::Event};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{Cursor, Read, Seek},
};

/// 已解析的 DOCX 包内存状态（供局部写回器与会话使用）。
#[derive(Debug, Clone)]
pub struct ParsedDocx {
    pub ir: WordDocumentIr,
    pub idAllocator: BlockIdAllocator,
    pub styles: StyleRegistry,
    pub rawDocumentXml: Vec<u8>,
    pub documentPartPath: String,
    pub bodySpans: Vec<BlockSpan>,
    /// 位于 `w:body` 直接子级但非内容块的原样 XML（如书签/批注起止/权限标记），记录其紧邻的后继 `BlockId`（`None` 表示位于 `<w:sectPr>` 之前）。
    pub bodyExtraChildren: Vec<(Option<BlockId>, Vec<u8>)>,
    /// 每个顶层块在初始 `rawDocumentXml` 中的来源记录（用于字节区间局部替换与三方合并）。
    pub blockOrigins: Vec<Option<BlockOrigin>>,
    /// 正文 `document.xml` 关系表。
    pub docRels: Relationships,
    /// 包根 `[Content_Types].xml`。
    pub contentTypes: ContentTypes,
    /// 已载入的嵌入式媒体（`assetId` → `(partPath, mimeType, bytes)`，已过滤 SVG / HTML）。
    pub mediaByAssetId: BTreeMap<String, (String, String, Vec<u8>)>,
    /// 包内原始是否包含扩展批注线程部件。
    pub hasCommentsExtended: bool,
    pub hasCommentsIds: bool,
    pub hasCommentsExtensible: bool,
    pub hasPeopleXml: bool,
    pub isMacroEnabled: bool,
    pub isTemplate: bool,
}

#[derive(Debug, Clone)]
pub struct BlockOrigin {
    pub span: BlockSpan,
    pub rawXml: Vec<u8>,
    pub baselineBlock: WordBlock,
    pub paraIdHex: Option<String>,
}

/// 读取 `.docx` / `.docm` / `.dotx` 字节流为完整的 `ParsedDocx`。
pub fn parseDocxBytes(bytes: &[u8]) -> Result<ParsedDocx, DocError> {
    let mut pkg = ZipPackage::open(Cursor::new(bytes))?;
    parseDocxPackage(&mut pkg)
}

/// 从已通过安全预检的 `ZipPackage` 解析 Word 文档。
pub fn parseDocxPackage<R: Read + Seek>(pkg: &mut ZipPackage<R>) -> Result<ParsedDocx, DocError> {
    let ctBytes = pkg
        .readEntry("[Content_Types].xml")?
        .ok_or_else(|| DocError::new(400, "MALFORMED", "OOXML 归档缺少 [Content_Types].xml"))?;
    let contentTypes = ContentTypes::parse(&ctBytes)?;

    let rootRels = match pkg.readEntry("_rels/.rels")? {
        Some(b) => Relationships::parse(&b)?,
        None => Relationships::default(),
    };

    let documentPartPath = rootRels
        .items
        .iter()
        .find(|r| {
            !r.external
                && (r.relType.ends_with("/officeDocument")
                    || r.relType.contains("officeDocument"))
        })
        .and_then(|r| resolveOpcTarget("", &r.target).ok())
        .unwrap_or_else(|| "word/document.xml".to_owned());

    let rawDocumentXml = pkg
        .readEntry(&documentPartPath)?
        .ok_or_else(|| DocError::new(400, "MALFORMED", "Word 归档缺少正文 word/document.xml"))?;
    validateSafeXml(&rawDocumentXml)?;

    let docRelsPath = relsPathForPart(&documentPartPath);
    let docRels = match pkg.readEntry(&docRelsPath)? {
        Some(b) => Relationships::parse(&b)?,
        None => Relationships::default(),
    };

    // 检测宏 / 模板状态
    let ctXmlStr = String::from_utf8_lossy(&contentTypes.toXmlBytes()).into_owned();
    let isMacroEnabled = pkg.entryInfo("word/vbaProject.bin").is_some()
        || ctXmlStr.contains("macroEnabled");
    let isTemplate = ctXmlStr.contains("wordprocessingml.template");

    // 样式与编号
    let mut styles = StyleRegistry::default();
    if let Some(stylesBytes) = findRelPart(pkg, &documentPartPath, &docRels, "/styles", Some("word/styles.xml"))? {
        styles.parseStylesXml(&stylesBytes)?;
    }
    if let Some(numBytes) = findRelPart(pkg, &documentPartPath, &docRels, "/numbering", Some("word/numbering.xml"))? {
        styles.parseNumberingXml(&numBytes)?;
    }

    // 修订模式设置
    let trackChangesEnabled = findRelPart(pkg, &documentPartPath, &docRels, "/settings", Some("word/settings.xml"))?
        .map(|b| parseTrackRevisionsSetting(&b))
        .transpose()?
        .unwrap_or(false);

    // 媒体与超链接关系映射（严格拒绝 SVG / HTML 与外部图片自动抓取）
    let mut relHyperlinks: HashMap<String, String> = HashMap::new();
    let mut relMediaMap: HashMap<String, (String, String, String)> = HashMap::new();
    let mut mediaByAssetId: BTreeMap<String, (String, String, Vec<u8>)> = BTreeMap::new();
    let mut assets: Vec<WordAssetMeta> = Vec::new();
    let mut seenAssetIds: HashSet<String> = HashSet::new();

    for rel in &docRels.items {
        if rel.relType.ends_with("/hyperlink") {
            relHyperlinks.insert(rel.id.clone(), rel.target.clone());
            continue;
        }
        if rel.relType.ends_with("/image") {
            // 外链图片绝不出网下载，跳过二进制载入但保留占位信息
            if rel.external {
                continue;
            }
            let Ok(resolvedPath) = resolveOpcTarget(&documentPartPath, &rel.target) else {
                continue;
            };
            let Some(mime) = safeImageMimeForPath(&resolvedPath) else {
                // 明确拒绝 SVG / HTML / 未知危险媒体
                continue;
            };
            if let Ok(Some(data)) = pkg.readEntry(&resolvedPath) {
                if !verifyImageMagic(&data, mime) {
                    continue;
                }
                let assetId = makeAssetId(&resolvedPath);
                relMediaMap.insert(
                    rel.id.clone(),
                    (assetId.clone(), resolvedPath.clone(), mime.to_owned()),
                );
                if seenAssetIds.insert(assetId.clone()) {
                    assets.push(WordAssetMeta {
                        assetId: assetId.clone(),
                        partPath: resolvedPath.clone(),
                        mimeType: mime.to_owned(),
                        byteSize: data.len(),
                    });
                    mediaByAssetId.insert(assetId, (resolvedPath, mime.to_owned(), data));
                }
            }
        }
    }

    // 扫描 w:body 顶层块字节区间（含 w:p、w:tbl、w:sdt、w:altChunk 等；不含 w:sectPr）
    let allChildSpans = scanChildBlockSpans(&rawDocumentXml, "body", &[])?;
    let mut bodySpans = Vec::new();
    // 记录 body 直接子级的非内容标记（如 bookmarkStart/End、commentRangeStart/End、permStart/End）及其所属的后继块序号
    let mut rawBodyExtras: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut pageSetup = PageSetup::default();

    for span in allChildSpans {
        let local = span
            .tagName
            .rsplit_once(':')
            .map_or(span.tagName.as_str(), |(_, l)| l);
        if local == "sectPr" {
            let slice = &rawDocumentXml[span.byteStart..span.byteEnd];
            if let Ok(parsed) = parsePageSetupFromSectPr(slice) {
                pageSetup = parsed;
            }
            continue;
        }
        if matches!(local, "p" | "tbl" | "sdt" | "altChunk" | "customXml") {
            bodySpans.push(span);
        } else {
            rawBodyExtras.push((
                bodySpans.len(),
                rawDocumentXml[span.byteStart..span.byteEnd].to_vec(),
            ));
        }
    }

    // 预扫描各顶层块的 w14:paraId 与跨段复杂域（w:fldChar begin/end）深度
    let mut rawParaIds: Vec<Option<String>> = Vec::with_capacity(bodySpans.len());
    for span in &bodySpans {
        let slice = &rawDocumentXml[span.byteStart..span.byteEnd];
        rawParaIds.push(extractRootParaId(slice));
    }
    let (idAllocator, assignedIds) = BlockIdAllocator::assignTopLevel(&rawParaIds);
    let bodyExtraChildren: Vec<(Option<BlockId>, Vec<u8>)> = rawBodyExtras
        .into_iter()
        .map(|(afterBlockIdx, bytes)| (assignedIds.get(afterBlockIdx).cloned(), bytes))
        .collect();

    // 扫描跨段复杂域（跨越 ≥2 个顶层块的 fldChar begin..end 整组标记为 FieldSpan）
    let multiParaFieldIndices = detectMultiParaFieldBlocks(&rawDocumentXml, &bodySpans);

    let parseCtx = BlockParseCtx {
        styles: &styles,
        relHyperlinks: &relHyperlinks,
        relMediaMap: &relMediaMap,
    };

    let mut blocks = Vec::with_capacity(bodySpans.len());
    let mut blockOrigins = Vec::with_capacity(bodySpans.len());
    let mut revisions: Vec<WordRevisionMeta> = Vec::new();
    let mut roundtripBlockers: Vec<String> = Vec::new();
    let mut commentBlockIndex: HashMap<u64, BlockId> = HashMap::new();

    for (idx, span) in bodySpans.iter().enumerate() {
        let blockId = assignedIds[idx].clone();
        let slice = &rawDocumentXml[span.byteStart..span.byteEnd];
        let parsedBlock = if multiParaFieldIndices.contains(&idx) {
            let fallback = extractFallbackPlainText(slice);
            pushUniqueString(
                &mut roundtripBlockers,
                PreservedReason::FieldSpan.labelZh().to_owned(),
            );
            WordBlock::PreservedOpaque {
                id: blockId.clone(),
                reason: PreservedReason::FieldSpan,
                fallbackText: if fallback.is_empty() {
                    None
                } else {
                    Some(fallback)
                },
                revisionIds: Vec::new(),
            }
        } else {
            parseSingleTopLevelBlock(
                slice,
                &span.tagName,
                blockId.clone(),
                &parseCtx,
                &mut revisions,
                &mut roundtripBlockers,
                &mut commentBlockIndex,
            )?
        };

        blockOrigins.push(Some(BlockOrigin {
            span: span.clone(),
            rawXml: slice.to_vec(),
            baselineBlock: parsedBlock.clone(),
            paraIdHex: rawParaIds[idx].as_deref().map(normalizeParaId).filter(|s| !s.is_empty()),
        }));
        blocks.push(parsedBlock);
    }

    // 页眉、页脚与脚注/尾注
    let headers = parseHeadersOrFooters(pkg, &documentPartPath, &docRels, true, &parseCtx)?;
    let footers = parseHeadersOrFooters(pkg, &documentPartPath, &docRels, false, &parseCtx)?;
    let mut footnotes = parseFootnotesPart(pkg, &documentPartPath, &docRels, false)?;
    footnotes.extend(parseFootnotesPart(pkg, &documentPartPath, &docRels, true)?);

    // 批注线程（comments.xml + commentsExtended + commentsIds + commentsExtensible + people）
    let hasCommentsExtended = pkg.entryInfo("word/commentsExtended.xml").is_some();
    let hasCommentsIds = pkg.entryInfo("word/commentsIds.xml").is_some();
    let hasCommentsExtensible = pkg.entryInfo("word/commentsExtensible.xml").is_some();
    let hasPeopleXml = pkg.entryInfo("word/people.xml").is_some();
    let comments = parseCommentThreads(pkg, &commentBlockIndex)?;

    let ir = WordDocumentIr {
        pageSetup,
        styles: styles.styles.clone(),
        numbering: styles.numbering.clone(),
        headers,
        footers,
        footnotes,
        blocks,
        comments,
        revisions,
        assets,
        trackChangesEnabled,
        roundtripBlockers,
        docDefaultsRun: styles.docDefaultsRun.clone(),
        docDefaultsPara: styles.docDefaultsPara.clone(),
    };

    Ok(ParsedDocx {
        ir,
        idAllocator,
        styles,
        rawDocumentXml,
        documentPartPath,
        bodySpans,
        bodyExtraChildren,
        blockOrigins,
        docRels,
        contentTypes,
        mediaByAssetId,
        hasCommentsExtended,
        hasCommentsIds,
        hasCommentsExtensible,
        hasPeopleXml,
        isMacroEnabled,
        isTemplate,
    })
}

/// 导出只读无损阻塞项摘要（供 Science 沿用 `409 LOSSY_ROUNDTRIP_BLOCKED` 策略或 Work 提示）。
pub fn inspectDocxOpaqueReasons(bytes: &[u8]) -> Result<Vec<String>, DocError> {
    let parsed = parseDocxBytes(bytes)?;
    Ok(parsed.ir.roundtripBlockers)
}

struct BlockParseCtx<'a> {
    styles: &'a StyleRegistry,
    relHyperlinks: &'a HashMap<String, String>,
    relMediaMap: &'a HashMap<String, (String, String, String)>,
}

fn findRelPart<R: Read + Seek>(
    pkg: &mut ZipPackage<R>,
    sourcePart: &str,
    rels: &Relationships,
    relSuffix: &str,
    fallbackPath: Option<&str>,
) -> Result<Option<Vec<u8>>, DocError> {
    if let Some(rel) = rels
        .items
        .iter()
        .find(|r| !r.external && r.relType.ends_with(relSuffix))
        && let Ok(path) = resolveOpcTarget(sourcePart, &rel.target)
        && let Some(data) = pkg.readEntry(&path)?
    {
        return Ok(Some(data));
    }
    if let Some(fb) = fallbackPath {
        return pkg.readEntry(fb);
    }
    Ok(None)
}

fn parseTrackRevisionsSetting(bytes: &[u8]) -> Result<bool, DocError> {
    validateSafeXml(bytes)?;
    let xml = std::str::from_utf8(bytes).unwrap_or("");
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                if e.local_name().as_ref() == "trackRevisions" {
                    let enabled = attrVal(e, "val")
                        .map(|v| !matches!(v.to_ascii_lowercase().as_str(), "0" | "false" | "off"))
                        .unwrap_or(true);
                    return Ok(enabled);
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return Ok(false),
        }
    }
    Ok(false)
}

fn parsePageSetupFromSectPr(slice: &[u8]) -> Result<PageSetup, DocError> {
    let xml = std::str::from_utf8(slice).unwrap_or("");
    let mut setup = PageSetup::default();
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => match e.local_name().as_ref() {
                "pgSz" => {
                    if let Some(w) = attrVal(e, "w").and_then(|v| v.parse::<u32>().ok()) {
                        setup.widthTwips = w;
                    }
                    if let Some(h) = attrVal(e, "h").and_then(|v| v.parse::<u32>().ok()) {
                        setup.heightTwips = h;
                    }
                    if let Some(orient) = attrVal(e, "orient") {
                        setup.landscape = orient.eq_ignore_ascii_case("landscape");
                    }
                }
                "pgMar" => {
                    if let Some(v) = attrVal(e, "top").and_then(|s| s.parse::<u32>().ok()) {
                        setup.marginTopTwips = v;
                    }
                    if let Some(v) = attrVal(e, "bottom").and_then(|s| s.parse::<u32>().ok()) {
                        setup.marginBottomTwips = v;
                    }
                    if let Some(v) = attrVal(e, "left").and_then(|s| s.parse::<u32>().ok()) {
                        setup.marginLeftTwips = v;
                    }
                    if let Some(v) = attrVal(e, "right").and_then(|s| s.parse::<u32>().ok()) {
                        setup.marginRightTwips = v;
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    Ok(setup)
}

fn extractRootParaId(slice: &[u8]) -> Option<String> {
    let xml = std::str::from_utf8(slice).ok()?;
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                if e.local_name().as_ref() == "p" {
                    return attrVal(e, "paraId");
                }
                return None;
            }
            Ok(Event::Eof) => return None,
            Ok(_) => {}
            Err(_) => return None,
        }
    }
}

/// 扫描顶层块序列中跨越 ≥2 个块的复杂域（`w:fldChar begin .. end`），返回需整组保护的块索引集合。
fn detectMultiParaFieldBlocks(rawXml: &[u8], spans: &[BlockSpan]) -> HashSet<usize> {
    let mut protected = HashSet::new();
    let mut openDepth = 0usize;
    let mut activeGroup: Vec<usize> = Vec::new();

    for (idx, span) in spans.iter().enumerate() {
        let slice = &rawXml[span.byteStart..span.byteEnd];
        let xml = std::str::from_utf8(slice).unwrap_or("");
        let mut reader = Reader::from_str(xml);
        let startedWithOpen = openDepth > 0;
        let mut touchedField = startedWithOpen;

        loop {
            match reader.read_event() {
                Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                    if e.local_name().as_ref() == "fldChar" {
                        match attrVal(e, "fldCharType").as_deref() {
                            Some("begin") => {
                                openDepth += 1;
                                touchedField = true;
                            }
                            Some("end") => {
                                touchedField = true;
                                openDepth = openDepth.saturating_sub(1);
                            }
                            _ => {}
                        }
                    }
                }
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(_) => break,
            }
        }

        if touchedField {
            activeGroup.push(idx);
            if openDepth == 0 {
                if activeGroup.len() > 1 {
                    for member in &activeGroup {
                        protected.insert(*member);
                    }
                }
                activeGroup.clear();
            }
        }
    }
    if activeGroup.len() > 1 {
        for member in activeGroup {
            protected.insert(member);
        }
    }
    protected
}

/// 识别块内不可直接安全编辑的特性，按 `CDW-D5` 返回对应的 `PreservedReason` 与关联修订 ID。
fn detectOpaqueReason(
    slice: &[u8],
    isTable: bool,
    blockId: &BlockId,
    revisionsOut: &mut Vec<WordRevisionMeta>,
) -> Option<(PreservedReason, Vec<u64>)> {
    let xml = std::str::from_utf8(slice).unwrap_or("");
    let mut reader = Reader::from_str(xml);
    let mut reason: Option<PreservedReason> = None;
    let mut revIds: Vec<u64> = Vec::new();
    let mut inTrPr = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    "trPr" => inTrPr = true,
                    "oMath" | "oMathPara" => {
                        reason.get_or_insert(PreservedReason::Omml);
                    }
                    "relIds" => {
                        // DrawingML SmartArt 特征元素（dgm:relIds）
                        if e.name().as_ref().starts_with("dgm:") {
                            reason.get_or_insert(PreservedReason::SmartArt);
                        }
                    }
                    "chart" => {
                        reason.get_or_insert(PreservedReason::Chart);
                    }
                    "OLEObject" | "object" => {
                        reason.get_or_insert(PreservedReason::OleObject);
                    }
                    "rPrChange" | "pPrChange" | "sectPrChange" => {
                        let revId = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                        let author = attrVal(e, "author").unwrap_or_default();
                        let dateIso = attrVal(e, "date").unwrap_or_default();
                        revIds.push(revId);
                        revisionsOut.push(WordRevisionMeta {
                            revId,
                            kind: RevisionKind::Format,
                            author,
                            dateIso,
                            blockId: blockId.clone(),
                            summary: "格式修订".to_owned(),
                        });
                        reason.get_or_insert(PreservedReason::FormattingRevision);
                    }
                    "tblPrChange" | "tcPrChange" | "tblGridChange" | "trPrChange"
                    | "cellIns" | "cellDel" | "cellMerge" => {
                        let revId = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                        let author = attrVal(e, "author").unwrap_or_default();
                        let dateIso = attrVal(e, "date").unwrap_or_default();
                        revIds.push(revId);
                        revisionsOut.push(WordRevisionMeta {
                            revId,
                            kind: RevisionKind::Table,
                            author,
                            dateIso,
                            blockId: blockId.clone(),
                            summary: "表格修订".to_owned(),
                        });
                        reason.get_or_insert(PreservedReason::TableRevision);
                    }
                    "ins" | "del" if isTable && inTrPr => {
                        let revId = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                        let author = attrVal(e, "author").unwrap_or_default();
                        let dateIso = attrVal(e, "date").unwrap_or_default();
                        revIds.push(revId);
                        revisionsOut.push(WordRevisionMeta {
                            revId,
                            kind: RevisionKind::Table,
                            author,
                            dateIso,
                            blockId: blockId.clone(),
                            summary: if local.as_ref() == "ins" {
                                "表格行插入修订".to_owned()
                            } else {
                                "表格行删除修订".to_owned()
                            },
                        });
                        reason.get_or_insert(PreservedReason::TableRevision);
                    }
                    "moveFrom" | "moveTo" => {
                        let revId = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                        let author = attrVal(e, "author").unwrap_or_default();
                        let dateIso = attrVal(e, "date").unwrap_or_default();
                        revIds.push(revId);
                        revisionsOut.push(WordRevisionMeta {
                            revId,
                            kind: RevisionKind::Move,
                            author,
                            dateIso,
                            blockId: blockId.clone(),
                            summary: "移动修订".to_owned(),
                        });
                        reason.get_or_insert(PreservedReason::MoveRevision);
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    "relIds" if e.name().as_ref().starts_with("dgm:") => {
                        reason.get_or_insert(PreservedReason::SmartArt);
                    }
                    "chart" => {
                        reason.get_or_insert(PreservedReason::Chart);
                    }
                    "OLEObject" => {
                        reason.get_or_insert(PreservedReason::OleObject);
                    }
                    "ins" | "del" if isTable && inTrPr => {
                        let revId = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                        let author = attrVal(e, "author").unwrap_or_default();
                        let dateIso = attrVal(e, "date").unwrap_or_default();
                        revIds.push(revId);
                        revisionsOut.push(WordRevisionMeta {
                            revId,
                            kind: RevisionKind::Table,
                            author,
                            dateIso,
                            blockId: blockId.clone(),
                            summary: "表格行修订".to_owned(),
                        });
                        reason.get_or_insert(PreservedReason::TableRevision);
                    }
                    "cellIns" | "cellDel" | "cellMerge" => {
                        let revId = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                        revIds.push(revId);
                        reason.get_or_insert(PreservedReason::TableRevision);
                    }
                    _ => {}
                }
            }
            Ok(Event::End(ref e)) => {
                if e.local_name().as_ref() == "trPr" {
                    inTrPr = false;
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    reason.map(|r| (r, revIds))
}

fn parseSingleTopLevelBlock(
    slice: &[u8],
    tagName: &str,
    blockId: BlockId,
    ctx: &BlockParseCtx<'_>,
    revisions: &mut Vec<WordRevisionMeta>,
    roundtripBlockers: &mut Vec<String>,
    commentBlockIndex: &mut HashMap<u64, BlockId>,
) -> Result<WordBlock, DocError> {
    let local = tagName.rsplit_once(':').map_or(tagName, |(_, l)| l);
    if matches!(local, "altChunk" | "customXml") {
        let fallback = extractFallbackPlainText(slice);
        pushUniqueString(
            roundtripBlockers,
            PreservedReason::OleObject.labelZh().to_owned(),
        );
        return Ok(WordBlock::PreservedOpaque {
            id: blockId,
            reason: PreservedReason::OleObject,
            fallbackText: if fallback.is_empty() {
                None
            } else {
                Some(fallback)
            },
            revisionIds: Vec::new(),
        });
    }

    let isTable = local == "tbl";
    if let Some((reason, revIds)) = detectOpaqueReason(slice, isTable, &blockId, revisions) {
        let fallback = extractFallbackPlainText(slice);
        pushUniqueString(roundtripBlockers, reason.labelZh().to_owned());
        return Ok(WordBlock::PreservedOpaque {
            id: blockId,
            reason,
            fallbackText: if fallback.is_empty() {
                None
            } else {
                Some(fallback)
            },
            revisionIds: revIds,
        });
    }

    match local {
        "p" => parseParagraphSlice(slice, blockId, ctx, revisions, commentBlockIndex),
        "tbl" => parseTableSlice(slice, blockId, ctx, revisions, commentBlockIndex),
        "sdt" => parseContentControlSlice(slice, blockId, ctx, revisions, roundtripBlockers, commentBlockIndex),
        _ => {
            let fallback = extractFallbackPlainText(slice);
            Ok(WordBlock::PreservedOpaque {
                id: blockId,
                reason: PreservedReason::OleObject,
                fallbackText: if fallback.is_empty() { None } else { Some(fallback) },
                revisionIds: Vec::new(),
            })
        }
    }
}

fn parseParagraphSlice(
    slice: &[u8],
    blockId: BlockId,
    ctx: &BlockParseCtx<'_>,
    revisions: &mut Vec<WordRevisionMeta>,
    commentBlockIndex: &mut HashMap<u64, BlockId>,
) -> Result<WordBlock, DocError> {
    let xml = std::str::from_utf8(slice)
        .map_err(|_| DocError::new(400, "MALFORMED", "段落 XML 不是有效 UTF-8"))?;
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut styleId: Option<String> = None;
    let mut directParaProps = ParagraphStyleProps::default();
    let mut numId: Option<u32> = None;
    let mut ilvl: u8 = 0;
    let mut sectionBreak = false;
    let mut isPurePageBreak = false;
    let mut hasAnyNonBreakContent = false;

    let mut inPPr = false;
    let mut inNumPr = false;
    let mut inRun = false;
    let mut inRPr = false;
    let mut inText = false;
    let mut inDelText = false;
    let mut inDrawing = false;

    let mut curRunStyle = RunStyle::default();
    let mut curText = String::new();
    let mut curDrawingWidthEmu: u64 = 0;
    let mut curDrawingHeightEmu: u64 = 0;
    let mut curDrawingAlt = String::new();
    let mut curDrawingRelId: Option<String> = None;

    enum InlineContainer {
        Root(Vec<WordInline>),
        Hyperlink {
            href: String,
            relId: Option<String>,
            children: Vec<WordInline>,
        },
        RevisionIns {
            revId: u64,
            author: String,
            dateIso: String,
            children: Vec<WordInline>,
        },
        RevisionDel {
            revId: u64,
            author: String,
            dateIso: String,
            children: Vec<WordInline>,
        },
    }

    impl InlineContainer {
        fn push(&mut self, item: WordInline) {
            match self {
                Self::Root(v)
                | Self::Hyperlink { children: v, .. }
                | Self::RevisionIns { children: v, .. }
                | Self::RevisionDel { children: v, .. } => v.push(item),
            }
        }
    }

    let mut containers = vec![InlineContainer::Root(Vec::new())];

    let flushRunText = |curText: &mut String,
                        curRunStyle: &RunStyle,
                        styleId: &Option<String>,
                        containers: &mut [InlineContainer]| {
        if curText.is_empty() {
            return;
        }
        let text = std::mem::take(curText);
        let resolved = ctx.styles.resolveRunStyle(styleId.as_deref(), curRunStyle);
        if let Some(top) = containers.last_mut() {
            top.push(WordInline::Run {
                text,
                style: resolved,
            });
        }
    };

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    "pPr" if !inRun => inPPr = true,
                    "numPr" if inPPr => inNumPr = true,
                    "sectPr" if inPPr => sectionBreak = true,
                    "pStyle" if inPPr => styleId = attrVal(e, "val"),
                    "ilvl" if inNumPr => {
                        if let Some(v) = attrVal(e, "val").and_then(|s| s.parse::<u8>().ok()) {
                            ilvl = v;
                        }
                    }
                    "numId" if inNumPr => {
                        numId = attrVal(e, "val").and_then(|s| s.parse::<u32>().ok());
                    }
                    _ if inPPr && !inNumPr => {
                        applyParaPropTag(local.as_ref(), e, &mut directParaProps);
                    }
                    "hyperlink" => {
                        let relId = attrVal(e, "id");
                        let anchor = attrVal(e, "anchor");
                        let href = relId
                            .as_deref()
                            .and_then(|rid| ctx.relHyperlinks.get(rid).cloned())
                            .or_else(|| anchor.map(|a| format!("#{a}")))
                            .unwrap_or_default();
                        containers.push(InlineContainer::Hyperlink {
                            href,
                            relId,
                            children: Vec::new(),
                        });
                    }
                    "ins" if !inPPr => {
                        let revId = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                        let author = attrVal(e, "author").unwrap_or_default();
                        let dateIso = attrVal(e, "date").unwrap_or_default();
                        containers.push(InlineContainer::RevisionIns {
                            revId,
                            author,
                            dateIso,
                            children: Vec::new(),
                        });
                    }
                    "del" if !inPPr => {
                        let revId = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                        let author = attrVal(e, "author").unwrap_or_default();
                        let dateIso = attrVal(e, "date").unwrap_or_default();
                        containers.push(InlineContainer::RevisionDel {
                            revId,
                            author,
                            dateIso,
                            children: Vec::new(),
                        });
                    }
                    "r" if !inPPr => {
                        inRun = true;
                        curRunStyle = RunStyle::default();
                        curText.clear();
                    }
                    "rPr" if inRun => inRPr = true,
                    _ if inRPr => {
                        applyRunPropTag(local.as_ref(), e, &mut curRunStyle);
                    }
                    "t" if inRun => inText = true,
                    "delText" if inRun => inDelText = true,
                    "drawing" if inRun => {
                        inDrawing = true;
                        curDrawingWidthEmu = 0;
                        curDrawingHeightEmu = 0;
                        curDrawingAlt.clear();
                        curDrawingRelId = None;
                    }
                    "extent" if inDrawing => {
                        if let Some(cx) = attrVal(e, "cx").and_then(|s| s.parse::<u64>().ok()) {
                            curDrawingWidthEmu = cx;
                        }
                        if let Some(cy) = attrVal(e, "cy").and_then(|s| s.parse::<u64>().ok()) {
                            curDrawingHeightEmu = cy;
                        }
                    }
                    "docPr" if inDrawing => {
                        curDrawingAlt = attrVal(e, "descr")
                            .or_else(|| attrVal(e, "name"))
                            .unwrap_or_default();
                    }
                    "blip" if inDrawing => {
                        curDrawingRelId = attrVal(e, "embed");
                    }
                    "bookmarkStart" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::Bookmark,
                                anchorId: id,
                                edge: AnchorEdge::Start,
                                name: attrVal(e, "name"),
                            });
                        }
                    }
                    "bookmarkEnd" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::Bookmark,
                                anchorId: id,
                                edge: AnchorEdge::End,
                                name: None,
                            });
                        }
                    }
                    "commentRangeStart" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            commentBlockIndex.entry(id).or_insert_with(|| blockId.clone());
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::CommentRange,
                                anchorId: id,
                                edge: AnchorEdge::Start,
                                name: None,
                            });
                        }
                    }
                    "commentRangeEnd" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::CommentRange,
                                anchorId: id,
                                edge: AnchorEdge::End,
                                name: None,
                            });
                        }
                    }
                    "commentReference" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            commentBlockIndex.entry(id).or_insert_with(|| blockId.clone());
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::CommentRef,
                                anchorId: id,
                                edge: AnchorEdge::Point,
                                name: None,
                            });
                        }
                    }
                    "permStart" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::Permission,
                                anchorId: id,
                                edge: AnchorEdge::Start,
                                name: None,
                            });
                        }
                    }
                    "permEnd" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::Permission,
                                anchorId: id,
                                edge: AnchorEdge::End,
                                name: None,
                            });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    "sectPr" if inPPr => sectionBreak = true,
                    "pStyle" if inPPr => styleId = attrVal(e, "val"),
                    "ilvl" if inNumPr => {
                        if let Some(v) = attrVal(e, "val").and_then(|s| s.parse::<u8>().ok()) {
                            ilvl = v;
                        }
                    }
                    "numId" if inNumPr => {
                        numId = attrVal(e, "val").and_then(|s| s.parse::<u32>().ok());
                    }
                    _ if inPPr && !inNumPr => {
                        applyParaPropTag(local.as_ref(), e, &mut directParaProps);
                    }
                    _ if inRPr => {
                        applyRunPropTag(local.as_ref(), e, &mut curRunStyle);
                    }
                    "br" if inRun => {
                        if attrVal(e, "type").as_deref() == Some("page") {
                            isPurePageBreak = true;
                        } else {
                            flushRunText(&mut curText, &curRunStyle, &styleId, &mut containers);
                            containers.last_mut().unwrap().push(WordInline::LineBreak);
                            hasAnyNonBreakContent = true;
                        }
                    }
                    "cr" if inRun => {
                        flushRunText(&mut curText, &curRunStyle, &styleId, &mut containers);
                        containers.last_mut().unwrap().push(WordInline::LineBreak);
                        hasAnyNonBreakContent = true;
                    }
                    "tab" if inRun => {
                        flushRunText(&mut curText, &curRunStyle, &styleId, &mut containers);
                        containers.last_mut().unwrap().push(WordInline::Tab);
                        hasAnyNonBreakContent = true;
                    }
                    "extent" if inDrawing => {
                        if let Some(cx) = attrVal(e, "cx").and_then(|s| s.parse::<u64>().ok()) {
                            curDrawingWidthEmu = cx;
                        }
                        if let Some(cy) = attrVal(e, "cy").and_then(|s| s.parse::<u64>().ok()) {
                            curDrawingHeightEmu = cy;
                        }
                    }
                    "docPr" if inDrawing => {
                        curDrawingAlt = attrVal(e, "descr")
                            .or_else(|| attrVal(e, "name"))
                            .unwrap_or_default();
                    }
                    "blip" if inDrawing => {
                        curDrawingRelId = attrVal(e, "embed");
                    }
                    "bookmarkStart" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::Bookmark,
                                anchorId: id,
                                edge: AnchorEdge::Start,
                                name: attrVal(e, "name"),
                            });
                        }
                    }
                    "bookmarkEnd" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::Bookmark,
                                anchorId: id,
                                edge: AnchorEdge::End,
                                name: None,
                            });
                        }
                    }
                    "commentRangeStart" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            commentBlockIndex.entry(id).or_insert_with(|| blockId.clone());
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::CommentRange,
                                anchorId: id,
                                edge: AnchorEdge::Start,
                                name: None,
                            });
                        }
                    }
                    "commentRangeEnd" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::CommentRange,
                                anchorId: id,
                                edge: AnchorEdge::End,
                                name: None,
                            });
                        }
                    }
                    "commentReference" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            commentBlockIndex.entry(id).or_insert_with(|| blockId.clone());
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::CommentRef,
                                anchorId: id,
                                edge: AnchorEdge::Point,
                                name: None,
                            });
                        }
                    }
                    "permStart" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::Permission,
                                anchorId: id,
                                edge: AnchorEdge::Start,
                                name: None,
                            });
                        }
                    }
                    "permEnd" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            containers.last_mut().unwrap().push(WordInline::Anchor {
                                kind: AnchorKind::Permission,
                                anchorId: id,
                                edge: AnchorEdge::End,
                                name: None,
                            });
                        }
                    }
                    "footnoteReference" | "endnoteReference" => {
                        if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()) {
                            containers
                                .last_mut()
                                .unwrap()
                                .push(WordInline::FootnoteRef { id });
                            hasAnyNonBreakContent = true;
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(ref t)) if inText || inDelText => {
                let decoded = t.xml10_content();
                curText.push_str(&decoded);
                if !decoded.is_empty() {
                    hasAnyNonBreakContent = true;
                }
            }
            Ok(Event::GeneralRef(ref r)) if inText || inDelText => {
                if let Some(ch) = decodeGeneralEntity(r) {
                    curText.push_str(&ch);
                    hasAnyNonBreakContent = true;
                }
            }
            Ok(Event::End(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    "pPr" if !inRun => inPPr = false,
                    "numPr" => inNumPr = false,
                    "rPr" => inRPr = false,
                    "t" => inText = false,
                    "delText" => inDelText = false,
                    "drawing" => {
                        inDrawing = false;
                        if let Some(rid) = curDrawingRelId.take()
                            && let Some((assetId, target, _)) = ctx.relMediaMap.get(&rid)
                        {
                            flushRunText(&mut curText, &curRunStyle, &styleId, &mut containers);
                            containers.last_mut().unwrap().push(WordInline::Image {
                                assetId: assetId.clone(),
                                relId: Some(rid),
                                target: Some(target.clone()),
                                widthEmu: curDrawingWidthEmu.max(914_400),
                                heightEmu: curDrawingHeightEmu.max(914_400),
                                alt: std::mem::take(&mut curDrawingAlt),
                            });
                            hasAnyNonBreakContent = true;
                        }
                    }
                    "r" => {
                        flushRunText(&mut curText, &curRunStyle, &styleId, &mut containers);
                        inRun = false;
                    }
                    "hyperlink" => {
                        if containers.len() > 1
                            && let Some(InlineContainer::Hyperlink {
                                href,
                                relId,
                                children,
                            }) = containers.pop()
                        {
                            containers.last_mut().unwrap().push(WordInline::Hyperlink {
                                href,
                                relId,
                                children,
                            });
                        }
                    }
                    "ins" if !inPPr => {
                        if containers.len() > 1
                            && let Some(InlineContainer::RevisionIns {
                                revId,
                                author,
                                dateIso,
                                children,
                            }) = containers.pop()
                        {
                            let summary = crate::word::ir::inlinesPlainText(&children, true);
                            revisions.push(WordRevisionMeta {
                                revId,
                                kind: RevisionKind::Insert,
                                author: author.clone(),
                                dateIso: dateIso.clone(),
                                blockId: blockId.clone(),
                                summary,
                            });
                            containers.last_mut().unwrap().push(WordInline::RevisionIns {
                                revId,
                                author,
                                dateIso,
                                children,
                            });
                        }
                    }
                    "del" if !inPPr => {
                        if containers.len() > 1
                            && let Some(InlineContainer::RevisionDel {
                                revId,
                                author,
                                dateIso,
                                children,
                            }) = containers.pop()
                        {
                            let summary = crate::word::ir::inlinesPlainText(&children, true);
                            revisions.push(WordRevisionMeta {
                                revId,
                                kind: RevisionKind::Delete,
                                author: author.clone(),
                                dateIso: dateIso.clone(),
                                blockId: blockId.clone(),
                                summary,
                            });
                            containers.last_mut().unwrap().push(WordInline::RevisionDel {
                                revId,
                                author,
                                dateIso,
                                children,
                            });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => {
                return Err(DocError::new(400, "MALFORMED", "解析 Word 段落失败"));
            }
        }
    }

    let inlines = match containers.into_iter().next() {
        Some(InlineContainer::Root(v)) => v,
        _ => Vec::new(),
    };

    if isPurePageBreak && !hasAnyNonBreakContent && !sectionBreak && inlines.is_empty() {
        return Ok(WordBlock::PageBreak { id: blockId });
    }

    let (inheritedPara, _, inheritedHeading) = ctx.styles.resolveParagraphStyle(styleId.as_deref());
    let headingLevel = directParaProps
        .outlineLevel
        .map(|o| (o + 1).clamp(1, 6))
        .or(inheritedHeading);
    let align = directParaProps
        .align
        .or(inheritedPara.align)
        .unwrap_or(TextAlign::Left);
    let indent = directParaProps
        .indent
        .or(inheritedPara.indent)
        .unwrap_or_else(ParagraphIndent::default);
    let spacing = directParaProps
        .spacing
        .or(inheritedPara.spacing)
        .unwrap_or_else(ParagraphSpacing::default);
    let listInfo: Option<ListBinding> = numId
        .filter(|&id| id > 0)
        .map(|id| ctx.styles.resolveListBinding(id, ilvl));

    Ok(WordBlock::Paragraph {
        id: blockId,
        styleId,
        headingLevel,
        listInfo,
        align,
        indent,
        spacing,
        sectionBreak,
        inlines,
    })
}

fn parseTableSlice(
    slice: &[u8],
    blockId: BlockId,
    ctx: &BlockParseCtx<'_>,
    revisions: &mut Vec<WordRevisionMeta>,
    commentBlockIndex: &mut HashMap<u64, BlockId>,
) -> Result<WordBlock, DocError> {
    let xml = std::str::from_utf8(slice)
        .map_err(|_| DocError::new(400, "MALFORMED", "表格 XML 不是有效 UTF-8"))?;
    let mut colWidthsTwips = Vec::new();
    let mut borders = TableBorders::default();

    // 提取 tblGrid 列宽与边框摘要
    let mut reader = Reader::from_str(xml);
    let mut depth = 0usize;
    let mut inTblGrid = false;
    let mut inTblBorders = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                if depth == 2 && e.local_name().as_ref() == "tblGrid" {
                    inTblGrid = true;
                } else if depth == 3 && e.local_name().as_ref() == "tblBorders" {
                    inTblBorders = true;
                }
            }
            Ok(Event::Empty(ref e)) => {
                let local = e.local_name();
                if inTblGrid && local.as_ref() == "gridCol" {
                    if let Some(w) = attrVal(e, "w").and_then(|v| v.parse::<u32>().ok()) {
                        colWidthsTwips.push(w);
                    }
                } else if inTblBorders && borders.style.is_none() {
                    borders.style = attrVal(e, "val");
                    borders.color = attrVal(e, "color");
                    borders.sizeEighthPt = attrVal(e, "sz").and_then(|v| v.parse().ok());
                }
            }
            Ok(Event::End(ref e)) => {
                if depth == 2 && e.local_name().as_ref() == "tblGrid" {
                    inTblGrid = false;
                } else if depth == 3 && e.local_name().as_ref() == "tblBorders" {
                    inTblBorders = false;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    let rowSpans = scanChildBlockSpans(slice, "tbl", &["tr"])?;
    let mut rows = Vec::with_capacity(rowSpans.len());

    for (rowIdx, rowSpan) in rowSpans.iter().enumerate() {
        let rowSlice = &slice[rowSpan.byteStart..rowSpan.byteEnd];
        let isHeader = rowHasHeaderFlag(rowSlice);
        let cellSpans = scanChildBlockSpans(rowSlice, "tr", &["tc"])?;
        let mut cells = Vec::with_capacity(cellSpans.len());

        for (colIdx, cellSpan) in cellSpans.iter().enumerate() {
            let cellSlice = &rowSlice[cellSpan.byteStart..cellSpan.byteEnd];
            let (gridSpan, vMerge, widthTwips, shading) = parseCellProps(cellSlice);
            let childSpans = scanChildBlockSpans(cellSlice, "tc", &["p", "tbl"])?;
            let mut cellBlocks = Vec::with_capacity(childSpans.len());

            for (childIdx, childSpan) in childSpans.iter().enumerate() {
                let childSlice = &cellSlice[childSpan.byteStart..childSpan.byteEnd];
                let cellBlockId = BlockId(format!(
                    "{}:r{rowIdx}c{colIdx}b{childIdx}",
                    blockId.asStr()
                ));
                let local = childSpan
                    .tagName
                    .rsplit_once(':')
                    .map_or(childSpan.tagName.as_str(), |(_, l)| l);
                let blk = if local == "p" {
                    parseParagraphSlice(childSlice, cellBlockId, ctx, revisions, commentBlockIndex)?
                } else {
                    parseTableSlice(childSlice, cellBlockId, ctx, revisions, commentBlockIndex)?
                };
                cellBlocks.push(blk);
            }

            cells.push(WordTableCell {
                blocks: cellBlocks,
                gridSpan,
                vMerge,
                widthTwips,
                shading,
            });
        }
        rows.push(WordTableRow { cells, isHeader });
    }

    Ok(WordBlock::Table {
        id: blockId,
        colWidthsTwips,
        rows,
        borders,
    })
}

fn rowHasHeaderFlag(rowSlice: &[u8]) -> bool {
    let xml = std::str::from_utf8(rowSlice).unwrap_or("");
    let mut reader = Reader::from_str(xml);
    let mut inTrPr = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => match e.local_name().as_ref() {
                "trPr" => inTrPr = true,
                "tblHeader" if inTrPr => return true,
                "tc" => return false,
                _ => {}
            },
            Ok(Event::Empty(ref e)) => {
                if inTrPr && e.local_name().as_ref() == "tblHeader" {
                    return true;
                }
            }
            Ok(Event::End(ref e)) => {
                if e.local_name().as_ref() == "trPr" {
                    return false;
                }
            }
            Ok(Event::Eof) => return false,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
}

fn parseCellProps(cellSlice: &[u8]) -> (u32, VMergeState, Option<u32>, Option<String>) {
    let xml = std::str::from_utf8(cellSlice).unwrap_or("");
    let mut reader = Reader::from_str(xml);
    let mut inTcPr = false;
    let mut gridSpan = 1u32;
    let mut vMerge = VMergeState::None;
    let mut widthTwips = None;
    let mut shading = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => match e.local_name().as_ref() {
                "tcPr" => inTcPr = true,
                "p" | "tbl" => break,
                _ if inTcPr => {
                    updateCellPropTag(e, &mut gridSpan, &mut vMerge, &mut widthTwips, &mut shading);
                }
                _ => {}
            },
            Ok(Event::Empty(ref e)) if inTcPr => {
                updateCellPropTag(e, &mut gridSpan, &mut vMerge, &mut widthTwips, &mut shading);
            }
            Ok(Event::End(ref e)) => {
                if e.local_name().as_ref() == "tcPr" {
                    break;
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    (gridSpan.max(1), vMerge, widthTwips, shading)
}

fn updateCellPropTag(
    e: &quick_xml::events::BytesStart<'_>,
    gridSpan: &mut u32,
    vMerge: &mut VMergeState,
    widthTwips: &mut Option<u32>,
    shading: &mut Option<String>,
) {
    match e.local_name().as_ref() {
        "gridSpan" => {
            if let Some(v) = attrVal(e, "val").and_then(|s| s.parse::<u32>().ok()) {
                *gridSpan = v.max(1);
            }
        }
        "vMerge" => {
            *vMerge = match attrVal(e, "val").as_deref() {
                Some("restart") => VMergeState::Restart,
                _ => VMergeState::Continue,
            };
        }
        "tcW" => {
            if let Some(v) = attrVal(e, "w").and_then(|s| s.parse::<u32>().ok()) {
                *widthTwips = Some(v);
            }
        }
        "shd" => {
            if let Some(fill) = attrVal(e, "fill")
                && !fill.eq_ignore_ascii_case("auto")
                && !fill.is_empty()
            {
                *shading = Some(fill.to_ascii_uppercase());
            }
        }
        _ => {}
    }
}

fn parseContentControlSlice(
    slice: &[u8],
    blockId: BlockId,
    ctx: &BlockParseCtx<'_>,
    revisions: &mut Vec<WordRevisionMeta>,
    roundtripBlockers: &mut Vec<String>,
    commentBlockIndex: &mut HashMap<u64, BlockId>,
) -> Result<WordBlock, DocError> {
    let xml = std::str::from_utf8(slice).unwrap_or("");
    let mut reader = Reader::from_str(xml);
    let mut tag = None;
    let mut alias = None;
    let mut inSdtPr = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => match e.local_name().as_ref() {
                "sdtPr" => inSdtPr = true,
                "sdtContent" => break,
                _ => {}
            },
            Ok(Event::Empty(ref e)) if inSdtPr => match e.local_name().as_ref() {
                "tag" => tag = attrVal(e, "val"),
                "alias" => alias = attrVal(e, "val"),
                _ => {}
            },
            Ok(Event::End(ref e)) => {
                if e.local_name().as_ref() == "sdtPr" {
                    inSdtPr = false;
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    let childSpans = scanChildBlockSpans(slice, "sdtContent", &["p", "tbl"])?;
    let mut children = Vec::with_capacity(childSpans.len());
    for (i, sp) in childSpans.iter().enumerate() {
        let childSlice = &slice[sp.byteStart..sp.byteEnd];
        let childId = BlockId(format!("{}:sdt{i}", blockId.asStr()));
        let blk = parseSingleTopLevelBlock(
            childSlice,
            &sp.tagName,
            childId,
            ctx,
            revisions,
            roundtripBlockers,
            commentBlockIndex,
        )?;
        children.push(blk);
    }

    Ok(WordBlock::ContentControl {
        id: blockId,
        tag,
        alias,
        children,
    })
}

fn parseHeadersOrFooters<R: Read + Seek>(
    pkg: &mut ZipPackage<R>,
    sourcePart: &str,
    rels: &Relationships,
    isHeader: bool,
    ctx: &BlockParseCtx<'_>,
) -> Result<Vec<HeaderFooterPart>, DocError> {
    let suffix = if isHeader { "/header" } else { "/footer" };
    let container = if isHeader { "hdr" } else { "ftr" };
    let mut parts = Vec::new();
    let mut dummyRevs = Vec::new();
    let mut dummyBlockers = Vec::new();
    let mut dummyComments = HashMap::new();

    for rel in &rels.items {
        if rel.external || !rel.relType.ends_with(suffix) {
            continue;
        }
        let Ok(path) = resolveOpcTarget(sourcePart, &rel.target) else {
            continue;
        };
        let Some(bytes) = pkg.readEntry(&path)? else {
            continue;
        };
        validateSafeXml(&bytes)?;
        let spans = scanChildBlockSpans(&bytes, container, &["p", "tbl"])?;
        let mut blocks = Vec::with_capacity(spans.len());
        for (idx, sp) in spans.iter().enumerate() {
            let slice = &bytes[sp.byteStart..sp.byteEnd];
            let id = BlockId(format!("{path}:{idx}"));
            blocks.push(parseSingleTopLevelBlock(
                slice,
                &sp.tagName,
                id,
                ctx,
                &mut dummyRevs,
                &mut dummyBlockers,
                &mut dummyComments,
            )?);
        }
        let kind = if path.contains("first") || path.contains("1") {
            HeaderFooterKind::Default
        } else if path.contains("even") {
            HeaderFooterKind::Even
        } else {
            HeaderFooterKind::Default
        };
        parts.push(HeaderFooterPart {
            partPath: path,
            kind,
            blocks,
        });
    }
    Ok(parts)
}

fn parseFootnotesPart<R: Read + Seek>(
    pkg: &mut ZipPackage<R>,
    sourcePart: &str,
    rels: &Relationships,
    isEndnote: bool,
) -> Result<Vec<FootnoteItem>, DocError> {
    let suffix = if isEndnote { "/endnotes" } else { "/footnotes" };
    let fallback = if isEndnote {
        "word/endnotes.xml"
    } else {
        "word/footnotes.xml"
    };
    let Some(bytes) = findRelPart(pkg, sourcePart, rels, suffix, Some(fallback))? else {
        return Ok(Vec::new());
    };
    validateSafeXml(&bytes)?;
    let xml = std::str::from_utf8(&bytes).unwrap_or("");
    let tagName = if isEndnote { "endnote" } else { "footnote" };
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut curId: Option<u64> = None;
    let mut curText = String::new();
    let mut inText = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let local = e.local_name();
                if local.as_ref() == tagName {
                    let noteType = attrVal(e, "type");
                    if matches!(noteType.as_deref(), Some("separator" | "continuationSeparator")) {
                        curId = None;
                    } else if let Some(id) = attrVal(e, "id").and_then(|v| v.parse::<i64>().ok())
                        && id >= 0
                    {
                        curId = Some(id as u64);
                        curText.clear();
                    }
                } else if curId.is_some() && local.as_ref() == "t" {
                    inText = true;
                }
            }
            Ok(Event::Text(ref t)) if inText => {
                curText.push_str(&t.xml10_content());
            }
            Ok(Event::GeneralRef(ref r)) if inText => {
                if let Some(ch) = decodeGeneralEntity(r) {
                    curText.push_str(&ch);
                }
            }
            Ok(Event::End(ref e)) => {
                let local = e.local_name();
                if local.as_ref() == "t" {
                    inText = false;
                } else if local.as_ref() == tagName
                    && let Some(id) = curId.take()
                {
                    let trimmed = curText.trim().to_owned();
                    if !trimmed.is_empty() {
                        out.push(FootnoteItem {
                            id,
                            text: trimmed,
                            isEndnote,
                        });
                    }
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    Ok(out)
}

/// 解析批注线程：`comments.xml` + `commentsExtended.xml` + `commentsIds.xml`。
fn parseCommentThreads<R: Read + Seek>(
    pkg: &mut ZipPackage<R>,
    commentBlockIndex: &HashMap<u64, BlockId>,
) -> Result<Vec<WordCommentThread>, DocError> {
    let Some(commentsBytes) = pkg.readEntry("word/comments.xml")? else {
        return Ok(Vec::new());
    };
    validateSafeXml(&commentsBytes)?;

    // 1. 解析 commentsExtended.xml: paraId → (parentParaId, done)
    let mut parentByParaId: HashMap<String, String> = HashMap::new();
    let mut doneByParaId: HashMap<String, bool> = HashMap::new();
    if let Some(extBytes) = pkg.readEntry("word/commentsExtended.xml")? {
        validateSafeXml(&extBytes)?;
        let xml = std::str::from_utf8(&extBytes).unwrap_or("");
        let mut reader = Reader::from_str(xml);
        loop {
            match reader.read_event() {
                Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                    if e.local_name().as_ref() == "commentEx"
                        && let Some(pid) = attrVal(e, "paraId")
                    {
                        let normPid = normalizeParaId(&pid);
                        if !normPid.is_empty() {
                            if let Some(parent) = attrVal(e, "paraIdParent") {
                                let normParent = normalizeParaId(&parent);
                                if !normParent.is_empty() {
                                    parentByParaId.insert(normPid.clone(), normParent);
                                }
                            }
                            let done = attrVal(e, "done")
                                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                                .unwrap_or(false);
                            doneByParaId.insert(normPid, done);
                        }
                    }
                }
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }

    // 2. 解析 commentsIds.xml: paraId → durableId
    let mut durableByParaId: HashMap<String, String> = HashMap::new();
    if let Some(idsBytes) = pkg.readEntry("word/commentsIds.xml")? {
        validateSafeXml(&idsBytes)?;
        let xml = std::str::from_utf8(&idsBytes).unwrap_or("");
        let mut reader = Reader::from_str(xml);
        loop {
            match reader.read_event() {
                Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                    if e.local_name().as_ref() == "commentId"
                        && let (Some(pid), Some(did)) = (attrVal(e, "paraId"), attrVal(e, "durableId"))
                    {
                        let normPid = normalizeParaId(&pid);
                        if !normPid.is_empty() {
                            durableByParaId.insert(normPid, did);
                        }
                    }
                }
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }

    // 3. 解析 comments.xml 所有批注项
    let xml = std::str::from_utf8(&commentsBytes).unwrap_or("");
    let mut reader = Reader::from_str(xml);
    let mut entries: Vec<WordCommentEntry> = Vec::new();
    let mut cur: Option<WordCommentEntry> = None;
    let mut curText = String::new();
    let mut inText = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    "comment" => {
                        let id = attrVal(e, "id").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                        cur = Some(WordCommentEntry {
                            id,
                            author: attrVal(e, "author").unwrap_or_default(),
                            initials: attrVal(e, "initials"),
                            dateIso: attrVal(e, "date").unwrap_or_default(),
                            text: String::new(),
                            paraId: None,
                            durableId: None,
                        });
                        curText.clear();
                    }
                    "p" if cur.is_some() => {
                        // 按 MS-DOCX 规范，commentsExtended.xml 绑定批注内最后一个段落的 w14:paraId
                        if let Some(c) = cur.as_mut()
                            && let Some(pid) = attrVal(e, "paraId")
                        {
                            let norm = normalizeParaId(&pid);
                            if !norm.is_empty() {
                                c.durableId = durableByParaId.get(&norm).cloned();
                                c.paraId = Some(norm);
                            }
                        }
                    }
                    "t" if cur.is_some() => inText = true,
                    _ => {}
                }
            }
            Ok(Event::Text(ref t)) if inText => {
                curText.push_str(&t.xml10_content());
            }
            Ok(Event::GeneralRef(ref r)) if inText => {
                if let Some(ch) = decodeGeneralEntity(r) {
                    curText.push_str(&ch);
                }
            }
            Ok(Event::End(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    "t" => inText = false,
                    "p" if cur.is_some() && !curText.is_empty() => {
                        if !curText.ends_with('\n') {
                            curText.push('\n');
                        }
                    }
                    "comment" => {
                        if let Some(mut c) = cur.take() {
                            c.text = curText.trim().to_owned();
                            entries.push(c);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    // 4. 依据 paraIdParent 组装根批注 + 回复线程
    let mut entryByParaId: HashMap<String, usize> = HashMap::new();
    for (idx, entry) in entries.iter().enumerate() {
        if let Some(pid) = entry.paraId.as_ref() {
            entryByParaId.insert(pid.clone(), idx);
        }
    }

    let mut repliesByRootIdx: HashMap<usize, Vec<WordCommentEntry>> = HashMap::new();
    let mut isReply = vec![false; entries.len()];

    for (idx, entry) in entries.iter().enumerate() {
        let Some(pid) = entry.paraId.as_ref() else {
            continue;
        };
        // 沿父链找根（防环）
        let mut rootIdx = None;
        let mut cursor = pid.as_str();
        let mut steps = 0usize;
        while let Some(parentPid) = parentByParaId.get(cursor) {
            steps += 1;
            if steps > 32 {
                break;
            }
            if let Some(&pIdx) = entryByParaId.get(parentPid) {
                rootIdx = Some(pIdx);
                cursor = parentPid.as_str();
            } else {
                break;
            }
        }
        if let Some(rIdx) = rootIdx
            && rIdx != idx
        {
            isReply[idx] = true;
            repliesByRootIdx
                .entry(rIdx)
                .or_default()
                .push(entry.clone());
        }
    }

    let mut threads = Vec::new();
    for (idx, entry) in entries.into_iter().enumerate() {
        if isReply[idx] {
            continue;
        }
        let resolved = entry
            .paraId
            .as_deref()
            .and_then(|p| doneByParaId.get(p).copied())
            .unwrap_or(false);
        let anchorBlockId = commentBlockIndex.get(&entry.id).cloned();
        let replies = repliesByRootIdx.remove(&idx).unwrap_or_default();
        threads.push(WordCommentThread {
            id: entry.id,
            root: entry,
            replies,
            resolved,
            anchorBlockId,
        });
    }
    Ok(threads)
}

pub(crate) fn extractFallbackPlainText(slice: &[u8]) -> String {
    let xml = std::str::from_utf8(slice).unwrap_or("");
    let mut reader = Reader::from_str(xml);
    let mut out = String::new();
    let mut inText = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                if matches!(e.local_name().as_ref(), "t" | "delText" | "instrText") {
                    inText = true;
                }
            }
            Ok(Event::Text(ref t)) if inText => {
                out.push_str(&t.xml10_content());
            }
            Ok(Event::GeneralRef(ref r)) if inText => {
                if let Some(s) = decodeGeneralEntity(r) {
                    out.push_str(&s);
                }
            }
            Ok(Event::End(ref e)) => {
                let local = e.local_name();
                if matches!(local.as_ref(), "t" | "delText" | "instrText") {
                    inText = false;
                } else if local.as_ref() == "p" && !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    out.trim().to_owned()
}

pub(crate) fn decodeGeneralEntity(r: &quick_xml::events::BytesRef<'_>) -> Option<String> {
    let raw: &str = r.as_ref();
    match raw {
        "lt" => Some("<".to_owned()),
        "gt" => Some(">".to_owned()),
        "amp" => Some("&".to_owned()),
        "quot" => Some("\"".to_owned()),
        "apos" => Some("'".to_owned()),
        _ => r
            .resolve_char_ref()
            .ok()
            .flatten()
            .map(|ch| ch.to_string()),
    }
}

pub(crate) fn safeImageMimeForPath(path: &str) -> Option<&'static str> {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())?;
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "bmp" => Some("image/bmp"),
        // 明确拒绝 svg / html / wmf / emf 等潜在不安全资源
        _ => None,
    }
}

/// 校验内嵌图片真实魔数，仅放行 PNG / JPEG / GIF / BMP。
pub fn detectSafeImageFormat(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(("png", "image/png"));
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(("jpg", "image/jpeg"));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(("gif", "image/gif"));
    }
    if bytes.starts_with(b"BM") && bytes.len() >= 18 {
        return Some(("bmp", "image/bmp"));
    }
    None
}

fn verifyImageMagic(bytes: &[u8], expectedMime: &str) -> bool {
    detectSafeImageFormat(bytes).is_some_and(|(_, mime)| mime == expectedMime)
}

fn makeAssetId(partPath: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(partPath.as_bytes());
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        hex.push_str(&format!("{b:02x}"));
    }
    format!("img_{hex}")
}

fn pushUniqueString(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// 快速统计解析出的文档结构大纲（供 `docInspect` 与前端大纲侧栏复用）。
pub fn buildWordOutline(ir: &WordDocumentIr) -> Vec<serde_json::Value> {
    let mut items = Vec::new();
    for (idx, block) in ir.blocks.iter().enumerate() {
        if let WordBlock::Paragraph {
            id,
            headingLevel: Some(level),
            ..
        } = block
        {
            let title = blockPlainText(block);
            let trimmed = title.trim();
            if !trimmed.is_empty() {
                items.push(serde_json::json!({
                    "blockId": id.asStr(),
                    "blockIndex": idx,
                    "level": level,
                    "title": trimmed,
                }));
            }
        }
    }
    items
}
