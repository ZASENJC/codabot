//! 桌面组合根。公开入口、私有后台投递与回合查询共享同一个宿主注册表。
#![allow(non_snake_case, non_upper_case_globals)]
pub(crate) mod catalog;
pub use catalog::protectedPaths;
mod children;
mod execution;
mod goal;
mod history;
pub(crate) mod inputs;
mod locale;
pub(crate) use locale::Language;
mod mcpRun;
pub mod memory;
pub(crate) mod model;
pub(crate) mod reads;
mod resources;
mod single;
use crate::{
    dispatch::{NativeDispatch, RequestContext, RequestSource},
    history::{HistoryDirectory, WorkHistory},
    interactions::Interactions,
    management::{ActiveHistory, HistoryTarget, ManagementHost, WorkAction},
    model::ModelAuthority,
    turn::{
        Entry, PairedRoots, PreparedTurn, TurnError, TurnHost, TurnRequest, TurnSignals, Turns,
        single::SingleSessions,
    },
};
use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use axum::http::StatusCode;
use coda_core::{
    lease::Leases,
    storage::{ScopedFiles, StorageError},
};
use coda_kernel::KernelError;
use execution::Execution;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Weak},
};
use uuid::Uuid;

// `runs`、`dispatch` 与 `OperationRouter` 经类型擦除断开 `DesktopHost ↔ Execution / NativeDispatch / ControlRoutes` 的具体类型环，
// 避免 rustc 在检查含 `&DesktopHost` 的 `async fn` 时于多路自反图上反复展开 `Send`/`Sync` 自动 trait 证明。
type AnyWeak = Weak<dyn std::any::Any + Send + Sync>;
type Runs = Arc<Mutex<HashMap<(PathBuf, String), AnyWeak>>>;

#[derive(Clone, Debug)]
#[cfg_attr(not(feature = "news"), allow(dead_code))]
pub(crate) struct ActiveRunSnapshot {
    pub workspace: PathBuf,
    pub file: String,
    pub startedAtMs: i64,
    pub isBot: bool,
}

#[derive(Clone)]
pub(crate) struct OperationRouter {
    routes: AnyWeak,
    shutdown: crate::turn::shutdown::Shutdown,
}

/// 仅在本次调用期间持有路由与准入守卫，不放入工具目录和后台回调。
pub(crate) struct ActiveRoutes {
    pub(crate) routes: Arc<crate::routes::ControlRoutes>,
    _entry: tokio::sync::OwnedRwLockReadGuard<()>,
}

impl OperationRouter {
    pub(crate) fn enter(&self) -> Result<ActiveRoutes, TurnError> {
        let entry = self.shutdown.enter()?;
        let routes = self.routes.upgrade()
            .and_then(|value| value.downcast::<crate::routes::ControlRoutes>().ok())
            .ok_or_else(crate::turn::shutdown::Shutdown::error)?;
        Ok(ActiveRoutes { routes, _entry: entry })
    }
}

#[derive(Clone)]
pub struct DesktopHost {
    data: PathBuf,
    bots: PathBuf,
    model: Option<ModelAuthority>,
    interactions: Arc<Interactions>,
    runs: Runs,
    sessionClient: String,
    bundleTools: Option<PathBuf>,
    protectedRoots: Vec<PathBuf>,
    #[cfg_attr(not(any(feature = "work", feature = "science")), allow(dead_code))]
    appVersion: String,
    memory: Arc<crate::memory::MemoryStore>,
    mcp: Option<Arc<crate::mcpClient::McpClients>>,
    plugins: Option<Arc<crate::plugins::PluginRuntime>>,
    pageControl: Option<Arc<crate::registry::control::PageControl>>,
    media: Option<Arc<crate::media::NativeMediaTasks>>,
    botRegistry: Arc<crate::routes::bot::BotRegistryStore>,
    activity: Arc<crate::activity::ActivityRegistry>,
    dispatch: Arc<std::sync::OnceLock<AnyWeak>>,
    // 未装配、显式无控制面（routes）和已装配三个状态，弱引用失效不能按未启用处理。
    operationRouter: Arc<std::sync::OnceLock<Option<OperationRouter>>>,
    mobile: Arc<std::sync::atomic::AtomicBool>,
    userHome: Arc<std::sync::OnceLock<PathBuf>>,
    vaultProfile: Arc<std::sync::OnceLock<String>>,
    scienceMemories: Arc<
        parking_lot::Mutex<std::collections::HashMap<PathBuf, Arc<crate::memory::MemoryStore>>>,
    >,
    /// QQ 会话独立记忆库（docs/imConnectorDesign.md §7），按会话目录缓存。
    qqChatMemories: Arc<
        parking_lot::Mutex<std::collections::HashMap<PathBuf, Arc<crate::memory::MemoryStore>>>,
    >,
    #[cfg(feature = "science")]
    scienceOutbound: Arc<std::sync::OnceLock<Arc<coda_science::outbound::ScienceOutbound>>>,
    #[cfg(feature = "work")]
    workspaceHub: Arc<std::sync::OnceLock<Arc<crate::workspaceCollab::WorkspaceHub>>>,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    browser: Arc<std::sync::OnceLock<Arc<crate::executors::browser::NativeBrowserBridge>>>,
}

impl DesktopHost {
    pub(crate) fn nativeMedia(&self) -> Option<&Arc<crate::media::NativeMediaTasks>> {
        self.media.as_ref()
    }

    pub fn setMobile(&self, mobile: bool) {
        self.mobile
            .store(mobile, std::sync::atomic::Ordering::Release);
    }

    pub fn isMobile(&self) -> bool {
        self.mobile.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn setUserHome(&self, home: PathBuf) {
        let _ = self.userHome.set(home);
    }

    pub fn setVaultProfile(&self, profile: impl Into<String>) {
        let _ = self.vaultProfile.set(profile.into());
    }

    #[cfg_attr(not(feature = "work"), allow(dead_code))]
    pub(crate) fn pageControl(&self) -> Option<&Arc<crate::registry::control::PageControl>> {
        self.pageControl.as_ref()
    }

    #[cfg(feature = "work")]
    pub fn workspaceHub(&self) -> coda_work::WorkResult<Arc<crate::workspaceCollab::WorkspaceHub>> {
        if let Some(existing) = self.workspaceHub.get() {
            return Ok(existing.clone());
        }
        let profile = self
            .vaultProfile
            .get()
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| coda_work::WorkError::unavailable("凭据库配置尚未就绪，请稍后重试"))?;
        let created = Arc::new(crate::workspaceCollab::WorkspaceHub::new(
            self.data.clone(),
            profile,
        )?);
        let _ = self.workspaceHub.set(created.clone());
        Ok(self.workspaceHub.get().cloned().unwrap_or(created))
    }

    /// 注入共享的原生浏览器执行器，以便临时对话关闭时同步回收对应浏览器会话。
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    pub fn setBrowser(&self, browser: Arc<crate::executors::browser::NativeBrowserBridge>) {
        let _ = self.browser.set(browser);
    }

    /// 桌面和移动端装配根持有强引用，宿主与工具目录仅保存弱句柄。
    pub fn setOperationRouter(&self, control: Arc<crate::routes::ControlRoutes>) {
        let Some(dispatch) = self.dispatch() else {
            return;
        };
        let erased: Arc<dyn std::any::Any + Send + Sync> = control;
        let _ = self.operationRouter.set(Some(OperationRouter {
            routes: Arc::downgrade(&erased),
            shutdown: dispatch.turns().shutdown.clone(),
        }));
    }

    pub(crate) fn operationRouter(&self) -> Option<OperationRouter> {
        self.operationRouter.get()?.clone()
    }

    pub(crate) fn activeRoutes(&self) -> Result<ActiveRoutes, TurnError> {
        self.operationRouter.get().and_then(Option::as_ref)
            .ok_or_else(|| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "应用操作路由尚未就绪"))?
            .enter()
    }

    /// 只有在线的路由才能确认未启用或无绑定；停服时不能按无待审项放行。
    #[cfg(feature = "harness")]
    pub(crate) fn harnessHubForGate(&self) -> Result<Option<Arc<coda_harness::remote::RemoteHub>>, TurnError> {
        if matches!(self.operationRouter.get(), Some(None)) {
            return Ok(None);
        }
        Ok(self.activeRoutes()?.routes.control().harnessHubForGate())
    }

    pub fn activity(&self) -> &Arc<crate::activity::ActivityRegistry> {
        &self.activity
    }

    pub(crate) fn existingGroupRooms(&self) -> Option<Arc<crate::groupRoom::GroupRoomHub>> {
        self.dispatch()?.existingGroupRooms()
    }

    pub(crate) fn openGroupRoom(&self, file: &str) -> Result<Arc<crate::groupRoom::GroupRoom>, TurnError> {
        self.dispatch()
            .ok_or_else(crate::turn::shutdown::Shutdown::error)?
            .openGroupRoom(file)
    }

    pub(crate) fn botsDir(&self) -> &Path {
        &self.bots
    }

    pub(crate) fn memoryStore(&self) -> &Arc<crate::memory::MemoryStore> {
        &self.memory
    }

    pub(crate) fn plugins(&self) -> Option<&Arc<crate::plugins::PluginRuntime>> {
        self.plugins.as_ref()
    }

    pub(crate) fn mcpClients(&self) -> Option<&Arc<crate::mcpClient::McpClients>> {
        self.mcp.as_ref()
    }

    pub(crate) fn bundleTools(&self) -> Option<&PathBuf> {
        self.bundleTools.as_ref()
    }

    pub(crate) fn protectedRoots(&self) -> &[PathBuf] {
        &self.protectedRoots
    }

    pub(crate) fn sessionClient(&self) -> &str {
        &self.sessionClient
    }

    pub(crate) fn userHomeDir(&self) -> Option<PathBuf> {
        self.userHome.get().cloned().or_else(std::env::home_dir)
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    pub(crate) fn browserBridge(
        &self,
    ) -> Option<Arc<crate::executors::browser::NativeBrowserBridge>> {
        self.browser.get().cloned()
    }

    pub(crate) fn shutdownEnter(&self) -> Option<tokio::sync::OwnedRwLockReadGuard<()>> {
        self.dispatch()?.turns().shutdown.enter().ok()
    }

    pub(crate) fn isGroupBotFile(&self, file: &str) -> bool {
        let Ok(reg) = readJson(&self.bots, "bots.json") else {
            return false;
        };
        reg["bots"][file]["members"].is_array()
    }

    pub(crate) fn readBotMeta(&self, file: &str) -> Result<Value> {
        let reg = readJson(&self.bots, "bots.json")?;
        Ok(reg["bots"][file].clone())
    }

    pub(crate) fn loadGroupRoster(
        &self,
        groupFile: &str,
    ) -> Result<Vec<crate::groupRoom::mention::RosterMember>> {
        let reg = readJson(&self.bots, "bots.json")?;
        let Some(members) = reg["bots"][groupFile]["members"].as_array() else {
            anyhow::bail!("目标会话不是群聊");
        };
        let ctx = RequestContext::local(None, Arc::new(locale::Language));
        let mut out = Vec::new();
        for item in members {
            let Some(mFile) = item.as_str() else {
                continue;
            };
            // 仅保留仍登记在册的非群聊单个成员。
            if !reg["bots"][mFile].is_object() || reg["bots"][mFile]["members"].is_array() {
                continue;
            }
            let name = self
                .botName(mFile, &ctx)
                .unwrap_or_else(|_| mFile.trim_end_matches(".jsonl").to_owned());
            out.push(crate::groupRoom::mention::RosterMember {
                file: mFile.to_owned(),
                name,
                storeId: reads::storeId(mFile),
            });
        }
        Ok(out)
    }

    pub(crate) async fn defaultBotModelId(&self) -> Result<String> {
        let conf = self.settings()?;
        if let Some(m) = conf
            .pointer("/settings/botLastModel/modelId")
            .or_else(|| conf.pointer("/settings/botLastModel"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(m.to_owned());
        }
        if let Some(authority) = self.model.as_ref()
            && let Ok(catalog) = authority.listTextCatalog(true, None, false).await
            && let Some(id) = catalog
                .iter()
                .find(|m| m["streaming"].as_bool() == Some(true))
                .and_then(|m| m["modelId"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            return Ok(id.to_owned());
        }
        self.defaultOnlineAccountModelId().await
    }

    pub(crate) async fn defaultOnlineAccountModelId(&self) -> Result<String> {
        let conf = self.settings()?;
        if let Some(m) = conf
            .pointer("/settings/botLastModel/modelId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with("custom:"))
        {
            return Ok(m.to_owned());
        }
        if let Some(authority) = self.model.as_ref()
            && let Ok(catalog) = authority.listTextCatalog(false, None, false).await
            && let Some(id) = catalog
                .iter()
                .find(|m| {
                    m["streaming"].as_bool() == Some(true)
                        && m["modelId"]
                            .as_str()
                            .is_some_and(|s| !s.is_empty() && !s.starts_with("custom:"))
                })
                .and_then(|m| m["modelId"].as_str())
        {
            return Ok(id.to_owned());
        }
        anyhow::bail!("当前没有可用的在线账号流式模型，请先登录账号或为该成员配置可用模型")
    }

    pub(crate) fn weakDispatch(&self) -> Weak<NativeDispatch> {
        self.dispatch()
            .as_ref()
            .map(Arc::downgrade)
            .unwrap_or_default()
    }

    pub(crate) fn dispatch(&self) -> Option<Arc<NativeDispatch>> {
        self.dispatch
            .get()?
            .upgrade()?
            .downcast::<NativeDispatch>()
            .ok()
    }

    pub(crate) fn account(
        &self,
    ) -> Option<&Arc<coda_core::desktopAccount::DesktopAccountAuthority>> {
        self.model.as_ref().map(ModelAuthority::account)
    }

    pub(crate) fn model(&self) -> Option<&ModelAuthority> {
        self.model.as_ref()
    }

    pub(crate) fn memory(&self) -> &Arc<crate::memory::MemoryStore> {
        &self.memory
    }

    /// 打开并缓存指定论文工作区垂直隔离的 `MemoryStore`（落盘 `<workspaceDir>/.coda/science/memories/`，绝不与个人全局库或其他论文工作区共享）。
    pub fn scienceMemoryStore(
        &self,
        workspaceDir: &Path,
    ) -> Result<Arc<crate::memory::MemoryStore>> {
        let canonical = coda_core::path::canonicalizePath(workspaceDir)
            .map_err(|_| anyhow::anyhow!("论文工作区目录不存在或无法访问"))?;
        let conf = self.settings()?;
        let memCfg = crate::memory::parseSettingsConfig(&conf);
        {
            let map = self.scienceMemories.lock();
            if let Some(existing) = map.get(&canonical) {
                let _ = existing.configureFull(memCfg);
                return Ok(existing.clone());
            }
        }
        let dotCoda = canonical.join(".coda");
        if std::fs::symlink_metadata(&dotCoda).is_ok_and(|m| m.is_symlink()) {
            anyhow::bail!("论文工作区内部目录不能是符号链接");
        }
        let sciRoot = dotCoda.join("science");
        if std::fs::symlink_metadata(&sciRoot).is_ok_and(|m| m.is_symlink()) {
            anyhow::bail!("论文工作区科研目录不能是符号链接");
        }
        let store = Arc::new(
            crate::memory::MemoryStore::openWorkspaceAfterDrain(
                &sciRoot,
                canonical.clone(),
                || Ok(()),
            )
            .map_err(|e| anyhow::anyhow!(e.message))?,
        );
        store
            .configureFull(memCfg)
            .map_err(|e| anyhow::anyhow!(e.message))?;
        crate::memory::ensureGitExclude(&canonical, true);
        let mut map = self.scienceMemories.lock();
        if let Some(raced) = map.get(&canonical) {
            return Ok(raced.clone());
        }
        map.insert(canonical, store.clone());
        Ok(store)
    }

    /// 打开并缓存 QQ 会话独立记忆库（`<会话目录>/.memory/`），每次取用时按当前「设置 → 记忆」与会话的「向量检索」开关重新配置。
    pub fn qqChatMemoryStore(
        &self,
        chatDir: &Path,
        vector: bool,
    ) -> Result<Arc<crate::memory::MemoryStore>> {
        let conf = self.settings()?;
        let memCfg = crate::memory::parseSettingsConfig(&conf);
        let cached = self.qqChatMemories.lock().get(chatDir).cloned();
        if let Some(existing) = cached {
            existing
                .configureQqChat(memCfg, vector)
                .map_err(|e| anyhow::anyhow!(e.message))?;
            return Ok(existing);
        }
        for path in [chatDir.to_path_buf(), chatDir.join(".memory")] {
            if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                anyhow::bail!("QQ 会话记忆目录不能是符号链接");
            }
        }
        let store = Arc::new(
            crate::memory::MemoryStore::openQqChat(chatDir)
                .map_err(|e| anyhow::anyhow!(e.message))?,
        );
        store
            .configureQqChat(memCfg, vector)
            .map_err(|e| anyhow::anyhow!(e.message))?;
        let mut map = self.qqChatMemories.lock();
        if let Some(raced) = map.get(chatDir) {
            return Ok(raced.clone());
        }
        map.insert(chatDir.to_path_buf(), store.clone());
        Ok(store)
    }

    /// 删除会话记忆前从缓存取出并排空关闭。
    pub async fn closeQqChatMemoryStore(&self, chatDir: &Path) {
        let taken = self.qqChatMemories.lock().remove(chatDir);
        if let Some(store) = taken {
            let _ = store.closeForHandoff().await;
        }
    }

    /// 当全局记忆配置更新时，同步刷新所有已打开的论文工作区记忆库配置并返回其实例列表以便触发后台向量补齐。
    pub fn refreshScienceMemoryStores(
        &self,
        config: &crate::memory::MemoryConfig,
    ) -> Vec<Arc<crate::memory::MemoryStore>> {
        let stores: Vec<Arc<crate::memory::MemoryStore>> =
            self.scienceMemories.lock().values().cloned().collect();
        for st in &stores {
            let _ = st.configureFull(config.clone());
        }
        stores
    }

    pub(crate) fn dataDir(&self) -> &Path {
        &self.data
    }

    #[cfg(feature = "science")]
    pub(crate) fn scienceOutbound(&self) -> Result<Arc<coda_science::outbound::ScienceOutbound>> {
        if let Some(existing) = self.scienceOutbound.get() {
            return Ok(existing.clone());
        }
        let created = Arc::new(
            coda_science::outbound::ScienceOutbound::new()
                .map_err(|e| anyhow::anyhow!(e.message))?,
        );
        let _ = self.scienceOutbound.set(created.clone());
        Ok(self.scienceOutbound.get().cloned().unwrap_or(created))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn routes(
    data: PathBuf,
    bots: PathBuf,
    model: Option<ModelAuthority>,
    bundleTools: Option<PathBuf>,
    protectedRoots: Vec<PathBuf>,
    appVersion: String,
    memory: Arc<crate::memory::MemoryStore>,
    mcp: Option<Arc<crate::mcpClient::McpClients>>,
    plugins: Option<Arc<crate::plugins::PluginRuntime>>,
) -> Result<Arc<NativeDispatch>> {
    let (dispatch, host) = routesWithRegistry(
        data,
        bots,
        model,
        bundleTools,
        protectedRoots,
        appVersion,
        memory,
        mcp,
        plugins,
        None,
        None,
    )?;
    let _ = host.operationRouter.set(None);
    Ok(dispatch)
}

/// N3-C：装配桌面组合根并返回共享的 `DesktopHost`，供原生对外 `/mcp` 复用同一套回合与工具注册。
#[allow(clippy::too_many_arguments)]
pub fn routesWithRegistry(
    data: PathBuf,
    bots: PathBuf,
    model: Option<ModelAuthority>,
    bundleTools: Option<PathBuf>,
    protectedRoots: Vec<PathBuf>,
    appVersion: String,
    memory: Arc<crate::memory::MemoryStore>,
    mcp: Option<Arc<crate::mcpClient::McpClients>>,
    plugins: Option<Arc<crate::plugins::PluginRuntime>>,
    pageControl: Option<Arc<crate::registry::control::PageControl>>,
    media: Option<Arc<crate::media::NativeMediaTasks>>,
) -> Result<(Arc<NativeDispatch>, Arc<DesktopHost>)> {
    ensure!(
        data.is_absolute() && bots.is_absolute(),
        "宿主数据根必须是绝对目录"
    );
    crate::builtinTools::migrateLegacyWorkspaceToolToFiles(&data, &bots);
    let botRegistry = Arc::new(crate::routes::bot::BotRegistryStore::new(bots.clone()));
    let host = Arc::new(DesktopHost {
        data: data.clone(),
        bots,
        model,
        bundleTools,
        protectedRoots,
        appVersion,
        memory,
        mcp,
        plugins,
        pageControl,
        media,
        botRegistry,
        activity: crate::activity::ActivityRegistry::new(),
        dispatch: Arc::new(std::sync::OnceLock::new()),
        operationRouter: Arc::new(std::sync::OnceLock::new()),
        mobile: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        userHome: Arc::new(std::sync::OnceLock::new()),
        vaultProfile: Arc::new(std::sync::OnceLock::new()),
        scienceMemories: Arc::new(parking_lot::Mutex::new(std::collections::HashMap::new())),
        qqChatMemories: Arc::new(parking_lot::Mutex::new(std::collections::HashMap::new())),
        #[cfg(feature = "science")]
        scienceOutbound: Arc::new(std::sync::OnceLock::new()),
        #[cfg(feature = "work")]
        workspaceHub: Arc::new(std::sync::OnceLock::new()),
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        browser: Arc::new(std::sync::OnceLock::new()),
        interactions: Interactions::new(),
        runs: Default::default(),
        sessionClient: Uuid::new_v4().to_string(),
    });
    let turns = Turns::new(host.clone());
    let single = SingleSessions::new(Arc::new(crate::management::single::TemporaryHost::new(
        data,
        host.clone(),
    )));
    let dispatch = Arc::new(
        NativeDispatch::new(turns, single, Arc::new(locale::Language))
            .withManagement(host.clone())
            .withReads(host.clone()),
    );
    let erasedDispatch: Arc<dyn std::any::Any + Send + Sync> = dispatch.clone();
    let _ = host.dispatch.set(Arc::downgrade(&erasedDispatch));
    Ok((dispatch, host))
}

pub(crate) fn turnError(error: impl Into<anyhow::Error>) -> TurnError {
    let error = error.into();
    if let Some(te) = error.downcast_ref::<TurnError>() {
        return te.clone();
    }
    if let Some(kind) = coda_kernel::transport::transportFailureKind(&error) {
        use coda_kernel::transport::TransportFailureKind;
        let (status, code, message) = match kind {
            TransportFailureKind::OutputTruncated => (
                StatusCode::BAD_GATEWAY,
                "MODEL_OUTPUT_TRUNCATED",
                "模型输出达到上限被截断，可发送「继续」让模型接着输出，或精简问题后重试",
            ),
            TransportFailureKind::StreamIdleTimeout => (
                StatusCode::GATEWAY_TIMEOUT,
                "MODEL_STREAM_TIMEOUT",
                "模型响应长时间无输出超时（超过 300 秒未收到新数据），请稍后重试或切换模型",
            ),
            TransportFailureKind::StreamTimeout => (
                StatusCode::GATEWAY_TIMEOUT,
                "MODEL_STREAM_TIMEOUT",
                "模型单次回复总时长超时（超过 60 分钟），请精简任务或切换模型重试",
            ),
            TransportFailureKind::ContentRefused => (
                StatusCode::BAD_GATEWAY,
                "MODEL_CONTENT_REFUSED",
                "模型拒绝或过滤了本次输出，请调整提示内容或切换模型重试",
            ),
            TransportFailureKind::InvalidStreamResponse => (
                StatusCode::BAD_GATEWAY,
                "MODEL_INVALID_RESPONSE",
                "模型返回了不完整或无法解析的响应，请稍后重试或切换模型",
            ),
        };
        return TurnError {
            status,
            message: message.into(),
            code: Some(code.into()),
        };
    }
    let proxy = coda_kernel::transport::proxyFailureStatus(&error);
    let kernelFailure = error.downcast_ref::<crate::driver::KernelFailure>();
    let code = error
        .downcast_ref::<KernelError>()
        .map(|e| e.0)
        .or_else(|| error.downcast_ref::<StorageError>().map(StorageError::code))
        .or_else(|| {
            error
                .downcast_ref::<crate::driver::ToolStopped>()
                .map(|e| e.code)
        })
        .or_else(|| kernelFailure.map(|e| e.code.as_str()));
    let status = match code {
        // 授权被拒是对主人的答复，原因随消息返回；授权环节失败则是本轮状态已变化。
        Some("TOOL_DENIED") => 403,
        Some("TOOL_REVIEW" | "REQUEST_LIMIT") => 409,
        Some("ENOENT" | "MODEL_OFFLINE") => 404,
        Some(
            "EEXIST"
            | "ESTALE"
            | "EBUSY"
            | "LEASE_HELD"
            | "LEASE_LOST"
            | "leaseHeld"
            | "leaseLost"
            | "HISTORY_READONLY"
            | "MODEL_GRANT_CHANGED"
            | "SESSION_BUSY"
            | "DUPLICATE_RUN"
            | "EMPTY_SESSION"
            | "INCOMPLETE_TOOL_TURN",
        ) => 409,
        Some("EACCES" | "EPERM") => 403,
        Some(
            "EINVAL"
            | "INVALID_RESEND_TARGET"
            | "INVALID_SESSION_FILE"
            | "INVALID_MEDIA_PATH"
            | "UNSUPPORTED_SYSTEM_HISTORY"
            | "ENDPOINT_NOT_SUPPORTED"
            | "MODEL_CONTEXT_LIMIT"
            | "MODEL_RESPONSES_MIN_OUTPUT"
            | "MODEL_THINKING_BUDGET"
            | "MODEL_VISION_UNSUPPORTED"
            | "MODEL_IMAGE_FORMAT"
            | "MODEL_IMAGE_ROLE",
        ) => 400,
        Some("EFBIG" | "MODEL_IMAGES_TOO_LARGE" | "SESSION_TOO_LARGE") => 413,
        Some("upstream_rate_limited" | "rate_limited" | "too_many_concurrent_requests") => 429,
        Some("ABORTED" | "CANCELLED") => 499,
        Some("ENOSPC") => 507,
        Some("EIO" | "SESSION_WRITE") => 500,
        Some("MODEL_STREAM_TIMEOUT") => 504,
        Some(
            "INVALID_TOOL_ARGUMENTS"
            | "UNDECLARED_TOOL"
            | "MODEL_COMPLETE"
            | "MODEL_OUTPUT_TRUNCATED"
            | "MODEL_CONTENT_REFUSED"
            | "MODEL_INVALID_RESPONSE"
            | "EMBEDDED_ENGINE"
            | "KERNEL_WORKER",
        ) => 502,
        _ => error
            .downcast_ref::<StorageError>()
            .map(StorageError::status)
            .or_else(|| {
                error
                    .downcast_ref::<coda_core::model::ModelError>()
                    .map(|e| e.status())
            })
            .or_else(|| {
                error
                    .downcast_ref::<coda_core::desktopAccount::DesktopAccountError>()
                    .map(|e| e.status())
            })
            .or_else(|| {
                error
                    .downcast_ref::<coda_core::offlineProviders::OfflineProviderError>()
                    .map(|e| e.status())
            })
            .or_else(|| kernelFailure.and_then(|e| e.status))
            .or_else(|| proxy.map(|(s, _)| s.as_u16()))
            .unwrap_or(503),
    };
    let kernelMessage = kernelFailure
        .map(|e| e.message.trim())
        .filter(|s| !s.is_empty());
    let proxyDetail = coda_kernel::transport::proxyFailureDetail(&error);
    let resolvedCode = code.or_else(|| proxyDetail.and_then(|d| d.code));
    let message = match resolvedCode {
        Some("REQUEST_LIMIT") => format!(
            "本轮已连续请求模型 {} 次仍未做完，先停在这里；发送「继续」可接着做",
            crate::goal::maxRequestsPerRound
        ),
        Some("MODEL_COMPLETE") => "模型生成过程中断，请稍后重试或切换模型".into(),
        Some("MODEL_OUTPUT_TRUNCATED") => kernelMessage.map(str::to_owned).unwrap_or_else(|| {
            "模型输出达到上限被截断，可发送「继续」让模型接着输出，或精简问题后重试".into()
        }),
        Some("MODEL_STREAM_TIMEOUT") => kernelMessage.map(str::to_owned).unwrap_or_else(|| {
            "模型响应长时间无输出超时（超过 300 秒未收到新数据），请稍后重试或切换模型".into()
        }),
        Some("MODEL_CONTENT_REFUSED") => kernelMessage
            .map(str::to_owned)
            .unwrap_or_else(|| "模型拒绝或过滤了本次输出，请调整提示内容或切换模型重试".into()),
        Some("MODEL_INVALID_RESPONSE") => kernelMessage
            .map(str::to_owned)
            .unwrap_or_else(|| "模型返回了不完整或无法解析的响应，请稍后重试或切换模型".into()),
        Some("ENOSPC") => kernelMessage
            .filter(|s| *s != "ENOSPC")
            .map(str::to_owned)
            .unwrap_or_else(|| "磁盘空间不足，无法写入会话文件。".into()),
        Some("EIO" | "SESSION_WRITE") => kernelMessage
            .filter(|s| !matches!(*s, "EIO" | "SESSION_WRITE"))
            .map(str::to_owned)
            .unwrap_or_else(|| "写入会话文件失败，请检查磁盘状态后重试。".into()),
        Some("INVALID_MEDIA_PATH") => kernelMessage
            .filter(|s| *s != "INVALID_MEDIA_PATH")
            .map(str::to_owned)
            .unwrap_or_else(|| {
                "会话中的媒体引用路径无效或越出工作区，已拒绝读取。请保留原会话并新建对话。".into()
            }),
        Some("UNSUPPORTED_SYSTEM_HISTORY") => {
            "会话仅可读取（旧会话的系统提示分段或工具声明格式无法完整回放）。请新建会话继续。"
                .into()
        }
        Some("MODEL_CONTEXT_LIMIT") => {
            "当前对话已达到所选模型的上下文上限。请压缩对话、新建对话或选择更大窗口的模型".into()
        }
        Some("MODEL_RESPONSES_MIN_OUTPUT") => {
            "所选协议至少需要 16 个输出 token，请提高输出上限或压缩对话".into()
        }
        Some("MODEL_THINKING_BUDGET") => {
            "剩余输出预算不足以启用思考，请关闭思考、压缩对话或提高输出上限".into()
        }
        Some("MODEL_VISION_UNSUPPORTED") => {
            "所选模型未声明图像输入能力，请选择支持图片的模型或新建纯文字对话".into()
        }
        Some("MODEL_IMAGE_FORMAT") => {
            "该格式不能作为模型图片输入，请改用 PNG、JPEG、WebP 或 GIF".into()
        }
        Some("MODEL_IMAGES_TOO_LARGE") => "本轮图片超过请求大小上限，请减少图片或新建对话".into(),
        Some("MODEL_IMAGE_ROLE") => "仅支持用户消息或工具结果中的图片".into(),
        Some("INVALID_TOOL_ARGUMENTS" | "UNDECLARED_TOOL") => {
            "模型返回了无效的工具调用，请重试或切换模型".into()
        }
        Some("MODEL_OFFLINE") => "模型已下线，请重选".into(),
        Some("ENDPOINT_NOT_SUPPORTED") => "该模型不支持当前协议".into(),
        _ => {
            if let Some(msg) = kernelMessage
                .filter(|s| kernelFailure.is_some_and(|kf| kf.status.is_some()) || !s.is_ascii())
            {
                msg.to_owned()
            } else {
                let mapped = coda_core::desktopAccount::mapGatewayErrorMessage(
                    status,
                    resolvedCode,
                    proxyDetail.and_then(|d| d.message),
                    proxyDetail.and_then(|d| d.retryAfterSecs),
                );
                if proxyDetail.is_some() && status >= 500 {
                    match mapped {
                        Some(msg)
                            if msg != "服务暂时不可用，请稍后再试"
                                && msg != "模型上游暂时异常，请稍后再试" =>
                        {
                            if msg.contains(&format!("HTTP {status}")) {
                                msg
                            } else {
                                format!("{msg}（HTTP {status}），请稍后重试或切换模型")
                            }
                        }
                        _ => format!("模型服务暂时异常（HTTP {status}），请稍后重试或切换模型"),
                    }
                } else {
                    mapped.unwrap_or_else(|| {
                        if status >= 500 {
                            format!("模型服务暂时异常（HTTP {status}），请稍后重试或切换模型")
                        } else {
                            error.to_string()
                        }
                    })
                }
            }
        }
    };
    TurnError {
        status: StatusCode::from_u16(status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        message,
        code: resolvedCode.map(str::to_owned),
    }
}
fn optional(files: &ScopedFiles, name: &str, max: usize) -> Result<Option<Vec<u8>>> {
    match files.read(name, max) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.code() == "ENOENT" => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub(crate) fn readJson(dir: &Path, name: &str) -> Result<Value> {
    let files = ScopedFiles::openUnleased(dir)?;
    optional(&files, name, 16 * 1024 * 1024)?
        .map(|v| serde_json::from_slice(&v))
        .transpose()?
        .map_or_else(
            || Ok(json!({})),
            |v: Value| {
                ensure!(v.is_object(), "配置必须是对象");
                Ok(v)
            },
        )
}
fn canonicalDirectory(path: &Path) -> Result<PathBuf, TurnError> {
    if coda_core::path::isWindowsPosixPath(&path.to_string_lossy()) {
        return Err(TurnError::bad(
            "Windows 下请点击「选择文件夹」从左侧 Linux 选择 WSL 目录，或填写 \\\\wsl.localhost\\<发行版>\\... 格式的完整路径",
        ));
    }
    if !path.is_absolute() {
        return Err(TurnError::bad("工作目录必须是绝对路径"));
    }
    let dir = coda_core::path::canonicalizePath(path)
        .map_err(|_| TurnError::new(StatusCode::NOT_FOUND, "工作目录不存在，请重新选择文件夹"))?;
    if !dir.is_dir() {
        return Err(TurnError::new(
            StatusCode::NOT_FOUND,
            "工作目录不是文件夹，请重新选择",
        ));
    }
    Ok(dir)
}
impl DesktopHost {
    pub(crate) fn settings(&self) -> Result<Value> {
        readJson(&self.data, "settings.json")
    }
    fn upgradeRun(weak: &AnyWeak) -> Option<Arc<Execution>> {
        weak.upgrade()?.downcast::<Execution>().ok()
    }
    fn registerRun(&self, key: (PathBuf, String), exec: Arc<Execution>) {
        let erased: Arc<dyn std::any::Any + Send + Sync> = exec;
        self.runs.lock().insert(key, Arc::downgrade(&erased));
    }
    fn active(&self, workspace: &Path, file: &str) -> Option<Arc<Execution>> {
        self.runs
            .lock()
            .get(&(workspace.to_owned(), file.into()))
            .and_then(Self::upgradeRun)
    }
    fn shared(&self) -> Result<Vec<PathBuf>, TurnError> {
        let conf = self.settings().map_err(turnError)?;
        Ok(conf["mobileLink"]["directories"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(|v| canonicalDirectory(Path::new(v)).ok())
            .collect())
    }
    pub(crate) fn resolveWorkspace(
        &self,
        context: &RequestContext,
        path: &str,
    ) -> Result<PathBuf, TurnError> {
        let cleaned = coda_core::path::normalizeDirectoryInput(path);
        let dir = canonicalDirectory(Path::new(&cleaned))?;
        if context.localOwner && !matches!(context.source, RequestSource::Paired(_)) {
            return Ok(dir);
        }
        let permitted = coda_core::path::canonicalizePath(&self.bots)
            .ok()
            .is_some_and(|p| coda_core::path::isSameOrWithinPath(&p, &dir))
            || match &context.source {
                RequestSource::Paired(_) | RequestSource::Relay(_) => self
                    .shared()?
                    .iter()
                    .any(|p| coda_core::path::isSameOrWithinPath(p, &dir)),
                RequestSource::Local => {
                    coda_core::path::canonicalizePath(&self.data.join("workspaces"))
                        .ok()
                        .is_some_and(|p| coda_core::path::isSameOrWithinPath(&p, &dir))
                }
            };
        permitted
            .then_some(dir)
            .ok_or_else(|| TurnError::forbidden("只能访问已授权的工作目录"))
    }
    fn client<'a>(&'a self, context: &'a RequestContext) -> &'a str {
        context
            .lease
            .as_deref()
            .filter(|v| !v.is_empty())
            .unwrap_or(&self.sessionClient)
    }
    fn isBotHome(&self, dir: &Path) -> bool {
        coda_core::path::canonicalizePath(&self.bots)
            .ok()
            .zip(coda_core::path::canonicalizePath(dir).ok())
            .is_some_and(|(home, target)| {
                coda_core::path::isSameOrWithinPath(&home, &target)
                    && coda_core::path::isSameOrWithinPath(&target, &home)
            })
    }
    /// `~/.coda` 由本进程各 Coda 会话、后台任务与附件上传共用，固定使用宿主级 `sessionClient`；
    /// Work 工程仍使用页面传入的 `x-coda-lease`（`clientId()`）与单端占用保持一致。
    pub(super) fn workspaceClient<'a>(
        &'a self,
        dir: &Path,
        context: &'a RequestContext,
    ) -> &'a str {
        if self.isBotHome(dir) {
            &self.sessionClient
        } else {
            self.client(context)
        }
    }
    pub fn botRegistry(&self) -> &Arc<crate::routes::bot::BotRegistryStore> {
        &self.botRegistry
    }
    #[cfg_attr(not(feature = "news"), allow(dead_code))]
    pub(crate) fn interactions(&self) -> &Arc<Interactions> {
        &self.interactions
    }
    #[cfg_attr(not(feature = "news"), allow(dead_code))]
    pub(crate) fn isBotHomeDir(&self, dir: &Path) -> bool {
        self.isBotHome(dir)
    }
    #[cfg_attr(not(feature = "news"), allow(dead_code))]
    pub(crate) fn activeRunsSnapshot(&self) -> Vec<ActiveRunSnapshot> {
        let runs = self.runs.lock();
        let mut out = Vec::new();
        for ((workspace, file), weak) in runs.iter() {
            if let Some(exec) = Self::upgradeRun(weak)
                && !exec.childFile.load(std::sync::atomic::Ordering::Acquire)
            {
                out.push(ActiveRunSnapshot {
                    workspace: workspace.clone(),
                    file: file.clone(),
                    startedAtMs: exec.startedAtMs,
                    isBot: exec.isBot.load(std::sync::atomic::Ordering::Acquire),
                });
            }
        }
        out
    }
    pub(crate) fn internalClient(&self) -> &str {
        &self.sessionClient
    }
    pub(crate) fn isSessionActive(&self, home: &Path, file: &str) -> bool {
        self.active(home, file).is_some()
            || self.activity.isActive(file)
            || self
                .existingGroupRooms()
                .is_some_and(|hub| hub.isGroupActive(file) || hub.isMemberActiveAnywhere(file))
    }
    #[cfg_attr(not(feature = "bot"), allow(dead_code))]
    pub(crate) fn hasAnyActiveRuns(&self) -> bool {
        self.runs
            .lock()
            .values()
            .any(|weak| weak.upgrade().is_some())
    }

    pub(crate) fn hasActiveBotThreads(&self, home: &Path, file: &str) -> bool {
        if self.activity.isActive(file)
            || self
                .existingGroupRooms()
                .is_some_and(|hub| hub.isGroupActive(file) || hub.isMemberActiveAnywhere(file))
        {
            return true;
        }
        let stem = file.strip_suffix(".jsonl").unwrap_or(file);
        let qqPrefix = format!("qq/{stem}/");
        let deviceThread = format!("devices/{file}");
        let runs = self.runs.lock();
        runs.iter().any(|((ws, key), weak)| {
            ws == home
                && weak.upgrade().is_some()
                && (key == file || key == &deviceThread || key.starts_with(&qqPrefix))
        })
    }
    #[cfg_attr(not(feature = "bot"), allow(dead_code))]
    pub(crate) fn readSessionLastModelSync(
        &self,
        home: &Path,
        file: &str,
    ) -> Option<(Option<String>, Option<String>)> {
        if let Some(exec) = self.active(home, file)
            && let Ok(Some((work, leaf, _))) = exec.activeSnapshot()
        {
            let targetLeaf = leaf.as_deref().or_else(|| work.lastLeaf());
            if let Ok(sel) = work.lastSelection(targetLeaf) {
                return Some(sel);
            }
        }
        let dir = self.openSessionsDirectorySync(home).ok()?;
        let view = dir.read(file).ok()?;
        view.work.lastSelection(view.work.lastLeaf()).ok()
    }
    pub(crate) fn openSessionsDirectorySync(
        &self,
        home: &Path,
    ) -> Result<HistoryDirectory, TurnError> {
        let client = &self.sessionClient;
        Leases::open(home, client)
            .and_then(|l| l.claim())
            .map_err(turnError)?;
        HistoryDirectory::open(
            home.to_str()
                .ok_or_else(|| TurnError::bad("工作目录无效"))?,
            ".agent/sessions",
            client,
        )
        .map_err(turnError)
    }
    pub(crate) fn createBotSessionSync(
        &self,
        home: &Path,
        name: &str,
        model: Option<(&str, Option<&str>)>,
    ) -> Result<String, TurnError> {
        let dir = self.openSessionsDirectorySync(home)?;
        let mut history = match model {
            Some((modelId, thinking)) => dir.createWork(None, Some(modelId), thinking),
            None => dir.createWork(None, None, None),
        }
        .map_err(turnError)?;
        history.rename(name).map_err(turnError)?;
        history
            .file()
            .map(str::to_owned)
            .ok_or_else(|| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, "创建会话失败"))
    }
    pub(crate) fn renameBotSessionSync(
        &self,
        home: &Path,
        file: &str,
        name: &str,
    ) -> Result<String, TurnError> {
        if let Some(active) = self.active(home, file)
            && let Some(writer) = active.writer()
        {
            writer
                .append(json!({"type":"session_info","name":name}))
                .map_err(turnError)?;
            if let Some(hub) = self.existingGroupRooms() {
                hub.notifyRosterOrConfigChanged(file);
            }
            return Ok(name.to_owned());
        }
        if let Some(hub) = self.existingGroupRooms() {
            hub.releaseWriterForMutation(file)?;
        }
        let dir = self.openSessionsDirectorySync(home)?;
        let mut history = dir
            .take(file, crate::history::Selection::Last)
            .map_err(turnError)?;
        history.rename(name).map_err(turnError)?;
        if let Some(hub) = self.existingGroupRooms() {
            hub.notifyRosterOrConfigChanged(file);
        }
        Ok(name.to_owned())
    }
    pub(crate) fn ensureRestrictedThreadSync(
        &self,
        home: &Path,
        file: &str,
    ) -> Result<String, TurnError> {
        let relative = format!("devices/{file}");
        let full = home.join(".agent").join("sessions").join(&relative);
        if !full.is_file() {
            let client = &self.sessionClient;
            Leases::open(home, client)
                .and_then(|l| l.claim())
                .map_err(turnError)?;
            let dir = HistoryDirectory::open(
                home.to_str()
                    .ok_or_else(|| TurnError::bad("工作目录无效"))?,
                ".agent/sessions/devices",
                client,
            )
            .map_err(turnError)?;
            let rows = [
                json!({"type":"custom","customType":"codaRestrictedThread","data":{"bot":file}}),
                json!({"type":"session_info","name":"受限设备对话"}),
            ];
            match dir.create(file, None, &rows) {
                Ok(_) => {}
                Err(KernelError("EEXIST")) => {}
                Err(e) => return Err(turnError(e)),
            }
        }
        Ok(relative)
    }
    pub(crate) fn readBotSummarySync(
        &self,
        home: &Path,
        file: &str,
        registry: Option<&crate::routes::bot::BotRegistry>,
    ) -> Result<Option<Value>, TurnError> {
        reads::readBotSummary(self, home, file, registry)
    }
    pub(crate) fn listBotSummariesSync(
        &self,
        home: &Path,
        paired: bool,
    ) -> Result<Vec<Value>, TurnError> {
        reads::listBotSummaries(self, home, paired)
    }
    fn history(
        &self,
        dir: &Path,
        sessionDir: &str,
        context: &RequestContext,
    ) -> Result<HistoryDirectory, TurnError> {
        let client = self.workspaceClient(dir, context);
        // 先拒绝已经被另一页面接管的旧 client，再取得当前租约；不调用强制接管。
        Leases::assertWrite(dir, Some(client)).map_err(turnError)?;
        Leases::open(dir, client)
            .and_then(|l| l.claim())
            .map_err(turnError)?;
        HistoryDirectory::open(
            dir.to_str().ok_or_else(|| TurnError::bad("工作目录无效"))?,
            sessionDir,
            client,
        )
        .map_err(turnError)
    }
}

#[async_trait]
impl TurnHost for DesktopHost {
    async fn pairedRoots(&self, _: &str) -> Result<PairedRoots, TurnError> {
        Ok(PairedRoots {
            botHome: canonicalDirectory(&self.bots)?,
            shared: self.shared()?,
        })
    }
    fn resolveWorkDirectory(
        &self,
        context: &RequestContext,
        directory: &str,
    ) -> Result<PathBuf, TurnError> {
        self.resolveWorkspace(context, directory)
    }
    async fn preflight(
        &self,
        request: &TurnRequest,
        _: &TurnSignals,
    ) -> Result<PreparedTurn, TurnError> {
        let workspace = match request.entry {
            Entry::Bot => canonicalDirectory(&self.bots)?,
            Entry::Work => self.resolveWorkspace(
                &request.context,
                request.input.directory.as_deref().unwrap_or_default(),
            )?,
        };
        if request.input.resendFrom.is_some() && request.input.sessionFile.is_none() {
            return Err(TurnError::bad("重发需要指定原对话"));
        }
        inputs::validate(&request.input)?;
        let file = request
            .botThread
            .clone()
            .or_else(|| request.input.sessionFile.clone())
            .unwrap_or_else(|| format!("{}.jsonl", Uuid::new_v4()));
        // 群聊文件禁止经 POST /api/agent 或旧 POST /api/bot 发起回合（botGroupChatDesign §4.8.2）。
        if self.isGroupBotFile(&file) {
            return Err(TurnError::bad("群聊请通过 /api/bot/group/send 发送消息"));
        }
        Leases::assertWrite(
            &workspace,
            Some(self.workspaceClient(&workspace, &request.context)),
        )
        .map_err(turnError)?;
        if let Some(goalInput) = &request.input.goal {
            self.preflightGoal(request, &workspace, &file, goalInput)?;
        }
        let execution = Execution::new(self.clone(), workspace.clone(), file.clone());
        execution.setRelay(request.background.is_some());
        Ok(PreparedTurn {
            workspace,
            file,
            execution,
        })
    }
}
