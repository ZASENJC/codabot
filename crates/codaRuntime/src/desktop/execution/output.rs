use super::*;
pub(super) struct Original {
    pub(super) receipt: Option<Uuid>,
    pub(super) recorded: Arc<Mutex<Option<Uuid>>>,
    pub(super) public: Option<Value>,
    pub(super) background: Option<crate::delegation::background::BackgroundTurn>,
    /// 远程联调来信（harnessRemoteLinkDesign §9.2）：记为 `codaLinkMessage`，界面显示原文与来源，模型看到带来源说明的正文。
    pub(super) link: Option<Value>,
    pub(super) goalRound: Option<crate::goal::GoalRoundMeta>,
}
pub(super) struct OutputHost {
    files: ScopedFiles,
    policy: Arc<BotPolicy>,
    vision: bool,
    bot: bool,
    tx: mpsc::Sender<Value>,
    started: Instant,
    progress: Mutex<crate::policy::ProgressTrackerState>,
    pub(super) route: Option<Delegation>,
    pub(super) goal: Option<Arc<crate::goal::ActiveGoalRound>>,
    pub(super) tracksRecovery: bool,
    pub(super) allowReadPair: bool,
    pub(super) parentRecovery: Option<ParentRecovery>,
    pub(super) inheritedReplay: Option<Arc<crate::history::RecoveryGate>>,
    pub(super) history: OnceLock<DriverHistory>,
    pub(super) original: Mutex<Option<Original>>,
    pub(super) extraction: Option<(
        Arc<crate::memory::MemoryStore>,
        crate::memory::MemoryContext,
        Arc<crate::model::BoundModel>,
    )>,
}
impl OutputHost {
    pub(super) fn new(
        files: ScopedFiles,
        policy: Arc<BotPolicy>,
        vision: bool,
        bot: bool,
        tx: mpsc::Sender<Value>,
    ) -> Self {
        Self {
            files,
            policy,
            vision,
            bot,
            tx,
            started: Instant::now(),
            progress: Default::default(),
            route: None,
            goal: None,
            tracksRecovery: false,
            allowReadPair: false,
            parentRecovery: None,
            inheritedReplay: None,
            history: OnceLock::new(),
            original: Default::default(),
            extraction: None,
        }
    }

    pub(super) fn extractionTuple(
        &self,
    ) -> Option<(
        Arc<crate::memory::MemoryStore>,
        crate::memory::MemoryContext,
        Arc<crate::model::BoundModel>,
    )> {
        self.extraction
            .as_ref()
            .map(|(store, ctx, model)| (store.clone(), ctx.clone(), model.clone()))
    }
}
#[async_trait]
impl DriverHost for OutputHost {
    fn requestLimit(&self, max: NonZeroU16) -> Result<NonZeroU16> {
        self.goal.as_ref().map_or(Ok(max), |goal| goal.remaining())
    }

    fn allowReadPair(&self) -> bool {
        self.allowReadPair
    }

    fn tracksRecovery(&self) -> bool {
        self.tracksRecovery
    }

    fn checkInheritedReplay(&self, name: &str, params: &Value) -> crate::history::Result<()> {
        if let Some(gate) = &self.inheritedReplay {
            gate.checkReplay(name, params)?;
        }
        // 直接恢复的子会话及其委派在每次审批、实际派发前均由 beforeAction 重读父链。
        if let Some(guard) = &self.parentRecovery {
            guard.checkReplay(name, params)?;
        }
        Ok(())
    }

    async fn beforeAction(&self, cancel: &CancellationToken) -> Result<()> {
        ensure!(!cancel.is_cancelled(), KernelError("ABORTED"));
        if let Some(guard) = &self.parentRecovery {
            guard.check()?;
        }
        Ok(())
    }

    async fn reserveGeneration(&self) -> Result<()> {
        if let Some(guard) = &self.parentRecovery {
            guard.check()?;
        }
        if let Some(goal) = &self.goal {
            goal.reserveGeneration().await?;
        }
        Ok(())
    }

    async fn emit(&self, mut v: Value) -> Result<()> {
        if v["type"] == "userMessage"
            && let Some(original) = self.original.lock().take()
        {
            let h = self.history.get().context("未打开原生历史")?;
            let id = v["id"].as_str().context("用户消息缺少标识")?.to_owned();
            let id = id.as_str();
            if let Some(receipt) = original.receipt {
                h.append(json!({"type":"custom","customType":"codaRequestReceipt","data":{"requestId":receipt,"messageId":id}}))?;
                *original.recorded.lock() = Some(receipt);
            }
            if let Some(bg) = original.background {
                h.append(bg.sourceRow(id))?;
            }
            if let Some(meta) = original.goalRound {
                h.append(crate::goal::encodeGoalRoundRow(id, &meta))?;
                v["goalRound"] = json!(meta);
            }
            if let Some(mut data) = original.link {
                data["messageId"] = json!(id);
                h.append(json!({"type":"custom","customType":"codaLinkMessage","data":data}))?;
                v["content"] = data["content"].clone();
                v["link"] = json!({"kind":data["kind"],"source":data["source"],"hostId":data["hostId"]});
            }
            if let Some(mut data) = original.public {
                data["messageId"] = json!(id);
                h.append(json!({"type":"custom","customType":"codaUserMessage","data":data}))?;
                for k in ["content", "attachments", "mentions"] {
                    v[k] = data[k].clone();
                }
            }
        }
        self.tx.send(v).await?;
        Ok(())
    }
    fn projection(
        &self,
        history: DriverHistory,
    ) -> Result<(ProjectionOptions, Box<dyn ProjectionHost + Send + '_>)> {
        Ok((
            ProjectionOptions {
                vision: self.vision,
                prune: true,
                progress: self.bot,
                nowMs: chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
                    .timestamp_millis(),
            },
            Box::new(Project {
                host: self,
                history,
            }),
        ))
    }
    fn stopping(&self) -> bool {
        self.route.as_ref().is_some_and(Delegation::waiting)
    }
    fn compactEvent(&self, e: CompactEvent<'_>) {
        if let CompactEvent::Saved(_, summary) = e
            && let Some((store, ctx, model)) = &self.extraction
            && let Err(e) = super::memory::afterCompaction(
                store.clone(),
                ctx.clone(),
                model.clone(),
                self.policy.clone(),
                summary,
            )
        {
            tracing::warn!("整理压缩摘要失败：{e}");
        }
    }
}
struct Project<'a> {
    host: &'a OutputHost,
    history: DriverHistory,
}
impl ProjectionHost for Project<'_> {
    fn files(&self) -> &ScopedFiles {
        &self.host.files
    }
    fn appendCustom(&mut self, kind: &str, data: Value) -> Result<()> {
        self.history
            .append(json!({"type":"custom","customType":kind,"data":data}))?;
        Ok(())
    }
    fn snapshotImage(
        &mut self,
        id: &str,
        rel: &str,
        mime: &str,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        ensure!(!cancel.is_cancelled(), "已取消");
        inputs::snapshotImage(self.files(), id, rel, mime)
    }
    fn nextProgressNote(
        &mut self,
        steps: usize,
        hasTodoPlan: bool,
        _: i64,
    ) -> Result<Option<String>> {
        let currentState = self.host.progress.lock().clone();
        match self.host.policy.callBot(
            PolicyInput::ProgressNote(ProgressInput {
                steps: steps.try_into()?,
                elapsedMs: self.host.started.elapsed().as_millis() as u64,
                allowStatusReply: Some(self.host.started.elapsed() > Duration::from_secs(30)),
                canPlan: false,
                hasTodoPlan,
                state: currentState,
            }),
            Cancellation::new(),
        )? {
            PolicyOutput::ProgressNote(evaluated) => {
                *self.host.progress.lock() = evaluated.state;
                Ok(evaluated.note)
            }
            _ => bail!("无效的进度策略结果"),
        }
    }
}

/// 内存成员没有可打开的子文件。只将需要页面处理的交互与对应工具块映入父流，
/// 每个成员使用独立的显示 ID；真正用于答卡的随机 callId 及宿主来源绑定保持原样。
pub(super) struct MemberEvents {
    member: String,
    tools: HashMap<String, Value>,
    questions: HashMap<String, Value>,
    visible: HashSet<String>,
}
impl MemberEvents {
    pub(super) fn new(member: String) -> Self {
        Self {
            member,
            tools: HashMap::new(),
            questions: HashMap::new(),
            visible: HashSet::new(),
        }
    }
    pub(super) fn forward(&mut self, mut event: Value) -> Result<Vec<Value>> {
        match event["type"].as_str() {
            Some("question") => {
                let raw = event["toolCallId"]
                    .as_str()
                    .context("成员提问缺少工具编号")?
                    .to_owned();
                let displayed = format!("{}/{}", self.member, raw);
                event["toolCallId"] = json!(displayed);
                if let Some(tool) = self.tools.get(&raw) {
                    self.visible.insert(raw);
                    Ok(vec![tool.clone(), event])
                } else {
                    self.questions.insert(raw, event);
                    Ok(vec![])
                }
            }
            Some("tool") => {
                let raw = event["tool"]["id"]
                    .as_str()
                    .context("成员工具缺少编号")?
                    .to_owned();
                let displayed = format!("{}/{}", self.member, raw);
                event["blockId"] = json!(displayed);
                event["tool"]["id"] = json!(displayed);
                let active = event["tool"]["status"] == "running";
                if active {
                    self.tools
                        .entry(raw.clone())
                        .or_insert_with(|| event.clone());
                }
                let mut out = Vec::new();
                if let Some(question) = self.questions.remove(&raw) {
                    self.visible.insert(raw.clone());
                    out.push(event);
                    out.push(question);
                } else if self.visible.contains(&raw) {
                    out.push(event);
                }
                if !active {
                    self.visible.remove(&raw);
                    self.tools.remove(&raw);
                }
                Ok(out)
            }
            Some("canvasCall" | "workbenchCall") => Ok(vec![event]),
            _ => Ok(vec![]),
        }
    }
}
