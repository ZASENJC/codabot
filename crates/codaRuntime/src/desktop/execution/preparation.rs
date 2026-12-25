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
            let mut previous = match owned {
                Some(view) => view,
                None => history.work()?,
            };
            // 过往的例行任务只把最近的汇报留给模型。会话已近大小上限时跳过，不因此挡住这一轮。
            let nextRoutine = opts
                .request
                .and_then(|r| r.background.as_ref())
                .is_some_and(|bg| {
                    bg.relay.kind == crate::delegation::background::RelayKind::Timer && !bg.resumed
                });
            let branch = previous.branch(history.leaf())?;
            let mut edits = crate::context::routineEdits(&branch, !nextRoutine);
            edits.extend(crate::context::locationEdits(&branch, &edits));
            drop(branch);
            if !edits.is_empty() {
                match history.appendHostBatch(edits) {
                    Ok(()) => previous = history.work()?,
                    Err(KernelError("EFBIG")) => {
                        tracing::warn!("会话接近大小上限，未收起过往例行任务与位置坐标")
                    }
                    Err(error) => return Err(error.into()),
                }
            }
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
    ) -> Option<catalog::Collaboration> {
        if self.entry != Entry::Bot
            || !profile.ownerContext()
            || profile.chatOnly()
            || self.child.is_some()
        {
            return None;
        }
        let depth = self
            .request
            .and_then(|r| r.background.as_ref())
            .and_then(|b| b.depth)
            .unwrap_or(0);
        let cloudRelay = match &ctx.source {
            RequestSource::Relay(scope) => scope.split_once(':').map(|(tenant, userId)| {
                crate::delegation::background::CloudRelay {
                    tenant: tenant.to_owned(),
                    userId: userId.to_owned(),
                }
            }),
            _ => None,
        };
        Some(catalog::Collaboration { depth, cloudRelay })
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
    pub(super) fn turnResources(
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
        directory: HistoryDirectory,
        profile: &Profile,
        resumed: Option<WorkChild>,
    ) -> Result<(Delegation, Option<HistoryReader>)> {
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
            && resumed.is_none()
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
        if let Some(child) = resumed {
            route = route.withChild(child)?;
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
        let resumed = if child.is_none() && isChild {
            Some(slot.withRef(|history| Ok(WorkChild::resume(history, &signals.cancelled)?))?)
        } else {
            None
        };
        let (delegated, parentHistory) =
            self.delegation(ctx, &opts, directory, &resource.profile, resumed)?;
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
        let collab = opts.collaboration(ctx, &resource.profile);
        let mcpPinned = self
            .mcpCanvas
            .lock()
            .as_ref()
            .map(|binding| binding.pinned.clone());
        let scope = catalog::Scope::capture(&self.host, Some(ctx)).await;
        let standing = if child.is_none() {
            self.standingGrants(opts.request, botFile.as_deref(), &policy)
        } else {
            None
        };
        let catalog = catalog::open(
            catalog::CatalogInput {
                standing,
                scope,
                file: botFile,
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
                model: Some(model.clone()),
                policy: policy.clone(),
                pages,
                ownerWords: words,
                loadedGroups: groups,
                delegation: Some(Arc::new(delegated.clone())),
                allowedTools: child.map(|c| c.tools.clone()),
                collab,
                pinnedWorkPage: mcpPinned,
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
        host.goal = opts.goalHandle.take();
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
                && parentHistory.is_some()
                && resource.profile.hasHarnessShell()
                && resource.profile.hasQuestion()
                && ctx.localDesktopPage
                && ctx.lease.as_deref().is_some_and(|id| !id.is_empty())
                && host.goal.is_none()
                && linkTurn.is_none()
                && opts.request.is_some_and(|request| {
                    request.entry == Entry::Work
                        && request.background.is_none()
                        && request.input.harness
                        && request.input.linkMessageId.is_none()
                        && request.input.goal.is_none()
                        && request.input.resendFrom.is_none()
                })
                && crate::productState::isHarnessEnabled(&self.host.data);
        }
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
            extraction: emitter.extractionTuple(),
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
