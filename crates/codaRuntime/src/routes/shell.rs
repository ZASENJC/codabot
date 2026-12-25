//! 桌面外壳能力抽象（N4-A/C）。由 Tauri 外壳的 `NativeShell` 直接实现，不经 Bun。
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};
use tokio::sync::broadcast;

/// 桌面更新的本地构建与通道信息。
#[derive(Clone, Debug)]
pub struct LocalUpdateInfo {
    pub identifier: String,
    pub version: String,
    pub channel: String,
    pub hash: String,
    pub officialUrl: String,
    pub githubUrl: String,
    pub manualUpdate: bool,
    pub unavailable: bool,
    pub downloadUrl: Option<String>,
}

/// 外壳更新助手返回的目标版本信息。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTarget {
    pub version: String,
    pub hash: String,
    pub tarSha256: String,
    pub updateAvailable: bool,
    pub updateReady: bool,
}

/// 更新下载进度事件。
#[derive(Clone, Debug)]
pub enum UpdateProgressEvent {
    Downloading { received: u64, total: Option<u64> },
    Preparing,
}

/// 更新调用错误（保留 status 与 localFailure 语义，供多源回退判定）。
#[derive(Clone, Debug)]
pub struct UpdateFault {
    pub message: String,
    pub status: u16,
    pub localFailure: bool,
}

impl UpdateFault {
    pub fn local(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status: 409,
            localFailure: true,
        }
    }
}

/// 音乐律动帧（对应 `@coda/contracts/desktop` 的 `MusicPulseFrame`）。
#[derive(Clone, Debug, Serialize)]
pub struct MusicPulseFrame {
    pub bands: Vec<f32>,
    pub beat: bool,
    pub playing: bool,
}

/// 外壳工作台来源模式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkbenchSource {
    Bundled,
    Installed,
    Unavailable,
}

impl WorkbenchSource {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Bundled => "bundled",
            Self::Installed => "installed",
            Self::Unavailable => "unavailable",
        }
    }
}

/// 桌面开机自启与无窗启动的平台状态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoStartStatus {
    pub supported: bool,
    pub enabled: bool,
    pub startHidden: bool,
}

/// 可以拖出独立窗口的模块（`docs/moduleSplitDesign.md` MS-D4 / MS-D8）；Coda（`bot`）留在主窗口。
pub const moduleWindowIds: [&str; 4] = ["work", "harness", "science", "news"];

/// 是否为可开独立窗口的模块 ID。
pub fn isModuleWindowId(module: &str) -> bool {
    moduleWindowIds.contains(&module)
}

/// 窗口位置与尺寸（逻辑像素、屏幕坐标；`x` / `y` 为窗口外框左上角）。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 打开模块独立窗口的请求（已由路由校验）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleWindowOpen {
    pub module: String,
    pub title: String,
    /// 页面哈希路由（以 `/` 开头），加载为 `#<route>`。
    pub route: String,
    pub bounds: Option<WindowBounds>,
}

/// 当前打开的模块独立窗口。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleWindowInfo {
    pub module: String,
    pub bounds: Option<WindowBounds>,
    pub focused: bool,
}

const moduleWindowUnsupported: &str = "当前平台不支持独立窗口";
const nativeNotificationUnsupported: &str = "当前外壳没有原生系统通知";

/// 外壳提供的窗口、剪贴板、对话框、更新与账号变更通知。
#[async_trait]
pub trait Shell: Send + Sync {
    fn activateWindow(&self);
    /// 登录完成或退出后通知接力代理重新核验账号。
    async fn accountChanged(&self);
    /// 通知外壳页面已就绪（或启动失败）；负责关闭启动字标、标记就绪、确认更新交易、派发排队协议链接。
    async fn pageReady(&self, failed: bool) -> Result<(), String>;
    /// 打开开发者工具（仅在原有条件如开发构建下可用）。
    fn openDevTools(&self) -> Result<(), String>;
    /// 派发已校验的 `coda://` 协议请求（页面未就绪时入队等待 ready）。
    fn dispatchProtocol(&self, action: &str, detail: Value) -> Result<(), String>;
    /// 读取系统剪贴板文本。
    async fn readClipboardText(&self) -> Result<Option<String>, String>;
    /// 写入系统剪贴板文本。
    async fn writeClipboardText(&self, text: String) -> Result<(), String>;
    /// 读取系统剪贴板图片（PNG 字节）；当前 Tauri 尚未接入时返回 `Ok(None)`。
    async fn readClipboardImage(&self) -> Result<Option<Vec<u8>>, String>;
    /// 写入系统剪贴板图片（PNG 字节）。
    async fn writeClipboardImage(&self, png: Vec<u8>) -> Result<(), String>;
    /// 弹出系统目录选择对话框；用户取消返回 `Ok(None)`。
    async fn selectDirectory(&self) -> Result<Option<PathBuf>, String>;
    /// 从当前聚焦的页面窗口（模块独立窗口或主窗口）发起系统原生文件拖拽（拖到 Finder / 资源管理器等）；仅在拖拽会话结束（放下或取消）后返回。
    /// 调用方必须已校验 `paths` 都是拖拽暂存目录内的真实文件；默认实现表示当前外壳不支持。
    async fn startFileDrag(&self, _paths: Vec<PathBuf>) -> Result<(), String> {
        Err("当前平台不支持拖出文件到系统".to_owned())
    }
    /// 弹出系统另存为对话框；用户取消返回 `Ok(None)`。
    async fn selectSaveFile(&self, fileName: String) -> Result<Option<PathBuf>, String>;
    /// 订阅系统混音音乐律动；当前系统不支持时返回 `None`。
    fn subscribeMusicPulse(&self) -> Option<broadcast::Receiver<MusicPulseFrame>>;
    /// 返回桌面构建与更新模式信息。
    fn updateInfo(&self) -> LocalUpdateInfo;
    /// 检查指定更新源。
    async fn updateCheck(&self, baseUrl: String) -> Result<UpdateTarget, UpdateFault>;
    /// 从指定更新源下载更新，通过 `onProgress` 推送下载与准备进度。
    async fn updateDownload(
        &self,
        baseUrl: String,
        onProgress: Arc<dyn Fn(UpdateProgressEvent) + Send + Sync>,
    ) -> Result<UpdateTarget, UpdateFault>;
    /// 核对待安装包与声明的 `tarSha256`。
    async fn updateVerify(
        &self,
        baseUrl: String,
        tarSha256: String,
    ) -> Result<UpdateTarget, UpdateFault>;
    /// 发起更新交接（页面离开批准 + arm + 启动交易助手等待 ready）；返回交接 ID。
    /// `onHandoffFailed` 在后续提交阶段取消并恢复原服务时回调。
    async fn updateApply(
        &self,
        baseUrl: String,
        onHandoffFailed: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<String, UpdateFault>;
    /// HTTP 200 响应发送结束后通知外壳进入停服与提交阶段（`ok = false` 则取消交接）。
    fn finishUpdateApply(&self, handoffId: String, ok: bool);
    /// 工作台来源模式（开发模式 `Bundled`，正式桌面安装版 `Installed`）。
    fn workbenchSource(&self) -> WorkbenchSource;
    /// Coda Harness 前端包来源模式（开发模式 `Bundled`，正式桌面安装版 `Installed`）。
    fn harnessSource(&self) -> WorkbenchSource {
        WorkbenchSource::Unavailable
    }
    /// Coda for Science 前端包来源模式（开发模式 `Bundled`，正式桌面安装版 `Installed`）。
    fn scienceSource(&self) -> WorkbenchSource {
        WorkbenchSource::Unavailable
    }
    /// 设备连接模式切换后通知外壳同步主窗口导航的远端标记。
    fn setRemoteMode(&self, _remote: bool) {}
    /// 查询桌面开机自启与无窗启动的平台状态；移动端等不支持的平台默认返回 `supported: false`。
    async fn autoStartStatus(&self) -> Result<AutoStartStatus, String> {
        Ok(AutoStartStatus::default())
    }
    /// 应用桌面开机自启配置（`enabled = false` 时须清理平台自启项，不残留）。
    async fn setAutoStart(&self, _enabled: bool, _startHidden: bool) -> Result<AutoStartStatus, String> {
        Err("当前平台不支持开机自启".to_owned())
    }
    /// 打开模块独立窗口（已开则聚焦）。
    async fn openModuleWindow(&self, _request: ModuleWindowOpen) -> Result<(), String> {
        Err(moduleWindowUnsupported.to_owned())
    }
    /// 在虚拟屏上显示窗口列表或底部横条，已显示则移到新位置；`None` 时关闭。
    /// 坐标以主屏左上角为原点，macOS 用逻辑点，Windows 用物理像素。
    #[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
    fn showDeviceScreen(
        &self,
        _bounds: Option<coda_device_screen::protocol::Rect>,
    ) -> Result<(), String> {
        Err("当前平台不支持设备屏幕".to_owned())
    }
    /// 按正常流程退出整个应用（先停服务）。
    #[cfg(all(feature = "deviceScreen", not(any(target_os = "android", target_os = "ios"))))]
    fn quitApp(&self) {}
    /// 聚焦模块独立窗口；`module` 为 `"main"` 时聚焦主窗口。
    fn focusModuleWindow(&self, _module: &str) -> Result<(), String> {
        Err(moduleWindowUnsupported.to_owned())
    }
    /// 直接关闭模块独立窗口（不再询问页面）；窗口已不存在视为成功。
    fn closeModuleWindow(&self, _module: &str) -> Result<(), String> {
        Err(moduleWindowUnsupported.to_owned())
    }
    /// 页面接手（`hold = true`）或放弃（`false`）关闭请求：接手期间重复的关闭请求不再强制关窗。
    fn holdModuleWindowClose(&self, _module: &str, _hold: bool) -> Result<(), String> {
        Err(moduleWindowUnsupported.to_owned())
    }
    /// 列出当前打开的模块独立窗口。
    fn listModuleWindows(&self) -> Vec<ModuleWindowInfo> {
        Vec::new()
    }
    /// 系统通知授权状态：`"granted"`、`"denied"` 或尚未决定的 `"default"`；`request` 为真且尚未决定时向系统申请。
    /// 默认实现表示外壳不提供原生通知（页面改用网页通知接口）。
    async fn notificationPermission(&self, _request: bool) -> Result<&'static str, String> {
        Err(nativeNotificationUnsupported.to_owned())
    }
    /// 经系统通知中心弹出一条通知（尚未决定授权时先申请）；`silent` 为真时不带系统提示音，点按通知把窗口带到前台。
    async fn showNotification(
        &self,
        _title: String,
        _body: Option<String>,
        _silent: bool,
    ) -> Result<(), String> {
        Err(nativeNotificationUnsupported.to_owned())
    }
    /// 把一条消息投递给目标窗口（`"main"` 或模块 ID），页面收到 `coda:window-message` 事件。
    fn postWindowMessage(&self, _target: &str, _message: Value) -> Result<(), String> {
        Err(moduleWindowUnsupported.to_owned())
    }
}
