use super::{Result, invalid};
use coda_kernel::KernelError;
use serde_json::Value;

pub(super) fn name(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= 1024)
}

fn optional(value: &Value, key: &str, valid: impl FnOnce(&Value) -> bool) -> bool {
    value.get(key).is_none_or(valid)
}

fn usage(value: &Value) -> bool {
    let counts = |row: &Value| {
        ["input", "output", "cacheRead", "cacheWrite"]
            .iter()
            .all(|key| row[*key].is_number())
    };
    counts(value)
        && value["totalTokens"].is_number()
        && optional(value, "cacheWrite1h", Value::is_number)
        && optional(value, "reasoning", Value::is_number)
        && counts(&value["cost"])
        && value["cost"]["total"].is_number()
        && optional(&value["cost"], "totalFromProvider", Value::is_boolean)
}

fn array(value: &Value, valid: impl Fn(&Value) -> bool) -> bool {
    value
        .as_array()
        .is_some_and(|items| items.iter().all(valid))
}

fn system(value: &Value, saved: bool) -> Result<()> {
    let sections = |v: &Value| {
        v.as_object()
            .is_some_and(|s| s.values().all(|v| v.is_string() || v.is_null()))
    };
    let added = |v: &Value| {
        array(v, |tool| {
            name(&tool["name"]) && tool["description"].is_string() && tool["parameters"].is_object()
        })
    };
    let removed = |v: &Value| array(v, |tool| name(&tool["name"]));
    let content = &value["content"];
    let snapshot = !saved
        || (value["role"] == "system"
            && value["timestamp"].is_number()
            && (content.is_string()
                || array(content, |b| b["type"] == "text" && b["text"].is_string())));
    if value.is_object()
        && optional(value, "sections", sections)
        && optional(value, "toolsAdded", added)
        && optional(value, "toolsRemoved", removed)
        && snapshot
    {
        Ok(())
    } else {
        Err(KernelError("UNSUPPORTED_SYSTEM_HISTORY"))
    }
}

fn nestedCalls(value: &Value) -> bool {
    value["complete"].is_boolean()
        && array(&value["calls"], |call| {
            name(&call["id"])
                && name(&call["name"])
                && matches!(call["status"].as_str(), Some("ok" | "error" | "unfinished"))
                && optional(call, "arguments", Value::is_object)
                && optional(call, "argumentsBytes", Value::is_number)
                && optional(call, "durationMs", Value::is_number)
                && optional(call, "error", Value::is_string)
        })
}

pub(super) fn message(role: &str, value: &Value) -> Result<()> {
    if !value["timestamp"].is_number() {
        return Err(invalid);
    }
    match role {
        "system" => system(value, false),
        "assistant"
            if !["provider", "model", "api"]
                .iter()
                .all(|key| name(&value[*key]))
                || !optional(value, "responseModel", name)
                || !optional(value, "responseId", name)
                || !matches!(
                    value["stopReason"].as_str(),
                    Some(
                        "pending"
                            | "stop"
                            | "length"
                            | "toolUse"
                            | "error"
                            | "aborted"
                            | "deferred"
                    )
                )
                || !usage(&value["usage"]) =>
        {
            Err(invalid)
        }
        "toolResult"
            if !optional(value, "usage", usage) || !optional(value, "nestedCalls", nestedCalls) =>
        {
            Err(invalid)
        }
        _ => Ok(()),
    }
}

pub(super) fn summary(value: &Value, compaction: bool) -> Result<()> {
    if !optional(value, "usage", usage) || !optional(value, "fromHook", Value::is_boolean) {
        return Err(invalid);
    }
    if compaction && let Some(snapshot) = value.get("systemMessage") {
        system(snapshot, true)?;
    }
    Ok(())
}

pub(super) fn modelUsage(value: &Value) -> Result<()> {
    if usage(value) { Ok(()) } else { Err(invalid) }
}

// JSON Schema 的 maxLength 数的是 Unicode 码点，TS 标识符长度数的是 UTF-16 单元。
pub(super) fn entryIds(entry: &Value) -> Result<()> {
    for key in [
        "id",
        "parentId",
        "targetId",
        "fromId",
        "firstKeptEntryId",
        "level",
        "category",
        "callId",
    ] {
        if entry.get(key).is_some_and(|v| !v.is_null() && !name(v)) {
            return Err(invalid);
        }
    }
    if entry["type"] != "sessionInfo" && !optional(entry, "name", name) {
        return Err(invalid);
    }
    if let Some(model) = entry.get("model")
        && (!name(&model["modelId"]) || !optional(model, "customProviderId", name))
    {
        return Err(invalid);
    }
    for block in entry
        .get("content")
        .or_else(|| entry.get("replacement"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if block["type"] == "toolCall" && !(name(&block["callId"]) && name(&block["name"])) {
            return Err(invalid);
        }
    }
    Ok(())
}

pub(super) fn entry(entry: &Value) -> Result<()> {
    if entry["type"] == "custom" && entry["name"] == "codaImageAttachment" {
        return Err(KernelError("UNSUPPORTED_HOST_PROJECTION"));
    }
    let Some(pi) = entry["metadata"].get("pi") else {
        return Ok(());
    };
    if !pi.is_object() {
        return Err(invalid);
    }
    if entry["type"] != "toolResult"
        && let Some(blocks) = pi.get("blocks")
    {
        for extra in blocks.as_object().ok_or(invalid)?.values() {
            if extra.as_object().ok_or(invalid)?.contains_key("codaImage") {
                return Err(KernelError("UNSUPPORTED_IMAGE_REFERENCE"));
            }
        }
    }
    if entry["type"] == "compaction"
        && let Some(extra) = pi.get("entry")
        && let Some(snapshot) = extra.as_object().ok_or(invalid)?.get("systemMessage")
    {
        system(snapshot, true)?;
    }
    if entry["type"] == "message"
        && let Some(message) = pi.get("message")
    {
        if !message.is_object() {
            return Err(invalid);
        }
        if entry["role"] == "system" {
            system(message, false)?;
        }
        if entry["role"] == "assistant"
            && !matches!(
                message["stopReason"].as_str(),
                Some("stop" | "length" | "toolUse" | "aborted" | "error")
            )
        {
            return Err(KernelError("unsupported_assistant_state"));
        }
    }
    Ok(())
}
