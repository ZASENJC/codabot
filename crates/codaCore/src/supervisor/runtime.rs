//! Per-generation delegated Rust resource container and long-lived Gateway host.
#![allow(non_snake_case, non_upper_case_globals)]
use crate::{
    desktopAccount::{DesktopAccountAuthority, RelayAgent},
    gateway::{Gateway, GatewayUpstream},
    lanTls::LanTlsManager,
    lease::{LeaseOutcome, Leases},
    offlineProviders::OfflineProviderProxy,
    storage::{StorageError, WriteQueue},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use parking_lot::Mutex;
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    collections::HashMap,
    io, mem,
    path::{Path, PathBuf},
    sync::Arc,
};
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

/// 某一代 Bun 经私有控制通道认领的工作区租约。Bun 退出时只撤销这里登记的，
/// 原生回合自行认领的租约不在表中，留到宿主退出时由宿主统一释放。
#[derive(Clone, Default)]
pub struct SidecarLeases(Arc<Mutex<HashMap<(PathBuf, String), Leases>>>);

impl SidecarLeases {
    pub fn claim(
        &self,
        workspace: &Path,
        client: &str,
        label: &str,
        force: bool,
    ) -> Result<LeaseOutcome, StorageError> {
        let lease = Leases::openWithLabel(workspace, client, label)?;
        let outcome = lease.claimDetailed(force);
        if matches!(outcome, LeaseOutcome::Granted { .. }) {
            self.0
                .lock()
                .insert((workspace.to_owned(), client.to_owned()), lease);
        }
        Ok(outcome)
    }

    pub fn release(&self, workspace: &Path, client: &str) -> Result<(), StorageError> {
        Leases::open(workspace, client)?.release();
        self.0
            .lock()
            .remove(&(workspace.to_owned(), client.to_owned()));
        Ok(())
    }

    /// `Leases::release` 只在持有者仍是该 client 时生效，已被他端接管的不受影响。
    fn releaseAll(&self) {
        for lease in mem::take(&mut *self.0.lock()).into_values() {
            lease.release();
        }
    }
}

/// Owns all per-generation Rust delegated services for one Bun sidecar generation.
#[derive(Default)]
pub struct GenerationResources {
    pub providerProxy: Option<OfflineProviderProxy>,
    pub fileQueueOwner: Option<String>,
    pub accountAuthority: Option<Arc<DesktopAccountAuthority>>,
    pub relayAgent: Option<Arc<RelayAgent>>,
    pub lanTlsManager: Option<Arc<LanTlsManager>>,
    sidecarLeases: SidecarLeases,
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
            sidecarLeases: SidecarLeases::default(),
            active: true,
        }
    }

    /// 交给该代 Bun 的租约控制通道使用，认领结果登记到本代。
    pub fn sidecarLeases(&self) -> SidecarLeases {
        self.sidecarLeases.clone()
    }

    /// Idempotently shuts down this Bun generation's delegated services in dependency order:
    /// 1. `LanTlsManager::shutdownAll`
    /// 2. `RelayAgent::stop`
    /// 3. drop `OfflineProviderProxy`
    /// 4. `WriteQueue::global().releaseOwner` for this generation's owner
    /// 5. release the leases this generation claimed over its control channel
    /// 6. drop this generation's `DesktopAccountAuthority` reference
    ///
    /// Native-turn leases are kept; the host calls `Leases::releaseAll()` itself when it exits.
    pub fn shutdownSidecar(&mut self, handle: &Handle) {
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
        self.sidecarLeases.releaseAll();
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

    /// Binds the gateway on an ephemeral loopback port, lets the composition root inject native
    /// routes and the static page once, then serves until host shutdown, returning the stable
    /// `publicPort`. Bun restarts only swap the upstream, so the port and native routes persist.
    pub fn ensureStartedWith(
        &mut self,
        handle: &Handle,
        configure: impl FnOnce(Gateway) -> Gateway,
    ) -> io::Result<u16> {
        // 已在服务的网关无法再注入路由；静默沿用会让新装配的原生路由失效。
        if self.running.is_some() {
            return Err(io::Error::other("桌面入口閘道已啟動，不能重新裝配"));
        }
        let gateway = configure(handle.block_on(Gateway::bindDetached())?);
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
