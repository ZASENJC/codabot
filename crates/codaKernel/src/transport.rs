//! 由受监管的桌面宿主绑定一次目录选择，实际请求仍经过本代 B4 代理。
mod budget;
mod responses;
mod stream;
use anyhow::{Result, anyhow, bail, ensure};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderValue, Request, StatusCode, header},
    response::Response,
};
pub use budget::{
    budgetToolOutputs, minimumModelOutput, modelRequestLimits, pairedToolResults, plainToolText,
    preflightToolOutputs, toolAllowances, toolOutputPrefix, toolOutputReserve,
};
use coda::embedded::{
    Block, BoxFuture, CancellationToken, Content, Message, ModelDelta, ModelReply, ModelRequest,
    ModelTransport,
};
use coda_contracts::RunOptionsThinkingLevel;
use coda_core::{
    model::{
        DeviceAccess, ModelCallPlan, ModelCallTarget, ModelGateway, ModelProtocol,
        ProxyModelFrames, maxModelBodyBytes,
    },
    modelProxy::{MagpieBridge, ModelStreamFinished},
    offlineProviders::EmbeddedTextModel,
};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use stream::completionsReply;
use tower::ServiceExt;
use uuid::Uuid;
use zeroize::Zeroizing;

type Emit<'a> = dyn Fn(ModelDelta) -> Result<()> + Send + Sync + 'a;

const streamIdleTimeout: Duration = Duration::from_secs(300);
const streamTotalTimeout: Duration = Duration::from_secs(3600);
const maxTransientRetries: usize = 3;
const retryBaseDelaysMs: [u64; 3] = [1000, 2000, 4000];
const maxRetryAfterSecs: u64 = 30;

#[derive(Debug)]
pub(super) struct StreamTransientError {
    pub(super) code: String,
    pub(super) message: String,
    pub(super) retryAfterSecs: Option<u64>,
}

impl std::fmt::Display for StreamTransientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.message.is_empty() {
            f.write_str(&self.code)
        } else {
            f.write_str(&self.message)
        }
    }
}

impl std::error::Error for StreamTransientError {}

pub(super) fn isTransientStreamCode(code: &str) -> bool {
    let lower = code.trim().to_ascii_lowercase();
    lower == "overloaded_error" || lower.starts_with("rate_limit")
}

pub(super) fn isContextLengthExceeded(code: Option<&str>, message: Option<&str>) -> bool {
    if code.is_some_and(|c| {
        matches!(
            c.trim().to_ascii_lowercase().as_str(),
            "context_length_exceeded"
                | "prompt_too_long"
                | "model_context_window_exceeded"
                | "context_window_exceeded"
        )
    }) {
        return true;
    }
    message.is_some_and(|m| {
        let lower = m.to_ascii_lowercase();
        [
            "prompt is too long",
            "prompt too long",
            "context_length_exceeded",
            "maximum context length",
            "exceeds the context window",
            "context window exceeded",
            "exceed context limit",
            "input is too long for requested model",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
    })
}

fn retryAfterForError(error: &anyhow::Error) -> Option<Option<u64>> {
    if let Some(failure) = error.downcast_ref::<ProxyFailure>() {
        if matches!(failure.status.as_u16(), 429 | 500 | 502 | 503 | 504 | 529)
            && !matches!(
                failure.code.as_deref(),
                Some(
                    "MODEL_PROTOCOL"
                        | "PROVIDER_URL_INVALID"
                        | "CREDENTIAL_INVALID"
                        | "VAULT_UNAVAILABLE"
                        | "ORIGIN_INVALID"
                        | "FORBIDDEN_ORIGIN"
                )
            )
        {
            return Some(failure.retryAfterSecs);
        }
        return None;
    }
    if let Some(streamErr) = error.downcast_ref::<StreamTransientError>() {
        return Some(streamErr.retryAfterSecs);
    }
    if let Some(modelErr) = error.downcast_ref::<coda_core::model::ModelError>()
        && matches!(
            modelErr,
            coda_core::model::ModelError::Vault(
                coda_core::credentials::VaultError::Timeout
                    | coda_core::credentials::VaultError::Unavailable
            ) | coda_core::model::ModelError::Protocol
        )
    {
        return Some(None);
    }
    if matches!(
        transportFailureKind(error),
        Some(TransportFailureKind::StreamIdleTimeout)
    ) {
        return Some(None);
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportFailureKind {
    OutputTruncated,
    StreamTimeout,
    StreamIdleTimeout,
    ContentRefused,
    InvalidStreamResponse,
}

#[derive(Debug)]
pub(super) struct TransportFailure {
    pub(super) kind: TransportFailureKind,
    pub(super) message: &'static str,
}

impl TransportFailure {
    pub(super) fn new(kind: TransportFailureKind, message: &'static str) -> Self {
        Self { kind, message }
    }
}

impl std::fmt::Display for TransportFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message)
    }
}

impl std::error::Error for TransportFailure {}

/// 识别模型传输层的结构化失败类型，保持既有 `.to_string()` 文案不变。
pub fn transportFailureKind(error: &anyhow::Error) -> Option<TransportFailureKind> {
    error
        .downcast_ref::<TransportFailure>()
        .map(|failure| failure.kind)
}

pub(super) async fn nextFrameWithIdle(frames: &mut ProxyModelFrames) -> Result<Vec<u8>> {
    match tokio::time::timeout(streamIdleTimeout, frames.nextData()).await {
        Ok(Ok(data)) => Ok(data),
        Ok(Err(coda_core::model::ModelError::Vault(
            coda_core::credentials::VaultError::Timeout,
        )))
        | Err(_) => Err(TransportFailure::new(
            TransportFailureKind::StreamIdleTimeout,
            "模型流超时（超过 300 秒未收到新数据）",
        )
        .into()),
        Ok(Err(err)) => Err(err.into()),
    }
}

pub const maxModelMessages: usize = 4_000;
pub const messageLimitCode: &str = "MODEL_MESSAGE_LIMIT";
pub const messageLimitHint: &str =
    "当前请求超过 4,000 条消息上限。请从较早的消息处分支继续，或新建对话。";

/// 只能由已核验工程、目录和接力上下文的宿主构造。协议和模型能力均来自该目录项。
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopModelGrant {
    pub modelId: String,
    pub protocol: ModelProtocol,
    pub streaming: bool,
    pub toolCalls: bool,
    #[serde(default)]
    pub vision: bool,
    pub reasoningLevels: Vec<RunOptionsThinkingLevel>,
    pub contextWindow: usize,
    pub maxOutputTokens: usize,
    pub target: Target,
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Target {
    Online {
        tenant: String,
        epoch: String,
    },
    Magpie {
        providerId: String,
        deviceAccess: String,
        bridge: MagpieBridge,
    },
    Custom {
        providerId: String,
        deviceAccess: String,
    },
}

#[derive(Clone)]
pub struct DesktopModelProxy {
    router: Router,
    token: Arc<Zeroizing<String>>,
}

impl DesktopModelProxy {
    /// 原生回合的代理只在进程内调用，路由与令牌由同一宿主一次性装配。
    pub fn inProcess(build: impl FnOnce(String) -> Router) -> Self {
        let token = Arc::new(Zeroizing::new(Uuid::new_v4().to_string()));
        Self::new(build(token.to_string()), token)
    }

    pub fn new(router: Router, token: Arc<Zeroizing<String>>) -> Self {
        Self { router, token }
    }

    /// 在创建运行或压缩命令前调用。目录标识决定上游模型，网络地址和凭据只由 B4 决定。
    pub async fn bind(
        &self,
        grant: DesktopModelGrant,
        workspace: &str,
    ) -> Result<DesktopModelTransport> {
        ensure!(
            matches!(
                grant.protocol,
                ModelProtocol::OpenAiCompletions
                    | ModelProtocol::OpenAiResponses
                    | ModelProtocol::AnthropicMessages
            ),
            "所选模型协议暂不支持"
        );
        ensure!(
            grant.streaming && grant.contextWindow > 0 && grant.maxOutputTokens > 0,
            "模型流式能力或预算无效"
        );
        let (model, target, path, preflight, input) = match &grant.target {
            Target::Online { tenant, epoch } => {
                ensure!(
                    !grant.modelId.starts_with("custom:"),
                    "账号模型不能绑定离线供应商"
                );
                (
                    grant.modelId.as_str(),
                    ModelCallTarget::Online { tenant, epoch },
                    "/m/online/v1".to_owned(),
                    "/_control/model/online/preflight",
                    json!({"tenant":tenant,"epoch":epoch,"modelId":grant.modelId,"protocol":grant.protocol}),
                )
            }
            Target::Custom {
                providerId,
                deviceAccess,
            }
            | Target::Magpie {
                providerId,
                deviceAccess,
                ..
            } => {
                if deviceAccess != "localOwner" {
                    return Err(coda_core::model::ModelError::Denied.into());
                }
                let model = grant
                    .modelId
                    .strip_prefix(&format!("custom:{providerId}:"))
                    .ok_or_else(|| anyhow!("目录模型与供应商不匹配"))?;
                let family = if grant.protocol == ModelProtocol::AnthropicMessages {
                    "anthropic"
                } else {
                    "openai"
                };
                (
                    model,
                    ModelCallTarget::Custom {
                        providerId,
                        deviceAccess: DeviceAccess::LocalOwner,
                    },
                    format!("/m/custom/{providerId}/{family}"),
                    "/_control/model/custom/preflight",
                    json!({"providerId":providerId,"deviceAccess":deviceAccess,"modelId":model,"protocol":grant.protocol}),
                )
            }
        };
        ModelGateway::preflightCall(&ModelCallPlan {
            target,
            protocol: grant.protocol,
            expectedModelId: Some(model),
            bodyLen: 0,
            bodyModelId: Some(model),
        })?;
        ensure!(
            HeaderValue::from_str(model)?.to_str().is_ok(),
            "模型标识不能用于代理标头"
        );
        let upstream = model.to_owned();
        let path = format!("{path}/{}", grant.protocol.upstreamPath(None)?);
        let transport = DesktopModelTransport {
            proxy: self.clone(),
            grant,
            path,
            upstream,
            workspace: workspace.to_owned(),
            signed: Mutex::default(),
        };
        let mut request = transport
            .post(preflight)
            .body(Body::from(serde_json::to_vec(&input)?))?;
        transport.addSelection(&mut request, false, None, None, None);
        let response = tokio::time::timeout(
            Duration::from_secs(15),
            self.router.clone().oneshot(request),
        )
        .await??;
        let response = checkedResponse(response).await?;
        let result: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await?)?;
        ensure!(result["ok"] == true, "模型预检失败");
        Ok(transport)
    }
}

#[derive(Debug)]
struct ProxyFailure {
    status: StatusCode,
    code: Option<String>,
    message: Option<String>,
    noCharge: bool,
    retryAfterSecs: Option<u64>,
}
impl std::fmt::Display for ProxyFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(msg) = &self.message
            && (self.status.is_client_error()
                || (self.status.is_server_error()
                    && self.status != StatusCode::BAD_GATEWAY
                    && self.code.as_deref() == Some("upstream_error")))
        {
            return f.write_str(msg);
        }
        write!(f, "模型代理返回 HTTP {}", self.status.as_u16())
    }
}
impl std::error::Error for ProxyFailure {}

#[derive(Clone, Copy, Debug)]
pub struct ProxyFailureDetail<'a> {
    pub status: StatusCode,
    pub code: Option<&'a str>,
    pub message: Option<&'a str>,
    pub noCharge: bool,
    pub retryAfterSecs: Option<u64>,
}

/// 读取由受信 B4 代理返回的 HTTP 状态码与错误码，供宿主映射非 5xx 业务提示。
pub fn proxyFailureStatus(error: &anyhow::Error) -> Option<(StatusCode, Option<&str>)> {
    error
        .downcast_ref::<ProxyFailure>()
        .map(|failure| (failure.status, failure.code.as_deref()))
}

/// 读取由受信 B4 代理返回的完整错误详情（含状态码、错误码、脱敏说明、noCharge 与 Retry-After）。
pub fn proxyFailureDetail(error: &anyhow::Error) -> Option<ProxyFailureDetail<'_>> {
    error
        .downcast_ref::<ProxyFailure>()
        .map(|failure| ProxyFailureDetail {
            status: failure.status,
            code: failure.code.as_deref(),
            message: failure.message.as_deref(),
            noCharge: failure.noCharge,
            retryAfterSecs: failure.retryAfterSecs,
        })
}

/// 对受信代理响应仅暴露状态和固定错误码。
pub fn preflightFailure(error: &anyhow::Error) -> (StatusCode, &'static str) {
    let status = if let Some(failure) = error.downcast_ref::<ProxyFailure>() {
        failure.status
    } else if let Some(failure) = error.downcast_ref::<coda_core::model::ModelError>() {
        return (
            StatusCode::from_u16(failure.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
            failure.code(),
        );
    } else if error.is::<tokio::time::error::Elapsed>() {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    };
    let code = match status {
        StatusCode::UNAUTHORIZED => "ACCOUNT_REQUIRED",
        StatusCode::FORBIDDEN => "MODEL_DENIED",
        StatusCode::NOT_FOUND => "MODEL_UNAVAILABLE",
        StatusCode::CONFLICT => "MODEL_CONFLICT",
        StatusCode::PAYMENT_REQUIRED => "MODEL_PAYMENT_REQUIRED",
        StatusCode::TOO_MANY_REQUESTS => "MODEL_BUSY",
        s if s.is_server_error() => "MODEL_GATEWAY_UNAVAILABLE",
        _ => "MODEL_PREFLIGHT",
    };
    (status, code)
}

async fn checkedResponse(response: Response) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let headerCode = response
        .headers()
        .get("x-coda-model-error-code")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(128).collect::<String>());
    let mut noCharge = [
        "x-coda-no-charge",
        "x-coda-model-no-charge",
        "x-partner-no-charge",
    ]
    .iter()
    .any(|name| {
        response
            .headers()
            .get(*name)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| {
                let t = v.trim();
                t == "1" || t.eq_ignore_ascii_case("true")
            })
    });
    let retryAfterSecs = response
        .headers()
        .get(header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&secs| secs > 0);
    let mut code = None;
    let mut errType = None;
    let mut message = None;
    if let Ok(bytes) = to_bytes(response.into_body(), 8192).await
        && let Ok(parsed) = serde_json::from_slice::<Value>(&bytes)
    {
        let errObj = parsed.get("error").and_then(Value::as_object);
        errType = errObj
            .and_then(|e| e.get("type"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(128).collect::<String>());
        code = errObj
            .and_then(|e| e.get("code"))
            .or_else(|| parsed.get("code"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(128).collect());
        if let Some(details) = errObj
            .and_then(|e| e.get("details"))
            .and_then(Value::as_array)
        {
            for item in details {
                if code.is_none()
                    && let Some(reason) = item.get("reason").and_then(Value::as_str)
                    && !reason.trim().is_empty()
                {
                    code = Some(reason.trim().chars().take(128).collect());
                }
                if item
                    .get("metadata")
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("no_charge"))
                    .is_some_and(|v| {
                        v.as_bool() == Some(true)
                            || v.as_str()
                                .is_some_and(|s| s == "1" || s.eq_ignore_ascii_case("true"))
                    })
                {
                    noCharge = true;
                }
            }
        }
        if errObj
            .and_then(|e| e.get("no_charge"))
            .and_then(Value::as_bool)
            == Some(true)
            || parsed.get("no_charge").and_then(Value::as_bool) == Some(true)
        {
            noCharge = true;
        }
        message = errObj
            .and_then(|e| e.get("message"))
            .or_else(|| parsed.get("message"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(200).collect());
    }
    let resolvedCode = code.or(headerCode).or(errType);
    if status.is_client_error()
        && isContextLengthExceeded(resolvedCode.as_deref(), message.as_deref())
    {
        return Err(crate::KernelError("MODEL_CONTEXT_LIMIT").into());
    }
    Err(ProxyFailure {
        status,
        code: resolvedCode,
        message,
        noCharge,
        retryAfterSecs,
    }
    .into())
}

struct PreparedRequest {
    bytes: axum::body::Bytes,
    sessionId: String,
    offlineResponses: bool,
    compaction: bool,
    interleavedThinking: bool,
    usesTools: bool,
    thinking: Option<String>,
    window: usize,
    output: usize,
}

impl PreparedRequest {
    fn buildRequest(&self, transport: &DesktopModelTransport) -> Result<Request<Body>> {
        let id = Uuid::new_v4().to_string();
        let mut builder = transport
            .post(&transport.path)
            .header(header::ACCEPT, "text/event-stream")
            .header("x-coda-model-id", &transport.upstream)
            .header("x-coda-model-request-id", &id)
            .header("idempotency-key", id)
            .header("x-coda-session-id", &self.sessionId);
        if self.offlineResponses {
            // 带下划线的 session_id 会被 Nginx 等入口丢弃，要求会话跟踪的上游读 X-Session-ID。
            builder = builder.header("x-session-id", &self.sessionId);
        }
        if self.compaction {
            builder = builder.header("x-coda-compact", "1");
        }
        if self.interleavedThinking {
            builder = builder.header("anthropic-beta", "interleaved-thinking-2025-05-14");
        }
        builder = match &transport.grant.target {
            Target::Online { tenant, epoch } => builder
                .header("x-coda-account-tenant", tenant)
                .header("x-coda-account-epoch", epoch),
            Target::Custom { deviceAccess, .. } | Target::Magpie { deviceAccess, .. } => {
                builder.header("x-coda-device-access", deviceAccess)
            }
        };
        let mut request = builder.body(Body::from(self.bytes.clone()))?;
        transport.addSelection(
            &mut request,
            self.usesTools,
            self.thinking.clone(),
            Some(self.window),
            Some(self.output),
        );
        Ok(request)
    }
}

/// 每个运行独占一个实例。Messages 的签名思考块只供本轮工具续调使用。
pub struct DesktopModelTransport {
    proxy: DesktopModelProxy,
    grant: DesktopModelGrant,
    path: String,
    upstream: String,
    workspace: String,
    signed: Mutex<HashMap<String, Vec<(usize, Value)>>>,
}

fn workspaceVariants(path: &str) -> [String; 2] {
    [path.replace('\\', "/"), path.replace('/', "\\")]
}

impl DesktopModelTransport {
    fn post(&self, path: &str) -> axum::http::request::Builder {
        Request::post(path)
            .header("x-coda-vault-proxy-token", self.proxy.token.as_str())
            .header(header::CONTENT_TYPE, "application/json")
    }
    fn addSelection(
        &self,
        request: &mut Request<Body>,
        tools: bool,
        thinking: Option<String>,
        window: Option<usize>,
        output: Option<usize>,
    ) {
        if let Target::Magpie { bridge, .. } = &self.grant.target {
            request.extensions_mut().insert(bridge.clone());
        }
        if !matches!(self.grant.target, Target::Online { .. }) {
            request.extensions_mut().insert(EmbeddedTextModel {
                id: self.upstream.clone(),
                protocol: self.grant.protocol,
                tools,
                thinking,
                contextWindow: window,
                maxOutputTokens: output,
            });
        }
    }
    fn anthropic(&self) -> bool {
        self.grant.protocol == ModelProtocol::AnthropicMessages
    }

    fn preparePayload(&self, req: &ModelRequest) -> Result<PreparedRequest> {
        let provider = match &self.grant.target {
            Target::Online { .. } => None,
            Target::Custom { providerId, .. } | Target::Magpie { providerId, .. } => {
                Some(providerId)
            }
        };
        ensure!(
            req.model.id == self.grant.modelId && req.model.provider.as_ref() == provider,
            "模型或供应商与已授权选择不匹配"
        );
        let usesTools = !req.tools.is_empty() || req.messages.iter().any(|m| matches!(m, Message::Tool {..}) || matches!(m, Message::Assistant {blocks} if blocks.iter().any(|b| matches!(b, Block::ToolCall {..}))));
        ensure!(!usesTools || self.grant.toolCalls, "模型未声明工具调用能力");
        ensure!(
            req.messages.len() <= maxModelMessages,
            crate::KernelError(messageLimitCode)
        );
        ensure!(
            !req.messages.is_empty() && req.tools.len() <= 256,
            "消息或工具数量无效"
        );
        let level = req.settings.thinking_level.as_deref();
        if let Some(level) = level {
            ensure!(
                self.grant.reasoningLevels.contains(&level.parse()?),
                "不支持所选思考强度"
            );
        }
        let window = req
            .settings
            .context_window
            .unwrap_or(self.grant.contextWindow);
        ensure!(
            window > 0 && window <= self.grant.contextWindow,
            "上下文上限超过目录声明"
        );
        let max = req
            .settings
            .max_output_tokens
            .unwrap_or(self.grant.maxOutputTokens)
            .min(self.grant.maxOutputTokens);
        ensure!(max > 0, "输出预算无效");
        let responses = self.grant.protocol == ModelProtocol::OpenAiResponses;
        let mut payload = if responses {
            self.responsesPayload(req)?
        } else {
            self.payload(req)?
        };
        let output = window.saturating_sub(budget::promptTokens(req)?).min(max);
        ensure!(output > 0, crate::KernelError("MODEL_CONTEXT_LIMIT"));
        let minimum = minimumModelOutput(self.grant.protocol, &req.model.id, level);
        // 在线网关按 x-coda-session-id 自行处理缓存，直连上游时才由这里补齐。
        let offline = !matches!(self.grant.target, Target::Online { .. });
        let offlineResponses = responses && offline;
        let compaction = req.purpose == coda::embedded::RequestPurpose::Compaction;
        if responses {
            ensure!(
                output >= minimum,
                crate::KernelError("MODEL_RESPONSES_MIN_OUTPUT")
            );
            payload["max_output_tokens"] = json!(output);
            if offlineResponses {
                payload["prompt_cache_key"] = json!(promptCacheKey(&req.session_id));
            }
        } else {
            payload["max_tokens"] = json!(output);
        }
        if self.anthropic() {
            if offline {
                addCacheBreakpoints(&mut payload, compaction);
            }
            if let Some(level) = level.filter(|v| *v != "off") {
                if let Some(claude46) = adaptiveClaude(&self.upstream) {
                    let effort = match level {
                        "minimal" | "low" => "low",
                        "medium" => "medium",
                        "high" => "high",
                        "xhigh" if !claude46 => "xhigh",
                        _ => "max",
                    };
                    // 4.7 起思考内容默认不返回，显式要摘要，思考区才有内容。
                    payload["thinking"] = if claude46 {
                        json!({"type":"adaptive"})
                    } else {
                        json!({"type":"adaptive","display":"summarized"})
                    };
                    payload["output_config"] = json!({"effort": effort});
                } else {
                    let target = match level {
                        "minimal" => 1024,
                        "low" => 2048,
                        "medium" => 8192,
                        _ => 16384,
                    };
                    let budget = output.saturating_sub(1024).min(target);
                    ensure!(
                        output >= minimum,
                        crate::KernelError("MODEL_THINKING_BUDGET")
                    );
                    payload["thinking"] = json!({"type":"enabled","budget_tokens":budget});
                }
            }
        } else if responses {
            match level {
                None => (),
                Some("off") => payload["reasoning"] = json!({"effort":"none"}),
                Some(effort) => {
                    payload["reasoning"] = json!({"effort":effort,"summary":"auto"});
                    payload["include"] = json!(["reasoning.encrypted_content"]);
                }
            }
        } else if let Some(level) = level {
            payload["reasoning_effort"] = json!(if level == "off" { "none" } else { level });
        }
        let bytes = serde_json::to_vec(&payload)?;
        ensure!(bytes.len() <= maxModelBodyBytes, "请求超过模型代理限制");
        Ok(PreparedRequest {
            bytes: bytes.into(),
            sessionId: req.session_id.clone(),
            offlineResponses,
            compaction,
            interleavedThinking: self.anthropic() && payload["thinking"]["type"] == "enabled",
            usesTools,
            thinking: level.map(str::to_owned),
            window,
            output,
        })
    }

    fn scrub(&self, s: &str) -> String {
        if self.workspace.len() <= 1 || s.starts_with("data:") {
            return s.to_owned();
        }
        let [forward, back] = workspaceVariants(&self.workspace);
        s.replace(&self.workspace, "{workspace}")
            .replace(&forward, "{workspace}")
            .replace(&back, "{workspace}")
    }
    fn scrubValue(&self, v: &mut Value) {
        match v {
            Value::String(s) => *s = self.scrub(s),
            Value::Array(arr) => arr.iter_mut().for_each(|v| self.scrubValue(v)),
            Value::Object(map) => map.values_mut().for_each(|v| self.scrubValue(v)),
            _ => (),
        }
    }
    fn part(&self, part: &Content, imageBytes: &mut usize) -> Result<Value> {
        match part {
            Content::Text { text } => Ok(self.textPart(text)),
            // ACT: 目录只声明 vision，本仓库也没有现成的音视频上游格式，媒体一律投影为占位文本。
            // 目录声明对应输入能力、协议有确定格式后，再按授权原生发送。
            Content::Audio { .. } | Content::Video { .. } | Content::Resource { .. } => {
                Ok(self.textPart(&mediaText(part)?))
            }
            Content::Image { mime_type, data } => {
                ensure!(
                    self.grant.vision,
                    crate::KernelError("MODEL_VISION_UNSUPPORTED")
                );
                ensure!(
                    matches!(
                        mime_type.as_str(),
                        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
                    ),
                    crate::KernelError("MODEL_IMAGE_FORMAT")
                );
                *imageBytes += data.len();
                ensure!(
                    *imageBytes <= 20 * 1024 * 1024,
                    crate::KernelError("MODEL_IMAGES_TOO_LARGE")
                );
                if self.anthropic() {
                    Ok(
                        json!({"type":"image","source":{"type":"base64","media_type":mime_type,"data":data}}),
                    )
                } else {
                    let url = Value::String(format!("data:{mime_type};base64,{data}"));
                    if self.grant.protocol == ModelProtocol::OpenAiResponses {
                        let mut part = json!({"type":"input_image","detail":"auto"});
                        part["image_url"] = url;
                        Ok(part)
                    } else {
                        let mut part = json!({"type":"image_url","image_url":{}});
                        part["image_url"]["url"] = url;
                        Ok(part)
                    }
                }
            }
        }
    }
    fn textPart(&self, text: &str) -> Value {
        let kind = if self.grant.protocol == ModelProtocol::OpenAiResponses {
            "input_text"
        } else {
            "text"
        };
        json!({"type":kind, "text":self.scrub(text)})
    }
    fn parts(&self, content: &[Content], imageBytes: &mut usize) -> Result<Vec<Value>> {
        ensure!(content.len() <= 1024, "消息内容过多");
        content
            .iter()
            .map(|part| self.part(part, imageBytes))
            .collect()
    }
    fn payload(&self, req: &ModelRequest) -> Result<Value> {
        let native = self.anthropic();
        let mut system = vec![];
        let mut messages = vec![];
        let mut addSystem = |text: String, messages: &mut Vec<Value>| {
            if native {
                system.push(text);
            } else {
                messages.push(json!({"role":"system","content":text}));
            }
        };
        if !req.system_prompt.is_empty() {
            addSystem(self.scrub(&req.system_prompt), &mut messages);
        }
        let mut imageBytes = 0;
        let mut toolImages = Vec::new();
        let mut history = req.messages.iter().peekable();
        while let Some(msg) = history.next() {
            let mut message = match msg {
                Message::System { content } => {
                    ensure!(
                        !native || messages.is_empty(),
                        "Messages 不支持会话中途插入系统消息"
                    );
                    addSystem(self.scrub(&plain(content)?), &mut messages);
                    continue;
                }
                Message::Summary { text } => {
                    json!({"role":"user","content":[{"type":"text","text":self.scrub(text)}]})
                }
                Message::Custom(crate::embedded::CustomMessage { content, .. })
                | Message::User { content } => {
                    multipartMessage("user", self.parts(content, &mut imageBytes)?)
                }
                Message::Assistant { blocks } => self.assistant(blocks)?,
                Message::Tool {
                    call_id, result, ..
                } if native => {
                    let mut part = json!({"type":"tool_result","tool_use_id":call_id,"is_error":result.is_error});
                    part["content"] = Value::Array(self.parts(&result.content, &mut imageBytes)?);
                    multipartMessage("user", vec![part])
                }
                Message::Tool {
                    call_id, result, ..
                } => {
                    ensure!(result.content.len() <= 1024, "消息内容过多");
                    let mut texts = vec![];
                    let mut hasImage = false;
                    for part in &result.content {
                        match part {
                            Content::Text { text } => texts.push(self.scrub(text)),
                            Content::Image { .. } => {
                                hasImage = true;
                                toolImages.push(self.part(part, &mut imageBytes)?);
                            }
                            Content::Audio { .. }
                            | Content::Video { .. }
                            | Content::Resource { .. } => texts.push(self.scrub(&mediaText(part)?)),
                        }
                    }
                    let text = texts.join("\n");
                    let text = if !text.trim().is_empty() {
                        &text
                    } else if hasImage {
                        "(see attached image)"
                    } else {
                        "(no tool output)"
                    };
                    json!({"role":"tool","tool_call_id":call_id,"content":text})
                }
                Message::Aborted { .. } => bail!("中止历史须经内核投影"),
            };
            if native
                && messages
                    .last()
                    .is_some_and(|prev: &Value| prev["role"] == message["role"])
            {
                let previous = messages
                    .last_mut()
                    .and_then(|m| m["content"].as_array_mut())
                    .ok_or_else(|| anyhow!("无效消息块"))?;
                previous.append(
                    message["content"]
                        .as_array_mut()
                        .ok_or_else(|| anyhow!("无效消息块"))?,
                );
            } else {
                messages.push(message);
            }
            if !toolImages.is_empty() && !matches!(history.peek(), Some(Message::Tool { .. })) {
                let mut parts =
                    vec![json!({"type":"text","text":"Attached image(s) from tool result:"})];
                parts.append(&mut toolImages);
                messages.push(multipartMessage("user", parts));
            }
        }
        let mut body = json!({"model":self.upstream,"stream":true});
        body["messages"] = Value::Array(messages);
        if native {
            if !system.is_empty() {
                body["system"] = json!(system.join("\n\n"));
            }
        } else {
            body["stream_options"] = json!({"include_usage":true});
            body["n"] = json!(1);
        }
        if !req.tools.is_empty() {
            let tools = req.tools.iter().map(|tool| {
                let mut parameters = Value::Object(tool.parameters.clone());
                self.scrubValue(&mut parameters);
                let description = self.scrub(&tool.description);
                if native {json!({"name":tool.name,"description":description,"input_schema":parameters})}
                else {json!({"type":"function","function":{"name":tool.name,"description":description,"parameters":parameters}})}
            }).collect();
            body["tools"] = Value::Array(tools);
        }
        Ok(body)
    }
    fn assistant(&self, blocks: &[Block]) -> Result<Value> {
        let mut parts = vec![];
        let mut calls = vec![];
        let mut text = String::new();
        let mut firstCall = None;
        for block in blocks {
            match block {
                Block::Text { text: raw } => {
                    let t = self.scrub(raw);
                    if !t.is_empty() {
                        if self.anthropic() {
                            parts.push(json!({"type":"text","text":t}));
                        } else {
                            text.push_str(&t);
                        }
                    }
                }
                Block::ToolCall { call } => {
                    firstCall.get_or_insert(&call.id);
                    let mut args = Value::Object(call.args.clone());
                    self.scrubValue(&mut args);
                    if self.anthropic() {
                        parts.push(
                            json!({"type":"tool_use","id":call.id,"name":call.name,"input":args}),
                        );
                    } else {
                        calls.push(json!({"type":"function","id":call.id,"function":{"name":call.name,"arguments":serde_json::to_string(&args)?}}));
                    }
                }
                Block::Thinking { .. } => (),
                Block::Image { .. } => return Err(crate::KernelError("MODEL_IMAGE_ROLE").into()),
                // 助手历史里的媒体引用同样只发占位文本，与正文分行。
                Block::Audio { .. } | Block::Video { .. } | Block::Resource { .. } => {
                    let t = self.scrub(&blockText(block)?);
                    if self.anthropic() {
                        parts.push(json!({"type":"text","text":t}));
                    } else {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(&t);
                    }
                }
            }
        }
        if self.anthropic() {
            if let Some(signed) = firstCall.and_then(|id| self.signed.lock().get(id).cloned()) {
                for (index, block) in signed {
                    ensure!(index <= parts.len(), "签名块与工具历史不匹配");
                    parts.insert(index, block);
                }
            }
            if parts.is_empty() {
                parts.push(json!({"type":"text","text":"（无正文）"}));
            }
            return Ok(multipartMessage("assistant", parts));
        }
        if text.is_empty() && calls.is_empty() {
            text.push_str("（无正文）");
        }
        let mut msg = json!({"role":"assistant","content":text});
        if !calls.is_empty() {
            msg["tool_calls"] = Value::Array(calls);
        }
        Ok(msg)
    }
}

/// Claude 4.6 及以后（含 5.x、Fable、Mythos）只接受 `adaptive` 思考加 `output_config.effort`，
/// 4.7 起发 `budget_tokens` 直接 400。返回值表示是否为 4.6（没有 xhigh，思考摘要默认返回）。
/// 更早的 Claude 与走 Anthropic 协议的第三方模型返回 `None`，沿用 `budget_tokens`。
/// 模型名可带供应商前缀与日期、版本后缀，如 `us.anthropic.claude-opus-4-7-v1:0`。
fn adaptiveClaude(model: &str) -> Option<bool> {
    let model = model.to_ascii_lowercase();
    let rest = &model[model.rfind("claude-")? + "claude-".len()..];
    let parts: Vec<&str> = rest
        .split(['-', '.', '_', '@', ':', '/'])
        .filter(|s| !s.is_empty())
        .collect();
    let small = |i: usize| {
        parts
            .get(i)
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|n| *n < 100)
    };
    let (major, minor) = match small(0) {
        Some(major) => (major, small(1).unwrap_or(0)),
        None if matches!(
            parts.first(),
            Some(&("opus" | "sonnet" | "haiku" | "fable" | "mythos"))
        ) =>
        {
            (small(1)?, small(2).unwrap_or(0))
        }
        None => return None,
    };
    match (major, minor) {
        (5.., _) | (4, 7..) => Some(false),
        (4, 6) => Some(true),
        _ => None,
    }
}

// json! 会重新序列化嵌入的表达式，直接移入内容数组以免复制已有的文本和图片。
fn multipartMessage(role: &str, parts: Vec<Value>) -> Value {
    let mut message = json!({"role":role});
    message["content"] = Value::Array(parts);
    message
}

/// 直连 Messages 的固定前缀和续轮消息各最多一个标记。压缩输入即使含助手历史也只标固定前缀。
fn addCacheBreakpoints(body: &mut Value, compaction: bool) {
    let marker = json!({"type": "ephemeral"});
    let hasTools = body["tools"].as_array().is_some_and(|t| !t.is_empty());
    if body["system"]
        .as_str()
        .is_some_and(|s| !s.trim().is_empty())
    {
        let mut block = json!({"type": "text", "cache_control": marker});
        block["text"] = body["system"].take();
        body["system"] = Value::Array(vec![block]);
    } else if hasTools && let Some(tool) = body["tools"].as_array_mut().and_then(|t| t.last_mut()) {
        tool["cache_control"] = marker.clone();
    }
    if compaction {
        return;
    }
    let Some(messages) = body["messages"].as_array_mut() else {
        return;
    };
    if !hasTools && !messages.iter().any(|m| m["role"] == "assistant") {
        return;
    }
    fn cacheable(block: &Value) -> bool {
        match block["type"].as_str() {
            Some("text") => block["text"].as_str().is_some_and(|t| !t.trim().is_empty()),
            Some("tool_result") => match &block["content"] {
                Value::String(text) => !text.trim().is_empty(),
                Value::Array(parts) => parts.iter().any(cacheable),
                _ => false,
            },
            Some("image" | "tool_use" | "document") => true,
            _ => false,
        }
    }
    if let Some(blocks) = messages
        .last_mut()
        .and_then(|m| m["content"].as_array_mut())
        && let Some(block) = blocks.iter_mut().rev().find(|b| cacheable(b))
    {
        block["cache_control"] = marker;
    }
}

/// 与网关 `promptCacheKeyFor` 相同：不超过 64 个 UTF-16 单元原样使用，过长取 SHA-256 十六进制摘要，
/// 同一会话始终得到同一个键。
fn promptCacheKey(session: &str) -> String {
    if session.encode_utf16().count() <= 64 {
        return session.to_owned();
    }
    ring::digest::digest(&ring::digest::SHA256, session.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(super) fn mediaText(part: &Content) -> Result<String> {
    coda::embedded::format_media_placeholder(part).ok_or_else(|| anyhow!("媒体块无效"))
}
pub(super) fn blockText(block: &Block) -> Result<String> {
    coda::embedded::format_block_media_placeholder(block).ok_or_else(|| anyhow!("媒体块无效"))
}

fn textContent(content: &Content) -> Result<std::borrow::Cow<'_, str>> {
    match content {
        Content::Text { text } => Ok(text.into()),
        Content::Image { .. } => Err(crate::KernelError("MODEL_IMAGE_ROLE").into()),
        Content::Audio { .. } | Content::Video { .. } | Content::Resource { .. } => {
            Ok(mediaText(content)?.into())
        }
    }
}

fn plain(content: &[Content]) -> Result<String> {
    ensure!(content.len() <= 1024, "消息内容过多");
    content
        .iter()
        .map(textContent)
        .collect::<Result<Vec<_>>>()
        .map(|parts| parts.join("\n"))
}

impl ModelTransport for DesktopModelTransport {
    fn preflight(&self, request: &ModelRequest) -> Result<()> {
        self.preparePayload(request).map(drop)
    }
    fn complete<'a>(
        &'a self,
        req: &'a ModelRequest,
        emit: &'a Emit<'_>,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<ModelReply>> {
        Box::pin(async move {
            let prepared = self.preparePayload(req)?;
            let mut attempt = 0usize;
            loop {
                if cancel.is_cancelled() {
                    bail!("已取消");
                }
                let request = prepared.buildRequest(self)?;
                let emitted = AtomicBool::new(false);
                let emittedRef = &emitted;
                let mut finished = None;
                let attemptResult = match tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Err(anyhow!("已取消")),
                    r = self.proxy.router.clone().oneshot(request) => checkedResponse(r?).await,
                } {
                    Ok(mut response) => {
                        finished = response.extensions_mut().remove::<ModelStreamFinished>();
                        let read = async move {
                            ensure!(
                                response
                                    .headers()
                                    .get(header::CONTENT_TYPE)
                                    .and_then(|v| v.to_str().ok())
                                    .and_then(|s| s.split(';').next())
                                    .is_some_and(|s| s
                                        .trim()
                                        .eq_ignore_ascii_case("text/event-stream")),
                                "模型未返回 SSE"
                            );
                            let frames = ProxyModelFrames::new(response.into_body());
                            let requestId = Uuid::new_v4().simple().to_string();
                            let send = |mut delta| {
                                // ACT: 已向调用方输出任何增量后中断不再重试，避免流式展示重复内容。
                                emittedRef.store(true, Ordering::Release);
                                let (ModelDelta::Thinking { block_id, .. }
                                | ModelDelta::Text { block_id, .. }) = &mut delta;
                                block_id.insert_str(0, &requestId);
                                emit(delta)
                            };
                            match self.grant.protocol {
                                ModelProtocol::AnthropicMessages => {
                                    self.messagesReply(frames, &send).await
                                }
                                ModelProtocol::OpenAiResponses => {
                                    self.responsesReply(frames, &send).await
                                }
                                ModelProtocol::OpenAiCompletions => {
                                    completionsReply(frames, &send).await
                                }
                                _ => bail!("不支持的模型协议"),
                            }
                        };
                        // read/drop 关闭代理接收端，B4 流泵同时监听 tx.closed()，等待其释放真实网络连接。
                        tokio::select! {
                            biased;
                            _ = cancel.cancelled() => Err(anyhow!("已取消")),
                            r = tokio::time::timeout(streamTotalTimeout, read) => r.unwrap_or_else(|_| {
                                Err(TransportFailure::new(
                                    TransportFailureKind::StreamTimeout,
                                    "模型流超时（总时长超过 60 分钟）",
                                )
                                .into())
                            }),
                        }
                    }
                    Err(err) => Err(err),
                };
                if let Some(done) = finished {
                    done.0.cancelled().await;
                }
                match attemptResult {
                    Ok(reply) => return Ok(reply),
                    Err(err) => {
                        if !emitted.load(Ordering::Acquire)
                            && !cancel.is_cancelled()
                            && attempt < maxTransientRetries
                            && let Some(retryAfter) = retryAfterForError(&err)
                        {
                            let baseMs = retryBaseDelaysMs[attempt];
                            let jitterMs = (Uuid::new_v4().as_u128() % 500) as u64;
                            let mut delay = Duration::from_millis(baseMs + jitterMs);
                            if let Some(secs) = retryAfter {
                                delay = delay.max(Duration::from_secs(secs.min(maxRetryAfterSecs)));
                            }
                            delay = delay.min(Duration::from_secs(maxRetryAfterSecs));
                            attempt += 1;
                            tokio::select! {
                                biased;
                                _ = cancel.cancelled() => bail!("已取消"),
                                _ = tokio::time::sleep(delay) => {}
                            }
                            continue;
                        }
                        return Err(err);
                    }
                }
            }
        })
    }
}
