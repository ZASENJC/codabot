//! One instance per trusted invocation. Dropping the invocation drops its work.
#![allow(non_snake_case, non_upper_case_globals)] // Coda 自有名稱統一使用小駝峰。
pub mod asr;
pub mod browser;
pub mod control;
mod fetch;
pub mod ffmpeg;
pub mod fs;
pub mod kv;
pub mod lease;
pub mod request;
pub mod routes;
pub mod secret;
pub mod service;
pub mod session;
pub mod socket;
mod ws;

pub use routes::{
    RouteBridge, RouteContext, maxRouteChunkBytes, maxRouteHeaders, maxRouteReplyBodyBytes,
    maxRoutesPerRegistration,
};

pub use asr::{
    AsrAttachment, AsrBridge, AsrContext, AsrWireIn, AsrWireOut, BunAsrBridge, defaultAsrTimeout,
    isValidAsrLang, maxAsrInputBytes, maxAsrOutputTextBytes, maxPendingAsrCalls,
};
pub use browser::{
    BrowserBridge, BrowserContext, BrowserWireIn, BrowserWireOut, BunBrowserBridge,
    defaultBrowserTimeout, maxBrowserScreenshotWireBytes, maxPendingBrowserCalls,
};
pub use fetch::{publicIp, publicName};
pub use ffmpeg::{
    BunFfmpegBridge, FfmpegAttachment, FfmpegBridge, FfmpegContext, FfmpegWireIn, FfmpegWireOut,
    defaultFfmpegProbeTimeout, defaultFfmpegRunTimeout, filterAllowedOptions,
    filterOptionBaseNames, forbiddenInputExtensions, inputFormats, maxPendingFfmpegCalls,
    optionFlags, optionValues, outputFormats, validateProbeArgs,
};
pub use fs::{FsLimits, FsMounts, WriteGuard};
pub use kv::{KvScope, KvStore};
pub use secret::VaultContext;
pub use service::{
    BoxFuture, BunServiceBridge, ServiceBridge, ServiceContext, ServiceWireIn, ServiceWireOut,
    isAllowedServiceAction, sanitizeFailure,
};
pub use session::{
    EmitOutcome, InstanceEventEmitter, InstanceRegistry, InstanceSession, InstanceSubscription,
};
pub use ws::connectTlsWss;

use coda_contracts::{
    HostBrowserInputAction, HostCall, HostCapabilities, HostCapabilitiesNetworkCredentialsItem,
    HostEvent, HostFailure, HostServiceInputService, JsonValue,
};
use coda_core::{credentials::Vault, lease::Leases};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use tokio::sync::watch;

struct ServiceAttachment {
    context: ServiceContext,
    bridge: Arc<dyn ServiceBridge>,
}

struct BrowserAttachment {
    context: BrowserContext,
    bridge: Arc<dyn BrowserBridge>,
}

pub struct Invocation {
    origins: HashSet<String>,
    extra: Arc<OnceLock<String>>,
    /// 内置插件随已审查调用绑定的单次只读公网 HTTPS origin（与主人授权卡 `extra` 完全分离）：
    /// 仅用于无凭据、无正文的 GET/HEAD（含 FetchStream），绝不用于 POST、凭据或 SocketOpen。
    readonlyRequestOrigin: Option<String>,
    websocketAllowed: bool,
    log: bool,
    events: bool,
    randomAllowed: bool,
    leaseAllowed: bool,
    ownedLeases: Arc<StdMutex<lease::OwnedLeases>>,
    secretStoreAllowed: bool,
    allowedCredentials: HashSet<HostCapabilitiesNetworkCredentialsItem>,
    vault: Option<Vault>,
    kvAllowed: bool,
    kv: Option<KvStore>,
    allowedServices: HashSet<HostServiceInputService>,
    services: Option<ServiceAttachment>,
    allowedBrowserActions: HashSet<HostBrowserInputAction>,
    browser: Option<BrowserAttachment>,
    ffmpeg: Option<ffmpeg::FfmpegAttachment>,
    asr: Option<asr::AsrAttachment>,
    fs: Option<fs::FsAttachment>,
    routes: Option<routes::RouteAttachment>,
    session: Option<Arc<InstanceSession>>,
    revokeHookId: Option<u64>,
    revokeTx: Arc<watch::Sender<bool>>,
    sessionEmitter: Option<InstanceEventEmitter>,
    fetchStreams: Arc<fetch::FetchStreams>,
    managedSockets: Arc<ws::ManagedSockets>,
}

impl Drop for Invocation {
    fn drop(&mut self) {
        let _ = self.revokeTx.send(true);
        if let (Some(session), Some(hookId)) = (self.session.take(), self.revokeHookId.take()) {
            session.removeRevokeHook(hookId);
        }
        self.fetchStreams.closeAll();
        self.managedSockets.closeAll();
        lease::releaseAll(&self.ownedLeases, true);
    }
}

pub struct Output {
    pub value: JsonValue,
    pub event: Option<HostEvent>,
}

pub(crate) fn failure(status: i64, code: &'static str, message: &'static str) -> HostFailure {
    HostFailure {
        status,
        code: code.try_into().expect("static host code"),
        message: message.into(),
    }
}

pub(crate) fn forbidden() -> HostFailure {
    failure(
        403,
        "FORBIDDEN",
        "Capability not granted for this invocation",
    )
}

impl Invocation {
    /// `granted` is computed by trusted Rust for this caller, account and device.
    /// Neither manifest requests nor approval data come from the plugin socket.
    pub fn new(declared: &HostCapabilities, granted: &HostCapabilities) -> Self {
        let mut origins = HashSet::new();
        let mut websocketAllowed = false;
        if let (Some(requested), Some(approved)) = (&declared.network, &granted.network) {
            for origin in &requested.origins {
                if approved.origins.contains(origin) && fetch::validOrigin(origin) {
                    origins.insert(origin.to_string());
                }
            }
            websocketAllowed =
                requested.websocket == Some(true) && approved.websocket == Some(true);
        }
        Self {
            origins,
            extra: Arc::default(),
            readonlyRequestOrigin: None,
            websocketAllowed,
            log: declared.log == Some(true) && granted.log == Some(true),
            events: declared.events == Some(true) && granted.events == Some(true),
            randomAllowed: declared.random == Some(true) && granted.random == Some(true),
            leaseAllowed: false,
            ownedLeases: Arc::new(StdMutex::new(lease::OwnedLeases::default())),
            secretStoreAllowed: false,
            allowedCredentials: HashSet::new(),
            vault: None,
            kvAllowed: false,
            kv: None,
            allowedServices: HashSet::new(),
            services: None,
            allowedBrowserActions: HashSet::new(),
            browser: None,
            ffmpeg: None,
            asr: None,
            fs: None,
            routes: None,
            session: None,
            revokeHookId: None,
            revokeTx: Arc::new(watch::channel(false).0),
            sessionEmitter: None,
            fetchStreams: Arc::new(fetch::FetchStreams::new()),
            managedSockets: Arc::new(ws::ManagedSockets::new()),
        }
    }

    /// 仅供可信宿主为“随包内置插件的单次已审查工具调用”绑定唯一只读公网 HTTPS origin（与主人授权卡 `extra` 分离）。
    /// 须同时满足 `declared` 与 `granted` 均开启 `network.request_origin` 且 origin 通过 `fetch::validOrigin` 校验，
    /// 只能绑定一次，不持久、不跨调用；仅放行无凭据、无正文的 GET/HEAD（含 FetchStream），不放行 POST 或 SocketOpen。
    pub fn attachReadonlyRequestOrigin(
        mut self,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        origin: &str,
    ) -> Self {
        let allowed = self.readonlyRequestOrigin.is_none()
            && declared
                .network
                .as_ref()
                .is_some_and(|n| n.request_origin == Some(true))
            && granted
                .network
                .as_ref()
                .is_some_and(|n| n.request_origin == Some(true));
        if allowed && origin.len() <= 2048 && fetch::validOrigin(origin) {
            self.readonlyRequestOrigin = Some(origin.to_owned());
        }
        self
    }

    /// Creates an invocation with trusted workspace lease control enabled when both
    /// `declared.lease` and `granted.lease` are `Some(true)`.
    pub fn withLeases(
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        leases: Leases,
    ) -> Self {
        Self::new(declared, granted).attachLeases(declared, granted, leases)
    }

    /// Attaches trusted workspace lease control to an existing invocation.
    pub fn attachLeases(
        mut self,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        leases: Leases,
    ) -> Self {
        self.leaseAllowed = declared.lease == Some(true) && granted.lease == Some(true);
        self.ownedLeases
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .attach(Arc::new(leases));
        self
    }

    /// Creates an invocation with a host-trusted `Vault::plugin` namespace for `secretStore.*`
    /// and credentialed `fetch` (`PluginAccount`).
    pub fn withVault(
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: VaultContext,
    ) -> Result<Self, HostFailure> {
        Self::new(declared, granted).attachVault(declared, granted, context)
    }

    /// Attaches a host-trusted `Vault::plugin` namespace to an existing invocation.
    pub fn attachVault(
        mut self,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: VaultContext,
    ) -> Result<Self, HostFailure> {
        let vault = context.openVault()?;
        self.secretStoreAllowed =
            declared.secret_store == Some(true) && granted.secret_store == Some(true);
        self.allowedCredentials = secret::intersectCredentials(&declared.network, &granted.network);
        self.vault = Some(vault);
        Ok(self)
    }

    /// Creates an invocation with an instance-scoped private KV store enabled when both
    /// `declared.kv` and `granted.kv` are `Some(true)`.
    pub fn withKv(declared: &HostCapabilities, granted: &HostCapabilities, kv: KvStore) -> Self {
        Self::new(declared, granted).attachKv(declared, granted, kv)
    }

    /// Attaches an instance-scoped private KV store to an existing invocation.
    pub fn attachKv(
        mut self,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        kv: KvStore,
    ) -> Self {
        self.kvAllowed = declared.kv == Some(true) && granted.kv == Some(true);
        self.kv = Some(kv);
        self
    }

    /// Creates an invocation with trusted `service` dispatch enabled for the intersection
    /// of `declared.services` and `granted.services`.
    pub fn withServices(
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: ServiceContext,
        bridge: Arc<dyn ServiceBridge>,
    ) -> Self {
        Self::new(declared, granted).attachServices(declared, granted, context, bridge)
    }

    /// Attaches trusted `service` dispatch to an existing invocation (e.g. combined with browser).
    pub fn attachServices(
        mut self,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: ServiceContext,
        bridge: Arc<dyn ServiceBridge>,
    ) -> Self {
        self.allowedServices = service::intersectServices(&declared.services, &granted.services);
        self.services = Some(ServiceAttachment { context, bridge });
        self
    }

    /// Creates an invocation with trusted `browser` dispatch enabled for the intersection
    /// of `declared.browser` and `granted.browser`.
    pub fn withBrowser(
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: BrowserContext,
        bridge: Arc<dyn BrowserBridge>,
    ) -> Self {
        Self::new(declared, granted).attachBrowser(declared, granted, context, bridge)
    }

    /// Attaches trusted `browser` dispatch to an existing invocation (e.g. combined with services).
    pub fn attachBrowser(
        mut self,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: BrowserContext,
        bridge: Arc<dyn BrowserBridge>,
    ) -> Self {
        self.allowedBrowserActions =
            browser::intersectBrowserActions(&declared.browser, &granted.browser);
        self.browser = Some(BrowserAttachment { context, bridge });
        self
    }

    /// Creates an invocation with trusted `ffmpeg` dispatch enabled when both
    /// `declared.ffmpeg` and `granted.ffmpeg` are `Some(true)`.
    pub fn withFfmpeg(
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: FfmpegContext,
        bridge: Arc<dyn FfmpegBridge>,
    ) -> Self {
        Self::new(declared, granted).attachFfmpeg(declared, granted, context, bridge)
    }

    /// Attaches trusted `ffmpeg` dispatch to an existing invocation.
    pub fn attachFfmpeg(
        mut self,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: FfmpegContext,
        bridge: Arc<dyn FfmpegBridge>,
    ) -> Self {
        self.ffmpeg = Some(FfmpegAttachment::new(declared, granted, context, bridge));
        self
    }

    /// Creates an invocation with trusted `asr` dispatch enabled when both
    /// `declared.asr` and `granted.asr` are `Some(true)`.
    pub fn withAsr(
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: AsrContext,
        bridge: Arc<dyn AsrBridge>,
    ) -> Self {
        Self::new(declared, granted).attachAsr(declared, granted, context, bridge)
    }

    /// Attaches trusted `asr` dispatch to an existing invocation.
    pub fn attachAsr(
        mut self,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: AsrContext,
        bridge: Arc<dyn AsrBridge>,
    ) -> Self {
        self.asr = Some(AsrAttachment::new(declared, granted, context, bridge));
        self
    }

    /// Creates an invocation with scoped filesystem mounts enabled for `declared.fs ∩ granted.fs`.
    /// When `restricted` is true, all mounts are discarded and every `fs.*` call returns 403.
    pub fn withFs(
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        mounts: FsMounts,
        restricted: bool,
    ) -> Self {
        Self::new(declared, granted).attachFs(declared, granted, mounts, restricted)
    }

    /// Attaches scoped filesystem mounts to an existing invocation using default limits.
    pub fn attachFs(
        self,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        mounts: FsMounts,
        restricted: bool,
    ) -> Self {
        self.attachFsWithLimits(declared, granted, mounts, restricted, FsLimits::default())
    }

    /// Attaches scoped filesystem mounts to an existing invocation with custom limits
    /// clamped to the hard caps in `FsLimits`.
    pub fn attachFsWithLimits(
        mut self,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        mounts: FsMounts,
        restricted: bool,
        limits: FsLimits,
    ) -> Self {
        self.fs = Some(fs::FsAttachment::new(
            &declared.fs,
            &granted.fs,
            mounts,
            restricted,
            limits,
        ));
        self
    }

    /// Attaches instance-scoped loopback route control enabled for `declared.routes ∩ granted.routes`.
    pub fn attachRoutes(
        mut self,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: RouteContext,
        bridge: Arc<dyn RouteBridge>,
    ) -> Self {
        self.routes = Some(routes::RouteAttachment::new(
            &declared.routes,
            &granted.routes,
            context,
            bridge,
        ));
        self
    }

    /// Attaches an `InstanceSession` so `events.publish` and managed WSS sockets register
    /// ownership and push events into the session, and `session.revoke()` immediately closes
    /// all active fetch streams, managed sockets, and workspace leases.
    pub fn withSession(mut self, session: Arc<InstanceSession>) -> Self {
        if let (Some(prevSession), Some(prevId)) = (self.session.take(), self.revokeHookId.take()) {
            prevSession.removeRevokeHook(prevId);
        }
        let streams = Arc::downgrade(&self.fetchStreams);
        let sockets = Arc::downgrade(&self.managedSockets);
        let leases = Arc::downgrade(&self.ownedLeases);
        let revokeTx = Arc::downgrade(&self.revokeTx);
        let hookId = session.onRevokeWithId(move || {
            if let Some(revokeTx) = revokeTx.upgrade() {
                let _ = revokeTx.send(true);
            }
            if let Some(streams) = streams.upgrade() {
                streams.closeAll();
            }
            if let Some(sockets) = sockets.upgrade() {
                sockets.closeAll();
            }
            if let Some(leases) = leases.upgrade() {
                lease::releaseAll(&leases, true);
            }
        });
        self.revokeHookId = hookId;
        self.sessionEmitter = Some(session.emitter());
        self.session = Some(session);
        self
    }

    /// Attaches a per-instance event emitter so `events.publish` delivers directly to
    /// the owning `InstanceSession` (single delivery path: `Output.event` is omitted to
    /// avoid duplicate forwarding when `InstanceSession::takeEventReceiver` feeds `EventHub`).
    pub fn withSessionEmitter(mut self, emitter: InstanceEventEmitter) -> Self {
        self.sessionEmitter = Some(emitter);
        self
    }

    pub async fn call(&self, call: HostCall) -> Result<Output, HostFailure> {
        if self.session.as_ref().is_some_and(|s| s.isRevoked()) {
            return Err(failure(
                409,
                "INSTANCE_REVOKED",
                "Plugin instance has been unloaded",
            ));
        }
        let mut event = None;
        let value = match call {
            HostCall::FsStat {
                version: 1, input, ..
            } => {
                let Some(fs) = &self.fs else {
                    return Err(forbidden());
                };
                fs.stat(input).await?
            }
            HostCall::FsRead {
                version: 1, input, ..
            } => {
                let Some(fs) = &self.fs else {
                    return Err(forbidden());
                };
                fs.read(input).await?
            }
            HostCall::FsList {
                version: 1, input, ..
            } => {
                let Some(fs) = &self.fs else {
                    return Err(forbidden());
                };
                fs.list(input).await?
            }
            HostCall::FsGlob {
                version: 1, input, ..
            } => {
                let Some(fs) = &self.fs else {
                    return Err(forbidden());
                };
                fs.glob(input).await?
            }
            HostCall::FsWrite {
                version: 1, input, ..
            } => {
                let Some(fs) = &self.fs else {
                    return Err(forbidden());
                };
                fs.write(input).await?
            }
            HostCall::FsMkdir {
                version: 1, input, ..
            } => {
                let Some(fs) = &self.fs else {
                    return Err(forbidden());
                };
                fs.mkdir(input).await?
            }
            HostCall::FsRemove {
                version: 1, input, ..
            } => {
                let Some(fs) = &self.fs else {
                    return Err(forbidden());
                };
                fs.remove(input).await?
            }
            HostCall::FsCopy {
                version: 1, input, ..
            } => {
                let Some(fs) = &self.fs else {
                    return Err(forbidden());
                };
                fs.copy(input).await?
            }
            HostCall::FsMove {
                version: 1, input, ..
            } => {
                let Some(fs) = &self.fs else {
                    return Err(forbidden());
                };
                fs.moveEntry(input).await?
            }
            HostCall::Fetch {
                version: 1, input, ..
            } => {
                fetch::read(
                    input,
                    &self.origins,
                    self.extra.get(),
                    self.readonlyRequestOrigin.as_ref(),
                    &self.allowedCredentials,
                    self.vault.as_ref(),
                )
                .await?
            }
            HostCall::FetchStream {
                version: 1, input, ..
            } => {
                self.fetchStreams
                    .open(
                        input,
                        &self.origins,
                        self.extra.get(),
                        self.readonlyRequestOrigin.as_ref(),
                        &self.allowedCredentials,
                        self.vault.as_ref(),
                    )
                    .await?
            }
            HostCall::FetchRead {
                version: 1, input, ..
            } => self.fetchStreams.read(input).await?,
            HostCall::FetchClose {
                version: 1, input, ..
            } => self.fetchStreams.close(input).await?,
            HostCall::SocketOpen {
                version: 1, input, ..
            } if self.websocketAllowed => {
                self.managedSockets
                    .open(
                        input,
                        &self.origins,
                        self.extra.get(),
                        &self.allowedCredentials,
                        self.vault.as_ref(),
                        self.session.as_ref(),
                        self.sessionEmitter.as_ref(),
                    )
                    .await?
            }
            HostCall::SocketSend {
                version: 1, input, ..
            } if self.websocketAllowed => self.managedSockets.send(input).await?,
            HostCall::SocketClose {
                version: 1, input, ..
            } if self.websocketAllowed => self.managedSockets.close(input).await?,
            HostCall::SocketAuthenticate {
                version: 1, input, ..
            } if self.websocketAllowed => {
                self.managedSockets
                    .authenticate(
                        input,
                        &self.origins,
                        &self.allowedCredentials,
                        self.vault.as_ref(),
                    )
                    .await?
            }
            HostCall::LeaseClaim { version: 1, .. } if self.leaseAllowed => {
                lease::claim(&self.ownedLeases)?
            }
            HostCall::LeaseRenew { version: 1, .. } if self.leaseAllowed => {
                lease::renew(&self.ownedLeases)?
            }
            HostCall::LeaseRelease { version: 1, .. } if self.leaseAllowed => {
                lease::release(&self.ownedLeases)?
            }
            HostCall::SecretStoreBind {
                version: 1, input, ..
            } if self.secretStoreAllowed => {
                let Some(vault) = &self.vault else {
                    return Err(forbidden());
                };
                secret::bind(vault, &self.origins, input).await?
            }
            HostCall::SecretStoreRemove {
                version: 1, input, ..
            } if self.secretStoreAllowed => {
                let Some(vault) = &self.vault else {
                    return Err(forbidden());
                };
                secret::remove(vault, input).await?
            }
            HostCall::KvGet {
                version: 1, input, ..
            } if self.kvAllowed => {
                let Some(kv) = &self.kv else {
                    return Err(forbidden());
                };
                kv.get(input).await?
            }
            HostCall::KvSet {
                version: 1, input, ..
            } if self.kvAllowed => {
                let Some(kv) = &self.kv else {
                    return Err(forbidden());
                };
                kv.set(input).await?
            }
            HostCall::KvRemove {
                version: 1, input, ..
            } if self.kvAllowed => {
                let Some(kv) = &self.kv else {
                    return Err(forbidden());
                };
                kv.remove(input).await?
            }
            HostCall::Log {
                version: 1, input, ..
            } if self.log => {
                // Free-form text and fields may both contain credentials. Only log the typed level.
                eprintln!("[codaHost] {} [redacted]", input.level);
                Value::Null
            }
            HostCall::EventsPublish {
                version: 1, input, ..
            } if self.events => {
                if input.topic.encode_utf16().count() > 256 {
                    return Err(failure(400, "INVALID_INPUT", "Invalid event topic"));
                }
                let published = HostEvent::Event {
                    topic: input.topic,
                    payload: input.payload,
                };
                if let Some(emitter) = &self.sessionEmitter {
                    let _ = emitter.emit(published);
                } else {
                    event = Some(published);
                }
                Value::Null
            }
            HostCall::Service {
                version: 1, input, ..
            } => {
                let Some(attachment) = &self.services else {
                    return Err(forbidden());
                };
                service::validateServiceInput(&self.allowedServices, &attachment.context, &input)?;
                attachment
                    .bridge
                    .call(&attachment.context, input)
                    .await
                    .map_err(service::sanitizeFailure)?
            }
            HostCall::Browser {
                version: 1, input, ..
            } => {
                let Some(attachment) = &self.browser else {
                    return Err(forbidden());
                };
                browser::validateBrowserInput(
                    &self.allowedBrowserActions,
                    &attachment.context,
                    &input,
                )?;
                let action = input.action;
                let value = attachment
                    .bridge
                    .call(&attachment.context, input)
                    .await
                    .map_err(service::sanitizeFailure)?;
                browser::checkScreenshotWireSize(action, &value)?;
                value
            }
            HostCall::Ffmpeg {
                version: 1, input, ..
            } => {
                let Some(attachment) = &self.ffmpeg else {
                    return Err(forbidden());
                };
                attachment
                    .execute(self.fs.as_ref(), self.revokeTx.subscribe(), input)
                    .await?
            }
            HostCall::Asr {
                version: 1, input, ..
            } => {
                let Some(attachment) = &self.asr else {
                    return Err(forbidden());
                };
                attachment
                    .execute(self.fs.as_ref(), self.revokeTx.subscribe(), input)
                    .await?
            }
            HostCall::RoutesRegister {
                version: 1, input, ..
            } => {
                let Some(routes) = &self.routes else {
                    return Err(forbidden());
                };
                routes.register(self.session.as_ref(), input).await?
            }
            HostCall::RoutesReply {
                version: 1, input, ..
            } => {
                let Some(routes) = &self.routes else {
                    return Err(forbidden());
                };
                routes.reply(input).await?
            }
            HostCall::RoutesChunk {
                version: 1, input, ..
            } => {
                let Some(routes) = &self.routes else {
                    return Err(forbidden());
                };
                routes.chunk(input).await?
            }
            HostCall::RoutesRemove {
                version: 1, input, ..
            } => {
                let Some(routes) = &self.routes else {
                    return Err(forbidden());
                };
                routes.remove(input).await?
            }
            HostCall::Random {
                version: 1, input, ..
            } if self.randomAllowed => {
                let len = input.length.get() as usize;
                if !(1..=65536).contains(&len) {
                    return Err(failure(400, "INVALID_INPUT", "Invalid random byte length"));
                }
                let mut buf = vec![0u8; len];
                ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut buf)
                    .map_err(|_| failure(503, "UNAVAILABLE", "Random source unavailable"))?;
                Value::String(base64::Engine::encode(
                    &base64::engine::general_purpose::STANDARD,
                    &buf,
                ))
            }
            _ => return Err(forbidden()),
        };
        Ok(Output {
            value: JsonValue(value),
            event,
        })
    }
}
