use crate::{
    BundleKind, ExecuteRequest, ManageRequest, ModuleDispatchRequest, ModuleViewRequest,
    PluginSession,
    cancel::Cancellation,
    cpuBudgetMs,
    error::{PluginError, Result},
    maxMemoryBytes, maxQueuedCommands, maxStackBytes,
    module::{HostLoader, HostResolver, bootstrapScript},
    validate::{
        checkWireSize, maxWireBytes, parseConfigObject, parseDescriptors, parseJsonBounded,
        parseToolResult, toJsonBounded,
    },
};
use base64::{
    Engine,
    alphabet::STANDARD,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};
use coda_contracts::{HostEvent, HostFailure, HostId, HostReply, KernelToolResult, ToolDescriptor};
use coda_host::{InstanceSession, InstanceSubscription, Invocation, request::Dispatcher};
use rquickjs::{
    ArrayBuffer, AsyncContext, AsyncRuntime, Ctx, Error as QjsError, Exception, Function, Module,
    Object, Persistent, Promise, Value as QjsValue, promise::PromiseState,
};
use serde_json::{Map, Value, json};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    pin::Pin,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    task::Poll,
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    runtime::Builder as TokioBuilder,
    sync::{
        Semaphore,
        mpsc::{self, error::TryRecvError},
        oneshot,
    },
    task::LocalSet,
    time::sleep_until,
};

const maxInflightHostCalls: usize = 4;
const maxTotalHostFrames: usize = 256;
const maxJobBatch: usize = 32;
const interruptNone: u8 = 0;
const interruptCpu: u8 = 1;
const interruptCancel: u8 = 2;

const base64Indifferent: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

pub(crate) enum WorkerCommand {
    Validate {
        config: Map<String, Value>,
        cancel: Cancellation,
        reply: oneshot::Sender<Result<Map<String, Value>>>,
    },
    Describe {
        config: Map<String, Value>,
        cancel: Cancellation,
        reply: oneshot::Sender<Result<Vec<ToolDescriptor>>>,
    },
    Execute {
        request: ExecuteRequest,
        deadline: Instant,
        reply: oneshot::Sender<Result<KernelToolResult>>,
    },
    Manage {
        request: ManageRequest,
        deadline: Instant,
        reply: oneshot::Sender<Result<Value>>,
    },
    ModuleView {
        request: ModuleViewRequest,
        deadline: Instant,
        reply: oneshot::Sender<Result<String>>,
    },
    ModuleDispatch {
        request: ModuleDispatchRequest,
        deadline: Instant,
        reply: oneshot::Sender<Result<Value>>,
    },
}

pub(crate) struct WorkerHandle {
    pub(crate) cmdTx: mpsc::Sender<WorkerCommand>,
    pub(crate) shutdown: Cancellation,
    pub(crate) generation: u64,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl WorkerHandle {
    pub(crate) fn joinBlocking(&self) {
        self.shutdown.cancel();
        let handle = self.join.lock().ok().and_then(|mut guard| guard.take());
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

struct GuestFrame {
    id: u64,
    kind: String,
    method: String,
    payloadJson: String,
    deadlineMs: Option<f64>,
}

#[derive(Default)]
struct BridgeQueue {
    outgoing: VecDeque<GuestFrame>,
    aborted: Option<Arc<AtomicBool>>,
    shutdown: Option<Arc<AtomicBool>>,
}

struct CpuState {
    epoch: Instant,
    active: AtomicBool,
    deadlineNs: AtomicU64,
    reason: AtomicU8,
    shutdownFlag: Arc<AtomicBool>,
    currentCancel: Mutex<Option<Arc<AtomicBool>>>,
}

impl CpuState {
    fn new(shutdownFlag: Arc<AtomicBool>) -> Self {
        Self {
            epoch: Instant::now(),
            active: AtomicBool::new(false),
            deadlineNs: AtomicU64::new(0),
            reason: AtomicU8::new(interruptNone),
            shutdownFlag,
            currentCancel: Mutex::new(None),
        }
    }

    fn setCancel(&self, flag: Option<Arc<AtomicBool>>) {
        if let Ok(mut guard) = self.currentCancel.lock() {
            *guard = flag;
        }
    }

    fn nowNs(&self) -> u64 {
        Instant::now()
            .saturating_duration_since(self.epoch)
            .as_nanos()
            .min(u64::MAX as u128) as u64
    }

    fn beginSlice(&self, remaining: Duration) -> Result<Instant> {
        if remaining.is_zero() {
            return Err(PluginError::cpuLimit());
        }
        let start = Instant::now();
        let deadlineNs = (start + remaining)
            .saturating_duration_since(self.epoch)
            .as_nanos()
            .min(u64::MAX as u128) as u64;
        self.reason.store(interruptNone, Ordering::Release);
        self.deadlineNs.store(deadlineNs, Ordering::Release);
        self.active.store(true, Ordering::Release);
        Ok(start)
    }

    fn endSlice(&self, start: Instant, remaining: &mut Duration) -> Option<PluginError> {
        self.active.store(false, Ordering::Release);
        *remaining = remaining.saturating_sub(start.elapsed());
        match self.reason.swap(interruptNone, Ordering::AcqRel) {
            interruptCpu => Some(PluginError::cpuLimit()),
            interruptCancel => Some(PluginError::cancelled().fatal()),
            _ => None,
        }
    }
}

struct LiveVm {
    // Persistent handles MUST drop before ctx and rt to satisfy rquickjs drop ordering.
    driver: Persistent<Object<'static>>,
    ctx: AsyncContext,
    rt: AsyncRuntime,
    cpu: Arc<CpuState>,
    shutdown: Cancellation,
    session: Arc<InstanceSession>,
    bridge: Rc<RefCell<BridgeQueue>>,
}

struct EventSubscriber {
    subscription: InstanceSubscription,
    waitingRpcId: Option<u64>,
    waitingDeadline: Option<Instant>,
}

struct EventHub {
    session: Arc<InstanceSession>,
    nextKey: u64,
    subscribers: HashMap<u64, EventSubscriber>,
}

impl EventHub {
    fn new(session: Arc<InstanceSession>) -> Self {
        Self {
            session,
            nextKey: 0,
            subscribers: HashMap::new(),
        }
    }

    fn subscribe(&mut self) -> Result<u64> {
        let subscription = self.session.subscribe().map_err(PluginError::from)?;
        self.nextKey = self.nextKey.saturating_add(1);
        let key = self.nextKey;
        self.subscribers.insert(
            key,
            EventSubscriber {
                subscription,
                waitingRpcId: None,
                waitingDeadline: None,
            },
        );
        Ok(key)
    }

    fn unsubscribe(&mut self, key: u64) {
        self.subscribers.remove(&key);
    }

    fn clear(&mut self) {
        self.subscribers.clear();
    }

    fn closedReply(&self, rpcId: u64) -> PendingReply {
        if self.session.isRevoked() {
            PendingReply::ok(rpcId, r#"{"done":true}"#.to_owned())
        } else {
            PendingReply::err(
                rpcId,
                PluginError::new(429, "EVENT_QUEUE_FULL", "Host event queue full").failure(),
            )
        }
    }

    fn pollNext(
        &mut self,
        key: u64,
        rpcId: u64,
        deadline: Option<Instant>,
        replies: &mut VecDeque<PendingReply>,
    ) {
        let Some(sub) = self.subscribers.get_mut(&key) else {
            replies.push_back(PendingReply::err(
                rpcId,
                PluginError::invalid("Unknown event subscription").failure(),
            ));
            return;
        };
        if sub.waitingRpcId.is_some() {
            replies.push_back(PendingReply::err(
                rpcId,
                PluginError::invalid("Concurrent next() on the same event subscription").failure(),
            ));
            return;
        }
        match sub.subscription.tryRecv() {
            Ok(event) => {
                let payload = json!({ "done": false, "value": event });
                match toJsonBounded(&payload) {
                    Ok(json) => replies.push_back(PendingReply::ok(rpcId, json)),
                    Err(err) => {
                        self.subscribers.remove(&key);
                        replies.push_back(PendingReply::err(rpcId, err.failure()));
                    }
                }
            }
            Err(TryRecvError::Empty) => {
                sub.waitingRpcId = Some(rpcId);
                sub.waitingDeadline = deadline;
            }
            Err(TryRecvError::Disconnected) => {
                self.subscribers.remove(&key);
                replies.push_back(self.closedReply(rpcId));
            }
        }
    }

    fn drainWaiters(&mut self, replies: &mut VecDeque<PendingReply>) {
        let mut toClose = Vec::new();
        let mut closedReplies = Vec::new();
        for (&key, sub) in &mut self.subscribers {
            if sub.waitingRpcId.is_none() {
                continue;
            }
            match sub.subscription.tryRecv() {
                Ok(event) => {
                    let rpcId = sub.waitingRpcId.take().expect("checked waitingRpcId");
                    sub.waitingDeadline = None;
                    let payload = json!({ "done": false, "value": event });
                    match toJsonBounded(&payload) {
                        Ok(json) => replies.push_back(PendingReply::ok(rpcId, json)),
                        Err(err) => {
                            replies.push_back(PendingReply::err(rpcId, err.failure()));
                            toClose.push(key);
                        }
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    let rpcId = sub.waitingRpcId.take().expect("checked waitingRpcId");
                    sub.waitingDeadline = None;
                    toClose.push(key);
                    closedReplies.push(rpcId);
                }
            }
        }
        for key in toClose {
            self.subscribers.remove(&key);
        }
        for rpcId in closedReplies {
            replies.push_back(self.closedReply(rpcId));
        }
    }

    async fn recvNext(&mut self) -> (u64, Option<HostEvent>) {
        type EventRecvFuture<'a> = Pin<Box<dyn Future<Output = (u64, Option<HostEvent>)> + 'a>>;
        let mut futures: Vec<EventRecvFuture<'_>> = self
            .subscribers
            .iter_mut()
            .filter(|(_, sub)| sub.waitingRpcId.is_some())
            .map(|(&key, sub)| {
                Box::pin(async move { (key, sub.subscription.recv().await) }) as EventRecvFuture<'_>
            })
            .collect();
        if futures.is_empty() {
            return std::future::pending().await;
        }
        std::future::poll_fn(|cx| {
            for fut in &mut futures {
                if let Poll::Ready(item) = fut.as_mut().poll(cx) {
                    return Poll::Ready(item);
                }
            }
            Poll::Pending
        })
        .await
    }

    fn finishWaiter(
        &mut self,
        key: u64,
        item: Option<HostEvent>,
        replies: &mut VecDeque<PendingReply>,
    ) {
        let Some(sub) = self.subscribers.get_mut(&key) else {
            return;
        };
        let Some(rpcId) = sub.waitingRpcId.take() else {
            return;
        };
        sub.waitingDeadline = None;
        match item {
            Some(event) => {
                let payload = json!({ "done": false, "value": event });
                match toJsonBounded(&payload) {
                    Ok(json) => replies.push_back(PendingReply::ok(rpcId, json)),
                    Err(err) => {
                        self.subscribers.remove(&key);
                        replies.push_back(PendingReply::err(rpcId, err.failure()));
                    }
                }
            }
            None => {
                self.subscribers.remove(&key);
                replies.push_back(self.closedReply(rpcId));
            }
        }
    }

    fn nextDeadline(&self) -> Option<Instant> {
        self.subscribers
            .values()
            .filter_map(|sub| sub.waitingDeadline)
            .min()
    }

    fn expireDeadlines(&mut self, now: Instant, replies: &mut VecDeque<PendingReply>) {
        let expiredKeys: Vec<u64> = self
            .subscribers
            .iter()
            .filter_map(|(&key, sub)| sub.waitingDeadline.filter(|&dl| now >= dl).map(|_| key))
            .collect();
        for key in expiredKeys {
            if let Some(sub) = self.subscribers.remove(&key)
                && let Some(rpcId) = sub.waitingRpcId
            {
                replies.push_back(PendingReply::err(rpcId, PluginError::timeout().failure()));
            }
        }
    }

    fn hasWaiters(&self) -> bool {
        self.subscribers
            .values()
            .any(|sub| sub.waitingRpcId.is_some())
    }
}

struct PendingReply {
    id: u64,
    ok: bool,
    payloadJson: String,
}

impl PendingReply {
    fn ok(id: u64, payloadJson: String) -> Self {
        Self {
            id,
            ok: true,
            payloadJson,
        }
    }

    fn err(id: u64, failure: HostFailure) -> Self {
        let payloadJson = serde_json::to_string(&json!({
            "status": failure.status,
            "code": failure.code,
            "message": failure.message,
        }))
        .unwrap_or_else(|_| {
            r#"{"status":500,"code":"PLUGIN_ERROR","message":"Host call failed"}"#.to_owned()
        });
        Self {
            id,
            ok: false,
            payloadJson,
        }
    }
}

fn nowEpochMs() -> i128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i128)
        .unwrap_or(0)
}

fn parseSignalDeadline(deadlineMs: Option<f64>, wallDeadline: Instant) -> Result<Option<Instant>> {
    let Some(raw) = deadlineMs else {
        return Ok(None);
    };
    if !raw.is_finite() || raw.fract() != 0.0 || !(0.0..=9_007_199_254_740_991.0).contains(&raw) {
        return Err(PluginError::timeout());
    }
    let remaining = (raw as i128) - nowEpochMs();
    if remaining <= 0 {
        return Err(PluginError::timeout());
    }
    let now = Instant::now();
    let maxRemainingMs = wallDeadline
        .saturating_duration_since(now)
        .as_millis()
        .max(1)
        .min(u128::from(u64::MAX)) as u64;
    let clamped = (remaining as u64).min(maxRemainingMs);
    Ok(Some(now + Duration::from_millis(clamped)))
}

fn classifyJsException(ctx: &Ctx<'_>) -> PluginError {
    let thrown = ctx.catch();
    let mut message = String::from("QuickJS execution failed");
    let mut status = None;
    let mut code = None;
    if let Some(obj) = thrown.as_object() {
        if let Ok(msg) = obj.get::<_, String>("message")
            && !msg.is_empty()
        {
            message = msg;
        }
        if let Ok(st) = obj.get::<_, i64>("status") {
            status = Some(st);
        }
        if let Ok(cd) = obj.get::<_, String>("code")
            && !cd.is_empty()
        {
            code = Some(cd);
        }
    } else if let Some(s) = thrown.as_string()
        && let Ok(text) = s.to_string()
        && !text.is_empty()
    {
        message = text;
    }
    let lower = message.to_ascii_lowercase();
    if lower.contains("out of memory") {
        return PluginError::tooLarge("MEMORY_LIMIT", "QuickJS memory limit exceeded").fatal();
    }
    if lower.contains("maximum call stack size exceeded") || lower.contains("stack overflow") {
        return PluginError::tooLarge("STACK_LIMIT", "QuickJS stack limit exceeded").fatal();
    }
    if lower.contains("interrupted") {
        return PluginError::cpuLimit();
    }
    if lower.contains("only static @coda/host may be imported")
        || lower.contains("module is not allowed")
    {
        return PluginError::invalid(message).fatal();
    }
    if let (Some(st), Some(cd)) = (status, code) {
        let clamped = if (400..=599).contains(&st) { st } else { 500 };
        return PluginError::new(clamped, cd, message);
    }
    PluginError::internal(message)
}

fn mapQjsResult<T>(ctx: &Ctx<'_>, res: rquickjs::Result<T>) -> Result<T> {
    match res {
        Ok(value) => Ok(value),
        Err(QjsError::Allocation) => {
            Err(PluginError::tooLarge("MEMORY_LIMIT", "QuickJS memory limit exceeded").fatal())
        }
        Err(QjsError::Exception) => Err(classifyJsException(ctx)),
        Err(QjsError::Resolving { message, .. }) | Err(QjsError::Loading { message, .. }) => Err(
            PluginError::invalid(message.unwrap_or_else(|| "Disallowed module import".into()))
                .fatal(),
        ),
        Err(_) => Err(PluginError::internal("QuickJS execution failed")),
    }
}

fn throwJsError<'js>(ctx: &Ctx<'js>, status: i64, code: &str, message: &str) -> QjsError {
    let err = match Exception::from_message(ctx.clone(), message) {
        Ok(err) => err,
        Err(e) => return e,
    };
    let obj = err.as_object();
    if let Err(e) = obj.set("status", status) {
        return e;
    }
    if let Err(e) = obj.set("code", code) {
        return e;
    }
    ctx.throw(err.into_value())
}

fn installNativeHelpers<'js>(
    ctx: &Ctx<'js>,
    bridge: Rc<RefCell<BridgeQueue>>,
) -> rquickjs::Result<()> {
    let globals = ctx.globals();

    let enqueueBridge = Rc::clone(&bridge);
    let enqueueFn = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>,
              id: u64,
              kind: String,
              method: String,
              payloadJson: String,
              deadline: Option<f64>|
              -> rquickjs::Result<()> {
            if payloadJson.len() > maxWireBytes {
                return Err(throwJsError(
                    &ctx,
                    413,
                    "WIRE_LIMIT",
                    "Host payload exceeds 3 MiB limit",
                ));
            }
            let mut state = enqueueBridge.borrow_mut();
            if state.outgoing.len() >= maxTotalHostFrames {
                return Err(throwJsError(&ctx, 429, "BUSY", "Too many host calls"));
            }
            state.outgoing.push_back(GuestFrame {
                id,
                kind,
                method,
                payloadJson,
                deadlineMs: deadline,
            });
            Ok(())
        },
    )?;

    let base64Fn = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, text: String| -> rquickjs::Result<ArrayBuffer<'js>> {
            if text.len() > maxWireBytes {
                return Err(throwJsError(
                    &ctx,
                    413,
                    "WIRE_LIMIT",
                    "Base64 input exceeds 3 MiB limit",
                ));
            }
            let cleaned: Vec<u8> = text
                .bytes()
                .filter(|b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c))
                .collect();
            let decoded = base64Indifferent
                .decode(&cleaned)
                .map_err(|_| throwJsError(&ctx, 400, "INVALID_INPUT", "Invalid base64 input"))?;
            if decoded.len() > maxWireBytes {
                return Err(throwJsError(
                    &ctx,
                    413,
                    "WIRE_LIMIT",
                    "Base64 output exceeds 3 MiB limit",
                ));
            }
            ArrayBuffer::new_copy(ctx, decoded)
        },
    )?;

    let decodeFn = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, label: String, buffer: ArrayBuffer<'js>| -> rquickjs::Result<String> {
            if label.len() > 100 {
                return Err(throwJsError(
                    &ctx,
                    400,
                    "INVALID_INPUT",
                    "Invalid encoding label",
                ));
            }
            let bytes = buffer
                .as_bytes()
                .ok_or_else(|| throwJsError(&ctx, 400, "INVALID_INPUT", "Detached ArrayBuffer"))?;
            if bytes.len() > maxWireBytes {
                return Err(throwJsError(
                    &ctx,
                    413,
                    "WIRE_LIMIT",
                    "TextDecoder input exceeds 3 MiB limit",
                ));
            }
            let encoding = encoding_rs::Encoding::for_label(label.trim().as_bytes())
                .unwrap_or(encoding_rs::UTF_8);
            let (decoded, _, _) = encoding.decode(bytes);
            Ok(decoded.into_owned())
        },
    )?;

    let abortedBridge = Rc::clone(&bridge);
    let abortedFn = Function::new(ctx.clone(), move || -> bool {
        let state = abortedBridge.borrow();
        state
            .shutdown
            .as_ref()
            .is_some_and(|f| f.load(Ordering::Acquire))
            || state
                .aborted
                .as_ref()
                .is_some_and(|f| f.load(Ordering::Acquire))
    })?;

    globals.set("__codaEnqueue", enqueueFn)?;
    globals.set("__codaBase64Bytes", base64Fn)?;
    globals.set("__codaDecodeBytes", decodeFn)?;
    globals.set("__codaIsAborted", abortedFn)?;
    Ok(())
}

impl LiveVm {
    async fn create(
        source: &str,
        kind: BundleKind,
        shutdown: Cancellation,
        session: Arc<InstanceSession>,
    ) -> Result<Self> {
        let shutdownFlag = shutdown.rawFlag();
        let rt = AsyncRuntime::new()?;
        rt.set_memory_limit(maxMemoryBytes).await;
        rt.set_max_stack_size(maxStackBytes).await;

        let cpu = Arc::new(CpuState::new(Arc::clone(&shutdownFlag)));
        let intCpu = Arc::clone(&cpu);
        rt.set_interrupt_handler(Some(Box::new(move || {
            if !intCpu.active.load(Ordering::Acquire) {
                return false;
            }
            if intCpu.shutdownFlag.load(Ordering::Acquire) {
                intCpu.reason.store(interruptCancel, Ordering::Release);
                return true;
            }
            if let Ok(guard) = intCpu.currentCancel.try_lock()
                && guard
                    .as_ref()
                    .is_some_and(|flag| flag.load(Ordering::Acquire))
            {
                intCpu.reason.store(interruptCancel, Ordering::Release);
                return true;
            }
            if intCpu.nowNs() >= intCpu.deadlineNs.load(Ordering::Acquire) {
                intCpu.reason.store(interruptCpu, Ordering::Release);
                return true;
            }
            false
        })))
        .await;

        let loaderLocked = Arc::new(AtomicBool::new(false));
        rt.set_loader(
            HostResolver::new(Arc::clone(&loaderLocked)),
            HostLoader::new(Arc::clone(&loaderLocked)),
        )
        .await;

        let ctx = AsyncContext::full(&rt).await?;
        let bridge = Rc::new(RefCell::new(BridgeQueue {
            outgoing: VecDeque::new(),
            aborted: None,
            shutdown: Some(shutdownFlag),
        }));

        let mut remainingCpu = Duration::from_millis(cpuBudgetMs);

        // Step 1: Install helpers, run closed bootstrap IIFE, and instantiate @coda/host before plugin code parses.
        let start = cpu.beginSlice(remainingCpu)?;
        let driver = ctx
            .with(|ctx| -> Result<Persistent<Object<'static>>> {
                mapQjsResult(&ctx, installNativeHelpers(&ctx, Rc::clone(&bridge)))?;
                let driverObj: Object = mapQjsResult(&ctx, ctx.eval(bootstrapScript))?;
                let initPromise = mapQjsResult(
                    &ctx,
                    Module::evaluate(ctx.clone(), "__coda_host_init", "import '@coda/host';"),
                )?;
                // Drain @coda/host static module evaluation synchronously.
                mapQjsResult(&ctx, initPromise.finish::<QjsValue>())?;
                let _ = ctx.globals().remove("__codaHostExports");
                Ok(Persistent::save(&ctx, driverObj))
            })
            .await;
        if let Some(intErr) = cpu.endSlice(start, &mut remainingCpu) {
            return Err(intErr.fatal());
        }
        let driver = driver.map_err(|e| e.fatal())?;

        // Step 2: Declare and evaluate the trusted single-file ESM bundle with no host access.
        let start = cpu.beginSlice(remainingCpu)?;
        let evalState = ctx
            .with(
                |ctx| -> Result<(Persistent<Object<'static>>, Persistent<Promise<'static>>)> {
                    let declared =
                        mapQjsResult(&ctx, Module::declare(ctx.clone(), "plugin", source))?;
                    // Lock the resolver/loader immediately after static imports resolve so
                    // top-level and runtime dynamic import() calls are always rejected.
                    loaderLocked.store(true, Ordering::Release);
                    let (evaluated, promise) = mapQjsResult(&ctx, declared.eval())?;
                    let ns = mapQjsResult(&ctx, evaluated.namespace())?;
                    Ok((Persistent::save(&ctx, ns), Persistent::save(&ctx, promise)))
                },
            )
            .await;
        if let Some(intErr) = cpu.endSlice(start, &mut remainingCpu) {
            return Err(intErr.fatal());
        }
        let (nsPersistent, promisePersistent) = evalState.map_err(|e| e.fatal())?;

        // Drain module evaluation and any top-level microtasks (no host I/O permitted).
        let mut moduleResolved = false;
        let initResult: Result<()> = loop {
            if !moduleResolved {
                let start = cpu.beginSlice(remainingCpu)?;
                let check = ctx
                    .with(|ctx| -> Result<Option<Result<()>>> {
                        let promise = mapQjsResult(&ctx, promisePersistent.clone().restore(&ctx))?;
                        match promise.state() {
                            PromiseState::Pending => Ok(None),
                            PromiseState::Resolved => Ok(Some(Ok(()))),
                            PromiseState::Rejected => {
                                let _ = promise.result::<QjsValue>();
                                Ok(Some(Err(classifyJsException(&ctx).fatal())))
                            }
                        }
                    })
                    .await;
                if let Some(intErr) = cpu.endSlice(start, &mut remainingCpu) {
                    break Err(intErr.fatal());
                }
                match check {
                    Ok(Some(Ok(()))) => moduleResolved = true,
                    Ok(Some(Err(err))) => break Err(err),
                    Ok(None) => (),
                    Err(e) => break Err(e.fatal()),
                }
            }
            let start = cpu.beginSlice(remainingCpu)?;
            let ran = rt.execute_pending_job().await;
            if let Some(intErr) = cpu.endSlice(start, &mut remainingCpu) {
                break Err(intErr.fatal());
            }
            if !bridge.borrow().outgoing.is_empty() {
                break Err(PluginError::new(
                    403,
                    "HOST_UNAVAILABLE",
                    "Host capabilities are unavailable during module initialization",
                )
                .fatal());
            }
            match ran {
                Ok(true) => continue,
                Ok(false) => {
                    if moduleResolved {
                        break Ok(());
                    }
                    break Err(PluginError::invalid(
                        "Plugin top-level module evaluation cannot await unresolved promises",
                    )
                    .fatal());
                }
                Err(exc) => {
                    let err = exc.0.with(|ctx| classifyJsException(&ctx)).await;
                    break Err(err.fatal());
                }
            }
        };

        drop(promisePersistent);
        if let Err(err) = initResult {
            drop(nsPersistent);
            return Err(err);
        }

        // Bind plugin default export into the closed driver.
        let kindStr = match kind {
            BundleKind::Tool => "tool",
            BundleKind::Module => "module",
        };
        let start = cpu.beginSlice(remainingCpu)?;
        let bindRes = ctx
            .with(|ctx| -> Result<()> {
                let ns = mapQjsResult(&ctx, nsPersistent.clone().restore(&ctx))?;
                let defaultExport: QjsValue = mapQjsResult(&ctx, ns.get("default"))?;
                let drv = mapQjsResult(&ctx, driver.clone().restore(&ctx))?;
                let setPlugin: Function = mapQjsResult(&ctx, drv.get("setPlugin"))?;
                mapQjsResult(&ctx, setPlugin.call::<_, ()>((defaultExport, kindStr)))?;
                Ok(())
            })
            .await;
        drop(nsPersistent);
        if let Some(intErr) = cpu.endSlice(start, &mut remainingCpu) {
            return Err(intErr.fatal());
        }
        bindRes.map_err(|e| e.fatal())?;

        Ok(Self {
            driver,
            ctx,
            rt,
            cpu,
            shutdown,
            session,
            bridge,
        })
    }

    async fn hasPendingJobs(&self) -> bool {
        self.rt.is_job_pending().await
    }

    async fn resetRun(&self, remainingCpu: &mut Duration) -> Result<()> {
        self.bridge.borrow_mut().outgoing.clear();
        self.bridge.borrow_mut().aborted = None;
        self.cpu.setCancel(None);
        if self.shutdown.isCancelled() {
            return Ok(());
        }
        let budget = (*remainingCpu).max(Duration::from_millis(100));
        let start = self.cpu.beginSlice(budget)?;
        let mut tmpBudget = budget;
        let res = self
            .ctx
            .with(|ctx| -> Result<()> {
                let drv = mapQjsResult(&ctx, self.driver.clone().restore(&ctx))?;
                let reset: Function = mapQjsResult(&ctx, drv.get("resetRun"))?;
                mapQjsResult(&ctx, reset.call::<_, ()>(()))?;
                Ok(())
            })
            .await;
        if let Some(intErr) = self.cpu.endSlice(start, &mut tmpBudget) {
            return Err(intErr.fatal());
        }
        res.map_err(|e| e.fatal())?;
        Ok(())
    }

    async fn validateConfig(
        &self,
        config: Map<String, Value>,
        cancel: Cancellation,
    ) -> Result<Map<String, Value>> {
        if cancel.isCancelled() {
            return Err(PluginError::cancelled());
        }
        let configJson = toJsonBounded(&Value::Object(config))?;
        let mut remainingCpu = Duration::from_millis(cpuBudgetMs);
        self.bridge.borrow_mut().outgoing.clear();
        self.bridge.borrow_mut().aborted = Some(cancel.rawFlag());
        self.cpu.setCancel(Some(cancel.rawFlag()));

        let start = self.cpu.beginSlice(remainingCpu)?;
        let raw = self
            .ctx
            .with(|ctx| -> Result<String> {
                let drv = mapQjsResult(&ctx, self.driver.clone().restore(&ctx))?;
                let func: Function = mapQjsResult(&ctx, drv.get("validate"))?;
                let out: String = mapQjsResult(&ctx, func.call((configJson,)))?;
                Ok(out)
            })
            .await;
        let intErr = self.cpu.endSlice(start, &mut remainingCpu);
        self.bridge.borrow_mut().aborted = None;
        self.cpu.setCancel(None);

        if let Some(err) = intErr {
            return Err(err);
        }
        let raw = raw?;
        if !self.bridge.borrow().outgoing.is_empty() {
            self.bridge.borrow_mut().outgoing.clear();
            return Err(PluginError::new(
                403,
                "HOST_UNAVAILABLE",
                "Host capabilities are unavailable during validateConfig",
            ));
        }
        parseConfigObject(&raw)
    }

    async fn describe(
        &self,
        config: Map<String, Value>,
        cancel: Cancellation,
    ) -> Result<Vec<ToolDescriptor>> {
        if cancel.isCancelled() {
            return Err(PluginError::cancelled());
        }
        let configJson = toJsonBounded(&Value::Object(config))?;
        let raw = self
            .drivePromise(
                None,
                None,
                cancel,
                Instant::now() + Duration::from_millis(cpuBudgetMs),
                move |ctx, drv| {
                    let func: Function = mapQjsResult(ctx, drv.get("describe"))?;
                    mapQjsResult(ctx, func.call::<_, Promise>((configJson,)))
                },
            )
            .await?;
        let envelope = parseJsonBounded(&raw)?;
        let value = unwrapDriverEnvelope(envelope)?;
        let serialized = toJsonBounded(&value)?;
        parseDescriptors(&serialized)
    }

    async fn execute(
        &self,
        request: ExecuteRequest,
        wallDeadline: Instant,
    ) -> Result<KernelToolResult> {
        if request.cancel.isCancelled() {
            return Err(PluginError::cancelled());
        }
        if Instant::now() >= wallDeadline {
            return Err(PluginError::timeout());
        }
        let configJson = toJsonBounded(&Value::Object(request.config))?;
        let argsJson = toJsonBounded(&Value::Object(request.args))?;
        let toolName = request.toolName;
        let callId = request.callId;
        let raw = self
            .drivePromise(
                Some(request.invocation),
                request.onUpdate,
                request.cancel,
                wallDeadline,
                move |ctx, drv| {
                    let func: Function = mapQjsResult(ctx, drv.get("execute"))?;
                    mapQjsResult(
                        ctx,
                        func.call::<_, Promise>((configJson, toolName, argsJson, callId)),
                    )
                },
            )
            .await?;
        let envelope = parseJsonBounded(&raw)?;
        let value = unwrapDriverEnvelope(envelope)?;
        let serialized = toJsonBounded(&value)?;
        parseToolResult(&serialized)
    }

    async fn manage(&self, request: ManageRequest, wallDeadline: Instant) -> Result<Value> {
        if request.cancel.isCancelled() {
            return Err(PluginError::cancelled());
        }
        if Instant::now() >= wallDeadline {
            return Err(PluginError::timeout());
        }
        let configJson = toJsonBounded(&Value::Object(request.config))?;
        let inputJson = toJsonBounded(&Value::Object(request.input))?;
        let configRevision = request.configRevision;
        let action = request.action;
        let callId = request.callId;
        let raw = self
            .drivePromise(
                Some(request.invocation),
                None,
                request.cancel,
                wallDeadline,
                move |ctx, drv| {
                    let func: Function = mapQjsResult(ctx, drv.get("manage"))?;
                    mapQjsResult(
                        ctx,
                        func.call::<_, Promise>((
                            configJson,
                            configRevision,
                            action,
                            inputJson,
                            callId,
                        )),
                    )
                },
            )
            .await?;
        let envelope = parseJsonBounded(&raw)?;
        unwrapDriverEnvelope(envelope)
    }

    async fn moduleView(
        &self,
        request: ModuleViewRequest,
        wallDeadline: Instant,
    ) -> Result<String> {
        if request.cancel.isCancelled() {
            return Err(PluginError::cancelled());
        }
        if Instant::now() >= wallDeadline {
            return Err(PluginError::timeout());
        }
        let raw = self
            .drivePromise(
                Some(request.invocation),
                None,
                request.cancel,
                wallDeadline,
                move |ctx, drv| {
                    let func: Function = mapQjsResult(ctx, drv.get("moduleView"))?;
                    mapQjsResult(ctx, func.call::<_, Promise>(()))
                },
            )
            .await?;
        let envelope = parseJsonBounded(&raw)?;
        let value = unwrapDriverEnvelope(envelope)?;
        value
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| PluginError::invalid("Module view must be a string"))
    }

    async fn moduleDispatch(
        &self,
        request: ModuleDispatchRequest,
        wallDeadline: Instant,
    ) -> Result<Value> {
        if request.cancel.isCancelled() {
            return Err(PluginError::cancelled());
        }
        if Instant::now() >= wallDeadline {
            return Err(PluginError::timeout());
        }
        let inputJson = match request.input {
            Some(val) => toJsonBounded(&val)?,
            None => "undefined".to_owned(),
        };
        let action = request.action;
        let raw = self
            .drivePromise(
                Some(request.invocation),
                None,
                request.cancel,
                wallDeadline,
                move |ctx, drv| {
                    let func: Function = mapQjsResult(ctx, drv.get("moduleDispatch"))?;
                    mapQjsResult(ctx, func.call::<_, Promise>((action, inputJson)))
                },
            )
            .await?;
        let envelope = parseJsonBounded(&raw)?;
        unwrapDriverEnvelope(envelope)
    }

    async fn drivePromise<F>(
        &self,
        invocation: Option<Arc<Invocation>>,
        onUpdate: Option<crate::UpdateCallback>,
        cancel: Cancellation,
        wallDeadline: Instant,
        startCall: F,
    ) -> Result<String>
    where
        F: for<'js> FnOnce(&Ctx<'js>, &Object<'js>) -> Result<Promise<'js>>,
    {
        let mut remainingCpu = Duration::from_millis(cpuBudgetMs);
        self.bridge.borrow_mut().outgoing.clear();
        self.bridge.borrow_mut().aborted = Some(cancel.rawFlag());
        self.cpu.setCancel(Some(cancel.rawFlag()));

        let start = self.cpu.beginSlice(remainingCpu)?;
        let savedPromise = self
            .ctx
            .with(|ctx| -> Result<Persistent<Promise<'static>>> {
                let drv = mapQjsResult(&ctx, self.driver.clone().restore(&ctx))?;
                let promise = startCall(&ctx, &drv)?;
                Ok(Persistent::save(&ctx, promise))
            })
            .await;
        if let Some(intErr) = self.cpu.endSlice(start, &mut remainingCpu) {
            self.bridge.borrow_mut().aborted = None;
            self.cpu.setCancel(None);
            return Err(intErr);
        }
        let savedPromise = match savedPromise {
            Ok(p) => p,
            Err(err) => {
                self.bridge.borrow_mut().aborted = None;
                self.cpu.setCancel(None);
                return Err(err);
            }
        };

        let mut dispatcher = invocation.as_deref().map(Dispatcher::new);
        let mut callIdMap: HashMap<HostId, u64> = HashMap::new();
        let mut callDeadlines: HashMap<HostId, Instant> = HashMap::new();
        let mut timedOutCalls: HashSet<HostId> = HashSet::new();
        let mut eventHub = EventHub::new(Arc::clone(&self.session));
        let mut pendingReplies: VecDeque<PendingReply> = VecDeque::new();
        let mut totalFrames: usize = 0;

        let outcome: Result<String> = loop {
            if self.cpu.shutdownFlag.load(Ordering::Acquire)
                || self.session.isRevoked()
                || cancel.isCancelled()
            {
                break Err(PluginError::cancelled());
            }
            if Instant::now() >= wallDeadline {
                break Err(PluginError::timeout());
            }

            // Deliver any queued Rust->JS host replies before executing pending microtasks.
            if !pendingReplies.is_empty() {
                let repliesToSend: Vec<PendingReply> = pendingReplies.drain(..).collect();
                let start = match self.cpu.beginSlice(remainingCpu) {
                    Ok(s) => s,
                    Err(e) => break Err(e),
                };
                let deliverRes = self
                    .ctx
                    .with(|ctx| -> Result<()> {
                        let drv = mapQjsResult(&ctx, self.driver.clone().restore(&ctx))?;
                        let deliver: Function = mapQjsResult(&ctx, drv.get("deliver"))?;
                        for item in repliesToSend {
                            mapQjsResult(
                                &ctx,
                                deliver.call::<_, ()>((item.id, item.ok, item.payloadJson)),
                            )?;
                        }
                        Ok(())
                    })
                    .await;
                if let Some(intErr) = self.cpu.endSlice(start, &mut remainingCpu) {
                    break Err(intErr);
                }
                if let Err(err) = deliverRes {
                    break Err(err);
                }
            }

            // Execute up to maxJobBatch pending QuickJS jobs within CPU budget.
            let mut hasMoreJobs = false;
            let mut jobErr = None;
            for _ in 0..maxJobBatch {
                let start = match self.cpu.beginSlice(remainingCpu) {
                    Ok(s) => s,
                    Err(e) => {
                        jobErr = Some(e);
                        break;
                    }
                };
                let ran = self.rt.execute_pending_job().await;
                if let Some(intErr) = self.cpu.endSlice(start, &mut remainingCpu) {
                    jobErr = Some(intErr);
                    break;
                }
                match ran {
                    Ok(true) => {
                        hasMoreJobs = true;
                    }
                    Ok(false) => {
                        hasMoreJobs = false;
                        break;
                    }
                    Err(exc) => {
                        let err = exc.0.with(|ctx| classifyJsException(&ctx)).await;
                        jobErr = Some(err);
                        break;
                    }
                }
            }
            if let Some(err) = jobErr {
                break Err(err);
            }

            if self.cpu.shutdownFlag.load(Ordering::Acquire) || cancel.isCancelled() {
                self.bridge.borrow_mut().outgoing.clear();
                break Err(PluginError::cancelled());
            }

            // Drain any host call / update / event frames enqueued by JS.
            let outgoing: Vec<GuestFrame> = self.bridge.borrow_mut().outgoing.drain(..).collect();
            let mut frameErr = None;
            for frame in outgoing {
                if self.cpu.shutdownFlag.load(Ordering::Acquire) || cancel.isCancelled() {
                    frameErr = Some(PluginError::cancelled());
                    break;
                }
                if frame.kind == "unsubscribe" {
                    if let Ok(Value::Number(n)) = parseJsonBounded(&frame.payloadJson)
                        && let Some(key) = n.as_u64()
                    {
                        eventHub.unsubscribe(key);
                    }
                    continue;
                }
                totalFrames += 1;
                if totalFrames > maxTotalHostFrames {
                    frameErr = Some(PluginError::busy("Too many host calls"));
                    break;
                }
                match frame.kind.as_str() {
                    "update" => {
                        if invocation.is_none() {
                            frameErr = Some(PluginError::new(
                                403,
                                "HOST_UNAVAILABLE",
                                "Host updates are unavailable during describe",
                            ));
                            break;
                        }
                        match parseToolResult(&frame.payloadJson) {
                            Ok(parsed) => {
                                if let Some(ref cb) = onUpdate {
                                    cb(parsed);
                                }
                            }
                            Err(err) => {
                                frameErr = Some(err);
                                break;
                            }
                        }
                    }
                    "call" => {
                        let Some(disp) = dispatcher.as_mut() else {
                            pendingReplies.push_back(PendingReply::err(
                                frame.id,
                                PluginError::new(
                                    403,
                                    "HOST_UNAVAILABLE",
                                    "Host capabilities are unavailable",
                                )
                                .failure(),
                            ));
                            continue;
                        };
                        let deadline = match parseSignalDeadline(frame.deadlineMs, wallDeadline) {
                            Ok(dl) => dl,
                            Err(err) => {
                                pendingReplies
                                    .push_back(PendingReply::err(frame.id, err.failure()));
                                continue;
                            }
                        };
                        if disp.pendingCount() >= maxInflightHostCalls {
                            pendingReplies.push_back(PendingReply::err(
                                frame.id,
                                PluginError::busy("Too many calls").failure(),
                            ));
                            continue;
                        }
                        let inputVal = match parseJsonBounded(&frame.payloadJson) {
                            Ok(v) => v,
                            Err(err) => {
                                pendingReplies
                                    .push_back(PendingReply::err(frame.id, err.failure()));
                                continue;
                            }
                        };
                        let idText = frame.id.to_string();
                        let Ok(hostId) = HostId::try_from(idText.as_str()) else {
                            pendingReplies.push_back(PendingReply::err(
                                frame.id,
                                PluginError::invalid("Invalid host call id").failure(),
                            ));
                            continue;
                        };
                        let wireFrame = json!({
                            "version": 1,
                            "id": idText,
                            "method": frame.method,
                            "input": inputVal,
                        });
                        match disp.submit(wireFrame) {
                            Ok(Some(immediateReply)) => {
                                queueHostReply(
                                    frame.id,
                                    immediateReply,
                                    false,
                                    &mut pendingReplies,
                                );
                            }
                            Ok(None) => {
                                callIdMap.insert(hostId.clone(), frame.id);
                                if let Some(dl) = deadline {
                                    callDeadlines.insert(hostId, dl);
                                }
                            }
                            Err(_) => {
                                pendingReplies.push_back(PendingReply::err(
                                    frame.id,
                                    PluginError::invalid("Invalid host call").failure(),
                                ));
                            }
                        }
                    }
                    "subscribe" => {
                        if invocation.is_none() {
                            pendingReplies.push_back(PendingReply::err(
                                frame.id,
                                PluginError::new(
                                    403,
                                    "HOST_UNAVAILABLE",
                                    "Host events are unavailable",
                                )
                                .failure(),
                            ));
                            continue;
                        }
                        if let Err(err) = parseSignalDeadline(frame.deadlineMs, wallDeadline) {
                            pendingReplies.push_back(PendingReply::err(frame.id, err.failure()));
                            continue;
                        }
                        match eventHub.subscribe() {
                            Ok(key) => {
                                pendingReplies
                                    .push_back(PendingReply::ok(frame.id, key.to_string()));
                            }
                            Err(err) => {
                                pendingReplies
                                    .push_back(PendingReply::err(frame.id, err.failure()));
                            }
                        }
                    }
                    "next" => {
                        if invocation.is_none() {
                            pendingReplies.push_back(PendingReply::err(
                                frame.id,
                                PluginError::new(
                                    403,
                                    "HOST_UNAVAILABLE",
                                    "Host events are unavailable",
                                )
                                .failure(),
                            ));
                            continue;
                        }
                        let deadline = match parseSignalDeadline(frame.deadlineMs, wallDeadline) {
                            Ok(dl) => dl,
                            Err(err) => {
                                pendingReplies
                                    .push_back(PendingReply::err(frame.id, err.failure()));
                                continue;
                            }
                        };
                        let key = match parseJsonBounded(&frame.payloadJson) {
                            Ok(Value::Number(n)) => n.as_u64(),
                            _ => None,
                        };
                        match key {
                            Some(key) => {
                                eventHub.pollNext(key, frame.id, deadline, &mut pendingReplies);
                            }
                            None => {
                                pendingReplies.push_back(PendingReply::err(
                                    frame.id,
                                    PluginError::invalid("Invalid event subscription key")
                                        .failure(),
                                ));
                            }
                        }
                    }
                    _ => {
                        frameErr = Some(PluginError::invalid("Unknown host bridge frame"));
                        break;
                    }
                }
            }
            if let Some(err) = frameErr {
                break Err(err);
            }

            // Check if the main driver Promise has settled.
            let start = match self.cpu.beginSlice(remainingCpu) {
                Ok(s) => s,
                Err(e) => break Err(e),
            };
            let settled = self
                .ctx
                .with(|ctx| -> Result<Option<Result<String>>> {
                    let promise = mapQjsResult(&ctx, savedPromise.clone().restore(&ctx))?;
                    match promise.state() {
                        PromiseState::Pending => Ok(None),
                        PromiseState::Resolved => match promise.result::<String>() {
                            Some(Ok(text)) => {
                                checkWireSize(text.len())?;
                                Ok(Some(Ok(text)))
                            }
                            Some(Err(e)) => {
                                Ok(Some(Err(mapQjsResult(&ctx, Err::<(), _>(e)).unwrap_err())))
                            }
                            None => Ok(None),
                        },
                        PromiseState::Rejected => {
                            let _ = promise.result::<QjsValue>();
                            Ok(Some(Err(classifyJsException(&ctx))))
                        }
                    }
                })
                .await;
            if let Some(intErr) = self.cpu.endSlice(start, &mut remainingCpu) {
                break Err(intErr);
            }
            match settled {
                Ok(Some(res)) => break res,
                Ok(None) => {}
                Err(err) => break Err(err),
            }

            // Deliver any queued events into waiting subscribers before checking idle state.
            eventHub.drainWaiters(&mut pendingReplies);

            if !pendingReplies.is_empty() || hasMoreJobs || self.rt.is_job_pending().await {
                continue;
            }

            // No synchronous JS jobs remain; wait for Rust I/O, events, deadlines or cancellation.
            let hasInflightCalls = dispatcher.as_ref().is_some_and(|d| !d.isEmpty());
            let hasEventWaiters = eventHub.hasWaiters();
            if !hasInflightCalls && !hasEventWaiters {
                break Err(PluginError::invalid(
                    "Plugin promise cannot settle without pending host calls or events",
                ));
            }

            let nextDeadline = [
                Some(wallDeadline),
                callDeadlines.values().copied().min(),
                eventHub.nextDeadline(),
            ]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(wallDeadline);

            tokio::select! {
                _ = self.shutdown.cancelled() => {
                    break Err(PluginError::cancelled());
                }
                _ = cancel.cancelled() => {
                    break Err(PluginError::cancelled());
                }
                _ = sleep_until(tokio::time::Instant::from_std(nextDeadline)) => {
                    let now = Instant::now();
                    if now >= wallDeadline {
                        break Err(PluginError::timeout());
                    }
                    let expiredCalls: Vec<HostId> = callDeadlines
                        .iter()
                        .filter(|&(_, &dl)| now >= dl)
                        .map(|(id, _)| id.clone())
                        .collect();
                    for id in expiredCalls {
                        callDeadlines.remove(&id);
                        timedOutCalls.insert(id.clone());
                        if let Some(ref disp) = dispatcher {
                            disp.cancel(&id);
                        }
                    }
                    eventHub.expireDeadlines(now, &mut pendingReplies);
                }
                Some(done) = async {
                    match dispatcher.as_mut() {
                        Some(disp) if !disp.isEmpty() => disp.next().await,
                        _ => std::future::pending().await,
                    }
                } => {
                    let hostId = match &done.reply {
                        HostReply::Ok { id, .. } | HostReply::Error { id, .. } => id.clone(),
                    };
                    callDeadlines.remove(&hostId);
                    let wasTimeout = timedOutCalls.remove(&hostId);
                    if let Some(event) = done.event {
                        let _ = self.session.emitter().emitOwned(event);
                    }
                    eventHub.drainWaiters(&mut pendingReplies);
                    if let Some(rpcId) = callIdMap.remove(&hostId) {
                        queueHostReply(rpcId, done.reply, wasTimeout, &mut pendingReplies);
                    }
                }
                (key, item) = eventHub.recvNext(), if hasEventWaiters => {
                    eventHub.finishWaiter(key, item, &mut pendingReplies);
                }
            }
        };

        // Always drop the per-call Promise, Dispatcher, event hub, and update callback before returning.
        drop(savedPromise);
        drop(dispatcher);
        drop(onUpdate);
        eventHub.clear();

        let hasStrayJobs = outcome.is_err() && self.rt.is_job_pending().await;
        let isFatal = outcome.as_ref().is_err_and(|e| e.fatal) || hasStrayJobs;
        if !isFatal {
            if let Err(resetErr) = self.resetRun(&mut remainingCpu).await {
                return Err(outcome.err().unwrap_or(resetErr).fatal());
            }
        } else {
            self.bridge.borrow_mut().outgoing.clear();
            self.bridge.borrow_mut().aborted = None;
            self.cpu.setCancel(None);
            if hasStrayJobs {
                return Err(outcome.err().unwrap_or_else(PluginError::cancelled).fatal());
            }
        }
        outcome
    }
}

fn queueHostReply(
    rpcId: u64,
    reply: HostReply,
    wasTimeout: bool,
    pendingReplies: &mut VecDeque<PendingReply>,
) {
    match reply {
        HostReply::Ok { output, .. } => match toJsonBounded(&output) {
            Ok(json) => pendingReplies.push_back(PendingReply::ok(rpcId, json)),
            Err(err) => pendingReplies.push_back(PendingReply::err(rpcId, err.failure())),
        },
        HostReply::Error { error, .. } => {
            if wasTimeout && error.status == 409 && error.code.as_str() == "CANCELLED" {
                pendingReplies
                    .push_back(PendingReply::err(rpcId, PluginError::timeout().failure()));
            } else {
                pendingReplies.push_back(PendingReply::err(rpcId, error));
            }
        }
    }
}

fn unwrapDriverEnvelope(envelope: Value) -> Result<Value> {
    let Value::Object(mut map) = envelope else {
        return Err(PluginError::invalid("Invalid plugin response envelope"));
    };
    if map.get("ok").and_then(Value::as_bool) == Some(true) {
        return map
            .remove("value")
            .ok_or_else(|| PluginError::invalid("Missing plugin response value"));
    }
    let message = map
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("Plugin execution failed");
    let lower = message.to_ascii_lowercase();
    if lower.contains("out of memory") {
        return Err(PluginError::tooLarge("MEMORY_LIMIT", "QuickJS memory limit exceeded").fatal());
    }
    if lower.contains("maximum call stack size exceeded") || lower.contains("stack overflow") {
        return Err(PluginError::tooLarge("STACK_LIMIT", "QuickJS stack limit exceeded").fatal());
    }
    if lower.contains("interrupted") {
        return Err(PluginError::cpuLimit());
    }
    let rawStatus = map.get("status").and_then(Value::as_i64).unwrap_or(500);
    let status = if (400..=599).contains(&rawStatus) {
        rawStatus
    } else {
        500
    };
    let code = map
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("PLUGIN_ERROR");
    Err(PluginError::new(status, code, message))
}

pub(crate) async fn spawnWorker(
    session: PluginSession,
    instanceSession: Arc<InstanceSession>,
    generation: u64,
    source: String,
    kind: BundleKind,
    executionSlots: Arc<Semaphore>,
    shutdown: Cancellation,
) -> Result<WorkerHandle> {
    let (cmdTx, mut cmdRx) = mpsc::channel::<WorkerCommand>(maxQueuedCommands);
    let (readyTx, readyRx) = oneshot::channel::<Result<()>>();
    let workerShutdown = shutdown.clone();
    let threadName = format!(
        "codaPlugin-{}",
        session
            .instanceId
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .take(24)
            .collect::<String>()
    );

    let joinHandle = thread::Builder::new()
        .name(threadName)
        .stack_size(4 * 1024 * 1024)
        .spawn(move || {
            let tokioRt = match TokioBuilder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(_) => {
                    let _ = readyTx.send(Err(PluginError::internal(
                        "Failed to create plugin worker runtime",
                    )));
                    return;
                }
            };
            let local = LocalSet::new();
            local.block_on(&tokioRt, async move {
                let mut vm = match LiveVm::create(
                    &source,
                    kind,
                    workerShutdown.clone(),
                    Arc::clone(&instanceSession),
                )
                .await
                {
                    Ok(vm) => {
                        let _ = readyTx.send(Ok(()));
                        Some(vm)
                    }
                    Err(err) => {
                        let _ = readyTx.send(Err(err));
                        return;
                    }
                };

                loop {
                    let cmd = tokio::select! {
                        _ = workerShutdown.cancelled() => break,
                        cmd = cmdRx.recv() => match cmd {
                            Some(cmd) => cmd,
                            None => break,
                        },
                    };

                    if workerShutdown.isCancelled() || instanceSession.isRevoked() {
                        rejectCommand(cmd, PluginError::cancelled());
                        break;
                    }

                    // Rebuild the VM lazily if a previous run ended in a fatal state (OOM / CPU interrupt).
                    if vm.is_none() {
                        match LiveVm::create(
                            &source,
                            kind,
                            workerShutdown.clone(),
                            Arc::clone(&instanceSession),
                        )
                        .await
                        {
                            Ok(rebuilt) => vm = Some(rebuilt),
                            Err(err) => {
                                rejectCommand(cmd, err);
                                continue;
                            }
                        }
                    }

                    match cmd {
                        WorkerCommand::Validate {
                            config,
                            cancel,
                            reply,
                        } => {
                            let res = vm.as_ref().unwrap().validateConfig(config, cancel).await;
                            if res.as_ref().is_err_and(|e| e.fatal)
                                || vm.as_ref().unwrap().hasPendingJobs().await
                            {
                                vm = None;
                            }
                            let _ = reply.send(res);
                        }
                        WorkerCommand::Describe {
                            config,
                            cancel,
                            reply,
                        } => {
                            let res = vm.as_ref().unwrap().describe(config, cancel).await;
                            if res.as_ref().is_err_and(|e| e.fatal)
                                || vm.as_ref().unwrap().hasPendingJobs().await
                            {
                                vm = None;
                            }
                            let _ = reply.send(res);
                        }
                        WorkerCommand::Execute {
                            request,
                            deadline,
                            reply,
                        } => {
                            let permit = tokio::select! {
                                _ = workerShutdown.cancelled() => Err(PluginError::cancelled()),
                                _ = request.cancel.cancelled() => Err(PluginError::cancelled()),
                                _ = sleep_until(tokio::time::Instant::from_std(deadline)) => Err(PluginError::timeout()),
                                acquired = executionSlots.acquire() => acquired.map_err(|_| PluginError::cancelled()),
                            };
                            let permit = match permit {
                                Ok(p) => p,
                                Err(err) => {
                                    let _ = reply.send(Err(err));
                                    continue;
                                }
                            };
                            let res = vm.as_ref().unwrap().execute(request, deadline).await;
                            drop(permit);
                            if res.as_ref().is_err_and(|e| e.fatal)
                                || vm.as_ref().unwrap().hasPendingJobs().await
                            {
                                vm = None;
                            }
                            let _ = reply.send(res);
                        }
                        WorkerCommand::Manage {
                            request,
                            deadline,
                            reply,
                        } => {
                            let permit = tokio::select! {
                                _ = workerShutdown.cancelled() => Err(PluginError::cancelled()),
                                _ = request.cancel.cancelled() => Err(PluginError::cancelled()),
                                _ = sleep_until(tokio::time::Instant::from_std(deadline)) => Err(PluginError::timeout()),
                                acquired = executionSlots.acquire() => acquired.map_err(|_| PluginError::cancelled()),
                            };
                            let permit = match permit {
                                Ok(p) => p,
                                Err(err) => {
                                    let _ = reply.send(Err(err));
                                    continue;
                                }
                            };
                            let res = vm.as_ref().unwrap().manage(request, deadline).await;
                            drop(permit);
                            if res.as_ref().is_err_and(|e| e.fatal)
                                || vm.as_ref().unwrap().hasPendingJobs().await
                            {
                                vm = None;
                            }
                            let _ = reply.send(res);
                        }
                        WorkerCommand::ModuleView {
                            request,
                            deadline,
                            reply,
                        } => {
                            let permit = tokio::select! {
                                _ = workerShutdown.cancelled() => Err(PluginError::cancelled()),
                                _ = request.cancel.cancelled() => Err(PluginError::cancelled()),
                                _ = sleep_until(tokio::time::Instant::from_std(deadline)) => Err(PluginError::timeout()),
                                acquired = executionSlots.acquire() => acquired.map_err(|_| PluginError::cancelled()),
                            };
                            let permit = match permit {
                                Ok(p) => p,
                                Err(err) => {
                                    let _ = reply.send(Err(err));
                                    continue;
                                }
                            };
                            let res = vm.as_ref().unwrap().moduleView(request, deadline).await;
                            drop(permit);
                            if res.as_ref().is_err_and(|e| e.fatal)
                                || vm.as_ref().unwrap().hasPendingJobs().await
                            {
                                vm = None;
                            }
                            let _ = reply.send(res);
                        }
                        WorkerCommand::ModuleDispatch {
                            request,
                            deadline,
                            reply,
                        } => {
                            let permit = tokio::select! {
                                _ = workerShutdown.cancelled() => Err(PluginError::cancelled()),
                                _ = request.cancel.cancelled() => Err(PluginError::cancelled()),
                                _ = sleep_until(tokio::time::Instant::from_std(deadline)) => Err(PluginError::timeout()),
                                acquired = executionSlots.acquire() => acquired.map_err(|_| PluginError::cancelled()),
                            };
                            let permit = match permit {
                                Ok(p) => p,
                                Err(err) => {
                                    let _ = reply.send(Err(err));
                                    continue;
                                }
                            };
                            let res = vm.as_ref().unwrap().moduleDispatch(request, deadline).await;
                            drop(permit);
                            if res.as_ref().is_err_and(|e| e.fatal)
                                || vm.as_ref().unwrap().hasPendingJobs().await
                            {
                                vm = None;
                            }
                            let _ = reply.send(res);
                        }
                    }
                }

                // Drop VM cleanly on the worker thread before exiting.
                drop(vm);
            });
        })
        .map_err(|_| PluginError::internal("Failed to spawn plugin worker thread"))?;

    match readyRx.await {
        Ok(Ok(())) => Ok(WorkerHandle {
            cmdTx,
            shutdown,
            generation,
            join: Mutex::new(Some(joinHandle)),
        }),
        Ok(Err(err)) => {
            let _ = tokio::task::spawn_blocking(move || {
                let _ = joinHandle.join();
            })
            .await;
            Err(err)
        }
        Err(_) => {
            let _ = tokio::task::spawn_blocking(move || {
                let _ = joinHandle.join();
            })
            .await;
            Err(PluginError::internal("Plugin worker exited during startup"))
        }
    }
}

fn rejectCommand(cmd: WorkerCommand, err: PluginError) {
    match cmd {
        WorkerCommand::Validate { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WorkerCommand::Describe { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WorkerCommand::Execute { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WorkerCommand::Manage { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WorkerCommand::ModuleView { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WorkerCommand::ModuleDispatch { reply, .. } => {
            let _ = reply.send(Err(err));
        }
    }
}
