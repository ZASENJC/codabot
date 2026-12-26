//! N4-A：账号、供应商、接力控制与工作区占用的原生入口。
//!
//! 公开入口先由 `coda_core::gateway::validateRequest` 完成 Host/Origin/Referer 核验与内部头清理，
//! 并按 `ExecutionDevice::executesLocally` 确认请求留在本机；本模块只处理已确定在本机执行的请求。
//! 来源只取已认证入口给出的 `RequestSource`，请求头不能声明主人、本机或接力身份。
//! 后续批次新增原生路由时：加一行路由表、复用 `guard` 与 `workspace`，不另写守卫。
#![allow(non_snake_case, non_upper_case_globals)]
mod account;
pub mod ai;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod audio;
mod avatar;
pub mod bot;
mod compat;
mod connection;
mod desktop;
mod diagnostics;
#[cfg(feature = "docsSession")]
mod docs;
mod fetchModels;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod ffmpeg;
pub(crate) mod files;
mod guard;
mod lease;
pub mod mobileLink;
pub(crate) mod music;
pub(crate) mod ocr;
mod operations;
mod providers;
mod relay;
mod shell;
#[cfg(any(feature = "harness", feature = "work"))]
mod toolkits;
mod update;
pub(crate) mod usage;
#[cfg(any(target_os = "linux", target_os = "macos", windows, feature = "harness"))]
mod verifiedDownload;
#[cfg(feature = "harness")]
mod harnessGit;
#[cfg(any(feature = "work", feature = "harness", feature = "science"))]
pub(crate) mod workbench;
#[cfg(feature = "work")]
mod workspaceCollab;
#[cfg(feature = "harness")]
mod harnessAcp;
#[cfg(feature = "harness")]
mod harnessKernels;
#[cfg(feature = "harness")]
mod harnessRelay;
#[cfg(feature = "harness")]
mod harnessRemote;
#[cfg(feature = "science")]
mod science;
#[cfg(feature = "news")]
mod news;
#[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
mod deviceScreen;
#[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]
mod remoteDesktop;
mod settings;
mod workspace;
mod skills;
pub mod teams;
pub mod mcp;
mod browser;
pub mod plugins;
mod agent;

use crate::{
    desktop::{DesktopHost, Language},
    dispatch::{LocaleService, NativeDispatch, RequestSource},
    mcpClient::McpClients,
    mcpServer::{McpReconciler, access::Access},
    media::MediaTaskEngine,
    memory::MemoryStore,
    model::ModelAuthority,
    registry::control::PageControl,
    turn::TurnError,
};
use axum::{
    Json,
    body::{Body, to_bytes},
    extract::Request,
    http::{HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use coda_core::{
    desktopAccount::DesktopAccountAuthority,
    gateway::{NativeRoutes, PageOrigin},
    offlineProviders::OfflineProviderStore,
};
pub use bot::{BotRegistryStore, BotScheduler};
pub use connection::{RemoteClient, RemoteClientConfig};
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub use ffmpeg::resolveFfmpegPrograms;
pub use desktop::{ProtocolRequest, parseProtocolUrl};
pub use guard::{devicePolicy, normalizedPath};
pub use mobileLink::{NativeLink, NativeLinkConfig};
pub use plugins::PluginAdminConfig;
pub use relay::BackendError;
pub use settings::{SettingsStore, StoreError};
use serde_json::{Map, Value, json};
pub use shell::{
    AutoStartStatus, LocalUpdateInfo, ModuleWindowInfo, ModuleWindowOpen, MusicPulseFrame, Shell,
    UpdateFault, UpdateProgressEvent, UpdateTarget, WindowBounds, WorkbenchSource,
    isModuleWindowId, moduleWindowIds,
};
use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc};
pub use workspace::resolveWorkspace;

const maxJsonBytes: usize = 100 * 1024 * 1024;

/// 通用路由输出：`Data` 套统一响应壳；`Raw` 是流式内容、204 或自定义响应体。
pub(crate) enum Out {
    Data(Value),
    Raw(Response),
}

/// 已认证入口给出的来源，加上页面头核验结果。
#[derive(Clone)]
pub struct Caller {
    pub source: RequestSource,
    pub localOwner: bool,
    pub localClient: bool,
    pub appPage: bool,
    pub workspacePage: bool,
    pub desktop: bool,
    pub agentOperation: bool,
    pub language: String,
}

impl Caller {
    /// 仅本机客户端主人请求允许触发本机离线自定义供应商；接力与配对设备一律禁用。
    pub(crate) fn allowLocalCustom(&self) -> bool {
        matches!(self.source, RequestSource::Local) && self.localClient && self.localOwner
    }
}

pub(crate) struct Shared<'a> {
    pub context: &'a Caller,
}

/// 校验失败或业务失败；校验失败带逐字段说明（HTTP 400，`data` 为说明列表或 Zod 问题对象列表）。
pub(crate) struct Fail {
    error: TurnError,
    data: Option<Box<Value>>,
}
impl Fail {
    pub(crate) fn turnError(&self) -> &TurnError {
        &self.error
    }
}
impl From<TurnError> for Fail {
    fn from(error: TurnError) -> Self {
        Self { error, data: None }
    }
}

pub(crate) type Reply = Result<(Value, &'static str), Fail>;

pub(crate) fn invalidField(field: &str) -> Fail {
    Fail {
        error: TurnError::bad("参数错误"),
        data: Some(Box::new(json!([format!("字段 {field} 参数无效")]))),
    }
}
pub(crate) fn unavailable() -> Fail {
    TurnError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "服务暂时不可用，请稍后再试",
    )
    .into()
}
pub(crate) fn strictObject(map: &Map<String, Value>, allowed: &[&str]) -> Result<(), Fail> {
    match map.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(key) => Err(invalidField(key)),
        None => Ok(()),
    }
}
fn bounded<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
    trim: bool,
) -> Result<&'a str, Fail> {
    let Some(Value::String(raw)) = map.get(key) else {
        return Err(invalidField(key));
    };
    let text = if trim { raw.trim() } else { raw.as_str() };
    let units = text.encode_utf16().count();
    (min..=max)
        .contains(&units)
        .then_some(text)
        .ok_or_else(|| invalidField(key))
}
pub(crate) fn text<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
) -> Result<&'a str, Fail> {
    bounded(map, key, min, max, false)
}
pub(crate) fn trimmed<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
) -> Result<&'a str, Fail> {
    bounded(map, key, min, max, true)
}

/// N4-G3 团队与技能路由运行配置（由桌面外壳缺省注入）。
pub struct TeamsConfig {
    pub bundleTools: Option<PathBuf>,
    pub protectedRoots: Vec<PathBuf>,
    pub vaultProfile: String,
}

/// 是否有内核任务正在改动用户的程序或插件：此时退出要等它做完，否则会留下残缺的程序。
pub fn kernelJobCritical() -> bool {
    #[cfg(feature = "harness")]
    {
        harnessKernels::critical()
    }
    #[cfg(not(feature = "harness"))]
    {
        false
    }
}

/// 路由共用的宿主服务，由组合根在启动时装配一次。
pub struct Control {
    data: PathBuf,
    bots: PathBuf,
    account: Option<Arc<DesktopAccountAuthority>>,
    providers: Arc<OfflineProviderStore>,
    model: Option<ModelAuthority>,
    media: Arc<MediaTaskEngine>,
    shell: Arc<dyn Shell>,
    settings: Arc<SettingsStore>,
    memory: Arc<MemoryStore>,
    mcpServer: Option<McpReconciler>,
    mcpClients: Option<Arc<McpClients>>,
    mobileLink: Option<Arc<mobileLink::NativeLink>>,
    remoteClient: std::sync::OnceLock<Arc<connection::RemoteClient>>,
    #[cfg(feature = "work")]
    a2aServer: Arc<teams::A2aServer>,
    avatarQueue: tokio::sync::Mutex<()>,
    pub(super) startupLock: tokio::sync::Mutex<()>,
    lyrics: std::sync::OnceLock<PathBuf>,
    systemOcrBin: std::sync::OnceLock<PathBuf>,
    netease: music::NeteaseCache,
    saveDialog: Arc<desktop::SaveDialog>,
    update: Arc<update::UpdateManager>,
    #[cfg(feature = "work")]
    workbench: Arc<workbench::ModuleBundleManager>,
    #[cfg(feature = "harness")]
    harness: Arc<workbench::ModuleBundleManager>,
    /// 远程 VPS 中枢：首次使用时创建（钥匙串 profile 由启动期注入），应用退出时由 `shutdownHarness` 关闭。
    #[cfg(feature = "harness")]
    harnessRemote: std::sync::OnceLock<Arc<coda_harness::remote::RemoteHub>>,
    #[cfg(feature = "harness")]
    kernels: harnessAcp::Kernels,
    #[cfg(feature = "harness")]
    kernelManager: Arc<harnessKernels::Manager>,
    #[cfg(feature = "harness")]
    harnessRelay: harnessRelay::Manager,
    #[cfg(feature = "harness")]
    botRelay: harnessRelay::Manager,
    #[cfg(any(feature = "harness", feature = "work"))]
    toolkits: toolkits::Toolkits,
    #[cfg(feature = "science")]
    science: Arc<workbench::ModuleBundleManager>,
    #[cfg(feature = "science")]
    scienceRuns: Arc<crate::science::ScienceRunRegistry>,
    #[cfg(feature = "science")]
    botPolicy: parking_lot::Mutex<Option<Arc<crate::policy::BotPolicy>>>,
    #[cfg(feature = "news")]
    newsDb: tokio::sync::OnceCell<Arc<coda_news::NewsDb>>,
    #[cfg(feature = "news")]
    newsOutbound: std::sync::OnceLock<Arc<coda_news::NewsOutbound>>,
    #[cfg(feature = "news")]
    newsRefreshGate: tokio::sync::Mutex<Option<std::time::Instant>>,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    ffmpeg: Arc<ffmpeg::FfmpegManager>,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    audio: Arc<audio::AudioManager>,
    teamsConfig: std::sync::OnceLock<TeamsConfig>,
    desktopHost: Arc<DesktopHost>,
    botRegistry: Arc<BotRegistryStore>,
    #[cfg_attr(not(feature = "bot"), allow(dead_code))]
    nativeBot: bool,
    pageControl: std::sync::OnceLock<Arc<PageControl>>,
    mcpAccess: std::sync::OnceLock<Arc<Access>>,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    browser: std::sync::OnceLock<Arc<crate::executors::browser::NativeBrowserBridge>>,
    pluginAdmin: std::sync::OnceLock<PluginAdminConfig>,
    convertingHistories: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(feature = "bot")]
    backgroundPlugins: std::sync::OnceLock<Arc<crate::plugins::BackgroundPlugins>>,
    /// 设备屏幕：桌面启动时创建，退出时由 `shutdownDeviceScreen` 关闭。
    #[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
    deviceScreen: std::sync::OnceLock<Arc<crate::deviceScreen::Manager>>,
    /// 宿主机桌面远程控制中枢：首次使用时创建，应用退出时由 `shutdownRemoteDesktop` 关闭。
    #[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]
    remoteDesktop: std::sync::OnceLock<Arc<remoteDesktop::Hub>>,
    /// 通用文档引擎会话管理器：首次打开 `/api/docs/*` 时创建，应用退出时由 `shutdownDocs` 关闭。
    #[cfg(feature = "docsSession")]
    docs: std::sync::OnceLock<Arc<coda_docs::session::DocSessionManager>>,
    turns: std::sync::OnceLock<crate::turn::Turns>,
}
impl Control {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        data: PathBuf,
        bots: PathBuf,
        account: Option<Arc<DesktopAccountAuthority>>,
        providers: Arc<OfflineProviderStore>,
        model: Option<ModelAuthority>,
        media: Arc<MediaTaskEngine>,
        shell: Arc<dyn Shell>,
        settings: Arc<SettingsStore>,
        memory: Arc<MemoryStore>,
        mcpServer: Option<McpReconciler>,
        mcpClients: Option<Arc<McpClients>>,
        mobileLink: Option<Arc<mobileLink::NativeLink>>,
        desktopHost: Arc<DesktopHost>,
        nativeBot: bool,
    ) -> Arc<Self> {
        #[cfg(any(feature = "work", feature = "harness", feature = "science"))]
        workbench::activateStagedBundles(&data, shell.as_ref());
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        let ffmpeg = ffmpeg::FfmpegManager::new(data.clone(), settings.clone());
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        let audio = audio::AudioManager::new(data.clone(), settings.clone(), ffmpeg.clone(), None);
        let botRegistry = desktopHost.botRegistry().clone();
        #[cfg(any(feature = "harness", feature = "work"))]
        let toolkits = toolkits::Toolkits::new(data.clone(), &desktopHost);
        Arc::new(Self {
            data,
            bots,
            account,
            providers,
            model,
            media,
            shell,
            settings,
            memory,
            mcpServer,
            mcpClients,
            mobileLink,
            remoteClient: std::sync::OnceLock::new(),
            #[cfg(feature = "work")]
            a2aServer: Arc::new(teams::A2aServer::default()),
            avatarQueue: Default::default(),
            startupLock: tokio::sync::Mutex::new(()),
            lyrics: std::sync::OnceLock::new(),
            systemOcrBin: std::sync::OnceLock::new(),
            netease: music::NeteaseCache::default(),
            saveDialog: Default::default(),
            update: Default::default(),
            #[cfg(feature = "work")]
            workbench: Default::default(),
            #[cfg(feature = "harness")]
            harness: Default::default(),
            #[cfg(feature = "harness")]
            harnessRemote: std::sync::OnceLock::new(),
            #[cfg(feature = "harness")]
            kernels: harnessAcp::Kernels::default(),
            #[cfg(feature = "harness")]
            kernelManager: Arc::default(),
            #[cfg(feature = "harness")]
            harnessRelay: harnessRelay::Manager::default(),
            #[cfg(feature = "harness")]
            botRelay: harnessRelay::Manager::default(),
            #[cfg(any(feature = "harness", feature = "work"))]
            toolkits,
            #[cfg(feature = "science")]
            science: Default::default(),
            #[cfg(feature = "science")]
            scienceRuns: Arc::new(crate::science::ScienceRunRegistry::default()),
            #[cfg(feature = "science")]
            botPolicy: parking_lot::Mutex::new(None),
            #[cfg(feature = "news")]
            newsDb: tokio::sync::OnceCell::new(),
            #[cfg(feature = "news")]
            newsOutbound: std::sync::OnceLock::new(),
            #[cfg(feature = "news")]
            newsRefreshGate: tokio::sync::Mutex::new(None),
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            ffmpeg,
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            audio,
            teamsConfig: std::sync::OnceLock::new(),
            desktopHost,
            botRegistry,
            nativeBot,
            pageControl: std::sync::OnceLock::new(),
            mcpAccess: std::sync::OnceLock::new(),
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            browser: std::sync::OnceLock::new(),
            pluginAdmin: std::sync::OnceLock::new(),
            convertingHistories: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(feature = "bot")]
            backgroundPlugins: std::sync::OnceLock::new(),
            #[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
            deviceScreen: std::sync::OnceLock::new(),
            #[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]
            remoteDesktop: std::sync::OnceLock::new(),
            #[cfg(feature = "docsSession")]
            docs: std::sync::OnceLock::new(),
            turns: std::sync::OnceLock::new(),
        })
    }

    pub fn setTurns(&self, turns: crate::turn::Turns) {
        let _ = self.turns.set(turns);
    }

    pub(crate) fn turns(&self) -> Option<&crate::turn::Turns> {
        self.turns.get()
    }

    /// 优雅关闭全部原生文档会话子进程并清理临时快照目录。
    pub async fn shutdownDocs(&self) {
        #[cfg(feature = "docsSession")]
        if let Some(manager) = self.docs.get() {
            manager.shutdown().await;
        }
    }

    #[cfg(feature = "docsSession")]
    pub fn docsManager(&self) -> Arc<coda_docs::session::DocSessionManager> {
        self.docs
            .get_or_init(|| coda_docs::session::DocSessionManager::new(self.data.clone()))
            .clone()
    }

    /// 停服时取消全部入站 `/a2a` 团队任务并清空内存任务表。
    pub fn shutdownA2a(&self) {
        #[cfg(feature = "work")]
        self.a2aServer.shutdown();
    }

    pub async fn shutdownMedia(&self) {
        self.media.shutdown().await
    }

    /// 优雅关闭远程 VPS 终端/连接与外部 ACP 子进程；未启用 Harness 或中枢尚未创建时无事可做。
    pub async fn shutdownHarness(&self) {
        #[cfg(feature = "harness")]
        { self.harnessRelay.reset(); self.botRelay.reset(); }
        // 等最后一次端口发布完成，再删除工具包运行文件。
        if let Some(client) = self.remoteClient.get() {
            client.clearGatewayListeners();
        }
        #[cfg(feature = "harness")]
        if let Some(hub) = self.harnessRemote.get() {
            hub.shutdown().await;
        }
        #[cfg(feature = "harness")]
        {
            self.kernelManager.shutdown().await;
            self.kernels.shutdown().await;
        }
        #[cfg(any(feature = "harness", feature = "work"))]
        self.toolkits.shutdown();
    }

    /// 取得设备屏幕管理器，首次调用时读取设置，已启用则启动工作进程。
    #[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
    pub fn deviceScreen(&self) -> &Arc<crate::deviceScreen::Manager> {
        self.deviceScreen.get_or_init(|| {
            crate::deviceScreen::Manager::new(self.data.join("deviceScreen"), self.shell.clone())
        })
    }

    /// 撤掉虚拟屏、还原窗口并结束工作进程。
    pub async fn shutdownDeviceScreen(&self) {
        #[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
        if let Some(manager) = self.deviceScreen.get().cloned() {
            let _ = tokio::task::spawn_blocking(move || manager.shutdown()).await;
        }
    }

    /// 优雅关闭远程桌面活跃会话与媒体工作进程；未启用远控或中枢尚未创建时无事可做。
    pub async fn shutdownRemoteDesktop(&self) {
        #[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]
        if let Some(hub) = self.remoteDesktop.get() {
            hub.shutdown().await;
        }
    }

    #[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]
    #[allow(dead_code)]
    pub(crate) fn remoteDesktopHub(&self) -> Arc<remoteDesktop::Hub> {
        self.remoteDesktop
            .get_or_init(|| {
                let shell = self.shell.clone();
                remoteDesktop::Hub::new(
                    self.data.clone(),
                    self.vaultProfile().to_owned(),
                    mobileLink::identity::getUniqueDeviceId,
                    move || shell.activateWindow(),
                )
            })
            .clone()
    }

    /// 信任门取中枢：已创建则直接用；未创建时仅当模块启用且磁盘上有同步绑定才创建（让持久化的待审项恢复），否则为 `None`。
    #[cfg(feature = "harness")]
    pub(crate) fn harnessHubForGate(&self) -> Option<Arc<coda_harness::remote::RemoteHub>> {
        if let Some(hub) = self.harnessRemote.get() {
            return Some(hub.clone());
        }
        let hasBindings = self.data.join("harness/syncBindings/index.json").is_file();
        (hasBindings && crate::productState::isHarnessEnabled(&self.data)).then(|| self.harnessHub())
    }

    #[cfg(any(feature = "harness", feature = "science"))]
    fn reviewRoots(&self) -> crate::desktop::catalog::Roots {
        let config = self.teamsConfig.get();
        crate::desktop::catalog::Roots {
            data: self.data.clone(),
            bots: self.bots.clone(),
            bundle: config.and_then(|c| c.bundleTools.clone()),
            protected: config.map(|c| c.protectedRoots.clone()).unwrap_or_default(),
        }
    }

    #[cfg(feature = "harness")]
    pub(crate) fn harnessHub(&self) -> Arc<coda_harness::remote::RemoteHub> {
        self.harnessRemote
            .get_or_init(|| {
                let hub = coda_harness::remote::RemoteHub::new(
                    self.data.join("harness"),
                    Arc::new(harnessRemote::VaultSecrets::new(self.vaultProfile())),
                );
                hub.useMachineId(&mobileLink::identity::getUniqueDeviceId(&self.data));
                hub.setLinkHost(Arc::new(harnessRemote::RuntimeLinkHost::new(
                    self.reviewRoots(),
                    self.model.clone(),
                )));
                hub
            })
            .clone()
    }

    /// 注入桌面作为客户端连接另一台电脑的原生运行时。
    pub fn setRemoteClient(&self, client: Arc<connection::RemoteClient>) {
        // Control 已持有客户端。客户端的回调只能借用当前实例的服务。
        #[cfg(feature = "work")]
        {
            let server = Arc::downgrade(&self.a2aServer);
            client.setA2aShutdown(Arc::new(move || {
                if let Some(server) = server.upgrade() {
                    server.shutdown();
                }
            }));
        }
        #[cfg(any(feature = "harness", feature = "work"))]
        self.toolkits.listen(&client);
        let _ = self.remoteClient.set(client);
    }

    pub fn remoteClient(&self) -> Option<&Arc<connection::RemoteClient>> {
        self.remoteClient.get()
    }

    pub fn setSystemOcrBin(&self, path: PathBuf) {
        let _ = self.systemOcrBin.set(path);
    }

    pub fn systemOcrBin(&self) -> Option<&std::path::Path> {
        self.systemOcrBin.get().map(PathBuf::as_path)
    }

    #[cfg(feature = "science")]
    pub(crate) fn scienceOutbound(
        &self,
    ) -> Result<Arc<coda_science::outbound::ScienceOutbound>, Fail> {
        // 科研页面、回合工具与 MCP 共用当前宿主的惰性出站客户端。
        self.desktopHost.scienceOutbound().map_err(|_| unavailable())
    }

    #[cfg(feature = "news")]
    pub(crate) async fn newsDb(&self) -> Result<Arc<coda_news::NewsDb>, Fail> {
        self.newsDb
            .get_or_try_init(|| async {
                let data = self.data.clone();
                let db = tokio::task::spawn_blocking(move || coda_news::NewsDb::open(&data))
                    .await
                    .map_err(|_| unavailable())?
                    .map_err(|err| Fail {
                        error: TurnError {
                            status: StatusCode::from_u16(err.status)
                                .unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
                            message: err.message,
                            code: Some(err.code.to_owned()),
                        },
                        data: None,
                    })?;
                Ok::<_, Fail>(Arc::new(db))
            })
            .await
            .cloned()
    }

    #[cfg(feature = "news")]
    pub(crate) fn newsOutbound(&self) -> Result<Arc<coda_news::NewsOutbound>, Fail> {
        if let Some(existing) = self.newsOutbound.get() {
            return Ok(existing.clone());
        }
        let created = Arc::new(coda_news::NewsOutbound::new().map_err(|_| unavailable())?);
        let _ = self.newsOutbound.set(created.clone());
        Ok(self.newsOutbound.get().cloned().unwrap_or(created))
    }

    #[cfg(feature = "science")]
    pub(crate) fn botPolicy(&self) -> Result<Arc<crate::policy::BotPolicy>, Fail> {
        let mut slot = self.botPolicy.lock();
        if let Some(existing) = slot.as_ref() {
            return Ok(existing.clone());
        }
        let started = Arc::new(crate::policy::BotPolicy::start().map_err(|_| unavailable())?);
        *slot = Some(started.clone());
        Ok(started)
    }

    fn clientCapabilities(&self) -> Result<Value, Fail> {
        use crate::profile::{Workbench, ScienceState};
        use coda_contracts::{ClientCapabilities, ClientModule};
        let work = self.desktopHost.workbench().map_err(|_| unavailable())?;
        let science = self.scienceState();
        #[cfg(feature = "harness")]
        let harness = workbench::harnessInstalled(self);
        #[cfg(not(feature = "harness"))]
        let harness = false;
        let current = self.settings.read().map_err(|_| unavailable())?;
        let enabled = |name: &str| current.get("settings").and_then(|s| s.get(name))
            .and_then(|s| s.get("enabled")).and_then(Value::as_bool).unwrap_or(true);
        Ok(json!(ClientCapabilities {
            modules: coda_contracts::clientRoutes::products.iter().map(|&(id, setting)| {
                let (installed, active) = match id {
                    "bot" => (cfg!(feature = "bot"), true),
                    "work" => (work != Workbench::Missing, work == Workbench::Enabled),
                    "harness" => (harness, enabled(setting)),
                    "science" => (science != ScienceState::Missing, science == ScienceState::Enabled),
                    "news" => (cfg!(feature = "news") && !self.desktopHost.isMobile(), enabled(setting)),
                    _ => (false, false),
                };
                ClientModule {id:id.to_owned(), installed, enabled:installed && active}
            }).collect(),
            native_relay: cfg!(feature = "harness") && self.mobileLink.is_some(),
            harness_relay: (cfg!(feature = "harness") && self.mobileLink.is_some()).then_some(2),
        }))
    }

    pub fn scienceState(&self) -> crate::profile::ScienceState {
        #[cfg(feature = "science")]
        {
            workbench::resolveScienceState(self)
        }
        #[cfg(not(feature = "science"))]
        {
            crate::profile::ScienceState::Missing
        }
    }

    /// 注入团队、A2A 与技能原生路由运行配置（开关门控、内置资源路径与安全存储 profile）。
    pub fn setTeamsConfig(&self, config: TeamsConfig) {
        let _ = self.teamsConfig.set(config);
    }

    pub(crate) fn settings(&self) -> &Arc<SettingsStore> {
        &self.settings
    }

    #[allow(dead_code)]
    pub(crate) fn botHost(&self) -> Arc<DesktopHost> { self.desktopHost.clone() }

    pub(crate) fn dataDir(&self) -> &std::path::Path {
        &self.data
    }

    #[allow(dead_code)]
    pub(crate) fn botsDir(&self) -> &std::path::Path {
        &self.bots
    }

    #[allow(dead_code)]
    pub(crate) fn shellHandle(&self) -> &Arc<dyn Shell> {
        &self.shell
    }

    #[cfg_attr(not(any(feature = "work", feature = "science")), allow(dead_code))]
    pub(crate) fn bundleTools(&self) -> Option<&std::path::Path> {
        self.teamsConfig
            .get()
            .and_then(|c| c.bundleTools.as_deref())
    }

    #[cfg(feature = "work")]
    pub(crate) fn protectedRoots(&self) -> &[PathBuf] {
        self.teamsConfig
            .get()
            .map_or(&[], |c| c.protectedRoots.as_slice())
    }

    pub fn vaultProfile(&self) -> &str {
        self.teamsConfig
            .get()
            .map_or("coda", |c| c.vaultProfile.as_str())
    }

    /// 注入共享的原生浏览器执行器，供 `/api/browser/{stream,input}` 与插件 `BrowserBridge` 共用同一份会话表。
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    pub fn setBrowser(&self, browser: Arc<crate::executors::browser::NativeBrowserBridge>) {
        let _ = self.browser.set(browser);
    }

    #[cfg(all(feature = "harness", any(target_os = "linux", target_os = "macos", windows)))]
    pub(crate) fn browserBridge(&self) -> Option<Arc<crate::executors::browser::NativeBrowserBridge>> {
        self.browser.get().cloned()
    }

    /// 注入 N2-B2 后台插件实例协调器，供 N4-H1 原生 `/api/tools/action` 将 `mailbox`/`qqOfficial`/`fishPet` 直接分派到单一 Rust owner。
    #[cfg(feature = "bot")]
    pub fn setBackgroundPlugins(&self, bg: Arc<crate::plugins::BackgroundPlugins>) {
        let _ = self.backgroundPlugins.set(bg);
    }

    #[cfg(feature = "bot")]
    pub fn backgroundPlugins(&self) -> Option<&Arc<crate::plugins::BackgroundPlugins>> {
        self.backgroundPlugins.get()
    }

    /// 注入共享的原生页面控制表，并与 `McpHost` 共用同一份 `Access`（若已装配）。
    pub fn setMcpControl(&self, pageControl: Arc<PageControl>) {
        let access = self
            .mcpServer
            .as_ref()
            .and_then(McpReconciler::access)
            .unwrap_or_else(|| {
                Arc::new(Access::withPageControl(
                    self.data.clone(),
                    Some(pageControl.clone()),
                ))
            });
        #[cfg(any(feature = "harness", feature = "work"))]
        self.toolkits.register(&access);
        let _ = self.pageControl.set(pageControl);
        let _ = self.mcpAccess.set(access);
    }

    pub(crate) fn nativeMcpAdminEnabled(&self) -> bool {
        self.mcpClients.is_some()
    }

    /// 浏览器路由跟随原生 `NativeBrowserBridge`（N2-E 桌面缺省启用），
    /// 确保浏览器插件与 `/api/browser/{stream,input}` 始终共用同一个 Rust owner。
    pub(crate) fn nativeBrowserEnabled(&self) -> bool {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        {
            self.browser.get().is_some()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            true
        }
    }

    /// 配置日文歌词静态词典目录（由桌面外壳在启动时注入；未注入时回退 `CODA_LYRICS_ROOT` 环境变量）。
    pub fn setLyricsRoot(&self, root: PathBuf) {
        let _ = self.lyrics.set(root);
    }

    /// 注入 N4-H1 插件、节点与扩展管理原生路由配置；开启时要求 `PluginRuntime` 已就绪（禁止半切）。
    pub fn setPluginAdminConfig(&self, config: PluginAdminConfig) {
        let _ = self.pluginAdmin.set(config);
    }

    pub(crate) fn nativePluginAdminEnabled(&self) -> bool {
        self.pluginAdmin
            .get()
            .is_some_and(|c| c.enabled && c.runtime.is_some())
    }

    pub(crate) fn pluginRuntime(&self) -> Option<&Arc<crate::plugins::PluginRuntime>> {
        self.pluginAdmin.get().and_then(|c| c.runtime.as_ref())
    }

    pub(crate) fn pluginProductBundle(&self) -> Option<&std::path::Path> {
        self.pluginAdmin
            .get()
            .and_then(|c| c.productToolsDir.as_deref())
    }

    pub(crate) fn pluginV2BuiltinDir(&self) -> Option<&std::path::Path> {
        self.pluginAdmin
            .get()
            .and_then(|c| c.v2BuiltinDir.as_deref())
    }

    #[cfg_attr(not(feature = "work"), allow(dead_code))]
    pub(crate) fn pluginNodesBundle(&self) -> Option<&std::path::Path> {
        self.pluginAdmin.get().and_then(|c| c.nodesDir.as_deref())
    }

    #[cfg_attr(not(feature = "work"), allow(dead_code))]
    pub(crate) fn pluginExtBundle(&self) -> Option<&std::path::Path> {
        self.pluginAdmin.get().and_then(|c| c.extDir.as_deref())
    }

    pub(crate) fn lyricsRoot(&self) -> Option<PathBuf> {
        if let Some(root) = self.lyrics.get() {
            return Some(root.clone());
        }
        std::env::var("CODA_LYRICS_ROOT")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
}

#[derive(Clone, Copy)]
enum Route {
    Capabilities,
    ReleaseNotes,
    Account(account::Op),
    Weather,
    WebSearch(plugins::webSearch::Op),
    AvatarRead,
    AvatarSave,
    Provider(providers::Op),
    FetchModels,
    TestModel,
    Relay(relay::Op),
    Lease(lease::Op),
    /// N4-B：工作区、素材与工程目录。
    Files(files::Op),
    /// N4-F：音乐目录、伙伴连接、上传、网易云取词与歌词静态资源。
    Music(music::Op),
    /// N4-C：外壳交互与目录选择。
    Desktop(desktop::Op),
    /// N4-C：桌面更新。
    Update(update::Op),
    /// 诊断日志（8 条，仅本机应用页面）。
    Diagnostics(diagnostics::Op),
    /// 通用文档会话、编辑与导出。
    #[cfg(feature = "docsSession")]
    Docs(docs::Op),
    /// N4-C：Work 工作台、Harness 与 Science 模块安装与文件分发。
    #[cfg(any(feature = "work", feature = "harness", feature = "science"))]
    Workbench(workbench::Op),
    /// Coda Harness Git 状态、Diff 与分支切换路由（4 条）。
    #[cfg(feature = "harness")]
    HarnessGit(harnessGit::Op),
    /// Coda for Work 协作空间原生路由（52 条）。
    #[cfg(feature = "work")]
    WorkspaceCollab(workspaceCollab::Op),
    /// Coda for Science 科研工作区原生路由（37 条）。
    #[cfg(feature = "science")]
    Science(science::Op),
    /// Coda News 原生资讯与脉搏路由（17 条）。
    #[cfg(feature = "news")]
    News(news::Op),
    /// N4-D：设置、个性化、记忆与音频转写配置。
    Settings(settings::Op),
    /// N4-I：配对、同账号接力与设备互联配置（桌面缺省启用）。
    MobileLink(mobileLink::Op),
    /// N4-E2：FFmpeg 工具进程与下载路由（6 条）。
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    Ffmpeg(ffmpeg::Op),
    /// N4-E2：工作区音频转写能力与转写路由（2 条）。
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    Audio(audio::Op),
    /// 全局 OCR 能力探测与配置路由（2 条）。
    Ocr(ocr::Op),
    /// N4-E1：文本生成、模型目录、媒体生成与任务管理、每日用量（10 条）。
    Ai(ai::Op),
    /// N4-G3：团队与 A2A 配置路由（9 条，桌面缺省启用）。
    #[cfg(feature = "work")]
    Teams(teams::Op),
    /// N4-G3：技能目录与文件管理路由（10 条，桌面缺省启用）。
    Skills(skills::Op),
    /// N4-G2：Bot 本体管理路由（14 条，另 4 条由 N1 原生接管并共享注册表）。
    #[cfg(feature = "bot")]
    Bot(bot::Op),
    /// N4-H2：MCP 管理、状态/技能与页面控制（桌面缺省启用）。
    Mcp(mcp::Op),
    /// N4-H2 / N2-E：浏览器画面流与人工输入（桌面缺省跟随原生 `NativeBrowserBridge` 启用）。
    Browser(browser::Op),
    /// N4-H1 / N2-E：插件、节点与扩展管理路由（桌面缺省启用）。
    Plugins(plugins::Op),
    /// H1a-1：Harness 远程 VPS 主机、终端与事件流（仅 `harness` feature，仅本机桌面主人）。
    #[cfg(feature = "harness")]
    HarnessRemote(harnessRemote::Op),
    /// A1：Harness 外部 ACP 内核路由（首期官方 `agy acp`，仅 `harness` feature，仅本机桌面主人）。
    #[cfg(feature = "harness")]
    HarnessAcp(harnessAcp::Op),
    /// KM1：本机内核安装、更新与 `dsh` 插件管理（仅本机桌面主人）。
    #[cfg(feature = "harness")]
    HarnessKernels(harnessKernels::Op),
    #[cfg(feature = "harness")]
    HarnessRelay(harnessRelay::Op),
    /// N4-G1：Work 提及来源、工作区技能与旧会话批量转换（3 条，其余 13 条已由 N1 原生接管）。
    Agent(agent::Op),
    /// N5-B：本机桌面设备连接状态路由（`/api/connection/*`）。
    Connection(connection::Op),
    /// N5-B：原生入站 `/a2a/:name` 团队服务端（AgentCard + JSON-RPC 1.0）。
    #[cfg(feature = "work")]
    A2aServer,
    /// 设备屏幕路由（`/api/deviceScreen/*`，仅桌面 `deviceScreen` feature）。
    #[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
    DeviceScreen(deviceScreen::Op),
    /// 宿主机桌面远程控制路由（`/api/remoteDesktop/*`，仅桌面 `remoteDesktop` feature）。
    #[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]
    RemoteDesktop(remoteDesktop::Op),
}
impl Route {
    fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        let put = *method == Method::PUT;
        let path = path.strip_suffix('/').unwrap_or(path).to_ascii_lowercase();
        use account::Op as A;
        use settings::Op as S;
        Some(match path.as_str() {
            "/api/client/capabilities" if get => Self::Capabilities,
            "/api/client/releasenotes" if get => Self::ReleaseNotes,
            "/api/desktop/account/status" if get => Self::Account(A::Status),
            "/api/desktop/account/me" if get => Self::Account(A::Me),
            "/api/desktop/account/entitlement" if get => Self::Account(A::Entitlement),
            "/api/desktop/account/start" if post => Self::Account(A::Start),
            "/api/desktop/account/poll" if post => Self::Account(A::Poll),
            "/api/desktop/account/logout" if post => Self::Account(A::Logout),
            "/api/desktop/weather" if post => Self::Weather,
            "/api/desktop/websearch" if get => Self::WebSearch(plugins::webSearch::Op::Get),
            "/api/desktop/websearch/save" if post => Self::WebSearch(plugins::webSearch::Op::Save),
            "/api/desktop/websearch/test" if post => Self::WebSearch(plugins::webSearch::Op::Test),
            "/api/desktop/account/avatar" if get => Self::AvatarRead,
            "/api/desktop/account/avatar/save" if post => Self::AvatarSave,
            "/api/desktop/providers/list" if get => Self::Provider(providers::Op::List),
            "/api/desktop/providers/save" if post => Self::Provider(providers::Op::Save),
            "/api/desktop/providers/remove" if post => Self::Provider(providers::Op::Remove),
            "/api/desktop/providers/fetchmodels" if post => Self::FetchModels,
            "/api/desktop/providers/testmodel" if post => Self::TestModel,
            "/api/desktop/relay/config" if post => Self::Relay(relay::Op::Config),
            "/api/desktop/relay/status" if get => Self::Relay(relay::Op::Status),
            "/api/workspaces/lease/claim" if post => Self::Lease(lease::Op::Claim),
            "/api/workspaces/lease/heartbeat" if post => Self::Lease(lease::Op::Heartbeat),
            "/api/workspaces/lease/release" if post => Self::Lease(lease::Op::Release),
            "/api/settings/get" if get => Self::Settings(S::Get),
            "/api/settings/save" if put => Self::Settings(S::Save),
            "/api/settings/kernelstatus" if get => Self::Settings(S::KernelStatus),
            "/api/settings/systemprompt" if get => Self::Settings(S::SystemPrompt),
            "/api/settings/personalization/get" if get => Self::Settings(S::PersonalizationGet),
            "/api/settings/personalization/save" if put => Self::Settings(S::PersonalizationSave),
            "/api/settings/personalization/clearmemories" if post => {
                Self::Settings(S::PersonalizationClearMemories)
            }
            "/api/settings/personalization/embeddingmodels" if get => {
                Self::Settings(S::PersonalizationEmbeddingModels)
            }
            "/api/settings/memory/status" if get => Self::Settings(S::MemoryStatus),
            "/api/settings/memory/archive" if get => Self::Settings(S::MemoryArchiveGet),
            "/api/settings/memory/archive" if put => Self::Settings(S::MemoryArchiveSave),
            "/api/settings/memory/skillcopy" if post => Self::Settings(S::MemorySkillCopy),
            "/api/settings/memory/consolidate" if post => Self::Settings(S::MemoryConsolidate),
            "/api/settings/memory/entries" if get => Self::Settings(S::MemoryEntries),
            "/api/settings/memory/promote" if post => Self::Settings(S::MemoryPromote),
            "/api/settings/harnessarchived" if get => Self::Settings(S::HarnessArchivedGet),
            "/api/settings/harnessarchived" if post => Self::Settings(S::HarnessArchivedSave),
            "/api/audiotranscription/config" if post => {
                Self::Settings(S::AudioTranscriptionConfig)
            }
            other => {
                if let Some(op) = files::Op::lookup(method, other) {
                    Self::Files(op)
                } else if let Some(op) = desktop::Op::lookup(method, other) {
                    Self::Desktop(op)
                } else if let Some(op) = update::Op::lookup(method, other) {
                    Self::Update(op)
                } else if let Some(op) = mobileLink::Op::lookup(method, other) {
                    Self::MobileLink(op)
                } else if let Some(op) = ai::Op::lookup(method, other) {
                    Self::Ai(op)
                } else {
                    #[cfg(any(feature = "work", feature = "harness", feature = "science"))]
                    if let Some(op) = workbench::Op::lookup(method, other) {
                        return Some(Self::Workbench(op));
                    }
                    #[cfg(feature = "harness")]
                    if let Some(op) = harnessGit::Op::lookup(method, other) {
                        return Some(Self::HarnessGit(op));
                    }
                    #[cfg(feature = "work")]
                    if let Some(op) = workspaceCollab::Op::lookup(method, other) {
                        return Some(Self::WorkspaceCollab(op));
                    }
                    #[cfg(feature = "science")]
                    if let Some(op) = science::Op::lookup(method, other) {
                        return Some(Self::Science(op));
                    }
                    #[cfg(feature = "news")]
                    if let Some(op) = news::Op::lookup(method, other) {
                        return Some(Self::News(op));
                    }
                    #[cfg(feature = "bot")]
                    if let Some(op) = bot::Op::lookup(method, other) {
                        return Some(Self::Bot(op));
                    }
                    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
                    if let Some(op) = ffmpeg::Op::lookup(method, other) {
                        return Some(Self::Ffmpeg(op));
                    }
                    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
                    if let Some(op) = audio::Op::lookup(method, other) {
                        return Some(Self::Audio(op));
                    }
                    if let Some(op) = ocr::Op::lookup(method, other) {
                        return Some(Self::Ocr(op));
                    }
                    if let Some(op) = diagnostics::Op::lookup(method, other) {
                        return Some(Self::Diagnostics(op));
                    }
                    if let Some(op) = music::Op::lookup(method, other) {
                        return Some(Self::Music(op));
                    }
                    #[cfg(feature = "work")]
                    if let Some(op) = teams::Op::lookup(method, other) {
                        return Some(Self::Teams(op));
                    }
                    if let Some(op) = skills::Op::lookup(method, other) {
                        return Some(Self::Skills(op));
                    }
                    if let Some(op) = mcp::Op::lookup(method, other) {
                        return Some(Self::Mcp(op));
                    }
                    if let Some(op) = browser::Op::lookup(method, other) {
                        return Some(Self::Browser(op));
                    }
                    #[cfg(feature = "harness")]
                    if let Some(op) = harnessRelay::Op::lookup(method, other) {
                        return Some(Self::HarnessRelay(op));
                    }
                    #[cfg(feature = "harness")]
                    if let Some(op) = harnessRemote::Op::lookup(method, other) {
                        return Some(Self::HarnessRemote(op));
                    }
                    #[cfg(feature = "harness")]
                    if let Some(op) = harnessAcp::Op::lookup(method, other) {
                        return Some(Self::HarnessAcp(op));
                    }
                    #[cfg(feature = "harness")]
                    if let Some(op) = harnessKernels::Op::lookup(method, other) {
                        return Some(Self::HarnessKernels(op));
                    }
                    #[cfg(feature = "docsSession")]
                    if let Some(op) = docs::Op::lookup(method, other) {
                        return Some(Self::Docs(op));
                    }
                    if let Some(op) = plugins::Op::lookup(method, other) {
                        return Some(Self::Plugins(op));
                    }
                    if let Some(op) = agent::Op::lookup(method, other) {
                        return Some(Self::Agent(op));
                    }
                    if let Some(op) = connection::Op::lookup(method, other) {
                        return Some(Self::Connection(op));
                    }
                    #[cfg(feature = "work")]
                    if teams::a2aServer::matchesPath(method, other) {
                        return Some(Self::A2aServer);
                    }
                    #[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
                    if let Some(op) = deviceScreen::Op::lookup(method, other) {
                        return Some(Self::DeviceScreen(op));
                    }
                    #[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]
                    if let Some(op) = remoteDesktop::Op::lookup(method, other) {
                        return Some(Self::RemoteDesktop(op));
                    }
                    return None;
                }
            }
        })
    }
    fn isDesktop(self) -> bool {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if matches!(self, Self::Ffmpeg(_) | Self::Audio(_)) {
            return false;
        }
        #[cfg(any(feature = "work", feature = "harness", feature = "science"))]
        if matches!(self, Self::Workbench(_)) {
            return false;
        }
        #[cfg(feature = "harness")]
        if matches!(self, Self::HarnessGit(_)) {
            return false;
        }
        #[cfg(feature = "science")]
        if matches!(self, Self::Science(_)) {
            return false;
        }
        #[cfg(feature = "news")]
        if matches!(self, Self::News(_)) {
            return false;
        }
        #[cfg(feature = "work")]
        if matches!(self, Self::Teams(_) | Self::A2aServer | Self::WorkspaceCollab(_)) {
            return false;
        }
        #[cfg(feature = "bot")]
        if matches!(self, Self::Bot(_)) {
            return false;
        }
        // 远程 VPS 与外部 ACP 路由在各自处理函数里使用更严守卫，不走 `run` 的桌面分支。
        #[cfg(feature = "harness")]
        if matches!(self, Self::HarnessRemote(_) | Self::HarnessAcp(_) | Self::HarnessKernels(_) | Self::HarnessRelay(_)) {
            return false;
        }
        #[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
        if matches!(self, Self::DeviceScreen(_)) {
            return false;
        }
        #[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]
        if matches!(self, Self::RemoteDesktop(_)) {
            return false;
        }
        !matches!(
            self,
            Self::Capabilities
                | Self::ReleaseNotes
                | Self::Lease(_)
                | Self::Settings(_)
                | Self::Files(_)
                | Self::Music(_)
                | Self::Desktop(_)
                | Self::Update(_)
                | Self::MobileLink(_)
                | Self::Ai(_)
                | Self::Skills(_)
                | Self::Mcp(_)
                | Self::Browser(_)
                | Self::Plugins(_)
                | Self::Agent(_)
                | Self::Connection(_)
                | Self::Ocr(_)
        )
    }
    fn noStore(self) -> bool {
        match self {
            Self::Capabilities | Self::ReleaseNotes => true,
            Self::Files(op) => op.noStore(),
            Self::Music(op) => op.noStore(),
            Self::Desktop(op) => op.noStore(),
            Self::Update(_) => true,
            Self::Diagnostics(_) => true,
            #[cfg(feature = "docsSession")]
            Self::Docs(op) => op.noStore(),
            #[cfg(any(feature = "work", feature = "harness", feature = "science"))]
            Self::Workbench(_) => false,
            #[cfg(feature = "harness")]
            Self::HarnessGit(op) => op.noStore(),
            #[cfg(feature = "work")]
            Self::WorkspaceCollab(op) => op.noStore(),
            #[cfg(feature = "science")]
            Self::Science(op) => op.noStore(),
            #[cfg(feature = "news")]
            Self::News(op) => op.noStore(),
            Self::Settings(op) => op.noStore(),
            Self::MobileLink(op) => op.noStore(),
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            Self::Ffmpeg(op) => op.noStore(),
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            Self::Audio(op) => op.noStore(),
            Self::Ocr(op) => op.noStore(),
            Self::Ai(op) => op.noStore(),
            #[cfg(feature = "work")]
            Self::Teams(op) => op.noStore(),
            Self::Skills(op) => op.noStore(),
            #[cfg(feature = "bot")]
            Self::Bot(op) => op.noStore(),
            Self::Mcp(op) => op.noStore(),
            Self::Browser(op) => op.noStore(),
            Self::Plugins(op) => op.noStore(),
            #[cfg(feature = "harness")]
            Self::HarnessRemote(op) => op.noStore(),
            #[cfg(feature = "harness")]
            Self::HarnessAcp(op) => op.noStore(),
            #[cfg(feature = "harness")]
            Self::HarnessKernels(_) => true,
            #[cfg(feature = "harness")]
            Self::HarnessRelay(_) => true,
            Self::Agent(op) => op.noStore(),
            Self::Connection(_) => true,
            #[cfg(feature = "work")]
            Self::A2aServer => true,
            #[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
            Self::DeviceScreen(_) => true,
            #[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]
            Self::RemoteDesktop(op) => op.noStore(),
            _ => matches!(
                self,
                Self::Provider(_)
                    | Self::FetchModels
                    | Self::TestModel
                    | Self::Relay(relay::Op::Status)
            ),
        }
    }
}

/// 在已有原生路由前面接管 N4-A 的路径；其余请求原样交给内层。
pub struct ControlRoutes {
    control: Arc<Control>,
    dispatch: Arc<NativeDispatch>,
    inner: Arc<dyn NativeRoutes>,
    locale: Arc<dyn LocaleService>,
}

impl ControlRoutes {
    pub fn new(
        control: Arc<Control>,
        dispatch: Arc<NativeDispatch>,
        inner: Arc<dyn NativeRoutes>,
    ) -> Arc<Self> {
        #[cfg(feature = "harness")]
        {
            let weak = Arc::downgrade(&control);
            let _ = dispatch.handoff.set(Box::new(move |source,body,answer| {
                if let Some(control) = weak.upgrade() {
                    harnessRelay::checkDesktopInput(&control,source,body,answer)?;
                }
                Ok(())
            }));
        }
        Arc::new(Self {
            control,
            dispatch,
            inner,
            locale: Arc::new(Language),
        })
    }

    fn lookup(&self, method: &Method, path: &str) -> Option<Route> {
        let route = Route::lookup(method, path)?;
        if matches!(route, Route::MobileLink(_)) && self.control.mobileLink.is_none() {
            return None;
        }
        #[cfg(feature = "bot")]
        if matches!(route, Route::Bot(_)) && !self.control.nativeBot {
            return None;
        }
        if let Route::Mcp(op) = route {
            if !self.control.nativeMcpAdminEnabled() {
                return None;
            }
            if op.requiresPageControl() && self.control.pageControl.get().is_none() {
                return None;
            }
        }
        if matches!(route, Route::Browser(_)) && !self.control.nativeBrowserEnabled() {
            return None;
        }
        if matches!(route, Route::Plugins(_)) && !self.control.nativePluginAdminEnabled() {
            return None;
        }
        Some(route)
    }

    pub fn control(&self) -> &Arc<Control> {
        &self.control
    }

    /// 已认证的入站来源（配对设备、接力）是否命中原生路由或对话分派。
    pub fn ownsVerified(&self, method: &Method, path: &str) -> bool {
        self.lookup(method, path).is_some() || self.dispatch.owns(method, path)
    }

    /// 来源由已认证的连接适配器给出；未接管的路径交给对话分派。
    pub async fn handleVerified(
        &self,
        request: Request,
        source: RequestSource,
        appPage: bool,
    ) -> Response {
        let (method, path, started) = (
            request.method().clone(),
            request.uri().path().to_owned(),
            std::time::Instant::now(),
        );
        let response = match self.lookup(request.method(), request.uri().path()) {
            Some(route) => self.serve(route, request, source, appPage).await,
            None => self.dispatch.handleVerified(request, source, appPage).await,
        };
        observe(&method, &path, started, response)
    }

    async fn serve(
        &self,
        route: Route,
        request: Request,
        source: RequestSource,
        appPage: bool,
    ) -> Response {
        let (parts, body) = request.into_parts();
        let read = |key: &str| parts.headers.get(key).and_then(|v| v.to_str().ok());
        let language = self.locale.resolve(read("accept-language"));
        let workspacePage = read("x-coda-workspace") == Some("1");
        let localClient = read("x-coda-local-client") != Some("0");
        let localOwner = workspacePage
            && match &source {
                RequestSource::Local => appPage && localClient,
                RequestSource::Relay(_) => true,
                RequestSource::Paired(_) => false,
            };
        let caller = Caller {
            desktop: read("x-coda-desktop") == Some("1"),
            agentOperation: read("x-coda-agent-operation") == Some("1"),
            source,
            localOwner,
            localClient,
            appPage,
            workspacePage,
            language,
        };
        let mut response = self
            .dispatchRoute(route, parts, body, &caller)
            .await
            .unwrap_or_else(|fail| self.failure(fail, &caller.language));
        let headers = response.headers_mut();
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("*"),
        );
        if route.noStore() && response.status() == StatusCode::OK {
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        }
        let hasVaryLanguage = response
            .headers()
            .get_all(header::VARY)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .any(|v| {
                v.split(',')
                    .any(|part| part.trim().eq_ignore_ascii_case("accept-language"))
            });
        if !hasVaryLanguage {
            response
                .headers_mut()
                .append(header::VARY, HeaderValue::from_static("Accept-Language"));
        }
        if let Ok(value) = HeaderValue::from_str(&caller.language) {
            response
                .headers_mut()
                .insert(header::CONTENT_LANGUAGE, value);
        }
        response
    }

    fn failure(&self, fail: Fail, language: &str) -> Response {
        let Fail { mut error, data } = fail;
        error.message = self.locale.translate(language, &error.message);
        match data {
            Some(payload) => {
                let mut response = (
                    error.status,
                    Json(json!({
                        "code": error.status.as_u16(),
                        "data": payload,
                        "message": error.message,
                    })),
                )
                    .into_response();
                if let Some(code) = error.code {
                    response.extensions_mut().insert(crate::turn::ErrorCode(code));
                }
                response
            }
            None => error.response(),
        }
    }

    /// 每个接管的请求先按设备来源检查，再由具体处理器决定如何读取请求体。
    async fn dispatchRoute(
        &self,
        route: Route,
        parts: axum::http::request::Parts,
        body: Body,
        caller: &Caller,
    ) -> Result<Response, Fail> {
        devicePolicy(&caller.source, &parts.method, parts.uri.path())?;
        let control = &self.control;
        let success = |data: Value, message: &str| {
            Json(json!({
                "code": 200,
                "data": data,
                "message": self.locale.translate(&caller.language, message),
            }))
            .into_response()
        };
        let out = match route {
            Route::Files(op) => files::handle(op, control, caller, &parts, body).await,
            Route::Music(op) => music::handle(op, control, caller, &parts, body).await,
            Route::Desktop(op) => desktop::handle(op, control, caller, &parts, body).await,
            Route::Update(op) => update::handle(op, control, caller, &parts).await,
            Route::Diagnostics(op) => {
                let input = input(&parts, body).await?;
                diagnostics::handle(op, caller, &input).await
            }
            #[cfg(any(feature = "work", feature = "harness", feature = "science"))]
            Route::Workbench(op) => workbench::handle(op, control, caller, &parts).await,
            #[cfg(feature = "harness")]
            Route::HarnessGit(op) => harnessGit::handle(op, control, caller, &parts, body).await,
            #[cfg(feature = "work")]
            Route::WorkspaceCollab(op) => {
                workspaceCollab::handle(op, control, caller, &parts, body).await
            }
            #[cfg(feature = "science")]
            Route::Science(op) => science::handle(op, control, caller, &parts, body).await,
            #[cfg(feature = "news")]
            Route::News(op) => news::handle(op, control, caller, &parts, body).await,
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            Route::Ffmpeg(op) => {
                ffmpeg::handle(op, control, caller, &*self.locale, &parts, body).await
            }
            Route::Ai(op) => ai::handle(op, control, caller, &parts, body).await,
            #[cfg(feature = "bot")]
            Route::Bot(op) => {
                let map = input(&parts, body).await?;
                bot::handle(op, control, caller, &map).await
            }
            Route::Mcp(op) if op.isRaw() => {
                mcp::handleRaw(op, control, caller, &*self.locale, parts, body).await
            }
            Route::Browser(op) => {
                browser::handle(op, control, &self.dispatch, caller, &parts, body).await
            }
            Route::Plugins(op) => plugins::handle(op, control, caller, &parts, body).await,
            #[cfg(feature = "harness")]
            Route::HarnessRemote(op) => {
                harnessRemote::handle(op, control, caller, &parts, body).await
            }
            #[cfg(feature = "harness")]
            Route::HarnessAcp(op) => harnessAcp::handle(op, control, caller, &parts, body).await,
            #[cfg(feature = "harness")]
            Route::HarnessKernels(op) => harnessKernels::handle(op, control, caller, &parts, body).await,
            #[cfg(feature = "docsSession")]
            Route::Docs(op) => docs::handle(op, control, caller, &parts, body).await,
            #[cfg(feature = "harness")]
            Route::HarnessRelay(op) => harnessRelay::handle(op, self, caller, &parts, body).await,
            Route::Agent(op) => agent::handle(op, control, caller, &parts, body).await,
            Route::Connection(op) => connection::handle(op, control, &parts, body, caller).await,
            #[cfg(feature = "work")]
            Route::A2aServer => teams::a2aServer::handle(control, &parts, body, caller).await,
            #[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
            Route::DeviceScreen(op) => deviceScreen::handle(op, control, caller, body).await,
            #[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]
            Route::RemoteDesktop(op) => {
                remoteDesktop::handle(op, control, caller, &parts, body).await
            }
            _ => {
                let (data, message) = self.jsonRoute(route, &parts, body, caller).await?;
                return Ok(success(data, message));
            }
        }?;
        Ok(match out {
            Out::Data(data) => success(data, "成功"),
            Out::Raw(response) => response,
        })
    }

    async fn jsonRoute(
        &self,
        route: Route,
        parts: &axum::http::request::Parts,
        body: Body,
        caller: &Caller,
    ) -> Reply {
        if route.isDesktop() {
            if parts.method == Method::POST && !(caller.appPage && caller.desktop) {
                return Err(TurnError::forbidden("仅允许本机客户端页面发起操作。").into());
            }
            guard::localClient(caller)?;
        }
        let input = input(parts, body).await?;
        let shared = Shared { context: caller };
        let control = &*self.control;
        match route {
            Route::Account(op) => account::handle(op, control, &shared, &input).await,
            Route::Weather => account::weather(control, &input).await,
            Route::WebSearch(op) => plugins::webSearch::handle(op, control, &input).await,
            Route::AvatarRead => avatar::read(control).await,
            Route::AvatarSave => avatar::save(control, &input).await,
            Route::Provider(op) => providers::handle(op, control, &input).await,
            Route::FetchModels => fetchModels::handle(control, &input).await,
            Route::TestModel => fetchModels::testModel(control, &input).await,
            Route::Relay(op) => relay::handle(op, control, &caller.language, &input).await,
            Route::ReleaseNotes => update::currentNotes(control,caller).await,
            Route::Capabilities => {
                guard::appRequest(caller)?;
                if matches!(caller.source, RequestSource::Paired(_)) {return Err(TurnError::forbidden("配对设备不可访问模块状态").into());}
                let control = self.control.clone();
                let data = tokio::task::spawn_blocking(move || control.clientCapabilities())
                    .await.map_err(|_| unavailable())??;
                Ok((data,"成功"))
            }
            Route::Lease(op) => lease::handle(op, control, &shared, &input).await,
            Route::Settings(op) => {
                settings::handle(op, control, caller, &parts.headers, &*self.locale, &input).await
            }
            Route::MobileLink(op) => {
                mobileLink::handle(op, control, caller, &parts.headers, &input).await
            }
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            Route::Audio(op) => audio::handle(op, control, caller, &input).await,
            Route::Ocr(op) => ocr::handle(op, control, caller, &input)
                .await
                .map(|data| (data, "成功")),
            #[cfg(feature = "work")]
            Route::Teams(op) => teams::handle(op, control, caller, &parts.headers, &input).await,
            Route::Skills(op) => skills::handle(op, control, caller, &input).await,
            Route::Mcp(op) => mcp::handleServer(op, control, caller, &input).await,
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            Route::Ffmpeg(_) => Err(unavailable()),
            #[cfg(any(feature = "work", feature = "harness", feature = "science"))]
            Route::Workbench(_) => Err(unavailable()),
            #[cfg(feature = "harness")]
            Route::HarnessGit(_) => Err(unavailable()),
            #[cfg(feature = "science")]
            Route::Science(_) => Err(unavailable()),
            #[cfg(feature = "news")]
            Route::News(_) => Err(unavailable()),
            #[cfg(feature = "bot")]
            Route::Bot(_) => Err(unavailable()),
            #[cfg(feature = "work")]
            Route::A2aServer | Route::WorkspaceCollab(_) => Err(unavailable()),
            Route::Files(_)
            | Route::Music(_)
            | Route::Desktop(_)
            | Route::Update(_)
            | Route::Diagnostics(_)
            | Route::Ai(_)
            | Route::Browser(_)
            | Route::Plugins(_)
            | Route::Agent(_)
            | Route::Connection(_) => Err(unavailable()),
            #[cfg(feature = "harness")]
            Route::HarnessRemote(_) | Route::HarnessAcp(_) | Route::HarnessKernels(_) | Route::HarnessRelay(_) => Err(unavailable()),
            #[cfg(feature = "docsSession")]
            Route::Docs(_) => Err(unavailable()),
            #[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
            Route::DeviceScreen(_) => Err(unavailable()),
            #[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]
            Route::RemoteDesktop(_) => Err(unavailable()),
        }
    }
}

/// 查询串；重复键成数组，交由各自校验拒绝。
pub(crate) fn queryMap(parts: &axum::http::request::Parts) -> Map<String, Value> {
    let mut values = Map::new();
    for (key, value) in
        url::form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes())
    {
        let value = Value::String(value.into_owned());
        match values.get_mut(key.as_ref()) {
            Some(Value::Array(list)) => list.push(value),
            Some(existing) => *existing = Value::Array(vec![existing.take(), value]),
            None => {
                values.insert(key.into_owned(), value);
            }
        }
    }
    values
}

/// GET 读取查询串（重复键成数组，交由各自校验拒绝）；其余方法读取 JSON 对象，非 JSON 内容类型按空对象处理。
async fn input(parts: &axum::http::request::Parts, body: Body) -> Result<Map<String, Value>, Fail> {
    if matches!(parts.method, Method::GET | Method::HEAD) {
        return Ok(queryMap(parts));
    }
    let json = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        });
    if !json {
        return Ok(Map::new());
    }
    let length = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    let tooLarge =
        || -> Fail { TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "请求正文过大").into() };
    if length.is_some_and(|n| n > maxJsonBytes as u64) {
        return Err(tooLarge());
    }
    let bytes = to_bytes(body, maxJsonBytes).await.map_err(|error| {
        if std::error::Error::source(&error)
            .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
        {
            tooLarge()
        } else {
            TurnError::bad("读取请求正文失败").into()
        }
    })?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Map::new());
    }
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(TurnError::bad("参数错误").into()),
    }
}

const slowRequest: std::time::Duration = std::time::Duration::from_secs(10);

/// 原生路由总入口：5xx 与慢请求写诊断日志，5xx 响应带请求编号供反馈对照（`docs/diagnosticLogDesign.md` §8.1）。
/// 只记方法、路径（不含查询串）、状态码、耗时与错误码，不记请求与响应正文。
pub(crate) fn observe(
    method: &Method,
    path: &str,
    started: std::time::Instant,
    mut response: Response,
) -> Response {
    let status = response.status();
    let elapsedMs = started.elapsed().as_millis() as u64;
    if status.is_server_error() {
        let requestId = uuid::Uuid::new_v4().simple().to_string()[..16].to_owned();
        let code = response
            .extensions()
            .get::<crate::turn::ErrorCode>()
            .map(|code| code.0.clone());
        tracing::error!(
            %method,
            path,
            status = status.as_u16(),
            elapsedMs,
            code = code.as_deref().unwrap_or("-"),
            requestId = %requestId,
            "接口返回 {}",
            status.as_u16()
        );
        if let Ok(value) = HeaderValue::from_str(&requestId) {
            response.headers_mut().insert("x-coda-request-id", value);
        }
    } else if started.elapsed() >= slowRequest {
        tracing::info!(%method, path, status = status.as_u16(), elapsedMs, "慢请求");
    }
    response
}

impl NativeRoutes for ControlRoutes {
    fn switching(&self, acceptLanguage: Option<&str>) -> Response {
        self.inner.switching(acceptLanguage)
    }
    fn owns(&self, method: &Method, path: &str) -> bool {
        self.lookup(method, path).is_some() || self.inner.owns(method, path)
    }
    fn handle(
        &self,
        request: Request,
        origin: PageOrigin,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + '_>> {
        let (method, path, started) = (
            request.method().clone(),
            request.uri().path().to_owned(),
            std::time::Instant::now(),
        );
        let response: Pin<Box<dyn Future<Output = Response> + Send + '_>> =
            match self.lookup(request.method(), request.uri().path()) {
                Some(route) => {
                    Box::pin(self.serve(route, request, RequestSource::Local, origin.fromApp))
                }
                None => self.inner.handle(request, origin),
            };
        Box::pin(async move { observe(&method, &path, started, response.await) })
    }
    fn handleRemote(
        &self,
        request: Request,
        publicOrigin: &str,
        _origin: PageOrigin,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + '_>> {
        let originOwned = publicOrigin.to_owned();
        match self.control.remoteClient().cloned() {
            Some(client) => Box::pin(async move {
                client.handleRemoteRequest(request, &originOwned).await
            }),
            None => Box::pin(async { StatusCode::NOT_FOUND.into_response() }),
        }
    }
}
