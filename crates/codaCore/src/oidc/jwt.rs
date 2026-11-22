//! ES256 JWT verification, JWKS filtering, PKCE S256 and claim validation.
#![allow(non_snake_case, non_upper_case_globals)]
use super::{OidcAudience, OidcError, Tenant};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    digest::{SHA256, digest},
    rand::{SecureRandom, SystemRandom},
    signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey},
};
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    collections::HashSet,
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const maxTokenBytes: usize = 16 * 1024;
const maxJwksKeys: usize = 64;
const maxClockSkewSecs: u64 = 30;

pub(crate) fn nowUnixSecs() -> Result<u64, OidcError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| OidcError::Unavailable)
}

pub(crate) fn randomToken() -> Result<Zeroizing<String>, OidcError> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    SystemRandom::new()
        .fill(&mut *bytes)
        .map_err(|_| OidcError::Unavailable)?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(*bytes)))
}

pub(crate) fn pkceChallenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(digest(&SHA256, verifier.as_bytes()).as_ref())
}

pub(crate) fn constantTimeEq(left: &str, right: &str) -> bool {
    let a = left.as_bytes();
    let b = right.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= std::hint::black_box(x ^ y);
    }
    std::hint::black_box(diff) == 0
}

pub(crate) fn isSafeStr(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && !s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

pub(crate) fn isSafeOptionalStr(s: Option<&str>, max: usize) -> bool {
    s.is_none_or(|v| v.len() <= max && !v.bytes().any(|b| b < 0x20 || b == 0x7f))
}

pub(crate) fn isSafeOptionalNonEmptyStr(s: Option<&str>, max: usize) -> bool {
    s.is_none_or(|v| isSafeStr(v, max))
}

pub(crate) fn isAsciiToken(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub(crate) fn isValidScopeToken(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

pub(crate) fn validateAuthScopes(
    scopes: &[String],
    audience: OidcAudience,
) -> Result<String, OidcError> {
    if scopes.is_empty() || scopes.len() > 16 {
        return Err(OidcError::InvalidScope);
    }
    let mut seen = HashSet::with_capacity(scopes.len());
    for scope in scopes {
        if !isValidScopeToken(scope) || !seen.insert(scope.as_str()) {
            return Err(OidcError::InvalidScope);
        }
    }
    match audience {
        OidcAudience::CodaGateway => {
            if !seen.contains("coda.gateway") {
                return Err(OidcError::InvalidScope);
            }
        }
        OidcAudience::CodaWorkbench => {
            if !seen.contains("coda.workbench") {
                return Err(OidcError::InvalidScope);
            }
        }
        OidcAudience::OidcUserinfo => {
            if seen
                .iter()
                .any(|s| s.starts_with("coda.") || *s == "offline_access")
            {
                return Err(OidcError::InvalidScope);
            }
        }
    }
    let joined = scopes.join(" ");
    if joined.len() > 512 {
        return Err(OidcError::InvalidScope);
    }
    Ok(joined)
}

pub(crate) fn validateRefreshScope(raw: &str, audience: OidcAudience) -> Result<String, OidcError> {
    let parts: Vec<String> = raw.split_whitespace().map(ToOwned::to_owned).collect();
    let joined = validateAuthScopes(&parts, audience)?;
    let hasGateway = parts.iter().any(|s| s == "coda.gateway");
    let hasWorkbench = parts.iter().any(|s| s == "coda.workbench");
    match audience {
        OidcAudience::CodaGateway if hasWorkbench => return Err(OidcError::InvalidScope),
        OidcAudience::CodaWorkbench if hasGateway => return Err(OidcError::InvalidScope),
        _ => {}
    }
    Ok(joined)
}

pub(crate) fn validateAccessTokenScope(
    scope: &str,
    audience: OidcAudience,
) -> Result<String, OidcError> {
    if scope.is_empty() || scope.len() > 512 {
        return Err(OidcError::ClaimMismatch);
    }
    let mut seen = HashSet::new();
    let mut normalized = Vec::new();
    for part in scope.split_whitespace() {
        if !isValidScopeToken(part) || !seen.insert(part) {
            return Err(OidcError::ClaimMismatch);
        }
        normalized.push(part);
    }
    if normalized.is_empty() || normalized.len() > 16 {
        return Err(OidcError::ClaimMismatch);
    }
    match audience {
        OidcAudience::CodaGateway => {
            if !seen.contains("coda.gateway") || seen.contains("coda.workbench") {
                return Err(OidcError::ClaimMismatch);
            }
        }
        OidcAudience::CodaWorkbench => {
            if !seen.contains("coda.workbench") || seen.contains("coda.gateway") {
                return Err(OidcError::ClaimMismatch);
            }
        }
        OidcAudience::OidcUserinfo => {
            if seen
                .iter()
                .any(|s| s.starts_with("coda.") || *s == "offline_access")
            {
                return Err(OidcError::ClaimMismatch);
            }
        }
    }
    Ok(normalized.join(" "))
}

#[derive(Clone)]
pub(crate) struct PublicKey {
    pub(crate) kid: String,
    uncompressed: [u8; 65],
}

fn rejectPresent<'de, D: serde::Deserializer<'de>>(_: D) -> Result<(), D::Error> {
    Err(serde::de::Error::custom("forbidden header parameter"))
}

fn markPresent<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    let _ = serde::de::IgnoredAny::deserialize(d)?;
    Ok(true)
}

#[derive(Deserialize)]
struct JwksDoc {
    keys: Vec<RawJwk>,
}

#[derive(Deserialize)]
struct RawJwk {
    #[serde(default)]
    kty: Option<String>,
    #[serde(default)]
    crv: Option<String>,
    #[serde(default)]
    x: Option<String>,
    #[serde(default)]
    y: Option<String>,
    #[serde(rename = "d", default, deserialize_with = "markPresent")]
    hasPrivateD: bool,
    #[serde(default)]
    kid: Option<String>,
    #[serde(rename = "use", default)]
    keyUse: Option<String>,
    #[serde(default)]
    alg: Option<String>,
}

pub(crate) fn parseJwks(bytes: &[u8]) -> Result<Vec<PublicKey>, OidcError> {
    let doc: JwksDoc = serde_json::from_slice(bytes).map_err(|_| OidcError::Protocol)?;
    if doc.keys.len() > maxJwksKeys {
        return Err(OidcError::Protocol);
    }
    let mut seenKids = HashSet::new();
    let mut duplicateKids = HashSet::new();
    let mut candidates = Vec::new();
    for raw in doc.keys {
        let Some(kid) = raw.kid.filter(|k| isSafeStr(k, 128)) else {
            continue;
        };
        if !seenKids.insert(kid.clone()) {
            duplicateKids.insert(kid);
            continue;
        }
        if raw.hasPrivateD
            || raw.kty.as_deref() != Some("EC")
            || raw.crv.as_deref() != Some("P-256")
            || raw.alg.as_deref() != Some("ES256")
            || raw.keyUse.as_deref() != Some("sig")
        {
            continue;
        }
        let (Some(x), Some(y)) = (raw.x, raw.y) else {
            continue;
        };
        let (Ok(xb), Ok(yb)) = (URL_SAFE_NO_PAD.decode(&x), URL_SAFE_NO_PAD.decode(&y)) else {
            continue;
        };
        if xb.len() != 32 || yb.len() != 32 {
            continue;
        }
        let mut uncompressed = [0u8; 65];
        uncompressed[0] = 0x04;
        uncompressed[1..33].copy_from_slice(&xb);
        uncompressed[33..65].copy_from_slice(&yb);
        candidates.push(PublicKey { kid, uncompressed });
    }
    candidates.retain(|k| !duplicateKids.contains(&k.kid));
    Ok(candidates)
}

#[derive(Deserialize)]
struct JwtHeader {
    alg: String,
    typ: String,
    kid: String,
    #[serde(default, deserialize_with = "rejectPresent")]
    crit: (),
    #[serde(default, deserialize_with = "rejectPresent")]
    jwk: (),
    #[serde(default, deserialize_with = "rejectPresent")]
    jku: (),
    #[serde(default, deserialize_with = "rejectPresent")]
    x5u: (),
    #[serde(default, deserialize_with = "rejectPresent")]
    x5c: (),
}

pub(crate) struct ParsedToken<'a> {
    signingInput: &'a str,
    payloadB64: &'a str,
    sigB64: &'a str,
    pub(crate) kid: String,
}

fn isB64UrlSegment(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub(crate) fn inspectHeader<'a>(
    token: &'a str,
    expectedTyp: &str,
) -> Result<ParsedToken<'a>, OidcError> {
    if token.is_empty() || token.len() > maxTokenBytes {
        return Err(OidcError::InvalidSignature);
    }
    let mut parts = token.split('.');
    let (Some(headerB64), Some(payloadB64), Some(sigB64), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(OidcError::InvalidSignature);
    };
    if !isB64UrlSegment(headerB64) || !isB64UrlSegment(payloadB64) || !isB64UrlSegment(sigB64) {
        return Err(OidcError::InvalidSignature);
    }
    let headerBytes = URL_SAFE_NO_PAD
        .decode(headerB64)
        .map_err(|_| OidcError::InvalidSignature)?;
    let header: JwtHeader =
        serde_json::from_slice(&headerBytes).map_err(|_| OidcError::InvalidSignature)?;
    let _ = (header.crit, header.jwk, header.jku, header.x5u, header.x5c);
    if header.alg != "ES256" {
        return Err(OidcError::InvalidSignature);
    }
    if header.typ != expectedTyp {
        return Err(OidcError::ClaimMismatch);
    }
    if !isSafeStr(&header.kid, 128) {
        return Err(OidcError::UnknownKey);
    }
    let signingInput = &token[..headerB64.len() + 1 + payloadB64.len()];
    Ok(ParsedToken {
        signingInput,
        payloadB64,
        sigB64,
        kid: header.kid,
    })
}

pub(crate) fn verifyAndDecode<T: DeserializeOwned>(
    parsed: &ParsedToken<'_>,
    keys: &[PublicKey],
) -> Result<T, OidcError> {
    let mut matched = keys.iter().filter(|k| k.kid == parsed.kid);
    let key = matched.next().ok_or(OidcError::UnknownKey)?;
    if matched.next().is_some() {
        return Err(OidcError::UnknownKey);
    }
    let sig = URL_SAFE_NO_PAD
        .decode(parsed.sigB64)
        .map_err(|_| OidcError::InvalidSignature)?;
    if sig.len() != 64 {
        return Err(OidcError::InvalidSignature);
    }
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &key.uncompressed)
        .verify(parsed.signingInput.as_bytes(), &sig)
        .map_err(|_| OidcError::InvalidSignature)?;
    let payloadBytes = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(parsed.payloadB64)
            .map_err(|_| OidcError::ClaimMismatch)?,
    );
    serde_json::from_slice(&payloadBytes).map_err(|_| OidcError::ClaimMismatch)
}

#[derive(Deserialize)]
#[serde(untagged)]
enum AudClaim {
    One(String),
    Many(Vec<String>),
}

impl AudClaim {
    fn containsExact(&self, expected: &str) -> bool {
        match self {
            Self::One(v) => isSafeStr(v, 256) && v == expected,
            Self::Many(list) => {
                !list.is_empty()
                    && list.len() <= 8
                    && list.iter().all(|v| isSafeStr(v, 256))
                    && list.iter().any(|v| v == expected)
            }
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct RawIdClaims {
    iss: String,
    sub: String,
    sid: String,
    tenant: String,
    aud: AudClaim,
    azp: String,
    jti: String,
    iat: u64,
    nbf: u64,
    exp: u64,
    #[serde(default)]
    nonce: Option<String>,
    #[serde(rename = "auth_time", default)]
    authTime: Option<u64>,
    #[serde(rename = "preferred_username", default)]
    preferredUsername: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(rename = "email_verified", default)]
    emailVerified: Option<bool>,
}

pub(crate) struct VerifiedIdClaims {
    pub(crate) sub: String,
    pub(crate) sid: String,
    pub(crate) tenant: Tenant,
    pub(crate) username: Option<String>,
    pub(crate) displayName: Option<String>,
    pub(crate) email: Option<String>,
    pub(crate) emailVerified: Option<bool>,
    pub(crate) authTime: Option<u64>,
}

fn checkTimes(iat: u64, nbf: u64, exp: u64, now: u64) -> Result<(), OidcError> {
    if exp == 0 || exp <= now.saturating_sub(maxClockSkewSecs) {
        return Err(OidcError::TokenExpired);
    }
    if iat > now.saturating_add(maxClockSkewSecs)
        || nbf > now.saturating_add(maxClockSkewSecs)
        || exp < nbf
        || exp < iat
    {
        return Err(OidcError::ClaimMismatch);
    }
    Ok(())
}

pub(crate) fn verifyIdClaims(
    raw: RawIdClaims,
    expectedIssuer: &str,
    expectedClientId: &str,
    expectedNonce: Option<&str>,
    now: u64,
) -> Result<VerifiedIdClaims, OidcError> {
    let tenant = Tenant::parse(&raw.tenant).ok_or(OidcError::ClaimMismatch)?;
    if raw.iss != expectedIssuer
        || raw.azp != expectedClientId
        || !raw.aud.containsExact(expectedClientId)
        || !isSafeStr(&raw.sub, 256)
        || !isSafeStr(&raw.sid, 256)
        || !isSafeStr(&raw.jti, 128)
        || !isSafeOptionalNonEmptyStr(raw.preferredUsername.as_deref(), 256)
        || !isSafeOptionalNonEmptyStr(raw.name.as_deref(), 256)
        || !isSafeOptionalStr(raw.email.as_deref(), 320)
    {
        return Err(OidcError::ClaimMismatch);
    }
    checkTimes(raw.iat, raw.nbf, raw.exp, now)?;
    if raw
        .authTime
        .is_some_and(|t| t > now.saturating_add(maxClockSkewSecs))
    {
        return Err(OidcError::ClaimMismatch);
    }
    match expectedNonce {
        Some(expected) => match raw.nonce.as_deref() {
            Some(actual) if constantTimeEq(expected, actual) => {}
            _ => return Err(OidcError::NonceMismatch),
        },
        None => {
            if let Some(actual) = raw.nonce.as_deref()
                && !isSafeStr(actual, 256)
            {
                return Err(OidcError::NonceMismatch);
            }
        }
    }
    Ok(VerifiedIdClaims {
        sub: raw.sub,
        sid: raw.sid,
        tenant,
        username: raw.preferredUsername,
        displayName: raw.name,
        email: raw.email.filter(|e| !e.is_empty()),
        emailVerified: raw.emailVerified,
        authTime: raw.authTime,
    })
}

#[derive(Deserialize)]
pub(crate) struct RawAccessClaims {
    iss: String,
    sub: String,
    sid: String,
    tenant: String,
    aud: String,
    azp: String,
    scope: String,
    #[serde(default)]
    familyId: Option<String>,
    jti: String,
    iat: u64,
    nbf: u64,
    exp: u64,
}

pub(crate) struct VerifiedAccessClaims {
    pub(crate) sub: String,
    pub(crate) sid: String,
    pub(crate) tenant: Tenant,
    pub(crate) scope: String,
    pub(crate) exp: u64,
}

pub(crate) fn verifyAccessClaims(
    raw: RawAccessClaims,
    expectedIssuer: &str,
    expectedClientId: &str,
    expectedAudience: OidcAudience,
    expectedIdentity: Option<(&str, &str, Tenant)>,
    now: u64,
) -> Result<VerifiedAccessClaims, OidcError> {
    let tenant = Tenant::parse(&raw.tenant).ok_or(OidcError::ClaimMismatch)?;
    if raw.iss != expectedIssuer
        || raw.aud != expectedAudience.asStr()
        || raw.azp != expectedClientId
        || !isSafeStr(&raw.sub, 256)
        || !isSafeStr(&raw.sid, 256)
        || !isSafeStr(&raw.jti, 128)
        || !isSafeOptionalStr(raw.familyId.as_deref(), 128)
    {
        return Err(OidcError::ClaimMismatch);
    }
    if let Some((sub, sid, expectedTenant)) = expectedIdentity
        && (raw.sub != sub || raw.sid != sid || tenant != expectedTenant)
    {
        return Err(OidcError::ClaimMismatch);
    }
    let scope = validateAccessTokenScope(&raw.scope, expectedAudience)?;
    checkTimes(raw.iat, raw.nbf, raw.exp, now)?;
    Ok(VerifiedAccessClaims {
        sub: raw.sub,
        sid: raw.sid,
        tenant,
        scope,
        exp: raw.exp,
    })
}
