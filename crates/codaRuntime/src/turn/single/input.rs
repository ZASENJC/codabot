use super::{SingleError, SingleResult};
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;

fn invalid() -> SingleError {
    SingleError::bad("参数错误")
}

fn fields(value: &Value, allowed: &[&str]) -> SingleResult<()> {
    let object = value.as_object().ok_or_else(invalid)?;
    if object.keys().all(|key| allowed.contains(&key.as_str())) {
        Ok(())
    } else {
        Err(invalid())
    }
}

// 和前端/Zod 一样按 UTF-16 码元计长。
fn text(value: &Value, min: usize, max: usize, trim: bool) -> SingleResult<&str> {
    let raw = value.as_str().ok_or_else(invalid)?;
    let raw = if trim { raw.trim() } else { raw };
    if (min..=max).contains(&raw.encode_utf16().count()) {
        Ok(raw)
    } else {
        Err(invalid())
    }
}

fn name(value: &Value) -> SingleResult<&str> {
    let raw = text(value, 1, 128, false)?;
    if raw
        .bytes()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_' || ch == b'-')
    {
        Ok(raw)
    } else {
        Err(invalid())
    }
}

pub(super) fn id(value: &Value) -> SingleResult<Uuid> {
    let raw = value.as_str().ok_or_else(invalid)?;
    let id = Uuid::parse_str(raw).map_err(|_| invalid())?;
    if !id.to_string().eq_ignore_ascii_case(raw) {
        return Err(invalid());
    }
    let bytes = id.as_bytes();
    if id.is_nil()
        || bytes.iter().all(|b| *b == 255)
        || ((1..=8).contains(&(bytes[6] >> 4)) && bytes[8] >> 6 == 2)
    {
        Ok(id)
    } else {
        Err(invalid())
    }
}

fn descriptor(tool: &mut Value) -> SingleResult<()> {
    fields(
        tool,
        &[
            "name",
            "description",
            "label",
            "parameters",
            "executionMode",
        ],
    )?;
    name(&tool["name"])?;
    tool["description"] = json!(text(&tool["description"], 1, 20_000, true)?);
    if let Some(label) = tool.get_mut("label") {
        *label = json!(text(label, 1, 200, true)?);
    }
    if tool["parameters"]["type"] != "object"
        || tool["parameters"].to_string().encode_utf16().count() > 100_000
    {
        return Err(SingleError::bad(
            "工具参数必须是 JSON 对象结构，且不超过 100 KB",
        ));
    }
    if tool.get("executionMode").is_some()
        && !matches!(
            tool["executionMode"].as_str(),
            Some("sequential" | "parallel")
        )
    {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn create(mut input: Value) -> SingleResult<Value> {
    fields(&input, &["tools", "directory", "systemPrompt"])?;
    if let Some(cwd) = input.get("directory") {
        text(cwd, 1, 4096, false)?;
    }
    if let Some(prompt) = input.get("systemPrompt") {
        text(prompt, 0, 100_000, false)?;
    }
    let tools = input["tools"].as_array_mut().ok_or_else(invalid)?;
    if tools.len() > 128 {
        return Err(invalid());
    }
    let mut clients = HashSet::new();
    for tool in tools {
        if tool.is_string() {
            name(tool)?;
        } else if tool.get("name").is_some() {
            descriptor(tool)?;
            if !clients.insert(name(&tool["name"])?.to_owned()) {
                return Err(SingleError::bad("工具名称重复"));
            }
        } else {
            fields(tool, &["plugin", "names"])?;
            name(&tool["plugin"])?;
            if let Some(names) = tool.get("names") {
                let names = names.as_array().ok_or_else(invalid)?;
                if names.is_empty() {
                    return Err(invalid());
                }
                let mut seen = HashSet::new();
                for item in names {
                    if !seen.insert(name(item)?) {
                        return Err(SingleError::bad("工具名称不能重复"));
                    }
                }
            }
        }
    }
    if input["systemPrompt"].as_str().unwrap_or("").is_empty() {
        input["systemPrompt"] =
            json!("You are Coda. Complete the user's task, using the provided tools as needed.");
    }
    Ok(input)
}

pub(super) fn prompt(input: &Value) -> SingleResult<super::SinglePrompt> {
    fields(
        input,
        &["sessionId", "runId", "prompt", "modelId", "thinkingLevel"],
    )?;
    let thinkingLevel = input
        .get("thinkingLevel")
        .map(|v| match v.as_str() {
            Some(
                level @ ("off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra"),
            ) => Ok(level.to_owned()),
            _ => Err(invalid()),
        })
        .transpose()?;
    Ok(super::SinglePrompt {
        runId: id(&input["runId"])?,
        prompt: text(&input["prompt"], 1, 100_000, true)?.to_owned(),
        modelId: text(&input["modelId"], 1, 500, false)?.to_owned(),
        thinkingLevel,
    })
}

pub(super) fn control(input: &Value) -> SingleResult<(&str, Option<Uuid>)> {
    fields(input, &["sessionId", "action", "runId"])?;
    let action = match input["action"].as_str() {
        Some(action @ ("pause" | "resume" | "stop" | "close")) => action,
        _ => return Err(invalid()),
    };
    Ok((action, input.get("runId").map(id).transpose()?))
}

pub(super) fn answer(mut input: Value) -> SingleResult<Value> {
    fields(
        &input,
        &[
            "sessionId",
            "callId",
            "cancelled",
            "skipped",
            "answer",
            "values",
        ],
    )?;
    for flag in ["cancelled", "skipped"] {
        if input.get(flag).is_some_and(|v| !v.is_boolean()) {
            return Err(invalid());
        }
    }
    if let Some(v) = input.get_mut("answer") {
        *v = json!(text(v, 1, 8000, true)?);
    }
    if let Some(values) = input.get("values") {
        for (key, v) in values.as_object().ok_or_else(invalid)? {
            if key.encode_utf16().count() > 64 {
                return Err(invalid());
            }
            match v {
                Value::String(_) => {
                    text(v, 0, 8000, false)?;
                }
                Value::Number(_) | Value::Bool(_) | Value::Null => (),
                Value::Array(items) if items.len() <= 20 => {
                    for item in items {
                        text(item, 0, 300, false)?;
                    }
                }
                _ => return Err(invalid()),
            }
        }
    }
    Ok(input)
}

pub(super) fn toolResult(input: &mut Value) -> SingleResult<()> {
    fields(
        input,
        &["sessionId", "callId", "partial", "result", "error"],
    )?;
    if input.get("partial").is_some_and(|v| !v.is_boolean()) {
        return Err(invalid());
    }
    let partial = input["partial"].as_bool().unwrap_or(false);
    if let Some(error) = input.get("error") {
        text(error, 0, 20_000, false)?;
        return if partial || input.get("result").is_some() {
            Err(invalid())
        } else {
            Ok(())
        };
    }
    let result = input.get_mut("result").ok_or_else(invalid)?;
    for item in result["content"].as_array().ok_or_else(invalid)? {
        match item["type"].as_str() {
            Some("text") if item["text"].is_string() => (),
            Some("image")
                if item["data"].is_string()
                    && item["mimeType"]
                        .as_str()
                        .is_some_and(|mime| mime.starts_with("image/")) => {}
            _ => return Err(invalid()),
        }
    }
    if result.get("details").is_none() {
        result["details"] = json!({});
    }
    Ok(())
}
