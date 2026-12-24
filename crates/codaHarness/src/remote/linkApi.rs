//! 远程联调的对外类型（设计 harnessRemoteLinkDesign）：路由与事件流共用，契约见 `packages/contracts/src/harnessRemote.ts`。

use serde::{Deserialize, Serialize};

/// 本机命令的授权模式（`L-D13`，设计 §16）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkCommandMode {
    /// 逐条确认（§7.1）。
    #[default]
    Ask,
    /// 智能允许：规则先判，其余交给主人在设置里选的判断模型。
    Smart,
    /// 完全访问：除硬性禁止、删除不确定、待审项与隐藏字符外直接执行。
    Full,
}

/// 完全访问可选的时长（分钟）；缺省为到联调结束。
pub const fullAccessChoices: [u32; 2] = [60, 240];

/// 主人开启联调时的选择（`L-D1`、§3）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkSettings {
    /// 联调会话：远端来信投递到的 Harness 会话文件（L3，`L-D8`）；为空时来信返回「联调会话不可用」。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessionFile: Option<String>,
    /// 联调会话的标题（展示用）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessionTitle: Option<String>,
    /// 开启联调的终端（`L-D14`）：tmux 终端为 `tmux:<会话名>`，普通终端为终端编号；其他终端的请求一律拒绝。
    #[serde(default)]
    pub terminals: Vec<String>,
    /// 联调期间主会话可持续接管开启联调的终端（`L-D10`）。
    #[serde(default)]
    pub takeover: bool,
    /// 在内置排除清单之外追加的读取排除（`.gitignore` 语法）。
    #[serde(default)]
    pub excludes: Vec<String>,
    /// 联调会话所在的本机工程目录（与 `sessionFile` 一起确定会话）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessionDirectory: Option<String>,
    /// 本机命令的授权模式（§16）。
    #[serde(default)]
    pub commandMode: LinkCommandMode,
    /// 完全访问的时长（分钟，60 或 240）；缺省为到联调结束。只在完全访问下有意义。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fullAccessMinutes: Option<u32>,
}

/// `GET` / `POST /link/config`：联调的全局设置（§16.4），存于 `<data>/harness/linkConfig.json`。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkConfig {
    /// 智能允许的判断模型；未设置时不能选智能允许。
    #[serde(default)]
    pub reviewModelId: Option<String>,
}

/// `POST /sync/bindings/:bindingId/link`。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkEnableRequest {
    pub settings: LinkSettings,
    /// 主人已勾选风险说明（批准的命令以主人身份在本机运行、远端写的代码会在本机执行）。
    pub riskAccepted: bool,
    /// 主人看过没有按 Git 对齐的说明，仍要开启（`LINK_NOT_ALIGNED` 之后带上重来）。
    #[serde(default)]
    pub allowUnaligned: bool,
}

/// 运行中或排队中的远端触发命令。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkRunView {
    pub reqId: String,
    pub command: String,
    /// 相对本机工作区的执行目录（根为空）。
    pub cwd: String,
    pub terminal: String,
    pub state: LinkRunState,
    pub startedAt: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkRunState {
    /// 等主人批准。
    Approval,
    /// 等同步屏障或排队（每台主机最多 4 条同时运行）。
    Queued,
    Running,
}

/// 一个绑定的联调状态。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkStatus {
    pub bindingId: String,
    pub hostId: String,
    pub active: bool,
    /// Unix 毫秒。
    pub startedAt: u64,
    pub settings: LinkSettings,
    pub runs: Vec<LinkRunView>,
    /// 本主机待主人处理的联调卡片数。
    pub pendingCards: u32,
    /// 排队等待投递到联调会话的远端来信数（L3）。
    pub queuedMessages: u32,
    /// 无人参与的连续来回到上限而暂停（L3）。
    pub paused: bool,
    /// 「本次联调都允许」的命令数。
    pub allowedCommands: u32,
    /// 有时限的完全访问到期时间（Unix 毫秒）；到期后宿主把 `settings.commandMode` 降级并推送状态。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fullAccessUntil: Option<u64>,
    /// 已停止时的原因（连接断开、主人停止等）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// 一条审计记录（只在内存，最近 200 条）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkAuditEntry {
    pub at: u64,
    /// 来源终端的展示名（如「终端 2 · claude」）；不在 Coda 终端里调用时为「远端进程」。
    pub source: String,
    pub op: String,
    /// 路径或命令（截断到 200 字）。
    pub target: String,
    pub outcome: String,
    /// 回传给远端的字节数。
    pub bytes: u64,
}

/// 远端来信的状态（设计 §9.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkMessageState {
    /// 排队等联调会话空闲后投递。
    Queued,
    /// 正在联调会话里作为一个回合运行。
    Running,
    Done,
    Failed,
}

/// 一条远端来信（推给页面；页面据此在联调会话空闲时带上 `messageId` 发起回合）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkMessageView {
    pub messageId: String,
    pub bindingId: String,
    pub hostId: String,
    /// 当前联调会话（随主人更换联调会话而变；未指定时缺省）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sessionDirectory: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sessionFile: Option<String>,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminalId: Option<String>,
    pub text: String,
    /// `ask`（等回复）或 `tell`。
    pub expectsReply: bool,
    pub state: LinkMessageState,
    pub createdAt: u64,
    /// 排队序号（从 1 起，只在排队中时有）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
}
