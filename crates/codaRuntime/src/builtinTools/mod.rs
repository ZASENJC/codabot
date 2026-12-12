//! 原生 Rust 内置工具宿主框架（R3-Core）：
//! - `BuiltinToolPlugin`：内置工具统一接口，声明元数据、配置规则、配置校验、工具描述符、执行与管理动作；
//! - `BuiltinToolRegistry`：原生内置工具注册表；
//! - 磁盘启停（`.disabled`）、卸载（`.removed`）、首装默认禁用（`.initialized`）与遗留 `.tool.js` 自动清理；
//! - `BuiltinToolExecutor`：实现 `ApprovedExecutor`，完整走过 `reviewToolCall()` 与 `ApprovedCall` 审查及脱敏链。
#![allow(non_snake_case, non_upper_case_globals)]

mod askUser;
mod biliEyes;
mod browser;
mod browserAgent;
#[cfg(all(feature = "harness", any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) use browser::{normalizeHostResult as normalizeBrowserHostResult, parseBrowserArgs};
#[cfg(any(
    feature = "science",
    all(feature = "harness", any(target_os = "linux", target_os = "macos", windows))
))]
pub(crate) use browser::{browserParameters, browserPrompt, browserToolDescription};
#[cfg(feature = "science")]
pub(crate) use browser::{BrowserTurnCall, callBrowser};
mod canvas;
mod exfilCard;
pub mod ffmpeg;
pub mod files;
#[cfg(feature = "harness")]
mod harnessRemote;
#[cfg(feature = "harness")]
mod harnessRemoteCaller;
#[cfg(feature = "harness")]
mod harnessRemoteCards;
#[cfg(feature = "harness")]
mod harnessRemoteFiles;
#[cfg(feature = "harness")]
mod harnessRemoteGate;
#[cfg(feature = "harness")]
mod harnessRemoteSync;
#[cfg(feature = "harness")]
mod harnessRemoteTerminal;
#[cfg(feature = "harness")]
pub(crate) use harnessRemoteGate::{syncGateFor, withheldInstructions};
#[cfg(feature = "harness")]
pub(crate) use harnessRemote::{runExternal, toolkitInstructions, toolkitSpecs};
#[cfg(feature = "harness")]
pub(crate) use harnessRemoteCaller::RemoteCaller;
#[cfg(feature = "bot")]
mod fishPet;
#[cfg(feature = "bot")]
mod mailbox;
pub mod mediaGeneration;
pub mod pluginBuilder;
#[cfg(feature = "bot")]
mod permissionConnector;
#[cfg(feature = "bot")]
mod qqOfficial;
pub mod skillOperator;
pub mod webFetch;
mod webSearch;
#[cfg(feature = "work")]
pub mod notionImport;
#[cfg(feature = "work")]
pub mod workspace;

pub use files::migrateLegacyWorkspaceToolToFiles;

use crate::{
    approval::{ApprovedCall, CapabilityConfirmer},
    driver::{ApprovedExecutor, UpdateSink, toolResult},
    files::WorkspaceMode,
    interactions::{CommittedAnswer, PageInteractions},
    plugins::{
        CallKind, PluginRuntime, PluginServices, TrustedContext, WorkspaceAccess,
        installer::{matchesBundledHash, sha256Hex, writeAtomicFile},
        openPluginKv, validId,
    },
};
use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use coda_contracts::{HostFailure, HostId, KernelToolResult, ToolDescriptor};
use coda_core::credentials::Vault;
use coda_host::{BoxFuture, KvStore, VaultContext};
use coda_kernel::embedded::CancellationToken;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const maxLegacyToolBytes: usize = 20 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct BuiltinToolSpec {
    pub descriptor: ToolDescriptor,
    pub guidelines: Vec<String>,
    pub label: Option<String>,
    pub executionMode: Option<String>,
}

pub struct BuiltinToolOutput {
    pub result: KernelToolResult,
    pub answerProofs: Vec<CommittedAnswer>,
}

impl BuiltinToolOutput {
    pub fn fromResult(result: KernelToolResult) -> Self {
        Self {
            result,
            answerProofs: Vec::new(),
        }
    }
}

impl From<KernelToolResult> for BuiltinToolOutput {
    fn from(result: KernelToolResult) -> Self {
        Self::fromResult(result)
    }
}

pub struct BuiltinCallContext<'a> {
    pub pluginId: &'a str,
    pub trusted: &'a TrustedContext,
    pub config: &'a Map<String, Value>,
    pub dataRoot: &'a Path,
    pub profile: &'a str,
    pub services: &'a PluginServices,
    pub runtime: &'a Arc<PluginRuntime>,
    pub host: Option<&'a Arc<crate::desktop::DesktopHost>>,
    pub model: Option<&'a Arc<crate::model::BoundModel>>,
    pub pages: Option<&'a Arc<PageInteractions>>,
    pub workspaceAccess: Option<&'a WorkspaceAccess>,
    pub callKind: CallKind,
    pub toolCallId: &'a str,
    /// 所属对话回合；后台与管理调用为空串。
    pub runId: &'a str,
    /// 回合结束时取消（后台与管理调用为永不取消的新令牌）。
    pub runEnd: CancellationToken,
    /// 回合安全护栏（后台与管理调用为 `None`）。
    pub turnGuard: Option<crate::approval::TurnGuard>,
    pub capabilityConfirmer: Option<&'a CapabilityConfirmer>,
    pub update: Option<&'a UpdateSink>,
    pub cancel: CancellationToken,
}

impl BuiltinCallContext<'_> {
    /// 打开与原 QuickJS `kv.*` 完全同路径、同锁、同作用域的 `KvStore`。
    pub fn openKv(&self) -> Result<KvStore, HostFailure> {
        if self.trusted.restricted {
            return Err(hostFailure(403, "FORBIDDEN", "受限回合不允许访问插件存储"));
        }
        openPluginKv(
            &self.dataRoot.join("pluginKv"),
            self.profile,
            self.pluginId,
            self.pluginId,
            self.trusted.accountScope.as_deref(),
        )
    }

    /// 构造与原 QuickJS `secretStore.*` 同作用域的 `VaultContext`。
    pub fn openVault(&self) -> Result<VaultContext, HostFailure> {
        if self.trusted.restricted {
            return Err(hostFailure(403, "FORBIDDEN", "受限回合不允许访问凭据库"));
        }
        let account = self.trusted.accountScope.as_deref().unwrap_or("local");
        VaultContext::new(self.profile, self.pluginId, self.pluginId, account)
    }

    /// 打开底层 OS 钥匙串 `Vault` 实例（明文凭据绝不离开 Rust）。
    pub fn openVaultStore(&self) -> Result<Vault, HostFailure> {
        let ctx = self.openVault()?;
        Vault::plugin(&ctx.profile, &ctx.principal, &ctx.instance, &ctx.account)
            .map_err(|err| hostFailure(i64::from(err.status()), err.code(), "凭据库不可用"))
    }

    pub fn emitUpdate(&self, partial: KernelToolResult) {
        if let Some(sink) = self.update {
            sink(partial);
        }
    }
}

pub struct BuiltinManageContext<'a> {
    pub pluginId: &'a str,
    pub trusted: &'a TrustedContext,
    pub config: &'a Map<String, Value>,
    pub configRevision: &'a str,
    pub dataRoot: &'a Path,
    pub profile: &'a str,
    pub services: &'a PluginServices,
    pub runtime: &'a Arc<PluginRuntime>,
    pub callKind: CallKind,
    pub callId: &'a str,
    pub cancel: CancellationToken,
}

impl BuiltinManageContext<'_> {
    /// 打开与原 QuickJS `kv.*` 完全同路径、同锁、同作用域的 `KvStore`。
    pub fn openKv(&self) -> Result<KvStore, HostFailure> {
        if self.trusted.restricted {
            return Err(hostFailure(403, "FORBIDDEN", "受限回合不允许访问插件存储"));
        }
        openPluginKv(
            &self.dataRoot.join("pluginKv"),
            self.profile,
            self.pluginId,
            self.pluginId,
            self.trusted.accountScope.as_deref(),
        )
    }

    /// 构造与原 QuickJS `secretStore.*` 同作用域的 `VaultContext`。
    pub fn openVault(&self) -> Result<VaultContext, HostFailure> {
        if self.trusted.restricted {
            return Err(hostFailure(403, "FORBIDDEN", "受限回合不允许访问凭据库"));
        }
        let account = self.trusted.accountScope.as_deref().unwrap_or("local");
        VaultContext::new(self.profile, self.pluginId, self.pluginId, account)
    }

    /// 打开底层 OS 钥匙串 `Vault` 实例（明文凭据绝不离开 Rust）。
    pub fn openVaultStore(&self) -> Result<Vault, HostFailure> {
        let ctx = self.openVault()?;
        Vault::plugin(&ctx.profile, &ctx.principal, &ctx.instance, &ctx.account)
            .map_err(|err| hostFailure(i64::from(err.status()), err.code(), "凭据库不可用"))
    }
}

pub trait BuiltinToolPlugin: Send + Sync + std::any::Any {
    fn id(&self) -> &'static str;
    fn displayName(&self) -> &'static str;
    fn description(&self) -> &'static str;

    fn version(&self) -> &'static str {
        "0.0.1"
    }

    fn author(&self) -> &'static str {
        "Coda Bot"
    }

    fn repository(&self) -> &'static str {
        "https://github.com/ZASENJC/codabot"
    }

    fn license(&self) -> &'static str {
        "MIT"
    }

    fn readme(&self) -> &'static str {
        ""
    }

    fn prompt(&self) -> &'static str {
        ""
    }

    fn disabledOnFirstInstall(&self) -> bool {
        false
    }

    fn configComponent(&self) -> bool {
        false
    }

    fn components(&self) -> &'static [&'static str] {
        &[]
    }

    fn configRules(&self) -> Vec<Value> {
        Vec::new()
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        Ok(merged)
    }

    fn describeTools(&self, config: &Map<String, Value>) -> Vec<BuiltinToolSpec>;

    fn executionTimeout(&self, _toolName: &str) -> Duration {
        match self.id() {
            "askUser" => Duration::from_secs(1800),
            "ffmpeg" | "mediaGeneration" => Duration::from_secs(660),
            _ => Duration::from_secs(120),
        }
    }

    fn execute<'a>(
        &'a self,
        ctx: BuiltinCallContext<'a>,
        toolName: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<BuiltinToolOutput, HostFailure>>;

    fn manage<'a>(
        &'a self,
        _ctx: BuiltinManageContext<'a>,
        _action: &'a str,
        _input: Map<String, Value>,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async {
            Err(hostFailure(
                400,
                "INVALID_INPUT",
                "该内置工具不支持管理动作",
            ))
        })
    }
}

pub struct BuiltinToolRegistry;

/// 全部 18 个原生 Rust 内置插件权威表（其中 `workspace`、`notionImport` 受 `feature = "work"` 门控，`harnessRemote` 受 `feature = "harness"` 门控）。
const registeredBuiltinTools: &[&'static dyn BuiltinToolPlugin] = &[
    &files::FilesBuiltinToolPlugin,
    #[cfg(feature = "work")]
    &workspace::WorkspaceBuiltinToolPlugin,
    #[cfg(feature = "work")]
    &notionImport::NotionImportPlugin,
    &ffmpeg::ffmpegPlugin,
    &mediaGeneration::mediaGenerationPlugin,
    &pluginBuilder::pluginBuilderPlugin,
    &webFetch::webFetchPlugin,
    &skillOperator::skillOperatorPlugin,
    #[cfg(feature = "harness")]
    &harnessRemote::plugin,
    &askUser::plugin,
    &browser::plugin,
    &canvas::plugin,
    &webSearch::plugin,
    #[cfg(feature = "bot")]
    &fishPet::plugin,
    &biliEyes::plugin,
    #[cfg(feature = "bot")]
    &mailbox::plugin,
    #[cfg(feature = "bot")]
    &qqOfficial::plugin,
    #[cfg(feature = "bot")]
    &permissionConnector::plugin,
];

impl BuiltinToolRegistry {
    pub fn all() -> &'static [&'static dyn BuiltinToolPlugin] {
        registeredBuiltinTools
    }

    pub fn get(id: &str) -> Option<&'static dyn BuiltinToolPlugin> {
        Self::all().iter().copied().find(|plugin| plugin.id() == id)
    }

    pub fn contains(id: &str) -> bool {
        Self::get(id).is_some()
    }
}

/// 递归提取 `configRules` 中的 `field` 与默认 `value`，并用 `saved` 逐字段覆盖（与 `installer::collectConfigRuleDefaults` 一致）。
pub fn mergeRuleDefaults(rules: &[Value], saved: Option<&Value>) -> Map<String, Value> {
    let mut merged = Map::new();
    fn visit(items: &[Value], defaults: &mut Map<String, Value>) {
        for item in items {
            let Some(rule) = item.as_object() else {
                continue;
            };
            if let Some(field) = rule.get("field").and_then(Value::as_str)
                && let Some(val) = rule.get("value")
            {
                defaults.insert(field.to_owned(), val.clone());
            }
            if let Some(children) = rule.get("children").and_then(Value::as_array) {
                visit(children, defaults);
            }
            if let Some(controls) = rule.get("control").and_then(Value::as_array) {
                for branch in controls {
                    if let Some(sub) = branch.get("rule").and_then(Value::as_array) {
                        visit(sub, defaults);
                    }
                }
            }
        }
    }
    visit(rules, &mut merged);
    if let Some(Value::Object(savedMap)) = saved {
        merged.extend(savedMap.clone());
    }
    merged
}

fn checkMarkerFiles(dataRoot: &Path, id: &str, suffix: &str) -> Result<bool, String> {
    if !validId(id) {
        return Err("工具名称无效".into());
    }
    for folder in ["tools", "toolsV2"] {
        let path = dataRoot.join(folder).join(format!("{id}.{suffix}"));
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                if !meta.is_file() {
                    return Err("工具状态文件无效".into());
                }
                return Ok(true);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("无法读取工具状态：{err}")),
        }
    }
    Ok(false)
}

/// 检查内置工具是否已被用户卸载（`<data>/tools/<id>.removed` 或 `<data>/toolsV2/<id>.removed`）。
pub fn isRemoved(dataRoot: &Path, id: &str) -> Result<bool, String> {
    checkMarkerFiles(dataRoot, id, "removed")
}

/// 检查内置工具是否已被停用（`<data>/tools/<id>.disabled` 或 `<data>/toolsV2/<id>.disabled`）。
pub fn isDisabled(dataRoot: &Path, id: &str) -> Result<bool, String> {
    checkMarkerFiles(dataRoot, id, "disabled")
}

/// 检查已在 `BuiltinToolRegistry` 注册的内置工具当前是否处于已安装且启用状态。
pub fn isEnabled(dataRoot: &Path, id: &str) -> bool {
    BuiltinToolRegistry::contains(id)
        && matches!(isRemoved(dataRoot, id), Ok(false))
        && matches!(isDisabled(dataRoot, id), Ok(false))
}

fn pathExistsOrSymlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn readBundledHashes(path: &Path) -> BTreeMap<String, String> {
    let Ok(bytes) = fs::read(path) else {
        return BTreeMap::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&bytes) else {
        return BTreeMap::new();
    };
    map.into_iter()
        .filter_map(|(k, v)| {
            let hash = v.get("hash").and_then(Value::as_str)?.to_owned();
            Some((k, hash))
        })
        .collect()
}

fn readConfiguredToolIds(path: &Path) -> BTreeSet<String> {
    let Ok(bytes) = fs::read(path) else {
        return BTreeSet::new();
    };
    let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(&bytes) else {
        return BTreeSet::new();
    };
    let Some(Value::Object(configs)) = root.get("toolConfigs") else {
        return BTreeSet::new();
    };
    configs.keys().cloned().collect()
}

pub(super) fn isCodaBotToolHeader(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let first = text.lines().next().unwrap_or("").trim_end_matches('\r');
    let Some(jsonStr) = first
        .strip_prefix("/*! codaTool:")
        .and_then(|s| s.strip_suffix(" */"))
    else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<Value>(jsonStr) else {
        return false;
    };
    val.get("author").and_then(Value::as_str) == Some("Coda Bot")
}

/// 启动期对账已注册的原生内置工具：
/// 1. 处理 `disabledOnFirstInstall`（仅全新数据目录首次启动时写入 `<data>/tools/<id>.disabled` 与 `.initialized`，绝不覆盖老用户状态）；
/// 2. 清理 `<data>/toolsV2/<id>.tool.js` 遗留内置文件；若检测到用户非官方自定义同名文件，备份为 `<id>.userBackup.tool.js` 后移除原文件，避免遮蔽。
pub fn reconcileStartup(dataRoot: &Path, builtinDir: Option<&Path>) {
    let plugins = BuiltinToolRegistry::all();
    if plugins.is_empty() {
        return;
    }
    let toolsDir = dataRoot.join("tools");
    let toolsV2Dir = dataRoot.join("toolsV2");
    let toolDataDir = dataRoot.join("toolData");
    let bundledV2 = readBundledHashes(&toolsV2Dir.join("bundled.json"));
    let bundledV1 = readBundledHashes(&toolsDir.join("bundled.json"));
    let configuredIds = readConfiguredToolIds(&dataRoot.join("settings.json"));

    for &plugin in plugins {
        let id = plugin.id();
        if !validId(id) {
            continue;
        }

        if plugin.disabledOnFirstInstall() {
            let initPath = toolsDir.join(format!("{id}.initialized"));
            if !pathExistsOrSymlink(&initPath) {
                let hasPriorTrace = pathExistsOrSymlink(&toolsDir.join(format!("{id}.disabled")))
                    || pathExistsOrSymlink(&toolsV2Dir.join(format!("{id}.disabled")))
                    || pathExistsOrSymlink(&toolsDir.join(format!("{id}.removed")))
                    || pathExistsOrSymlink(&toolsV2Dir.join(format!("{id}.removed")))
                    || pathExistsOrSymlink(&toolsV2Dir.join(format!("{id}.tool.js")))
                    || pathExistsOrSymlink(&toolDataDir.join(id))
                    || configuredIds.contains(id)
                    || bundledV1.contains_key(id)
                    || bundledV2.contains_key(id);
                if !hasPriorTrace {
                    let _ = writeAtomicFile(&toolsDir.join(format!("{id}.disabled")), b"");
                }
                let _ = writeAtomicFile(&initPath, b"");
            }
        }

        let v2File = toolsV2Dir.join(format!("{id}.tool.js"));
        let Ok(meta) = fs::symlink_metadata(&v2File) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(bytes) = fs::read(&v2File) else {
            continue;
        };
        if bytes.len() > maxLegacyToolBytes {
            continue;
        }
        let sha256 = sha256Hex(&bytes);
        let matchesV2Bundled = bundledV2
            .get(id)
            .is_some_and(|hash| matchesBundledHash(hash, &bytes, &sha256));
        let matchesV1Bundled = bundledV1
            .get(id)
            .is_some_and(|hash| matchesBundledHash(hash, &bytes, &sha256));
        let matchesBuiltinDir = builtinDir
            .and_then(|dir| fs::read(dir.join(format!("{id}.tool.js"))).ok())
            .is_some_and(|orig| orig == bytes);
        let isOfficial =
            matchesV2Bundled || matchesV1Bundled || matchesBuiltinDir || isCodaBotToolHeader(&bytes);

        if isOfficial {
            let _ = fs::remove_file(&v2File);
        } else {
            let backupPath = toolsV2Dir.join(format!("{id}.userBackup.tool.js"));
            if !pathExistsOrSymlink(&backupPath) {
                if fs::rename(&v2File, &backupPath).is_err() {
                    let _ = writeAtomicFile(&backupPath, &bytes);
                    let _ = fs::remove_file(&v2File);
                }
            } else {
                let _ = fs::remove_file(&v2File);
            }
        }
    }
}

pub(crate) fn hostFailure(status: i64, code: &str, message: impl Into<String>) -> HostFailure {
    HostFailure {
        status,
        code: HostId::try_from(code).expect("static host code"),
        message: message.into(),
    }
}

pub(crate) fn cancelledFailure() -> HostFailure {
    hostFailure(409, "CANCELLED", "工具调用已取消")
}

pub(crate) fn badRequest(message: impl Into<String>) -> HostFailure {
    hostFailure(400, "INVALID_INPUT", message)
}

pub(crate) fn forbidden(message: impl Into<String>) -> HostFailure {
    hostFailure(403, "FORBIDDEN", message)
}

pub(crate) fn makeSpec(
    name: &str,
    label: Option<&str>,
    description: &str,
    parameters: Value,
    guidelines: Vec<String>,
    executionMode: Option<&str>,
) -> BuiltinToolSpec {
    BuiltinToolSpec {
        descriptor: serde_json::from_value(json!({
            "name": name,
            "description": description,
            "parameters": parameters,
        }))
        .expect("static builtin tool descriptor"),
        guidelines,
        label: label.map(str::to_owned),
        executionMode: executionMode.map(str::to_owned),
    }
}

pub(crate) fn valueOutput(value: Value) -> Result<BuiltinToolOutput, HostFailure> {
    let res = toolResult(value).map_err(|e| hostFailure(500, "INTERNAL_ERROR", e.to_string()))?;
    Ok(BuiltinToolOutput::fromResult(res))
}

pub(crate) fn textDetailsOutput(
    text: impl Into<String>,
    details: Value,
) -> Result<BuiltinToolOutput, HostFailure> {
    valueOutput(json!({
        "content": [{ "type": "text", "text": text.into() }],
        "details": details,
    }))
}

pub(crate) fn hostFailureToResult(error: &HostFailure) -> Result<KernelToolResult> {
    toolResult(json!({
        "content": [{"type": "text", "text": format!("{} ({})", error.message, error.code.as_str())}],
        "details": {"status": error.status, "code": error.code.as_str()},
        "isError": true,
    }))
}

pub(crate) struct BuiltinToolExecutor {
    pub plugin: &'static dyn BuiltinToolPlugin,
    pub config: Arc<Map<String, Value>>,
    pub runtime: Arc<PluginRuntime>,
    pub host: Option<Arc<crate::desktop::DesktopHost>>,
    pub model: Option<Arc<crate::model::BoundModel>>,
    pub context: Arc<TrustedContext>,
    pub pages: Arc<PageInteractions>,
    pub workspaceAccess: Option<WorkspaceAccess>,
}

#[async_trait]
impl ApprovedExecutor for BuiltinToolExecutor {
    fn fileSearch(&self, name: &str) -> Option<crate::driver::FileSearch> {
        let plugin: &dyn std::any::Any = self.plugin;
        if !matches!(name, "glob" | "grep")
            || !plugin.is::<files::FilesBuiltinToolPlugin>()
            || !self.context.isLocalDevice
            || !self.context.isOwner
            || self.context.restricted
            || self.context.mobile
        {
            return None;
        }
        Some(crate::driver::FileSearch {
            access: self.workspaceAccess.clone()?,
            builtinTimeout: Some(self.plugin.executionTimeout(name)),
        })
    }
    fn effect(&self, name: &str) -> crate::driver::ToolEffect {
        use crate::driver::ToolEffect;
        match (self.plugin.id(), name) {
            ("files", _) => ToolEffect::files(name),
            ("askUser", "askUser") => ToolEffect::Session,
            _ => ToolEffect::External,
        }
    }

    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        if !isEnabled(&self.runtime.config().dataRoot, self.plugin.id()) {
            bail!("工具已停用或卸载");
        }
        if self.plugin.id() == "files"
            && matches!(approved.name(), "write" | "edit" | "downloadImage")
        {
            if self.config.get("readOnly").and_then(Value::as_bool) == Some(true) {
                bail!("工作区已只读");
            }
            if let Some(access) = &self.workspaceAccess {
                let policy = (access.policy)()?;
                if policy.mode != WorkspaceMode::ReadWrite {
                    bail!("工作区已只读");
                }
            }
        }

        let Value::Object(args) = approved.params().clone() else {
            bail!("工具参数必须是对象");
        };

        let callCancel = CancellationToken::new();
        let capabilityConfirmer = approved.capabilityConfirmer();
        let live = Arc::new(AtomicBool::new(true));
        let guardedUpdate: UpdateSink = {
            let live = live.clone();
            Arc::new(move |part| {
                if live.load(Ordering::Acquire) {
                    update(part);
                }
            })
        };

        let ctx = BuiltinCallContext {
            pluginId: self.plugin.id(),
            trusted: &self.context,
            config: &self.config,
            dataRoot: &self.runtime.config().dataRoot,
            profile: self.runtime.profile(),
            services: self.runtime.services(),
            runtime: &self.runtime,
            host: self.host.as_ref(),
            model: self.model.as_ref(),
            pages: Some(&self.pages),
            workspaceAccess: self.workspaceAccess.as_ref(),
            callKind: CallKind::Tool,
            toolCallId: approved.toolCallId(),
            runId: approved.runId(),
            runEnd: approved.runEnd(),
            turnGuard: Some(approved.turnGuard()),
            capabilityConfirmer: Some(&capabilityConfirmer),
            update: Some(&guardedUpdate),
            cancel: callCancel.clone(),
        };

        let timeout = self.plugin.executionTimeout(approved.name());
        let timed = tokio::time::timeout(timeout, self.plugin.execute(ctx, approved.name(), args));
        tokio::pin!(timed);
        let mut stopped = false;
        let outcome = loop {
            tokio::select! {
                res = &mut timed => break res,
                _ = cancel.cancelled(), if !stopped => {
                    callCancel.cancel();
                    stopped = true;
                }
                _ = approved.cancelled(), if !stopped => {
                    callCancel.cancel();
                    stopped = true;
                }
            }
        };
        live.store(false, Ordering::Release);

        match outcome {
            _ if stopped => bail!("工具调用已取消"),
            Err(_elapsed) => {
                callCancel.cancel();
                approved.uncertain();
                let timeoutErr = hostFailure(504, "TIMEOUT", "工具执行超时");
                Ok(approved.finish(hostFailureToResult(&timeoutErr)?, false))
            }
            Ok(Ok(output)) => {
                for proof in output.answerProofs {
                    approved
                        .recordAnswer(proof)
                        .map_err(|error| anyhow!("{error}"))?;
                }
                Ok(approved.finish(output.result, false))
            }
            Ok(Err(error)) if error.code.as_str() == "CANCELLED" => bail!("工具调用已取消"),
            Ok(Err(error)) => {
                let pageReply =
                    self.plugin.id() == "canvas" && error.code.as_str() == "UPSTREAM_ERROR";
                if !pageReply
                    && (matches!(error.status, 408 | 500 | 502 | 504)
                        || error.code.as_str() == "TIMEOUT")
                {
                    approved.uncertain();
                }
                Ok(approved.finish(hostFailureToResult(&error)?, false))
            }
        }
    }
}
