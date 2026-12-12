//! 宿主机桌面远程控制的控制面状态机与生命周期监管。
//!
//! 协调配置、安全凭据与审计、单待确认窗口、单活跃会话、查看端与宿主机 NDJSON 事件流，
//! 以及媒体工作进程的异步监管与异常隔离。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    remoteDesktop::{
        HostCapabilities, IceCandidateWire, IceServerConfig, MediaPath, PinChallengeSpec,
        RelaySource, RoutePolicy, SelfHostedServer, SessionMode, ViewportSpec,
        security::{
            AuditEntry, HostDtlsMaterial, PinVerifyOutcome, SecurityStore, TrustedDevice,
            UnattendedGateState, UnattendedPinStatus, deriveShortCode, extractSdpFingerprint,
            fingerprintsMatch, generateRandomHex16, generateRandomHex32,
        },
        settings::{
            ManualTurnConfigInput, RemoteDesktopSettingsPatch,
            SettingsHandle, buildInitialStunIceServers, buildSessionTurnIceServers,
            collectWorkerStunServers, issueTurnCredential, maxRelayAcquiresPerSession,
            parseManualTurnConfig, parseTurnConnectionString, turnBootstrapCredentialTtlSecs,
            turnCredentialRefreshLeadSecs, turnCredentialTtlSecs, turnTestCredentialTtlSecs,
        },
        workerClient::{
            HostToWorker, ProbeResult, WorkerEvent, WorkerSession, WorkerToHost,
            runProbe,
        },
    },
    routes::Shell,
};
use axum::{
    body::{Body, Bytes},
    http::{HeaderName, HeaderValue, StatusCode, header},
    response::Response,
};
use futures_util::stream;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    convert::Infallible,
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant as TokioInstant, MissedTickBehavior, interval_at};
use uuid::Uuid;
use zeroize::Zeroizing;

const maxOfferSdpBytes: usize = 256 * 1024;
const maxBufferedCandidates: usize = 256;
const maxSessionEventBuffer: usize = 512;
const maxClosedSessionRetained: usize = 32;
const closedSessionTtlMs: i64 = 5 * 60 * 1000;
const pendingConfirmTimeoutMs: i64 = 60_000;
const rateLimitWindow: Duration = Duration::from_secs(60);
const rateLimitMaxRequests: usize = 5;
const heartbeatInterval: Duration = Duration::from_secs(20);
const defaultViewportWidth: u32 = 1920;
const defaultViewportHeight: u32 = 1080;
const defaultMaxFps: u32 = 60;
const defaultBitrateBps: u32 = 8_000_000;
const maxDeviceNameChars: usize = 120;
const defaultDeviceName: &str = "未命名设备";
const maxDisplayIdChars: usize = 128;

/// 控制面业务错误（携带 HTTP 状态码与可选机器可读错误码）。
#[derive(Clone, Debug)]
pub struct ManagerError {
    pub status: StatusCode,
    pub message: String,
    pub code: Option<&'static str>,
}

impl ManagerError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            code: None,
        }
    }

    fn withCode(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            code: Some(code),
        }
    }

    fn bad(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, message)
    }

    fn notFound(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }

    fn tooMany(message: impl Into<String>) -> Self {
        Self::new(StatusCode::TOO_MANY_REQUESTS, message)
    }

    fn unavailable(message: impl Into<String>) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, message)
    }
}

/// `GET /api/remoteDesktop/status` 返回结构。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDesktopStatus {
    pub enabled: bool,
    pub supported: bool,
    pub hostDeviceId: String,
    pub hostFingerprint: Option<String>,
    pub capabilities: HostCapabilities,
    pub routePolicy: RoutePolicy,
    pub iceServers: Vec<IceServerConfig>,
    pub publicStunEnabled: bool,
    pub selfHostedConfigured: bool,
    pub activeSession: bool,
    pub platformNote: Option<String>,
}

/// `POST /api/remoteDesktop/sessions/{id}/relay` 响应正文。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayIceResponse {
    pub iceServers: Vec<IceServerConfig>,
    pub expiresAt: u64,
    pub relaySource: RelaySource,
}

/// `POST /api/remoteDesktop/settings/turn` 请求正文。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveTurnRequest {
    #[serde(default)]
    pub clear: bool,
    #[serde(default)]
    pub connectionString: Option<Zeroizing<String>>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub tlsHost: Option<String>,
    #[serde(default)]
    pub tlsPort: Option<u16>,
    #[serde(default)]
    pub tcpEnabled: Option<bool>,
    #[serde(default)]
    pub secret: Option<Zeroizing<String>>,
}

/// `POST /api/remoteDesktop/settings/turn/test` 请求正文。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestTurnRequest {
    #[serde(default)]
    pub connectionString: Option<Zeroizing<String>>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub tlsHost: Option<String>,
    #[serde(default)]
    pub tlsPort: Option<u16>,
    #[serde(default)]
    pub tcpEnabled: Option<bool>,
    #[serde(default)]
    pub secret: Option<Zeroizing<String>>,
}

/// `POST /api/remoteDesktop/settings/turn/test` 响应正文（只下发给本机桌面主人）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnTestResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub udpUrl: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tcpUrl: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tlsUrl: Option<String>,
    pub username: String,
    pub credential: String,
    pub ttlSecs: u64,
}

/// `POST /api/remoteDesktop/sessions` 请求正文。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSessionRequest {
    pub offerSdp: String,
    #[serde(default)]
    pub mode: SessionMode,
    #[serde(default)]
    pub requireHostConfirm: bool,
    #[serde(default)]
    pub viewport: Option<ViewportSpec>,
    #[serde(default)]
    pub displayId: Option<String>,
    #[serde(default)]
    pub videoCodecs: Vec<super::VideoCodec>,
    #[serde(default)]
    pub viewerName: Option<String>,
    #[serde(default)]
    pub deviceName: Option<String>,
}

/// `POST /api/remoteDesktop/sessions` 响应正文。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSessionResponse {
    pub sessionId: String,
    pub state: &'static str,
    pub hostDeviceId: String,
    pub hostFingerprint: String,
    pub viewerFingerprint: String,
    pub shortCode: String,
    pub mode: SessionMode,
    pub trusted: bool,
    #[serde(default)]
    pub pinRequired: bool,
    pub willReplaceActive: bool,
    pub expiresAt: i64,
    pub iceServers: Vec<IceServerConfig>,
}

/// 宿主机侧待确认连接摘要。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingSessionSummary {
    pub sessionId: String,
    pub accountKey: String,
    pub viewerFingerprint: String,
    pub hostFingerprint: String,
    pub shortCode: String,
    pub selfReportedName: String,
    pub mode: SessionMode,
    pub willReplaceActive: bool,
    pub createdAt: i64,
    pub expiresAt: i64,
}

/// 宿主机侧活跃会话摘要（供提示条与设置页展示）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveSessionSummary {
    pub sessionId: String,
    pub accountKey: String,
    pub viewerFingerprint: String,
    pub selfReportedName: String,
    pub mode: SessionMode,
    #[serde(default)]
    pub controlAllowed: bool,
    #[serde(default)]
    pub hostPausedControl: bool,
    pub trusted: bool,
    pub connected: bool,
    pub controlOpen: bool,
    pub mediaPath: Option<MediaPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relayBytes: Option<u64>,
    pub encoder: Option<String>,
    pub hardwareEncode: Option<bool>,
    pub captureBackend: Option<String>,
    pub startedAt: i64,
}

/// `GET /api/remoteDesktop/settings` 返回的宿主机管理视图。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSettingsView {
    pub enabled: bool,
    pub publicStunEnabled: bool,
    pub routePolicy: RoutePolicy,
    pub trustDays: u32,
    pub fixedUdpPort: Option<u16>,
    pub selfHostedServer: SelfHostedServer,
    pub unattendedPin: UnattendedPinStatus,
    pub supported: bool,
    pub hostFingerprint: Option<String>,
    pub hostIdentityError: Option<String>,
    pub missingPermission: Option<String>,
    pub virtualDisplayAvailable: bool,
    pub allowVirtualDisplay: bool,
    pub capabilities: HostCapabilities,
    pub platformNote: Option<String>,
    pub pending: Option<PendingSessionSummary>,
    pub activeSession: Option<ActiveSessionSummary>,
    pub trustedDevices: Vec<TrustedDevice>,
    pub audit: Vec<AuditEntry>,
}

/// `POST /api/remoteDesktop/settings/pin` 请求正文。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetPinRequest {
    #[serde(default)]
    pub pin: Option<Zeroizing<String>>,
    #[serde(default)]
    pub clear: bool,
    #[serde(default)]
    pub unlock: bool,
}

/// `POST /api/remoteDesktop/settings/confirm` 响应正文。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmSessionResponse {
    pub ok: bool,
    pub sessionId: String,
    pub allowed: bool,
    pub trusted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// `POST /api/remoteDesktop/settings/disconnect` 响应正文。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisconnectResponse {
    pub ok: bool,
    pub disconnected: bool,
}

/// `POST /api/remoteDesktop/settings/trusted/revoke` 响应正文。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevokeTrustedResponse {
    pub ok: bool,
    pub revoked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionPhase {
    Pending,
    Approved,
    Connected,
    Closed,
}

#[derive(Clone, Debug)]
enum SessionStreamItem {
    Line(String),
    Final(String),
}

struct SessionStreamHandle {
    streamId: u64,
    tx: mpsc::UnboundedSender<SessionStreamItem>,
}

struct SessionRecord {
    sessionId: String,
    accountKey: String,
    viewerFingerprint: String,
    hostFingerprint: String,
    shortCode: String,
    selfReportedDeviceName: String,
    mode: SessionMode,
    desiredMode: SessionMode,
    controlAllowed: bool,
    hostPausedControl: bool,
    pinVerified: bool,
    pinChallengeActive: Option<String>,
    displayId: Option<String>,
    videoCodecs: Vec<String>,
    viewportWidth: u32,
    viewportHeight: u32,
    offerSdp: Option<String>,
    phase: SessionPhase,
    trusted: bool,
    willReplaceActive: bool,
    createdAt: i64,
    expiresAt: Option<i64>,
    closedAt: Option<i64>,
    controlOpen: bool,
    mediaPath: Option<MediaPath>,
    relaySource: Option<RelaySource>,
    relayAcquireCount: u32,
    relayBytes: Option<u64>,
    relayUpgradedToFull: bool,
    relayRefreshStarted: bool,
    closeTx: watch::Sender<bool>,
    encoder: Option<String>,
    hardwareEncode: Option<bool>,
    captureBackend: Option<String>,
    lastStats: Option<SessionStatsSnapshot>,
    bufferedViewerCandidates: Vec<IceCandidateWire>,
    eventBuffer: VecDeque<String>,
    activeStream: Option<SessionStreamHandle>,
    worker: Option<Arc<WorkerSession>>,
    workerGeneration: u64,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct SessionStatsSnapshot {
    fps: f64,
    bitrateBps: u64,
    encodeMs: f64,
    width: u32,
    height: u32,
    framesSent: u64,
    absCaptureTimeEnabled: bool,
    relayBytes: Option<u64>,
}

impl SessionRecord {
    fn isClosed(&self) -> bool {
        self.phase == SessionPhase::Closed
    }

    fn notifyClosed(&self) {
        let _ = self.closeTx.send(true);
    }

    fn pendingSummary(&self) -> PendingSessionSummary {
        PendingSessionSummary {
            sessionId: self.sessionId.clone(),
            accountKey: self.accountKey.clone(),
            viewerFingerprint: self.viewerFingerprint.clone(),
            hostFingerprint: self.hostFingerprint.clone(),
            shortCode: self.shortCode.clone(),
            selfReportedName: self.selfReportedDeviceName.clone(),
            mode: self.mode,
            willReplaceActive: self.willReplaceActive,
            createdAt: self.createdAt,
            expiresAt: self.expiresAt.unwrap_or(self.createdAt),
        }
    }

    fn activeSummary(&self) -> ActiveSessionSummary {
        ActiveSessionSummary {
            sessionId: self.sessionId.clone(),
            accountKey: self.accountKey.clone(),
            viewerFingerprint: self.viewerFingerprint.clone(),
            selfReportedName: self.selfReportedDeviceName.clone(),
            mode: self.mode,
            controlAllowed: self.controlAllowed,
            hostPausedControl: self.hostPausedControl,
            trusted: self.trusted,
            connected: self.phase == SessionPhase::Connected,
            controlOpen: self.controlOpen,
            mediaPath: self.mediaPath,
            relayBytes: self.relayBytes,
            encoder: self.encoder.clone(),
            hardwareEncode: self.hardwareEncode,
            captureBackend: self.captureBackend.clone(),
            startedAt: self.createdAt,
        }
    }

    fn pushEvent(&mut self, value: &Value, isFinal: bool) {
        let mut line = value.to_string();
        line.push('\n');
        if self.eventBuffer.len() >= maxSessionEventBuffer {
            self.eventBuffer.pop_front();
        }
        self.eventBuffer.push_back(line.clone());

        if let Some(stream) = self.activeStream.as_ref() {
            let item = if isFinal {
                SessionStreamItem::Final(line)
            } else {
                SessionStreamItem::Line(line)
            };
            let _ = stream.tx.send(item);
        }
        if isFinal {
            self.activeStream = None;
        }
    }
}

struct PendingSlot {
    sessionId: String,
    expiresAt: i64,
    approving: bool,
}

#[derive(Default)]
struct ManagerState {
    sessions: HashMap<String, SessionRecord>,
    pending: Option<PendingSlot>,
    activeSessionId: Option<String>,
    rateLimits: HashMap<String, VecDeque<Instant>>,
    nextWorkerGen: u64,
}

impl ManagerState {
    fn nextGeneration(&mut self) -> u64 {
        self.nextWorkerGen = self.nextWorkerGen.saturating_add(1);
        self.nextWorkerGen
    }

    fn pruneClosedSessions(&mut self, now: i64) {
        let active = self.activeSessionId.as_deref();
        let pending = self.pending.as_ref().map(|p| p.sessionId.as_str());
        let mut closedIds: Vec<(String, i64)> = self
            .sessions
            .values()
            .filter(|s| {
                s.isClosed()
                    && Some(s.sessionId.as_str()) != active
                    && Some(s.sessionId.as_str()) != pending
            })
            .map(|s| (s.sessionId.clone(), s.closedAt.unwrap_or(s.createdAt)))
            .collect();

        for (id, closedAt) in &closedIds {
            if now.saturating_sub(*closedAt) >= closedSessionTtlMs {
                self.sessions.remove(id);
            }
        }

        closedIds.retain(|(id, _)| self.sessions.contains_key(id));
        if closedIds.len() > maxClosedSessionRetained {
            closedIds.sort_by_key(|(_, closedAt)| *closedAt);
            let removeCount = closedIds.len() - maxClosedSessionRetained;
            for (id, _) in closedIds.into_iter().take(removeCount) {
                self.sessions.remove(&id);
            }
        }
    }
}

struct ProbeCache {
    result: Option<(Instant, ProbeResult)>,
}

struct OnDrop<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        if let Some(callback) = self.0.take() {
            callback();
        }
    }
}

/// 确认流程 RAII 守卫：未显式 `disarm()` 时，在早退、任务取消或 panic 路径自动复位
/// 匹配 `sessionId` 的 `pending.approving = false`，防止待确认槽位永久锁死。
struct ApprovingGuard {
    manager: Arc<RemoteDesktopManager>,
    sessionId: String,
    armed: bool,
}

impl ApprovingGuard {
    fn new(manager: Arc<RemoteDesktopManager>, sessionId: String) -> Self {
        Self {
            manager,
            sessionId,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for ApprovingGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut state = self.manager.state.lock();
        if let Some(pending) = state.pending.as_mut()
            && pending.sessionId == self.sessionId
        {
            pending.approving = false;
        }
    }
}

/// 宿主机桌面远程控制中枢（经 `Arc<Self>` 在控制面路由与后台任务间共享）。
pub struct RemoteDesktopManager {
    dataDir: PathBuf,
    hostDeviceId: OnceLock<String>,
    settings: SettingsHandle,
    security: Arc<SecurityStore>,
    shell: Arc<dyn Shell>,
    probeCache: Mutex<ProbeCache>,
    state: Mutex<ManagerState>,
    hostStreams: Mutex<HashMap<u64, mpsc::UnboundedSender<String>>>,
    nextStreamId: AtomicU64,
    shuttingDown: AtomicBool,
}

impl RemoteDesktopManager {
    pub fn new(dataDir: PathBuf, vaultProfile: String, shell: Arc<dyn Shell>) -> Arc<Self> {
        let settings = SettingsHandle::new(dataDir.clone());
        let security = Arc::new(SecurityStore::new(dataDir.clone(), vaultProfile));
        Arc::new(Self {
            dataDir,
            hostDeviceId: OnceLock::new(),
            settings,
            security,
            shell,
            probeCache: Mutex::new(ProbeCache { result: None }),
            state: Mutex::new(ManagerState::default()),
            hostStreams: Mutex::new(HashMap::new()),
            nextStreamId: AtomicU64::new(1),
            shuttingDown: AtomicBool::new(false),
        })
    }

    async fn resolveHostDeviceId(&self) -> String {
        if let Some(cached) = self.hostDeviceId.get() {
            return cached.clone();
        }
        let dataDir = self.dataDir.clone();
        let resolved = tokio::task::spawn_blocking(move || {
            crate::routes::mobileLink::identity::getUniqueDeviceId(&dataDir)
        })
        .await
        .unwrap_or_else(|_| {
            crate::routes::mobileLink::identity::getUniqueDeviceId(&self.dataDir)
        });
        self.hostDeviceId.get_or_init(|| resolved).clone()
    }

    async fn getProbe(&self, forceRefresh: bool) -> ProbeResult {
        if !forceRefresh
            && let Some((at, cached)) = &self.probeCache.lock().result
            && (cfg!(windows) || at.elapsed() < Duration::from_secs(15))
        {
            return cached.clone();
        }
        let fresh = runProbe().await;
        self.probeCache.lock().result = Some((Instant::now(), fresh.clone()));
        fresh
    }

    async fn loadHostFingerprint(&self) -> Result<String, String> {
        let security = Arc::clone(&self.security);
        tokio::task::spawn_blocking(move || security.hostFingerprint())
            .await
            .map_err(|_| "加载宿主机远程控制证书指纹失败".to_owned())?
    }

    async fn loadHostDtls(&self) -> Result<HostDtlsMaterial, String> {
        let security = Arc::clone(&self.security);
        tokio::task::spawn_blocking(move || security.ensureHostDtls())
            .await
            .map_err(|_| "加载宿主机远程控制证书材料失败".to_owned())?
    }

    /// 查询宿主机远控能力、总开关与 ICE 服务器列表（`GET /api/remoteDesktop/status`）。
    pub async fn status(&self, refreshProbe: bool) -> RemoteDesktopStatus {
        self.expirePendingIfNeeded();
        let settings = self.settings.get();
        let probe = self.getProbe(refreshProbe).await;
        let supported = probe.supported;

        let mut hostFingerprint = None;
        let mut identityNote = None;
        if settings.enabled {
            match self.loadHostFingerprint().await {
                Ok(fp) => hostFingerprint = Some(fp),
                Err(err) => identityNote = Some(err),
            }
        }

        let platformNote = if !supported {
            probe.platformNote.clone()
        } else {
            identityNote.or(probe.platformNote.clone())
        };

        let hostDeviceId = self.resolveHostDeviceId().await;
        let activeSession = self.state.lock().activeSessionId.is_some();
        let iceServers = buildInitialStunIceServers(&settings);

        RemoteDesktopStatus {
            enabled: settings.enabled,
            supported,
            hostDeviceId,
            hostFingerprint,
            capabilities: probe.toCapabilities(),
            routePolicy: settings.routePolicy,
            iceServers,
            publicStunEnabled: settings.publicStunEnabled,
            selfHostedConfigured: settings.selfHostedServer.is_some(),
            activeSession,
            platformNote,
        }
    }

    /// 创建远控会话（`POST /api/remoteDesktop/sessions`），立即返回，绝不阻塞等待本机确认。
    pub async fn createSession(
        self: &Arc<Self>,
        accountKey: String,
        request: CreateSessionRequest,
        headerDeviceName: Option<&str>,
    ) -> Result<CreateSessionResponse, ManagerError> {
        if self.shuttingDown.load(Ordering::Acquire) {
            return Err(ManagerError::unavailable("宿主机正在关闭，无法建立远控会话"));
        }

        self.expirePendingIfNeeded();

        let settings = self.settings.get();
        if !settings.enabled {
            return Err(ManagerError::forbidden("宿主机未开启远程控制"));
        }

        let offerSdp = request.offerSdp;
        if offerSdp.trim().is_empty() || offerSdp.len() > maxOfferSdpBytes {
            return Err(ManagerError::bad("SDP Offer 无效或超出长度上限"));
        }
        let viewerFingerprint =
            extractSdpFingerprint(&offerSdp).map_err(ManagerError::bad)?;

        let (viewportWidth, viewportHeight) = normalizeViewport(request.viewport)?;
        let displayId = normalizeDisplayId(request.displayId)?;
        let rawDeviceName = request
            .viewerName
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                request
                    .deviceName
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
            })
            .or(headerDeviceName)
            .unwrap_or("");
        let selfReportedDeviceName = sanitizeDeviceName(rawDeviceName);

        // 先做账号限频与待确认槽位预检。
        {
            let mut state = self.state.lock();
            checkRateLimit(&mut state.rateLimits, &accountKey)?;
            if let Some(pending) = state.pending.as_ref()
                && (pending.approving || pending.expiresAt > nowMillis())
            {
                return Err(ManagerError::conflict(
                    "宿主机正等待另一台设备确认，请稍后再试",
                ));
            }
        }

        // 在限频之后复核可变的系统权限，不让过期的探测结果放行新会话。
        if request.videoCodecs.len() > 4 || displayId.as_deref() == Some("virtual") {
            return Err(ManagerError::bad("会话媒体参数无效"));
        }
        let mut videoCodecs = Vec::new();
        if !cfg!(windows) || !request.videoCodecs.is_empty() || displayId.is_some() {
            let probe = self.getProbe(!cfg!(windows) || displayId.is_some()).await;
            if displayId.as_ref().is_some_and(|id| !probe.displays.iter().any(|d| d.id == *id)) {
                return Err(ManagerError::bad("所选显示器已不可用"));
            }
            for (codec, name) in [(super::VideoCodec::Av1, "av1"), (super::VideoCodec::Hevc, "hevc")] {
                if request.videoCodecs.contains(&codec) && probe.videoCodecs.contains(&codec) {
                    videoCodecs.push(name.to_owned());
                }
            }
            if !probe.supported || (request.mode == SessionMode::Control && !probe.controlSupported) {
                return Err(ManagerError::unavailable(
                    probe.platformNote.unwrap_or_else(|| "当前桌面不支持请求的远控模式".into()),
                ));
            }
        }

        // 在锁外加载宿主机权威设备标识与持久 DTLS 证书材料。
        let hostDeviceId = self.resolveHostDeviceId().await;
        let hostMaterial = self
            .loadHostDtls()
            .await
            .map_err(ManagerError::unavailable)?;
        let hostFingerprint = hostMaterial.fingerprint.clone();
        let shortCode = deriveShortCode(&hostFingerprint, &viewerFingerprint)
            .map_err(ManagerError::bad)?;

        // 查询设备信任状态与无人值守 PIN 门禁（磁盘与钥匙串读，在锁外执行）。
        let securityForTrust = Arc::clone(&self.security);
        let acctForTrust = accountKey.clone();
        let viewerFpForTrust = viewerFingerprint.clone();
        let hostFpForTrust = hostFingerprint.clone();
        let requireHostConfirm = request.requireHostConfirm;
        let (isTrustedDevice, pinGateResult) = tokio::task::spawn_blocking(move || {
            let trusted = !requireHostConfirm
                && securityForTrust.isTrusted(&acctForTrust, &viewerFpForTrust, &hostFpForTrust);
            let gate = if trusted {
                securityForTrust.checkUnattendedPinGate()
            } else {
                Ok(UnattendedGateState::NotConfigured)
            };
            (trusted, gate)
        })
        .await
        .unwrap_or_else(|_| (false, Ok(UnattendedGateState::NotConfigured)));

        let pinGate = pinGateResult.map_err(ManagerError::unavailable)?;

        let sessionId = Uuid::new_v4().to_string();
        let now = nowMillis();
        let iceServers = buildInitialStunIceServers(&settings);

        let mut pinChallengeOpt: Option<PinChallengeSpec> = None;
        let mut pinRequired = false;
        let mut hardLockedFallback = false;

        if isTrustedDevice {
            match pinGate {
                UnattendedGateState::SoftLocked { retryAfterSecs } => {
                    let waitMinutes = retryAfterSecs.div_ceil(60).max(1);
                    let rejectMsg = format!(
                        "无人值守密码连续输错过多已暂时锁定，请在约 {waitMinutes} 分钟后再试或于宿主机本机解锁"
                    );
                    self.recordAuditAsync(AuditEntry {
                        id: sessionId.clone(),
                        accountKey,
                        viewerFingerprint,
                        selfReportedDeviceName,
                        startedAt: now,
                        endedAt: Some(now),
                        durationMs: Some(0),
                        mediaPath: None,
                        relayBytes: None,
                        mode: request.mode,
                        outcome: "pin_soft_locked".to_owned(),
                    });
                    self.broadcastHostEvent(&json!({
                        "type": "warning",
                        "code": "pin_locked",
                        "sessionId": sessionId,
                        "message": rejectMsg,
                    }));
                    return Err(ManagerError::withCode(
                        StatusCode::LOCKED,
                        "PIN_LOCKED",
                        rejectMsg,
                    ));
                }
                UnattendedGateState::HardLocked => {
                    hardLockedFallback = true;
                }
                UnattendedGateState::Ready {
                    challenge,
                    saltHex,
                    iterations,
                } => {
                    pinRequired = true;
                    pinChallengeOpt = Some(PinChallengeSpec {
                        challenge,
                        saltHex,
                        iterations,
                    });
                }
                UnattendedGateState::NotConfigured => {}
            }
        }

        let controlAllowedAuto = pinRequired && request.mode == SessionMode::Control;
        let canAutoApproveWithoutPending = !request.requireHostConfirm
            && isTrustedDevice
            && !hardLockedFallback
            && (pinRequired || request.mode == SessionMode::ViewOnly);

        enum CreateBranch {
            Pending {
                summary: PendingSessionSummary,
                expiresAt: i64,
                willReplaceActive: bool,
            },
            AutoApproved {
                activeSummary: ActiveSessionSummary,
                initialMode: SessionMode,
                controlAllowed: bool,
                pinChallenge: Option<PinChallengeSpec>,
            },
        }

        let branch = {
            let mut state = self.state.lock();
            // 二次核查避免钥匙串异步读取期间产生并发竞态。
            if !self.settings.get().enabled {
                return Err(ManagerError::forbidden("宿主机未开启远程控制"));
            }
            if let Some(pending) = state.pending.as_ref()
                && (pending.approving || pending.expiresAt > now)
            {
                return Err(ManagerError::conflict(
                    "宿主机正等待另一台设备确认，请稍后再试",
                ));
            }

            let hasActive = state.activeSessionId.is_some();
            let autoApprove = canAutoApproveWithoutPending && !hasActive;
            let willReplaceActive = hasActive;

            if autoApprove {
                let effectiveMode = if controlAllowedAuto {
                    SessionMode::Control
                } else {
                    SessionMode::ViewOnly
                };
                let pinChallengeActive = pinChallengeOpt.as_ref().map(|c| c.challenge.clone());
                let mut record = SessionRecord {
                    sessionId: sessionId.clone(),
                    accountKey: accountKey.clone(),
                    viewerFingerprint: viewerFingerprint.clone(),
                    hostFingerprint: hostFingerprint.clone(),
                    shortCode: shortCode.clone(),
                    selfReportedDeviceName: selfReportedDeviceName.clone(),
                    mode: effectiveMode,
                    desiredMode: effectiveMode,
                    controlAllowed: controlAllowedAuto,
                    hostPausedControl: false,
                    pinVerified: !pinRequired,
                    pinChallengeActive,
                    displayId: displayId.clone(),
                    videoCodecs: videoCodecs.clone(),
                    viewportWidth,
                    viewportHeight,
                    offerSdp: None,
                    phase: SessionPhase::Approved,
                    trusted: true,
                    willReplaceActive: false,
                    createdAt: now,
                    expiresAt: None,
                    closedAt: None,
                    controlOpen: false,
                    mediaPath: None,
                    relaySource: None,
                    relayAcquireCount: 0,
                    relayBytes: None,
                    relayUpgradedToFull: false,
                    relayRefreshStarted: false,
                    closeTx: watch::channel(false).0,
                    encoder: None,
                    hardwareEncode: None,
                    captureBackend: None,
                    lastStats: None,
                    bufferedViewerCandidates: Vec::new(),
                    eventBuffer: VecDeque::new(),
                    activeStream: None,
                    worker: None,
                    workerGeneration: 0,
                };
                record.pushEvent(
                    &json!({
                        "type": "state",
                        "sessionId": sessionId,
                        "state": "approved",
                        "hostFingerprint": hostFingerprint,
                        "shortCode": shortCode,
                        "pinRequired": pinRequired,
                        "mode": effectiveMode,
                    }),
                    false,
                );
                record.pushEvent(
                    &json!({
                        "type": "confirmed",
                        "sessionId": sessionId,
                        "trusted": true,
                        "mode": effectiveMode,
                    }),
                    false,
                );
                let activeSummary = record.activeSummary();
                state.activeSessionId = Some(sessionId.clone());
                state.sessions.insert(sessionId.clone(), record);
                state.pruneClosedSessions(now);
                CreateBranch::AutoApproved {
                    activeSummary,
                    initialMode: effectiveMode,
                    controlAllowed: controlAllowedAuto,
                    pinChallenge: pinChallengeOpt,
                }
            } else {
                let expiresAt = now.saturating_add(pendingConfirmTimeoutMs);
                let mut record = SessionRecord {
                    sessionId: sessionId.clone(),
                    accountKey: accountKey.clone(),
                    viewerFingerprint: viewerFingerprint.clone(),
                    hostFingerprint: hostFingerprint.clone(),
                    shortCode: shortCode.clone(),
                    selfReportedDeviceName: selfReportedDeviceName.clone(),
                    mode: request.mode,
                    desiredMode: request.mode,
                    controlAllowed: false,
                    hostPausedControl: false,
                    pinVerified: true,
                    pinChallengeActive: None,
                    displayId: displayId.clone(),
                    videoCodecs: videoCodecs.clone(),
                    viewportWidth,
                    viewportHeight,
                    offerSdp: Some(offerSdp.clone()),
                    phase: SessionPhase::Pending,
                    trusted: false,
                    willReplaceActive,
                    createdAt: now,
                    expiresAt: Some(expiresAt),
                    closedAt: None,
                    controlOpen: false,
                    mediaPath: None,
                    relaySource: None,
                    relayAcquireCount: 0,
                    relayBytes: None,
                    relayUpgradedToFull: false,
                    relayRefreshStarted: false,
                    closeTx: watch::channel(false).0,
                    encoder: None,
                    hardwareEncode: None,
                    captureBackend: None,
                    lastStats: None,
                    bufferedViewerCandidates: Vec::new(),
                    eventBuffer: VecDeque::new(),
                    activeStream: None,
                    worker: None,
                    workerGeneration: 0,
                };
                record.pushEvent(
                    &json!({
                        "type": "state",
                        "sessionId": sessionId,
                        "state": "pending",
                        "hostFingerprint": hostFingerprint,
                        "shortCode": shortCode,
                        "expiresAt": expiresAt,
                        "willReplaceActive": willReplaceActive,
                    }),
                    false,
                );
                let summary = record.pendingSummary();
                state.pending = Some(PendingSlot {
                    sessionId: sessionId.clone(),
                    expiresAt,
                    approving: false,
                });
                state.sessions.insert(sessionId.clone(), record);
                state.pruneClosedSessions(now);
                CreateBranch::Pending {
                    summary,
                    expiresAt,
                    willReplaceActive,
                }
            }
        };

        let initialOutcome = match &branch {
            CreateBranch::Pending { .. } => "pending",
            CreateBranch::AutoApproved { .. } => "approved_trusted",
        };
        let auditEntry = AuditEntry {
            id: sessionId.clone(),
            accountKey: accountKey.clone(),
            viewerFingerprint: viewerFingerprint.clone(),
            selfReportedDeviceName: selfReportedDeviceName.clone(),
            startedAt: now,
            endedAt: None,
            durationMs: None,
            mediaPath: None,
            relayBytes: None,
            mode: request.mode,
            outcome: initialOutcome.to_owned(),
        };
        self.recordAuditAsync(auditEntry);

        match branch {
            CreateBranch::Pending {
                summary,
                expiresAt,
                willReplaceActive,
            } => {
                // 待确认阶段不持有私钥，立刻销毁材料。
                drop(hostMaterial);
                if hardLockedFallback {
                    self.broadcastHostEvent(&json!({
                        "type": "warning",
                        "code": "pin_hard_locked",
                        "sessionId": sessionId,
                        "message": "无人值守密码累计输错已达上限并停用，本次连接已转为本机确认，请在设置中解锁",
                    }));
                }
                self.broadcastHostEvent(&json!({
                    "type": "pending",
                    "pending": summary,
                }));
                // 唤醒无窗常驻的宿主机窗口以展示确认弹窗。
                self.shell.activateWindow();

                // 启动 60 秒确认超时定时器。
                let manager = Arc::clone(self);
                let pendingId = sessionId.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(pendingConfirmTimeoutMs as u64)).await;
                    manager.timeoutPendingSession(&pendingId);
                });

                Ok(CreateSessionResponse {
                    sessionId,
                    state: "pending",
                    hostDeviceId,
                    hostFingerprint,
                    viewerFingerprint,
                    shortCode,
                    mode: request.mode,
                    trusted: false,
                    pinRequired: false,
                    willReplaceActive,
                    expiresAt,
                    iceServers,
                })
            }
            CreateBranch::AutoApproved {
                activeSummary,
                initialMode,
                controlAllowed,
                pinChallenge,
            } => {
                self.broadcastHostEvent(&json!({
                    "type": "sessionUpdated",
                    "activeSession": activeSummary,
                }));

                // 立即在后台拉起媒体工作进程，不阻塞当前 HTTP 响应。
                let manager = Arc::clone(self);
                let sid = sessionId.clone();
                let expectedFp = viewerFingerprint.clone();
                tokio::spawn(async move {
                    manager
                        .launchWorker(
                            sid,
                            hostMaterial,
                            expectedFp,
                            offerSdp,
                            displayId,
                            viewportWidth,
                            viewportHeight,
                            initialMode,
                            controlAllowed,
                            pinChallenge,
                        )
                        .await;
                });

                Ok(CreateSessionResponse {
                    sessionId,
                    state: "approved",
                    hostDeviceId,
                    hostFingerprint,
                    viewerFingerprint,
                    shortCode,
                    mode: initialMode,
                    trusted: true,
                    pinRequired,
                    willReplaceActive: false,
                    expiresAt: 0,
                    iceServers,
                })
            }
        }
    }

    /// 订阅查看端会话事件流（`GET /api/remoteDesktop/sessions/{id}/events`）。
    ///
    /// 单会话同时仅保留一条事件流（§7.2），新订阅立即替换并关闭旧流。
    pub fn subscribeSessionEvents(
        self: &Arc<Self>,
        sessionId: &str,
        accountKey: &str,
    ) -> Result<Response, ManagerError> {
        self.expirePendingIfNeeded();

        let streamId = self.nextStreamId.fetch_add(1, Ordering::Relaxed);
        let (replay, rxOpt) = {
            let mut state = self.state.lock();
            let Some(session) = state.sessions.get_mut(sessionId) else {
                return Err(ManagerError::notFound("远控会话不存在"));
            };
            if session.accountKey != accountKey {
                return Err(ManagerError::forbidden("无权访问该远控会话"));
            }
            let replay = session.eventBuffer.clone();
            if session.isClosed() {
                (replay, None)
            } else {
                let (tx, rx) = mpsc::unbounded_channel::<SessionStreamItem>();
                // 替换旧发送端时自动 drop 旧 sender，旧流读端立刻收 None 退出。
                session.activeStream = Some(SessionStreamHandle { streamId, tx });
                (replay, Some(rx))
            }
        };

        let manager = Arc::clone(self);
        let ownedSessionId = sessionId.to_owned();
        let guard = OnDrop(Some(move || {
            let mut state = manager.state.lock();
            if let Some(session) = state.sessions.get_mut(&ownedSessionId)
                && session
                    .activeStream
                    .as_ref()
                    .is_some_and(|h| h.streamId == streamId)
            {
                session.activeStream = None;
            }
        }));

        struct StreamState<F: FnOnce()> {
            queued: VecDeque<String>,
            rx: Option<mpsc::UnboundedReceiver<SessionStreamItem>>,
            heartbeat: tokio::time::Interval,
            done: bool,
            _guard: OnDrop<F>,
        }

        let mut heartbeat = interval_at(
            TokioInstant::now() + heartbeatInterval,
            heartbeatInterval,
        );
        heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);

        let initialDone = rxOpt.is_none();
        let st = StreamState {
            queued: replay,
            rx: rxOpt,
            heartbeat,
            done: initialDone,
            _guard: guard,
        };

        let bodyStream = stream::unfold(st, |mut st| async move {
            if let Some(line) = st.queued.pop_front() {
                return Some((Ok::<_, Infallible>(Bytes::from(line)), st));
            }
            if st.done {
                return None;
            }
            let rx = st.rx.as_mut()?;
            tokio::select! {
                biased;
                maybeItem = rx.recv() => match maybeItem {
                    Some(SessionStreamItem::Line(line)) => {
                        Some((Ok(Bytes::from(line)), st))
                    }
                    Some(SessionStreamItem::Final(line)) => {
                        st.done = true;
                        Some((Ok(Bytes::from(line)), st))
                    }
                    None => None,
                },
                _ = st.heartbeat.tick() => {
                    Some((Ok(Bytes::from_static(b"{\"type\":\"heartbeat\"}\n")), st))
                }
            }
        });

        Ok(buildNdjsonResponse(bodyStream))
    }

    /// 查看端提交 ICE 候选（`POST /api/remoteDesktop/sessions/{id}/candidates`）。
    pub fn addViewerCandidates(
        &self,
        sessionId: &str,
        accountKey: &str,
        candidates: Vec<IceCandidateWire>,
    ) -> Result<usize, ManagerError> {
        self.expirePendingIfNeeded();

        if candidates.len() > maxBufferedCandidates {
            return Err(ManagerError::bad("单次提交的 ICE 候选数量超出上限"));
        }
        for item in &candidates {
            if item.candidate.len() > 4096 || item.candidate.contains(['\0', '\r', '\n']) {
                return Err(ManagerError::bad("ICE 候选格式无效"));
            }
            if let Some(mid) = &item.sdpMid
                && (mid.len() > 128 || mid.contains(['\0', '\r', '\n']))
            {
                return Err(ManagerError::bad("ICE 候选 sdpMid 格式无效"));
            }
        }
        if candidates.is_empty() {
            let state = self.state.lock();
            let Some(session) = state.sessions.get(sessionId) else {
                return Err(ManagerError::notFound("远控会话不存在"));
            };
            if session.accountKey != accountKey {
                return Err(ManagerError::forbidden("无权访问该远控会话"));
            }
            if session.isClosed() {
                return Err(ManagerError::conflict("远控会话已结束"));
            }
            return Ok(0);
        }

        let forwardWorker: Option<Arc<WorkerSession>> = {
            let mut state = self.state.lock();
            let Some(session) = state.sessions.get_mut(sessionId) else {
                return Err(ManagerError::notFound("远控会话不存在"));
            };
            if session.accountKey != accountKey {
                return Err(ManagerError::forbidden("无权访问该远控会话"));
            }
            if session.isClosed() {
                return Err(ManagerError::conflict("远控会话已结束"));
            }
            if let Some(worker) = session.worker.as_ref() {
                Some(Arc::clone(worker))
            } else {
                let remaining = maxBufferedCandidates
                    .saturating_sub(session.bufferedViewerCandidates.len());
                let takeCount = candidates.len().min(remaining);
                session
                    .bufferedViewerCandidates
                    .extend(candidates.into_iter().take(takeCount));
                return Ok(takeCount);
            }
        };

        if let Some(worker) = forwardWorker {
            let count = candidates.len();
            worker
                .send(HostToWorker::AddCandidates { candidates })
                .map_err(|_| ManagerError::unavailable("媒体工作进程暂不可用"))?;
            return Ok(count);
        }
        Ok(0)
    }

    /// 查看端发起 ICE restart（`POST /api/remoteDesktop/sessions/{id}/offer`）。
    ///
    /// 强制校验查看端 DTLS 指纹与初始会话完全一致；一旦不符立即终止会话与工作进程并记录审计。
    pub async fn reoffer(
        &self,
        sessionId: &str,
        accountKey: &str,
        offerSdp: String,
    ) -> Result<(), ManagerError> {
        self.expirePendingIfNeeded();

        if offerSdp.trim().is_empty() || offerSdp.len() > maxOfferSdpBytes {
            return Err(ManagerError::bad("SDP Offer 无效或超出长度上限"));
        }
        let newFingerprint = extractSdpFingerprint(&offerSdp).map_err(ManagerError::bad)?;

        let (workerToForward, expectedFp, mismatchWorker) = {
            let mut state = self.state.lock();
            let Some(session) = state.sessions.get_mut(sessionId) else {
                return Err(ManagerError::notFound("远控会话不存在"));
            };
            if session.accountKey != accountKey {
                return Err(ManagerError::forbidden("无权访问该远控会话"));
            }
            match session.phase {
                SessionPhase::Pending => {
                    return Err(ManagerError::conflict("远控会话尚未经宿主机确认"));
                }
                SessionPhase::Closed => {
                    return Err(ManagerError::conflict("远控会话已结束"));
                }
                SessionPhase::Approved | SessionPhase::Connected => {}
            }

            if !fingerprintsMatch(&newFingerprint, &session.viewerFingerprint) {
                let now = nowMillis();
                let startedAt = session.createdAt;
                let mediaPath = session.mediaPath;
                let relayBytes = session.relayBytes;
                session.phase = SessionPhase::Closed;
                session.closedAt = Some(now);
                session.notifyClosed();
                let killedWorker = session.worker.take();
                session.pushEvent(
                    &json!({
                        "type": "error",
                        "sessionId": sessionId,
                        "code": "fingerprint_mismatch",
                        "message": "查看端证书指纹与初始会话不一致，已强制终止会话",
                    }),
                    false,
                );
                session.pushEvent(
                    &json!({
                        "type": "closed",
                        "sessionId": sessionId,
                        "reason": "fingerprint_mismatch",
                    }),
                    true,
                );
                if state.activeSessionId.as_deref() == Some(sessionId) {
                    state.activeSessionId = None;
                }
                (None, None, Some((killedWorker, startedAt, now, mediaPath, relayBytes)))
            } else {
                let Some(worker) = session.worker.as_ref().map(Arc::clone) else {
                    return Err(ManagerError::conflict("媒体工作进程尚未就绪，请稍后重试"));
                };
                // ICE restart 开始新一轮协商，清理旧的建连回放缓冲避免重放过期 Answer。
                session.eventBuffer.clear();
                (Some(worker), Some(session.viewerFingerprint.clone()), None)
            }
        };

        if let Some((killedWorker, startedAt, now, mediaPath, relayBytes)) = mismatchWorker {
            self.finishAuditAsync(
                sessionId,
                startedAt,
                now,
                "fingerprint_mismatch",
                mediaPath,
                relayBytes,
            );
            self.broadcastHostEvent(&json!({
                "type": "sessionClosed",
                "sessionId": sessionId,
                "reason": "fingerprint_mismatch",
            }));
            if let Some(worker) = killedWorker {
                stopWorkerAsync(worker, "fingerprint_mismatch").await;
            }
            return Err(ManagerError::withCode(
                StatusCode::FORBIDDEN,
                "FINGERPRINT_MISMATCH",
                "查看端证书指纹与初始会话不一致，已强制终止会话",
            ));
        }

        if let (Some(worker), Some(expectedViewerFingerprint)) = (workerToForward, expectedFp) {
            worker
                .send(HostToWorker::Reoffer {
                    offerSdp,
                    expectedViewerFingerprint,
                })
                .map_err(|_| ManagerError::unavailable("媒体工作进程已断开，请重新发起连接"))?;
        }
        Ok(())
    }

    /// 宿主机确认或自动批准后，按需为当前会话签发自建 TURN 短期凭据（`POST /api/remoteDesktop/sessions/{id}/relay`）。
    pub async fn acquireSessionRelay(
        self: &Arc<Self>,
        sessionId: &str,
        accountKey: &str,
    ) -> Result<RelayIceResponse, ManagerError> {
        self.expirePendingIfNeeded();

        let settings = self.settings.get();
        if settings.routePolicy == RoutePolicy::DirectOnly {
            return Err(ManagerError::withCode(
                StatusCode::CONFLICT,
                "RELAY_DISABLED",
                "宿主机选路策略为仅直连，已禁止使用中转",
            ));
        }
        if settings.selfHostedServer.is_none() {
            return Err(ManagerError::withCode(
                StatusCode::NOT_FOUND,
                "RELAY_NOT_CONFIGURED",
                "宿主机尚未配置自建中转服务器",
            ));
        }

        let initialIsFullyVerified = {
            let state = self.state.lock();
            let Some(session) = state.sessions.get(sessionId) else {
                return Err(ManagerError::notFound("远控会话不存在"));
            };
            if session.accountKey != accountKey {
                return Err(ManagerError::forbidden("无权操作该远控会话"));
            }
            match session.phase {
                SessionPhase::Pending => {
                    return Err(ManagerError::withCode(
                        StatusCode::CONFLICT,
                        "SESSION_NOT_APPROVED",
                        "宿主机尚未确认当前会话，暂不可申请中转凭据",
                    ));
                }
                SessionPhase::Closed => {
                    return Err(ManagerError::conflict("远控会话已结束"));
                }
                SessionPhase::Approved | SessionPhase::Connected => {}
            }
            if session.relayAcquireCount >= maxRelayAcquiresPerSession {
                return Err(ManagerError::tooMany("当前会话申请中转次数已达上限，请重新发起连接"));
            }
            session.phase == SessionPhase::Connected && session.pinVerified
        };

        let securityForSecret = Arc::clone(&self.security);
        let secretOpt = tokio::task::spawn_blocking(move || securityForSecret.loadTurnSecret())
            .await
            .map_err(|_| ManagerError::unavailable("读取自建 TURN 共享密钥失败"))?
            .map_err(ManagerError::unavailable)?;
        let Some(secret) = secretOpt else {
            return Err(ManagerError::withCode(
                StatusCode::NOT_FOUND,
                "RELAY_NOT_CONFIGURED",
                "宿主机系统钥匙串中缺少自建 TURN 共享密钥",
            ));
        };

        let randomTag = generateRandomHex16().map_err(ManagerError::unavailable)?;
        let freshSettings = self.settings.get();
        if freshSettings.selfHostedServer.is_none() {
            return Err(ManagerError::withCode(
                StatusCode::NOT_FOUND,
                "RELAY_NOT_CONFIGURED",
                "宿主机尚未配置自建中转服务器",
            ));
        }

        let nowSecs = nowUnixSecs();
        let initialTtl = if initialIsFullyVerified {
            turnCredentialTtlSecs
        } else {
            turnBootstrapCredentialTtlSecs
        };
        let mut cred = issueTurnCredential(&secret, &randomTag, nowSecs, initialTtl);

        let (workerOpt, closeRxToStart) = {
            let mut state = self.state.lock();
            let Some(session) = state.sessions.get_mut(sessionId) else {
                return Err(ManagerError::notFound("远控会话不存在"));
            };
            if session.accountKey != accountKey || session.isClosed() {
                return Err(ManagerError::conflict("远控会话已结束"));
            }
            if session.phase == SessionPhase::Pending {
                return Err(ManagerError::withCode(
                    StatusCode::CONFLICT,
                    "SESSION_NOT_APPROVED",
                    "宿主机尚未确认当前会话，暂不可申请中转凭据",
                ));
            }
            if session.relayAcquireCount >= maxRelayAcquiresPerSession {
                return Err(ManagerError::tooMany("当前会话申请中转次数已达上限，请重新发起连接"));
            }
            let isFullyVerified = session.phase == SessionPhase::Connected && session.pinVerified;
            if isFullyVerified && !initialIsFullyVerified {
                cred = issueTurnCredential(&secret, &randomTag, nowSecs, turnCredentialTtlSecs);
            }
            session.relayAcquireCount += 1;
            session.relaySource = Some(RelaySource::SelfHosted);
            let closeRx = if isFullyVerified {
                session.relayUpgradedToFull = true;
                if !session.relayRefreshStarted {
                    session.relayRefreshStarted = true;
                    Some(session.closeTx.subscribe())
                } else {
                    None
                }
            } else {
                None
            };
            (session.worker.clone(), closeRx)
        };

        let iceServers = buildSessionTurnIceServers(&freshSettings, &cred);
        if iceServers.is_empty() {
            return Err(ManagerError::withCode(
                StatusCode::NOT_FOUND,
                "RELAY_NOT_CONFIGURED",
                "宿主机尚未配置自建中转服务器",
            ));
        }

        if let Some(worker) = workerOpt {
            let _ = worker.send(HostToWorker::SetRelaySource {
                source: RelaySource::SelfHosted,
            });
        }

        if let Some(closeRx) = closeRxToStart {
            let manager = Arc::clone(self);
            let sid = sessionId.to_owned();
            tokio::spawn(async move {
                manager.runRelayCredentialRefreshLoop(sid, closeRx).await;
            });
        }

        Ok(RelayIceResponse {
            iceServers,
            expiresAt: cred.expiresAt,
            relaySource: RelaySource::SelfHosted,
        })
    }

    async fn upgradeBootstrapRelayAndStartRefresh(
        self: Arc<Self>,
        sessionId: String,
        worker: Arc<WorkerSession>,
        closeRx: watch::Receiver<bool>,
    ) {
        if *closeRx.borrow() || self.shuttingDown.load(Ordering::Acquire) {
            return;
        }
        let currentSettings = self.settings.get();
        if currentSettings.selfHostedServer.is_none()
            || currentSettings.routePolicy == RoutePolicy::DirectOnly
        {
            return;
        }
        let security = Arc::clone(&self.security);
        let secretOpt = match tokio::task::spawn_blocking(move || security.loadTurnSecret()).await {
            Ok(Ok(Some(s))) => Some(s),
            _ => None,
        };
        if let Some(secret) = secretOpt
            && let Ok(tag) = generateRandomHex16()
        {
            let cred = issueTurnCredential(&secret, &tag, nowUnixSecs(), turnCredentialTtlSecs);
            let iceServers = buildSessionTurnIceServers(&currentSettings, &cred);
            if !iceServers.is_empty() {
                let _ = worker.send(HostToWorker::RefreshIceServers { iceServers });
            }
        }
        self.runRelayCredentialRefreshLoop(sessionId, closeRx).await;
    }

    async fn runRelayCredentialRefreshLoop(
        self: Arc<Self>,
        sessionId: String,
        mut closeRx: watch::Receiver<bool>,
    ) {
        let sleepSecs = turnCredentialTtlSecs
            .saturating_sub(turnCredentialRefreshLeadSecs)
            .max(60);
        loop {
            if *closeRx.borrow() || self.shuttingDown.load(Ordering::Acquire) {
                break;
            }
            tokio::select! {
                res = closeRx.changed() => {
                    if res.is_err() || *closeRx.borrow() {
                        break;
                    }
                }
                _ = tokio::time::sleep(Duration::from_secs(sleepSecs)) => {}
            }
            if self.shuttingDown.load(Ordering::Acquire) {
                break;
            }
            let currentSettings = self.settings.get();
            if currentSettings.selfHostedServer.is_none()
                || currentSettings.routePolicy == RoutePolicy::DirectOnly
            {
                break;
            }
            let workerOpt = {
                let state = self.state.lock();
                match state.sessions.get(&sessionId) {
                    Some(s) if !s.isClosed() && s.relaySource == Some(RelaySource::SelfHosted) => {
                        s.worker.clone()
                    }
                    _ => break,
                }
            };
            let Some(worker) = workerOpt else {
                continue;
            };
            let security = Arc::clone(&self.security);
            let secretOpt = match tokio::task::spawn_blocking(move || security.loadTurnSecret()).await {
                Ok(Ok(Some(s))) => Some(s),
                _ => None,
            };
            let Some(secret) = secretOpt else {
                continue;
            };
            let Ok(tag) = generateRandomHex16() else {
                continue;
            };
            let cred = issueTurnCredential(&secret, &tag, nowUnixSecs(), turnCredentialTtlSecs);
            let iceServers = buildSessionTurnIceServers(&currentSettings, &cred);
            if !iceServers.is_empty() {
                let _ = worker.send(HostToWorker::RefreshIceServers { iceServers });
            }
        }
    }

    /// 查看端主动结束会话（`DELETE /api/remoteDesktop/sessions/{id}`）。
    pub async fn closeSession(
        &self,
        sessionId: &str,
        accountKey: &str,
        reason: &str,
    ) -> Result<(), ManagerError> {
        self.expirePendingIfNeeded();

        let normalizedReason = if reason.trim().is_empty() {
            "viewer_closed"
        } else {
            reason.trim()
        };

        enum CloseEffect {
            AlreadyClosed,
            CancelledPending {
                startedAt: i64,
                now: i64,
            },
            ClosedActive {
                worker: Option<Arc<WorkerSession>>,
                startedAt: i64,
                now: i64,
                mediaPath: Option<MediaPath>,
                relayBytes: Option<u64>,
            },
        }

        let effect = {
            let mut state = self.state.lock();
            let Some(session) = state.sessions.get_mut(sessionId) else {
                return Err(ManagerError::notFound("远控会话不存在"));
            };
            if session.accountKey != accountKey {
                return Err(ManagerError::forbidden("无权操作该远控会话"));
            }
            if session.isClosed() {
                CloseEffect::AlreadyClosed
            } else {
                let now = nowMillis();
                let startedAt = session.createdAt;
                let mediaPath = session.mediaPath;
                let relayBytes = session.relayBytes;
                let wasPending = session.phase == SessionPhase::Pending;
                session.phase = SessionPhase::Closed;
                session.closedAt = Some(now);
                session.offerSdp = None;
                session.notifyClosed();
                let worker = session.worker.take();
                session.pushEvent(
                    &json!({
                        "type": "closed",
                        "sessionId": sessionId,
                        "reason": normalizedReason,
                    }),
                    true,
                );
                if state
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.sessionId == sessionId)
                {
                    state.pending = None;
                }
                if state.activeSessionId.as_deref() == Some(sessionId) {
                    state.activeSessionId = None;
                }
                if wasPending {
                    CloseEffect::CancelledPending { startedAt, now }
                } else {
                    CloseEffect::ClosedActive {
                        worker,
                        startedAt,
                        now,
                        mediaPath,
                        relayBytes,
                    }
                }
            }
        };

        match effect {
            CloseEffect::AlreadyClosed => {}
            CloseEffect::CancelledPending { startedAt, now } => {
                self.finishAuditAsync(sessionId, startedAt, now, "viewer_cancelled", None, None);
                self.broadcastHostEvent(&json!({
                    "type": "pendingCleared",
                    "sessionId": sessionId,
                    "reason": "viewer_cancelled",
                }));
            }
            CloseEffect::ClosedActive {
                worker,
                startedAt,
                now,
                mediaPath,
                relayBytes,
            } => {
                self.finishAuditAsync(
                    sessionId,
                    startedAt,
                    now,
                    normalizedReason,
                    mediaPath,
                    relayBytes,
                );
                self.broadcastHostEvent(&json!({
                    "type": "sessionClosed",
                    "sessionId": sessionId,
                    "reason": normalizedReason,
                }));
                if let Some(worker) = worker {
                    stopWorkerAsync(worker, normalizedReason).await;
                }
            }
        }
        Ok(())
    }

    /// 宿主机本机确认或拒绝待确认会话（`POST /api/remoteDesktop/settings/confirm`）。
    pub async fn hostConfirm(
        self: &Arc<Self>,
        sessionId: &str,
        allow: bool,
        trustDevice: bool,
        modeOverride: Option<SessionMode>,
    ) -> Result<ConfirmSessionResponse, ManagerError> {
        self.expirePendingIfNeeded();

        let targetId = sessionId.trim();
        if targetId.is_empty() {
            return Err(ManagerError::bad("缺少 sessionId 参数"));
        }

        if !allow {
            let rejected = {
                let mut state = self.state.lock();
                let Some(pending) = state.pending.as_ref() else {
                    return Err(ManagerError::notFound("没有待确认的远程控制请求"));
                };
                if pending.sessionId != targetId {
                    return Err(ManagerError::conflict("待确认请求不匹配或已过期"));
                }
                if pending.approving {
                    return Err(ManagerError::conflict("该远程控制请求正在建立连接，请直接断开"));
                }
                state.pending = None;
                let now = nowMillis();
                let startedAt = if let Some(session) = state.sessions.get_mut(targetId) {
                    session.phase = SessionPhase::Closed;
                    session.closedAt = Some(now);
                    session.offerSdp = None;
                    session.notifyClosed();
                    session.pushEvent(
                        &json!({
                            "type": "rejected",
                            "sessionId": targetId,
                            "reason": "host_rejected",
                        }),
                        false,
                    );
                    session.pushEvent(
                        &json!({
                            "type": "closed",
                            "sessionId": targetId,
                            "reason": "host_rejected",
                        }),
                        true,
                    );
                    session.createdAt
                } else {
                    now
                };
                (startedAt, now)
            };

            self.finishAuditAsync(targetId, rejected.0, rejected.1, "rejected", None, None);
            self.broadcastHostEvent(&json!({
                "type": "pendingCleared",
                "sessionId": targetId,
                "reason": "host_rejected",
            }));
            return Ok(ConfirmSessionResponse {
                ok: true,
                sessionId: targetId.to_owned(),
                allowed: false,
                trusted: false,
                warning: None,
            });
        }

        // 允许分支：先独占标记 `approving = true`，并立即挂上 RAII 守卫防早退/取消/panic 永久锁死确认槽。
        let approveCtx = {
            let mut state = self.state.lock();
            let now = nowMillis();
            let Some(pending) = state.pending.as_ref() else {
                return Err(ManagerError::notFound("没有待确认的远程控制请求"));
            };
            if pending.sessionId != targetId {
                return Err(ManagerError::conflict("待确认请求不匹配或已过期"));
            }
            if pending.expiresAt <= now {
                return Err(ManagerError::conflict("该远程控制确认请求已超时"));
            }
            if pending.approving {
                return Err(ManagerError::conflict("该远程控制请求正在确认处理中"));
            }
            let Some(session) = state.sessions.get(targetId) else {
                state.pending = None;
                return Err(ManagerError::notFound("待确认的远程控制会话不存在"));
            };
            let ctx = (
                session.accountKey.clone(),
                session.viewerFingerprint.clone(),
                session.hostFingerprint.clone(),
                session.selfReportedDeviceName.clone(),
                session.displayId.clone(),
                session.viewportWidth,
                session.viewportHeight,
            );
            if let Some(pending) = state.pending.as_mut() {
                pending.approving = true;
            }
            ctx
        };
        let mut approvingGuard = ApprovingGuard::new(Arc::clone(self), targetId.to_owned());

        let (
            accountKey,
            viewerFingerprint,
            expectedHostFingerprint,
            selfReportedDeviceName,
            displayId,
            viewportWidth,
            viewportHeight,
        ) = approveCtx;

        // 锁外仅加载宿主机持久 DTLS 证书材料，在二次锁核对生效前绝不写入设备信任表。
        let hostMaterial = match self.loadHostDtls().await {
            Ok(material) => material,
            Err(err) => {
                self.failApprovingPending(targetId, "host_identity_unavailable", &err);
                approvingGuard.disarm();
                return Err(ManagerError::unavailable(err));
            }
        };

        if !fingerprintsMatch(&hostMaterial.fingerprint, &expectedHostFingerprint) {
            drop(hostMaterial);
            self.failApprovingPending(
                targetId,
                "host_identity_changed",
                "宿主机远程控制证书已发生变化，请重新发起连接",
            );
            approvingGuard.disarm();
            return Err(ManagerError::conflict(
                "宿主机远程控制证书已发生变化，请重新发起连接",
            ));
        }

        // 二次加锁核对总开关与待确认槽位；满足后原子提交批准状态，若有旧活跃会话则一并取代并取出旧 worker。
        struct ReplacedSession {
            sessionId: String,
            worker: Option<Arc<WorkerSession>>,
            startedAt: i64,
            endedAt: i64,
            mediaPath: Option<MediaPath>,
            relayBytes: Option<u64>,
        }
        struct ApprovedTransition {
            offerSdp: String,
            approvedMode: SessionMode,
            controlAllowed: bool,
            replaced: Option<ReplacedSession>,
        }
        enum ConfirmCommitError {
            Disabled,
            PendingGone,
            InvalidSession,
        }

        let commitResult: Result<ApprovedTransition, ConfirmCommitError> = {
            let mut state = self.state.lock();
            if !self.settings.get().enabled {
                Err(ConfirmCommitError::Disabled)
            } else if !state
                .pending
                .as_ref()
                .is_some_and(|p| p.sessionId == targetId)
            {
                Err(ConfirmCommitError::PendingGone)
            } else if !state
                .sessions
                .get(targetId)
                .is_some_and(|s| !s.isClosed() && s.offerSdp.is_some())
            {
                state.pending = None;
                Err(ConfirmCommitError::InvalidSession)
            } else {
                state.pending = None;

                let now = nowMillis();
                let mut replaced = None;
                if let Some(oldActiveId) = state.activeSessionId.take()
                    && oldActiveId != targetId
                    && let Some(oldSession) = state.sessions.get_mut(&oldActiveId)
                    && !oldSession.isClosed()
                {
                    let oldStarted = oldSession.createdAt;
                    let oldMediaPath = oldSession.mediaPath;
                    let oldRelayBytes = oldSession.relayBytes;
                    oldSession.phase = SessionPhase::Closed;
                    oldSession.closedAt = Some(now);
                    oldSession.offerSdp = None;
                    oldSession.notifyClosed();
                    let oldWorker = oldSession.worker.take();
                    oldSession.pushEvent(
                        &json!({
                            "type": "closed",
                            "sessionId": oldActiveId,
                            "reason": "replaced_by_new_session",
                        }),
                        true,
                    );
                    replaced = Some(ReplacedSession {
                        sessionId: oldActiveId,
                        worker: oldWorker,
                        startedAt: oldStarted,
                        endedAt: now,
                        mediaPath: oldMediaPath,
                        relayBytes: oldRelayBytes,
                    });
                }

                let session = state
                    .sessions
                    .get_mut(targetId)
                    .expect("validated pending session exists");
                let offerSdp = session
                    .offerSdp
                    .take()
                    .expect("validated pending session offerSdp exists");
                let approvedMode = match modeOverride {
                    Some(SessionMode::ViewOnly) => SessionMode::ViewOnly,
                    Some(SessionMode::Control) if session.mode == SessionMode::Control => {
                        SessionMode::Control
                    }
                    _ => session.mode,
                };
                let controlAllowed = approvedMode == SessionMode::Control;
                session.mode = approvedMode;
                session.desiredMode = approvedMode;
                session.controlAllowed = controlAllowed;
                session.hostPausedControl = false;
                session.pinVerified = true;
                session.pinChallengeActive = None;
                session.phase = SessionPhase::Approved;
                session.trusted = false;
                session.expiresAt = None;
                state.activeSessionId = Some(targetId.to_owned());
                approvingGuard.disarm();

                Ok(ApprovedTransition {
                    offerSdp,
                    approvedMode,
                    controlAllowed,
                    replaced,
                })
            }
        };

        let transition = match commitResult {
            Ok(transition) => transition,
            Err(ConfirmCommitError::Disabled) => {
                drop(hostMaterial);
                self.failApprovingPending(targetId, "host_disabled", "宿主机已关闭远程控制");
                approvingGuard.disarm();
                return Err(ManagerError::forbidden("宿主机已关闭远程控制"));
            }
            Err(ConfirmCommitError::PendingGone) => {
                drop(hostMaterial);
                approvingGuard.disarm();
                return Err(ManagerError::conflict("待确认请求已被取消或过期"));
            }
            Err(ConfirmCommitError::InvalidSession) => {
                drop(hostMaterial);
                approvingGuard.disarm();
                return Err(ManagerError::conflict("远控会话状态无效"));
            }
        };

        let (respTx, respRx) = oneshot::channel::<ConfirmSessionResponse>();
        let manager = Arc::clone(self);
        let sid = targetId.to_owned();
        tokio::spawn(async move {
            manager.broadcastHostEvent(&json!({
                "type": "pendingCleared",
                "sessionId": sid,
                "reason": "approved",
            }));

            // 清理被取代的旧会话（审计、通知、强杀旧 worker）。
            if let Some(old) = transition.replaced {
                manager.finishAuditAsync(
                    &old.sessionId,
                    old.startedAt,
                    old.endedAt,
                    "replaced",
                    old.mediaPath,
                    old.relayBytes,
                );
                manager.broadcastHostEvent(&json!({
                    "type": "sessionClosed",
                    "sessionId": old.sessionId,
                    "reason": "replaced_by_new_session",
                }));
                if let Some(worker) = old.worker {
                    stopWorkerAsync(worker, "replaced_by_new_session").await;
                }
            }

            // 批准状态已原子提交后，若勾选记住此设备，此时再持久化信任记录；落盘失败绝不静默忽略。
            let mut effectiveTrusted = false;
            let mut trustWarning: Option<String> = None;
            if trustDevice {
                let trustDays = manager.settings.get().trustDays;
                let security = Arc::clone(&manager.security);
                let acct = accountKey.clone();
                let fp = viewerFingerprint.clone();
                let hostFp = expectedHostFingerprint.clone();
                let devName = selfReportedDeviceName.clone();
                let trustResult = tokio::task::spawn_blocking(move || {
                    security.trustDevice(&acct, &fp, &hostFp, &devName, trustDays)
                })
                .await;
                match trustResult {
                    Ok(Ok(_)) => {
                        effectiveTrusted = true;
                    }
                    Ok(Err(err)) => {
                        let warnMsg = format!("已允许本次连接，但保存已信任设备失败：{err}");
                        tracing::warn!("[remoteDesktop] {warnMsg}");
                        manager.broadcastHostEvent(&json!({
                            "type": "warning",
                            "code": "trust_save_failed",
                            "sessionId": sid,
                            "message": warnMsg,
                        }));
                        trustWarning = Some(warnMsg);
                    }
                    Err(_) => {
                        let warnMsg = "已允许本次连接，但保存已信任设备任务异常".to_owned();
                        tracing::warn!("[remoteDesktop] {warnMsg}");
                        manager.broadcastHostEvent(&json!({
                            "type": "warning",
                            "code": "trust_save_failed",
                            "sessionId": sid,
                            "message": warnMsg,
                        }));
                        trustWarning = Some(warnMsg);
                    }
                }
            }

            // 核对会话未在收尾阶段被主动断开后，写入最终信任标记、推送 confirmed 并拉起媒体工作进程。
            let activeSummaryOpt = {
                let mut state = manager.state.lock();
                if state.activeSessionId.as_deref() == Some(sid.as_str())
                    && let Some(session) = state.sessions.get_mut(&sid)
                    && !session.isClosed()
                {
                    session.trusted = effectiveTrusted;
                    session.pushEvent(
                        &json!({
                            "type": "confirmed",
                            "sessionId": sid,
                            "trusted": effectiveTrusted,
                            "mode": transition.approvedMode,
                        }),
                        false,
                    );
                    Some(session.activeSummary())
                } else {
                    None
                }
            };

            let Some(activeSummary) = activeSummaryOpt else {
                drop(hostMaterial);
                let _ = respTx.send(ConfirmSessionResponse {
                    ok: true,
                    sessionId: sid,
                    allowed: true,
                    trusted: effectiveTrusted,
                    warning: trustWarning,
                });
                return;
            };

            let secAudit = Arc::clone(&manager.security);
            let auditId = sid.clone();
            let auditOutcome = if effectiveTrusted {
                "approved_and_trusted"
            } else if trustDevice {
                "approved_trust_save_failed"
            } else {
                "approved"
            };
            tokio::task::spawn_blocking(move || {
                let _ = secAudit.updateAudit(&auditId, |entry| {
                    entry.mode = transition.approvedMode;
                    entry.outcome = auditOutcome.to_owned();
                });
            });

            manager.broadcastHostEvent(&json!({
                "type": "sessionUpdated",
                "activeSession": activeSummary,
            }));

            let _ = respTx.send(ConfirmSessionResponse {
                ok: true,
                sessionId: sid.clone(),
                allowed: true,
                trusted: effectiveTrusted,
                warning: trustWarning,
            });

            // 后台拉起媒体工作进程并立即转发 Init + 暂存候选。
            manager
                .launchWorker(
                    sid,
                    hostMaterial,
                    viewerFingerprint,
                    transition.offerSdp,
                    displayId,
                    viewportWidth,
                    viewportHeight,
                    transition.approvedMode,
                    transition.controlAllowed,
                    None,
                )
                .await;
        });

        respRx
            .await
            .map_err(|_| ManagerError::unavailable("确认流程任务异常中断"))
    }

    /// 宿主机一键断开指定或当前全部会话（`POST /api/remoteDesktop/settings/disconnect`）。
    pub async fn hostDisconnect(
        &self,
        sessionIdOption: Option<String>,
    ) -> DisconnectResponse {
        self.expirePendingIfNeeded();
        let disconnected = match sessionIdOption
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(targetId) => self.disconnectSpecific(targetId, "host_disconnected").await,
            None => self.disconnectAll("host_disconnected").await,
        };
        DisconnectResponse {
            ok: true,
            disconnected,
        }
    }

    /// 订阅宿主机本机管理事件流（`GET /api/remoteDesktop/settings/events`）。
    pub fn subscribeHostEvents(self: &Arc<Self>) -> Response {
        self.expirePendingIfNeeded();

        let streamId = self.nextStreamId.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel::<String>();
        self.hostStreams.lock().insert(streamId, tx);

        let initialSnapshot = format!("{}\n", self.buildHostSnapshotJson());

        let manager = Arc::clone(self);
        let guard = OnDrop(Some(move || {
            manager.hostStreams.lock().remove(&streamId);
        }));

        struct HostStreamState<F: FnOnce()> {
            initial: Option<String>,
            rx: mpsc::UnboundedReceiver<String>,
            heartbeat: tokio::time::Interval,
            _guard: OnDrop<F>,
        }

        let mut heartbeat = interval_at(
            TokioInstant::now() + heartbeatInterval,
            heartbeatInterval,
        );
        heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);

        let st = HostStreamState {
            initial: Some(initialSnapshot),
            rx,
            heartbeat,
            _guard: guard,
        };

        let bodyStream = stream::unfold(st, |mut st| async move {
            if let Some(first) = st.initial.take() {
                return Some((Ok::<_, Infallible>(Bytes::from(first)), st));
            }
            tokio::select! {
                biased;
                maybeLine = st.rx.recv() => {
                    maybeLine.map(|line| (Ok(Bytes::from(line)), st))
                }
                _ = st.heartbeat.tick() => {
                    Some((Ok(Bytes::from_static(b"{\"type\":\"heartbeat\"}\n")), st))
                }
            }
        });

        buildNdjsonResponse(bodyStream)
    }

    /// 读取宿主机本机管理视图（`GET /api/remoteDesktop/settings`）。
    pub async fn getSettingsView(&self, refreshProbe: bool) -> HostSettingsView {
        self.expirePendingIfNeeded();

        let settings = self.settings.get();
        let probe = self.getProbe(refreshProbe).await;
        let supported = probe.supported;

        let (hostFingerprint, hostIdentityError) = if settings.enabled {
            match self.loadHostFingerprint().await {
                Ok(fp) => (Some(fp), None),
                Err(err) => (None, Some(err)),
            }
        } else {
            (None, None)
        };

        let securityForLists = Arc::clone(&self.security);
        let (hasSecret, unattendedPin, trustedDevices, audit) = tokio::task::spawn_blocking(move || {
            (
                securityForLists.hasTurnSecret(),
                securityForLists.getUnattendedPinStatus(),
                securityForLists.listTrusted(),
                securityForLists.listAudit(),
            )
        })
        .await
        .unwrap_or_else(|_| {
            (
                false,
                UnattendedPinStatus::default(),
                Vec::new(),
                Vec::new(),
            )
        });

        let selfHostedServer = settings
            .selfHostedServer
            .as_ref()
            .map(|srv| srv.toPublicView(hasSecret))
            .unwrap_or_default();

        let (pending, activeSession) = self.snapshotSummaries();
        let platformNote = if !supported {
            probe.platformNote.clone()
        } else {
            hostIdentityError.clone().or(probe.platformNote.clone())
        };

        HostSettingsView {
            enabled: settings.enabled,
            publicStunEnabled: settings.publicStunEnabled,
            routePolicy: settings.routePolicy,
            trustDays: settings.trustDays,
            fixedUdpPort: settings.fixedUdpPort,
            selfHostedServer,
            unattendedPin,
            supported,
            hostFingerprint,
            hostIdentityError,
            capabilities: probe.toCapabilities(),
            virtualDisplayAvailable: probe.virtualDisplay,
            allowVirtualDisplay: settings.allowVirtualDisplay,
            missingPermission: probe.missingPermission,
            platformNote,
            pending,
            activeSession,
            trustedDevices,
            audit,
        }
    }

    /// 保存宿主机设置（`POST /api/remoteDesktop/settings`）。
    ///
    /// 保存后若 `enabled == false`，无条件立即断开所有待确认与活跃会话。
    pub async fn updateSettings(
        &self,
        patch: RemoteDesktopSettingsPatch,
    ) -> Result<HostSettingsView, ManagerError> {
        let revokeVirtual = patch.allowVirtualDisplay == Some(false) && self.settings.get().allowVirtualDisplay;
        let updated = self.settings.update(patch).map_err(|err| {
            if err.contains("有效期") || err.contains("端口") {
                ManagerError::bad(err)
            } else {
                ManagerError::unavailable(err)
            }
        })?;

        if !updated.enabled {
            let _ = self.disconnectAll("host_disabled").await;
        } else if revokeVirtual {
            let _ = self.disconnectAll("virtual_display_revoked").await;
        }

        self.broadcastHostEvent(&self.buildHostSnapshotJson());
        Ok(self.getSettingsView(false).await)
    }

    /// 保存或清除自建 TURN 服务器配置（`POST /api/remoteDesktop/settings/turn`）；共享密钥只存系统钥匙串。
    pub async fn saveTurnSettings(&self, req: SaveTurnRequest) -> Result<HostSettingsView, ManagerError> {
        if req.clear {
            let security = Arc::clone(&self.security);
            tokio::task::spawn_blocking(move || security.removeTurnSecret())
                .await
                .map_err(|_| ManagerError::unavailable("删除自建 TURN 共享密钥失败"))?
                .map_err(ManagerError::unavailable)?;
            self.settings
                .setSelfHostedServer(None)
                .map_err(ManagerError::unavailable)?;
            self.broadcastHostEvent(&self.buildHostSnapshotJson());
            return Ok(self.getSettingsView(false).await);
        }

        let (stored, secretToBind) = if let Some(connStr) = req
            .connectionString
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            let (srv, secret) = parseTurnConnectionString(connStr).map_err(ManagerError::bad)?;
            (srv, Some(secret))
        } else {
            let Some(host) = req.host.filter(|h| !h.trim().is_empty()) else {
                return Err(ManagerError::bad("请粘贴连接串或填写 TURN 服务器地址"));
            };
            let securityCheck = Arc::clone(&self.security);
            let hasValidSecret = tokio::task::spawn_blocking(move || {
                securityCheck.loadTurnSecret().map(|opt| opt.is_some())
            })
            .await
            .map_err(|_| ManagerError::unavailable("读取系统钥匙串状态失败"))?
            .unwrap_or(false);
            parseManualTurnConfig(
                ManualTurnConfigInput {
                    host,
                    port: req.port,
                    tlsHost: req.tlsHost,
                    tlsPort: req.tlsPort,
                    tcpEnabled: req.tcpEnabled,
                    secret: req.secret,
                },
                hasValidSecret,
            )
            .map_err(ManagerError::bad)?
        };

        if let Some(secret) = secretToBind {
            let security = Arc::clone(&self.security);
            tokio::task::spawn_blocking(move || security.bindTurnSecret(&secret))
                .await
                .map_err(|_| ManagerError::unavailable("写入自建 TURN 共享密钥失败"))?
                .map_err(ManagerError::unavailable)?;
        }

        self.settings
            .setSelfHostedServer(Some(stored))
            .map_err(ManagerError::unavailable)?;

        self.broadcastHostEvent(&self.buildHostSnapshotJson());
        Ok(self.getSettingsView(false).await)
    }

    /// 签发 5 分钟短期测试 TURN 凭据供本机页面测试 UDP / TCP / TLS 中转分配（`POST /api/remoteDesktop/settings/turn/test`）。
    pub async fn testTurnSettings(&self, req: TestTurnRequest) -> Result<TurnTestResponse, ManagerError> {
        let (srv, secret) = if let Some(connStr) = req
            .connectionString
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            parseTurnConnectionString(connStr).map_err(ManagerError::bad)?
        } else if let Some(host) = req.host.filter(|h| !h.trim().is_empty()) {
            let securityCheck = Arc::clone(&self.security);
            let existing = tokio::task::spawn_blocking(move || securityCheck.loadTurnSecret())
                .await
                .map_err(|_| ManagerError::unavailable("读取系统钥匙串失败"))?
                .map_err(ManagerError::unavailable)?;
            let (srv, maybeSecret) = parseManualTurnConfig(
                ManualTurnConfigInput {
                    host,
                    port: req.port,
                    tlsHost: req.tlsHost,
                    tlsPort: req.tlsPort,
                    tcpEnabled: req.tcpEnabled,
                    secret: req.secret,
                },
                existing.is_some(),
            )
            .map_err(ManagerError::bad)?;
            let resolvedSecret = match (maybeSecret, existing) {
                (Some(s), _) => s,
                (None, Some(s)) => s,
                (None, None) => return Err(ManagerError::bad("缺少 TURN 共享密钥")),
            };
            (srv, resolvedSecret)
        } else {
            let Some(saved) = self.settings.get().selfHostedServer else {
                return Err(ManagerError::notFound("尚未配置自建 TURN 服务器"));
            };
            let securityLoad = Arc::clone(&self.security);
            let secretOpt = tokio::task::spawn_blocking(move || securityLoad.loadTurnSecret())
                .await
                .map_err(|_| ManagerError::unavailable("读取自建 TURN 共享密钥失败"))?
                .map_err(ManagerError::unavailable)?;
            let Some(secret) = secretOpt else {
                return Err(ManagerError::notFound("系统钥匙串中缺少自建 TURN 共享密钥"));
            };
            (saved, secret)
        };

        let tag = generateRandomHex16().map_err(ManagerError::unavailable)?;
        let cred = issueTurnCredential(&secret, &tag, nowUnixSecs(), turnTestCredentialTtlSecs);
        let urls = srv.buildTurnUrls();
        let udpUrl = urls.iter().find(|u| u.contains("transport=udp")).cloned();
        let tcpUrl = urls
            .iter()
            .find(|u| u.starts_with("turn:") && u.contains("transport=tcp"))
            .cloned();
        let tlsUrl = urls.iter().find(|u| u.starts_with("turns:")).cloned();

        Ok(TurnTestResponse {
            ok: true,
            udpUrl,
            tcpUrl,
            tlsUrl,
            username: cred.username,
            credential: (*cred.credential).clone(),
            ttlSecs: turnTestCredentialTtlSecs,
        })
    }

    /// 设置、修改、清除或解锁无人值守访问密码（`POST /api/remoteDesktop/settings/pin`）。
    pub async fn setPinSettings(&self, req: SetPinRequest) -> Result<HostSettingsView, ManagerError> {
        let security = Arc::clone(&self.security);
        if req.clear {
            tokio::task::spawn_blocking(move || security.clearUnattendedPin())
                .await
                .map_err(|_| ManagerError::unavailable("清除无人值守访问密码失败"))?
                .map_err(ManagerError::unavailable)?;
        } else if req.unlock {
            tokio::task::spawn_blocking(move || security.unlockUnattendedPin())
                .await
                .map_err(|_| ManagerError::unavailable("解锁无人值守访问密码失败"))?
                .map_err(|err| {
                    if err.contains("尚未设置") {
                        ManagerError::notFound(err)
                    } else {
                        ManagerError::unavailable(err)
                    }
                })?;
        } else if let Some(pin) = req.pin {
            tokio::task::spawn_blocking(move || security.setUnattendedPin(pin.trim()))
                .await
                .map_err(|_| ManagerError::unavailable("保存无人值守访问密码失败"))?
                .map_err(|err| {
                    if err.contains("位数字") {
                        ManagerError::bad(err)
                    } else {
                        ManagerError::unavailable(err)
                    }
                })?;
        } else {
            return Err(ManagerError::bad("请填写 6 到 8 位数字密码，或指定解锁/清除操作"));
        }

        self.broadcastHostEvent(&self.buildHostSnapshotJson());
        Ok(self.getSettingsView(false).await)
    }

    /// 宿主机本机立即暂停或恢复当前活跃会话的远程控制（`POST /api/remoteDesktop/settings/mode`）。
    pub async fn setHostSessionMode(
        &self,
        sessionIdOption: Option<String>,
        mode: SessionMode,
    ) -> Result<ActiveSessionSummary, ManagerError> {
        let hostPausedControl = mode == SessionMode::ViewOnly;
        let requestedId = sessionIdOption
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let (worker, summary) = {
            let mut state = self.state.lock();
            let Some(activeId) = state.activeSessionId.clone() else {
                return Err(ManagerError::notFound("当前没有活跃的远程桌面会话"));
            };
            if let Some(ref target) = requestedId
                && target != &activeId
            {
                return Err(ManagerError::conflict("指定会话已不再处于活跃状态"));
            }
            let Some(session) = state.sessions.get_mut(&activeId) else {
                return Err(ManagerError::notFound("当前没有活跃的远程桌面会话"));
            };
            if session.isClosed() {
                return Err(ManagerError::conflict("当前远程桌面会话已结束"));
            }
            if mode == SessionMode::Control && !session.controlAllowed {
                return Err(ManagerError::conflict("当前会话仅申请了只读查看，未授予远程控制权限"));
            }
            session.desiredMode = mode;
            session.hostPausedControl = hostPausedControl;
            session.mode = if session.pinVerified {
                mode
            } else {
                SessionMode::ViewOnly
            };
            let summary = session.activeSummary();
            (session.worker.clone(), summary)
        };

        if let Some(worker) = worker {
            let _ = worker.send(HostToWorker::SetMode {
                mode,
                hostPausedControl,
            });
        }

        self.broadcastHostEvent(&json!({
            "type": "sessionUpdated",
            "activeSession": summary,
        }));
        Ok(summary)
    }

    /// 撤销已信任设备（`POST /api/remoteDesktop/settings/trusted/revoke`）。
    pub async fn revokeTrusted(&self, id: &str) -> Result<RevokeTrustedResponse, ManagerError> {
        let targetId = id.trim().to_owned();
        if targetId.is_empty() {
            return Err(ManagerError::bad("缺少要撤销的设备标识"));
        }
        let security = Arc::clone(&self.security);
        let revoked = tokio::task::spawn_blocking(move || security.revokeTrusted(&targetId))
            .await
            .map_err(|_| ManagerError::unavailable("撤销已信任设备失败"))?
            .map_err(ManagerError::unavailable)?;
        Ok(RevokeTrustedResponse { ok: true, revoked })
    }

    /// 清空审计日志（`POST /api/remoteDesktop/settings/audit/clear`）。
    pub async fn clearAudit(&self) -> Result<(), ManagerError> {
        let security = Arc::clone(&self.security);
        tokio::task::spawn_blocking(move || security.clearAudit())
            .await
            .map_err(|_| ManagerError::unavailable("清空远程控制审计日志失败"))?
            .map_err(ManagerError::unavailable)
    }

    /// 轮换宿主机持久 DTLS 证书（`POST /api/remoteDesktop/settings/identity/rotate`）。
    ///
    /// 轮换前先强制断开全部待确认与活跃会话，并返回最新宿主机管理视图。
    pub async fn rotateIdentity(&self) -> Result<HostSettingsView, ManagerError> {
        let _ = self.disconnectAll("identity_rotated").await;
        let security = Arc::clone(&self.security);
        let newFingerprint = tokio::task::spawn_blocking(move || security.rotateHostDtls())
            .await
            .map_err(|_| ManagerError::unavailable("轮换宿主机远程控制证书失败"))?
            .map_err(ManagerError::unavailable)?;
        self.broadcastHostEvent(&self.buildHostSnapshotJson());
        let mut view = self.getSettingsView(false).await;
        view.hostFingerprint = Some(newFingerprint);
        view.hostIdentityError = None;
        Ok(view)
    }

    /// 宿主机停服时的优雅关闭入口：断开全部会话、回收工作进程并结束全部事件流。
    pub async fn shutdown(&self) {
        self.shuttingDown.store(true, Ordering::Release);
        let _ = self.disconnectAll("host_shutdown").await;
        self.hostStreams.lock().clear();
    }

    // -----------------------------------------------------------------------
    // 内部状态机与工作进程监管实现
    // -----------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    async fn launchWorker(
        self: Arc<Self>,
        sessionId: String,
        hostMaterial: HostDtlsMaterial,
        expectedViewerFingerprint: String,
        offerSdp: String,
        displayId: Option<String>,
        viewportWidth: u32,
        viewportHeight: u32,
        initialMode: SessionMode,
        controlAllowed: bool,
        pinChallenge: Option<PinChallengeSpec>,
    ) {
        let HostDtlsMaterial {
            certDerBase64,
            keyDerBase64,
            ..
        } = hostMaterial;

        let currentSettings = self.settings.get();
        let videoCodecs = {
            let state = self.state.lock();
            let Some(session) = state.sessions.get(&sessionId) else { return };
            if session.isClosed() { return; }
            session.videoCodecs.clone()
        };
        let initCmd = HostToWorker::Init {
            videoCodecs,
            allowVirtualDisplay: currentSettings.allowVirtualDisplay && cfg!(target_os = "macos"),
            sessionId: sessionId.clone(),
            hostCertDerBase64: certDerBase64,
            hostKeyDerBase64: keyDerBase64,
            expectedViewerFingerprint,
            offerSdp,
            displayId,
            viewportWidth,
            viewportHeight,
            maxFps: defaultMaxFps,
            bitrateBps: defaultBitrateBps,
            fixedUdpPort: currentSettings.fixedUdpPort,
            stunServers: collectWorkerStunServers(&currentSettings),
            initialMode,
            controlAllowed,
            pinChallenge,
        };

        let (eventTx, eventRx) = mpsc::unbounded_channel::<WorkerEvent>();
        let spawnOutcome =
            tokio::task::spawn_blocking(move || WorkerSession::spawn(initCmd, eventTx)).await;

        let worker = match spawnOutcome {
            Ok(Ok(w)) => Arc::new(w),
            Ok(Err(err)) => {
                self.abortActiveSessionOnWorkerError(&sessionId, "worker_spawn_failed", &err)
                    .await;
                return;
            }
            Err(_) => {
                self.abortActiveSessionOnWorkerError(
                    &sessionId,
                    "worker_spawn_failed",
                    "启动远程控制媒体工作进程任务异常",
                )
                .await;
                return;
            }
        };

        // 绑定到会话记录并立即取出期间暂存的全部查看端 ICE 候选、中转来源与最新控制状态。
        let attachResult = {
            let mut state = self.state.lock();
            let generation = state.nextGeneration();
            let isStillActive = state.activeSessionId.as_deref() == Some(sessionId.as_str());
            if let Some(session) = state.sessions.get_mut(&sessionId)
                && isStillActive
                && !session.isClosed()
            {
                session.worker = Some(Arc::clone(&worker));
                session.workerGeneration = generation;
                let pendingCandidates = std::mem::take(&mut session.bufferedViewerCandidates);
                let pendingRelaySource = session.relaySource;
                let currentMode = session.desiredMode;
                let currentPaused = session.hostPausedControl;
                Some((
                    generation,
                    pendingCandidates,
                    pendingRelaySource,
                    currentMode,
                    currentPaused,
                ))
            } else {
                None
            }
        };

        let Some((
            generation,
            pendingCandidates,
            pendingRelaySource,
            currentMode,
            currentPaused,
        )) = attachResult else {
            // 会话在 worker 启动期间已被关闭或替换，立刻回收该 worker。
            stopWorkerAsync(worker, "session_closed_during_spawn").await;
            return;
        };

        if !pendingCandidates.is_empty() {
            let _ = worker.send(HostToWorker::AddCandidates {
                candidates: pendingCandidates,
            });
        }
        if let Some(source) = pendingRelaySource {
            let _ = worker.send(HostToWorker::SetRelaySource { source });
        }
        if currentPaused || currentMode != initialMode {
            let _ = worker.send(HostToWorker::SetMode {
                mode: currentMode,
                hostPausedControl: currentPaused,
            });
        }

        self.superviseWorkerEvents(sessionId, generation, eventRx)
            .await;
    }

    async fn superviseWorkerEvents(
        self: Arc<Self>,
        sessionId: String,
        generation: u64,
        mut eventRx: mpsc::UnboundedReceiver<WorkerEvent>,
    ) {
        while let Some(event) = eventRx.recv().await {
            match event {
                WorkerEvent::Message(msg) => {
                    let shouldBreak = self
                        .handleWorkerMessage(&sessionId, generation, msg)
                        .await;
                    if shouldBreak {
                        break;
                    }
                }
                WorkerEvent::Exited {
                    unexpected,
                    exitCode: _,
                } => {
                    self.handleWorkerExited(&sessionId, generation, unexpected)
                        .await;
                    break;
                }
            }
        }
    }

    /// 处理单条 worker NDJSON 消息；返回 `true` 表示会话已终止可退出监听循环。
    async fn handleWorkerMessage(
        self: &Arc<Self>,
        sessionId: &str,
        generation: u64,
        msg: WorkerToHost,
    ) -> bool {
        match msg {
            WorkerToHost::Answer {
                sdp,
                hostFingerprint,
            } => {
                let sdpFpResult = extractSdpFingerprint(&sdp);
                let action = {
                    let mut state = self.state.lock();
                    let Some(session) = state.sessions.get_mut(sessionId) else {
                        return true;
                    };
                    if session.isClosed() || session.workerGeneration != generation {
                        return true;
                    }
                    let valid = sdpFpResult
                        .as_ref()
                        .is_ok_and(|sdpFp| fingerprintsMatch(sdpFp, &session.hostFingerprint))
                        && fingerprintsMatch(&hostFingerprint, &session.hostFingerprint);

                    if valid {
                        session.pushEvent(
                            &json!({
                                "type": "answer",
                                "sessionId": sessionId,
                                "sdp": sdp,
                                "hostFingerprint": session.hostFingerprint,
                            }),
                            false,
                        );
                        None
                    } else {
                        let now = nowMillis();
                        let startedAt = session.createdAt;
                        let relayBytes = session.relayBytes;
                        session.phase = SessionPhase::Closed;
                        session.closedAt = Some(now);
                        session.notifyClosed();
                        let worker = session.worker.take();
                        session.pushEvent(
                            &json!({
                                "type": "error",
                                "sessionId": sessionId,
                                "code": "host_fingerprint_mismatch",
                                "message": "宿主机应答证书指纹校验失败，已中止会话",
                            }),
                            false,
                        );
                        session.pushEvent(
                            &json!({
                                "type": "closed",
                                "sessionId": sessionId,
                                "reason": "host_fingerprint_mismatch",
                            }),
                            true,
                        );
                        if state.activeSessionId.as_deref() == Some(sessionId) {
                            state.activeSessionId = None;
                        }
                        Some((worker, startedAt, now, relayBytes))
                    }
                };

                if let Some((worker, startedAt, now, relayBytes)) = action {
                    self.finishAuditAsync(
                        sessionId,
                        startedAt,
                        now,
                        "host_fingerprint_mismatch",
                        None,
                        relayBytes,
                    );
                    self.broadcastHostEvent(&json!({
                        "type": "sessionClosed",
                        "sessionId": sessionId,
                        "reason": "host_fingerprint_mismatch",
                    }));
                    if let Some(worker) = worker {
                        stopWorkerAsync(worker, "host_fingerprint_mismatch").await;
                    }
                    return true;
                }
                false
            }
            WorkerToHost::Candidate {
                candidate,
                sdpMid,
                sdpMLineIndex,
            } => {
                let mut state = self.state.lock();
                let Some(session) = state.sessions.get_mut(sessionId) else {
                    return true;
                };
                if session.isClosed() || session.workerGeneration != generation {
                    return true;
                }
                session.pushEvent(
                    &json!({
                        "type": "candidate",
                        "sessionId": sessionId,
                        "candidate": candidate,
                        "sdpMid": sdpMid,
                        "sdpMLineIndex": sdpMLineIndex,
                    }),
                    false,
                );
                false
            }
            WorkerToHost::Connected {
                remoteFingerprint,
                mediaPath,
                encoder,
                hardwareEncode,
                captureBackend,
            } => {
                enum ConnectedAction {
                    Matched {
                        summary: ActiveSessionSummary,
                        trustedTouch: Option<(String, String, String)>,
                        relayUpgrade: Option<(Arc<WorkerSession>, watch::Receiver<bool>)>,
                    },
                    Mismatch {
                        worker: Option<Arc<WorkerSession>>,
                        startedAt: i64,
                        now: i64,
                        relayBytes: Option<u64>,
                    },
                    Stale,
                }

                let action = {
                    let mut state = self.state.lock();
                    let Some(session) = state.sessions.get_mut(sessionId) else {
                        return true;
                    };
                    if session.isClosed() || session.workerGeneration != generation {
                        ConnectedAction::Stale
                    } else if !fingerprintsMatch(&remoteFingerprint, &session.viewerFingerprint) {
                        let now = nowMillis();
                        let startedAt = session.createdAt;
                        let relayBytes = session.relayBytes;
                        session.phase = SessionPhase::Closed;
                        session.closedAt = Some(now);
                        session.notifyClosed();
                        let worker = session.worker.take();
                        session.pushEvent(
                            &json!({
                                "type": "error",
                                "sessionId": sessionId,
                                "code": "fingerprint_mismatch",
                                "message": "DTLS 握手查看端证书指纹不匹配，已强制断开",
                            }),
                            false,
                        );
                        session.pushEvent(
                            &json!({
                                "type": "closed",
                                "sessionId": sessionId,
                                "reason": "fingerprint_mismatch",
                            }),
                            true,
                        );
                        if state.activeSessionId.as_deref() == Some(sessionId) {
                            state.activeSessionId = None;
                        }
                        ConnectedAction::Mismatch {
                            worker,
                            startedAt,
                            now,
                            relayBytes,
                        }
                    } else {
                        session.phase = SessionPhase::Connected;
                        session.mediaPath = Some(mediaPath);
                        session.encoder = Some(encoder.clone());
                        session.hardwareEncode = Some(hardwareEncode);
                        session.captureBackend = Some(captureBackend.clone());
                        // 首轮建连完成后清理已消费的 Answer / Candidate 缓冲，防止后续 ICE restart 重开事件流时重放旧 Answer。
                        session.eventBuffer.clear();
                        session.pushEvent(
                            &json!({
                                "type": "state",
                                "sessionId": sessionId,
                                "state": "connected",
                                "mediaPath": mediaPath,
                                "encoder": encoder,
                                "hardwareEncode": hardwareEncode,
                                "captureBackend": captureBackend,
                            }),
                            false,
                        );
                        let trustedTouch = if session.trusted && session.pinVerified {
                            Some((
                                session.accountKey.clone(),
                                session.viewerFingerprint.clone(),
                                session.hostFingerprint.clone(),
                            ))
                        } else {
                            None
                        };
                        let relayUpgrade = if session.pinVerified
                            && session.relaySource == Some(RelaySource::SelfHosted)
                            && !session.relayUpgradedToFull
                            && let Some(worker) = session.worker.clone()
                        {
                            session.relayUpgradedToFull = true;
                            session.relayRefreshStarted = true;
                            Some((worker, session.closeTx.subscribe()))
                        } else {
                            None
                        };
                        ConnectedAction::Matched {
                            summary: session.activeSummary(),
                            trustedTouch,
                            relayUpgrade,
                        }
                    }
                };

                match action {
                    ConnectedAction::Stale => true,
                    ConnectedAction::Mismatch {
                        worker,
                        startedAt,
                        now,
                        relayBytes,
                    } => {
                        self.finishAuditAsync(
                            sessionId,
                            startedAt,
                            now,
                            "fingerprint_mismatch",
                            None,
                            relayBytes,
                        );
                        self.broadcastHostEvent(&json!({
                            "type": "sessionClosed",
                            "sessionId": sessionId,
                            "reason": "fingerprint_mismatch",
                        }));
                        if let Some(worker) = worker {
                            stopWorkerAsync(worker, "fingerprint_mismatch").await;
                        }
                        true
                    }
                    ConnectedAction::Matched {
                        summary,
                        trustedTouch,
                        relayUpgrade,
                    } => {
                        if let Some((acct, vfp, hfp)) = trustedTouch {
                            let secTouch = Arc::clone(&self.security);
                            tokio::task::spawn_blocking(move || {
                                secTouch.touchTrusted(&acct, &vfp, &hfp);
                            });
                        }
                        if let Some((worker, closeRx)) = relayUpgrade {
                            let manager = Arc::clone(self);
                            let sid = sessionId.to_owned();
                            tokio::spawn(async move {
                                manager
                                    .upgradeBootstrapRelayAndStartRefresh(sid, worker, closeRx)
                                    .await;
                            });
                        }
                        let sec = Arc::clone(&self.security);
                        let sid = sessionId.to_owned();
                        tokio::task::spawn_blocking(move || {
                            let _ = sec.updateAudit(&sid, |entry| {
                                entry.mediaPath = Some(mediaPath);
                                entry.outcome = "connected".to_owned();
                            });
                        });
                        self.broadcastHostEvent(&json!({
                            "type": "sessionUpdated",
                            "activeSession": summary,
                        }));
                        false
                    }
                }
            }
            WorkerToHost::MediaPathChanged { mediaPath } => {
                let summaryOpt = {
                    let mut state = self.state.lock();
                    let Some(session) = state.sessions.get_mut(sessionId) else {
                        return true;
                    };
                    if session.isClosed() || session.workerGeneration != generation {
                        return true;
                    }
                    session.mediaPath = Some(mediaPath);
                    Some(session.activeSummary())
                };
                if let Some(summary) = summaryOpt {
                    let sec = Arc::clone(&self.security);
                    let sid = sessionId.to_owned();
                    tokio::task::spawn_blocking(move || {
                        let _ = sec.updateAudit(&sid, |entry| {
                            entry.mediaPath = Some(mediaPath);
                        });
                    });
                    self.broadcastHostEvent(&json!({
                        "type": "sessionUpdated",
                        "activeSession": summary,
                    }));
                }
                false
            }
            WorkerToHost::ControlOpen => {
                let summary = {
                    let mut state = self.state.lock();
                    let Some(session) = state.sessions.get_mut(sessionId) else {
                        return true;
                    };
                    if session.isClosed() || session.workerGeneration != generation {
                        return true;
                    }
                    session.controlOpen = true;
                    session.activeSummary()
                };
                self.broadcastHostEvent(&json!({
                    "type": "sessionUpdated",
                    "activeSession": summary,
                }));
                false
            }
            WorkerToHost::PinProof { proof } => {
                let ctx = {
                    let mut state = self.state.lock();
                    let Some(session) = state.sessions.get_mut(sessionId) else {
                        return true;
                    };
                    if session.isClosed() || session.workerGeneration != generation {
                        return true;
                    }
                    if session.pinVerified {
                        return false;
                    }
                    let Some(challenge) = session.pinChallengeActive.take() else {
                        return false;
                    };
                    (
                        challenge,
                        session.viewerFingerprint.clone(),
                        session.hostFingerprint.clone(),
                        session.worker.clone(),
                    )
                };

                let (challenge, viewerFp, hostFp, workerOpt) = ctx;
                let sec = Arc::clone(&self.security);
                let outcome = tokio::task::spawn_blocking(move || {
                    sec.verifyUnattendedPinProof(&challenge, &viewerFp, &hostFp, &proof)
                })
                .await
                .unwrap_or_else(|_| Err("校验无人值守密码任务异常".to_owned()));

                match outcome {
                    Ok(PinVerifyOutcome::Verified) => {
                        enum PinVerifiedEffect {
                            Closed,
                            Verified {
                                summary: ActiveSessionSummary,
                                requestedMode: SessionMode,
                                controlAllowed: bool,
                                workerOpt: Option<Arc<WorkerSession>>,
                                trustedTouch: Option<(String, String, String)>,
                                relayUpgrade: Option<(Arc<WorkerSession>, watch::Receiver<bool>)>,
                            },
                        }
                        let effect = {
                            let mut state = self.state.lock();
                            let Some(session) = state.sessions.get_mut(sessionId) else {
                                return true;
                            };
                            if session.isClosed() || session.workerGeneration != generation {
                                PinVerifiedEffect::Closed
                            } else {
                                let requestedMode =
                                    if session.controlAllowed && !session.hostPausedControl {
                                        session.desiredMode
                                    } else {
                                        SessionMode::ViewOnly
                                    };
                                session.pinVerified = true;
                                session.pinChallengeActive = None;
                                session.mode = requestedMode;
                                let trustedTouch = if session.phase == SessionPhase::Connected
                                    && session.trusted
                                {
                                    Some((
                                        session.accountKey.clone(),
                                        session.viewerFingerprint.clone(),
                                        session.hostFingerprint.clone(),
                                    ))
                                } else {
                                    None
                                };
                                let relayUpgrade = if session.phase == SessionPhase::Connected
                                    && session.relaySource == Some(RelaySource::SelfHosted)
                                    && !session.relayUpgradedToFull
                                    && let Some(worker) = session.worker.clone()
                                {
                                    session.relayUpgradedToFull = true;
                                    session.relayRefreshStarted = true;
                                    Some((worker, session.closeTx.subscribe()))
                                } else {
                                    None
                                };
                                PinVerifiedEffect::Verified {
                                    summary: session.activeSummary(),
                                    requestedMode,
                                    controlAllowed: session.controlAllowed,
                                    workerOpt: session.worker.clone(),
                                    trustedTouch,
                                    relayUpgrade,
                                }
                            }
                        };
                        match effect {
                            PinVerifiedEffect::Closed => return true,
                            PinVerifiedEffect::Verified {
                                summary,
                                requestedMode,
                                controlAllowed,
                                workerOpt,
                                trustedTouch,
                                relayUpgrade,
                            } => {
                                if let Some((acct, vfp, hfp)) = trustedTouch {
                                    let secTouch = Arc::clone(&self.security);
                                    tokio::task::spawn_blocking(move || {
                                        secTouch.touchTrusted(&acct, &vfp, &hfp);
                                    });
                                }
                                if let Some((worker, closeRx)) = relayUpgrade {
                                    let manager = Arc::clone(self);
                                    let sid = sessionId.to_owned();
                                    tokio::spawn(async move {
                                        manager
                                            .upgradeBootstrapRelayAndStartRefresh(sid, worker, closeRx)
                                            .await;
                                    });
                                }
                                if let Some(worker) = workerOpt {
                                    let _ = worker.send(HostToWorker::PinAuthResult {
                                        ok: true,
                                        mode: requestedMode,
                                        controlAllowed,
                                        message: None,
                                        nextChallenge: None,
                                        retryAfterSecs: None,
                                        remainingAttempts: None,
                                        closeSession: false,
                                    });
                                }
                                self.broadcastHostEvent(&json!({
                                    "type": "sessionUpdated",
                                    "activeSession": summary,
                                }));
                            }
                        }
                    }
                    Ok(PinVerifyOutcome::Mismatch {
                        remainingAttempts,
                        softLocked,
                        hardLocked,
                        retryAfterSecs,
                    }) => {
                        let nextChallenge = if !softLocked && !hardLocked {
                            generateRandomHex32().ok()
                        } else {
                            None
                        };
                        if let Some(ref next) = nextChallenge {
                            let mut state = self.state.lock();
                            if let Some(session) = state.sessions.get_mut(sessionId)
                                && !session.isClosed()
                                && session.workerGeneration == generation
                            {
                                session.pinChallengeActive = Some(next.clone());
                            }
                        }

                        let (msg, warnCode) = if hardLocked {
                            (
                                "无人值守密码累计输错已达 10 次并已停用，须在宿主机本机解锁".to_owned(),
                                "pin_hard_locked",
                            )
                        } else if softLocked {
                            (
                                "无人值守密码连续输错 5 次，已锁定 15 分钟".to_owned(),
                                "pin_locked",
                            )
                        } else {
                            (
                                format!("无人值守密码错误，还可尝试 {remainingAttempts} 次"),
                                "pin_mismatch",
                            )
                        };

                        let secAudit = Arc::clone(&self.security);
                        let sid = sessionId.to_owned();
                        tokio::task::spawn_blocking(move || {
                            let _ = secAudit.updateAudit(&sid, |entry| {
                                entry.outcome = warnCode.to_owned();
                            });
                        });
                        self.broadcastHostEvent(&json!({
                            "type": "warning",
                            "code": warnCode,
                            "sessionId": sessionId,
                            "message": msg,
                        }));

                        if let Some(worker) = workerOpt {
                            let _ = worker.send(HostToWorker::PinAuthResult {
                                ok: false,
                                mode: SessionMode::ViewOnly,
                                controlAllowed: false,
                                message: Some(msg),
                                nextChallenge,
                                retryAfterSecs,
                                remainingAttempts: Some(remainingAttempts),
                                closeSession: softLocked || hardLocked,
                            });
                        }
                    }
                    Ok(PinVerifyOutcome::SoftLocked { retryAfterSecs }) => {
                        let msg = "无人值守密码处于 15 分钟锁定状态，请稍后再试或于宿主机解锁".to_owned();
                        self.broadcastHostEvent(&json!({
                            "type": "warning",
                            "code": "pin_locked",
                            "sessionId": sessionId,
                            "message": msg,
                        }));
                        if let Some(worker) = workerOpt {
                            let _ = worker.send(HostToWorker::PinAuthResult {
                                ok: false,
                                mode: SessionMode::ViewOnly,
                                controlAllowed: false,
                                message: Some(msg),
                                nextChallenge: None,
                                retryAfterSecs: Some(retryAfterSecs),
                                remainingAttempts: Some(0),
                                closeSession: true,
                            });
                        }
                    }
                    Ok(PinVerifyOutcome::HardLocked) => {
                        let msg = "无人值守密码已停用，请在宿主机本机解锁后再试".to_owned();
                        self.broadcastHostEvent(&json!({
                            "type": "warning",
                            "code": "pin_hard_locked",
                            "sessionId": sessionId,
                            "message": msg,
                        }));
                        if let Some(worker) = workerOpt {
                            let _ = worker.send(HostToWorker::PinAuthResult {
                                ok: false,
                                mode: SessionMode::ViewOnly,
                                controlAllowed: false,
                                message: Some(msg),
                                nextChallenge: None,
                                retryAfterSecs: None,
                                remainingAttempts: Some(0),
                                closeSession: true,
                            });
                        }
                    }
                    Ok(PinVerifyOutcome::NotConfigured) | Err(_) => {
                        let msg = match outcome {
                            Err(err) => err,
                            _ => "宿主机未配置有效的无人值守密码，会话已断开".to_owned(),
                        };
                        if let Some(worker) = workerOpt {
                            let _ = worker.send(HostToWorker::PinAuthResult {
                                ok: false,
                                mode: SessionMode::ViewOnly,
                                controlAllowed: false,
                                message: Some(msg),
                                nextChallenge: None,
                                retryAfterSecs: None,
                                remainingAttempts: None,
                                closeSession: true,
                            });
                        }
                    }
                }
                false
            }
            WorkerToHost::ModeChanged {
                mode,
                controlAllowed,
                hostPausedControl,
            } => {
                let summaryOpt = {
                    let mut state = self.state.lock();
                    let Some(session) = state.sessions.get_mut(sessionId) else {
                        return true;
                    };
                    if session.isClosed() || session.workerGeneration != generation {
                        return true;
                    }
                    session.controlAllowed &= controlAllowed;
                    session.mode = mode;
                    if session.pinVerified {
                        session.desiredMode = mode;
                    }
                    session.hostPausedControl = hostPausedControl;
                    Some(session.activeSummary())
                };
                if let Some(summary) = summaryOpt {
                    if mode == SessionMode::Control {
                        let sec = Arc::clone(&self.security);
                        let sid = sessionId.to_owned();
                        tokio::task::spawn_blocking(move || {
                            let _ = sec.updateAudit(&sid, |entry| {
                                entry.mode = SessionMode::Control;
                            });
                        });
                    }
                    self.broadcastHostEvent(&json!({
                        "type": "sessionUpdated",
                        "activeSession": summary,
                    }));
                }
                false
            }
            WorkerToHost::Stats {
                fps,
                bitrateBps,
                encodeMs,
                width,
                height,
                framesSent,
                absCaptureTimeEnabled,
                relayBytes,
            } => {
                let mut state = self.state.lock();
                if let Some(session) = state.sessions.get_mut(sessionId)
                    && !session.isClosed()
                    && session.workerGeneration == generation
                {
                    if let Some(bytes) = relayBytes {
                        session.relayBytes = Some(bytes);
                    }
                    session.lastStats = Some(SessionStatsSnapshot {
                        fps,
                        bitrateBps,
                        encodeMs,
                        width,
                        height,
                        framesSent,
                        absCaptureTimeEnabled,
                        relayBytes: session.relayBytes,
                    });
                }
                false
            }
            WorkerToHost::Error { code, message } => {
                let cleanCode = if code.trim().is_empty() {
                    "worker_error".to_owned()
                } else {
                    code.trim().to_owned()
                };
                let cleanMsg = if message.trim().is_empty() {
                    "宿主机媒体工作进程发生错误，会话已断开".to_owned()
                } else {
                    message.trim().to_owned()
                };
                self.closeSessionFromWorker(
                    sessionId,
                    generation,
                    &cleanCode,
                    Some((&cleanCode, &cleanMsg)),
                )
                .await;
                true
            }
            WorkerToHost::Closed { reason } => {
                let cleanReason = if reason.trim().is_empty() {
                    "worker_closed".to_owned()
                } else {
                    reason.trim().to_owned()
                };
                self.closeSessionFromWorker(sessionId, generation, &cleanReason, None)
                    .await;
                true
            }
        }
    }

    async fn handleWorkerExited(&self, sessionId: &str, generation: u64, unexpected: bool) {
        if unexpected {
            self.closeSessionFromWorker(
                sessionId,
                generation,
                "worker_crashed",
                Some((
                    "worker_crashed",
                    "宿主机媒体工作进程异常退出，会话已断开，请重新发起连接",
                )),
            )
            .await;
        } else {
            self.closeSessionFromWorker(sessionId, generation, "worker_exited", None)
                .await;
        }
    }

    async fn closeSessionFromWorker(
        &self,
        sessionId: &str,
        generation: u64,
        reason: &str,
        errorPayload: Option<(&str, &str)>,
    ) {
        let closedInfo = {
            let mut state = self.state.lock();
            let Some(session) = state.sessions.get_mut(sessionId) else {
                return;
            };
            if session.isClosed() || session.workerGeneration != generation {
                return;
            }
            let now = nowMillis();
            let startedAt = session.createdAt;
            let mediaPath = session.mediaPath;
            let relayBytes = session.relayBytes;
            session.phase = SessionPhase::Closed;
            session.closedAt = Some(now);
            session.offerSdp = None;
            session.notifyClosed();
            let worker = session.worker.take();
            if let Some((errCode, errMsg)) = errorPayload {
                session.pushEvent(
                    &json!({
                        "type": "error",
                        "sessionId": sessionId,
                        "code": errCode,
                        "message": errMsg,
                    }),
                    false,
                );
            }
            session.pushEvent(
                &json!({
                    "type": "closed",
                    "sessionId": sessionId,
                    "reason": reason,
                }),
                true,
            );
            if state.activeSessionId.as_deref() == Some(sessionId) {
                state.activeSessionId = None;
            }
            Some((worker, startedAt, now, mediaPath, relayBytes))
        };

        if let Some((worker, startedAt, now, mediaPath, relayBytes)) = closedInfo {
            self.finishAuditAsync(sessionId, startedAt, now, reason, mediaPath, relayBytes);
            self.broadcastHostEvent(&json!({
                "type": "sessionClosed",
                "sessionId": sessionId,
                "reason": reason,
            }));
            if let Some(worker) = worker {
                stopWorkerAsync(worker, reason).await;
            }
        }
    }

    async fn abortActiveSessionOnWorkerError(&self, sessionId: &str, code: &str, message: &str) {
        let info = {
            let mut state = self.state.lock();
            let Some(session) = state.sessions.get_mut(sessionId) else {
                return;
            };
            if session.isClosed() {
                return;
            }
            let now = nowMillis();
            let startedAt = session.createdAt;
            let relayBytes = session.relayBytes;
            session.phase = SessionPhase::Closed;
            session.closedAt = Some(now);
            session.offerSdp = None;
            session.notifyClosed();
            let worker = session.worker.take();
            session.pushEvent(
                &json!({
                    "type": "error",
                    "sessionId": sessionId,
                    "code": code,
                    "message": message,
                }),
                false,
            );
            session.pushEvent(
                &json!({
                    "type": "closed",
                    "sessionId": sessionId,
                    "reason": code,
                }),
                true,
            );
            if state.activeSessionId.as_deref() == Some(sessionId) {
                state.activeSessionId = None;
            }
            Some((worker, startedAt, now, relayBytes))
        };

        if let Some((worker, startedAt, now, relayBytes)) = info {
            self.finishAuditAsync(sessionId, startedAt, now, code, None, relayBytes);
            self.broadcastHostEvent(&json!({
                "type": "sessionClosed",
                "sessionId": sessionId,
                "reason": code,
            }));
            if let Some(worker) = worker {
                stopWorkerAsync(worker, code).await;
            }
        }
    }

    fn failApprovingPending(&self, sessionId: &str, code: &str, message: &str) {
        let info = {
            let mut state = self.state.lock();
            if state
                .pending
                .as_ref()
                .is_some_and(|p| p.sessionId == sessionId)
            {
                state.pending = None;
            }
            let Some(session) = state.sessions.get_mut(sessionId) else {
                return;
            };
            if session.isClosed() {
                return;
            }
            let now = nowMillis();
            let startedAt = session.createdAt;
            session.phase = SessionPhase::Closed;
            session.closedAt = Some(now);
            session.offerSdp = None;
            session.notifyClosed();
            session.pushEvent(
                &json!({
                    "type": "error",
                    "sessionId": sessionId,
                    "code": code,
                    "message": message,
                }),
                false,
            );
            session.pushEvent(
                &json!({
                    "type": "closed",
                    "sessionId": sessionId,
                    "reason": code,
                }),
                true,
            );
            Some((startedAt, now))
        };

        if let Some((startedAt, now)) = info {
            self.finishAuditAsync(sessionId, startedAt, now, code, None, None);
            self.broadcastHostEvent(&json!({
                "type": "pendingCleared",
                "sessionId": sessionId,
                "reason": code,
            }));
        }
    }

    fn timeoutPendingSession(&self, sessionId: &str) {
        let expired = {
            let mut state = self.state.lock();
            let now = nowMillis();
            let Some(pending) = state.pending.as_ref() else {
                return;
            };
            if pending.sessionId != sessionId || pending.approving || pending.expiresAt > now {
                return;
            }
            state.pending = None;
            let Some(session) = state.sessions.get_mut(sessionId) else {
                return;
            };
            if session.phase != SessionPhase::Pending {
                return;
            }
            let startedAt = session.createdAt;
            session.phase = SessionPhase::Closed;
            session.closedAt = Some(now);
            session.offerSdp = None;
            session.notifyClosed();
            session.pushEvent(
                &json!({
                    "type": "rejected",
                    "sessionId": sessionId,
                    "reason": "timeout",
                }),
                false,
            );
            session.pushEvent(
                &json!({
                    "type": "closed",
                    "sessionId": sessionId,
                    "reason": "timeout",
                }),
                true,
            );
            Some((startedAt, now))
        };

        if let Some((startedAt, now)) = expired {
            self.finishAuditAsync(sessionId, startedAt, now, "timeout", None, None);
            self.broadcastHostEvent(&json!({
                "type": "pendingCleared",
                "sessionId": sessionId,
                "reason": "timeout",
            }));
        }
    }

    fn expirePendingIfNeeded(&self) {
        let expiredId = {
            let state = self.state.lock();
            let now = nowMillis();
            state
                .pending
                .as_ref()
                .filter(|p| !p.approving && p.expiresAt <= now)
                .map(|p| p.sessionId.clone())
        };
        if let Some(id) = expiredId {
            self.timeoutPendingSession(&id);
        }
    }

    async fn disconnectSpecific(&self, sessionId: &str, reason: &str) -> bool {
        enum DisconnectedTarget {
            None,
            Pending {
                startedAt: i64,
                now: i64,
            },
            Active {
                worker: Option<Arc<WorkerSession>>,
                startedAt: i64,
                now: i64,
                mediaPath: Option<MediaPath>,
                relayBytes: Option<u64>,
            },
        }

        let target = {
            let mut state = self.state.lock();
            let Some(session) = state.sessions.get_mut(sessionId) else {
                return false;
            };
            if session.isClosed() {
                DisconnectedTarget::None
            } else {
                let now = nowMillis();
                let startedAt = session.createdAt;
                let mediaPath = session.mediaPath;
                let relayBytes = session.relayBytes;
                let wasPending = session.phase == SessionPhase::Pending;
                session.phase = SessionPhase::Closed;
                session.closedAt = Some(now);
                session.offerSdp = None;
                session.notifyClosed();
                let worker = session.worker.take();
                if wasPending {
                    session.pushEvent(
                        &json!({
                            "type": "rejected",
                            "sessionId": sessionId,
                            "reason": reason,
                        }),
                        false,
                    );
                }
                session.pushEvent(
                    &json!({
                        "type": "closed",
                        "sessionId": sessionId,
                        "reason": reason,
                    }),
                    true,
                );
                if state
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.sessionId == sessionId)
                {
                    state.pending = None;
                }
                if state.activeSessionId.as_deref() == Some(sessionId) {
                    state.activeSessionId = None;
                }
                if wasPending {
                    DisconnectedTarget::Pending { startedAt, now }
                } else {
                    DisconnectedTarget::Active {
                        worker,
                        startedAt,
                        now,
                        mediaPath,
                        relayBytes,
                    }
                }
            }
        };

        match target {
            DisconnectedTarget::None => false,
            DisconnectedTarget::Pending { startedAt, now } => {
                self.finishAuditAsync(sessionId, startedAt, now, reason, None, None);
                self.broadcastHostEvent(&json!({
                    "type": "pendingCleared",
                    "sessionId": sessionId,
                    "reason": reason,
                }));
                true
            }
            DisconnectedTarget::Active {
                worker,
                startedAt,
                now,
                mediaPath,
                relayBytes,
            } => {
                self.finishAuditAsync(sessionId, startedAt, now, reason, mediaPath, relayBytes);
                self.broadcastHostEvent(&json!({
                    "type": "sessionClosed",
                    "sessionId": sessionId,
                    "reason": reason,
                }));
                if let Some(worker) = worker {
                    stopWorkerAsync(worker, reason).await;
                }
                true
            }
        }
    }

    async fn disconnectAll(&self, reason: &str) -> bool {
        struct ClosedActive {
            sessionId: String,
            worker: Option<Arc<WorkerSession>>,
            startedAt: i64,
            endedAt: i64,
            mediaPath: Option<MediaPath>,
            relayBytes: Option<u64>,
        }
        let mut pendingClosed: Option<(String, i64, i64)> = None;
        let mut activeClosed: Option<ClosedActive> = None;

        {
            let mut state = self.state.lock();
            let now = nowMillis();
            if let Some(pending) = state.pending.take()
                && let Some(session) = state.sessions.get_mut(&pending.sessionId)
                && !session.isClosed()
            {
                let startedAt = session.createdAt;
                session.phase = SessionPhase::Closed;
                session.closedAt = Some(now);
                session.offerSdp = None;
                session.notifyClosed();
                session.pushEvent(
                    &json!({
                        "type": "rejected",
                        "sessionId": pending.sessionId,
                        "reason": reason,
                    }),
                    false,
                );
                session.pushEvent(
                    &json!({
                        "type": "closed",
                        "sessionId": pending.sessionId,
                        "reason": reason,
                    }),
                    true,
                );
                pendingClosed = Some((pending.sessionId, startedAt, now));
            }

            if let Some(activeId) = state.activeSessionId.take()
                && let Some(session) = state.sessions.get_mut(&activeId)
                && !session.isClosed()
            {
                let startedAt = session.createdAt;
                let mediaPath = session.mediaPath;
                let relayBytes = session.relayBytes;
                session.phase = SessionPhase::Closed;
                session.closedAt = Some(now);
                session.offerSdp = None;
                session.notifyClosed();
                let worker = session.worker.take();
                session.pushEvent(
                    &json!({
                        "type": "closed",
                        "sessionId": activeId,
                        "reason": reason,
                    }),
                    true,
                );
                activeClosed = Some(ClosedActive {
                    sessionId: activeId,
                    worker,
                    startedAt,
                    endedAt: now,
                    mediaPath,
                    relayBytes,
                });
            }
        }

        let mut any = false;
        if let Some((sid, startedAt, now)) = pendingClosed {
            any = true;
            self.finishAuditAsync(&sid, startedAt, now, reason, None, None);
            self.broadcastHostEvent(&json!({
                "type": "pendingCleared",
                "sessionId": sid,
                "reason": reason,
            }));
        }
        if let Some(closed) = activeClosed {
            any = true;
            self.finishAuditAsync(
                &closed.sessionId,
                closed.startedAt,
                closed.endedAt,
                reason,
                closed.mediaPath,
                closed.relayBytes,
            );
            self.broadcastHostEvent(&json!({
                "type": "sessionClosed",
                "sessionId": closed.sessionId,
                "reason": reason,
            }));
            if let Some(worker) = closed.worker {
                stopWorkerAsync(worker, reason).await;
            }
        }
        any
    }

    fn snapshotSummaries(&self) -> (Option<PendingSessionSummary>, Option<ActiveSessionSummary>) {
        let state = self.state.lock();
        let pending = state
            .pending
            .as_ref()
            .and_then(|p| state.sessions.get(&p.sessionId))
            .filter(|s| s.phase == SessionPhase::Pending)
            .map(SessionRecord::pendingSummary);
        let active = state
            .activeSessionId
            .as_deref()
            .and_then(|id| state.sessions.get(id))
            .filter(|s| !s.isClosed())
            .map(SessionRecord::activeSummary);
        (pending, active)
    }

    fn buildHostSnapshotJson(&self) -> Value {
        let enabled = self.settings.get().enabled;
        let (pending, activeSession) = self.snapshotSummaries();
        json!({
            "type": "snapshot",
            "enabled": enabled,
            "pending": pending,
            "activeSession": activeSession,
        })
    }

    fn broadcastHostEvent(&self, event: &Value) {
        let mut line = event.to_string();
        line.push('\n');
        let mut streams = self.hostStreams.lock();
        streams.retain(|_, tx| tx.send(line.clone()).is_ok());
    }

    fn recordAuditAsync(&self, entry: AuditEntry) {
        let security = Arc::clone(&self.security);
        tokio::task::spawn_blocking(move || {
            let _ = security.recordAudit(entry);
        });
    }

    fn finishAuditAsync(
        &self,
        sessionId: &str,
        startedAt: i64,
        endedAt: i64,
        outcome: &str,
        mediaPath: Option<MediaPath>,
        relayBytes: Option<u64>,
    ) {
        let security = Arc::clone(&self.security);
        let id = sessionId.to_owned();
        let outcomeOwned = outcome.to_owned();
        let durationMs = u64::try_from(endedAt.saturating_sub(startedAt).max(0)).unwrap_or(0);
        tokio::task::spawn_blocking(move || {
            let _ = security.updateAudit(&id, |entry| {
                entry.endedAt = Some(endedAt);
                entry.durationMs = Some(durationMs);
                if let Some(path) = mediaPath {
                    entry.mediaPath = Some(path);
                }
                if let Some(bytes) = relayBytes {
                    entry.relayBytes = Some(bytes);
                }
                entry.outcome = outcomeOwned;
            });
        });
    }
}

async fn stopWorkerAsync(worker: Arc<WorkerSession>, reason: &str) {
    let reasonOwned = reason.to_owned();
    let _ = tokio::task::spawn_blocking(move || {
        worker.stopBlocking(&reasonOwned);
    })
    .await;
}

fn buildNdjsonResponse<S>(bodyStream: S) -> Response
where
    S: futures_util::Stream<Item = Result<Bytes, Infallible>> + Send + 'static,
{
    let mut response = Response::new(Body::from_stream(bodyStream));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, no-transform"),
    );
    headers.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    response
}

fn checkRateLimit(
    buckets: &mut HashMap<String, VecDeque<Instant>>,
    accountKey: &str,
) -> Result<(), ManagerError> {
    let now = Instant::now();
    buckets.retain(|_, queue| {
        while queue
            .front()
            .is_some_and(|ts| now.saturating_duration_since(*ts) >= rateLimitWindow)
        {
            queue.pop_front();
        }
        !queue.is_empty()
    });
    let entry = buckets.entry(accountKey.to_owned()).or_default();
    if entry.len() >= rateLimitMaxRequests {
        return Err(ManagerError::tooMany("请求过于频繁，请稍后再试"));
    }
    entry.push_back(now);
    Ok(())
}

fn normalizeViewport(spec: Option<ViewportSpec>) -> Result<(u32, u32), ManagerError> {
    let Some(v) = spec else {
        return Ok((defaultViewportWidth, defaultViewportHeight));
    };
    if v.width == 0 || v.height == 0 || v.width > 16_384 || v.height > 16_384 {
        return Err(ManagerError::bad("视口尺寸参数无效"));
    }
    if !v.dpr.is_finite() || v.dpr <= 0.0 || v.dpr > 8.0 {
        return Err(ManagerError::bad("视口像素比参数无效"));
    }
    let scale = v.dpr.clamp(0.5, 4.0);
    let rawW = ((v.width as f64) * scale).round() as u32;
    let rawH = ((v.height as f64) * scale).round() as u32;
    // 编码器要求偶数分辨率，同时夹紧到安全范围。
    let width = (rawW.clamp(320, 3840) & !1).max(320);
    let height = (rawH.clamp(240, 2160) & !1).max(240);
    Ok((width, height))
}

fn normalizeDisplayId(raw: Option<String>) -> Result<Option<String>, ManagerError> {
    let Some(id) = raw else {
        return Ok(None);
    };
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > maxDisplayIdChars || trimmed.chars().any(char::is_control) {
        return Err(ManagerError::bad("显示器标识参数无效"));
    }
    Ok(Some(trimmed.to_owned()))
}

fn isBidiControl(c: char) -> bool {
    matches!(
        c,
        '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

fn sanitizeDeviceName(raw: &str) -> String {
    let mut out = String::new();
    let mut prevSpace = false;
    let mut count = 0usize;
    for c in raw.chars() {
        if count >= maxDeviceNameChars {
            break;
        }
        if isBidiControl(c) {
            continue;
        }
        if c.is_control() {
            if matches!(c, '\t' | '\n' | '\r') && !out.is_empty() && !prevSpace {
                out.push(' ');
                prevSpace = true;
                count += 1;
            }
            continue;
        }
        if c.is_whitespace() {
            if !out.is_empty() && !prevSpace {
                out.push(' ');
                prevSpace = true;
                count += 1;
            }
            continue;
        }
        out.push(c);
        prevSpace = false;
        count += 1;
    }
    let cleaned = out.trim();
    if cleaned.is_empty() {
        defaultDeviceName.to_owned()
    } else {
        cleaned.to_owned()
    }
}

fn nowMillis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn nowUnixSecs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
