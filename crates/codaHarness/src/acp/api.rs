//! `/api/harness/acp/*` 路由与 NDJSON 事件流的序列化契约（与 `packages/contracts/src/harnessAcp.ts` 逐字段对应）。

use super::vendor::{AcpVendorId, VendorFeatures};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 磁盘持久化设置（仅非机密项，存于 `<data>/harness/` 下按供应商分开的文件：`agy` 为 `acpSettings.json`、`dsh` 为
/// `dshSettings.json`，严禁保存任何凭据）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpSettings {
    #[serde(default)]
    pub agyPath: String,
    #[serde(default)]
    pub sandbox: bool,
    /// 是否向会话注入 Harness 远程工具包（`A-D11`，默认开启）。
    #[serde(default = "enabledByDefault")]
    pub remoteToolkit: bool,
    /// 是否向会话注入 Coda for Work 协作空间工具包（workWorkspaceToolkitDesign §6，默认开启；Work 模块未下载时不注入）。
    #[serde(default = "enabledByDefault")]
    pub workspaceToolkit: bool,
    /// 是否向会话注入 Coda 受控浏览器工具包（`coda-browser`，默认开启；浏览器工具被禁用或不可用时不注入）。
    #[serde(default = "enabledByDefault")]
    pub browserToolkit: bool,
    /// 完全放行（`A-D12`）：主人在权限菜单里明确开启并确认后，才给 `agy acp` 附 `--dangerously-skip-permissions`；默认关闭。
    #[serde(default)]
    pub fullAccess: bool,
    /// 主人最近选定的 agy 会话模式（如 `default` / `accept-edits` / `auto` / `plan`），之后新建与载入的会话都切到它；
    /// 空串表示沿用 agy 自己的默认（`A-D12`）。
    #[serde(default)]
    pub mode: String,
    /// 通用可执行文件路径（`dsh` 用；`agy` 继续读写 `agyPath`）。空串表示自动探测。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// `dsh` 记住的非完全访问权限预设；空串表示沿用 `dsh` 自己的默认。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preset: String,
}

fn enabledByDefault() -> bool {
    true
}

impl Default for AcpSettings {
    fn default() -> Self {
        Self {
            agyPath: String::new(),
            sandbox: false,
            remoteToolkit: true,
            workspaceToolkit: true,
            browserToolkit: true,
            fullAccess: false,
            mode: String::new(),
            path: String::new(),
            preset: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AcpAuthState {
    #[default]
    Unknown,
    Authenticated,
    AuthRequired,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpAuthMethod {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpConfigChoice {
    pub value: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// ACP 分组选项（`{ group, name, options }`）展平后所属分组的标识（`dsh` 模型按路由分组）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// 分组的显示名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groupName: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpConfigOption {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    pub currentValue: String,
    pub options: Vec<AcpConfigChoice>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpSlashCommand {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpTierInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpPromptCapabilities {
    pub image: bool,
    #[serde(default)]
    pub audio: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audioModels: Vec<String>,
    pub embeddedContext: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpAgentCapabilities {
    #[serde(default)]
    pub fork: bool,
    #[serde(default)]
    pub additionalDirectories: bool,
    #[serde(default)]
    pub logout: bool,
    #[serde(default)]
    pub autoReview: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpPlanEntry {
    pub title: String,
    /// 规范化状态：`"pending"` | `"in_progress"` | `"done"` | `"skipped"` | `"failed"`。
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AcpContextUsage {
    pub used: u64,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub costAmount: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub costCurrency: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpLocation {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpMediaBlock {
    /// `"image"` | `"audio"`
    pub kind: String,
    pub mimeType: String,
    pub data: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpResourceLink {
    pub uri: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mimeType: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// 版本校验结果：当前版本是否在 Coda 逐个实测通过的支持版本表内（`dsh` 才有）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpVersionCheck {
    pub current: String,
    pub supported: bool,
    /// 支持版本表，新在前。
    pub verified: Vec<String>,
}

/// 模型路由插件注册的路由标识。
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum AcpRouterRouteId {
    #[serde(rename = "coda")]
    Coda,
    #[serde(rename = "coda-custom")]
    CodaCustom,
}

/// 路由里没有模型的原因。
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AcpRouterReason {
    NotLoggedIn,
    NoProviders,
    Unavailable,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpRouterRoute {
    pub id: AcpRouterRouteId,
    /// 插件注册这条路由是否成功。
    pub registered: bool,
    /// 用户配置里是否已有同名路由。
    pub collision: bool,
    /// 当前目录里这条路由的模型数。
    pub models: u32,
    /// 模型数为 0 时的原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<AcpRouterReason>,
}

/// 模型路由插件连接状态；`disabled` 表示宿主没有模型桥。
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AcpRouterState {
    Connected,
    Pending,
    NotLoaded,
    Disabled,
}

/// 模型路由插件状态（`dsh` 会话才有）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpRouterStatus {
    pub state: AcpRouterState,
    pub routes: Vec<AcpRouterRoute>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpStatusResponse {
    /// 本中枢对应的供应商。
    pub vendor: AcpVendorId,
    /// 供应商能力声明，前端据此裁剪界面。
    pub vendorFeatures: VendorFeatures,
    pub available: bool,
    /// 两种供应商都填的可执行路径与版本（`agy` 同时保留 `agyPath` / `agyVersion`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binaryPath: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binaryVersion: Option<String>,
    /// 版本校验结果（有支持版本表的供应商才有，即 `dsh`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub versionCheck: Option<AcpVersionCheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agyPath: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agyVersion: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agentName: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agentVersion: Option<String>,
    pub launchArgs: Vec<String>,
    pub connected: bool,
    pub authState: AcpAuthState,
    pub authMethods: Vec<AcpAuthMethod>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<AcpTierInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub errorCode: Option<String>,
    pub sandbox: bool,
    /// 新建与载入的会话是否注入远程工具包。
    pub remoteToolkit: bool,
    /// 新建与载入的会话是否注入协作空间工具包。
    pub workspaceToolkit: bool,
    /// 新建与载入的会话是否注入受控浏览器工具包。
    pub browserToolkit: bool,
    /// 是否已开启完全放行（`--dangerously-skip-permissions`）。
    pub fullAccess: bool,
    pub configuredPath: String,
    /// 记住的非完全访问权限预设（仅 `dsh`，没有记忆时缺省）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    pub promptCapabilities: AcpPromptCapabilities,
    #[serde(default)]
    pub capabilities: AcpAgentCapabilities,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpSettingsUpdateRequest {
    #[serde(default)]
    pub agyPath: Option<String>,
    /// 通用可执行路径（`dsh` 用）。
    #[serde(default)]
    pub path: Option<String>,
    /// `dsh` 记住的非完全访问权限预设。
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub sandbox: Option<bool>,
    #[serde(default)]
    pub remoteToolkit: Option<bool>,
    #[serde(default)]
    pub workspaceToolkit: Option<bool>,
    #[serde(default)]
    pub browserToolkit: Option<bool>,
    #[serde(default)]
    pub fullAccess: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpAuthRequest {
    pub methodId: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpAuthResponse {
    pub ok: bool,
    pub status: AcpStatusResponse,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authUrl: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userCode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verificationUrl: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpListSessionsRequest {
    pub directory: String,
    /// 可选返回条数上限（左栏首屏默认传 10，点击展开后再探测其余会话）。
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpSessionSummary {
    pub sessionId: String,
    pub cwd: String,
    pub title: String,
    pub updatedAt: String,
    pub running: bool,
    /// 没有进行中的回合，但 agy 还有后台命令在跑或自己在接着输出。
    #[serde(default)]
    pub background: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpListSessionsResponse {
    pub sessions: Vec<AcpSessionSummary>,
    /// 当前目录下是否仍有更多未探测或被 `limit` 折叠的会话。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hasMore: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpCreateSessionRequest {
    pub directory: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpOpenSessionRequest {
    pub directory: String,
    pub sessionId: String,
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpCloseSessionRequest {
    pub sessionId: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpSetConfigRequest {
    pub configId: String,
    pub value: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpSetConfigResponse {
    pub configOptions: Vec<AcpConfigOption>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AcpPromptAttachment {
    Image {
        data: String,
        mimeType: String,
        #[serde(default)]
        name: Option<String>,
    },
    Audio {
        data: String,
        mimeType: String,
        #[serde(default)]
        name: Option<String>,
    },
    File {
        path: String,
    },
    /// 已由宿主在授权目录校验并读取的 Bot 附件，不能由 Harness HTTP 请求构造。
    #[serde(skip)]
    Resource {
        name: String,
        uri: String,
        mimeType: String,
        body: ResourceBody,
    },
}

#[derive(Clone, Debug)]
pub enum ResourceBody {
    Text(String),
    Blob(String),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpPromptRequest {
    /// 仅关联当前请求与开始帧，不作为会话、消息或权限标识。
    #[serde(default)]
    pub promptId: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<AcpPromptAttachment>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpPromptResponse {
    pub accepted: bool,
    pub steered: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpPermissionOption {
    pub optionId: String,
    pub name: String,
    pub kind: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpDiffBlock {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oldText: Option<String>,
    pub newText: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpToolCall {
    pub toolCallId: String,
    pub name: String,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub args: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// 输出的原始总长（UTF-16 单位），流式追加或省略过中间部分时才有；缺省即 `output` 的长度。
    /// 前端用它核对 `acp.turn.toolOutput` 接不接得上。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputLength: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diffs: Vec<AcpDiffBlock>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locationDetails: Vec<AcpLocation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<AcpMediaBlock>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resourceLinks: Vec<AcpResourceLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terminalIds: Vec<String>,
    /// 后端按真实工具语义分类的轨迹轨道（`explore` / `search` / `edit` / `execute` / `delegate`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane: Option<String>,
    /// 后端记录的开始时间戳（Unix ms）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startedAt: Option<u64>,
    /// 后端记录的结束时间戳（Unix ms）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endedAt: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpPermissionRequest {
    pub requestId: String,
    pub sessionId: String,
    pub toolCallId: String,
    pub toolName: String,
    pub title: String,
    pub kind: String,
    pub args: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diffs: Vec<AcpDiffBlock>,
    pub options: Vec<AcpPermissionOption>,
    /// 本会话读过远端不可信内容（经注入的远程工具包）：卡片标出提示，「总是允许」类选项已去掉（`T-D10`）。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tainted: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpPermissionReplyRequest {
    pub requestId: String,
    #[serde(default)]
    pub optionId: Option<String>,
    #[serde(default)]
    pub cancelled: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpElicitRequest {
    pub requestId: String,
    pub sessionId: String,
    /// 提问所属的工具调用（`agy` 的 ask_question）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toolCallId: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpElicitReplyRequest {
    pub requestId: String,
    pub action: String,
    #[serde(default)]
    pub content: Option<Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpUsage {
    pub inputTokens: u64,
    pub outputTokens: u64,
    pub cachedReadTokens: u64,
    pub cachedWriteTokens: u64,
    pub thoughtTokens: u64,
    pub totalTokens: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpMessageAttachment {
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mimeType: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AcpMessagePart {
    Text {
        text: String,
    },
    Thinking {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        startedAt: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        endedAt: Option<u64>,
    },
    Tool {
        tool: Box<AcpToolCall>,
    },
    Media {
        media: AcpMediaBlock,
    },
    ResourceLink {
        link: AcpResourceLink,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpMessage {
    pub id: String,
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<AcpMessagePart>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AcpMessageAttachment>,
    pub createdAt: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpSessionDetail {
    pub sessionId: String,
    pub directory: String,
    pub title: String,
    pub running: bool,
    /// 同 `AcpSessionSummary::background`。
    pub background: bool,
    pub configOptions: Vec<AcpConfigOption>,
    pub commands: Vec<AcpSlashCommand>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<AcpTierInfo>,
    pub messages: Vec<AcpMessage>,
    pub pendingPermissions: Vec<AcpPermissionRequest>,
    pub pendingElicitations: Vec<AcpElicitRequest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<AcpUsage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contextUsage: Option<AcpContextUsage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<AcpPlanEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopReason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codexWriterBusy: Option<bool>,
    /// 模型路由插件状态（`dsh` 会话才有）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub router: Option<AcpRouterStatus>,
    /// 本会话经注入的 `coda-browser` 工具包（含子代理调用）当前关联的受控浏览器会话 ID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browserSessionId: Option<String>,
    /// 正在生成、还没定稿的实时内容（`dsh`，经模型路由插件转述）；接在最后一条助手消息之后显示。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live: Option<AcpLiveTail>,
}

/// 实时块的种类。
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AcpLiveKind {
    Thinking,
    Text,
    /// 正在生成参数的工具调用；`text` 是参数 JSON 的已到部分。
    Tool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpLiveBlock {
    /// 块在这次生成里的序号（与 `acp.live.*` 事件的 `block` 一致）。
    pub block: usize,
    pub kind: AcpLiveKind,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toolCallId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toolName: Option<String>,
}

/// 一次生成里还没定稿的块。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpLiveTail {
    /// 这次生成的标识（中枢生成，与 `acp.live.*` 事件的 `attempt` 一致）。
    pub attempt: String,
    pub blocks: Vec<AcpLiveBlock>,
}

/// 单条多路复用 NDJSON 事件流帧（`GET /api/harness/acp/events`）。
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type")]
pub enum AcpStreamEvent {
    #[serde(rename = "acp.codex.goal", rename_all = "camelCase")]
    CodexGoal { sessionId: String, goal: serde_json::Value },
    #[serde(rename = "hello", rename_all = "camelCase")]
    Hello { streamId: String },
    #[serde(rename = "acp.status", rename_all = "camelCase")]
    Status { status: AcpStatusResponse },
    #[serde(rename = "acp.session.updated", rename_all = "camelCase")]
    SessionUpdated {
        sessionId: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        configOptions: Option<Vec<AcpConfigOption>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        commands: Option<Vec<AcpSlashCommand>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        running: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        usage: Option<AcpUsage>,
        #[serde(skip_serializing_if = "Option::is_none")]
        contextUsage: Option<AcpContextUsage>,
        #[serde(skip_serializing_if = "Option::is_none")]
        plan: Option<Vec<AcpPlanEntry>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        focus: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        background: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        router: Option<AcpRouterStatus>,
        /// 受控浏览器会话 ID 变化（`Some("")` 表示已关闭清空）。
        #[serde(skip_serializing_if = "Option::is_none")]
        browserSessionId: Option<String>,
    },
    #[serde(rename = "acp.turn.start", rename_all = "camelCase")]
    TurnStart {
        sessionId: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        promptId: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        userMessage: Option<AcpMessage>,
    },
    #[serde(rename = "acp.turn.text", rename_all = "camelCase")]
    TurnText { sessionId: String, delta: String },
    #[serde(rename = "acp.turn.thinking", rename_all = "camelCase")]
    TurnThinking { sessionId: String, delta: String },
    #[serde(rename = "acp.turn.part", rename_all = "camelCase")]
    TurnPart {
        sessionId: String,
        part: AcpMessagePart,
    },
    #[serde(rename = "acp.turn.tool", rename_all = "camelCase")]
    TurnTool {
        sessionId: String,
        tool: AcpToolCall,
    },
    /// 工具输出增量：`offset` 是这段之前的输出总长（UTF-16 单位）。与已有总长对不上即漏收，重新载入会话。
    #[serde(rename = "acp.turn.toolOutput", rename_all = "camelCase")]
    TurnToolOutput {
        sessionId: String,
        toolCallId: String,
        offset: u64,
        delta: String,
    },
    /// 实时块增量：同一 `attempt` + `block` 的增量依次拼接；块还没有时新建（工具块带 `toolCallId` / `toolName`）。
    #[serde(rename = "acp.live.delta", rename_all = "camelCase")]
    LiveDelta {
        sessionId: String,
        attempt: String,
        block: usize,
        kind: AcpLiveKind,
        delta: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        toolCallId: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        toolName: Option<String>,
    },
    /// 实时块已与定稿内容一致：原地转为正式内容（之后同类增量照常接在它后面）。
    #[serde(rename = "acp.live.commit", rename_all = "camelCase")]
    LiveCommit {
        sessionId: String,
        attempt: String,
        block: usize,
    },
    /// 这次生成剩下的实时块作废（定稿不同、生成失败或被重试），整体移除。
    #[serde(rename = "acp.live.drop", rename_all = "camelCase")]
    LiveDrop { sessionId: String, attempt: String },
    #[serde(rename = "acp.turn.done", rename_all = "camelCase")]
    TurnDone {
        sessionId: String,
        stopReason: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        usage: Option<AcpUsage>,
    },
    #[serde(rename = "acp.turn.error", rename_all = "camelCase")]
    TurnError {
        sessionId: String,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        code: Option<String>,
    },
    #[serde(rename = "acp.permission.requested", rename_all = "camelCase")]
    PermissionRequested { permission: AcpPermissionRequest },
    #[serde(rename = "acp.permission.resolved", rename_all = "camelCase")]
    PermissionResolved {
        sessionId: String,
        requestId: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        optionId: Option<String>,
        cancelled: bool,
    },
    #[serde(rename = "acp.elicit.requested", rename_all = "camelCase")]
    ElicitRequested { elicit: AcpElicitRequest },
    #[serde(rename = "acp.elicit.resolved", rename_all = "camelCase")]
    ElicitResolved {
        sessionId: String,
        requestId: String,
        action: String,
    },
}
