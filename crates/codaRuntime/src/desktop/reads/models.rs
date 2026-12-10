//! 编译为 model 的子模块，页面只拿到目录元数据。模型调用仍逐轮重新授权。
use super::{MagpieBridge, ModelAuthority, ModelProtocol, Tenant};
use crate::{desktop::model::official, dispatch::RequestContext, turn::TurnError};
use axum::{
    Json,
    http::{HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use coda_core::{
    desktopAccount::GatewayModelsResult,
    offlineProviders::{OfflineModelType, OfflineProviderProtocol},
    storage::ScopedFiles,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

fn unavailable() -> TurnError {
    TurnError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "服务暂时不可用，请稍后再试",
    )
}
fn protocol(p: Option<ModelProtocol>) -> &'static str {
    match p {
        Some(ModelProtocol::AnthropicMessages) => "anthropic-messages",
        Some(ModelProtocol::OpenAiResponses) => "openai-responses",
        _ => "openai-completions",
    }
}
fn disconnected(reason: &str) -> Value {
    json!({"connected":false,"generation":reason,"defaultModel":null,"models":[]})
}
#[derive(Deserialize)]
struct BridgeView {
    defaultModel: Option<String>,
    gateway: Option<BridgeGateway>,
}
#[derive(Deserialize)]
struct BridgeGateway {
    models: Vec<BridgeModel>,
}
#[derive(Deserialize)]
struct BridgeModel {
    id: String,
    name: Option<String>,
    vision: Option<bool>,
    contextWindow: Option<usize>,
    maxOutputTokens: Option<usize>,
    #[serde(default)]
    efforts: Vec<String>,
    #[serde(default)]
    nativeEndpoints: Vec<String>,
}
fn magpie(auth: &ModelAuthority) -> Result<Value, TurnError> {
    for home in &auth.bridgeHomes {
        let realHome = match dunce::canonicalize(home) {
            Ok(p) => p,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(unavailable()),
        };
        let root = ScopedFiles::openUnleased(&realHome).map_err(|_| unavailable())?;
        let bytes = match root.read("magpie.json", 2 * 1024 * 1024) {
            Ok(v) => v,
            Err(e) if e.code() == "ENOENT" => continue,
            Err(_) => return Err(unavailable()),
        };
        let Ok(view) = serde_json::from_slice::<BridgeView>(&bytes) else {
            return Ok(disconnected("invalid-schema"));
        };
        let Some(gateway) = view.gateway else {
            return Ok(disconnected("disconnected"));
        };
        let Some(first) = gateway.models.iter().find(|m| !m.id.trim().is_empty()) else {
            return Ok(disconnected("empty"));
        };
        // 核心同时验证整个快照的密钥、协议版本、loopback 地址与模型上限。凭据不进入响应。
        let digest = Sha256::digest(&bytes);
        if MagpieBridge::fromCatalog(bytes, first.id.trim(), &auth.appVersion).is_err() {
            return Ok(disconnected("invalid-schema"));
        }
        let mut seen = HashSet::new();
        let mut models = Vec::new();
        let mut default = Value::Null;
        for m in gateway.models {
            let id = m.id.trim();
            if id.is_empty()
                || id.encode_utf16().count() > 240
                || id.contains(',')
                || id.chars().any(char::is_whitespace)
                || !seen.insert(id.to_owned())
            {
                continue;
            }
            let defaults = official(id);
            let has = |ep: &str| {
                m.nativeEndpoints
                    .iter()
                    .any(|s| s.trim().trim_end_matches('/') == ep)
            };
            let wire = if has("/v1/messages") {
                "anthropic-messages"
            } else if has("/v1/responses") {
                "openai-responses"
            } else if has("/v1/chat/completions") {
                "openai-completions"
            } else if m.nativeEndpoints.is_empty() {
                protocol(defaults.preferred)
            } else {
                continue;
            };
            let window = m.contextWindow.or(defaults.contextWindow).unwrap_or(262144);
            let mut efforts = Vec::new();
            for e in m.efforts {
                let e = e.trim().to_lowercase();
                let e = if e == "none" { "off" } else { &e };
                if let Ok(level) = e.parse::<coda_contracts::RunOptionsThinkingLevel>()
                    && !efforts.contains(&level)
                {
                    efforts.push(level);
                }
            }
            let key = format!("custom:magpie:{id}");
            if view.defaultModel.as_deref().map(str::trim) == Some(id) {
                default = json!(key);
            }
            let mut model = json!({"providerLabel":"Magpie","customProviderId":"magpie","category":"Magpie","modelId":key,"label":m.name.as_deref().map(str::trim).filter(|s|!s.is_empty()).unwrap_or(id),"streaming":true,"toolCalls":true,"protocol":wire,"contextWindow":window,"maxOutputTokens":window.min(m.maxOutputTokens.or(defaults.maxOutputTokens).unwrap_or(16384)),"reasoningLevels":if efforts.is_empty(){defaults.reasoningLevels}else{efforts}});
            if let Some(v) = m.vision {
                model["vision"] = json!(v);
            }
            models.push(model);
        }
        return Ok(
            json!({"connected":true,"generation":format!("connected:{:.16}",format!("{digest:x}")),"models":models,"defaultModel":default}),
        );
    }
    Ok(disconnected("missing"))
}
fn online(result: GatewayModelsResult) -> Result<Vec<Value>, TurnError> {
    let orderedIds = coda_core::desktopAccount::dedupAndSortGatewayModels(
        &result.modelIds,
        &result.modelMetadata,
    );
    let mut models = Vec::new();
    for id in orderedIds {
        let meta = result.modelMetadata.get(&id).ok_or_else(unavailable)?;
        let spec = &meta["modelSpec"];
        if spec["id"] != id || !spec["type"].is_string() {
            return Err(unavailable());
        }
        if spec["type"] != "text" || super::isEmbedding(&id) {
            continue;
        }
        let defaults = official(meta["upstreamModelId"].as_str().unwrap_or(&id));
        let rawEndpoints = meta["supportedEndpoints"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let supported = meta["supportedProtocols"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| {
                matches!(
                    *s,
                    "openai-responses" | "openai-completions" | "anthropic-messages"
                )
            })
            .collect::<Vec<_>>();
        if meta["endpointConstrained"].as_bool() == Some(true)
            && !rawEndpoints.is_empty()
            && supported.is_empty()
        {
            continue;
        }
        let preferred = meta["preferredProtocol"]
            .as_str()
            .filter(|s| {
                matches!(
                    *s,
                    "openai-responses" | "openai-completions" | "anthropic-messages"
                )
            })
            .unwrap_or_else(|| {
                if !supported.is_empty() && !supported.contains(&protocol(defaults.preferred)) {
                    supported[0]
                } else {
                    protocol(defaults.preferred)
                }
            });
        let wire = if supported.is_empty() || supported.contains(&preferred) {
            preferred
        } else {
            supported[0]
        };
        let label = ["category", "group", "vendor"]
            .iter()
            .find_map(|key| meta[*key].as_str().map(str::trim).filter(|s| !s.is_empty()))
            .unwrap_or("站点模型");
        let mut model = json!({"modelId":id,"providerLabel":label,"label":spec["label"].as_str().unwrap_or(&id),"protocolMode":"auto","protocol":wire,"preferredProtocol":preferred,"streaming":spec["streaming"]==true,"toolCalls":spec["toolCalls"]==true,"reasoningLevels":spec["reasoningLevels"].as_array().filter(|a|!a.is_empty()).cloned().unwrap_or_else(||defaults.reasoningLevels.iter().map(|v|json!(v)).collect()),"contextWindow":spec["contextWindow"].as_u64().or(defaults.contextWindow.map(|v|v as u64)).unwrap_or(262144),"maxOutputTokens":defaults.maxOutputTokens.map(|v|v as u64).or(spec["maxOutputTokens"].as_u64()).unwrap_or(32768)});
        for k in [
            "category",
            "categoryOrder",
            "group",
            "groups",
            "vendor",
            "pricing",
            "isPrimary",
            "upstreamModelId",
        ] {
            if let Some(v) = meta.get(k) {
                model[k] = v.clone();
            }
        }
        if !supported.is_empty() {
            model["supportedProtocols"] = json!(supported);
        }
        models.push(model);
    }
    Ok(models)
}
impl ModelAuthority {
    /// 供 `modelCatalog.list` 等内部调用复用：合并当前账号网关文本模型、离线自定义供应商与 Magpie。
    pub(crate) async fn listTextCatalog(
        &self,
        local: bool,
        site: Option<Tenant>,
        fresh: bool,
    ) -> Result<Vec<Value>, TurnError> {
        let bridge = if local {
            magpie(self)?
        } else {
            disconnected("relay")
        };
        let mut custom = Vec::new();
        if local {
            for p in self
                .providers
                .list()
                .await
                .map_err(|_| unavailable())?
                .into_iter()
                .filter(|p| p.enabled && p.id != "magpie")
            {
                for m in p
                    .models
                    .into_iter()
                    .filter(|v| v.modelType == OfflineModelType::Text)
                {
                    let d = official(&m.id);
                    let wire = match p.protocol {
                        OfflineProviderProtocol::Anthropic => "anthropic-messages",
                        OfflineProviderProtocol::OpenaiResponses => "openai-responses",
                        OfflineProviderProtocol::OpenaiCompletions => "openai-completions",
                        OfflineProviderProtocol::Openai => protocol(d.preferred),
                    };
                    custom.push(json!({"providerLabel":p.name,"category":p.name,"customProviderId":p.id,"modelId":format!("custom:{}:{}",p.id,m.id),"label":if m.label.is_empty(){&m.id}else{&m.label},"protocol":wire,"streaming":m.streaming.unwrap_or(true),"toolCalls":m.toolCalls.unwrap_or(true),"contextWindow":m.contextWindow.or(d.contextWindow.map(|v|v as u64)).unwrap_or(262144),"maxOutputTokens":m.maxOutputTokens.or(d.maxOutputTokens.map(|v|v as u64)).unwrap_or(32768),"reasoningLevels":m.reasoningLevels.map(|v|json!(v)).unwrap_or_else(||json!(d.reasoningLevels))}));
                }
            }
            custom.extend(bridge["models"].as_array().into_iter().flatten().cloned());
        }
        let mut models = match self.account.listGatewayModels(site, fresh).await {
            Ok(r) => {
                if r.snapshot.issuer != self.account.issuer()
                    || r.user.id != r.snapshot.userId
                    || r.user.tenant != r.snapshot.tenant
                {
                    return Err(TurnError::forbidden("登录身份不匹配"));
                }
                online(r)?
            }
            Err(e) if e.status() == 401 => Vec::new(),
            Err(_) if !custom.is_empty() => Vec::new(),
            Err(e) => {
                return Err(TurnError::new(
                    StatusCode::from_u16(e.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
                    if e.status() == 403 {
                        "没有权限读取站点模型"
                    } else {
                        "服务暂时不可用，请稍后再试"
                    },
                ));
            }
        };
        models.extend(custom);
        Ok(models)
    }

    pub(crate) async fn listForPage(
        &self,
        local: bool,
        site: Option<Tenant>,
        probe: bool,
        ctx: &RequestContext,
    ) -> Result<Response, TurnError> {
        let bridge = if local {
            magpie(self)?
        } else {
            disconnected("relay")
        };
        let mut stale = false;
        let data = if probe {
            bridge.clone()
        } else {
            let mut custom = Vec::new();
            if local {
                for p in self
                    .providers
                    .list()
                    .await
                    .map_err(|_| unavailable())?
                    .into_iter()
                    .filter(|p| p.enabled && p.id != "magpie")
                {
                    for m in p
                        .models
                        .into_iter()
                        .filter(|v| v.modelType == OfflineModelType::Text)
                    {
                        let d = official(&m.id);
                        let wire = match p.protocol {
                            OfflineProviderProtocol::Anthropic => "anthropic-messages",
                            OfflineProviderProtocol::OpenaiResponses => "openai-responses",
                            OfflineProviderProtocol::OpenaiCompletions => "openai-completions",
                            OfflineProviderProtocol::Openai => protocol(d.preferred),
                        };
                        custom.push(json!({"providerLabel":p.name,"category":p.name,"customProviderId":p.id,"modelId":format!("custom:{}:{}",p.id,m.id),"label":if m.label.is_empty(){&m.id}else{&m.label},"protocol":wire,"streaming":m.streaming.unwrap_or(true),"toolCalls":m.toolCalls.unwrap_or(true),"contextWindow":m.contextWindow.or(d.contextWindow.map(|v|v as u64)).unwrap_or(262144),"maxOutputTokens":m.maxOutputTokens.or(d.maxOutputTokens.map(|v|v as u64)).unwrap_or(32768),"reasoningLevels":m.reasoningLevels.map(|v|json!(v)).unwrap_or_else(||json!(d.reasoningLevels))}));
                    }
                }
                custom.extend(bridge["models"].as_array().into_iter().flatten().cloned());
            }
            let mut models = match self.account.listGatewayModels(site, true).await {
                Ok(r) => {
                    if r.snapshot.issuer != self.account.issuer()
                        || r.user.id != r.snapshot.userId
                        || r.user.tenant != r.snapshot.tenant
                    {
                        return Err(TurnError::forbidden("登录身份不匹配"));
                    }
                    stale = r.stale == Some(true);
                    online(r)?
                }
                Err(e) if e.status() == 401 => Vec::new(),
                Err(e) if !custom.is_empty() => {
                    stale = e.status() != 403;
                    Vec::new()
                }
                Err(e) => {
                    return Err(TurnError::new(
                        StatusCode::from_u16(e.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
                        if e.status() == 403 {
                            "没有权限读取站点模型"
                        } else {
                            "服务暂时不可用，请稍后再试"
                        },
                    ));
                }
            };
            models.extend(custom);
            json!(models)
        };
        let mut response =
            Json(json!({"code":200,"data":data,"message":ctx.translate("成功")})).into_response();
        let headers = response.headers_mut();
        if stale {
            headers.insert(
                "x-coda-gateway-models",
                HeaderValue::from_static("unavailable"),
            );
        }
        for (key, field) in [
            ("x-coda-magpie-generation", "generation"),
            ("x-coda-magpie-default-model", "defaultModel"),
        ] {
            if let Some(s) = bridge[field].as_str()
                && let Ok(v) = HeaderValue::from_str(s)
            {
                headers.insert(key, v);
            }
        }
        Ok(response)
    }
}
