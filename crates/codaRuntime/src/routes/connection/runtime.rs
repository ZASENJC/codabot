//! 桌面作为客户端连接另一台电脑的核心运行时（直连配对 + 同账号接力 + 心跳 + 主工作区同步）。
//!
//! 职责对照旧版 `apps/desktop/server/src/remoteConnection.ts` 与 `apps/desktop/shell/src/connection.ts`：
//! - 启动时从 `mobileConnection.json` / `directConnection.json` 与 OS 钥匙串恢复连接状态并初始化 `ExecutionDevice`；
//! - 支持二维码 v2 配对、12 位通道绑定手工配对、已保存配对恢复、同账号接力连接与 `syncPrimary` 自动同步；
//! - 切换连接时串行落盘并挂起/恢复本机 `NativeLink`、对外 MCP 监听、A2A 任务与工作区租约；
//! - 维护 5 秒后台心跳与局域网自适应探测（LAN 优先、失败自动切云端中继）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::store::{
    DirectRemoteConnection, RelayRemoteConnection, RemoteConnection, bindDirectDeviceToken,
    buildLanCandidates, connectionFile, directConnectionFile, filterHttpsLanAddresses,
    filterHttpsLanAddressesFromJson, isHttpsLanAddress, isSameOriginAddress, isValidDeviceToken,
    loadStoredConnections, normalizeLanCertificatePem, readAppVersion, readUuid, relayServerUrl,
    removeDirectDeviceTokenQuietly, removeFileQuietly, serverUrl, writeJsonAtomic,
    writeRawTextAtomic,
};
use crate::{
    mcpServer::McpReconciler,
    routes::{
        Shell,
        mobileLink::{
            NativeLink,
            identity::{getUniqueDeviceId, hostName, isValidDeviceUuid, listLanHttpsAddresses, nodePlatform},
            pairing::{
                certificatePairingBinding, constantTimeEq, deriveManualPairingProofs,
                hostnamePairingBinding, isTwelveDigits, normalizeFingerprintHex, randomBase64Url24,
            },
            store::{loadCloudRelayConfig, loadMobileLinkConfig},
        },
        settings::SettingsStore,
    },
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use bytes::Bytes;
use coda_core::{
    desktopAccount::{
        DesktopAccountAuthority, DesktopAccountSnapshot, PublishRelayClientInput, RelayDeviceItem,
        RelayDevicesResult, sameAccountSnapshot,
    },
    gateway::ExecutionDevice,
    lanTls::{
        cert::normalizeFingerprint256,
        client::{
            DirectTlsInspection, OutboundTlsTarget, ProxyRequestBody, inspectDirectTlsEndpoint,
            readHyperBodyLimited, sendHttpsRequest,
        },
    },
    lease::Leases,
};
use parking_lot::{Mutex as SyncMutex, RwLock};
use rustls::client::danger::ServerCertVerifier;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU16, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::Mutex as AsyncMutex,
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;
use url::{Host, Url};
use zeroize::Zeroizing;

const heartbeatInterval: Duration = Duration::from_secs(5);
const heartbeatStaleMs: u64 = 12_000;
const onlineWindowMs: u64 = 30_000;
const lanProbeCooldownMs: u64 = 8_000;
const lanProbeTimeout: Duration = Duration::from_millis(1200);
const directHeartbeatTimeout: Duration = Duration::from_secs(3);
const directProbeTimeout: Duration = Duration::from_millis(2500);
const directInspectTimeout: Duration = Duration::from_secs(5);
const directPairTimeout: Duration = Duration::from_secs(15);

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
    pub mcpServer: Option<McpReconciler>,
    pub shell: Arc<dyn Shell>,
    pub a2aShutdown: Arc<dyn Fn() + Send + Sync>,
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

pub struct RemoteClient {
    pub(crate) dataDir: PathBuf,
    pub(crate) vaultProfile: String,
    pub(crate) localDeviceId: String,
    pub(crate) appVersion: Option<String>,
    pub(crate) settings: Arc<SettingsStore>,
    pub(crate) account: Option<Arc<DesktopAccountAuthority>>,
    pub(crate) mobileLink: Option<Arc<NativeLink>>,
    pub(crate) device: Arc<RwLock<ExecutionDevice>>,
    mcpServer: Option<McpReconciler>,
    shell: Arc<dyn Shell>,
    a2aShutdown: Arc<dyn Fn() + Send + Sync>,
    pub(crate) caVerifier: Arc<dyn ServerCertVerifier>,
    localGatewayPort: AtomicU16,
    pub(crate) state: SyncMutex<MutableClientState>,
    commitLock: AsyncMutex<()>,
    activeLanProbeLock: AsyncMutex<()>,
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
        let localDeviceId = config
            .mobileLink
            .as_ref()
            .map(|link| link.localDeviceId().to_owned())
            .unwrap_or_else(|| getUniqueDeviceId(&config.dataDir));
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
        let appVersion =
            crate::routes::mobileLink::pairing::isValidAppVersion(&config.appVersion)
                .then_some(config.appVersion);

        Ok(Arc::new(Self {
            dataDir: config.dataDir,
            vaultProfile: config.vaultProfile,
            localDeviceId,
            appVersion,
            settings: config.settings,
            account: config.account,
            mobileLink: config.mobileLink,
            device: config.device,
            mcpServer: config.mcpServer,
            shell: config.shell,
            a2aShutdown: config.a2aShutdown,
            caVerifier,
            localGatewayPort: AtomicU16::new(0),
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
        self.localGatewayPort.store(port, Ordering::Release);
    }

    pub fn isRemote(&self) -> bool {
        self.state.lock().active.is_some()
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
        if let Some(task) = self.heartbeatTask.lock().take() {
            task.abort();
        }
        if let Some((_, cancel)) = self.state.lock().heartbeatCancel.take() {
            cancel.cancel();
        }
    }

    pub fn onAccountChanged(&self) {
        let mut st = self.state.lock();
        st.activeLanUrl = None;
        st.lastLanProbeFailedAt = 0;
        if matches!(st.active, Some(RemoteConnection::Relay(_))) {
            st.online = None;
            if let Some((_, cancel)) = st.heartbeatCancel.take() {
                cancel.cancel();
            }
        }
    }

    pub(crate) fn clientMeta(&self) -> ClientMeta {
        let rawName = format!("Coda Bot {}", hostName());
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
                let url = st
                    .activeLanUrl
                    .as_deref()
                    .unwrap_or(r.url.as_str());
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

    pub(crate) async fn devicesPayload(&self) -> Value {
        self.publishClientPresence();
        let settings = self.settings.clone();
        let devId = self.localDeviceId.clone();
        let relayCfg = tokio::task::spawn_blocking(move || loadCloudRelayConfig(&settings, &devId))
            .await
            .ok()
            .and_then(Result::ok);
        let localPrimary = relayCfg.as_ref().is_some_and(|c| c.primaryWorkspace);
        let localPrimaryDirectory = relayCfg
            .as_ref()
            .map(|c| c.primaryDirectory.clone())
            .unwrap_or_default();
        let relayStatus = match &self.mobileLink {
            Some(link) => link.cloudRelayStatus().await.ok(),
            None => None,
        };
        let deviceName = relayStatus
            .as_ref()
            .and_then(|v| v.get("deviceName"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(hostName);
        let lanAddresses = relayStatus
            .as_ref()
            .and_then(|v| v.get("lanAddresses"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let relayConnected = relayStatus
            .as_ref()
            .and_then(|v| v.get("connected"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let relayEnabled = relayStatus
            .as_ref()
            .and_then(|v| v.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let pairedConnection = self
            .state
            .lock()
            .savedDirect
            .as_ref()
            .map_or(Value::Null, DirectRemoteConnection::pairedSummary);

        let listedResult = match &self.account {
            Some(account) => {
                account
                    .listRelayDevices(Some(self.localDeviceId.as_str()), None)
                    .await
            }
            None => Ok(RelayDevicesResult {
                account: None,
                signedIn: false,
                tenant: None,
                user: None,
                selfDevice: None,
                devices: Vec::new(),
                clients: Vec::new(),
            }),
        };

        let mut listed = match listedResult {
            Ok(res) => res,
            Err(err) => {
                let current = match &self.account {
                    Some(account) => account.currentAccount().await.ok(),
                    None => None,
                };
                let mut payload = json!({
                    "signedIn": current.as_ref().is_some_and(|c| c.signedIn),
                    "tenant": current.as_ref().and_then(|c| c.tenant.map(|t| t.asStr())),
                    "localDeviceId": self.localDeviceId,
                    "localPrimary": localPrimary,
                    "localPrimaryDirectory": localPrimaryDirectory,
                    "pairedConnection": pairedConnection,
                    "devices": [],
                    "clients": [],
                    "error": if err.status() >= 500 {
                        "服务暂时不可用，请稍后再试"
                    } else {
                        err.message()
                    },
                });
                if let Some(u) = current
                    .and_then(|c| c.user)
                    .and_then(|u| serde_json::to_value(u).ok())
                {
                    payload["user"] = u;
                }
                return payload;
            }
        };

        if listed.signedIn && !listed.devices.is_empty() {
            self.enrichDevicesWithLanProbe(&mut listed).await;
        }

        let mut clientMap: HashMap<String, Value> = HashMap::new();
        for client in &listed.clients {
            if client.id != self.localDeviceId
                && let Ok(val) = serde_json::to_value(client)
            {
                clientMap.insert(client.id.clone(), val);
            }
        }
        if let Some(lanClients) = relayStatus
            .as_ref()
            .and_then(|v| v.get("clients"))
            .and_then(Value::as_array)
        {
            for item in lanClients {
                let Some(id) = item.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if id == self.localDeviceId {
                    continue;
                }
                let channel = item
                    .get("channel")
                    .and_then(Value::as_str)
                    .unwrap_or("relay");
                clientMap.insert(
                    id.to_owned(),
                    json!({
                        "id": id,
                        "clientId": id,
                        "name": item.get("name").and_then(Value::as_str).unwrap_or(""),
                        "platform": item.get("platform").and_then(Value::as_str).unwrap_or(""),
                        "appVersion": item.get("appVersion").and_then(Value::as_str).unwrap_or(""),
                        "online": true,
                        "connectedDeviceId": self.localDeviceId,
                        "connectedDeviceName": deviceName,
                        "transport": if channel == "lan" { "lan" } else { "relay" },
                        "lastSeenAt": item.get("lastSeenAt").and_then(Value::as_u64).unwrap_or_else(nowMillis),
                    }),
                );
            }
        }

        let now = nowMillis();
        let mut selfDevice = listed
            .selfDevice
            .as_ref()
            .and_then(|d| serde_json::to_value(d).ok())
            .unwrap_or_else(|| {
                json!({
                    "deviceId": self.localDeviceId,
                    "name": deviceName,
                    "platform": nodePlatform(),
                    "appVersion": self.appVersion.clone().unwrap_or_default(),
                    "online": relayConnected || !lanAddresses.is_empty(),
                    "enabled": relayEnabled || localPrimary,
                    "primary": localPrimary,
                    "primaryDirectory": localPrimaryDirectory,
                    "lanAddresses": lanAddresses,
                    "connectedAt": now,
                    "lastSeenAt": now,
                })
            });
        if let Some(obj) = selfDevice.as_object_mut() {
            if !lanAddresses.is_empty() {
                obj.insert("lanAddresses".into(), Value::Array(lanAddresses));
                obj.insert("online".into(), Value::Bool(true));
            }
            if localPrimary {
                obj.insert("primary".into(), Value::Bool(true));
            }
            if !localPrimaryDirectory.is_empty() {
                obj.insert("primaryDirectory".into(), json!(localPrimaryDirectory));
            }
            if relayConnected {
                obj.insert("online".into(), Value::Bool(true));
            }
            if relayEnabled || localPrimary {
                obj.insert("enabled".into(), Value::Bool(true));
            }
        }

        let mut clients: Vec<Value> = clientMap.into_values().collect();
        clients.sort_by(|a, b| {
            let oa = a.get("online").and_then(Value::as_bool).unwrap_or(false);
            let ob = b.get("online").and_then(Value::as_bool).unwrap_or(false);
            ob.cmp(&oa).then_with(|| {
                let ta = a.get("lastSeenAt").and_then(Value::as_u64).unwrap_or(0);
                let tb = b.get("lastSeenAt").and_then(Value::as_u64).unwrap_or(0);
                tb.cmp(&ta)
            })
        });

        let devices = serde_json::to_value(&listed.devices).unwrap_or_else(|_| json!([]));
        let mut payload = json!({
            "signedIn": listed.signedIn,
            "tenant": listed.tenant.map(|t| t.asStr()),
            "selfDevice": selfDevice,
            "localDeviceId": self.localDeviceId,
            "localPrimary": localPrimary,
            "localPrimaryDirectory": localPrimaryDirectory,
            "pairedConnection": pairedConnection,
            "devices": devices,
            "clients": clients,
        });
        if let Some(u) = listed
            .user
            .as_ref()
            .and_then(|u| serde_json::to_value(u).ok())
        {
            payload["user"] = u;
        }
        payload
    }

    async fn readCurrentAccountSnapshot(&self) -> Result<DesktopAccountSnapshot, ConnectFail> {
        let Some(ref account) = self.account else {
            return Err(ConnectFail::new(StatusCode::UNAUTHORIZED, "尚未登录账号"));
        };
        let view = account
            .currentAccount()
            .await
            .map_err(|err| ConnectFail::new(
                StatusCode::from_u16(err.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
                if err.status() >= 500 {
                    "服务暂时不可用，请稍后再试"
                } else {
                    err.message()
                },
            ))?;
        if !view.signedIn {
            return Err(ConnectFail::new(StatusCode::UNAUTHORIZED, "尚未登录账号"));
        }
        view.snapshot
            .ok_or_else(|| ConnectFail::new(StatusCode::UNAUTHORIZED, "尚未登录账号"))
    }

    pub(crate) async fn probeRelayLanCandidates(
        &self,
        deviceId: &str,
        candidates: &[String],
        lanCertificate: &str,
        expectedSnapshot: &DesktopAccountSnapshot,
        cancel: Option<&CancellationToken>,
    ) -> Option<LanProbeHit> {
        let account = self.account.clone()?;
        let validCert = normalizeLanCertificatePem(lanCertificate, deviceId)?;
        let httpsCandidates = filterHttpsLanAddresses(candidates);
        if httpsCandidates.is_empty() {
            return None;
        }
        let mut clientHeaders = HeaderMap::new();
        self.clientMeta().appendRelayHeaders(&mut clientHeaders);

        let mut set = JoinSet::new();
        for candidate in httpsCandidates {
            let acc = account.clone();
            let devId = deviceId.to_owned();
            let cert = validCert.clone();
            let snap = expectedSnapshot.clone();
            let headers = clientHeaders.clone();
            set.spawn(async move {
                let body = acc
                    .probeRelayLan(&candidate, &devId, &cert, &snap, &headers, lanProbeTimeout)
                    .await
                    .ok()?;
                if body.get("code").and_then(Value::as_u64) != Some(200) {
                    return None;
                }
                let data = body.get("data")?;
                if data.get("deviceId").and_then(Value::as_str) != Some(devId.as_str()) {
                    return None;
                }
                Some(LanProbeHit {
                    url: candidate,
                    name: data.get("name").and_then(Value::as_str).map(str::to_owned),
                    appVersion: readAppVersion(data.get("appVersion")),
                    primary: data.get("primary").and_then(Value::as_bool),
                    primaryDirectory: data
                        .get("primaryDirectory")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    lanAddresses: filterHttpsLanAddressesFromJson(data.get("lanAddresses")),
                })
            });
        }

        loop {
            let next = match cancel {
                Some(tok) => tokio::select! {
                    biased;
                    _ = tok.cancelled() => {
                        set.abort_all();
                        return None;
                    }
                    res = set.join_next() => res,
                },
                None => set.join_next().await,
            };
            match next {
                Some(Ok(Some(hit))) => {
                    set.abort_all();
                    return Some(hit);
                }
                Some(_) => continue,
                None => return None,
            }
        }
    }

    pub(crate) async fn runActiveLanProbe(
        &self,
        candidates: &[String],
        lanCertificate: &str,
        expectedSnapshot: &DesktopAccountSnapshot,
        force: bool,
        cancel: Option<&CancellationToken>,
    ) -> Option<LanProbeHit> {
        let _probeGuard = self.activeLanProbeLock.lock().await;
        let deviceId = {
            let st = self.state.lock();
            if !force
                && st.lastLanProbeFailedAt > 0
                && nowMillis().saturating_sub(st.lastLanProbeFailedAt) < lanProbeCooldownMs
            {
                return None;
            }
            match &st.active {
                Some(RemoteConnection::Relay(r)) => r.deviceId.clone(),
                _ => return None,
            }
        };
        let hit = self
            .probeRelayLanCandidates(&deviceId, candidates, lanCertificate, expectedSnapshot, cancel)
            .await;
        let mut guard = self.state.lock();
        let st = &mut *guard;
        if let Some(RemoteConnection::Relay(ref mut r)) = st.active
            && r.deviceId == deviceId
        {
            if let Some(ref found) = hit {
                st.lastLanProbeFailedAt = 0;
                st.activeLanUrl = Some(found.url.clone());
                st.online = Some(true);
                st.lastSuccess = nowMillis();
                if let Some(ref v) = found.appVersion {
                    st.remoteAppVersion = Some(v.clone());
                }
                if let Some(p) = found.primary {
                    r.primary = p;
                }
                if !found.primaryDirectory.is_empty() {
                    r.primaryDirectory = found.primaryDirectory.clone();
                }
                if !found.lanAddresses.is_empty() {
                    r.lanAddresses = found.lanAddresses.clone();
                }
            } else {
                st.lastLanProbeFailedAt = nowMillis();
            }
        }
        hit
    }

    async fn persistRelayTrustIfChanged(
        &self,
        deviceId: &str,
        owner: &DesktopAccountSnapshot,
        certificatePem: &str,
        nextLanAddresses: &[String],
    ) {
        let Some(validCert) = normalizeLanCertificatePem(certificatePem, deviceId) else {
            return;
        };
        let Some(ref account) = self.account else {
            return;
        };
        if account.assertAccountSnapshot(owner).await.is_err() {
            return;
        }
        let (changed, expectedGen, diskValue) = {
            let mut guard = self.state.lock();
            let st = &mut *guard;
            let Some(RemoteConnection::Relay(ref mut r)) = st.active else {
                return;
            };
            if r.deviceId != deviceId {
                return;
            }
            let changed = r.issuer.as_deref() != Some(owner.issuer.as_str())
                || r.userId.as_deref() != Some(owner.userId.as_str())
                || r.tenant != Some(owner.tenant)
                || r.lanCertificate.as_deref() != Some(validCert.as_str());
            r.issuer = Some(owner.issuer.clone());
            r.userId = Some(owner.userId.clone());
            r.tenant = Some(owner.tenant);
            r.lanCertificate = Some(validCert);
            if !nextLanAddresses.is_empty() {
                r.lanAddresses = filterHttpsLanAddresses(nextLanAddresses);
            }
            (changed, st.changeGeneration, r.toDiskValue())
        };
        if !changed {
            return;
        }
        let _commitGuard = self.commitLock.lock().await;
        {
            let st = self.state.lock();
            let matchesActive = matches!(
                &st.active,
                Some(RemoteConnection::Relay(r)) if r.deviceId == deviceId
            );
            if st.changeGeneration != expectedGen || !matchesActive || st.changing || st.committing {
                return;
            }
        }
        let dataDir = self.dataDir.clone();
        if let Ok(Ok(nextText)) =
            tokio::task::spawn_blocking(move || writeJsonAtomic(&dataDir, connectionFile, &diskValue))
                .await
        {
            self.state.lock().savedText = Some(nextText);
        }
    }

    async fn enrichDevicesWithLanProbe(&self, listed: &mut RelayDevicesResult) {
        let Some(account) = self.account.clone() else {
            return;
        };
        let Some(listedSnap) = listed.account.clone() else {
            return;
        };
        let Ok(currentSnap) = self.readCurrentAccountSnapshot().await else {
            return;
        };
        if !sameAccountSnapshot(&listedSnap, &currentSnap) {
            return;
        }
        if account.assertAccountSnapshot(&listedSnap).await.is_err() {
            return;
        }

        let devices = std::mem::take(&mut listed.devices);
        let mut tasks = Vec::with_capacity(devices.len());
        for mut device in devices {
            let validCert = device
                .lanCertificate
                .as_deref()
                .and_then(|c| normalizeLanCertificatePem(c, &device.deviceId));
            let Some(certPem) = validCert else {
                device.lanAddresses.clear();
                let mut st = self.state.lock();
                if matches!(&st.active, Some(RemoteConnection::Relay(r)) if r.deviceId == device.deviceId)
                {
                    st.activeLanUrl = None;
                }
                tasks.push(tokio::spawn(async move { device }));
                continue;
            };
            let isActive = matches!(
                &self.state.lock().active,
                Some(RemoteConnection::Relay(r)) if r.deviceId == device.deviceId
            );
            if isActive {
                self.persistRelayTrustIfChanged(
                    &device.deviceId,
                    &currentSnap,
                    &certPem,
                    &device.lanAddresses,
                )
                .await;
                let (knownLan, activeAddrs, inCooldown) = {
                    let st = self.state.lock();
                    let activeAddrs = match &st.active {
                        Some(RemoteConnection::Relay(r)) if r.deviceId == device.deviceId => {
                            r.lanAddresses.clone()
                        }
                        _ => Vec::new(),
                    };
                    let cooldown = st.lastLanProbeFailedAt > 0
                        && nowMillis().saturating_sub(st.lastLanProbeFailedAt) < lanProbeCooldownMs;
                    (st.activeLanUrl.clone(), activeAddrs, cooldown)
                };
                if let Some(lanUrl) = knownLan
                    && isHttpsLanAddress(&lanUrl)
                {
                    device.online = true;
                    device.enabled = true;
                    let mut merged = Vec::with_capacity(1 + activeAddrs.len() + device.lanAddresses.len());
                    merged.push(lanUrl);
                    merged.extend(activeAddrs);
                    merged.extend(device.lanAddresses);
                    device.lanAddresses = filterHttpsLanAddresses(&merged);
                    device.lastSeenAt = nowMillis();
                    tasks.push(tokio::spawn(async move { device }));
                    continue;
                }
                if inCooldown {
                    tasks.push(tokio::spawn(async move { device }));
                    continue;
                }
            }
            let candidates = buildLanCandidates(
                Some(&device.name),
                &device.lanAddresses,
                None,
                false,
            );
            if candidates.is_empty() {
                tasks.push(tokio::spawn(async move { device }));
                continue;
            }
            let acc = account.clone();
            let snap = currentSnap.clone();
            let meta = self.clientMeta();
            tasks.push(tokio::spawn(async move {
                let mut clientHeaders = HeaderMap::new();
                meta.appendRelayHeaders(&mut clientHeaders);
                let mut set = JoinSet::new();
                for candidate in candidates {
                    let acc2 = acc.clone();
                    let devId = device.deviceId.clone();
                    let cert = certPem.clone();
                    let snap2 = snap.clone();
                    let headers = clientHeaders.clone();
                    set.spawn(async move {
                        let body = acc2
                            .probeRelayLan(&candidate, &devId, &cert, &snap2, &headers, lanProbeTimeout)
                            .await
                            .ok()?;
                        if body.get("code").and_then(Value::as_u64) != Some(200) {
                            return None;
                        }
                        let data = body.get("data")?;
                        if data.get("deviceId").and_then(Value::as_str) != Some(devId.as_str()) {
                            return None;
                        }
                        Some(LanProbeHit {
                            url: candidate,
                            name: data.get("name").and_then(Value::as_str).map(str::to_owned),
                            appVersion: readAppVersion(data.get("appVersion")),
                            primary: data.get("primary").and_then(Value::as_bool),
                            primaryDirectory: data
                                .get("primaryDirectory")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                            lanAddresses: filterHttpsLanAddressesFromJson(data.get("lanAddresses")),
                        })
                    });
                }
                let mut hit = None;
                while let Some(res) = set.join_next().await {
                    if let Ok(Some(found)) = res {
                        set.abort_all();
                        hit = Some(found);
                        break;
                    }
                }
                if let Some(found) = hit {
                    device.online = true;
                    device.enabled = true;
                    if let Some(ref v) = found.appVersion {
                        device.appVersion = v.clone();
                    }
                    if let Some(p) = found.primary {
                        device.primary = p;
                    }
                    if !found.primaryDirectory.is_empty() {
                        device.primaryDirectory = found.primaryDirectory;
                    }
                    let mut merged = Vec::with_capacity(1 + found.lanAddresses.len() + device.lanAddresses.len());
                    merged.push(found.url);
                    merged.extend(found.lanAddresses);
                    merged.extend(device.lanAddresses);
                    device.lanAddresses = filterHttpsLanAddresses(&merged);
                    device.lastSeenAt = nowMillis();
                }
                device
            }));
        }

        let mut enriched = Vec::with_capacity(tasks.len());
        for task in tasks {
            if let Ok(dev) = task.await {
                // If this enriched device matches active relay and discovered a LAN hit, update active state.
                if let Some(firstLan) = dev.lanAddresses.first()
                    && dev.online
                {
                    let mut guard = self.state.lock();
                    let st = &mut *guard;
                    if let Some(RemoteConnection::Relay(ref mut r)) = st.active
                        && r.deviceId == dev.deviceId
                        && st.activeLanUrl.is_none()
                        && isHttpsLanAddress(firstLan)
                    {
                        st.activeLanUrl = Some(firstLan.clone());
                        st.online = Some(true);
                        st.lastSuccess = nowMillis();
                        if !dev.appVersion.is_empty() {
                            st.remoteAppVersion = Some(dev.appVersion.clone());
                        }
                        r.primary = dev.primary;
                        if !dev.primaryDirectory.is_empty() {
                            r.primaryDirectory = dev.primaryDirectory.clone();
                        }
                        r.lanAddresses = dev.lanAddresses.clone();
                    }
                }
                enriched.push(dev);
            }
        }
        listed.devices = enriched;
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
                let res = self
                    .probeDirectWithTimeout(&target, directHeartbeatTimeout, Some(&cancel))
                    .await;
                if cancel.is_cancelled() {
                    return;
                }
                let mut st = self.state.lock();
                if !matches!(&st.active, Some(RemoteConnection::Direct(d)) if d.deviceId == target.deviceId && d.url == target.url)
                {
                    return;
                }
                match res {
                    Ok(remoteVer) => {
                        st.online = Some(true);
                        st.lastSuccess = nowMillis();
                        st.remoteAppVersion = remoteVer;
                    }
                    Err(false) => {
                        // Explicit HTTP non-200 / mismatched deviceId
                        st.online = Some(false);
                    }
                    Err(true) => {
                        // Network/timeout error
                        if nowMillis().saturating_sub(st.lastSuccess) > onlineWindowMs {
                            st.online = Some(false);
                        }
                    }
                }
            }
            RemoteConnection::Relay(mut target) => {
                let Some(account) = self.account.clone() else {
                    return;
                };
                let Ok(creds) = self.readCurrentAccountSnapshot().await else {
                    let mut st = self.state.lock();
                    if matches!(&st.active, Some(RemoteConnection::Relay(r)) if r.deviceId == target.deviceId)
                    {
                        st.activeLanUrl = None;
                        if nowMillis().saturating_sub(st.lastSuccess) > onlineWindowMs {
                            st.online = Some(false);
                        }
                    }
                    return;
                };
                if cancel.is_cancelled() {
                    return;
                }
                if let Ok(relayUrl) = account.relayOrigin().await
                    && let Ok(validRelay) = relayServerUrl(&relayUrl)
                    && validRelay != target.url
                {
                    target.url = validRelay.clone();
                    let mut st = self.state.lock();
                    if let Some(RemoteConnection::Relay(ref mut r)) = st.active
                        && r.deviceId == target.deviceId
                    {
                        r.url = validRelay;
                    }
                }
                if cancel.is_cancelled() {
                    return;
                }

                let mut trustedCert = target.trustedLanCertificate(&creds);
                if trustedCert.is_none() {
                    let mut st = self.state.lock();
                    if matches!(&st.active, Some(RemoteConnection::Relay(r)) if r.deviceId == target.deviceId)
                    {
                        st.activeLanUrl = None;
                    }
                }
                let preferredLan = self.state.lock().activeLanUrl.clone();
                let initialCandidates = if trustedCert.is_some() {
                    buildLanCandidates(
                        Some(&target.name),
                        &target.lanAddresses,
                        preferredLan.as_deref(),
                        false,
                    )
                } else {
                    Vec::new()
                };
                let mut lanHit = if let Some(ref cert) = trustedCert
                    && !initialCandidates.is_empty()
                {
                    self.runActiveLanProbe(&initialCandidates, cert, &creds, true, Some(&cancel))
                        .await
                } else {
                    None
                };
                if cancel.is_cancelled() {
                    return;
                }

                let listed = account.listRelayDevices(None, None).await.ok();
                if cancel.is_cancelled() {
                    return;
                }
                let sameAccountListed = listed.as_ref().is_some_and(|l| {
                    l.signedIn
                        && l.account
                            .as_ref()
                            .is_some_and(|a| sameAccountSnapshot(a, &creds))
                });
                let device: Option<&RelayDeviceItem> = if sameAccountListed {
                    listed
                        .as_ref()
                        .and_then(|l| l.devices.iter().find(|d| d.deviceId == target.deviceId))
                } else {
                    None
                };

                if let Some(dev) = device {
                    if let Some(cloudCert) = dev
                        .lanCertificate
                        .as_deref()
                        .and_then(|c| normalizeLanCertificatePem(c, &target.deviceId))
                    {
                        let certChanged = trustedCert.as_deref() != Some(cloudCert.as_str());
                        trustedCert = Some(cloudCert.clone());
                        if certChanged {
                            self.state.lock().lastLanProbeFailedAt = 0;
                        }
                        self.persistRelayTrustIfChanged(
                            &target.deviceId,
                            &creds,
                            &cloudCert,
                            &dev.lanAddresses,
                        )
                        .await;
                        if cancel.is_cancelled() {
                            return;
                        }
                    } else if !dev.lanAddresses.is_empty() && trustedCert.is_some() {
                        let filtered = filterHttpsLanAddresses(&dev.lanAddresses);
                        let mut st = self.state.lock();
                        if let Some(RemoteConnection::Relay(ref mut r)) = st.active
                            && r.deviceId == target.deviceId
                        {
                            r.lanAddresses = filtered;
                        }
                    }

                    {
                        let mut st = self.state.lock();
                        if let Some(RemoteConnection::Relay(ref mut r)) = st.active
                            && r.deviceId == target.deviceId
                        {
                            r.primary = if dev.online {
                                dev.primary
                            } else {
                                dev.primary || r.primary
                            };
                            if !dev.primaryDirectory.is_empty() || dev.online {
                                r.primaryDirectory = dev.primaryDirectory.clone();
                            }
                        }
                    }

                    if dev.online && !dev.enabled {
                        let _ = account
                            .enableRelayDevice(&target.deviceId, Some(&creds))
                            .await;
                        if cancel.is_cancelled() {
                            return;
                        }
                    }

                    if lanHit.is_none()
                        && let Some(ref cert) = trustedCert
                    {
                        let extra: Vec<String> = buildLanCandidates(
                            Some(&dev.name),
                            &dev.lanAddresses,
                            None,
                            true,
                        )
                        .into_iter()
                        .filter(|addr| !initialCandidates.contains(addr))
                        .collect();
                        if !extra.is_empty() {
                            lanHit = self
                                .runActiveLanProbe(&extra, cert, &creds, true, Some(&cancel))
                                .await;
                            if cancel.is_cancelled() {
                                return;
                            }
                        }
                    }
                }

                {
                    let mut guard = self.state.lock();
                    let st = &mut *guard;
                    if let Some(RemoteConnection::Relay(ref mut r)) = st.active
                        && r.deviceId == target.deviceId
                    {
                        if let (Some(hit), Some(_)) = (&lanHit, &trustedCert) {
                            st.activeLanUrl = Some(hit.url.clone());
                            st.online = Some(true);
                            st.lastSuccess = nowMillis();
                            if let Some(ref v) = hit.appVersion {
                                st.remoteAppVersion = Some(v.clone());
                            } else if let Some(dev) = device
                                && crate::routes::mobileLink::pairing::isValidAppVersion(
                                    &dev.appVersion,
                                )
                            {
                                st.remoteAppVersion = Some(dev.appVersion.clone());
                            }
                            if let Some(p) = hit.primary {
                                r.primary = p;
                            }
                            if !hit.primaryDirectory.is_empty() {
                                r.primaryDirectory = hit.primaryDirectory.clone();
                            }
                            if !hit.lanAddresses.is_empty() {
                                r.lanAddresses = hit.lanAddresses.clone();
                            }
                        } else {
                            st.activeLanUrl = None;
                            if let Some(dev) = device
                                && dev.online
                            {
                                st.online = Some(true);
                                st.lastSuccess = nowMillis();
                                if crate::routes::mobileLink::pairing::isValidAppVersion(
                                    &dev.appVersion,
                                ) {
                                    st.remoteAppVersion = Some(dev.appVersion.clone());
                                }
                            } else if listed.is_some()
                                || nowMillis().saturating_sub(st.lastSuccess) > onlineWindowMs
                            {
                                st.online = Some(false);
                            }
                        }
                    }
                }
                self.publishClientPresence();
            }
        }
    }

    pub(crate) fn directTlsTarget(
        &self,
        target: &DirectRemoteConnection,
    ) -> Result<OutboundTlsTarget, ConnectFail> {
        if let (Some(der), Some(sha256), Some(serverName)) = (
            target.certDer.as_ref(),
            target.certSha256,
            target.certServerName.as_ref(),
        ) {
            Ok(OutboundTlsTarget::Pinned {
                certDer: der.clone(),
                expectedSha256: sha256,
                serverName: serverName.clone(),
            })
        } else {
            Ok(OutboundTlsTarget::SystemCa {
                caVerifier: Arc::clone(&self.caVerifier),
            })
        }
    }

    /// 探测直连配对设备 `/api/mobileLink/heartbeat`。
    /// `Ok(remoteAppVersion)` 表示在线且 deviceId 一致；`Err(false)` 表示远端明确拒绝/不匹配；`Err(true)` 表示网络/超时错误。
    async fn probeDirectWithTimeout(
        &self,
        target: &DirectRemoteConnection,
        reqTimeout: Duration,
        cancel: Option<&CancellationToken>,
    ) -> Result<Option<String>, bool> {
        let Ok(url) = Url::parse(&target.url) else {
            return Err(false);
        };
        let Ok(tlsTarget) = self.directTlsTarget(target) else {
            return Err(false);
        };
        let mut headers = HeaderMap::new();
        let hostVal = formatHostHeader(&url).ok_or(false)?;
        headers.insert(header::HOST, HeaderValue::from_str(&hostVal).map_err(|_| false)?);
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_str(&target.url).map_err(|_| false)?,
        );
        headers.insert(
            header::REFERER,
            HeaderValue::from_str(&format!("{}/", target.url)).map_err(|_| false)?,
        );
        headers.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("identity"),
        );
        headers.insert(
            HeaderName::from_static("x-coda-device-token"),
            HeaderValue::from_str(target.token.as_str()).map_err(|_| false)?,
        );
        headers.insert(
            HeaderName::from_static("x-coda-client-id"),
            HeaderValue::from_str(&self.localDeviceId).map_err(|_| false)?,
        );
        headers.insert(
            HeaderName::from_static("x-coda-app-version"),
            HeaderValue::from_str(self.appVersion.as_deref().unwrap_or("")).map_err(|_| false)?,
        );

        let fut = sendHttpsRequest(
            &url,
            tlsTarget,
            &Method::GET,
            "/api/mobileLink/heartbeat",
            headers,
            ProxyRequestBody::Buffered(Bytes::new()),
            reqTimeout,
            reqTimeout,
        );
        let upstream = match cancel {
            Some(tok) => tokio::select! {
                biased;
                _ = tok.cancelled() => return Err(true),
                res = fut => res,
            },
            None => fut.await,
        }
        .map_err(|_| true)?;

        let status = upstream.status();
        if !status.is_success() {
            return Err(false);
        }
        let bytes = readHyperBodyLimited(upstream.into_body(), 128 * 1024, reqTimeout)
            .await
            .map_err(|_| true)?;
        let parsed: Value = serde_json::from_slice(&bytes).map_err(|_| false)?;
        if parsed.get("code").and_then(Value::as_u64) != Some(200) {
            return Err(false);
        }
        let data = parsed.get("data");
        if let Some(remoteId) = readUuid(data.and_then(|d| d.get("deviceId")))
            && remoteId != target.deviceId
        {
            return Err(false);
        }
        Ok(readAppVersion(data.and_then(|d| d.get("appVersion"))))
    }

    async fn probeDirect(&self, target: &DirectRemoteConnection) -> bool {
        self.probeDirectWithTimeout(target, directProbeTimeout, None)
            .await
            .is_ok()
    }

    async fn saveConnection(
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
            let saved = match nextDiskClone {
                Some(ref val) => Some(
                    writeJsonAtomic(&dataDir, connectionFile, val)
                        .map_err(|_| ConnectFail::unavailable("保存设备连接配置失败"))?,
                ),
                None => {
                    removeFileQuietly(&dataDir, connectionFile);
                    None
                }
            };
            if let Some(ref directVal) = nextDirectValue {
                let _ = writeJsonAtomic(&dataDir, directConnectionFile, directVal);
            }
            Ok(saved)
        })
        .await
        .map_err(|_| ConnectFail::unavailable("服务暂时不可用，请稍后再试"))??;

        let toRemote = value.is_some();
        let previousDevice = *self.device.read();
        if let Err(err) = self.applyDeviceSwitch(toRemote).await {
            // Rollback mobileConnection.json and restore previous ExecutionDevice.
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
            return Err(err);
        }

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

        // Clean up any replaced keychain handles no longer referenced by either active or savedDirect.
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

    async fn applyDeviceSwitch(&self, toRemote: bool) -> Result<(), ConnectFail> {
        *self.device.write() = ExecutionDevice::Switching;
        if toRemote {
            if let Some(ref link) = self.mobileLink {
                link.suspendRuntime().await;
            }
            if let Some(ref mcp) = self.mcpServer {
                mcp.reconcile().await;
            }
            (self.a2aShutdown)();
            Leases::releaseAll();
            *self.device.write() = ExecutionDevice::Remote;
            self.shell.setRemoteMode(true);
        } else {
            *self.device.write() = ExecutionDevice::Local;
            self.shell.setRemoteMode(false);
            if let Some(ref link) = self.mobileLink {
                link.startRuntime().await;
            }
            if let Some(ref mcp) = self.mcpServer {
                mcp.reconcile().await;
            }
        }
        Ok(())
    }

    fn beginManualChange(&self) -> Result<(u64, ChangingResetGuard<'_>), ConnectFail> {
        let mut st = self.state.lock();
        if st.changing || st.committing {
            return Err(ConnectFail::conflict("正在切换连接，请稍候"));
        }
        st.changing = true;
        st.changeGeneration = st.changeGeneration.wrapping_add(1);
        let generation = st.changeGeneration;
        Ok((generation, ChangingResetGuard { client: self }))
    }

    pub(crate) async fn connectUseSavedDirect(self: &Arc<Self>) -> Result<Value, ConnectFail> {
        let savedDirect = self
            .state
            .lock()
            .savedDirect
            .clone()
            .ok_or_else(|| ConnectFail::bad("当前没有已保存的配对连接记录"))?;
        let (myGen, _guard) = self.beginManualChange()?;
        if !self.probeDirect(&savedDirect).await {
            return Err(ConnectFail::badGateway(
                "已保存的配对设备当前不可达，请检查网络或重新扫码配对",
            ));
        }
        let committed = self
            .saveConnection(Some(RemoteConnection::Direct(savedDirect.clone())), false, myGen)
            .await?;
        if !committed {
            return Err(ConnectFail::conflict("正在切换连接，请稍候"));
        }
        let me = Arc::clone(self);
        tokio::spawn(async move {
            me.refreshConnection().await;
        });
        Ok(json!({
            "mode": "remote",
            "url": savedDirect.url,
            "name": savedDirect.name,
            "deviceId": savedDirect.deviceId,
            "restart": "reload",
        }))
    }

    async fn connectToRelayDevice(
        self: &Arc<Self>,
        deviceId: &str,
        expectedGeneration: u64,
    ) -> Result<Option<Value>, ConnectFail> {
        let Some(account) = self.account.clone() else {
            return Err(ConnectFail::new(StatusCode::UNAUTHORIZED, "尚未登录账号"));
        };
        let rawOrigin = account.relayOrigin().await.map_err(|err| {
            ConnectFail::new(
                StatusCode::from_u16(err.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
                if err.status() >= 500 {
                    "服务暂时不可用，请稍后再试"
                } else {
                    err.message()
                },
            )
        })?;
        let origin = relayServerUrl(&rawOrigin).map_err(ConnectFail::bad)?;
        self.validateTarget(&origin)?;
        let creds = self.readCurrentAccountSnapshot().await?;

        let (enabledRes, listedRes) = tokio::join!(
            account.enableRelayDevice(deviceId, Some(&creds)),
            account.listRelayDevices(None, Some(&creds)),
        );
        account.assertAccountSnapshot(&creds).await.map_err(|err| {
            ConnectFail::new(
                StatusCode::from_u16(err.status()).unwrap_or(StatusCode::CONFLICT),
                err.message(),
            )
        })?;

        let enabledDevice = enabledRes.ok();
        let listed = listedRes.ok();
        let listedDevice = listed
            .as_ref()
            .filter(|l| {
                l.account
                    .as_ref()
                    .is_some_and(|a| sameAccountSnapshot(a, &creds))
            })
            .and_then(|l| l.devices.iter().find(|d| d.deviceId == deviceId))
            .cloned();
        let baseDevice = listedDevice.as_ref().or(enabledDevice.as_ref());

        let lanCertificate = listedDevice
            .as_ref()
            .and_then(|d| d.lanCertificate.as_deref())
            .or_else(|| enabledDevice.as_ref().and_then(|d| d.lanCertificate.as_deref()))
            .and_then(|pem| normalizeLanCertificatePem(pem, deviceId));

        let mut combinedLan = Vec::new();
        if let Some(ref d) = listedDevice {
            combinedLan.extend(d.lanAddresses.iter().cloned());
        }
        if let Some(ref d) = enabledDevice {
            combinedLan.extend(d.lanAddresses.iter().cloned());
        }

        let lanHit = if let Some(ref cert) = lanCertificate {
            let candidates = buildLanCandidates(
                baseDevice.map(|d| d.name.as_str()),
                &combinedLan,
                None,
                true,
            );
            if !candidates.is_empty() {
                self.probeRelayLanCandidates(deviceId, &candidates, cert, &creds, None)
                    .await
            } else {
                None
            }
        } else {
            None
        };

        if enabledDevice.is_none()
            && lanHit.is_none()
            && !listedDevice.as_ref().is_some_and(|d| d.online)
        {
            return Err(ConnectFail::unavailable(
                "这台电脑当前不在线，请确认电脑上的 Coda Bot 已打开并登录同一账号",
            ));
        }

        let name: String = lanHit
            .as_ref()
            .and_then(|h| h.name.as_deref())
            .or_else(|| baseDevice.map(|d| d.name.as_str()))
            .filter(|s| !s.is_empty())
            .unwrap_or("Coda Bot")
            .chars()
            .take(128)
            .collect();
        let resolvedAppVersion = lanHit
            .as_ref()
            .and_then(|h| h.appVersion.clone())
            .or_else(|| {
                baseDevice
                    .map(|d| d.appVersion.as_str())
                    .filter(|v| crate::routes::mobileLink::pairing::isValidAppVersion(v))
                    .map(str::to_owned)
            });
        let primary = lanHit
            .as_ref()
            .and_then(|h| h.primary)
            .or_else(|| baseDevice.map(|d| d.primary))
            .unwrap_or(false);
        let primaryDirectory = lanHit
            .as_ref()
            .map(|h| h.primaryDirectory.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| baseDevice.map(|d| d.primaryDirectory.as_str()))
            .unwrap_or("")
            .to_owned();

        let lanAddresses = if lanCertificate.is_some() {
            let mut merged = Vec::new();
            if let Some(ref hit) = lanHit {
                merged.push(hit.url.clone());
                merged.extend(hit.lanAddresses.iter().cloned());
            }
            merged.extend(combinedLan);
            filterHttpsLanAddresses(&merged)
        } else {
            Vec::new()
        };

        account.assertAccountSnapshot(&creds).await.map_err(|err| {
            ConnectFail::new(
                StatusCode::from_u16(err.status()).unwrap_or(StatusCode::CONFLICT),
                err.message(),
            )
        })?;

        let (issuer, userId, tenant) = if lanCertificate.is_some() {
            (
                Some(creds.issuer.clone()),
                Some(creds.userId.clone()),
                Some(creds.tenant),
            )
        } else {
            (None, None, None)
        };
        let relayConn = RelayRemoteConnection {
            url: origin.clone(),
            deviceId: deviceId.to_owned(),
            issuer,
            userId,
            tenant,
            lanCertificate: lanCertificate.clone(),
            name: name.clone(),
            appVersion: resolvedAppVersion,
            primary,
            primaryDirectory: primaryDirectory.clone(),
            lanAddresses,
        };

        let committed = self
            .saveConnection(Some(RemoteConnection::Relay(relayConn)), false, expectedGeneration)
            .await?;
        if !committed {
            return Ok(None);
        }

        let finalUrl = if let (Some(hit), Some(_)) = (&lanHit, &lanCertificate) {
            let mut st = self.state.lock();
            if matches!(&st.active, Some(RemoteConnection::Relay(r)) if r.deviceId == deviceId) {
                st.activeLanUrl = Some(hit.url.clone());
                st.online = Some(true);
                st.lastSuccess = nowMillis();
            }
            hit.url.clone()
        } else {
            origin
        };
        self.publishClientPresence();
        let me = Arc::clone(self);
        tokio::spawn(async move {
            me.refreshConnection().await;
        });

        Ok(Some(json!({
            "mode": "remote",
            "url": finalUrl,
            "name": name,
            "deviceId": deviceId,
            "primaryDirectory": primaryDirectory,
            "restart": "reload",
        })))
    }

    pub(crate) async fn connectRelayDevice(
        self: &Arc<Self>,
        rawDeviceId: &str,
    ) -> Result<Value, ConnectFail> {
        if !isValidDeviceUuid(rawDeviceId) {
            return Err(ConnectFail::bad("请选择有效的已登录设备"));
        }
        let deviceId = rawDeviceId.trim().to_ascii_lowercase();
        if deviceId == self.localDeviceId {
            return Err(ConnectFail::bad("不能连接当前设备自己"));
        }
        let (myGen, _guard) = self.beginManualChange()?;
        match self.connectToRelayDevice(&deviceId, myGen).await? {
            Some(payload) => Ok(payload),
            None => Err(ConnectFail::conflict("正在切换连接，请稍候")),
        }
    }

    pub(crate) async fn connectDirectQr(
        self: &Arc<Self>,
        qrCode: &str,
        acceptLang: Option<&str>,
    ) -> Result<Value, ConnectFail> {
        if qrCode.len() > 4096 {
            return Err(ConnectFail::bad("请扫描 Coda Bot 的互联二维码"));
        }
        let parsed: Value = serde_json::from_str(qrCode)
            .map_err(|_| ConnectFail::bad("请扫描 Coda Bot 的互联二维码"))?;
        let code = parsed
            .get("code")
            .and_then(Value::as_str)
            .filter(|c| isValidDeviceToken(c))
            .ok_or_else(|| ConnectFail::bad("请扫描 Coda Bot 的互联二维码"))?;
        if parsed.get("type").and_then(Value::as_str) != Some("codaMobile") {
            return Err(ConnectFail::bad("请扫描 Coda Bot 的互联二维码"));
        }
        if parsed.get("version").and_then(Value::as_u64) != Some(2) {
            return Err(ConnectFail::bad(
                "二维码版本过旧，请把两端升级到同一版本后重新生成二维码",
            ));
        }
        let fingerprint = parsed
            .get("fingerprint")
            .and_then(Value::as_str)
            .and_then(normalizeFingerprintHex)
            .ok_or_else(|| ConnectFail::bad("二维码缺少证书指纹，请重新生成"))?;
        let expectedDeviceId = readUuid(parsed.get("deviceId"));
        if expectedDeviceId.as_deref() == Some(self.localDeviceId.as_str()) {
            return Err(ConnectFail::bad("不能连接当前设备自己"));
        }
        let rawUrl = parsed
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| ConnectFail::bad("连接地址无效"))?;
        let url = serverUrl(rawUrl).map_err(ConnectFail::bad)?;
        self.validateTarget(&url)?;

        self.executeDirectPairing(
            url,
            DirectPairMode::Qr {
                code: code.to_owned(),
                fingerprint,
                expectedDeviceId,
            },
            acceptLang,
        )
        .await
    }

    pub(crate) async fn connectDirectManual(
        self: &Arc<Self>,
        rawUrl: &str,
        rawCode: &str,
        acceptLang: Option<&str>,
    ) -> Result<Value, ConnectFail> {
        let code = rawCode.trim();
        if !isTwelveDigits(code) {
            return Err(ConnectFail::bad("请输入 12 位数字配对码"));
        }
        let url = serverUrl(rawUrl).map_err(ConnectFail::bad)?;
        self.validateTarget(&url)?;

        self.executeDirectPairing(
            url,
            DirectPairMode::Manual {
                code: Zeroizing::new(code.to_owned()),
            },
            acceptLang,
        )
        .await
    }

    async fn executeDirectPairing(
        self: &Arc<Self>,
        pairOrigin: String,
        mode: DirectPairMode,
        acceptLang: Option<&str>,
    ) -> Result<Value, ConnectFail> {
        let (myGen, _guard) = self.beginManualChange()?;
        let parsedUrl = Url::parse(&pairOrigin).map_err(|_| ConnectFail::bad("连接地址无效"))?;

        let expectedFp = match &mode {
            DirectPairMode::Qr { fingerprint, .. } => Some(fingerprint.as_str()),
            DirectPairMode::Manual { .. } => None,
        };
        let inspection = inspectDirectTlsEndpoint(
            &parsedUrl,
            expectedFp,
            Arc::clone(&self.caVerifier),
            directInspectTimeout,
        )
        .await
        .map_err(|err| {
            ConnectFail::new(
                StatusCode::from_u16(err.status).unwrap_or(StatusCode::BAD_GATEWAY),
                err.message,
            )
        })?;

        let deviceName = self.clientMeta().clientName;
        let mut expectedServerProof: Option<String> = None;
        let pairBody: String = match &mode {
            DirectPairMode::Manual { code } => {
                let binding = match &inspection {
                    DirectTlsInspection::Pinned { fingerprint256, .. } => {
                        certificatePairingBinding(fingerprint256)
                    }
                    DirectTlsInspection::SystemCa { .. } => {
                        parsedUrl.host_str().and_then(hostnamePairingBinding)
                    }
                }
                .ok_or_else(|| ConnectFail::badGateway("无法确定对方的 TLS 身份，请改用二维码配对"))?;
                let clientNonce = randomBase64Url24()
                    .map_err(|_| ConnectFail::unavailable("服务暂时不可用，请稍后再试"))?;
                let codeClone = code.clone();
                let bindingClone = binding.clone();
                let nonceClone = clientNonce.to_string();
                let proofs = tokio::task::spawn_blocking(move || {
                    deriveManualPairingProofs(codeClone.as_str(), &bindingClone, &nonceClone)
                })
                .await
                .map_err(|_| ConnectFail::unavailable("服务暂时不可用，请稍后再试"))?
                .map_err(ConnectFail::bad)?;
                expectedServerProof = Some(proofs.serverProof);
                let mut payload = json!({
                    "clientNonce": clientNonce.as_str(),
                    "clientProof": proofs.clientProof,
                    "name": deviceName,
                    "deviceId": self.localDeviceId,
                });
                if let Some(ref v) = self.appVersion {
                    payload["appVersion"] = json!(v);
                }
                payload.to_string()
            }
            DirectPairMode::Qr { code, .. } => {
                let mut payload = json!({
                    "code": code,
                    "name": deviceName,
                    "deviceId": self.localDeviceId,
                });
                if let Some(ref v) = self.appVersion {
                    payload["appVersion"] = json!(v);
                }
                payload.to_string()
            }
        };

        let tlsTarget = match &inspection {
            DirectTlsInspection::Pinned {
                certDer,
                serverName,
                fingerprint256,
                ..
            } => {
                let sha = normalizeFingerprint256(fingerprint256)
                    .ok_or_else(|| ConnectFail::badGateway("服务器 TLS 证书指纹无效"))?;
                OutboundTlsTarget::Pinned {
                    certDer: certDer.clone(),
                    expectedSha256: sha,
                    serverName: serverName.clone(),
                }
            }
            DirectTlsInspection::SystemCa { .. } => OutboundTlsTarget::SystemCa {
                caVerifier: Arc::clone(&self.caVerifier),
            },
        };

        let mut reqHeaders = HeaderMap::new();
        let hostVal = formatHostHeader(&parsedUrl)
            .ok_or_else(|| ConnectFail::bad("连接地址无效"))?;
        reqHeaders.insert(
            header::HOST,
            HeaderValue::from_str(&hostVal).map_err(|_| ConnectFail::bad("连接地址无效"))?,
        );
        reqHeaders.insert(
            header::ORIGIN,
            HeaderValue::from_str(&pairOrigin).map_err(|_| ConnectFail::bad("连接地址无效"))?,
        );
        reqHeaders.insert(
            header::REFERER,
            HeaderValue::from_str(&format!("{pairOrigin}/"))
                .map_err(|_| ConnectFail::bad("连接地址无效"))?,
        );
        reqHeaders.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        reqHeaders.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        reqHeaders.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("identity"),
        );
        if let Ok(lenVal) = HeaderValue::from_str(&pairBody.len().to_string()) {
            reqHeaders.insert(header::CONTENT_LENGTH, lenVal);
        }
        if let Some(lang) = acceptLang
            && let Ok(v) = HeaderValue::from_str(lang)
        {
            reqHeaders.insert(header::ACCEPT_LANGUAGE, v);
        }

        let upstream = sendHttpsRequest(
            &parsedUrl,
            tlsTarget,
            &Method::POST,
            "/api/mobileLink/pair",
            reqHeaders,
            ProxyRequestBody::Buffered(Bytes::from(pairBody)),
            directInspectTimeout,
            directPairTimeout,
        )
        .await
        .map_err(|err| {
            ConnectFail::new(
                StatusCode::from_u16(err.status).unwrap_or(StatusCode::BAD_GATEWAY),
                err.message,
            )
        })?;

        let status = upstream.status();
        let respBytes = readHyperBodyLimited(upstream.into_body(), 128 * 1024, directPairTimeout)
            .await
            .map_err(|err| ConnectFail::badGateway(err.message))?;
        let bodyData: Option<Value> = serde_json::from_slice(&respBytes).ok();

        if !status.is_success() || bodyData.as_ref().and_then(|v| v.get("code")).and_then(Value::as_u64) != Some(200) {
            let msg = bodyData
                .as_ref()
                .and_then(|v| v.get("message"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("连接失败，请刷新二维码重试");
            let failStatus = if status.is_success() {
                StatusCode::BAD_GATEWAY
            } else {
                status
            };
            return Err(ConnectFail::new(failStatus, msg));
        }

        let data = bodyData
            .as_ref()
            .and_then(|v| v.get("data"))
            .ok_or_else(|| ConnectFail::badGateway("对方返回的数据无效，请重试"))?;
        let remoteDeviceId = readUuid(data.get("deviceId")).ok_or_else(|| {
            ConnectFail::badGateway(
                "对方版本过旧或返回了无效的设备唯一标识符，请将两端升级到同一版本后重新配对",
            )
        })?;
        let remoteName = data
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ConnectFail::badGateway(
                    "对方版本过旧或返回了无效的设备唯一标识符，请将两端升级到同一版本后重新配对",
                )
            })?;
        let rawToken = data
            .get("deviceToken")
            .and_then(Value::as_str)
            .filter(|t| isValidDeviceToken(t))
            .ok_or_else(|| {
                ConnectFail::badGateway(
                    "对方版本过旧或返回了无效的设备唯一标识符，请将两端升级到同一版本后重新配对",
                )
            })?;
        let token = Zeroizing::new(rawToken.to_owned());

        if remoteDeviceId == self.localDeviceId {
            return Err(ConnectFail::bad("不能连接当前设备自己"));
        }
        if let DirectPairMode::Qr {
            expectedDeviceId: Some(ref expected),
            ..
        } = mode
            && &remoteDeviceId != expected
        {
            return Err(ConnectFail::badGateway(
                "目标设备唯一标识符与二维码不一致，配对已中止",
            ));
        }
        if let Some(ref expectedSp) = expectedServerProof {
            let actualSp = data
                .get("serverProof")
                .and_then(Value::as_str)
                .unwrap_or("");
            if actualSp.is_empty() || !constantTimeEq(actualSp.as_bytes(), expectedSp.as_bytes()) {
                return Err(ConnectFail::badGateway(
                    "对方未能证明持有当前证书对应的配对信息，配对已中止，请重新生成配对码",
                ));
            }
        }
        if let DirectTlsInspection::Pinned {
            ref fingerprint256, ..
        } = inspection
            && let Some(respFp) = data
                .get("fingerprint")
                .and_then(Value::as_str)
                .and_then(normalizeFingerprintHex)
            && &respFp != fingerprint256
        {
            return Err(ConnectFail::badGateway(
                "服务器证书在配对过程中发生变化，请重试",
            ));
        }

        self.validateTarget(&pairOrigin)?;

        // Bind plaintext deviceToken strictly into OS keychain before persisting metadata.
        let vaultProfile = self.vaultProfile.clone();
        let devIdForBind = remoteDeviceId.clone();
        let originForBind = pairOrigin.clone();
        let tokenForBind = token.clone();
        let handleWire = tokio::task::spawn_blocking(move || {
            bindDirectDeviceToken(&vaultProfile, &devIdForBind, &originForBind, tokenForBind.as_str())
        })
        .await
        .map_err(|_| ConnectFail::unavailable("服务暂时不可用，请稍后再试"))?
        .map_err(|_| ConnectFail::unavailable("无法在系统钥匙串保存配对凭据"))?;

        let (certificate, certDer, certSha256, certServerName, fingerprint, shortFingerprint) =
            match inspection {
                DirectTlsInspection::Pinned {
                    certPem,
                    certDer,
                    serverName,
                    fingerprint256,
                    shortFingerprint,
                } => {
                    let sha = normalizeFingerprint256(&fingerprint256);
                    (
                        Some(certPem),
                        Some(certDer),
                        sha,
                        Some(serverName),
                        Some(fingerprint256),
                        Some(shortFingerprint),
                    )
                }
                DirectTlsInspection::SystemCa {
                    fingerprint256,
                    shortFingerprint,
                } => (
                    None,
                    None,
                    None,
                    None,
                    Some(fingerprint256),
                    Some(shortFingerprint),
                ),
            };

        let savedName: String = remoteName.chars().take(128).collect();
        let directConn = DirectRemoteConnection {
            deviceId: remoteDeviceId.clone(),
            url: pairOrigin.clone(),
            name: savedName.clone(),
            deviceTokenHandle: handleWire.clone(),
            token: Arc::new(token),
            certificate,
            certDer,
            certSha256,
            certServerName,
            fingerprint,
            shortFingerprint,
            appVersion: readAppVersion(data.get("appVersion")),
        };

        let commitRes = self
            .saveConnection(Some(RemoteConnection::Direct(directConn)), false, myGen)
            .await;
        match commitRes {
            Ok(true) => {
                let me = Arc::clone(self);
                tokio::spawn(async move {
                    me.refreshConnection().await;
                });
                Ok(json!({
                    "mode": "remote",
                    "url": pairOrigin,
                    "name": savedName,
                    "deviceId": remoteDeviceId,
                    "restart": "reload",
                }))
            }
            Ok(false) => {
                let vp = self.vaultProfile.clone();
                tokio::task::spawn_blocking(move || {
                    removeDirectDeviceTokenQuietly(&vp, &handleWire);
                });
                Err(ConnectFail::conflict("正在切换连接，请稍候"))
            }
            Err(err) => {
                let vp = self.vaultProfile.clone();
                tokio::task::spawn_blocking(move || {
                    removeDirectDeviceTokenQuietly(&vp, &handleWire);
                });
                Err(err)
            }
        }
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
            "restart": "reload",
        }))
    }

    pub(crate) async fn syncPrimary(
        self: &Arc<Self>,
        force: bool,
        forceRelay: bool,
    ) -> Result<Value, ConnectFail> {
        let settings = self.settings.clone();
        let devId = self.localDeviceId.clone();
        let localPrimary = tokio::task::spawn_blocking(move || {
            loadCloudRelayConfig(&settings, &devId)
                .map(|c| c.primaryWorkspace)
                .unwrap_or(false)
        })
        .await
        .unwrap_or(false);
        if localPrimary {
            return Ok(json!({ "synced": false, "reason": "selfPrimary" }));
        }

        let (myGen, wasManualDisconnect) = {
            let mut st = self.state.lock();
            if st.changing || st.committing {
                return Err(ConnectFail::conflict("正在切换连接，请稍候"));
            }
            if !force && st.manualDisconnect {
                return Ok(json!({ "synced": false, "reason": "manualDisconnect" }));
            }
            if st.syncingPrimary {
                return Ok(json!({ "synced": false, "reason": "syncing" }));
            }
            st.syncingPrimary = true;
            (st.changeGeneration, st.manualDisconnect)
        };
        let _syncGuard = SyncingResetGuard { client: self };

        let isSuperseded = || {
            let st = self.state.lock();
            st.changeGeneration != myGen || (!force && st.manualDisconnect)
        };

        let preloadedListed = if wasManualDisconnect {
            match &self.account {
                Some(account) => Some(
                    account
                        .listRelayDevices(Some(self.localDeviceId.as_str()), None)
                        .await
                        .map_err(|err| {
                            ConnectFail::new(
                                StatusCode::from_u16(err.status())
                                    .unwrap_or(StatusCode::BAD_GATEWAY),
                                if err.status() >= 500 {
                                    "服务暂时不可用，请稍后再试"
                                } else {
                                    err.message()
                                },
                            )
                        })?,
                ),
                None => None,
            }
        } else {
            None
        };
        if isSuperseded() {
            return Ok(json!({ "synced": false, "reason": "superseded" }));
        }
        if wasManualDisconnect && !preloadedListed.as_ref().is_some_and(|l| l.signedIn) {
            return Ok(json!({ "synced": false, "reason": "unsigned" }));
        }

        let activeDirect = match &self.state.lock().active {
            Some(RemoteConnection::Direct(d)) => Some(d.clone()),
            _ => None,
        };
        if !forceRelay && let Some(direct) = activeDirect {
            let directOk = self.probeDirect(&direct).await;
            if isSuperseded() {
                return Ok(json!({ "synced": false, "reason": "superseded" }));
            }
            if directOk {
                let mut st = self.state.lock();
                st.online = Some(true);
                st.lastSuccess = nowMillis();
                return Ok(json!({
                    "synced": false,
                    "alreadyConnected": true,
                    "reason": "preferDirect",
                    "name": direct.name,
                    "url": direct.url,
                }));
            }
        }

        let savedDirectCandidate = {
            let st = self.state.lock();
            if st.active.is_none() {
                st.savedDirect.clone()
            } else {
                None
            }
        };
        if !forceRelay && let Some(savedDirect) = savedDirectCandidate {
            let directOk = self.probeDirect(&savedDirect).await;
            if isSuperseded() {
                return Ok(json!({ "synced": false, "reason": "superseded" }));
            }
            if directOk {
                let committed = self
                    .saveConnection(
                        Some(RemoteConnection::Direct(savedDirect.clone())),
                        false,
                        myGen,
                    )
                    .await?;
                if !committed {
                    return Ok(json!({ "synced": false, "reason": "superseded" }));
                }
                let me = Arc::clone(self);
                tokio::spawn(async move {
                    me.refreshConnection().await;
                });
                return Ok(json!({
                    "synced": true,
                    "mode": "remote",
                    "url": savedDirect.url,
                    "name": savedDirect.name,
                    "restart": "reload",
                }));
            }
        }

        let mut listed = match preloadedListed {
            Some(l) => l,
            None => match &self.account {
                Some(account) => account
                    .listRelayDevices(Some(self.localDeviceId.as_str()), None)
                    .await
                    .map_err(|err| {
                        ConnectFail::new(
                            StatusCode::from_u16(err.status()).unwrap_or(StatusCode::BAD_GATEWAY),
                            if err.status() >= 500 {
                                "服务暂时不可用，请稍后再试"
                            } else {
                                err.message()
                            },
                        )
                    })?,
                None => return Ok(json!({ "synced": false, "reason": "unsigned" })),
            },
        };
        if isSuperseded() {
            return Ok(json!({ "synced": false, "reason": "superseded" }));
        }
        if !listed.signedIn {
            return Ok(json!({ "synced": false, "reason": "unsigned" }));
        }
        if !listed.devices.is_empty() {
            self.enrichDevicesWithLanProbe(&mut listed).await;
        }
        if isSuperseded() {
            return Ok(json!({ "synced": false, "reason": "superseded" }));
        }

        let onlineCount = listed.devices.iter().filter(|d| d.online).count();
        let primaryDevice = listed
            .devices
            .iter()
            .find(|d| d.primary && d.online)
            .or_else(|| {
                listed
                    .devices
                    .iter()
                    .find(|d| !d.primaryDirectory.is_empty() && d.online)
            })
            .or_else(|| {
                if onlineCount == 1 {
                    listed.devices.iter().find(|d| d.online)
                } else {
                    None
                }
            })
            .cloned();

        let Some(primaryDevice) = primaryDevice else {
            return Ok(json!({ "synced": false, "reason": "noPrimary" }));
        };
        let alreadyOnPrimary = matches!(
            &self.state.lock().active,
            Some(RemoteConnection::Relay(r)) if r.deviceId == primaryDevice.deviceId
        );
        if alreadyOnPrimary {
            return Ok(json!({
                "synced": false,
                "alreadyConnected": true,
                "deviceId": primaryDevice.deviceId,
                "name": primaryDevice.name,
                "primaryDirectory": primaryDevice.primaryDirectory,
            }));
        }

        let Some(mut connected) = self
            .connectToRelayDevice(&primaryDevice.deviceId, myGen)
            .await?
        else {
            return Ok(json!({ "synced": false, "reason": "superseded" }));
        };
        if let Some(obj) = connected.as_object_mut() {
            obj.insert("synced".into(), Value::Bool(true));
        }
        Ok(connected)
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

enum DirectPairMode {
    Qr {
        code: String,
        fingerprint: String,
        expectedDeviceId: Option<String>,
    },
    Manual {
        code: Zeroizing<String>,
    },
}

struct ChangingResetGuard<'a> {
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

struct SyncingResetGuard<'a> {
    client: &'a RemoteClient,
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
