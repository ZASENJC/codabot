//! 节点、文件扩展与 v1/v2 工具的清单解析、内置身份判定及配置规则校验。
//! 对齐 `packages/contracts/src/pluginManifest.ts` 与 `packages/serverKit/src/plugins.ts`。
use super::badRequest;
use crate::{
    plugins::installer::{maxArtifactBytes, parseStrictSemver},
    routes::{
        Fail,
        files::fsPath::fail,
    },
};
use axum::http::StatusCode;
use coda_core::storage::{FileKind, ScopedFiles};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeSet, HashSet},
    path::Path,
};
use url::Url;

pub(super) const staticBuiltinNodes: &[&str] = &[
    "audioGenerationNode",
    "audioNode",
    "director3dNode",
    "fileNode",
    "frameAnalysisNode",
    "imageGenerationNode",
    "imageNode",
    "textNode",
    "videoGenerationNode",
    "videoNode",
];

pub(super) const staticBuiltinExts: &[&str] = &[
    "ext-canvasNode",
    "ext-excel",
    "ext-image",
    "ext-md",
    "ext-media",
    "ext-pdf",
    "ext-ppt",
    "ext-txt",
    "ext-word",
];

pub(super) const retiredBundledTools: &[&str] = &["qqOnebot"];

const maxNameLen: usize = 96;
const maxDisplayNameLen: usize = 100;
const maxDescriptionLen: usize = 4000;
const maxAuthorLen: usize = 100;
const maxLicenseLen: usize = 64;
const maxUrlLen: usize = 2048;
const maxReadmeLen: usize = 200_000;
const maxIconLen: usize = 64 * 1024;
const maxExtensionsLen: usize = 64;
const maxPromptLen: usize = 20_000;
const maxConfigRulesLen: usize = 100;
const maxComponentsLen: usize = 100;

const commonKeys: &[&str] = &[
    "schemaVersion",
    "type",
    "apiVersion",
    "displayName",
    "description",
    "version",
    "author",
    "repository",
    "license",
    "readme",
    "environments",
];

pub(crate) fn validCamelName(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= maxNameLen
        && name.as_bytes()[0].is_ascii_lowercase()
        && name.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub(crate) fn validExtName(name: &str) -> bool {
    name.len() <= maxNameLen
        && name
            .strip_prefix("ext-")
            .is_some_and(validCamelName)
}

pub(super) fn validComponentName(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= maxNameLen
        && name.as_bytes()[0].is_ascii_lowercase()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub(super) fn validSha256Hex(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn isRetiredTool(name: &str) -> bool {
    retiredBundledTools
        .iter()
        .any(|item| item.eq_ignore_ascii_case(name))
}

fn readBundledJsonKeys(dir: &Path) -> Vec<String> {
    let Ok(files) = ScopedFiles::openUnleased(dir) else {
        return Vec::new();
    };
    let Ok(bytes) = files.read("bundled.json", 2 * 1024 * 1024) else {
        return Vec::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    map.into_iter()
        .map(|(k, _)| k)
        .filter(|k| !k.trim().is_empty())
        .collect()
}

pub(super) fn builtinNodeNames(dataRoot: &Path, bundleDir: Option<&Path>) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = staticBuiltinNodes.iter().map(|s| (*s).to_owned()).collect();
    if let Some(root) = bundleDir
        && let Ok(files) = ScopedFiles::openUnleased(root)
        && let Ok(entries) = files.list("")
    {
        for entry in entries {
            if entry.kind == FileKind::File
                && let Some(stem) = entry.name.strip_suffix(".umd.js")
                && validCamelName(stem)
            {
                names.insert(stem.to_owned());
            }
        }
    }
    names.extend(readBundledJsonKeys(&dataRoot.join("nodes")));
    names
}

pub(super) fn isBuiltinNode(dataRoot: &Path, bundleDir: Option<&Path>, name: &str) -> bool {
    builtinNodeNames(dataRoot, bundleDir)
        .iter()
        .any(|item| item.eq_ignore_ascii_case(name))
}

pub(super) fn builtinExtNames(dataRoot: &Path, bundleDir: Option<&Path>) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = staticBuiltinExts.iter().map(|s| (*s).to_owned()).collect();
    if let Some(root) = bundleDir
        && let Ok(files) = ScopedFiles::openUnleased(root)
        && let Ok(entries) = files.list("")
    {
        for entry in entries {
            if entry.kind == FileKind::File
                && let Some(stem) = entry.name.strip_suffix(".umd.js")
                && validExtName(stem)
            {
                names.insert(stem.to_owned());
            }
        }
    }
    names.extend(readBundledJsonKeys(&dataRoot.join("ext")));
    names
}

pub(super) fn isBuiltinExt(dataRoot: &Path, bundleDir: Option<&Path>, name: &str) -> bool {
    builtinExtNames(dataRoot, bundleDir)
        .iter()
        .any(|item| item.eq_ignore_ascii_case(name))
}

#[derive(Clone, Debug)]
pub(super) struct CommonManifest {
    pub schemaVersion: u64,
    pub apiVersion: u64,
    pub pluginType: String,
    pub displayName: String,
    pub description: String,
    pub version: String,
    pub author: String,
    pub repository: String,
    pub license: String,
    pub readme: String,
    pub environments: Vec<String>,
}

#[derive(Clone, Debug)]
pub(super) struct NodeMetadata {
    pub name: String,
    pub common: CommonManifest,
    pub configRules: Vec<Map<String, Value>>,
}

#[derive(Clone, Debug)]
pub(super) struct ExtMetadata {
    pub name: String,
    pub id: String,
    pub common: CommonManifest,
    pub extensions: Vec<String>,
    pub resourceKind: String,
    pub text: Option<bool>,
    pub icon: Option<String>,
    pub configRules: Vec<Map<String, Value>>,
}

#[derive(Clone, Debug)]
pub(super) struct V1ToolMetadata {
    pub name: String,
    pub common: CommonManifest,
    pub prompt: String,
    pub components: Vec<String>,
    pub configComponent: bool,
    pub configRules: Vec<Map<String, Value>>,
}

#[derive(Clone, Debug)]
pub(super) struct ToolClientBundle {
    pub code: String,
    pub css: String,
}

fn readHeaderObject(source: &str, marker: &str) -> Result<Map<String, Value>, Fail> {
    let prefix = format!("/*! {marker}:");
    let first = source
        .split_once('\n')
        .map_or(source, |(line, _)| line)
        .trim_end_matches('\r');
    let Some(raw) = first
        .strip_prefix(&prefix)
        .and_then(|rest| rest.strip_suffix(" */"))
    else {
        return Err(badRequest("插件缺少有效的文件头元数据，请使用脚手架重新构建"));
    };
    let parsed: Value =
        serde_json::from_str(raw).map_err(|_| badRequest("插件文件头元数据不是有效 JSON"))?;
    match parsed {
        Value::Object(map) => Ok(map),
        _ => Err(badRequest("插件文件头元数据必须是对象")),
    }
}

fn parseText(
    header: &Map<String, Value>,
    field: &str,
    limit: usize,
    required: bool,
) -> Result<String, Fail> {
    let Some(val) = header.get(field) else {
        if required {
            return Err(badRequest(format!(
                "插件清单的 {field} 不能为空，且必须是不超过 {limit} 个字符的字符串"
            )));
        }
        return Ok(String::new());
    };
    let Some(raw) = val.as_str() else {
        return Err(badRequest(format!(
            "插件清单的 {field} 必须是不超过 {limit} 个字符的字符串"
        )));
    };
    let units = raw.encode_utf16().count();
    let trimmed = raw.trim();
    if units > limit || (required && trimmed.is_empty()) {
        return Err(badRequest(format!(
            "插件清单的 {field} {}必须是不超过 {limit} 个字符的字符串",
            if required { "不能为空，且" } else { "" }
        )));
    }
    Ok(trimmed.to_owned())
}

fn parseHttpsUrl(header: &Map<String, Value>, field: &str) -> Result<String, Fail> {
    let raw = parseText(header, field, maxUrlLen, false)?;
    if raw.is_empty() {
        return Ok(String::new());
    }
    let parsed = Url::parse(&raw).map_err(|_| badRequest(format!("插件清单的 {field} 不是有效地址")))?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(badRequest(format!(
            "插件清单的 {field} 必须是不含账号密码的 HTTPS 地址"
        )));
    }
    Ok(parsed.to_string())
}

fn parsePositiveInt(header: &Map<String, Value>, field: &str) -> Result<u64, Fail> {
    let Some(val) = header.get(field) else {
        return Err(badRequest(format!("插件清单的 {field} 必须是正整数")));
    };
    if let Some(n) = val.as_u64()
        && n >= 1
    {
        return Ok(n);
    }
    if let Some(f) = val.as_f64()
        && f.is_finite()
        && f.fract() == 0.0
        && (1.0..=9_007_199_254_740_991.0).contains(&f)
    {
        return Ok(f as u64);
    }
    Err(badRequest(format!("插件清单的 {field} 必须是正整数")))
}

fn parseEnvironments(header: &Map<String, Value>, pluginType: &str) -> Result<Vec<String>, Fail> {
    if pluginType == "tool" || pluginType == "team" {
        if header.contains_key("environments") {
            return Err(badRequest("工具与团队不声明 environments，只在桌面后端运行"));
        }
        return Ok(vec!["desktop".to_owned()]);
    }
    let Some(val) = header.get("environments") else {
        return Ok(vec!["desktop".to_owned()]);
    };
    let Some(items) = val.as_array() else {
        return Err(badRequest("插件清单的 environments 只能包含不重复的 desktop、web"));
    };
    if items.is_empty() {
        return Err(badRequest("插件清单的 environments 只能包含不重复的 desktop、web"));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(env) = item.as_str() else {
            return Err(badRequest("插件清单的 environments 只能包含不重复的 desktop、web"));
        };
        if !matches!(env, "desktop" | "web") || !seen.insert(env) {
            return Err(badRequest("插件清单的 environments 只能包含不重复的 desktop、web"));
        }
        out.push(env.to_owned());
    }
    Ok(out)
}

fn parseCommonV1(header: &Map<String, Value>, expectedType: &str) -> Result<CommonManifest, Fail> {
    let schemaVersion = parsePositiveInt(header, "schemaVersion")?;
    if schemaVersion > 1 {
        return Err(badRequest(format!(
            "插件清单格式版本 {schemaVersion} 高于当前支持的 1，请先更新 Coda Bot"
        )));
    }
    let apiVersion = parsePositiveInt(header, "apiVersion")?;
    if apiVersion > 1 {
        return Err(badRequest(format!(
            "插件需要宿主接口版本 {apiVersion}，当前只支持 1，请先更新 Coda Bot"
        )));
    }
    if header.get("type").and_then(Value::as_str) != Some(expectedType) {
        return Err(badRequest(format!(
            "插件清单的 type 必须为 {expectedType}，与文件类型一致"
        )));
    }
    let rawVersion = header
        .get("version")
        .and_then(Value::as_str)
        .ok_or_else(|| badRequest("插件清单的 version 必须是严格 SemVer，例如 1.2.0"))?;
    let parsedSemver = parseStrictSemver(rawVersion)
        .map_err(|_| badRequest("插件清单的 version 必须是严格 SemVer，例如 1.2.0"))?;
    Ok(CommonManifest {
        schemaVersion,
        apiVersion,
        pluginType: expectedType.to_owned(),
        displayName: parseText(header, "displayName", maxDisplayNameLen, true)?,
        description: parseText(header, "description", maxDescriptionLen, false)?,
        version: parsedSemver.to_string(),
        author: parseText(header, "author", maxAuthorLen, false)?,
        repository: parseHttpsUrl(header, "repository")?,
        license: parseText(header, "license", maxLicenseLen, false)?,
        readme: parseText(header, "readme", maxReadmeLen, false)?,
        environments: parseEnvironments(header, expectedType)?,
    })
}

fn parseConfigRules(val: Option<&Value>) -> Result<Vec<Map<String, Value>>, Fail> {
    let Some(val) = val else {
        return Ok(Vec::new());
    };
    let Some(arr) = val.as_array() else {
        return Err(badRequest("配置表单规则无效"));
    };
    if arr.len() > maxConfigRulesLen {
        return Err(badRequest("配置表单规则无效"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(obj) = item.as_object() else {
            return Err(badRequest("配置表单规则无效"));
        };
        out.push(obj.clone());
    }
    Ok(out)
}

fn specificFields(header: &Map<String, Value>) -> Map<String, Value> {
    header
        .iter()
        .filter(|(k, _)| !commonKeys.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

pub(crate) fn parseNodeVersion(source: &str, name: &str) -> Option<String> {
    parseNodeMetadata(source, name).ok().map(|m| m.common.version)
}

pub(crate) fn parseExtVersion(source: &str, name: &str) -> Option<String> {
    parseExtMetadata(source, name).ok().map(|m| m.common.version)
}

pub(super) fn parseNodeMetadata(source: &str, name: &str) -> Result<NodeMetadata, Fail> {
    if !validCamelName(name) {
        return Err(badRequest("节点名称无效"));
    }
    let header = readHeaderObject(source, "codaNode")?;
    let common = parseCommonV1(&header, "node")?;
    if common.displayName.is_empty() {
        return Err(badRequest("节点清单缺少 displayName"));
    }
    let specific = specificFields(&header);
    if specific.keys().any(|k| k != "configRules") {
        return Err(badRequest("节点元数据或配置表单规则无效，请使用节点脚手架重新构建"));
    }
    let configRules = parseConfigRules(specific.get("configRules"))
        .map_err(|_| badRequest("节点元数据或配置表单规则无效，请使用节点脚手架重新构建"))?;
    Ok(NodeMetadata {
        name: name.to_owned(),
        common,
        configRules,
    })
}

fn validIcon(icon: &str) -> bool {
    if icon.encode_utf16().count() > maxIconLen {
        return false;
    }
    if icon.is_empty() {
        return true;
    }
    let lower = icon.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("data:image/") {
        let allowedPrefix = ["svg+xml", "png", "jpeg", "webp", "gif", "avif"]
            .iter()
            .any(|kind| {
                rest.strip_prefix(kind)
                    .is_some_and(|after| after.starts_with(',') || after.starts_with(';'))
            });
        if allowedPrefix && rest.contains(',') {
            return true;
        }
    }
    Url::parse(icon).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
}

pub(super) fn parseExtMetadata(source: &str, name: &str) -> Result<ExtMetadata, Fail> {
    if !validExtName(name) {
        return Err(badRequest("文件扩展名称无效"));
    }
    let header = readHeaderObject(source, "codaExt")?;
    let common = parseCommonV1(&header, "ext")?;
    let invalid = || badRequest("文件扩展元数据无效，请使用扩展脚手架重新构建，且文件名必须与扩展 ID 一致");
    if common.displayName.is_empty() {
        return Err(invalid());
    }
    let specific = specificFields(&header);
    for key in specific.keys() {
        if !matches!(
            key.as_str(),
            "id" | "extensions" | "resourceKind" | "text" | "icon" | "configRules"
        ) {
            return Err(invalid());
        }
    }
    let id = specific
        .get("id")
        .and_then(Value::as_str)
        .filter(|v| *v == name)
        .ok_or_else(invalid)?;
    let resourceKind = specific
        .get("resourceKind")
        .and_then(Value::as_str)
        .filter(|v| matches!(*v, "file" | "canvasNode"))
        .ok_or_else(invalid)?;
    let rawExts = specific
        .get("extensions")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    if rawExts.len() > maxExtensionsLen {
        return Err(invalid());
    }
    let mut seen = HashSet::new();
    let mut extensions = Vec::with_capacity(rawExts.len());
    for item in rawExts {
        let Some(ext) = item.as_str() else {
            return Err(invalid());
        };
        if ext.is_empty()
            || ext.len() > 32
            || !ext
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            || !seen.insert(ext)
        {
            return Err(invalid());
        }
        extensions.push(ext.to_owned());
    }
    if resourceKind == "file" && extensions.is_empty() {
        return Err(invalid());
    }
    let text = match specific.get("text") {
        None => None,
        Some(Value::Bool(flag)) => Some(*flag),
        Some(_) => return Err(invalid()),
    };
    let icon = match specific.get("icon") {
        None => None,
        Some(Value::String(s)) if validIcon(s) => Some(s.clone()),
        Some(_) => return Err(invalid()),
    };
    let configRules = parseConfigRules(specific.get("configRules")).map_err(|_| invalid())?;
    Ok(ExtMetadata {
        name: name.to_owned(),
        id: id.to_owned(),
        common,
        extensions,
        resourceKind: resourceKind.to_owned(),
        text,
        icon,
        configRules,
    })
}

pub(super) fn parseV1ToolMetadata(source: &str, name: &str) -> Result<V1ToolMetadata, Fail> {
    if !validCamelName(name) {
        return Err(badRequest("工具名称无效"));
    }
    let header = readHeaderObject(source, "codaTool")?;
    let common = parseCommonV1(&header, "tool")?;
    let specific = specificFields(&header);
    for key in specific.keys() {
        if !matches!(
            key.as_str(),
            "name" | "prompt" | "components" | "configComponent" | "configRules"
        ) {
            return Err(badRequest("工具元数据无效，请使用工具脚手架重新构建"));
        }
    }
    let metaName = specific
        .get("name")
        .and_then(Value::as_str)
        .filter(|v| validCamelName(v))
        .ok_or_else(|| badRequest("工具元数据无效，请使用工具脚手架重新构建"))?;
    if metaName != name {
        return Err(badRequest("工具文件名与元数据中的工具名称不一致"));
    }
    if common.description.is_empty() {
        return Err(badRequest("工具清单缺少 description"));
    }
    let prompt = match specific.get("prompt") {
        None => String::new(),
        Some(Value::String(s)) if s.encode_utf16().count() <= maxPromptLen => s.clone(),
        Some(_) => return Err(badRequest("工具元数据无效，请使用工具脚手架重新构建")),
    };
    let components = match specific.get("components") {
        None => Vec::new(),
        Some(Value::Array(arr)) if arr.len() <= maxComponentsLen => {
            let mut seen = HashSet::new();
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(s) = item.as_str().filter(|v| validComponentName(v)) else {
                    return Err(badRequest("工具元数据无效，请使用工具脚手架重新构建"));
                };
                if !seen.insert(s) {
                    return Err(badRequest("工具元数据无效，请使用工具脚手架重新构建"));
                }
                out.push(s.to_owned());
            }
            out
        }
        Some(_) => return Err(badRequest("工具元数据无效，请使用工具脚手架重新构建")),
    };
    let configComponent = match specific.get("configComponent") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(badRequest("工具元数据无效，请使用工具脚手架重新构建")),
    };
    let configRules = parseConfigRules(specific.get("configRules"))
        .map_err(|_| badRequest("工具元数据无效，请使用工具脚手架重新构建"))?;
    Ok(V1ToolMetadata {
        name: name.to_owned(),
        common,
        prompt,
        components,
        configComponent,
        configRules,
    })
}

pub(super) fn parseToolClient(source: &str) -> Result<Option<ToolClientBundle>, Fail> {
    let rest = source.split_once('\n').map_or("", |(_, tail)| tail);
    let second = rest
        .split_once('\n')
        .map_or(rest, |(line, _)| line)
        .trim_end_matches('\r');
    if !second.starts_with("/*! codaToolClient:") {
        return Ok(None);
    }
    let invalid = || badRequest("工具客户端界面格式或脚本语法无效");
    let raw = second
        .strip_prefix("/*! codaToolClient:")
        .and_then(|s| s.strip_suffix(" */"))
        .ok_or_else(invalid)?;
    let Value::Object(obj) = serde_json::from_str::<Value>(raw).map_err(|_| invalid())? else {
        return Err(invalid());
    };
    if obj.len() != 2 || !obj.contains_key("code") || !obj.contains_key("css") {
        return Err(invalid());
    }
    let code = obj
        .get("code")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(invalid)?;
    let css = obj
        .get("css")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    Ok(Some(ToolClientBundle {
        code: code.to_owned(),
        css: css.to_owned(),
    }))
}

pub(super) fn configFields(
    rules: &[Map<String, Value>],
    conditional: bool,
) -> Vec<(&Map<String, Value>, bool)> {
    let mut out = Vec::new();
    for rule in rules {
        out.push((rule, conditional));
        if let Some(children) = rule.get("children").and_then(Value::as_array) {
            let sub: Vec<&Map<String, Value>> = children.iter().filter_map(Value::as_object).collect();
            for item in sub {
                out.extend(configFieldsSingle(item, conditional));
            }
        }
        if let Some(controls) = rule.get("control").and_then(Value::as_array) {
            for control in controls {
                if let Some(branchRules) = control
                    .as_object()
                    .and_then(|obj| obj.get("rule"))
                    .and_then(Value::as_array)
                {
                    for item in branchRules.iter().filter_map(Value::as_object) {
                        out.extend(configFieldsSingle(item, true));
                    }
                }
            }
        }
    }
    out
}

fn configFieldsSingle(
    rule: &Map<String, Value>,
    conditional: bool,
) -> Vec<(&Map<String, Value>, bool)> {
    let mut out = vec![(rule, conditional)];
    if let Some(children) = rule.get("children").and_then(Value::as_array) {
        for item in children.iter().filter_map(Value::as_object) {
            out.extend(configFieldsSingle(item, conditional));
        }
    }
    if let Some(controls) = rule.get("control").and_then(Value::as_array) {
        for control in controls {
            if let Some(branchRules) = control
                .as_object()
                .and_then(|obj| obj.get("rule"))
                .and_then(Value::as_array)
            {
                for item in branchRules.iter().filter_map(Value::as_object) {
                    out.extend(configFieldsSingle(item, true));
                }
            }
        }
    }
    out
}

pub(super) fn validateNodeConfig(
    rules: &[Map<String, Value>],
    config: &Map<String, Value>,
) -> Result<Map<String, Value>, Fail> {
    let fields = configFields(rules, false);
    let mut parsed = Map::new();
    for (rule, _) in &fields {
        let Some(field) = rule.get("field").and_then(Value::as_str).filter(|s| !s.is_empty())
        else {
            continue;
        };
        let value = if let Some(v) = config.get(field) {
            Some(v.clone())
        } else {
            rule.get("value").cloned()
        };
        if let Some(v) = value {
            parsed.insert(field.to_owned(), v);
        }
    }
    for (rule, conditional) in fields {
        let required = rule.get("required").and_then(Value::as_bool) == Some(true)
            || rule
                .get("validate")
                .and_then(Value::as_array)
                .is_some_and(|arr| {
                    arr.iter().any(|v| {
                        v.as_object()
                            .and_then(|o| o.get("required"))
                            .and_then(Value::as_bool)
                            == Some(true)
                    })
                });
        if !required {
            continue;
        }
        let Some(field) = rule.get("field").and_then(Value::as_str).filter(|s| !s.is_empty())
        else {
            continue;
        };
        // ACT: 条件控件由表单决定是否提交；隐藏且未提交的字段不触发必填校验。
        if conditional && !config.contains_key(field) {
            continue;
        }
        let empty = match parsed.get(field) {
            None | Some(Value::Null) => true,
            Some(Value::String(s)) => s.trim().is_empty(),
            Some(Value::Array(arr)) => arr.is_empty(),
            _ => false,
        };
        if empty {
            let label = rule
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(field);
            return Err(badRequest(format!("请填写{label}")));
        }
    }
    Ok(parsed)
}

pub(super) fn validateExtConfig(
    rules: &[Map<String, Value>],
    config: &Map<String, Value>,
) -> Result<Map<String, Value>, Fail> {
    let parsed = validateNodeConfig(rules, config)?;
    for (rule, _) in configFields(rules, false) {
        let Some(field) = rule.get("field").and_then(Value::as_str) else {
            continue;
        };
        let Some(value) = parsed.get(field) else {
            continue;
        };
        let props = rule.get("props").and_then(Value::as_object);
        let label = rule
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(field);
        let ruleType = rule.get("type").and_then(Value::as_str).unwrap_or("");
        if ruleType == "inputNumber" {
            let Some(num) = value.as_f64().filter(|n| n.is_finite()) else {
                return Err(badRequest(format!("{label}必须为数字")));
            };
            if let Some(min) = props.and_then(|p| p.get("min")).and_then(Value::as_f64)
                && num < min
            {
                return Err(badRequest(format!("{label}不能小于{min}")));
            }
            if let Some(max) = props.and_then(|p| p.get("max")).and_then(Value::as_f64)
                && num > max
            {
                return Err(badRequest(format!("{label}不能大于{max}")));
            }
        } else if ruleType == "switch" {
            let active = props
                .and_then(|p| p.get("activeValue"))
                .cloned()
                .unwrap_or(Value::Bool(true));
            let inactive = props
                .and_then(|p| p.get("inactiveValue"))
                .cloned()
                .unwrap_or(Value::Bool(false));
            if *value != active && *value != inactive {
                return Err(badRequest(format!("{label}的开关值无效")));
            }
        }
    }
    Ok(parsed)
}

pub(super) fn commonJson(common: &CommonManifest) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("schemaVersion".into(), json!(common.schemaVersion));
    map.insert("apiVersion".into(), json!(common.apiVersion));
    map.insert("type".into(), json!(common.pluginType));
    map.insert("displayName".into(), json!(common.displayName));
    map.insert("description".into(), json!(common.description));
    map.insert("version".into(), json!(common.version));
    map.insert("author".into(), json!(common.author));
    map.insert("repository".into(), json!(common.repository));
    map.insert("license".into(), json!(common.license));
    map.insert("readme".into(), json!(common.readme));
    map.insert("environments".into(), json!(common.environments));
    map
}

pub(super) fn mapInstallerError(err: crate::plugins::InstallerError) -> Fail {
    fail(
        StatusCode::from_u16(u16::try_from(err.status).unwrap_or(500))
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        err.message,
    )
}

pub(super) fn ensureWithinLimit(bytesLen: usize, label: &str) -> Result<(), Fail> {
    if bytesLen > maxArtifactBytes {
        return Err(fail(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("{label}不能超过 20 MB"),
        ));
    }
    Ok(())
}
