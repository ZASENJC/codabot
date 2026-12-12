//! 工具与技能安装名称、节点、扩展和 v1 工具清单、工具客户端与配置表单解析。
//! 安装同步与管理路由共用，不读取磁盘、不执行插件，不裁定内置身份。
use serde_json::{Map, Value};
use std::collections::HashSet;
use url::Url;

/// 严格 SemVer 2.0.0。调用处根据清单类型给出具体错误。
pub(crate) fn strictSemver(raw: &str) -> Option<semver::Version> {
    if raw.is_empty() || raw.len() > 100 || raw.trim() != raw {
        return None;
    }
    semver::Version::parse(raw).ok()
}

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

/// 运行时已有插件和标记文件沿用旧名称规则，新安装另有长度和保留名限制。
pub(crate) fn validId(id: &str) -> bool {
    id.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub(super) const reservedPluginNames: &[&str] = &[
    "con",
    "prn",
    "aux",
    "nul",
    "conin$",
    "conout$",
    "com1",
    "com2",
    "com3",
    "com4",
    "com5",
    "com6",
    "com7",
    "com8",
    "com9",
    "lpt1",
    "lpt2",
    "lpt3",
    "lpt4",
    "lpt5",
    "lpt6",
    "lpt7",
    "lpt8",
    "lpt9",
    "constructor",
    "prototype",
    "__proto__",
];

/// 安装工具与恢复事务时还要排除保留名。清单的 validCamelName 只检查语法。
pub(crate) fn validToolId(name: &str) -> bool {
    validCamelName(name) && !reservedPluginNames.contains(&name.to_ascii_lowercase().as_str())
}

pub(crate) fn validSkillName(name: &str) -> bool {
    if name.is_empty() || name.len() > 64 {
        return false;
    }
    let bytes = name.as_bytes();
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return false;
    }
    let mut prevDash = false;
    for &b in bytes {
        if b == b'-' {
            if prevDash {
                return false;
            }
            prevDash = true;
        } else if b.is_ascii_alphanumeric() {
            prevDash = false;
        } else {
            return false;
        }
    }
    !prevDash && !reservedPluginNames.contains(&name.to_ascii_lowercase().as_str())
}

pub(crate) fn validCamelName(name: &str) -> bool {
    name.len() <= maxNameLen && validId(name)
}

pub(crate) fn validExtName(name: &str) -> bool {
    name.len() <= maxNameLen && name.strip_prefix("ext-").is_some_and(validCamelName)
}

fn validComponentName(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= maxNameLen
        && name.as_bytes()[0].is_ascii_lowercase()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[derive(Clone, Debug)]
pub(crate) struct CommonManifest {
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
pub(crate) struct NodeMetadata {
    pub name: String,
    pub common: CommonManifest,
    pub configRules: Vec<Map<String, Value>>,
}

#[derive(Clone, Debug)]
pub(crate) struct ExtMetadata {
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
pub(crate) struct V1ToolMetadata {
    pub name: String,
    pub common: CommonManifest,
    pub prompt: String,
    pub components: Vec<String>,
    pub configComponent: bool,
    pub configRules: Vec<Map<String, Value>>,
}

#[derive(Clone, Debug)]
pub(crate) struct ToolClientBundle {
    pub code: String,
    pub css: String,
}

fn readHeaderObject(source: &str, marker: &str) -> Result<Map<String, Value>, String> {
    let prefix = format!("/*! {marker}:");
    let first = source
        .split_once('\n')
        .map_or(source, |(line, _)| line)
        .trim_end_matches('\r');
    let Some(raw) = first
        .strip_prefix(&prefix)
        .and_then(|rest| rest.strip_suffix(" */"))
    else {
        return Err("插件缺少有效的文件头元数据，请使用脚手架重新构建".to_owned());
    };
    let parsed: Value =
        serde_json::from_str(raw).map_err(|_| "插件文件头元数据不是有效 JSON".to_owned())?;
    match parsed {
        Value::Object(map) => Ok(map),
        _ => Err("插件文件头元数据必须是对象".to_owned()),
    }
}

fn parseText(
    header: &Map<String, Value>,
    field: &str,
    limit: usize,
    required: bool,
) -> Result<String, String> {
    let Some(val) = header.get(field) else {
        if required {
            return Err(format!(
                "插件清单的 {field} 不能为空，且必须是不超过 {limit} 个字符的字符串"
            ));
        }
        return Ok(String::new());
    };
    let Some(raw) = val.as_str() else {
        return Err(format!(
            "插件清单的 {field} 必须是不超过 {limit} 个字符的字符串"
        ));
    };
    let units = raw.encode_utf16().count();
    let trimmed = raw.trim();
    if units > limit || (required && trimmed.is_empty()) {
        return Err(format!(
            "插件清单的 {field} {}必须是不超过 {limit} 个字符的字符串",
            if required { "不能为空，且" } else { "" }
        ));
    }
    Ok(trimmed.to_owned())
}

fn parseHttpsUrl(header: &Map<String, Value>, field: &str) -> Result<String, String> {
    let raw = parseText(header, field, maxUrlLen, false)?;
    if raw.is_empty() {
        return Ok(String::new());
    }
    let parsed = Url::parse(&raw).map_err(|_| format!("插件清单的 {field} 不是有效地址"))?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(format!(
            "插件清单的 {field} 必须是不含账号密码的 HTTPS 地址"
        ));
    }
    Ok(parsed.to_string())
}

fn parsePositiveInt(header: &Map<String, Value>, field: &str) -> Result<u64, String> {
    let Some(val) = header.get(field) else {
        return Err(format!("插件清单的 {field} 必须是正整数"));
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
    Err(format!("插件清单的 {field} 必须是正整数"))
}

fn parseEnvironments(header: &Map<String, Value>, pluginType: &str) -> Result<Vec<String>, String> {
    if pluginType == "tool" || pluginType == "team" {
        if header.contains_key("environments") {
            return Err("工具与团队不声明 environments，只在桌面后端运行".to_owned());
        }
        return Ok(vec!["desktop".to_owned()]);
    }
    let Some(val) = header.get("environments") else {
        return Ok(vec!["desktop".to_owned()]);
    };
    let Some(items) = val.as_array() else {
        return Err("插件清单的 environments 只能包含不重复的 desktop、web".to_owned());
    };
    if items.is_empty() {
        return Err("插件清单的 environments 只能包含不重复的 desktop、web".to_owned());
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(env) = item.as_str() else {
            return Err("插件清单的 environments 只能包含不重复的 desktop、web".to_owned());
        };
        if !matches!(env, "desktop" | "web") || !seen.insert(env) {
            return Err("插件清单的 environments 只能包含不重复的 desktop、web".to_owned());
        }
        out.push(env.to_owned());
    }
    Ok(out)
}

fn parseCommonV1(
    header: &Map<String, Value>,
    expectedType: &str,
) -> Result<CommonManifest, String> {
    let schemaVersion = parsePositiveInt(header, "schemaVersion")?;
    if schemaVersion > 1 {
        return Err(format!(
            "插件清单格式版本 {schemaVersion} 高于当前支持的 1，请先更新 Coda Bot"
        ));
    }
    let apiVersion = parsePositiveInt(header, "apiVersion")?;
    if apiVersion > 1 {
        return Err(format!(
            "插件需要宿主接口版本 {apiVersion}，当前只支持 1，请先更新 Coda Bot"
        ));
    }
    if header.get("type").and_then(Value::as_str) != Some(expectedType) {
        return Err(format!(
            "插件清单的 type 必须为 {expectedType}，与文件类型一致"
        ));
    }
    let rawVersion = header
        .get("version")
        .and_then(Value::as_str)
        .ok_or_else(|| "插件清单的 version 必须是严格 SemVer，例如 1.2.0".to_owned())?;
    let parsedSemver = strictSemver(rawVersion)
        .ok_or_else(|| "插件清单的 version 必须是严格 SemVer，例如 1.2.0".to_owned())?;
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

fn parseConfigRules(val: Option<&Value>) -> Result<Vec<Map<String, Value>>, String> {
    let Some(val) = val else {
        return Ok(Vec::new());
    };
    let Some(arr) = val.as_array() else {
        return Err("配置表单规则无效".to_owned());
    };
    if arr.len() > maxConfigRulesLen {
        return Err("配置表单规则无效".to_owned());
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(obj) = item.as_object() else {
            return Err("配置表单规则无效".to_owned());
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
    parseNodeMetadata(source, name)
        .ok()
        .map(|m| m.common.version)
}

pub(crate) fn parseExtVersion(source: &str, name: &str) -> Option<String> {
    parseExtMetadata(source, name)
        .ok()
        .map(|m| m.common.version)
}

pub(crate) fn parseNodeMetadata(source: &str, name: &str) -> Result<NodeMetadata, String> {
    if !validCamelName(name) {
        return Err("节点名称无效".to_owned());
    }
    let header = readHeaderObject(source, "codaNode")?;
    let common = parseCommonV1(&header, "node")?;
    if common.displayName.is_empty() {
        return Err("节点清单缺少 displayName".to_owned());
    }
    let specific = specificFields(&header);
    if specific.keys().any(|k| k != "configRules") {
        return Err("节点元数据或配置表单规则无效，请使用节点脚手架重新构建".to_owned());
    }
    let configRules = parseConfigRules(specific.get("configRules"))
        .map_err(|_| "节点元数据或配置表单规则无效，请使用节点脚手架重新构建".to_owned())?;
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

pub(crate) fn parseExtMetadata(source: &str, name: &str) -> Result<ExtMetadata, String> {
    if !validExtName(name) {
        return Err("文件扩展名称无效".to_owned());
    }
    let header = readHeaderObject(source, "codaExt")?;
    let common = parseCommonV1(&header, "ext")?;
    let invalid =
        || "文件扩展元数据无效，请使用扩展脚手架重新构建，且文件名必须与扩展 ID 一致".to_owned();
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

pub(crate) fn parseV1ToolMetadata(source: &str, name: &str) -> Result<V1ToolMetadata, String> {
    if !validCamelName(name) {
        return Err("工具名称无效".to_owned());
    }
    let header = readHeaderObject(source, "codaTool")?;
    let common = parseCommonV1(&header, "tool")?;
    let specific = specificFields(&header);
    for key in specific.keys() {
        if !matches!(
            key.as_str(),
            "name" | "prompt" | "components" | "configComponent" | "configRules"
        ) {
            return Err("工具元数据无效，请使用工具脚手架重新构建".to_owned());
        }
    }
    let metaName = specific
        .get("name")
        .and_then(Value::as_str)
        .filter(|v| validCamelName(v))
        .ok_or_else(|| "工具元数据无效，请使用工具脚手架重新构建".to_owned())?;
    if metaName != name {
        return Err("工具文件名与元数据中的工具名称不一致".to_owned());
    }
    if common.description.is_empty() {
        return Err("工具清单缺少 description".to_owned());
    }
    let prompt = match specific.get("prompt") {
        None => String::new(),
        Some(Value::String(s)) if s.encode_utf16().count() <= maxPromptLen => s.clone(),
        Some(_) => return Err("工具元数据无效，请使用工具脚手架重新构建".to_owned()),
    };
    let components = match specific.get("components") {
        None => Vec::new(),
        Some(Value::Array(arr)) if arr.len() <= maxComponentsLen => {
            let mut seen = HashSet::new();
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(s) = item.as_str().filter(|v| validComponentName(v)) else {
                    return Err("工具元数据无效，请使用工具脚手架重新构建".to_owned());
                };
                if !seen.insert(s) {
                    return Err("工具元数据无效，请使用工具脚手架重新构建".to_owned());
                }
                out.push(s.to_owned());
            }
            out
        }
        Some(_) => return Err("工具元数据无效，请使用工具脚手架重新构建".to_owned()),
    };
    let configComponent = match specific.get("configComponent") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("工具元数据无效，请使用工具脚手架重新构建".to_owned()),
    };
    let configRules = parseConfigRules(specific.get("configRules"))
        .map_err(|_| "工具元数据无效，请使用工具脚手架重新构建".to_owned())?;
    Ok(V1ToolMetadata {
        name: name.to_owned(),
        common,
        prompt,
        components,
        configComponent,
        configRules,
    })
}

pub(crate) fn parseToolClient(source: &str) -> Result<Option<ToolClientBundle>, String> {
    let rest = source.split_once('\n').map_or("", |(_, tail)| tail);
    let second = rest
        .split_once('\n')
        .map_or(rest, |(line, _)| line)
        .trim_end_matches('\r');
    if !second.starts_with("/*! codaToolClient:") {
        return Ok(None);
    }
    let invalid = || "工具客户端界面格式或脚本语法无效".to_owned();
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
    let css = obj.get("css").and_then(Value::as_str).ok_or_else(invalid)?;
    Ok(Some(ToolClientBundle {
        code: code.to_owned(),
        css: css.to_owned(),
    }))
}

fn configFields(rules: &[Map<String, Value>]) -> Vec<(&Map<String, Value>, bool)> {
    fn visit<'a>(
        rule: &'a Map<String, Value>,
        conditional: bool,
        out: &mut Vec<(&'a Map<String, Value>, bool)>,
    ) {
        out.push((rule, conditional));
        for (items, branch) in super::configRules::branches(rule.get("children"), rule.get("control")) {
            for child in items.iter().filter_map(Value::as_object) {
                visit(child, conditional || branch, out);
            }
        }
    }
    let mut out = Vec::new();
    for rule in rules {
        visit(rule, false, &mut out);
    }
    out
}

pub(crate) fn validateNodeConfig(
    rules: &[Map<String, Value>],
    config: &Map<String, Value>,
) -> Result<Map<String, Value>, String> {
    parseConfig(&configFields(rules), config)
}

fn parseConfig(
    fields: &[(&Map<String, Value>, bool)],
    config: &Map<String, Value>,
) -> Result<Map<String, Value>, String> {
    let mut parsed = Map::new();
    for (rule, _) in fields {
        let Some(field) = rule
            .get("field")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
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
    for &(rule, conditional) in fields {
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
        let Some(field) = rule
            .get("field")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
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
            return Err(format!("请填写{label}"));
        }
    }
    Ok(parsed)
}

pub(crate) fn validateExtConfig(
    rules: &[Map<String, Value>],
    config: &Map<String, Value>,
) -> Result<Map<String, Value>, String> {
    let fields = configFields(rules);
    let parsed = parseConfig(&fields, config)?;
    for (rule, _) in fields {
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
                return Err(format!("{label}必须为数字"));
            };
            if let Some(min) = props.and_then(|p| p.get("min")).and_then(Value::as_f64)
                && num < min
            {
                return Err(format!("{label}不能小于{min}"));
            }
            if let Some(max) = props.and_then(|p| p.get("max")).and_then(Value::as_f64)
                && num > max
            {
                return Err(format!("{label}不能大于{max}"));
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
                return Err(format!("{label}的开关值无效"));
            }
        }
    }
    Ok(parsed)
}
