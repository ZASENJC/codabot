//! 本机 Codex（`codex app-server`）模型桥入口：提供回环 `POST /codex/v1/responses`（OpenAI Responses SSE），
//! 把 Codex 的生成请求转换为 Coda 内核 `ModelRequest`，经 `BoundModel`（账号模型与自定义供应商模型）发往上游并流式回写 Responses SSE。
//! 凭据与协议转换始终留在 Rust，子进程只拿到每进程随机令牌（经环境变量注入，并由 `shell_environment_policy.set` 在子 shell 里置空）。

use super::{
    catalog::{self, Computed, codaRoute, customRoute},
    failure::{Failure, truncatedCode},
    inputs::DirInputs,
    server::{Call, DropCancel, Entrance, Grant, Kind, Server, errorResponse, streamResponse},
};
use crate::model::{BoundModel, ModelAuthority};
use axum::{
    http::{Method, StatusCode},
    response::Response,
};
use bytes::Bytes;
use coda_contracts::RunOptionsThinkingLevel::{self, High, Low, Max, Medium, Minimal, Off, Ultra, Xhigh};
use coda_core::model::ModelProtocol;
use coda_harness::codex::host::{CodexBridgeTicket, CodexCodaCatalog, CodexCodaModel};
use coda_kernel::{
    KernelError,
    embedded::{
        Block, BoxFuture, Content, Message, ModelDelta, ModelReply, ModelRequest, ModelSettings,
        ModelTransport, RequestPurpose, ToolCall, ToolDefinition, ToolResult, Usage,
    },
};
use futures_util::stream;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, mpsc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const maxRegistrations: usize = 64;
const maxBound: usize = 16;
const boundIdle: Duration = Duration::from_secs(30 * 60);
const responsesBodyLimit: usize = 32 * 1024 * 1024;
const headWait: Duration = Duration::from_secs(30);
const queueWait: Duration = Duration::from_secs(30);
const maxQueued: usize = 8;
const maxRetries: usize = 2;
const heartbeat: Duration = Duration::from_secs(15);

const imageOmitted: &str = "[图片未随请求发送：当前模型不支持图片输入，或图片数据缺失]";
const toolInterrupted: &str = "（这次工具调用没有返回结果）";

struct Cached {
    session: String,
    modelId: String,
    bound: Arc<BoundModel>,
    used: Instant,
}

pub(super) struct CodexReg {
    pub id: String,
    directory: PathBuf,
    detachedId: String,
    grant: Grant,
    computed: Mutex<Computed>,
    bound: Mutex<Vec<Cached>>,
}

pub(super) struct Codex {
    model: Option<ModelAuthority>,
    server: Arc<Server>,
    regs: Mutex<HashMap<String, Arc<CodexReg>>>,
}

impl Codex {
    pub fn new(model: Option<ModelAuthority>, server: Arc<Server>) -> Arc<Self> {
        Arc::new(Self {
            model,
            server,
            regs: Mutex::new(HashMap::new()),
        })
    }

    fn lookup(&self, id: &str) -> Option<Arc<CodexReg>> {
        self.regs.lock().get(id).cloned()
    }

    pub fn shutdown(&self) {
        let regs: Vec<_> = self.regs.lock().drain().map(|(_, reg)| reg).collect();
        for reg in regs {
            self.release(&reg);
        }
    }

    fn release(&self, reg: &CodexReg) {
        reg.grant.cancel.cancel();
        self.server.revoke(&reg.id);
        reg.bound.lock().clear();
    }

    pub async fn catalog(&self, directory: &str) -> CodexCodaCatalog {
        let Some(model) = &self.model else {
            return unavailableCatalog();
        };
        let path = PathBuf::from(directory);
        let dir = if path.is_absolute() && tokio::fs::metadata(&path).await.is_ok_and(|m| m.is_dir()) {
            path
        } else {
            PathBuf::new()
        };
        let computed = catalog::compute(model, &dir, None)
            .await
            .unwrap_or_else(Computed::unavailable);
        toCodexCatalog(&computed)
    }

    pub async fn register(
        &self,
        directory: String,
        entrances: Vec<Arc<dyn Entrance>>,
    ) -> Result<CodexBridgeTicket, String> {
        let Some(model) = &self.model else {
            return Err("本机还没有接入 Coda 账号与模型服务，无法使用 Coda 模型".to_owned());
        };
        let path = PathBuf::from(&directory);
        if !path.is_absolute() || !tokio::fs::metadata(&path).await.is_ok_and(|m| m.is_dir()) {
            return Err("工程目录无效".to_owned());
        }
        if self.regs.lock().len() >= maxRegistrations {
            return Err("同时运行的 Codex 模型桥进程过多".to_owned());
        }
        let computed = catalog::compute(model, &path, None)
            .await
            .unwrap_or_else(Computed::unavailable);
        let port = self.server.listen(entrances).await?;
        let id = Uuid::new_v4().simple().to_string();
        let grant = Grant::new(Kind::Codex, id.clone());
        let token = self.server.issue(&grant)?;
        let codexCatalog = toCodexCatalog(&computed);
        let reg = Arc::new(CodexReg {
            id: id.clone(),
            directory: path,
            detachedId: Uuid::new_v4().to_string(),
            grant,
            computed: Mutex::new(computed),
            bound: Mutex::new(Vec::new()),
        });
        {
            let mut regs = self.regs.lock();
            if regs.len() >= maxRegistrations {
                self.server.revoke(&id);
                return Err("同时运行的 Codex 模型桥进程过多".to_owned());
            }
            regs.insert(id.clone(), reg);
        }
        tracing::info!(registration = %id, "codex 模型桥登记");
        Ok(CodexBridgeTicket {
            id,
            baseUrl: format!("http://127.0.0.1:{port}/codex/v1"),
            token,
            catalog: codexCatalog,
        })
    }

    pub fn revoke(&self, id: &str) {
        let Some(reg) = self.regs.lock().remove(id) else {
            return;
        };
        self.release(&reg);
        tracing::info!(registration = %id, "codex 模型桥吊销");
    }

    async fn inCatalog(&self, reg: &Arc<CodexReg>, modelId: &str) -> bool {
        let has = |reg: &CodexReg| {
            let computed = reg.computed.lock();
            [codaRoute, customRoute].into_iter().any(|route| {
                computed.routes[route]["models"]
                    .as_array()
                    .is_some_and(|models| models.iter().any(|m| m["id"].as_str() == Some(modelId)))
            })
        };
        if has(reg) {
            return true;
        }
        if let Some(model) = &self.model {
            let previous = reg.computed.lock().clone();
            if let Some(next) = catalog::compute(model, &reg.directory, Some(&previous)).await {
                *reg.computed.lock() = next;
            }
        }
        has(reg)
    }

    async fn bind(
        &self,
        reg: &Arc<CodexReg>,
        session: &str,
        modelId: &str,
        cancel: &CancellationToken,
    ) -> Result<Arc<BoundModel>, Failure> {
        let Some(model) = &self.model else {
            return Err(Failure::server("模型服务不可用"));
        };
        if !self.inCatalog(reg, modelId).await {
            return Err(Failure::unsupported("所选模型不在当前 Coda 模型目录里，请重新选择"));
        }
        let cached = {
            let mut cache = reg.bound.lock();
            cache.retain(|entry| entry.used.elapsed() < boundIdle);
            cache
                .iter_mut()
                .find(|e| e.session == session && e.modelId == modelId)
                .map(|entry| {
                    entry.used = Instant::now();
                    entry.bound.clone()
                })
        };
        if let Some(bound) = cached {
            match bound.revalidate(cancel).await {
                Ok(()) => return Ok(bound),
                Err(error)
                    if error
                        .downcast_ref::<KernelError>()
                        .is_some_and(|e| e.0 == "MODEL_GRANT_CHANGED") =>
                {
                    reg.bound.lock().retain(|e| !Arc::ptr_eq(&e.bound, &bound));
                }
                Err(error) => return Err(error.into()),
            }
        }
        // `workspace` 传空串：避免内核传输改写 Codex 工具输出里的真实绝对路径。
        let inputs = Arc::new(DirInputs {
            directory: reg.directory.clone(),
            modelId: modelId.to_owned(),
            detachedId: reg.detachedId.clone(),
        });
        let bound = Arc::new(model.open(inputs, "", cancel).await?);
        let mut cache = reg.bound.lock();
        cache.retain(|e| !(e.session == session && e.modelId == modelId));
        if cache.len() >= maxBound
            && let Some(oldest) = cache
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.used)
                .map(|(i, _)| i)
        {
            cache.swap_remove(oldest);
        }
        cache.push(Cached {
            session: session.to_owned(),
            modelId: modelId.to_owned(),
            bound: bound.clone(),
            used: Instant::now(),
        });
        Ok(bound)
    }

    async fn route(self: Arc<Self>, call: Call) -> Response {
        let Call {
            method,
            path,
            body,
            grant,
        } = call;
        match (method, path.as_str(), grant) {
            (Method::POST, "/codex/v1/responses", Some(grant)) => match self.lookup(&grant.owner) {
                Some(reg) => handleResponses(self, reg, grant, body).await,
                None => errorResponse(StatusCode::UNAUTHORIZED, "AUTH", "令牌无效或已吊销", None),
            },
            (_, "/codex/v1/responses", _) => {
                errorResponse(StatusCode::METHOD_NOT_ALLOWED, "NOT_FOUND", "请求方法不被允许", None)
            }
            _ => errorResponse(StatusCode::NOT_FOUND, "NOT_FOUND", "没有这个接口", None),
        }
    }
}

impl Entrance for Codex {
    fn kind(&self) -> Kind {
        Kind::Codex
    }
    fn isOpen(&self, _method: &Method, _path: &str) -> bool {
        false
    }
    fn bodyLimit(&self, _path: &str) -> usize {
        responsesBodyLimit
    }
    fn handle(self: Arc<Self>, call: Call) -> BoxFuture<'static, Response> {
        Box::pin(self.route(call))
    }
}

fn unavailableCatalog() -> CodexCodaCatalog {
    toCodexCatalog(&Computed::unavailable())
}

fn toCodexCatalog(computed: &Computed) -> CodexCodaCatalog {
    let mut models = Vec::new();
    for route in [codaRoute, customRoute] {
        for item in computed.routes[route]["models"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let Some(id) = item["id"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let name = item["name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(id)
                .to_owned();
            let description = item["description"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let vision = item["inputModalities"]
                .as_array()
                .is_some_and(|list| list.iter().any(|v| v == "image"));
            let contextWindow = item["contextWindow"].as_u64().unwrap_or(262144);
            let maxTokens = item["maxTokens"].as_u64().unwrap_or(32768);
            let reasoningLevels = item["reasoningLevels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|lvl| {
                    let lid = lvl["id"].as_str()?.to_owned();
                    let lname = lvl["name"].as_str().unwrap_or(&lid).to_owned();
                    Some((lid, lname))
                })
                .collect();
            let defaultReasoning = item["defaultReasoning"].as_str().map(str::to_owned);
            models.push(CodexCodaModel {
                route: route.to_owned(),
                id: id.to_owned(),
                name,
                description,
                vision,
                contextWindow,
                maxTokens,
                reasoningLevels,
                defaultReasoning,
            });
        }
    }
    CodexCodaCatalog {
        models,
        routes: computed.summary.clone(),
    }
}

// ---------- OpenAI Responses 请求映射 ----------

struct ToolOrigin {
    namespace: Option<String>,
    name: String,
}

struct BuiltRequest {
    request: ModelRequest,
    customTools: HashSet<String>,
    toolOrigins: HashMap<String, ToolOrigin>,
    modelName: String,
}

fn openAiErrorCode(code: &str) -> &str {
    match code {
        "CONTEXT_WINDOW_EXCEEDED" => "context_length_exceeded",
        "ACCOUNT_QUOTA" => "insufficient_quota",
        "RATE_LIMIT" => "rate_limit_exceeded",
        "AUTH" => "invalid_api_key",
        other => other,
    }
}

fn wireId(id: &str, anthropic: bool) -> String {
    let valid = !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !anthropic || valid {
        return id.to_owned();
    }
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect()
}

fn parseDataUrl(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let mime = meta.strip_suffix(";base64")?.trim();
    if mime.is_empty() || data.is_empty() {
        return None;
    }
    Some((mime.to_owned(), data.to_owned()))
}

fn parseContentBlocks(value: &Value, vision: bool) -> Vec<Content> {
    if let Some(plain) = value.as_str() {
        return if plain.is_empty() {
            Vec::new()
        } else {
            vec![Content::Text {
                text: plain.to_owned(),
            }]
        };
    }
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| {
            let kind = part["type"].as_str().unwrap_or("");
            match kind {
                "input_text" | "output_text" | "text" => part["text"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|text| Content::Text {
                        text: text.to_owned(),
                    }),
                "input_image" | "image" => {
                    let url = part["image_url"]
                        .as_str()
                        .or_else(|| part["image_url"]["url"].as_str())
                        .or_else(|| part["url"].as_str());
                    if vision
                        && let Some((mime, data)) = url.and_then(parseDataUrl)
                    {
                        return Some(Content::Image {
                            mime_type: mime,
                            data,
                        });
                    }
                    Some(Content::Text {
                        text: imageOmitted.to_owned(),
                    })
                }
                _ => None,
            }
        })
        .collect()
}

fn extractPlainText(value: &Value) -> Vec<String> {
    if let Some(s) = value.as_str() {
        return (!s.trim().is_empty()).then(|| s.to_owned()).into_iter().collect();
    }
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| {
            part["text"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
        })
        .collect()
}

fn parseArgsMap(raw: Option<&str>) -> Map<String, Value> {
    let Some(raw) = raw else {
        return Map::new();
    };
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

#[derive(Default)]
struct ToolCollector {
    pairToWire: HashMap<(String, String), String>,
    out: Vec<ToolDefinition>,
    customTools: HashSet<String>,
    toolOrigins: HashMap<String, ToolOrigin>,
}

impl ToolCollector {
    fn register(&mut self, namespace: Option<&str>, rawName: &str) -> Option<String> {
        let name = rawName.trim();
        if name.is_empty() {
            return None;
        }
        let ns = namespace.filter(|s| !s.is_empty() && *s != "functions");
        let nsKey = ns.unwrap_or("functions");
        let pair = (nsKey.to_owned(), name.to_owned());
        if self.pairToWire.contains_key(&pair) {
            return None;
        }
        // 顶层函数也可能晚于同名的命名空间工具出现，不能因注册顺序静默丢弃。
        let mut wireName = name.to_owned();
        if self.toolOrigins.contains_key(&wireName) {
            let base = format!("{nsKey}__{name}");
            wireName = base.clone();
            let mut suffix = 2;
            while self.toolOrigins.contains_key(&wireName) {
                wireName = format!("{base}_{suffix}");
                suffix += 1;
            }
        }
        self.pairToWire.insert(pair, wireName.clone());
        self.toolOrigins.insert(
            wireName.clone(),
            ToolOrigin {
                namespace: ns.map(str::to_owned),
                name: name.to_owned(),
            },
        );
        Some(wireName)
    }

    fn wireNameFor(&self, namespace: Option<&str>, rawName: &str) -> String {
        let nsKey = namespace
            .filter(|s| !s.is_empty() && *s != "functions")
            .unwrap_or("functions")
            .to_owned();
        self.pairToWire
            .get(&(nsKey, rawName.to_owned()))
            .cloned()
            .unwrap_or_else(|| rawName.to_owned())
    }
}

fn collectTools(list: &[Value], namespace: Option<&str>, collector: &mut ToolCollector) {
    for tool in list {
        let kind = tool["type"].as_str().unwrap_or("");
        match kind {
            "function" => {
                let Some(rawName) = tool["name"].as_str() else {
                    continue;
                };
                let Some(wireName) = collector.register(namespace, rawName) else {
                    continue;
                };
                let parameters = match &tool["parameters"] {
                    Value::Object(map) => map.clone(),
                    _ => Map::from_iter([
                        ("type".to_owned(), json!("object")),
                        ("properties".to_owned(), json!({})),
                    ]),
                };
                collector.out.push(ToolDefinition {
                    name: wireName,
                    description: tool["description"].as_str().unwrap_or_default().to_owned(),
                    parameters,
                });
            }
            "custom" => {
                let Some(rawName) = tool["name"].as_str() else {
                    continue;
                };
                let Some(wireName) = collector.register(namespace, rawName) else {
                    continue;
                };
                collector.customTools.insert(wireName.clone());
                let formatHint = tool["format"]["definition"]
                    .as_str()
                    .map(|_| "Pass the raw freeform input string matching the tool's grammar.")
                    .unwrap_or("Pass the raw input string for this tool.");
                let parameters = Map::from_iter([
                    ("type".to_owned(), json!("object")),
                    (
                        "properties".to_owned(),
                        json!({
                            "input": {
                                "type": "string",
                                "description": formatHint
                            }
                        }),
                    ),
                    ("required".to_owned(), json!(["input"])),
                ]);
                collector.out.push(ToolDefinition {
                    name: wireName,
                    description: tool["description"].as_str().unwrap_or_default().to_owned(),
                    parameters,
                });
            }
            "namespace" => {
                let nsName = tool["name"].as_str();
                if let Some(children) = tool["tools"].as_array() {
                    collectTools(children, nsName, collector);
                }
            }
            _ => {}
        }
    }
}

fn resolveEffort(raw: Option<&str>, supported: &[RunOptionsThinkingLevel]) -> Option<String> {
    let raw = raw?.trim().to_ascii_lowercase();
    if raw.is_empty() {
        return None;
    }
    let normalized = match raw.as_str() {
        "none" | "off" => Off,
        "minimal" => Minimal,
        "low" => Low,
        "medium" => Medium,
        "high" => High,
        "xhigh" => Xhigh,
        "max" => Max,
        "ultra" => Ultra,
        _ => return None,
    };
    if supported.is_empty() {
        return Some(normalized.to_string());
    }
    if supported.contains(&normalized) {
        return Some(normalized.to_string());
    }
    if normalized == Off {
        return supported.contains(&Off).then(|| Off.to_string());
    }
    let order = [Minimal, Low, Medium, High, Xhigh, Max, Ultra];
    let targetIdx = order.iter().position(|l| *l == normalized).unwrap_or(2);
    supported
        .iter()
        .filter(|l| **l != Off)
        .min_by_key(|l| {
            let idx = order.iter().position(|x| x == *l).unwrap_or(2);
            idx.abs_diff(targetIdx)
        })
        .map(|l| l.to_string())
}

fn pairUp(messages: Vec<Message>) -> Vec<Message> {
    fn flush(open: &mut Vec<(String, String)>, out: &mut Vec<Message>) {
        for (call_id, name) in open.drain(..) {
            out.push(Message::Tool {
                call_id,
                name,
                result: ToolResult {
                    content: vec![Content::Text {
                        text: toolInterrupted.to_owned(),
                    }],
                    details: Value::Null,
                    is_error: true,
                },
            });
        }
    }
    let mut out = Vec::with_capacity(messages.len());
    let mut open: Vec<(String, String)> = Vec::new();
    for mut message in messages {
        match &mut message {
            Message::Tool { call_id, name, .. } => {
                let Some(pos) = open.iter().position(|(id, _)| id == call_id) else {
                    continue;
                };
                *name = open.remove(pos).1;
            }
            Message::Assistant { blocks } => {
                flush(&mut open, &mut out);
                open = blocks
                    .iter()
                    .filter_map(|block| match block {
                        Block::ToolCall { call } => Some((call.id.clone(), call.name.clone())),
                        _ => None,
                    })
                    .collect();
            }
            _ => flush(&mut open, &mut out),
        }
        out.push(message);
    }
    flush(&mut open, &mut out);
    out
}

fn safeSessionKey(raw: Option<&str>, fallback: &str) -> String {
    raw.map(str::trim)
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'.'))
        })
        .unwrap_or(fallback)
        .to_owned()
}

fn buildRequest(
    body: &Value,
    bound: &BoundModel,
    registration: &str,
    runId: &str,
) -> Result<BuiltRequest, Failure> {
    let description = bound.description();
    let anthropic = description.protocol == ModelProtocol::AnthropicMessages;
    let modelName = body["model"].as_str().unwrap_or("").trim().to_owned();
    let thinking = resolveEffort(
        body["reasoning"]["effort"].as_str(),
        &description.reasoningLevels,
    );

    let mut system = Vec::new();
    if let Some(instr) = body["instructions"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        system.push(instr.to_owned());
    }

    let mut collector = ToolCollector::default();
    if let Some(list) = body["tools"].as_array() {
        collectTools(list, None, &mut collector);
    }
    // 预扫描 input 中的 additional_tools，确保后续回放历史 function_call 时能准确映射命名空间别名。
    if let Some(items) = body["input"].as_array() {
        for item in items {
            if item["type"].as_str() == Some("additional_tools")
                && let Some(list) = item["tools"].as_array()
            {
                collectTools(list, None, &mut collector);
            }
        }
    }

    let mut messages = Vec::new();
    let mut pendingAssistant: Vec<Block> = Vec::new();

    let flushAssistant = |pending: &mut Vec<Block>, out: &mut Vec<Message>| {
        if !pending.is_empty() {
            out.push(Message::Assistant {
                blocks: std::mem::take(pending),
            });
        }
    };

    if let Some(plainInput) = body["input"].as_str() {
        if !plainInput.trim().is_empty() {
            messages.push(Message::User {
                content: vec![Content::Text {
                    text: plainInput.to_owned(),
                }],
            });
        }
    } else if let Some(items) = body["input"].as_array() {
        for item in items {
            let itemType = item["type"].as_str().unwrap_or("");
            match itemType {
                "additional_tools" => {}
                "message" | "" => {
                    let role = item["role"].as_str().unwrap_or("");
                    match role {
                        "system" | "developer" => {
                            system.extend(extractPlainText(&item["content"]));
                        }
                        "user" => {
                            flushAssistant(&mut pendingAssistant, &mut messages);
                            let content = parseContentBlocks(&item["content"], description.vision);
                            if !content.is_empty() {
                                messages.push(Message::User { content });
                            }
                        }
                        "assistant" => {
                            for text in extractPlainText(&item["content"]) {
                                pendingAssistant.push(Block::Text { text });
                            }
                        }
                        _ => {}
                    }
                }
                "reasoning" => {
                    let mut parts = Vec::new();
                    for s in item["summary"].as_array().into_iter().flatten() {
                        if let Some(t) = s["text"].as_str().filter(|t| !t.trim().is_empty()) {
                            parts.push(t.to_owned());
                        }
                    }
                    if parts.is_empty() {
                        for c in item["content"].as_array().into_iter().flatten() {
                            if let Some(t) = c["text"].as_str().filter(|t| !t.trim().is_empty()) {
                                parts.push(t.to_owned());
                            }
                        }
                    }
                    if !parts.is_empty() {
                        pendingAssistant.push(Block::Thinking {
                            text: parts.join("\n"),
                        });
                    }
                }
                "function_call" => {
                    let Some(rawId) = item["call_id"]
                        .as_str()
                        .or_else(|| item["id"].as_str())
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let Some(rawName) = item["name"].as_str().filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    let name = collector.wireNameFor(item["namespace"].as_str(), rawName);
                    let id = wireId(rawId, anthropic);
                    pendingAssistant.push(Block::ToolCall {
                        call: ToolCall {
                            id,
                            name,
                            args: parseArgsMap(item["arguments"].as_str()),
                        },
                    });
                }
                "custom_tool_call" => {
                    let Some(rawId) = item["call_id"]
                        .as_str()
                        .or_else(|| item["id"].as_str())
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let Some(rawName) = item["name"].as_str().filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    let name = collector.wireNameFor(item["namespace"].as_str(), rawName);
                    let id = wireId(rawId, anthropic);
                    let rawInput = item["input"].as_str().unwrap_or("");
                    let mut args = Map::new();
                    args.insert("input".to_owned(), Value::String(rawInput.to_owned()));
                    pendingAssistant.push(Block::ToolCall {
                        call: ToolCall {
                            id,
                            name,
                            args,
                        },
                    });
                }
                "function_call_output" | "custom_tool_call_output" => {
                    flushAssistant(&mut pendingAssistant, &mut messages);
                    let Some(rawId) = item["call_id"].as_str().filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    let id = wireId(rawId, anthropic);
                    let mut content = parseContentBlocks(&item["output"], description.vision);
                    if content.is_empty() {
                        content.push(Content::Text {
                            text: String::new(),
                        });
                    }
                    messages.push(Message::Tool {
                        call_id: id,
                        name: String::new(), // pairUp 从对应调用取回名称。
                        result: ToolResult {
                            content,
                            details: Value::Null,
                            is_error: false,
                        },
                    });
                }
                _ => {}
            }
        }
    }
    flushAssistant(&mut pendingAssistant, &mut messages);

    let messages = pairUp(messages);
    if messages.is_empty() {
        return Err(Failure::invalid("请求里没有可发送的消息"));
    }

    let limit = description.maxOutputTokens;
    let maxOutput = body["max_output_tokens"]
        .as_u64()
        .filter(|n| *n > 0)
        .map_or(limit, |n| usize::try_from(n).unwrap_or(limit).min(limit));

    Ok(BuiltRequest {
        request: ModelRequest {
            purpose: RequestPurpose::Generation,
            session_id: safeSessionKey(body["prompt_cache_key"].as_str(), registration),
            run_id: Some(runId.to_owned()),
            settings: ModelSettings {
                thinking_level: thinking,
                context_window: None,
                max_output_tokens: Some(maxOutput),
            },
            model: bound.selectedModel(),
            system_prompt: system.join("\n\n"),
            messages,
            tools: collector.out,
        },
        customTools: collector.customTools,
        toolOrigins: collector.toolOrigins,
        modelName,
    })
}

// ---------- OpenAI Responses SSE 流式回写 ----------

enum StreamItem {
    Frame(Bytes),
    Failed(Failure),
}

struct OpenBlock {
    blockId: String,
    itemId: String,
    outputIndex: usize,
    thinking: bool,
    text: String,
}

struct SseWriter {
    tx: mpsc::UnboundedSender<StreamItem>,
    responseId: String,
    modelName: String,
    customTools: HashSet<String>,
    toolOrigins: HashMap<String, ToolOrigin>,
    createdSent: bool,
    nextOutputIndex: usize,
    open: Option<OpenBlock>,
    outputItems: Vec<Value>,
}

impl SseWriter {
    fn new(
        tx: mpsc::UnboundedSender<StreamItem>,
        modelName: String,
        customTools: HashSet<String>,
        toolOrigins: HashMap<String, ToolOrigin>,
    ) -> Self {
        Self {
            tx,
            responseId: format!("resp_{}", Uuid::new_v4().simple()),
            modelName,
            customTools,
            toolOrigins,
            createdSent: false,
            nextOutputIndex: 0,
            open: None,
            outputItems: Vec::new(),
        }
    }

    fn emit(&mut self, event: &str, payload: Value) -> anyhow::Result<()> {
        let mut frame = Vec::with_capacity(256);
        frame.extend_from_slice(b"event: ");
        frame.extend_from_slice(event.as_bytes());
        frame.extend_from_slice(b"\ndata: ");
        serde_json::to_writer(&mut frame, &payload)?;
        frame.extend_from_slice(b"\n\n");
        self.tx
            .send(StreamItem::Frame(Bytes::from(frame)))
            .map_err(|_| anyhow::anyhow!("客户端已断开"))
    }

    fn ensureCreated(&mut self) -> anyhow::Result<()> {
        if self.createdSent {
            return Ok(());
        }
        self.createdSent = true;
        let id = self.responseId.clone();
        let model = self.modelName.clone();
        self.emit(
            "response.created",
            json!({
                "type": "response.created",
                "response": {
                    "id": id,
                    "object": "response",
                    "status": "in_progress",
                    "model": model,
                    "output": []
                }
            }),
        )
    }

    fn delta(&mut self, delta: ModelDelta) -> anyhow::Result<()> {
        self.ensureCreated()?;
        let (blockId, text, thinking) = match delta {
            ModelDelta::Text { block_id, delta } => (block_id, delta, false),
            ModelDelta::Thinking { block_id, delta } => (block_id, delta, true),
        };
        if self
            .open
            .as_ref()
            .is_none_or(|o| o.blockId != blockId || o.thinking != thinking)
        {
            self.closeOpen()?;
            let outputIndex = self.nextOutputIndex;
            self.nextOutputIndex += 1;
            let itemId = if thinking {
                format!("rs_{}", Uuid::new_v4().simple())
            } else {
                format!("msg_{}", Uuid::new_v4().simple())
            };
            if thinking {
                self.emit(
                    "response.output_item.added",
                    json!({
                        "type": "response.output_item.added",
                        "output_index": outputIndex,
                        "item": {
                            "id": itemId,
                            "type": "reasoning",
                            "summary": []
                        }
                    }),
                )?;
                self.emit(
                    "response.reasoning_summary_part.added",
                    json!({
                        "type": "response.reasoning_summary_part.added",
                        "item_id": itemId,
                        "output_index": outputIndex,
                        "summary_index": 0,
                        "part": { "type": "summary_text", "text": "" }
                    }),
                )?;
            } else {
                self.emit(
                    "response.output_item.added",
                    json!({
                        "type": "response.output_item.added",
                        "output_index": outputIndex,
                        "item": {
                            "id": itemId,
                            "type": "message",
                            "role": "assistant",
                            "status": "in_progress",
                            "content": []
                        }
                    }),
                )?;
                self.emit(
                    "response.content_part.added",
                    json!({
                        "type": "response.content_part.added",
                        "item_id": itemId,
                        "output_index": outputIndex,
                        "content_index": 0,
                        "part": { "type": "output_text", "text": "", "annotations": [] }
                    }),
                )?;
            }
            self.open = Some(OpenBlock {
                blockId,
                itemId,
                outputIndex,
                thinking,
                text: String::new(),
            });
        }
        let Some(open) = self.open.as_mut() else {
            return Ok(());
        };
        open.text.push_str(&text);
        let itemId = open.itemId.clone();
        let outputIndex = open.outputIndex;
        let isThinking = open.thinking;
        if isThinking {
            self.emit(
                "response.reasoning_summary_text.delta",
                json!({
                    "type": "response.reasoning_summary_text.delta",
                    "item_id": itemId,
                    "output_index": outputIndex,
                    "summary_index": 0,
                    "delta": text
                }),
            )
        } else {
            self.emit(
                "response.output_text.delta",
                json!({
                    "type": "response.output_text.delta",
                    "item_id": itemId,
                    "output_index": outputIndex,
                    "content_index": 0,
                    "delta": text
                }),
            )
        }
    }

    fn closeOpen(&mut self) -> anyhow::Result<()> {
        let Some(open) = self.open.take() else {
            return Ok(());
        };
        if open.thinking {
            self.emit(
                "response.reasoning_summary_text.done",
                json!({
                    "type": "response.reasoning_summary_text.done",
                    "item_id": open.itemId,
                    "output_index": open.outputIndex,
                    "summary_index": 0,
                    "text": open.text
                }),
            )?;
            self.emit(
                "response.reasoning_summary_part.done",
                json!({
                    "type": "response.reasoning_summary_part.done",
                    "item_id": open.itemId,
                    "output_index": open.outputIndex,
                    "summary_index": 0,
                    "part": { "type": "summary_text", "text": open.text }
                }),
            )?;
            let item = json!({
                "id": open.itemId,
                "type": "reasoning",
                "summary": [{ "type": "summary_text", "text": open.text }]
            });
            self.emit(
                "response.output_item.done",
                json!({
                    "type": "response.output_item.done",
                    "output_index": open.outputIndex,
                    "item": item
                }),
            )?;
            self.outputItems.push(item);
        } else {
            self.emit(
                "response.output_text.done",
                json!({
                    "type": "response.output_text.done",
                    "item_id": open.itemId,
                    "output_index": open.outputIndex,
                    "content_index": 0,
                    "text": open.text
                }),
            )?;
            self.emit(
                "response.content_part.done",
                json!({
                    "type": "response.content_part.done",
                    "item_id": open.itemId,
                    "output_index": open.outputIndex,
                    "content_index": 0,
                    "part": { "type": "output_text", "text": open.text, "annotations": [] }
                }),
            )?;
            let item = json!({
                "id": open.itemId,
                "type": "message",
                "role": "assistant",
                "status": "completed",
                "content": [{ "type": "output_text", "text": open.text, "annotations": [] }]
            });
            self.emit(
                "response.output_item.done",
                json!({
                    "type": "response.output_item.done",
                    "output_index": open.outputIndex,
                    "item": item
                }),
            )?;
            self.outputItems.push(item);
        }
        Ok(())
    }

    fn complete(&mut self, reply: &ModelReply) -> anyhow::Result<()> {
        self.ensureCreated()?;
        self.closeOpen()?;
        for block in &reply.blocks {
            let Block::ToolCall { call } = block else {
                continue;
            };
            let outputIndex = self.nextOutputIndex;
            self.nextOutputIndex += 1;
            let (origName, origNs) = match self.toolOrigins.get(&call.name) {
                Some(origin) => (origin.name.as_str(), origin.namespace.as_deref()),
                None => (call.name.as_str(), None),
            };
            if self.customTools.contains(&call.name) {
                let itemId = format!("ctc_{}", Uuid::new_v4().simple());
                let rawInput = call
                    .args
                    .get("input")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| serde_json::to_string(&call.args).unwrap_or_default());
                let mut addedItem = json!({
                    "id": itemId,
                    "type": "custom_tool_call",
                    "call_id": call.id,
                    "name": origName,
                    "input": "",
                    "status": "in_progress"
                });
                let mut doneItem = json!({
                    "id": itemId,
                    "type": "custom_tool_call",
                    "call_id": call.id,
                    "name": origName,
                    "input": rawInput,
                    "status": "completed"
                });
                if let Some(ns) = origNs {
                    addedItem["namespace"] = json!(ns);
                    doneItem["namespace"] = json!(ns);
                }
                self.emit(
                    "response.output_item.added",
                    json!({
                        "type": "response.output_item.added",
                        "output_index": outputIndex,
                        "item": addedItem
                    }),
                )?;
                self.emit(
                    "response.custom_tool_call_input.delta",
                    json!({
                        "type": "response.custom_tool_call_input.delta",
                        "item_id": itemId,
                        "output_index": outputIndex,
                        "delta": rawInput
                    }),
                )?;
                self.emit(
                    "response.custom_tool_call_input.done",
                    json!({
                        "type": "response.custom_tool_call_input.done",
                        "item_id": itemId,
                        "output_index": outputIndex,
                        "input": rawInput
                    }),
                )?;
                self.emit(
                    "response.output_item.done",
                    json!({
                        "type": "response.output_item.done",
                        "output_index": outputIndex,
                        "item": doneItem
                    }),
                )?;
                self.outputItems.push(doneItem);
            } else {
                let itemId = format!("fc_{}", Uuid::new_v4().simple());
                let arguments = serde_json::to_string(&call.args)?;
                let mut addedItem = json!({
                    "id": itemId,
                    "type": "function_call",
                    "call_id": call.id,
                    "name": origName,
                    "arguments": "",
                    "status": "in_progress"
                });
                let mut doneItem = json!({
                    "id": itemId,
                    "type": "function_call",
                    "call_id": call.id,
                    "name": origName,
                    "arguments": arguments,
                    "status": "completed"
                });
                if let Some(ns) = origNs {
                    addedItem["namespace"] = json!(ns);
                    doneItem["namespace"] = json!(ns);
                }
                self.emit(
                    "response.output_item.added",
                    json!({
                        "type": "response.output_item.added",
                        "output_index": outputIndex,
                        "item": addedItem
                    }),
                )?;
                self.emit(
                    "response.function_call_arguments.delta",
                    json!({
                        "type": "response.function_call_arguments.delta",
                        "item_id": itemId,
                        "output_index": outputIndex,
                        "delta": arguments
                    }),
                )?;
                self.emit(
                    "response.function_call_arguments.done",
                    json!({
                        "type": "response.function_call_arguments.done",
                        "item_id": itemId,
                        "output_index": outputIndex,
                        "arguments": arguments
                    }),
                )?;
                self.emit(
                    "response.output_item.done",
                    json!({
                        "type": "response.output_item.done",
                        "output_index": outputIndex,
                        "item": doneItem
                    }),
                )?;
                self.outputItems.push(doneItem);
            }
        }
        let mut payload = json!({
            "type": "response.completed",
            "response": {
                "id": self.responseId,
                "object": "response",
                "status": "completed",
                "model": self.modelName,
            }
        });
        payload["response"]["output"] = Value::Array(std::mem::take(&mut self.outputItems));
        if let Some(usage) = &reply.usage {
            payload["response"]["usage"] = responsesUsage(usage);
        }
        self.emit("response.completed", payload)
    }

    fn fail(&mut self, failure: Failure) {
        if !self.createdSent && failure.code != truncatedCode {
            let _ = self.tx.send(StreamItem::Failed(failure));
            return;
        }
        let _ = self.ensureCreated();
        let _ = self.closeOpen();
        if failure.code == truncatedCode {
            let _ = self.emit(
                "response.incomplete",
                json!({
                    "type": "response.incomplete",
                    "response": {
                        "id": self.responseId,
                        "object": "response",
                        "status": "incomplete",
                        "model": self.modelName,
                        "incomplete_details": { "reason": "max_output_tokens" },
                        "output": self.outputItems
                    }
                }),
            );
        } else {
            let _ = self.emit(
                "response.failed",
                json!({
                    "type": "response.failed",
                    "response": {
                        "id": self.responseId,
                        "object": "response",
                        "status": "failed",
                        "model": self.modelName,
                        "error": {
                            "code": openAiErrorCode(failure.code),
                            "message": failure.message
                        },
                        "output": self.outputItems
                    }
                }),
            );
        }
    }
}

fn responsesUsage(usage: &Usage) -> Value {
    let inputTokens = usage.input + usage.cache_read + usage.cache_write;
    json!({
        "input_tokens": inputTokens,
        "input_tokens_details": {
            "cached_tokens": usage.cache_read
        },
        "output_tokens": usage.output,
        "output_tokens_details": {
            "reasoning_tokens": 0
        },
        "total_tokens": inputTokens + usage.output
    })
}

fn failureResponse(failure: &Failure) -> Response {
    let status = StatusCode::from_u16(failure.status).unwrap_or(StatusCode::BAD_GATEWAY);
    errorResponse(
        status,
        openAiErrorCode(failure.code),
        &failure.message,
        failure.retryAfterMs,
    )
}

struct Waiting(Arc<AtomicUsize>);

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

async fn acquire(grant: &Grant) -> Result<OwnedSemaphorePermit, Failure> {
    if let Ok(permit) = grant.permits.clone().try_acquire_owned() {
        return Ok(permit);
    }
    if grant.waiting.fetch_add(1, Ordering::AcqRel) >= maxQueued {
        grant.waiting.fetch_sub(1, Ordering::AcqRel);
        return Err(Failure::busy());
    }
    let _waiting = Waiting(grant.waiting.clone());
    tokio::select! {
        _ = grant.cancel.cancelled() => Err(Failure::new(401, "AUTH", "令牌已吊销")),
        result = tokio::time::timeout(queueWait, grant.permits.clone().acquire_owned()) => match result {
            Ok(Ok(permit)) => Ok(permit),
            _ => Err(Failure::busy()),
        },
    }
}

fn retryable(failure: &Failure) -> bool {
    matches!((failure.code, failure.status), ("RATE_LIMIT", 429) | ("SERVER", 502 | 503))
}

// Codex 可能只展示错误消息。用固定的阶段、来源和协议定位问题，避免回显自定义模型标识和地址。
fn modelFailure(mut failure: Failure, stage: &str, custom: bool, protocol: Option<ModelProtocol>) -> Failure {
    if failure.code == "ABORTED" || failure.code == truncatedCode {
        return failure;
    }
    let source = if custom { "自定义供应商" } else { "Coda 账号" };
    let api = match protocol {
        Some(ModelProtocol::OpenAiCompletions) => " · Chat Completions",
        Some(ModelProtocol::OpenAiResponses) => " · Responses",
        Some(ModelProtocol::AnthropicMessages) => " · Anthropic Messages",
        _ => "",
    };
    let hint = match (custom, failure.code) {
        (true, "AUTH") => "请检查自定义供应商的密钥是否已配置且有效",
        (true, "ACCOUNT_QUOTA") => "请检查自定义供应商的可用额度",
        _ => &failure.message,
    };
    failure.message = format!("Codex 模型桥{stage}失败（{source}{api}）：{hint}");
    failure
}

async fn handleResponses(
    codex: Arc<Codex>,
    reg: Arc<CodexReg>,
    grant: Grant,
    body: Bytes,
) -> Response {
    let permit = match acquire(&grant).await {
        Ok(permit) => permit,
        Err(failure) => return failureResponse(&failure),
    };
    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => return failureResponse(&Failure::invalid("Responses 请求正文不是有效的 JSON")),
    };
    drop(body);
    let modelId = parsed["model"].as_str().map(str::trim).unwrap_or("").to_owned();
    if modelId.is_empty() {
        return failureResponse(&Failure::invalid("请求缺少 model 字段"));
    }

    let cancel = grant.cancel.child_token();
    let guard = DropCancel(cancel.clone());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let responseModel = modelId.clone();
    tokio::spawn(runResponses(codex, reg, parsed, modelId, tx, cancel, permit));

    let first = match tokio::time::timeout(headWait, rx.recv()).await {
        Ok(Some(StreamItem::Failed(failure))) => return failureResponse(&failure),
        Ok(None) => return failureResponse(&Failure::server("模型桥内部错误")),
        Ok(Some(item)) => Some(item),
        Err(_) => None,
    };

    struct Out {
        rx: mpsc::UnboundedReceiver<StreamItem>,
        first: Option<StreamItem>,
        model: String,
        ticker: tokio::time::Interval,
        _guard: DropCancel,
    }
    let ticker = tokio::time::interval_at(tokio::time::Instant::now() + heartbeat, heartbeat);
    let out = Out {
        rx,
        first,
        model: responseModel,
        ticker,
        _guard: guard,
    };
    let body = stream::unfold(out, |mut out| async move {
        let item = match out.first.take() {
            Some(item) => item,
            None => tokio::select! {
                biased;
                item = out.rx.recv() => item?,
                _ = out.ticker.tick() => return Some((Ok::<Bytes, std::io::Error>(Bytes::from_static(b": ping\n\n")), out)),
            },
        };
        let bytes = match item {
            StreamItem::Frame(bytes) => bytes,
            StreamItem::Failed(failure) => {
                let respId = format!("resp_{}", Uuid::new_v4().simple());
                let created = json!({
                    "type": "response.created",
                    "response": {
                        "id": respId,
                        "object": "response",
                        "status": "in_progress",
                        "model": out.model,
                        "output": []
                    }
                });
                let failed = json!({
                    "type": "response.failed",
                    "response": {
                        "id": respId,
                        "object": "response",
                        "status": "failed",
                        "model": out.model,
                        "error": {
                            "code": openAiErrorCode(failure.code),
                            "message": failure.message
                        },
                        "output": []
                    }
                });
                Bytes::from(format!(
                    "event: response.created\ndata: {created}\n\nevent: response.failed\ndata: {failed}\n\n"
                ))
            }
        };
        Some((Ok(bytes), out))
    });
    streamResponse("text/event-stream; charset=utf-8", body)
}

async fn runResponses(
    codex: Arc<Codex>,
    reg: Arc<CodexReg>,
    body: Value,
    modelId: String,
    tx: mpsc::UnboundedSender<StreamItem>,
    cancel: CancellationToken,
    permit: OwnedSemaphorePermit,
) {
    let _permit = permit;
    let started = Instant::now();
    let sessionKey = safeSessionKey(body["prompt_cache_key"].as_str(), &reg.id);
    let bound = match codex.bind(&reg, &sessionKey, &modelId, &cancel).await {
        Ok(bound) => bound,
        Err(failure) => {
            tracing::info!(
                model = %modelId,
                status = failure.status,
                code = failure.code,
                ms = started.elapsed().as_millis() as u64,
                "codex 模型桥授权失败"
            );
            let failure = modelFailure(failure, "绑定模型", modelId.starts_with("custom:"), None);
            let _ = tx.send(StreamItem::Failed(failure));
            return;
        }
    };
    let describe = |failure, stage| modelFailure(failure, stage, bound.isCustom(), Some(bound.description().protocol));
    let built = match buildRequest(&body, &bound, &reg.id, &Uuid::new_v4().to_string()) {
        Ok(built) => built,
        Err(failure) => {
            let _ = tx.send(StreamItem::Failed(describe(failure, "转换请求")));
            return;
        }
    };
    // 解析完成即释放原始 JSON（可能包含大图与长历史），无需让它跨越整次流式生成。
    drop(body);
    if !bound.description().toolCalls && !built.request.tools.is_empty() {
        let _ = tx.send(StreamItem::Failed(Failure::unsupported(
            "所选模型不支持工具调用，不能用于 Codex 会话",
        )));
        return;
    }
    if let Err(error) = bound.preflight(&built.request) {
        let _ = tx.send(StreamItem::Failed(describe(Failure::from(error), "请求预检")));
        return;
    }

    let writer = Arc::new(Mutex::new(SseWriter::new(
        tx,
        built.modelName,
        built.customTools,
        built.toolOrigins,
    )));
    let emit = {
        let writer = writer.clone();
        move |delta: ModelDelta| writer.lock().delta(delta)
    };
    let mut attempt = 0;
    let reply = loop {
        match bound.complete(&built.request, &emit, cancel.clone()).await {
            Ok(reply) => break reply,
            Err(error) => {
                let failure = Failure::from(error);
                if attempt >= maxRetries
                    || writer.lock().createdSent
                    || cancel.is_cancelled()
                    || !retryable(&failure)
                {
                    tracing::info!(
                        model = %modelId,
                        status = failure.status,
                        code = failure.code,
                        ms = started.elapsed().as_millis() as u64,
                        "codex 模型桥生成失败"
                    );
                    writer.lock().fail(describe(failure, "生成回复"));
                    return;
                }
                attempt += 1;
                tracing::info!(attempt, status = failure.status, "codex 模型桥重试上游请求");
                tokio::select! {
                    _ = cancel.cancelled() => {
                        writer.lock().fail(Failure::new(499, "ABORTED", "请求已取消"));
                        return;
                    }
                    _ = tokio::time::sleep(Duration::from_secs(attempt as u64)) => {}
                }
            }
        }
    };
    if let Err(err) = writer.lock().complete(&reply) {
        tracing::debug!(model = %modelId, error = %err, "codex 模型桥写出完成帧失败");
        return;
    }
    let usage = reply.usage.unwrap_or_default();
    tracing::info!(
        model = %modelId,
        status = 200,
        ms = started.elapsed().as_millis() as u64,
        input = usage.input,
        output = usage.output,
        cacheRead = usage.cache_read,
        cacheWrite = usage.cache_write,
        "codex 模型桥生成完成"
    );
}
