//! `POST /api/ai/generate`：文本模型流式生成（SSE），经 N1 `ModelAuthority` 逐次授权与代理转发。
//!
//! 规则：
//! - 校验 `projectId`、`requestId`、`modelId`、`context`（≤8 MiB）、`directory`、`references`（≤32）；
//!   `projectId` 与 `directory` 成对省略时为不在工程内的纯文本生成（仅主人页面、不带参考文件），
//!   按未绑定账号的新建桌面工程授权；
//! - 配对设备禁止借 `references` 读取 Coda 内部文件或头像目录；
//! - 工作区路径替换为 `{workspace}`，剥离存量 assistant 文本中的泄露思考链；
//! - 输出 SSE `text` / `reasoning` / `done` / `error`，客户端断开即取消上游流；
//! - 完成后将 Token 用量记入 `<data>/dailyUsage.json`。
//!
//! - `FILE` 参考经 `coda_docs` 解码受支持纯文本或抽取 PDF/Office/EPUB/RTF/CSV 文字，
//!   附输入大小、ZIP 炸弹前置校验、30 秒超时与输出长度上限。
use super::super::{
    Caller, Control, Fail, Out,
    files::pairedGuard,
    guard, invalidField, resolveWorkspace, strictObject, text,
};
use crate::{
    desktop::model::official,
    dispatch::RequestSource,
    media::{
        storage::{readWorkspaceReference, resolveSafePath},
        tasks::readProjectManifestAllowOffline,
        validation::isValidUuid,
    },
    model::{CatalogDefaults, ModelInputs, ModelSelection, ProjectBinding, ProviderCatalog},
    turn::TurnError,
};
use axum::{
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::Response,
};
use bytes::Bytes;
use coda_core::{
    model::{DeviceAccess, ModelError, ModelProtocol},
    storage::{LockKind, PathKey, WriteQueue},
};
use coda_kernel::embedded::{
    Block, BoxFuture, Content, Message, ModelDelta, ModelRequest, ModelSettings, ModelTransport,
    RequestPurpose, ToolCall, ToolDefinition, ToolResult,
};
use futures_util::stream;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const maxContextBytes: usize = 8 * 1024 * 1024;
const maxFileRefBytes: u64 = 100 * 1024 * 1024;
const streamQueueFrames: usize = 4096;
const maxStreamBufferedBytes: usize = 16 * 1024 * 1024;

static toolNamePattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-zA-Z0-9_-]{1,64}$").expect("static regex"));
static openThinkTagPrefix: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^<(?:t(?:h(?:i(?:n(?:k(?:i(?:n(?:g)?)?)?)?|o(?:u(?:g(?:h(?:t)?)?)?)?)?)?)?(?:\s[^>]*)?)?$")
        .expect("static regex")
});
static leadingOpenThinkTag: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(<(?:think|thinking|thought)(?:\s[^>]*)?>)").expect("static regex")
});
static anyThinkTag: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<(/?)(?:think|thinking|thought)\b[^>]*>").expect("static regex"));
static vetContextConfirmed: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^vet_context:\s*\r?\n\s*-").expect("static regex"));

fn nowMillis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

enum ResolvedRef {
    Text(String),
    Image { mimeType: String, base64: String },
    Video { path: String, mimeType: String },
}

fn readFileRefBytes(directory: &Path, relPath: &str) -> Result<Vec<u8>, Fail> {
    let full = resolveSafePath(directory, relPath, false).map_err(|e| {
        TurnError::new(
            StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST),
            e.message,
        )
    })?;
    let key = PathKey::resolve(&full).map_err(|_| super::super::unavailable())?;
    let _guard = WriteQueue::global()
        .acquireLocal(&[key], LockKind::Read, true, None, None)
        .map_err(|_| TurnError::new(StatusCode::CONFLICT, "参考文件正在使用"))?;
    let file =
        fs::File::open(&full).map_err(|_| TurnError::bad("参考文档须为不超过 100 MB 的文件"))?;
    let meta = file
        .metadata()
        .map_err(|_| TurnError::bad("参考文档须为不超过 100 MB 的文件"))?;
    if !meta.is_file() || meta.len() > maxFileRefBytes {
        return Err(TurnError::bad("参考文档须为不超过 100 MB 的文件").into());
    }
    let mut bytes = Vec::new();
    file.take(maxFileRefBytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| TurnError::bad("读取参考文档失败"))?;
    if bytes.len() as u64 > maxFileRefBytes {
        return Err(TurnError::bad("参考文档须为不超过 100 MB 的文件").into());
    }
    Ok(bytes)
}

async fn readReferences(directory: &Path, refs: &[Value]) -> Result<Vec<ResolvedRef>, Fail> {
    let mut out = Vec::with_capacity(refs.len());
    let mut totalExtractedTextBytes = 0usize;
    for item in refs {
        let obj = item
            .as_object()
            .ok_or_else(|| invalidField("references"))?;
        match obj.get("dataType").and_then(Value::as_str) {
            Some("STRING") => {
                let s = obj
                    .get("value")
                    .and_then(Value::as_str)
                    .filter(|s| s.encode_utf16().count() <= 1_000_000)
                    .ok_or_else(|| invalidField("references"))?;
                out.push(ResolvedRef::Text(s.to_owned()));
            }
            Some("FILE") => {
                let val = obj
                    .get("value")
                    .and_then(Value::as_object)
                    .ok_or_else(|| invalidField("references"))?;
                let relPath = val
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|s| (1..=4096).contains(&s.encode_utf16().count()))
                    .ok_or_else(|| invalidField("references"))?;
                let mime = val
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .filter(|s| (1..=128).contains(&s.encode_utf16().count()))
                    .ok_or_else(|| invalidField("references"))?;
                let kind = coda_docs::format::classifyFile(relPath, mime)
                    .ok_or_else(|| TurnError::bad("不支持此参考文件格式"))?;
                let dirOwned = directory.to_path_buf();
                let relOwned = relPath.to_owned();
                let bytes =
                    tokio::task::spawn_blocking(move || readFileRefBytes(&dirOwned, &relOwned))
                        .await
                        .map_err(|_| super::super::unavailable())??;
                let decoded = match kind {
                    coda_docs::format::FileKind::PlainText => {
                        coda_docs::format::decodeTextBytes(&bytes).map_err(|e| {
                            TurnError::new(
                                StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST),
                                e.message,
                            )
                        })?
                    }
                    coda_docs::format::FileKind::Document(format) => {
                        let extracted =
                            coda_docs::extract::extractDocumentText(relPath, bytes, format, None)
                                .await
                                .map_err(|e| {
                                    TurnError::new(
                                        StatusCode::from_u16(e.status)
                                            .unwrap_or(StatusCode::BAD_REQUEST),
                                        e.message,
                                    )
                                })?;
                        totalExtractedTextBytes =
                            totalExtractedTextBytes.saturating_add(extracted.len());
                        if totalExtractedTextBytes > coda_docs::extract::maxTotalExtractedTextBytes
                        {
                            return Err(TurnError::bad(&format!(
                                "读取文档 {relPath} 失败：参考文档累计提取文本超过安全长度上限"
                            ))
                            .into());
                        }
                        extracted
                    }
                };
                out.push(ResolvedRef::Text(format!("参考文档：{relPath}\n{decoded}")));
            }
            Some("IMAGE") => {
                let val = obj
                    .get("value")
                    .and_then(Value::as_object)
                    .ok_or_else(|| invalidField("references"))?;
                let relPath = val
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|s| (1..=4096).contains(&s.encode_utf16().count()))
                    .ok_or_else(|| invalidField("references"))?;
                let mime = val
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .filter(|s| s.starts_with("image/"))
                    .ok_or_else(|| invalidField("references"))?;
                let dirOwned = directory.to_path_buf();
                let relOwned = relPath.to_owned();
                let mimeOwned = mime.to_owned();
                let (base64, detectedMime) = tokio::task::spawn_blocking(move || {
                    readWorkspaceReference(&dirOwned, &relOwned, &mimeOwned, "image").map_err(|e| {
                        TurnError::new(
                            StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST),
                            e.message,
                        )
                    })
                })
                .await
                .map_err(|_| super::super::unavailable())??;
                out.push(ResolvedRef::Image {
                    mimeType: detectedMime,
                    base64,
                });
            }
            Some("VIDEO") => {
                let val = obj
                    .get("value")
                    .and_then(Value::as_object)
                    .ok_or_else(|| invalidField("references"))?;
                let relPath = val
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|s| (1..=4096).contains(&s.encode_utf16().count()))
                    .ok_or_else(|| invalidField("references"))?;
                let mime = val
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .filter(|s| s.starts_with("video/"))
                    .ok_or_else(|| invalidField("references"))?;
                let dirOwned = directory.to_path_buf();
                let relOwned = relPath.to_owned();
                let mimeOwned = mime.to_owned();
                let (_, detectedMime) = tokio::task::spawn_blocking(move || {
                    readWorkspaceReference(&dirOwned, &relOwned, &mimeOwned, "video").map_err(|e| {
                        TurnError::new(
                            StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST),
                            e.message,
                        )
                    })
                })
                .await
                .map_err(|_| super::super::unavailable())??;
                out.push(ResolvedRef::Video {
                    path: relPath.to_owned(),
                    mimeType: detectedMime,
                });
            }
            _ => return Err(invalidField("references")),
        }
    }
    Ok(out)
}

fn splitThinkingChain(raw: &str) -> (Option<String>, String) {
    let trimmed = raw.trim_start();
    if let Some(open) = leadingOpenThinkTag.find(trimmed) {
        let mut rest = &trimmed[open.end()..];
        let mut depth = 1usize;
        let mut thought = String::new();
        while !rest.is_empty() && depth > 0 {
            if let Some(m) = anyThinkTag.captures(rest) {
                let whole = m.get(0).unwrap();
                thought.push_str(&rest[..whole.start()]);
                let isClose = m.get(1).is_some_and(|g| g.as_str() == "/");
                depth = if isClose { depth.saturating_sub(1) } else { depth + 1 };
                rest = &rest[whole.end()..];
            } else {
                thought.push_str(rest);
                rest = "";
            }
        }
        let body = rest.trim_start_matches(['\r', '\n']).to_owned();
        if !thought.trim().is_empty() {
            return (Some(thought), body);
        }
    }
    if vetContextConfirmed.is_match(trimmed)
        && let Some((head, tail)) = trimmed.split_once("\n\n")
    {
        return (Some(head.to_owned()), tail.trim_start().to_owned());
    }
    (None, raw.to_owned())
}

fn mayBecomeLeakedThinkingPrefix(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return true;
    }
    let first = trimmed.as_bytes()[0];
    if first == b'<' {
        return trimmed.len() < 64 && openThinkTagPrefix.is_match(trimmed);
    }
    if first == b'v' || first == b'V' {
        if trimmed.len() >= 24 {
            return false;
        }
        let lower = trimmed.to_ascii_lowercase();
        return "vet_context:".starts_with(&lower) || lower.trim_end() == "vet_context:";
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilterMode {
    Probing,
    XmlTag,
    VetContext,
    Passthrough,
}

struct StreamThoughtFilter {
    mode: FilterMode,
    sawNativeThinking: bool,
    buffer: String,
    xmlDepth: usize,
}

impl StreamThoughtFilter {
    fn new() -> Self {
        Self {
            mode: FilterMode::Probing,
            sawNativeThinking: false,
            buffer: String::new(),
            xmlDepth: 0,
        }
    }

    fn flushXml(&mut self, finalFlush: bool, out: &mut Vec<Value>) {
        while !self.buffer.is_empty() {
            if self.xmlDepth == 0 {
                if let Some(m) = leadingOpenThinkTag.find(&self.buffer) {
                    self.buffer.drain(..m.end());
                    self.xmlDepth = 1;
                    continue;
                }
                let trimmed = self.buffer.trim_start();
                if !finalFlush && mayBecomeLeakedThinkingPrefix(trimmed) && trimmed.starts_with('<') {
                    return;
                }
                let clean = self
                    .buffer
                    .strip_prefix("\r\n")
                    .or_else(|| self.buffer.strip_prefix('\n'))
                    .unwrap_or(&self.buffer)
                    .to_owned();
                self.buffer.clear();
                self.mode = FilterMode::Passthrough;
                if !clean.is_empty() {
                    out.push(json!({ "type": "text", "delta": clean }));
                }
                return;
            }
            if let Some(cap) = anyThinkTag.captures(&self.buffer) {
                let whole = cap.get(0).unwrap();
                let before = self.buffer[..whole.start()].to_owned();
                if !before.is_empty() {
                    out.push(json!({ "type": "reasoning", "delta": before }));
                }
                let isClose = cap.get(1).is_some_and(|g| g.as_str() == "/");
                self.xmlDepth = if isClose {
                    self.xmlDepth.saturating_sub(1)
                } else {
                    self.xmlDepth + 1
                };
                self.buffer.drain(..whole.end());
                continue;
            }
            if finalFlush {
                let rest = std::mem::take(&mut self.buffer);
                if !rest.is_empty() {
                    out.push(json!({ "type": "reasoning", "delta": rest }));
                }
                return;
            }
            if let Some(lastLt) = self.buffer.rfind('<')
                && self.buffer.len() - lastLt < 16
            {
                let safe = self.buffer[..lastLt].to_owned();
                if !safe.is_empty() {
                    out.push(json!({ "type": "reasoning", "delta": safe }));
                }
                self.buffer.drain(..lastLt);
            } else {
                let rest = std::mem::take(&mut self.buffer);
                out.push(json!({ "type": "reasoning", "delta": rest }));
            }
            return;
        }
    }

    fn onThinking(&mut self, delta: &str) -> Vec<Value> {
        let mut out = Vec::new();
        if delta.is_empty() {
            return out;
        }
        if self.mode == FilterMode::Probing && !self.buffer.is_empty() {
            let pending = std::mem::take(&mut self.buffer);
            out.push(json!({ "type": "text", "delta": pending }));
        }
        self.sawNativeThinking = true;
        self.mode = FilterMode::Passthrough;
        out.push(json!({ "type": "reasoning", "delta": delta }));
        out
    }

    fn onText(&mut self, delta: &str) -> Vec<Value> {
        let mut out = Vec::new();
        if delta.is_empty() {
            return out;
        }
        if self.sawNativeThinking || self.mode == FilterMode::Passthrough {
            out.push(json!({ "type": "text", "delta": delta }));
            return out;
        }
        self.buffer.push_str(delta);
        match self.mode {
            FilterMode::VetContext => return out,
            FilterMode::XmlTag => {
                self.flushXml(false, &mut out);
                return out;
            }
            FilterMode::Passthrough => return out,
            FilterMode::Probing => {}
        }
        let trimmed = self.buffer.trim_start();
        if trimmed.is_empty() {
            if self.buffer.len() > 64 {
                let flushed = std::mem::take(&mut self.buffer);
                out.push(json!({ "type": "text", "delta": flushed }));
                self.mode = FilterMode::Passthrough;
            }
            return out;
        }
        if let Some(m) = leadingOpenThinkTag.find(trimmed) {
            let openOffset = self.buffer.len() - trimmed.len() + m.end();
            self.buffer.drain(..openOffset);
            self.mode = FilterMode::XmlTag;
            self.xmlDepth = 1;
            self.flushXml(false, &mut out);
            return out;
        }
        if vetContextConfirmed.is_match(trimmed) {
            self.mode = FilterMode::VetContext;
            return out;
        }
        if mayBecomeLeakedThinkingPrefix(trimmed) {
            return out;
        }
        let flushed = std::mem::take(&mut self.buffer);
        out.push(json!({ "type": "text", "delta": flushed }));
        self.mode = FilterMode::Passthrough;
        out
    }

    fn finish(&mut self) -> Vec<Value> {
        let mut out = Vec::new();
        match self.mode {
            FilterMode::Probing | FilterMode::VetContext if !self.buffer.is_empty() => {
                let raw = std::mem::take(&mut self.buffer);
                let (thinking, text) = splitThinkingChain(&raw);
                if let Some(t) = thinking {
                    out.push(json!({ "type": "reasoning", "delta": t }));
                }
                if !text.is_empty() {
                    out.push(json!({ "type": "text", "delta": text }));
                }
            }
            FilterMode::XmlTag => self.flushXml(true, &mut out),
            _ => {}
        }
        self.buffer.clear();
        self.mode = FilterMode::Passthrough;
        out
    }
}

struct GenerateInputs {
    /// 工程目录与请求声明的 `projectId`；`None` 为不在工程内的纯文本生成（如协作空间调研洞察报告）。
    project: Option<(PathBuf, String)>,
    /// 无工程时的占位工程标识：取本次 `requestId`，只用于满足绑定非空，不参与授权。
    detachedId: String,
    modelId: String,
    localOwner: bool,
}

impl ModelInputs for GenerateInputs {
    fn current(&self) -> BoxFuture<'_, anyhow::Result<ModelSelection>> {
        Box::pin(async {
            let modelId = self.modelId.clone();
            let provider = modelId
                .strip_prefix("custom:")
                .map(|rest| -> anyhow::Result<String> {
                    let (id, model) = rest
                        .split_once(':')
                        .ok_or_else(|| anyhow::anyhow!("自定义模型标识无效"))?;
                    anyhow::ensure!(!id.is_empty() && !model.is_empty(), "自定义模型标识无效");
                    Ok(id.to_owned())
                })
                .transpose()?;
            // 不在工程内时按新建桌面工程处理：不绑定租户与账号，跟随当前登录账号。
            let project = match &self.project {
                None => ProjectBinding {
                    projectId: self.detachedId.clone(),
                    cloud: false,
                    siteId: None,
                    userId: None,
                },
                Some((directory, projectId)) => {
                    let proj = readProjectManifestAllowOffline(directory).map_err(|e| {
                        TurnError::new(
                            StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST),
                            e.message,
                        )
                    })?;
                    if proj.projectId != *projectId {
                        return Err(ModelError::Conflict.into());
                    }
                    ProjectBinding {
                        projectId: proj.projectId,
                        cloud: proj.origin == "cloud",
                        siteId: proj.boundSiteId,
                        userId: proj.userId,
                    }
                }
            };
            Ok(ModelSelection {
                modelId,
                customProviderId: provider,
                project,
                device: if self.localOwner {
                    DeviceAccess::LocalOwner
                } else {
                    DeviceAccess::Remote
                },
            })
        })
    }
    fn official(&self, upstream: &str) -> CatalogDefaults {
        official(upstream)
    }
    fn providerCatalog(&self, _: &str, _: &str, _: u64, _: &str) -> ProviderCatalog {
        ProviderCatalog::default()
    }
}

fn parseContextAndTools(
    contextVal: &Value,
    refs: Vec<ResolvedRef>,
) -> Result<(String, Vec<Message>, Vec<ToolDefinition>, bool), Fail> {
    let serializedLen = serde_json::to_vec(contextVal)
        .map_err(|_| invalidField("context"))?
        .len();
    if serializedLen > maxContextBytes {
        return Err(TurnError::bad("模型上下文不能超过 8 MB").into());
    }
    let ctx = contextVal
        .as_object()
        .ok_or_else(|| invalidField("context"))?;
    let systemPrompt = match ctx.get("systemPrompt") {
        None => String::new(),
        Some(Value::String(s)) if s.encode_utf16().count() <= 100_000 => s.clone(),
        Some(_) => return Err(invalidField("context")),
    };
    let rawMessages = ctx
        .get("messages")
        .and_then(Value::as_array)
        .filter(|a| (1..=2000).contains(&a.len()))
        .ok_or_else(|| invalidField("context"))?;

    let mut tools = Vec::new();
    if let Some(rawTools) = ctx.get("tools") {
        let arr = rawTools
            .as_array()
            .filter(|a| a.len() <= 128)
            .ok_or_else(|| invalidField("context"))?;
        let mut names = HashSet::new();
        for item in arr {
            let obj = item
                .as_object()
                .ok_or_else(|| invalidField("context"))?;
            let name = obj
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| toolNamePattern.is_match(s))
                .ok_or_else(|| invalidField("context"))?;
            if !names.insert(name.to_owned()) {
                return Err(TurnError::bad("工具名称不能重复").into());
            }
            let description = obj
                .get("description")
                .and_then(Value::as_str)
                .filter(|s| (1..=10_000).contains(&s.encode_utf16().count()))
                .ok_or_else(|| invalidField("context"))?;
            let params = obj
                .get("parameters")
                .and_then(Value::as_object)
                .filter(|p| {
                    p.get("type").and_then(Value::as_str) == Some("object")
                        && serde_json::to_string(p).is_ok_and(|s| s.len() <= 100_000)
                })
                .ok_or_else(|| TurnError::bad("工具参数必须是 JSON 对象结构，且不超过 100 KB"))?;
            tools.push(ToolDefinition {
                name: name.to_owned(),
                description: description.to_owned(),
                parameters: params.clone(),
            });
        }
    }

    let mut messages = Vec::with_capacity(rawMessages.len());
    let mut hasToolHistory = false;
    for msg in rawMessages {
        let obj = msg
            .as_object()
            .ok_or_else(|| invalidField("context"))?;
        match obj.get("role").and_then(Value::as_str) {
            Some("user") => {
                let mut parts = parseContentParts(obj.get("content"))?;
                messages.push(Message::User {
                    content: std::mem::take(&mut parts),
                });
            }
            Some("assistant") => {
                let arr = obj
                    .get("content")
                    .and_then(Value::as_array)
                    .filter(|a| a.len() <= 1000)
                    .ok_or_else(|| invalidField("context"))?;
                let mut blocks = Vec::new();
                for part in arr {
                    let p = part
                        .as_object()
                        .ok_or_else(|| invalidField("context"))?;
                    match p.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            let rawText = p
                                .get("text")
                                .and_then(Value::as_str)
                                .ok_or_else(|| invalidField("context"))?;
                            let (_, cleaned) = splitThinkingChain(rawText);
                            if !cleaned.is_empty() {
                                blocks.push(Block::Text { text: cleaned });
                            }
                        }
                        Some("thinking") => {
                            let t = p
                                .get("thinking")
                                .and_then(Value::as_str)
                                .ok_or_else(|| invalidField("context"))?;
                            blocks.push(Block::Thinking { text: t.to_owned() });
                        }
                        Some("toolCall") => {
                            hasToolHistory = true;
                            let id = p
                                .get("id")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .ok_or_else(|| invalidField("context"))?;
                            let name = p
                                .get("name")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .ok_or_else(|| invalidField("context"))?;
                            let args = p
                                .get("arguments")
                                .and_then(Value::as_object)
                                .cloned()
                                .ok_or_else(|| invalidField("context"))?;
                            blocks.push(Block::ToolCall {
                                call: ToolCall {
                                    id: id.to_owned(),
                                    name: name.to_owned(),
                                    args,
                                },
                            });
                        }
                        _ => return Err(invalidField("context")),
                    }
                }
                if blocks.is_empty() {
                    blocks.push(Block::Text { text: "…".into() });
                }
                messages.push(Message::Assistant { blocks });
            }
            Some("toolResult") => {
                hasToolHistory = true;
                let callId = obj
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| invalidField("context"))?;
                let toolName = obj
                    .get("toolName")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| invalidField("context"))?;
                let isError = obj
                    .get("isError")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| invalidField("context"))?;
                let content = parseContentParts(obj.get("content"))?;
                messages.push(Message::Tool {
                    call_id: callId.to_owned(),
                    name: toolName.to_owned(),
                    result: ToolResult {
                        content,
                        details: Value::Null,
                        is_error: isError,
                    },
                });
            }
            _ => return Err(invalidField("context")),
        }
    }

    // 把参考内容追加到最后一条 user 消息（对齐 `referenceContent`）。
    if !refs.is_empty()
        && let Some(Message::User { content }) = messages
            .iter_mut()
            .rev()
            .find(|m| matches!(m, Message::User { .. }))
    {
        for (idx, item) in refs.into_iter().enumerate() {
            let num = idx + 1;
            match item {
                ResolvedRef::Text(s) => {
                    content.push(Content::Text {
                        text: format!("{{{{ref {num}}}}}\n{s}"),
                    });
                }
                ResolvedRef::Image { mimeType, base64 } => {
                    content.push(Content::Text {
                        text: format!("{{{{ref {num}}}}}"),
                    });
                    content.push(Content::Image {
                        mime_type: mimeType,
                        data: base64,
                    });
                }
                ResolvedRef::Video { path, mimeType } => {
                    content.push(Content::Text {
                        text: format!("{{{{ref {num}}}}}"),
                    });
                    content.push(Content::Video {
                        path,
                        mime_type: mimeType,
                        bytes: None,
                        duration_ms: None,
                        sha256: None,
                        name: None,
                    });
                }
            }
        }
    }

    Ok((systemPrompt, messages, tools, hasToolHistory))
}

fn parseContentParts(raw: Option<&Value>) -> Result<Vec<Content>, Fail> {
    match raw {
        Some(Value::String(s)) => Ok(vec![Content::Text { text: s.clone() }]),
        Some(Value::Array(arr)) if arr.len() <= 1000 => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let obj = item
                    .as_object()
                    .ok_or_else(|| invalidField("context"))?;
                match obj.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let s = obj
                            .get("text")
                            .and_then(Value::as_str)
                            .ok_or_else(|| invalidField("context"))?;
                        out.push(Content::Text { text: s.to_owned() });
                    }
                    Some("image") => {
                        let data = obj
                            .get("data")
                            .and_then(Value::as_str)
                            .ok_or_else(|| invalidField("context"))?;
                        let mime = obj
                            .get("mimeType")
                            .and_then(Value::as_str)
                            .filter(|s| s.starts_with("image/"))
                            .ok_or_else(|| invalidField("context"))?;
                        out.push(Content::Image {
                            mime_type: mime.to_owned(),
                            data: data.to_owned(),
                        });
                    }
                    _ => return Err(invalidField("context")),
                }
            }
            Ok(out)
        }
        _ => Err(invalidField("context")),
    }
}

fn mapOpenError(err: anyhow::Error) -> Fail {
    if let Some(te) = err.downcast_ref::<TurnError>() {
        return te.clone().into();
    }
    if let Some(ke) = err.downcast_ref::<coda_kernel::KernelError>() {
        match ke.0 {
            "MODEL_OFFLINE" => return TurnError::new(StatusCode::NOT_FOUND, "模型已下线，请重选").into(),
            "ENDPOINT_NOT_SUPPORTED" => {
                return TurnError::bad("该模型不支持当前协议").into();
            }
            _ => {}
        }
    }
    if let Some(me) = err.downcast_ref::<ModelError>() {
        let status = StatusCode::from_u16(me.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
        let msg = match me {
            ModelError::Denied => "所选文本模型未开放或无权使用，请重新选择",
            ModelError::Conflict => "工程绑定或模型选择冲突，请重新选择",
            ModelError::Invalid => "所选模型标识无效",
            _ => "服务暂时不可用，请稍后再试",
        };
        return TurnError::new(status, msg).into();
    }
    if let Some(ae) = err.downcast_ref::<coda_core::desktopAccount::DesktopAccountError>() {
        let status = StatusCode::from_u16(ae.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
        let msg = coda_core::desktopAccount::mapGatewayErrorMessage(
            ae.status(),
            Some(ae.code()),
            None,
            None,
        )
        .unwrap_or_else(|| {
            if status == StatusCode::UNAUTHORIZED {
                "尚未登录账号，请登录后使用账号模型，或改选自定义供应商模型".to_owned()
            } else if status.is_server_error() {
                "服务暂时不可用，请稍后再试".to_owned()
            } else {
                ae.message().to_owned()
            }
        });
        return TurnError::new(status, msg).into();
    }
    if let Some(detail) = coda_kernel::transport::proxyFailureDetail(&err) {
        let msg = coda_core::desktopAccount::mapGatewayErrorMessage(
            detail.status.as_u16(),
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
                    .unwrap_or_else(|| "所选文本模型暂不可用".to_owned())
            }
        });
        return TurnError::new(detail.status, msg).into();
    }
    let (status, _) = coda_kernel::transport::preflightFailure(&err);
    let msg = if status.is_server_error() {
        "服务暂时不可用，请稍后再试"
    } else {
        "所选文本模型暂不可用"
    };
    TurnError::new(status, msg).into()
}

fn protocolApiName(protocol: ModelProtocol) -> &'static str {
    match protocol {
        ModelProtocol::OpenAiCompletions => "openai-completions",
        ModelProtocol::OpenAiResponses => "openai-responses",
        ModelProtocol::AnthropicMessages => "anthropic-messages",
        _ => "google-generative-ai",
    }
}

fn sseLine(event: &Value) -> Bytes {
    Bytes::from(format!("data: {}\n\n", event))
}

pub(super) async fn handle(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    guard::localClient(caller)?;
    strictObject(
        input,
        &[
            "projectId",
            "requestId",
            "modelId",
            "context",
            "directory",
            "references",
        ],
    )?;
    // `projectId` 与 `directory` 成对出现；两者都省略时为不在工程内的纯文本生成
    // （协作空间等没有本地工程的页面），只给主人页面，且不能带参考文件。
    let project = if input.contains_key("projectId") || input.contains_key("directory") {
        let projectId = input
            .get("projectId")
            .and_then(Value::as_str)
            .filter(|s| isValidUuid(s))
            .ok_or_else(|| invalidField("projectId"))?
            .to_owned();
        Some((text(input, "directory", 1, 4096)?, projectId))
    } else {
        None
    };
    let requestId = input
        .get("requestId")
        .and_then(Value::as_str)
        .filter(|s| isValidUuid(s))
        .ok_or_else(|| invalidField("requestId"))?
        .to_owned();
    let modelId = text(input, "modelId", 1, 256)?.to_owned();
    let contextVal = input
        .get("context")
        .ok_or_else(|| invalidField("context"))?;
    let refsRaw = match input.get("references") {
        None => Vec::new(),
        Some(Value::Array(arr)) if arr.len() <= 32 => arr.clone(),
        Some(_) => return Err(invalidField("references")),
    };

    if matches!(caller.source, RequestSource::Paired(_)) {
        let bots = control.bots.clone();
        let data = control.data.clone();
        let callerClone = caller.clone();
        let inputClone = input.clone();
        tokio::task::spawn_blocking(move || {
            pairedGuard::checkAiOrMedia(&bots, &data, &callerClone, &inputClone, false)
        })
        .await
        .map_err(|_| super::super::unavailable())??;
    }

    let (project, resolvedRefs) = match project {
        Some((directoryRaw, projectId)) => {
            let directory = resolveWorkspace(&control.data, &control.bots, caller, directoryRaw)?;
            let resolvedRefs = readReferences(&directory, &refsRaw).await?;
            (Some((directory, projectId)), resolvedRefs)
        }
        None => {
            if !caller.localOwner {
                return Err(TurnError::forbidden("请在工程内使用模型生成").into());
            }
            if !refsRaw.is_empty() {
                return Err(TurnError::bad("参考文件须在工程内使用").into());
            }
            (None, Vec::new())
        }
    };
    let workspace = project
        .as_ref()
        .map(|(directory, _)| directory.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (systemPrompt, messages, tools, hasToolHistory) =
        parseContextAndTools(contextVal, resolvedRefs)?;

    let authority = control
        .model
        .as_ref()
        .ok_or_else(|| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?;
    let isLocalOwner = matches!(caller.source, RequestSource::Local) && caller.localOwner;
    if modelId.starts_with("custom:") && !isLocalOwner {
        return Err(TurnError::forbidden("接力连接仅可使用当前登录账号有权限的模型").into());
    }

    let inputs = Arc::new(GenerateInputs {
        project,
        detachedId: requestId.clone(),
        modelId: modelId.clone(),
        localOwner: isLocalOwner,
    });
    let cancel = CancellationToken::new();
    let bound = authority
        .open(inputs, &workspace, &cancel)
        .await
        .map_err(mapOpenError)?;
    let desc = bound.description().clone();
    if (!tools.is_empty() || hasToolHistory) && !desc.toolCalls {
        return Err(TurnError::bad("所选文本模型未声明工具调用能力").into());
    }

    let modelRequest = ModelRequest {
        purpose: RequestPurpose::Generation,
        session_id: requestId.clone(),
        run_id: Some(requestId),
        settings: ModelSettings {
            thinking_level: None,
            context_window: Some(desc.contextWindow),
            max_output_tokens: Some(desc.maxOutputTokens),
        },
        model: bound.selectedModel(),
        system_prompt: systemPrompt,
        messages,
        tools,
    };
    bound
        .preflight(&modelRequest)
        .map_err(|err| TurnError::bad(&format!("模型请求预检失败：{err}")))?;

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(streamQueueFrames);
    let bufferedBytes = Arc::new(AtomicUsize::new(0));

    let streamCancel = cancel.clone();
    let apiName = protocolApiName(desc.protocol);
    let providerName = bound
        .selectedModel()
        .provider
        .unwrap_or_else(|| "codaGateway".to_owned());
    let taskBuffered = Arc::clone(&bufferedBytes);

    tokio::spawn(async move {
        let filter = Arc::new(parking_lot::Mutex::new(StreamThoughtFilter::new()));
        let emitTx = tx.clone();
        let emitFilter = Arc::clone(&filter);
        let emitBuffered = Arc::clone(&taskBuffered);
        let emitCancel = streamCancel.clone();
        let emit = move |delta: ModelDelta| -> anyhow::Result<()> {
            let events = {
                let mut f = emitFilter.lock();
                match delta {
                    ModelDelta::Thinking { delta, .. } => f.onThinking(&delta),
                    ModelDelta::Text { delta, .. } => f.onText(&delta),
                }
            };
            for ev in events {
                let frame = sseLine(&ev);
                let len = frame.len();
                let prev = emitBuffered.fetch_add(len, Ordering::AcqRel);
                if prev.saturating_add(len) > maxStreamBufferedBytes {
                    emitBuffered.fetch_sub(len, Ordering::AcqRel);
                    emitCancel.cancel();
                    return Err(anyhow::anyhow!("STREAM_SLOW_CONSUMER"));
                }
                match emitTx.try_send(Ok(frame)) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        emitBuffered.fetch_sub(len, Ordering::AcqRel);
                        emitCancel.cancel();
                        return Err(anyhow::anyhow!("STREAM_SLOW_CONSUMER"));
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        emitBuffered.fetch_sub(len, Ordering::AcqRel);
                        emitCancel.cancel();
                        return Err(anyhow::anyhow!("STREAM_CLOSED"));
                    }
                }
            }
            Ok(())
        };

        let result = bound
            .complete(&modelRequest, &emit, streamCancel.clone())
            .await;

        let sendFrame = |frame: Bytes| {
            let tx = tx.clone();
            let buffered = Arc::clone(&taskBuffered);
            async move {
                let len = frame.len();
                buffered.fetch_add(len, Ordering::AcqRel);
                if tx.send(Ok(frame)).await.is_err() {
                    buffered.fetch_sub(len, Ordering::AcqRel);
                    return false;
                }
                true
            }
        };

        match result {
            Ok(reply) => {
                let tailEvents = filter.lock().finish();
                for ev in tailEvents {
                    if !sendFrame(sseLine(&ev)).await {
                        return;
                    }
                }
                let u = reply.usage.unwrap_or_default();
                let mut contentParts = Vec::new();
                let mut hasToolCalls = false;
                let hasNativeThinking = reply
                    .blocks
                    .iter()
                    .any(|b| matches!(b, Block::Thinking { .. }));
                for block in reply.blocks {
                    match block {
                        Block::Text { text } => {
                            if !hasNativeThinking {
                                let (thought, clean) = splitThinkingChain(&text);
                                if let Some(t) = thought {
                                    contentParts.push(json!({ "type": "thinking", "thinking": t }));
                                }
                                if !clean.is_empty() {
                                    contentParts.push(json!({ "type": "text", "text": clean }));
                                }
                            } else {
                                contentParts.push(json!({ "type": "text", "text": text }));
                            }
                        }
                        Block::Thinking { text } => {
                            contentParts.push(json!({ "type": "thinking", "thinking": text }));
                        }
                        Block::ToolCall { call } => {
                            hasToolCalls = true;
                            contentParts.push(json!({
                                "type": "toolCall",
                                "id": call.id,
                                "name": call.name,
                                "arguments": call.args,
                            }));
                        }
                        _ => {}
                    }
                }
                let stopReason = if hasToolCalls { "toolUse" } else { "stop" };
                let totalTokens = u.input + u.output + u.cache_read + u.cache_write;
                let assistantMsg = json!({
                    "role": "assistant",
                    "content": contentParts,
                    "api": apiName,
                    "provider": providerName,
                    "model": desc.modelId,
                    "timestamp": nowMillis(),
                    "stopReason": stopReason,
                    "usage": {
                        "input": u.input,
                        "output": u.output,
                        "cacheRead": u.cache_read,
                        "cacheWrite": u.cache_write,
                        "totalTokens": totalTokens,
                        "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 }
                    }
                });
                let _ = sendFrame(sseLine(&json!({ "type": "done", "message": assistantMsg }))).await;
            }
            Err(err) => {
                if !streamCancel.is_cancelled() {
                    let detail = coda_kernel::transport::proxyFailureDetail(&err);
                    let mapped = detail.and_then(|d| {
                        coda_core::desktopAccount::mapGatewayErrorMessage(
                            d.status.as_u16(),
                            d.code,
                            d.message,
                            d.retryAfterSecs,
                        )
                    });
                    let safe = mapped.unwrap_or_else(|| {
                        let msg = err.to_string();
                        if msg.is_empty() {
                            "云端文本数据流中断，结果待确认；请勿重放原请求".to_owned()
                        } else {
                            msg
                        }
                    });
                    let mut frame = json!({ "type": "error", "message": safe });
                    if let Some(d) = detail {
                        if let Some(code) = d.code {
                            frame["code"] = json!(code);
                        }
                        if d.noCharge {
                            frame["noCharge"] = json!(true);
                        }
                    }
                    let _ = sendFrame(sseLine(&frame)).await;
                }
            }
        }
    });

    // 客户端断开 drop body 时触发 cancel.drop_guard()，立即中止上游请求。
    let dropGuard = Arc::new(cancel.drop_guard());
    let bodyStream = stream::unfold(
        (rx, dropGuard, bufferedBytes),
        |(mut rx, guard, buf)| async move {
            rx.recv().await.map(|item| {
                if let Ok(ref bytes) = item {
                    buf.fetch_sub(bytes.len(), Ordering::AcqRel);
                }
                (item, (rx, guard, buf))
            })
        },
    );
    let mut resp = Response::new(Body::from_stream(bodyStream));
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(Out::Raw(resp))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn detachedGenerationBindsLikeNewDesktopProject() {
        let requestId = "6f1c1d2e-3a4b-4c5d-8e9f-0a1b2c3d4e5f".to_owned();
        let inputs = GenerateInputs {
            project: None,
            detachedId: requestId.clone(),
            modelId: "custom:openai:gpt-test".to_owned(),
            localOwner: true,
        };
        let pick = inputs.current().await.expect("无工程时也能给出模型选择");
        assert!(
            pick.project
                == ProjectBinding {
                    projectId: requestId,
                    cloud: false,
                    siteId: None,
                    userId: None,
                }
        );
        assert_eq!(pick.customProviderId.as_deref(), Some("openai"));
        assert!(pick.device == DeviceAccess::LocalOwner);
        // 两次读取必须一致，否则 ModelAuthority 会按授权变化拒绝。
        assert!(inputs.current().await.unwrap() == pick);
    }
}
