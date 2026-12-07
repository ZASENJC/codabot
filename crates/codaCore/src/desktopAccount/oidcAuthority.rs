//! Locked-origin outbound HTTP client, ES256 JWKS cache (30s TTL + 5s unknown-kid cooldown),
//! OIDC token/revoke/live-check calls, and single-use `127.0.0.1:0` `/oidc/callback` server.
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    DesktopAccountError, DesktopAudience, GatewayAccessClaims, IdTokenClaims,
    WorkbenchAccessClaims, clientId, hasRequiredScope, isValidRefreshToken,
};
use crate::{
    oidc::{
        Tenant,
        jwt::{self, PublicKey},
    },
    origin,
};
use bytes::Bytes;
use hyper::{
    Method, Request, Response, StatusCode, body::Incoming, header, server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, ORIGIN, RETRY_AFTER};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    convert::Infallible,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    net::TcpListener,
    sync::{Mutex, Notify, oneshot},
    time::timeout,
};
use url::{Host, Url};
use zeroize::Zeroizing;

pub(crate) const jwksCacheTtl: Duration = Duration::from_secs(30);
pub(crate) const jwksUnknownKidCooldown: Duration = Duration::from_secs(5);
pub(crate) const defaultBodyLimit: usize = 2 * 1024 * 1024;
const maxClockSkewSecs: u64 = 30;
const maxCallbackQueryBytes: usize = 4096;

/// Loopback / plain-HTTP service origins are a debug-build-only development affordance.
/// Release builds are always production, whatever `NODE_ENV` says at runtime.
pub(crate) fn isNonProduction() -> bool {
    nonProduction(
        cfg!(debug_assertions),
        std::env::var("NODE_ENV").ok().as_deref(),
    )
}

fn nonProduction(debugBuild: bool, nodeEnv: Option<&str>) -> bool {
    debugBuild && nodeEnv != Some("production")
}

pub(crate) fn isLoopbackUrl(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain("localhost")) => true,
        Some(Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
        _ => false,
    }
}

/// Validate and normalize a root origin URL.
/// Enforces strict HTTPS for public origins; allows `http://localhost|127.0.0.1|[::1]` only in non-production.
pub fn validateRootOrigin(raw: &str) -> Result<String, DesktopAccountError> {
    validateRootOriginWith(raw, isNonProduction())
}

fn validateRootOriginWith(raw: &str, allowLoopback: bool) -> Result<String, DesktopAccountError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err(DesktopAccountError::badRequest(
            "客户端账号服务地址必须为有效的 HTTPS 站点根地址",
        ));
    }
    let url = Url::parse(trimmed).map_err(|_| {
        DesktopAccountError::badRequest("客户端账号服务地址必须为有效的 HTTPS 站点根地址")
    })?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
        || url.port() == Some(0)
    {
        return Err(DesktopAccountError::badRequest(
            "客户端账号服务地址必须为 HTTPS 站点根地址",
        ));
    }
    let loopback = allowLoopback && isLoopbackUrl(&url);
    let allowLoopbackHttp = loopback && url.scheme() == "http";
    if url.scheme() != "https" && !allowLoopbackHttp {
        return Err(DesktopAccountError::badRequest(
            "客户端账号服务地址必须为 HTTPS 站点根地址",
        ));
    }
    let originStr = url.origin().ascii_serialization();
    if url.scheme() == "https" && !loopback && !origin::publicOrigin(&originStr) {
        return Err(DesktopAccountError::badRequest(
            "客户端账号服务地址必须为公网 HTTPS 站点根地址",
        ));
    }
    Ok(originStr)
}

pub(crate) async fn connectOrigin(url: &Url) -> Result<origin::Destination, DesktopAccountError> {
    if isLoopbackUrl(url) {
        if !isNonProduction() {
            return Err(DesktopAccountError::unavailable(
                "FORBIDDEN_ORIGIN",
                "服务暂时不可用，请稍后再试",
            ));
        }
        return origin::local(url).map_err(|_| {
            DesktopAccountError::unavailable("ORIGIN_UNAVAILABLE", "服务暂时不可用，请稍后再试")
        });
    }
    origin::connect(url).await.map_err(|_| {
        DesktopAccountError::unavailable("ORIGIN_UNAVAILABLE", "服务暂时不可用，请稍后再试")
    })
}

pub(crate) async fn readResponseBytesLimited(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, DesktopAccountError> {
    if let Some(len) = response.content_length()
        && len > limit as u64
    {
        return Err(DesktopAccountError::unavailable(
            "RESPONSE_TOO_LARGE",
            "服务暂时不可用，请稍后再试",
        ));
    }
    let mut out = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| {
        DesktopAccountError::unavailable("UPSTREAM_READ_ERROR", "服务暂时不可用，请稍后再试")
    })? {
        if out.len().saturating_add(chunk.len()) > limit {
            return Err(DesktopAccountError::unavailable(
                "RESPONSE_TOO_LARGE",
                "服务暂时不可用，请稍后再试",
            ));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

#[derive(Clone)]
struct CachedJwks {
    keys: Vec<PublicKey>,
    expiresAt: Instant,
    lastUnknownKidRefreshAt: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct JwksCache {
    entries: Mutex<HashMap<String, CachedJwks>>,
}

impl JwksCache {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) async fn keysForKid(
        &self,
        origin: &str,
        kid: &str,
    ) -> Result<Vec<PublicKey>, DesktopAccountError> {
        let now = Instant::now();
        let existing = {
            let guard = self.entries.lock().await;
            guard.get(origin).cloned()
        };

        if let Some(cached) = &existing {
            if cached.expiresAt > now && cached.keys.iter().any(|k| k.kid == kid) {
                return Ok(cached.keys.clone());
            }
            if cached.expiresAt > now
                && let Some(lastRefresh) = cached.lastUnknownKidRefreshAt
                && now.duration_since(lastRefresh) < jwksUnknownKidCooldown
            {
                return Ok(cached.keys.clone());
            }
        }

        let isUnknownKidRefresh = existing
            .as_ref()
            .is_some_and(|c| c.expiresAt > now && !c.keys.iter().any(|k| k.kid == kid));

        match fetchJwks(origin).await {
            Ok(keys) => {
                let mut guard = self.entries.lock().await;
                guard.insert(
                    origin.to_owned(),
                    CachedJwks {
                        keys: keys.clone(),
                        expiresAt: Instant::now() + jwksCacheTtl,
                        lastUnknownKidRefreshAt: if isUnknownKidRefresh {
                            Some(Instant::now())
                        } else {
                            None
                        },
                    },
                );
                Ok(keys)
            }
            Err(err) => {
                if !isUnknownKidRefresh
                    && let Some(cached) = existing
                    && !cached.keys.is_empty()
                {
                    return Ok(cached.keys);
                }
                Err(err)
            }
        }
    }
}

async fn fetchJwks(origin: &str) -> Result<Vec<PublicKey>, DesktopAccountError> {
    let url = Url::parse(&format!("{origin}/oidc/jwks")).map_err(|_| {
        DesktopAccountError::unavailable("INVALID_JWKS_URL", "服务暂时不可用，请稍后再试")
    })?;
    let dest = connectOrigin(&url).await?;
    let response = timeout(
        Duration::from_secs(10),
        dest.client
            .get(url)
            .header(ACCEPT, "application/json")
            .header(ORIGIN, origin)
            .send(),
    )
    .await
    .map_err(|_| DesktopAccountError::unavailable("JWKS_TIMEOUT", "服务暂时不可用，请稍后再试"))?
    .map_err(|_| {
        DesktopAccountError::unavailable("JWKS_FETCH_FAILED", "服务暂时不可用，请稍后再试")
    })?;

    if !response.status().is_success() {
        return Err(DesktopAccountError::unavailable(
            "JWKS_UPSTREAM_ERROR",
            "服务暂时不可用，请稍后再试",
        ));
    }
    let body = readResponseBytesLimited(response, 512 * 1024).await?;
    jwt::parseJwks(&body)
        .map_err(|_| DesktopAccountError::unavailable("JWKS_INVALID", "服务暂时不可用，请稍后再试"))
}

fn nowUnixSecs() -> Result<u64, DesktopAccountError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| DesktopAccountError::unavailable("CLOCK_ERROR", "服务暂时不可用，请稍后再试"))
}

pub(crate) async fn verifyIdToken(
    jwks: &JwksCache,
    origin: &str,
    issuer: &str,
    token: &str,
    expectedNonce: Option<&str>,
    ignoreExpiration: bool,
) -> Result<IdTokenClaims, DesktopAccountError> {
    let parsed = jwt::inspectHeader(token, "JWT")
        .map_err(|_| DesktopAccountError::unauthorized("ID 令牌签名无效"))?;
    let keys = jwks.keysForKid(origin, &parsed.kid).await?;
    let claims: IdTokenClaims = jwt::verifyAndDecode(&parsed, &keys)
        .map_err(|_| DesktopAccountError::unauthorized("ID 令牌校验失败"))?;

    let now = nowUnixSecs()?;
    if claims.iss != issuer || claims.azp != clientId || !claims.audMatchesClient(clientId) {
        return Err(DesktopAccountError::unauthorized("ID 令牌声明无效"));
    }
    if uuid::Uuid::parse_str(&claims.sub).is_err()
        || claims.sid.is_empty()
        || claims.sid.len() > 256
        || claims.preferred_username.is_empty()
        || claims.name.is_empty()
    {
        return Err(DesktopAccountError::unauthorized("ID 令牌声明无效"));
    }
    if claims.nbf > now.saturating_add(maxClockSkewSecs)
        || claims.iat > now.saturating_add(maxClockSkewSecs)
    {
        return Err(DesktopAccountError::unauthorized("ID 令牌尚未生效"));
    }
    if !ignoreExpiration && claims.exp.saturating_add(maxClockSkewSecs) <= now {
        return Err(DesktopAccountError::unauthorized("ID 令牌已过期"));
    }
    if let Some(expected) = expectedNonce
        && claims.nonce.as_deref() != Some(expected)
    {
        return Err(DesktopAccountError::unauthorized("ID 令牌 nonce 不匹配"));
    }
    Ok(claims)
}

pub(crate) struct ExpectedIdentity<'a> {
    pub(crate) sub: &'a str,
    pub(crate) sid: &'a str,
    pub(crate) tenant: Tenant,
}

pub(crate) async fn verifyGatewayAccessToken(
    jwks: &JwksCache,
    origin: &str,
    issuer: &str,
    token: &str,
    expected: Option<ExpectedIdentity<'_>>,
) -> Result<GatewayAccessClaims, DesktopAccountError> {
    let parsed = jwt::inspectHeader(token, "at+jwt")
        .map_err(|_| DesktopAccountError::unauthorized("访问令牌签名无效"))?;
    let keys = jwks.keysForKid(origin, &parsed.kid).await?;
    let claims: GatewayAccessClaims = jwt::verifyAndDecode(&parsed, &keys)
        .map_err(|_| DesktopAccountError::unauthorized("访问令牌校验失败"))?;

    let now = nowUnixSecs()?;
    if claims.iss != issuer
        || claims.aud != "codaGateway"
        || claims.azp != clientId
        || uuid::Uuid::parse_str(&claims.sub).is_err()
        || claims.sid.is_empty()
        || claims.sid.len() > 256
    {
        return Err(DesktopAccountError::unauthorized("访问令牌声明无效"));
    }
    if !hasRequiredScope(&claims.scope, "coda.gateway") {
        return Err(DesktopAccountError::unauthorized(
            "访问令牌缺少必要权限范围",
        ));
    }
    if claims.nbf > now.saturating_add(maxClockSkewSecs)
        || claims.iat > now.saturating_add(maxClockSkewSecs)
        || claims.exp.saturating_add(maxClockSkewSecs) <= now
    {
        return Err(DesktopAccountError::unauthorized("访问令牌已过期"));
    }
    if let Some(id) = expected
        && (claims.sub != id.sub || claims.sid != id.sid || claims.tenant != id.tenant)
    {
        return Err(DesktopAccountError::unauthorized(
            "访问令牌与当前登录身份不一致",
        ));
    }
    Ok(claims)
}

pub(crate) async fn verifyWorkbenchAccessToken(
    jwks: &JwksCache,
    origin: &str,
    issuer: &str,
    token: &str,
    expected: Option<ExpectedIdentity<'_>>,
) -> Result<WorkbenchAccessClaims, DesktopAccountError> {
    let parsed = jwt::inspectHeader(token, "at+jwt")
        .map_err(|_| DesktopAccountError::unauthorized("访问令牌签名无效"))?;
    let keys = jwks.keysForKid(origin, &parsed.kid).await?;
    let claims: WorkbenchAccessClaims = jwt::verifyAndDecode(&parsed, &keys)
        .map_err(|_| DesktopAccountError::unauthorized("访问令牌校验失败"))?;

    let now = nowUnixSecs()?;
    if claims.iss != issuer
        || claims.aud != "codaWorkbench"
        || claims.azp != clientId
        || uuid::Uuid::parse_str(&claims.sub).is_err()
        || claims.sid.is_empty()
        || claims.sid.len() > 256
    {
        return Err(DesktopAccountError::unauthorized("访问令牌声明无效"));
    }
    if !hasRequiredScope(&claims.scope, "coda.workbench") {
        return Err(DesktopAccountError::unauthorized(
            "访问令牌缺少必要权限范围",
        ));
    }
    if claims.nbf > now.saturating_add(maxClockSkewSecs)
        || claims.iat > now.saturating_add(maxClockSkewSecs)
        || claims.exp.saturating_add(maxClockSkewSecs) <= now
    {
        return Err(DesktopAccountError::unauthorized("访问令牌已过期"));
    }
    if let Some(id) = expected
        && (claims.sub != id.sub || claims.sid != id.sid || claims.tenant != id.tenant)
    {
        return Err(DesktopAccountError::unauthorized(
            "访问令牌与当前登录身份不一致",
        ));
    }
    Ok(claims)
}

pub(crate) fn buildAuthorizeUrl(
    origin: &str,
    redirectUri: &str,
    state: &str,
    nonce: &str,
    codeChallenge: &str,
    tenantHint: Option<Tenant>,
) -> Result<String, DesktopAccountError> {
    let mut url = Url::parse(&format!("{origin}/oidc/authorize")).map_err(|_| {
        DesktopAccountError::unavailable("INVALID_AUTHORIZE_URL", "服务暂时不可用，请稍后再试")
    })?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("response_type", "code");
        pairs.append_pair("client_id", clientId);
        pairs.append_pair("redirect_uri", redirectUri);
        pairs.append_pair(
            "scope",
            "openid profile email offline_access coda.gateway coda.workbench",
        );
        pairs.append_pair("state", state);
        pairs.append_pair("nonce", nonce);
        pairs.append_pair("code_challenge", codeChallenge);
        pairs.append_pair("code_challenge_method", "S256");
        pairs.append_pair("audience", "codaGateway");
        pairs.append_pair("prompt", "select_account");
        if let Some(tenant) = tenantHint {
            pairs.append_pair("tenant_hint", tenant.asStr());
        }
    }
    Ok(url.into())
}

#[derive(Deserialize)]
pub(crate) struct RawTokenResponse {
    pub(crate) access_token: String,
    pub(crate) token_type: String,
    pub(crate) expires_in: u64,
    #[serde(default)]
    pub(crate) refresh_token: Option<String>,
    #[serde(default)]
    pub(crate) id_token: Option<String>,
    pub(crate) scope: String,
}

#[derive(Deserialize)]
struct RawOAuthError {
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

#[derive(Debug)]
pub(crate) struct TokenEndpointError {
    pub(crate) httpStatus: Option<u16>,
    pub(crate) oauthError: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) retryAfterSeconds: Option<u64>,
    pub(crate) permanent: bool,
}

fn isPermanentOAuthErrorCode(code: &str) -> bool {
    matches!(
        code,
        "invalid_grant"
            | "invalid_client"
            | "unauthorized_client"
            | "access_denied"
            | "invalid_request"
            | "unsupported_grant_type"
            | "invalid_scope"
            | "invalid_token"
            | "login_required"
            | "interaction_required"
            | "consent_required"
    )
}

async fn postTokenForm(
    origin: &str,
    form: &[(&str, &str)],
) -> Result<RawTokenResponse, TokenEndpointError> {
    let url = Url::parse(&format!("{origin}/oidc/token")).map_err(|_| TokenEndpointError {
        httpStatus: None,
        oauthError: None,
        description: None,
        retryAfterSeconds: None,
        permanent: false,
    })?;
    let dest = connectOrigin(&url).await.map_err(|_| TokenEndpointError {
        httpStatus: None,
        oauthError: None,
        description: None,
        retryAfterSeconds: None,
        permanent: false,
    })?;
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form.iter().copied())
        .finish();
    let response = timeout(
        Duration::from_secs(30),
        dest.client
            .post(url)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(ACCEPT, "application/json")
            .header(ORIGIN, origin)
            .body(body)
            .send(),
    )
    .await
    .map_err(|_| TokenEndpointError {
        httpStatus: None,
        oauthError: None,
        description: None,
        retryAfterSeconds: None,
        permanent: false,
    })?
    .map_err(|_| TokenEndpointError {
        httpStatus: None,
        oauthError: None,
        description: None,
        retryAfterSeconds: None,
        permanent: false,
    })?;

    let status = response.status().as_u16();
    let retryAfterSeconds = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok());

    let bytes = readResponseBytesLimited(response, 256 * 1024)
        .await
        .map_err(|_| TokenEndpointError {
            httpStatus: Some(status),
            oauthError: None,
            description: None,
            retryAfterSeconds,
            permanent: false,
        })?;

    if !(200..300).contains(&status) {
        let parsedErr = serde_json::from_slice::<RawOAuthError>(&bytes).ok();
        let oauthError = parsedErr.as_ref().and_then(|e| e.error.clone());
        let description = parsedErr.as_ref().and_then(|e| e.error_description.clone());
        let permanent = if status == 429 || status >= 500 {
            false
        } else if let Some(code) = oauthError.as_deref() {
            isPermanentOAuthErrorCode(code)
        } else {
            status == 400 || status == 401
        };
        return Err(TokenEndpointError {
            httpStatus: Some(status),
            oauthError,
            description,
            retryAfterSeconds,
            permanent,
        });
    }

    let parsed: RawTokenResponse =
        serde_json::from_slice(&bytes).map_err(|_| TokenEndpointError {
            httpStatus: Some(status),
            oauthError: None,
            description: None,
            retryAfterSeconds: None,
            permanent: false,
        })?;
    if parsed.token_type != "Bearer"
        || parsed.access_token.is_empty()
        || parsed.access_token.len() > 16384
        || parsed.expires_in == 0
        || parsed.scope.is_empty()
        || parsed.scope.len() > 512
    {
        return Err(TokenEndpointError {
            httpStatus: Some(status),
            oauthError: None,
            description: None,
            retryAfterSeconds: None,
            permanent: false,
        });
    }
    if let Some(rt) = &parsed.refresh_token
        && !isValidRefreshToken(rt)
    {
        return Err(TokenEndpointError {
            httpStatus: Some(status),
            oauthError: None,
            description: None,
            retryAfterSeconds: None,
            permanent: false,
        });
    }
    Ok(parsed)
}

pub(crate) async fn exchangeAuthorizationCode(
    origin: &str,
    code: &str,
    codeVerifier: &str,
    redirectUri: &str,
) -> Result<RawTokenResponse, TokenEndpointError> {
    postTokenForm(
        origin,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", clientId),
            ("code", code),
            ("code_verifier", codeVerifier),
            ("redirect_uri", redirectUri),
            ("audience", "codaGateway"),
        ],
    )
    .await
}

pub(crate) async fn refreshAccessToken(
    origin: &str,
    refreshToken: &str,
    audience: DesktopAudience,
) -> Result<RawTokenResponse, TokenEndpointError> {
    postTokenForm(
        origin,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", clientId),
            ("refresh_token", refreshToken),
            ("audience", audience.asStr()),
        ],
    )
    .await
}

pub(crate) async fn revokeTokenQuietly(origin: &str, token: &str) -> bool {
    let Ok(url) = Url::parse(&format!("{origin}/oidc/revoke")) else {
        return false;
    };
    let Ok(dest) = connectOrigin(&url).await else {
        return false;
    };
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs([
            ("client_id", clientId),
            ("token", token),
            ("token_type_hint", "refresh_token"),
        ])
        .finish();
    let result = timeout(
        Duration::from_secs(10),
        dest.client
            .post(url)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(ACCEPT, "application/json")
            .header(ORIGIN, origin)
            .body(body)
            .send(),
    )
    .await;
    matches!(result, Ok(Ok(resp)) if resp.status().is_success())
}

#[derive(Deserialize)]
struct SsoAuthMeData {
    id: String,
    tenant: Tenant,
}

#[derive(Deserialize)]
struct SsoAuthMeEnvelope {
    code: u16,
    data: SsoAuthMeData,
}

/// Live-check a `codaWorkbench` Bearer token against SSO `GET /api/sso/auth/me`
/// (public desktop clients do not hold a client_secret for `/oidc/introspect`;
/// `/api/sso/auth/me` performs real-time session/sid/user verification on SSO).
pub(crate) async fn liveCheckWorkbenchToken(
    origin: &str,
    bearerToken: &str,
) -> Result<(String, Tenant), DesktopAccountError> {
    let url = Url::parse(&format!("{origin}/api/sso/auth/me")).map_err(|_| {
        DesktopAccountError::unavailable("INVALID_AUTH_ME_URL", "服务暂时不可用，请稍后再试")
    })?;
    let dest = connectOrigin(&url).await?;
    let authHeader = Zeroizing::new(format!("Bearer {bearerToken}"));
    let response = timeout(
        Duration::from_secs(10),
        dest.client
            .get(url)
            .header(AUTHORIZATION, authHeader.as_str())
            .header(ACCEPT, "application/json")
            .header(ORIGIN, origin)
            .send(),
    )
    .await
    .map_err(|_| DesktopAccountError::unavailable("AUTH_ME_TIMEOUT", "服务暂时不可用，请稍后再试"))?
    .map_err(|_| {
        DesktopAccountError::unavailable("AUTH_ME_FAILED", "服务暂时不可用，请稍后再试")
    })?;

    let status = response.status().as_u16();
    if status == 401 {
        return Err(DesktopAccountError::unauthorized(
            "账号登录凭证无效或已过期，请重新登录",
        ));
    }
    if status == 403 {
        return Err(DesktopAccountError::forbidden("账号登录凭证权限无效"));
    }
    if !(200..300).contains(&status) {
        return Err(DesktopAccountError::unavailable(
            "AUTH_ME_UPSTREAM_ERROR",
            "服务暂时不可用，请稍后再试",
        ));
    }
    let body = readResponseBytesLimited(response, 128 * 1024).await?;
    let parsed: SsoAuthMeEnvelope = serde_json::from_slice(&body).map_err(|_| {
        DesktopAccountError::unavailable("AUTH_ME_INVALID", "服务暂时不可用，请稍后再试")
    })?;
    if parsed.code != 200 || uuid::Uuid::parse_str(&parsed.data.id).is_err() {
        return Err(DesktopAccountError::unavailable(
            "AUTH_ME_INVALID",
            "服务暂时不可用，请稍后再试",
        ));
    }
    Ok((parsed.data.id, parsed.data.tenant))
}

#[derive(Debug)]
pub(crate) enum CallbackResult {
    Code(String),
    Error(String),
}

pub(crate) struct LoopbackCallbackHandle {
    pub(crate) redirectUri: String,
    pub(crate) shutdown: Arc<Notify>,
    pub(crate) receiver: oneshot::Receiver<CallbackResult>,
}

fn htmlResponse(status: StatusCode, title: &str, detail: &str) -> Response<String> {
    let body = format!(
        "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1, viewport-fit=cover\"><title>{title}</title></head><body><h3>{title}</h3><p>{detail}</p></body></html>"
    );
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONNECTION, "close")
        .body(body)
        .unwrap_or_else(|_| Response::new(String::new()))
}

fn parseStrictCallbackQuery(rawUri: &str) -> Option<HashMap<String, String>> {
    if rawUri.len() > maxCallbackQueryBytes || rawUri.contains('#') {
        return None;
    }
    let (path, query) = match rawUri.split_once('?') {
        Some((p, q)) => (p, q),
        None => (rawUri, ""),
    };
    if path != "/oidc/callback" {
        return None;
    }
    let mut map = HashMap::new();
    let mut seen = HashSet::new();
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        let key = k.into_owned();
        if !seen.insert(key.clone()) {
            return None;
        }
        map.insert(key, v.into_owned());
    }
    Some(map)
}

/// Bind a single-use `127.0.0.1:0` HTTP/1.1 listener for `/oidc/callback`.
pub(crate) async fn startLoopbackCallback(
    expectedState: String,
    ttl: Duration,
) -> Result<LoopbackCallbackHandle, DesktopAccountError> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .await
        .map_err(|_| {
            DesktopAccountError::unavailable("CALLBACK_BIND_FAILED", "无法分配本机回调端口")
        })?;
    let port = listener
        .local_addr()
        .map_err(|_| {
            DesktopAccountError::unavailable("CALLBACK_BIND_FAILED", "无法分配本机回调端口")
        })?
        .port();
    let redirectUri = format!("http://127.0.0.1:{port}/oidc/callback");
    let expectedHost = format!("127.0.0.1:{port}");

    let shutdown = Arc::new(Notify::new());
    let consumed = Arc::new(AtomicBool::new(false));
    let (tx, rx) = oneshot::channel();
    let txSlot = Arc::new(std::sync::Mutex::new(Some(tx)));

    let shutdownTask = shutdown.clone();
    tokio::spawn(async move {
        let deadline = tokio::time::Instant::now() + ttl;
        loop {
            let acceptFut = listener.accept();
            let sleepFut = tokio::time::sleep_until(deadline);
            let notifiedFut = shutdownTask.notified();
            let stream = tokio::select! {
                _ = sleepFut => break,
                _ = notifiedFut => break,
                res = acceptFut => match res {
                    Ok((s, _)) => s,
                    Err(_) => break,
                },
            };
            if consumed.load(Ordering::SeqCst) {
                break;
            }
            let expectedHost = expectedHost.clone();
            let expectedState = expectedState.clone();
            let consumedConn = consumed.clone();
            let txSlotConn = txSlot.clone();
            let shutdownConn = shutdownTask.clone();

            tokio::spawn(async move {
                let io = TokioIo::new(stream);
                let svc = service_fn(move |req: Request<Incoming>| {
                    let expectedHost = expectedHost.clone();
                    let expectedState = expectedState.clone();
                    let consumed = consumedConn.clone();
                    let txSlot = txSlotConn.clone();
                    let shutdown = shutdownConn.clone();
                    async move {
                        let resp = handleCallbackRequest(
                            req,
                            &expectedHost,
                            &expectedState,
                            &consumed,
                            &txSlot,
                            &shutdown,
                        );
                        Ok::<_, Infallible>(resp.map(http_body_util_full))
                    }
                });
                let _ = http1::Builder::new()
                    .keep_alive(false)
                    .timer(TokioTimer::new())
                    .header_read_timeout(Duration::from_secs(5))
                    .serve_connection(io, svc)
                    .await;
            });
        }
    });

    Ok(LoopbackCallbackHandle {
        redirectUri,
        shutdown,
        receiver: rx,
    })
}

fn http_body_util_full(body: String) -> FullStringBody {
    FullStringBody(Some(Bytes::from(body)))
}

struct FullStringBody(Option<Bytes>);

impl hyper::body::Body for FullStringBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        std::task::Poll::Ready(self.0.take().map(|b| Ok(hyper::body::Frame::data(b))))
    }

    fn is_end_stream(&self) -> bool {
        self.0.is_none()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        match &self.0 {
            Some(b) => hyper::body::SizeHint::with_exact(b.len() as u64),
            None => hyper::body::SizeHint::with_exact(0),
        }
    }
}

fn handleCallbackRequest(
    req: Request<Incoming>,
    expectedHost: &str,
    expectedState: &str,
    consumed: &AtomicBool,
    txSlot: &std::sync::Mutex<Option<oneshot::Sender<CallbackResult>>>,
    shutdown: &Notify,
) -> Response<String> {
    if req.method() != Method::GET {
        return htmlResponse(
            StatusCode::METHOD_NOT_ALLOWED,
            "请求方法不被允许",
            "仅支持 GET 回调请求。",
        );
    }
    let hostHeaders: Vec<&hyper::header::HeaderValue> =
        req.headers().get_all(header::HOST).iter().collect();
    if hostHeaders.len() != 1 || hostHeaders[0].to_str().ok() != Some(expectedHost) {
        return htmlResponse(
            StatusCode::BAD_REQUEST,
            "无效的回调主机",
            "回调 Host 头校验失败。",
        );
    }
    let rawUri = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("");
    let Some(params) = parseStrictCallbackQuery(rawUri) else {
        return htmlResponse(
            StatusCode::BAD_REQUEST,
            "无效的回调地址",
            "回调路径或查询参数不合法。",
        );
    };
    if consumed.load(Ordering::SeqCst) {
        return htmlResponse(
            StatusCode::GONE,
            "登录会话已结束",
            "请返回客户端重新发起登录。",
        );
    }
    let Some(receivedState) = params.get("state") else {
        return htmlResponse(
            StatusCode::BAD_REQUEST,
            "状态校验失败",
            "登录 state 不匹配，请返回客户端重试。",
        );
    };
    if !jwt::constantTimeEq(expectedState, receivedState) {
        return htmlResponse(
            StatusCode::BAD_REQUEST,
            "状态校验失败",
            "登录 state 不匹配，请返回客户端重试。",
        );
    }
    let errorCode = params.get("error").cloned();
    let code = params.get("code").cloned();
    if (errorCode.is_some() && code.is_some()) || (errorCode.is_none() && code.is_none()) {
        return htmlResponse(
            StatusCode::BAD_REQUEST,
            "回调参数无效",
            "缺少有效的授权结果。",
        );
    }
    if consumed.swap(true, Ordering::SeqCst) {
        return htmlResponse(
            StatusCode::GONE,
            "登录会话已结束",
            "请返回客户端重新发起登录。",
        );
    }
    shutdown.notify_waiters();

    if let Some(err) = errorCode {
        if let Ok(mut guard) = txSlot.lock()
            && let Some(tx) = guard.take()
        {
            let _ = tx.send(CallbackResult::Error(err));
        }
        return htmlResponse(
            StatusCode::OK,
            "登录未完成",
            "你可以关闭此窗口并返回客户端。",
        );
    }
    let codeVal = code.unwrap_or_default();
    if codeVal.is_empty() || codeVal.len() > 1024 {
        if let Ok(mut guard) = txSlot.lock()
            && let Some(tx) = guard.take()
        {
            let _ = tx.send(CallbackResult::Error("invalid_code".to_owned()));
        }
        return htmlResponse(
            StatusCode::BAD_REQUEST,
            "授权码无效",
            "请返回客户端重新发起登录。",
        );
    }
    if let Ok(mut guard) = txSlot.lock()
        && let Some(tx) = guard.take()
    {
        let _ = tx.send(CallbackResult::Code(codeVal));
    }
    htmlResponse(
        StatusCode::OK,
        "授权已提交",
        "正在完成客户端登录，请返回应用查看结果。",
    )
}

#[cfg(test)]
mod tests {
    use super::{nonProduction, validateRootOriginWith};

    #[test]
    fn releaseBuildIsAlwaysProduction() {
        assert!(!nonProduction(false, None));
        assert!(!nonProduction(false, Some("dev")));
        assert!(!nonProduction(false, Some("production")));
        assert!(nonProduction(true, None));
        assert!(nonProduction(true, Some("dev")));
        assert!(!nonProduction(true, Some("production")));
    }

    #[test]
    fn productionRejectsLoopbackOrigins() {
        for raw in [
            "http://127.0.0.1:8787",
            "http://localhost:8787",
            "https://127.0.0.1:8787",
            "https://[::1]",
        ] {
            assert!(validateRootOriginWith(raw, false).is_err(), "{raw}");
        }
        assert_eq!(
            validateRootOriginWith("https://auth.codabot.app", false)
                .ok()
                .as_deref(),
            Some("https://auth.codabot.app")
        );
    }

    #[test]
    fn developmentAllowsLoopbackOnly() {
        assert_eq!(
            validateRootOriginWith("http://127.0.0.1:8787", true)
                .ok()
                .as_deref(),
            Some("http://127.0.0.1:8787")
        );
        assert!(validateRootOriginWith("https://localhost:8787", true).is_ok());
        assert!(validateRootOriginWith("http://auth.codabot.app", true).is_err());
        assert!(validateRootOriginWith("http://192.168.1.2:8787", true).is_err());
    }
}
