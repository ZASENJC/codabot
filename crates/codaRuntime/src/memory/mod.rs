//! 本机记忆的单一写者。每个数据根由宿主持有一个实例，模型请求期间不占数据库锁。
#![allow(non_snake_case, non_upper_case_globals)]

pub(crate) mod control;
mod context;
mod document;
mod extraction;
mod search;
mod store;
mod tool;
mod vector;

pub use context::{BotMemoryBinding, MemoryContext, MemoryScope};
pub use extraction::MemoryExtraction;
pub use search::searchTerms;
pub use store::{MemoryEntry, MemoryWrite};
pub use vector::{EmbeddingStats, MemoryEmbedder, MemoryEmbeddingFuture};

use coda_core::storage::{ScopedFiles, StorageError};
use rusqlite::{Connection, TransactionBehavior};
use std::{
    fmt,
    path::Path,
    sync::{Mutex, MutexGuard},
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

struct Settings {
    enabled: bool,
    model: Option<String>,
    generation: u64,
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
    settings: Settings,
    indexTask: Option<JoinHandle<()>>,
    indexAgain: bool,
    failedAt: Option<Instant>,
}
impl State {
    fn db(&self) -> MemoryResult<&Connection> {
        self.db.as_ref().ok_or_else(closed)
    }
}
fn closed() -> MemoryError {
    MemoryError::new(503, "记忆库已交接")
}

pub struct MemoryStore {
    identity: Uuid,
    documents: ScopedFiles,
    state: Mutex<State>,
}

impl MemoryStore {
    /// drainLegacy 返回前须关闭旧入口、等所有旧索引/整理完成并关闭 Bun 连接；失败时绝不打开库。
    pub fn openAfterDrain(
        dataRoot: &Path,
        drainLegacy: impl FnOnce() -> MemoryResult<()>,
    ) -> MemoryResult<Self> {
        drainLegacy()?;
        let (db, documents) = store::open(dataRoot)?;
        Ok(Self {
            identity: Uuid::new_v4(),
            documents,
            state: Mutex::new(State {
                db: Some(db),
                settings: Settings {
                    enabled: true,
                    model: None,
                    generation: 0,
                },
                indexTask: None,
                indexAgain: false,
                failedAt: None,
            }),
        })
    }

    pub(crate) fn embeddingModel(&self) -> MemoryResult<Option<String>> {
        let state = self.lock()?;
        state.db()?;
        Ok(state.settings.model.clone().filter(|_| state.settings.enabled))
    }

    fn lock(&self) -> MemoryResult<MutexGuard<'_, State>> {
        self.state
            .lock()
            .map_err(|_| MemoryError::new(503, "记忆库锁不可用"))
    }

    /// 配置和写入在同一把锁下生效。中途关闭再开启也不能恢复早先的整理任务。
    pub fn configure(&self, enabled: bool, model: Option<&str>) -> MemoryResult<()> {
        let mut state = self.lock()?;
        state.db()?;
        if state.settings.enabled && !enabled {
            state.settings.generation += 1;
        }
        state.settings.enabled = enabled;
        state.settings.model = model
            .map(jsTrim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        Ok(())
    }

    fn transaction<T>(
        &self,
        run: impl FnOnce(&Connection, &Settings) -> MemoryResult<T>,
    ) -> MemoryResult<T> {
        self.transactionIfOpen(run)?.ok_or_else(closed)
    }

    fn transactionIfOpen<T>(
        &self,
        run: impl FnOnce(&Connection, &Settings) -> MemoryResult<T>,
    ) -> MemoryResult<Option<T>> {
        let mut state = self.lock()?;
        let State { db, settings, .. } = &mut *state;
        let Some(db) = db.as_mut() else {
            return Ok(None);
        };
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let value = run(&tx, settings)?;
        tx.commit()?;
        Ok(Some(value))
    }

    /// 拒绝新操作并等待已经发出的后台请求结束。返回后可安全打开下一任写者。
    pub async fn closeForHandoff(&self) -> MemoryResult<()> {
        let (db, task) = {
            let mut state = self.lock()?;
            (state.db.take().ok_or_else(closed)?, state.indexTask.take())
        };
        if let Some(task) = task {
            task.await
                .map_err(|e| MemoryError::new(500, format!("排空记忆索引失败：{e}")))?;
        }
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
