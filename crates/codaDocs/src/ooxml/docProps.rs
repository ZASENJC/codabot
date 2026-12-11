//! OOXML 文档属性（`docProps/core.xml` 与 `docProps/app.xml`）读写与局部写回。
//!
//! 这是 D0c 打通「打开 → 编辑（`setDocProps`）→ 保存 → 未改条目原样拷贝核对」的首个跨格式真实操作，
//! 同时适用于 `.docx`、`.xlsx` 与 `.pptx`。

use crate::{
    container::{PatchPlan, ZipPackage, normalizeOpcPartName},
    error::DocError,
    ooxml::{
        opc::{
            ContentTypes, Relationships, corePropsContentType, corePropsRelType,
            extendedPropsRelType, localName, resolveOpcTarget, validateSafeXml,
        },
        xmlPatch::{ByteReplacement, applyBytePatches, escapeXmlText, scanChildBlockSpans},
    },
};
use quick_xml::{Reader, XmlVersion, events::Event};
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek};

const defaultCorePropsPath: &str = "docProps/core.xml";
const defaultAppPropsPath: &str = "docProps/app.xml";

/// OOXML 文档属性快照（涵盖 `core.xml` 可写字段与 `app.xml` 只读统计）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocProps {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keywords: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lastModifiedBy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub application: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub company: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slides: Option<u32>,
}

/// `setDocProps` 增量补丁：`None` 表示保持原样；`Some(val)` 表示设为新值（空串清空）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocPropsPatch {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub creator: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub keywords: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub lastModifiedBy: Option<String>,
}

impl DocPropsPatch {
    pub fn isEmpty(&self) -> bool {
        self.title.is_none()
            && self.creator.is_none()
            && self.subject.is_none()
            && self.keywords.is_none()
            && self.description.is_none()
            && self.lastModifiedBy.is_none()
    }

    /// 构造将 `after` 还原回 `before` 的逆补丁（供撤销日志使用）。
    pub fn inverseFrom(before: &DocProps, patch: &DocPropsPatch) -> DocPropsPatch {
        DocPropsPatch {
            title: patch
                .title
                .as_ref()
                .map(|_| before.title.clone().unwrap_or_default()),
            creator: patch
                .creator
                .as_ref()
                .map(|_| before.creator.clone().unwrap_or_default()),
            subject: patch
                .subject
                .as_ref()
                .map(|_| before.subject.clone().unwrap_or_default()),
            keywords: patch
                .keywords
                .as_ref()
                .map(|_| before.keywords.clone().unwrap_or_default()),
            description: patch
                .description
                .as_ref()
                .map(|_| before.description.clone().unwrap_or_default()),
            lastModifiedBy: patch
                .lastModifiedBy
                .as_ref()
                .map(|_| before.lastModifiedBy.clone().unwrap_or_default()),
        }
    }
}

fn readPartWithOverlay<R: Read + Seek>(
    pkg: &mut ZipPackage<R>,
    plan: Option<&PatchPlan>,
    partPath: &str,
) -> Result<Option<Vec<u8>>, DocError> {
    let key = normalizeOpcPartName(partPath)?;
    if let Some(p) = plan {
        if p.remove.contains(&key) {
            return Ok(None);
        }
        if let Some((_, bytes)) = p.parts.get(&key) {
            return Ok(Some(bytes.clone()));
        }
    }
    pkg.readEntryBounded(partPath, 2 * 1024 * 1024)
}

fn resolvePropsPaths<R: Read + Seek>(
    pkg: &mut ZipPackage<R>,
    plan: Option<&PatchPlan>,
) -> Result<(String, String), DocError> {
    let mut corePath = defaultCorePropsPath.to_owned();
    let mut appPath = defaultAppPropsPath.to_owned();
    if let Some(relsXml) = readPartWithOverlay(pkg, plan, "_rels/.rels")? {
        let rels = Relationships::parse(&relsXml)?;
        if let Some(rel) = rels.findByType(corePropsRelType)
            && !rel.external
            && let Ok(resolved) = resolveOpcTarget("", &rel.target)
        {
            corePath = resolved;
        }
        if let Some(rel) = rels.findByType(extendedPropsRelType)
            && !rel.external
            && let Ok(resolved) = resolveOpcTarget("", &rel.target)
        {
            appPath = resolved;
        }
    }
    Ok((corePath, appPath))
}

/// 从已打开的 OOXML `ZipPackage` 读取文档属性。
pub fn readDocProps<R: Read + Seek>(pkg: &mut ZipPackage<R>) -> Result<DocProps, DocError> {
    readDocPropsWithOverlay(pkg, None)
}

/// 读取叠加了内存 `PatchPlan` 的当前文档属性。
pub fn readDocPropsWithOverlay<R: Read + Seek>(
    pkg: &mut ZipPackage<R>,
    plan: Option<&PatchPlan>,
) -> Result<DocProps, DocError> {
    let (corePath, appPath) = resolvePropsPaths(pkg, plan)?;
    let mut props = DocProps::default();

    if let Some(coreXml) = readPartWithOverlay(pkg, plan, &corePath)? {
        parseCoreXml(&coreXml, &mut props)?;
    }
    if let Some(appXml) = readPartWithOverlay(pkg, plan, &appPath)? {
        parseAppXml(&appXml, &mut props)?;
    }
    Ok(props)
}

fn parseCoreXml(xml: &[u8], out: &mut DocProps) -> Result<(), DocError> {
    validateSafeXml(xml)?;
    let mut reader = Reader::from_reader(xml);
    let mut activeField: Option<&'static str> = None;
    let mut buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                buf.clear();
                activeField = match localName(e.name().as_ref()) {
                    "title" => Some("title"),
                    "creator" => Some("creator"),
                    "subject" => Some("subject"),
                    "keywords" => Some("keywords"),
                    "description" => Some("description"),
                    "lastModifiedBy" => Some("lastModifiedBy"),
                    "created" => Some("created"),
                    "modified" => Some("modified"),
                    _ => None,
                };
            }
            Ok(Event::Text(ref e)) if activeField.is_some() => {
                buf.push_str(&e.xml_content(XmlVersion::Implicit1_0));
            }
            Ok(Event::CData(ref e)) if activeField.is_some() => {
                buf.push_str(e.as_ref());
            }
            Ok(Event::GeneralRef(ref e)) if activeField.is_some() => match e.as_ref() {
                "amp" => buf.push('&'),
                "lt" => buf.push('<'),
                "gt" => buf.push('>'),
                "quot" => buf.push('"'),
                "apos" => buf.push('\''),
                _ => {
                    if let Ok(Some(ch)) = e.resolve_char_ref() {
                        buf.push(ch);
                    }
                }
            },
            Ok(Event::End(_)) => {
                if let Some(field) = activeField.take() {
                    let trimmed = buf.trim().to_owned();
                    let val = (!trimmed.is_empty()).then_some(trimmed);
                    match field {
                        "title" => out.title = val,
                        "creator" => out.creator = val,
                        "subject" => out.subject = val,
                        "keywords" => out.keywords = val,
                        "description" => out.description = val,
                        "lastModifiedBy" => out.lastModifiedBy = val,
                        "created" => out.created = val,
                        "modified" => out.modified = val,
                        _ => {}
                    }
                    buf.clear();
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => {
                return Err(DocError::new(
                    400,
                    "MALFORMED",
                    "docProps/core.xml 格式损坏或无法解析",
                ));
            }
        }
    }
    Ok(())
}

fn parseAppXml(xml: &[u8], out: &mut DocProps) -> Result<(), DocError> {
    validateSafeXml(xml)?;
    let mut reader = Reader::from_reader(xml);
    let mut activeField: Option<&'static str> = None;
    let mut buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                buf.clear();
                activeField = match localName(e.name().as_ref()) {
                    "Application" => Some("application"),
                    "Company" => Some("company"),
                    "Pages" => Some("pages"),
                    "Words" => Some("words"),
                    "Slides" => Some("slides"),
                    _ => None,
                };
            }
            Ok(Event::Text(ref e)) if activeField.is_some() => {
                buf.push_str(&e.xml_content(XmlVersion::Implicit1_0));
            }
            Ok(Event::CData(ref e)) if activeField.is_some() => {
                buf.push_str(e.as_ref());
            }
            Ok(Event::GeneralRef(ref e)) if activeField.is_some() => match e.as_ref() {
                "amp" => buf.push('&'),
                "lt" => buf.push('<'),
                "gt" => buf.push('>'),
                "quot" => buf.push('"'),
                "apos" => buf.push('\''),
                _ => {
                    if let Ok(Some(ch)) = e.resolve_char_ref() {
                        buf.push(ch);
                    }
                }
            },
            Ok(Event::End(_)) => {
                if let Some(field) = activeField.take() {
                    let trimmed = buf.trim().to_owned();
                    match field {
                        "application" if !trimmed.is_empty() => out.application = Some(trimmed),
                        "company" if !trimmed.is_empty() => out.company = Some(trimmed),
                        "pages" => out.pages = trimmed.parse::<u32>().ok(),
                        "words" => out.words = trimmed.parse::<u32>().ok(),
                        "slides" => out.slides = trimmed.parse::<u32>().ok(),
                        _ => {}
                    }
                    buf.clear();
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => {
                return Err(DocError::new(
                    400,
                    "MALFORMED",
                    "docProps/app.xml 格式损坏或无法解析",
                ));
            }
        }
    }
    Ok(())
}

/// 局部修补或新建 `docProps/core.xml`：已有文档按字节区间只改脏字段，保留其余命名空间、注释与元素逐字节不变。
pub fn patchCorePropsXml(
    existingXml: Option<&[u8]>,
    patch: &DocPropsPatch,
) -> Result<Vec<u8>, DocError> {
    let fieldSpecs: [(&str, &str, &Option<String>); 6] = [
        ("title", "dc:title", &patch.title),
        ("creator", "dc:creator", &patch.creator),
        ("subject", "dc:subject", &patch.subject),
        ("keywords", "cp:keywords", &patch.keywords),
        ("description", "dc:description", &patch.description),
        ("lastModifiedBy", "cp:lastModifiedBy", &patch.lastModifiedBy),
    ];

    let Some(xml) = existingXml else {
        let mut s = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        );
        s.push_str(
            r#"<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:dcmitype="http://purl.org/dc/dcmitype/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">"#,
        );
        for (_, qname, value) in fieldSpecs {
            if let Some(v) = value
                && !v.is_empty()
            {
                s.push_str(&format!("<{qname}>{}</{qname}>", escapeXmlText(v)));
            }
        }
        s.push_str("</cp:coreProperties>");
        return Ok(s.into_bytes());
    };

    validateSafeXml(xml)?;
    let rootInfo = inspectCoreRoot(xml)?;
    let spans = scanChildBlockSpans(
        xml,
        "coreProperties",
        &[
            "title",
            "creator",
            "subject",
            "keywords",
            "description",
            "lastModifiedBy",
        ],
    )?;

    let mut replacements: Vec<ByteReplacement> = Vec::new();
    let mut toInsert = String::new();
    let mut needDcXmlns = false;
    let mut needCpXmlns = false;

    for (local, _defaultQname, newValue) in fieldSpecs {
        let Some(val) = newValue else {
            continue;
        };
        if let Some(span) = spans.iter().find(|s| {
            let l = s.tagName.rsplit_once(':').map_or(s.tagName.as_str(), |(_, r)| r);
            l == local
        }) {
            let tag = &span.tagName;
            let body = if val.is_empty() {
                Vec::new()
            } else {
                format!("<{tag}>{}</{tag}>", escapeXmlText(val)).into_bytes()
            };
            replacements.push(ByteReplacement {
                start: span.byteStart,
                end: span.byteEnd,
                replacement: body,
            });
        } else if !val.is_empty() {
            let isCpField = matches!(local, "keywords" | "lastModifiedBy");
            let qname = if isCpField {
                if let Some(ref p) = rootInfo.cpPrefix {
                    if p.is_empty() {
                        local.to_owned()
                    } else {
                        format!("{p}:{local}")
                    }
                } else {
                    needCpXmlns = true;
                    format!("cp:{local}")
                }
            } else if let Some(ref p) = rootInfo.dcPrefix {
                if p.is_empty() {
                    local.to_owned()
                } else {
                    format!("{p}:{local}")
                }
            } else {
                needDcXmlns = true;
                format!("dc:{local}")
            };
            toInsert.push_str(&format!("<{qname}>{}</{qname}>", escapeXmlText(val)));
        }
    }

    let mut extraXmlns = String::new();
    if needDcXmlns {
        extraXmlns.push_str(r#" xmlns:dc="http://purl.org/dc/elements/1.1/""#);
    }
    if needCpXmlns {
        extraXmlns.push_str(
            r#" xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties""#,
        );
    }

    if !toInsert.is_empty() {
        if let Some(closeStart) = rootInfo.closeTagStart {
            if !extraXmlns.is_empty() {
                replacements.push(ByteReplacement {
                    start: rootInfo.openTagInsertPos,
                    end: rootInfo.openTagInsertPos,
                    replacement: extraXmlns.into_bytes(),
                });
            }
            replacements.push(ByteReplacement {
                start: closeStart,
                end: closeStart,
                replacement: toInsert.into_bytes(),
            });
        } else {
            // 原文件是自闭合 `<cp:coreProperties .../>`：展开为开闭标签
            replacements.push(ByteReplacement {
                start: rootInfo.openTagInsertPos,
                end: rootInfo.openTagInsertPos + 2,
                replacement: format!("{extraXmlns}>{toInsert}</{}>", rootInfo.rootTagName)
                    .into_bytes(),
            });
        }
    }

    applyBytePatches(xml, &replacements)
}

struct CoreRootInfo {
    rootTagName: String,
    /// 若为常规 `<root ...>...</root>`，指向开头标签的 `>` 之前；若为自闭合 `<root .../>`，指向 `/>` 起点。
    openTagInsertPos: usize,
    /// 若为常规 `<root ...>...</root>`，指向对应根关闭标签 `</...>` 的起始字节偏移。
    closeTagStart: Option<usize>,
    /// `http://purl.org/dc/elements/1.1/` 对应的前缀（`Some("")` 表示默认命名空间，`None` 表示未声明）。
    dcPrefix: Option<String>,
    /// `http://schemas.openxmlformats.org/package/2006/metadata/core-properties` 对应的前缀。
    cpPrefix: Option<String>,
}

const dcNamespaceUri: &str = "http://purl.org/dc/elements/1.1/";
const cpNamespaceUri: &str =
    "http://schemas.openxmlformats.org/package/2006/metadata/core-properties";

fn inspectCoreRoot(xml: &[u8]) -> Result<CoreRootInfo, DocError> {
    let mut reader = Reader::from_reader(xml);
    let mut depth = 0usize;
    let mut rootTagName = String::new();
    let mut openTagInsertPos = None;
    let mut closeTagStart = None;
    let mut dcPrefix = None;
    let mut cpPrefix = None;

    loop {
        let beforePos = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                if depth == 0 {
                    rootTagName = e.name().as_ref().to_owned();
                    let afterPos = reader.buffer_position() as usize;
                    // `afterPos` 紧跟 `>` 之后，插入新 xmlns 属性位于 `>` 之前
                    openTagInsertPos = afterPos.checked_sub(1);
                    extractNsPrefixes(e, &mut dcPrefix, &mut cpPrefix);
                }
                depth += 1;
            }
            Ok(Event::Empty(ref e)) => {
                if depth == 0 {
                    rootTagName = e.name().as_ref().to_owned();
                    let afterPos = reader.buffer_position() as usize;
                    // `afterPos` 紧跟 `/>` 之后
                    openTagInsertPos = afterPos.checked_sub(2);
                    extractNsPrefixes(e, &mut dcPrefix, &mut cpPrefix);
                    break;
                }
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    closeTagStart = Some(beforePos);
                    break;
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => {
                return Err(DocError::new(
                    400,
                    "MALFORMED",
                    "docProps/core.xml 格式损坏或无法解析",
                ));
            }
        }
    }

    let insertPos = openTagInsertPos
        .ok_or_else(|| DocError::new(400, "MALFORMED", "docProps/core.xml 缺少根元素"))?;
    Ok(CoreRootInfo {
        rootTagName,
        openTagInsertPos: insertPos,
        closeTagStart,
        dcPrefix,
        cpPrefix,
    })
}

fn extractNsPrefixes(
    e: &quick_xml::events::BytesStart<'_>,
    dcPrefix: &mut Option<String>,
    cpPrefix: &mut Option<String>,
) {
    for attr in e.attributes().flatten() {
        let key = attr.key.as_ref();
        let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) else {
            continue;
        };
        let prefix = if key == "xmlns" {
            Some(String::new())
        } else {
            key.strip_prefix("xmlns:").map(str::to_owned)
        };
        if let Some(p) = prefix {
            if val.as_ref() == dcNamespaceUri {
                *dcPrefix = Some(p);
            } else if val.as_ref() == cpNamespaceUri {
                *cpPrefix = Some(p);
            }
        }
    }
}

/// 将 `DocPropsPatch` 应用到 `PatchPlan`：
/// - 仅写入改动的 `docProps/core.xml`；
/// - 若原包原本缺失 `docProps/core.xml`，同时维护 `[Content_Types].xml` 与 `_rels/.rels`；
/// - 返回更新后的 `DocProps`。
pub fn applyDocPropsPatchToPlan<R: Read + Seek>(
    pkg: &mut ZipPackage<R>,
    patch: &DocPropsPatch,
    plan: &mut PatchPlan,
) -> Result<DocProps, DocError> {
    let (corePath, _) = resolvePropsPaths(pkg, Some(plan))?;
    let existingCore = readPartWithOverlay(pkg, Some(plan), &corePath)?;
    let existed = existingCore.is_some();
    let updatedCore = patchCorePropsXml(existingCore.as_deref(), patch)?;
    plan.setPart(&corePath, updatedCore)?;

    if !existed {
        // 同步登记 [Content_Types].xml 与 _rels/.rels
        let ctBytes = readPartWithOverlay(pkg, Some(plan), "[Content_Types].xml")?;
        let mut ct = match ctBytes {
            Some(bytes) => ContentTypes::parse(&bytes)?,
            None => ContentTypes::default(),
        };
        if ct.ensureOverride(&corePath, corePropsContentType)? {
            plan.setPart("[Content_Types].xml", ct.toXmlBytes())?;
        }
        let relsBytes = readPartWithOverlay(pkg, Some(plan), "_rels/.rels")?;
        let mut rels = match relsBytes {
            Some(bytes) => Relationships::parse(&bytes)?,
            None => Relationships::default(),
        };
        if rels
            .ensureInternalRelationship(corePropsRelType, &corePath)
            .is_some()
        {
            plan.setPart("_rels/.rels", rels.toXmlBytes())?;
        }
    }

    readDocPropsWithOverlay(pkg, Some(plan))
}
