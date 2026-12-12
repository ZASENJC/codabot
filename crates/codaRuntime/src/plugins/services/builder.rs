//! `pluginBuilder` 原生服务（3 个动作：`inspect`、`build`、`install`，归属 N2-D）。
//! 直接在 Rust 宿主内编译生成可加载的 v2 工具插件（`schemaVersion: 2, apiVersion: 2, backend: "esm"`）
//! 与流程技能包（`SKILL.md` + `.skill.zip`），共用 N1 `WorkspaceFiles` 读写工作区与原生安装器落盘。
mod skill;
mod tool;

use super::{
    WorkspaceAccess,
    common::{badRequest, byStatus, failure, forbidden, upstream},
    turn::CallScope,
};
use crate::{
    approval::CapabilityConfirmer,
    files::{FilePolicy, WorkspaceFiles},
    plugins::{
        PluginRuntime,
        builtin::isRemoved,
        compiler, grant,
        installer::{
            self, ExportedToolInfo, InstallToolRequest, InstallerError, ToolInstallation,
            builtinSkillNames, containsRedactedPlaceholder, isBuiltinSkill,
            isReservedHostToolName, maxArtifactBytes, parseSkillFrontmatter, parseStrictSemver,
            requireNewerVersion, reservedHostToolNames, validSkillName, validToolId,
        },
        manifest,
    },
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use coda_contracts::{HostCapabilities, HostFailure};
use coda_kernel::embedded::CancellationToken;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::{Arc, LazyLock},
};
use url::Url;

const requiredChapters: &[&str] = &[
    "清单与标识",
    "功能职责",
    "接口与能力",
    "配置规则",
    "运行环境与边界",
    "构建与开发",
    "仓库与许可",
];

const allowedKeys: &[&str] = &[
    "kind",
    "name",
    "displayName",
    "description",
    "version",
    "author",
    "repository",
    "license",
    "code",
    "files",
    "prompt",
    "configRules",
    "capabilities",
    "readme",
    "instructions",
    "references",
    "install",
    "skillScope",
    "force",
    "config",
];

static secretFieldRe: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:api.?key|access.?token|refresh.?token|password|secret|authorization|cookie)$|^token$")
        .expect("static regex")
});

fn mapInstallerError(err: InstallerError) -> HostFailure {
    byStatus(err.status, err.message)
}

fn mapCompilerError(err: compiler::CompilerError) -> HostFailure {
    byStatus(err.status, err.message)
}

fn wrapResult(details: Value) -> Value {
    json!({
        "content": [{ "type": "text", "text": details.to_string() }],
        "details": details,
    })
}

fn optionalStr<'a>(args: &'a Map<String, Value>, key: &str, maxChars: usize) -> Result<Option<&'a str>, HostFailure> {
    let Some(val) = args.get(key) else {
        return Ok(None);
    };
    let Some(text) = val.as_str() else {
        return Err(badRequest(format!("{key} 必须是字符串")));
    };
    if text.encode_utf16().count() > maxChars {
        return Err(badRequest(format!("{key} 不能超过 {maxChars} 个字符")));
    }
    Ok(Some(text))
}

fn optionalBool(args: &Map<String, Value>, key: &str) -> Result<Option<bool>, HostFailure> {
    let Some(val) = args.get(key) else {
        return Ok(None);
    };
    val.as_bool()
        .map(Some)
        .ok_or_else(|| badRequest(format!("{key} 必须是布尔值")))
}

fn validateHttpsRepository(raw: Option<&str>) -> Result<Option<String>, HostFailure> {
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if text.len() > 2048 {
        return Err(badRequest("repository 长度不能超过 2048 字符"));
    }
    let parsed = Url::parse(text).map_err(|_| badRequest("repository 不是有效的 URL"))?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(badRequest("repository 必须是不含账号密码的 https:// 地址"));
    }
    Ok(Some(parsed.as_str().to_owned()))
}

fn camelSegment(seg: &str) -> bool {
    seg.len() <= 64 && validToolId(seg)
}

fn normalizeExtraFiles(
    raw: Option<&Value>,
    rootPrefix: &str,
) -> Result<BTreeMap<String, String>, HostFailure> {
    let Some(val) = raw else {
        return Ok(BTreeMap::new());
    };
    let Some(obj) = val.as_object() else {
        return Err(badRequest(format!("{rootPrefix} 附加文件必须是键值对象")));
    };
    let maxCount = if rootPrefix == "src" { 32 } else { 64 };
    if obj.len() > maxCount {
        return Err(badRequest(format!(
            "{rootPrefix}/ 附加文件最多支持 {maxCount} 个"
        )));
    }
    let mut seenLower = BTreeSet::new();
    let mut out = BTreeMap::new();
    for (rawKey, contentVal) in obj {
        let Some(content) = contentVal.as_str() else {
            return Err(badRequest(format!("附加文件 {rawKey} 内容必须是字符串")));
        };
        if content.encode_utf16().count() > 200_000 {
            return Err(badRequest(format!("附加文件 {rawKey} 超过 200000 字符上限")));
        }
        let cleaned = rawKey.replace('\\', "/");
        let mut trimmed = cleaned.trim();
        while let Some(rest) = trimmed.strip_prefix("./") {
            trimmed = rest;
        }
        let withPrefix = if trimmed.starts_with(&format!("{rootPrefix}/")) {
            trimmed.to_owned()
        } else {
            format!("{rootPrefix}/{trimmed}")
        };
        let segments: Vec<&str> = withPrefix.split('/').collect();
        if segments.len() < 2 || segments.len() > 7 || segments[0] != rootPrefix {
            return Err(badRequest(format!(
                "附加文件路径必须位于 {rootPrefix}/ 内且层级不超过 6 层：{rawKey}"
            )));
        }
        for folder in &segments[1..segments.len() - 1] {
            if !camelSegment(folder) {
                return Err(badRequest(format!(
                    "文件夹名称必须使用小驼峰命名且不能用保留字：{rawKey}"
                )));
            }
        }
        let leaf = segments[segments.len() - 1];
        let Some((stem, ext)) = leaf.split_once('.') else {
            return Err(badRequest(format!("附加文件缺少扩展名：{rawKey}")));
        };
        let validExt = if rootPrefix == "src" {
            matches!(ext, "ts" | "js" | "json")
        } else {
            matches!(ext, "md" | "txt" | "json" | "csv")
        };
        if !validExt || !camelSegment(stem) {
            return Err(badRequest(if rootPrefix == "src" {
                format!("源码文件名必须使用小驼峰并以 .ts/.js/.json 结尾：{rawKey}")
            } else {
                format!("参考资料文件名必须使用小驼峰并以 .md/.txt/.json/.csv 结尾：{rawKey}")
            }));
        }
        if withPrefix.eq_ignore_ascii_case("src/index.ts") {
            return Err(badRequest(
                "主入口请通过 code 参数提供，不要在 files 中重复传入 src/index.ts",
            ));
        }
        if leaf.eq_ignore_ascii_case("skill.md") || leaf.eq_ignore_ascii_case(".codaorder.json") {
            return Err(badRequest(format!("不能使用保留文件名：{rawKey}")));
        }
        let lower = withPrefix.to_ascii_lowercase();
        if !seenLower.insert(lower) {
            return Err(badRequest(format!(
                "附加文件路径重复或仅大小写不同：{withPrefix}"
            )));
        }
        out.insert(withPrefix, content.to_owned());
    }
    Ok(out)
}

fn validateConfigRules(raw: Option<&Value>) -> Result<Vec<Value>, HostFailure> {
    let Some(val) = raw else {
        return Ok(Vec::new());
    };
    let Some(items) = val.as_array() else {
        return Err(badRequest("configRules 必须是数组"));
    };
    if items.len() > 100 {
        return Err(badRequest("configRules 最多包含 100 项"));
    }
    if containsRedactedPlaceholder(val) {
        return Err(badRequest("configRules 默认值不能包含 [REDACTED] 占位符"));
    }
    let mut fields = BTreeSet::new();
    fn visit(items: &[Value], fields: &mut BTreeSet<String>) -> Result<(), HostFailure> {
        for item in items {
            let Some(rule) = item.as_object() else {
                return Err(badRequest("configRules 每项必须是纯 JSON 对象"));
            };
            let validType = rule
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if !validType {
                return Err(badRequest(
                    "configRules 每项必须包含非空控件类型 type（如 input、inputNumber、switch、select）",
                ));
            }
            if let Some(fieldVal) = rule.get("field") {
                let Some(field) = fieldVal.as_str() else {
                    return Err(badRequest("configRules.field 必须是字符串"));
                };
                if field.len() > 64 || !validToolId(field) {
                    return Err(badRequest(format!(
                        "configRules 字段名 field 必须是不超过 64 字符的小驼峰名称：{field}"
                    )));
                }
                if !fields.insert(field.to_owned()) {
                    return Err(badRequest(format!("configRules 包含重复的字段名：{field}")));
                }
                let hasTitle = rule
                    .get("title")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty());
                if !hasTitle {
                    return Err(badRequest(format!(
                        "configRules 字段“{field}”必须提供非空标题 title"
                    )));
                }
                if secretFieldRe.is_match(field) {
                    let markedSensitive = rule.get("sensitive") == Some(&Value::Bool(true))
                        || rule
                            .get("props")
                            .and_then(Value::as_object)
                            .and_then(|p| p.get("type"))
                            .and_then(Value::as_str)
                            == Some("password");
                    if !markedSensitive {
                        return Err(badRequest(format!(
                            "敏感配置字段“{field}”必须标记 sensitive: true 或设置 props: {{ type: \"password\", showPassword: true }}"
                        )));
                    }
                }
            }
            for (items, _) in crate::plugins::configRules::branches(
                rule.get("children"),
                rule.get("control"),
            ) {
                visit(items, fields)?;
            }
        }
        Ok(())
    }
    visit(items, &mut fields)?;
    Ok(items.clone())
}

fn redactSavedConfig(config: &Map<String, Value>, configRules: &[Value]) -> Value {
    let mut sensitiveFields = BTreeSet::new();
    for item in configRules {
        if let Some(rule) = item.as_object()
            && let Some(field) = rule.get("field").and_then(Value::as_str)
        {
            let marked = rule.get("sensitive") == Some(&Value::Bool(true))
                || rule
                    .get("props")
                    .and_then(Value::as_object)
                    .and_then(|p| p.get("type"))
                    .and_then(Value::as_str)
                    == Some("password")
                || secretFieldRe.is_match(field);
            if marked {
                sensitiveFields.insert(field.to_owned());
            }
        }
    }
    let mut out = Map::new();
    for (k, v) in config {
        if sensitiveFields.contains(k) {
            out.insert(k.clone(), json!("[REDACTED]"));
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

fn listWorkspaceFilesTree(
    files: &WorkspaceFiles,
    policy: &FilePolicy,
    dir: &str,
    cancel: &CancellationToken,
) -> (Vec<String>, Vec<String>) {
    let mut foundFiles = Vec::new();
    let mut foundDirs = Vec::new();
    let Ok(Value::Array(entries)) = files.executeWorkspaceFiles(
        &json!({ "action": "list", "path": dir }),
        policy,
        cancel,
    ) else {
        return (foundFiles, foundDirs);
    };
    for entry in entries {
        let Some(name) = entry.get("name").and_then(Value::as_str) else {
            continue;
        };
        let child = format!("{dir}/{name}");
        match entry.get("type").and_then(Value::as_str) {
            Some("directory") => {
                let (subFiles, subDirs) = listWorkspaceFilesTree(files, policy, &child, cancel);
                foundFiles.extend(subFiles);
                foundDirs.extend(subDirs);
                foundDirs.push(child);
            }
            Some("file") => foundFiles.push(child),
            _ => {}
        }
    }
    (foundFiles, foundDirs)
}

fn syncWorkspaceSubtree(
    access: &WorkspaceAccess,
    subRoot: &str,
    entries: &BTreeMap<String, Vec<u8>>,
    cancel: &CancellationToken,
) -> Result<(), HostFailure> {
    let current = (access.policy)().map_err(|e| upstream(e.to_string()))?;
    let policy = current.asPolicy();
    let (oldFiles, oldDirs) = listWorkspaceFilesTree(&access.files, &policy, subRoot, cancel);
    let expectedLower: BTreeSet<String> = entries.keys().map(|k| k.to_ascii_lowercase()).collect();
    for oldFile in oldFiles {
        if !expectedLower.contains(&oldFile.to_ascii_lowercase()) {
            let _ = access.files.executeWorkspaceFiles(
                &json!({ "action": "remove", "path": oldFile, "recursive": false }),
                &policy,
                cancel,
            );
        }
    }
    for oldDir in oldDirs {
        if let Ok(Value::Array(rem)) = access.files.executeWorkspaceFiles(
            &json!({ "action": "list", "path": oldDir }),
            &policy,
            cancel,
        ) && rem.is_empty()
        {
            let _ = access.files.executeWorkspaceFiles(
                &json!({ "action": "remove", "path": oldDir, "recursive": false }),
                &policy,
                cancel,
            );
        }
    }
    access
        .files
        .executeWorkspaceFiles(
            &json!({ "action": "mkdir", "path": subRoot, "recursive": true }),
            &policy,
            cancel,
        )
        .map_err(upstream)?;
    for (relPath, bytes) in entries {
        if let Some((parent, _)) = relPath.rsplit_once('/') {
            access
                .files
                .executeWorkspaceFiles(
                    &json!({ "action": "mkdir", "path": parent, "recursive": true }),
                    &policy,
                    cancel,
                )
                .map_err(upstream)?;
        }
        access
            .files
            .executeWorkspaceFiles(
                &json!({
                    "action": "writeBinary",
                    "path": relPath,
                    "base64": STANDARD.encode(bytes),
                    "exclusive": false,
                }),
                &policy,
                cancel,
            )
            .map_err(upstream)?;
    }
    Ok(())
}

fn installWorkspaceSkill(
    access: &WorkspaceAccess,
    name: &str,
    version: &str,
    mainContent: &str,
    references: &BTreeMap<String, String>,
    force: bool,
    cancel: &CancellationToken,
) -> Result<(), HostFailure> {
    let current = (access.policy)().map_err(|e| upstream(e.to_string()))?;
    let policy = current.asPolicy();
    access
        .files
        .executeWorkspaceFiles(
            &json!({ "action": "mkdir", "path": "skill", "recursive": true }),
            &policy,
            cancel,
        )
        .map_err(upstream)?;
    let existing = access
        .files
        .executeWorkspaceFiles(&json!({ "action": "list", "path": "skill" }), &policy, cancel)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let matched = existing.iter().find_map(|item| {
        let entryName = item.get("name")?.as_str()?;
        entryName
            .eq_ignore_ascii_case(name)
            .then(|| entryName.to_owned())
    });
    if let Some(ref existingName) = matched {
        if existingName != name {
            return Err(byStatus(
                409,
                format!("工作区技能目录“{existingName}”与“{name}”大小写冲突"),
            ));
        }
        if !force {
            let prevVer = access
                .files
                .readWorkspaceFile(&format!("skill/{name}/SKILL.md"), maxArtifactBytes)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .and_then(|text| parseSkillFrontmatter(&text).ok())
                .and_then(|(fm, _)| {
                    fm.get("metadata")
                        .and_then(Value::as_object)
                        .and_then(|m| m.get("version"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                });
            requireNewerVersion(prevVer.as_deref(), version, &format!("工作区技能“{name}”"))
                .map_err(mapInstallerError)?;
        }
    }
    let mut filesMap = BTreeMap::new();
    filesMap.insert(
        format!("skill/{name}/SKILL.md"),
        mainContent.as_bytes().to_vec(),
    );
    for (rel, content) in references {
        filesMap.insert(format!("skill/{name}/{rel}"), content.as_bytes().to_vec());
    }
    syncWorkspaceSubtree(access, &format!("skill/{name}"), &filesMap, cancel)
}

fn inspectAction(
    scope: &BuilderContext<'_>,
    args: &Map<String, Value>,
) -> Result<Value, HostFailure> {
    let Some(access) = scope.workspaceAccess.cloned() else {
        return Err(forbidden("当前宿主回合未开放插件构建工作区"));
    };
    let kind = optionalStr(args, "kind", 32)?;
    if let Some(k) = kind
        && !matches!(k, "tool" | "skill")
    {
        return Err(badRequest("kind 必须是 \"tool\" 或 \"skill\""));
    }
    let name = optionalStr(args, "name", 96)?.map(str::trim);
    if let Some(n) = name
        && !validToolId(n)
    {
        return Err(badRequest("插件 name 必须为不超过 96 字符的小驼峰"));
    }

    let cfg = scope.runtime.config();
    let dataRoot = &cfg.dataRoot;
    let builtinTools = ToolInstallation::forRuntime(scope.runtime).reservedToolNames();
    let builtinSkills: BTreeSet<String> = builtinSkillNames(
        cfg.productBundle.as_deref(),
        cfg.builtinDir.as_deref(),
    )
    .into_iter()
    .map(|s| s.to_ascii_lowercase())
    .collect();

    let mut installedToolsMap: BTreeMap<String, Value> = BTreeMap::new();
    for &plugin in cfg.builtins.all() {
        let toolName = plugin.id();
        if matches!(isRemoved(dataRoot, toolName), Ok(true)) {
            continue;
        }
        let enabled = cfg.builtins.isEnabled(dataRoot, toolName);
        installedToolsMap.insert(
            toolName.to_owned(),
            json!({
                "name": toolName,
                "displayName": plugin.displayName(),
                "version": plugin.version(),
                "format": "native",
                "builtin": true,
                "enabled": enabled,
            }),
        );
    }
    for (folder, formatLabel) in [("tools", "v1"), ("toolsV2", "v2")] {
        let dir = dataRoot.join(folder);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let fileName = entry.file_name().to_string_lossy().into_owned();
            let Some(toolName) = fileName.strip_suffix(".tool.js") else {
                continue;
            };
            if !validToolId(toolName) || cfg.builtins.contains(toolName) {
                continue;
            }
            let disabled = dir.join(format!("{toolName}.disabled")).exists()
                || dataRoot
                    .join("tools")
                    .join(format!("{toolName}.disabled"))
                    .exists();
            let (displayName, version, loadError) = match fs::read(&path) {
                Ok(bytes) => {
                    if let Ok(parsed) = manifest::parse(toolName, &bytes) {
                        (
                            parsed.manifest.display_name.as_str().to_owned(),
                            parsed.manifest.version.as_str().to_owned(),
                            None,
                        )
                    } else {
                        let text = String::from_utf8_lossy(&bytes);
                        let first = text.lines().next().unwrap_or("").trim_end_matches('\r');
                        let header = first
                            .strip_prefix("/*! codaTool:")
                            .and_then(|s| s.strip_suffix(" */"))
                            .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
                        match header {
                            Some(v) => (
                                v.get("displayName")
                                    .and_then(Value::as_str)
                                    .unwrap_or(toolName)
                                    .to_owned(),
                                v.get("version")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_owned(),
                                None,
                            ),
                            None => (toolName.to_owned(), String::new(), Some("清单无效".to_owned())),
                        }
                    }
                }
                Err(_) => (
                    toolName.to_owned(),
                    String::new(),
                    Some("文件无法读取".to_owned()),
                ),
            };
            let mut item = json!({
                "name": toolName,
                "displayName": displayName,
                "version": version,
                "format": formatLabel,
                "builtin": builtinTools.contains(&toolName.to_ascii_lowercase()),
                "enabled": !disabled,
            });
            if let Some(err) = loadError {
                item["loadError"] = json!(err);
            }
            installedToolsMap.insert(toolName.to_owned(), item);
        }
    }

    let mut installedSkills = Vec::new();
    let disabledSkills: BTreeSet<String> = fs::read(dataRoot.join("settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.get("disabledSkills").and_then(Value::as_array).cloned())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    if let Ok(entries) = fs::read_dir(dataRoot.join("skills")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let dirName = entry.file_name().to_string_lossy().into_owned();
            if dirName.starts_with('.') {
                continue;
            }
            if let Ok(md) = fs::read_to_string(path.join("SKILL.md"))
                && let Ok((fm, _)) = parseSkillFrontmatter(&md)
            {
                let skillName = fm
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&dirName)
                    .to_owned();
                let meta = fm.get("metadata").and_then(Value::as_object);
                let displayName = meta
                    .and_then(|m| m.get("displayName"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&skillName)
                    .to_owned();
                let version = meta
                    .and_then(|m| m.get("version"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                installedSkills.push(json!({
                    "name": skillName,
                    "displayName": displayName,
                    "version": version,
                    "scope": "global",
                    "builtin": builtinSkills.contains(&skillName.to_ascii_lowercase()),
                    "enabled": !disabledSkills.contains(&skillName),
                }));
            }
        }
    }

    let current = (access.policy)().map_err(|e| upstream(e.to_string()))?;
    let policy = current.asPolicy();

    if let Ok(Value::Array(wsSkills)) = access.files.executeWorkspaceFiles(
        &json!({ "action": "list", "path": "skill" }),
        &policy,
        scope.cancel,
    ) {
        for entry in wsSkills {
            if entry.get("type").and_then(Value::as_str) != Some("directory") {
                continue;
            }
            let Some(skillName) = entry.get("name").and_then(Value::as_str) else {
                continue;
            };
            if access
                .files
                .readWorkspaceFile(&format!("skill/{skillName}/SKILL.md"), maxArtifactBytes)
                .is_ok()
            {
                installedSkills.push(json!({
                    "name": skillName,
                    "displayName": skillName,
                    "version": "",
                    "scope": "workspace",
                    "builtin": false,
                    "enabled": true,
                }));
            }
        }
    }

    let mut workspacePlugins = Vec::new();
    if let Ok(Value::Array(entries)) = access.files.executeWorkspaceFiles(
        &json!({ "action": "list", "path": "plugins" }),
        &policy,
        scope.cancel,
    ) {
        let mut dirs: Vec<String> = entries
            .into_iter()
            .filter(|e| e.get("type").and_then(Value::as_str) == Some("directory"))
            .filter_map(|e| e.get("name").and_then(Value::as_str).map(str::to_owned))
            .collect();
        dirs.sort();
        for entryName in dirs {
            let folder = format!("plugins/{entryName}");
            let toolArtifact = format!("{folder}/{entryName}.tool.js");
            let skillArtifact = format!("{folder}/{entryName}.skill.zip");
            if let Ok(bytes) = access.files.readWorkspaceFile(&toolArtifact, maxArtifactBytes) {
                if kind.is_some_and(|k| k != "tool") {
                    continue;
                }
                let (displayName, version) = manifest::parse(&entryName, &bytes)
                    .map(|p| {
                        (
                            p.manifest.display_name.as_str().to_owned(),
                            p.manifest.version.as_str().to_owned(),
                        )
                    })
                    .unwrap_or_else(|_| (entryName.clone(), String::new()));
                workspacePlugins.push(json!({
                    "name": entryName,
                    "kind": "tool",
                    "displayName": displayName,
                    "version": version,
                    "sourceDir": folder,
                    "artifactPath": toolArtifact,
                }));
            } else if let Ok(bytes) =
                access
                    .files
                    .readWorkspaceFile(&format!("{folder}/SKILL.md"), maxArtifactBytes)
            {
                if kind.is_some_and(|k| k != "skill") {
                    continue;
                }
                let text = String::from_utf8_lossy(&bytes);
                let meta = parseSkillFrontmatter(&text)
                    .ok()
                    .and_then(|(fm, _)| fm.get("metadata").and_then(Value::as_object).cloned());
                let displayName = meta
                    .as_ref()
                    .and_then(|m| m.get("displayName"))
                    .and_then(Value::as_str)
                    .unwrap_or(&entryName)
                    .to_owned();
                let version = meta
                    .as_ref()
                    .and_then(|m| m.get("version"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                workspacePlugins.push(json!({
                    "name": entryName,
                    "kind": "skill",
                    "displayName": displayName,
                    "version": version,
                    "sourceDir": folder,
                    "artifactPath": skillArtifact,
                }));
            }
        }
    }

    let mut details = json!({
        "action": "inspect",
        "workspacePlugins": workspacePlugins,
    });
    if let Some(targetName) = name {
        let folder = format!("plugins/{targetName}");
        let (filesList, _) = listWorkspaceFilesTree(&access.files, &policy, &folder, scope.cancel);
        let selected = if filesList.is_empty() {
            Value::Null
        } else {
            let mut contents = Map::new();
            for filePath in filesList {
                if filePath.ends_with(".tool.js") || filePath.ends_with(".zip") {
                    continue;
                }
                if let Ok(bytes) = access.files.readWorkspaceFile(&filePath, 200_000)
                    && let Ok(text) = String::from_utf8(bytes)
                {
                    let rel = filePath
                        .strip_prefix(&format!("{folder}/"))
                        .unwrap_or(&filePath);
                    contents.insert(rel.to_owned(), Value::String(text));
                }
            }
            json!({
                "name": targetName,
                "sourceDir": folder,
                "files": contents,
            })
        };
        details["selectedPlugin"] = selected;
    }
    if kind != Some("skill") {
        details["installedTools"] =
            Value::Array(installedToolsMap.into_values().collect());
        details["reservedToolNames"] = json!(reservedHostToolNames().into_iter().collect::<Vec<_>>());
    }
    if kind != Some("tool") {
        details["installedSkills"] = Value::Array(installedSkills);
    }
    Ok(wrapResult(details))
}

/// 工具与技能使用同一份已校验的包信息。直接借用输入里的文本，只保留规范化后的版本和仓库地址。
struct BuildPackage<'a> {
    name: &'a str,
    displayName: &'a str,
    description: &'a str,
    version: String,
    author: &'a str,
    repository: Option<String>,
    license: &'a str,
    install: bool,
    force: bool,
    sourceDir: String,
}

impl<'a> BuildPackage<'a> {
    fn parse(name: &'a str, args: &'a Map<String, Value>) -> Result<Self, HostFailure> {
        let displayName = optionalStr(args, "displayName", 100)?
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| badRequest("build 需要提供插件显示名称 displayName"))?;
        let description = optionalStr(args, "description", 4000)?
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| badRequest("build 需要提供功能说明 description"))?;
        let rawVersion = optionalStr(args, "version", 64)?
            .map(str::trim)
            .unwrap_or("0.1.0");
        let version = parseStrictSemver(rawVersion)
            .map_err(mapInstallerError)?
            .to_string();
        let author = optionalStr(args, "author", 100)?
            .map(str::trim)
            .unwrap_or("");
        let repository = validateHttpsRepository(optionalStr(args, "repository", 2048)?)?;
        let license = optionalStr(args, "license", 64)?
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("MIT");
        let install = optionalBool(args, "install")?.unwrap_or(false);
        let force = optionalBool(args, "force")?.unwrap_or(false);
        let sourceDir = format!("plugins/{name}");
        Ok(Self {
            name,
            displayName,
            description,
            version,
            author,
            repository,
            license,
            install,
            force,
            sourceDir,
        })
    }

    async fn writeSources(
        &self,
        access: &WorkspaceAccess,
        entries: BTreeMap<String, Vec<u8>>,
        cancel: &CancellationToken,
        interrupted: &'static str,
    ) -> Result<(), HostFailure> {
        let access = access.clone();
        let root = self.sourceDir.clone();
        let cancel = cancel.clone();
        tokio::task::spawn_blocking(move || syncWorkspaceSubtree(&access, &root, &entries, &cancel))
            .await
            .map_err(|_| upstream(interrupted))?
    }
}

async fn buildAction(
    scope: &BuilderContext<'_>,
    args: &Map<String, Value>,
) -> Result<Value, HostFailure> {
    let Some(access) = scope.workspaceAccess else {
        return Err(forbidden("当前宿主回合未开放插件构建工作区"));
    };
    let kind = optionalStr(args, "kind", 32)?
        .ok_or_else(|| badRequest("请提供插件类型 kind（\"tool\" 或 \"skill\"）"))?;
    if !matches!(kind, "tool" | "skill") {
        return Err(badRequest("kind 必须是 \"tool\" 或 \"skill\""));
    }
    let name = optionalStr(args, "name", 96)?
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| badRequest("请提供小驼峰插件名称 name"))?;
    let cfg = scope.runtime.config();
    let installation = ToolInstallation::forRuntime(scope.runtime);
    if kind == "tool" {
        if !validToolId(name) {
            return Err(badRequest(
                "工具名称必须是不超过 96 字符的小驼峰且不能使用保留字",
            ));
        }
        if installation.isReservedTool(name) {
            return Err(forbidden(format!(
                "禁止改动或覆盖系统内置工具插件“{name}”；如需定制请使用新的小驼峰名称"
            )));
        }
        if isReservedHostToolName(name) {
            return Err(badRequest(format!(
                "工具插件标识“{name}”与系统内置或宿主保留工具名冲突，请换用其他小驼峰名称"
            )));
        }
    } else {
        if !validSkillName(name) || !validToolId(name) {
            return Err(badRequest(
                "技能名称必须是不超过 64 字符的小驼峰且不能使用保留字",
            ));
        }
        if isBuiltinSkill(
            cfg.productBundle.as_deref(),
            cfg.builtinDir.as_deref(),
            name,
        ) {
            return Err(forbidden(format!(
                "禁止改动或覆盖系统内置技能“{name}”；如需定制请使用新的小驼峰名称"
            )));
        }
    }

    let package = BuildPackage::parse(name, args)?;
    if kind == "tool" {
        package.buildTool(scope, access, args, installation).await
    } else {
        package.buildSkill(scope, access, args).await
    }
}

async fn installAction(
    scope: &BuilderContext<'_>,
    args: Map<String, Value>,
) -> Result<Value, HostFailure> {
    let Some(access) = scope.workspaceAccess.cloned() else {
        return Err(forbidden("当前宿主回合未开放插件安装工作区"));
    };
    let kind = optionalStr(&args, "kind", 32)?
        .ok_or_else(|| badRequest("请提供插件类型 kind（\"tool\" 或 \"skill\"）"))?
        .to_owned();
    if !matches!(kind.as_str(), "tool" | "skill") {
        return Err(badRequest("kind 必须是 \"tool\" 或 \"skill\""));
    }
    let name = optionalStr(&args, "name", 96)?
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| badRequest("请提供小驼峰插件名称 name"))?
        .to_owned();
    let force = optionalBool(&args, "force")?.unwrap_or(false);
    let cfg = scope.runtime.config();
    let sourceDir = format!("plugins/{name}");

    if kind == "tool" {
        if !scope.isOwner || scope.restricted {
            return Err(forbidden("只有主人可以在本机安装工具插件"));
        }
        if !validToolId(&name) {
            return Err(badRequest("工具名称无效"));
        }
        let installation = ToolInstallation::forRuntime(scope.runtime);
        if installation.isReservedTool(&name) {
            return Err(forbidden(format!("禁止覆盖系统内置工具插件“{name}”")));
        }
        if isReservedHostToolName(&name) {
            return Err(badRequest(format!(
                "工具插件标识“{name}”与系统内置或宿主保留工具名冲突，请换用其他小驼峰名称"
            )));
        }
        let artifactPath = format!("{sourceDir}/{name}.tool.js");
        let files = access.files.clone();
        let artPathClone = artifactPath.clone();
        let bytes = tokio::task::spawn_blocking(move || {
            files.readWorkspaceFile(&artPathClone, maxArtifactBytes)
        })
        .await
        .map_err(|_| upstream("读取工作区工具包被中断"))?
        .map_err(|_| {
            badRequest(format!(
                "工作区尚未构建该工具产物：{artifactPath}，请先调用 action=\"build\""
            ))
        })?;
        let source = String::from_utf8(bytes)
            .map_err(|_| badRequest("工作区工具产物不是有效的 UTF-8 文本"))?;
        let parsed = manifest::parse(&name, source.as_bytes()).map_err(badRequest)?;
        let requestedCapabilities: HostCapabilities = match args.get("capabilities") {
            Some(val) => serde_json::from_value(val.clone())
                .map_err(|_| badRequest("capabilities 不是有效的 v2 HostCapabilities 结构"))?,
            None => parsed.manifest.capabilities.clone(),
        };
        grant::validateUserCapabilities(&parsed.manifest.capabilities).map_err(forbidden)?;
        grant::validateUserCapabilities(&requestedCapabilities).map_err(forbidden)?;
        let effectiveCapabilities =
            grant::intersectCapabilities(&parsed.manifest.capabilities, &requestedCapabilities);
        let confirmer = scope
            .capabilityConfirmer
            .ok_or_else(|| forbidden("当前宿主回合未提供主人能力确认通道"))?;
        let ownerApproval = confirmer
            .confirm(&name, &effectiveCapabilities, scope.cancel)
            .await
            .map_err(forbidden)?;
        let initialConfig = match args.get("config") {
            Some(Value::Object(map)) => Some(map.clone()),
            Some(_) => return Err(badRequest("config 必须是对象")),
            None => None,
        };
        let outcome = installer::installToolV2(
            installation,
            InstallToolRequest {
                name: name.clone(),
                source,
                force,
                guardBuiltin: true,
                initialConfig,
                approvedCapabilities: effectiveCapabilities,
                ownerApproval,
                sourceLabel: format!("workspace:{artifactPath}"),
            },
            scope.cancel,
        )
        .await
        .map_err(mapInstallerError)?;

        let configRulesJson: Vec<Value> = parsed
            .manifest
            .config_rules
            .iter()
            .map(|entry| {
                Value::Object(
                    entry
                        .iter()
                        .map(|(k, v)| (k.clone(), v.0.clone()))
                        .collect(),
                )
            })
            .collect();
        let mut details = json!({
            "action": "install",
            "kind": "tool",
            "format": "v2",
            "name": name,
            "sourceDir": sourceDir,
            "docPath": format!("{sourceDir}/readme.md"),
            "artifactPath": artifactPath,
            "installed": true,
            "enabled": true,
            "version": outcome.version,
            "sha256": outcome.sha256,
            "exportedTools": outcome.exportedTools,
            "grantedCapabilities": outcome.grantedCapabilities,
            "activationNote": "v2 工具插件已安装并启用，从下一条消息起即可直接调用。",
        });
        if let Some(saved) = outcome.savedConfig {
            details["savedConfig"] = redactSavedConfig(&saved, &configRulesJson);
        }
        return Ok(wrapResult(details));
    }

    // kind == "skill"
    if !validSkillName(&name) {
        return Err(badRequest("技能名称无效"));
    }
    if isBuiltinSkill(cfg.productBundle.as_deref(), cfg.builtinDir.as_deref(), &name) {
        return Err(forbidden(format!("禁止覆盖系统内置技能“{name}”")));
    }
    let skillScope = optionalStr(&args, "skillScope", 16)?.unwrap_or("global");
    if !matches!(skillScope, "global" | "workspace") {
        return Err(badRequest("skillScope 必须是 \"global\" 或 \"workspace\""));
    }
    let artifactPath = format!("{sourceDir}/{name}.skill.zip");
    let files = access.files.clone();
    let artPathClone = artifactPath.clone();
    let zipBytes = tokio::task::spawn_blocking(move || {
        files.readWorkspaceFile(&artPathClone, maxArtifactBytes)
    })
    .await
    .map_err(|_| upstream("读取工作区技能包被中断"))?
    .map_err(|_| {
        badRequest(format!(
            "工作区尚未构建该技能包：{artifactPath}，请先调用 action=\"build\""
        ))
    })?;

    let version = if skillScope == "workspace" {
        let unpacked =
            installer::unpackZip(&zipBytes, maxArtifactBytes, installer::maxArchiveEntries)
                .map_err(mapInstallerError)?;
        let manifestEntry = unpacked
            .keys()
            .find(|p| p.as_str() == "SKILL.md" || p.ends_with("/SKILL.md"))
            .cloned()
            .ok_or_else(|| badRequest("技能压缩包缺少 SKILL.md"))?;
        let prefix = &manifestEntry[..manifestEntry.len() - "SKILL.md".len()];
        let mainText = String::from_utf8(unpacked[&manifestEntry].clone())
            .map_err(|_| badRequest("SKILL.md 不是有效 UTF-8"))?;
        let (fm, _) = parseSkillFrontmatter(&mainText).map_err(mapInstallerError)?;
        let version = fm
            .get("metadata")
            .and_then(Value::as_object)
            .and_then(|m| m.get("version"))
            .and_then(Value::as_str)
            .ok_or_else(|| badRequest("SKILL.md 缺少有效版本号"))?
            .to_owned();
        let mut refs = BTreeMap::new();
        for (entryPath, content) in &unpacked {
            if entryPath == &manifestEntry {
                continue;
            }
            let rel = &entryPath[prefix.len()..];
            if !rel.starts_with("references/") {
                return Err(badRequest(format!("技能附属资料必须放在 references/ 下：{rel}")));
            }
            let text = String::from_utf8(content.clone())
                .map_err(|_| badRequest(format!("技能文件不是有效 UTF-8：{rel}")))?;
            refs.insert(rel.to_owned(), text);
        }
        let accessClone = access.clone();
        let skillName = name.clone();
        let verClone = version.clone();
        let cancel = scope.cancel.clone();
        tokio::task::spawn_blocking(move || {
            installWorkspaceSkill(
                &accessClone,
                &skillName,
                &verClone,
                &mainText,
                &refs,
                force,
                &cancel,
            )
        })
        .await
        .map_err(|_| upstream("工作区技能安装被中断"))??;
        version
    } else {
        if !scope.isOwner {
            return Err(forbidden("只有主人可以在本机安装全局技能插件"));
        }
        let dataRoot = cfg.dataRoot.clone();
        let productBundle = cfg.productBundle.clone();
        let builtinDir = cfg.builtinDir.clone();
        let fileName = format!("{name}.zip");
        let cancel = scope.cancel.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            installer::installGlobalSkill(
                &dataRoot,
                productBundle.as_deref(),
                builtinDir.as_deref(),
                &fileName,
                &zipBytes,
                force,
                true,
                &cancel,
            )
        })
        .await
        .map_err(|_| upstream("全局技能安装被中断"))?
        .map_err(mapInstallerError)?;
        outcome.version
    };

    let details = json!({
        "action": "install",
        "kind": "skill",
        "name": name,
        "sourceDir": sourceDir,
        "docPath": format!("{sourceDir}/SKILL.md"),
        "artifactPath": artifactPath,
        "installed": true,
        "enabled": true,
        "skillScope": skillScope,
        "version": version,
        "activationNote": "技能已安装启用，当前会话立即生效。",
    });
    Ok(wrapResult(details))
}

pub(crate) struct BuilderContext<'a> {
    pub workspaceAccess: Option<&'a WorkspaceAccess>,
    pub runtime: &'a Arc<PluginRuntime>,
    pub isOwner: bool,
    pub restricted: bool,
    pub capabilityConfirmer: Option<&'a CapabilityConfirmer>,
    pub cancel: &'a CancellationToken,
}

pub(crate) async fn executeNative(
    scope: &BuilderContext<'_>,
    action: &str,
    args: Map<String, Value>,
) -> Result<Value, HostFailure> {
    if scope.restricted {
        return Err(forbidden("受限回合未开放插件构建器服务"));
    }
    if scope.cancel.is_cancelled() {
        return Err(failure(409, "CANCELLED", "服务调用已取消"));
    }
    for key in args.keys() {
        if !allowedKeys.contains(&key.as_str()) {
            return Err(badRequest(format!("pluginBuilder 不接受字段 {key}")));
        }
    }
    match action {
        "inspect" => inspectAction(scope, &args),
        "build" => buildAction(scope, &args).await,
        "install" => installAction(scope, args).await,
        _ => Err(forbidden("未知的插件构建器操作")),
    }
}

pub(super) async fn execute(
    scope: &CallScope,
    action: &str,
    args: Map<String, Value>,
) -> Result<Value, HostFailure> {
    let ctx = BuilderContext {
        workspaceAccess: scope.workspaceAccess.as_ref(),
        runtime: &scope.runtime,
        isOwner: scope.isOwner,
        restricted: scope.restricted,
        capabilityConfirmer: Some(&scope.capabilityConfirmer),
        cancel: &scope.cancel,
    };
    executeNative(&ctx, action, args).await
}
