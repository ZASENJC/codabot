//! 远程 VPS 路由与事件流的序列化类型，与 `packages/contracts/src/harnessRemote.ts` 逐字段对应（改动须两边同步）。

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthKind {
    Agent,
    KeyFile,
    VaultKey,
    Password,
}

/// 新建终端的持久化偏好（`ask` 每次按探针结果弹确认）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PersistencePreference {
    #[default]
    Ask,
    Tmux,
    Plain,
}

/// 主机档案（非机密字段）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostView {
    pub hostId: String,
    pub alias: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub authKind: AuthKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyPath: Option<String>,
    pub hasSecret: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defaultRemoteDir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// 单跳跳板主机。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jumpHostId: Option<String>,
    pub persistencePreference: PersistencePreference,
    /// 空闲多少分钟后自动结束这台主机上的终端（`0` 为不自动结束；未设置时为缺省值，见 `idleClose`）。
    pub idleCloseMinutes: u32,
}

/// 新增主机（`secret` 只写，交由 [`super::SecretStore`] 存入钥匙串）。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostInput {
    pub alias: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub authKind: AuthKind,
    #[serde(default)]
    pub keyPath: Option<String>,
    #[serde(default)]
    pub secret: Option<String>,
    #[serde(default)]
    pub defaultRemoteDir: Option<String>,
    #[serde(default)]
    pub jumpHostId: Option<String>,
    #[serde(default)]
    pub persistencePreference: Option<PersistencePreference>,
    #[serde(default)]
    pub idleCloseMinutes: Option<u32>,
}

/// 修改主机（字段缺省表示保持原值）。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostPatch {
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub authKind: Option<AuthKind>,
    #[serde(default)]
    pub keyPath: Option<String>,
    #[serde(default)]
    pub secret: Option<String>,
    #[serde(default)]
    pub defaultRemoteDir: Option<String>,
    #[serde(default)]
    pub jumpHostId: Option<String>,
    #[serde(default)]
    pub persistencePreference: Option<PersistencePreference>,
    #[serde(default)]
    pub idleCloseMinutes: Option<u32>,
    #[serde(default)]
    pub clearSecret: bool,
    #[serde(default)]
    pub forgetFingerprint: bool,
    #[serde(default)]
    pub clearJumpHost: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionStatus {
    Disconnected,
    Connecting,
    Connected,
    Reconnecting,
    Failed,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostState {
    pub hostId: String,
    pub status: ConnectionStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub sessionsUsed: u32,
    pub sessionsLimit: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rttMs: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostList {
    pub hosts: Vec<HostView>,
    pub states: Vec<HostState>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportEntry {
    pub alias: String,
    pub host: String,
    pub port: u16,
    /// 配置未写 `User` 且读不到本机登录名时为空串（该条目不能导入）。
    pub username: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyPath: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxyJump: Option<String>,
    pub exists: bool,
    /// 已存在的同名主机与配置当前导入结果的差异（为空表示一致）。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<ImportChange>,
}

/// 可从 `~/.ssh/config` 同步到已有主机的字段。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ImportField {
    Host,
    Port,
    Username,
    /// 认证：空串表示 ssh-agent，否则为私钥文件路径（只比对 ssh-agent / 本机私钥文件两种认证）。
    KeyPath,
    /// 跳板链：按连接顺序以 ` → ` 连接的别名，空串表示直连。
    Jump,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportChange {
    pub field: ImportField,
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub entries: Vec<ImportEntry>,
    pub unsupported: Vec<String>,
    /// 本次导入或更新未成功的条目及原因。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<String>,
    /// 只出现在 `ProxyJump` 里（不是 `Host` 别名）的跳板，导入目标时随之建档；不回传前端。
    #[serde(skip)]
    pub(crate) hops: Vec<ImportEntry>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportRequest {
    /// 要导入的新别名。
    #[serde(default)]
    pub aliases: Option<Vec<String>>,
    /// 要按配置更新的已有别名（只应用预览中列出的差异）。
    #[serde(default)]
    pub updates: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectRequest {
    #[serde(default)]
    pub trustFingerprint: Option<String>,
    #[serde(default)]
    pub attemptId: Option<String>,
    #[serde(default)]
    pub answers: Option<Vec<String>>,
    /// 已连接时先核实连接仍可用，失效则立即重试；正在自动重连时只提前下一次重试，不打断它。
    #[serde(default)]
    pub verify: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub text: String,
    pub echo: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum KnownHostsMatch {
    Match,
    Absent,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum ConnectResult {
    Connected {
        host: HostState,
    },
    /// `hostId`：要确认指纹的主机，即所连主机或其跳板链上尚未确认的那一跳。
    #[serde(rename_all = "camelCase")]
    HostKeyUntrusted {
        hostId: String,
        keyType: String,
        fingerprint: String,
        knownHosts: KnownHostsMatch,
    },
    /// `hostId`：要作答的主机，即所连主机或其跳板链上需要交互验证的那一跳。
    #[serde(rename_all = "camelCase")]
    Prompt {
        hostId: String,
        attemptId: String,
        name: String,
        instructions: String,
        prompts: Vec<Prompt>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Launch {
    Shell,
    ClaudeCode,
    Codex,
    Agy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Persistence {
    #[default]
    Plain,
    Tmux,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TerminalStatus {
    Starting,
    Running,
    /// tmux 终端所在连接中断，重连后自动接回同一会话。
    Reconnecting,
    Ended,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalView {
    pub terminalId: String,
    pub hostId: String,
    pub title: String,
    pub launch: Launch,
    pub persistence: Persistence,
    pub cols: u16,
    pub rows: u16,
    pub status: TerminalStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exitCode: Option<u32>,
    pub createdAt: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sessionName: Option<String>,
    /// 新建时的起始目录（接入已有会话或用默认目录时缺省）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// CLI Agent 最近一次记录的工作目录（读自 Claude Code / Codex 的会话记录，每轮结束时更新）：
    /// Agent 用自己的工具进出工作树时进程目录不变，以此判断终端实际在哪个工作树；未识别 CLI 或尚未读到时缺省。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workDir: Option<String>,
    /// 与 `workDir` 同一条记录里的 git 分支（Codex 只在会话开头记录，可能缺省）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workBranch: Option<String>,
    /// CLI Agent 当前所在的会话 id（Claude Code / Codex / `agy` 已定位到的会话记录）：`/clear`、`/new`、`/resume` 换会话后随之变化，
    /// 前端据此重读中栏会话索引（设计 harnessTermViewDesign §6.2）；尚未定位时缺省。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agentSessionId: Option<String>,
    pub agent: AgentView,
    pub control: ControlView,
    pub openedBy: OpenedBy,
}

/// 适配器（设计 §5.3）：按启动方式或前台进程识别，未识别为 `generic`（只读屏与原始按键）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Adapter {
    ClaudeCode,
    Codex,
    Agy,
    Generic,
}

impl Adapter {
    /// 按启动方式给出初始适配器（手动启动的 CLI 由适配器识别后再切换）。
    pub fn ofLaunch(launch: Launch) -> Self {
        match launch {
            Launch::Shell => Self::Generic,
            Launch::ClaudeCode => Self::ClaudeCode,
            Launch::Codex => Self::Codex,
            Launch::Agy => Self::Agy,
        }
    }
}

/// 远端 CLI 等待真人的对话框种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DialogKind {
    Trust,
    SignIn,
    Onboarding,
    Resume,
    Permission,
    UnknownDialog,
}

impl DialogKind {
    /// 确认类按键在这些对话框上一律须主人授权卡（设计 §5.6）。
    pub fn needsOwner(self) -> bool {
        matches!(self, Self::Trust | Self::SignIn | Self::Permission)
    }
}

/// 适配器状态：`unknown` 为屏幕特征未能匹配（`generic` 恒为 `unknown`，结束后为 `ended`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentState {
    Starting,
    Idle,
    Working,
    AwaitingHuman,
    Unknown,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentView {
    pub adapter: Adapter,
    pub state: AgentState,
    /// `awaitingHuman` 时的对话框种类。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialog: Option<DialogKind>,
    /// `working` 时：没有新的一轮，只在压缩上下文（Claude Code 空闲约一小时会自己压缩一次）；不算会话活动。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub compacting: bool,
}

impl AgentView {
    /// 有一轮对话正在进行。
    pub fn inTurn(&self) -> bool {
        self.state == AgentState::Working && !self.compacting
    }

    pub fn initial(adapter: Adapter) -> Self {
        let state = if adapter == Adapter::Generic { AgentState::Unknown } else { AgentState::Starting };
        Self { adapter, state, dialog: None, compacting: false }
    }
}

/// 控制权（设计 §5.5）：`human` 我控制（默认）；`harness` Harness 接管中（`borrowed` 为单次借用发送期间）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ControlView {
    Human,
    Harness {
        goal: String,
        /// Unix 毫秒。
        since: u64,
        borrowed: bool,
    },
}

/// 终端由谁打开：`harness` 为本地 Harness 经授权开的新会话（侧边栏不抢焦点并加标记）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OpenedBy {
    #[default]
    Human,
    Harness,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenTerminal {
    pub hostId: String,
    pub launch: Launch,
    #[serde(default)]
    pub persistence: Persistence,
    #[serde(default)]
    pub cwd: Option<String>,
    pub cols: u16,
    pub rows: u16,
    #[serde(default)]
    pub title: Option<String>,
    /// 接入已存在的受管 tmux 会话（须 `persistence: tmux`）。
    #[serde(default)]
    pub attachSession: Option<String>,
    /// `claudeCode`：续接远端已有的会话（`claude --resume <id>`），缺省新建（`--session-id`）。
    #[serde(default)]
    pub resumeSession: Option<String>,
    /// `claudeCode`：本会话用的模型（别名如 `opus` 或模型全名，`--model`），缺省按 CLI 自己的默认值。
    #[serde(default)]
    pub model: Option<String>,
    /// `claudeCode`：本会话的思考强度（`low` / `medium` / `high` / `xhigh` / `max`，`--effort`）。
    #[serde(default)]
    pub effort: Option<String>,
}

/// 关闭终端的方式（`DELETE /terminals/:terminalId?mode=`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CloseMode {
    /// 断开侧边栏，远端 tmux 会话继续运行（tmux 默认）。
    Detach,
    /// 彻底结束远端会话并清理上传目录（普通终端只有此方式）。
    Kill,
}

/// tmux 可见屏幕之上的历史（base64，行以 CRLF 结尾）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub data: String,
    pub lines: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalList {
    pub terminals: Vec<TerminalView>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputOrigin {
    Key,
    Paste,
    Mouse,
    Focus,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputEncoding {
    #[default]
    Utf8,
    Binary,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalInput {
    pub inputSeq: u64,
    pub origin: InputOrigin,
    #[serde(default)]
    pub encoding: InputEncoding,
    pub data: String,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputAck {
    pub applied: u64,
    /// 本次输入只用于从 Harness 收回控制权，未写入远端（设计 §5.5）。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reclaimed: bool,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Resize {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Subscribe {
    pub terminals: Vec<String>,
    #[serde(default)]
    pub sync: bool,
    /// 订阅中栏会话（会话记录增量与实时层）的终端（设计 harnessTermViewDesign §4.3）。
    #[serde(default)]
    pub conversation: Vec<String>,
    /// 显式要求对已在订阅集内的终端重发 `term.snapshot`。
    #[serde(default)]
    pub resync: Vec<String>,
    /// 前端单调递增的订阅请求序号；用于丢弃乱序到达的旧请求。
    #[serde(default)]
    pub seq: Option<u64>,
    /// 只跟看、不参与定尺寸的流（手机接力）：终端行列一变就补发快照。
    #[serde(skip)]
    pub follow: bool,
}

/// 受管 tmux 会话。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TmuxSession {
    pub name: String,
    pub createdAt: u64,
    pub lastActivity: u64,
    pub attachedClients: u32,
    pub local: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminalId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// 已知的远端会话标题（来自中栏索引或受管 tmux 窗格的 CLI 标题），后台会话标签优先展示。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TmuxInfo {
    pub installed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub usable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Terminfo {
    #[serde(rename = "tmux-256color")]
    Tmux256,
    #[serde(rename = "screen-256color")]
    Screen256,
}

/// 连接后的只读探针结果。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub hostId: String,
    pub system: String,
    pub tmux: TmuxInfo,
    pub terminfo: Terminfo,
    pub killsUserProcesses: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lingerCommand: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installCommand: Option<String>,
    pub sessions: Vec<TmuxSession>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UploadBlob {
    pub name: String,
    /// base64
    pub data: String,
}

/// `POST /terminals/:terminalId/files`
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UploadRequest {
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub blobs: Vec<UploadBlob>,
    #[serde(default)]
    pub keep: bool,
    #[serde(default)]
    pub paste: Option<bool>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadedFile {
    pub name: String,
    pub remotePath: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadResult {
    pub files: Vec<UploadedFile>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UploadStatus {
    /// 同一主机前面还有传输，排队中。
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

/// 本机正向端口转发（只绑定 `127.0.0.1`）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Forward {
    pub forwardId: String,
    pub hostId: String,
    pub remoteHost: String,
    pub remotePort: u16,
    pub localPort: u16,
    pub url: String,
    pub connections: u32,
    pub createdAt: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ForwardRequest {
    pub remotePort: u16,
    #[serde(default)]
    pub remoteHost: Option<String>,
    #[serde(default)]
    pub localPort: Option<u16>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForwardList {
    pub forwards: Vec<Forward>,
}

/// 远端正在监听的 TCP 端口（`GET /hosts/:hostId/ports`），按端口合并 IPv4 / IPv6 套接字。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListeningPort {
    pub port: u16,
    /// 归一后的绑定地址，如 `127.0.0.1`、`0.0.0.0`、`::`。
    pub addresses: Vec<String>,
    /// 转发时连向的远端地址。
    pub connectHost: String,
    /// 只绑定回环地址（只能从服务器本机访问，典型的开发服务）。
    pub loopbackOnly: bool,
    /// 进程名；非 root 登录时只有自己的进程看得到。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// 进程的工作目录（绝对路径）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListeningPortList {
    pub hostId: String,
    /// 扫描方式：`ss`、`proc`，或 `none`（远端既没有 `ss` 也读不到 `/proc/net/tcp`，无法发现）。
    pub method: &'static str,
    pub ports: Vec<ListeningPort>,
    /// Unix 毫秒。
    pub scannedAt: u64,
}

/// Coda 在远端缓存目录与受管 tmux 的痕迹。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Footprint {
    pub uploadsBytes: u64,
    pub uploadsFiles: u64,
    pub trashBytes: u64,
    /// 可选远端助手 `agent/` 目录的占用（H2b）。
    pub agentBytes: u64,
    pub managedSessions: u32,
}

/// `GET /events` 的 NDJSON 事件。
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type")]
pub enum Event {
    #[serde(rename = "hello", rename_all = "camelCase")]
    Hello { streamId: String },
    #[serde(rename = "term.snapshot", rename_all = "camelCase")]
    TermSnapshot {
        terminalId: String,
        seq: u64,
        cols: u16,
        rows: u16,
        /// base64
        data: String,
    },
    #[serde(rename = "term.output", rename_all = "camelCase")]
    TermOutput {
        terminalId: String,
        seq: u64,
        /// base64
        data: String,
    },
    #[serde(rename = "term.state")]
    TermState { terminal: TerminalView },
    #[serde(rename = "term.removed", rename_all = "camelCase")]
    TermRemoved { terminalId: String },
    /// 终端空闲超过主机设置的时长，已自动结束（紧跟在 `term.removed` 之后；中栏会话带 `sessionId`）。
    #[serde(rename = "term.idleClosed", rename_all = "camelCase")]
    TermIdleClosed {
        terminalId: String,
        hostId: String,
        title: String,
        idleMinutes: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        sessionId: Option<String>,
    },
    /// 会话记录增量（只发给订阅了该终端中栏会话的流）：`entries` 来自 `[fromOffset, nextOffset)` 的完整行；
    /// `reset`：换了会话文件（`/clear`、`/resume`），从新文件开头读起；`meta` 只带这一批里出现过的字段。
    #[serde(rename = "term.transcript", rename_all = "camelCase")]
    TermTranscript {
        terminalId: String,
        path: String,
        fromOffset: u64,
        nextOffset: u64,
        entries: Vec<super::convApi::ConvEntry>,
        #[serde(skip_serializing_if = "Option::is_none")]
        meta: Option<super::convApi::ConvMeta>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        reset: bool,
    },
    /// 实时层（屏幕上会话记录里还没有的进行中内容）；`live` 为空表示没有进行中内容。
    #[serde(rename = "term.live", rename_all = "camelCase")]
    TermLive {
        terminalId: String,
        seq: u64,
        live: Option<Box<super::convApi::LiveView>>,
    },
    #[serde(rename = "term.portHint", rename_all = "camelCase")]
    TermPortHint {
        terminalId: String,
        hostId: String,
        port: u16,
        text: String,
    },
    #[serde(rename = "upload.progress", rename_all = "camelCase")]
    UploadProgress {
        terminalId: String,
        uploadId: String,
        name: String,
        sent: u64,
        total: u64,
        status: UploadStatus,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    #[serde(rename = "forward.state")]
    ForwardState { forward: Forward },
    #[serde(rename = "forward.removed", rename_all = "camelCase")]
    ForwardRemoved { forwardId: String, hostId: String },
    #[serde(rename = "host.state")]
    HostState { state: HostState },
    #[serde(rename = "files.progress")]
    FilesProgress { progress: super::syncApi::FileProgress },
    #[serde(rename = "sync.status")]
    SyncStatus { status: Box<super::syncApi::SyncStatus> },
    #[serde(rename = "sync.removed", rename_all = "camelCase")]
    SyncRemoved { bindingId: String },
    /// 新的工作树工程已建立（界面据此提示切过去；来自对话工具时工程尚未在左侧打开）。
    #[serde(rename = "sync.worktreeProject", rename_all = "camelCase")]
    SyncWorktreeProject {
        bindingId: String,
        localDirectory: String,
        remotePath: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
        source: super::syncApi::SyncWorktreeProjectSource,
    },
    /// 外部来源（ACP 会话、对外 MCP 授权）需要主人授权的卡片（设计 harnessRemoteToolkitDesign §4）。
    #[serde(rename = "toolkit.approval")]
    ToolkitApproval { approval: super::toolkit::ToolkitApproval },
    /// 卡片已作答或已撤下（调用取消、会话结束）；`choice` 为空表示未作答即撤下。
    #[serde(rename = "toolkit.approvalResolved", rename_all = "camelCase")]
    ToolkitApprovalResolved {
        approvalId: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        choice: Option<String>,
    },
    /// 远程联调状态变化（开启、停止、命令与卡片计数，设计 harnessRemoteLinkDesign §3）。
    #[serde(rename = "link.state")]
    LinkState { status: Box<super::linkApi::LinkStatus> },
    /// 联调审计新增一条。
    #[serde(rename = "link.audit", rename_all = "camelCase")]
    LinkAudit { bindingId: String, entry: super::linkApi::LinkAuditEntry },
    /// 远端来信新增或状态变化（联调会话所在的页面据此代办投递，设计 §9.2）。
    #[serde(rename = "link.message")]
    LinkMessage { message: Box<super::linkApi::LinkMessageView> },
    /// 工作树工程已归档（本机工作树已删除）；来自对话工具时界面据此把它移出左侧工程列表。
    #[serde(rename = "sync.worktreeArchived", rename_all = "camelCase")]
    SyncWorktreeArchived {
        bindingId: String,
        localDirectory: String,
        /// 会话并入的主工程目录。
        parentDirectory: String,
        source: super::syncApi::SyncWorktreeProjectSource,
    },
}

/// 可选远端助手的授权状态（每台主机一份，存于主机档案；未设置时不上传、不使用）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HelperConsent {
    #[default]
    Unset,
    Allowed,
    Declined,
}

impl HelperConsent {
    pub(crate) fn isUnset(&self) -> bool {
        *self == Self::Unset
    }
}

/// `POST /hosts/:hostId/helper`：主人对可选远端助手的选择（只接受 `allowed` / `declined`）。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HelperConsentRequest {
    pub consent: HelperConsent,
}

/// `GET /hosts/:hostId/selfCheck`：这台主机看起来是否就是本机（设计 harnessRemoteLinkDesign §10，`L-D11`）。只警告、不阻断。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfHostCheck {
    pub selfHost: bool,
    /// 命中的条件（回环地址、本机网卡地址、与本机 sshd 相同的主机指纹）。
    pub reasons: Vec<String>,
}

/// 助手的运行状态：`off` 未允许；`idle` 已允许但尚未启动（未连接或尚未用到）；`active` 运行中；`fallback` 已回退无代理方案。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HelperState {
    Off,
    Idle,
    Active,
    Fallback,
}

/// 本机可用的助手包信息（用于确认卡展示体积）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HelperArtifactInfo {
    pub version: String,
    pub sizeBytes: u64,
    /// 已通过发布签名验证；仅开发构建可能为 `false`。
    pub signed: bool,
}

/// `GET /hosts/:hostId/helper`：授权、已部署版本、运行状态与回退原因。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HelperStatus {
    pub hostId: String,
    pub consent: HelperConsent,
    pub state: HelperState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deployedVersion: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact: Option<HelperArtifactInfo>,
    /// 远端部署位置（固定写法，不含本机路径）。
    pub location: String,
    /// 当前会话累计收发的字节数（用于核对增量传输）。
    pub bytesIn: u64,
    pub bytesOut: u64,
}
