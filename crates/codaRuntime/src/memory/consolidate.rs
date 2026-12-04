use super::archive::{ArchiveTarget, ensureGitExclude, listTargetSkillsFromDisk};
use super::store::{self, HighTierMeta};
use super::*;
use crate::{
    approval::redactSecrets,
    desktop::{DesktopHost, model::official},
    media::tasks::readProjectManifestAllowOffline,
    model::{CatalogDefaults, ModelInputs, ModelSelection, ProjectBinding, ProviderCatalog},
    policy::{BotPolicy, PolicyInput, PolicyOutput},
};
use chrono::{DateTime, SecondsFormat, Utc};
use coda_core::{
    model::DeviceAccess,
    storage::{ScopedFiles, WriteMode},
};
use coda_kernel::embedded::{
    Block, BoxFuture, CancellationToken, Content, Message, ModelRequest, ModelSettings,
    ModelTransport, RequestPurpose,
};
use coda_plugin_host::Cancellation;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const stateFileName: &str = "consolidatorState.json";
const minHitCountForPromotion: i64 = 3;

static consolidating: AtomicBool = AtomicBool::new(false);

struct ConsolidateGuard;
impl ConsolidateGuard {
    fn acquire() -> Option<Self> {
        consolidating
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }
}
impl Drop for ConsolidateGuard {
    fn drop(&mut self) {
        consolidating.store(false, Ordering::Release);
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ConsolidatorStatus {
    pub lastRunAt: Option<String>,
    pub lastSessionCount: usize,
    pub lastPromotedCount: usize,
    pub lastPrunedCount: usize,
    pub lastError: Option<String>,
}

pub fn isConsolidating() -> bool {
    consolidating.load(Ordering::Acquire)
}

pub fn readConsolidatorStatus(memoryDir: &Path) -> ConsolidatorStatus {
    let Ok(scoped) = ScopedFiles::openUnleased(memoryDir) else {
        return ConsolidatorStatus::default();
    };
    let Ok(bytes) = scoped.read(stateFileName, 64 * 1024) else {
        return ConsolidatorStatus::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn writeConsolidatorStatus(memoryDir: &Path, status: &ConsolidatorStatus) {
    let Ok(scoped) = ScopedFiles::openUnleased(memoryDir) else {
        return;
    };
    let Ok(bytes) = serde_json::to_vec_pretty(status) else {
        return;
    };
    let mode = if scoped.stat(stateFileName).is_ok() {
        WriteMode::Atomic
    } else {
        WriteMode::Exclusive
    };
    let _ = scoped.write(stateFileName, &bytes, mode, None);
}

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

struct ConsolidationModelInputs {
    home: PathBuf,
    modelId: String,
    localOwner: bool,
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

#[derive(Deserialize)]
struct LlmConsolidationOutput {
    #[serde(default)]
    l0Abstract: String,
    #[serde(default)]
    operations: Vec<Value>,
    #[serde(default)]
    skill: Option<LlmSkillDraft>,
}

#[derive(Deserialize)]
struct LlmSkillDraft {
    slug: String,
    description: String,
    body: String,
}

fn deterministicAbstract(target: &ArchiveTarget, entries: &[MemoryEntry]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let snippets: Vec<String> = entries
        .iter()
        .take(3)
        .map(|e| {
            let line = e.content.lines().next().unwrap_or("").trim();
            line.chars().take(36).collect::<String>()
        })
        .filter(|s| !s.is_empty())
        .collect();
    if snippets.is_empty() {
        return String::new();
    }
    let prefix = if target.digestKey == "__shared__" {
        "全局共享沉淀".to_owned()
    } else if target.isScience {
        format!("课题「{}」研究沉淀", target.displayName)
    } else if target.digestKey.starts_with("workspace:") {
        format!("工程「{}」沉淀要点", target.displayName)
    } else {
        format!("「{}」沉淀要点", target.displayName)
    };
    let merged = format!("{prefix}：{}", snippets.join("；"));
    merged.chars().take(160).collect()
}

async fn resolveConsolidationModelId(
    host: &DesktopHost,
    configured: Option<&str>,
    localOwner: bool,
) -> Result<Option<String>, MemoryError> {
    if let Some(explicit) = configured.map(jsTrim).filter(|s| !s.is_empty()) {
        if explicit.starts_with("custom:") && !localOwner {
            return Err(MemoryError::new(
                403,
                "远端连接不能调用本机自定义记忆整理模型",
            ));
        }
        return Ok(Some(explicit.to_owned()));
    }
    if let Ok(settings) = crate::desktop::readJson(host.dataDir(), "settings.json")
        && let Some(lastId) = settings["settings"]["botLastModel"]["modelId"]
            .as_str()
            .map(jsTrim)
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

async fn runLlmConsolidation(
    host: &DesktopHost,
    manifestDir: &Path,
    modelId: &str,
    localOwner: bool,
    target: &ArchiveTarget,
    prevAbstract: &str,
    entries: &[MemoryEntry],
) -> Option<LlmConsolidationOutput> {
    let authority = host.model()?;
    let inputs: Arc<dyn ModelInputs> = Arc::new(ConsolidationModelInputs {
        home: manifestDir.to_path_buf(),
        modelId: modelId.to_owned(),
        localOwner,
    });
    let cancel = CancellationToken::new();
    let bound = tokio::time::timeout(
        Duration::from_secs(20),
        authority.open(inputs, &manifestDir.to_string_lossy(), &cancel),
    )
    .await
    .ok()?
    .ok()?;

    let candidateJson: Vec<Value> = entries
        .iter()
        .take(60)
        .map(|e| {
            redactSecrets(&json!({
                "id": e.id,
                "tier": e.tier,
                "kind": e.kind,
                "content": e.content,
                "why": e.why,
            }))
        })
        .collect();

    let systemPrompt = "你是 Coda 睡眠记忆整理引擎。你的任务是对当前会话或工作区积累的高熵记忆条目做去重合并、冲突消解、生成一句话 L0 摘要，并在确有必要时提炼一个可复用的多步工作流 SOP 技能。
严格遵守：
1. S 级（明确规则）代表用户亲口锁定的硬约束，不得随意 invalidate，除非有更新的 S 级规则明确替代它。
2. A 级条目若有重复或前后演进，用 update 合并为一条精炼事实，将多余旧条目 invalidate（写明原因）。无冲突无重复时 operations 输出空数组 []。
3. l0Abstract 用一句话（不超过 120 字）概括当前归属的核心领域与关键沉淀结论，供向量检索初筛。
4. 仅当条目中已经形成至少 3 步以上、以后可重复照做的确定性操作流程（procedure）时，才在 skill 字段输出 {slug, description, body}（slug 必须以 sop 开头的小驼峰英文，如 sopReleaseCheck）；零散事实与偏好绝不生成 skill（设为 null）。
5. 只输出一个合法 JSON 对象，不要代码块以外的解释文字。"
        .to_owned();

    let userPrompt = format!(
        "归属名称：{}\n原 L0 摘要：{prevAbstract}\n当前记忆条目（JSON）：\n{}\n\n请输出 JSON：{{\"l0Abstract\":\"...\",\"operations\":[{{\"op\":\"update\",\"id\":\"已有id\",\"content\":\"合并后的精炼表述\"}},{{\"op\":\"invalidate\",\"id\":\"多余或过时id\",\"reason\":\"合并至某某或已被新结论替代\"}}],\"skill\":null}}",
        target.displayName,
        serde_json::to_string(&candidateJson).unwrap_or_else(|_| "[]".into())
    );

    let request = ModelRequest {
        purpose: RequestPurpose::Generation,
        session_id: Uuid::new_v4().to_string(),
        run_id: Some(Uuid::new_v4().to_string()),
        model: bound.selectedModel(),
        settings: ModelSettings {
            thinking_level: None,
            context_window: None,
            max_output_tokens: Some(bound.description().maxOutputTokens.min(2048)),
        },
        system_prompt: systemPrompt,
        messages: vec![Message::User {
            content: vec![Content::Text { text: userPrompt }],
        }],
        tools: vec![],
    };
    bound.preflight(&request).ok()?;
    let reply = tokio::time::timeout(
        Duration::from_secs(60),
        bound.complete(&request, &|_| Ok(()), cancel),
    )
    .await
    .ok()?
    .ok()?;
    let rawText = reply
        .blocks
        .into_iter()
        .filter_map(|b| match b {
            Block::Text { text } => Some(text),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    let stripped = if let Ok(policy) = BotPolicy::start()
        && let Ok(PolicyOutput::StripThinkingChain(clean)) = policy.callBot(
            PolicyInput::StripThinkingChain {
                text: rawText.clone(),
            },
            Cancellation::new(),
        )
    {
        clean
    } else {
        rawText
    };
    let start = stripped.find('{')?;
    let end = stripped.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str::<LlmConsolidationOutput>(&stripped[start..=end]).ok()
}

fn maybeWriteTargetSopSkill(
    target: &ArchiveTarget,
    draft: &LlmSkillDraft,
) -> MemoryResult<bool> {
    let Some(ref skillBase) = target.skillDirRelPath else {
        return Ok(false);
    };
    let slug = draft.slug.trim();
    let validSlug = slug.starts_with("sop")
        && slug.len() >= 5
        && slug.len() <= 48
        && slug.chars().all(|c| c.is_ascii_alphanumeric());
    let desc = draft.description.trim().replace(['\r', '\n'], " ");
    let body = draft.body.trim();
    if !validSlug || desc.is_empty() || body.chars().count() < 40 || body.chars().count() > 8000 {
        return Ok(false);
    }
    let existing = listTargetSkillsFromDisk(target)?;
    if existing.len() >= 5 && !existing.iter().any(|s| s.slug == slug) {
        return Ok(false);
    }
    if target.autoGitExclude {
        ensureGitExclude(&target.rootDir, target.isScience);
    }
    let scoped = ScopedFiles::openUnleased(&target.rootDir)?;
    let skillDir = format!("{skillBase}/{slug}");
    let relPath = format!("{skillDir}/SKILL.md");
    if !scoped.directoryExists(&skillDir)? {
        scoped.mkdir(&skillDir, true)?;
    }
    let md = format!(
        "---\nname: {slug}\ndescription: {}\n---\n\n{body}\n",
        serde_json::to_string(&desc).unwrap_or_else(|_| format!("\"{desc}\""))
    );
    let mode = if scoped.stat(&relPath).is_ok() {
        WriteMode::Atomic
    } else {
        WriteMode::Exclusive
    };
    let prevHash = scoped.read(&relPath, 256 * 1024).ok().map(|b| {
        let mut h = [0u8; 32];
        h.copy_from_slice(ring::digest::digest(&ring::digest::SHA256, &b).as_ref());
        h
    });
    let _ = scoped.write(&relPath, md.as_bytes(), mode, prevHash.as_ref());
    Ok(true)
}

impl MemoryStore {
    /// 将 `ephemeral.db` 中累计检索命中 `>= 3` 次的高频条目逆向晋升入 `memory.db`（A 级）。
    pub fn promoteFrequentEphemerals(&self, scopeFilter: Option<&str>) -> MemoryResult<usize> {
        let mut state = self.lock()?;
        if !state.settings.enabled {
            return Ok(0);
        }
        let retentionDays = state.settings.ephemeralRetentionDays;
        let candidates = ephemeral::promotable(
            state.ephDb()?,
            scopeFilter,
            retentionDays,
            minHitCountForPromotion,
        )?;
        if candidates.is_empty() {
            return Ok(0);
        }
        let mut promotedIds = Vec::with_capacity(candidates.len());
        {
            let db = state.db.as_mut().ok_or_else(closed)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for item in &candidates {
                let kind = match item.kind.as_str() {
                    "rule" | "preference" | "fact" | "procedure" => item.kind.as_str(),
                    _ => "fact",
                };
                store::addWithMeta(
                    &tx,
                    &item.scope,
                    false,
                    HighTierMeta {
                        tier: "A",
                        kind,
                        why: Some("临时记忆被高频检索命中自动晋升"),
                    },
                    MemoryWrite {
                        writer: &format!("{}（高频自动晋升）", item.writer),
                        speaker: item.speaker.as_deref(),
                        source: item.source.as_deref(),
                        content: &item.content,
                    },
                    None,
                )?;
                promotedIds.push(item.id.clone());
            }
            tx.commit()?;
        }
        let ephDb = state.ephDb.as_mut().ok_or_else(closed)?;
        ephemeral::deleteByIds(ephDb, &promotedIds)?;
        Ok(promotedIds.len())
    }

    pub fn collectDirtyTargets(
        &self,
        botHome: &Path,
        bots: &[(String, String)],
    ) -> MemoryResult<Vec<ArchiveTarget>> {
        let workspaces = self.listRegisteredWorkspaces();
        let scopedHome = ScopedFiles::openUnleased(botHome)?;
        let state = self.lock()?;
        let db = state.db()?;
        let mut targets = Vec::new();

        // 1. 全局共享档案
        let sharedDirty: bool = db
            .query_row(
                "select dirtySince is not null from sessionDigests where botFile = '__shared__'",
                [],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false);
        let ownerHasRows: bool = db.query_row(
            "select exists(select 1 from memories where scope = 'owner' and invalidAt is null)",
            [],
            |r| r.get(0),
        )?;
        if sharedDirty || (ownerHasRows && scopedHome.stat("shared/.memory/MEMORY.md").is_err()) {
            targets.push(ArchiveTarget::sharedOwner(botHome));
        }

        // 2. 各单会话 Coda
        for (file, name) in bots {
            let target = ArchiveTarget::botSession(botHome, file, name);
            let isDirty: bool = db
                .query_row(
                    "select dirtySince is not null from sessionDigests where botFile = ?",
                    [&target.digestKey],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(false);
            let hasRows: bool = db.query_row(
                "select exists(select 1 from memories where scope = ? and invalidAt is null)",
                [&target.scope],
                |r| r.get(0),
            )?;
            if isDirty || (hasRows && scopedHome.stat(&target.archiveRelPath).is_err()) {
                targets.push(target);
            }
        }

        // 3. 已登记的 Coda Harness 工程工作区
        for (wsId, wsDir, wsName) in workspaces {
            let target = ArchiveTarget::harnessWorkspace(&wsDir, &wsId, &wsName);
            let isDirty: bool = db
                .query_row(
                    "select dirtySince is not null from sessionDigests where botFile = ?",
                    [&target.digestKey],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(false);
            let hasRows: bool = db.query_row(
                "select exists(select 1 from memories where scope = ? and invalidAt is null)",
                [&target.scope],
                |r| r.get(0),
            )?;
            let missingDisk = ScopedFiles::openUnleased(&wsDir)
                .ok()
                .is_none_or(|sc| sc.stat(&target.archiveRelPath).is_err());
            if isDirty || (hasRows && missingDisk) {
                targets.push(target);
            }
        }

        Ok(targets)
    }

    fn applyConsolidationResult(
        &self,
        target: &ArchiveTarget,
        shownEntries: &[MemoryEntry],
        llmOut: Option<&LlmConsolidationOutput>,
    ) -> MemoryResult<()> {
        let shownTiers: std::collections::HashMap<&str, &str> = shownEntries
            .iter()
            .map(|e| (e.id.as_str(), e.tier.as_str()))
            .collect();

        let storedLabel = if target.digestKey.starts_with("workspace:")
            && !target.displayName.is_empty()
            && !target.displayName.starts_with("工程「")
        {
            format!("工程「{}」", target.displayName)
        } else {
            target.displayName.clone()
        };

        let mut state = self.lock()?;
        let db = state.db.as_mut().ok_or_else(closed)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;

        if let Some(out) = llmOut {
            let scopeVec = vec![target.scope.clone()];
            for op in out.operations.iter().take(15) {
                let Some(id) = op["id"].as_str().map(jsTrim) else {
                    continue;
                };
                let Some(&origTier) = shownTiers.get(id) else {
                    continue;
                };
                match op["op"].as_str() {
                    Some("update") => {
                        if let Some(content) = op["content"]
                            .as_str()
                            .map(jsTrim)
                            .filter(|s| !s.is_empty() && jsLength(s) <= 500)
                        {
                            let _ = store::updateWithMeta(
                                &tx,
                                id,
                                &scopeVec,
                                None,
                                None,
                                MemoryWrite {
                                    writer: &format!("{}（周期整理）", target.displayName),
                                    speaker: Some("主人"),
                                    source: target.sourceTag.as_deref(),
                                    content,
                                },
                            );
                        }
                    }
                    Some("invalidate") if origTier != "S" => {
                        let reason = op["reason"]
                            .as_str()
                            .map(jsTrim)
                            .filter(|s| !s.is_empty() && jsLength(s) <= 200)
                            .unwrap_or("周期整理合并去重");
                        let _ = store::invalidate(&tx, id, &scopeVec, reason);
                    }
                    _ => {}
                }
            }
        }

        let sql = format!(
            "select {} from memories m where m.scope = ? and m.invalidAt is null order by case when m.tier = 'S' then 0 else 1 end, m.createdAt asc",
            store::columns
        );
        let currentEntries: Vec<MemoryEntry> = {
            let mut stmt = tx.prepare(&sql)?;
            stmt.query_map([&target.scope], store::entry)?
                .collect::<Result<Vec<_>, _>>()?
        };
        let nextL0 = llmOut
            .map(|o| jsTrim(&o.l0Abstract).to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| deterministicAbstract(target, &currentEntries));
        let clippedL0: String = nextL0.chars().take(200).collect();
        let nowIso = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);

        tx.execute(
            "insert into sessionDigests (botFile, botName, l0Abstract, dirtySince, consolidatedAt, embedding, embeddingModel) values (?, ?, ?, null, ?, null, null) on conflict(botFile) do update set botName = case when excluded.botName != '' then excluded.botName else sessionDigests.botName end, l0Abstract = excluded.l0Abstract, dirtySince = null, consolidatedAt = excluded.consolidatedAt, embedding = case when sessionDigests.l0Abstract != excluded.l0Abstract then null else sessionDigests.embedding end, embeddingModel = case when sessionDigests.l0Abstract != excluded.l0Abstract then null else sessionDigests.embeddingModel end",
            params![target.digestKey, storedLabel, clippedL0, nowIso],
        )?;
        tx.commit()?;
        Ok(())
    }
}

async fn consolidateSingleTarget(
    host: &DesktopHost,
    store: &Arc<MemoryStore>,
    manifestDir: &Path,
    target: &ArchiveTarget,
    modelId: Option<&str>,
    localOwner: bool,
) -> MemoryResult<()> {
    let diskExists = ScopedFiles::openUnleased(&target.rootDir)
        .ok()
        .is_some_and(|sc| sc.stat(&target.archiveRelPath).is_ok());
    if diskExists {
        store.reconcileTargetArchive(target)?;
    }

    let (prevAbstract, entries) = {
        let state = store.lock()?;
        let prev: String = state
            .db()?
            .query_row(
                "select l0Abstract from sessionDigests where botFile = ?",
                [&target.digestKey],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default();
        let rows = MemoryStore::listScopeActive(state.db()?, &target.scope)?;
        (prev, rows)
    };

    let llmOut = if !entries.is_empty()
        && let Some(mId) = modelId
    {
        runLlmConsolidation(
            host,
            manifestDir,
            mId,
            localOwner,
            target,
            &prevAbstract,
            &entries,
        )
        .await
    } else {
        None
    };

    if let Some(ref out) = llmOut
        && let Some(ref skillDraft) = out.skill
    {
        let _ = maybeWriteTargetSopSkill(target, skillDraft);
    }

    store.applyConsolidationResult(target, &entries, llmOut.as_ref())?;
    let _ = store.exportTargetArchive(target);
    let _ = store.syncSkillIndexForTarget(target);
    Ok(())
}

/// 由 `BotScheduler` 后台时钟调用：仅当记忆开启、非手动模式、无活跃对话且已满设定周期时静默执行。
pub async fn tickIfDue(host: &Arc<DesktopHost>, startedAt: Instant) {
    if isConsolidating() || host.hasAnyActiveRuns() || startedAt.elapsed() < Duration::from_secs(120)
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
    let prevStatus = readConsolidatorStatus(store.memoryDirectory());
    let now = Utc::now();
    let due = match prevStatus
        .lastRunAt
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
    {
        Some(last) => now - last.with_timezone(&Utc) >= interval,
        None => true,
    };
    if !due {
        return;
    }
    let _ = runConsolidation(host.clone(), None, true).await;
}

/// 针对单个显式 `ArchiveTarget`（如 Harness 工作区或 Science 独立论文工作区）执行立即整理（共用同一整理引擎）。
pub async fn runTargetConsolidation(
    host: Arc<DesktopHost>,
    store: Arc<MemoryStore>,
    target: ArchiveTarget,
    localOwner: bool,
) -> MemoryResult<Value> {
    let Some(_guard) = ConsolidateGuard::acquire() else {
        return Ok(json!({
            "running": true,
            "started": false,
            "status": readConsolidatorStatus(store.memoryDirectory()),
        }));
    };

    let config = store.currentConfig()?;
    configCheck(&config)?;

    let promotedCount = store.promoteFrequentEphemerals(Some(&target.scope))?;
    let modelId =
        resolveConsolidationModelId(&host, config.consolidationModel.as_deref(), localOwner).await?;
    let manifestDir = target.rootDir.clone();

    let mut lastError: Option<String> = None;
    let mut consolidatedSessions = 0usize;
    match consolidateSingleTarget(
        &host,
        &store,
        &manifestDir,
        &target,
        modelId.as_deref(),
        localOwner,
    )
    .await
    {
        Ok(()) => consolidatedSessions = 1,
        Err(err) => lastError = Some(err.message),
    }

    let prunedCount = store.pruneExpiredEphemeral()?;
    if let Some(authority) = host.model() {
        authority.spawnIndexMemories(store.clone());
    }

    let nowIso = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut nextStatus = readConsolidatorStatus(store.memoryDirectory());
    if target.isScience || nextStatus.lastRunAt.is_none() {
        nextStatus.lastRunAt = Some(nowIso);
    }
    nextStatus.lastSessionCount = consolidatedSessions;
    nextStatus.lastPromotedCount = promotedCount;
    nextStatus.lastPrunedCount = prunedCount;
    nextStatus.lastError = lastError;
    writeConsolidatorStatus(store.memoryDirectory(), &nextStatus);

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
    let promotedCount = store.promoteFrequentEphemerals(scopeFilter.as_deref())?;

    let targets: Vec<ArchiveTarget> = if let Some(ref onlyFile) = targetBotFile {
        if onlyFile == "__shared__" {
            vec![ArchiveTarget::sharedOwner(&botHome)]
        } else if onlyFile.starts_with("workspace:") {
            let Some(wsTarget) = store.resolveWorkspaceArchiveTarget(onlyFile) else {
                return Err(MemoryError::new(404, "指定的工作区未登记或目录不存在"));
            };
            vec![wsTarget]
        } else {
            let Some((_, name)) = allBots.iter().find(|(f, _)| f == onlyFile) else {
                return Err(MemoryError::new(404, "指定的会话不存在"));
            };
            vec![ArchiveTarget::botSession(&botHome, onlyFile, name)]
        }
    } else {
        store.collectDirtyTargets(&botHome, &allBots)?
    };

    let modelId =
        resolveConsolidationModelId(&host, config.consolidationModel.as_deref(), localOwner).await?;

    let mut consolidatedSessions = 0usize;
    let mut lastError: Option<String> = None;

    for target in targets {
        if let Some(botFile) = target.scope.strip_prefix("agent:")
            && host.hasActiveBotThreads(&botHome, botFile)
        {
            continue;
        }
        let manifestDir = if target.digestKey.starts_with("workspace:") {
            target.rootDir.as_path()
        } else {
            botHome.as_path()
        };
        match consolidateSingleTarget(
            &host,
            &store,
            manifestDir,
            &target,
            modelId.as_deref(),
            localOwner,
        )
        .await
        {
            Ok(()) => consolidatedSessions += 1,
            Err(err) => lastError = Some(err.message),
        }
    }

    let prunedCount = store.pruneExpiredEphemeral()?;

    if let Some(authority) = host.model() {
        authority.spawnIndexMemories(store.clone());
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
    writeConsolidatorStatus(store.memoryDirectory(), &nextStatus);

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
