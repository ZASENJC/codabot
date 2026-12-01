//! Keychain-backed LAN TLS authority and Rustls 1.2+ HTTPS reverse proxy for `Relay`
//! (`lanTls.json` -> `lanTlsVault.json`) and `Direct` (`mobileLinkTls.json` ->
//! `mobileLinkTlsVault.json`). Private keys stay strictly inside the OS keychain and Rust
//! memory (`Zeroizing`), never exposed to Bun or written to `*Vault.json`.
#![allow(non_snake_case, non_upper_case_globals)]

pub mod cert;
pub mod client;
mod proxy;
mod server;
pub mod store;

pub use proxy::router;
pub use server::{ConnectionTagHandle, LanInboundHandler};
pub use store::deriveVaultProfile;

use crate::credentials::VaultError;
use serde::{Deserialize, Serialize};
use server::{ListenerStartConfig, ListenerTarget, RunningListener, startListener as spawnListener};
use std::{
    fmt,
    path::PathBuf,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use store::ensureProfileMaterial;
use tokio::sync::Mutex;
use zeroize::Zeroizing;

pub(crate) const serviceUnavailableMessage: &str = "服务暂时不可用，请稍后再试";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LanTlsProfile {
    Relay,
    Direct,
}

impl LanTlsProfile {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Relay => "relay",
            Self::Direct => "direct",
        }
    }

    pub fn validityDays(self) -> i64 {
        match self {
            Self::Relay => 365,
            Self::Direct => 3650,
        }
    }

    pub fn rotateWindowSecs(self) -> u64 {
        match self {
            Self::Relay => 7 * 86_400,
            Self::Direct => 24 * 3_600,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LanTlsError {
    status: u16,
    code: &'static str,
    message: String,
}

impl LanTlsError {
    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn badRequest(message: impl Into<String>) -> Self {
        Self {
            status: 400,
            code: "INVALID_REQUEST",
            message: message.into(),
        }
    }

    pub fn unauthorized() -> Self {
        Self {
            status: 401,
            code: "UNAUTHORIZED",
            message: "未授权的控制通道请求".to_owned(),
        }
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 409,
            code,
            message: message.into(),
        }
    }

    pub fn unavailable(code: &'static str) -> Self {
        Self {
            status: 503,
            code,
            message: serviceUnavailableMessage.to_owned(),
        }
    }

    pub fn unavailableWithMessage(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 503,
            code,
            message: message.into(),
        }
    }

    pub fn fromVault(err: VaultError) -> Self {
        match err {
            VaultError::Invalid | VaultError::TooLarge => Self::badRequest("凭据参数无效"),
            VaultError::Forbidden => Self::unavailable("KEYCHAIN_FORBIDDEN"),
            VaultError::Missing => Self::unavailable("KEYCHAIN_MISSING"),
            VaultError::Busy => Self::unavailable("KEYCHAIN_BUSY"),
            VaultError::Timeout => Self::unavailable("KEYCHAIN_TIMEOUT"),
            VaultError::Unavailable => Self::unavailable("KEYCHAIN_UNAVAILABLE"),
        }
    }
}

impl fmt::Display for LanTlsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{} {}] {}", self.status, self.code, self.message)
    }
}

impl std::error::Error for LanTlsError {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanTlsPublicCert {
    pub profile: LanTlsProfile,
    pub deviceId: String,
    pub serverName: String,
    pub cert: String,
    pub fingerprint: String,
    pub shortFingerprint: String,
    pub createdAt: u64,
    pub notBefore: u64,
    pub notAfter: u64,
}

#[derive(Debug, Clone)]
pub struct StartListenerOptions {
    pub profile: LanTlsProfile,
    pub deviceId: Option<String>,
    pub preferredPort: u16,
    pub allowFallbackPort: bool,
    pub upstreamPort: u16,
    pub lanProxySecret: Zeroizing<String>,
    pub forceRotate: bool,
}

#[derive(Clone)]
pub struct StartHandlerListenerOptions {
    pub profile: LanTlsProfile,
    pub deviceId: Option<String>,
    pub preferredPort: u16,
    pub allowFallbackPort: bool,
    pub forceRotate: bool,
    pub handler: Arc<dyn LanInboundHandler>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LanTlsListenerStatus {
    pub profile: LanTlsProfile,
    pub listening: bool,
    pub port: Option<u16>,
    pub upstreamPort: Option<u16>,
    pub activeConnections: usize,
    pub cert: Option<LanTlsPublicCert>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LanTlsStatusSnapshot {
    pub relay: LanTlsListenerStatus,
    pub direct: LanTlsListenerStatus,
}

struct ProfileSlot {
    cert: Option<LanTlsPublicCert>,
    listener: Option<RunningListener>,
}

impl ProfileSlot {
    fn new() -> Self {
        Self {
            cert: None,
            listener: None,
        }
    }

    fn snapshot(&self, profile: LanTlsProfile) -> LanTlsListenerStatus {
        match &self.listener {
            Some(listener) => LanTlsListenerStatus {
                profile,
                listening: true,
                port: Some(listener.port),
                upstreamPort: listener.upstreamPort,
                activeConnections: listener.activeConnectionCount(),
                cert: Some(listener.cert.clone()),
            },
            None => LanTlsListenerStatus {
                profile,
                listening: false,
                port: None,
                upstreamPort: None,
                activeConnections: 0,
                cert: self.cert.clone(),
            },
        }
    }
}

pub struct LanTlsManager {
    dataDir: PathBuf,
    vaultProfile: String,
    relay: Mutex<ProfileSlot>,
    direct: Mutex<ProfileSlot>,
}

impl LanTlsManager {
    pub fn new(dataDir: PathBuf, vaultProfile: String) -> Self {
        Self {
            dataDir,
            vaultProfile,
            relay: Mutex::new(ProfileSlot::new()),
            direct: Mutex::new(ProfileSlot::new()),
        }
    }

    fn slot(&self, profile: LanTlsProfile) -> &Mutex<ProfileSlot> {
        match profile {
            LanTlsProfile::Relay => &self.relay,
            LanTlsProfile::Direct => &self.direct,
        }
    }

    /// Ensure valid LAN TLS credentials exist for `profile` (migrating legacy file if needed).
    /// If a listener is already running for `profile`, hot-rotates its TLS certificate in place.
    pub async fn ensure(
        &self,
        profile: LanTlsProfile,
        deviceId: Option<&str>,
        forceRotate: bool,
    ) -> Result<LanTlsPublicCert, LanTlsError> {
        let mut slot = self.slot(profile).lock().await;
        let material = ensureProfileMaterial(
            &self.dataDir,
            &self.vaultProfile,
            profile,
            deviceId,
            forceRotate,
        )
        .await?;

        if let Some(listener) = slot.listener.as_mut() {
            listener.updateCert(material.publicCert.clone(), material.certifiedKey);
        }
        slot.cert = Some(material.publicCert.clone());
        Ok(material.publicCert)
    }

    /// Ensure credentials and start (or restart) the Rustls 1.2+ HTTPS listener for `profile`.
    pub async fn startListener(
        &self,
        options: StartListenerOptions,
    ) -> Result<LanTlsListenerStatus, LanTlsError> {
        self.startListenerInner(
            options.profile,
            options.deviceId.as_deref(),
            options.preferredPort,
            options.allowFallbackPort,
            options.forceRotate,
            ListenerTarget::UpstreamProxy {
                upstreamPort: options.upstreamPort,
                lanProxySecret: options.lanProxySecret,
            },
        )
        .await
    }

    /// Ensure credentials and start (or restart) the Rustls 1.2+ HTTPS listener delivering
    /// requests directly to an in-process Rust handler (no Bun loopback hop).
    pub async fn startHandlerListener(
        &self,
        options: StartHandlerListenerOptions,
    ) -> Result<LanTlsListenerStatus, LanTlsError> {
        self.startListenerInner(
            options.profile,
            options.deviceId.as_deref(),
            options.preferredPort,
            options.allowFallbackPort,
            options.forceRotate,
            ListenerTarget::InProcess(options.handler),
        )
        .await
    }

    async fn startListenerInner(
        &self,
        profile: LanTlsProfile,
        deviceId: Option<&str>,
        preferredPort: u16,
        allowFallbackPort: bool,
        forceRotate: bool,
        target: ListenerTarget,
    ) -> Result<LanTlsListenerStatus, LanTlsError> {
        let mut slot = self.slot(profile).lock().await;

        let material = ensureProfileMaterial(
            &self.dataDir,
            &self.vaultProfile,
            profile,
            deviceId,
            forceRotate,
        )
        .await?;

        let samePortRestart = slot
            .listener
            .as_ref()
            .is_some_and(|existing| existing.port == preferredPort);
        if samePortRestart && let Some(previous) = slot.listener.take() {
            let _ = previous.stop();
        }

        let running = spawnListener(ListenerStartConfig {
            profile,
            preferredPort,
            allowFallbackPort,
            target,
            publicCert: material.publicCert.clone(),
            certifiedKey: material.certifiedKey,
        })
        .await?;

        if let Some(previous) = slot.listener.take() {
            let _ = previous.stop();
        }
        slot.cert = Some(material.publicCert);
        slot.listener = Some(running);
        Ok(slot.snapshot(profile))
    }

    /// Stop the listener for `profile` and immediately abort all active connections.
    pub async fn stopListener(&self, profile: LanTlsProfile) -> usize {
        let mut slot = self.slot(profile).lock().await;
        match slot.listener.take() {
            Some(listener) => listener.stop(),
            None => 0,
        }
    }

    /// Immediately abort active connections for `profile` matching `tag` (or all if `None`).
    pub async fn disconnect(&self, profile: LanTlsProfile, tag: Option<&str>) -> usize {
        let slot = self.slot(profile).lock().await;
        match slot.listener.as_ref() {
            Some(listener) => listener.disconnect(tag),
            None => 0,
        }
    }

    /// Return current status of both `relay` and `direct` listeners.
    pub async fn status(&self) -> LanTlsStatusSnapshot {
        let relay = self.relay.lock().await.snapshot(LanTlsProfile::Relay);
        let direct = self.direct.lock().await.snapshot(LanTlsProfile::Direct);
        LanTlsStatusSnapshot { relay, direct }
    }

    /// Stop all listeners and immediately abort all active connections.
    pub async fn shutdownAll(&self) {
        let _ = self.stopListener(LanTlsProfile::Relay).await;
        let _ = self.stopListener(LanTlsProfile::Direct).await;
    }
}

pub(crate) fn nowMillis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
