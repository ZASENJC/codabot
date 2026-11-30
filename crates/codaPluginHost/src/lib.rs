//! Embedded QuickJS plugin host. C1 capabilities remain in `coda-host`.
#![allow(non_snake_case, non_upper_case_globals)] // Coda 自有名稱統一使用小駝峰。

pub mod cancel;
pub mod error;
mod module;
pub mod policy;
mod validate;
mod worker;

pub use cancel::Cancellation;
pub use coda_host::{EmitOutcome, InstanceEventEmitter, InstanceSession};
pub use error::{PluginError, Result};
pub use validate::{maxDescriptors, maxWireBytes};

use coda_contracts::{HostEvent, KernelToolResult, ToolDescriptor};
use coda_host::{InstanceRegistry, Invocation};
use serde_json::{Map, Value};
use std::{
    collections::HashMap,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, Notify, Semaphore, mpsc::error::TrySendError, oneshot};
use worker::{WorkerCommand, WorkerHandle, spawnWorker};

// ACT: Host-wide instance cap is counted across actual loaded plugin instances (including
// multi-account instances and pluginBuilder outputs), not reserved by builtin plugin slots.
// At 32 MiB QuickJS heap cap per runtime, 64 instances bound worst-case JS heap to ~2 GiB.
// Adjust this constant (or construct via `PluginHost::withMaxInstances`) after measuring
// real RSS across desktop/mobile targets with multi-account plugins loaded.
pub const maxInstances: usize = 64;

// ACT: Cap concurrent executing tool calls across all loaded plugin instances to 8 to align
// with `coda-host` fetch/DNS concurrency; adjust together with `coda-host` limits if needed.
pub const maxConcurrentExecutions: usize = 8;

// ACT: Each plugin instance runs one JS tool call at a time and queues up to 4 waiting commands.
pub const maxQueuedCommands: usize = 4;

pub const maxBundleBytes: usize = 4 * 1024 * 1024;
pub const maxMemoryBytes: usize = 32 * 1024 * 1024;
pub const maxStackBytes: usize = 512 * 1024;
pub const cpuBudgetMs: u64 = 1500;
pub const executeTimeoutMs: u64 = 120_000;
/// 宿主允许为具名长任务（如 ffmpeg/ASR/askUser）放宽的最高单次执行挂钟期限（30 分钟）；
/// 仍保留 1.5s JS CPU 预算与显式取消信号。
pub const maxExecuteTimeoutMs: u64 = 1_800_000;

pub type UpdateCallback = Arc<dyn Fn(KernelToolResult) + Send + Sync>;

/// Trusted instance identity constructed by D/A when loading a plugin instance.
/// Identity, workspace, account, and grants are never derived by JS or this crate.
#[derive(Clone, Debug)]
pub struct PluginSession {
    pub instanceId: String,
    pub pluginId: String,
}

/// Per-call execution inputs. `invocation` and `onUpdate` are dropped as soon as the call ends.
pub struct ExecuteRequest {
    pub invocation: Arc<Invocation>,
    pub config: Map<String, Value>,
    pub toolName: String,
    pub args: Map<String, Value>,
    pub callId: String,
    pub cancel: Cancellation,
    pub onUpdate: Option<UpdateCallback>,
    /// 宿主为长任务指定的具名挂钟期限；`None` 使用缺省 `executeTimeoutMs`（120 秒）。
    pub timeout: Option<Duration>,
}

/// Per-call management inputs for `plugin.manage(action, input, signal, { config, configRevision })`.
pub struct ManageRequest {
    pub invocation: Arc<Invocation>,
    pub config: Map<String, Value>,
    pub configRevision: String,
    pub action: String,
    pub input: Map<String, Value>,
    pub callId: String,
    pub cancel: Cancellation,
}

/// Per-call `view(signal)` inputs for v2 standalone modules.
pub struct ModuleViewRequest {
    pub invocation: Arc<Invocation>,
    pub cancel: Cancellation,
}

/// Per-call `dispatch(action, input, signal)` inputs for v2 standalone modules.
pub struct ModuleDispatchRequest {
    pub invocation: Arc<Invocation>,
    pub action: String,
    pub input: Option<Value>,
    pub cancel: Cancellation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BundleKind {
    Tool,
    Module,
}

#[derive(Clone)]
pub struct PluginHandle {
    identity: PluginSession,
    session: Arc<InstanceSession>,
    worker: Arc<WorkerHandle>,
}

impl PluginHandle {
    pub fn identity(&self) -> &PluginSession {
        &self.identity
    }

    pub fn instanceId(&self) -> &str {
        self.session.instanceId()
    }

    pub fn pluginId(&self) -> &str {
        self.session.pluginId()
    }

    pub fn session(&self) -> &Arc<InstanceSession> {
        &self.session
    }

    pub fn emitter(&self) -> InstanceEventEmitter {
        self.session.emitter()
    }

    /// Attaches this instance's `InstanceSession` to an `Invocation` so `events.publish`
    /// and managed WSS sockets register ownership and push events directly into
    /// `InstanceSession`, and `PluginHost::unload()` immediately revokes active fetch
    /// streams, managed sockets, and workspace leases.
    pub fn attachSession(&self, invocation: Invocation) -> Invocation {
        invocation.withSession(Arc::clone(&self.session))
    }

    pub fn generation(&self) -> u64 {
        self.worker.generation
    }

    pub fn emitEvent(&self, event: HostEvent) -> EmitOutcome {
        if self.worker.shutdown.isCancelled() {
            return EmitOutcome::Revoked;
        }
        self.session.emitter().emitOwned(event)
    }

    pub async fn validateConfig(
        &self,
        config: Map<String, Value>,
        cancel: Cancellation,
    ) -> Result<Map<String, Value>> {
        if self.worker.shutdown.isCancelled() || cancel.isCancelled() {
            return Err(PluginError::cancelled());
        }
        let (tx, rx) = oneshot::channel();
        self.enqueue(WorkerCommand::Validate {
            config,
            cancel: cancel.clone(),
            reply: tx,
        })?;
        self.awaitReply(rx, cancel).await
    }

    pub async fn describe(
        &self,
        config: Map<String, Value>,
        cancel: Cancellation,
    ) -> Result<Vec<ToolDescriptor>> {
        if self.worker.shutdown.isCancelled() || cancel.isCancelled() {
            return Err(PluginError::cancelled());
        }
        let (tx, rx) = oneshot::channel();
        self.enqueue(WorkerCommand::Describe {
            config,
            cancel: cancel.clone(),
            reply: tx,
        })?;
        self.awaitReply(rx, cancel).await
    }

    pub async fn execute(&self, request: ExecuteRequest) -> Result<KernelToolResult> {
        if self.worker.shutdown.isCancelled() || request.cancel.isCancelled() {
            return Err(PluginError::cancelled());
        }
        let cancel = request.cancel.clone();
        let timeoutMs = request
            .timeout
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(maxExecuteTimeoutMs))
            .unwrap_or(executeTimeoutMs)
            .clamp(1_000, maxExecuteTimeoutMs);
        let deadline = Instant::now() + Duration::from_millis(timeoutMs);
        let (tx, rx) = oneshot::channel();
        self.enqueue(WorkerCommand::Execute {
            request,
            deadline,
            reply: tx,
        })?;
        self.awaitReply(rx, cancel).await
    }

    pub async fn manage(&self, request: ManageRequest) -> Result<Value> {
        if self.worker.shutdown.isCancelled() || request.cancel.isCancelled() {
            return Err(PluginError::cancelled());
        }
        let cancel = request.cancel.clone();
        let deadline = Instant::now() + Duration::from_millis(executeTimeoutMs);
        let (tx, rx) = oneshot::channel();
        self.enqueue(WorkerCommand::Manage {
            request,
            deadline,
            reply: tx,
        })?;
        self.awaitReply(rx, cancel).await
    }

    pub async fn moduleView(&self, request: ModuleViewRequest) -> Result<String> {
        if self.worker.shutdown.isCancelled() || request.cancel.isCancelled() {
            return Err(PluginError::cancelled());
        }
        let cancel = request.cancel.clone();
        let deadline = Instant::now() + Duration::from_millis(executeTimeoutMs);
        let (tx, rx) = oneshot::channel();
        self.enqueue(WorkerCommand::ModuleView {
            request,
            deadline,
            reply: tx,
        })?;
        self.awaitReply(rx, cancel).await
    }

    pub async fn moduleDispatch(&self, request: ModuleDispatchRequest) -> Result<Value> {
        if self.worker.shutdown.isCancelled() || request.cancel.isCancelled() {
            return Err(PluginError::cancelled());
        }
        let cancel = request.cancel.clone();
        let deadline = Instant::now() + Duration::from_millis(executeTimeoutMs);
        let (tx, rx) = oneshot::channel();
        self.enqueue(WorkerCommand::ModuleDispatch {
            request,
            deadline,
            reply: tx,
        })?;
        self.awaitReply(rx, cancel).await
    }

    fn enqueue(&self, cmd: WorkerCommand) -> Result<()> {
        match self.worker.cmdTx.try_send(cmd) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err(PluginError::busy("Plugin command queue is full")),
            Err(TrySendError::Closed(_)) => Err(PluginError::cancelled()),
        }
    }

    async fn awaitReply<T>(
        &self,
        rx: oneshot::Receiver<Result<T>>,
        cancel: Cancellation,
    ) -> Result<T> {
        tokio::select! {
            res = rx => match res {
                Ok(inner) => inner,
                Err(_) => Err(PluginError::cancelled()),
            },
            _ = self.worker.shutdown.cancelled() => Err(PluginError::cancelled()),
            _ = cancel.cancelled() => Err(PluginError::cancelled()),
        }
    }
}

enum SlotState {
    Loading {
        cancel: Cancellation,
        done: Arc<Notify>,
        session: Arc<InstanceSession>,
    },
    Ready(PluginHandle),
    Unloading {
        done: Arc<Notify>,
    },
}

struct HostInner {
    maxInstances: usize,
    nextGeneration: AtomicU64,
    executionSlots: Arc<Semaphore>,
    registry: InstanceRegistry,
    slots: Mutex<HashMap<String, SlotState>>,
}

#[derive(Clone)]
pub struct PluginHost {
    inner: Arc<HostInner>,
}

impl Default for PluginHost {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginHost {
    pub fn new() -> Self {
        Self::withMaxInstances(maxInstances)
    }

    pub fn withMaxInstances(limit: usize) -> Self {
        Self {
            inner: Arc::new(HostInner {
                maxInstances: limit.max(1),
                nextGeneration: AtomicU64::new(1),
                executionSlots: Arc::new(Semaphore::new(maxConcurrentExecutions)),
                registry: InstanceRegistry::new(),
                slots: Mutex::new(HashMap::new()),
            }),
        }
    }

    pub fn maxInstances(&self) -> usize {
        self.inner.maxInstances
    }

    pub async fn instanceCount(&self) -> usize {
        self.inner.slots.lock().await.len()
    }

    pub fn dispatchEvent(&self, instanceId: &str, event: HostEvent) -> EmitOutcome {
        self.inner.registry.dispatch(instanceId, event)
    }

    pub async fn get(&self, instanceId: &str) -> Option<PluginHandle> {
        let slots = self.inner.slots.lock().await;
        match slots.get(instanceId) {
            Some(SlotState::Ready(handle)) => Some(handle.clone()),
            _ => None,
        }
    }

    pub async fn load(&self, session: PluginSession, source: String) -> Result<PluginHandle> {
        self.loadWithKind(session, source, BundleKind::Tool).await
    }

    pub async fn loadModule(&self, session: PluginSession, source: String) -> Result<PluginHandle> {
        self.loadWithKind(session, source, BundleKind::Module).await
    }

    async fn loadWithKind(
        &self,
        session: PluginSession,
        source: String,
        kind: BundleKind,
    ) -> Result<PluginHandle> {
        validateSession(&session)?;
        validateSource(&source)?;

        let instanceId = session.instanceId.clone();
        let instanceSession = Arc::new(InstanceSession::new(
            session.instanceId.clone(),
            session.pluginId.clone(),
        ));
        // Worker subscribes directly via `InstanceSession::subscribe()`, so drop the unused
        // primary receiver to prevent idle buffering from skewing `EmitOutcome`.
        drop(instanceSession.takeEventReceiver());

        let loadingCancel = Cancellation::new();
        let loadingDone = Arc::new(Notify::new());
        let cancelOnRevoke = loadingCancel.clone();
        instanceSession.onRevoke(move || {
            cancelOnRevoke.cancel();
        });

        {
            let mut slots = self.inner.slots.lock().await;
            if slots.contains_key(&instanceId) {
                instanceSession.revoke();
                return Err(PluginError::conflict("Plugin instance is already loaded"));
            }
            if slots.len() >= self.inner.maxInstances {
                instanceSession.revoke();
                return Err(PluginError::instanceLimit(self.inner.maxInstances));
            }
            if let Err(err) = self.inner.registry.register(&instanceSession) {
                instanceSession.revoke();
                return Err(err.into());
            }
            slots.insert(
                instanceId.clone(),
                SlotState::Loading {
                    cancel: loadingCancel.clone(),
                    done: Arc::clone(&loadingDone),
                    session: Arc::clone(&instanceSession),
                },
            );
        }

        const loadPending: u8 = 0;
        const loadCommitted: u8 = 1;
        const loadDropped: u8 = 2;

        let generation = self.inner.nextGeneration.fetch_add(1, Ordering::Relaxed);
        let inner = Arc::clone(&self.inner);
        let taskCancel = loadingCancel.clone();
        let taskDone = Arc::clone(&loadingDone);
        let taskSession = Arc::clone(&instanceSession);
        let loadState = Arc::new(AtomicU8::new(loadPending));
        let taskState = Arc::clone(&loadState);
        let taskInstanceId = instanceId.clone();
        let task = tokio::spawn(async move {
            let workerRes = spawnWorker(
                session.clone(),
                Arc::clone(&taskSession),
                generation,
                source,
                kind,
                Arc::clone(&inner.executionSlots),
                taskCancel.clone(),
            )
            .await;

            match workerRes {
                Ok(worker) => {
                    let worker = Arc::new(worker);
                    let cancelled = {
                        let mut slots = inner.slots.lock().await;
                        if taskCancel.isCancelled()
                            || taskSession.isRevoked()
                            || taskState
                                .compare_exchange(
                                    loadPending,
                                    loadCommitted,
                                    Ordering::AcqRel,
                                    Ordering::Acquire,
                                )
                                .is_err()
                        {
                            true
                        } else {
                            let handle = PluginHandle {
                                identity: session,
                                session: Arc::clone(&taskSession),
                                worker: Arc::clone(&worker),
                            };
                            slots.insert(taskInstanceId.clone(), SlotState::Ready(handle.clone()));
                            taskDone.notify_waiters();
                            return Ok(handle);
                        }
                    };
                    if cancelled {
                        taskSession.revoke();
                        inner.registry.unregister(&taskInstanceId);
                        worker.shutdown.cancel();
                        let workerForJoin = Arc::clone(&worker);
                        let _ = tokio::task::spawn_blocking(move || {
                            workerForJoin.joinBlocking();
                        })
                        .await;
                        let mut slots = inner.slots.lock().await;
                        slots.remove(&taskInstanceId);
                        taskDone.notify_waiters();
                    }
                    Err(PluginError::cancelled())
                }
                Err(err) => {
                    taskSession.revoke();
                    inner.registry.unregister(&taskInstanceId);
                    let mut slots = inner.slots.lock().await;
                    slots.remove(&taskInstanceId);
                    taskDone.notify_waiters();
                    Err(err)
                }
            }
        });

        struct CancelOnDrop {
            active: bool,
            cancel: Cancellation,
            state: Arc<AtomicU8>,
            inner: Arc<HostInner>,
            instanceId: String,
            generation: u64,
        }

        impl Drop for CancelOnDrop {
            fn drop(&mut self) {
                if !self.active {
                    return;
                }
                if self
                    .state
                    .compare_exchange(
                        loadPending,
                        loadDropped,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    )
                    .is_ok()
                {
                    self.cancel.cancel();
                } else if let Ok(rt) = tokio::runtime::Handle::try_current() {
                    let inner = Arc::clone(&self.inner);
                    let id = self.instanceId.clone();
                    let expectedGen = self.generation;
                    rt.spawn(async move {
                        let target = {
                            let mut slots = inner.slots.lock().await;
                            match slots.get(&id) {
                                Some(SlotState::Ready(handle))
                                    if handle.worker.generation == expectedGen =>
                                {
                                    let worker = Arc::clone(&handle.worker);
                                    let session = Arc::clone(&handle.session);
                                    let done = Arc::new(Notify::new());
                                    slots.insert(
                                        id.clone(),
                                        SlotState::Unloading {
                                            done: Arc::clone(&done),
                                        },
                                    );
                                    Some((worker, session, done))
                                }
                                _ => None,
                            }
                        };
                        if let Some((worker, session, done)) = target {
                            session.revoke();
                            inner.registry.unregister(&id);
                            worker.shutdown.cancel();
                            let workerForJoin = Arc::clone(&worker);
                            let _ = tokio::task::spawn_blocking(move || {
                                workerForJoin.joinBlocking();
                            })
                            .await;
                            let mut slots = inner.slots.lock().await;
                            slots.remove(&id);
                            done.notify_waiters();
                        }
                    });
                }
            }
        }

        let mut cancelGuard = CancelOnDrop {
            active: true,
            cancel: loadingCancel,
            state: loadState,
            inner: Arc::clone(&self.inner),
            instanceId,
            generation,
        };
        let result = task
            .await
            .unwrap_or_else(|_| Err(PluginError::internal("Plugin load task aborted")));
        cancelGuard.active = false;
        result
    }

    pub async fn unload(&self, instanceId: &str) -> bool {
        enum Action {
            Unload(Arc<WorkerHandle>, Arc<InstanceSession>, Arc<Notify>),
            Wait(Pin<Box<tokio::sync::futures::OwnedNotified>>),
            Missing,
        }

        let action = {
            let mut slots = self.inner.slots.lock().await;
            match slots.get(instanceId) {
                Some(SlotState::Ready(handle)) => {
                    let worker = Arc::clone(&handle.worker);
                    let session = Arc::clone(&handle.session);
                    let done = Arc::new(Notify::new());
                    slots.insert(
                        instanceId.to_owned(),
                        SlotState::Unloading {
                            done: Arc::clone(&done),
                        },
                    );
                    Action::Unload(worker, session, done)
                }
                Some(SlotState::Loading {
                    cancel,
                    done,
                    session,
                }) => {
                    let mut notified = Box::pin(Arc::clone(done).notified_owned());
                    notified.as_mut().enable();
                    session.revoke();
                    self.inner.registry.unregister(instanceId);
                    cancel.cancel();
                    Action::Wait(notified)
                }
                Some(SlotState::Unloading { done }) => {
                    let mut notified = Box::pin(Arc::clone(done).notified_owned());
                    notified.as_mut().enable();
                    Action::Wait(notified)
                }
                None => Action::Missing,
            }
        };

        match action {
            Action::Missing => false,
            Action::Wait(notified) => {
                notified.await;
                true
            }
            Action::Unload(worker, session, done) => {
                session.revoke();
                self.inner.registry.unregister(instanceId);
                let inner = Arc::clone(&self.inner);
                let id = instanceId.to_owned();
                let cleanup = tokio::spawn(async move {
                    worker.shutdown.cancel();
                    let workerForJoin = Arc::clone(&worker);
                    let _ = tokio::task::spawn_blocking(move || {
                        workerForJoin.joinBlocking();
                    })
                    .await;

                    let mut slots = inner.slots.lock().await;
                    slots.remove(&id);
                    done.notify_waiters();
                });
                let _ = cleanup.await;
                true
            }
        }
    }

    pub async fn reload(&self, session: PluginSession, source: String) -> Result<PluginHandle> {
        validateSession(&session)?;
        validateSource(&source)?;
        let _ = self.unload(&session.instanceId).await;
        self.load(session, source).await
    }

    pub async fn shutdown(&self) {
        let ids: Vec<String> = {
            let slots = self.inner.slots.lock().await;
            slots.keys().cloned().collect()
        };
        for id in ids {
            let _ = self.unload(&id).await;
        }
    }
}

fn validateSession(session: &PluginSession) -> Result<()> {
    if session.instanceId.is_empty()
        || session.instanceId.len() > 256
        || session.pluginId.is_empty()
        || session.pluginId.len() > 256
    {
        return Err(PluginError::invalid("Invalid plugin session identifier"));
    }
    Ok(())
}

fn validateSource(source: &str) -> Result<()> {
    if source.is_empty() {
        return Err(PluginError::invalid("Plugin bundle source cannot be empty"));
    }
    if source.len() > maxBundleBytes {
        return Err(PluginError::tooLarge(
            "BUNDLE_LIMIT",
            "Plugin ESM bundle exceeds 4 MiB limit",
        ));
    }
    Ok(())
}
