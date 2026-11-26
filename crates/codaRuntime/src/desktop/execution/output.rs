use super::*;
pub(super) struct Original {
    pub(super) receipt: Option<Uuid>,
    pub(super) recorded: Arc<Mutex<Option<Uuid>>>,
    pub(super) public: Option<Value>,
    pub(super) background: Option<crate::delegation::background::BackgroundTurn>,
}
pub(super) struct OutputHost {
    files: ScopedFiles,
    policy: Arc<BotPolicy>,
    vision: bool,
    bot: bool,
    tx: mpsc::Sender<Value>,
    started: Instant,
    pub(super) route: Option<Delegation>,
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
            route: None,
            history: OnceLock::new(),
            original: Default::default(),
            extraction: None,
        }
    }
}
#[async_trait]
impl DriverHost for OutputHost {
    async fn emit(&self, mut v: Value) -> Result<()> {
        if v["type"] == "userMessage"
            && let Some(original) = self.original.lock().take()
        {
            let h = self.history.get().context("未打开原生历史")?;
            let id = v["id"].as_str().context("用户消息缺少标识")?;
            if let Some(receipt) = original.receipt {
                h.append(json!({"type":"custom","customType":"codaRequestReceipt","data":{"requestId":receipt,"messageId":id}}))?;
                *original.recorded.lock() = Some(receipt);
            }
            if let Some(bg) = original.background {
                h.append(bg.sourceRow(id))?;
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
            eprintln!("整理压缩摘要失败：{e}");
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
        match self.host.policy.callBot(
            PolicyInput::ProgressNote(ProgressInput {
                steps: steps.try_into()?,
                elapsedMs: self.host.started.elapsed().as_millis() as u64,
                allowStatusReply: Some(self.host.started.elapsed() > Duration::from_secs(30)),
                canPlan: false,
                hasTodoPlan,
            }),
            Cancellation::new(),
        )? {
            PolicyOutput::ProgressNote(note) => Ok(note),
            _ => bail!("无效的进度策略结果"),
        }
    }
}
