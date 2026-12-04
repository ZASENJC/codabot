use super::super::{Caller, Control, Fail, Reply, guard, invalidField, providers, unavailable};
use crate::{dispatch::RequestSource, memory::MemoryError, tools::trimJs, turn::TurnError};
use axum::http::StatusCode;
use coda_core::offlineProviders::{OfflineModelType, OfflineProviderProtocol};
use serde_json::{Map, Value, json};

fn memFail(err: MemoryError) -> Fail {
    TurnError {
        status: StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        message: if err.status >= 500 {
            "服务暂时不可用，请稍后再试".into()
        } else {
            err.message
        },
        code: None,
    }
    .into()
}

pub(super) async fn status(control: &Control, caller: &Caller) -> Reply {
    guard::appRequest(caller)?;
    if let Some(ref model) = control.model {
        model.spawnIndexMemories(control.memory.clone());
    }

    let relayOnly = matches!(caller.source, RequestSource::Relay(_));
    let mut customEmbedding: Vec<Value> = Vec::new();
    let mut customText: Vec<Value> = Vec::new();
    if !relayOnly {
        let list = control.providers.list().await.map_err(providers::fail)?;
        for provider in list {
            if !provider.enabled {
                continue;
            }
            for model in provider.models {
                let id = format!("custom:{}:{}", provider.id, model.id);
                if model.modelType == OfflineModelType::Embedding {
                    if provider.protocol != OfflineProviderProtocol::Anthropic {
                        customEmbedding.push(json!({
                            "modelId": id,
                            "label": model.label,
                            "providerLabel": provider.name,
                        }));
                    }
                } else if model.modelType == OfflineModelType::Text {
                    customText.push(json!({
                        "modelId": id,
                        "label": model.label,
                        "providerLabel": provider.name,
                    }));
                }
            }
        }
    }

    let mut embeddingModels: Vec<Value> = Vec::new();
    let mut consolidationModels: Vec<Value> = Vec::new();
    let mut gatewayError: Option<String> = None;
    if let Some(account) = &control.account {
        match account.listGatewayModels(None, false).await {
            Ok(result) => {
                for id in result.modelIds {
                    if crate::model::isEmbedding(&id) {
                        embeddingModels.push(json!({
                            "modelId": id,
                            "label": id,
                            "providerLabel": "账号模型",
                        }));
                    } else {
                        consolidationModels.push(json!({
                            "modelId": id,
                            "label": id,
                            "providerLabel": "账号模型",
                        }));
                    }
                }
                if result.stale == Some(true) {
                    gatewayError = Some("服务暂时不可用，请稍后再试".into());
                }
            }
            Err(error) => {
                if error.status() != 401 {
                    gatewayError = Some(if error.status() >= 500 {
                        "服务暂时不可用，请稍后再试".into()
                    } else {
                        error.message().to_owned()
                    });
                }
            }
        }
    }
    embeddingModels.extend(customEmbedding);
    consolidationModels.extend(customText);

    let settingsStore = control.settings.clone();
    let memory = control.memory.clone();
    let data = tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let root = settingsStore.read().map_err(super::storeFail)?;
        let config = crate::memory::parseSettingsConfig(&Value::Object(root));
        let (explicitCount, durableCount, ephemeralCount) =
            memory.countActiveByTier().map_err(memFail)?;
        let totalAll = memory.countMemories().map_err(memFail)?;
        let embStats = if let Some(ref modelId) = config.embeddingModel {
            Some(memory.embeddingStats(modelId).map_err(memFail)?)
        } else {
            None
        };
        let consolidator = crate::memory::readConsolidatorStatus(memory.memoryDirectory());
        let running = crate::memory::isConsolidating();

        let mut out = json!({
            "config": {
                "enabled": config.enabled,
                "embeddingModelId": config.embeddingModel,
                "consolidationModelId": config.consolidationModel,
                "consolidationInterval": config.consolidationInterval,
                "ephemeralRetentionDays": config.ephemeralRetentionDays,
            },
            "consolidationModels": consolidationModels,
            "embeddingModels": embeddingModels,
            "counts": {
                "explicit": explicitCount,
                "durable": durableCount,
                "ephemeral": ephemeralCount,
                "totalHistory": totalAll,
            },
            "consolidator": {
                "running": running,
                "lastRunAt": consolidator.lastRunAt,
                "lastSessionCount": consolidator.lastSessionCount,
                "lastPromotedCount": consolidator.lastPromotedCount,
                "lastPrunedCount": consolidator.lastPrunedCount,
                "lastError": consolidator.lastError,
            },
        });
        if let Some(stats) = embStats {
            out["embeddingStats"] = json!({
                "indexed": stats.indexed.unwrap_or(0),
                "total": stats.total,
                "ephemeralIndexed": stats.ephemeralIndexed,
                "ephemeralTotal": stats.ephemeralTotal,
            });
        }
        if let Some(err) = gatewayError {
            out["gatewayError"] = Value::String(err);
        }
        Ok(out)
    })
    .await
    .map_err(|_| unavailable())??;

    Ok((data, "获取成功"))
}

pub(super) async fn consolidate(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    super::super::strictObject(input, &["botFile"])?;
    let botFile = match input.get("botFile") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => {
            let trimmed = trimJs(raw);
            if trimmed.is_empty() {
                None
            } else if trimmed == "__shared__" || crate::routes::bot::registry::isValidBotFile(trimmed)
            {
                Some(trimmed.to_owned())
            } else {
                return Err(invalidField("botFile"));
            }
        }
        _ => return Err(invalidField("botFile")),
    };
    let localOwner = !matches!(caller.source, RequestSource::Relay(_));
    let out = crate::memory::runConsolidation(control.desktopHost.clone(), botFile, localOwner)
        .await
        .map_err(memFail)?;
    Ok((out, "记忆整理已完成"))
}

pub(super) async fn entries(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    let view = input
        .get("view")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| matches!(*s, "high" | "sessions" | "ephemeral"))
        .unwrap_or("high")
        .to_owned();
    let scope = input
        .get("scope")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let query = input
        .get("query")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 200)
        .map(str::to_owned);
    let limit = input
        .get("limit")
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
        })
        .map_or(80usize, |n| (n as usize).clamp(1, 200));

    let memory = control.memory.clone();
    let data = tokio::task::spawn_blocking(move || {
        memory.listExplorerView(&view, scope.as_deref(), query.as_deref(), limit)
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(memFail)?;

    Ok((data, "获取成功"))
}

pub(super) async fn promote(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    super::super::strictObject(input, &["action", "id", "tier", "content", "why"])?;
    let action = input
        .get("action")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| matches!(*s, "promote" | "edit" | "delete"))
        .ok_or_else(|| invalidField("action"))?
        .to_owned();
    let id = input
        .get("id")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| !s.is_empty() && s.len() <= 64)
        .ok_or_else(|| invalidField("id"))?
        .to_owned();
    let tier = match input.get("tier") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let t = trimJs(s);
            if matches!(t, "S" | "A" | "explicit" | "durable") {
                Some(t.to_owned())
            } else {
                return Err(invalidField("tier"));
            }
        }
        _ => return Err(invalidField("tier")),
    };
    let content = match input.get("content") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let t = trimJs(s);
            if t.is_empty() || t.encode_utf16().count() > 500 {
                return Err(invalidField("content"));
            }
            Some(t.to_owned())
        }
        _ => return Err(invalidField("content")),
    };
    let why = match input.get("why") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let t = trimJs(s);
            if t.encode_utf16().count() > 200 {
                return Err(invalidField("why"));
            }
            (!t.is_empty()).then(|| t.to_owned())
        }
        _ => return Err(invalidField("why")),
    };

    let host = control.desktopHost.clone();
    let memory = control.memory.clone();
    let data = tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let (affectedScope, out) = memory
            .mutateEntryByAdmin(
                &action,
                &id,
                tier.as_deref(),
                content.as_deref(),
                why.as_deref(),
            )
            .map_err(memFail)?;
        if let Some(scope) = affectedScope
            && let Ok(home) = host.ensureBotHome()
        {
            if scope == "owner" {
                let _ = memory.exportArchiveToDisk(&home, None, "全局共享");
            } else if let Some(botFile) = scope.strip_prefix("agent:") {
                let botName = host
                    .listBotSummariesSync(&home, false)
                    .ok()
                    .and_then(|list| {
                        list.into_iter()
                            .find(|b| b["file"].as_str() == Some(botFile))
                            .and_then(|b| b["name"].as_str().map(str::to_owned))
                    })
                    .unwrap_or_default();
                let _ = memory.exportArchiveToDisk(&home, Some(botFile), &botName);
            }
        }
        Ok(out)
    })
    .await
    .map_err(|_| unavailable())??;

    if let Some(ref model) = control.model {
        model.spawnIndexMemories(control.memory.clone());
    }
    Ok((data, "操作成功"))
}
