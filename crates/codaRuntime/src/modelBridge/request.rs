//! dsh 的 `GenerateOptions` 子集 → Coda 内核 `ModelRequest`（立项 harnessDshDesign §5.6）。
//! 解析按 `serde_json::Value` 宽容进行：不认识的角色、块类型一律略过，不让一个新字段拖垮整个请求。

use super::failure::Failure;
use crate::model::BoundModel;
use coda_contracts::RunOptionsThinkingLevel;
use coda_core::model::ModelProtocol;
use coda_kernel::embedded::{
    Block, Content, Message, ModelRequest, ModelSettings, RequestPurpose, ToolCall, ToolDefinition, ToolResult,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

/// 插件序列化的请求体（图片已内联成 `{ type: "image", mediaType, data }`）。
#[derive(Deserialize)]
pub(super) struct Wire {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub reasoningEffort: Option<String>,
    #[serde(default)]
    pub maxTokens: Option<u64>,
    pub messages: Vec<Value>,
    #[serde(default)]
    pub tools: Vec<Value>,
    #[serde(default)]
    pub sessionId: Option<String>,
}

const imageOmitted: &str = "[图片未随请求发送：当前模型不支持图片输入，或图片数据缺失]";
const toolInterrupted: &str = "（这次工具调用没有返回结果）";

fn text(block: &Value) -> Option<&str> {
    block["text"].as_str().filter(|text| !text.trim().is_empty())
}

/// 用户消息与工具结果的内容块。图片在模型不支持图片时换成说明文字（历史里可能留着上一个模型的图片）。
fn content(blocks: &Value, vision: bool) -> Vec<Content> {
    if let Some(plain) = blocks.as_str() {
        return vec![Content::Text { text: plain.to_owned() }];
    }
    blocks
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| match block["type"].as_str()? {
            "text" => text(block).map(|text| Content::Text { text: text.to_owned() }),
            "image" => Some(match (vision, block["mediaType"].as_str(), block["data"].as_str()) {
                (true, Some(mime), Some(data)) => Content::Image { mime_type: mime.to_owned(), data: data.to_owned() },
                _ => Content::Text { text: imageOmitted.to_owned() },
            }),
            _ => None,
        })
        .collect()
}

fn toolArgs(raw: &str) -> Map<String, Value> {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// Anthropic 要求工具调用 ID 匹配 `[A-Za-z0-9_-]{1,64}`；别家路由留下的 ID（如含 `|`）换成合规形式。
/// 只在目标是 Anthropic 协议时改写：Responses 的 `call|item` 形式要原样保留，签名思考块也按原 ID 找。
fn wireId(id: &str, anthropic: bool) -> String {
    let valid = !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !anthropic || valid {
        return id.to_owned();
    }
    id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).take(64).collect()
}

/// 助手消息：`text` / `reasoning` / `tool-call`。没有可用块的消息返回 `None`。
fn assistant(message: &Value, anthropic: bool, names: &mut HashMap<String, String>) -> Option<Message> {
    let mut blocks = Vec::new();
    for block in message["content"].as_array().into_iter().flatten() {
        match block["type"].as_str() {
            Some("text") => blocks.extend(text(block).map(|text| Block::Text { text: text.to_owned() })),
            Some("reasoning") => blocks.extend(text(block).map(|text| Block::Thinking { text: text.to_owned() })),
            Some("tool-call") => {
                let (Some(id), Some(name)) = (block["id"].as_str(), block["name"].as_str()) else { continue };
                let id = wireId(id, anthropic);
                names.insert(id.clone(), name.to_owned());
                blocks.push(Block::ToolCall {
                    call: ToolCall { id, name: name.to_owned(), args: toolArgs(block["arguments"].as_str().unwrap_or("")) },
                });
            }
            _ => {}
        }
    }
    (!blocks.is_empty()).then_some(Message::Assistant { blocks })
}

fn toolResult(content: Vec<Content>, isError: bool) -> ToolResult {
    ToolResult { content, details: Value::Null, is_error: isError }
}

/// 补齐工具调用与结果的配对：没有结果的调用补一条错误结果，找不到调用的结果丢弃（切模型、压缩与中断后都可能出现），
/// 否则 OpenAI / Anthropic 都会拒绝整个请求。
fn pairUp(messages: Vec<Message>) -> Vec<Message> {
    fn flush(open: &mut Vec<(String, String)>, out: &mut Vec<Message>) {
        for (call_id, name) in open.drain(..) {
            out.push(Message::Tool { call_id, name, result: toolResult(vec![Content::Text { text: toolInterrupted.to_owned() }], true) });
        }
    }
    let mut out = Vec::with_capacity(messages.len());
    let mut open: Vec<(String, String)> = Vec::new();
    for message in messages {
        match &message {
            Message::Tool { call_id, .. } => {
                let Some(position) = open.iter().position(|(id, _)| id == call_id) else { continue };
                open.remove(position);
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

fn tools(wire: &[Value]) -> Vec<ToolDefinition> {
    let mut seen = HashSet::new();
    wire.iter()
        .filter_map(|tool| {
            let name = tool["name"].as_str().filter(|name| !name.is_empty() && seen.insert(name.to_owned()))?;
            let parameters = match &tool["parameters"] {
                Value::Object(map) => map.clone(),
                _ => Map::from_iter([("type".to_owned(), json!("object")), ("properties".to_owned(), json!({}))]),
            };
            Some(ToolDefinition {
                name: name.to_owned(),
                description: tool["description"].as_str().unwrap_or_default().to_owned(),
                parameters,
            })
        })
        .collect()
}

/// 会话 ID 要进 `x-coda-session-id` 请求头与缓存键：只接受常见安全字符，其余回退到登记号。
fn sessionKey(wire: &Wire, fallback: &str) -> String {
    wire.sessionId
        .as_deref()
        .filter(|id| !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'.')))
        .unwrap_or(fallback)
        .to_owned()
}

pub(super) fn build(wire: &Wire, bound: &BoundModel, registration: &str, runId: &str) -> Result<ModelRequest, Failure> {
    let description = bound.description();
    let anthropic = description.protocol == ModelProtocol::AnthropicMessages;
    let thinking = match wire.reasoningEffort.as_deref().map(str::trim).filter(|level| !level.is_empty()) {
        None => None,
        Some(level) => {
            let unsupported = || Failure::new(400, "UNSUPPORTED_REASONING_EFFORT", "所选模型不支持这一档思考强度，请重新选择");
            let parsed: RunOptionsThinkingLevel = level.parse().map_err(|_| unsupported())?;
            if !description.reasoningLevels.contains(&parsed) {
                return Err(unsupported());
            }
            Some(parsed.to_string())
        }
    };
    let mut system = Vec::new();
    let mut messages = Vec::new();
    let mut names = HashMap::new();
    for message in &wire.messages {
        match message["role"].as_str() {
            Some("system") => {
                system.extend(message["content"].as_array().into_iter().flatten().filter_map(text).map(str::to_owned));
            }
            Some("user") => {
                let content = content(&message["content"], description.vision);
                if !content.is_empty() {
                    messages.push(Message::User { content });
                }
            }
            Some("assistant") => messages.extend(assistant(message, anthropic, &mut names)),
            Some("tool") => {
                let Some(id) = message["toolCallId"].as_str() else { continue };
                let id = wireId(id, anthropic);
                let name = names.get(&id).cloned().unwrap_or_else(|| "tool".to_owned());
                let result = toolResult(content(&message["content"], description.vision), message["isError"] == true);
                messages.push(Message::Tool { call_id: id, name, result });
            }
            // `developer` 只带工具增删记录，路由没声明增量更新，每次请求都带完整工具表，不需要它。
            _ => {}
        }
    }
    let messages = pairUp(messages);
    if messages.is_empty() {
        return Err(Failure::invalid("请求里没有可发送的消息"));
    }
    let limit = description.maxOutputTokens;
    let maxOutput = wire.maxTokens.filter(|n| *n > 0).map_or(limit, |n| usize::try_from(n).unwrap_or(limit).min(limit));
    Ok(ModelRequest {
        purpose: RequestPurpose::Generation,
        session_id: sessionKey(wire, registration),
        run_id: Some(runId.to_owned()),
        settings: ModelSettings { thinking_level: thinking, context_window: None, max_output_tokens: Some(maxOutput) },
        model: bound.selectedModel(),
        system_prompt: system.join("\n\n"),
        messages,
        tools: tools(&wire.tools),
    })
}
