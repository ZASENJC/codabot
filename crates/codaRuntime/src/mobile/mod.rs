//! 手机端（Android 与 iOS）单进程 Rust 宿主装配与生命周期管理。
//!
//! 整合 `DesktopAccountAuthority`、`OfflineProviderStore`、`ModelAuthority`、`MediaTaskEngine`、
//! `DesktopHost`（`Platform::Phone` 纯聊天）、`RemoteClient` 与本机回环网关，替代旧 Bun `server.ts`。
#![allow(non_snake_case, non_upper_case_globals)]

mod companion;
mod exports;
mod gateway;
mod native;
mod sessions;
mod signing;
mod studio;
mod update;

use crate::{
    dispatch::NativeDispatch,
    media::{BackgroundActivityHost, MediaTaskEngine, NativeMediaTasks},
    model::ModelAuthority,
    plugins::{NativeServicesConfig, PluginRuntime, PluginRuntimeConfig, PluginServices},
    routes::{
        Control, ControlRoutes, LocalUpdateInfo, MusicPulseFrame, RemoteClient, RemoteClientConfig,
        Shell, UpdateFault, UpdateProgressEvent, UpdateTarget, WorkbenchSource,
    },
    settings::SettingsStore,
    turn::TurnError,
};
use async_trait::async_trait;
use axum::http::StatusCode;
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, DesktopAccountConfig},
    gateway::{ExecutionDevice, NativeRoutes},
    lanTls,
    lease::Leases,
    offlineProviders::OfflineProviderStore,
};
use exports::ExportStore;
use gateway::{BoundMobileGateway, GatewayState};
use parking_lot::{Mutex, RwLock};
use serde_json::Value;
use std::{fs, io, path::PathBuf, pin::Pin, sync::Arc, time::Duration};
use studio::StudioStateStore;
use tokio::{sync::broadcast, task::JoinHandle};
use tokio_util::sync::CancellationToken;

const defaultAccountOrigin: &str = "https://auth.codabot.app";
const defaultGatewayOrigin: &str = "https://gateway.codabot.app";
const defaultWorkbenchOrigin: &str = "https://web.codabot.app";

fn resolveServiceOrigin(envName: &str, baked: Option<&str>, fallback: &str) -> Option<String> {
    if let Ok(runtimeVal) = std::env::var(envName) {
        let trimmed = runtimeVal.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    if let Some(bakedVal) = baked {
        let trimmed = bakedVal.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    Some(fallback.to_owned())
}

pub trait MobilePlatformBridge: Send + Sync + 'static {
    fn prepareForeground(&self) -> Result<bool, String>;
    fn reportActivityCount(&self, count: i32, revision: i64, acceptingWork: bool);
}

pub struct MobileHostConfig {
    pub dataDir: PathBuf,
    pub botHome: PathBuf,
    pub exportDir: PathBuf,
    pub webRoot: PathBuf,
    pub deviceName: String,
    pub deviceUniqueId: Option<String>,
    pub appVersion: String,
    pub initialLifecycleRevision: i64,
    pub initialAttached: bool,
    pub bridge: Arc<dyn MobilePlatformBridge>,
}

struct MobileLifecycle {
    state: Mutex<(i64, bool)>,
}

impl MobileLifecycle {
    fn new(revision: i64, attached: bool) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new((revision, attached)),
        })
    }

    fn set(&self, revision: i64, attached: bool) -> bool {
        let mut state = self.state.lock();
        if revision <= state.0 {
            return false;
        }
        *state = (revision, attached);
        true
    }

    fn closeAccepting(&self) {
        self.state.lock().1 = false;
    }

    fn snapshot(&self) -> (i64, bool) {
        *self.state.lock()
    }

    fn acceptingWork(&self) -> bool {
        self.state.lock().1
    }
}

struct MobileActivityHost {
    media: Arc<MediaTaskEngine>,
    remoteClient: Arc<RemoteClient>,
    lifecycle: Arc<MobileLifecycle>,
    bridge: Arc<dyn MobilePlatformBridge>,
    native: bool,
}

impl BackgroundActivityHost for MobileActivityHost {
    fn acquire(&self) -> Pin<Box<dyn std::future::Future<Output = Result<(), TurnError>> + Send + '_>> {
        Box::pin(async move {
            if !self.lifecycle.acceptingWork() {
                return Err(TurnError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "应用正在关闭，请回到应用后重试",
                ));
            }
            if !self.native && (self.remoteClient.isSwitching() || self.remoteClient.isRemote()) {
                return Err(TurnError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "正在切换设备连接，请稍后重试",
                ));
            }
            let bridge = Arc::clone(&self.bridge);
            let confirmed = tokio::time::timeout(
                Duration::from_secs(5),
                tokio::task::spawn_blocking(move || bridge.prepareForeground()),
            )
            .await;
            let ready = matches!(confirmed, Ok(Ok(Ok(true))));
            if !ready {
                return Err(TurnError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "无法确认后台运行状态，请回到应用后重试",
                ));
            }
            if !self.lifecycle.acceptingWork() {
                return Err(TurnError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "应用正在关闭，请回到应用后重试",
                ));
            }
            if !self.native && (self.remoteClient.isSwitching() || self.remoteClient.isRemote()) {
                return Err(TurnError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "正在切换设备连接，请稍后重试",
                ));
            }
            Ok(())
        })
    }

    fn changed(&self) {
        let count = i32::try_from(self.media.countBackgroundActivity()).unwrap_or(i32::MAX);
        let (revision, acceptingWork) = self.lifecycle.snapshot();
        self.bridge
            .reportActivityCount(count, revision, acceptingWork);
    }
}

struct MobileShell {
    updateInfo: LocalUpdateInfo,
}

#[async_trait]
impl Shell for MobileShell {
    fn activateWindow(&self) {}

    async fn accountChanged(&self) {}

    async fn pageReady(&self, _failed: bool) -> Result<(), String> {
        Ok(())
    }

    fn openDevTools(&self) -> Result<(), String> {
        Err("移动端不支持开发者工具".to_owned())
    }

    fn dispatchProtocol(&self, _action: &str, _detail: Value) -> Result<(), String> {
        Err("移动端不支持桌面协议派发".to_owned())
    }

    async fn readClipboardText(&self) -> Result<Option<String>, String> {
        Ok(None)
    }

    async fn writeClipboardText(&self, _text: String) -> Result<(), String> {
        Err("移动端请使用系统剪贴板".to_owned())
    }

    async fn readClipboardImage(&self) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }

    async fn writeClipboardImage(&self, _png: Vec<u8>) -> Result<(), String> {
        Err("移动端不支持写入图片到系统剪贴板".to_owned())
    }

    async fn selectDirectory(&self) -> Result<Option<PathBuf>, String> {
        Err("移动端不支持选择工作目录".to_owned())
    }

    async fn selectSaveFile(&self, _fileName: String) -> Result<Option<PathBuf>, String> {
        Err("移动端请使用系统导出保存".to_owned())
    }

    fn subscribeMusicPulse(&self) -> Option<broadcast::Receiver<MusicPulseFrame>> {
        None
    }

    fn updateInfo(&self) -> LocalUpdateInfo {
        self.updateInfo.clone()
    }

    async fn updateCheck(&self, _baseUrl: String) -> Result<UpdateTarget, UpdateFault> {
        Err(UpdateFault::local("移动端请使用 /api/mobile/update"))
    }

    async fn updateDownload(
        &self,
        _baseUrl: String,
        _onProgress: Arc<dyn Fn(UpdateProgressEvent) + Send + Sync>,
    ) -> Result<UpdateTarget, UpdateFault> {
        Err(UpdateFault::local("移动端不支持桌面包更新"))
    }

    async fn updateVerify(
        &self,
        _baseUrl: String,
        _tarSha256: String,
    ) -> Result<UpdateTarget, UpdateFault> {
        Err(UpdateFault::local("移动端不支持桌面包更新"))
    }

    async fn updateApply(
        &self,
        _baseUrl: String,
        _onHandoffFailed: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<String, UpdateFault> {
        Err(UpdateFault::local("移动端不支持桌面包更新"))
    }

    fn finishUpdateApply(&self, _handoffId: String, _ok: bool) {}

    fn workbenchSource(&self) -> WorkbenchSource {
        WorkbenchSource::Unavailable
    }

    fn harnessSource(&self) -> WorkbenchSource {
        WorkbenchSource::Unavailable
    }

    fn scienceSource(&self) -> WorkbenchSource {
        WorkbenchSource::Unavailable
    }
}

pub struct MobileHost {
    bootstrapUrl: String,
    signer: signing::Signer,
    companion: companion::Companion,
    lifecycle: Arc<MobileLifecycle>,
    activityHost: Arc<MobileActivityHost>,
    remoteClient: Arc<RemoteClient>,
    controlRoutes: Arc<ControlRoutes>,
    dispatch: Arc<NativeDispatch>,
    shutdownToken: CancellationToken,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl MobileHost {
    pub async fn start(config: MobileHostConfig) -> io::Result<Arc<Self>> {
        Self::assemble(config, false).await
    }

    /// 原生 UI 在进程内调用路由，无需监听 HTTP 或下发浏览器启动票据。
    pub async fn startNative(config: MobileHostConfig) -> io::Result<Arc<Self>> {
        Self::assemble(config, true).await
    }

    async fn assemble(config: MobileHostConfig, native: bool) -> io::Result<Arc<Self>> {
        crate::ensureCryptoProvider();
        fs::create_dir_all(&config.dataDir)?;
        fs::create_dir_all(&config.botHome)?;
        #[cfg(target_os = "ios")]
        if native { crate::history::ios::restore(&config.botHome)?; }
        // 同一进程里宿主可能多次启动，日志只初始化一次；Android 进程常被系统回收，不记运行中标记。
        if coda_core::diagnostics::init(coda_core::diagnostics::Options {
            dir: config.dataDir.join("logs"),
            home: None,
            totalBytes: coda_core::diagnostics::mobileTotalBytes,
            development: cfg!(debug_assertions),
            trackExit: false,
            version: config.appVersion.clone(),
        })
        .is_ok()
        {
            tracing::info!(version = %config.appVersion, os = std::env::consts::OS, "Coda 本机宿主启动");
        }

        let ssoOrigin = resolveServiceOrigin(
            "CODA_DESKTOP_ACCOUNT_ORIGIN",
            option_env!("CODA_DESKTOP_ACCOUNT_ORIGIN"),
            defaultAccountOrigin,
        );
        let gatewayOrigin = resolveServiceOrigin(
            "CODA_DESKTOP_GATEWAY_ORIGIN",
            option_env!("CODA_DESKTOP_GATEWAY_ORIGIN"),
            defaultGatewayOrigin,
        );
        let workbenchOrigin = resolveServiceOrigin(
            "CODA_DESKTOP_WORKBENCH_ORIGIN",
            option_env!("CODA_DESKTOP_WORKBENCH_ORIGIN"),
            defaultWorkbenchOrigin,
        );

        let account = match ssoOrigin {
            Some(sso) => {
                let authority = DesktopAccountAuthority::new(DesktopAccountConfig {
                    dataDir: config.dataDir.clone(),
                    isolatedDataDir: false,
                    ssoOrigin: sso,
                    gatewayOrigin,
                    workbenchOrigin,
                })
                .map_err(|err| {
                    io::Error::other(format!("无法初始化手机账号权威：{}", err.code()))
                })?;
                Some(authority)
            }
            None => None,
        };
        let providers = OfflineProviderStore::open(&config.dataDir, false)
            .map_err(io::Error::other)?;
        let model = account.as_ref().map(|a| {
            ModelAuthority::new(
                a.clone(),
                providers.clone(),
                vec![config.botHome.clone()],
                config.appVersion.clone(),
            )
            .withUsageDir(config.dataDir.clone())
        });
        let settings = Arc::new(
            SettingsStore::open(&config.dataDir).map_err(|e| io::Error::other(e.to_string()))?,
        );
        settings
            .prepareOnStartup()
            .map_err(|err| io::Error::other(err.message))?;
        let memory = crate::desktop::memory::open(&config.dataDir).map_err(io::Error::other)?;

        let mediaEngine = MediaTaskEngine::new(account.clone(), providers.clone());
        let mediaService = NativeMediaTasks::new(
            mediaEngine.clone(),
            Some((config.dataDir.clone(), settings.clone())),
        );
        let vaultProfile = lanTls::deriveVaultProfile(&config.dataDir, false)
            .map_err(|err| io::Error::other(format!("无法初始化安全存储配置：{}", err.code())))?;
        // 原生 iOS 的本机单聊可用随应用编译的内置工具，不加载插件包，也没有浏览器、FFmpeg 与后台实例。
        let plugins = (native && cfg!(target_os = "ios")).then(|| {
            let runtime = PluginRuntime::new(
                PluginRuntimeConfig {
                    builtins: crate::builtinTools::catalog,
                    installDir: config.dataDir.join("toolsV2"),
                    productBundle: None,
                    builtinDir: None,
                    dataRoot: config.dataDir.clone(),
                },
                PluginServices::native(NativeServicesConfig {
                    dataRoot: config.dataDir.clone(),
                    account: account.clone(),
                    providers: Some(providers.clone()),
                    model: model.clone(),
                    media: Some(mediaService.clone()),
                    overlay: None,
                    profile: vaultProfile.clone(),
                }),
            );
            runtime.setProtectedRoots(config.botHome.clone(), vec![config.webRoot.clone()]);
            runtime
        });
        let (dispatch, desktopHost) = crate::desktop::routesWithRegistry(
            config.dataDir.clone(),
            config.botHome.clone(),
            model.clone(),
            None,
            vec![config.webRoot.clone()],
            config.appVersion.clone(),
            memory.clone(),
            None,
            plugins.clone(),
            None,
            Some(mediaService),
        )
        .map_err(io::Error::other)?;
        desktopHost.setMobile(true);
        if let Some(parent) = config.botHome.parent() {
            desktopHost.setUserHome(parent.to_path_buf());
        }

        dispatch
            .turns()
            .setBackground(mediaEngine.backgroundActivity().clone());

        let shell: Arc<dyn Shell> = Arc::new(MobileShell {
            updateInfo: LocalUpdateInfo {
                identifier: "com.coda.mobile".to_owned(),
                version: config.appVersion.clone(),
                channel: if cfg!(debug_assertions) {
                    "dev".to_owned()
                } else {
                    "stable".to_owned()
                },
                hash: String::new(),
                officialUrl: String::new(),
                githubUrl: String::new(),
                manualUpdate: true,
                unavailable: true,
                downloadUrl: None,
            },
        });

        let device = Arc::new(RwLock::new(ExecutionDevice::Local));
        let busyMedia = mediaEngine.clone();
        let remoteClient = RemoteClient::open(RemoteClientConfig {
            dataDir: config.dataDir.clone(),
            vaultProfile,
            appVersion: config.appVersion.clone(),
            settings: settings.clone(),
            account: account.clone(),
            mobileLink: None,
            device,
            shell: shell.clone(),
            deviceName: Some(if config.deviceName.trim().is_empty() {
                "Coda Bot Android".to_owned()
            } else {
                config.deviceName.trim().to_owned()
            }),
            deviceUniqueId: config.deviceUniqueId,
            mobileRestart: true,
            busyCheck: Some(Arc::new(move || !native && busyMedia.countBackgroundActivity() > 0)),
        })?;

        let controlCore = Control::new(
            config.dataDir.clone(),
            config.botHome.clone(),
            account,
            providers,
            model,
            mediaEngine.clone(),
            shell,
            settings,
            memory,
            None,
            None,
            None,
            desktopHost.clone(),
            true,
        );
        controlCore.setRemoteClient(remoteClient.clone());
        // 只供联网搜索设置使用。`enabled` 为假，插件管理路由仍不开放。
        controlCore.setPluginAdminConfig(crate::routes::PluginAdminConfig {
            enabled: false,
            runtime: plugins,
            productToolsDir: None,
            v2BuiltinDir: None,
            nodesDir: None,
            extDir: None,
        });

        let innerRoutes: Arc<dyn NativeRoutes> = dispatch.clone();
        let controlRoutes = ControlRoutes::new(controlCore, dispatch.clone(), innerRoutes);
        desktopHost.setOperationRouter(controlRoutes.clone());

        let lifecycle =
            MobileLifecycle::new(config.initialLifecycleRevision, config.initialAttached);
        let activityHost = Arc::new(MobileActivityHost {
            media: mediaEngine.clone(),
            remoteClient: remoteClient.clone(),
            lifecycle: lifecycle.clone(),
            bridge: config.bridge,
            native,
        });
        mediaEngine
            .backgroundActivity()
            .setHost(activityHost.clone());

        let shutdownToken = CancellationToken::new();
        remoteClient.startHeartbeat(&tokio::runtime::Handle::current());
        if native {
            return Ok(Arc::new(Self {
                bootstrapUrl: String::new(),
                signer: signing::Signer::default(),
            companion: Default::default(),
                lifecycle,
                activityHost,
                remoteClient,
                controlRoutes,
                dispatch,
                shutdownToken,
                tasks: Mutex::new(Vec::new()),
            }));
        }
        let exports = ExportStore::new(config.exportDir, shutdownToken.clone())?;
        let studio = StudioStateStore::new(&config.dataDir);
        let bound = BoundMobileGateway::bind().await?;
        let port = bound.port;
        let publicHost = format!("127.0.0.1:{port}");
        let publicOrigin = format!("http://{publicHost}");
        let bootstrapUrl = format!("{publicOrigin}/?token={}", bound.token);

        remoteClient.setLocalGatewayPort(port);

        let gatewayState = Arc::new(GatewayState {
            publicHost,
            publicOrigin,
            token: bound.token.clone(),
            webRoot: config.webRoot,
            appVersion: config.appVersion,
            studio,
            exports,
            remoteClient: remoteClient.clone(),
            controlRoutes: controlRoutes.clone(),
        });

        let serverToken = shutdownToken.clone();
        let serverTask = tokio::spawn(async move {
            let _ = bound.serve(gatewayState, serverToken.cancelled()).await;
        });

        let pollToken = shutdownToken.clone();
        let pollActivity = activityHost.clone();
        let pollTask = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(1));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            ticker.tick().await;
            loop {
                tokio::select! {
                    _ = pollToken.cancelled() => break,
                    _ = ticker.tick() => pollActivity.changed(),
                }
            }
        });

        activityHost.changed();

        Ok(Arc::new(Self {
            bootstrapUrl,
            signer: signing::Signer::default(),
            companion: Default::default(),
            lifecycle,
            activityHost,
            remoteClient,
            controlRoutes,
            dispatch,
            shutdownToken,
            tasks: Mutex::new(vec![serverTask, pollTask]),
        }))
    }

    pub fn bootstrapUrl(&self) -> &str {
        &self.bootstrapUrl
    }

    pub fn setLifecycle(&self, revision: i64, attached: bool) {
        if self.lifecycle.set(revision, attached) {
            if !attached { self.signer.clear(); self.companion.clear(); }
            self.activityHost.changed();
        }
    }

    pub async fn shutdown(&self) {
        self.lifecycle.closeAccepting();
        self.dispatch.closeAdmission();
        self.shutdownToken.cancel();
        self.remoteClient.shutdown();
        self.controlRoutes.control().shutdownA2a();
        self.controlRoutes.control().shutdownMedia().await;
        let _ = self.dispatch.shutdown().await;
        Leases::releaseAll();
        let handles: Vec<JoinHandle<()>> = std::mem::take(&mut *self.tasks.lock());
        for handle in handles {
            let _ = handle.await;
        }
    }
}
