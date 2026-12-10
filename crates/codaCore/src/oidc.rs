//! Public native OIDC client backed strictly by B3 OS Vault storage. No `getToken`.
#![allow(non_snake_case, non_upper_case_globals)]
mod callback;
pub(crate) mod jwt;
mod workbench;

use crate::{
    credentials::{CredentialHandle, Vault, VaultError, bearer},
    origin,
};
use callback::{CallbackOutcome, CallbackServer};
use reqwest::header::{ACCEPT, ACCEPT_ENCODING, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use std::{fmt, sync::Arc, time::Duration};
use tokio::{sync::Mutex, time::Instant};
pub use tokio_util::sync::CancellationToken as Cancellation;
use url::Url;
pub use workbench::{WorkbenchMethod, WorkbenchRequest, WorkbenchResponse, WorkbenchTarget};
use zeroize::Zeroizing;

const maxResponseBytes: usize = 256 * 1024;
const requestTimeout: Duration = Duration::from_secs(30);
const defaultLoginTimeout: Duration = Duration::from_secs(300);
const minLoginTimeout: Duration = Duration::from_secs(1);
const maxLoginTimeout: Duration = Duration::from_secs(600);
const jwksTtl: Duration = Duration::from_secs(30);
const jwksForceCooldown: Duration = Duration::from_secs(5);
const maxExpiresInSecs: u64 = 365 * 24 * 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OidcError {
    Invalid,
    Forbidden,
    TenantMismatch,
    AccessDenied,
    AuthorizationFailed,
    CallbackRejected,
    Cancelled,
    Timeout,
    InvalidGrant,
    InvalidClient,
    InvalidScope,
    MissingRefreshToken,
    SessionRevoked,
    UnknownKey,
    InvalidSignature,
    TokenExpired,
    ClaimMismatch,
    NonceMismatch,
    Protocol,
    Busy,
    Unavailable,
    Vault(VaultError),
}

impl OidcError {
    pub fn status(self) -> u16 {
        match self {
            Self::Invalid | Self::CallbackRejected | Self::InvalidScope => 400,
            Self::InvalidGrant
            | Self::InvalidClient
            | Self::MissingRefreshToken
            | Self::SessionRevoked
            | Self::UnknownKey
            | Self::InvalidSignature
            | Self::TokenExpired
            | Self::ClaimMismatch
            | Self::NonceMismatch
            | Self::AuthorizationFailed => 401,
            Self::Forbidden | Self::TenantMismatch | Self::AccessDenied => 403,
            Self::Busy => 429,
            Self::Cancelled => 499,
            Self::Protocol => 502,
            Self::Unavailable => 503,
            Self::Timeout => 504,
            Self::Vault(e) => e.status(),
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Invalid => "OIDC_INVALID_INPUT",
            Self::Forbidden => "OIDC_FORBIDDEN",
            Self::TenantMismatch => "OIDC_TENANT_MISMATCH",
            Self::AccessDenied => "OIDC_ACCESS_DENIED",
            Self::AuthorizationFailed => "OIDC_AUTHORIZATION_FAILED",
            Self::CallbackRejected => "OIDC_CALLBACK_REJECTED",
            Self::Cancelled => "OIDC_CANCELLED",
            Self::Timeout => "OIDC_TIMEOUT",
            Self::InvalidGrant => "OIDC_INVALID_GRANT",
            Self::InvalidClient => "OIDC_INVALID_CLIENT",
            Self::InvalidScope => "OIDC_INVALID_SCOPE",
            Self::MissingRefreshToken => "OIDC_MISSING_REFRESH_TOKEN",
            Self::SessionRevoked => "OIDC_SESSION_REVOKED",
            Self::UnknownKey => "OIDC_UNKNOWN_KEY",
            Self::InvalidSignature => "OIDC_INVALID_SIGNATURE",
            Self::TokenExpired => "OIDC_TOKEN_EXPIRED",
            Self::ClaimMismatch => "OIDC_CLAIM_MISMATCH",
            Self::NonceMismatch => "OIDC_NONCE_MISMATCH",
            Self::Protocol => "OIDC_PROTOCOL_ERROR",
            Self::Busy => "OIDC_BUSY",
            Self::Unavailable => "OIDC_UNAVAILABLE",
            Self::Vault(e) => e.code(),
        }
    }
}

impl fmt::Display for OidcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for OidcError {}
impl From<VaultError> for OidcError {
    fn from(e: VaultError) -> Self {
        Self::Vault(e)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tenant {
    #[serde(rename = "coda")]
    Coda,
    #[serde(rename = "siteA")]
    SiteA,
    #[serde(rename = "siteB")]
    SiteB,
}

impl Tenant {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Coda => "coda",
            Self::SiteA => "siteA",
            Self::SiteB => "siteB",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "coda" => Some(Self::Coda),
            "siteA" => Some(Self::SiteA),
            "siteB" => Some(Self::SiteB),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OidcAudience {
    #[serde(rename = "codaGateway")]
    CodaGateway,
    #[serde(rename = "codaWorkbench")]
    CodaWorkbench,
    #[serde(rename = "oidcUserinfo")]
    OidcUserinfo,
}

impl OidcAudience {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::CodaGateway => "codaGateway",
            Self::CodaWorkbench => "codaWorkbench",
            Self::OidcUserinfo => "oidcUserinfo",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prompt {
    Login,
    Consent,
    SelectAccount,
}

impl Prompt {
    fn asStr(self) -> &'static str {
        match self {
            Self::Login => "login",
            Self::Consent => "consent",
            Self::SelectAccount => "select_account",
        }
    }
}

pub struct OidcConfig {
    pub profile: String,
    pub issuer: String,
    pub clientId: String,
}

pub struct AuthRequest {
    pub scopes: Vec<String>,
    pub audience: OidcAudience,
    pub tenantHint: Option<Tenant>,
    pub prompt: Option<Prompt>,
    pub timeout: Option<Duration>,
}

impl AuthRequest {
    pub fn desktop(tenantHint: Option<Tenant>) -> Self {
        Self {
            scopes: vec![
                "openid".into(),
                "profile".into(),
                "email".into(),
                "offline_access".into(),
                "coda.gateway".into(),
                "coda.workbench".into(),
            ],
            audience: OidcAudience::CodaGateway,
            tenantHint,
            prompt: Some(Prompt::SelectAccount),
            timeout: None,
        }
    }

    /// Minimal workbench/relay thin-client login request (`aud=codaWorkbench`, `coda.workbench` only).
    pub fn workbench(tenantHint: Option<Tenant>) -> Self {
        Self {
            scopes: vec![
                "openid".into(),
                "profile".into(),
                "email".into(),
                "offline_access".into(),
                "coda.workbench".into(),
            ],
            audience: OidcAudience::CodaWorkbench,
            tenantHint,
            prompt: Some(Prompt::SelectAccount),
            timeout: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedIdentity {
    pub profile: String,
    pub issuer: String,
    pub tenant: Tenant,
    pub clientId: String,
    pub subject: String,
    pub sessionId: String,
    pub username: Option<String>,
    pub displayName: Option<String>,
    pub email: Option<String>,
    pub emailVerified: Option<bool>,
    /// Unix timestamp in seconds.
    pub authTime: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessGrant {
    pub audience: OidcAudience,
    pub scope: String,
    /// Unix timestamp in seconds.
    pub expiresAt: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredAccessRecord {
    pub handle: String,
    pub scope: String,
    /// Unix timestamp in seconds.
    pub expiresAt: u64,
}

/// Persisted session metadata containing ONLY non-secret identity claims and opaque Vault handles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRecord {
    pub identity: VerifiedIdentity,
    pub refreshHandle: Option<String>,
    pub gatewayAccess: Option<StoredAccessRecord>,
    pub workbenchAccess: Option<StoredAccessRecord>,
    pub userinfoAccess: Option<StoredAccessRecord>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogoutResult {
    pub revokedUpstream: bool,
}

/// Validates that a redirect URI is verbatim `http://127.0.0.1:{port}/oidc/callback` with `1024..=65535`.
pub fn validateLoopbackRedirectUri(uri: &str) -> Result<u16, OidcError> {
    let rest = uri
        .strip_prefix("http://127.0.0.1:")
        .ok_or(OidcError::Invalid)?;
    let portStr = rest
        .strip_suffix("/oidc/callback")
        .ok_or(OidcError::Invalid)?;
    if portStr.is_empty()
        || portStr.len() > 5
        || portStr.starts_with('0')
        || !portStr.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(OidcError::Invalid);
    }
    let port: u16 = portStr.parse().map_err(|_| OidcError::Invalid)?;
    if port < 1024 {
        return Err(OidcError::Invalid);
    }
    if uri != format!("http://127.0.0.1:{port}/oidc/callback") {
        return Err(OidcError::Invalid);
    }
    Ok(port)
}

struct CachedJwks {
    keys: Vec<jwt::PublicKey>,
    fetchedAt: Instant,
    lastForcedAt: Option<Instant>,
}

struct ClientInner {
    profile: String,
    issuer: String,
    clientId: String,
    authorizeUrl: Url,
    tokenUrl: Url,
    jwksUrl: Url,
    revokeUrl: Url,
    #[cfg(debug_assertions)]
    localDev: bool,
    jwks: Mutex<Option<CachedJwks>>,
}

#[derive(Clone)]
pub struct OidcClient {
    inner: Arc<ClientInner>,
}

impl OidcClient {
    /// Production public-HTTPS OIDC client. Rejects HTTP, loopback, private IPs and non-`/oidc` issuers.
    pub fn new(config: OidcConfig) -> Result<Self, OidcError> {
        validateConfigIdentity(&config)?;
        let parsed = Url::parse(&config.issuer).map_err(|_| OidcError::Invalid)?;
        let originStr = parsed.origin().ascii_serialization();
        if !origin::publicOrigin(&originStr) || config.issuer != format!("{originStr}/oidc") {
            return Err(OidcError::Forbidden);
        }
        Self::build(config, false)
    }

    /// Local development OIDC client for non-release builds only (`http://127.0.0.1:{>=1024}/oidc`).
    #[cfg(debug_assertions)]
    pub fn localDev(config: OidcConfig) -> Result<Self, OidcError> {
        validateConfigIdentity(&config)?;
        let parsed = Url::parse(&config.issuer).map_err(|_| OidcError::Invalid)?;
        let port = parsed
            .port()
            .filter(|&p| p >= 1024)
            .ok_or(OidcError::Forbidden)?;
        if parsed.scheme() != "http"
            || parsed.host() != Some(url::Host::Ipv4(std::net::Ipv4Addr::LOCALHOST))
            || config.issuer != format!("http://127.0.0.1:{port}/oidc")
        {
            return Err(OidcError::Forbidden);
        }
        Self::build(config, true)
    }

    fn build(
        config: OidcConfig,
        #[allow(unused_variables)] localDev: bool,
    ) -> Result<Self, OidcError> {
        let authorizeUrl =
            Url::parse(&format!("{}/authorize", config.issuer)).map_err(|_| OidcError::Invalid)?;
        let tokenUrl =
            Url::parse(&format!("{}/token", config.issuer)).map_err(|_| OidcError::Invalid)?;
        let jwksUrl =
            Url::parse(&format!("{}/jwks", config.issuer)).map_err(|_| OidcError::Invalid)?;
        let revokeUrl =
            Url::parse(&format!("{}/revoke", config.issuer)).map_err(|_| OidcError::Invalid)?;
        Ok(Self {
            inner: Arc::new(ClientInner {
                profile: config.profile,
                issuer: config.issuer,
                clientId: config.clientId,
                authorizeUrl,
                tokenUrl,
                jwksUrl,
                revokeUrl,
                #[cfg(debug_assertions)]
                localDev,
                jwks: Mutex::new(None),
            }),
        })
    }

    pub fn issuer(&self) -> &str {
        &self.inner.issuer
    }

    pub fn clientId(&self) -> &str {
        &self.inner.clientId
    }

    pub async fn beginLogin(&self, request: AuthRequest) -> Result<PendingLogin, OidcError> {
        let joinedScope = jwt::validateAuthScopes(&request.scopes, request.audience)?;
        let ttl = request.timeout.unwrap_or(defaultLoginTimeout);
        if ttl < minLoginTimeout || ttl > maxLoginTimeout {
            return Err(OidcError::Invalid);
        }
        let server = CallbackServer::bind().await?;
        let port = server.port();
        let redirectUri = format!("http://127.0.0.1:{port}/oidc/callback");
        if validateLoopbackRedirectUri(&redirectUri)? != port {
            return Err(OidcError::Invalid);
        }
        let state = jwt::randomToken()?;
        let verifier = jwt::randomToken()?;
        let challenge = jwt::pkceChallenge(&verifier);
        let hasOpenid = request.scopes.iter().any(|s| s == "openid");
        let hasOfflineAccess = request.scopes.iter().any(|s| s == "offline_access");
        let nonce = if hasOpenid {
            Some(jwt::randomToken()?)
        } else {
            None
        };

        let mut authUrl = self.inner.authorizeUrl.clone();
        {
            let mut query = authUrl.query_pairs_mut();
            query.append_pair("response_type", "code");
            query.append_pair("client_id", &self.inner.clientId);
            query.append_pair("redirect_uri", &redirectUri);
            query.append_pair("scope", &joinedScope);
            query.append_pair("state", &state);
            query.append_pair("code_challenge", &challenge);
            query.append_pair("code_challenge_method", "S256");
            if let Some(n) = &nonce {
                query.append_pair("nonce", n);
            }
            if let Some(hint) = request.tenantHint {
                query.append_pair("tenant_hint", hint.asStr());
            }
            query.append_pair("audience", request.audience.asStr());
            if let Some(prompt) = request.prompt {
                query.append_pair("prompt", prompt.asStr());
            }
        }
        let deadline = Instant::now() + ttl;
        let expiresAt = jwt::nowUnixSecs()?.saturating_add(ttl.as_secs());
        Ok(PendingLogin {
            client: self.inner.clone(),
            server,
            expectedHost: format!("127.0.0.1:{port}"),
            redirectUri,
            authorizeUrl: authUrl.into(),
            state,
            nonce,
            verifier,
            audience: request.audience,
            hasOpenid,
            hasOfflineAccess,
            deadline,
            expiresAt,
        })
    }

    /// Refreshes and rotates the session's refresh token for `audience`.
    /// Takes `&mut OidcSession` so concurrent rotation on the same session is prevented at compile time.
    ///
    /// Note: once the upstream `/token` endpoint returns a valid rotated refresh token, `session.refresh`
    /// is persisted in OS Vault and the consumed handle is removed before JWT verification / access-token
    /// binding. Even if a subsequent transient JWKS or Vault error causes `refresh()` to return `Err`,
    /// `session.refresh` holds the new handle; hosts persisting `SessionRecord` must re-persist
    /// `session.record()` after every `refresh()` call while `!session.isRevoked()`, or clear stored
    /// state if `session.isRevoked()`.
    pub async fn refresh(
        &self,
        session: &mut OidcSession,
        audience: OidcAudience,
        scope: Option<&str>,
    ) -> Result<AccessGrant, OidcError> {
        if session.revoked {
            return Err(OidcError::SessionRevoked);
        }
        if !session.matchesClient(&self.inner) {
            return Err(OidcError::Forbidden);
        }
        let validatedScope = match scope {
            Some(raw) => Some(jwt::validateRefreshScope(raw, audience)?),
            None => None,
        };
        let oldRefreshHandle = session
            .refresh
            .clone()
            .ok_or(OidcError::MissingRefreshToken)?;
        let refreshVault = refreshVaultFor(&session.identity)?;
        let oldRefreshBytes = refreshVault
            .loadAsync(&oldRefreshHandle, &self.inner.issuer)
            .await?;
        let oldRefresh = std::str::from_utf8(&oldRefreshBytes).map_err(|_| OidcError::Protocol)?;
        if !jwt::isAsciiToken(oldRefresh, 43, 256) {
            return Err(OidcError::Protocol);
        }

        let mut formPairs: Vec<(&str, &str)> = vec![
            ("grant_type", "refresh_token"),
            ("client_id", &self.inner.clientId),
            ("refresh_token", oldRefresh),
            ("audience", audience.asStr()),
        ];
        if let Some(s) = validatedScope.as_deref() {
            formPairs.push(("scope", s));
        }
        let tokenRes = match self.inner.postTokenForm(&formPairs).await {
            Ok(res) => res,
            Err(failure) => {
                if isTransientRefreshFailure(&failure) {
                    return Err(failure.error);
                }
                if audience == OidcAudience::CodaWorkbench
                    && failure.error == OidcError::AccessDenied
                    && !matches!(
                        failure.oauthError.as_deref(),
                        Some("invalid_grant" | "invalid_client" | "unauthorized_client" | "invalid_target")
                    )
                {
                    return Err(OidcError::AccessDenied);
                }
                let _ = self.wipeLocalVault(session).await;
                let _ = self.inner.revokeTokenQuietly(oldRefresh).await;
                return Err(failure.error);
            }
        };

        let Some(nextRefresh) = tokenRes.refreshToken else {
            let _ = self.wipeLocalVault(session).await;
            let _ = self.inner.revokeTokenQuietly(oldRefresh).await;
            return Err(OidcError::Protocol);
        };
        if !jwt::isAsciiToken(&nextRefresh, 43, 256)
            || jwt::constantTimeEq(&nextRefresh, oldRefresh)
        {
            let _ = self.wipeLocalVault(session).await;
            let _ = self.inner.revokeTokenQuietly(&nextRefresh).await;
            let _ = self.inner.revokeTokenQuietly(oldRefresh).await;
            return Err(OidcError::Protocol);
        }
        if tokenRes.tokenType != "Bearer"
            || !(1..=maxExpiresInSecs).contains(&tokenRes.expiresIn)
            || !isValidResponseScope(&tokenRes.scope)
            || bearer(tokenRes.accessToken.as_bytes()).is_err()
        {
            let _ = self.wipeLocalVault(session).await;
            let _ = self.inner.revokeTokenQuietly(&nextRefresh).await;
            return Err(OidcError::Protocol);
        }

        // Persist the rotated refresh token BEFORE deleting the consumed handle,
        // so a subsequent transient JWKS outage does not lose the sole active token.
        let newRefreshHandle = match refreshVault
            .bindAsync(
                &self.inner.issuer,
                Zeroizing::new(nextRefresh.as_str().to_owned()),
            )
            .await
        {
            Ok(h) => h,
            Err(e) => {
                let _ = self.wipeLocalVault(session).await;
                let _ = self.inner.revokeTokenQuietly(&nextRefresh).await;
                return Err(OidcError::Vault(e));
            }
        };
        session.refresh = Some(newRefreshHandle);
        let _ = refreshVault.removeAsync(&oldRefreshHandle).await;

        let now = jwt::nowUnixSecs()?;
        let expectedId = (
            session.identity.subject.as_str(),
            session.identity.sessionId.as_str(),
            session.identity.tenant,
        );
        let accessClaims = match self
            .inner
            .verifyAccessToken(&tokenRes.accessToken, audience, Some(expectedId))
            .await
        {
            Ok(c) => c,
            Err(err) if isTransientJwksError(err) => return Err(err),
            Err(err) => {
                let _ = self.wipeLocalVault(session).await;
                let _ = self.inner.revokeTokenQuietly(&nextRefresh).await;
                return Err(err);
            }
        };

        let pendingIdentityUpdate = if let Some(rawId) = tokenRes.idToken.as_deref() {
            match self.inner.verifyIdToken(rawId, None).await {
                Ok(idClaims) => {
                    if idClaims.sub != session.identity.subject
                        || idClaims.sid != session.identity.sessionId
                        || idClaims.tenant != session.identity.tenant
                        || matches!(
                            (session.identity.authTime, idClaims.authTime),
                            (Some(prev), Some(next)) if prev != next
                        )
                    {
                        let _ = self.wipeLocalVault(session).await;
                        let _ = self.inner.revokeTokenQuietly(&nextRefresh).await;
                        return Err(OidcError::ClaimMismatch);
                    }
                    Some(idClaims)
                }
                Err(err) if isTransientJwksError(err) => return Err(err),
                Err(err) => {
                    let _ = self.wipeLocalVault(session).await;
                    let _ = self.inner.revokeTokenQuietly(&nextRefresh).await;
                    return Err(err);
                }
            }
        } else {
            None
        };

        let accessVault = accessVaultFor(&session.identity, audience)?;
        let newAccessHandle = accessVault
            .bindAsync(&self.inner.issuer, tokenRes.accessToken)
            .await?;
        if let Some(idClaims) = pendingIdentityUpdate {
            if idClaims.username.is_some() {
                session.identity.username = idClaims.username;
            }
            if idClaims.displayName.is_some() {
                session.identity.displayName = idClaims.displayName;
            }
            session.identity.email = idClaims.email;
            session.identity.emailVerified = idClaims.emailVerified;
            if idClaims.authTime.is_some() {
                session.identity.authTime = idClaims.authTime;
            }
        }
        let expiresAt = accessClaims.exp.min(now.saturating_add(tokenRes.expiresIn));
        let grant = AccessGrant {
            audience,
            scope: accessClaims.scope,
            expiresAt,
        };
        let oldAccessHandle = session.replaceAccess(
            audience,
            AccessSlot {
                handle: newAccessHandle,
                grant: grant.clone(),
            },
        );
        if let Some(old) = oldAccessHandle {
            let _ = accessVault.removeAsync(&old).await;
        }
        Ok(grant)
    }

    /// Wipes all Vault entries for this session and revokes the refresh token upstream.
    /// If a Vault deletion fails transiently, failed handles remain retained on the revoked session
    /// so calling `logout(&mut session)` again can finish cleaning OS Vault without reopening use.
    pub async fn logout(&self, session: &mut OidcSession) -> Result<LogoutResult, OidcError> {
        if !session.matchesClient(&self.inner) {
            return Err(OidcError::Forbidden);
        }
        let hadRefresh = session.refresh.is_some();
        let refreshToken = if let Some(handle) = session.refresh.as_ref() {
            let vault = refreshVaultFor(&session.identity)?;
            match vault.loadAsync(handle, &self.inner.issuer).await {
                Ok(bytes) => std::str::from_utf8(&bytes)
                    .ok()
                    .filter(|t| jwt::isAsciiToken(t, 43, 256))
                    .map(|t| Zeroizing::new(t.to_owned())),
                Err(_) => None,
            }
        } else {
            None
        };

        let wipeResult = self.wipeLocalVault(session).await;
        let revokedUpstream = match (hadRefresh, refreshToken.as_deref()) {
            (false, _) => true,
            (true, Some(rt)) => self.inner.revokeTokenQuietly(rt).await,
            (true, None) => false,
        };
        wipeResult?;
        Ok(LogoutResult { revokedUpstream })
    }

    /// Verifies that all stored Vault entries exist under this exact client/issuer/tenant/session scope
    /// without ever releasing any token plaintext.
    pub async fn verifyStored(&self, session: &OidcSession) -> Result<(), OidcError> {
        if session.revoked {
            return Err(OidcError::SessionRevoked);
        }
        if !session.matchesClient(&self.inner) {
            return Err(OidcError::Forbidden);
        }
        if let Some(handle) = session.refresh.as_ref() {
            refreshVaultFor(&session.identity)?
                .authorizeRecordAsync(handle, &self.inner.issuer)
                .await?;
        }
        for (audience, slot) in session.accessSlots() {
            accessVaultFor(&session.identity, audience)?
                .authorizeRecordAsync(&slot.handle, &self.inner.issuer)
                .await?;
        }
        Ok(())
    }

    /// Restores a session from non-secret metadata + opaque Vault handles after verifying
    /// issuer/client binding and confirming every handle exists in OS Vault under this exact scope.
    pub async fn restore(&self, record: SessionRecord) -> Result<OidcSession, OidcError> {
        let id = &record.identity;
        if id.profile != self.inner.profile
            || id.issuer != self.inner.issuer
            || id.clientId != self.inner.clientId
        {
            return Err(OidcError::Forbidden);
        }
        if !jwt::isSafeStr(&id.subject, 256)
            || !jwt::isSafeStr(&id.sessionId, 256)
            || !jwt::isSafeOptionalNonEmptyStr(id.username.as_deref(), 256)
            || !jwt::isSafeOptionalNonEmptyStr(id.displayName.as_deref(), 256)
            || !jwt::isSafeOptionalNonEmptyStr(id.email.as_deref(), 320)
        {
            return Err(OidcError::Invalid);
        }
        let refresh = match record.refreshHandle.as_deref() {
            Some(wire) => {
                let handle = CredentialHandle::fromWire(wire)?;
                refreshVaultFor(id)?
                    .authorizeRecordAsync(&handle, &self.inner.issuer)
                    .await?;
                Some(handle)
            }
            None => None,
        };
        let gateway = restoreAccessSlot(
            id,
            &self.inner.issuer,
            OidcAudience::CodaGateway,
            record.gatewayAccess,
        )
        .await?;
        let workbench = restoreAccessSlot(
            id,
            &self.inner.issuer,
            OidcAudience::CodaWorkbench,
            record.workbenchAccess,
        )
        .await?;
        let userinfo = restoreAccessSlot(
            id,
            &self.inner.issuer,
            OidcAudience::OidcUserinfo,
            record.userinfoAccess,
        )
        .await?;
        if refresh.is_none() && gateway.is_none() && workbench.is_none() && userinfo.is_none() {
            return Err(OidcError::Invalid);
        }
        Ok(OidcSession {
            identity: record.identity,
            refresh,
            gateway,
            workbench,
            userinfo,
            revoked: false,
        })
    }

    /// Binds a trusted public HTTPS `targetOrigin` (SSO origin or SSO-verified Relay `workerOrigin`)
    /// for authenticated `aud=codaWorkbench` (`scope=coda.workbench`, `azp=codaDesktop`) requests.
    /// In debug builds with `OidcClient::localDev`, also accepts `http://127.0.0.1:{>=1024}`.
    pub fn workbenchTarget(&self, targetOrigin: &str) -> Result<WorkbenchTarget, OidcError> {
        WorkbenchTarget::bind(self.inner.clone(), targetOrigin)
    }

    /// Persists the session's non-secret `SessionRecord` (identity + opaque Vault handles) into OS Vault
    /// under an isolated `(profile, issuer, tenant, clientId, subject)` slot. No plaintext file fallback.
    pub async fn saveSession(&self, session: &OidcSession) -> Result<(), OidcError> {
        if session.revoked {
            return Err(OidcError::SessionRevoked);
        }
        if !session.matchesClient(&self.inner) {
            return Err(OidcError::Forbidden);
        }
        let record = session.record()?;
        let bytes = serde_json::to_vec(&record).map_err(|_| OidcError::Invalid)?;
        let vault = sessionRecordVaultFor(
            &self.inner.profile,
            &self.inner.issuer,
            session.identity.tenant,
            &self.inner.clientId,
            &session.identity.subject,
        )?;
        vault
            .storeSlotAsync("sessionRecord", &self.inner.issuer, bytes)
            .await?;
        Ok(())
    }

    /// Loads and verifies a previously saved session for `(tenant, subject)` from OS Vault.
    /// Confirms `(profile, issuer, tenant, clientId, subject)` match and all stored token handles exist.
    pub async fn loadSession(
        &self,
        tenant: Tenant,
        subject: &str,
    ) -> Result<OidcSession, OidcError> {
        if !jwt::isSafeStr(subject, 256) {
            return Err(OidcError::Invalid);
        }
        let vault = sessionRecordVaultFor(
            &self.inner.profile,
            &self.inner.issuer,
            tenant,
            &self.inner.clientId,
            subject,
        )?;
        let bytes = vault
            .loadSlotAsync("sessionRecord", &self.inner.issuer)
            .await?;
        let record: SessionRecord =
            serde_json::from_slice(&bytes).map_err(|_| OidcError::Protocol)?;
        if record.identity.tenant != tenant || record.identity.subject != subject {
            return Err(OidcError::Forbidden);
        }
        self.restore(record).await
    }

    /// Deletes the persisted `SessionRecord` slot for `(tenant, subject)` from OS Vault.
    /// Idempotent when absent; call `logout(&mut session)` to revoke and wipe stored token handles.
    pub async fn deleteSession(&self, tenant: Tenant, subject: &str) -> Result<(), OidcError> {
        if !jwt::isSafeStr(subject, 256) {
            return Err(OidcError::Invalid);
        }
        let vault = sessionRecordVaultFor(
            &self.inner.profile,
            &self.inner.issuer,
            tenant,
            &self.inner.clientId,
            subject,
        )?;
        match vault.removeSlotAsync("sessionRecord").await {
            Ok(()) | Err(VaultError::Missing) => Ok(()),
            Err(e) => Err(OidcError::Vault(e)),
        }
    }

    async fn wipeLocalVault(&self, session: &mut OidcSession) -> Result<(), OidcError> {
        session.revoked = true;
        let mut firstError = None;
        if let Some(handle) = session.refresh.as_ref() {
            let vault = refreshVaultFor(&session.identity)?;
            match vault.removeAsync(handle).await {
                Ok(()) | Err(VaultError::Missing) => {
                    session.refresh = None;
                }
                Err(e) => {
                    firstError.get_or_insert(e);
                }
            }
        }
        let identity = session.identity.clone();
        for (audience, slotRef) in [
            (OidcAudience::CodaGateway, &mut session.gateway),
            (OidcAudience::CodaWorkbench, &mut session.workbench),
            (OidcAudience::OidcUserinfo, &mut session.userinfo),
        ] {
            if let Some(slot) = slotRef.as_ref() {
                let vault = accessVaultFor(&identity, audience)?;
                match vault.removeAsync(&slot.handle).await {
                    Ok(()) | Err(VaultError::Missing) => {
                        *slotRef = None;
                    }
                    Err(e) => {
                        firstError.get_or_insert(e);
                    }
                }
            }
        }
        match firstError {
            Some(e) => Err(OidcError::Vault(e)),
            None => Ok(()),
        }
    }
}

pub struct PendingLogin {
    client: Arc<ClientInner>,
    server: CallbackServer,
    expectedHost: String,
    redirectUri: String,
    authorizeUrl: String,
    state: Zeroizing<String>,
    nonce: Option<Zeroizing<String>>,
    verifier: Zeroizing<String>,
    audience: OidcAudience,
    hasOpenid: bool,
    hasOfflineAccess: bool,
    deadline: Instant,
    expiresAt: u64,
}

impl PendingLogin {
    pub fn authorizeUrl(&self) -> &str {
        &self.authorizeUrl
    }

    pub fn redirectUri(&self) -> &str {
        &self.redirectUri
    }

    /// Unix timestamp in seconds.
    pub fn expiresAt(&self) -> u64 {
        self.expiresAt
    }

    /// Waits for one valid loopback callback, immediately closes the listener,
    /// exchanges the authorization code with PKCE S256, verifies ES256 JWTs,
    /// and stores all tokens exclusively in B3 OS Vault.
    pub async fn complete(self, cancel: Cancellation) -> Result<OidcSession, OidcError> {
        if cancel.is_cancelled() {
            return Err(OidcError::Cancelled);
        }
        let outcome = self
            .server
            .wait(
                self.expectedHost,
                self.client.issuer.clone(),
                self.state,
                self.deadline,
                cancel.clone(),
            )
            .await?;
        let code = match outcome {
            CallbackOutcome::Code(code) => code,
            CallbackOutcome::Error(err) => {
                return Err(if err == "access_denied" {
                    OidcError::AccessDenied
                } else {
                    OidcError::AuthorizationFailed
                });
            }
        };
        if cancel.is_cancelled() {
            return Err(OidcError::Cancelled);
        }
        validateLoopbackRedirectUri(&self.redirectUri)?;

        let formPairs = [
            ("grant_type", "authorization_code"),
            ("client_id", self.client.clientId.as_str()),
            ("code", code.as_str()),
            ("redirect_uri", self.redirectUri.as_str()),
            ("code_verifier", self.verifier.as_str()),
            ("audience", self.audience.asStr()),
        ];
        let tokenRes = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(OidcError::Cancelled),
            res = self.client.postTokenForm(&formPairs) => res.map_err(|f| f.error)?,
        };
        let mut refreshToken = tokenRes.refreshToken;
        if cancel.is_cancelled() {
            if let Some(rt) = refreshToken.as_deref() {
                let _ = self.client.revokeTokenQuietly(rt).await;
            }
            return Err(OidcError::Cancelled);
        }

        let finish =
            async {
                if tokenRes.tokenType != "Bearer"
                    || !(1..=maxExpiresInSecs).contains(&tokenRes.expiresIn)
                    || !isValidResponseScope(&tokenRes.scope)
                    || bearer(tokenRes.accessToken.as_bytes()).is_err()
                {
                    return Err(OidcError::Protocol);
                }
                if let Some(rt) = refreshToken.as_deref() {
                    if !jwt::isAsciiToken(rt, 43, 256) {
                        return Err(OidcError::Protocol);
                    }
                } else if self.hasOfflineAccess {
                    return Err(OidcError::MissingRefreshToken);
                }
                if self.hasOpenid && tokenRes.idToken.is_none() {
                    return Err(OidcError::ClaimMismatch);
                }

                let now = jwt::nowUnixSecs()?;
                let idClaims = match tokenRes.idToken.as_deref() {
                    Some(rawId) => Some(
                        self.client
                            .verifyIdToken(rawId, self.nonce.as_deref().map(String::as_str))
                            .await?,
                    ),
                    None => None,
                };
                let expectedIdentity = idClaims
                    .as_ref()
                    .map(|c| (c.sub.as_str(), c.sid.as_str(), c.tenant));
                let accessClaims = self
                    .client
                    .verifyAccessToken(&tokenRes.accessToken, self.audience, expectedIdentity)
                    .await?;
                let (
                    subject,
                    sessionId,
                    tenant,
                    username,
                    displayName,
                    email,
                    emailVerified,
                    authTime,
                ) = match idClaims {
                    Some(id) => (
                        id.sub,
                        id.sid,
                        id.tenant,
                        id.username,
                        id.displayName,
                        id.email,
                        id.emailVerified,
                        id.authTime,
                    ),
                    None => (
                        accessClaims.sub,
                        accessClaims.sid,
                        accessClaims.tenant,
                        None,
                        None,
                        None,
                        None,
                        None,
                    ),
                };
                let identity = VerifiedIdentity {
                    profile: self.client.profile.clone(),
                    issuer: self.client.issuer.clone(),
                    tenant,
                    clientId: self.client.clientId.clone(),
                    subject,
                    sessionId,
                    username,
                    displayName,
                    email,
                    emailVerified,
                    authTime,
                };
                let refreshVault = refreshVaultFor(&identity)?;
                let refreshHandle = match refreshToken.take() {
                    Some(rt) => {
                        let backup = Zeroizing::new(rt.as_str().to_owned());
                        match refreshVault.bindAsync(&self.client.issuer, rt).await {
                            Ok(h) => {
                                refreshToken = Some(backup);
                                Some(h)
                            }
                            Err(e) => {
                                refreshToken = Some(backup);
                                return Err(OidcError::Vault(e));
                            }
                        }
                    }
                    None => None,
                };
                let accessVault = accessVaultFor(&identity, self.audience)?;
                let accessHandle = match accessVault
                    .bindAsync(&self.client.issuer, tokenRes.accessToken)
                    .await
                {
                    Ok(h) => h,
                    Err(e) => {
                        if let Some(rh) = refreshHandle.as_ref() {
                            let _ = refreshVault.removeAsync(rh).await;
                        }
                        return Err(OidcError::Vault(e));
                    }
                };
                let expiresAt = accessClaims.exp.min(now.saturating_add(tokenRes.expiresIn));
                let slot = AccessSlot {
                    handle: accessHandle,
                    grant: AccessGrant {
                        audience: self.audience,
                        scope: accessClaims.scope,
                        expiresAt,
                    },
                };
                let mut session = OidcSession {
                    identity,
                    refresh: refreshHandle,
                    gateway: None,
                    workbench: None,
                    userinfo: None,
                    revoked: false,
                };
                let _ = session.replaceAccess(self.audience, slot);
                Ok(session)
            }
            .await;

        if finish.is_err()
            && let Some(rt) = refreshToken.as_deref()
            && jwt::isAsciiToken(rt, 43, 256)
        {
            let _ = self.client.revokeTokenQuietly(rt).await;
        }
        finish
    }
}

struct AccessSlot {
    handle: CredentialHandle,
    grant: AccessGrant,
}

pub struct OidcSession {
    identity: VerifiedIdentity,
    refresh: Option<CredentialHandle>,
    gateway: Option<AccessSlot>,
    workbench: Option<AccessSlot>,
    userinfo: Option<AccessSlot>,
    revoked: bool,
}

impl fmt::Debug for OidcSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OidcSession")
            .field("issuer", &self.identity.issuer)
            .field("tenant", &self.identity.tenant)
            .field("subject", &self.identity.subject)
            .field("sessionId", &self.identity.sessionId)
            .field("hasRefresh", &self.refresh.is_some())
            .field("revoked", &self.revoked)
            .finish()
    }
}

impl OidcSession {
    pub fn identity(&self) -> &VerifiedIdentity {
        &self.identity
    }

    pub fn isRevoked(&self) -> bool {
        self.revoked
    }

    pub fn hasRefreshToken(&self) -> bool {
        !self.revoked && self.refresh.is_some()
    }

    pub fn requireTenant(&self, expected: Tenant) -> Result<(), OidcError> {
        if self.revoked {
            return Err(OidcError::SessionRevoked);
        }
        if self.identity.tenant != expected {
            return Err(OidcError::TenantMismatch);
        }
        Ok(())
    }

    pub fn accessGrant(&self, audience: OidcAudience) -> Option<&AccessGrant> {
        if self.revoked {
            return None;
        }
        match audience {
            OidcAudience::CodaGateway => self.gateway.as_ref().map(|s| &s.grant),
            OidcAudience::CodaWorkbench => self.workbench.as_ref().map(|s| &s.grant),
            OidcAudience::OidcUserinfo => self.userinfo.as_ref().map(|s| &s.grant),
        }
    }

    pub fn record(&self) -> Result<SessionRecord, OidcError> {
        if self.revoked {
            return Err(OidcError::SessionRevoked);
        }
        Ok(SessionRecord {
            identity: self.identity.clone(),
            refreshHandle: self.refresh.as_ref().map(CredentialHandle::toWire),
            gatewayAccess: self.gateway.as_ref().map(slotToRecord),
            workbenchAccess: self.workbench.as_ref().map(slotToRecord),
            userinfoAccess: self.userinfo.as_ref().map(slotToRecord),
        })
    }

    fn matchesClient(&self, client: &ClientInner) -> bool {
        self.identity.profile == client.profile
            && self.identity.issuer == client.issuer
            && self.identity.clientId == client.clientId
    }

    fn accessSlots(&self) -> Vec<(OidcAudience, &AccessSlot)> {
        let mut out = Vec::new();
        if let Some(s) = &self.gateway {
            out.push((OidcAudience::CodaGateway, s));
        }
        if let Some(s) = &self.workbench {
            out.push((OidcAudience::CodaWorkbench, s));
        }
        if let Some(s) = &self.userinfo {
            out.push((OidcAudience::OidcUserinfo, s));
        }
        out
    }

    fn replaceAccess(
        &mut self,
        audience: OidcAudience,
        next: AccessSlot,
    ) -> Option<CredentialHandle> {
        let slot = match audience {
            OidcAudience::CodaGateway => &mut self.gateway,
            OidcAudience::CodaWorkbench => &mut self.workbench,
            OidcAudience::OidcUserinfo => &mut self.userinfo,
        };
        slot.replace(next).map(|old| old.handle)
    }
}

fn slotToRecord(slot: &AccessSlot) -> StoredAccessRecord {
    StoredAccessRecord {
        handle: slot.handle.toWire(),
        scope: slot.grant.scope.clone(),
        expiresAt: slot.grant.expiresAt,
    }
}

async fn restoreAccessSlot(
    id: &VerifiedIdentity,
    issuer: &str,
    audience: OidcAudience,
    record: Option<StoredAccessRecord>,
) -> Result<Option<AccessSlot>, OidcError> {
    let Some(rec) = record else {
        return Ok(None);
    };
    let scope = jwt::validateAccessTokenScope(&rec.scope, audience)?;
    let handle = CredentialHandle::fromWire(&rec.handle)?;
    accessVaultFor(id, audience)?
        .authorizeRecordAsync(&handle, issuer)
        .await?;
    Ok(Some(AccessSlot {
        handle,
        grant: AccessGrant {
            audience,
            scope,
            expiresAt: rec.expiresAt,
        },
    }))
}

fn validateConfigIdentity(config: &OidcConfig) -> Result<(), OidcError> {
    if !jwt::isSafeStr(&config.profile, 2048)
        || config.clientId.is_empty()
        || config.clientId.len() > 128
        || !config.clientId.bytes().all(|b| b.is_ascii_graphic())
        || config.issuer.len() > 2048
    {
        return Err(OidcError::Invalid);
    }
    Ok(())
}

fn refreshVaultFor(id: &VerifiedIdentity) -> Result<Vault, OidcError> {
    Ok(Vault::oidc(&[
        "oidcRefresh",
        &id.profile,
        &id.issuer,
        id.tenant.asStr(),
        &id.clientId,
        &id.subject,
        &id.sessionId,
    ])?)
}

fn accessVaultFor(id: &VerifiedIdentity, audience: OidcAudience) -> Result<Vault, OidcError> {
    Ok(Vault::oidc(&[
        "oidcAccess",
        &id.profile,
        &id.issuer,
        id.tenant.asStr(),
        &id.clientId,
        &id.subject,
        &id.sessionId,
        audience.asStr(),
    ])?)
}

fn sessionRecordVaultFor(
    profile: &str,
    issuer: &str,
    tenant: Tenant,
    clientId: &str,
    subject: &str,
) -> Result<Vault, OidcError> {
    Ok(Vault::oidc(&[
        "oidcSessionRecord",
        profile,
        issuer,
        tenant.asStr(),
        clientId,
        subject,
    ])?)
}

struct TokenResponse {
    accessToken: Zeroizing<String>,
    tokenType: String,
    expiresIn: u64,
    refreshToken: Option<Zeroizing<String>>,
    idToken: Option<Zeroizing<String>>,
    scope: String,
}

#[derive(Deserialize)]
struct RawTokenResponse {
    #[serde(rename = "access_token")]
    accessToken: String,
    #[serde(rename = "token_type")]
    tokenType: String,
    #[serde(rename = "expires_in")]
    expiresIn: u64,
    #[serde(rename = "refresh_token", default)]
    refreshToken: Option<String>,
    #[serde(rename = "id_token", default)]
    idToken: Option<String>,
    scope: String,
}

#[derive(Deserialize)]
struct RawOAuthError {
    #[serde(default)]
    error: Option<String>,
}

struct TokenHttpFailure {
    error: OidcError,
    oauthError: Option<String>,
    refreshUnconsumed: bool,
    httpStatus: Option<u16>,
}

fn isValidResponseScope(scope: &str) -> bool {
    if scope.is_empty() || scope.len() > 512 {
        return false;
    }
    let mut count = 0usize;
    for part in scope.split_whitespace() {
        count += 1;
        if count > 16 || !jwt::isValidScopeToken(part) {
            return false;
        }
    }
    count > 0
}

fn isTransientRefreshFailure(f: &TokenHttpFailure) -> bool {
    if matches!(
        f.error,
        OidcError::Unavailable | OidcError::Timeout | OidcError::Busy | OidcError::Protocol
    ) {
        return true;
    }
    if f.error == OidcError::InvalidScope
        && f.httpStatus != Some(401)
        && f.oauthError.as_deref() == Some("invalid_scope")
    {
        return true;
    }
    if f.refreshUnconsumed
        && f.httpStatus != Some(401)
        && !matches!(
            f.oauthError.as_deref(),
            Some("invalid_grant" | "invalid_client" | "unauthorized_client" | "invalid_target")
        )
    {
        return true;
    }
    false
}

fn isTransientJwksError(err: OidcError) -> bool {
    matches!(
        err,
        OidcError::Unavailable | OidcError::Timeout | OidcError::Busy
    )
}

fn isJsonContentType(headers: &reqwest::header::HeaderMap, allowJwkSet: bool) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .map(str::trim)
        .is_some_and(|mime| {
            mime.eq_ignore_ascii_case("application/json")
                || (allowJwkSet && mime.eq_ignore_ascii_case("application/jwk-set+json"))
        })
}

impl ClientInner {
    async fn connect(&self, url: &Url) -> Result<origin::Destination, OidcError> {
        #[cfg(debug_assertions)]
        if self.localDev && url.scheme() == "http" {
            return Ok(origin::loopbackV4(url)?);
        }
        Ok(origin::connect(url).await?)
    }

    async fn readBodyLimited(
        mut reply: reqwest::Response,
        dest: &origin::Destination,
        allowJwkSet: bool,
    ) -> Result<(u16, bool, bool, Zeroizing<Vec<u8>>), OidcError> {
        if !reply
            .remote_addr()
            .is_some_and(|peer| dest.addresses.contains(&peer))
            || reply.status().is_redirection()
        {
            return Err(OidcError::Forbidden);
        }
        let status = reply.status().as_u16();
        let jsonMime = isJsonContentType(reply.headers(), allowJwkSet);
        let refreshUnconsumed = reply
            .headers()
            .get("x-coda-refresh-unconsumed")
            .and_then(|v| v.to_str().ok())
            == Some("1");
        if reply
            .content_length()
            .is_some_and(|n| n > maxResponseBytes as u64)
        {
            return Err(OidcError::Protocol);
        }
        let mut body = Zeroizing::new(Vec::new());
        while let Some(chunk) = reply.chunk().await.map_err(|_| OidcError::Unavailable)? {
            if chunk.len() > maxResponseBytes - body.len() {
                return Err(OidcError::Protocol);
            }
            body.extend_from_slice(&chunk);
        }
        Ok((status, jsonMime, refreshUnconsumed, body))
    }

    async fn fetchJwksRaw(&self) -> Result<Vec<jwt::PublicKey>, OidcError> {
        tokio::time::timeout(requestTimeout, async {
            let dest = self.connect(&self.jwksUrl).await?;
            let reply = dest
                .client
                .get(self.jwksUrl.clone())
                .header(ACCEPT, "application/jwk-set+json, application/json")
                .header(ACCEPT_ENCODING, "identity")
                .send()
                .await
                .map_err(|_| OidcError::Unavailable)?;
            let (status, jsonMime, _, body) = Self::readBodyLimited(reply, &dest, true).await?;
            if status == 429 {
                return Err(OidcError::Busy);
            }
            if status >= 500 {
                return Err(OidcError::Unavailable);
            }
            if !(200..300).contains(&status) || !jsonMime {
                return Err(OidcError::Protocol);
            }
            jwt::parseJwks(&body)
        })
        .await
        .map_err(|_| OidcError::Timeout)?
    }

    async fn jwksForKid(&self, kid: &str) -> Result<Vec<jwt::PublicKey>, OidcError> {
        let mut guard = self.jwks.lock().await;
        let now = Instant::now();
        let mut justFetched = false;
        let needsFetch = guard
            .as_ref()
            .is_none_or(|c| now.saturating_duration_since(c.fetchedAt) >= jwksTtl);
        if needsFetch {
            let keys = self.fetchJwksRaw().await?;
            let prevForce = guard.as_ref().and_then(|c| c.lastForcedAt);
            *guard = Some(CachedJwks {
                keys,
                fetchedAt: Instant::now(),
                lastForcedAt: prevForce,
            });
            justFetched = true;
        }
        let cached = guard.as_ref().expect("jwks populated");
        if cached.keys.iter().any(|k| k.kid == kid) {
            return Ok(cached.keys.clone());
        }
        if justFetched {
            return Ok(cached.keys.clone());
        }
        let canForce = cached
            .lastForcedAt
            .is_none_or(|t| Instant::now().saturating_duration_since(t) >= jwksForceCooldown);
        if canForce {
            let keys = self.fetchJwksRaw().await?;
            let now2 = Instant::now();
            *guard = Some(CachedJwks {
                keys: keys.clone(),
                fetchedAt: now2,
                lastForcedAt: Some(now2),
            });
            return Ok(keys);
        }
        Err(OidcError::Busy)
    }

    async fn verifyIdToken(
        &self,
        token: &str,
        expectedNonce: Option<&str>,
    ) -> Result<jwt::VerifiedIdClaims, OidcError> {
        let parsed = jwt::inspectHeader(token, "JWT")?;
        let keys = self.jwksForKid(&parsed.kid).await?;
        let raw: jwt::RawIdClaims = jwt::verifyAndDecode(&parsed, &keys)?;
        let now = jwt::nowUnixSecs()?;
        jwt::verifyIdClaims(raw, &self.issuer, &self.clientId, expectedNonce, now)
    }

    async fn verifyAccessToken(
        &self,
        token: &str,
        audience: OidcAudience,
        expectedIdentity: Option<(&str, &str, Tenant)>,
    ) -> Result<jwt::VerifiedAccessClaims, OidcError> {
        let parsed = jwt::inspectHeader(token, "at+jwt")?;
        let keys = self.jwksForKid(&parsed.kid).await?;
        let raw: jwt::RawAccessClaims = jwt::verifyAndDecode(&parsed, &keys)?;
        let now = jwt::nowUnixSecs()?;
        jwt::verifyAccessClaims(
            raw,
            &self.issuer,
            &self.clientId,
            audience,
            expectedIdentity,
            now,
        )
    }

    async fn postTokenForm(
        &self,
        pairs: &[(&str, &str)],
    ) -> Result<TokenResponse, TokenHttpFailure> {
        let formBody = {
            let mut encoded = url::form_urlencoded::Serializer::new(String::new());
            for (k, v) in pairs {
                encoded.append_pair(k, v);
            }
            Zeroizing::new(encoded.finish())
        };
        let run = async {
            let dest = self
                .connect(&self.tokenUrl)
                .await
                .map_err(|error| TokenHttpFailure {
                    error,
                    oauthError: None,
                    refreshUnconsumed: true,
                    httpStatus: None,
                })?;
            let reply = dest
                .client
                .post(self.tokenUrl.clone())
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(ACCEPT, "application/json")
                .header(ACCEPT_ENCODING, "identity")
                .body(formBody.as_bytes().to_vec())
                .send()
                .await
                .map_err(|_| TokenHttpFailure {
                    error: OidcError::Unavailable,
                    oauthError: None,
                    refreshUnconsumed: false,
                    httpStatus: None,
                })?;
            let (status, jsonMime, refreshUnconsumed, body) =
                Self::readBodyLimited(reply, &dest, false)
                    .await
                    .map_err(|error| TokenHttpFailure {
                        error,
                        oauthError: None,
                        refreshUnconsumed: false,
                        httpStatus: None,
                    })?;
            if status == 429 {
                return Err(TokenHttpFailure {
                    error: OidcError::Busy,
                    oauthError: None,
                    refreshUnconsumed,
                    httpStatus: Some(status),
                });
            }
            if status >= 500 {
                return Err(TokenHttpFailure {
                    error: OidcError::Unavailable,
                    oauthError: None,
                    refreshUnconsumed,
                    httpStatus: Some(status),
                });
            }
            if !(200..300).contains(&status) {
                let oauthError = serde_json::from_slice::<RawOAuthError>(&body)
                    .ok()
                    .and_then(|e| e.error);
                let error = match oauthError.as_deref() {
                    Some("invalid_grant" | "invalid_target") => OidcError::InvalidGrant,
                    Some("invalid_client" | "unauthorized_client") => OidcError::InvalidClient,
                    Some("access_denied") => OidcError::AccessDenied,
                    Some("invalid_scope") => OidcError::InvalidScope,
                    Some("invalid_request" | "unsupported_grant_type") => OidcError::Invalid,
                    _ if status == 401 => OidcError::InvalidGrant,
                    _ if status == 403 => OidcError::AccessDenied,
                    _ => OidcError::Invalid,
                };
                return Err(TokenHttpFailure {
                    error,
                    oauthError,
                    refreshUnconsumed,
                    httpStatus: Some(status),
                });
            }
            if !jsonMime {
                return Err(TokenHttpFailure {
                    error: OidcError::Protocol,
                    oauthError: None,
                    refreshUnconsumed: false,
                    httpStatus: Some(status),
                });
            }
            let raw: RawTokenResponse =
                serde_json::from_slice(&body).map_err(|_| TokenHttpFailure {
                    error: OidcError::Protocol,
                    oauthError: None,
                    refreshUnconsumed: false,
                    httpStatus: Some(status),
                })?;
            Ok(TokenResponse {
                accessToken: Zeroizing::new(raw.accessToken),
                tokenType: raw.tokenType,
                expiresIn: raw.expiresIn,
                refreshToken: raw.refreshToken.map(Zeroizing::new),
                idToken: raw.idToken.map(Zeroizing::new),
                scope: raw.scope,
            })
        };
        tokio::time::timeout(requestTimeout, run)
            .await
            .map_err(|_| TokenHttpFailure {
                error: OidcError::Timeout,
                oauthError: None,
                refreshUnconsumed: false,
                httpStatus: None,
            })?
    }

    async fn revokeTokenQuietly(&self, token: &str) -> bool {
        let formBody = {
            let mut encoded = url::form_urlencoded::Serializer::new(String::new());
            encoded.append_pair("token", token);
            encoded.append_pair("token_type_hint", "refresh_token");
            encoded.append_pair("client_id", &self.clientId);
            Zeroizing::new(encoded.finish())
        };
        let run = async {
            let dest = self.connect(&self.revokeUrl).await?;
            let reply = dest
                .client
                .post(self.revokeUrl.clone())
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(ACCEPT, "application/json")
                .header(ACCEPT_ENCODING, "identity")
                .body(formBody.as_bytes().to_vec())
                .send()
                .await
                .map_err(|_| OidcError::Unavailable)?;
            let (status, _, _, _) = Self::readBodyLimited(reply, &dest, false).await?;
            Ok::<bool, OidcError>((200..300).contains(&status))
        };
        matches!(
            tokio::time::timeout(requestTimeout, run).await,
            Ok(Ok(true))
        )
    }
}
