//! DSH 协议数据结构、视图聚合、YAML 运行时补丁生成与协议回退判定（纯逻辑，无 I/O）。
#![allow(non_snake_case, non_upper_case_globals)]

use coda_core::oidc::Tenant;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
    time::{SystemTime, UNIX_EPOCH},
};

pub const moduleName: &str = "deepseekHarness";
pub const moduleLabel: &str = "Coda Bot Work";

pub const dshViewHtml: &str = r#"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>DeepSeek Harness</title>
</head>
<body>
<div style="padding:24px;font:14px/22px system-ui,sans-serif">DeepSeek Harness 由工作台原生页面承载。</div>
<script>parent.postMessage({type:'coda:module-home'},location.origin);</script>
</body>
</html>"#;

#[derive(Clone, Debug)]
pub struct DshModel {
    pub modelId: String,
    pub label: String,
    pub providerLabel: Option<String>,
    pub customProviderId: Option<String>,
    pub protocol: String,
    pub protocolMode: Option<String>,
    pub reasoningLevels: Vec<String>,
    pub streaming: bool,
    pub toolCalls: bool,
    pub contextWindow: u64,
    pub maxOutputTokens: u64,
    pub category: Option<String>,
    pub categoryOrder: Option<f64>,
    pub group: Option<String>,
    pub vendor: Option<String>,
}

impl DshModel {
    pub fn fromCatalogValue(val: &Value) -> Option<Self> {
        let obj = val.as_object()?;
        let modelId = obj.get("modelId")?.as_str()?.trim().to_owned();
        if modelId.is_empty() {
            return None;
        }
        let protocol = obj.get("protocol")?.as_str()?.to_owned();
        if protocol != "openai-completions" && protocol != "openai-responses" {
            return None;
        }
        let streaming = obj
            .get("streaming")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !streaming {
            return None;
        }
        let strField = |key: &str| {
            obj.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let label = strField("label").unwrap_or_else(|| modelId.clone());
        let reasoningLevels = obj
            .get("reasoningLevels")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            modelId,
            label,
            providerLabel: strField("providerLabel"),
            customProviderId: strField("customProviderId"),
            protocol,
            protocolMode: strField("protocolMode"),
            reasoningLevels,
            streaming,
            toolCalls: obj
                .get("toolCalls")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            contextWindow: obj
                .get("contextWindow")
                .and_then(Value::as_u64)
                .unwrap_or(262144),
            maxOutputTokens: obj
                .get("maxOutputTokens")
                .and_then(Value::as_u64)
                .unwrap_or(32768),
            category: strField("category"),
            categoryOrder: obj.get("categoryOrder").and_then(Value::as_f64),
            group: strField("group"),
            vendor: strField("vendor"),
        })
    }

    pub fn dshProvider(&self) -> &'static str {
        if self.protocol == "openai-responses" {
            "coda-responses"
        } else {
            "coda"
        }
    }

    pub fn displayCategory(&self) -> Option<&str> {
        self.category
            .as_deref()
            .or(self.providerLabel.as_deref())
            .or(self.group.as_deref())
            .or(self.vendor.as_deref())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PersistedState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selectedExecutable: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub firstOpenAcknowledged: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acknowledgedVersion: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Installation {
    pub executable: String,
    pub version: String,
    pub home: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkspaceItem {
    pub workspaceId: String,
    pub path: String,
    pub title: String,
    #[serde(default)]
    pub sessionIds: Vec<String>,
    #[serde(default)]
    pub createdAt: String,
    #[serde(default)]
    pub updatedAt: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionSummaryItem {
    pub sessionId: String,
    pub title: String,
    pub updatedAt: i64,
    pub running: bool,
    pub blank: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parentSessionId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct AttemptBlock {
    pub kind: &'static str,
    pub text: String,
    pub id: Option<String>,
    pub name: Option<String>,
    pub args: String,
}

#[derive(Clone, Debug)]
pub struct ActiveAttemptState {
    pub attemptId: String,
    pub turn: i64,
    pub blocks: HashMap<i64, AttemptBlock>,
    pub order: Vec<i64>,
}

#[derive(Clone, Debug)]
pub struct FollowedSessionState {
    pub sessionId: String,
    pub streamId: String,
    pub header: Option<Value>,
    pub records: Vec<Value>,
    pub projections: Map<String, Value>,
    pub activeAttempt: Option<ActiveAttemptState>,
    pub revision: u64,
}

pub fn nowMillis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub fn parseTenant(raw: Option<&str>, fallback: Tenant) -> Tenant {
    match raw {
        Some("coda") => Tenant::Coda,
        Some("siteA") => Tenant::SiteA,
        Some("siteB") => Tenant::SiteB,
        _ => fallback,
    }
}

pub fn tenantLabel(tenant: Tenant) -> &'static str {
    match tenant {
        Tenant::Coda => "Coda Bot 账号",
        Tenant::SiteA => "AITREEZ",
        Tenant::SiteB => "🍑Code",
    }
}

pub fn isCodaProvider(value: &str) -> bool {
    value == "coda" || value == "coda-responses"
}

pub fn toDshReasoningEfforts(levels: &[String]) -> Option<Value> {
    if levels.is_empty() {
        return None;
    }
    const known: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh", "max"];
    let mut map = Map::new();
    let mut hasNonOff = false;
    let hasMax = levels.iter().any(|s| s == "max");
    for raw in levels {
        let level = if raw == "ultra" { "max" } else { raw.as_str() };
        if !known.contains(&level) {
            continue;
        }
        if level == "off" {
            map.insert("off".into(), Value::String("none".into()));
        } else {
            let mapped = if raw == "ultra" && !hasMax {
                "ultra"
            } else {
                level
            };
            map.insert(level.into(), Value::String(mapped.into()));
            hasNonOff = true;
        }
    }
    Some(if hasNonOff {
        Value::Object(map)
    } else {
        Value::Bool(false)
    })
}

pub fn toDshModelEntry(model: &DshModel, isResponses: bool) -> Value {
    let mut obj = Map::new();
    obj.insert("id".into(), json!(model.modelId));
    obj.insert("name".into(), json!(model.label));
    obj.insert("contextWindow".into(), json!(model.contextWindow));
    obj.insert("maxTokens".into(), json!(model.maxOutputTokens));
    obj.insert("input".into(), json!(["text", "image"]));
    if let Some(efforts) = toDshReasoningEfforts(&model.reasoningLevels) {
        obj.insert("reasoningEfforts".into(), efforts);
    }
    if isResponses {
        obj.insert("compat".into(), json!({ "supportsStrictMode": true }));
    }
    Value::Object(obj)
}

pub fn buildRuntimePatchYaml(
    models: &[DshModel],
    hasIdentity: bool,
    siteId: Tenant,
    bridgePort: u16,
    mcpPort: u16,
    mcpKey: &str,
) -> Result<String, String> {
    let defaultProvider = models.first().map_or("coda", DshModel::dshProvider);
    let defaultModel = models
        .first()
        .map_or("unavailable", |m| m.modelId.as_str());
    let mut injected = vec![
        json!({ "id": "credentials", "config": { "watch": false } }),
        json!({ "id": "config-editor", "disabled": true }),
        json!({ "id": "settings", "disabled": true }),
        json!({ "id": "settings-controller", "disabled": true }),
        json!({ "id": "llm-deepseek", "disabled": true }),
        json!({ "id": "llm-deepseek-account", "disabled": true }),
        json!({ "id": "deepseek-account", "disabled": true }),
        json!({ "id": "account-controller", "disabled": true }),
        json!({ "id": "ui-settings-account", "disabled": true }),
        json!({ "id": "ui-settings-models", "disabled": true }),
        json!({ "id": "web-search-deepseek", "disabled": true }),
        json!({ "id": "session-title-llm", "disabled": true }),
        json!({
            "id": "agent-default-model",
            "config": {
                "provider": defaultProvider,
                "model": defaultModel,
            }
        }),
        json!({
            "insert": [{
                "id": "codaMcp",
                "name": "@deepseek-ai/dsh-mcp-client",
                "config": {
                    "serverName": "coda",
                    "transport": "streamable-http",
                    "url": format!("http://127.0.0.1:{mcpPort}/mcp"),
                    "headers": {
                        "Authorization": format!("Bearer {mcpKey}"),
                    },
                    "toolCallTimeoutMs": 7200000,
                    "failOnStartupError": false,
                }
            }]
        }),
    ];

    let mut providers = Map::new();
    if !models.is_empty() {
        let completions: Vec<Value> = models
            .iter()
            .filter(|m| m.protocol != "openai-responses")
            .map(|m| toDshModelEntry(m, false))
            .collect();
        let responses: Vec<Value> = models
            .iter()
            .filter(|m| m.protocol == "openai-responses")
            .map(|m| toDshModelEntry(m, true))
            .collect();
        let baseLabel = if hasIdentity {
            format!("Coda Bot · {}", tenantLabel(siteId))
        } else {
            "Coda Bot · 离线供应商".to_owned()
        };
        if !completions.is_empty() {
            providers.insert(
                "coda".into(),
                json!({
                    "displayName": baseLabel,
                    "apiKeyEnv": "CODA_DSH_BRIDGE_KEY",
                    "api": "openai-completions",
                    "baseURL": format!("http://127.0.0.1:{bridgePort}/v1"),
                    "retryPolicy": { "mode": "normal", "maxRetries": 0 },
                    "compat": {
                        "supportsStore": false,
                        "supportsDeveloperRole": true,
                        "supportsReasoningEffort": false,
                        "supportsUsageInStreaming": true,
                        "supportsFinishReason": true,
                        "maxTokensField": "max_tokens",
                        "requiresToolResultName": false,
                        "requiresAssistantAfterToolResult": false,
                        "requiresThinkingAsText": false,
                        "requiresReasoningContentOnAssistantMessages": false,
                        "supportsStrictMode": true,
                    },
                    "models": completions,
                }),
            );
        }
        if !responses.is_empty() {
            providers.insert(
                "coda-responses".into(),
                json!({
                    "displayName": format!("{baseLabel} · Responses"),
                    "apiKeyEnv": "CODA_DSH_BRIDGE_KEY",
                    "api": "openai-responses",
                    "baseURL": format!("http://127.0.0.1:{bridgePort}/v1"),
                    "retryPolicy": { "mode": "normal", "maxRetries": 0 },
                    "compat": {
                        "supportsDeveloperRole": true,
                        "supportsMaxOutputTokens": true,
                        "supportsStrictMode": true,
                        "supportsLongCacheRetention": false,
                    },
                    "models": responses,
                }),
            );
        }
    }
    injected.push(json!({ "id": "llm-pi-ai", "config": { "providers": providers } }));
    serde_yaml_ng::to_string(&Value::Array(injected))
        .map_err(|e| format!("无法生成 DSH 运行时补丁：{e}"))
}

static noFallbackPattern: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:context_length|maximum\s+context|too\s+many\s+tokens|content_policy|safety)\b")
        .expect("static regex")
});
static fallbackMessagePattern: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:responses?|chat/completions|v1/chat|v1/responses|unsupported[_\s-]*(?:endpoint|protocol|api|parameter)|only\s+support(?:ed|s)?\s+(?:in|on|by)|unknown\s+(?:field|parameter)|unrecognized\s+request\s+argument|messages\s+is\s+required|input\s+is\s+required)\b")
        .expect("static regex")
});

pub fn isBridgeFallbackEligible(
    status: u16,
    rawBody: &str,
    noChargeHeader: bool,
    viaGateway: bool,
) -> bool {
    let mut code = String::new();
    let mut message = String::new();
    let mut noCharge = noChargeHeader;
    if let Ok(parsed) = serde_json::from_str::<Value>(rawBody) {
        let errObj = parsed.get("error").and_then(Value::as_object);
        if let Some(c) = errObj
            .and_then(|o| o.get("code"))
            .or_else(|| parsed.get("code"))
            .and_then(Value::as_str)
        {
            code = c.trim().to_ascii_lowercase();
        }
        if let Some(m) = errObj
            .and_then(|o| o.get("message"))
            .or_else(|| parsed.get("message"))
            .and_then(Value::as_str)
        {
            message = m.to_owned();
        }
        if errObj
            .and_then(|o| o.get("no_charge"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            noCharge = true;
        }
    }
    if viaGateway {
        if code == "endpoint_not_supported" && noCharge {
            return true;
        }
        if status == 404 && code == "not_found" {
            return true;
        }
        return false;
    }
    if matches!(status, 404 | 405 | 501) {
        return true;
    }
    if !matches!(status, 400 | 422) {
        return false;
    }
    if matches!(code.as_str(), "endpoint_not_supported" | "unsupported_endpoint") {
        return true;
    }
    let combined = format!("{code} {message}");
    if noFallbackPattern.is_match(&combined) {
        return false;
    }
    fallbackMessagePattern.is_match(&message)
}

pub fn extractTextFromBlocks(blocks: Option<&Value>) -> String {
    let Some(arr) = blocks.and_then(Value::as_array) else {
        return String::new();
    };
    let mut parts = Vec::new();
    for block in arr {
        let Some(obj) = block.as_object() else {
            continue;
        };
        match obj.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(t) = obj.get("text").and_then(Value::as_str)
                    && !t.trim().is_empty()
                {
                    parts.push(t.to_owned());
                }
            }
            Some("file") => {
                if let Some(name) = obj
                    .get("attachment")
                    .and_then(Value::as_object)
                    .and_then(|a| a.get("name"))
                    .and_then(Value::as_str)
                {
                    parts.push(format!("[文件: {name}]"));
                }
            }
            Some("image") => parts.push("[图片]".to_owned()),
            _ => {}
        }
    }
    parts.join("\n")
}

fn ensureAttemptBlock<'a>(
    attempt: &'a mut ActiveAttemptState,
    index: i64,
    defaultKind: &'static str,
) -> &'a mut AttemptBlock {
    attempt.blocks.entry(index).or_insert_with(|| {
        attempt.order.push(index);
        AttemptBlock {
            kind: defaultKind,
            text: String::new(),
            id: None,
            name: None,
            args: String::new(),
        }
    })
}

pub fn applyStreamChunkToAttempt(attempt: &mut ActiveAttemptState, rawChunk: &Value) {
    let Some(obj) = rawChunk.as_object() else {
        return;
    };
    let index = obj.get("index").and_then(Value::as_i64).unwrap_or(0);
    match obj.get("type").and_then(Value::as_str) {
        Some("block-start") => {
            let kind = match obj.get("blockType").and_then(Value::as_str) {
                Some("reasoning") => "reasoning",
                Some("tool-call") => "tool-call",
                _ => "text",
            };
            let _ = ensureAttemptBlock(attempt, index, kind);
        }
        Some("text-delta") => {
            if let Some(text) = obj.get("text").and_then(Value::as_str) {
                let block = ensureAttemptBlock(attempt, index, "text");
                block.kind = "text";
                block.text.push_str(text);
            }
        }
        Some("reasoning-delta") => {
            if let Some(text) = obj.get("text").and_then(Value::as_str) {
                let block = ensureAttemptBlock(attempt, index, "reasoning");
                block.kind = "reasoning";
                block.text.push_str(text);
            }
        }
        Some("tool-call-delta") => {
            let block = ensureAttemptBlock(attempt, index, "tool-call");
            block.kind = "tool-call";
            if let Some(id) = obj.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                block.id = Some(id.to_owned());
            }
            if let Some(name) = obj
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                block.name = Some(name.to_owned());
            }
            if let Some(delta) = obj.get("argumentsDelta").and_then(Value::as_str) {
                block.args.push_str(delta);
            }
        }
        Some("block-end") => {
            if let Some(b) = obj.get("block").and_then(Value::as_object) {
                match b.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(text) = b.get("text").and_then(Value::as_str) {
                            let block = ensureAttemptBlock(attempt, index, "text");
                            block.kind = "text";
                            block.text = text.to_owned();
                        }
                    }
                    Some("reasoning") => {
                        if let Some(text) = b.get("text").and_then(Value::as_str) {
                            let block = ensureAttemptBlock(attempt, index, "reasoning");
                            block.kind = "reasoning";
                            block.text = text.to_owned();
                        }
                    }
                    Some("tool-call") => {
                        let block = ensureAttemptBlock(attempt, index, "tool-call");
                        block.kind = "tool-call";
                        if let Some(id) = b.get("id").and_then(Value::as_str) {
                            block.id = Some(id.to_owned());
                        }
                        if let Some(name) = b.get("name").and_then(Value::as_str) {
                            block.name = Some(name.to_owned());
                        }
                        if let Some(args) = b.get("arguments").and_then(Value::as_str) {
                            block.args = args.to_owned();
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

pub fn hydrateAttemptFromCompactStream(attemptData: &Value) -> Option<ActiveAttemptState> {
    let obj = attemptData.as_object()?;
    let attemptId = obj.get("attemptId")?.as_str()?.to_owned();
    let mut state = ActiveAttemptState {
        attemptId,
        turn: obj.get("turn").and_then(Value::as_i64).unwrap_or(0),
        blocks: HashMap::new(),
        order: Vec::new(),
    };
    if let Some(stream) = obj.get("stream").and_then(Value::as_array) {
        for record in stream {
            let Some(rec) = record.as_object() else {
                continue;
            };
            let idx = rec.get("index").and_then(Value::as_i64).unwrap_or(0);
            match rec.get("type").and_then(Value::as_str) {
                Some("text-chunks") => {
                    if let Some(texts) = rec.get("texts").and_then(Value::as_array) {
                        let joined: String = texts.iter().filter_map(Value::as_str).collect();
                        applyStreamChunkToAttempt(
                            &mut state,
                            &json!({ "type": "text-delta", "index": idx, "text": joined }),
                        );
                    }
                }
                Some("reasoning-chunks") => {
                    if let Some(texts) = rec.get("texts").and_then(Value::as_array) {
                        let joined: String = texts.iter().filter_map(Value::as_str).collect();
                        applyStreamChunkToAttempt(
                            &mut state,
                            &json!({ "type": "reasoning-delta", "index": idx, "text": joined }),
                        );
                    }
                }
                Some("tool-call-chunks") => {
                    let args: String = rec
                        .get("args")
                        .and_then(Value::as_array)
                        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                        .unwrap_or_default();
                    applyStreamChunkToAttempt(
                        &mut state,
                        &json!({
                            "type": "tool-call-delta",
                            "index": idx,
                            "id": rec.get("id").cloned().unwrap_or(Value::Null),
                            "name": rec.get("name").cloned().unwrap_or(Value::Null),
                            "argumentsDelta": args,
                        }),
                    );
                }
                Some("chunk") => {
                    if let Some(chunk) = rec.get("chunk") {
                        applyStreamChunkToAttempt(&mut state, chunk);
                    }
                }
                _ => {}
            }
        }
    }
    Some(state)
}

#[derive(Clone)]
struct MsgStep {
    value: Value,
}

#[derive(Clone)]
struct MsgBuilder {
    id: String,
    role: &'static str,
    turn: Option<i64>,
    time: i64,
    content: String,
    model: Option<String>,
    provider: Option<String>,
    streaming: bool,
    interrupted: bool,
    error: Option<String>,
    inputTokens: i64,
    outputTokens: i64,
    hasUsage: bool,
    steps: Vec<MsgStep>,
}

impl MsgBuilder {
    fn toValue(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("id".into(), json!(self.id));
        obj.insert("role".into(), json!(self.role));
        if let Some(turn) = self.turn {
            obj.insert("turn".into(), json!(turn));
        }
        obj.insert("time".into(), json!(self.time));
        obj.insert("content".into(), json!(self.content));
        if let Some(ref m) = self.model {
            obj.insert("model".into(), json!(m));
        }
        if let Some(ref p) = self.provider {
            obj.insert("provider".into(), json!(p));
        }
        if self.streaming {
            obj.insert("streaming".into(), json!(true));
        }
        if self.interrupted {
            obj.insert("interrupted".into(), json!(true));
        }
        if let Some(ref e) = self.error {
            obj.insert("error".into(), json!(e));
        }
        if self.hasUsage {
            obj.insert(
                "usage".into(),
                json!({ "inputTokens": self.inputTokens, "outputTokens": self.outputTokens }),
            );
        }
        if self.role == "assistant" {
            obj.insert(
                "steps".into(),
                Value::Array(self.steps.iter().map(|s| s.value.clone()).collect()),
            );
        }
        Value::Object(obj)
    }
}

pub fn buildConversationView(
    followed: &FollowedSessionState,
    summary: Option<&SessionSummaryItem>,
) -> Value {
    let mut messages: Vec<MsgBuilder> = Vec::new();
    let mut assistantByTurn: HashMap<i64, usize> = HashMap::new();
    let mut toolStepIndex: HashMap<String, (usize, usize)> = HashMap::new();
    let mut fallbackTitle = String::new();

    let ensureAssistantTurn = |messages: &mut Vec<MsgBuilder>,
                               assistantByTurn: &mut HashMap<i64, usize>,
                               turn: i64,
                               time: i64|
     -> usize {
        if let Some(&idx) = assistantByTurn.get(&turn) {
            return idx;
        }
        let idx = messages.len();
        messages.push(MsgBuilder {
            id: format!("turn-{turn}"),
            role: "assistant",
            turn: Some(turn),
            time,
            content: String::new(),
            model: None,
            provider: None,
            streaming: false,
            interrupted: false,
            error: None,
            inputTokens: 0,
            outputTokens: 0,
            hasUsage: false,
            steps: Vec::new(),
        });
        assistantByTurn.insert(turn, idx);
        idx
    };

    for event in &followed.records {
        let Some(evObj) = event.as_object() else {
            continue;
        };
        let evType = evObj.get("type").and_then(Value::as_str).unwrap_or("");
        let seq = evObj.get("seq").and_then(Value::as_i64).unwrap_or(0);
        let time = evObj
            .get("time")
            .and_then(Value::as_i64)
            .unwrap_or_else(nowMillis);
        let Some(data) = evObj.get("data").and_then(Value::as_object) else {
            continue;
        };
        match evType {
            "user/message" => {
                let source = data.get("source").and_then(Value::as_object);
                if source.and_then(|s| s.get("kind")).and_then(Value::as_str) != Some("user")
                    || source
                        .and_then(|s| s.get("form"))
                        .is_some_and(|v| !v.is_null() && v != &Value::Bool(false))
                {
                    continue;
                }
                let text = extractTextFromBlocks(data.get("content"));
                if text.trim().is_empty() {
                    continue;
                }
                if fallbackTitle.is_empty() {
                    fallbackTitle = text.trim().chars().take(48).collect();
                }
                let id = data
                    .get("id")
                    .and_then(Value::as_str)
                    .map_or_else(|| format!("user-{seq}"), str::to_owned);
                messages.push(MsgBuilder {
                    id,
                    role: "user",
                    turn: None,
                    time,
                    content: text,
                    model: None,
                    provider: None,
                    streaming: false,
                    interrupted: false,
                    error: None,
                    inputTokens: 0,
                    outputTokens: 0,
                    hasUsage: false,
                    steps: Vec::new(),
                });
            }
            "assistant/message" => {
                let turn = data.get("turn").and_then(Value::as_i64).unwrap_or(0);
                let msgIdx = ensureAssistantTurn(&mut messages, &mut assistantByTurn, turn, time);
                let msg = &mut messages[msgIdx];
                let messageObj = data.get("message").and_then(Value::as_object);
                if let Some(src) = messageObj
                    .and_then(|m| m.get("source"))
                    .and_then(Value::as_object)
                {
                    if let Some(m) = src.get("model").and_then(Value::as_str) {
                        msg.model = Some(m.to_owned());
                    }
                    if let Some(p) = src.get("provider").and_then(Value::as_str) {
                        msg.provider = Some(p.to_owned());
                    }
                }
                if let Some(usage) = data.get("usage").and_then(Value::as_object) {
                    let inTok = usage.get("inputTokens").and_then(Value::as_i64).unwrap_or(0)
                        + usage
                            .get("cacheReadTokens")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                    let outTok = usage
                        .get("outputTokens")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    msg.inputTokens += inTok;
                    msg.outputTokens += outTok;
                    msg.hasUsage = true;
                }
                if data.get("interrupted").and_then(Value::as_bool) == Some(true) {
                    msg.interrupted = true;
                }
                if let Some(blocks) = messageObj
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array)
                {
                    for (i, block) in blocks.iter().enumerate() {
                        let Some(bObj) = block.as_object() else {
                            continue;
                        };
                        match bObj.get("type").and_then(Value::as_str) {
                            Some("reasoning") => {
                                if let Some(t) = bObj.get("text").and_then(Value::as_str)
                                    && !t.trim().is_empty()
                                {
                                    msg.steps.push(MsgStep {
                                        value: json!({
                                            "id": format!("reasoning-{seq}-{i}"),
                                            "type": "thinking",
                                            "content": t,
                                        }),
                                    });
                                }
                            }
                            Some("text") => {
                                if let Some(t) = bObj.get("text").and_then(Value::as_str)
                                    && !t.trim().is_empty()
                                {
                                    msg.steps.push(MsgStep {
                                        value: json!({
                                            "id": format!("text-{seq}-{i}"),
                                            "type": "text",
                                            "content": t,
                                        }),
                                    });
                                    if !msg.content.is_empty() {
                                        msg.content.push_str("\n\n");
                                    }
                                    msg.content.push_str(t);
                                }
                            }
                            Some("tool-call") => {
                                if let Some(callId) = bObj.get("id").and_then(Value::as_str)
                                    && !toolStepIndex.contains_key(callId)
                                {
                                    let stepIdx = msg.steps.len();
                                    msg.steps.push(MsgStep {
                                        value: json!({
                                            "id": format!("tool-{callId}"),
                                            "type": "tool",
                                            "callId": callId,
                                            "name": bObj.get("name").and_then(Value::as_str).unwrap_or("tool"),
                                            "args": bObj.get("arguments").and_then(Value::as_str).unwrap_or(""),
                                            "status": "running",
                                        }),
                                    });
                                    toolStepIndex.insert(callId.to_owned(), (msgIdx, stepIdx));
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            "tool/call" => {
                let Some(callId) = data.get("callId").and_then(Value::as_str) else {
                    continue;
                };
                let turn = data.get("turn").and_then(Value::as_i64).unwrap_or(0);
                let msgIdx = ensureAssistantTurn(&mut messages, &mut assistantByTurn, turn, time);
                if let Some(&(mIdx, sIdx)) = toolStepIndex.get(callId) {
                    if let Some(obj) = messages[mIdx].steps[sIdx].value.as_object_mut() {
                        if let Some(name) = data.get("name").and_then(Value::as_str) {
                            obj.insert("name".into(), json!(name));
                        }
                        if let Some(args) = data.get("arguments").and_then(Value::as_str) {
                            obj.insert("args".into(), json!(args));
                        }
                    }
                } else {
                    let msg = &mut messages[msgIdx];
                    let stepIdx = msg.steps.len();
                    msg.steps.push(MsgStep {
                        value: json!({
                            "id": format!("tool-{callId}"),
                            "type": "tool",
                            "callId": callId,
                            "name": data.get("name").and_then(Value::as_str).unwrap_or("tool"),
                            "args": data.get("arguments").and_then(Value::as_str).unwrap_or(""),
                            "status": "running",
                        }),
                    });
                    toolStepIndex.insert(callId.to_owned(), (msgIdx, stepIdx));
                }
            }
            "tool/result" => {
                let messageObj = data.get("message").and_then(Value::as_object);
                let callId = messageObj
                    .and_then(|m| {
                        m.get("toolCallId").and_then(Value::as_str).or_else(|| {
                            m.get("source")
                                .and_then(Value::as_object)
                                .and_then(|s| s.get("callId"))
                                .and_then(Value::as_str)
                        })
                    });
                let Some(callId) = callId else {
                    continue;
                };
                let turn = data.get("turn").and_then(Value::as_i64).unwrap_or(0);
                let msgIdx = ensureAssistantTurn(&mut messages, &mut assistantByTurn, turn, time);
                let (mIdx, sIdx) = if let Some(&pair) = toolStepIndex.get(callId) {
                    pair
                } else {
                    let msg = &mut messages[msgIdx];
                    let stepIdx = msg.steps.len();
                    msg.steps.push(MsgStep {
                        value: json!({
                            "id": format!("tool-{callId}"),
                            "type": "tool",
                            "callId": callId,
                            "name": "tool",
                            "args": "",
                            "status": "completed",
                        }),
                    });
                    toolStepIndex.insert(callId.to_owned(), (msgIdx, stepIdx));
                    (msgIdx, stepIdx)
                };
                let isErr = messageObj
                    .and_then(|m| m.get("isError"))
                    .and_then(Value::as_bool)
                    == Some(true)
                    || data
                        .get("error")
                        .is_some_and(|e| !e.is_null() && e != &Value::Bool(false));
                let resultText = extractTextFromBlocks(messageObj.and_then(|m| m.get("content")));
                let errReason = data
                    .get("error")
                    .and_then(Value::as_object)
                    .and_then(|e| {
                        e.get("reason")
                            .and_then(Value::as_str)
                            .or_else(|| e.get("code").and_then(Value::as_str))
                    })
                    .unwrap_or("");
                let finalResult = if resultText.is_empty() {
                    errReason.to_owned()
                } else {
                    resultText
                };
                if let Some(obj) = messages[mIdx].steps[sIdx].value.as_object_mut() {
                    obj.insert("isError".into(), json!(isErr));
                    obj.insert("status".into(), json!(if isErr { "error" } else { "completed" }));
                    obj.insert("result".into(), json!(finalResult));
                }
            }
            "turn/end" => {
                let turn = data.get("turn").and_then(Value::as_i64).unwrap_or(0);
                if let Some(reason) = data.get("reason").and_then(Value::as_object) {
                    match reason.get("kind").and_then(Value::as_str) {
                        Some("error") => {
                            let msgIdx =
                                ensureAssistantTurn(&mut messages, &mut assistantByTurn, turn, time);
                            let errMsg = reason
                                .get("error")
                                .and_then(Value::as_object)
                                .and_then(|e| e.get("message"))
                                .and_then(Value::as_str)
                                .unwrap_or("对话执行异常");
                            messages[msgIdx].error = Some(errMsg.to_owned());
                        }
                        Some("aborted") => {
                            if let Some(&msgIdx) = assistantByTurn.get(&turn) {
                                messages[msgIdx].interrupted = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    if let Some(attempt) = &followed.activeAttempt {
        let msgIdx =
            ensureAssistantTurn(&mut messages, &mut assistantByTurn, attempt.turn, nowMillis());
        let msg = &mut messages[msgIdx];
        msg.streaming = true;
        for &idx in &attempt.order {
            let Some(block) = attempt.blocks.get(&idx) else {
                continue;
            };
            match block.kind {
                "reasoning" if !block.text.is_empty() => {
                    msg.steps.push(MsgStep {
                        value: json!({
                            "id": format!("live-reasoning-{}-{idx}", attempt.attemptId),
                            "type": "thinking",
                            "content": block.text,
                            "streaming": true,
                        }),
                    });
                }
                "tool-call" => {
                    msg.steps.push(MsgStep {
                        value: json!({
                            "id": format!("live-tool-{}-{idx}", attempt.attemptId),
                            "type": "tool",
                            "callId": block.id.as_deref().unwrap_or(&format!("live-{idx}")),
                            "name": block.name.as_deref().unwrap_or("tool"),
                            "args": block.args,
                            "status": "running",
                        }),
                    });
                }
                "text" if !block.text.is_empty() => {
                    msg.steps.push(MsgStep {
                        value: json!({
                            "id": format!("live-text-{}-{idx}", attempt.attemptId),
                            "type": "text",
                            "content": block.text,
                            "streaming": true,
                        }),
                    });
                    if !msg.content.is_empty() {
                        msg.content.push_str("\n\n");
                    }
                    msg.content.push_str(&block.text);
                }
                _ => {}
            }
        }
    }

    let rawTitle = followed
        .projections
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let resolvedTitle = rawTitle
        .or_else(|| {
            summary
                .map(|s| s.title.as_str())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| (!fallbackTitle.is_empty()).then_some(fallbackTitle.as_str()))
        .unwrap_or("新对话");

    let running = summary.is_some_and(|s| s.running) || followed.activeAttempt.is_some();
    if running
        && let Some(last) = messages.last_mut()
        && last.role == "assistant"
    {
        last.streaming = true;
    }

    let cwd = followed
        .header
        .as_ref()
        .and_then(|h| h.get("cwd"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| summary.and_then(|s| s.cwd.as_deref()))
        .unwrap_or("");
    let modelSelection = followed
        .projections
        .get("modelSelection")
        .and_then(Value::as_object)
        .and_then(|m| {
            m.get("next")
                .filter(|v| !v.is_null())
                .or_else(|| m.get("lastUsed").filter(|v| !v.is_null()))
                .cloned()
        })
        .unwrap_or(Value::Null);
    let tokenUsage = followed
        .projections
        .get("tokenUsage")
        .cloned()
        .unwrap_or(Value::Null);
    let todos = followed
        .projections
        .get("todos")
        .cloned()
        .unwrap_or(Value::Null);

    json!({
        "sessionId": followed.sessionId,
        "title": resolvedTitle,
        "cwd": cwd,
        "running": running,
        "error": summary.and_then(|s| s.error.as_deref()).unwrap_or(""),
        "modelSelection": modelSelection,
        "tokenUsage": tokenUsage,
        "todos": todos,
        "messages": messages.iter().map(MsgBuilder::toValue).collect::<Vec<_>>(),
    })
}

/// 合并 DSH 返回的模型目录与宿主可用模型元数据，只保留 `coda` 分组。
pub fn buildEffectiveModelCatalog(
    models: &[DshModel],
    hasIdentity: bool,
    siteId: Tenant,
    modelCatalogCache: Option<&Value>,
) -> Value {
    if models.is_empty() {
        return json!({ "default": null, "groups": [] });
    }
    let groupName = if hasIdentity {
        format!("Coda Bot · {}", tenantLabel(siteId))
    } else {
        "Coda Bot · 离线供应商".to_owned()
    };
    let codaModels: Vec<Value> = models
        .iter()
        .map(|m| {
            let mut obj = Map::new();
            obj.insert("id".into(), json!(m.modelId));
            obj.insert("name".into(), json!(m.label));
            if let Some(cat) = m.displayCategory() {
                obj.insert("category".into(), json!(cat));
            }
            if let Some(ord) = m.categoryOrder {
                obj.insert("categoryOrder".into(), json!(ord));
            }
            Value::Object(obj)
        })
        .collect();
    let metaById: HashMap<&str, &DshModel> =
        models.iter().map(|m| (m.modelId.as_str(), m)).collect();
    let mut seen = HashSet::new();
    let mut merged: Vec<Value> = Vec::new();
    if let Some(groups) = modelCatalogCache
        .and_then(|c| c.get("groups"))
        .and_then(Value::as_array)
    {
        for group in groups {
            let Some(gid) = group.get("id").and_then(Value::as_str) else {
                continue;
            };
            if !isCodaProvider(gid) {
                continue;
            }
            let Some(items) = group.get("models").and_then(Value::as_array) else {
                continue;
            };
            for item in items {
                let Some(id) = item.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let Some(meta) = metaById.get(id) else {
                    continue;
                };
                if !seen.insert(id.to_owned()) {
                    continue;
                }
                let mut cloned = item.clone();
                if let Some(obj) = cloned.as_object_mut() {
                    if let Some(cat) = meta.displayCategory() {
                        obj.insert("category".into(), json!(cat));
                    }
                    if let Some(ord) = meta.categoryOrder {
                        obj.insert("categoryOrder".into(), json!(ord));
                    }
                }
                merged.push(cloned);
            }
        }
    }
    let finalModels = if merged.is_empty() {
        codaModels
    } else {
        for item in codaModels {
            if let Some(id) = item.get("id").and_then(Value::as_str)
                && !seen.contains(id)
            {
                merged.push(item);
            }
        }
        merged
    };
    let mut out = modelCatalogCache
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    out.insert(
        "default".into(),
        json!({ "provider": "coda", "model": models[0].modelId }),
    );
    out.insert(
        "groups".into(),
        json!([{ "id": "coda", "name": groupName, "models": finalModels }]),
    );
    Value::Object(out)
}


