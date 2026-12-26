use super::*;
use coda_core::storage::UncSqliteShare;
use rusqlite::{OpenFlags, OptionalExtension, Row, params};
use serde::Serialize;
use std::{collections::HashSet, fs, io::ErrorKind, path::PathBuf, time::Duration};

// 与旧库共用表、外部内容 FTS5 索引和触发器。失效属于历史记录，不从 FTS 单独删除。
const schema: &str = "
create table if not exists memories (
  seq integer primary key,
  id text not null unique,
  scope text not null,
  content text not null,
  terms text not null,
  pinned integer not null default 0,
  speaker text,
  writer text not null,
  source text,
  createdAt text not null,
  updatedAt text not null,
  invalidAt text,
  invalidReason text,
  supersededBy text
);
create index if not exists memoriesScope on memories (scope, invalidAt);
create virtual table if not exists memoriesFts using fts5 (terms, content = 'memories', content_rowid = 'seq', tokenize = 'unicode61');
create trigger if not exists memoriesInsert after insert on memories begin
  insert into memoriesFts (rowid, terms) values (new.seq, new.terms);
end;
create trigger if not exists memoriesDelete after delete on memories begin
  insert into memoriesFts (memoriesFts, rowid, terms) values ('delete', old.seq, old.terms);
end;
create trigger if not exists memoriesUpdateTerms after update of terms on memories begin
  insert into memoriesFts (memoriesFts, rowid, terms) values ('delete', old.seq, old.terms);
  insert into memoriesFts (rowid, terms) values (new.seq, new.terms);
end;
create table if not exists sessionDigests (
  botFile text primary key,
  botName text not null default '',
  l0Abstract text not null default '',
  fileSha256 text not null default '',
  dirtySince text,
  consolidatedAt text,
  exportedIds text,
  archiveStale integer not null default 0,
  embedding blob,
  embeddingModel text
);
create table if not exists memoryMeta (
  key text primary key,
  value text not null
);
create table if not exists clearedTargets (
  botFile text primary key,
  clearedEpoch integer not null
);
create table if not exists skillIndex (
  id text primary key,
  botFile text,
  skillName text not null,
  skillPath text not null,
  abstractText text not null,
  terms text not null default '',
  fileSha256 text not null,
  updatedAt text not null,
  embedding blob,
  embeddingModel text
);
create index if not exists skillIndexBot on skillIndex (botFile);
create table if not exists extractionCursors (
  sessionKey text primary key,
  scopeKey text not null,
  leafId text not null,
  updatedAt text not null
);
create index if not exists extractionCursorsScope on extractionCursors (scopeKey);";

pub(super) fn rejectLink(path: &Path) -> MemoryResult<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            #[cfg(windows)]
            let link = {
                use std::os::windows::fs::MetadataExt;
                meta.file_attributes() & 0x400 != 0
            };
            #[cfg(not(windows))]
            let link = meta.is_symlink();
            if link {
                Err(MemoryError::new(403, "不能通过符号链接打开数据库"))
            } else {
                Ok(())
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub(super) struct Opened {
    pub db: Connection,
    pub ephDb: Connection,
    pub documents: ScopedFiles,
    pub memoryDir: PathBuf,
    pub share: Option<UncSqliteShare>,
}

/// 网络共享（含 WSL 的 `\\wsl.localhost\...`）上的库：Windows 文件锁与 WAL 共享内存都不可用，
/// 改用 `UncSqliteShare` 的 VFS 与 DELETE 日志，跨进程互斥由每次 `lock()` 时进入的共享锁承担。
#[cfg(windows)]
fn uncShare(root: &Path, dbPath: &Path) -> MemoryResult<Option<UncSqliteShare>> {
    if !coda_core::path::isUncPath(root) {
        return Ok(None);
    }
    UncSqliteShare::probe(dbPath).map(Some).map_err(shareError)
}

#[cfg(not(windows))]
fn uncShare(_root: &Path, _dbPath: &Path) -> MemoryResult<Option<UncSqliteShare>> {
    Ok(None)
}

pub(super) fn openConnection(
    path: &Path,
    share: Option<&UncSqliteShare>,
) -> MemoryResult<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let db = match share {
        Some(share) => Connection::open_with_flags_and_vfs(path, flags, share.vfs())?,
        None => Connection::open_with_flags(path, flags)?,
    };
    db.busy_timeout(Duration::from_secs(5))?;
    Ok(db)
}

/// 本机磁盘用 WAL；网络共享或 Linux 网络文件系统 / FUSE 上 WAL 的共享内存不可用，改用 DELETE。
pub(super) fn setJournalMode(
    db: &Connection,
    share: Option<&UncSqliteShare>,
    label: &str,
) -> MemoryResult<()> {
    #[cfg(target_os = "linux")]
    {
        let networkOrFuse = share.is_some()
            || db
                .path()
                .map(Path::new)
                .is_some_and(coda_core::linuxEnv::isNetworkOrFuseFs);
        let wanted = if networkOrFuse { "delete" } else { "wal" };
        let mode: String =
            db.query_row(&format!("pragma journal_mode = {wanted}"), [], |r| r.get(0))?;
        if mode.eq_ignore_ascii_case(wanted)
            || (share.is_none() && networkOrFuse && mode.eq_ignore_ascii_case("wal"))
        {
            Ok(())
        } else if networkOrFuse {
            Err(MemoryError::new(500, format!("{label}无法切换到网络共享可用的日志模式")))
        } else {
            Err(MemoryError::new(500, format!("{label}无法启用 WAL")))
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let wanted = if share.is_some() { "delete" } else { "wal" };
        let mode: String =
            db.query_row(&format!("pragma journal_mode = {wanted}"), [], |r| r.get(0))?;
        if mode.eq_ignore_ascii_case(wanted) {
            Ok(())
        } else if share.is_some() {
            Err(MemoryError::new(500, format!("{label}无法切换到网络共享可用的日志模式")))
        } else {
            Err(MemoryError::new(500, format!("{label}无法启用 WAL")))
        }
    }
}

pub(super) fn open(dataRoot: &Path) -> MemoryResult<Opened> {
    openIn(dataRoot, "memories")
}

/// 在 `<dataRoot>/<dirName>/` 打开记忆库；主库与论文工作区用 `memories`，QQ 会话独立库用 `.memory`。
pub(super) fn openIn(dataRoot: &Path, dirName: &str) -> MemoryResult<Opened> {
    if !dataRoot.is_absolute() {
        return Err(MemoryError::new(400, "记忆数据目录必须是绝对路径"));
    }
    rejectLink(dataRoot)?;
    fs::create_dir_all(dataRoot)?;
    // 规范化受信根后再拼固定目录，兼容系统临时目录本身通过软链接挂载的情况。
    let root = dataRoot.canonicalize()?;
    let directory = root.join(dirName);
    rejectLink(&directory)?;
    fs::create_dir_all(&directory)?;
    for file in [
        "memory.db",
        "memory.db-wal",
        "memory.db-shm",
        "memory.db-journal",
    ] {
        rejectLink(&directory.join(file))?;
    }
    let dbPath = directory.join("memory.db");
    let share = uncShare(&root, &dbPath)?;
    let _access = share
        .as_ref()
        .map(UncSqliteShare::enter)
        .transpose()
        .map_err(shareError)?;
    let mut db = openConnection(&dbPath, share.as_ref())?;
    setJournalMode(&db, share.as_ref(), "记忆库")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let hadIndex: bool = tx.query_row(
        "select exists(select 1 from sqlite_master where name = 'memoriesFts')",
        [],
        |r| r.get(0),
    )?;
    tx.execute_batch(schema)?;
    let existingColumns = tx
        .prepare("select name from pragma_table_info('memories')")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut addedTier = false;
    for (name, ddl) in [
        (
            "embedding",
            "alter table memories add column embedding blob",
        ),
        (
            "embeddingModel",
            "alter table memories add column embeddingModel text",
        ),
        (
            "tier",
            "alter table memories add column tier text not null default 'A'",
        ),
        (
            "kind",
            "alter table memories add column kind text not null default 'fact'",
        ),
        ("why", "alter table memories add column why text"),
        (
            "hitCount",
            "alter table memories add column hitCount integer not null default 0",
        ),
        ("lastHitAt", "alter table memories add column lastHitAt text"),
    ] {
        if !existingColumns.iter().any(|column| column == name) {
            tx.execute_batch(ddl)?;
            if name == "tier" {
                addedTier = true;
            }
        }
    }
    if addedTier {
        tx.execute("update memories set tier = 'S' where pinned = 1", [])?;
    }
    let digestColumns = tx
        .prepare("select name from pragma_table_info('sessionDigests')")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if !digestColumns.iter().any(|column| column == "exportedIds") {
        tx.execute_batch("alter table sessionDigests add column exportedIds text")?;
    }
    if !digestColumns.iter().any(|column| column == "archiveStale") {
        tx.execute_batch("alter table sessionDigests add column archiveStale integer not null default 0")?;
    }
    if !hadIndex {
        tx.execute(
            "insert into memoriesFts(memoriesFts) values ('rebuild')",
            [],
        )?;
    }
    tx.commit()?;
    let ephDb = super::ephemeral::open(&directory, share.as_ref())?;
    Ok(Opened {
        db,
        ephDb,
        documents: ScopedFiles::openUnleased(&root)?,
        memoryDir: directory,
        share,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct MemoryEntry {
    pub id: String,
    pub scope: String,
    pub content: String,
    pub pinned: bool,
    pub tier: String,
    pub kind: String,
    pub why: Option<String>,
    pub hitCount: i64,
    pub lastHitAt: Option<String>,
    pub speaker: Option<String>,
    pub writer: String,
    pub source: Option<String>,
    pub createdAt: String,
    pub updatedAt: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionDigest {
    pub botFile: String,
    pub botName: String,
    pub l0Abstract: String,
    pub fileSha256: String,
    #[serde(skip)]
    pub(super) archiveStale: bool,
    pub dirtySince: Option<String>,
    pub consolidatedAt: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkillDigest {
    pub id: String,
    pub botFile: Option<String>,
    pub skillName: String,
    pub skillPath: String,
    pub abstractText: String,
    pub fileSha256: String,
    pub updatedAt: String,
}

pub(super) const columns: &str = "m.id, m.scope, m.content, m.pinned, m.tier, m.kind, m.why, m.hitCount, m.lastHitAt, m.speaker, m.writer, m.source, m.createdAt, m.updatedAt";

pub(super) fn entry(row: &Row<'_>) -> rusqlite::Result<MemoryEntry> {
    Ok(MemoryEntry {
        id: row.get(0)?,
        scope: row.get(1)?,
        content: row.get(2)?,
        pinned: row.get(3)?,
        tier: row.get(4)?,
        kind: row.get(5)?,
        why: row.get(6)?,
        hitCount: row.get(7)?,
        lastHitAt: row.get(8)?,
        speaker: row.get(9)?,
        writer: row.get(10)?,
        source: row.get(11)?,
        createdAt: row.get(12)?,
        updatedAt: row.get(13)?,
    })
}

#[derive(Clone, Copy)]
pub struct MemoryWrite<'a> {
    pub writer: &'a str,
    pub speaker: Option<&'a str>,
    pub source: Option<&'a str>,
    pub content: &'a str,
}

#[derive(Clone, Copy)]
pub struct HighTierMeta<'a> {
    pub tier: &'a str,
    pub kind: &'a str,
    pub why: Option<&'a str>,
}

impl<'a> Default for HighTierMeta<'a> {
    fn default() -> Self {
        Self {
            tier: "A",
            kind: "fact",
            why: None,
        }
    }
}

pub(super) fn readClearEpoch(db: &Connection) -> MemoryResult<u64> {
    let raw: Option<String> = db
        .query_row(
            "select value from memoryMeta where key = 'clearEpoch'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .as_deref()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0))
}

pub(super) fn bumpClearEpoch(db: &Connection) -> MemoryResult<u64> {
    let next = readClearEpoch(db)?.saturating_add(1);
    db.execute(
        "insert into memoryMeta (key, value) values ('clearEpoch', ?) on conflict(key) do update set value = excluded.value",
        [next.to_string()],
    )?;
    Ok(next)
}

pub(super) fn readTargetClearedEpoch(db: &Connection, botFile: &str) -> MemoryResult<Option<u64>> {
    let raw: Option<i64> = db
        .query_row(
            "select clearedEpoch from clearedTargets where botFile = ?",
            [botFile],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw.and_then(|n| u64::try_from(n).ok()))
}

fn scopeToDigestKey(scope: &str) -> Option<String> {
    if scope == "owner" {
        Some("__shared__".to_owned())
    } else if let Some(botFile) = scope.strip_prefix("agent:") {
        (!botFile.is_empty()).then(|| botFile.to_owned())
    } else if scope.starts_with("workspace:") {
        Some(scope.to_owned())
    } else {
        None
    }
}

fn scopeDigestKey(scope: &str) -> Option<&str> {
    if let Some(botFile) = scope.strip_prefix("agent:") {
        Some(botFile)
    } else if scope.starts_with("workspace:") {
        Some(scope)
    } else if scope == "science:workspace" {
        Some("__science__")
    } else if scope == super::context::qqChatScope {
        Some(super::context::qqChatDigestKey)
    } else if scope == "owner" {
        Some("__shared__")
    } else {
        None
    }
}

pub(super) fn markDirtyForScope(db: &Connection, scope: &str) -> MemoryResult<()> {
    if let Some(botFile) = scopeDigestKey(scope) {
        db.execute(
            "insert into sessionDigests (botFile, dirtySince) values (?, strftime('%Y-%m-%dT%H:%M:%fZ','now')) on conflict(botFile) do update set dirtySince = coalesce(sessionDigests.dirtySince, excluded.dirtySince)",
            [botFile],
        )?;
    }
    Ok(())
}

// 摘要没有逐条来源标记。撤回或更正一条事实时，同一写事务内先停用整个范围的旧摘要。
pub(super) fn invalidateDigest(db: &Connection, scope: &str) -> MemoryResult<()> {
    markDirtyForScope(db, scope)?;
    if let Some(key) = scopeDigestKey(scope) {
        db.execute(
            "update sessionDigests set l0Abstract = '', embedding = null, embeddingModel = null, archiveStale = 1 where botFile = ?",
            [key],
        )?;
    }
    Ok(())
}

fn active(db: &Connection, id: &str, scopes: &[String]) -> MemoryResult<MemoryEntry> {
    let sql = format!("select {columns} from memories m where id = ? and invalidAt is null");
    db.query_row(&sql, [id], entry)
        .optional()?
        .filter(|row| scopes.contains(&row.scope))
        .ok_or_else(|| {
            MemoryError::new(404, "找不到这条记忆，或这一轮不能改它；先用 search 确认 id")
        })
}

fn checkBudget(
    db: &Connection,
    scope: &str,
    content: &str,
    except: Option<&str>,
) -> MemoryResult<()> {
    let mut stmt = db.prepare(
        "select content from memories where scope = ? and pinned = 1 and invalidAt is null and id is not ?",
    )?;
    let used = stmt
        .query_map(params![scope, except], |row| row.get::<_, String>(0))?
        .try_fold(0, |sum, row| row.map(|s| sum + jsLength(&s)))?;
    if used + jsLength(content) > 500 {
        return Err(MemoryError::new(
            413,
            format!(
                "置顶记忆最多 500 字（已用 {used} 字），请先合并或失效旧的置顶条目，或改为不置顶"
            ),
        ));
    }
    Ok(())
}

// 正文相同与向量近似共用强化路径。纯命中不改更新时间，避免打断在途整理。
pub(super) fn reinforce(
    db: &Connection,
    existing: &MemoryEntry,
    tier: &str,
    pinned: bool,
    why: Option<&str>,
) -> MemoryResult<MemoryEntry> {
    let nextTier = if tier == "S" || existing.tier == "S" { "S" } else { "A" };
    let nextPinned = pinned || existing.pinned;
    let nextWhy = why.or(existing.why.as_deref());
    if nextPinned && !existing.pinned {
        checkBudget(db, &existing.scope, &existing.content, Some(&existing.id))?;
    }
    if nextTier != existing.tier || nextWhy != existing.why.as_deref() || nextPinned != existing.pinned {
        db.execute(
            "update memories set tier = ?, pinned = ?, why = ?, hitCount = hitCount + 1, updatedAt = strftime('%Y-%m-%dT%H:%M:%fZ','now'), lastHitAt = strftime('%Y-%m-%dT%H:%M:%fZ','now') where id = ?",
            params![nextTier, nextPinned, nextWhy, existing.id],
        )?;
        invalidateDigest(db, &existing.scope)?;
    } else {
        recordHits(db, std::slice::from_ref(&existing.id))?;
    }
    Ok(db.query_row(
        &format!("select {columns} from memories m where id = ?"),
        [&existing.id],
        entry,
    )?)
}

pub(super) fn addWithMeta(
    db: &Connection,
    scope: &str,
    pinned: bool,
    meta: HighTierMeta<'_>,
    write: MemoryWrite<'_>,
    except: Option<&str>,
) -> MemoryResult<MemoryEntry> {
    let trimmed = jsTrim(write.content);
    if trimmed.is_empty() {
        return Err(MemoryError::new(400, "记忆内容不能为空"));
    }
    if jsLength(trimmed) > 500 {
        return Err(MemoryError::new(
            413,
            "每条记忆最多 500 字，请拆成几条或写得更精炼",
        ));
    }
    let effectiveTier = if pinned || meta.tier == "S" { "S" } else { "A" };
    // 同作用域同正文去重：若已存在有效记录，直接强化命中并在需要时提升至 S 级，避免堆积重复行。
    if except.is_none()
        && let Some(existing) = db
            .query_row(
                &format!(
                    "select {columns} from memories m where scope = ? and content = ? and invalidAt is null limit 1"
                ),
                params![scope, trimmed],
                entry,
            )
            .optional()?
    {
        return reinforce(db, &existing, effectiveTier, pinned, meta.why);
    }
    if pinned {
        checkBudget(db, scope, trimmed, except)?;
    }
    let id = Uuid::new_v4().to_string();
    db.execute(
        "insert into memories (id, scope, content, terms, pinned, tier, kind, why, hitCount, speaker, writer, source, createdAt, updatedAt) values (?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%fZ','now'), strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
        params![
            id,
            scope,
            trimmed,
            searchTerms(trimmed).join(" "),
            pinned,
            effectiveTier,
            meta.kind,
            meta.why,
            write.speaker,
            write.writer,
            write.source,
        ],
    )?;
    markDirtyForScope(db, scope)?;
    Ok(db.query_row(
        &format!("select {columns} from memories m where id = ?"),
        [id],
        entry,
    )?)
}

pub(super) fn updateWithMeta(
    db: &Connection,
    id: &str,
    scopes: &[String],
    tierOverride: Option<&str>,
    whyOverride: Option<&str>,
    write: MemoryWrite<'_>,
) -> MemoryResult<MemoryEntry> {
    let old = active(db, id, scopes)?;
    let tier = match tierOverride {
        Some("S") => "S",
        Some("A") if !old.pinned => "A",
        _ => old.tier.as_str(),
    };
    let meta = HighTierMeta {
        tier,
        kind: &old.kind,
        why: whyOverride.or(old.why.as_deref()),
    };
    let new = addWithMeta(db, &old.scope, old.pinned, meta, write, Some(id))?;
    db.execute(
        "update memories set hitCount = ? where id = ?",
        params![old.hitCount, new.id],
    )?;
    db.execute(
        "update memories set invalidAt = ?, invalidReason = '更新', supersededBy = ? where id = ?",
        params![new.createdAt, new.id, id],
    )?;
    invalidateDigest(db, &old.scope)?;
    Ok(db.query_row(
        &format!("select {columns} from memories m where id = ?"),
        [new.id],
        entry,
    )?)
}

pub(super) fn invalidate(
    db: &Connection,
    id: &str,
    scopes: &[String],
    reason: &str,
) -> MemoryResult<()> {
    let old = active(db, id, scopes)?;
    db.execute(
        "update memories set invalidAt = strftime('%Y-%m-%dT%H:%M:%fZ','now'), invalidReason = ? where id = ?",
        params![reason, id],
    )?;
    invalidateDigest(db, &old.scope)?;
    Ok(())
}

pub(super) fn recordHits(db: &Connection, ids: &[String]) -> MemoryResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    db.execute(
        "update memories set hitCount = hitCount + 1, lastHitAt = strftime('%Y-%m-%dT%H:%M:%fZ','now') where id in (select value from json_each(?)) and invalidAt is null",
        [serde_json::json!(ids).to_string()],
    )?;
    Ok(())
}

/// 规范化会话文件绝对路径作为 `extractionCursors.sessionKey`（统一使用 `coda_core::path::canonicalizePath` / `simplifyPath`）。
/// `relFile` 是相对 `.agent/sessions/` 的路径（如 `"bot-xxx.jsonl"` 或子目录路径）。
pub fn normalizeSessionKey(workspace: &Path, relFile: &str) -> String {
    let mut path = coda_core::path::canonicalizePath(workspace)
        .unwrap_or_else(|_| coda_core::path::simplifyPath(workspace));
    path.push(".agent");
    path.push("sessions");
    for segment in relFile.split(['/', '\\']) {
        if !segment.is_empty() && segment != "." && segment != ".." {
            path.push(segment);
        }
    }
    coda_core::path::simplifyPath(&path)
        .to_string_lossy()
        .into_owned()
}

/// 写入或推进一条旁路提取游标；旁路批次落盘时与记忆写入在同一主库事务内调用。
pub(super) fn upsertExtractionCursor(
    db: &Connection,
    sessionKey: &str,
    scopeKey: &str,
    leafId: &str,
) -> MemoryResult<()> {
    db.execute(
        "insert into extractionCursors (sessionKey, scopeKey, leafId, updatedAt) values (?, ?, ?, strftime('%Y-%m-%dT%H:%M:%fZ','now')) on conflict(sessionKey) do update set scopeKey = excluded.scopeKey, leafId = excluded.leafId, updatedAt = excluded.updatedAt",
        params![sessionKey, scopeKey, leafId],
    )?;
    Ok(())
}

impl MemoryStore {
    pub fn getExtractionCursor(&self, sessionKey: &str) -> MemoryResult<Option<String>> {
        let state = self.lock()?;
        let db = state.db()?;
        let leaf: Option<String> = db
            .query_row(
                "select leafId from extractionCursors where sessionKey = ?",
                [sessionKey],
                |r| r.get(0),
            )
            .optional()?;
        Ok(leaf)
    }

    pub fn setExtractionCursor(
        &self,
        sessionKey: &str,
        scopeKey: &str,
        leafId: &str,
    ) -> MemoryResult<()> {
        let _ = self.setExtractionCursorGuarded(sessionKey, scopeKey, leafId, || true)?;
        Ok(())
    }

    /// 在持有 `MemoryStore` 状态锁时校验条件再写入游标，保证与删会话/清库的 `invalidate*` 严格线性化、无竞态复活。
    pub(crate) fn setExtractionCursorGuarded(
        &self,
        sessionKey: &str,
        scopeKey: &str,
        leafId: &str,
        allow: impl FnOnce() -> bool,
    ) -> MemoryResult<bool> {
        let state = self.lock()?;
        let db = state.db()?;
        if !allow() {
            return Ok(false);
        }
        upsertExtractionCursor(db, sessionKey, scopeKey, leafId)?;
        Ok(true)
    }

    /// 清理会话文件已在磁盘上不存在（`ErrorKind::NotFound`）的孤儿游标行；磁盘 `symlink_metadata` 在锁外执行，不因临时 I/O 错误误删。
    pub fn pruneOrphanExtractionCursors(&self) -> MemoryResult<usize> {
        let rows: Vec<(String, String)> = {
            let state = self.lock()?;
            let db = state.db()?;
            let mut stmt = db.prepare("select sessionKey, updatedAt from extractionCursors")?;
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?
        };
        if rows.is_empty() {
            return Ok(0);
        }
        let orphans: Vec<(String, String)> = rows
            .into_iter()
            .filter(|(key, _)| {
                matches!(
                    fs::symlink_metadata(Path::new(key)),
                    Err(e) if e.kind() == ErrorKind::NotFound
                )
            })
            .collect();
        if orphans.is_empty() {
            return Ok(0);
        }
        let mut state = self.lock()?;
        let db = state.db.as_mut().ok_or_else(closed)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut removed = 0usize;
        {
            let mut stmt = tx.prepare(
                "delete from extractionCursors where sessionKey = ? and updatedAt = ?",
            )?;
            for (key, updatedAt) in &orphans {
                removed += stmt.execute(params![key, updatedAt])?;
            }
        }
        tx.commit()?;
        Ok(removed)
    }

    /// 手机无工具检索入口，给单聊补充当前角色的摘要与最近持久记忆，和群聊隔离。
    pub(crate) fn phoneMemories(&self, file: &str) -> MemoryResult<Vec<String>> {
        let state = self.lock()?;
        state.settings.requireEnabled()?;
        let db = state.db()?;
        let mut remaining = 6000usize;
        let mut result = Vec::new();
        if let Some(summary) = Self::readDigestRow(db, file)?.map(|row| row.l0Abstract)
            && !summary.trim().is_empty() {
            let text = summary.chars().take(1200).collect::<String>();
            remaining -= text.chars().count();
            result.push(text);
        }
        let mut stmt = db.prepare(
            "select content from memories where scope = ? and invalidAt is null order by (pinned = 1 or tier = 'S') desc, updatedAt desc limit 30",
        )?;
        for row in stmt.query_map([format!("agent:{file}")], |r| r.get::<_,String>(0))? {
            let text = row?.chars().take(remaining).collect::<String>();
            remaining -= text.chars().count();
            result.push(text);
            if remaining == 0 { break; }
        }
        Ok(result)
    }

    pub fn pinnedMemories(&self, scope: &str) -> MemoryResult<Vec<String>> {
        let state = self.lock()?;
        state.settings.requireEnabled()?;
        let mut stmt = state.db()?.prepare(
            "select content from memories where scope = ? and (pinned = 1 or tier = 'S') and invalidAt is null order by case when pinned = 1 then 0 else 1 end, createdAt limit 30",
        )?;
        Ok(stmt
            .query_map([scope], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    pub fn countMemories(&self) -> MemoryResult<usize> {
        let state = self.lock()?;
        let main: usize = state
            .db()?
            .query_row("select count(*) from memories", [], |r| r.get(0))?;
        let eph: usize = state
            .ephDb()?
            .query_row("select count(*) from ephemeralMemories", [], |r| r.get(0))?;
        Ok(main + eph)
    }

    pub fn countActiveByTier(&self) -> MemoryResult<(usize, usize, usize)> {
        let state = self.lock()?;
        let db = state.db()?;
        let explicitCount: usize = db.query_row(
            "select count(*) from memories where invalidAt is null and tier = 'S'",
            [],
            |r| r.get(0),
        )?;
        let durableCount: usize = db.query_row(
            "select count(*) from memories where invalidAt is null and tier != 'S'",
            [],
            |r| r.get(0),
        )?;
        let ephCount =
            super::ephemeral::countActive(state.ephDb()?, state.settings.ephemeralRetentionDays)?;
        Ok((explicitCount, durableCount, ephCount))
    }

    pub fn removeMemoryScopes(&self, scopes: &[String]) -> MemoryResult<usize> {
        Ok(self.delete(Some(scopes), &[])?.0)
    }

    /// 预览指定会话（单个或批量）可归并至全局共享层的 S 级最高熵记忆。
    pub fn retainableMemoriesForBots(&self, botFiles: &[String]) -> MemoryResult<Vec<MemoryEntry>> {
        if botFiles.is_empty() {
            return Ok(Vec::new());
        }
        let scopes: Vec<String> = botFiles.iter().map(|f| format!("agent:{f}")).collect();
        let state = self.lock()?;
        let sql = format!(
            "select {columns} from memories m where invalidAt is null and tier = 'S' and scope in (select value from json_each(?)) order by updatedAt desc"
        );
        let mut stmt = state.db()?.prepare(&sql)?;
        let rows = stmt
            .query_map([serde_json::json!(scopes).to_string()], entry)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 删除会话前校验并复制已勾选的 S 级核心记忆至 `owner` 全局共享层（若任意勾选条目不存在则报错，不静默丢失）。
    /// 返回本次新插入的 `owner` 记忆 ID 列表与总保留条数，便于后续文件删除失败时回滚新插入记录。
    pub fn retainBotMemoriesToOwner(
        &self,
        botFile: &str,
        retainMemoryIds: &HashSet<String>,
    ) -> MemoryResult<(usize, Vec<String>)> {
        if retainMemoryIds.is_empty() {
            return Ok((0, Vec::new()));
        }
        let mut state = self.lock()?;
        let agentScope = format!("agent:{botFile}");
        let db = state.db.as_mut().ok_or_else(closed)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sql = format!(
            "select {columns} from memories m where scope = ? and invalidAt is null and tier = 'S'"
        );
        let candidates: Vec<MemoryEntry> = {
            let mut stmt = tx.prepare(&sql)?;
            stmt.query_map([&agentScope], entry)?
                .collect::<Result<Vec<_>, _>>()?
        };
        let byId: std::collections::HashMap<&str, &MemoryEntry> = candidates
            .iter()
            .map(|item| (item.id.as_str(), item))
            .collect();
        for requested in retainMemoryIds {
            if !byId.contains_key(requested.as_str()) {
                return Err(MemoryError::new(
                    409,
                    "部分勾选的核心记忆已变化或不存在，请刷新预览后重新确认删除",
                ));
            }
        }
        let mut retained = 0usize;
        let mut newlyCreatedIds = Vec::new();
        for item in &candidates {
            if !retainMemoryIds.contains(&item.id) {
                continue;
            }
            let alreadyInOwner: bool = tx.query_row(
                "select exists(select 1 from memories where scope = 'owner' and content = ? and invalidAt is null)",
                [jsTrim(&item.content)],
                |r| r.get(0),
            )?;
            let created = addWithMeta(
                &tx,
                "owner",
                false,
                HighTierMeta {
                    tier: "S",
                    kind: &item.kind,
                    why: item.why.as_deref(),
                },
                MemoryWrite {
                    writer: &format!("{}（删会话遗产归并）", item.writer),
                    speaker: item.speaker.as_deref(),
                    source: item.source.as_deref(),
                    content: &item.content,
                },
                None,
            )?;
            if !alreadyInOwner {
                newlyCreatedIds.push(created.id);
            }
            retained += 1;
        }
        tx.commit()?;
        Ok((retained, newlyCreatedIds))
    }

    /// 当删除会话文件失败时，回滚刚复制进 `owner` 作用域的全新记忆行。
    pub fn rollbackRetainedOwnerMemories(&self, insertedIds: &[String]) {
        if insertedIds.is_empty() {
            return;
        }
        if let Ok(mut state) = self.lock()
            && let Some(db) = state.db.as_mut()
            && let Ok(tx) = db.transaction_with_behavior(TransactionBehavior::Immediate)
        {
            let _ = tx.execute(
                "delete from memories where scope = 'owner' and id in (select value from json_each(?))",
                [serde_json::json!(insertedIds).to_string()],
            );
            let _ = tx.commit();
        }
    }

    /// 彻底清理指定 Bot 会话的私有与临时记忆、摘要、技能索引与旁路提取游标。
    pub fn removeBotScopesOnly(&self, botFile: &str) -> MemoryResult<usize> {
        let mut state = self.lock()?;
        let agentScope = format!("agent:{botFile}");
        let roomScope = format!("room:{botFile}");
        let removedMain = {
            let db = state.db.as_mut().ok_or_else(closed)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let scopesJson = serde_json::json!([agentScope, roomScope]).to_string();
            let removed = tx.execute(
                "delete from memories where scope in (select value from json_each(?))",
                [&scopesJson],
            )?;
            tx.execute("delete from sessionDigests where botFile = ?", [botFile])?;
            tx.execute("delete from skillIndex where botFile = ?", [botFile])?;
            tx.execute(
                "delete from extractionCursors where scopeKey in (select value from json_each(?))",
                [&scopesJson],
            )?;
            tx.commit()?;
            removed
        };
        let scopeList = [agentScope, roomScope];
        let removedEph = {
            let ephDb = state.ephDb.as_mut().ok_or_else(closed)?;
            super::ephemeral::removeScopes(ephDb, &scopeList)?
        };
        state.settings.generation += 1;
        self.sidecar.invalidateScopes(&scopeList);
        Ok(removedMain + removedEph)
    }

    /// 删除会话时原子保留已勾选的 S 级核心记忆至 `owner` 全局共享层，并彻底清理该会话剩余私有与临时记忆。
    #[allow(dead_code)]
    pub fn retainAndRemoveBotScopes(
        &self,
        botFile: &str,
        retainMemoryIds: Option<&HashSet<String>>,
    ) -> MemoryResult<(usize, usize)> {
        let retained = if let Some(keepIds) = retainMemoryIds {
            self.retainBotMemoriesToOwner(botFile, keepIds)?.0
        } else {
            0
        };
        let removed = self.removeBotScopesOnly(botFile)?;
        Ok((retained, removed))
    }

    pub fn clearMemoriesWithTargets(&self, knownTargets: &[String]) -> MemoryResult<(usize, u64)> {
        self.delete(None, knownTargets)
    }

    fn delete(
        &self,
        scopes: Option<&[String]>,
        knownTargets: &[String],
    ) -> MemoryResult<(usize, u64)> {
        let mut state = self.lock()?;
        let isFullClear = scopes.is_none();
        let ephScopes: Vec<String> = if isFullClear {
            let ephDb = state.ephDb()?;
            let mut stmt = ephDb.prepare("select distinct scope from ephemeralMemories")?;
            stmt.query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?
        } else {
            Vec::new()
        };
        let (removedMain, clearEpoch) = {
            let tx = state
                .db
                .as_mut()
                .ok_or_else(closed)?
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (removed, epoch) = match scopes {
                Some(scopes) => {
                    for scope in scopes {
                        if let Some(botFile) = scope.strip_prefix("agent:") {
                            tx.execute("delete from sessionDigests where botFile = ?", [botFile])?;
                            tx.execute("delete from skillIndex where botFile = ?", [botFile])?;
                        }
                    }
                    let scopesJson = serde_json::json!(scopes).to_string();
                    tx.execute(
                        "delete from extractionCursors where scopeKey in (select value from json_each(?))",
                        [&scopesJson],
                    )?;
                    let count = tx.execute(
                        "delete from memories where scope in (select value from json_each(?))",
                        [&scopesJson],
                    )?;
                    (count, readClearEpoch(&tx)?)
                }
                None => {
                    let mut targetKeys: HashSet<String> = knownTargets
                        .iter()
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect();
                    targetKeys.insert("__shared__".to_owned());
                    {
                        let mut stmt = tx.prepare("select distinct botFile from sessionDigests")?;
                        for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
                            let key = row?;
                            if !key.is_empty() {
                                targetKeys.insert(key);
                            }
                        }
                    }
                    {
                        let mut stmt = tx.prepare(
                            "select distinct botFile from skillIndex where botFile is not null",
                        )?;
                        for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
                            let key = row?;
                            if !key.is_empty() {
                                targetKeys.insert(key);
                            }
                        }
                    }
                    {
                        let mut stmt = tx.prepare("select distinct scope from memories")?;
                        for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
                            if let Some(key) = scopeToDigestKey(&row?) {
                                targetKeys.insert(key);
                            }
                        }
                    }
                    for sc in &ephScopes {
                        if let Some(key) = scopeToDigestKey(sc) {
                            targetKeys.insert(key);
                        }
                    }

                    tx.execute("delete from sessionDigests", [])?;
                    tx.execute("delete from skillIndex", [])?;
                    tx.execute("delete from extractionCursors", [])?;
                    let count = tx.execute("delete from memories", [])?;
                    let nextEpoch = bumpClearEpoch(&tx)?;
                    let epochI64 = i64::try_from(nextEpoch).unwrap_or(i64::MAX);
                    for key in targetKeys {
                        tx.execute(
                            "insert into clearedTargets (botFile, clearedEpoch) values (?, ?) on conflict(botFile) do update set clearedEpoch = excluded.clearedEpoch",
                            params![key, epochI64],
                        )?;
                    }
                    (count, nextEpoch)
                }
            };
            tx.commit()?;
            (removed, epoch)
        };
        let removedEph = {
            let ephDb = state.ephDb.as_mut().ok_or_else(closed)?;
            match scopes {
                Some(scopes) => super::ephemeral::removeScopes(ephDb, scopes)?,
                None => super::ephemeral::clear(ephDb)?,
            }
        };
        state.settings.generation += 1;
        if isFullClear {
            state.settings.disableOrClearGeneration += 1;
            self.sidecar.invalidateAll();
            self.sidecar.clearIssue();
        } else if let Some(scopes) = scopes {
            self.sidecar.invalidateScopes(scopes);
        }
        Ok((removedMain + removedEph, clearEpoch))
    }
}
