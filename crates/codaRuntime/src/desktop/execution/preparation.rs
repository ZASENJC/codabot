//! 回合准备。保留调用方的历史锁和授权边界，装配目录之前只留下本轮需要的值。
use super::*;
use crate::{
    desktop::{
        children::{Children, Parent},
        resources::Resources,
    },
    history::{
        HistoryReader,
        work::{branchStats, modelSelection},
    },
    profile::{Entry as ProfileEntry, Profile},
};

struct PreparedHistory {
    stats: Value,
    groups: Vec<String>,
    goal: Option<String>,
    previousContext: Option<String>,
}

impl HistorySlot<'_> {
    fn content(
        &mut self,
        files: &ScopedFiles,
        opts: &DriveOptions<'_>,
    ) -> Result<inputs::Content> {
        let Some(request) = opts.request else {
            return Ok(inputs::Content {
                model: opts.text.to_owned(),
                attachments: vec![],
                mentions: vec![],
                media: vec![],
            });
        };
        let saved = if let Some(id) = request.input.resendFrom.as_deref() {
            self.withMut(|history| Ok(history.startResend(id)?))?
        } else {
            vec![]
        };
        inputs::content(files, &request.input, &saved)
    }

    fn prepare(
        &mut self,
        initial: WorkHistory,
        opts: &DriveOptions<'_>,
        showGoal: bool,
    ) -> Result<PreparedHistory> {
        // 普通回合独占历史。续跑在两次加锁之间允许写入，必须用锁内的新视图。
        let owned = matches!(self, Self::Owned(_)).then_some(initial);
        self.withMut(|history| {
            let previous = match owned {
                Some(view) => view,
                None => history.work()?,
            };
            let branch = previous.branch(history.leaf())?;
            let stats = branchStats(&branch);
            let (_, model) = modelSelection(&branch);
            let modelChanged = model.and_then(Value::as_str) != Some(opts.modelId);
            let reasoning = json!({
                "thinkingLevel": opts.thinking,
                "contextWindow": opts.contextWindow,
                "maxOutputTokens": opts.maxOutputTokens
            });
            // 切换模型后总要跟一条当前推理参数，避免沿用上一个模型的记录。
            let reasoningChanged = modelChanged
                || branch
                    .iter()
                    .rev()
                    .find(|row| row["customType"] == "codaReasoning")
                    .map(|row| &row["data"])
                    != Some(&reasoning);
            if modelChanged {
                history.appendHost(
                    json!({"type":"model_change","provider":"newApi","modelId":opts.modelId}),
                )?;
            }
            if reasoningChanged {
                history.appendHost(
                    json!({"type":"custom","customType":"codaReasoning","data":reasoning}),
                )?;
            }

            // 只有写入后才需要校验新叶，未变更时沿用已经解析的分支。
            let refreshed;
            let (view, branch) = if reasoningChanged {
                refreshed = history.work()?;
                (&refreshed, refreshed.branch(history.leaf())?)
            } else {
                (&previous, branch)
            };
            let groups = crate::tools::loadedToolGroups(branch.iter().copied());
            let goal = if showGoal {
                crate::goal::reduceGoal(&branch, view.rows())
                    .and_then(|goal| crate::goal::runtimeContextSection(&goal))
            } else {
                None
            };
            let previousContext = branch
                .into_iter()
                .rev()
                .take_while(|row| row["type"] != "compaction")
                .find(|row| row["customType"] == "codaRuntimeContext")
                .and_then(|row| row["details"]["body"].as_str())
                .map(str::to_owned);
            Ok(PreparedHistory {
                stats,
                groups,
                goal,
                previousContext,
            })
        })
    }

    fn updateContext(
        &mut self,
        mut sections: Vec<String>,
        goal: Option<String>,
        previous: Option<&str>,
    ) -> Result<()> {
        sections.extend(goal);
        let body = sections
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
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
            self.withMut(|history| {
                history.appendHost(json!({"type":"custom_message","customType":"codaRuntimeContext","content":content,"display":false,"details":{"body":body}}))?;
                Ok(())
            })?;
        }
        Ok(())
    }
}

impl DriveOptions<'_> {
    async fn bindModel(
        &self,
        exec: &Execution,
        ctx: &RequestContext,
        cancel: &CancellationToken,
    ) -> Result<Arc<crate::model::BoundModel>> {
        let allowLocalConnectorModel = matches!(ctx.source, RequestSource::Local)
            && self
                .request
                .and_then(|r| r.background.as_ref())
                .is_some_and(|bg| {
                    bg.connector.is_some() && !bg.restricted && bg.cloudRelay.is_none()
                });
        exec.host
            .bindModelWithAccess(
                ctx,
                &exec.workspace,
                self.modelId,
                None,
                allowLocalConnectorModel,
                cancel,
            )
            .await
    }
    fn original(
        &mut self,
        exec: &Execution,
        attachments: &inputs::Content,
        linkRecord: Option<Value>,
    ) -> Original {
        let public = if !attachments.attachments.is_empty() || !attachments.mentions.is_empty() {
            Some(
                json!({"content":self.text,"attachments":attachments.attachments,"mentions":attachments.mentions}),
            )
        } else {
            None
        };
        Original {
            receipt: self.request.and_then(|r| r.input.clientRequestId),
            recorded: exec.recorded.clone(),
            public,
            background: self.request.and_then(|r| r.background.clone()),
            link: linkRecord,
            goalRound: self.goalRound.take(),
        }
    }

    /// 任务正文和成员说明可由模型或团队包生成，不能充当已验主人的授权依据。
    fn ownerWords(&self, profile: &Profile) -> Vec<String> {
        let Some(request) = self.request else {
            return vec![];
        };
        match &request.background {
            Some(bg) => bg.intent.clone().into_iter().collect(),
            None if profile.ownerContext() && profile.sender().owner => {
                vec![request.input.text().to_owned()]
            }
            None => vec![],
        }
    }

    fn collaboration(
        &self,
        ctx: &RequestContext,
        profile: &Profile,
        botFile: Option<&str>,
    ) -> Option<Value> {
        if self.entry != Entry::Bot
            || !profile.ownerContext()
            || profile.chatOnly()
            || self.child.is_some()
        {
            return None;
        }
        let background = self.request.and_then(|r| r.background.as_ref());
        let mut value =
            json!({"file": botFile, "depth": background.and_then(|b| b.depth).unwrap_or(0)});
        if let RequestSource::Relay(scope) = &ctx.source
            && let Some((tenant, userId)) = scope.split_once(':')
        {
            value["cloudRelay"] = json!({"tenant":tenant,"userId":userId});
        }
        Some(value)
    }

    fn runOptions(
        &self,
        modelId: &str,
        runId: &str,
        system: &str,
        content: &inputs::Content,
    ) -> Result<RunOptions> {
        let model = match modelId
            .strip_prefix("custom:")
            .and_then(|s| s.split_once(':'))
        {
            Some((provider, id)) => json!({"modelId": id, "customProviderId": provider}),
            None => json!({"modelId": modelId}),
        };
        Ok(serde_json::from_value(json!({
            "model": model,
            "content": content.runContent(),
            "runId": runId,
            "systemPrompt": system,
            "thinkingLevel": self.thinking.map(|v| if v == "ultra" { "xhigh" } else { v }),
            "contextWindow": self.contextWindow,
            "maxOutputTokens": self.maxOutputTokens
        }))?)
    }
}

impl Execution {
    fn turnResources(
        &self,
        ctx: &RequestContext,
        request: Option<&TurnRequest>,
        work: &WorkHistory,
        policy: &BotPolicy,
    ) -> Result<(Resources, Option<String>)> {
        if let Some(inherited) = self.inherited.get() {
            return Ok(inherited.clone());
        }
        let mut resource = self.host.resources(
            ctx,
            &self.workspace,
            request.map(|r| (r, work)),
            policy,
            work.parentSession().is_some(),
        )?;
        if request.is_none() && self.mcpCanvas.lock().is_some() {
            resource.profile.bindMcpCanvas();
        }
        let file = request
            .filter(|r| r.entry == Entry::Bot)
            .and_then(|r| r.input.sessionFile.clone());
        let _ = self.inherited.set((resource.clone(), file.clone()));
        Ok((resource, file))
    }

    fn delegation(
        &self,
        ctx: &RequestContext,
        opts: &DriveOptions<'_>,
        slot: &HistorySlot<'_>,
        profile: &Profile,
        isChild: bool,
        cancel: &CancellationToken,
    ) -> Result<(Delegation, Option<HistoryReader>)> {
        let (directory, _) = self.directory(ctx)?;
        let children = Arc::new(Children::new(
            Parent::Turn(self.own.clone()),
            ctx.clone(),
            opts.modelId.into(),
            opts.thinking.map(str::to_owned),
        ));
        // 子回合已带有父回合分配的路由，无需再次扫描团队目录。
        if let Some(child) = opts.child {
            return Ok((child.routing.withHost(children), None));
        }
        let top = matches!(profile.entry(), ProfileEntry::Work { child: false, .. })
            && !isChild
            && profile.ownerContext();
        let reader = top.then(HistoryReader::new);
        let mut route = Delegation::work(
            self.workspace.to_string_lossy().into_owned(),
            directory,
            self.file.clone(),
            json!({"modelId":opts.modelId,"providerId":"newApi","thinkingLevel":opts.thinking}),
            vec![],
            children,
        );
        if self.host.pageControl.is_some() {
            route = route.withTeams(crate::registry::teams::listEnabledTeams(&self.host.data));
        }
        if let Some(reader) = &reader {
            route = route.withHistory(reader.clone());
        }
        route = route.withWorkTopLevel(top);
        if isChild {
            let resumed = slot.withRef(|history| Ok(WorkChild::resume(history, cancel)?))?;
            route = route.withChild(resumed)?;
        }
        Ok((route, reader))
    }

    pub(super) async fn openTurn(
        &self,
        ctx: &RequestContext,
        signals: &TurnSignals,
        mut slot: HistorySlot<'_>,
        tx: &mpsc::Sender<Value>,
        mut opts: DriveOptions<'_>,
    ) -> Result<OpenTurn> {
        let continuation = matches!(slot, HistorySlot::Direct(_)) && opts.request.is_none();
        let child = opts.child;
        let model = opts.bindModel(self, ctx, &signals.cancelled).await?;
        let files = Leases::open(
            &self.workspace,
            self.host.workspaceClient(&self.workspace, ctx),
        )?
        .scope("")?;
        let attachments = slot.content(&files, &opts)?;
        let (sessionId, workView) =
            slot.withRef(|history| Ok((history.id().to_owned(), history.work()?)))?;
        let target = RunTarget {
            sessionId,
            runId: Uuid::new_v4().to_string(),
        };
        #[cfg(feature = "harness")]
        let mut attachments = attachments;
        // 远程联调：来信回合按编号认领原文并从第一步起带污点；联调会话的真人回合也登记（接管随会话延续）
        #[cfg(feature = "harness")]
        let linkTurn = if child.is_none() {
            link::begin(
                &self.host,
                opts.request,
                &self.workspace,
                &self.file,
                &target.runId,
            )?
        } else {
            None
        };
        #[cfg(feature = "harness")]
        let linkRecord = linkTurn
            .as_ref()
            .and_then(|l| l.start.as_ref())
            .map(|start| {
                attachments.model = start.prompt.clone();
                start.record.clone()
            });
        #[cfg(not(feature = "harness"))]
        let linkRecord: Option<Value> = None;
        let policy = Arc::new(BotPolicy::start()?);
        let isChild = workView.parentSession().is_some();
        let isForkChild = child.is_some_and(|c| c.forked)
            || (isChild
                && workView
                    .subAgentInfo()
                    .is_some_and(|r| r["data"]["context"].as_str() == Some("fork")));
        self.childFile.store(isChild, Ordering::Release);
        let (resource, botFile) = self.turnResources(ctx, opts.request, &workView, &policy)?;
        let pages = self.pages(ctx, signals, &resource.profile, &target, tx.clone());
        let (delegated, parentHistory) = self.delegation(
            ctx,
            &opts,
            &slot,
            &resource.profile,
            isChild,
            &signals.cancelled,
        )?;
        let showGoal = !isChild
            && child.is_none()
            && resource.profile.ownerContext()
            && !resource.profile.restricted()
            && !resource.profile.chatOnly();
        let preparation::PreparedHistory {
            stats,
            groups,
            goal,
            previousContext,
        } = slot.prepare(workView, &opts, showGoal)?;

        let words = opts.ownerWords(&resource.profile);
        let isBot = opts.entry == Entry::Bot;
        let collab = opts.collaboration(ctx, &resource.profile, botFile.as_deref());
        let mcpPinned = self
            .mcpCanvas
            .lock()
            .as_ref()
            .map(|binding| binding.pinned.clone());
        let access = self.host.catalogAccess(ctx);
        let accountScope = self.host.pluginAccountScope().await;
        let standing = if child.is_none() {
            self.standingGrants(opts.request, botFile.as_deref(), &policy)
        } else {
            None
        };
        let catalog = catalog::open(
            catalog::CatalogInput {
                standing,
                roots: self.host.catalogRoots(),
                file: botFile,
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
                ownerWords: words,
                loadedGroups: groups,
                delegation: Some(Arc::new(delegated.clone())),
                allowedTools: child.map(|c| c.tools.clone()),
                collab,
                plugins: self.host.plugins.clone(),
                pinnedWorkPage: mcpPinned,
                accountScope,
                access: Some(access),
                source: ctx.source.clone(),
                lease: ctx.lease.clone(),
                initialGuard: if linkRecord.is_some() {
                    crate::approval::InitialTurnGuard::remoteOrigin()
                } else {
                    std::mem::take(&mut opts.initialGuard)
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
        let (system, sections) = self
            .host
            .prompt(
                &self.workspace,
                &resource.profile,
                resource.identity,
                resource.pinned,
                resource.qqSection,
                &policy,
                !catalog.tools.isEmpty(),
            )
            .await?;
        slot.updateContext(sections, goal, previousContext.as_deref())?;
        self.isBot.store(isBot, Ordering::Release);
        let mut host = OutputHost::new(
            files,
            policy.clone(),
            model.description().vision,
            isBot,
            tx.clone(),
        );
        host.route = Some(delegated);
        host.extraction = if isForkChild || continuation {
            None
        } else if let Some(qq) = resource.qqChat {
            qq.extraction.map(|m| (qq.store, m, model.clone()))
        } else {
            resource
                .memory
                .map(|m| (self.host.memory.clone(), m, model.clone()))
        };
        host.original = Mutex::new(Some(opts.original(self, &attachments, linkRecord)));
        let emitter = Arc::new(host);
        let prevLeaf = slot.withRef(|history| Ok(history.leaf().map(str::to_owned)))?;
        let sidecarPlan = sidecar::SidecarTurnPlan::prepare(sidecar::SidecarPrepare {
            exec: self,
            ctx,
            profile: &resource.profile,
            req: opts.request,
            isChildTurn: child.is_some() || isChild,
            emitter: &emitter,
            prevLeaf: prevLeaf.as_deref(),
        });
        let config = DriverConfig {
            approval: catalog.approval.clone(),
            target: if isBot {
                EventTarget::Bot
            } else {
                EventTarget::Agent
            },
            maxRequests: opts.maxRequests,
            runId: target.runId.clone(),
            autoCompact: child.is_none() || isChild,
        };
        let runOpts = opts.runOptions(
            &model.description().modelId,
            &target.runId,
            &system,
            &attachments,
        )?;
        ensure!(!signals.cancelled.is_cancelled(), KernelError("ABORTED"));
        ensure!(
            model.description().toolCalls || catalog.tools.isEmpty(),
            "MODEL_TOOLS_UNSUPPORTED"
        );
        let history = slot.intoHistory()?;
        let driver = Driver::open(
            history,
            model,
            config,
            catalog.tools.clone(),
            emitter.clone(),
            signals.cancelled.clone(),
        )?;
        let handles = driver.handles();
        if let Some(reader) = &parentHistory {
            let viewHistory = handles.history.clone();
            reader.bind(Arc::new(move || viewHistory.view()));
        }
        let binding = UnbindHistory(parentHistory);
        let _ = emitter.history.set(handles.history.clone());
        catalog.attach(handles.clone())?;
        *self.handles.lock() = Some(handles);
        Ok(OpenTurn {
            _binding: binding,
            driver,
            options: runOpts,
            catalog,
            stats,
            sidecar: sidecarPlan,
            #[cfg(feature = "harness")]
            link: linkTurn,
        })
    }
}
