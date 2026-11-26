use super::{Result, invalid, replay};
use coda_kernel::KernelError;
use serde_json::{Map, Value, json};

type Fields = Map<String, Value>;

fn fields(value: Value) -> Result<Fields> {
    match value {
        Value::Object(row) => Ok(row),
        _ => Err(invalid),
    }
}
fn take(row: &mut Fields, key: &str) -> Result<Value> {
    row.remove(key).ok_or(invalid)
}
fn moveKey(source: &mut Fields, from: &str, target: &mut Fields, to: &str) -> Result<()> {
    target.insert(to.into(), take(source, from)?);
    Ok(())
}
fn optional(source: &mut Fields, key: &str, target: &mut Fields) {
    if let Some(value) = source.remove(key) {
        target.insert(key.into(), value);
    }
}
fn wrap(source: &mut Fields, key: &str, target: &mut Fields) {
    if let Some(value) = source.remove(key) {
        target.insert(key.into(), json!({"value":value}));
    }
}
fn extra(audit: &mut Fields, key: &str, fields: Fields) {
    if !fields.is_empty() {
        audit.insert(key.into(), Value::Object(fields));
    }
}

fn model(value: Value) -> Result<Value> {
    if !replay::name(&value) {
        return Err(invalid);
    }
    let Some(key) = value.as_str().and_then(|s| s.strip_prefix("custom:")) else {
        return Ok(json!({"modelId":value}));
    };
    let (provider, model) = key.split_once(':').ok_or(invalid)?;
    // JS 的 \s 含 BOM、排除 NEL，正则量词按 UTF-16 单元计数。
    let space = |c: char| matches!(c, '\u{0009}'..='\u{000d}' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}');
    if provider.is_empty()
        || provider.encode_utf16().count() > 64
        || model.is_empty()
        || key.contains(space)
        || model.contains(',')
    {
        return Err(invalid);
    }
    Ok(json!({"customProviderId":provider,"modelId":model}))
}

fn blocks(value: Value, audit: &mut Fields, role: &str) -> Result<Value> {
    if value.is_string() && matches!(role, "user" | "system" | "custom" | "edit") {
        audit.insert("stringContent".into(), true.into());
        return Ok(json!([{"type":"text","text":value}]));
    }
    let Value::Array(items) = value else {
        return Err(invalid);
    };
    let mut extras = Fields::new();
    let mut mapped = Vec::with_capacity(items.len());
    for (index, item) in items.into_iter().enumerate() {
        let mut src = fields(item)?;
        let kind = take(&mut src, "type")?;
        let block = match kind.as_str().ok_or(invalid)? {
            "text" => json!({"type":kind,"text":take(&mut src,"text")?}),
            "image" if matches!(role, "user" | "toolResult" | "custom" | "edit") => {
                json!({"type":kind,"data":take(&mut src,"data")?,"mimeType":take(&mut src,"mimeType")?})
            }
            "thinking" if matches!(role, "assistant" | "edit") => {
                json!({"type":kind,"text":take(&mut src,"thinking")?})
            }
            "toolCall" if matches!(role, "assistant" | "edit") => {
                json!({"type":kind,"callId":take(&mut src,"id")?,"name":take(&mut src,"name")?,"args":take(&mut src,"arguments")?})
            }
            "image" | "thinking" | "toolCall" => return Err(invalid),
            _ => return Err(KernelError("unsupported_pi_block")),
        };
        extra(&mut extras, &index.to_string(), src);
        mapped.push(block);
    }
    extra(audit, "blocks", extras);
    Ok(Value::Array(mapped))
}

pub(super) fn header(source: Value) -> Result<Value> {
    let mut row = fields(source)?;
    if row.get("type").and_then(Value::as_str) != Some("session")
        || row.get("version").and_then(Value::as_f64) != Some(3.)
        || row.keys().any(|k| {
            !matches!(
                k.as_str(),
                "type" | "version" | "id" | "timestamp" | "cwd" | "parentSession"
            )
        })
    {
        return Err(KernelError("unsupported_pi_header"));
    }
    let cwd = take(&mut row, "cwd")?;
    row.insert("workspace".into(), cwd);
    row.insert("version".into(), 2.into());
    row.insert("format".into(), "codaSession".into());
    Ok(Value::Object(row))
}

fn customMessage(
    src: &mut Fields,
    body: &mut Fields,
    audit: &mut Fields,
    content: Value,
) -> Result<()> {
    moveKey(src, "customType", body, "name")?;
    moveKey(src, "display", body, "display")?;
    body.insert("type".into(), "customMessage".into());
    body.insert("content".into(), blocks(content, audit, "custom")?);
    wrap(src, "details", body);
    Ok(())
}

fn message(value: Value, body: &mut Fields, audit: &mut Fields) -> Result<()> {
    let role = value["role"].as_str().ok_or(invalid)?.to_owned();
    if !matches!(
        role.as_str(),
        "custom" | "hookMessage" | "toolResult" | "user" | "assistant" | "system"
    ) {
        return Err(KernelError("unsupported_pi_role"));
    }
    replay::message(&role, &value)?;
    let mut src = fields(value)?;
    let content = take(&mut src, "content")?;
    if matches!(role.as_str(), "custom" | "hookMessage") {
        customMessage(&mut src, body, audit, content)?;
    } else {
        src.remove("role");
        if role == "toolResult" {
            body.insert("type".into(), role.clone().into());
            moveKey(&mut src, "toolCallId", body, "callId")?;
            moveKey(&mut src, "toolName", body, "name")?;
            moveKey(&mut src, "isError", body, "isError")?;
        } else {
            body.insert("role".into(), role.clone().into());
        }
        body.insert("content".into(), blocks(content, audit, &role)?);
    }
    extra(audit, "message", src);
    Ok(())
}

pub(super) fn entry(source: Value) -> Result<Value> {
    let kind = source["type"].as_str().ok_or(invalid)?.to_owned();
    if matches!(kind.as_str(), "compaction" | "branch_summary") {
        replay::summary(&source, kind == "compaction")?;
    }
    if matches!(kind.as_str(), "usage" | "model_change") && !replay::name(&source["provider"]) {
        return Err(invalid);
    }
    let mut src = fields(source)?;
    let mut body = Fields::new();
    let mut audit = Fields::new();
    for key in ["id", "parentId", "timestamp", "type"] {
        moveKey(&mut src, key, &mut body, key)?;
    }
    match kind.as_str() {
        "message" => message(take(&mut src, "message")?, &mut body, &mut audit)?,
        "model_change" => {
            body.insert("type".into(), "model".into());
            body.insert("model".into(), model(take(&mut src, "modelId")?)?);
        }
        "usage" => {
            let usage = take(&mut src, "usage")?;
            replay::modelUsage(&usage)?;
            body.insert("usage".into(), usage);
            body.insert("model".into(), model(take(&mut src, "model")?)?);
            moveKey(&mut src, "kind", &mut body, "category")?;
        }
        "thinking_level_change" => {
            body.insert("type".into(), "thinkingLevel".into());
            moveKey(&mut src, "thinkingLevel", &mut body, "level")?;
        }
        "compaction" => {
            for key in ["summary", "firstKeptEntryId", "tokensBefore"] {
                moveKey(&mut src, key, &mut body, key)?;
            }
        }
        "branch_summary" => {
            body.insert("type".into(), "branchSummary".into());
            for key in ["summary", "fromId"] {
                moveKey(&mut src, key, &mut body, key)?;
            }
        }
        "context_edit" => {
            body.insert("type".into(), "contextEdit".into());
            moveKey(&mut src, "targetId", &mut body, "targetId")?;
            let replacement = take(&mut src, "replacement")?;
            let content = if replacement.is_null() {
                Value::Null
            } else {
                let mut replacement = fields(replacement)?;
                let content = blocks(take(&mut replacement, "content")?, &mut audit, "edit")?;
                extra(&mut audit, "replacement", replacement);
                content
            };
            body.insert("replacement".into(), content);
        }
        "label" => {
            moveKey(&mut src, "targetId", &mut body, "targetId")?;
            optional(&mut src, "label", &mut body);
        }
        "session_info" => {
            body.insert("type".into(), "sessionInfo".into());
            optional(&mut src, "name", &mut body);
        }
        "custom" => {
            moveKey(&mut src, "customType", &mut body, "name")?;
            wrap(&mut src, "data", &mut body);
        }
        "custom_message" => {
            let content = take(&mut src, "content")?;
            customMessage(&mut src, &mut body, &mut audit, content)?;
        }
        _ => return Err(KernelError("unsupported_pi_entry")),
    }
    extra(&mut audit, "entry", src);
    if !audit.is_empty() {
        body.insert("metadata".into(), json!({"pi":audit}));
    }
    Ok(Value::Object(body))
}
