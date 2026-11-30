use super::{failure, forbidden, secret};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use coda_contracts::{
    HostCapabilitiesNetworkCredentialsItem, HostFailure, HostFetchCloseInput, HostFetchReadInput,
    HostFetchReadOutput, HostFetchStreamOutput, HostId, HttpMethod, HttpRequest,
    HttpRequestCredential, WireBytes,
};
use coda_core::{
    credentials::{CredentialHandle, PluginHttpMethod, ReadMethod, Vault, VaultStream},
    origin::ResolvePublicError,
};
use reqwest::{
    Client, Method, Url,
    header::{HeaderName, HeaderValue},
    redirect,
};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};
use tokio::{
    sync::{Mutex as AsyncMutex, Semaphore, SemaphorePermit, watch},
    time::timeout,
};

const maxBody: usize = 2 * 1024 * 1024;
const maxRequestBody: usize = 1024 * 1024;
const maxRequestBodyWireBytes: usize = maxRequestBody.div_ceil(3) * 4;
const maxStreamsPerInvocation: usize = 4;
const maxStreamReadBytes: usize = 64 * 1024;
const streamOpenTimeout: Duration = Duration::from_secs(20);
const streamReadTimeout: Duration = Duration::from_secs(30);
const maxHeaderValueBytes: usize = 4096;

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

static fetchSlots: Semaphore = Semaphore::const_new(8);
static streamSlots: Semaphore = Semaphore::const_new(16);

pub use coda_core::origin::{publicIp, publicName};

pub(crate) fn acquireFetchSlot() -> Result<SemaphorePermit<'static>, HostFailure> {
    fetchSlots
        .try_acquire()
        .map_err(|_| failure(429, "BUSY", "Too many fetches"))
}

fn acquireStreamSlot() -> Result<SemaphorePermit<'static>, HostFailure> {
    streamSlots
        .try_acquire()
        .map_err(|_| failure(429, "BUSY", "Too many open fetch streams"))
}

pub(crate) async fn resolvePublicAddresses(
    host: &str,
    port: u16,
    slot: SemaphorePermit<'static>,
) -> Result<(SemaphorePermit<'static>, Vec<SocketAddr>), HostFailure> {
    coda_core::origin::resolvePublicAddressesHolding(host, port, slot)
        .await
        .map_err(|err| match err {
            ResolvePublicError::Forbidden => forbidden(),
            ResolvePublicError::DohUnavailable(_) => failure(
                503,
                "DNS_UNAVAILABLE",
                "无法通过 DoH 解析真实公网地址，请检查网络或代理设置",
            ),
            ResolvePublicError::Unavailable(_) => upstream(),
        })
}

pub(crate) fn validOrigin(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| {
        url.scheme() == "https"
            && url.origin().ascii_serialization() == value
            && url.port() != Some(0)
            && url.host_str().is_some_and(publicName)
    })
}

pub(crate) fn upstream() -> HostFailure {
    failure(
        503,
        "UPSTREAM_UNAVAILABLE",
        "Service temporarily unavailable",
    )
}

pub(crate) fn randomHandleId() -> Result<HostId, HostFailure> {
    let mut bytes = [0u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| failure(503, "UNAVAILABLE", "Random source unavailable"))?;
    let encoded = URL_SAFE_NO_PAD.encode(bytes);
    HostId::try_from(encoded).map_err(|_| failure(500, "INTERNAL_ERROR", "Failed to build handle"))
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

fn sanitizeRequestHeaders(
    headers: &HashMap<String, String>,
) -> Result<HashMap<String, String>, HostFailure> {
    let mut safe = HashMap::new();
    for (name, value) in headers {
        if name.is_empty()
            || name.len() > 128
            || value.len() > maxHeaderValueBytes
            || hasForbiddenHeaderChars(name, false)
            || hasForbiddenHeaderChars(value, true)
        {
            return Err(failure(400, "INVALID_INPUT", "Invalid fetch header"));
        }
        let lower = name.to_ascii_lowercase();
        if forbiddenRequestHeaders.contains(&lower.as_str()) {
            return Err(failure(400, "INVALID_INPUT", "Forbidden fetch header"));
        }
        if lower == "content-type" && !isValidContentType(value) {
            return Err(failure(400, "INVALID_INPUT", "Invalid content-type header"));
        }
        if allowedRequestHeaders.contains(&lower.as_str()) {
            HeaderName::from_bytes(lower.as_bytes())
                .map_err(|_| failure(400, "INVALID_INPUT", "Invalid fetch header"))?;
            HeaderValue::from_str(value)
                .map_err(|_| failure(400, "INVALID_INPUT", "Invalid fetch header"))?;
            safe.insert(lower, value.clone());
        }
    }
    Ok(safe)
}

fn decodeRequestBody(body: Option<WireBytes>) -> Result<Option<Vec<u8>>, HostFailure> {
    let Some(wire) = body else {
        return Ok(None);
    };
    let raw = wire.as_str();
    if raw.len() > maxRequestBodyWireBytes {
        return Err(failure(
            413,
            "BODY_LIMIT",
            "Fetch request body exceeds limit",
        ));
    }
    let decoded = STANDARD
        .decode(raw)
        .map_err(|_| failure(400, "INVALID_INPUT", "Invalid base64 request body"))?;
    if decoded.len() > maxRequestBody {
        return Err(failure(
            413,
            "BODY_LIMIT",
            "Fetch request body exceeds limit",
        ));
    }
    Ok(Some(decoded))
}

fn collectSafeResponseHeaders(headers: &reqwest::header::HeaderMap) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for &name in &allowedResponseHeaders {
        if let Some(raw) = headers.get(name)
            && let Ok(text) = raw.to_str()
            && text.len() <= maxHeaderValueBytes
            && !hasForbiddenHeaderChars(text, true)
        {
            out.insert(name.to_owned(), text.to_owned());
        }
    }
    out
}

pub(super) async fn read(
    input: HttpRequest,
    origins: &HashSet<String>,
    extra: Option<&String>,
    readonlyOrigin: Option<&String>,
    allowedCredentials: &HashSet<HostCapabilitiesNetworkCredentialsItem>,
    vault: Option<&Vault>,
) -> Result<Value, HostFailure> {
    if let Some(credential) = input.credential {
        return match credential {
            HttpRequestCredential::Gateway => Err(forbidden()),
            HttpRequestCredential::PluginAccount(handleWire) => {
                if !allowedCredentials
                    .contains(&HostCapabilitiesNetworkCredentialsItem::PluginAccount)
                {
                    return Err(forbidden());
                }
                let Some(vault) = vault else {
                    return Err(forbidden());
                };
                let url = Url::parse(&input.url).map_err(|_| forbidden())?;
                let origin = url.origin().ascii_serialization();
                if !origins.contains(&origin)
                    || !url.username().is_empty()
                    || url.password().is_some()
                    || url.fragment().is_some()
                    || input.url.encode_utf16().count() > 8192
                {
                    return Err(forbidden());
                }
                let pluginMethod = match input.method {
                    HttpMethod::Get => PluginHttpMethod::Get,
                    HttpMethod::Head => PluginHttpMethod::Head,
                    HttpMethod::Post => PluginHttpMethod::Post,
                    _ => return Err(forbidden()),
                };
                if pluginMethod != PluginHttpMethod::Post && input.body.is_some() {
                    return Err(failure(
                        400,
                        "INVALID_INPUT",
                        "Request body is only allowed for POST",
                    ));
                }
                let requestBody = decodeRequestBody(input.body)?;
                let safeHeaders = sanitizeRequestHeaders(&input.headers)?;
                let handle = CredentialHandle::fromWire(handleWire.as_str())
                    .map_err(|_| failure(400, "INVALID_INPUT", "Invalid credential handle"))?;
                let result = vault
                    .fetchPlugin(
                        &handle,
                        &origin,
                        input.url.as_str(),
                        pluginMethod,
                        &safeHeaders,
                        requestBody.as_deref(),
                        maxBody,
                    )
                    .await
                    .map_err(secret::vaultFailure)?;
                if result.body.len() > maxBody {
                    return Err(failure(413, "BODY_LIMIT", "Fetch response exceeds limit"));
                }
                Ok(json!({
                    "status": result.status,
                    "headers": result.headers,
                    "body": STANDARD.encode(result.body),
                }))
            }
        };
    }

    let url = Url::parse(&input.url).map_err(|_| forbidden())?;
    let origin = url.origin().ascii_serialization();
    let staticOrCard = origins.contains(&origin) || extra == Some(&origin);
    let viaReadonly = !staticOrCard && readonlyOrigin == Some(&origin);
    if (!staticOrCard && !viaReadonly)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || input.url.encode_utf16().count() > 8192
    {
        return Err(forbidden());
    }
    let method = match input.method {
        HttpMethod::Get => Method::GET,
        HttpMethod::Head => Method::HEAD,
        HttpMethod::Post if !viaReadonly => Method::POST,
        _ => return Err(forbidden()),
    };
    if viaReadonly && input.body.is_some() {
        return Err(forbidden());
    }
    if method != Method::POST && input.body.is_some() {
        return Err(failure(
            400,
            "INVALID_INPUT",
            "Request body is only allowed for POST",
        ));
    }
    let requestBody = decodeRequestBody(input.body)?;
    let safeHeaders = sanitizeRequestHeaders(&input.headers)?;
    let slot = acquireFetchSlot()?;
    timeout(Duration::from_secs(20), async {
        let host = url.host_str().ok_or_else(forbidden)?;
        let port = url.port_or_known_default().ok_or_else(forbidden)?;
        let (_slot, addresses) = resolvePublicAddresses(host, port, slot).await?;
        // One fresh client: all candidate connections use these addresses; TLS/SNI still verify the hostname.
        let client = Client::builder()
            .no_proxy()
            .https_only(true)
            .redirect(redirect::Policy::none())
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .http1_only()
            .resolve_to_addrs(host, &addresses)
            .build()
            .map_err(|_| upstream())?;
        let mut request = client
            .request(method.clone(), url)
            .header("accept-encoding", "identity");
        for (name, value) in &safeHeaders {
            request = request.header(name.as_str(), value.as_str());
        }
        if let Some(payload) = requestBody {
            request = request.body(payload);
        }
        let mut response = request.send().await.map_err(|_| upstream())?;
        if !response
            .remote_addr()
            .is_some_and(|actual| addresses.contains(&actual))
        {
            return Err(forbidden());
        }
        if response.status().is_redirection() {
            return Err(failure(403, "REDIRECT_DENIED", "Redirects are not allowed"));
        }
        let mut body = Vec::new();
        if method != Method::HEAD {
            let tooLarge = || failure(413, "BODY_LIMIT", "Fetch response exceeds limit");
            if response
                .content_length()
                .is_some_and(|size| size > maxBody as u64)
            {
                return Err(tooLarge());
            }
            while let Some(chunk) = response.chunk().await.map_err(|_| upstream())? {
                if chunk.len() > maxBody - body.len() {
                    return Err(tooLarge());
                }
                body.extend_from_slice(&chunk);
            }
        }
        let headers = collectSafeResponseHeaders(response.headers());
        Ok(json!({
            "status": response.status().as_u16(),
            "headers": headers,
            "body": STANDARD.encode(body),
        }))
    })
    .await
    .map_err(|_| failure(504, "TIMEOUT", "Fetch timed out"))?
}

enum StreamBackend {
    Plain {
        response: Option<reqwest::Response>,
        pending: Vec<u8>,
        pendingOffset: usize,
        _slot: Option<SemaphorePermit<'static>>,
    },
    Vault {
        stream: VaultStream,
        _slot: Option<SemaphorePermit<'static>>,
    },
}

impl StreamBackend {
    async fn readNext(&mut self) -> Result<Option<Vec<u8>>, HostFailure> {
        match self {
            StreamBackend::Plain {
                response,
                pending,
                pendingOffset,
                _slot,
            } => loop {
                if *pendingOffset < pending.len() {
                    let available = pending.len() - *pendingOffset;
                    let take = available.min(maxStreamReadBytes);
                    let out = pending[*pendingOffset..*pendingOffset + take].to_vec();
                    *pendingOffset += take;
                    if *pendingOffset == pending.len() {
                        pending.clear();
                        *pendingOffset = 0;
                    }
                    return Ok(Some(out));
                }
                let Some(resp) = response.as_mut() else {
                    *_slot = None;
                    return Ok(None);
                };
                let next = timeout(streamReadTimeout, resp.chunk())
                    .await
                    .map_err(|_| failure(504, "TIMEOUT", "Fetch stream read timed out"))?
                    .map_err(|_| upstream())?;
                let Some(chunk) = next else {
                    *response = None;
                    *_slot = None;
                    return Ok(None);
                };
                if chunk.is_empty() {
                    continue;
                }
                if chunk.len() <= maxStreamReadBytes {
                    return Ok(Some(chunk.to_vec()));
                }
                let out = chunk[..maxStreamReadBytes].to_vec();
                pending.clear();
                pending.extend_from_slice(&chunk[maxStreamReadBytes..]);
                *pendingOffset = 0;
                return Ok(Some(out));
            },
            StreamBackend::Vault { stream, _slot } => {
                match stream.readChunk(maxStreamReadBytes).await {
                    Ok(Some(bytes)) => Ok(Some(bytes)),
                    Ok(None) => {
                        *_slot = None;
                        Ok(None)
                    }
                    Err(err) => {
                        *_slot = None;
                        Err(secret::vaultFailure(err))
                    }
                }
            }
        }
    }
}

struct StreamSlot {
    backend: Arc<AsyncMutex<Option<StreamBackend>>>,
    cancelTx: watch::Sender<bool>,
}

struct FetchStreamsState {
    revoked: bool,
    entries: HashMap<HostId, Arc<StreamSlot>>,
}

pub(crate) struct FetchStreams {
    state: StdMutex<FetchStreamsState>,
    cancelTx: watch::Sender<bool>,
}

impl FetchStreams {
    pub(crate) fn new() -> Self {
        let (cancelTx, _) = watch::channel(false);
        Self {
            state: StdMutex::new(FetchStreamsState {
                revoked: false,
                entries: HashMap::new(),
            }),
            cancelTx,
        }
    }

    pub(crate) fn closeAll(&self) {
        let drained = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.revoked = true;
            std::mem::take(&mut guard.entries)
        };
        let _ = self.cancelTx.send(true);
        for (_, slot) in drained {
            let _ = slot.cancelTx.send(true);
            if let Ok(mut guard) = slot.backend.try_lock() {
                *guard = None;
            }
        }
    }

    fn removeEntry(&self, id: &HostId) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.entries.remove(id);
    }

    pub(crate) async fn open(
        &self,
        input: HttpRequest,
        origins: &HashSet<String>,
        extra: Option<&String>,
        readonlyOrigin: Option<&String>,
        allowedCredentials: &HashSet<HostCapabilitiesNetworkCredentialsItem>,
        vault: Option<&Vault>,
    ) -> Result<Value, HostFailure> {
        {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.revoked {
                return Err(failure(
                    409,
                    "INSTANCE_REVOKED",
                    "Plugin instance has been unloaded",
                ));
            }
            if guard.entries.len() >= maxStreamsPerInvocation {
                return Err(failure(429, "BUSY", "Too many open fetch streams"));
            }
        }

        let safeHeaders = sanitizeRequestHeaders(&input.headers)?;
        let url = Url::parse(&input.url).map_err(|_| forbidden())?;
        let origin = url.origin().ascii_serialization();
        if url.scheme() != "https"
            || !validOrigin(&origin)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || input.url.encode_utf16().count() > 8192
            || input.body.is_some()
        {
            return Err(forbidden());
        }

        let (status, headers, backend) = match input.credential {
            Some(HttpRequestCredential::Gateway) => return Err(forbidden()),
            Some(HttpRequestCredential::PluginAccount(handleWire)) => {
                if !allowedCredentials
                    .contains(&HostCapabilitiesNetworkCredentialsItem::PluginAccount)
                {
                    return Err(forbidden());
                }
                let Some(vault) = vault else {
                    return Err(forbidden());
                };
                if !origins.contains(&origin) {
                    return Err(forbidden());
                }
                let readMethod = match input.method {
                    HttpMethod::Get => ReadMethod::Get,
                    HttpMethod::Head => ReadMethod::Head,
                    _ => return Err(forbidden()),
                };
                let handle = CredentialHandle::fromWire(handleWire.as_str())
                    .map_err(|_| failure(400, "INVALID_INPUT", "Invalid credential handle"))?;
                let streamSlot = acquireStreamSlot()?;
                let stream = vault
                    .fetchStream(
                        &handle,
                        &origin,
                        input.url.as_str(),
                        readMethod,
                        &safeHeaders,
                    )
                    .await
                    .map_err(secret::vaultFailure)?;
                let status = stream.status();
                let headers = stream.headers().clone();
                let keepSlot =
                    if (200..300).contains(&status) && matches!(readMethod, ReadMethod::Get) {
                        Some(streamSlot)
                    } else {
                        drop(streamSlot);
                        None
                    };
                (
                    status,
                    headers,
                    StreamBackend::Vault {
                        stream,
                        _slot: keepSlot,
                    },
                )
            }
            None => {
                if !origins.contains(&origin)
                    && extra != Some(&origin)
                    && readonlyOrigin != Some(&origin)
                {
                    return Err(forbidden());
                }
                let method = match input.method {
                    HttpMethod::Get => Method::GET,
                    HttpMethod::Head => Method::HEAD,
                    _ => return Err(forbidden()),
                };
                let streamSlot = acquireStreamSlot()?;
                timeout(streamOpenTimeout, async {
                    let host = url.host_str().ok_or_else(forbidden)?;
                    let port = url.port_or_known_default().ok_or_else(forbidden)?;
                    let dnsSlot = acquireFetchSlot()?;
                    let (_dnsSlot, addresses) = resolvePublicAddresses(host, port, dnsSlot).await?;
                    drop(_dnsSlot);
                    let client = Client::builder()
                        .no_proxy()
                        .https_only(true)
                        .redirect(redirect::Policy::none())
                        .no_gzip()
                        .no_brotli()
                        .no_deflate()
                        .no_zstd()
                        .http1_only()
                        .resolve_to_addrs(host, &addresses)
                        .build()
                        .map_err(|_| upstream())?;
                    let mut request = client
                        .request(method.clone(), url)
                        .header("accept-encoding", "identity");
                    for (name, value) in &safeHeaders {
                        request = request.header(name.as_str(), value.as_str());
                    }
                    let response = request.send().await.map_err(|_| upstream())?;
                    if !response
                        .remote_addr()
                        .is_some_and(|actual| addresses.contains(&actual))
                    {
                        return Err(forbidden());
                    }
                    if response.status().is_redirection() {
                        return Err(failure(403, "REDIRECT_DENIED", "Redirects are not allowed"));
                    }
                    let status = response.status().as_u16();
                    let headers = collectSafeResponseHeaders(response.headers());
                    let (respOpt, slotOpt) = if method == Method::HEAD {
                        drop(response);
                        drop(streamSlot);
                        (None, None)
                    } else {
                        (Some(response), Some(streamSlot))
                    };
                    Ok((
                        status,
                        headers,
                        StreamBackend::Plain {
                            response: respOpt,
                            pending: Vec::new(),
                            pendingOffset: 0,
                            _slot: slotOpt,
                        },
                    ))
                })
                .await
                .map_err(|_| failure(504, "TIMEOUT", "Fetch stream timed out"))??
            }
        };

        let streamId = randomHandleId()?;
        let (streamCancelTx, _) = watch::channel(false);
        let entry = Arc::new(StreamSlot {
            backend: Arc::new(AsyncMutex::new(Some(backend))),
            cancelTx: streamCancelTx,
        });
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.revoked {
                return Err(failure(
                    409,
                    "INSTANCE_REVOKED",
                    "Plugin instance has been unloaded",
                ));
            }
            if guard.entries.len() >= maxStreamsPerInvocation {
                return Err(failure(429, "BUSY", "Too many open fetch streams"));
            }
            guard.entries.insert(streamId.clone(), entry);
        }

        serde_json::to_value(HostFetchStreamOutput {
            headers,
            status: i64::from(status),
            stream: streamId,
        })
        .map_err(|_| {
            failure(
                500,
                "INTERNAL_ERROR",
                "Failed to serialize fetch stream output",
            )
        })
    }

    pub(crate) async fn read(&self, input: HostFetchReadInput) -> Result<Value, HostFailure> {
        let (entry, mut streamCancelRx, mut globalCancelRx) = {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.revoked {
                return Err(failure(
                    400,
                    "INVALID_INPUT",
                    "Unknown or closed fetch stream",
                ));
            }
            let Some(slot) = guard.entries.get(&input.stream).cloned() else {
                return Err(failure(
                    400,
                    "INVALID_INPUT",
                    "Unknown or closed fetch stream",
                ));
            };
            let streamRx = slot.cancelTx.subscribe();
            let globalRx = self.cancelTx.subscribe();
            (slot, streamRx, globalRx)
        };

        let mut backendGuard = entry.backend.lock().await;
        if *streamCancelRx.borrow() || *globalCancelRx.borrow() || backendGuard.is_none() {
            *backendGuard = None;
            self.removeEntry(&input.stream);
            return Err(failure(
                400,
                "INVALID_INPUT",
                "Unknown or closed fetch stream",
            ));
        }

        let outcome = {
            let backend = backendGuard.as_mut().expect("checked is_some");
            tokio::select! {
                biased;
                _ = globalCancelRx.changed() => Err(failure(400, "INVALID_INPUT", "Fetch stream closed")),
                _ = streamCancelRx.changed() => Err(failure(400, "INVALID_INPUT", "Fetch stream closed")),
                result = backend.readNext() => result,
            }
        };

        match outcome {
            Ok(Some(bytes)) => {
                let encoded = STANDARD.encode(bytes);
                let data = WireBytes::try_from(encoded)
                    .map_err(|_| failure(500, "INTERNAL_ERROR", "Failed to encode stream chunk"))?;
                serde_json::to_value(HostFetchReadOutput { data, end: false }).map_err(|_| {
                    failure(
                        500,
                        "INTERNAL_ERROR",
                        "Failed to serialize fetch read output",
                    )
                })
            }
            Ok(None) => {
                *backendGuard = None;
                self.removeEntry(&input.stream);
                let data = WireBytes::try_from("")
                    .map_err(|_| failure(500, "INTERNAL_ERROR", "Failed to encode empty chunk"))?;
                serde_json::to_value(HostFetchReadOutput { data, end: true }).map_err(|_| {
                    failure(
                        500,
                        "INTERNAL_ERROR",
                        "Failed to serialize fetch read output",
                    )
                })
            }
            Err(err) => {
                *backendGuard = None;
                self.removeEntry(&input.stream);
                Err(err)
            }
        }
    }

    pub(crate) async fn close(&self, input: HostFetchCloseInput) -> Result<Value, HostFailure> {
        let removed = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.entries.remove(&input.stream)
        };
        let Some(entry) = removed else {
            return Err(failure(
                400,
                "INVALID_INPUT",
                "Unknown or closed fetch stream",
            ));
        };
        let _ = entry.cancelTx.send(true);
        if let Ok(mut guard) = entry.backend.try_lock() {
            *guard = None;
        }
        Ok(Value::Null)
    }
}
