//! 远程联调路由（设计 harnessRemoteLinkDesign §3、§9、§16）：`/link`、`/link/config` 与 `/sync/bindings/:bindingId/link*`，
//! 以及宿主为联调提供的能力（[`RuntimeLinkHost`]：本机命令执行、密钥特征扫描、命令规则判定与判断模型）。

use super::{Fail, Op, Out, data, ok, remoteFail, required};
use crate::model::{CatalogDefaults, ModelAuthority, ModelInputs, ModelSelection, ProjectBinding, ProviderCatalog};
use crate::policy::{BotPolicy, LinkCommandMode as PolicyMode, LinkReview, LinkReviewInput, PolicyInput, PolicyOutput};
use anyhow::{Context, bail};
use axum::{body::Body, http::request::Parts};
use coda_contracts::RunOptionsThinkingLevel::{High, Low, Max, Medium, Minimal, Ultra, Xhigh};
use coda_core::model::{DeviceAccess, ModelError};
use coda_harness::remote::{
    LinkCommandReview, LinkFuture, LinkHost, LinkJudgement, LinkReviewRequest, LinkRunOutcome, LinkRunRequest, RemoteHub,
    linkApi::{LinkCommandMode, LinkEnableRequest, LinkSettings},
};
use coda_kernel::embedded::{Block, BoxFuture, Content, Message, ModelRequest, ModelSettings, ModelTransport, RequestPurpose};
use coda_plugin_host::Cancellation;
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StopRunRequest {
    reqId: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MessageRequest {
    messageId: String,
}

/// `GET /link`：全部开启中的联调与来信（页面挂载时补齐）。
pub(super) fn list(hub: &RemoteHub) -> Result<Out, Fail> {
    data(&json!({ "links": hub.linkList(), "messages": hub.linkMessages() }))
}

/// `/sync/bindings/:bindingId/link*`。
pub(super) async fn handle(op: Op, hub: &RemoteHub, id: &str, parts: &Parts, body: Body) -> Result<Out, Fail> {
    match op {
        Op::LinkStatus => data(&hub.linkStatus(id)),
        Op::LinkAudit => data(&hub.linkAudit(id)),
        Op::LinkEnable => {
            let request: LinkEnableRequest = required(op, parts, body).await?;
            data(&hub.linkEnable(id, request).await.map_err(remoteFail)?)
        }
        Op::LinkUpdate => {
            let settings: LinkSettings = required(op, parts, body).await?;
            data(&hub.linkUpdate(id, settings).await.map_err(remoteFail)?)
        }
        Op::LinkDisable => {
            hub.linkDisable(id).await.map_err(remoteFail)?;
            ok()
        }
        Op::LinkResume => {
            hub.linkResume(id).map_err(remoteFail)?;
            ok()
        }
        Op::LinkStopRun => {
            let request: StopRunRequest = required(op, parts, body).await?;
            hub.linkStopRun(id, &request.reqId).map_err(remoteFail)?;
            ok()
        }
        Op::LinkDeleteMessage => {
            let request: MessageRequest = required(op, parts, body).await?;
            hub.linkDeleteMessage(id, &request.messageId).map_err(remoteFail)?;
            ok()
        }
        _ => Err(super::invalidBody()),
    }
}

/// 宿主为远程联调提供的能力：远端触发的本机命令与 Work 回合的终端命令同一套进程组与环境清理，并计入全机后台进程上限；
/// 命令规则判定复用 Bot 自动模式的清单与受保护路径，判断模型按主人在设置里选的模型单独绑定（§16）。
pub(crate) struct RuntimeLinkHost {
    data: PathBuf,
    bots: PathBuf,
    bundleTools: Option<PathBuf>,
    protectedRoots: Vec<PathBuf>,
    model: Option<ModelAuthority>,
}

impl RuntimeLinkHost {
    pub(crate) fn new(data: PathBuf, bots: PathBuf, bundleTools: Option<PathBuf>, protectedRoots: Vec<PathBuf>, model: Option<ModelAuthority>) -> Self {
        Self { data, bots, bundleTools, protectedRoots, model }
    }
}

/// 判断模型的最大输出：回答只有一行 JSON，留一些余量给带思考的模型。
const judgeMaxOutput: usize = 400;

fn platformName() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    }
}

fn pathText(path: &std::path::Path) -> anyhow::Result<String> {
    Ok(path.to_str().context("路径不是有效的 UTF-8")?.to_owned())
}

/// 内置策略的一次调用（一次一个 worker，用完即释放）。
async fn callPolicy(input: PolicyInput) -> anyhow::Result<PolicyOutput> {
    tokio::task::spawn_blocking(move || -> anyhow::Result<PolicyOutput> {
        let policy = BotPolicy::start()?;
        Ok(policy.callBot(input, Cancellation::new())?)
    })
    .await
    .context("审查任务异常")?
}

/// 判断模型的绑定输入：不在工程内，按未绑定账号的新建桌面工程授权（与 `/api/ai/generate` 不在工程内的生成相同）。
struct JudgeInputs {
    modelId: String,
    detachedId: String,
}

impl ModelInputs for JudgeInputs {
    fn current(&self) -> BoxFuture<'_, anyhow::Result<ModelSelection>> {
        Box::pin(async {
            let customProviderId = match self.modelId.strip_prefix("custom:") {
                Some(rest) => {
                    let (id, model) = rest.split_once(':').context("自定义模型标识无效")?;
                    anyhow::ensure!(!id.is_empty() && !model.is_empty(), "自定义模型标识无效");
                    Some(id.to_owned())
                }
                None => None,
            };
            Ok(ModelSelection {
                modelId: self.modelId.clone(),
                customProviderId,
                project: ProjectBinding { projectId: self.detachedId.clone(), cloud: false, siteId: None, userId: None },
                device: DeviceAccess::LocalOwner,
            })
        })
    }
    fn official(&self, upstream: &str) -> CatalogDefaults {
        crate::desktop::model::official(upstream)
    }
    fn providerCatalog(&self, _: &str, _: &str, _: u64, _: &str) -> ProviderCatalog {
        ProviderCatalog::default()
    }
}

fn openError(error: anyhow::Error) -> String {
    match error.downcast_ref::<ModelError>() {
        Some(ModelError::Denied) => "判断模型未开放或无权使用，请在设置里重新选择".to_owned(),
        Some(ModelError::Invalid) => "判断模型标识无效，请在设置里重新选择".to_owned(),
        _ => format!("判断模型暂时不可用：{error}"),
    }
}

impl RuntimeLinkHost {
    async fn judgeText(&self, modelId: String, systemPrompt: String, prompt: String) -> anyhow::Result<String> {
        let Some(authority) = &self.model else { bail!("模型服务不可用") };
        let requestId = uuid::Uuid::new_v4().to_string();
        let inputs = Arc::new(JudgeInputs { modelId, detachedId: requestId.clone() });
        // 调用方超时或请求取消时丢弃本 future，同时取消上游请求
        let cancel = CancellationToken::new();
        let _stop = cancel.clone().drop_guard();
        let bound = authority.open(inputs, "", &cancel).await.map_err(|e| anyhow::anyhow!(openError(e)))?;
        let description = bound.description();
        let thinking = [Minimal, Low, Medium, High, Xhigh, Max, Ultra].into_iter().find(|level| description.reasoningLevels.contains(level));
        let request = ModelRequest {
            purpose: RequestPurpose::Generation,
            session_id: requestId.clone(),
            run_id: Some(requestId),
            model: bound.selectedModel(),
            settings: ModelSettings {
                thinking_level: thinking.map(|level| level.to_string()),
                context_window: None,
                max_output_tokens: Some(description.maxOutputTokens.min(judgeMaxOutput)),
            },
            system_prompt: systemPrompt,
            messages: vec![Message::User { content: vec![Content::Text { text: prompt }] }],
            tools: vec![],
        };
        bound.preflight(&request)?;
        let reply = bound.complete(&request, &|_| Ok(()), cancel.clone()).await?;
        Ok(reply
            .blocks
            .into_iter()
            .filter_map(|block| match block {
                Block::Text { text } => Some(text),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"))
    }
}

impl LinkHost for RuntimeLinkHost {
    fn review(&self, request: LinkReviewRequest) -> LinkFuture<'_, Result<LinkCommandReview, String>> {
        Box::pin(async move {
            let (data, bots, bundle, protected) = (self.data.clone(), self.bots.clone(), self.bundleTools.clone(), self.protectedRoots.clone());
            let input = tokio::task::spawn_blocking(move || -> anyhow::Result<LinkReviewInput> {
                let home = std::env::home_dir().context("缺少用户主目录")?;
                let context = crate::desktop::catalog::reviewContext(&data, &bots, bundle.as_deref(), &protected, &home, &request.workspace)?;
                Ok(LinkReviewInput {
                    command: request.command,
                    cwd: pathText(&request.cwd)?,
                    cwdRel: request.cwdRel,
                    workspace: pathText(&request.workspace)?,
                    home: context.home,
                    protectedPluginPaths: context.protectedPluginPaths,
                    platform: platformName().to_owned(),
                    mode: match request.mode {
                        LinkCommandMode::Ask => PolicyMode::Ask,
                        LinkCommandMode::Smart => PolicyMode::Smart,
                        LinkCommandMode::Full => PolicyMode::Full,
                    },
                })
            })
            .await
            .map_err(|_| "审查任务异常".to_owned())?
            .map_err(|e| e.to_string())?;
            match callPolicy(PolicyInput::BuildLinkReview(input)).await.map_err(|e| e.to_string())? {
                PolicyOutput::BuildLinkReview(review) => Ok(match review {
                    LinkReview::Blocked { reason } => LinkCommandReview::Blocked(reason),
                    LinkReview::Confirm { reason } => LinkCommandReview::Confirm(reason),
                    LinkReview::Allow => LinkCommandReview::Allow,
                    LinkReview::Model { systemPrompt, prompt } => LinkCommandReview::Model { systemPrompt, prompt },
                }),
                _ => Err("内置策略返回了无效结果".to_owned()),
            }
        })
    }

    fn judge(&self, modelId: String, systemPrompt: String, prompt: String) -> LinkFuture<'_, Result<LinkJudgement, String>> {
        Box::pin(async move {
            let text = self.judgeText(modelId, systemPrompt, prompt).await.map_err(|e| e.to_string())?;
            match callPolicy(PolicyInput::ParseLinkReview { text }).await.map_err(|e| e.to_string())? {
                PolicyOutput::ParseLinkReview(judgement) => Ok(LinkJudgement { allow: judgement.allow, reason: judgement.reason }),
                _ => Err("内置策略返回了无效结果".to_owned()),
            }
        })
    }

    fn secretHits(&self, text: &str) -> Vec<String> {
        crate::harnessToolkit::secretHits([text])
    }

    fn run(&self, request: LinkRunRequest, output: &mut dyn FnMut(&[u8]), cancelled: &dyn Fn() -> bool) -> LinkRunOutcome {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        {
            use crate::shell::StreamEnd;
            let _slot = match crate::shell::services::reserveExternal() {
                Ok(slot) => slot,
                Err(message) => return LinkRunOutcome::Failed(message),
            };
            match crate::shell::runStream(&request.command, &request.cwd, request.timeoutSecs, output, cancelled) {
                Ok(StreamEnd::Exited(code)) => LinkRunOutcome::Exited(code),
                Ok(StreamEnd::TimedOut(secs)) => LinkRunOutcome::TimedOut(secs),
                Ok(StreamEnd::Idle) => LinkRunOutcome::Idle,
                Ok(StreamEnd::Cancelled) => LinkRunOutcome::Cancelled,
                Err(error) => LinkRunOutcome::Failed(error.to_string()),
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            let _ = (request, output, cancelled);
            LinkRunOutcome::Failed("这个平台不支持执行本机命令".to_owned())
        }
    }
}
