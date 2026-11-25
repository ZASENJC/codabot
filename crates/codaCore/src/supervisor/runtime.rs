//! Per-generation delegated Rust resource container and long-lived Gateway host.
#![allow(non_snake_case, non_upper_case_globals)]
use crate::{
    desktopAccount::{DesktopAccountAuthority, RelayAgent},
    gateway::{Gateway, GatewayUpstream},
    lanTls::LanTlsManager,
    lease::Leases,
    offlineProviders::OfflineProviderProxy,
    storage::WriteQueue,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::rand::{SecureRandom, SystemRandom};
use std::{io, sync::Arc};
use tokio::{runtime::Handle, sync::oneshot, task::JoinHandle};
use zeroize::Zeroizing;

/// Generates a fresh 256-bit cryptographically random internal authentication token (43-char base64url).
pub fn generateInternalAuthToken() -> io::Result<String> {
    let rng = SystemRandom::new();
    let mut bytes = Zeroizing::new([0u8; 32]);
    rng.fill(&mut *bytes)
        .map_err(|_| io::Error::other("無法產生隨機內部認證權杖"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes.as_slice()))
}

/// Owns all per-generation Rust delegated services for one Bun sidecar generation.
#[derive(Default)]
pub struct GenerationResources {
    pub providerProxy: Option<OfflineProviderProxy>,
    pub fileQueueOwner: Option<String>,
    pub accountAuthority: Option<Arc<DesktopAccountAuthority>>,
    pub relayAgent: Option<Arc<RelayAgent>>,
    pub lanTlsManager: Option<Arc<LanTlsManager>>,
    active: bool,
}

impl GenerationResources {
    pub fn new(
        providerProxy: OfflineProviderProxy,
        fileQueueOwner: String,
        accountAuthority: Option<Arc<DesktopAccountAuthority>>,
        relayAgent: Option<Arc<RelayAgent>>,
        lanTlsManager: Arc<LanTlsManager>,
    ) -> Self {
        Self {
            providerProxy: Some(providerProxy),
            fileQueueOwner: Some(fileQueueOwner),
            accountAuthority,
            relayAgent,
            lanTlsManager: Some(lanTlsManager),
            active: true,
        }
    }

    /// Idempotently shuts down and releases all delegated services in dependency order:
    /// 1. `LanTlsManager::shutdownAll`
    /// 2. `RelayAgent::stop`
    /// 3. drop `OfflineProviderProxy`
    /// 4. `WriteQueue::global().releaseOwner`
    /// 5. `Leases::releaseAll()`
    /// 6. drop `DesktopAccountAuthority`
    pub fn shutdown(&mut self, handle: &Handle) {
        let hadAny = self.active
            || self.lanTlsManager.is_some()
            || self.relayAgent.is_some()
            || self.providerProxy.is_some()
            || self.fileQueueOwner.is_some()
            || self.accountAuthority.is_some();
        if !hadAny {
            return;
        }
        self.active = false;
        if let Some(manager) = self.lanTlsManager.take() {
            handle.block_on(manager.shutdownAll());
        }
        if let Some(agent) = self.relayAgent.take() {
            handle.block_on(agent.stop());
        }
        self.providerProxy.take();
        if let Some(owner) = self.fileQueueOwner.take() {
            WriteQueue::global().releaseOwner(&owner);
        }
        let _ = Leases::releaseAll();
        self.accountAuthority.take();
    }
}

struct RunningGateway {
    port: u16,
    upstream: GatewayUpstream,
    shutdownTx: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

/// Manages a long-lived `Gateway` instance whose `publicPort` stays stable across Bun crash restarts.
#[derive(Default)]
pub struct GatewayHost {
    running: Option<RunningGateway>,
}

impl GatewayHost {
    pub fn new() -> Self {
        Self { running: None }
    }

    /// Starts the gateway listener on an ephemeral loopback port if not already running,
    /// returning the stable `publicPort`.
    pub fn ensureStarted(&mut self, handle: &Handle) -> io::Result<u16> {
        if let Some(ref running) = self.running {
            return Ok(running.port);
        }
        let gateway = handle.block_on(Gateway::bindDetached())?;
        let port = gateway.port();
        let upstream = gateway.upstream();
        let (shutdownTx, shutdownRx) = oneshot::channel::<()>();
        let task = handle.spawn(async move {
            let _ = gateway
                .serve(async move {
                    let _ = shutdownRx.await;
                })
                .await;
        });
        self.running = Some(RunningGateway {
            port,
            upstream,
            shutdownTx: Some(shutdownTx),
            task: Some(task),
        });
        Ok(port)
    }

    pub fn port(&self) -> Option<u16> {
        self.running.as_ref().map(|g| g.port)
    }

    pub fn attachUpstream(
        &self,
        bunPort: u16,
        internalAuthToken: Option<String>,
    ) -> io::Result<u16> {
        let Some(ref running) = self.running else {
            return Err(io::Error::other("桌面入口閘道尚未啟動"));
        };
        running.upstream.setUpstream(bunPort, internalAuthToken)?;
        Ok(running.port)
    }

    pub fn detachUpstream(&self) {
        if let Some(ref running) = self.running {
            running.upstream.clearUpstream();
        }
    }

    /// Idempotently detaches upstream, closes the listener and all active connections, and waits for exit.
    pub fn shutdown(&mut self, handle: &Handle) {
        let Some(mut running) = self.running.take() else {
            return;
        };
        running.upstream.clearUpstream();
        if let Some(tx) = running.shutdownTx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = running.task.take() {
            let _ = handle.block_on(task);
        }
    }
}
