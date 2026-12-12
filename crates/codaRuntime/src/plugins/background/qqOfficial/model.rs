//! QQ 入站模型选择。可直接使用配置时不读取任何会话，回退按需消费接收者、设置和其他会话。
use serde_json::{Map, Value};
use std::collections::HashSet;

pub(super) struct ResolvedInboundModel {
    pub(super) modelId: String,
    pub(super) thinkingLevel: Option<String>,
    pub(super) autoNegotiatedThinking: bool,
}

pub(super) enum ModelSelection {
    Configured(ResolvedInboundModel),
    FollowSession(Vec<Value>),
}

#[derive(Default)]
pub(super) struct RecordedModels {
    matched: Option<(String, Option<String>)>,
    first: Option<(String, Option<String>)>,
}

pub(super) fn selectConfigured(
    mut catalog: Vec<Value>,
    configured: &str,
    requireToolCalls: bool,
) -> ModelSelection {
    catalog.retain(|item| item["streaming"].as_bool() != Some(false));
    if !configured.is_empty() {
        if catalog.is_empty() {
            return ModelSelection::Configured(ResolvedInboundModel {
                modelId: configured.to_owned(),
                thinkingLevel: None,
                autoNegotiatedThinking: false,
            });
        }
        if let Some(entry) = catalog
            .iter()
            .find(|item| item["modelId"].as_str() == Some(configured))
            && (!requireToolCalls || entry["toolCalls"].as_bool() != Some(false))
        {
            let (thinkingLevel, autoNegotiatedThinking) = resolvePreferredQqThinking(entry, None);
            return ModelSelection::Configured(ResolvedInboundModel {
                modelId: configured.to_owned(),
                thinkingLevel,
                autoNegotiatedThinking,
            });
        }
    }

    // 跟随会话时优先支持工具的模型。若目录里没有这类模型，仍保留所有流式候选。
    let supportsTools = |item: &Value| item["toolCalls"].as_bool() != Some(false);
    if requireToolCalls && catalog.iter().any(supportsTools) {
        catalog.retain(supportsTools);
    }
    ModelSelection::FollowSession(catalog)
}

pub(super) fn botLastModel(root: &Map<String, Value>) -> (Option<String>, Option<String>) {
    let Some(pickObj) = root
        .get("settings")
        .and_then(|s| s.get("botLastModel"))
        .or_else(|| root.get("botLastModel"))
    else {
        return (None, None);
    };
    let id = pickObj["modelId"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let thinking = pickObj["thinkingLevel"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    (id, thinking)
}

pub(super) fn recordedModels(
    mut models: impl Iterator<Item = (Option<String>, Option<String>)>,
    eligibleIds: &HashSet<String>,
    readBotLastModel: impl FnOnce() -> (Option<String>, Option<String>),
) -> RecordedModels {
    // 依次跟随接收 Coda、设置里的最近模型、其他单聊会话。命中时不调用后续读取。
    let ordered = models
        .next()
        .into_iter()
        .chain(std::iter::once_with(readBotLastModel))
        .chain(models);
    let mut recorded = RecordedModels::default();
    for (modelId, thinking) in ordered {
        let Some(id) = modelId else {
            continue;
        };
        if recorded.first.is_none() {
            recorded.first = Some((id.clone(), thinking.clone()));
        }
        if eligibleIds.is_empty() || eligibleIds.contains(&id) {
            recorded.matched = Some((id, thinking));
            break;
        }
    }
    recorded
}

pub(super) fn resolveRecorded(
    eligible: &[Value],
    recorded: RecordedModels,
) -> Option<ResolvedInboundModel> {
    let RecordedModels {
        matched: matchedCandidate,
        first: firstRecorded,
    } = recorded;
    if !eligible.is_empty() {
        if let Some((recId, recThinking)) = &matchedCandidate
            && let Some(entry) = eligible
                .iter()
                .find(|item| item["modelId"].as_str() == Some(recId.as_str()))
        {
            let (thinkingLevel, autoNegotiatedThinking) =
                resolvePreferredQqThinking(entry, recThinking.as_deref());
            return Some(ResolvedInboundModel {
                modelId: recId.clone(),
                thinkingLevel,
                autoNegotiatedThinking,
            });
        }
        if let Some(fallback) = eligible.first()
            && let Some(id) = fallback["modelId"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            let (thinkingLevel, autoNegotiatedThinking) =
                resolvePreferredQqThinking(fallback, None);
            return Some(ResolvedInboundModel {
                modelId: id.to_owned(),
                thinkingLevel,
                autoNegotiatedThinking,
            });
        }
    }

    matchedCandidate
        .or(firstRecorded)
        .map(|(modelId, thinkingLevel)| ResolvedInboundModel {
            modelId,
            thinkingLevel,
            autoNegotiatedThinking: false,
        })
}

fn isKnownNativeReasoningModel(modelId: &str) -> bool {
    let lower = modelId.to_ascii_lowercase();
    [
        "antigravity",
        "gemini-2.5",
        "gemini-3",
        "deepseek-r1",
        "deepseek-reasoner",
        "claude-3.7",
        "claude-3-7",
        "claude-sonnet-4",
        "claude-opus-4",
        "claude-haiku-4",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn resolvePreferredQqThinking(
    modelEntry: &Value,
    requestedThinking: Option<&str>,
) -> (Option<String>, bool) {
    let levels: Vec<&str> = modelEntry["reasoningLevels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if let Some(req) = requestedThinking.map(str::trim).filter(|s| !s.is_empty())
        && levels.contains(&req)
    {
        return (Some(req.to_owned()), false);
    }
    let hasDeclaredReasoning = levels.iter().any(|l| *l != "off");
    let modelId = modelEntry["modelId"].as_str().unwrap_or_default();
    if !hasDeclaredReasoning && !isKnownNativeReasoningModel(modelId) {
        return (None, false);
    }
    let light = levels
        .iter()
        .copied()
        .find(|l| matches!(*l, "minimal" | "low"))
        .or_else(|| levels.iter().copied().find(|l| *l != "off"));
    match light {
        Some(level) => (Some(level.to_owned()), true),
        None => (None, false),
    }
}

pub(super) fn isThinkingFallbackError(code: &str, message: &str) -> bool {
    if matches!(
        code,
        "UNSUPPORTED_REASONING_EFFORT" | "MODEL_THINKING_BUDGET"
    ) || message.contains("不支持所选思考强度")
        || message.contains("不支持这一档思考强度")
    {
        return true;
    }
    let lower = message.to_ascii_lowercase();
    let mentionsThinking = lower.contains("thinking")
        || lower.contains("reasoning")
        || lower.contains("budget_tokens")
        || lower.contains("effort");
    mentionsThinking
        && (code == "upstream_invalid_request"
            || lower.contains("400")
            || lower.contains("422")
            || lower.contains("http 4")
            || lower.contains("unsupported")
            || lower.contains("not supported")
            || lower.contains("invalid"))
}
