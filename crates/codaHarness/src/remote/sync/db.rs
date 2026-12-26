//! 绑定状态库 `syncBindings/<bindingId>/state.db`（设计 §3.1）：三方基准索引与只有本机改过、待审、冲突标记。

use super::super::RemoteError;
use parking_lot::Mutex;
#[cfg(target_os = "linux")]
use rusqlite::OpenFlags;
use rusqlite::{Connection, OptionalExtension, Row, params};
use std::collections::HashMap;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::time::Duration;

/// 一条已知路径的记录：上次两端一致时的基准与各端看到的状态。
#[derive(Clone, Debug, Default)]
pub(crate) struct FileRow {
    pub relPath: String,
    /// `file` 或 `link`。
    pub kind: String,
    /// 上次一致时的内容摘要；本机新增、尚无基准时为空。
    pub baseSha: Option<String>,
    pub size: i64,
    pub mode: i64,
    pub linkTarget: Option<String>,
    pub localMtime: Option<i64>,
    pub localSize: Option<i64>,
    pub remoteMtime: Option<i64>,
    pub remoteSize: Option<i64>,
    /// `remote` / `local` / `both`。
    pub origin: String,
    pub reviewState: String,
    pub reviewCategory: Option<String>,
    pub reviewKind: Option<String>,
    pub reviewAt: Option<i64>,
    /// `none` 或冲突原因（`bothModified` 等）。
    pub conflictState: String,
    pub conflictAt: Option<i64>,
    pub conflictLocalSize: Option<i64>,
    pub conflictRemoteSize: Option<i64>,
    /// `none` / `added` / `modified` / `deleted`。
    pub pushState: String,
    pub pushAt: Option<i64>,
    /// 主人拒绝了远端的这个版本（撤销本批）：远端再次变化前不再拉取。
    pub hold: bool,
}

impl FileRow {
    pub(crate) fn new(relPath: &str, kind: &str) -> Self {
        Self { relPath: relPath.to_owned(), kind: kind.to_owned(), origin: "remote".to_owned(), reviewState: "none".to_owned(), conflictState: "none".to_owned(), pushState: "none".to_owned(), mode: 0o644, ..Self::default() }
    }

    pub(crate) fn hasConflict(&self) -> bool {
        self.conflictState != "none"
    }

}

const columns: &str = "relPath,kind,baseSha,size,mode,linkTarget,localMtime,localSize,remoteMtime,remoteSize,origin,reviewState,reviewCategory,reviewKind,reviewAt,conflictState,conflictAt,conflictLocalSize,conflictRemoteSize,pushState,pushAt,hold";

fn fromRow(row: &Row<'_>) -> rusqlite::Result<FileRow> {
    Ok(FileRow {
        relPath: row.get(0)?,
        kind: row.get(1)?,
        baseSha: row.get(2)?,
        size: row.get(3)?,
        mode: row.get(4)?,
        linkTarget: row.get(5)?,
        localMtime: row.get(6)?,
        localSize: row.get(7)?,
        remoteMtime: row.get(8)?,
        remoteSize: row.get(9)?,
        origin: row.get(10)?,
        reviewState: row.get(11)?,
        reviewCategory: row.get(12)?,
        reviewKind: row.get(13)?,
        reviewAt: row.get(14)?,
        conflictState: row.get(15)?,
        conflictAt: row.get(16)?,
        conflictLocalSize: row.get(17)?,
        conflictRemoteSize: row.get(18)?,
        pushState: row.get(19)?,
        pushAt: row.get(20)?,
        hold: row.get::<_, i64>(21)? != 0,
    })
}

fn dbError(_: rusqlite::Error) -> RemoteError {
    RemoteError::new(500, None, "同步状态库读写失败")
}

pub(crate) struct Db {
    conn: Mutex<Connection>,
}

impl Db {
    pub(crate) fn open(path: &Path) -> Result<Self, RemoteError> {
        #[cfg(target_os = "linux")]
        {
            let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW;
            let conn = Connection::open_with_flags(path, flags).map_err(dbError)?;
            conn.busy_timeout(Duration::from_secs(5)).map_err(dbError)?;
            let journal = if coda_core::linuxEnv::isNetworkOrFuseFs(path) { "DELETE" } else { "WAL" };
            conn.execute_batch(&format!(
                "PRAGMA journal_mode={journal}; PRAGMA synchronous=NORMAL;
                 CREATE TABLE IF NOT EXISTS files(
                   relPath TEXT PRIMARY KEY, kind TEXT NOT NULL, baseSha TEXT, size INTEGER NOT NULL DEFAULT 0, mode INTEGER NOT NULL DEFAULT 420,
                   linkTarget TEXT, localMtime INTEGER, localSize INTEGER, remoteMtime INTEGER, remoteSize INTEGER,
                   origin TEXT NOT NULL DEFAULT 'remote', reviewState TEXT NOT NULL DEFAULT 'none', reviewCategory TEXT, reviewKind TEXT, reviewAt INTEGER,
                   conflictState TEXT NOT NULL DEFAULT 'none', conflictAt INTEGER, conflictLocalSize INTEGER, conflictRemoteSize INTEGER,
                   pushState TEXT NOT NULL DEFAULT 'none', pushAt INTEGER, hold INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);"
            ))
            .map_err(dbError)?;
            Ok(Self { conn: Mutex::new(conn) })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let conn = Connection::open(path).map_err(dbError)?;
            conn.execute_batch(
                "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
                 CREATE TABLE IF NOT EXISTS files(
                   relPath TEXT PRIMARY KEY, kind TEXT NOT NULL, baseSha TEXT, size INTEGER NOT NULL DEFAULT 0, mode INTEGER NOT NULL DEFAULT 420,
                   linkTarget TEXT, localMtime INTEGER, localSize INTEGER, remoteMtime INTEGER, remoteSize INTEGER,
                   origin TEXT NOT NULL DEFAULT 'remote', reviewState TEXT NOT NULL DEFAULT 'none', reviewCategory TEXT, reviewKind TEXT, reviewAt INTEGER,
                   conflictState TEXT NOT NULL DEFAULT 'none', conflictAt INTEGER, conflictLocalSize INTEGER, conflictRemoteSize INTEGER,
                   pushState TEXT NOT NULL DEFAULT 'none', pushAt INTEGER, hold INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);",
            )
            .map_err(dbError)?;
            Ok(Self { conn: Mutex::new(conn) })
        }
    }

    pub(crate) fn get(&self, rel: &str) -> Result<Option<FileRow>, RemoteError> {
        let conn = self.conn.lock();
        conn.query_row(&format!("SELECT {columns} FROM files WHERE relPath=?1"), params![rel], fromRow).optional().map_err(dbError)
    }

    pub(crate) fn all(&self) -> Result<HashMap<String, FileRow>, RemoteError> {
        self.query("", &[])
    }

    pub(crate) fn reviews(&self) -> Result<Vec<FileRow>, RemoteError> {
        Ok(self.query("WHERE reviewState='pending' ORDER BY reviewAt", &[])?.into_values().collect())
    }

    pub(crate) fn conflicts(&self) -> Result<Vec<FileRow>, RemoteError> {
        Ok(self.query("WHERE conflictState<>'none' ORDER BY relPath", &[])?.into_values().collect())
    }

    fn query(&self, clause: &str, args: &[&dyn rusqlite::ToSql]) -> Result<HashMap<String, FileRow>, RemoteError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&format!("SELECT {columns} FROM files {clause}")).map_err(dbError)?;
        let rows = stmt.query_map(args, fromRow).map_err(dbError)?;
        let mut out = HashMap::new();
        for row in rows {
            let row = row.map_err(dbError)?;
            out.insert(row.relPath.clone(), row);
        }
        Ok(out)
    }

    pub(crate) fn put(&self, row: &FileRow) -> Result<(), RemoteError> {
        self.putMany(std::slice::from_ref(row))
    }

    pub(crate) fn putMany(&self, rows: &[FileRow]) -> Result<(), RemoteError> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction().map_err(dbError)?;
        {
            let mut stmt = tx
                .prepare(&format!("INSERT OR REPLACE INTO files({columns}) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22)"))
                .map_err(dbError)?;
            for r in rows {
                stmt.execute(params![
                    r.relPath, r.kind, r.baseSha, r.size, r.mode, r.linkTarget, r.localMtime, r.localSize, r.remoteMtime, r.remoteSize, r.origin, r.reviewState, r.reviewCategory,
                    r.reviewKind, r.reviewAt, r.conflictState, r.conflictAt, r.conflictLocalSize, r.conflictRemoteSize, r.pushState, r.pushAt, r.hold as i64
                ])
                .map_err(dbError)?;
            }
        }
        tx.commit().map_err(dbError)
    }

    pub(crate) fn removeMany(&self, rels: &[String]) -> Result<(), RemoteError> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction().map_err(dbError)?;
        {
            let mut stmt = tx.prepare("DELETE FROM files WHERE relPath=?1").map_err(dbError)?;
            for rel in rels {
                stmt.execute(params![rel]).map_err(dbError)?;
            }
        }
        tx.commit().map_err(dbError)
    }

    /// 仍被记录引用的基准内容摘要（基准库清理用）。
    pub(crate) fn baseShas(&self) -> std::collections::HashSet<String> {
        let conn = self.conn.lock();
        let Ok(mut stmt) = conn.prepare("SELECT DISTINCT baseSha FROM files WHERE baseSha IS NOT NULL") else { return Default::default() };
        stmt.query_map([], |r| r.get::<_, String>(0)).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    pub(crate) fn count(&self, clause: &str) -> u32 {
        let conn = self.conn.lock();
        conn.query_row(&format!("SELECT COUNT(*) FROM files {clause}"), [], |r| r.get::<_, i64>(0)).unwrap_or(0) as u32
    }

    pub(crate) fn metaGet(&self, key: &str) -> Option<String> {
        let conn = self.conn.lock();
        conn.query_row("SELECT value FROM meta WHERE key=?1", params![key], |r| r.get(0)).optional().ok().flatten()
    }

    pub(crate) fn metaSet(&self, key: &str, value: &str) {
        let conn = self.conn.lock();
        let _ = conn.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", params![key, value]);
    }

    pub(crate) fn metaRemove(&self, key: &str) {
        let conn = self.conn.lock();
        let _ = conn.execute("DELETE FROM meta WHERE key=?1", params![key]);
    }
}
