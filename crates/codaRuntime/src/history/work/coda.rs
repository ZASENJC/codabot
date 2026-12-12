use super::super::legacy::{restorePiEntry, restorePiHeader, viewValue};
use super::{Result, array, copyField, invalid, recovery::Origins, text};
use chrono::DateTime;
use coda_kernel::SessionFile;
use serde_json::{Value, json, value::RawValue};
use std::collections::HashMap;

type Fields<'a> = HashMap<String, &'a RawValue>;

// 只解码逆映射实际会读取的 pi 字段。其他原生扩展可任意深，继续留在原始行中。
fn auditView(raw: &RawValue, kind: &str) -> Result<Value> {
    let mut audit = json!({});
    if !raw.get().starts_with('{') {
        return Ok(audit);
    }
    let fields: Fields = serde_json::from_str(raw.get()).map_err(|_| invalid)?;
    for (key, value) in fields {
        let used = match key.as_str() {
            "entry" => true,
            "message" => matches!(kind, "message" | "toolResult" | "customMessage"),
            "blocks" | "stringContent" => matches!(
                kind,
                "message" | "toolResult" | "customMessage" | "contextEdit"
            ),
            "replacement" => kind == "contextEdit",
            _ => false,
        };
        if used {
            audit[&key] = viewValue(value.get())?;
        }
    }
    Ok(audit)
}

fn viewEntry(line: &str) -> Result<Value> {
    let mut fields: Fields = serde_json::from_str(line).map_err(|_| invalid)?;
    let metadata = fields.remove("metadata");
    let mut row = json!({});
    for (key, raw) in fields {
        row[&key] = viewValue(raw.get())?;
    }
    let Some(raw) = metadata else { return Ok(row) };
    let metadata: Fields = serde_json::from_str(raw.get()).map_err(|_| invalid)?;
    let kind = text(&row, "type");
    let mut extra = json!({});
    if let Some(pi) = metadata
        .get("pi")
        .filter(|v| !matches!(v.get(), "null" | "false" | "0" | "\"\""))
    {
        extra["pi"] = auditView(pi, kind)?;
    } else if kind == "toolResult"
        && let Some(details) = metadata.get("details")
    {
        extra["details"] = viewValue(details.get())?;
    }
    if (kind == "toolResult" || (kind == "message" && row["role"] == "assistant"))
        && let Some(kernel) = metadata.get("kernel").filter(|v| v.get().starts_with('{'))
    {
        let kernel: Fields = serde_json::from_str(kernel.get()).map_err(|_| invalid)?;
        if kind == "toolResult" {
            for key in ["intentId", "outcome"] {
                if let Some(raw) = kernel.get(key)
                    && let Ok(value) = serde_json::from_str::<String>(raw.get())
                {
                    extra["kernel"][key] = json!(value);
                }
            }
        } else if kernel
            .get("stopReason")
            .is_some_and(|v| serde_json::from_str::<String>(v.get()).is_ok_and(|s| s == "aborted"))
        {
            extra["kernel"] = json!({"stopReason":"aborted"});
        }
    }
    row["metadata"] = extra;
    Ok(row)
}

fn nativeUsage(usage: &Value) -> Value {
    let mut result = json!({"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}});
    let mut total = 0.;
    for key in ["input", "output", "cacheRead", "cacheWrite"] {
        result[key] = usage
            .get(key)
            .filter(|v| v.is_number())
            .cloned()
            .unwrap_or(json!(0));
        total += result[key].as_f64().unwrap_or_default();
    }
    result["totalTokens"] = json!(total);
    result
}

fn validUsage(v: &Value) -> bool {
    ["input", "output", "cacheRead", "cacheWrite", "totalTokens"]
        .iter()
        .all(|k| v[k].is_number())
        && ["cacheWrite1h", "reasoning"]
            .iter()
            .all(|k| v.get(k).is_none_or(Value::is_number))
        && ["input", "output", "cacheRead", "cacheWrite", "total"]
            .iter()
            .all(|k| v["cost"][k].is_number())
        && v["cost"]
            .get("totalFromProvider")
            .is_none_or(Value::is_boolean)
}
fn imagePath(path: &str) -> bool {
    let Some((hash, ext)) = path
        .strip_prefix(".agent/attachments/")
        .and_then(|s| s.split_once('.'))
    else {
        return false;
    };
    hash.len() == 64
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        && token(ext)
}
fn token(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b".+-".contains(&c))
}
fn validImage(value: &Value) -> bool {
    let Some(mime) = text(value, "mimeType")
        .strip_prefix("image/")
        .filter(|s| token(s))
    else {
        return false;
    };
    let ext = match mime {
        "jpeg" => "jpg",
        "svg+xml" => "svg",
        "vnd.microsoft.icon" | "x-icon" => "ico",
        other => other,
    };
    value.as_object().is_some_and(|o| {
        o.keys().all(|k| {
            matches!(
                k.as_str(),
                "id" | "path" | "sourcePath" | "mimeType" | "bytes" | "note"
            )
        })
    }) && (1..=1024).contains(&super::utf16Length(text(value, "id")))
        && !text(value, "id")
            .chars()
            .any(|c| c <= '\x1f' || c == '\x7f')
        && imagePath(text(value, "path"))
        && imagePath(text(value, "sourcePath"))
        && text(value, "path").ends_with(&format!(".{ext}"))
        && value["bytes"]
            .as_f64()
            .is_some_and(|n| n > 0. && n.fract() == 0. && n <= 9_007_199_254_740_991.)
        && value
            .get("note")
            .is_none_or(|n| n.as_str().is_some_and(|s| super::utf16Length(s) <= 2048))
}
fn unpackTool(message: &mut Value, details: &Value) -> Result<()> {
    let envelope = details["codaHostToolResult"] == 1
        && details.get("details").is_some()
        && details.get("usage").is_none_or(validUsage)
        && details.as_object().is_some_and(|o| {
            o.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "codaHostToolResult" | "details" | "usage" | "structuredContent" | "images"
                )
            })
        })
        && details.get("images").is_none_or(|v| {
            v.as_array().is_some_and(|a| {
                a.len() <= 1024
                    && a.iter().all(|i| {
                        i.as_object().is_some_and(|m| m.len() == 2)
                            && i["index"].as_u64().is_some()
                            && i.get("reference").is_some()
                    })
            })
        });
    if !envelope {
        message["details"] = details.clone();
        return Ok(());
    }
    for key in ["details", "structuredContent", "usage"] {
        copyField(message, key, details, key);
    }
    for img in array(&details["images"]) {
        let index = img["index"]
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .ok_or(invalid)?;
        let block = message["content"].get_mut(index).ok_or(invalid)?;
        if block["type"] != "text"
            || block.get("codaImage").is_some()
            || !validImage(&img["reference"])
        {
            return Err(invalid);
        }
        block["codaImage"] = img["reference"].clone();
    }
    Ok(())
}

pub(super) fn project(tree: &SessionFile) -> Result<(Vec<Value>, Origins)> {
    let header = viewValue(tree.header())?;
    let mut rows = Vec::with_capacity(tree.entries().len() + 1);
    rows.push(restorePiHeader(&header));
    let entries = tree.entries().map(viewEntry).collect::<Result<Vec<_>>>()?;
    let usages: HashMap<_, _> = entries
        .iter()
        .filter(|r| r["type"] == "usage" && r["category"] == "model")
        .filter_map(|r| Some((r["parentId"].as_str()?, &r["usage"])))
        .collect();
    let mut models = HashMap::new();
    for entry in &entries {
        let mut row = restorePiEntry(entry)?;
        let inherited = entry["parentId"]
            .as_str()
            .and_then(|id| models.get(id))
            .cloned()
            .unwrap_or_else(|| ("newApi".to_owned(), "codacli".to_owned()));
        let model = if entry["type"] == "model" {
            (
                row["provider"].as_str().unwrap_or("newApi").to_owned(),
                text(&row, "modelId").to_owned(),
            )
        } else {
            inherited
        };
        let pi = entry["metadata"].get("pi").is_some();
        match text(entry, "type") {
            "model" => row["provider"] = json!(model.0),
            "usage" if !pi => {
                row["provider"] = json!(model.0);
                row["usage"] = nativeUsage(&entry["usage"]);
            }
            "customMessage" if row["type"] == "message" => row["message"]["role"] = json!("custom"),
            "message" | "toolResult" => {
                let message = &mut row["message"];
                if message.get("timestamp").is_none() {
                    message["timestamp"] = json!(
                        DateTime::parse_from_rfc3339(text(entry, "timestamp"))
                            .ok()
                            .map(|d| d.timestamp_millis())
                    );
                }
                if entry["type"] == "toolResult" && !pi {
                    if let Some(v) = entry["metadata"].get("details") {
                        unpackTool(message, v)?;
                    }
                } else if entry["role"] == "assistant" {
                    let stop = if array(&entry["content"])
                        .iter()
                        .any(|b| b["type"] == "toolCall")
                    {
                        "toolUse"
                    } else {
                        "stop"
                    };
                    for (key, val) in [
                        ("api", json!("openai-completions")),
                        ("provider", json!(model.0)),
                        ("model", json!(model.1)),
                        (
                            "usage",
                            nativeUsage(
                                usages
                                    .get(text(entry, "id"))
                                    .copied()
                                    .unwrap_or(&Value::Null),
                            ),
                        ),
                        ("stopReason", json!(stop)),
                    ] {
                        if message.get(key).is_none() {
                            message[key] = val;
                        }
                    }
                    if entry["metadata"]["kernel"]["stopReason"] == "aborted" {
                        message["stopReason"] = json!("aborted");
                    }
                }
            }
            _ => (),
        }
        models.insert(text(entry, "id"), model);
        rows.push(row);
    }
    Ok((rows, Origins::fromCoda(&entries)))
}
