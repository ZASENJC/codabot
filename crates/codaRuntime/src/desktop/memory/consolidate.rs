//! 桌面端编排周期与手动记忆整理，负责枚举目标、核对来源与选择模型。
use crate::{
    desktop::DesktopHost,
    media::tasks::readProjectManifestAllowOffline,
    memory::{
        ArchiveTarget, MemoryConfig, MemoryError, MemoryResult, MemoryStore,
        consolidate::{ConsolidateGuard, writeConsolidatorStatus},
        isConsolidating, readConsolidatorStatus,
    },
    model::{
        BoundModel, CatalogDefaults, ModelAuthority, ModelInputs, ModelSelection, ProjectBinding,
        ProviderCatalog, official,
    },
    tools::trimJs,
};
use chrono::{DateTime, SecondsFormat, Utc};
use coda_core::model::DeviceAccess;
use coda_kernel::embedded::{BoxFuture, CancellationToken};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

fn intervalDuration(interval: &str) -> Option<chrono::Duration> {
    match interval {
        "daily" => Some(chrono::Duration::hours(24)),
        "every3d" => Some(chrono::Duration::hours(72)),
        "weekly" => Some(chrono::Duration::days(7)),
        "biweekly" => Some(chrono::Duration::days(14)),
        "manual" => None,
        _ => Some(chrono::Duration::days(7)),
    }
}

/// 后台整理与 QQ 群聊记录提炼共用的模型绑定输入（不在任何对话回合里）。
pub(crate) struct ConsolidationModelInputs {
    home: PathBuf,
    modelId: String,
    localOwner: bool,
}

impl ConsolidationModelInputs {
    pub(crate) fn new(home: PathBuf, modelId: String, localOwner: bool) -> Self {
        Self {
            home,
            modelId,
            localOwner,
        }
    }
}

impl ModelInputs for ConsolidationModelInputs {
    fn current(&self) -> BoxFuture<'_, anyhow::Result<ModelSelection>> {
        Box::pin(async {
            let modelId = self.modelId.clone();
            let provider = modelId
                .strip_prefix("custom:")
                .map(|rest| -> anyhow::Result<String> {
                    let (id, model) = rest
                        .split_once(':')
                        .ok_or_else(|| anyhow::anyhow!("自定义模型标识无效"))?;
                    anyhow::ensure!(!id.is_empty() && !model.is_empty(), "自定义模型标识无效");
                    Ok(id.to_owned())
                })
                .transpose()?;
            let project = match readProjectManifestAllowOffline(&self.home) {
                Ok(proj) => ProjectBinding {
                    projectId: proj.projectId,
                    cloud: proj.origin == "cloud",
                    siteId: proj.boundSiteId,
                    userId: proj.userId,
                },
                Err(_) => ProjectBinding {
                    projectId: Uuid::nil().to_string(),
                    cloud: false,
                    siteId: None,
                    userId: None,
                },
            };
            Ok(ModelSelection {
                modelId,
                customProviderId: provider,
                project,
                device: if self.localOwner {
                    DeviceAccess::LocalOwner
                } else {
                    DeviceAccess::Remote
                },
            })
        })
    }
    fn official(&self, upstream: &str) -> CatalogDefaults {
        official(upstream)
    }
    fn providerCatalog(&self, _: &str, _: &str, _: u64, _: &str) -> ProviderCatalog {
        ProviderCatalog::default()
    }
}

async fn resolveConsolidationModelId(
    host: &DesktopHost,
    configured: Option<&str>,
    localOwner: bool,
) -> Result<Option<String>, MemoryError> {
    if let Some(explicit) = configured.map(trimJs).filter(|s| !s.is_empty()) {
        if explicit.starts_with("custom:") && !localOwner {
            return Err(MemoryError::new(
                403,
                "远端连接不能调用本机自定义记忆整理模型",
            ));
        }
        return Ok(Some(explicit.to_owned()));
    }
    if let Ok(settings) = crate::settings::readJson(host.dataDir(), "settings.json")
        && let Some(lastId) = settings["settings"]["botLastModel"]["modelId"]
            .as_str()
            .map(trimJs)
            .filter(|s| !s.is_empty())
        && (!lastId.starts_with("custom:") || localOwner)
    {
        return Ok(Some(lastId.to_owned()));
    }
    if let Some(authority) = host.model()
        && let Ok(res) = authority.account().listGatewayModels(None, false).await
    {
        let found = res
            .modelIds
            .into_iter()
            .find(|id| !crate::model::isEmbedding(id));
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

async fn openConsolidationModel(
    authority: Option<&ModelAuthority>,
    manifestDir: &Path,
    modelId: Option<&str>,
    localOwner: bool,
    cancel: &CancellationToken,
) -> Option<BoundModel> {
    if cancel.is_cancelled() {
        return None;
    }
    let authority = authority?;
    let inputs = Arc::new(ConsolidationModelInputs::new(
        manifestDir.to_path_buf(),
        modelId?.to_owned(),
        localOwner,
    ));
    tokio::time::timeout(
        Duration::from_secs(20),
        authority.open(inputs, &manifestDir.to_string_lossy(), cancel),
    )
    .await
    .ok()?
    .ok()
}

/// 由 `BotScheduler` 独立后台单飞任务调用：仅当记忆开启、非手动模式、无活跃对话且已满设定周期时静默执行。
pub async fn tickIfDue(host: &Arc<DesktopHost>, startedAt: Instant, cancel: CancellationToken) {
    if cancel.is_cancelled()
        || isConsolidating()
        || host.hasAnyActiveRuns()
        || startedAt.elapsed() < Duration::from_secs(120)
    {
        return;
    }
    let store = host.memory();
    let Ok(config) = store.currentConfig() else {
        return;
    };
    if !config.enabled {
        return;
    }
    let Some(interval) = intervalDuration(&config.consolidationInterval) else {
        return;
    };
    let isDue = |memoryDir: &std::path::Path| {
        readConsolidatorStatus(memoryDir)
            .lastRunAt
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .is_none_or(|last| Utc::now() - last.with_timezone(&Utc) >= interval)
    };
    if isDue(store.memoryDirectory()) {
        let _ = runConsolidationWithCancel(host.clone(), None, true, None, cancel.clone()).await;
    }
    // QQ 会话独立记忆库按各自的上次整理时间排期（docs/imConnectorDesign.md §7.5）。
    #[cfg(feature = "bot")]
    {
        let hostForTargets = host.clone();
        let targets = tokio::task::spawn_blocking(move || {
            crate::qqChatMemory::consolidationTargets(&hostForTargets)
        })
        .await
        .unwrap_or_default();
        for (chatStore, target) in targets {
            if cancel.is_cancelled() || host.hasAnyActiveRuns() {
                break;
            }
            if isDue(chatStore.memoryDirectory()) {
                let _ = runTargetConsolidation(host.clone(), chatStore, target, true).await;
            }
        }
    }
}

/// 针对单个显式 `ArchiveTarget`（如 Harness 工作区或 Science 独立论文工作区）执行立即整理（共用同一整理引擎）。
pub async fn runTargetConsolidation(
    host: Arc<DesktopHost>,
    store: Arc<MemoryStore>,
    target: ArchiveTarget,
    localOwner: bool,
) -> MemoryResult<Value> {
    if target.requiresWorkspaceLease() {
        target.assertWriteLease()?;
    }
    let Some(_guard) = ConsolidateGuard::acquire() else {
        return Ok(json!({
            "running": true,
            "started": false,
            "status": readConsolidatorStatus(store.memoryDirectory()),
        }));
    };

    let config = store.currentConfig()?;
    configCheck(&config)?;

    let promotedCount =
        store.promoteFrequentEphemerals(Some(&target.scope), target.leaseClient.as_deref())?;
    let modelId =
        resolveConsolidationModelId(&host, config.consolidationModel.as_deref(), localOwner)
            .await?;
    let cancel = CancellationToken::new();

    let mut lastError: Option<String> = None;
    let mut consolidatedSessions = 0usize;
    let openModel = openConsolidationModel(
        host.model(),
        &target.rootDir,
        modelId.as_deref(),
        localOwner,
        &cancel,
    );
    match store
        .consolidateSingleTarget(&target, None, openModel, &cancel)
        .await
    {
        Ok(true) => consolidatedSessions = 1,
        Ok(false) => {}
        Err(err) => {
            if target.requiresWorkspaceLease() && target.assertWriteLease().is_err() {
                return Err(err);
            }
            lastError = Some(err.message);
        }
    }

    if target.requiresWorkspaceLease() {
        target.assertWriteLease()?;
    }
    let prunedCount = store.pruneExpiredEphemeralWithLease(target.leaseClient.as_deref())?;
    if target.requiresWorkspaceLease() {
        target.assertWriteLease()?;
    }
    if let Some(authority) = host.model() {
        store.spawnIndexMemories(authority, localOwner, target.leaseClient.clone());
    }

    if target.requiresWorkspaceLease() {
        target.assertWriteLease()?;
    }
    let nowIso = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut nextStatus = readConsolidatorStatus(store.memoryDirectory());
    if target.ownsStore() || nextStatus.lastRunAt.is_none() {
        nextStatus.lastRunAt = Some(nowIso);
    }
    nextStatus.lastSessionCount = consolidatedSessions;
    nextStatus.lastPromotedCount = promotedCount;
    nextStatus.lastPrunedCount = prunedCount;
    nextStatus.lastError = lastError;
    writeConsolidatorStatus(store.memoryDirectory(), Some(&target), &nextStatus)?;

    Ok(json!({
        "running": false,
        "started": true,
        "consolidatedSessions": consolidatedSessions,
        "promotedCount": promotedCount,
        "prunedCount": prunedCount,
        "status": nextStatus,
    }))
}

/// 执行全局或指定 Bot 会话 / 工作区的记忆整理（单飞互斥）。
pub async fn runConsolidation(
    host: Arc<DesktopHost>,
    targetBotFile: Option<String>,
    localOwner: bool,
    leaseClient: Option<String>,
) -> MemoryResult<Value> {
    runConsolidationWithCancel(
        host,
        targetBotFile,
        localOwner,
        leaseClient,
        CancellationToken::new(),
    )
    .await
}

async fn runConsolidationWithCancel(
    host: Arc<DesktopHost>,
    targetBotFile: Option<String>,
    localOwner: bool,
    leaseClient: Option<String>,
    cancel: CancellationToken,
) -> MemoryResult<Value> {
    let Some(_guard) = ConsolidateGuard::acquire() else {
        return Ok(json!({
            "running": true,
            "started": false,
            "status": readConsolidatorStatus(host.memory().memoryDirectory()),
        }));
    };

    let store = host.memory().clone();
    let config = store.currentConfig()?;
    configCheck(&config)?;

    let hostForBots = host.clone();
    let (botHome, allBots) = tokio::task::spawn_blocking(move || -> MemoryResult<_> {
        let home = hostForBots
            .ensureBotHome()
            .map_err(|e| MemoryError::new(e.status.as_u16(), e.message))?;
        let summaries = hostForBots
            .listBotSummariesSync(&home, false)
            .map_err(|e| MemoryError::new(e.status.as_u16(), e.message))?;
        let singleBots: Vec<(String, String)> = summaries
            .into_iter()
            .filter(|b| b.get("members").is_none())
            .filter_map(|b| {
                let file = b["file"].as_str()?.to_owned();
                let name = b["name"].as_str().unwrap_or("对话").to_owned();
                Some((file, name))
            })
            .collect();
        Ok((home, singleBots))
    })
    .await
    .map_err(|_| MemoryError::new(503, "读取会话列表失败"))??;

    let scopeFilter = targetBotFile.as_deref().map(|f| {
        if f == "__shared__" {
            "owner".to_owned()
        } else if f.starts_with("workspace:") {
            f.to_owned()
        } else {
            format!("agent:{f}")
        }
    });
    let promotedCount =
        store.promoteFrequentEphemerals(scopeFilter.as_deref(), leaseClient.as_deref())?;

    let targets: Vec<ArchiveTarget> = if let Some(ref onlyFile) = targetBotFile {
        if onlyFile == "__shared__" {
            vec![ArchiveTarget::sharedOwner(&botHome)]
        } else if onlyFile.starts_with("workspace:") {
            let Some(wsTarget) = store.resolveWorkspaceArchiveTarget(onlyFile) else {
                return Err(MemoryError::new(404, "指定的工作区未登记或目录不存在"));
            };
            let leased = wsTarget.withLease(leaseClient.clone());
            leased.assertWriteLease()?;
            vec![leased]
        } else {
            let Some((_, name)) = allBots.iter().find(|(f, _)| f == onlyFile) else {
                return Err(MemoryError::new(404, "指定的会话不存在"));
            };
            vec![ArchiveTarget::botSession(&botHome, onlyFile, name)]
        }
    } else {
        store
            .collectDirtyTargets(&botHome, &allBots)?
            .into_iter()
            .map(|t| {
                if t.requiresWorkspaceLease() {
                    t.withLease(leaseClient.clone())
                } else {
                    t
                }
            })
            .collect()
    };

    let modelId =
        resolveConsolidationModelId(&host, config.consolidationModel.as_deref(), localOwner)
            .await?;

    let mut consolidatedSessions = 0usize;
    let mut lastError: Option<String> = None;

    for target in targets {
        if cancel.is_cancelled() {
            break;
        }
        if let Some(botFile) = target.scope.strip_prefix("agent:")
            && host.hasActiveBotThreads(&botHome, botFile)
        {
            continue;
        }
        if targetBotFile.is_none()
            && target.requiresWorkspaceLease()
            && target.assertWriteLease().is_err()
        {
            // 全局整理遇到被其他客户端占用的工程时自动跳过，不中断其他目标。
            continue;
        }
        let manifestDir = if target.digestKey.starts_with("workspace:") {
            target.rootDir.as_path()
        } else {
            botHome.as_path()
        };
        let openModel = openConsolidationModel(
            host.model(),
            manifestDir,
            modelId.as_deref(),
            localOwner,
            &cancel,
        );
        match store
            .consolidateSingleTarget(&target, Some(&botHome), openModel, &cancel)
            .await
        {
            Ok(true) => consolidatedSessions += 1,
            Ok(false) => {}
            Err(err) => {
                if targetBotFile.is_some()
                    && target.requiresWorkspaceLease()
                    && target.assertWriteLease().is_err()
                {
                    return Err(err);
                }
                lastError = Some(err.message);
            }
        }
    }

    let prunedCount = store.pruneExpiredEphemeral()?;
    let pruneStore = store.clone();
    let _ = tokio::task::spawn_blocking(move || pruneStore.pruneOrphanExtractionCursors()).await;

    if let Some(authority) = host.model() {
        store.spawnIndexMemories(authority, localOwner, None);
    }

    let nowIso = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut nextStatus = readConsolidatorStatus(store.memoryDirectory());
    if targetBotFile.is_none() || nextStatus.lastRunAt.is_none() {
        nextStatus.lastRunAt = Some(nowIso);
    }
    nextStatus.lastSessionCount = consolidatedSessions;
    nextStatus.lastPromotedCount = promotedCount;
    nextStatus.lastPrunedCount = prunedCount;
    nextStatus.lastError = lastError;
    let _ = writeConsolidatorStatus(store.memoryDirectory(), None, &nextStatus);

    Ok(json!({
        "running": false,
        "started": true,
        "consolidatedSessions": consolidatedSessions,
        "promotedCount": promotedCount,
        "prunedCount": prunedCount,
        "status": nextStatus,
    }))
}

fn configCheck(config: &MemoryConfig) -> MemoryResult<()> {
    if !config.enabled {
        return Err(MemoryError::new(403, "本地记忆已关闭，请先开启记忆开关"));
    }
    Ok(())
}
