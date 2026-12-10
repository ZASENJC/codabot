//! iOS thin-client OIDC authentication, Keychain session persistence, and Relay `WorkbenchTarget`
//! transport backed strictly by `coda_core::oidc` (no plaintext token storage).
#![allow(non_snake_case, non_upper_case_globals)]

use crate::relay::{
    RelayAccountView, RelayAuthHandler, RelayBodyStream, RelayError, RelayFuture, RelayHandle,
    RelayLogoutView, RelayMethod, RelayPollLoginView, RelayRequest, RelayResponse,
    RelayResponseHead, RelaySiteView, RelayStartLoginView, RelayTransport, RelayUserView,
    validateDeviceUuid,
};
use bytes::Bytes;
use coda_core::{
    credentials::VaultError,
    oidc::{
        AuthRequest, Cancellation, OidcAudience, OidcClient, OidcConfig, OidcError, OidcSession,
        Tenant, VerifiedIdentity, WorkbenchMethod, WorkbenchRequest, WorkbenchResponse,
        WorkbenchTarget,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Mutex as AsyncMutex, RwLock};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const workbenchClientId: &str = "codaDesktop";
const workbenchScope: &str = "coda.workbench";
const metaFileVersion: u32 = 1;
const maxMetaFileBytes: usize = 4 * 1024;
const maxSsoRelayBodyBytes: usize = 64 * 1024;
const ssoSitesCacheTtlSecs: u64 = 300;
const relayDeviceHeader: &str = "x-coda-relay-device";

/// Configuration for `OidcRelayTransport`.
/// `metaPath` stores ONLY non-sensitive `(issuer, tenant, subject)` metadata so Keychain sessions
/// can be restored on next launch; tokens and handles live exclusively in OS Keychain via `coda-core`.
#[derive(Clone, Debug)]
pub struct OidcRelayConfig {
    pub profile: String,
    pub ssoOrigin: String,
    pub issuer: Option<String>,
    pub metaPath: Option<PathBuf>,
    #[cfg(debug_assertions)]
    pub localDev: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionMetaFile {
    version: u32,
    issuer: String,
    tenant: Tenant,
    subject: String,
}

#[derive(Clone, Debug)]
enum LoginOutcome {
    Authenticated,
    Failed { code: String, message: String },
    Cancelled,
    Expired,
}

struct PendingLoginSlot {
    id: u64,
    cancel: Cancellation,
    expiresAt: u64,
    outcome: Option<LoginOutcome>,
}

type SessionResetCallback = Arc<dyn Fn(String) + Send + Sync>;
type LoginStartedCallback = Arc<dyn Fn(String) + Send + Sync>;
type LoginFinishedCallback = Arc<dyn Fn() + Send + Sync>;

struct ActiveMeta {
    sessionEpoch: u64,
    sessionCancel: Cancellation,
    identity: Option<VerifiedIdentity>,
    relayOrigin: Option<String>,
    relayTarget: Option<WorkbenchTarget>,
    cachedSites: Option<(Vec<RelaySiteView>, u64)>,
    keychainUnavailable: bool,
    pendingLogin: Option<PendingLoginSlot>,
    nextLoginId: u64,
    relayHandle: Option<RelayHandle>,
    onSessionReset: Option<SessionResetCallback>,
    onLoginStarted: Option<LoginStartedCallback>,
    onLoginFinished: Option<LoginFinishedCallback>,
}

impl ActiveMeta {
    fn new() -> Self {
        Self {
            sessionEpoch: 1,
            sessionCancel: Cancellation::new(),
            identity: None,
            relayOrigin: None,
            relayTarget: None,
            cachedSites: None,
            keychainUnavailable: false,
            pendingLogin: None,
            nextLoginId: 1,
            relayHandle: None,
            onSessionReset: None,
            onLoginStarted: None,
            onLoginFinished: None,
        }
    }
}

/// Trusted Rust transport + OIDC auth controller wrapping `coda_core::oidc::OidcClient`,
/// OS Keychain (`saveSession`/`loadSession`/`deleteSession`), and `WorkbenchTarget`.
pub struct OidcRelayTransport {
    client: OidcClient,
    ssoTarget: WorkbenchTarget,
    metaPath: Option<PathBuf>,
    authLock: AsyncMutex<()>,
    refreshLock: AsyncMutex<()>,
    refreshEpoch: AtomicU64,
    sessionSlot: RwLock<Option<OidcSession>>,
    meta: Mutex<ActiveMeta>,
}

impl OidcRelayTransport {
    /// Creates a new `OidcRelayTransport` locked to public native `clientId = "codaDesktop"`.
    pub fn new(config: OidcRelayConfig) -> Result<Arc<Self>, OidcError> {
        let ssoOrigin = config.ssoOrigin.trim().trim_end_matches('/').to_owned();
        if ssoOrigin.is_empty() {
            return Err(OidcError::Invalid);
        }
        let issuer = match config.issuer {
            Some(raw) => raw.trim().trim_end_matches('/').to_owned(),
            None => format!("{ssoOrigin}/oidc"),
        };
        let oidcConfig = OidcConfig {
            profile: config.profile,
            issuer,
            clientId: workbenchClientId.to_owned(),
        };
        #[cfg(debug_assertions)]
        let client = if config.localDev {
            OidcClient::localDev(oidcConfig)?
        } else {
            OidcClient::new(oidcConfig)?
        };
        #[cfg(not(debug_assertions))]
        let client = OidcClient::new(oidcConfig)?;

        let ssoTarget = client.workbenchTarget(&ssoOrigin)?;

        Ok(Arc::new(Self {
            client,
            ssoTarget,
            metaPath: config.metaPath,
            authLock: AsyncMutex::new(()),
            refreshLock: AsyncMutex::new(()),
            refreshEpoch: AtomicU64::new(0),
            sessionSlot: RwLock::new(None),
            meta: Mutex::new(ActiveMeta::new()),
        }))
    }

    pub fn issuer(&self) -> &str {
        self.client.issuer()
    }

    pub fn ssoOrigin(&self) -> &str {
        self.ssoTarget.origin()
    }

    /// Binds the loopback `RelayHandle` so logout, session revocation, or account changes
    /// immediately cancel in-flight streams and rotate the local `codaIos` session cookie.
    pub fn attachRelayHandle(&self, handle: RelayHandle) {
        lockMeta(&self.meta).relayHandle = Some(handle);
    }

    /// Registers a native shell callback receiving the new one-time loopback bootstrap URL
    /// whenever `resetSession()` rotates the session cookie.
    pub fn setSessionResetCallback(&self, callback: impl Fn(String) + Send + Sync + 'static) {
        lockMeta(&self.meta).onSessionReset = Some(Arc::new(callback));
    }

    /// Registers a native shell callback receiving the verified OIDC authorize URL so the shell
    /// can present `SFSafariViewController` without trusting URLs from WebView JS.
    pub fn setLoginStartedCallback(&self, callback: impl Fn(String) + Send + Sync + 'static) {
        lockMeta(&self.meta).onLoginStarted = Some(Arc::new(callback));
    }

    /// Registers a native shell callback invoked when the pending OIDC login settles or cancels
    /// so the shell can dismiss `SFSafariViewController`.
    pub fn setLoginFinishedCallback(&self, callback: impl Fn() + Send + Sync + 'static) {
        lockMeta(&self.meta).onLoginFinished = Some(Arc::new(callback));
    }

    /// Restores the last signed-in session from OS Keychain using non-sensitive `(tenant, subject)`
    /// metadata. Never falls back to plaintext credentials.
    pub async fn restoreFromKeychain(&self) -> Result<bool, RelayError> {
        let _guard = self.authLock.lock().await;
        let Some(path) = self.metaPath.as_ref() else {
            return Ok(false);
        };
        let Some(metaFile) = readMetaFile(path, self.client.issuer()) else {
            return Ok(false);
        };

        match self
            .client
            .loadSession(metaFile.tenant, &metaFile.subject)
            .await
        {
            Ok(session) => {
                let identity = session.identity().clone();
                let mut slot = self.sessionSlot.write().await;
                *slot = Some(session);
                drop(slot);
                {
                    let mut meta = lockMeta(&self.meta);
                    meta.sessionEpoch = meta.sessionEpoch.saturating_add(1);
                    meta.sessionCancel.cancel();
                    meta.sessionCancel = Cancellation::new();
                    meta.identity = Some(identity);
                    meta.relayOrigin = None;
                    meta.relayTarget = None;
                    meta.keychainUnavailable = false;
                }
                Ok(true)
            }
            Err(OidcError::Vault(VaultError::Missing)) => {
                removeMetaFile(path);
                Ok(false)
            }
            Err(OidcError::Vault(VaultError::Unavailable)) => {
                lockMeta(&self.meta).keychainUnavailable = true;
                Err(RelayError::Unavailable)
            }
            Err(_) => Ok(false),
        }
    }

    /// Starts a single-use loopback OIDC authorization flow (`AuthRequest::workbench`) and returns
    /// the authorize URL to open inside `SFSafariViewController`.
    pub async fn startLogin(
        self: &Arc<Self>,
        tenantHint: Option<Tenant>,
    ) -> Result<RelayStartLoginView, RelayError> {
        let _guard = self.authLock.lock().await;
        {
            let mut meta = lockMeta(&self.meta);
            if meta.identity.is_some() {
                return Err(RelayError::Conflict("请先退出当前账号"));
            }
            if let Some(previous) = meta.pendingLogin.take() {
                previous.cancel.cancel();
            }
        }

        if let Some(requestedTenant) = tenantHint
            && requestedTenant != Tenant::Coda
        {
            let sites = self.resolveSsoSites().await;
            if !sites
                .iter()
                .any(|item| item.id == requestedTenant.asStr() && item.available)
            {
                return Err(RelayError::Invalid("该合作站点暂未开放登录"));
            }
        }

        let pending = self
            .client
            .beginLogin(AuthRequest::workbench(tenantHint))
            .await
            .map_err(mapOidcError)?;
        let authorizeUrl = pending.authorizeUrl().to_owned();
        let expiresAt = pending.expiresAt();
        let cancel = Cancellation::new();

        let (loginId, expectedEpoch, onStarted) = {
            let mut meta = lockMeta(&self.meta);
            let id = meta.nextLoginId;
            meta.nextLoginId = meta.nextLoginId.saturating_add(1);
            let epoch = meta.sessionEpoch;
            meta.pendingLogin = Some(PendingLoginSlot {
                id,
                cancel: cancel.clone(),
                expiresAt,
                outcome: None,
            });
            (id, epoch, meta.onLoginStarted.clone())
        };

        let this = Arc::clone(self);
        tokio::spawn(async move {
            let result = pending.complete(cancel).await;
            this.finalizeLogin(loginId, expectedEpoch, result).await;
        });

        drop(_guard);
        if let Some(cb) = onStarted {
            cb(authorizeUrl.clone());
        }

        Ok(RelayStartLoginView {
            authorizeUrl,
            expiresAt,
        })
    }

    /// Cancels any active loopback OIDC login (e.g., when the user dismisses `SFSafariViewController`).
    pub async fn cancelPendingLogin(&self) {
        let onFinished = {
            let _guard = self.authLock.lock().await;
            let mut meta = lockMeta(&self.meta);
            let mut cancelled = false;
            if let Some(slot) = meta.pendingLogin.as_mut() {
                slot.cancel.cancel();
                if slot.outcome.is_none() {
                    slot.outcome = Some(LoginOutcome::Cancelled);
                    cancelled = true;
                }
            }
            if cancelled {
                meta.onLoginFinished.clone()
            } else {
                None
            }
        };
        if let Some(cb) = onFinished {
            cb();
        }
    }

    /// Returns current OIDC login progress aligned with `/api/desktop/account/poll`.
    pub fn pollLogin(&self) -> RelayPollLoginView {
        let mut onExpiredFinished = None;
        let view = {
            let mut meta = lockMeta(&self.meta);
            if let Some(identity) = meta.identity.clone() {
                let completed = matches!(
                    meta.pendingLogin.as_ref().and_then(|s| s.outcome.as_ref()),
                    Some(LoginOutcome::Authenticated)
                );
                if completed {
                    meta.pendingLogin = None;
                }
                RelayPollLoginView::Authenticated {
                    tenant: identity.tenant.asStr().to_owned(),
                    user: userViewFromIdentity(&identity),
                    completed: if completed { Some(true) } else { None },
                }
            } else if let Some(slot) = meta.pendingLogin.as_ref() {
                if let Some(outcome) = slot.outcome.clone() {
                    meta.pendingLogin = None;
                    match outcome {
                        LoginOutcome::Authenticated => RelayPollLoginView::Expired,
                        LoginOutcome::Failed { code, message } => {
                            RelayPollLoginView::Failed { code, message }
                        }
                        LoginOutcome::Cancelled => RelayPollLoginView::Cancelled,
                        LoginOutcome::Expired => RelayPollLoginView::Expired,
                    }
                } else if nowUnixSecs() >= slot.expiresAt {
                    slot.cancel.cancel();
                    meta.pendingLogin = None;
                    onExpiredFinished = meta.onLoginFinished.clone();
                    RelayPollLoginView::Expired
                } else {
                    RelayPollLoginView::Pending {
                        expiresAt: slot.expiresAt,
                    }
                }
            } else {
                RelayPollLoginView::Expired
            }
        };
        if let Some(cb) = onExpiredFinished {
            cb();
        }
        view
    }

    /// Revokes the active session, removes Keychain entries + metadata, cancels in-flight streams,
    /// and rotates the loopback session cookie via `RelayHandle::resetSession()`.
    pub async fn logout(&self) -> Result<RelayLogoutView, RelayError> {
        let (upstreamSignedOut, nextBootstrap, resetCb, onFinished) = {
            let _guard = self.authLock.lock().await;
            let (resetHandle, resetCb, onFinished) = {
                let mut meta = lockMeta(&self.meta);
                let mut hadPending = false;
                if let Some(slot) = meta.pendingLogin.take() {
                    slot.cancel.cancel();
                    hadPending = true;
                }
                meta.sessionEpoch = meta.sessionEpoch.saturating_add(1);
                meta.sessionCancel.cancel();
                meta.sessionCancel = Cancellation::new();
                meta.identity = None;
                meta.relayOrigin = None;
                meta.relayTarget = None;
                meta.keychainUnavailable = false;
                (
                    meta.relayHandle.clone(),
                    meta.onSessionReset.clone(),
                    if hadPending {
                        meta.onLoginFinished.clone()
                    } else {
                        None
                    },
                )
            };

            let nextBootstrap = resetHandle.map(|handle| handle.resetSession());

            let takenSession = {
                let mut slot = self.sessionSlot.write().await;
                slot.take()
            };

            let mut upstreamSignedOut = false;
            let mut deleteTarget: Option<(Tenant, String)> = None;
            if let Some(mut session) = takenSession {
                let tenant = session.identity().tenant;
                let subject = session.identity().subject.clone();
                deleteTarget = Some((tenant, subject));
                if let Ok(result) = self.client.logout(&mut session).await {
                    upstreamSignedOut = result.revokedUpstream;
                }
            }

            if let Some(path) = self.metaPath.as_ref() {
                if deleteTarget.is_none()
                    && let Some(metaFile) = readMetaFile(path, self.client.issuer())
                {
                    deleteTarget = Some((metaFile.tenant, metaFile.subject));
                }
                removeMetaFile(path);
            }

            if let Some((tenant, subject)) = deleteTarget {
                let _ = self.client.deleteSession(tenant, &subject).await;
            }

            (upstreamSignedOut, nextBootstrap, resetCb, onFinished)
        };

        if let Some(cb) = onFinished {
            cb();
        }
        if let (Some(url), Some(cb)) = (nextBootstrap, resetCb) {
            cb(url);
        }

        Ok(RelayLogoutView { upstreamSignedOut })
    }

    async fn finalizeLogin(
        &self,
        loginId: u64,
        expectedEpoch: u64,
        result: Result<OidcSession, OidcError>,
    ) {
        let _guard = self.authLock.lock().await;
        let stillCurrent = {
            let meta = lockMeta(&self.meta);
            isPendingLoginActive(&meta, loginId, expectedEpoch)
        };

        if !stillCurrent {
            if let Ok(mut orphan) = result {
                let tenant = orphan.identity().tenant;
                let subject = orphan.identity().subject.clone();
                let _ = self.client.logout(&mut orphan).await;
                let _ = self.client.deleteSession(tenant, &subject).await;
            }
            return;
        }

        match result {
            Ok(mut session) => {
                if let Err(err) = self.client.saveSession(&session).await {
                    let tenant = session.identity().tenant;
                    let subject = session.identity().subject.clone();
                    let _ = self.client.logout(&mut session).await;
                    let _ = self.client.deleteSession(tenant, &subject).await;
                    let onFinished = {
                        let mut meta = lockMeta(&self.meta);
                        if matches!(err, OidcError::Vault(VaultError::Unavailable)) {
                            meta.keychainUnavailable = true;
                        }
                        if let Some(slot) = meta.pendingLogin.as_mut().filter(|s| {
                            s.id == loginId && s.outcome.is_none() && !s.cancel.is_cancelled()
                        }) {
                            slot.outcome = Some(LoginOutcome::Failed {
                                code: err.code().to_owned(),
                                message: loginErrorMessage(err).to_owned(),
                            });
                            meta.onLoginFinished.clone()
                        } else {
                            None
                        }
                    };
                    drop(_guard);
                    if let Some(cb) = onFinished {
                        cb();
                    }
                    return;
                }

                let stillActiveAfterSave = {
                    let meta = lockMeta(&self.meta);
                    isPendingLoginActive(&meta, loginId, expectedEpoch)
                };
                if !stillActiveAfterSave {
                    let tenant = session.identity().tenant;
                    let subject = session.identity().subject.clone();
                    let _ = self.client.logout(&mut session).await;
                    let _ = self.client.deleteSession(tenant, &subject).await;
                    return;
                }

                let identity = session.identity().clone();
                if let Some(path) = self.metaPath.as_ref() {
                    let _ = writeMetaFileAtomic(
                        path,
                        &SessionMetaFile {
                            version: metaFileVersion,
                            issuer: self.client.issuer().to_owned(),
                            tenant: identity.tenant,
                            subject: identity.subject.clone(),
                        },
                    );
                }

                let mut slot = self.sessionSlot.write().await;
                *slot = Some(session);
                drop(slot);

                let (activeEpoch, sessionCancel, handleToDisconnect, onFinished) = {
                    let mut meta = lockMeta(&self.meta);
                    meta.sessionEpoch = meta.sessionEpoch.saturating_add(1);
                    meta.sessionCancel.cancel();
                    meta.sessionCancel = Cancellation::new();
                    meta.identity = Some(identity);
                    meta.relayOrigin = None;
                    meta.relayTarget = None;
                    meta.keychainUnavailable = false;
                    if let Some(pending) = meta.pendingLogin.as_mut().filter(|s| s.id == loginId) {
                        pending.outcome = Some(LoginOutcome::Authenticated);
                    }
                    (
                        meta.sessionEpoch,
                        meta.sessionCancel.clone(),
                        meta.relayHandle.clone(),
                        meta.onLoginFinished.clone(),
                    )
                };

                drop(_guard);
                if let Some(cb) = onFinished {
                    cb();
                }

                if let Some(handle) = handleToDisconnect {
                    handle.disconnect(false);
                }

                // Best-effort prefetch of SSO `/api/meta` relay origin; failures defer to first request.
                let _ = self.resolveRelayTarget(activeEpoch, &sessionCancel).await;
            }
            Err(err) => {
                let outcome = match err {
                    OidcError::Cancelled => LoginOutcome::Cancelled,
                    OidcError::Timeout => LoginOutcome::Expired,
                    other => LoginOutcome::Failed {
                        code: other.code().to_owned(),
                        message: loginErrorMessage(other).to_owned(),
                    },
                };
                let onFinished = {
                    let mut meta = lockMeta(&self.meta);
                    if let Some(slot) = meta.pendingLogin.as_mut().filter(|s| {
                        s.id == loginId && s.outcome.is_none() && !s.cancel.is_cancelled()
                    }) {
                        slot.outcome = Some(outcome);
                        meta.onLoginFinished.clone()
                    } else {
                        None
                    }
                };
                drop(_guard);
                if let Some(cb) = onFinished {
                    cb();
                }
            }
        }
    }

    async fn resolveRelayTarget(
        &self,
        expectedEpoch: u64,
        cancel: &Cancellation,
    ) -> Result<WorkbenchTarget, RelayError> {
        {
            let meta = lockMeta(&self.meta);
            if meta.sessionEpoch != expectedEpoch || meta.identity.is_none() {
                return Err(RelayError::Unauthenticated);
            }
            if let Some(target) = meta.relayTarget.clone() {
                return Ok(target);
            }
        }

        let (status, body) = self
            .ssoTarget
            .getPublicBytes("/api/meta", maxSsoRelayBodyBytes, cancel.clone())
            .await
            .map_err(|err| self.recordAndMapError(err))?;

        if status == 401 {
            return Err(RelayError::Unauthenticated);
        }
        if status == 403 {
            return Err(RelayError::Forbidden);
        }
        if status != 200 {
            return Err(RelayError::Unavailable);
        }

        let parsed: SsoMetaResponse =
            serde_json::from_slice(&body).map_err(|_| RelayError::Unavailable)?;
        let sites = buildSsoSites(&parsed.sites);
        let now = nowUnixSecs();
        let Some(relay) = parsed.relay else {
            return Err(RelayError::Unavailable);
        };
        let targetOrigin = match relay.mode.as_str() {
            "worker" => relay.workerOrigin.trim().trim_end_matches('/'),
            "server" => {
                let configured = relay.origin.trim().trim_end_matches('/');
                if configured.is_empty() {
                    self.ssoTarget.origin()
                } else {
                    configured
                }
            }
            _ => return Err(RelayError::Unavailable),
        };
        if targetOrigin.is_empty() {
            return Err(RelayError::Unavailable);
        }
        let target = self
            .client
            .workbenchTarget(targetOrigin)
            .map_err(|_| RelayError::Unavailable)?;

        let mut meta = lockMeta(&self.meta);
        meta.cachedSites = Some((sites, now));
        if meta.sessionEpoch == expectedEpoch && meta.identity.is_some() {
            meta.relayOrigin = Some(target.origin().to_owned());
            meta.relayTarget = Some(target.clone());
        }
        Ok(target)
    }

    async fn resolveSsoSites(&self) -> Vec<RelaySiteView> {
        let now = nowUnixSecs();
        {
            let meta = lockMeta(&self.meta);
            if let Some((sites, fetchedAt)) = meta.cachedSites.as_ref()
                && now.saturating_sub(*fetchedAt) < ssoSitesCacheTtlSecs
            {
                return sites.clone();
            }
        }
        let cancel = Cancellation::new();
        if let Ok((200, body)) = self
            .ssoTarget
            .getPublicBytes("/api/meta", maxSsoRelayBodyBytes, cancel)
            .await
            && let Ok(parsed) = serde_json::from_slice::<SsoMetaResponse>(&body)
        {
            let sites = buildSsoSites(&parsed.sites);
            lockMeta(&self.meta).cachedSites = Some((sites.clone(), nowUnixSecs()));
            return sites;
        }
        defaultSsoSites()
    }

    async fn sendOverRelay(
        &self,
        request: RelayRequest,
        extraDeviceId: Option<&str>,
        cancel: CancellationToken,
    ) -> Result<RelayResponse, RelayError> {
        let mut headers = request.headers;
        if let Some(rawDeviceId) = extraDeviceId {
            let validDeviceId = validateDeviceUuid(rawDeviceId)?;
            if headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(relayDeviceHeader))
            {
                return Err(RelayError::Forbidden);
            }
            headers.push((relayDeviceHeader.to_owned(), validDeviceId));
        }

        let (epoch, sessionCancel) = {
            let meta = lockMeta(&self.meta);
            if meta.identity.is_none() {
                return Err(RelayError::Unauthenticated);
            }
            (meta.sessionEpoch, meta.sessionCancel.clone())
        };

        let linked = LinkedCancel::new(cancel, sessionCancel);
        if linked.token().is_cancelled() {
            return Err(RelayError::Cancelled);
        }

        let target = self.resolveRelayTarget(epoch, linked.token()).await?;
        let wbRequest = WorkbenchRequest {
            method: toWorkbenchMethod(request.method),
            pathAndQuery: request.pathAndQuery,
            headers,
            body: request.body,
        };

        let response = {
            let slot = self.sessionSlot.read().await;
            let session = slot.as_ref().ok_or(RelayError::Unauthenticated)?;
            target
                .send(session, wbRequest, linked.token().clone())
                .await
                .map_err(|err| self.recordAndMapError(err))?
        };

        let head = RelayResponseHead {
            status: response.status(),
            headers: response.headers().to_vec(),
        };
        Ok(RelayResponse {
            head,
            body: Box::new(WorkbenchBodyStream {
                response,
                _linked: linked,
            }),
        })
    }

    async fn clearRevokedSession(&self, expectedEpoch: u64, tenant: Tenant, subject: String) {
        let (resetHandle, resetCb) = {
            let mut meta = lockMeta(&self.meta);
            if meta.sessionEpoch != expectedEpoch {
                return;
            }
            meta.sessionEpoch = meta.sessionEpoch.saturating_add(1);
            meta.sessionCancel.cancel();
            meta.sessionCancel = Cancellation::new();
            meta.identity = None;
            meta.relayOrigin = None;
            meta.relayTarget = None;
            (meta.relayHandle.clone(), meta.onSessionReset.clone())
        };

        let nextBootstrap = resetHandle.map(|handle| handle.resetSession());
        if let Some(path) = self.metaPath.as_ref() {
            removeMetaFile(path);
        }
        let _ = self.client.deleteSession(tenant, &subject).await;
        if let (Some(url), Some(cb)) = (nextBootstrap, resetCb) {
            cb(url);
        }
    }

    fn recordAndMapError(&self, err: OidcError) -> RelayError {
        if matches!(err, OidcError::Vault(VaultError::Unavailable)) {
            lockMeta(&self.meta).keychainUnavailable = true;
        }
        mapOidcError(err)
    }
}

impl RelayTransport for OidcRelayTransport {
    fn accountStatus(&self) -> RelayFuture<'_, Result<RelayAccountView, RelayError>> {
        Box::pin(async move {
            let sites = self.resolveSsoSites().await;
            let meta = lockMeta(&self.meta);
            match meta.identity.as_ref() {
                Some(identity) => Ok(RelayAccountView {
                    signedIn: true,
                    tenant: Some(identity.tenant.asStr().to_owned()),
                    subject: Some(identity.subject.clone()),
                    relayOrigin: meta.relayOrigin.clone(),
                    username: identity.username.clone(),
                    displayName: identity.displayName.clone(),
                    email: identity.email.clone(),
                    keychainUnavailable: meta.keychainUnavailable,
                    sites,
                }),
                None => Ok(RelayAccountView {
                    signedIn: false,
                    keychainUnavailable: meta.keychainUnavailable,
                    sites,
                    ..RelayAccountView::default()
                }),
            }
        })
    }

    fn sendControl(
        &self,
        request: RelayRequest,
        cancel: CancellationToken,
    ) -> RelayFuture<'_, Result<RelayResponse, RelayError>> {
        Box::pin(async move { self.sendOverRelay(request, None, cancel).await })
    }

    fn sendDevice(
        &self,
        deviceId: &str,
        request: RelayRequest,
        cancel: CancellationToken,
    ) -> RelayFuture<'_, Result<RelayResponse, RelayError>> {
        let ownedDeviceId = deviceId.to_owned();
        Box::pin(async move {
            self.sendOverRelay(request, Some(&ownedDeviceId), cancel)
                .await
        })
    }

    fn refreshIfExpired(&self) -> RelayFuture<'_, Result<bool, RelayError>> {
        Box::pin(async move {
            let observedRefreshEpoch = self.refreshEpoch.load(Ordering::Acquire);
            let observedSessionEpoch = lockMeta(&self.meta).sessionEpoch;
            let _guard = self.refreshLock.lock().await;

            let currentEpoch = {
                let meta = lockMeta(&self.meta);
                if meta.identity.is_none() || meta.sessionEpoch != observedSessionEpoch {
                    return Ok(false);
                }
                meta.sessionEpoch
            };
            if self.refreshEpoch.load(Ordering::Acquire) != observedRefreshEpoch {
                return Ok(true);
            }

            let mut slot = self.sessionSlot.write().await;
            let Some(session) = slot.as_mut() else {
                return Ok(false);
            };
            let tenant = session.identity().tenant;
            let subject = session.identity().subject.clone();

            match self
                .client
                .refresh(session, OidcAudience::CodaWorkbench, Some(workbenchScope))
                .await
            {
                Ok(_) => {
                    if session.isRevoked() {
                        *slot = None;
                        drop(slot);
                        self.clearRevokedSession(currentEpoch, tenant, subject)
                            .await;
                        return Ok(false);
                    }
                    match self.client.saveSession(session).await {
                        Ok(()) => {
                            drop(slot);
                            lockMeta(&self.meta).keychainUnavailable = false;
                            self.refreshEpoch.fetch_add(1, Ordering::AcqRel);
                            Ok(true)
                        }
                        Err(err) => {
                            drop(slot);
                            Err(self.recordAndMapError(err))
                        }
                    }
                }
                Err(err) => {
                    let revoked = session.isRevoked();
                    if revoked {
                        *slot = None;
                        drop(slot);
                        self.clearRevokedSession(currentEpoch, tenant, subject)
                            .await;
                        return Ok(false);
                    }
                    drop(slot);
                    match err {
                        OidcError::Unavailable
                        | OidcError::Timeout
                        | OidcError::Busy
                        | OidcError::Vault(VaultError::Unavailable) => {
                            Err(self.recordAndMapError(err))
                        }
                        _ => Ok(false),
                    }
                }
            }
        })
    }
}

impl RelayAuthHandler for Arc<OidcRelayTransport> {
    fn startLogin(
        &self,
        tenantHint: Option<String>,
    ) -> RelayFuture<'_, Result<RelayStartLoginView, RelayError>> {
        Box::pin(async move {
            let parsedTenant = match tenantHint {
                Some(raw) => Some(parseTenant(&raw)?),
                None => None,
            };
            OidcRelayTransport::startLogin(self, parsedTenant).await
        })
    }

    fn pollLogin(&self) -> RelayFuture<'_, Result<RelayPollLoginView, RelayError>> {
        Box::pin(async move { Ok(OidcRelayTransport::pollLogin(self)) })
    }

    fn cancelLogin(&self) -> RelayFuture<'_, ()> {
        Box::pin(async move {
            OidcRelayTransport::cancelPendingLogin(self).await;
        })
    }

    fn logout(&self) -> RelayFuture<'_, Result<RelayLogoutView, RelayError>> {
        Box::pin(async move { OidcRelayTransport::logout(self).await })
    }
}

#[derive(Deserialize)]
struct SsoMetaResponse {
    #[serde(default)]
    relay: Option<SsoMetaRelay>,
    #[serde(default)]
    sites: Vec<SsoMetaSite>,
}

#[derive(Deserialize)]
struct SsoMetaSite {
    #[serde(default)]
    key: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    tenant: String,
}

#[derive(Deserialize)]
struct SsoMetaRelay {
    mode: String,
    #[serde(default, rename = "workerOrigin")]
    workerOrigin: String,
    #[serde(default)]
    origin: String,
}

fn defaultSsoSites() -> Vec<RelaySiteView> {
    vec![RelaySiteView {
        id: "coda".to_owned(),
        label: "Coda 账号".to_owned(),
        available: true,
    }]
}

fn buildSsoSites(raw: &[SsoMetaSite]) -> Vec<RelaySiteView> {
    let mut sites = defaultSsoSites();
    for entry in raw {
        let key = if !entry.tenant.trim().is_empty() {
            entry.tenant.trim()
        } else {
            entry.key.trim()
        };
        if !matches!(key, "siteA" | "siteB") {
            continue;
        }
        if sites.iter().any(|existing| existing.id == key) {
            continue;
        }
        let label = if !entry.label.trim().is_empty() {
            entry.label.trim().to_owned()
        } else if key == "siteA" {
            "AITREEZ".to_owned()
        } else {
            "PeachCode".to_owned()
        };
        sites.push(RelaySiteView {
            id: key.to_owned(),
            label,
            available: true,
        });
    }
    sites
}

/// Combines caller cancellation and active session cancellation into a single `Cancellation`
/// without leaking watcher tasks when dropped.
struct LinkedCancel {
    combined: Cancellation,
}

impl LinkedCancel {
    fn new(requestCancel: CancellationToken, sessionCancel: Cancellation) -> Self {
        let combined = requestCancel.child_token();
        if sessionCancel.is_cancelled() {
            combined.cancel();
            return Self { combined };
        }
        let watcherTarget = combined.clone();
        tokio::spawn(async move {
            tokio::select! {
                biased;
                _ = sessionCancel.cancelled() => watcherTarget.cancel(),
                _ = watcherTarget.cancelled() => {}
            }
        });
        Self { combined }
    }

    fn token(&self) -> &Cancellation {
        &self.combined
    }
}

impl Drop for LinkedCancel {
    fn drop(&mut self) {
        self.combined.cancel();
    }
}

struct WorkbenchBodyStream {
    response: WorkbenchResponse,
    _linked: LinkedCancel,
}

impl RelayBodyStream for WorkbenchBodyStream {
    fn nextChunk(&mut self) -> RelayFuture<'_, Result<Option<Bytes>, RelayError>> {
        Box::pin(async move {
            match self.response.nextChunk().await {
                Ok(Some(chunk)) => Ok(Some(Bytes::from(chunk))),
                Ok(None) => Ok(None),
                Err(err) => Err(mapOidcError(err)),
            }
        })
    }
}

fn lockMeta(mutex: &Mutex<ActiveMeta>) -> std::sync::MutexGuard<'_, ActiveMeta> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn isPendingLoginActive(meta: &ActiveMeta, loginId: u64, expectedEpoch: u64) -> bool {
    meta.sessionEpoch == expectedEpoch
        && meta.identity.is_none()
        && meta.pendingLogin.as_ref().is_some_and(|slot| {
            slot.id == loginId && slot.outcome.is_none() && !slot.cancel.is_cancelled()
        })
}

fn parseTenant(raw: &str) -> Result<Tenant, RelayError> {
    match raw {
        "coda" => Ok(Tenant::Coda),
        "siteA" => Ok(Tenant::SiteA),
        "siteB" => Ok(Tenant::SiteB),
        _ => Err(RelayError::Invalid("租户标识无效")),
    }
}

fn toWorkbenchMethod(method: RelayMethod) -> WorkbenchMethod {
    match method {
        RelayMethod::Get => WorkbenchMethod::Get,
        RelayMethod::Head => WorkbenchMethod::Head,
        RelayMethod::Post => WorkbenchMethod::Post,
        RelayMethod::Put => WorkbenchMethod::Put,
        RelayMethod::Patch => WorkbenchMethod::Patch,
        RelayMethod::Delete => WorkbenchMethod::Delete,
    }
}

fn userViewFromIdentity(identity: &VerifiedIdentity) -> RelayUserView {
    RelayUserView {
        tenant: identity.tenant.asStr().to_owned(),
        subject: identity.subject.clone(),
        username: identity.username.clone(),
        displayName: identity.displayName.clone(),
        email: identity.email.clone(),
    }
}

fn nowUnixSecs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn mapOidcError(err: OidcError) -> RelayError {
    match err {
        OidcError::Invalid | OidcError::CallbackRejected | OidcError::InvalidScope => {
            RelayError::Invalid("认证请求参数无效")
        }
        OidcError::Forbidden | OidcError::TenantMismatch | OidcError::AccessDenied => {
            RelayError::Forbidden
        }
        OidcError::Cancelled => RelayError::Cancelled,
        OidcError::Timeout => RelayError::Timeout,
        OidcError::InvalidGrant
        | OidcError::InvalidClient
        | OidcError::MissingRefreshToken
        | OidcError::SessionRevoked
        | OidcError::UnknownKey
        | OidcError::InvalidSignature
        | OidcError::TokenExpired
        | OidcError::ClaimMismatch
        | OidcError::NonceMismatch
        | OidcError::AuthorizationFailed => RelayError::Unauthenticated,
        OidcError::Protocol | OidcError::Busy | OidcError::Unavailable => RelayError::Unavailable,
        OidcError::Vault(vaultErr) => match vaultErr {
            VaultError::Invalid => RelayError::Invalid("凭据参数无效"),
            VaultError::Forbidden => RelayError::Forbidden,
            VaultError::Missing => RelayError::Unauthenticated,
            VaultError::TooLarge => RelayError::PayloadTooLarge,
            VaultError::Timeout => RelayError::Timeout,
            VaultError::Unavailable | VaultError::Busy => RelayError::Unavailable,
        },
    }
}

fn loginErrorMessage(err: OidcError) -> &'static str {
    match err {
        OidcError::CallbackRejected => "登录回调校验失败（state 无效或已失效），请重试",
        OidcError::AccessDenied => "登录已取消或未授权",
        OidcError::TenantMismatch => "所选账号租户不匹配，请重新登录",
        OidcError::NonceMismatch
        | OidcError::ClaimMismatch
        | OidcError::InvalidSignature
        | OidcError::UnknownKey => "登录令牌校验失败，请重试",
        OidcError::Timeout => "登录超时，请重新发起登录",
        OidcError::Cancelled => "登录已取消",
        OidcError::Vault(VaultError::Unavailable) => "系统钥匙串当前不可用，请解锁设备后重试",
        _ => "登录失败，请稍后再试",
    }
}

fn readMetaFile(path: &Path, expectedIssuer: &str) -> Option<SessionMetaFile> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > maxMetaFileBytes as u64 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let parsed: SessionMetaFile = serde_json::from_slice(&bytes).ok()?;
    if parsed.version != metaFileVersion
        || parsed.issuer != expectedIssuer
        || parsed.subject.trim().is_empty()
    {
        return None;
    }
    Some(parsed)
}

fn writeMetaFileAtomic(path: &Path, data: &SessionMetaFile) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "无效的元数据路径"))?;
    std::fs::create_dir_all(parent)?;
    let bytes = serde_json::to_vec(data)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "序列化元数据失败"))?;

    let tmpName = format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("iosSessionMeta"),
        Uuid::new_v4().simple()
    );
    let tmpPath = parent.join(tmpName);

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let writeResult = (|| -> std::io::Result<()> {
        let mut file = options.open(&tmpPath)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = writeResult {
        let _ = std::fs::remove_file(&tmpPath);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmpPath, path) {
        let _ = std::fs::remove_file(&tmpPath);
        return Err(err);
    }
    Ok(())
}

fn removeMetaFile(path: &Path) {
    let _ = std::fs::remove_file(path);
}
