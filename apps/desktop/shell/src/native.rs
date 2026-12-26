#![allow(non_snake_case, non_upper_case_globals)]
use crate::{autoStart, layout::Layout, window};
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, DesktopAccountConfig, RelayAgent},
    gateway::{ExecutionDevice, NativeRoutes},
    lanTls::{self as lanTls, LanTlsManager},
    offlineProviders::OfflineProviderStore,
    supervisor::runtime::GatewayHost,
};
#[cfg(feature = "product-bot")]
use coda_runtime::plugins::BackgroundPlugins;
use coda_runtime::{
    dispatch::NativeDispatch,
    mcpServer::McpHost,
    plugins::{NativeServicesConfig, PluginRuntime, PluginRuntimeConfig, PluginServices},
    routes::{
        AutoStartStatus, BotScheduler, Control, ControlRoutes, LocalUpdateInfo, ModuleWindowInfo,
        ModuleWindowOpen, MusicPulseFrame, NativeLink, NativeLinkConfig, RemoteClient,
        RemoteClientConfig, SettingsStore, Shell, UpdateFault, UpdateProgressEvent, UpdateTarget,
        WorkbenchSource,
    },
};
use std::io;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

const defaultAccountOrigin: &str = "https://auth.codabot.app";
const defaultGatewayOrigin: &str = "https://gateway.codabot.app";
const defaultWorkbenchOrigin: &str = "https://web.codabot.app";

pub(crate) fn currentAppProduct() -> &'static str {
    match option_env!("CODA_APP_PRODUCT")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some("work") => "work",
        Some("harness") => "harness",
        Some("science") => "science",
        Some("bot") => "bot",
        _ if cfg!(feature = "product-work") && !cfg!(feature = "product-bot") => "work",
        _ if cfg!(feature = "product-harness") && !cfg!(feature = "product-bot") => "harness",
        _ if cfg!(feature = "product-science") && !cfg!(feature = "product-bot") => "science",
        _ => "bot",
    }
}

pub(crate) fn currentAppIdentifier() -> String {
    if let Some(id) = option_env!("CODA_APP_IDENTIFIER")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return id.to_owned();
    }
    coda_core::update::AppTarget::forProduct(currentAppProduct())
        .map(|app| app.identifier().to_owned())
        .unwrap_or_else(|_| "local.coda.desktop".to_owned())
}

pub(crate) fn currentAppName() -> &'static str {
    match currentAppProduct() {
        "work" => "Coda for Work",
        "harness" => "Coda Harness",
        "science" => "Coda for Science",
        _ => "Coda Bot",
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn linuxPkgSlug() -> &'static str {
    match currentAppProduct() {
        "work" => "coda-work",
        "harness" => "coda-harness",
        "science" => "coda-science",
        _ => "coda-bot",
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn linuxOptDirName() -> &'static str {
    match currentAppProduct() {
        "work" => "CodaForWork",
        "harness" => "CodaHarness",
        "science" => "CodaForScience",
        _ => "codaBot",
    }
}

/// 为当前桌面应用实例 + 数据目录派生稳定的首选回环端口（`[44200, 48199]`），
/// 使 WebView 的 `IndexedDB` 与 `localStorage` 跨重启复用同一 origin；
/// 隔离冒烟检查模式返回 `0` 以避免与日常实例冲突。
fn preferredLoopbackPort(dataDir: &Path) -> u16 {
    if crate::desktop::isSmoke() {
        return 0;
    }
    const portBase: u16 = 44_200;
    const portSpan: u64 = 4_000;
    let seed = format!("{}|{}", currentAppIdentifier(), dataDir.display());
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in seed.as_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    portBase + (hash % portSpan) as u16
}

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

pub struct Native {
    pub routes: Arc<NativeDispatch>,
    /// 账号、供应商、接力控制与工作区占用的原生入口，包在对话分派外面。
    pub control: Arc<ControlRoutes>,
    _mcp: Option<Arc<McpHost>>,
    pub plugins: Option<Arc<PluginRuntime>>,
    /// N2-B2 / N2-E：原生插件后台实例协调器（`mailbox` / `qqOfficial` / `fishPet`，仅 `product-bot` 启用）。
    #[cfg(feature = "product-bot")]
    pub backgroundPlugins: Option<Arc<BackgroundPlugins>>,
    /// N3-A / N4-H2：外部 MCP 客户端（桌面缺省装配）。
    pub mcpClients: Option<Arc<coda_runtime::mcpClient::McpClients>>,
    /// N4-I：桌面缺省由 Rust 单一 owner 持有配对、接力与 LAN TLS 数据面。
    pub mobileLink: Option<Arc<NativeLink>>,
    /// 桌面作为客户端连接另一台电脑的原生代理与连接状态管理器。
    pub remoteClient: Arc<RemoteClient>,
    pub botScheduler: Option<Arc<BotScheduler>>,
    /// N2-C / N4-H2 / N2-E 共享的原生浏览器执行器（桌面缺省装配）。
    pub browser: Option<Arc<coda_runtime::executors::browser::NativeBrowserBridge>>,
}

impl Native {
    pub fn isRemote(&self) -> bool {
        self.remoteClient.isRemote()
    }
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

#[cfg(target_os = "linux")]
fn detectLinuxPackageFormat() -> String {
    let fromEnv = std::env::var("CODA_LINUX_PACKAGE_FORMAT")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !fromEnv.is_empty() {
        return fromEnv;
    }
    if let Ok(exe) = std::env::current_exe() {
        let optPrefix = PathBuf::from("/opt").join(linuxOptDirName());
        if exe.starts_with(&optPrefix) {
            let wrapper = PathBuf::from("/usr/bin").join(linuxPkgSlug());
            if let Ok(mut file) = std::fs::File::open(wrapper) {
                use std::io::Read;
                let mut buf = [0u8; 512];
                if let Ok(n) = file.read(&mut buf) {
                    let head = String::from_utf8_lossy(&buf[..n]);
                    for line in head.lines() {
                        let trimmed = line.trim();
                        if let Some(rest) = trimmed
                            .strip_prefix("export CODA_LINUX_PACKAGE_FORMAT=")
                            .or_else(|| trimmed.strip_prefix("CODA_LINUX_PACKAGE_FORMAT="))
                        {
                            let val = rest.trim().trim_matches(['"', '\'']).to_ascii_lowercase();
                            if matches!(val.as_str(), "rpm" | "deb" | "flatpak") {
                                return val;
                            }
                        }
                    }
                }
            }
        }
    }
    String::new()
}

#[cfg(target_os = "linux")]
fn linuxInstallerUrl() -> String {
    if cfg!(target_arch = "x86_64") {
        let format = detectLinuxPackageFormat();
        let flatpak = std::env::var_os("FLATPAK_ID").is_some_and(|v| !v.is_empty());
        let product = currentAppProduct();
        let mut params = Vec::new();
        if product != "bot" {
            params.push(format!("product={product}"));
        }
        if flatpak || format == "flatpak" {
            params.push("format=flatpak".to_owned());
        } else if format == "rpm" {
            params.push("format=rpm".to_owned());
        }
        if params.is_empty() {
            "https://codabot.app/download/linuxX64".to_owned()
        } else {
            format!("https://codabot.app/download/linuxX64?{}", params.join("&"))
        }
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
            identifier: format!("{}.dev", currentAppIdentifier()),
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
    let defaultIdentifier = currentAppIdentifier();
    let identifier = readStr("identifier", &defaultIdentifier);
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
    #[cfg(target_os = "linux")]
    let downloadUrl = manualUpdate.then(linuxInstallerUrl);
    #[cfg(not(target_os = "linux"))]
    let downloadUrl = None;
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

fn resolveModuleSource(
    baked: Option<&str>,
    envName: &str,
    defaultBundledInDebug: bool,
) -> WorkbenchSource {
    if cfg!(debug_assertions) {
        match std::env::var(envName).ok().as_deref().map(str::trim) {
            Some("installed") => return WorkbenchSource::Installed,
            Some("disabled") => return WorkbenchSource::Unavailable,
            Some("bundled") => return WorkbenchSource::Bundled,
            _ => {}
        }
    }
    match baked.map(str::trim) {
        Some("bundled") => WorkbenchSource::Bundled,
        Some("disabled") => WorkbenchSource::Unavailable,
        Some("installed") => WorkbenchSource::Installed,
        _ if cfg!(debug_assertions) && defaultBundledInDebug => WorkbenchSource::Bundled,
        _ => WorkbenchSource::Installed,
    }
}

struct NativeShell {
    app: AppHandle,
    relay: Arc<parking_lot::Mutex<Option<Arc<RelayAgent>>>>,
    plugins: Option<Arc<PluginRuntime>>,
    #[cfg(feature = "product-bot")]
    backgroundPlugins: Arc<parking_lot::Mutex<Option<Arc<BackgroundPlugins>>>>,
    updateInfo: LocalUpdateInfo,
    workbenchSource: WorkbenchSource,
    harnessSource: WorkbenchSource,
    scienceSource: WorkbenchSource,
    autoStartSpec: autoStart::AutoStartSpec,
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
        #[cfg(feature = "product-bot")]
        {
            let bg = self.backgroundPlugins.lock().clone();
            if let Some(bg) = bg {
                bg.onAccountChanged().await;
            }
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
        #[cfg(target_os = "linux")]
        {
            crate::clipboard::readText(&self.app).await
        }
        #[cfg(not(target_os = "linux"))]
        {
            tokio::task::spawn_blocking(crate::clipboard::readText)
                .await
                .map_err(|e| e.to_string())?
        }
    }
    async fn writeClipboardText(&self, text: String) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            crate::clipboard::writeText(&self.app, text).await
        }
        #[cfg(not(target_os = "linux"))]
        {
            tokio::task::spawn_blocking(move || crate::clipboard::writeText(&text))
                .await
                .map_err(|e| e.to_string())?
        }
    }
    async fn readClipboardImage(&self) -> Result<Option<Vec<u8>>, String> {
        #[cfg(target_os = "linux")]
        {
            crate::clipboard::readImage(&self.app).await
        }
        #[cfg(not(target_os = "linux"))]
        {
            // ACT: Tauri 外壳在 macOS / Windows 暂未启用 arboard 的 image-data，与 clipboard.rs 保持一致。
            Ok(None)
        }
    }
    async fn writeClipboardImage(&self, png: Vec<u8>) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            crate::clipboard::writeImage(&self.app, png).await
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = png;
            // ACT: Tauri 外壳在 macOS / Windows 暂未启用 arboard 的 image-data，与 clipboard.rs 保持一致。
            Err("当前版本不支持写入图片到系统剪贴板".to_owned())
        }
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
    #[cfg(any(target_os = "macos", windows))]
    async fn startFileDrag(&self, paths: Vec<PathBuf>) -> Result<(), String> {
        crate::fileDrag::start(&self.app, paths).await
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
    fn harnessSource(&self) -> WorkbenchSource {
        self.harnessSource
    }
    fn scienceSource(&self) -> WorkbenchSource {
        self.scienceSource
    }
    fn setRemoteMode(&self, remote: bool) {
        let navigation = self.app.state::<window::Navigation>();
        let changed = navigation.remote() != remote;
        navigation.set_remote(remote);
        if changed {
            window::closeModuleWindows(&self.app);
        }
    }
    async fn openModuleWindow(&self, request: ModuleWindowOpen) -> Result<(), String> {
        let app = self.app.clone();
        tokio::task::spawn_blocking(move || window::openModuleWindow(&app, &request))
            .await
            .map_err(|e| e.to_string())?
    }
    #[cfg(feature = "product-bot")]
    fn showDeviceScreen(
        &self,
        bounds: Option<coda_device_screen::protocol::Rect>,
    ) -> Result<(), String> {
        window::showDeviceScreen(&self.app, bounds)
    }
    #[cfg(feature = "product-bot")]
    fn quitApp(&self) {
        self.app.exit(0);
    }
    fn focusModuleWindow(&self, module: &str) -> Result<(), String> {
        window::focusModuleWindow(&self.app, module)
    }
    fn closeModuleWindow(&self, module: &str) -> Result<(), String> {
        window::closeModuleWindow(&self.app, module)
    }
    fn holdModuleWindowClose(&self, module: &str, hold: bool) -> Result<(), String> {
        window::holdModuleWindowClose(&self.app, module, hold);
        Ok(())
    }
    fn listModuleWindows(&self) -> Vec<ModuleWindowInfo> {
        window::listModuleWindows(&self.app)
    }
    fn postWindowMessage(&self, target: &str, message: serde_json::Value) -> Result<(), String> {
        window::postWindowMessage(&self.app, target, &message)
    }
    #[cfg(target_os = "macos")]
    async fn notificationPermission(&self, request: bool) -> Result<&'static str, String> {
        window::notify::permission(&self.app, request).await
    }
    #[cfg(target_os = "macos")]
    async fn showNotification(
        &self,
        title: String,
        body: Option<String>,
        silent: bool,
    ) -> Result<(), String> {
        window::notify::show(&self.app, title, body, silent).await
    }
    async fn autoStartStatus(&self) -> Result<AutoStartStatus, String> {
        let spec = self.autoStartSpec.clone();
        let state = tokio::task::spawn_blocking(move || autoStart::status(&spec))
            .await
            .map_err(|e| e.to_string())??;
        Ok(AutoStartStatus {
            supported: state.supported,
            enabled: state.enabled,
            startHidden: state.startHidden,
        })
    }
    async fn setAutoStart(
        &self,
        enabled: bool,
        startHidden: bool,
    ) -> Result<AutoStartStatus, String> {
        let spec = self.autoStartSpec.clone();
        let state =
            tokio::task::spawn_blocking(move || autoStart::apply(&spec, enabled, startHidden))
                .await
                .map_err(|e| e.to_string())??;
        Ok(AutoStartStatus {
            supported: state.supported,
            enabled: state.enabled,
            startHidden: state.startHidden,
        })
    }
}

/// 正式版 Coda Bot 首次启动（`settings.deviceLink.autoStart` 尚未记录）时默认开启开机自动启动；
/// 开发态、隔离测试、显式 `CODA_DATA_DIR` 覆盖、独立 App 与 macOS `AppTranslocation` 临时路径均跳过，
/// 用户在应用内关闭（记录 `false`）或在系统设置手动停用（保留既有记录）后不再重新开启。
fn ensureDefaultAutoStart(
    settings: &SettingsStore,
    spec: &autoStart::AutoStartSpec,
    appProduct: &str,
    isolatedVaultProfile: bool,
) {
    if cfg!(debug_assertions)
        || spec.isDev
        || spec.isSmoke
        || isolatedVaultProfile
        || appProduct != "bot"
    {
        return;
    }
    #[cfg(target_os = "macos")]
    if std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(|s| s.contains("/AppTranslocation/")))
        .unwrap_or(false)
    {
        return;
    }
    // 只在设置队列内初始化确实缺失的字段。已有选择、未知格式和其他设备设置都原样保留。
    let mut created = false;
    let writeResult = settings.updateIf(|root| {
        let Some(settings) = root
            .entry("settings")
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
        else {
            return Ok(((), false));
        };
        let Some(link) = settings
            .entry("deviceLink")
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
        else {
            return Ok(((), false));
        };
        if link.contains_key("autoStart") {
            return Ok(((), false));
        }
        let savedHidden = match link.get("startHidden") {
            Some(serde_json::Value::Bool(value)) => Some(*value),
            Some(_) => return Ok(((), false)),
            None => None,
        };
        let previous = match autoStart::status(spec) {
            Ok(state) if state.supported => state,
            Ok(_) => return Ok(((), false)),
            Err(err) => {
                tracing::warn!("无法读取开机自启状态，跳过默认开启：{err}");
                return Ok(((), false));
            }
        };
        let hidden = savedHidden.unwrap_or(previous.startHidden);
        match autoStart::apply(spec, true, hidden) {
            Ok(state) if state.enabled => created = !previous.enabled,
            Ok(_) => return Ok(((), false)),
            Err(err) => {
                tracing::warn!("首次启动默认开启开机自启失败：{err}");
                return Ok(((), false));
            }
        }
        link.insert("autoStart".into(), true.into());
        link.insert("startHidden".into(), hidden.into());
        Ok(((), true))
    });
    if let Err(err) = writeResult {
        tracing::warn!("初始化开机自启设置失败：{}", err.message);
        if created && let Err(err) = autoStart::apply(spec, false, false) {
            tracing::warn!("回滚新建的开机自启项失败：{err}");
        }
    }
}

impl Native {
    pub fn start(
        app: &AppHandle,
        layout: &Layout,
        gateway: &mut GatewayHost,
    ) -> io::Result<Self> {
        let appProduct = currentAppProduct();
        let appName = currentAppName();
        let _ = coda_core::lease::setAppName(appName);
        let standaloneApp = appProduct != "bot";
        let (roots, _, isolatedVaultProfile) = layout.resolve_data_roots()?;
        let isolatedVaultProfile = isolatedVaultProfile || standaloneApp;
        std::fs::create_dir_all(&roots.data)?;
        let vaultProfile = if cfg!(debug_assertions) {
            if standaloneApp {
                format!("{}.dev:{}", currentAppIdentifier(), roots.data.display())
            } else {
                format!("coda.dev:{}", roots.data.display())
            }
        } else if standaloneApp {
            currentAppIdentifier()
        } else {
            "coda".into()
        };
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
            .withUsageDir(roots.data.clone())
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
        // N3-A / N4-H2：桌面缺省启用原生外部 MCP 客户端与 13 条 `/api/mcp/*` 原生管理/页面控制路由。
        let mcpClients = Some(coda_runtime::mcpClient::McpClients::new(
            roots.data.clone(),
            home.clone(),
        ));
        // N2-E：桌面缺省启用原生插件宿主、服务桥、浏览器/ffmpeg/ASR 执行器、后台实例、受限 v2 模块路由与插件管理路由，
        // 并停用 v1 工具插件。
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
                bundleTools: None,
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
        // 插件、对话工具和 HTTP 路由共享当前宿主的媒体引擎，先于 MCP 监听装配。
        let mediaEngine =
            coda_runtime::media::MediaTaskEngine::new(account.clone(), providers.clone());
        let mediaService = coda_runtime::media::NativeMediaTasks::new(
            mediaEngine.clone(),
            Some((roots.data.clone(), settings.clone())),
        );
        let plugins = {
            let mut services = PluginServices::native(NativeServicesConfig {
                dataRoot: roots.data.clone(),
                account: account.clone(),
                providers: Some(providers.clone()),
                model: model.clone(),
                media: Some(mediaService.clone()),
                overlay: Some(Arc::new(crate::overlay::TauriOverlay::new(app.clone()))),
                profile: vaultProfile.clone(),
            })
            .withFfmpeg(ffmpegBridge)
            .withAsr(asrBridge);
            if let Some(ref b) = browser {
                services = services.withBrowser(b.clone());
            }
            coda_runtime::builtinTools::migrateLegacyWorkspaceToolToFiles(&roots.data, &roots.bots);
            let rt = PluginRuntime::new(
                PluginRuntimeConfig {
                    builtins: coda_runtime::builtinTools::catalog,
                    installDir: roots.data.join("toolsV2"),
                    productBundle: None,
                    builtinDir: None,
                    dataRoot: roots.data.clone(),
                },
                services,
            );
            rt.setProtectedRoots(roots.bots.clone(), protected.clone());
            Some(rt)
        };
        let updateInfo = loadLocalUpdateInfo(app, layout, &appVersion);
        // N5-B 前置：随包内置节点、扩展、技能与团队由 Rust 宿主启动时同步，独立 App 按产品档跳过无关目录。
        let pluginRevision = (!updateInfo.hash.is_empty()).then_some(updateInfo.hash.as_str());
        let syncWorkAssets = cfg!(feature = "product-bot") || cfg!(feature = "product-work");
        let syncSkills =
            cfg!(feature = "product-bot") || cfg!(feature = "product-work") || cfg!(feature = "product-harness");
        if syncWorkAssets {
            let bundledNodesDir = assets.join("nodes");
            let bundledExtDir = assets.join("ext");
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
                &roots.data.join("agents"),
                Some(&bundledAgentsDir),
            );
        }
        if syncSkills {
            let bundledSkillsDir = if cfg!(debug_assertions) {
                layout.install.join("packages/skills")
            } else {
                assets.join("skills")
            };
            coda_runtime::plugins::syncBundledDirectories(
                &roots.data.join("skills"),
                Some(&bundledSkillsDir),
            );
        }
        let appProduct = currentAppProduct();
        let workbenchSource = resolveModuleSource(
            option_env!("CODA_WEB_WORKBENCH"),
            "CODA_WEB_WORKBENCH",
            matches!(appProduct, "bot" | "work"),
        );
        let harnessSource = resolveModuleSource(
            option_env!("CODA_WEB_HARNESS"),
            "CODA_WEB_HARNESS",
            matches!(appProduct, "bot" | "harness"),
        );
        let scienceSource = resolveModuleSource(
            option_env!("CODA_WEB_SCIENCE"),
            "CODA_WEB_SCIENCE",
            matches!(appProduct, "bot" | "science"),
        );
        // N3-C / N3-D：桌面缺省启用原生工具注册、页面控制与对外 MCP 原生来源。
        let pageControlCore = coda_runtime::registry::control::PageControl::new();
        let pageControl = Some(pageControlCore.clone());
        let (routes, desktopHost) = coda_runtime::desktop::routesWithRegistry(
            roots.data.clone(),
            roots.bots.clone(),
            model.clone(),
            None,
            protected.clone(),
            appVersion.clone(),
            memory.clone(),
            mcpClients.clone(),
            plugins.clone(),
            pageControl.clone(),
            Some(mediaService),
        )
        .map_err(io::Error::other)?;
        desktopHost.setVaultProfile(vaultProfile.clone());
        if let Some(ref b) = browser {
            desktopHost.setBrowser(b.clone());
        }
        let device = Arc::new(parking_lot::RwLock::new(ExecutionDevice::Local));
        let relayAgent = Arc::new(parking_lot::Mutex::new(None));
        #[cfg(feature = "product-bot")]
        let backgroundSlot = Arc::new(parking_lot::Mutex::new(None));
        // N4-I：桌面缺省启用原生配对、接力与 LAN TLS 数据面（寿命绑定单 Rust 宿主）。
        let lanTlsProfile = lanTls::deriveVaultProfile(&roots.data, isolatedVaultProfile)
            .map_err(|err| io::Error::other(format!("無法初始化區網 TLS 權威：{}", err.code())))?;
        let lanTlsManager = Arc::new(LanTlsManager::new(roots.data.clone(), lanTlsProfile.clone()));
        let hostRelayAgent = account.clone().map(|a| {
            let agent = RelayAgent::new(a);
            *relayAgent.lock() = Some(agent.clone());
            agent
        });
        let remoteAppVersion = appVersion.clone();
        let mobileLink = Some(NativeLink::new(NativeLinkConfig {
            dataDir: roots.data.clone(),
            appVersion,
            settings: settings.clone(),
            account: account.clone(),
            lanTls: lanTlsManager,
            relayAgent: hostRelayAgent,
            device: device.clone(),
            staticRoot: assets.join("web"),
        }));
        let autoStartSpec = autoStart::AutoStartSpec {
            identifier: app.config().identifier.clone(),
            appName: appName.to_owned(),
            installDir: layout.install.clone(),
            isDev: cfg!(debug_assertions),
            isSmoke: crate::desktop::isSmoke(),
        };
        ensureDefaultAutoStart(&settings, &autoStartSpec, appProduct, isolatedVaultProfile);
        let shell: Arc<dyn Shell> = Arc::new(NativeShell {
            app: app.clone(),
            relay: relayAgent.clone(),
            plugins: plugins.clone(),
            #[cfg(feature = "product-bot")]
            backgroundPlugins: backgroundSlot.clone(),
            updateInfo,
            workbenchSource,
            harnessSource,
            scienceSource,
            autoStartSpec,
        });
        // 先于 McpHost 恢复已保存的客户端连接并确定 `device` 初值，避免恢复为远端连接时本机 MCP 被短暂拉起或写运行文件。
        let remoteClient = RemoteClient::open(RemoteClientConfig {
            dataDir: roots.data.clone(),
            vaultProfile: lanTlsProfile,
            appVersion: remoteAppVersion,
            settings: settings.clone(),
            account: account.clone(),
            mobileLink: mobileLink.clone(),
            device: device.clone(),
            shell: shell.clone(),
            deviceName: None,
            deviceUniqueId: None,
            mobileRestart: false,
            busyCheck: None,
        })?;
        // N3-B / N3-C / N5-B：桌面缺省经原生注册与 `NativeMcpSource` 提供对外 `/mcp`、独立监听与原生 stdio 桥接；
        // stdio 入口指向当前可执行文件的隐藏工作模式（`--coda-mcp-stdio`），不再依赖 Bun 与 `mcp/stdio.js`。
        let mcp = if let Some((source, control)) = desktopHost.mcpSource() {
            let selected = device.clone();
            let host = McpHost::startWithSource(
                tauri::async_runtime::handle().inner(),
                roots.data.clone(),
                source,
                control,
                coda_runtime::mcpServer::StdioEntry::currentExe(),
                move || *selected.read() == ExecutionDevice::Local,
            )
            .map_err(io::Error::other)?;
            Some(Arc::new(host))
        } else {
            None
        };
        if let Some(ref host) = mcp {
            remoteClient.setMcpServer(host.reconciler());
        }
        let selected = device.clone();
        let inner: Arc<dyn NativeRoutes> = match &mcp {
            Some(mcp) => mcp.routes(routes.clone()),
            None => routes.clone(),
        };
        // N4-G2：Coda Bot 档由 Rust 原生接管 Bot 本体管理路由与例行任务调度器；独立 App 不启用。
        let nativeBot = cfg!(feature = "product-bot");
        let controlCore = Control::new(
            roots.data.clone(),
            roots.bots.clone(),
            account.clone(),
            providers.clone(),
            model,
            mediaEngine,
            shell,
            settings.clone(),
            memory,
            mcp.as_ref().map(|host| host.reconciler()),
            mcpClients.clone(),
            mobileLink.clone(),
            desktopHost.clone(),
            nativeBot,
        );
        controlCore.setTurns(routes.turns().clone());
        controlCore.setRemoteClient(remoteClient.clone());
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
        let systemOcrBin = if cfg!(debug_assertions) {
            assets.join("desktop/native/systemOcr")
        } else {
            assets.join("systemOcr")
        };
        controlCore.setSystemOcrBin(systemOcrBin);
        // N4-G3：桌面端缺省整体接管 19 条团队、A2A 与技能原生路由。
        controlCore.setTeamsConfig(coda_runtime::routes::TeamsConfig {
            bundleTools: None,
            protectedRoots: protected,
            vaultProfile: vaultProfile.clone(),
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
            productToolsDir: None,
            v2BuiltinDir: None,
            nodesDir: syncWorkAssets.then(|| assets.join("nodes")),
            extDir: syncWorkAssets.then(|| assets.join("ext")),
        });
        let control = ControlRoutes::new(controlCore, routes.clone(), inner);
        desktopHost.setOperationRouter(control.clone());
        if let Some(ref link) = mobileLink {
            link.attachControlRoutes(&control);
        }
        let publicRoutes: Arc<dyn NativeRoutes> = control.clone();
        let preferredPort = preferredLoopbackPort(&roots.data);
        let gatewayPort = gateway.ensureStartedWithPreferredPort(
            tauri::async_runtime::handle().inner(),
            preferredPort,
            move |g| {
                g.withNativeRoutes(publicRoutes, move || *selected.read())
                    .withStaticPage(assets.join("web"))
            },
        )?;
        remoteClient.setLocalGatewayPort(gatewayPort);
        // 已启用时随应用启动，等待设备连入。
        #[cfg(feature = "product-bot")]
        control.control().deviceScreen();
        remoteClient.startHeartbeat(tauri::async_runtime::handle().inner());
        #[cfg(debug_assertions)]
        if let Some(vitePort) = std::env::var("CODA_DEV_VITE_PORT")
            .ok()
            .and_then(|raw| raw.trim().parse::<u16>().ok())
            .filter(|&p| p > 0)
        {
            gateway.attachUpstream(vitePort)?;
        }
        if let Some(ref link) = mobileLink {
            let link = link.clone();
            tauri::async_runtime::spawn(async move {
                link.startRuntime().await;
            });
        }
        #[cfg(feature = "product-bot")]
        let backgroundPlugins = nativeBot
            .then(|| {
                plugins.as_ref().map(|pluginRuntime| {
                    let devForBg = device.clone();
                    let bg = BackgroundPlugins::start(
                        tauri::async_runtime::handle().inner(),
                        roots.data.clone(),
                        vaultProfile,
                        pluginRuntime.clone(),
                        desktopHost.clone(),
                        routes.clone(),
                        BotScheduler::routineResumer(&desktopHost, account.clone()),
                        settings.clone(),
                        account.clone(),
                        Arc::new(move || *devForBg.read() == ExecutionDevice::Local),
                    );
                    control.control().setBackgroundPlugins(bg.clone());
                    *backgroundSlot.lock() = Some(bg.clone());
                    bg
                })
            })
            .flatten();
        let botScheduler = nativeBot.then(|| {
            let devForSched = device.clone();
            #[cfg(feature = "product-bot")]
            {
                Arc::new(BotScheduler::startWithBackground(
                    tauri::async_runtime::handle().inner(),
                    desktopHost.botRegistry().clone(),
                    desktopHost.clone(),
                    routes.clone(),
                    account.clone(),
                    backgroundPlugins.clone(),
                    Arc::new(move || *devForSched.read() == ExecutionDevice::Local),
                ))
            }
            #[cfg(not(feature = "product-bot"))]
            {
                Arc::new(BotScheduler::start(
                    tauri::async_runtime::handle().inner(),
                    desktopHost.botRegistry().clone(),
                    desktopHost.clone(),
                    routes.clone(),
                    account.clone(),
                    Arc::new(move || *devForSched.read() == ExecutionDevice::Local),
                ))
            }
        });
        Ok(Self {
            routes,
            control,
            _mcp: mcp,
            mcpClients,
            plugins,
            #[cfg(feature = "product-bot")]
            backgroundPlugins,
            mobileLink,
            remoteClient,
            botScheduler,
            browser,
        })
    }
}
