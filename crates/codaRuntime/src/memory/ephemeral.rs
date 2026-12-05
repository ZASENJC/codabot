use super::search::{rawTerms, searchTerms};
use super::store::rejectLink;
use super::{MemoryError, MemoryResult, MemoryWrite, jsLength, jsTrim};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};
use serde::Serialize;
use std::{collections::HashSet, path::Path, time::Duration};
use uuid::Uuid;

pub const expiryThreshold: f64 = 0.10;
pub const defaultInitialScore: f64 = 0.4;

const schema: &str = "
create table if not exists ephemeralMemories (
  seq integer primary key,
  id text not null unique,
  scope text not null,
  content text not null,
  terms text not null,
  kind text not null default 'episode',
  why text,
  speaker text,
  writer text not null,
  source text,
  initialScore real not null default 0.4,
  hitCount integer not null default 0,
  createdAt text not null,
  updatedAt text not null,
  lastHitAt text,
  embedding blob,
  embeddingModel text
);
create index if not exists ephemeralScope on ephemeralMemories (scope);
create virtual table if not exists ephemeralFts using fts5 (terms, content = 'ephemeralMemories', content_rowid = 'seq', tokenize = 'unicode61');
create trigger if not exists ephemeralInsert after insert on ephemeralMemories begin
  insert into ephemeralFts (rowid, terms) values (new.seq, new.terms);
end;
create trigger if not exists ephemeralDelete after delete on ephemeralMemories begin
  insert into ephemeralFts (ephemeralFts, rowid, terms) values ('delete', old.seq, old.terms);
end;
create trigger if not exists ephemeralUpdate after update of terms on ephemeralMemories begin
  insert into ephemeralFts (ephemeralFts, rowid, terms) values ('delete', old.seq, old.terms);
  insert into ephemeralFts (rowid, terms) values (new.seq, new.terms);
end;";

const columns: &str = "e.id, e.scope, e.content, e.kind, e.why, e.speaker, e.writer, e.source, e.initialScore, e.hitCount, e.createdAt, e.updatedAt, e.lastHitAt";

#[derive(Debug, Clone, Serialize)]
pub struct EphemeralEntry {
    pub id: String,
    pub scope: String,
    pub content: String,
    pub kind: String,
    pub why: Option<String>,
    pub speaker: Option<String>,
    pub writer: String,
    pub source: Option<String>,
    pub initialScore: f64,
    pub hitCount: i64,
    pub createdAt: String,
    pub updatedAt: String,
    pub lastHitAt: Option<String>,
    pub retention: f64,
}

pub fn retentionAt(
    initialScore: f64,
    hitCount: i64,
    createdAt: &str,
    lastHitAt: Option<&str>,
    retentionDays: u32,
    now: DateTime<Utc>,
) -> f64 {
    let days = f64::from(retentionDays.max(1));
    let tau = days / 4.0_f64.ln();
    let anchor = lastHitAt.unwrap_or(createdAt);
    let elapsedDays = DateTime::parse_from_rfc3339(anchor)
        .map(|dt| ((now - dt.with_timezone(&Utc)).num_seconds().max(0) as f64) / 86_400.0)
        .unwrap_or(0.0);
    let boost = 1.0 + 0.5 * (1.0 + (hitCount.max(0) as f64)).ln();
    initialScore * (-elapsedDays / (tau * boost)).exp()
}

fn mapRow(row: &Row<'_>, retentionDays: u32, now: DateTime<Utc>) -> rusqlite::Result<EphemeralEntry> {
    let initialScore: f64 = row.get(8)?;
    let hitCount: i64 = row.get(9)?;
    let createdAt: String = row.get(10)?;
    let lastHitAt: Option<String> = row.get(12)?;
    let retention = retentionAt(
        initialScore,
        hitCount,
        &createdAt,
        lastHitAt.as_deref(),
        retentionDays,
        now,
    );
    Ok(EphemeralEntry {
        id: row.get(0)?,
        scope: row.get(1)?,
        content: row.get(2)?,
        kind: row.get(3)?,
        why: row.get(4)?,
        speaker: row.get(5)?,
        writer: row.get(6)?,
        source: row.get(7)?,
        initialScore,
        hitCount,
        createdAt,
        updatedAt: row.get(11)?,
        lastHitAt,
        retention,
    })
}

pub(super) fn open(directory: &Path) -> MemoryResult<Connection> {
    for file in [
        "ephemeral.db",
        "ephemeral.db-wal",
        "ephemeral.db-shm",
        "ephemeral.db-journal",
    ] {
        rejectLink(&directory.join(file))?;
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let db = Connection::open_with_flags(directory.join("ephemeral.db"), flags)?;
    db.busy_timeout(Duration::from_secs(5))?;
    let pages: i64 = db.query_row("pragma page_count", [], |r| r.get(0)).unwrap_or(1);
    if pages == 0 {
        let _ = db.execute_batch("pragma auto_vacuum = incremental;");
    }
    let mode: String = db.query_row("pragma journal_mode = wal", [], |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(MemoryError::new(500, "临时记忆库无法启用 WAL"));
    }
    db.execute_batch(schema)?;
    Ok(db)
}

pub(super) fn add(
    db: &Connection,
    scope: &str,
    kind: &str,
    why: Option<&str>,
    write: MemoryWrite<'_>,
    retentionDays: u32,
) -> MemoryResult<EphemeralEntry> {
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
    let now = Utc::now();
    // 同作用域完全相同的短期记忆不重复插入，直接强化命中与刷新时间。
    if let Some(existingId) = db
        .query_row(
            "select id from ephemeralMemories where scope = ? and content = ? limit 1",
            params![scope, trimmed],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        db.execute(
            "update ephemeralMemories set hitCount = hitCount + 1, updatedAt = strftime('%Y-%m-%dT%H:%M:%fZ','now'), lastHitAt = strftime('%Y-%m-%dT%H:%M:%fZ','now'), why = coalesce(?, why) where id = ?",
            params![why, existingId],
        )?;
        return db
            .query_row(
                &format!("select {columns} from ephemeralMemories e where id = ?"),
                [existingId],
                |r| mapRow(r, retentionDays, now),
            )
            .map_err(Into::into);
    }
    let id = Uuid::new_v4().to_string();
    let terms = searchTerms(trimmed).join(" ");
    db.execute(
        "insert into ephemeralMemories (id, scope, content, terms, kind, why, speaker, writer, source, initialScore, hitCount, createdAt, updatedAt) values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, strftime('%Y-%m-%dT%H:%M:%fZ','now'), strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
        params![
            id,
            scope,
            trimmed,
            terms,
            kind,
            why,
            write.speaker,
            write.writer,
            write.source,
            defaultInitialScore,
        ],
    )?;
    Ok(db.query_row(
        &format!("select {columns} from ephemeralMemories e where id = ?"),
        [id],
        |r| mapRow(r, retentionDays, now),
    )?)
}

pub(super) fn keywordCandidates(
    db: &Connection,
    scopes: &[String],
    query: &str,
    retentionDays: u32,
    limit: usize,
) -> MemoryResult<Vec<EphemeralEntry>> {
    if scopes.is_empty() {
        return Ok(Vec::new());
    }
    let now = Utc::now();
    let scopesJson = serde_json::json!(scopes).to_string();
    let mut seen = HashSet::new();
    let terms: Vec<_> = rawTerms(query)
        .into_iter()
        .filter(|w| seen.insert(w.clone()))
        .take(32)
        .map(|w| format!("\"{}\"", String::from_utf16_lossy(&w).replace('"', "\"\"")))
        .collect();
    let rows: Vec<EphemeralEntry> = if terms.is_empty() {
        let sql = format!(
            "select {columns} from ephemeralMemories e where scope in (select value from json_each(?)) order by updatedAt desc limit ?"
        );
        db.prepare(&sql)?
            .query_map(params![scopesJson, (limit * 2) as i64], |r| {
                mapRow(r, retentionDays, now)
            })?
            .collect::<Result<_, _>>()?
    } else {
        let sql = format!(
            "select {columns} from ephemeralFts f join ephemeralMemories e on e.seq = f.rowid where ephemeralFts match ? and e.scope in (select value from json_each(?)) order by bm25(ephemeralFts) limit ?"
        );
        db.prepare(&sql)?
            .query_map(
                params![terms.join(" OR "), scopesJson, (limit * 2) as i64],
                |r| mapRow(r, retentionDays, now),
            )?
            .collect::<Result<_, _>>()?
    };
    Ok(rows
        .into_iter()
        .filter(|r| r.retention >= expiryThreshold)
        .take(limit)
        .collect())
}

pub(super) fn vectorCandidates(
    db: &Connection,
    scopes: &[String],
    model: &str,
    vector: &[f32],
    retentionDays: u32,
) -> MemoryResult<Vec<(EphemeralEntry, f64)>> {
    if scopes.is_empty() {
        return Ok(Vec::new());
    }
    let now = Utc::now();
    let sql = format!(
        "select {columns}, e.embedding from ephemeralMemories e where e.embeddingModel = ? and e.embedding is not null and e.scope in (select value from json_each(?)) limit 10000"
    );
    let mut stmt = db.prepare(&sql)?;
    let mut rows = stmt.query(params![model, serde_json::json!(scopes).to_string()])?;
    let mut similar = Vec::new();
    while let Some(row) = rows.next()? {
        let entry = mapRow(row, retentionDays, now)?;
        if entry.retention < expiryThreshold {
            continue;
        }
        let blob = row
            .get_ref(13)?
            .as_blob()
            .map_err(|_| MemoryError::new(500, "临时记忆向量格式无效"))?;
        let (values, remainder) = blob.as_chunks::<4>();
        if !remainder.is_empty() || values.len() != vector.len() {
            continue;
        }
        let score: f64 = values
            .iter()
            .zip(vector)
            .map(|(bytes, q)| f64::from(f32::from_ne_bytes(*bytes)) * f64::from(*q))
            .sum();
        if score >= 0.2 {
            similar.push((entry, score));
        }
    }
    similar.sort_by(|a, b| b.1.total_cmp(&a.1));
    similar.truncate(20);
    Ok(similar)
}

pub(super) fn recordHits(db: &Connection, ids: &[String]) -> MemoryResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    db.execute(
        "update ephemeralMemories set hitCount = hitCount + 1, lastHitAt = strftime('%Y-%m-%dT%H:%M:%fZ','now') where id in (select value from json_each(?))",
        [serde_json::json!(ids).to_string()],
    )?;
    Ok(())
}

pub(super) fn pendingEmbeddings(
    db: &Connection,
    model: &str,
    retentionDays: u32,
    limit: usize,
) -> MemoryResult<Vec<(String, String)>> {
    let now = Utc::now();
    let mut stmt = db.prepare(
        "select id, content, initialScore, hitCount, createdAt, lastHitAt from ephemeralMemories where embeddingModel is null or embeddingModel != ? order by seq limit ?",
    )?;
    let rows = stmt.query_map(params![model, (limit * 2) as i64], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, f64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, content, score, hits, created, lastHit) = row?;
        if retentionAt(score, hits, &created, lastHit.as_deref(), retentionDays, now)
            >= expiryThreshold
        {
            out.push((id, content));
            if out.len() >= limit {
                break;
            }
        }
    }
    Ok(out)
}

pub(super) fn embeddingStats(
    db: &Connection,
    model: &str,
    retentionDays: u32,
) -> MemoryResult<(usize, usize)> {
    let now = Utc::now();
    let mut stmt = db.prepare(
        "select initialScore, hitCount, createdAt, lastHitAt, embeddingModel from ephemeralMemories",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, f64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
        ))
    })?;
    let mut total = 0usize;
    let mut indexed = 0usize;
    for row in rows {
        let (score, hits, created, lastHit, embModel) = row?;
        if retentionAt(score, hits, &created, lastHit.as_deref(), retentionDays, now)
            >= expiryThreshold
        {
            total += 1;
            if embModel.as_deref() == Some(model) {
                indexed += 1;
            }
        }
    }
    Ok((total, indexed))
}

pub(super) fn pruneExpired(db: &Connection, retentionDays: u32) -> MemoryResult<usize> {
    let now = Utc::now();
    let expired: Vec<String> = {
        let mut stmt = db.prepare(
            "select id, initialScore, hitCount, createdAt, lastHitAt from ephemeralMemories",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, f64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut ids = Vec::new();
        for row in rows {
            let (id, score, hits, created, lastHit) = row?;
            if retentionAt(score, hits, &created, lastHit.as_deref(), retentionDays, now)
                < expiryThreshold
            {
                ids.push(id);
            }
        }
        ids
    };
    if expired.is_empty() {
        return Ok(0);
    }
    let removed = db.execute(
        "delete from ephemeralMemories where id in (select value from json_each(?))",
        [serde_json::json!(expired).to_string()],
    )?;
    if removed > 0 {
        let _ = db.execute_batch("pragma incremental_vacuum(256);");
    }
    Ok(removed)
}

pub(super) fn promotable(
    db: &Connection,
    scopeFilter: Option<&str>,
    retentionDays: u32,
    minHits: i64,
) -> MemoryResult<Vec<EphemeralEntry>> {
    let now = Utc::now();
    let rows: Vec<EphemeralEntry> = if let Some(scope) = scopeFilter {
        let sql = format!(
            "select {columns} from ephemeralMemories e where scope = ? and hitCount >= ? order by hitCount desc, updatedAt desc limit 50"
        );
        db.prepare(&sql)?
            .query_map(params![scope, minHits], |r| mapRow(r, retentionDays, now))?
            .collect::<Result<_, _>>()?
    } else {
        let sql = format!(
            "select {columns} from ephemeralMemories e where hitCount >= ? order by hitCount desc, updatedAt desc limit 100"
        );
        db.prepare(&sql)?
            .query_map(params![minHits], |r| mapRow(r, retentionDays, now))?
            .collect::<Result<_, _>>()?
    };
    Ok(rows
        .into_iter()
        .filter(|r| r.retention >= expiryThreshold)
        .collect())
}

pub(super) fn getById(
    db: &Connection,
    id: &str,
    retentionDays: u32,
) -> MemoryResult<Option<EphemeralEntry>> {
    let now = Utc::now();
    let sql = format!("select {columns} from ephemeralMemories e where id = ?");
    db.query_row(&sql, [id], |r| mapRow(r, retentionDays, now))
        .optional()
        .map_err(Into::into)
}

pub(super) fn updateContent(db: &Connection, id: &str, content: &str) -> MemoryResult<bool> {
    let trimmed = jsTrim(content);
    if trimmed.is_empty() || jsLength(trimmed) > 500 {
        return Err(MemoryError::new(400, "记忆内容长度需在 1 到 500 字之间"));
    }
    let terms = searchTerms(trimmed).join(" ");
    let changed = db.execute(
        "update ephemeralMemories set content = ?, terms = ?, embedding = null, embeddingModel = null, updatedAt = strftime('%Y-%m-%dT%H:%M:%fZ','now') where id = ?",
        params![trimmed, terms, id],
    )?;
    Ok(changed > 0)
}

pub(super) fn deleteByIds(db: &Connection, ids: &[String]) -> MemoryResult<usize> {
    if ids.is_empty() {
        return Ok(0);
    }
    Ok(db.execute(
        "delete from ephemeralMemories where id in (select value from json_each(?))",
        [serde_json::json!(ids).to_string()],
    )?)
}

pub(super) fn listEntries(
    db: &Connection,
    scopeFilter: Option<&str>,
    query: Option<&str>,
    retentionDays: u32,
    limit: usize,
) -> MemoryResult<Vec<EphemeralEntry>> {
    let now = Utc::now();
    let q = query.map(jsTrim).filter(|s| !s.is_empty());
    if let Some(q) = q {
        let scopes: Vec<String> = if let Some(s) = scopeFilter {
            vec![s.to_owned()]
        } else {
            db.prepare("select distinct scope from ephemeralMemories")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        return keywordCandidates(db, &scopes, q, retentionDays, limit);
    }
    let rows: Vec<EphemeralEntry> = if let Some(scope) = scopeFilter {
        let sql = format!(
            "select {columns} from ephemeralMemories e where scope = ? order by updatedAt desc limit ?"
        );
        db.prepare(&sql)?
            .query_map(params![scope, limit as i64], |r| {
                mapRow(r, retentionDays, now)
            })?
            .collect::<Result<_, _>>()?
    } else {
        let sql = format!(
            "select {columns} from ephemeralMemories e order by updatedAt desc limit ?"
        );
        db.prepare(&sql)?
            .query_map(params![limit as i64], |r| mapRow(r, retentionDays, now))?
            .collect::<Result<_, _>>()?
    };
    Ok(rows
        .into_iter()
        .filter(|r| r.retention >= expiryThreshold)
        .collect())
}

pub(super) fn countActive(db: &Connection, retentionDays: u32) -> MemoryResult<usize> {
    let (total, _) = embeddingStats(db, "", retentionDays)?;
    Ok(total)
}

pub(super) fn removeScopes(db: &Connection, scopes: &[String]) -> MemoryResult<usize> {
    if scopes.is_empty() {
        return Ok(0);
    }
    Ok(db.execute(
        "delete from ephemeralMemories where scope in (select value from json_each(?))",
        [serde_json::json!(scopes).to_string()],
    )?)
}

pub(super) fn clear(db: &Connection) -> MemoryResult<usize> {
    let removed = db.execute("delete from ephemeralMemories", [])?;
    let _ = db.execute_batch("pragma incremental_vacuum;");
    Ok(removed)
}
