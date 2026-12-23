//! 桌面作为客户端连接另一台电脑的核心运行时（生命周期、状态快照、设备切换、心跳调度与断开）。
//!
//! 直连配对实现在 `direct.rs`，同账号接力实现在 `relay.rs`，设备列表与主工作区同步在 `sync.rs`，
//! 远端反向代理在 `proxy.rs`，配置与钥匙串持久化在 `store.rs`。
#![allow(non_snake_case, non_upper_case_globals)]

use super::store::{
    DirectRemoteConnection, RemoteConnection, connectionFile, directConnectionFile,
    isHttpsLanAddress, isSameOriginAddress, loadStoredConnections, removeDirectDeviceTokenQuietly,
    removeFileQuietly, writeJsonAtomic, writeRawTextAtomic,
};
use crate::{
    mcpServer::McpReconciler,
    routes::{
        Shell,
        mobileLink::{
            NativeLink,
            identity::{
                deriveDeterministicDeviceUuid, getUniqueDeviceId, hostName, listLanHttpsAddresses,
                nodePlatform,
            },
            pairing::isValidAppVersion,
            store::loadMobileLinkConfig,
        },
        settings::SettingsStore,
    },
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, PublishRelayClientInput},
    gateway::ExecutionDevice,
    lease::Leases,
};
use parking_lot::{Mutex as SyncMutex, RwLock};
use rustls::client::danger::ServerCertVerifier;
use serde_json::{Value, json};
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU16, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::Mutex as AsyncMutex, task::JoinHandle};
use tokio_util::sync::CancellationToken;
use url::{Host, Url};

const heartbeatInterval: Duration = Duration::from_secs(5);
const heartbeatStaleMs: u64 = 12_000;
pub(super) const onlineWindowMs: u64 = 30_000;
pub(super) const lanProbeCooldownMs: u64 = 8_000;

pub(crate) fn nowMillis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub(crate) struct ConnectFail {
    pub status: StatusCode,
    pub message: String,
}

impl ConnectFail {
    pub(crate) fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    pub(crate) fn bad(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    pub(crate) fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }

    pub(crate) fn badGateway(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, message)
    }

    pub(crate) fn unavailable(message: impl Into<String>) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, message)
    }
}

#[derive(Clone)]
pub(crate) struct ClientMeta {
    pub clientId: String,
    pub clientName: String,
    pub platform: &'static str,
    pub appVersion: String,
}

impl ClientMeta {
    pub(crate) fn appendRelayHeaders(&self, headers: &mut HeaderMap) {
        if let Ok(v) = HeaderValue::from_str(&self.clientId) {
            headers.insert(HeaderName::from_static("x-coda-client-id"), v);
        }
        let encodedName = percentEncodeUriComponent(&self.clientName);
        if let Ok(v) = HeaderValue::from_str(&encodedName) {
            headers.insert(HeaderName::from_static("x-coda-client-name"), v);
        }
        if let Ok(v) = HeaderValue::from_str(self.platform) {
            headers.insert(HeaderName::from_static("x-coda-client-platform"), v);
        }
        if let Ok(v) = HeaderValue::from_str(&self.appVersion) {
            headers.insert(HeaderName::from_static("x-coda-app-version"), v);
        }
    }
}

pub(crate) fn percentEncodeUriComponent(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for &b in raw.as_bytes() {
        let unreserved = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            );
        if unreserved {
            out.push(b as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

#[derive(Clone, Debug)]
pub(crate) struct LanProbeHit {
    pub url: String,
    pub name: Option<String>,
    pub appVersion: Option<String>,
    pub primary: Option<bool>,
    pub primaryDirectory: String,
    pub lanAddresses: Vec<String>,
}

pub struct RemoteClientConfig {
    pub dataDir: PathBuf,
    pub vaultProfile: String,
    pub appVersion: String,
    pub settings: Arc<SettingsStore>,
    pub account: Option<Arc<DesktopAccountAuthority>>,
    pub mobileLink: Option<Arc<NativeLink>>,
    pub device: Arc<RwLock<ExecutionDevice>>,
    pub shell: Arc<dyn Shell>,
    pub deviceName: Option<String>,
    pub deviceUniqueId: Option<String>,
    pub mobileRestart: bool,
    pub busyCheck: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
}

pub(crate) struct MutableClientState {
    pub active: Option<RemoteConnection>,
    pub savedDirect: Option<DirectRemoteConnection>,
    pub savedText: Option<String>,
    pub manualDisconnect: bool,
    pub remoteAppVersion: Option<String>,
    pub activeLanUrl: Option<String>,
    pub lastLanProbeFailedAt: u64,
    pub online: Option<bool>,
    pub lastSuccess: u64,
    pub changing: bool,
    pub committing: bool,
    pub syncingPrimary: bool,
    pub changeGeneration: u64,
    heartbeatCancel: Option<(u64, CancellationToken)>,
}

/// 公开入口端口确定时的回调。
pub type GatewayListener = Box<dyn Fn(u16) + Send + Sync>;

pub struct RemoteClient {
    pub(crate) dataDir: PathBuf,
    pub(crate) vaultProfile: String,
    pub(crate) localDeviceId: String,
    pub(crate) deviceName: Option<String>,
    pub(crate) appVersion: Option<String>,
    pub(crate) mobileRestart: bool,
    pub(crate) busyCheck: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    pub(crate) settings: Arc<SettingsStore>,
    pub(crate) account: Option<Arc<DesktopAccountAuthority>>,
    pub(crate) mobileLink: Option<Arc<NativeLink>>,
    pub(crate) device: Arc<RwLock<ExecutionDevice>>,
    mcpServer: OnceLock<McpReconciler>,
    shell: Arc<dyn Shell>,
    a2aShutdown: OnceLock<Arc<dyn Fn() + Send + Sync>>,
    pub(crate) caVerifier: Arc<dyn ServerCertVerifier>,
    localGatewayPort: AtomicU16,
    gatewayListeners: SyncMutex<Vec<GatewayListener>>,
    pub(crate) state: SyncMutex<MutableClientState>,
    pub(super) commitLock: AsyncMutex<()>,
    pub(super) activeLanProbeLock: AsyncMutex<()>,
    heartbeatTask: SyncMutex<Option<JoinHandle<()>>>,
}

impl RemoteClient {
    /// 启动时加载并恢复已保存的客户端连接配置；若存在有效远端连接，将 `device` 置为 `ExecutionDevice::Remote`。
    pub fn open(config: RemoteClientConfig) -> io::Result<Arc<Self>> {
        let caVerifier: Arc<dyn ServerCertVerifier> = Arc::new(
            rustls_platform_verifier::Verifier::new(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .map_err(|_| io::Error::other("无法初始化系统 TLS 证书校验器"))?,
        );
        let localDeviceId = if let Some(ref link) = config.mobileLink {
            link.localDeviceId().to_owned()
        } else if let Some(rawId) = config
            .deviceUniqueId
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            deriveDeterministicDeviceUuid(&format!("env:{rawId}"))
        } else {
            getUniqueDeviceId(&config.dataDir)
        };
        let loaded = loadStoredConnections(&config.dataDir, &config.vaultProfile, &localDeviceId);
        let isRemote = loaded.active.is_some();
        *config.device.write() = if isRemote {
            ExecutionDevice::Remote
        } else {
            ExecutionDevice::Local
        };
        let remoteAppVersion = loaded
            .active
            .as_ref()
            .and_then(|c| c.appVersion().map(str::to_owned));
        let appVersion = isValidAppVersion(&config.appVersion).then_some(config.appVersion);
        let deviceName = config
            .deviceName
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        Ok(Arc::new(Self {
            dataDir: config.dataDir,
            vaultProfile: config.vaultProfile,
            localDeviceId,
            deviceName,
            appVersion,
            mobileRestart: config.mobileRestart,
            busyCheck: config.busyCheck,
            settings: config.settings,
            account: config.account,
            mobileLink: config.mobileLink,
            device: config.device,
            mcpServer: OnceLock::new(),
            shell: config.shell,
            a2aShutdown: OnceLock::new(),
            caVerifier,
            localGatewayPort: AtomicU16::new(0),
            gatewayListeners: SyncMutex::new(Vec::new()),
            state: SyncMutex::new(MutableClientState {
                active: loaded.active,
                savedDirect: loaded.savedDirect,
                savedText: loaded.savedText,
                manualDisconnect: loaded.manualDisconnect,
                remoteAppVersion,
                activeLanUrl: None,
                lastLanProbeFailedAt: 0,
                online: None,
                lastSuccess: 0,
                changing: false,
                committing: false,
                syncingPrimary: false,
                changeGeneration: 0,
                heartbeatCancel: None,
            }),
            commitLock: AsyncMutex::new(()),
            activeLanProbeLock: AsyncMutex::new(()),
            heartbeatTask: SyncMutex::new(None),
        }))
    }

    pub fn setLocalGatewayPort(&self, port: u16) {
        let listeners = self.gatewayListeners.lock();
        self.localGatewayPort.store(port, Ordering::Release);
        for listener in listeners.iter() {
            listener(port);
        }
    }

    /// 公开入口端口确定时回调（远程工具包据此写运行信息文件）；端口已确定时立即回调一次。
    pub fn onLocalGatewayPort(&self, listener: GatewayListener) {
        let mut listeners = self.gatewayListeners.lock();
        let port = self.localGatewayPort();
        if port != 0 {
            listener(port);
        }
        listeners.push(listener);
    }

    pub(crate) fn clearGatewayListeners(&self) {
        self.gatewayListeners.lock().clear();
    }

    /// 本机公开入口端口（尚未启动为 0）；远程工具包给 ACP 注入的 stdio 桥据此连回 `/mcp`。
    pub fn localGatewayPort(&self) -> u16 {
        self.localGatewayPort.load(Ordering::Acquire)
    }

    pub fn setMcpServer(&self, mcp: McpReconciler) {
        let _ = self.mcpServer.set(mcp);
    }

    pub fn setA2aShutdown(&self, shutdown: Arc<dyn Fn() + Send + Sync>) {
        let _ = self.a2aShutdown.set(shutdown);
    }

    pub fn isRemote(&self) -> bool {
        self.state.lock().active.is_some()
    }

    pub fn isSwitching(&self) -> bool {
        let st = self.state.lock();
        st.changing || st.committing || st.syncingPrimary
    }

    pub(crate) fn restartValue(&self) -> &'static str {
        if self.mobileRestart {
            "mobile"
        } else {
            "reload"
        }
    }

    pub fn startHeartbeat(self: &Arc<Self>, runtime: &tokio::runtime::Handle) {
        let mut slot = self.heartbeatTask.lock();
        if let Some(old) = slot.take() {
            old.abort();
        }
        let weak = Arc::downgrade(self);
        let initialRemote = self.isRemote();
        let initialSelf = Arc::clone(self);
        *slot = Some(runtime.spawn(async move {
            if initialRemote {
                initialSelf.refreshConnection().await;
            }
            drop(initialSelf);
            let mut ticker = tokio::time::interval(heartbeatInterval);
            ticker.tick().await;
            loop {
                ticker.tick().await;
                let Some(client) = weak.upgrade() else {
                    break;
                };
                if client.isRemote() {
                    client.refreshConnection().await;
                }
            }
        }));
    }

    pub fn shutdown(&self) {
        self.clearGatewayListeners();
        if let Some(task) = self.heartbeatTask.lock().take() {
            task.abort();
        }
        if let Some((_, cancel)) = self.state.lock().heartbeatCancel.take() {
            cancel.cancel();
        }
    }

    pub(crate) async fn onAccountChanged(&self, mobile: bool) {
        let generation = {
            let mut st = self.state.lock();
            st.activeLanUrl = None;
            st.lastLanProbeFailedAt = 0;
            if !matches!(st.active, Some(RemoteConnection::Relay(_))) {
                return;
            }
            st.online = None;
            if let Some((_, cancel)) = st.heartbeatCancel.take() {
                cancel.cancel();
            }
            if !mobile || st.changing || st.committing {
                return;
            }
            st.changeGeneration = st.changeGeneration.wrapping_add(1);
            st.changeGeneration
        };
        // 旧接力目标会挡住新账号的自动连接。切号不算手动断开，也不覆盖随后选定的设备。
        let _ = self.saveConnection(None, false, generation).await;
    }

    pub(crate) fn clientMeta(&self) -> ClientMeta {
        let rawName = self
            .deviceName
            .clone()
            .unwrap_or_else(|| format!("Coda Bot {}", hostName()));
        let trimmed = rawName.trim();
        let clientName: String = if trimmed.is_empty() {
            "Coda Bot".to_owned()
        } else {
            trimmed.chars().take(100).collect()
        };
        ClientMeta {
            clientId: self.localDeviceId.clone(),
            clientName,
            platform: nodePlatform(),
            appVersion: self.appVersion.clone().unwrap_or_default(),
        }
    }

    pub(crate) fn publishClientPresence(&self) {
        let Some(account) = self.account.clone() else {
            return;
        };
        let meta = self.clientMeta();
        let (connectedDeviceId, connectedDeviceName, transport) = {
            let st = self.state.lock();
            match &st.active {
                Some(RemoteConnection::Relay(r)) => (
                    Some(r.deviceId.clone()),
                    Some(r.name.clone()),
                    if st.activeLanUrl.is_some() {
                        "lan"
                    } else {
                        "relay"
                    },
                ),
                _ => (None, None, "none"),
            }
        };
        tokio::spawn(async move {
            let _ = account
                .publishRelayClientMetadata(
                    PublishRelayClientInput {
                        clientId: meta.clientId,
                        name: meta.clientName,
                        platform: Some(meta.platform.to_owned()),
                        appVersion: Some(meta.appVersion),
                        connectedDeviceId,
                        connectedDeviceName,
                        transport: Some(transport.to_owned()),
                    },
                    false,
                )
                .await;
        });
    }

    pub(crate) fn validateTarget(&self, rawUrl: &str) -> Result<(), ConnectFail> {
        let target = Url::parse(rawUrl).map_err(|_| ConnectFail::bad("连接地址无效"))?;
        let targetOrigin = target.origin().ascii_serialization();
        let targetPort = target.port_or_known_default().unwrap_or(443);
        let isUnspecified = match target.host() {
            Some(Host::Ipv4(ip)) => ip.is_unspecified(),
            Some(Host::Ipv6(ip)) => ip.is_unspecified(),
            _ => false,
        };
        if isUnspecified {
            return Err(ConnectFail::bad("不能连接当前设备自己的服务地址"));
        }
        let isLocalHost = match target.host() {
            Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
            Some(Host::Ipv4(ip)) => ip.octets()[0] == 127,
            Some(Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
            None => false,
        };

        let mobileConfig = loadMobileLinkConfig(&self.settings)
            .map(|(cfg, _)| cfg)
            .unwrap_or_default();
        let sharingAddresses = listLanHttpsAddresses(mobileConfig.port);
        let gatewayPort = self.localGatewayPort.load(Ordering::Acquire);

        let matchesSharingAddress = sharingAddresses
            .iter()
            .any(|addr| isSameOriginAddress(addr, &targetOrigin));
        let matchesPublic = !mobileConfig.publicUrl.is_empty()
            && isSameOriginAddress(&mobileConfig.publicUrl, &targetOrigin);
        let matchesLocalPort = isLocalHost
            && (targetPort == mobileConfig.port || (gatewayPort != 0 && targetPort == gatewayPort));

        if matchesSharingAddress || matchesPublic || matchesLocalPort {
            return Err(ConnectFail::bad("不能连接当前设备自己的服务地址"));
        }
        Ok(())
    }

    pub(crate) fn statusPayload(&self) -> Value {
        let st = self.state.lock();
        let pairedConnection = st
            .savedDirect
            .as_ref()
            .map_or(Value::Null, DirectRemoteConnection::pairedSummary);
        match &st.active {
            Some(RemoteConnection::Relay(r)) => {
                let online = match st.online {
                    Some(true) => Some(nowMillis().saturating_sub(st.lastSuccess) < onlineWindowMs),
                    other => other,
                };
                let url = st.activeLanUrl.as_deref().unwrap_or(r.url.as_str());
                let mut out = json!({
                    "mode": "remote",
                    "kind": "relay",
                    "transport": if st.activeLanUrl.is_some() { "lan" } else { "relay" },
                    "deviceId": r.deviceId,
                    "name": r.name,
                    "url": url,
                    "primary": r.primary,
                    "primaryDirectory": r.primaryDirectory,
                    "lanAddresses": r.lanAddresses,
                    "online": online,
                    "pairedConnection": pairedConnection,
                    "allowCustomModels": false,
                });
                if let Some(ref v) = self.appVersion {
                    out["appVersion"] = json!(v);
                }
                if let Some(ref rv) = st.remoteAppVersion {
                    out["remoteAppVersion"] = json!(rv);
                }
                out
            }
            Some(RemoteConnection::Direct(d)) => {
                let online = match st.online {
                    Some(true) => Some(nowMillis().saturating_sub(st.lastSuccess) < onlineWindowMs),
                    other => other,
                };
                let mut out = json!({
                    "mode": "remote",
                    "kind": "direct",
                    "transport": "direct",
                    "deviceId": d.deviceId,
                    "name": d.name,
                    "url": d.url,
                    "online": online,
                    "pairedConnection": pairedConnection,
                    "allowCustomModels": true,
                });
                if let Some(ref v) = self.appVersion {
                    out["appVersion"] = json!(v);
                }
                if let Some(ref rv) = st.remoteAppVersion {
                    out["remoteAppVersion"] = json!(rv);
                }
                out
            }
            None => {
                let mut out = json!({
                    "mode": "local",
                    "manualDisconnect": st.manualDisconnect,
                    "pairedConnection": pairedConnection,
                    "allowCustomModels": true,
                });
                if let Some(ref v) = self.appVersion {
                    out["appVersion"] = json!(v);
                }
                out
            }
        }
    }

    pub(crate) async fn refreshConnection(&self) {
        let (current, cancel, startedAt) = {
            let mut st = self.state.lock();
            let Some(active) = st.active.clone() else {
                return;
            };
            let now = nowMillis();
            if let Some((prevStarted, ref prevCancel)) = st.heartbeatCancel {
                if now.saturating_sub(prevStarted) < heartbeatStaleMs {
                    return;
                }
                prevCancel.cancel();
            }
            let cancel = CancellationToken::new();
            st.heartbeatCancel = Some((now, cancel.clone()));
            (active, cancel, now)
        };

        let _cleanup = HeartbeatCleanupGuard {
            client: self,
            startedAt,
        };

        match current {
            RemoteConnection::Direct(target) => {
                self.refreshDirectConnection(target, &cancel).await;
            }
            RemoteConnection::Relay(target) => {
                self.refreshRelayConnection(target, &cancel).await;
            }
        }
    }

    pub(super) async fn saveConnection(
        &self,
        value: Option<RemoteConnection>,
        nextManualDisconnect: bool,
        expectedGeneration: u64,
    ) -> Result<bool, ConnectFail> {
        let _commitGuard = self.commitLock.lock().await;
        let (previousText, oldActiveHandle, oldSavedHandle) = {
            let mut st = self.state.lock();
            if st.changeGeneration != expectedGeneration {
                return Ok(false);
            }
            st.committing = true;
            let oldActive = match &st.active {
                Some(RemoteConnection::Direct(d)) => Some(d.deviceTokenHandle.clone()),
                _ => None,
            };
            let oldSaved = st
                .savedDirect
                .as_ref()
                .map(|d| d.deviceTokenHandle.clone());
            (st.savedText.clone(), oldActive, oldSaved)
        };
        let _resetCommit = CommittingResetGuard { client: self };

        if let Some(ref target) = value {
            self.validateTarget(target.url())?;
        }

        let nextDiskValue = match &value {
            Some(conn) => Some(conn.toDiskValue()),
            None if nextManualDisconnect => Some(json!({
                "mode": "local",
                "manualDisconnect": true,
            })),
            None => None,
        };
        let nextDirectValue = match &value {
            Some(RemoteConnection::Direct(d)) => Some(d.toDiskValue()),
            _ => None,
        };

        let dataDir = self.dataDir.clone();
        let nextDiskClone = nextDiskValue.clone();
        let nextText = tokio::task::spawn_blocking(move || -> Result<Option<String>, ConnectFail> {
            match nextDiskClone {
                Some(ref val) => Ok(Some(
                    writeJsonAtomic(&dataDir, connectionFile, val)
                        .map_err(|_| ConnectFail::unavailable("保存设备连接配置失败"))?,
                )),
                None => {
                    removeFileQuietly(&dataDir, connectionFile);
                    Ok(None)
                }
            }
        })
        .await
        .map_err(|_| ConnectFail::unavailable("服务暂时不可用，请稍后再试"))??;

        let toRemote = value.is_some();
        let previousDevice = *self.device.read();
        *self.device.write() = ExecutionDevice::Switching;

        if toRemote {
            if let Some(ref link) = self.mobileLink {
                link.suspendRuntime().await;
            }
            if let Some(mcp) = self.mcpServer.get() {
                mcp.reconcile().await;
            }
            if let Some(shutdownA2a) = self.a2aShutdown.get() {
                shutdownA2a();
            }
            Leases::releaseAll();

            if let Some(directVal) = nextDirectValue {
                let directDir = self.dataDir.clone();
                if let Err(err) = tokio::task::spawn_blocking(move || {
                    writeJsonAtomic(&directDir, directConnectionFile, &directVal)
                })
                .await
                .map_err(|_| ConnectFail::unavailable("服务暂时不可用，请稍后再试"))
                .and_then(|res| {
                    res.map_err(|_| ConnectFail::unavailable("保存设备连接配置失败"))
                }) {
                    let rollbackDir = self.dataDir.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Some(prev) = previousText {
                            let _ = writeRawTextAtomic(&rollbackDir, connectionFile, &prev);
                        } else {
                            removeFileQuietly(&rollbackDir, connectionFile);
                        }
                    })
                    .await;
                    *self.device.write() = previousDevice;
                    if previousDevice == ExecutionDevice::Local {
                        if let Some(ref link) = self.mobileLink {
                            link.startRuntime().await;
                        }
                        if let Some(mcp) = self.mcpServer.get() {
                            mcp.reconcile().await;
                        }
                    }
                    return Err(err);
                }
            }
        }

        // 先更新内存中的 active 等全部连接状态，再切换 ExecutionDevice，消除 Remote/active 空窗期。
        let (newActiveHandle, newSavedHandle) = {
            let mut st = self.state.lock();
            if let Some(RemoteConnection::Direct(ref d)) = value {
                st.savedDirect = Some(d.clone());
            }
            st.savedText = nextText;
            st.manualDisconnect = value.is_none() && nextManualDisconnect;
            if let Some((_, cancel)) = st.heartbeatCancel.take() {
                cancel.cancel();
            }
            st.remoteAppVersion = value
                .as_ref()
                .and_then(|v| v.appVersion().map(str::to_owned));
            st.active = value;
            st.activeLanUrl = None;
            st.lastLanProbeFailedAt = 0;
            st.online = None;
            st.lastSuccess = 0;
            let activeH = match &st.active {
                Some(RemoteConnection::Direct(d)) => Some(d.deviceTokenHandle.clone()),
                _ => None,
            };
            let savedH = st
                .savedDirect
                .as_ref()
                .map(|d| d.deviceTokenHandle.clone());
            (activeH, savedH)
        };

        if toRemote {
            *self.device.write() = ExecutionDevice::Remote;
            self.shell.setRemoteMode(true);
        } else {
            *self.device.write() = ExecutionDevice::Local;
            self.shell.setRemoteMode(false);
            if let Some(ref link) = self.mobileLink {
                link.startRuntime().await;
            }
            if let Some(mcp) = self.mcpServer.get() {
                mcp.reconcile().await;
            }
        }

        let vaultProfile = self.vaultProfile.clone();
        let mut staleHandles = Vec::new();
        for old in [oldActiveHandle, oldSavedHandle].into_iter().flatten() {
            let stillUsed = newActiveHandle.as_deref() == Some(old.as_str())
                || newSavedHandle.as_deref() == Some(old.as_str());
            if !stillUsed && !staleHandles.contains(&old) {
                staleHandles.push(old);
            }
        }
        if !staleHandles.is_empty() {
            tokio::task::spawn_blocking(move || {
                for handle in staleHandles {
                    removeDirectDeviceTokenQuietly(&vaultProfile, &handle);
                }
            });
        }

        self.publishClientPresence();
        Ok(true)
    }

    pub(super) fn beginManualChange(&self) -> Result<(u64, ChangingResetGuard<'_>), ConnectFail> {
        let mut st = self.state.lock();
        if st.changing || st.committing {
            return Err(ConnectFail::conflict("正在切换连接，请稍候"));
        }
        st.changing = true;
        st.changeGeneration = st.changeGeneration.wrapping_add(1);
        let generation = st.changeGeneration;
        Ok((generation, ChangingResetGuard { client: self }))
    }

    pub(crate) async fn disconnect(&self, clearSavedDirect: bool) -> Result<Value, ConnectFail> {
        let (myGen, _guard) = self.beginManualChange()?;
        if clearSavedDirect {
            let clearedHandle = {
                let mut st = self.state.lock();
                st.savedDirect.take().map(|d| d.deviceTokenHandle)
            };
            let dataDir = self.dataDir.clone();
            let vaultProfile = self.vaultProfile.clone();
            let activeHandle = match &self.state.lock().active {
                Some(RemoteConnection::Direct(d)) => Some(d.deviceTokenHandle.clone()),
                _ => None,
            };
            tokio::task::spawn_blocking(move || {
                removeFileQuietly(&dataDir, directConnectionFile);
                if let Some(h) = clearedHandle
                    && activeHandle.as_deref() != Some(h.as_str())
                {
                    removeDirectDeviceTokenQuietly(&vaultProfile, &h);
                }
            })
            .await
            .map_err(|_| ConnectFail::unavailable("服务暂时不可用，请稍后再试"))?;
        }
        let committed = self.saveConnection(None, true, myGen).await?;
        if !committed {
            return Err(ConnectFail::conflict("正在切换连接，请稍候"));
        }
        Ok(json!({
            "mode": "local",
            "restart": self.restartValue(),
        }))
    }

    pub(crate) fn markProxySuccess(&self, lanUrl: Option<&str>) {
        let mut st = self.state.lock();
        if let Some(url) = lanUrl
            && isHttpsLanAddress(url)
        {
            st.activeLanUrl = Some(url.to_owned());
        }
        st.online = Some(true);
        st.lastSuccess = nowMillis();
    }

    pub(crate) fn clearActiveLanUrl(&self) {
        self.state.lock().activeLanUrl = None;
    }

    pub(crate) fn shouldWaitInitialLanProbe(&self) -> bool {
        self.state.lock().lastLanProbeFailedAt == 0
    }
}

pub(super) struct ChangingResetGuard<'a> {
    client: &'a RemoteClient,
}

impl Drop for ChangingResetGuard<'_> {
    fn drop(&mut self) {
        self.client.state.lock().changing = false;
    }
}

struct CommittingResetGuard<'a> {
    client: &'a RemoteClient,
}

impl Drop for CommittingResetGuard<'_> {
    fn drop(&mut self) {
        self.client.state.lock().committing = false;
    }
}

pub(super) struct SyncingResetGuard<'a> {
    pub(super) client: &'a RemoteClient,
}

impl Drop for SyncingResetGuard<'_> {
    fn drop(&mut self) {
        self.client.state.lock().syncingPrimary = false;
    }
}

struct HeartbeatCleanupGuard<'a> {
    client: &'a RemoteClient,
    startedAt: u64,
}

impl Drop for HeartbeatCleanupGuard<'_> {
    fn drop(&mut self) {
        let mut st = self.client.state.lock();
        if st
            .heartbeatCancel
            .as_ref()
            .is_some_and(|(ts, _)| *ts == self.startedAt)
        {
            st.heartbeatCancel = None;
        }
    }
}

pub(crate) fn formatHostHeader(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    match url.port() {
        Some(port) => Some(format!("{host}:{port}")),
        None => Some(host.to_owned()),
    }
}
