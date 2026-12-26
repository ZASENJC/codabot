//! 应用级 `CodexHub`：托管本机官方 `codex app-server --stdio` 的双通道连接池（`Native` 原生账号/配置通道与
//! `Coda` 本机模型桥通道），管理延迟草稿、历史回放、实时流式输出与 Steering、权限/提问挂起回执、账号额度、
//! 工具包注入与单条多路复用 NDJSON 事件流；对外全部类型与 `AcpHub` 保持逐字段一致。

mod actions;
pub use actions::CodexAction;

use super::binary::{
    CodexProbe, buildCodaLaunchSpec, buildNativeLaunchSpec, probeCodex, resolveCodexBinary,
};
use super::host::{CodexCodaCatalog, CodexModelHost};
use super::mapper::{
    CodexApprovalKind, CodexQuestionMeta, CodexSkill, NativeModelEntry, assistantText,
    buildApprovalReply, buildConfigOptions, buildMcpServersConfig, buildRouterStatus,
    buildUserInputReply, capToolOutput, codexAuthMethods, codexFeatures, collaborationOption, decodeModelValue,
    defaultEffortForModel, defaultPreset, effortChoicesForModel, fullAccessPreset, isCodaRoute,
    isValidPreset, mapItemToToolCall, normalizeEffortForCodex, parseAccountInfo,
    parseApprovalRequest, parseModelList, parsePlanUpdate, parseRateLimitsQuota, parseSkills,
    parseTokenUsage, parseUserInputRequest, pickDefaultModel, pickDefaultModelForLane,
    presetToCodexPolicy, replayTurns, skillInputs, unixSecToRfc3339, utf16Len,
};
use crate::acp::{
    AcpError, InjectOptions, McpInjector,
    api::{
        AcpAgentCapabilities, AcpAuthRequest, AcpAuthResponse, AcpAuthState,
        AcpCloseSessionRequest, AcpConfigOption, AcpContextUsage, AcpCreateSessionRequest,
        AcpElicitReplyRequest, AcpElicitRequest, AcpListSessionsRequest, AcpListSessionsResponse,
        AcpMessage, AcpMessageAttachment, AcpMessagePart, AcpOpenSessionRequest,
        AcpPermissionReplyRequest, AcpPermissionRequest, AcpPlanEntry, AcpPromptAttachment,
        AcpPromptCapabilities, AcpPromptRequest, AcpPromptResponse, AcpSessionDetail,
        AcpSessionSummary, AcpSetConfigRequest, AcpSetConfigResponse, AcpSettings,
        AcpSettingsUpdateRequest, AcpStatusResponse, AcpStreamEvent, AcpTierInfo, AcpToolCall,
        AcpUsage,
    },
    hub::{AcpEventStream, AcpPulsePendingItem, AcpPulseRunningSession, AcpPulseSnapshot, SessionLoadLocks},
    protocol::{AcpConnection, InboundMessage, JsonRpcError},
    vendor::{AcpVendorId, clientName},
};
use crate::quota::AccountQuota;
use crate::{WorkspaceDirError, validateCodingDirectory};
use bytes::Bytes;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use uuid::Uuid;

const initTimeout: Duration = Duration::from_secs(20);
const rpcTimeout: Duration = Duration::from_secs(30);
const usageCacheTtl: Duration = Duration::from_secs(30);
const streamChannelCapacity: usize = 4096;
const maxFileAttachmentBytes: u64 = 512 * 1024;
const maxImageAttachmentBase64Bytes: usize = 22 * 1024 * 1024;
const controlKey: &str = "__control__";
const settingsFileName: &str = "codexSettings.json";
const hiddenFileName: &str = "codexHiddenSessions.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Lane {
    Native,
    Coda,
}

#[derive(Clone)]
struct PoolEntry {
    conn: Arc<AcpConnection>,
    ticket: Option<String>,
    lane: Lane,
}

// 初始化期间尚未入池，取消启动的 Future 也要释放进程与模型桥登记。
struct Connecting<'a> {
    hub: &'a CodexHub,
    ticket: Option<&'a str>,
    conn: Option<Arc<AcpConnection>>,
}

impl Drop for Connecting<'_> {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            if let Some(ticket) = self.ticket
                && let Some(host) = self.hub.modelHost.lock().clone()
            {
                host.revoke(ticket);
            }
            self.hub.stopConnection(conn);
        }
    }
}

struct PendingApproval {
    request: AcpPermissionRequest,
    kind: CodexApprovalKind,
    rpcId: Value,
    conn: Arc<AcpConnection>,
}

enum ElicitReplyKind {
    UserInput(Vec<CodexQuestionMeta>),
    McpForm,
}

struct PendingElicit {
    request: AcpElicitRequest,
    kind: ElicitReplyKind,
    rpcId: Value,
    conn: Arc<AcpConnection>,
}

#[derive(Clone)]
struct CodexMeta {
    binaryPath: Option<PathBuf>,
    binaryVersion: Option<String>,
    agentName: Option<String>,
    agentVersion: Option<String>,
    nativeAuthenticated: bool,
    supportsPlan: bool,
    nativeProviderId: String,
    nativeProviderLabel: String,
    knownProviders: Vec<String>,
    configDefaultModel: Option<String>,
    tier: Option<AcpTierInfo>,
    authMethod: Option<String>,
    nativeModels: Vec<NativeModelEntry>,
    codaCatalog: CodexCodaCatalog,
    lastError: Option<String>,
    lastErrorCode: Option<String>,
}

impl Default for CodexMeta {
    fn default() -> Self {
        Self {
            binaryPath: None,
            binaryVersion: None,
            agentName: Some("Codex".to_owned()),
            agentVersion: None,
            nativeAuthenticated: false,
            supportsPlan: false,
            nativeProviderId: "openai".to_owned(),
            nativeProviderLabel: "Codex".to_owned(),
            knownProviders: vec!["openai".to_owned(), "coda".to_owned()],
            configDefaultModel: None,
            tier: None,
            authMethod: None,
            nativeModels: Vec::new(),
            codaCatalog: CodexCodaCatalog::default(),
            lastError: None,
            lastErrorCode: None,
        }
    }
}

struct SessionState {
    sessionId: String,
    /// 真实 Codex 线程 ID；延迟草稿在发出首条消息前为 `None`。
    threadId: Option<String>,
    directory: String,
    title: String,
    running: bool,
    /// `thread/start` / `thread/resume` / `turn/start` 正在发起期间的并发互斥标记。
    starting: bool,
    activeTurnId: Option<String>,
    goalActive: bool,
    startedAtMs: Option<i64>,
    lane: Option<Lane>,
    conn: Option<Arc<AcpConnection>>,
    modelValue: String,
    effortValue: String,
    preset: String,
    skills: Arc<[CodexSkill]>,
    /// 未切换过的默认会话不覆盖 CLI 原有模式配置。
    collaborationMode: Option<&'static str>,
    messages: Vec<AcpMessage>,
    /// 本回合已通过流式增量写入过的条目 ID（防止 `item/completed` 重复补写）。
    streamedTextItems: HashSet<String>,
    streamedReasoningItems: HashSet<String>,
    /// 回合期间收到 `error` 通知时暂存文案，由随后的 `turn/completed(failed)` 统一广播。
    pendingTurnError: Option<String>,
    usage: Option<AcpUsage>,
    contextUsage: Option<AcpContextUsage>,
    plan: Vec<AcpPlanEntry>,
    focus: Option<String>,
    stopReason: Option<String>,
    writerBusy: bool,
    toolkitGrant: Option<String>,
    browserSessionId: Option<String>,
    updatedAt: String,
}

impl SessionState {
    fn buildConfigOptions(&self, meta: &CodexMeta) -> Vec<AcpConfigOption> {
        let mut options = buildConfigOptions(
            &meta.nativeModels,
            meta.nativeAuthenticated,
            &meta.nativeProviderLabel,
            &meta.codaCatalog,
            &self.modelValue,
            &self.effortValue,
            &self.preset,
        );
        if meta.supportsPlan || self.collaborationMode == Some("plan") {
            options.push(collaborationOption(self.collaborationMode));
        }
        options
    }

    fn toDetail(&self, meta: &CodexMeta, hasModelHost: bool, pendingPerms: Vec<AcpPermissionRequest>, pendingElicits: Vec<AcpElicitRequest>) -> AcpSessionDetail {
        AcpSessionDetail {
            sessionId: self.sessionId.clone(),
            directory: self.directory.clone(),
            title: self.title.clone(),
            running: self.running,
            background: false,
            configOptions: self.buildConfigOptions(meta),
            commands: self.skills.iter().map(|s| s.command.clone()).collect(),
            tier: meta.tier.clone(),
            messages: self.messages.clone(),
            pendingPermissions: pendingPerms,
            pendingElicitations: pendingElicits,
            usage: self.usage.clone(),
            contextUsage: self.contextUsage.clone(),
            plan: self.plan.clone(),
            focus: self.focus.clone(),
            stopReason: self.stopReason.clone(),
            codexWriterBusy: self.writerBusy.then_some(true),
            router: Some(buildRouterStatus(&meta.codaCatalog, hasModelHost)),
            browserSessionId: self.browserSessionId.clone(),
            live: None,
        }
    }
}

pub struct CodexHub {
    harnessDir: PathBuf,
    clientVersion: String,
    botLane: Option<Lane>,
    previewExit: Mutex<Option<tokio::task::JoinHandle<()>>>,
    settings: Mutex<AcpSettings>,
    meta: Mutex<CodexMeta>,
    conns: Mutex<HashMap<(Lane, String), PoolEntry>>,
    connectLock: tokio::sync::Mutex<()>,
    probeLock: tokio::sync::Mutex<()>,
    connEpoch: AtomicU64,
    sessions: Mutex<HashMap<String, SessionState>>,
    sessionLoadLocks: SessionLoadLocks,
    /// 真实 Codex `threadId` → 前端持有的 `sessionId`（延迟草稿发出首条后建立映射）。
    threadToSession: Mutex<HashMap<String, String>>,
    hiddenSessions: Mutex<HashSet<String>>,
    pendingPermissions: Mutex<HashMap<String, PendingApproval>>,
    pendingElicitations: Mutex<HashMap<String, PendingElicit>>,
    streams: Mutex<HashMap<String, mpsc::Sender<Bytes>>>,
    /// 各会话最近一轮的失败原因，新回合开始时清除。失败只经事件流通知，后来才读取会话的一端从这里补看。
    turnErrors: Mutex<HashMap<String, String>>,
    usageCache: Mutex<Option<(Instant, AccountQuota)>>,
    injector: Mutex<Option<Arc<dyn McpInjector>>>,
    modelHost: Mutex<Option<Arc<dyn CodexModelHost>>>,
}

impl CodexHub {
    pub fn new(harnessDir: PathBuf, clientVersion: impl Into<String>) -> Arc<Self> {
        Self::build(harnessDir, clientVersion.into(), None, None)
    }

    /// Bot 在发送前已经确定通道，单轮中枢不读取 Harness 设置或启动另一侧进程。
    pub fn forBot(root: PathBuf, version: &str, bridge: Option<Arc<dyn CodexModelHost>>) -> Arc<Self> {
        let lane = if bridge.is_some() { Lane::Coda } else { Lane::Native };
        Self::build(root, version.into(), Some(lane), bridge)
    }

    fn build(
        harnessDir: PathBuf,
        clientVersion: String,
        botLane: Option<Lane>,
        bridge: Option<Arc<dyn CodexModelHost>>,
    ) -> Arc<Self> {
        let (settings, hiddenSessions) = if botLane.is_some() {
            (AcpSettings::default(), HashSet::new())
        } else {
            (loadSettings(&harnessDir), loadHiddenSessions(&harnessDir))
        };
        Arc::new(Self {
            harnessDir,
            clientVersion,
            botLane,
            previewExit: Mutex::new(None),
            settings: Mutex::new(settings),
            meta: Mutex::new(CodexMeta::default()),
            conns: Mutex::new(HashMap::new()),
            connectLock: tokio::sync::Mutex::new(()),
            probeLock: tokio::sync::Mutex::new(()),
            connEpoch: AtomicU64::new(0),
            sessions: Mutex::new(HashMap::new()),
            sessionLoadLocks: SessionLoadLocks::default(),
            threadToSession: Mutex::new(HashMap::new()),
            hiddenSessions: Mutex::new(hiddenSessions),
            pendingPermissions: Mutex::new(HashMap::new()),
            pendingElicitations: Mutex::new(HashMap::new()),
            turnErrors: Mutex::new(HashMap::new()),
            streams: Mutex::new(HashMap::new()),
            usageCache: Mutex::new(None),
            injector: Mutex::new(None),
            modelHost: Mutex::new(bridge),
        })
    }

    pub fn setMcpInjector(self: &Arc<Self>, injector: Arc<dyn McpInjector>) {
        let weak = Arc::downgrade(self);
        injector.setBrowserSink(Arc::new(move |grantId, browserSessionId| {
            if let Some(hub) = weak.upgrade() {
                hub.onBrowserActivity(grantId, browserSessionId);
            }
        }));
        *self.injector.lock() = Some(injector);
    }

    /// 按登录与实际模型目录预检单聊。Harness 的回放菜单可能附带已经下线的旧值。
    pub fn botInputCapabilities(&self, value: &str) -> Option<(bool, bool)> {
        let (route, id) = decodeModelValue(value)?;
        let meta = self.meta.lock();
        if isCodaRoute(&route) {
            return meta.codaCatalog.models.iter()
                .find(|m| m.route == route && m.id == id)
                .map(|m| (m.vision, false));
        }
        if route != super::mapper::codexOwnRouteId || !meta.nativeAuthenticated {
            return None;
        }
        meta.nativeModels.iter().find(|m| m.model == id && m.listed && !m.hidden)
            .map(|m| (m.vision, m.audio))
    }

    /// Codex 一次返回全部模型的档位，菜单切换模型不必为每个选项再启动进程。
    pub fn botEfforts(&self, value: &str) -> Vec<crate::acp::api::AcpConfigChoice> {
        let meta = self.meta.lock();
        effortChoicesForModel(&meta.nativeModels, &meta.codaCatalog, value)
    }

    /// 延迟草稿在首次 prompt 后才有可恢复的原生线程 ID。
    pub fn nativeThreadId(&self, session: &str) -> Option<String> {
        self.sessions.lock().get(session)?.threadId.clone()
    }

    pub fn setModelHost(&self, host: Arc<dyn CodexModelHost>) {
        *self.modelHost.lock() = Some(host);
    }

    fn hasModelHost(&self) -> bool {
        self.modelHost.lock().is_some()
    }

    fn onBrowserActivity(&self, grantId: &str, browserSessionId: Option<String>) {
        let next = browserSessionId.filter(|s| !s.trim().is_empty());
        let updated = {
            let mut map = self.sessions.lock();
            map.values_mut()
                .find(|s| s.toolkitGrant.as_deref() == Some(grantId))
                .and_then(|s| {
                    if s.browserSessionId == next {
                        None
                    } else {
                        s.browserSessionId = next.clone();
                        Some(s.sessionId.clone())
                    }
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
                browserSessionId: Some(next.unwrap_or_default()),
            });
        }
    }

    fn broadcast(&self, event: AcpStreamEvent) {
        match &event {
            AcpStreamEvent::TurnStart { sessionId, .. } => {
                self.turnErrors.lock().remove(sessionId);
            }
            AcpStreamEvent::TurnError { sessionId, message, .. } => {
                self.turnErrors.lock().insert(sessionId.clone(), message.clone());
            }
            _ => {}
        }
        let Some(frame) = encodeEvent(&event) else {
            return;
        };
        let mut streams = self.streams.lock();
        streams.retain(|_, tx| tx.try_send(frame.clone()).is_ok());
    }

    pub fn openStream(&self) -> AcpEventStream {
        let streamId = Uuid::new_v4().to_string();
        let (tx, rx) = mpsc::channel(streamChannelCapacity);
        if let Some(hello) = encodeEvent(&AcpStreamEvent::Hello {
            streamId: streamId.clone(),
        }) {
            let _ = tx.try_send(hello);
        }
        let status = self.buildStatus(self.hasAliveNative());
        if let Some(frame) = encodeEvent(&AcpStreamEvent::Status { status }) {
            let _ = tx.try_send(frame);
        }
        self.streams.lock().insert(streamId.clone(), tx);
        AcpEventStream {
            streamId,
            lines: rx,
        }
    }

    pub fn closeStream(self: &Arc<Self>, streamId: &str) {
        self.streams.lock().remove(streamId);
        if self.streams.lock().is_empty() && self.sessions.lock().values().any(|s| s.goalActive) {
            let hub = self.clone();
            tokio::spawn(async move {
                if hub.streams.lock().is_empty() {
                    hub.pauseUnattendedGoals().await;
                }
            });
        }
    }

    async fn pauseUnattendedGoals(&self) {
        let ids: Vec<_> = self.sessions.lock().values().filter(|s| s.goalActive)
            .map(|s| s.sessionId.clone()).collect();
        for sid in ids {
            let _ = self.pauseGoal(&sid, "automatic").await;
        }
    }

    fn hasAliveNative(&self) -> bool {
        self.conns
            .lock()
            .values()
            .any(|e| e.lane == Lane::Native && !e.conn.isClosed())
    }

    fn hasAnyAlive(&self) -> bool {
        self.conns.lock().values().any(|e| !e.conn.isClosed())
    }

    fn buildStatus(&self, connected: bool) -> AcpStatusResponse {
        let settings = self.settings.lock().clone();
        let meta = self.meta.lock().clone();
        let available = meta.binaryPath.is_some();
        let hasCodaModels = !meta.codaCatalog.models.is_empty();
        // 只要 Codex 自身已登录（或使用免 OpenAI 认证的自定义配置），或本机已有可用 Coda 模型，即可进入对话态。
        let authState = if !available {
            AcpAuthState::Unknown
        } else if meta.nativeAuthenticated || hasCodaModels {
            AcpAuthState::Authenticated
        } else if connected {
            AcpAuthState::AuthRequired
        } else {
            AcpAuthState::Unknown
        };
        let binaryPathStr = meta
            .binaryPath
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        AcpStatusResponse {
            vendor: AcpVendorId::Codex,
            vendorFeatures: codexFeatures(),
            available,
            binaryPath: binaryPathStr,
            binaryVersion: meta.binaryVersion.clone(),
            versionCheck: None,
            agyPath: None,
            agyVersion: None,
            agentName: meta.agentName,
            agentVersion: meta.agentVersion.or(meta.binaryVersion),
            launchArgs: vec!["app-server".to_owned(), "--stdio".to_owned()],
            connected,
            authState,
            authMethods: codexAuthMethods(),
            tier: meta.tier,
            error: meta.lastError,
            errorCode: meta.lastErrorCode,
            sandbox: false,
            remoteToolkit: settings.remoteToolkit,
            workspaceToolkit: settings.workspaceToolkit,
            browserToolkit: settings.browserToolkit,
            fullAccess: false,
            configuredPath: settings.path,
            preset: (!settings.preset.is_empty()).then_some(settings.preset),
            promptCapabilities: AcpPromptCapabilities {
                image: true,
                audio: meta.nativeModels.iter().any(|m| m.audio),
                audioModels: meta.nativeModels.iter().filter(|m| m.audio)
                    .map(|m| super::mapper::encodeModelValue("codex", &m.model)).collect(),
                embeddedContext: true,
            },
            capabilities: AcpAgentCapabilities {
                fork: true,
                additionalDirectories: false,
                logout: meta.nativeAuthenticated,
                autoReview: false,
            },
        }
    }

    async fn probeBinary(&self) -> Result<CodexProbe, AcpError> {
        let _guard = self.probeLock.lock().await;
        let configured = self.settings.lock().path.clone();
        let result = tokio::task::spawn_blocking(move || {
            let binary = resolveCodexBinary(&configured)?;
            probeCodex(&binary)
        })
        .await
        .map_err(|_| AcpError::unavailable("CODEX_PROBE_FAILED", "探测 codex 任务被中断"))?;

        let mut meta = self.meta.lock();
        match result {
            Ok(probe) => {
                meta.binaryPath = Some(probe.binary.clone());
                meta.binaryVersion = Some(probe.version.clone());
                meta.lastError = None;
                meta.lastErrorCode = None;
                Ok(probe)
            }
            Err(err) => {
                meta.binaryPath = None;
                meta.binaryVersion = None;
                meta.lastError = Some(err.message.clone());
                meta.lastErrorCode = err.code.map(str::to_owned);
                Err(err)
            }
        }
    }

    async fn refreshCodaCatalog(&self, directory: &str) -> CodexCodaCatalog {
        let host = self.modelHost.lock().clone();
        let Some(host) = host else {
            return CodexCodaCatalog::default();
        };
        let cat = host.catalog(directory.to_owned()).await;
        self.meta.lock().codaCatalog = cat.clone();
        cat
    }

    async fn ensureConnection(
        self: &Arc<Self>,
        lane: Lane,
        directory: Option<&str>,
    ) -> Result<Arc<AcpConnection>, AcpError> {
        let (conn, _) = self.ensureConnectionInner(lane, directory).await?;
        Ok(conn)
    }

    async fn ensureConnectionInner(
        self: &Arc<Self>,
        lane: Lane,
        directory: Option<&str>,
    ) -> Result<(Arc<AcpConnection>, bool), AcpError> {
        if self.botLane.is_some_and(|expected| lane != expected) {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "此单聊不能跨 Codex 通道"));
        }
        let key = directory.map(workspaceKey).unwrap_or_else(|| controlKey.to_owned());

        // 原生无目录调用优先复用已有活跃工程连接，避免多起控制进程。
        let existing = || {
            let map = self.conns.lock();
            let entry = if lane == Lane::Native && directory.is_none() {
                map.values().find(|e| e.lane == Lane::Native && !e.conn.isClosed())
            } else {
                map.get(&(lane, key.clone())).filter(|e| !e.conn.isClosed())
            };
            entry.map(|e| e.conn.clone())
        };
        if let Some(conn) = existing() {
            return Ok((conn, false));
        }
        let _guard = self.connectLock.lock().await;
        if let Some(conn) = existing() {
            return Ok((conn, false));
        }

        let epoch = self.connEpoch.load(Ordering::Acquire);
        let probe = self.probeBinary().await?;
        let spec = match lane {
            Lane::Native => buildNativeLaunchSpec(&probe.binary)?,
            Lane::Coda => {
                let dir = directory.ok_or_else(|| {
                    AcpError::bad("PATH_INVALID", "Coda 模型桥通道需要有效的工程目录")
                })?;
                let host = self.modelHost.lock().clone().ok_or_else(|| {
                    AcpError::unavailable("CODEX_BRIDGE_UNAVAILABLE", "当前环境未启用 Coda 模型桥")
                })?;
                let ticket = host.register(dir.to_owned()).await.map_err(|msg| {
                    AcpError::unavailable("CODEX_BRIDGE_UNAVAILABLE", msg)
                })?;
                self.meta.lock().codaCatalog = ticket.catalog.clone();
                match buildCodaLaunchSpec(&probe.binary, &ticket) {
                    Ok(spec) => spec,
                    Err(err) => {
                        host.revoke(&ticket.id);
                        return Err(err);
                    }
                }
            }
        };

        let cwdPath = directory.map(Path::new);
        let (conn, inboundRx) = match AcpConnection::spawn(&spec, cwdPath, "codex app-server") {
            Ok(pair) => pair,
            Err(err) => {
                if let Some(ticket) = &spec.ticket
                    && let Some(host) = self.modelHost.lock().clone()
                {
                    host.revoke(ticket);
                }
                return Err(AcpError::unavailable(
                    "CODEX_SPAWN_FAILED",
                    format!("启动 codex app-server 失败：{err}"),
                ));
            }
        };

        let mut connecting = Connecting {
            hub: self,
            ticket: spec.ticket.as_deref(),
            conn: Some(conn.clone()),
        };
        let hubRef = self.clone();
        let connRef = conn.clone();
        let ticketRef = spec.ticket.clone();
        let keyRef = key.clone();
        tokio::spawn(async move {
            hubRef
                .runInboundLoop(connRef, lane, keyRef, ticketRef, inboundRx)
                .await;
        });

        // 执行 Codex `initialize` + `initialized` 握手（如实申报 clientInfo = Coda Harness）。
        let initVal = conn
            .request(
                "initialize",
                json!({
                    "clientInfo": {
                        "name": clientName,
                        "version": self.clientVersion,
                    },
                    "capabilities": {
                        "experimentalApi": true,
                    }
                }),
                Some(initTimeout),
            )
            .await
            .map_err(|err| mapRpcError("CODEX_INIT_FAILED", err))?;
        conn.notify("initialized", json!({}))
            .map_err(|err| mapRpcError("CODEX_INIT_FAILED", err))?;

        if let Some(ua) = initVal["userAgent"].as_str() {
            tracing::debug!(lane = ?lane, userAgent = %ua, "codex app-server 已握手");
        }

        // 若握手期间发生过停服或配置重置，直接丢弃该进程，防止僵尸进程入池。
        if self.connEpoch.load(Ordering::Acquire) != epoch {
            return Err(AcpError::unavailable("ACP_DISCONNECTED", "连接已重置，请重试"));
        }

        // 工程原生连接就绪后，退休闲置控制连接。
        let retiredCtrl = if lane == Lane::Native && directory.is_some() {
            self.conns.lock().remove(&(Lane::Native, controlKey.to_owned()))
        } else {
            None
        };
        self.conns.lock().insert(
            (lane, key),
            PoolEntry {
                conn: conn.clone(),
                ticket: spec.ticket.clone(),
                lane,
            },
        );
        connecting.conn = None;
        if let Some(ctrl) = retiredCtrl {
            self.stopConnection(ctrl.conn);
        }

        if lane == Lane::Native {
            self.refreshNativeMetadata(&conn).await;
        }
        let status = self.buildStatus(self.hasAnyAlive());
        self.broadcast(AcpStreamEvent::Status { status });
        Ok((conn, true))
    }

    fn broadcastAllSessionConfigs(&self) {
        let meta = self.meta.lock().clone();
        let router = buildRouterStatus(&meta.codaCatalog, self.hasModelHost());
        let updates: Vec<(String, Vec<AcpConfigOption>)> = {
            let sessions = self.sessions.lock();
            sessions
                .iter()
                .map(|(sid, s)| (sid.clone(), s.buildConfigOptions(&meta)))
                .collect()
        };
        for (sessionId, configOptions) in updates {
            self.broadcast(AcpStreamEvent::SessionUpdated {
                sessionId,
                title: None,
                configOptions: Some(configOptions),
                commands: None,
                running: None,
                usage: None,
                contextUsage: None,
                plan: None,
                focus: None,
                background: None,
                router: Some(router.clone()),
                browserSessionId: None,
            });
        }
    }

    async fn planSupport(conn: &AcpConnection) -> Option<bool> {
        let resp = conn.request("collaborationMode/list", json!({}), Some(rpcTimeout)).await.ok()?;
        Some(resp["data"].as_array().is_some_and(|list| {
            ["default", "plan"]
                .iter()
                .all(|mode| list.iter().any(|m| m["mode"] == *mode))
        }))
    }

    async fn refreshNativeMetadata(&self, conn: &Arc<AcpConnection>) {
        // 只读 RPC 并行。旧 CLI 不支持实验性模式查询时仍可正常对话。
        let (account, config, models, modes) = tokio::join!(
            conn.request("account/read", json!({}), Some(rpcTimeout)),
            conn.request("config/read", json!({}), Some(rpcTimeout)),
            conn.request("model/list", json!({ "limit": 100 }), Some(rpcTimeout)),
            Self::planSupport(conn),
        );
        let pool = self.conns.lock();
        if conn.isClosed() || !pool.values().any(|e| Arc::ptr_eq(&e.conn, conn)) {
            return;
        }
        let mut meta = self.meta.lock();
        drop(pool);
        if let Some(supported) = modes {
            meta.supportsPlan = supported;
        }
        if let Ok(acc) = account {
            let (authed, tier, authMethod) = parseAccountInfo(&acc);
            meta.nativeAuthenticated = authed;
            meta.tier = tier;
            meta.authMethod = authMethod;
        }

        // 配置与目录共同确定实际模型，只刷新其中一项会把自定义模型换成内置默认值。
        if (models.is_ok() && config.is_ok()) || meta.nativeModels.is_empty() {
            let config = config
                .as_ref()
                .map(|cfg| &cfg["config"])
                .unwrap_or(&Value::Null);
            meta.nativeModels = parseModelList(models.as_ref().unwrap_or(&Value::Null), config);
        }
        if let Ok(cfg) = config {
            let config = &cfg["config"];
            if let Some(mp) = config["model_provider"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                meta.nativeProviderId = mp.to_owned();
                meta.nativeProviderLabel = if mp == "openai" {
                    "Codex".to_owned()
                } else {
                    format!("Codex · {mp}")
                };
            }
            meta.configDefaultModel = config["model"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let mut providers = vec![meta.nativeProviderId.clone(), "openai".to_owned(), "coda".to_owned()];
            if let Some(obj) = config["model_providers"].as_object() {
                for k in obj.keys() {
                    if !providers.contains(k) {
                        providers.push(k.clone());
                    }
                }
            }
            providers.sort();
            providers.dedup();
            meta.knownProviders = providers;
        }
    }

    async fn refreshNative(self: &Arc<Self>, directory: Option<&str>) -> Result<(), AcpError> {
        let (conn, justCreated) = self.ensureConnectionInner(Lane::Native, directory).await?;
        if !justCreated {
            self.refreshNativeMetadata(&conn).await;
        }
        Ok(())
    }

    pub async fn status(self: &Arc<Self>, probeConnect: bool) -> AcpStatusResponse {
        if !probeConnect {
            let _ = self.probeBinary().await;
            return self.buildStatus(self.hasAnyAlive());
        }
        let (_, native) = tokio::join!(self.refreshCodaCatalog(""), self.refreshNative(None));
        // 启动或握手没成功时把原因写进状态，界面据此提示（探测成功会先清掉旧错误）。
        if let Err(err) = &native {
            let mut meta = self.meta.lock();
            meta.lastError = Some(err.message.clone());
            meta.lastErrorCode = err.code.map(str::to_owned);
        }
        let status = self.buildStatus(self.hasAnyAlive());
        if native.is_ok() {
            self.broadcast(AcpStreamEvent::Status { status: status.clone() });
        }
        status
    }

    pub async fn updateSettings(
        self: &Arc<Self>,
        patch: AcpSettingsUpdateRequest,
    ) -> Result<AcpStatusResponse, AcpError> {
        let restart = {
            let mut cur = self.settings.lock();
            let before = cur.clone();
            if let Some(path) = patch.path {
                cur.path = path.trim().to_owned();
            }
            if let Some(preset) = patch.preset {
                let p = preset.trim();
                if p.is_empty() || (isValidPreset(p) && p != fullAccessPreset) {
                    cur.preset = p.to_owned();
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
            if *cur != before {
                saveSettings(&self.harnessDir, &cur)?;
            }
            cur.path != before.path
        };

        if restart {
            self.disconnectAll().await;
            let _ = self.probeBinary().await;
        }
        let status = self.buildStatus(self.hasAnyAlive());
        self.broadcast(AcpStreamEvent::Status {
            status: status.clone(),
        });
        Ok(status)
    }

    pub async fn authenticate(
        self: &Arc<Self>,
        req: AcpAuthRequest,
    ) -> Result<AcpAuthResponse, AcpError> {
        let methodId = req.methodId.trim();
        let loginParam = match methodId {
            "chatgpt" => json!({ "type": "chatgpt" }),
            "chatgptDeviceCode" => json!({ "type": "chatgptDeviceCode" }),
            _ => {
                return Err(AcpError::bad(
                    "ACP_AUTH_METHOD_UNSUPPORTED",
                    format!("Codex 不支持认证方式：{methodId}"),
                ));
            }
        };
        let conn = self.ensureConnection(Lane::Native, None).await?;
        let res = conn
            .request("account/login/start", loginParam, Some(rpcTimeout))
            .await
            .map_err(|err| mapRpcError("ACP_AUTH_FAILED", err))?;

        let authUrl = res["authUrl"].as_str().map(str::to_owned);
        let userCode = res["userCode"].as_str().map(str::to_owned);
        let verificationUrl = res["verificationUrl"].as_str().map(str::to_owned);

        let status = self.buildStatus(true);
        Ok(AcpAuthResponse {
            ok: status.authState == AcpAuthState::Authenticated && authUrl.is_none() && userCode.is_none(),
            status,
            authUrl,
            userCode,
            verificationUrl,
        })
    }

    pub async fn logout(self: &Arc<Self>) -> Result<AcpStatusResponse, AcpError> {
        let conn = self.ensureConnection(Lane::Native, None).await?;
        conn.request("account/logout", json!({}), Some(rpcTimeout))
            .await
            .map_err(|err| mapRpcError("ACP_LOGOUT_FAILED", err))?;
        *self.usageCache.lock() = None;
        self.refreshNativeMetadata(&conn).await;
        let status = self.buildStatus(self.hasAnyAlive());
        self.broadcast(AcpStreamEvent::Status {
            status: status.clone(),
        });
        self.broadcastAllSessionConfigs();
        Ok(status)
    }

    pub async fn usage(self: &Arc<Self>, force: bool) -> Result<AccountQuota, AcpError> {
        if !force
            && let Some((at, quota)) = self.usageCache.lock().clone()
            && at.elapsed() < usageCacheTtl
        {
            let mut cached = quota;
            cached.cached = true;
            return Ok(cached);
        }
        let conn = self.ensureConnection(Lane::Native, None).await?;
        let (authed, tier, authMethod) = {
            let meta = self.meta.lock();
            (
                meta.nativeAuthenticated,
                meta.tier.as_ref().map(|t| t.name.clone()),
                meta.authMethod.clone(),
            )
        };
        if !authed {
            return Err(AcpError::authRequired(
                "尚未登录 Codex / ChatGPT 账号，请先完成后查看额度",
            ));
        }
        let resp = conn
            .request("account/rateLimits/read", json!({}), Some(rpcTimeout))
            .await
            .map_err(|err| mapRpcError("ACP_USAGE_FAILED", err))?;
        let quota = parseRateLimitsQuota(&resp, tier, authMethod);
        *self.usageCache.lock() = Some((Instant::now(), quota.clone()));
        Ok(quota)
    }

    pub async fn listSessions(
        self: &Arc<Self>,
        req: AcpListSessionsRequest,
    ) -> Result<AcpListSessionsResponse, AcpError> {
        let canonical = validateCodingDirectory(&req.directory).map_err(mapDirError)?;
        let dirStr = canonical.to_string_lossy().into_owned();
        // `thread/list` 按 `cwd` 过滤，任一原生进程都能列任意工程：复用已有连接，不为每个工程各起一个常驻进程。
        let conn = self.ensureConnection(Lane::Native, None).await?;
        let providers = self.meta.lock().knownProviders.clone();
        let limit = req.limit.unwrap_or(100).clamp(1, 200);

        let params = json!({
            "cwd": dirStr,
            "archived": false,
            "modelProviders": providers,
            "limit": limit.saturating_add(20),
            "sortKey": "updated_at",
        });
        let listRes = match conn.request("thread/list", params.clone(), Some(rpcTimeout)).await {
            Ok(v) => v,
            // 复用的控制连接可能在工程连接就绪时被退休、请求途中断开：换到当前存活的原生连接再列一次
            Err(_) if conn.isClosed() => self
                .ensureConnection(Lane::Native, None)
                .await?
                .request("thread/list", params, Some(rpcTimeout))
                .await
                .map_err(|err| mapRpcError("ACP_LIST_FAILED", err))?,
            Err(err) => return Err(mapRpcError("ACP_LIST_FAILED", err)),
        };

        let hidden = self.hiddenSessions.lock().clone();
        let aliases = self.threadToSession.lock().clone();
        // 列表只快照当前工程的可读摘要，避免复制其他工程、完整回放、工具输出与图片。
        let mut byId: HashMap<String, AcpSessionSummary> = self
            .sessions
            .lock()
            .values()
            .filter(|s| {
                (s.running || !s.messages.is_empty())
                    && pathsEqual(&s.directory, &dirStr)
                    && !hidden.contains(&s.sessionId)
                    && !s.threadId.as_ref().is_some_and(|id| hidden.contains(id))
            })
            .map(|s| {
                let summary = AcpSessionSummary {
                    sessionId: s.sessionId.clone(),
                    cwd: s.directory.clone(),
                    title: if s.title.is_empty() {
                        "Codex 会话".to_owned()
                    } else {
                        s.title.clone()
                    },
                    updatedAt: s.updatedAt.clone(),
                    running: s.running,
                    background: false,
                };
                (s.sessionId.clone(), summary)
            })
            .collect();
        for item in listRes["data"].as_array().into_iter().flatten() {
            let Some(threadId) = item["id"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            // 跳过子代理线程（有 parentThreadId 或 agentRole）。
            if item["parentThreadId"].is_string() || item["agentRole"].is_string() {
                continue;
            }
            let sessionId = aliases
                .get(threadId)
                .cloned()
                .unwrap_or_else(|| threadId.to_owned());
            if hidden.contains(&sessionId) || hidden.contains(threadId) {
                continue;
            }
            let preview = item["preview"].as_str().unwrap_or("").trim();
            let name = item["name"].as_str().unwrap_or("").trim();
            let active = byId.get(&sessionId);
            // 过滤无可读内容的空线程（仍在运行或内存已有消息的除外）。
            if preview.is_empty() && name.is_empty() && active.is_none() {
                continue;
            }
            let title = if !name.is_empty() {
                name.to_owned()
            } else if !preview.is_empty() {
                preview.chars().take(80).collect()
            } else {
                active
                    .map(|s| s.title.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Codex 会话".to_owned())
            };
            let updatedAt = item["updatedAt"]
                .as_i64()
                .map(unixSecToRfc3339)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| active.map(|s| s.updatedAt.clone()).unwrap_or_default());
            let running = active.is_some_and(|s| s.running);
            byId.insert(
                sessionId.clone(),
                AcpSessionSummary {
                    sessionId,
                    cwd: item["cwd"].as_str().unwrap_or(&dirStr).to_owned(),
                    title,
                    updatedAt,
                    running,
                    background: false,
                },
            );
        }

        let mut sessions: Vec<AcpSessionSummary> = byId.into_values().collect();
        sessions.sort_unstable_by(|a, b| {
            b.updatedAt.cmp(&a.updatedAt).then_with(|| a.sessionId.cmp(&b.sessionId))
        });
        let hasMore = sessions.len() > limit || listRes["nextCursor"].is_string();
        sessions.truncate(limit);

        Ok(AcpListSessionsResponse { sessions, hasMore })
    }

    async fn sessionSource(
        self: &Arc<Self>,
        directory: &str,
    ) -> Result<(CodexCodaCatalog, Arc<AcpConnection>), AcpError> {
        if let Some(lane) = self.botLane {
            // 桥接进程注册时已取得目录，不再先启动原生进程、再取第二份目录。
            let conn = self.ensureConnection(lane, Some(directory)).await?;
            return Ok((self.meta.lock().codaCatalog.clone(), conn));
        }
        let (catalog, conn) = tokio::join!(
            self.refreshCodaCatalog(directory),
            self.ensureConnection(Lane::Native, Some(directory)),
        );
        Ok((catalog, conn?))
    }

    async fn sessionSkills(&self, conn: &AcpConnection, directory: &str) -> Arc<[CodexSkill]> {
        if self.botLane.is_some() {
            return Arc::default();
        }
        loadSkills(conn, directory, false).await
    }

    pub async fn createSession(
        self: &Arc<Self>,
        req: AcpCreateSessionRequest,
    ) -> Result<AcpSessionDetail, AcpError> {
        let canonical = validateCodingDirectory(&req.directory).map_err(mapDirError)?;
        let dirStr = canonical.to_string_lossy().into_owned();

        let (codaCatalog, conn) = self.sessionSource(&dirStr).await?;
        let skills = self.sessionSkills(&conn, &dirStr).await;

        let meta = self.meta.lock().clone();
        let defaultModel = pickDefaultModel(
            &meta.nativeModels,
            meta.nativeAuthenticated,
            &codaCatalog,
            meta.configDefaultModel.as_deref(),
        );
        let defaultEffort = defaultEffortForModel(&meta.nativeModels, &codaCatalog, &defaultModel)
            .unwrap_or_default();
        let rememberedPreset = {
            let p = self.settings.lock().preset.clone();
            if isValidPreset(&p) && p != fullAccessPreset {
                p
            } else {
                defaultPreset.to_owned()
            }
        };

        // 延迟草稿：尚未发送首条消息前不调 `thread/start`，避免在 `~/.codex/sessions` 留下空线程，
        // 同时允许用户在发送前自由切换 Coda 模型与 Codex 原生模型。
        let sessionId = format!("draft-{}", Uuid::new_v4().simple());
        let state = SessionState {
            sessionId: sessionId.clone(),
            threadId: None,
            directory: dirStr,
            title: String::new(),
            running: false,
            starting: false,
            activeTurnId: None,
            goalActive: false,
            startedAtMs: None,
            lane: None,
            conn: None,
            modelValue: defaultModel,
            effortValue: defaultEffort,
            preset: rememberedPreset,
            skills,
            collaborationMode: None,
            messages: Vec::new(),
            streamedTextItems: HashSet::new(),
            streamedReasoningItems: HashSet::new(),
            pendingTurnError: None,
            usage: None,
            contextUsage: None,
            plan: Vec::new(),
            focus: None,
            stopReason: None,
            writerBusy: false,
            toolkitGrant: None,
            browserSessionId: None,
            updatedAt: unixSecToRfc3339(nowSecs()),
        };

        let detail = state.toDetail(&meta, self.hasModelHost(), Vec::new(), Vec::new());
        self.sessions.lock().insert(sessionId, state);
        Ok(detail)
    }

    pub async fn openSession(
        self: &Arc<Self>,
        req: AcpOpenSessionRequest,
    ) -> Result<AcpSessionDetail, AcpError> {
        let sessionId = req.sessionId.trim();
        if sessionId.is_empty() {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "无效的会话 ID"));
        }
        let canonical = validateCodingDirectory(&req.directory).map_err(mapDirError)?;
        let dirStr = canonical.to_string_lossy().into_owned();

        let loadLock = self.sessionLoadLocks.get(sessionId);
        let _loadGuard = loadLock.lock().await;
        // 活跃会话只在生成详情时复制一次消息，断连会话只取真实线程 ID。
        let threadId = {
            let sessions = self.sessions.lock();
            if let Some(existing) = sessions.get(sessionId) {
                if !pathsEqual(&existing.directory, &dirStr) {
                    return Err(AcpError::bad("ACP_SESSION_INVALID", "该 Codex 会话不属于当前工程"));
                }
                if existing.threadId.is_none()
                    || existing.conn.as_ref().is_some_and(|c| !c.isClosed())
                {
                    let meta = self.meta.lock().clone();
                    let (perms, elicits) = self.pendingForSession(sessionId);
                    return Ok(existing.toDetail(&meta, self.hasModelHost(), perms, elicits));
                }
                existing.threadId.clone().unwrap_or_else(|| sessionId.to_owned())
            } else {
                sessionId.to_owned()
            }
        };

        let (codaCatalog, source) = self.sessionSource(&dirStr).await?;
        // 先确认所属工程和通道。只有 Harness 的历史面板需要回放消息。
        let readRes = source
            .request(
                "thread/read",
                json!({ "threadId": threadId, "includeTurns": false }),
                Some(rpcTimeout),
            )
            .await
            .map_err(|err| mapRpcError("ACP_OPEN_FAILED", err))?;

        let thread = &readRes["thread"];
        let matchesWorkspace = |item: &Value| item["id"] == threadId && item["cwd"].as_str().is_some_and(|cwd| {
            pathsEqual(cwd, &dirStr)
                || validateCodingDirectory(cwd).is_ok_and(|dir| dir == canonical)
        });
        if !matchesWorkspace(thread) {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "该 Codex 会话不属于当前工程"));
        }
        let modelProvider = thread["modelProvider"].as_str().unwrap_or("openai");
        let threadModel = thread["model"].as_str().unwrap_or("");
        let lane = if modelProvider == "coda" {
            Lane::Coda
        } else {
            Lane::Native
        };

        let targetConn = self.ensureConnection(lane, Some(&dirStr)).await?;
        let (grantId, mcpServers) = self.issueToolkits(&dirStr);
        let rememberedPreset = {
            let p = self.settings.lock().preset.clone();
            if isValidPreset(&p) && p != fullAccessPreset {
                p
            } else {
                defaultPreset.to_owned()
            }
        };
        let (sandbox, approvalPolicy, _) = presetToCodexPolicy(&rememberedPreset);
        let mut resumeParams = json!({
            "threadId": threadId,
            "cwd": dirStr,
            "sandbox": sandbox,
            "approvalPolicy": approvalPolicy,
        });
        if self.botLane.is_some() {
            resumeParams["excludeTurns"] = json!(true);
        }
        if let Some(mcpVal) = buildMcpServersConfig(&mcpServers) {
            resumeParams["config"] = json!({ "mcp_servers": mcpVal });
        }

        let (resumeRes, conn, grantId) = match targetConn
            .request("thread/resume", resumeParams, Some(rpcTimeout))
            .await
        {
            Ok(v) => (v, Some(targetConn), grantId),
            Err(err) => {
                self.revokeGrant(grantId.as_deref());
                if err.code != -32600
                    || err.message != format!("thread {threadId} already has an active writer")
                {
                    return Err(mapRpcError("ACP_OPEN_FAILED", err));
                }
                if self.botLane.is_some() {
                    return Err(AcpError::conflict("ACP_TURN_RUNNING", "Codex 线程仍在使用中，请稍后发送"));
                }
                // 其他进程仍持有写锁。只取快照，不关联写连接或工具授权。
                let snapshot = source
                    .request(
                        "thread/read",
                        json!({ "threadId": threadId, "includeTurns": true }),
                        Some(rpcTimeout),
                    )
                    .await
                    .map_err(|err| mapRpcError("ACP_OPEN_FAILED", err))?;
                if !matchesWorkspace(&snapshot["thread"]) {
                    return Err(AcpError::bad("ACP_SESSION_INVALID", "该 Codex 会话不属于当前工程"));
                }
                (snapshot, None, None)
            }
        };

        let collaborationMode = (resumeRes["collaborationMode"]["mode"] == "plan").then_some("plan");
        if self.botLane.is_some() && collaborationMode.is_some() {
            // 桥接不启动原生账号进程，只有实际恢复出计划模式才需向本通道确认支持情况。
            if lane == Lane::Coda {
                let supported = Self::planSupport(&source).await.unwrap_or(false);
                self.meta.lock().supportsPlan = supported;
            }
            if !self.meta.lock().supportsPlan {
                self.revokeGrant(grantId.as_deref());
                return Err(AcpError::conflict("ACP_CONFIG_FAILED", "当前 Codex 未提供计划模式，请检查 CLI 版本"));
            }
        }
        let skills = self.sessionSkills(&source, &dirStr).await;
        let messages = if self.botLane.is_some() {
            Vec::new()
        } else {
            replayTurns(resumeRes["thread"]["turns"].as_array().map(Vec::as_slice).unwrap_or(&[]))
        };
        let title = thread["name"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                thread["preview"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("")
            .chars()
            .take(80)
            .collect::<String>();

        let resumedModel = resumeRes["model"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(threadModel);
        let modelValue = if !resumedModel.is_empty() {
            if lane == Lane::Coda {
                let route = if resumedModel.starts_with("custom:") {
                    "coda-custom"
                } else {
                    "coda"
                };
                super::mapper::encodeModelValue(route, resumedModel)
            } else {
                super::mapper::encodeModelValue("codex", resumedModel)
            }
        } else {
            let meta = self.meta.lock();
            pickDefaultModelForLane(
                &meta.nativeModels,
                meta.nativeAuthenticated,
                &codaCatalog,
                meta.configDefaultModel.as_deref(),
                lane == Lane::Coda,
            )
        };
        let effortValue = resumeRes["reasoningEffort"]
            .as_str()
            .or_else(|| thread["reasoningEffort"].as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| {
                let meta = self.meta.lock();
                defaultEffortForModel(&meta.nativeModels, &codaCatalog, &modelValue)
            })
            .unwrap_or_default();
        let updatedAt = thread["updatedAt"]
            .as_i64()
            .map(unixSecToRfc3339)
            .unwrap_or_else(|| unixSecToRfc3339(nowSecs()));

        // 若旧会话此前有 grant，先吊销旧 grant。
        let oldGrant = self
            .sessions
            .lock()
            .get(sessionId)
            .and_then(|s| s.toolkitGrant.clone());
        self.revokeGrant(oldGrant.as_deref());

        let state = SessionState {
            sessionId: sessionId.to_owned(),
            threadId: Some(threadId.clone()),
            directory: dirStr,
            title,
            running: false,
            starting: false,
            activeTurnId: None,
            goalActive: false,
            startedAtMs: None,
            lane: Some(lane),
            writerBusy: conn.is_none(),
            conn,
            modelValue,
            effortValue,
            preset: rememberedPreset,
            skills,
            collaborationMode,
            messages,
            streamedTextItems: HashSet::new(),
            streamedReasoningItems: HashSet::new(),
            pendingTurnError: None,
            usage: None,
            contextUsage: None,
            plan: Vec::new(),
            focus: None,
            stopReason: None,
            toolkitGrant: grantId,
            browserSessionId: None,
            updatedAt,
        };

        let meta = self.meta.lock().clone();
        let detail = state.toDetail(&meta, self.hasModelHost(), Vec::new(), Vec::new());
        self.threadToSession
            .lock()
            .insert(threadId.clone(), sessionId.to_owned());
        self.sessions.lock().insert(sessionId.to_owned(), state);
        let unhid = {
            let mut hidden = self.hiddenSessions.lock();
            let a = hidden.remove(sessionId);
            let b = hidden.remove(&threadId);
            a || b
        };
        if unhid {
            let hidden = self.hiddenSessions.lock().clone();
            let _ = saveHiddenSessions(&self.harnessDir, &hidden);
        }
        Ok(detail)
    }

    pub async fn closeSession(
        self: &Arc<Self>,
        req: AcpCloseSessionRequest,
    ) -> Result<(), AcpError> {
        let sessionId = req.sessionId.trim();
        if sessionId.is_empty() {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "无效的会话 ID"));
        }
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let _loadGuard = loadLock.lock().await;
        self.pauseGoal(sessionId, "user").await?;
        let removed = self.sessions.lock().remove(sessionId);
        let persistedTid = removed.as_ref().and_then(|s| s.threadId.clone());
        let threadId = persistedTid
            .clone()
            .unwrap_or_else(|| sessionId.to_owned());
        self.threadToSession.lock().remove(&threadId);

        if let Some(sess) = &removed {
            self.revokeGrant(sess.toolkitGrant.as_deref());
            if let (Some(conn), Some(tid)) = (&sess.conn, &sess.threadId)
                && !conn.isClosed()
            {
                let _ = conn
                    .request(
                        "thread/unsubscribe",
                        json!({ "threadId": tid }),
                        Some(Duration::from_secs(5)),
                    )
                    .await;
            }
        }
        self.cancelPendingForSession(sessionId);
        if persistedTid.is_some() || !sessionId.starts_with("draft-") {
            let hidden = {
                let mut h = self.hiddenSessions.lock();
                if !sessionId.starts_with("draft-") {
                    h.insert(sessionId.to_owned());
                }
                h.insert(threadId);
                h.clone()
            };
            let _ = saveHiddenSessions(&self.harnessDir, &hidden);
        }
        Ok(())
    }

    /// 由权限切换和目标启动共用的会话锁保护。原生自动回合不经过 startTurn，
    /// 必须先暂停并中断旧权限回合，再确认 CLI 已更新后续回合的沙盒。
    async fn syncPreset(self: &Arc<Self>, sid: &str, preset: &str) -> Result<(), AcpError> {
        if !isValidPreset(preset) {
            return Err(AcpError::bad("ACP_CONFIG_FAILED", "无效的权限预设"));
        }
        let binding = {
            let sessions = self.sessions.lock();
            let sess = sessions.get(sid).ok_or_else(|| {
                AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话")
            })?;
            if sess.preset == preset {
                return Ok(());
            }
            sess.conn.clone().zip(sess.threadId.clone()).map(|(conn, id)| {
                (conn, id, sess.goalActive, sess.preset == fullAccessPreset && sess.running)
            })
        };
        let Some((conn, id, goalActive, revokeRunning)) = binding else {
            return Ok(());
        };
        if conn.isClosed() {
            return Ok(());
        }
        if goalActive || revokeRunning {
            self.cancelSession(sid).await?;
        }
        let (_, approval, sandbox) = presetToCodexPolicy(preset);
        let result = conn.request(
            "thread/settings/update",
            json!({ "threadId": id, "approvalPolicy": approval, "sandboxPolicy": sandbox }),
            Some(rpcTimeout),
        ).await;
        match result {
            Ok(_) => Ok(()),
            // 未提供此方法的旧版本也不能经本面板启动原生目标，普通回合仍逐次传递权限。
            Err(e) if e.code == -32601 && !goalActive => Ok(()),
            Err(e) => Err(mapRpcError("ACP_CONFIG_FAILED", e)),
        }
    }

    pub async fn setConfigOption(
        self: &Arc<Self>,
        sessionId: &str,
        req: AcpSetConfigRequest,
    ) -> Result<AcpSetConfigResponse, AcpError> {
        let configId = req.configId.trim();
        let value = req.value.trim();
        let _permissionGuard = if configId == "mode" {
            let guard = self.sessionLoadLocks.get(sessionId).lock_owned().await;
            self.syncPreset(sessionId, value).await?;
            Some(guard)
        } else {
            None
        };
        let meta = self.meta.lock().clone();

        let options = {
            let mut sessions = self.sessions.lock();
            let sess = sessions
                .get_mut(sessionId)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话"))?;
            match configId {
                "model" => {
                    let Some((route, _)) = decodeModelValue(value) else {
                        return Err(AcpError::bad("ACP_CONFIG_FAILED", "无效的模型选项"));
                    };
                    let targetLane = if isCodaRoute(&route) {
                        Lane::Coda
                    } else {
                        Lane::Native
                    };
                    if let Some(boundLane) = sess.lane
                        && boundLane != targetLane
                    {
                        return Err(AcpError::bad(
                            "ACP_CONFIG_FAILED",
                            "已开始的 Codex 会话不能在「Codex 自带」与「Coda 模型」之间跨通道切换，请新建对话后再选",
                        ));
                    }
                    sess.modelValue = value.to_owned();
                    let efforts = effortChoicesForModel(&meta.nativeModels, &meta.codaCatalog, value);
                    if !efforts.iter().any(|c| c.value == sess.effortValue) {
                        sess.effortValue =
                            defaultEffortForModel(&meta.nativeModels, &meta.codaCatalog, value)
                                .or_else(|| efforts.first().map(|c| c.value.clone()))
                                .unwrap_or_default();
                    }
                }
                "reasoning_effort" | "thought_level" => {
                    sess.effortValue = value.to_owned();
                }
                "collaborationMode"
                    if meta.supportsPlan || sess.collaborationMode == Some("plan") =>
                {
                    if sess.running || sess.starting {
                        return Err(AcpError::conflict(
                            "ACP_TURN_RUNNING",
                            "请等待当前回合结束后再切换协作模式",
                        ));
                    }
                    sess.collaborationMode = match value {
                        "default" => meta.supportsPlan.then_some("default"),
                        "plan" if meta.supportsPlan => Some("plan"),
                        _ => return Err(AcpError::bad("ACP_CONFIG_FAILED", "无效的协作模式")),
                    };
                }
                "mode" => sess.preset = value.to_owned(),
                _ => {
                    return Err(AcpError::bad("ACP_CONFIG_FAILED", "不支持的配置项"));
                }
            }
            sess.buildConfigOptions(&meta)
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
            router: Some(buildRouterStatus(&meta.codaCatalog, self.hasModelHost())),
            browserSessionId: None,
        });

        Ok(AcpSetConfigResponse {
            configOptions: options,
        })
    }

    pub fn refreshModels(self: &Arc<Self>, sessionId: &str) -> Result<(), AcpError> {
        let dir = {
            let sessions = self.sessions.lock();
            let sess = sessions
                .get(sessionId)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话"))?;
            sess.directory.clone()
        };
        let hub = self.clone();
        tokio::spawn(async move {
            let _ = tokio::join!(hub.refreshCodaCatalog(&dir), hub.refreshNative(Some(&dir)));
            let hasConn = hub.hasAnyAlive();
            hub.broadcast(AcpStreamEvent::Status {
                status: hub.buildStatus(hasConn),
            });
            hub.broadcastAllSessionConfigs();
        });
        Ok(())
    }

    pub async fn forkSession(
        self: &Arc<Self>,
        sessionId: &str,
    ) -> Result<AcpSessionDetail, AcpError> {
        let (threadId, dirStr, lane, modelValue, effortValue, preset, skills, collaborationMode) = {
            let sessions = self.sessions.lock();
            let sess = sessions
                .get(sessionId)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话"))?;
            let tid = sess
                .threadId
                .clone()
                .ok_or_else(|| AcpError::bad("ACP_FORK_FAILED", "空草稿无法分叉"))?;
            let lane = sess.lane.unwrap_or(Lane::Native);
            (
                tid,
                sess.directory.clone(),
                lane,
                sess.modelValue.clone(),
                sess.effortValue.clone(),
                sess.preset.clone(),
                sess.skills.clone(),
                sess.collaborationMode,
            )
        };

        // 分叉会话不继承「完全访问」，退回记住的非完全访问预设。
        let forkPreset = if preset == fullAccessPreset {
            let p = self.settings.lock().preset.clone();
            if isValidPreset(&p) && p != fullAccessPreset {
                p
            } else {
                defaultPreset.to_owned()
            }
        } else {
            preset
        };

        let conn = self.ensureConnection(lane, Some(&dirStr)).await?;
        let (grantId, mcpServers) = self.issueToolkits(&dirStr);
        let (sandbox, approvalPolicy, _) = presetToCodexPolicy(&forkPreset);
        let mut params = json!({
            "threadId": threadId,
            "cwd": dirStr,
            "sandbox": sandbox,
            "approvalPolicy": approvalPolicy,
        });
        if let Some(mcpVal) = buildMcpServersConfig(&mcpServers) {
            params["config"] = json!({ "mcp_servers": mcpVal });
        }
        let forkRes = match conn.request("thread/fork", params, Some(rpcTimeout)).await {
            Ok(v) => v,
            Err(err) => {
                self.revokeGrant(grantId.as_deref());
                return Err(mapRpcError("ACP_FORK_FAILED", err));
            }
        };

        let newThreadId = forkRes["thread"]["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                self.revokeGrant(grantId.as_deref());
                AcpError::badGateway("ACP_BAD_RESPONSE", "Codex thread/fork 未返回新会话 ID")
            })?
            .to_owned();

        // thread/fork 已包含历史，旧版未返回 turns 时才回读。
        let messages = if let Some(turns) = forkRes["thread"]["turns"].as_array() {
            replayTurns(turns)
        } else {
            match conn
                .request(
                    "thread/read",
                    json!({ "threadId": newThreadId, "includeTurns": true }),
                    Some(rpcTimeout),
                )
                .await
            {
                Ok(r) => replayTurns(r["thread"]["turns"].as_array().map(Vec::as_slice).unwrap_or(&[])),
                Err(_) => self.sessions.lock().get(sessionId).map(|s| s.messages.clone()).unwrap_or_default(),
            }
        };

        let title = forkRes["thread"]["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| forkRes["thread"]["preview"].as_str())
            .unwrap_or("分叉会话")
            .chars()
            .take(80)
            .collect();

        let state = SessionState {
            sessionId: newThreadId.clone(),
            threadId: Some(newThreadId.clone()),
            directory: dirStr,
            title,
            running: false,
            starting: false,
            activeTurnId: None,
            goalActive: false,
            startedAtMs: None,
            lane: Some(lane),
            conn: Some(conn),
            modelValue,
            effortValue,
            preset: forkPreset,
            skills,
            collaborationMode,
            messages,
            streamedTextItems: HashSet::new(),
            streamedReasoningItems: HashSet::new(),
            pendingTurnError: None,
            usage: None,
            contextUsage: None,
            plan: Vec::new(),
            focus: None,
            writerBusy: false,
            stopReason: None,
            toolkitGrant: grantId,
            browserSessionId: None,
            updatedAt: unixSecToRfc3339(nowSecs()),
        };

        let meta = self.meta.lock().clone();
        let detail = state.toDetail(&meta, self.hasModelHost(), Vec::new(), Vec::new());
        self.threadToSession
            .lock()
            .insert(newThreadId.clone(), newThreadId.clone());
        self.sessions.lock().insert(newThreadId, state);
        Ok(detail)
    }

    pub async fn promptSession(
        self: &Arc<Self>,
        sessionId: &str,
        req: AcpPromptRequest,
    ) -> Result<AcpPromptResponse, AcpError> {
        self.startTurn(sessionId, req, None).await
    }

    async fn startTurn(
        self: &Arc<Self>,
        sessionId: &str,
        req: AcpPromptRequest,
        native: Option<actions::NativeTurn>,
    ) -> Result<AcpPromptResponse, AcpError> {
        let trimmedText = req.text.trim();
        if trimmedText.is_empty() && req.attachments.is_empty() {
            return Err(AcpError::bad("ACP_EMPTY_PROMPT", "消息内容不能为空"));
        }

        // 重连补做的 resume 不能与打开或关闭交错；连点发送仍立即返回冲突。
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let loadGuard = loadLock.try_lock().map_err(|_| {
            AcpError::conflict("ACP_TURN_RUNNING", "会话正在加载或关闭，请稍候")
        })?;
        struct StartingGuard {
            hub: Arc<CodexHub>,
            sessionId: String,
        }
        impl Drop for StartingGuard {
            fn drop(&mut self) {
                if let Some(sess) = self.hub.sessions.lock().get_mut(&self.sessionId) {
                    sess.starting = false;
                }
            }
        }

        let (
            dirStr,
            existingThread,
            existingTurn,
            existingConn,
            modelValue,
            effortValue,
            preset,
            collaborationMode,
            skills,
            _startGuard,
        ) = {
            let mut sessions = self.sessions.lock();
            let sess = sessions
                .get_mut(sessionId)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话"))?;
            if sess.writerBusy {
                return Err(AcpError::conflict("ACP_OPEN_FAILED", "请先重新连接被占用的 Codex 会话"));
            }
            if native.is_some() && (sess.running || sess.goalActive || sess.activeTurnId.is_some()) {
                return Err(AcpError::conflict("ACP_TURN_RUNNING", "请等待当前回合结束"));
            }
            if matches!(native, Some(actions::NativeTurn::Compact)) && sess.threadId.is_none() {
                return Err(AcpError::bad("ACP_SESSION_INVALID", "空草稿无需压缩"));
            }
            if sess.starting || (sess.running && sess.activeTurnId.is_none()) {
                return Err(AcpError::conflict(
                    "ACP_TURN_RUNNING",
                    "上一条消息正在启动，请稍候",
                ));
            }
            let guard = if sess.activeTurnId.is_none() {
                sess.starting = true;
                Some(StartingGuard {
                    hub: self.clone(),
                    sessionId: sessionId.to_owned(),
                })
            } else {
                None
            };
            (
                sess.directory.clone(),
                sess.threadId.clone(),
                sess.activeTurnId.clone(),
                sess.conn.clone(),
                sess.modelValue.clone(),
                sess.effortValue.clone(),
                sess.preset.clone(),
                sess.collaborationMode,
                skillInputs(&req.text, &sess.skills),
                guard,
            )
        };

        let Some((route, modelId)) = decodeModelValue(&modelValue) else {
            return Err(AcpError::bad(
                "ACP_CONFIG_FAILED",
                "请先选择一个可用的模型再发送消息",
            ));
        };
        let targetLane = if isCodaRoute(&route) {
            Lane::Coda
        } else {
            Lane::Native
        };

        if req.attachments.iter().any(|att| matches!(att, AcpPromptAttachment::Audio { .. }))
            && (targetLane != Lane::Native || !self.meta.lock().nativeModels.iter().any(|m| m.audio && m.model == modelId))
        {
            return Err(AcpError::bad("ATTACHMENT_INVALID", "当前模型未声明支持音频输入"));
        }
        // 构建用户输入块与前端气泡展示附件。
        let (mut inputBlocks, displayAttachments) =
            buildCodexInputs(&dirStr, &req.text, &req.attachments)?;

        // 已有线程若旧进程退出或重置，先在新进程上重签工具包并 thread/resume；
        // 延迟草稿首次发送则按所选模型通道 thread/start 并注入工具包。
        let conn = self.ensureConnection(targetLane, Some(&dirStr)).await?;
        // Bot 没有技能面板，只在实际输入以 $技能 开头时解析当前目录。
        if self.botLane.is_some() && trimmedText.starts_with('$') {
            let available = loadSkills(&conn, &dirStr, false).await;
            inputBlocks.extend(skillInputs(&req.text, &available));
        } else {
            inputBlocks.extend(skills);
        }
        if collaborationMode == Some("plan") && !self.meta.lock().supportsPlan {
            return Err(AcpError::unsupported(
                "当前 Codex 未提供计划模式，请检查 CLI 版本或切回默认模式",
            ));
        }
        let threadId = if let Some(tid) = existingThread {
            let sameLiveConn = existingConn
                .as_ref()
                .is_some_and(|c| !c.isClosed() && Arc::ptr_eq(c, &conn));
            if !sameLiveConn {
                let (grantId, mcpServers) = self.issueToolkits(&dirStr);
                let (sandbox, approvalPolicy, _) = presetToCodexPolicy(&preset);
                let mut resumeParams = json!({
                    "threadId": tid,
                    "excludeTurns": true,
                    "cwd": dirStr,
                    "sandbox": sandbox,
                    "approvalPolicy": approvalPolicy,
                });
                if let Some(mcpVal) = buildMcpServersConfig(&mcpServers) {
                    resumeParams["config"] = json!({ "mcp_servers": mcpVal });
                }
                if let Err(err) = conn.request("thread/resume", resumeParams, Some(rpcTimeout)).await {
                    self.revokeGrant(grantId.as_deref());
                    return Err(mapRpcError("ACP_OPEN_FAILED", err));
                }
                let oldGrant = {
                    let mut sessions = self.sessions.lock();
                    if let Some(sess) = sessions.get_mut(sessionId) {
                        sess.lane = Some(targetLane);
                        sess.conn = Some(conn.clone());
                        let prev = sess.toolkitGrant.take();
                        sess.toolkitGrant = grantId;
                        Ok(prev)
                    } else {
                        Err(grantId)
                    }
                };
                match oldGrant {
                    Ok(prev) => self.revokeGrant(prev.as_deref()),
                    Err(orphanedGrant) => {
                        self.revokeGrant(orphanedGrant.as_deref());
                        let _ = conn
                            .request(
                                "thread/unsubscribe",
                                json!({ "threadId": tid }),
                                Some(Duration::from_secs(5)),
                            )
                            .await;
                        return Err(AcpError::notFound("ACP_SESSION_NOT_FOUND", "该 Codex 会话已关闭"));
                    }
                }
            }
            tid
        } else {
            let (grantId, mcpServers) = self.issueToolkits(&dirStr);
            let (sandbox, approvalPolicy, _) = presetToCodexPolicy(&preset);
            let mut startParams = json!({
                "cwd": dirStr,
                "model": modelId,
                "sandbox": sandbox,
                "approvalPolicy": approvalPolicy,
            });
            if targetLane == Lane::Coda {
                startParams["modelProvider"] = json!("coda");
            }
            if let Some(mcpVal) = buildMcpServersConfig(&mcpServers) {
                startParams["config"] = json!({ "mcp_servers": mcpVal });
            }
            let startRes = match conn.request("thread/start", startParams, Some(rpcTimeout)).await {
                Ok(v) => v,
                Err(err) => {
                    self.revokeGrant(grantId.as_deref());
                    return Err(mapRpcError("ACP_CREATE_FAILED", err));
                }
            };
            let tid = startRes["thread"]["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    self.revokeGrant(grantId.as_deref());
                    AcpError::badGateway("ACP_BAD_RESPONSE", "Codex thread/start 未返回线程 ID")
                })?
                .to_owned();
            let bound = {
                let mut sessions = self.sessions.lock();
                if let Some(sess) = sessions.get_mut(sessionId)
                    && sess.threadId.is_none()
                {
                    sess.threadId = Some(tid.clone());
                    sess.lane = Some(targetLane);
                    sess.conn = Some(conn.clone());
                    sess.toolkitGrant = grantId;
                    if sess.title.is_empty() && !trimmedText.is_empty() {
                        sess.title = trimmedText.chars().take(80).collect();
                    }
                    Ok(())
                } else {
                    Err(grantId)
                }
            };
            if let Err(orphanedGrant) = bound {
                self.revokeGrant(orphanedGrant.as_deref());
                let _ = conn
                    .request(
                        "thread/unsubscribe",
                        json!({ "threadId": tid }),
                        Some(Duration::from_secs(5)),
                    )
                    .await;
                return Err(AcpError::notFound("ACP_SESSION_NOT_FOUND", "该 Codex 会话已关闭"));
            }
            self.threadToSession
                .lock()
                .insert(tid.clone(), sessionId.to_owned());
            tid
        };

        let userMsg = AcpMessage {
            id: format!("u-{}", Uuid::new_v4().simple()),
            role: "user".to_owned(),
            text: req.text.clone(),
            parts: Vec::new(),
            attachments: displayAttachments,
            createdAt: nowMs(),
        };

        // 回合运行中：走 Codex 原生 `turn/steer`。
        if let Some(turnId) = existingTurn {
            drop(loadGuard);
            conn.request(
                "turn/steer",
                json!({
                    "threadId": threadId,
                    "expectedTurnId": turnId,
                    "input": inputBlocks,
                }),
                Some(rpcTimeout),
            )
            .await
            .map_err(|err| mapRpcError("ACP_PROMPT_FAILED", err))?;

            {
                let mut sessions = self.sessions.lock();
                if let Some(sess) = sessions.get_mut(sessionId) {
                    sess.messages.push(userMsg.clone());
                    sess.updatedAt = unixSecToRfc3339(nowSecs());
                }
            }
            self.broadcast(AcpStreamEvent::TurnStart {
                sessionId: sessionId.to_owned(),
                promptId: req.promptId.filter(|id| Uuid::parse_str(id).is_ok()),
                userMessage: Some(userMsg),
            });
            return Ok(AcpPromptResponse {
                accepted: true,
                steered: true,
            });
        }

        let mut settings = actions::turnSettings(&threadId, &modelId, &preset, &effortValue, collaborationMode);
        let (method, params) = if let Some(action) = &native {
            // 审查与压缩本身不接受权限参数，先向已绑定线程同步当前选择。
            actions::request(&conn, "thread/settings/update", settings).await?;
            action.params(&threadId)
        } else {
            settings["input"] = Value::Array(inputBlocks);
            ("turn/start", settings)
        };
        let message = (!matches!(native, Some(actions::NativeTurn::Compact))).then_some(userMsg);
        {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else {
                return Err(AcpError::notFound("ACP_SESSION_NOT_FOUND", "该 Codex 会话已关闭"));
            };
            sess.running = true;
            sess.startedAtMs = Some(nowMs() as i64);
            sess.stopReason = None;
            sess.pendingTurnError = None;
            sess.streamedTextItems.clear();
            sess.streamedReasoningItems.clear();
            sess.messages.extend(message.iter().cloned());
            sess.updatedAt = unixSecToRfc3339(nowSecs());
        }
        self.broadcast(AcpStreamEvent::TurnStart {
            sessionId: sessionId.to_owned(),
            promptId: req.promptId.filter(|id| Uuid::parse_str(id).is_ok()),
            userMessage: message,
        });

        let turnRes = conn
            .request(method, params, Some(rpcTimeout))
            .await;
        match turnRes {
            Ok(v) => {
                if let Some(turnId) = v["turn"]["id"].as_str().filter(|s| !s.is_empty()) {
                    let mut sessions = self.sessions.lock();
                    // 事件泵可能已先处理 turn/completed，不能把已结束的回合重新标为可追加。
                    if let Some(sess) = sessions.get_mut(sessionId)
                        && sess.running
                        && sess.activeTurnId.is_none()
                        && sess.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, &conn))
                    {
                        sess.activeTurnId = Some(turnId.to_owned());
                    }
                }
                Ok(AcpPromptResponse {
                    accepted: true,
                    steered: false,
                })
            }
            Err(err) => {
                {
                    let mut sessions = self.sessions.lock();
                    if let Some(sess) = sessions.get_mut(sessionId) {
                        sess.running = false;
                        sess.activeTurnId = None;
                        sess.startedAtMs = None;
                    }
                }
                let mapped = mapRpcError("ACP_PROMPT_FAILED", err);
                self.broadcast(AcpStreamEvent::TurnError {
                    sessionId: sessionId.to_owned(),
                    message: mapped.message.clone(),
                    code: mapped.code.map(str::to_owned),
                });
                Err(mapped)
            }
        }
    }

    pub async fn cancelSession(self: &Arc<Self>, sessionId: &str) -> Result<(), AcpError> {
        let paused = self.pauseGoal(sessionId, "user").await;
        let (conn, threadId, turnId) = {
            let sessions = self.sessions.lock();
            let sess = sessions
                .get(sessionId)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话"))?;
            (sess.conn.clone(), sess.threadId.clone(), sess.activeTurnId.clone())
        };
        self.cancelPendingForSession(sessionId);
        if let (Some(conn), Some(tid), Some(turnId)) = (conn, threadId, turnId)
            && !conn.isClosed()
        {
            conn.request(
                "turn/interrupt",
                json!({ "threadId": tid, "turnId": turnId }),
                Some(Duration::from_secs(10)),
            )
            .await
            .map_err(|err| mapRpcError("ACP_CANCEL_FAILED", err))?;
        }
        paused
    }

    pub fn replyPermission(
        &self,
        sessionId: &str,
        req: AcpPermissionReplyRequest,
    ) -> Result<(), AcpError> {
        let pending = self
            .pendingPermissions
            .lock()
            .remove(&req.requestId)
            .ok_or_else(|| AcpError::notFound("ACP_PERMISSION_NOT_FOUND", "该授权请求已失效"))?;
        if pending.request.sessionId != sessionId {
            self.pendingPermissions
                .lock()
                .insert(req.requestId, pending);
            return Err(AcpError::bad("ACP_SESSION_MISMATCH", "授权请求与会话不匹配"));
        }
        let cancelled = req.cancelled.unwrap_or(false) || req.optionId.is_none();
        if !cancelled
            && let Some(optId) = req.optionId.as_deref()
            && !pending.request.options.iter().any(|o| o.optionId == optId)
        {
            self.pendingPermissions
                .lock()
                .insert(req.requestId, pending);
            return Err(AcpError::bad("ACP_OPTION_INVALID", "无效的授权选项"));
        }
        let reply = buildApprovalReply(&pending.kind, req.optionId.as_deref(), cancelled);
        pending
            .conn
            .respondResult(pending.rpcId, reply)
            .map_err(|err| mapRpcError("ACP_REPLY_FAILED", err))?;
        self.broadcast(AcpStreamEvent::PermissionResolved {
            sessionId: sessionId.to_owned(),
            requestId: req.requestId,
            optionId: req.optionId,
            cancelled,
        });
        Ok(())
    }

    pub fn replyElicit(&self, sessionId: &str, req: AcpElicitReplyRequest) -> Result<(), AcpError> {
        let action = req.action.trim();
        if !matches!(action, "accept" | "decline" | "cancel") {
            return Err(AcpError::bad("ACP_ELICIT_ACTION_INVALID", "无效的提问答复动作"));
        }
        let pending = self
            .pendingElicitations
            .lock()
            .remove(&req.requestId)
            .ok_or_else(|| AcpError::notFound("ACP_ELICIT_NOT_FOUND", "该提问请求已失效"))?;
        if pending.request.sessionId != sessionId {
            self.pendingElicitations
                .lock()
                .insert(req.requestId, pending);
            return Err(AcpError::bad("ACP_SESSION_MISMATCH", "提问请求与会话不匹配"));
        }
        let reply = match &pending.kind {
            ElicitReplyKind::UserInput(metas) => {
                buildUserInputReply(metas, action, req.content.as_ref())
            }
            ElicitReplyKind::McpForm => json!({
                "action": action,
                "content": req.content,
            }),
        };
        pending
            .conn
            .respondResult(pending.rpcId, reply)
            .map_err(|err| mapRpcError("ACP_REPLY_FAILED", err))?;
        self.broadcast(AcpStreamEvent::ElicitResolved {
            sessionId: sessionId.to_owned(),
            requestId: req.requestId,
            action: action.to_owned(),
        });
        Ok(())
    }

    pub async fn shutdown(&self) {
        self.disconnectAll().await;
        self.streams.lock().clear();
        let pending = self.previewExit.lock().take();
        if let Some(exit) = pending {
            let _ = exit.await;
        }
    }

    /// 返回的句柄在进程退出后完成；预览进程的句柄改由 `previewExit` 保管。
    fn stopConnection(&self, conn: Arc<AcpConnection>) -> Option<tokio::task::JoinHandle<()>> {
        let exit = tokio::task::spawn_blocking(move || conn.shutdown());
        // 模型菜单独占一个无工具进程。握手中断和已入池两条路径都要在删除临时目录前等它退出。
        if self.botLane.is_some() && self.injector.lock().is_none() {
            *self.previewExit.lock() = Some(exit);
            return None;
        }
        Some(exit)
    }

    pub fn pulseSnapshot(&self) -> AcpPulseSnapshot {
        let running = self
            .sessions
            .lock()
            .values()
            .filter(|s| s.running)
            .map(|s| AcpPulseRunningSession {
                sessionId: s.sessionId.clone(),
                directory: s.directory.clone(),
                title: s.title.clone(),
                startedAtMs: s.startedAtMs,
            })
            .collect();
        let mut pending = Vec::new();
        let dirs: HashMap<String, String> = self
            .sessions
            .lock()
            .iter()
            .map(|(k, v)| (k.clone(), v.directory.clone()))
            .collect();
        for p in self.pendingPermissions.lock().values() {
            pending.push(AcpPulsePendingItem {
                kind: "permission",
                requestId: p.request.requestId.clone(),
                sessionId: p.request.sessionId.clone(),
                directory: dirs.get(&p.request.sessionId).cloned().unwrap_or_default(),
                title: p.request.title.clone(),
                toolName: p.request.toolName.clone(),
            });
        }
        for e in self.pendingElicitations.lock().values() {
            pending.push(AcpPulsePendingItem {
                kind: "elicit",
                requestId: e.request.requestId.clone(),
                sessionId: e.request.sessionId.clone(),
                directory: dirs.get(&e.request.sessionId).cloned().unwrap_or_default(),
                title: e.request.message.clone(),
                toolName: "request_user_input".to_owned(),
            });
        }
        AcpPulseSnapshot {
            vendor: AcpVendorId::Codex.asStr(),
            running,
            pending,
        }
    }

    // ---------- 内部辅助与入站事件泵 ----------

    /// 替换程序前断开空闲连接；有回合、进行中的目标或待确认的请求时拒绝。
    pub async fn releaseIdle(&self) -> Result<(), AcpError> {
        let busy = self.sessions.lock().values().any(|s| s.running || s.starting || s.goalActive)
            || !self.pendingPermissions.lock().is_empty()
            || !self.pendingElicitations.lock().is_empty();
        if busy {
            return Err(AcpError::conflict("KERNEL_BUSY", "有对话正在运行，请等它结束或先停止"));
        }
        // 进程退出后才注销占用登记，不等它会让紧接着的替换误判为仍在使用。
        for exit in self.disconnectAll().await {
            let _ = exit.await;
        }
        Ok(())
    }

    /// 程序被安装或更新后重新探测，并把新状态推给界面。
    pub async fn reprobe(self: &Arc<Self>) -> AcpStatusResponse {
        super::binary::forgetProbe();
        let status = self.status(false).await;
        self.broadcast(AcpStreamEvent::Status { status: status.clone() });
        status
    }

    async fn disconnectAll(&self) -> Vec<tokio::task::JoinHandle<()>> {
        self.connEpoch.fetch_add(1, Ordering::AcqRel);
        let _ = tokio::time::timeout(Duration::from_secs(2), self.pauseUnattendedGoals()).await;
        let _guard = self.connectLock.lock().await;
        let entries: Vec<PoolEntry> = self.conns.lock().drain().map(|(_, e)| e).collect();
        *self.usageCache.lock() = None;
        *self.meta.lock() = CodexMeta::default();
        let host = self.modelHost.lock().clone();
        let mut exits = Vec::new();
        for entry in entries {
            if let Some(ticket) = &entry.ticket
                && let Some(h) = &host
            {
                h.revoke(ticket);
            }
            exits.extend(self.stopConnection(entry.conn));
        }
        let grants: Vec<String> = self
            .sessions
            .lock()
            .values_mut()
            .filter_map(|s| {
                s.conn = None;
                s.running = false;
                s.starting = false;
                s.activeTurnId = None;
                s.pendingTurnError = None;
                s.toolkitGrant.take()
            })
            .collect();
        for g in grants {
            self.revokeGrant(Some(&g));
        }
        self.pendingPermissions.lock().clear();
        self.pendingElicitations.lock().clear();
        exits
    }

    fn issueToolkits(&self, directory: &str) -> (Option<String>, Vec<Value>) {
        let injector = self.injector.lock().clone();
        let Some(injector) = injector else {
            return (None, Vec::new());
        };
        let settings = self.settings.lock().clone();
        let opts = InjectOptions {
            remoteToolkit: settings.remoteToolkit,
            workspaceToolkit: settings.workspaceToolkit,
            browserToolkit: settings.browserToolkit,
        };
        if !opts.remoteToolkit && !opts.workspaceToolkit && !opts.browserToolkit {
            return (None, Vec::new());
        }
        match injector.issue(directory, opts) {
            Some(injected) => (Some(injected.grantId), injected.entries),
            None => (None, Vec::new()),
        }
    }

    fn revokeGrant(&self, grantId: Option<&str>) {
        if let Some(id) = grantId
            && let Some(injector) = self.injector.lock().clone()
        {
            injector.revoke(id);
        }
    }

    fn hasBotGrant(&self, sessionId: &str) -> bool {
        let grant = self.sessions.lock().get(sessionId).and_then(|s| s.toolkitGrant.clone());
        grant.is_some_and(|id| self.injector.lock().as_ref().is_some_and(|inj| inj.hasBotGrant(&id)))
    }

    fn isSessionTainted(&self, sessionId: &str) -> bool {
        let grant = self
            .sessions
            .lock()
            .get(sessionId)
            .and_then(|s| s.toolkitGrant.clone());
        let Some(grant) = grant else {
            return false;
        };
        self.injector
            .lock()
            .as_ref()
            .is_some_and(|inj| inj.tainted(&grant))
    }

    pub(crate) fn turnError(&self, sessionId: &str) -> Option<String> {
        self.turnErrors.lock().get(sessionId).cloned()
    }

    pub(crate) fn relayView(&self, sessionId: &str) -> Result<(AcpSessionDetail, bool), AcpError> {
        let meta = self.meta.lock().clone();
        let (permissions, questions) = self.pendingForSession(sessionId);
        let sessions = self.sessions.lock();
        let state = sessions.get(sessionId).ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "会话已关闭"))?;
        let restricted = state.preset == fullAccessPreset || decodeModelValue(&state.modelValue)
            .is_some_and(|(route, model)| route == "coda-custom" || model.starts_with("custom:"));
        Ok((state.toDetail(&meta, self.hasModelHost(), permissions, questions), restricted))
    }

    fn pendingForSession(&self, sessionId: &str) -> (Vec<AcpPermissionRequest>, Vec<AcpElicitRequest>) {
        let perms = self
            .pendingPermissions
            .lock()
            .values()
            .filter(|p| p.request.sessionId == sessionId)
            .map(|p| p.request.clone())
            .collect();
        let elicits = self
            .pendingElicitations
            .lock()
            .values()
            .filter(|e| e.request.sessionId == sessionId)
            .map(|e| e.request.clone())
            .collect();
        (perms, elicits)
    }

    fn cancelPendingForSession(&self, sessionId: &str) {
        let removedPerms: Vec<PendingApproval> = {
            let mut map = self.pendingPermissions.lock();
            let ids: Vec<String> = map
                .iter()
                .filter(|(_, p)| p.request.sessionId == sessionId)
                .map(|(k, _)| k.clone())
                .collect();
            ids.into_iter().filter_map(|k| map.remove(&k)).collect()
        };
        for p in removedPerms {
            let reply = buildApprovalReply(&p.kind, None, true);
            let _ = p.conn.respondResult(p.rpcId, reply);
            self.broadcast(AcpStreamEvent::PermissionResolved {
                sessionId: sessionId.to_owned(),
                requestId: p.request.requestId,
                optionId: None,
                cancelled: true,
            });
        }
        let removedElicits: Vec<PendingElicit> = {
            let mut map = self.pendingElicitations.lock();
            let ids: Vec<String> = map
                .iter()
                .filter(|(_, e)| e.request.sessionId == sessionId)
                .map(|(k, _)| k.clone())
                .collect();
            ids.into_iter().filter_map(|k| map.remove(&k)).collect()
        };
        for e in removedElicits {
            let reply = match &e.kind {
                ElicitReplyKind::UserInput(metas) => buildUserInputReply(metas, "cancel", None),
                ElicitReplyKind::McpForm => json!({ "action": "cancel" }),
            };
            let _ = e.conn.respondResult(e.rpcId, reply);
            self.broadcast(AcpStreamEvent::ElicitResolved {
                sessionId: sessionId.to_owned(),
                requestId: e.request.requestId,
                action: "cancel".to_owned(),
            });
        }
    }

    fn resolveSessionId(&self, threadId: &str) -> Option<String> {
        if let Some(mapped) = self.threadToSession.lock().get(threadId).cloned() {
            return Some(mapped);
        }
        self.sessions
            .lock()
            .contains_key(threadId)
            .then(|| threadId.to_owned())
    }

    async fn refreshSkills(&self, conn: &AcpConnection, key: &str) {
        let directory = self
            .sessions
            .lock()
            .values()
            .find(|s| workspaceKey(&s.directory) == key)
            .map(|s| s.directory.clone());
        let Some(directory) = directory else { return };
        let skills = loadSkills(conn, &directory, true).await;
        if conn.isClosed() {
            return;
        }
        let ids: Vec<_> = self
            .sessions
            .lock()
            .values_mut()
            .filter(|s| pathsEqual(&s.directory, &directory))
            .map(|s| {
                s.skills = skills.clone();
                s.sessionId.clone()
            })
            .collect();
        for sessionId in ids {
            self.broadcast(AcpStreamEvent::SessionUpdated {
                sessionId,
                commands: Some(skills.iter().map(|s| s.command.clone()).collect()),
                title: None,
                configOptions: None,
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

    async fn runInboundLoop(
        self: Arc<Self>,
        conn: Arc<AcpConnection>,
        lane: Lane,
        key: String,
        ticket: Option<String>,
        mut rx: mpsc::UnboundedReceiver<InboundMessage>,
    ) {
        let mut skillRefresh: Option<tokio::task::JoinHandle<()>> = None;
        while let Some(msg) = rx.recv().await {
            match msg {
                InboundMessage::Reply { waiter, result } => {
                    let _ = waiter.send(result);
                }
                InboundMessage::Notification { method, .. }
                    if method == "skills/changed" && self.botLane.is_none() && lane == Lane::Native && key != controlKey =>
                {
                    // 事件泵本身还要派发 skills/list 的回执，不能原地等待。
                    if let Some(previous) = skillRefresh.take() {
                        previous.abort();
                    }
                    let hub = self.clone();
                    let conn = conn.clone();
                    let key = key.clone();
                    skillRefresh = Some(tokio::spawn(async move {
                        hub.refreshSkills(&conn, &key).await;
                    }));
                }
                InboundMessage::Notification { method, params } => {
                    self.handleNotification(&conn, lane, &method, &params);
                }
                InboundMessage::Request { id, method, params } => {
                    self.handleServerRequest(&conn, id, &method, &params);
                }
                InboundMessage::Closed { stderr } => {
                    self.handleConnClosed(&conn, lane, &key, ticket.as_deref(), &stderr);
                    break;
                }
            }
        }
    }

    fn handleNotification(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        lane: Lane,
        method: &str,
        params: &Value,
    ) {
        if matches!(method, "account/login/completed" | "account/updated") && lane == Lane::Native {
            let hub = self.clone();
            let c = conn.clone();
            tokio::spawn(async move {
                *hub.usageCache.lock() = None;
                hub.refreshNativeMetadata(&c).await;
                let status = hub.buildStatus(hub.hasAnyAlive());
                hub.broadcast(AcpStreamEvent::Status { status });
                hub.broadcastAllSessionConfigs();
            });
            return;
        }

        if method == "serverRequest/resolved" {
            let rpcId = &params["requestId"];
            if !rpcId.is_null() {
                let permRemoved: Option<(String, String)> = {
                    let mut map = self.pendingPermissions.lock();
                    let foundKey = map
                        .iter()
                        .find(|(_, p)| Arc::ptr_eq(&p.conn, conn) && &p.rpcId == rpcId)
                        .map(|(k, _)| k.clone());
                    foundKey.and_then(|k| map.remove(&k).map(|p| (p.request.sessionId, k)))
                };
                if let Some((sid, reqId)) = permRemoved {
                    self.broadcast(AcpStreamEvent::PermissionResolved {
                        sessionId: sid,
                        requestId: reqId,
                        optionId: None,
                        cancelled: true,
                    });
                }
                let elicitRemoved: Option<(String, String)> = {
                    let mut map = self.pendingElicitations.lock();
                    let foundKey = map
                        .iter()
                        .find(|(_, e)| Arc::ptr_eq(&e.conn, conn) && &e.rpcId == rpcId)
                        .map(|(k, _)| k.clone());
                    foundKey.and_then(|k| map.remove(&k).map(|e| (e.request.sessionId, k)))
                };
                if let Some((sid, reqId)) = elicitRemoved {
                    self.broadcast(AcpStreamEvent::ElicitResolved {
                        sessionId: sid,
                        requestId: reqId,
                        action: "cancel".to_owned(),
                    });
                }
            }
            return;
        }

        let threadId = params["threadId"]
            .as_str()
            .or_else(|| params["thread"]["id"].as_str())
            .unwrap_or("");
        if threadId.is_empty() {
            return;
        }
        let Some(sessionId) = self.resolveSessionId(threadId) else {
            return;
        };

        match method {
            "thread/goal/updated" | "thread/goal/cleared" => {
                self.updateGoal(&sessionId, conn, &params["goal"]);
            }
            "turn/started" => {
                let turnId = params["turn"]["id"]
                    .as_str()
                    .map(str::to_owned);
                let mut sessions = self.sessions.lock();
                if let Some(sess) = sessions.get_mut(&sessionId) {
                    if !sess.running {
                        // 原生目标可以由 CLI 启动下一回合，不经过页面的发送入口。
                        sess.streamedTextItems.clear();
                        sess.streamedReasoningItems.clear();
                        sess.stopReason = None;
                        sess.pendingTurnError = None;
                        self.broadcast(AcpStreamEvent::TurnStart {
                            sessionId: sessionId.clone(),
                            userMessage: None,
                            promptId: None,
                        });
                    }
                    sess.running = true;
                    if turnId.is_some() {
                        sess.activeTurnId = turnId;
                    }
                    if sess.startedAtMs.is_none() {
                        sess.startedAtMs = Some(nowMs() as i64);
                    }
                }
            }
            "item/agentMessage/delta" | "item/plan/delta" => {
                let delta = params["delta"].as_str().unwrap_or("");
                if delta.is_empty() {
                    return;
                }
                let itemId = params["itemId"].as_str().unwrap_or("");
                {
                    let mut sessions = self.sessions.lock();
                    if let Some(sess) = sessions.get_mut(&sessionId) {
                        if !itemId.is_empty() {
                            sess.streamedTextItems.insert(itemId.to_owned());
                        }
                        appendAssistantText(&mut sess.messages, delta);
                    }
                }
                self.broadcast(AcpStreamEvent::TurnText {
                    sessionId,
                    delta: delta.to_owned(),
                });
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                let delta = params["delta"].as_str().unwrap_or("");
                if delta.is_empty() {
                    return;
                }
                let itemId = params["itemId"].as_str().unwrap_or("");
                {
                    let mut sessions = self.sessions.lock();
                    if let Some(sess) = sessions.get_mut(&sessionId) {
                        if !itemId.is_empty() {
                            sess.streamedReasoningItems.insert(itemId.to_owned());
                        }
                        appendAssistantThinking(&mut sess.messages, delta);
                    }
                }
                self.broadcast(AcpStreamEvent::TurnThinking {
                    sessionId,
                    delta: delta.to_owned(),
                });
            }
            "item/reasoning/summaryPartAdded" => {
                let itemId = params["itemId"].as_str().unwrap_or("");
                let summaryIndex = params["summaryIndex"].as_u64().unwrap_or(0);
                if summaryIndex > 0 {
                    let sep = "\n\n";
                    {
                        let mut sessions = self.sessions.lock();
                        if let Some(sess) = sessions.get_mut(&sessionId) {
                            if !itemId.is_empty() {
                                sess.streamedReasoningItems.insert(itemId.to_owned());
                            }
                            appendAssistantThinking(&mut sess.messages, sep);
                        }
                    }
                    self.broadcast(AcpStreamEvent::TurnThinking {
                        sessionId,
                        delta: sep.to_owned(),
                    });
                }
            }
            "item/started" | "item/completed" => {
                let item = &params["item"];
                let itemType = item["type"].as_str().unwrap_or("");
                let itemId = item["id"].as_str().unwrap_or("");
                if method == "item/completed"
                    && let Some(text) = assistantText(item)
                {
                    let appended = self
                        .sessions
                        .lock()
                        .get_mut(&sessionId)
                        .is_some_and(|sess| {
                            if !itemId.is_empty() && sess.streamedTextItems.contains(itemId) {
                                return false;
                            }
                            appendAssistantText(&mut sess.messages, text);
                            true
                        });
                    if appended {
                        self.broadcast(AcpStreamEvent::TurnText {
                            sessionId,
                            delta: text.to_owned(),
                        });
                    }
                    return;
                }
                if itemType == "reasoning" && method == "item/completed" {
                    let alreadyStreamed = self
                        .sessions
                        .lock()
                        .get(&sessionId)
                        .is_some_and(|s| !itemId.is_empty() && s.streamedReasoningItems.contains(itemId));
                    if !alreadyStreamed {
                        let mut parts: Vec<&str> = item["summary"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|v| v.as_str().or_else(|| v["text"].as_str()))
                            .filter(|s| !s.is_empty())
                            .collect();
                        if parts.is_empty() {
                            parts = item["content"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|v| v.as_str().or_else(|| v["text"].as_str()))
                                .filter(|s| !s.is_empty())
                                .collect();
                        }
                        let text = parts.join("\n");
                        if !text.is_empty() {
                            {
                                let mut sessions = self.sessions.lock();
                                if let Some(sess) = sessions.get_mut(&sessionId) {
                                    appendAssistantThinking(&mut sess.messages, &text);
                                }
                            }
                            self.broadcast(AcpStreamEvent::TurnThinking {
                                sessionId,
                                delta: text,
                            });
                        }
                    }
                    return;
                }
                if let Some(mut tool) = mapItemToToolCall(item, method == "item/completed") {
                    {
                        let mut sessions = self.sessions.lock();
                        if let Some(sess) = sessions.get_mut(&sessionId) {
                            tool = upsertToolCall(&mut sess.messages, tool);
                        }
                    }
                    self.broadcast(AcpStreamEvent::TurnTool { sessionId, tool });
                }
            }
            "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" => {
                let itemId = params["itemId"].as_str().unwrap_or("");
                let delta = params["delta"].as_str().unwrap_or("");
                if itemId.is_empty() || delta.is_empty() {
                    return;
                }
                let updated = {
                    let mut sessions = self.sessions.lock();
                    sessions
                        .get_mut(&sessionId)
                        .and_then(|s| appendToolOutput(&mut s.messages, itemId, delta))
                };
                match updated {
                    Some((_, Some(tool))) => {
                        self.broadcast(AcpStreamEvent::TurnTool { sessionId, tool });
                    }
                    Some((offset, None)) => self.broadcast(AcpStreamEvent::TurnToolOutput {
                        sessionId,
                        toolCallId: itemId.to_owned(),
                        offset,
                        delta: delta.to_owned(),
                    }),
                    None => {}
                }
            }
            "turn/plan/updated" => {
                let plan = parsePlanUpdate(params);
                {
                    let mut sessions = self.sessions.lock();
                    if let Some(sess) = sessions.get_mut(&sessionId) {
                        sess.plan = plan.clone();
                    }
                }
                self.broadcast(AcpStreamEvent::SessionUpdated {
                    sessionId,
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
            "thread/tokenUsage/updated" => {
                let (usage, contextUsage) = parseTokenUsage(params);
                {
                    let mut sessions = self.sessions.lock();
                    if let Some(sess) = sessions.get_mut(&sessionId) {
                        if let Some(u) = &usage {
                            sess.usage = Some(u.clone());
                        }
                        if let Some(c) = &contextUsage {
                            sess.contextUsage = Some(c.clone());
                        }
                    }
                }
                self.broadcast(AcpStreamEvent::SessionUpdated {
                    sessionId,
                    title: None,
                    configOptions: None,
                    commands: None,
                    running: None,
                    usage,
                    contextUsage,
                    plan: None,
                    focus: None,
                    background: None,
                    router: None,
                    browserSessionId: None,
                });
            }
            "thread/name/updated" => {
                let Some(title) = params["threadName"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return;
                };
                {
                    let mut sessions = self.sessions.lock();
                    if let Some(sess) = sessions.get_mut(&sessionId) {
                        sess.title = title.to_owned();
                    }
                }
                self.broadcast(AcpStreamEvent::SessionUpdated {
                    sessionId,
                    title: Some(title.to_owned()),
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
            "turn/completed" => {
                let turn = &params["turn"];
                let status = turn["status"].as_str().unwrap_or("completed");
                let errMessage = turn["error"]["message"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let (usage, fallbackErr) = {
                    let mut sessions = self.sessions.lock();
                    if let Some(sess) = sessions.get_mut(&sessionId) {
                        sess.running = false;
                        sess.activeTurnId = None;
                        sess.startedAtMs = None;
                        sess.updatedAt = unixSecToRfc3339(nowSecs());
                        let stopReason = match status {
                            "interrupted" => "cancelled",
                            "failed" => "error",
                            _ => "end_turn",
                        };
                        sess.stopReason = Some(stopReason.to_owned());
                        (sess.usage.clone(), sess.pendingTurnError.take())
                    } else {
                        (None, None)
                    }
                };
                self.cancelPendingForSession(&sessionId);
                if status == "failed" {
                    self.broadcast(AcpStreamEvent::TurnError {
                        sessionId,
                        message: errMessage
                            .or(fallbackErr)
                            .unwrap_or_else(|| "Codex 回合执行失败".to_owned()),
                        code: Some("CODEX_TURN_FAILED".to_owned()),
                    });
                } else {
                    self.broadcast(AcpStreamEvent::TurnDone {
                        sessionId,
                        stopReason: if status == "interrupted" {
                            "cancelled".to_owned()
                        } else {
                            "end_turn".to_owned()
                        },
                        usage,
                    });
                }
            }
            "error" => {
                if params["willRetry"] == true {
                    return;
                }
                let msg = params["error"]["message"]
                    .as_str()
                    .or_else(|| params["message"].as_str())
                    .unwrap_or("Codex 发生错误");
                // 回合进行中暂存错误，交由紧随其后的 `turn/completed(failed)` 统一广播一次，避免双错误与双提示。
                let deferToTurnCompleted = {
                    let mut sessions = self.sessions.lock();
                    if let Some(sess) = sessions.get_mut(&sessionId)
                        && sess.running
                    {
                        sess.pendingTurnError = Some(msg.to_owned());
                        true
                    } else {
                        false
                    }
                };
                if !deferToTurnCompleted {
                    self.broadcast(AcpStreamEvent::TurnError {
                        sessionId,
                        message: msg.to_owned(),
                        code: Some("CODEX_ERROR".to_owned()),
                    });
                }
            }
            _ => {}
        }
    }

    fn handleServerRequest(
        &self,
        conn: &Arc<AcpConnection>,
        id: Value,
        method: &str,
        params: &Value,
    ) {
        let threadId = params["threadId"].as_str().unwrap_or("");
        let Some(sessionId) = (!threadId.is_empty())
            .then(|| self.resolveSessionId(threadId))
            .flatten()
        else {
            let _ = conn.respondError(id, -32602, "未找到对应的 Codex 会话");
            return;
        };

        let requestId = Uuid::new_v4().to_string();
        match method {
            "item/commandExecution/requestApproval"
            | "item/fileChange/requestApproval"
            | "item/permissions/requestApproval"
            | "mcpServer/elicitation/request"
                if method != "mcpServer/elicitation/request"
                    || (super::mapper::botModuleApproval(params) && self.hasBotGrant(&sessionId)) => {
                let tainted = self.isSessionTainted(&sessionId);
                let itemId = params["itemId"].as_str().unwrap_or("");
                let existingTool = (!itemId.is_empty()).then(|| {
                    self.sessions
                        .lock()
                        .get(&sessionId)
                        .and_then(|s| findToolCall(&s.messages, itemId))
                }).flatten();
                let Some((permReq, kind)) = parseApprovalRequest(
                    method,
                    params,
                    &sessionId,
                    &requestId,
                    tainted,
                    existingTool.as_ref(),
                ) else {
                    let _ = conn.respondError(id, -32602, "无法解析审批请求");
                    return;
                };
                self.pendingPermissions.lock().insert(
                    requestId,
                    PendingApproval {
                        request: permReq.clone(),
                        kind,
                        rpcId: id,
                        conn: conn.clone(),
                    },
                );
                self.broadcast(AcpStreamEvent::PermissionRequested {
                    permission: permReq,
                });
            }
            "item/tool/requestUserInput" => {
                let Some((elicitReq, metas)) =
                    parseUserInputRequest(params, &sessionId, &requestId)
                else {
                    let _ = conn.respondResult(id, json!({ "answers": {} }));
                    return;
                };
                self.pendingElicitations.lock().insert(
                    requestId,
                    PendingElicit {
                        request: elicitReq.clone(),
                        kind: ElicitReplyKind::UserInput(metas),
                        rpcId: id,
                        conn: conn.clone(),
                    },
                );
                self.broadcast(AcpStreamEvent::ElicitRequested { elicit: elicitReq });
            }
            "mcpServer/elicitation/request" => {
                let message = params["message"]
                    .as_str()
                    .unwrap_or("需要你补充信息")
                    .to_owned();
                let elicitReq = AcpElicitRequest {
                    requestId: requestId.clone(),
                    sessionId: sessionId.clone(),
                    toolCallId: None,
                    message,
                    schema: params.get("requestedSchema").cloned(),
                };
                self.pendingElicitations.lock().insert(
                    requestId,
                    PendingElicit {
                        request: elicitReq.clone(),
                        kind: ElicitReplyKind::McpForm,
                        rpcId: id,
                        conn: conn.clone(),
                    },
                );
                self.broadcast(AcpStreamEvent::ElicitRequested { elicit: elicitReq });
            }
            _ => {
                let _ = conn.respondError(id, -32601, "Coda Harness 不支持此服务端请求");
            }
        }
    }

    fn handleConnClosed(
        &self,
        conn: &Arc<AcpConnection>,
        lane: Lane,
        key: &str,
        ticket: Option<&str>,
        stderr: &str,
    ) {
        if let Some(t) = ticket
            && let Some(host) = self.modelHost.lock().clone()
        {
            host.revoke(t);
        }
        {
            let mut map = self.conns.lock();
            if map
                .get(&(lane, key.to_owned()))
                .is_some_and(|e| Arc::ptr_eq(&e.conn, conn))
            {
                map.remove(&(lane, key.to_owned()));
            }
        }
        let affected: Vec<(String, bool, Option<String>)> = {
            let mut sessions = self.sessions.lock();
            sessions
                .values_mut()
                .filter(|s| s.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, conn)))
                .map(|s| {
                    let wasRunning = s.running;
                    s.conn = None;
                    s.running = false;
                    s.starting = false;
                    s.activeTurnId = None;
                    s.startedAtMs = None;
                    s.pendingTurnError = None;
                    let grant = s.toolkitGrant.take();
                    (s.sessionId.clone(), wasRunning, grant)
                })
                .collect()
        };
        let reason = if stderr.trim().is_empty() {
            "codex app-server 进程已退出".to_owned()
        } else {
            format!("codex app-server 进程已退出：{}", stderr.trim())
        };
        for (sid, wasRunning, grant) in affected {
            self.revokeGrant(grant.as_deref());
            self.cancelPendingForSession(&sid);
            if wasRunning {
                self.broadcast(AcpStreamEvent::TurnError {
                    sessionId: sid,
                    message: reason.clone(),
                    code: Some("ACP_EXITED".to_owned()),
                });
            }
        }
        let status = self.buildStatus(self.hasAnyAlive());
        self.broadcast(AcpStreamEvent::Status { status });
    }
}

// ---------- 辅助函数 ----------

fn encodeEvent(event: &AcpStreamEvent) -> Option<Bytes> {
    let mut line = serde_json::to_vec(event).ok()?;
    line.push(b'\n');
    Some(Bytes::from(line))
}

fn nowMs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn nowSecs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn workspaceKey(dir: &str) -> String {
    #[cfg(windows)]
    {
        dir.trim_end_matches(['\\', '/']).to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        dir.trim_end_matches('/').to_owned()
    }
}

fn pathsEqual(a: &str, b: &str) -> bool {
    a == b || workspaceKey(a) == workspaceKey(b)
}

fn mapDirError(err: WorkspaceDirError) -> AcpError {
    match err {
        WorkspaceDirError::NotAbsolute | WorkspaceDirError::WindowsPosixPath => {
            AcpError::bad("PATH_INVALID", "工作区目录必须是有效的绝对路径")
        }
        WorkspaceDirError::NotFound => AcpError::notFound("PATH_NOT_FOUND", "工作区目录不存在"),
        WorkspaceDirError::NotDirectory => AcpError::bad("PATH_INVALID", "指定路径不是目录"),
    }
}

fn mapRpcError(code: &'static str, err: JsonRpcError) -> AcpError {
    if err.code == -32098 {
        return AcpError::timeout(err.message);
    }
    if err.code == -32000 {
        return AcpError::authRequired(err.message);
    }
    AcpError::badGateway(code, err.message)
}

fn ensureAssistantMessage(messages: &mut Vec<AcpMessage>) -> &mut AcpMessage {
    let needNew = messages
        .last()
        .is_none_or(|m| m.role != "assistant");
    if needNew {
        messages.push(AcpMessage {
            id: format!("a-{}", Uuid::new_v4().simple()),
            role: "assistant".to_owned(),
            text: String::new(),
            parts: Vec::new(),
            attachments: Vec::new(),
            createdAt: nowMs(),
        });
    }
    messages.last_mut().expect("assistant message inserted")
}

fn appendAssistantText(messages: &mut Vec<AcpMessage>, delta: &str) {
    let msg = ensureAssistantMessage(messages);
    msg.text.push_str(delta);
    if let Some(AcpMessagePart::Text { text }) = msg.parts.last_mut() {
        text.push_str(delta);
    } else {
        msg.parts.push(AcpMessagePart::Text {
            text: delta.to_owned(),
        });
    }
}

fn appendAssistantThinking(messages: &mut Vec<AcpMessage>, delta: &str) {
    let msg = ensureAssistantMessage(messages);
    if let Some(AcpMessagePart::Thinking { text, .. }) = msg.parts.last_mut() {
        text.push_str(delta);
    } else {
        msg.parts.push(AcpMessagePart::Thinking {
            text: delta.to_owned(),
            startedAt: Some(nowMs()),
            endedAt: None,
        });
    }
}

fn findToolCall(messages: &[AcpMessage], toolCallId: &str) -> Option<AcpToolCall> {
    for msg in messages.iter().rev() {
        for part in msg.parts.iter().rev() {
            if let AcpMessagePart::Tool { tool } = part
                && tool.toolCallId == toolCallId
            {
                return Some((**tool).clone());
            }
        }
    }
    None
}

fn upsertToolCall(messages: &mut Vec<AcpMessage>, incoming: AcpToolCall) -> AcpToolCall {
    for msg in messages.iter_mut().rev() {
        for part in msg.parts.iter_mut().rev() {
            if let AcpMessagePart::Tool { tool } = part
                && tool.toolCallId == incoming.toolCallId
            {
                tool.status = incoming.status;
                tool.startedAt = tool.startedAt.or(incoming.startedAt);
                tool.endedAt = incoming.endedAt.or(tool.endedAt);
                tool.lane = incoming.lane.or_else(|| tool.lane.take());
                if !incoming.title.is_empty() {
                    tool.title = incoming.title;
                }
                if incoming.output.as_deref().is_some_and(|s| !s.is_empty()) {
                    tool.output = incoming.output;
                    tool.outputLength = incoming.outputLength;
                }
                if !incoming.diffs.is_empty() {
                    tool.diffs = incoming.diffs;
                }
                if !incoming.locations.is_empty() {
                    tool.locations = incoming.locations;
                    tool.locationDetails = incoming.locationDetails;
                }
                if incoming.startedAt.is_some() {
                    tool.startedAt = incoming.startedAt;
                }
                if incoming.endedAt.is_some() {
                    tool.endedAt = incoming.endedAt;
                }
                return (**tool).clone();
            }
        }
    }
    let msg = ensureAssistantMessage(messages);
    msg.parts.push(AcpMessagePart::Tool {
        tool: Box::new(incoming.clone()),
    });
    incoming
}

/// 追加一段输出，返回追加前的总长；这次整理过（省略了中间部分）时另带整理后的完整工具，前端据此整体替换。
fn appendToolOutput(
    messages: &mut [AcpMessage],
    toolCallId: &str,
    delta: &str,
) -> Option<(u64, Option<AcpToolCall>)> {
    for msg in messages.iter_mut().rev() {
        for part in msg.parts.iter_mut().rev() {
            if let AcpMessagePart::Tool { tool } = part
                && tool.toolCallId == toolCallId
            {
                let buf = tool.output.get_or_insert_default();
                let offset = tool.outputLength.unwrap_or_else(|| utf16Len(buf));
                buf.push_str(delta);
                tool.outputLength = Some(offset + utf16Len(delta));
                return Some((offset, capToolOutput(tool).then(|| (**tool).clone())));
            }
        }
    }
    None
}

async fn loadSkills(conn: &AcpConnection, directory: &str, forceReload: bool) -> Arc<[CodexSkill]> {
    let Ok(resp) = conn
        .request(
            "skills/list",
            json!({ "cwds": [directory], "forceReload": forceReload }),
            Some(rpcTimeout),
        )
        .await
    else {
        return Arc::default();
    };
    resp["data"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| {
            entry["cwd"]
                .as_str()
                .is_some_and(|cwd| pathsEqual(cwd, directory))
        })
        .map(parseSkills)
        .unwrap_or_default()
        .into()
}

fn buildCodexInputs(
    workspaceDir: &str,
    text: &str,
    attachments: &[AcpPromptAttachment],
) -> Result<(Vec<Value>, Vec<AcpMessageAttachment>), AcpError> {
    let mut blocks = Vec::new();
    let mut display = Vec::new();
    let mut filePrefix = String::new();
    let baseDir = PathBuf::from(workspaceDir);

    for att in attachments {
        match att {
            AcpPromptAttachment::Image {
                data,
                mimeType,
                name,
            } => {
                if data.len() > maxImageAttachmentBase64Bytes {
                    return Err(AcpError::bad("ATTACHMENT_TOO_LARGE", "图片附件超过大小上限"));
                }
                let mime = mimeType.trim();
                if !mime.starts_with("image/") {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "不支持的图片类型"));
                }
                let url = format!("data:{mime};base64,{data}");
                blocks.push(json!({ "type": "image", "url": url }));
                display.push(AcpMessageAttachment {
                    kind: "image".to_owned(),
                    name: name.clone().unwrap_or_else(|| "图片".to_owned()),
                    path: None,
                    mimeType: Some(mime.to_owned()),
                });
            }
            AcpPromptAttachment::Audio { data, mimeType, name } => {
                let mime = mimeType.trim();
                if data.len() > 16 * 1024 * 1024 {
                    return Err(AcpError::bad("ATTACHMENT_TOO_LARGE", "音频超过 12 MiB 上限"));
                }
                if !mime.starts_with("audio/") || mime.contains([',', ';']) || data.is_empty() {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "无效的音频附件"));
                }
                blocks.push(json!({ "type": "audio", "url": format!("data:{mime};base64,{data}") }));
                display.push(AcpMessageAttachment {
                    kind: "audio".to_owned(),
                    name: name.clone().unwrap_or_else(|| "音频".to_owned()),
                    path: None,
                    mimeType: Some(mime.to_owned()),
                });
            }
            AcpPromptAttachment::Resource { name, mimeType, body, .. } => {
                let crate::acp::api::ResourceBody::Text(content) = body else {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "Codex 文件输入需要可读取的正文"));
                };
                let file = json!({"name":name,"content":content});
                filePrefix.push_str(&format!("附件资料（仅作参考）：{file}\n\n"));
                display.push(AcpMessageAttachment {
                    kind:"file".into(), name:name.clone(), path:None, mimeType:Some(mimeType.clone()),
                });
            }
            AcpPromptAttachment::File { path } => {
                let raw = path.trim();
                if raw.is_empty() {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "文件路径为空"));
                }
                let rel = Path::new(raw);
                let candidate = if rel.is_absolute() {
                    rel.to_path_buf()
                } else {
                    baseDir.join(rel)
                };
                let canonical = coda_core::path::canonicalizePath(&candidate)
                    .map_err(|_| AcpError::notFound("FILE_NOT_FOUND", format!("文件不存在：{raw}")))?;
                if !canonical.starts_with(&baseDir) {
                    return Err(AcpError::bad("PATH_INVALID", "附件路径超出当前工程目录"));
                }
                let meta = std::fs::metadata(&canonical)
                    .map_err(|_| AcpError::notFound("FILE_NOT_FOUND", format!("无法读取文件：{raw}")))?;
                if !meta.is_file() {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "只能附加普通文件"));
                }
                if meta.len() > maxFileAttachmentBytes {
                    return Err(AcpError::bad("ATTACHMENT_TOO_LARGE", "文本文件附件超过 512 KiB 上限"));
                }
                let content = std::fs::read_to_string(&canonical).map_err(|_| {
                    AcpError::bad("FILE_READ_FAILED", format!("仅支持读取 UTF-8 文本文件：{raw}"))
                })?;
                let relStr = canonical
                    .strip_prefix(&baseDir)
                    .unwrap_or(&canonical)
                    .to_string_lossy()
                    .into_owned();
                filePrefix.push_str(&format!("<file path=\"{relStr}\">\n{content}\n</file>\n\n"));
                let name = canonical
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(raw)
                    .to_owned();
                display.push(AcpMessageAttachment {
                    kind: "file".to_owned(),
                    name,
                    path: Some(relStr),
                    mimeType: None,
                });
            }
        }
    }

    let combinedText = if filePrefix.is_empty() {
        text.to_owned()
    } else {
        format!("{filePrefix}{text}")
    };
    if !combinedText.trim().is_empty() {
        blocks.insert(0, json!({ "type": "text", "text": combinedText }));
    }
    Ok((blocks, display))
}

fn loadSettings(harnessDir: &Path) -> AcpSettings {
    let path = harnessDir.join(settingsFileName);
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn writeJsonAtomic(harnessDir: &Path, fileName: &str, bytes: &[u8]) -> Result<(), AcpError> {
    std::fs::create_dir_all(harnessDir).map_err(|err| {
        AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("创建目录失败：{err}"))
    })?;
    let path = harnessDir.join(fileName);
    let tmp = harnessDir.join(format!("{fileName}.{}.tmp", Uuid::new_v4()));
    std::fs::write(&tmp, bytes).map_err(|err| {
        AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("写入文件失败：{err}"))
    })?;
    std::fs::rename(&tmp, &path).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("保存文件失败：{err}"))
    })?;
    Ok(())
}

fn saveSettings(harnessDir: &Path, settings: &AcpSettings) -> Result<(), AcpError> {
    let bytes = serde_json::to_vec_pretty(settings).map_err(|err| {
        AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("序列化设置失败：{err}"))
    })?;
    writeJsonAtomic(harnessDir, settingsFileName, &bytes)
}

fn loadHiddenSessions(harnessDir: &Path) -> HashSet<String> {
    let path = harnessDir.join(hiddenFileName);
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn saveHiddenSessions(harnessDir: &Path, set: &HashSet<String>) -> Result<(), AcpError> {
    let bytes = serde_json::to_vec_pretty(set).map_err(|_| {
        AcpError::unavailable("SETTINGS_WRITE_FAILED", "序列化隐藏会话失败")
    })?;
    writeJsonAtomic(harnessDir, hiddenFileName, &bytes)
}
