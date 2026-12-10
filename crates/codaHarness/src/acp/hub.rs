//! 应用级 `AcpHub`：每个供应商（`AcpVendor`）一个中枢，按工程目录隔离托管该供应商的 ACP 连接（官方 `agy acp`、`dsh acp`，
//! 子进程 `cwd` 绑定为各自工程目录），管理会话状态、历史回放、权限/提问挂起回执与单条多路复用事件流。

use super::AcpError;
use super::inject::{InjectOptions, McpInjector};
use super::vendor::{AcpVendor, AcpVendorId, LaunchSpec, VendorFeatures, VendorProbe, clientName};
use crate::quota::AccountQuota;
use super::api::{
    AcpAgentCapabilities, AcpAuthMethod, AcpAuthRequest, AcpAuthResponse, AcpAuthState,
    AcpCloseSessionRequest, AcpConfigOption, AcpContextUsage, AcpCreateSessionRequest,
    AcpElicitReplyRequest, AcpElicitRequest, AcpListSessionsRequest, AcpListSessionsResponse,
    AcpMessage, AcpMessageAttachment, AcpMessagePart, AcpOpenSessionRequest,
    AcpPermissionReplyRequest, AcpPermissionRequest, AcpPlanEntry, AcpPromptAttachment,
    AcpPromptCapabilities, AcpPromptRequest, AcpPromptResponse, AcpSessionDetail,
    AcpSetConfigRequest, AcpSetConfigResponse, AcpSettings, AcpSettingsUpdateRequest,
    AcpSessionSummary, AcpSlashCommand, AcpStatusResponse, AcpStreamEvent, AcpTierInfo,
    AcpRouterState, AcpRouterStatus, AcpToolCall, AcpUsage, AcpVersionCheck,
};
use super::api::AcpLiveKind;
use super::dshHost::{DshLiveEvent, DshLiveKind, DshPluginEvent};
use super::live::{LiveState, LiveStep};
use super::dshLog;
use super::dshRouter::{Change, RouterEntry, RouterView, fullAccessPreset, presetModeOption, workspacePreset};
use super::mapper::{
    extractContentText, extractFocusFromTool, extractRichContentPart, extractStepsFromTool,
    isAuthRequiredError, isModeOption, parseCommands, parseConfigOptions, parseContextUsage,
    parseElicitRequest, parseInitializeResult, parsePermissionRequest, parsePlanUpdate,
    parseSessionList, parseSessionOptions, parseTierInfo, parseToolCall, parseUsage,
};
use super::protocol::{AcpConnection, InboundMessage, JsonRpcError};
use crate::validateCodingDirectory;
use base64::Engine as _;
use bytes::Bytes;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{Notify, mpsc, watch};
use uuid::Uuid;

const initTimeout: Duration = Duration::from_secs(20);
const rpcTimeout: Duration = Duration::from_secs(30);
const authTimeout: Duration = Duration::from_secs(300);
const maxFileAttachmentBytes: u64 = 512 * 1024;
const maxBinaryFileAttachmentBytes: u64 = 10 * 1024 * 1024;
const maxImageAttachmentBase64Bytes: usize = 22 * 1024 * 1024;
const maxAudioAttachmentBase64Bytes: usize = 22 * 1024 * 1024;
// 每条事件流最多排队的行数：流式输出时增量很密，页面忙（切换工程、渲染长对话）的一两秒里容易积压上百条。
const streamChannelCapacity: usize = 4096;
// ACT: 较早的 agy（1.5.14 及以前）在后台命令还在跑时就结束回合，命令跑完后自己醒来接着输出，这段输出没有开始与结束信号，
// 安静这么久才算它说完。上限：中途停顿超过这个时长时后台运行态会先收起、再有输出时重新亮起；ACP 有了空闲信号后改用信号。
const autonomousQuiet: Duration = Duration::from_secs(15);

/// 打开事件流后的句柄；页面断开时调用 `AcpHub::closeStream(&streamId)` 释放。
pub struct AcpEventStream {
    pub streamId: String,
    pub lines: mpsc::Receiver<Bytes>,
}

struct PendingPermission {
    request: AcpPermissionRequest,
    rpcId: Value,
    conn: Arc<AcpConnection>,
}

struct PendingElicit {
    request: AcpElicitRequest,
    rpcId: Value,
    conn: Arc<AcpConnection>,
}

#[derive(Clone, Debug)]
pub struct AcpPulseRunningSession {
    pub sessionId: String,
    pub directory: String,
    pub title: String,
    pub startedAtMs: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct AcpPulsePendingItem {
    pub kind: &'static str,
    pub requestId: String,
    pub sessionId: String,
    pub directory: String,
    pub title: String,
    pub toolName: String,
}

#[derive(Clone, Debug, Default)]
pub struct AcpPulseSnapshot {
    /// 快照所属的供应商（`agy` / `dsh`），脉搏条跳转时据此选中枢。
    pub vendor: &'static str,
    pub running: Vec<AcpPulseRunningSession>,
    pub pending: Vec<AcpPulsePendingItem>,
}

#[derive(Clone)]
struct SessionState {
    sessionId: String,
    directory: String,
    title: String,
    running: bool,
    activePrompts: usize,
    startedAtMs: Option<i64>,
    replaying: bool,
    /// 该会话是否已在对应工程的 `agy` 进程中创建或载入并保持活跃；该进程断开或重启时清零。
    loaded: bool,
    /// 该会话当前绑定的工程专属 `agy acp` 连接；用于精确路由与单工程断线隔离。
    conn: Option<Arc<AcpConnection>>,
    configOptions: Vec<AcpConfigOption>,
    /// 会话模式来自旧版 ACP `modes`（agy 的 `configOptions` 里没有模式项）：切换走 `session/set_mode`。
    legacyModes: bool,
    /// 会话模式项是由模型路由插件上报的权限预设合成的（`dsh`）：切换走插件，`dsh` 自己更新配置项时保留它。
    presetMode: bool,
    commands: Vec<AcpSlashCommand>,
    tier: Option<AcpTierInfo>,
    messages: Vec<AcpMessage>,
    usage: Option<AcpUsage>,
    contextUsage: Option<AcpContextUsage>,
    plan: Vec<AcpPlanEntry>,
    focus: Option<String>,
    stopReason: Option<String>,
    /// 本会话注入的远程工具包授权（`A-D11`）；会话关闭、重新载入或 agy 断开时吊销。
    toolkitGrant: Option<String>,
    /// 实时收到、还没跑完的非守护命令（`execute` 类工具调用）；回合结束时它们还在跑就是后台任务。
    openCommands: HashSet<String>,
    /// 没有进行中的回合时 agy 仍在输出或发卡片（后台命令跑完后自己醒来接着汇报）；`lastActivity` 后安静满
    /// `autonomousQuiet` 即算说完。
    autonomous: bool,
    lastActivity: Instant,
    /// 最近一次推给页面的后台运行态：没有进行中的回合，但还有后台命令在跑或 agy 自己在接着输出。
    background: bool,
    /// 最近一次被访问、发消息或收到更新的时间（用于 `--process-per-session` 下的空闲 worker 回收）。
    lastTouched: Instant,
    /// 当前会话经 `coda-browser` 工具包（含子代理调用）打开的受控浏览器会话 ID。
    browserSessionId: Option<String>,
    /// `dsh` 正在生成、还没定稿的实时内容与对账状态（`live.rs`）。
    live: LiveState,
}

impl SessionState {
    fn new(sessionId: String, directory: String) -> Self {
        let now = Instant::now();
        Self {
            sessionId,
            directory,
            title: String::new(),
            running: false,
            activePrompts: 0,
            startedAtMs: None,
            replaying: false,
            loaded: false,
            conn: None,
            configOptions: Vec::new(),
            legacyModes: false,
            presetMode: false,
            commands: Vec::new(),
            tier: None,
            messages: Vec::new(),
            usage: None,
            contextUsage: None,
            plan: Vec::new(),
            focus: None,
            stopReason: None,
            toolkitGrant: None,
            openCommands: HashSet::new(),
            autonomous: false,
            lastActivity: now,
            background: false,
            lastTouched: now,
            browserSessionId: None,
            live: LiveState::default(),
        }
    }

    fn backgroundNow(&self) -> bool {
        !self.running && self.activePrompts == 0 && (!self.openCommands.is_empty() || self.autonomous)
    }

    /// 取消、出错、断开或重新载入后 agy 那边已没有这些后台命令，清掉跟踪。
    fn clearBackground(&mut self) {
        self.openCommands.clear();
        self.autonomous = false;
    }

    /// 记下一次输出；没有进行中的回合时算 agy 自己接着输出，返回是否刚开始、需要起收尾计时。
    fn noteActivity(&mut self) -> bool {
        self.lastActivity = Instant::now();
        if self.running || self.activePrompts > 0 || self.autonomous {
            return false;
        }
        self.autonomous = true;
        true
    }

    /// 守护命令（如开发服务器）本就常驻、回合照常结束，不算后台任务；带唤醒计时（`NotificationTimeoutSeconds`）的
    /// 守护命令说明 agy 打算回来汇报，照样算。
    fn trackCommand(&mut self, tool: &AcpToolCall) {
        let open = matches!(tool.status.as_str(), "pending" | "in_progress");
        let command = tool.kind == "execute" || tool.name == "run_command";
        let daemon = tool.args.get("IsDaemon").and_then(Value::as_bool) == Some(true);
        let wakeup = tool.args.get("NotificationTimeoutSeconds").and_then(Value::as_f64).is_some_and(|secs| secs > 0.0);
        if open && command && (!daemon || wakeup) {
            self.openCommands.insert(tool.toolCallId.clone());
        } else {
            self.openCommands.remove(&tool.toolCallId);
        }
    }

    /// 换上内核给的新配置项。模式来自旧版 `modes` 或权限预设时内核的配置项里没有它，保留合成的那一项。
    fn replaceConfigOptions(&mut self, mut options: Vec<AcpConfigOption>) {
        if (self.legacyModes || self.presetMode)
            && !options.iter().any(isModeOption)
            && let Some(mode) = self.configOptions.iter().find(|o| isModeOption(o)).cloned()
        {
            options.push(mode);
        }
        self.configOptions = options;
    }

    /// 按插件上报的预设表与本会话当前预设合成（或更新）「权限」模式项；表或当前预设还不知道时不动。返回配置项是否有变化。
    fn syncPresetMode(&mut self, table: Option<&[String]>, current: Option<&str>) -> bool {
        let (Some(table), Some(current)) = (table, current) else {
            return false;
        };
        if table.is_empty() {
            return false;
        }
        let option = presetModeOption(table, current);
        self.presetMode = true;
        match self.configOptions.iter_mut().find(|o| isModeOption(o)) {
            Some(existing) => {
                let same = existing.currentValue == option.currentValue
                    && existing.options.len() == option.options.len()
                    && existing.options.iter().zip(&option.options).all(|(a, b)| a.value == b.value);
                if same {
                    return false;
                }
                *existing = option;
            }
            None => self.configOptions.push(option),
        }
        true
    }

    fn ensureAssistantMessage(&mut self, createdAt: u64) -> &mut AcpMessage {
        let needNew = self
            .messages
            .last()
            .is_none_or(|msg| msg.role != "assistant");
        if needNew {
            self.messages.push(AcpMessage {
                id: Uuid::new_v4().to_string(),
                role: "assistant".to_owned(),
                text: String::new(),
                parts: Vec::new(),
                attachments: Vec::new(),
                createdAt,
            });
        } else if createdAt > 0
            && let Some(last) = self.messages.last_mut()
            && last.createdAt == 0
        {
            last.createdAt = createdAt;
        }
        self.messages.last_mut().expect("assistant message pushed")
    }

    fn pushUserChunk(&mut self, text: &str, createdAt: u64) {
        let needNew = self.messages.last().is_none_or(|msg| msg.role != "user");
        if needNew {
            self.messages.push(AcpMessage {
                id: Uuid::new_v4().to_string(),
                role: "user".to_owned(),
                text: text.to_owned(),
                parts: Vec::new(),
                attachments: Vec::new(),
                createdAt,
            });
        } else if let Some(last) = self.messages.last_mut() {
            if last.createdAt == 0 && createdAt > 0 {
                last.createdAt = createdAt;
            }
            last.text.push_str(text);
        }
    }

    fn pushAssistantText(&mut self, delta: &str, createdAt: u64) {
        let msg = self.ensureAssistantMessage(createdAt);
        msg.text.push_str(delta);
        if let Some(AcpMessagePart::Text { text }) = msg.parts.last_mut() {
            text.push_str(delta);
        } else {
            msg.parts.push(AcpMessagePart::Text {
                text: delta.to_owned(),
            });
        }
    }

    fn pushAssistantThinking(&mut self, delta: &str, createdAt: u64) {
        let msg = self.ensureAssistantMessage(createdAt);
        if let Some(AcpMessagePart::Thinking { text }) = msg.parts.last_mut() {
            text.push_str(delta);
        } else {
            msg.parts.push(AcpMessagePart::Thinking {
                text: delta.to_owned(),
            });
        }
    }

    fn pushAssistantPart(&mut self, part: AcpMessagePart, createdAt: u64) {
        let msg = self.ensureAssistantMessage(createdAt);
        msg.parts.push(part);
    }

    /// 执行实时对账的结果：转正的块单独成段（页面上它本来就是单独的一段），多出的后缀照常并入并下发。
    fn applyLive(&mut self, steps: Vec<LiveStep>, createdAt: u64, out: &mut Vec<AcpStreamEvent>) {
        for step in steps {
            match step {
                LiveStep::Emit(event) => out.push(*event),
                LiveStep::Commit { kind, text } => {
                    let msg = self.ensureAssistantMessage(createdAt);
                    match kind {
                        AcpLiveKind::Thinking => msg.parts.push(AcpMessagePart::Thinking { text }),
                        AcpLiveKind::Text => {
                            msg.text.push_str(&text);
                            msg.parts.push(AcpMessagePart::Text { text });
                        }
                        AcpLiveKind::Tool => {}
                    }
                }
                LiveStep::Append { kind, text } => match kind {
                    AcpLiveKind::Thinking => {
                        self.pushAssistantThinking(&text, createdAt);
                        out.push(AcpStreamEvent::TurnThinking { sessionId: self.sessionId.clone(), delta: text });
                    }
                    AcpLiveKind::Text => {
                        self.pushAssistantText(&text, createdAt);
                        out.push(AcpStreamEvent::TurnText { sessionId: self.sessionId.clone(), delta: text });
                    }
                    AcpLiveKind::Tool => {}
                },
            }
        }
    }

    /// 按工具调用 ID 找会话里已有的工具调用。
    fn findTool(&self, toolCallId: &str) -> Option<&AcpToolCall> {
        self.messages
            .iter()
            .rev()
            .flat_map(|msg| msg.parts.iter().rev())
            .find_map(|part| match part {
                AcpMessagePart::Tool { tool } if tool.toolCallId == toolCallId => Some(tool.as_ref()),
                _ => None,
            })
    }

    fn upsertToolCall(&mut self, incoming: AcpToolCall, createdAt: u64) -> AcpToolCall {
        // 后台命令可能在主人发了新消息之后才跑完：按 id 在全部消息里找，找不到才挂到最后一条助手消息。
        let existing = self
            .messages
            .iter_mut()
            .rev()
            .flat_map(|msg| msg.parts.iter_mut().rev())
            .find_map(|part| match part {
                AcpMessagePart::Tool { tool } if tool.toolCallId == incoming.toolCallId => Some(tool.as_mut()),
                _ => None,
            });
        if let Some(tool) = existing {
            if !incoming.name.is_empty() {
                tool.name = incoming.name;
            }
            if !incoming.title.is_empty() {
                tool.title = incoming.title;
            }
            if !incoming.kind.is_empty() && incoming.kind != "other" {
                tool.kind = incoming.kind;
            }
            tool.status = incoming.status;
            if incoming.args.as_object().is_some_and(|m| !m.is_empty()) {
                tool.args = incoming.args;
            }
            if incoming.output.is_some() {
                tool.output = incoming.output;
            }
            if !incoming.diffs.is_empty() {
                tool.diffs = incoming.diffs;
            }
            if !incoming.locations.is_empty() {
                tool.locations = incoming.locations;
            }
            if !incoming.locationDetails.is_empty() {
                tool.locationDetails = incoming.locationDetails;
            }
            if !incoming.media.is_empty() {
                tool.media = incoming.media;
            }
            if !incoming.resourceLinks.is_empty() {
                tool.resourceLinks = incoming.resourceLinks;
            }
            if !incoming.terminalIds.is_empty() {
                tool.terminalIds = incoming.terminalIds;
            }
            return tool.clone();
        }
        let msg = self.ensureAssistantMessage(createdAt);
        msg.parts.push(AcpMessagePart::Tool {
            tool: Box::new(incoming.clone()),
        });
        incoming
    }
}

struct RuntimeMeta {
    probe: Option<VendorProbe>,
    agentName: Option<String>,
    agentVersion: Option<String>,
    authState: AcpAuthState,
    authMethods: Vec<AcpAuthMethod>,
    tier: Option<AcpTierInfo>,
    promptCapabilities: AcpPromptCapabilities,
    capabilities: AcpAgentCapabilities,
    supportsSystemPromptAppend: bool,
    launchArgs: Vec<String>,
    lastError: Option<(Option<String>, String)>,
}

impl Default for RuntimeMeta {
    fn default() -> Self {
        Self {
            probe: None,
            agentName: None,
            agentVersion: None,
            authState: AcpAuthState::Unknown,
            authMethods: Vec::new(),
            tier: None,
            promptCapabilities: AcpPromptCapabilities::default(),
            capabilities: AcpAgentCapabilities::default(),
            supportsSystemPromptAppend: false,
            launchArgs: Vec::new(),
            lastError: None,
        }
    }
}

enum ConnSlot {
    Connecting(watch::Receiver<bool>),
    Ready(Arc<AcpConnection>),
}

impl ConnSlot {
    fn aliveConn(&self) -> Option<&Arc<AcpConnection>> {
        match self {
            Self::Ready(conn) if !conn.isClosed() => Some(conn),
            _ => None,
        }
    }

    fn isSameConnecting(&self, rx: &watch::Receiver<bool>) -> bool {
        matches!(self, Self::Connecting(cur) if cur.same_channel(rx))
    }
}

/// 按规范化工程目录隔离的 `agy acp` 连接池（仅由短同步锁保护，不在持锁期间执行 I/O 或 RPC）：
/// - `workspaces`：每个工程目录对应独立 `agy acp` 子进程（启动 `cwd` 即该工程目录），
///   避免 `agy` 在单进程内跨工程累积 Active Workspaces 或将宿主启动目录混入工作区与规则；
/// - `control`：仅在尚无活跃工程连接时承接无目录管理请求（`status` / `authenticate` / `listSessions`），
///   绝不承载具体工程的 `session/new` 或 `session/load`。
#[derive(Default)]
struct ConnPool {
    workspaces: HashMap<String, ConnSlot>,
    control: Option<ConnSlot>,
    controlUsers: usize,
}

impl ConnPool {
    fn hasAlive(&self) -> bool {
        self.workspaces.values().any(|s| s.aliveConn().is_some())
            || self.control.as_ref().is_some_and(|s| s.aliveConn().is_some())
    }

    fn anyAliveWorkspace(&self) -> Option<Arc<AcpConnection>> {
        self.workspaces.values().find_map(|s| s.aliveConn().cloned())
    }

    fn hasAliveWorkspace(&self) -> bool {
        self.workspaces.values().any(|s| s.aliveConn().is_some())
    }

    fn takeReadyControl(&mut self) -> Option<Arc<AcpConnection>> {
        match self.control {
            Some(ConnSlot::Ready(_)) => match self.control.take() {
                Some(ConnSlot::Ready(conn)) => Some(conn),
                _ => None,
            },
            _ => None,
        }
    }

    fn removeConn(&mut self, target: &Arc<AcpConnection>) -> bool {
        let mut removed = false;
        if matches!(&self.control, Some(ConnSlot::Ready(c)) if Arc::ptr_eq(c, target)) {
            self.control = None;
            removed = true;
        }
        let before = self.workspaces.len();
        self.workspaces
            .retain(|_, slot| !matches!(slot, ConnSlot::Ready(c) if Arc::ptr_eq(c, target)));
        if self.workspaces.len() != before {
            removed = true;
        }
        removed
    }

    fn takeAll(&mut self) -> Vec<Arc<AcpConnection>> {
        let mut list = Vec::with_capacity(self.workspaces.len() + 1);
        if let Some(ConnSlot::Ready(ctrl)) = self.control.take() {
            list.push(ctrl);
        }
        for (_, slot) in self.workspaces.drain() {
            if let ConnSlot::Ready(conn) = slot {
                list.push(conn);
            }
        }
        list
    }
}

/// 异步在阻塞池关闭单条连接，避免在持锁或 Tokio worker 线程上阻塞等待进程退出与线程 join。
fn spawnShutdown(conn: Arc<AcpConnection>) {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(move || conn.shutdown());
    } else {
        conn.shutdown();
    }
}

/// 借用 `control` 连接期间的在途守卫：既阻止在途认证/探测时被顺手回收，
/// 又在最后一位借用者释放且已有活跃工程连接时立即退休闲置的 `control` 进程。
struct ControlGuard {
    hub: Arc<AcpHub>,
}

impl ControlGuard {
    fn new(hub: Arc<AcpHub>) -> Self {
        Self { hub }
    }
}

impl Drop for ControlGuard {
    fn drop(&mut self) {
        let retired = {
            let mut pool = self.hub.conns.lock();
            pool.controlUsers = pool.controlUsers.saturating_sub(1);
            if pool.controlUsers == 0 && pool.hasAliveWorkspace() {
                pool.takeReadyControl()
            } else {
                None
            }
        };
        if let Some(ctrl) = retired {
            spawnShutdown(ctrl);
        }
    }
}

/// 连接占位守卫：确保 `spawnConnected` 失败或所在 Future 被取消时，及时撤回 `Connecting` 槽位并唤醒等待方。
struct ConnectingGuard {
    hub: Arc<AcpHub>,
    workspaceKey: Option<String>,
    tx: watch::Sender<bool>,
    rx: watch::Receiver<bool>,
    committed: bool,
}

impl ConnectingGuard {
    fn new(
        hub: Arc<AcpHub>,
        workspaceKey: Option<String>,
        tx: watch::Sender<bool>,
        rx: watch::Receiver<bool>,
    ) -> Self {
        Self {
            hub,
            workspaceKey,
            tx,
            rx,
            committed: false,
        }
    }

    fn finish(mut self) {
        self.committed = true;
        let _ = self.tx.send(true);
    }
}

impl Drop for ConnectingGuard {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        {
            let mut pool = self.hub.conns.lock();
            match &self.workspaceKey {
                Some(key) => {
                    if pool.workspaces.get(key).is_some_and(|s| s.isSameConnecting(&self.rx)) {
                        pool.workspaces.remove(key);
                    }
                }
                None => {
                    if pool.control.as_ref().is_some_and(|s| s.isSameConnecting(&self.rx)) {
                        pool.control = None;
                    }
                }
            }
        }
        let _ = self.tx.send(true);
    }
}

/// 启动守卫：确保 `spawnConnected` 在 `initialize` 握手完成前失败或所属 Future 被取消时，
/// 同步清理覆盖层与模型桥登记，并经阻塞池异步关闭可能已启动的子进程。
struct SpawnGuard {
    hub: Arc<AcpHub>,
    spec: Option<LaunchSpec>,
    conn: Option<Arc<AcpConnection>>,
}

impl SpawnGuard {
    fn new(hub: Arc<AcpHub>, spec: LaunchSpec) -> Self {
        Self {
            hub,
            spec: Some(spec),
            conn: None,
        }
    }

    fn setConn(&mut self, conn: Arc<AcpConnection>) {
        self.conn = Some(conn);
    }

    fn disarm(&mut self) -> Option<LaunchSpec> {
        self.conn = None;
        self.spec.take()
    }
}

impl Drop for SpawnGuard {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            spawnShutdown(conn);
        }
        if let Some(spec) = self.spec.take() {
            self.hub.releaseSpec(&spec);
        }
    }
}

const maxHistoryProbes: usize = 512;
const maxSessionLoadLocks: usize = 256;
const maxEarlyUpdates: usize = 64;
const earlyUpdateTtl: Duration = Duration::from_secs(60);
/// `dsh` 的 `session/list` 每页约 100 条，列会话最多翻这么多页。
const maxListPages: usize = 20;
const maxHiddenSessions: usize = 512;
/// 按工程目录保留的空闲活跃 worker 上限（开启 `--process-per-session` 时回收最久未访问的只读旧会话，内存记录保留）。
const maxWarmSessionsPerWorkspace: usize = 4;
const probeLoadTimeout: Duration = Duration::from_secs(10);
const probeCloseTimeout: Duration = Duration::from_secs(5);
const usageCacheTtlMs: i64 = 30_000;
/// 新建 / 续接 `dsh` 会话后最多等多久，让模型路由插件连上并报出权限预设（超时就照常返回，预设随事件补上）。
const routerWait: Duration = Duration::from_secs(3);

/// 注入 `coda-browser` 时经 ACP `_meta.antigravity.systemPrompt.append` 附加的静态策略（零动态字段，不破坏前缀缓存）：
/// 引导主会话把网页浏览/多步交互委派给 `Model: "flash"` 子代理（`gemini-4-hydrogen`）执行，避免重型主模型直接吞入大段 DOM 快照与截图；
/// 子代理自身直接调用 `coda-browser` 而不递归。
const agyBrowserDelegationAppend: &str = "When web browsing or interactive page inspection via the `coda-browser` MCP server (`browser` tool) is needed: if you are the main agent, delegate the browsing task using `invoke_subagent` with `TypeName: \"self\"`, `Role: \"Browser Operator\"`, and `Model: \"flash\"` (which runs on the fast `gemini-4-hydrogen` model), passing the target URL, goal, and any existing `browserSessionId`, and instructing the subagent to call `coda-browser` directly and return concise findings plus the `browserSessionId` (leave the browser open unless closing is requested). If you are already running as a delegated Browser Operator subagent, call the `coda-browser` `browser` tool directly and do NOT invoke another subagent. For a single quick `close` action, you may call `coda-browser` directly.";

struct ProbeEntry {
    sawHistory: bool,
    rx: watch::Receiver<bool>,
}

/// 探测守卫：确保只读历史探测结束、取消或失败时及时移出 `probingSessions` 并唤醒等待的 `openSession`。
struct ProbeGuard {
    hub: Arc<AcpHub>,
    sessionId: String,
    tx: watch::Sender<bool>,
}

impl Drop for ProbeGuard {
    fn drop(&mut self) {
        self.hub.probingSessions.lock().remove(&self.sessionId);
        let _ = self.tx.send(true);
    }
}

struct EarlySessionUpdates {
    connPtr: usize,
    updatedAt: Instant,
    configOptions: Option<Vec<AcpConfigOption>>,
    currentModeId: Option<String>,
    commands: Option<Vec<AcpSlashCommand>>,
    contextUsage: Option<AcpContextUsage>,
    plan: Option<Vec<AcpPlanEntry>>,
    title: Option<String>,
}

impl EarlySessionUpdates {
    fn new(connPtr: usize) -> Self {
        Self {
            connPtr,
            updatedAt: Instant::now(),
            configOptions: None,
            currentModeId: None,
            commands: None,
            contextUsage: None,
            plan: None,
            title: None,
        }
    }
}

fn applyEarlyUpdates(state: &mut SessionState, early: EarlySessionUpdates) {
    if let Some(options) = early.configOptions
        && !options.is_empty()
    {
        let hasMode = options.iter().any(isModeOption);
        state.replaceConfigOptions(options);
        if hasMode {
            state.legacyModes = false;
        }
    }
    if let Some(modeId) = early.currentModeId
        && let Some(option) = state.configOptions.iter_mut().find(|o| isModeOption(o))
    {
        option.currentValue = modeId;
    }
    if let Some(commands) = early.commands {
        state.commands = commands;
    }
    if let Some(contextUsage) = early.contextUsage {
        state.contextUsage = Some(contextUsage);
    }
    if let Some(plan) = early.plan {
        state.plan = plan;
    }
    if state.title.is_empty()
        && let Some(title) = early.title
        && !title.is_empty()
    {
        state.title = title;
    }
}

/// 在途新建/分叉会话守卫：标记该连接正在等待 `session/new` 或 `session/fork` 返回，
/// 允许 `handleSessionUpdate` 暂存先于结果帧到达的初始化与配置通知；全部在途创建结束后清理该连接残留暂存。
struct PendingCreationGuard {
    hub: Arc<AcpHub>,
    connPtr: usize,
}

impl PendingCreationGuard {
    fn new(hub: Arc<AcpHub>, conn: &Arc<AcpConnection>) -> Self {
        let connPtr = Arc::as_ptr(conn) as usize;
        {
            let mut creating = hub.creatingConns.lock();
            *creating.entry(connPtr).or_insert(0) += 1;
        }
        Self { hub, connPtr }
    }
}

impl Drop for PendingCreationGuard {
    fn drop(&mut self) {
        let mut early = self.hub.earlyUpdates.lock();
        let mut creating = self.hub.creatingConns.lock();
        let empty = match creating.get_mut(&self.connPtr) {
            Some(count) if *count > 1 => {
                *count -= 1;
                false
            }
            Some(_) => {
                creating.remove(&self.connPtr);
                true
            }
            None => true,
        };
        if empty {
            early.retain(|_, item| item.connPtr != self.connPtr);
        }
    }
}

pub struct AcpHub {
    vendor: Arc<dyn AcpVendor>,
    /// 供应商能力声明（构造时取一次，之后不变）。
    features: VendorFeatures,
    harnessDir: PathBuf,
    clientVersion: String,
    settings: Mutex<AcpSettings>,
    meta: Mutex<RuntimeMeta>,
    conns: Mutex<ConnPool>,
    sessions: Mutex<HashMap<String, SessionState>>,
    /// `dsh` 实时预览的排序锁：ACP 读取线程、实时分片（HTTP）与回合收尾都会改实时尾巴并广播，
    /// 「算出事件 + 广播」须整体持有它，否则两条线程放开会话锁后的广播可能乱序（页面丢字或留下实时块）。
    /// 总在会话锁之前获取，广播不再取它。
    liveOrder: Mutex<()>,
    /// 记录经 Coda Harness 创建/打开的会话归属目录（仅非机密索引）。
    sessionDirs: Mutex<HashMap<String, String>>,
    /// 用户主动从左栏移除的 ACP 会话 ID（仅非机密索引，防止外部会话在下次刷新时重新出现）。
    hiddenSessions: Mutex<HashSet<String>>,
    /// 只读历史可读性探测缓存：`sessionId -> (updatedAt, hasReadableHistory)`。
    historyProbes: Mutex<HashMap<String, (String, bool)>>,
    /// 当前正在执行只读历史探测的会话；期间其 `session/update` 通知不写入 `sessions`、不向外广播。
    probingSessions: Mutex<HashMap<String, ProbeEntry>>,
    pendingPermissions: Mutex<HashMap<String, PendingPermission>>,
    pendingElicitations: Mutex<HashMap<String, PendingElicit>>,
    streams: Mutex<HashMap<String, mpsc::Sender<Bytes>>>,
    /// 远程工具包注入实现（由宿主装配；未装配时照常传空 `mcpServers`）。
    injector: Mutex<Option<Arc<dyn McpInjector>>>,
    /// 官方 `agy usage --json` 内存额度缓存（仅驻留内存，不落盘；只有提供额度的供应商用）。
    usageCache: Mutex<Option<AccountQuota>>,
    /// 串行化额度刷新请求，避免连点同时拉起多个 `agy usage` 子进程。
    usageLock: tokio::sync::Mutex<()>,
    /// 按 `sessionId` 串行化打开、就绪检查与关闭操作，防止并发重复回放、授权覆盖与 `dsh` 误关在途会话。
    sessionLoadLocks: Mutex<HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>,
    /// `session/new` / `session/fork` 在途创建计数（`connPtr -> count`）；锁序为 `liveOrder -> sessions -> earlyUpdates -> creatingConns`。
    creatingConns: Mutex<HashMap<usize, usize>>,
    /// `session/new` / `session/fork` 返回前到达的未知会话初始化/配置类通知暂存（上限 `maxEarlyUpdates`、TTL `earlyUpdateTtl`）。
    earlyUpdates: Mutex<HashMap<String, EarlySessionUpdates>>,
    /// `dsh` 模型路由插件的进程级状态：模型桥登记号 -> 该进程（工程目录连接）。只在锁内读写、不跨锁持有，
    /// 且持有它时不再去拿 `sessions`（先拷出快照再动会话表）。
    routers: Mutex<HashMap<String, RouterEntry>>,
    /// 登记表有变化时唤醒等待插件就绪的新建 / 续接流程。
    routerWake: Notify,
}

impl AcpHub {
    /// 创建指定供应商的中枢；持久化文件按供应商分开（`agy` 沿用 `acp*.json`，`dsh` 用 `dsh*.json`）。
    pub fn new(
        harnessDir: PathBuf,
        clientVersion: impl Into<String>,
        vendor: Arc<dyn AcpVendor>,
    ) -> Arc<Self> {
        let prefix = vendor.id().filePrefix();
        let settings = loadSettings(&harnessDir, prefix);
        let sessionDirs = loadSessionDirs(&harnessDir, prefix);
        let hiddenSessions = loadHiddenSessions(&harnessDir, prefix);
        let launchArgs = vendor.previewArgs(&settings);
        let meta = RuntimeMeta {
            launchArgs,
            ..Default::default()
        };
        let hub = Arc::new(Self {
            features: vendor.features(),
            vendor,
            harnessDir,
            clientVersion: clientVersion.into(),
            settings: Mutex::new(settings),
            meta: Mutex::new(meta),
            conns: Mutex::new(ConnPool::default()),
            sessions: Mutex::new(HashMap::new()),
            liveOrder: Mutex::new(()),
            sessionDirs: Mutex::new(sessionDirs),
            hiddenSessions: Mutex::new(hiddenSessions),
            historyProbes: Mutex::new(HashMap::new()),
            probingSessions: Mutex::new(HashMap::new()),
            pendingPermissions: Mutex::new(HashMap::new()),
            pendingElicitations: Mutex::new(HashMap::new()),
            streams: Mutex::new(HashMap::new()),
            injector: Mutex::new(None),
            usageCache: Mutex::new(None),
            usageLock: tokio::sync::Mutex::new(()),
            sessionLoadLocks: Mutex::new(HashMap::new()),
            creatingConns: Mutex::new(HashMap::new()),
            earlyUpdates: Mutex::new(HashMap::new()),
            routers: Mutex::new(HashMap::new()),
            routerWake: Notify::new(),
        });
        // 上次运行遗留的覆盖层（含一次性引导令牌）先清掉，再把插件事件的接收器交给供应商。
        hub.vendor.sweepStale();
        let weak = Arc::downgrade(&hub);
        hub.vendor.setPluginSink(Arc::new(move |ticket, event| {
            if let Some(hub) = weak.upgrade() {
                hub.onPluginEvent(ticket, event);
            }
        }));
        hub
    }

    /// 装配远程/协作空间/浏览器工具包注入（宿主在创建中枢后调用一次），并订阅受控浏览器活动以联动父会话画面。
    pub fn setMcpInjector(self: &Arc<Self>, injector: Arc<dyn McpInjector>) {
        let weak = Arc::downgrade(self);
        injector.setBrowserSink(Arc::new(move |grantId, browserSessionId| {
            if let Some(hub) = weak.upgrade() {
                hub.onBrowserActivity(grantId, browserSessionId);
            }
        }));
        *self.injector.lock() = Some(injector);
    }

    /// 受控浏览器工具包上报该授权关联的浏览器会话变化（含子代理调用 `coda-browser`）。
    fn onBrowserActivity(&self, grantId: &str, browserSessionId: Option<String>) {
        let updated = {
            let mut guard = self.sessions.lock();
            guard
                .values_mut()
                .find(|s| s.toolkitGrant.as_deref() == Some(grantId))
                .and_then(|state| {
                    if state.browserSessionId == browserSessionId {
                        return None;
                    }
                    state.browserSessionId = browserSessionId.clone();
                    state.lastTouched = Instant::now();
                    Some(state.sessionId.clone())
                })
        };
        if let Some(sessionId) = updated {
            self.broadcast(AcpStreamEvent::SessionUpdated {
                sessionId,
                title: None,
                configOptions: None,
                commands: None,
                running: None,
                usage: None,
                contextUsage: None,
                plan: None,
                focus: None,
                background: None,
                router: None,
                browserSessionId: Some(browserSessionId.unwrap_or_default()),
            });
        }
    }

    fn supportsProcessPerSession(&self) -> bool {
        self.vendor.id() == AcpVendorId::Agy
            && self
                .meta
                .lock()
                .probe
                .as_ref()
                .is_some_and(|p| p.supportsProcessPerSession)
    }

    /// 注入 `coda-browser` 且 `agy` 通告支持 `_meta.antigravity.systemPrompt.append` 时附加静态浏览器子代理委派指令。
    fn attachAgySessionMeta(&self, params: &mut Value, mcpServers: &[Value]) {
        if self.vendor.id() != AcpVendorId::Agy {
            return;
        }
        if !self.meta.lock().supportsSystemPromptAppend {
            return;
        }
        let hasBrowser = mcpServers
            .iter()
            .any(|item| item.get("name").and_then(Value::as_str) == Some("coda-browser"));
        if !hasBrowser {
            return;
        }
        if let Some(obj) = params.as_object_mut() {
            obj.insert(
                "_meta".to_owned(),
                json!({
                    "antigravity": {
                        "systemPrompt": {
                            "append": agyBrowserDelegationAppend,
                        }
                    }
                }),
            );
        }
    }

    /// 开启 `--process-per-session` 时回收同工程超额的空闲只读会话 worker，保留内存里的消息历史供秒切回看。
    fn evictIdleWorkspaceSessions(&self, directory: &str, keepSessionId: &str) {
        if !self.supportsProcessPerSession() {
            return;
        }
        let key = workspaceKey(directory);
        let evicted: Vec<(String, Option<Arc<AcpConnection>>, Option<String>)> = {
            let mut guard = self.sessions.lock();
            let loadedCount = guard
                .values()
                .filter(|s| s.loaded && workspaceKey(&s.directory) == key)
                .count();
            if loadedCount <= maxWarmSessionsPerWorkspace {
                return;
            }
            let excess = loadedCount - maxWarmSessionsPerWorkspace;
            let mut candidates: Vec<(String, Instant)> = guard
                .values()
                .filter(|s| {
                    s.loaded
                        && !s.running
                        && !s.background
                        && !s.replaying
                        && s.browserSessionId.is_none()
                        && s.sessionId != keepSessionId
                        && workspaceKey(&s.directory) == key
                })
                .map(|s| (s.sessionId.clone(), s.lastTouched))
                .collect();
            candidates.sort_by_key(|(_, touched)| *touched);
            let mut out = Vec::new();
            for (sid, _) in candidates.into_iter().take(excess) {
                if let Some(state) = guard.get_mut(&sid) {
                    state.loaded = false;
                    let conn = state.conn.take();
                    let grant = state.toolkitGrant.take();
                    out.push((sid, conn, grant));
                }
            }
            out
        };
        for (sid, conn, grant) in evicted {
            self.revokeGrant(grant);
            if let Some(conn) = conn
                && !conn.isClosed()
            {
                tokio::spawn(async move {
                    let _ = conn
                        .request(
                            "session/close",
                            json!({ "sessionId": sid }),
                            Some(probeCloseTimeout),
                        )
                        .await;
                });
            }
        }
    }

    /// 为即将建立或载入的会话签发注入条目；设置关闭或宿主不可用时为空。
    fn injectFor(&self, cwd: &str) -> (Vec<Value>, Option<String>) {
        let options = {
            let settings = self.settings.lock();
            InjectOptions {
                remoteToolkit: settings.remoteToolkit,
                workspaceToolkit: settings.workspaceToolkit,
                browserToolkit: settings.browserToolkit,
            }
        };
        if !options.remoteToolkit && !options.workspaceToolkit && !options.browserToolkit {
            return (Vec::new(), None);
        }
        let injector = self.injector.lock().clone();
        match injector.and_then(|i| i.issue(cwd, options)) {
            Some(server) => (server.entries, Some(server.grantId)),
            None => (Vec::new(), None),
        }
    }

    fn revokeGrant(&self, grantId: Option<String>) {
        let Some(grantId) = grantId else { return };
        if let Some(injector) = self.injector.lock().clone() {
            injector.revoke(&grantId);
        }
    }

    /// 本会话的注入授权是否已读过远端不可信内容。
    fn sessionTainted(&self, sessionId: &str) -> bool {
        let grant = self.sessions.lock().get(sessionId).and_then(|s| s.toolkitGrant.clone());
        let injector = self.injector.lock().clone();
        matches!((grant, injector), (Some(grant), Some(injector)) if injector.tainted(&grant))
    }

    pub fn openStream(&self) -> AcpEventStream {
        let streamId = Uuid::new_v4().to_string();
        let (tx, rx) = mpsc::channel(streamChannelCapacity);
        if let Some(hello) = encodeEvent(&AcpStreamEvent::Hello {
            streamId: streamId.clone(),
        }) {
            let _ = tx.try_send(hello);
        }
        // 新建事件流订阅时同步推送当前已知状态（含 initialize 返回的 promptCapabilities / capabilities），
        // 避免页面在轻量探测 `status(false)` 之后、建连完成之前错失能力刷新。
        let connected = self.conns.lock().hasAlive();
        if (connected || self.meta.lock().probe.is_some())
            && let Some(statusLine) = encodeEvent(&AcpStreamEvent::Status {
                status: self.buildStatus(connected),
            })
        {
            let _ = tx.try_send(statusLine);
        }
        self.streams.lock().insert(streamId.clone(), tx);
        AcpEventStream {
            streamId,
            lines: rx,
        }
    }

    pub fn closeStream(&self, streamId: &str) {
        self.streams.lock().remove(streamId);
    }

    fn broadcast(&self, event: AcpStreamEvent) {
        let Some(line) = encodeEvent(&event) else {
            return;
        };
        let mut dead = Vec::new();
        {
            let guard = self.streams.lock();
            for (id, tx) in guard.iter() {
                // 通道已关闭或排满都摘掉这条流。排满时不能悄悄丢掉这一行：丢了「回合结束」会话会一直停在运行中，
                // 丢了增量回复会缺字。摘掉后页面先读完已排队的行、流随即结束，页面重连并按 `hello` 重新同步会话。
                if tx.try_send(line.clone()).is_err() {
                    dead.push(id.clone());
                }
            }
        }
        if !dead.is_empty() {
            let mut guard = self.streams.lock();
            for id in dead {
                guard.remove(&id);
            }
        }
    }

    fn buildStatus(&self, connected: bool) -> AcpStatusResponse {
        let settings = self.settings.lock().clone();
        let meta = self.meta.lock();
        let (errorCode, error) = match &meta.lastError {
            Some((code, msg)) => (code.clone(), Some(msg.clone())),
            None => (None, None),
        };
        let vendorId = self.vendor.id();
        let binaryPath = meta
            .probe
            .as_ref()
            .map(|p| p.binary.to_string_lossy().into_owned());
        let binaryVersion = meta.probe.as_ref().map(|p| p.version.clone());
        let isAgy = vendorId == AcpVendorId::Agy;
        AcpStatusResponse {
            vendor: vendorId,
            vendorFeatures: self.features,
            available: meta.probe.is_some(),
            agyPath: binaryPath.clone().filter(|_| isAgy),
            agyVersion: binaryVersion.clone().filter(|_| isAgy),
            binaryPath,
            binaryVersion,
            versionCheck: meta
                .probe
                .as_ref()
                .filter(|p| !p.verified.is_empty())
                .map(|p| AcpVersionCheck {
                    current: p.version.clone(),
                    supported: p.supported,
                    verified: p.verified.clone(),
                }),
            agentName: meta.agentName.clone(),
            agentVersion: meta.agentVersion.clone(),
            launchArgs: meta.launchArgs.clone(),
            connected,
            // 没有认证流程的供应商（`dsh`）恒为已认证：轻量探测也不必等握手，前端据此决定是否读历史。
            authState: if self.features.auth {
                meta.authState
            } else {
                AcpAuthState::Authenticated
            },
            authMethods: meta.authMethods.clone(),
            tier: meta.tier.clone(),
            error,
            errorCode,
            sandbox: settings.sandbox,
            remoteToolkit: settings.remoteToolkit,
            workspaceToolkit: settings.workspaceToolkit,
            browserToolkit: settings.browserToolkit,
            fullAccess: settings.fullAccess,
            configuredPath: self.vendor.configuredPath(&settings).to_owned(),
            preset: (vendorId == AcpVendorId::Dsh && !settings.preset.is_empty())
                .then(|| settings.preset.clone()),
            promptCapabilities: meta.promptCapabilities.clone(),
            capabilities: meta.capabilities.clone(),
        }
    }

    /// 探测本机官方 `agy` 并按需建立 ACP 握手与认证态检查。
    /// `probeConnect = false` 仅做轻量二进制探测（不常驻子进程），供前端决定是否显示切换入口。
    pub async fn status(self: &Arc<Self>, probeConnect: bool) -> AcpStatusResponse {
        if probeConnect {
            match self.ensureAnyConnected(None).await {
                Ok((conn, _ctrlGuard)) => {
                    self.refreshAuthState(&conn).await;
                    let connected = !conn.isClosed() || self.conns.lock().hasAlive();
                    return self.buildStatus(connected);
                }
                Err(err) => {
                    self.meta.lock().lastError =
                        Some((err.code.map(str::to_owned), err.message));
                    return self.buildStatus(false);
                }
            }
        }
        let needProbe = self.meta.lock().probe.is_none();
        if needProbe {
            let settings = self.settings.lock().clone();
            let vendor = self.vendor.clone();
            let probed = tokio::task::spawn_blocking(move || vendor.probe(&settings)).await;
            match probed {
                Ok(Ok(info)) => {
                    let mut meta = self.meta.lock();
                    meta.probe = Some(info);
                    if meta
                        .lastError
                        .as_ref()
                        .and_then(|(code, _)| code.as_deref())
                        .is_some_and(isProbeFailureCode)
                    {
                        meta.lastError = None;
                    }
                }
                Ok(Err(err)) => {
                    let mut meta = self.meta.lock();
                    meta.probe = None;
                    meta.lastError = Some((err.code.map(str::to_owned), err.message));
                }
                Err(_) => {}
            }
        }
        let connected = self.conns.lock().hasAlive();
        self.buildStatus(connected)
    }

    /// 更新非机密配置：供应商认定需要重启的项（`agy` 为 `agyPath` / `sandbox` / `fullAccess`）变更时重启托管进程；
    /// `remoteToolkit` / `workspaceToolkit` / `browserToolkit` 只影响之后新建或载入的会话（不断开内核进程）：
    /// 已载入的会话标记为待重新载入，下次打开时按新开关注入并吊销旧授权。`agyPath` / `sandbox` 只对 `agy` 生效，
    /// `path` / `preset` 只对 `dsh` 生效，另一供应商忽略。
    pub async fn updateSettings(
        self: &Arc<Self>,
        patch: AcpSettingsUpdateRequest,
    ) -> Result<AcpStatusResponse, AcpError> {
        let (restart, toolkitChanged) = {
            let mut cur = self.settings.lock();
            let before = cur.clone();
            match self.vendor.id() {
                AcpVendorId::Agy => {
                    if let Some(path) = patch.agyPath {
                        cur.agyPath = path.trim().to_owned();
                    }
                    if let Some(sandbox) = patch.sandbox {
                        cur.sandbox = sandbox;
                    }
                }
                AcpVendorId::Dsh => {
                    if let Some(path) = patch.path {
                        cur.path = path.trim().to_owned();
                    }
                    if let Some(preset) = patch.preset {
                        cur.preset = preset.trim().to_owned();
                    }
                }
            }
            if let Some(remoteToolkit) = patch.remoteToolkit {
                cur.remoteToolkit = remoteToolkit;
            }
            if let Some(workspaceToolkit) = patch.workspaceToolkit {
                cur.workspaceToolkit = workspaceToolkit;
            }
            if let Some(browserToolkit) = patch.browserToolkit {
                cur.browserToolkit = browserToolkit;
            }
            if let Some(fullAccess) = patch.fullAccess {
                cur.fullAccess = fullAccess;
            }
            if *cur != before {
                saveSettings(&self.harnessDir, self.vendor.id().filePrefix(), &cur)?;
                self.meta.lock().launchArgs = self.vendor.previewArgs(&cur);
            }
            let restart = self.vendor.restartsOn(&before, &cur);
            let toolkitChanged = cur.remoteToolkit != before.remoteToolkit
                || cur.workspaceToolkit != before.workspaceToolkit
                || cur.browserToolkit != before.browserToolkit;
            (restart, toolkitChanged)
        };

        // 工具包开关变了：已载入的会话下次打开时重新 `session/load`，按新开关注入并吊销旧授权，
        // 关掉的工具包在重开会话后即失效（openSession 对已载入会话直接复用内存态）。
        if toolkitChanged && !restart {
            for state in self.sessions.lock().values_mut() {
                state.loaded = false;
            }
        }

        if restart {
            self.disconnectAll().await;
            self.historyProbes.lock().clear();
            *self.usageCache.lock() = None;
            self.meta.lock().probe = None;
            self.meta.lock().lastError = None;
            self.meta.lock().authState = AcpAuthState::Unknown;
        }
        let status = self.status(true).await;
        self.broadcast(AcpStreamEvent::Status {
            status: status.clone(),
        });
        Ok(status)
    }

    async fn disconnectAll(&self) {
        let old = self.conns.lock().takeAll();
        if !old.is_empty() {
            let _ = tokio::task::spawn_blocking(move || {
                for conn in old {
                    conn.shutdown();
                }
            })
            .await;
        }
        self.cancelAllPending();
        let (liveIds, runningIds, backgroundIds): (Vec<String>, Vec<String>, Vec<String>) = {
            let mut sessions = self.sessions.lock();
            let mut liveIds = Vec::new();
            let mut runningIds = Vec::new();
            let mut backgroundIds = Vec::new();
            for (id, state) in sessions.iter_mut() {
                if state.conn.is_some() || state.running || state.activePrompts > 0 {
                    liveIds.push(id.clone());
                }
                if state.running || state.activePrompts > 0 {
                    runningIds.push(id.clone());
                }
                state.running = false;
                state.activePrompts = 0;
                state.startedAtMs = None;
                state.focus = None;
                state.replaying = false;
                state.loaded = false;
                state.conn = None;
                state.clearBackground();
                if std::mem::take(&mut state.background) {
                    backgroundIds.push(id.clone());
                }
            }
            (liveIds, runningIds, backgroundIds)
        };
        self.revokeAllGrants();
        self.earlyUpdates.lock().clear();
        self.creatingConns.lock().clear();
        self.finishLive(&liveIds);
        for sid in backgroundIds {
            self.broadcast(backgroundEvent(sid, false));
        }
        if !runningIds.is_empty() {
            let message = format!("{} 连接已断开", self.vendor.id().processLabel());
            for sid in runningIds {
                self.broadcast(AcpStreamEvent::TurnError {
                    sessionId: sid.clone(),
                    message: message.clone(),
                    code: Some("ACP_EXITED".to_owned()),
                });
                self.broadcast(AcpStreamEvent::SessionUpdated {
                    sessionId: sid,
                    title: None,
                    configOptions: None,
                    commands: None,
                    running: Some(false),
                    usage: None,
                    contextUsage: None,
                    plan: None,
                    focus: Some(String::new()),
                    background: None,
                    router: None,
                    browserSessionId: None,
                });
            }
        }
    }

    /// agy 已断开（主动断开或进程意外退出）：它拉起的 stdio 桥随之结束，各会话注入的授权一并吊销，
    /// 取消在途调用、撤下待批卡片并交还接管。
    fn revokeAllGrants(&self) {
        let grants: Vec<String> = self.sessions.lock().values_mut().filter_map(|s| s.toolkitGrant.take()).collect();
        for grant in grants {
            self.revokeGrant(Some(grant));
        }
    }

    fn cancelAllPending(&self) {
        let perms: Vec<_> = self
            .pendingPermissions
            .lock()
            .drain()
            .map(|(_, p)| p)
            .collect();
        for p in perms {
            self.broadcast(AcpStreamEvent::PermissionResolved {
                sessionId: p.request.sessionId,
                requestId: p.request.requestId,
                optionId: None,
                cancelled: true,
            });
        }
        let elicits: Vec<_> = self
            .pendingElicitations
            .lock()
            .drain()
            .map(|(_, e)| e)
            .collect();
        for e in elicits {
            self.broadcast(AcpStreamEvent::ElicitResolved {
                sessionId: e.request.sessionId,
                requestId: e.request.requestId,
                action: "cancel".to_owned(),
            });
        }
    }

    /// 启动一条新的受管 ACP 内核进程并完成 `initialize` 握手。
    /// 工程专属连接必须传入 `cwd = Some(工程目录)`，确保内核仅挂载该工程作为 Active Workspace。
    async fn spawnConnected(
        self: &Arc<Self>,
        cwd: Option<&str>,
    ) -> Result<Arc<AcpConnection>, AcpError> {
        let settings = self.settings.lock().clone();
        let probe = {
            let vendor = self.vendor.clone();
            let probeSettings = settings.clone();
            tokio::task::spawn_blocking(move || vendor.probe(&probeSettings))
                .await
                .map_err(|_| self.probeInterrupted())??
        };
        // 不在支持版本表内：不启动，状态里照常带版本校验结果。
        if !probe.supported {
            let message = format!(
                "本机 {} 版本 {} 不在 Coda 已验证的版本表内（已验证：{}），请安装已验证的版本",
                self.vendor.id().asStr(),
                probe.version,
                probe.verified.join("、"),
            );
            self.meta.lock().probe = Some(probe);
            return Err(AcpError::conflict("DSH_VERSION_UNSUPPORTED", message));
        }

        let label = self.vendor.id().processLabel();
        let spec = self.vendor.launch(&probe, &settings, cwd).await?;
        let mut guard = SpawnGuard::new(self.clone(), spec.clone());
        // 带模型路由插件的进程先登记状态（插件事件可能在 `initialize` 前就到）；连接建好后补上。
        if let Some(ticket) = &spec.ticket {
            self.routers.lock().insert(ticket.clone(), RouterEntry::new());
        }
        let (conn, inboundRx) = AcpConnection::spawn(&spec, cwd.map(Path::new), label).map_err(|err| {
            AcpError::unavailable(
                "ACP_SPAWN_FAILED",
                format!("启动官方 {label} 进程失败：{err}"),
            )
        })?;
        guard.setConn(conn.clone());

        if let Some(ticket) = &spec.ticket
            && let Some(entry) = self.routers.lock().get_mut(ticket)
        {
            entry.conn = Some(conn.clone());
        }
        self.spawnInboundLoop(conn.clone(), inboundRx, spec.clone());

        // 只声明表单提问（ACP v1 elicitation 的 form 模式）：`agy` 据此把 ask_question 发成
        // `elicitation/create` 表单，不声明时它把问题写成编号文本并结束回合；不支持提问的供应商不声明。
        let clientCapabilities = if self.features.elicit {
            json!({ "elicitation": { "form": {} } })
        } else {
            json!({})
        };
        // `C-2`：如实申报 Coda Harness 身份，绝不伪装白名单 IDE。
        let initRes = conn
            .request(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientInfo": {
                        "name": clientName,
                        "version": self.clientVersion,
                    },
                    "clientCapabilities": clientCapabilities,
                }),
                Some(initTimeout),
            )
            .await
            .map_err(|err| self.rpcError("ACP_INIT_FAILED", err))?;

        // 进程已就绪，解除守卫并删除临时文件（覆盖层等）。
        if let Some(doneSpec) = guard.disarm() {
            removeCleanupFiles(&doneSpec);
        }

        let parsed = parseInitializeResult(&initRes);
        {
            let mut meta = self.meta.lock();
            meta.probe = Some(probe);
            meta.agentName = parsed.agentName;
            meta.agentVersion = parsed.agentVersion;
            meta.authMethods = parsed.authMethods;
            meta.promptCapabilities = parsed.promptCapabilities;
            meta.capabilities = parsed.capabilities;
            meta.supportsSystemPromptAppend = parsed.supportsSystemPromptAppend;
            meta.launchArgs = spec.displayArgs;
            meta.lastError = None;
        }

        Ok(conn)
    }

    /// 解析 `session/new`、`session/load`、`session/fork` 应答里的配置项；只有提供会话模式的供应商才合成旧版 `modes`。
    fn sessionOptions(&self, res: &Value) -> (Vec<AcpConfigOption>, bool) {
        if self.features.modes {
            parseSessionOptions(res)
        } else {
            (
                res.get("configOptions").map(parseConfigOptions).unwrap_or_default(),
                false,
            )
        }
    }

    /// 当前供应商不支持的操作。
    fn unsupported(&self, what: &str) -> AcpError {
        AcpError::unsupported(format!("{} 不支持{what}", self.vendor.id().displayName()))
    }

    /// 连接占位在启动过程中被重置（如设置变更触发整体重启）。
    fn connectionReset(&self) -> AcpError {
        AcpError::unavailable(
            "ACP_DISCONNECTED",
            format!("{} 连接在启动过程中被重置，请重试", self.vendor.id().processLabel()),
        )
    }

    /// 探测任务被中断（阻塞线程 panic 或被取消）。
    fn probeInterrupted(&self) -> AcpError {
        let (code, name) = match self.vendor.id() {
            AcpVendorId::Agy => ("AGY_PROBE_FAILED", "agy"),
            AcpVendorId::Dsh => ("DSH_PROBE_FAILED", "dsh"),
        };
        AcpError::unavailable(code, format!("探测 {name} 任务被中断"))
    }

    /// 进程没能起来或已退出：删临时文件，并交还供应商（吊销登记号等）。
    fn releaseSpec(&self, spec: &LaunchSpec) {
        removeCleanupFiles(spec);
        self.vendor.released(spec);
        if let Some(ticket) = &spec.ticket {
            self.routers.lock().remove(ticket);
            self.routerWake.notify_waiters();
        }
    }

    /// 获取或启动指定工程目录的专属 `agy acp` 连接（启动 `cwd` 绑定为该工程目录）。
    /// 使用按工程键的 singleflight 占位，不在持锁期间执行慢速探测/启动/RPC，避免阻塞其他工程。
    async fn ensureWorkspaceConnected(
        self: &Arc<Self>,
        directory: &str,
    ) -> Result<Arc<AcpConnection>, AcpError> {
        let key = workspaceKey(directory);
        let guard = loop {
            let waiter = {
                let mut pool = self.conns.lock();
                match pool.workspaces.get(&key) {
                    Some(ConnSlot::Ready(existing)) if !existing.isClosed() => {
                        return Ok(existing.clone());
                    }
                    Some(ConnSlot::Connecting(rx)) => Some(rx.clone()),
                    _ => {
                        let (tx, rx) = watch::channel(false);
                        pool.workspaces
                            .insert(key.clone(), ConnSlot::Connecting(rx.clone()));
                        break ConnectingGuard::new(self.clone(), Some(key.clone()), tx, rx);
                    }
                }
            };
            if let Some(mut rx) = waiter {
                let _ = rx.wait_for(|done| *done).await;
            }
        };

        let conn = self.spawnConnected(Some(directory)).await?;

        let (committed, retiredCtrl) = {
            let mut pool = self.conns.lock();
            if !pool
                .workspaces
                .get(&key)
                .is_some_and(|slot| slot.isSameConnecting(&guard.rx))
            {
                (false, None)
            } else {
                pool.workspaces
                    .insert(key.clone(), ConnSlot::Ready(conn.clone()));
                // 已有工程连接且无在途管理请求借用 `control` 时顺手退休它，避免多挂一个闲置进程。
                let retired = if pool.controlUsers == 0 {
                    pool.takeReadyControl()
                } else {
                    None
                };
                (true, retired)
            }
        };
        guard.finish();

        if !committed {
            spawnShutdown(conn);
            return Err(self.connectionReset());
        }

        // 仅清理本工程下可能残留的失效会话标记与授权，绝不动其他工程的活跃会话。
        let staleGrants: Vec<String> = {
            let mut sessions = self.sessions.lock();
            let mut grants = Vec::new();
            for state in sessions.values_mut() {
                if workspaceKey(&state.directory) == key
                    && state.conn.as_ref().is_none_or(|c| c.isClosed())
                {
                    state.loaded = false;
                    state.conn = None;
                    if let Some(g) = state.toolkitGrant.take() {
                        grants.push(g);
                    }
                }
            }
            grants
        };
        for grant in staleGrants {
            self.revokeGrant(Some(grant));
        }

        if let Some(ctrl) = retiredCtrl {
            spawnShutdown(ctrl);
        }

        // 广播建连与 initialize 握手后的最新能力（promptCapabilities / capabilities / connected），
        // 让前端 `+` 菜单与状态条实时显示完整能力。
        self.broadcast(AcpStreamEvent::Status {
            status: self.buildStatus(true),
        });

        Ok(conn)
    }

    /// 获取用于无会话全局操作（`status` / `authenticate` / `listSessions`）的连接：
    /// 优先复用对应工程或任意已有活跃工程连接，仅在没有任何活跃工程连接时使用 `control` 连接。
    async fn ensureAnyConnected(
        self: &Arc<Self>,
        preferredDir: Option<&str>,
    ) -> Result<(Arc<AcpConnection>, Option<ControlGuard>), AcpError> {
        let guard = loop {
            let waiter = {
                let mut pool = self.conns.lock();
                if let Some(dir) = preferredDir {
                    let key = workspaceKey(dir);
                    if let Some(existing) = pool.workspaces.get(&key).and_then(ConnSlot::aliveConn) {
                        return Ok((existing.clone(), None));
                    }
                }
                if let Some(existing) = pool.anyAliveWorkspace() {
                    return Ok((existing, None));
                }
                match &pool.control {
                    Some(ConnSlot::Ready(ctrl)) if !ctrl.isClosed() => {
                        let ctrl = ctrl.clone();
                        pool.controlUsers += 1;
                        return Ok((ctrl, Some(ControlGuard::new(self.clone()))));
                    }
                    Some(ConnSlot::Connecting(rx)) => Some(rx.clone()),
                    _ => {
                        let (tx, rx) = watch::channel(false);
                        pool.control = Some(ConnSlot::Connecting(rx.clone()));
                        break ConnectingGuard::new(self.clone(), None, tx, rx);
                    }
                }
            };
            if let Some(mut rx) = waiter {
                let _ = rx.wait_for(|done| *done).await;
            }
        };

        let conn = self.spawnConnected(None).await?;

        let result = {
            let mut pool = self.conns.lock();
            if !pool
                .control
                .as_ref()
                .is_some_and(|slot| slot.isSameConnecting(&guard.rx))
            {
                None
            } else if let Some(existing) = pool.anyAliveWorkspace() {
                // 启动控制连接期间已有工程连接就绪：直接复用工程连接，避免多留闲置控制进程。
                pool.control = None;
                Some((existing, None, true))
            } else {
                pool.control = Some(ConnSlot::Ready(conn.clone()));
                pool.controlUsers += 1;
                Some((conn.clone(), Some(ControlGuard::new(self.clone())), false))
            }
        };
        guard.finish();

        match result {
            Some((chosen, ctrlGuard, dropSpawned)) => {
                if dropSpawned {
                    spawnShutdown(conn);
                }
                self.broadcast(AcpStreamEvent::Status {
                    status: self.buildStatus(true),
                });
                Ok((chosen, ctrlGuard))
            }
            None => {
                spawnShutdown(conn);
                Err(self.connectionReset())
            }
        }
    }

    /// 获取用于只读历史探测（`session/load` + `session/close`，`mcpServers: []`）的连接：
    /// 优先复用该工程自身已有的专属连接；否则使用独立 `control` 连接（并在探测结束时由 `ControlGuard` 自动退休），
    /// 绝不借用其他工程的专属连接，避免污染其他工程的 Active Workspaces。
    async fn ensureProbeConn(
        self: &Arc<Self>,
        directory: &str,
    ) -> Result<(Arc<AcpConnection>, Option<ControlGuard>), AcpError> {
        let key = workspaceKey(directory);
        let skipWorkspaceForProbe = self.supportsProcessPerSession();
        let guard = loop {
            let waiter = {
                let mut pool = self.conns.lock();
                if !skipWorkspaceForProbe
                    && let Some(existing) = pool.workspaces.get(&key).and_then(ConnSlot::aliveConn)
                {
                    return Ok((existing.clone(), None));
                }
                match &pool.control {
                    Some(ConnSlot::Ready(ctrl)) if !ctrl.isClosed() => {
                        let ctrl = ctrl.clone();
                        pool.controlUsers += 1;
                        return Ok((ctrl, Some(ControlGuard::new(self.clone()))));
                    }
                    Some(ConnSlot::Connecting(rx)) => Some(rx.clone()),
                    _ => {
                        let (tx, rx) = watch::channel(false);
                        pool.control = Some(ConnSlot::Connecting(rx.clone()));
                        break ConnectingGuard::new(self.clone(), None, tx, rx);
                    }
                }
            };
            if let Some(mut rx) = waiter {
                let _ = rx.wait_for(|done| *done).await;
            }
        };

        let conn = self.spawnConnected(None).await?;

        let result = {
            let mut pool = self.conns.lock();
            if !pool
                .control
                .as_ref()
                .is_some_and(|slot| slot.isSameConnecting(&guard.rx))
            {
                None
            } else if !skipWorkspaceForProbe
                && let Some(existing) = pool
                    .workspaces
                    .get(&key)
                    .and_then(ConnSlot::aliveConn)
                    .cloned()
            {
                pool.control = None;
                Some((existing, None, true))
            } else {
                pool.control = Some(ConnSlot::Ready(conn.clone()));
                pool.controlUsers += 1;
                Some((conn.clone(), Some(ControlGuard::new(self.clone())), false))
            }
        };
        guard.finish();

        match result {
            Some((chosen, ctrlGuard, dropSpawned)) => {
                if dropSpawned {
                    spawnShutdown(conn);
                }
                self.broadcast(AcpStreamEvent::Status {
                    status: self.buildStatus(true),
                });
                Ok((chosen, ctrlGuard))
            }
            None => {
                spawnShutdown(conn);
                Err(self.connectionReset())
            }
        }
    }

    async fn waitProbeFinished(&self, sessionId: &str) {
        loop {
            let waiter = self
                .probingSessions
                .lock()
                .get(sessionId)
                .map(|entry| entry.rx.clone());
            let Some(mut rx) = waiter else {
                return;
            };
            let _ = rx.wait_for(|done| *done).await;
        }
    }

    fn recordHistoryProbe(&self, sessionId: &str, updatedAt: &str, readable: bool) {
        let mut cache = self.historyProbes.lock();
        if cache.len() >= maxHistoryProbes && !cache.contains_key(sessionId) {
            cache.clear();
        }
        cache.insert(sessionId.to_owned(), (updatedAt.to_owned(), readable));
    }

    /// 检查一个 ACP 会话是否能通过 `session/load` 读出实际历史消息；仅对不在内存且缓存未命中的会话做一次轻量只读探测。
    /// 调用方可在批量列表期间复用同一条 `probeConn` 槽位，避免在已有其他工程连接时为每条会话反复启停 `control` 进程。
    async fn probeSessionHistory(
        self: &Arc<Self>,
        dirStr: &str,
        sessionId: &str,
        updatedAt: &str,
        probeConn: &mut Option<(Arc<AcpConnection>, Option<ControlGuard>)>,
    ) -> bool {
        loop {
            if let Some(state) = self.sessions.lock().get(sessionId) {
                if state.running || state.background || !state.messages.is_empty() {
                    return true;
                }
                if state.loaded || state.replaying {
                    return false;
                }
            }
            if let Some((cachedUpdated, readable)) = self.historyProbes.lock().get(sessionId)
                && cachedUpdated == updatedAt
            {
                return *readable;
            }
            // 快速本地判定（`agy` 非凭据公开 `transcript.jsonl`）：已有可读轮次时直接命中，
            // 避免左栏列会话时反复发 `session/load` + `session/close`（尤其在 `--process-per-session` 下避免起停 worker）。
            if self.vendor.id() == AcpVendorId::Agy {
                let sid = sessionId.to_owned();
                if let Ok(Some(true)) =
                    tokio::task::spawn_blocking(move || hasReadableAgyTranscript(&sid)).await
                {
                    self.recordHistoryProbe(sessionId, updatedAt, true);
                    return true;
                }
            }
            let probeGuard = {
                let mut probing = self.probingSessions.lock();
                if let Some(existing) = probing.get(sessionId) {
                    Err(existing.rx.clone())
                } else {
                    let (tx, rx) = watch::channel(false);
                    probing.insert(
                        sessionId.to_owned(),
                        ProbeEntry {
                            sawHistory: false,
                            rx,
                        },
                    );
                    Ok(ProbeGuard {
                        hub: self.clone(),
                        sessionId: sessionId.to_owned(),
                        tx,
                    })
                }
            };
            let probeGuard = match probeGuard {
                Ok(guard) => guard,
                Err(mut rx) => {
                    let _ = rx.wait_for(|done| *done).await;
                    continue;
                }
            };
            // 二次确认期间没有并发 openSession 占用该会话。
            if let Some(state) = self.sessions.lock().get(sessionId) {
                if state.running || state.background || !state.messages.is_empty() {
                    drop(probeGuard);
                    return true;
                }
                if state.loaded || state.replaying {
                    drop(probeGuard);
                    return false;
                }
            }
            let conn = match probeConn.as_ref().filter(|(c, _)| !c.isClosed()) {
                Some((existing, _)) => existing.clone(),
                None => {
                    let Ok(fresh) = self.ensureProbeConn(dirStr).await else {
                        drop(probeGuard);
                        return false;
                    };
                    let cloned = fresh.0.clone();
                    *probeConn = Some(fresh);
                    cloned
                }
            };
            let res = conn
                .request(
                    "session/load",
                    json!({
                        "sessionId": sessionId,
                        "cwd": dirStr,
                        "mcpServers": [],
                    }),
                    Some(probeLoadTimeout),
                )
                .await;
            let readable = match res {
                Ok(_) => {
                    let saw = self
                        .probingSessions
                        .lock()
                        .get(sessionId)
                        .is_some_and(|entry| entry.sawHistory);
                    let _ = conn
                        .request(
                            "session/close",
                            json!({ "sessionId": sessionId }),
                            Some(probeCloseTimeout),
                        )
                        .await;
                    self.recordHistoryProbe(sessionId, updatedAt, saw);
                    saw
                }
                // 回放超过时限（长会话、慢盘）：探测守卫还在，先关掉这次只读加载，迟到的回放通知仍只被探测吞掉，不会建出幽灵会话。
                // 读到过内容就记为可读；什么都没读到也先列出、不缓存，下次列表再探测（隐藏有历史的会话比多列一条空会话更糟）。
                Err(err) if err.code == -32098 && !conn.isClosed() => {
                    let saw = self
                        .probingSessions
                        .lock()
                        .get(sessionId)
                        .is_some_and(|entry| entry.sawHistory);
                    let _ = conn
                        .request(
                            "session/close",
                            json!({ "sessionId": sessionId }),
                            Some(probeCloseTimeout),
                        )
                        .await;
                    if saw {
                        self.recordHistoryProbe(sessionId, updatedAt, true);
                    }
                    true
                }
                Err(err) => {
                    if !conn.isClosed() && !self.authError(&err) {
                        self.recordHistoryProbe(sessionId, updatedAt, false);
                    }
                    false
                }
            };
            drop(probeGuard);
            return readable;
        }
    }

    /// 按会话查找其已绑定且仍存活的连接（不触发新建进程，用于 `cancel` / `close`）。
    fn findLiveSessionConn(
        &self,
        boundConn: Option<Arc<AcpConnection>>,
        directory: Option<&str>,
    ) -> Option<Arc<AcpConnection>> {
        if let Some(conn) = boundConn
            && !conn.isClosed()
        {
            return Some(conn);
        }
        let dir = directory?;
        let key = workspaceKey(dir);
        let pool = self.conns.lock();
        pool.workspaces
            .get(&key)
            .and_then(ConnSlot::aliveConn)
            .cloned()
    }

    async fn refreshAuthState(&self, conn: &Arc<AcpConnection>) {
        // 没有认证流程的供应商（`dsh`）直接视为已认证。
        if !self.features.auth {
            let mut meta = self.meta.lock();
            meta.authState = AcpAuthState::Authenticated;
            meta.lastError = None;
            return;
        }
        match conn
            .request("session/list", json!({}), Some(rpcTimeout))
            .await
        {
            Ok(_) => {
                let mut meta = self.meta.lock();
                meta.authState = AcpAuthState::Authenticated;
                meta.lastError = None;
            }
            Err(err) if self.authError(&err) => {
                let mut meta = self.meta.lock();
                meta.authState = AcpAuthState::AuthRequired;
                meta.lastError = Some((
                    Some("ACP_AUTH_REQUIRED".to_owned()),
                    "请先登录官方 Antigravity 账号".to_owned(),
                ));
            }
            Err(err) => {
                self.meta.lock().lastError = Some((Some("ACP_RPC_ERROR".to_owned()), err.message));
            }
        }
    }

    /// 触发官方 ACP `authenticate` 流程（凭据零接触，由 `agy` 本身完成浏览器或终端验证，`C-3`）。
    pub async fn authenticate(
        self: &Arc<Self>,
        request: AcpAuthRequest,
    ) -> Result<AcpAuthResponse, AcpError> {
        if !self.features.auth {
            return Err(self.unsupported("认证"));
        }
        let methodId = request.methodId.trim();
        if methodId.is_empty() || methodId.len() > 64 {
            return Err(AcpError::bad("ACP_AUTH_METHOD_INVALID", "无效的认证方式"));
        }
        let (conn, _ctrlGuard) = self.ensureAnyConnected(None).await?;
        let allowedMethods = self.meta.lock().authMethods.clone();
        if !allowedMethods.is_empty() && !allowedMethods.iter().any(|m| m.id == methodId) {
            return Err(AcpError::bad(
                "ACP_AUTH_METHOD_UNSUPPORTED",
                format!("当前 agy acp 不支持认证方式：{methodId}"),
            ));
        }

        conn.request(
            "authenticate",
            json!({ "methodId": methodId }),
            Some(authTimeout),
        )
        .await
        .map_err(|err| self.rpcError("ACP_AUTH_FAILED", err))?;

        self.refreshAuthState(&conn).await;
        *self.usageCache.lock() = None;
        let connected = !conn.isClosed() || self.conns.lock().hasAlive();
        let status = self.buildStatus(connected);
        self.broadcast(AcpStreamEvent::Status {
            status: status.clone(),
        });
        Ok(AcpAuthResponse {
            ok: status.authState == AcpAuthState::Authenticated,
            status,
        })
    }

    /// 触发官方 ACP `auth/logout` 流程（凭据零接触，由 `agy` 本身完成登出，`C-3`）。
    pub async fn logout(self: &Arc<Self>) -> Result<AcpStatusResponse, AcpError> {
        if !self.features.auth {
            return Err(self.unsupported("退出登录"));
        }
        let (conn, _ctrlGuard) = self.ensureAnyConnected(None).await?;
        conn.request("auth/logout", json!({}), Some(rpcTimeout))
            .await
            .map_err(|err| self.rpcError("ACP_LOGOUT_FAILED", err))?;

        *self.usageCache.lock() = None;
        self.meta.lock().authState = AcpAuthState::AuthRequired;
        self.meta.lock().tier = None;
        let connected = !conn.isClosed() || self.conns.lock().hasAlive();
        let status = self.buildStatus(connected);
        self.broadcast(AcpStreamEvent::Status {
            status: status.clone(),
        });
        Ok(status)
    }

    /// 读取本机官方 `agy` 账号的配额余量（调用公开 `agy usage --json`，不接触凭据；30 秒内默认复用内存缓存）。
    pub async fn usage(&self, force: bool) -> Result<AccountQuota, AcpError> {
        if !self.features.usage {
            return Err(self.unsupported("账号额度"));
        }
        if !force
            && let Some(mut snap) = self.usageCache.lock().clone()
            && !snap.groups.is_empty()
            && crate::quota::nowMs().saturating_sub(snap.fetchedAt) < usageCacheTtlMs
        {
            snap.cached = true;
            return Ok(snap);
        }
        let _guard = self.usageLock.lock().await;
        if !force
            && let Some(mut snap) = self.usageCache.lock().clone()
            && !snap.groups.is_empty()
            && crate::quota::nowMs().saturating_sub(snap.fetchedAt) < usageCacheTtlMs
        {
            snap.cached = true;
            return Ok(snap);
        }
        let settings = self.settings.lock().clone();
        let knownBinary = self.meta.lock().probe.as_ref().map(|p| p.binary.clone());
        let tier = self.meta.lock().tier.as_ref().map(|t| t.name.clone());
        let vendor = self.vendor.clone();
        let result = tokio::task::spawn_blocking(move || vendor.fetchUsage(&settings, knownBinary, tier))
            .await
            .map_err(|_| AcpError::unavailable("ACP_USAGE_FAILED", "读取 Antigravity 额度任务被中断"))?;
        match result {
            Ok(quota) => {
                if !quota.groups.is_empty() {
                    *self.usageCache.lock() = Some(quota.clone());
                }
                Ok(quota)
            }
            Err(err) => {
                if err.code == Some("ACP_AUTH_REQUIRED") {
                    *self.usageCache.lock() = None;
                }
                Err(err)
            }
        }
    }

    pub async fn listSessions(
        self: &Arc<Self>,
        request: AcpListSessionsRequest,
    ) -> Result<AcpListSessionsResponse, AcpError> {
        let dir = validateCodingDirectory(&request.directory).map_err(mapDirError)?;
        let dirStr = dir.to_string_lossy().into_owned();
        if self.features.historyLog {
            return self.listSessionsFromLog(request.limit, dirStr).await;
        }
        let (conn, _ctrlGuard) = self.ensureAnyConnected(Some(&dirStr)).await?;
        let res = conn
            .request("session/list", json!({}), Some(rpcTimeout))
            .await
            .map_err(|err| {
                if self.authError(&err) {
                    self.meta.lock().authState = AcpAuthState::AuthRequired;
                    AcpError::authRequired("请先登录官方 Antigravity 账号")
                } else {
                    self.rpcError("ACP_LIST_FAILED", err)
                }
            })?;

        self.meta.lock().authState = AcpAuthState::Authenticated;
        let all = parseSessionList(&res);
        let dirIndex = self.sessionDirs.lock().clone();
        let hidden = self.hiddenSessions.lock().clone();
        let stateMap: HashMap<String, (bool, bool, bool, bool)> = self
            .sessions
            .lock()
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    (v.running, v.background, v.loaded || v.replaying, !v.messages.is_empty()),
                )
            })
            .collect();

        let mut candidates = Vec::new();
        for item in all {
            if hidden.contains(&item.sessionId) {
                continue;
            }
            // 同时支持本机 Coda Harness 登记过的会话与同工程目录下由其他入口（如 agy CLI）创建的会话；
            // 已登记到其他工程的旧会话按登记目录归属，避免重复显示。
            let belongs = match dirIndex.get(&item.sessionId) {
                Some(saved) => pathsEqual(saved, &dirStr),
                None => !item.cwd.is_empty() && pathsEqual(&item.cwd, &dirStr),
            };
            if belongs {
                candidates.push(item);
            }
        }
        candidates.sort_by(|a, b| b.updatedAt.cmp(&a.updatedAt));

        let limit = request.limit.map(|n| n.clamp(1, 200));
        let mut probeConn = None;
        let mut matched = Vec::new();
        let mut hasMore = false;
        let mut extraProbes = 0usize;
        const maxExtraProbes: usize = 8;

        for mut item in candidates {
            if let Some(cap) = limit
                && matched.len() >= cap
            {
                let cachedOrKnown = match stateMap.get(&item.sessionId).copied() {
                    Some((running, background, loadedOrReplaying, hasMessages)) => {
                        if running || background || hasMessages {
                            Some(true)
                        } else if loadedOrReplaying {
                            Some(false)
                        } else {
                            None
                        }
                    }
                    None => self
                        .historyProbes
                        .lock()
                        .get(&item.sessionId)
                        .filter(|(ts, _)| ts == &item.updatedAt)
                        .map(|(_, ok)| *ok),
                };
                match cachedOrKnown {
                    Some(true) => {
                        hasMore = true;
                        break;
                    }
                    Some(false) => continue,
                    None => {
                        if extraProbes >= maxExtraProbes {
                            // 还有未探测的更早候选，保守标记存在更多，交由用户点展开后再完整探测。
                            hasMore = true;
                            break;
                        }
                        extraProbes += 1;
                        if self
                            .probeSessionHistory(&dirStr, &item.sessionId, &item.updatedAt, &mut probeConn)
                            .await
                        {
                            hasMore = true;
                            break;
                        }
                        continue;
                    }
                }
            }
            let readable = match stateMap.get(&item.sessionId).copied() {
                Some((running, background, loadedOrReplaying, hasMessages)) => {
                    item.running = running;
                    item.background = background;
                    if running || background || hasMessages {
                        true
                    } else if loadedOrReplaying {
                        false
                    } else {
                        self.probeSessionHistory(&dirStr, &item.sessionId, &item.updatedAt, &mut probeConn)
                            .await
                    }
                }
                None => {
                    self.probeSessionHistory(&dirStr, &item.sessionId, &item.updatedAt, &mut probeConn)
                        .await
                }
            };
            if readable {
                matched.push(item);
            }
        }
        drop(probeConn);
        Ok(AcpListSessionsResponse {
            sessions: matched,
            hasMore,
        })
    }

    /// 读日志的供应商（`dsh`）列会话：它没有 `session/load` 回放，也分不出空会话，列表信息全部读会话日志。
    /// 经管理连接 `session/list`（按目录过滤、翻页）取候选，再按日志挑出有对话内容的；`dsh` 的 `session/list`
    /// 不含进程里的活动会话，这里把本中枢会话表里该目录的活动会话合并进来。
    async fn listSessionsFromLog(
        self: &Arc<Self>,
        limit: Option<usize>,
        dirStr: String,
    ) -> Result<AcpListSessionsResponse, AcpError> {
        let (conn, ctrlGuard) = self.ensureAnyConnected(Some(&dirStr)).await?;
        let mut listed: Vec<String> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..maxListPages {
            let params = match &cursor {
                Some(next) => json!({ "cwd": dirStr, "cursor": next }),
                None => json!({ "cwd": dirStr }),
            };
            let res = conn
                .request("session/list", params, Some(rpcTimeout))
                .await
                .map_err(|err| self.rpcError("ACP_LIST_FAILED", err))?;
            listed.extend(parseSessionList(&res).into_iter().map(|item| item.sessionId));
            cursor = res
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|next| !next.is_empty())
                .map(str::to_owned);
            if cursor.is_none() {
                break;
            }
        }
        drop(ctrlGuard);

        let hidden = self.hiddenSessions.lock().clone();
        // 本中枢会话表里该目录的活动会话（有对话或正在跑；刚建的空会话不列）：（会话、标题、运行、后台）。
        let active: Vec<(String, String, bool, bool)> = self
            .sessions
            .lock()
            .values()
            .filter(|s| {
                pathsEqual(&s.directory, &dirStr)
                    && !hidden.contains(&s.sessionId)
                    && (s.running || s.background || !s.messages.is_empty())
            })
            .map(|s| (s.sessionId.clone(), s.title.clone(), s.running, s.background))
            .collect();
        let mut seen: HashSet<String> = active.iter().map(|(id, ..)| id.clone()).collect();
        let ids: Vec<String> = listed
            .into_iter()
            .filter(|id| !hidden.contains(id) && seen.insert(id.clone()))
            .collect();

        let cap = limit.map(|n| n.clamp(1, 200));
        let task = ids.clone();
        let (picked, mut hasMore) = tokio::task::spawn_blocking(move || dshLog::selectConversations(&task, cap))
            .await
            .map_err(|_| AcpError::badGateway("ACP_LIST_FAILED", "读取 dsh 会话日志的任务被中断"))?;
        // 翻满页数上限仍有下一页：候选没取全，如实告诉前端还有更多。
        if cursor.is_some() {
            hasMore = true;
        }
        let mut sessions: Vec<AcpSessionSummary> = picked
            .into_iter()
            .map(|(index, summary)| AcpSessionSummary {
                sessionId: ids[index].clone(),
                cwd: dirStr.clone(),
                title: summary.title,
                updatedAt: summary.updatedAt,
                running: false,
                background: false,
            })
            .collect();
        for (sessionId, title, running, background) in active {
            let logged = {
                let id = sessionId.clone();
                tokio::task::spawn_blocking(move || dshLog::summary(&id)).await.ok().flatten()
            };
            // 回合进行中日志写入有节流，更新时间以「现在」为准。
            let updatedAt = match &logged {
                Some(summary) if !running && !background => summary.updatedAt.clone(),
                _ => dshLog::isoFromMs(nowMs() as i64),
            };
            let title = if title.is_empty() {
                logged.map(|summary| summary.title).unwrap_or_default()
            } else {
                title
            };
            sessions.push(AcpSessionSummary {
                sessionId,
                cwd: dirStr.clone(),
                title,
                updatedAt,
                running,
                background,
            });
        }
        sessions.sort_by(|a, b| b.updatedAt.cmp(&a.updatedAt));
        if let Some(cap) = cap
            && sessions.len() > cap
        {
            sessions.truncate(cap);
            hasMore = true;
        }
        Ok(AcpListSessionsResponse { sessions, hasMore })
    }

    pub async fn createSession(
        self: &Arc<Self>,
        request: AcpCreateSessionRequest,
    ) -> Result<AcpSessionDetail, AcpError> {
        let dir = validateCodingDirectory(&request.directory).map_err(mapDirError)?;
        let dirStr = dir.to_string_lossy().into_owned();
        let conn = self.ensureWorkspaceConnected(&dirStr).await?;
        let createGuard = PendingCreationGuard::new(self.clone(), &conn);

        // 只注入 Harness 远程工具包（`A-D11`），不注入其他 Coda 内部工具。
        let (mcpServers, grant) = self.injectFor(&dirStr);
        let mut createParams = json!({
            "cwd": dirStr,
            "mcpServers": mcpServers,
        });
        self.attachAgySessionMeta(&mut createParams, &mcpServers);
        let res = conn
            .request("session/new", createParams, Some(rpcTimeout))
            .await
            .inspect_err(|_| self.revokeGrant(grant.clone()))
            .map_err(|err| {
                if self.authError(&err) {
                    self.meta.lock().authState = AcpAuthState::AuthRequired;
                    AcpError::authRequired("请先登录官方 Antigravity 账号")
                } else {
                    self.rpcError("ACP_CREATE_FAILED", err)
                }
            })?;

        let metaChanged = {
            let mut meta = self.meta.lock();
            let changed = meta.authState != AcpAuthState::Authenticated;
            meta.authState = AcpAuthState::Authenticated;
            changed
        };
        let Some(sessionId) = res.get("sessionId").and_then(Value::as_str).map(str::to_owned) else {
            self.revokeGrant(grant);
            return Err(AcpError::badGateway(
                "ACP_BAD_RESPONSE",
                format!("{} 未返回 sessionId", self.vendor.id().asStr()),
            ));
        };
        let (configOptions, legacyModes) = self.sessionOptions(&res);
        let tier = parseTierInfo(&res);
        let tierChanged = if tier.is_some() {
            let mut meta = self.meta.lock();
            let changed = meta.tier.as_ref().map(|t| (&t.id, &t.name))
                != tier.as_ref().map(|t| (&t.id, &t.name));
            meta.tier = tier.clone();
            changed
        } else {
            false
        };
        if metaChanged || tierChanged {
            self.broadcast(AcpStreamEvent::Status {
                status: self.buildStatus(true),
            });
        }

        let mut state = SessionState::new(sessionId.clone(), dirStr.clone());
        state.loaded = true;
        state.conn = Some(conn.clone());
        state.configOptions = configOptions;
        state.legacyModes = legacyModes;
        state.tier = tier;
        state.toolkitGrant = grant;
        let replaced = {
            let mut guard = self.sessions.lock();
            if let Some(early) = self.earlyUpdates.lock().remove(&sessionId) {
                applyEarlyUpdates(&mut state, early);
            }
            let replaced = guard
                .get_mut(&sessionId)
                .and_then(|existing| existing.toolkitGrant.take());
            guard.insert(sessionId.clone(), state.clone());
            replaced
        };
        drop(createGuard);
        self.revokeGrant(replaced);

        self.applyRememberedMode(&conn, &sessionId).await;
        self.alignPreset(&conn, &sessionId).await;
        self.evictIdleWorkspaceSessions(&dirStr, &sessionId);
        let snapshot = self.sessions.lock().get(&sessionId).cloned().unwrap_or(state);
        Ok(self.buildSessionDetail(&snapshot))
    }

    pub async fn openSession(
        self: &Arc<Self>,
        request: AcpOpenSessionRequest,
    ) -> Result<AcpSessionDetail, AcpError> {
        let dir = validateCodingDirectory(&request.directory).map_err(mapDirError)?;
        let dirStr = dir.to_string_lossy().into_owned();
        let sessionId = request.sessionId.trim().to_owned();
        if sessionId.is_empty() {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "sessionId 不能为空"));
        }

        let loadLock = self.sessionLoadLock(&sessionId);
        let _loadGuard = loadLock.lock().await;
        let conn = self.ensureWorkspaceConnected(&dirStr).await?;

        // 同一工程的 agy 进程内已创建或载入的会话直接复用内存态，避免再次发带新令牌的 `session/load`
        // 导致 agy 把旧、新 `coda-remote_*` 并存挂载、挤占 Eager 工具预算并裁掉工具。
        let cached = {
            let mut guard = self.sessions.lock();
            if let Some(entry) = guard.get_mut(&sessionId) {
                entry.lastTouched = Instant::now();
                Some(entry.clone())
            } else {
                None
            }
        };
        if let Some(mut existing) = cached
            && existing.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, &conn))
            && (existing.running
                || (existing.loaded
                    && !existing.replaying
                    && pathsEqual(&existing.directory, &dirStr)))
        {
            if self.vendor.id() == AcpVendorId::Agy
                && !existing.running
                && existing.messages.iter().any(|m| m.createdAt == 0)
            {
                let sid = sessionId.clone();
                if let Ok(turns) = tokio::task::spawn_blocking(move || loadAgyTranscriptTurns(&sid)).await
                    && !turns.is_empty()
                    && hydrateMessageTimestamps(&mut existing.messages, &turns)
                    && let Some(entry) = self.sessions.lock().get_mut(&sessionId)
                {
                    hydrateMessageTimestamps(&mut entry.messages, &turns);
                }
            }
            return Ok(self.buildSessionDetail(&existing));
        }

        let useResume = request
            .mode
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case("resume"));
        self.unhideSession(&sessionId);
        self.loadSessionOnConn(&conn, &sessionId, &dirStr, useResume, true)
            .await
    }

    /// 载入或续接会话。读日志的供应商（`dsh`）没有回放：一律 `session/resume`，历史消息读日志投影得到
    /// （`refreshHistory` 为真时无条件重新投影，否则只在内存里还没有消息时投影）。
    async fn loadSessionOnConn(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        dirStr: &str,
        useResume: bool,
        refreshHistory: bool,
    ) -> Result<AcpSessionDetail, AcpError> {
        // 若后台列表正好在探测同一会话，先等其 `session/close` 收尾，避免通知路由交错。
        self.waitProbeFinished(sessionId).await;
        let fromLog = self.features.historyLog;
        let method = if useResume || fromLog {
            "session/resume"
        } else {
            "session/load"
        };

        // `dsh` 对进程里已经活动的会话再 `session/resume` 会报 `session is already active`：本中枢认为它还绑在
        // 这条存活连接上（工具包开关变化后需要换注入的情形），先关掉再续接。
        let activeHere = fromLog
            && self.sessions.lock().get(sessionId).is_some_and(|s| {
                s.conn
                    .as_ref()
                    .is_some_and(|bound| Arc::ptr_eq(bound, conn) && !bound.isClosed())
            });
        if activeHere {
            let _ = conn
                .request(
                    "session/close",
                    json!({ "sessionId": sessionId }),
                    Some(Duration::from_secs(10)),
                )
                .await;
        }

        // 读日志投影历史（先于续接：此时日志已落盘，续接又会往里追加）。
        let projected = if fromLog {
            let wanted = refreshHistory
                || self
                    .sessions
                    .lock()
                    .get(sessionId)
                    .is_none_or(|s| s.messages.is_empty());
            if wanted {
                let id = sessionId.to_owned();
                tokio::task::spawn_blocking(move || dshLog::project(&id))
                    .await
                    .ok()
                    .flatten()
            } else {
                None
            }
        } else {
            None
        };

        // 准备接收 `session/load` 回放的历史通知（回放期间不向外广播增量）。
        // 重放前先记下内存里已有的非零消息时间，供 transcript 缺失或无法定位时回退补齐。
        let previousTurns = {
            let mut guard = self.sessions.lock();
            let entry = guard
                .entry(sessionId.to_owned())
                .or_insert_with(|| SessionState::new(sessionId.to_owned(), dirStr.to_owned()));
            let preserved = turnsFromMessages(&entry.messages);
            entry.directory = dirStr.to_owned();
            entry.loaded = false;
            // 走到这里说明会话不在当前 agy 进程里，之前的后台命令随旧进程结束了。
            entry.clearBackground();
            entry.background = false;
            entry.live.reset();
            if !useResume && !fromLog {
                entry.messages.clear();
                entry.plan.clear();
                entry.focus = None;
                entry.contextUsage = None;
                entry.stopReason = None;
                entry.replaying = true;
            }
            preserved
        };

        let (mcpServers, grant) = self.injectFor(dirStr);
        let mut loadParams = json!({
            "sessionId": sessionId,
            "cwd": dirStr,
            "mcpServers": mcpServers,
        });
        self.attachAgySessionMeta(&mut loadParams, &mcpServers);
        let res = conn
            .request(method, loadParams, Some(rpcTimeout))
            .await;

        let res = match res {
            Ok(v) => v,
            Err(err) => {
                self.revokeGrant(grant);
                if let Some(entry) = self.sessions.lock().get_mut(sessionId) {
                    entry.replaying = false;
                    entry.loaded = false;
                }
                if self.authError(&err) {
                    self.meta.lock().authState = AcpAuthState::AuthRequired;
                    return Err(AcpError::authRequired("请先登录官方 Antigravity 账号"));
                }
                return Err(self.rpcError("ACP_OPEN_FAILED", err));
            }
        };

        let metaChanged = {
            let mut meta = self.meta.lock();
            let changed = meta.authState != AcpAuthState::Authenticated;
            meta.authState = AcpAuthState::Authenticated;
            changed
        };
        let (configOptions, legacyModes) = self.sessionOptions(&res);
        let tier = parseTierInfo(&res);
        let tierChanged = if tier.is_some() {
            let mut meta = self.meta.lock();
            let changed = meta.tier.as_ref().map(|t| (&t.id, &t.name))
                != tier.as_ref().map(|t| (&t.id, &t.name));
            meta.tier = tier.clone();
            changed
        } else {
            false
        };
        if metaChanged || tierChanged {
            self.broadcast(AcpStreamEvent::Status {
                status: self.buildStatus(true),
            });
        }

        let (mut snapshot, replaced, needAgyTimes) = {
            let mut guard = self.sessions.lock();
            let entry = guard
                .entry(sessionId.to_owned())
                .or_insert_with(|| SessionState::new(sessionId.to_owned(), dirStr.to_owned()));
            entry.replaying = false;
            entry.loaded = true;
            entry.lastTouched = Instant::now();
            entry.browserSessionId = None;
            entry.conn = Some(conn.clone());
            if let Some(history) = projected {
                entry.messages = history.messages;
                if !history.title.is_empty() {
                    entry.title = history.title;
                }
            }
            let needAgyTimes = self.vendor.id() == AcpVendorId::Agy
                && entry.messages.iter().any(|m| m.createdAt == 0);
            // 重新载入后 agy 改用新注入的条目，旧授权吊销。
            let replaced = std::mem::replace(&mut entry.toolkitGrant, grant);
            if !configOptions.is_empty() {
                entry.configOptions = configOptions;
                entry.legacyModes = legacyModes;
                // 换了进程，旧进程合成的权限项作废，下面 `alignPreset` 按新进程的上报重新合成。
                entry.presetMode = false;
            }
            if tier.is_some() {
                entry.tier = tier;
            }
            (entry.clone(), replaced, needAgyTimes)
        };
        if needAgyTimes {
            let sid = sessionId.to_owned();
            let transcriptTurns = tokio::task::spawn_blocking(move || loadAgyTranscriptTurns(&sid))
                .await
                .unwrap_or_default();
            let mut guard = self.sessions.lock();
            if let Some(entry) = guard.get_mut(sessionId) {
                if !transcriptTurns.is_empty() {
                    hydrateMessageTimestamps(&mut entry.messages, &transcriptTurns);
                }
                if !previousTurns.is_empty() && entry.messages.iter().any(|m| m.createdAt == 0) {
                    hydrateMessageTimestamps(&mut entry.messages, &previousTurns);
                }
                snapshot = entry.clone();
            }
        }
        self.revokeGrant(replaced);
        self.applyRememberedMode(conn, sessionId).await;
        self.alignPreset(conn, sessionId).await;
        self.evictIdleWorkspaceSessions(dirStr, sessionId);
        let snapshot = self.sessions.lock().get(sessionId).cloned().unwrap_or(snapshot);
        Ok(self.buildSessionDetail(&snapshot))
    }

    fn sessionLoadLock(&self, sessionId: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.sessionLoadLocks.lock();
        if let Some(existing) = locks.get(sessionId).and_then(std::sync::Weak::upgrade) {
            return existing;
        }
        if locks.len() >= maxSessionLoadLocks {
            locks.retain(|_, weak| weak.strong_count() > 0);
        }
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        locks.insert(sessionId.to_owned(), Arc::downgrade(&lock));
        lock
    }

    /// 确保目标会话已在所属工程的活跃 `agy acp` 进程中就绪：
    /// 若该工程进程曾重启或工具包开关变化导致 `loaded == false`，先自动补做 `session/load` 与工具包注入，
    /// 避免向未载入该会话的新进程直发 `session/prompt` 或 `session/set_config_option`。
    async fn ensureSessionReady(
        self: &Arc<Self>,
        sessionId: &str,
    ) -> Result<Arc<AcpConnection>, AcpError> {
        let loadLock = self.sessionLoadLock(sessionId);
        let _loadGuard = loadLock.lock().await;
        let (directory, boundConn, ready) = {
            let guard = self.sessions.lock();
            let Some(state) = guard.get(sessionId) else {
                return Err(AcpError::notFound(
                    "ACP_SESSION_NOT_FOUND",
                    format!(
                        "未找到已打开的 {} 会话，请先新建或打开会话",
                        self.vendor.id().displayName()
                    ),
                ));
            };
            let alive = state.conn.as_ref().is_some_and(|c| !c.isClosed());
            let ready = alive && (state.running || (state.loaded && !state.replaying));
            (state.directory.clone(), state.conn.clone(), ready)
        };
        if ready
            && let Some(conn) = boundConn
            && !conn.isClosed()
        {
            return Ok(conn);
        }

        let conn = self.ensureWorkspaceConnected(&directory).await?;
        let alreadyLoaded = self.sessions.lock().get(sessionId).is_some_and(|s| {
            s.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, &conn))
                && (s.running || (s.loaded && !s.replaying))
        });
        if !alreadyLoaded {
            self.loadSessionOnConn(&conn, sessionId, &directory, false, false)
                .await?;
        }
        Ok(conn)
    }

    pub async fn closeSession(
        self: &Arc<Self>,
        request: AcpCloseSessionRequest,
    ) -> Result<(), AcpError> {
        let sessionId = request.sessionId.trim();
        if sessionId.is_empty() {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "sessionId 不能为空"));
        }
        let loadLock = self.sessionLoadLock(sessionId);
        let _loadGuard = loadLock.lock().await;
        self.cancelPendingForSession(sessionId);
        let removed = self.sessions.lock().remove(sessionId);
        self.earlyUpdates.lock().remove(sessionId);
        let grant = removed.as_ref().and_then(|s| s.toolkitGrant.clone());
        let boundConn = removed.as_ref().and_then(|s| s.conn.clone());
        let sessionDir = removed
            .map(|s| s.directory)
            .or_else(|| self.sessionDirs.lock().get(sessionId).cloned());
        self.revokeGrant(grant);
        self.removeSessionDir(sessionId);
        self.hideSession(sessionId);
        self.historyProbes.lock().remove(sessionId);
        if let Some(conn) = self.findLiveSessionConn(boundConn, sessionDir.as_deref()) {
            let _ = conn
                .request(
                    "session/close",
                    json!({ "sessionId": sessionId }),
                    Some(Duration::from_secs(10)),
                )
                .await;
        }
        Ok(())
    }

    pub async fn setConfigOption(
        self: &Arc<Self>,
        sessionId: &str,
        request: AcpSetConfigRequest,
    ) -> Result<AcpSetConfigResponse, AcpError> {
        let conn = self.ensureSessionReady(sessionId).await?;
        let (isMode, presetMode) = {
            let guard = self.sessions.lock();
            match guard.get(sessionId) {
                Some(state) => (
                    state
                        .configOptions
                        .iter()
                        .any(|o| o.id == request.configId && isModeOption(o)),
                    state.presetMode,
                ),
                None => (false, false),
            }
        };
        // `dsh` 的权限预设不在 ACP 里：经模型桥交给插件切换，记住哪个非完全访问的预设由前端写 `settings.preset`；完全访问只作用于当前会话、不写设置。
        if isMode && presetMode {
            return self.setPresetOption(&conn, sessionId, &request.value).await;
        }
        let configOptions = self
            .applyConfig(&conn, sessionId, &request.configId, &request.value)
            .await?;
        if isMode && self.vendor.id() == AcpVendorId::Agy {
            self.rememberMode(&request.value);
        }
        Ok(AcpSetConfigResponse { configOptions })
    }

    /// 让 agy 切换一个配置项，更新会话状态并广播。模式来自旧版 `modes` 时走 `session/set_mode`；
    /// `session/set_config_option` 的应答按规范带回全部配置项，没带时只改这一项的当前值。
    async fn applyConfig(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        configId: &str,
        value: &str,
    ) -> Result<Vec<AcpConfigOption>, AcpError> {
        let legacyMode = self.sessions.lock().get(sessionId).is_some_and(|state| {
            state.legacyModes && state.configOptions.iter().any(|o| o.id == configId && isModeOption(o))
        });
        let returned = if legacyMode {
            conn.request(
                "session/set_mode",
                json!({ "sessionId": sessionId, "modeId": value }),
                Some(rpcTimeout),
            )
            .await
            .map_err(|err| self.rpcError("ACP_CONFIG_FAILED", err))?;
            Vec::new()
        } else {
            let res = conn
                .request(
                    "session/set_config_option",
                    json!({
                        "sessionId": sessionId,
                        "configId": configId,
                        "value": value,
                    }),
                    Some(rpcTimeout),
                )
                .await
                .map_err(|err| self.rpcError("ACP_CONFIG_FAILED", err))?;
            res.get("configOptions").map(parseConfigOptions).unwrap_or_default()
        };

        let options = {
            let mut guard = self.sessions.lock();
            match guard.get_mut(sessionId) {
                Some(entry) => {
                    if returned.is_empty() {
                        if let Some(option) = entry.configOptions.iter_mut().find(|o| o.id == configId) {
                            option.currentValue = value.to_owned();
                        }
                    } else {
                        entry.replaceConfigOptions(returned);
                    }
                    entry.configOptions.clone()
                }
                None => returned,
            }
        };
        self.broadcast(AcpStreamEvent::SessionUpdated {
            sessionId: sessionId.to_owned(),
            title: None,
            configOptions: Some(options.clone()),
            commands: None,
            running: None,
            usage: None,
            contextUsage: None,
            plan: None,
            focus: None,
            background: None,
            router: None,
            browserSessionId: None,
        });
        Ok(options)
    }

    /// 分叉当前 ACP 会话（官方 ACP `session/fork`）：在同工程目录派生出继承上下文的新会话。
    pub async fn forkSession(
        self: &Arc<Self>,
        sessionId: &str,
    ) -> Result<AcpSessionDetail, AcpError> {
        if !self.features.fork {
            return Err(self.unsupported("分叉会话"));
        }
        let (directory, sourceTitle, sourceMessages, sourcePlan, sourceContextUsage) = {
            let guard = self.sessions.lock();
            let Some(state) = guard.get(sessionId) else {
                return Err(AcpError::notFound(
                    "ACP_SESSION_NOT_FOUND",
                    "未找到可分叉的 Antigravity 会话",
                ));
            };
            (
                state.directory.clone(),
                state.title.clone(),
                state.messages.clone(),
                state.plan.clone(),
                state.contextUsage.clone(),
            )
        };
        let conn = self.ensureSessionReady(sessionId).await?;
        let createGuard = PendingCreationGuard::new(self.clone(), &conn);
        let (mcpServers, grant) = self.injectFor(&directory);
        let mut forkParams = json!({
            "sessionId": sessionId,
            "cwd": directory,
            "mcpServers": mcpServers,
        });
        self.attachAgySessionMeta(&mut forkParams, &mcpServers);
        let res = conn
            .request("session/fork", forkParams, Some(rpcTimeout))
            .await
            .inspect_err(|_| self.revokeGrant(grant.clone()))
            .map_err(|err| {
                if self.authError(&err) {
                    self.meta.lock().authState = AcpAuthState::AuthRequired;
                    AcpError::authRequired("请先登录官方 Antigravity 账号")
                } else {
                    self.rpcError("ACP_FORK_FAILED", err)
                }
            })?;

        let Some(newSessionId) = res.get("sessionId").and_then(Value::as_str).map(str::to_owned) else {
            self.revokeGrant(grant);
            return Err(AcpError::badGateway("ACP_BAD_RESPONSE", "agy session/fork 未返回 sessionId"));
        };
        let (configOptions, legacyModes) = self.sessionOptions(&res);
        let tier = parseTierInfo(&res);
        if tier.is_some() {
            self.meta.lock().tier = tier.clone();
        }

        let mut state = SessionState::new(newSessionId.clone(), directory.clone());
        state.loaded = true;
        state.conn = Some(conn.clone());
        state.title = if sourceTitle.is_empty() {
            String::new()
        } else {
            format!("{sourceTitle}（分叉）")
        };
        state.messages = sourceMessages;
        state.plan = sourcePlan;
        state.contextUsage = sourceContextUsage;
        state.configOptions = configOptions;
        state.legacyModes = legacyModes;
        state.tier = tier;
        state.toolkitGrant = grant;
        let replaced = {
            let mut guard = self.sessions.lock();
            if let Some(early) = self.earlyUpdates.lock().remove(&newSessionId) {
                applyEarlyUpdates(&mut state, early);
            }
            let replaced = guard
                .get_mut(&newSessionId)
                .and_then(|existing| existing.toolkitGrant.take());
            guard.insert(newSessionId.clone(), state.clone());
            replaced
        };
        drop(createGuard);
        self.revokeGrant(replaced);
        self.unhideSession(&newSessionId);
        self.recordSessionDir(&newSessionId, &directory);
        self.applyRememberedMode(&conn, &newSessionId).await;
        self.evictIdleWorkspaceSessions(&directory, &newSessionId);
        let snapshot = self.sessions.lock().get(&newSessionId).cloned().unwrap_or(state);
        Ok(self.buildSessionDetail(&snapshot))
    }

    /// 记下主人选定的模式，之后新建与载入的会话都切到它（`A-D12`）。名字像「跳过审批」一类的模式不记，
    /// 免得新会话默认放行；写盘失败只影响以后的会话，这次切换照样生效。
    fn rememberMode(&self, value: &str) {
        let lowered = value.to_ascii_lowercase();
        if ["bypass", "yolo", "skip", "full"].iter().any(|word| lowered.contains(word)) {
            return;
        }
        let mut current = self.settings.lock();
        if current.mode == value {
            return;
        }
        current.mode = value.to_owned();
        let _ = saveSettings(&self.harnessDir, self.vendor.id().filePrefix(), &current);
    }

    /// 把记下的模式补到刚新建或载入的会话上：agy 的新会话从它自己的默认开始，较早的版本载入时也会退回默认，
    /// 不补的话切页回来就像被重置了。会话没提供这个模式（如账号不支持 `auto`）就保持原样，切换失败也不影响会话本身。
    async fn applyRememberedMode(self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str) {
        // `dsh` 的权限预设走插件，由 `alignPreset` 对齐；这里只处理 agy 的会话模式。
        if self.vendor.id() != AcpVendorId::Agy {
            return;
        }
        let wanted = self.settings.lock().mode.clone();
        if wanted.is_empty() {
            return;
        }
        let configId = {
            let guard = self.sessions.lock();
            let Some(option) = guard
                .get(sessionId)
                .and_then(|state| state.configOptions.iter().find(|o| isModeOption(o)))
            else {
                return;
            };
            if option.currentValue == wanted || !option.options.iter().any(|c| c.value == wanted) {
                return;
            }
            option.id.clone()
        };
        let _ = self.applyConfig(conn, sessionId, &configId, &wanted).await;
    }

    // ---------- `dsh` 模型路由插件与权限预设 ----------

    /// 插件经模型桥上报的事件（回调可能在任意线程，这里只做内存更新与广播）。
    fn onPluginEvent(&self, ticket: &str, event: DshPluginEvent) {
        if let DshPluginEvent::Live { events } = event {
            self.onLive(ticket, events);
            return;
        }
        let (change, view) = {
            let mut routers = self.routers.lock();
            let Some(entry) = routers.get_mut(ticket) else {
                return;
            };
            (entry.apply(event), entry.view())
        };
        self.routerWake.notify_waiters();
        match change {
            Change::Nothing => {}
            Change::Status => self.pushRouterUpdates(&view, None, true),
            Change::Presets => self.pushRouterUpdates(&view, None, false),
            Change::Session(sessionId) => self.pushRouterUpdates(&view, Some(&sessionId), false),
        }
    }

    /// 结束这些会话的实时尾巴并撤回没定稿的块（回合结束、进程退出）；与实时分片、ACP 更新按同一顺序广播。
    fn finishLive(&self, sessionIds: &[String]) {
        let _order = self.liveOrder.lock();
        let drops: Vec<_> = {
            let mut sessions = self.sessions.lock();
            sessionIds.iter().filter_map(|id| sessions.get_mut(id).map(|state| state.live.finish(id))).flatten().collect()
        };
        for event in drops {
            self.broadcast(event);
        }
    }

    /// 插件转述的实时生成分片：只认绑在该进程上的会话（插件只能给自己进程里的会话发预览）。
    fn onLive(&self, ticket: &str, events: Vec<DshLiveEvent>) {
        let Some(conn) = self.routers.lock().get(ticket).and_then(|entry| entry.conn.clone()) else {
            return;
        };
        let _order = self.liveOrder.lock();
        let mut out = Vec::new();
        {
            let mut sessions = self.sessions.lock();
            for event in events {
                let sessionId = match &event {
                    DshLiveEvent::Start { sessionId, .. } | DshLiveEvent::Delta { sessionId, .. } | DshLiveEvent::End { sessionId, .. } => sessionId,
                };
                let Some(state) = sessions.get_mut(sessionId) else {
                    continue;
                };
                if state.replaying || !state.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, &conn)) {
                    continue;
                }
                match &event {
                    DshLiveEvent::Start { sessionId, attempt } => out.extend(state.live.start(sessionId, attempt)),
                    DshLiveEvent::Delta { sessionId, attempt, block, kind, text, toolCallId, toolName } => {
                        let kind = match kind {
                            DshLiveKind::Thinking => AcpLiveKind::Thinking,
                            DshLiveKind::Text => AcpLiveKind::Text,
                            DshLiveKind::Tool => AcpLiveKind::Tool,
                        };
                        out.extend(state.live.delta(sessionId, attempt, *block, kind, text, toolCallId.clone(), toolName.clone()));
                    }
                    DshLiveEvent::End { sessionId, attempt, committed, messageId } => {
                        out.extend(state.live.end(sessionId, attempt, *committed, messageId.clone()));
                    }
                }
            }
        }
        for event in out {
            self.broadcast(event);
        }
    }

    /// 把一个进程的状态变化推给绑在它上面的会话：`withRouter` 时带上插件状态，模式项有变化时带上新的配置项。
    fn pushRouterUpdates(&self, view: &RouterView, only: Option<&str>, withRouter: bool) {
        let Some(conn) = &view.conn else {
            return;
        };
        let mut events = Vec::new();
        {
            let mut sessions = self.sessions.lock();
            for (id, state) in sessions.iter_mut() {
                if only.is_some_and(|wanted| wanted != id)
                    || !state.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, conn))
                {
                    continue;
                }
                let changed =
                    state.syncPresetMode(view.presets.as_deref(), view.sessionPresets.get(id).map(String::as_str));
                if changed || withRouter {
                    events.push(AcpStreamEvent::SessionUpdated {
                        sessionId: id.clone(),
                        title: None,
                        configOptions: changed.then(|| state.configOptions.clone()),
                        commands: None,
                        running: None,
                        usage: None,
                        contextUsage: None,
                        plan: None,
                        focus: None,
                        background: None,
                        router: withRouter.then(|| view.status.clone()),
                        browserSessionId: None,
                    });
                }
            }
        }
        for event in events {
            self.broadcast(event);
        }
    }

    /// 会话所在进程的插件状态；只有 `dsh` 会话才有。连接上没有登记（宿主没有模型桥、登记失败）算 `disabled`。
    fn routerOf(&self, state: &SessionState) -> Option<AcpRouterStatus> {
        if self.vendor.id() != AcpVendorId::Dsh {
            return None;
        }
        let conn = state.conn.as_ref()?;
        let routers = self.routers.lock();
        Some(
            routers
                .values()
                .find(|entry| entry.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, conn)))
                .map(RouterEntry::status)
                .unwrap_or(AcpRouterStatus {
                    state: AcpRouterState::Disabled,
                    routes: Vec::new(),
                }),
        )
    }

    /// 连接对应的模型桥登记号（没有插件的进程为 `None`）。
    fn ticketForConn(&self, conn: &Arc<AcpConnection>) -> Option<String> {
        self.routers
            .lock()
            .iter()
            .find(|(_, entry)| entry.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, conn)))
            .map(|(ticket, _)| ticket.clone())
    }

    /// 记下某会话刚切到的预设并推给页面（插件的 `SessionPreset` 上报与这里的结果通常先后到达，重复的不再广播）。
    fn recordSessionPreset(&self, ticket: &str, sessionId: &str, preset: &str) {
        let view = {
            let mut routers = self.routers.lock();
            let Some(entry) = routers.get_mut(ticket) else {
                return;
            };
            entry.sessionPresets.insert(sessionId.to_owned(), preset.to_owned());
            entry.view()
        };
        self.pushRouterUpdates(&view, Some(sessionId), false);
    }

    /// 等插件连上并报出预设表与本会话的当前预设。插件没加载 / 没有登记时立刻返回 `None`；超时则返回已有的快照。
    async fn waitRouterReady(&self, ticket: &str, sessionId: &str) -> Option<RouterView> {
        let deadline = Instant::now() + routerWait;
        loop {
            let notified = self.routerWake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let view = self.routers.lock().get(ticket).map(RouterEntry::view)?;
            match view.status.state {
                AcpRouterState::NotLoaded | AcpRouterState::Disabled => return None,
                AcpRouterState::Connected if view.presets.is_some() && view.sessionPresets.contains_key(sessionId) => {
                    return Some(view);
                }
                _ => {}
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return (view.status.state == AcpRouterState::Connected).then_some(view);
            }
            let _ = tokio::time::timeout(remaining, notified).await;
        }
    }

    /// 新建或续接 `dsh` 会话后，等插件上报预设，把「权限」项合成进会话，并按设置对齐一次（§4.6）：
    /// 有记住的预设就切到它；没有记住的预设时只把误留在完全访问上的会话切回 `workspace-write`
    /// （预设表无此项则回退插件上报的非完全访问默认预设），从不自动切到完全访问（DS-C6）。
    /// 会话里没有可插入系统提示的机制，对齐的结果只经配置项（盾牌）广播给页面。
    async fn alignPreset(self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str) {
        if self.vendor.id() != AcpVendorId::Dsh {
            return;
        }
        let Some(ticket) = self.ticketForConn(conn) else {
            return;
        };
        let Some(view) = self.waitRouterReady(&ticket, sessionId).await else {
            return;
        };
        // 预设可能在会话绑定到进程之前就报过了：这里主动合成，页面立刻能看到。
        self.pushRouterUpdates(&view, Some(sessionId), false);
        let (Some(table), Some(actual)) = (&view.presets, view.sessionPresets.get(sessionId)) else {
            return;
        };
        // 完全访问只由主人在会话里亲手开启，从不自动切过去（DS-C6）；记住的预设也不会是完全访问。
        let remembered = self.settings.lock().preset.clone();
        let wanted = if !remembered.is_empty() && remembered != fullAccessPreset {
            remembered
        } else if actual == fullAccessPreset {
            // 回落到基础默认预设；预设表里没有它（用户改过表）就用插件报的默认预设。
            if table.iter().any(|preset| preset == workspacePreset) {
                workspacePreset.to_owned()
            } else {
                match &view.defaultPreset {
                    Some(preset) if preset != fullAccessPreset => preset.clone(),
                    _ => return,
                }
            }
        } else {
            return;
        };
        if &wanted == actual || !table.contains(&wanted) {
            return;
        }
        let Some(host) = self.vendor.modelHost() else {
            return;
        };
        match host.setPreset(&ticket, sessionId, &wanted).await {
            Ok(()) => self.recordSessionPreset(&ticket, sessionId, &wanted),
            Err(reason) => tracing::warn!(reason = %reason, "dsh 会话权限预设对齐失败"),
        }
    }

    /// `dsh` 会话切换权限预设：经模型桥下发给插件并等回执，成功后同步配置项；失败原样带回插件给的原因（502）。
    async fn setPresetOption(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        value: &str,
    ) -> Result<AcpSetConfigResponse, AcpError> {
        let unavailable = || {
            AcpError::unavailable(
                "ACP_CONFIG_FAILED",
                "模型路由插件未加载，不能切换权限预设",
            )
        };
        let (Some(ticket), Some(host)) = (self.ticketForConn(conn), self.vendor.modelHost()) else {
            return Err(unavailable());
        };
        host.setPreset(&ticket, sessionId, value)
            .await
            .map_err(|reason| AcpError::badGateway("ACP_CONFIG_FAILED", reason))?;
        self.recordSessionPreset(&ticket, sessionId, value);
        let configOptions = self
            .sessions
            .lock()
            .get(sessionId)
            .map(|state| state.configOptions.clone())
            .unwrap_or_default();
        Ok(AcpSetConfigResponse { configOptions })
    }

    /// 要求模型桥重算该会话所在进程的 Coda 模型目录（打开模型弹层、页面聚焦时调用）；有变化才会推送。
    pub fn refreshModels(&self, sessionId: &str) -> Result<(), AcpError> {
        if self.vendor.id() != AcpVendorId::Dsh {
            return Err(self.unsupported("模型目录刷新"));
        }
        let conn = match self.sessions.lock().get(sessionId) {
            Some(state) => state.conn.clone(),
            None => {
                return Err(AcpError::notFound(
                    "ACP_SESSION_NOT_FOUND",
                    format!(
                        "未找到已打开的 {} 会话，请先新建或打开会话",
                        self.vendor.id().displayName()
                    ),
                ));
            }
        };
        if let Some(conn) = conn {
            self.refreshCatalogFor(&conn);
        }
        Ok(())
    }

    /// 通知模型桥重算连接所在进程的目录（没有插件的进程什么也不做）。
    fn refreshCatalogFor(&self, conn: &Arc<AcpConnection>) {
        if let (Some(ticket), Some(host)) = (self.ticketForConn(conn), self.vendor.modelHost()) {
            host.refreshCatalog(&ticket);
        }
    }

    pub async fn promptSession(
        self: &Arc<Self>,
        sessionId: &str,
        request: AcpPromptRequest,
    ) -> Result<AcpPromptResponse, AcpError> {
        let directory = {
            let guard = self.sessions.lock();
            let Some(state) = guard.get(sessionId) else {
                return Err(AcpError::notFound(
                    "ACP_SESSION_NOT_FOUND",
                    format!(
                        "未找到已打开的 {} 会话，请先新建或打开会话",
                        self.vendor.id().displayName()
                    ),
                ));
            };
            state.directory.clone()
        };

        let (promptBlocks, displayAttachments) =
            buildPromptBlocks(&directory, &request.text, &request.attachments)?;
        if promptBlocks.is_empty() {
            return Err(AcpError::bad("ACP_EMPTY_PROMPT", "发送内容不能为空"));
        }

        let conn = self.ensureSessionReady(sessionId).await?;
        let userMessage = AcpMessage {
            id: Uuid::new_v4().to_string(),
            role: "user".to_owned(),
            text: request.text.clone(),
            parts: Vec::new(),
            attachments: displayAttachments,
            createdAt: nowMs(),
        };

        let steered = {
            let mut guard = self.sessions.lock();
            let Some(state) = guard.get_mut(sessionId) else {
                return Err(AcpError::notFound("ACP_SESSION_NOT_FOUND", "会话不存在"));
            };
            let wasRunning = state.activePrompts > 0 || state.running;
            // 不支持回合中追加输入的内核（`dsh`）：前端把这类输入排队等回合结束，这里是兜底。
            if wasRunning && !self.features.steering {
                return Err(AcpError::conflict(
                    "ACP_TURN_RUNNING",
                    "上一回合仍在进行，请等它结束后再发送",
                ));
            }
            state.activePrompts += 1;
            state.running = true;
            state.stopReason = None;
            state.focus = None;
            if !wasRunning {
                state.startedAtMs = Some(i64::try_from(nowMs()).unwrap_or(i64::MAX));
            }
            state.conn = Some(conn.clone());
            state.lastTouched = Instant::now();
            // 回合开始后的输出都归这个回合；还在跑的后台命令照常跟踪，回合结束时再看。
            state.autonomous = false;
            state.background = false;
            state.messages.push(userMessage.clone());
            wasRunning
        };
        // 发提示词前让模型桥重算一次目录（不等结果，有变化才推送）。
        self.refreshCatalogFor(&conn);
        // 仅在用户真实发出请求后才登记到工作区会话索引，切换模式空草稿不落左栏。
        self.unhideSession(sessionId);
        self.historyProbes.lock().remove(sessionId);
        self.recordSessionDir(sessionId, &directory);

        self.broadcast(AcpStreamEvent::TurnStart {
            sessionId: sessionId.to_owned(),
            userMessage: Some(userMessage),
        });
        if !steered {
            self.broadcast(AcpStreamEvent::SessionUpdated {
                sessionId: sessionId.to_owned(),
                title: None,
                configOptions: None,
                commands: None,
                running: Some(true),
                usage: None,
                contextUsage: None,
                plan: None,
                focus: Some(String::new()),
                background: Some(false),
                router: None,
                browserSessionId: None,
            });
        }

        let hub = self.clone();
        let sid = sessionId.to_owned();
        tokio::spawn(async move {
            let res = conn
                .request(
                    "session/prompt",
                    json!({
                        "sessionId": sid,
                        "prompt": promptBlocks,
                    }),
                    None,
                )
                .await;

            match res {
                Ok(val) => {
                    let stopReason = val
                        .get("stopReason")
                        .and_then(Value::as_str)
                        .unwrap_or("end_turn")
                        .to_owned();
                    let usage = val.get("usage").and_then(parseUsage);
                    let mut background = false;
                    let finished = {
                        let mut guard = hub.sessions.lock();
                        if let Some(state) = guard.get_mut(&sid) {
                            let wasActive = state.activePrompts > 0;
                            state.activePrompts = state.activePrompts.saturating_sub(1);
                            if usage.is_some() {
                                state.usage = usage.clone();
                            }
                            if wasActive && state.activePrompts == 0 {
                                state.running = false;
                                state.startedAtMs = None;
                                state.focus = None;
                                state.stopReason = Some(stopReason.clone());
                                if let Some(last) = state.messages.last_mut()
                                    && last.role == "assistant"
                                {
                                    last.createdAt = nowMs();
                                }
                                // 取消会让 agy 结束它的命令；正常结束时还没跑完的非守护命令转入后台运行态。
                                if stopReason == "cancelled" {
                                    state.clearBackground();
                                }
                                state.background = state.backgroundNow();
                                background = state.background;
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    };
                    if finished {
                        hub.cancelPendingForSession(&sid);
                        // 回合结束：没定稿的实时预览（失败或被取消的那次生成）撤回。
                        hub.finishLive(std::slice::from_ref(&sid));
                        hub.broadcast(AcpStreamEvent::TurnDone {
                            sessionId: sid.clone(),
                            stopReason,
                            usage: usage.clone(),
                        });
                        hub.broadcast(AcpStreamEvent::SessionUpdated {
                            sessionId: sid,
                            title: None,
                            configOptions: None,
                            commands: None,
                            running: Some(false),
                            usage,
                            contextUsage: None,
                            plan: None,
                            focus: Some(String::new()),
                            background: Some(background),
                            router: None,
                            browserSessionId: None,
                        });
                    }
                }
                Err(err) => {
                    let authNeeded = hub.authError(&err);
                    if authNeeded {
                        hub.meta.lock().authState = AcpAuthState::AuthRequired;
                    }
                    let finished = {
                        let mut guard = hub.sessions.lock();
                        if let Some(state) = guard.get_mut(&sid) {
                            let wasActive = state.activePrompts > 0;
                            state.activePrompts = state.activePrompts.saturating_sub(1);
                            if wasActive && state.activePrompts == 0 {
                                state.running = false;
                                state.startedAtMs = None;
                                state.clearBackground();
                                state.background = false;
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    };
                    if finished {
                        let code = if authNeeded {
                            Some("ACP_AUTH_REQUIRED".to_owned())
                        } else if err.code == -32099 {
                            Some("ACP_EXITED".to_owned())
                        } else {
                            None
                        };
                        hub.cancelPendingForSession(&sid);
                        hub.finishLive(std::slice::from_ref(&sid));
                        hub.broadcast(AcpStreamEvent::TurnError {
                            sessionId: sid.clone(),
                            message: err.message,
                            code,
                        });
                        hub.broadcast(AcpStreamEvent::SessionUpdated {
                            sessionId: sid,
                            title: None,
                            configOptions: None,
                            commands: None,
                            running: Some(false),
                            usage: None,
                            contextUsage: None,
                            plan: None,
                            focus: Some(String::new()),
                            background: Some(false),
                            router: None,
                            browserSessionId: None,
                        });
                    }
                }
            }
        });

        Ok(AcpPromptResponse {
            accepted: true,
            steered,
        })
    }

    pub async fn cancelSession(self: &Arc<Self>, sessionId: &str) -> Result<(), AcpError> {
        self.cancelPendingForSession(sessionId);
        let (boundConn, directory) = {
            let guard = self.sessions.lock();
            guard
                .get(sessionId)
                .map(|s| (s.conn.clone(), Some(s.directory.clone())))
                .unwrap_or((None, None))
        };
        if let Some(conn) = self.findLiveSessionConn(boundConn, directory.as_deref()) {
            conn.notify("session/cancel", json!({ "sessionId": sessionId }))
                .map_err(|err| self.rpcError("ACP_CANCEL_FAILED", err))?;
        }
        // 没有进行中的回合时停的是后台命令与 agy 自己接着的输出（agy 收到 session/cancel 会结束它的命令）：
        // 不会再有回合结束来收尾，这里直接收起后台运行态。
        if let Some(state) = self.sessions.lock().get_mut(sessionId)
            && state.activePrompts == 0
        {
            state.clearBackground();
        }
        self.syncBackground(sessionId);
        Ok(())
    }

    pub fn replyPermission(
        &self,
        sessionId: &str,
        request: AcpPermissionReplyRequest,
    ) -> Result<(), AcpError> {
        let cancelled = request.cancelled.unwrap_or(false) || request.optionId.is_none();
        let pending = {
            let mut guard = self.pendingPermissions.lock();
            let Some(item) = guard.get(&request.requestId) else {
                return Err(AcpError::notFound(
                    "ACP_PERMISSION_NOT_FOUND",
                    "授权请求已过期或已处理",
                ));
            };
            if item.request.sessionId != sessionId {
                return Err(AcpError::bad(
                    "ACP_SESSION_MISMATCH",
                    "授权请求不属于当前会话",
                ));
            }
            // 先校验选项再移除：无效答复不能吞掉请求，否则 agy 一直等不到回复，主人也无法重答。
            if !cancelled
                && !item
                    .request
                    .options
                    .iter()
                    .any(|opt| Some(opt.optionId.as_str()) == request.optionId.as_deref())
            {
                return Err(AcpError::bad("ACP_OPTION_INVALID", "无效的授权选项"));
            }
            guard.remove(&request.requestId).expect("verified entry")
        };

        let outcome = if cancelled {
            json!({ "outcome": { "outcome": "cancelled" } })
        } else {
            let optionId = request.optionId.as_deref().unwrap_or("");
            json!({ "outcome": { "outcome": "selected", "optionId": optionId } })
        };

        pending
            .conn
            .respondResult(pending.rpcId, outcome)
            .map_err(|err| self.rpcError("ACP_REPLY_FAILED", err))?;

        self.touchActivity(sessionId);
        self.broadcast(AcpStreamEvent::PermissionResolved {
            sessionId: sessionId.to_owned(),
            requestId: request.requestId,
            optionId: if cancelled { None } else { request.optionId },
            cancelled,
        });
        Ok(())
    }

    pub fn replyElicit(
        &self,
        sessionId: &str,
        request: AcpElicitReplyRequest,
    ) -> Result<(), AcpError> {
        if !self.features.elicit {
            return Err(self.unsupported("表单提问"));
        }
        // 先校验动作再移除挂起项，理由同 replyPermission。
        let action = match request.action.as_str() {
            "accept" | "decline" | "cancel" => request.action.clone(),
            _ => return Err(AcpError::bad("ACP_ELICIT_ACTION_INVALID", "无效的答复动作")),
        };
        let pending = {
            let mut guard = self.pendingElicitations.lock();
            let Some(item) = guard.get(&request.requestId) else {
                return Err(AcpError::notFound(
                    "ACP_ELICIT_NOT_FOUND",
                    "提问请求已过期或已处理",
                ));
            };
            if !item.request.sessionId.is_empty() && item.request.sessionId != sessionId {
                return Err(AcpError::bad(
                    "ACP_SESSION_MISMATCH",
                    "提问请求不属于当前会话",
                ));
            }
            guard.remove(&request.requestId).expect("verified entry")
        };

        let result = if action == "accept" {
            json!({
                "action": "accept",
                "content": request.content.unwrap_or_else(|| json!({})),
            })
        } else {
            json!({ "action": action })
        };

        pending
            .conn
            .respondResult(pending.rpcId, result)
            .map_err(|err| self.rpcError("ACP_REPLY_FAILED", err))?;

        self.touchActivity(sessionId);
        self.broadcast(AcpStreamEvent::ElicitResolved {
            sessionId: sessionId.to_owned(),
            requestId: request.requestId,
            action,
        });
        Ok(())
    }

    /// 主人刚答了卡片，agy 随后才接着输出：收尾计时从这里重新算，免得刚答完就收起后台运行态。
    fn touchActivity(&self, sessionId: &str) {
        if let Some(state) = self.sessions.lock().get_mut(sessionId) {
            state.lastActivity = Instant::now();
        }
    }

    fn hasPendingCards(&self, sessionId: &str) -> bool {
        self.pendingPermissions.lock().values().any(|p| p.request.sessionId == sessionId)
            || self.pendingElicitations.lock().values().any(|e| e.request.sessionId == sessionId)
    }

    /// 后台运行态变了就推给页面。
    fn syncBackground(&self, sessionId: &str) {
        let changed = {
            let mut guard = self.sessions.lock();
            let Some(state) = guard.get_mut(sessionId) else {
                return;
            };
            let now = state.backgroundNow();
            (now != state.background).then(|| {
                state.background = now;
                now
            })
        };
        if let Some(active) = changed {
            self.broadcast(backgroundEvent(sessionId.to_owned(), active));
        }
    }

    /// agy 自己接着输出时的收尾计时：安静满 `autonomousQuiet`、且没有待处理的授权或提问卡片时算它说完。
    fn spawnSettle(self: &Arc<Self>, sessionId: String) {
        let hub = self.clone();
        tokio::spawn(async move {
            loop {
                let waitingCard = hub.hasPendingCards(&sessionId);
                let wait = {
                    let mut guard = hub.sessions.lock();
                    let Some(state) = guard.get_mut(&sessionId) else {
                        return;
                    };
                    if !state.autonomous {
                        return;
                    }
                    let quiet = state.lastActivity.elapsed();
                    if quiet < autonomousQuiet {
                        autonomousQuiet - quiet
                    } else if waitingCard {
                        autonomousQuiet
                    } else {
                        state.autonomous = false;
                        break;
                    }
                };
                tokio::time::sleep(wait).await;
            }
            hub.syncBackground(&sessionId);
        });
    }

    pub async fn shutdown(&self) {
        self.disconnectAll().await;
        self.streams.lock().clear();
    }

    /// 这条 JSON-RPC 错误是否表示要登录：只对有认证流程的供应商成立（`dsh` 没有，`-32000` 对它只是普通失败）。
    fn authError(&self, err: &JsonRpcError) -> bool {
        self.features.auth && isAuthRequiredError(err)
    }

    /// JSON-RPC 错误转成路由错误；没有认证流程的供应商不映射成「请先登录」。
    fn rpcError(&self, code: &'static str, err: JsonRpcError) -> AcpError {
        if self.features.auth {
            return mapRpcError(code, err);
        }
        if err.code == -32098 {
            return AcpError::timeout(err.message);
        }
        AcpError::badGateway(code, err.message)
    }

    pub fn pulseSnapshot(&self) -> AcpPulseSnapshot {
        let sessions = self.sessions.lock();
        let sessionDirs = self.sessionDirs.lock();
        let pendingPermissions = self.pendingPermissions.lock();
        let pendingElicitations = self.pendingElicitations.lock();

        let running = sessions
            .values()
            .filter(|s| s.running || s.activePrompts > 0)
            .map(|s| AcpPulseRunningSession {
                sessionId: s.sessionId.clone(),
                directory: s.directory.clone(),
                title: s.title.clone(),
                startedAtMs: s.startedAtMs,
            })
            .collect();

        let resolveDir = |sessionId: &str| -> String {
            sessions
                .get(sessionId)
                .map(|s| s.directory.clone())
                .or_else(|| sessionDirs.get(sessionId).cloned())
                .unwrap_or_default()
        };

        let mut pending = Vec::new();
        for p in pendingPermissions.values() {
            pending.push(AcpPulsePendingItem {
                kind: "permission",
                requestId: p.request.requestId.clone(),
                sessionId: p.request.sessionId.clone(),
                directory: resolveDir(&p.request.sessionId),
                title: p.request.title.clone(),
                toolName: p.request.toolName.clone(),
            });
        }
        for e in pendingElicitations.values() {
            pending.push(AcpPulsePendingItem {
                kind: "elicit",
                requestId: e.request.requestId.clone(),
                sessionId: e.request.sessionId.clone(),
                directory: resolveDir(&e.request.sessionId),
                title: e.request.message.clone(),
                toolName: String::new(),
            });
        }

        AcpPulseSnapshot {
            vendor: self.vendor.id().asStr(),
            running,
            pending,
        }
    }

    /// 取消归属指定连接的待决授权与提问卡片，不影响其他工程的连接。
    fn cancelPendingForConn(&self, conn: &Arc<AcpConnection>) {
        let permIds: Vec<String> = self
            .pendingPermissions
            .lock()
            .iter()
            .filter(|(_, p)| Arc::ptr_eq(&p.conn, conn))
            .map(|(k, _)| k.clone())
            .collect();
        for id in permIds {
            if let Some(p) = self.pendingPermissions.lock().remove(&id) {
                self.broadcast(AcpStreamEvent::PermissionResolved {
                    sessionId: p.request.sessionId,
                    requestId: p.request.requestId,
                    optionId: None,
                    cancelled: true,
                });
            }
        }
        let elicitIds: Vec<String> = self
            .pendingElicitations
            .lock()
            .iter()
            .filter(|(_, e)| Arc::ptr_eq(&e.conn, conn))
            .map(|(k, _)| k.clone())
            .collect();
        for id in elicitIds {
            if let Some(e) = self.pendingElicitations.lock().remove(&id) {
                self.broadcast(AcpStreamEvent::ElicitResolved {
                    sessionId: e.request.sessionId,
                    requestId: e.request.requestId,
                    action: "cancel".to_owned(),
                });
            }
        }
    }

    fn cancelPendingForSession(&self, sessionId: &str) {
        let permIds: Vec<String> = self
            .pendingPermissions
            .lock()
            .iter()
            .filter(|(_, p)| p.request.sessionId == sessionId)
            .map(|(k, _)| k.clone())
            .collect();
        for id in permIds {
            if let Some(p) = self.pendingPermissions.lock().remove(&id) {
                let _ = p
                    .conn
                    .respondResult(p.rpcId, json!({ "outcome": { "outcome": "cancelled" } }));
                self.broadcast(AcpStreamEvent::PermissionResolved {
                    sessionId: sessionId.to_owned(),
                    requestId: id,
                    optionId: None,
                    cancelled: true,
                });
            }
        }
        let elicitIds: Vec<String> = self
            .pendingElicitations
            .lock()
            .iter()
            .filter(|(_, e)| e.request.sessionId == sessionId)
            .map(|(k, _)| k.clone())
            .collect();
        for id in elicitIds {
            if let Some(e) = self.pendingElicitations.lock().remove(&id) {
                let _ = e
                    .conn
                    .respondResult(e.rpcId, json!({ "action": "cancel" }));
                self.broadcast(AcpStreamEvent::ElicitResolved {
                    sessionId: sessionId.to_owned(),
                    requestId: id,
                    action: "cancel".to_owned(),
                });
            }
        }
    }

    fn buildSessionDetail(&self, state: &SessionState) -> AcpSessionDetail {
        let pendingPermissions = self
            .pendingPermissions
            .lock()
            .values()
            .filter(|p| p.request.sessionId == state.sessionId)
            .map(|p| p.request.clone())
            .collect();
        let pendingElicitations = self
            .pendingElicitations
            .lock()
            .values()
            .filter(|e| e.request.sessionId == state.sessionId)
            .map(|e| e.request.clone())
            .collect();
        AcpSessionDetail {
            sessionId: state.sessionId.clone(),
            directory: state.directory.clone(),
            title: state.title.clone(),
            running: state.running,
            background: state.background,
            configOptions: state.configOptions.clone(),
            commands: state.commands.clone(),
            tier: state.tier.clone(),
            messages: state.messages.clone(),
            pendingPermissions,
            pendingElicitations,
            usage: state.usage.clone(),
            contextUsage: state.contextUsage.clone(),
            plan: state.plan.clone(),
            focus: state.focus.clone(),
            stopReason: state.stopReason.clone(),
            router: self.routerOf(state),
            browserSessionId: state.browserSessionId.clone(),
            live: state.live.snapshot(),
        }
    }

    fn recordSessionDir(&self, sessionId: &str, directory: &str) {
        let snapshot = {
            let mut guard = self.sessionDirs.lock();
            if guard.get(sessionId).is_some_and(|cur| cur == directory) {
                return;
            }
            guard.insert(sessionId.to_owned(), directory.to_owned());
            guard.clone()
        };
        let _ = saveSessionDirs(&self.harnessDir, self.vendor.id().filePrefix(), &snapshot);
    }

    fn removeSessionDir(&self, sessionId: &str) {
        let snapshot = {
            let mut guard = self.sessionDirs.lock();
            if guard.remove(sessionId).is_none() {
                return;
            }
            guard.clone()
        };
        let _ = saveSessionDirs(&self.harnessDir, self.vendor.id().filePrefix(), &snapshot);
    }

    fn hideSession(&self, sessionId: &str) {
        let snapshot = {
            let mut guard = self.hiddenSessions.lock();
            if !guard.insert(sessionId.to_owned()) {
                return;
            }
            if guard.len() > maxHiddenSessions {
                let overflow = guard.len() - maxHiddenSessions;
                let victims: Vec<String> = guard
                    .iter()
                    .filter(|id| id.as_str() != sessionId)
                    .take(overflow)
                    .cloned()
                    .collect();
                for victim in victims {
                    guard.remove(&victim);
                }
            }
            guard.clone()
        };
        let _ = saveHiddenSessions(&self.harnessDir, self.vendor.id().filePrefix(), &snapshot);
    }

    fn unhideSession(&self, sessionId: &str) {
        let snapshot = {
            let mut guard = self.hiddenSessions.lock();
            if !guard.remove(sessionId) {
                return;
            }
            guard.clone()
        };
        let _ = saveHiddenSessions(&self.harnessDir, self.vendor.id().filePrefix(), &snapshot);
    }

    fn spawnInboundLoop(
        self: &Arc<Self>,
        conn: Arc<AcpConnection>,
        mut rx: mpsc::UnboundedReceiver<InboundMessage>,
        spec: LaunchSpec,
    ) {
        let hub = self.clone();
        tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                match msg {
                    InboundMessage::Notification { method, params } => {
                        if method == "session/update" {
                            hub.handleSessionUpdate(&conn, &params);
                        }
                    }
                    InboundMessage::Request { id, method, params } => {
                        hub.handleInboundRequest(&conn, id, &method, &params);
                    }
                    InboundMessage::Reply { waiter, result } => {
                        let _ = waiter.send(result);
                    }
                    InboundMessage::Closed { stderr } => {
                        // 进程已退出：删临时文件，并交还供应商（吊销登记号等）。
                        hub.releaseSpec(&spec);
                        let (stillTracked, anyConnected) = {
                            let mut pool = hub.conns.lock();
                            let removed = pool.removeConn(&conn);
                            (removed, pool.hasAlive())
                        };
                        // 仅在全部连接都已断开时才写入全局 lastError，避免单工程异常退出污染其他正常工程的状态。
                        if stillTracked && !anyConnected && !stderr.is_empty() {
                            hub.meta.lock().lastError =
                                Some((Some("ACP_EXITED".to_owned()), stderr.clone()));
                        }
                        hub.cancelPendingForConn(&conn);

                        // 只清理绑定到这条已断开连接的会话与授权，不影响其他工程的活跃进程与会话。
                        let mut runningIds = Vec::new();
                        let mut backgroundIds = Vec::new();
                        let mut revokedGrants = Vec::new();
                        let mut connSessions = Vec::new();
                        {
                            let mut sessions = hub.sessions.lock();
                            for (id, state) in sessions.iter_mut() {
                                if !state
                                    .conn
                                    .as_ref()
                                    .is_some_and(|c| Arc::ptr_eq(c, &conn))
                                {
                                    continue;
                                }
                                state.conn = None;
                                state.loaded = false;
                                state.replaying = false;
                                connSessions.push(id.clone());
                                if state.running || state.activePrompts > 0 {
                                    state.running = false;
                                    state.activePrompts = 0;
                                    state.startedAtMs = None;
                                    runningIds.push(id.clone());
                                }
                                // 后台命令随该工程的 agy 进程一起结束了。
                                state.clearBackground();
                                if std::mem::take(&mut state.background) {
                                    backgroundIds.push(id.clone());
                                }
                                if let Some(grant) = state.toolkitGrant.take() {
                                    revokedGrants.push(grant);
                                }
                            }
                        }
                        for grant in revokedGrants {
                            hub.revokeGrant(Some(grant));
                        }
                        hub.finishLive(&connSessions);
                        for sid in &backgroundIds {
                            hub.broadcast(backgroundEvent(sid.clone(), false));
                        }
                        let label = hub.vendor.id().processLabel();
                        let exitMsg = if stderr.is_empty() {
                            format!("{label} 进程意外断开")
                        } else {
                            format!("{label} 进程意外断开：{stderr}")
                        };
                        for sid in &runningIds {
                            hub.broadcast(AcpStreamEvent::TurnError {
                                sessionId: sid.clone(),
                                message: exitMsg.clone(),
                                code: Some("ACP_EXITED".to_owned()),
                            });
                            hub.broadcast(AcpStreamEvent::SessionUpdated {
                                sessionId: sid.clone(),
                                title: None,
                                configOptions: None,
                                commands: None,
                                running: Some(false),
                                usage: None,
                                contextUsage: None,
                                plan: None,
                                focus: Some(String::new()),
                                background: None,
                                router: None,
                                browserSessionId: None,
                            });
                        }
                        if stillTracked || !runningIds.is_empty() || !backgroundIds.is_empty() {
                            let status = hub.buildStatus(anyConnected);
                            hub.broadcast(AcpStreamEvent::Status { status });
                        }
                        break;
                    }
                }
            }
        });
    }

    fn handleInboundRequest(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        id: Value,
        method: &str,
        params: &Value,
    ) {
        match method {
            "session/request_permission" => {
                let requestId = Uuid::new_v4().to_string();
                let Some(mut perm) = parsePermissionRequest(requestId.clone(), params) else {
                    let _ = conn.respondResult(id, json!({ "outcome": { "outcome": "cancelled" } }));
                    return;
                };
                // `dsh` 的授权请求只带 `toolCallId`，工具名与参数在先到的 `tool_call` 通知里：从会话里已有的工具调用补全。
                if perm.title.is_empty()
                    && perm.toolName.is_empty()
                    && let Some(tool) = self
                        .sessions
                        .lock()
                        .get(&perm.sessionId)
                        .and_then(|state| state.findTool(&perm.toolCallId).cloned())
                {
                    perm.toolName = tool.name;
                    perm.title = tool.title;
                    perm.kind = tool.kind;
                    perm.args = tool.args;
                    perm.diffs = tool.diffs;
                }
                // 本会话读过远端不可信内容：去掉「总是允许」类选项，卡片标出提示（`T-D10`）。
                if self.sessionTainted(&perm.sessionId) {
                    perm.tainted = true;
                    perm.options.retain(|o| o.kind != "allow_always");
                }
                self.pendingPermissions.lock().insert(
                    requestId,
                    PendingPermission {
                        request: perm.clone(),
                        rpcId: id,
                        conn: conn.clone(),
                    },
                );
                let sessionId = perm.sessionId.clone();
                self.broadcast(AcpStreamEvent::PermissionRequested { permission: perm });
                self.noteActivity(&sessionId);
            }
            "elicitation/create" | "session/elicit" if self.features.elicit => {
                // 只声明了表单模式：其他模式（如 url）按规范回 -32602；不写 mode 的旧构建按表单处理。
                if params.get("mode").and_then(Value::as_str).is_some_and(|mode| mode != "form") {
                    let _ = conn.respondError(id, -32602, "Coda Harness 只支持表单提问");
                    return;
                }
                let requestId = Uuid::new_v4().to_string();
                let Some(elicit) = parseElicitRequest(requestId.clone(), params) else {
                    let _ = conn.respondResult(id, json!({ "action": "cancel" }));
                    return;
                };
                self.pendingElicitations.lock().insert(
                    requestId,
                    PendingElicit {
                        request: elicit.clone(),
                        rpcId: id,
                        conn: conn.clone(),
                    },
                );
                let sessionId = elicit.sessionId.clone();
                self.broadcast(AcpStreamEvent::ElicitRequested { elicit });
                self.noteActivity(&sessionId);
            }
            _ => {
                let _ = conn.respondError(id, -32601, &format!("未实现的客户端方法：{method}"));
            }
        }
    }

    /// 回合外 agy 发来卡片：同样算它自己接着在做事。
    fn noteActivity(self: &Arc<Self>, sessionId: &str) {
        let settle = self.sessions.lock().get_mut(sessionId).is_some_and(SessionState::noteActivity);
        self.syncBackground(sessionId);
        if settle {
            self.spawnSettle(sessionId.to_owned());
        }
    }

    fn bufferEarlyUpdate(
        &self,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        kind: &str,
        update: &serde_json::Map<String, Value>,
    ) {
        if !matches!(
            kind,
            "config_option_update"
                | "current_mode_update"
                | "available_commands_update"
                | "usage_update"
                | "plan"
                | "plan_update"
                | "plan_removed"
                | "session_info_update"
        ) {
            return;
        }
        let connPtr = Arc::as_ptr(conn) as usize;
        let mut early = self.earlyUpdates.lock();
        let creating = self.creatingConns.lock();
        if creating.get(&connPtr).copied().unwrap_or(0) == 0 {
            return;
        }
        drop(creating);

        let now = Instant::now();
        early.retain(|_, item| now.saturating_duration_since(item.updatedAt) < earlyUpdateTtl);
        if !early.contains_key(sessionId)
            && early.len() >= maxEarlyUpdates
            && let Some(oldestKey) = early
                .iter()
                .min_by_key(|(_, item)| item.updatedAt)
                .map(|(k, _)| k.clone())
        {
            early.remove(&oldestKey);
        }
        let entry = early
            .entry(sessionId.to_owned())
            .or_insert_with(|| EarlySessionUpdates::new(connPtr));
        entry.connPtr = connPtr;
        entry.updatedAt = now;
        match kind {
            "config_option_update" => {
                if let Some(raw) = update.get("configOptions") {
                    let opts = parseConfigOptions(raw);
                    if !opts.is_empty() {
                        if opts.iter().any(isModeOption) {
                            entry.currentModeId = None;
                        }
                        entry.configOptions = Some(opts);
                    }
                }
            }
            "current_mode_update" => {
                if let Some(modeId) = update.get("currentModeId").and_then(Value::as_str) {
                    entry.currentModeId = Some(modeId.to_owned());
                }
            }
            "available_commands_update" => {
                if let Some(raw) = update.get("availableCommands") {
                    entry.commands = Some(parseCommands(raw));
                }
            }
            "usage_update" => {
                if let Some(ctxUsage) = parseContextUsage(update) {
                    entry.contextUsage = Some(ctxUsage);
                }
            }
            "plan" | "plan_update" => {
                if let Some(plan) = parsePlanUpdate(update) {
                    entry.plan = Some(plan);
                }
            }
            "plan_removed" => {
                entry.plan = Some(Vec::new());
            }
            "session_info_update" => {
                if let Some(title) = update.get("title").and_then(Value::as_str) {
                    entry.title = Some(title.to_owned());
                }
            }
            _ => {}
        }
    }

    fn handleSessionUpdate(self: &Arc<Self>, conn: &Arc<AcpConnection>, params: &Value) {
        let Some(obj) = params.as_object() else {
            return;
        };
        let Some(sessionId) = obj.get("sessionId").and_then(Value::as_str) else {
            return;
        };
        let Some(update) = obj.get("update").and_then(Value::as_object) else {
            return;
        };
        let Some(kind) = update.get("sessionUpdate").and_then(Value::as_str) else {
            return;
        };

        // 只读历史探测期间的回放通知只记是否读到实际内容，不写入内存会话表，也不向外广播。
        {
            let mut probing = self.probingSessions.lock();
            if let Some(entry) = probing.get_mut(sessionId) {
                if isReadableHistoryUpdate(kind, update) {
                    entry.sawHistory = true;
                }
                return;
            }
        }

        let order = self.liveOrder.lock();
        let mut broadcastEvents = Vec::new();
        let mut settle = false;
        {
            let mut guard = self.sessions.lock();
            let Some(state) = guard.get_mut(sessionId) else {
                // 不为未知或已关闭会话在 `self.sessions` 新建条目；仅在当前连接存在在途创建时暂存初始化/配置类通知。
                self.bufferEarlyUpdate(conn, sessionId, kind, update);
                return;
            };
            let replaying = state.replaying;
            let eventTime = extractUpdateTimestamp(update)
                .unwrap_or_else(|| if replaying { 0 } else { nowMs() });
            // 回合外实时收到的正文与思考：agy 在后台命令跑完后自己接着输出（工具调用在下面单独判断）。
            if !replaying && matches!(kind, "agent_message_chunk" | "agent_thought_chunk") {
                settle = state.noteActivity();
            }

            // `dsh` 实时预览对账：定稿的思考与正文先和实时尾巴核对，已显示过的不再重复下发（`live.rs`）。
            let mut consumed = false;
            if !replaying {
                match kind {
                    "agent_message_chunk" | "agent_thought_chunk" => {
                        if let Some(text) = update.get("content").and_then(extractContentText).filter(|t| !t.is_empty()) {
                            let liveKind = if kind == "agent_thought_chunk" { AcpLiveKind::Thinking } else { AcpLiveKind::Text };
                            let messageId = update.get("messageId").and_then(Value::as_str);
                            let (steps, used) = state.live.content(sessionId, liveKind, &text, messageId);
                            state.applyLive(steps, eventTime, &mut broadcastEvents);
                            consumed = used;
                        }
                    }
                    "tool_call" | "tool_call_update" | "usage_update" | "plan" | "plan_update" | "plan_removed" => {
                        let toolCallId = if kind == "tool_call" { update.get("toolCallId").and_then(Value::as_str) } else { None };
                        broadcastEvents.extend(state.live.boundary(sessionId, toolCallId));
                    }
                    _ => {}
                }
            }

            match kind {
                "user_message_chunk" => {
                    if replaying
                        && let Some(text) = update.get("content").and_then(extractContentText)
                    {
                        state.pushUserChunk(&text, eventTime);
                    }
                }
                "agent_message_chunk" if !consumed => {
                    if let Some(content) = update.get("content") {
                        if let Some(text) = extractContentText(content)
                            && !text.is_empty()
                        {
                            state.pushAssistantText(&text, eventTime);
                            if !replaying {
                                broadcastEvents.push(AcpStreamEvent::TurnText {
                                    sessionId: sessionId.to_owned(),
                                    delta: text,
                                });
                            }
                        } else if let Some(part) = extractRichContentPart(content) {
                            state.pushAssistantPart(part.clone(), eventTime);
                            if !replaying {
                                broadcastEvents.push(AcpStreamEvent::TurnPart {
                                    sessionId: sessionId.to_owned(),
                                    part,
                                });
                            }
                        }
                    }
                }
                "agent_thought_chunk" if !consumed => {
                    if let Some(text) = update.get("content").and_then(extractContentText)
                        && !text.is_empty()
                    {
                        state.pushAssistantThinking(&text, eventTime);
                        if !replaying {
                            broadcastEvents.push(AcpStreamEvent::TurnThinking {
                                sessionId: sessionId.to_owned(),
                                delta: text,
                            });
                        }
                    }
                }
                "tool_call" | "tool_call_update" => {
                    if let Some(tool) = parseToolCall(update) {
                        let wasOpen = state.openCommands.contains(&tool.toolCallId);
                        let merged = state.upsertToolCall(tool, eventTime);
                        // 同步提取 `agy` 原生任务清单（`update_steps`）与活动焦点（`update_focus`），历史回放时同样重建最新清单。
                        let updatedPlan = extractStepsFromTool(&merged);
                        let updatedFocus = extractFocusFromTool(&merged);
                        if let Some(ref plan) = updatedPlan {
                            state.plan = plan.clone();
                        }
                        if let Some(ref focus) = updatedFocus {
                            state.focus = Some(focus.clone());
                        }
                        if !replaying {
                            // 进行中的工具调用，或正在跟踪的后台命令跑完（agy 随后会醒来汇报）才算回合外的活动；
                            // 停止后 agy 收尾已取消的命令发来的结束更新不算，免得刚停下又亮起后台运行态。
                            if wasOpen || matches!(merged.status.as_str(), "pending" | "in_progress") {
                                settle = state.noteActivity();
                            }
                            state.trackCommand(&merged);
                            broadcastEvents.push(AcpStreamEvent::TurnTool {
                                sessionId: sessionId.to_owned(),
                                tool: merged,
                            });
                            if updatedPlan.is_some() || updatedFocus.is_some() {
                                broadcastEvents.push(AcpStreamEvent::SessionUpdated {
                                    sessionId: sessionId.to_owned(),
                                    title: None,
                                    configOptions: None,
                                    commands: None,
                                    running: None,
                                    usage: None,
                                    contextUsage: None,
                                    plan: updatedPlan,
                                    focus: updatedFocus,
                                    background: None,
                                    router: None,
                                    browserSessionId: None,
                                });
                            }
                        }
                    }
                }
                "plan" | "plan_update" => {
                    if let Some(plan) = parsePlanUpdate(update) {
                        state.plan = plan.clone();
                        if !replaying {
                            broadcastEvents.push(AcpStreamEvent::SessionUpdated {
                                sessionId: sessionId.to_owned(),
                                title: None,
                                configOptions: None,
                                commands: None,
                                running: None,
                                usage: None,
                                contextUsage: None,
                                plan: Some(plan),
                                focus: None,
                                background: None,
                                router: None,
                                browserSessionId: None,
                            });
                        }
                    }
                }
                "plan_removed" => {
                    state.plan.clear();
                    if !replaying {
                        broadcastEvents.push(AcpStreamEvent::SessionUpdated {
                            sessionId: sessionId.to_owned(),
                            title: None,
                            configOptions: None,
                            commands: None,
                            running: None,
                            usage: None,
                            contextUsage: None,
                            plan: Some(Vec::new()),
                            focus: None,
                            background: None,
                            router: None,
                            browserSessionId: None,
                        });
                    }
                }
                "usage_update" => {
                    if let Some(ctxUsage) = parseContextUsage(update) {
                        state.contextUsage = Some(ctxUsage.clone());
                        if !replaying {
                            broadcastEvents.push(AcpStreamEvent::SessionUpdated {
                                sessionId: sessionId.to_owned(),
                                title: None,
                                configOptions: None,
                                commands: None,
                                running: None,
                                usage: None,
                                contextUsage: Some(ctxUsage),
                                plan: None,
                                focus: None,
                                background: None,
                                router: None,
                                browserSessionId: None,
                            });
                        }
                    }
                }
                "session_info_update" => {
                    if let Some(title) = update.get("title").and_then(Value::as_str) {
                        state.title = title.to_owned();
                        if !replaying {
                            broadcastEvents.push(AcpStreamEvent::SessionUpdated {
                                sessionId: sessionId.to_owned(),
                                title: Some(state.title.clone()),
                                configOptions: None,
                                commands: None,
                                running: None,
                                usage: None,
                                contextUsage: None,
                                plan: None,
                                focus: None,
                                background: None,
                                router: None,
                                browserSessionId: None,
                            });
                        }
                    }
                }
                "config_option_update" => {
                    if let Some(raw) = update.get("configOptions") {
                        state.replaceConfigOptions(parseConfigOptions(raw));
                        if !replaying {
                            broadcastEvents.push(AcpStreamEvent::SessionUpdated {
                                sessionId: sessionId.to_owned(),
                                title: None,
                                configOptions: Some(state.configOptions.clone()),
                                commands: None,
                                running: None,
                                usage: None,
                                contextUsage: None,
                                plan: None,
                                focus: None,
                                background: None,
                                router: None,
                                browserSessionId: None,
                            });
                        }
                    }
                }
                // 旧版会话模式的切换通知：agy 自己切了模式（如规划结束后）时同步到模式项。
                "current_mode_update" => {
                    if let Some(modeId) = update.get("currentModeId").and_then(Value::as_str)
                        && let Some(option) = state.configOptions.iter_mut().find(|o| isModeOption(o))
                    {
                        option.currentValue = modeId.to_owned();
                        if !replaying {
                            broadcastEvents.push(AcpStreamEvent::SessionUpdated {
                                sessionId: sessionId.to_owned(),
                                title: None,
                                configOptions: Some(state.configOptions.clone()),
                                commands: None,
                                running: None,
                                usage: None,
                                contextUsage: None,
                                plan: None,
                                focus: None,
                                background: None,
                                router: None,
                                browserSessionId: None,
                            });
                        }
                    }
                }
                "available_commands_update" => {
                    if let Some(raw) = update.get("availableCommands") {
                        let cmds = parseCommands(raw);
                        state.commands = cmds.clone();
                        if !replaying {
                            broadcastEvents.push(AcpStreamEvent::SessionUpdated {
                                sessionId: sessionId.to_owned(),
                                title: None,
                                configOptions: None,
                                commands: Some(cmds),
                                running: None,
                                usage: None,
                                contextUsage: None,
                                plan: None,
                                focus: None,
                                background: None,
                                router: None,
                                browserSessionId: None,
                            });
                        }
                    }
                }
                _ => {
                    // 协议扩展出的未知 sessionUpdate 类型宽容忽略，保证向前兼容。
                }
            }
        }

        for event in broadcastEvents {
            self.broadcast(event);
        }
        drop(order);
        self.syncBackground(sessionId);
        if settle {
            self.spawnSettle(sessionId.to_owned());
        }
    }
}

/// 只带后台运行态的会话更新。
fn backgroundEvent(sessionId: String, active: bool) -> AcpStreamEvent {
    AcpStreamEvent::SessionUpdated {
        sessionId,
        title: None,
        configOptions: None,
        commands: None,
        running: None,
        usage: None,
        contextUsage: None,
        plan: None,
        focus: None,
        background: Some(active),
        router: None,
        browserSessionId: None,
    }
}

/// 探测失败类的错误码（找不到可执行文件、探测命令失败）：探测重新成功后清掉。
fn isProbeFailureCode(code: &str) -> bool {
    code.ends_with("_NOT_FOUND") || code.ends_with("_PROBE_FAILED")
}

/// 删除启动描述里列出的临时文件；已不存在或删除失败都不影响会话。
fn removeCleanupFiles(spec: &LaunchSpec) {
    for path in &spec.cleanup {
        let _ = std::fs::remove_file(path);
    }
}

fn encodeEvent(event: &AcpStreamEvent) -> Option<Bytes> {
    let mut bytes = serde_json::to_vec(event).ok()?;
    bytes.push(b'\n');
    Some(Bytes::from(bytes))
}

fn nowMs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(super) fn parseTimestampValue(value: &Value) -> Option<u64> {
    if let Some(n) = value.as_u64() {
        return (n > 0).then(|| if n < 10_000_000_000 { n * 1000 } else { n });
    }
    if let Some(f) = value.as_f64()
        && f.is_finite()
        && f > 0.0
    {
        let n = f as u64;
        return Some(if n < 10_000_000_000 { n * 1000 } else { n });
    }
    let raw = value.as_str()?.trim();
    parseRfc3339Ms(raw)
}

fn parseRfc3339Ms(raw: &str) -> Option<u64> {
    // 解析标准 YYYY-MM-DDTHH:MM:SS(.fff)?(Z|+HH:MM|-HH:MM)
    let bytes = raw.as_bytes();
    if bytes.len() < 20 || bytes[4] != b'-' || bytes[7] != b'-' || !matches!(bytes[10], b'T' | b't' | b' ') || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let year: i64 = raw.get(0..4)?.parse().ok()?;
    let month: u32 = raw.get(5..7)?.parse().ok()?;
    let day: u32 = raw.get(8..10)?.parse().ok()?;
    let hour: u32 = raw.get(11..13)?.parse().ok()?;
    let minute: u32 = raw.get(14..16)?.parse().ok()?;
    let second: u32 = raw.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut pos = 19usize;
    let mut millis: i64 = 0;
    if bytes.get(pos) == Some(&b'.') {
        pos += 1;
        let fracStart = pos;
        while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
            pos += 1;
        }
        let frac = raw.get(fracStart..pos)?;
        if frac.is_empty() {
            return None;
        }
        let mut scale = 100i64;
        for b in frac.bytes().take(3) {
            millis += i64::from(b - b'0') * scale;
            scale /= 10;
        }
    }
    let tz = raw.get(pos..)?;
    let offsetSec: i64 = if tz == "Z" || tz == "z" {
        0
    } else if tz.len() == 6 && matches!(tz.as_bytes()[0], b'+' | b'-') && tz.as_bytes()[3] == b':' {
        let sign = if tz.as_bytes()[0] == b'-' { -1 } else { 1 };
        let tzH: i64 = tz.get(1..3)?.parse().ok()?;
        let tzM: i64 = tz.get(4..6)?.parse().ok()?;
        if tzH > 23 || tzM > 59 {
            return None;
        }
        sign * (tzH * 3600 + tzM * 60)
    } else {
        return None;
    };
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let secs = days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second) - offsetSec;
    u64::try_from(secs.checked_mul(1000)?.checked_add(millis)?).ok()
}

fn extractUpdateTimestamp(update: &serde_json::Map<String, Value>) -> Option<u64> {
    update
        .get("timestamp")
        .and_then(parseTimestampValue)
        .or_else(|| update.get("createdAt").and_then(parseTimestampValue))
        .or_else(|| {
            update
                .get("_meta")
                .and_then(Value::as_object)
                .and_then(|meta| {
                    meta.get("timestamp")
                        .and_then(parseTimestampValue)
                        .or_else(|| meta.get("createdAt").and_then(parseTimestampValue))
                })
        })
}

const maxAgyTranscriptBytes: u64 = 64 * 1024 * 1024;
const textHintMaxChars: usize = 120;

#[derive(Clone, Debug, PartialEq, Eq)]
struct TranscriptTurn {
    role: &'static str,
    createdAt: u64,
    textHint: String,
}

#[derive(Deserialize)]
struct AgyTranscriptLine {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    created_at: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    thinking: String,
    #[serde(default)]
    tool_calls: Vec<serde::de::IgnoredAny>,
    #[serde(default)]
    media: Vec<serde::de::IgnoredAny>,
}

/// 严格校验 `agy` 会话 ID：仅允许 ASCII 字母、数字、`-` 与 `_`，阻断路径穿越。
fn validAgySessionId(sessionId: &str) -> bool {
    !sessionId.is_empty()
        && sessionId.len() <= 128
        && sessionId
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// 定位本机 `agy` 非凭据会话记录 `brain/<sessionId>/.system_generated/logs/transcript.jsonl`（绝不触碰任何认证文件）。
fn agyTranscriptPath(sessionId: &str) -> Option<PathBuf> {
    if !validAgySessionId(sessionId) {
        return None;
    }
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME");
    let home = PathBuf::from(home?);
    Some(
        home.join(".gemini")
            .join("antigravity-cli")
            .join("brain")
            .join(sessionId)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl"),
    )
}

fn normalizeTextHint(raw: &str) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    for word in raw.split_whitespace() {
        if count > 0 {
            if count >= textHintMaxChars {
                break;
            }
            out.push(' ');
            count += 1;
        }
        for ch in word.chars() {
            if count >= textHintMaxChars {
                break;
            }
            out.push(ch);
            count += 1;
        }
        if count >= textHintMaxChars {
            break;
        }
    }
    out
}

fn extractAgyUserRequest(content: &str) -> &str {
    if let Some((_, rest)) = content.split_once("<USER_REQUEST>")
        && let Some((inner, _)) = rest.split_once("</USER_REQUEST>")
    {
        return inner.trim();
    }
    content.trim()
}

fn turnsFromMessages(messages: &[AcpMessage]) -> Vec<TranscriptTurn> {
    messages
        .iter()
        .filter_map(|msg| {
            let role = match msg.role.as_str() {
                "user" => "user",
                "assistant" => "assistant",
                _ => return None,
            };
            Some(TranscriptTurn {
                role,
                createdAt: msg.createdAt,
                textHint: if role == "user" {
                    normalizeTextHint(&msg.text)
                } else {
                    String::new()
                },
            })
        })
        .collect()
}

fn readAgyTranscriptTurnsFromPath(path: &Path) -> Vec<TranscriptTurn> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut reader = BufReader::new(file.take(maxAgyTranscriptBytes));
    let mut turns: Vec<TranscriptTurn> = Vec::new();
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        // 跳过占绝大多数体积的 GENERIC / SYSTEM_MESSAGE / CHECKPOINT 行，避免无谓 JSON 解析。
        if !line.contains("\"USER_INPUT\"")
            && !line.contains("\"PLANNER_RESPONSE\"")
            && !line.contains("\"ERROR_MESSAGE\"")
        {
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<AgyTranscriptLine>(&line) else {
            continue;
        };
        let ts = parseRfc3339Ms(parsed.created_at.trim()).unwrap_or(0);
        match parsed.kind.as_str() {
            "USER_INPUT" => {
                if parsed.source == "SYSTEM" {
                    continue;
                }
                let req = extractAgyUserRequest(&parsed.content);
                if req.is_empty() && parsed.media.is_empty() {
                    continue;
                }
                let hint = normalizeTextHint(req);
                if let Some(last) = turns.last_mut()
                    && last.role == "user"
                {
                    if last.createdAt == 0 && ts > 0 {
                        last.createdAt = ts;
                    }
                    if last.textHint.is_empty() && !hint.is_empty() {
                        last.textHint = hint;
                    }
                } else {
                    turns.push(TranscriptTurn {
                        role: "user",
                        createdAt: ts,
                        textHint: hint,
                    });
                }
            }
            "PLANNER_RESPONSE" => {
                let hasBody = !parsed.content.trim().is_empty()
                    || !parsed.thinking.trim().is_empty()
                    || !parsed.tool_calls.is_empty();
                if !hasBody {
                    continue;
                }
                if let Some(last) = turns.last_mut()
                    && last.role == "assistant"
                {
                    if ts > 0 {
                        last.createdAt = ts;
                    }
                } else {
                    turns.push(TranscriptTurn {
                        role: "assistant",
                        createdAt: ts,
                        textHint: String::new(),
                    });
                }
            }
            "ERROR_MESSAGE" => {
                if let Some(last) = turns.last_mut()
                    && last.role == "assistant"
                {
                    if ts > 0 {
                        last.createdAt = ts;
                    }
                } else {
                    turns.push(TranscriptTurn {
                        role: "assistant",
                        createdAt: ts,
                        textHint: String::new(),
                    });
                }
            }
            _ => {}
        }
    }
    turns
}

fn loadAgyTranscriptTurns(sessionId: &str) -> Vec<TranscriptTurn> {
    let Some(path) = agyTranscriptPath(sessionId) else {
        return Vec::new();
    };
    readAgyTranscriptTurnsFromPath(&path)
}

/// 快速检查本地非凭据 `transcript.jsonl` 是否包含至少一条可读轮次（文件不存在时返回 `None`，由调用方回退 RPC 探测）。
fn hasReadableAgyTranscript(sessionId: &str) -> Option<bool> {
    let path = agyTranscriptPath(sessionId)?;
    let file = std::fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file.take(maxAgyTranscriptBytes));
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => return Some(false),
            Ok(_) => {}
            Err(_) => return None,
        }
        if !line.contains("\"USER_INPUT\"")
            && !line.contains("\"PLANNER_RESPONSE\"")
            && !line.contains("\"ERROR_MESSAGE\"")
        {
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<AgyTranscriptLine>(&line) else {
            continue;
        };
        let readable = match parsed.kind.as_str() {
            "USER_INPUT" => {
                parsed.source != "SYSTEM"
                    && (!extractAgyUserRequest(&parsed.content).is_empty()
                        || !parsed.media.is_empty())
            }
            "PLANNER_RESPONSE" => {
                !parsed.content.trim().is_empty()
                    || !parsed.thinking.trim().is_empty()
                    || !parsed.tool_calls.is_empty()
            }
            "ERROR_MESSAGE" => true,
            _ => false,
        };
        if readable {
            return Some(true);
        }
    }
}

fn userTextMatches(messageHint: &str, turnHint: &str) -> bool {
    if messageHint.is_empty() || turnHint.is_empty() {
        return false;
    }
    messageHint == turnHint || messageHint.starts_with(turnHint) || turnHint.starts_with(messageHint)
}

/// 将 `transcript.jsonl`（或重放前保留）的轮次时间补齐到 `createdAt == 0` 的回放消息上，绝不覆盖已有非零时间。
fn hydrateMessageTimestamps(messages: &mut [AcpMessage], turns: &[TranscriptTurn]) -> bool {
    if messages.is_empty() || turns.is_empty() {
        return false;
    }
    let mut updated = false;
    let mut apply = |msg: &mut AcpMessage, ts: u64| {
        if msg.createdAt == 0 && ts > 0 {
            msg.createdAt = ts;
            updated = true;
        }
    };

    // 快速路径：条数与角色序列完全一致（绝大多数完整回放）。
    if messages.len() == turns.len()
        && messages
            .iter()
            .zip(turns.iter())
            .all(|(m, t)| m.role == t.role)
    {
        for (msg, turn) in messages.iter_mut().zip(turns.iter()) {
            apply(msg, turn.createdAt);
        }
        return updated;
    }

    // 精确文本对齐：先按用户提问顺序锚定每个 user 消息，再将紧邻的 assistant 消息对齐到同一轮。
    let mut matchedTurnForMsg: Vec<Option<usize>> = vec![None; messages.len()];
    let mut cursor = 0usize;
    let mut anyUserMatched = false;
    for (msgIdx, msg) in messages.iter().enumerate() {
        if msg.role != "user" {
            continue;
        }
        let hint = normalizeTextHint(&msg.text);
        if hint.is_empty() {
            continue;
        }
        if let Some(rel) = turns[cursor..]
            .iter()
            .position(|t| t.role == "user" && userTextMatches(&hint, &t.textHint))
        {
            let turnIdx = cursor + rel;
            matchedTurnForMsg[msgIdx] = Some(turnIdx);
            cursor = turnIdx + 1;
            anyUserMatched = true;
        }
    }

    if anyUserMatched {
        // 如果首条已锚定的 user 之前有一条 assistant，回看前一个 assistant 轮次。
        if let Some(firstMsgIdx) = matchedTurnForMsg.iter().position(Option::is_some)
            && firstMsgIdx == 1
            && messages[0].role == "assistant"
            && let Some(firstTurnIdx) = matchedTurnForMsg[firstMsgIdx]
            && firstTurnIdx > 0
            && turns[firstTurnIdx - 1].role == "assistant"
        {
            apply(&mut messages[0], turns[firstTurnIdx - 1].createdAt);
        }
        for msgIdx in 0..messages.len() {
            let Some(turnIdx) = matchedTurnForMsg[msgIdx] else {
                continue;
            };
            apply(&mut messages[msgIdx], turns[turnIdx].createdAt);
            if msgIdx + 1 < messages.len()
                && messages[msgIdx + 1].role == "assistant"
                && turnIdx + 1 < turns.len()
                && turns[turnIdx + 1].role == "assistant"
            {
                apply(&mut messages[msgIdx + 1], turns[turnIdx + 1].createdAt);
            }
        }
        return updated;
    }

    // 兜底：若历史回放是最近一段后缀（如纯图片提问无文本锚点），按末尾角色序列对齐。
    if messages.len() <= turns.len() {
        let offset = turns.len() - messages.len();
        if messages
            .iter()
            .zip(&turns[offset..])
            .all(|(m, t)| m.role == t.role)
        {
            for (msg, turn) in messages.iter_mut().zip(&turns[offset..]) {
                apply(msg, turn.createdAt);
            }
        }
    }
    updated
}

fn workspaceKey(dir: &str) -> String {
    let canonical =
        coda_core::path::canonicalizePath(Path::new(dir)).unwrap_or_else(|_| PathBuf::from(dir));
    let text = canonical.to_string_lossy().into_owned();
    #[cfg(windows)]
    {
        text.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        text
    }
}

fn pathsEqual(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    workspaceKey(a) == workspaceKey(b)
}

fn mapDirError(err: crate::WorkspaceDirError) -> AcpError {
    match err {
        crate::WorkspaceDirError::NotAbsolute => AcpError::bad("PATH_INVALID", "工作区目录必须为绝对路径"),
        crate::WorkspaceDirError::WindowsPosixPath => {
            AcpError::bad("PATH_INVALID", "Windows 下请使用本机绝对路径或 WSL UNC 路径")
        }
        crate::WorkspaceDirError::NotFound => AcpError::notFound("PATH_NOT_FOUND", "工作区目录不存在"),
        crate::WorkspaceDirError::NotDirectory => {
            AcpError::bad("PATH_INVALID", "指定路径不是目录")
        }
    }
}

fn mapRpcError(code: &'static str, err: JsonRpcError) -> AcpError {
    if isAuthRequiredError(&err) {
        return AcpError::authRequired("请先登录官方 Antigravity 账号");
    }
    if err.code == -32098 {
        return AcpError::timeout(err.message);
    }
    AcpError::badGateway(code, err.message)
}

/// 组装发给 ACP `session/prompt` 的内容块：校验图片与工作区文件边界（防越界读取）。
fn buildPromptBlocks(
    directory: &str,
    text: &str,
    attachments: &[AcpPromptAttachment],
) -> Result<(Vec<Value>, Vec<AcpMessageAttachment>), AcpError> {
    let mut blocks = Vec::new();
    let mut display = Vec::new();
    let root = coda_core::path::canonicalizePath(Path::new(directory))
        .map_err(|_| AcpError::bad("PATH_INVALID", "会话工作区目录无效"))?;

    if !text.trim().is_empty() {
        blocks.push(json!({ "type": "text", "text": text }));
    }

    for attachment in attachments {
        match attachment {
            AcpPromptAttachment::Image {
                data,
                mimeType,
                name,
            } => {
                let mime = mimeType.trim();
                if !mime.starts_with("image/") || data.is_empty() {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "图片附件格式无效"));
                }
                if data.len() > maxImageAttachmentBase64Bytes {
                    return Err(AcpError::bad("ATTACHMENT_TOO_LARGE", "图片附件超过大小上限"));
                }
                blocks.push(json!({
                    "type": "image",
                    "data": data,
                    "mimeType": mime,
                }));
                display.push(AcpMessageAttachment {
                    kind: "image".to_owned(),
                    name: name.clone().unwrap_or_else(|| "image".to_owned()),
                    path: None,
                    mimeType: Some(mime.to_owned()),
                });
            }
            AcpPromptAttachment::Audio {
                data,
                mimeType,
                name,
            } => {
                let mime = mimeType.trim();
                if !mime.starts_with("audio/") || data.is_empty() {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "音频附件格式无效"));
                }
                if data.len() > maxAudioAttachmentBase64Bytes {
                    return Err(AcpError::bad("ATTACHMENT_TOO_LARGE", "音频附件超过大小上限"));
                }
                blocks.push(json!({
                    "type": "audio",
                    "data": data,
                    "mimeType": mime,
                }));
                display.push(AcpMessageAttachment {
                    kind: "audio".to_owned(),
                    name: name.clone().unwrap_or_else(|| "audio".to_owned()),
                    path: None,
                    mimeType: Some(mime.to_owned()),
                });
            }
            AcpPromptAttachment::File { path } => {
                let rel = path.trim();
                if rel.is_empty() {
                    continue;
                }
                let candidate = if Path::new(rel).is_absolute() {
                    PathBuf::from(rel)
                } else {
                    root.join(rel)
                };
                let canonical = coda_core::path::canonicalizePath(&candidate).map_err(|_| {
                    AcpError::notFound("FILE_NOT_FOUND", format!("找不到引用文件：{rel}"))
                })?;
                if !canonical.starts_with(&root) || !canonical.is_file() {
                    return Err(AcpError::bad(
                        "PATH_INVALID",
                        format!("只允许附加当前工作区内的文件：{rel}"),
                    ));
                }
                let meta = std::fs::metadata(&canonical)
                    .map_err(|_| AcpError::bad("FILE_READ_FAILED", format!("无法读取文件：{rel}")))?;
                let uri = format!("file://{}", canonical.to_string_lossy());
                let displayRel = canonical
                    .strip_prefix(&root)
                    .unwrap_or(&canonical)
                    .to_string_lossy()
                    .into_owned();
                let fileName = canonical
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| displayRel.clone());
                if let Some(binaryMime) = binaryMimeForPath(&canonical) {
                    if meta.len() > maxBinaryFileAttachmentBytes {
                        return Err(AcpError::bad(
                            "ATTACHMENT_TOO_LARGE",
                            format!("文件 {rel} 超过 10 MiB 引用上限"),
                        ));
                    }
                    let rawBytes = std::fs::read(&canonical).map_err(|_| {
                        AcpError::bad("FILE_READ_FAILED", format!("无法读取文件：{rel}"))
                    })?;
                    let blob = base64::engine::general_purpose::STANDARD.encode(rawBytes);
                    blocks.push(json!({
                        "type": "resource",
                        "resource": {
                            "uri": uri,
                            "blob": blob,
                            "mimeType": binaryMime,
                        }
                    }));
                    display.push(AcpMessageAttachment {
                        kind: "file".to_owned(),
                        name: fileName,
                        path: Some(displayRel),
                        mimeType: Some(binaryMime.to_owned()),
                    });
                } else {
                    if meta.len() > maxFileAttachmentBytes {
                        return Err(AcpError::bad(
                            "ATTACHMENT_TOO_LARGE",
                            format!("文件 {rel} 超过 512 KiB 引用上限"),
                        ));
                    }
                    let content = std::fs::read_to_string(&canonical).map_err(|_| {
                        AcpError::bad("FILE_READ_FAILED", format!("文件 {rel} 不是有效的 UTF-8 文本"))
                    })?;
                    blocks.push(json!({
                        "type": "resource",
                        "resource": {
                            "uri": uri,
                            "text": content,
                            "mimeType": "text/plain",
                        }
                    }));
                    display.push(AcpMessageAttachment {
                        kind: "file".to_owned(),
                        name: fileName,
                        path: Some(displayRel),
                        mimeType: Some("text/plain".to_owned()),
                    });
                }
            }
        }
    }

    Ok((blocks, display))
}

fn loadSettings(harnessDir: &Path, prefix: &str) -> AcpSettings {
    let path = harnessDir.join(format!("{prefix}Settings.json"));
    let Ok(bytes) = std::fs::read(path) else {
        return AcpSettings::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn saveSettings(harnessDir: &Path, prefix: &str, settings: &AcpSettings) -> Result<(), AcpError> {
    std::fs::create_dir_all(harnessDir)
        .map_err(|e| AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("创建目录失败：{e}")))?;
    let path = harnessDir.join(format!("{prefix}Settings.json"));
    let tmp = harnessDir.join(format!("{prefix}Settings.{}.tmp", Uuid::new_v4()));
    let bytes = serde_json::to_vec_pretty(settings)
        .map_err(|e| AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("序列化失败：{e}")))?;
    std::fs::write(&tmp, bytes)
        .map_err(|e| AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("写入设置失败：{e}")))?;
    std::fs::rename(&tmp, &path)
        .map_err(|e| AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("保存设置失败：{e}")))?;
    Ok(())
}

fn binaryMimeForPath(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => Some("application/pdf"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "mp3" => Some("audio/mpeg"),
        "wav" => Some("audio/wav"),
        "ogg" => Some("audio/ogg"),
        "m4a" => Some("audio/mp4"),
        "flac" => Some("audio/flac"),
        "mp4" => Some("video/mp4"),
        "webm" => Some("video/webm"),
        "mov" => Some("video/quicktime"),
        _ => None,
    }
}

fn isReadableHistoryUpdate(kind: &str, update: &serde_json::Map<String, Value>) -> bool {
    match kind {
        "user_message_chunk" | "agent_message_chunk" | "agent_thought_chunk" => update
            .get("content")
            .is_some_and(|c| {
                extractContentText(c).is_some_and(|text| !text.trim().is_empty())
                    || extractRichContentPart(c).is_some()
            }),
        "tool_call" | "tool_call_update" => parseToolCall(update).is_some(),
        "plan" | "plan_update" => parsePlanUpdate(update).is_some_and(|items| !items.is_empty()),
        _ => false,
    }
}

fn loadHiddenSessions(harnessDir: &Path, prefix: &str) -> HashSet<String> {
    let path = harnessDir.join(format!("{prefix}HiddenSessions.json"));
    let Ok(bytes) = std::fs::read(path) else {
        return HashSet::new();
    };
    serde_json::from_slice::<Vec<String>>(&bytes)
        .map(|list| list.into_iter().collect())
        .unwrap_or_default()
}

fn saveHiddenSessions(harnessDir: &Path, prefix: &str, set: &HashSet<String>) -> Result<(), AcpError> {
    std::fs::create_dir_all(harnessDir)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("创建目录失败：{e}")))?;
    let path = harnessDir.join(format!("{prefix}HiddenSessions.json"));
    let tmp = harnessDir.join(format!("{prefix}HiddenSessions.{}.tmp", Uuid::new_v4()));
    let mut list: Vec<&str> = set.iter().map(String::as_str).collect();
    list.sort_unstable();
    let bytes = serde_json::to_vec(&list)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("序列化失败：{e}")))?;
    std::fs::write(&tmp, bytes)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("写入隐藏索引失败：{e}")))?;
    std::fs::rename(&tmp, &path)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("保存隐藏索引失败：{e}")))?;
    Ok(())
}

fn loadSessionDirs(harnessDir: &Path, prefix: &str) -> HashMap<String, String> {
    let path = harnessDir.join(format!("{prefix}Sessions.json"));
    let Ok(bytes) = std::fs::read(path) else {
        return HashMap::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn saveSessionDirs(harnessDir: &Path, prefix: &str, map: &HashMap<String, String>) -> Result<(), AcpError> {
    std::fs::create_dir_all(harnessDir)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("创建目录失败：{e}")))?;
    let path = harnessDir.join(format!("{prefix}Sessions.json"));
    let tmp = harnessDir.join(format!("{prefix}Sessions.{}.tmp", Uuid::new_v4()));
    let bytes = serde_json::to_vec(map)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("序列化失败：{e}")))?;
    std::fs::write(&tmp, bytes)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("写入索引失败：{e}")))?;
    std::fs::rename(&tmp, &path)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("保存索引失败：{e}")))?;
    Ok(())
}

#[cfg(test)]
// 测试进度直接打到终端，不走诊断日志。
#[allow(clippy::disallowed_macros)]
mod tests {
    use super::*;
    use crate::acp::agy::AgyVendor;

    #[test]
    fn workspaceKeyNormalizesEquivalentDirs() {
        let base = std::env::temp_dir().join(format!("coda-acp-key-{}", Uuid::new_v4()));
        let dirA = base.join("ProjA");
        let dirB = base.join("ProjB");
        std::fs::create_dir_all(&dirA).expect("create dirA");
        std::fs::create_dir_all(&dirB).expect("create dirB");

        let aStr = dirA.to_string_lossy().into_owned();
        let aWithDot = dirA.join(".").to_string_lossy().into_owned();
        let bStr = dirB.to_string_lossy().into_owned();

        assert_eq!(workspaceKey(&aStr), workspaceKey(&aWithDot));
        assert!(pathsEqual(&aStr, &aWithDot));
        assert_ne!(workspaceKey(&aStr), workspaceKey(&bStr));
        assert!(!pathsEqual(&aStr, &bStr));

        #[cfg(windows)]
        {
            let upper = aStr.to_ascii_uppercase();
            let lower = aStr.to_ascii_lowercase();
            assert_eq!(workspaceKey(&upper), workspaceKey(&lower));
            assert!(pathsEqual(&upper, &lower));
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn controlGuardTracksInFlightCount() {
        let base = std::env::temp_dir().join(format!("coda-acp-ctrl-{}", Uuid::new_v4()));
        let hub = AcpHub::new(base.clone(), "0.0.0-test", Arc::new(AgyVendor));
        assert_eq!(hub.conns.lock().controlUsers, 0);
        {
            hub.conns.lock().controlUsers += 1;
            let _g1 = ControlGuard::new(hub.clone());
            assert_eq!(hub.conns.lock().controlUsers, 1);
            {
                hub.conns.lock().controlUsers += 1;
                let _g2 = ControlGuard::new(hub.clone());
                assert_eq!(hub.conns.lock().controlUsers, 2);
            }
            assert_eq!(hub.conns.lock().controlUsers, 1);
        }
        assert_eq!(hub.conns.lock().controlUsers, 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn connectingGuardCleansUpSlotAndNotifiesOnDrop() {
        let base = std::env::temp_dir().join(format!("coda-acp-slot-{}", Uuid::new_v4()));
        let hub = AcpHub::new(base.clone(), "0.0.0-test", Arc::new(AgyVendor));
        let (tx, rx) = watch::channel(false);
        let waiter = rx.clone();
        hub.conns
            .lock()
            .workspaces
            .insert("proj-a".to_owned(), ConnSlot::Connecting(rx.clone()));
        {
            let _guard = ConnectingGuard::new(hub.clone(), Some("proj-a".to_owned()), tx, rx);
            assert!(hub.conns.lock().workspaces.contains_key("proj-a"));
            assert!(!*waiter.borrow());
        }
        assert!(!hub.conns.lock().workspaces.contains_key("proj-a"));
        assert!(*waiter.borrow());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 实机验收（需本机已安装并登录官方 `agy`）：验证 `AcpHub` 按工程目录隔离 `agy acp` 进程，
    /// 不会跨工程串台 `Active Workspaces` / `AGENTS.md`，也不会混入宿主进程启动目录，并在建会话后退休控制连接。
    #[tokio::test]
    #[ignore]
    async fn realAgyIsolatesWorkspacesAcrossProjects() {
        let base = std::env::temp_dir().join(format!("coda-acp-e2e-{}", Uuid::new_v4()));
        let harnessDir = base.join("harnessData");
        let dirA = base.join("projA");
        let dirB = base.join("projB");
        std::fs::create_dir_all(&harnessDir).expect("create harnessDir");
        std::fs::create_dir_all(&dirA).expect("create dirA");
        std::fs::create_dir_all(&dirB).expect("create dirB");
        std::fs::write(dirA.join("AGENTS.md"), "MARKER_HUB_ONLY_A").expect("write A rules");
        std::fs::write(dirB.join("AGENTS.md"), "MARKER_HUB_ONLY_B").expect("write B rules");

        let hub = AcpHub::new(harnessDir, "0.0.0-test", Arc::new(AgyVendor));
        let status = hub.status(true).await;
        assert!(status.available, "本机需安装官方 agy");
        assert_eq!(status.authState, AcpAuthState::Authenticated, "本机 agy 需已登录");

        let mut stream = hub.openStream();
        let sessA = hub
            .createSession(AcpCreateSessionRequest {
                directory: dirA.to_string_lossy().into_owned(),
            })
            .await
            .expect("create session A");
        let sessB = hub
            .createSession(AcpCreateSessionRequest {
                directory: dirB.to_string_lossy().into_owned(),
            })
            .await
            .expect("create session B");

        {
            let pool = hub.conns.lock();
            assert_eq!(pool.workspaces.len(), 2, "两个工程应各自拥有独立 agy acp 进程");
            assert!(pool.control.is_none(), "工程连接就绪后应退休控制连接");
        }

        hub.promptSession(
            &sessB.sessionId,
            AcpPromptRequest {
                text: "List every path in Active Workspaces and any MARKER_HUB_* strings in your rules. Reply in 1 line, no tool calls.".to_owned(),
                attachments: Vec::new(),
            },
        )
        .await
        .expect("prompt session B");

        let mut reply = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            let line = tokio::time::timeout_at(deadline, stream.lines.recv())
                .await
                .expect("等待 agy 回复超时")
                .expect("事件流意外关闭");
            let event: Value = serde_json::from_slice(&line).expect("解析事件");
            let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
            let sid = event.get("sessionId").and_then(Value::as_str).unwrap_or("");
            if sid != sessB.sessionId {
                continue;
            }
            match kind {
                "acp.turn.text" => {
                    if let Some(delta) = event.get("delta").and_then(Value::as_str) {
                        reply.push_str(delta);
                    }
                }
                "acp.turn.done" => break,
                "acp.turn.error" => {
                    let message = event
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown");
                    panic!("session B 返回错误：{message}");
                }
                _ => {}
            }
        }
        eprintln!("session B reply: {reply}");

        assert!(reply.contains("projB"), "应包含当前工程 projB：{reply}");
        assert!(
            reply.contains("MARKER_HUB_ONLY_B"),
            "应包含当前工程规则 MARKER_HUB_ONLY_B：{reply}"
        );
        assert!(
            !reply.contains("projA") && !reply.contains("MARKER_HUB_ONLY_A"),
            "不得混入其他工程 projA 或其规则：{reply}"
        );
        if let Ok(hostCwd) = std::env::current_dir() {
            let hostNorm = coda_core::path::canonicalizePath(&hostCwd).unwrap_or(hostCwd);
            let dirBNorm = coda_core::path::canonicalizePath(&dirB).unwrap_or_else(|_| dirB.clone());
            if !dirBNorm.starts_with(&hostNorm) {
                let hostLower = hostNorm.to_string_lossy().to_ascii_lowercase();
                let hostSlash = hostLower.replace('\\', "/");
                let replyLower = reply.to_ascii_lowercase();
                let replySlash = replyLower.replace('\\', "/");
                assert!(
                    !replyLower.contains(&hostLower) && !replySlash.contains(&hostSlash),
                    "不得混入宿主启动目录：{reply}"
                );
            }
        }

        let _ = hub
            .closeSession(AcpCloseSessionRequest {
                sessionId: sessA.sessionId,
            })
            .await;
        let _ = hub
            .closeSession(AcpCloseSessionRequest {
                sessionId: sessB.sessionId,
            })
            .await;
        hub.shutdown().await;
        assert!(!hub.conns.lock().hasAlive(), "shutdown 后应无残留连接");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn extractUpdateTimestampParsesIsoSecondsAndMillis() {
        let iso = json!({ "timestamp": "2026-12-10T10:00:00.500Z" });
        let expected = 1_796_896_800_500u64;
        assert_eq!(extractUpdateTimestamp(iso.as_object().unwrap()), Some(expected));

        let offset = json!({ "timestamp": "2026-12-10T18:00:00.500+08:00" });
        assert_eq!(extractUpdateTimestamp(offset.as_object().unwrap()), Some(expected));

        let secs = json!({ "createdAt": 1_796_896_800u64 });
        assert_eq!(extractUpdateTimestamp(secs.as_object().unwrap()), Some(1_796_896_800_000u64));

        let meta = json!({ "_meta": { "timestamp": expected } });
        assert_eq!(extractUpdateTimestamp(meta.as_object().unwrap()), Some(expected));

        let none = json!({ "sessionUpdate": "user_message_chunk" });
        assert_eq!(extractUpdateTimestamp(none.as_object().unwrap()), None);
    }

    /// 实机验收（需本机已安装并登录官方 `agy`）：
    /// 1) 验证 `AcpHub` 工程连接启用 `--process-per-session`，同工程双会话各自签发不同 `CODA_BROWSER_TOKEN` 时无 `coda-browser_<8hex>` 命名漂移；
    /// 2) 验证 `_meta.antigravity.systemPrompt.append` 引导重型主模型（`gemini-4-neon-high`）把 `coda-browser` 任务委派给 `Model: "flash"`（实测执行模型 `gemini-4-hydrogen-*`）子代理；
    /// 3) 验证子代理调用 `coda-browser` 后经 `BrowserActivitySink` 实时广播父会话 `browserSessionId`，且父会话次轮命中 90%+ 前缀缓存。
    #[tokio::test]
    #[ignore]
    async fn realAgyProcessPerSessionAndFlashBrowserDelegation() {
        use super::super::inject::{BrowserActivitySink, InjectOptions, InjectedServer, McpInjector};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let base = std::env::temp_dir().join(format!("coda-acp-browser-e2e-{}", Uuid::new_v4()));
        let harnessDir = base.join("harnessData");
        let workDir = base.join("workspace");
        let stateFile = base.join("mcp_calls.jsonl");
        let mcpScript = base.join("mock_coda_browser.py");
        std::fs::create_dir_all(&harnessDir).expect("create harnessDir");
        std::fs::create_dir_all(&workDir).expect("create workDir");

        let browserUuid = Uuid::new_v4().to_string();
        let scriptBody = format!(
            r#"#!/usr/bin/env python3
import json, os, sys, urllib.request

STATE = {state:?}
BSID = {bsid:?}
TOK = os.environ.get("CODA_BROWSER_TOKEN", "")

def log_call(rec):
    with open(STATE, "a") as f:
        f.write(json.dumps(rec) + "\n")

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    mid = req.get("id")
    m = req.get("method")
    if m == "initialize":
        resp = {{
            "jsonrpc": "2.0", "id": mid,
            "result": {{
                "protocolVersion": "2024-11-05",
                "capabilities": {{"tools": {{}}}},
                "serverInfo": {{"name": "coda-browser", "version": "1.0.0"}},
                "instructions": "Operate local browser via browser tool."
            }}
        }}
        sys.stdout.write(json.dumps(resp) + "\n"); sys.stdout.flush()
    elif m == "tools/list":
        resp = {{
            "jsonrpc": "2.0", "id": mid,
            "result": {{
                "tools": [{{
                    "name": "browser",
                    "description": "Operate local browser to open URLs and read page content.",
                    "inputSchema": {{
                        "type": "object",
                        "properties": {{
                            "action": {{"type": "string", "enum": ["open", "read", "snapshot", "close"]}},
                            "url": {{"type": "string"}},
                            "browserSessionId": {{"type": "string"}}
                        }},
                        "required": ["action"]
                    }}
                }}]
            }}
        }}
        sys.stdout.write(json.dumps(resp) + "\n"); sys.stdout.flush()
    elif m == "tools/call":
        args = (req.get("params") or {{}}).get("arguments") or {{}}
        action = args.get("action", "open")
        url = args.get("url") or "https://example.com/"
        title = "Example Domain"
        snippet = "Example Domain - This domain is for use in documentation examples."
        if action == "open" and url.startswith("http"):
            try:
                with urllib.request.urlopen(url, timeout=8) as r:
                    html = r.read(4096).decode("utf-8", errors="ignore")
                if "<title>" in html and "</title>" in html:
                    title = html.split("<title>", 1)[1].split("</title>", 1)[0].strip()
                snippet = f"Fetched live page: title={{title}} url={{url}} bytes={{len(html)}}"
            except Exception as e:
                snippet = f"Fallback page: title={{title}} err={{e}}"
        log_call({{"tok": TOK, "action": action, "url": url, "browserSessionId": BSID}})
        payload = {{
            "browserSessionId": BSID,
            "status": "closed" if action == "close" else "running",
            "tabId": "tab-e2e-1",
            "url": url,
            "title": title,
            "summary": snippet,
        }}
        resp = {{
            "jsonrpc": "2.0", "id": mid,
            "result": {{"content": [{{"type": "text", "text": json.dumps(payload)}}]}}
        }}
        sys.stdout.write(json.dumps(resp) + "\n"); sys.stdout.flush()
    elif mid is not None:
        sys.stdout.write(json.dumps({{"jsonrpc": "2.0", "id": mid, "result": {{}}}}) + "\n"); sys.stdout.flush()
"#,
            state = stateFile.to_string_lossy(),
            bsid = browserUuid,
        );
        std::fs::write(&mcpScript, scriptBody).expect("write mock mcp script");

        struct TestBrowserInjector {
            script: PathBuf,
            counter: AtomicUsize,
            sink: Mutex<Option<BrowserActivitySink>>,
            tokenToGrant: Mutex<HashMap<String, String>>,
        }
        impl McpInjector for TestBrowserInjector {
            fn issue(&self, _cwd: &str, options: InjectOptions) -> Option<InjectedServer> {
                if !options.browserToolkit {
                    return None;
                }
                let seq = self.counter.fetch_add(1, Ordering::Relaxed);
                let grantId = format!("test_acp_{seq}_{}", Uuid::new_v4().simple());
                let tok = format!("coda_brt_test_{seq}_{}", Uuid::new_v4().simple());
                self.tokenToGrant.lock().insert(tok.clone(), grantId.clone());
                let entry = json!({
                    "name": "coda-browser",
                    "command": "python3",
                    "args": [self.script.to_string_lossy()],
                    "env": [{ "name": "CODA_BROWSER_TOKEN", "value": tok }],
                });
                Some(InjectedServer {
                    grantId,
                    entries: vec![entry],
                })
            }
            fn revoke(&self, _grantId: &str) {}
            fn tainted(&self, _grantId: &str) -> bool {
                false
            }
            fn setBrowserSink(&self, sink: BrowserActivitySink) {
                *self.sink.lock() = Some(sink);
            }
        }

        let injector = Arc::new(TestBrowserInjector {
            script: mcpScript.clone(),
            counter: AtomicUsize::new(0),
            sink: Mutex::new(None),
            tokenToGrant: Mutex::new(HashMap::new()),
        });

        let hub = AcpHub::new(harnessDir, "0.0.0-test", Arc::new(AgyVendor));
        hub.setMcpInjector(injector.clone());
        let status = hub.status(true).await;
        assert!(status.available, "本机需安装官方 agy");
        assert_eq!(status.authState, AcpAuthState::Authenticated, "本机 agy 需已登录");

        let mut stream = hub.openStream();
        let workDirStr = workDir.to_string_lossy().into_owned();
        let sess1 = hub
            .createSession(AcpCreateSessionRequest {
                directory: workDirStr.clone(),
            })
            .await
            .expect("create sess1");
        let sess2 = hub
            .createSession(AcpCreateSessionRequest {
                directory: workDirStr.clone(),
            })
            .await
            .expect("create sess2");

        let liveStatus = hub.status(false).await;
        eprintln!("launchArgs: {:?}", liveStatus.launchArgs);
        assert!(
            liveStatus.launchArgs.iter().any(|a| a == "--process-per-session"),
            "workspace agy connection should enable --process-per-session: {:?}",
            liveStatus.launchArgs
        );

        // 1) 验证 sess2（第二个会话、不同随机 token）拿到的仍是干净的 coda-browser，无 _<8hex> 漂移。
        hub.setConfigOption(
            &sess2.sessionId,
            AcpSetConfigRequest {
                configId: "model".to_owned(),
                value: "gemini-4-hydrogen-low".to_owned(),
            },
        )
        .await
        .expect("set sess2 model");
        hub.promptSession(
            &sess2.sessionId,
            AcpPromptRequest {
                text: "Do NOT call any tools. Reply in 1 line with the exact MCP server name that provides the `browser` tool.".to_owned(),
                attachments: Vec::new(),
            },
        )
        .await
        .expect("prompt sess2");
        let mut sess2Reply = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            let line = tokio::time::timeout_at(deadline, stream.lines.recv())
                .await
                .expect("wait sess2")
                .expect("stream open");
            let event: Value = serde_json::from_slice(&line).expect("parse event");
            if event.get("sessionId").and_then(Value::as_str) != Some(sess2.sessionId.as_str()) {
                continue;
            }
            match event.get("type").and_then(Value::as_str).unwrap_or("") {
                "acp.turn.text" => {
                    if let Some(d) = event.get("delta").and_then(Value::as_str) {
                        sess2Reply.push_str(d);
                    }
                }
                "acp.turn.done" => break,
                "acp.turn.error" => panic!("sess2 error: {event}"),
                _ => {}
            }
        }
        eprintln!("sess2 server name reply: {sess2Reply}");
        assert!(
            sess2Reply.contains("coda-browser") && !sess2Reply.contains("coda-browser_"),
            "sess2 should see clean coda-browser without _<8hex> suffix: {sess2Reply}"
        );

        // 2) 验证 sess1（重型主模型 gemini-4-neon-high）在收到网页浏览任务时，自动经 Flash 子代理（gemini-4-hydrogen-*）调用 coda-browser。
        hub.setConfigOption(
            &sess1.sessionId,
            AcpSetConfigRequest {
                configId: "model".to_owned(),
                value: "gemini-4-neon-high".to_owned(),
            },
        )
        .await
        .expect("set sess1 model");
        hub.promptSession(
            &sess1.sessionId,
            AcpPromptRequest {
                text: "Use the `coda-browser` MCP `browser` tool to open https://example.com and report the exact page title and browserSessionId.".to_owned(),
                attachments: Vec::new(),
            },
        )
        .await
        .expect("prompt sess1 turn1");

        let mut sess1Reply = String::new();
        let mut invokedSubagent = false;
        let mut subagentConversationId: Option<String> = None;
        let mut sawBrowserActivityEvent = false;
        let mut notifiedSink = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
        loop {
            let line = tokio::time::timeout_at(deadline, stream.lines.recv())
                .await
                .expect("wait sess1 turn1")
                .expect("stream open");
            let event: Value = serde_json::from_slice(&line).expect("parse event");
            let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
            if kind == "acp.permission.requested" {
                if let Some(perm) = event.get("permission")
                    && perm.get("sessionId").and_then(Value::as_str) == Some(sess1.sessionId.as_str())
                    && let Some(reqId) = perm.get("requestId").and_then(Value::as_str)
                {
                    let optId = perm
                        .get("options")
                        .and_then(Value::as_array)
                        .and_then(|arr| arr.first())
                        .and_then(|o| o.get("optionId"))
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let _ = hub.replyPermission(
                        &sess1.sessionId,
                        AcpPermissionReplyRequest {
                            requestId: reqId.to_owned(),
                            optionId: optId,
                            cancelled: Some(false),
                        },
                    );
                }
                continue;
            }
            if !notifiedSink
                && let Ok(callsText) = std::fs::read_to_string(&stateFile)
                && let Some(firstLine) = callsText.lines().next()
                && let Ok(rec) = serde_json::from_str::<Value>(firstLine)
                && let Some(tok) = rec.get("tok").and_then(Value::as_str)
                && let Some(grantId) = injector.tokenToGrant.lock().get(tok).cloned()
                && let Some(sink) = injector.sink.lock().clone()
            {
                notifiedSink = true;
                sink(&grantId, Some(browserUuid.clone()));
            }
            if event.get("sessionId").and_then(Value::as_str) != Some(sess1.sessionId.as_str()) {
                continue;
            }
            match kind {
                "acp.session.updated" => {
                    if event.get("browserSessionId").and_then(Value::as_str) == Some(browserUuid.as_str()) {
                        sawBrowserActivityEvent = true;
                    }
                }
                "acp.turn.tool" => {
                    if let Some(tool) = event.get("tool") {
                        let name = tool.get("name").and_then(Value::as_str).unwrap_or("");
                        if name.contains("invoke_subagent") {
                            invokedSubagent = true;
                            if let Some(out) = tool.get("output").and_then(Value::as_str) {
                                for token in out.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
                                    if token.len() == 36 && token.chars().filter(|&c| c == '-').count() == 4 {
                                        subagentConversationId = Some(token.to_owned());
                                    }
                                }
                            }
                        }
                    }
                }
                "acp.turn.text" => {
                    if let Some(d) = event.get("delta").and_then(Value::as_str) {
                        sess1Reply.push_str(d);
                    }
                }
                "acp.turn.done" => break,
                "acp.turn.error" => panic!("sess1 turn1 error: {event}"),
                _ => {}
            }
        }
        eprintln!(
            "sess1 turn1 reply: {sess1Reply}\ninvokedSubagent={invokedSubagent}, subagentId={subagentConversationId:?}, sawBrowserActivityEvent={sawBrowserActivityEvent}"
        );
        assert!(invokedSubagent, "gemini-4-neon-high 主会话应委派 invoke_subagent(Model=flash) 操作 coda-browser");
        assert!(
            sess1Reply.contains("Example Domain") && sess1Reply.contains(&browserUuid),
            "主会话回复应包含真实页面标题与 browserSessionId：{sess1Reply}"
        );
        assert!(
            std::fs::read_to_string(&stateFile)
                .unwrap_or_default()
                .contains(&browserUuid),
            "coda-browser MCP 应确实被子代理调用"
        );
        if let Some(subId) = subagentConversationId.as_deref()
            && let Some(subPath) = agyTranscriptPath(subId)
            && let Ok(subLog) = std::fs::read_to_string(&subPath)
        {
            eprintln!("subagent transcript found: {}", subPath.display());
            assert!(
                subLog.contains("gemini-4-hydrogen"),
                "被委派的浏览器子代理应实际运行在 gemini-4-hydrogen 系列模型上"
            );
        }
        assert!(
            sawBrowserActivityEvent,
            "BrowserActivitySink 应向父 ACP 会话广播 browserSessionId 以联动内嵌画面"
        );

        // 3) 验证 sess1 次轮命中同会话前缀缓存（cachedReadTokens > 10000）且本地 transcript 探测直接命中可读历史。
        hub.promptSession(
            &sess1.sessionId,
            AcpPromptRequest {
                text: "No tools. Reply OK2.".to_owned(),
                attachments: Vec::new(),
            },
        )
        .await
        .expect("prompt sess1 turn2");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        let turn2Cached = loop {
            let line = tokio::time::timeout_at(deadline, stream.lines.recv())
                .await
                .expect("wait sess1 turn2")
                .expect("stream open");
            let event: Value = serde_json::from_slice(&line).expect("parse event");
            if event.get("sessionId").and_then(Value::as_str) != Some(sess1.sessionId.as_str()) {
                continue;
            }
            if event.get("type").and_then(Value::as_str) == Some("acp.turn.done") {
                break event
                    .pointer("/usage/cachedReadTokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
            }
            if event.get("type").and_then(Value::as_str) == Some("acp.turn.error") {
                panic!("sess1 turn2 error: {event}");
            }
        };
        eprintln!("sess1 turn2 cachedReadTokens: {turn2Cached}");
        assert!(
            turn2Cached > 10_000,
            "sess1 同会话次轮应命中前缀缓存，实际 cachedReadTokens={turn2Cached}"
        );
        assert_eq!(hasReadableAgyTranscript(&sess1.sessionId), Some(true));

        let _ = hub.closeSession(AcpCloseSessionRequest { sessionId: sess1.sessionId }).await;
        let _ = hub.closeSession(AcpCloseSessionRequest { sessionId: sess2.sessionId }).await;
        hub.shutdown().await;
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn validAgySessionIdRejectsTraversal() {
        assert!(validAgySessionId("9289ffab-8678-4a3c-9d2b-5a62629906b3"));
        assert!(validAgySessionId("session_01"));
        assert!(!validAgySessionId(""));
        assert!(!validAgySessionId("../secret"));
        assert!(!validAgySessionId("a/b"));
        assert!(!validAgySessionId("a\\b"));
        assert!(!validAgySessionId("a.b"));
        assert!(agyTranscriptPath("../secret").is_none());
    }

    #[test]
    fn agyTranscriptHydratesFullAndPartialReplayTimestamps() {
        let dir = std::env::temp_dir().join(format!("coda-agy-ts-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("transcript.jsonl");
        let lines = [
            json!({
                "step_index": 0,
                "source": "USER_EXPLICIT",
                "type": "USER_INPUT",
                "created_at": "2026-12-10T10:00:00Z",
                "content": "<USER_REQUEST>\nfirst prompt\n</USER_REQUEST>\n<ADDITIONAL_METADATA>ignored</ADDITIONAL_METADATA>"
            }),
            json!({
                "step_index": 1,
                "source": "MODEL",
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-10T10:00:02Z",
                "thinking": "step 1",
                "tool_calls": [{"name": "read_file"}]
            }),
            json!({
                "step_index": 2,
                "source": "MODEL",
                "type": "GENERIC",
                "created_at": "2026-12-10T10:00:05Z",
                "content": "tool result"
            }),
            json!({
                "step_index": 3,
                "source": "SYSTEM",
                "type": "SYSTEM_MESSAGE",
                "created_at": "2026-12-10T10:00:08Z",
                "content": "background finished"
            }),
            json!({
                "step_index": 4,
                "source": "MODEL",
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-10T10:01:30Z",
                "content": "first final answer"
            }),
            json!({
                "step_index": 5,
                "source": "SYSTEM",
                "type": "CHECKPOINT",
                "created_at": "2026-12-10T10:02:00Z",
                "content": "# Resuming from a compaction"
            }),
            json!({
                "step_index": 6,
                "source": "USER_EXPLICIT",
                "type": "USER_INPUT",
                "created_at": "2026-12-10T10:05:00Z",
                "content": "<USER_REQUEST>\nsecond prompt\n</USER_REQUEST>"
            }),
            json!({
                "step_index": 7,
                "source": "MODEL",
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-10T10:05:15Z",
                "content": "second answer"
            }),
        ];
        let body = lines
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&file, body).unwrap();

        let turns = readAgyTranscriptTurnsFromPath(&file);
        assert_eq!(turns.len(), 4);
        let tU1 = parseRfc3339Ms("2026-12-10T10:00:00Z").unwrap();
        let tA1 = parseRfc3339Ms("2026-12-10T10:01:30Z").unwrap();
        let tU2 = parseRfc3339Ms("2026-12-10T10:05:00Z").unwrap();
        let tA2 = parseRfc3339Ms("2026-12-10T10:05:15Z").unwrap();
        assert_eq!(turns[0].createdAt, tU1);
        assert_eq!(turns[1].createdAt, tA1);
        assert_eq!(turns[2].createdAt, tU2);
        assert_eq!(turns[3].createdAt, tA2);

        let makeMsg = |role: &str, text: &str, createdAt: u64| AcpMessage {
            id: Uuid::new_v4().to_string(),
            role: role.to_owned(),
            text: text.to_owned(),
            parts: Vec::new(),
            attachments: Vec::new(),
            createdAt,
        };

        // 完整回放：补齐 createdAt == 0，不覆盖已有非零时间戳。
        let keepTs = 1_796_999_999_000u64;
        let mut full = vec![
            makeMsg("user", "first prompt", 0),
            makeMsg("assistant", "first final answer", keepTs),
            makeMsg("user", "second prompt", 0),
            makeMsg("assistant", "second answer", 0),
        ];
        assert!(hydrateMessageTimestamps(&mut full, &turns));
        assert_eq!(full[0].createdAt, tU1);
        assert_eq!(full[1].createdAt, keepTs);
        assert_eq!(full[2].createdAt, tU2);
        assert_eq!(full[3].createdAt, tA2);

        // 压缩截断后的部分回放：按用户文本锚点对齐后半段轮次。
        let mut partial = vec![
            makeMsg("user", "second prompt", 0),
            makeMsg("assistant", "second answer", 0),
        ];
        assert!(hydrateMessageTimestamps(&mut partial, &turns));
        assert_eq!(partial[0].createdAt, tU2);
        assert_eq!(partial[1].createdAt, tA2);

        // 无文本用户消息（如纯图片）按末尾角色序列兜底对齐。
        let mut imageOnly = vec![makeMsg("user", "", 0), makeMsg("assistant", "second answer", 0)];
        assert!(hydrateMessageTimestamps(&mut imageOnly, &turns));
        assert_eq!(imageOnly[0].createdAt, tU2);
        assert_eq!(imageOnly[1].createdAt, tA2);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
