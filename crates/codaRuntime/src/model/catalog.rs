//! 文本目录的来源合并与投影。只返回模型元数据，调用时仍须逐轮重新授权。
use super::{CatalogDefaults, MagpieBridge, ModelAuthority, ModelProtocol, Tenant};
use axum::http::StatusCode;
use coda_contracts::RunOptionsThinkingLevel;
use coda_core::{
    desktopAccount::{AccountModels, GatewayModelsResult},
    modelId::{ModelEntry, resolveModelEntry},
    offlineProviders::{OfflineModelType, OfflineProviderProtocol},
    storage::ScopedFiles,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, sync::LazyLock};

type ModelGroup = (
    usize,
    usize,
    Vec<RunOptionsThinkingLevel>,
    Option<String>,
    Vec<String>,
);
static officialModels: LazyLock<Vec<ModelGroup>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/models.json")))
        .expect("内置模型目录无效")
});

pub(crate) fn official(upstream: &str) -> CatalogDefaults {
    let id = upstream.trim().to_lowercase();
    let find = |id: &str| officialModels.iter().find(|g| g.4.iter().any(|n| n == id));
    let tail = |id: &str| id.rfind('/').map_or(0, |p| p + 1);
    let settings = find(&id).or_else(|| find(&id[tail(&id)..]));
    let wire = id.split('@').next().unwrap_or(&id);
    let short = &wire[tail(wire)..];
    let preferred = find(wire)
        .or_else(|| find(short))
        .and_then(|g| g.3.as_deref());
    let responses = preferred.map_or_else(
        || {
            wire.split(['/', '-']).any(|part| part == "codex")
                || ["gpt-5", "gpt-6"].iter().any(|prefix| {
                    short
                        .strip_prefix(prefix)
                        .is_some_and(|s| s.is_empty() || s.starts_with(['.', '-']))
                })
        },
        |proto| proto == "openai-responses",
    );
    CatalogDefaults {
        preferred: Some(if responses {
            ModelProtocol::OpenAiResponses
        } else {
            ModelProtocol::OpenAiCompletions
        }),
        contextWindow: settings.map(|g| g.0),
        maxOutputTokens: settings.map(|g| g.1),
        reasoningLevels: settings.map(|g| g.2.clone()).unwrap_or_default(),
    }
}

#[derive(Debug)]
pub(crate) struct CatalogError {
    pub status: StatusCode,
    pub message: String,
}

/// 在文本目录里找已保存的模型。换过默认分组的旧编号按共用规则对回现在的条目，不能只比编号。
pub(crate) fn findTextModel<'a>(catalog: &'a [Value], requested: &str) -> Option<&'a Value> {
    resolveModelEntry(requested, catalog, |item| ModelEntry::of(item["modelId"].as_str().unwrap_or_default(), item))
}

pub(crate) struct TextCatalog {
    pub models: Vec<Value>,
    pub stale: bool,
    /// 还有关联站点没读到，过一会儿再取就有。
    pub pending: bool,
    pub bridge: Value,
}

fn unavailable() -> CatalogError {
    CatalogError {
        status: StatusCode::SERVICE_UNAVAILABLE,
        message: "服务暂时不可用，请稍后再试".to_owned(),
    }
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
fn magpie(auth: &ModelAuthority) -> Result<Value, CatalogError> {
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
fn online(result: GatewayModelsResult) -> Result<Vec<Value>, CatalogError> {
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
        let label = coda_core::desktopAccount::gatewayGroupTitle(Some(meta));
        let mut model = json!({"modelId":id,"providerLabel":label,"label":spec["label"].as_str().unwrap_or(&id),"protocolMode":"auto","protocol":wire,"preferredProtocol":preferred,"streaming":spec["streaming"]==true,"toolCalls":spec["toolCalls"]==true,"reasoningLevels":spec["reasoningLevels"].as_array().filter(|a|!a.is_empty()).cloned().unwrap_or_else(||defaults.reasoningLevels.iter().map(|v|json!(v)).collect()),"contextWindow":spec["contextWindow"].as_u64().or(defaults.contextWindow.map(|v|v as u64)).unwrap_or(262144),"maxOutputTokens":defaults.maxOutputTokens.map(|v|v as u64).or(spec["maxOutputTokens"].as_u64()).unwrap_or(32768)});
        for k in [
            "category",
            "categoryOrder",
            "sourceId",
            "sourceTenant",
            "sourceLabel",
            "sourceAccount",
            "sourceModelLabel",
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
    /// 探测只读桥接的公开目录，不拉取供应商或站点列表。
    pub(crate) fn magpieCatalog(&self, local: bool) -> Result<Value, CatalogError> {
        if local {
            magpie(self)
        } else {
            Ok(disconnected("relay"))
        }
    }

    pub(crate) async fn listTextCatalog(
        &self,
        local: bool,
        site: Option<Tenant>,
        fresh: bool,
    ) -> Result<Vec<Value>, CatalogError> {
        Ok(self.textCatalog(local, site, fresh, false).await?.models)
    }

    /// `partial` 表示调用方会看 `pending` 稍后再取，不必等慢的关联站点。
    pub(crate) async fn textCatalog(
        &self,
        local: bool,
        site: Option<Tenant>,
        fresh: bool,
        partial: bool,
    ) -> Result<TextCatalog, CatalogError> {
        let mut bridge = self.magpieCatalog(local)?;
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
        }
        if let Some(models) = bridge["models"].as_array_mut() {
            custom.append(models);
        }

        let account = self.account();
        let (mut models, stale, pending) = match account.listTextModels(site, fresh, partial).await {
            Ok(AccountModels { catalog: r, pending }) => {
                if r.snapshot.issuer != account.issuer()
                    || r.user.id != r.snapshot.userId
                    || r.user.tenant != r.snapshot.tenant
                {
                    return Err(CatalogError {
                        status: StatusCode::FORBIDDEN,
                        message: "登录身份不匹配".to_owned(),
                    });
                }
                let stale = r.stale == Some(true);
                (online(r)?, stale, pending)
            }
            Err(e) if e.status() == 401 => (Vec::new(), false, false),
            Err(e) if !custom.is_empty() => (Vec::new(), e.status() != 403, false),
            Err(e) => {
                return Err(CatalogError {
                    status: StatusCode::from_u16(e.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
                    message: if e.status() == 403 {
                        "没有权限读取站点模型".to_owned()
                    } else {
                        "服务暂时不可用，请稍后再试".to_owned()
                    },
                });
            }
        };
        models.extend(custom);
        Ok(TextCatalog { models, stale, pending, bridge })
    }
}
