#[cfg(feature = "harness")]
mod link;
#[cfg(feature = "harness")]
mod localKernel;
mod goal;
mod output;
mod preparation;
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
    pub caller: Arc<dyn CanvasCaller>,
    pub pinned: (String, Uuid),
}

pub(super) struct DriveOptions<'a> {
    modelId: &'a str,
    thinking: Option<&'a str>,
    text: &'a str,
    child: Option<&'a ChildTurn>,
    entry: Entry,
    request: Option<&'a TurnRequest>,
    maxRequests: NonZeroU16,
    goalRound: Option<crate::goal::GoalRoundMeta>,
    goalHandle: Option<Arc<crate::goal::ActiveGoalRound>>,
    initialGuard: crate::approval::InitialTurnGuard,
    contextWindow: Option<u32>,
    maxOutputTokens: Option<u32>,
}

impl<'a> DriveOptions<'a> {
    pub(super) fn prompt(modelId: &'a str, thinking: Option<&'a str>, text: &'a str) -> Self {
        Self {
            modelId,
            thinking,
            text,
            child: None,
            entry: Entry::Work,
            request: None,
            maxRequests: NonZeroU16::new(crate::goal::maxRequestsPerRound).unwrap(),
            goalRound: None,
            goalHandle: None,
            initialGuard: Default::default(),
            contextWindow: None,
            maxOutputTokens: None,
        }
    }

    fn fromRequest(request: &'a TurnRequest, modelId: &'a str, text: &'a str) -> Self {
        Self {
            entry: request.entry,
            request: Some(request),
            contextWindow: request.input.contextWindow,
            maxOutputTokens: request.input.maxOutputTokens,
            ..Self::prompt(modelId, request.input.thinkingLevel.as_deref(), text)
        }
    }
}

struct DriveOutcome {
    history: History,
    result: Result<()>,
    tainted: bool,
    ownerDenied: bool,
}

enum HistorySlot<'a> {
    Owned(Box<History>),
    Direct(&'a Execution),
}

impl HistorySlot<'_> {
    fn withRef<T>(&self, f: impl FnOnce(&History) -> Result<T>) -> Result<T> {
        match self {
            Self::Owned(history) => f(history),
            Self::Direct(exec) => exec.withDirectHistory(f),
        }
    }

    fn withMut<T>(&mut self, f: impl FnOnce(&mut History) -> Result<T>) -> Result<T> {
        match self {
            Self::Owned(history) => f(history),
            Self::Direct(exec) => exec.withDirectHistoryMut(f),
        }
    }

    /// 驱动只接管一次历史。目标续跑在驱动绑定前仍需给并发读者提供最近的视图。
    fn intoHistory(self) -> Result<History> {
        match self {
            Self::Owned(history) => Ok(*history),
            Self::Direct(exec) => {
                let mut dh = exec.directHistory.lock();
                let slot = dh.take().context("会话历史不可用")?;
                let history = Arc::try_unwrap(slot)
                    .map(Mutex::into_inner)
                    .map_err(|_| anyhow!("会话历史正在使用中"))?;
                *exec.fallbackView.lock() =
                    Some((history.work()?, history.leaf().map(str::to_owned)));
                Ok(history)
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
    pub(super) own: Weak<Self>,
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
/// 开始执行前已完成绑定的资源。目录持有运行期的工具状态，读者守卫在退出和取消时解除绑定。
struct OpenTurn {
    _binding: UnbindHistory,
    driver: Driver,
    options: RunOptions,
    catalog: catalog::OpenedCatalog,
    stats: Value,
    sidecar: Option<sidecar::SidecarTurnPlan>,
    #[cfg(feature = "harness")]
    link: Option<link::LinkTurn>,
}

struct UnbindHistory(Option<crate::history::HistoryReader>);
impl Drop for UnbindHistory {
    fn drop(&mut self) {
        if let Some(reader) = &self.0 {
            reader.unbind();
        }
    }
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
        let page = match kind {
            PageKind::Canvas => p.channels.canvas.clone(),
            PageKind::Workbench => p.channels.workbench.as_ref().map(|(v, _)| v.clone()),
            // 手机查询按来源直接结算，不经页面通道。
            PageKind::Device => None,
        }?;
        if page.primaryWorkbench() {
            if !ctx.localDesktopPage
                || !ctx.localOwner
                || !matches!(ctx.source, RequestSource::Local)
            {
                return None;
            }
        } else if ctx.source != p.source || ctx.lease != p.lease {
            return None;
        }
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
            let mut channel = PageChannel::new(
                hub.clone(),
                owner.clone(),
                if kind == PageKind::Device {
                    ctx.questionOrigin()
                } else {
                    ctx.source.clone()
                },
                kind,
                sink.clone(),
                signals.pageReleased.clone(),
            );
            if kind == PageKind::Workbench
                && let Some(permit) = &ctx.botPermit
            {
                channel.usePrimary(self.host.operationRouter(), permit.revoked.clone());
            }
            Arc::new(channel)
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
            // 只有获准的手机回合延迟到实际执行窗口领取时核验租约。手机自己不能选择桌面租约。
            if context.botPermit.is_none() {
                Leases::assertWrite(&cwd, context.lease.as_deref()).map_err(|e| match e {
                    StorageError::Lost => {
                        "该工程正被其他客户端占用，无法在后台操作工作台（leaseLost）".to_owned()
                    }
                    _ => e.to_string(),
                })?;
            }
            Ok(cwd.to_string_lossy().into_owned())
        });
        let mcpCaller = self.mcpCanvas.lock().as_ref().map(|b| b.caller.clone());
        let channels = Arc::new(PageInteractions {
            question: profile.hasQuestion().then(|| {
                Arc::new(
                    QuestionChannel::new(
                        hub.clone(),
                        owner.clone(),
                        ctx.questionOrigin(),
                        sink.clone(),
                        signals.questionsReleased.clone(),
                        signals.cancelled.clone(),
                    )
                    .withHarnessEpoch(ctx.harnessEpoch),
                )
            }),
            canvas: (profile.hasCanvas() && mcpCaller.is_none()).then(|| page(PageKind::Canvas)),
            canvasCaller: profile.hasCanvas().then_some(mcpCaller).flatten(),
            workbench: profile
                .hasWorkbenchBridge()
                .then(|| (page(PageKind::Workbench), authorize)),
            device: profile.hasDevice().then(|| page(PageKind::Device)),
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
        let mut inherited = self.inherited.get().context("委派缺少父权限")?.clone();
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
        let routing = &child.routing;
        let mut finalText = String::new();
        let mut status = "completed".to_owned();
        let run = childExec.drive(
            ctx,
            signals,
            history,
            tx,
            DriveOptions {
                child: Some(&child),
                initialGuard: child.initialGuard.clone(),
                ..DriveOptions::prompt(modelId, thinking, &child.prompt)
            },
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

    pub(super) async fn drive(
        &self,
        ctx: &RequestContext,
        signals: TurnSignals,
        history: History,
        tx: mpsc::Sender<Value>,
        opts: DriveOptions<'_>,
    ) -> Result<(History, Result<()>)> {
        let slot = HistorySlot::Owned(Box::new(history));
        let outcome = self.driveWith(ctx, signals, slot, tx, opts).await?;
        Ok((outcome.history, outcome.result))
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
        self.host.standingGrants(policy.clone(), file?, source)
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

    async fn driveWith(
        &self,
        ctx: &RequestContext,
        signals: TurnSignals,
        slot: HistorySlot<'_>,
        tx: mpsc::Sender<Value>,
        opts: DriveOptions<'_>,
    ) -> Result<DriveOutcome> {
        // 目标续跑由外层登记整个循环，普通回合只登记驱动存活的区间。
        let manageRegistration = matches!(slot, HistorySlot::Owned(_));
        let turn = self.openTurn(ctx, &signals, slot, &tx, opts).await?;
        let registration = manageRegistration.then(|| self.host.runs.register(self));
        if let Some(ref plan) = turn.sidecar {
            plan.onTurnStarted();
        }
        let result = async {
            tx.send(json!({"type":"session","file":self.file.rsplit('/').next()}))
                .await?;
            tx.send(json!({"type":"stats","stats":turn.stats}))
                .await?;
            turn.driver.run(turn.options).await
        }
        .await;
        let finished = turn.driver.finish().await;
        let approval = &turn.catalog.approval;
        #[cfg(feature = "harness")]
        if let Some(link) = turn.link {
            link.finish(
                finished.as_ref().ok(),
                &approval.turnGuard(),
                signals.cancelled.is_cancelled(),
                result.as_ref().err().map(|e| e.to_string()),
            );
        }
        if finished.is_ok() || !manageRegistration {
            self.handles.lock().take();
        }
        drop(registration);
        self.pages.lock().take();
        if let Some(plan) = turn.sidecar {
            plan.finish(
                &self.workspace,
                finished.as_ref().ok(),
                result.is_ok(),
                approval.isTainted(),
            );
        }
        Ok(DriveOutcome {
            history: finished?,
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
    #[cfg(feature = "harness")]
    fn harnessOwner(&self) -> Option<Owner> {
        if self.isBot.load(Ordering::Acquire) || self.childFile.load(Ordering::Acquire) {
            return None;
        }
        self.pages.lock().as_ref().map(|p| Owner {
            directory: self.workspace.clone(),
            sessionId: p.target.sessionId.clone(),
            runId: p.target.runId.clone(),
        })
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
            *self.recorded.lock() = Some(id);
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
        #[cfg(feature = "harness")]
        if let Some(kernel) = request.input.localKernel.as_deref() {
            return self.runLocalKernel(kernel, history, request, signals, output).await;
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
            tx,
            DriveOptions::fromRequest(request, modelId, request.input.text()),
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
