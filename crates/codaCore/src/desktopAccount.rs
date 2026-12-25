//! Desktop OIDC single authority, OS-keychain token vault with atomic R2 legacy migration,
//! same-account token verification, and locked-origin SSO/Gateway/Relay management calls.
//! No public API returns a plaintext OAuth/OIDC token.
#![allow(non_snake_case, non_upper_case_globals)]

pub mod migration;
mod oidcAuthority;
pub mod proxy;
pub mod relayAgent;

use crate::{
    credentials::{CredentialHandle, Vault, VaultError},
    oidc::{Tenant, jwt},
};
use migration::{
    LegacyBackupRecord, accountDirPath, legacyActiveStateNeedsReset, legacyKeyPath,
    legacyStatePath, migrateFromLegacy, readRegularBytes, resetLegacyActiveState, sha256Hex,
    vaultStatePath, writePrivateAtomic,
};
use oidcAuthority::{
    CallbackResult, ExpectedIdentity, JwksCache, LoopbackCallbackHandle, buildAuthorizeUrl,
    defaultBodyLimit, exchangeAuthorizationCode, liveCheckWorkbenchToken, readResponseBytesLimited,
    refreshAccessToken, revokeTokenQuietly, startLoopbackCallback, verifyGatewayAccessToken,
    verifyIdToken, verifyWorkbenchAccessToken,
};
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, ORIGIN};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::Mutex, time::timeout};
use url::Url;
use zeroize::Zeroizing;

pub use migration::deriveVaultProfile;
pub(crate) use oidcAuthority::connectOrigin;
pub use oidcAuthority::validateRootOrigin;
pub use proxy::{RelayTransportError, RelayUpstreamResponse};
pub use relayAgent::{
    RelayAgent, RelayAgentStatus, RelayConfigUpdate, RelayDirectConfig, RelayEvent, RelayHandler,
};

pub const clientId: &str = "codaDesktop";
pub const serviceUnavailableMessage: &str = "服务暂时不可用，请稍后再试";
pub(crate) const vaultStateVersion: u32 = 1;
const pendingTtlMs: u64 = 5 * 60 * 1000;
const accessRefreshWindowMs: u64 = 60 * 1000;
const refreshTransientCooldownMs: u64 = 5_000;
const refreshRateLimitDefaultCooldownMs: u64 = 10_000;
const refreshRateLimitMaxCooldownMs: u64 = 30_000;
const ssoSitesTtlMs: u64 = 60_000;
const ssoSitesFailureCooldownMs: u64 = 15_000;
const gatewayModelsTtlMs: u64 = 30_000;
const gatewayModelsMaxItems: usize = 8192;
const gatewayModelsMaxBytes: usize = 8 * 1024 * 1024;
const relayOriginTtlMs: u64 = 60_000;
const sameAccountCacheTtlMs: u64 = 15_000;
const clientPublishThrottleMs: u64 = 25_000;

#[derive(Debug, Clone)]
pub struct DesktopAccountError {
    status: u16,
    code: &'static str,
    message: String,
    upstreamTerminal: bool,
}

impl DesktopAccountError {
    pub fn badRequest(message: impl Into<String>) -> Self {
        Self {
            status: 400,
            code: "INVALID_INPUT",
            message: message.into(),
            upstreamTerminal: false,
        }
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self {
            status: 401,
            code: "UNAUTHORIZED",
            message: message.into(),
            upstreamTerminal: false,
        }
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self {
            status: 403,
            code: "FORBIDDEN",
            message: message.into(),
            upstreamTerminal: false,
        }
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self {
            status: 409,
            code: "CONFLICT",
            message: message.into(),
            upstreamTerminal: false,
        }
    }

    pub fn conflictTerminal(message: impl Into<String>) -> Self {
        Self {
            status: 409,
            code: "UPSTREAM_TERMINAL",
            message: message.into(),
            upstreamTerminal: true,
        }
    }

    pub fn tooManyRequests(message: impl Into<String>) -> Self {
        Self {
            status: 429,
            code: "RATE_LIMITED",
            message: message.into(),
            upstreamTerminal: false,
        }
    }

    pub fn badGateway(message: impl Into<String>) -> Self {
        Self {
            status: 502,
            code: "BAD_GATEWAY",
            message: message.into(),
            upstreamTerminal: false,
        }
    }

    pub fn unavailable(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 503,
            code,
            message: message.into(),
            upstreamTerminal: false,
        }
    }

    pub fn withStatus(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            upstreamTerminal: false,
        }
    }

    pub fn fromVault(err: VaultError) -> Self {
        let message = match err {
            VaultError::Invalid => "账号凭据参数无效",
            VaultError::TooLarge => "账号凭据超过长度限制",
            VaultError::Forbidden => "账号凭据校验失败",
            VaultError::Missing => "账号凭据缺失，请重新登录",
            VaultError::Busy | VaultError::Timeout | VaultError::Unavailable => {
                serviceUnavailableMessage
            }
        };
        Self {
            status: err.status(),
            code: err.code(),
            message: message.to_owned(),
            upstreamTerminal: false,
        }
    }

    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn upstreamTerminal(&self) -> bool {
        self.upstreamTerminal
    }
}

impl fmt::Display for DesktopAccountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({}): {}", self.code, self.status, self.message)
    }
}

impl std::error::Error for DesktopAccountError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DesktopAudience {
    #[serde(rename = "codaGateway")]
    CodaGateway,
    #[serde(rename = "codaWorkbench")]
    CodaWorkbench,
}

impl DesktopAudience {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::CodaGateway => "codaGateway",
            Self::CodaWorkbench => "codaWorkbench",
        }
    }

    pub fn requiredScope(self) -> &'static str {
        match self {
            Self::CodaGateway => "coda.gateway",
            Self::CodaWorkbench => "coda.workbench",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AudClaim {
    One(String),
    Many(Vec<String>),
}

impl AudClaim {
    pub(crate) fn matchesClient(&self, expected: &str) -> bool {
        match self {
            Self::One(s) => s == expected,
            Self::Many(list) => list.iter().any(|s| s == expected),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdTokenClaims {
    pub iss: String,
    pub sub: String,
    pub sid: String,
    pub tenant: Tenant,
    pub aud: AudClaim,
    pub azp: String,
    pub jti: String,
    pub iat: u64,
    pub nbf: u64,
    pub exp: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_time: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_verified: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl IdTokenClaims {
    pub(crate) fn audMatchesClient(&self, expected: &str) -> bool {
        self.aud.matchesClient(expected)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayAccessClaims {
    pub iss: String,
    pub sub: String,
    pub sid: String,
    pub tenant: Tenant,
    pub aud: String,
    pub azp: String,
    pub jti: String,
    pub iat: u64,
    pub nbf: u64,
    pub exp: u64,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub familyId: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkbenchAccessClaims {
    pub iss: String,
    pub sub: String,
    pub sid: String,
    pub tenant: Tenant,
    pub aud: String,
    pub azp: String,
    pub jti: String,
    pub iat: u64,
    pub nbf: u64,
    pub exp: u64,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub familyId: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VaultAccessEntry<C> {
    pub(crate) tokenHandle: String,
    pub(crate) claims: C,
    pub(crate) expiresAt: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VaultAccessTokens {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) codaGateway: Option<VaultAccessEntry<GatewayAccessClaims>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) codaWorkbench: Option<VaultAccessEntry<WorkbenchAccessClaims>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredAccountMetadata {
    pub(crate) issuer: String,
    pub(crate) clientId: String,
    pub(crate) userId: String,
    pub(crate) tenant: Tenant,
    pub(crate) sid: String,
    pub(crate) idTokenHandle: String,
    pub(crate) idClaims: IdTokenClaims,
    pub(crate) nonce: String,
    pub(crate) accessTokens: VaultAccessTokens,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) refreshTokenHandle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) revocationTokenHandle: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PendingRevocationMeta {
    pub(crate) issuer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) userId: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) tenant: Option<Tenant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) sid: Option<String>,
    pub(crate) tokenHandle: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VaultStateFile {
    pub(crate) version: u32,
    pub(crate) profile: String,
    pub(crate) issuer: String,
    #[serde(default)]
    pub(crate) authEpoch: u64,
    #[serde(default)]
    pub(crate) legacyResetPending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) migratedAt: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) legacyBackup: Option<LegacyBackupRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) account: Option<StoredAccountMetadata>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) pendingRevocations: Vec<PendingRevocationMeta>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) uncertainExchanges: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopAccountUser {
    pub id: String,
    pub username: String,
    pub displayName: String,
    pub tenant: Tenant,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopAccountSnapshot {
    pub issuer: String,
    pub userId: String,
    pub tenant: Tenant,
    pub sid: String,
    pub epoch: u64,
}

pub fn sameAccountSnapshot(left: &DesktopAccountSnapshot, right: &DesktopAccountSnapshot) -> bool {
    left == right
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingAuthView {
    pub verificationUri: String,
    pub expiresAt: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum PollOutcome {
    Pending {
        completing: bool,
    },
    Authenticated {
        user: DesktopAccountUser,
        tenant: Tenant,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        completed: Option<bool>,
    },
    Denied {
        message: String,
    },
    Expired,
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passwordLogin: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registration: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emailVerification: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turnstileSiteKey: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub federatedLogin: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopSiteEntry {
    pub id: Tenant,
    pub label: String,
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<SiteOptions>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopAccountStatus {
    pub enabled: bool,
    pub origin: String,
    pub sites: Vec<DesktopSiteEntry>,
    pub signedIn: bool,
    pub tenant: Option<Tenant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<DesktopAccountUser>,
    pub pending: Option<PendingAuthView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CurrentAccountView {
    pub signedIn: bool,
    pub tenant: Option<Tenant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<DesktopAccountUser>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<DesktopAccountSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogoutResult {
    pub upstreamSignedOut: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifiedSameAccount {
    pub userId: String,
    pub tenant: Tenant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteEntitlementPlan {
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteEntitlementQuota {
    pub unit: String,
    pub remaining: String,
    pub resetAt: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteEntitlement {
    pub status: String,
    pub plan: SiteEntitlementPlan,
    pub modelIds: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modelMetadata: Option<HashMap<String, serde_json::Value>>,
    pub quota: Option<SiteEntitlementQuota>,
    pub manageUrl: String,
    pub rechargeUrl: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayModelsResult {
    pub snapshot: DesktopAccountSnapshot,
    pub user: DesktopAccountUser,
    pub modelIds: Vec<String>,
    pub modelMetadata: HashMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteEntitlementResult {
    pub snapshot: DesktopAccountSnapshot,
    pub user: DesktopAccountUser,
    pub entitlement: SiteEntitlement,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayDownloadPolicy {
    pub taskId: String,
    pub mediaType: String,
    pub origins: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayDeviceItem {
    pub deviceId: String,
    pub name: String,
    pub platform: String,
    pub appVersion: String,
    pub enabled: bool,
    pub online: bool,
    pub primary: bool,
    pub primaryDirectory: String,
    pub lanAddresses: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lanCertificate: Option<String>,
    pub connectedAt: u64,
    pub lastSeenAt: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayClientItem {
    pub id: String,
    pub clientId: String,
    pub name: String,
    pub platform: String,
    pub appVersion: String,
    pub connectedDeviceId: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connectedDeviceName: Option<String>,
    pub transport: String,
    pub online: bool,
    pub lastSeenAt: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayDevicesResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<DesktopAccountSnapshot>,
    pub signedIn: bool,
    pub tenant: Option<Tenant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<DesktopAccountUser>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selfDevice: Option<RelayDeviceItem>,
    pub devices: Vec<RelayDeviceItem>,
    pub clients: Vec<RelayClientItem>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PublishRelayClientInput {
    pub clientId: String,
    pub name: String,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub appVersion: Option<String>,
    #[serde(default)]
    pub connectedDeviceId: Option<String>,
    #[serde(default)]
    pub connectedDeviceName: Option<String>,
    #[serde(default)]
    pub transport: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DesktopAccountConfig {
    pub dataDir: PathBuf,
    pub isolatedDataDir: bool,
    pub ssoOrigin: String,
    pub gatewayOrigin: Option<String>,
    pub workbenchOrigin: Option<String>,
}

pub(crate) fn nowMillis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn isValidRefreshToken(token: &str) -> bool {
    (43..=256).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(crate) fn hasRequiredScope(scope: &str, required: &str) -> bool {
    scope.split_whitespace().any(|s| s == required)
}

pub(crate) fn bindingForIdToken(issuer: &str) -> String {
    format!("desktopAccount:{issuer}:idToken")
}

pub(crate) fn bindingForRefreshToken(issuer: &str) -> String {
    format!("desktopAccount:{issuer}:refreshToken")
}

pub(crate) fn bindingForRevocationToken(issuer: &str) -> String {
    format!("desktopAccount:{issuer}:revocationToken")
}

pub(crate) fn bindingForAccess(issuer: &str, audience: &str) -> String {
    format!("desktopAccount:{issuer}:access:{audience}")
}

pub(crate) fn bindingForPendingRevocation(issuer: &str) -> String {
    format!("desktopAccount:{issuer}:pendingRevocation")
}

pub(crate) fn validateStoredAccountMetaConsistency(
    issuer: &str,
    account: &StoredAccountMetadata,
) -> Result<(), DesktopAccountError> {
    if account.issuer != issuer || account.clientId != clientId {
        return Err(DesktopAccountError::unavailable(
            "ACCOUNT_ISSUER_MISMATCH",
            serviceUnavailableMessage,
        ));
    }
    let id = &account.idClaims;
    if id.iss != issuer
        || id.azp != clientId
        || id.sub != account.userId
        || id.sid != account.sid
        || id.tenant != account.tenant
        || id.nonce.as_deref() != Some(account.nonce.as_str())
        || !id.audMatchesClient(clientId)
    {
        return Err(DesktopAccountError::unavailable(
            "ACCOUNT_CLAIMS_MISMATCH",
            serviceUnavailableMessage,
        ));
    }
    if let Some(gw) = &account.accessTokens.codaGateway
        && (gw.claims.iss != issuer
            || gw.claims.aud != "codaGateway"
            || gw.claims.azp != clientId
            || gw.claims.sub != account.userId
            || gw.claims.sid != account.sid
            || gw.claims.tenant != account.tenant
            || !hasRequiredScope(&gw.claims.scope, "coda.gateway"))
    {
        return Err(DesktopAccountError::unavailable(
            "GATEWAY_CLAIMS_MISMATCH",
            serviceUnavailableMessage,
        ));
    }
    if let Some(wb) = &account.accessTokens.codaWorkbench
        && (wb.claims.iss != issuer
            || wb.claims.aud != "codaWorkbench"
            || wb.claims.azp != clientId
            || wb.claims.sub != account.userId
            || wb.claims.sid != account.sid
            || wb.claims.tenant != account.tenant
            || !hasRequiredScope(&wb.claims.scope, "coda.workbench"))
    {
        return Err(DesktopAccountError::unavailable(
            "WORKBENCH_CLAIMS_MISMATCH",
            serviceUnavailableMessage,
        ));
    }
    Ok(())
}

fn userFromAccount(account: &StoredAccountMetadata) -> DesktopAccountUser {
    let email = account.idClaims.email.clone().filter(|e| !e.is_empty());
    let username = account
        .idClaims
        .preferred_username
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| email.clone())
        .unwrap_or_else(|| account.userId.clone());
    let displayName = account
        .idClaims
        .name
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| username.clone());
    DesktopAccountUser {
        id: account.userId.clone(),
        username,
        displayName,
        tenant: account.tenant,
        email,
    }
}

fn snapshotFromAccount(
    issuer: &str,
    account: &StoredAccountMetadata,
    epoch: u64,
) -> DesktopAccountSnapshot {
    DesktopAccountSnapshot {
        issuer: issuer.to_owned(),
        userId: account.userId.clone(),
        tenant: account.tenant,
        sid: account.sid.clone(),
        epoch,
    }
}

fn defaultSsoSites() -> Vec<DesktopSiteEntry> {
    vec![DesktopSiteEntry {
        id: Tenant::Coda,
        label: "Coda Bot 账号".to_owned(),
        available: true,
        options: None,
    }]
}

struct PendingLoginSession {
    id: u64,
    issuer: String,
    epoch: u64,
    verificationUri: String,
    expiresAt: u64,
    consumed: bool,
    exchangeUncertain: bool,
    outcome: Option<PollOutcome>,
    callbackShutdown: Arc<tokio::sync::Notify>,
}

struct RefreshCooldown {
    until: u64,
    startedAt: u64,
    status: u16,
    message: String,
}

struct CachedSsoSites {
    sites: Vec<DesktopSiteEntry>,
    expiresAt: u64,
}

struct CachedGatewayModels {
    key: String,
    expiresAt: u64,
    snapshot: DesktopAccountSnapshot,
    user: DesktopAccountUser,
    modelIds: Vec<String>,
    modelMetadata: HashMap<String, serde_json::Value>,
}

struct CachedRelayOrigin {
    issuer: String,
    origin: String,
    checkedAt: u64,
}

struct CachedSameAccount {
    key: String,
    epoch: u64,
    expiresAt: u64,
}

struct ClientPublishThrottle {
    key: String,
    lastPublishedAt: u64,
}

struct CachedMemoryAccessToken {
    token: Zeroizing<String>,
    expiresAt: u64,
    issuer: String,
    userId: String,
    sid: String,
    tenant: Tenant,
    epoch: u64,
}

struct InnerState {
    loaded: Option<VaultStateFile>,
    refreshBlockedIssuers: HashSet<String>,
    uncertainExchangeIssuers: HashSet<String>,
    refreshCooldowns: HashMap<String, RefreshCooldown>,
    accessTokenCache: HashMap<DesktopAudience, CachedMemoryAccessToken>,
    activePending: Option<PendingLoginSession>,
    nextPendingId: u64,
    gatewayModelsCache: Option<CachedGatewayModels>,
    relayOriginCache: Option<CachedRelayOrigin>,
    sameAccountCache: Option<CachedSameAccount>,
    clientPublishThrottle: Option<ClientPublishThrottle>,
}

struct SsoSitesState {
    cache: Option<CachedSsoSites>,
    cooldownUntil: u64,
}

pub struct DesktopAccountAuthority {
    accountDir: PathBuf,
    profile: String,
    ssoOrigin: String,
    gatewayOrigin: String,
    workbenchOrigin: String,
    issuer: String,
    issuerHash: String,
    vault: Vault,
    jwks: Arc<JwksCache>,
    stateLock: Mutex<InnerState>,
    sitesLock: Mutex<SsoSitesState>,
    authEpoch: AtomicU64,
    signingOutCount: AtomicUsize,
    inflightExchanges: AtomicUsize,
}

impl DesktopAccountAuthority {
    pub fn new(config: DesktopAccountConfig) -> Result<Arc<Self>, DesktopAccountError> {
        let ssoOrigin = validateRootOrigin(&config.ssoOrigin)?;
        let gatewayOrigin = match config.gatewayOrigin.as_deref().map(str::trim) {
            Some(v) if !v.is_empty() => validateRootOrigin(v)?,
            _ => ssoOrigin.clone(),
        };
        let workbenchOrigin = match config.workbenchOrigin.as_deref().map(str::trim) {
            Some(v) if !v.is_empty() => validateRootOrigin(v)?,
            _ => ssoOrigin.clone(),
        };
        let issuer = format!("{ssoOrigin}/oidc");
        let issuerHash = sha256Hex(issuer.as_bytes());
        let profile = deriveVaultProfile(&config.dataDir, config.isolatedDataDir)?;
        let vault =
            Vault::desktopAccount(&profile, &issuerHash).map_err(DesktopAccountError::fromVault)?;
        let accountDir = accountDirPath(&config.dataDir);

        Ok(Arc::new(Self {
            accountDir,
            profile,
            ssoOrigin,
            gatewayOrigin,
            workbenchOrigin,
            issuer,
            issuerHash,
            vault,
            jwks: Arc::new(JwksCache::new()),
            stateLock: Mutex::new(InnerState {
                loaded: None,
                refreshBlockedIssuers: HashSet::new(),
                uncertainExchangeIssuers: HashSet::new(),
                refreshCooldowns: HashMap::new(),
                accessTokenCache: HashMap::new(),
                activePending: None,
                nextPendingId: 1,
                gatewayModelsCache: None,
                relayOriginCache: None,
                sameAccountCache: None,
                clientPublishThrottle: None,
            }),
            sitesLock: Mutex::new(SsoSitesState {
                cache: None,
                cooldownUntil: 0,
            }),
            authEpoch: AtomicU64::new(0),
            signingOutCount: AtomicUsize::new(0),
            inflightExchanges: AtomicUsize::new(0),
        }))
    }

    pub fn ssoOrigin(&self) -> &str {
        &self.ssoOrigin
    }

    pub fn gatewayOrigin(&self) -> &str {
        &self.gatewayOrigin
    }

    pub fn workbenchOrigin(&self) -> &str {
        &self.workbenchOrigin
    }

    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    /// Run initial migration eagerly if legacy files exist and retry any pending R2 legacy reset.
    pub async fn ensureReady(&self) -> Result<(), DesktopAccountError> {
        let mut guard = self.stateLock.lock().await;
        self.ensureLoadedLocked(&mut guard).await
    }

    async fn ensureLoadedLocked(&self, inner: &mut InnerState) -> Result<(), DesktopAccountError> {
        if let Some(state) = inner.loaded.as_mut() {
            if state.legacyResetPending {
                self.tryCompleteLegacyReset(state);
            }
            return Ok(());
        }

        let vaultPath = vaultStatePath(&self.accountDir, &self.issuerHash);
        if let Some(bytes) = readRegularBytes(&vaultPath)? {
            let mut parsed: VaultStateFile = serde_json::from_slice(&bytes).map_err(|_| {
                DesktopAccountError::unavailable("VAULT_STATE_CORRUPT", serviceUnavailableMessage)
            })?;
            if parsed.version != vaultStateVersion || parsed.issuer != self.issuer {
                return Err(DesktopAccountError::unavailable(
                    "VAULT_STATE_INCOMPATIBLE",
                    serviceUnavailableMessage,
                ));
            }
            if let Some(acc) = &parsed.account {
                validateStoredAccountMetaConsistency(&self.issuer, acc)?;
            }
            self.authEpoch.store(parsed.authEpoch, Ordering::SeqCst);
            if parsed.legacyResetPending {
                self.tryCompleteLegacyReset(&mut parsed);
            }
            inner.loaded = Some(parsed);
            return Ok(());
        }

        // No vaultState<hash>.json yet: check for legacy account/{key, state<hash>.json}.
        let legacyStateExists = legacyStatePath(&self.accountDir, &self.issuerHash).exists();
        let legacyKeyExists = legacyKeyPath(&self.accountDir).exists();
        if legacyStateExists {
            if !legacyKeyExists {
                return Err(DesktopAccountError::unavailable(
                    "LEGACY_KEY_MISSING",
                    serviceUnavailableMessage,
                ));
            }
            let migrated = migrateFromLegacy(
                &self.accountDir,
                &self.profile,
                &self.issuer,
                &self.issuerHash,
            )
            .await?;
            self.authEpoch.store(migrated.authEpoch, Ordering::SeqCst);
            inner.loaded = Some(migrated);
            return Ok(());
        }

        let empty = VaultStateFile {
            version: vaultStateVersion,
            profile: self.profile.clone(),
            issuer: self.issuer.clone(),
            authEpoch: self.authEpoch.load(Ordering::SeqCst),
            legacyResetPending: false,
            migratedAt: None,
            legacyBackup: None,
            account: None,
            pendingRevocations: Vec::new(),
            uncertainExchanges: Vec::new(),
        };
        inner.loaded = Some(empty);
        Ok(())
    }

    fn writeVaultState(&self, state: &VaultStateFile) -> Result<(), DesktopAccountError> {
        let vaultPath = vaultStatePath(&self.accountDir, &self.issuerHash);
        let bytes = serde_json::to_vec_pretty(state).map_err(|_| {
            DesktopAccountError::unavailable("SERIALIZE_ERROR", serviceUnavailableMessage)
        })?;
        writePrivateAtomic(&vaultPath, &bytes)
    }

    /// Best-effort completion of a pending R2 legacy active state reset.
    /// Never rolls back already-committed keychain tokens or fails the caller on reset error.
    fn tryCompleteLegacyReset(&self, state: &mut VaultStateFile) {
        if !state.legacyResetPending {
            return;
        }
        match resetLegacyActiveState(&self.accountDir, &self.issuer, &self.issuerHash) {
            Ok(()) => {
                state.legacyResetPending = false;
                if let Err(err) = self.writeVaultState(state) {
                    tracing::warn!(
                        "[desktopAccount] failed to clear legacyResetPending flag: {}",
                        err.code()
                    );
                }
            }
            Err(err) => {
                tracing::warn!(
                    "[desktopAccount] deferred R2 legacy active state reset failed (will retry): {}",
                    err.code()
                );
            }
        }
    }

    /// Persist `VaultStateFile` and, if `triggerLegacyReset` is true and legacy active state
    /// is still non-empty (or a prior reset is pending), execute the R2 two-phase reset:
    /// 1. Atomically write `vaultState<hash>.json` with `legacyResetPending: true`.
    /// 2. Overwrite legacy `state<hash>.json` with encrypted `{"version":1}`.
    /// 3. On success, clear `legacyResetPending: false` and re-write `vaultState<hash>.json`.
    /// 4. On failure, NEVER roll back new keychain tokens; keep `legacyResetPending: true` for retry.
    fn saveState(
        &self,
        state: &mut VaultStateFile,
        triggerLegacyReset: bool,
    ) -> Result<(), DesktopAccountError> {
        state.authEpoch = self.authEpoch.load(Ordering::SeqCst);
        let shouldReset = state.legacyResetPending
            || (triggerLegacyReset
                && legacyActiveStateNeedsReset(&self.accountDir, &self.issuer, &self.issuerHash));
        if shouldReset {
            state.legacyResetPending = true;
        }
        self.writeVaultState(state)?;
        if shouldReset {
            self.tryCompleteLegacyReset(state);
        }
        Ok(())
    }

    async fn bindToken(
        &self,
        binding: &str,
        secret: String,
    ) -> Result<String, DesktopAccountError> {
        let handle = self
            .vault
            .bindRecordChunkedAsync(binding, Zeroizing::new(secret))
            .await
            .map_err(DesktopAccountError::fromVault)?;
        self.vault
            .authorizeRecordChunkedAsync(&handle, binding)
            .await
            .map_err(DesktopAccountError::fromVault)?;
        Ok(handle.toWire())
    }

    async fn replaceToken(
        &self,
        existingWireHandle: Option<&str>,
        binding: &str,
        secret: String,
    ) -> Result<String, DesktopAccountError> {
        let existing = existingWireHandle.and_then(|wire| CredentialHandle::fromWire(wire).ok());
        let handle = self
            .vault
            .replaceRecordChunkedAsync(existing.as_ref(), binding, Zeroizing::new(secret))
            .await
            .map_err(DesktopAccountError::fromVault)?;
        self.vault
            .authorizeRecordChunkedAsync(&handle, binding)
            .await
            .map_err(DesktopAccountError::fromVault)?;
        Ok(handle.toWire())
    }

    async fn loadToken(
        &self,
        wireHandle: &str,
        binding: &str,
    ) -> Result<Zeroizing<String>, DesktopAccountError> {
        let handle =
            CredentialHandle::fromWire(wireHandle).map_err(DesktopAccountError::fromVault)?;
        let bytes = self
            .vault
            .loadChunkedAsync(&handle, binding)
            .await
            .map_err(DesktopAccountError::fromVault)?;
        let text = String::from_utf8(bytes.to_vec()).map_err(|_| {
            DesktopAccountError::unavailable("VAULT_CORRUPT_UTF8", serviceUnavailableMessage)
        })?;
        Ok(Zeroizing::new(text))
    }

    async fn removeHandleQuietly(&self, wireHandle: &str) {
        if let Ok(handle) = CredentialHandle::fromWire(wireHandle) {
            let _ = self.vault.removeChunkedAsync(&handle).await;
        }
    }

    async fn removeAccountHandles(
        &self,
        account: &StoredAccountMetadata,
        keepRefreshHandles: bool,
    ) {
        self.removeHandleQuietly(&account.idTokenHandle).await;
        if let Some(gw) = &account.accessTokens.codaGateway {
            self.removeHandleQuietly(&gw.tokenHandle).await;
        }
        if let Some(wb) = &account.accessTokens.codaWorkbench {
            self.removeHandleQuietly(&wb.tokenHandle).await;
        }
        if !keepRefreshHandles {
            if let Some(rt) = &account.refreshTokenHandle {
                self.removeHandleQuietly(rt).await;
            }
            if let Some(rev) = &account.revocationTokenHandle {
                self.removeHandleQuietly(rev).await;
            }
        }
    }

    async fn stagePendingRevocationFromAccount(
        &self,
        state: &mut VaultStateFile,
        account: Option<&StoredAccountMetadata>,
        extraToken: Option<&str>,
    ) {
        let mut tokensToStage: Vec<Zeroizing<String>> = Vec::new();
        if let Some(t) = extraToken
            && isValidRefreshToken(t)
        {
            tokensToStage.push(Zeroizing::new(t.to_owned()));
        }
        if let Some(acc) = account {
            if let Some(h) = &acc.refreshTokenHandle
                && let Ok(t) = self
                    .loadToken(h, &bindingForRefreshToken(&self.issuer))
                    .await
                && isValidRefreshToken(&t)
            {
                tokensToStage.push(t);
            }
            if let Some(h) = &acc.revocationTokenHandle
                && let Ok(t) = self
                    .loadToken(h, &bindingForRevocationToken(&self.issuer))
                    .await
                && isValidRefreshToken(&t)
                && !tokensToStage
                    .iter()
                    .any(|existing| existing.as_str() == t.as_str())
            {
                tokensToStage.push(t);
            }
        }
        for token in tokensToStage {
            if let Ok(handle) = self
                .bindToken(
                    &bindingForPendingRevocation(&self.issuer),
                    token.to_string(),
                )
                .await
            {
                state.pendingRevocations.push(PendingRevocationMeta {
                    issuer: self.issuer.clone(),
                    userId: account.map(|a| a.userId.clone()),
                    tenant: account.map(|a| a.tenant),
                    sid: account.map(|a| a.sid.clone()),
                    tokenHandle: handle,
                });
            }
        }
    }

    async fn flushPendingRevocations(&self, state: &mut VaultStateFile) -> bool {
        if state.pendingRevocations.is_empty() {
            return true;
        }
        let mut remaining = Vec::new();
        let mut changed = false;
        let binding = bindingForPendingRevocation(&self.issuer);
        for item in state.pendingRevocations.drain(..) {
            let tokenRes = self.loadToken(&item.tokenHandle, &binding).await;
            match tokenRes {
                Ok(token) => {
                    if revokeTokenQuietly(&self.ssoOrigin, &token).await {
                        self.removeHandleQuietly(&item.tokenHandle).await;
                        changed = true;
                    } else {
                        remaining.push(item);
                    }
                }
                Err(_) => {
                    // Handle missing or unreadable; drop from queue.
                    self.removeHandleQuietly(&item.tokenHandle).await;
                    changed = true;
                }
            }
        }
        state.pendingRevocations = remaining;
        if changed {
            let _ = self.saveState(state, false);
        }
        state.pendingRevocations.is_empty()
    }

    async fn clearActiveAccountLocked(
        &self,
        inner: &mut InnerState,
        extraToken: Option<&str>,
    ) -> Result<(), DesktopAccountError> {
        inner.gatewayModelsCache = None;
        inner.sameAccountCache = None;
        inner.refreshCooldowns.clear();
        inner.accessTokenCache.clear();
        let removedAccount = {
            let state = inner.loaded.as_mut().expect("loaded");
            state.account.take()
        };
        if let Some(acc) = &removedAccount {
            let state = inner.loaded.as_mut().expect("loaded");
            self.stagePendingRevocationFromAccount(state, Some(acc), extraToken)
                .await;
            self.removeAccountHandles(acc, false).await;
        } else if let Some(extra) = extraToken {
            let state = inner.loaded.as_mut().expect("loaded");
            self.stagePendingRevocationFromAccount(state, None, Some(extra))
                .await;
        }
        let state = inner.loaded.as_mut().expect("loaded");
        self.saveState(state, true)?;
        let _ = self.flushPendingRevocations(state).await;
        Ok(())
    }

    async fn waitInflightExchanges(&self) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while self.inflightExchanges.load(Ordering::SeqCst) > 0
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    fn pendingViewFromInner(inner: &InnerState, issuer: &str) -> Option<PendingAuthView> {
        let pending = inner.activePending.as_ref()?;
        if pending.issuer != issuer || pending.consumed || pending.expiresAt <= nowMillis() {
            return None;
        }
        Some(PendingAuthView {
            verificationUri: pending.verificationUri.clone(),
            expiresAt: pending.expiresAt,
        })
    }

    /// Fetch public SSO sites list with 60s cache and 15s failure cooldown, falling back to the `coda` tenant only.
    pub async fn resolveSsoSites(&self) -> Vec<DesktopSiteEntry> {
        let now = nowMillis();
        {
            let guard = self.sitesLock.lock().await;
            if let Some(cached) = &guard.cache
                && cached.expiresAt > now
            {
                return cached.sites.clone();
            }
            if guard.cooldownUntil > now {
                return guard
                    .cache
                    .as_ref()
                    .map(|c| c.sites.clone())
                    .unwrap_or_else(defaultSsoSites);
            }
        }

        let fetched = self.fetchSsoSitesOnce().await;
        let mut guard = self.sitesLock.lock().await;
        match fetched {
            Ok(sites) => {
                guard.cooldownUntil = 0;
                guard.cache = Some(CachedSsoSites {
                    sites: sites.clone(),
                    expiresAt: nowMillis() + ssoSitesTtlMs,
                });
                sites
            }
            Err(_) => {
                guard.cooldownUntil = nowMillis() + ssoSitesFailureCooldownMs;
                guard
                    .cache
                    .as_ref()
                    .map(|c| c.sites.clone())
                    .unwrap_or_else(defaultSsoSites)
            }
        }
    }

    async fn fetchSsoMeta(&self) -> Result<RawSsoMeta, DesktopAccountError> {
        let url = Url::parse(&format!("{}/api/meta", self.ssoOrigin)).map_err(|_| {
            DesktopAccountError::unavailable("INVALID_META_URL", serviceUnavailableMessage)
        })?;
        let dest = connectOrigin(&url).await?;
        let response = timeout(
            Duration::from_secs(10),
            dest.client
                .get(url)
                .header(ACCEPT, "application/json")
                .header(ORIGIN, &self.ssoOrigin)
                .send(),
        )
        .await
        .map_err(|_| DesktopAccountError::unavailable("META_TIMEOUT", serviceUnavailableMessage))?
        .map_err(|_| DesktopAccountError::unavailable("META_FAILED", serviceUnavailableMessage))?;

        if !response.status().is_success() {
            return Err(DesktopAccountError::unavailable(
                "META_UPSTREAM_ERROR",
                serviceUnavailableMessage,
            ));
        }
        let bytes = readResponseBytesLimited(response, 128 * 1024).await?;
        let parsed: RawSsoMeta = serde_json::from_slice(&bytes).map_err(|_| {
            DesktopAccountError::unavailable("META_INVALID", serviceUnavailableMessage)
        })?;
        if let Some(iss) = parsed.issuer.as_deref()
            && iss != self.issuer
        {
            return Err(DesktopAccountError::unavailable(
                "META_ISSUER_MISMATCH",
                serviceUnavailableMessage,
            ));
        }
        Ok(parsed)
    }

    async fn fetchSsoSitesOnce(&self) -> Result<Vec<DesktopSiteEntry>, DesktopAccountError> {
        let meta = self.fetchSsoMeta().await?;
        let mut out = vec![DesktopSiteEntry {
            id: Tenant::Coda,
            label: "Coda Bot 账号".to_owned(),
            available: true,
            options: None,
        }];
        let mut seen = HashSet::from([Tenant::Coda]);
        for site in meta.sites {
            if !seen.insert(site.tenant) {
                continue;
            }
            let defaultLabel = match site.tenant {
                Tenant::Coda => "Coda Bot 账号",
                Tenant::SiteA => "AITREEZ",
                Tenant::SiteB => "🍑Code",
            };
            let trimmed = site.label.trim();
            let label = if trimmed.is_empty() {
                defaultLabel
            } else {
                trimmed
            };
            out.push(DesktopSiteEntry {
                id: site.tenant,
                label: label.to_owned(),
                available: true,
                options: None,
            });
        }
        Ok(out)
    }

    pub async fn status(&self) -> Result<DesktopAccountStatus, DesktopAccountError> {
        self.waitInflightExchanges().await;
        let sites = self.resolveSsoSites().await;
        let mut inner = self.stateLock.lock().await;
        self.ensureLoadedLocked(&mut inner).await?;
        let signingOut = self.signingOutCount.load(Ordering::SeqCst) > 0;
        let blocked = inner.refreshBlockedIssuers.contains(&self.issuer);
        let account = if signingOut || blocked {
            None
        } else {
            inner.loaded.as_ref().and_then(|s| s.account.as_ref())
        };
        let user = account.map(userFromAccount);
        let tenant = account.map(|a| a.tenant);
        let signedIn = account.is_some();
        let pending = if signedIn || signingOut {
            None
        } else {
            Self::pendingViewFromInner(&inner, &self.issuer)
        };
        Ok(DesktopAccountStatus {
            enabled: true,
            origin: self.ssoOrigin.clone(),
            sites,
            signedIn,
            tenant,
            user,
            pending,
        })
    }

    pub async fn me(&self) -> Result<DesktopAccountUser, DesktopAccountError> {
        self.waitInflightExchanges().await;
        let mut inner = self.stateLock.lock().await;
        self.ensureLoadedLocked(&mut inner).await?;
        if self.signingOutCount.load(Ordering::SeqCst) > 0
            || inner.refreshBlockedIssuers.contains(&self.issuer)
        {
            return Err(DesktopAccountError::unauthorized("尚未登录账号"));
        }
        let account = inner
            .loaded
            .as_ref()
            .and_then(|s| s.account.as_ref())
            .ok_or_else(|| DesktopAccountError::unauthorized("尚未登录账号"))?;
        Ok(userFromAccount(account))
    }

    pub async fn currentAccount(&self) -> Result<CurrentAccountView, DesktopAccountError> {
        self.waitInflightExchanges().await;
        let mut inner = self.stateLock.lock().await;
        self.ensureLoadedLocked(&mut inner).await?;
        if self.signingOutCount.load(Ordering::SeqCst) > 0
            || inner.refreshBlockedIssuers.contains(&self.issuer)
        {
            return Ok(CurrentAccountView {
                signedIn: false,
                tenant: None,
                user: None,
                snapshot: None,
            });
        }
        let epoch = self.authEpoch.load(Ordering::SeqCst);
        let Some(account) = inner.loaded.as_ref().and_then(|s| s.account.as_ref()) else {
            return Ok(CurrentAccountView {
                signedIn: false,
                tenant: None,
                user: None,
                snapshot: None,
            });
        };
        Ok(CurrentAccountView {
            signedIn: true,
            tenant: Some(account.tenant),
            user: Some(userFromAccount(account)),
            snapshot: Some(snapshotFromAccount(&self.issuer, account, epoch)),
        })
    }

    pub async fn assertAccountSnapshot(
        &self,
        expected: &DesktopAccountSnapshot,
    ) -> Result<(), DesktopAccountError> {
        let mut inner = self.stateLock.lock().await;
        self.ensureLoadedLocked(&mut inner).await?;
        if self.signingOutCount.load(Ordering::SeqCst) > 0
            || inner.refreshBlockedIssuers.contains(&self.issuer)
        {
            return Err(DesktopAccountError::conflict("登录账号已变化，请重新操作"));
        }
        let epoch = self.authEpoch.load(Ordering::SeqCst);
        let Some(account) = inner.loaded.as_ref().and_then(|s| s.account.as_ref()) else {
            return Err(DesktopAccountError::conflict("登录账号已变化，请重新操作"));
        };
        let actual = snapshotFromAccount(&self.issuer, account, epoch);
        if !sameAccountSnapshot(expected, &actual) {
            return Err(DesktopAccountError::conflict("登录账号已变化，请重新操作"));
        }
        Ok(())
    }

    pub async fn start(
        self: &Arc<Self>,
        tenantHint: Option<Tenant>,
    ) -> Result<PendingAuthView, DesktopAccountError> {
        if self.signingOutCount.load(Ordering::SeqCst) > 0 {
            return Err(DesktopAccountError::conflict("正在退出登录，请稍后再试"));
        }
        self.waitInflightExchanges().await;

        if let Some(hint) = tenantHint
            && hint != Tenant::Coda
        {
            let sites = self.resolveSsoSites().await;
            if !sites.iter().any(|s| s.id == hint && s.available) {
                return Err(DesktopAccountError::withStatus(
                    400,
                    "SITE_UNAVAILABLE",
                    "该合作站点暂未开放登录",
                ));
            }
        }

        let mut inner = self.stateLock.lock().await;
        self.ensureLoadedLocked(&mut inner).await?;
        if self.signingOutCount.load(Ordering::SeqCst) > 0
            || self.inflightExchanges.load(Ordering::SeqCst) > 0
        {
            return Err(DesktopAccountError::unauthorized("登录状态已变更，请重试"));
        }
        if inner
            .loaded
            .as_ref()
            .and_then(|s| s.account.as_ref())
            .is_some()
        {
            return Err(DesktopAccountError::conflict("请先退出当前账号"));
        }
        inner.refreshBlockedIssuers.remove(&self.issuer);
        inner.refreshCooldowns.clear();

        if let Some(view) = Self::pendingViewFromInner(&inner, &self.issuer) {
            return Ok(view);
        }
        if let Some(old) = inner.activePending.take() {
            old.callbackShutdown.notify_waiters();
        }

        let stateParam = jwt::randomToken().map_err(|_| {
            DesktopAccountError::unavailable("RNG_FAILED", serviceUnavailableMessage)
        })?;
        let nonce = jwt::randomToken().map_err(|_| {
            DesktopAccountError::unavailable("RNG_FAILED", serviceUnavailableMessage)
        })?;
        let verifier = jwt::randomToken().map_err(|_| {
            DesktopAccountError::unavailable("RNG_FAILED", serviceUnavailableMessage)
        })?;
        let challenge = jwt::pkceChallenge(&verifier);

        let callback: LoopbackCallbackHandle = startLoopbackCallback(
            stateParam.to_string(),
            self.issuer.clone(),
            Duration::from_millis(pendingTtlMs),
        )
        .await?;
        let verificationUri = buildAuthorizeUrl(
            &self.ssoOrigin,
            &callback.redirectUri,
            &stateParam,
            &nonce,
            &challenge,
            tenantHint,
        )?;
        let expiresAt = nowMillis() + pendingTtlMs;
        let epoch = self.authEpoch.load(Ordering::SeqCst);
        let pendingId = inner.nextPendingId;
        inner.nextPendingId += 1;

        let callbackShutdown = Arc::new(tokio::sync::Notify::new());
        let session = PendingLoginSession {
            id: pendingId,
            issuer: self.issuer.clone(),
            epoch,
            verificationUri: verificationUri.clone(),
            expiresAt,
            consumed: false,
            exchangeUncertain: false,
            outcome: None,
            callbackShutdown: callbackShutdown.clone(),
        };
        inner.activePending = Some(session);

        let authority = Arc::clone(self);
        let redirectUri = callback.redirectUri.clone();
        let verifierStr = verifier.to_string();
        let nonceStr = nonce.to_string();
        tokio::spawn(async move {
            let rx = callback.receiver;
            let cbClose = callback.shutdown;
            let result = tokio::select! {
                _ = callbackShutdown.notified() => {
                    cbClose.notify_waiters();
                    return;
                }
                res = timeout(Duration::from_millis(pendingTtlMs), rx) => match res {
                    Ok(Ok(cb)) => cb,
                    _ => {
                        cbClose.notify_waiters();
                        let mut guard = authority.stateLock.lock().await;
                        if let Some(p) = guard.activePending.as_mut()
                            && p.id == pendingId
                            && !p.consumed
                        {
                            p.consumed = true;
                            p.outcome = Some(PollOutcome::Expired);
                        }
                        return;
                    }
                }
            };
            cbClose.notify_waiters();

            match result {
                CallbackResult::Error(code) => {
                    let mut guard = authority.stateLock.lock().await;
                    if let Some(p) = guard.activePending.as_mut()
                        && p.id == pendingId
                    {
                        p.consumed = true;
                        p.outcome = Some(if code == "access_denied" {
                            PollOutcome::Denied {
                                message: "已取消授权登录".to_owned(),
                            }
                        } else {
                            PollOutcome::Failed {
                                message: "登录未完成，请重新发起登录".to_owned(),
                            }
                        });
                    }
                }
                CallbackResult::Code(code) => {
                    {
                        let mut guard = authority.stateLock.lock().await;
                        if let Some(p) = guard.activePending.as_mut()
                            && p.id == pendingId
                        {
                            p.consumed = true;
                        } else {
                            return;
                        }
                    }
                    authority.inflightExchanges.fetch_add(1, Ordering::SeqCst);
                    authority
                        .completeCodeExchange(
                            pendingId,
                            epoch,
                            &code,
                            &verifierStr,
                            &redirectUri,
                            &nonceStr,
                        )
                        .await;
                    authority.inflightExchanges.fetch_sub(1, Ordering::SeqCst);
                }
            }
        });

        Ok(PendingAuthView {
            verificationUri,
            expiresAt,
        })
    }

    async fn completeCodeExchange(
        &self,
        pendingId: u64,
        epoch: u64,
        code: &str,
        verifier: &str,
        redirectUri: &str,
        nonce: &str,
    ) {
        let exchangeId = match jwt::randomToken() {
            Ok(id) => id.to_string(),
            Err(_) => {
                self.setPendingOutcome(
                    pendingId,
                    epoch,
                    PollOutcome::Failed {
                        message: serviceUnavailableMessage.to_owned(),
                    },
                )
                .await;
                return;
            }
        };

        // Mark uncertain exchange before calling /oidc/token.
        {
            let mut inner = self.stateLock.lock().await;
            if self.ensureLoadedLocked(&mut inner).await.is_ok()
                && let Some(state) = inner.loaded.as_mut()
            {
                if !state.uncertainExchanges.contains(&exchangeId) {
                    state.uncertainExchanges.push(exchangeId.clone());
                }
                let _ = self.saveState(state, false);
            }
        }

        let now = nowMillis();
        let tokenRes =
            match exchangeAuthorizationCode(&self.ssoOrigin, code, verifier, redirectUri).await {
                Ok(res) => res,
                Err(err) => {
                    let definitive = matches!(err.httpStatus, Some(400 | 401 | 403));
                    let mut inner = self.stateLock.lock().await;
                    if definitive {
                        if let Some(state) = inner.loaded.as_mut() {
                            state.uncertainExchanges.retain(|id| id != &exchangeId);
                            let _ = self.saveState(state, false);
                        }
                    } else {
                        inner.uncertainExchangeIssuers.insert(self.issuer.clone());
                        if let Some(p) = inner.activePending.as_mut()
                            && p.id == pendingId
                        {
                            p.exchangeUncertain = true;
                        }
                    }
                    if let Some(p) = inner.activePending.as_mut()
                        && p.id == pendingId
                        && p.epoch == self.authEpoch.load(Ordering::SeqCst)
                    {
                        p.outcome = Some(PollOutcome::Failed {
                            message: if definitive {
                                "登录验证失败，请重新发起登录".to_owned()
                            } else {
                                serviceUnavailableMessage.to_owned()
                            },
                        });
                    }
                    return;
                }
            };

        let Some(refreshToken) = tokenRes.refresh_token.clone() else {
            let mut inner = self.stateLock.lock().await;
            inner.uncertainExchangeIssuers.insert(self.issuer.clone());
            if let Some(p) = inner.activePending.as_mut()
                && p.id == pendingId
            {
                p.exchangeUncertain = true;
                p.outcome = Some(PollOutcome::Failed {
                    message: "认证服务未返回有效刷新令牌".to_owned(),
                });
            }
            return;
        };

        // Stage refreshToken in pendingRevocations immediately & clear uncertainExchange.
        {
            let mut inner = self.stateLock.lock().await;
            if let Some(state) = inner.loaded.as_mut() {
                self.stagePendingRevocationFromAccount(state, None, Some(&refreshToken))
                    .await;
                state.uncertainExchanges.retain(|id| id != &exchangeId);
                let _ = self.saveState(state, false);
            }
        }

        // Verify id_token & gateway access_token with JWKS.
        let Some(idToken) = tokenRes.id_token.clone() else {
            self.failExchangeAndRevoke(pendingId, epoch, &refreshToken, "认证服务未返回身份令牌")
                .await;
            return;
        };
        let idClaims = match verifyIdToken(
            &self.jwks,
            &self.ssoOrigin,
            &self.issuer,
            &idToken,
            Some(nonce),
            false,
        )
        .await
        {
            Ok(c) => c,
            Err(err) => {
                self.failExchangeAndRevoke(pendingId, epoch, &refreshToken, err.message())
                    .await;
                return;
            }
        };
        let gatewayClaims = match verifyGatewayAccessToken(
            &self.jwks,
            &self.ssoOrigin,
            &self.issuer,
            &tokenRes.access_token,
            Some(ExpectedIdentity {
                sub: &idClaims.sub,
                sid: &idClaims.sid,
                tenant: idClaims.tenant,
            }),
        )
        .await
        {
            Ok(c) => c,
            Err(err) => {
                self.failExchangeAndRevoke(pendingId, epoch, &refreshToken, err.message())
                    .await;
                return;
            }
        };
        let gatewayExpiresAt =
            (gatewayClaims.exp * 1000).min(now.saturating_add(tokenRes.expires_in * 1000));
        let gatewayTokenVal = Zeroizing::new(tokenRes.access_token);

        // Bind durable tokens into OS keychain before acquiring stateLock to commit.
        // Short-lived access tokens stay in Rust memory (`accessTokenCache`); `refreshTokenHandle`
        // already serves logout/revocation without writing a duplicate `revocationTokenHandle`.
        let idTokenHandle = match self
            .bindToken(&bindingForIdToken(&self.issuer), idToken)
            .await
        {
            Ok(h) => h,
            Err(err) => {
                self.failExchangeAndRevoke(pendingId, epoch, &refreshToken, err.message())
                    .await;
                return;
            }
        };
        let refreshTokenHandle = match self
            .bindToken(&bindingForRefreshToken(&self.issuer), refreshToken.clone())
            .await
        {
            Ok(h) => h,
            Err(err) => {
                self.removeHandleQuietly(&idTokenHandle).await;
                self.failExchangeAndRevoke(pendingId, epoch, &refreshToken, err.message())
                    .await;
                return;
            }
        };

        let mut inner = self.stateLock.lock().await;
        let isStillValid = inner
            .activePending
            .as_ref()
            .is_some_and(|p| p.id == pendingId);
        if epoch != self.authEpoch.load(Ordering::SeqCst) || !isStillValid {
            self.removeHandleQuietly(&idTokenHandle).await;
            self.removeHandleQuietly(&refreshTokenHandle).await;
            if let Some(state) = inner.loaded.as_mut() {
                let _ = self.flushPendingRevocations(state).await;
            }
            return;
        }
        if inner
            .loaded
            .as_ref()
            .and_then(|s| s.account.as_ref())
            .is_some()
        {
            self.removeHandleQuietly(&idTokenHandle).await;
            self.removeHandleQuietly(&refreshTokenHandle).await;
            if let Some(state) = inner.loaded.as_mut() {
                let _ = self.flushPendingRevocations(state).await;
            }
            if let Some(p) = inner.activePending.as_mut()
                && p.id == pendingId
            {
                p.outcome = Some(PollOutcome::Failed {
                    message: "当前已有登录账号，请先退出后再试".to_owned(),
                });
            }
            return;
        }

        let newAccount = StoredAccountMetadata {
            issuer: self.issuer.clone(),
            clientId: clientId.to_owned(),
            userId: idClaims.sub.clone(),
            tenant: idClaims.tenant,
            sid: idClaims.sid.clone(),
            idTokenHandle,
            idClaims,
            nonce: nonce.to_owned(),
            accessTokens: VaultAccessTokens::default(),
            refreshTokenHandle: Some(refreshTokenHandle),
            revocationTokenHandle: None,
        };
        let user = userFromAccount(&newAccount);
        let tenant = newAccount.tenant;
        let accountSid = newAccount.sid.clone();

        inner.refreshBlockedIssuers.remove(&self.issuer);
        inner.refreshCooldowns.clear();
        inner.accessTokenCache.clear();
        inner.gatewayModelsCache = None;
        inner.sameAccountCache = None;

        // Remove staged pending revocation matching this freshly committed refresh token.
        let binding = bindingForPendingRevocation(&self.issuer);
        if let Some(state) = inner.loaded.as_mut() {
            let mut kept = Vec::new();
            for item in state.pendingRevocations.drain(..) {
                let isSame = self
                    .loadToken(&item.tokenHandle, &binding)
                    .await
                    .is_ok_and(|t| t.as_str() == refreshToken.as_str());
                if isSame {
                    self.removeHandleQuietly(&item.tokenHandle).await;
                } else {
                    kept.push(item);
                }
            }
            state.pendingRevocations = kept;
            state.account = Some(newAccount);
            if let Err(err) = self.saveState(state, true) {
                if let Some(p) = inner.activePending.as_mut()
                    && p.id == pendingId
                {
                    p.outcome = Some(PollOutcome::Failed {
                        message: err.message().to_owned(),
                    });
                }
                return;
            }
            let _ = self.flushPendingRevocations(state).await;
        }
        inner.accessTokenCache.insert(
            DesktopAudience::CodaGateway,
            CachedMemoryAccessToken {
                token: gatewayTokenVal,
                expiresAt: gatewayExpiresAt,
                issuer: self.issuer.clone(),
                userId: user.id.clone(),
                sid: accountSid,
                tenant,
                epoch,
            },
        );

        if let Some(p) = inner.activePending.as_mut()
            && p.id == pendingId
        {
            p.outcome = Some(PollOutcome::Authenticated {
                user,
                tenant,
                completed: Some(true),
            });
        }
    }

    async fn failExchangeAndRevoke(
        &self,
        pendingId: u64,
        epoch: u64,
        refreshToken: &str,
        message: &str,
    ) {
        tracing::warn!("登录换取令牌失败：{message}");
        let mut inner = self.stateLock.lock().await;
        if let Some(state) = inner.loaded.as_mut() {
            let _ = self.flushPendingRevocations(state).await;
        } else {
            let _ = revokeTokenQuietly(&self.ssoOrigin, refreshToken).await;
        }
        if let Some(p) = inner.activePending.as_mut()
            && p.id == pendingId
            && epoch == self.authEpoch.load(Ordering::SeqCst)
        {
            p.outcome = Some(PollOutcome::Failed {
                message: message.to_owned(),
            });
        }
    }

    async fn setPendingOutcome(&self, pendingId: u64, epoch: u64, outcome: PollOutcome) {
        let mut inner = self.stateLock.lock().await;
        if let Some(p) = inner.activePending.as_mut()
            && p.id == pendingId
            && epoch == self.authEpoch.load(Ordering::SeqCst)
        {
            p.outcome = Some(outcome);
        }
    }

    /// 仅表示回调已开始处理，不是登录凭据，也不能据此认领会话或启用接力。
    fn completingLogin(&self) -> bool {
        self.inflightExchanges.load(Ordering::SeqCst) > 0
    }

    pub async fn poll(&self) -> Result<PollOutcome, DesktopAccountError> {
        // 回调可能正在等待系统凭据存储。轮询只观察状态，不中断或重复令牌交换。
        if self.completingLogin() {
            return Ok(PollOutcome::Pending { completing: true });
        }
        let Ok(mut inner) = tokio::time::timeout(Duration::from_secs(2), self.stateLock.lock()).await else {
            return Ok(PollOutcome::Pending { completing: self.completingLogin() });
        };
        if self.completingLogin() {
            return Ok(PollOutcome::Pending { completing: true });
        }
        self.ensureLoadedLocked(&mut inner).await?;

        if let Some(account) = inner
            .loaded
            .as_ref()
            .and_then(|s| s.account.as_ref())
            .cloned()
        {
            let completed = inner.activePending.as_ref().is_some_and(|p| {
                p.issuer == self.issuer
                    && matches!(p.outcome, Some(PollOutcome::Authenticated { .. }))
            });
            if let Some(p) = inner.activePending.take() {
                p.callbackShutdown.notify_waiters();
            }
            return Ok(PollOutcome::Authenticated {
                user: userFromAccount(&account),
                tenant: account.tenant,
                completed: if completed { Some(true) } else { None },
            });
        }

        let Some(pending) = inner.activePending.as_ref() else {
            return Ok(PollOutcome::Expired);
        };
        if pending.issuer != self.issuer {
            return Ok(PollOutcome::Expired);
        }
        if let Some(outcome) = pending.outcome.clone() {
            if let Some(p) = inner.activePending.take() {
                p.callbackShutdown.notify_waiters();
            }
            return Ok(outcome);
        }
        if pending.expiresAt <= nowMillis() {
            if let Some(p) = inner.activePending.take() {
                p.callbackShutdown.notify_waiters();
            }
            return Ok(PollOutcome::Expired);
        }
        Ok(PollOutcome::Pending { completing: false })
    }

    pub async fn logout(&self) -> Result<LogoutResult, DesktopAccountError> {
        tracing::info!("退出登录");
        self.signingOutCount.fetch_add(1, Ordering::SeqCst);
        self.authEpoch.fetch_add(1, Ordering::SeqCst);

        let priorUncertain = {
            let mut inner = self.stateLock.lock().await;
            inner.refreshCooldowns.clear();
            inner.accessTokenCache.clear();
            inner.gatewayModelsCache = None;
            inner.sameAccountCache = None;
            if let Some(p) = inner.activePending.take() {
                p.callbackShutdown.notify_waiters();
                p.exchangeUncertain
            } else {
                false
            }
        };

        self.waitInflightExchanges().await;

        let result = async {
            let mut inner = self.stateLock.lock().await;
            self.ensureLoadedLocked(&mut inner).await?;
            inner.refreshBlockedIssuers.remove(&self.issuer);
            inner.refreshCooldowns.clear();
            inner.accessTokenCache.clear();

            let removedAccount = inner.loaded.as_mut().expect("loaded").account.take();
            if let Some(acc) = &removedAccount {
                let state = inner.loaded.as_mut().expect("loaded");
                self.stagePendingRevocationFromAccount(state, Some(acc), None)
                    .await;
                self.removeAccountHandles(acc, false).await;
            }
            let (flushed, hasStateUncertain) = {
                let state = inner.loaded.as_mut().expect("loaded");
                self.saveState(state, true)?;
                let flushed = self.flushPendingRevocations(state).await;
                (flushed, !state.uncertainExchanges.is_empty())
            };
            let hasUncertain = priorUncertain
                || inner.uncertainExchangeIssuers.contains(&self.issuer)
                || hasStateUncertain;
            Ok(LogoutResult {
                upstreamSignedOut: flushed && !hasUncertain,
            })
        }
        .await;

        self.signingOutCount.fetch_sub(1, Ordering::SeqCst);
        result
    }

    pub async fn invalidateAccessToken(
        &self,
        audience: DesktopAudience,
        expectedTokenSha256: Option<&str>,
    ) -> Result<(), DesktopAccountError> {
        let mut inner = self.stateLock.lock().await;
        self.ensureLoadedLocked(&mut inner).await?;
        let shouldDropMem = inner.accessTokenCache.get(&audience).is_some_and(|cached| {
            expectedTokenSha256
                .is_none_or(|expectedHash| sha256Hex(cached.token.as_bytes()) == expectedHash)
        });
        if shouldDropMem {
            inner.accessTokenCache.remove(&audience);
        }
        let Some(acc) = inner.loaded.as_ref().and_then(|s| s.account.as_ref()) else {
            return Ok(());
        };
        let handleToCheck = match audience {
            DesktopAudience::CodaGateway => acc
                .accessTokens
                .codaGateway
                .as_ref()
                .map(|e| e.tokenHandle.clone()),
            DesktopAudience::CodaWorkbench => acc
                .accessTokens
                .codaWorkbench
                .as_ref()
                .map(|e| e.tokenHandle.clone()),
        };
        let Some(handle) = handleToCheck else {
            return Ok(());
        };
        if let Some(expectedHash) = expectedTokenSha256 {
            let binding = bindingForAccess(&self.issuer, audience.asStr());
            let Ok(current) = self.loadToken(&handle, &binding).await else {
                return Ok(());
            };
            if sha256Hex(current.as_bytes()) != expectedHash {
                return Ok(());
            }
        }
        if let Some(acc) = inner.loaded.as_mut().and_then(|s| s.account.as_mut()) {
            match audience {
                DesktopAudience::CodaGateway => acc.accessTokens.codaGateway = None,
                DesktopAudience::CodaWorkbench => acc.accessTokens.codaWorkbench = None,
            }
        }
        self.removeHandleQuietly(&handle).await;
        let state = inner.loaded.as_mut().expect("loaded");
        let _ = self.saveState(state, false);
        Ok(())
    }

    pub async fn invalidateGatewayModelsCache(&self) {
        let mut inner = self.stateLock.lock().await;
        inner.gatewayModelsCache = None;
    }

    pub(crate) async fn handleSessionRevoked(&self, expectedEpoch: u64) {
        let mut inner = self.stateLock.lock().await;
        if self.ensureLoadedLocked(&mut inner).await.is_err() {
            return;
        }
        if self.authEpoch.load(Ordering::SeqCst) != expectedEpoch {
            return;
        }
        inner.refreshBlockedIssuers.insert(self.issuer.clone());
        let _ = self.clearActiveAccountLocked(&mut inner, None).await;
    }

    /// Internal single-flight access token acquisition for crate-internal trusted callers
    /// (Step 2 credentialed proxy & `relayAgent`). Never exposed as `pub`.
    pub(crate) async fn internalAccessToken(
        &self,
        audience: DesktopAudience,
        requiredTenant: Option<Tenant>,
    ) -> Result<
        (
            Zeroizing<String>,
            DesktopAccountSnapshot,
            DesktopAccountUser,
        ),
        DesktopAccountError,
    > {
        let mut inner = self.stateLock.lock().await;
        self.ensureLoadedLocked(&mut inner).await?;
        let epoch = self.authEpoch.load(Ordering::SeqCst);
        self.ensureAudienceAccessTokenLocked(&mut inner, audience, requiredTenant, epoch)
            .await
    }

    async fn ensureAudienceAccessTokenLocked(
        &self,
        inner: &mut InnerState,
        audience: DesktopAudience,
        requiredTenant: Option<Tenant>,
        epoch: u64,
    ) -> Result<
        (
            Zeroizing<String>,
            DesktopAccountSnapshot,
            DesktopAccountUser,
        ),
        DesktopAccountError,
    > {
        if self.signingOutCount.load(Ordering::SeqCst) > 0
            || inner.refreshBlockedIssuers.contains(&self.issuer)
        {
            return Err(DesktopAccountError::unauthorized("登录已失效，请重新登录"));
        }
        let account = inner
            .loaded
            .as_ref()
            .and_then(|s| s.account.as_ref())
            .cloned()
            .ok_or_else(|| DesktopAccountError::unauthorized("尚未登录账号"))?;

        if let Some(reqTenant) = requiredTenant
            && account.tenant != reqTenant
        {
            return Err(DesktopAccountError::forbidden(
                "当前登录账号不属于所选租户，请切换租户重新登录",
            ));
        }

        let cooldownKey = format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            account.issuer,
            account.userId,
            account.tenant.asStr(),
            account.sid,
            epoch,
            audience.asStr()
        );
        if let Some(cd) = inner.refreshCooldowns.get(&cooldownKey) {
            if nowMillis() < cd.until {
                return Err(DesktopAccountError::withStatus(
                    cd.status,
                    if cd.status == 429 {
                        "RATE_LIMITED"
                    } else {
                        "REFRESH_COOLDOWN"
                    },
                    cd.message.clone(),
                ));
            }
            inner.refreshCooldowns.remove(&cooldownKey);
        }

        // Try valid cached access token first.
        if let Some(cachedToken) = self
            .tryValidCachedAccess(inner, &account, audience, epoch)
            .await?
        {
            let snapshot = snapshotFromAccount(&self.issuer, &account, epoch);
            let user = userFromAccount(&account);
            return Ok((cachedToken, snapshot, user));
        }

        // Rotate refresh token to obtain a fresh access token.
        let rotateRes = self.rotateRefreshLocked(inner, audience, epoch).await;
        match rotateRes {
            Ok((token, acc)) => {
                inner.refreshCooldowns.remove(&cooldownKey);
                let snapshot = snapshotFromAccount(&self.issuer, &acc, epoch);
                let user = userFromAccount(&acc);
                Ok((token, snapshot, user))
            }
            Err((err, retryAfter)) => {
                let now = nowMillis();
                if err.status() == 429 {
                    let cdMs = retryAfter
                        .map(|s| {
                            (s * 1000)
                                .clamp(refreshTransientCooldownMs, refreshRateLimitMaxCooldownMs)
                        })
                        .unwrap_or(refreshRateLimitDefaultCooldownMs);
                    inner.refreshCooldowns.insert(
                        cooldownKey,
                        RefreshCooldown {
                            until: now + cdMs,
                            startedAt: now,
                            status: 429,
                            message: err.message().to_owned(),
                        },
                    );
                } else if err.status() >= 500 {
                    inner.refreshCooldowns.insert(
                        cooldownKey,
                        RefreshCooldown {
                            until: now + refreshTransientCooldownMs,
                            startedAt: now,
                            status: 503,
                            message: serviceUnavailableMessage.to_owned(),
                        },
                    );
                }
                Err(err)
            }
        }
    }

    async fn verifyAccessTokenExp(
        &self,
        account: &StoredAccountMetadata,
        audience: DesktopAudience,
        token: &str,
    ) -> Result<Option<u64>, DesktopAccountError> {
        let expected = ExpectedIdentity {
            sub: &account.userId,
            sid: &account.sid,
            tenant: account.tenant,
        };
        match audience {
            DesktopAudience::CodaGateway => {
                match verifyGatewayAccessToken(
                    &self.jwks,
                    &self.ssoOrigin,
                    &self.issuer,
                    token,
                    Some(expected),
                )
                .await
                {
                    Ok(c) => Ok(Some(c.exp)),
                    Err(err) if err.status() >= 500 => Err(err),
                    Err(_) => Ok(None),
                }
            }
            DesktopAudience::CodaWorkbench => {
                match verifyWorkbenchAccessToken(
                    &self.jwks,
                    &self.ssoOrigin,
                    &self.issuer,
                    token,
                    Some(expected),
                )
                .await
                {
                    Ok(c) => Ok(Some(c.exp)),
                    Err(err) if err.status() >= 500 => Err(err),
                    Err(_) => Ok(None),
                }
            }
        }
    }

    async fn tryValidCachedAccess(
        &self,
        inner: &mut InnerState,
        account: &StoredAccountMetadata,
        audience: DesktopAudience,
        epoch: u64,
    ) -> Result<Option<Zeroizing<String>>, DesktopAccountError> {
        let now = nowMillis();
        if let Some(cached) = inner.accessTokenCache.get(&audience) {
            let identityMatches = cached.epoch == epoch
                && cached.issuer == self.issuer
                && cached.userId == account.userId
                && cached.sid == account.sid
                && cached.tenant == account.tenant;
            if identityMatches && cached.expiresAt > now.saturating_add(accessRefreshWindowMs) {
                let token = cached.token.clone();
                let expiresAt = cached.expiresAt;
                if let Some(verifiedExpSecs) =
                    self.verifyAccessTokenExp(account, audience, &token).await?
                {
                    let effectiveExp = expiresAt.min(verifiedExpSecs * 1000);
                    if effectiveExp > nowMillis().saturating_add(accessRefreshWindowMs) {
                        return Ok(Some(token));
                    }
                }
            }
            inner.accessTokenCache.remove(&audience);
        }

        // Backward-compatible fallback for legacy Keychain-persisted access tokens.
        let binding = bindingForAccess(&self.issuer, audience.asStr());
        let (handle, expiresAt) = match audience {
            DesktopAudience::CodaGateway => {
                let Some(entry) = &account.accessTokens.codaGateway else {
                    return Ok(None);
                };
                (&entry.tokenHandle, entry.expiresAt)
            }
            DesktopAudience::CodaWorkbench => {
                let Some(entry) = &account.accessTokens.codaWorkbench else {
                    return Ok(None);
                };
                (&entry.tokenHandle, entry.expiresAt)
            }
        };
        if expiresAt <= now.saturating_add(accessRefreshWindowMs) {
            return Ok(None);
        }
        let Ok(token) = self.loadToken(handle, &binding).await else {
            return Ok(None);
        };
        let Some(verifiedExpSecs) = self.verifyAccessTokenExp(account, audience, &token).await?
        else {
            return Ok(None);
        };
        let effectiveExp = expiresAt.min(verifiedExpSecs * 1000);
        if effectiveExp <= nowMillis().saturating_add(accessRefreshWindowMs) {
            return Ok(None);
        }
        inner.accessTokenCache.insert(
            audience,
            CachedMemoryAccessToken {
                token: token.clone(),
                expiresAt: effectiveExp,
                issuer: self.issuer.clone(),
                userId: account.userId.clone(),
                sid: account.sid.clone(),
                tenant: account.tenant,
                epoch,
            },
        );
        Ok(Some(token))
    }

    async fn rotateRefreshLocked(
        &self,
        inner: &mut InnerState,
        audience: DesktopAudience,
        epoch: u64,
    ) -> Result<(Zeroizing<String>, StoredAccountMetadata), (DesktopAccountError, Option<u64>)>
    {
        if inner.refreshBlockedIssuers.contains(&self.issuer) {
            return Err((
                DesktopAccountError::unauthorized("登录已失效，请重新登录"),
                None,
            ));
        }
        if epoch != self.authEpoch.load(Ordering::SeqCst) {
            return Err((
                DesktopAccountError::unauthorized("登录状态已变更，请重试"),
                None,
            ));
        }
        let account = inner
            .loaded
            .as_ref()
            .and_then(|s| s.account.as_ref())
            .cloned()
            .ok_or_else(|| (DesktopAccountError::unauthorized("尚未登录账号"), None))?;

        let Some(refreshHandle) = account.refreshTokenHandle.clone() else {
            inner.refreshBlockedIssuers.insert(self.issuer.clone());
            let _ = self.clearActiveAccountLocked(inner, None).await;
            return Err((
                DesktopAccountError::unauthorized("登录凭据已过期，请重新登录"),
                None,
            ));
        };
        let refreshToken = match self
            .loadToken(&refreshHandle, &bindingForRefreshToken(&self.issuer))
            .await
        {
            Ok(t) => t,
            Err(err) => return Err((err, None)),
        };

        let tokenResponse = match refreshAccessToken(&self.ssoOrigin, &refreshToken, audience).await
        {
            Ok(res) => res,
            Err(err) => {
                tracing::warn!(
                    audience = ?audience,
                    status = ?err.httpStatus,
                    oauthError = err.oauthError.as_deref().unwrap_or("-"),
                    permanent = err.permanent,
                    "刷新登录凭据失败"
                );
                if !err.permanent {
                    // Transient failure (429 / 5xx / network): preserve existing refreshToken.
                    if err.httpStatus == Some(429) {
                        return Err((
                            DesktopAccountError::tooManyRequests("请求过于频繁，请稍后再试"),
                            err.retryAfterSeconds,
                        ));
                    }
                    return Err((
                        DesktopAccountError::unavailable(
                            "REFRESH_TRANSIENT",
                            serviceUnavailableMessage,
                        ),
                        None,
                    ));
                }
                if audience == DesktopAudience::CodaWorkbench
                    && err.httpStatus == Some(403)
                    && err.oauthError.as_deref() != Some("invalid_grant")
                    && err.oauthError.as_deref() != Some("invalid_client")
                {
                    return Err((
                        DesktopAccountError::forbidden("当前账号暂不支持获取工作台令牌"),
                        None,
                    ));
                }
                // Permanent failure: block issuer, clear session & stage pending revocation.
                inner.refreshBlockedIssuers.insert(self.issuer.clone());
                let _ = self
                    .clearActiveAccountLocked(inner, Some(&refreshToken))
                    .await;
                let msg = if err.oauthError.as_deref() == Some("invalid_target") {
                    "登录权限已更新，请重新登录".to_owned()
                } else {
                    err.description
                        .unwrap_or_else(|| "登录已失效，请重新登录".to_owned())
                };
                return Err((DesktopAccountError::unauthorized(msg), None));
            }
        };

        let Some(nextRefreshToken) = tokenResponse.refresh_token.clone() else {
            return Err((
                DesktopAccountError::unavailable(
                    "MISSING_ROTATED_REFRESH",
                    serviceUnavailableMessage,
                ),
                None,
            ));
        };

        if epoch != self.authEpoch.load(Ordering::SeqCst) {
            let _ = self
                .clearActiveAccountLocked(inner, Some(&nextRefreshToken))
                .await;
            return Err((
                DesktopAccountError::unauthorized("登录已取消，请重新登录"),
                None,
            ));
        }

        // Step 1 (critical): Persist rotated R1 into OS keychain FIRST (in-place on the
        // existing refresh handle to avoid macOS Keychain add+delete churn), and clean up any
        // legacy duplicate revocation/access handles or pending R2 legacy active state reset.
        let oldRefreshHandle = account.refreshTokenHandle.clone();
        let oldRevocationHandle = account.revocationTokenHandle.clone();
        let oldAudienceHandle = match audience {
            DesktopAudience::CodaGateway => account
                .accessTokens
                .codaGateway
                .as_ref()
                .map(|e| e.tokenHandle.clone()),
            DesktopAudience::CodaWorkbench => account
                .accessTokens
                .codaWorkbench
                .as_ref()
                .map(|e| e.tokenHandle.clone()),
        };

        let newRefreshHandle = if nextRefreshToken.as_str() == refreshToken.as_str() {
            refreshHandle.clone()
        } else {
            match self
                .replaceToken(
                    oldRefreshHandle.as_deref(),
                    &bindingForRefreshToken(&self.issuer),
                    nextRefreshToken.clone(),
                )
                .await
            {
                Ok(h) => h,
                Err(err) => return Err((err, None)),
            }
        };

        let refreshHandleChanged = oldRefreshHandle.as_deref() != Some(newRefreshHandle.as_str());
        let needsStep1Save = refreshHandleChanged
            || oldRevocationHandle.is_some()
            || oldAudienceHandle.is_some()
            || inner.loaded.as_ref().is_some_and(|s| s.legacyResetPending)
            || legacyActiveStateNeedsReset(&self.accountDir, &self.issuer, &self.issuerHash);

        inner.accessTokenCache.remove(&audience);
        if let Some(acc) = inner.loaded.as_mut().and_then(|s| s.account.as_mut()) {
            acc.refreshTokenHandle = Some(newRefreshHandle.clone());
            acc.revocationTokenHandle = None;
            match audience {
                DesktopAudience::CodaGateway => acc.accessTokens.codaGateway = None,
                DesktopAudience::CodaWorkbench => acc.accessTokens.codaWorkbench = None,
            }
        }
        if needsStep1Save {
            let state = inner.loaded.as_mut().expect("loaded");
            if let Err(err) = self.saveState(state, true) {
                // Failed to write vaultState before committing a newly allocated R1 pointer.
                if refreshHandleChanged {
                    self.removeHandleQuietly(&newRefreshHandle).await;
                }
                return Err((err, None));
            }
        }
        // Clean up superseded legacy/rotated handles after R1 is safely committed.
        if refreshHandleChanged
            && let Some(h) = oldRefreshHandle
        {
            self.removeHandleQuietly(&h).await;
        }
        if let Some(h) = oldRevocationHandle {
            self.removeHandleQuietly(&h).await;
        }
        if let Some(h) = oldAudienceHandle {
            self.removeHandleQuietly(&h).await;
        }

        // Step 2: Verify new access_token (and optional id_token) with JWKS and update memory cache.
        let now = nowMillis();
        let expected = ExpectedIdentity {
            sub: &account.userId,
            sid: &account.sid,
            tenant: account.tenant,
        };
        let accessTokenVal = Zeroizing::new(tokenResponse.access_token.clone());

        let verifiedResult: Result<u64, DesktopAccountError> = async {
            let verifiedExpiresAt = match audience {
                DesktopAudience::CodaGateway => {
                    let claims = verifyGatewayAccessToken(
                        &self.jwks,
                        &self.ssoOrigin,
                        &self.issuer,
                        &tokenResponse.access_token,
                        Some(expected),
                    )
                    .await?;
                    (claims.exp * 1000).min(now.saturating_add(tokenResponse.expires_in * 1000))
                }
                DesktopAudience::CodaWorkbench => {
                    let claims = verifyWorkbenchAccessToken(
                        &self.jwks,
                        &self.ssoOrigin,
                        &self.issuer,
                        &tokenResponse.access_token,
                        Some(expected),
                    )
                    .await?;
                    (claims.exp * 1000).min(now.saturating_add(tokenResponse.expires_in * 1000))
                }
            };

            let mut idMetadataDirty = false;
            let mut oldIdHandleToRemove: Option<String> = None;
            let mut allocatedIdHandle: Option<String> = None;
            if let Some(nextIdToken) = tokenResponse.id_token {
                let nextIdClaims = verifyIdToken(
                    &self.jwks,
                    &self.ssoOrigin,
                    &self.issuer,
                    &nextIdToken,
                    None,
                    false,
                )
                .await?;
                if nextIdClaims.sub != account.userId
                    || nextIdClaims.sid != account.sid
                    || nextIdClaims.tenant != account.tenant
                {
                    return Err(DesktopAccountError::unauthorized(
                        "刷新后的身份声明与当前账号不一致",
                    ));
                }
                let oldIdHandle = inner
                    .loaded
                    .as_ref()
                    .and_then(|s| s.account.as_ref())
                    .map(|a| a.idTokenHandle.clone());
                let newIdHandle = self
                    .replaceToken(
                        oldIdHandle.as_deref(),
                        &bindingForIdToken(&self.issuer),
                        nextIdToken,
                    )
                    .await?;
                if oldIdHandle.as_deref() != Some(newIdHandle.as_str()) {
                    oldIdHandleToRemove = oldIdHandle;
                    allocatedIdHandle = Some(newIdHandle.clone());
                }
                if let Some(acc) = inner.loaded.as_mut().and_then(|s| s.account.as_mut()) {
                    acc.idTokenHandle = newIdHandle;
                    if let Some(n) = &nextIdClaims.nonce {
                        acc.nonce = n.clone();
                    }
                    acc.idClaims = nextIdClaims;
                    idMetadataDirty = true;
                }
            }

            if epoch != self.authEpoch.load(Ordering::SeqCst) {
                if let Some(h) = allocatedIdHandle {
                    self.removeHandleQuietly(&h).await;
                }
                return Err(DesktopAccountError::unauthorized("登录已取消，请重新登录"));
            }
            if idMetadataDirty {
                let state = inner.loaded.as_mut().expect("loaded");
                if let Err(err) = self.saveState(state, false) {
                    if let Some(h) = allocatedIdHandle {
                        self.removeHandleQuietly(&h).await;
                    }
                    return Err(err);
                }
                if let Some(old) = oldIdHandleToRemove {
                    self.removeHandleQuietly(&old).await;
                }
            }
            Ok(verifiedExpiresAt)
        }
        .await;

        match verifiedResult {
            Ok(verifiedExpiresAt) => {
                let updated = inner
                    .loaded
                    .as_ref()
                    .and_then(|s| s.account.as_ref())
                    .cloned()
                    .ok_or_else(|| (DesktopAccountError::unauthorized("尚未登录账号"), None))?;
                inner.accessTokenCache.insert(
                    audience,
                    CachedMemoryAccessToken {
                        token: accessTokenVal.clone(),
                        expiresAt: verifiedExpiresAt,
                        issuer: self.issuer.clone(),
                        userId: updated.userId.clone(),
                        sid: updated.sid.clone(),
                        tenant: updated.tenant,
                        epoch,
                    },
                );
                Ok((accessTokenVal, updated))
            }
            Err(err) => {
                if err.status() >= 500 {
                    // Keep the already-persisted R1 refresh token intact on transient JWKS/5xx errors.
                    return Err((err, None));
                }
                inner.refreshBlockedIssuers.insert(self.issuer.clone());
                let _ = self
                    .clearActiveAccountLocked(inner, Some(&nextRefreshToken))
                    .await;
                Err((err, None))
            }
        }
    }

    /// Verify a bearer token belongs to the currently signed-in desktop account.
    /// - Local ES256 JWKS verification (30s TTL + 5s unknown-kid cooldown).
    /// - When `requireLiveCheck` is true (write requests), performs live verification against SSO
    ///   `GET /api/auth/me` (real-time session/sid/user check for public desktop clients).
    /// - Returns 401 on invalid/expired, 403 on cross-account/cross-tenant, 503 on upstream failure.
    pub async fn verifySameAccountToken(
        &self,
        bearer: &str,
        requireLiveCheck: bool,
    ) -> Result<VerifiedSameAccount, DesktopAccountError> {
        if bearer.len() < 16
            || bearer.len() > 16384
            || !bearer
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'-'))
        {
            return Err(DesktopAccountError::unauthorized(
                "账号登录凭证无效或已过期，请重新登录",
            ));
        }

        let (account, epoch, cacheKey) = {
            let mut inner = self.stateLock.lock().await;
            self.ensureLoadedLocked(&mut inner).await?;
            if self.signingOutCount.load(Ordering::SeqCst) > 0
                || inner.refreshBlockedIssuers.contains(&self.issuer)
            {
                return Err(DesktopAccountError::unauthorized(
                    "目标设备尚未登录账号，无法使用接力连接",
                ));
            }
            let epoch = self.authEpoch.load(Ordering::SeqCst);
            let account = inner
                .loaded
                .as_ref()
                .and_then(|s| s.account.as_ref())
                .cloned()
                .ok_or_else(|| {
                    DesktopAccountError::unauthorized("目标设备尚未登录账号，无法使用接力连接")
                })?;
            let tokenHash = sha256Hex(bearer.as_bytes());
            let cacheKey = format!(
                "{}\n{}\n{}\n{}\n{}",
                self.issuer,
                account.userId,
                account.tenant.asStr(),
                account.sid,
                tokenHash
            );
            if !requireLiveCheck
                && let Some(cached) = &inner.sameAccountCache
                && cached.key == cacheKey
                && cached.epoch == epoch
                && cached.expiresAt > nowMillis()
            {
                return Ok(VerifiedSameAccount {
                    userId: account.userId,
                    tenant: account.tenant,
                });
            }
            (account, epoch, cacheKey)
        };

        let claims = match verifyWorkbenchAccessToken(
            &self.jwks,
            &self.ssoOrigin,
            &self.issuer,
            bearer,
            None,
        )
        .await
        {
            Ok(c) => c,
            Err(err) if err.status() >= 500 => return Err(err),
            Err(_) => {
                return Err(DesktopAccountError::unauthorized(
                    "账号登录凭证无效或已过期，请重新登录",
                ));
            }
        };

        if claims.sub != account.userId || claims.tenant != account.tenant {
            return Err(DesktopAccountError::forbidden(
                "两端登录的账号不一致，请切换为同一账号",
            ));
        }

        if requireLiveCheck {
            let (liveUserId, liveTenant) =
                match liveCheckWorkbenchToken(&self.ssoOrigin, bearer).await {
                    Ok(pair) => pair,
                    Err(err) => {
                        if err.status() == 401 || err.status() == 403 {
                            let mut inner = self.stateLock.lock().await;
                            if inner
                                .sameAccountCache
                                .as_ref()
                                .is_some_and(|c| c.key == cacheKey)
                            {
                                inner.sameAccountCache = None;
                            }
                        }
                        return Err(err);
                    }
                };
            if liveUserId != account.userId || liveTenant != account.tenant {
                let mut inner = self.stateLock.lock().await;
                if inner
                    .sameAccountCache
                    .as_ref()
                    .is_some_and(|c| c.key == cacheKey)
                {
                    inner.sameAccountCache = None;
                }
                return Err(DesktopAccountError::forbidden(
                    "两端登录的账号不一致，请切换为同一账号",
                ));
            }
        }

        // Re-verify active account snapshot did not change during network round-trip.
        let mut inner = self.stateLock.lock().await;
        let currentEpoch = self.authEpoch.load(Ordering::SeqCst);
        let stillSame = currentEpoch == epoch
            && self.signingOutCount.load(Ordering::SeqCst) == 0
            && inner
                .loaded
                .as_ref()
                .and_then(|s| s.account.as_ref())
                .is_some_and(|a| {
                    a.userId == account.userId && a.tenant == account.tenant && a.sid == account.sid
                });
        if !stillSame {
            return Err(DesktopAccountError::unauthorized(
                "目标设备登录状态已变更，请重新连接",
            ));
        }

        inner.sameAccountCache = Some(CachedSameAccount {
            key: cacheKey,
            epoch,
            expiresAt: (nowMillis() + sameAccountCacheTtlMs).min(claims.exp * 1000),
        });
        Ok(VerifiedSameAccount {
            userId: account.userId,
            tenant: account.tenant,
        })
    }

    /// List gateway models (`/v1/models`) with 30s cache, 401 single retry, and stale fallback on 429/5xx.
    pub async fn listGatewayModels(
        &self,
        tenant: Option<Tenant>,
        fresh: bool,
    ) -> Result<GatewayModelsResult, DesktopAccountError> {
        if fresh {
            let mut inner = self.stateLock.lock().await;
            let now = nowMillis();
            inner.refreshCooldowns.retain(|k, v| {
                !(k.ends_with("\ncodaGateway")
                    && v.status != 429
                    && now.saturating_sub(v.startedAt) >= 1_000)
            });
        }

        let capturedEpoch = self.authEpoch.load(Ordering::SeqCst);
        let (initialToken, initialSnapshot, initialUser) = match self
            .internalAccessToken(DesktopAudience::CodaGateway, tenant)
            .await
        {
            Ok(v) => v,
            Err(err) => {
                if (err.status() == 429 || err.status() >= 500)
                    && let Some(stale) = self.resolveStaleGatewayModels(capturedEpoch, tenant).await
                {
                    return Ok(stale);
                }
                return Err(err);
            }
        };

        let cacheKey = format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            self.gatewayOrigin,
            initialSnapshot.issuer,
            initialSnapshot.userId,
            initialSnapshot.tenant.asStr(),
            initialSnapshot.sid,
            capturedEpoch
        );

        if !fresh {
            let inner = self.stateLock.lock().await;
            if let Some(cached) = &inner.gatewayModelsCache
                && cached.key == cacheKey
                && cached.expiresAt > nowMillis()
            {
                return Ok(GatewayModelsResult {
                    snapshot: initialSnapshot,
                    user: initialUser,
                    modelIds: cached.modelIds.clone(),
                    modelMetadata: cached.modelMetadata.clone(),
                    stale: None,
                });
            }
        }

        let mut token = initialToken;
        let mut responseStatus = 0u16;
        let mut responseBytes = Vec::new();
        for attempt in 0..2 {
            if attempt > 0 {
                let (retryToken, retrySnap, _) = self
                    .internalAccessToken(DesktopAudience::CodaGateway, Some(initialSnapshot.tenant))
                    .await?;
                if retrySnap != initialSnapshot {
                    return Err(DesktopAccountError::unauthorized("登录状态已变更，请重试"));
                }
                token = retryToken;
            }
            let url = Url::parse(&format!("{}/v1/models", self.gatewayOrigin)).map_err(|_| {
                DesktopAccountError::unavailable("INVALID_GATEWAY_URL", serviceUnavailableMessage)
            })?;
            let dest = connectOrigin(&url).await?;
            let authHeader = Zeroizing::new(format!("Bearer {}", token.as_str()));
            let resp = match timeout(
                Duration::from_secs(20),
                dest.client
                    .get(url)
                    .header(AUTHORIZATION, authHeader.as_str())
                    .header(ACCEPT, "application/json")
                    .header(ORIGIN, &self.gatewayOrigin)
                    .send(),
            )
            .await
            {
                Ok(Ok(r)) => r,
                _ => {
                    if let Some(stale) = self.resolveStaleGatewayModels(capturedEpoch, tenant).await
                    {
                        return Ok(stale);
                    }
                    return Err(DesktopAccountError::unavailable(
                        "GATEWAY_MODELS_FAILED",
                        serviceUnavailableMessage,
                    ));
                }
            };
            responseStatus = resp.status().as_u16();
            responseBytes = match readResponseBytesLimited(resp, gatewayModelsMaxBytes).await {
                Ok(b) => b,
                Err(err) => {
                    if let Some(stale) = self.resolveStaleGatewayModels(capturedEpoch, tenant).await
                    {
                        return Ok(stale);
                    }
                    return Err(err);
                }
            };
            if responseStatus != 401 {
                break;
            }
            let errCode = extractGatewayErrorCode(&responseBytes);
            if matches!(errCode.as_deref(), Some("session_revoked")) {
                self.handleSessionRevoked(capturedEpoch).await;
                return Err(DesktopAccountError::withStatus(
                    401,
                    "session_revoked",
                    "登录会话已失效，请重新登录",
                ));
            }
            if matches!(errCode.as_deref(), Some("site_session_expired")) {
                return Err(DesktopAccountError::withStatus(
                    401,
                    "site_session_expired",
                    "合作站点登录状态已失效，请重新用该站点登录",
                ));
            }
            if matches!(errCode.as_deref(), Some("missing_api_key" | "invalid_api_key")) {
                let hash = sha256Hex(token.as_bytes());
                let _ = self
                    .invalidateAccessToken(DesktopAudience::CodaGateway, Some(&hash))
                    .await;
                if attempt == 0 {
                    continue;
                }
                return Err(DesktopAccountError::unauthorized("登录凭证已过期，请重试"));
            }
            return Err(DesktopAccountError::unauthorized("登录凭证校验失败，请重新登录"));
        }

        if !(200..300).contains(&responseStatus) {
            let errCode = extractGatewayErrorCode(&responseBytes);
            if responseStatus == 429 || responseStatus >= 500 {
                if let Some(stale) = self.resolveStaleGatewayModels(capturedEpoch, tenant).await {
                    return Ok(stale);
                }
                if responseStatus == 429 {
                    let message = mapGatewayErrorMessage(429, errCode.as_deref(), None, None)
                        .unwrap_or_else(|| "请求过于频繁，请稍后再试".to_owned());
                    return Err(DesktopAccountError::tooManyRequests(message));
                }
                if let Some(code) = match errCode.as_deref() {
                    Some("site_unavailable") => Some("site_unavailable"),
                    Some("upstream_error") => Some("upstream_error"),
                    Some("upstream_unavailable") => Some("upstream_unavailable"),
                    _ => None,
                } {
                    let message = mapGatewayErrorMessage(responseStatus, Some(code), None, None)
                        .unwrap_or_else(|| serviceUnavailableMessage.to_owned());
                    return Err(DesktopAccountError::unavailable(code, message));
                }
                return Err(DesktopAccountError::unavailable(
                    "GATEWAY_MODELS_UPSTREAM",
                    serviceUnavailableMessage,
                ));
            }
            let mapped = mapGatewayErrorMessage(responseStatus, errCode.as_deref(), None, None);
            let code: &'static str = match (responseStatus, errCode.as_deref()) {
                (_, Some("site_insufficient_quota")) => "site_insufficient_quota",
                (402, _) | (_, Some("insufficient_points")) => "insufficient_points",
                (403, Some("user_disabled")) => "user_disabled",
                (_, Some("upstream_invalid_request")) => "upstream_invalid_request",
                (_, Some("model_not_found")) => "model_not_found",
                (_, Some("endpoint_not_supported")) => "endpoint_not_supported",
                _ => "GATEWAY_MODELS_ERROR",
            };
            let message = mapped.unwrap_or_else(|| "获取模型列表失败".to_owned());
            return Err(DesktopAccountError::withStatus(
                responseStatus,
                code,
                message,
            ));
        }

        #[derive(Deserialize)]
        struct RawGatewayModelItem {
            id: String,
            #[serde(default)]
            coda: Option<RawCodaModelExtension>,
            #[serde(default)]
            label: Option<String>,
            #[serde(default)]
            modelSpec: Option<serde_json::Value>,
            #[serde(default)]
            metadata: Option<serde_json::Map<String, serde_json::Value>>,
        }
        #[derive(Deserialize)]
        struct RawGatewayModelsList {
            data: Vec<RawGatewayModelItem>,
        }
        let parsed: RawGatewayModelsList =
            serde_json::from_slice(&responseBytes).map_err(|_| {
                DesktopAccountError::unavailable(
                    "GATEWAY_MODELS_INVALID",
                    serviceUnavailableMessage,
                )
            })?;
        if parsed.data.len() > gatewayModelsMaxItems {
            return Err(DesktopAccountError::unavailable(
                "GATEWAY_MODELS_TOO_MANY",
                serviceUnavailableMessage,
            ));
        }

        self.assertAccountSnapshot(&initialSnapshot)
            .await
            .map_err(|_| DesktopAccountError::unauthorized("登录状态已变更，请重试"))?;

        let mut modelIds = Vec::with_capacity(parsed.data.len());
        let mut modelMetadata = HashMap::with_capacity(parsed.data.len());
        for item in parsed.data {
            if item.id.is_empty() || item.id.len() > 256 {
                continue;
            }
            modelIds.push(item.id.clone());
            let meta = if let Some(coda) = item.coda {
                projectCodaGatewayMetadata(&item.id, coda)
            } else {
                let mut meta = item.metadata.unwrap_or_default();
                let resolvedSpec = item
                    .modelSpec
                    .or_else(|| meta.get("modelSpec").cloned())
                    .unwrap_or_else(|| {
                        let label = item
                            .label
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&item.id);
                        serde_json::json!({
                            "id": item.id,
                            "label": label,
                            "type": "text",
                            "protocol": "openaiChatCompletions",
                            "streaming": true,
                            "toolCalls": true,
                        })
                    });
                meta.insert("modelSpec".to_owned(), resolvedSpec);
                meta
            };
            modelMetadata.insert(item.id, serde_json::Value::Object(meta));
        }

        let mut inner = self.stateLock.lock().await;
        inner.gatewayModelsCache = Some(CachedGatewayModels {
            key: cacheKey,
            expiresAt: nowMillis() + gatewayModelsTtlMs,
            snapshot: initialSnapshot.clone(),
            user: initialUser.clone(),
            modelIds: modelIds.clone(),
            modelMetadata: modelMetadata.clone(),
        });

        Ok(GatewayModelsResult {
            snapshot: initialSnapshot,
            user: initialUser,
            modelIds,
            modelMetadata,
            stale: None,
        })
    }

    async fn resolveStaleGatewayModels(
        &self,
        capturedEpoch: u64,
        requiredTenant: Option<Tenant>,
    ) -> Option<GatewayModelsResult> {
        if self.authEpoch.load(Ordering::SeqCst) != capturedEpoch
            || self.signingOutCount.load(Ordering::SeqCst) > 0
        {
            return None;
        }
        let inner = self.stateLock.lock().await;
        let cached = inner.gatewayModelsCache.as_ref()?;
        let account = inner.loaded.as_ref()?.account.as_ref()?;
        if let Some(reqTenant) = requiredTenant
            && account.tenant != reqTenant
        {
            return None;
        }
        let latestKey = format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            self.gatewayOrigin,
            self.issuer,
            account.userId,
            account.tenant.asStr(),
            account.sid,
            capturedEpoch
        );
        if cached.key != latestKey {
            return None;
        }
        Some(GatewayModelsResult {
            snapshot: cached.snapshot.clone(),
            user: cached.user.clone(),
            modelIds: cached.modelIds.clone(),
            modelMetadata: cached.modelMetadata.clone(),
            stale: Some(true),
        })
    }

    pub async fn gatewayVideoRequest(
        &self,
        requestId: &str,
        modelId: &str,
        tenant: Option<Tenant>,
    ) -> Result<Option<String>, DesktopAccountError> {
        if uuid::Uuid::parse_str(requestId).is_err() {
            return Err(DesktopAccountError::badRequest("无效的视频请求 ID"));
        }
        let (token, _, _) = self
            .internalAccessToken(DesktopAudience::CodaGateway, tenant)
            .await?;
        let url = Url::parse(&format!("{}/v1/requests/{}", self.gatewayOrigin, requestId))
            .map_err(|_| {
                DesktopAccountError::unavailable("INVALID_GATEWAY_URL", serviceUnavailableMessage)
            })?;
        let dest = connectOrigin(&url).await?;
        let authHeader = Zeroizing::new(format!("Bearer {}", token.as_str()));
        let response = timeout(
            Duration::from_secs(30),
            dest.client
                .get(url)
                .header(AUTHORIZATION, authHeader.as_str())
                .header(ACCEPT, "application/json")
                .header(ORIGIN, &self.gatewayOrigin)
                .send(),
        )
        .await
        .map_err(|_| {
            DesktopAccountError::unavailable("VIDEO_REQ_TIMEOUT", serviceUnavailableMessage)
        })?
        .map_err(|_| {
            DesktopAccountError::unavailable("VIDEO_REQ_FAILED", serviceUnavailableMessage)
        })?;

        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            let msg = if status >= 500 {
                serviceUnavailableMessage
            } else {
                "原视频请求暂时无法确认，请勿重复提交"
            };
            return Err(DesktopAccountError::withStatus(
                status,
                "VIDEO_REQ_ERROR",
                msg,
            ));
        }
        let bytes = readResponseBytesLimited(response, defaultBodyLimit).await?;
        #[derive(Deserialize)]
        struct VideoReqPayload {
            object: String,
            id: String,
            requestId: String,
            modelId: String,
            mediaType: String,
            state: String,
            #[serde(default)]
            taskBound: Option<bool>,
        }
        let parsed: VideoReqPayload = serde_json::from_slice(&bytes).map_err(|_| {
            DesktopAccountError::unavailable("VIDEO_REQ_INVALID", serviceUnavailableMessage)
        })?;
        if parsed.object != "request"
            || parsed.mediaType != "video"
            || parsed.requestId != requestId
            || parsed.modelId != modelId
            || uuid::Uuid::parse_str(&parsed.id).is_err()
        {
            return Err(DesktopAccountError::unavailable(
                "VIDEO_REQ_INVALID",
                serviceUnavailableMessage,
            ));
        }
        if parsed.state == "failed" || parsed.state == "cancelled" {
            return Err(DesktopAccountError::conflictTerminal("原视频任务未成功"));
        }
        if !matches!(parsed.state.as_str(), "running" | "succeeded" | "unknown") {
            return Err(DesktopAccountError::unavailable(
                "VIDEO_REQ_INVALID",
                serviceUnavailableMessage,
            ));
        }
        Ok(if parsed.taskBound == Some(true) {
            Some(parsed.id)
        } else {
            None
        })
    }

    pub async fn gatewayDownloadPolicy(
        &self,
        requestId: &str,
        tenant: Option<Tenant>,
    ) -> Result<GatewayDownloadPolicy, DesktopAccountError> {
        if uuid::Uuid::parse_str(requestId).is_err() {
            return Err(DesktopAccountError::badRequest("无效的请求 ID"));
        }
        let (token, snapshot, _) = self
            .internalAccessToken(DesktopAudience::CodaGateway, tenant)
            .await?;
        let url = Url::parse(&format!(
            "{}/v1/requests/{}/downloadPolicy",
            self.gatewayOrigin, requestId
        ))
        .map_err(|_| {
            DesktopAccountError::unavailable("INVALID_GATEWAY_URL", serviceUnavailableMessage)
        })?;
        let dest = connectOrigin(&url).await?;
        let authHeader = Zeroizing::new(format!("Bearer {}", token.as_str()));
        let response = timeout(
            Duration::from_secs(30),
            dest.client
                .get(url)
                .header(AUTHORIZATION, authHeader.as_str())
                .header(ACCEPT, "application/json")
                .header(ORIGIN, &self.gatewayOrigin)
                .send(),
        )
        .await
        .map_err(|_| {
            DesktopAccountError::unavailable("DOWNLOAD_POLICY_TIMEOUT", serviceUnavailableMessage)
        })?
        .map_err(|_| {
            DesktopAccountError::unavailable("DOWNLOAD_POLICY_FAILED", serviceUnavailableMessage)
        })?;

        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            let msg = if status >= 500 {
                serviceUnavailableMessage
            } else {
                "生成素材下载策略不可用，请查询原任务"
            };
            return Err(DesktopAccountError::withStatus(
                status,
                "DOWNLOAD_POLICY_ERROR",
                msg,
            ));
        }
        let bytes = readResponseBytesLimited(response, defaultBodyLimit).await?;
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawPolicy {
            requestId: String,
            taskId: String,
            userId: String,
            tenant: Tenant,
            sessionId: String,
            mediaType: String,
            origins: Vec<String>,
        }
        let parsed: RawPolicy = serde_json::from_slice(&bytes).map_err(|_| {
            DesktopAccountError::unavailable("DOWNLOAD_POLICY_INVALID", serviceUnavailableMessage)
        })?;
        if parsed.requestId != requestId
            || parsed.userId != snapshot.userId
            || parsed.tenant != snapshot.tenant
            || parsed.sessionId != snapshot.sid
            || uuid::Uuid::parse_str(&parsed.taskId).is_err()
            || !matches!(parsed.mediaType.as_str(), "video" | "audio" | "music")
            || parsed.origins.len() > 256
        {
            return Err(DesktopAccountError::unavailable(
                "DOWNLOAD_POLICY_INVALID",
                serviceUnavailableMessage,
            ));
        }
        let mut origins = Vec::with_capacity(parsed.origins.len());
        for rawOrigin in parsed.origins {
            let url = Url::parse(&rawOrigin).map_err(|_| {
                DesktopAccountError::unavailable(
                    "DOWNLOAD_POLICY_INVALID",
                    serviceUnavailableMessage,
                )
            })?;
            if url.scheme() != "https"
                || url.origin().ascii_serialization() != rawOrigin
                || !url.username().is_empty()
                || url.password().is_some()
                || url.path() != "/"
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err(DesktopAccountError::unavailable(
                    "DOWNLOAD_POLICY_INVALID",
                    serviceUnavailableMessage,
                ));
            }
            origins.push(url.origin().ascii_serialization());
        }
        Ok(GatewayDownloadPolicy {
            taskId: parsed.taskId,
            mediaType: parsed.mediaType,
            origins,
        })
    }

    pub async fn siteEntitlement(
        &self,
        tenant: Option<Tenant>,
    ) -> Result<SiteEntitlementResult, DesktopAccountError> {
        let models = self.listGatewayModels(tenant, false).await?;
        let sites = self.resolveSsoSites().await;
        let planName = sites
            .iter()
            .find(|site| site.id == models.snapshot.tenant)
            .map(|site| site.label.clone())
            .unwrap_or_else(|| match models.snapshot.tenant {
                Tenant::Coda => "Coda Bot 账号".to_owned(),
                Tenant::SiteA => "AITREEZ".to_owned(),
                Tenant::SiteB => "🍑Code".to_owned(),
            });
        // 展示用权益只计去重后的 MVP 可用文本模型，避免裸 ID 与 @主分组重复计数，也不计未开放的媒体/向量条目。
        let displayIds: Vec<String> = dedupAndSortGatewayModels(&models.modelIds, &models.modelMetadata)
            .into_iter()
            .filter(|id| {
                let meta = models.modelMetadata.get(id);
                let isText = meta
                    .and_then(|m| {
                        m.get("mediaType")
                            .and_then(serde_json::Value::as_str)
                            .or_else(|| {
                                m.get("modelSpec")
                                    .and_then(|s| s.get("type"))
                                    .and_then(serde_json::Value::as_str)
                            })
                    })
                    .unwrap_or("text")
                    == "text";
                isText && !isEmbeddingModelId(id)
            })
            .collect();
        let displayMetadata: HashMap<String, serde_json::Value> = displayIds
            .iter()
            .filter_map(|id| {
                models
                    .modelMetadata
                    .get(id)
                    .map(|val| (id.clone(), val.clone()))
            })
            .collect();
        let metadata = if displayMetadata.is_empty() {
            None
        } else {
            Some(displayMetadata)
        };
        let manageUrl = if models.snapshot.tenant == Tenant::Coda {
            self.ssoOrigin.clone()
        } else {
            String::new()
        };
        Ok(SiteEntitlementResult {
            snapshot: models.snapshot.clone(),
            user: models.user,
            entitlement: SiteEntitlement {
                status: "active".to_owned(),
                plan: SiteEntitlementPlan {
                    code: models.snapshot.tenant.asStr().to_owned(),
                    name: planName,
                },
                modelIds: displayIds,
                modelMetadata: metadata,
                quota: None,
                manageUrl,
                rechargeUrl: String::new(),
            },
        })
    }

    /// Resolve the relay origin from public SSO `GET /api/meta` (`relay.mode` / `relay.workerOrigin`),
    /// with 60s cache and fallback to last known origin on transient network failure.
    pub async fn relayOrigin(&self) -> Result<String, DesktopAccountError> {
        let cached = {
            let inner = self.stateLock.lock().await;
            inner
                .relayOriginCache
                .as_ref()
                .filter(|c| c.issuer == self.issuer)
                .map(|c| (c.origin.clone(), c.checkedAt))
        };
        if let Some((origin, checkedAt)) = &cached
            && nowMillis().saturating_sub(*checkedAt) < relayOriginTtlMs
        {
            return Ok(origin.clone());
        }

        let fetchRes: Result<String, DesktopAccountError> = async {
            let meta = self.fetchSsoMeta().await?;
            let relay = meta.relay.ok_or_else(|| {
                DesktopAccountError::unavailable("RELAY_ORIGIN_INVALID", serviceUnavailableMessage)
            })?;
            match relay.mode.as_str() {
                "worker" => {
                    let trimmed = relay.workerOrigin.trim();
                    if trimmed.is_empty() {
                        return Err(DesktopAccountError::unavailable(
                            "RELAY_ORIGIN_INVALID",
                            serviceUnavailableMessage,
                        ));
                    }
                    validateRootOrigin(trimmed)
                }
                "server" => validateRootOrigin(&self.workbenchOrigin),
                _ => Err(DesktopAccountError::unavailable(
                    "RELAY_ORIGIN_INVALID",
                    serviceUnavailableMessage,
                )),
            }
        }
        .await;

        match fetchRes {
            Ok(origin) => {
                let mut inner = self.stateLock.lock().await;
                inner.relayOriginCache = Some(CachedRelayOrigin {
                    issuer: self.issuer.clone(),
                    origin: origin.clone(),
                    checkedAt: nowMillis(),
                });
                Ok(origin)
            }
            Err(err) => {
                if let Some((origin, _)) = cached {
                    return Ok(origin);
                }
                Err(err)
            }
        }
    }

    async fn relayJson(
        &self,
        method: reqwest::Method,
        path: &str,
        expected: &DesktopAccountSnapshot,
        body: Option<serde_json::Value>,
    ) -> Result<serde_json::Value, DesktopAccountError> {
        let (token, snapshot, _) = self
            .internalAccessToken(DesktopAudience::CodaWorkbench, Some(expected.tenant))
            .await?;
        if !sameAccountSnapshot(expected, &snapshot) {
            return Err(DesktopAccountError::conflict("登录账号已变化，请重新操作"));
        }
        self.assertAccountSnapshot(expected).await?;
        let target = self.relayOrigin().await?;
        let url = Url::parse(&format!("{target}{path}")).map_err(|_| {
            DesktopAccountError::unavailable("INVALID_RELAY_URL", serviceUnavailableMessage)
        })?;
        let dest = connectOrigin(&url).await?;
        let authHeader = Zeroizing::new(format!("Bearer {}", token.as_str()));
        let isPost = method == reqwest::Method::POST;

        let mut req = dest
            .client
            .request(method, url)
            .header(AUTHORIZATION, authHeader.as_str())
            .header(ACCEPT, "application/json");
        if isPost {
            let payload = serde_json::to_vec(&body.unwrap_or_else(|| serde_json::json!({})))
                .map_err(|_| {
                    DesktopAccountError::unavailable("SERIALIZE_ERROR", serviceUnavailableMessage)
                })?;
            req = req
                .header(CONTENT_TYPE, "application/json")
                .header(ORIGIN, &target)
                .body(payload);
        }

        let resp = timeout(Duration::from_secs(20), req.send())
            .await
            .map_err(|_| {
                DesktopAccountError::unavailable("RELAY_TIMEOUT", serviceUnavailableMessage)
            })?
            .map_err(|_| {
                DesktopAccountError::unavailable("RELAY_FAILED", serviceUnavailableMessage)
            })?;
        let status = resp.status().as_u16();
        let bytes = readResponseBytesLimited(resp, defaultBodyLimit).await?;

        if status == 401 {
            let hash = sha256Hex(token.as_bytes());
            let _ = self
                .invalidateAccessToken(DesktopAudience::CodaWorkbench, Some(&hash))
                .await;
        }

        #[derive(Deserialize)]
        struct RelayEnvelope {
            #[serde(default)]
            code: Option<u16>,
            #[serde(default)]
            data: Option<serde_json::Value>,
            #[serde(default)]
            message: Option<String>,
        }
        let parsed = serde_json::from_slice::<RelayEnvelope>(&bytes).ok();
        if !(200..300).contains(&status) || parsed.as_ref().and_then(|p| p.code) != Some(200) {
            if status >= 500 || parsed.is_none() {
                return Err(if (200..300).contains(&status) {
                    DesktopAccountError::badGateway(serviceUnavailableMessage)
                } else {
                    DesktopAccountError::unavailable("RELAY_UPSTREAM", serviceUnavailableMessage)
                });
            }
            let msg = parsed
                .and_then(|p| p.message)
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| "接力服务请求未完成".to_owned());
            return Err(DesktopAccountError::withStatus(status, "RELAY_ERROR", msg));
        }
        Ok(parsed
            .and_then(|p| p.data)
            .unwrap_or(serde_json::Value::Null))
    }

    pub async fn publishRelayClientMetadata(
        &self,
        input: PublishRelayClientInput,
        force: bool,
    ) -> Result<(), DesktopAccountError> {
        let now = nowMillis();
        let transport = input.transport.as_deref().unwrap_or("none");
        let connectedId = input.connectedDeviceId.as_deref().unwrap_or("");
        let throttleKey = format!(
            "{}:{}:{}:{}",
            input.clientId, input.name, connectedId, transport
        );
        {
            let mut inner = self.stateLock.lock().await;
            if !force
                && let Some(prev) = &inner.clientPublishThrottle
                && prev.key == throttleKey
                && now.saturating_sub(prev.lastPublishedAt) < clientPublishThrottleMs
            {
                return Ok(());
            }
            inner.clientPublishThrottle = Some(ClientPublishThrottle {
                key: throttleKey,
                lastPublishedAt: now,
            });
        }

        let current = self.currentAccount().await?;
        let Some(snapshot) = current.snapshot else {
            return Err(DesktopAccountError::unauthorized("尚未登录账号"));
        };
        let name: String = input.name.chars().take(120).collect();
        let platform: String = input
            .platform
            .as_deref()
            .unwrap_or("mobile")
            .chars()
            .take(40)
            .collect();
        let appVersion: String = input
            .appVersion
            .as_deref()
            .unwrap_or("")
            .chars()
            .take(64)
            .collect();
        let connectedDeviceName: String = input
            .connectedDeviceName
            .as_deref()
            .unwrap_or("")
            .chars()
            .take(120)
            .collect();

        let body = serde_json::json!({
            "clientId": input.clientId.to_lowercase(),
            "name": if name.is_empty() { "Coda Bot" } else { &name },
            "platform": platform,
            "appVersion": appVersion,
            "connectedDeviceId": connectedId.to_lowercase(),
            "connectedDeviceName": connectedDeviceName,
            "transport": transport,
        });

        if let Err(err) = self
            .relayJson(
                reqwest::Method::POST,
                "/__relay/client",
                &snapshot,
                Some(body),
            )
            .await
        {
            let mut inner = self.stateLock.lock().await;
            inner.clientPublishThrottle = None;
            return Err(err);
        }
        Ok(())
    }

    pub async fn listRelayDevices(
        &self,
        excludeDeviceId: Option<&str>,
        expected: Option<&DesktopAccountSnapshot>,
    ) -> Result<RelayDevicesResult, DesktopAccountError> {
        let normalizedExclude = excludeDeviceId.map(|s| s.to_lowercase());
        let current = self.currentAccount().await?;
        if !current.signedIn {
            return Ok(RelayDevicesResult {
                account: None,
                signedIn: false,
                tenant: None,
                user: None,
                selfDevice: None,
                devices: Vec::new(),
                clients: Vec::new(),
            });
        }
        let snapshot = current
            .snapshot
            .ok_or_else(|| DesktopAccountError::unauthorized("尚未登录账号"))?;
        if let Some(exp) = expected
            && !sameAccountSnapshot(exp, &snapshot)
        {
            return Err(DesktopAccountError::conflict("登录账号已变化，请重新操作"));
        }

        let data = self
            .relayJson(reqwest::Method::GET, "/__relay/devices", &snapshot, None)
            .await?;
        self.assertAccountSnapshot(&snapshot).await?;

        #[derive(Deserialize)]
        struct RawRelayDevicesPayload {
            devices: Vec<RawRelayDevice>,
            clients: Vec<RawRelayClient>,
        }
        let parsed: RawRelayDevicesPayload = serde_json::from_value(data).map_err(|_| {
            DesktopAccountError::unavailable("RELAY_DEVICES_INVALID", serviceUnavailableMessage)
        })?;

        let mut normalized: Vec<RelayDeviceItem> = parsed
            .devices
            .into_iter()
            .filter_map(normalizeRawRelayDevice)
            .collect();
        normalized.sort_by(|a, b| {
            b.primary
                .cmp(&a.primary)
                .then_with(|| b.online.cmp(&a.online))
                .then_with(|| b.lastSeenAt.cmp(&a.lastSeenAt))
        });

        let mut clients: Vec<RelayClientItem> = parsed
            .clients
            .into_iter()
            .filter(|c| {
                normalizedExclude
                    .as_deref()
                    .is_none_or(|ex| c.clientId.to_lowercase() != ex)
            })
            .map(|c| {
                let cid = c.clientId.to_lowercase();
                RelayClientItem {
                    id: cid.clone(),
                    clientId: cid,
                    name: c.name,
                    platform: c
                        .platform
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("mobile")
                        .to_owned(),
                    appVersion: c.appVersion.unwrap_or_default(),
                    connectedDeviceId: c.connectedDeviceId.unwrap_or_default().to_lowercase(),
                    connectedDeviceName: c.connectedDeviceName.filter(|s| !s.is_empty()),
                    transport: c.transport.unwrap_or_else(|| "none".to_owned()),
                    online: c.online,
                    lastSeenAt: c.updatedAt,
                }
            })
            .collect();
        clients.sort_by(|a, b| {
            b.online
                .cmp(&a.online)
                .then_with(|| b.lastSeenAt.cmp(&a.lastSeenAt))
        });

        let selfDevice = normalizedExclude
            .as_deref()
            .and_then(|ex| normalized.iter().find(|d| d.deviceId == ex).cloned());
        let devices = match normalizedExclude.as_deref() {
            Some(ex) => normalized
                .into_iter()
                .filter(|d| d.deviceId != ex)
                .collect(),
            None => normalized,
        };

        Ok(RelayDevicesResult {
            account: Some(snapshot),
            signedIn: true,
            tenant: current.tenant,
            user: current.user,
            selfDevice,
            devices,
            clients,
        })
    }

    pub async fn enableRelayDevice(
        &self,
        deviceId: &str,
        expected: Option<&DesktopAccountSnapshot>,
    ) -> Result<RelayDeviceItem, DesktopAccountError> {
        if uuid::Uuid::parse_str(deviceId).is_err() {
            return Err(DesktopAccountError::badRequest("无效的设备 ID"));
        }
        let current = self.currentAccount().await?;
        let snapshot = match expected {
            Some(exp) => {
                if !current.signedIn {
                    return Err(DesktopAccountError::unauthorized("请先登录账号"));
                }
                if current.user.as_ref().map(|u| u.id.as_str()) != Some(exp.userId.as_str())
                    || current.tenant != Some(exp.tenant)
                {
                    return Err(DesktopAccountError::conflict("登录账号已变化，请重新操作"));
                }
                exp.clone()
            }
            None => current
                .snapshot
                .ok_or_else(|| DesktopAccountError::unauthorized("请先登录账号"))?,
        };
        let data = self
            .relayJson(
                reqwest::Method::POST,
                "/__relay/toggle",
                &snapshot,
                Some(serde_json::json!({ "deviceId": deviceId, "enabled": true })),
            )
            .await?;
        self.assertAccountSnapshot(&snapshot).await?;
        let raw: RawRelayDevice = serde_json::from_value(data).map_err(|_| {
            DesktopAccountError::unavailable("RELAY_TOGGLE_INVALID", serviceUnavailableMessage)
        })?;
        normalizeRawRelayDevice(raw).ok_or_else(|| {
            DesktopAccountError::unavailable("RELAY_TOGGLE_INVALID", serviceUnavailableMessage)
        })
    }

    /// 经账号服务查询天气。请求体可能含用户位置，不写日志；令牌不出本模块。
    pub async fn cloudWeather(
        &self,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, DesktopAccountError> {
        let down = || DesktopAccountError::unavailable("WEATHER_FAILED", serviceUnavailableMessage);
        let (token, _snapshot, _user) = self
            .internalAccessToken(DesktopAudience::CodaGateway, None)
            .await?;
        let url = Url::parse(&format!("{}/api/weather", self.ssoOrigin)).map_err(|_| down())?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let dest = tokio::time::timeout_at(deadline, connectOrigin(&url))
            .await
            .map_err(|_| down())??;
        let authHeader = Zeroizing::new(format!("Bearer {}", token.as_str()));
        let resp = tokio::time::timeout_at(
            deadline,
            dest.client
                .post(url)
                .header(AUTHORIZATION, authHeader.as_str())
                .header(ACCEPT, "application/json")
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_string())
                .send(),
        )
        .await
        .map_err(|_| down())?
        .map_err(|_| down())?;
        let status = resp.status().as_u16();
        let bytes = tokio::time::timeout_at(deadline, readResponseBytesLimited(resp, defaultBodyLimit))
            .await
            .map_err(|_| down())??;
        match status {
            200 => serde_json::from_slice(&bytes).map_err(|_| down()),
            401 => {
                let hash = sha256Hex(token.as_bytes());
                let _ = self
                    .invalidateAccessToken(DesktopAudience::CodaGateway, Some(&hash))
                    .await;
                Err(DesktopAccountError::unauthorized("登录已失效，请重新登录"))
            }
            400 => Err(DesktopAccountError::withStatus(400, "WEATHER_INVALID", "地点无效")),
            // 旧版服务端没有这个接口，同样回 404，由调用方换来源。
            404 => Err(DesktopAccountError::withStatus(404, "PLACE_NOT_FOUND", "没有找到这个地点")),
            429 => Err(DesktopAccountError::tooManyRequests("查询过于频繁，请稍后再试")),
            _ => Err(down()),
        }
    }

    /// 经账号工作台受信代发受限音乐云端 JSON 动作；令牌不出本模块，路径由动作枚举固定。
    pub async fn workbenchCloudJson(
        &self,
        tenant: Tenant,
        action: WorkbenchCloudAction,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, DesktopAccountError> {
        let payload = serde_json::to_vec(&body).map_err(|_| {
            DesktopAccountError::unavailable("SERIALIZE_ERROR", serviceUnavailableMessage)
        })?;
        self.workbenchCloudRequest(
            tenant,
            reqwest::Method::POST,
            action.path(),
            &[],
            "application/json",
            payload,
            Duration::from_secs(30),
        )
        .await
    }

    /// 经账号工作台受信代发 `PUT /api/cloud/assets/upload`；令牌不出本模块。
    /// ACT: `coda-core` 的 reqwest 0.12 未开 `stream`，与 `handleWorkbenchProxy` 一样按 200 MiB 上限内存缓冲，
    /// 后续统一 reqwest 特性后可改为流式上传。
    pub async fn workbenchCloudUpload(
        &self,
        tenant: Tenant,
        query: &[(&str, &str)],
        bytes: Vec<u8>,
    ) -> Result<serde_json::Value, DesktopAccountError> {
        const maxUploadBytes: usize = 200 * 1024 * 1024;
        if bytes.is_empty() || bytes.len() > maxUploadBytes {
            return Err(DesktopAccountError::withStatus(
                413,
                "PAYLOAD_TOO_LARGE",
                "文件大小超出上传限制",
            ));
        }
        self.workbenchCloudRequest(
            tenant,
            reqwest::Method::PUT,
            "/api/cloud/assets/upload",
            query,
            "application/octet-stream",
            bytes,
            Duration::from_secs(600),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn workbenchCloudRequest(
        &self,
        tenant: Tenant,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, &str)],
        contentType: &str,
        payload: Vec<u8>,
        requestTimeout: Duration,
    ) -> Result<serde_json::Value, DesktopAccountError> {
        let (token, _snapshot, user) = self
            .internalAccessToken(DesktopAudience::CodaWorkbench, Some(tenant))
            .await?;
        let origin = self.workbenchOrigin();
        let mut url = Url::parse(&format!("{origin}{path}")).map_err(|_| {
            DesktopAccountError::unavailable("INVALID_WORKBENCH_URL", serviceUnavailableMessage)
        })?;
        if url.origin().ascii_serialization() != origin {
            return Err(DesktopAccountError::unavailable(
                "INVALID_WORKBENCH_URL",
                serviceUnavailableMessage,
            ));
        }
        if !query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (k, v) in query {
                pairs.append_pair(k, v);
            }
        }
        let deadline = tokio::time::Instant::now() + requestTimeout;
        let dest = tokio::time::timeout_at(deadline, connectOrigin(&url))
            .await
            .map_err(|_| {
                DesktopAccountError::unavailable("CLOUD_TIMEOUT", serviceUnavailableMessage)
            })??;
        let authHeader = Zeroizing::new(format!("Bearer {}", token.as_str()));
        let len = payload.len();
        let mut req = dest
            .client
            .request(method, url)
            .header(AUTHORIZATION, authHeader.as_str())
            .header(ORIGIN, origin)
            .header("x-coda-user", user.id.as_str())
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, contentType);
        if contentType == "application/octet-stream" {
            req = req.header(reqwest::header::CONTENT_LENGTH, len.to_string());
        }
        let resp = tokio::time::timeout_at(deadline, req.body(payload).send())
            .await
            .map_err(|_| {
                DesktopAccountError::unavailable("CLOUD_TIMEOUT", serviceUnavailableMessage)
            })?
            .map_err(|_| {
                DesktopAccountError::unavailable("CLOUD_FAILED", serviceUnavailableMessage)
            })?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            return Err(DesktopAccountError::withStatus(
                503,
                "upstream_redirect_rejected",
                serviceUnavailableMessage,
            ));
        }
        let bytes = tokio::time::timeout_at(deadline, readResponseBytesLimited(resp, defaultBodyLimit))
            .await
            .map_err(|_| {
                DesktopAccountError::unavailable("CLOUD_TIMEOUT", serviceUnavailableMessage)
            })?
            .map_err(|err| {
                if err.code() == "RESPONSE_TOO_LARGE" {
                    DesktopAccountError::withStatus(
                        503,
                        "upstream_response_too_large",
                        serviceUnavailableMessage,
                    )
                } else {
                    err
                }
            })?;

        if status == 401 {
            let hash = sha256Hex(token.as_bytes());
            let _ = self
                .invalidateAccessToken(DesktopAudience::CodaWorkbench, Some(&hash))
                .await;
        }

        #[derive(Deserialize)]
        struct CloudEnvelope {
            #[serde(default)]
            code: Option<u16>,
            #[serde(default)]
            data: Option<serde_json::Value>,
            #[serde(default)]
            message: Option<String>,
        }
        let parsed = serde_json::from_slice::<CloudEnvelope>(&bytes).ok();
        if !(200..300).contains(&status) || parsed.as_ref().and_then(|p| p.code) != Some(200) {
            if status >= 500 {
                return Err(DesktopAccountError::withStatus(
                    status,
                    "CLOUD_UPSTREAM",
                    serviceUnavailableMessage,
                ));
            }
            if (200..300).contains(&status) {
                return Err(DesktopAccountError::badGateway(serviceUnavailableMessage));
            }
            let msg = parsed
                .and_then(|p| p.message)
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| "云端请求未完成".to_owned());
            return Err(DesktopAccountError::withStatus(status, "CLOUD_ERROR", msg));
        }
        Ok(parsed
            .and_then(|p| p.data)
            .unwrap_or(serde_json::Value::Null))
    }

    /// 经账号模型网关受信代发受限媒体接口请求（`/v1/images/*`、`/v1/videos*`、`/v1/audio/*`、`/v1/music/*` 等）。
    /// 逐请求核对 `expected` 账号快照，令牌不出本模块，禁重定向且绑定已校验公网 IP。
    #[allow(clippy::too_many_arguments)]
    pub async fn gatewayMediaRequest(
        &self,
        expected: &DesktopAccountSnapshot,
        method: &str,
        pathAndQuery: &str,
        contentType: Option<&str>,
        payload: Option<Vec<u8>>,
        idempotencyKey: Option<&str>,
        queryOnly: bool,
        maxBodyBytes: usize,
    ) -> Result<GatewayMediaResponse, DesktopAccountError> {
        let httpMethod = match method {
            "GET" => reqwest::Method::GET,
            "POST" => reqwest::Method::POST,
            "DELETE" => reqwest::Method::DELETE,
            _ => return Err(DesktopAccountError::badRequest("不支持的媒体请求方法")),
        };
        if !allowedGatewayMediaPath(pathAndQuery) {
            return Err(DesktopAccountError::badRequest("网关媒体路径不受支持"));
        }
        let limit = maxBodyBytes.clamp(64 * 1024, 100 * 1024 * 1024);
        let origin = self.gatewayOrigin();
        let url = Url::parse(&format!("{origin}{pathAndQuery}")).map_err(|_| {
            DesktopAccountError::unavailable("INVALID_GATEWAY_URL", serviceUnavailableMessage)
        })?;
        if url.origin().ascii_serialization() != origin {
            return Err(DesktopAccountError::unavailable(
                "INVALID_GATEWAY_URL",
                serviceUnavailableMessage,
            ));
        }

        self.assertAccountSnapshot(expected).await?;
        let requestTimeout = if queryOnly {
            Duration::from_secs(30)
        } else {
            Duration::from_secs(120)
        };
        let deadline = tokio::time::Instant::now() + requestTimeout;
        let accept = if payload.is_none() && pathAndQuery.starts_with("/v1/videos/") {
            "application/json"
        } else {
            "*/*"
        };

        for attempt in 0..2 {
            let (token, snapshot, _) = self
                .internalAccessToken(DesktopAudience::CodaGateway, Some(expected.tenant))
                .await?;
            if !sameAccountSnapshot(&snapshot, expected) {
                return Err(DesktopAccountError::conflict(
                    "提交任务的账号已切换，请切回原账号后查询",
                ));
            }
            let dest = tokio::time::timeout_at(deadline, connectOrigin(&url))
                .await
                .map_err(|_| {
                    DesktopAccountError::unavailable("GATEWAY_TIMEOUT", serviceUnavailableMessage)
                })??;
            let authHeader = Zeroizing::new(format!("Bearer {}", token.as_str()));
            let mut req = dest
                .client
                .request(httpMethod.clone(), url.clone())
                .header(AUTHORIZATION, authHeader.as_str())
                .header(ORIGIN, origin)
                .header(ACCEPT, accept);
            if let Some(key) = idempotencyKey.filter(|s| !s.is_empty()) {
                req = req.header("idempotency-key", key);
            }
            if let Some(ref bytes) = payload {
                if let Some(ct) = contentType {
                    req = req.header(CONTENT_TYPE, ct);
                }
                req = req.body(bytes.clone());
            }
            let resp = tokio::time::timeout_at(deadline, req.send())
                .await
                .map_err(|_| {
                    DesktopAccountError::unavailable("GATEWAY_TIMEOUT", serviceUnavailableMessage)
                })?
                .map_err(|_| {
                    DesktopAccountError::unavailable("GATEWAY_FAILED", serviceUnavailableMessage)
                })?;

            let status = resp.status().as_u16();
            if (300..400).contains(&status) {
                return Err(DesktopAccountError::withStatus(
                    503,
                    "upstream_redirect_rejected",
                    serviceUnavailableMessage,
                ));
            }
            let respContentType = resp
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            let xCodaRequestId = resp
                .headers()
                .get("x-coda-request-id")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let xPartnerNoCharge = ["x-coda-no-charge", "x-partner-no-charge"]
                .iter()
                .any(|name| {
                    resp.headers()
                        .get(*name)
                        .and_then(|v| v.to_str().ok())
                        .is_some_and(|v| v.trim() == "1" || v.eq_ignore_ascii_case("true"))
                });
            let readLimit = if (200..300).contains(&status) {
                limit
            } else {
                64 * 1024
            };
            let body = tokio::time::timeout_at(deadline, readResponseBytesLimited(resp, readLimit))
                .await
                .map_err(|_| {
                    DesktopAccountError::unavailable("GATEWAY_TIMEOUT", serviceUnavailableMessage)
                })?
                .map_err(|err| {
                    if err.code() == "RESPONSE_TOO_LARGE" {
                        DesktopAccountError::withStatus(
                            503,
                            "upstream_response_too_large",
                            serviceUnavailableMessage,
                        )
                    } else {
                        err
                    }
                })?;
            if status == 401 {
                let errCode = extractGatewayErrorCode(&body);
                if matches!(errCode.as_deref(), Some("session_revoked")) {
                    self.handleSessionRevoked(expected.epoch).await;
                } else if matches!(errCode.as_deref(), Some("missing_api_key" | "invalid_api_key")) {
                    let hash = sha256Hex(token.as_bytes());
                    let _ = self
                        .invalidateAccessToken(DesktopAudience::CodaGateway, Some(&hash))
                        .await;
                    if attempt == 0 && (queryOnly || idempotencyKey.is_some() || xPartnerNoCharge) {
                        continue;
                    }
                }
            }
            if status == 404
                && matches!(
                    extractGatewayErrorCode(&body).as_deref(),
                    Some("model_not_found")
                )
            {
                self.invalidateGatewayModelsCache().await;
            }
            return Ok(GatewayMediaResponse {
                status,
                contentType: respContentType,
                xCodaRequestId,
                xPartnerNoCharge,
                body,
            });
        }
        Err(DesktopAccountError::unavailable(
            "GATEWAY_UNAVAILABLE",
            serviceUnavailableMessage,
        ))
    }
}

fn allowedGatewayMediaPath(pathAndQuery: &str) -> bool {
    if !pathAndQuery.starts_with('/')
        || pathAndQuery.len() > 4096
        || pathAndQuery
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7f || b == b'\\' || b == b'#')
    {
        return false;
    }
    let pathOnly = pathAndQuery.split('?').next().unwrap_or(pathAndQuery);
    if pathOnly.split('/').any(|seg| seg == ".." || seg == ".") {
        return false;
    }
    pathOnly == "/v1/search" || [
        "/v1/images/",
        "/v1/videos",
        "/v1/video/",
        "/v1/audio/",
        "/v1/music/",
        "/v1/tts/",
        "/v1/files/",
        "/v1/tasks/",
        "/v1/requests/",
    ]
    .iter()
    .any(|prefix| pathOnly.starts_with(prefix))
}

/// 网关媒体请求的原始 HTTP 响应；不含任何认证凭据。
#[derive(Debug, Clone)]
pub struct GatewayMediaResponse {
    pub status: u16,
    pub contentType: String,
    pub xCodaRequestId: Option<String>,
    pub xPartnerNoCharge: bool,
    pub body: Vec<u8>,
}

/// 受限的账号工作台云端音乐动作清单；路径固定，调用方不能传入任意 URL。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkbenchCloudAction {
    MusicConnectionStart,
    MusicConnectionDisconnect,
    MusicUploadCreate,
    MusicUploadContent,
    MusicUploadStatus,
    MusicUploadRemove,
    MusicBilibiliResolve,
    MusicBilibiliExtract,
}

impl WorkbenchCloudAction {
    fn path(self) -> &'static str {
        match self {
            Self::MusicConnectionStart => "/api/cloud/music/connection/start",
            Self::MusicConnectionDisconnect => "/api/cloud/music/connection/disconnect",
            Self::MusicUploadCreate => "/api/cloud/music/uploads/create",
            Self::MusicUploadContent => "/api/cloud/music/uploads/content",
            Self::MusicUploadStatus => "/api/cloud/music/uploads/status",
            Self::MusicUploadRemove => "/api/cloud/music/uploads/remove",
            Self::MusicBilibiliResolve => "/api/cloud/music/bilibili/resolve",
            Self::MusicBilibiliExtract => "/api/cloud/music/bilibili/extract",
        }
    }
}

#[derive(Deserialize)]
struct RawRelayDevice {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    deviceId: Option<String>,
    name: String,
    #[serde(default)]
    platform: Option<String>,
    #[serde(default)]
    appVersion: Option<String>,
    enabled: bool,
    online: bool,
    #[serde(default)]
    primary: Option<bool>,
    #[serde(default)]
    primaryDirectory: Option<String>,
    #[serde(default)]
    lanAddresses: Option<Vec<String>>,
    #[serde(default)]
    lanCertificate: Option<String>,
    #[serde(default)]
    connectedAt: Option<u64>,
    lastSeenAt: u64,
}

#[derive(Deserialize)]
struct RawRelayClient {
    clientId: String,
    name: String,
    #[serde(default)]
    platform: Option<String>,
    #[serde(default)]
    appVersion: Option<String>,
    #[serde(default)]
    connectedDeviceId: Option<String>,
    #[serde(default)]
    connectedDeviceName: Option<String>,
    #[serde(default)]
    transport: Option<String>,
    online: bool,
    updatedAt: u64,
}

fn normalizeRawRelayDevice(raw: RawRelayDevice) -> Option<RelayDeviceItem> {
    let deviceId = raw.deviceId.or(raw.id)?.to_lowercase();
    if uuid::Uuid::parse_str(&deviceId).is_err() {
        return None;
    }
    let lanCertificate = raw.lanCertificate.map(|s| s.trim().to_owned()).filter(|s| {
        !s.is_empty()
            && s.len() <= 8192
            && s.starts_with("-----BEGIN CERTIFICATE-----")
            && s.ends_with("-----END CERTIFICATE-----")
    });
    let lanAddresses = if lanCertificate.is_some() {
        raw.lanAddresses
            .unwrap_or_default()
            .into_iter()
            .filter(|addr| {
                Url::parse(addr).is_ok_and(|u| {
                    u.scheme() == "https"
                        && u.username().is_empty()
                        && u.password().is_none()
                        && u.path() == "/"
                        && u.query().is_none()
                        && u.fragment().is_none()
                })
            })
            .take(16)
            .collect()
    } else {
        Vec::new()
    };
    Some(RelayDeviceItem {
        deviceId,
        name: raw.name,
        platform: raw
            .platform
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Coda Bot")
            .to_owned(),
        appVersion: raw.appVersion.unwrap_or_default(),
        enabled: raw.enabled,
        online: raw.online,
        primary: raw.primary == Some(true),
        primaryDirectory: raw.primaryDirectory.unwrap_or_default(),
        lanAddresses,
        lanCertificate,
        connectedAt: raw.connectedAt.unwrap_or(raw.lastSeenAt),
        lastSeenAt: raw.lastSeenAt,
    })
}

#[derive(Deserialize)]
struct RawSsoMetaSite {
    tenant: Tenant,
    #[serde(default)]
    label: String,
}

#[derive(Deserialize)]
struct RawSsoMetaRelay {
    mode: String,
    #[serde(default)]
    workerOrigin: String,
}

#[derive(Deserialize)]
struct RawSsoMeta {
    #[serde(default)]
    issuer: Option<String>,
    #[serde(default)]
    sites: Vec<RawSsoMetaSite>,
    #[serde(default)]
    relay: Option<RawSsoMetaRelay>,
}

#[derive(Deserialize)]
struct RawCodaModelExtension {
    #[serde(default)]
    upstreamModelId: Option<String>,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    groupLabel: Option<String>,
    #[serde(default)]
    isPrimary: Option<bool>,
    #[serde(default)]
    mediaType: Option<String>,
    #[serde(default)]
    supportedEndpoints: Vec<String>,
    #[serde(default)]
    endpointConstrained: Option<bool>,
    #[serde(default)]
    preferredEndpoint: Option<String>,
    #[serde(default)]
    groupRatio: Option<f64>,
    #[serde(default)]
    pricing: Option<serde_json::Value>,
    #[serde(default)]
    vendor: Option<String>,
    #[serde(default)]
    subscriptionOnly: Option<bool>,
    #[serde(default)]
    spec: Option<serde_json::Value>,
}

fn extractGatewayErrorCode(bytes: &[u8]) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let errObj = parsed.get("error").and_then(serde_json::Value::as_object);
    if let Some(code) = errObj
        .and_then(|o| o.get("code"))
        .or_else(|| parsed.get("code"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(code.to_owned());
    }
    errObj
        .and_then(|o| o.get("details"))
        .and_then(serde_json::Value::as_array)
        .and_then(|details| {
            details.iter().find_map(|item| {
                item.get("reason")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
        })
}

fn mapEndpointToWireProtocol(endpoint: &str) -> Option<&'static str> {
    match endpoint.trim().to_ascii_lowercase().as_str() {
        "openai" | "openai-completions" => Some("openai-completions"),
        "openai-response" | "openai-responses" => Some("openai-responses"),
        "anthropic" | "anthropic-messages" => Some("anthropic-messages"),
        "gemini" | "google-generative-ai" => Some("google-generative-ai"),
        _ => None,
    }
}

fn projectCodaPricing(
    rawPricing: Option<&serde_json::Value>,
    groupRatio: Option<f64>,
) -> Option<serde_json::Value> {
    let ratio = groupRatio
        .or_else(|| {
            rawPricing
                .and_then(serde_json::Value::as_object)
                .and_then(|o| o.get("ratio"))
                .and_then(serde_json::Value::as_f64)
        })
        .filter(|v| v.is_finite() && *v > 0.0);
    let obj = rawPricing.and_then(serde_json::Value::as_object)?;
    if let Some(perCall) = obj
        .get("perCall")
        .and_then(serde_json::Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
    {
        let mut out = serde_json::Map::new();
        out.insert("callPrice".to_owned(), serde_json::json!(perCall));
        out.insert("quotaType".to_owned(), serde_json::json!(1));
        if let Some(r) = ratio {
            out.insert("groupRatio".to_owned(), serde_json::json!(r));
        }
        return Some(serde_json::Value::Object(out));
    }
    if let (Some(input), Some(output)) = (
        obj.get("input")
            .and_then(serde_json::Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0),
        obj.get("output")
            .and_then(serde_json::Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0),
    ) {
        let mut tokenPrices = serde_json::Map::new();
        tokenPrices.insert("input".to_owned(), serde_json::json!(input));
        tokenPrices.insert("output".to_owned(), serde_json::json!(output));
        if let Some(cacheRead) = obj
            .get("cacheRead")
            .and_then(serde_json::Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0)
        {
            tokenPrices.insert("cacheRead".to_owned(), serde_json::json!(cacheRead));
        }
        if let Some(cacheWrite) = obj
            .get("cacheWrite")
            .and_then(serde_json::Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0)
        {
            tokenPrices.insert("cacheWrite".to_owned(), serde_json::json!(cacheWrite));
        }
        let mut out = serde_json::Map::new();
        out.insert(
            "tokenPrices".to_owned(),
            serde_json::Value::Object(tokenPrices),
        );
        out.insert("quotaType".to_owned(), serde_json::json!(0));
        if let Some(r) = ratio {
            out.insert("groupRatio".to_owned(), serde_json::json!(r));
        }
        return Some(serde_json::Value::Object(out));
    }
    if let Some(unsupported) = obj
        .get("unsupported")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut out = serde_json::Map::new();
        out.insert(
            "unsupportedReason".to_owned(),
            serde_json::Value::String(unsupported.to_owned()),
        );
        out.insert("quotaType".to_owned(), serde_json::json!(0));
        if let Some(r) = ratio {
            out.insert("groupRatio".to_owned(), serde_json::json!(r));
        }
        return Some(serde_json::Value::Object(out));
    }
    None
}

fn synthesizeCodaModelSpec(
    entryId: &str,
    upstreamModelId: Option<&str>,
    mediaType: &str,
    rawSpec: Option<&serde_json::Value>,
) -> serde_json::Value {
    let specObj = rawSpec.and_then(serde_json::Value::as_object);
    let fallbackLabel = upstreamModelId
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            entryId
                .rsplit_once('@')
                .map(|(head, _)| head.trim())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(entryId);
    let label = specObj
        .and_then(|o| o.get("label"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallbackLabel);
    let mut spec = serde_json::Map::new();
    spec.insert("id".to_owned(), serde_json::Value::String(entryId.to_owned()));
    spec.insert("label".to_owned(), serde_json::Value::String(label.to_owned()));
    spec.insert(
        "type".to_owned(),
        serde_json::Value::String(mediaType.to_owned()),
    );
    match mediaType {
        "text" => {
            spec.insert(
                "protocol".to_owned(),
                serde_json::Value::String("openaiChatCompletions".to_owned()),
            );
            spec.insert(
                "streaming".to_owned(),
                serde_json::Value::Bool(
                    specObj
                        .and_then(|o| o.get("streaming"))
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(true),
                ),
            );
            spec.insert(
                "toolCalls".to_owned(),
                serde_json::Value::Bool(
                    specObj
                        .and_then(|o| o.get("toolCalls"))
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(true),
                ),
            );
            for key in ["contextWindow", "maxOutputTokens", "reasoningLevels"] {
                if let Some(val) = specObj.and_then(|o| o.get(key))
                    && !val.is_null()
                {
                    spec.insert(key.to_owned(), val.clone());
                }
            }
        }
        "image" => {
            spec.insert(
                "protocol".to_owned(),
                serde_json::Value::String("openaiImages".to_owned()),
            );
            for key in [
                "vendor",
                "endpointStyle",
                "modes",
                "imageSizes",
                "imageRatios",
                "qualities",
                "outputFormats",
                "maxReferences",
                "supportsMask",
            ] {
                if let Some(val) = specObj.and_then(|o| o.get(key))
                    && !val.is_null()
                {
                    spec.insert(key.to_owned(), val.clone());
                }
            }
        }
        "video" => {
            spec.insert(
                "protocol".to_owned(),
                serde_json::Value::String("newApiVideoAsync".to_owned()),
            );
            for key in [
                "vendor",
                "endpointStyle",
                "modes",
                "durationResolutionMap",
                "audio",
            ] {
                if let Some(val) = specObj.and_then(|o| o.get(key))
                    && !val.is_null()
                {
                    spec.insert(key.to_owned(), val.clone());
                }
            }
        }
        "audio" => {
            let protocol = specObj
                .and_then(|o| o.get("protocol"))
                .and_then(serde_json::Value::as_str)
                .filter(|p| matches!(*p, "openaiSpeech" | "newApiMusicAsync"))
                .unwrap_or("openaiSpeech");
            spec.insert(
                "protocol".to_owned(),
                serde_json::Value::String(protocol.to_owned()),
            );
            for key in [
                "vendor",
                "endpointStyle",
                "voices",
                "formats",
                "sampleRates",
                "maxReferences",
                "music",
            ] {
                if let Some(val) = specObj.and_then(|o| o.get(key))
                    && !val.is_null()
                {
                    spec.insert(key.to_owned(), val.clone());
                }
            }
        }
        _ => {}
    }
    serde_json::Value::Object(spec)
}

fn projectCodaGatewayMetadata(
    entryId: &str,
    coda: RawCodaModelExtension,
) -> serde_json::Map<String, serde_json::Value> {
    let mut meta = serde_json::Map::new();
    let mediaType = coda
        .mediaType
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("text");
    meta.insert(
        "mediaType".to_owned(),
        serde_json::Value::String(mediaType.to_owned()),
    );
    let upstream = coda
        .upstreamModelId
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(upstream) = upstream {
        meta.insert(
            "upstreamModelId".to_owned(),
            serde_json::Value::String(upstream.to_owned()),
        );
    }
    let group = coda
        .group
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let groupLabel = coda
        .groupLabel
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(label) = groupLabel {
        meta.insert(
            "category".to_owned(),
            serde_json::Value::String(label.to_owned()),
        );
    }
    if let Some(group) = group {
        meta.insert("group".to_owned(), serde_json::Value::String(group.to_owned()));
    }
    if let Some(displayGroup) = groupLabel.or(group) {
        meta.insert("groups".to_owned(), serde_json::json!([displayGroup]));
    }
    if let Some(isPrimary) = coda.isPrimary {
        meta.insert("isPrimary".to_owned(), serde_json::Value::Bool(isPrimary));
    }
    if let Some(vendor) = coda
        .vendor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        meta.insert(
            "vendor".to_owned(),
            serde_json::Value::String(vendor.to_owned()),
        );
    }
    if let Some(subOnly) = coda.subscriptionOnly {
        meta.insert(
            "subscriptionOnly".to_owned(),
            serde_json::Value::Bool(subOnly),
        );
    }
    if let Some(constrained) = coda.endpointConstrained {
        meta.insert(
            "endpointConstrained".to_owned(),
            serde_json::Value::Bool(constrained),
        );
    }
    if !coda.supportedEndpoints.is_empty() {
        meta.insert(
            "supportedEndpoints".to_owned(),
            serde_json::json!(coda.supportedEndpoints),
        );
        let mut protocols: Vec<&'static str> = Vec::new();
        for ep in &coda.supportedEndpoints {
            if let Some(proto) = mapEndpointToWireProtocol(ep)
                && !protocols.contains(&proto)
            {
                protocols.push(proto);
            }
        }
        if !protocols.is_empty() {
            meta.insert("supportedProtocols".to_owned(), serde_json::json!(protocols));
        }
    }
    if let Some(prefEp) = coda
        .preferredEndpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        meta.insert(
            "preferredEndpoint".to_owned(),
            serde_json::Value::String(prefEp.to_owned()),
        );
        if let Some(prefProto) = mapEndpointToWireProtocol(prefEp) {
            meta.insert(
                "preferredProtocol".to_owned(),
                serde_json::Value::String(prefProto.to_owned()),
            );
        }
    }
    if let Some(pricing) = projectCodaPricing(coda.pricing.as_ref(), coda.groupRatio) {
        meta.insert("pricing".to_owned(), pricing);
    }
    meta.insert(
        "modelSpec".to_owned(),
        synthesizeCodaModelSpec(entryId, upstream, mediaType, coda.spec.as_ref()),
    );
    meta
}

fn isEmbeddingModelId(id: &str) -> bool {
    let lower = id.trim().to_ascii_lowercase();
    !lower.contains("rerank")
        && (lower.contains("embed")
            || lower.starts_with("voyage-")
            || ["bge-", "gte-", "e5-"].iter().any(|p| {
                lower.starts_with(p)
                    || ['/', '_', '-']
                        .iter()
                        .any(|prefix| lower.contains(&format!("{prefix}{p}")))
            }))
}

/// 识别旧版 coda 计费分组条目 `<模型 ID>@<UUID>`，返回 `@` 前的裸模型 ID；非该形态返回 `None`。
pub fn parseLegacyUuidModelId(entryId: &str) -> Option<&str> {
    if entryId.starts_with("custom:") {
        return None;
    }
    let idx = entryId.rfind('@')?;
    if idx == 0 || idx + 1 >= entryId.len() {
        return None;
    }
    let base = &entryId[..idx];
    let suffix = &entryId[idx + 1..];
    if suffix.len() != 36 {
        return None;
    }
    let b = suffix.as_bytes();
    if b[8] != b'-' || b[13] != b'-' || b[18] != b'-' || b[23] != b'-' {
        return None;
    }
    if uuid::Uuid::parse_str(suffix).is_err() {
        return None;
    }
    Some(base)
}

pub fn isLegacyUuidModelId(entryId: &str) -> bool {
    parseLegacyUuidModelId(entryId).is_some()
}

/// 按通用规则在网关模型列表中解析在线条目 ID（仅内存解析，不改写用户文件）：
/// 1. 精确命中原条目 ID；
/// 2. 若原 ID 为旧 `<模型>@<UUID>` 形态，按裸模型 ID 匹配新列表里的主条目（`isPrimary` 优先，其次裸模型 ID 条目）。
pub fn resolveOnlineModelEntryId<'a>(
    requested: &str,
    modelIds: &'a [String],
    modelMetadata: &HashMap<String, serde_json::Value>,
) -> Option<&'a str> {
    if let Some(exact) = modelIds.iter().find(|id| id.as_str() == requested) {
        return Some(exact.as_str());
    }
    let base = parseLegacyUuidModelId(requested)?;
    if let Some(primary) = modelIds.iter().find(|id| {
        let Some(meta) = modelMetadata.get(id.as_str()) else {
            return false;
        };
        if meta.get("isPrimary").and_then(serde_json::Value::as_bool) != Some(true) {
            return false;
        }
        id.as_str() == base
            || meta
                .get("upstreamModelId")
                .and_then(serde_json::Value::as_str)
                == Some(base)
    }) {
        return Some(primary.as_str());
    }
    modelIds
        .iter()
        .find(|id| id.as_str() == base && !id.contains('@'))
        .map(String::as_str)
}

/// 展示用模型列表去重与排序：
/// - 同一 `(upstreamModelId, group)` 已有 `isPrimary` 主条目时，去掉冗余的 `@分组` 副本，避免重复显示；
/// - 保持各模型首次出现顺序，同一模型下 `isPrimary` / 裸模型 ID 排在最前，其他 `@分组` 条目紧随其后。
pub fn dedupAndSortGatewayModels(
    modelIds: &[String],
    modelMetadata: &HashMap<String, serde_json::Value>,
) -> Vec<String> {
    let mut primaryGroupKeys: HashSet<(String, String)> = HashSet::new();
    let mut seenIds: HashSet<&str> = HashSet::new();
    let mut uniqueIds: Vec<&String> = Vec::with_capacity(modelIds.len());

    for id in modelIds {
        if !seenIds.insert(id.as_str()) {
            continue;
        }
        uniqueIds.push(id);
        let meta = modelMetadata.get(id.as_str());
        let isPrimary = meta
            .and_then(|m| m.get("isPrimary"))
            .and_then(serde_json::Value::as_bool)
            == Some(true);
        let isBare = !id.contains('@');
        if isPrimary || isBare {
            let base = meta
                .and_then(|m| m.get("upstreamModelId"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| id.rsplit_once('@').map_or(id.as_str(), |(head, _)| head));
            if let Some(group) = meta
                .and_then(|m| m.get("group"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                primaryGroupKeys.insert((base.to_owned(), group.to_owned()));
            }
        }
    }

    let mut baseOrder: HashMap<String, usize> = HashMap::new();
    let mut items: Vec<(usize, u8, usize, String)> = Vec::with_capacity(uniqueIds.len());
    for (idx, id) in uniqueIds.into_iter().enumerate() {
        let meta = modelMetadata.get(id.as_str());
        let isPrimary = meta
            .and_then(|m| m.get("isPrimary"))
            .and_then(serde_json::Value::as_bool)
            == Some(true);
        let isBare = !id.contains('@');
        let base = meta
            .and_then(|m| m.get("upstreamModelId"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.rsplit_once('@').map_or(id.as_str(), |(head, _)| head))
            .to_owned();
        let group = meta
            .and_then(|m| m.get("group"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if !isBare
            && !isPrimary
            && let Some(g) = group
            && primaryGroupKeys.contains(&(base.clone(), g.to_owned()))
        {
            continue;
        }
        let nextOrder = baseOrder.len();
        let groupOrder = *baseOrder.entry(base).or_insert(nextOrder);
        let rank = if isPrimary {
            0
        } else if isBare {
            1
        } else {
            2
        };
        items.push((groupOrder, rank, idx, id.clone()));
    }
    items.sort_by_key(|(groupOrder, rank, idx, _)| (*groupOrder, *rank, *idx));
    items.into_iter().map(|(_, _, _, id)| id).collect()
}

/// 统一收敛网关错误码到用户可读中文提示，供桌面账号、对话回合、生成路由与模型桥共用。
pub fn mapGatewayErrorMessage(
    status: u16,
    code: Option<&str>,
    upstreamMessage: Option<&str>,
    retryAfterSecs: Option<u64>,
) -> Option<String> {
    let trimmed = upstreamMessage.map(str::trim).filter(|s| !s.is_empty());
    match code {
        Some("site_insufficient_quota") => Some(match trimmed {
            Some(msg) => format!("合作站点余额不足，请到该站点充值（{msg}）"),
            None => "合作站点余额不足，请到该站点充值".to_owned(),
        }),
        Some("insufficient_points") => Some("积分不足，请充值后再试".to_owned()),
        Some("session_revoked") => Some("登录会话已失效，请重新登录".to_owned()),
        Some("site_session_expired") => {
            Some("合作站点登录状态已失效，请重新用该站点登录".to_owned())
        }
        Some("missing_api_key" | "invalid_api_key") => {
            Some("登录凭证已失效，请重新登录".to_owned())
        }
        Some("user_disabled") => Some("账号已停用".to_owned()),
        Some("model_not_found") => Some("模型已下线，请重选".to_owned()),
        Some("endpoint_not_supported") => Some("该模型不支持当前协议".to_owned()),
        Some("too_many_concurrent_requests") => {
            Some("并发请求数已达上限，请稍后再试".to_owned())
        }
        Some("rate_limited") => Some("请求过于频繁，请稍后再试".to_owned()),
        Some("upstream_rate_limited") => Some(match retryAfterSecs {
            Some(secs) => format!("模型上游请求限流，请在 {secs} 秒后重试"),
            None => "模型上游请求限流，请稍后再试".to_owned(),
        }),
        Some("upstream_invalid_request") => Some(
            trimmed
                .map(str::to_owned)
                .unwrap_or_else(|| "请求内容被模型上游拒绝，请调整后重试".to_owned()),
        ),
        Some("upstream_error") => {
            if status == 502 {
                Some("服务暂时不可用，请稍后再试".to_owned())
            } else {
                Some(
                    trimmed
                        .map(str::to_owned)
                        .unwrap_or_else(|| "模型上游暂时异常，请稍后再试".to_owned()),
                )
            }
        }
        Some("site_unavailable") => Some("合作站点暂不可用，请稍后再试".to_owned()),
        Some("upstream_unavailable") => Some("模型上游暂不可用，请稍后再试".to_owned()),
        Some("duplicate_request" | "request_conflict") => {
            Some("重复请求正在处理或已提交，请勿重复发送".to_owned())
        }
        None if status == 402 => Some("积分不足，请充值后再试".to_owned()),
        _ => None,
    }
}
