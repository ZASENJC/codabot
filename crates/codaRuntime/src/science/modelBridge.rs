//! Science 与宿主 `ModelAuthority` 的原生模型适配器。
//!
//! 所有文本研讨、多模态分页 OCR 与混合检索向量请求均经 `ModelAuthority` 核验与代理转发，
//! 严禁绕过网关直连上游、读取或返回明文凭据；Token 用量由 `BoundModel::complete` 自动记入 `<data>/dailyUsage.json`。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    desktop::model::official,
    media::tasks::readProjectManifestAllowOffline,
    memory::MemoryStore,
    model::{
        BoundModel, CatalogDefaults, ModelAuthority, ModelInputs, ModelSelection, ProjectBinding,
        ProviderCatalog, embedTexts,
    },
    turn::TurnError,
};
use anyhow::anyhow;
use async_trait::async_trait;
use coda_contracts::RunOptionsThinkingLevel;
use coda_core::{
    desktopAccount::DesktopAccountError,
    model::{DeviceAccess, ModelError},
    offlineProviders::OfflineProviderError,
    oidc::Tenant,
};
use coda_kernel::{
    KernelError,
    embedded::{
        Block, BoxFuture, Content, Message, ModelDelta, ModelReply, ModelRequest, ModelSettings,
        ModelTransport, RequestPurpose, ToolDefinition,
    },
};
use coda_science::{
    error::{ScienceError, ScienceResult},
    ocr::{BoxFuture as ScienceBoxFuture, ScienceVisionClient, VisionPageOutput, VisionPageRequest},
    paperIndex::ScienceEmbedder,
    roundtable::{
        ChatMessage, ChatRequest, ChatResponse, ChatStreamCallback, ChatStreamDelta,
        ScienceChatClient,
    },
};
use parking_lot::Mutex;
use regex::Regex;
use std::{
    path::PathBuf,
    sync::{Arc, LazyLock},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

static openThinkTagPrefix: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^<(?:t(?:h(?:i(?:n(?:k(?:i(?:n(?:g)?)?)?)?|o(?:u(?:g(?:h(?:t)?)?)?)?)?)?)?(?:\s[^>]*)?)?$")
        .expect("static regex")
});
static leadingOpenThinkTag: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(<(?:think|thinking|thought)(?:\s[^>]*)?>)").expect("static regex")
});
static anyThinkTag: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<(/?)(?:think|thinking|thought)\b[^>]*>").expect("static regex")
});

#[derive(Clone, Copy, PartialEq, Eq)]
enum ThinkFilterMode {
    Probing,
    XmlTag,
    Passthrough,
}

/// 过滤非原生思考模型的开篇 `<think>...</think>` 标签，把推理增量统一转成 `ChatStreamDelta::Thinking`。
pub struct ScienceThinkFilter {
    mode: ThinkFilterMode,
    buffer: String,
    sawNativeThinking: bool,
    xmlDepth: usize,
}

impl ScienceThinkFilter {
    pub fn new() -> Self {
        Self {
            mode: ThinkFilterMode::Probing,
            buffer: String::new(),
            sawNativeThinking: false,
            xmlDepth: 0,
        }
    }

    pub fn onThinking(&mut self, delta: &str) -> Vec<ChatStreamDelta> {
        if delta.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if !self.sawNativeThinking {
            self.sawNativeThinking = true;
            if self.mode == ThinkFilterMode::Probing && !self.buffer.is_empty() {
                out.push(ChatStreamDelta::Text(std::mem::take(&mut self.buffer)));
            }
            self.mode = ThinkFilterMode::Passthrough;
        }
        out.push(ChatStreamDelta::Thinking(delta.to_owned()));
        out
    }

    pub fn onText(&mut self, delta: &str) -> Vec<ChatStreamDelta> {
        let mut out = Vec::new();
        if delta.is_empty() {
            return out;
        }
        if self.sawNativeThinking || self.mode == ThinkFilterMode::Passthrough {
            out.push(ChatStreamDelta::Text(delta.to_owned()));
            return out;
        }
        self.buffer.push_str(delta);
        if self.mode == ThinkFilterMode::XmlTag {
            self.flushXml(false, &mut out);
            return out;
        }
        let trimmed = self.buffer.trim_start();
        if trimmed.is_empty() {
            if self.buffer.len() > 64 {
                out.push(ChatStreamDelta::Text(std::mem::take(&mut self.buffer)));
                self.mode = ThinkFilterMode::Passthrough;
            }
            return out;
        }
        if let Some(m) = leadingOpenThinkTag.find(trimmed) {
            let offset = self.buffer.len() - trimmed.len() + m.end();
            self.buffer.drain(..offset);
            self.mode = ThinkFilterMode::XmlTag;
            self.xmlDepth = 1;
            self.flushXml(false, &mut out);
            return out;
        }
        if openThinkTagPrefix.is_match(trimmed) && trimmed.len() <= 64 {
            return out;
        }
        out.push(ChatStreamDelta::Text(std::mem::take(&mut self.buffer)));
        self.mode = ThinkFilterMode::Passthrough;
        out
    }

    pub fn finish(&mut self) -> Vec<ChatStreamDelta> {
        let mut out = Vec::new();
        match self.mode {
            ThinkFilterMode::Probing if !self.buffer.is_empty() => {
                let raw = std::mem::take(&mut self.buffer);
                let (thought, text) = splitThinkingChain(&raw);
                if let Some(t) = thought {
                    out.push(ChatStreamDelta::Thinking(t));
                }
                if !text.is_empty() {
                    out.push(ChatStreamDelta::Text(text));
                }
            }
            ThinkFilterMode::XmlTag => self.flushXml(true, &mut out),
            _ => {}
        }
        self.buffer.clear();
        self.mode = ThinkFilterMode::Passthrough;
        out
    }

    fn flushXml(&mut self, finalFlush: bool, out: &mut Vec<ChatStreamDelta>) {
        while !self.buffer.is_empty() {
            let found = anyThinkTag.find(&self.buffer).map(|mat| {
                let caps = anyThinkTag.captures(&self.buffer[mat.start()..mat.end()]);
                let closing = caps
                    .and_then(|c| c.get(1))
                    .is_some_and(|g| !g.as_str().is_empty());
                (mat.start(), mat.end(), closing)
            });
            let Some((start, end, closing)) = found else {
                let keepTail = if finalFlush {
                    0
                } else {
                    self.buffer.rfind('<').map_or(0, |pos| self.buffer.len() - pos)
                };
                let emitLen = self.buffer.len().saturating_sub(keepTail);
                if emitLen > 0 {
                    let chunk = self.buffer[..emitLen].to_owned();
                    self.buffer.drain(..emitLen);
                    out.push(ChatStreamDelta::Thinking(chunk));
                }
                return;
            };
            if start > 0 {
                let chunk = self.buffer[..start].to_owned();
                out.push(ChatStreamDelta::Thinking(chunk));
            }
            self.buffer.drain(..end);
            if closing {
                self.xmlDepth = self.xmlDepth.saturating_sub(1);
                if self.xmlDepth == 0 {
                    self.mode = ThinkFilterMode::Passthrough;
                    let rem = self.buffer.trim_start_matches(['\r', '\n']);
                    if !rem.is_empty() {
                        out.push(ChatStreamDelta::Text(rem.to_owned()));
                    }
                    self.buffer.clear();
                    return;
                }
            } else {
                self.xmlDepth += 1;
            }
        }
    }
}

impl Default for ScienceThinkFilter {
    fn default() -> Self {
        Self::new()
    }
}

pub fn splitThinkingChain(raw: &str) -> (Option<String>, String) {
    let trimmed = raw.trim_start();
    let Some(m) = leadingOpenThinkTag.find(trimmed) else {
        return (None, raw.to_owned());
    };
    let mut rest = &trimmed[m.end()..];
    let mut depth = 1usize;
    let mut thinking = String::new();
    while depth > 0 {
        let Some(next) = anyThinkTag.find(rest) else {
            return (None, raw.to_owned());
        };
        thinking.push_str(&rest[..next.start()]);
        let caps = anyThinkTag.captures(&rest[next.start()..next.end()]);
        let closing = caps
            .and_then(|c| c.get(1))
            .is_some_and(|g| !g.as_str().is_empty());
        rest = &rest[next.end()..];
        if closing {
            depth = depth.saturating_sub(1);
            if depth > 0 {
                thinking.push_str(next.as_str());
            }
        } else {
            depth += 1;
            thinking.push_str(next.as_str());
        }
    }
    let cleanThinking = thinking.trim();
    let cleanRest = rest.trim_start_matches(['\r', '\n']).to_owned();
    if cleanThinking.is_empty() {
        (None, cleanRest)
    } else {
        (Some(cleanThinking.to_owned()), cleanRest)
    }
}

pub fn parseModelAndProvider(
    modelId: &str,
    customProviderId: Option<&str>,
) -> ScienceResult<(String, Option<String>)> {
    let trimmedModel = modelId.trim();
    if trimmedModel.is_empty() {
        return Err(ScienceError::bad("modelId 不能为空"));
    }
    let explicitProvider = customProviderId
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(rest) = trimmedModel.strip_prefix("custom:") {
        let Some((pid, upstream)) = rest.split_once(':') else {
            return Err(ScienceError::bad("自定义模型标识格式无效"));
        };
        if pid.is_empty() || upstream.is_empty() {
            return Err(ScienceError::bad("自定义模型标识不完整"));
        }
        if let Some(explicit) = explicitProvider.as_deref()
            && explicit != pid
        {
            return Err(ScienceError::conflict(
                "CUSTOM_PROVIDER_MISMATCH",
                "自定义供应商 ID 与模型标识不匹配",
            ));
        }
        Ok((trimmedModel.to_owned(), Some(pid.to_owned())))
    } else {
        Ok((trimmedModel.to_owned(), explicitProvider))
    }
}

struct ScienceModelInputs {
    workspace: PathBuf,
    modelId: String,
    customProviderId: Option<String>,
    localOwner: bool,
    relayIdentity: Option<(Tenant, String)>,
}

impl ModelInputs for ScienceModelInputs {
    fn current(&self) -> BoxFuture<'_, anyhow::Result<ModelSelection>> {
        Box::pin(async {
            let (modelId, customProviderId) =
                parseModelAndProvider(&self.modelId, self.customProviderId.as_deref())
                    .map_err(|e| anyhow!(e.message))?;
            let proj = readProjectManifestAllowOffline(&self.workspace)
                .map_err(|e| anyhow!(e.message))?;
            Ok(ModelSelection {
                modelId,
                customProviderId,
                project: ProjectBinding {
                    projectId: proj.projectId,
                    cloud: proj.origin == "cloud",
                    siteId: proj.boundSiteId,
                    userId: proj.userId,
                },
                device: if self.localOwner {
                    DeviceAccess::LocalOwner
                } else {
                    DeviceAccess::Remote
                },
            })
        })
    }

    fn relayIdentity(&self) -> Option<(Tenant, String)> {
        self.relayIdentity.clone()
    }

    fn official(&self, upstream: &str) -> CatalogDefaults {
        official(upstream)
    }

    fn providerCatalog(&self, _: &str, _: &str, _: u64, _: &str) -> ProviderCatalog {
        ProviderCatalog::default()
    }
}

pub fn resolveEffectiveThinkingLevel(
    requested: Option<RunOptionsThinkingLevel>,
    supported: &[RunOptionsThinkingLevel],
) -> Option<String> {
    use RunOptionsThinkingLevel as L;
    if supported.is_empty() {
        return None;
    }
    let req = requested?;
    if req == L::Off {
        return supported.contains(&L::Off).then(|| L::Off.to_string());
    }
    if supported.contains(&req) {
        return Some(req.to_string());
    }
    let order = [L::Ultra, L::Xhigh, L::High, L::Medium, L::Low, L::Minimal, L::Off];
    let pos = order.iter().position(|&l| l == req).unwrap_or(order.len() - 1);
    for cand in &order[pos..] {
        if *cand != L::Off && supported.contains(cand) {
            return Some(cand.to_string());
        }
    }
    for cand in order[..pos].iter().rev() {
        if *cand != L::Off && supported.contains(cand) {
            return Some(cand.to_string());
        }
    }
    None
}

fn staticModelErrorCode(code: Option<&str>, status: u16) -> &'static str {
    match code {
        Some("CANCELLED") => "CANCELLED",
        Some("ENDED") => "ENDED",
        Some("MODEL_GRANT_CHANGED") => "MODEL_GRANT_CHANGED",
        Some("UNAUTHORIZED") => "UNAUTHORIZED",
        Some("FORBIDDEN") => "FORBIDDEN",
        Some("NOT_FOUND") => "NOT_FOUND",
        Some("CONFLICT") => "CONFLICT",
        Some("RATE_LIMITED") => "RATE_LIMITED",
        Some("SERVICE_UNAVAILABLE") => "SERVICE_UNAVAILABLE",
        Some("BAD_GATEWAY") => "BAD_GATEWAY",
        Some("TIMEOUT") => "TIMEOUT",
        _ => match status {
            401 => "UNAUTHORIZED",
            403 => "FORBIDDEN",
            404 => "NOT_FOUND",
            409 => "CONFLICT",
            413 => "PAYLOAD_TOO_LARGE",
            429 => "RATE_LIMITED",
            499 => "CANCELLED",
            502 => "BAD_GATEWAY",
            503 => "SERVICE_UNAVAILABLE",
            504 => "TIMEOUT",
            _ => "MODEL_ERROR",
        },
    }
}

pub fn mapModelError(err: anyhow::Error) -> ScienceError {
    if let Some(sc) = err.downcast_ref::<ScienceError>() {
        return sc.clone();
    }
    if let Some(te) = err.downcast_ref::<TurnError>() {
        let status = te.status.as_u16();
        let code = staticModelErrorCode(te.code.as_deref(), status);
        return ScienceError::new(status, code, &te.message);
    }
    if let Some(ke) = err.downcast_ref::<KernelError>() {
        return match ke.0 {
            "CANCELLED" => ScienceError::cancelled(),
            "MODEL_OFFLINE" => ScienceError::new(404, "MODEL_OFFLINE", "模型已下线，请重选"),
            "ENDPOINT_NOT_SUPPORTED" => {
                ScienceError::new(400, "ENDPOINT_NOT_SUPPORTED", "该模型不支持当前协议")
            }
            _ => ScienceError::badGateway(ke.to_string()),
        };
    }
    if let Some(detail) = coda_kernel::transport::proxyFailureDetail(&err) {
        let status = detail.status.as_u16();
        let mapped = coda_core::desktopAccount::mapGatewayErrorMessage(
            status,
            detail.code,
            detail.message,
            detail.retryAfterSecs,
        )
        .unwrap_or_else(|| {
            if detail.status.is_server_error() {
                "服务暂时不可用，请稍后再试".to_owned()
            } else {
                detail
                    .message
                    .map(str::to_owned)
                    .unwrap_or_else(|| "模型调用失败".to_owned())
            }
        });
        let text = if detail.noCharge && !mapped.contains("未扣费") {
            format!("{mapped}（本次未扣费，可重试）")
        } else {
            mapped
        };
        let code = staticModelErrorCode(detail.code, status);
        return ScienceError::new(status, code, text);
    }
    if let Some(me) = err.downcast_ref::<ModelError>() {
        return ScienceError::new(me.status(), "MODEL_ERROR", me.to_string());
    }
    if let Some(ae) = err.downcast_ref::<DesktopAccountError>() {
        return ScienceError::new(ae.status(), ae.code(), ae.to_string());
    }
    if let Some(pe) = err.downcast_ref::<OfflineProviderError>() {
        return ScienceError::new(pe.status(), pe.code(), pe.to_string());
    }
    let msg = err.to_string();
    if msg.contains("CANCELLED") || msg.contains("已取消") {
        ScienceError::cancelled()
    } else if msg.trim().is_empty() {
        ScienceError::badGateway("模型调用失败")
    } else {
        ScienceError::badGateway(msg)
    }
}

pub fn extractReplyTextAndThinking(reply: &ModelReply) -> (String, Option<String>) {
    let hasNativeThinking = reply
        .blocks
        .iter()
        .any(|b| matches!(b, Block::Thinking { .. }));
    let mut textOut = String::new();
    let mut thinkingOut = String::new();

    for block in &reply.blocks {
        match block {
            Block::Thinking { text } => {
                if !text.is_empty() {
                    thinkingOut.push_str(text);
                }
            }
            Block::Text { text } => {
                if !hasNativeThinking {
                    let (thought, clean) = splitThinkingChain(text);
                    if let Some(t) = thought {
                        thinkingOut.push_str(&t);
                    }
                    textOut.push_str(&clean);
                } else {
                    textOut.push_str(text);
                }
            }
            _ => {}
        }
    }

    let thinking = (!thinkingOut.trim().is_empty()).then_some(thinkingOut);
    (textOut, thinking)
}

pub fn relayIdentityFromSource(
    source: &crate::dispatch::RequestSource,
) -> Option<(Tenant, String)> {
    let crate::dispatch::RequestSource::Relay(raw) = source else {
        return None;
    };
    let (tenantRaw, userId) = raw.split_once(':')?;
    let tenant: Tenant = serde_json::from_value(serde_json::Value::String(tenantRaw.to_owned())).ok()?;
    (!userId.is_empty()).then(|| (tenant, userId.to_owned()))
}

pub(crate) struct StreamChatRequest<'a> {
    pub thinkingLevel: Option<RunOptionsThinkingLevel>,
    pub systemPrompt: &'a str,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolDefinition>,
    pub onDelta: ChatStreamCallback,
    pub cancel: &'a CancellationToken,
}

#[derive(Clone)]
pub struct AuthorityScienceChatClient {
    authority: ModelAuthority,
    workspace: PathBuf,
    localOwner: bool,
    relayIdentity: Option<(Tenant, String)>,
}

impl AuthorityScienceChatClient {
    pub fn new(
        authority: ModelAuthority,
        workspace: PathBuf,
        localOwner: bool,
        relayIdentity: Option<(Tenant, String)>,
    ) -> Self {
        Self {
            authority,
            workspace,
            localOwner,
            relayIdentity,
        }
    }

    pub async fn bindForRequest(
        &self,
        modelId: &str,
        customProviderId: Option<&str>,
        cancel: &CancellationToken,
    ) -> ScienceResult<BoundModel> {
        let (parsedModel, parsedProvider) = parseModelAndProvider(modelId, customProviderId)?;
        if parsedProvider.is_some() && !self.localOwner {
            return Err(ScienceError::forbidden("接力或配对连接不可使用本机离线自定义供应商"));
        }
        let inputs = Arc::new(ScienceModelInputs {
            workspace: self.workspace.clone(),
            modelId: parsedModel,
            customProviderId: parsedProvider,
            localOwner: self.localOwner,
            relayIdentity: self.relayIdentity.clone(),
        });
        let workspaceStr = self.workspace.to_string_lossy().into_owned();
        self.authority
            .open(inputs, &workspaceStr, cancel)
            .await
            .map_err(mapModelError)
    }

    pub(crate) async fn completeStreamWithTools(
        &self,
        bound: &BoundModel,
        req: StreamChatRequest<'_>,
    ) -> ScienceResult<ModelReply> {
        let StreamChatRequest {
            thinkingLevel,
            systemPrompt,
            messages,
            tools,
            onDelta,
            cancel,
        } = req;
        let desc = bound.description();
        if !tools.is_empty() && !desc.toolCalls {
            return Err(ScienceError::bad("所选文本模型未声明工具调用能力"));
        }
        let reqId = Uuid::new_v4().to_string();
        let modelRequest = ModelRequest {
            purpose: RequestPurpose::Generation,
            session_id: reqId.clone(),
            run_id: Some(reqId),
            settings: ModelSettings {
                thinking_level: resolveEffectiveThinkingLevel(thinkingLevel, &desc.reasoningLevels),
                context_window: Some(desc.contextWindow),
                max_output_tokens: Some(desc.maxOutputTokens),
            },
            model: bound.selectedModel(),
            system_prompt: systemPrompt.to_owned(),
            messages,
            tools,
        };
        bound
            .preflight(&modelRequest)
            .map_err(|e| ScienceError::bad(format!("模型请求预检失败：{e}")))?;

        let filter = Arc::new(Mutex::new(ScienceThinkFilter::new()));
        let emitFilter = Arc::clone(&filter);
        let emitCb = Arc::clone(&onDelta);
        let emit = move |delta: ModelDelta| -> anyhow::Result<()> {
            let chunks = {
                let mut f = emitFilter.lock();
                match delta {
                    ModelDelta::Thinking { delta, .. } => f.onThinking(&delta),
                    ModelDelta::Text { delta, .. } => f.onText(&delta),
                }
            };
            for chunk in chunks {
                emitCb(chunk);
            }
            Ok(())
        };

        let reply = bound
            .complete(&modelRequest, &emit, cancel.clone())
            .await
            .map_err(mapModelError)?;
        let tail = filter.lock().finish();
        for chunk in tail {
            onDelta(chunk);
        }
        Ok(reply)
    }

    pub(crate) async fn completeIntentText(
        &self,
        bound: &BoundModel,
        systemPrompt: &str,
        prompt: &str,
        cancel: &CancellationToken,
    ) -> anyhow::Result<String> {
        use RunOptionsThinkingLevel::{High, Low, Max, Medium, Minimal, Ultra, Xhigh};
        let desc = bound.description();
        let thinking = [Minimal, Low, Medium, High, Xhigh, Max, Ultra]
            .into_iter()
            .find(|level| desc.reasoningLevels.contains(level));
        let reqId = Uuid::new_v4().to_string();
        let request = ModelRequest {
            purpose: RequestPurpose::Generation,
            session_id: reqId.clone(),
            run_id: Some(reqId),
            model: bound.selectedModel(),
            settings: ModelSettings {
                thinking_level: thinking.map(|level| level.to_string()),
                context_window: None,
                max_output_tokens: Some(200),
            },
            system_prompt: systemPrompt.to_owned(),
            messages: vec![Message::User {
                content: vec![Content::Text {
                    text: prompt.to_owned(),
                }],
            }],
            tools: vec![],
        };
        bound.preflight(&request)?;
        let reply = bound.complete(&request, &|_| Ok(()), cancel.clone()).await?;
        let (text, _) = extractReplyTextAndThinking(&reply);
        Ok(text)
    }
}

impl ScienceChatClient for AuthorityScienceChatClient {
    fn complete<'a>(&'a self, request: ChatRequest<'a>) -> ScienceBoxFuture<'a, ScienceResult<ChatResponse>> {
        Box::pin(async move {
            let bound = self
                .bindForRequest(request.modelId, request.customProviderId, request.cancel)
                .await?;
            let messages = toKernelMessages(request.messages)?;
            let reply = self
                .completeStreamWithTools(
                    &bound,
                    StreamChatRequest {
                        thinkingLevel: request.thinkingLevel,
                        systemPrompt: request.systemPrompt,
                        messages,
                        tools: Vec::new(),
                        onDelta: request.onDelta,
                        cancel: request.cancel,
                    },
                )
                .await?;
            let (text, thinking) = extractReplyTextAndThinking(&reply);
            let (inputTokens, outputTokens) = match reply.usage {
                Some(u) => (Some(u.input), Some(u.output)),
                None => (None, None),
            };
            Ok(ChatResponse {
                text,
                thinking,
                inputTokens,
                outputTokens,
            })
        })
    }
}

pub(crate) fn toKernelMessages(items: &[ChatMessage]) -> ScienceResult<Vec<Message>> {
    if items.is_empty() {
        return Err(ScienceError::bad("对话消息列表不能为空"));
    }
    let mut out = Vec::with_capacity(items.len());
    for msg in items {
        let parts = vec![Content::Text {
            text: msg.content.clone(),
        }];
        match msg.role.trim() {
            "user" => out.push(Message::User { content: parts }),
            "assistant" => out.push(Message::Assistant {
                blocks: vec![Block::Text {
                    text: msg.content.clone(),
                }],
            }),
            other => {
                return Err(ScienceError::bad(format!("不支持的对话角色：{other}")));
            }
        }
    }
    Ok(out)
}

#[derive(Clone)]
pub struct AuthorityScienceVisionClient {
    authority: ModelAuthority,
    workspace: PathBuf,
    localOwner: bool,
    relayIdentity: Option<(Tenant, String)>,
}

impl AuthorityScienceVisionClient {
    pub fn new(
        authority: ModelAuthority,
        workspace: PathBuf,
        localOwner: bool,
        relayIdentity: Option<(Tenant, String)>,
    ) -> Self {
        Self {
            authority,
            workspace,
            localOwner,
            relayIdentity,
        }
    }
}

impl ScienceVisionClient for AuthorityScienceVisionClient {
    fn transcribePage<'a>(
        &'a self,
        request: VisionPageRequest<'a>,
    ) -> ScienceBoxFuture<'a, ScienceResult<VisionPageOutput>> {
        Box::pin(async move {
            let (parsedModel, parsedProvider) =
                parseModelAndProvider(request.modelId, request.customProviderId)?;
            if parsedProvider.is_some() && !self.localOwner {
                return Err(ScienceError::forbidden("接力或配对连接不可使用本机离线自定义供应商"));
            }
            let inputs = Arc::new(ScienceModelInputs {
                workspace: self.workspace.clone(),
                modelId: parsedModel,
                customProviderId: parsedProvider,
                localOwner: self.localOwner,
                relayIdentity: self.relayIdentity.clone(),
            });
            let workspaceStr = self.workspace.to_string_lossy().into_owned();
            let bound = self
                .authority
                .open(inputs, &workspaceStr, request.cancel)
                .await
                .map_err(mapModelError)?;
            let desc = bound.description();
            if !desc.vision {
                return Err(ScienceError::bad(
                    "所选模型未声明多模态视觉识图能力，请选择支持图像输入的网关模型",
                ));
            }

            let titlePart = request
                .paperTitle
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|t| format!("（《{t}》）"))
                .unwrap_or_default();
            let reqId = Uuid::new_v4().to_string();
            let modelRequest = ModelRequest {
                purpose: RequestPurpose::Generation,
                session_id: reqId.clone(),
                run_id: Some(reqId),
                settings: ModelSettings {
                    thinking_level: resolveEffectiveThinkingLevel(
                        Some(RunOptionsThinkingLevel::Off),
                        &desc.reasoningLevels,
                    ),
                    context_window: Some(desc.contextWindow),
                    max_output_tokens: Some(desc.maxOutputTokens.min(16_384)),
                },
                model: bound.selectedModel(),
                system_prompt: request.systemPrompt.to_owned(),
                messages: vec![Message::User {
                    content: vec![
                        Content::Text {
                            text: format!(
                                "请精确转写该学术 PDF 文档第 {}/{} 页{titlePart}的完整正文、公式与表格为规范 Markdown：",
                                request.pageNumber, request.totalPages
                            ),
                        },
                        Content::Image {
                            mime_type: "image/png".to_owned(),
                            data: request.pngBase64.to_owned(),
                        },
                    ],
                }],
                tools: Vec::new(),
            };
            bound
                .preflight(&modelRequest)
                .map_err(|e| ScienceError::bad(format!("视觉 OCR 请求预检失败：{e}")))?;

            let noop = |_delta: ModelDelta| -> anyhow::Result<()> { Ok(()) };
            let reply = bound
                .complete(&modelRequest, &noop, request.cancel.clone())
                .await
                .map_err(mapModelError)?;
            let (markdown, _) = extractReplyTextAndThinking(&reply);
            Ok(VisionPageOutput { markdown })
        })
    }
}

pub struct AuthorityScienceEmbedder {
    authority: ModelAuthority,
    localOwner: bool,
}

impl AuthorityScienceEmbedder {
    pub fn new(authority: ModelAuthority, localOwner: bool) -> Self {
        Self {
            authority,
            localOwner,
        }
    }
}

#[async_trait]
impl ScienceEmbedder for AuthorityScienceEmbedder {
    async fn embed(&self, model: &str, texts: &[String]) -> ScienceResult<Vec<Vec<f32>>> {
        embedTexts(&self.authority, model, self.localOwner, texts, 16 * 1024 * 1024)
            .await
            .map_err(|(status, msg)| ScienceError::new(status, "EMBEDDING_ERROR", msg))
    }
}

/// 网关暂未开放向量服务。Science 仅在本机主人启用自定义向量模型时使用混合检索。
pub async fn resolveScienceEmbedder(
    authority: Option<&ModelAuthority>,
    memory: &MemoryStore,
    localOwner: bool,
) -> Option<(Arc<dyn ScienceEmbedder>, String)> {
    let authority = authority?;
    let configured = memory.embeddingModel().ok()??;
    let modelId = configured.trim();
    if !localOwner || !modelId.starts_with("custom:") {
        return None;
    }
    Some((
        Arc::new(AuthorityScienceEmbedder::new(authority.clone(), localOwner)),
        modelId.to_owned(),
    ))
}
