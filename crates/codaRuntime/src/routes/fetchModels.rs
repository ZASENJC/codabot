//! 从供应商拉取模型列表与测试单个模型。出站与钥匙串解封都在 `coda-core`，这里只做参数校验与结果整理。
use super::{Control, Fail, Reply, compat, providers::failWith, strictObject};
use coda_core::offlineProviders::{
    FetchModelsRequest, OfflineModelType, OfflineProviderProtocol, TestModelRequest,
};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

const maxModels: usize = 512;
const maxIdUnits: usize = 200;

fn parse(raw: &str) -> Result<Vec<Value>, Fail> {
    let parsed: Value = serde_json::from_str(raw).map_err(|_| {
        crate::turn::TurnError::new(
            axum::http::StatusCode::BAD_REQUEST,
            "上游返回的模型列表不是合法的 JSON",
        )
    })?;
    let items: &[Value] = match &parsed {
        Value::Array(list) => list,
        Value::Object(o) => ["data", "models"]
            .iter()
            .find_map(|k| o.get(*k).and_then(Value::as_array))
            .map_or(&[], |v| v.as_slice()),
        _ => &[],
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for entry in items {
        let rawId = match entry {
            Value::String(s) => s.as_str(),
            Value::Object(o) => o
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| o.get("name").and_then(Value::as_str))
                .unwrap_or(""),
            _ => "",
        };
        let id = rawId.trim();
        if id.is_empty()
            || id.chars().any(|c| c == ',' || c.is_whitespace())
            || id.encode_utf16().count() > maxIdUnits
            || !seen.insert(id.to_owned())
        {
            continue;
        }
        let inferred = compat::resolve(id);
        let label: String = inferred.label.chars().take(128).collect();
        let mut model = Map::new();
        model.insert("id".into(), json!(id));
        model.insert(
            "label".into(),
            json!(if label.is_empty() {
                id.chars().take(128).collect()
            } else {
                label
            }),
        );
        model.insert(
            "type".into(),
            json!(if compat::isEmbedding(id) {
                "embedding"
            } else {
                inferred.kind
            }),
        );
        if let Some(cw) = compat::contextWindow(entry) {
            model.insert("contextWindow".into(), json!(cw));
        }
        if let Some(maxOut) = compat::maxOutputTokens(entry) {
            model.insert("maxOutputTokens".into(), json!(maxOut));
        }
        if let Some(levels) = compat::reasoningLevels(entry) {
            model.insert("reasoningLevels".into(), json!(levels));
        }
        if let Some(protocols) = compat::supportedProtocols(entry) {
            model.insert("supportedProtocols".into(), json!(protocols));
        }
        out.push(Value::Object(model));
        if out.len() >= maxModels {
            break;
        }
    }
    Ok(out)
}

struct ProbeInput {
    id: Option<String>,
    protocol: Option<OfflineProviderProtocol>,
    baseUrl: Option<String>,
    apiKey: Option<String>,
    clearApiKey: bool,
}

fn parseProbeInput(input: &Map<String, Value>) -> Result<ProbeInput, Fail> {
    let id = input
        .contains_key("id")
        .then(|| super::trimmed(input, "id", 1, 64))
        .transpose()?
        .map(str::to_owned);
    let protocol = match input.get("protocol") {
        None => None,
        Some(v) => Some(
            serde_json::from_value::<OfflineProviderProtocol>(v.clone())
                .map_err(|_| super::invalidField("protocol"))?,
        ),
    };
    let baseUrl = match input.get("baseUrl") {
        None => None,
        Some(Value::String(s)) if s.trim().encode_utf16().count() <= 2048 => Some(s.clone()),
        Some(_) => return Err(super::invalidField("baseUrl")),
    };
    let apiKey = match input.get("apiKey") {
        None => None,
        Some(Value::String(s)) if s.encode_utf16().count() <= 4096 => Some(s.clone()),
        Some(_) => return Err(super::invalidField("apiKey")),
    };
    let clearApiKey = match input.get("clearApiKey") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(super::invalidField("clearApiKey")),
    };
    Ok(ProbeInput {
        id,
        protocol,
        baseUrl,
        apiKey,
        clearApiKey,
    })
}

pub(super) async fn handle(control: &Control, input: &Map<String, Value>) -> Reply {
    strictObject(
        input,
        &["id", "protocol", "baseUrl", "apiKey", "clearApiKey"],
    )?;
    let probe = parseProbeInput(input)?;
    let fetched = control
        .providers
        .fetchModelsPayload(FetchModelsRequest {
            id: probe.id,
            protocol: probe.protocol,
            baseUrl: probe.baseUrl,
            apiKey: probe.apiKey,
            clearApiKey: probe.clearApiKey,
        })
        .await
        .map_err(|e| failWith(e, true))?;
    let mut models = parse(&fetched.body)?;
    // Anthropic Messages 与固定 Responses 协议只承载文本模型。
    if matches!(
        fetched.protocol,
        Some(OfflineProviderProtocol::Anthropic | OfflineProviderProtocol::OpenaiResponses)
    ) {
        for model in models.iter_mut().filter_map(Value::as_object_mut) {
            model.insert("type".into(), json!("text"));
        }
    }
    Ok((Value::Array(models), "成功"))
}

pub(super) async fn testModel(control: &Control, input: &Map<String, Value>) -> Reply {
    strictObject(
        input,
        &[
            "id",
            "protocol",
            "baseUrl",
            "apiKey",
            "clearApiKey",
            "modelId",
            "modelType",
        ],
    )?;
    let probe = parseProbeInput(input)?;
    let modelId = super::trimmed(input, "modelId", 1, maxIdUnits)?.to_owned();
    if modelId.chars().any(|c| c == ',' || c.is_whitespace()) {
        return Err(super::invalidField("modelId"));
    }
    let modelType = match input.get("modelType") {
        None => OfflineModelType::Text,
        Some(v) => serde_json::from_value::<OfflineModelType>(v.clone())
            .map_err(|_| super::invalidField("modelType"))?,
    };
    let outcome = control
        .providers
        .testModel(TestModelRequest {
            id: probe.id,
            protocol: probe.protocol,
            baseUrl: probe.baseUrl,
            apiKey: probe.apiKey,
            clearApiKey: probe.clearApiKey,
            modelId,
            modelType,
        })
        .await
        .map_err(|e| failWith(e, true))?;
    let message = if outcome.ok { "测试通过" } else { "测试失败" };
    Ok((
        serde_json::to_value(outcome).map_err(|_| super::unavailable())?,
        message,
    ))
}
