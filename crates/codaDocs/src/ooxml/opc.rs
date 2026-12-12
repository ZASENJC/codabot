//! OPC（Open Packaging Conventions）解析与维护，以及 `quick-xml` 安全扫描（禁 DTD / XXE / 限深 256 / 限属性 512）。

use crate::{container::normalizeOpcPartName, error::DocError, ooxml::xmlPatch::escapeXmlAttr};
use quick_xml::{Reader, XmlVersion, events::Event};
use std::collections::BTreeMap;

/// XML 元素最大允许嵌套深度（防栈溢出与恶意嵌套）。
pub const maxXmlDepth: usize = 256;
/// 单个 XML 元素最大允许属性数。
pub const maxXmlAttributes: usize = 512;

pub const corePropsRelType: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties";
pub const extendedPropsRelType: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties";
pub const corePropsContentType: &str =
    "application/vnd.openxmlformats-package.core-properties+xml";

/// XML 安全预检：拒绝 DTD/外部实体（XXE / Billion Laughs），校验嵌套深度 ≤ 256 与单元素属性 ≤ 512。
pub fn validateSafeXml(bytes: &[u8]) -> Result<(), DocError> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().check_end_names = true;
    let mut depth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => {
                return Err(DocError::new(
                    400,
                    "MALFORMED",
                    "文档 XML 包含被禁止的 DTD 声明，已拒绝解析",
                ));
            }
            Ok(Event::GeneralRef(entity)) => {
                let raw: &str = entity.as_ref();
                let isPredefined = matches!(raw, "lt" | "gt" | "amp" | "quot" | "apos");
                if !isPredefined {
                    let isCharRef = entity.resolve_char_ref().ok().flatten().is_some();
                    if !isCharRef {
                        return Err(DocError::new(
                            400,
                            "MALFORMED",
                            "文档 XML 包含不受支持的外部或自定义实体引用，已拒绝解析",
                        ));
                    }
                }
            }
            Ok(Event::Start(ref e)) => {
                depth = depth.saturating_add(1);
                if depth > maxXmlDepth {
                    return Err(DocError::new(
                        400,
                        "MALFORMED",
                        format!("文档 XML 嵌套深度超过上限（{maxXmlDepth}）"),
                    ));
                }
                checkAttrCount(e)?;
            }
            Ok(Event::Empty(ref e)) => {
                if depth.saturating_add(1) > maxXmlDepth {
                    return Err(DocError::new(
                        400,
                        "MALFORMED",
                        format!("文档 XML 嵌套深度超过上限（{maxXmlDepth}）"),
                    ));
                }
                checkAttrCount(e)?;
            }
            Ok(Event::End(_)) => {
                if depth == 0 {
                    return Err(DocError::new(
                        400,
                        "MALFORMED",
                        "文档 XML 标签不匹配，存在多余结束标签",
                    ));
                }
                depth -= 1;
            }
            Ok(Event::Eof) => {
                if depth != 0 {
                    return Err(DocError::new(
                        400,
                        "MALFORMED",
                        "文档 XML 意外截断，存在未闭合标签",
                    ));
                }
                break;
            }
            Ok(_) => {}
            Err(_) => {
                return Err(DocError::new(400, "MALFORMED", "文档 XML 格式损坏或无法解析"));
            }
        }
    }
    Ok(())
}

fn checkAttrCount(e: &quick_xml::events::BytesStart<'_>) -> Result<(), DocError> {
    let mut count = 0usize;
    for attr in e.attributes() {
        let attr = attr.map_err(|_| DocError::new(400, "MALFORMED", "文档 XML 属性损坏"))?;
        count += 1;
        if count > maxXmlAttributes {
            return Err(DocError::new(
                400,
                "MALFORMED",
                format!("文档 XML 单元素属性数超过上限（{maxXmlAttributes}）"),
            ));
        }
        // 属性值内也不能出现自定义实体引用（normalized_value 只接受 XML 5 个内置实体与字符引用）。
        attr.normalized_value(XmlVersion::Implicit1_0).map_err(|_| {
            DocError::new(
                400,
                "MALFORMED",
                "文档 XML 属性包含非法实体引用或损坏内容",
            )
        })?;
    }
    Ok(())
}

/// 由源部件路径推算其 `.rels` 路径（包根 `""` → `"_rels/.rels"`；`"word/document.xml"` → `"word/_rels/document.xml.rels"`）。
pub fn relsPathForPart(partPath: &str) -> String {
    let trimmed = partPath.trim_start_matches('/');
    if trimmed.is_empty() {
        return "_rels/.rels".to_owned();
    }
    match trimmed.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{trimmed}.rels"),
    }
}

/// 将 OPC 关系 `Target` 相对于源部件解析为规范化包内路径（无前导 `/`），拒绝越出包根、反斜杠、驱动器前缀与 NUL。
pub fn resolveOpcTarget(sourcePartPath: &str, target: &str) -> Result<String, DocError> {
    if target.is_empty()
        || target.contains('\0')
        || target.contains('\\')
        || (target.len() >= 2
            && target.as_bytes()[0].is_ascii_alphabetic()
            && target.as_bytes()[1] == b':')
    {
        return Err(DocError::new(
            400,
            "MALFORMED",
            "OPC 关系目标路径非法，已拒绝解析",
        ));
    }
    let mut stack: Vec<&str> = Vec::new();
    let base = if target.starts_with('/') {
        ""
    } else {
        let trimmed = sourcePartPath.trim_start_matches('/');
        trimmed.rsplit_once('/').map_or("", |(dir, _)| dir)
    };
    if !base.is_empty() {
        for seg in base.split('/') {
            if !seg.is_empty() && seg != "." {
                stack.push(seg);
            }
        }
    }
    let cleanTarget = target.trim_start_matches('/');
    for seg in cleanTarget.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if stack.pop().is_none() {
                    return Err(DocError::new(
                        400,
                        "MALFORMED",
                        "OPC 关系目标越出文档包根目录，已拒绝解析",
                    ));
                }
            }
            part => stack.push(part),
        }
    }
    if stack.is_empty() {
        return Err(DocError::new(400, "MALFORMED", "OPC 关系目标为空"));
    }
    let joined = stack.join("/");
    // 复核规范化合法性但保留原大小写供查找/展示
    let _ = normalizeOpcPartName(&joined)?;
    Ok(joined)
}

/// `[Content_Types].xml` 映射表。
#[derive(Debug, Clone, Default)]
pub struct ContentTypes {
    /// 扩展名（小写） → ContentType
    pub defaults: BTreeMap<String, String>,
    /// 规范化小写部件路径（不含前导 `/`） → `(原大小写 PartName（带前导 `/`）, ContentType)`
    pub overrides: BTreeMap<String, (String, String)>,
}

impl ContentTypes {
    pub fn parse(xml: &[u8]) -> Result<Self, DocError> {
        validateSafeXml(xml)?;
        let mut reader = Reader::from_reader(xml);
        let mut out = Self::default();
        loop {
            match reader.read_event() {
                Ok(Event::Start(ref e) | Event::Empty(ref e)) => {
                    let qname = e.name();
                    let local = localName(qname.as_ref());
                    if local == "Default" {
                        let mut ext = None;
                        let mut ct = None;
                        for attr in e.attributes().flatten() {
                            let key = localName(attr.key.as_ref());
                            if let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                if key == "Extension" {
                                    ext = Some(val.to_ascii_lowercase());
                                } else if key == "ContentType" {
                                    ct = Some(val.into_owned());
                                }
                            }
                        }
                        if let (Some(e), Some(c)) = (ext, ct) {
                            out.defaults.insert(e, c);
                        }
                    } else if local == "Override" {
                        let mut part = None;
                        let mut ct = None;
                        for attr in e.attributes().flatten() {
                            let key = localName(attr.key.as_ref());
                            if let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                if key == "PartName" {
                                    part = Some(val.into_owned());
                                } else if key == "ContentType" {
                                    ct = Some(val.into_owned());
                                }
                            }
                        }
                        if let (Some(p), Some(c)) = (part, ct)
                            && let Ok(key) = normalizeOpcPartName(&p)
                        {
                            let display = if p.starts_with('/') {
                                p
                            } else {
                                format!("/{p}")
                            };
                            out.overrides.insert(key, (display, c));
                        }
                    }
                }
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(_) => {
                    return Err(DocError::new(
                        400,
                        "MALFORMED",
                        "[Content_Types].xml 解析失败",
                    ));
                }
            }
        }
        Ok(out)
    }

    pub fn contentTypeFor(&self, partPath: &str) -> Option<&str> {
        let key = normalizeOpcPartName(partPath).ok()?;
        if let Some((_, ct)) = self.overrides.get(&key) {
            return Some(ct.as_str());
        }
        let fileName = key.rsplit('/').next()?;
        let (_, ext) = fileName.rsplit_once('.')?;
        self.defaults.get(ext).map(String::as_str)
    }

    /// 确保某扩展名已登记 Default 媒体类型；若变更返回 `true`。
    pub fn ensureDefault(&mut self, ext: &str, contentType: &str) -> Result<bool, DocError> {
        let norm = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        if norm.is_empty() {
            return Err(DocError::bad("缺少有效的 ContentTypes 扩展名"));
        }
        if self.defaults.get(&norm).is_some_and(|v| v == contentType) {
            return Ok(false);
        }
        self.defaults.insert(norm, contentType.to_owned());
        Ok(true)
    }

    /// 确保某部件已登记 Override；若变更返回 `true`。
    pub fn ensureOverride(&mut self, partPath: &str, contentType: &str) -> Result<bool, DocError> {
        let key = normalizeOpcPartName(partPath)?;
        if let Some((_, existing)) = self.overrides.get(&key)
            && existing == contentType
        {
            return Ok(false);
        }
        let display = format!("/{}", partPath.trim_start_matches('/'));
        self.overrides
            .insert(key, (display, contentType.to_owned()));
        Ok(true)
    }

    pub fn removeOverride(&mut self, partPath: &str) -> bool {
        normalizeOpcPartName(partPath)
            .ok()
            .and_then(|k| self.overrides.remove(&k))
            .is_some()
    }

    pub fn toXmlBytes(&self) -> Vec<u8> {
        let mut s = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        );
        s.push_str(
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
        );
        for (ext, ct) in &self.defaults {
            s.push_str(&format!(
                r#"<Default Extension="{}" ContentType="{}"/>"#,
                escapeXmlAttr(ext),
                escapeXmlAttr(ct)
            ));
        }
        for (partName, ct) in self.overrides.values() {
            s.push_str(&format!(
                r#"<Override PartName="{}" ContentType="{}"/>"#,
                escapeXmlAttr(partName),
                escapeXmlAttr(ct)
            ));
        }
        s.push_str("</Types>");
        s.into_bytes()
    }
}

/// OPC 单条关系记录（`TargetMode="External"` 只记录不访问）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relationship {
    pub id: String,
    pub relType: String,
    pub target: String,
    pub external: bool,
}

/// OPC 关系表（`_rels/.rels` 或 `<part>.rels`）。
#[derive(Debug, Clone, Default)]
pub struct Relationships {
    pub items: Vec<Relationship>,
}

impl Relationships {
    pub fn parse(xml: &[u8]) -> Result<Self, DocError> {
        validateSafeXml(xml)?;
        let mut reader = Reader::from_reader(xml);
        let mut items = Vec::new();
        loop {
            match reader.read_event() {
                Ok(Event::Start(ref e) | Event::Empty(ref e)) => {
                    if localName(e.name().as_ref()) != "Relationship" {
                        continue;
                    }
                    let mut id = None;
                    let mut relType = None;
                    let mut target = None;
                    let mut external = false;
                    for attr in e.attributes().flatten() {
                        let key = localName(attr.key.as_ref());
                        if let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) {
                            match key {
                                "Id" => id = Some(val.into_owned()),
                                "Type" => relType = Some(val.into_owned()),
                                "Target" => target = Some(val.into_owned()),
                                "TargetMode" => {
                                    external = val.eq_ignore_ascii_case("External");
                                }
                                _ => {}
                            }
                        }
                    }
                    if let (Some(id), Some(relType), Some(target)) = (id, relType, target) {
                        items.push(Relationship {
                            id,
                            relType,
                            target,
                            external,
                        });
                    }
                }
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(_) => {
                    return Err(DocError::new(400, "MALFORMED", "OPC 关系文件解析失败"));
                }
            }
        }
        Ok(Self { items })
    }

    pub fn findByType(&self, relType: &str) -> Option<&Relationship> {
        self.items
            .iter()
            .find(|r| r.relType.eq_ignore_ascii_case(relType))
    }

    pub fn findById(&self, id: &str) -> Option<&Relationship> {
        self.items.iter().find(|r| r.id == id)
    }

    /// 确保指定类型的内部关系存在；若新增则返回分配的新 `rId`。
    pub fn ensureInternalRelationship(&mut self, relType: &str, target: &str) -> Option<String> {
        if self
            .items
            .iter()
            .any(|r| !r.external && r.relType.eq_ignore_ascii_case(relType))
        {
            return None;
        }
        let mut nextNum = 1u32;
        while self
            .items
            .iter()
            .any(|r| r.id.eq_ignore_ascii_case(&format!("rId{nextNum}")))
        {
            nextNum += 1;
        }
        let id = format!("rId{nextNum}");
        self.items.push(Relationship {
            id: id.clone(),
            relType: relType.to_owned(),
            target: target.trim_start_matches('/').to_owned(),
            external: false,
        });
        Some(id)
    }

    pub fn removeById(&mut self, id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|r| r.id != id);
        self.items.len() != before
    }

    pub fn toXmlBytes(&self) -> Vec<u8> {
        let mut s = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        );
        s.push_str(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        );
        for item in &self.items {
            if item.external {
                s.push_str(&format!(
                    r#"<Relationship Id="{}" Type="{}" Target="{}" TargetMode="External"/>"#,
                    escapeXmlAttr(&item.id),
                    escapeXmlAttr(&item.relType),
                    escapeXmlAttr(&item.target)
                ));
            } else {
                s.push_str(&format!(
                    r#"<Relationship Id="{}" Type="{}" Target="{}"/>"#,
                    escapeXmlAttr(&item.id),
                    escapeXmlAttr(&item.relType),
                    escapeXmlAttr(&item.target)
                ));
            }
        }
        s.push_str("</Relationships>");
        s.into_bytes()
    }
}

pub(crate) fn localName(raw: &str) -> &str {
    match raw.rsplit_once(':') {
        Some((_, local)) => local,
        None => raw,
    }
}
