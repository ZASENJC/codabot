//! 原生团队目录读取、校验、私有资料读写与管理（迁移自 `apps/desktop/server/src/utils/teams/{index,files,install}.ts`）。
//!
//! 同时服务 N3-C（`runTeam`/`subAgent` 描述符、本地团队打开与 `teamResources`）与 N4-G3（`/api/agents/*` 路由），
//! 保证团队目录校验、锁串行化与原子写入只有这一份实现。
use crate::{
    delegation::team::{Member, Team},
    plugins::installer::{parseStrictSemver, requireNewerVersion, unpackZip},
    routes::SettingsStore,
};
use anyhow::{Context, Result};
use coda_core::{
    credentials::{CredentialHandle, Vault, VaultError},
    storage::{FileKind, LockKind, PathKey, ScopedFiles, WriteMode, WriteQueue},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt, fs,
    io::Write as _,
    path::{Path, PathBuf},
    time::Duration,
};
use url::Url;
use uuid::Uuid;

pub const maxTeamFiles: usize = 2000;
pub const maxTeamBytes: usize = 20 * 1024 * 1024;
const installRecord: &str = ".codaInstall.json";
const lockWait: Duration = Duration::from_secs(10);
const pluginManifestVersion: i64 = 1;
const pluginApiVersion: i64 = 1;
const commonManifestKeys: &[&str] = &[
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
const staticBuiltinTeams: &[&str] = &["storyboardTeam"];

#[derive(Debug, Clone)]
pub struct TeamError {
    pub status: u16,
    pub message: String,
}

impl TeamError {
    pub fn bad(message: impl Into<String>) -> Self {
        Self {
            status: 400,
            message: message.into(),
        }
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self {
            status: 403,
            message: message.into(),
        }
    }

    pub fn notFound(message: impl Into<String>) -> Self {
        Self {
            status: 404,
            message: message.into(),
        }
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self {
            status: 409,
            message: message.into(),
        }
    }

    pub fn tooLarge(message: impl Into<String>) -> Self {
        Self {
            status: 413,
            message: message.into(),
        }
    }

    pub fn server(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

impl fmt::Display for TeamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TeamError {}

impl From<VaultError> for TeamError {
    fn from(err: VaultError) -> Self {
        Self {
            status: err.status(),
            message: match err {
                VaultError::Invalid => "A2A 凭证参数无效".into(),
                VaultError::Forbidden => "A2A 凭证绑定不匹配".into(),
                VaultError::Missing => "A2A 凭证不存在".into(),
                VaultError::TooLarge => "A2A 凭证超过长度上限".into(),
                VaultError::Busy => "安全存储正忙，请稍后重试".into(),
                VaultError::Timeout => "安全存储超时，请稍后重试".into(),
                VaultError::Unavailable => "系统安全存储不可用".into(),
            },
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamManifest {
    pub schemaVersion: i64,
    #[serde(rename = "type")]
    pub kind: String,
    pub apiVersion: i64,
    pub name: String,
    pub displayName: String,
    pub description: String,
    pub version: String,
    pub author: String,
    pub repository: String,
    pub license: String,
    pub entry: String,
    pub members: BTreeMap<String, ManifestMember>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<BTreeMap<String, Map<String, Value>>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestMember {
    pub description: String,
    pub instructions: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delegates: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub knowledge: Option<Vec<String>>,
}

fn isWindowsReservedBase(segment: &str) -> bool {
    let base = segment
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_lowercase();
    if matches!(base.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$") {
        return true;
    }
    for prefix in ["com", "lpt"] {
        if let Some(rest) = base.strip_prefix(prefix)
            && matches!(rest, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        {
            return true;
        }
    }
    false
}

/// 与 `@coda/teams-scaffold/runtime` 的 `teamNameSchema` 等价：1..=96 字符小驼峰且非保留字。
pub fn validTeamName(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && name.len() <= 96
        && chars.all(|c| c.is_ascii_alphanumeric())
        && !isWindowsReservedBase(name)
        && !matches!(
            name,
            "constructor" | "prototype" | "__proto__" | "toString" | "valueOf"
        )
}

pub fn checkTeamName(name: &str) -> Result<(), TeamError> {
    if !validTeamName(name) {
        return Err(TeamError::bad(
            "团队名称须为不超过 96 字符的小驼峰名称，且不能使用保留字",
        ));
    }
    Ok(())
}

/// 与 `utils/skills/files.ts::isSafeSegment` 一致的路径段安全规则。
pub fn isSafeSegment(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && !part
            .chars()
            .any(|c| matches!(c, '\\' | '/' | '<' | '>' | ':' | '"' | '|' | '?' | '*') || c <= '\x1f')
        && !part.ends_with(['.', ' '])
        && !isWindowsReservedBase(part)
}

/// 与 `utils/plugins/install.ts::skillPath` 一致的路径规范化（仅用于非目录文件路径）。
pub fn normalizeTeamFilePath(value: &str) -> Result<String, TeamError> {
    let mut path = value;
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    if path.is_empty()
        || path.encode_utf16().count() > 1024
        || path.split('/').any(|seg| !isSafeSegment(seg))
    {
        return Err(TeamError::bad("技能包包含不安全的文件路径"));
    }
    Ok(path.to_owned())
}

/// 与 `@coda/teams-scaffold/runtime` 的 `teamResourcePathSchema` 一致。
fn validTeamResourcePath(path: &str) -> bool {
    let len = path.encode_utf16().count();
    if len == 0 || len > 512 {
        return false;
    }
    if path.chars().any(|c| {
        matches!(c, '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
            || c <= '\x1f'
            || c == '\x7f'
    }) {
        return false;
    }
    path.split('/').all(|part| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && !part.ends_with(['.', ' '])
            && !isWindowsReservedBase(part)
    })
}

pub fn editablePath(path: &str) -> bool {
    if path == "team.json" {
        return true;
    }
    if let Some(rest) = path.strip_prefix("members/") {
        return !rest.is_empty() && rest.to_ascii_lowercase().ends_with(".md");
    }
    path.strip_prefix("skills/")
        .or_else(|| path.strip_prefix("knowledge/"))
        .is_some_and(|rest| !rest.is_empty())
}

fn isPrivateToolPath(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("tools/")?;
    let name = rest.strip_suffix(".tool.js")?;
    let mut chars = name.chars();
    let first = chars.next()?;
    (first.is_ascii_lowercase() && chars.all(|c| c.is_ascii_alphanumeric())).then_some(name)
}

fn decodeUtf8(bytes: &[u8]) -> Result<String, TeamError> {
    String::from_utf8(bytes.to_vec()).map_err(|_| {
        TeamError::bad("插件文本内容不是有效的 UTF-8 编码，请检查文件编码后重新上传")
    })
}

struct CommonManifest {
    schemaVersion: i64,
    apiVersion: i64,
    displayName: String,
    description: String,
    version: String,
    author: String,
    repository: String,
    license: String,
}

struct TeamSnapshot {
    manifest: TeamManifest,
    files: BTreeMap<String, Vec<u8>>,
    readme: String,
    enabled: bool,
}

fn parseCommonManifest(
    obj: &Map<String, Value>,
    expectedType: &str,
) -> Result<CommonManifest, TeamError> {
    let parsePosInt = |field: &str| -> Result<i64, TeamError> {
        let Some(v) = obj.get(field).and_then(Value::as_i64) else {
            return Err(TeamError::bad(format!("插件清单的 {field} 必须是正整数")));
        };
        if v < 1 || obj.get(field).is_some_and(|raw| !raw.is_i64() && !raw.is_u64()) {
            return Err(TeamError::bad(format!("插件清单的 {field} 必须是正整数")));
        }
        Ok(v)
    };
    let schemaVersion = parsePosInt("schemaVersion")?;
    if schemaVersion > pluginManifestVersion {
        return Err(TeamError::bad(format!(
            "插件清单格式版本 {schemaVersion} 高于当前支持的 {pluginManifestVersion}，请先更新 Coda Bot"
        )));
    }
    let apiVersion = parsePosInt("apiVersion")?;
    if apiVersion > pluginApiVersion {
        return Err(TeamError::bad(format!(
            "插件需要宿主接口版本 {apiVersion}，当前只支持 {pluginApiVersion}，请先更新 Coda Bot"
        )));
    }
    if obj.get("type").and_then(Value::as_str) != Some(expectedType) {
        return Err(TeamError::bad(format!(
            "插件清单的 type 必须为 {expectedType}，与文件类型一致"
        )));
    }
    let versionRaw = obj
        .get("version")
        .and_then(Value::as_str)
        .filter(|v| v.len() <= 100)
        .ok_or_else(|| TeamError::bad("插件清单的 version 必须是严格 SemVer，例如 1.2.0"))?;
    parseStrictSemver(versionRaw)
        .map_err(|_| TeamError::bad("插件清单的 version 必须是严格 SemVer，例如 1.2.0"))?;

    let parseText = |field: &str, limit: usize, required: bool| -> Result<String, TeamError> {
        let Some(raw) = obj.get(field) else {
            if required {
                return Err(TeamError::bad(format!(
                    "插件清单的 {field} 不能为空，且必须是不超过 {limit} 个字符的字符串"
                )));
            }
            return Ok(String::new());
        };
        let Some(s) = raw.as_str() else {
            return Err(TeamError::bad(format!(
                "插件清单的 {field} {}必须是不超过 {limit} 个字符的字符串",
                if required { "不能为空，且" } else { "" }
            )));
        };
        if s.encode_utf16().count() > limit || (required && s.trim().is_empty()) {
            return Err(TeamError::bad(format!(
                "插件清单的 {field} {}必须是不超过 {limit} 个字符的字符串",
                if required { "不能为空，且" } else { "" }
            )));
        }
        Ok(s.trim().to_owned())
    };

    let displayName = parseText("displayName", 100, true)?;
    let description = parseText("description", 4000, false)?;
    let author = parseText("author", 100, false)?;
    let license = parseText("license", 64, false)?;
    let _readme = parseText("readme", 200_000, false)?;
    let repositoryRaw = parseText("repository", 2048, false)?;
    let repository = if repositoryRaw.is_empty() {
        String::new()
    } else {
        let parsed = Url::parse(&repositoryRaw)
            .map_err(|_| TeamError::bad("插件清单的 repository 不是有效地址"))?;
        if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(TeamError::bad(
                "插件清单的 repository 必须是不含账号密码的 HTTPS 地址",
            ));
        }
        parsed.to_string()
    };
    if obj.contains_key("environments") {
        return Err(TeamError::bad("工具与团队不声明 environments，只在桌面后端运行"));
    }
    Ok(CommonManifest {
        schemaVersion,
        apiVersion,
        displayName,
        description,
        version: versionRaw.to_owned(),
        author,
        repository,
        license,
    })
}

fn parseNamesList(value: Option<&Value>, field: &str) -> Result<Option<Vec<String>>, TeamError> {
    let Some(raw) = value else {
        return Ok(None);
    };
    let Some(arr) = raw.as_array() else {
        return Err(TeamError::bad(format!("team.json 无效：{field} 必须是数组")));
    };
    if arr.len() > 64 {
        return Err(TeamError::bad(format!(
            "team.json 无效：{field} 最多包含 64 项"
        )));
    }
    let mut out = Vec::with_capacity(arr.len());
    let mut seen = HashSet::new();
    for item in arr {
        let Some(name) = item.as_str() else {
            return Err(TeamError::bad(format!("team.json 无效：{field} 项必须是字符串")));
        };
        if !validTeamName(name) {
            return Err(TeamError::bad(format!(
                "team.json 无效：{field} 中的名称“{name}”不符合规范"
            )));
        }
        if !seen.insert(name) {
            return Err(TeamError::bad(format!("team.json 无效：{field} 名称不能重复")));
        }
        out.push(name.to_owned());
    }
    Ok(Some(out))
}

/// 完整移植 `packages/teamScaffold/src/runtime.ts::teamSchema`。
pub fn parseTeamManifest(raw: &[u8]) -> Result<TeamManifest, TeamError> {
    let text = decodeUtf8(raw)?;
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|err| TeamError::bad(format!("team.json 无效：{err}")))?;
    let Some(obj) = parsed.as_object() else {
        return Err(TeamError::bad("team.json 无效：必须是 JSON 对象"));
    };
    let common = parseCommonManifest(obj, "team")?;
    if common.displayName.is_empty() || common.description.is_empty() {
        return Err(TeamError::bad("团队清单的 displayName 与 description 不能为空"));
    }

    // 仅允许 11 个公共字段 + teamSpecificSchema 的 4 个专属字段（strictObject）。
    for key in obj.keys() {
        if !commonManifestKeys.contains(&key.as_str())
            && !matches!(key.as_str(), "name" | "entry" | "members" | "tools")
        {
            return Err(TeamError::bad(format!("team.json 无效：不支持字段 {key}")));
        }
    }

    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| validTeamName(s))
        .ok_or_else(|| TeamError::bad("team.json 无效：name 无效"))?
        .to_owned();
    let entry = obj
        .get("entry")
        .and_then(Value::as_str)
        .filter(|s| validTeamName(s))
        .ok_or_else(|| TeamError::bad("team.json 无效：entry 无效"))?
        .to_owned();
    let membersObj = obj
        .get("members")
        .and_then(Value::as_object)
        .ok_or_else(|| TeamError::bad("team.json 无效：members 必须是对象"))?;
    if membersObj.is_empty() || membersObj.len() > 64 {
        return Err(TeamError::bad("team.json 无效：团队需要 1 至 64 位成员"));
    }

    let mut members = BTreeMap::new();
    let mut memberLower = HashSet::new();
    for (memberName, memberVal) in membersObj {
        if !validTeamName(memberName) {
            return Err(TeamError::bad(format!(
                "team.json 无效：成员名称“{memberName}”无效"
            )));
        }
        if !memberLower.insert(memberName.to_ascii_lowercase()) {
            return Err(TeamError::bad("team.json 无效：成员名称不能仅大小写不同"));
        }
        let Some(mObj) = memberVal.as_object() else {
            return Err(TeamError::bad(format!(
                "team.json 无效：成员“{memberName}”必须是对象"
            )));
        };
        for key in mObj.keys() {
            if !matches!(
                key.as_str(),
                "description" | "instructions" | "delegates" | "tools" | "skills" | "knowledge"
            ) {
                return Err(TeamError::bad(format!(
                    "team.json 无效：成员“{memberName}”不支持字段 {key}"
                )));
            }
        }
        let mDesc = mObj
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 2000)
            .ok_or_else(|| TeamError::bad("team.json 无效：成员 description 无效"))?
            .to_owned();
        let instructions = mObj
            .get("instructions")
            .and_then(Value::as_str)
            .filter(|p| validTeamResourcePath(p) && p.starts_with("members/") && p.ends_with(".md"))
            .ok_or_else(|| {
                TeamError::bad("team.json 无效：成员提示词必须位于 members/ 中，且为 Markdown 文件")
            })?
            .to_owned();
        let delegates = parseNamesList(mObj.get("delegates"), "delegates")?;
        let skills = parseNamesList(mObj.get("skills"), "skills")?;
        let memberTools = if let Some(rawTools) = mObj.get("tools") {
            let Some(arr) = rawTools.as_array() else {
                return Err(TeamError::bad("team.json 无效：tools 必须是数组"));
            };
            if arr.len() > 128 {
                return Err(TeamError::bad("team.json 无效：tools 最多包含 128 项"));
            }
            let mut out = Vec::with_capacity(arr.len());
            let mut seen = HashSet::new();
            for item in arr {
                let Some(t) = item.as_str() else {
                    return Err(TeamError::bad("team.json 无效：工具名称必须是字符串"));
                };
                let len = t.encode_utf16().count();
                if len == 0 || len > 128 {
                    return Err(TeamError::bad("team.json 无效：工具名称长度无效"));
                }
                if !seen.insert(t) {
                    return Err(TeamError::bad("team.json 无效：工具名称不能重复"));
                }
                out.push(t.to_owned());
            }
            Some(out)
        } else {
            None
        };
        let knowledge = if let Some(rawKnowledge) = mObj.get("knowledge") {
            let Some(arr) = rawKnowledge.as_array() else {
                return Err(TeamError::bad("team.json 无效：knowledge 必须是数组"));
            };
            if arr.len() > 128 {
                return Err(TeamError::bad("team.json 无效：knowledge 最多包含 128 项"));
            }
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(p) = item.as_str() else {
                    return Err(TeamError::bad("team.json 无效：knowledge 路径必须是字符串"));
                };
                if !validTeamResourcePath(p) {
                    return Err(TeamError::bad(
                        "team.json 无效：资源必须使用安全的相对路径，以 / 分隔，不能包含父目录、盘符或保留文件名",
                    ));
                }
                out.push(p.to_owned());
            }
            Some(out)
        } else {
            None
        };
        members.insert(
            memberName.clone(),
            ManifestMember {
                description: mDesc,
                instructions,
                delegates,
                tools: memberTools,
                skills,
                knowledge,
            },
        );
    }

    if !members.contains_key(&entry) {
        return Err(TeamError::bad("team.json 无效：入口成员不存在"));
    }

    // 委派目标存在性与环检测（DFS）。
    let mut visited = HashSet::new();
    let mut visiting = HashSet::new();
    fn visit(
        memberName: &str,
        members: &BTreeMap<String, ManifestMember>,
        visited: &mut HashSet<String>,
        visiting: &mut HashSet<String>,
    ) -> Result<(), TeamError> {
        if visited.contains(memberName) {
            return Ok(());
        }
        if !visiting.insert(memberName.to_owned()) {
            return Err(TeamError::bad("team.json 无效：成员委派关系不能成环"));
        }
        if let Some(delegates) = members.get(memberName).and_then(|m| m.delegates.as_ref()) {
            for target in delegates {
                if !members.contains_key(target) {
                    return Err(TeamError::bad(format!(
                        "team.json 无效：成员 {target} 不存在"
                    )));
                }
                visit(target, members, visited, visiting)?;
            }
        }
        visiting.remove(memberName);
        visited.insert(memberName.to_owned());
        Ok(())
    }
    for memberName in members.keys() {
        visit(memberName, &members, &mut visited, &mut visiting)?;
    }

    let tools = if let Some(rawTools) = obj.get("tools") {
        let Some(toolsObj) = rawTools.as_object() else {
            return Err(TeamError::bad("team.json 无效：tools 必须是对象"));
        };
        let mut map = BTreeMap::new();
        for (toolName, toolCfg) in toolsObj {
            if !validTeamName(toolName) {
                return Err(TeamError::bad(format!(
                    "team.json 无效：私有工具名称“{toolName}”无效"
                )));
            }
            let Some(cfgObj) = toolCfg.as_object() else {
                return Err(TeamError::bad(format!(
                    "team.json 无效：私有工具“{toolName}”配置必须是对象"
                )));
            };
            map.insert(toolName.clone(), cfgObj.clone());
        }
        Some(map)
    } else {
        None
    };

    Ok(TeamManifest {
        schemaVersion: common.schemaVersion,
        kind: "team".into(),
        apiVersion: common.apiVersion,
        name,
        displayName: common.displayName,
        description: common.description,
        version: common.version,
        author: common.author,
        repository: common.repository,
        license: common.license,
        entry,
        members,
        tools,
    })
}

/// 校验团队私有 v1 工具的首行元数据与可选客户端界面行（对齐 `utils/plugins/tools.ts::parseTool`）。
fn validatePrivateTool(source: &str, expectedName: &str, path: &str) -> Result<(), TeamError> {
    let mut lines = source.split('\n');
    let firstLine = lines
        .next()
        .unwrap_or("")
        .strip_suffix('\r')
        .unwrap_or_else(|| source.split('\n').next().unwrap_or(""));
    let headerJson = firstLine
        .strip_prefix("/*! codaTool:")
        .and_then(|s| s.strip_suffix(" */"))
        .ok_or_else(|| TeamError::bad("插件缺少有效的文件头元数据，请使用脚手架重新构建"))?;
    let headerVal: Value = serde_json::from_str(headerJson)
        .map_err(|_| TeamError::bad("插件文件头元数据不是有效 JSON"))?;
    let Some(headerObj) = headerVal.as_object() else {
        return Err(TeamError::bad("插件文件头元数据必须是对象"));
    };
    let common = parseCommonManifest(headerObj, "tool")?;
    if common.description.is_empty() {
        return Err(TeamError::bad("工具清单缺少 description"));
    }
    for key in headerObj.keys() {
        if !commonManifestKeys.contains(&key.as_str())
            && !matches!(
                key.as_str(),
                "name" | "prompt" | "components" | "configComponent" | "configRules"
            )
        {
            return Err(TeamError::bad("工具元数据无效，请使用工具脚手架重新构建"));
        }
    }
    if headerObj.get("name").and_then(Value::as_str) != Some(expectedName) {
        return Err(TeamError::bad("工具文件名与元数据中的工具名称不一致"));
    }
    if let Some(prompt) = headerObj.get("prompt")
        && prompt
            .as_str()
            .is_none_or(|s| s.encode_utf16().count() > 20000)
    {
        return Err(TeamError::bad("工具元数据无效，请使用工具脚手架重新构建"));
    }
    let mut hasComponents = false;
    if let Some(components) = headerObj.get("components") {
        let Some(arr) = components.as_array() else {
            return Err(TeamError::bad("工具元数据无效，请使用工具脚手架重新构建"));
        };
        if arr.len() > 100 {
            return Err(TeamError::bad("工具元数据无效，请使用工具脚手架重新构建"));
        }
        let mut seen = HashSet::new();
        for item in arr {
            let Some(c) = item.as_str() else {
                return Err(TeamError::bad("工具元数据无效，请使用工具脚手架重新构建"));
            };
            let mut chars = c.chars();
            let valid = c.len() <= 96
                && chars.next().is_some_and(|ch| ch.is_ascii_lowercase())
                && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
            if !valid || !seen.insert(c) {
                return Err(TeamError::bad("工具元数据无效，请使用工具脚手架重新构建"));
            }
        }
        hasComponents = !arr.is_empty();
    }
    let configComponent = match headerObj.get("configComponent") {
        None => false,
        Some(Value::Bool(v)) => *v,
        Some(_) => return Err(TeamError::bad("工具元数据无效，请使用工具脚手架重新构建")),
    };
    if let Some(rules) = headerObj.get("configRules")
        && rules
            .as_array()
            .is_none_or(|arr| arr.len() > 100 || arr.iter().any(|item| !item.is_object()))
    {
        return Err(TeamError::bad("工具元数据无效，请使用工具脚手架重新构建"));
    }

    let secondLine = lines.next().map(|l| l.strip_suffix('\r').unwrap_or(l));
    let mut hasClient = false;
    if let Some(line) = secondLine
        && line.starts_with("/*! codaToolClient:")
    {
        let clientJson = line
            .strip_prefix("/*! codaToolClient:")
            .and_then(|s| s.strip_suffix(" */"))
            .ok_or_else(|| TeamError::bad("工具客户端界面格式或脚本语法无效"))?;
        let clientVal: Value = serde_json::from_str(clientJson)
            .map_err(|_| TeamError::bad("工具客户端界面格式或脚本语法无效"))?;
        let Some(clientObj) = clientVal.as_object() else {
            return Err(TeamError::bad("工具客户端界面格式或脚本语法无效"));
        };
        if clientObj.len() != 2
            || clientObj
                .get("code")
                .and_then(Value::as_str)
                .is_none_or(|c| c.trim().is_empty())
            || clientObj.get("css").and_then(Value::as_str).is_none()
        {
            return Err(TeamError::bad("工具客户端界面格式或脚本语法无效"));
        }
        hasClient = true;
    }
    if (hasComponents || configComponent) && !hasClient {
        return Err(TeamError::bad("工具声明了组件但缺少客户端界面"));
    }
    // ACT: 宿主进程内不直接调用 oxc_parser 扫描不可信 v1 JS 源码（与 N2-D 进程隔离一致），
    // 此处核对首行元数据与默认导出标记；实际加载仍由运行时校验。
    let hasDefaultExport = source.contains("export default")
        || source.contains("as default")
        || source.contains("exports.default");
    if !hasDefaultExport {
        return Err(TeamError::bad(format!("私有工具语法无效或缺少默认导出：{path}")));
    }
    Ok(())
}

/// 完整移植 `utils/teams/files.ts::validateFiles` 与 `validateTeamResources`。
pub fn validateFiles(
    name: &str,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<TeamManifest, TeamError> {
    let raw = files
        .get("team.json")
        .ok_or_else(|| TeamError::bad("团队包缺少 team.json"))?;
    let manifest = parseTeamManifest(raw)?;
    if manifest.name != name {
        return Err(TeamError::bad("团队名称、目录及安装文件名必须一致"));
    }
    let mut total: usize = 0;
    let mut names: HashMap<String, String> = HashMap::new();
    for (path, bytes) in files {
        let normalized = normalizeTeamFilePath(path)?;
        let supported = editablePath(path)
            || path.eq_ignore_ascii_case("readme.md")
            || isPrivateToolPath(path).is_some();
        if normalized != *path || !supported {
            return Err(TeamError::bad(format!("团队包包含不支持的文件：{path}")));
        }
        // 全前缀大小写冲突检查（与旧 validateFiles 逐段检查一致）。
        let parts: Vec<&str> = path.split('/').collect();
        for index in 1..=parts.len() {
            let prefix = parts[..index].join("/");
            let lower = prefix.to_ascii_lowercase();
            if let Some(existing) = names.get(&lower) {
                if existing != &prefix {
                    return Err(TeamError::conflict("团队包含大小写冲突的文件路径"));
                }
            } else {
                names.insert(lower, prefix);
            }
        }
        total = total.saturating_add(bytes.len());
        if let Some(toolName) = isPrivateToolPath(path) {
            let source = decodeUtf8(bytes)?;
            validatePrivateTool(&source, toolName, path)?;
        }
    }
    if files.len() > maxTeamFiles || total > maxTeamBytes {
        return Err(TeamError::tooLarge(
            "团队包最多包含 2000 个文件，文件总大小不能超过 20 MB",
        ));
    }

    let requirePath = |target: &str, allowDirectory: bool| -> Result<(), TeamError> {
        if files.contains_key(target) {
            return Ok(());
        }
        if allowDirectory {
            let prefix = format!("{target}/");
            if files.keys().any(|entry| entry.starts_with(&prefix)) {
                return Ok(());
            }
        }
        Err(TeamError::bad(format!("团队引用的资源不存在：{target}")))
    };

    for member in manifest.members.values() {
        requirePath(&member.instructions, false)?;
        if let Some(bytes) = files.get(&member.instructions) {
            let _ = decodeUtf8(bytes)?;
        }
        if let Some(skills) = &member.skills {
            for skill in skills {
                let skillPath = format!("skills/{skill}/SKILL.md");
                requirePath(&skillPath, false)?;
                if let Some(bytes) = files.get(&skillPath) {
                    let _ = decodeUtf8(bytes)?;
                }
            }
        }
        if let Some(knowledge) = &member.knowledge {
            for item in knowledge {
                requirePath(&format!("knowledge/{item}"), true)?;
            }
        }
    }
    if let Some(tools) = &manifest.tools {
        for plugin in tools.keys() {
            requirePath(&format!("tools/{plugin}.tool.js"), false)?;
        }
    }
    Ok(manifest)
}

/// 与旧 `utils/teams/files.ts::fingerprint` 完全一致的 SHA-256 指纹。
pub fn fingerprint(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hash = Sha256::new();
    for (path, bytes) in files {
        hash.update(path.as_bytes());
        hash.update([0u8]);
        hash.update(Sha256::digest(bytes));
    }
    format!("{:x}", hash.finalize())
}

/// 在 `WriteQueue` 对 `<data>/agents` 的写锁内串行执行团队目录读写（与旧 `withTeamFiles` 一致）。
pub fn withTeamFiles<T>(
    data: &Path,
    op: impl FnOnce(&str) -> Result<T, TeamError>,
) -> Result<T, TeamError> {
    let canonicalData = fs::canonicalize(data)
        .map_err(|_| TeamError::server(500, "数据目录不可访问"))?;
    let lockKey = PathKey::resolve(&canonicalData)
        .map_err(|e| TeamError::server(e.status(), e.to_string()))?
        .joinParts(&["agents"]);
    let scope = Uuid::new_v4().to_string();
    let _guard = WriteQueue::global()
        .acquireLocal(
            std::slice::from_ref(&lockKey),
            LockKind::Write,
            false,
            Some(&scope),
            Some(lockWait),
        )
        .map_err(|e| TeamError::server(e.status(), e.to_string()))?;
    op(&scope)
}

/// 读取指定团队目录的全部文件字节（供 `GET /api/plugins/export?type=agent` 打包导出）。
pub fn exportTeamFiles(data: &Path, name: &str) -> Result<BTreeMap<String, Vec<u8>>, TeamError> {
    withTeamFiles(data, |scope| {
        readTeamFilesScoped(&data.join("agents"), name, scope)
    })
}

fn readTeamFilesScoped(
    agentsDir: &Path,
    name: &str,
    scope: &str,
) -> Result<BTreeMap<String, Vec<u8>>, TeamError> {
    checkTeamName(name)?;
    let rootMeta = fs::symlink_metadata(agentsDir).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            TeamError::notFound("团队不存在")
        } else {
            TeamError::forbidden("团队目录必须是普通目录")
        }
    })?;
    if !rootMeta.is_dir() || rootMeta.file_type().is_symlink() {
        return Err(TeamError::forbidden("团队目录必须是普通目录"));
    }
    let teamDir = agentsDir.join(name);
    let dirMeta = fs::symlink_metadata(&teamDir).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            TeamError::notFound("团队不存在")
        } else {
            TeamError::forbidden("团队目录必须是普通目录")
        }
    })?;
    if !dirMeta.is_dir() || dirMeta.file_type().is_symlink() {
        return Err(TeamError::forbidden("团队目录必须是普通目录"));
    }
    let files = ScopedFiles::openUnleasedScoped(&teamDir, scope)
        .map_err(|e| TeamError::server(e.status(), e.to_string()))?;
    let mut collected = BTreeMap::new();
    let mut lowerNames = HashSet::new();
    let mut totalBytes = 0usize;
    let mut entryCount = 0usize;

    fn collect(
        scopeFiles: &ScopedFiles,
        prefix: &str,
        collected: &mut BTreeMap<String, Vec<u8>>,
        lowerNames: &mut HashSet<String>,
        totalBytes: &mut usize,
        entryCount: &mut usize,
    ) -> Result<(), TeamError> {
        let entries = scopeFiles
            .list(prefix)
            .map_err(|e| TeamError::server(e.status(), e.to_string()))?;
        for entry in entries {
            if prefix.is_empty() && entry.name == installRecord {
                continue;
            }
            let rawRel = if prefix.is_empty() {
                entry.name.clone()
            } else {
                format!("{prefix}/{}", entry.name)
            };
            let rel = normalizeTeamFilePath(&rawRel)?;
            *entryCount += 1;
            if *entryCount > maxTeamFiles {
                return Err(TeamError::tooLarge("团队最多包含 2000 个文件和目录"));
            }
            if !lowerNames.insert(rel.to_ascii_lowercase()) {
                return Err(TeamError::bad("团队目录包含大小写冲突的路径"));
            }
            match entry.kind {
                FileKind::Directory => {
                    collect(
                        scopeFiles,
                        &rel,
                        collected,
                        lowerNames,
                        totalBytes,
                        entryCount,
                    )?;
                }
                FileKind::File => {
                    let remain = maxTeamBytes.saturating_sub(*totalBytes);
                    let bytes = scopeFiles.read(&rel, remain).map_err(|e| {
                        if e.code() == "EFBIG" {
                            TeamError::tooLarge("团队文件总大小不能超过 20 MB")
                        } else {
                            TeamError::server(e.status(), e.to_string())
                        }
                    })?;
                    *totalBytes = totalBytes.saturating_add(bytes.len());
                    if *totalBytes > maxTeamBytes {
                        return Err(TeamError::tooLarge("团队文件总大小不能超过 20 MB"));
                    }
                    collected.insert(rel, bytes);
                }
            }
        }
        Ok(())
    }

    collect(
        &files,
        "",
        &mut collected,
        &mut lowerNames,
        &mut totalBytes,
        &mut entryCount,
    )?;
    Ok(collected)
}

fn isDisabled(agentsDir: &Path, name: &str) -> Result<bool, TeamError> {
    let marker = agentsDir.join(format!("{name}.disabled"));
    match fs::symlink_metadata(&marker) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(TeamError::server(500, format!("读取团队状态失败：{err}"))),
    }
}

fn readSnapshotScoped(
    agentsDir: &Path,
    name: &str,
    scope: &str,
) -> Result<TeamSnapshot, TeamError> {
    let files = readTeamFilesScoped(agentsDir, name, scope)?;
    let manifest = validateFiles(name, &files)?;
    let readme = files
        .iter()
        .find(|(path, _)| path.eq_ignore_ascii_case("readme.md"))
        .map(|(_, bytes)| decodeUtf8(bytes))
        .transpose()?
        .unwrap_or_default();
    let enabled = !isDisabled(agentsDir, name)?;
    Ok(TeamSnapshot {
        manifest,
        files,
        readme,
        enabled,
    })
}

fn buildTeam(manifest: &TeamManifest, files: &BTreeMap<String, Vec<u8>>) -> Result<Team, TeamError> {
    let mut members = HashMap::new();
    for (memberName, item) in &manifest.members {
        let bytes = files
            .get(&item.instructions)
            .ok_or_else(|| TeamError::bad("团队成员说明文件不存在"))?;
        let mut resources = vec![item.instructions.clone()];
        if let Some(skills) = &item.skills {
            for skill in skills {
                resources.push(format!("skills/{skill}"));
            }
        }
        if let Some(knowledge) = &item.knowledge {
            for path in knowledge {
                resources.push(format!("knowledge/{path}"));
            }
        }
        members.insert(
            memberName.clone(),
            Member {
                description: item.description.clone(),
                instructions: decodeUtf8(bytes)?,
                tools: item.tools.clone(),
                delegates: item.delegates.clone().unwrap_or_default(),
                resources,
            },
        );
    }
    Ok(Team {
        name: manifest.name.clone(),
        displayName: if manifest.displayName.is_empty() {
            manifest.name.clone()
        } else {
            manifest.displayName.clone()
        },
        entry: manifest.entry.clone(),
        members,
    })
}

fn hasRemoteTeam(data: &Path, name: &str) -> bool {
    crate::desktop::readJson(data, "settings.json")
        .ok()
        .and_then(|conf| conf.get("remoteConnections")?.get(name).cloned())
        .is_some_and(|v| v.is_object())
}

/// 判断是否属于内置团队（静态内置清单 + 发行包/开发源码随包 `agents/` 目录）。
pub fn isBuiltinTeam(
    name: &str,
    bundleTools: Option<&Path>,
    protectedRoots: &[PathBuf],
) -> bool {
    if staticBuiltinTeams
        .iter()
        .any(|builtin| builtin.eq_ignore_ascii_case(name))
    {
        return true;
    }
    let mut dirs = Vec::new();
    if let Some(parent) = bundleTools.and_then(Path::parent) {
        dirs.push(parent.join("agents"));
    }
    for root in protectedRoots {
        if root.file_name().is_some_and(|n| n == "agents") {
            dirs.push(root.clone());
        } else {
            dirs.push(root.join("agents"));
            dirs.push(root.join("teams"));
        }
    }
    dirs.into_iter().any(|dir| {
        fs::read_dir(dir).ok().is_some_and(|entries| {
            entries.flatten().any(|entry| {
                entry.file_type().is_ok_and(|t| t.is_dir())
                    && entry
                        .file_name()
                        .to_str()
                        .is_some_and(|n| n.eq_ignore_ascii_case(name))
            })
        })
    })
}

/// 列出全部已启用且有效的本地团队与远端 A2A 团队摘要，用于构造 `runTeam` / `subAgent` 描述。
pub fn listEnabledTeams(data: &Path) -> Vec<Value> {
    let mut items: Vec<(String, Value)> = Vec::new();
    let agentsDir = data.join("agents");
    let _ = withTeamFiles(data, |scope| {
        if let Ok(entries) = fs::read_dir(&agentsDir) {
            for entry in entries.flatten() {
                let Ok(meta) = entry.file_type() else {
                    continue;
                };
                if !meta.is_dir() || meta.is_symlink() {
                    continue;
                }
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if !validTeamName(&name) {
                    continue;
                }
                let Ok(snap) = readSnapshotScoped(&agentsDir, &name, scope) else {
                    continue;
                };
                if !snap.enabled {
                    continue;
                }
                items.push((
                    snap.manifest.name.clone(),
                    json!({
                        "name": snap.manifest.name,
                        "description": snap.manifest.description,
                        "kind": "local"
                    }),
                ));
            }
        }
        Ok(())
    });
    if let Ok(conf) = crate::desktop::readJson(data, "settings.json")
        && let Some(remotes) = conf["remoteConnections"].as_object()
    {
        for (key, record) in remotes {
            if record["enabled"] != Value::Bool(true) {
                continue;
            }
            let name = record["name"].as_str().unwrap_or(key);
            let description = record["card"]["description"].as_str().unwrap_or_default();
            items.push((
                name.to_owned(),
                json!({
                    "name": name,
                    "description": description,
                    "kind": "remote"
                }),
            ));
        }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    items.into_iter().map(|(_, v)| v).collect()
}

/// 打开一个已启用的本地团队。若名称属于远端 A2A 团队，返回 `Ok(None)` 交由远端传输处理。
pub fn openLocalTeam(data: &Path, name: &str) -> Result<Option<Team>> {
    checkTeamName(name)?;
    if hasRemoteTeam(data, name) {
        return Ok(None);
    }
    let agentsDir = data.join("agents");
    let team = withTeamFiles(data, |scope| {
        let snap = readSnapshotScoped(&agentsDir, name, scope)?;
        if !snap.enabled {
            return Err(TeamError::bad(format!("团队 {name} 已禁用")));
        }
        buildTeam(&snap.manifest, &snap.files)
    })?;
    Ok(Some(team))
}

/// 原生执行团队成员的 `teamResources`（list/read/write），保护内置团队与成员授权边界。
/// 在 `withTeamFiles` 写锁内重读全部团队文件并执行完整 `teamSchema`/`validateFiles`、20 MB 总大小与路径大小写冲突检查。
pub fn executeTeamResources(
    data: &Path,
    bundleTools: Option<&Path>,
    protectedRoots: &[PathBuf],
    teamName: &str,
    memberName: &str,
    args: &Value,
) -> Result<Value> {
    let action = args["action"].as_str().context("无效资料操作")?;
    let agentsDir = data.join("agents");
    let result = withTeamFiles(data, |scope| {
        let snap = readSnapshotScoped(&agentsDir, teamName, scope)?;
        if !snap.enabled {
            return Err(TeamError::bad("团队已禁用"));
        }
        let team = buildTeam(&snap.manifest, &snap.files)?;
        let files = snap.files;
        let member = team
            .members
            .get(memberName)
            .ok_or_else(|| TeamError::bad("团队成员不存在"))?;
        let allowed = |path: &str| {
            member.resources.iter().any(|root| {
                path == root
                    || path
                        .strip_prefix(root)
                        .is_some_and(|tail| tail.starts_with('/'))
            })
        };
        if action == "list" {
            let list: Vec<&String> = files.keys().filter(|p| allowed(p)).collect();
            return Ok(json!({ "files": list }));
        }
        let rawPath = args["path"]
            .as_str()
            .ok_or_else(|| TeamError::bad("缺少资料路径"))?;
        let path = normalizeTeamFilePath(rawPath)?;
        if !allowed(&path) {
            return Err(TeamError::forbidden("资料不属于当前成员的授权范围"));
        }
        match action {
            "read" => {
                let bytes = files
                    .get(&path)
                    .ok_or_else(|| TeamError::notFound("团队资料不存在"))?;
                Ok(json!({ "path": path, "content": decodeUtf8(bytes)? }))
            }
            "write" => {
                if isBuiltinTeam(teamName, bundleTools, protectedRoots) {
                    return Err(TeamError::forbidden(format!(
                        "禁止修改系统内置团队“{teamName}”；如需定制或扩展，请使用新的小驼峰名称创建独立插件"
                    )));
                }
                if !editablePath(&path) {
                    return Err(TeamError::forbidden(
                        "只能编辑团队配置、成员说明、技能或知识文件",
                    ));
                }
                let content = args["content"]
                    .as_str()
                    .ok_or_else(|| TeamError::bad("写入资料需要 content"))?;
                if content.contains('\0') {
                    return Err(TeamError::bad("文件内容不能包含空字符"));
                }
                if content.len() > maxTeamBytes {
                    return Err(TeamError::tooLarge("团队文件不能超过 20 MB"));
                }
                let mut updated = files;
                updated.insert(path.clone(), content.as_bytes().to_vec());
                let _ = validateFiles(teamName, &updated)?;
                let scoped = ScopedFiles::openUnleasedScoped(&agentsDir.join(teamName), scope)
                    .map_err(|e| TeamError::server(e.status(), e.to_string()))?;
                if let Some((parent, _)) = path.rsplit_once('/')
                    && !scoped
                        .directoryExists(parent)
                        .map_err(|e| TeamError::server(e.status(), e.to_string()))?
                {
                    scoped
                        .mkdir(parent, true)
                        .map_err(|e| TeamError::server(e.status(), e.to_string()))?;
                }
                scoped
                    .write(&path, content.as_bytes(), WriteMode::Atomic, None)
                    .map_err(|e| TeamError::server(e.status(), e.to_string()))?;
                Ok(json!({ "path": path, "saved": true }))
            }
            _ => Err(TeamError::bad("无效资料操作")),
        }
    })?;
    Ok(result)
}

/// 列出全部本地团队与远端团队（供 `GET /api/agents/get` 使用），绝不返回任何远端凭据明文。
pub fn listTeams(
    data: &Path,
    settings: &SettingsStore,
    bundleTools: Option<&Path>,
    protectedRoots: &[PathBuf],
    a2aBaseUrl: &str,
) -> Result<Vec<Value>, TeamError> {
    let conf = settings
        .read()
        .map_err(|e| TeamError::server(e.status, e.message))?;
    let a2aEnabled = conf
        .get("a2a")
        .and_then(|v| v.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let agentsDir = data.join("agents");
    let mut items: Vec<(String, Value)> = Vec::new();
    withTeamFiles(data, |scope| {
        let entries = match fs::read_dir(&agentsDir) {
            Ok(iter) => iter,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(TeamError::server(500, format!("读取团队目录失败：{err}"))),
        };
        for entry in entries.flatten() {
            let Ok(fileType) = entry.file_type() else {
                continue;
            };
            if !fileType.is_dir() || fileType.is_symlink() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let builtin = isBuiltinTeam(&name, bundleTools, protectedRoots);
            match readSnapshotScoped(&agentsDir, &name, scope) {
                Ok(snap) => {
                    let manifest = snap.manifest;
                    let mut row = json!({
                        "name": manifest.name,
                        "displayName": manifest.displayName,
                        "description": manifest.description,
                        "version": manifest.version,
                        "author": manifest.author,
                        "repository": manifest.repository,
                        "license": manifest.license,
                        "readme": snap.readme,
                        "enabled": snap.enabled,
                        "loadError": "",
                        "kind": "local",
                        "builtin": builtin,
                    });
                    if snap.enabled && a2aEnabled {
                        row["cardUrl"] = json!(format!(
                            "{a2aBaseUrl}/{}/.well-known/agent-card.json",
                            manifest.name
                        ));
                    }
                    items.push((manifest.name, row));
                }
                Err(err) => {
                    let row = json!({
                        "name": name,
                        "displayName": name,
                        "description": "",
                        "version": "",
                        "author": "",
                        "repository": "",
                        "license": "",
                        "readme": "",
                        "enabled": false,
                        "loadError": err.message,
                        "kind": "local",
                        "builtin": builtin,
                    });
                    items.push((name, row));
                }
            }
        }
        Ok(())
    })?;

    if let Some(remotes) = conf.get("remoteConnections").and_then(Value::as_object) {
        for (key, record) in remotes {
            let name = record["name"].as_str().unwrap_or(key).to_owned();
            let cardUrl = record["cardUrl"].as_str().unwrap_or_default();
            let enabled = record["enabled"].as_bool().unwrap_or(false);
            let card = &record["card"];
            let row = json!({
                "name": name,
                "displayName": card["name"].as_str().unwrap_or(&name),
                "description": card["description"].as_str().unwrap_or_default(),
                "version": card["version"].as_str().unwrap_or_default(),
                "author": "",
                "repository": "",
                "license": "",
                "readme": "",
                "enabled": enabled,
                "loadError": "",
                "kind": "remote",
                "builtin": false,
                "cardUrl": cardUrl,
            });
            items.push((name, row));
        }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(items.into_iter().map(|(_, v)| v).collect())
}

/// 读取团队可编辑文件列表（供 `GET /api/agents/read` 使用）。
pub fn readEditableTeam(data: &Path, name: &str) -> Result<Value, TeamError> {
    checkTeamName(name)?;
    let agentsDir = data.join("agents");
    withTeamFiles(data, |scope| {
        let snap = readSnapshotScoped(&agentsDir, name, scope)?;
        let mut editable: Vec<(String, String)> = snap
            .files
            .into_iter()
            .filter(|(path, bytes)| editablePath(path) && !bytes.contains(&0))
            .filter_map(|(path, bytes)| String::from_utf8(bytes).ok().map(|content| (path, content)))
            .collect();
        editable.sort_by(|left, right| {
            if left.0 == "team.json" {
                std::cmp::Ordering::Less
            } else if right.0 == "team.json" {
                std::cmp::Ordering::Greater
            } else {
                left.0.cmp(&right.0)
            }
        });
        let fileList: Vec<Value> = editable
            .into_iter()
            .map(|(path, content)| json!({ "path": path, "content": content }))
            .collect();
        Ok(json!({
            "manifest": snap.manifest,
            "readme": snap.readme,
            "files": fileList,
        }))
    })
}

/// 原子保存团队单个可编辑文件（供 `PUT /api/agents/save` 使用）。
pub fn saveTeamFile(
    data: &Path,
    bundleTools: Option<&Path>,
    protectedRoots: &[PathBuf],
    name: &str,
    rawPath: &str,
    content: &str,
    guardBuiltin: bool,
) -> Result<(), TeamError> {
    checkTeamName(name)?;
    if guardBuiltin && isBuiltinTeam(name, bundleTools, protectedRoots) {
        return Err(TeamError::forbidden(format!(
            "禁止修改系统内置团队“{name}”；如需定制或扩展，请使用新的小驼峰名称创建独立插件"
        )));
    }
    let path = normalizeTeamFilePath(rawPath)?;
    if !editablePath(&path) {
        return Err(TeamError::forbidden(
            "只能编辑团队配置、成员说明、技能或知识文件",
        ));
    }
    if content.contains('\0') {
        return Err(TeamError::bad("文件内容不能包含空字符"));
    }
    if content.len() > maxTeamBytes {
        return Err(TeamError::tooLarge("团队文件不能超过 20 MB"));
    }
    let agentsDir = data.join("agents");
    withTeamFiles(data, |scope| {
        let mut files = readTeamFilesScoped(&agentsDir, name, scope)?;
        files.insert(path.clone(), content.as_bytes().to_vec());
        let _ = validateFiles(name, &files)?;
        let scoped = ScopedFiles::openUnleasedScoped(&agentsDir.join(name), scope)
            .map_err(|e| TeamError::server(e.status(), e.to_string()))?;
        if let Some((parent, _)) = path.rsplit_once('/')
            && !scoped
                .directoryExists(parent)
                .map_err(|e| TeamError::server(e.status(), e.to_string()))?
        {
            scoped
                .mkdir(parent, true)
                .map_err(|e| TeamError::server(e.status(), e.to_string()))?;
        }
        scoped
            .write(&path, content.as_bytes(), WriteMode::Atomic, None)
            .map_err(|e| TeamError::server(e.status(), e.to_string()))?;
        Ok(())
    })
}

/// 启用或停用本地团队或远端团队（供 `PUT /api/agents/setEnabled` 使用）。
pub fn setTeamEnabled(
    data: &Path,
    settings: &SettingsStore,
    name: &str,
    enabled: bool,
) -> Result<(), TeamError> {
    checkTeamName(name)?;
    let agentsDir = data.join("agents");
    withTeamFiles(data, |scope| {
        let updatedRemote = settings
            .updateIf(|map| {
                let Some(remotes) = map
                    .get_mut("remoteConnections")
                    .and_then(Value::as_object_mut)
                else {
                    return Ok((false, false));
                };
                let Some(record) = remotes.get_mut(name).and_then(Value::as_object_mut) else {
                    return Ok((false, false));
                };
                record.insert("enabled".into(), Value::Bool(enabled));
                Ok((true, true))
            })
            .map_err(|e| TeamError::server(e.status, e.message))?;
        if updatedRemote {
            return Ok(());
        }
        let files = readTeamFilesScoped(&agentsDir, name, scope)?;
        if enabled {
            let _ = validateFiles(name, &files)?;
        }
        let markerPath = agentsDir.join(format!("{name}.disabled"));
        let marker = match fs::symlink_metadata(&markerPath) {
            Ok(meta) => Some(meta),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(TeamError::server(500, format!("读取团队状态失败：{err}"))),
        };
        if let Some(ref meta) = marker
            && (!meta.is_file() || meta.file_type().is_symlink())
        {
            return Err(TeamError::conflict("团队状态文件无效"));
        }
        if enabled {
            if marker.is_some() {
                fs::remove_file(&markerPath)
                    .map_err(|e| TeamError::server(500, format!("启用团队失败：{e}")))?;
            }
        } else if marker.is_none() {
            writeExclusivePrivate(&markerPath, b"")
                .map_err(|e| TeamError::server(500, format!("停用团队失败：{e}")))?;
        }
        Ok(())
    })
}

/// 卸载本地团队或远端团队（供 `DELETE /api/agents/uninstall` 使用），同步清理钥匙串凭据。
pub fn uninstallTeam(
    data: &Path,
    settings: &SettingsStore,
    vaultProfile: &str,
    bundleTools: Option<&Path>,
    protectedRoots: &[PathBuf],
    name: &str,
    guardBuiltin: bool,
) -> Result<(), TeamError> {
    checkTeamName(name)?;
    if guardBuiltin && isBuiltinTeam(name, bundleTools, protectedRoots) {
        return Err(TeamError::forbidden(format!(
            "禁止卸载系统内置团队“{name}”；如需定制或扩展，请使用新的小驼峰名称创建独立插件"
        )));
    }
    let agentsDir = data.join("agents");
    withTeamFiles(data, |scope| {
        let removedRemote = settings
            .updateIf(|map| {
                let Some(remotes) = map
                    .get_mut("remoteConnections")
                    .and_then(Value::as_object_mut)
                else {
                    return Ok((None, false));
                };
                let Some(record) = remotes.remove(name) else {
                    return Ok((None, false));
                };
                let handle = record
                    .get("tokenHandle")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                Ok((Some(handle), true))
            })
            .map_err(|e| TeamError::server(e.status, e.message))?;
        if let Some(tokenHandle) = removedRemote {
            if let Some(rawHandle) = tokenHandle
                && let Ok(handle) = CredentialHandle::fromWire(&rawHandle)
                && let Ok(vault) = Vault::a2a(vaultProfile, name)
            {
                let _ = vault.removeA2aSecret(&handle);
            }
            return Ok(());
        }
        // 先核验目录合法且非符号链接，再整体删除。
        let _ = readTeamFilesScoped(&agentsDir, name, scope)?;
        let teamDir = agentsDir.join(name);
        fs::remove_dir_all(&teamDir)
            .map_err(|e| TeamError::server(500, format!("卸载团队失败：{e}")))?;
        let marker = agentsDir.join(format!("{name}.disabled"));
        if let Err(err) = fs::remove_file(&marker)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            return Err(TeamError::server(500, format!("清理团队状态文件失败：{err}")));
        }
        Ok(())
    })
}

/// 保存远端团队连接（供 `POST /api/agents/connect` 使用）；凭据只入 OS 钥匙串，`settings.json` 只留非机密元数据与 handle。
#[allow(clippy::too_many_arguments)]
pub fn saveRemoteTeam(
    data: &Path,
    settings: &SettingsStore,
    vaultProfile: &str,
    bundleTools: Option<&Path>,
    protectedRoots: &[PathBuf],
    name: &str,
    cardUrl: &str,
    cardOrigin: &str,
    token: Option<&str>,
    card: Value,
    guardBuiltin: bool,
) -> Result<(), TeamError> {
    checkTeamName(name)?;
    if guardBuiltin && isBuiltinTeam(name, bundleTools, protectedRoots) {
        return Err(TeamError::forbidden(format!(
            "禁止覆盖系统内置团队“{name}”；如需定制或扩展，请使用新的小驼峰名称创建独立插件"
        )));
    }
    let agentsDir = data.join("agents");
    withTeamFiles(data, |_scope| {
        let localNames: Vec<String> = match fs::read_dir(&agentsDir) {
            Ok(entries) => entries
                .flatten()
                .filter_map(|e| e.file_name().to_str().map(str::to_owned))
                .collect(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(err) => return Err(TeamError::server(500, format!("读取团队目录失败：{err}"))),
        };
        if localNames.iter().any(|item| item.eq_ignore_ascii_case(name)) {
            return Err(TeamError::conflict("已存在同名团队或远端连接"));
        }
        let existingConf = settings
            .read()
            .map_err(|e| TeamError::server(e.status, e.message))?;
        if existingConf
            .get("remoteConnections")
            .and_then(Value::as_object)
            .is_some_and(|remotes| remotes.keys().any(|k| k.eq_ignore_ascii_case(name)))
        {
            return Err(TeamError::conflict("已存在同名团队或远端连接"));
        }

        let tokenHandle = if let Some(secret) = token.filter(|s| !s.is_empty()) {
            let vault = Vault::a2a(vaultProfile, name)?;
            let handle = vault.bindA2aSecret(cardOrigin, secret)?;
            Some(handle)
        } else {
            None
        };

        let mut record = Map::new();
        record.insert("name".into(), Value::String(name.to_owned()));
        record.insert("cardUrl".into(), Value::String(cardUrl.to_owned()));
        record.insert("enabled".into(), Value::Bool(true));
        record.insert("card".into(), card);
        if let Some(ref handle) = tokenHandle {
            record.insert("tokenHandle".into(), Value::String(handle.toWire()));
            record.insert("hasToken".into(), Value::Bool(true));
        }

        let writeResult = settings.update(|map| {
            let remotes = map
                .entry("remoteConnections".to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
            if !remotes.is_object() {
                *remotes = Value::Object(Map::new());
            }
            let obj = remotes.as_object_mut().expect("object");
            if obj.keys().any(|k| k.eq_ignore_ascii_case(name)) {
                return Err(crate::routes::StoreError {
                    status: 409,
                    code: Some("EEXIST"),
                    message: "已存在同名团队或远端连接".into(),
                });
            }
            obj.insert(name.to_owned(), Value::Object(record));
            Ok(())
        });

        if let Err(err) = writeResult {
            if let Some(ref handle) = tokenHandle
                && let Ok(vault) = Vault::a2a(vaultProfile, name)
            {
                let _ = vault.removeA2aSecret(handle);
            }
            return Err(TeamError::server(err.status, err.message));
        }
        Ok(())
    })
}

/// 原子安装本地 `.agent.zip` 团队包（复用 N2-D `unpackZip` 与 `requireNewerVersion`）。
#[allow(clippy::too_many_arguments)]
pub fn installTeam(
    data: &Path,
    settings: &SettingsStore,
    bundleTools: Option<&Path>,
    protectedRoots: &[PathBuf],
    fileName: &str,
    bytes: &[u8],
    force: bool,
    guardBuiltin: bool,
) -> Result<Value, TeamError> {
    let validFileName = fileName.len() <= 128
        && fileName
            .strip_suffix(".agent.zip")
            .is_some_and(|stem| {
                let mut chars = stem.chars();
                chars.next().is_some_and(|c| c.is_ascii_lowercase())
                    && chars.all(|c| c.is_ascii_alphanumeric())
            });
    if !validFileName {
        return Err(TeamError::bad("请选择小驼峰命名的 .agent.zip 团队包"));
    }
    if bytes.is_empty() || bytes.len() > maxTeamBytes {
        return Err(TeamError::tooLarge("团队包不能为空且不能超过 20 MB"));
    }
    let name = fileName.strip_suffix(".agent.zip").unwrap_or("");
    checkTeamName(name)?;
    if guardBuiltin && isBuiltinTeam(name, bundleTools, protectedRoots) {
        return Err(TeamError::forbidden(format!(
            "禁止覆盖或改动系统内置团队“{name}”；如需定制或扩展，请使用新的小驼峰名称创建独立插件"
        )));
    }
    let archive = unpackZip(bytes, maxTeamBytes, maxTeamFiles)
        .map_err(|e| TeamError::server(e.status as u16, e.message))?;
    let prefix = if archive.contains_key("team.json") {
        String::new()
    } else {
        format!("{name}/")
    };
    let manifestKey = format!("{prefix}team.json");
    if !archive.contains_key(&manifestKey) || archive.keys().any(|p| !p.starts_with(&prefix)) {
        return Err(TeamError::bad(
            "团队包须在根目录或同名目录下包含 team.json，所有文件须位于该目录内",
        ));
    }
    let files: BTreeMap<String, Vec<u8>> = archive
        .into_iter()
        .map(|(path, content)| (path[prefix.len()..].to_owned(), content))
        .collect();
    let manifest = validateFiles(name, &files)?;

    let agentsDir = data.join("agents");
    withTeamFiles(data, |scope| {
        fs::create_dir_all(&agentsDir)
            .map_err(|e| TeamError::server(500, format!("无法创建团队目录：{e}")))?;
        let dirMeta = fs::symlink_metadata(&agentsDir)
            .map_err(|e| TeamError::server(500, format!("无法检查团队目录：{e}")))?;
        if !dirMeta.is_dir() || dirMeta.file_type().is_symlink() {
            return Err(TeamError::forbidden("团队目录必须是普通目录"));
        }
        let conf = settings
            .read()
            .map_err(|e| TeamError::server(e.status, e.message))?;
        if conf
            .get("remoteConnections")
            .and_then(Value::as_object)
            .is_some_and(|remotes| remotes.keys().any(|item| item.eq_ignore_ascii_case(name)))
        {
            return Err(TeamError::conflict("已存在同名远端团队连接"));
        }
        let existing = fs::read_dir(&agentsDir)
            .map_err(|e| TeamError::server(500, format!("无法读取团队目录：{e}")))?
            .flatten()
            .find_map(|entry| {
                let entryName = entry.file_name().to_string_lossy().into_owned();
                entryName.eq_ignore_ascii_case(name).then_some(entryName)
            });
        if let Some(ref existingName) = existing
            && existingName != name
        {
            return Err(TeamError::conflict("团队目录名称大小写冲突"));
        }
        let target = agentsDir.join(name);
        let previous = if existing.is_some() {
            Some(readTeamFilesScoped(&agentsDir, name, scope)?)
        } else {
            None
        };
        if let Some(ref prevFiles) = previous
            && !force
        {
            let recordPath = target.join(installRecord);
            let saved = fs::symlink_metadata(&recordPath)
                .ok()
                .filter(|m| m.is_file() && !m.file_type().is_symlink() && m.len() < 4096)
                .and_then(|_| fs::read_to_string(&recordPath).ok())
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                .and_then(|val| val["fingerprint"].as_str().map(str::to_owned));
            if saved.as_deref() != Some(fingerprint(prevFiles).as_str()) {
                return Err(TeamError::conflict(
                    "团队存在本地修改或缺少安装记录，请先导出备份；确定覆盖时使用开发者强制安装",
                ));
            }
            let prevVersion = validateFiles(name, prevFiles).ok().map(|m| m.version);
            requireNewerVersion(
                prevVersion.as_deref(),
                &manifest.version,
                &format!("团队“{name}”"),
            )
            .map_err(|e| TeamError::server(e.status as u16, e.message))?;
        }

        let tempDir = data.join(format!(".agentInstall-{}", Uuid::new_v4()));
        let staged = tempDir.join("new");
        let backup = tempDir.join("previous");
        let mut preserveBackup = false;

        let outcome = (|| -> Result<(), TeamError> {
            fs::create_dir_all(&staged)
                .map_err(|e| TeamError::server(500, format!("无法创建团队暂存目录：{e}")))?;
            for (rel, content) in &files {
                let dest = staged.join(rel);
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| TeamError::server(500, format!("写入团队暂存文件失败：{e}")))?;
                }
                writeExclusivePrivate(&dest, content)
                    .map_err(|e| TeamError::server(500, format!("写入团队暂存文件失败：{e}")))?;
            }
            let recordBytes =
                serde_json::to_vec(&json!({ "fingerprint": fingerprint(&files) }))
                    .map_err(|e| TeamError::server(500, format!("生成安装记录失败：{e}")))?;
            writeExclusivePrivate(&staged.join(installRecord), &recordBytes)
                .map_err(|e| TeamError::server(500, format!("写入安装记录失败：{e}")))?;

            if previous.is_some() {
                fs::rename(&target, &backup)
                    .map_err(|e| TeamError::server(500, format!("备份旧版团队失败：{e}")))?;
            }
            if let Err(err) = fs::rename(&staged, &target) {
                if previous.is_some()
                    && let Err(restoreErr) = fs::rename(&backup, &target)
                {
                    preserveBackup = true;
                    return Err(TeamError::server(
                        500,
                        format!(
                            "团队更新失败，旧版保留在 {}，请恢复后重试（{err}; {restoreErr}）",
                            backup.display()
                        ),
                    ));
                }
                return Err(TeamError::server(500, format!("替换团队目录失败：{err}")));
            }
            Ok(())
        })();

        if !preserveBackup {
            let _ = fs::remove_dir_all(&tempDir);
        }
        outcome?;
        Ok(json!({ "name": name }))
    })
}

fn writeExclusivePrivate(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
