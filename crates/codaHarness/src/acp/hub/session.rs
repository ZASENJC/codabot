//! 单个 ACP 会话的状态和事件投影。连接配对、会话锁、广播和收尾计时由 Hub 负责。
use crate::acp::{
    api::{
        AcpConfigOption, AcpContextUsage, AcpLiveKind, AcpMessage, AcpMessagePart, AcpPlanEntry,
        AcpSessionSummary, AcpSlashCommand, AcpStreamEvent, AcpTierInfo, AcpToolCall, AcpUsage,
    },
    dshRouter::presetModeOption,
    live::{LiveState, LiveStep},
    mapper::{
        acpToolLane, extractContentText, extractFocusFromTool, extractRichContentPart,
        extractStepsFromTool, isModeOption, parseCommands, parseConfigOptions, parseContextUsage,
        parsePlanUpdate, parseToolCall,
    },
    protocol::AcpConnection,
    timestamp::{extractUpdateTimestamp, nowMs},
};
use serde_json::{Map, Value};
use std::{collections::HashSet, sync::Arc, time::Instant};
use uuid::Uuid;

/// 同一回合的追加输入共享首条用户消息的 UUID。独立保存，不受历史裁剪与回放替换影响。
struct ActiveTurn {
    id: Uuid,
    startedAtMs: i64,
    pending: usize,
}

pub(super) enum Settlement {
    Stale,
    Pending,
    Finished { background: bool },
}

pub(super) struct SessionState {
    pub(super) sessionId: String,
    pub(super) directory: String,
    pub(super) title: String,
    turn: Option<ActiveTurn>,
    pub(super) replaying: bool,
    /// 该会话是否已在对应工程的 `agy` 进程中创建或载入并保持活跃；该进程断开或重启时清零。
    pub(super) loaded: bool,
    /// 该会话当前绑定的工程专属 `agy acp` 连接；用于精确路由与单工程断线隔离。
    pub(super) conn: Option<Arc<AcpConnection>>,
    pub(super) configOptions: Vec<AcpConfigOption>,
    /// 会话模式来自旧版 ACP `modes`（agy 的 `configOptions` 里没有模式项）：切换走 `session/set_mode`。
    pub(super) legacyModes: bool,
    /// 会话模式项是由模型路由插件上报的权限预设合成的（`dsh`）：切换走插件，`dsh` 自己更新配置项时保留它。
    pub(super) presetMode: bool,
    pub(super) commands: Vec<AcpSlashCommand>,
    pub(super) tier: Option<AcpTierInfo>,
    pub(super) messages: Vec<AcpMessage>,
    pub(super) usage: Option<AcpUsage>,
    pub(super) contextUsage: Option<AcpContextUsage>,
    pub(super) plan: Vec<AcpPlanEntry>,
    pub(super) focus: Option<String>,
    pub(super) stopReason: Option<String>,
    /// 本会话注入的远程工具包授权（`A-D11`）；会话关闭、重新载入或 agy 断开时吊销。
    pub(super) toolkitGrant: Option<String>,
    /// 实时收到、还没跑完的非守护命令（`execute` 类工具调用）；回合结束时它们还在跑就是后台任务。
    openCommands: HashSet<String>,
    /// 没有进行中的回合时 agy 仍在输出或发卡片（后台命令跑完后自己醒来接着汇报）；`lastActivity` 后安静满
    /// `autonomousQuiet` 即算说完。
    pub(super) autonomous: bool,
    pub(super) lastActivity: Instant,
    /// 最近一次推给页面的后台运行态：没有进行中的回合，但还有后台命令在跑或 agy 自己在接着输出。
    pub(super) background: bool,
    /// 最近一次被访问、发消息或收到更新的时间（用于 `--process-per-session` 下的空闲 worker 回收）。
    pub(super) lastTouched: Instant,
    /// 当前会话经 `coda-browser` 工具包（含子代理调用）打开的受控浏览器会话 ID。
    pub(super) browserSessionId: Option<String>,
    /// `dsh` 正在生成、还没定稿的实时内容与对账状态（`live.rs`）。
    pub(super) live: LiveState,
}

impl SessionState {
    pub(super) fn new(sessionId: String, directory: String) -> Self {
        let now = Instant::now();
        Self {
            sessionId,
            directory,
            title: String::new(),
            turn: None,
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

    pub(super) fn boundTo(&self, conn: &Arc<AcpConnection>) -> bool {
        self.conn
            .as_ref()
            .is_some_and(|bound| Arc::ptr_eq(bound, conn))
    }

    pub(super) fn running(&self) -> bool {
        self.turn.is_some()
    }

    pub(super) fn startedAtMs(&self) -> Option<i64> {
        self.turn.as_ref().map(|turn| turn.startedAtMs)
    }

    pub(super) fn interruptTurn(&mut self) -> bool {
        self.turn.take().is_some()
    }

    pub(super) fn beginPrompt(&mut self, messageId: Uuid, message: &AcpMessage) -> Uuid {
        let turn = self.turn.get_or_insert_with(|| ActiveTurn {
            id: messageId,
            startedAtMs: i64::try_from(nowMs()).unwrap_or(i64::MAX),
            pending: 0,
        });
        turn.pending += 1;
        self.stopReason = None;
        self.focus = None;
        self.lastTouched = Instant::now();
        // 未完成的后台命令继续跟踪，回合结束时再决定是否显示为后台运行。
        self.autonomous = false;
        self.background = false;
        self.messages.push(message.clone());
        turn.id
    }

    /// 同一连接上关闭、重开同名会话后，旧的成功和失败回执均不能触碰新回合。
    pub(super) fn settlePrompt(
        &mut self,
        id: Uuid,
        stopReason: Option<&str>,
        usage: Option<&AcpUsage>,
    ) -> Settlement {
        let Some(turn) = self.turn.as_mut().filter(|turn| turn.id == id) else {
            return Settlement::Stale;
        };
        if let Some(usage) = usage {
            self.usage = Some(usage.clone());
        }
        turn.pending -= 1;
        if turn.pending > 0 {
            return Settlement::Pending;
        }
        self.turn = None;
        if let Some(reason) = stopReason {
            self.focus = None;
            self.stopReason = Some(reason.to_owned());
            if let Some(last) = self.messages.last_mut()
                && last.role == "assistant"
            {
                last.createdAt = nowMs();
            }
        }
        // 正常完成的非守护命令可继续在后台运行，失败或主动取消则撤下。
        if stopReason.is_none() || stopReason == Some("cancelled") {
            self.clearBackground();
        }
        self.background = self.backgroundNow();
        Settlement::Finished {
            background: self.background,
        }
    }

    pub(super) fn backgroundNow(&self) -> bool {
        !self.running() && (!self.openCommands.is_empty() || self.autonomous)
    }

    /// 取消、出错、断开或重新载入后 agy 那边已没有这些后台命令，清掉跟踪。
    pub(super) fn clearBackground(&mut self) {
        self.openCommands.clear();
        self.autonomous = false;
    }

    /// 记下一次输出；没有进行中的回合时算 agy 自己接着输出，返回是否刚开始、需要起收尾计时。
    pub(super) fn noteActivity(&mut self) -> bool {
        self.lastActivity = Instant::now();
        if self.running() || self.autonomous {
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
        let wakeup = tool
            .args
            .get("NotificationTimeoutSeconds")
            .and_then(Value::as_f64)
            .is_some_and(|secs| secs > 0.0);
        if open && command && (!daemon || wakeup) {
            self.openCommands.insert(tool.toolCallId.clone());
        } else {
            self.openCommands.remove(&tool.toolCallId);
        }
    }

    /// 换上内核给的新配置项。模式来自旧版 `modes` 或权限预设时内核的配置项里没有它，保留合成的那一项。
    pub(super) fn replaceConfigOptions(&mut self, mut options: Vec<AcpConfigOption>) {
        if (self.legacyModes || self.presetMode)
            && !options.iter().any(isModeOption)
            && let Some(mode) = self.configOptions.iter().find(|o| isModeOption(o)).cloned()
        {
            options.push(mode);
        }
        self.configOptions = options;
    }

    /// 按插件上报的预设表与本会话当前预设合成（或更新）「权限」模式项；表或当前预设还不知道时不动。返回配置项是否有变化。
    pub(super) fn syncPresetMode(
        &mut self,
        table: Option<&[String]>,
        current: Option<&str>,
    ) -> bool {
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
                    && existing
                        .options
                        .iter()
                        .zip(&option.options)
                        .all(|(a, b)| a.value == b.value);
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

    fn closeTrailingThinking(&mut self, endedAt: u64) {
        if endedAt == 0 {
            return;
        }
        if let Some(msg) = self.messages.last_mut().filter(|m| m.role == "assistant")
            && let Some(AcpMessagePart::Thinking { endedAt: end, .. }) = msg.parts.last_mut()
            && end.is_none()
        {
            *end = Some(endedAt);
        }
    }

    fn pushAssistantText(&mut self, delta: &str, createdAt: u64) {
        self.closeTrailingThinking(createdAt);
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
        if let Some(AcpMessagePart::Thinking { text, endedAt, .. }) = msg.parts.last_mut()
            && endedAt.is_none()
        {
            text.push_str(delta);
        } else {
            msg.parts.push(AcpMessagePart::Thinking {
                text: delta.to_owned(),
                startedAt: (createdAt > 0).then_some(createdAt),
                endedAt: None,
            });
        }
    }

    /// 执行实时对账的结果：转正的块单独成段（页面上它本来就是单独的一段），多出的后缀照常并入并下发。
    fn applyLive(&mut self, steps: Vec<LiveStep>, createdAt: u64, out: &mut Vec<AcpStreamEvent>) {
        for step in steps {
            match step {
                LiveStep::Emit(event) => out.push(*event),
                LiveStep::Commit { kind, text } => {
                    if !matches!(kind, AcpLiveKind::Thinking) {
                        self.closeTrailingThinking(createdAt);
                    }
                    let msg = self.ensureAssistantMessage(createdAt);
                    match kind {
                        AcpLiveKind::Thinking => msg.parts.push(AcpMessagePart::Thinking {
                            text,
                            startedAt: (createdAt > 0).then_some(createdAt),
                            endedAt: (createdAt > 0).then_some(createdAt),
                        }),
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
                        out.push(AcpStreamEvent::TurnThinking {
                            sessionId: self.sessionId.clone(),
                            delta: text,
                        });
                    }
                    AcpLiveKind::Text => {
                        self.pushAssistantText(&text, createdAt);
                        out.push(AcpStreamEvent::TurnText {
                            sessionId: self.sessionId.clone(),
                            delta: text,
                        });
                    }
                    AcpLiveKind::Tool => {}
                },
            }
        }
    }

    /// 按工具调用 ID 找会话里已有的工具调用。
    pub(super) fn findTool(&self, toolCallId: &str) -> Option<&AcpToolCall> {
        self.messages
            .iter()
            .rev()
            .flat_map(|msg| msg.parts.iter().rev())
            .find_map(|part| match part {
                AcpMessagePart::Tool { tool } if tool.toolCallId == toolCallId => {
                    Some(tool.as_ref())
                }
                _ => None,
            })
    }

    /// 有回合、后台命令或历史消息就可读。已载入但仍为空则明确跳过，未载入才需要探测。
    pub(super) fn historyReadable(&self) -> Option<bool> {
        if self.running() || self.background || !self.messages.is_empty() {
            Some(true)
        } else if self.loaded || self.replaying {
            Some(false)
        } else {
            None
        }
    }

    pub(super) fn summary(&self) -> AcpSessionSummary {
        AcpSessionSummary {
            sessionId: self.sessionId.clone(),
            cwd: self.directory.clone(),
            title: self.title.clone(),
            updatedAt: String::new(),
            running: self.running(),
            background: self.background,
        }
    }

    /// 返回本次增量事件及是否需要启动后台安静期计时。回放只写入快照。
    pub(super) fn applyUpdate(
        &mut self,
        kind: &str,
        update: &Map<String, Value>,
    ) -> (Vec<AcpStreamEvent>, bool) {
        let mut events = Vec::new();
        let time = extractUpdateTimestamp(update)
            .unwrap_or_else(|| if self.replaying { 0 } else { nowMs() });
        let mut settle = false;
        match kind {
            "user_message_chunk" if self.replaying => {
                if let Some(text) = update.get("content").and_then(extractContentText) {
                    self.pushUserChunk(&text, time);
                }
            }
            "agent_message_chunk" | "agent_thought_chunk" => {
                settle = !self.replaying && self.noteActivity();
                let thinking = kind == "agent_thought_chunk";
                self.assistantChunk(update, thinking, time, &mut events);
            }
            _ => {
                if !self.replaying
                    && matches!(
                        kind,
                        "tool_call"
                            | "tool_call_update"
                            | "usage_update"
                            | "plan"
                            | "plan_update"
                            | "plan_removed"
                    )
                {
                    let toolId = if kind == "tool_call" {
                        update.get("toolCallId").and_then(Value::as_str)
                    } else {
                        None
                    };
                    events.extend(self.live.boundary(&self.sessionId, toolId));
                }
                if matches!(kind, "tool_call" | "tool_call_update") {
                    if let Some(incoming) = parseToolCall(update) {
                        settle = self.applyTool(incoming, time, &mut events);
                    }
                } else if let Some(event) = self.applyMetadata(kind, update) {
                    events.push(event);
                }
            }
        }
        (events, settle)
    }

    fn assistantChunk(
        &mut self,
        update: &Map<String, Value>,
        thinking: bool,
        time: u64,
        out: &mut Vec<AcpStreamEvent>,
    ) {
        let Some(content) = update.get("content") else {
            return;
        };
        let Some(text) = extractContentText(content).filter(|t| !t.is_empty()) else {
            if !thinking && let Some(part) = extractRichContentPart(content) {
                if !self.replaying {
                    out.push(AcpStreamEvent::TurnPart {
                        sessionId: self.sessionId.clone(),
                        part: part.clone(),
                    });
                }
                self.closeTrailingThinking(time);
                self.ensureAssistantMessage(time).parts.push(part);
            }
            return;
        };
        if !self.replaying {
            let kind = if thinking {
                AcpLiveKind::Thinking
            } else {
                AcpLiveKind::Text
            };
            let id = update.get("messageId").and_then(Value::as_str);
            let (steps, used) = self.live.content(&self.sessionId, kind, &text, id);
            self.applyLive(steps, time, out);
            if used {
                return;
            }
        }
        if thinking {
            self.pushAssistantThinking(&text, time);
            if !self.replaying {
                out.push(AcpStreamEvent::TurnThinking {
                    sessionId: self.sessionId.clone(),
                    delta: text,
                });
            }
        } else {
            self.pushAssistantText(&text, time);
            if !self.replaying {
                out.push(AcpStreamEvent::TurnText {
                    sessionId: self.sessionId.clone(),
                    delta: text,
                });
            }
        }
    }

    fn applyTool(
        &mut self,
        mut incoming: AcpToolCall,
        time: u64,
        out: &mut Vec<AcpStreamEvent>,
    ) -> bool {
        self.closeTrailingThinking(time);
        let replaying = self.replaying;
        let wasOpen = self.openCommands.contains(&incoming.toolCallId);
        let project = |tool: &mut AcpToolCall| {
            if time > 0 {
                tool.startedAt.get_or_insert(time);
                if matches!(tool.status.as_str(), "completed" | "failed") {
                    tool.endedAt.get_or_insert(time);
                }
            }
            (
                extractStepsFromTool(tool),
                extractFocusFromTool(tool),
                // 回放只写入快照，不再复制完整的工具输出、差异与媒体。
                (!replaying).then(|| tool.clone()),
            )
        };
        // 命令可能跨回合完成，结束通知必须并回原工具。没有第二份可能失效的索引。
        let existing = self
            .messages
            .iter_mut()
            .rev()
            .flat_map(|msg| msg.parts.iter_mut().rev())
            .find_map(|part| match part {
                AcpMessagePart::Tool { tool } if tool.toolCallId == incoming.toolCallId => {
                    Some(tool.as_mut())
                }
                _ => None,
            });
        let (plan, focus, report) = if let Some(tool) = existing {
            mergeTool(tool, incoming);
            project(tool)
        } else {
            let result = project(&mut incoming);
            self.ensureAssistantMessage(time)
                .parts
                .push(AcpMessagePart::Tool {
                    tool: Box::new(incoming),
                });
            result
        };
        let mut settle = false;
        if let Some(tool) = report {
            // 停止后迟到的结束更新不重新点亮后台运行态。
            if wasOpen || matches!(tool.status.as_str(), "pending" | "in_progress") {
                settle = self.noteActivity();
            }
            self.trackCommand(&tool);
            out.push(AcpStreamEvent::TurnTool {
                sessionId: self.sessionId.clone(),
                tool,
            });
        }
        if plan.is_some() || focus.is_some() {
            if let Some(plan) = plan.as_ref() {
                self.plan = plan.clone();
            }
            if let Some(focus) = focus.as_ref() {
                self.focus = Some(focus.clone());
            }
            if !replaying {
                out.push(AcpStreamEvent::SessionUpdated {
                    sessionId: self.sessionId.clone(),
                    plan,
                    focus,
                    title: None,
                    configOptions: None,
                    commands: None,
                    running: None,
                    usage: None,
                    contextUsage: None,
                    background: None,
                    router: None,
                    browserSessionId: None,
                });
            }
        }
        settle
    }

    fn applyMetadata(&mut self, kind: &str, update: &Map<String, Value>) -> Option<AcpStreamEvent> {
        let mut title = None;
        let mut configOptions = None;
        let mut commands = None;
        let mut contextUsage = None;
        let mut plan = None;
        match Metadata::parse(kind, update)? {
            Metadata::Plan(items) => {
                self.plan = items;
                if !self.replaying {
                    plan = Some(self.plan.clone());
                }
            }
            Metadata::Usage(value) => {
                self.contextUsage = Some(value);
                if !self.replaying {
                    contextUsage = self.contextUsage.clone();
                }
            }
            Metadata::Title(value) => {
                self.title = value;
                if !self.replaying {
                    title = Some(self.title.clone());
                }
            }
            Metadata::Options(items) => {
                self.replaceConfigOptions(items);
                if !self.replaying {
                    configOptions = Some(self.configOptions.clone());
                }
            }
            Metadata::Mode(id) => {
                self.configOptions
                    .iter_mut()
                    .find(|o| isModeOption(o))?
                    .currentValue = id;
                if !self.replaying {
                    configOptions = Some(self.configOptions.clone());
                }
            }
            Metadata::Commands(items) => {
                self.commands = items;
                if !self.replaying {
                    commands = Some(self.commands.clone());
                }
            }
        }
        (!self.replaying).then(|| AcpStreamEvent::SessionUpdated {
            sessionId: self.sessionId.clone(),
            title,
            configOptions,
            commands,
            contextUsage,
            plan,
            running: None,
            usage: None,
            focus: None,
            background: None,
            router: None,
            browserSessionId: None,
        })
    }
}

/// 增量通知不携带的字段保留原值。
fn mergeTool(tool: &mut AcpToolCall, incoming: AcpToolCall) {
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
    // 增量可能只带状态或差异，按合并后的完整调用重新归类。
    tool.lane =
        Some(acpToolLane(&tool.kind, &tool.name, &tool.args, !tool.diffs.is_empty()).to_owned());
}

/// 会话创建回执前和正常运行中使用同一份通知解析。未知扩展或缺少字段均忽略。
enum Metadata {
    Options(Vec<AcpConfigOption>),
    Mode(String),
    Commands(Vec<AcpSlashCommand>),
    Usage(AcpContextUsage),
    Plan(Vec<AcpPlanEntry>),
    Title(String),
}

impl Metadata {
    fn parse(kind: &str, update: &Map<String, Value>) -> Option<Self> {
        Some(match kind {
            "config_option_update" => {
                Self::Options(parseConfigOptions(update.get("configOptions")?))
            }
            "current_mode_update" => Self::Mode(update.get("currentModeId")?.as_str()?.to_owned()),
            "available_commands_update" => {
                Self::Commands(parseCommands(update.get("availableCommands")?))
            }
            "usage_update" => Self::Usage(parseContextUsage(update)?),
            "plan" | "plan_update" => Self::Plan(parsePlanUpdate(update)?),
            "plan_removed" => Self::Plan(Vec::new()),
            "session_info_update" => Self::Title(update.get("title")?.as_str()?.to_owned()),
            _ => return None,
        })
    }
}

pub(super) struct EarlySessionUpdates {
    pub(super) connPtr: usize,
    pub(super) updatedAt: Instant,
    configOptions: Option<Vec<AcpConfigOption>>,
    currentModeId: Option<String>,
    commands: Option<Vec<AcpSlashCommand>>,
    contextUsage: Option<AcpContextUsage>,
    plan: Option<Vec<AcpPlanEntry>>,
    title: Option<String>,
}

impl EarlySessionUpdates {
    pub(super) fn new(connPtr: usize) -> Self {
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

    pub(super) fn record(&mut self, kind: &str, update: &Map<String, Value>) {
        let Some(change) = Metadata::parse(kind, update) else {
            return;
        };
        match change {
            Metadata::Options(options) => {
                if !options.is_empty() {
                    if options.iter().any(isModeOption) {
                        self.currentModeId = None;
                    }
                    self.configOptions = Some(options);
                }
            }
            Metadata::Mode(id) => self.currentModeId = Some(id),
            Metadata::Commands(items) => self.commands = Some(items),
            Metadata::Usage(value) => self.contextUsage = Some(value),
            Metadata::Plan(items) => self.plan = Some(items),
            Metadata::Title(value) => self.title = Some(value),
        }
    }

    pub(super) fn apply(self, state: &mut SessionState) {
        if let Some(options) = self.configOptions
            && !options.is_empty()
        {
            let hasMode = options.iter().any(isModeOption);
            state.replaceConfigOptions(options);
            if hasMode {
                state.legacyModes = false;
            }
        }
        if let Some(modeId) = self.currentModeId
            && let Some(option) = state.configOptions.iter_mut().find(|o| isModeOption(o))
        {
            option.currentValue = modeId;
        }
        if let Some(commands) = self.commands {
            state.commands = commands;
        }
        if let Some(contextUsage) = self.contextUsage {
            state.contextUsage = Some(contextUsage);
        }
        if let Some(plan) = self.plan {
            state.plan = plan;
        }
        if state.title.is_empty()
            && let Some(title) = self.title
            && !title.is_empty()
        {
            state.title = title;
        }
    }
}

/// 开始与结束都清空上回合焦点。断连的后台状态单独通知，故允许省略。
pub(super) fn turnEvent(
    sessionId: String,
    running: bool,
    background: Option<bool>,
    usage: Option<AcpUsage>,
) -> AcpStreamEvent {
    AcpStreamEvent::SessionUpdated {
        sessionId,
        title: None,
        configOptions: None,
        commands: None,
        running: Some(running),
        usage,
        contextUsage: None,
        plan: None,
        focus: Some(String::new()),
        background,
        router: None,
        browserSessionId: None,
    }
}
