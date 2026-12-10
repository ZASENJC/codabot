//! Trusted Rust-only `aud=codaWorkbench` Bearer injection for SSO/Relay targets.
//! No plaintext token getter, no redirects, no system proxy, and no automatic retries.
#![allow(non_snake_case, non_upper_case_globals)]
use super::{Cancellation, ClientInner, OidcAudience, OidcError, OidcSession, accessVaultFor, jwt};
use crate::{
    credentials::{VaultError, bearer},
    origin,
};
use reqwest::header::{ACCEPT_ENCODING, AUTHORIZATION, HeaderMap, HeaderName, HeaderValue, ORIGIN};
use std::{collections::HashSet, fmt, sync::Arc, time::Duration};
use url::Url;
use zeroize::Zeroizing;

pub(super) const workbenchClientId: &str = "codaDesktop";
const maxPathBytes: usize = 4096;
const maxRequestHeaders: usize = 32;
const maxHeaderNameBytes: usize = 64;
const maxHeaderValueBytes: usize = 4096;
const maxResponseHeaders: usize = 64;
const maxResponseHeaderValueBytes: usize = 8192;
const maxRequestBodyBytes: usize = 64 * 1024 * 1024;
const headerTimeout: Duration = Duration::from_secs(30);
const streamIdleTimeout: Duration = Duration::from_secs(120);

/// Allowed HTTP methods for trusted workbench/relay requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkbenchMethod {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
}

impl WorkbenchMethod {
    fn isWrite(self) -> bool {
        matches!(self, Self::Post | Self::Put | Self::Patch | Self::Delete)
    }

    fn toReqwest(self) -> reqwest::Method {
        match self {
            Self::Get => reqwest::Method::GET,
            Self::Head => reqwest::Method::HEAD,
            Self::Post => reqwest::Method::POST,
            Self::Put => reqwest::Method::PUT,
            Self::Patch => reqwest::Method::PATCH,
            Self::Delete => reqwest::Method::DELETE,
        }
    }
}

/// Request parameters for a single trusted workbench/relay call.
pub struct WorkbenchRequest {
    pub method: WorkbenchMethod,
    /// Relative path and optional query string starting with `/` (e.g. `/__relay/devices`).
    /// Must not contain `#`, `\\`, or control characters.
    pub pathAndQuery: String,
    /// Optional safe business headers. Security/hop headers are rejected with `OidcError::Forbidden`.
    pub headers: Vec<(String, String)>,
    /// Optional raw request body (max 64 MiB). Must be `None` for GET and HEAD.
    pub body: Option<Vec<u8>>,
}

/// Trusted origin bound to an `OidcClient` (`clientId = "codaDesktop"`) for `aud=codaWorkbench` injection.
#[derive(Clone)]
pub struct WorkbenchTarget {
    client: Arc<ClientInner>,
    origin: String,
}

impl fmt::Debug for WorkbenchTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkbenchTarget")
            .field("origin", &self.origin)
            .field("issuer", &self.client.issuer)
            .finish()
    }
}

impl WorkbenchTarget {
    pub(super) fn bind(client: Arc<ClientInner>, targetOrigin: &str) -> Result<Self, OidcError> {
        if client.clientId != workbenchClientId {
            return Err(OidcError::Forbidden);
        }
        validateTargetOrigin(&client, targetOrigin)?;
        Ok(Self {
            client,
            origin: targetOrigin.to_owned(),
        })
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Sends one request with the session's `aud=codaWorkbench` (`scope=coda.workbench`, `azp=codaDesktop`)
    /// Bearer token injected solely inside Rust. Never retries, follows redirects, or uses system proxies.
    pub async fn send(
        &self,
        session: &OidcSession,
        request: WorkbenchRequest,
        cancel: Cancellation,
    ) -> Result<WorkbenchResponse, OidcError> {
        if cancel.is_cancelled() {
            return Err(OidcError::Cancelled);
        }
        if session.isRevoked() {
            return Err(OidcError::SessionRevoked);
        }
        if !session.matchesClient(&self.client) || session.identity.clientId != workbenchClientId {
            return Err(OidcError::Forbidden);
        }
        let slot = session
            .workbench
            .as_ref()
            .ok_or(OidcError::Vault(VaultError::Missing))?;
        if slot.grant.audience != OidcAudience::CodaWorkbench
            || !hasWorkbenchScope(&slot.grant.scope)
        {
            return Err(OidcError::Forbidden);
        }
        if slot.grant.expiresAt <= jwt::nowUnixSecs()? {
            return Err(OidcError::TokenExpired);
        }

        let url = buildTargetUrl(&self.origin, &request.pathAndQuery)?;
        if !request.method.isWrite() && request.body.is_some() {
            return Err(OidcError::Invalid);
        }
        if let Some(body) = request.body.as_ref()
            && body.len() > maxRequestBodyBytes
        {
            return Err(OidcError::Vault(VaultError::TooLarge));
        }
        let extraHeaders = validateRequestHeaders(&request.headers)?;

        let dest = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(OidcError::Cancelled),
            res = self.client.connect(&url) => res?,
        };
        let vault = accessVaultFor(&session.identity, OidcAudience::CodaWorkbench)?;
        let token = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(OidcError::Cancelled),
            res = vault.loadAsync(&slot.handle, &self.client.issuer) => res?,
        };
        let authHeader = bearer(&token)?;

        let mut req = dest
            .client
            .request(request.method.toReqwest(), url)
            .header(AUTHORIZATION, authHeader)
            .header(ACCEPT_ENCODING, "identity");
        if request.method.isWrite() {
            let originVal = HeaderValue::from_str(&self.origin).map_err(|_| OidcError::Invalid)?;
            req = req.header(ORIGIN, originVal);
        }
        for (name, val) in extraHeaders {
            req = req.header(name, val);
        }
        if let Some(body) = request.body {
            req = req.body(body);
        }

        let reply = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(OidcError::Cancelled),
            res = tokio::time::timeout(headerTimeout, req.send()) => {
                res.map_err(|_| OidcError::Timeout)?
                    .map_err(|_| OidcError::Unavailable)?
            }
        };
        if !reply
            .remote_addr()
            .is_some_and(|peer| dest.addresses.contains(&peer))
            || reply.status().is_redirection()
        {
            return Err(OidcError::Forbidden);
        }

        let status = reply.status().as_u16();
        let headers = filterResponseHeaders(reply.headers(), &token)?;
        let done = matches!(request.method, WorkbenchMethod::Head);
        Ok(WorkbenchResponse {
            status,
            headers,
            response: reply,
            _dest: (!done).then_some(dest),
            cancel,
            token,
            echoTail: Zeroizing::new(Vec::new()),
            done,
        })
    }

    /// Sends one unauthenticated GET request to a public endpoint on this origin (such as `/api/meta`).
    /// Never attaches credentials, follows redirects, or reads beyond `maxBytes`.
    pub async fn getPublicBytes(
        &self,
        pathAndQuery: &str,
        maxBytes: usize,
        cancel: Cancellation,
    ) -> Result<(u16, Vec<u8>), OidcError> {
        if cancel.is_cancelled() {
            return Err(OidcError::Cancelled);
        }
        let url = buildTargetUrl(&self.origin, pathAndQuery)?;
        let dest = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(OidcError::Cancelled),
            res = self.client.connect(&url) => res?,
        };
        let req = dest
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .header(ACCEPT_ENCODING, "identity");
        let mut reply = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(OidcError::Cancelled),
            res = tokio::time::timeout(headerTimeout, req.send()) => {
                res.map_err(|_| OidcError::Timeout)?
                    .map_err(|_| OidcError::Unavailable)?
            }
        };
        if !reply
            .remote_addr()
            .is_some_and(|peer| dest.addresses.contains(&peer))
            || reply.status().is_redirection()
        {
            return Err(OidcError::Forbidden);
        }
        let status = reply.status().as_u16();
        let mut body = Vec::new();
        loop {
            let next = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(OidcError::Cancelled),
                res = tokio::time::timeout(headerTimeout, reply.chunk()) => {
                    res.map_err(|_| OidcError::Timeout)?
                        .map_err(|_| OidcError::Unavailable)?
                }
            };
            let Some(chunk) = next else {
                break;
            };
            if body.len().saturating_add(chunk.len()) > maxBytes {
                return Err(OidcError::Protocol);
            }
            body.extend_from_slice(&chunk);
        }
        Ok((status, body))
    }
}

/// Streaming response from a trusted workbench/relay call.
/// Holds an outbound connection slot while active; dropping, cancelling, or reaching EOF
/// aborts the stream and releases the slot immediately.
pub struct WorkbenchResponse {
    status: u16,
    headers: Vec<(String, String)>,
    response: reqwest::Response,
    _dest: Option<origin::Destination>,
    cancel: Cancellation,
    token: Zeroizing<Vec<u8>>,
    echoTail: Zeroizing<Vec<u8>>,
    done: bool,
}

impl fmt::Debug for WorkbenchResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkbenchResponse")
            .field("status", &self.status)
            .field("headerCount", &self.headers.len())
            .field("done", &self.done)
            .finish()
    }
}

impl WorkbenchResponse {
    fn finish(&mut self) {
        self.done = true;
        self._dest = None;
    }

    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Reads the next chunk from the response body (JSON, binary attachment, SSE, or NDJSON).
    /// Returns `Ok(None)` on EOF. Rejects raw Bearer token echoes across chunk boundaries.
    pub async fn nextChunk(&mut self) -> Result<Option<Vec<u8>>, OidcError> {
        if self.done {
            return Ok(None);
        }
        loop {
            if self.cancel.is_cancelled() {
                self.finish();
                return Err(OidcError::Cancelled);
            }
            let next = tokio::select! {
                biased;
                _ = self.cancel.cancelled() => {
                    self.finish();
                    return Err(OidcError::Cancelled);
                }
                res = tokio::time::timeout(streamIdleTimeout, self.response.chunk()) => res,
            };
            let chunk = match next {
                Ok(Ok(Some(bytes))) => bytes,
                Ok(Ok(None)) => {
                    self.finish();
                    return Ok(None);
                }
                Ok(Err(_)) => {
                    self.finish();
                    return Err(OidcError::Unavailable);
                }
                Err(_) => {
                    self.finish();
                    return Err(OidcError::Timeout);
                }
            };
            if chunk.is_empty() {
                continue;
            }
            if containsTokenAcrossChunks(&mut self.echoTail, &chunk, &self.token) {
                self.finish();
                return Err(OidcError::Forbidden);
            }
            return Ok(Some(chunk.to_vec()));
        }
    }
}

fn validateTargetOrigin(client: &ClientInner, targetOrigin: &str) -> Result<(), OidcError> {
    if origin::publicOrigin(targetOrigin) {
        return Ok(());
    }
    #[cfg(debug_assertions)]
    if client.localDev {
        let parsed = Url::parse(targetOrigin).map_err(|_| OidcError::Forbidden)?;
        let port = parsed
            .port()
            .filter(|&p| p >= 1024)
            .ok_or(OidcError::Forbidden)?;
        if parsed.scheme() == "http"
            && parsed.host() == Some(url::Host::Ipv4(std::net::Ipv4Addr::LOCALHOST))
            && targetOrigin == format!("http://127.0.0.1:{port}")
        {
            return Ok(());
        }
    }
    #[cfg(not(debug_assertions))]
    let _ = client;
    Err(OidcError::Forbidden)
}

fn hasWorkbenchScope(scope: &str) -> bool {
    scope.split_whitespace().any(|s| s == "coda.workbench")
}

fn buildTargetUrl(baseOrigin: &str, pathAndQuery: &str) -> Result<Url, OidcError> {
    if pathAndQuery.is_empty()
        || pathAndQuery.len() > maxPathBytes
        || !pathAndQuery.starts_with('/')
        || pathAndQuery.starts_with("//")
        || pathAndQuery
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || b == b'#' || b == b'\\')
    {
        return Err(OidcError::Invalid);
    }
    let full = format!("{baseOrigin}{pathAndQuery}");
    let url = Url::parse(&full).map_err(|_| OidcError::Invalid)?;
    if url.origin().ascii_serialization() != baseOrigin
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(OidcError::Forbidden);
    }
    Ok(url)
}

fn isForbiddenRequestHeader(lowerName: &str) -> bool {
    matches!(
        lowerName,
        "authorization"
            | "proxy-authorization"
            | "cookie"
            | "host"
            | "origin"
            | "referer"
            | "accept-encoding"
            | "content-length"
            | "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-connection"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "forwarded"
    ) || lowerName.starts_with("sec-fetch-")
        || lowerName.starts_with("x-relay-")
        || lowerName.starts_with("x-forwarded-")
}

fn validateRequestHeaders(
    headers: &[(String, String)],
) -> Result<Vec<(HeaderName, HeaderValue)>, OidcError> {
    if headers.len() > maxRequestHeaders {
        return Err(OidcError::Invalid);
    }
    let mut out = Vec::with_capacity(headers.len());
    for (rawName, rawVal) in headers {
        if rawName.is_empty() || rawName.len() > maxHeaderNameBytes {
            return Err(OidcError::Invalid);
        }
        if rawVal.len() > maxHeaderValueBytes
            || rawVal.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
        {
            return Err(OidcError::Invalid);
        }
        let name = HeaderName::from_bytes(rawName.as_bytes()).map_err(|_| OidcError::Invalid)?;
        if isForbiddenRequestHeader(name.as_str()) {
            return Err(OidcError::Forbidden);
        }
        let val = HeaderValue::from_str(rawVal).map_err(|_| OidcError::Invalid)?;
        out.push((name, val));
    }
    Ok(out)
}

fn filterResponseHeaders(
    rawHeaders: &HeaderMap,
    token: &[u8],
) -> Result<Vec<(String, String)>, OidcError> {
    let mut connectionTokens = HashSet::new();
    for val in rawHeaders.get_all("connection") {
        if let Ok(s) = val.to_str() {
            for part in s.split(',') {
                let t = part.trim().to_ascii_lowercase();
                if !t.is_empty() {
                    connectionTokens.insert(t);
                }
            }
        }
    }
    let mut out = Vec::new();
    for (name, val) in rawHeaders {
        if !token.is_empty() && memchr::memmem::find(val.as_bytes(), token).is_some() {
            return Err(OidcError::Forbidden);
        }
        let lower = name.as_str();
        if matches!(
            lower,
            "set-cookie"
                | "authorization"
                | "proxy-authenticate"
                | "proxy-authorization"
                | "connection"
                | "keep-alive"
                | "proxy-connection"
                | "te"
                | "trailer"
                | "transfer-encoding"
                | "upgrade"
        ) || connectionTokens.contains(lower)
        {
            continue;
        }
        if out.len() >= maxResponseHeaders {
            continue;
        }
        if val.len() <= maxResponseHeaderValueBytes
            && let Ok(text) = val.to_str()
        {
            out.push((lower.to_owned(), text.to_owned()));
        }
    }
    Ok(out)
}

fn containsTokenAcrossChunks(tail: &mut Zeroizing<Vec<u8>>, chunk: &[u8], token: &[u8]) -> bool {
    if token.is_empty() {
        return false;
    }
    if memchr::memmem::find(chunk, token).is_some() {
        return true;
    }
    let maxTail = token.len().saturating_sub(1);
    if maxTail == 0 {
        return false;
    }
    if !tail.is_empty() {
        let prefixLen = chunk.len().min(maxTail);
        let mut window = Zeroizing::new(Vec::with_capacity(tail.len() + prefixLen));
        window.extend_from_slice(tail);
        window.extend_from_slice(&chunk[..prefixLen]);
        if memchr::memmem::find(&window, token).is_some() {
            return true;
        }
    }
    if chunk.len() >= maxTail {
        tail.clear();
        tail.extend_from_slice(&chunk[chunk.len() - maxTail..]);
    } else {
        let keepFromOld = maxTail.saturating_sub(chunk.len());
        if tail.len() > keepFromOld {
            let dropCount = tail.len() - keepFromOld;
            tail.drain(..dropCount);
        }
        tail.extend_from_slice(chunk);
    }
    false
}
