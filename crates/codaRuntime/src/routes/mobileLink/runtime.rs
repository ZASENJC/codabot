//! N4-I 原生配对、同账号接力与 LAN TLS 数据面运行时（单一 owner）。
//!
//! 桌面端缺省由桌面外壳装配一次，寿命绑定宿主（跨 Bun 重启存活）：
//! - 持有唯一的 `LanTlsManager`（`Direct` + `Relay` 两个 Rustls 1.2/1.3 监听器，私钥始终在 OS 钥匙串）；
//! - 持有唯一的 `RelayAgent`（进程内直调模式，不再经 Bun loopback 端口）；
//! - 通过 `SettingsStore` 单一写者读写 `mobileLink` 与 `cloudRelay` 配置；
//! - 三路入站统一经 `InboundRouter` 进入公开网关同款守卫与 `ControlRoutes` 分派。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    forward::InboundRouter,
    identity::{getUniqueDeviceId, hostName, isValidDeviceUuid, listLanHttpsAddresses, nodePlatform},
    pairing::{
        certificatePairingBinding, constantTimeEq, deriveManualPairingProofs,
        hostnamePairingBinding, isTwelveDigits, isValidAppVersion, isValidClientNonce,
        isValidClientProof, matchesTokenHash, randomBase64Url32, randomManualCode12, sha256Hex,
    },
    store::{
        CloudRelayConfig, MobileLinkPairedDevice, loadCloudRelayConfig, loadMobileLinkConfig,
        saveCloudRelayConfig, updateMobileLinkConfig,
    },
};
use crate::{
    dispatch::RequestSource,
    routes::{ControlRoutes, Fail, guard, invalidField, settings::SettingsStore, strictObject, text, trimmed},
    turn::TurnError,
};
use axum::{
    Json,
    body::to_bytes,
    extract::Request,
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use coda_core::{
    desktopAccount::{
        DesktopAccountAuthority, RelayAgent, RelayConfigUpdate, RelayDirectConfig, RelayEvent,
        RelayHandler,
    },
    gateway::{ExecutionDevice, sanitizeDeviceRequest},
    lanTls::{
        ConnectionTagHandle, LanInboundHandler, LanTlsError, LanTlsManager, LanTlsProfile,
        LanTlsPublicCert, StartHandlerListenerOptions,
    },
};
use parking_lot::{Mutex as SyncMutex, RwLock};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::Mutex as AsyncMutex, task::JoinHandle};
use url::Url;
use zeroize::Zeroizing;

const pairingTtlMs: u64 = 5 * 60_000;
const manualWindowMs: u64 = 60_000;
const maxManualAttempts: u32 = 10;
const directOnlineWindowMs: u64 = 15_000;
const relayClientOnlineWindowMs: u64 = 10 * 60_000;
const maxPairBodyBytes: usize = 16 * 1024;
const backgroundSyncInterval: Duration = Duration::from_secs(25);
const relayRejectHeader: HeaderName = HeaderName::from_static("x-coda-relay-reject");

fn nowMillis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

struct PairingState {
    generation: u64,
    codeHash: String,
    manualCode: Zeroizing<String>,
    bindings: Vec<String>,
    createdAt: u64,
    manualAttempts: u32,
    manualWindowStartedAt: u64,
}

#[derive(Clone)]
struct LastSeenDevice {
    at: u64,
    appVersion: Option<String>,
}

#[derive(Clone)]
struct RelayConnectedClient {
    id: String,
    name: String,
    platform: String,
    appVersion: String,
    channel: &'static str,
    lastSeenAt: u64,
}

struct MutableState {
    supported: bool,
    changing: bool,
    pairingBusy: bool,
    pairingGen: u64,
    lastPairedDeviceId: Option<String>,
    lastSeen: HashMap<String, LastSeenDevice>,
    directListening: bool,
    directCert: Option<LanTlsPublicCert>,
    pairing: Option<PairingState>,
    relayRunning: bool,
    relayEnabled: bool,
    relayLanPort: u16,
    relayLanCert: Option<LanTlsPublicCert>,
    relayError: String,
    lastReportedSignature: String,
    connectedClients: HashMap<String, RelayConnectedClient>,
}

impl MutableState {
    fn new() -> Self {
        Self {
            supported: false,
            changing: false,
            pairingBusy: false,
            pairingGen: 0,
            lastPairedDeviceId: None,
            lastSeen: HashMap::new(),
            directListening: false,
            directCert: None,
            pairing: None,
            relayRunning: false,
            relayEnabled: false,
            relayLanPort: 0,
            relayLanCert: None,
            relayError: String::new(),
            lastReportedSignature: String::new(),
            connectedClients: HashMap::new(),
        }
    }

    fn pruneExpiredPairing(&mut self, now: u64) {
        if !self.pairingBusy
            && let Some(ref p) = self.pairing
            && now.saturating_sub(p.createdAt) > pairingTtlMs
        {
            self.pairing = None;
        }
    }
}

pub struct NativeLinkConfig {
    pub dataDir: PathBuf,
    pub appVersion: String,
    pub settings: Arc<SettingsStore>,
    pub account: Option<Arc<DesktopAccountAuthority>>,
    pub lanTls: Arc<LanTlsManager>,
    pub relayAgent: Option<Arc<RelayAgent>>,
    pub device: Arc<RwLock<ExecutionDevice>>,
    pub staticRoot: PathBuf,
}

pub struct NativeLink {
    dataDir: PathBuf,
    localDeviceId: OnceLock<String>,
    appVersion: String,
    settings: Arc<SettingsStore>,
    account: Option<Arc<DesktopAccountAuthority>>,
    lanTls: Arc<LanTlsManager>,
    relayAgent: Option<Arc<RelayAgent>>,
    device: Arc<RwLock<ExecutionDevice>>,
    inbound: InboundRouter,
    state: SyncMutex<MutableState>,
    lifecycleLock: AsyncMutex<()>,
    revokeVersion: AtomicU64,
    rotatingRelayTls: AtomicBool,
    rotatingDirectTls: AtomicBool,
    syncTask: SyncMutex<Option<JoinHandle<()>>>,
}

impl NativeLink {
    pub fn new(config: NativeLinkConfig) -> Arc<Self> {
        let inbound = InboundRouter::new(Arc::clone(&config.device), config.staticRoot);
        Arc::new(Self {
            dataDir: config.dataDir,
            localDeviceId: OnceLock::new(),
            appVersion: config.appVersion,
            settings: config.settings,
            account: config.account,
            lanTls: config.lanTls,
            relayAgent: config.relayAgent,
            device: config.device,
            inbound,
            state: SyncMutex::new(MutableState::new()),
            lifecycleLock: AsyncMutex::new(()),
            revokeVersion: AtomicU64::new(0),
            rotatingRelayTls: AtomicBool::new(false),
            rotatingDirectTls: AtomicBool::new(false),
            syncTask: SyncMutex::new(None),
        })
    }

    pub fn attachControlRoutes(&self, routes: &Arc<ControlRoutes>) {
        self.inbound.attachControlRoutes(routes);
    }

    #[cfg(feature = "harness")]
    pub(crate) fn relayEnabled(&self) -> bool {
        let state = self.state.lock();
        state.relayRunning && state.relayEnabled
    }

    pub fn localDeviceId(&self) -> &str {
        self.localDeviceId
            .get_or_init(|| getUniqueDeviceId(&self.dataDir))
            .as_str()
    }

    pub fn appVersion(&self) -> &str {
        &self.appVersion
    }

    pub(crate) fn isSupported(&self) -> bool {
        self.state.lock().supported
    }

    /// 启动设备互联与云端/局域网接力运行时（幂等）。
    pub async fn startRuntime(self: &Arc<Self>) {
        let _guard = self.lifecycleLock.lock().await;
        if *self.device.read() != ExecutionDevice::Local {
            return;
        }
        if self.localDeviceId.get().is_none() {
            let dataDir = self.dataDir.clone();
            if let Ok(id) = tokio::task::spawn_blocking(move || getUniqueDeviceId(&dataDir)).await {
                let _ = self.localDeviceId.set(id);
            }
        }
        if *self.device.read() != ExecutionDevice::Local {
            return;
        }
        {
            let mut st = self.state.lock();
            if st.supported && st.relayRunning {
                return;
            }
            st.supported = true;
        }

        // 初始化 Direct TLS 凭据（失败记录日志但不阻断整体启动，与旧 index.ts:338-341 一致）。
        match self.lanTls.ensure(LanTlsProfile::Direct, None, false).await {
            Ok(cert) => {
                self.state.lock().directCert = Some(cert);
            }
            Err(err) => {
                tracing::warn!("设备互联 TLS 凭据初始化失败：{}", err.code());
            }
        }

        // 启动云端 + 局域网接力。
        self.startCloudRelayLocked().await;

        // 若已配置开启直连配对，启动 Direct HTTPS 监听器。
        let settings = self.settings.clone();
        let mobileConfig = tokio::task::spawn_blocking(move || loadMobileLinkConfig(&settings))
            .await
            .ok()
            .and_then(Result::ok)
            .map(|(cfg, _)| cfg)
            .unwrap_or_default();

        let shouldStartDirect = {
            let st = self.state.lock();
            *self.device.read() == ExecutionDevice::Local
                && st.supported
                && mobileConfig.enabled
                && !st.directListening
        };
        if shouldStartDirect {
            let handler: Arc<dyn LanInboundHandler> = Arc::new(DirectInboundHandler {
                link: Arc::clone(self),
            });
            match self
                .lanTls
                .startHandlerListener(StartHandlerListenerOptions {
                    profile: LanTlsProfile::Direct,
                    deviceId: None,
                    preferredPort: mobileConfig.port,
                    allowFallbackPort: false,
                    forceRotate: false,
                    handler,
                })
                .await
            {
                Ok(status) => {
                    let shouldStop = {
                        let mut st = self.state.lock();
                        if st.supported {
                            st.directListening = status.listening;
                            if status.cert.is_some() {
                                st.directCert = status.cert;
                            }
                            false
                        } else {
                            true
                        }
                    };
                    if shouldStop {
                        let _ = self.lanTls.stopListener(LanTlsProfile::Direct).await;
                    }
                }
                Err(err) => {
                    tracing::warn!("设备互联监听启动失败：{}", err.message());
                }
            }
        }

        self.spawnBackgroundSync();
    }

    async fn startCloudRelayLocked(self: &Arc<Self>) {
        if self.state.lock().relayRunning {
            return;
        }
        let settings = self.settings.clone();
        let devId = self.localDeviceId().to_owned();
        let relayCfg =
            tokio::task::spawn_blocking(move || loadCloudRelayConfig(&settings, &devId))
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_else(|| CloudRelayConfig {
                    autoStart: true,
                    userDisabledRelay: false,
                    primaryWorkspace: false,
                    primaryDirectory: String::new(),
                    deviceId: self.localDeviceId().to_owned(),
                    lanPort: super::store::defaultRelayLanPort,
                });

        let enabled = relayCfg.autoStart || relayCfg.primaryWorkspace;
        {
            let mut st = self.state.lock();
            st.relayRunning = true;
            st.relayEnabled = enabled;
            st.relayError.clear();
            st.relayLanPort = 0;
            st.relayLanCert = None;
            st.lastReportedSignature.clear();
        }

        // 启动可信 LAN HTTPS 监听器（首选端口被占自动回退 0；凭据损坏仅禁用 LAN、保留云端中继）。
        let lanHandler: Arc<dyn LanInboundHandler> = Arc::new(LanRelayInboundHandler {
            link: Arc::clone(self),
        });
        match self
            .lanTls
            .startHandlerListener(StartHandlerListenerOptions {
                profile: LanTlsProfile::Relay,
                deviceId: Some(self.localDeviceId().to_owned()),
                preferredPort: relayCfg.lanPort,
                allowFallbackPort: true,
                forceRotate: false,
                handler: lanHandler,
            })
            .await
        {
            Ok(status) => {
                if let (Some(port), Some(cert)) = (status.port, status.cert)
                    && port > 0
                {
                    let mut st = self.state.lock();
                    if st.relayRunning {
                        st.relayLanPort = port;
                        st.relayLanCert = Some(cert);
                    }
                }
            }
            Err(err) => {
                tracing::warn!("局域网接力监听启动失败，仅启用云端中继：{}", err.message());
            }
        }

        // 启动云端 RelayAgent（进程内直调模式）。
        if let Some(ref agent) = self.relayAgent {
            let (lanAddresses, lanCertificate) = self.currentRelayLanSnapshot();
            let sig = stateSignature(
                enabled,
                relayCfg.primaryWorkspace,
                &relayCfg.primaryDirectory,
                &lanAddresses,
                &lanCertificate,
            );
            self.state.lock().lastReportedSignature = sig;

            let handler: Arc<dyn RelayHandler> = Arc::new(CloudRelayHandler {
                link: Arc::clone(self),
            });
            let directCfg = RelayDirectConfig {
                deviceId: self.localDeviceId().to_owned(),
                deviceName: hostName().chars().take(100).collect(),
                platform: nodePlatform().to_owned(),
                appVersion: if isValidAppVersion(&self.appVersion) {
                    self.appVersion.clone()
                } else {
                    String::new()
                },
                enabled,
                primary: relayCfg.primaryWorkspace,
                primaryDirectory: relayCfg.primaryDirectory.clone(),
                lanAddresses,
                lanCertificate,
            };
            if let Err(err) = agent.startDirect(directCfg, handler).await {
                self.state.lock().relayError = err.message().to_owned();
            }
        }
    }

    /// 切换为远端客户端时调用：关闭 `mobileLink.enabled` 并停掉共享与接力监听（对照 `suspendMobileLinkRuntime`）。
    pub async fn suspendRuntime(&self) {
        let settings = self.settings.clone();
        let _ = tokio::task::spawn_blocking(move || {
            updateMobileLinkConfig(&settings, |cfg| {
                if cfg.enabled {
                    cfg.enabled = false;
                    Ok(((), true))
                } else {
                    Ok(((), false))
                }
            })
        })
        .await;
        self.stopRuntime().await;
    }

    pub async fn stopRuntime(&self) {
        let _guard = self.lifecycleLock.lock().await;
        if let Some(handle) = self.syncTask.lock().take() {
            handle.abort();
        }
        {
            let mut st = self.state.lock();
            st.supported = false;
            st.pairing = None;
            st.lastSeen.clear();
            st.directListening = false;
            st.relayRunning = false;
            st.relayEnabled = false;
            st.relayLanPort = 0;
            st.relayLanCert = None;
            st.connectedClients.clear();
        }
        if let Some(ref agent) = self.relayAgent {
            agent.stop().await;
        }
        self.lanTls.shutdownAll().await;
    }

    pub async fn shutdown(&self) {
        self.stopRuntime().await;
    }

    fn spawnBackgroundSync(self: &Arc<Self>) {
        let mut slot = self.syncTask.lock();
        if let Some(old) = slot.take() {
            old.abort();
        }
        let weak = Arc::downgrade(self);
        *slot = Some(tokio::spawn(async move {
            let mut tick = tokio::time::interval(backgroundSyncInterval);
            tick.tick().await;
            loop {
                tick.tick().await;
                let Some(link) = weak.upgrade() else {
                    break;
                };
                if !link.state.lock().supported {
                    break;
                }
                link.checkAndRotateCertsAndSyncState().await;
            }
        }));
    }

    async fn checkAndRotateCertsAndSyncState(&self) {
        // 1. 检查 Direct TLS 证书临期（24 小时窗口）并热轮换。
        let directNeedsRotate = {
            let st = self.state.lock();
            st.directListening
                && st
                    .directCert
                    .as_ref()
                    .is_some_and(|c| isExpiringSoonMs(c.notAfter, LanTlsProfile::Direct.rotateWindowSecs()))
        };
        if directNeedsRotate
            && self
                .rotatingDirectTls
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            let res = self.lanTls.ensure(LanTlsProfile::Direct, None, true).await;
            if let Ok(fresh) = res {
                self.state.lock().directCert = Some(fresh);
            }
            self.rotatingDirectTls.store(false, Ordering::Release);
        }

        // 2. 检查 Relay LAN TLS 证书临期（7 天窗口）并热轮换。
        self.rotateRelayLanTlsIfNeeded().await;

        // 3. 检查 LAN IP 或配置变化，按需向 RelayAgent 同步最新状态帧。
        let running = self.state.lock().relayRunning;
        if !running {
            return;
        }
        let settings = self.settings.clone();
        let devId = self.localDeviceId().to_owned();
        let Ok(Ok(cfg)) =
            tokio::task::spawn_blocking(move || loadCloudRelayConfig(&settings, &devId)).await
        else {
            return;
        };
        let (lanAddresses, lanCertificate) = self.currentRelayLanSnapshot();
        let enabled = {
            let st = self.state.lock();
            st.relayEnabled || cfg.primaryWorkspace
        };
        let sig = stateSignature(
            enabled,
            cfg.primaryWorkspace,
            &cfg.primaryDirectory,
            &lanAddresses,
            &lanCertificate,
        );
        let changed = {
            let mut st = self.state.lock();
            if st.lastReportedSignature != sig {
                st.lastReportedSignature = sig;
                true
            } else {
                false
            }
        };
        if changed && let Some(ref agent) = self.relayAgent {
            let _ = agent
                .updateConfig(RelayConfigUpdate {
                    enabled: Some(enabled),
                    primary: Some(cfg.primaryWorkspace),
                    primaryDirectory: Some(cfg.primaryDirectory),
                    lanAddresses: Some(lanAddresses),
                    lanCertificate: Some(lanCertificate),
                    deviceName: None,
                })
                .await;
        }
    }

    async fn rotateRelayLanTlsIfNeeded(&self) {
        let needsRotate = {
            let st = self.state.lock();
            st.relayRunning
                && st.relayLanPort > 0
                && st
                    .relayLanCert
                    .as_ref()
                    .is_some_and(|c| isExpiringSoonMs(c.notAfter, LanTlsProfile::Relay.rotateWindowSecs()))
        };
        if !needsRotate {
            return;
        }
        if self
            .rotatingRelayTls
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let res = self
            .lanTls
            .ensure(LanTlsProfile::Relay, Some(self.localDeviceId()), true)
            .await;
        match res {
            Ok(fresh) => {
                self.state.lock().relayLanCert = Some(fresh);
                self.pushRelayStateToAgent().await;
            }
            Err(err) => {
                tracing::warn!("局域网接力 TLS 证书轮换失败：{}", err.message());
            }
        }
        self.rotatingRelayTls.store(false, Ordering::Release);
    }

    fn currentRelayLanSnapshot(&self) -> (Vec<String>, String) {
        let (port, certPem) = {
            let st = self.state.lock();
            if st.relayRunning && st.relayLanPort > 0 {
                (st.relayLanPort, st.relayLanCert.as_ref().map(|c| c.cert.clone()))
            } else {
                (0, None)
            }
        };
        if let Some(cert) = certPem {
            let addrs: Vec<String> = listLanHttpsAddresses(port).into_iter().take(16).collect();
            return (addrs, cert);
        }
        (Vec::new(), String::new())
    }

    async fn pushRelayStateToAgent(&self) {
        let settings = self.settings.clone();
        let devId = self.localDeviceId().to_owned();
        let Ok(Ok(cfg)) =
            tokio::task::spawn_blocking(move || loadCloudRelayConfig(&settings, &devId)).await
        else {
            return;
        };
        let (lanAddresses, lanCertificate) = self.currentRelayLanSnapshot();
        let enabled = {
            let st = self.state.lock();
            st.relayEnabled || cfg.primaryWorkspace
        };
        let sig = stateSignature(
            enabled,
            cfg.primaryWorkspace,
            &cfg.primaryDirectory,
            &lanAddresses,
            &lanCertificate,
        );
        self.state.lock().lastReportedSignature = sig;
        if let Some(ref agent) = self.relayAgent {
            let _ = agent
                .updateConfig(RelayConfigUpdate {
                    enabled: Some(enabled),
                    primary: Some(cfg.primaryWorkspace),
                    primaryDirectory: Some(cfg.primaryDirectory),
                    lanAddresses: Some(lanAddresses),
                    lanCertificate: Some(lanCertificate),
                    deviceName: None,
                })
                .await;
        }
    }

    // =========================================================================
    // 6 条 /api/mobileLink/* 路由实现
    // =========================================================================

    pub(crate) async fn mobileLinkStatus(&self) -> Result<Value, Fail> {
        let settings = self.settings.clone();
        let (config, initialized) =
            tokio::task::spawn_blocking(move || loadMobileLinkConfig(&settings))
                .await
                .map_err(|_| super::super::unavailable())?
                .map_err(|_| super::super::unavailable())?;

        let now = nowMillis();
        let (enabled, pairingAvailable, lastPairedDeviceId, fingerprint, shortFingerprint, devices) = {
            let mut st = self.state.lock();
            st.pruneExpiredPairing(now);
            let enabled = st.directListening;
            let pairingAvailable = enabled && st.pairing.is_some();
            let lastPairedDeviceId = st.lastPairedDeviceId.clone();
            let (fp, shortFp) = st
                .directCert
                .as_ref()
                .map(|c| (c.fingerprint.clone(), c.shortFingerprint.clone()))
                .unwrap_or_default();
            let devices: Vec<Value> = config
                .devices
                .iter()
                .map(|dev| {
                    let seen = st.lastSeen.get(&dev.id);
                    let online = enabled
                        && seen.is_some_and(|s| now.saturating_sub(s.at) < directOnlineWindowMs);
                    let mut obj = Map::new();
                    obj.insert("id".into(), Value::String(dev.id.clone()));
                    obj.insert("name".into(), Value::String(dev.name.clone()));
                    obj.insert("online".into(), Value::Bool(online));
                    if let Some(s) = seen {
                        obj.insert("lastSeen".into(), json!(s.at));
                    }
                    let version = seen
                        .and_then(|s| s.appVersion.as_ref())
                        .or(dev.appVersion.as_ref());
                    if let Some(v) = version {
                        obj.insert("appVersion".into(), Value::String(v.clone()));
                    }
                    Value::Object(obj)
                })
                .collect();
            (enabled, pairingAvailable, lastPairedDeviceId, fp, shortFp, devices)
        };

        let addresses = listLanHttpsAddresses(config.port);
        let mut obj = Map::new();
        obj.insert("initialized".into(), Value::Bool(initialized));
        obj.insert("enabled".into(), Value::Bool(enabled));
        obj.insert("hubEnabled".into(), Value::Bool(config.enabled || enabled));
        obj.insert("pairingAvailable".into(), Value::Bool(pairingAvailable));
        if let Some(lastId) = lastPairedDeviceId {
            obj.insert("lastPairedDeviceId".into(), Value::String(lastId));
        }
        obj.insert("port".into(), json!(config.port));
        obj.insert("addresses".into(), json!(addresses));
        obj.insert("publicUrl".into(), Value::String(config.publicUrl));
        obj.insert("fingerprint".into(), Value::String(fingerprint));
        obj.insert("shortFingerprint".into(), Value::String(shortFingerprint));
        obj.insert("directories".into(), json!(config.directories));
        obj.insert("appVersion".into(), Value::String(self.appVersion.clone()));
        obj.insert("deviceId".into(), Value::String(self.localDeviceId().to_owned()));
        obj.insert("devices".into(), Value::Array(devices));
        Ok(Value::Object(obj))
    }

    pub(crate) async fn configureMobileLink(
        self: &Arc<Self>,
        enabled: bool,
        port: u16,
        rawPublicUrl: &str,
        rawDirectories: Vec<String>,
    ) -> Result<Value, Fail> {
        {
            let mut st = self.state.lock();
            if !st.supported {
                return Err(TurnError::forbidden("当前运行环境不支持共享后端").into());
            }
            if st.changing {
                return Err(TurnError::new(
                    StatusCode::CONFLICT,
                    "设备互联配置正在保存，请稍后重试",
                )
                .into());
            }
            st.changing = true;
        }
        let resetGuard = ChangingResetGuard { link: self };

        // 1. 校验 publicUrl
        let trimmedUrl = rawPublicUrl.trim();
        let publicUrl = if trimmedUrl.is_empty() {
            String::new()
        } else {
            let parsed = Url::parse(trimmedUrl).map_err(|_| {
                TurnError::bad("公网地址必须是 HTTPS 根地址，不能包含路径、账号或参数")
            })?;
            if parsed.scheme() != "https"
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.path() != "/"
                || parsed.query().is_some()
                || parsed.fragment().is_some()
                || parsed.host_str().is_none()
            {
                return Err(
                    TurnError::bad("公网地址必须是 HTTPS 根地址，不能包含路径、账号或参数").into(),
                );
            }
            parsed.origin().ascii_serialization()
        };

        // 2. 校验并规范化 directories
        let directories = tokio::task::spawn_blocking(move || -> Result<Vec<String>, Fail> {
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for raw in rawDirectories {
                let cleaned = coda_core::path::normalizeDirectoryInput(&raw);
                if coda_core::path::isWindowsPosixPath(&cleaned) {
                    return Err(TurnError::bad(
                        "Windows 下请点击「选择文件夹」从左侧 Linux 选择 WSL 目录，或填写 \\\\wsl.localhost\\<发行版>\\... 格式的完整路径",
                    )
                    .into());
                }
                if !Path::new(&cleaned).is_absolute() {
                    return Err(TurnError::bad("共享目录必须是绝对路径").into());
                }
                let canonical = coda_core::path::canonicalizePath(Path::new(&cleaned))
                    .map_err(|_| TurnError::bad("共享路径必须是文件夹"))?;
                if !canonical.is_dir() {
                    return Err(TurnError::bad("共享路径必须是文件夹").into());
                }
                let s = canonical.to_string_lossy().into_owned();
                if seen.insert(s.clone()) {
                    out.push(s);
                }
            }
            Ok(out)
        })
        .await
        .map_err(|_| super::super::unavailable())??;

        let settings = self.settings.clone();
        let (prevConfig, _) =
            tokio::task::spawn_blocking(move || loadMobileLinkConfig(&settings))
                .await
                .map_err(|_| super::super::unavailable())?
                .map_err(|_| super::super::unavailable())?;

        let currentlyListening = self.state.lock().directListening;
        let replaceListener = enabled && (!currentlyListening || prevConfig.port != port);

        // 3. 若需要新监听器（开启或换端口），先绑定新监听，端口冲突时直接报错不破坏原配置与原监听。
        let mut startedStatus = None;
        if replaceListener {
            let handler: Arc<dyn LanInboundHandler> = Arc::new(DirectInboundHandler {
                link: Arc::clone(self),
            });
            let status = self
                .lanTls
                .startHandlerListener(StartHandlerListenerOptions {
                    profile: LanTlsProfile::Direct,
                    deviceId: None,
                    preferredPort: port,
                    allowFallbackPort: false,
                    forceRotate: false,
                    handler,
                })
                .await
                .map_err(mapLanTlsError)?;
            startedStatus = Some(status);
        }

        if !self.state.lock().supported {
            if replaceListener && !currentlyListening {
                let _ = self.lanTls.stopListener(LanTlsProfile::Direct).await;
            }
            return Err(TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "设备互联已停止").into());
        }

        // 4. 原子持久化到 settings.json（保留 devices 列表）。
        let settings = self.settings.clone();
        let savePublicUrl = publicUrl.clone();
        let saveDirs = directories.clone();
        if let Err(err) = tokio::task::spawn_blocking(move || {
            updateMobileLinkConfig(&settings, |cfg| {
                cfg.enabled = enabled;
                cfg.port = port;
                cfg.publicUrl = savePublicUrl;
                cfg.directories = saveDirs;
                Ok(((), true))
            })
        })
        .await
        .map_err(|_| super::super::unavailable())?
        {
            if replaceListener {
                if !currentlyListening {
                    let _ = self.lanTls.stopListener(LanTlsProfile::Direct).await;
                } else if prevConfig.port != port {
                    let handler: Arc<dyn LanInboundHandler> = Arc::new(DirectInboundHandler {
                        link: Arc::clone(self),
                    });
                    if self
                        .lanTls
                        .startHandlerListener(StartHandlerListenerOptions {
                            profile: LanTlsProfile::Direct,
                            deviceId: None,
                            preferredPort: prevConfig.port,
                            allowFallbackPort: false,
                            forceRotate: false,
                            handler,
                        })
                        .await
                        .is_err()
                    {
                        let _ = self.lanTls.stopListener(LanTlsProfile::Direct).await;
                        self.state.lock().directListening = false;
                    }
                }
            }
            return Err(TurnError::new(
                StatusCode::from_u16(err.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
                err.message,
            )
            .into());
        }

        {
            let mut st = self.state.lock();
            st.pairing = None;
            st.lastSeen.clear();
            if let Some(status) = startedStatus {
                st.directListening = status.listening;
                if status.cert.is_some() {
                    st.directCert = status.cert;
                }
            }
        }

        if !enabled {
            let _ = self.lanTls.stopListener(LanTlsProfile::Direct).await;
            self.state.lock().directListening = false;
        } else if !replaceListener {
            // 共享范围变化时断开已有连接，下一次请求重新检查目录权限。
            let _ = self.lanTls.disconnect(LanTlsProfile::Direct, None).await;
        }

        drop(resetGuard);
        self.mobileLinkStatus().await
    }

    pub(crate) async fn createMobilePairing(&self, sourceUrl: &str) -> Result<Value, Fail> {
        let status = self.mobileLinkStatus().await?;
        let enabled = status["enabled"].as_bool() == Some(true);
        let tlsCert = self.state.lock().directCert.clone();
        if !enabled || tlsCert.is_none() {
            return Err(TurnError::new(StatusCode::CONFLICT, "请先开启设备互联").into());
        }
        let tls = tlsCert.unwrap();
        let parsed = Url::parse(sourceUrl)
            .map_err(|_| TurnError::bad("请选择当前共享地址生成配对码"))?;
        let origin = parsed.origin().ascii_serialization();
        let mut allowed: Vec<String> = status["addresses"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        if let Some(pubUrl) = status["publicUrl"].as_str()
            && !pubUrl.is_empty()
        {
            allowed.push(pubUrl.to_owned());
        }
        if !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.path() != "/"
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || !allowed.contains(&origin)
        {
            return Err(TurnError::bad("请选择当前共享地址生成配对码").into());
        }

        let code = randomBase64Url32().map_err(|_| super::super::unavailable())?;
        let manualCode = randomManualCode12().map_err(|_| super::super::unavailable())?;
        let now = nowMillis();
        let mut bindings = Vec::new();
        if let Some(fpBind) = certificatePairingBinding(&tls.fingerprint) {
            bindings.push(fpBind);
        }
        let pubUrl = status["publicUrl"].as_str().unwrap_or("");
        for candidate in [origin.as_str(), pubUrl] {
            if candidate.is_empty() {
                continue;
            }
            if let Ok(u) = Url::parse(candidate)
                && let Some(host) = u.host_str()
                && let Some(hostBind) = hostnamePairingBinding(host)
                && !bindings.contains(&hostBind)
            {
                bindings.push(hostBind);
            }
        }

        {
            let mut st = self.state.lock();
            st.pairingGen = st.pairingGen.wrapping_add(1);
            let generation = st.pairingGen;
            st.lastPairedDeviceId = None;
            st.pairing = Some(PairingState {
                generation,
                codeHash: sha256Hex(code.as_str()),
                manualCode: manualCode.clone(),
                bindings,
                createdAt: now,
                manualAttempts: 0,
                manualWindowStartedAt: now,
            });
        }

        let qrCode = json!({
            "type": "codaMobile",
            "version": 2,
            "deviceId": self.localDeviceId(),
            "appVersion": self.appVersion,
            "url": origin,
            "name": hostName(),
            "code": code.as_str(),
            "fingerprint": tls.fingerprint,
        })
        .to_string();

        Ok(json!({
            "qrCode": qrCode,
            "manualCode": manualCode.as_str(),
            "url": origin,
            "fingerprint": tls.fingerprint,
            "shortFingerprint": tls.shortFingerprint,
        }))
    }

    pub(crate) async fn revokeMobileDevice(&self, id: &str) -> Result<(), Fail> {
        let targetId = id.to_owned();
        let settings = self.settings.clone();
        tokio::task::spawn_blocking(move || {
            updateMobileLinkConfig(&settings, |cfg| {
                cfg.devices.retain(|d| d.id != targetId);
                Ok(((), true))
            })
        })
        .await
        .map_err(|_| super::super::unavailable())?
        .map_err(|_| super::super::unavailable())?;

        {
            let mut st = self.state.lock();
            if st.lastPairedDeviceId.as_deref() == Some(id) {
                st.lastPairedDeviceId = None;
            }
            st.lastSeen.remove(id);
        }
        // 在 disconnect 之前递增撤销版本号（SeqCst），与 handleDirectInbound 中 tag 后复查配对消除撤销竞态。
        self.revokeVersion.fetch_add(1, Ordering::SeqCst);
        // 撤销后立即中止该设备的所有在途连接与流。
        let _ = self.lanTls.disconnect(LanTlsProfile::Direct, Some(id)).await;
        Ok(())
    }

    pub(crate) fn heartbeatPayload(&self) -> Value {
        json!({
            "online": true,
            "deviceId": self.localDeviceId(),
            "appVersion": self.appVersion,
        })
    }

    /// 处理经 Direct TLS 共享端口进入的 `POST /api/mobileLink/pair`（不要求设备令牌）。
    async fn handleDirectPairRequest(&self, mut req: Request) -> Response {
        let acceptLang = req
            .headers()
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);

        if let Err(status) = sanitizeDeviceRequest(&mut req) {
            return self
                .inbound
                .jsonError(status, "请求格式无效", acceptLang.as_deref());
        }

        let isJson = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| {
                v.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("application/json")
            });

        let bodyMap = if !isJson {
            Map::new()
        } else {
            let bytes = match to_bytes(req.into_body(), maxPairBodyBytes).await {
                Ok(b) => b,
                Err(err) => {
                    if std::error::Error::source(&err)
                        .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
                    {
                        return self.inbound.jsonError(
                            StatusCode::PAYLOAD_TOO_LARGE,
                            "请求正文过大",
                            acceptLang.as_deref(),
                        );
                    }
                    return self.inbound.jsonError(
                        StatusCode::BAD_REQUEST,
                        "读取请求正文失败",
                        acceptLang.as_deref(),
                    );
                }
            };
            if bytes.iter().all(u8::is_ascii_whitespace) {
                Map::new()
            } else {
                match serde_json::from_slice::<Value>(&bytes) {
                    Ok(Value::Object(m)) => m,
                    _ => {
                        return self.inbound.jsonError(
                            StatusCode::BAD_REQUEST,
                            "参数错误",
                            acceptLang.as_deref(),
                        );
                    }
                }
            }
        };

        match self.executePair(&bodyMap).await {
            Ok(data) => self.inbound.jsonOk(data, "成功", acceptLang.as_deref()),
            Err(PairError::Fail(fail)) => {
                let status = fail.error.status;
                if let Some(data) = fail.data {
                    self.inbound
                        .jsonBadRequest(*data, &fail.error.message, acceptLang.as_deref())
                } else {
                    self.inbound
                        .jsonError(status, &fail.error.message, acceptLang.as_deref())
                }
            }
            Err(PairError::RateLimited { retryAfterSecs }) => {
                let mut resp = self.inbound.jsonError(
                    StatusCode::TOO_MANY_REQUESTS,
                    "配对码尝试过于频繁，请稍后重试或扫描二维码",
                    acceptLang.as_deref(),
                );
                if let Ok(v) = HeaderValue::from_str(&retryAfterSecs.to_string()) {
                    resp.headers_mut().insert(header::RETRY_AFTER, v);
                }
                resp
            }
        }
    }

    async fn executePair(&self, input: &Map<String, Value>) -> Result<Value, PairError> {
        strictObject(
            input,
            &[
                "code",
                "clientNonce",
                "clientProof",
                "name",
                "deviceId",
                "appVersion",
            ],
        )?;
        let code = match input.get("code") {
            None => None,
            Some(_) => Some(text(input, "code", 1, 128)?.to_owned()),
        };
        let clientNonce = match input.get("clientNonce") {
            None => None,
            Some(Value::String(s)) if isValidClientNonce(s) => Some(s.clone()),
            Some(_) => return Err(invalidField("clientNonce").into()),
        };
        let clientProof = match input.get("clientProof") {
            None => None,
            Some(Value::String(s)) if isValidClientProof(s) => Some(s.clone()),
            Some(_) => return Err(invalidField("clientProof").into()),
        };
        let name = trimmed(input, "name", 1, 100)?.to_owned();
        let rawDeviceId = text(input, "deviceId", 36, 36)?;
        if !isValidDeviceUuid(rawDeviceId) {
            return Err(invalidField("deviceId").into());
        }
        let clientDeviceId = rawDeviceId.trim().to_ascii_lowercase();
        let appVersion = match input.get("appVersion") {
            None => None,
            Some(Value::String(s)) if isValidAppVersion(s) => Some(s.clone()),
            Some(_) => return Err(invalidField("appVersion").into()),
        };

        let tls = self.state.lock().directCert.clone().ok_or_else(|| {
            Fail::from(TurnError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "设备互联 TLS 证书尚未就绪",
            ))
        })?;

        let now = nowMillis();
        {
            let mut st = self.state.lock();
            st.pruneExpiredPairing(now);
            if st.pairingBusy {
                return Err(Fail::from(TurnError::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "配对请求正在处理，请稍后重试",
                ))
                .into());
            }
        }

        if let Some(ref c) = code
            && isTwelveDigits(c)
        {
            return Err(Fail::from(TurnError::bad(
                "12 位配对码不支持明文传输，请把两端更新到同一版本",
            ))
            .into());
        }

        let isManual = clientNonce.is_some() || clientProof.is_some();
        let mut serverProof: Option<String> = None;

        if isManual {
            let (Some(nonce), Some(proof)) = (clientNonce, clientProof) else {
                return Err(Fail::from(TurnError::bad("配对验证参数无效")).into());
            };
            if code.is_some() {
                return Err(Fail::from(TurnError::bad("配对验证参数无效")).into());
            }

            let manualSnapshot: Option<(u64, Zeroizing<String>, Vec<String>)> = {
                let mut st = self.state.lock();
                if st.pairingBusy {
                    return Err(Fail::from(TurnError::new(
                        StatusCode::TOO_MANY_REQUESTS,
                        "配对请求正在处理，请稍后重试",
                    ))
                    .into());
                }
                if let Some(ref mut p) = st.pairing {
                    if now.saturating_sub(p.manualWindowStartedAt) >= manualWindowMs {
                        p.manualAttempts = 0;
                        p.manualWindowStartedAt = now;
                    }
                    if p.manualAttempts >= maxManualAttempts {
                        let remainingMs = (p.manualWindowStartedAt + manualWindowMs)
                            .saturating_sub(now);
                        let retryAfterSecs = remainingMs.div_ceil(1000).max(1);
                        return Err(PairError::RateLimited { retryAfterSecs });
                    }
                    p.manualAttempts += 1;
                }
                st.pairingBusy = true;
                st.pairing
                    .as_ref()
                    .filter(|p| !p.bindings.is_empty())
                    .map(|p| (p.generation, p.manualCode.clone(), p.bindings.clone()))
            };

            let _busyReset = PairingBusyResetGuard { link: self };
            let fallbackBinding = certificatePairingBinding(&tls.fingerprint)
                .unwrap_or_else(|| "host:invalid.local".to_owned());

            let Some((expectedGen, manualCode, bindings)) = manualSnapshot else {
                // 无配对状态时也执行一次等价开销推导，避免按耗时区分是否存在待配对码。
                let nonceClone = nonce.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    deriveManualPairingProofs("000000000000", &fallbackBinding, &nonceClone)
                })
                .await;
                return Err(Fail::from(TurnError::new(
                    StatusCode::UNAUTHORIZED,
                    "配对码无效或已使用，请重新获取",
                ))
                .into());
            };

            let matched = tokio::task::spawn_blocking(move || -> Option<String> {
                for binding in &bindings {
                    if let Ok(derived) = deriveManualPairingProofs(manualCode.as_str(), binding, &nonce)
                        && constantTimeEq(proof.as_bytes(), derived.clientProof.as_bytes())
                    {
                        return Some(derived.serverProof);
                    }
                }
                None
            })
            .await
            .map_err(|_| PairError::Fail(super::super::unavailable()))?;

            if let Some(sp) = matched {
                let mut st = self.state.lock();
                if st.pairing.as_ref().is_some_and(|p| p.generation == expectedGen) {
                    // ACT: 配对码仅属于当前进程；验证通过后立即同步消费，重复及并发请求只能成功一次。
                    st.pairing = None;
                    serverProof = Some(sp);
                }
            }

            if serverProof.is_none() {
                return Err(Fail::from(TurnError::new(
                    StatusCode::UNAUTHORIZED,
                    "配对码无效、已过期或服务器证书不匹配，请重新获取",
                ))
                .into());
            }
        } else {
            let Some(rawCode) = code.filter(|c| (32..=128).contains(&c.len())) else {
                return Err(Fail::from(TurnError::bad("配对码格式无效，请扫描新版二维码")).into());
            };
            let mut st = self.state.lock();
            let valid = st
                .pairing
                .as_ref()
                .is_some_and(|p| matchesTokenHash(&rawCode, &p.codeHash));
            if !valid {
                return Err(Fail::from(TurnError::new(
                    StatusCode::UNAUTHORIZED,
                    "配对码无效或已使用，请重新获取",
                ))
                .into());
            }
            st.pairing = None;
        }

        let deviceToken =
            randomBase64Url32().map_err(|_| PairError::Fail(super::super::unavailable()))?;
        let tokenHash = sha256Hex(deviceToken.as_str());

        let settings = self.settings.clone();
        let devIdForCheck = clientDeviceId.clone();
        let hadExisting = tokio::task::spawn_blocking(move || loadMobileLinkConfig(&settings))
            .await
            .map_err(|_| PairError::Fail(super::super::unavailable()))?
            .map_err(|_| PairError::Fail(super::super::unavailable()))?
            .0
            .devices
            .iter()
            .any(|d| d.id == devIdForCheck);

        if hadExisting {
            let _ = self
                .lanTls
                .disconnect(LanTlsProfile::Direct, Some(&clientDeviceId))
                .await;
        }

        let nextDevice = MobileLinkPairedDevice {
            id: clientDeviceId.clone(),
            name,
            tokenHash,
            uidBound: true,
            appVersion: appVersion.clone(),
        };
        let settings = self.settings.clone();
        let devIdForSave = clientDeviceId.clone();
        tokio::task::spawn_blocking(move || {
            updateMobileLinkConfig(&settings, |cfg| {
                cfg.devices.retain(|d| d.id != devIdForSave);
                cfg.devices.push(nextDevice);
                Ok(((), true))
            })
        })
        .await
        .map_err(|_| PairError::Fail(super::super::unavailable()))?
        .map_err(|_| PairError::Fail(super::super::unavailable()))?;

        {
            let mut st = self.state.lock();
            st.lastPairedDeviceId = Some(clientDeviceId.clone());
            if let Some(v) = appVersion {
                st.lastSeen.insert(
                    clientDeviceId,
                    LastSeenDevice {
                        at: now,
                        appVersion: Some(v),
                    },
                );
            }
        }

        let mut respObj = Map::new();
        respObj.insert("deviceToken".into(), Value::String(deviceToken.to_string()));
        respObj.insert("deviceId".into(), Value::String(self.localDeviceId().to_owned()));
        respObj.insert("name".into(), Value::String(hostName()));
        respObj.insert("appVersion".into(), Value::String(self.appVersion.clone()));
        respObj.insert("fingerprint".into(), Value::String(tls.fingerprint));
        respObj.insert("shortFingerprint".into(), Value::String(tls.shortFingerprint));
        if let Some(sp) = serverProof {
            respObj.insert("serverProof".into(), Value::String(sp));
        }
        Ok(Value::Object(respObj))
    }

    // =========================================================================
    // 2 条 /api/desktop/relay/{status,config} 原生实现
    // =========================================================================

    pub(crate) async fn cloudRelayStatus(&self) -> Result<Value, Fail> {
        let settings = self.settings.clone();
        let devId = self.localDeviceId().to_owned();
        let config = tokio::task::spawn_blocking(move || loadCloudRelayConfig(&settings, &devId))
            .await
            .map_err(|_| super::super::unavailable())?
            .map_err(|_| super::super::unavailable())?;

        let agentStatus = match self.relayAgent {
            Some(ref agent) => Some(agent.status().await),
            None => None,
        };
        let (lanAddresses, lanCertificate) = self.currentRelayLanSnapshot();
        let now = nowMillis();
        let (running, enabled, localError, clients) = {
            let mut st = self.state.lock();
            st.connectedClients
                .retain(|_, c| now.saturating_sub(c.lastSeenAt) <= relayClientOnlineWindowMs);
            let mut list: Vec<RelayConnectedClient> =
                st.connectedClients.values().cloned().collect();
            list.sort_by_key(|a| std::cmp::Reverse(a.lastSeenAt));
            (st.relayRunning, st.relayEnabled, st.relayError.clone(), list)
        };

        let connected = running && agentStatus.as_ref().is_some_and(|s| s.connected);
        let error = if !running {
            String::new()
        } else if let Some(ref s) = agentStatus
            && !s.error.is_empty()
        {
            s.error.clone()
        } else {
            localError
        };
        let latencyMs = if connected {
            agentStatus.and_then(|s| s.latencyMs)
        } else {
            None
        };

        let clientsJson: Vec<Value> = clients
            .into_iter()
            .map(|c| {
                json!({
                    "id": c.id,
                    "name": c.name,
                    "platform": c.platform,
                    "appVersion": c.appVersion,
                    "channel": c.channel,
                    "lastSeenAt": c.lastSeenAt,
                })
            })
            .collect();

        let mut obj = Map::new();
        obj.insert("autoStart".into(), Value::Bool(config.autoStart));
        obj.insert("primaryWorkspace".into(), Value::Bool(config.primaryWorkspace));
        obj.insert(
            "primaryDirectory".into(),
            Value::String(config.primaryDirectory),
        );
        obj.insert("lanAddresses".into(), json!(lanAddresses));
        if !lanCertificate.is_empty() {
            obj.insert("lanCertificate".into(), Value::String(lanCertificate));
        }
        obj.insert("enabled".into(), Value::Bool(running && enabled));
        obj.insert("connected".into(), Value::Bool(connected));
        obj.insert("deviceId".into(), Value::String(config.deviceId));
        obj.insert("deviceName".into(), Value::String(hostName()));
        obj.insert("error".into(), Value::String(error));
        obj.insert("latencyMs".into(), json!(latencyMs));
        obj.insert("clients".into(), Value::Array(clientsJson));
        Ok(Value::Object(obj))
    }

    pub(crate) async fn updateCloudRelayConfig(
        &self,
        autoStart: Option<bool>,
        primaryWorkspace: Option<bool>,
        primaryDirectory: Option<String>,
    ) -> Result<Value, Fail> {
        let settings = self.settings.clone();
        let devId = self.localDeviceId().to_owned();
        let next = tokio::task::spawn_blocking(move || -> Result<CloudRelayConfig, Fail> {
            let prev = loadCloudRelayConfig(&settings, &devId)
                .map_err(|_| super::super::unavailable())?;
            let mut nextPrimaryDir = primaryDirectory
                .as_deref()
                .map(str::trim)
                .unwrap_or(&prev.primaryDirectory)
                .to_owned();
            let nextPrimaryWs = match primaryWorkspace {
                Some(v) => v,
                None if primaryDirectory.is_some() && !nextPrimaryDir.is_empty() => true,
                None => prev.primaryWorkspace,
            };
            let nextUserDisabled = if nextPrimaryWs {
                false
            } else if let Some(a) = autoStart {
                !a
            } else {
                prev.userDisabledRelay
            };
            let nextAutoStart = nextPrimaryWs || !nextUserDisabled;

            let mut addKnownDir = None;
            if (nextPrimaryWs || primaryDirectory.is_some()) && !nextPrimaryDir.is_empty() {
                nextPrimaryDir = coda_core::path::normalizeDirectoryInput(&nextPrimaryDir);
                if coda_core::path::isWindowsPosixPath(&nextPrimaryDir) {
                    return Err(TurnError::bad(
                        "Windows 下请点击「选择文件夹」从左侧 Linux 选择 WSL 目录，或填写 \\\\wsl.localhost\\<发行版>\\... 格式的完整路径",
                    )
                    .into());
                }
                if !Path::new(&nextPrimaryDir).is_absolute() {
                    return Err(TurnError::bad("主工作区目录必须是绝对路径").into());
                }
                let canonical = coda_core::path::canonicalizePath(Path::new(&nextPrimaryDir))
                    .map_err(|_| TurnError::bad("主工作区目录不存在或不是有效的文件夹"))?;
                if !canonical.is_dir() {
                    return Err(TurnError::bad("主工作区目录不存在或不是有效的文件夹").into());
                }
                nextPrimaryDir = canonical.to_string_lossy().into_owned();
                addKnownDir = Some(nextPrimaryDir.clone());
            }

            saveCloudRelayConfig(&settings, &devId, |cfg| {
                cfg.autoStart = nextAutoStart;
                cfg.userDisabledRelay = nextUserDisabled;
                cfg.primaryWorkspace = nextPrimaryWs;
                cfg.primaryDirectory = nextPrimaryDir;
                Ok(addKnownDir)
            })
            .map_err(|_| super::super::unavailable())
        })
        .await
        .map_err(|_| super::super::unavailable())??;

        let shouldPush = {
            let mut st = self.state.lock();
            if st.relayRunning {
                st.relayEnabled = next.autoStart || next.primaryWorkspace;
                true
            } else {
                false
            }
        };
        if shouldPush {
            self.pushRelayStateToAgent().await;
        }
        self.cloudRelayStatus().await
    }

    fn recordConnectedClient(&self, headers: &HeaderMap, channel: &'static str) {
        let Some(rawId) = headers
            .get("x-coda-client-id")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| isValidDeviceUuid(s))
        else {
            return;
        };
        let clientId = rawId.to_ascii_lowercase();
        let rawName = headers
            .get("x-coda-client-name")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let decodedName = percentDecodeLossy(rawName);
        let trimmedName = decodedName.trim();
        let name: String = if trimmedName.is_empty() {
            "Coda 客户端".to_owned()
        } else {
            trimmedName.chars().take(100).collect()
        };
        let platform: String = headers
            .get("x-coda-client-platform")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("mobile")
            .trim()
            .chars()
            .take(32)
            .collect();
        let appVersion: String = headers
            .get("x-coda-app-version")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .trim()
            .chars()
            .take(64)
            .collect();
        let now = nowMillis();
        let mut st = self.state.lock();
        st.connectedClients.insert(
            clientId.clone(),
            RelayConnectedClient {
                id: clientId,
                name,
                platform,
                appVersion,
                channel,
                lastSeenAt: now,
            },
        );
        st.connectedClients
            .retain(|_, c| now.saturating_sub(c.lastSeenAt) <= relayClientOnlineWindowMs);
    }

    // =========================================================================
    // Direct TLS 入站处理（已配对设备 & /api/mobileLink/pair）
    // =========================================================================

    async fn handleDirectInbound(&self, mut req: Request, connTags: ConnectionTagHandle) -> Response {
        let acceptLang = req
            .headers()
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);

        let Some(normPath) = guard::normalizedPath(req.uri().path()) else {
            return self.inbound.jsonError(
                StatusCode::FORBIDDEN,
                "共享连接不能访问本机管理接口",
                acceptLang.as_deref(),
            );
        };

        if req.method() == Method::POST && normPath == "/api/mobilelink/pair" {
            return self.handleDirectPairRequest(req).await;
        }

        // 与旧 index.ts:261-269 完全一致的入口快拒。
        let heartbeat = req.method() == Method::GET && normPath == "/api/mobilelink/heartbeat";
        let readonlyAccount = req.method() == Method::GET
            && matches!(
                normPath.as_str(),
                "/api/desktop/account/status"
                    | "/api/desktop/account/me"
                    | "/api/desktop/account/entitlement"
            );
        let isDesktopPath =
            normPath == "/api/desktop" || normPath.starts_with("/api/desktop/");
        let isMobileLinkPath =
            normPath == "/api/mobilelink" || normPath.starts_with("/api/mobilelink/");
        if (!readonlyAccount && isDesktopPath) || (!heartbeat && isMobileLinkPath) {
            return self.inbound.jsonError(
                StatusCode::FORBIDDEN,
                "共享连接不能访问本机管理接口",
                acceptLang.as_deref(),
            );
        }

        let token = Zeroizing::new(
            req.headers()
                .get("x-coda-device-token")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_owned(),
        );
        let clientDeviceHeader = req
            .headers()
            .get("x-coda-client-id")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();

        // 设备令牌绝不透传给下游路由或 Bun。
        req.headers_mut().remove("x-coda-device-token");

        if !(32..=128).contains(&token.len()) {
            return self.inbound.jsonError(
                StatusCode::UNAUTHORIZED,
                "设备未配对或授权已撤销",
                acceptLang.as_deref(),
            );
        }

        let revokeBefore = self.revokeVersion.load(Ordering::SeqCst);
        let settings = self.settings.clone();
        let Ok(Ok((config, _))) =
            tokio::task::spawn_blocking(move || loadMobileLinkConfig(&settings)).await
        else {
            return self.inbound.jsonError(
                StatusCode::SERVICE_UNAVAILABLE,
                "服务暂时不可用，请稍后再试",
                acceptLang.as_deref(),
            );
        };

        let mut matchedDevice: Option<MobileLinkPairedDevice> = None;
        for item in &config.devices {
            if matchesTokenHash(token.as_str(), &item.tokenHash) && matchedDevice.is_none() {
                matchedDevice = Some(item.clone());
            }
        }
        drop(token);

        let Some(device) = matchedDevice else {
            return self.inbound.jsonError(
                StatusCode::UNAUTHORIZED,
                "设备未配对或授权已撤销",
                acceptLang.as_deref(),
            );
        };
        if !clientDeviceHeader.is_empty() && clientDeviceHeader != device.id {
            return self.inbound.jsonError(
                StatusCode::UNAUTHORIZED,
                "设备未配对或授权已撤销",
                acceptLang.as_deref(),
            );
        }

        // 给当前 TLS 连接打上设备标签，revoke 时立即断连；随后复核撤销版本号，消除校验与打标之间的竞态。
        connTags.tag(&device.id);
        if self.revokeVersion.load(Ordering::SeqCst) != revokeBefore {
            let recheckSettings = self.settings.clone();
            let deviceId = device.id.clone();
            let expectedHash = device.tokenHash.clone();
            let stillValid = tokio::task::spawn_blocking(move || {
                loadMobileLinkConfig(&recheckSettings).map(|(cfg, _)| {
                    cfg.devices
                        .iter()
                        .any(|d| d.id == deviceId && d.tokenHash == expectedHash)
                })
            })
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(false);
            if !stillValid {
                return self.inbound.jsonError(
                    StatusCode::UNAUTHORIZED,
                    "设备未配对或授权已撤销",
                    acceptLang.as_deref(),
                );
            }
        }

        let headerVersion = req
            .headers()
            .get("x-coda-app-version")
            .and_then(|v| v.to_str().ok())
            .filter(|v| isValidAppVersion(v))
            .map(str::to_owned);

        let nextVersion = {
            let mut st = self.state.lock();
            let prevSeenVersion = st
                .lastSeen
                .get(&device.id)
                .and_then(|s| s.appVersion.clone());
            let next = if heartbeat {
                headerVersion
            } else {
                headerVersion
                    .or(prevSeenVersion)
                    .or_else(|| device.appVersion.clone())
            };
            st.lastSeen.insert(
                device.id.clone(),
                LastSeenDevice {
                    at: nowMillis(),
                    appVersion: next.clone(),
                },
            );
            next
        };

        if let Some(ref v) = nextVersion
            && device.appVersion.as_deref() != Some(v.as_str())
        {
            let settings = self.settings.clone();
            let devId = device.id.clone();
            let ver = v.clone();
            tokio::task::spawn_blocking(move || {
                let _ = updateMobileLinkConfig(&settings, |cfg| {
                    let mut changed = false;
                    for d in &mut cfg.devices {
                        if d.id == devId && d.appVersion.as_deref() != Some(ver.as_str()) {
                            d.appVersion = Some(ver.clone());
                            changed = true;
                        }
                    }
                    Ok(((), changed))
                });
            });
        }

        self.inbound
            .dispatch(req, RequestSource::Paired(device.id))
            .await
    }

    // =========================================================================
    // 可信 LAN HTTPS 接力入站处理（对照 cloudRelay.ts:349-397）
    // =========================================================================

    async fn handleLanRelayInbound(self: &Arc<Self>, mut req: Request) -> Response {
        let acceptLang = req
            .headers()
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);

        let rejectWith = |status: StatusCode, msg: &str| {
            let mut resp = self.inbound.jsonError(status, msg, acceptLang.as_deref());
            resp.headers_mut()
                .insert(relayRejectHeader, HeaderValue::from_static("1"));
            resp
        };

        {
            let st = self.state.lock();
            if !st.relayRunning || !st.relayEnabled {
                return rejectWith(StatusCode::SERVICE_UNAVAILABLE, "这台电脑已关闭接力");
            }
        }

        // 异步检查 LAN TLS 证书临期轮换（不阻塞当前请求）。
        {
            let link = Arc::clone(self);
            tokio::spawn(async move {
                link.rotateRelayLanTlsIfNeeded().await;
            });
        }

        let targetDevice = req
            .headers()
            .get("x-coda-relay-device")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if targetDevice != self.localDeviceId() {
            return rejectWith(StatusCode::NOT_FOUND, "目标接力设备不匹配");
        }

        let authHeader = Zeroizing::new(
            req.headers()
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_owned(),
        );
        // SSO 令牌立即从请求头移除，绝不进入下游或 Bun。
        req.headers_mut().remove(header::AUTHORIZATION);

        let Some(token) = parseBearerToken(authHeader.as_str()) else {
            return rejectWith(StatusCode::UNAUTHORIZED, "缺少登录账号接力凭证");
        };
        let Some(ref account) = self.account else {
            return rejectWith(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试");
        };

        let isReadonly = matches!(
            *req.method(),
            Method::GET | Method::HEAD | Method::OPTIONS
        );
        let verified = match account.verifySameAccountToken(token, !isReadonly).await {
            Ok(v) => v,
            Err(err) => {
                let status =
                    StatusCode::from_u16(err.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
                let msg = if status.is_server_error() {
                    "服务暂时不可用，请稍后再试"
                } else {
                    err.message()
                };
                return rejectWith(status, msg);
            }
        };
        drop(authHeader);

        self.recordConnectedClient(req.headers(), "lan");

        let Some(normPath) = guard::normalizedPath(req.uri().path()) else {
            return rejectWith(StatusCode::FORBIDDEN, "共享连接不能访问本机管理接口");
        };
        if req.method() == Method::GET && normPath == "/api/cloud/relay/ping" {
            let settings = self.settings.clone();
            let devId = self.localDeviceId().to_owned();
            let cfg = tokio::task::spawn_blocking(move || loadCloudRelayConfig(&settings, &devId))
                .await
                .ok()
                .and_then(Result::ok);
            let (lanAddresses, _) = self.currentRelayLanSnapshot();
            let mut resp = (
                StatusCode::OK,
                Json(json!({
                    "code": 200,
                    "data": {
                        "deviceId": self.localDeviceId(),
                        "name": hostName(),
                        "appVersion": self.appVersion,
                        "primary": cfg.as_ref().is_some_and(|c| c.primaryWorkspace),
                        "primaryDirectory": cfg.map(|c| c.primaryDirectory).unwrap_or_default(),
                        "lanAddresses": lanAddresses,
                    }
                })),
            )
                .into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp.headers_mut().insert(
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_static("*"),
            );
            return resp;
        }

        let scope = format!("{}:{}", verified.tenant.asStr(), verified.userId);
        self.inbound
            .dispatch(req, RequestSource::Relay(scope))
            .await
    }

    // =========================================================================
    // 云端 RelayAgent 请求与控制帧处理（对照 cloudRelay.ts:246-282）
    // =========================================================================

    async fn handleCloudRelayInbound(&self, req: Request) -> Response {
        let acceptLang = req
            .headers()
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);

        {
            let st = self.state.lock();
            if !st.relayRunning || !st.relayEnabled {
                return self.inbound.jsonError(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "这台电脑已关闭接力",
                    acceptLang.as_deref(),
                );
            }
        }

        let Some(ref account) = self.account else {
            return self.inbound.jsonError(
                StatusCode::UNAUTHORIZED,
                "电脑端尚未登录账号，无法使用接力",
                acceptLang.as_deref(),
            );
        };
        let accountView = match account.currentAccount().await {
            Ok(v) if v.signedIn => v,
            _ => {
                return self.inbound.jsonError(
                    StatusCode::UNAUTHORIZED,
                    "电脑端尚未登录账号，无法使用接力",
                    acceptLang.as_deref(),
                );
            }
        };
        let (Some(tenant), Some(user)) = (accountView.tenant, accountView.user) else {
            return self.inbound.jsonError(
                StatusCode::UNAUTHORIZED,
                "电脑端尚未登录账号，无法使用接力",
                acceptLang.as_deref(),
            );
        };

        if req.method() == Method::GET && req.uri().path() == "/" {
            let hasRelayParam = url::form_urlencoded::parse(
                req.uri().query().unwrap_or_default().as_bytes(),
            )
            .any(|(k, v)| k == "relay" && v == "1");
            if !hasRelayParam {
                return (StatusCode::FOUND, [(header::LOCATION, "/?relay=1")]).into_response();
            }
        }

        self.recordConnectedClient(req.headers(), "cloud");
        let scope = format!("{}:{}", tenant.asStr(), user.id);
        self.inbound
            .dispatch(req, RequestSource::Relay(scope))
            .await
    }

    async fn handleRelayEvent(&self, event: RelayEvent) {
        match event {
            RelayEvent::Config { enabled } => {
                let settings = self.settings.clone();
                let devId = self.localDeviceId().to_owned();
                let primary =
                    tokio::task::spawn_blocking(move || loadCloudRelayConfig(&settings, &devId))
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .is_some_and(|c| c.primaryWorkspace);
                let mut st = self.state.lock();
                if st.relayRunning {
                    st.relayEnabled = enabled || primary;
                }
            }
            RelayEvent::PrimaryReplaced => {
                let _ = self
                    .updateCloudRelayConfig(None, Some(false), None)
                    .await;
            }
        }
    }
}

struct DirectInboundHandler {
    link: Arc<NativeLink>,
}

impl LanInboundHandler for DirectInboundHandler {
    fn handle(
        &self,
        request: Request,
        connTags: ConnectionTagHandle,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + '_>> {
        Box::pin(self.link.handleDirectInbound(request, connTags))
    }
}

struct LanRelayInboundHandler {
    link: Arc<NativeLink>,
}

impl LanInboundHandler for LanRelayInboundHandler {
    fn handle(
        &self,
        request: Request,
        _connTags: ConnectionTagHandle,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + '_>> {
        Box::pin(self.link.handleLanRelayInbound(request))
    }
}

struct CloudRelayHandler {
    link: Arc<NativeLink>,
}

impl RelayHandler for CloudRelayHandler {
    fn handle(
        &self,
        request: Request,
        _relayOrigin: String,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + '_>> {
        Box::pin(self.link.handleCloudRelayInbound(request))
    }

    fn onEvent(&self, event: RelayEvent) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(self.link.handleRelayEvent(event))
    }
}

struct ChangingResetGuard<'a> {
    link: &'a NativeLink,
}

impl Drop for ChangingResetGuard<'_> {
    fn drop(&mut self) {
        self.link.state.lock().changing = false;
    }
}

struct PairingBusyResetGuard<'a> {
    link: &'a NativeLink,
}

impl Drop for PairingBusyResetGuard<'_> {
    fn drop(&mut self) {
        self.link.state.lock().pairingBusy = false;
    }
}

enum PairError {
    Fail(Fail),
    RateLimited { retryAfterSecs: u64 },
}

impl From<Fail> for PairError {
    fn from(fail: Fail) -> Self {
        Self::Fail(fail)
    }
}

fn mapLanTlsError(err: LanTlsError) -> Fail {
    let status = StatusCode::from_u16(err.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    let message = if status.is_server_error() {
        "服务暂时不可用，请稍后再试".to_owned()
    } else {
        err.message().to_owned()
    };
    TurnError {
        status,
        message,
        code: Some(err.code().to_owned()),
    }
    .into()
}

fn stateSignature(
    enabled: bool,
    primary: bool,
    primaryDirectory: &str,
    lanAddresses: &[String],
    lanCertificate: &str,
) -> String {
    json!([enabled, primary, primaryDirectory, lanAddresses, lanCertificate]).to_string()
}

fn isExpiringSoonMs(notAfterMs: u64, rotateWindowSecs: u64) -> bool {
    let now = nowMillis();
    let windowMs = rotateWindowSecs.saturating_mul(1000);
    notAfterMs <= now.saturating_add(windowMs)
}

fn parseBearerToken(headerValue: &str) -> Option<&str> {
    if headerValue.len() > 16_400 {
        return None;
    }
    let token = headerValue.strip_prefix("Bearer ")?;
    if !(16..=16_384).contains(&token.len()) {
        return None;
    }
    if !token
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'-'))
    {
        return None;
    }
    Some(token)
}

fn percentDecodeLossy(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
