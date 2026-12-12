//! ACP 供应商抽象：一个供应商一个 `AcpHub`（`AcpHub::new(.., vendor)`），连接池、会话表、权限回执与事件流各自独立。
//! 供应商只负责探测、启动参数与专属能力（认证 / 额度等）；ACP 协议与会话管理仍由中枢统一处理。
//! 设计见 `docs/harnessDshDesign.md` §4.1，现有供应商：官方 `agy`（`agy.rs`）与 DeepSeek Harness `dsh`（`dsh.rs`）。

use super::AcpError;
use super::api::{AcpSettings, AcpSettingsUpdateRequest};
use serde_json::Value;
use super::dshHost::{DshModelHost, DshPluginEvent};
use crate::quota::AccountQuota;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

/// 供应商接口里的异步返回值（同 `remote::link::host::LinkFuture` 的写法，保持 trait 对象安全）。
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 供应商上报进程级事件的接收器：（模型桥登记号，事件）。回调可能在任意线程被调用，接收方只做轻量工作。
pub type PluginSink = Arc<dyn Fn(&str, DshPluginEvent) + Send + Sync>;

/// ACP `initialize.clientInfo.name`：固定如实申报，严禁伪装白名单 IDE（`C-2`）。所有供应商共用。
pub const clientName: &str = "Coda Harness";

/// 供应商标识，序列化为 `"agy"` / `"dsh"` / `"codex"`；内核标识为 `acp:<供应商>`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AcpVendorId {
    Agy,
    Dsh,
    Codex,
}

impl AcpVendorId {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Agy => "agy",
            Self::Dsh => "dsh",
            Self::Codex => "codex",
        }
    }

    /// 解析查询参数 `vendor`；大小写敏感，只认 `agy` / `dsh` / `codex`。
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "agy" => Some(Self::Agy),
            "dsh" => Some(Self::Dsh),
            "codex" => Some(Self::Codex),
            _ => None,
        }
    }

    pub fn kernelId(self) -> &'static str {
        match self {
            Self::Agy => "acp:agy",
            Self::Dsh => "acp:dsh",
            Self::Codex => "acp:codex",
        }
    }

    /// 持久化文件名前缀（`<data>/harness/<前缀>Settings.json` 等）：`agy` 沿用历史文件名，老用户零迁移。
    pub fn filePrefix(self) -> &'static str {
        match self {
            Self::Agy => "acp",
            Self::Dsh => "dsh",
            Self::Codex => "codex",
        }
    }

    /// 错误消息里指代子进程与连接的称呼。
    pub fn processLabel(self) -> &'static str {
        match self {
            Self::Agy => "agy acp",
            Self::Dsh => "dsh acp",
            Self::Codex => "codex app-server",
        }
    }

    /// 错误消息里指代会话所属产品的称呼。
    pub fn displayName(self) -> &'static str {
        match self {
            Self::Agy => "Antigravity",
            Self::Dsh => "DeepSeek Harness",
            Self::Codex => "Codex",
        }
    }
}

/// 供应商能力声明，序列化给前端（`AcpStatusResponse.vendorFeatures`），中栏据此裁剪部件。
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VendorFeatures {
    /// `session/load` 回放历史（`agy` 有，`dsh` 无：改读日志）。
    pub replay: bool,
    /// 回合进行中追加输入。
    pub steering: bool,
    /// 会话模式 / 权限预设菜单。
    pub modes: bool,
    pub plan: bool,
    /// 提问表单。
    pub elicit: bool,
    pub fork: bool,
    /// 账号额度。
    pub usage: bool,
    /// 认证 / 退出登录。
    pub auth: bool,
    /// 打开旧会话时由 Coda 读日志投影（`dsh`）。
    pub historyLog: bool,
}

/// 探测结果（阻塞执行，调用方放 `spawn_blocking`）。
#[derive(Clone, Debug)]
pub struct VendorProbe {
    /// 展示用路径（`dsh` 在 Windows 上是 `dsh.cmd`）。
    pub binary: PathBuf,
    pub version: String,
    /// 是否在支持版本表内（`agy` 恒为 `true`）。
    pub supported: bool,
    /// 支持版本表，新在前（`agy` 为空）。
    pub verified: Vec<String>,
    /// 该供应商是否支持公开参数 `--process-per-session`（`agy` 经 `acp --help` 探测）。
    pub supportsProcessPerSession: bool,
}

/// 一次子进程启动的完整描述。
#[derive(Clone, Debug)]
pub struct LaunchSpec {
    /// 实际启动的程序（`dsh` 在 Windows 上是 `node.exe`）。
    pub program: PathBuf,
    pub args: Vec<String>,
    /// 只追加给这个子进程的环境变量。
    pub env: Vec<(String, String)>,
    /// 状态里展示的启动参数（不含令牌与临时文件路径）。
    pub displayArgs: Vec<String>,
    /// 进程就绪（`initialize` 完成）后即可删除的临时文件。
    pub cleanup: Vec<PathBuf>,
    /// 模型桥登记号；进程结束时由 `released` 吊销。
    pub ticket: Option<String>,
    /// 没有指定工程目录的管理连接用的工作目录（`dsh` 用一个空目录，免得继承到桌面应用自己的当前目录）。
    pub workDir: Option<PathBuf>,
}

pub trait AcpVendor: Send + Sync {
    fn id(&self) -> AcpVendorId;

    fn features(&self) -> VendorFeatures;

    /// 定位本机可执行文件并取版本；失败时返回带供应商错误码的 `AcpError`。
    fn probe(&self, settings: &AcpSettings) -> Result<VendorProbe, AcpError>;

    /// 生成启动描述。`cwd` 为 `None` 时是无工程目录的管理连接（列会话、状态）。
    fn launch<'a>(
        &'a self,
        probe: &'a VendorProbe,
        settings: &'a AcpSettings,
        cwd: Option<&'a str>,
    ) -> BoxFuture<'a, Result<LaunchSpec, AcpError>>;

    /// 进程退出后的清理（吊销登记号等），缺省空实现。
    fn released(&self, _spec: &LaunchSpec) {}

    /// 中枢构造后交来的插件事件接收器（只有带插件的供应商 `dsh` 用），缺省忽略。
    fn setPluginSink(&self, _sink: PluginSink) {}

    /// 中枢构造时清扫上一次运行遗留的临时文件（`dsh` 的覆盖层），缺省空实现。
    fn sweepStale(&self) {}

    /// 供应商接入的模型桥宿主（权限预设切换与模型目录刷新走它）；没有时为 `None`。
    fn modelHost(&self) -> Option<Arc<dyn DshModelHost>> {
        None
    }

    /// 只修改该供应商拥有的字段。通用开关、持久化与重启由 Hub 负责。
    fn applyVendorSettings(&self, settings: &mut AcpSettings, patch: &AcpSettingsUpdateRequest);

    /// 只在对端已经声明支持系统指令追加时调用。默认不附加任何供应商元数据。
    fn sessionMeta(&self, _mcpServers: &[Value]) -> Option<Value> {
        None
    }

    /// 设置里手填的可执行文件路径（状态的 `configuredPath`）。
    fn configuredPath<'a>(&self, settings: &'a AcpSettings) -> &'a str;

    /// 尚未启动进程时状态里展示的启动参数，随设置变化。
    fn previewArgs(&self, settings: &AcpSettings) -> Vec<String>;

    /// 设置从 `before` 变到 `after` 后是否要重启全部受管进程。
    fn restartsOn(&self, before: &AcpSettings, after: &AcpSettings) -> bool;

    /// 读取账号额度（阻塞执行）；只有 `features().usage` 为 `true` 的供应商实现，其余由中枢先行拒绝。
    fn fetchUsage(
        &self,
        _settings: &AcpSettings,
        _knownBinary: Option<PathBuf>,
        _tier: Option<String>,
    ) -> Result<AccountQuota, AcpError> {
        Err(AcpError::unsupported("该内核不提供账号额度"))
    }
}

/// 是不是可执行的普通文件（Unix 看执行位；其他平台只看是不是文件）。供应商探测本机可执行文件时共用。
pub(crate) fn isExecutableFile(path: &std::path::Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}
