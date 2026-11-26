use super::{Result, invalid};
use serde_json::{Map, Value, json};

fn spread(value: &Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}
fn copy(src: &Value, key: &str, target: &mut Map<String, Value>, to: &str) {
    if let Some(value) = src.get(key) {
        target.insert(to.into(), value.clone());
    }
}

fn blocks(value: &Value, audit: &Value) -> Result<Value> {
    let content = value.as_array().ok_or(invalid)?;
    if audit["stringContent"] == true {
        if content.len() != 1 || content[0]["type"] != "text" {
            return Err(invalid);
        }
        return Ok(content[0]["text"].clone());
    }
    content
        .iter()
        .enumerate()
        .map(|(index, block)| {
            let mut row = spread(&audit["blocks"][index.to_string()]);
            copy(block, "type", &mut row, "type");
            match block["type"].as_str() {
                Some("thinking") => copy(block, "text", &mut row, "thinking"),
                Some("toolCall") => {
                    copy(block, "callId", &mut row, "id");
                    copy(block, "name", &mut row, "name");
                    copy(block, "args", &mut row, "arguments");
                }
                _ => row.extend(spread(block)),
            }
            Ok(Value::Object(row))
        })
        .collect::<Result<Vec<_>>>()
        .map(Value::Array)
}

pub(super) fn header(header: &Value) -> Value {
    let mut row = json!({"type":"session", "version":3,"id":header["id"],"timestamp":header["timestamp"],"cwd":header["workspace"]});
    if let Some(parent) = header.get("parentSession") {
        row["parentSession"] = parent.clone();
    }
    row
}

// 标准字段覆盖审计字段，显式 null 与缺字段的区别保留。无损复核和宿主投影共用这一份逆映射。
pub(super) fn entry(entry: &Value) -> Result<Value> {
    let pi = &entry["metadata"]["pi"];
    let mut row = spread(&pi["entry"]);
    for key in ["type", "id", "parentId", "timestamp"] {
        copy(entry, key, &mut row, key);
    }
    let kind = entry["type"].as_str().ok_or(invalid)?;
    match kind {
        "message" | "toolResult" => {
            let mut message = spread(&pi["message"]);
            if kind == "toolResult" {
                row.insert("type".into(), "message".into());
                message.insert("role".into(), "toolResult".into());
                for (from, to) in [
                    ("callId", "toolCallId"),
                    ("name", "toolName"),
                    ("isError", "isError"),
                ] {
                    copy(entry, from, &mut message, to);
                }
            } else {
                copy(entry, "role", &mut message, "role");
            }
            message.insert("content".into(), blocks(&entry["content"], pi)?);
            row.insert("message".into(), Value::Object(message));
        }
        "model" | "usage" => {
            let model = &entry["model"];
            let id = model["modelId"].as_str().ok_or(invalid)?;
            let key = match model["customProviderId"].as_str() {
                Some(provider) => format!("custom:{provider}:{id}"),
                None => id.into(),
            };
            if kind == "model" {
                row.insert("type".into(), "model_change".into());
                row.insert("modelId".into(), key.into());
            } else {
                row.insert("model".into(), key.into());
                copy(entry, "category", &mut row, "kind");
                copy(entry, "usage", &mut row, "usage");
            }
        }
        "thinkingLevel" => {
            row.insert("type".into(), "thinking_level_change".into());
            copy(entry, "level", &mut row, "thinkingLevel");
        }
        "compaction" => {
            for key in ["summary", "tokensBefore", "firstKeptEntryId"] {
                copy(entry, key, &mut row, key);
            }
        }
        "branchSummary" => {
            row.insert("type".into(), "branch_summary".into());
            for key in ["summary", "fromId"] {
                copy(entry, key, &mut row, key);
            }
        }
        "contextEdit" => {
            row.insert("type".into(), "context_edit".into());
            copy(entry, "targetId", &mut row, "targetId");
            let replacement = if entry["replacement"].is_null() {
                Value::Null
            } else {
                let mut extra = spread(&pi["replacement"]);
                extra.insert("content".into(), blocks(&entry["replacement"], pi)?);
                Value::Object(extra)
            };
            row.insert("replacement".into(), replacement);
        }
        "label" => {
            copy(entry, "targetId", &mut row, "targetId");
            copy(entry, "label", &mut row, "label");
        }
        "sessionInfo" => {
            row.insert("type".into(), "session_info".into());
            copy(entry, "name", &mut row, "name");
        }
        "custom" => {
            copy(entry, "name", &mut row, "customType");
            copy(&entry["data"], "value", &mut row, "data");
        }
        "customMessage" => {
            let nested = matches!(
                pi["message"]["role"].as_str(),
                Some("custom" | "hookMessage")
            );
            let mut message = if nested {
                spread(&pi["message"])
            } else {
                Map::new()
            };
            copy(entry, "name", &mut message, "customType");
            copy(entry, "display", &mut message, "display");
            copy(&entry["details"], "value", &mut message, "details");
            message.insert("content".into(), blocks(&entry["content"], pi)?);
            if nested {
                row.insert("type".into(), "message".into());
                row.insert("message".into(), Value::Object(message));
            } else {
                row.insert("type".into(), "custom_message".into());
                row.extend(message);
            }
        }
        _ => return Err(invalid),
    }
    Ok(Value::Object(row))
}
