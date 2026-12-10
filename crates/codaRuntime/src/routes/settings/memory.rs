use super::super::{
    Caller, Control, Fail, Reply, guard, invalidField, providers, unavailable,
    workspace::{avatarDirectoryGuard, resolveWorkspace},
};
use crate::{
    dispatch::RequestSource,
    memory::{
        ArchiveTarget, MemoryError, MemoryStore, isScienceWorkspaceDir,
        migrateTargetSkillsToGlobal, workspaceMemoryIdentity,
    },
    routes::bot::{crud::findBotSync, registry::isValidBotFile},
    tools::trimJs,
    turn::TurnError,
};
use axum::http::StatusCode;
use coda_core::offlineProviders::{OfflineModelType, OfflineProviderProtocol};
use serde_json::{Map, Value, json};
use std::{collections::HashSet, path::Path, sync::Arc};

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

pub(crate) fn readProjectDisplayName(dir: &Path) -> String {
    if let Ok(scoped) = coda_core::storage::ScopedFiles::openUnleased(dir) {
        for rel in [".coda/science/project.json", ".coda.json"] {
            if let Ok(bytes) = scoped.read(rel, 64 * 1024)
                && let Ok(val) = serde_json::from_slice::<Value>(&bytes)
                && let Some(name) = val["name"].as_str().map(str::trim).filter(|s| !s.is_empty())
            {
                return name.to_owned();
            }
        }
    }
    dir.file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("工作区")
        .to_owned()
}

/// 统一解析请求指向的目标记忆库与 `ArchiveTarget`（Bot 会话、Harness 工程工作区或垂直隔离的 Science 论文工作区）。
fn resolveTargetAndStore(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<(Arc<MemoryStore>, ArchiveTarget), Fail> {
    let kind = input
        .get("kind")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| !s.is_empty())
        .unwrap_or("bot");
    let leaseOwned = lease.map(str::to_owned);

    match kind {
        "bot" => {
            let file = input
                .get("file")
                .or_else(|| input.get("botFile"))
                .and_then(Value::as_str)
                .map(trimJs)
                .filter(|s| isValidBotFile(s))
                .ok_or_else(|| invalidField("file"))?;
            let home = control.desktopHost.ensureBotHome()?;
            let (bot, _) = findBotSync(&control.desktopHost, &home, file)?;
            if bot.get("members").is_some() {
                return Err(TurnError::bad("群聊不支持单会话记忆档案").into());
            }
            let botName = bot["name"].as_str().unwrap_or("对话");
            Ok((
                control.memory.clone(),
                ArchiveTarget::botSession(&home, file, botName),
            ))
        }
        "workspace" => {
            let rawDir = input
                .get("directory")
                .and_then(Value::as_str)
                .map(trimJs)
                .filter(|s| !s.is_empty() && s.len() <= 4096)
                .ok_or_else(|| invalidField("directory"))?;
            avatarDirectoryGuard(&control.bots, caller, rawDir)?;
            let dir = resolveWorkspace(&control.data, &control.bots, caller, rawDir)?;
            if isScienceWorkspaceDir(&dir) {
                return Err(TurnError::forbidden(
                    "该目录为论文工作区，请在 Coda for Science 中管理其垂直隔离记忆",
                )
                .into());
            }
            let (wsId, fallbackName) = workspaceMemoryIdentity(&dir).map_err(memFail)?;
            let displayName = {
                let manifestName = readProjectDisplayName(&dir);
                if manifestName.is_empty() {
                    fallbackName
                } else {
                    manifestName
                }
            };
            control.memory.registerWorkspace(&wsId, &dir, &displayName);
            Ok((
                control.memory.clone(),
                ArchiveTarget::harnessWorkspace(&dir, &wsId, &displayName).withLease(leaseOwned),
            ))
        }
        "science" => {
            let rawDir = input
                .get("directory")
                .and_then(Value::as_str)
                .map(trimJs)
                .filter(|s| !s.is_empty() && s.len() <= 4096)
                .ok_or_else(|| invalidField("directory"))?;
            avatarDirectoryGuard(&control.bots, caller, rawDir)?;
            let dir = resolveWorkspace(&control.data, &control.bots, caller, rawDir)?;
            let displayName = readProjectDisplayName(&dir);
            let sciStore = control
                .desktopHost
                .scienceMemoryStore(&dir)
                .map_err(|e| TurnError::bad(&e.to_string()))?;
            Ok((
                sciStore,
                ArchiveTarget::scienceWorkspace(&dir, &displayName).withLease(leaseOwned),
            ))
        }
        // QQ 会话独立记忆库（docs/imConnectorDesign.md §7.5）：`directory` 为 `QQ记忆/` 下的会话目录名。
        #[cfg(feature = "bot")]
        "qqChat" => {
            let name = input
                .get("directory")
                .and_then(Value::as_str)
                .map(trimJs)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| invalidField("directory"))?;
            let (dir, displayName, features) =
                crate::qqChatMemory::resolvePanelTarget(&control.desktopHost, name)
                    .map_err(|e| TurnError::bad(&format!("{e:#}")))?;
            let store = control
                .desktopHost
                .qqChatMemoryStore(&dir, features.vector)
                .map_err(|e| TurnError::bad(&e.to_string()))?;
            Ok((store, ArchiveTarget::qqChat(&dir, &displayName, features.skills)))
        }
        _ => Err(invalidField("kind")),
    }
}

pub(super) async fn status(control: &Control, caller: &Caller) -> Reply {
    guard::appRequest(caller)?;
    if let Some(ref model) = control.model {
        model.spawnIndexMemories(control.memory.clone(), caller.allowLocalCustom());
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

    // ACT: Rust 网关 MVP 仅开放文本模型，线上账号向量模型待第二期补齐；此处只列离线自定义供应商向量模型。
    let embeddingModels: Vec<Value> = customEmbedding;
    let mut consolidationModels: Vec<Value> = Vec::new();
    let mut gatewayError: Option<String> = None;
    if let Some(account) = &control.account {
        match account.listGatewayModels(None, false).await {
            Ok(result) => {
                let orderedIds = coda_core::desktopAccount::dedupAndSortGatewayModels(
                    &result.modelIds,
                    &result.modelMetadata,
                );
                for id in orderedIds {
                    if crate::model::isEmbedding(&id) {
                        continue;
                    }
                    let meta = result.modelMetadata.get(&id);
                    let isText = meta
                        .and_then(|m| {
                            m.get("mediaType")
                                .and_then(Value::as_str)
                                .or_else(|| m.get("modelSpec").and_then(|s| s.get("type")).and_then(Value::as_str))
                        })
                        .unwrap_or("text")
                        == "text";
                    if !isText {
                        continue;
                    }
                    if let Some(m) = meta {
                        let rawEndpoints = m["supportedEndpoints"]
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or_default();
                        let desktopSupported = m["supportedProtocols"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .any(|s| {
                                matches!(
                                    s,
                                    "openai-responses"
                                        | "openai-completions"
                                        | "anthropic-messages"
                                )
                            });
                        if m["endpointConstrained"].as_bool() == Some(true)
                            && !rawEndpoints.is_empty()
                            && !desktopSupported
                        {
                            continue;
                        }
                    }
                    let label = meta
                        .and_then(|m| m.get("modelSpec"))
                        .and_then(|s| s.get("label"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&id);
                    let mut item = serde_json::Map::new();
                    item.insert("modelId".into(), json!(id));
                    item.insert("label".into(), json!(label));
                    item.insert("providerLabel".into(), json!("账号模型"));
                    if let Some(isPrimary) = meta.and_then(|m| m.get("isPrimary")).and_then(Value::as_bool) {
                        item.insert("isPrimary".into(), json!(isPrimary));
                    }
                    if let Some(upstream) = meta
                        .and_then(|m| m.get("upstreamModelId"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        item.insert("upstreamModelId".into(), json!(upstream));
                    }
                    consolidationModels.push(Value::Object(item));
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
        let sidecar = memory.sidecarStatus();

        let mut out = json!({
            "config": {
                "enabled": config.enabled,
                "embeddingModelId": config.embeddingModel,
                "extractorModelId": config.extractorModel,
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
            "sidecar": {
                "lastIssue": sidecar.lastIssue,
                "lastIssueAt": sidecar.lastIssueAt,
                "lastSuccessAt": sidecar.lastSuccessAt,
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

pub(super) async fn archiveGet(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    let (store, target) = resolveTargetAndStore(control, caller, lease, input)?;
    let storeForRead = store.clone();
    let view = tokio::task::spawn_blocking(move || storeForRead.readTargetMemoryView(&target))
        .await
        .map_err(|_| unavailable())?
        .map_err(memFail)?;
    if let Some(ref model) = control.model {
        model.spawnIndexMemoriesWithLease(
            store,
            caller.allowLocalCustom(),
            lease.map(str::to_owned),
        );
    }
    Ok((view, "获取成功"))
}

pub(super) async fn archiveSave(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    super::super::strictObject(input, &["kind", "file", "directory", "content", "revision"])?;
    let content = input
        .get("content")
        .and_then(Value::as_str)
        .filter(|s| s.encode_utf16().count() <= 40_000)
        .ok_or_else(|| invalidField("content"))?
        .to_owned();
    let revision = input
        .get("revision")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| {
            s.is_empty() || (s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        })
        .ok_or_else(|| invalidField("revision"))?
        .to_owned();

    let (store, target) = resolveTargetAndStore(control, caller, lease, input)?;
    let storeForWrite = store.clone();
    let saved = tokio::task::spawn_blocking(move || {
        storeForWrite.saveTargetMemoryDocument(&target, &content, &revision)
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(memFail)?;

    if let Some(ref model) = control.model {
        model.spawnIndexMemoriesWithLease(
            store,
            caller.allowLocalCustom(),
            lease.map(str::to_owned),
        );
    }
    Ok((saved, "记忆档案已保存"))
}

pub(super) async fn skillCopy(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    super::super::strictObject(input, &["kind", "file", "directory", "slug"])?;
    let slug = input
        .get("slug")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| !s.is_empty() && s.len() <= 96 && s.chars().all(|c| c.is_ascii_alphanumeric()))
        .ok_or_else(|| invalidField("slug"))?
        .to_owned();
    let (_, target) = resolveTargetAndStore(control, caller, lease, input)?;
    if target.isScience {
        return Err(TurnError::forbidden("论文工作区记忆严格垂直隔离，不支持跨出本工作区共享").into());
    }
    if target.ownsStore() {
        return Err(TurnError::forbidden("QQ 会话沉淀的技能只在本会话用，不复制到全局").into());
    }
    let dataDir = control.data.clone();
    let copied = tokio::task::spawn_blocking(move || {
        let mut slugs = HashSet::new();
        slugs.insert(slug);
        migrateTargetSkillsToGlobal(&target, &dataDir, &slugs)
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(memFail)?;
    Ok((json!({ "copied": copied }), "操作成功"))
}

pub(super) async fn consolidate(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    super::super::strictObject(input, &["kind", "botFile", "file", "directory"])?;
    let localOwner = caller.allowLocalCustom();

    let kindOpt = input
        .get("kind")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| !s.is_empty());

    if matches!(kindOpt, Some("workspace" | "science" | "qqChat")) {
        let (store, target) = resolveTargetAndStore(control, caller, lease, input)?;
        let out = crate::memory::runTargetConsolidation(
            control.desktopHost.clone(),
            store,
            target,
            localOwner,
        )
        .await
        .map_err(memFail)?;
        return Ok((out, "记忆整理已完成"));
    }

    let botFile = match input.get("botFile").or_else(|| input.get("file")) {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => {
            let trimmed = trimJs(raw);
            if trimmed.is_empty() {
                None
            } else if trimmed == "__shared__"
                || trimmed.starts_with("workspace:ws-")
                || isValidBotFile(trimmed)
            {
                Some(trimmed.to_owned())
            } else {
                return Err(invalidField("botFile"));
            }
        }
        _ => return Err(invalidField("botFile")),
    };
    let out = crate::memory::runConsolidation(
        control.desktopHost.clone(),
        botFile,
        localOwner,
        lease.map(str::to_owned),
    )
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
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    super::super::strictObject(
        input,
        &["action", "id", "tier", "content", "why", "kind", "directory"],
    )?;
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

    let explicitTarget = match input.get("kind").and_then(Value::as_str).map(trimJs) {
        Some("science" | "workspace" | "qqChat") => {
            Some(resolveTargetAndStore(control, caller, lease, input)?)
        }
        Some("bot" | "") | None => None,
        Some(_) => return Err(invalidField("kind")),
    };

    let host = control.desktopHost.clone();
    let (targetStore, explicitArchive) = match explicitTarget {
        Some((st, tgt)) => (st, Some(tgt)),
        None => (control.memory.clone(), None),
    };
    let storeForMut = targetStore.clone();
    let leaseOwned = lease.map(str::to_owned);

    let data = tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let expectedScope = explicitArchive.as_ref().map(|t| t.scope.clone());
        let archiveTarget = if let Some(tgt) = explicitArchive {
            Some(tgt)
        } else if let Some(existingScope) = storeForMut.entryScope(&id).map_err(memFail)? {
            if existingScope.starts_with("workspace:") {
                storeForMut
                    .resolveWorkspaceArchiveTarget(&existingScope)
                    .map(|t| t.withLease(leaseOwned.clone()))
            } else if let Ok(home) = host.ensureBotHome() {
                if existingScope == "owner" {
                    Some(ArchiveTarget::sharedOwner(&home))
                } else if let Some(botFile) = existingScope.strip_prefix("agent:") {
                    let botName = host
                        .listBotSummariesSync(&home, false)
                        .ok()
                        .and_then(|list| {
                            list.into_iter()
                                .find(|b| b["file"].as_str() == Some(botFile))
                                .and_then(|b| b["name"].as_str().map(str::to_owned))
                        })
                        .unwrap_or_default();
                    Some(ArchiveTarget::botSession(&home, botFile, &botName))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        if let Some(ref tgt) = archiveTarget {
            tgt.assertWriteLease().map_err(memFail)?;
            let _ = storeForMut.reconcileTargetIfPresent(tgt);
        }

        let (_, out) = storeForMut
            .mutateEntryByAdmin(
                &action,
                &id,
                tier.as_deref(),
                content.as_deref(),
                why.as_deref(),
                expectedScope.as_deref(),
                archiveTarget.as_ref(),
            )
            .map_err(memFail)?;
        Ok(out)
    })
    .await
    .map_err(|_| unavailable())??;

    if let Some(ref model) = control.model {
        model.spawnIndexMemoriesWithLease(
            targetStore,
            caller.allowLocalCustom(),
            lease.map(str::to_owned),
        );
    }
    Ok((data, "操作成功"))
}
