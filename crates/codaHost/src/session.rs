//! Per-plugin-instance event subscription and background resource ownership (`InstanceSession`).
//!
//! Guarantees strict isolation between plugin instances (including different accounts of the
//! same plugin), bounded backpressure, individual subscription cancellation, and immediate
//! revocation (EOF on all receivers + background route/socket cleanup hooks) upon unload or drop.
use crate::failure;
use coda_contracts::{HostEvent, HostFailure, HostId};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use tokio::sync::mpsc;

// ACT: 每實例事件通道容量、訂閱數與全域實例註冊表上限對齊 F 端配額（64 實例、4 訂閱、8 緩衝）。
pub const defaultInstanceEventCapacity: usize = 32;
pub const maxInstanceSubscriptions: usize = 4;
pub const defaultSubscriptionCapacity: usize = 8;
pub const maxRegisteredInstances: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmitOutcome {
    Delivered,
    Full,
    NoListeners,
    Revoked,
    NotOwned,
}

struct SessionState {
    primaryTx: Option<mpsc::Sender<HostEvent>>,
    primaryRx: Option<mpsc::Receiver<HostEvent>>,
    subscriptions: HashMap<u64, mpsc::Sender<HostEvent>>,
    routes: HashSet<HostId>,
    sockets: HashSet<HostId>,
    revokeHooks: HashMap<u64, Box<dyn FnOnce() + Send>>,
}

struct InstanceSessionInner {
    instanceId: String,
    pluginId: String,
    revoked: AtomicBool,
    nextSubId: AtomicU64,
    nextHookId: AtomicU64,
    state: Mutex<SessionState>,
}

impl InstanceSessionInner {
    fn revoke(&self) {
        if self.revoked.swap(true, Ordering::AcqRel) {
            return;
        }
        let hooks = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.primaryTx = None;
            guard.primaryRx = None;
            guard.subscriptions.clear();
            guard.routes.clear();
            guard.sockets.clear();
            std::mem::take(&mut guard.revokeHooks)
        };
        for (_, hook) in hooks {
            hook();
        }
    }

    fn emitInternal(&self, event: HostEvent, checkOwnership: bool) -> EmitOutcome {
        if self.revoked.load(Ordering::Acquire) {
            return EmitOutcome::Revoked;
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.revoked.load(Ordering::Acquire) {
            return EmitOutcome::Revoked;
        }
        if checkOwnership {
            match &event {
                HostEvent::RouteRequest { request } => {
                    if !guard.routes.contains(&request.request_id) {
                        return EmitOutcome::NotOwned;
                    }
                }
                HostEvent::RouteClosed { request_id } => {
                    if !guard.routes.remove(request_id) {
                        return EmitOutcome::NotOwned;
                    }
                }
                HostEvent::SocketMessage { socket, .. } => {
                    if !guard.sockets.contains(socket) {
                        return EmitOutcome::NotOwned;
                    }
                }
                HostEvent::SocketClosed { socket, .. } => {
                    if !guard.sockets.remove(socket) {
                        return EmitOutcome::NotOwned;
                    }
                }
                HostEvent::Event { .. } => {}
            }
        }

        let mut deliveredAny = false;
        let mut hitFull = false;

        if let Some(tx) = &guard.primaryTx {
            match tx.try_send(event.clone()) {
                Ok(()) => deliveredAny = true,
                Err(mpsc::error::TrySendError::Full(_)) => hitFull = true,
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    guard.primaryTx = None;
                }
            }
        }

        // 溢位或已關閉的慢訂閱者一律移除並關閉通道，避免靜默丟幀後繼續投遞成不一致斷層。
        let mut dropSubs = Vec::new();
        for (&subId, tx) in &guard.subscriptions {
            match tx.try_send(event.clone()) {
                Ok(()) => deliveredAny = true,
                Err(mpsc::error::TrySendError::Full(_)) => {
                    hitFull = true;
                    dropSubs.push(subId);
                }
                Err(mpsc::error::TrySendError::Closed(_)) => dropSubs.push(subId),
            }
        }
        for subId in dropSubs {
            guard.subscriptions.remove(&subId);
        }

        if deliveredAny {
            EmitOutcome::Delivered
        } else if hitFull {
            EmitOutcome::Full
        } else {
            EmitOutcome::NoListeners
        }
    }
}

/// Owned handle binding a single plugin instance (including per-account instances) to its
/// event channel and background routes/sockets. Dropping or calling `revoke()` immediately
/// closes all event receivers (EOF) and invokes all background resource cleanup hooks.
pub struct InstanceSession {
    inner: Arc<InstanceSessionInner>,
}

impl InstanceSession {
    pub fn new(instanceId: impl Into<String>, pluginId: impl Into<String>) -> Self {
        Self::withCapacity(instanceId, pluginId, defaultInstanceEventCapacity)
    }

    pub fn withCapacity(
        instanceId: impl Into<String>,
        pluginId: impl Into<String>,
        capacity: usize,
    ) -> Self {
        let cap = capacity.max(1);
        let (tx, rx) = mpsc::channel(cap);
        let inner = Arc::new(InstanceSessionInner {
            instanceId: instanceId.into(),
            pluginId: pluginId.into(),
            revoked: AtomicBool::new(false),
            nextSubId: AtomicU64::new(1),
            nextHookId: AtomicU64::new(1),
            state: Mutex::new(SessionState {
                primaryTx: Some(tx),
                primaryRx: Some(rx),
                subscriptions: HashMap::new(),
                routes: HashSet::new(),
                sockets: HashSet::new(),
                revokeHooks: HashMap::new(),
            }),
        });
        Self { inner }
    }

    pub fn instanceId(&self) -> &str {
        &self.inner.instanceId
    }

    pub fn pluginId(&self) -> &str {
        &self.inner.pluginId
    }

    pub fn isRevoked(&self) -> bool {
        self.inner.revoked.load(Ordering::Acquire)
    }

    /// Returns a cloneable producer bound exclusively to this instance.
    /// Does not keep the channel open after `revoke()`.
    pub fn emitter(&self) -> InstanceEventEmitter {
        InstanceEventEmitter {
            inner: self.inner.clone(),
        }
    }

    /// Takes the primary bounded event receiver for this instance (intended for `PluginHost::load`).
    /// Returns `None` if already taken or if the session has been revoked.
    pub fn takeEventReceiver(&self) -> Option<mpsc::Receiver<HostEvent>> {
        if self.isRevoked() {
            return None;
        }
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.isRevoked() {
            return None;
        }
        guard.primaryRx.take()
    }

    /// Opens an additional cancellable subscription for this instance (up to 4 concurrent).
    /// Dropping or calling `unsubscribe()` on the returned handle immediately unregisters it.
    pub fn subscribe(&self) -> Result<InstanceSubscription, HostFailure> {
        self.subscribeWithCapacity(defaultSubscriptionCapacity)
    }

    pub fn subscribeWithCapacity(
        &self,
        capacity: usize,
    ) -> Result<InstanceSubscription, HostFailure> {
        if self.isRevoked() {
            return Err(failure(
                409,
                "INSTANCE_REVOKED",
                "Plugin instance has been unloaded",
            ));
        }
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.isRevoked() {
            return Err(failure(
                409,
                "INSTANCE_REVOKED",
                "Plugin instance has been unloaded",
            ));
        }
        // 清理已關閉的舊訂閱避免占用配額。
        guard.subscriptions.retain(|_, tx| !tx.is_closed());
        if guard.subscriptions.len() >= maxInstanceSubscriptions {
            return Err(failure(
                429,
                "BUSY",
                "Too many active event subscriptions for this instance",
            ));
        }
        let subId = self.inner.nextSubId.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel(capacity.max(1));
        guard.subscriptions.insert(subId, tx);
        Ok(InstanceSubscription {
            inner: self.inner.clone(),
            subId,
            receiver: rx,
            cancelled: false,
        })
    }

    pub fn subscriptionCount(&self) -> usize {
        let guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.subscriptions.len()
    }

    /// Registers ownership of a single inbound route request (`HostEventRequest.request_id`)
    /// so `RouteRequest` / `RouteClosed` events are restricted to this instance.
    /// (Per-registration `routes.register` ownership checks will be layered when F3/F4 wires routes.)
    pub fn registerRoute(&self, requestId: HostId) -> bool {
        if self.isRevoked() {
            return false;
        }
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.isRevoked() {
            return false;
        }
        guard.routes.insert(requestId)
    }

    pub fn unregisterRoute(&self, requestId: &HostId) -> bool {
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.routes.remove(requestId)
    }

    pub fn registerSocket(&self, socketId: HostId) -> bool {
        if self.isRevoked() {
            return false;
        }
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.isRevoked() {
            return false;
        }
        guard.sockets.insert(socketId)
    }

    pub fn unregisterSocket(&self, socketId: &HostId) -> bool {
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.sockets.remove(socketId)
    }

    /// Registers a cleanup callback invoked once when the instance is revoked or dropped.
    /// If already revoked, runs the callback immediately.
    pub fn onRevoke<F: FnOnce() + Send + 'static>(&self, hook: F) {
        let _ = self.onRevokeWithId(hook);
    }

    /// Registers a removable cleanup callback invoked once when the instance is revoked or dropped.
    /// Returns `Some(id)` when queued, or executes immediately and returns `None` if already revoked.
    pub fn onRevokeWithId<F: FnOnce() + Send + 'static>(&self, hook: F) -> Option<u64> {
        let mut pending = Some(hook);
        let mut hookId = None;
        {
            let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            if !self.isRevoked()
                && let Some(cb) = pending.take()
            {
                let id = self.inner.nextHookId.fetch_add(1, Ordering::Relaxed);
                guard.revokeHooks.insert(id, Box::new(cb));
                hookId = Some(id);
            }
        }
        if let Some(cb) = pending {
            cb();
            return None;
        }
        hookId
    }

    /// Removes a previously registered cleanup callback without invoking it.
    pub fn removeRevokeHook(&self, id: u64) -> bool {
        let removed = {
            let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.revokeHooks.remove(&id)
        };
        removed.is_some()
    }

    /// Revokes this instance immediately: closes all event streams (EOF), clears owned
    /// routes/sockets, and invokes all registered cleanup hooks. Idempotent.
    pub fn revoke(&self) {
        self.inner.revoke();
    }
}

impl Drop for InstanceSession {
    fn drop(&mut self) {
        self.inner.revoke();
    }
}

/// Cloneable producer handle bound to a single `InstanceSession`.
#[derive(Clone)]
pub struct InstanceEventEmitter {
    inner: Arc<InstanceSessionInner>,
}

impl InstanceEventEmitter {
    pub fn instanceId(&self) -> &str {
        &self.inner.instanceId
    }

    pub fn pluginId(&self) -> &str {
        &self.inner.pluginId
    }

    pub fn isRevoked(&self) -> bool {
        self.inner.revoked.load(Ordering::Acquire)
    }

    /// Emits a `HostEvent` to this instance. For `RouteRequest`/`RouteClosed`/`SocketMessage`/
    /// `SocketClosed`, verifies that the route/socket belongs to this instance.
    pub fn emitOwned(&self, event: HostEvent) -> EmitOutcome {
        self.inner.emitInternal(event, true)
    }

    /// Emits a `HostEvent` directly to this instance (used when ownership was already verified
    /// by the caller, or for `HostEvent::Event`). Still enforces `revoked` state.
    pub fn emit(&self, event: HostEvent) -> EmitOutcome {
        self.inner.emitInternal(event, false)
    }

    /// Emits an owned event only if `targetInstanceId` matches this emitter's `instanceId`.
    pub fn emitForInstance(&self, targetInstanceId: &str, event: HostEvent) -> EmitOutcome {
        if targetInstanceId != self.inner.instanceId {
            return EmitOutcome::NotOwned;
        }
        self.inner.emitInternal(event, true)
    }
}

/// Cancellable per-instance event subscription. Dropping or calling `unsubscribe()` immediately
/// removes the subscription from the `InstanceSession`.
pub struct InstanceSubscription {
    inner: Arc<InstanceSessionInner>,
    subId: u64,
    receiver: mpsc::Receiver<HostEvent>,
    cancelled: bool,
}

impl InstanceSubscription {
    pub async fn recv(&mut self) -> Option<HostEvent> {
        if self.cancelled {
            return None;
        }
        self.receiver.recv().await
    }

    pub fn tryRecv(&mut self) -> Result<HostEvent, mpsc::error::TryRecvError> {
        if self.cancelled {
            return Err(mpsc::error::TryRecvError::Disconnected);
        }
        self.receiver.try_recv()
    }

    pub fn unsubscribe(&mut self) {
        if self.cancelled {
            return;
        }
        self.cancelled = true;
        self.receiver.close();
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.subscriptions.remove(&self.subId);
    }
}

impl Drop for InstanceSubscription {
    fn drop(&mut self) {
        self.unsubscribe();
    }
}

/// Registry routing instance-scoped `HostEvent`s strictly by `instanceId`, ensuring
/// multiple instances (e.g. different accounts of the same plugin) never receive each other's events.
#[derive(Default)]
pub struct InstanceRegistry {
    instances: Mutex<HashMap<String, InstanceEventEmitter>>,
}

impl InstanceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, session: &InstanceSession) -> Result<(), HostFailure> {
        if session.isRevoked() {
            return Err(failure(
                409,
                "INSTANCE_REVOKED",
                "Plugin instance has been unloaded",
            ));
        }
        let mut guard = self.instances.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, emitter| !emitter.isRevoked());
        let id = session.instanceId().to_owned();
        if guard.contains_key(&id) {
            return Err(failure(
                409,
                "INSTANCE_EXISTS",
                "Plugin instance already registered",
            ));
        }
        if guard.len() >= maxRegisteredInstances {
            return Err(failure(
                429,
                "PLUGIN_INSTANCE_LIMIT",
                "Too many registered plugin instances",
            ));
        }
        guard.insert(id, session.emitter());
        Ok(())
    }

    pub fn unregister(&self, instanceId: &str) -> bool {
        let mut guard = self.instances.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(instanceId).is_some()
    }

    pub fn dispatch(&self, instanceId: &str, event: HostEvent) -> EmitOutcome {
        let emitter = {
            let mut guard = self.instances.lock().unwrap_or_else(|e| e.into_inner());
            match guard.get(instanceId) {
                Some(e) if !e.isRevoked() => e.clone(),
                Some(_) => {
                    guard.remove(instanceId);
                    return EmitOutcome::Revoked;
                }
                None => return EmitOutcome::NotOwned,
            }
        };
        emitter.emitOwned(event)
    }

    pub fn instanceCount(&self) -> usize {
        let mut guard = self.instances.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, emitter| !emitter.isRevoked());
        guard.len()
    }

    pub fn isEmpty(&self) -> bool {
        self.instanceCount() == 0
    }
}
