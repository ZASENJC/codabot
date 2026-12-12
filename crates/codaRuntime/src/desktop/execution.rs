#[cfg(feature = "harness")]
mod link;
mod goal;
mod output;
mod sidecar;
use super::goal::ParentRecovery;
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

pub(super) struct Execution {
    pub(super) host: DesktopHost,
    pub(super) workspace: PathBuf,
    pub(super) file: String,
    pub(super) directHistory: Mutex<Option<Arc<Mutex<History>>>>,
    fallbackView: Mutex<Option<(WorkHistory, Option<String>)>>,
    pub(super) mcpCanvas: Mutex<Option<McpCanvasBinding>>,
    recorded: Arc<Mutex<Option<Uuid>>>,
    inherited: OnceLock<(super::resources::Resources, Option<String>)>,
    parentRecovery: OnceLock<ParentRecovery>,
    replayGate: OnceLock<Arc<crate::history::RecoveryGate>>,
    own: Weak<Self>,
    handles: Mutex<Option<DriverHandles>>,
    sink: Mutex<Option<mpsc::Sender<Value>>>,
    tracker: Mutex<EventTracker>,
    pages: Mutex<Option<Pages>>,
    relay: AtomicBool,
    pub(super) childFile: AtomicBool,
    accepted: AtomicBool,
    pub(super) isBot: AtomicBool,
    pub(super) startedAtMs: i64,
    /// 会话目标续跑循环正在运行（含轮间）；普通回合为 false，目标快照只在此时投影为运行中。
    goalRunning: AtomicBool,
}
impl Execution {
    pub(super) fn new(host: DesktopHost, workspace: PathBuf, file: String) -> Arc<Self> {
        let startedAtMs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0);
        Arc::new_cyclic(|w| Self {
            host,
            workspace,
            file,
            directHistory: Default::default(),
            fallbackView: Default::default(),
            mcpCanvas: Default::default(),
            recorded: Default::default(),
            inherited: OnceLock::new(),
            parentRecovery: OnceLock::new(),
            replayGate: OnceLock::new(),
            own: w.clone(),
            handles: Default::default(),
            sink: Default::default(),
            tracker: Default::default(),
            pages: Default::default(),
            relay: AtomicBool::new(false),
            childFile: AtomicBool::new(false),
            accepted: AtomicBool::new(false),
            isBot: AtomicBool::new(false),
            startedAtMs,
            goalRunning: AtomicBool::new(false),
        })
    }
    pub(super) fn goalRunning(&self) -> bool {
        self.goalRunning.load(Ordering::Acquire)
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
    /// 持有 `directHistory` 锁期间按 `dh -> fv -> tracker` 顺序原子读取快照，与 `resetRoundTransientState` 配对消除轮界竞态。
    fn snapshotUnderDirectLock(
        &self,
        workFallback: Option<(WorkHistory, Option<String>)>,
        useFallbackView: bool,
    ) -> Result<Option<ActiveView>> {
        let dh = self.directHistory.lock();
        if let Some(h) = dh.as_ref() {
            let h = h.lock();
            return Ok(Some((
                h.work()?,
                h.leaf().map(str::to_owned),
                self.liveMessages(),
            )));
        }
        if let Some((work, leaf)) = workFallback {
            return Ok(Some((work, leaf, self.liveMessages())));
        }
        if useFallbackView {
            let fv = self.fallbackView.lock();
            if let Some((work, leaf)) = fv.as_ref() {
                return Ok(Some((work.clone(), leaf.clone(), self.liveMessages())));
            }
        }
        Ok(None)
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
        if let Some(snapshot) = self.snapshotUnderDirectLock(None, false)? {
            return Ok(Some(snapshot));
        }
        if let Some(w) = self.writer() {
            return match w.view() {
                Ok((work, leaf)) => self.snapshotUnderDirectLock(Some((work, leaf)), false),
                Err(err) => match self.snapshotUnderDirectLock(None, true)? {
                    Some(snapshot) => Ok(Some(snapshot)),
                    None => Err(err),
                },
            };
        }
        self.snapshotUnderDirectLock(None, true)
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
        // 活跃委派本身尚未回执；只传递跨回合恢复时附带的祖先约束。
        if let Some(guard) = self.parentRecovery.get() {
            let _ = childExec.parentRecovery.set(guard.clone());
        }
        if let Some(gate) = self.replayGate.get() {
            let _ = childExec.replayGate.set(gate.clone());
        }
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
                },
            )
            .await?;
        Ok((
            outcome.history.context("会话历史缺失")?,
            outcome.result,
        ))
    }
    /// 权限连接器：IM 主人回合与例行任务运行（后台、无提问通道）按来源装配长期授权查询与待批。
    #[cfg(feature = "bot")]
    fn standingGrants(
        &self,
        request: Option<&crate::turn::TurnRequest>,
        file: Option<&str>,
        policy: &Arc<BotPolicy>,
    ) -> Option<Arc<dyn crate::approval::StandingGrants>> {
        use crate::{delegation::background::RelayKind, permissionConnector::GrantSource};
        let bg = request?.background.as_ref()?;
        if bg.restricted {
            return None;
        }
        let source = match (&bg.connector, &bg.routineId) {
            (Some(chat), _) => {
                let sender = bg.sender.as_ref().filter(|s| s.owner)?;
                let prefix = format!("{}:", chat.plugin);
                GrantSource::Connector {
                    connector: chat.plugin.clone(),
                    chatType: chat.chatType.clone(),
                    targetId: chat.targetId.clone(),
                    senderId: sender.id.strip_prefix(&prefix).unwrap_or(&sender.id).to_owned(),
                    senderName: sender.name.clone(),
                    messageId: chat.messageId.clone(),
                    text: bg.intent.clone().unwrap_or_default(),
                    senderUnion: chat.senderUnion.clone(),
                }
            }
            (None, Some(routineId)) if bg.relay.kind == RelayKind::Timer => GrantSource::Routine {
                routineId: routineId.clone(),
                title: bg.relay.name.clone(),
            },
            _ => return None,
        };
        crate::permissionConnector::DesktopStandingGrants::new(
            self.host.data.clone(),
            policy.clone(),
            self.host.clone(),
            file?,
            source,
        )
        .map(|grants| grants as Arc<dyn crate::approval::StandingGrants>)
    }

    #[cfg(not(feature = "bot"))]
    fn standingGrants(
        &self,
        _request: Option<&crate::turn::TurnRequest>,
        _file: Option<&str>,
        _policy: &Arc<BotPolicy>,
    ) -> Option<Arc<dyn crate::approval::StandingGrants>> {
        None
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
        let allowLocalConnectorModel = matches!(ctx.source, RequestSource::Local)
            && opts
                .request
                .and_then(|r| r.background.as_ref())
                .is_some_and(|bg| bg.connector.is_some() && !bg.restricted && bg.cloudRelay.is_none());
        let model = self
            .host
            .bindModelWithAccess(
                ctx,
                &self.workspace,
                modelId,
                None,
                allowLocalConnectorModel,
                &signals.cancelled,
            )
            .await?;
        let files =
            Leases::open(&self.workspace, self.host.workspaceClient(&self.workspace, ctx))?
                .scope("")?;
        let mut attachments = if let Some(r) = opts.request {
            let saved = if let Some(id) = r.input.resendFrom.as_deref() {
                slot.withMut(|history| Ok(history.startResend(id)?))?
            } else {
                vec![]
            };
            inputs::content(&files, &r.input, &saved)?
        } else {
            inputs::Content {
                model: text.clone(),
                attachments: vec![],
                mentions: vec![],
                media: vec![],
            }
        };
        // startResend 在切叶前已核实原分支，此处持锁核实本次实际运行的叶。
        let (sessionId, workView, persisted) = slot.withRef(|history| {
            let work = history.work()?;
            let gate = work.recoveryGate(history.leaf())?;
            // 同一段内主人不能更改决议。子代理只共享防重指纹，不持有决议或许可。
            self.replayGate.get_or_init(|| Arc::new(gate));
            Ok((history.id().to_owned(), work, history.file().is_some()))
        })?;
        let (directory, _) = self.directory(ctx)?;
        if child.is_none() && let Some(parent) = workView.parentSession() {
            let _ = self.parentRecovery.set(ParentRecovery::new(&directory, parent));
        }
        if let Some(guard) = self.parentRecovery.get() {
            guard.check()?;
        }
        let target = RunTarget {
            sessionId,
            runId: Uuid::new_v4().to_string(),
        };
        // 远程联调：来信回合按编号认领原文并从第一步起带污点；联调会话的真人回合也登记（接管随会话延续）
        #[cfg(feature = "harness")]
        let linkTurn = if child.is_none() {
            link::begin(&self.host, opts.request, &self.workspace, &self.file, &target.runId)?
        } else {
            None
        };
        #[cfg(feature = "harness")]
        let linkRecord = linkTurn.as_ref().and_then(|l| l.start.as_ref()).map(|start| {
            attachments.model = start.prompt.clone();
            start.record.clone()
        });
        #[cfg(not(feature = "harness"))]
        let linkRecord: Option<Value> = None;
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
        base = base.withWorkTopLevel(isWorkTopLevel);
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
        let collab = (isBot
            && resource.profile.ownerContext()
            && !resource.profile.chatOnly()
            && child.is_none())
        .then(|| {
            let background = opts.request.and_then(|r| r.background.as_ref());
            let mut value =
                json!({"file":botFile,"depth":background.and_then(|b|b.depth).unwrap_or(0)});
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
        let standing = if child.is_none() {
            self.standingGrants(opts.request, botFile.as_deref(), &policy)
        } else {
            None
        };
        let catalog = catalog::open(
            catalog::CatalogInput {
                standing,
                data: self.host.data.clone(),
                bots: self.host.bots.clone(),
                file: botFile,
                bundleTools: self.host.bundleTools.clone(),
                protectedRoots: self.host.protectedRoots.clone(),
                openDocuments: self.host.openDocuments(),
                profile: resource.profile.clone(),
                target: target.clone(),
                fileGrant: resource.fileGrant,
                memory: resource.memory.clone().map(|m| {
                    let store = match &resource.qqChat {
                        Some(qq) if qq.tool => qq.store.clone(),
                        _ => self.host.memory.clone(),
                    };
                    (store, m)
                }),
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
                initialGuard: if linkRecord.is_some() {
                    crate::approval::InitialTurnGuard::remoteOrigin()
                } else {
                    opts.initialGuard
                },
                goal: opts.goalHandle.clone(),
                services: resource.profile.hasHarnessShell().then(|| {
                    crate::shell::services::Owner {
                        workspace: self.workspace.clone(),
                        file: self.file.clone(),
                    }
                }),
                extraHostTools: Vec::new(),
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
                resource.qqSection,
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
        self.isBot.store(isBot, Ordering::Release);
        let mut host = OutputHost::new(
            files,
            policy.clone(),
            model.description().vision,
            isBot,
            tx.clone(),
        );
        host.route = Some(delegated);
        host.parentRecovery = self.parentRecovery.get().cloned();
        if child.is_some() || isChild {
            host.inheritedReplay = self.replayGate.get().cloned();
        }
        host.tracksRecovery = persisted
            && child.is_none()
            && !isChild
            && !self.host.isMobile()
            && !self.file.contains('/')
            && !self.host.isGroupBotFile(&self.file);
        #[cfg(feature = "harness")]
        {
            // 目标续轮可能复用上一轮的 Profile。只接收本次桌面页面直接提交的普通工作区消息。
            host.allowReadPair = host.tracksRecovery
                && isWorkTopLevel
                && resource.profile.hasHarnessShell()
                && resource.profile.hasQuestion()
                && ctx.localDesktopPage
                && ctx.lease.as_deref().is_some_and(|id| !id.is_empty())
                && opts.goalHandle.is_none()
                && linkTurn.is_none()
                && opts.request.is_some_and(|request| {
                    request.entry == Entry::Work
                        && request.background.is_none()
                        && request.input.harness
                        && request.input.linkMessageId.is_none()
                        && request.input.goal.is_none()
                        && request.input.resendFrom.is_none()
                })
                && crate::routes::workbench::isHarnessEnabled(&self.host.data);
        }
        host.extraction = if isForkChild || opts.skipExtraction {
            None
        } else if let Some(qq) = resource.qqChat {
            qq.extraction.map(|m| (qq.store, m, model.clone()))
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
            link: linkRecord,
            goalRound: opts.goalRound,
        }));
        let emitter = Arc::new(host);
        let prevLeaf = slot.withRef(|history| Ok(history.leaf().map(str::to_owned)))?;
        let sidecarPlan = sidecar::SidecarTurnPlan::prepare(sidecar::SidecarPrepare {
            exec: self,
            ctx,
            profile: &resource.profile,
            req: opts.request.filter(|_| !opts.skipExtraction),
            isChildTurn: child.is_some() || isChild,
            emitter: &emitter,
            prevLeaf: prevLeaf.as_deref(),
        });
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
        let resolvedModelId = model.description().modelId.as_str();
        let mut modelOption = json!({"modelId":resolvedModelId});
        if let Some((p, id)) = resolvedModelId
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
        catalog.attach(handles.clone())?;
        *self.handles.lock() = Some(handles);
        let key = (self.workspace.clone(), self.file.clone());
        if opts.manageRegistration
            && let Some(arc) = self.own.upgrade()
        {
            self.host.registerRun(key.clone(), arc);
        }
        if let Some(ref plan) = sidecarPlan {
            plan.onTurnStarted();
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
        #[cfg(feature = "harness")]
        if let Some(turn) = linkTurn {
            turn.finish(
                finished.as_ref().ok(),
                &approval.turnGuard(),
                signals.cancelled.is_cancelled(),
                result.as_ref().err().map(|e| e.to_string()),
            );
        }
        if finished.is_ok() || !opts.manageRegistration {
            self.handles.lock().take();
        }
        if opts.manageRegistration {
            self.host.runs.lock().remove(&key);
        }
        self.pages.lock().take();
        if let Some(plan) = sidecarPlan {
            plan.finish(
                &self.workspace,
                &finished,
                result.is_ok(),
                approval.isTainted(),
            );
        }
        let hist = finished?;
        let history = if opts.manageRegistration {
            slot.putBack(hist)
        } else {
            Some(hist)
        };
        Ok(DriveOutcome {
            history,
            result,
            tainted: approval.isTainted(),
            ownerDenied: approval.ownerDenied(),
        })
    }
}
#[async_trait]
impl TurnExecution for Execution {
    fn preflightHistory(&self, request: &TurnRequest) -> Result<(), TurnError> {
        self.host.preflightHistory(request, &self.workspace, &self.file)
    }

    async fn append(&self, text: &str) -> Result<(), TurnError> {
        let steering = self
            .steering()
            .ok_or_else(|| TurnError::new(StatusCode::CONFLICT, "内核正在准备本轮会话，请稍后再发"))?;
        steering.accept(text, text.to_owned()).await?;
        Ok(())
    }
    fn steering(&self) -> Option<Arc<crate::steering::Steering>> {
        self.handles.lock().as_ref().map(|h| h.steering.clone())
    }
    fn relayedMessage(&self) -> bool {
        self.relay.load(Ordering::Acquire)
    }
    fn appendableChild(&self) -> bool {
        self.childFile.load(Ordering::Acquire)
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
        // D7：单聊 Bot 回合与群聊成员共享同一 ActivityRegistry 互斥表。
        // 后台触发（messageBot / 定时任务 / 外部连接器）用 tryAcquire 立即返回 409 EBUSY；
        // 主人 1v1 页面回合用 acquireOrWait 可取消等待成员手头步骤收尾。
        let _activityLease = if request.entry == Entry::Bot && !self.file.starts_with("devices/") {
            let kind = match &request.background {
                Some(bg) if bg.connector.is_some() => crate::activity::ActivityKind::Connector,
                Some(bg)
                    if bg.relay.kind == crate::delegation::background::RelayKind::Timer =>
                {
                    crate::activity::ActivityKind::Timer
                }
                Some(_) => crate::activity::ActivityKind::RelayBot,
                None => crate::activity::ActivityKind::SingleChat,
            };
            let holder = crate::activity::ActivityHolder {
                kind,
                ownerId: self.file.clone(),
                label: None,
            };
            if request.background.is_some() {
                let lease = self
                    .host
                    .activity()
                    .tryAcquire(&self.file, holder)
                    .map_err(|busy| TurnError {
                        status: StatusCode::CONFLICT,
                        message: busy.to_string(),
                        code: Some("EBUSY".into()),
                    })?;
                Some(lease)
            } else {
                match self
                    .host
                    .activity()
                    .acquireOrWait(&self.file, holder, &signals.cancelled)
                    .await
                {
                    Ok(lease) => Some(lease),
                    // 等同一个 Coda 在群聊里收尾时主人点了停止：这条消息还没落盘，报错让页面保留并可重发，不静默丢弃。
                    Err(crate::activity::ActivityWaitError::Cancelled) => {
                        return Err(TurnError {
                            status: StatusCode::CONFLICT,
                            message: "这个 Coda 正在群聊里执行任务，这条消息没有发出，请稍后重发"
                                .into(),
                            code: Some("EBUSY".into()),
                        });
                    }
                }
            }
        } else {
            None
        };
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
        // 全新会话建档后立即告诉页面档名（之后 drive 里还会再发一次，页面按档名幂等处理）：
        // 绑定模型等步骤失败时页面已记住这个会话，重发沿用它，不会每失败一次就在会话列表里多留一个空会话。
        if request.input.sessionFile.is_none() {
            output
                .emit(json!({"type":"session","file":self.file.rsplit('/').next()}))
                .await?;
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
