//! Trusted, single-operation OpenAI-compatible streaming transport. No tool dispatch.
#![allow(non_snake_case, non_upper_case_globals)]
mod frames;
mod redact;
use crate::{
    credentials::{CredentialHandle, Vault, VaultError, bearer},
    origin,
};
use coda_contracts::{KernelContent, KernelModel, RunOptionsThinkingLevel, ToolDescriptor};
#[cfg(any(feature = "offlineProviders", feature = "desktopAccount"))]
pub use frames::ProxyModelFrames;
pub use frames::{
    Choice, Delta, Finish, FunctionDelta, ModelChunk, PromptDetails, StreamingModelResponse,
    ToolDelta, Usage,
};
pub use redact::{
    SanitizedUpstreamError, SecretRedactingFilter, extractJsonTopLevelModel, maxUpstreamErrorBytes,
    redactAndParseUpstreamError, redactSensitiveText,
};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fmt, io,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
pub use tokio_util::sync::CancellationToken as Cancellation;
use url::Url;

pub const maxModelBodyBytes: usize = 32 * 1024 * 1024;
const maxActiveCancellations: usize = 256;
const maxRefsPerCancellation: usize = 16;
const maxIdLen: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelError {
    Invalid,
    Denied,
    Conflict,
    TooLarge,
    Busy,
    Cancelled,
    Protocol,
    Http(u16),
    Upstream {
        status: u16,
        code: Option<String>,
        message: Option<String>,
        noCharge: bool,
    },
    Vault(VaultError),
}
impl ModelError {
    pub fn status(&self) -> u16 {
        match self {
            Self::Invalid => 400,
            Self::Denied => 403,
            Self::Conflict => 409,
            Self::TooLarge => 413,
            Self::Busy => 429,
            Self::Cancelled => 499,
            Self::Protocol => 502,
            Self::Http(code) => *code,
            Self::Upstream { status, .. } => *status,
            Self::Vault(e) => e.status(),
        }
    }
    pub fn code(&self) -> &'static str {
        match self {
            Self::Invalid => "MODEL_INVALID",
            Self::Denied => "MODEL_DENIED",
            Self::Conflict => "MODEL_CONFLICT",
            Self::TooLarge => "MODEL_BODY_TOO_LARGE",
            Self::Busy => "MODEL_BUSY",
            Self::Cancelled => "CANCELLED",
            Self::Protocol => "MODEL_PROTOCOL",
            Self::Http(_) => "MODEL_HTTP",
            Self::Upstream { .. } => "MODEL_UPSTREAM",
            Self::Vault(e) => e.code(),
        }
    }
}
impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for ModelError {}
impl From<VaultError> for ModelError {
    fn from(e: VaultError) -> Self {
        Self::Vault(e)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelProtocol {
    #[serde(
        rename = "openAiCompletions",
        alias = "openaiCompletions",
        alias = "openai-completions",
        alias = "chatCompletions",
        alias = "chat/completions"
    )]
    OpenAiCompletions,
    #[serde(
        rename = "openAiResponses",
        alias = "openaiResponses",
        alias = "openai-responses",
        alias = "responses"
    )]
    OpenAiResponses,
    #[serde(
        rename = "anthropicMessages",
        alias = "anthropic-messages",
        alias = "messages"
    )]
    AnthropicMessages,
    #[serde(
        rename = "openAiFilesUpload",
        alias = "openaiFilesUpload",
        alias = "openai-files-upload",
        alias = "filesUpload"
    )]
    OpenAiFilesUpload,
    #[serde(
        rename = "openAiFilesDelete",
        alias = "openaiFilesDelete",
        alias = "openai-files-delete",
        alias = "filesDelete"
    )]
    OpenAiFilesDelete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelRouteFamily {
    #[serde(alias = "openai")]
    OpenAi,
    Anthropic,
}

fn isSafeAsciiId(value: &str) -> bool {
    (1..=maxIdLen).contains(&value.len())
        && value != "."
        && value != ".."
        && !value.contains("..")
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

impl ModelProtocol {
    /// Strict segment-by-segment whitelist resolution. Rejects empty segments, `.`, `..`,
    /// backslashes, any `%` encoding, control characters, and any path/method outside the whitelist.
    pub fn resolve(
        family: ModelRouteFamily,
        method: &str,
        tail: &str,
    ) -> Result<(ModelProtocol, Option<String>), ModelError> {
        if tail.is_empty()
            || tail.len() > 256
            || tail.starts_with('/')
            || tail.ends_with('/')
            || tail.bytes().any(|b| {
                b < 0x20
                    || b == 0x7f
                    || b == b'\\'
                    || b == b'%'
                    || b == b'?'
                    || b == b'#'
                    || b == b'@'
                    || b.is_ascii_whitespace()
            })
        {
            return Err(ModelError::Denied);
        }

        let segments: Vec<&str> = tail.split('/').collect();
        if segments.is_empty() || segments.len() > 4 {
            return Err(ModelError::Denied);
        }
        for &seg in &segments {
            if seg.is_empty() || seg == "." || seg == ".." {
                return Err(ModelError::Denied);
            }
        }

        match (family, method, segments.as_slice()) {
            (ModelRouteFamily::OpenAi, "POST", ["chat", "completions"]) => {
                Ok((ModelProtocol::OpenAiCompletions, None))
            }
            (ModelRouteFamily::OpenAi, "POST", ["responses"]) => {
                Ok((ModelProtocol::OpenAiResponses, None))
            }
            (ModelRouteFamily::OpenAi, "POST", ["files"]) => {
                Ok((ModelProtocol::OpenAiFilesUpload, None))
            }
            (ModelRouteFamily::OpenAi, "DELETE", ["files", fileId]) => {
                if !isSafeAsciiId(fileId) {
                    return Err(ModelError::Invalid);
                }
                Ok((ModelProtocol::OpenAiFilesDelete, Some((*fileId).to_owned())))
            }
            (ModelRouteFamily::Anthropic, "POST", ["messages"])
            | (ModelRouteFamily::Anthropic, "POST", ["v1", "messages"]) => {
                Ok((ModelProtocol::AnthropicMessages, None))
            }
            _ => Err(ModelError::Denied),
        }
    }

    pub fn family(self) -> ModelRouteFamily {
        match self {
            Self::AnthropicMessages => ModelRouteFamily::Anthropic,
            Self::OpenAiCompletions
            | Self::OpenAiResponses
            | Self::OpenAiFilesUpload
            | Self::OpenAiFilesDelete => ModelRouteFamily::OpenAi,
        }
    }

    pub fn requiresJsonModel(self) -> bool {
        matches!(
            self,
            Self::OpenAiCompletions | Self::OpenAiResponses | Self::AnthropicMessages
        )
    }

    pub fn upstreamPath(self, fileId: Option<&str>) -> Result<String, ModelError> {
        match self {
            Self::OpenAiCompletions => Ok("chat/completions".to_owned()),
            Self::OpenAiResponses => Ok("responses".to_owned()),
            Self::AnthropicMessages => Ok("messages".to_owned()),
            Self::OpenAiFilesUpload => Ok("files".to_owned()),
            Self::OpenAiFilesDelete => {
                let id = fileId.ok_or(ModelError::Invalid)?;
                if !isSafeAsciiId(id) {
                    return Err(ModelError::Invalid);
                }
                Ok(format!("files/{id}"))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelCallTarget<'a> {
    Online {
        tenant: &'a str,
        epoch: &'a str,
    },
    Custom {
        providerId: &'a str,
        deviceAccess: DeviceAccess,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct ModelCallPlan<'a> {
    pub target: ModelCallTarget<'a>,
    pub protocol: ModelProtocol,
    pub expectedModelId: Option<&'a str>,
    pub bodyLen: usize,
    pub bodyModelId: Option<&'a str>,
}

struct CancellationEntry {
    token: Cancellation,
    refCount: usize,
    cancelled: bool,
}

pub struct ModelCancellationRegistry {
    entries: Arc<Mutex<HashMap<String, CancellationEntry>>>,
}

impl Default for ModelCancellationRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelCancellationRegistry {
    pub fn new() -> Self {
        Self {
            entries: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn global() -> &'static Self {
        static instance: OnceLock<ModelCancellationRegistry> = OnceLock::new();
        instance.get_or_init(Self::new)
    }

    pub fn register(&self, requestId: &str) -> Result<CancellationGuard, ModelError> {
        if !isSafeAsciiId(requestId) {
            return Err(ModelError::Invalid);
        }
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let token = if let Some(entry) = guard.get_mut(requestId) {
            if entry.cancelled || entry.token.is_cancelled() {
                return Err(ModelError::Cancelled);
            }
            if entry.refCount >= maxRefsPerCancellation {
                return Err(ModelError::Busy);
            }
            entry.refCount += 1;
            entry.token.clone()
        } else {
            if guard.len() >= maxActiveCancellations {
                return Err(ModelError::Busy);
            }
            let token = Cancellation::new();
            guard.insert(
                requestId.to_owned(),
                CancellationEntry {
                    token: token.clone(),
                    refCount: 1,
                    cancelled: false,
                },
            );
            token
        };
        Ok(CancellationGuard {
            entries: Some(Arc::clone(&self.entries)),
            requestId: Some(requestId.to_owned()),
            token,
        })
    }

    pub fn cancel(&self, requestId: &str) -> bool {
        if !isSafeAsciiId(requestId) {
            return false;
        }
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get_mut(requestId) {
            entry.cancelled = true;
            entry.token.cancel();
            true
        } else {
            false
        }
    }
}

pub struct CancellationGuard {
    entries: Option<Arc<Mutex<HashMap<String, CancellationEntry>>>>,
    requestId: Option<String>,
    token: Cancellation,
}

impl CancellationGuard {
    pub fn anonymous() -> Self {
        Self {
            entries: None,
            requestId: None,
            token: Cancellation::new(),
        }
    }

    pub fn token(&self) -> Cancellation {
        self.token.clone()
    }
}

impl Drop for CancellationGuard {
    fn drop(&mut self) {
        if let (Some(entries), Some(id)) = (&self.entries, self.requestId.take()) {
            let mut guard = entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = guard.get_mut(&id) {
                entry.refCount = entry.refCount.saturating_sub(1);
                if entry.refCount == 0 {
                    guard.remove(&id);
                }
            }
        }
    }
}

/// Construct only from a verified login and this generation's gateway settings.
pub struct OnlineIdentity<'a> {
    pub profile: &'a str,
    pub issuer: &'a str,
    pub tenant: &'a str,
    pub subject: &'a str,
    pub session: &'a str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceAccess {
    LocalOwner,
    Remote,
}
#[derive(Clone)]
pub struct ModelRoute {
    vault: Vault,
    endpoint: Url,
    binding: String,
    customId: Option<String>,
    local: bool,
}
impl ModelRoute {
    pub fn online(id: OnlineIdentity<'_>, gatewayOrigin: &str) -> Result<Self, ModelError> {
        let issuer = Url::parse(id.issuer).map_err(|_| ModelError::Invalid)?;
        if !origin::publicOrigin(gatewayOrigin)
            || !origin::publicOrigin(&issuer.origin().ascii_serialization())
            || format!("{}/oidc", issuer.origin().ascii_serialization()) != id.issuer
            || !matches!(id.tenant, "coda" | "siteA" | "siteB")
        {
            return Err(ModelError::Denied);
        }
        let vault = Vault::model(&[
            "gateway",
            id.profile,
            id.issuer,
            id.tenant,
            id.subject,
            id.session,
            gatewayOrigin,
        ])?;
        Ok(Self {
            vault,
            endpoint: Url::parse(&format!("{gatewayOrigin}/v1/chat/completions"))
                .map_err(|_| ModelError::Invalid)?,
            binding: gatewayOrigin.into(),
            customId: None,
            local: false,
        })
    }
    /// Only for an explicitly selected provider in the authenticated owner's local settings.
    pub fn custom(
        access: DeviceAccess,
        profile: &str,
        principal: &str,
        providerId: &str,
        base: &str,
    ) -> Result<Self, ModelError> {
        if access != DeviceAccess::LocalOwner || base.len() > 2048 {
            return Err(ModelError::Denied);
        }
        let mut endpoint = Url::parse(base).map_err(|_| ModelError::Invalid)?;
        let local = origin::localAddresses(&endpoint).is_some();
        if (!local && !origin::publicOrigin(&endpoint.origin().ascii_serialization()))
            || !matches!(endpoint.scheme(), "https" | "http")
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
        {
            return Err(ModelError::Denied);
        }
        let path = endpoint.path().trim_end_matches('/');
        let path = if path.ends_with("/v1") || path.contains("/v1/") {
            path.to_owned()
        } else {
            format!("{path}/v1")
        };
        endpoint.set_path(&format!("{path}/chat/completions"));
        // Even an edit of the base path on the same origin requires rebinding the key.
        let vault = Vault::model(&["customProvider", profile, principal, providerId, base])?;
        Ok(Self {
            vault,
            binding: endpoint.origin().ascii_serialization(),
            endpoint,
            customId: Some(providerId.into()),
            local,
        })
    }
    /// Blocking. Only the trusted login/provider adapter receives plaintext input.
    pub fn bindCredential(&self, secret: &str) -> Result<CredentialHandle, ModelError> {
        bearer(secret.as_bytes())?;
        Ok(self.vault.bindRecord(&self.binding, secret)?)
    }
    pub fn removeCredential(&self, h: &CredentialHandle) -> Result<(), ModelError> {
        Ok(self.vault.remove(h)?)
    }
    pub fn context(
        &self,
        h: Option<&CredentialHandle>,
        grantedModels: &[&str],
    ) -> Result<TrustedModelContext, ModelError> {
        if self.customId.is_none() && h.is_none() {
            return Err(ModelError::Denied);
        }
        Ok(TrustedModelContext {
            route: self.clone(),
            handle: h.cloned(),
            models: grantedModels.iter().map(|s| s.to_string()).collect(),
        })
    }
}
pub struct TrustedModelContext {
    route: ModelRoute,
    handle: Option<CredentialHandle>,
    models: HashSet<String>,
}

pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}
pub enum Message {
    System(String),
    User(Vec<KernelContent>),
    Assistant {
        text: Option<String>,
        calls: Vec<ToolCall>,
    },
    Tool {
        callId: String,
        text: String,
    },
}
pub struct ModelRequest {
    pub messages: Vec<Message>,
    pub tools: Vec<ToolDescriptor>,
    pub maxOutputTokens: Option<u32>,
    pub thinkingLevel: Option<RunOptionsThinkingLevel>,
}

const requestLimit: usize = 16 * 1024 * 1024;
#[derive(Serialize)]
#[serde(tag = "type")]
enum Part<'a> {
    #[serde(rename = "text")]
    Text { text: &'a str },
    #[serde(rename = "image_url")]
    Image {
        #[serde(rename = "image_url")]
        imageUrl: ImageUrl,
    },
}
#[derive(Serialize)]
struct ImageUrl {
    url: String,
}
#[derive(Serialize)]
struct Function<'a, T> {
    r#type: &'static str,
    function: T,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a str>,
}
#[derive(Serialize)]
struct Call<'a> {
    name: &'a str,
    arguments: &'a str,
}
#[derive(Serialize)]
#[serde(tag = "role", rename_all = "lowercase")]
enum Chat<'a> {
    System {
        content: &'a str,
    },
    User {
        content: Vec<Part<'a>>,
    },
    Assistant {
        content: Option<&'a str>,
        #[serde(rename = "tool_calls", skip_serializing_if = "Vec::is_empty")]
        toolCalls: Vec<Function<'a, Call<'a>>>,
    },
    Tool {
        #[serde(rename = "tool_call_id")]
        toolCallId: &'a str,
        content: &'a str,
    },
}
#[derive(Serialize)]
struct Options {
    #[serde(rename = "include_usage")]
    includeUsage: bool,
}
#[derive(Serialize)]
struct Payload<'a> {
    model: &'a str,
    messages: Vec<Chat<'a>>,
    stream: bool,
    n: u8,
    #[serde(rename = "stream_options")]
    streamOptions: Options,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<Function<'a, &'a ToolDescriptor>>,
    #[serde(rename = "max_tokens", skip_serializing_if = "Option::is_none")]
    maxTokens: Option<u32>,
    #[serde(rename = "reasoning_effort", skip_serializing_if = "Option::is_none")]
    reasoningEffort: Option<RunOptionsThinkingLevel>,
}
struct Bounded(Vec<u8>);
impl io::Write for Bounded {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > requestLimit - self.0.len() {
            return Err(io::Error::other("size"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn payload(model: &str, request: &ModelRequest) -> Result<Vec<u8>, ModelError> {
    if request.messages.is_empty()
        || request.messages.len() > 4000
        || request.tools.len() > 256
        || request
            .maxOutputTokens
            .is_some_and(|n| !(1..=1_048_576).contains(&n))
    {
        return Err(ModelError::Invalid);
    }
    let mut messages = Vec::new();
    let mut imageBytes = 0;
    for message in &request.messages {
        messages.push(match message {
            Message::System(content) => Chat::System { content },
            Message::User(parts) => {
                if parts.is_empty() || parts.len() > 1024 {
                    return Err(ModelError::Invalid);
                }
                let mut content = Vec::new();
                for part in parts {
                    content.push(match part {
                        KernelContent::Text { text } => Part::Text { text },
                        KernelContent::Image { data, mime_type } => {
                            if !matches!(
                                mime_type.as_str(),
                                "image/png" | "image/webp" | "image/jpeg" | "image/gif"
                            ) {
                                return Err(ModelError::Invalid);
                            }
                            if data.len() > requestLimit - imageBytes {
                                return Err(VaultError::TooLarge.into());
                            }
                            imageBytes += data.len();
                            Part::Image {
                                imageUrl: ImageUrl {
                                    url: format!("data:{mime_type};base64,{}", data.as_str()),
                                },
                            }
                        }
                        // ACT: 这条通用 Chat 载荷没有调用方发送媒体引用，也无法读取工作区文件；
                        // 收到 codaKernel/1.1 媒体块时拒绝，不猜测上游格式。需要时改走内核传输的占位投影。
                        KernelContent::Audio { .. }
                        | KernelContent::Video { .. }
                        | KernelContent::Resource { .. } => return Err(ModelError::Invalid),
                    });
                }
                Chat::User { content }
            }
            Message::Assistant { text, calls } => {
                if calls.len() > 128 {
                    return Err(ModelError::Invalid);
                }
                Chat::Assistant {
                    content: text.as_deref(),
                    toolCalls: calls
                        .iter()
                        .map(|c| Function {
                            r#type: "function",
                            id: Some(&c.id),
                            function: Call {
                                name: &c.name,
                                arguments: &c.arguments,
                            },
                        })
                        .collect(),
                }
            }
            Message::Tool { callId, text } => Chat::Tool {
                toolCallId: callId,
                content: text,
            },
        });
    }
    let data = Payload {
        model,
        messages,
        n: 1,
        stream: true,
        streamOptions: Options { includeUsage: true },
        tools: request
            .tools
            .iter()
            .map(|function| Function {
                r#type: "function",
                id: None,
                function,
            })
            .collect(),
        maxTokens: request.maxOutputTokens,
        reasoningEffort: request.thinkingLevel,
    };
    let mut out = Bounded(Vec::new());
    serde_json::to_writer(&mut out, &data).map_err(|_| VaultError::TooLarge)?;
    Ok(out.0)
}

fn prepare(
    context: &TrustedModelContext,
    model: &KernelModel,
    request: &ModelRequest,
) -> Result<Vec<u8>, ModelError> {
    let route = &context.route;
    if model.custom_provider_id.as_ref().map(|s| s.as_str()) != route.customId.as_deref()
        || !context.models.contains(model.model_id.as_str())
        || model.model_id.trim() != model.model_id.as_str()
    {
        return Err(ModelError::Denied);
    }
    payload(&model.model_id, request)
}

pub struct ModelGateway;
impl ModelGateway {
    /// Local route, grant and payload validation. Never opens a connection or reads a credential.
    pub fn preflight(
        context: &TrustedModelContext,
        model: &KernelModel,
        request: &ModelRequest,
    ) -> Result<(), ModelError> {
        prepare(context, model, request).map(|_| ())
    }

    /// Unified local-only preflight for HTTP/SSE model calls (online gateway and offline custom
    /// providers). Zero network I/O and zero OS keychain reads.
    pub fn preflightCall(plan: &ModelCallPlan<'_>) -> Result<(), ModelError> {
        match plan.target {
            ModelCallTarget::Online { tenant, epoch } => {
                if !matches!(tenant, "coda" | "siteA" | "siteB") || epoch.trim().is_empty() {
                    return Err(ModelError::Denied);
                }
            }
            ModelCallTarget::Custom {
                providerId,
                deviceAccess,
            } => {
                if deviceAccess != DeviceAccess::LocalOwner {
                    return Err(ModelError::Denied);
                }
                let trimmed = providerId.trim();
                if trimmed.is_empty()
                    || trimmed != providerId
                    || trimmed.len() > maxIdLen
                    || !isSafeAsciiId(trimmed)
                {
                    return Err(ModelError::Invalid);
                }
            }
        }

        if plan.bodyLen > maxModelBodyBytes {
            return Err(ModelError::TooLarge);
        }

        if plan.protocol.requiresJsonModel() {
            let bodyModel = plan.bodyModelId.ok_or(ModelError::Invalid)?;
            if bodyModel.is_empty()
                || bodyModel.trim() != bodyModel
                || bodyModel.len() > 256
                || bodyModel.bytes().any(|b| b < 0x20 || b == 0x7f)
            {
                return Err(ModelError::Invalid);
            }
            if let Some(expected) = plan.expectedModelId
                && (expected.is_empty() || expected != bodyModel)
            {
                return Err(ModelError::Invalid);
            }
        }

        Ok(())
    }

    pub async fn send(
        context: &TrustedModelContext,
        model: &KernelModel,
        request: ModelRequest,
        cancel: Cancellation,
    ) -> Result<StreamingModelResponse, ModelError> {
        let route = &context.route;
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let bytes = prepare(context, model, &request)?;
        drop(request);
        let open = async {
            let dest = if route.local {
                origin::local(&route.endpoint)?
            } else {
                origin::connect(&route.endpoint).await?
            };
            let mut req = dest
                .client
                .post(route.endpoint.clone())
                .header(CONTENT_TYPE, "application/json")
                .header("accept", "text/event-stream")
                .header("accept-encoding", "identity")
                .body(bytes);
            let secret = if let Some(h) = &context.handle {
                let key = route.vault.loadAsync(h, &route.binding).await?;
                req = req.header(AUTHORIZATION, bearer(&key)?);
                Some(key)
            } else {
                None
            };
            let reply = req.send().await.map_err(|_| VaultError::Unavailable)?;
            if !reply
                .remote_addr()
                .is_some_and(|a| dest.addresses.contains(&a))
                || reply.status().is_redirection()
            {
                return Err(ModelError::Denied);
            }
            if !reply.status().is_success() {
                return Err(ModelError::Http(reply.status().as_u16()));
            }
            let mime = reply
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .split(';')
                .next()
                .unwrap_or("")
                .trim();
            if !mime.eq_ignore_ascii_case("text/event-stream") {
                return Err(ModelError::Protocol);
            }
            Ok((reply, dest, secret))
        };
        let (reply, dest, secret) = tokio::select! {biased; _=cancel.cancelled()=>return Err(ModelError::Cancelled),
        r=tokio::time::timeout(Duration::from_secs(120),open)=>r.map_err(|_|VaultError::Timeout)??};
        Ok(StreamingModelResponse::start(reply, dest, secret, cancel))
    }
}
