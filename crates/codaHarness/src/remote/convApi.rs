//! 中栏 CC 内核的接口类型（设计 harnessTermViewDesign §4、§5、§6）：会话记录的展示级条目、会话元数据、
//! 分页、实时层与中栏发送。字段与 `packages/contracts/src/harnessRemote.ts` 逐字段对应。

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 一条展示级条目：来自会话记录某一行（`offset` 为该行起始字节偏移），同一行可产出多条（`index` 区分）。
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConvEntry {
    /// `<offset>:<index>`，在同一会话文件内唯一且稳定。
    pub id: String,
    pub offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(flatten)]
    pub body: ConvBody,
}

/// 条目内容。条目只追加、不回改：工具结果是单独的 `toolResult` 条目，前端按 `toolUseId` 与调用配对。
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ConvBody {
    /// 用户消息；`queued`：工作中排队、随后送达的消息（`attachment.queued_command`）。
    User {
        text: String,
        #[serde(skip_serializing_if = "is_zero")]
        images: u32,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        queued: bool,
    },
    /// 斜杠命令或 `!` 命令（`name` 为 `/model`、`!` 等）。
    Command { name: String, args: String },
    /// 本地命令的输出（`<local-command-stdout>`、`<bash-stdout>`）。
    CommandOutput { text: String },
    /// 助手正文（Markdown）；`aborted`：被打断时已生成的部分。
    Text {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        messageId: Option<String>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        aborted: bool,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        truncated: bool,
    },
    /// 思考；正文为空表示被遮蔽或未显示，只显示「思考」。
    Thinking { text: String },
    /// 工具调用；`input` 中过长的字符串已截断（`truncated`），全文按偏移另取。
    ToolUse {
        toolUseId: String,
        name: String,
        input: Value,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        truncated: bool,
    },
    /// 工具结果；`extra` 只带展示需要的少数结构化字段（问答、子代理 id、差异行数）。
    ToolResult {
        toolUseId: String,
        text: String,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        isError: bool,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        truncated: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        extra: Option<Value>,
    },
    /// 用户按 `Esc` 打断。
    Interrupted {},
    /// 一个回合结束（`turn_duration`）。
    TurnEnd { durationMs: u64 },
    /// 分界线：`compact`（上下文压缩）或 `clear`（`/clear` 后换了会话文件）。
    Divider { reason: String },
    /// 后台任务通知、接口错误等提示。
    Notice { text: String, level: String },
    /// 排队操作：`enqueue` / `remove` / `dequeue` / `popAll`。
    Queue { op: String, text: String },
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// 会话元数据（输入框状态条与标题，§6.6）。事件里只带这一批记录里出现过的字段，前端合并。
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConvMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permissionMode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// 最近一次请求的上下文用量（输入 + 缓存读 + 缓存写）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contextTokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gitBranch: Option<String>,
}

impl ConvMeta {
    pub fn isEmpty(&self) -> bool {
        *self == Self::default()
    }
}

/// `GET /terminals/:terminalId/conversation`：会话记录末尾（或 `before` 之前）的一页。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvPage {
    pub path: String,
    /// 会话 id（文件名去掉 `.jsonl`）。
    pub sessionId: String,
    /// 本页第一行的起始偏移；`hasMore` 时可用作下一次的 `before`。
    pub startOffset: u64,
    /// 本页读到的完整行末尾；实时推送从这里接上。
    pub endOffset: u64,
    pub hasMore: bool,
    pub entries: Vec<ConvEntry>,
    pub meta: ConvMeta,
}

/// 实时层（§5）：会话记录里还没有的进行中内容，来自后端屏幕模型。
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LiveView {
    /// 转圈行：动词、耗时与 token 数（如 `Schlepping… (4s · ↓ 118 tokens)`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spinner: Option<LiveSpinner>,
    /// 正在生成的正文（已去掉 TUI 装饰、按宽度接回折行）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// 运行中工具：说明与 `⎿` 之后的若干行。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<LiveTool>,
    /// 屏幕上排队中的消息。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub queued: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LiveSpinner {
    pub verb: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LiveTool {
    pub title: String,
    pub lines: Vec<String>,
}

/// `POST /terminals/:terminalId/compose`：中栏输入，按真人输入写入终端（§6.4）。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComposeRequest {
    /// 消息正文（多行按粘贴写入，回车提交）。
    #[serde(default)]
    pub message: Option<String>,
    /// 本机附件路径（拖入的文件）：上传到远端后把路径写进输入框，图片核对 `[Image #n]`。
    #[serde(default)]
    pub files: Vec<String>,
    /// 已经上传到远端的附件路径（粘贴的图片等先经 `POST /terminals/:terminalId/files` 上传）。
    #[serde(default)]
    pub uploaded: Vec<String>,
    /// 斜杠命令（如 `/compact`）。
    #[serde(default)]
    pub command: Option<String>,
    /// 单个按键：语义按键（`Escape`、`Enter`、`Up`、`Down`、`Shift+Tab` 等）或一位数字（回答编号菜单）。
    #[serde(default)]
    pub key: Option<String>,
    /// 工作中也发送（CC 原生排队：回车即排队）。
    #[serde(default)]
    pub queue: bool,
    /// 终端输入框里已有半句时先清空再发送（`PROMPT_NOT_EMPTY` 之后由用户确认）。
    #[serde(default)]
    pub clearPrompt: bool,
    /// 回答对话框时带上屏幕给出的指纹，画面变了返回 `DIALOG_CHANGED`。
    #[serde(default)]
    pub dialogFingerprint: Option<String>,
}

/// `compose` 的结果。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeOutcome {
    /// 发送前从 Harness 手里收回了控制权。
    pub tookControl: bool,
    /// 消息按 CC 原生排队发出（工作中）。
    pub queued: bool,
    /// 核对到的用户消息之后的会话记录偏移。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcriptOffset: Option<u64>,
    pub agent: super::api::AgentView,
}

/// 中栏 CC 会话索引的一项（本机 `<data>/harness/ccSessions.json`，只存元数据，§6.2）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CcSession {
    /// 中栏会话 id（即 CC 的 `--session-id`）。
    pub sessionId: String,
    pub hostId: String,
    /// 远端工作目录。
    pub cwd: String,
    /// 受管 tmux 会话名（跨 Coda 重启接回）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmuxSession: Option<String>,
    /// 当前接入的终端（本次运行内有效）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminalId: Option<String>,
    #[serde(default)]
    pub title: String,
    /// 本机工程目录（左栏归属）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub createdAt: u64,
    pub updatedAt: u64,
}

/// `GET /cc/sessions`。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CcSessionList {
    pub sessions: Vec<CcSession>,
}

/// `POST /cc/sessions`：在远端新建一个 CC 会话（新开受管 tmux 终端，`launch: claudeCode`）。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CcCreate {
    pub hostId: String,
    pub cwd: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub cols: Option<u16>,
    #[serde(default)]
    pub rows: Option<u16>,
    /// 续接远端已有的 CC 会话（`claude --resume <id>`，TV5）。
    #[serde(default)]
    pub resume: Option<String>,
}

/// `PATCH /cc/sessions/:sessionId`。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CcPatch {
    #[serde(default)]
    pub title: Option<String>,
}

/// `POST /cc/attach`：把已打开的终端（手动启动的 CC）认作中栏会话（TV5）。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CcAttach {
    pub terminalId: String,
    #[serde(default)]
    pub project: Option<String>,
}

/// `POST /hosts/:hostId/cc/history` 的正文。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CcHistoryRequest {
    pub cwd: String,
}

/// `POST /hosts/:hostId/cc/history`：远端某目录下的 CC 会话（续接用，TV5）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CcHistoryItem {
    pub sessionId: String,
    pub title: String,
    pub modifiedAt: u64,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CcHistory {
    pub items: Vec<CcHistoryItem>,
}
