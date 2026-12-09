//! 圆桌席位只读查阅论文工作区。
//!
//! 圆桌盲答、匿名互评与 `@席位` 续答请求带 `workspaceLookup` 时，若席位模型支持工具调用，
//! 开放 `scienceKnowledge`（search / read / list）与 `scienceManuscript`（read / listSuggestions），
//! 每次请求最多查阅 `maxLookupRounds` 轮、累计 `maxLookupTotalChars` 字，每次调用都经 `TurnApproval` / `reviewToolCall()` 审查；
//! 写入类工具与动作一律拒绝（修改意见写进回答，由研究者决定），查阅过程以一行摘要写进席位思考链，
//! 查阅前后的过程文字也并入思考链，交回圆桌的正文只取最后一步的回答。
#![allow(non_snake_case, non_upper_case_globals)]

use super::chat::{ScienceChatApprovalHost, clipChars, scienceProfileEntry};
use crate::{
    approval::{ApprovalOptions, ToolCall, TurnApproval, redactSecrets},
    memory::MemoryStore,
    model::{BoundModel, ModelAuthority},
    policy::BotPolicy,
    profile::{Platform, Profile, ScienceState, Workbench},
    routes::settings::SettingsStore,
    science::{
        modelBridge::{
            AuthorityScienceChatClient, StreamChatRequest, extractReplyTextAndThinking,
            toKernelMessages,
        },
        toolBridge::{ScienceContextParams, buildScienceToolContext},
    },
    tools::RunTarget,
};
use coda_core::oidc::Tenant;
use coda_kernel::embedded::{Block, Content, Message, ModelReply, ToolDefinition, ToolResult};
use coda_science::{
    error::{ScienceError, ScienceResult},
    ocr::BoxFuture,
    roundtable::{
        ChatRequest, ChatResponse, ChatStreamCallback, ChatStreamDelta, ScienceChatClient,
    },
    tools::{
        ScienceToolContext, ToolCatalogMode, executeScienceTool, isWorkspaceLookupCall,
        scienceWorkspaceLookupDescriptors,
    },
};
use parking_lot::Mutex;
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// 单次席位请求最多执行几轮查阅；用完后再要查阅时回告「次数已用完」，请模型据已查到的内容作答。
const maxLookupRounds: usize = 8;
/// 单条查阅结果与单次席位请求累计交给模型的字数上限，超出部分截断并提示分段读取，免得撑爆上下文。
const maxLookupResultChars: usize = 20_000;
const maxLookupTotalChars: usize = 60_000;

/// 圆桌一次运行（一轮圆桌或一次 `@席位` 续答）的审查与工具环境。
pub(super) struct RoundtableLookupEnv {
    pub(super) authority: ModelAuthority,
    pub(super) workspace: PathBuf,
    pub(super) lease: Option<String>,
    pub(super) sessionId: String,
    pub(super) isLocal: bool,
    pub(super) relayIdentity: Option<(Tenant, String)>,
    /// 已认证主人的本轮原话（圆桌提问或续答追问），非主人为空。
    pub(super) ownerWords: Vec<String>,
    pub(super) dataRoot: PathBuf,
    pub(super) botsRoot: PathBuf,
    pub(super) bundleTools: Option<PathBuf>,
    pub(super) protectedRoots: Vec<PathBuf>,
    pub(super) settings: Arc<SettingsStore>,
    /// 审查引擎没启动时为 `None`：圆桌照常运行，只是席位不查阅工作区。
    pub(super) policy: Option<Arc<BotPolicy>>,
    pub(super) scienceState: ScienceState,
    pub(super) memory: Arc<MemoryStore>,
}

/// 圆桌用的模型客户端：不带 `workspaceLookup` 的请求（主持收束）照旧走纯文本。
pub(super) struct RoundtableChatClient {
    inner: AuthorityScienceChatClient,
    env: RoundtableLookupEnv,
    tools: Vec<ToolDefinition>,
    toolCtx: OnceCell<Result<ScienceToolContext, String>>,
    /// 检索会先增量同步 `.coda/science/index.db`（Windows UNC / WSL 共享上还要取库锁）再等嵌入向量，
    /// 同一场圆桌的席位依次检索，免得同时同步、争库锁。
    searchGate: tokio::sync::Mutex<()>,
}

impl RoundtableChatClient {
    pub(super) fn new(env: RoundtableLookupEnv) -> Self {
        let inner = AuthorityScienceChatClient::new(
            env.authority.clone(),
            env.workspace.clone(),
            env.isLocal,
            env.relayIdentity.clone(),
        );
        let tools = scienceWorkspaceLookupDescriptors()
            .into_iter()
            .filter_map(|desc| match serde_json::to_value(&desc.parameters) {
                Ok(Value::Object(params)) => Some(ToolDefinition {
                    name: desc.name.to_string(),
                    description: desc.description,
                    parameters: params,
                }),
                _ => None,
            })
            .collect();
        Self {
            inner,
            env,
            tools,
            toolCtx: OnceCell::new(),
            searchGate: tokio::sync::Mutex::new(()),
        }
    }

    fn isOwner(&self) -> bool {
        self.env.isLocal || self.env.relayIdentity.is_some()
    }

    async fn toolContext(&self) -> Result<&ScienceToolContext, &str> {
        let built = self
            .toolCtx
            .get_or_init(|| async {
                buildScienceToolContext(ScienceContextParams {
                    dataRoot: self.env.dataRoot.clone(),
                    workspace: Some(self.env.workspace.clone()),
                    clientId: self.env.lease.clone(),
                    outbound: None,
                    model: Some(&self.env.authority),
                    memory: Some(&self.env.memory),
                    localOwner: self.env.isLocal,
                    relayIdentity: self.env.relayIdentity.clone(),
                    visionModelId: None,
                    resolveDirectory: None,
                    openWorkspaceHandler: None,
                })
                .await
                .map_err(|e| e.message)
            })
            .await;
        built.as_ref().map_err(String::as_str)
    }

    fn newApproval(&self, bound: &Arc<BoundModel>, policy: Arc<BotPolicy>) -> TurnApproval {
        let isOwner = self.isOwner();
        TurnApproval::new(ApprovalOptions {
            target: RunTarget {
                sessionId: self.env.sessionId.clone(),
                runId: Uuid::new_v4().to_string(),
            },
            host: Arc::new(ScienceChatApprovalHost {
                toolNames: self.tools.iter().map(|t| t.name.clone()).collect(),
                isOwner,
                dataRoot: self.env.dataRoot.clone(),
                botsRoot: self.env.botsRoot.clone(),
                bundleTools: self.env.bundleTools.clone(),
                protectedRoots: self.env.protectedRoots.clone(),
                settings: self.env.settings.clone(),
                workspace: self.env.workspace.clone(),
                chatClient: self.inner.clone(),
                bound: bound.clone(),
            }),
            policy,
            standing: None,
            // 圆桌界面没有授权卡通道：需要主人确认的调用按拒绝回告模型。
            question: None,
            ownerWords: self.env.ownerWords.clone(),
            profile: Profile::new(
                Platform::Desktop,
                scienceProfileEntry(isOwner, self.env.isLocal, false),
                Workbench::Missing,
                false,
            )
            .withScience(self.env.scienceState),
            initialGuard: Default::default(),
        })
    }

    /// 执行一次查阅；`Ok` 为交回模型的结果文本，`Err(Ok)` 为交回模型的工具错误，`Err(Err)` 为须中止本席位请求的审查故障。
    async fn runLookup(
        &self,
        approval: &TurnApproval,
        ctx: &ScienceToolContext,
        name: &str,
        args: Value,
        cancel: &CancellationToken,
    ) -> Result<String, Result<String, ScienceError>> {
        if !isWorkspaceLookupCall(name, &args) {
            let action = args
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or_default();
            return Err(Ok(format!(
                "圆桌席位只能只读查阅工作区（scienceKnowledge 的 search / read / list、scienceManuscript 的 read / listSuggestions），不能调用 {name} {action}；需要改稿请把具体修改意见写进回答"
            )));
        }
        // 各席位模型给的调用 ID 可能重复（如 call_0），审查登记用本地唯一 ID。
        let call = ToolCall {
            toolCallId: format!("rt-{}", Uuid::new_v4()),
            name: name.to_owned(),
            label: None,
            params: args,
            revision: 1,
        };
        let approved = match approval.review(&call, cancel).await {
            Ok(()) => approval.take(&call),
            Err(denied) => Err(denied),
        }
        .and_then(|approved| approved.checkActive().map(|()| approved));
        let approved = match approved {
            Ok(approved) => approved,
            Err(_) if cancel.is_cancelled() => return Err(Err(ScienceError::cancelled())),
            Err(denied) if denied.isToolError() => return Err(Ok(denied.to_string())),
            Err(denied) => {
                return Err(Err(ScienceError::new(
                    403,
                    "TOOL_APPROVAL_FAILED",
                    denied.to_string(),
                )));
            }
        };
        if !isWorkspaceLookupCall(name, approved.params()) {
            return Err(Ok("圆桌席位只能只读查阅工作区".to_owned()));
        }
        let isSearch = approved.params().get("action").and_then(Value::as_str) == Some("search");
        let _searchTurn = if isSearch {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(Err(ScienceError::cancelled())),
                turn = self.searchGate.lock() => Some(turn),
            }
        } else {
            None
        };
        executeScienceTool(
            ctx,
            ToolCatalogMode::ScienceWorkspace,
            name,
            approved.params(),
            cancel,
        )
        .await
        .map(|val| {
            let val = redactSecrets(&val);
            serde_json::to_string(&val).unwrap_or_else(|_| val.to_string())
        })
        .map_err(|e| {
            if e.code == "CANCELLED" {
                Err(e)
            } else {
                Ok(e.message)
            }
        })
    }

    async fn completeWithLookup(&self, request: ChatRequest<'_>) -> ScienceResult<ChatResponse> {
        let ChatRequest {
            modelId,
            customProviderId,
            thinkingLevel,
            systemPrompt,
            messages,
            onDelta,
            cancel,
            ..
        } = request;
        let bound = Arc::new(
            self.inner
                .bindForRequest(modelId, customProviderId, cancel)
                .await?,
        );
        let mut kernelMessages = toKernelMessages(messages)?;

        let unavailable = |reason: &str| {
            format!(
                "工作区查阅本轮不可用（{reason}），只能依据本次提供的材料作答；需要查看但没有提供的文件请如实指出。"
            )
        };
        let lookup = if !bound.description().toolCalls {
            Err("本席位所选模型不支持工具调用，无法自行查阅工作区文件；只能依据本次提供的材料作答，需要查看但没有提供的文件请如实指出。".to_owned())
        } else if let Some(policy) = self.env.policy.clone() {
            self.toolContext()
                .await
                .map(|ctx| (policy, ctx))
                .map_err(unavailable)
        } else {
            Err(unavailable("审查引擎没有启动"))
        };
        let (policy, ctx) = match lookup {
            Ok(found) => found,
            Err(note) => {
                let system = format!("{systemPrompt}\n\n{note}");
                let reply = self
                    .inner
                    .completeStreamWithTools(
                        &bound,
                        StreamChatRequest {
                            thinkingLevel,
                            systemPrompt: &system,
                            messages: kernelMessages,
                            tools: Vec::new(),
                            onDelta,
                            cancel,
                        },
                    )
                    .await?;
                let (text, thinking) = extractReplyTextAndThinking(&reply);
                let (inputTokens, outputTokens) = replyUsage(&reply);
                return Ok(ChatResponse {
                    text,
                    thinking,
                    inputTokens,
                    outputTokens,
                });
            }
        };

        let system = format!(
            "{systemPrompt}\n\n你可以用 `scienceKnowledge`（search / read / list）与 `scienceManuscript`（read / listSuggestions）只读查阅当前论文工作区：按需检索文献与知识卡、浏览目录、读取工作区内文件与文稿后再作答，引用查到的内容时注明出处（文件路径或文献页码）。本次最多查阅 {maxLookupRounds} 轮、累计约 {maxLookupTotalChars} 字，长文件请按行号、标题或页码分段读取。查阅过程不必写进回答，回答只写结论与论证。圆桌里不能修改任何文件：对文稿的修改意见请具体写明原文、建议改法与理由，由研究者决定是否采纳；工作区之外的文件读不到，需要时请研究者先导入工作区。"
        );
        let approval = self.newApproval(&bound, policy);
        struct CloseApproval<'a>(&'a TurnApproval);
        impl Drop for CloseApproval<'_> {
            fn drop(&mut self) {
                self.0.close();
            }
        }
        let _closeApproval = CloseApproval(&approval);

        // (思考链, 本步正文)：思考链跨请求累计；正文每步重来，查阅前的过程文字并入思考链。
        let accum = Arc::new(Mutex::new((String::new(), String::new())));
        let pushThinking = |text: &str| {
            let chunk = {
                let mut g = accum.lock();
                let sep = if g.0.is_empty() || g.0.ends_with("\n\n") {
                    ""
                } else if g.0.ends_with('\n') {
                    "\n"
                } else {
                    "\n\n"
                };
                let chunk = format!("{sep}{text}\n\n");
                g.0.push_str(&chunk);
                chunk
            };
            onDelta(ChatStreamDelta::Thinking(chunk));
        };
        let (mut inputTokens, mut outputTokens) = (None::<u64>, None::<u64>);
        let mut rounds = 0usize;
        let mut budgetLeft = maxLookupTotalChars;
        let mut noticeGiven = false;
        let mut unanswered = false;
        let mut uiTextOpen = false;
        let mut earlierText = String::new();

        loop {
            if cancel.is_cancelled() {
                return Err(ScienceError::cancelled());
            }
            // 界面上的席位正文是各步增量拼起来的，换步时只给界面补一个分段（最终正文以返回值为准）。
            if uiTextOpen {
                onDelta(ChatStreamDelta::Text("\n\n".to_owned()));
                uiTextOpen = false;
            }
            let thinkingBefore = accum.lock().0.len();
            let stepAccum = Arc::clone(&accum);
            let stepOut = Arc::clone(&onDelta);
            let stepCb: ChatStreamCallback = Arc::new(move |delta| {
                match &delta {
                    ChatStreamDelta::Thinking(d) => stepAccum.lock().0.push_str(d),
                    ChatStreamDelta::Text(d) => stepAccum.lock().1.push_str(d),
                }
                stepOut(delta);
            });
            let reply = self
                .inner
                .completeStreamWithTools(
                    &bound,
                    StreamChatRequest {
                        thinkingLevel,
                        systemPrompt: &system,
                        messages: kernelMessages.clone(),
                        tools: self.tools.clone(),
                        onDelta: stepCb,
                        cancel,
                    },
                )
                .await?;
            let (stepInput, stepOutput) = replyUsage(&reply);
            if let Some(n) = stepInput {
                inputTokens = Some(inputTokens.unwrap_or(0) + n);
            }
            if let Some(n) = stepOutput {
                outputTokens = Some(outputTokens.unwrap_or(0) + n);
            }
            // 不逐字流式的供应商：本次请求没推过增量时，按整段回复补发。
            let (stepText, stepThinking) = extractReplyTextAndThinking(&reply);
            let (thinkingStreamed, textStreamed) = {
                let g = accum.lock();
                (g.0.len() > thinkingBefore, !g.1.is_empty())
            };
            if let Some(t) = stepThinking.filter(|_| !thinkingStreamed) {
                accum.lock().0.push_str(&t);
                onDelta(ChatStreamDelta::Thinking(t));
            }
            if !stepText.is_empty() && !textStreamed {
                accum.lock().1.push_str(&stepText);
                onDelta(ChatStreamDelta::Text(stepText));
            }

            let calls: Vec<_> = reply
                .blocks
                .iter()
                .filter_map(|b| match b {
                    Block::ToolCall { call } => Some(call.clone()),
                    _ => None,
                })
                .collect();
            if calls.is_empty() {
                break;
            }
            if noticeGiven {
                unanswered = true;
                break;
            }
            let interim = std::mem::take(&mut accum.lock().1);
            if !interim.trim().is_empty() {
                uiTextOpen = true;
                earlierText.push_str(interim.trim());
                earlierText.push_str("\n\n");
                pushThinking(interim.trim());
            }
            kernelMessages.push(Message::Assistant {
                blocks: reply.blocks.clone(),
            });
            for call in calls {
                if cancel.is_cancelled() {
                    return Err(ScienceError::cancelled());
                }
                let args = Value::Object(call.args.clone());
                let summary = lookupSummary(&call.name, &redactSecrets(&args));
                let outcome = if rounds >= maxLookupRounds || budgetLeft == 0 {
                    noticeGiven = true;
                    Err(if budgetLeft == 0 {
                        format!(
                            "本次查阅的内容已达上限（约 {maxLookupTotalChars} 字），请直接根据已查到的内容作答，不要再调用工具"
                        )
                    } else {
                        format!(
                            "本次查阅次数已用完（最多 {maxLookupRounds} 轮），请直接根据已查到的内容作答，不要再调用工具"
                        )
                    })
                } else {
                    match self
                        .runLookup(&approval, ctx, &call.name, args, cancel)
                        .await
                    {
                        Ok(text) => {
                            let (text, used) = clipLookupResult(text, budgetLeft);
                            budgetLeft -= used;
                            Ok(text)
                        }
                        Err(Ok(msg)) => Err(msg),
                        Err(Err(fatal)) => return Err(fatal),
                    }
                };
                pushThinking(&match &outcome {
                    Ok(_) => format!("> 查阅工作区：{summary}"),
                    Err(msg) => {
                        format!("> 查阅工作区：{summary}（未完成：{}）", clipChars(msg, 120))
                    }
                });
                let (text, isError) = match outcome {
                    Ok(text) => (text, false),
                    Err(msg) => (msg, true),
                };
                kernelMessages.push(Message::Tool {
                    call_id: call.id,
                    name: call.name,
                    result: ToolResult {
                        content: vec![Content::Text { text }],
                        details: Value::Null,
                        is_error: isError,
                    },
                });
            }
            rounds += 1;
        }

        let (thinking, lastText) = std::mem::take(&mut *accum.lock());
        let lastText = lastText.trim();
        if unanswered && lastText.is_empty() {
            return Err(ScienceError::bad(
                "席位查阅工作区用完次数或字数上限后仍在继续查阅，没有给出回答",
            ));
        }
        let text = if lastText.is_empty() {
            earlierText.trim()
        } else {
            lastText
        };
        Ok(ChatResponse {
            text: text.to_owned(),
            thinking: (!thinking.trim().is_empty()).then(|| thinking.trim().to_owned()),
            inputTokens,
            outputTokens,
        })
    }
}

impl ScienceChatClient for RoundtableChatClient {
    fn complete<'a>(
        &'a self,
        request: ChatRequest<'a>,
    ) -> BoxFuture<'a, ScienceResult<ChatResponse>> {
        if request.workspaceLookup {
            Box::pin(self.completeWithLookup(request))
        } else {
            self.inner.complete(request)
        }
    }
}

/// 按单条上限与剩余预算截断一条查阅结果，返回交给模型的文本与计入预算的字数。
fn clipLookupResult(text: String, budgetLeft: usize) -> (String, usize) {
    let total = text.chars().count();
    let cap = budgetLeft.min(maxLookupResultChars);
    if total <= cap {
        return (text, total);
    }
    let head: String = text.chars().take(cap).collect();
    let hint = if cap < maxLookupResultChars {
        format!("本次查阅的累计字数已到上限，只给出前 {cap} 字；请直接根据已查到的内容作答")
    } else {
        format!(
            "结果过长已截断：共 {total} 字，只给出前 {cap} 字；请用 startLine / endLine、heading 或 startPage / endPage 分段读取"
        )
    };
    (format!("{head}\n…（{hint}）"), cap)
}

fn replyUsage(reply: &ModelReply) -> (Option<u64>, Option<u64>) {
    match &reply.usage {
        Some(u) => (Some(u.input), Some(u.output)),
        None => (None, None),
    }
}

/// 写进思考链的一行查阅摘要。
fn lookupSummary(name: &str, args: &Value) -> String {
    let arg = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|v| clipChars(v, 80))
    };
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match (name, action) {
        ("scienceKnowledge", "search") => {
            format!("检索「{}」", arg("query").unwrap_or_default())
        }
        ("scienceKnowledge", "read") => match (arg("paperSlug"), arg("relPath")) {
            (Some(slug), _) => format!("读取文献「{slug}」"),
            (None, Some(path)) => format!("读取「{path}」"),
            _ => "读取".to_owned(),
        },
        ("scienceKnowledge", "list") => match arg("relPath") {
            Some(path) => format!("列出「{path}」"),
            None => "列出工作区根目录".to_owned(),
        },
        ("scienceManuscript", "read") => {
            format!("读取文稿「{}」", arg("path").unwrap_or_default())
        }
        ("scienceManuscript", "listSuggestions") => {
            format!("查看「{}」的待审修改建议", arg("path").unwrap_or_default())
        }
        _ => format!("{name} {action}"),
    }
}
