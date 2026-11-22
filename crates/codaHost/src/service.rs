//! Trusted service dispatch bridge (`HostCall::Service`) and failure sanitization.
//!
//! `Invocation::new` leaves services disabled (always 403). Callers that want to expose
//! host services construct an `Invocation::withServices` with a trusted `ServiceContext`
//! and a `ServiceBridge` implementation (such as `BunServiceBridge`).
use crate::{failure, forbidden};
use coda_contracts::{
    HostCapabilitiesServicesItem, HostFailure, HostId, HostServiceInput, HostServiceInputService,
    JsonValue,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

// ACT: 單一 BunServiceBridge 並發在途服務呼叫上限 64；超過立即回 429 BUSY。
pub const maxPendingServiceCalls: usize = 64;
pub const defaultServiceTimeout: Duration = Duration::from_secs(110);
const maxErrorMessageBytes: usize = 512;

/// Trusted caller identity constructed by the host (A/D) for a single tool invocation.
/// Never derived from guest JS or `coda-plugin-host`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceContext {
    pub instanceId: String,
    pub pluginId: String,
    pub callId: String,
    pub workspaceId: Option<String>,
    pub codaId: Option<String>,
    pub isOwner: bool,
    pub restricted: bool,
    pub accountScope: Option<String>,
}

/// Transport-agnostic async bridge used by `Invocation::call` to forward approved
/// `HostCall::Service` requests to Bun's `createServiceRouter`.
///
/// Implementors MUST handle cancellation on `Future` drop (when `Dispatcher` aborts a call)
/// by propagating cancellation downstream and discarding any late response.
pub trait ServiceBridge: Send + Sync {
    fn call<'a>(
        &'a self,
        context: &'a ServiceContext,
        input: HostServiceInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>>;
}

pub(crate) fn serviceFromCapability(item: HostCapabilitiesServicesItem) -> HostServiceInputService {
    match item {
        HostCapabilitiesServicesItem::Assets => HostServiceInputService::Assets,
        HostCapabilitiesServicesItem::Skills => HostServiceInputService::Skills,
        HostCapabilitiesServicesItem::Canvas => HostServiceInputService::Canvas,
        HostCapabilitiesServicesItem::Question => HostServiceInputService::Question,
        HostCapabilitiesServicesItem::Media => HostServiceInputService::Media,
        HostCapabilitiesServicesItem::PluginBuilder => HostServiceInputService::PluginBuilder,
        HostCapabilitiesServicesItem::ModelCatalog => HostServiceInputService::ModelCatalog,
        HostCapabilitiesServicesItem::MailboxDelivery => HostServiceInputService::MailboxDelivery,
        HostCapabilitiesServicesItem::CompanionWindow => HostServiceInputService::CompanionWindow,
        HostCapabilitiesServicesItem::Search => HostServiceInputService::Search,
    }
}

pub(crate) fn intersectServices(
    declared: &[HostCapabilitiesServicesItem],
    granted: &[HostCapabilitiesServicesItem],
) -> HashSet<HostServiceInputService> {
    let approved: HashSet<HostCapabilitiesServicesItem> = granted.iter().copied().collect();
    declared
        .iter()
        .copied()
        .filter(|item| approved.contains(item))
        .map(serviceFromCapability)
        .collect()
}

/// Action allowlist mirrored 1:1 with `packages/host/src/services.ts`.
/// Unlisted actions are rejected with 403 before reaching the Bun sidecar.
pub fn isAllowedServiceAction(service: HostServiceInputService, action: &str) -> bool {
    let allowed: &[&str] = match service {
        HostServiceInputService::Assets => &[
            "list", "read", "create", "update", "mkdir", "move", "delete", "import",
        ],
        HostServiceInputService::Skills => &["list", "read", "create", "update"],
        HostServiceInputService::Canvas => &[
            "getCanvas",
            "findCanvasNodes",
            "getCanvasNodes",
            "getCanvasEdges",
            "getNodeTools",
            "addCanvas",
            "switchCanvas",
            "renameCanvas",
            "addNode",
            "deleteNodes",
            "moveNodes",
            "renameNodes",
            "connectNodes",
            "deleteEdges",
            "selectNodes",
            "arrangeCanvas",
            "fitCanvas",
            "nodeTools",
        ],
        HostServiceInputService::Question => &["ask"],
        HostServiceInputService::Media => &[
            "listModels",
            "getStatus",
            "generateImage",
            "generateVideo",
            "generateAudio",
            "generateMusic",
            "getMusicStatus",
            "recoverMusic",
            "stopMusic",
            "musicConnectionStatus",
            "musicWorks",
            "musicUploadCreate",
            "musicUploadContent",
            "musicUploadStatus",
            "musicUploadRemove",
            "musicBilibiliResolve",
            "musicBilibiliExtract",
        ],
        HostServiceInputService::PluginBuilder => &["inspect", "build", "install"],
        HostServiceInputService::ModelCatalog => &["list"],
        HostServiceInputService::MailboxDelivery => &["deliver"],
        HostServiceInputService::Search => &["query"],
        HostServiceInputService::CompanionWindow => {
            &["open", "close", "sync", "status", "loadState", "saveState"]
        }
    };
    allowed.contains(&action)
}

fn defaultMessageForStatus(status: i64) -> &'static str {
    match status {
        400 => "Invalid service input",
        403 => "Service call forbidden",
        404 => "Requested resource not found",
        409 => "Service call conflict or cancelled",
        429 => "Service bridge busy",
        503 => "Service temporarily unavailable",
        504 => "Service call timed out",
        _ => "Service request failed",
    }
}

fn isWordChar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn isPathDelimiter(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\''
                | ','
                | ';'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | '，'
                | '。'
                | '；'
                | '：'
                | '「'
                | '」'
                | '『'
                | '』'
                | '（'
                | '）'
        )
}

fn isTokenChar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+' | b'/' | b'=' | b'~')
}

fn matchBearerOrBasic(s: &str) -> Option<(&'static str, usize)> {
    let bytes = s.as_bytes();
    let (label, prefixLen) = if bytes.len() >= 7 && bytes[..6].eq_ignore_ascii_case(b"bearer") {
        ("Bearer", 6)
    } else if bytes.len() >= 6 && bytes[..5].eq_ignore_ascii_case(b"basic") {
        ("Basic", 5)
    } else {
        return None;
    };
    if !bytes[prefixLen].is_ascii_whitespace() {
        return None;
    }
    let mut i = prefixLen;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let tokenStart = i;
    let tokenLen = s[tokenStart..]
        .char_indices()
        .find(|&(_, c)| isPathDelimiter(c) || !c.is_ascii())
        .map(|(idx, _)| idx)
        .unwrap_or(s.len() - tokenStart);
    if tokenLen > 0 {
        Some((label, tokenStart + tokenLen))
    } else {
        None
    }
}

fn matchSecretSpan(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if let Some(rest) = s.strip_prefix("sk-") {
        let count = rest
            .bytes()
            .take_while(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            .count();
        if count >= 8 {
            return Some(3 + count);
        }
    }
    if let Some(rest) = s.strip_prefix("ghp_") {
        let count = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
        if count >= 10 {
            return Some(4 + count);
        }
    }
    if s.starts_with("xoxb-") || s.starts_with("xoxp-") {
        let count = bytes[5..]
            .iter()
            .take_while(|&&b| b.is_ascii_alphanumeric() || b == b'-')
            .count();
        if count >= 10 {
            return Some(5 + count);
        }
    }
    if s.starts_with("eyJ") {
        let len = bytes.iter().take_while(|&&b| isTokenChar(b)).count();
        let candidate = &s[..len];
        if len >= 24 && candidate.matches('.').count() == 2 {
            return Some(len);
        }
    }
    None
}

fn matchAbsolutePathSpan(s: &str, prevChar: Option<char>) -> Option<usize> {
    const posixRoots: &[&str] = &[
        "/Users/",
        "/home/",
        "/Volumes/",
        "/var/",
        "/private/",
        "/opt/",
        "/etc/",
        "/tmp/",
    ];
    let isPosix = posixRoots.iter().any(|root| s.starts_with(root))
        && !prevChar
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'));
    let bytes = s.as_bytes();
    let isWindows = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
        && !prevChar.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    if !isPosix && !isWindows {
        return None;
    }
    let end = s
        .char_indices()
        .find(|&(_, c)| isPathDelimiter(c))
        .map(|(idx, _)| idx)
        .unwrap_or(s.len());
    if end >= 3 { Some(end) } else { None }
}

fn redactSensitiveTokens(raw: &str) -> String {
    // 僅保留首行有效敘述，剝離 stack trace 與多行內部細節。
    let firstLine = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let lowered = firstLine.to_ascii_lowercase();
    if lowered.contains("panicked at")
        || lowered.contains("stack backtrace")
        || lowered.contains("begin private key")
        || lowered.contains("begin rsa private key")
        || lowered.contains("begin ec private key")
        || lowered.contains("authorization:")
        || lowered.contains("x-api-key")
        || lowered.contains("cookie:")
        || lowered.contains("set-cookie:")
    {
        return String::new();
    }

    let mut out = String::with_capacity(firstLine.len());
    let mut i = 0;
    let mut prevChar: Option<char> = None;
    let bytes = firstLine.as_bytes();
    while i < firstLine.len() {
        let rest = &firstLine[i..];
        let boundaryBefore = i == 0 || !isWordChar(bytes[i - 1]);
        if boundaryBefore && let Some((label, span)) = matchBearerOrBasic(rest) {
            out.push_str(label);
            out.push_str(" [REDACTED]");
            i += span;
            prevChar = Some(']');
            continue;
        }
        if boundaryBefore && let Some(span) = matchSecretSpan(rest) {
            out.push_str("[REDACTED]");
            i += span;
            prevChar = Some(']');
            continue;
        }
        if let Some(span) = matchAbsolutePathSpan(rest, prevChar) {
            out.push_str("[PATH]");
            i += span;
            prevChar = Some(']');
            continue;
        }
        let ch = rest.chars().next().expect("non-empty slice");
        out.push(ch);
        i += ch.len_utf8();
        prevChar = Some(ch);
    }
    out
}

fn truncateUtf8(input: &str, maxBytes: usize) -> String {
    if input.len() <= maxBytes {
        return input.to_owned();
    }
    let mut end = maxBytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input[..end].to_owned()
}

pub(crate) fn fallbackCodeForStatus(status: i64) -> HostId {
    let fallback = match status {
        400 => "INVALID_INPUT",
        403 => "FORBIDDEN",
        404 => "NOT_FOUND",
        409 => "CONFLICT",
        413 => "FRAME_LIMIT",
        429 => "BUSY",
        503 => "SERVICE_UNAVAILABLE",
        504 => "TIMEOUT",
        _ => "UPSTREAM_ERROR",
    };
    HostId::try_from(fallback).expect("static host code")
}

fn sanitizeCode(code: HostId, status: i64) -> HostId {
    let raw = code.as_str().trim();
    if !raw.is_empty()
        && raw.encode_utf16().count() <= 256
        && !raw.chars().any(char::is_control)
        && let Ok(valid) = HostId::try_from(raw)
    {
        return valid;
    }
    fallbackCodeForStatus(status)
}

/// Normalizes and sanitizes any `HostFailure` returned by a `ServiceBridge` before it reaches JS.
pub fn sanitizeFailure(err: HostFailure) -> HostFailure {
    let status = if (400..=599).contains(&err.status) {
        err.status
    } else {
        502
    };
    let code = sanitizeCode(err.code, status);
    let cleaned = redactSensitiveTokens(&err.message);
    let message = if cleaned.is_empty() {
        defaultMessageForStatus(status).to_owned()
    } else {
        truncateUtf8(&cleaned, maxErrorMessageBytes)
    };
    HostFailure {
        status,
        code,
        message,
    }
}

pub(crate) fn validateServiceInput(
    allowed: &HashSet<HostServiceInputService>,
    context: &ServiceContext,
    input: &HostServiceInput,
) -> Result<(), HostFailure> {
    if context.restricted {
        return Err(forbidden());
    }
    if input.action.as_str().encode_utf16().count() > 256 {
        return Err(failure(400, "INVALID_INPUT", "Invalid service action"));
    }
    if !allowed.contains(&input.service)
        || !isAllowedServiceAction(input.service, input.action.as_str())
    {
        return Err(forbidden());
    }
    Ok(())
}

/// Outbound frames sent from Rust `BunServiceBridge` to the trusted Bun sidecar.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum ServiceWireOut {
    Call {
        requestId: String,
        context: Box<ServiceContext>,
        service: HostServiceInputService,
        action: HostId,
        args: HashMap<String, JsonValue>,
    },
    Cancel {
        requestId: String,
    },
}

/// Inbound frames received by Rust `BunServiceBridge` from the trusted Bun sidecar.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum ServiceWireIn {
    Ok {
        requestId: String,
        value: Value,
    },
    Error {
        requestId: String,
        status: i64,
        code: String,
        message: String,
    },
}

type PendingResult = Result<Value, HostFailure>;

struct BridgeState {
    pending: Mutex<HashMap<String, oneshot::Sender<PendingResult>>>,
    outTx: Mutex<Option<mpsc::Sender<ServiceWireOut>>>,
    closed: AtomicBool,
    nextSeq: AtomicU64,
    timeout: Duration,
}

impl BridgeState {
    fn sendOut(&self, frame: ServiceWireOut) -> Result<(), HostFailure> {
        let tx = {
            let guard = self.outTx.lock().unwrap_or_else(|e| e.into_inner());
            guard.clone()
        };
        let Some(tx) = tx else {
            return Err(failure(
                503,
                "SERVICE_UNAVAILABLE",
                "Service bridge disconnected",
            ));
        };
        match tx.try_send(frame) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => {
                Err(failure(429, "BUSY", "Service bridge queue is full"))
            }
            Err(mpsc::error::TrySendError::Closed(_)) => Err(failure(
                503,
                "SERVICE_UNAVAILABLE",
                "Service bridge disconnected",
            )),
        }
    }

    fn sendCancelBestEffort(&self, requestId: String) {
        let tx = {
            let guard = self.outTx.lock().unwrap_or_else(|e| e.into_inner());
            guard.clone()
        };
        if let Some(tx) = tx {
            let _ = tx.try_send(ServiceWireOut::Cancel { requestId });
        }
    }

    fn failAll(&self, err: HostFailure) {
        self.closed.store(true, Ordering::Release);
        {
            let mut txGuard = self.outTx.lock().unwrap_or_else(|e| e.into_inner());
            *txGuard = None;
        }
        let waiters: Vec<oneshot::Sender<PendingResult>> = {
            let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            map.drain().map(|(_, tx)| tx).collect()
        };
        for tx in waiters {
            let _ = tx.send(Err(err.clone()));
        }
    }
}

struct CancelGuard {
    state: Arc<BridgeState>,
    requestId: String,
    completed: bool,
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        let removed = {
            let mut map = self.state.pending.lock().unwrap_or_else(|e| e.into_inner());
            map.remove(&self.requestId).is_some()
        };
        if removed {
            self.state.sendCancelBestEffort(self.requestId.clone());
        }
    }
}

/// Concrete `ServiceBridge` forwarding calls to Bun's `createServiceRouter` over a bounded
/// private control channel. Dropping an in-flight call future immediately removes the waiter
/// and emits `ServiceWireOut::Cancel` so Bun aborts the `AbortController` and late replies are dropped.
#[derive(Clone)]
pub struct BunServiceBridge {
    state: Arc<BridgeState>,
}

impl BunServiceBridge {
    /// Creates a `(BunServiceBridge, mpsc::Receiver<ServiceWireOut>)` pair.
    /// The transport layer reads `ServiceWireOut` from the receiver and feeds replies via `complete()`.
    pub fn channel(queueCapacity: usize) -> (Self, mpsc::Receiver<ServiceWireOut>) {
        Self::channelWithTimeout(queueCapacity, defaultServiceTimeout)
    }

    pub fn channelWithTimeout(
        queueCapacity: usize,
        timeout: Duration,
    ) -> (Self, mpsc::Receiver<ServiceWireOut>) {
        // 至少保留 2 × maxPendingServiceCalls 容量，確保滿載在途呼叫時 Cancel 幀仍可非阻塞送達。
        let cap = queueCapacity.max(maxPendingServiceCalls * 2);
        let (tx, rx) = mpsc::channel(cap);
        let state = Arc::new(BridgeState {
            pending: Mutex::new(HashMap::new()),
            outTx: Mutex::new(Some(tx)),
            closed: AtomicBool::new(false),
            nextSeq: AtomicU64::new(1),
            timeout,
        });
        (Self { state }, rx)
    }

    /// Delivers a reply frame received from Bun. Late replies for cancelled/timed-out requests
    /// are silently discarded and return `false`.
    pub fn complete(&self, frame: ServiceWireIn) -> bool {
        let (requestId, outcome) = match frame {
            ServiceWireIn::Ok { requestId, value } => (requestId, Ok(value)),
            ServiceWireIn::Error {
                requestId,
                status,
                code,
                message,
            } => {
                let normalizedStatus = if (400..=599).contains(&status) {
                    status
                } else {
                    502
                };
                let rawCode = HostId::try_from(code.trim())
                    .unwrap_or_else(|_| fallbackCodeForStatus(normalizedStatus));
                let err = sanitizeFailure(HostFailure {
                    status: normalizedStatus,
                    code: rawCode,
                    message,
                });
                (requestId, Err(err))
            }
        };
        let waiter = {
            let mut map = self.state.pending.lock().unwrap_or_else(|e| e.into_inner());
            map.remove(&requestId)
        };
        match waiter {
            Some(tx) => tx.send(outcome).is_ok(),
            None => false,
        }
    }

    pub fn pendingCount(&self) -> usize {
        self.state
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    /// Closes the bridge (e.g. when the Bun sidecar exits) and fails all in-flight calls with 503.
    pub fn close(&self) {
        self.state.failAll(failure(
            503,
            "SERVICE_UNAVAILABLE",
            "Service bridge disconnected",
        ));
    }
}

impl ServiceBridge for BunServiceBridge {
    fn call<'a>(
        &'a self,
        context: &'a ServiceContext,
        input: HostServiceInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        let state = self.state.clone();
        let context = context.clone();
        Box::pin(async move {
            if state.closed.load(Ordering::Acquire) {
                return Err(failure(
                    503,
                    "SERVICE_UNAVAILABLE",
                    "Service bridge disconnected",
                ));
            }
            let seq = state.nextSeq.fetch_add(1, Ordering::Relaxed);
            let requestId = format!("svc-{seq}");
            let (tx, rx) = oneshot::channel();
            {
                let mut map = state.pending.lock().unwrap_or_else(|e| e.into_inner());
                if state.closed.load(Ordering::Acquire) {
                    return Err(failure(
                        503,
                        "SERVICE_UNAVAILABLE",
                        "Service bridge disconnected",
                    ));
                }
                if map.len() >= maxPendingServiceCalls {
                    return Err(failure(429, "BUSY", "Too many concurrent service calls"));
                }
                map.insert(requestId.clone(), tx);
            }

            let mut guard = CancelGuard {
                state: state.clone(),
                requestId: requestId.clone(),
                completed: false,
            };

            let frame = ServiceWireOut::Call {
                requestId,
                context: Box::new(context),
                service: input.service,
                action: input.action,
                args: input.args,
            };
            if let Err(err) = state.sendOut(frame) {
                // 尚未送出給 Bun，直接移除 waiter 而不發無意義的 Cancel 幀。
                let mut map = state.pending.lock().unwrap_or_else(|e| e.into_inner());
                map.remove(&guard.requestId);
                guard.completed = true;
                return Err(err);
            }

            match tokio::time::timeout(state.timeout, rx).await {
                Ok(Ok(result)) => {
                    guard.completed = true;
                    result.map_err(sanitizeFailure)
                }
                Ok(Err(_)) => {
                    guard.completed = true;
                    Err(failure(
                        503,
                        "SERVICE_UNAVAILABLE",
                        "Service bridge disconnected",
                    ))
                }
                Err(_) => {
                    // guard drop 時會移除 waiter 並主動送出 Cancel 幀通知 Bun 中止。
                    Err(failure(504, "TIMEOUT", "Service call timed out"))
                }
            }
        })
    }
}
