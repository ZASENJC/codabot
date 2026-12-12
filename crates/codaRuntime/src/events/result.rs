use coda_contracts::{KernelContent, KernelToolResult};
use serde_json::{Map, Value, json};

pub(super) fn resultText(result: &KernelToolResult) -> String {
    result
        .content
        .iter()
        .map(|part| -> std::borrow::Cow<'_, str> {
            match part {
                KernelContent::Text { text } => text.as_str().into(),
                KernelContent::Image { .. } => "[image]".into(),
                KernelContent::Audio { .. }
                | KernelContent::Video { .. }
                | KernelContent::Resource { .. } => coda_kernel::media::placeholder(part)
                    .unwrap_or_default()
                    .into(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 对应旧宿主的 unpackHostToolResult；只有符合完整信封的 details 才解一层。
/// 工具自己的同名字段及不认识的信封原样保留。图片引用仅供历史层使用。
pub(super) fn singleResult(result: &KernelToolResult) -> Value {
    let mut value = json!(result);
    let envelope = &result.details.0;
    let Some(fields) = envelope.as_object() else {
        return value;
    };
    if fields.get("codaHostToolResult").and_then(Value::as_u64) != Some(1)
        || !fields.contains_key("details")
        || fields.keys().any(|key| {
            !matches!(
                key.as_str(),
                "codaHostToolResult" | "details" | "usage" | "structuredContent" | "images"
            )
        })
    {
        return value;
    }
    if let Some(images) = fields.get("images") {
        let Some(images) = images.as_array() else {
            return value;
        };
        if images.len() > 1024
            || !images.iter().all(|item| {
                item.as_object()
                    .is_some_and(|fields| fields.len() == 2 && fields.contains_key("reference"))
                    && item["index"].as_u64().is_some()
            })
        {
            return value;
        }
    }
    if let Some(usage) = fields.get("usage") {
        let Some(usage) = unpackUsage(usage) else {
            return value;
        };
        value["usage"] = usage;
    }
    value["details"] = envelope["details"].clone();
    if let Some(structured) = fields.get("structuredContent") {
        value["structuredContent"] = structured.clone();
    }
    value
}

fn unpackUsage(value: &Value) -> Option<Value> {
    fn counts(value: &Value, total: &str) -> Option<Map<String, Value>> {
        let mut counts = Map::new();
        for key in ["input", "output", "cacheRead", "cacheWrite", total] {
            let number = value.get(key)?.as_number()?;
            counts.insert(key.into(), Value::Number(number.clone()));
        }
        Some(counts)
    }
    let mut usage = counts(value, "totalTokens")?;
    for key in ["cacheWrite1h", "reasoning"] {
        if let Some(v) = value.get(key) {
            usage.insert(key.into(), v.as_number()?.clone().into());
        }
    }
    let mut cost = counts(&value["cost"], "total")?;
    if let Some(v) = value["cost"].get("totalFromProvider") {
        cost.insert("totalFromProvider".into(), v.as_bool()?.into());
    }
    usage.insert("cost".into(), cost.into());
    Some(usage.into())
}

pub(super) fn publicErrorMessage(code: &str, message: &str) -> String {
    match code {
        "COMPACTION_MODEL" | "COMPACTION_SUMMARY" => "回合内压缩未能生成摘要，本轮已停止。".into(),
        "COMPACTION_PREFLIGHT" => {
            "回合内摘要未通过模型预检，请使用更大窗口或手动压缩后继续。".into()
        }
        "C3_INVALID_JSON" => "内核收到无法解析的 JSON 数据。".into(),
        "C3_INVALID_CONTENT" => "内核收到包含无效 Unicode 字符的内容。".into(),
        "C3_INVALID_IDENTIFIER" => "内核收到包含无效 Unicode 字符的标识。".into(),
        "UNSUPPORTED_SYSTEM_HISTORY" => {
            "会话仅可读取（旧会话的系统提示分段或工具声明格式无法完整回放）。请新建会话继续。"
                .into()
        }
        "UNSUPPORTED_HOST_PROJECTION" => {
            "会话仅可读取（旧会话含有无法回放的用户图片附件记录）。请新建会话继续。".into()
        }
        "UNSUPPORTED_IMAGE_REFERENCE" => {
            "会话仅可读取（旧会话含有当前内核无法回放的图片引用）。请新建会话继续。".into()
        }
        "REQUEST_LIMIT" => format!(
            "本轮已连续请求模型 {} 次仍未做完，先停在这里；发送「继续」可接着做",
            crate::goalState::maxRequestsPerRound
        ),
        "MODEL_COMPLETE" => "模型生成过程中断，请稍后重试或切换模型".into(),
        _ if message.is_empty() => code.into(),
        _ => message.into(),
    }
}
