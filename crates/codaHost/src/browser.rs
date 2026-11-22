//! Trusted browser capability bridge (`HostCall::Browser`).
//!
//! `Invocation::new` leaves browser access disabled (always 403). Callers that want to expose
//! host browser actions construct an `Invocation::withBrowser` (or attach via `attachBrowser`)
//! with a trusted `BrowserContext` and a `BrowserBridge` implementation (such as `BunBrowserBridge`).
//! Host-only settings (`executablePath`, `allowPrivateNetwork`) are strictly owned by the host
//! sidecar and are rejected if passed in guest `args`.
use crate::{
    failure, forbidden,
    service::{BoxFuture, fallbackCodeForStatus, sanitizeFailure},
};
use coda_contracts::{
    HostBrowserInput, HostBrowserInputAction, HostCapabilitiesBrowserItem, HostFailure, HostId,
    JsonValue,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

// ACT: 單一 BunBrowserBridge 並發在途瀏覽器呼叫上限 16；超過立即回 429 BUSY。
pub const maxPendingBrowserCalls: usize = 16;
pub const defaultBrowserTimeout: Duration = Duration::from_secs(40);
// 截圖序列化上限低於 3 MiB maxWire，保留充足餘裕避免撐爆控制通道。
pub const maxBrowserScreenshotWireBytes: usize = 2_306_867;

const forbiddenGuestArgKeys: &[&str] = &["executablePath", "allowPrivateNetwork"];

/// Trusted caller identity constructed by the host for a single browser tool invocation.
/// Never derived from guest JS or `coda-plugin-host`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserContext {
    pub instanceId: String,
    pub pluginId: String,
    pub callId: String,
    pub workspaceId: Option<String>,
    pub ownerSessionId: String,
    pub isOwner: bool,
    pub restricted: bool,
    pub mobile: bool,
}

/// Transport-agnostic async bridge used by `Invocation::call` to forward approved
/// `HostCall::Browser` requests to the Bun desktop browser runtime.
pub trait BrowserBridge: Send + Sync {
    fn call<'a>(
        &'a self,
        context: &'a BrowserContext,
        input: HostBrowserInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>>;
}

pub(crate) fn actionFromCapability(item: HostCapabilitiesBrowserItem) -> HostBrowserInputAction {
    match item {
        HostCapabilitiesBrowserItem::Open => HostBrowserInputAction::Open,
        HostCapabilitiesBrowserItem::Navigate => HostBrowserInputAction::Navigate,
        HostCapabilitiesBrowserItem::Snapshot => HostBrowserInputAction::Snapshot,
        HostCapabilitiesBrowserItem::Read => HostBrowserInputAction::Read,
        HostCapabilitiesBrowserItem::Click => HostBrowserInputAction::Click,
        HostCapabilitiesBrowserItem::Hover => HostBrowserInputAction::Hover,
        HostCapabilitiesBrowserItem::Type => HostBrowserInputAction::Type,
        HostCapabilitiesBrowserItem::PressKey => HostBrowserInputAction::PressKey,
        HostCapabilitiesBrowserItem::Scroll => HostBrowserInputAction::Scroll,
        HostCapabilitiesBrowserItem::Screenshot => HostBrowserInputAction::Screenshot,
        HostCapabilitiesBrowserItem::Tabs => HostBrowserInputAction::Tabs,
        HostCapabilitiesBrowserItem::NewTab => HostBrowserInputAction::NewTab,
        HostCapabilitiesBrowserItem::SelectTab => HostBrowserInputAction::SelectTab,
        HostCapabilitiesBrowserItem::CloseTab => HostBrowserInputAction::CloseTab,
        HostCapabilitiesBrowserItem::Close => HostBrowserInputAction::Close,
    }
}

pub(crate) fn intersectBrowserActions(
    declared: &[HostCapabilitiesBrowserItem],
    granted: &[HostCapabilitiesBrowserItem],
) -> HashSet<HostBrowserInputAction> {
    let approved: HashSet<HostCapabilitiesBrowserItem> = granted.iter().copied().collect();
    declared
        .iter()
        .copied()
        .filter(|item| approved.contains(item))
        .map(actionFromCapability)
        .collect()
}

pub(crate) fn validateBrowserInput(
    allowedActions: &HashSet<HostBrowserInputAction>,
    context: &BrowserContext,
    input: &HostBrowserInput,
) -> Result<(), HostFailure> {
    if context.restricted || context.mobile || !allowedActions.contains(&input.action) {
        return Err(forbidden());
    }
    if context.ownerSessionId.trim().is_empty() {
        return Err(failure(
            400,
            "INVALID_INPUT",
            "Browser invocation missing ownerSessionId",
        ));
    }
    for key in forbiddenGuestArgKeys {
        if input.args.contains_key(*key) {
            return Err(failure(
                400,
                "INVALID_INPUT",
                "Host-managed browser settings cannot be overridden by plugin arguments",
            ));
        }
    }
    Ok(())
}

pub(crate) fn checkScreenshotWireSize(
    action: HostBrowserInputAction,
    value: &Value,
) -> Result<(), HostFailure> {
    if action != HostBrowserInputAction::Screenshot {
        return Ok(());
    }
    let encodedLen = serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX);
    if encodedLen > maxBrowserScreenshotWireBytes {
        return Err(failure(
            413,
            "FRAME_LIMIT",
            "Browser screenshot exceeds wire size limit",
        ));
    }
    Ok(())
}

/// Outbound frames emitted by `BunBrowserBridge` over the private control channel to Bun.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum BrowserWireOut {
    Call {
        requestId: String,
        context: Box<BrowserContext>,
        action: HostBrowserInputAction,
        #[serde(skip_serializing_if = "Option::is_none")]
        session: Option<HostId>,
        args: HashMap<String, JsonValue>,
    },
    Cancel {
        requestId: String,
    },
}

/// Inbound reply frames delivered from Bun back to `BunBrowserBridge::complete`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum BrowserWireIn {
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
    outTx: Mutex<Option<mpsc::Sender<BrowserWireOut>>>,
    closed: AtomicBool,
    nextSeq: AtomicU64,
    timeout: Duration,
}

impl BridgeState {
    fn sendOut(&self, frame: BrowserWireOut) -> Result<(), HostFailure> {
        let tx = {
            let guard = self.outTx.lock().unwrap_or_else(|e| e.into_inner());
            guard.clone()
        };
        let Some(tx) = tx else {
            return Err(failure(
                503,
                "SERVICE_UNAVAILABLE",
                "Browser bridge disconnected",
            ));
        };
        match tx.try_send(frame) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => {
                Err(failure(429, "BUSY", "Browser bridge queue is full"))
            }
            Err(mpsc::error::TrySendError::Closed(_)) => Err(failure(
                503,
                "SERVICE_UNAVAILABLE",
                "Browser bridge disconnected",
            )),
        }
    }

    fn sendCancelBestEffort(&self, requestId: String) {
        let tx = {
            let guard = self.outTx.lock().unwrap_or_else(|e| e.into_inner());
            guard.clone()
        };
        if let Some(tx) = tx {
            let _ = tx.try_send(BrowserWireOut::Cancel { requestId });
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

/// Concrete `BrowserBridge` forwarding calls to the Bun desktop browser runtime over a
/// bounded private control channel. Dropping an in-flight call future immediately removes
/// the waiter and emits `BrowserWireOut::Cancel`.
#[derive(Clone)]
pub struct BunBrowserBridge {
    state: Arc<BridgeState>,
}

impl BunBrowserBridge {
    pub fn channel(queueCapacity: usize) -> (Self, mpsc::Receiver<BrowserWireOut>) {
        Self::channelWithTimeout(queueCapacity, defaultBrowserTimeout)
    }

    pub fn channelWithTimeout(
        queueCapacity: usize,
        timeout: Duration,
    ) -> (Self, mpsc::Receiver<BrowserWireOut>) {
        let cap = queueCapacity.max(maxPendingBrowserCalls * 2);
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

    pub fn complete(&self, frame: BrowserWireIn) -> bool {
        let (requestId, outcome) = match frame {
            BrowserWireIn::Ok { requestId, value } => (requestId, Ok(value)),
            BrowserWireIn::Error {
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
            "Browser bridge disconnected",
        ));
    }
}

impl BrowserBridge for BunBrowserBridge {
    fn call<'a>(
        &'a self,
        context: &'a BrowserContext,
        input: HostBrowserInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        let state = self.state.clone();
        let context = context.clone();
        Box::pin(async move {
            if state.closed.load(Ordering::Acquire) {
                return Err(failure(
                    503,
                    "SERVICE_UNAVAILABLE",
                    "Browser bridge disconnected",
                ));
            }
            let seq = state.nextSeq.fetch_add(1, Ordering::Relaxed);
            let requestId = format!("brw-{seq}");
            let (tx, rx) = oneshot::channel();
            {
                let mut map = state.pending.lock().unwrap_or_else(|e| e.into_inner());
                if state.closed.load(Ordering::Acquire) {
                    return Err(failure(
                        503,
                        "SERVICE_UNAVAILABLE",
                        "Browser bridge disconnected",
                    ));
                }
                if map.len() >= maxPendingBrowserCalls {
                    return Err(failure(429, "BUSY", "Too many concurrent browser calls"));
                }
                map.insert(requestId.clone(), tx);
            }

            let mut guard = CancelGuard {
                state: state.clone(),
                requestId: requestId.clone(),
                completed: false,
            };

            let frame = BrowserWireOut::Call {
                requestId,
                context: Box::new(context),
                action: input.action,
                session: input.session,
                args: input.args,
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
                        "Browser bridge disconnected",
                    ))
                }
                Err(_) => Err(failure(504, "TIMEOUT", "Browser call timed out")),
            }
        })
    }
}
