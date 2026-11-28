use super::{HistoryView, ProjectedMessage};
use serde_json::Value;
use std::collections::HashMap;

pub(super) const imageChars: u64 = 4_800;

fn utf16(text: &str) -> u64 {
    text.encode_utf16().count() as u64
}

fn stringChars(value: &Value) -> u64 {
    value.as_str().map_or(0, utf16)
}

// JS 的 Object.keys 先枚举数组索引键，余下保留插入顺序。工具参数/思考签名使用同一序列化。
fn indexKey(key: &str) -> Option<u32> {
    let index = key.parse::<u32>().ok()?;
    (index < u32::MAX && index.to_string() == key).then_some(index)
}

pub fn jsJson(value: &Value) -> String {
    fn string(out: &mut String, s: &str) {
        out.push_str(&serde_json::to_string(s).expect("字符串总能序列化"));
    }
    fn write(out: &mut String, value: &Value) {
        match value {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => {
                let n = n.as_f64().expect("有限 JSON 数字");
                out.push_str(ryu_js::Buffer::new().format_finite(n));
            }
            Value::String(s) => string(out, s),
            Value::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write(out, item);
                }
                out.push(']');
            }
            Value::Object(obj) => {
                let mut entries: Vec<_> = obj.iter().collect();
                entries.sort_by_key(|(key, _)| indexKey(key).unwrap_or(u32::MAX));
                out.push('{');
                for (i, (key, item)) in entries.into_iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    string(out, key);
                    out.push(':');
                    write(out, item);
                }
                out.push('}');
            }
        }
    }
    let mut out = String::new();
    write(&mut out, value);
    out
}

fn blocks(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// 与 Bun `historyEstimate.ts` 及内核传输相同（s6 estimate_message_tokens）：音频 1600、视频 3200、资源 128 + 路径。
fn mediaChars(block: &Value) -> Option<u64> {
    match block["type"].as_str()? {
        "audio" => Some(1_600),
        "video" => Some(3_200),
        "resource" => Some(128 + stringChars(&block["path"])),
        _ => None,
    }
}

fn textOrImages(content: &Value) -> u64 {
    if let Some(text) = content.as_str() {
        return utf16(text);
    }
    blocks(content)
        .iter()
        .map(|block| {
            if block["type"] == "text" {
                stringChars(&block["text"])
            } else {
                mediaChars(block).unwrap_or(imageChars)
            }
        })
        .sum()
}

fn messageTokens(message: &Value) -> u64 {
    let content = &message["content"];
    let chars = match message["role"].as_str() {
        Some("branchSummary" | "compactionSummary") => stringChars(&message["summary"]),
        Some("bashExecution") => stringChars(&message["command"]) + stringChars(&message["output"]),
        Some("assistant") => blocks(content)
            .iter()
            .map(|b| match b["type"].as_str() {
                Some("thinking") => stringChars(&b["thinking"]),
                Some("toolCall") => stringChars(&b["name"]) + utf16(&jsJson(&b["arguments"])),
                _ => mediaChars(b).unwrap_or_else(|| stringChars(&b["text"])),
            })
            .sum(),
        Some("system") => {
            textOrImages(content)
                + message["sections"]
                    .as_object()
                    .into_iter()
                    .flat_map(|o| o.values())
                    .map(stringChars)
                    .sum::<u64>()
                + message["toolsAdded"]
                    .as_array()
                    .map_or(0, |_| utf16(&jsJson(&message["toolsAdded"])))
        }
        _ => textOrImages(content),
    };
    chars.div_ceil(4)
}

/// 无在档 system 时，补本次真实提示与当前可调用的工具描述符。
#[derive(Clone, Copy)]
pub struct LiveSystem<'a> {
    pub prompt: &'a str,
    pub tools: &'a [Value],
}

fn systemTokens(messages: &[ProjectedMessage], live: LiveSystem<'_>) -> u64 {
    let mut parts = Vec::new();
    let mut sections = HashMap::new();
    let mut tools = HashMap::new();
    let mut hasSystem = false;
    for m in messages
        .iter()
        .map(|r| &r.message)
        .filter(|m| m["role"] == "system")
    {
        hasSystem = true;
        let content = &m["content"];
        let part = content.as_str().map(str::to_owned).unwrap_or_else(|| {
            blocks(content)
                .iter()
                .map(|b| b["text"].as_str().unwrap_or_default())
                .collect::<Vec<_>>()
                .join("\n")
        });
        if !part.is_empty() {
            parts.push(part);
        }
        for (key, value) in m["sections"].as_object().into_iter().flatten() {
            if value.is_null() {
                sections.remove(key);
            } else {
                sections.insert(key, value);
            }
        }
        for t in blocks(&m["toolsRemoved"]) {
            tools.remove(&t["name"].as_str());
        }
        for t in blocks(&m["toolsAdded"]) {
            tools.insert(t["name"].as_str(), t);
        }
    }
    // 描述符各自完整 JSON 长度的和加数组标点，与合并后的 Map 迭代顺序无关。
    let arrayChars = |n: usize, sum: u64| if n == 0 { 0 } else { sum + n as u64 + 1 };
    let chars = if hasSystem {
        utf16(&parts.join("\n\n"))
            + sections.values().map(|s| stringChars(s)).sum::<u64>()
            + arrayChars(tools.len(), tools.values().map(|v| utf16(&jsJson(v))).sum())
    } else {
        utf16(live.prompt)
            + arrayChars(
                live.tools.len(),
                live.tools.iter().map(|v| utf16(&jsJson(v))).sum(),
            )
    };
    chars.div_ceil(4)
}

pub(super) fn timestamp(entry: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(entry["timestamp"].as_str()?)
        .ok()
        .map(|t| t.timestamp_millis())
}

pub(super) fn assistantUsage(entry: &Value) -> Option<u64> {
    let m = &entry["message"];
    if entry["type"] != "message"
        || m["role"] != "assistant"
        || matches!(m["stopReason"].as_str(), Some("aborted" | "error"))
    {
        return None;
    }
    let usage = &m["usage"];
    let total = usage["totalTokens"]
        .as_u64()
        .filter(|n| *n > 0)
        .unwrap_or_else(|| {
            ["input", "output", "cacheRead", "cacheWrite"]
                .iter()
                .filter_map(|key| usage[key].as_u64())
                .sum()
        });
    (total > 0).then_some(total)
}

fn historyTokens(view: HistoryView<'_>, live: Option<LiveSystem<'_>>) -> u64 {
    let last = view
        .branch
        .iter()
        .rev()
        .take_while(|row| {
            row["type"] != "compaction" && (live.is_none() || row["type"] != "context_edit")
        })
        .find_map(|row| Some((row["id"].as_str()?, assistantUsage(row)?)));
    if let Some((id, tokens)) = last
        && let Some(index) = view
            .messages
            .iter()
            .rposition(|r| r.entryId == id && r.message["role"] == "assistant")
    {
        let time = view.messages[index].message["timestamp"].as_i64();
        let deleted = live.is_none()
            && view.branch.iter().any(|r| {
                r["type"] == "custom"
                    && matches!(
                        r["customType"].as_str(),
                        Some("codaDeletedUser" | "codaDeletedEntry")
                    )
                    && time.zip(timestamp(r)).is_some_and(|(start, t)| t >= start)
            });
        if !deleted {
            return tokens
                + view.messages[index + 1..]
                    .iter()
                    .map(|r| messageTokens(&r.message))
                    .sum::<u64>();
        }
    }
    let body: u64 = view
        .messages
        .iter()
        .map(|r| &r.message)
        .filter(|m| live.is_none() || m["role"] != "system")
        .map(messageTokens)
        .sum();
    body + live.map_or(0, |l| systemTokens(view.messages, l))
}

pub fn contextTokens(view: HistoryView<'_>) -> u64 {
    historyTokens(view, None)
}

pub fn compactTokensBefore(view: HistoryView<'_>, live: LiveSystem<'_>) -> u64 {
    historyTokens(view, Some(live))
}
