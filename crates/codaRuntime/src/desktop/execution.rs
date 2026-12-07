mod output;
use super::*;
use crate::{
    context::{
        CompactEvent,
        projection::{ProjectionHost, ProjectionOptions},
    },
    delegation::{ChildReply, ChildTurn, Delegation, WorkChild},
    driver::{Driver, DriverConfig, DriverHandles, DriverHistory, DriverHost},
    events::{EventTarget, EventTracker},
    history::{History, Selection},
    interactions::{
        AuthorizeDirectory, CanvasCaller, CardSink, Owner, PageChannel, PageInteractions,
        PageKind, QuestionChannel,
    },
    policy::{BotPolicy, PolicyInput, PolicyOutput, ProgressInput},
    tools::RunTarget,
    turn::{TurnExecution, TurnOutput},
};
use anyhow::{anyhow, bail};
use coda_contracts::RunOptions;
use coda_plugin_host::Cancellation;
use output::{Original, OutputHost};
use std::{
    num::NonZeroU16,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

struct Pages {
    source: RequestSource,
    lease: Option<String>,
    channels: Arc<PageInteractions>,
    target: RunTarget,
}
struct Emitter(mpsc::Sender<Value>);
impl CardSink for Emitter {
    fn send(&self, v: Value) -> Result<(), String> {
        self.0.try_send(v).map_err(|_| "对话事件队列不可用".into())
    }
}

pub(super) type ActiveView = (WorkHistory, Option<String>, Vec<Value>);

#[derive(Clone)]
pub(super) struct McpCanvasBinding {
    pub info: Value,
    pub caller: Arc<dyn CanvasCaller>,
    pub pinned: (String, Uuid),
}

struct DriveOptions<'a> {
    entry: Entry,
    request: Option<&'a TurnRequest>,
    maxRequests: NonZeroU16,
    goalRound: Option<crate::goal::GoalRoundMeta>,
    goalHandle: Option<Arc<crate::goal::ActiveGoalRound>>,
    initialGuard: crate::approval::InitialTurnGuard,
    manageRegistration: bool,
    skipExtraction: bool,
    contextWindow: Option<u32>,
    maxOutputTokens: Option<u32>,
    canvas: Option<Value>,
    subagentForkPreview: bool,
}

struct DriveOutcome {
    history: Option<History>,
    result: Result<()>,
    tainted: bool,
    ownerDenied: bool,
}

enum HistorySlot<'a> {
    Owned(Option<Box<History>>),
    Direct(&'a Execution),
}

impl HistorySlot<'_> {
    fn withRef<T>(&self, f: impl FnOnce(&History) -> Result<T>) -> Result<T> {
        match self {
            Self::Owned(history) => f(history.as_deref().context("会话历史不可用")?),
            Self::Direct(exec) => exec.withDirectHistory(f),
        }
    }

    fn withMut<T>(&mut self, f: impl FnOnce(&mut History) -> Result<T>) -> Result<T> {
        match self {
            Self::Owned(history) => f(history.as_deref_mut().context("会话历史不可用")?),
            Self::Direct(exec) => exec.withDirectHistoryMut(f),
        }
    }

    fn take(&mut self, fallback: bool) -> Result<History> {
        match self {
            Self::Owned(history) => history.take().map(|h| *h).context("会话历史不可用"),
            Self::Direct(exec) => {
                let mut dh = exec.directHistory.lock();
                let slot = dh.take().context("会话历史不可用")?;
                let history = Arc::try_unwrap(slot)
                    .map(Mutex::into_inner)
                    .map_err(|_| anyhow!("会话历史正在使用中"))?;
                if fallback {
                    *exec.fallbackView.lock() =
                        Some((history.work()?, history.leaf().map(str::to_owned)));
                }
                Ok(history)
            }
        }
    }

    fn putBack(&mut self, history: History) -> Option<History> {
        match self {
            Self::Owned(_) => Some(history),
            Self::Direct(exec) => {
                *exec.directHistory.lock() = Some(Arc::new(Mutex::new(history)));
                None
            }
        }
    }
}

struct GoalRunGuard<'a> {
    execution: &'a Execution,
    key: (PathBuf, String),
}

impl Drop for GoalRunGuard<'_> {
    fn drop(&mut self) {
        self.execution.host.runs.lock().remove(&self.key);
        self.execution.pages.lock().take();
        self.execution.handles.lock().take();
        let mut dh = self.execution.directHistory.lock();
        let mut fv = self.execution.fallbackView.lock();
        *dh = None;
        *fv = None;
    }
}

struct GoalRoundStep {
    outcome: crate::goal::RoundOutcome,
    done: Option<Value>,
    fatalErrorFrame: Option<Value>,
}

fn goalErrorToTurn(err: crate::goal::GoalError) -> TurnError {
    match err {
        crate::goal::GoalError::BadInput(msg) => TurnError::bad(&msg),
        crate::goal::GoalError::AlreadyExists => TurnError {
            status: StatusCode::CONFLICT,
            message: err.to_string(),
            code: Some("GOAL_ALREADY_EXISTS".into()),
        },
        crate::goal::GoalError::Conflict(msg) => TurnError {
            status: StatusCode::CONFLICT,
            message: msg,
            code: Some("GOAL_CONFLICT".into()),
        },
        crate::goal::GoalError::NotFound => TurnError {
            status: StatusCode::CONFLICT,
            message: err.to_string(),
            code: Some("GOAL_CONFLICT".into()),
        },
    }
}

fn errorFrameFromTurnError(err: &TurnError) -> Value {
    let mut frame = json!({"type": "error", "message": err.message});
    if let Some(code) = &err.code {
        frame["code"] = json!(code);
    }
    frame
}

fn leaseLostErrorFrame() -> Value {
    json!({
        "type": "error",
        "code": "leaseLost",
        "message": "工作区占用已被其他客户端接管",
    })
}

fn isLeaseLostError(err: &anyhow::Error) -> bool {
    if matches!(err.downcast_ref::<StorageError>(), Some(StorageError::Lost)) {
        return true;
    }
    if matches!(
        err.downcast_ref::<KernelError>(),
        Some(KernelError("leaseLost" | "LEASE_LOST"))
    ) {
        return true;
    }
    if err
        .downcast_ref::<TurnError>()
        .and_then(|e| e.code.as_deref())
        .is_some_and(|code| matches!(code, "leaseLost" | "LEASE_LOST"))
    {
        return true;
    }
    let text = err.to_string();
    text.contains("leaseLost")
        || text.contains("LEASE_LOST")
        || text.contains("WORKSPACE_LEASE_LOST")
        || text.contains("其他客户端")
}

async fn forwardGoalEvent(
    event: Value,
    output: &mut TurnOutput,
    roundDone: &mut Option<Value>,
    roundRequestLimitError: &mut Option<Value>,
    roundFatalError: &mut Option<Value>,
) -> Result<(), TurnError> {
    match event["type"].as_str() {
        Some("done") => {
            *roundDone = Some(event);
            Ok(())
        }
        Some("error") => {
            if event["code"].as_str() == Some("REQUEST_LIMIT") {
                *roundRequestLimitError = Some(event);
            } else if roundFatalError.is_none() {
                *roundFatalError = Some(event);
            }
            Ok(())
        }
        _ => output.emit(event).await,
    }
}

pub(super) struct Execution {
    pub(super) host: DesktopHost,
    pub(super) workspace: PathBuf,
    pub(super) file: String,
    pub(super) directHistory: Mutex<Option<Arc<Mutex<History>>>>,
    fallbackView: Mutex<Option<(WorkHistory, Option<String>)>>,
    pub(super) mcpCanvas: Mutex<Option<McpCanvasBinding>>,
    recorded: Arc<Mutex<Option<Uuid>>>,
    inherited: OnceLock<(super::resources::Resources, Option<String>)>,
    own: Weak<Self>,
    handles: Mutex<Option<DriverHandles>>,
    sink: Mutex<Option<mpsc::Sender<Value>>>,
    tracker: Mutex<EventTracker>,
    pages: Mutex<Option<Pages>>,
    relay: AtomicBool,
    childFile: AtomicBool,
    accepted: AtomicBool,
}
impl Execution {
    pub(super) fn new(host: DesktopHost, workspace: PathBuf, file: String) -> Arc<Self> {
        Arc::new_cyclic(|w| Self {
            host,
            workspace,
            file,
            directHistory: Default::default(),
            fallbackView: Default::default(),
            mcpCanvas: Default::default(),
            recorded: Default::default(),
            inherited: OnceLock::new(),
            own: w.clone(),
            handles: Default::default(),
            sink: Default::default(),
            tracker: Default::default(),
            pages: Default::default(),
            relay: AtomicBool::new(false),
            childFile: AtomicBool::new(false),
            accepted: AtomicBool::new(false),
        })
    }
    pub(super) fn setSink(&self, tx: mpsc::Sender<Value>) {
        *self.sink.lock() = Some(tx);
    }
    pub(super) fn setInherited(&self, resources: super::resources::Resources) {
        let _ = self.inherited.set((resources, None));
    }
    fn withDirectHistory<T>(&self, f: impl FnOnce(&History) -> Result<T>) -> Result<T> {
        let guard = self.directHistory.lock();
        let slot = guard.as_ref().context("会话历史不可用")?;
        let history = slot.lock();
        f(&history)
    }
    fn withDirectHistoryMut<T>(&self, f: impl FnOnce(&mut History) -> Result<T>) -> Result<T> {
        let guard = self.directHistory.lock();
        let slot = guard.as_ref().context("会话历史不可用")?;
        let mut history = slot.lock();
        f(&mut history)
    }
    fn appendGoalRow(
        &self,
        ctx: &RequestContext,
        dir: &HistoryDirectory,
        file: &str,
        row: Value,
    ) -> Result<()> {
        Leases::assertWrite(
            &self.workspace,
            Some(self.host.workspaceClient(&self.workspace, ctx)),
        )?;
        if let Some(slot) = self.directHistory.lock().as_ref() {
            slot.lock().appendHost(row)?;
            return Ok(());
        }
        if let Some(writer) = self.writer() {
            writer.append(row)?;
            return Ok(());
        }
        let mut reopened = dir.take(file, Selection::Last)?;
        reopened.appendHost(row)?;
        *self.directHistory.lock() = Some(Arc::new(Mutex::new(reopened)));
        Ok(())
    }
    pub(super) fn sameSource(&self, source: &RequestSource) -> bool {
        self.pages
            .lock()
            .as_ref()
            .is_some_and(|p| &p.source == source)
    }
    pub(super) fn setRelay(&self, value: bool) {
        self.relay.store(value, Ordering::Release);
    }
    pub(super) fn view(&self) -> Result<Option<(WorkHistory, Option<String>)>> {
        if let Some(h) = self.directHistory.lock().as_ref() {
            let h = h.lock();
            return Ok(Some((h.work()?, h.leaf().map(str::to_owned))));
        }
        if let Some(w) = self.writer() {
            match w.view() {
                Ok(view) => return Ok(Some(view)),
                Err(err) => {
                    let dh = self.directHistory.lock();
                    if let Some(h) = dh.as_ref() {
                        let h = h.lock();
                        return Ok(Some((h.work()?, h.leaf().map(str::to_owned))));
                    }
                    if let Some(fallback) = self.fallbackView.lock().clone() {
                        return Ok(Some(fallback));
                    }
                    return Err(err);
                }
            }
        }
        let dh = self.directHistory.lock();
        if let Some(h) = dh.as_ref() {
            let h = h.lock();
            return Ok(Some((h.work()?, h.leaf().map(str::to_owned))));
        }
        Ok(self.fallbackView.lock().clone())
    }
    pub(super) fn activeSnapshot(&self) -> Result<Option<ActiveView>> {
        {
            let dh = self.directHistory.lock();
            if let Some(h) = dh.as_ref() {
                let h = h.lock();
                let view = (h.work()?, h.leaf().map(str::to_owned));
                let live = self.liveMessages();
                return Ok(Some((view.0, view.1, live)));
            }
        }
        if let Some(w) = self.writer() {
            match w.view() {
                Ok((work, leaf)) => {
                    let dh = self.directHistory.lock();
                    if let Some(h) = dh.as_ref() {
                        let h = h.lock();
                        let view = (h.work()?, h.leaf().map(str::to_owned));
                        let live = self.liveMessages();
                        return Ok(Some((view.0, view.1, live)));
                    }
                    let live = self.liveMessages();
                    return Ok(Some((work, leaf, live)));
                }
                Err(err) => {
                    let dh = self.directHistory.lock();
                    if let Some(h) = dh.as_ref() {
                        let h = h.lock();
                        let view = (h.work()?, h.leaf().map(str::to_owned));
                        let live = self.liveMessages();
                        return Ok(Some((view.0, view.1, live)));
                    }
                    let fv = self.fallbackView.lock();
                    if let Some((work, leaf)) = fv.as_ref() {
                        let live = self.liveMessages();
                        return Ok(Some((work.clone(), leaf.clone(), live)));
                    }
                    return Err(err);
                }
            }
        }
        let dh = self.directHistory.lock();
        if let Some(h) = dh.as_ref() {
            let h = h.lock();
            let view = (h.work()?, h.leaf().map(str::to_owned));
            let live = self.liveMessages();
            return Ok(Some((view.0, view.1, live)));
        }
        let fv = self.fallbackView.lock();
        if let Some((work, leaf)) = fv.as_ref() {
            let live = self.liveMessages();
            return Ok(Some((work.clone(), leaf.clone(), live)));
        }
        Ok(None)
    }
    pub(super) fn writer(&self) -> Option<DriverHistory> {
        self.handles.lock().as_ref().map(|h| h.history.clone())
    }
    pub(super) fn send(&self, v: Value) -> Result<()> {
        self.sink
            .lock()
            .as_ref()
            .context("页面流尚未建立")?
            .try_send(v)
            .map_err(|_| anyhow!("页面流已关闭或过载"))
    }
    pub(super) fn page(
        &self,
        ctx: &RequestContext,
        kind: PageKind,
    ) -> Option<(PathBuf, Arc<PageChannel>)> {
        let pages = self.pages.lock();
        let p = pages.as_ref()?;
        if ctx.source != p.source || ctx.lease != p.lease {
            return None;
        }
        let page = match kind {
            PageKind::Canvas => p.channels.canvas.clone(),
            PageKind::Workbench => p.channels.workbench.as_ref().map(|(v, _)| v.clone()),
        }?;
        Some((self.workspace.clone(), page))
    }
    pub(super) fn liveMessages(&self) -> Vec<Value> {
        let tracker = self.tracker.lock();
        if tracker.parts().is_empty() {
            return vec![];
        }
        vec![
            json!({"role":"assistant","id":"running","content":"","parts":tracker.parts(),"running":true}),
        ]
    }
    fn directory(&self, ctx: &RequestContext) -> Result<(HistoryDirectory, &str)> {
        let (dir, file) = self.file.rsplit_once('/').unwrap_or(("", &self.file));
        let dir = if dir.is_empty() {
            ".agent/sessions".into()
        } else {
            format!(".agent/sessions/{dir}")
        };
        Ok((
            self.host
                .history(&self.workspace, &dir, ctx)
                .map_err(|e| anyhow!(e.message))?,
            file,
        ))
    }
    fn pages(
        &self,
        ctx: &RequestContext,
        signals: &TurnSignals,
        profile: &crate::profile::Profile,
        target: &RunTarget,
        sink: mpsc::Sender<Value>,
    ) -> Arc<PageInteractions> {
        let owner = Owner {
            directory: self.workspace.clone(),
            sessionId: target.sessionId.clone(),
            runId: target.runId.clone(),
        };
        let hub = self.host.interactions.clone();
        let sink = Arc::new(Emitter(sink));
        let page = |kind| {
            Arc::new(PageChannel::new(
                hub.clone(),
                owner.clone(),
                ctx.source.clone(),
                kind,
                sink.clone(),
                signals.pageReleased.clone(),
            ))
        };
        let host = self.host.clone();
        let context = ctx.clone();
        let authorize: AuthorizeDirectory = Arc::new(move |path| {
            let cwd = host
                .resolveWorkspace(&context, path)
                .map_err(|e| e.message)?;
            let conf = host.settings().map_err(|e| e.to_string())?;
            let known = conf["knownProjects"].as_array().is_some_and(|entries| {
                entries.iter().any(|p| {
                    p["directory"]
                        .as_str()
                        .and_then(|d| coda_core::path::canonicalizePath(Path::new(d)).ok())
                        .is_some_and(|real| {
                            coda_core::path::isSameOrWithinPath(&cwd, &real)
                                && coda_core::path::isSameOrWithinPath(&real, &cwd)
                        })
                })
            });
            if !known {
                return Err("工程不在最近列表中".into());
            }
            Leases::assertWrite(&cwd, context.lease.as_deref()).map_err(|e| match e {
                StorageError::Lost => {
                    "该工程正被其他客户端占用，无法在后台操作工作台（leaseLost）".to_owned()
                }
                _ => e.to_string(),
            })?;
            Ok(cwd.to_string_lossy().into_owned())
        });
        let mcpCaller = self
            .mcpCanvas
            .lock()
            .as_ref()
            .map(|b| b.caller.clone());
        let channels = Arc::new(PageInteractions {
            question: profile.hasQuestion().then(|| {
                Arc::new(QuestionChannel::new(
                    hub.clone(),
                    owner.clone(),
                    ctx.source.clone(),
                    sink.clone(),
                    signals.questionsReleased.clone(),
                    signals.cancelled.clone(),
                ))
            }),
            canvas: (profile.hasCanvas() && mcpCaller.is_none()).then(|| page(PageKind::Canvas)),
            canvasCaller: profile.hasCanvas().then_some(mcpCaller).flatten(),
            workbench: profile
                .hasWorkbenchBridge()
                .then(|| (page(PageKind::Workbench), authorize)),
            ..Default::default()
        });
        *self.pages.lock() = Some(Pages {
            source: ctx.source.clone(),
            lease: ctx.lease.clone(),
            channels: channels.clone(),
            target: target.clone(),
        });
        channels
    }
    pub(super) async fn child(
        &self,
        ctx: &RequestContext,
        modelId: &str,
        thinking: Option<&str>,
        history: History,
        child: ChildTurn,
    ) -> Result<(History, ChildReply)> {
        let file = history
            .file()
            .map(str::to_owned)
            .unwrap_or_else(|| history.id().to_owned());
        let childExec = Self::new(self.host.clone(), self.workspace.clone(), file);
        *childExec.mcpCanvas.lock() = self.mcpCanvas.lock().clone();
        let inherited = self.inherited.get().context("委派缺少父权限")?.clone();
        let mut inherited = inherited;
        if inherited.1.is_none() {
            inherited.0.profile = inherited.0.profile.workChild();
        }
        let _ = childExec.inherited.set(inherited);
        let persisted = history.file().is_some();
        let childSessionId = history.id().to_owned();
        let signals = TurnSignals {
            cancelled: child.cancel.clone(),
            ..Default::default()
        };
        let (tx, mut rx) = mpsc::channel(256);
        childExec.setSink(tx.clone());
        let prompt = child.prompt.clone();
        let routing = child.routing.clone();
        let mut finalText = String::new();
        let mut status = "completed".to_owned();
        let run = childExec.drive(
            ctx,
            signals,
            history,
            modelId,
            thinking,
            None,
            prompt,
            Some(child),
            tx,
        );
        tokio::pin!(run);
        let mut interactions = output::MemberEvents::new(childExec.file.clone());
        let mut receive = |v: Value| -> Result<()> {
            if v["type"] == "text" {
                if let Some(s) = v["delta"].as_str() {
                    finalText += s;
                } else if let Some(s) = v["content"].as_str() {
                    finalText = s.to_owned();
                }
            }
            if v["type"] == "error" {
                status = "error".into();
                finalText = v["message"].as_str().unwrap_or_default().into();
            }
            if persisted {
                self.send(routing.event(v))?;
            } else {
                for event in interactions.forward(v)? {
                    self.send(event)?;
                }
            }
            Ok(())
        };
        let stepResult: Result<(History, Result<()>)> = async {
            let outcome = loop {
                tokio::select! {
                    v = rx.recv() => if let Some(v) = v { receive(v)?; },
                    result = &mut run => break result,
                }
            };
            while let Ok(v) = rx.try_recv() {
                receive(v)?;
            }
            outcome
        }
        .await;
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if !persisted
            && let Some(browser) = self.host.browser.get()
        {
            browser
                .closeOwner(&crate::executors::browser::BrowserOwner {
                    workspaceId: Some(self.workspace.to_string_lossy().into_owned()),
                    ownerSessionId: childSessionId,
                })
                .await;
        }
        let (h, result) = stepResult?;
        if let Err(e) = result {
            status = "error".into();
            finalText = e.to_string();
        }
        Ok((
            h,
            ChildReply {
                status,
                text: finalText,
            },
        ))
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn drive(
        &self,
        ctx: &RequestContext,
        signals: TurnSignals,
        history: History,
        modelId: &str,
        thinking: Option<&str>,
        req: Option<&TurnRequest>,
        text: String,
        child: Option<ChildTurn>,
        tx: mpsc::Sender<Value>,
    ) -> Result<(History, Result<()>)> {
        let initialGuard = child
            .as_ref()
            .map(|c| c.initialGuard.clone())
            .unwrap_or_default();
        let entry = req.map_or(Entry::Work, |r| r.entry);
        let outcome = self
            .driveWith(
                ctx,
                signals,
                HistorySlot::Owned(Some(Box::new(history))),
                modelId,
                thinking,
                text,
                child,
                tx,
                DriveOptions {
                    entry,
                    request: req,
                    maxRequests: NonZeroU16::new(crate::goal::maxRequestsPerRound).unwrap(),
                    goalRound: None,
                    goalHandle: None,
                    initialGuard,
                    manageRegistration: true,
                    skipExtraction: false,
                    contextWindow: req.and_then(|r| r.input.contextWindow),
                    maxOutputTokens: req.and_then(|r| r.input.maxOutputTokens),
                    canvas: req.and_then(|r| r.input.canvas.clone()),
                    subagentForkPreview: req.is_some_and(|r| r.input.subagentForkPreview),
                },
            )
            .await?;
        Ok((
            outcome.history.context("会话历史缺失")?,
            outcome.result,
        ))
    }
    #[allow(clippy::too_many_arguments)]
    async fn driveWith(
        &self,
        ctx: &RequestContext,
        signals: TurnSignals,
        mut slot: HistorySlot<'_>,
        modelId: &str,
        thinking: Option<&str>,
        text: String,
        child: Option<ChildTurn>,
        tx: mpsc::Sender<Value>,
        opts: DriveOptions<'_>,
    ) -> Result<DriveOutcome> {
        let model = self
            .host
            .bindModel(ctx, &self.workspace, modelId, None, &signals.cancelled)
            .await?;
        let files =
            Leases::open(&self.workspace, self.host.workspaceClient(&self.workspace, ctx))?
                .scope("")?;
        let attachments = if let Some(r) = opts.request {
            let saved = if let Some(id) = r.input.resendFrom.as_deref() {
                slot.withMut(|history| Ok(history.startResend(id)?))?
            } else {
                vec![]
            };
            inputs::content(
                &self.host.data,
                &files,
                &r.input,
                &saved,
                matches!(ctx.source, RequestSource::Paired(_)),
            )?
        } else {
            inputs::Content {
                model: text.clone(),
                attachments: vec![],
                mentions: vec![],
                media: vec![],
            }
        };
        let (sessionId, workView) =
            slot.withRef(|history| Ok((history.id().to_owned(), history.work()?)))?;
        let target = RunTarget {
            sessionId,
            runId: Uuid::new_v4().to_string(),
        };
        let policy = Arc::new(BotPolicy::start()?);
        let isChild = workView.parentSession().is_some();
        let isForkChild = child.as_ref().is_some_and(|c| c.forked)
            || (isChild
                && workView
                    .subAgentInfo()
                    .is_some_and(|r| r["data"]["context"].as_str() == Some("fork")));
        self.childFile.store(isChild, Ordering::Release);
        let (resource, botFile) = if let Some(inherited) = self.inherited.get() {
            inherited.clone()
        } else {
            let mut r = slot.withRef(|history| {
                self.host
                    .resources(ctx, &self.workspace, history, opts.request, &policy, isChild)
            })?;
            if opts.request.is_none()
                && self.mcpCanvas.lock().is_some()
                && r.profile.workbench() != crate::profile::Workbench::Missing
                && let crate::profile::Entry::Work {
                    device,
                    localClient,
                    child,
                    mut bridges,
                } = r.profile.entry().clone()
            {
                bridges.canvas = true;
                bridges.question = false;
                let prevScience = r.profile.science();
                r.profile = crate::profile::Profile::new(
                    crate::profile::Platform::Desktop,
                    crate::profile::Entry::Work {
                        device,
                        localClient,
                        child,
                        bridges,
                    },
                    r.profile.workbench(),
                    r.profile.ownerMemory(),
                )
                .withScience(prevScience);
            }
            let f = opts
                .request
                .filter(|r| r.entry == Entry::Bot)
                .and_then(|r| r.input.sessionFile.clone());
            let _ = self.inherited.set((r.clone(), f.clone()));
            (r, f)
        };
        let pages = self.pages(ctx, &signals, &resource.profile, &target, tx.clone());
        let (directory, _) = self.directory(ctx)?;
        let children = Arc::new(super::children::Children::new(
            self.own.upgrade().context("会话已结束")?,
            ctx.clone(),
            modelId.into(),
            thinking.map(str::to_owned),
        ));
        let isWorkTopLevel = matches!(
            resource.profile.entry(),
            crate::profile::Entry::Work { child: false, .. }
        ) && child.is_none()
            && !isChild
            && resource.profile.ownerContext();
        let forkPreview = isWorkTopLevel && opts.subagentForkPreview;
        let parentHistory = isWorkTopLevel.then(crate::history::HistoryReader::new);
        let mut base = Delegation::work(
            self.workspace.to_string_lossy().into_owned(),
            directory,
            self.file.clone(),
            json!({"modelId":modelId,"providerId":"newApi","thinkingLevel":thinking}),
            vec![],
            children.clone(),
        );
        if self.host.pageControl.is_some() {
            base = base.withTeams(crate::registry::teams::listEnabledTeams(&self.host.data));
        }
        if let Some(reader) = &parentHistory {
            base = base.withHistory(reader.clone());
        }
        base = base
            .withWorkTopLevel(isWorkTopLevel)
            .withForkPreview(forkPreview);
        let delegated = if let Some(c) = &child {
            c.routing.clone().withHost(children)
        } else if isChild {
            let resumed =
                slot.withRef(|history| Ok(WorkChild::resume(history, &signals.cancelled)?))?;
            base.withChild(resumed)?
        } else {
            base
        };
        let reasoning = json!({"thinkingLevel":thinking,"contextWindow":opts.contextWindow,"maxOutputTokens":opts.maxOutputTokens});
        let (prior, groups, run, leafBeforePrompt) = slot.withMut(|history| {
            let previous = history.work()?;
            let prior = previous.detail(
                self.file.rsplit('/').next().unwrap_or(&self.file),
                history.leaf(),
            )?;
            if prior["modelId"] != modelId {
                history.appendHost(
                    json!({"type":"model_change","provider":"newApi","modelId":modelId}),
                )?;
            }
            if previous
                .branch(history.leaf())
                .ok()
                .and_then(|rows| {
                    rows.iter()
                        .rev()
                        .find(|r| r["customType"] == "codaReasoning")
                        .map(|r| r["data"].clone())
                })
                .as_ref()
                != Some(&reasoning)
            {
                history.appendHost(
                    json!({"type":"custom","customType":"codaReasoning","data":reasoning}),
                )?;
            }
            let run = history.work()?;
            let leaf = history.leaf().map(str::to_owned);
            let groups = run.loadedToolGroups(leaf.as_deref())?;
            Ok((prior, groups, run, leaf))
        })?;
        // 任务正文和成员说明可由模型或团队包生成，不能充当已验主人的授权依据。
        let words = opts.request.map_or_else(Vec::new, |request| match &request.background {
            Some(bg) => bg.intent.clone().into_iter().collect(),
            None if resource.profile.ownerContext() && resource.profile.sender().owner => {
                vec![request.input.text().to_owned()]
            }
            None => vec![],
        });
        let isBot = opts.entry == Entry::Bot;
        let collab = (isBot && resource.profile.ownerContext() && child.is_none()).then(|| {
            let background = opts.request.and_then(|r| r.background.as_ref());
            let mut value =
                json!({"file":botFile,"depth":background.and_then(|b|b.depth).unwrap_or(0)});
            if let Some(bg) = background
                .filter(|b| b.relay.kind == crate::delegation::background::RelayKind::Group)
            {
                value["room"] =
                    json!({"file":bg.relay.file,"name":bg.relay.name,"direct":bg.relay.direct});
            }
            if let RequestSource::Relay(scope) = &ctx.source
                && let Some((tenant, userId)) = scope.split_once(':')
            {
                value["cloudRelay"] = json!({"tenant":tenant,"userId":userId});
            }
            value
        });
        let (mcpCanvasInfo, mcpPinned) = self
            .mcpCanvas
            .lock()
            .as_ref()
            .map(|b| (Some(b.info.clone()), Some(b.pinned.clone())))
            .unwrap_or((None, None));
        let resolveDirectory = {
            let host = self.host.clone();
            let context = ctx.clone();
            Arc::new(move |dir: &str| {
                host.resolveWorkspace(&context, dir)
                    .map_err(|e| e.message)
            }) as Arc<dyn Fn(&str) -> Result<PathBuf, String> + Send + Sync>
        };
        let checkWorkbench = {
            let host = self.host.clone();
            Arc::new(move || host.workbench())
                as Arc<dyn Fn() -> Result<crate::profile::Workbench> + Send + Sync>
        };
        let checkScience = {
            let host = self.host.clone();
            Arc::new(move || host.science())
                as Arc<dyn Fn() -> Result<crate::profile::ScienceState> + Send + Sync>
        };
        let accountScope = if self.host.plugins.is_some() {
            crate::plugins::currentAccountScope(self.host.account().map(Arc::as_ref)).await
        } else {
            None
        };
        let catalog = catalog::open(
            catalog::CatalogInput {
                data: self.host.data.clone(),
                bots: self.host.bots.clone(),
                file: botFile,
                bundleTools: self.host.bundleTools.clone(),
                protectedRoots: self.host.protectedRoots.clone(),
                openDocuments: self.host.openDocuments(),
                profile: resource.profile.clone(),
                target: target.clone(),
                fileGrant: resource.fileGrant,
                memory: resource
                    .memory
                    .clone()
                    .map(|m| (self.host.memory.clone(), m)),
                model: model.clone(),
                policy: policy.clone(),
                pages,
                canvas: opts.canvas.or(mcpCanvasInfo),
                connectionId: mcpPinned.as_ref().map(|(id, _)| id.clone()),
                ownerWords: words,
                loadedGroups: groups,
                delegation: Some(Arc::new(delegated.clone())),
                allowedTools: child.as_ref().map(|c| c.tools.clone()),
                collab,
                mcp: self.host.mcp.clone(),
                plugins: self.host.plugins.clone(),
                pageControl: self.host.pageControl.clone(),
                resolveDirectory: Some(resolveDirectory),
                checkWorkbench: Some(checkWorkbench),
                checkScience: Some(checkScience),
                pinnedWorkPage: mcpPinned,
                accountScope,
                host: Some(self.host.clone()),
                source: ctx.source.clone(),
                lease: ctx.lease.clone(),
                initialGuard: opts.initialGuard,
                goal: opts.goalHandle.clone(),
                services: resource.profile.hasHarnessShell().then(|| {
                    crate::shell::services::Owner {
                        workspace: self.workspace.clone(),
                        file: self.file.clone(),
                    }
                }),
            },
            &signals.cancelled,
        )
        .await?;
        let (system, mut sections) = self
            .host
            .prompt(
                &self.workspace,
                &resource.profile,
                resource.identity,
                resource.pinned,
                &policy,
                !catalog.descriptors.is_empty(),
            )
            .await?;
        let branch = run.branch(leafBeforePrompt.as_deref())?;
        if !isChild
            && child.is_none()
            && resource.profile.ownerContext()
            && !resource.profile.restricted()
            && !resource.profile.chatOnly()
            && let Some(goal) = crate::goal::reduceGoal(&branch, run.rows())
            && let Some(section) = crate::goal::runtimeContextSection(&goal)
        {
            sections.push(section);
        }
        let body = sections
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let previous = branch
            .into_iter()
            .rev()
            .take_while(|r| r["type"] != "compaction")
            .find(|r| r["customType"] == "codaRuntimeContext")
            .and_then(|r| r["details"]["body"].as_str());
        if previous != Some(&body) && !(previous.is_none() && body.is_empty()) {
            let content = if body.is_empty() {
                "<system-reminder>\nCurrent session context: none. Earlier session context no longer applies.\n</system-reminder>".into()
            } else {
                let intro = if previous.is_some() {
                    "The following information describes your current session. It replaces earlier versions of this context, including any retained in conversation summaries."
                } else {
                    "The following information describes your current session."
                };
                let escaped = regex::Regex::new(r"(?i)</system-reminder\s*>")?
                    .replace_all(&body, |c: &regex::Captures| format!("<\\{}", &c[0][1..]));
                format!("<system-reminder>\n{intro}\n\n{escaped}\n</system-reminder>")
            };
            slot.withMut(|history| {
                history.appendHost(json!({"type":"custom_message","customType":"codaRuntimeContext","content":content,"display":false,"details":{"body":body}}))?;
                Ok(())
            })?;
        }
        let mut host = OutputHost::new(
            files,
            policy.clone(),
            model.description().vision,
            isBot,
            tx.clone(),
        );
        host.route = Some(delegated);
        host.extraction = if isForkChild || opts.skipExtraction {
            None
        } else {
            resource
                .memory
                .map(|m| (self.host.memory.clone(), m, model.clone()))
        };
        let public = if !attachments.attachments.is_empty() || !attachments.mentions.is_empty() {
            Some(
                json!({"content":text,"attachments":attachments.attachments,"mentions":attachments.mentions}),
            )
        } else {
            None
        };
        host.original = Mutex::new(Some(Original {
            receipt: opts.request.and_then(|r| r.input.clientRequestId),
            recorded: self.recorded.clone(),
            public,
            background: opts.request.and_then(|r| r.background.clone()),
            goalRound: opts.goalRound,
        }));
        let emitter = Arc::new(host);
        let approval = catalog.approval.clone();
        let config = DriverConfig {
            approval: approval.clone(),
            target: if isBot {
                EventTarget::Bot
            } else {
                EventTarget::Agent
            },
            maxRequests: opts.maxRequests,
            runId: target.runId.clone(),
            autoCompact: child.as_ref().is_none_or(|_| isChild),
        };
        let mut modelOption = json!({"modelId":modelId});
        if let Some((p, id)) = modelId
            .strip_prefix("custom:")
            .and_then(|s| s.split_once(':'))
        {
            modelOption = json!({"modelId":id,"customProviderId":p});
        }
        let runOpts: RunOptions = serde_json::from_value(
            json!({"model":modelOption,"content":attachments.runContent(),"runId":target.runId,"systemPrompt":system,"thinkingLevel":thinking.map(|v|if v=="ultra"{"xhigh"}else{v}),"contextWindow":opts.contextWindow,"maxOutputTokens":opts.maxOutputTokens}),
        )?;
        ensure!(!signals.cancelled.is_cancelled(), KernelError("ABORTED"));
        ensure!(
            model.description().toolCalls || catalog.tools.descriptors().is_empty(),
            "MODEL_TOOLS_UNSUPPORTED"
        );
        let history = slot.take(!opts.manageRegistration)?;
        let driver = Driver::open(
            history,
            model.clone(),
            config,
            catalog.tools.clone(),
            emitter.clone(),
            signals.cancelled.clone(),
        )?;
        struct UnbindHistory(Option<crate::history::HistoryReader>);
        impl Drop for UnbindHistory {
            fn drop(&mut self) {
                if let Some(reader) = &self.0 {
                    reader.unbind();
                }
            }
        }
        let handles = driver.handles();
        if let Some(reader) = &parentHistory {
            let viewHistory = handles.history.clone();
            reader.bind(Arc::new(move || viewHistory.view()));
        }
        let _unbindHistory = UnbindHistory(parentHistory);
        let _ = emitter.history.set(handles.history.clone());
        if let Some(round) = &opts.goalHandle {
            round.attachHistory(handles.history.clone());
        }
        catalog.attach(handles.clone())?;
        *self.handles.lock() = Some(handles);
        let key = (self.workspace.clone(), self.file.clone());
        if opts.manageRegistration {
            self.host.runs.lock().insert(key.clone(), self.own.clone());
        }
        let result = async {
            tx.send(json!({"type":"session","file":self.file.rsplit('/').next()}))
                .await?;
            tx.send(json!({"type":"stats","stats":prior["stats"]}))
                .await?;
            driver.run(runOpts).await
        }
        .await;
        let finished = driver.finish().await;
        let history = match finished {
            Ok(hist) => {
                let returned = if opts.manageRegistration {
                    slot.putBack(hist)
                } else {
                    Some(hist)
                };
                self.handles.lock().take();
                returned
            }
            Err(err) => {
                if opts.manageRegistration {
                    self.host.runs.lock().remove(&key);
                } else {
                    self.handles.lock().take();
                }
                self.pages.lock().take();
                return Err(err);
            }
        };
        if opts.manageRegistration {
            self.host.runs.lock().remove(&key);
        }
        self.pages.lock().take();
        Ok(DriveOutcome {
            history,
            result,
            tainted: approval.isTainted(),
            ownerDenied: approval.ownerDenied(),
        })
    }
    #[allow(clippy::too_many_arguments)]
    async fn runOneGoalRound(
        &self,
        request: &TurnRequest,
        signals: &TurnSignals,
        output: &mut TurnOutput,
        modelId: &str,
        goalState: &Arc<Mutex<crate::goal::GoalRecord>>,
        runner: &mut crate::goal::GoalRunner,
        isRoundZero: bool,
        text: String,
        maxRequests: NonZeroU16,
        goalRound: Option<crate::goal::GoalRoundMeta>,
        initialGuard: crate::approval::InitialTurnGuard,
    ) -> Result<GoalRoundStep, TurnError> {
        let startBranchLen = self
            .withDirectHistory(|history| {
                let work = history.work()?;
                let branch = work.branch(history.leaf())?;
                Ok(branch.len())
            })
            .map_err(turnError)?;
        let (tx, mut rx) = mpsc::channel(256);
        self.setSink(tx.clone());
        let roundHandle = crate::goal::ActiveGoalRound::newWithRound(
            goalState.clone(),
            tx.clone(),
            isRoundZero,
            startBranchLen,
        );
        let mut roundDone = None;
        let mut roundRequestLimitError = None;
        let mut roundFatalError = None;
        let (driveOutcome, streamErr) = {
            let future = self.driveWith(
                &request.context,
                signals.clone(),
                HistorySlot::Direct(self),
                modelId,
                request.input.thinkingLevel.as_deref(),
                text,
                None,
                tx,
                DriveOptions {
                    entry: request.entry,
                    request: isRoundZero.then_some(request),
                    maxRequests,
                    goalRound,
                    goalHandle: Some(roundHandle.clone()),
                    initialGuard,
                    manageRegistration: false,
                    skipExtraction: !isRoundZero,
                    contextWindow: request.input.contextWindow,
                    maxOutputTokens: request.input.maxOutputTokens,
                    canvas: request.input.canvas.clone(),
                    subagentForkPreview: request.input.subagentForkPreview,
                },
            );
            tokio::pin!(future);
            let mut streamErr = None;
            let outcome = loop {
                tokio::select! {
                    biased;
                    Some(event) = rx.recv() => {
                        if let Err(err) = forwardGoalEvent(
                            event,
                            output,
                            &mut roundDone,
                            &mut roundRequestLimitError,
                            &mut roundFatalError,
                        )
                        .await
                        {
                            streamErr = Some(err);
                            break Err(anyhow!("STREAM_EMIT_FAILED"));
                        }
                    }
                    finished = &mut future => break finished,
                }
            };
            (outcome, streamErr)
        };
        if let Some(err) = streamErr {
            self.handles.lock().take();
            let mut fv = self.fallbackView.lock();
            let mut tr = self.tracker.lock();
            *fv = None;
            *tr = EventTracker::default();
            return Err(err);
        }
        while let Ok(event) = rx.try_recv() {
            if let Err(err) = forwardGoalEvent(
                event,
                output,
                &mut roundDone,
                &mut roundRequestLimitError,
                &mut roundFatalError,
            )
            .await
            {
                self.handles.lock().take();
                let mut fv = self.fallbackView.lock();
                let mut tr = self.tracker.lock();
                *fv = None;
                *tr = EventTracker::default();
                return Err(err);
            }
        }

        let (roundRes, tainted, ownerDenied) = match driveOutcome {
            Ok(outcome) => {
                if let Some(hist) = outcome.history {
                    let mut dh = self.directHistory.lock();
                    let mut fv = self.fallbackView.lock();
                    let mut tr = self.tracker.lock();
                    *dh = Some(Arc::new(Mutex::new(hist)));
                    *fv = None;
                    *tr = EventTracker::default();
                } else {
                    let mut fv = self.fallbackView.lock();
                    let mut tr = self.tracker.lock();
                    *fv = None;
                    *tr = EventTracker::default();
                }
                (outcome.result, outcome.tainted, outcome.ownerDenied)
            }
            Err(err) => {
                self.handles.lock().take();
                let mut fv = self.fallbackView.lock();
                let mut tr = self.tracker.lock();
                *fv = None;
                *tr = EventTracker::default();
                (Err(err), false, false)
            }
        };
        runner.setGoal(roundHandle.snapshot());
        runner.noteTainted(tainted);

        let (requestsUsed, hadNonReadOnlySuccess) = self
            .withDirectHistory(|history| {
                let work = history.work()?;
                let branch = work.branch(history.leaf())?;
                Ok(crate::goal::summarizeRoundFromBranch(
                    &branch,
                    startBranchLen,
                    runner.readOnlyTools(),
                ))
            })
            .unwrap_or((0, false));

        let frameLeaseLost = roundFatalError.as_ref().is_some_and(|frame| {
            matches!(
                frame["code"].as_str(),
                Some("leaseLost" | "LEASE_LOST" | "WORKSPACE_LEASE_LOST")
            )
        });
        let leaseLost = signals.leaseLost.is_cancelled()
            || frameLeaseLost
            || roundRes.as_ref().err().is_some_and(isLeaseLostError);
        let cancelled = !leaseLost && signals.cancelled.is_cancelled();
        let pageDetached =
            cancelled && request.entry == Entry::Work && signals.detached.is_cancelled();
        let isRequestLimit = !leaseLost
            && (roundRequestLimitError.is_some()
                || roundRes
                    .as_ref()
                    .err()
                    .is_some_and(|e| e.to_string().starts_with("REQUEST_LIMIT")));

        let (turnErrorMsg, fatalErrorFrame) = if leaseLost {
            (
                Some("工作区占用已被其他客户端接管".into()),
                Some(leaseLostErrorFrame()),
            )
        } else if cancelled || isRequestLimit {
            (None, None)
        } else if let Err(err) = roundRes {
            let te = turnError(err);
            let msg = te.message.clone();
            let frame = errorFrameFromTurnError(&te);
            (Some(msg), Some(frame))
        } else if let Some(frame) = roundFatalError {
            let msg = frame["message"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| "服务暂时不可用，请稍后再试".into());
            (Some(msg), Some(frame))
        } else {
            (None, None)
        };

        Ok(GoalRoundStep {
            outcome: crate::goal::RoundOutcome {
                requestsUsed,
                hadNonReadOnlySuccess,
                turnError: turnErrorMsg,
                ownerDenied,
                cancelled,
                pageDetached,
                isRoundZero,
            },
            done: roundDone,
            fatalErrorFrame,
        })
    }
    async fn runGoal(
        &self,
        request: &TurnRequest,
        goalInput: &crate::goal::GoalTurnInput,
        signals: &TurnSignals,
        output: &mut TurnOutput,
    ) -> Result<(), TurnError> {
        if request.background.is_some()
            || matches!(request.context.source, RequestSource::Paired(_))
            || !request.context.localOwner
            || self.host.isMobile()
            || self.file.starts_with("devices/")
            || self.file.contains('/')
        {
            return Err(TurnError::forbidden(
                "会话目标仅支持桌面本机或同账号接力的顶层会话",
            ));
        }
        if request.entry == Entry::Bot || self.host.isBotHome(&self.workspace) {
            let registry = readJson(&self.workspace, "bots.json").map_err(turnError)?;
            if isGroupBotFile(&registry, &self.file) {
                return Err(TurnError::forbidden("群聊不支持会话目标"));
            }
        }
        let modelId = request
            .input
            .modelId
            .as_deref()
            .ok_or_else(|| TurnError::bad("请选择模型"))?;
        let (dir, file) = self.directory(&request.context).map_err(turnError)?;
        let mut history = if request.input.sessionFile.is_none() {
            if !matches!(goalInput, crate::goal::GoalTurnInput::Start { .. }) {
                return Err(TurnError {
                    status: StatusCode::CONFLICT,
                    message: "目标状态已变更，请刷新后重试".into(),
                    code: Some("GOAL_CONFLICT".into()),
                });
            }
            dir.create(file, None, &[]).map_err(turnError)?
        } else {
            dir.take(file, Selection::Last).map_err(turnError)?
        };
        let workView = history.work().map_err(turnError)?;
        if workView.parentSession().is_some() {
            return Err(TurnError::forbidden("子会话不支持会话目标"));
        }
        let policy = BotPolicy::start().map_err(turnError)?;
        let resource = self
            .host
            .resources(
                &request.context,
                &self.workspace,
                &history,
                Some(request),
                &policy,
                false,
            )
            .map_err(turnError)?;
        let validProfile = matches!(
            resource.profile.entry(),
            crate::profile::Entry::Bot {
                channel: crate::profile::BotChannel::Page { .. },
                seat: crate::profile::BotSeat::Default | crate::profile::BotSeat::Solo,
            } | crate::profile::Entry::Work { child: false, .. }
        ) && !resource.profile.restricted()
            && !resource.profile.chatOnly()
            && resource.profile.ownerContext()
            && resource.profile.sender().owner;
        if !validProfile {
            return Err(TurnError::forbidden("会话目标仅支持主人身份的顶层会话"));
        }
        let botFile = (request.entry == Entry::Bot)
            .then(|| request.input.sessionFile.clone())
            .flatten();
        let _ = self.inherited.set((resource, botFile));
        let readOnlyTools = policy
            .botToolPolicy(Cancellation::new())
            .map_err(turnError)?
            .readOnlyTools;

        let branch = workView.branch(history.leaf()).map_err(turnError)?;
        let existing = crate::goal::reduceGoal(&branch, workView.rows());
        let (initialEvent, initialGoal) = match goalInput {
            crate::goal::GoalTurnInput::Start { maxGoalRounds } => {
                if let Some(current) = existing
                    && !current.status.isTerminal()
                {
                    return Err(TurnError {
                        status: StatusCode::CONFLICT,
                        message: "当前会话已有未终结的目标".into(),
                        code: Some("GOAL_ALREADY_EXISTS".into()),
                    });
                }
                let created = crate::goal::GoalRecord::start(
                    request.input.text(),
                    *maxGoalRounds,
                    crate::goal::nowIso(),
                )
                .map_err(goalErrorToTurn)?;
                (crate::goal::GoalEventKind::Created, created)
            }
            crate::goal::GoalTurnInput::Resume {
                goalId,
                revision,
                maxGoalRounds,
            } => {
                let current = existing.ok_or_else(|| TurnError {
                    status: StatusCode::CONFLICT,
                    message: "目标状态已变更，请刷新后重试".into(),
                    code: Some("GOAL_CONFLICT".into()),
                })?;
                let resumed = current
                    .resume(goalId, *revision, *maxGoalRounds, crate::goal::nowIso())
                    .map_err(goalErrorToTurn)?;
                (crate::goal::GoalEventKind::Resumed, resumed)
            }
        };

        history
            .appendHost(crate::goal::encodeGoalRow(
                initialEvent,
                crate::goal::GoalActor::Owner,
                &initialGoal,
            ))
            .map_err(turnError)?;
        *self.directHistory.lock() = Some(Arc::new(Mutex::new(history)));
        let key = (self.workspace.clone(), self.file.clone());
        self.host.runs.lock().insert(key.clone(), self.own.clone());
        let _runGuard = GoalRunGuard {
            execution: self,
            key,
        };

        // 全新 Work/Harness 会话建档后先发幂等 session 帧再发 goalEvent，避免 Round 0 初始化失败或提前停止时前端缺少 sessionFile。
        output
            .emit(json!({"type": "session", "file": self.file.rsplit('/').next()}))
            .await?;
        output
            .emit(crate::goal::goalEventFrame(
                initialEvent,
                &crate::goal::projectGoal(&initialGoal, true),
            ))
            .await?;

        let mut runner = crate::goal::GoalRunner::new(initialGoal.clone(), readOnlyTools);
        let goalState = Arc::new(Mutex::new(initialGoal));
        let mut pendingDone: Option<Value> = None;
        let mut fatalErrorFrame: Option<Value> = None;

        let hasRoundZero =
            !request.input.text().is_empty() || request.input.hasReferences();
        let mut decision = if signals.leaseLost.is_cancelled() {
            fatalErrorFrame = Some(leaseLostErrorFrame());
            crate::goal::RoundDecision::Pause {
                reason: crate::goal::PauseReason::TurnError,
                summary: Some("工作区占用已被其他客户端接管".into()),
            }
        } else if signals.cancelled.is_cancelled() {
            let reason = if request.entry == Entry::Work && signals.detached.is_cancelled() {
                crate::goal::PauseReason::PageDetached
            } else {
                crate::goal::PauseReason::UserStopped
            };
            crate::goal::RoundDecision::Pause {
                reason,
                summary: None,
            }
        } else if hasRoundZero {
            let step = self
                .runOneGoalRound(
                    request,
                    signals,
                    output,
                    modelId,
                    &goalState,
                    &mut runner,
                    true,
                    request.input.text().into(),
                    NonZeroU16::new(crate::goal::maxRequestsPerRound).unwrap(),
                    None,
                    crate::approval::InitialTurnGuard::default(),
                )
                .await?;
            if let Some(done) = step.done {
                pendingDone = Some(done);
            }
            fatalErrorFrame = step.fatalErrorFrame;
            runner.afterRound(step.outcome)
        } else {
            let remaining = runner
                .goal()
                .maxGoalRequests
                .saturating_sub(runner.goal().segmentRequests);
            if remaining == 0 {
                crate::goal::RoundDecision::Pause {
                    reason: crate::goal::PauseReason::RequestBudgetReached,
                    summary: None,
                }
            } else if runner.goal().segmentRounds >= runner.goal().maxGoalRounds {
                crate::goal::RoundDecision::Pause {
                    reason: crate::goal::PauseReason::MaxRoundsReached,
                    summary: None,
                }
            } else {
                crate::goal::RoundDecision::Continue {
                    roundIndex: 1,
                    maxRequests: remaining.min(u32::from(crate::goal::maxRequestsPerRound)) as u16,
                }
            }
        };

        loop {
            match decision {
                crate::goal::RoundDecision::Terminal => {
                    let terminal = if !runner.goal().status.isTerminal()
                        && signals.leaseLost.is_cancelled()
                    {
                        fatalErrorFrame
                            .take()
                            .unwrap_or_else(leaseLostErrorFrame)
                    } else if signals.cancelled.is_cancelled() {
                        json!({"type": "done", "cancelled": true})
                    } else if let Some(errFrame) = fatalErrorFrame.take() {
                        errFrame
                    } else {
                        pendingDone.unwrap_or_else(|| json!({"type": "done"}))
                    };
                    output.emit(terminal).await?;
                    return Ok(());
                }
                crate::goal::RoundDecision::Pause { reason, summary } => {
                    let paused = runner
                        .goal()
                        .pause(reason, summary, crate::goal::nowIso());
                    let row = crate::goal::encodeGoalRow(
                        crate::goal::GoalEventKind::Paused,
                        crate::goal::GoalActor::Host,
                        &paused,
                    );
                    let persisted = match self.appendGoalRow(&request.context, &dir, file, row) {
                        Ok(()) => true,
                        Err(err) => {
                            if !matches!(
                                reason,
                                crate::goal::PauseReason::TurnError
                                    | crate::goal::PauseReason::PageDetached
                            ) {
                                return Err(turnError(err));
                            }
                            eprintln!("写入目标暂停状态失败：{err}");
                            false
                        }
                    };
                    let emittedGoal = if persisted {
                        runner.setGoal(paused.clone());
                        *goalState.lock() = paused.clone();
                        crate::goal::projectGoal(&paused, false)
                    } else {
                        // 失租等写盘失败时不虚增 revision，按磁盘实际记录投影为非运行暂停态。
                        crate::goal::projectGoal(runner.goal(), false)
                    };
                    output
                        .emit(crate::goal::goalEventFrame(
                            crate::goal::GoalEventKind::Paused,
                            &emittedGoal,
                        ))
                        .await?;
                    let terminal = if reason == crate::goal::PauseReason::TurnError {
                        fatalErrorFrame.take().unwrap_or_else(|| {
                            json!({"type": "error", "message": "服务暂时不可用，请稍后再试"})
                        })
                    } else if signals.cancelled.is_cancelled() {
                        json!({"type": "done", "cancelled": true})
                    } else {
                        pendingDone.unwrap_or_else(|| json!({"type": "done"}))
                    };
                    output.emit(terminal).await?;
                    return Ok(());
                }
                crate::goal::RoundDecision::Continue {
                    roundIndex,
                    maxRequests,
                } => {
                    if signals.leaseLost.is_cancelled() {
                        fatalErrorFrame = Some(leaseLostErrorFrame());
                        decision = crate::goal::RoundDecision::Pause {
                            reason: crate::goal::PauseReason::TurnError,
                            summary: Some("工作区占用已被其他客户端接管".into()),
                        };
                        continue;
                    }
                    if signals.cancelled.is_cancelled() {
                        let reason =
                            if request.entry == Entry::Work && signals.detached.is_cancelled() {
                                crate::goal::PauseReason::PageDetached
                            } else {
                                crate::goal::PauseReason::UserStopped
                            };
                        decision = crate::goal::RoundDecision::Pause {
                            reason,
                            summary: None,
                        };
                        continue;
                    }
                    let nextGoal = runner.goal().nextRound(crate::goal::nowIso());
                    let row = crate::goal::encodeGoalRow(
                        crate::goal::GoalEventKind::RoundStarted,
                        crate::goal::GoalActor::Host,
                        &nextGoal,
                    );
                    if let Err(err) = self.appendGoalRow(&request.context, &dir, file, row) {
                        if isLeaseLostError(&err) {
                            fatalErrorFrame = Some(leaseLostErrorFrame());
                            decision = crate::goal::RoundDecision::Pause {
                                reason: crate::goal::PauseReason::TurnError,
                                summary: Some("工作区占用已被其他客户端接管".into()),
                            };
                            continue;
                        }
                        return Err(turnError(err));
                    }
                    runner.setGoal(nextGoal.clone());
                    *goalState.lock() = nextGoal.clone();
                    output
                        .emit(crate::goal::goalEventFrame(
                            crate::goal::GoalEventKind::RoundStarted,
                            &crate::goal::projectGoal(&nextGoal, true),
                        ))
                        .await?;

                    let remainingRequests = nextGoal
                        .maxGoalRequests
                        .saturating_sub(nextGoal.segmentRequests);
                    let prompt = crate::goal::continuationPrompt(
                        &nextGoal.goalId,
                        roundIndex,
                        nextGoal.maxGoalRounds,
                        remainingRequests,
                    );
                    let meta = crate::goal::GoalRoundMeta {
                        goalId: nextGoal.goalId.clone(),
                        roundIndex,
                        maxGoalRounds: nextGoal.maxGoalRounds,
                    };
                    let limit = NonZeroU16::new(maxRequests)
                        .unwrap_or_else(|| NonZeroU16::new(1).unwrap());
                    let initialGuard =
                        crate::approval::InitialTurnGuard::fromTainted(runner.segmentTainted());
                    let step = self
                        .runOneGoalRound(
                            request,
                            signals,
                            output,
                            modelId,
                            &goalState,
                            &mut runner,
                            false,
                            prompt,
                            limit,
                            Some(meta),
                            initialGuard,
                        )
                        .await?;
                    if let Some(done) = step.done {
                        pendingDone = Some(done);
                    }
                    fatalErrorFrame = step.fatalErrorFrame;
                    decision = runner.afterRound(step.outcome);
                }
            }
        }
    }
}
#[async_trait]
impl TurnExecution for Execution {
    async fn append(&self, text: &str) -> Result<(), TurnError> {
        let steering = self
            .steering()
            .ok_or_else(|| TurnError::new(StatusCode::CONFLICT, "内核正在准备本轮会话，请稍后再发"))?;
        steering.accept(text, text.to_owned()).await?;
        if self.host.pageControl.is_some() && self.host.groupBus().hasRoom(&self.file) {
            self.host.groupBus().deliverOwnerMessage(&self.file, text, None);
        }
        Ok(())
    }
    fn steering(&self) -> Option<Arc<crate::steering::Steering>> {
        self.handles.lock().as_ref().map(|h| h.steering.clone())
    }
    fn relayedMessage(&self) -> bool {
        self.relay.load(Ordering::Acquire)
    }
    async fn appendToMember(
        &self,
        member: &str,
        text: &str,
        context: &RequestContext,
    ) -> Result<(), TurnError> {
        self.directAppend(member, text, context).await
    }
    fn appendableChild(&self) -> bool {
        self.childFile.load(Ordering::Acquire)
    }
    fn groupStatus(&self, session: &str, run: &str, data: &Value) -> Result<(), TurnError> {
        if !self
            .pages
            .lock()
            .as_ref()
            .is_some_and(|p| p.target.sessionId == session && p.target.runId == run)
        {
            return Err(TurnError::ended());
        }
        let text = data["content"]
            .as_str()
            .filter(|v| !v.trim().is_empty() && v.len() <= 131072)
            .ok_or_else(|| TurnError::bad("群发言无效"))?;
        let member = data["speakerFile"]
            .as_str()
            .ok_or_else(|| TurnError::bad("缺少群成员"))?;
        let registry = readJson(&self.workspace, "bots.json").map_err(turnError)?;
        if !registry["bots"][&self.file]["members"]
            .as_array()
            .is_some_and(|list| list.iter().any(|f| f == member))
        {
            return Err(TurnError::forbidden("群成员已变更"));
        }
        let speaker = data["speaker"]
            .as_str()
            .ok_or_else(|| TurnError::bad("缺少成员名称"))?;
        let at = data["timestamp"]
            .as_str()
            .ok_or_else(|| TurnError::bad("缺少成员发言时间"))?;
        let id=self.writer().ok_or_else(TurnError::ended)?.append(json!({"type":"custom","customType":"codaStatusReply","data":{"speaker":speaker,"speakerFile":member,"content":text,"timestamp":at}})).map_err(turnError)?;
        self.send(json!({"type":"statusReply","id":id,"speaker":speaker,"speakerFile":member,"content":text,"at":at})).map_err(turnError)
    }
    fn pendingQuestion(&self) -> bool {
        self.pages.lock().as_ref().is_some_and(|p| {
            self.host
                .interactions
                .questionPending(&p.target.sessionId, &p.target.runId)
        })
    }
    async fn record(&self, event: &Value, receipt: Option<Uuid>) -> Result<(), TurnError> {
        self.tracker.lock().track(event);
        if event["type"] == "userMessage" {
            self.accepted.store(true, Ordering::Release);
        }
        if let Some(id) = receipt {
            if self.recorded.lock().as_ref() == Some(&id) {
                return Ok(());
            }
            let mut data = json!({"requestId":id});
            if event["type"] == "userMessage" {
                data["messageId"] = event["id"].clone();
            }
            let row = json!({"type":"custom","customType":"codaRequestReceipt","data":data});
            if let Some(writer) = self.writer() {
                writer.append(row).map_err(turnError)?;
            } else if let Some(h) = self.directHistory.lock().as_ref() {
                h.lock().appendHost(row).map_err(turnError)?;
            } else {
                return Err(TurnError::ended());
            }
        }
        Ok(())
    }
    async fn run(
        &self,
        request: &TurnRequest,
        signals: &TurnSignals,
        output: &mut TurnOutput,
    ) -> Result<(), TurnError> {
        if request.input.directTo.is_some() {
            return self.direct(request, signals, output).await;
        }
        if let Some(goalInput) = &request.input.goal {
            return self.runGoal(request, goalInput, signals, output).await;
        }
        let (dir, file) = self.directory(&request.context).map_err(turnError)?;
        let history=if request.input.sessionFile.is_none(){dir.create(file,None,&[])}else{match dir.take(file,Selection::Last){Err(KernelError("ENOENT")) if self.file.starts_with("devices/")=>dir.create(file,None,&[json!({"type":"custom","customType":"codaRestrictedThread","data":{"bot":file}}),json!({"type":"session_info","name":"受限设备对话"})]),other=>other}}.map_err(turnError)?;
        if let Some(bg) = &request.background
            && bg.wasAccepted(&history.work().map_err(turnError)?)
        {
            return Ok(());
        }
        let modelId = request
            .input
            .modelId
            .as_deref()
            .ok_or_else(|| TurnError::bad("请选择模型"))?;
        let (tx, mut rx) = mpsc::channel(256);
        self.setSink(tx.clone());
        let future = self.drive(
            &request.context,
            signals.clone(),
            history,
            modelId,
            request.input.thinkingLevel.as_deref(),
            Some(request),
            request.input.text().into(),
            None,
            tx,
        );
        tokio::pin!(future);
        let result = loop {
            tokio::select! {biased;Some(event)=rx.recv()=>output.emit(event).await?,finished=&mut future=>break finished}
        };
        while let Ok(event) = rx.try_recv() {
            output.emit(event).await?;
        }
        let (mut history, result) = result.map_err(turnError)?;
        if request.input.resendFrom.is_some() {
            history
                .finishResend(self.accepted.load(Ordering::Acquire), "newApi", modelId)
                .map_err(turnError)?;
        }
        if signals.cancelled.is_cancelled()
            && result.as_ref().err().is_some_and(|e| {
                e.downcast_ref::<KernelError>()
                    .is_some_and(|e| matches!(e.0, "ABORTED" | "CANCELLED"))
            })
        {
            return Ok(());
        }
        result.map_err(turnError)
    }
}
