//! Outbound cloud-relay WebSocket agent (`/__relay/agent`) owned by Rust `DesktopAccountAuthority`.
//! Acquires `aud="codaWorkbench"` tokens internally without exposing plaintext tokens,
//! maintains heartbeat/auth-refresh/reconnect state machine, and hands `hreq` traffic to the
//! in-process `RelayHandler` with 4 MiB per-request backpressure.
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    DesktopAccountAuthority, DesktopAccountError, DesktopAccountSnapshot, DesktopAudience,
    migration::sha256Hex,
    oidcAuthority::{connectOrigin, isLoopbackUrl, isNonProduction},
    sameAccountSnapshot,
};
use axum::{body::Body as AxumBody, extract::Request as AxumRequest, response::Response as AxumResponse};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use hyper::{
    HeaderMap, Method, Request,
    body::{Body as _, Frame},
    header::{HeaderName, HeaderValue},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    future::Future,
    io,
    pin::Pin,
    sync::{
        Arc, Mutex as StdMutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant, SystemTime},
};
use tokio::{
    net::TcpStream,
    sync::{Mutex, Notify, mpsc},
    task::JoinHandle,
    time::{Instant as TokioInstant, interval, sleep, sleep_until, timeout},
};
use tokio_tungstenite::{
    client_async_tls_with_config,
    tungstenite::{
        Message,
        client::IntoClientRequest,
        protocol::{CloseFrame, frame::coding::CloseCode},
    },
};
use tokio_util::sync::CancellationToken;
use url::Url;
use zeroize::Zeroizing;

const defaultRelayEventPath: &str = "/__coda_relay_event";
const chunkFrame: u8 = 1;
const bodyFrame: u8 = 2;
const chunkBytes: usize = 256 * 1024;
const windowBytes: u64 = 4 * 1024 * 1024;
const pingIntervalDuration: Duration = Duration::from_secs(25);
const readyTimeoutDuration: Duration = Duration::from_secs(15);
const pongTimeoutDuration: Duration = Duration::from_secs(65);
const controlAuthIntervalDuration: Duration = Duration::from_secs(4 * 60);
const controlAuthRetryBaseSecs: u64 = 20;
const controlAuthRetryMaxSecs: u64 = 80;
const accountCheckIntervalDuration: Duration = Duration::from_secs(30);
const eventNotifyTimeout: Duration = Duration::from_secs(5);
const maxOutboundQueue: usize = 128;
const resumeDebounceMs: u64 = 400;
const attemptCancelMinElapsed: Duration = Duration::from_millis(300);
const fastReconnectCooldown: Duration = Duration::from_millis(250);
const probeTimeoutDuration: Duration = Duration::from_secs(3);
const monitorTickDuration: Duration = Duration::from_secs(2);
const clockJumpDriftThreshold: Duration = Duration::from_secs(5);
const clockJumpWallThreshold: Duration = Duration::from_secs(7);

const allowedResponseHeaders: &[&str] = &[
    "content-type",
    "content-length",
    "content-range",
    "accept-ranges",
    "content-disposition",
    "cache-control",
    "etag",
    "last-modified",
    "location",
    "x-content-type-options",
    "content-security-policy",
];

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RelayConfigUpdate {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub primary: Option<bool>,
    #[serde(default)]
    pub primaryDirectory: Option<String>,
    #[serde(default)]
    pub lanAddresses: Option<Vec<String>>,
    #[serde(default)]
    pub lanCertificate: Option<String>,
    #[serde(default)]
    pub deviceName: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RelayAgentStatus {
    pub running: bool,
    pub enabled: bool,
    pub connected: bool,
    pub error: String,
    pub latencyMs: Option<u64>,
    pub origin: String,
    pub deviceId: String,
}

#[derive(Debug, Clone)]
pub enum RelayEvent {
    Config { enabled: bool },
    PrimaryReplaced,
}

/// 进程内接力请求处理器：由 `coda-runtime` 实现，直接进入与公开网关一致的受守卫路由。
pub trait RelayHandler: Send + Sync {
    fn handle(
        &self,
        request: AxumRequest,
        relayOrigin: String,
    ) -> Pin<Box<dyn Future<Output = AxumResponse> + Send + '_>>;

    fn onEvent(&self, event: RelayEvent) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

#[derive(Debug, Clone)]
pub struct RelayDirectConfig {
    pub deviceId: String,
    pub deviceName: String,
    pub platform: String,
    pub appVersion: String,
    pub enabled: bool,
    pub primary: bool,
    pub primaryDirectory: String,
    pub lanAddresses: Vec<String>,
    pub lanCertificate: String,
}

#[derive(Clone)]
struct RuntimeConfig {
    handler: Arc<dyn RelayHandler>,
    deviceId: String,
    deviceName: String,
    platform: String,
    appVersion: String,
    enabled: bool,
    primary: bool,
    primaryDirectory: String,
    lanAddresses: Vec<String>,
    lanCertificate: String,
}

impl RuntimeConfig {
    fn effectiveEnabled(&self) -> bool {
        self.enabled || self.primary
    }

    fn stateSignature(&self) -> String {
        json!([
            self.effectiveEnabled(),
            self.primary,
            self.primaryDirectory,
            self.lanAddresses,
            self.lanCertificate,
        ])
        .to_string()
    }

    fn registerFrame(&self) -> Value {
        let name: String = self.deviceName.chars().take(100).collect();
        let platform: String = self.platform.chars().take(40).collect();
        let appVersion = if self.appVersion.len() <= 64
            && self
                .appVersion
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'))
        {
            self.appVersion.as_str()
        } else {
            ""
        };
        let mut frame = json!({
            "t": "register",
            "idScheme": 2,
            "deviceId": self.deviceId,
            "name": if name.is_empty() { "Coda Bot" } else { name.as_str() },
            "platform": platform,
            "appVersion": appVersion,
            "enabled": self.effectiveEnabled(),
            "primary": self.primary,
            "primaryDirectory": self.primaryDirectory,
            "lanAddresses": [],
        });
        if !self.lanCertificate.is_empty() {
            frame["lanTls"] = json!({
                "certificate": self.lanCertificate,
                "addresses": self.lanAddresses,
            });
        }
        frame
    }

    fn stateFrame(&self, id: Option<&str>) -> Value {
        let mut frame = json!({
            "t": "state",
            "enabled": self.effectiveEnabled(),
            "primary": self.primary,
            "primaryDirectory": self.primaryDirectory,
            "lanAddresses": [],
        });
        if !self.lanCertificate.is_empty() {
            frame["lanTls"] = json!({
                "certificate": self.lanCertificate,
                "addresses": self.lanAddresses,
            });
        }
        if let Some(reqId) = id {
            frame["id"] = Value::String(reqId.to_owned());
        }
        frame
    }
}

struct SharedState {
    running: bool,
    connected: bool,
    error: String,
    latencyMs: Option<u64>,
    origin: String,
    authBlockedSnapshotKey: String,
    config: Option<RuntimeConfig>,
    lastReportedSignature: String,
    activeLinkCancel: Option<CancellationToken>,
    activeOutbound: Option<mpsc::Sender<OutboundCommand>>,
    loopCancel: Option<CancellationToken>,
    loopTask: Option<JoinHandle<()>>,
}

enum OutboundCommand {
    Text(String),
    Binary(Bytes),
    Close(u16),
}

struct LocalJobHandle {
    cancel: CancellationToken,
    bodyTx: Option<mpsc::Sender<Bytes>>,
    unacked: Arc<AtomicU64>,
    ackWake: Arc<Notify>,
}

struct ConnectOutcome {
    code: u16,
    tokenSha256: String,
    snapshot: DesktopAccountSnapshot,
}

struct AttemptSlot {
    seq: u64,
    token: CancellationToken,
    startedAt: Instant,
    runtime: Option<tokio::runtime::Handle>,
    deferredScheduled: bool,
}

pub struct RelayAgent {
    authority: Arc<DesktopAccountAuthority>,
    state: Mutex<SharedState>,
    loopWake: Notify,
    probeWake: Notify,
    probePending: AtomicBool,
    fastReconnect: AtomicBool,
    waitingBackoff: AtomicBool,
    lastPowerSignalMs: AtomicU64,
    lastNetworkSignalMs: AtomicU64,
    startedAt: Instant,
    attemptSeq: Arc<AtomicU64>,
    attemptCancel: StdMutex<Option<AttemptSlot>>,
}

impl RelayAgent {
    pub fn new(authority: Arc<DesktopAccountAuthority>) -> Arc<Self> {
        Arc::new(Self {
            authority,
            state: Mutex::new(SharedState {
                running: false,
                connected: false,
                error: String::new(),
                latencyMs: None,
                origin: String::new(),
                authBlockedSnapshotKey: String::new(),
                config: None,
                lastReportedSignature: String::new(),
                activeLinkCancel: None,
                activeOutbound: None,
                loopCancel: None,
                loopTask: None,
            }),
            loopWake: Notify::new(),
            probeWake: Notify::new(),
            probePending: AtomicBool::new(false),
            fastReconnect: AtomicBool::new(false),
            waitingBackoff: AtomicBool::new(false),
            lastPowerSignalMs: AtomicU64::new(0),
            lastNetworkSignalMs: AtomicU64::new(0),
            startedAt: Instant::now(),
            attemptSeq: Arc::new(AtomicU64::new(0)),
            attemptCancel: StdMutex::new(None),
        })
    }

    /// 以进程内处理器模式启动接力代理。
    pub async fn startDirect(
        self: &Arc<Self>,
        input: RelayDirectConfig,
        handler: Arc<dyn RelayHandler>,
    ) -> Result<RelayAgentStatus, DesktopAccountError> {
        if uuid::Uuid::parse_str(input.deviceId.trim()).is_err() {
            return Err(DesktopAccountError::badRequest("接力设备标识无效"));
        }
        let runtimeCfg = RuntimeConfig {
            handler,
            deviceId: input.deviceId.trim().to_lowercase(),
            deviceName: input.deviceName,
            platform: input.platform,
            appVersion: input.appVersion,
            enabled: input.enabled || input.primary,
            primary: input.primary,
            primaryDirectory: input.primaryDirectory,
            lanAddresses: input.lanAddresses,
            lanCertificate: input.lanCertificate,
        };
        self.startWithConfig(runtimeCfg).await
    }

    async fn startWithConfig(
        self: &Arc<Self>,
        runtimeCfg: RuntimeConfig,
    ) -> Result<RelayAgentStatus, DesktopAccountError> {
        // Stop any previous generation cleanly before starting a new one.
        self.stop().await;

        let loopCancel = CancellationToken::new();
        {
            let mut st = self.state.lock().await;
            st.running = true;
            st.connected = false;
            st.error.clear();
            st.latencyMs = None;
            st.origin.clear();
            st.lastReportedSignature.clear();
            st.config = Some(runtimeCfg);
            st.loopCancel = Some(loopCancel.clone());
        }

        let agent = Arc::clone(self);
        let handle = tokio::spawn(async move {
            agent.connectLoop(loopCancel).await;
        });

        let mut st = self.state.lock().await;
        st.loopTask = Some(handle);
        Ok(Self::statusFromState(&st))
    }

    pub async fn stop(&self) {
        let (loopCancel, linkCancel, task) = {
            let mut st = self.state.lock().await;
            st.running = false;
            st.connected = false;
            st.latencyMs = None;
            st.activeOutbound = None;
            (
                st.loopCancel.take(),
                st.activeLinkCancel.take(),
                st.loopTask.take(),
            )
        };
        self.probePending.store(false, Ordering::Release);
        self.fastReconnect.store(false, Ordering::Release);
        self.waitingBackoff.store(false, Ordering::Release);
        self.attemptSeq.fetch_add(1, Ordering::AcqRel);
        if let Some(slot) = self
            .attemptCancel
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .take()
        {
            slot.token.cancel();
        }
        if let Some(cancel) = linkCancel {
            cancel.cancel();
        }
        if let Some(cancel) = loopCancel {
            cancel.cancel();
        }
        self.probeWake.notify_waiters();
        self.loopWake.notify_waiters();
        if let Some(handle) = task {
            let mut handle = handle;
            if timeout(Duration::from_secs(3), &mut handle).await.is_err() {
                handle.abort();
            }
        }
    }

    pub async fn updateConfig(&self, update: RelayConfigUpdate) -> RelayAgentStatus {
        let outboundToSend = {
            let mut st = self.state.lock().await;
            if let Some(cfg) = st.config.as_mut() {
                if let Some(primary) = update.primary {
                    cfg.primary = primary;
                }
                if let Some(enabled) = update.enabled {
                    cfg.enabled = enabled || cfg.primary;
                } else if cfg.primary {
                    cfg.enabled = true;
                }
                if let Some(dir) = update.primaryDirectory {
                    cfg.primaryDirectory = dir;
                }
                if let Some(addrs) = update.lanAddresses {
                    cfg.lanAddresses = addrs;
                }
                if let Some(cert) = update.lanCertificate {
                    cfg.lanCertificate = cert;
                }
                if let Some(name) = update.deviceName {
                    cfg.deviceName = name;
                }
                let sig = cfg.stateSignature();
                let frame = cfg.stateFrame(None);
                st.lastReportedSignature = sig;
                if st.running && st.connected {
                    st.activeOutbound.clone().map(|tx| (tx, frame))
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some((tx, frame)) = outboundToSend {
            let _ = tx.try_send(OutboundCommand::Text(frame.to_string()));
        }
        self.status().await
    }

    pub async fn status(&self) -> RelayAgentStatus {
        let st = self.state.lock().await;
        Self::statusFromState(&st)
    }

    pub async fn notifyAccountChange(&self) {
        let linkCancel = {
            let mut st = self.state.lock().await;
            st.authBlockedSnapshotKey.clear();
            if !st.running {
                return;
            }
            st.activeLinkCancel.clone()
        };
        if let Some(cancel) = linkCancel {
            cancel.cancel();
        }
        self.loopWake.notify_waiters();
    }

    /// 系统睡眠唤醒或网络接口变化时立即触发重连 / 快速探活。
    pub fn notifyResumeOrNetworkChange(&self, reason: &'static str) {
        let nowMs = (self.startedAt.elapsed().as_millis() as u64).saturating_add(1);
        let inBackoff = self.waitingBackoff.load(Ordering::Acquire);
        let debounceSlot = match reason {
            "powerResume" | "clockJump" => &self.lastPowerSignalMs,
            _ => &self.lastNetworkSignalMs,
        };
        let mut prev = debounceSlot.load(Ordering::Acquire);
        loop {
            if prev != 0 && !inBackoff && nowMs.saturating_sub(prev) < resumeDebounceMs {
                return;
            }
            match debounceSlot.compare_exchange_weak(
                prev,
                nowMs,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => prev = actual,
            }
        }

        self.fastReconnect.store(true, Ordering::Release);

        enum AttemptCancelAction {
            None,
            CancelNow(CancellationToken),
            CancelAfter {
                handle: tokio::runtime::Handle,
                delay: Duration,
                seq: u64,
                token: CancellationToken,
            },
        }

        let action = {
            let mut slot = self
                .attemptCancel
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            match slot.as_mut() {
                Some(active) => {
                    let elapsed = active.startedAt.elapsed();
                    if elapsed >= attemptCancelMinElapsed {
                        AttemptCancelAction::CancelNow(active.token.clone())
                    } else if !active.deferredScheduled
                        && let Some(handle) = active
                            .runtime
                            .clone()
                            .or_else(|| tokio::runtime::Handle::try_current().ok())
                    {
                        active.deferredScheduled = true;
                        AttemptCancelAction::CancelAfter {
                            handle,
                            delay: attemptCancelMinElapsed.saturating_sub(elapsed),
                            seq: active.seq,
                            token: active.token.clone(),
                        }
                    } else {
                        AttemptCancelAction::None
                    }
                }
                None => AttemptCancelAction::None,
            }
        };
        match action {
            AttemptCancelAction::None => {}
            AttemptCancelAction::CancelNow(token) => token.cancel(),
            AttemptCancelAction::CancelAfter {
                handle,
                delay,
                seq,
                token,
            } => {
                let attemptSeq = Arc::clone(&self.attemptSeq);
                handle.spawn(async move {
                    tokio::select! {
                        biased;
                        _ = token.cancelled() => {}
                        _ = sleep(delay) => {
                            if attemptSeq.load(Ordering::Acquire) == seq && !token.is_cancelled() {
                                token.cancel();
                            }
                        }
                    }
                });
            }
        }

        self.probePending.store(true, Ordering::Release);
        self.probeWake.notify_waiters();
        self.loopWake.notify_waiters();
    }

    fn triggerQuickProbe(
        &self,
        outboundTx: &mpsc::Sender<OutboundCommand>,
        pingAt: &mut Instant,
        probeDeadline: &mut Option<Instant>,
    ) -> bool {
        let now = Instant::now();
        if probeDeadline.is_none_or(|deadline| now >= deadline) {
            *pingAt = now;
            if outboundTx
                .try_send(OutboundCommand::Text(json!({ "t": "ping" }).to_string()))
                .is_err()
            {
                self.fastReconnect.store(true, Ordering::Release);
                return false;
            }
            *probeDeadline = Some(now + probeTimeoutDuration);
        }
        true
    }

    fn statusFromState(st: &SharedState) -> RelayAgentStatus {
        let (enabled, deviceId) = match &st.config {
            Some(cfg) => (st.running && cfg.effectiveEnabled(), cfg.deviceId.clone()),
            None => (false, String::new()),
        };
        RelayAgentStatus {
            running: st.running,
            enabled,
            connected: st.running && st.connected,
            error: if st.running {
                st.error.clone()
            } else {
                String::new()
            },
            latencyMs: if st.running && st.connected {
                st.latencyMs
            } else {
                None
            },
            origin: st.origin.clone(),
            deviceId,
        }
    }

    async fn waitLoop(
        &self,
        loopCancel: &CancellationToken,
        duration: Duration,
        isNetworkBackoff: bool,
    ) -> bool {
        struct BackoffGuard<'a> {
            flag: &'a AtomicBool,
            active: bool,
        }
        impl Drop for BackoffGuard<'_> {
            fn drop(&mut self) {
                if self.active {
                    self.flag.store(false, Ordering::Release);
                }
            }
        }

        let notified = self.loopWake.notified();
        tokio::pin!(notified);
        if notified.as_mut().enable() {
            return true;
        }

        let _backoffGuard = if isNetworkBackoff {
            self.waitingBackoff.store(true, Ordering::Release);
            BackoffGuard {
                flag: &self.waitingBackoff,
                active: true,
            }
        } else {
            BackoffGuard {
                flag: &self.waitingBackoff,
                active: false,
            }
        };
        if isNetworkBackoff && self.fastReconnect.load(Ordering::Acquire) {
            return true;
        }

        tokio::select! {
            biased;
            _ = loopCancel.cancelled() => false,
            _ = notified => true,
            _ = sleep(duration) => false,
        }
    }

    async fn connectLoop(self: &Arc<Self>, loopCancel: CancellationToken) {
        struct MonitorCleanup(Option<JoinHandle<()>>);
        impl Drop for MonitorCleanup {
            fn drop(&mut self) {
                if let Some(handle) = self.0.take() {
                    handle.abort();
                }
            }
        }

        let mut monitorCleanup = MonitorCleanup(Some(spawnResumeNetworkMonitor(
            Arc::clone(self),
            loopCancel.clone(),
        )));

        let mut delaySecs: u64 = 2;
        let mut replacedCount: u32 = 0;
        let mut consecutiveAuthRejectKey = String::new();
        let mut consecutiveAuthRejects: u32 = 0;

        while !loopCancel.is_cancelled() {
            let accountView = match self.authority.currentAccount().await {
                Ok(v) => v,
                Err(_) => {
                    {
                        let mut st = self.state.lock().await;
                        st.error = "未登录账号".to_owned();
                    }
                    consecutiveAuthRejectKey.clear();
                    consecutiveAuthRejects = 0;
                    self.waitLoop(&loopCancel, Duration::from_secs(10), false)
                        .await;
                    continue;
                }
            };

            let (Some(tenant), Some(user), Some(snapshot)) =
                (accountView.tenant, accountView.user, accountView.snapshot)
            else {
                {
                    let mut st = self.state.lock().await;
                    st.error = "未登录账号".to_owned();
                }
                consecutiveAuthRejectKey.clear();
                consecutiveAuthRejects = 0;
                self.waitLoop(&loopCancel, Duration::from_secs(10), false)
                    .await;
                continue;
            };
            if !accountView.signedIn {
                {
                    let mut st = self.state.lock().await;
                    st.error = "未登录账号".to_owned();
                }
                consecutiveAuthRejectKey.clear();
                consecutiveAuthRejects = 0;
                self.waitLoop(&loopCancel, Duration::from_secs(10), false)
                    .await;
                continue;
            }

            let currentKey = snapshotKey(&snapshot);
            if consecutiveAuthRejectKey != currentKey {
                consecutiveAuthRejectKey = currentKey.clone();
                consecutiveAuthRejects = 0;
            }

            let isBlocked = {
                let mut st = self.state.lock().await;
                if !st.authBlockedSnapshotKey.is_empty() {
                    if st.authBlockedSnapshotKey == currentKey {
                        true
                    } else {
                        st.authBlockedSnapshotKey.clear();
                        false
                    }
                } else {
                    false
                }
            };
            if isBlocked {
                self.waitLoop(&loopCancel, Duration::from_secs(60), false)
                    .await;
                continue;
            }

            let startedAt = Instant::now();
            let outcome = match self
                .connectOnce(&loopCancel, tenant, &user.id, &snapshot)
                .await
            {
                Ok(out) => out,
                Err(err) => {
                    let mut st = self.state.lock().await;
                    if err.status() == 401 || err.status() == 403 {
                        st.authBlockedSnapshotKey = currentKey.clone();
                    }
                    st.error = err.message().to_owned();
                    ConnectOutcome {
                        code: 0,
                        tokenSha256: String::new(),
                        snapshot: snapshot.clone(),
                    }
                }
            };

            if loopCancel.is_cancelled() {
                break;
            }

            if startedAt.elapsed() > Duration::from_secs(30) {
                delaySecs = 2;
                replacedCount = 0;
                consecutiveAuthRejects = 0;
            }

            let mut authRejected = {
                let st = self.state.lock().await;
                st.authBlockedSnapshotKey == currentKey
            };

            if outcome.code == 4401 && !authRejected {
                if let Ok(latest) = self.authority.currentAccount().await
                    && let Some(latestSnap) = latest.snapshot
                    && sameAccountSnapshot(&outcome.snapshot, &latestSnap)
                {
                    consecutiveAuthRejects += 1;
                    if !outcome.tokenSha256.is_empty() {
                        let _ = self
                            .authority
                            .invalidateAccessToken(
                                DesktopAudience::CodaWorkbench,
                                Some(&outcome.tokenSha256),
                            )
                            .await;
                    }
                    if consecutiveAuthRejects >= 2 {
                        let mut st = self.state.lock().await;
                        st.authBlockedSnapshotKey = currentKey.clone();
                        st.error = "接力服务拒绝了当前账号登录凭据，请重新登录后再试".to_owned();
                        authRejected = true;
                    } else {
                        match self
                            .authority
                            .internalAccessToken(DesktopAudience::CodaWorkbench, Some(tenant))
                            .await
                        {
                            Ok((_, _freshSnap, _)) => {
                                authRejected = false;
                            }
                            Err(err) => {
                                if err.status() == 401 || err.status() == 403 {
                                    let mut st = self.state.lock().await;
                                    st.authBlockedSnapshotKey = currentKey.clone();
                                    if st.error.is_empty() {
                                        st.error = "登录已失效，请重新登录".to_owned();
                                    }
                                    authRejected = true;
                                }
                            }
                        }
                    }
                }
                if authRejected {
                    let mut st = self.state.lock().await;
                    if st.error.is_empty() {
                        st.error = "登录已失效，请重新登录".to_owned();
                    }
                }
            }

            if outcome.code == 4000 {
                replacedCount += 1;
                let mut st = self.state.lock().await;
                st.error = "这台电脑的另一个 Coda Bot 已连接接力".to_owned();
            } else {
                replacedCount = 0;
            }

            let isFastReconnect = self.fastReconnect.swap(false, Ordering::AcqRel);
            if isFastReconnect && !authRejected && outcome.code != 4000 {
                delaySecs = 2;
                tokio::select! {
                    biased;
                    _ = loopCancel.cancelled() => break,
                    _ = sleep(fastReconnectCooldown) => {},
                }
                continue;
            }

            let waitSecs = if authRejected || (outcome.code == 4000 && replacedCount >= 2) {
                60
            } else if outcome.code == 4000 {
                3
            } else {
                delaySecs
            };
            let isNetworkBackoff = !authRejected && outcome.code != 4000;
            let wokeBySignal = self
                .waitLoop(&loopCancel, Duration::from_secs(waitSecs), isNetworkBackoff)
                .await;
            if wokeBySignal && self.fastReconnect.swap(false, Ordering::AcqRel) {
                delaySecs = 2;
            } else {
                delaySecs = (delaySecs * 2).min(15);
            }
        }

        if let Some(handle) = monitorCleanup.0.take() {
            let mut handle = handle;
            if timeout(Duration::from_secs(2), &mut handle).await.is_err() {
                handle.abort();
            }
        }
    }

    async fn connectOnce(
        self: &Arc<Self>,
        loopCancel: &CancellationToken,
        tenant: crate::oidc::Tenant,
        userId: &str,
        fallbackSnapshot: &DesktopAccountSnapshot,
    ) -> Result<ConnectOutcome, DesktopAccountError> {
        let attemptCancel = loopCancel.child_token();
        let attemptGuard =
            AttemptCancelGuard::enter(&self.attemptCancel, &self.attemptSeq, attemptCancel.clone());

        let (initialToken, snapshot, _) = tokio::select! {
            biased;
            _ = attemptCancel.cancelled() => {
                return Ok(ConnectOutcome {
                    code: 1000,
                    tokenSha256: String::new(),
                    snapshot: fallbackSnapshot.clone(),
                });
            }
            res = self
                .authority
                .internalAccessToken(DesktopAudience::CodaWorkbench, Some(tenant)) => res?,
        };
        let mut activeTokenSha256 = sha256Hex(initialToken.as_bytes());
        if attemptCancel.is_cancelled() || snapshot.userId != userId || snapshot.tenant != tenant {
            return Ok(ConnectOutcome {
                code: 1000,
                tokenSha256: activeTokenSha256,
                snapshot,
            });
        }
        tokio::select! {
            biased;
            _ = attemptCancel.cancelled() => {
                return Ok(ConnectOutcome {
                    code: 1000,
                    tokenSha256: activeTokenSha256,
                    snapshot,
                });
            }
            res = self.authority.assertAccountSnapshot(&snapshot) => res?,
        }

        let relayOrigin = tokio::select! {
            biased;
            _ = attemptCancel.cancelled() => {
                return Ok(ConnectOutcome {
                    code: 1000,
                    tokenSha256: activeTokenSha256,
                    snapshot,
                });
            }
            res = self.authority.relayOrigin() => res?,
        };
        if attemptCancel.is_cancelled() {
            return Ok(ConnectOutcome {
                code: 1000,
                tokenSha256: activeTokenSha256,
                snapshot,
            });
        }

        let httpUrl = Url::parse(&format!("{relayOrigin}/__relay/agent")).map_err(|_| {
            DesktopAccountError::unavailable("INVALID_RELAY_ORIGIN", "接力服务暂时不可用")
        })?;
        let dest = tokio::select! {
            biased;
            _ = attemptCancel.cancelled() => {
                return Ok(ConnectOutcome {
                    code: 1000,
                    tokenSha256: activeTokenSha256,
                    snapshot,
                });
            }
            res = connectOrigin(&httpUrl) => res?,
        };
        let mut wsUrl = httpUrl.clone();
        let wsScheme = if httpUrl.scheme() == "https" {
            "wss"
        } else if isNonProduction() && isLoopbackUrl(&httpUrl) && httpUrl.scheme() == "http" {
            "ws"
        } else {
            return Err(DesktopAccountError::unavailable(
                "FORBIDDEN_RELAY_SCHEME",
                "接力服务暂时不可用",
            ));
        };
        wsUrl.set_scheme(wsScheme).map_err(|_| {
            DesktopAccountError::unavailable("INVALID_RELAY_URL", "接力服务暂时不可用")
        })?;

        let mut wsReq = wsUrl.as_str().into_client_request().map_err(|_| {
            DesktopAccountError::unavailable("INVALID_RELAY_REQ", "接力服务暂时不可用")
        })?;
        let authVal = Zeroizing::new(format!("Bearer {}", initialToken.as_str()));
        let headerVal = HeaderValue::from_str(&authVal).map_err(|_| {
            DesktopAccountError::unavailable("INVALID_RELAY_AUTH", "接力服务暂时不可用")
        })?;
        wsReq.headers_mut().insert("authorization", headerVal);

        let tcp = tokio::select! {
            biased;
            _ = attemptCancel.cancelled() => {
                return Ok(ConnectOutcome {
                    code: 1000,
                    tokenSha256: activeTokenSha256,
                    snapshot,
                });
            }
            res = timeout(
                Duration::from_secs(15),
                TcpStream::connect(dest.addresses.as_slice()),
            ) => {
                res.map_err(|_| DesktopAccountError::unavailable("RELAY_CONNECT_TIMEOUT", "无法连接接力服务"))?
                    .map_err(|_| DesktopAccountError::unavailable("RELAY_CONNECT_FAILED", "无法连接接力服务"))?
            }
        };
        let _ = tcp.set_nodelay(true);

        let (wsStream, _) = tokio::select! {
            biased;
            _ = attemptCancel.cancelled() => {
                return Ok(ConnectOutcome {
                    code: 1000,
                    tokenSha256: activeTokenSha256,
                    snapshot,
                });
            }
            res = timeout(
                Duration::from_secs(15),
                client_async_tls_with_config(wsReq, tcp, None, None),
            ) => {
                res.map_err(|_| DesktopAccountError::unavailable("RELAY_WS_TIMEOUT", "无法连接接力服务"))?
                    .map_err(|_| DesktopAccountError::unavailable("RELAY_WS_FAILED", "无法连接接力服务"))?
            }
        };

        self.probePending.store(false, Ordering::Release);
        attemptGuard.clear();

        let linkCancel = loopCancel.child_token();
        let (outboundTx, mut outboundRx) = mpsc::channel::<OutboundCommand>(maxOutboundQueue);

        let registerFrame = {
            let mut st = self.state.lock().await;
            st.origin = relayOrigin.clone();
            st.connected = false;
            st.activeLinkCancel = Some(linkCancel.clone());
            st.activeOutbound = Some(outboundTx.clone());
            let Some(cfg) = st.config.as_ref() else {
                return Ok(ConnectOutcome {
                    code: 1000,
                    tokenSha256: activeTokenSha256,
                    snapshot,
                });
            };
            let sig = cfg.stateSignature();
            let frame = cfg.registerFrame();
            st.lastReportedSignature = sig;
            frame
        };

        let (mut wsWrite, mut wsRead) = wsStream.split();
        let writeCancel = linkCancel.clone();
        let writerTask = tokio::spawn(async move {
            while let Some(cmd) = outboundRx.recv().await {
                let res = match cmd {
                    OutboundCommand::Text(text) => wsWrite.send(Message::Text(text.into())).await,
                    OutboundCommand::Binary(bin) => wsWrite.send(Message::Binary(bin)).await,
                    OutboundCommand::Close(code) => {
                        let _ = wsWrite
                            .send(Message::Close(Some(CloseFrame {
                                code: CloseCode::from(code),
                                reason: "".into(),
                            })))
                            .await;
                        let _ = wsWrite.close().await;
                        break;
                    }
                };
                if res.is_err() {
                    writeCancel.cancel();
                    break;
                }
            }
        });

        let _ = outboundTx
            .send(OutboundCommand::Text(registerFrame.to_string()))
            .await;

        let jobs: Arc<Mutex<HashMap<String, LocalJobHandle>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let mut ready = false;
        let mut heardAt = Instant::now();
        let mut pingAt = Instant::now();
        let mut probeDeadline: Option<Instant> = None;
        let closeCode: u16;

        let mut pingTick = interval(pingIntervalDuration);
        pingTick.tick().await;
        let mut authTick = interval(controlAuthIntervalDuration);
        authTick.tick().await;
        let mut accountTick = interval(accountCheckIntervalDuration);
        accountTick.tick().await;

        let (authRetryTx, mut authRetryRx) = mpsc::channel::<()>(4);
        let mut authRetryFailures: u32 = 0;

        loop {
            if linkCancel.is_cancelled() {
                let _ = outboundTx.try_send(OutboundCommand::Close(1000));
                closeCode = 1000;
                break;
            }
            let probeNotified = self.probeWake.notified();
            tokio::pin!(probeNotified);
            let probeAlreadyNotified = probeNotified.as_mut().enable();
            if self.probePending.swap(false, Ordering::AcqRel) || probeAlreadyNotified {
                if !self.triggerQuickProbe(&outboundTx, &mut pingAt, &mut probeDeadline) {
                    closeCode = 4008;
                    break;
                }
                continue;
            }

            tokio::select! {
                biased;
                _ = linkCancel.cancelled() => {
                    let _ = outboundTx.try_send(OutboundCommand::Close(1000));
                    closeCode = 1000;
                    break;
                }
                _ = &mut probeNotified => {
                    self.probePending.store(false, Ordering::Release);
                    if !self.triggerQuickProbe(&outboundTx, &mut pingAt, &mut probeDeadline) {
                        closeCode = 4008;
                        break;
                    }
                }
                _ = async {
                    if let Some(deadline) = probeDeadline {
                        sleep_until(TokioInstant::from_std(deadline)).await;
                    }
                }, if probeDeadline.is_some() => {
                    let _ = outboundTx.try_send(OutboundCommand::Close(4008));
                    self.fastReconnect.store(true, Ordering::Release);
                    closeCode = 4008;
                    break;
                }
                _ = pingTick.tick() => {
                    let elapsed = heardAt.elapsed();
                    if (!ready && elapsed > readyTimeoutDuration) || elapsed > pongTimeoutDuration {
                        let _ = outboundTx.try_send(OutboundCommand::Close(4008));
                        closeCode = 4008;
                        break;
                    }
                    pingAt = Instant::now();
                    let _ = outboundTx.try_send(OutboundCommand::Text(json!({ "t": "ping" }).to_string()));
                    if ready {
                        let pendingState = {
                            let mut st = self.state.lock().await;
                            if let Some(cfg) = st.config.as_ref() {
                                let sig = cfg.stateSignature();
                                if sig != st.lastReportedSignature {
                                    let frame = cfg.stateFrame(None);
                                    st.lastReportedSignature = sig;
                                    Some(frame)
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        };
                        if let Some(frame) = pendingState {
                            let _ = outboundTx.try_send(OutboundCommand::Text(frame.to_string()));
                        }
                    }
                }
                _ = authTick.tick() => {
                    if let Some(code) = self.refreshControlAuth(
                        &snapshot,
                        tenant,
                        &outboundTx,
                        &mut activeTokenSha256,
                        &mut authRetryFailures,
                        &authRetryTx,
                        &linkCancel,
                    ).await {
                        let _ = outboundTx.try_send(OutboundCommand::Close(code));
                        closeCode = code;
                        break;
                    }
                }
                Some(()) = authRetryRx.recv() => {
                    if let Some(code) = self.refreshControlAuth(
                        &snapshot,
                        tenant,
                        &outboundTx,
                        &mut activeTokenSha256,
                        &mut authRetryFailures,
                        &authRetryTx,
                        &linkCancel,
                    ).await {
                        let _ = outboundTx.try_send(OutboundCommand::Close(code));
                        closeCode = code;
                        break;
                    }
                }
                _ = accountTick.tick() => {
                    if self.authority.assertAccountSnapshot(&snapshot).await.is_err() {
                        let _ = outboundTx.try_send(OutboundCommand::Close(1000));
                        closeCode = 1000;
                        break;
                    }
                }
                nextMsg = wsRead.next() => {
                    match nextMsg {
                        Some(Ok(Message::Binary(bin))) => {
                            heardAt = Instant::now();
                            probeDeadline = None;
                            if bin.len() >= 2 && bin[0] == bodyFrame {
                                let idLen = bin[1] as usize;
                                if bin.len() >= 2 + idLen
                                    && let Ok(id) = std::str::from_utf8(&bin[2..2 + idLen])
                                {
                                    let payload = bin.slice(2 + idLen..);
                                    let bodyTx = {
                                        let map = jobs.lock().await;
                                        map.get(id).and_then(|j| j.bodyTx.clone())
                                    };
                                    if let Some(tx) = bodyTx {
                                        let _ = tx.send(payload).await;
                                    }
                                }
                            }
                        }
                        Some(Ok(Message::Text(text))) => {
                            heardAt = Instant::now();
                            probeDeadline = None;
                            let Ok(frame) = serde_json::from_str::<Value>(text.as_str()) else {
                                continue;
                            };
                            let Some(kind) = frame.get("t").and_then(Value::as_str) else {
                                continue;
                            };
                            match kind {
                                "pong" => {
                                    let latency = pingAt.elapsed().as_millis() as u64;
                                    let mut st = self.state.lock().await;
                                    st.latencyMs = Some(latency);
                                }
                                "registered" => {
                                    ready = true;
                                    {
                                        let mut st = self.state.lock().await;
                                        st.connected = true;
                                        st.error.clear();
                                    }
                                    pingAt = Instant::now();
                                    let _ = outboundTx.try_send(OutboundCommand::Text(json!({ "t": "ping" }).to_string()));
                                }
                                "error" => {
                                    let msg = frame
                                        .get("message")
                                        .and_then(Value::as_str)
                                        .map(|s| s.chars().take(200).collect::<String>())
                                        .unwrap_or_else(|| "接力服务拒绝了连接".to_owned());
                                    let mut st = self.state.lock().await;
                                    st.error = msg;
                                }
                                "config" => {
                                    if let (Some(enabled), Some(id)) = (
                                        frame.get("enabled").and_then(Value::as_bool),
                                        frame.get("id").and_then(Value::as_str),
                                    ) {
                                        let (effectiveEnabled, stateFrame, notifyTarget) = {
                                            let mut st = self.state.lock().await;
                                            let out = if let Some(cfg) = st.config.as_mut() {
                                                cfg.enabled = enabled || cfg.primary;
                                                let eff = cfg.effectiveEnabled();
                                                let sf = cfg.stateFrame(Some(id));
                                                let sig = cfg.stateSignature();
                                                Some((eff, sf, sig, cfg.handler.clone()))
                                            } else {
                                                None
                                            };
                                            if let Some((eff, sf, sig, target)) = out {
                                                st.lastReportedSignature = sig;
                                                (eff, Some(sf), Some(target))
                                            } else {
                                                (false, None, None)
                                            }
                                        };
                                        if let Some(handler) = notifyTarget {
                                            let _ = timeout(
                                                eventNotifyTimeout,
                                                handler.onEvent(RelayEvent::Config { enabled: effectiveEnabled }),
                                            ).await;
                                        }
                                        if let Some(sf) = stateFrame {
                                            let _ = outboundTx.try_send(OutboundCommand::Text(sf.to_string()));
                                        }
                                    }
                                }
                                "primaryReplaced" => {
                                    let (stateFrame, notifyTarget) = {
                                        let mut st = self.state.lock().await;
                                        let out = if let Some(cfg) = st.config.as_mut() {
                                            cfg.primary = false;
                                            let sf = cfg.stateFrame(None);
                                            let sig = cfg.stateSignature();
                                            Some((sf, sig, cfg.handler.clone()))
                                        } else {
                                            None
                                        };
                                        if let Some((sf, sig, target)) = out {
                                            st.lastReportedSignature = sig;
                                            (Some(sf), Some(target))
                                        } else {
                                            (None, None)
                                        }
                                    };
                                    if let Some(handler) = notifyTarget {
                                        let _ = timeout(
                                            eventNotifyTimeout,
                                            handler.onEvent(RelayEvent::PrimaryReplaced),
                                        ).await;
                                    }
                                    if let Some(sf) = stateFrame {
                                        let _ = outboundTx.try_send(OutboundCommand::Text(sf.to_string()));
                                    }
                                }
                                "hreq" => {
                                    let (Some(id), Some(method), Some(url)) = (
                                        frame.get("id").and_then(Value::as_str),
                                        frame.get("method").and_then(Value::as_str),
                                        frame.get("url").and_then(Value::as_str),
                                    ) else {
                                        continue;
                                    };
                                    let cfgSnapshot = {
                                        let st = self.state.lock().await;
                                        st.config.clone()
                                    };
                                    let Some(cfg) = cfgSnapshot else {
                                        continue;
                                    };
                                    if isBlockedRelayEventPath(url, defaultRelayEventPath) {
                                        sendErrorResponse(&outboundTx, id, 403, "Forbidden").await;
                                        continue;
                                    }
                                    if !isValidForwardPath(url) {
                                        continue;
                                    }
                                    let hasBody = frame.get("body").and_then(Value::as_bool).unwrap_or(false);
                                    let mut reqHeaders = Vec::new();
                                    if let Some(obj) = frame.get("headers").and_then(Value::as_object) {
                                        for (k, v) in obj {
                                            if let Some(s) = v.as_str() {
                                                reqHeaders.push((k.clone(), s.to_owned()));
                                            }
                                        }
                                    }
                                    spawnLocalRequest(
                                        cfg,
                                        relayOrigin.clone(),
                                        id.to_owned(),
                                        method.to_owned(),
                                        url.to_owned(),
                                        reqHeaders,
                                        hasBody,
                                        outboundTx.clone(),
                                        Arc::clone(&jobs),
                                        linkCancel.child_token(),
                                    ).await;
                                }
                                "hreqend" => {
                                    if let Some(id) = frame.get("id").and_then(Value::as_str) {
                                        let mut map = jobs.lock().await;
                                        if let Some(job) = map.get_mut(id) {
                                            job.bodyTx.take();
                                        }
                                    }
                                }
                                "hcancel" => {
                                    if let Some(id) = frame.get("id").and_then(Value::as_str) {
                                        let mut map = jobs.lock().await;
                                        if let Some(job) = map.remove(id) {
                                            job.cancel.cancel();
                                            job.ackWake.notify_waiters();
                                        }
                                    }
                                }
                                "hack" => {
                                    if let (Some(id), Some(n)) = (
                                        frame.get("id").and_then(Value::as_str),
                                        frame.get("n").and_then(Value::as_u64),
                                    ) {
                                        let map = jobs.lock().await;
                                        if let Some(job) = map.get(id) {
                                            let _ = job.unacked.try_update(
                                                Ordering::SeqCst,
                                                Ordering::SeqCst,
                                                |cur| Some(cur.saturating_sub(n)),
                                            );
                                            job.ackWake.notify_waiters();
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) | Some(Ok(Message::Frame(_))) => {
                            heardAt = Instant::now();
                            probeDeadline = None;
                        }
                        Some(Ok(Message::Close(frame))) => {
                            closeCode = frame.map(|f| u16::from(f.code)).unwrap_or(1000);
                            break;
                        }
                        Some(Err(_)) | None => {
                            closeCode = 1006;
                            break;
                        }
                    }
                }
            }
        }

        // Cleanup connection & abort all in-flight local requests.
        linkCancel.cancel();
        {
            let mut map = jobs.lock().await;
            for (_, job) in map.drain() {
                job.cancel.cancel();
                job.ackWake.notify_waiters();
            }
        }
        drop(outboundTx);
        let _ = timeout(Duration::from_secs(2), writerTask).await;

        {
            let mut st = self.state.lock().await;
            st.connected = false;
            st.latencyMs = None;
            st.activeLinkCancel = None;
            st.activeOutbound = None;
            if closeCode == 4008 {
                st.error = "接力注册或心跳超时，正在重新连接".to_owned();
            } else if closeCode != 1000 && st.error.is_empty() {
                st.error = format!("接力连接已断开（{closeCode}），正在重新连接");
            }
        }

        Ok(ConnectOutcome {
            code: closeCode,
            tokenSha256: activeTokenSha256,
            snapshot,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn refreshControlAuth(
        &self,
        snapshot: &DesktopAccountSnapshot,
        tenant: crate::oidc::Tenant,
        outboundTx: &mpsc::Sender<OutboundCommand>,
        activeTokenSha256: &mut String,
        retryFailures: &mut u32,
        authRetryTx: &mpsc::Sender<()>,
        linkCancel: &CancellationToken,
    ) -> Option<u16> {
        match self
            .authority
            .internalAccessToken(DesktopAudience::CodaWorkbench, Some(tenant))
            .await
        {
            Ok((freshToken, freshSnap, _)) => {
                if !sameAccountSnapshot(snapshot, &freshSnap) {
                    return Some(1000);
                }
                *retryFailures = 0;
                *activeTokenSha256 = sha256Hex(freshToken.as_bytes());
                let authMsg = Zeroizing::new(
                    json!({ "t": "auth", "token": freshToken.as_str() }).to_string(),
                );
                let _ = outboundTx.try_send(OutboundCommand::Text(authMsg.to_string()));
                None
            }
            Err(err) => {
                let status = err.status();
                if status == 401 || status == 403 || status == 409 {
                    if status == 401 || status == 403 {
                        let mut st = self.state.lock().await;
                        st.authBlockedSnapshotKey = snapshotKey(snapshot);
                        st.error = err.message().to_owned();
                    }
                    return Some(4401);
                }
                let shift = (*retryFailures).min(4);
                let delaySecs = (controlAuthRetryBaseSecs.saturating_mul(1u64 << shift))
                    .min(controlAuthRetryMaxSecs);
                *retryFailures = (*retryFailures + 1).min(4);
                let retryTx = authRetryTx.clone();
                let cancel = linkCancel.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => {},
                        _ = sleep(Duration::from_secs(delaySecs)) => {
                            let _ = retryTx.try_send(());
                        }
                    }
                });
                None
            }
        }
    }
}

impl Drop for RelayAgent {
    fn drop(&mut self) {
        self.attemptSeq.fetch_add(1, Ordering::AcqRel);
        if let Some(slot) = self
            .attemptCancel
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .take()
        {
            slot.token.cancel();
        }
        if let Ok(mut st) = self.state.try_lock() {
            if let Some(cancel) = st.activeLinkCancel.take() {
                cancel.cancel();
            }
            if let Some(cancel) = st.loopCancel.take() {
                cancel.cancel();
            }
            if let Some(task) = st.loopTask.take() {
                task.abort();
            }
        }
    }
}

struct AttemptCancelGuard<'a> {
    slot: &'a StdMutex<Option<AttemptSlot>>,
    attemptSeq: &'a AtomicU64,
    active: bool,
}

impl<'a> AttemptCancelGuard<'a> {
    fn enter(
        slot: &'a StdMutex<Option<AttemptSlot>>,
        attemptSeq: &'a AtomicU64,
        token: CancellationToken,
    ) -> Self {
        let seq = attemptSeq.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let mut guard = slot.lock().unwrap_or_else(|err| err.into_inner());
        *guard = Some(AttemptSlot {
            seq,
            token,
            startedAt: Instant::now(),
            runtime: tokio::runtime::Handle::try_current().ok(),
            deferredScheduled: false,
        });
        Self {
            slot,
            attemptSeq,
            active: true,
        }
    }

    fn clear(mut self) {
        self.clearInner();
    }

    fn clearInner(&mut self) {
        if self.active {
            self.active = false;
            self.attemptSeq.fetch_add(1, Ordering::AcqRel);
            let mut guard = self.slot.lock().unwrap_or_else(|err| err.into_inner());
            *guard = None;
        }
    }
}

impl Drop for AttemptCancelGuard<'_> {
    fn drop(&mut self) {
        self.clearInner();
    }
}

fn spawnResumeNetworkMonitor(agent: Arc<RelayAgent>, cancel: CancellationToken) -> JoinHandle<()> {
    tokio::spawn(async move {
        #[cfg(windows)]
        let winGuard = WindowsResumeNetworkGuard::register(&agent);

        let mut lastWall = SystemTime::now();
        let mut lastMono = Instant::now();

        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let mut lastNetSnapshot = snapshotNetworkInterfaces();

        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                _ = sleep(monitorTickDuration) => {}
            }

            let wallNow = SystemTime::now();
            let monoNow = Instant::now();
            let monoDelta = monoNow.saturating_duration_since(lastMono);
            if let Ok(wallDelta) = wallNow.duration_since(lastWall)
                && (wallDelta.saturating_sub(monoDelta) >= clockJumpDriftThreshold
                    || wallDelta >= clockJumpWallThreshold)
            {
                agent.notifyResumeOrNetworkChange("clockJump");
            }
            lastWall = wallNow;
            lastMono = monoNow;

            #[cfg(any(target_os = "macos", target_os = "linux"))]
            if let Some(currentSnapshot) = snapshotNetworkInterfaces() {
                let changed = lastNetSnapshot
                    .as_ref()
                    .is_some_and(|prev| *prev != currentSnapshot);
                lastNetSnapshot = Some(currentSnapshot);
                if changed {
                    agent.notifyResumeOrNetworkChange("networkChange");
                }
            }
        }

        #[cfg(windows)]
        {
            let _ = tokio::task::spawn_blocking(move || drop(winGuard)).await;
        }
    })
}

#[cfg(windows)]
mod windowsMonitor {
    use super::RelayAgent;
    use std::{
        ffi::c_void,
        ptr,
        sync::{Arc, Weak},
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_SUCCESS, HANDLE, NO_ERROR},
        NetworkManagement::IpHelper::{
            CancelMibChangeNotify2, MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE,
            NotifyIpInterfaceChange,
        },
        Networking::WinSock::AF_UNSPEC,
        System::Power::{
            DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, HPOWERNOTIFY,
            PowerRegisterSuspendResumeNotification, PowerUnregisterSuspendResumeNotification,
        },
        UI::WindowsAndMessaging::{
            DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMECRITICAL,
            PBT_APMRESUMESTANDBY, PBT_APMRESUMESUSPEND,
        },
    };

    pub(super) struct WindowsResumeNetworkGuard {
        powerHandle: Option<HPOWERNOTIFY>,
        powerCtx: *mut Weak<RelayAgent>,
        netHandle: Option<HANDLE>,
        netCtx: *mut Weak<RelayAgent>,
    }

    // SAFETY: 句柄与堆分配的 Weak<RelayAgent> 上下文指针归本守卫独占管理，
    // 系统回调仅以只读借用访问 Weak<RelayAgent>（RelayAgent: Send + Sync），
    // 在任意非回调线程上按“先注销再释放”顺序清理是安全的。
    unsafe impl Send for WindowsResumeNetworkGuard {}

    impl WindowsResumeNetworkGuard {
        pub(super) fn register(agent: &Arc<RelayAgent>) -> Self {
            let (powerHandle, powerCtx) = registerPowerResume(agent);
            let (netHandle, netCtx) = registerNetworkChange(agent);
            Self {
                powerHandle,
                powerCtx,
                netHandle,
                netCtx,
            }
        }
    }

    impl Drop for WindowsResumeNetworkGuard {
        fn drop(&mut self) {
            // 红线：先调用系统注销 API（同步等待所有在途回调返回），再回收堆上下文指针。
            if let Some(handle) = self.powerHandle.take() {
                unsafe {
                    let _ = PowerUnregisterSuspendResumeNotification(handle);
                }
            }
            if !self.powerCtx.is_null() {
                let ctx = self.powerCtx;
                self.powerCtx = ptr::null_mut();
                unsafe {
                    drop(Box::from_raw(ctx));
                }
            }

            if let Some(handle) = self.netHandle.take() {
                unsafe {
                    let _ = CancelMibChangeNotify2(handle);
                }
            }
            if !self.netCtx.is_null() {
                let ctx = self.netCtx;
                self.netCtx = ptr::null_mut();
                unsafe {
                    drop(Box::from_raw(ctx));
                }
            }
        }
    }

    fn registerPowerResume(
        agent: &Arc<RelayAgent>,
    ) -> (Option<HPOWERNOTIFY>, *mut Weak<RelayAgent>) {
        let ctxRaw = Box::into_raw(Box::new(Arc::downgrade(agent)));
        let params = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(onPowerSuspendResume),
            Context: ctxRaw.cast::<c_void>(),
        };
        let mut rawHandle: *mut c_void = ptr::null_mut();
        // SAFETY: params 在本次调用期间有效；ctxRaw 存活至 PowerUnregisterSuspendResumeNotification 返回之后。
        let status = unsafe {
            PowerRegisterSuspendResumeNotification(
                DEVICE_NOTIFY_CALLBACK,
                &params as *const DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS as HANDLE,
                &mut rawHandle,
            )
        };
        if status == ERROR_SUCCESS && !rawHandle.is_null() {
            (Some(rawHandle as HPOWERNOTIFY), ctxRaw)
        } else {
            unsafe {
                drop(Box::from_raw(ctxRaw));
            }
            (None, ptr::null_mut())
        }
    }

    fn registerNetworkChange(agent: &Arc<RelayAgent>) -> (Option<HANDLE>, *mut Weak<RelayAgent>) {
        let ctxRaw = Box::into_raw(Box::new(Arc::downgrade(agent)));
        let mut rawHandle: HANDLE = 0;
        // SAFETY: ctxRaw 存活至 CancelMibChangeNotify2 返回之后；initialnotification = 0 不回放初始网卡列表。
        let status = unsafe {
            NotifyIpInterfaceChange(
                AF_UNSPEC,
                Some(onIpInterfaceChange),
                ctxRaw.cast_const().cast::<c_void>(),
                0,
                &mut rawHandle,
            )
        };
        if status == NO_ERROR && rawHandle != 0 {
            (Some(rawHandle), ctxRaw)
        } else {
            unsafe {
                drop(Box::from_raw(ctxRaw));
            }
            (None, ptr::null_mut())
        }
    }

    unsafe extern "system" fn onPowerSuspendResume(
        context: *const c_void,
        eventType: u32,
        _setting: *const c_void,
    ) -> u32 {
        if matches!(
            eventType,
            PBT_APMRESUMEAUTOMATIC
                | PBT_APMRESUMESUSPEND
                | PBT_APMRESUMECRITICAL
                | PBT_APMRESUMESTANDBY
        ) && !context.is_null()
        {
            let _ = std::panic::catch_unwind(|| {
                // SAFETY: context 指向由 registerPowerResume 堆分配的 Weak<RelayAgent>，
                // 仅只读借用且绝不释放；PowerUnregisterSuspendResumeNotification 保证注销期间等待回调结束。
                let weak = unsafe { &*context.cast::<Weak<RelayAgent>>() };
                if let Some(agent) = weak.upgrade() {
                    agent.notifyResumeOrNetworkChange("powerResume");
                }
            });
        }
        ERROR_SUCCESS
    }

    unsafe extern "system" fn onIpInterfaceChange(
        callerContext: *const c_void,
        _row: *const MIB_IPINTERFACE_ROW,
        _notificationType: MIB_NOTIFICATION_TYPE,
    ) {
        if !callerContext.is_null() {
            let _ = std::panic::catch_unwind(|| {
                // SAFETY: callerContext 指向由 registerNetworkChange 堆分配的 Weak<RelayAgent>，
                // 仅只读借用且绝不释放；CancelMibChangeNotify2 保证注销期间等待回调结束。
                let weak = unsafe { &*callerContext.cast::<Weak<RelayAgent>>() };
                if let Some(agent) = weak.upgrade() {
                    agent.notifyResumeOrNetworkChange("networkChange");
                }
            });
        }
    }
}

#[cfg(windows)]
use windowsMonitor::WindowsResumeNetworkGuard;

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn snapshotNetworkInterfaces() -> Option<Vec<(String, std::net::IpAddr)>> {
    use std::{
        ffi::CStr,
        net::{IpAddr, Ipv4Addr, Ipv6Addr},
    };

    struct IfAddrsGuard(*mut libc::ifaddrs);
    impl Drop for IfAddrsGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    libc::freeifaddrs(self.0);
                }
            }
        }
    }

    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs 返回 0 时 head 由 IfAddrsGuard 在退出前保证调用 freeifaddrs 释放。
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return None;
    }
    let _guard = IfAddrsGuard(head);

    let mut addrs: Vec<(String, IpAddr)> = Vec::new();
    let mut cur = head;
    let upMask = libc::IFF_UP as libc::c_uint;
    let loopbackMask = libc::IFF_LOOPBACK as libc::c_uint;

    while !cur.is_null() {
        // SAFETY: cur 是 getifaddrs 链表中的有效节点。
        let ifa = unsafe { &*cur };
        cur = ifa.ifa_next;

        if (ifa.ifa_flags & upMask) == 0 || (ifa.ifa_flags & loopbackMask) != 0 {
            continue;
        }
        if ifa.ifa_addr.is_null() {
            continue;
        }

        // SAFETY: ifa_addr 非空，读取 sa_family 判断类型后按对应结构体 unaligned 读取。
        let family = i32::from(unsafe { (*ifa.ifa_addr).sa_family });
        let parsedIp = if family == libc::AF_INET {
            let sin = unsafe { std::ptr::read_unaligned(ifa.ifa_addr.cast::<libc::sockaddr_in>()) };
            let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
            (!ip.is_link_local() && !ip.is_loopback() && !ip.is_unspecified())
                .then_some(IpAddr::V4(ip))
        } else if family == libc::AF_INET6 {
            let sin6 =
                unsafe { std::ptr::read_unaligned(ifa.ifa_addr.cast::<libc::sockaddr_in6>()) };
            let octets = sin6.sin6_addr.s6_addr;
            let ip = Ipv6Addr::from(octets);
            let isLinkLocal = octets[0] == 0xfe && (octets[1] & 0xc0) == 0x80;
            (!isLinkLocal && !ip.is_loopback() && !ip.is_unspecified()).then_some(IpAddr::V6(ip))
        } else {
            None
        };
        if let Some(ip) = parsedIp {
            let ifaceName = if ifa.ifa_name.is_null() {
                String::new()
            } else {
                // SAFETY: ifa_name 是内核填充的以 NUL 结尾的接口名字符串，在 IfAddrsGuard 作用域内有效。
                unsafe { CStr::from_ptr(ifa.ifa_name) }
                    .to_string_lossy()
                    .into_owned()
            };
            addrs.push((ifaceName, ip));
        }
    }

    addrs.sort_unstable();
    addrs.dedup();
    Some(addrs)
}

fn snapshotKey(snapshot: &DesktopAccountSnapshot) -> String {
    format!(
        "{}\n{}\n{}\n{}\n{}",
        snapshot.issuer,
        snapshot.userId,
        snapshot.tenant.asStr(),
        snapshot.sid,
        snapshot.epoch
    )
}

fn percentDecodeOnce(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn normalizeForEventCheck(raw: &str) -> Option<String> {
    let stripped = raw.split(['?', '#']).next().unwrap_or(raw);
    let mut current = stripped.to_owned();
    for _ in 0..8 {
        let decoded = percentDecodeOnce(&current)?;
        if decoded == current {
            break;
        }
        current = decoded;
    }
    let normalizedSlashes = current.replace('\\', "/");
    let mut segments: Vec<&str> = Vec::new();
    for seg in normalizedSlashes.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            segments.pop();
        } else {
            segments.push(seg);
        }
    }
    Some(format!("/{}", segments.join("/")).to_ascii_lowercase())
}

fn matchesEventPath(normalizedPath: &str, eventPath: &str) -> bool {
    let Some(normTarget) = normalizeForEventCheck(eventPath) else {
        return false;
    };
    let target = normTarget.trim_end_matches('/');
    if target.is_empty() {
        return false;
    }
    normalizedPath == target
        || normalizedPath.strip_prefix(target).is_some_and(|rest| {
            rest.starts_with('/') || rest.starts_with('?') || rest.starts_with('#')
        })
}

fn isBlockedRelayEventPath(urlPath: &str, cfgEventPath: &str) -> bool {
    let Some(normalized) = normalizeForEventCheck(urlPath) else {
        return true;
    };
    matchesEventPath(&normalized, cfgEventPath)
        || matchesEventPath(&normalized, defaultRelayEventPath)
}

fn isValidForwardPath(url: &str) -> bool {
    if !url.starts_with('/') || url.starts_with("//") || url.len() > 16384 {
        return false;
    }
    if url.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return false;
    }
    let pathOnly = url.split('?').next().unwrap_or(url);
    !pathOnly.contains("://")
}

enum LocalReqBody {
    Empty,
    Stream {
        rx: mpsc::Receiver<Bytes>,
        requestId: String,
        outboundTx: mpsc::Sender<OutboundCommand>,
    },
}

impl hyper::body::Body for LocalReqBody {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        match self.get_mut() {
            Self::Empty => Poll::Ready(None),
            Self::Stream {
                rx,
                requestId,
                outboundTx,
            } => match rx.poll_recv(cx) {
                Poll::Ready(Some(chunk)) => {
                    let len = chunk.len();
                    let _ = outboundTx.try_send(OutboundCommand::Text(
                        json!({ "t": "hack", "id": requestId, "n": len }).to_string(),
                    ));
                    Poll::Ready(Some(Ok(Frame::data(chunk))))
                }
                Poll::Ready(None) => Poll::Ready(None),
                Poll::Pending => Poll::Pending,
            },
        }
    }
}

fn encodeChunkFrame(id: &str, payload: &[u8]) -> Bytes {
    let idBytes = id.as_bytes();
    let mut out = Vec::with_capacity(2 + idBytes.len() + payload.len());
    out.push(chunkFrame);
    out.push(idBytes.len() as u8);
    out.extend_from_slice(idBytes);
    out.extend_from_slice(payload);
    Bytes::from(out)
}

async fn sendErrorResponse(
    outboundTx: &mpsc::Sender<OutboundCommand>,
    id: &str,
    status: u16,
    message: &str,
) {
    let _ = outboundTx
        .send(OutboundCommand::Text(
            json!({
                "t": "hres",
                "id": id,
                "status": status,
                "headers": {
                    "content-type": "application/json; charset=utf-8",
                    "cache-control": "no-store",
                }
            })
            .to_string(),
        ))
        .await;
    let body = json!({ "code": status, "data": null, "message": message }).to_string();
    let _ = outboundTx
        .send(OutboundCommand::Binary(encodeChunkFrame(
            id,
            body.as_bytes(),
        )))
        .await;
    let _ = outboundTx
        .send(OutboundCommand::Text(
            json!({ "t": "hend", "id": id }).to_string(),
        ))
        .await;
}

#[allow(clippy::too_many_arguments)]
async fn spawnLocalRequest(
    cfg: RuntimeConfig,
    relayOrigin: String,
    id: String,
    methodStr: String,
    urlPath: String,
    incomingHeaders: Vec<(String, String)>,
    hasBody: bool,
    outboundTx: mpsc::Sender<OutboundCommand>,
    jobs: Arc<Mutex<HashMap<String, LocalJobHandle>>>,
    cancel: CancellationToken,
) {
    if id.len() > 255 {
        return;
    }
    let (bodyTx, bodyRx) = if hasBody {
        let (tx, rx) = mpsc::channel::<Bytes>(32);
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };
    let unacked = Arc::new(AtomicU64::new(0));
    let ackWake = Arc::new(Notify::new());
    {
        let mut map = jobs.lock().await;
        map.insert(
            id.clone(),
            LocalJobHandle {
                cancel: cancel.clone(),
                bodyTx,
                unacked: Arc::clone(&unacked),
                ackWake: Arc::clone(&ackWake),
            },
        );
    }

    tokio::spawn(async move {
        let result = runLocalRequest(
            &cfg,
            &relayOrigin,
            &id,
            &methodStr,
            &urlPath,
            incomingHeaders,
            bodyRx,
            &outboundTx,
            &unacked,
            &ackWake,
            &cancel,
        )
        .await;

        if let Err(headSent) = result
            && !cancel.is_cancelled()
        {
            if headSent {
                let _ = outboundTx
                    .send(OutboundCommand::Text(
                        json!({
                            "t": "herr",
                            "id": id,
                            "message": "电脑处理请求失败，请重试",
                        })
                        .to_string(),
                    ))
                    .await;
            } else {
                sendErrorResponse(&outboundTx, &id, 502, "电脑处理请求失败，请重试").await;
            }
        }

        let mut map = jobs.lock().await;
        map.remove(&id);
    });
}

#[allow(clippy::too_many_arguments)]
async fn runLocalRequest(
    cfg: &RuntimeConfig,
    relayOrigin: &str,
    id: &str,
    methodStr: &str,
    urlPath: &str,
    incomingHeaders: Vec<(String, String)>,
    bodyRx: Option<mpsc::Receiver<Bytes>>,
    outboundTx: &mpsc::Sender<OutboundCommand>,
    unacked: &Arc<AtomicU64>,
    ackWake: &Arc<Notify>,
    cancel: &CancellationToken,
) -> Result<(), bool> {
    if isBlockedRelayEventPath(urlPath, defaultRelayEventPath) {
        sendErrorResponse(outboundTx, id, 403, "Forbidden").await;
        return Ok(());
    }
    if !cfg.effectiveEnabled() {
        sendErrorResponse(outboundTx, id, 503, "这台电脑已关闭接力").await;
        return Ok(());
    }

    let method = Method::from_bytes(methodStr.as_bytes()).map_err(|_| false)?;
    let body = match bodyRx {
        Some(rx) => LocalReqBody::Stream {
            rx,
            requestId: id.to_owned(),
            outboundTx: outboundTx.clone(),
        },
        None => LocalReqBody::Empty,
    };

    let handler = &cfg.handler;
    let (status, respHeaders, mut respBody) = {
        let mut headers = HeaderMap::new();
        for (rawName, rawVal) in incomingHeaders {
            let lower = rawName.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "host"
                    | "accept-encoding"
                    | "x-coda-relay-secret"
                    | "x-coda-relay-event"
                    | "x-coda-relay-control"
                    | "x-coda-internal-auth"
                    | "x-coda-vault-proxy-token"
                    | "x-coda-native-source"
                    | "x-coda-native-scope"
                    | "x-coda-trusted-source"
                    | "x-coda-trusted-scope"
                    | "x-coda-lan-proxy-secret"
                    | "x-coda-lan-conn-id"
                    | "x-coda-lan-tag-device"
            ) {
                continue;
            }
            if lower == "origin" || lower == "referer" {
                if !relayOrigin.is_empty()
                    && (rawVal == relayOrigin
                        || rawVal
                            .strip_prefix(relayOrigin)
                            .is_some_and(|rest| rest.starts_with('/')))
                    && let (Ok(hn), Ok(hv)) = (
                        HeaderName::from_bytes(lower.as_bytes()),
                        HeaderValue::from_str(&rawVal),
                    )
                {
                    headers.insert(hn, hv);
                }
                continue;
            }
            if let (Ok(hn), Ok(hv)) = (
                HeaderName::from_bytes(lower.as_bytes()),
                HeaderValue::from_str(&rawVal),
            ) {
                headers.append(hn, hv);
            }
        }
        headers.insert(
            HeaderName::from_static("accept-encoding"),
            HeaderValue::from_static("identity"),
        );
        let mut reqBuilder = Request::builder().method(method.clone()).uri(urlPath);
        if let Some(map) = reqBuilder.headers_mut() {
            *map = headers;
        }
        let req = reqBuilder.body(AxumBody::new(body)).map_err(|_| false)?;
        let response = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok(()),
            resp = handler.handle(req, relayOrigin.to_owned()) => resp,
        };
        let (parts, respBody) = response.into_parts();
        (parts.status.as_u16(), parts.headers, respBody)
    };

    let mut responseHead = serde_json::Map::new();
    for (name, val) in respHeaders.iter() {
        let lower = name.as_str().to_ascii_lowercase();
        if (allowedResponseHeaders.contains(&lower.as_str()) || lower.starts_with("x-coda-"))
            && let Ok(v) = val.to_str()
        {
            responseHead.insert(lower, Value::String(v.to_owned()));
        }
    }

    let requestPath = urlPath.split('?').next().unwrap_or(urlPath);
    if method == Method::GET && status == 200 && requestPath.starts_with("/assets/") {
        responseHead.insert(
            "cache-control".to_owned(),
            Value::String("public, max-age=31536000, immutable".to_owned()),
        );
    } else if method == Method::GET && requestPath == "/" {
        responseHead.insert(
            "cache-control".to_owned(),
            Value::String("no-store".to_owned()),
        );
    }

    if outboundTx
        .send(OutboundCommand::Text(
            json!({
                "t": "hres",
                "id": id,
                "status": status,
                "headers": Value::Object(responseHead),
            })
            .to_string(),
        ))
        .await
        .is_err()
    {
        return Ok(());
    }

    while !cancel.is_cancelled() {
        let frame = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok(()),
            next = std::future::poll_fn(|cx| Pin::new(&mut respBody).poll_frame(cx)) => next,
        };
        let Some(frameRes) = frame else {
            break;
        };
        let frame = frameRes.map_err(|_| true)?;
        let Ok(data) = frame.into_data() else {
            continue;
        };
        if data.is_empty() {
            continue;
        }
        let mut offset = 0;
        while offset < data.len() && !cancel.is_cancelled() {
            let end = (offset + chunkBytes).min(data.len());
            let piece = &data[offset..end];
            while !cancel.is_cancelled() && unacked.load(Ordering::SeqCst) > windowBytes {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Ok(()),
                    _ = ackWake.notified() => {},
                    _ = sleep(Duration::from_millis(200)) => {},
                }
            }
            if cancel.is_cancelled() {
                return Ok(());
            }
            if outboundTx
                .send(OutboundCommand::Binary(encodeChunkFrame(id, piece)))
                .await
                .is_err()
            {
                return Ok(());
            }
            unacked.fetch_add(piece.len() as u64, Ordering::SeqCst);
            offset = end;
        }
    }

    if !cancel.is_cancelled() {
        let _ = outboundTx
            .send(OutboundCommand::Text(
                json!({ "t": "hend", "id": id }).to_string(),
            ))
            .await;
    }
    Ok(())
}
