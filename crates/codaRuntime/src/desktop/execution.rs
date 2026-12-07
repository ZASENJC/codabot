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

#[derive(Clone)]
pub(super) struct McpCanvasBinding {
    pub info: Value,
    pub caller: Arc<dyn CanvasCaller>,
    pub pinned: (String, Uuid),
}

struct SidecarTurnPlan {
    store: Arc<crate::memory::MemoryStore>,
    context: crate::memory::MemoryContext,
    model: Arc<crate::model::BoundModel>,
    prevLeaf: Option<String>,
    sessionKey: String,
    scopeKey: String,
    sessionRelDir: String,
    sessionFileName: String,
    leaseClient: String,
}

fn turnBranchTainted(history: &History, prevLeaf: Option<&str>) -> bool {
    let Ok(work) = history.work() else {
        return false;
    };
    let Ok(branch) = work.branch(history.leaf()) else {
        return false;
    };
    let startIdx = match prevLeaf {
        Some(prev) => match branch
            .iter()
            .rposition(|row| row["id"].as_str() == Some(prev))
        {
            Some(idx) => idx + 1,
            None => return false,
        },
        None => 0,
    };
    let mut callNames: HashMap<&str, &str> = HashMap::new();
    for &row in &branch[startIdx..] {
        if row["type"].as_str() == Some("message")
            && row["message"]["role"].as_str() == Some("assistant")
            && let Some(blocks) = row["message"]["content"].as_array()
        {
            for block in blocks {
                if block["type"].as_str() == Some("toolCall")
                    && let Some(callId) = block["id"]
                        .as_str()
                        .or_else(|| block["callId"].as_str())
                        .filter(|s| !s.is_empty())
                    && let Some(name) = block["name"].as_str().filter(|s| !s.is_empty())
                {
                    callNames.insert(callId, name);
                }
            }
        }
    }
    for &row in &branch[startIdx..] {
        if row["type"].as_str() != Some("message")
            || row["message"]["role"].as_str() != Some("toolResult")
        {
            continue;
        }
        let message = &row["message"];
        let callId = message["toolCallId"]
            .as_str()
            .or_else(|| message["callId"].as_str())
            .filter(|s| !s.is_empty());
        let Some(toolName) = message["toolName"]
            .as_str()
            .or_else(|| message["name"].as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| callId.and_then(|id| callNames.get(id).copied()))
        else {
            continue;
        };
        let details = message.get("details").cloned().unwrap_or(Value::Null);
        let isError = message["isError"].as_bool();
        let toolResult = coda_contracts::KernelToolResult {
            content: vec![],
            details: coda_contracts::KernelJson(details),
            is_error: isError,
        };
        if crate::approval::remoteTainted(toolName, &toolResult) {
            return true;
        }
    }
    false
}

pub(super) struct Execution {
    pub(super) host: DesktopHost,
    pub(super) workspace: PathBuf,
    pub(super) file: String,
    pub(super) directHistory: Mutex<Option<Arc<Mutex<History>>>>,
    pub(super) mcpCanvas: Mutex<Option<McpCanvasBinding>>,
    recorded: Arc<Mutex<Option<Uuid>>>,
    inherited: OnceLock<(super::resources::Resources, Option<String>)>,
    own: Weak<Self>,
    handles: Mutex<Option<DriverHandles>>,
    sink: OnceLock<mpsc::Sender<Value>>,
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
            mcpCanvas: Default::default(),
            recorded: Default::default(),
            inherited: OnceLock::new(),
            own: w.clone(),
            handles: Default::default(),
            sink: OnceLock::new(),
            tracker: Default::default(),
            pages: Default::default(),
            relay: AtomicBool::new(false),
            childFile: AtomicBool::new(false),
            accepted: AtomicBool::new(false),
        })
    }
    pub(super) fn setSink(&self, tx: mpsc::Sender<Value>) {
        let _ = self.sink.set(tx);
    }
    pub(super) fn setInherited(&self, resources: super::resources::Resources) {
        let _ = self.inherited.set((resources, None));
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
        self.writer().map(|w| w.view()).transpose()
    }
    pub(super) fn writer(&self) -> Option<DriverHistory> {
        self.handles.lock().as_ref().map(|h| h.history.clone())
    }
    pub(super) fn send(&self, v: Value) -> Result<()> {
        self.sink
            .get()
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
        let _ = childExec.sink.set(tx.clone());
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
        mut history: History,
        modelId: &str,
        thinking: Option<&str>,
        req: Option<&TurnRequest>,
        text: String,
        child: Option<ChildTurn>,
        tx: mpsc::Sender<Value>,
    ) -> Result<(History, Result<()>)> {
        let model = self
            .host
            .bindModel(ctx, &self.workspace, modelId, None, &signals.cancelled)
            .await?;
        let files =
            Leases::open(&self.workspace, self.host.workspaceClient(&self.workspace, ctx))?
                .scope("")?;
        let attachments = if let Some(r) = req {
            let saved = if let Some(id) = r.input.resendFrom.as_deref() {
                history.startResend(id)?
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
        let target = RunTarget {
            sessionId: history.id().to_owned(),
            runId: Uuid::new_v4().to_string(),
        };
        let policy = Arc::new(BotPolicy::start()?);
        let workView = history.work()?;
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
            let mut r = self
                .host
                .resources(ctx, &self.workspace, &history, req, &policy, isChild)?;
            if req.is_none()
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
            let f = req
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
        let forkPreview = isWorkTopLevel && req.is_some_and(|r| r.input.subagentForkPreview);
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
            base.withChild(WorkChild::resume(&history, &signals.cancelled)?)?
        } else {
            base
        };
        let previous = history.work()?;
        let prior = previous.detail(
            self.file.rsplit('/').next().unwrap_or(&self.file),
            history.leaf(),
        )?;
        if prior["modelId"] != modelId {
            history
                .appendHost(json!({"type":"model_change","provider":"newApi","modelId":modelId}))?;
        }
        let config = req.map(|r| &r.input);
        let reasoning = json!({"thinkingLevel":thinking,"contextWindow":config.and_then(|i|i.contextWindow),"maxOutputTokens":config.and_then(|i|i.maxOutputTokens)});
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
        let groups = run.loadedToolGroups(history.leaf())?;
        // 任务正文和成员说明可由模型或团队包生成，不能充当已验主人的授权依据。
        let words = req.map_or_else(Vec::new, |request| match &request.background {
            Some(bg) => bg.intent.clone().into_iter().collect(),
            None if resource.profile.ownerContext() && resource.profile.sender().owner => {
                vec![request.input.text().to_owned()]
            }
            None => vec![],
        });
        let collab = req
            .filter(|r| r.entry == Entry::Bot && resource.profile.ownerContext() && child.is_none())
            .map(|r| {
                let background = r.background.as_ref();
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
                canvas: req
                    .and_then(|r| r.input.canvas.clone())
                    .or(mcpCanvasInfo),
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
                initialGuard: child
                    .as_ref()
                    .map(|c| c.initialGuard.clone())
                    .unwrap_or_default(),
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
        let (system, sections) = self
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
        let body = sections
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let previous = run
            .branch(history.leaf())?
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
            history.appendHost(json!({"type":"custom_message","customType":"codaRuntimeContext","content":content,"display":false,"details":{"body":body}}))?;
        }
        let mut host = OutputHost::new(
            files,
            policy.clone(),
            model.description().vision,
            req.is_some_and(|r| r.entry == Entry::Bot),
            tx.clone(),
        );
        host.route = Some(delegated);
        host.extraction = if isForkChild {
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
            receipt: req.and_then(|r| r.input.clientRequestId),
            recorded: self.recorded.clone(),
            public,
            background: req.and_then(|r| r.background.clone()),
        }));
        let emitter = Arc::new(host);
        let sidecarPlan = (!self.host.isMobile()
            && child.is_none()
            && !isChild
            && !crate::memory::isScienceWorkspaceDir(&self.workspace)
            && resource.profile.ownerContext()
            && resource.profile.sender().owner
            && req.is_some_and(|r| r.background.is_none())
            && matches!(ctx.source, RequestSource::Local | RequestSource::Relay(_))
            && !self.file.starts_with("devices/")
            && !self.file.starts_with("groups/"))
        .then(|| emitter.extractionTuple())
        .flatten()
        .filter(|(_, memCtx, _)| crate::memory::sidecar::isEligibleContext(memCtx))
        .map(|(store, memCtx, boundModel)| {
            let prevLeaf = history.leaf().map(str::to_owned);
            let sessionKey = crate::memory::normalizeSessionKey(&self.workspace, &self.file);
            let scopeKey = crate::memory::sidecar::primaryScopeKey(&memCtx);
            let (subDir, fileName) = self.file.rsplit_once('/').unwrap_or(("", &self.file));
            let sessionRelDir = if subDir.is_empty() {
                ".agent/sessions".to_owned()
            } else {
                format!(".agent/sessions/{subDir}")
            };
            let leaseClient = self.host.workspaceClient(&self.workspace, ctx).to_owned();
            SidecarTurnPlan {
                store,
                context: memCtx,
                model: boundModel,
                prevLeaf,
                sessionKey,
                scopeKey,
                sessionRelDir,
                sessionFileName: fileName.to_owned(),
                leaseClient,
            }
        });
        let config = DriverConfig {
            approval: catalog.approval.clone(),
            target: if req.is_some_and(|r| r.entry == Entry::Bot) {
                EventTarget::Bot
            } else {
                EventTarget::Agent
            },
            maxRequests: NonZeroU16::new(64).unwrap(),
            runId: target.runId.clone(),
            autoCompact: child.as_ref().is_none_or(|_| isChild),
        };
        let opt = req.map(|r| &r.input);
        let mut modelOption = json!({"modelId":modelId});
        if let Some((p, id)) = modelId
            .strip_prefix("custom:")
            .and_then(|s| s.split_once(':'))
        {
            modelOption = json!({"modelId":id,"customProviderId":p});
        }
        let opts: RunOptions = serde_json::from_value(
            json!({"model":modelOption,"content":attachments.runContent(),"runId":target.runId,"systemPrompt":system,"thinkingLevel":thinking.map(|v|if v=="ultra"{"xhigh"}else{v}),"contextWindow":opt.and_then(|v|v.contextWindow),"maxOutputTokens":opt.and_then(|v|v.maxOutputTokens)}),
        )?;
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
        self.host.runs.lock().insert(key.clone(), self.own.clone());
        if let Some(ref plan) = sidecarPlan {
            plan.store.sidecar().notifyTurnStarted(&plan.sessionKey);
        }
        let result = async {
            tx.send(json!({"type":"session","file":self.file.rsplit('/').next()}))
                .await?;
            tx.send(json!({"type":"stats","stats":prior["stats"]}))
                .await?;
            driver.run(opts).await
        }
        .await;
        let finished = driver.finish().await;
        if finished.is_ok() {
            self.handles.lock().take();
        }
        self.host.runs.lock().remove(&key);
        self.pages.lock().take();
        if let Some(plan) = sidecarPlan {
            if let Ok(ref finHistory) = finished {
                let endLeaf = finHistory.leaf().map(str::to_owned);
                let tainted = turnBranchTainted(finHistory, plan.prevLeaf.as_deref());
                if tainted || result.is_ok() {
                    plan.store
                        .sidecar()
                        .registerTurn(crate::memory::SidecarTurnEnd {
                            store: plan.store.clone(),
                            sessionKey: plan.sessionKey,
                            scopeKey: plan.scopeKey,
                            workspace: self.workspace.clone(),
                            sessionRelDir: plan.sessionRelDir,
                            sessionFileName: plan.sessionFileName,
                            leaseClient: plan.leaseClient,
                            context: plan.context,
                            model: plan.model,
                            prevLeaf: plan.prevLeaf,
                            endLeaf,
                            tainted,
                        });
                } else {
                    plan.store
                        .sidecar()
                        .resumeIdleTimerIfPending(&plan.sessionKey);
                }
            } else {
                plan.store
                    .sidecar()
                    .resumeIdleTimerIfPending(&plan.sessionKey);
            }
        }
        Ok((finished?, result))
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
        let _ = self.sink.set(tx.clone());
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
