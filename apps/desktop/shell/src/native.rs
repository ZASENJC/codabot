#![allow(non_snake_case, non_upper_case_globals)]
use crate::{layout::Layout, window};
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{Method, StatusCode, Uri},
    middleware,
    response::{IntoResponse, Response},
    routing::{any, post},
};
use coda_core::{desktopAccount::DesktopAccountConfig, supervisor::runtime::GatewayHost};
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, RelayAgent},
    gateway::{ExecutionDevice, NativeRoutes},
    lanTls::{self as lanTls, LanTlsManager},
    offlineProviders::OfflineProviderStore,
};
use coda_runtime::{
    bridge::ToolBridge,
    dispatch::{NativeDispatch, RequestSource},
    mcpServer::McpHost,
    plugins::{
        BackgroundPlugins, ModuleRuntime, ModuleRuntimeConfig, NativeServicesConfig,
        PluginRuntime, PluginRuntimeConfig, PluginServices,
    },
    routes::{
        BotScheduler, BunRelay, BunSettings, Control, ControlRoutes, LocalUpdateInfo,
        MusicPulseFrame, MutateOp, NativeLink, NativeLinkConfig, RelayControlToken, SettingsStore,
        Shell, UpdateFault, UpdateProgressEvent, UpdateTarget, WorkbenchSource,
    },
};
use parking_lot::RwLock;
use serde::Deserialize;
use std::io;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;
use zeroize::Zeroizing;

const defaultAccountOrigin: &str = "https://auth.codabot.app";
const defaultGatewayOrigin: &str = "https://gateway.codabot.app";
const defaultWorkbenchOrigin: &str = "https://web.codabot.app";

fn resolveServiceOrigin(envName: &str, baked: Option<&str>, fallback: &str) -> Option<String> {
    if let Ok(runtimeVal) = std::env::var(envName) {
        let trimmed = runtimeVal.trim();
        return if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
    }
    if let Some(bakedVal) = baked {
        let trimmed = bakedVal.trim();
        return if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
    }
    Some(fallback.to_owned())
}

#[derive(Clone)]
pub struct Native {
    pub routes: Arc<NativeDispatch>,
    /// 账号、供应商、接力控制与工作区占用的原生入口，包在对话分派外面。
    pub control: Arc<ControlRoutes>,
    /// 当前代 Bun 接力控制入口的专用令牌。
    pub relayControl: RelayControlToken,
    pub device: Arc<RwLock<ExecutionDevice>>,
    pub settings: Arc<SettingsStore>,
    pub memory: Arc<coda_runtime::memory::MemoryStore>,
    pub account: Option<Arc<DesktopAccountAuthority>>,
    pub providers: Arc<OfflineProviderStore>,
    mcp: Option<Arc<McpHost>>,
    pub plugins: Option<Arc<PluginRuntime>>,
    /// N2-B2 / N2-E：原生插件后台实例协调器（`mailbox` / `qqOfficial` / `fishPet`，桌面缺省启用）。
    pub backgroundPlugins: Option<Arc<BackgroundPlugins>>,
    /// N2-B2 / N4-H / N2-E：受限 v2 独立模块运行时（桌面缺省启用）。
    pub modules: Option<Arc<ModuleRuntime>>,
    /// 桌面原生 DeepSeek Harness 后端（常驻宿主，桌面缺省启用）。
    pub dshHarness: Arc<coda_runtime::dshHarness::DshHarness>,
    /// N3-A / N4-H2：外部 MCP 客户端（桌面缺省装配）。
    pub mcpClients: Option<Arc<coda_runtime::mcpClient::McpClients>>,
    /// N4-I：桌面缺省由 Rust 单一 owner 持有配对、接力与 LAN TLS 数据面（跨 Bun 重启存活）。
    pub mobileLink: Option<Arc<NativeLink>>,
    /// N3-C / N3-D：原生页面控制与对外 MCP 来源共享实例（桌面缺省装配）。
    pub pageControl: Option<Arc<coda_runtime::registry::control::PageControl>>,
    /// N4-E1：桌面缺省启用 10 条模型/媒体/用量原生路由、插件 MediaTasks 15 动作及唯一 `.coda/tasks.json` 写者。
    pub mediaService: Arc<coda_runtime::media::NativeMediaTasks>,
    /// N4-G2：桌面端缺省由 Rust 原生接管 Bot 本体管理路由、单一注册表写者与例行任务调度器。
    pub nativeBot: bool,
    pub botScheduler: Option<Arc<BotScheduler>>,
    /// N2-C / N4-H2 / N2-E 共享的原生浏览器执行器（桌面缺省装配）。
    pub browser: Option<Arc<coda_runtime::executors::browser::NativeBrowserBridge>>,
}

struct PluginRootResolver {
    dataRoot: PathBuf,
    botsRoot: PathBuf,
    bundleTools: Option<PathBuf>,
    extraProtected: Vec<PathBuf>,
}

impl coda_runtime::executors::RootResolver for PluginRootResolver {
    fn root(
        &self,
        caller: &coda_runtime::executors::Caller<'_>,
        root: coda_contracts::FileRoot,
    ) -> Option<PathBuf> {
        match root {
            coda_contracts::FileRoot::Workspace => caller.workspaceId.map(PathBuf::from),
            coda_contracts::FileRoot::PluginData => {
                Some(self.dataRoot.join("toolData").join(caller.pluginId))
            }
            coda_contracts::FileRoot::Assets => Some(self.dataRoot.join("assets")),
            coda_contracts::FileRoot::Skills => Some(self.dataRoot.join("skills")),
            _ => None,
        }
    }

    fn checkWritable(&self, path: &Path) -> Result<(), coda_contracts::HostFailure> {
        let protected = coda_runtime::desktop::protectedPaths(
            &self.dataRoot,
            &self.botsRoot,
            self.bundleTools.as_deref(),
            &self.extraProtected,
        )
        .map_err(|_| coda_contracts::HostFailure {
            status: 503,
            code: coda_contracts::HostId::try_from("STORAGE_UNAVAILABLE").expect("static code"),
            message: "受保护路径清单暂时不可用".into(),
        })?;
        coda_runtime::files::checkProtectedPaths(path, &protected).map_err(|msg| {
            coda_contracts::HostFailure {
                status: 403,
                code: coda_contracts::HostId::try_from("FORBIDDEN").expect("static code"),
                message: msg,
            }
        })
    }
}

struct SettingsFfmpegPrograms {
    dataRoot: PathBuf,
    settings: Arc<SettingsStore>,
}

impl coda_runtime::executors::ffmpeg::ProgramProvider for SettingsFfmpegPrograms {
    fn programs(&self) -> Option<coda_runtime::executors::ffmpeg::FfmpegPrograms> {
        coda_runtime::routes::resolveFfmpegPrograms(&self.dataRoot, &self.settings)
    }
}

struct SettingsAsrConfig {
    dataRoot: PathBuf,
    settings: Arc<SettingsStore>,
}

impl coda_runtime::executors::asr::AsrSettingsProvider for SettingsAsrConfig {
    fn settings(&self) -> coda_runtime::executors::asr::AsrSettings {
        let map = self.settings.read().unwrap_or_default();
        let raw = map
            .get("audioTranscription")
            .and_then(serde_json::Value::as_object);
        let engine = match raw
            .and_then(|o| o.get("engine"))
            .and_then(serde_json::Value::as_str)
        {
            Some("native") => coda_runtime::executors::asr::AsrEngine::Native,
            Some("whisper") => coda_runtime::executors::asr::AsrEngine::Whisper,
            _ => coda_runtime::executors::asr::AsrEngine::Auto,
        };
        let cleanPath = |key: &str| -> Option<PathBuf> {
            let trimmed = raw
                .and_then(|o| o.get(key))
                .and_then(serde_json::Value::as_str)?
                .trim();
            if trimmed.is_empty()
                || trimmed.encode_utf16().count() > 4096
                || !Path::new(trimmed).is_absolute()
                || trimmed.chars().any(|c| (c as u32) < 0x20)
            {
                return None;
            }
            Some(PathBuf::from(trimmed))
        };
        let programs =
            coda_runtime::routes::resolveFfmpegPrograms(&self.dataRoot, &self.settings);
        coda_runtime::executors::asr::AsrSettings {
            engine,
            executablePath: cleanPath("executablePath"),
            modelPath: cleanPath("modelPath"),
            directory: self.dataRoot.join("asr"),
            ffmpeg: programs.as_ref().map(|p| p.ffmpeg.clone()),
            ffprobe: programs.map(|p| p.ffprobe),
        }
    }
}

struct SettingsBrowserConfig {
    settings: Arc<SettingsStore>,
}

impl coda_runtime::executors::browser::BrowserSettingsProvider for SettingsBrowserConfig {
    fn settings(&self, pluginId: &str) -> coda_runtime::executors::browser::BrowserSettings {
        let Ok(root) = self.settings.read() else {
            return coda_runtime::executors::browser::BrowserSettings::default();
        };
        let Some(cfg) = root
            .get("toolConfigs")
            .and_then(serde_json::Value::as_object)
            .and_then(|configs| configs.get(pluginId))
            .and_then(serde_json::Value::as_object)
        else {
            return coda_runtime::executors::browser::BrowserSettings::default();
        };
        let executablePath = cfg
            .get("executablePath")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let allowPrivateNetwork = cfg
            .get("allowPrivateNetwork")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        coda_runtime::executors::browser::BrowserSettings {
            executablePath,
            allowPrivateNetwork,
        }
    }
}

const defaultUpdateUrl: &str = "https://dl.codabot.app/desktop";

fn linuxInstallerUrl() -> String {
    if cfg!(target_arch = "x86_64") {
        let format = std::env::var("CODA_LINUX_PACKAGE_FORMAT").unwrap_or_default();
        let flatpak = std::env::var("FLATPAK_ID").as_deref() == Ok("app.codabot.Coda");
        let suffix = if flatpak || format == "flatpak" {
            "?format=flatpak"
        } else if format == "rpm" {
            "?format=rpm"
        } else {
            ""
        };
        format!("https://codabot.app/download/linuxX64{suffix}")
    } else {
        "https://github.com/ZASENJC/codabot/releases".to_owned()
    }
}

fn loadLocalUpdateInfo(app: &AppHandle, layout: &Layout, appVersion: &str) -> LocalUpdateInfo {
    let officialUrl = if cfg!(debug_assertions) {
        std::env::var("CODA_DESKTOP_UPDATE_URL")
            .ok()
            .or_else(|| option_env!("CODA_DESKTOP_UPDATE_URL").map(str::to_owned))
            .unwrap_or_else(|| defaultUpdateUrl.to_owned())
    } else {
        option_env!("CODA_DESKTOP_UPDATE_URL")
            .map(str::to_owned)
            .unwrap_or_default()
    };
    let githubUrl = if cfg!(debug_assertions) {
        std::env::var("CODA_DESKTOP_UPDATE_GITHUB_URL")
            .ok()
            .or_else(|| option_env!("CODA_DESKTOP_UPDATE_GITHUB_URL").map(str::to_owned))
            .unwrap_or_default()
    } else {
        option_env!("CODA_DESKTOP_UPDATE_GITHUB_URL")
            .map(str::to_owned)
            .unwrap_or_default()
    };
    if cfg!(debug_assertions) {
        let version = std::env::var("appVersion")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| appVersion.to_owned());
        return LocalUpdateInfo {
            identifier: "local.coda.desktop.dev".to_owned(),
            version,
            channel: "dev".to_owned(),
            hash: "dev".to_owned(),
            officialUrl,
            githubUrl,
            manualUpdate: true,
            unavailable: true,
            downloadUrl: None,
        };
    }
    let versionPath = layout
        .assets
        .parent()
        .map(|p| p.join("version.json"))
        .unwrap_or_else(|| layout.assets.join("../version.json"));
    let json = std::fs::read(&versionPath)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let readStr = |key: &str, fallback: &str| {
        json.as_ref()
            .and_then(|v| v.get(key))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback)
            .to_owned()
    };
    let identifier = readStr("identifier", "local.coda.desktop");
    let version = readStr("version", appVersion);
    let channel = readStr("channel", "stable");
    let hash = readStr("hash", "");
    let baseFromFile = readStr("baseUrl", "");
    let resolvedOfficial = if !officialUrl.trim().is_empty() {
        officialUrl
    } else if !baseFromFile.is_empty() {
        baseFromFile
    } else {
        defaultUpdateUrl.to_owned()
    };
    let (modeManual, unavailable) = app.state::<crate::update::Updater>().mode();
    let manualUpdate = modeManual || channel == "dev";
    let downloadUrl = (manualUpdate && cfg!(target_os = "linux")).then(linuxInstallerUrl);
    LocalUpdateInfo {
        identifier,
        version,
        channel,
        hash,
        officialUrl: resolvedOfficial,
        githubUrl,
        manualUpdate,
        unavailable,
        downloadUrl,
    }
}

fn resolveWorkbenchSource() -> WorkbenchSource {
    if option_env!("CODA_WEB_WORKBENCH") == Some("bundled")
        || (cfg!(debug_assertions)
            && std::env::var("CODA_WEB_WORKBENCH").as_deref() == Ok("bundled"))
    {
        WorkbenchSource::Bundled
    } else {
        WorkbenchSource::Installed
    }
}

struct NativeShell {
    app: AppHandle,
    relay: Arc<parking_lot::Mutex<Option<Arc<RelayAgent>>>>,
    plugins: Option<Arc<PluginRuntime>>,
    updateInfo: LocalUpdateInfo,
    workbenchSource: WorkbenchSource,
}
#[async_trait::async_trait]
impl Shell for NativeShell {
    fn activateWindow(&self) {
        window::activate(&self.app);
    }
    async fn accountChanged(&self) {
        let agent = self.relay.lock().clone();
        if let Some(agent) = agent {
            agent.notifyAccountChange().await;
        }
        if let Some(plugins) = &self.plugins {
            plugins.unloadAllAccountInstances().await;
        }
    }
    async fn pageReady(&self, failed: bool) -> Result<(), String> {
        let app = self.app.clone();
        tokio::task::spawn_blocking(move || window::pageReady(&app, failed))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
    }
    fn openDevTools(&self) -> Result<(), String> {
        window::openDevTools(&self.app)
    }
    fn dispatchProtocol(&self, action: &str, detail: serde_json::Value) -> Result<(), String> {
        window::dispatchProtocol(&self.app, action, detail)
    }
    async fn readClipboardText(&self) -> Result<Option<String>, String> {
        tokio::task::spawn_blocking(crate::clipboard::readText)
            .await
            .map_err(|e| e.to_string())?
    }
    async fn writeClipboardText(&self, text: String) -> Result<(), String> {
        tokio::task::spawn_blocking(move || crate::clipboard::writeText(&text))
            .await
            .map_err(|e| e.to_string())?
    }
    async fn readClipboardImage(&self) -> Result<Option<Vec<u8>>, String> {
        // ACT: Tauri 外壳暂未启用 arboard 的 image-data，与 clipboard.rs 保持一致。
        Ok(None)
    }
    async fn writeClipboardImage(&self, _png: Vec<u8>) -> Result<(), String> {
        // ACT: Tauri 外壳暂未启用 arboard 的 image-data，与 clipboard.rs 保持一致。
        Err("当前版本不支持写入图片到系统剪贴板".to_owned())
    }
    async fn selectDirectory(&self) -> Result<Option<PathBuf>, String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.app
            .dialog()
            .file()
            .set_title("选择工作目录")
            .pick_folder(move |folder| {
                let _ = tx.send(folder);
            });
        let Some(selected) = rx.await.map_err(|_| "目录选择对话框已取消".to_owned())? else {
            return Ok(None);
        };
        selected
            .into_path()
            .map(Some)
            .map_err(|e| e.to_string())
    }
    async fn selectSaveFile(&self, fileName: String) -> Result<Option<PathBuf>, String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.app
            .dialog()
            .file()
            .set_title("另存为")
            .set_file_name(&fileName)
            .save_file(move |file| {
                let _ = tx.send(file);
            });
        let Some(selected) = rx.await.map_err(|_| "保存文件对话框已取消".to_owned())? else {
            return Ok(None);
        };
        selected
            .into_path()
            .map(Some)
            .map_err(|e| e.to_string())
    }
    fn subscribeMusicPulse(&self) -> Option<tokio::sync::broadcast::Receiver<MusicPulseFrame>> {
        // ACT: Tauri 外壳尚未接入系统混音抓取，前端收到 409 后自动停用定位条律动。
        None
    }
    fn updateInfo(&self) -> LocalUpdateInfo {
        self.updateInfo.clone()
    }
    async fn updateCheck(&self, baseUrl: String) -> Result<UpdateTarget, UpdateFault> {
        let app = self.app.clone();
        tokio::task::spawn_blocking(move || app.state::<crate::update::Updater>().check(&app, &baseUrl))
            .await
            .map_err(|_| UpdateFault::local("更新检查任务异常结束"))?
    }
    async fn updateDownload(
        &self,
        baseUrl: String,
        onProgress: Arc<dyn Fn(UpdateProgressEvent) + Send + Sync>,
    ) -> Result<UpdateTarget, UpdateFault> {
        let app = self.app.clone();
        tokio::task::spawn_blocking(move || {
            app.state::<crate::update::Updater>()
                .download(&app, &baseUrl, onProgress)
        })
        .await
        .map_err(|_| UpdateFault::local("更新下载任务异常结束"))?
    }
    async fn updateVerify(
        &self,
        baseUrl: String,
        tarSha256: String,
    ) -> Result<UpdateTarget, UpdateFault> {
        let app = self.app.clone();
        tokio::task::spawn_blocking(move || {
            app.state::<crate::update::Updater>()
                .verify(&app, &baseUrl, &tarSha256)
        })
        .await
        .map_err(|_| UpdateFault::local("更新校验任务异常结束"))?
    }
    async fn updateApply(
        &self,
        baseUrl: String,
        onHandoffFailed: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<String, UpdateFault> {
        let app = self.app.clone();
        tokio::task::spawn_blocking(move || {
            app.state::<crate::update::Updater>()
                .apply(&app, &baseUrl, onHandoffFailed)
        })
        .await
        .map_err(|_| UpdateFault::local("更新交接任务异常结束"))?
    }
    fn finishUpdateApply(&self, handoffId: String, ok: bool) {
        crate::update::Updater::finish_apply(&self.app, handoffId, ok);
    }
    fn workbenchSource(&self) -> WorkbenchSource {
        self.workbenchSource
    }
}

// A persisted remote target has to be honored even if there is no Bun process to connect to it.
pub fn savedDevice(data: &Path) -> ExecutionDevice {
    let path = data.join("mobileConnection.json");
    match std::fs::read(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => ExecutionDevice::Local,
        Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(value) if value["mode"] == "local" => ExecutionDevice::Local,
            Ok(value) if value.is_object() => ExecutionDevice::Remote,
            _ => ExecutionDevice::Unknown,
        },
        _ => ExecutionDevice::Unknown,
    }
}

#[derive(Clone)]
struct Private {
    native: Native,
    bridge: Arc<ToolBridge>,
    generation: String,
}

#[derive(Deserialize)]
struct Lookup {
    method: String,
    path: String,
}
impl Native {
    pub fn start(
        app: &AppHandle,
        layout: &Layout,
        toolBridge: Arc<ToolBridge>,
        gateway: &mut GatewayHost,
    ) -> io::Result<Self> {
        let (roots, _, isolatedVaultProfile) = layout.resolve_data_roots()?;
        std::fs::create_dir_all(&roots.data)?;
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
                    dataDir: roots.data.clone(),
                    isolatedDataDir: isolatedVaultProfile,
                    ssoOrigin: sso,
                    gatewayOrigin,
                    workbenchOrigin,
                })
                .map_err(|err| {
                    io::Error::other(format!("無法初始化桌面帳號權威：{}", err.code()))
                })?;
                Some(authority)
            }
            None => None,
        };
        let providers = OfflineProviderStore::open(&roots.data, isolatedVaultProfile)
            .map_err(io::Error::other)?;
        let assets = if cfg!(debug_assertions) {
            layout.install.join("build")
        } else {
            layout.assets.clone()
        };
        let appVersion = app.package_info().version.to_string();
        let home = if cfg!(debug_assertions) {
            roots.data.join("devHome")
        } else {
            crate::layout::user_home_dir()?
        };
        let mut homes = vec![roots.bots.clone()];
        if home.join(".coda") != roots.bots {
            homes.push(home.join(".coda"));
        }
        let model = account.as_ref().map(|a| {
            coda_runtime::model::ModelAuthority::new(
                a.clone(),
                providers.clone(),
                homes.clone(),
                appVersion.clone(),
            )
        });
        let settings = Arc::new(
            SettingsStore::open(&roots.data).map_err(|e| io::Error::other(e.to_string()))?,
        );
        settings
            .prepareOnStartup()
            .map_err(|err| io::Error::other(err.message))?;
        let memory = coda_runtime::desktop::memory::open(&roots.data).map_err(io::Error::other)?;
        let mut protected = vec![assets.clone()];
        if cfg!(debug_assertions) {
            protected.push(layout.install.join("packages"));
        }
        // N3-A / N4-H2：桌面缺省启用原生外部 MCP 客户端与 13 条 `/api/mcp/*` 原生管理/页面控制路由，
        // 锁定 `SettingsStore` 对 `mcpServers`/`mcpBundles` 的单一写者。
        settings.setMcpAdminOwned(true);
        let mcpClients = Some(coda_runtime::mcpClient::McpClients::new(
            roots.data.clone(),
            home.clone(),
        ));
        // N2-E：桌面缺省启用原生插件宿主、服务桥、浏览器/ffmpeg/ASR 执行器、后台实例、受限 v2 模块路由与插件管理路由，
        // 锁定 toolConfigs/nodeConfigs/extConfigs 与 QQ 密钥单一写者并停用 v1 工具插件。
        settings.setNativePluginsOwned(true);
        settings.setPluginAdminOwned(true);
        let browser = Some(Arc::new(
            coda_runtime::executors::browser::NativeBrowserBridge::new(Arc::new(
                SettingsBrowserConfig {
                    settings: settings.clone(),
                },
            )),
        ));
        let rootResolver: Arc<dyn coda_runtime::executors::RootResolver> =
            Arc::new(PluginRootResolver {
                dataRoot: roots.data.clone(),
                botsRoot: roots.bots.clone(),
                bundleTools: Some(assets.join("tools")),
                extraProtected: protected.clone(),
            });
        let ffmpegBridge = Arc::new(coda_runtime::executors::ffmpeg::NativeFfmpegBridge::new(
            rootResolver.clone(),
            Arc::new(SettingsFfmpegPrograms {
                dataRoot: roots.data.clone(),
                settings: settings.clone(),
            }),
        ));
        let asrBridge = Arc::new(coda_runtime::executors::asr::NativeAsrBridge::new(
            rootResolver,
            Arc::new(SettingsAsrConfig {
                dataRoot: roots.data.clone(),
                settings: settings.clone(),
            }),
            None,
        ));
        let plugins = {
            let mut services = PluginServices::native(NativeServicesConfig {
                dataRoot: roots.data.clone(),
                account: account.clone(),
                providers: Some(providers.clone()),
                model: model.clone(),
                overlay: Some(Arc::new(crate::overlay::TauriOverlay::new(app.clone()))),
                profile: if cfg!(debug_assertions) {
                    format!("coda.dev:{}", roots.data.display())
                } else {
                    "coda".into()
                },
            })
            .withFfmpeg(ffmpegBridge)
            .withAsr(asrBridge);
            if let Some(ref b) = browser {
                services = services.withBrowser(b.clone());
            }
            let rt = PluginRuntime::new(
                PluginRuntimeConfig {
                    installDir: roots.data.join("toolsV2"),
                    productBundle: Some(assets.join("tools")),
                    builtinDir: Some(assets.join("toolsV2")),
                    dataRoot: roots.data.clone(),
                },
                services,
            );
            rt.setProtectedRoots(roots.bots.clone(), protected.clone());
            Some(rt)
        };
        let updateInfo = loadLocalUpdateInfo(app, layout, &appVersion);
        // N5-B 前置：随包内置节点、扩展、技能与团队由 Rust 宿主启动时同步，桌面不再依赖 Bun 初始化。
        let pluginRevision = (!updateInfo.hash.is_empty()).then_some(updateInfo.hash.as_str());
        let bundledNodesDir = assets.join("nodes");
        let bundledExtDir = assets.join("ext");
        let bundledSkillsDir = if cfg!(debug_assertions) {
            layout.install.join("packages/skills")
        } else {
            assets.join("skills")
        };
        let bundledAgentsDir = assets.join("agents");
        coda_runtime::plugins::syncBundledNodes(
            &roots.data.join("nodes"),
            Some(&bundledNodesDir),
            pluginRevision,
        );
        coda_runtime::plugins::syncBundledExt(
            &roots.data.join("ext"),
            Some(&bundledExtDir),
            pluginRevision,
        );
        coda_runtime::plugins::syncBundledDirectories(
            &roots.data.join("skills"),
            Some(&bundledSkillsDir),
        );
        coda_runtime::plugins::syncBundledDirectories(
            &roots.data.join("agents"),
            Some(&bundledAgentsDir),
        );
        let workbenchSource = resolveWorkbenchSource();
        // N3-C / N3-D：桌面缺省启用原生工具注册、页面控制与对外 MCP 原生来源。
        let pageControlCore = coda_runtime::registry::control::PageControl::new();
        let pageControl = Some(pageControlCore.clone());
        let (routes, desktopHost) = coda_runtime::desktop::routesWithRegistry(
            roots.data.clone(),
            roots.bots.clone(),
            model.clone(),
            toolBridge.clone(),
            Some(assets.join("tools")),
            protected.clone(),
            appVersion.clone(),
            memory.clone(),
            mcpClients.clone(),
            plugins.clone(),
            pageControl.clone(),
        )
        .map_err(io::Error::other)?;
        if let Some(ref b) = browser {
            desktopHost.setBrowser(b.clone());
        }
        let device = Arc::new(parking_lot::RwLock::new(crate::native::savedDevice(
            &roots.data,
        )));
        let stdioCommand = layout
            .bun
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "bun".into());
        let stdioEntry = Some((
            stdioCommand,
            if cfg!(debug_assertions) {
                layout.install.join("packages/mcp/src/stdio.ts")
            } else {
                assets.join("mcp/stdio.js")
            },
        ));
        // N3-B / N3-C：桌面缺省经原生注册与 `NativeMcpSource` 提供对外 `/mcp`、独立监听与 stdio 运行信息。
        let dshToolBridge = toolBridge.clone();
        let mcp = if let Some(control) = pageControl.clone() {
            let source = coda_runtime::registry::mcpSource::NativeMcpSource::new(
                roots.data.clone(),
                roots.bots.clone(),
                Some(assets.join("tools")),
                protected.clone(),
                control.clone(),
                toolBridge,
                plugins.clone(),
                desktopHost.clone(),
            );
            let selected = device.clone();
            let host = McpHost::startWithSource(
                tauri::async_runtime::handle().inner(),
                roots.data.clone(),
                source,
                control,
                stdioEntry,
                move || *selected.read() == ExecutionDevice::Local,
            )
            .map_err(io::Error::other)?;
            Some(Arc::new(host))
        } else {
            None
        };
        let selected = device.clone();
        let inner: Arc<dyn NativeRoutes> = match &mcp {
            Some(mcp) => mcp.routes(routes.clone()),
            None => routes.clone(),
        };
        let relayAgent = Arc::new(parking_lot::Mutex::new(None));
        let upstream = Arc::new(std::sync::OnceLock::new());
        let relayControl = RelayControlToken::default();
        let dshAppVersion = appVersion.clone();
        // N4-I：桌面缺省启用原生配对、接力与 LAN TLS 数据面（跨 Bun 重启存活），Bun 侧路径仅为 Android 保留。
        let lanTlsProfile = lanTls::deriveVaultProfile(&roots.data, isolatedVaultProfile)
            .map_err(|err| io::Error::other(format!("無法初始化區網 TLS 權威：{}", err.code())))?;
        let lanTlsManager = Arc::new(LanTlsManager::new(roots.data.clone(), lanTlsProfile));
        let hostRelayAgent = account.clone().map(|a| {
            let agent = RelayAgent::new(a);
            *relayAgent.lock() = Some(agent.clone());
            agent
        });
        let mobileLink = Some(NativeLink::new(NativeLinkConfig {
            dataDir: roots.data.clone(),
            appVersion,
            settings: settings.clone(),
            account: account.clone(),
            lanTls: lanTlsManager,
            relayAgent: hostRelayAgent,
            upstream: upstream.clone(),
            device: device.clone(),
            staticRoot: assets.join("web"),
        }));
        // N4-E1：桌面缺省启用 10 条模型/媒体/用量原生路由与插件 MediaTasks 15 个持久化任务动作（唯一 `.coda/tasks.json` 写者）。
        // N4-G2：桌面端缺省由 Rust 原生接管 Bot 本体管理路由、单一注册表写者与例行任务调度器。
        let nativeBot = true;
        let mediaEngine =
            coda_runtime::media::MediaTaskEngine::new(account.clone(), providers.clone());
        let mediaService = coda_runtime::media::NativeMediaTasks::new(mediaEngine.clone());
        coda_runtime::media::installDefaultNativeMedia(mediaService.clone());
        let dshModelAuthority = model.clone();
        let controlCore = Control::new(
            roots.data.clone(),
            roots.bots.clone(),
            account.clone(),
            providers.clone(),
            model,
            mediaEngine,
            Arc::new(NativeShell {
                app: app.clone(),
                relay: relayAgent.clone(),
                plugins: plugins.clone(),
                updateInfo,
                workbenchSource,
            }),
            Arc::new(
                BunRelay::new(upstream.clone(), relayControl.clone())
                    .map_err(io::Error::other)?,
            ),
            settings.clone(),
            memory.clone(),
            Arc::new(
                BunSettings::new(upstream.clone(), relayControl.clone())
                    .map_err(io::Error::other)?,
            ),
            mcp.as_ref().map(|host| host.reconciler()),
            mcpClients.clone(),
            mobileLink.clone(),
            desktopHost.clone(),
            nativeBot,
        );
        let lyricsRoot = std::env::var("CODA_LYRICS_ROOT")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                if cfg!(debug_assertions) {
                    layout.install.join("packages/music/assets/lyrics")
                } else {
                    assets.join("lyrics")
                }
            });
        controlCore.setLyricsRoot(lyricsRoot);
        // N4-G3：桌面端缺省整体接管 19 条团队、A2A 与技能原生路由并锁定 `disabledSkills`/`a2a`/`remoteConnections` 单一写者。
        settings.enableNativeTeams();
        let dshProtected = protected.clone();
        controlCore.setTeamsConfig(coda_runtime::routes::TeamsConfig {
            bundleTools: Some(assets.join("tools")),
            protectedRoots: protected,
            vaultProfile: if cfg!(debug_assertions) {
                format!("coda.dev:{}", roots.data.display())
            } else {
                "coda".into()
            },
        });
        if let Some(ref control) = pageControl {
            controlCore.setMcpControl(control.clone());
        }
        if let Some(ref b) = browser {
            controlCore.setBrowser(b.clone());
        }
        // N4-H1 / N2-E：桌面缺省整组接管 22 条插件/节点/扩展管理路由并锁定 `toolConfigs`/`nodeConfigs`/`extConfigs` 单一写者。
        controlCore.setPluginAdminConfig(coda_runtime::routes::PluginAdminConfig {
            enabled: true,
            runtime: plugins.clone(),
            productToolsDir: Some(assets.join("tools")),
            v2BuiltinDir: Some(assets.join("toolsV2")),
            nodesDir: Some(assets.join("nodes")),
            extDir: Some(assets.join("ext")),
        });
        // N2-B2 / N4-H / N2-E：桌面缺省启用受限 v2 模块路由（绝不加载未迁移的旧 unrestricted 模块）。
        let vaultProfile = if cfg!(debug_assertions) {
            format!("coda.dev:{}", roots.data.display())
        } else {
            "coda".into()
        };
        let modules = plugins.as_ref().map(|pluginRuntime| {
            let rt = ModuleRuntime::start(
                tauri::async_runtime::handle().inner(),
                ModuleRuntimeConfig {
                    dataRoot: roots.data.clone(),
                    builtinDir: None,
                    profile: vaultProfile.clone(),
                    account: account.clone(),
                },
                pluginRuntime.clone(),
            );
            controlCore.setModules(rt.clone());
            rt
        });
        // DSH 的 MCP 桥与页面、对外 MCP 共用同一份页面控制注册表，不另建。
        let dshPageControl = pageControlCore.clone();
        let dshToolSource = coda_runtime::registry::mcpSource::NativeMcpSource::new(
            roots.data.clone(),
            roots.bots.clone(),
            Some(assets.join("tools")),
            dshProtected,
            dshPageControl,
            dshToolBridge,
            plugins.clone(),
            desktopHost.clone(),
        );
        let dshHarness = coda_runtime::dshHarness::DshHarness::new(
            coda_runtime::dshHarness::DshHarnessConfig {
                dataRoot: roots.data.clone(),
                account: account.clone(),
                providers: providers.clone(),
                modelAuthority: dshModelAuthority,
                bridgeHomes: homes,
                appVersion: dshAppVersion,
                toolSource: dshToolSource,
            },
        );
        controlCore.setDshHarness(dshHarness.clone());
        let control = ControlRoutes::new(controlCore, routes.clone(), inner);
        desktopHost.setOperationRouter(control.clone(), upstream.clone());
        if let Some(ref link) = mobileLink {
            link.attachControlRoutes(&control);
        }
        let publicRoutes: Arc<dyn NativeRoutes> = control.clone();
        let readyApp = app.clone();
        gateway.ensureStartedWith(tauri::async_runtime::handle().inner(), move |g| {
            let _ = upstream.set(g.upstream());
            g.withNativeRoutes(publicRoutes, move || *selected.read())
                .withStaticPage(assets.join("web"), move |failed| {
                    let updater = readyApp.state::<crate::update::Updater>();
                    if !updater.has_transaction() && !updater.is_recovering() {
                        let _ = window::pageReady(&readyApp, failed);
                    }
                })
        })?;
        if let Some(ref link) = mobileLink
            && *device.read() != ExecutionDevice::Remote
        {
            let link = link.clone();
            tauri::async_runtime::spawn(async move {
                link.startRuntime().await;
            });
        }
        let backgroundPlugins = plugins.as_ref().map(|pluginRuntime| {
            let devForBg = device.clone();
            let bg = BackgroundPlugins::start(
                tauri::async_runtime::handle().inner(),
                roots.data.clone(),
                vaultProfile,
                pluginRuntime.clone(),
                desktopHost.clone(),
                routes.clone(),
                settings.clone(),
                account.clone(),
                Arc::new(move || *devForBg.read() == ExecutionDevice::Local),
            );
            control.control().setBackgroundPlugins(bg.clone());
            bg
        });
        let botScheduler = nativeBot.then(|| {
            let devForSched = device.clone();
            Arc::new(BotScheduler::startWithBackground(
                tauri::async_runtime::handle().inner(),
                desktopHost.botRegistry().clone(),
                desktopHost.clone(),
                routes.clone(),
                account.clone(),
                backgroundPlugins.clone(),
                Arc::new(move || *devForSched.read() == ExecutionDevice::Local),
            ))
        });
        Ok(Self {
            routes,
            control,
            relayControl,
            device,
            settings,
            account,
            providers,
            memory,
            mcp,
            mcpClients,
            plugins,
            backgroundPlugins,
            modules,
            dshHarness,
            mobileLink,
            pageControl,
            mediaService,
            nativeBot,
            botScheduler,
            browser,
        })
    }

    pub fn privateRouter(
        &self,
        token: Arc<Zeroizing<String>>,
        bridge: Arc<ToolBridge>,
        generation: String,
    ) -> Router {
        let state = Private {
            // 私有路由随代际异步释放，不持有 MCP 句柄，停服时外壳丢弃 Native 即可同步清理。
            native: Self {
                mcp: None,
                ..self.clone()
            },
            bridge,
            generation,
        };
        let mcpControl = self.mcp.as_ref().map(|mcp| {
            mcp.controlRouter(state.bridge.clone(), state.generation.clone())
                .layer(middleware::from_fn_with_state(
                    token.clone(),
                    crate::kernel::authorize,
                ))
        });
        let router = Router::new()
            .route("/_control/native/owns", post(owns))
            .route("/_control/native/switching", post(switching))
            .route("/_control/native/execute/{*path}", any(execute))
            .route("/_control/native/media", post(nativeMediaCall))
            .route("/_control/native/a2a/verify", post(nativeA2aVerify))
            .route("/_control/native/pageControl", post(nativePageControlCall))
            .route("/_control/native/bot", post(nativeBotCall))
            .route("/_control/native/plugin/manage", post(nativePluginManageCall))
            .route("/_control/settings/mutate", post(mutateSettings))
            .route("/_control/turn/bot", post(background))
            .layer(middleware::from_fn_with_state(state.clone(), live))
            .layer(middleware::from_fn_with_state(
                token,
                crate::kernel::authorize,
            ))
            .with_state(state);
        match mcpControl {
            Some(control) => router.merge(control),
            None => router,
        }
    }
}
async fn live(State(s): State<Private>, request: Request, next: middleware::Next) -> Response {
    if !s.bridge.current().is_some_and(|g| g.id() == s.generation) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    next.run(request).await
}
async fn owns(State(s): State<Private>, Json(query): Json<Lookup>) -> Json<bool> {
    Json(
        Method::from_bytes(query.method.as_bytes())
            .is_ok_and(|m| s.native.control.ownsForBun(&m, &query.path)),
    )
}
async fn switching(State(s): State<Private>) -> StatusCode {
    *s.native.device.write() = ExecutionDevice::Switching;
    if let Some(ref link) = s.native.mobileLink {
        link.suspendRuntime().await;
    }
    StatusCode::NO_CONTENT
}
async fn background(
    State(s): State<Private>,
    Json(input): Json<coda_runtime::delegation::background::BackgroundRequest>,
) -> Response {
    if *s.native.device.read() != ExecutionDevice::Local {
        return StatusCode::CONFLICT.into_response();
    }
    s.native.routes.background(input).await
}
async fn execute(State(s): State<Private>, mut request: Request) -> Response {
    if *s.native.device.read() != ExecutionDevice::Local {
        return StatusCode::CONFLICT.into_response();
    }
    let Some(target) = request
        .uri()
        .path_and_query()
        .and_then(|v| v.as_str().strip_prefix("/_control/native/execute"))
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(uri) = target.parse::<Uri>() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if !s.native.control.ownsForBun(request.method(), uri.path()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    *request.uri_mut() = uri;
    let source = {
        let read = |key: &str| request.headers().get(key).and_then(|v| v.to_str().ok());
        let scope = read("x-coda-native-scope").filter(|s| !s.is_empty() && s.len() <= 256);
        match (read("x-coda-native-source"), scope) {
            (Some("local"), None) => RequestSource::Local,
            (Some("paired"), Some(s)) if uuid::Uuid::parse_str(s).is_ok() => {
                RequestSource::Paired(s.to_owned())
            }
            (Some("relay"), Some(s)) => RequestSource::Relay(s.to_owned()),
            _ => return StatusCode::FORBIDDEN.into_response(),
        }
    };
    request.headers_mut().remove("x-coda-vault-proxy-token");
    s.native.control.handleVerified(request, source, true).await
}

#[derive(Deserialize)]
struct NativeMediaInput {
    directory: String,
    action: String,
    #[serde(default)]
    restricted: bool,
    #[serde(default)]
    isOwner: bool,
    #[serde(default)]
    args: serde_json::Map<String, serde_json::Value>,
}

/// 桌面端 Bun 侧媒体工具的唯一写者入口：重核工作区与配对头像目录边界后统一交由 Rust `MediaTaskEngine`，确保 `.coda/tasks.json` 单一写者。
async fn nativeMediaCall(State(s): State<Private>, Json(input): Json<NativeMediaInput>) -> Response {
    if *s.native.device.read() != ExecutionDevice::Local {
        return StatusCode::CONFLICT.into_response();
    }
    let control = s.native.control.control().clone();
    let rawDir = input.directory.clone();
    let restricted = input.restricted;
    let isOwner = input.isOwner;
    let resolvedDir = match tokio::task::spawn_blocking(move || {
        control.resolveMediaDirectory(&rawDir, restricted, isOwner)
    })
    .await
    {
        Ok(Ok(dir)) => dir.to_string_lossy().into_owned(),
        Ok(Err(err)) => {
            let status = err.status.as_u16();
            let code = match status {
                400 => "INVALID_INPUT",
                403 => "FORBIDDEN",
                404 => "NOT_FOUND",
                409 => "CONFLICT",
                _ => "SERVICE_UNAVAILABLE",
            };
            return Json(serde_json::json!({
                "ok": false,
                "status": status,
                "code": code,
                "message": err.message,
            }))
            .into_response();
        }
        Err(_) => {
            return Json(serde_json::json!({
                "ok": false,
                "status": 503,
                "code": "SERVICE_UNAVAILABLE",
                "message": "服务暂时不可用，请稍后再试",
            }))
            .into_response();
        }
    };
    let requestId = input
        .args
        .get("requestId")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    match s
        .native
        .mediaService
        .callFromBun(
            &resolvedDir,
            input.restricted,
            input.isOwner,
            &input.action,
            input.args,
        )
        .await
    {
        Ok(value) => Json(serde_json::json!({ "ok": true, "value": value })).into_response(),
        Err(err) => {
            let mut body = serde_json::json!({
                "ok": false,
                "status": err.status,
                "code": err.code.as_str(),
                "message": err.message,
            });
            if err.code.as_str() == "MEDIA_TASK_NOT_CREATED"
                && let Some(rid) = requestId
            {
                body["data"] = serde_json::json!({ "requestId": rid, "taskNotCreated": true });
            }
            Json(body).into_response()
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeA2aVerifyInput {
    bearer: String,
}

/// 供桌面端 Bun `/a2a` 入站路由核验 Bearer 令牌：仅在 Rust 侧调用 OS 钥匙串常量时间比对，
/// 存储的 A2A 明文凭据绝不进入 Bun 或日志，成功时只回传 SHA-256 `userId`。
async fn nativeA2aVerify(
    State(s): State<Private>,
    Json(input): Json<NativeA2aVerifyInput>,
) -> Response {
    if *s.native.device.read() != ExecutionDevice::Local {
        return StatusCode::CONFLICT.into_response();
    }
    let vaultProfile = s.native.control.control().vaultProfile().to_owned();
    match coda_runtime::routes::teams::verifyIncomingA2aBearer(
        &s.native.settings,
        &vaultProfile,
        &input.bearer,
    )
    .await
    {
        Ok(Some(userId)) => Json(serde_json::json!({ "ok": true, "userId": userId })).into_response(),
        Ok(None) => Json(serde_json::json!({ "ok": false })).into_response(),
        Err(message) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "ok": false, "message": message })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NativePageControlInput {
    action: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    directory: Option<String>,
    #[serde(default)]
    connectionId: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    args: serde_json::Value,
}

/// N3-C P2 ①：桌面端页面控制连接只注册在 Rust `PageControl`，Bun 侧 A2A 与插件构建器经此私有入口转调。
async fn nativePageControlCall(
    State(s): State<Private>,
    Json(input): Json<NativePageControlInput>,
) -> Response {
    let Some(pageControl) = s.native.pageControl.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if *s.native.device.read() != ExecutionDevice::Local {
        return StatusCode::CONFLICT.into_response();
    }
    let result: Result<serde_json::Value, String> = match input.action.as_str() {
        "listConnections" => Ok(serde_json::Value::Array(pageControl.listConnections())),
        "getConnection" => pageControl
            .getConnection(input.id.as_deref(), input.directory.as_deref())
            .map(|opt| {
                opt.map(|c| {
                    serde_json::json!({
                        "id": c.id,
                        "state": c.state,
                    })
                })
                .unwrap_or(serde_json::Value::Null)
            }),
        "callControl" => {
            let Some(connectionId) = input.connectionId.as_deref() else {
                return Json(serde_json::json!({ "ok": false, "message": "缺少 connectionId" }))
                    .into_response();
            };
            let Some(name) = input.name.as_deref() else {
                return Json(serde_json::json!({ "ok": false, "message": "缺少 name" }))
                    .into_response();
            };
            pageControl
                .callControlSimple(
                    connectionId,
                    name,
                    if input.args.is_null() {
                        serde_json::json!({})
                    } else {
                        input.args
                    },
                    input.directory.as_deref(),
                )
                .await
        }
        other => Err(format!("不支持的页面控制动作：{other}")),
    };
    match result {
        Ok(value) => Json(serde_json::json!({ "ok": true, "value": value })).into_response(),
        Err(message) => Json(serde_json::json!({ "ok": false, "message": message })).into_response(),
    }
}

#[derive(Deserialize)]
struct NativeBotInput {
    action: String,
    #[serde(default)]
    args: serde_json::Map<String, serde_json::Value>,
}

/// Bun 侧过渡工具在原生 Bot 启用时经此私有通道向 Rust 唯一写者读写 `bots.json` 与头像，
/// 保证桌面端绝不双写 `bots.json` 或 `assets/avatars/*`。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NativePluginManageInput {
    name: String,
    action: String,
    #[serde(default)]
    input: serde_json::Map<String, serde_json::Value>,
}

async fn nativePluginManageCall(
    State(s): State<Private>,
    Json(req): Json<NativePluginManageInput>,
) -> Response {
    let Some(bg) = s.native.backgroundPlugins.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if *s.native.device.read() != ExecutionDevice::Local {
        return StatusCode::CONFLICT.into_response();
    }
    if !matches!(req.name.as_str(), "mailbox" | "qqOfficial" | "fishPet") {
        return Json(serde_json::json!({
            "ok": false,
            "status": 400,
            "code": "INVALID_INPUT",
            "message": "仅支持后台插件管理转发",
        }))
        .into_response();
    }
    match bg.manage(&req.name, &req.action, req.input).await {
        Ok(value) => Json(serde_json::json!({ "ok": true, "value": value })).into_response(),
        Err(err) => Json(serde_json::json!({
            "ok": false,
            "status": err.status,
            "code": err.code.as_str(),
            "message": err.message,
        }))
        .into_response(),
    }
}

async fn nativeBotCall(State(s): State<Private>, Json(input): Json<NativeBotInput>) -> Response {
    if !s.native.nativeBot {
        return StatusCode::NOT_FOUND.into_response();
    }
    if *s.native.device.read() != ExecutionDevice::Local {
        return StatusCode::CONFLICT.into_response();
    }
    match coda_runtime::routes::bot::handlePrivateControl(
        s.native.control.control(),
        &input.action,
        &input.args,
    )
    .await
    {
        Ok(value) => Json(serde_json::json!({ "ok": true, "value": value })).into_response(),
        Err(err) => {
            let mut body = serde_json::json!({
                "ok": false,
                "status": err.status.as_u16(),
                "message": err.message,
            });
            if let Some(code) = err.code {
                body["code"] = serde_json::json!(code);
            }
            Json(body).into_response()
        }
    }
}

/// Bun 过渡期通过 `utils/conf` 写入非 `settings` 顶层键的唯一入口；所有落盘均在 Rust `WriteQueue` 内完成。
async fn mutateSettings(State(s): State<Private>, request: Request) -> Response {
    let Ok(bytes) = axum::body::to_bytes(request.into_body(), 16 * 1024 * 1024).await else {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(serde_json::json!({"ok": false, "message": "请求正文过大"})),
        )
            .into_response();
    };
    let Ok(op) = serde_json::from_slice::<MutateOp>(&bytes) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"ok": false, "code": "EINVAL", "message": "参数错误"})),
        )
            .into_response();
    };
    let store = s.native.settings.clone();
    match tokio::task::spawn_blocking(move || store.mutate(op)).await {
        Ok(Ok(())) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Ok(Err(error)) => {
            let status =
                StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            let message = if status.is_server_error() {
                "服务暂时不可用，请稍后再试"
            } else {
                &error.message
            };
            (
                status,
                Json(serde_json::json!({"ok": false, "code": error.code, "message": message})),
            )
                .into_response()
        }
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"ok": false, "message": "服务暂时不可用，请稍后再试"})),
        )
            .into_response(),
    }
}
