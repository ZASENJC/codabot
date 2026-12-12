//! 原生插件安装器（N2-D）：
//! - v2 工具包安装、升级、卸载、离线安装、远端安装与内置 v2 同步；
//! - 技能包（`.md` / `.zip` / `.tar` / `.tar.gz` / `.tgz`）限量安全解包与安装；
//! - 严格 SemVer 2.0.0 版本回退拒绝（非强制安装必须严格高于现有版本）；
//! - 原子目录替换 + 事务日志（`.staging/<id>.journal.json`），安装中止或升级中断后重启自动恢复旧版本；
//! - 非内置包的安装时主人能力授权记录（`grants.json`，精确绑定 SHA-256 与版本号）。
use super::{
    PluginRuntime, compiler,
    grant::{self, OwnerApproval},
    manifest,
    services::outbound,
};
use crate::routes::SettingsStore;
use coda_contracts::{HostCapabilities, PluginManifestV2};
use coda_core::storage::{FileKind, LockKind, PathKey, ScopedFiles, WriteQueue};
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::{Cancellation, PluginHost, PluginSession};
use flate2::{
    Compression,
    read::{DeflateDecoder, GzDecoder},
    write::DeflateEncoder,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Weak},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use url::Url;
use uuid::Uuid;

pub(crate) const maxArtifactBytes: usize = 20 * 1024 * 1024;
pub(crate) const maxArchiveEntries: usize = 2000;
const lockWait: Duration = Duration::from_secs(10);
const remoteTimeout: Duration = Duration::from_secs(30);
const maxRedirects: usize = 5;

/// 按工具名分桶的进程内异步串行门：统一串行化同一工具的 `install`/`save`/`setEnabled`/`uninstall`，
/// 避免 `save` 与 `uninstall` 并发写回已删配置或启停交错，且不与 `WriteQueue` 产生跨 scope 重入冲突。
static toolOpLocks: LazyLock<parking_lot::Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(|| parking_lot::Mutex::new(HashMap::new()));

pub(crate) async fn lockTool(name: &str) -> tokio::sync::OwnedMutexGuard<()> {
    let mutex = {
        let mut map = toolOpLocks.lock();
        map.retain(|_, v| v.strong_count() > 0);
        if let Some(existing) = map.get(name).and_then(Weak::upgrade) {
            existing
        } else {
            let fresh = Arc::new(tokio::sync::Mutex::new(()));
            map.insert(name.to_owned(), Arc::downgrade(&fresh));
            fresh
        }
    };
    mutex.lock_owned().await
}

pub(crate) const staticBuiltinTools: &[&str] = &[
    "files",
    "documents",
    "workspace",
    "harnessRemote",
    "askUser",
    "canvas",
    "webSearch",
    "webFetch",
    "browser",
    "ffmpeg",
    "mediaGeneration",
    "skillOperator",
    "pluginBuilder",
    "fishPet",
    "biliEyes",
    "mailbox",
    "qqOfficial",
    "qqOnebot",
    // 2026-12-08 随全局素材库移除的内置工具，保留名称，避免自定义插件接手旧的绑定、停用标记与 toolData 配置。
    "assetOperator",
];

pub(crate) const staticBuiltinSkills: &[&str] = &[
    "canvas",
    "episodeWorkflow",
    "memoryImport",
    "workflow",
];
const coreBotTools: &[&str] = &["files", "documents", "askUser", "canvas", "pluginBuilder"];

const reservedPluginNames: &[&str] = &[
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

#[derive(Debug, Clone)]
pub struct InstallerError {
    pub status: i64,
    pub message: String,
}

impl InstallerError {
    pub(crate) fn bad(message: impl Into<String>) -> Self {
        Self {
            status: 400,
            message: message.into(),
        }
    }

    pub(crate) fn forbidden(message: impl Into<String>) -> Self {
        Self {
            status: 403,
            message: message.into(),
        }
    }

    pub(crate) fn conflict(message: impl Into<String>) -> Self {
        Self {
            status: 409,
            message: message.into(),
        }
    }

    pub(crate) fn tooLarge(message: impl Into<String>) -> Self {
        Self {
            status: 413,
            message: message.into(),
        }
    }

    pub(crate) fn gateway(status: i64, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for InstallerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for InstallerError {}

impl From<compiler::CompilerError> for InstallerError {
    fn from(value: compiler::CompilerError) -> Self {
        Self {
            status: value.status,
            message: value.message,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedToolInfo {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug)]
pub struct DryRunOutcome {
    pub manifest: PluginManifestV2,
    pub exportedTools: Vec<ExportedToolInfo>,
    pub effectiveConfig: Map<String, Value>,
    pub nextSavedConfig: Option<Map<String, Value>>,
}

#[derive(Clone, Debug)]
pub struct InstallToolRequest {
    pub name: String,
    pub source: String,
    pub force: bool,
    pub guardBuiltin: bool,
    pub initialConfig: Option<Map<String, Value>>,
    pub approvedCapabilities: HostCapabilities,
    pub ownerApproval: OwnerApproval,
    pub sourceLabel: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallToolOutcome {
    pub name: String,
    pub version: String,
    pub sha256: String,
    pub exportedTools: Vec<ExportedToolInfo>,
    pub grantedCapabilities: HostCapabilities,
    pub savedConfig: Option<Map<String, Value>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PackageMeta {
    name: String,
    version: String,
    sha256: String,
    source: String,
    installedAtMs: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpgradeJournal {
    id: String,
    kind: String,
    phase: String,
    stagingDir: String,
    backupDir: String,
    targetDir: String,
    hadPrevious: bool,
    previousSha256: Option<String>,
    newSha256: String,
    #[serde(default)]
    previousGrant: Option<grant::GrantRecord>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct BundledEntry {
    hash: String,
}

fn nowMs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

pub(crate) fn sha256Hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn validToolId(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name.bytes().all(|b| b.is_ascii_alphanumeric())
        && !reservedPluginNames.contains(&name.to_ascii_lowercase().as_str())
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

/// 严格 SemVer 2.0.0 解析。
pub(crate) fn parseStrictSemver(raw: &str) -> Result<semver::Version, InstallerError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 100 || trimmed != raw {
        return Err(InstallerError::bad(
            "版本号必须是严格 SemVer 2.0.0（例如 0.1.0）",
        ));
    }
    semver::Version::parse(trimmed)
        .map_err(|_| InstallerError::bad("版本号必须是严格 SemVer 2.0.0（例如 0.1.0）"))
}

/// 非强制安装时必须严格高于现有版本，明确拒绝同版本覆盖与版本回退。
pub(crate) fn requireNewerVersion(
    current: Option<&str>,
    incoming: &str,
    label: &str,
) -> Result<(), InstallerError> {
    let installed = current
        .map(str::trim)
        .and_then(|v| parseStrictSemver(v).ok());
    let next = parseStrictSemver(incoming.trim()).ok();
    let (Some(installed), Some(next)) = (installed, next) else {
        return Err(InstallerError::conflict(format!(
            "{label}已安装，但现有或待安装版本缺失或无效，无法判断更新顺序；如需覆盖请使用强制安装"
        )));
    };
    if next <= installed {
        return Err(InstallerError::conflict(format!(
            "{label}已安装版本 {installed}，待安装版本 {next} 不高于现有版本，拒绝版本回退或同版本覆盖；如需强制覆盖请显式启用 force"
        )));
    }
    Ok(())
}

pub(crate) fn builtinToolNames(
    dataRoot: &Path,
    productBundle: Option<&Path>,
    builtinDir: Option<&Path>,
) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = staticBuiltinTools
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    names.extend(
        crate::builtinTools::BuiltinToolRegistry::all()
            .iter()
            .map(|p| p.id().to_owned()),
    );
    for root in [productBundle, builtinDir].into_iter().flatten() {
        if let Ok(files) = ScopedFiles::openUnleased(root)
            && let Ok(entries) = files.list("")
        {
            for entry in entries {
                if entry.kind == FileKind::File
                    && let Some(id) = entry.name.strip_suffix(".tool.js")
                {
                    names.insert(id.to_owned());
                }
            }
        }
    }
    for folder in ["tools", "toolsV2"] {
        let dir = dataRoot.join(folder);
        if let Ok(files) = ScopedFiles::openUnleased(&dir)
            && let Ok(bytes) = files.read("bundled.json", 2 * 1024 * 1024)
            && let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&bytes)
        {
            names.extend(map.keys().cloned());
        }
    }
    names
}

pub(crate) fn builtinSkillNames(
    productBundle: Option<&Path>,
    builtinDir: Option<&Path>,
) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = staticBuiltinSkills
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    for candidate in [productBundle, builtinDir].into_iter().flatten() {
        if let Some(parent) = candidate.parent() {
            for sub in [parent.join("skills"), parent.join("../packages/skills")] {
                if let Ok(files) = ScopedFiles::openUnleased(&sub)
                    && let Ok(entries) = files.list("")
                {
                    for entry in entries {
                        if entry.kind == FileKind::Directory {
                            names.insert(entry.name);
                        }
                    }
                }
            }
        }
    }
    names
}

pub(crate) fn isBuiltinTool(
    dataRoot: &Path,
    productBundle: Option<&Path>,
    builtinDir: Option<&Path>,
    name: &str,
) -> bool {
    builtinToolNames(dataRoot, productBundle, builtinDir)
        .iter()
        .any(|item| item.eq_ignore_ascii_case(name))
}

pub(crate) fn isBuiltinSkill(
    productBundle: Option<&Path>,
    builtinDir: Option<&Path>,
    name: &str,
) -> bool {
    builtinSkillNames(productBundle, builtinDir)
        .iter()
        .any(|item| item.eq_ignore_ascii_case(name))
}

pub(crate) fn reservedHostToolNames() -> BTreeSet<String> {
    let names = [
        // 内置工具插件导出的工具
        "read",
        "write",
        "edit",
        "ls",
        "glob",
        "grep",
        "downloadImage",
        "askUser",
        "getCanvas",
        "findCanvasNodes",
        "getCanvasNodes",
        "getCanvasEdges",
        "getNodeTools",
        "addCanvas",
        "switchCanvas",
        "renameCanvas",
        "addNode",
        "deleteNodes",
        "moveNodes",
        "renameNodes",
        "connectNodes",
        "deleteEdges",
        "selectNodes",
        "arrangeCanvas",
        "fitCanvas",
        "nodeTools",
        "web_search",
        "webSearch",
        "web_fetch",
        "webFetch",
        "browser",
        "ffmpeg",
        "ffprobe",
        "transcribeAudio",
        "listMediaModels",
        "getMediaStatus",
        "generateImage",
        "generateVideo",
        "generateAudio",
        "generateMusic",
        "getMusicStatus",
        "recoverMusic",
        "stopMusic",
        "musicWorks",
        "listMusicWorks",
        "getMusicConnection",
        "resolveMusicBilibili",
        "extractMusicBilibili",
        "createMusicUpload",
        "sendMusicUpload",
        "getMusicUpload",
        "removeMusicUpload",
        "skillOperator",
        "pluginBuilder",
        "fishPet",
        "biliEyes",
        "mailbox",
        "qqOfficial",
        // 2026-12-08 随全局素材库移除的内置工具，保留名称，避免自定义插件接手旧的绑定、停用标记与 toolData 配置。
        "assetOperator",
        // 宿主与 Bot 保留工具
        "bash",
        "bashOutput",
        "bashStop",
        "runtimeInfo",
        "workspaceFiles",
        "getDocument",
        "openDocument",
        "writeDocument",
        "switchPanel",
        "listProjects",
        "openInHarness",
        "openInScience",
        "openScienceProject",
        "workspaceList",
        "workspaceOverview",
        "workspaceSearch",
        "workspaceDocList",
        "workspaceDocRead",
        "workspaceDocRevisions",
        "workspaceKbSearch",
        "workspaceKbProposals",
        "workspaceTodoList",
        "workspaceSurveyList",
        "workspaceSurveyRead",
        "workspaceSurveySummary",
        "workspaceSurveyResponses",
        "workspaceSurveyExportCsv",
        "workspaceAttachmentRead",
        "workspaceMemberList",
        "workspaceCacheSync",
        "workspaceDocDraft",
        "workspaceDocSave",
        "workspaceDocLock",
        "workspaceDocVerify",
        "workspaceSpaceUpsert",
        "workspaceKbPropose",
        "workspaceTodoUpsert",
        "workspaceSurveyUpsert",
        "workspaceSurveyValidity",
        "workspaceDocDelete",
        "workspaceDocRestore",
        "workspaceDocShare",
        "workspaceTodoDelete",
        "workspaceSurveyImportCsv",
        "workspaceAttachmentUpload",
        "workspaceCfPreflight",
        "workspaceCfDeploy",
        "openInWorkspace",
        "vpsListSessions",
        "vpsTerminalOpen",
        "vpsTerminalTakeover",
        "vpsTerminalSnapshot",
        "vpsTerminalSend",
        "vpsTerminalWait",
        "vpsAgentTranscript",
        "vpsExec",
        "vpsHostConnect",
        "vpsFilesList",
        "vpsFileRead",
        "vpsFilesTransfer",
        "vpsFilesMkdir",
        "vpsFilesDelete",
        "vpsPortsList",
        "vpsPortForward",
        "vpsGitReview",
        "vpsSyncStatus",
        "vpsSyncDetail",
        "vpsSyncHandoff",
        "vpsSyncControl",
        "vpsSyncResolve",
        "vpsWorktreeOpen",
        "vpsWorktreeArchive",
        "literatureSearch",
        "literatureFeed",
        "zoteroLibrary",
        "listScienceProjects",
        "createScienceProject",
        "scienceKnowledge",
        "scienceManuscript",
        "runScienceFigure",
        "scienceOcrWorkflow",
        "workbench",
        "runTeam",
        "runAgent",
        "subAgent",
        "report",
        "delegate",
        "requestInput",
        "memory",
        "otherAgentMemory",
        "loadTools",
        "teamResources",
        "codaNotice",
        "codaGrantRequest",
        "listBots",
        "readBotChat",
        "messageBot",
        "replyInGroup",
        "interruptGroupMember",
        "copyBotFile",
        "routine",
        "botPlugins",
        "botPersona",
        "botAvatar",
        "botWorkspace",
        "botGroupMembers",
        "todoPlan",
        "updateGoal",
        "listAppOperations",
        "appOperation",
        "getAppState",
        "openProject",
        "getSettings",
        "updateSettings",
        "docInspect",
        "docRead",
        "docRender",
        "docEdit",
        "docCreate",
        "docProposeChanges",
    ];
    names.into_iter().map(str::to_owned).collect()
}

pub(crate) fn isReservedHostToolName(name: &str) -> bool {
    reservedHostToolNames()
        .iter()
        .any(|item| item.eq_ignore_ascii_case(name))
}

pub(crate) fn containsRedactedPlaceholder(value: &Value) -> bool {
    match value {
        Value::String(s) => s == "[REDACTED]",
        Value::Array(items) => items.iter().any(containsRedactedPlaceholder),
        Value::Object(map) => map.values().any(containsRedactedPlaceholder),
        _ => false,
    }
}

fn collectConfigRuleDefaults(
    manifest: &PluginManifestV2,
) -> (Map<String, Value>, BTreeSet<String>) {
    let mut defaults = Map::new();
    let mut declaredFields = BTreeSet::new();
    fn visit(items: &[Value], defaults: &mut Map<String, Value>, fields: &mut BTreeSet<String>) {
        for item in items {
            let Some(rule) = item.as_object() else {
                continue;
            };
            if let Some(field) = rule.get("field").and_then(Value::as_str) {
                fields.insert(field.to_owned());
                if let Some(val) = rule.get("value") {
                    defaults.insert(field.to_owned(), val.clone());
                }
            }
            if let Some(children) = rule.get("children").and_then(Value::as_array) {
                visit(children, defaults, fields);
            }
            if let Some(controls) = rule.get("control").and_then(Value::as_array) {
                for branch in controls {
                    if let Some(sub) = branch.get("rule").and_then(Value::as_array) {
                        visit(sub, defaults, fields);
                    }
                }
            }
        }
    }
    let rules: Vec<Value> = manifest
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
    visit(&rules, &mut defaults, &mut declaredFields);
    (defaults, declaredFields)
}

fn extractOptionalClientCode(
    source: &str,
    manifest: &PluginManifestV2,
) -> Result<Option<String>, InstallerError> {
    let rest = source.split_once('\n').map_or("", |(_, tail)| tail);
    let second = rest
        .split_once('\n')
        .map_or(rest, |(line, _)| line)
        .trim_end_matches('\r');
    let hasClientLine = second.starts_with("/*! codaToolClient:");
    let needsClient = !manifest.components.is_empty() || manifest.config_component == Some(true);
    if needsClient && !hasClientLine {
        return Err(InstallerError::bad("工具声明了组件但缺少客户端界面"));
    }
    if hasClientLine {
        let Some(jsonStr) = second
            .strip_prefix("/*! codaToolClient:")
            .and_then(|s| s.strip_suffix(" */"))
        else {
            return Err(InstallerError::bad("工具客户端界面格式无效"));
        };
        let parsed: Value = serde_json::from_str(jsonStr)
            .map_err(|_| InstallerError::bad("工具客户端界面不是有效 JSON"))?;
        let Some(obj) = parsed.as_object() else {
            return Err(InstallerError::bad("工具客户端界面必须是对象"));
        };
        if obj.len() != 2 || !obj.contains_key("code") || !obj.contains_key("css") {
            return Err(InstallerError::bad("工具客户端界面仅允许 code 与 css 字段"));
        }
        let Some(code) = obj
            .get("code")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        else {
            return Err(InstallerError::bad("工具客户端界面缺少有效脚本 code"));
        };
        if obj.get("css").and_then(Value::as_str).is_none() {
            return Err(InstallerError::bad("工具客户端界面 css 必须是字符串"));
        }
        return Ok(Some(code.to_owned()));
    }
    Ok(None)
}

fn extractScriptBody(source: &str) -> Result<&str, InstallerError> {
    let (_, rest) = source
        .split_once('\n')
        .ok_or_else(|| InstallerError::bad("工具文件缺少脚本主体"))?;
    if rest.starts_with("/*! codaToolClient:") {
        let (_, body) = rest
            .split_once('\n')
            .ok_or_else(|| InstallerError::bad("工具文件缺少服务端脚本主体"))?;
        Ok(body)
    } else {
        Ok(rest)
    }
}

/// 离线静态校验（在独立编译子进程内执行 oxc 扫描）+ 在隔离的 `PluginHost`（QuickJS）中试装校验。
pub(crate) async fn dryRunV2Tool(
    dataRoot: &Path,
    name: &str,
    source: &str,
    initialConfig: Option<&Map<String, Value>>,
    occupiedToolNames: &BTreeSet<String>,
    cancel: &CancellationToken,
) -> Result<DryRunOutcome, InstallerError> {
    if !validToolId(name) {
        return Err(InstallerError::bad(
            "工具名称必须为不超过 96 字符的小驼峰且不能使用保留字",
        ));
    }
    if isReservedHostToolName(name) {
        return Err(InstallerError::bad(format!(
            "工具插件标识“{name}”与系统内置或宿主保留工具名冲突，请换用其他小驼峰名称"
        )));
    }
    if source.trim().is_empty() {
        return Err(InstallerError::bad("工具文件内容为空"));
    }
    if source.len() > maxArtifactBytes {
        return Err(InstallerError::tooLarge("工具文件不能超过 20 MB"));
    }
    let parsed = manifest::parse(name, source.as_bytes()).map_err(InstallerError::bad)?;
    parseStrictSemver(parsed.manifest.version.as_str())?;
    let clientCode = extractOptionalClientCode(source, &parsed.manifest)?;
    let scriptBody = extractScriptBody(source)?;
    compiler::verifyV2Bundle(
        clientCode.as_deref(),
        scriptBody,
        &format!("{name}.tool.js"),
        cancel,
    )
    .await?;

    if let Some(cfg) = initialConfig
        && containsRedactedPlaceholder(&Value::Object(cfg.clone()))
    {
        return Err(InstallerError::bad(
            "初始配置 config 不能包含 [REDACTED] 占位符，请填写真实值",
        ));
    }

    let (pureDefaults, declaredFields) = collectConfigRuleDefaults(&parsed.manifest);
    let host = PluginHost::new();
    let instanceId = format!("dryrun-{name}-{}", Uuid::new_v4());
    let handle = host
        .load(
            PluginSession {
                instanceId: instanceId.clone(),
                pluginId: name.to_owned(),
            },
            parsed.source,
        )
        .await
        .map_err(|e| InstallerError::bad(format!("v2 插件试加载失败：{}", e.message)))?;

    let result = async {
        let pureValidated = handle
            .validateConfig(pureDefaults.clone(), Cancellation::new())
            .await
            .map_err(|e| {
                InstallerError::bad(format!(
                    "validateConfig 默认配置校验失败（请确保默认配置合法，必填凭据改在 execute 内检查）：{}",
                    e.message
                ))
            })?;

        let mut effectiveConfig = pureValidated;
        let mut nextSavedConfig: Option<Map<String, Value>> = None;
        if let Some(cfg) = initialConfig {
            // N2-B2：QQ 机器人密钥只经后台实例存入钥匙串，不能随安装配置以明文写进 settings.json。
            if name == "qqOfficial"
                && cfg
                    .get("appSecret")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
            {
                return Err(InstallerError::bad(
                    "QQ 机器人密钥不能随安装配置写入，请安装后在插件设置中填写",
                ));
            }
            let mut merged = pureDefaults.clone();
            merged.extend(cfg.clone());
            let validated = handle
                .validateConfig(merged, Cancellation::new())
                .await
                .map_err(|e| InstallerError::bad(format!("初始配置校验失败：{}", e.message)))?;
            effectiveConfig = validated.clone();
            nextSavedConfig = Some(validated);
        } else if let Ok(store) = SettingsStore::open(dataRoot)
            && let Ok(rootMap) = store.read()
            && let Some(existing) = rootMap
                .get("toolConfigs")
                .and_then(Value::as_object)
                .and_then(|m| m.get(name))
                .and_then(Value::as_object)
        {
            let mut merged = pureDefaults.clone();
            merged.extend(existing.clone());
            match handle.validateConfig(merged, Cancellation::new()).await {
                Ok(validated) => effectiveConfig = validated,
                Err(_) => {
                    let mut pruned = pureDefaults.clone();
                    for (k, v) in existing {
                        if declaredFields.contains(k) {
                            pruned.insert(k.clone(), v.clone());
                        }
                    }
                    let validated = handle
                        .validateConfig(pruned, Cancellation::new())
                        .await
                        .map_err(|e| {
                            InstallerError::bad(format!(
                                "本机已保存的旧版配置与新版配置校验不兼容，请在安装时通过 config 提供有效配置：{}",
                                e.message
                            ))
                        })?;
                    effectiveConfig = validated.clone();
                    nextSavedConfig = Some(validated);
                }
            }
        }

        let descriptors = handle
            .describe(effectiveConfig.clone(), Cancellation::new())
            .await
            .map_err(|e| InstallerError::bad(format!("createTools 试运行失败：{}", e.message)))?;
        if descriptors.is_empty() {
            return Err(InstallerError::bad(
                "createTools 必须返回至少包含 1 个工具声明的非空数组",
            ));
        }

        let reserved = reservedHostToolNames();
        let mut seen = BTreeSet::new();
        let mut exportedTools = Vec::with_capacity(descriptors.len());
        for desc in descriptors {
            let toolName = desc.name.as_str();
            let validName = !toolName.is_empty()
                && toolName.len() <= 96
                && toolName.as_bytes()[0].is_ascii_lowercase()
                && toolName
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && !toolName.starts_with("mcp_");
            if !validName {
                return Err(InstallerError::bad(format!(
                    "导出的工具名“{toolName}”无效：必须为不超过 96 字符的小驼峰名称，且不能以 mcp_ 开头"
                )));
            }
            if reserved.contains(toolName) {
                return Err(InstallerError::bad(format!(
                    "导出的工具名“{toolName}”与系统内置或宿主保留工具重名，请换用其他小驼峰名称"
                )));
            }
            if occupiedToolNames.contains(toolName) {
                return Err(InstallerError::bad(format!(
                    "导出的工具名“{toolName}”已被本机其他启用中的工具插件占用，请换用唯一名称"
                )));
            }
            if !seen.insert(toolName.to_owned()) {
                return Err(InstallerError::bad(format!(
                    "同一工具插件内导出了重复的工具名：{toolName}"
                )));
            }
            let description = desc.description.trim();
            if description.is_empty() {
                return Err(InstallerError::bad(format!(
                    "工具“{toolName}”必须提供非空 description"
                )));
            }
            exportedTools.push(ExportedToolInfo {
                name: toolName.to_owned(),
                description: description.to_owned(),
            });
        }

        Ok(DryRunOutcome {
            manifest: parsed.manifest,
            exportedTools,
            effectiveConfig,
            nextSavedConfig,
        })
    }
    .await;

    host.unload(&instanceId).await;
    host.shutdown().await;
    result
}

/// 原子写文件（同目录临时文件 + 仅当前用户可读写：unix 0600、Windows 受保护 DACL + sync_all + rename）。
pub(crate) fn writeAtomicFile(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("目标路径缺少父目录"))?;
    fs::create_dir_all(parent)?;
    let fileName = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let tmp = parent.join(format!(".{fileName}.{}.tmp", Uuid::new_v4()));
    {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        // Windows 没有 0o600：写入内容前先把临时文件改成只有当前用户可访问，改名就位后权限随文件保留。
        #[cfg(windows)]
        if let Err(err) = restrictToOwner(&tmp) {
            drop(file);
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Windows 上与 unix `0o600` 对应的私有文件权限：受保护的 DACL 只允许当前用户与 SYSTEM 访问，
/// 不继承上级目录（如安装目录旁的 `data/`）给 `Users` 的读取权限。
/// ACT: 卷本身不支持 ACL（FAT / exFAT 返回 ERROR_INVALID_FUNCTION 或 ERROR_NOT_SUPPORTED）时无权限可设，照常写入；
/// 其余失败一律报错，不写出其他本机用户可读的文件。
#[cfg(windows)]
fn restrictToOwner(path: &Path) -> std::io::Result<()> {
    use std::{io::Error, os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED, HANDLE, LocalFree},
        Security::{
            Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
            DACL_SECURITY_INFORMATION, GetTokenInformation, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
            SetFileSecurityW, TOKEN_QUERY, TOKEN_USER, TokenUser,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    // SAFETY: 只调用 Win32 查询与设置接口；令牌信息缓冲区按返回长度分配并按 8 字节对齐，
    // 系统分配的 SID 字符串与安全描述符用完即以 LocalFree 释放。
    unsafe {
        let mut token: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(Error::last_os_error());
        }
        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
        let mut buffer = vec![0u64; (len as usize).div_ceil(8)];
        let queried = GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), len, &mut len);
        let queryError = Error::last_os_error();
        CloseHandle(token);
        if queried == 0 {
            return Err(queryError);
        }
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut sidText: *mut u16 = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut sidText) == 0 {
            return Err(Error::last_os_error());
        }
        let mut sidLen = 0;
        while *sidText.add(sidLen) != 0 {
            sidLen += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(sidText, sidLen));
        LocalFree(sidText.cast());
        let sddl: Vec<u16> = format!("D:P(A;;FA;;;{sid})(A;;FA;;;SY)").encode_utf16().chain(Some(0)).collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut()) == 0 {
            return Err(Error::last_os_error());
        }
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let applied = SetFileSecurityW(wide.as_ptr(), DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, descriptor);
        let applyError = Error::last_os_error();
        LocalFree(descriptor);
        if applied == 0 {
            let code = applyError.raw_os_error().unwrap_or_default() as u32;
            if code != ERROR_INVALID_FUNCTION && code != ERROR_NOT_SUPPORTED {
                return Err(applyError);
            }
        }
    }
    Ok(())
}

fn ensureNotSymlink(path: &Path, label: &str) -> Result<(), InstallerError> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(InstallerError::forbidden(format!("{label}不能是符号链接")));
    }
    Ok(())
}

/// 启动时恢复所有未提交的升级/安装事务（仅限宿主单实例启动期调用，不在并发安装期间全量扫描）。
pub fn recoverInterrupted(dataRoot: &Path) {
    recoverKind(dataRoot, "toolsV2");
    recoverKind(dataRoot, "skills");
}

fn validStagingRunId(runId: &str) -> bool {
    !runId.is_empty()
        && runId.len() <= 160
        && runId != "."
        && runId != ".."
        && runId
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn isSymlinkPath(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

fn validateJournal(
    expectedKind: &str,
    journalPath: &Path,
    baseDir: &Path,
    journal: &UpgradeJournal,
) -> Option<(PathBuf, PathBuf, PathBuf, PathBuf)> {
    if journal.kind != expectedKind || !matches!(journal.phase.as_str(), "replacing" | "committed") {
        return None;
    }
    let fileStem = journalPath
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_suffix(".journal.json"))?;
    if fileStem != journal.id {
        return None;
    }
    let expectedStagingLeaf = match expectedKind {
        "tool" => {
            if !validToolId(&journal.id) || journal.targetDir != format!("packages/{}", journal.id) {
                return None;
            }
            "pkg"
        }
        "skill" => {
            if !validSkillName(&journal.id) || journal.targetDir != journal.id {
                return None;
            }
            "new"
        }
        _ => return None,
    };
    let stagingRun = journal
        .stagingDir
        .strip_prefix(".staging/")?
        .strip_suffix(&format!("/{expectedStagingLeaf}"))?;
    let backupRun = journal
        .backupDir
        .strip_prefix(".staging/")?
        .strip_suffix("/backup")?;
    if stagingRun != backupRun || !validStagingRunId(stagingRun) {
        return None;
    }
    for raw in [&journal.targetDir, &journal.stagingDir, &journal.backupDir] {
        let p = Path::new(raw);
        if p.is_absolute()
            || raw.contains('\\')
            || p.components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return None;
        }
    }
    let targetDir = baseDir.join(&journal.targetDir);
    let stagingDir = baseDir.join(&journal.stagingDir);
    let backupDir = baseDir.join(&journal.backupDir);
    let runDir = baseDir.join(".staging").join(stagingRun);
    if isSymlinkPath(journalPath)
        || isSymlinkPath(baseDir)
        || isSymlinkPath(&baseDir.join(".staging"))
        || isSymlinkPath(&runDir)
        || isSymlinkPath(&stagingDir)
        || isSymlinkPath(&backupDir)
        || isSymlinkPath(&targetDir)
    {
        return None;
    }
    if expectedKind == "tool" {
        let packagesDir = baseDir.join("packages");
        let published = baseDir.join(format!("{}.tool.js", journal.id));
        if isSymlinkPath(&packagesDir) || isSymlinkPath(&published) {
            return None;
        }
    }
    Some((targetDir, stagingDir, backupDir, runDir))
}

fn recoverJournalFile(
    dataRoot: &Path,
    expectedKind: &str,
    baseDir: &Path,
    stagingRoot: &Path,
    journalPath: &Path,
) {
    if isSymlinkPath(journalPath) {
        let _ = fs::remove_file(journalPath);
        return;
    }
    let Ok(raw) = fs::read(journalPath) else {
        let _ = fs::remove_file(journalPath);
        return;
    };
    let Ok(journal) = serde_json::from_slice::<UpgradeJournal>(&raw) else {
        let _ = fs::remove_file(journalPath);
        return;
    };
    let Some((targetDir, stagingDir, backupDir, runDir)) =
        validateJournal(expectedKind, journalPath, baseDir, &journal)
    else {
        // 非法或疑似伪造事务日志：只删除日志文件本身，不做恢复、不写授权、不删目录。
        let _ = fs::remove_file(journalPath);
        return;
    };
    let _ = &stagingDir;
    if journal.phase != "committed" {
        if journal.hadPrevious && backupDir.exists() {
            if targetDir.exists() {
                let _ = fs::remove_dir_all(&targetDir);
            }
            if let Some(parent) = targetDir.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if fs::rename(&backupDir, &targetDir).is_ok() && journal.kind == "tool" {
                let restoredBundle = targetDir.join("plugin.tool.js");
                if !isSymlinkPath(&restoredBundle)
                    && let Ok(bytes) = fs::read(&restoredBundle)
                {
                    let published = baseDir.join(format!("{}.tool.js", journal.id));
                    let _ = writeAtomicFile(&published, &bytes);
                }
            }
        } else if !journal.hadPrevious {
            if targetDir.exists() {
                let _ = fs::remove_dir_all(&targetDir);
            }
            if journal.kind == "tool" {
                let published = baseDir.join(format!("{}.tool.js", journal.id));
                if let Ok(bytes) = fs::read(&published)
                    && sha256Hex(&bytes) == journal.newSha256
                {
                    let _ = fs::remove_file(&published);
                }
            }
        }
        if journal.kind == "tool"
            && let Err(err) =
                grant::restoreGrant(dataRoot, &journal.id, journal.previousGrant.as_ref())
        {
            tracing::warn!("插件「{}」中断恢复旧授权记录失败：{}", journal.id, err);
        }
    }
    if runDir.starts_with(stagingRoot) && runDir != stagingRoot && !isSymlinkPath(&runDir) {
        let _ = fs::remove_dir_all(&runDir);
    }
    let _ = fs::remove_file(journalPath);
}

/// 仅在已持有同名 `WriteQueue` 写锁后调用，只恢复当前同名插件/技能遗留的单个事务日志，不干扰其他并发安装。
fn recoverNamedJournal(dataRoot: &Path, folder: &str, id: &str) {
    let expectedKind = if folder == "toolsV2" { "tool" } else { "skill" };
    let baseDir = dataRoot.join(folder);
    let stagingRoot = baseDir.join(".staging");
    let journalPath = stagingRoot.join(format!("{id}.journal.json"));
    if fs::symlink_metadata(&journalPath).is_ok_and(|m| m.is_file()) {
        recoverJournalFile(dataRoot, expectedKind, &baseDir, &stagingRoot, &journalPath);
    }
}

fn recoverKind(dataRoot: &Path, folder: &str) {
    let expectedKind = if folder == "toolsV2" { "tool" } else { "skill" };
    let baseDir = dataRoot.join(folder);
    let stagingRoot = baseDir.join(".staging");
    if isSymlinkPath(&baseDir) || isSymlinkPath(&stagingRoot) {
        return;
    }
    let Ok(entries) = fs::read_dir(&stagingRoot) else {
        return;
    };
    let mut journals = Vec::new();
    let mut otherDirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".journal.json")
            && fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() || m.file_type().is_symlink())
        {
            journals.push(path);
        } else {
            otherDirs.push(path);
        }
    }
    for journalPath in journals {
        recoverJournalFile(dataRoot, expectedKind, &baseDir, &stagingRoot, &journalPath);
    }
    for orphan in otherDirs {
        let Ok(meta) = fs::symlink_metadata(&orphan) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            let _ = fs::remove_file(&orphan);
        } else {
            let _ = fs::remove_dir_all(&orphan);
        }
    }
}

fn readInstalledToolVersion(dataRoot: &Path, name: &str) -> Option<(String, String)> {
    let v2Path = dataRoot.join("toolsV2").join(format!("{name}.tool.js"));
    if let Ok(bytes) = fs::read(&v2Path) {
        let sha = sha256Hex(&bytes);
        if let Ok(parsed) = manifest::parse(name, &bytes) {
            return Some((parsed.manifest.version.as_str().to_owned(), sha));
        }
        return Some((String::new(), sha));
    }
    let v1Path = dataRoot.join("tools").join(format!("{name}.tool.js"));
    if let Ok(bytes) = fs::read(&v1Path) {
        let sha = sha256Hex(&bytes);
        let text = String::from_utf8_lossy(&bytes);
        let first = text.lines().next().unwrap_or("").trim_end_matches('\r');
        let version = first
            .strip_prefix("/*! codaTool:")
            .and_then(|s| s.strip_suffix(" */"))
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|v| v.get("version").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_default();
        return Some((version, sha));
    }
    None
}

/// 安装或升级一个 v2 工具插件（原子替换 + 版本回退拒绝 + 中断可恢复 + 主人授权记录）。
pub async fn installToolV2(
    dataRoot: &Path,
    productBundle: Option<&Path>,
    builtinDir: Option<&Path>,
    runtime: Option<&Arc<PluginRuntime>>,
    request: InstallToolRequest,
    cancel: &CancellationToken,
) -> Result<InstallToolOutcome, InstallerError> {
    if cancel.is_cancelled() {
        return Err(InstallerError::conflict("安装已取消"));
    }
    let name = request.name.trim().to_owned();
    if !validToolId(&name) {
        return Err(InstallerError::bad(
            "工具名称必须为不超过 96 字符的小驼峰且不能使用保留字",
        ));
    }
    if request.guardBuiltin && isBuiltinTool(dataRoot, productBundle, builtinDir, &name) {
        return Err(InstallerError::forbidden(format!(
            "禁止改动或覆盖系统内置工具插件“{name}”；如需定制，请使用新的小驼峰名称创建独立插件"
        )));
    }
    if isReservedHostToolName(&name) {
        return Err(InstallerError::bad(format!(
            "工具插件标识“{name}”与系统内置或宿主保留工具名冲突，请换用其他小驼峰名称"
        )));
    }

    // 收集其他已启用原生插件已占用的工具名，避免工具重名。
    let mut occupied = BTreeSet::new();
    if let Some(rt) = runtime
        && let Ok(store) = SettingsStore::open(dataRoot)
        && let Ok(map) = store.read()
    {
        let conf = Value::Object(map);
        for item in rt.snapshot(&conf, None).await {
            if item.id == name {
                continue;
            }
            if let super::NativeState::Ready(ready) = item.state {
                for tool in ready.tools {
                    occupied.insert(tool.name.as_str().to_owned());
                }
            }
        }
    }

    if cancel.is_cancelled() {
        return Err(InstallerError::conflict("安装已取消"));
    }
    let dry = dryRunV2Tool(
        dataRoot,
        &name,
        &request.source,
        request.initialConfig.as_ref(),
        &occupied,
        cancel,
    )
    .await?;

    if !isBuiltinTool(dataRoot, productBundle, builtinDir, &name) {
        grant::validateUserCapabilities(&dry.manifest.capabilities)
            .map_err(InstallerError::forbidden)?;
        grant::validateUserCapabilities(&request.approvedCapabilities)
            .map_err(InstallerError::forbidden)?;
        if !grant::isEmptyCapabilities(&dry.manifest.capabilities) {
            let effective = grant::intersectCapabilities(
                &dry.manifest.capabilities,
                &request.approvedCapabilities,
            );
            if !request.ownerApproval.isConfirmed() || !request.ownerApproval.permits(&effective) {
                let labels = grant::summarizeCapabilities(&dry.manifest.capabilities).join("、");
                return Err(InstallerError::forbidden(format!(
                    "插件“{name}”申请了宿主能力（{labels}），必须经主人逐次确认后才能安装；请通过对话内插件构建器授权确认"
                )));
            }
        }
    }

    if cancel.is_cancelled() {
        return Err(InstallerError::conflict("安装已取消"));
    }

    let _toolLock = lockTool(&name).await;

    let toolsV2Dir = dataRoot.join("toolsV2");
    fs::create_dir_all(&toolsV2Dir)
        .map_err(|e| InstallerError::gateway(500, format!("无法创建工具目录：{e}")))?;
    ensureNotSymlink(&toolsV2Dir, "工具目录")?;
    let packagesDir = toolsV2Dir.join("packages");
    fs::create_dir_all(&packagesDir)
        .map_err(|e| InstallerError::gateway(500, format!("无法创建插件包目录：{e}")))?;
    ensureNotSymlink(&packagesDir, "插件包目录")?;

    let canonicalDir = dunce::canonicalize(&toolsV2Dir)
        .map_err(|e| InstallerError::gateway(500, format!("无法解析工具目录：{e}")))?;
    let publishedKey = PathKey::resolve(&canonicalDir)
        .map_err(|e| InstallerError::gateway(500, e.to_string()))?
        .joinParts(&[&format!("{name}.tool.js")]);
    let pkgKey = PathKey::resolve(&canonicalDir)
        .map_err(|e| InstallerError::gateway(500, e.to_string()))?
        .joinParts(&["packages", &name]);
    let scope = Uuid::new_v4().to_string();
    let _lock = WriteQueue::global()
        .acquireLocal(
            &[publishedKey, pkgKey],
            LockKind::Write,
            false,
            Some(&scope),
            Some(lockWait),
        )
        .map_err(|e| InstallerError::conflict(format!("工具安装锁正被占用：{e}")))?;

    // 在同名写锁内恢复该插件自身可能遗留的未提交事务，不扫描其他插件的暂存目录。
    recoverNamedJournal(dataRoot, "toolsV2", &name);

    let existing = readInstalledToolVersion(dataRoot, &name);
    if let Some((ref currentVer, _)) = existing
        && !request.force
    {
        requireNewerVersion(
            (!currentVer.is_empty()).then_some(currentVer.as_str()),
            dry.manifest.version.as_str(),
            &format!("工具“{name}”"),
        )?;
    }

    if cancel.is_cancelled() {
        return Err(InstallerError::conflict("安装已取消"));
    }

    // 卸载当前正在运行的旧代实例，等待 QuickJS worker 完全回收后再替换磁盘目录。
    if let Some(rt) = runtime {
        rt.unload(&name).await;
    }

    let newBytes = request.source.as_bytes();
    let newSha256 = sha256Hex(newBytes);
    let runId = format!("{name}-{}", Uuid::new_v4());
    let stagingRoot = toolsV2Dir.join(".staging");
    let runDir = stagingRoot.join(&runId);
    let stagedPkgDir = runDir.join("pkg");
    let backupDir = runDir.join("backup");
    let targetPkgDir = packagesDir.join(&name);
    let publishedPath = toolsV2Dir.join(format!("{name}.tool.js"));
    let journalPath = stagingRoot.join(format!("{name}.journal.json"));

    fs::create_dir_all(&stagedPkgDir)
        .map_err(|e| InstallerError::gateway(500, format!("无法创建暂存目录：{e}")))?;

    let meta = PackageMeta {
        name: name.clone(),
        version: dry.manifest.version.as_str().to_owned(),
        sha256: newSha256.clone(),
        source: request.sourceLabel.clone(),
        installedAtMs: nowMs(),
    };
    let metaBytes = serde_json::to_vec_pretty(&meta)
        .map_err(|e| InstallerError::gateway(500, format!("无法序列化包元数据：{e}")))?;
    if let Err(err) = writeAtomicFile(&stagedPkgDir.join("plugin.tool.js"), newBytes)
        .and_then(|_| writeAtomicFile(&stagedPkgDir.join("meta.json"), &metaBytes))
    {
        let _ = fs::remove_dir_all(&runDir);
        return Err(InstallerError::gateway(500, format!("写入暂存包失败：{err}")));
    }

    let hadPrevious = targetPkgDir.exists() || publishedPath.exists();
    let previousGrant = grant::readGrantRaw(dataRoot, &name);
    let journal = UpgradeJournal {
        id: name.clone(),
        kind: "tool".to_owned(),
        phase: "replacing".to_owned(),
        stagingDir: format!(".staging/{runId}/pkg"),
        backupDir: format!(".staging/{runId}/backup"),
        targetDir: format!("packages/{name}"),
        hadPrevious,
        previousSha256: existing.as_ref().map(|(_, sha)| sha.clone()),
        newSha256: newSha256.clone(),
        previousGrant: previousGrant.clone(),
    };
    let journalBytes = serde_json::to_vec_pretty(&journal)
        .map_err(|e| InstallerError::gateway(500, format!("无法序列化事务日志：{e}")))?;
    if let Err(err) = writeAtomicFile(&journalPath, &journalBytes) {
        let _ = fs::remove_dir_all(&runDir);
        return Err(InstallerError::gateway(500, format!("写入事务日志失败：{err}")));
    }

    // 备份旧包：优先原子 rename 既有 packages/<name>，若仅有旧单文件则先备份旧单文件；失败直接中止安装。
    if targetPkgDir.exists() {
        ensureNotSymlink(&targetPkgDir, "现有插件目录")?;
        if let Err(err) = fs::rename(&targetPkgDir, &backupDir) {
            let _ = fs::remove_file(&journalPath);
            let _ = fs::remove_dir_all(&runDir);
            return Err(InstallerError::gateway(
                500,
                format!("备份旧版本插件失败：{err}"),
            ));
        }
    } else if publishedPath.exists() {
        ensureNotSymlink(&publishedPath, "现有插件文件")?;
        let backupResult = fs::read(&publishedPath).and_then(|oldBytes| {
            fs::create_dir_all(&backupDir)?;
            writeAtomicFile(&backupDir.join("plugin.tool.js"), &oldBytes)
        });
        if let Err(err) = backupResult {
            let _ = fs::remove_file(&journalPath);
            let _ = fs::remove_dir_all(&runDir);
            return Err(InstallerError::gateway(
                500,
                format!("备份旧版本插件文件失败：{err}"),
            ));
        }
    }

    let rollback = |reason: String| -> InstallerError {
        if targetPkgDir.exists() {
            let _ = fs::remove_dir_all(&targetPkgDir);
        }
        if hadPrevious && backupDir.exists() {
            if fs::rename(&backupDir, &targetPkgDir).is_ok()
                && let Ok(oldBytes) = fs::read(targetPkgDir.join("plugin.tool.js"))
            {
                let _ = writeAtomicFile(&publishedPath, &oldBytes);
            }
        } else if !hadPrevious {
            let _ = fs::remove_file(&publishedPath);
        }
        if let Err(err) = grant::restoreGrant(dataRoot, &name, previousGrant.as_ref()) {
            tracing::warn!("插件「{name}」回滚旧授权记录失败：{err}");
        }
        let _ = fs::remove_file(&journalPath);
        let _ = fs::remove_dir_all(&runDir);
        InstallerError::gateway(500, reason)
    };

    if let Err(err) = fs::rename(&stagedPkgDir, &targetPkgDir) {
        return Err(rollback(format!("替换插件目录失败：{err}")));
    }
    if let Err(err) = writeAtomicFile(&publishedPath, newBytes) {
        return Err(rollback(format!("发布插件产物失败：{err}")));
    }

    let grantedCapabilities = match grant::recordGrant(
        dataRoot,
        &name,
        &newSha256,
        dry.manifest.version.as_str(),
        &dry.manifest.capabilities,
        &request.approvedCapabilities,
        request.ownerApproval,
    ) {
        Ok(granted) => granted,
        Err(err) => return Err(rollback(format!("记录插件能力授权失败：{err}"))),
    };

    if let Some(ref cfg) = dry.nextSavedConfig
        && let Ok(store) = SettingsStore::open(dataRoot)
    {
        let cfgClone = cfg.clone();
        let nameClone = name.clone();
        let _ = store.update(|map| {
            let entry = map
                .entry("toolConfigs".to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
            if !entry.is_object() {
                *entry = Value::Object(Map::new());
            }
            if let Some(configs) = entry.as_object_mut() {
                configs.insert(nameClone, Value::Object(cfgClone));
            }
            Ok(())
        });
    }

    let _ = fs::remove_file(toolsV2Dir.join(format!("{name}.disabled")));
    let _ = fs::remove_file(toolsV2Dir.join(format!("{name}.removed")));
    let _ = fs::remove_file(dataRoot.join("tools").join(format!("{name}.disabled")));
    let _ = fs::remove_file(dataRoot.join("tools").join(format!("{name}.removed")));

    // 提交事务并清理暂存/旧版本备份。
    let mut committed = journal;
    committed.phase = "committed".to_owned();
    if let Ok(bytes) = serde_json::to_vec_pretty(&committed) {
        let _ = writeAtomicFile(&journalPath, &bytes);
    }
    let _ = fs::remove_file(&journalPath);
    let _ = fs::remove_dir_all(&runDir);

    Ok(InstallToolOutcome {
        name,
        version: dry.manifest.version.as_str().to_owned(),
        sha256: newSha256,
        exportedTools: dry.exportedTools,
        grantedCapabilities,
        savedConfig: dry.nextSavedConfig,
    })
}

/// 离线安装 v2 工具包：支持 `.tool.js` 原始字节或包含单个 `<name>.tool.js` 的 `.zip` 离线包，不联网。
#[allow(clippy::too_many_arguments)]
pub async fn installOfflineToolV2(
    dataRoot: &Path,
    productBundle: Option<&Path>,
    builtinDir: Option<&Path>,
    runtime: Option<&Arc<PluginRuntime>>,
    fileName: &str,
    bytes: &[u8],
    force: bool,
    guardBuiltin: bool,
    initialConfig: Option<Map<String, Value>>,
    approvedCapabilities: HostCapabilities,
    ownerApproval: OwnerApproval,
    cancel: &CancellationToken,
) -> Result<InstallToolOutcome, InstallerError> {
    if bytes.is_empty() {
        return Err(InstallerError::bad("离线插件包不能为空"));
    }
    if bytes.len() > maxArtifactBytes {
        return Err(InstallerError::tooLarge("离线插件包不能超过 20 MB"));
    }
    let (name, source) = if let Some(stem) = fileName.strip_suffix(".tool.js") {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| InstallerError::bad("插件文件不是有效的 UTF-8 文本"))?;
        (stem.to_owned(), text.to_owned())
    } else if fileName.ends_with(".zip") {
        let entries = unpackZip(bytes, maxArtifactBytes, maxArchiveEntries)?;
        let tools: Vec<(&String, &Vec<u8>)> = entries
            .iter()
            .filter(|(p, _)| p.ends_with(".tool.js"))
            .collect();
        if tools.len() != 1 {
            return Err(InstallerError::bad(
                "离线 ZIP 工具包必须包含且仅包含一个 .tool.js 文件",
            ));
        }
        let (path, content) = tools[0];
        let base = path.rsplit('/').next().unwrap_or(path.as_str());
        let stem = base
            .strip_suffix(".tool.js")
            .ok_or_else(|| InstallerError::bad("离线包内文件名无效"))?;
        let text = std::str::from_utf8(content)
            .map_err(|_| InstallerError::bad("插件文件不是有效的 UTF-8 文本"))?;
        (stem.to_owned(), text.to_owned())
    } else {
        return Err(InstallerError::bad(
            "离线工具包仅支持 .tool.js 或包含 .tool.js 的 .zip 文件",
        ));
    };

    installToolV2(
        dataRoot,
        productBundle,
        builtinDir,
        runtime,
        InstallToolRequest {
            name,
            source,
            force,
            guardBuiltin,
            initialConfig,
            approvedCapabilities,
            ownerApproval,
            sourceLabel: format!("offline:{fileName}"),
        },
        cancel,
    )
    .await
}

/// 远端安装 v2 工具包：沿用公网 URL 校验、禁私网、限 20 MB、30 秒超时与最多 5 次重定向规则。
#[allow(clippy::too_many_arguments)]
pub async fn installRemoteToolV2(
    dataRoot: &Path,
    productBundle: Option<&Path>,
    builtinDir: Option<&Path>,
    runtime: Option<&Arc<PluginRuntime>>,
    url: &str,
    fileName: Option<&str>,
    force: bool,
    guardBuiltin: bool,
    initialConfig: Option<Map<String, Value>>,
    approvedCapabilities: HostCapabilities,
    ownerApproval: OwnerApproval,
    cancel: &CancellationToken,
) -> Result<InstallToolOutcome, InstallerError> {
    let parsed = parseRemoteUrl(url)?;
    let resolvedName = match fileName {
        Some(name) => name.to_owned(),
        None => parsed
            .path_segments()
            .and_then(|mut segs| segs.next_back())
            .unwrap_or("")
            .to_owned(),
    };
    if resolvedName.is_empty()
        || resolvedName.len() > 128
        || resolvedName.contains(['/', '\\'])
        || !resolvedName.ends_with(".tool.js")
    {
        return Err(InstallerError::bad(
            "远端工具文件名无效，必须为小驼峰命名的 .tool.js 文件",
        ));
    }
    let bytes = downloadRemote(&parsed, maxArtifactBytes, "工具", cancel).await?;
    installOfflineToolV2(
        dataRoot,
        productBundle,
        builtinDir,
        runtime,
        &resolvedName,
        &bytes,
        force,
        guardBuiltin,
        initialConfig,
        approvedCapabilities,
        ownerApproval,
        cancel,
    )
    .await
}

/// 卸载工具插件（统一清理 `toolsV2` 与 `tools` 两侧产物、停用标记、授权记录与 `toolConfigs`）。
pub async fn uninstallToolV2(
    dataRoot: &Path,
    productBundle: Option<&Path>,
    builtinDir: Option<&Path>,
    runtime: Option<&Arc<PluginRuntime>>,
    name: &str,
    guardBuiltin: bool,
) -> Result<(), InstallerError> {
    if !validToolId(name) {
        return Err(InstallerError::bad("工具名称无效"));
    }
    let _toolLock = lockTool(name).await;
    uninstallToolV2Locked(dataRoot, productBundle, builtinDir, runtime, name, guardBuiltin).await
}

/// 供已持有 `lockTool(name)` 的路由处理器调用，保证磁盘卸载与后台实例撤销处于同一串行区间。
pub(crate) async fn uninstallToolV2Locked(
    dataRoot: &Path,
    productBundle: Option<&Path>,
    builtinDir: Option<&Path>,
    runtime: Option<&Arc<PluginRuntime>>,
    name: &str,
    guardBuiltin: bool,
) -> Result<(), InstallerError> {
    if !validToolId(name) {
        return Err(InstallerError::bad("工具名称无效"));
    }
    let nativeBuiltin = crate::builtinTools::BuiltinToolRegistry::contains(name);
    let builtin = nativeBuiltin || isBuiltinTool(dataRoot, productBundle, builtinDir, name);
    if guardBuiltin && builtin {
        return Err(InstallerError::forbidden(format!(
            "禁止卸载系统内置工具插件“{name}”"
        )));
    }
    if nativeBuiltin
        && crate::builtinTools::isRemoved(dataRoot, name).map_err(InstallerError::conflict)?
    {
        return Err(InstallerError::gateway(404, "工具不存在"));
    }
    let toolsV2Dir = dataRoot.join("toolsV2");
    let legacyDir = dataRoot.join("tools");
    fs::create_dir_all(&toolsV2Dir)
        .map_err(|e| InstallerError::gateway(500, format!("无法访问工具目录：{e}")))?;
    let canonicalDir = dunce::canonicalize(&toolsV2Dir)
        .map_err(|e| InstallerError::gateway(500, format!("无法解析工具目录：{e}")))?;
    let publishedKey = PathKey::resolve(&canonicalDir)
        .map_err(|e| InstallerError::gateway(500, e.to_string()))?
        .joinParts(&[&format!("{name}.tool.js")]);
    let pkgKey = PathKey::resolve(&canonicalDir)
        .map_err(|e| InstallerError::gateway(500, e.to_string()))?
        .joinParts(&["packages", name]);
    let mut keys = vec![publishedKey, pkgKey];
    if legacyDir.is_dir()
        && let Ok(canonLegacy) = dunce::canonicalize(&legacyDir)
        && let Ok(baseKey) = PathKey::resolve(&canonLegacy)
    {
        keys.push(baseKey.joinParts(&[&format!("{name}.tool.js")]));
    }
    let scope = Uuid::new_v4().to_string();
    let _lock = WriteQueue::global()
        .acquireLocal(&keys, LockKind::Write, false, Some(&scope), Some(lockWait))
        .map_err(|e| InstallerError::conflict(format!("工具目录正被占用：{e}")))?;

    let publishedPath = toolsV2Dir.join(format!("{name}.tool.js"));
    let legacyPath = legacyDir.join(format!("{name}.tool.js"));
    let v2Meta = fs::symlink_metadata(&publishedPath).ok();
    let legacyMeta = fs::symlink_metadata(&legacyPath).ok();
    if !nativeBuiltin && v2Meta.is_none() && legacyMeta.is_none() {
        return Err(InstallerError::gateway(404, "工具不存在"));
    }
    if v2Meta.as_ref().is_some_and(|m| !m.is_file())
        || legacyMeta.as_ref().is_some_and(|m| !m.is_file())
    {
        return Err(InstallerError::bad("工具文件无效"));
    }

    if let Some(rt) = runtime {
        rt.unload(name).await;
    }

    if v2Meta.is_some() {
        let _ = fs::remove_file(&publishedPath);
    }
    let pkgDir = toolsV2Dir.join("packages").join(name);
    if pkgDir.exists() {
        let _ = fs::remove_dir_all(&pkgDir);
    }
    if legacyMeta.is_some() {
        let _ = fs::remove_file(&legacyPath);
    }
    let _ = fs::remove_file(toolsV2Dir.join(format!("{name}.disabled")));
    let _ = fs::remove_file(legacyDir.join(format!("{name}.disabled")));
    let _ = grant::removeGrant(dataRoot, name);

    if builtin {
        let _ = writeAtomicFile(&toolsV2Dir.join(format!("{name}.removed")), b"");
        if nativeBuiltin || legacyDir.is_dir() {
            let _ = writeAtomicFile(&legacyDir.join(format!("{name}.removed")), b"");
        }
    }
    if let Ok(store) = SettingsStore::open(dataRoot) {
        let nameOwned = name.to_owned();
        let _ = store.updateIf(|map| {
            let changed = map
                .get_mut("toolConfigs")
                .and_then(Value::as_object_mut)
                .is_some_and(|configs| configs.remove(&nameOwned).is_some());
            Ok(((), changed))
        });
    }
    Ok(())
}

/// 启用或停用工具插件；启用时经 `PluginRuntime` 校验配置并启动实例，停用时立即撤销活跃实例。
pub async fn setToolEnabled(
    dataRoot: &Path,
    runtime: Option<&Arc<PluginRuntime>>,
    name: &str,
    enabled: bool,
    guardCore: bool,
) -> Result<(), InstallerError> {
    if !validToolId(name) {
        return Err(InstallerError::bad("工具名称无效"));
    }
    let _toolLock = lockTool(name).await;
    setToolEnabledLocked(dataRoot, runtime, name, enabled, guardCore).await
}

/// 供已持有 `lockTool(name)` 的路由处理器调用，保证启停与后台实例同步处于同一串行区间。
pub(crate) async fn setToolEnabledLocked(
    dataRoot: &Path,
    runtime: Option<&Arc<PluginRuntime>>,
    name: &str,
    enabled: bool,
    guardCore: bool,
) -> Result<(), InstallerError> {
    if !validToolId(name) {
        return Err(InstallerError::bad("工具名称无效"));
    }
    if guardCore
        && !enabled
        && coreBotTools
            .iter()
            .any(|core| core.eq_ignore_ascii_case(name))
    {
        return Err(InstallerError::forbidden(format!(
            "禁止停用 Coda 核心基础工具插件“{name}”"
        )));
    }
    let toolsV2Dir = dataRoot.join("toolsV2");
    let legacyDir = dataRoot.join("tools");
    if let Some(plugin) = crate::builtinTools::BuiltinToolRegistry::get(name) {
        if crate::builtinTools::isRemoved(dataRoot, name).map_err(InstallerError::conflict)? {
            return Err(InstallerError::gateway(404, "工具未安装"));
        }
        let disabledV2 = toolsV2Dir.join(format!("{name}.disabled"));
        let disabledLegacy = legacyDir.join(format!("{name}.disabled"));
        if fs::symlink_metadata(&disabledV2)
            .ok()
            .is_some_and(|m| !m.is_file())
            || fs::symlink_metadata(&disabledLegacy)
                .ok()
                .is_some_and(|m| !m.is_file())
        {
            return Err(InstallerError::conflict("工具状态文件无效"));
        }
        if enabled {
            let confValue = SettingsStore::open(dataRoot)
                .ok()
                .and_then(|s| s.read().ok())
                .map(Value::Object)
                .unwrap_or_else(|| Value::Object(Map::new()));
            let saved = confValue
                .pointer(&format!("/toolConfigs/{name}"))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if let Some(rt) = runtime {
                rt.validateToolConfig(name, saved)
                    .await
                    .map_err(|(status, msg)| InstallerError {
                        status: i64::from(status),
                        message: msg,
                    })?;
            } else {
                let merged = crate::builtinTools::mergeRuleDefaults(
                    &plugin.configRules(),
                    Some(&Value::Object(saved)),
                );
                plugin
                    .validateConfig(merged)
                    .map_err(InstallerError::bad)?;
            }
            let _ = fs::remove_file(&disabledV2);
            let _ = fs::remove_file(&disabledLegacy);
        } else {
            if let Some(rt) = runtime {
                rt.unload(name).await;
            }
            writeAtomicFile(&disabledLegacy, b"")
                .map_err(|e| InstallerError::gateway(500, format!("写入停用标记失败：{e}")))?;
        }
        return Ok(());
    }
    fs::create_dir_all(&toolsV2Dir)
        .map_err(|e| InstallerError::gateway(500, format!("无法访问工具目录：{e}")))?;
    let v2Tool = toolsV2Dir.join(format!("{name}.tool.js"));
    let legacyTool = legacyDir.join(format!("{name}.tool.js"));
    let v2Meta = fs::symlink_metadata(&v2Tool).ok();
    let legacyMeta = fs::symlink_metadata(&legacyTool).ok();
    if v2Meta.is_none() && legacyMeta.is_none() {
        return Err(InstallerError::gateway(404, "工具不存在"));
    }
    if v2Meta.as_ref().is_some_and(|m| !m.is_file())
        || legacyMeta.as_ref().is_some_and(|m| !m.is_file())
    {
        return Err(InstallerError::bad("工具文件无效"));
    }

    let disabledV2 = toolsV2Dir.join(format!("{name}.disabled"));
    let disabledLegacy = legacyDir.join(format!("{name}.disabled"));
    if fs::symlink_metadata(&disabledV2)
        .ok()
        .is_some_and(|m| !m.is_file())
        || fs::symlink_metadata(&disabledLegacy)
            .ok()
            .is_some_and(|m| !m.is_file())
    {
        return Err(InstallerError::conflict("工具状态文件无效"));
    }

    if enabled {
        let confValue = SettingsStore::open(dataRoot)
            .ok()
            .and_then(|s| s.read().ok())
            .map(Value::Object)
            .unwrap_or_else(|| Value::Object(Map::new()));
        if let Some(rt) = runtime
            && v2Meta.is_some()
        {
            let saved = confValue
                .pointer(&format!("/toolConfigs/{name}"))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            rt.validateToolConfig(name, saved)
                .await
                .map_err(|(status, msg)| InstallerError {
                    status: i64::from(status),
                    message: msg,
                })?;
        }
        let hadV2Disabled = disabledV2.exists();
        let hadLegacyDisabled = disabledLegacy.exists();
        let _ = fs::remove_file(&disabledV2);
        let _ = fs::remove_file(&disabledLegacy);
        if let Some(rt) = runtime
            && v2Meta.is_some()
            && let Err((status, msg)) = rt.ensureLoaded(name, &confValue).await
        {
            if hadV2Disabled {
                let _ = writeAtomicFile(&disabledV2, b"");
            }
            if hadLegacyDisabled {
                let _ = writeAtomicFile(&disabledLegacy, b"");
            }
            return Err(InstallerError {
                status: i64::from(status),
                message: msg,
            });
        }
    } else {
        if let Some(rt) = runtime {
            rt.unload(name).await;
        }
        writeAtomicFile(&disabledV2, b"")
            .map_err(|e| InstallerError::gateway(500, format!("写入停用标记失败：{e}")))?;
        if legacyMeta.is_some() {
            let _ = writeAtomicFile(&disabledLegacy, b"");
        }
    }
    Ok(())
}

/// 供设置页恢复已卸载的原生内置工具（清除 `.removed` 与 `.disabled` 标记并返回安装结果）。
pub async fn reinstallBuiltinTool(
    dataRoot: &Path,
    name: &str,
    guardBuiltin: bool,
) -> Result<InstallToolOutcome, InstallerError> {
    if !validToolId(name) {
        return Err(InstallerError::bad("工具名称无效"));
    }
    let Some(plugin) = crate::builtinTools::BuiltinToolRegistry::get(name) else {
        return Err(InstallerError::gateway(404, "未找到该内置工具"));
    };
    if guardBuiltin {
        return Err(InstallerError::forbidden(format!(
            "禁止改动或重装系统内置工具插件“{name}”"
        )));
    }
    let _toolLock = lockTool(name).await;
    for folder in ["tools", "toolsV2"] {
        let dir = dataRoot.join(folder);
        for suffix in ["removed", "disabled"] {
            let path = dir.join(format!("{name}.{suffix}"));
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_file() || meta.file_type().is_symlink() => {
                    fs::remove_file(&path).map_err(|e| {
                        InstallerError::gateway(500, format!("清除内置工具状态标记失败：{e}"))
                    })?;
                }
                Ok(_) => return Err(InstallerError::conflict("工具状态文件无效")),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(InstallerError::gateway(
                        500,
                        format!("读取内置工具状态失败：{err}"),
                    ));
                }
            }
        }
    }
    let defaults = crate::builtinTools::mergeRuleDefaults(&plugin.configRules(), None);
    let validated = plugin.validateConfig(defaults).unwrap_or_default();
    let exportedTools = plugin
        .describeTools(&validated)
        .into_iter()
        .map(|spec| ExportedToolInfo {
            name: spec.descriptor.name.to_string(),
            description: spec.descriptor.description,
        })
        .collect();
    let sha256 = sha256Hex(format!("builtin:{}:{}", plugin.id(), plugin.version()).as_bytes());
    Ok(InstallToolOutcome {
        name: plugin.id().to_owned(),
        version: plugin.version().to_owned(),
        sha256,
        exportedTools,
        grantedCapabilities: HostCapabilities::default(),
        savedConfig: None,
    })
}

/// 启动同步随包内置 v2 工具：只复制缺失或与上次内置哈希一致的文件，不覆盖用户修改或已删除项；
/// 同时尊重 `<data>/tools/<name>.removed` 历史卸载标记，对首次安装的 `fishPet` 写入 `.disabled`，
/// 并清理已退役的内置包（`qqOnebot`）。
pub fn syncBundledV2(installDir: &Path, builtinDir: Option<&Path>) {
    let Some(sourceDir) = builtinDir else {
        return;
    };
    if !sourceDir.exists() {
        return;
    }
    let Ok(sourceCanonical) = dunce::canonicalize(sourceDir) else {
        return;
    };
    if fs::create_dir_all(installDir).is_err() {
        return;
    }
    let Ok(targetCanonical) = dunce::canonicalize(installDir) else {
        return;
    };
    if sourceCanonical.starts_with(&targetCanonical) {
        return;
    }
    let legacyToolsDir = targetCanonical.parent().map(|p| p.join("tools"));
    let statePath = targetCanonical.join("bundled.json");
    let mut state: BTreeMap<String, BundledEntry> = fs::read(&statePath)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut dirty = false;

    let retiredBundled: &[&str] = &["qqOnebot"];
    for &retired in retiredBundled {
        if let Some(recorded) = state.get(retired) {
            let retiredFile = targetCanonical.join(format!("{retired}.tool.js"));
            let unmodified = match fs::read(&retiredFile) {
                Ok(bytes) => {
                    let digest = sha256Hex(&bytes);
                    matchesBundledHash(&recorded.hash, &bytes, &digest)
                }
                Err(_) => true,
            };
            if unmodified {
                let _ = fs::remove_file(&retiredFile);
                let _ = fs::remove_file(targetCanonical.join(format!("{retired}.disabled")));
                let _ = fs::remove_file(targetCanonical.join(format!("{retired}.removed")));
            }
            state.remove(retired);
            dirty = true;
        }
    }

    let Ok(entries) = fs::read_dir(&sourceCanonical) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let fileName = entry.file_name().to_string_lossy().into_owned();
        let Some(name) = fileName.strip_suffix(".tool.js") else {
            continue;
        };
        if !validToolId(name) || crate::builtinTools::BuiltinToolRegistry::contains(name) {
            continue;
        }
        if targetCanonical.join(format!("{name}.removed")).exists()
            || legacyToolsDir
                .as_ref()
                .is_some_and(|dir| dir.join(format!("{name}.removed")).exists())
        {
            continue;
        }
        let Ok(sourceBytes) = fs::read(&path) else {
            continue;
        };
        let sourceHash = sha256Hex(&sourceBytes);
        let destPath = targetCanonical.join(&fileName);
        let isFirstInstall = !destPath.exists()
            && !state.contains_key(name)
            && !legacyToolsDir
                .as_ref()
                .is_some_and(|dir| dir.join(&fileName).exists());
        if destPath.exists() {
            let Ok(prevBytes) = fs::read(&destPath) else {
                continue;
            };
            let prevHash = sha256Hex(&prevBytes);
            if prevHash == sourceHash {
                if state.get(name).map(|e| e.hash.as_str()) != Some(sourceHash.as_str()) {
                    state.insert(name.to_owned(), BundledEntry { hash: sourceHash });
                    dirty = true;
                }
                continue;
            }
            let unmodifiedBundled = state
                .get(name)
                .is_some_and(|e| matchesBundledHash(&e.hash, &prevBytes, &prevHash));
            if !unmodifiedBundled {
                let prevVer = manifest::parse(name, &prevBytes)
                    .ok()
                    .and_then(|p| parseStrictSemver(p.manifest.version.as_str()).ok());
                let nextVer = manifest::parse(name, &sourceBytes)
                    .ok()
                    .and_then(|p| parseStrictSemver(p.manifest.version.as_str()).ok());
                if let (Some(pv), Some(nv)) = (prevVer, nextVer)
                    && nv <= pv
                {
                    continue;
                }
            }
        }
        if writeAtomicFile(&destPath, &sourceBytes).is_ok() {
            if isFirstInstall && name == "fishPet" {
                let disabledPath = targetCanonical.join("fishPet.disabled");
                if !disabledPath.exists() {
                    let _ = writeAtomicFile(&disabledPath, b"");
                }
            }
            state.insert(name.to_owned(), BundledEntry { hash: sourceHash });
            dirty = true;
        }
    }
    if dirty && let Ok(bytes) = serde_json::to_vec_pretty(&state) {
        let _ = writeAtomicFile(&statePath, &bytes);
    }
}

#[derive(Default, Serialize, Deserialize)]
struct BundledUmdEntry {
    hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
}

fn wyhashMum(a: u64, b: u64) -> u64 {
    let prod = u128::from(a).wrapping_mul(u128::from(b));
    (prod as u64) ^ ((prod >> 64) as u64)
}

/// 兼容旧 Bun 版 `Bun.hash(source).toString(16)`（wyhash final4，seed=0）。
fn wyhash64(data: &[u8]) -> u64 {
    const s0: u64 = 0xa076_1d64_78bd_642f;
    const s1: u64 = 0xe703_7ed1_a0b4_28db;
    const s2: u64 = 0x8ebc_6af0_9c88_c6e3;
    const s3: u64 = 0x5899_65cc_7537_4cc3;
    let r8 = |offset: usize| -> u64 {
        u64::from_le_bytes(data[offset..offset + 8].try_into().unwrap())
    };
    let r4 = |offset: usize| -> u64 {
        u64::from(u32::from_le_bytes(
            data[offset..offset + 4].try_into().unwrap(),
        ))
    };
    let mut seed = wyhashMum(s0, s1);
    let len = data.len();
    let (a, b) = if len <= 16 {
        if len >= 4 {
            let a = (r4(0) << 32) | r4((len >> 3) << 2);
            let b = (r4(len - 4) << 32) | r4(len - 4 - ((len >> 3) << 2));
            (a, b)
        } else if len > 0 {
            let a = (u64::from(data[0]) << 16)
                | (u64::from(data[len >> 1]) << 8)
                | u64::from(data[len - 1]);
            (a, 0)
        } else {
            (0, 0)
        }
    } else {
        let mut i = len;
        let mut p = 0usize;
        if i > 48 {
            let mut see1 = seed;
            let mut see2 = seed;
            while i > 48 {
                seed = wyhashMum(r8(p) ^ s1, r8(p + 8) ^ seed);
                see1 = wyhashMum(r8(p + 16) ^ s2, r8(p + 24) ^ see1);
                see2 = wyhashMum(r8(p + 32) ^ s3, r8(p + 40) ^ see2);
                p += 48;
                i -= 48;
            }
            seed ^= see1 ^ see2;
        }
        while i > 16 {
            seed = wyhashMum(r8(p) ^ s1, r8(p + 8) ^ seed);
            p += 16;
            i -= 16;
        }
        (r8(p + i - 16), r8(p + i - 8))
    };
    let prod = u128::from(a ^ s1).wrapping_mul(u128::from(b ^ seed));
    let lo = prod as u64;
    let hi = (prod >> 64) as u64;
    wyhashMum(lo ^ s0 ^ (len as u64), hi ^ s1)
}

pub(crate) fn matchesBundledHash(recorded: &str, bytes: &[u8], sha256: &str) -> bool {
    if recorded == sha256 {
        return true;
    }
    if (1..=16).contains(&recorded.len())
        && recorded.bytes().all(|b| b.is_ascii_hexdigit())
        && let Ok(expected) = u64::from_str_radix(recorded, 16)
    {
        return wyhash64(bytes) == expected;
    }
    false
}

/// 启动同步随包单文件 UMD 插件（节点 / 扩展），对齐旧 `initializeBundled.ts`：
/// - 尊重 `<name>.removed` 标记（`<name>.disabled` 仅控制运行期停用，不阻止更新文件内容）；
/// - 仅更新缺失或与上次随包哈希（含旧 Bun wyhash 格式）一致的文件；有用户修改时仅当随包版本严格更高才覆盖；
/// - 源版本无法解析时不覆盖；本地文件损坏而源版本有效时先备份为 `<文件名>.<哈希>.invalid` 再替换。
fn syncBundledUmdFiles(
    targetDir: &Path,
    sourceDir: Option<&Path>,
    revision: Option<&str>,
    validName: fn(&str) -> bool,
    parseVersion: fn(&str, &str) -> Option<String>,
) {
    let Some(sourceDir) = sourceDir else {
        return;
    };
    if !sourceDir.exists() {
        return;
    }
    let Ok(sourceCanonical) = dunce::canonicalize(sourceDir) else {
        return;
    };
    if fs::create_dir_all(targetDir).is_err() {
        return;
    }
    if fs::symlink_metadata(targetDir).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return;
    }
    let Ok(targetCanonical) = dunce::canonicalize(targetDir) else {
        return;
    };
    if sourceCanonical.starts_with(&targetCanonical) {
        return;
    }
    let statePath = targetCanonical.join("bundled.json");
    let mut state: BTreeMap<String, BundledUmdEntry> = fs::read(&statePath)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut dirty = false;

    let Ok(entries) = fs::read_dir(&sourceCanonical) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(fileType) = entry.file_type() else {
            continue;
        };
        if !fileType.is_file() {
            continue;
        }
        let fileName = entry.file_name().to_string_lossy().into_owned();
        let Some(name) = fileName.strip_suffix(".umd.js") else {
            continue;
        };
        if !validName(name) {
            continue;
        }
        if fs::symlink_metadata(targetCanonical.join(format!("{name}.removed"))).is_ok() {
            continue;
        }
        let destPath = targetCanonical.join(&fileName);
        let existingMeta = fs::symlink_metadata(&destPath).ok();
        if let Some(meta) = &existingMeta
            && !meta.is_file()
        {
            continue;
        }
        let Ok(sourceBytes) = fs::read(&path) else {
            continue;
        };
        let sourceHash = sha256Hex(&sourceBytes);
        if existingMeta.is_some() {
            let Ok(prevBytes) = fs::read(&destPath) else {
                continue;
            };
            let prevHash = sha256Hex(&prevBytes);
            if prevHash == sourceHash {
                let recorded = state.get(name);
                if recorded.map(|e| e.hash.as_str()) != Some(sourceHash.as_str())
                    || recorded.and_then(|e| e.revision.as_deref()) != revision
                {
                    state.insert(
                        name.to_owned(),
                        BundledUmdEntry {
                            hash: sourceHash,
                            revision: revision.map(str::to_owned),
                        },
                    );
                    dirty = true;
                }
                continue;
            }
            let unmodifiedBundled = state
                .get(name)
                .is_some_and(|e| matchesBundledHash(&e.hash, &prevBytes, &prevHash));
            if !unmodifiedBundled {
                let prevVer = std::str::from_utf8(&prevBytes)
                    .ok()
                    .and_then(|src| parseVersion(src, name))
                    .and_then(|ver| parseStrictSemver(&ver).ok());
                let nextVer = std::str::from_utf8(&sourceBytes)
                    .ok()
                    .and_then(|src| parseVersion(src, name))
                    .and_then(|ver| parseStrictSemver(&ver).ok());
                match (prevVer, nextVer) {
                    (Some(pv), Some(nv)) if nv <= pv => continue,
                    (_, None) => continue,
                    (None, Some(_)) => {
                        let backupPath =
                            targetCanonical.join(format!("{fileName}.{prevHash}.invalid"));
                        if !backupPath.exists() {
                            let _ = writeAtomicFile(&backupPath, &prevBytes);
                        }
                    }
                    (Some(_), Some(_)) => {}
                }
            }
        }
        if writeAtomicFile(&destPath, &sourceBytes).is_ok() {
            state.insert(
                name.to_owned(),
                BundledUmdEntry {
                    hash: sourceHash,
                    revision: revision.map(str::to_owned),
                },
            );
            dirty = true;
        }
    }
    if dirty && let Ok(bytes) = serde_json::to_vec_pretty(&state) {
        let _ = writeAtomicFile(&statePath, &bytes);
    }
}

/// 启动同步随包内置画布节点（`<data>/nodes`）。
pub fn syncBundledNodes(targetDir: &Path, sourceDir: Option<&Path>, revision: Option<&str>) {
    syncBundledUmdFiles(
        targetDir,
        sourceDir,
        revision,
        crate::routes::plugins::manifest::validCamelName,
        crate::routes::plugins::manifest::parseNodeVersion,
    );
}

/// 启动同步随包内置文件扩展（`<data>/ext`）。
pub fn syncBundledExt(targetDir: &Path, sourceDir: Option<&Path>, revision: Option<&str>) {
    syncBundledUmdFiles(
        targetDir,
        sourceDir,
        revision,
        crate::routes::plugins::manifest::validExtName,
        crate::routes::plugins::manifest::parseExtVersion,
    );
}

fn copyDirNoOverwrite(src: &Path, dst: &Path) -> std::io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(dst) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Ok(());
        }
    } else {
        fs::create_dir_all(dst)?;
    }
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let fileType = entry.file_type()?;
        if fileType.is_symlink() {
            continue;
        }
        let target = dst.join(entry.file_name());
        if fileType.is_dir() {
            if let Ok(meta) = fs::symlink_metadata(&target)
                && (meta.file_type().is_symlink() || !meta.is_dir())
            {
                continue;
            }
            copyDirNoOverwrite(&entry.path(), &target)?;
        } else if fileType.is_file() {
            if fs::symlink_metadata(&target).is_ok() {
                continue;
            }
            let bytes = fs::read(entry.path())?;
            let mut file = match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
            {
                Ok(file) => file,
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            };
            use std::io::Write;
            file.write_all(&bytes)?;
        }
    }
    Ok(())
}

/// 启动同步随包目录型资源（技能 `<data>/skills` 与团队 `<data>/agents`），对齐旧 `initializePlugins.ts`：
/// 仅在缺少 `initialized` 标记时做首次复制，不覆盖已有文件，保留用户后续一切修改与删除。
pub fn syncBundledDirectories(targetDir: &Path, sourceDir: Option<&Path>) {
    let Some(sourceDir) = sourceDir else {
        return;
    };
    let marker = targetDir.join("initialized");
    if fs::symlink_metadata(&marker).is_ok() {
        return;
    }
    if !sourceDir.exists() {
        return;
    }
    let Ok(sourceCanonical) = dunce::canonicalize(sourceDir) else {
        return;
    };
    let Ok(entries) = fs::read_dir(&sourceCanonical) else {
        return;
    };
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
            dirs.push(entry);
        }
    }
    if dirs.is_empty() {
        return;
    }
    if fs::create_dir_all(targetDir).is_err() {
        return;
    }
    if fs::symlink_metadata(targetDir).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return;
    }
    let Ok(targetCanonical) = dunce::canonicalize(targetDir) else {
        return;
    };
    if sourceCanonical.starts_with(&targetCanonical) {
        return;
    }
    for entry in dirs {
        let dest = targetCanonical.join(entry.file_name());
        if copyDirNoOverwrite(&entry.path(), &dest).is_err() {
            return;
        }
    }
    let markerPath = targetCanonical.join("initialized");
    let _ = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(markerPath);
}

// ---------------------------------------------------------------------------
// 安全 ZIP / TAR 打包与解包原语
// ---------------------------------------------------------------------------

fn safeArchiveSegment(part: &str) -> bool {
    if part.is_empty()
        || part == "."
        || part == ".."
        || part.ends_with(['.', ' '])
        || part.chars().any(|c| c < ' ' || "\\/<>:\"|?*".contains(c))
    {
        return false;
    }
    let base = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_lowercase();
    !reservedPluginNames.contains(&base.as_str())
}

fn normalizeArchivePath(raw: &str, isDir: bool) -> Result<String, InstallerError> {
    let mut path = raw;
    while let Some(rest) = path.strip_prefix("./") {
        path = rest.trim_start_matches('/');
    }
    if isDir {
        path = path.strip_suffix('/').unwrap_or(path);
    }
    if path.is_empty() && isDir {
        return Ok(String::new());
    }
    if path.is_empty()
        || path.encode_utf16().count() > 1024
        || !path.split('/').all(safeArchiveSegment)
    {
        return Err(InstallerError::bad("归档包包含不安全的文件路径"));
    }
    Ok(path.to_owned())
}

#[derive(Default)]
struct ArchivePathGuard {
    entries: HashSet<String>,
    nodes: HashMap<String, (String, bool)>,
}

impl ArchivePathGuard {
    fn add(&mut self, original: &str, isDir: bool) -> Result<String, InstallerError> {
        let path = normalizeArchivePath(original, isDir)?;
        if !self.entries.insert(path.to_ascii_lowercase()) {
            return Err(InstallerError::bad("归档包包含重名文件或目录"));
        }
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        for index in 1..=parts.len() {
            let nested = parts[..index].join("/");
            let dirFlag = index < parts.len() || isDir;
            let node = self
                .nodes
                .entry(nested.to_ascii_lowercase())
                .or_insert_with(|| (nested.clone(), dirFlag));
            if node.0 != nested || node.1 != dirFlag {
                return Err(InstallerError::bad("归档包包含冲突的文件或目录路径"));
            }
        }
        Ok(path)
    }
}

fn readLe16(data: &[u8], offset: usize) -> Result<u16, InstallerError> {
    let slice = data
        .get(offset..offset + 2)
        .ok_or_else(|| InstallerError::bad("ZIP 归档格式无效"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn readLe32(data: &[u8], offset: usize) -> Result<u32, InstallerError> {
    let slice = data
        .get(offset..offset + 4)
        .ok_or_else(|| InstallerError::bad("ZIP 归档格式无效"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// 限量安全解包普通 ZIP（拒绝 ZIP64、加密、符号链接、重叠条目、路径穿越与大小写冲突）。
pub(crate) fn unpackZip(
    data: &[u8],
    byteLimit: usize,
    entryLimit: usize,
) -> Result<BTreeMap<String, Vec<u8>>, InstallerError> {
    let last = data
        .len()
        .checked_sub(22)
        .ok_or_else(|| InstallerError::bad("ZIP 归档结尾无效"))?;
    let end = (data.len().saturating_sub(65557)..=last)
        .rev()
        .find(|&pos| {
            readLe32(data, pos).is_ok_and(|sig| sig == 0x0605_4b50)
                && readLe16(data, pos + 20)
                    .is_ok_and(|comment| pos + 22 + usize::from(comment) == data.len())
        })
        .ok_or_else(|| InstallerError::bad("ZIP 归档结尾无效"))?;
    let count = readLe16(data, end + 10)?;
    let start = readLe32(data, end + 16)? as usize;
    if readLe16(data, end + 4)? != 0
        || readLe16(data, end + 6)? != 0
        || readLe16(data, end + 8)? != count
        || count == 0xffff
        || start.checked_add(readLe32(data, end + 12)? as usize) != Some(end)
    {
        return Err(InstallerError::bad("请使用未分卷的普通 ZIP 包，不支持 ZIP64"));
    }
    let count = usize::from(count);
    if count > entryLimit {
        return Err(InstallerError::bad(format!(
            "归档包最多包含 {entryLimit} 个文件和目录"
        )));
    }
    struct ZipItem {
        path: String,
        directory: bool,
        size: usize,
        checksum: u32,
        deflated: bool,
        start: usize,
        end: usize,
        header: usize,
    }
    let mut guard = ArchivePathGuard::default();
    let mut items = Vec::with_capacity(count);
    let mut total = 0usize;
    let mut offset = start;
    for _ in 0..count {
        if offset + 46 > end || readLe32(data, offset)? != 0x0201_4b50 {
            return Err(InstallerError::bad("ZIP 目录无效"));
        }
        let flags = readLe16(data, offset + 8)?;
        let method = readLe16(data, offset + 10)?;
        let checksum = readLe32(data, offset + 16)?;
        let compressed = readLe32(data, offset + 20)?;
        let size = readLe32(data, offset + 24)?;
        let nameLen = usize::from(readLe16(data, offset + 28)?);
        let extraLen = usize::from(readLe16(data, offset + 30)?);
        let commentLen = usize::from(readLe16(data, offset + 32)?);
        let next = offset + 46 + nameLen + extraLen + commentLen;
        let header = readLe32(data, offset + 42)? as usize;
        if next > end || header.saturating_add(30) > start || readLe16(data, offset + 34)? != 0 {
            return Err(InstallerError::bad("ZIP 文件头无效"));
        }
        if flags & !0x080e != 0 || !matches!(method, 0 | 8) {
            return Err(InstallerError::bad(
                "ZIP 包不能加密，仅支持存储或 Deflate 压缩",
            ));
        }
        let nameSlice = data
            .get(offset + 46..offset + 46 + nameLen)
            .ok_or_else(|| InstallerError::bad("ZIP 文件名越界"))?;
        let original = std::str::from_utf8(nameSlice)
            .map_err(|_| InstallerError::bad("ZIP 文件名不是有效的 UTF-8"))?
            .trim_start_matches('\u{feff}');
        let attrs = readLe32(data, offset + 38)?;
        let kind = (attrs >> 16) & 0xf000;
        let directory = original.ends_with('/') || (attrs & 0x10 != 0) || kind == 0x4000;
        if !matches!(kind, 0 | 0x4000 | 0x8000) {
            return Err(InstallerError::bad("ZIP 包不能包含链接、设备或其他特殊文件"));
        }
        let path = guard.add(original, directory)?;
        total = total.saturating_add(size as usize);
        if size == u32::MAX || compressed == u32::MAX || total > byteLimit {
            return Err(InstallerError::tooLarge(format!(
                "ZIP 包解压后不能超过 {} MB",
                byteLimit / 1024 / 1024
            )));
        }
        if (directory && size != 0) || (method == 0 && compressed != size) {
            return Err(InstallerError::bad("ZIP 文件大小无效"));
        }
        if readLe32(data, header)? != 0x0403_4b50
            || readLe16(data, header + 6)? != flags
            || readLe16(data, header + 8)? != method
            || usize::from(readLe16(data, header + 26)?) != nameLen
        {
            return Err(InstallerError::bad("ZIP 条目头不一致"));
        }
        let contentStart = header + 30 + nameLen + usize::from(readLe16(data, header + 28)?);
        let contentEnd = contentStart.saturating_add(compressed as usize);
        if contentEnd > start
            || data.get(header + 30..header + 30 + nameLen) != Some(nameSlice)
        {
            return Err(InstallerError::bad("ZIP 条目数据越界或文件名不一致"));
        }
        if flags & 8 == 0
            && (readLe32(data, header + 14)? != checksum
                || readLe32(data, header + 18)? != compressed
                || readLe32(data, header + 22)? != size)
        {
            return Err(InstallerError::bad("ZIP 条目大小或校验值不一致"));
        }
        items.push(ZipItem {
            path,
            directory,
            size: size as usize,
            checksum,
            deflated: method == 8,
            start: contentStart,
            end: contentEnd,
            header,
        });
        offset = next;
    }
    if offset != end {
        return Err(InstallerError::bad("ZIP 目录长度不一致"));
    }
    items.sort_by_key(|item| item.header);
    let mut result = BTreeMap::new();
    let mut prevEnd = 0usize;
    for item in items {
        if item.header < prevEnd {
            return Err(InstallerError::bad("ZIP 包包含重叠条目"));
        }
        prevEnd = item.end;
        let raw = data
            .get(item.start..item.end)
            .ok_or_else(|| InstallerError::bad("ZIP 条目截断"))?;
        let content = if item.deflated {
            let limit = item.size.max(1);
            let mut out = Vec::new();
            DeflateDecoder::new(raw)
                .take(limit as u64 + 1)
                .read_to_end(&mut out)
                .ok()
                .filter(|_| out.len() <= limit)
                .ok_or_else(|| InstallerError::bad("ZIP 包损坏或实际解压大小超过声明值"))?;
            out
        } else {
            raw.to_vec()
        };
        if content.len() != item.size || crc32fast::hash(&content) != item.checksum {
            return Err(InstallerError::bad("ZIP 文件大小或 CRC-32 校验失败"));
        }
        let base = item.path.rsplit('/').next().unwrap_or_default();
        if !item.directory && !item.path.starts_with("__MACOSX/") && base != ".DS_Store" {
            result.insert(item.path, content);
        }
    }
    Ok(result)
}

/// 生成标准普通 Deflate ZIP（非 ZIP64，UTF-8 文件名标记 0x0800）。
pub(crate) fn packZip(entries: &BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>, InstallerError> {
    if entries.len() > maxArchiveEntries {
        return Err(InstallerError::bad("ZIP 条目过多"));
    }
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (path, content) in entries {
        let nameBytes = path.as_bytes();
        let nameLen = u16::try_from(nameBytes.len())
            .map_err(|_| InstallerError::bad("ZIP 文件名过长"))?;
        let rawSize = u32::try_from(content.len())
            .map_err(|_| InstallerError::tooLarge("ZIP 条目过大"))?;
        let crc = crc32fast::hash(content);
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::new(6));
        encoder
            .write_all(content)
            .map_err(|e| InstallerError::gateway(500, format!("ZIP 压缩失败：{e}")))?;
        let compressed = encoder
            .finish()
            .map_err(|e| InstallerError::gateway(500, format!("ZIP 压缩失败：{e}")))?;
        let compSize = u32::try_from(compressed.len())
            .map_err(|_| InstallerError::tooLarge("ZIP 压缩数据过大"))?;
        let localOffset = u32::try_from(out.len())
            .map_err(|_| InstallerError::tooLarge("ZIP 总大小超出普通 ZIP 上限"))?;
        let flags: u16 = 0x0800; // UTF-8
        let method: u16 = 8; // Deflate

        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&compSize.to_le_bytes());
        out.extend_from_slice(&rawSize.to_le_bytes());
        out.extend_from_slice(&nameLen.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nameBytes);
        out.extend_from_slice(&compressed);

        // Central directory header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&((3u16 << 8) | 20u16).to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&flags.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&compSize.to_le_bytes());
        central.extend_from_slice(&rawSize.to_le_bytes());
        central.extend_from_slice(&nameLen.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        let externalAttrs: u32 = (0o100_644u32) << 16;
        central.extend_from_slice(&externalAttrs.to_le_bytes());
        central.extend_from_slice(&localOffset.to_le_bytes());
        central.extend_from_slice(nameBytes);
    }
    let cdOffset = u32::try_from(out.len())
        .map_err(|_| InstallerError::tooLarge("ZIP 总大小超出上限"))?;
    let cdSize = u32::try_from(central.len())
        .map_err(|_| InstallerError::tooLarge("ZIP 目录超出上限"))?;
    let count = u16::try_from(entries.len())
        .map_err(|_| InstallerError::bad("ZIP 条目过多"))?;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cdSize.to_le_bytes());
    out.extend_from_slice(&cdOffset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

/// 限量安全解包普通 USTAR `.tar` / `.tar.gz` / `.tgz`（拒绝链接、设备与 PAX/GNU 扩展）。
pub(crate) fn unpackTarArchive(
    bytes: &[u8],
    byteLimit: usize,
    entryLimit: usize,
) -> Result<BTreeMap<String, Vec<u8>>, InstallerError> {
    let owned: Vec<u8>;
    let tar: &[u8] = if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let mut out = Vec::new();
        GzDecoder::new(bytes)
            .take(byteLimit as u64 + 1)
            .read_to_end(&mut out)
            .map_err(|_| InstallerError::bad("技能压缩包损坏"))?;
        if out.len() > byteLimit {
            return Err(InstallerError::tooLarge("技能包解压后不能超过 20 MB"));
        }
        owned = out;
        &owned
    } else {
        bytes
    };
    if tar.len() > byteLimit || !tar.len().is_multiple_of(512) {
        return Err(InstallerError::bad("技能压缩包无效或解压后超过 20 MB"));
    }
    let field = |header: &[u8], start: usize, len: usize| -> Result<String, InstallerError> {
        let slice = &header[start..start + len];
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        let text = std::str::from_utf8(&slice[..end])
            .map_err(|_| InstallerError::bad("技能包文件名不是有效的 UTF-8"))?;
        Ok(text.to_owned())
    };
    let mut guard = ArchivePathGuard::default();
    let mut result = BTreeMap::new();
    let mut offset = 0usize;
    let mut count = 0usize;
    while offset < tar.len() {
        let header = &tar[offset..offset + 512];
        if header.iter().all(|&b| b == 0) {
            if tar[offset..].iter().any(|&b| b != 0) {
                return Err(InstallerError::bad("技能包结尾包含额外数据"));
            }
            break;
        }
        count += 1;
        if count > entryLimit {
            return Err(InstallerError::bad(format!(
                "技能包最多包含 {entryLimit} 个文件和目录"
            )));
        }
        let checksumStr = field(header, 148, 8)?;
        let checksumTrim = checksumStr.trim();
        let expected = u32::from_str_radix(checksumTrim, 8)
            .map_err(|_| InstallerError::bad("技能包文件头无效"))?;
        let sum: u32 = header
            .iter()
            .enumerate()
            .map(|(i, &b)| if (148..156).contains(&i) { 32u32 } else { u32::from(b) })
            .sum();
        if expected != sum {
            return Err(InstallerError::bad("技能包文件头校验失败"));
        }
        let sizeStr = field(header, 124, 12)?;
        let size = usize::from_str_radix(sizeStr.trim(), 8)
            .map_err(|_| InstallerError::bad("技能包文件大小无效"))?;
        let typeflag = header[156];
        let isDir = typeflag == b'5';
        if !matches!(typeflag, 0 | b'0' | b'5') {
            return Err(InstallerError::bad(
                "技能包不能包含链接、设备或 PAX/GNU 扩展条目，请使用普通 tar 格式",
            ));
        }
        let padded = size.div_ceil(512) * 512;
        if (isDir && size != 0) || offset + 512 + padded > tar.len() {
            return Err(InstallerError::bad("技能包文件大小无效"));
        }
        let magic = field(header, 257, 6)?;
        let prefix = if magic == "ustar" {
            field(header, 345, 155)?
        } else {
            String::new()
        };
        let name = field(header, 0, 100)?;
        let original = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let path = guard.add(&original, isDir)?;
        if !isDir {
            let content = tar[offset + 512..offset + 512 + size].to_vec();
            result.insert(path, content);
        }
        offset += 512 + padded;
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// 技能安装（全局原子目录替换 + 事务日志恢复 + 版本回退拒绝）
// ---------------------------------------------------------------------------

pub(crate) fn parseSkillFrontmatter(content: &str) -> Result<(Map<String, Value>, String), InstallerError> {
    let text = content
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    if !text.starts_with("---\n") {
        return Err(InstallerError::bad("SKILL.md 缺少 YAML 前言"));
    }
    let Some(end) = text[4..].find("\n---").map(|i| i + 4) else {
        return Err(InstallerError::bad("SKILL.md 前言 YAML 格式无效"));
    };
    let yaml = &text[4..end];
    let afterFence = &text[end + 4..];
    let body = afterFence
        .strip_prefix('\n')
        .unwrap_or(afterFence)
        .to_owned();
    let parsed: Value = serde_yaml_ng::from_str(yaml)
        .map_err(|_| InstallerError::bad("SKILL.md 前言 YAML 格式无效"))?;
    let Some(map) = parsed.as_object().cloned() else {
        return Err(InstallerError::bad("SKILL.md 前言必须是 YAML 对象"));
    };
    Ok((map, body))
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallSkillOutcome {
    pub name: String,
    pub version: String,
}

/// 全局技能原子安装/升级（支持 `.md` / `.zip` / `.tar` / `.tar.gz` / `.tgz`，版本回退拒绝与中断恢复）。
#[allow(clippy::too_many_arguments)]
pub fn installGlobalSkill(
    dataRoot: &Path,
    productBundle: Option<&Path>,
    builtinDir: Option<&Path>,
    fileName: &str,
    bytes: &[u8],
    force: bool,
    guardBuiltin: bool,
    cancel: &CancellationToken,
) -> Result<InstallSkillOutcome, InstallerError> {
    if cancel.is_cancelled() {
        return Err(InstallerError::conflict("安装已取消"));
    }
    if fileName.is_empty() || fileName.len() > 128 || fileName.contains(['/', '\\']) {
        return Err(InstallerError::bad("技能文件名无效"));
    }
    if bytes.is_empty() {
        return Err(InstallerError::bad("技能文件不能为空"));
    }
    if bytes.len() > maxArtifactBytes {
        return Err(InstallerError::tooLarge("技能文件不能超过 20 MB"));
    }
    let lower = fileName.to_ascii_lowercase();
    let files = if lower.ends_with(".md") {
        BTreeMap::from([("SKILL.md".to_owned(), bytes.to_vec())])
    } else if lower.ends_with(".zip") {
        unpackZip(bytes, maxArtifactBytes, maxArchiveEntries)?
    } else if lower.ends_with(".tar") || lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        unpackTarArchive(bytes, maxArtifactBytes, maxArchiveEntries)?
    } else {
        return Err(InstallerError::bad(
            "请选择 .zip、.md、.tar、.tar.gz 或 .tgz 技能文件",
        ));
    };

    let manifests: Vec<&String> = files
        .keys()
        .filter(|p| p.as_str() == "SKILL.md" || p.ends_with("/SKILL.md"))
        .collect();
    if manifests.len() != 1 {
        return Err(InstallerError::bad("技能包必须包含且仅包含一个 SKILL.md"));
    }
    let manifestPath = manifests[0].clone();
    let prefix = &manifestPath[..manifestPath.len() - "SKILL.md".len()];
    if files.keys().any(|p| !p.starts_with(prefix)) {
        return Err(InstallerError::bad("技能资源必须全部位于 SKILL.md 所在目录内"));
    }
    let mainText = std::str::from_utf8(&files[&manifestPath])
        .map_err(|_| InstallerError::bad("SKILL.md 不是有效的 UTF-8 文本"))?;
    let (frontmatter, body) = parseSkillFrontmatter(mainText)?;
    let Some(name) = frontmatter.get("name").and_then(Value::as_str) else {
        return Err(InstallerError::bad("SKILL.md 缺少 name 字段"));
    };
    if !validSkillName(name) {
        return Err(InstallerError::bad(
            "技能 name 必须为不超过 64 字符的小驼峰或短横线名称",
        ));
    }
    if guardBuiltin && isBuiltinSkill(productBundle, builtinDir, name) {
        return Err(InstallerError::forbidden(format!(
            "禁止改动或覆盖系统内置技能“{name}”"
        )));
    }
    if frontmatter.contains_key("github") {
        return Err(InstallerError::bad(
            "SKILL.md 不支持已移除的 github 字段，请使用 metadata.repository",
        ));
    }
    let Some(description) = frontmatter.get("description").and_then(Value::as_str) else {
        return Err(InstallerError::bad("SKILL.md 缺少 description 字段"));
    };
    if description.trim().is_empty() || description.encode_utf16().count() > 1024 {
        return Err(InstallerError::bad("SKILL.md 的 description 必须为 1 至 1024 字符"));
    }
    if body.trim().is_empty() {
        return Err(InstallerError::bad("SKILL.md 正文不能为空"));
    }
    let meta = frontmatter
        .get("metadata")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if meta.contains_key("github") {
        return Err(InstallerError::bad(
            "SKILL.md 的 metadata.github 已移除，请使用 metadata.repository",
        ));
    }
    let version = meta
        .get("version")
        .and_then(Value::as_str)
        .ok_or_else(|| InstallerError::bad("SKILL.md 的 metadata.version 必须是严格 SemVer 2.0.0"))?;
    let parsedVer = parseStrictSemver(version)?.to_string();

    let skillsDir = dataRoot.join("skills");
    fs::create_dir_all(&skillsDir)
        .map_err(|e| InstallerError::gateway(500, format!("无法创建技能目录：{e}")))?;
    ensureNotSymlink(&skillsDir, "技能目录")?;
    let canonicalSkills = dunce::canonicalize(&skillsDir)
        .map_err(|e| InstallerError::gateway(500, format!("无法解析技能目录：{e}")))?;
    let lockKey = PathKey::resolve(&canonicalSkills)
        .map_err(|e| InstallerError::gateway(500, e.to_string()))?;
    let scope = Uuid::new_v4().to_string();
    let _lock = WriteQueue::global()
        .acquireLocal(
            std::slice::from_ref(&lockKey),
            LockKind::Write,
            false,
            Some(&scope),
            Some(lockWait),
        )
        .map_err(|e| InstallerError::conflict(format!("技能目录正被占用：{e}")))?;

    recoverNamedJournal(dataRoot, "skills", name);

    let existingEntry = fs::read_dir(&skillsDir)
        .map_err(|e| InstallerError::gateway(500, format!("无法读取技能目录：{e}")))?
        .flatten()
        .find_map(|entry| {
            let entryName = entry.file_name().to_string_lossy().into_owned();
            entryName.eq_ignore_ascii_case(name).then_some(entryName)
        });
    if let Some(ref existing) = existingEntry
        && existing != name
    {
        return Err(InstallerError::conflict(format!(
            "技能目录“{existing}”与“{name}”大小写冲突，请先统一名称"
        )));
    }
    let targetDir = skillsDir.join(name);
    if existingEntry.is_some() {
        ensureNotSymlink(&targetDir, "现有技能目录")?;
        if !targetDir.is_dir() {
            return Err(InstallerError::forbidden("现有技能必须是独立的普通目录"));
        }
        let mainPath = targetDir.join("SKILL.md");
        ensureNotSymlink(&mainPath, "现有技能主文件")?;
        if !mainPath.is_file() {
            return Err(InstallerError::forbidden("现有技能主文件必须是普通文件"));
        }
        if !force {
            let prevVer = fs::read_to_string(&mainPath)
                .ok()
                .and_then(|s| parseSkillFrontmatter(&s).ok())
                .and_then(|(fm, _)| {
                    fm.get("metadata")
                        .and_then(Value::as_object)
                        .and_then(|m| m.get("version"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                });
            requireNewerVersion(prevVer.as_deref(), &parsedVer, &format!("技能“{name}”"))?;
        }
    }

    if cancel.is_cancelled() {
        return Err(InstallerError::conflict("安装已取消"));
    }

    let runId = format!("{name}-{}", Uuid::new_v4());
    let stagingRoot = skillsDir.join(".staging");
    let runDir = stagingRoot.join(&runId);
    let stagedDir = runDir.join("new");
    let backupDir = runDir.join("backup");
    let journalPath = stagingRoot.join(format!("{name}.journal.json"));
    fs::create_dir_all(&stagedDir)
        .map_err(|e| InstallerError::gateway(500, format!("无法创建技能暂存目录：{e}")))?;

    for (entryPath, content) in &files {
        let rel = &entryPath[prefix.len()..];
        let dest = stagedDir.join(rel);
        if let Some(parent) = dest.parent()
            && let Err(err) = fs::create_dir_all(parent)
        {
            let _ = fs::remove_dir_all(&runDir);
            return Err(InstallerError::gateway(500, format!("写入技能暂存文件失败：{err}")));
        }
        if let Err(err) = writeAtomicFile(&dest, content) {
            let _ = fs::remove_dir_all(&runDir);
            return Err(InstallerError::gateway(500, format!("写入技能暂存文件失败：{err}")));
        }
    }

    let journal = UpgradeJournal {
        id: name.to_owned(),
        kind: "skill".to_owned(),
        phase: "replacing".to_owned(),
        stagingDir: format!(".staging/{runId}/new"),
        backupDir: format!(".staging/{runId}/backup"),
        targetDir: name.to_owned(),
        hadPrevious: existingEntry.is_some(),
        previousSha256: None,
        newSha256: sha256Hex(bytes),
        previousGrant: None,
    };
    let journalBytes = serde_json::to_vec_pretty(&journal)
        .map_err(|e| InstallerError::gateway(500, format!("无法序列化事务日志：{e}")))?;
    if let Err(err) = writeAtomicFile(&journalPath, &journalBytes) {
        let _ = fs::remove_dir_all(&runDir);
        return Err(InstallerError::gateway(500, format!("写入事务日志失败：{err}")));
    }

    if existingEntry.is_some()
        && let Err(err) = fs::rename(&targetDir, &backupDir)
    {
        let _ = fs::remove_file(&journalPath);
        let _ = fs::remove_dir_all(&runDir);
        return Err(InstallerError::gateway(500, format!("备份旧版本技能失败：{err}")));
    }
    if let Err(err) = fs::rename(&stagedDir, &targetDir) {
        if existingEntry.is_some() && backupDir.exists() {
            let _ = fs::rename(&backupDir, &targetDir);
        }
        let _ = fs::remove_file(&journalPath);
        let _ = fs::remove_dir_all(&runDir);
        return Err(InstallerError::gateway(500, format!("替换技能目录失败：{err}")));
    }

    // 确保新安装技能在 settings.json 中处于启用态。
    if let Ok(store) = SettingsStore::open(dataRoot) {
        let skillName = name.to_owned();
        let _ = store.updateIf(|map| {
            let Some(list) = map.get_mut("disabledSkills").and_then(Value::as_array_mut) else {
                return Ok(((), false));
            };
            let before = list.len();
            list.retain(|item| item.as_str() != Some(skillName.as_str()));
            Ok(((), list.len() != before))
        });
    }

    let mut committed = journal;
    committed.phase = "committed".to_owned();
    if let Ok(bytes) = serde_json::to_vec_pretty(&committed) {
        let _ = writeAtomicFile(&journalPath, &bytes);
    }
    let _ = fs::remove_file(&journalPath);
    let _ = fs::remove_dir_all(&runDir);

    Ok(InstallSkillOutcome {
        name: name.to_owned(),
        version: parsedVer,
    })
}

// ---------------------------------------------------------------------------
// 远端下载（公网地址校验 + 禁私网/回环 + 限速/限量/限重定向）
// ---------------------------------------------------------------------------

fn parseRemoteUrl(raw: &str) -> Result<Url, InstallerError> {
    let url = Url::parse(raw)
        .map_err(|_| InstallerError::bad("下载地址格式无效，请提供完整的 HTTP / HTTPS 文件地址"))?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(InstallerError::bad("仅支持不含账号密码的 HTTP / HTTPS 地址"));
    }
    Ok(url)
}

async fn downloadRemote(
    initial: &Url,
    limit: usize,
    label: &str,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, InstallerError> {
    let mut current = initial.clone();
    for redirects in 0..=maxRedirects {
        if cancel.is_cancelled() {
            return Err(InstallerError::conflict("下载已取消"));
        }
        let host = current
            .host_str()
            .ok_or_else(|| InstallerError::bad("下载地址缺少主机名"))?
            .to_owned();
        let port = current
            .port_or_known_default()
            .ok_or_else(|| InstallerError::bad("下载地址端口无效"))?;
        let client = outbound::checked(&host, port)
            .await
            .map_err(|e| InstallerError::gateway(e.status, e.message))?;
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(InstallerError::conflict("下载已取消")),
            res = tokio::time::timeout(remoteTimeout, client.get(current.as_str()).send()) => match res {
                Err(_) => return Err(InstallerError::gateway(504, format!("{label}下载超时（30 秒）"))),
                Ok(Err(_)) => return Err(InstallerError::gateway(502, format!("{label}下载连接失败，请检查网络、下载域名和 HTTPS 证书"))),
                Ok(Ok(resp)) => resp,
            }
        };
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let Some(location) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                return Err(InstallerError::gateway(
                    502,
                    format!("{label}下载失败：重定向缺少 Location"),
                ));
            };
            if redirects == maxRedirects {
                return Err(InstallerError::gateway(
                    502,
                    format!("{label}下载失败：重定向超过 {maxRedirects} 次"),
                ));
            }
            current = current
                .join(location)
                .map_err(|_| InstallerError::gateway(502, format!("{label}重定向地址无效")))?;
            current = parseRemoteUrl(current.as_str())?;
            continue;
        }
        if !resp.status().is_success() {
            return Err(InstallerError::gateway(
                502,
                format!("{label}下载失败（HTTP {status}）"),
            ));
        }
        let bytes = tokio::select! {
            _ = cancel.cancelled() => return Err(InstallerError::conflict("下载已取消")),
            res = tokio::time::timeout(remoteTimeout, outbound::body(resp, limit)) => match res {
                Err(_) => return Err(InstallerError::gateway(504, format!("{label}下载超时（30 秒）"))),
                Ok(Err(e)) => return Err(InstallerError::gateway(e.status, e.message)),
                Ok(Ok(bytes)) => bytes,
            }
        };
        if bytes.is_empty() {
            return Err(InstallerError::gateway(502, format!("{label}文件内容为空")));
        }
        return Ok(bytes);
    }
    Err(InstallerError::bad("下载地址无效"))
}
