//! 中栏 CC 内核的接口类型（设计 harnessTermViewDesign §4、§5、§6）：会话记录的展示级条目、会话元数据、
//! 分页、实时层与中栏发送。字段与 `packages/contracts/src/harnessRemote.ts` 逐字段对应。

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 一条展示级条目：来自会话记录某一行（`offset` 为该行起始字节偏移），同一行可产出多条（`index` 区分）。
/// 可反序列化：本机缓存（[`super::convCache`]）按原样写入与读回。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConvEntry {
    /// `<offset>:<index>`，在同一会话文件内唯一且稳定。
    pub id: String,
    pub offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// 用户消息与命令的上一条记录（Claude Code）：两条同一上级，说明前一条已被 `/rewind` 回退，它到后一条之间不再显示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(flatten)]
    pub body: ConvBody,
}

/// 条目内容。条目只追加、不回改：工具结果是单独的 `toolResult` 条目，前端按 `toolUseId` 与调用配对。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ConvBody {
    /// 用户消息；`queued`：工作中排队、随后送达的消息（`attachment.queued_command`）。
    User {
        text: String,
        #[serde(default, skip_serializing_if = "is_zero")]
        images: u32,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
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
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        aborted: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        truncated: bool,
    },
    /// 思考；正文为空表示被遮蔽或未显示，只显示「思考」。
    Thinking { text: String },
    /// 工具调用；`input` 中过长的字符串已截断（`truncated`），全文按偏移另取。
    ToolUse {
        toolUseId: String,
        name: String,
        input: Value,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        truncated: bool,
    },
    /// 工具结果；`extra` 只带展示需要的少数结构化字段（问答、子代理 id、差异行数）。
    ToolResult {
        toolUseId: String,
        text: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        isError: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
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
    /// 后台接口错误、警告等提示。
    Notice { text: String, level: String },
    /// 子代理或后台任务通知（`<task-notification>`，来自 `user`、`attachment.queued_command` 或 `queue-operation`）：
    /// 不直接进中栏消息流或排队列表，由前端收进输入框上方的固定状态条，点击后再打开查看。
    TaskNotification {
        #[serde(skip_serializing_if = "Option::is_none")]
        taskId: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        toolUseId: Option<String>,
        /// `subagent`（子代理）或 `background`（后台命令 / 任务）。
        taskKind: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        status: Option<String>,
        summary: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        result: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        truncated: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        outputFile: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        tokens: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        toolUses: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        durationMs: Option<u64>,
    },
    /// 排队操作：`enqueue` / `remove` / `dequeue` / `popAll`。
    Queue { op: String, text: String },
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// 会话元数据（输入框状态条与标题，§6.6）。事件里只带这一批记录里出现过的字段，前端合并。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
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
    /// 这一页取自本机缓存（主机未连接或远端记录读不到）时为缓存最近一次同步的时间（Unix 毫秒）；读自远端时缺省。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cachedAt: Option<u64>,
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
    /// 等待主人时屏幕上的对话框（权限菜单、提问菜单等，TV5）：中栏渲染成卡片，作答时带 `fingerprint`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialog: Option<LiveDialog>,
    /// 终端页脚上的权限模式（`default` / `acceptEdits` / `plan` / `auto` / `bypassPermissions`）；
    /// 会话记录只在下次提交时才写，状态条以这里为准（§6.6）。空闲时实时层只带这一项。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// 终端页脚上的运行中后台任务 / 子代理计数片段（如 `1 shell`、`2 local agents`），供固定任务条在启动记录已翻出本页时仍提示。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub background: Vec<String>,
    /// 终端页脚上显示的当前模型名称（如 `agy` 页脚的 `Gemini 4 Neon`），供新会话首条回复之前与切模型后即时反映。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// 终端页脚上显示的当前思考强度（小写，如 `high`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// 终端屏幕状态槽里实时列出的运行中子代理 / 后台任务（如 `agy` 输入框下方的 `● Agent(type: role)  Reading file · 18s`）。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<LiveTask>,
    /// 终端空输入框里由 CLI 生成的幽灵自动补全建议（仅 Claude Code，已去掉 `↵ send` 等尾注与静态占位符）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    /// 运行中的命令可以转到后台（屏幕上有 `ctrl+b … to run in background` 提示）。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub canBackground: bool,
}

/// 终端屏幕状态槽里实时显示的一条子代理或后台任务。
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LiveTask {
    /// `subagent` 或 `background`。
    pub kind: String,
    /// `running` / `waiting` / `completed` / `failed` / `stopped`。
    pub status: String,
    /// 角色名或任务标题（如 `Frontend Modules Researcher`）。
    pub title: String,
    /// 子代理类型（如 `research`、`browser`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagentType: Option<String>,
    /// 屏幕上实时显示的当前动作（如 `Reading file`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    /// 屏幕上实时显示的已运行时间（如 `18s`、`1m 20s`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed: Option<String>,
}

/// 屏幕上的编号菜单对话框。信任目录、登录、引导类只在终端作答，中栏只提示。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LiveDialog {
    pub kind: super::api::DialogKind,
    /// 选项之上的说明（去掉框线），如 `Bash command` / `Do you want to proceed?`、`Ask · Color` / 问题。
    pub title: String,
    pub options: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<usize>,
    /// 适配器给的稳定指纹：作答时原样带回，画面变了后端返回 `DIALOG_CHANGED`。
    pub fingerprint: String,
    /// 特定选择器：`model`（`/model` 打开的模型选择器，作答用 `modelPick`，绝不回车——回车会改全局默认）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picker: Option<String>,
    /// 模型选择器里当前高亮模型支持的思考强度档位（空数组表示明确不支持；缺省表示选择器未列出全部档位）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effortLevels: Option<Vec<String>>,
    /// 快捷键作答动作（如 `agy` 的 `ctrl+k approve · alt+j manage`）；非空时中栏按快捷键按钮展示。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<super::agentApi::DialogAction>,
    /// 各选项在屏幕上的真实编号；缺省即从 1 起。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub numbers: Vec<u32>,
    /// 各选项下方的说明或折行，与 `options` 等长；都没有时缺省。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<String>,
    /// 没有编号可点的面板（`/config`、`/mcp`、`/usage` 等）：整块画面，中栏原样显示并给出按键。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub screen: Vec<String>,
    /// 光点选项不够用（无编号面板、多选、多页提问、需要打字的选项）：中栏同时给出方向键等按键与输入框。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub keypad: bool,
    /// 页脚上写明的按键与作用（如 `x to stop`）。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hints: Vec<super::agentApi::DialogAction>,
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
    /// 发起操作时的中栏索引号，远程 Codex 用它挡住换线程期间的过期发送。
    #[serde(default)]
    pub expectedSessionId: Option<String>,
    /// 消息正文（多行按粘贴写入，回车提交）。
    #[serde(default)]
    pub message: Option<String>,
    /// 本机附件路径（拖入的文件）：上传到远端后把路径写进输入框，图片核对 `[Image #n]`。
    #[serde(default)]
    pub files: Vec<String>,
    /// 已经上传到远端的附件路径（先经 `POST /terminals/:terminalId/files` 上传）：图片粘贴路径，其他文件以「附件：路径」逐行写在正文前。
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
    /// 切换权限模式（`default` / `acceptEdits` / `plan` / `auto` / `bypassPermissions`）：按 `Shift+Tab` 循环并核对页脚（TV5）。
    #[serde(default)]
    pub mode: Option<String>,
    /// 在已打开的模型选择器里选第几项（从 0 起，须带 `dialogFingerprint`）：方向键移过去再按 `s`，只改本会话（TV5）。
    #[serde(default)]
    pub modelPick: Option<usize>,
    /// 直接切换模型与（或）思考强度：后端自己打开 `/model`、移到目标、用 `←` / `→` 调强度、按 `s` 只改本会话（§6.6）。
    #[serde(default)]
    pub switchModel: Option<ModelSwitch>,
    /// 往终端面板当前的输入位置打字（搜索、自由回答、补充说明），不回车；须带 `dialogFingerprint`。
    #[serde(default)]
    pub input: Option<String>,
    /// 撤回屏幕上全部排队中的消息（终端里按 `↑`），并清空输入框；文字由前端放回自己的输入框。
    #[serde(default)]
    pub recall: bool,
}

/// `compose` 的 `switchModel`：至少给一项；`model` 为选择器里的名称或别名（`opus`、`Sonnet 5.5`、`default`），
/// `effort` 为 `low` / `medium` / `high` / `xhigh` / `max`。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelSwitch {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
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
    /// 切换权限模式后页脚显示的模式。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// `switchModel` 之后选择器里选中的模型名称（如 `Sonnet 5.5`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// `switchModel` 之后选择器里的思考强度（小写，如 `xhigh`）；模型不支持调节时为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// `switchModel` 时选择器里列出的模型（原样的选项行，前端缓存后用作模型菜单）。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// `switchModel` 时选择器里观测到的所选模型支持的思考强度档位（空数组表示明确不支持；缺省表示未列出全部档位）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effortLevels: Option<Vec<String>>,
}

/// `GET /terminals/:terminalId/conversation/subagent?agentId=`：子代理（CC `Task`/`Agent` 或 `agy` `invoke_subagent`）自己的会话记录（TV5）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvSubagent {
    pub agentId: String,
    pub entries: Vec<ConvEntry>,
    /// 文件过大，只读了末尾。
    pub truncated: bool,
    /// 子代理自身记录中汇总的元数据（模型、思考强度、上下文用量等）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<ConvMeta>,
}

fn defaultConvAdapter() -> super::api::Adapter {
    super::api::Adapter::ClaudeCode
}

/// 中栏远程 TUI 会话索引的一项（本机 `<data>/harness/ccSessions.json`，只存元数据，§6.2）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CcSession {
    /// 中栏会话 id（CC 为 `--session-id`，`agy` / `codex` 新建时为本机索引 id、首条消息后由 `lastSessionId` 指向真实 conversation UUID）。
    pub sessionId: String,
    /// 所属 CLI 适配器（缺省为 `claudeCode`，兼容已有索引文件）。
    #[serde(default = "defaultConvAdapter")]
    pub adapter: super::api::Adapter,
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
    /// 最近一次新建或续接时选的模型与思考强度（会话记录里还没有回复时状态条先显示它们）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// 实际会话 id 与 `sessionId` 不同时的实际 id（续接与读历史用它；缺省即 `sessionId`）：`agy` / `codex` 新建后首条消息生成的真实 UUID，
    /// 或旧版本 `/clear` 后记下的最新 id。现在 CLI 换会话时索引拆成两条（`RemoteHub::ccFollowTranscript`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lastSessionId: Option<String>,
    /// 是否已确认存在可读对话历史（新建尚未发消息时为 `Some(false)`，旧索引缺省为 `None`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hasHistory: Option<bool>,
    pub createdAt: u64,
    pub updatedAt: u64,
}

/// `GET /cc/sessions`。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CcSessionList {
    pub sessions: Vec<CcSession>,
}

/// `POST /cc/sessions`：在远端新建一个中栏 TUI 会话（受管 tmux 终端，`claudeCode`、`codex` 或 `agy`）。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CcCreate {
    pub hostId: String,
    pub cwd: String,
    /// 目标 CLI 适配器（`claudeCode`、`codex` 或 `agy`，缺省 `claudeCode`）。
    #[serde(default = "defaultConvAdapter")]
    pub adapter: super::api::Adapter,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub cols: Option<u16>,
    #[serde(default)]
    pub rows: Option<u16>,
    /// 续接远端已有的会话（CC 用 `--resume`，Codex 用 `resume`，agy 用 `--conversation`）；索引里已有这个会话（或它 `/clear` 后的最新 id）时沿用原条目的标题与归属。
    #[serde(default)]
    pub resume: Option<String>,
    /// 启动参数 `--model`（别名或模型全名），缺省按 CLI 的默认模型。
    #[serde(default)]
    pub model: Option<String>,
    /// 启动参数 `--effort`（`low` / `medium` / `high` / `xhigh` / `max`），缺省按 CLI 的默认强度。
    #[serde(default)]
    pub effort: Option<String>,
}

/// `PATCH /cc/sessions/:sessionId`。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CcPatch {
    #[serde(default)]
    pub title: Option<String>,
    /// 实际会话 id（兼容旧前端；现由后端在定位会话记录时自行维护）。
    #[serde(default)]
    pub lastSessionId: Option<String>,
    /// 受管 tmux 会话已不在远端（接回时 `SESSION_NOT_FOUND`）：清掉会话名，之后不再尝试接回，会话照常留在历史里。
    #[serde(default)]
    pub ended: bool,
    /// 更新是否已确认存在可读对话历史（左栏据此过滤无历史信息的空会话）。
    #[serde(default)]
    pub hasHistory: Option<bool>,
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
    /// 目标 CLI 适配器（`claudeCode`、`codex` 或 `agy`，缺省 `claudeCode`）。
    #[serde(default = "defaultConvAdapter")]
    pub adapter: super::api::Adapter,
    /// 是否严格按 `cwd` 过滤（左栏按工程聚合时为 `true`，`agy` 只返回匹配该工作区的可读会话）。
    #[serde(default)]
    pub filterByCwd: bool,
    /// 最多返回的主会话条数（缺省 30，范围 `1..=100`）。
    #[serde(default)]
    pub limit: Option<usize>,
}

/// `POST /hosts/:hostId/cc/history`：远端某目录下有可读历史的 CC / Antigravity 主会话（左栏历史与续接用，TV5）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CcHistoryItem {
    pub sessionId: String,
    pub title: String,
    /// 最后活动时间（毫秒）。Claude Code 取最后一条对话的时间：关掉、重开会话或空闲压缩时 CLI 会补写内容，文件修改时间不能当作聊过；读不到时才用它。
    pub modifiedAt: u64,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CcHistory {
    pub items: Vec<CcHistoryItem>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hasMore: bool,
}

/// `POST /hosts/:hostId/cc/history/batch`：按工作区批量扫描远端可读主会话。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CcHistoryBatchRequest {
    pub workspaces: Vec<String>,
    #[serde(default)]
    pub adapters: Vec<super::api::Adapter>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CcHistoryBatchGroup {
    pub cwd: String,
    pub adapter: super::api::Adapter,
    pub items: Vec<CcHistoryItem>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hasMore: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CcHistoryBatch {
    pub groups: Vec<CcHistoryBatchGroup>,
    pub durationMs: u64,
}

/// 读未入本机索引的远端历史会话记录时由路由传入的定位线索（主机、适配器与可选远端目录）。
#[derive(Clone, Debug)]
pub struct HistoryLookup {
    pub hostId: String,
    pub adapter: super::api::Adapter,
    pub cwd: Option<String>,
}
