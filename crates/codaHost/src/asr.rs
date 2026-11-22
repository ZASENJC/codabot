//! Trusted ASR (speech-to-text) capability gate and bridge (`HostCall::Asr`).
//!
//! `Invocation::new` leaves ASR disabled (always 403). Callers that want to expose
//! audio transcription attach an `AsrAttachment` (via `Invocation::withAsr` or
//! `Invocation::attachAsr`) with a trusted `AsrContext` and an `AsrBridge`
//! implementation (such as `BunAsrBridge`). Audio files are preflighted against
//! mounted `FsAttachment` roots before forwarding to Bun.
use crate::{
    failure, forbidden,
    fs::FsAttachment,
    service::{BoxFuture, fallbackCodeForStatus, sanitizeFailure},
};
use coda_contracts::{
    HostAsrInput, HostAsrOutput, HostCapabilities, HostFailure, HostId, ScopedPath,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot, watch};

// ACT: 單一 BunAsrBridge 並發在途上限預設 1；超過立即回 429 BUSY。
pub const maxPendingAsrCalls: usize = 1;
pub const defaultAsrTimeout: Duration = Duration::from_secs(600);
pub const maxAsrInputBytes: u64 = 100 * 1024 * 1024;
pub const maxAsrOutputTextBytes: usize = 2 * 1024 * 1024;

const maxAsrLangBytes: usize = 40;

const allowedAudioExtensions: &[&str] = &[
    "wav", "mp3", "m4a", "aac", "aif", "aiff", "caf", "flac", "ogg", "opus", "webm",
];

/// Trusted caller identity constructed by the host for a single ASR invocation.
/// Never derived from guest JS or `coda-plugin-host`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AsrContext {
    pub instanceId: String,
    pub pluginId: String,
    pub callId: String,
    pub workspaceId: Option<String>,
    pub isOwner: bool,
    pub restricted: bool,
}

/// Transport-agnostic async bridge used by `Invocation::call` to forward validated
/// `HostCall::Asr` requests to the Bun ASR runtime.
pub trait AsrBridge: Send + Sync {
    fn call<'a>(
        &'a self,
        context: &'a AsrContext,
        input: HostAsrInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>>;
}

/// Outbound frames emitted by `BunAsrBridge` over the private control channel to Bun.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum AsrWireOut {
    Call {
        requestId: String,
        context: Box<AsrContext>,
        input: ScopedPath,
        #[serde(skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
    },
    Cancel {
        requestId: String,
    },
}

/// Inbound reply frames delivered from Bun back to `BunAsrBridge::complete`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum AsrWireIn {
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
    outTx: Mutex<Option<mpsc::Sender<AsrWireOut>>>,
    closed: AtomicBool,
    nextSeq: AtomicU64,
    maxConcurrent: usize,
    timeout: Duration,
}

impl BridgeState {
    fn sendOut(&self, frame: AsrWireOut) -> Result<(), HostFailure> {
        let tx = {
            let guard = self.outTx.lock().unwrap_or_else(|e| e.into_inner());
            guard.clone()
        };
        let Some(tx) = tx else {
            return Err(failure(
                503,
                "SERVICE_UNAVAILABLE",
                "ASR bridge disconnected",
            ));
        };
        match tx.try_send(frame) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => {
                Err(failure(429, "BUSY", "ASR bridge queue is full"))
            }
            Err(mpsc::error::TrySendError::Closed(_)) => Err(failure(
                503,
                "SERVICE_UNAVAILABLE",
                "ASR bridge disconnected",
            )),
        }
    }

    fn sendCancelBestEffort(&self, requestId: String) {
        let tx = {
            let guard = self.outTx.lock().unwrap_or_else(|e| e.into_inner());
            guard.clone()
        };
        if let Some(tx) = tx {
            let _ = tx.try_send(AsrWireOut::Cancel { requestId });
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

/// Concrete `AsrBridge` forwarding validated calls to the Bun ASR runtime over a bounded
/// private control channel. Dropping an in-flight call future (or revoking the owning
/// `InstanceSession`) immediately removes the waiter and emits `AsrWireOut::Cancel`.
#[derive(Clone)]
pub struct BunAsrBridge {
    state: Arc<BridgeState>,
}

impl BunAsrBridge {
    pub fn channel(queueCapacity: usize) -> (Self, mpsc::Receiver<AsrWireOut>) {
        Self::channelWithLimits(queueCapacity, maxPendingAsrCalls, defaultAsrTimeout)
    }

    pub fn channelWithTimeout(
        queueCapacity: usize,
        timeout: Duration,
    ) -> (Self, mpsc::Receiver<AsrWireOut>) {
        Self::channelWithLimits(queueCapacity, maxPendingAsrCalls, timeout)
    }

    pub fn channelWithLimits(
        queueCapacity: usize,
        maxConcurrent: usize,
        timeout: Duration,
    ) -> (Self, mpsc::Receiver<AsrWireOut>) {
        let limit = maxConcurrent.max(1);
        let cap = queueCapacity.max(limit.saturating_mul(4).max(8));
        let (tx, rx) = mpsc::channel(cap);
        let state = Arc::new(BridgeState {
            pending: Mutex::new(HashMap::new()),
            outTx: Mutex::new(Some(tx)),
            closed: AtomicBool::new(false),
            nextSeq: AtomicU64::new(1),
            maxConcurrent: limit,
            timeout,
        });
        (Self { state }, rx)
    }

    pub fn complete(&self, frame: AsrWireIn) -> bool {
        let (requestId, outcome) = match frame {
            AsrWireIn::Ok { requestId, value } => (requestId, Ok(value)),
            AsrWireIn::Error {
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

    pub fn close(&self) {
        self.state.failAll(failure(
            503,
            "SERVICE_UNAVAILABLE",
            "ASR bridge disconnected",
        ));
    }
}

impl AsrBridge for BunAsrBridge {
    fn call<'a>(
        &'a self,
        context: &'a AsrContext,
        input: HostAsrInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        let state = self.state.clone();
        let context = context.clone();
        Box::pin(async move {
            if state.closed.load(Ordering::Acquire) {
                return Err(failure(
                    503,
                    "SERVICE_UNAVAILABLE",
                    "ASR bridge disconnected",
                ));
            }
            let seq = state.nextSeq.fetch_add(1, Ordering::Relaxed);
            let requestId = format!("asr-{seq}");
            let (tx, rx) = oneshot::channel();
            {
                let mut map = state.pending.lock().unwrap_or_else(|e| e.into_inner());
                if state.closed.load(Ordering::Acquire) {
                    return Err(failure(
                        503,
                        "SERVICE_UNAVAILABLE",
                        "ASR bridge disconnected",
                    ));
                }
                if map.len() >= state.maxConcurrent {
                    return Err(failure(429, "BUSY", "Too many concurrent ASR calls"));
                }
                map.insert(requestId.clone(), tx);
            }

            let mut guard = CancelGuard {
                state: state.clone(),
                requestId: requestId.clone(),
                completed: false,
            };

            let frame = AsrWireOut::Call {
                requestId,
                context: Box::new(context),
                input: input.input,
                lang: input.lang,
            };
            if let Err(err) = state.sendOut(frame) {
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
                        "ASR bridge disconnected",
                    ))
                }
                Err(_) => Err(failure(504, "TIMEOUT", "ASR call timed out")),
            }
        })
    }
}

/// Validates a simplified BCP-47 language tag (`^[a-zA-Z]{2,3}(?:-[a-zA-Z0-9]{2,8})*$`, 1–40 chars).
pub fn isValidAsrLang(lang: &str) -> bool {
    if lang.is_empty() || lang.len() > maxAsrLangBytes || !lang.is_ascii() {
        return false;
    }
    let mut parts = lang.split('-');
    let Some(primary) = parts.next() else {
        return false;
    };
    if !(2..=3).contains(&primary.len()) || !primary.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    for sub in parts {
        if !(2..=8).contains(&sub.len()) || !sub.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return false;
        }
    }
    true
}

fn isAllowedAudioPath(relative: &str) -> bool {
    if relative.is_empty() || relative.chars().any(char::is_control) {
        return false;
    }
    let fileName = match relative.rfind('/') {
        Some(idx) => &relative[idx + 1..],
        None => relative,
    };
    let Some(dot) = fileName.rfind('.') else {
        return false;
    };
    if dot == 0 || dot + 1 >= fileName.len() {
        return false;
    }
    let ext = &fileName[dot + 1..];
    allowedAudioExtensions
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(ext))
}

fn parseAsrOutput(value: Value) -> Result<Value, HostFailure> {
    let output: HostAsrOutput = serde_json::from_value(value)
        .map_err(|_| failure(502, "BAD_GATEWAY", "Invalid ASR response payload"))?;
    if output.text.len() > maxAsrOutputTextBytes {
        return Err(failure(
            502,
            "BAD_GATEWAY",
            "ASR transcription exceeds maximum text size",
        ));
    }
    serde_json::to_value(output)
        .map_err(|_| failure(500, "INTERNAL_ERROR", "Failed to serialize ASR output"))
}

/// Host attachment pairing a trusted `AsrContext`, capability gate, and `AsrBridge`.
pub struct AsrAttachment {
    context: AsrContext,
    bridge: Arc<dyn AsrBridge>,
    allowed: bool,
}

impl AsrAttachment {
    pub fn new(
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: AsrContext,
        bridge: Arc<dyn AsrBridge>,
    ) -> Self {
        let allowed = declared.asr == Some(true) && granted.asr == Some(true);
        Self {
            context,
            bridge,
            allowed,
        }
    }

    pub fn context(&self) -> &AsrContext {
        &self.context
    }

    pub fn isAllowed(&self) -> bool {
        self.allowed && !self.context.restricted
    }

    pub(crate) async fn execute(
        &self,
        fs: Option<&FsAttachment>,
        mut revokeRx: watch::Receiver<bool>,
        input: HostAsrInput,
    ) -> Result<Value, HostFailure> {
        let Some(fs) = fs else {
            return Err(forbidden());
        };
        if !self.isAllowed() || fs.isRestricted() {
            return Err(forbidden());
        }
        if let Some(ref lang) = input.lang
            && !isValidAsrLang(lang)
        {
            return Err(failure(400, "INVALID_INPUT", "Invalid ASR language tag"));
        }
        if !isAllowedAudioPath(input.input.relative.as_str()) {
            return Err(failure(
                400,
                "INVALID_INPUT",
                "Unsupported ASR audio file format",
            ));
        }
        let meta = fs.verifyReadableFile(&input.input).await?;
        if meta.size == 0 {
            return Err(failure(400, "INVALID_INPUT", "ASR audio file is empty"));
        }
        if meta.size > maxAsrInputBytes {
            return Err(failure(
                413,
                "EFBIG",
                "ASR audio file exceeds 100 MiB size limit",
            ));
        }
        if *revokeRx.borrow() {
            return Err(failure(
                409,
                "INSTANCE_REVOKED",
                "Plugin instance has been unloaded",
            ));
        }
        let callFut = self.bridge.call(&self.context, input);
        let rawValue = tokio::select! {
            biased;
            _ = revokeRx.wait_for(|revoked| *revoked) => {
                return Err(failure(
                    409,
                    "INSTANCE_REVOKED",
                    "Plugin instance has been unloaded",
                ));
            }
            result = callFut => result.map_err(sanitizeFailure)?,
        };
        parseAsrOutput(rawValue)
    }
}
