//! 本机记忆的单一写者。每个数据根由宿主持有一个实例，模型请求期间不占数据库锁。
#![allow(non_snake_case, non_upper_case_globals)]

mod archive;
pub mod consolidate;
mod context;
mod document;
mod embedding;
mod ephemeral;
mod extraction;
mod qqChat;
mod search;
pub mod secret;
pub mod sidecar;
pub mod slice;
mod store;
mod tool;
mod vector;

pub use archive::{
    ArchiveTarget, SessionSkillView, emptyArchiveRevision, ensureGitExclude, isScienceWorkspaceDir,
    listSessionSkillsFromDisk, listTargetSkillsFromDisk, migrateSessionSkillsToGlobal,
    migrateTargetSkillsToGlobal, rewriteSkillFrontmatterName, workspaceMemoryIdentity,
};
pub use consolidate::{
    ConsolidatorStatus, isConsolidating, readConsolidatorStatus, runConsolidation,
    runTargetConsolidation, tickIfDue,
};
pub use context::{BotMemoryBinding, MemoryContext, MemoryScope, qqChatDigestKey, qqChatScope};
pub use ephemeral::{EphemeralEntry, retentionAt};
pub use qqChat::QqChatOverview;
pub use extraction::{
    ExtractionCursor, ExtractionMode, ExtractionOutcome, MemoryExtraction, SkipReason,
};
pub use search::{SearchOptions, searchTerms};
pub use sidecar::{SidecarExtractor, SidecarStatus, SidecarTurnEnd};
pub use store::{
    HighTierMeta, MemoryEntry, MemoryWrite, SessionDigest, SkillDigest, normalizeSessionKey,
};
pub use vector::{EmbeddingStats, MemoryEmbedder, MemoryEmbeddingFuture};

use coda_core::storage::{ScopedFiles, StorageError, UncSqliteAccess, UncSqliteShare};
use rusqlite::{Connection, TransactionBehavior};
use std::{
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Instant,
};
use tokio::task::JoinHandle;
use uuid::Uuid;

#[derive(Debug)]
pub struct MemoryError {
    pub status: u16,
    pub message: String,
}

impl MemoryError {
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}
impl fmt::Display for MemoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for MemoryError {}
impl From<rusqlite::Error> for MemoryError {
    fn from(error: rusqlite::Error) -> Self {
        Self::new(500, format!("记忆数据库错误：{error}"))
    }
}
impl From<std::io::Error> for MemoryError {
    fn from(error: std::io::Error) -> Self {
        Self::new(500, format!("读写记忆失败：{error}"))
    }
}
impl From<StorageError> for MemoryError {
    fn from(error: StorageError) -> Self {
        Self::new(error.status(), error.to_string())
    }
}
pub type MemoryResult<T> = Result<T, MemoryError>;

#[derive(Clone, Debug)]
pub struct MemoryConfig {
    pub enabled: bool,
    pub embeddingModel: Option<String>,
    pub extractorModel: Option<String>,
    pub consolidationModel: Option<String>,
    pub consolidationInterval: String,
    pub ephemeralRetentionDays: u32,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            embeddingModel: None,
            extractorModel: None,
            consolidationModel: None,
            consolidationInterval: "weekly".to_owned(),
            ephemeralRetentionDays: 30,
        }
    }
}

pub fn normalizeInterval(raw: Option<&str>) -> &'static str {
    match raw.map(jsTrim) {
        Some("daily") => "daily",
        Some("every3d") => "every3d",
        Some("weekly") => "weekly",
        Some("biweekly") => "biweekly",
        Some("manual") => "manual",
        _ => "weekly",
    }
}

pub fn normalizeRetentionDays(raw: Option<u64>) -> u32 {
    match raw {
        Some(14) => 14,
        Some(30) => 30,
        Some(90) => 90,
        _ => 30,
    }
}

/// 从 `settings.json` 解析记忆配置，自动兼容旧版 `settings.personalization` 字段。
pub fn parseSettingsConfig(settingsRoot: &serde_json::Value) -> MemoryConfig {
    let settingsObj = &settingsRoot["settings"];
    let mem = &settingsObj["memory"];
    let prefs = &settingsObj["personalization"];
    let enabled = mem
        .get("enabled")
        .and_then(serde_json::Value::as_bool)
        .or_else(|| prefs.get("memoryEnabled").and_then(serde_json::Value::as_bool))
        .unwrap_or(true);
    let embeddingModel = mem
        .get("embeddingModelId")
        .and_then(serde_json::Value::as_str)
        .or_else(|| prefs.get("embeddingModelId").and_then(serde_json::Value::as_str))
        .map(jsTrim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let extractorModel = mem
        .get("extractorModelId")
        .and_then(serde_json::Value::as_str)
        .map(jsTrim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let consolidationModel = mem
        .get("consolidationModelId")
        .and_then(serde_json::Value::as_str)
        .map(jsTrim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let consolidationInterval = normalizeInterval(
        mem.get("consolidationInterval")
            .and_then(serde_json::Value::as_str),
    )
    .to_owned();
    let ephemeralRetentionDays = normalizeRetentionDays(
        mem.get("ephemeralRetentionDays")
            .and_then(serde_json::Value::as_u64),
    );
    MemoryConfig {
        enabled,
        embeddingModel,
        extractorModel,
        consolidationModel,
        consolidationInterval,
        ephemeralRetentionDays,
    }
}

struct Settings {
    enabled: bool,
    model: Option<String>,
    extractorModel: Option<String>,
    consolidationModel: Option<String>,
    consolidationInterval: String,
    ephemeralRetentionDays: u32,
    generation: u64,
    disableOrClearGeneration: u64,
}
impl Settings {
    fn requireEnabled(&self) -> MemoryResult<()> {
        if self.enabled {
            Ok(())
        } else {
            Err(MemoryError::new(
                403,
                "本地记忆已关闭，请遵循用户的设置，不再读取或保存记忆",
            ))
        }
    }
}
struct State {
    db: Option<Connection>,
    ephDb: Option<Connection>,
    settings: Settings,
    indexTask: Option<JoinHandle<()>>,
    pendingIndex: Option<(std::sync::Arc<dyn MemoryEmbedder>, Option<String>)>,
    failedAt: Option<Instant>,
}
impl State {
    fn db(&self) -> MemoryResult<&Connection> {
        self.db.as_ref().ok_or_else(closed)
    }
    fn ephDb(&self) -> MemoryResult<&Connection> {
        self.ephDb.as_ref().ok_or_else(closed)
    }
}
fn closed() -> MemoryError {
    MemoryError::new(503, "记忆库已交接")
}

pub struct MemoryStore {
    identity: Uuid,
    memoryDir: PathBuf,
    workspaceLeaseDir: Option<PathBuf>,
    documents: ScopedFiles,
    /// 库在网络共享上时的跨进程锁；`lock()` 每次进入，本机磁盘为 `None`。
    share: Option<UncSqliteShare>,
    state: Mutex<State>,
    sidecar: Arc<SidecarExtractor>,
}

/// `lock()` 的结果：先放开跨进程共享锁，再放开本进程状态锁（字段按声明顺序析构）。
struct StateGuard<'a> {
    _share: Option<UncSqliteAccess>,
    state: MutexGuard<'a, State>,
}
impl std::ops::Deref for StateGuard<'_> {
    type Target = State;
    fn deref(&self) -> &State {
        &self.state
    }
}
impl std::ops::DerefMut for StateGuard<'_> {
    fn deref_mut(&mut self) -> &mut State {
        &mut self.state
    }
}

fn shareError(error: StorageError) -> MemoryError {
    match error {
        StorageError::Busy => MemoryError::new(
            503,
            "记忆库正被另一个 Coda 应用使用，请稍后重试",
        ),
        StorageError::Io(e) if e.kind() == std::io::ErrorKind::Unsupported => {
            MemoryError::new(500, format!("无法打开记忆库：{e}"))
        }
        other => other.into(),
    }
}

impl MemoryStore {
    /// drainLegacy 返回前须关闭旧入口、等所有旧索引/整理完成并关闭 Bun 连接；失败时绝不打开库。
    pub fn openAfterDrain(
        dataRoot: &Path,
        drainLegacy: impl FnOnce() -> MemoryResult<()>,
    ) -> MemoryResult<Self> {
        Self::openInternal(dataRoot, None, drainLegacy)
    }

    /// 打开绑定到特定工程工作区租约目录的独立 `MemoryStore`（如 Coda for Science 一论文一库），
    /// 后台向量索引、过期清理与整理写回均受同一工作区租约约束。
    pub fn openWorkspaceAfterDrain(
        dataRoot: &Path,
        workspaceLeaseDir: PathBuf,
        drainLegacy: impl FnOnce() -> MemoryResult<()>,
    ) -> MemoryResult<Self> {
        Self::openInternal(dataRoot, Some(workspaceLeaseDir), drainLegacy)
    }

    fn openInternal(
        dataRoot: &Path,
        workspaceLeaseDir: Option<PathBuf>,
        drainLegacy: impl FnOnce() -> MemoryResult<()>,
    ) -> MemoryResult<Self> {
        drainLegacy()?;
        Ok(Self::fromOpened(store::open(dataRoot)?, workspaceLeaseDir))
    }

    fn fromOpened(opened: store::Opened, workspaceLeaseDir: Option<PathBuf>) -> Self {
        let store::Opened {
            db,
            ephDb,
            documents,
            memoryDir,
            share,
        } = opened;
        Self {
            identity: Uuid::new_v4(),
            memoryDir,
            workspaceLeaseDir,
            documents,
            share,
            state: Mutex::new(State {
                db: Some(db),
                ephDb: Some(ephDb),
                settings: Settings {
                    enabled: true,
                    model: None,
                    extractorModel: None,
                    consolidationModel: None,
                    consolidationInterval: "weekly".to_owned(),
                    ephemeralRetentionDays: 30,
                    generation: 0,
                    disableOrClearGeneration: 0,
                },
                indexTask: None,
                pendingIndex: None,
                failedAt: None,
            }),
            sidecar: Arc::new(SidecarExtractor::new()),
        }
    }

    pub fn sidecar(&self) -> &Arc<SidecarExtractor> {
        &self.sidecar
    }

    pub fn sidecarStatus(&self) -> SidecarStatus {
        self.sidecar.status()
    }

    pub fn assertWorkspaceLease(&self, leaseClient: Option<&str>) -> MemoryResult<()> {
        let Some(ref wsDir) = self.workspaceLeaseDir else {
            return Ok(());
        };
        coda_core::lease::Leases::assertWrite(wsDir, leaseClient).map_err(|err| match err {
            StorageError::Lost | StorageError::Held => {
                MemoryError::new(409, "项目已被其他客户端接管，本次写入已拒绝，请重新打开项目")
            }
            other => other.into(),
        })
    }

    pub fn memoryDirectory(&self) -> &Path {
        &self.memoryDir
    }

    pub(crate) fn embeddingModel(&self) -> MemoryResult<Option<String>> {
        let state = self.lock()?;
        state.db()?;
        Ok(state.settings.model.clone().filter(|_| state.settings.enabled))
    }

    pub fn currentConfig(&self) -> MemoryResult<MemoryConfig> {
        let state = self.lock()?;
        state.db()?;
        Ok(MemoryConfig {
            enabled: state.settings.enabled,
            embeddingModel: state.settings.model.clone(),
            extractorModel: state.settings.extractorModel.clone(),
            consolidationModel: state.settings.consolidationModel.clone(),
            consolidationInterval: state.settings.consolidationInterval.clone(),
            ephemeralRetentionDays: state.settings.ephemeralRetentionDays,
        })
    }

    fn lock(&self) -> MemoryResult<StateGuard<'_>> {
        let state = self
            .state
            .lock()
            .map_err(|_| MemoryError::new(503, "记忆库锁不可用"))?;
        let share = self
            .share
            .as_ref()
            .map(UncSqliteShare::enter)
            .transpose()
            .map_err(shareError)?;
        Ok(StateGuard {
            _share: share,
            state,
        })
    }

    /// 配置和写入在同一把锁下生效。中途关闭再开启也不能恢复早先的整理任务。
    pub fn configure(&self, enabled: bool, model: Option<&str>) -> MemoryResult<()> {
        let mut state = self.lock()?;
        state.db()?;
        if state.settings.enabled && !enabled {
            state.settings.generation += 1;
            state.settings.disableOrClearGeneration += 1;
            self.sidecar.clearIssue();
            self.sidecar.invalidateAll();
        }
        state.settings.enabled = enabled;
        state.settings.model = model
            .map(jsTrim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        Ok(())
    }

    pub fn configureFull(&self, config: MemoryConfig) -> MemoryResult<()> {
        let mut state = self.lock()?;
        state.db()?;
        let nextModel = config
            .embeddingModel
            .as_deref()
            .map(jsTrim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        let nextExtractorModel = config
            .extractorModel
            .as_deref()
            .map(jsTrim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        let disabling = state.settings.enabled && !config.enabled;
        let embeddingChanged = state.settings.model != nextModel;
        let extractorChanged = state.settings.extractorModel != nextExtractorModel;
        if disabling {
            state.settings.disableOrClearGeneration += 1;
        }
        if disabling || embeddingChanged {
            state.failedAt = None;
        }
        if disabling || embeddingChanged || extractorChanged {
            state.settings.generation += 1;
        }
        if disabling || extractorChanged {
            self.sidecar.clearIssue();
        }
        if disabling || nextExtractorModel.is_none() {
            self.sidecar.invalidateAll();
        }
        state.settings.enabled = config.enabled;
        state.settings.model = nextModel;
        state.settings.extractorModel = nextExtractorModel;
        state.settings.consolidationModel = config
            .consolidationModel
            .as_deref()
            .map(jsTrim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        state.settings.consolidationInterval =
            normalizeInterval(Some(&config.consolidationInterval)).to_owned();
        state.settings.ephemeralRetentionDays =
            normalizeRetentionDays(Some(u64::from(config.ephemeralRetentionDays)));
        Ok(())
    }

    pub fn pruneExpiredEphemeral(&self) -> MemoryResult<usize> {
        self.pruneExpiredEphemeralWithLease(None)
    }

    pub fn pruneExpiredEphemeralWithLease(&self, leaseClient: Option<&str>) -> MemoryResult<usize> {
        let state = self.lock()?;
        self.assertWorkspaceLease(leaseClient)?;
        let days = state.settings.ephemeralRetentionDays;
        ephemeral::pruneExpired(state.ephDb()?, days)
    }

    pub fn addNewsMemory(
        &self,
        content: &str,
        sourceUrl: Option<&str>,
        why: Option<&str>,
        pinned: bool,
    ) -> MemoryResult<MemoryEntry> {
        let state = self.lock()?;
        state.settings.requireEnabled()?;
        let db = state.db()?;
        store::addWithMeta(
            db,
            "owner",
            pinned,
            HighTierMeta {
                tier: if pinned { "S" } else { "A" },
                kind: "fact",
                why,
            },
            MemoryWrite {
                writer: "Coda News",
                speaker: Some("主人"),
                source: sourceUrl,
                content,
            },
            None,
        )
    }

    /// 拒绝新操作并等待已经发出的后台请求结束。返回后可安全打开下一任写者。
    pub async fn closeForHandoff(&self) -> MemoryResult<()> {
        let (db, ephDb, task) = {
            let mut state = self.lock()?;
            self.sidecar.invalidateAll();
            (
                state.db.take().ok_or_else(closed)?,
                state.ephDb.take().ok_or_else(closed)?,
                state.indexTask.take(),
            )
        };
        if let Some(task) = task {
            task.await
                .map_err(|e| MemoryError::new(500, format!("排空记忆索引失败：{e}")))?;
        }
        ephDb.close().map_err(|(_, error)| MemoryError::from(error))?;
        db.close().map_err(|(_, error)| MemoryError::from(error))
    }
}

fn jsLength(text: &str) -> usize {
    text.encode_utf16().count()
}
fn jsWhitespace(c: char) -> bool {
    matches!(c, '\u{0009}'..='\u{000D}' | ' ' | '\u{00A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}')
}
fn jsTrim(text: &str) -> &str {
    text.trim_matches(jsWhitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn localStoreKeepsWalAndReopensAfterHandoff() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = MemoryStore::openAfterDrain(dir.path(), || Ok(())).expect("open");
        assert!(store.share.is_none());
        assert!(store.pinnedMemories("science:workspace").expect("read").is_empty());
        for name in ["memory.db", "ephemeral.db"] {
            let probe = Connection::open(store.memoryDirectory().join(name)).expect("probe");
            let mode: String = probe
                .query_row("pragma journal_mode", [], |r| r.get(0))
                .expect("journal mode");
            assert_eq!(mode, "wal", "{name}");
        }
        store.closeForHandoff().await.expect("close");
        let reopened = MemoryStore::openAfterDrain(dir.path(), || Ok(())).expect("reopen");
        assert!(reopened.currentConfig().expect("config").enabled);
    }
}
