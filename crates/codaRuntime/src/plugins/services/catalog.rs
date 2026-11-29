//! `modelCatalog.list`：复用 `ModelAuthority` 汇总网关文本模型、离线自定义供应商与 Magpie。
//! 若未配置 SSO 账号权威，则退回仅列出已启用的离线自定义文本供应商。
//! ACT: 服务调用的受信上下文尚未区分电脑本机与接力连接，目前默认包含本机离线供应商；
//! 受限回合在 `coda_host` 层已被 403 拒绝。
use super::common::{byStatus, unavailable};
use crate::{desktop::model::official, model::ModelAuthority};
use coda_contracts::HostFailure;
use coda_core::{
    model::ModelProtocol,
    offlineProviders::{OfflineModelType, OfflineProviderProtocol, OfflineProviderStore},
};
use serde_json::{Value, json};

pub(super) async fn list(
    model: Option<&ModelAuthority>,
    providers: Option<&OfflineProviderStore>,
) -> Result<Value, HostFailure> {
    if let Some(authority) = model {
        let models = authority
            .listTextCatalog(true, None, false)
            .await
            .map_err(|err| byStatus(i64::from(err.status.as_u16()), err.message))?;
        return Ok(Value::Array(models));
    }
    let Some(store) = providers else {
        return Err(unavailable("账号与供应商服务均未启用"));
    };
    let list = store
        .list()
        .await
        .map_err(|_| unavailable("服务暂时不可用，请稍后再试"))?;
    let mut custom = Vec::new();
    for p in list.into_iter().filter(|p| p.enabled && p.id != "magpie") {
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
                OfflineProviderProtocol::Openai => match d.preferred {
                    Some(ModelProtocol::AnthropicMessages) => "anthropic-messages",
                    Some(ModelProtocol::OpenAiResponses) => "openai-responses",
                    _ => "openai-completions",
                },
            };
            custom.push(json!({
                "providerLabel": p.name,
                "category": p.name,
                "customProviderId": p.id,
                "modelId": format!("custom:{}:{}", p.id, m.id),
                "label": if m.label.is_empty() { &m.id } else { &m.label },
                "protocol": wire,
                "streaming": m.streaming.unwrap_or(true),
                "toolCalls": m.toolCalls.unwrap_or(true),
                "contextWindow": m.contextWindow.or(d.contextWindow.map(|v| v as u64)).unwrap_or(262144),
                "maxOutputTokens": m.maxOutputTokens.or(d.maxOutputTokens.map(|v| v as u64)).unwrap_or(32768),
                "reasoningLevels": m.reasoningLevels.map(|v| json!(v)).unwrap_or_else(|| json!(d.reasoningLevels)),
            }));
        }
    }
    Ok(Value::Array(custom))
}
