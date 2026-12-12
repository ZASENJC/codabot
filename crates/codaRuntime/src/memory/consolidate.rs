use super::archive::{
    ArchiveTarget, ensureGitExclude, hexHash, listTargetSkillsFromDisk, openArchiveLocked,
    readArchiveDiskBytes, verifyAndRenderArchiveInTx,
};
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
    lease::Leases,
    model::DeviceAccess,
    storage::{ScopedFiles, StorageError, WriteMode},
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

fn writeConsolidatorStatus(
    memoryDir: &Path,
    target: Option<&ArchiveTarget>,
    status: &ConsolidatorStatus,
) -> MemoryResult<()> {
    let bytes = serde_json::to_vec_pretty(status)
        .map_err(|e| MemoryError::new(500, format!("序列化整理状态失败：{e}")))?;
    let scoped = if let Some(tgt) = target
        && tgt.isScience
    {
        tgt.assertWriteLease()?;
        if let Some(ref client) = tgt.leaseClient {
            let canonRoot = coda_core::path::canonicalizePath(&tgt.rootDir)?;
            Leases::open(&canonRoot, client)?
                .scope(".coda/science/memories")
                .map_err(|err| match err {
                    StorageError::Lost | StorageError::Held => MemoryError::new(
                        409,
                        "项目已被其他客户端接管，本次写入已拒绝，请重新打开项目",
                    ),
                    other => other.into(),
                })?
        } else {
            ScopedFiles::openUnleased(memoryDir)?
        }
    } else {
        ScopedFiles::openUnleased(memoryDir)?
    };
    let mode = if scoped.stat(stateFileName).is_ok() {
        WriteMode::Atomic
    } else {
        WriteMode::Exclusive
    };
    scoped.write(stateFileName, &bytes, mode, None).map_err(|err| match err {
        StorageError::Lost | StorageError::Held => {
            MemoryError::new(409, "项目已被其他客户端接管，本次写入已拒绝，请重新打开项目")
        }
        other => other.into(),
    })?;
    Ok(())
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

#[allow(clippy::too_many_arguments)]
async fn runLlmConsolidation(
    host: &DesktopHost,
    manifestDir: &Path,
    modelId: &str,
    localOwner: bool,
    target: &ArchiveTarget,
    prevAbstract: &str,
    entries: &[MemoryEntry],
    cancel: CancellationToken,
) -> Option<LlmConsolidationOutput> {
    if cancel.is_cancelled() {
        return None;
    }
    let authority = host.model()?;
    let inputs: Arc<dyn ModelInputs> = Arc::new(ConsolidationModelInputs {
        home: manifestDir.to_path_buf(),
        modelId: modelId.to_owned(),
        localOwner,
    });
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

fn isUnmodifiedGeneratedSop(content: &str) -> bool {
    let Some(rest) = content
        .strip_prefix("---\n")
        .or_else(|| content.strip_prefix("---\r\n"))
    else {
        return false;
    };
    let Some((fm, bodyRaw)) = rest
        .split_once("\n---\n")
        .or_else(|| rest.split_once("\r\n---\r\n"))
    else {
        return false;
    };
    let mut isGenerated = false;
    let mut recordedSha = None;
    for line in fm.lines() {
        let t = line.trim();
        if let Some(v) = t.strip_prefix("generatedBy:") {
            isGenerated = v.trim().trim_matches('"') == "codaConsolidator";
        } else if let Some(v) = t.strip_prefix("generatedBodySha:") {
            recordedSha = Some(v.trim().trim_matches('"').to_owned());
        }
    }
    let Some(expectedSha) = recordedSha else {
        return false;
    };
    isGenerated && hexHash(bodyRaw.trim().as_bytes()) == expectedSha
}

fn openSkillScoped(target: &ArchiveTarget) -> MemoryResult<ScopedFiles> {
    if target.requiresWorkspaceLease() {
        target.assertWriteLease()?;
        if let Some(ref client) = target.leaseClient {
            let canonRoot = coda_core::path::canonicalizePath(&target.rootDir)?;
            return Leases::open(&canonRoot, client)?
                .scope("")
                .map_err(|err| match err {
                    StorageError::Lost | StorageError::Held => MemoryError::new(
                        409,
                        "项目已被其他客户端接管，本次写入已拒绝，请重新打开项目",
                    ),
                    other => other.into(),
                });
        }
    }
    ScopedFiles::openUnleased(&target.rootDir).map_err(Into::into)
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
    if target.requiresWorkspaceLease() {
        target.assertWriteLease()?;
    }
    let existing = listTargetSkillsFromDisk(target)?;
    let scoped = openSkillScoped(target)?;
    let mut chosenSlug = slug.to_owned();
    let mut overwritePrevHash: Option<[u8; 32]> = None;

    let initialPath = format!("{skillBase}/{chosenSlug}/SKILL.md");
    if let Ok(prevBytes) = scoped.read(&initialPath, 256 * 1024) {
        let prevText = String::from_utf8_lossy(&prevBytes);
        if isUnmodifiedGeneratedSop(&prevText) {
            let mut h = [0u8; 32];
            h.copy_from_slice(ring::digest::digest(&ring::digest::SHA256, &prevBytes).as_ref());
            overwritePrevHash = Some(h);
        } else {
            // 已有同名手写或用户修改过的技能，改用新名称避免覆盖。
            let mut foundAlt = None;
            for n in 2..=9u8 {
                let candidate = format!("{slug}Auto{n}");
                if scoped.stat(&format!("{skillBase}/{candidate}/SKILL.md")).is_err() {
                    foundAlt = Some(candidate);
                    break;
                }
            }
            let Some(alt) = foundAlt else {
                return Ok(false);
            };
            chosenSlug = alt;
        }
    }
    if existing.len() >= 5 && overwritePrevHash.is_none() {
        return Ok(false);
    }
    if target.autoGitExclude {
        ensureGitExclude(&target.rootDir, target.isScience);
    }
    let skillDir = format!("{skillBase}/{chosenSlug}");
    let relPath = format!("{skillDir}/SKILL.md");
    if !scoped.directoryExists(&skillDir)? {
        scoped.mkdir(&skillDir, true)?;
    }
    let bodySha = hexHash(body.as_bytes());
    let md = format!(
        "---\nname: {chosenSlug}\ndescription: {}\ngeneratedBy: codaConsolidator\ngeneratedBodySha: {bodySha}\n---\n\n{body}\n",
        serde_json::to_string(&desc).unwrap_or_else(|_| format!("\"{desc}\""))
    );
    let mode = if overwritePrevHash.is_some() {
        WriteMode::Atomic
    } else {
        WriteMode::Exclusive
    };
    let _ = scoped.write(&relPath, md.as_bytes(), mode, overwritePrevHash.as_ref());
    Ok(true)
}

impl MemoryStore {
    /// 将 `ephemeral.db` 中累计检索命中 `>= 3` 次的高频条目逆向晋升入 `memory.db`（A 级）。
    pub fn promoteFrequentEphemerals(
        &self,
        scopeFilter: Option<&str>,
        leaseClient: Option<&str>,
    ) -> MemoryResult<usize> {
        let mut state = self.lock()?;
        if !state.settings.enabled {
            return Ok(0);
        }
        self.assertWorkspaceLease(leaseClient)?;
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

        // 仅在记忆库互斥锁内查询数据库状态，绝不持库锁访问磁盘或 WriteQueue，避免与面板保存发生锁序反转。
        let candidates: Vec<(ArchiveTarget, bool, bool)> = {
            let state = self.lock()?;
            let db = state.db()?;
            let mut list = Vec::with_capacity(1 + bots.len() + workspaces.len());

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
            list.push((ArchiveTarget::sharedOwner(botHome), sharedDirty, ownerHasRows));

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
                list.push((target, isDirty, hasRows));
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
                list.push((target, isDirty, hasRows));
            }

            list
        };

        let mut targets = Vec::new();
        for (target, isDirty, hasRows) in candidates {
            if isDirty {
                targets.push(target);
                continue;
            }
            if !hasRows {
                continue;
            }
            let missingDisk = ScopedFiles::openUnleased(&target.rootDir)
                .and_then(|sc| sc.stat(&target.archiveRelPath))
                .is_err_and(|err| err.code() == "ENOENT");
            if missingDisk {
                targets.push(target);
            }
        }

        Ok(targets)
    }
}

struct EntrySnapshot {
    content: String,
    tier: String,
    why: Option<String>,
    updatedAt: String,
}

struct ConsolidationSnapshot {
    disableOrClearGeneration: u64,
    clearEpoch: u64,
    previousAbstract: String,
    entriesById: std::collections::HashMap<String, EntrySnapshot>,
}

fn targetStillExistsOnDisk(target: &ArchiveTarget, botHome: Option<&Path>) -> bool {
    if let Some(botFile) = target.scope.strip_prefix("agent:") {
        let Some(home) = botHome else {
            return false;
        };
        return home.join(".agent").join("sessions").join(botFile).is_file();
    }
    target.rootDir.is_dir()
}

impl MemoryStore {
    fn matchesConsolidationSnapshot(&self, snapshot: &ConsolidationSnapshot) -> bool {
        let Ok(state) = self.lock() else {
            return false;
        };
        if !state.settings.enabled
            || state.settings.disableOrClearGeneration != snapshot.disableOrClearGeneration
        {
            return false;
        }
        let Ok(db) = state.db() else {
            return false;
        };
        store::readClearEpoch(db).ok() == Some(snapshot.clearEpoch)
    }

    fn applyConsolidationResult(
        &self,
        target: &ArchiveTarget,
        snapshot: &ConsolidationSnapshot,
        llmOut: Option<&LlmConsolidationOutput>,
        botHome: Option<&Path>,
    ) -> MemoryResult<bool> {
        let storedLabel = if target.digestKey.starts_with("workspace:")
            && !target.displayName.is_empty()
            && !target.displayName.starts_with("工程「")
        {
            format!("工程「{}」", target.displayName)
        } else {
            target.displayName.clone()
        };

        if !targetStillExistsOnDisk(target, botHome) {
            return Ok(false);
        }
        let (_guard, scoped) = openArchiveLocked(target, true)?;
        let prevBytes = readArchiveDiskBytes(&scoped, &target.archiveRelPath)?;

        let mut state = self.lock()?;
        if !state.settings.enabled
            || state.settings.disableOrClearGeneration != snapshot.disableOrClearGeneration
        {
            return Ok(false);
        }
        let db = state.db.as_mut().ok_or_else(closed)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if store::readClearEpoch(&tx)? != snapshot.clearEpoch {
            return Ok(false);
        }
        if !targetStillExistsOnDisk(target, botHome) {
            return Ok(false);
        }
        if target.requiresWorkspaceLease() {
            target.assertWriteLease()?;
        }

        // 摘要涵盖整个范围，不能只复核模型显式修改的条目。旧结果连同整理标记一起放弃。
        let liveEntries = Self::listScopeActive(&tx, &target.scope)?;
        let liveAbstract = Self::readDigestRow(&tx, &target.digestKey)?
            .map(|d| d.l0Abstract)
            .unwrap_or_default();
        if liveAbstract != snapshot.previousAbstract
            || liveEntries.len() != snapshot.entriesById.len()
            || liveEntries.iter().any(|entry| {
                snapshot.entriesById.get(&entry.id).is_none_or(|old| {
                    entry.content != old.content || entry.tier != old.tier
                        || entry.why != old.why || entry.updatedAt != old.updatedAt
                })
            })
        {
            return Ok(false);
        }
        let mut changed = false;
        if let Some(out) = llmOut {
            let scopeVec = vec![target.scope.clone()];
            for op in out.operations.iter().take(15) {
                let Some(id) = op["id"].as_str().map(jsTrim) else {
                    continue;
                };
                let Some(orig) = snapshot.entriesById.get(id) else {
                    continue;
                };
                // 逐条复核当前库中正文、层级、依据与更新时间：等待模型期间用户编辑或提拔为 S 级的条目绝不覆盖或失效。
                let live: Option<(String, String, Option<String>, String)> = tx
                    .query_row(
                        "select content, tier, why, updatedAt from memories where id = ? and scope = ? and invalidAt is null",
                        params![id, &target.scope],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                let Some((liveContent, liveTier, liveWhy, liveUpdatedAt)) = live else {
                    continue;
                };
                if liveContent != orig.content
                    || liveTier != orig.tier
                    || liveWhy != orig.why
                    || liveUpdatedAt != orig.updatedAt
                {
                    continue;
                }
                match op["op"].as_str() {
                    Some("update") => {
                        if let Some(content) = op["content"]
                            .as_str()
                            .map(jsTrim)
                            .filter(|s| !s.is_empty() && jsLength(s) <= 500)
                        {
                            store::updateWithMeta(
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
                            )?;
                            changed = true;
                        }
                    }
                    Some("invalidate") if liveTier != "S" => {
                        let reason = op["reason"]
                            .as_str()
                            .map(jsTrim)
                            .filter(|s| !s.is_empty() && jsLength(s) <= 200)
                            .unwrap_or("周期整理合并去重");
                        store::invalidate(&tx, id, &scopeVec, reason)?;
                        changed = true;
                    }
                    _ => {}
                }
            }
        }

        // 模型若同时更正或撤回了条目，旧输入生成的摘要也不能再作为依据。
        let currentEntries = if changed {
            Self::listScopeActive(&tx, &target.scope)?
        } else {
            liveEntries
        };
        let nextL0 = llmOut
            .filter(|_| !changed && !currentEntries.is_empty())
            .map(|o| jsTrim(&o.l0Abstract).to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| deterministicAbstract(target, &currentEntries));
        let clippedL0: String = nextL0.chars().take(200).collect();
        let nowIso = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);

        tx.execute(
            "insert into sessionDigests (botFile, botName, l0Abstract, dirtySince, consolidatedAt, embedding, embeddingModel) values (?, ?, ?, null, ?, null, null) on conflict(botFile) do update set botName = case when excluded.botName != '' then excluded.botName else sessionDigests.botName end, l0Abstract = excluded.l0Abstract, dirtySince = null, consolidatedAt = excluded.consolidatedAt, embedding = case when sessionDigests.l0Abstract != excluded.l0Abstract then null else sessionDigests.embedding end, embeddingModel = case when sessionDigests.l0Abstract != excluded.l0Abstract then null else sessionDigests.embeddingModel end",
            params![target.digestKey, storedLabel, clippedL0, nowIso],
        )?;
        let _ = verifyAndRenderArchiveInTx(&tx, &scoped, target, prevBytes.as_deref(), false)?;
        tx.commit()?;
        Ok(true)
    }
}

#[allow(clippy::too_many_arguments)]
async fn consolidateSingleTarget(
    host: &DesktopHost,
    store: &Arc<MemoryStore>,
    manifestDir: &Path,
    target: &ArchiveTarget,
    botHome: Option<&Path>,
    modelId: Option<&str>,
    localOwner: bool,
    cancel: &CancellationToken,
) -> MemoryResult<bool> {
    if cancel.is_cancelled() || !targetStillExistsOnDisk(target, botHome) {
        return Ok(false);
    }
    if target.requiresWorkspaceLease() {
        target.assertWriteLease()?;
    }

    let diskExists = ScopedFiles::openUnleased(&target.rootDir)
        .ok()
        .is_some_and(|sc| sc.stat(&target.archiveRelPath).is_ok());
    if diskExists {
        store.reconcileTargetArchive(target)?;
    }

    let (prevAbstract, entries, snapshot) = {
        let state = store.lock()?;
        if !state.settings.enabled {
            return Ok(false);
        }
        let db = state.db()?;
        let prev: String = db
            .query_row(
                "select l0Abstract from sessionDigests where botFile = ?",
                [&target.digestKey],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default();
        let rows = MemoryStore::listScopeActive(db, &target.scope)?;
        let entriesById = rows
            .iter()
            .map(|e| {
                (
                    e.id.clone(),
                    EntrySnapshot {
                        content: e.content.clone(),
                        tier: e.tier.clone(),
                        why: e.why.clone(),
                        updatedAt: e.updatedAt.clone(),
                    },
                )
            })
            .collect();
        let snap = ConsolidationSnapshot {
            disableOrClearGeneration: state.settings.disableOrClearGeneration,
            clearEpoch: store::readClearEpoch(db)?,
            previousAbstract: prev.clone(),
            entriesById,
        };
        (prev, rows, snap)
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
            cancel.clone(),
        )
        .await
    } else {
        None
    };

    if cancel.is_cancelled() {
        return Ok(false);
    }

    let applied = store.applyConsolidationResult(target, &snapshot, llmOut.as_ref(), botHome)?;
    if !applied {
        return Ok(false);
    }

    if !cancel.is_cancelled()
        && targetStillExistsOnDisk(target, botHome)
        && store.matchesConsolidationSnapshot(&snapshot)
        && let Some(ref out) = llmOut
        && let Some(ref skillDraft) = out.skill
        && let Err(err) = maybeWriteTargetSopSkill(target, skillDraft)
        && target.requiresWorkspaceLease()
        && target.assertWriteLease().is_err()
    {
        return Err(err);
    }

    if !cancel.is_cancelled() && targetStillExistsOnDisk(target, botHome) {
        if target.requiresWorkspaceLease() {
            target.assertWriteLease()?;
        }
        let _ = store.syncSkillIndexForTarget(target);
    }
    Ok(true)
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
        resolveConsolidationModelId(&host, config.consolidationModel.as_deref(), localOwner).await?;
    let manifestDir = target.rootDir.clone();
    let cancel = CancellationToken::new();

    let mut lastError: Option<String> = None;
    let mut consolidatedSessions = 0usize;
    match consolidateSingleTarget(
        &host,
        &store,
        &manifestDir,
        &target,
        None,
        modelId.as_deref(),
        localOwner,
        &cancel,
    )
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
        authority.spawnIndexMemoriesWithLease(
            store.clone(),
            localOwner,
            target.leaseClient.clone(),
        );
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
        resolveConsolidationModelId(&host, config.consolidationModel.as_deref(), localOwner).await?;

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
        match consolidateSingleTarget(
            &host,
            &store,
            manifestDir,
            &target,
            Some(&botHome),
            modelId.as_deref(),
            localOwner,
            &cancel,
        )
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
        authority.spawnIndexMemories(store.clone(), localOwner);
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
