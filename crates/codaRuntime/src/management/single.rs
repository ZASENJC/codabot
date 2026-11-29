//! 单次弹窗持有一个内存历史，独占的临时工作目录只在本会话关闭时删除。
use crate::context::projection::{ProjectionHost, ProjectionOptions};
use crate::{
    approval::TurnApproval,
    dispatch::RequestContext,
    driver::{Driver, DriverConfig, DriverHistory, DriverHost, DriverTools},
    events::EventTarget,
    history::{History, Selection},
    model::BoundModel,
    profile::{Entry, Platform, Profile, Workbench},
    tools::SingleReference,
    turn::single::*,
};
use anyhow::Result as AnyResult;
use async_trait::async_trait;
use axum::http::StatusCode;
use coda_contracts::{RunOptions, ToolDescriptor};
use coda_core::storage::ScopedFiles;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{num::NonZeroU16, path::PathBuf, sync::Arc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub struct TemporarySession {
    pub id: Uuid,
    pub cwd: PathBuf,
    pub workspaceAvailable: bool,
    pub profile: Profile,
    pub historyId: String,
    pub systemPrompt: String,
    pub references: Vec<SingleReference>,
    pub declarations: Vec<Value>,
    pub(crate) browserGeneration: Mutex<Option<String>>,
}
pub struct SingleBinding {
    pub model: Arc<BoundModel>,
    pub approval: Arc<TurnApproval>,
    pub tools: Arc<DriverTools>,
    pub host: Arc<dyn DriverHost>,
    pub maxRequests: NonZeroU16,
}
#[async_trait]
pub trait TemporaryDriver: Send + Sync + 'static {
    async fn resolveWorkspace(
        &self,
        context: &RequestContext,
        directory: &str,
    ) -> SingleResult<PathBuf>;
    async fn prepare(
        &self,
        context: &RequestContext,
        session: &TemporarySession,
        cancel: &CancellationToken,
    ) -> SingleResult<Vec<ToolDescriptor>>;
    async fn bind(
        &self,
        context: &RequestContext,
        session: &TemporarySession,
        prompt: &SinglePrompt,
        run: &SingleRun,
        expected: &[ToolDescriptor],
    ) -> SingleResult<SingleBinding>;
    async fn close(&self, session: &TemporarySession) -> SingleResult<()>;
}
pub struct TemporaryHost {
    data: PathBuf,
    driver: Arc<dyn TemporaryDriver>,
}
impl TemporaryHost {
    pub fn new(data: PathBuf, driver: Arc<dyn TemporaryDriver>) -> Self {
        Self { data, driver }
    }
}
fn invalid() -> SingleError {
    SingleError::new(StatusCode::BAD_REQUEST, "临时对话参数无效")
}
fn internal() -> SingleError {
    SingleError::new(StatusCode::INTERNAL_SERVER_ERROR, "临时对话执行失败")
}
fn stopped() -> SingleError {
    SingleError::new(StatusCode::CONFLICT, "本次回复已停止")
}
fn reference(v: &Value) -> SingleResult<SingleReference> {
    if v.is_string() || v.get("plugin").is_some() {
        let plugin = v
            .as_str()
            .or(v["plugin"].as_str())
            .ok_or_else(invalid)?
            .to_owned();
        let names = v
            .get("names")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|_| invalid())?;
        Ok(SingleReference::Plugin { plugin, names })
    } else {
        Ok(SingleReference::Client(serde_json::from_value(json!({"name":v["name"],"description":v["description"],"parameters":v["parameters"]})).map_err(|_|invalid())?))
    }
}
struct PrivateDirectory {
    files: ScopedFiles,
    relative: String,
}
impl PrivateDirectory {
    fn remove(&self) -> SingleResult<()> {
        match self.files.remove(&self.relative, true) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == "ENOENT" => Ok(()),
            Err(_) => Err(internal()),
        }
    }
}
#[async_trait]
impl SingleHost for TemporaryHost {
    async fn create(
        &self,
        context: &RequestContext,
        id: Uuid,
        input: Value,
        cancel: CancellationToken,
    ) -> SingleResult<Arc<dyn SingleResource>> {
        let declarations = input["tools"].as_array().ok_or_else(invalid)?.clone();
        let references = declarations
            .iter()
            .map(reference)
            .collect::<SingleResult<_>>()?;
        if cancel.is_cancelled() {
            return Err(stopped());
        }
        let (cwd, private) = if let Some(dir) = input["directory"].as_str() {
            (self.driver.resolveWorkspace(context, dir).await?, None)
        } else {
            let files = ScopedFiles::openUnleased(&self.data).map_err(|_| internal())?;
            files.mkdir("singleAgent", true).map_err(|_| internal())?;
            let relative = format!("singleAgent/{id}");
            files.mkdir(&relative, false).map_err(|_| internal())?;
            (
                self.data.join(&relative),
                Some(PrivateDirectory { files, relative }),
            )
        };
        let init = async {
            let path = cwd.to_str().ok_or_else(invalid)?;
            let history = History::newMemory(path, None).map_err(|_| internal())?;
            let workspaceAvailable = private.is_none();
            let profile = Profile::new(
                Platform::Desktop,
                Entry::SingleAgent {
                    workspace: workspaceAvailable,
                },
                Workbench::Missing,
                false,
            );
            let prompts = profile
                .singleResources(path, input["systemPrompt"].as_str())
                .map_err(|_| invalid())?;
            let session = TemporarySession {
                id,
                cwd,
                workspaceAvailable,
                profile,
                historyId: history.id().into(),
                systemPrompt: std::iter::once(prompts.systemPrompt)
                    .chain(prompts.runtimeContext)
                    .collect::<Vec<_>>()
                    .join("\n\n"),
                references,
                declarations,
                browserGeneration: Mutex::default(),
            };
            let tools = self.driver.prepare(context, &session, &cancel).await?;
            if cancel.is_cancelled() {
                self.driver.close(&session).await?;
                return Err(stopped());
            }
            Ok((session, history, tools))
        }
        .await;
        match init {
            Ok((session, history, tools)) => Ok(Arc::new(Resource {
                session,
                history: Mutex::new(Some(history)),
                tools,
                private,
                driver: self.driver.clone(),
            })),
            Err(error) => {
                if let Some(dir) = private {
                    dir.remove()?;
                }
                Err(error)
            }
        }
    }
}
struct Resource {
    session: TemporarySession,
    history: Mutex<Option<History>>,
    tools: Vec<ToolDescriptor>,
    private: Option<PrivateDirectory>,
    driver: Arc<dyn TemporaryDriver>,
}
struct Output {
    run: SingleRun,
    host: Arc<dyn DriverHost>,
    result: Mutex<Option<SingleResult<String>>>,
}
#[async_trait]
impl DriverHost for Output {
    async fn emit(&self, event: Value) -> AnyResult<()> {
        match event["type"].as_str() {
            Some("complete") => {
                *self.result.lock() = Some(
                    event["text"]
                        .as_str()
                        .map(str::to_owned)
                        .ok_or_else(internal),
                )
            }
            Some("error") => {
                *self.result.lock() = Some(Err(SingleError::new(
                    StatusCode::BAD_GATEWAY,
                    event["message"].as_str().unwrap_or("模型请求失败"),
                )))
            }
            Some("done" | "status") => {}
            _ => self
                .run
                .emit(&event)
                .await
                .map_err(|e| anyhow::anyhow!(e.message))?,
        }
        Ok(())
    }
    fn projection(
        &self,
        history: DriverHistory,
    ) -> AnyResult<(ProjectionOptions, Box<dyn ProjectionHost + Send + '_>)> {
        self.host.projection(history)
    }
    async fn enterAction(
        &self,
        cancel: &CancellationToken,
    ) -> AnyResult<Option<Box<dyn Send + Sync>>> {
        tokio::select! { _=cancel.cancelled()=>anyhow::bail!("本次回复已停止"),guard=self.run.enterAction()=>Ok(Some(Box::new(guard.map_err(|e|anyhow::anyhow!(e.message))?)))}
    }
}
#[async_trait]
impl SingleResource for Resource {
    async fn run(
        &self,
        context: &RequestContext,
        prompt: SinglePrompt,
        run: SingleRun,
    ) -> SingleResult<String> {
        let binding = self
            .driver
            .bind(context, &self.session, &prompt, &run, &self.tools)
            .await?;
        let desc = binding.model.description();
        let mut model = json!({"modelId":desc.modelId});
        if let Some((provider, id)) = desc
            .modelId
            .strip_prefix("custom:")
            .and_then(|v| v.split_once(':'))
        {
            model = json!({"modelId":id,"customProviderId":provider});
        }
        let options:RunOptions=serde_json::from_value(json!({"model":model,"runId":prompt.runId,"content":[{"type":"text","text":prompt.prompt}],"systemPrompt":self.session.systemPrompt,"thinkingLevel":prompt.thinkingLevel,"contextWindow":desc.contextWindow,"maxOutputTokens":desc.maxOutputTokens})).map_err(|_|invalid())?;
        let output = Arc::new(Output {
            run: run.clone(),
            host: binding.host,
            result: Mutex::new(None),
        });
        let config = DriverConfig {
            runId: prompt.runId.to_string(),
            approval: binding.approval,
            target: EventTarget::Single,
            maxRequests: binding.maxRequests,
            autoCompact: false,
        };
        let (history, bytes, leaf) = {
            let mut slot = self.history.lock();
            let h = slot.as_ref().ok_or_else(internal)?;
            let bytes = h.bytes().map_err(|_| internal())?.to_vec();
            let leaf = h.leaf().map(str::to_owned);
            (slot.take().ok_or_else(internal)?, bytes, leaf)
        };
        let driver = match Driver::open(
            history,
            binding.model,
            config,
            binding.tools,
            output.clone(),
            run.cancellation().child_token(),
        ) {
            Ok(driver) => driver,
            Err(_) => {
                *self.history.lock() = Some(
                    History::resumeMemory(
                        self.session.cwd.to_str().ok_or_else(invalid)?,
                        &bytes,
                        leaf.as_deref().map_or(Selection::Root, Selection::Entry),
                    )
                    .map_err(|_| internal())?,
                );
                return Err(internal());
            }
        };
        let outcome = driver.run(options).await;
        *self.history.lock() = Some(driver.finish().await.map_err(|_| internal())?);
        let terminal = output.result.lock().take();
        match terminal {
            Some(Err(error)) => Err(error),
            Some(Ok(text)) if outcome.is_ok() => Ok(text),
            _ => Err(internal()),
        }
    }
    fn resolveAnswer(&self, card: &Value, input: &Value) -> SingleResult<Value> {
        use crate::interactions::{AnswerInput, resolveAnswer};
        let parsed = AnswerInput {
            answer: input["answer"].as_str().map(str::to_owned),
            values: input["values"].as_object().cloned(),
            ..Default::default()
        };
        resolveAnswer(card, &parsed).map_err(|e| SingleError::new(e.status, e.message))
    }
    async fn close(&self) -> SingleResult<()> {
        self.driver.close(&self.session).await?;
        self.history.lock().take();
        if let Some(dir) = &self.private {
            dir.remove()?;
        }
        Ok(())
    }
    fn browserOwner(&self) -> Option<(Option<String>, String)> {
        let workspaceId = self
            .session
            .workspaceAvailable
            .then(|| self.session.cwd.to_string_lossy().into_owned());
        Some((workspaceId, self.session.historyId.clone()))
    }
}
