//! 离线自定义供应商：列表、保存、删除。密钥只进操作系统钥匙串，页面永远拿不到明文。
use super::{Control, Fail, Reply, strictObject};
use crate::turn::TurnError;
use axum::http::StatusCode;
use coda_core::offlineProviders::{OfflineProviderError, SaveOfflineProviderInput};
use serde_json::{Map, Value};

const protocols: &[&str] = &[
    "openai",
    "openaiCompletions",
    "openaiResponses",
    "anthropic",
];
const modelTypes: &[&str] = &["text", "image", "video", "audio", "embedding"];
const levels: &[&str] = &[
    "off", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];
const maxModelIdChars: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    List,
    Save,
    Remove,
}

pub(super) fn fail(error: OfflineProviderError) -> Fail {
    failWith(error, false)
}

/// `keepUpstream` 为真时保留“无法连接供应商”与上游 502 的原文，其余 5xx 统一为通用文案。
pub(super) fn failWith(error: OfflineProviderError, keepUpstream: bool) -> Fail {
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    let upstream = keepUpstream
        && (status == StatusCode::BAD_GATEWAY || error.code() == "UPSTREAM_UNREACHABLE");
    TurnError {
        status,
        message: if error.code() == "PROVIDER_VAULT_UNAVAILABLE" {
            "无法访问系统凭据存储，请解锁设备后重试".into()
        } else if status.is_server_error() && !upstream {
            "服务暂时不可用，请稍后再试".into()
        } else {
            error.message().to_owned()
        },
        code: Some(error.code().into()),
    }
    .into()
}

fn oneOf(value: &Value, allowed: &[&str], field: &str) -> Result<(), Fail> {
    match value.as_str() {
        Some(s) if allowed.contains(&s) => Ok(()),
        _ => Err(super::invalidField(field)),
    }
}

fn flag(value: &Value, field: &str) -> Result<(), Fail> {
    value
        .is_boolean()
        .then_some(())
        .ok_or_else(|| super::invalidField(field))
}

fn bounded(value: &Value, max: u64, field: &str) -> Result<(), Fail> {
    match value.as_u64() {
        Some(n) if (1..=max).contains(&n) => Ok(()),
        _ => Err(super::invalidField(field)),
    }
}

fn model(item: &Value) -> Result<(), Fail> {
    let Some(map) = item.as_object() else {
        return Err(super::invalidField("models"));
    };
    strictObject(
        map,
        &[
            "id",
            "label",
            "type",
            "streaming",
            "toolCalls",
            "contextWindow",
            "maxOutputTokens",
            "reasoningLevels",
        ],
    )?;
    let id = super::trimmed(map, "id", 1, maxModelIdChars)?;
    if id.chars().any(|c| c == ',' || c.is_whitespace()) {
        return Err(super::invalidField("models.id"));
    }
    if let Some(label) = map.get("label")
        && label
            .as_str()
            .is_none_or(|s| s.trim().encode_utf16().count() > 128)
    {
        return Err(super::invalidField("models.label"));
    }
    if let Some(v) = map.get("type") {
        oneOf(v, modelTypes, "models.type")?;
    }
    for key in ["streaming", "toolCalls"] {
        if let Some(v) = map.get(key) {
            flag(v, key)?;
        }
    }
    if let Some(v) = map.get("contextWindow") {
        bounded(v, 10_485_760, "contextWindow")?;
    }
    if let Some(v) = map.get("maxOutputTokens") {
        bounded(v, 1_048_576, "maxOutputTokens")?;
    }
    if let Some(v) = map.get("reasoningLevels") {
        let list = v
            .as_array()
            .filter(|l| !l.is_empty() && l.len() <= levels.len());
        let Some(list) = list else {
            return Err(super::invalidField("reasoningLevels"));
        };
        for (i, level) in list.iter().enumerate() {
            oneOf(level, levels, "reasoningLevels")?;
            if list[..i].contains(level) {
                return Err(super::invalidField("reasoningLevels"));
            }
        }
    }
    Ok(())
}

fn validateSave(input: &Map<String, Value>) -> Result<(), Fail> {
    strictObject(
        input,
        &[
            "id",
            "name",
            "protocol",
            "baseUrl",
            "apiKey",
            "clearApiKey",
            "enabled",
            "models",
        ],
    )?;
    if input.contains_key("id") {
        super::trimmed(input, "id", 1, 64)?;
    }
    if input.contains_key("name") {
        super::trimmed(input, "name", 1, 64)?;
    }
    if let Some(v) = input.get("protocol") {
        oneOf(v, protocols, "protocol")?;
    }
    if input.contains_key("baseUrl") {
        super::trimmed(input, "baseUrl", 1, 2048)?;
    }
    if let Some(v) = input.get("apiKey")
        && v.as_str().is_none_or(|s| s.encode_utf16().count() > 4096)
    {
        return Err(super::invalidField("apiKey"));
    }
    for key in ["clearApiKey", "enabled"] {
        if let Some(v) = input.get(key) {
            flag(v, key)?;
        }
    }
    if let Some(v) = input.get("models") {
        let Some(list) = v.as_array().filter(|l| l.len() <= 512) else {
            return Err(super::invalidField("models"));
        };
        list.iter().try_for_each(model)?;
    }
    Ok(())
}

/// 与 TS `sanitizeModelsInput` 一致：缺省的类型与名称按模型 ID 推断。
fn withInferred(input: &Map<String, Value>) -> Map<String, Value> {
    let mut out = input.clone();
    if let Some(Value::Array(models)) = out.get_mut("models") {
        for item in models.iter_mut().filter_map(Value::as_object_mut) {
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            let inferred = super::compat::resolve(&id);
            if !item.contains_key("type") {
                item.insert("type".into(), Value::String(inferred.kind.into()));
            }
            if item
                .get("label")
                .and_then(Value::as_str)
                .is_none_or(|l| l.trim().is_empty())
            {
                item.insert("label".into(), Value::String(inferred.label));
            }
        }
    }
    out
}

pub(super) async fn handle(op: Op, control: &Control, input: &Map<String, Value>) -> Reply {
    let store = &control.providers;
    match op {
        Op::List => {
            let list = store.list().await.map_err(fail)?;
            Ok((
                serde_json::to_value(list).map_err(|_| super::unavailable())?,
                "成功",
            ))
        }
        Op::Save => {
            validateSave(input)?;
            let parsed: SaveOfflineProviderInput =
                serde_json::from_value(Value::Object(withInferred(input)))
                    .map_err(|_| super::invalidField("providers"))?;
            let saved = store.save(parsed).await.map_err(fail)?;
            Ok((
                serde_json::to_value(saved).map_err(|_| super::unavailable())?,
                "供应商已保存",
            ))
        }
        Op::Remove => {
            strictObject(input, &["id"])?;
            let id = super::trimmed(input, "id", 1, 64)?;
            let removed = store.remove(id).await.map_err(fail)?;
            Ok((serde_json::json!({"removed": removed}), "供应商已删除"))
        }
    }
}
