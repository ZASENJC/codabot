use super::*;
use rusqlite::{OpenFlags, OptionalExtension, Row, params};
use serde::Serialize;
use std::{fs, io::ErrorKind, time::Duration};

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
end;";

fn rejectLink(path: &Path) -> MemoryResult<()> {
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

pub(super) fn open(dataRoot: &Path) -> MemoryResult<(Connection, ScopedFiles)> {
    if !dataRoot.is_absolute() {
        return Err(MemoryError::new(400, "记忆数据目录必须是绝对路径"));
    }
    rejectLink(dataRoot)?;
    fs::create_dir_all(dataRoot)?;
    // 规范化受信根后再拼固定目录，兼容系统临时目录本身通过软链接挂载的情况。
    let root = dataRoot.canonicalize()?;
    let directory = root.join("memories");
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
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let mut db = Connection::open_with_flags(directory.join("memory.db"), flags)?;
    db.busy_timeout(Duration::from_secs(5))?;
    let mode: String = db.query_row("pragma journal_mode = wal", [], |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(MemoryError::new(500, "记忆库无法启用 WAL"));
    }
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
    for (name, ddl) in [
        (
            "embedding",
            "alter table memories add column embedding blob",
        ),
        (
            "embeddingModel",
            "alter table memories add column embeddingModel text",
        ),
    ] {
        if !existingColumns.iter().any(|column| column == name) {
            tx.execute_batch(ddl)?;
        }
    }
    if !hadIndex {
        tx.execute(
            "insert into memoriesFts(memoriesFts) values ('rebuild')",
            [],
        )?;
    }
    tx.commit()?;
    Ok((db, ScopedFiles::openUnleased(&root)?))
}

#[derive(Debug, Clone, Serialize)]
pub struct MemoryEntry {
    pub id: String,
    pub scope: String,
    pub content: String,
    pub pinned: bool,
    pub speaker: Option<String>,
    pub writer: String,
    pub source: Option<String>,
    pub createdAt: String,
    pub updatedAt: String,
}

pub(super) const columns: &str =
    "m.id, m.scope, m.content, m.pinned, m.speaker, m.writer, m.source, m.createdAt, m.updatedAt";

pub(super) fn entry(row: &Row<'_>) -> rusqlite::Result<MemoryEntry> {
    Ok(MemoryEntry {
        id: row.get(0)?,
        scope: row.get(1)?,
        content: row.get(2)?,
        pinned: row.get(3)?,
        speaker: row.get(4)?,
        writer: row.get(5)?,
        source: row.get(6)?,
        createdAt: row.get(7)?,
        updatedAt: row.get(8)?,
    })
}

pub struct MemoryWrite<'a> {
    pub writer: &'a str,
    pub speaker: Option<&'a str>,
    pub source: Option<&'a str>,
    pub content: &'a str,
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
    let mut stmt = db.prepare("select content from memories where scope = ? and pinned = 1 and invalidAt is null and id is not ?")?;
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

pub(super) fn add(
    db: &Connection,
    scope: &str,
    pinned: bool,
    write: MemoryWrite<'_>,
    except: Option<&str>,
) -> MemoryResult<MemoryEntry> {
    if jsTrim(write.content).is_empty() {
        return Err(MemoryError::new(400, "记忆内容不能为空"));
    }
    if jsLength(write.content) > 500 {
        return Err(MemoryError::new(
            413,
            "每条记忆最多 500 字，请拆成几条或写得更精炼",
        ));
    }
    if pinned {
        checkBudget(db, scope, write.content, except)?;
    }
    let id = Uuid::new_v4().to_string();
    db.execute("insert into memories (id, scope, content, terms, pinned, speaker, writer, source, createdAt, updatedAt) values (?, ?, ?, ?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%fZ','now'), strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
        params![id, scope, write.content, searchTerms(write.content).join(" "), pinned, write.speaker, write.writer, write.source])?;
    Ok(db.query_row(
        &format!("select {columns} from memories m where id = ?"),
        [id],
        entry,
    )?)
}

pub(super) fn update(
    db: &Connection,
    id: &str,
    scopes: &[String],
    write: MemoryWrite<'_>,
) -> MemoryResult<MemoryEntry> {
    let old = active(db, id, scopes)?;
    let new = add(db, &old.scope, old.pinned, write, Some(id))?;
    db.execute(
        "update memories set invalidAt = ?, invalidReason = '更新', supersededBy = ? where id = ?",
        params![new.createdAt, new.id, id],
    )?;
    Ok(new)
}

pub(super) fn invalidate(
    db: &Connection,
    id: &str,
    scopes: &[String],
    reason: &str,
) -> MemoryResult<()> {
    active(db, id, scopes)?;
    db.execute("update memories set invalidAt = strftime('%Y-%m-%dT%H:%M:%fZ','now'), invalidReason = ? where id = ?", params![reason, id])?;
    Ok(())
}

impl MemoryStore {
    pub fn pinnedMemories(&self, scope: &str) -> MemoryResult<Vec<String>> {
        let state = self.lock()?;
        state.settings.requireEnabled()?;
        let mut stmt = state.db()?.prepare("select content from memories where scope = ? and pinned = 1 and invalidAt is null order by createdAt")?;
        Ok(stmt
            .query_map([scope], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }
    pub fn countMemories(&self) -> MemoryResult<usize> {
        Ok(self
            .lock()?
            .db()?
            .query_row("select count(*) from memories", [], |r| r.get(0))?)
    }
    pub fn removeMemoryScopes(&self, scopes: &[String]) -> MemoryResult<usize> {
        self.delete(Some(scopes))
    }
    pub fn clearMemories(&self) -> MemoryResult<usize> {
        self.delete(None)
    }

    fn delete(&self, scopes: Option<&[String]>) -> MemoryResult<usize> {
        let mut state = self.lock()?;
        let tx = state
            .db
            .as_mut()
            .ok_or_else(closed)?
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed = match scopes {
            Some(scopes) => tx.execute(
                "delete from memories where scope in (select value from json_each(?))",
                [serde_json::json!(scopes).to_string()],
            )?,
            None => tx.execute("delete from memories", [])?,
        };
        tx.commit()?;
        state.settings.generation += 1;
        Ok(removed)
    }
}
