use crate::{
    error::{ScienceError, ScienceResult},
    workspace::{
        maxWorkspaceReadBytes, nowIsoUtc, readWorkspaceText, rejectLink, resolveExistingDirectory,
        sha256Hex, splitFrontmatter, validateRelativeSegments, validateSlug,
    },
};
use async_trait::async_trait;
use coda_core::storage::UncSqliteGuard;
use icu_normalizer::ComposingNormalizer;
use regex::Regex;
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    sync::LazyLock,
    time::Duration,
};
use uuid::Uuid;

const indexSchemaVersion: &str = "1";
const maxChunkChars: usize = 1800;
const embedBatchSize: usize = 32;

const cjkPattern: &str = r"[\p{sc=Han}\p{sc=Hiragana}\p{sc=Katakana}\p{sc=Hangul}]";
static cjkRegex: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(cjkPattern).expect("static CJK regex"));
static wordRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"{cjkPattern}+|[\p{{L}}\p{{N}}_]+")).expect("static word regex")
});
static pageMarkerRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*<!--\s*page:\s*(\d+)\s*-->\s*$").expect("static page marker regex")
});

#[async_trait]
pub trait ScienceEmbedder: Send + Sync {
    async fn embed(&self, model: &str, texts: &[String]) -> ScienceResult<Vec<Vec<f32>>>;
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum IndexSourceKind {
    Literature,
    Knowledge,
    Manuscript,
}

impl IndexSourceKind {
    pub fn asStr(&self) -> &'static str {
        match self {
            Self::Literature => "literature",
            Self::Knowledge => "knowledge",
            Self::Manuscript => "manuscript",
        }
    }

    pub fn fromStr(raw: &str) -> Option<Self> {
        match raw {
            "literature" => Some(Self::Literature),
            "knowledge" => Some(Self::Knowledge),
            "manuscript" => Some(Self::Manuscript),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct IndexSearchFilter {
    pub sourceKinds: Vec<IndexSourceKind>,
    pub paperSlugs: Option<Vec<String>>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedChunkHit {
    pub chunkId: String,
    pub sourceKind: String,
    pub paperSlug: Option<String>,
    pub relPath: String,
    pub page: Option<u32>,
    pub startLine: u32,
    pub endLine: u32,
    pub title: String,
    pub content: String,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexSearchResponse {
    pub mode: String,
    pub warning: Option<String>,
    pub indexedFiles: usize,
    pub totalChunks: usize,
    pub hits: Vec<IndexedChunkHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexSyncStats {
    pub scannedFiles: usize,
    pub updatedFiles: usize,
    pub removedFiles: usize,
    pub totalChunks: usize,
    pub rebuilt: bool,
}

#[derive(Debug, Clone)]
struct ParsedChunk {
    id: String,
    sourceKind: &'static str,
    paperSlug: Option<String>,
    relPath: String,
    page: Option<u32>,
    startLine: u32,
    endLine: u32,
    title: String,
    content: String,
    terms: String,
}

fn rawTerms(text: &str) -> Vec<Vec<u16>> {
    let normalized = ComposingNormalizer::new_nfkc()
        .normalize(text)
        .to_lowercase();
    let mut terms = Vec::new();
    for word in wordRegex.find_iter(&normalized) {
        let units: Vec<u16> = word.as_str().encode_utf16().collect();
        if units.len() == 1 || !cjkRegex.is_match(word.as_str()) {
            terms.push(units);
        } else {
            terms.extend(units.windows(2).map(<[u16]>::to_vec));
        }
    }
    terms
}

pub fn searchTerms(text: &str) -> Vec<String> {
    rawTerms(text)
        .into_iter()
        .map(|u| String::from_utf16_lossy(&u))
        .collect()
}

fn buildSchemaSql() -> &'static str {
    "
    create table if not exists meta (
        key text primary key,
        value text not null
    );
    create table if not exists indexedFiles (
        relPath text primary key,
        sourceKind text not null,
        paperSlug text,
        fileSha256 text not null,
        updatedAt text not null
    );
    create table if not exists chunks (
        seq integer primary key,
        id text not null unique,
        sourceKind text not null,
        paperSlug text,
        relPath text not null,
        page integer,
        startLine integer not null,
        endLine integer not null,
        title text not null,
        content text not null,
        terms text not null,
        fileSha256 text not null,
        embedding blob,
        embeddingModel text
    );
    create index if not exists chunksRelPathIdx on chunks (relPath);
    create index if not exists chunksFilterIdx on chunks (sourceKind, paperSlug);
    create virtual table if not exists chunksFts using fts5 (
        terms,
        content = 'chunks',
        content_rowid = 'seq',
        tokenize = 'unicode61'
    );
    create trigger if not exists chunksInsert after insert on chunks begin
        insert into chunksFts (rowid, terms) values (new.seq, new.terms);
    end;
    create trigger if not exists chunksDelete after delete on chunks begin
        insert into chunksFts (chunksFts, rowid, terms) values ('delete', old.seq, old.terms);
    end;
    create trigger if not exists chunksUpdate after update of terms on chunks begin
        insert into chunksFts (chunksFts, rowid, terms) values ('delete', old.seq, old.terms);
        insert into chunksFts (rowid, terms) values (new.seq, new.terms);
    end;
    "
}

struct IndexDbConn {
    conn: Connection,
    _guard: Option<UncSqliteGuard>,
}

impl std::ops::Deref for IndexDbConn {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        &self.conn
    }
}

impl std::ops::DerefMut for IndexDbConn {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.conn
    }
}

fn openIndexDb(workspace: &Path) -> ScienceResult<(IndexDbConn, bool)> {
    let root = resolveExistingDirectory(workspace)?;
    let codaDir = root.join(".coda");
    let scienceDir = codaDir.join("science");
    rejectLink(&codaDir)?;
    fs::create_dir_all(&codaDir)?;
    rejectLink(&codaDir)?;
    rejectLink(&scienceDir)?;
    fs::create_dir_all(&scienceDir)?;
    rejectLink(&scienceDir)?;
    for name in [
        "index.db",
        "index.db-wal",
        "index.db-shm",
        "index.db-journal",
    ] {
        rejectLink(&scienceDir.join(name))?;
    }

    let dbPath = scienceDir.join("index.db");
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    #[cfg(windows)]
    let (mut db, guard) = if coda_core::path::isUncPath(&root) {
        let (vfs, guard) = coda_core::storage::acquireUncSqliteLock(&dbPath)?;
        let db = Connection::open_with_flags_and_vfs(&dbPath, flags, vfs)?;
        db.busy_timeout(Duration::from_secs(5))?;
        let mode: String = db.query_row("pragma journal_mode = delete", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("delete") && !mode.eq_ignore_ascii_case("wal") {
            return Err(ScienceError::internal("科研索引库无法设置日志模式"));
        }
        (db, Some(guard))
    } else {
        let db = Connection::open_with_flags(&dbPath, flags)?;
        db.busy_timeout(Duration::from_secs(5))?;
        let mode: String = db.query_row("pragma journal_mode = wal", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(ScienceError::internal("科研索引库无法启用 WAL 模式"));
        }
        (db, None)
    };
    #[cfg(target_os = "linux")]
    let (mut db, guard) = {
        let db = Connection::open_with_flags(&dbPath, flags)?;
        db.busy_timeout(Duration::from_secs(5))?;
        if coda_core::linuxEnv::isNetworkOrFuseFs(&dbPath) {
            let mode: String = db.query_row("pragma journal_mode = delete", [], |r| r.get(0))?;
            if !mode.eq_ignore_ascii_case("delete") && !mode.eq_ignore_ascii_case("wal") {
                return Err(ScienceError::internal("科研索引库无法设置日志模式"));
            }
        } else {
            let mode: String = db.query_row("pragma journal_mode = wal", [], |r| r.get(0))?;
            if !mode.eq_ignore_ascii_case("wal") {
                return Err(ScienceError::internal("科研索引库无法启用 WAL 模式"));
            }
        }
        (db, None)
    };
    #[cfg(not(any(windows, target_os = "linux")))]
    let (mut db, guard) = {
        let db = Connection::open_with_flags(&dbPath, flags)?;
        db.busy_timeout(Duration::from_secs(5))?;
        let mode: String = db.query_row("pragma journal_mode = wal", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(ScienceError::internal("科研索引库无法启用 WAL 模式"));
        }
        (db, None)
    };

    let mut rebuilt = false;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let existingVersion: Option<String> = tx
        .query_row(
            "select value from meta where key = 'schemaVersion'",
            [],
            |r| r.get(0),
        )
        .ok();
    let hasFts: bool = tx
        .query_row(
            "select exists(select 1 from sqlite_master where name = 'chunksFts')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);

    if existingVersion.as_deref() != Some(indexSchemaVersion) || !hasFts {
        tx.execute_batch(
            "
            drop trigger if exists chunksInsert;
            drop trigger if exists chunksDelete;
            drop trigger if exists chunksUpdate;
            drop table if exists chunksFts;
            drop table if exists chunks;
            drop table if exists indexedFiles;
            drop table if exists meta;
            ",
        )?;
        tx.execute_batch(buildSchemaSql())?;
        tx.execute(
            "insert or replace into meta (key, value) values ('schemaVersion', ?)",
            [indexSchemaVersion],
        )?;
        rebuilt = true;
    } else {
        tx.execute_batch(buildSchemaSql())?;
    }
    tx.commit()?;
    Ok((IndexDbConn { conn: db, _guard: guard }, rebuilt))
}

struct WorkspaceSourceFile {
    relPath: String,
    sourceKind: &'static str,
    paperSlug: Option<String>,
    content: String,
    fileSha256: String,
}

fn collectSourceFiles(workspace: &Path) -> ScienceResult<Vec<WorkspaceSourceFile>> {
    let root = resolveExistingDirectory(workspace)?;
    let mut files = Vec::new();

    // 1. literature/*/fulltext.md
    let litDir = root.join("literature");
    if litDir.exists() {
        rejectLink(&litDir)?;
        let mut slugs = Vec::new();
        for entry in fs::read_dir(&litDir)? {
            let entry = entry?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_dir()
                && let Some(name) = entry.file_name().to_str()
                && validateSlug(name, "paperSlug").is_ok()
            {
                slugs.push(name.to_owned());
            }
        }
        slugs.sort();
        for slug in slugs {
            let relPath = format!("literature/{slug}/fulltext.md");
            let fullPath = litDir.join(&slug).join("fulltext.md");
            if fullPath.exists() {
                rejectLink(&fullPath)?;
                let text = readWorkspaceText(&root, &relPath, maxWorkspaceReadBytes)?;
                let hash = sha256Hex(text.as_bytes());
                files.push(WorkspaceSourceFile {
                    relPath,
                    sourceKind: "literature",
                    paperSlug: Some(slug),
                    content: text,
                    fileSha256: hash,
                });
            }
        }
    }

    // 2. knowledge/*.md and manuscript/*.md
    for (folder, kind) in [("knowledge", "knowledge"), ("manuscript", "manuscript")] {
        let dir = root.join(folder);
        if !dir.exists() {
            continue;
        }
        rejectLink(&dir)?;
        let mut names = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_file()
                && let Some(name) = entry.file_name().to_str()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| {
                        if folder == "manuscript" {
                            crate::workspace::isDirectlyEditableManuscriptExtension(e)
                        } else {
                            e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown")
                        }
                    })
            {
                names.push(name.to_owned());
            }
        }
        names.sort();
        for name in names {
            let relPath = format!("{folder}/{name}");
            let ext = Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("");
            let text = if folder == "knowledge"
                || crate::workspace::isDirectTextManuscriptExtension(ext)
            {
                readWorkspaceText(&root, &relPath, maxWorkspaceReadBytes)?
            } else {
                let Ok(rawBytes) =
                    crate::workspace::readWorkspaceBytes(&root, &relPath, 8 * 1024 * 1024)
                else {
                    continue;
                };
                match crate::manuscriptFormat::extractNativeEditableBytesToMarkdown(&rawBytes, ext) {
                    Ok(Some(parsed)) => parsed,
                    Ok(None) => match crate::manuscriptFormat::extractOle2DocFallback(&rawBytes) {
                        Ok(parsed) => parsed,
                        Err(_) => continue,
                    },
                    Err(_) => continue,
                }
            };
            let hash = sha256Hex(text.as_bytes());
            files.push(WorkspaceSourceFile {
                relPath,
                sourceKind: kind,
                paperSlug: None,
                content: text,
                fileSha256: hash,
            });
        }
    }

    Ok(files)
}

fn pushChunkSplit(
    out: &mut Vec<ParsedChunk>,
    sourceKind: &'static str,
    paperSlug: Option<&str>,
    relPath: &str,
    page: Option<u32>,
    title: &str,
    lines: &[(u32, &str)],
) {
    if lines.is_empty() {
        return;
    }
    let mut bucket: Vec<(u32, &str)> = Vec::new();
    let mut charCount = 0usize;

    let flush = |out: &mut Vec<ParsedChunk>, bucket: &mut Vec<(u32, &str)>| {
        if bucket.is_empty() {
            return;
        }
        let startLine = bucket.first().map(|(l, _)| *l).unwrap_or(1);
        let endLine = bucket.last().map(|(l, _)| *l).unwrap_or(startLine);
        let text = bucket
            .iter()
            .map(|(_, line)| *line)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_owned();
        bucket.clear();
        if text.is_empty() {
            return;
        }
        let termsText = format!("{title} {text}");
        let terms = searchTerms(&termsText).join(" ");
        out.push(ParsedChunk {
            id: Uuid::new_v4().to_string(),
            sourceKind,
            paperSlug: paperSlug.map(str::to_owned),
            relPath: relPath.to_owned(),
            page,
            startLine,
            endLine,
            title: title.to_owned(),
            content: text,
            terms,
        });
    };

    for &(lineNo, lineText) in lines {
        let lineChars = lineText.chars().count() + 1;
        if !bucket.is_empty()
            && charCount + lineChars > maxChunkChars
            && lineText.trim().is_empty()
        {
            flush(out, &mut bucket);
            charCount = 0;
            continue;
        }
        if !bucket.is_empty() && charCount + lineChars > maxChunkChars * 2 {
            flush(out, &mut bucket);
            charCount = 0;
        }
        bucket.push((lineNo, lineText));
        charCount += lineChars;
    }
    flush(out, &mut bucket);
}

fn parseMarkdownChunks(file: &WorkspaceSourceFile) -> Vec<ParsedChunk> {
    let mut out = Vec::new();
    let mut docTitle = file.relPath.clone();

    let (frontmatter, bodySlice) = splitFrontmatter(&file.content);
    let bodyStartLine: u32 = if let Some(yaml) = frontmatter {
        if let Ok(Value::Object(map)) = serde_yaml_ng::from_str::<Value>(yaml)
            && let Some(t) = map.get("title").and_then(Value::as_str).map(str::trim)
            && !t.is_empty()
        {
            docTitle = t.to_owned();
        }
        let prefixBytes = file.content.len().saturating_sub(bodySlice.len());
        (file.content[..prefixBytes].lines().count() as u32) + 1
    } else {
        1
    };

    let mut currentPage: Option<u32> = if file.sourceKind == "literature" {
        Some(1)
    } else {
        None
    };
    let mut currentTitle = docTitle.clone();
    let mut sectionLines: Vec<(u32, &str)> = Vec::new();

    for (idx, line) in bodySlice.lines().enumerate() {
        let lineNo = bodyStartLine + idx as u32;
        if file.sourceKind == "literature"
            && let Some(cap) = pageMarkerRegex.captures(line)
            && let Ok(pageNum) = cap[1].parse::<u32>()
        {
            pushChunkSplit(
                &mut out,
                file.sourceKind,
                file.paperSlug.as_deref(),
                &file.relPath,
                currentPage,
                &currentTitle,
                &sectionLines,
            );
            sectionLines.clear();
            currentPage = Some(pageNum);
            if currentTitle == docTitle || currentTitle.starts_with("Page ") {
                currentTitle = format!("Page {pageNum}");
            }
            continue;
        }

        let trimmed = line.trim();
        if let Some(h1) = trimmed.strip_prefix("# ")
            && !h1.trim().is_empty()
            && (currentTitle == docTitle || currentTitle.starts_with("Page "))
        {
            docTitle = h1.trim().to_owned();
            currentTitle = docTitle.clone();
        }

        let isSubheading = trimmed.starts_with("## ") || trimmed.starts_with("### ");
        if isSubheading {
            pushChunkSplit(
                &mut out,
                file.sourceKind,
                file.paperSlug.as_deref(),
                &file.relPath,
                currentPage,
                &currentTitle,
                &sectionLines,
            );
            sectionLines.clear();
            currentTitle = trimmed.trim_start_matches('#').trim().to_owned();
        }
        sectionLines.push((lineNo, line));
    }

    pushChunkSplit(
        &mut out,
        file.sourceKind,
        file.paperSlug.as_deref(),
        &file.relPath,
        currentPage,
        &currentTitle,
        &sectionLines,
    );

    out
}

pub fn syncWorkspaceIndex(workspace: &Path) -> ScienceResult<IndexSyncStats> {
    let (mut db, rebuilt) = openIndexDb(workspace)?;
    let files = collectSourceFiles(workspace)?;
    let scannedFiles = files.len();

    let mut existingHashes: HashMap<String, String> = HashMap::new();
    {
        let mut stmt = db.prepare("select relPath, fileSha256 from indexedFiles")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            existingHashes.insert(row.get(0)?, row.get(1)?);
        }
    }

    let currentSet: HashSet<&str> = files.iter().map(|f| f.relPath.as_str()).collect();
    let removedPaths: Vec<String> = existingHashes
        .keys()
        .filter(|path| !currentSet.contains(path.as_str()))
        .cloned()
        .collect();

    let changedFiles: Vec<&WorkspaceSourceFile> = files
        .iter()
        .filter(|f| existingHashes.get(&f.relPath) != Some(&f.fileSha256))
        .collect();

    let updatedFiles = changedFiles.len();
    let removedFiles = removedPaths.len();

    if updatedFiles > 0 || removedFiles > 0 {
        let now = nowIsoUtc();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut delChunks = tx.prepare("delete from chunks where relPath = ?")?;
            let mut delFile = tx.prepare("delete from indexedFiles where relPath = ?")?;
            for rel in &removedPaths {
                delChunks.execute([rel])?;
                delFile.execute([rel])?;
            }
            for file in &changedFiles {
                delChunks.execute([&file.relPath])?;
                delFile.execute([&file.relPath])?;
            }

            let mut insFile = tx.prepare(
                "insert into indexedFiles (relPath, sourceKind, paperSlug, fileSha256, updatedAt) values (?, ?, ?, ?, ?)",
            )?;
            let mut insChunk = tx.prepare(
                "insert into chunks (id, sourceKind, paperSlug, relPath, page, startLine, endLine, title, content, terms, fileSha256) values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )?;
            for file in &changedFiles {
                let chunks = parseMarkdownChunks(file);
                insFile.execute(params![
                    file.relPath,
                    file.sourceKind,
                    file.paperSlug,
                    file.fileSha256,
                    now
                ])?;
                for chunk in chunks {
                    insChunk.execute(params![
                        chunk.id,
                        chunk.sourceKind,
                        chunk.paperSlug,
                        chunk.relPath,
                        chunk.page.map(i64::from),
                        i64::from(chunk.startLine),
                        i64::from(chunk.endLine),
                        chunk.title,
                        chunk.content,
                        chunk.terms,
                        file.fileSha256
                    ])?;
                }
            }
        }
        tx.commit()?;
    }

    let totalChunks: usize = db.query_row("select count(*) from chunks", [], |r| r.get(0))?;
    Ok(IndexSyncStats {
        scannedFiles,
        updatedFiles,
        removedFiles,
        totalChunks,
        rebuilt,
    })
}

fn normalizeVector(raw: Vec<f32>) -> ScienceResult<Vec<f32>> {
    if raw.is_empty() {
        return Err(ScienceError::badGateway("向量模型返回空向量"));
    }
    let mut normSq = 0.0f64;
    for &v in &raw {
        if !v.is_finite() {
            return Err(ScienceError::badGateway("向量模型返回非有限数值"));
        }
        normSq += f64::from(v) * f64::from(v);
    }
    if normSq <= 0.0 || !normSq.is_finite() {
        return Err(ScienceError::badGateway("向量模型返回零向量"));
    }
    let scale = 1.0 / normSq.sqrt();
    Ok(raw.into_iter().map(|v| (f64::from(v) * scale) as f32).collect())
}

pub async fn backfillIndexEmbeddings(
    workspace: &Path,
    embedder: &dyn ScienceEmbedder,
    model: &str,
    maxBatches: usize,
) -> ScienceResult<usize> {
    let model = model.trim();
    if model.is_empty() {
        return Err(ScienceError::bad("向量模型名称不能为空"));
    }
    let _ = syncWorkspaceIndex(workspace)?;
    let mut embeddedTotal = 0usize;

    for _ in 0..maxBatches {
        let pending: Vec<(String, String)> = {
            let (db, _) = openIndexDb(workspace)?;
            let mut stmt = db.prepare(
                "select id, title || char(10) || content from chunks where embedding is null or embeddingModel != ? order by seq limit ?",
            )?;
            stmt.query_map(params![model, embedBatchSize as i64], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
        };
        if pending.is_empty() {
            break;
        }
        let (ids, texts): (Vec<String>, Vec<String>) = pending.into_iter().unzip();
        let vectors = embedder.embed(model, &texts).await?;
        if vectors.len() != ids.len() {
            return Err(ScienceError::badGateway("向量模型返回数量与请求不一致"));
        }
        let mut normalized = Vec::with_capacity(vectors.len());
        for vec in vectors {
            normalized.push(normalizeVector(vec)?);
        }

        let (mut db, _) = openIndexDb(workspace)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut stmt =
                tx.prepare("update chunks set embedding = ?, embeddingModel = ? where id = ?")?;
            for (id, vec) in ids.iter().zip(normalized) {
                let bytes: Vec<u8> = vec.iter().flat_map(|v| v.to_ne_bytes()).collect();
                stmt.execute(params![bytes, model, id])?;
            }
        }
        tx.commit()?;
        embeddedTotal += ids.len();
    }

    Ok(embeddedTotal)
}

fn buildFilterSql(filter: &IndexSearchFilter) -> (String, String) {
    let kindsJson = if filter.sourceKinds.is_empty() {
        serde_json::json!(["literature", "knowledge", "manuscript"]).to_string()
    } else {
        let list: Vec<&str> = filter.sourceKinds.iter().map(IndexSourceKind::asStr).collect();
        serde_json::json!(list).to_string()
    };
    let slugsJson = filter
        .paperSlugs
        .as_ref()
        .filter(|s| !s.is_empty())
        .map(|s| serde_json::json!(s).to_string())
        .unwrap_or_default();
    (kindsJson, slugsJson)
}

fn rowToChunkHit(row: &rusqlite::Row<'_>, score: f64) -> rusqlite::Result<IndexedChunkHit> {
    let pageRaw: Option<i64> = row.get(4)?;
    let startRaw: i64 = row.get(5)?;
    let endRaw: i64 = row.get(6)?;
    Ok(IndexedChunkHit {
        chunkId: row.get(0)?,
        sourceKind: row.get(1)?,
        paperSlug: row.get(2)?,
        relPath: row.get(3)?,
        page: pageRaw.and_then(|p| u32::try_from(p).ok()),
        startLine: u32::try_from(startRaw.max(1)).unwrap_or(1),
        endLine: u32::try_from(endRaw.max(1)).unwrap_or(1),
        title: row.get(7)?,
        content: row.get(8)?,
        score,
    })
}

fn keywordSearchRows(
    db: &Connection,
    query: &str,
    filter: &IndexSearchFilter,
    limit: usize,
) -> ScienceResult<Vec<IndexedChunkHit>> {
    let (kindsJson, slugsJson) = buildFilterSql(filter);
    let hasSlugFilter = !slugsJson.is_empty();
    let mut seen = HashSet::new();
    let terms: Vec<String> = rawTerms(query)
        .into_iter()
        .filter(|w| seen.insert(w.clone()))
        .take(32)
        .map(|w| format!("\"{}\"", String::from_utf16_lossy(&w).replace('"', "\"\"")))
        .collect();

    if terms.is_empty() {
        let sql = if hasSlugFilter {
            "select id, sourceKind, paperSlug, relPath, page, startLine, endLine, title, content from chunks where sourceKind in (select value from json_each(?)) and paperSlug in (select value from json_each(?)) order by seq limit ?"
        } else {
            "select id, sourceKind, paperSlug, relPath, page, startLine, endLine, title, content from chunks where sourceKind in (select value from json_each(?)) order by seq limit ?"
        };
        let mut stmt = db.prepare(sql)?;
        let rows = if hasSlugFilter {
            stmt.query_map(params![kindsJson, slugsJson, limit as i64], |r| rowToChunkHit(r, 0.0))?
                .collect::<Result<Vec<_>, _>>()?
        } else {
            stmt.query_map(params![kindsJson, limit as i64], |r| rowToChunkHit(r, 0.0))?
                .collect::<Result<Vec<_>, _>>()?
        };
        return Ok(rows);
    }

    let sql = if hasSlugFilter {
        "select c.id, c.sourceKind, c.paperSlug, c.relPath, c.page, c.startLine, c.endLine, c.title, c.content, bm25(chunksFts) as bm from chunksFts f join chunks c on c.seq = f.rowid where chunksFts match ? and c.sourceKind in (select value from json_each(?)) and c.paperSlug in (select value from json_each(?)) order by bm limit ?"
    } else {
        "select c.id, c.sourceKind, c.paperSlug, c.relPath, c.page, c.startLine, c.endLine, c.title, c.content, bm25(chunksFts) as bm from chunksFts f join chunks c on c.seq = f.rowid where chunksFts match ? and c.sourceKind in (select value from json_each(?)) order by bm limit ?"
    };
    let matchExpr = terms.join(" OR ");
    let mut stmt = db.prepare(sql)?;
    let mapRow = |r: &rusqlite::Row<'_>| {
        let bm: f64 = r.get(9)?;
        rowToChunkHit(r, -bm)
    };
    let rows = if hasSlugFilter {
        stmt.query_map(params![matchExpr, kindsJson, slugsJson, limit as i64], mapRow)?
            .collect::<Result<Vec<_>, _>>()?
    } else {
        stmt.query_map(params![matchExpr, kindsJson, limit as i64], mapRow)?
            .collect::<Result<Vec<_>, _>>()?
    };
    Ok(rows)
}

fn vectorCandidates(
    db: &Connection,
    filter: &IndexSearchFilter,
    model: &str,
    queryVec: &[f32],
) -> ScienceResult<Vec<(String, f64)>> {
    let (kindsJson, slugsJson) = buildFilterSql(filter);
    let hasSlugFilter = !slugsJson.is_empty();
    let sql = if hasSlugFilter {
        "select id, embedding from chunks where embeddingModel = ? and embedding is not null and sourceKind in (select value from json_each(?)) and paperSlug in (select value from json_each(?)) limit 20000"
    } else {
        "select id, embedding from chunks where embeddingModel = ? and embedding is not null and sourceKind in (select value from json_each(?)) limit 20000"
    };
    let mut stmt = db.prepare(sql)?;
    let mut rows = if hasSlugFilter {
        stmt.query(params![model, kindsJson, slugsJson])?
    } else {
        stmt.query(params![model, kindsJson])?
    };

    let mut scored = Vec::new();
    while let Some(row) = rows.next()? {
        let blob = row
            .get_ref(1)?
            .as_blob()
            .map_err(|_| ScienceError::internal("索引向量格式无效"))?;
        let (values, remainder) = blob.as_chunks::<4>();
        if !remainder.is_empty() || values.len() != queryVec.len() {
            continue;
        }
        let cosine: f64 = values
            .iter()
            .zip(queryVec)
            .map(|(bytes, q)| f64::from(f32::from_ne_bytes(*bytes)) * f64::from(*q))
            .sum();
        if cosine >= 0.15 {
            scored.push((row.get::<_, String>(0)?, cosine));
        }
    }
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.truncate(20);
    Ok(scored)
}

pub async fn searchWorkspaceIndex(
    workspace: &Path,
    query: &str,
    filter: IndexSearchFilter,
    embedder: Option<(&dyn ScienceEmbedder, &str)>,
) -> ScienceResult<IndexSearchResponse> {
    let stats = syncWorkspaceIndex(workspace)?;
    let limit = filter.limit.unwrap_or(12).clamp(1, 50);
    let trimmed = query.trim();

    if let Some((client, model)) = embedder
        && !trimmed.is_empty()
        && !model.trim().is_empty()
    {
        match client.embed(model, &[trimmed.to_owned()]).await {
            Ok(mut vecs) if !vecs.is_empty() => {
                if let Ok(qVec) = normalizeVector(vecs.remove(0)) {
                    let (db, _) = openIndexDb(workspace)?;
                    let keyword = keywordSearchRows(&db, trimmed, &filter, 20)?;
                    let semantic = vectorCandidates(&db, &filter, model, &qVec)?;
                    if !semantic.is_empty() {
                        let mut rrfScores: Vec<(String, f64)> = Vec::with_capacity(40);
                        for (idx, hit) in keyword.iter().enumerate() {
                            let weight = 1.0 / (61.0 + idx as f64);
                            rrfScores.push((hit.chunkId.clone(), weight));
                        }
                        for (idx, (id, _)) in semantic.iter().enumerate() {
                            let weight = 1.0 / (61.0 + idx as f64);
                            if let Some((_, score)) = rrfScores.iter_mut().find(|(k, _)| k == id) {
                                *score += weight;
                            } else {
                                rrfScores.push((id.clone(), weight));
                            }
                        }
                        rrfScores.sort_by(|a, b| b.1.total_cmp(&a.1));
                        let topIds: Vec<(String, f64)> =
                            rrfScores.into_iter().take(limit).collect();

                        let mut byId: HashMap<String, IndexedChunkHit> =
                            keyword.into_iter().map(|h| (h.chunkId.clone(), h)).collect();
                        let missing: Vec<&str> = topIds
                            .iter()
                            .filter(|(id, _)| !byId.contains_key(id))
                            .map(|(id, _)| id.as_str())
                            .collect();
                        if !missing.is_empty() {
                            let mut stmt = db.prepare(
                                "select id, sourceKind, paperSlug, relPath, page, startLine, endLine, title, content from chunks where id in (select value from json_each(?))",
                            )?;
                            let rows = stmt.query_map(
                                [serde_json::json!(missing).to_string()],
                                |r| rowToChunkHit(r, 0.0),
                            )?;
                            for row in rows {
                                let hit = row?;
                                byId.insert(hit.chunkId.clone(), hit);
                            }
                        }
                        let mut hits = Vec::with_capacity(topIds.len());
                        for (id, score) in topIds {
                            if let Some(mut hit) = byId.remove(&id) {
                                hit.score = score;
                                hits.push(hit);
                            }
                        }
                        return Ok(IndexSearchResponse {
                            mode: "hybrid".to_owned(),
                            warning: None,
                            indexedFiles: stats.scannedFiles,
                            totalChunks: stats.totalChunks,
                            hits,
                        });
                    }
                }
            }
            Ok(_) => {}
            Err(err) => {
                let (db, _) = openIndexDb(workspace)?;
                let hits = keywordSearchRows(&db, trimmed, &filter, limit)?;
                return Ok(IndexSearchResponse {
                    mode: "keyword".to_owned(),
                    warning: Some(format!("向量检索暂不可用（{}），已自动降级为关键词检索", err.message)),
                    indexedFiles: stats.scannedFiles,
                    totalChunks: stats.totalChunks,
                    hits,
                });
            }
        }
    }

    let (db, _) = openIndexDb(workspace)?;
    let hits = keywordSearchRows(&db, trimmed, &filter, limit)?;
    Ok(IndexSearchResponse {
        mode: "keyword".to_owned(),
        warning: None,
        indexedFiles: stats.scannedFiles,
        totalChunks: stats.totalChunks,
        hits,
    })
}

pub fn readPaperMarkdownSegment(
    workspace: &Path,
    paperSlug: &str,
    startPage: Option<u32>,
    endPage: Option<u32>,
    maxChars: usize,
) -> ScienceResult<String> {
    validateSlug(paperSlug, "paperSlug")?;
    let rel = format!("literature/{paperSlug}/fulltext.md");
    let fulltext = readWorkspaceText(workspace, &rel, maxWorkspaceReadBytes)?;
    let cap = maxChars.clamp(500, 120_000);

    if startPage.is_none() && endPage.is_none() {
        return Ok(truncateChars(&fulltext, cap));
    }

    let minPage = startPage.unwrap_or(1);
    let maxPage = endPage.unwrap_or(u32::MAX);
    let mut currentPage = 1u32;
    let mut selected = Vec::new();
    for line in fulltext.lines() {
        if let Some(capMatch) = pageMarkerRegex.captures(line)
            && let Ok(p) = capMatch[1].parse::<u32>()
        {
            currentPage = p;
        }
        if currentPage >= minPage && currentPage <= maxPage {
            selected.push(line);
        }
    }
    let joined = selected.join("\n");
    Ok(truncateChars(&joined, cap))
}

pub fn readWorkspaceMarkdownFile(
    workspace: &Path,
    relPath: &str,
    startLine: Option<u32>,
    endLine: Option<u32>,
    maxChars: usize,
) -> ScienceResult<String> {
    let parts = validateRelativeSegments(relPath)?;
    let norm = parts.join("/");
    let text = readWorkspaceText(workspace, &norm, maxWorkspaceReadBytes)?;
    let cap = maxChars.clamp(500, 120_000);
    if startLine.is_none() && endLine.is_none() {
        return Ok(truncateChars(&text, cap));
    }
    let minLine = startLine.unwrap_or(1).max(1) as usize;
    let maxLine = endLine.unwrap_or(u32::MAX) as usize;
    let sliced: Vec<&str> = text
        .lines()
        .enumerate()
        .filter_map(|(idx, line)| {
            let ln = idx + 1;
            (ln >= minLine && ln <= maxLine).then_some(line)
        })
        .collect();
    Ok(truncateChars(&sliced.join("\n"), cap))
}

fn truncateChars(input: &str, maxChars: usize) -> String {
    if input.chars().count() <= maxChars {
        return input.to_owned();
    }
    let mut out: String = input.chars().take(maxChars).collect();
    out.push_str("\n\n...(内容已按字符上限截断，请缩小页码或行号范围精读)");
    out
}
