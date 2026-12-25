//! 宿主与工作进程之间的 stdin / stdout NDJSON 契约，也是设置文件和接口的数据结构。
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceKind {
    Phone,
    Tablet,
    Computer,
}

/// 一台控制设备的屏幕配置，以 UU 显示的名称为键。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    pub kind: DeviceKind,
    /// 手机、平板为竖拿时的逻辑尺寸，电脑为屏幕可用分辨率
    pub width: u32,
    pub height: u32,
    pub portrait: bool,
    pub landscape: bool,
    /// 触摸模式：窗口铺满、显示窗口列表与底部横条、翻译手势。关闭时等同普通扩展屏
    pub touch: bool,
    /// 屏幕身份。系统按它记住设置，分配后不变、删除后不复用
    #[serde(default)]
    pub serial: u32,
    /// 用户是否确认过尺寸
    #[serde(default)]
    pub confirmed: bool,
}

impl Device {
    /// 按名称猜测类别并给出常见尺寸，等用户确认。
    pub fn guess(name: &str) -> Self {
        let lower = name.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
        let (kind, width, height) = if has(&["ipad", "pad", "tab", "平板"]) {
            (DeviceKind::Tablet, 820, 1180)
        } else if has(&["mac", "windows", "pc", "desktop", "laptop", "win-", "电脑"]) {
            (DeviceKind::Computer, 1920, 1080)
        } else {
            (DeviceKind::Phone, 402, 874)
        };
        Self {
            name: name.to_owned(),
            kind,
            width,
            height,
            portrait: kind != DeviceKind::Computer,
            landscape: false,
            touch: kind != DeviceKind::Computer,
            serial: 0,
            confirmed: false,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.chars().count() > 100 {
            return Err("设备名称不能为空，且不超过 100 个字".into());
        }
        if !(200..=8000).contains(&self.width) || !(200..=8000).contains(&self.height) {
            return Err("屏幕宽高须在 200 到 8000 之间".into());
        }
        if self.kind != DeviceKind::Computer && !self.portrait && !self.landscape {
            return Err("至少选择竖屏或横屏".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// 常驻并设为主屏，让 UU 连入后直接进入该屏
    pub mainScreen: bool,
    pub devices: Vec<Device>,
    /// 上次使用的设备，名称读不到时沿用
    pub lastDevice: Option<String>,
    pub nextSerial: u32,
}

#[derive(Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub command: Command,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Command {
    Configure { settings: Settings },
    /// 不依赖识别，立即为指定设备准备屏幕
    Start { device: String },
    Stop,
    Windows,
    Apps,
    Place { window: u32 },
    Open { path: String },
    /// 回到窗口列表
    ShowList,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Event {
    State { state: State },
    Reply { id: u64, reply: Reply },
    /// 系统把发给 Coda 的退出请求送到了工作进程（macOS），须由宿主退出整个应用。
    Quit,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Reply {
    Done,
    Windows { windows: Vec<WindowInfo> },
    Apps { apps: Vec<AppInfo> },
    Failed { message: String },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// 有无移动窗口所需的系统权限
    pub permitted: bool,
    /// UU 远程是否在运行、是否有人连入
    pub uuRunning: bool,
    pub connected: bool,
    /// 从 UU 读到的控制设备名称
    pub controller: Option<String>,
    /// 有人连入，但读不到名称也没有设备配置，等宿主建一份默认的
    pub unnamed: bool,
    /// 正在使用的设备配置
    pub device: Option<String>,
    /// 设备未经识别，沿用了上次的配置
    pub assumed: bool,
    pub screens: Vec<ScreenInfo>,
    /// `screens` 中当前使用的一块
    pub current: Option<u32>,
    /// UU 是否正在推送当前这块屏
    pub selected: bool,
    /// 当前屏是否处于触摸模式
    pub touch: bool,
    pub listVisible: bool,
    pub window: Option<WindowInfo>,
    /// 触摸模式下屏上界面的位置：窗口列表占满可用区域，否则只留底部横条
    pub surface: Option<Rect>,
    pub message: Option<String>,
}

/// Windows 虚拟显示驱动的状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DriverStatus {
    Ready,
    Missing,
    Outdated,
    /// 此版本没有附带驱动，也没有安装
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScreenInfo {
    pub id: u32,
    pub name: String,
    pub landscape: bool,
    pub bounds: Rect,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u32,
    pub app: String,
    pub title: String,
    /// 属于 Coda Bot 自身
    pub own: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppInfo {
    pub name: String,
    pub path: String,
}

/// 左上角为原点的全局坐标。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }
}

/// 屏上窗口列表与底部横条的窗口标题，工作进程据此把它们排除在可选窗口之外。
pub const surfaceTitle: &str = "Coda 设备屏幕";
