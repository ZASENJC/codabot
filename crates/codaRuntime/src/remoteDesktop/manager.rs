//! 宿主机桌面远程控制的控制面状态机与生命周期监管。
//!
//! 协调配置、安全凭据与审计、单待确认窗口、单活跃会话、查看端与宿主机 NDJSON 事件流，
//! 以及媒体工作进程的异步监管与异常隔离。
#![allow(non_snake_case, non_upper_case_globals)]

mod admission;
mod confirmation;
mod messages;

use super::{
    HostCapabilities, IceCandidateWire, IceServerConfig, MediaPath, PinChallengeSpec, RelaySource,
    RoutePolicy, SelfHostedServer, SessionMode, VideoCodec, ViewportSpec,
    security::{
        AuditEntry, HostDtlsMaterial, PinVerifyOutcome, SecurityStore, TrustedDevice,
        UnattendedGateState, UnattendedPinStatus, deriveShortCode, extractSdpFingerprint,
        fingerprintsMatch, generateRandomHex16, generateRandomHex32,
    },
    settings::{
        ManualTurnConfigInput, RemoteDesktopSettingsPatch, SettingsHandle,
        buildInitialStunIceServers, buildSessionTurnIceServers, collectWorkerStunServers,
        issueTurnCredential, maxRelayAcquiresPerSession, parseManualTurnConfig,
        parseTurnConnectionString, turnBootstrapCredentialTtlSecs, turnCredentialRefreshLeadSecs,
        turnCredentialTtlSecs, turnTestCredentialTtlSecs,
    },
    workerClient::{
        HostToWorker, ProbeResult, WorkerEvent, WorkerSession, WorkerToHost, runProbe,
    },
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
    path::{Path, PathBuf},
    sync::{
        Arc,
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

/// 批准时一次性移交启动参数，不在进程异步拉起期间重复读取可变会话状态。
struct WorkerLaunch {
    sessionId: String,
    expectedViewerFingerprint: String,
    offerSdp: String,
    displayId: Option<String>,
    viewportWidth: u32,
    viewportHeight: u32,
    initialMode: SessionMode,
    controlAllowed: bool,
    pinChallenge: Option<PinChallengeSpec>,
}

impl SessionRecord {
    fn approve(
        &mut self,
        mode: SessionMode,
        trusted: bool,
        pinChallenge: Option<PinChallengeSpec>,
    ) -> WorkerLaunch {
        let offerSdp = self
            .offerSdp
            .take()
            .expect("validated pending session offerSdp exists");
        self.mode = mode;
        self.desiredMode = mode;
        self.controlAllowed = mode == SessionMode::Control;
        self.hostPausedControl = false;
        self.pinVerified = pinChallenge.is_none();
        self.pinChallengeActive = pinChallenge.as_ref().map(|c| c.challenge.clone());
        self.phase = SessionPhase::Approved;
        self.trusted = trusted;
        self.expiresAt = None;
        WorkerLaunch {
            sessionId: self.sessionId.clone(),
            expectedViewerFingerprint: self.viewerFingerprint.clone(),
            offerSdp,
            displayId: self.displayId.clone(),
            viewportWidth: self.viewportWidth,
            viewportHeight: self.viewportHeight,
            initialMode: mode,
            controlAllowed: self.controlAllowed,
            pinChallenge,
        }
    }

    fn confirmed(&mut self, approvedMode: SessionMode) {
        self.pushEvent(
            &json!({
                "type": "confirmed",
                "sessionId": self.sessionId,
                "trusted": self.trusted,
                "mode": approvedMode,
            }),
            false,
        );
    }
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
    hostDeviceId: tokio::sync::OnceCell<String>,
    deviceId: fn(&Path) -> String,
    settings: SettingsHandle,
    security: Arc<SecurityStore>,
    activateWindow: Box<dyn Fn() + Send + Sync>,
    probeCache: Mutex<ProbeCache>,
    state: Mutex<ManagerState>,
    hostStreams: Mutex<HashMap<u64, mpsc::UnboundedSender<String>>>,
    nextStreamId: AtomicU64,
    shuttingDown: AtomicBool,
}

impl RemoteDesktopManager {
    pub fn new(
        dataDir: PathBuf,
        vaultProfile: String,
        deviceId: fn(&Path) -> String,
        activateWindow: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Self> {
        let settings = SettingsHandle::new(dataDir.clone());
        let security = Arc::new(SecurityStore::new(dataDir.clone(), vaultProfile));
        Arc::new(Self {
            dataDir,
            hostDeviceId: tokio::sync::OnceCell::new(),
            deviceId,
            settings,
            security,
            activateWindow: Box::new(activateWindow),
            probeCache: Mutex::new(ProbeCache { result: None }),
            state: Mutex::new(ManagerState::default()),
            hostStreams: Mutex::new(HashMap::new()),
            nextStreamId: AtomicU64::new(1),
            shuttingDown: AtomicBool::new(false),
        })
    }

    async fn resolveHostDeviceId(&self) -> String {
        self.hostDeviceId
            .get_or_init(|| async {
                let dataDir = self.dataDir.clone();
                let deviceId = self.deviceId;
                tokio::task::spawn_blocking(move || deviceId(&dataDir))
                    .await
                    .unwrap_or_else(|_| deviceId(&self.dataDir))
            })
            .await
            .clone()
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

        let mut heartbeat = interval_at(TokioInstant::now() + heartbeatInterval, heartbeatInterval);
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
                let remaining =
                    maxBufferedCandidates.saturating_sub(session.bufferedViewerCandidates.len());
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
                (
                    None,
                    None,
                    Some((killedWorker, startedAt, now, mediaPath, relayBytes)),
                )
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
                return Err(ManagerError::tooMany(
                    "当前会话申请中转次数已达上限，请重新发起连接",
                ));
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
                return Err(ManagerError::tooMany(
                    "当前会话申请中转次数已达上限，请重新发起连接",
                ));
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
            let secretOpt =
                match tokio::task::spawn_blocking(move || security.loadTurnSecret()).await {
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

    /// 宿主机一键断开指定或当前全部会话（`POST /api/remoteDesktop/settings/disconnect`）。
    pub async fn hostDisconnect(&self, sessionIdOption: Option<String>) -> DisconnectResponse {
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

        let mut heartbeat = interval_at(TokioInstant::now() + heartbeatInterval, heartbeatInterval);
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
        let (hasSecret, unattendedPin, trustedDevices, audit) =
            tokio::task::spawn_blocking(move || {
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
    pub async fn saveTurnSettings(
        &self,
        req: SaveTurnRequest,
    ) -> Result<HostSettingsView, ManagerError> {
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
    pub async fn testTurnSettings(
        &self,
        req: TestTurnRequest,
    ) -> Result<TurnTestResponse, ManagerError> {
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
    pub async fn setPinSettings(
        &self,
        req: SetPinRequest,
    ) -> Result<HostSettingsView, ManagerError> {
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
            return Err(ManagerError::bad(
                "请填写 6 到 8 位数字密码，或指定解锁/清除操作",
            ));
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
                return Err(ManagerError::conflict(
                    "当前会话仅申请了只读查看，未授予远程控制权限",
                ));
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

    async fn launchWorker(self: Arc<Self>, hostMaterial: HostDtlsMaterial, launch: WorkerLaunch) {
        let WorkerLaunch {
            sessionId,
            expectedViewerFingerprint,
            offerSdp,
            displayId,
            viewportWidth,
            viewportHeight,
            initialMode,
            controlAllowed,
            pinChallenge,
        } = launch;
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

        let Some((generation, pendingCandidates, pendingRelaySource, currentMode, currentPaused)) =
            attachResult
        else {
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
