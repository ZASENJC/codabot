//! 本地 Harness 原生工具（`vps*`，设计 §5、§8.2）经 [`super::RemoteHub`] 使用的请求与结果类型。
//! 只在 Rust 内流转：工具执行器把模型入参反序列化为这些类型，把结果序列化为工具输出（camelCase）。

use super::api::{AgentView, ConnectionStatus, ControlView, DialogKind, OpenedBy, Persistence, TerminalStatus};
use serde::{Deserialize, Serialize};

/// 语义按键表（设计 §5.4）：Rust 层转译为标准 xterm 序列。
pub const semanticKeys: &[&str] = &[
    "Enter", "Tab", "Shift+Tab", "Escape", "Backspace", "Up", "Down", "Left", "Right", "Home", "End", "PageUp",
    "PageDown", "Ctrl+C", "Ctrl+D", "Ctrl+K", "Ctrl+L", "Ctrl+U", "Ctrl+Z", "Alt+J",
];

/// `vpsTerminalSnapshot` 的 `historyLines` 上限。
pub const historyLinesMax: u32 = 200;
/// `vpsTerminalWait` 的默认与最长等待。
pub const waitDefaultMs: u64 = 60_000;
pub const waitMaxMs: u64 = 300_000;

/// `vpsListSessions`：已连接主机、终端 Tab 与镜像绑定（不含凭据与主机地址）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionsOverview {
    pub hosts: Vec<HostSummary>,
    pub terminals: Vec<TerminalSummary>,
    /// 镜像绑定（H2a 起提供）。
    pub bindings: Vec<serde_json::Value>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSummary {
    pub hostId: String,
    pub alias: String,
    pub status: ConnectionStatus,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSummary {
    pub terminalId: String,
    pub hostId: String,
    pub hostAlias: String,
    pub title: String,
    pub agent: AgentView,
    pub status: TerminalStatus,
    pub persistence: Persistence,
    pub cols: u16,
    pub rows: u16,
    pub control: ControlView,
    pub openedBy: OpenedBy,
}

/// `vpsTerminalOpen`：经主人授权在指定主机开新终端；返回后本回合即处于「Harness 接管中」。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HarnessOpen {
    pub hostId: String,
    pub adapter: super::api::Adapter,
    #[serde(default)]
    pub cwd: Option<String>,
    /// 省略时按主机的持久化偏好：偏好 tmux 用 tmux，其余用普通终端（Harness 不能替真人回答持久化确认）。
    #[serde(default)]
    pub persistence: Option<Persistence>,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SnapshotView {
    #[default]
    Screen,
    History,
}

/// `vpsTerminalSnapshot`
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotRequest {
    #[serde(default)]
    pub view: SnapshotView,
    /// `history` 时可见屏幕之上的行数，上限 [`historyLinesMax`]。
    #[serde(default)]
    pub historyLines: Option<u32>,
    /// 只返回该 `frameSeq` 之后变化的行。
    #[serde(default)]
    pub sinceFrameSeq: Option<u64>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cursor {
    pub row: u16,
    pub col: u16,
    pub hidden: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedRow {
    pub row: u16,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSnapshot {
    pub terminalId: String,
    /// 文本画面（`history` 时为历史加当前屏）。
    pub text: String,
    /// 给了 `sinceFrameSeq` 时只列出变化的行（`text` 仍为整屏）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changedRows: Option<Vec<ChangedRow>>,
    pub cursor: Cursor,
    pub cols: u16,
    pub rows: u16,
    pub frameSeq: u64,
    pub agent: AgentView,
    pub control: ControlView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialog: Option<DialogInfo>,
}

/// 快捷键作答动作（如 `agy` 远程终端权限横幅的 `ctrl+k approve · alt+j manage`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogAction {
    /// 语义按键名（如 `Ctrl+K`、`Alt+J`，与 [`semanticKeys`] 一致）。
    pub key: String,
    /// 屏幕上的动作说明（如 `approve`、`manage`）。
    pub label: String,
}

/// 屏幕底部识别出的对话框（设计 §5.2 按选项行匹配；`agy` 另支持快捷键权限横幅）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogInfo {
    pub kind: DialogKind,
    /// 对话框原文（授权卡原样展示）。
    pub text: String,
    pub options: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<usize>,
    /// 原文与选项的摘要：主人授权后发送前核对对话框未变。
    pub fingerprint: String,
    /// 快捷键作答动作（无编号选项的横幅权限提示）。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<DialogAction>,
    /// 中栏卡片用的画面细节，不随工具结果下发。
    #[serde(skip)]
    pub layout: DialogLayout,
}

/// 对话框的画面细节。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DialogLayout {
    /// 各选项在屏幕上的真实编号（列表滚动后不从 1 开始）；没有编号的列表为空，只能用方向键选。
    pub numbers: Vec<u32>,
    /// 各选项下方缩进的说明或折行。
    pub details: Vec<String>,
    /// 对话框上边线之下的整块画面。
    pub rows: Vec<String>,
}

/// `vpsTerminalSend` 的单个动作：`message`、`files`、`command`、`text`、`key` 恰好一个有值；
/// `repeat` 只配 `key`（默认 1），`queue` 只配 `message`（适配器忙碌时排队而不是拒绝）。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SendAction {
    #[serde(default)]
    pub message: Option<String>,
    /// 本机绝对路径：上传后把远端路径粘贴进输入框。
    #[serde(default)]
    pub files: Option<Vec<String>>,
    /// 斜杠命令（如 `/compact`），只能经此动作显式发送。
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    /// [`semanticKeys`] 之一。
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub repeat: Option<u32>,
    #[serde(default)]
    pub queue: Option<bool>,
}

/// 执行器在取得授权后交给 [`super::RemoteHub::agentSend`] 的许可。
#[derive(Clone, Debug, Default)]
pub struct SendGrant {
    /// 「我控制」时已获主人借用授权（只覆盖本次发送，发完即交还）。
    pub borrowed: bool,
    /// 已获主人授权、允许在其上按确认类按键的对话框指纹（见 [`DialogInfo::fingerprint`]）。
    pub dialogApproved: Option<String>,
}

/// [`super::RemoteHub::planSend`] 的结果：执行器据此决定要弹哪些授权卡。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendPlan {
    pub terminal: TerminalSummary,
    /// 本回合未持有接管，需要借用授权。
    pub needsBorrow: bool,
    /// 动作中含确认类按键，且屏幕上是须主人作答的对话框（`trust` / `signIn` / `permission`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialog: Option<DialogInfo>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendOutcome {
    /// 已完整执行的动作数。
    pub applied: u32,
    /// 真人中途收回：其余动作已取消，已进入输入框的文字保留且不再回车（执行器据此返回 `CONTROL_RECLAIMED`）。
    pub reclaimed: bool,
    pub frameSeq: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcriptOffset: Option<u64>,
    pub agent: AgentView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WaitFor {
    Idle,
    AwaitingHuman,
    Text,
    Change,
}

/// `vpsTerminalWait`
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WaitRequest {
    pub waitFor: WaitFor,
    /// `text` 时必填：正则，匹配当前屏文字。
    #[serde(default)]
    pub matchPattern: Option<String>,
    /// 默认 [`waitDefaultMs`]，上限 [`waitMaxMs`]。
    #[serde(default)]
    pub timeoutMs: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WaitReason {
    Matched,
    Timeout,
    ControlReclaimed,
    Ended,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProcess {
    pub pid: u32,
    pub command: String,
    pub elapsedSecs: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitResult {
    pub reason: WaitReason,
    pub agent: AgentView,
    pub frameSeq: u64,
    /// 屏幕尾部文字。
    pub screenTail: String,
    /// 等待期间会话记录的新增条目（有会话记录的适配器）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcript: Option<TranscriptPage>,
    /// 超时时远端前台进程的子进程与运行时长，说明「在等什么」。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waitingOn: Option<Vec<RemoteProcess>>,
}

/// `vpsAgentTranscript`
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TranscriptRequest {
    #[serde(default)]
    pub sinceOffset: Option<u64>,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TranscriptRole {
    User,
    Assistant,
    Tool,
    System,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallSummary {
    pub name: String,
    pub summary: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptEntry {
    pub role: TranscriptRole,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolCallSummary>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptPage {
    pub entries: Vec<TranscriptEntry>,
    /// 下次增量读取的起点（会话记录文件的字节偏移）。
    pub nextOffset: u64,
    pub truncated: bool,
}

/// `vpsExec`：经同一连接非交互执行，不干扰 TUI。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExecRequest {
    pub hostId: String,
    pub command: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub timeoutMs: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecResult {
    pub stdout: String,
    pub stderr: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exitCode: Option<u32>,
    pub truncated: bool,
    pub timedOut: bool,
}
