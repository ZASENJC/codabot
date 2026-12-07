//! N2-A：v2 工具插件在 Rust 宿主内的实例装配与注册。
//!
//! 外壳创建一个进程级 `PluginRuntime`，其下是 `coda_plugin_host::PluginHost`（QuickJS，每实例一个
//! worker）。是否接管只看产品的安装状态（`installed`：`<data>/tools`），`installDir` 只提供 v2 字节。
//! `snapshot` 每次对账两处：停用、卸载、覆盖或 v2 文件变更都会先撤销旧实例并等待回收，
//! 再按需重新加载；旧代的迟到结果与事件丢弃。
//!
//! 工具执行时 N1 消费授权得到 `ApprovedCall`，`PluginExecutor` 用 `TrustedContext` 现场构造
//! `Invocation`，经 `handle.attachSession` 挂上撤销与事件通道。能力由 `grant` 决定，清单只是申请。
//! 配置校验、描述与执行之外的 manage、入站事件、后台任务必须自带 `TrustedContext` 与 `CallKind`
//! 调用 `invocation`，不能借用上一轮 owner 的 `Invocation`。
//!
//! 注入点见 `services`：N2-B 提供 `ServiceBridge` 与 `InvocationExtension`，N2-C 提供浏览器、
//! ffmpeg、ASR 三个桥；未接入的一律返回 503，不回落到 Bun。
#![allow(non_snake_case, non_upper_case_globals)]
#[cfg(feature = "bot")]
pub mod background;
pub(crate) mod compiler;
pub(crate) mod executor;
pub(crate) mod grant;
mod installed;
pub mod installer;
pub(crate) mod manifest;
pub mod routes;
pub(crate) mod services;

#[cfg(feature = "bot")]
pub use background::BackgroundPlugins;
pub use compiler::{compilerWorkerArg, tryRunCompilerWorker};
pub use executor::PluginExecutor;
pub use grant::{GrantRecord, OwnerApproval};
pub(crate) use installed::installedTool;
pub use installer::{
    ExportedToolInfo, InstallSkillOutcome, InstallToolOutcome, InstallToolRequest, InstallerError,
    installGlobalSkill, installOfflineToolV2, installRemoteToolV2, installToolV2,
    recoverInterrupted, reinstallBuiltinTool, setToolEnabled, syncBundledDirectories,
    syncBundledExt, syncBundledNodes, syncBundledV2, uninstallToolV2,
};
pub use routes::LoopbackRouteManager;
pub(crate) use services::{currentAccountScope, openPluginKv};
pub use services::{
    CompanionActionHandler, InstanceLifecycle, InstanceTarget, InvocationExtension, MediaTasks,
    NativeServices, NativeServicesConfig, OverlayWindows, PluginServices, WorkspaceAccess,
};

use services::{CallScope, Limited, LimitedTarget, SkillService, TurnService, maxPendingServiceCalls};

use crate::interactions::PageInteractions;
use coda_contracts::{FileRoot, HostFailure, HostId, ToolDescriptor};
use coda_core::{
    lease::Leases,
    storage::{FileKind, ScopedFiles, StorageError},
};
use coda_host::{
    AsrContext, BrowserContext, FfmpegContext, FsMounts, Invocation, RouteContext, ServiceContext,
};
use coda_plugin_host::{
    Cancellation, ExecuteRequest, ManageRequest, PluginHandle, PluginHost, PluginSession,
};
use coda_kernel::embedded::CancellationToken;
use parking_lot::RwLock;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::Arc,
};
use tokio::sync::{Mutex, Semaphore};

const maxPluginFileBytes: usize = 20 * 1024 * 1024;

pub struct PluginRuntimeConfig {
    /// v2 字节的来源目录（`<id>.tool.js`）。安装、停用与卸载状态不看这里。
    pub installDir: PathBuf,
    /// 产品随包 v1 工具目录，用来核对 `<dataRoot>/tools` 里的安装文件是否仍是发行原件。
    pub productBundle: Option<PathBuf>,
    /// 随发行包的同名文件所在目录；字节完全相同才取得内置身份。
    pub builtinDir: Option<PathBuf>,
    /// 宿主数据根：安装状态取自 `tools/`，`pluginData` 挂载在 `toolData/<id>`。
    pub dataRoot: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallKind {
    Tool,
    Manage,
    Inbound,
    Background,
}

/// 宿主为本次调用确认的身份与授权。只能由宿主构造，永远不来自插件、页面或工具参数。
#[derive(Clone, Debug)]
pub struct TrustedContext {
    pub sessionId: String,
    pub workspace: Option<PathBuf>,
    pub workspaceId: Option<String>,
    pub codaId: Option<String>,
    /// 工作区租约的受信 client；与 `workspace` 同时存在才挂载 workspace 根。
    pub leaseClient: Option<String>,
    pub isOwner: bool,
    pub isLocalDevice: bool,
    pub restricted: bool,
    pub mobile: bool,
    pub accountScope: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modifiedMs: u64,
}

/// 产品安装状态：桌面缺省以 `<data>/toolsV2` 为唯一启用事实源，同时尊重历史 `tools/*.disabled` 停用标记。
/// 任一哈希、禁用标记或发行身份变化都会撤销原生实例。
#[derive(Clone, PartialEq, Eq)]
struct Installed {
    sha256: String,
    builtin: bool,
}

pub(crate) struct Loaded {
    id: String,
    instanceId: String,
    manifest: coda_contracts::PluginManifestV2,
    revision: String,
    builtin: bool,
    stamp: Stamp,
    product: Installed,
    pub(crate) handle: PluginHandle,
    described: parking_lot::Mutex<Option<Described>>,
}

struct Described {
    raw: String,
    config: Arc<Map<String, Value>>,
    tools: Vec<ToolDescriptor>,
}

enum SlotState {
    /// v2 包与产品安装文件的发行身份不一致，不接管。
    Skipped,
    Failed(String),
    Ready(Arc<Loaded>),
}

struct Slot {
    id: String,
    account: Option<String>,
    stamp: Stamp,
    product: Installed,
    state: SlotState,
}

#[derive(Clone)]
pub struct ReadyPlugin {
    pub id: String,
    pub instanceId: String,
    pub prompt: String,
    pub builtin: bool,
    pub readOnly: bool,
    pub revision: String,
    pub generation: u64,
    pub tools: Vec<ToolDescriptor>,
    config: Arc<Map<String, Value>>,
    loaded: Arc<Loaded>,
}

impl ReadyPlugin {
    pub(crate) fn displayName(&self) -> &str {
        self.loaded.manifest.display_name.as_str()
    }

    pub(crate) fn description(&self) -> &str {
        self.loaded.manifest.description.as_str()
    }
}

#[derive(Clone)]
pub enum NativeState {
    Failed(String),
    Ready(Box<ReadyPlugin>),
}

#[derive(Clone)]
pub struct NativePlugin {
    pub id: String,
    pub state: NativeState,
}

pub struct PluginRuntime {
    config: PluginRuntimeConfig,
    host: PluginHost,
    services: PluginServices,
    /// 业务服务的进程级在途上限。
    servicePermits: Arc<Semaphore>,
    skills: Arc<SkillService>,
    /// 供 `mounts` 构造保护清单写守卫时复用（由桌面外壳注入 `botsRoot` 与 `extraProtected`）。
    protectedRoots: RwLock<(PathBuf, Vec<PathBuf>)>,
    slots: Mutex<BTreeMap<String, Slot>>,
    live: RwLock<HashMap<String, Arc<Loaded>>>,
}

pub(crate) fn validId(id: &str) -> bool {
    id.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// 账号实例的实例标识；全局实例就是插件标识。
fn instanceKey(id: &str, account: Option<&str>) -> String {
    account.map_or_else(|| id.to_owned(), |a| format!("{id}@{a}"))
}

pub(crate) fn hostFailure(status: i64, code: &str, message: &str) -> HostFailure {
    HostFailure {
        status,
        code: HostId::try_from(code).expect("static host code"),
        message: message.into(),
    }
}

fn storageFailure(error: StorageError) -> HostFailure {
    hostFailure(
        i64::from(error.status()),
        error.code(),
        "宿主文件服务不可用",
    )
}

impl PluginRuntime {
    pub fn new(config: PluginRuntimeConfig, services: PluginServices) -> Arc<Self> {
        // 启动先恢复未提交的升级/安装事务，再同步未改动的随包内置 v2 插件，最后对账原生内置工具状态与遗留清理。
        installer::recoverInterrupted(&config.dataRoot);
        installer::syncBundledV2(&config.installDir, config.builtinDir.as_deref());
        crate::builtinTools::reconcileStartup(&config.dataRoot, config.builtinDir.as_deref());
        let skills = Arc::new(SkillService::new(
            config.dataRoot.clone(),
            config.productBundle.as_deref(),
        ));
        let defaultBots = config.dataRoot.clone();
        Arc::new(Self {
            config,
            host: PluginHost::new(),
            services,
            servicePermits: Arc::new(Semaphore::new(maxPendingServiceCalls)),
            skills,
            protectedRoots: RwLock::new((defaultBots, Vec::new())),
            slots: Mutex::default(),
            live: RwLock::default(),
        })
    }

    /// 注入桌面宿主的 Bot 根目录与额外受保护目录，供插件 `FsMounts` 写守卫共用同一份保护清单。
    pub fn setProtectedRoots(&self, botsRoot: PathBuf, extraProtected: Vec<PathBuf>) {
        *self.protectedRoots.write() = (botsRoot, extraProtected);
    }

    pub(crate) fn config(&self) -> &PluginRuntimeConfig {
        &self.config
    }

    pub(crate) fn skills(&self) -> &Arc<SkillService> {
        &self.skills
    }

    pub fn profile(&self) -> &str {
        &self.services.profile
    }

    pub fn services(&self) -> &PluginServices {
        &self.services
    }

    pub fn routes(&self) -> Option<Arc<LoopbackRouteManager>> {
        self.services.routes.clone()
    }

    pub fn nativeServices(&self) -> Option<Arc<NativeServices>> {
        self.services.native.clone()
    }

    #[cfg(feature = "bot")]
    pub fn attachDesktopHost(&self, host: Arc<crate::desktop::DesktopHost>) {
        if let Some(native) = &self.services.native {
            native.attachDesktopHost(host);
        }
    }

    /// 核对指定插件在磁盘上是否处于已安装且未禁用状态。
    pub fn isPluginEnabled(&self, id: &str) -> bool {
        if crate::builtinTools::BuiltinToolRegistry::contains(id) {
            return crate::builtinTools::isEnabled(&self.config.dataRoot, id);
        }
        validId(id) && self.installed(id).is_some()
    }

    /// 账号切换或退出时撤销全部账号隔离实例。
    pub async fn unloadAllAccountInstances(&self) {
        let mut slots = self.slots.lock().await;
        let keys: Vec<String> = slots
            .iter()
            .filter(|(_, s)| s.account.is_some())
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            self.unloadSlot(&mut slots, &key).await;
        }
    }

    /// 对账单个插件并以独立 `TrustedContext` + `CallKind` 直接执行其工具（用于桌宠悬浮页互动与自启等入站/后台路径）。
    #[allow(clippy::too_many_arguments)]
    pub async fn executeToolDirect(
        self: &Arc<Self>,
        pluginId: &str,
        toolName: &str,
        args: Map<String, Value>,
        conf: &Value,
        context: &TrustedContext,
        kind: CallKind,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Result<coda_contracts::KernelToolResult, HostFailure> {
        if let Some(plugin) = crate::builtinTools::BuiltinToolRegistry::get(pluginId) {
            if !crate::builtinTools::isEnabled(&self.config.dataRoot, pluginId) {
                return Err(hostFailure(404, "NOT_FOUND", "插件未安装或已停用"));
            }
            let merged = crate::builtinTools::mergeRuleDefaults(
                &plugin.configRules(),
                conf.pointer(&format!("/toolConfigs/{pluginId}")),
            );
            let validated = plugin
                .validateConfig(merged)
                .map_err(|msg| hostFailure(503, "PLUGIN_UNAVAILABLE", &msg))?;
            let callId = format!("bg-{}", uuid::Uuid::new_v4().simple());
            let ctx = crate::builtinTools::BuiltinCallContext {
                pluginId: plugin.id(),
                trusted: context,
                config: &validated,
                dataRoot: &self.config.dataRoot,
                profile: &self.services.profile,
                services: &self.services,
                runtime: self,
                host: None,
                pages: None,
                workspaceAccess: None,
                callKind: kind,
                toolCallId: &callId,
                runId: "",
                runEnd: coda_kernel::embedded::CancellationToken::new(),
                turnGuard: None,
                capabilityConfirmer: None,
                update: None,
                cancel,
            };
            return plugin.execute(ctx, toolName, args).await.map(|out| out.result);
        }
        let plugins = self.snapshot(conf, None).await;
        let Some(entry) = plugins.into_iter().find(|p| p.id == pluginId) else {
            return Err(hostFailure(404, "NOT_FOUND", "插件未安装或已停用"));
        };
        let ready = match entry.state {
            NativeState::Ready(plugin) => *plugin,
            NativeState::Failed(msg) => {
                return Err(hostFailure(503, "PLUGIN_UNAVAILABLE", &msg));
            }
        };
        self.verify(&ready.instanceId, ready.generation)
            .map_err(|msg| hostFailure(409, "INSTANCE_REVOKED", &msg))?;
        let callId = format!("bg-{}", uuid::Uuid::new_v4().simple());
        let invocation = self.invocation(&ready, context, &callId, kind, None)?;
        let stop = Cancellation::new();
        let run = ready.loaded.handle.execute(ExecuteRequest {
            invocation: Arc::new(invocation),
            config: (*ready.config).clone(),
            toolName: toolName.to_owned(),
            args,
            callId,
            cancel: stop.clone(),
            onUpdate: None,
            timeout: None,
        });
        tokio::pin!(run);
        let mut stopped = false;
        let outcome = loop {
            tokio::select! {
                res = &mut run => break res,
                _ = cancel.cancelled(), if !stopped => {
                    stop.cancel();
                    stopped = true;
                }
            }
        };
        outcome.map_err(|err| hostFailure(err.status, &err.code, &err.message))
    }

    /// 对账单个插件并以独立 `TrustedContext` + `CallKind` 调用其 `manage(action, input, signal)` 入口。
    #[allow(clippy::too_many_arguments)]
    pub async fn managePlugin(
        self: &Arc<Self>,
        pluginId: &str,
        action: &str,
        input: Map<String, Value>,
        conf: &Value,
        context: &TrustedContext,
        kind: CallKind,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Result<Value, HostFailure> {
        if let Some(plugin) = crate::builtinTools::BuiltinToolRegistry::get(pluginId) {
            if !crate::builtinTools::isEnabled(&self.config.dataRoot, pluginId) {
                return Err(hostFailure(404, "NOT_FOUND", "插件未安装或已停用"));
            }
            let merged = crate::builtinTools::mergeRuleDefaults(
                &plugin.configRules(),
                conf.pointer(&format!("/toolConfigs/{pluginId}")),
            );
            let validated = plugin
                .validateConfig(merged)
                .map_err(|msg| hostFailure(503, "PLUGIN_UNAVAILABLE", &msg))?;
            let configRevision = format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&validated).unwrap_or_default())
            );
            let callId = format!("manage-{}", uuid::Uuid::new_v4().simple());
            let ctx = crate::builtinTools::BuiltinManageContext {
                pluginId: plugin.id(),
                trusted: context,
                config: &validated,
                configRevision: &configRevision,
                dataRoot: &self.config.dataRoot,
                profile: &self.services.profile,
                services: &self.services,
                runtime: self,
                callKind: kind,
                callId: &callId,
                cancel,
            };
            return plugin.manage(ctx, action, input).await;
        }
        let plugins = self.snapshot(conf, None).await;
        let Some(entry) = plugins.into_iter().find(|p| p.id == pluginId) else {
            return Err(hostFailure(404, "NOT_FOUND", "插件未安装或已停用"));
        };
        let ready = match entry.state {
            NativeState::Ready(plugin) => *plugin,
            NativeState::Failed(msg) => {
                return Err(hostFailure(503, "PLUGIN_UNAVAILABLE", &msg));
            }
        };
        self.verify(&ready.instanceId, ready.generation)
            .map_err(|msg| hostFailure(409, "INSTANCE_REVOKED", &msg))?;
        let callId = format!("manage-{}", uuid::Uuid::new_v4().simple());
        let invocation = self.invocation(&ready, context, &callId, kind, None)?;
        let stop = Cancellation::new();
        // 后台实例的管理调用不经页面传配置修订号，这里只是实例级修订号（当前实例配置的 sha256），
        // 与 `tools/action` 的页面修订号（工具字节 + 原始配置）算法不同，二者不可互相比较。
        let configRevision = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&*ready.config).unwrap_or_default())
        );
        let run = ready.loaded.handle.manage(ManageRequest {
            invocation: Arc::new(invocation),
            config: (*ready.config).clone(),
            configRevision,
            action: action.to_owned(),
            input,
            callId,
            cancel: stop.clone(),
        });
        tokio::pin!(run);
        let mut stopped = false;
        let outcome = loop {
            tokio::select! {
                res = &mut run => break res,
                _ = cancel.cancelled(), if !stopped => {
                    stop.cancel();
                    stopped = true;
                }
            }
        };
        outcome.map_err(|err| hostFailure(err.status, &err.code, &err.message))
    }

    /// 对账磁盘并返回该账号下已接管插件的状态与当前描述。未列出的插件仍归 Bun 工具桥。
    /// `conf` 是 `settings.json`，配置取自 `toolConfigs.<id>`。
    pub async fn snapshot(&self, conf: &Value, account: Option<&str>) -> Vec<NativePlugin> {
        let mut slots = self.slots.lock().await;
        let Ok(files) = ScopedFiles::openUnleased(&self.config.installDir) else {
            self.unloadAll(&mut slots).await;
            return vec![];
        };
        let mut wanted = scan(&files);
        wanted.retain(|id, _| !crate::builtinTools::BuiltinToolRegistry::contains(id));
        // 读取失败按未安装处理：撤销原生实例，由桥目录一侧报告原因。
        let installed: BTreeMap<&String, Installed> = wanted
            .keys()
            .filter_map(|id| Some((id, self.installed(id)?)))
            .collect();
        let stale: Vec<String> = slots
            .iter()
            .filter(|(_, s)| {
                wanted.get(&s.id) != Some(&s.stamp) || installed.get(&s.id) != Some(&s.product)
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in stale {
            self.unloadSlot(&mut slots, &key).await;
        }
        let mut out = Vec::new();
        for (id, product) in installed {
            let key = instanceKey(id, account);
            if !slots.contains_key(&key) {
                let stamp = wanted[id];
                let slot = Slot {
                    id: id.clone(),
                    account: account.map(str::to_owned),
                    stamp,
                    product: product.clone(),
                    state: self.load(&files, id, &key, stamp, product).await,
                };
                slots.insert(key.clone(), slot);
            }
            let state = match &slots[&key].state {
                SlotState::Skipped => continue,
                SlotState::Failed(message) => NativeState::Failed(message.clone()),
                SlotState::Ready(loaded) => {
                    self.describe(loaded, conf.pointer(&format!("/toolConfigs/{id}")))
                        .await
                }
            };
            out.push(NativePlugin {
                id: id.clone(),
                state,
            });
        }
        out
    }

    fn installed(&self, id: &str) -> Option<Installed> {
        let v2Files = ScopedFiles::openUnleased(&self.config.installDir).ok()?;
        if v2Files.stat(&format!("{id}.disabled")).is_ok() {
            return None;
        }
        if let Ok(dataFiles) = ScopedFiles::openUnleased(&self.config.dataRoot)
            && dataFiles.stat(&format!("tools/{id}.disabled")).is_ok()
        {
            return None;
        }
        let bytes = v2Files
            .read(&format!("{id}.tool.js"), maxPluginFileBytes)
            .ok()?;
        let builtin = self.isBuiltin(id, &bytes);
        Some(Installed {
            sha256: format!("{:x}", Sha256::digest(&bytes)),
            builtin,
        })
    }

    async fn load(
        &self,
        files: &ScopedFiles,
        id: &str,
        key: &str,
        stamp: Stamp,
        product: Installed,
    ) -> SlotState {
        let result = async {
            let bytes = files
                .read(&format!("{id}.tool.js"), maxPluginFileBytes)
                .map_err(|e| format!("插件文件无法读取（{}）", e.code()))?;
            let builtin = self.isBuiltin(id, &bytes);
            if builtin != product.builtin {
                return Ok(None);
            }
            let parsed = manifest::parse(id, &bytes)?;
            let handle = self
                .host
                .load(
                    PluginSession {
                        instanceId: key.to_owned(),
                        pluginId: id.to_owned(),
                    },
                    parsed.source,
                )
                .await
                .map_err(|e| e.message)?;
            let loaded = Arc::new(Loaded {
                id: id.to_owned(),
                instanceId: key.to_owned(),
                manifest: parsed.manifest,
                revision: format!("{:x}", Sha256::digest(&bytes)),
                builtin,
                stamp,
                product,
                handle,
                described: Default::default(),
            });
            self.live.write().insert(key.to_owned(), loaded.clone());
            Ok::<_, String>(Some(loaded))
        }
        .await;
        match result {
            Ok(Some(loaded)) => SlotState::Ready(loaded),
            Ok(None) => SlotState::Skipped,
            Err(message) => SlotState::Failed(message),
        }
    }

    /// 发行身份只来自随包目录里字节完全相同的同名文件；该目录不能位于可写的安装目录内。
    fn isBuiltin(&self, id: &str, bytes: &[u8]) -> bool {
        let Some(root) = &self.config.builtinDir else {
            return false;
        };
        let (Ok(root), Ok(install)) = (
            dunce::canonicalize(root),
            dunce::canonicalize(&self.config.installDir),
        ) else {
            return false;
        };
        if root.starts_with(&install) {
            return false;
        }
        ScopedFiles::openUnleased(&root)
            .and_then(|f| f.read(&format!("{id}.tool.js"), maxPluginFileBytes))
            .is_ok_and(|original| original == bytes)
    }

    async fn describe(&self, loaded: &Arc<Loaded>, saved: Option<&Value>) -> NativeState {
        let config = manifest::config(&loaded.manifest, saved);
        let raw = serde_json::to_string(&config).unwrap_or_default();
        let cached = loaded
            .described
            .lock()
            .as_ref()
            .filter(|d| d.raw == raw)
            .map(|d| (d.config.clone(), d.tools.clone()));
        let (validated, tools) = match cached {
            Some(hit) => hit,
            None => {
                let fresh = async {
                    let validated = loaded
                        .handle
                        .validateConfig(config, Cancellation::new())
                        .await?;
                    let tools = loaded
                        .handle
                        .describe(validated.clone(), Cancellation::new())
                        .await?;
                    Ok::<_, coda_plugin_host::PluginError>((Arc::new(validated), tools))
                }
                .await;
                match fresh {
                    Ok((validated, tools)) => {
                        *loaded.described.lock() = Some(Described {
                            raw,
                            config: validated.clone(),
                            tools: tools.clone(),
                        });
                        (validated, tools)
                    }
                    Err(error) => return NativeState::Failed(error.message),
                }
            }
        };
        let readOnly = loaded.id == "files"
            && validated
                .get("readOnly")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        NativeState::Ready(Box::new(ReadyPlugin {
            id: loaded.id.clone(),
            instanceId: loaded.instanceId.clone(),
            prompt: loaded
                .manifest
                .prompt
                .as_ref()
                .map_or_else(String::new, |p| p.to_string()),
            builtin: loaded.builtin,
            readOnly,
            revision: loaded.revision.clone(),
            generation: loaded.handle.generation(),
            tools,
            config: validated,
            loaded: loaded.clone(),
        }))
    }

    /// 同步核对某一代实例仍是磁盘上当前启用的那一份。每次工具授权与执行前调用。
    pub fn verify(&self, instanceId: &str, generation: u64) -> Result<(), String> {
        let loaded = self
            .live
            .read()
            .get(instanceId)
            .cloned()
            .filter(|l| l.handle.generation() == generation && !l.handle.session().isRevoked())
            .ok_or("插件已停用、替换或卸载")?;
        let files =
            ScopedFiles::openUnleased(&self.config.installDir).map_err(|_| "插件目录不可用")?;
        let current = scan(&files).get(&loaded.id) == Some(&loaded.stamp)
            && self.installed(&loaded.id).as_ref() == Some(&loaded.product);
        current
            .then_some(())
            .ok_or_else(|| "插件已停用、替换或卸载".into())
    }

    /// 立即撤销并等待回收。磁盘仍要求启用时，下一次 `snapshot` 会重新加载。
    pub async fn unload(&self, id: &str) {
        let mut slots = self.slots.lock().await;
        let keys: Vec<String> = slots
            .iter()
            .filter(|(_, s)| s.id == id)
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            self.unloadSlot(&mut slots, &key).await;
        }
    }

    /// 对账并确保指定插件的全局实例已加载就绪（供启用与管理调用复用，不另建宿主）。
    pub async fn ensureLoaded(&self, id: &str, conf: &Value) -> Result<ReadyPlugin, (u16, String)> {
        if !validId(id) {
            return Err((400, "工具名称无效".into()));
        }
        let mut slots = self.slots.lock().await;
        let files = ScopedFiles::openUnleased(&self.config.installDir)
            .map_err(|_| (503, "插件目录不可用".into()))?;
        let mut wanted = scan(&files);
        wanted.retain(|id, _| !crate::builtinTools::BuiltinToolRegistry::contains(id));
        let Some(&stamp) = wanted.get(id) else {
            return Err((404, "工具不存在".into()));
        };
        let Some(product) = self.installed(id) else {
            return Err((403, "工具已禁用或未安装".into()));
        };
        let key = instanceKey(id, None);
        let stale = slots
            .get(&key)
            .is_some_and(|s| s.stamp != stamp || s.product != product);
        if stale {
            self.unloadSlot(&mut slots, &key).await;
        }
        if !slots.contains_key(&key) {
            let slot = Slot {
                id: id.to_owned(),
                account: None,
                stamp,
                product: product.clone(),
                state: self.load(&files, id, &key, stamp, product).await,
            };
            slots.insert(key.clone(), slot);
        }
        let loaded = match &slots[&key].state {
            SlotState::Ready(loaded) => loaded.clone(),
            SlotState::Failed(message) => return Err((400, message.clone())),
            SlotState::Skipped => return Err((400, "工具发行身份不匹配，无法在原生宿主启动".into())),
        };
        drop(slots);
        match self
            .describe(&loaded, conf.pointer(&format!("/toolConfigs/{id}")))
            .await
        {
            NativeState::Ready(ready) => Ok(*ready),
            NativeState::Failed(message) => Err((400, message)),
        }
    }

    /// 校验 v2 插件配置：原生内置工具纯 Rust 校验；运行中 QuickJS 实例复用现有句柄，未启用插件在隔离临时宿主内校验并立即回收。
    pub async fn validateToolConfig(
        &self,
        id: &str,
        config: Map<String, Value>,
    ) -> Result<Map<String, Value>, (u16, String)> {
        if !validId(id) {
            return Err((400, "工具名称无效".into()));
        }
        if let Some(plugin) = crate::builtinTools::BuiltinToolRegistry::get(id) {
            if crate::builtinTools::isRemoved(&self.config.dataRoot, id)
                .map_err(|msg| (409, msg))?
            {
                return Err((404, "工具不存在".into()));
            }
            let merged = crate::builtinTools::mergeRuleDefaults(
                &plugin.configRules(),
                Some(&Value::Object(config)),
            );
            return plugin.validateConfig(merged).map_err(|msg| (400, msg));
        }
        let files = ScopedFiles::openUnleased(&self.config.installDir)
            .map_err(|_| (404, "工具不存在".into()))?;
        let bytes = files
            .read(&format!("{id}.tool.js"), maxPluginFileBytes)
            .map_err(|e| {
                if e.code() == "ENOENT" {
                    (404, "工具不存在".into())
                } else {
                    (400, format!("工具文件无法读取（{}）", e.code()))
                }
            })?;
        let parsed = manifest::parse(id, &bytes).map_err(|m| (400, m))?;
        let merged = manifest::config(&parsed.manifest, Some(&Value::Object(config)));

        // 若全局实例已就绪且磁盘字节未变，直接复用现有句柄。
        let revision = format!("{:x}", Sha256::digest(&bytes));
        let liveHandle = self
            .live
            .read()
            .get(&instanceKey(id, None))
            .filter(|loaded| loaded.revision == revision && !loaded.handle.session().isRevoked())
            .map(|loaded| loaded.handle.clone());
        if let Some(handle) = liveHandle {
            return handle
                .validateConfig(merged, Cancellation::new())
                .await
                .map_err(|e| (400, e.message));
        }

        let host = PluginHost::new();
        let instanceId = format!("validate-{id}-{}", uuid::Uuid::new_v4());
        let handle = host
            .load(
                PluginSession {
                    instanceId: instanceId.clone(),
                    pluginId: id.to_owned(),
                },
                parsed.source,
            )
            .await
            .map_err(|e| (400, e.message))?;
        let outcome = handle
            .validateConfig(merged, Cancellation::new())
            .await
            .map_err(|e| (400, e.message));
        host.unload(&instanceId).await;
        host.shutdown().await;
        outcome
    }

    /// 宿主驱动的管理调用（`POST /api/tools/action`）：带宿主构造的受信上下文与配置修订号，
    /// 不借用任何回合的 `Invocation`。
    #[allow(clippy::too_many_arguments)]
    pub async fn manage(
        self: &Arc<Self>,
        id: &str,
        conf: &Value,
        configRevision: String,
        action: &str,
        input: Map<String, Value>,
        context: TrustedContext,
        cancel: CancellationToken,
    ) -> Result<Value, (u16, String)> {
        if let Some(plugin) = crate::builtinTools::BuiltinToolRegistry::get(id) {
            if !validId(id) {
                return Err((400, "工具名称无效".into()));
            }
            if crate::builtinTools::isRemoved(&self.config.dataRoot, id)
                .map_err(|msg| (409, msg))?
            {
                return Err((404, "工具不存在".into()));
            }
            if crate::builtinTools::isDisabled(&self.config.dataRoot, id)
                .map_err(|msg| (409, msg))?
            {
                return Err((403, "工具已禁用或未安装".into()));
            }
            let merged = crate::builtinTools::mergeRuleDefaults(
                &plugin.configRules(),
                conf.pointer(&format!("/toolConfigs/{id}")),
            );
            let validated = plugin.validateConfig(merged).map_err(|msg| (400, msg))?;
            let callId = format!("manage-{}", uuid::Uuid::new_v4());
            let ctx = crate::builtinTools::BuiltinManageContext {
                pluginId: plugin.id(),
                trusted: &context,
                config: &validated,
                configRevision: &configRevision,
                dataRoot: &self.config.dataRoot,
                profile: &self.services.profile,
                services: &self.services,
                runtime: self,
                callKind: CallKind::Manage,
                callId: &callId,
                cancel,
            };
            return plugin.manage(ctx, action, input).await.map_err(|e| {
                let status = u16::try_from(e.status).unwrap_or(500);
                (status, e.message)
            });
        }
        let ready = self.ensureLoaded(id, conf).await?;
        self.verify(&ready.instanceId, ready.generation)
            .map_err(|msg| (409, msg))?;
        let callId = format!("manage-{}", uuid::Uuid::new_v4());
        let invocation = self
            .invocation(&ready, &context, &callId, CallKind::Manage, None)
            .map_err(|e| (u16::try_from(e.status).unwrap_or(500), e.message))?;
        let stop = Cancellation::new();
        let run = ready.loaded.handle.manage(ManageRequest {
            invocation: Arc::new(invocation),
            config: (*ready.config).clone(),
            configRevision,
            action: action.to_owned(),
            input,
            callId,
            cancel: stop.clone(),
        });
        tokio::pin!(run);
        let mut stopped = false;
        let outcome = loop {
            tokio::select! {
                res = &mut run => break res,
                _ = cancel.cancelled(), if !stopped => {
                    stop.cancel();
                    stopped = true;
                }
            }
        };
        outcome.map_err(|e| {
            let status = u16::try_from(e.status).unwrap_or(500);
            (status, e.message)
        })
    }

    /// 账号退出：撤销该账号名下的全部实例。
    pub async fn unloadAccount(&self, account: &str) {
        let mut slots = self.slots.lock().await;
        let keys: Vec<String> = slots
            .iter()
            .filter(|(_, s)| s.account.as_deref() == Some(account))
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            self.unloadSlot(&mut slots, &key).await;
        }
    }

    pub async fn shutdown(&self) {
        let mut slots = self.slots.lock().await;
        self.unloadAll(&mut slots).await;
        self.host.shutdown().await;
        if let Some(routes) = &self.services.routes {
            routes.shutdown().await;
        }
    }

    async fn unloadAll(&self, slots: &mut BTreeMap<String, Slot>) {
        let keys: Vec<String> = slots.keys().cloned().collect();
        for key in keys {
            self.unloadSlot(slots, &key).await;
        }
    }

    async fn unloadSlot(&self, slots: &mut BTreeMap<String, Slot>, key: &str) {
        self.live.write().remove(key);
        self.host.unload(key).await;
        if let (Some(slot), Some(lifecycle)) = (slots.remove(key), &self.services.lifecycle) {
            lifecycle.unloaded(&slot.id, key).await;
        }
    }

    pub fn executor(
        self: &Arc<Self>,
        plugin: &ReadyPlugin,
        context: Arc<TrustedContext>,
        pages: Arc<PageInteractions>,
        workspaceAccess: Option<WorkspaceAccess>,
    ) -> Arc<PluginExecutor> {
        Arc::new(PluginExecutor::new(
            self.clone(),
            plugin.clone(),
            context,
            pages,
            workspaceAccess,
        ))
    }

    /// 为一次具名调用构造 `Invocation`。能力 = 清单申请 ∩ 宿主授予；
    /// 未接入的桥返回 503，不回落到 Bun。
    pub(crate) fn invocation(
        &self,
        plugin: &ReadyPlugin,
        context: &TrustedContext,
        callId: &str,
        kind: CallKind,
        scope: Option<CallScope>,
    ) -> Result<Invocation, HostFailure> {
        let loaded = &plugin.loaded;
        let declared = &loaded.manifest.capabilities;
        let granted = grant::granted(
            &self.config.dataRoot,
            &loaded.id,
            &loaded.revision,
            loaded.manifest.version.as_str(),
            declared,
            loaded.builtin,
        );
        let mut invocation = Invocation::new(declared, &granted);
        // 内置插件随已审查调用绑定唯一只读公网 HTTPS origin（缺任一条件均不绑定）：
        // ① 仅随包字节完全一致的内置插件（`loaded.builtin`）；
        // ② 仅本次经 `reviewToolCall` 放行的工具调用，且工具参数 schema 声明了 `url` 属性；
        // ③ `declared` 与 `granted` 均开启 `network.request_origin`；
        // ④ `params.url` 为无账密公网 HTTPS URL（端口非 0，主机名过 `coda_core::origin::publicName`）。
        if loaded.builtin
            && kind == CallKind::Tool
            && let Some(callScope) = scope.as_ref()
            && plugin.tools.iter().any(|tool| {
                tool.name.as_str() == callScope.toolName
                    && tool
                        .parameters
                        .0
                        .get("properties")
                        .and_then(|v| v.0.as_object())
                        .and_then(|props| props.get("url"))
                        .is_some_and(Value::is_object)
            })
            && let Some(rawUrl) = callScope.params.get("url").and_then(Value::as_str)
            && let Ok(parsed) = url::Url::parse(rawUrl.trim())
            && parsed.scheme() == "https"
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.port() != Some(0)
            && parsed
                .host_str()
                .is_some_and(coda_core::origin::publicName)
        {
            let origin = parsed.origin().ascii_serialization();
            invocation = invocation.attachReadonlyRequestOrigin(declared, &granted, &origin);
        }
        if !declared.fs.is_empty() {
            let access = scope.as_ref().and_then(|s| s.workspaceAccess.as_ref());
            let mounts = self.mounts(declared, &loaded.id, context, access)?;
            invocation = invocation.attachFs(declared, &granted, mounts, context.restricted);
        }
        if !declared.services.is_empty() {
            // 只有带已授权回合的调用才能用页面通道；后台调用落到进程级实现。
            let target = match scope {
                Some(scope) => LimitedTarget::Turn(Box::new(TurnService {
                    scope,
                    dataRoot: self.config.dataRoot.clone(),
                    skills: self.skills.clone(),
                    fallback: self.services.service.clone(),
                })),
                None => LimitedTarget::Shared(self.services.service.clone()),
            };
            let bridge = Arc::new(Limited {
                target,
                permits: self.servicePermits.clone(),
            });
            invocation = invocation.attachServices(
                declared,
                &granted,
                ServiceContext {
                    instanceId: loaded.instanceId.clone(),
                    pluginId: loaded.id.clone(),
                    callId: callId.to_owned(),
                    workspaceId: context.workspaceId.clone(),
                    codaId: context.codaId.clone(),
                    isOwner: context.isOwner,
                    restricted: context.restricted,
                    accountScope: context.accountScope.clone(),
                },
                bridge,
            );
        }
        if !declared.browser.is_empty() {
            invocation = invocation.attachBrowser(
                declared,
                &granted,
                BrowserContext {
                    instanceId: loaded.instanceId.clone(),
                    pluginId: loaded.id.clone(),
                    callId: callId.to_owned(),
                    workspaceId: context.workspaceId.clone(),
                    ownerSessionId: context.sessionId.clone(),
                    isOwner: context.isOwner,
                    restricted: context.restricted,
                    mobile: context.mobile,
                },
                self.services.browser.clone(),
            );
        }
        if declared.ffmpeg == Some(true) {
            invocation = invocation.attachFfmpeg(
                declared,
                &granted,
                FfmpegContext {
                    instanceId: loaded.instanceId.clone(),
                    pluginId: loaded.id.clone(),
                    callId: callId.to_owned(),
                    workspaceId: context.workspaceId.clone(),
                    isOwner: context.isOwner,
                    restricted: context.restricted,
                },
                self.services.ffmpeg.clone(),
            );
        }
        if declared.asr == Some(true) {
            invocation = invocation.attachAsr(
                declared,
                &granted,
                AsrContext {
                    instanceId: loaded.instanceId.clone(),
                    pluginId: loaded.id.clone(),
                    callId: callId.to_owned(),
                    workspaceId: context.workspaceId.clone(),
                    isOwner: context.isOwner,
                    restricted: context.restricted,
                },
                self.services.asr.clone(),
            );
        }
        if !declared.routes.is_empty()
            && let Some(routes) = &self.services.routes
        {
            invocation = invocation.attachRoutes(
                declared,
                &granted,
                RouteContext {
                    instanceId: loaded.instanceId.clone(),
                    pluginId: loaded.id.clone(),
                    restricted: context.restricted,
                },
                routes.clone(),
            );
        }
        if let Some(extension) = &self.services.extension {
            invocation = extension.extend(
                invocation,
                context,
                kind,
                declared,
                &granted,
                &InstanceTarget {
                    pluginId: &loaded.id,
                    instanceId: &loaded.instanceId,
                },
            )?;
        }
        Ok(loaded.handle.attachSession(invocation))
    }

    pub(crate) fn workspaceMounts(
        &self,
        context: &TrustedContext,
        workspaceAccess: Option<&WorkspaceAccess>,
        mountWorkspace: bool,
    ) -> Result<FsMounts, HostFailure> {
        let mut mounts = FsMounts::new();
        if context.restricted {
            return Ok(mounts);
        }
        let guard: coda_host::WriteGuard = if let Some(access) = workspaceAccess {
            let policyFn = access.policy.clone();
            Arc::new(move |key| {
                let policy = policyFn().map_err(|_| {
                    hostFailure(503, "STORAGE_UNAVAILABLE", "受保护路径策略暂时不可用")
                })?;
                crate::files::checkProtectedPathKey(key, &policy.protectedPaths)
                    .and_then(|()| crate::files::checkProtectedPathKey(key, &policy.openDocuments))
                    .map_err(|msg| hostFailure(403, "FORBIDDEN", &msg))
            })
        } else {
            let dataRoot = self.config.dataRoot.clone();
            let bundle = self.config.productBundle.clone();
            let (botsRoot, extra) = self.protectedRoots.read().clone();
            Arc::new(move |key| {
                let paths = crate::desktop::protectedPaths(
                    &dataRoot,
                    &botsRoot,
                    bundle.as_deref(),
                    &extra,
                )
                .map_err(|_| hostFailure(503, "STORAGE_UNAVAILABLE", "受保护路径清单暂时不可用"))?;
                crate::files::checkProtectedPathKey(key, &paths)
                    .map_err(|msg| hostFailure(403, "FORBIDDEN", &msg))
            })
        };
        mounts = mounts.withWriteGuard(guard);
        if let (true, Some(dir), Some(client)) = (
            mountWorkspace,
            &context.workspace,
            &context.leaseClient,
        ) {
            let lease = Leases::open(dir, client).map_err(storageFailure)?;
            mounts.insertLeased(FileRoot::Workspace, &lease, "")?;
        }
        Ok(mounts)
    }

    /// ACT: 已挂 workspace、pluginData、assets、skills；bot、shared、temporary 根待后续按业务接入，
    /// 缺失的根对插件表现为不可用。所有写/删/改名/ffmpeg 输出经同一份保护清单守卫拦截。
    fn mounts(
        &self,
        declared: &coda_contracts::HostCapabilities,
        id: &str,
        context: &TrustedContext,
        workspaceAccess: Option<&WorkspaceAccess>,
    ) -> Result<FsMounts, HostFailure> {
        let wants = |root: FileRoot| declared.fs.iter().any(|item| item.root == root);
        let mut mounts = self.workspaceMounts(context, workspaceAccess, wants(FileRoot::Workspace))?;
        if context.restricted {
            return Ok(mounts);
        }
        if wants(FileRoot::PluginData) {
            let dir = self.config.dataRoot.join("toolData").join(id);
            std::fs::create_dir_all(&dir)
                .map_err(|_| hostFailure(503, "STORAGE_UNAVAILABLE", "插件数据目录不可用"))?;
            mounts.insertUnleased(FileRoot::PluginData, &dir)?;
        }
        if wants(FileRoot::Assets) {
            let dir = self.config.dataRoot.join("assets");
            std::fs::create_dir_all(&dir)
                .map_err(|_| hostFailure(503, "STORAGE_UNAVAILABLE", "全局素材目录不可用"))?;
            mounts.insertUnleased(FileRoot::Assets, &dir)?;
        }
        if wants(FileRoot::Skills) {
            let dir = self.config.dataRoot.join("skills");
            std::fs::create_dir_all(&dir)
                .map_err(|_| hostFailure(503, "STORAGE_UNAVAILABLE", "全局技能目录不可用"))?;
            mounts.insertUnleased(FileRoot::Skills, &dir)?;
        }
        Ok(mounts)
    }
}

fn scan(files: &ScopedFiles) -> BTreeMap<String, Stamp> {
    files
        .list("")
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| entry.kind == FileKind::File)
        .filter_map(|entry| {
            let id = entry.name.strip_suffix(".tool.js")?;
            validId(id).then(|| {
                let stamp = Stamp {
                    size: entry.size,
                    modifiedMs: entry.modifiedMs,
                };
                (id.to_owned(), stamp)
            })
        })
        .collect()
}
