//! Controlled plugin-scoped streaming fetch and managed WebSocket auth frame builder.
//!
//! Only `Vault::plugin(...)` is publicly constructible outside `coda-core` (all SSO/OIDC/model/
//! offline-provider vaults are `pub(crate)` with distinct domain-separated SHA-256 scopes).
//! Neither API ever returns plaintext secrets, raw `reqwest::Response`, or `RequestBuilder`.
use super::{CredentialHandle, ReadMethod, Vault, VaultError, bearer, secretLimit};
use crate::origin;
use reqwest::header::{AUTHORIZATION, COOKIE, HeaderName, HeaderValue};
use serde_json::Value;
use std::{collections::HashMap, fmt, time::Duration};
use tokio::time::timeout;
use url::Url;
use zeroize::{Zeroize, Zeroizing};

const streamConnectTimeout: Duration = Duration::from_secs(20);
const streamReadTimeout: Duration = Duration::from_secs(30);
const pluginFetchTimeout: Duration = Duration::from_secs(20);
const maxPluginRequestBodyBytes: usize = 1024 * 1024;
const maxPluginResponseBodyBytes: usize = 2 * 1024 * 1024;
const maxHeaderValueBytes: usize = 4096;
const maxPropertiesEntries: usize = 16;
const maxPropertyKeyBytes: usize = 64;
const maxPropertyValueBytes: usize = 256;
const maxSessionIdBytes: usize = 512;
const maxParamNestingDepth: usize = 16;

const allowedRequestHeaders: [&str; 6] = [
    "accept",
    "accept-language",
    "content-type",
    "range",
    "user-agent",
    "referer",
];

const forbiddenRequestHeaders: [&str; 5] = [
    "host",
    "authorization",
    "cookie",
    "proxy-authorization",
    "accept-encoding",
];

const allowedResponseHeaders: [&str; 6] = [
    "content-type",
    "content-length",
    "content-range",
    "accept-ranges",
    "etag",
    "last-modified",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginHttpMethod {
    Get,
    Head,
    Post,
}

#[derive(Debug)]
pub struct PluginFetchResult {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

fn hasForbiddenHeaderChars(value: &str, allowTab: bool) -> bool {
    value.bytes().any(|b| match b {
        b'\r' | b'\n' | 0 => true,
        b'\t' => !allowTab,
        0x01..=0x1f | 0x7f => true,
        _ => false,
    })
}

fn isValidContentType(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() || hasForbiddenHeaderChars(trimmed, false) {
        return false;
    }
    let essence = trimmed.split(';').next().unwrap_or("").trim();
    let Some((mediaType, mediaSubtype)) = essence.split_once('/') else {
        return false;
    };
    !mediaType.is_empty()
        && !mediaSubtype.is_empty()
        && !mediaSubtype.contains('/')
        && mediaType.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#' | b'$' | b'&' | b'-' | b'^' | b'_' | b'.' | b'+'
                )
        })
        && mediaSubtype.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#' | b'$' | b'&' | b'-' | b'^' | b'_' | b'.' | b'+'
                )
        })
}

fn filterRequestHeaders(
    extraHeaders: &HashMap<String, String>,
) -> Result<Vec<(HeaderName, HeaderValue)>, VaultError> {
    let mut normalized: HashMap<String, String> = HashMap::new();
    for (name, value) in extraHeaders {
        if name.is_empty()
            || name.len() > 128
            || value.len() > maxHeaderValueBytes
            || hasForbiddenHeaderChars(name, false)
            || hasForbiddenHeaderChars(value, true)
        {
            return Err(VaultError::Invalid);
        }
        let lower = name.to_ascii_lowercase();
        if forbiddenRequestHeaders.contains(&lower.as_str()) {
            return Err(VaultError::Invalid);
        }
        if lower == "content-type" && !isValidContentType(value) {
            return Err(VaultError::Invalid);
        }
        if allowedRequestHeaders.contains(&lower.as_str()) {
            normalized.insert(lower, value.clone());
        }
    }
    let mut out = Vec::with_capacity(normalized.len());
    for (name, value) in normalized {
        let headerName =
            HeaderName::from_bytes(name.as_bytes()).map_err(|_| VaultError::Invalid)?;
        let headerValue = HeaderValue::from_str(&value).map_err(|_| VaultError::Invalid)?;
        out.push((headerName, headerValue));
    }
    Ok(out)
}

fn collectSafeResponseHeaders(
    headers: &reqwest::header::HeaderMap,
    secret: &[u8],
) -> Result<HashMap<String, String>, VaultError> {
    let mut out = HashMap::new();
    for &name in &allowedResponseHeaders {
        if let Some(raw) = headers.get(name)
            && let Ok(text) = raw.to_str()
            && text.len() <= maxHeaderValueBytes
            && !hasForbiddenHeaderChars(text, true)
        {
            if !secret.is_empty() && memchr::memmem::find(text.as_bytes(), secret).is_some() {
                return Err(VaultError::Forbidden);
            }
            out.insert(name.to_owned(), text.to_owned());
        }
    }
    Ok(out)
}

fn containsTokenKey(value: &Value, depth: usize) -> Result<bool, VaultError> {
    if depth > maxParamNestingDepth {
        return Err(VaultError::Invalid);
    }
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if k.eq_ignore_ascii_case("token") || containsTokenKey(v, depth + 1)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Value::Array(items) => {
            for item in items {
                if containsTokenKey(item, depth + 1)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}

enum ValidatedAuthParams {
    Identify {
        intents: u64,
        shard: Option<[u64; 2]>,
        properties: Vec<(String, String)>,
    },
    Resume {
        sessionId: String,
        seq: u64,
    },
}

fn validateAuthParameters(
    exchange: SocketAuthExchange,
    parameters: &HashMap<String, Value>,
) -> Result<ValidatedAuthParams, VaultError> {
    for (k, v) in parameters {
        if k.eq_ignore_ascii_case("token") || containsTokenKey(v, 0)? {
            return Err(VaultError::Invalid);
        }
    }
    match exchange {
        SocketAuthExchange::Identify => {
            for key in parameters.keys() {
                if !matches!(key.as_str(), "intents" | "shard" | "properties") {
                    return Err(VaultError::Invalid);
                }
            }
            let intents = parameters
                .get("intents")
                .and_then(Value::as_u64)
                .ok_or(VaultError::Invalid)?;
            let shard = match parameters.get("shard") {
                None => None,
                Some(Value::Array(items)) if items.len() == 2 => {
                    let shardId = items[0].as_u64().ok_or(VaultError::Invalid)?;
                    let shardCount = items[1].as_u64().ok_or(VaultError::Invalid)?;
                    if shardCount == 0 || shardId >= shardCount {
                        return Err(VaultError::Invalid);
                    }
                    Some([shardId, shardCount])
                }
                Some(_) => return Err(VaultError::Invalid),
            };
            let properties = match parameters.get("properties") {
                None => vec![
                    ("$os".to_owned(), std::env::consts::OS.to_owned()),
                    ("$browser".to_owned(), "coda-bot".to_owned()),
                    ("$device".to_owned(), "coda-bot".to_owned()),
                ],
                Some(Value::Object(map)) => {
                    if map.len() > maxPropertiesEntries {
                        return Err(VaultError::Invalid);
                    }
                    let mut out = Vec::with_capacity(map.len());
                    for (k, v) in map {
                        if k.is_empty()
                            || k.len() > maxPropertyKeyBytes
                            || k.chars().any(char::is_control)
                        {
                            return Err(VaultError::Invalid);
                        }
                        let Some(text) = v.as_str() else {
                            return Err(VaultError::Invalid);
                        };
                        if text.len() > maxPropertyValueBytes || text.chars().any(char::is_control)
                        {
                            return Err(VaultError::Invalid);
                        }
                        out.push((k.clone(), text.to_owned()));
                    }
                    out
                }
                Some(_) => return Err(VaultError::Invalid),
            };
            Ok(ValidatedAuthParams::Identify {
                intents,
                shard,
                properties,
            })
        }
        SocketAuthExchange::Resume => {
            for key in parameters.keys() {
                if !matches!(key.as_str(), "session_id" | "seq") {
                    return Err(VaultError::Invalid);
                }
            }
            let sessionId = parameters
                .get("session_id")
                .and_then(Value::as_str)
                .ok_or(VaultError::Invalid)?;
            if sessionId.is_empty()
                || sessionId.len() > maxSessionIdBytes
                || sessionId.chars().any(char::is_control)
            {
                return Err(VaultError::Invalid);
            }
            let seq = parameters
                .get("seq")
                .and_then(Value::as_u64)
                .ok_or(VaultError::Invalid)?;
            Ok(ValidatedAuthParams::Resume {
                sessionId: sessionId.to_owned(),
                seq,
            })
        }
    }
}

/// Controlled streaming response handle returned by `Vault::fetchStream`.
/// Maintains a `secret.len().saturating_sub(1)` holdback window across chunk boundaries so
/// credentials echoed by upstream are never partially released before aborting the stream.
pub struct VaultStream {
    status: u16,
    headers: HashMap<String, String>,
    response: Option<reqwest::Response>,
    secret: Zeroizing<Vec<u8>>,
    holdbackBuf: Zeroizing<Vec<u8>>,
    verifiedReady: Zeroizing<Vec<u8>>,
    verifiedOffset: usize,
    eof: bool,
    aborted: bool,
}

impl fmt::Debug for VaultStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultStream")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl VaultStream {
    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn headers(&self) -> &HashMap<String, String> {
        &self.headers
    }

    fn closeInternal(&mut self) {
        self.response = None;
        self.eof = true;
        self.secret.zeroize();
        self.holdbackBuf.zeroize();
        self.verifiedReady.zeroize();
        self.verifiedOffset = 0;
    }

    fn abortInternal(&mut self) {
        self.aborted = true;
        self.closeInternal();
    }

    pub async fn readChunk(&mut self, maxBytes: usize) -> Result<Option<Vec<u8>>, VaultError> {
        if self.aborted {
            return Err(VaultError::Forbidden);
        }
        let limit = maxBytes.max(1);
        loop {
            if self.verifiedOffset < self.verifiedReady.len() {
                let available = self.verifiedReady.len() - self.verifiedOffset;
                let take = available.min(limit);
                let out =
                    self.verifiedReady[self.verifiedOffset..self.verifiedOffset + take].to_vec();
                self.verifiedOffset += take;
                if self.verifiedOffset == self.verifiedReady.len() {
                    self.verifiedReady.zeroize();
                    self.verifiedOffset = 0;
                }
                return Ok(Some(out));
            }

            if self.eof {
                return Ok(None);
            }

            let Some(response) = self.response.as_mut() else {
                self.eof = true;
                self.secret.zeroize();
                self.holdbackBuf.zeroize();
                return Ok(None);
            };
            let next = timeout(streamReadTimeout, response.chunk())
                .await
                .map_err(|_| {
                    self.closeInternal();
                    VaultError::Timeout
                })?
                .map_err(|_| {
                    self.closeInternal();
                    VaultError::Unavailable
                })?;

            let Some(chunk) = next else {
                if !self.holdbackBuf.is_empty() {
                    self.verifiedReady.extend_from_slice(&self.holdbackBuf);
                    self.holdbackBuf.zeroize();
                }
                self.eof = true;
                self.secret.zeroize();
                self.response = None;
                continue;
            };
            if chunk.is_empty() {
                continue;
            }

            if self.secret.is_empty() {
                self.verifiedReady.extend_from_slice(&chunk);
                continue;
            }

            let holdback = self.secret.len().saturating_sub(1);
            let mut window =
                Zeroizing::new(Vec::with_capacity(self.holdbackBuf.len() + chunk.len()));
            window.extend_from_slice(&self.holdbackBuf);
            window.extend_from_slice(&chunk);
            if memchr::memmem::find(&window, &self.secret).is_some() {
                window.zeroize();
                self.abortInternal();
                return Err(VaultError::Forbidden);
            }

            if window.len() > holdback {
                let safeLen = window.len() - holdback;
                self.verifiedReady.extend_from_slice(&window[..safeLen]);
                self.holdbackBuf.zeroize();
                if holdback > 0 {
                    self.holdbackBuf.extend_from_slice(&window[safeLen..]);
                }
            } else {
                self.holdbackBuf.zeroize();
                self.holdbackBuf.extend_from_slice(&window);
            }
            window.zeroize();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketAuthExchange {
    Identify,
    Resume,
}

/// One-shot opaque WebSocket authentication payload built strictly inside `Vault`.
/// Never implements `Clone`, `Display`, or `Serialize`.
pub struct SocketAuthFrame {
    wireText: Zeroizing<String>,
}

impl fmt::Debug for SocketAuthFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SocketAuthFrame([REDACTED])")
    }
}

impl SocketAuthFrame {
    pub fn intoWireText(self) -> Zeroizing<String> {
        self.wireText
    }
}

fn pluginCookieHeader(secret: &[u8]) -> Result<HeaderValue, VaultError> {
    if secret.is_empty() || secret.len() > secretLimit {
        return Err(VaultError::Invalid);
    }
    if secret.iter().any(|&b| b < 0x20 || b == 0x7f) {
        return Err(VaultError::Invalid);
    }
    let mut header = HeaderValue::from_bytes(secret).map_err(|_| VaultError::Invalid)?;
    header.set_sensitive(true);
    Ok(header)
}

impl Vault {
    /// Opens a controlled GET/HEAD streaming request for an approved `Vault::plugin` credential.
    pub async fn fetchStream(
        &self,
        handle: &CredentialHandle,
        grantedOrigin: &str,
        approvedUrl: &str,
        method: ReadMethod,
        extraHeaders: &HashMap<String, String>,
    ) -> Result<VaultStream, VaultError> {
        let url = Url::parse(approvedUrl).map_err(|_| VaultError::Invalid)?;
        if approvedUrl.encode_utf16().count() > 8192
            || !origin::publicOrigin(grantedOrigin)
            || url.origin().ascii_serialization() != grantedOrigin
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(VaultError::Forbidden);
        }
        let safeExtraHeaders = filterRequestHeaders(extraHeaders)?;

        timeout(streamConnectTimeout, async {
            let mut secret = self.loadAsync(handle, grantedOrigin).await?;
            let dest = origin::connect(&url).await?;
            let mut request = dest
                .client
                .request(
                    match method {
                        ReadMethod::Get => reqwest::Method::GET,
                        ReadMethod::Head => reqwest::Method::HEAD,
                    },
                    url,
                )
                .header("accept-encoding", "identity")
                .header(AUTHORIZATION, bearer(&secret)?);
            for (name, value) in safeExtraHeaders {
                request = request.header(name, value);
            }
            let reply = request.send().await.map_err(|_| VaultError::Unavailable)?;
            if !reply
                .remote_addr()
                .is_some_and(|peer| dest.addresses.contains(&peer))
                || reply.status().is_redirection()
            {
                return Err(VaultError::Forbidden);
            }
            // Drop `dest` before returning `VaultStream` so `origin::slots` is only held during
            // connection setup and never occupied across idle streaming lifetimes.
            drop(dest);
            let status = reply.status().as_u16();
            if !(200..300).contains(&status) || matches!(method, ReadMethod::Head) {
                let headers = if (200..300).contains(&status) {
                    collectSafeResponseHeaders(reply.headers(), &secret)?
                } else {
                    HashMap::new()
                };
                secret.zeroize();
                return Ok(VaultStream {
                    status,
                    headers,
                    response: None,
                    secret: Zeroizing::new(Vec::new()),
                    holdbackBuf: Zeroizing::new(Vec::new()),
                    verifiedReady: Zeroizing::new(Vec::new()),
                    verifiedOffset: 0,
                    eof: true,
                    aborted: false,
                });
            }
            let headers = collectSafeResponseHeaders(reply.headers(), &secret)?;
            let holdbackCap = secret.len().saturating_sub(1);
            Ok(VaultStream {
                status,
                headers,
                response: Some(reply),
                secret,
                holdbackBuf: Zeroizing::new(Vec::with_capacity(holdbackCap)),
                verifiedReady: Zeroizing::new(Vec::new()),
                verifiedOffset: 0,
                eof: false,
                aborted: false,
            })
        })
        .await
        .map_err(|_| VaultError::Timeout)?
    }

    #[allow(clippy::too_many_arguments)]
    async fn fetchPluginInternal(
        &self,
        handle: &CredentialHandle,
        grantedOrigin: &str,
        approvedUrl: &str,
        method: PluginHttpMethod,
        extraHeaders: &HashMap<String, String>,
        body: Option<&[u8]>,
        maxResponseBytes: usize,
        authHeaderName: HeaderName,
        buildAuthHeader: fn(&[u8]) -> Result<HeaderValue, VaultError>,
    ) -> Result<PluginFetchResult, VaultError> {
        let url = Url::parse(approvedUrl).map_err(|_| VaultError::Invalid)?;
        if approvedUrl.encode_utf16().count() > 8192
            || !origin::publicOrigin(grantedOrigin)
            || url.origin().ascii_serialization() != grantedOrigin
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(VaultError::Forbidden);
        }
        if method != PluginHttpMethod::Post && body.is_some() {
            return Err(VaultError::Invalid);
        }
        if body.is_some_and(|payload| payload.len() > maxPluginRequestBodyBytes) {
            return Err(VaultError::Invalid);
        }
        let safeExtraHeaders = filterRequestHeaders(extraHeaders)?;
        let responseLimit = maxResponseBytes.min(maxPluginResponseBodyBytes);

        timeout(pluginFetchTimeout, async {
            let mut secret = self.loadAsync(handle, grantedOrigin).await?;
            let authHeaderValue = buildAuthHeader(&secret)?;
            let dest = origin::connect(&url).await?;
            let reqMethod = match method {
                PluginHttpMethod::Get => reqwest::Method::GET,
                PluginHttpMethod::Head => reqwest::Method::HEAD,
                PluginHttpMethod::Post => reqwest::Method::POST,
            };
            let mut request = dest
                .client
                .request(reqMethod, url)
                .header("accept-encoding", "identity")
                .header(authHeaderName, authHeaderValue);
            for (name, value) in safeExtraHeaders {
                request = request.header(name, value);
            }
            if let Some(payload) = body {
                request = request.body(payload.to_vec());
            }
            let mut reply = request.send().await.map_err(|_| VaultError::Unavailable)?;
            if !reply
                .remote_addr()
                .is_some_and(|peer| dest.addresses.contains(&peer))
                || reply.status().is_redirection()
            {
                return Err(VaultError::Forbidden);
            }
            let status = reply.status().as_u16();
            if !(200..300).contains(&status) || matches!(method, PluginHttpMethod::Head) {
                let headers = if (200..300).contains(&status) {
                    collectSafeResponseHeaders(reply.headers(), &secret)?
                } else {
                    HashMap::new()
                };
                secret.zeroize();
                return Ok(PluginFetchResult {
                    status,
                    headers,
                    body: Vec::new(),
                });
            }
            let headers = collectSafeResponseHeaders(reply.headers(), &secret)?;
            if reply
                .content_length()
                .is_some_and(|n| n > responseLimit as u64)
            {
                secret.zeroize();
                return Err(VaultError::TooLarge);
            }
            let mut responseBody = Zeroizing::new(Vec::new());
            while let Some(chunk) = reply.chunk().await.map_err(|_| VaultError::Unavailable)? {
                if chunk.len() > responseLimit - responseBody.len() {
                    responseBody.zeroize();
                    secret.zeroize();
                    return Err(VaultError::TooLarge);
                }
                responseBody.extend_from_slice(&chunk);
            }
            if !secret.is_empty() && memchr::memmem::find(&responseBody, &secret).is_some() {
                responseBody.zeroize();
                secret.zeroize();
                return Err(VaultError::Forbidden);
            }
            secret.zeroize();
            let outBody = std::mem::take(&mut *responseBody);
            Ok(PluginFetchResult {
                status,
                headers,
                body: outBody,
            })
        })
        .await
        .map_err(|_| VaultError::Timeout)?
    }

    /// Executes a controlled GET/HEAD/POST request for an approved `Vault::plugin` credential,
    /// injecting `Authorization: Bearer <secret>` with whitelisted headers and bounded body.
    #[allow(clippy::too_many_arguments)]
    pub async fn fetchPlugin(
        &self,
        handle: &CredentialHandle,
        grantedOrigin: &str,
        approvedUrl: &str,
        method: PluginHttpMethod,
        extraHeaders: &HashMap<String, String>,
        body: Option<&[u8]>,
        maxResponseBytes: usize,
    ) -> Result<PluginFetchResult, VaultError> {
        self.fetchPluginInternal(
            handle,
            grantedOrigin,
            approvedUrl,
            method,
            extraHeaders,
            body,
            maxResponseBytes,
            AUTHORIZATION,
            super::pluginAuthHeader,
        )
        .await
    }

    /// Executes a controlled GET/HEAD/POST request for the built-in `biliEyes` plugin credential,
    /// injecting `Cookie: <secret>` strictly for `https://api.bilibili.com` without exposing plaintext.
    #[allow(clippy::too_many_arguments)]
    pub async fn fetchPluginCookie(
        &self,
        handle: &CredentialHandle,
        grantedOrigin: &str,
        approvedUrl: &str,
        method: PluginHttpMethod,
        extraHeaders: &HashMap<String, String>,
        body: Option<&[u8]>,
        maxResponseBytes: usize,
    ) -> Result<PluginFetchResult, VaultError> {
        if grantedOrigin != "https://api.bilibili.com" {
            return Err(VaultError::Forbidden);
        }
        self.fetchPluginInternal(
            handle,
            grantedOrigin,
            approvedUrl,
            method,
            extraHeaders,
            body,
            maxResponseBytes,
            COOKIE,
            pluginCookieHeader,
        )
        .await
    }

    /// Builds a one-shot WebSocket authentication text frame (`op: 2` Identify or `op: 6` Resume)
    /// for a `Vault::plugin` credential bound to `grantedOrigin`.
    pub async fn buildSocketAuthFrame(
        &self,
        handle: &CredentialHandle,
        grantedOrigin: &str,
        exchange: SocketAuthExchange,
        parameters: &HashMap<String, Value>,
    ) -> Result<SocketAuthFrame, VaultError> {
        if !origin::publicOrigin(grantedOrigin) {
            return Err(VaultError::Forbidden);
        }
        let validated = validateAuthParameters(exchange, parameters)?;
        let secretBytes = self.loadAsync(handle, grantedOrigin).await?;
        if secretBytes.is_empty() || secretBytes.len() > secretLimit {
            return Err(VaultError::Invalid);
        }
        let tokenValue = {
            let secretStr = std::str::from_utf8(&secretBytes).map_err(|_| VaultError::Invalid)?;
            if secretStr.chars().any(char::is_control) {
                return Err(VaultError::Invalid);
            }
            if let Some(rest) = secretStr.strip_prefix("QQBot ") {
                if rest.is_empty() {
                    return Err(VaultError::Invalid);
                }
                Zeroizing::new(secretStr.to_owned())
            } else {
                let mut prefixed = Zeroizing::new(String::with_capacity(6 + secretStr.len()));
                prefixed.push_str("QQBot ");
                prefixed.push_str(secretStr);
                prefixed
            }
        };
        drop(secretBytes);

        // Serialize all non-secret fields first so `"token"` is placed last in `d`.
        // Then reserve the exact worst-case JSON-escaped length before touching `tokenValue`
        // so the buffer never reallocates once secret bytes enter it.
        let mut buf = Zeroizing::new(Vec::with_capacity(256));
        match validated {
            ValidatedAuthParams::Identify {
                intents,
                shard,
                properties,
            } => {
                buf.extend_from_slice(b"{\"op\":2,\"d\":{\"intents\":");
                serde_json::to_writer(&mut *buf, &intents).map_err(|_| VaultError::Invalid)?;
                if let Some(shardPair) = shard {
                    buf.extend_from_slice(b",\"shard\":");
                    serde_json::to_writer(&mut *buf, &shardPair)
                        .map_err(|_| VaultError::Invalid)?;
                }
                buf.extend_from_slice(b",\"properties\":{");
                for (idx, (k, v)) in properties.iter().enumerate() {
                    if idx > 0 {
                        buf.push(b',');
                    }
                    serde_json::to_writer(&mut *buf, k).map_err(|_| VaultError::Invalid)?;
                    buf.push(b':');
                    serde_json::to_writer(&mut *buf, v).map_err(|_| VaultError::Invalid)?;
                }
                buf.extend_from_slice(b"},\"token\":");
            }
            ValidatedAuthParams::Resume { sessionId, seq } => {
                buf.extend_from_slice(b"{\"op\":6,\"d\":{\"session_id\":");
                serde_json::to_writer(&mut *buf, &sessionId).map_err(|_| VaultError::Invalid)?;
                buf.extend_from_slice(b",\"seq\":");
                serde_json::to_writer(&mut *buf, &seq).map_err(|_| VaultError::Invalid)?;
                buf.extend_from_slice(b",\"token\":");
            }
        }

        let worstCaseTail = tokenValue
            .len()
            .checked_mul(6)
            .and_then(|n| n.checked_add(16))
            .ok_or(VaultError::TooLarge)?;
        buf.reserve_exact(worstCaseTail);
        if buf.capacity().saturating_sub(buf.len()) < worstCaseTail {
            drop(tokenValue);
            return Err(VaultError::Unavailable);
        }
        let ptrBeforeSecret = buf.as_ptr();
        serde_json::to_writer(&mut *buf, tokenValue.as_str()).map_err(|_| VaultError::Invalid)?;
        buf.extend_from_slice(b"}}");
        drop(tokenValue);
        if buf.as_ptr() != ptrBeforeSecret {
            buf.zeroize();
            return Err(VaultError::Unavailable);
        }

        let raw = std::mem::take(&mut *buf);
        let wireText = match String::from_utf8(raw) {
            Ok(text) => Zeroizing::new(text),
            Err(err) => {
                let mut leaked = err.into_bytes();
                leaked.zeroize();
                return Err(VaultError::Invalid);
            }
        };
        Ok(SocketAuthFrame { wireText })
    }
}
