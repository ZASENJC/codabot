//! 外部内核与远程 TUI 的会话记录 → 手机会话行。快照里的工具与思考只带一行摘要，全文由 `detail` 动作按编号另取，
//! 长会话的快照不会随工具输出变大。
use super::*;
use coda_harness::acp::api::{AcpDiffBlock, AcpLiveKind, AcpMessage, AcpMessagePart, AcpSessionDetail, AcpToolCall};
use similar::{ChangeTag, TextDiff};

const briefChars: usize = 200;
const detailChars: usize = 20_000;

/// 折叠时说明这次调用针对什么的参数，与手机工具卡取的字段一致。
const subjects: [&str; 8] = ["command", "path", "file_path", "url", "query", "pattern", "keywords", "description"];

/// 各内核的状态写法不同，手机只认这四种。
pub(super) fn status(raw: &str) -> &'static str {
    match raw {
        "pending" | "in_progress" | "running" => "running",
        "failed" | "error" => "error",
        "skipped" | "cancelled" => "interrupted",
        _ => "success",
    }
}

/// 超长文字保留首尾，中间写明省略了多少。
pub(super) fn clip(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    let head = max * 2 / 3;
    let tail = max - head;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    format!("{start}\n…（省略 {} 字）…\n{end}", count - max)
}

fn brief(args: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for key in subjects {
        if let Some(text) = args[key].as_str().filter(|s| !s.is_empty()) {
            let line = text.lines().next().unwrap_or_default();
            out.insert(key.into(), json!(line.chars().take(briefChars).collect::<String>()));
            break;
        }
    }
    crate::approval::redactSecrets(&Value::Object(out))
}

fn clipArgs(value: &Value) -> Value {
    match value {
        Value::String(text) => json!(clip(text, detailChars)),
        Value::Array(items) => Value::Array(items.iter().map(clipArgs).collect()),
        Value::Object(fields) => Value::Object(fields.iter().map(|(k, v)| (k.clone(), clipArgs(v))).collect()),
        _ => value.clone(),
    }
}

/// 可展开的一行：工具调用或思考。
pub(super) fn step(row: String, call: &str, name: &str, title: &str, status: &str, args: &Value) -> Value {
    json!({"id":row,"role":"assistant","text":"","parts":[{"type":"tool","tool":{
        "id":call,"name":name,"title":title,"status":status,"args":brief(args),"detail":true}}]})
}

/// 工具全文：参数脱敏，参数与输出都限制长度。
pub(super) fn detail(args: &Value, output: Option<&str>, diff: Option<String>) -> Value {
    let mut out = json!({});
    if !args.is_null() && args.as_object().is_none_or(|o| !o.is_empty()) {
        out["args"] = clipArgs(&crate::approval::redactSecrets(args));
    }
    if let Some(text) = output.filter(|s| !s.is_empty()) {
        out["result"] = crate::approval::redactSecrets(&json!(clip(text, detailChars)));
    }
    if let Some(text) = diff.filter(|s| !s.is_empty()) {
        out["diff"] = json!(clip(&text, detailChars));
    }
    out
}

pub(super) fn patch(blocks: &[AcpDiffBlock]) -> String {
    let mut out = String::new();
    for block in blocks {
        out.push_str(&format!("{}\n", block.path));
        let diff = TextDiff::from_lines(block.oldText.as_deref().unwrap_or_default(), &block.newText);
        for group in diff.grouped_ops(2) {
            for change in group.iter().flat_map(|op| diff.iter_changes(op)) {
                out.push(match change.tag() {
                    ChangeTag::Delete => '-',
                    ChangeTag::Insert => '+',
                    ChangeTag::Equal => ' ',
                });
                out.push_str(change.value().trim_end_matches(['\r', '\n']));
                out.push('\n');
            }
        }
    }
    out
}

/// 一条助手消息按片段顺序拆开，正文、思考与工具保持内核给出的先后。
fn split(message: &AcpMessage, active: bool, out: &mut Vec<Value>) {
    let files: Vec<_> = message.attachments.iter()
        .map(|a| json!({"name":a.name,"path":a.path,"mimeType":a.mimeType})).collect();
    let written = message.parts.iter().any(|p| matches!(p, AcpMessagePart::Text { .. }));
    if (message.role == "user" || !written) && (!message.text.is_empty() || !files.is_empty()) {
        out.push(json!({"id":message.id,"role":message.role,"text":message.text,"attachments":files}));
    }
    if message.role == "user" {
        return;
    }
    let last = message.parts.len().saturating_sub(1);
    for (index, part) in message.parts.iter().enumerate() {
        let row = format!("{}:{index}", message.id);
        match part {
            AcpMessagePart::Text { text } if !text.is_empty() => {
                out.push(json!({"id":row,"role":message.role,"text":text}));
            }
            AcpMessagePart::Thinking { text, endedAt, .. } if !text.trim().is_empty() => {
                let state = if active && index == last && endedAt.is_none() { "running" } else { "success" };
                out.push(step(row.clone(), &format!("thinking:{row}"), "thinking", "思考", state, &Value::Null));
            }
            AcpMessagePart::Tool { tool } => {
                out.push(step(row, &tool.toolCallId, &tool.name, &tool.title, status(&tool.status), &tool.args));
            }
            AcpMessagePart::ResourceLink { link } => {
                out.push(json!({"id":row,"role":message.role,"text":format!("[{}]({})", link.title.as_deref().unwrap_or(&link.name), link.uri)}));
            }
            _ => {}
        }
    }
}

pub(super) fn acp(detail: &AcpSessionDetail) -> Vec<Value> {
    let mut out = vec![];
    let last = detail.messages.len().saturating_sub(1);
    for (index, message) in detail.messages.iter().enumerate() {
        split(message, detail.running && index == last, &mut out);
    }
    if let Some(live) = &detail.live {
        for block in &live.blocks {
            let key = format!("{}:{}", live.attempt, block.block);
            match block.kind {
                AcpLiveKind::Text if !block.text.is_empty() => {
                    out.push(json!({"id":key,"role":"assistant","text":block.text}));
                }
                AcpLiveKind::Thinking if !block.text.trim().is_empty() => {
                    out.push(step(key.clone(), &format!("thinking:{key}"), "thinking", "思考", "running", &Value::Null));
                }
                AcpLiveKind::Tool => {
                    let name = block.toolName.as_deref().unwrap_or("tool");
                    out.push(step(key.clone(), block.toolCallId.as_deref().unwrap_or(&key), name, name, "running", &Value::Null));
                }
                _ => {}
            }
        }
    }
    out
}

fn toolDetail(tool: &AcpToolCall) -> Value {
    detail(&tool.args, tool.output.as_deref(), Some(patch(&tool.diffs)))
}

/// 按 `acp` 给出的编号取全文；实时片段还没定稿时返回已到的部分。
pub(super) fn acpDetail(session: &AcpSessionDetail, id: &str) -> Option<Value> {
    if let Some(row) = id.strip_prefix("thinking:") {
        let thought = session.messages.iter().rev().find_map(|m| {
            let index: usize = row.strip_prefix(m.id.as_str())?.strip_prefix(':')?.parse().ok()?;
            match m.parts.get(index)? {
                AcpMessagePart::Thinking { text, .. } => Some(text.as_str()),
                _ => None,
            }
        });
        let live = || session.live.as_ref().and_then(|live| {
            live.blocks.iter().find(|b| row == format!("{}:{}", live.attempt, b.block)).map(|b| b.text.as_str())
        });
        return thought.or_else(live).map(|text| json!({"thinking":clip(text, detailChars)}));
    }
    session.messages.iter().rev().flat_map(|m| &m.parts)
        .find_map(|p| match p {
            AcpMessagePart::Tool { tool } if tool.toolCallId == id => Some(toolDetail(tool)),
            _ => None,
        })
        .or_else(|| {
            let live = session.live.as_ref()?;
            live.blocks.iter()
                .find(|b| b.toolCallId.as_deref() == Some(id) || id == format!("{}:{}", live.attempt, b.block))
                .map(|b| detail(&Value::Null, Some(&b.text), None))
        })
}
