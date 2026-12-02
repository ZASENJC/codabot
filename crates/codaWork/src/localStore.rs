use crate::{
    error::{WorkError, WorkResult},
    fts::{buildFtsMatchQuery, extractMetaText, tokenizeForFts},
    schema::{applySchema, workspaceSchemaVersion},
    secretScanner::{hasHighSeveritySecretFlags, scanSecrets},
    types::{
        AttachmentRecord, DocLockRecord, DocRevisionRecord, DocumentRecord, KbProposalRecord,
        SearchHit, SpaceRecord, SurveyIpExportMode, SurveyRecord, SurveyResponseRecord,
        SurveySummary, TodoRecord, WorkspaceExportSnapshot, WorkspaceManifest, WorkspaceMode,
        WorkspaceRole, WorkspaceSummary,
    },
};
use chrono::{SecondsFormat, Utc};
use coda_core::storage::{LockKind, PathKey, ScopedFiles, WriteMode, WriteQueue};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub const maxAttachmentBytes: usize = 64 * 1024 * 1024;
const maxJsonReadBytes: usize = 16 * 1024 * 1024;
const manifestFileName: &str = ".codaWorkspace.json";
const dbFileName: &str = "workspace.db";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalRegistryRecord {
    pub workspaceId: String,
    pub name: String,
    pub directory: String,
    pub createdAt: String,
    pub updatedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct LocalRegistryFile {
    schemaVersion: u32,
    #[serde(default)]
    workspaces: Vec<LocalRegistryRecord>,
}

pub fn nowIsoUtc() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn sha256Hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn requireAbsoluteDataRoot(dataRoot: &Path) -> WorkResult<PathBuf> {
    if !dataRoot.is_absolute() {
        return Err(WorkError::bad("dataRoot 必须是已解析的绝对路径"));
    }
    Ok(dataRoot.to_path_buf())
}

fn ensureSafeDir(dir: &Path) -> WorkResult<PathBuf> {
    if !dir.is_absolute() {
        return Err(WorkError::bad("协作空间目录必须是绝对路径"));
    }
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(WorkError::forbidden("拒绝访问符号链接目录"));
            }
            if !meta.is_dir() {
                return Err(WorkError::bad("目标路径不是目录"));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(dir)?;
        }
        Err(err) => return Err(err.into()),
    }
    Ok(dunce::canonicalize(dir)?)
}

fn validateRelativeSafe(rel: &str) -> WorkResult<Vec<String>> {
    if rel.is_empty() || rel.starts_with('/') || rel.contains('\\') || rel.contains('\0') {
        return Err(WorkError::bad("相对路径格式无效"));
    }
    let mut parts = Vec::new();
    for seg in rel.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(WorkError::forbidden("路径不允许包含空段或 .. 跳出"));
        }
        parts.push(seg.to_owned());
    }
    Ok(parts)
}

fn checkNotSymlink(path: &Path) -> WorkResult<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(WorkError::forbidden("拒绝访问符号链接文件"))
        }
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn writeAtomicViaQueue(root: &Path, relPath: &str, bytes: &[u8]) -> WorkResult<()> {
    let parts = validateRelativeSafe(relPath)?;
    let canonRoot = ensureSafeDir(root)?;
    let mut lockTarget = canonRoot.clone();
    for part in &parts {
        lockTarget.push(part);
    }
    let key = PathKey::resolve(&lockTarget)?;
    let scopeId = format!("work-{}", Uuid::new_v4().simple());
    let _guard = WriteQueue::global().acquireLocal(
        &[key],
        LockKind::Write,
        false,
        Some(&scopeId),
        None,
    )?;
    let scoped = ScopedFiles::openUnleasedScoped(&canonRoot, &scopeId)?;
    if parts.len() > 1 {
        let parentRel = parts[..parts.len() - 1].join("/");
        scoped.mkdir(&parentRel, true)?;
    }
    scoped.write(relPath, bytes, WriteMode::Atomic, None)?;
    Ok(())
}

fn readViaQueue(root: &Path, relPath: &str, limit: usize) -> WorkResult<Vec<u8>> {
    let _ = validateRelativeSafe(relPath)?;
    let canonRoot = ensureSafeDir(root)?;
    let scoped = ScopedFiles::openUnleased(&canonRoot)?;
    Ok(scoped.read(relPath, limit)?)
}

fn openWorkspaceDb(root: &Path) -> WorkResult<Connection> {
    let canonRoot = ensureSafeDir(root)?;
    let dbPath = canonRoot.join(dbFileName);
    checkNotSymlink(&dbPath)?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let conn = Connection::open_with_flags(&dbPath, flags)?;
    conn.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA busy_timeout = 5000;
        PRAGMA foreign_keys = ON;
        ",
    )?;
    applySchema(&conn)?;
    Ok(conn)
}

fn seedDefaultRows(conn: &mut Connection, workspaceId: &str) -> WorkResult<()> {
    let now = nowIsoUtc();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT OR IGNORE INTO meta (key, value) VALUES (?1, ?2)",
        params!["workspaceId", workspaceId],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO meta (key, value) VALUES (?1, ?2)",
        params!["schemaVersion", workspaceSchemaVersion.to_string()],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO meta (key, value) VALUES (?1, ?2)",
        params!["syncMode", "async-cas"],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO meta (key, value) VALUES (?1, ?2)",
        params!["initializedAt", &now],
    )?;

    let ownerHash = sha256Hex(format!("local:{workspaceId}").as_bytes());
    tx.execute(
        "INSERT OR IGNORE INTO members (id, displayName, role, tokenHash, status, createdAt) VALUES (?1, ?2, 'owner', ?3, 'active', ?4)",
        params!["localOwner", "本地所有者", ownerHash, &now],
    )?;

    let spaceCount: i64 = tx.query_row("SELECT COUNT(*) FROM spaces", [], |r| r.get(0))?;
    if spaceCount == 0 {
        let defaults = [
            ("space_general", "综合空间", "general", "日常协作与公共备忘", 0i64),
            ("space_docs", "在线文档", "docs", "团队文档与技术方案", 1i64),
            ("space_ops", "运维知识库", "opsKb", "Runbook、故障复盘与排障手册", 2i64),
            ("space_research", "用户调研", "research", "外部调研表单与分析报告", 3i64),
        ];
        for (id, name, kind, desc, order) in defaults {
            tx.execute(
                "INSERT INTO spaces (id, name, kind, description, sortOrder, createdAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, name, kind, desc, order, &now],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn registryDir(dataRoot: &Path) -> WorkResult<PathBuf> {
    let root = requireAbsoluteDataRoot(dataRoot)?;
    ensureSafeDir(&root.join("workspaces"))
}

fn readRegistry(dataRoot: &Path) -> WorkResult<LocalRegistryFile> {
    let dir = registryDir(dataRoot)?;
    let scoped = ScopedFiles::openUnleased(&dir)?;
    match scoped.read("registry.json", maxJsonReadBytes) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(err) if err.code() == "ENOENT" => Ok(LocalRegistryFile {
            schemaVersion: 1,
            workspaces: Vec::new(),
        }),
        Err(err) => Err(err.into()),
    }
}

fn upsertRegistry(dataRoot: &Path, record: LocalRegistryRecord) -> WorkResult<()> {
    let dir = registryDir(dataRoot)?;
    let key = PathKey::resolve(&dir.join("registry.json"))?;
    let scopeId = format!("work-reg-{}", Uuid::new_v4().simple());
    let _guard = WriteQueue::global().acquireLocal(
        &[key],
        LockKind::Write,
        false,
        Some(&scopeId),
        None,
    )?;
    let scoped = ScopedFiles::openUnleasedScoped(&dir, &scopeId)?;
    let mut reg = match scoped.read("registry.json", maxJsonReadBytes) {
        Ok(bytes) => serde_json::from_slice::<LocalRegistryFile>(&bytes)?,
        Err(err) if err.code() == "ENOENT" => LocalRegistryFile {
            schemaVersion: 1,
            workspaces: Vec::new(),
        },
        Err(err) => return Err(err.into()),
    };
    reg.schemaVersion = 1;
    if let Some(existing) = reg
        .workspaces
        .iter_mut()
        .find(|w| w.workspaceId == record.workspaceId || w.directory == record.directory)
    {
        *existing = record;
    } else {
        reg.workspaces.push(record);
    }
    let bytes = serde_json::to_vec_pretty(&reg)?;
    scoped.write("registry.json", &bytes, WriteMode::Atomic, None)?;
    Ok(())
}

pub fn unregisterLocalWorkspace(dataRoot: &Path, workspaceId: &str) -> WorkResult<bool> {
    let dir = registryDir(dataRoot)?;
    let key = PathKey::resolve(&dir.join("registry.json"))?;
    let scopeId = format!("work-reg-{}", Uuid::new_v4().simple());
    let _guard = WriteQueue::global().acquireLocal(
        &[key],
        LockKind::Write,
        false,
        Some(&scopeId),
        None,
    )?;
    let scoped = ScopedFiles::openUnleasedScoped(&dir, &scopeId)?;
    let mut reg = match scoped.read("registry.json", maxJsonReadBytes) {
        Ok(bytes) => serde_json::from_slice::<LocalRegistryFile>(&bytes)?,
        Err(err) if err.code() == "ENOENT" => return Ok(false),
        Err(err) => return Err(err.into()),
    };
    let before = reg.workspaces.len();
    reg.workspaces.retain(|w| w.workspaceId != workspaceId);
    let removed = reg.workspaces.len() != before;
    if removed {
        let bytes = serde_json::to_vec_pretty(&reg)?;
        scoped.write("registry.json", &bytes, WriteMode::Atomic, None)?;
    }
    Ok(removed)
}

pub fn listLocalRegistry(dataRoot: &Path) -> WorkResult<Vec<LocalRegistryRecord>> {
    Ok(readRegistry(dataRoot)?.workspaces)
}

#[derive(Debug, Clone)]
pub struct LocalWorkspaceStore {
    root: PathBuf,
    manifest: WorkspaceManifest,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateDocInput {
    pub spaceId: String,
    pub parentId: Option<String>,
    pub docType: String,
    pub title: String,
    pub contentMd: String,
    pub contentJson: Option<Value>,
    pub meta: Option<Value>,
    pub authorId: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDocInput {
    pub expectedRevision: i64,
    pub title: Option<String>,
    pub contentMd: Option<String>,
    pub contentJson: Option<Value>,
    pub meta: Option<Value>,
    pub changeSummary: Option<String>,
    pub authorId: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KbProposeInput {
    pub spaceId: String,
    pub targetDocId: Option<String>,
    pub baseRevision: Option<i64>,
    pub proposedTitle: String,
    pub proposedMd: String,
    pub meta: Option<Value>,
    pub sourceKind: String,
    pub sourceDetail: Option<String>,
    pub submittedBy: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KbReviewInput {
    pub action: String,
    pub reviewerId: Option<String>,
    pub reviewNote: Option<String>,
    pub editedTitle: Option<String>,
    pub editedMd: Option<String>,
    pub editedMeta: Option<Value>,
    #[serde(default)]
    pub confirmHighRiskSecrets: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTodoInput {
    pub spaceId: String,
    pub title: String,
    pub bodyMd: Option<String>,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub assigneeId: Option<String>,
    pub tags: Option<Vec<String>>,
    pub dueAt: Option<String>,
    pub linkedDocId: Option<String>,
    pub sortOrder: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTodoInput {
    pub expectedRevision: i64,
    pub title: Option<String>,
    pub bodyMd: Option<String>,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub assigneeId: Option<Option<String>>,
    pub tags: Option<Vec<String>>,
    pub dueAt: Option<Option<String>>,
    pub linkedDocId: Option<Option<String>>,
    pub sortOrder: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSurveyInput {
    pub spaceId: String,
    pub title: String,
    pub introMd: Option<String>,
    pub schema: Value,
    pub isOpen: Option<bool>,
    pub startsAt: Option<String>,
    pub endsAt: Option<String>,
    pub limitPerIp: Option<i64>,
    pub privacyNotice: Option<String>,
    pub allowAttachment: Option<bool>,
    pub maxFileBytes: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSurveyInput {
    pub expectedRevision: i64,
    pub title: Option<String>,
    pub introMd: Option<String>,
    pub schema: Option<Value>,
    pub isOpen: Option<bool>,
    pub startsAt: Option<Option<String>>,
    pub endsAt: Option<Option<String>>,
    pub limitPerIp: Option<i64>,
    pub privacyNotice: Option<String>,
    pub allowAttachment: Option<bool>,
    pub maxFileBytes: Option<i64>,
    pub linkedReportDocId: Option<Option<String>>,
}

impl LocalWorkspaceStore {
    pub fn init(dataRoot: &Path, directory: &Path, name: &str) -> WorkResult<Self> {
        let _ = requireAbsoluteDataRoot(dataRoot)?;
        let cleanName = name.trim();
        if cleanName.is_empty() || cleanName.encode_utf16().count() > 120 {
            return Err(WorkError::bad("协作空间名称长度必须在 1-120 字符之间"));
        }
        let canonDir = ensureSafeDir(directory)?;
        let scoped = ScopedFiles::openUnleased(&canonDir)?;
        scoped.mkdir("assets", true)?;
        scoped.mkdir("exports", true)?;

        let manifest = match readViaQueue(&canonDir, manifestFileName, maxJsonReadBytes) {
            Ok(bytes) => {
                let existing: WorkspaceManifest = serde_json::from_slice(&bytes)?;
                if existing.mode != "local" {
                    return Err(WorkError::conflict(
                        "INVALID_MANIFEST",
                        "目录已有非本地模式协作空间清单",
                    ));
                }
                existing
            }
            Err(err) if err.status == 404 => {
                let m = WorkspaceManifest {
                    workspaceId: format!("ws_{}", Uuid::new_v4().simple()),
                    name: cleanName.to_owned(),
                    mode: "local".to_owned(),
                    schemaVersion: workspaceSchemaVersion,
                    createdAt: nowIsoUtc(),
                };
                let bytes = serde_json::to_vec_pretty(&m)?;
                writeAtomicViaQueue(&canonDir, manifestFileName, &bytes)?;
                m
            }
            Err(err) => return Err(err),
        };

        let mut conn = openWorkspaceDb(&canonDir)?;
        seedDefaultRows(&mut conn, &manifest.workspaceId)?;

        let now = nowIsoUtc();
        upsertRegistry(
            dataRoot,
            LocalRegistryRecord {
                workspaceId: manifest.workspaceId.clone(),
                name: manifest.name.clone(),
                directory: canonDir.to_string_lossy().into_owned(),
                createdAt: manifest.createdAt.clone(),
                updatedAt: now,
            },
        )?;

        Ok(Self {
            root: canonDir,
            manifest,
        })
    }

    pub fn open(dataRoot: &Path, directory: &Path) -> WorkResult<Self> {
        let _ = requireAbsoluteDataRoot(dataRoot)?;
        let canonDir = ensureSafeDir(directory)?;
        let bytes = readViaQueue(&canonDir, manifestFileName, maxJsonReadBytes).map_err(|e| {
            if e.status == 404 {
                WorkError::notFound("目录中未找到 .codaWorkspace.json")
            } else {
                e
            }
        })?;
        let manifest: WorkspaceManifest = serde_json::from_slice(&bytes)?;
        if manifest.mode != "local" {
            return Err(WorkError::bad("不是本地模式协作空间清单"));
        }
        let mut conn = openWorkspaceDb(&canonDir)?;
        seedDefaultRows(&mut conn, &manifest.workspaceId)?;
        Ok(Self {
            root: canonDir,
            manifest,
        })
    }

    pub fn openById(dataRoot: &Path, workspaceId: &str) -> WorkResult<Self> {
        let reg = readRegistry(dataRoot)?;
        let rec = reg
            .workspaces
            .into_iter()
            .find(|w| w.workspaceId == workspaceId)
            .ok_or_else(|| WorkError::notFound(format!("未找到本地协作空间：{workspaceId}")))?;
        Self::open(dataRoot, Path::new(&rec.directory))
    }

    pub fn rootDir(&self) -> &Path {
        &self.root
    }

    pub fn manifest(&self) -> &WorkspaceManifest {
        &self.manifest
    }

    fn conn(&self) -> WorkResult<Connection> {
        openWorkspaceDb(&self.root)
    }

    pub fn summary(&self) -> WorkResult<WorkspaceSummary> {
        let conn = self.conn()?;
        let pendingKbCount: i64 = conn.query_row(
            "SELECT COUNT(*) FROM kbProposals WHERE status = 'pending'",
            [],
            |r| r.get(0),
        )?;
        let todoOpenCount: i64 = conn.query_row(
            "SELECT COUNT(*) FROM todos WHERE status IN ('todo', 'doing')",
            [],
            |r| r.get(0),
        )?;
        let docCount: i64 = conn.query_row(
            "SELECT COUNT(*) FROM documents WHERE deletedAt IS NULL",
            [],
            |r| r.get(0),
        )?;
        let surveyCount: i64 =
            conn.query_row("SELECT COUNT(*) FROM surveys", [], |r| r.get(0))?;
        let updatedAt: String = conn
            .query_row(
                "SELECT COALESCE(MAX(updatedAt), ?1) FROM documents",
                params![&self.manifest.createdAt],
                |r| r.get(0),
            )
            .unwrap_or_else(|_| self.manifest.createdAt.clone());

        Ok(WorkspaceSummary {
            workspaceId: self.manifest.workspaceId.clone(),
            name: self.manifest.name.clone(),
            mode: WorkspaceMode::Local,
            role: WorkspaceRole::Owner,
            directory: Some(self.root.to_string_lossy().into_owned()),
            workerOrigin: None,
            r2Enabled: true,
            pendingKbCount: pendingKbCount.max(0) as usize,
            todoOpenCount: todoOpenCount.max(0) as usize,
            docCount: docCount.max(0) as usize,
            surveyCount: surveyCount.max(0) as usize,
            hasOfflineCache: false,
            offlineReadOnly: false,
            createdAt: self.manifest.createdAt.clone(),
            updatedAt,
        })
    }

    pub fn listSpaces(&self) -> WorkResult<Vec<SpaceRecord>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, kind, description, sortOrder, createdAt FROM spaces ORDER BY sortOrder ASC, createdAt ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SpaceRecord {
                id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                description: r.get(3)?,
                sortOrder: r.get(4)?,
                createdAt: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn createSpace(
        &self,
        name: &str,
        kind: &str,
        description: Option<&str>,
    ) -> WorkResult<SpaceRecord> {
        let cleanName = name.trim();
        if cleanName.is_empty() || cleanName.encode_utf16().count() > 80 {
            return Err(WorkError::bad("分区名称长度无效"));
        }
        if !matches!(kind, "general" | "docs" | "opsKb" | "research") {
            return Err(WorkError::bad("不支持的分区类型"));
        }
        let conn = self.conn()?;
        let maxOrder: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(sortOrder), -1) FROM spaces",
                [],
                |r| r.get(0),
            )
            .unwrap_or(-1);
        let rec = SpaceRecord {
            id: format!("space_{}", Uuid::new_v4().simple()),
            name: cleanName.to_owned(),
            kind: kind.to_owned(),
            description: description.unwrap_or_default().trim().to_owned(),
            sortOrder: maxOrder + 1,
            createdAt: nowIsoUtc(),
        };
        conn.execute(
            "INSERT INTO spaces (id, name, kind, description, sortOrder, createdAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![&rec.id, &rec.name, &rec.kind, &rec.description, rec.sortOrder, &rec.createdAt],
        )?;
        Ok(rec)
    }

    fn readDocFromConn(conn: &Connection, docId: &str) -> WorkResult<DocumentRecord> {
        let rec = conn
            .query_row(
                "SELECT id, spaceId, parentId, docType, title, contentMd, contentJson, revision, metaJson, publicSlug, publicConfigJson, updatedBy, updatedAt, deletedAt FROM documents WHERE id = ?1 AND deletedAt IS NULL",
                params![docId],
                mapDocumentRow,
            )
            .optional()?
            .ok_or_else(|| WorkError::notFound(format!("未找到文档：{docId}")))?;
        Ok(rec)
    }

    pub fn listDocs(
        &self,
        spaceId: Option<&str>,
        docType: Option<&str>,
    ) -> WorkResult<Vec<DocumentRecord>> {
        let conn = self.conn()?;
        let mut sql = String::from(
            "SELECT id, spaceId, parentId, docType, title, contentMd, contentJson, revision, metaJson, publicSlug, publicConfigJson, updatedBy, updatedAt, deletedAt FROM documents WHERE deletedAt IS NULL",
        );
        let mut args: Vec<String> = Vec::new();
        if let Some(sid) = spaceId.filter(|s| !s.is_empty()) {
            sql.push_str(&format!(" AND spaceId = ?{}", args.len() + 1));
            args.push(sid.to_owned());
        }
        if let Some(dt) = docType.filter(|s| !s.is_empty()) {
            sql.push_str(&format!(" AND docType = ?{}", args.len() + 1));
            args.push(dt.to_owned());
        }
        sql.push_str(" ORDER BY updatedAt DESC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), mapDocumentRow)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn getDoc(&self, docId: &str) -> WorkResult<DocumentRecord> {
        let conn = self.conn()?;
        Self::readDocFromConn(&conn, docId)
    }

    pub fn createDoc(&self, input: CreateDocInput) -> WorkResult<DocumentRecord> {
        let title = input.title.trim();
        if title.is_empty() || title.encode_utf16().count() > 240 {
            return Err(WorkError::bad("文档标题不能为空且不超过 240 字符"));
        }
        if !matches!(input.docType.as_str(), "doc" | "runbook" | "report") {
            return Err(WorkError::bad("不支持的文档类型"));
        }
        let mut conn = self.conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let spaceExists: i64 = tx.query_row(
            "SELECT COUNT(*) FROM spaces WHERE id = ?1",
            params![&input.spaceId],
            |r| r.get(0),
        )?;
        if spaceExists == 0 {
            return Err(WorkError::notFound("目标分区不存在"));
        }

        let id = format!("doc_{}", Uuid::new_v4().simple());
        let now = nowIsoUtc();
        let author = input
            .authorId
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("localOwner")
            .to_owned();
        let meta = input.meta.unwrap_or_else(|| json!({}));
        let metaJson = serde_json::to_string(&meta)?;
        let contentJsonStr = input
            .contentJson
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;

        tx.execute(
            "INSERT INTO documents (id, spaceId, parentId, docType, title, contentMd, contentJson, revision, metaJson, updatedBy, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, ?9, ?10)",
            params![
                &id,
                &input.spaceId,
                &input.parentId,
                &input.docType,
                title,
                &input.contentMd,
                &contentJsonStr,
                &metaJson,
                &author,
                &now,
            ],
        )?;
        upsertDocFts(&tx, &id, &input.spaceId, &input.docType, title, &input.contentMd, &meta)?;
        insertRevision(&tx, &id, 1, title, &input.contentMd, "初始创建", &author, &now)?;
        tx.commit()?;
        self.getDoc(&id)
    }

    pub fn updateDoc(&self, docId: &str, input: UpdateDocInput) -> WorkResult<DocumentRecord> {
        let mut conn = self.conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = Self::readDocFromConn(&tx, docId)?;
        if current.revision != input.expectedRevision {
            return Err(docConflictError(&current));
        }

        let nextTitle = input
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&current.title)
            .to_owned();
        let nextMd = input.contentMd.unwrap_or_else(|| current.contentMd.clone());
        let nextContentJson = if input.contentJson.is_some() {
            input.contentJson
        } else {
            current.contentJson.clone()
        };
        let nextMeta = input.meta.unwrap_or_else(|| current.meta.clone());
        let metaJson = serde_json::to_string(&nextMeta)?;
        let contentJsonStr = nextContentJson
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let now = nowIsoUtc();
        let author = input
            .authorId
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("localOwner")
            .to_owned();

        let affected = tx.execute(
            "UPDATE documents SET title = ?1, contentMd = ?2, contentJson = ?3, metaJson = ?4, revision = revision + 1, updatedBy = ?5, updatedAt = ?6 WHERE id = ?7 AND revision = ?8 AND deletedAt IS NULL",
            params![
                &nextTitle,
                &nextMd,
                &contentJsonStr,
                &metaJson,
                &author,
                &now,
                docId,
                input.expectedRevision,
            ],
        )?;
        if affected == 0 {
            let latest = Self::readDocFromConn(&tx, docId)?;
            return Err(docConflictError(&latest));
        }
        let nextRev = input.expectedRevision + 1;
        upsertDocFts(
            &tx,
            docId,
            &current.spaceId,
            &current.docType,
            &nextTitle,
            &nextMd,
            &nextMeta,
        )?;
        let summary = input
            .changeSummary
            .as_deref()
            .unwrap_or("更新文档")
            .to_owned();
        insertRevision(&tx, docId, nextRev, &nextTitle, &nextMd, &summary, &author, &now)?;
        tx.commit()?;
        self.getDoc(docId)
    }

    pub fn deleteDoc(&self, docId: &str, expectedRevision: i64) -> WorkResult<()> {
        let mut conn = self.conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = Self::readDocFromConn(&tx, docId)?;
        if current.revision != expectedRevision {
            return Err(docConflictError(&current));
        }
        let now = nowIsoUtc();
        let affected = tx.execute(
            "UPDATE documents SET deletedAt = ?1, revision = revision + 1, updatedAt = ?1 WHERE id = ?2 AND revision = ?3 AND deletedAt IS NULL",
            params![&now, docId, expectedRevision],
        )?;
        if affected == 0 {
            let latest = Self::readDocFromConn(&tx, docId)?;
            return Err(docConflictError(&latest));
        }
        tx.execute("DELETE FROM documentsFts WHERE docId = ?1", params![docId])?;
        tx.commit()?;
        Ok(())
    }

    pub fn listDocRevisions(&self, docId: &str) -> WorkResult<Vec<DocRevisionRecord>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, docId, revision, title, contentMd, changeSummary, authorId, createdAt FROM docRevisions WHERE docId = ?1 ORDER BY revision DESC LIMIT 100",
        )?;
        let rows = stmt.query_map(params![docId], |r| {
            Ok(DocRevisionRecord {
                id: r.get(0)?,
                docId: r.get(1)?,
                revision: r.get(2)?,
                title: r.get(3)?,
                contentMd: r.get(4)?,
                changeSummary: r.get(5)?,
                authorId: r.get(6)?,
                createdAt: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn restoreDocRevision(
        &self,
        docId: &str,
        targetRevision: i64,
        expectedRevision: i64,
        authorId: Option<&str>,
    ) -> WorkResult<DocumentRecord> {
        let (title, contentMd) = {
            let conn = self.conn()?;
            conn.query_row(
                "SELECT title, contentMd FROM docRevisions WHERE docId = ?1 AND revision = ?2",
                params![docId, targetRevision],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
            .ok_or_else(|| WorkError::notFound("指定的历史版本快照不存在"))?
        };
        self.updateDoc(
            docId,
            UpdateDocInput {
                expectedRevision,
                title: Some(title),
                contentMd: Some(contentMd),
                contentJson: None,
                meta: None,
                changeSummary: Some(format!("从历史版本 r{targetRevision} 恢复")),
                authorId: authorId.map(str::to_owned),
            },
        )
    }

    pub fn acquireDocLock(
        &self,
        docId: &str,
        holderId: &str,
        holderName: &str,
        ttlSeconds: i64,
    ) -> WorkResult<DocLockRecord> {
        let conn = self.conn()?;
        let now = Utc::now();
        let acquiredAt = now.to_rfc3339_opts(SecondsFormat::Millis, true);
        let expiresAt = (now + chrono::Duration::seconds(ttlSeconds.clamp(10, 300)))
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        conn.execute(
            "INSERT INTO docLocks (docId, holderId, holderName, acquiredAt, expiresAt) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(docId) DO UPDATE SET holderId = excluded.holderId, holderName = excluded.holderName, acquiredAt = excluded.acquiredAt, expiresAt = excluded.expiresAt",
            params![docId, holderId, holderName, &acquiredAt, &expiresAt],
        )?;
        Ok(DocLockRecord {
            docId: docId.to_owned(),
            holderId: holderId.to_owned(),
            holderName: holderName.to_owned(),
            acquiredAt,
            expiresAt,
        })
    }

    pub fn releaseDocLock(&self, docId: &str, holderId: &str) -> WorkResult<()> {
        let conn = self.conn()?;
        conn.execute(
            "DELETE FROM docLocks WHERE docId = ?1 AND holderId = ?2",
            params![docId, holderId],
        )?;
        Ok(())
    }

    pub fn search(
        &self,
        query: &str,
        spaceId: Option<&str>,
        docType: Option<&str>,
        limit: usize,
    ) -> WorkResult<Vec<SearchHit>> {
        let cappedLimit = limit.clamp(1, 50) as i64;
        let conn = self.conn()?;
        let mut hits = Vec::new();
        if let Some(matchQuery) = buildFtsMatchQuery(query) {
            let mut sql = String::from(
                "SELECT d.id, d.spaceId, d.docType, d.title, d.contentMd, d.revision, d.updatedAt, bm25(documentsFts) AS score
                 FROM documentsFts
                 JOIN documents d ON d.id = documentsFts.docId
                 WHERE documentsFts MATCH ?1 AND d.deletedAt IS NULL",
            );
            let mut paramsVec: Vec<String> = vec![matchQuery];
            if let Some(sid) = spaceId.filter(|s| !s.is_empty()) {
                sql.push_str(&format!(" AND d.spaceId = ?{}", paramsVec.len() + 1));
                paramsVec.push(sid.to_owned());
            }
            if let Some(dt) = docType.filter(|s| !s.is_empty()) {
                sql.push_str(&format!(" AND d.docType = ?{}", paramsVec.len() + 1));
                paramsVec.push(dt.to_owned());
            }
            sql.push_str(&format!(" ORDER BY score ASC LIMIT {cappedLimit}"));

            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(paramsVec.iter()), |r| {
                let md: String = r.get(4)?;
                let snippet: String = md.chars().take(240).collect();
                let rawBm25: f64 = r.get(7)?;
                Ok(SearchHit {
                    kind: "document".to_owned(),
                    id: r.get(0)?,
                    spaceId: r.get(1)?,
                    docType: Some(r.get(2)?),
                    title: r.get(3)?,
                    snippet,
                    revision: r.get(5)?,
                    updatedAt: r.get(6)?,
                    score: -rawBm25,
                })
            })?;
            for row in rows {
                hits.push(row?);
            }
        }
        Ok(hits)
    }

    pub fn kbSearch(
        &self,
        query: Option<&str>,
        service: Option<&str>,
        environment: Option<&str>,
        tag: Option<&str>,
        limit: usize,
    ) -> WorkResult<Vec<DocumentRecord>> {
        let mut docs = if let Some(q) = query.filter(|s| !s.trim().is_empty()) {
            let hits = self.search(q, None, Some("runbook"), limit.saturating_mul(2).max(20))?;
            let mut list = Vec::with_capacity(hits.len());
            for hit in hits {
                if let Ok(doc) = self.getDoc(&hit.id) {
                    list.push(doc);
                }
            }
            list
        } else {
            self.listDocs(None, Some("runbook"))?
        };

        docs.retain(|doc| {
            if let Some(svc) = service.filter(|s| !s.trim().is_empty()) {
                let val = doc.meta.get("service").and_then(Value::as_str).unwrap_or("");
                if !val.eq_ignore_ascii_case(svc.trim()) {
                    return false;
                }
            }
            if let Some(env) = environment.filter(|s| !s.trim().is_empty()) {
                let val = doc
                    .meta
                    .get("environment")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !val.eq_ignore_ascii_case(env.trim()) {
                    return false;
                }
            }
            if let Some(t) = tag.filter(|s| !s.trim().is_empty()) {
                let needle = t.trim();
                let hasTag = doc
                    .meta
                    .get("tags")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .any(|item| item.eq_ignore_ascii_case(needle))
                    });
                if !hasTag {
                    return false;
                }
            }
            true
        });
        docs.truncate(limit.clamp(1, 50));
        Ok(docs)
    }

    pub fn kbListProposals(
        &self,
        spaceId: Option<&str>,
        status: Option<&str>,
    ) -> WorkResult<Vec<KbProposalRecord>> {
        let conn = self.conn()?;
        let mut sql = String::from(
            "SELECT id, spaceId, targetDocId, baseRevision, proposedTitle, proposedMd, metaJson, sourceKind, sourceDetail, secretScanFlagsJson, status, submittedBy, reviewedBy, reviewNote, createdAt, reviewedAt FROM kbProposals WHERE 1=1",
        );
        let mut args: Vec<String> = Vec::new();
        if let Some(sid) = spaceId.filter(|s| !s.is_empty()) {
            sql.push_str(&format!(" AND spaceId = ?{}", args.len() + 1));
            args.push(sid.to_owned());
        }
        if let Some(st) = status.filter(|s| !s.is_empty()) {
            sql.push_str(&format!(" AND status = ?{}", args.len() + 1));
            args.push(st.to_owned());
        }
        sql.push_str(" ORDER BY createdAt DESC LIMIT 200");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), mapProposalRow)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn kbPropose(&self, input: KbProposeInput) -> WorkResult<KbProposalRecord> {
        let title = input.proposedTitle.trim();
        if title.is_empty() || title.encode_utf16().count() > 240 {
            return Err(WorkError::bad("知识库提案标题不能为空且不超过 240 字符"));
        }
        if !matches!(
            input.sourceKind.as_str(),
            "codaBot" | "localMcp" | "remoteMcp" | "manual"
        ) {
            return Err(WorkError::bad("不支持的提案来源类型"));
        }
        let conn = self.conn()?;
        if let Some(ref targetId) = input.targetDocId {
            let doc = Self::readDocFromConn(&conn, targetId)?;
            if let Some(baseRev) = input.baseRevision
                && doc.revision != baseRev
            {
                return Err(docConflictError(&doc));
            }
        }
        let scanInput = format!("{title}\n{}", input.proposedMd);
        let flags = scanSecrets(&scanInput);
        let flagsJson = serde_json::to_string(&flags)?;
        let meta = input.meta.unwrap_or_else(|| json!({}));
        let metaJson = serde_json::to_string(&meta)?;
        let id = format!("kbp_{}", Uuid::new_v4().simple());
        let now = nowIsoUtc();
        let submittedBy = input
            .submittedBy
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("localOwner")
            .to_owned();
        let sourceDetail = input.sourceDetail.unwrap_or_default();

        conn.execute(
            "INSERT INTO kbProposals (id, spaceId, targetDocId, baseRevision, proposedTitle, proposedMd, metaJson, sourceKind, sourceDetail, secretScanFlagsJson, status, submittedBy, createdAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'pending', ?11, ?12)",
            params![
                &id,
                &input.spaceId,
                &input.targetDocId,
                &input.baseRevision,
                title,
                &input.proposedMd,
                &metaJson,
                &input.sourceKind,
                &sourceDetail,
                &flagsJson,
                &submittedBy,
                &now,
            ],
        )?;

        Ok(KbProposalRecord {
            id,
            spaceId: input.spaceId,
            targetDocId: input.targetDocId,
            baseRevision: input.baseRevision,
            proposedTitle: title.to_owned(),
            proposedMd: input.proposedMd,
            meta,
            sourceKind: input.sourceKind,
            sourceDetail,
            secretScanFlags: flags,
            status: "pending".to_owned(),
            submittedBy,
            reviewedBy: None,
            reviewNote: None,
            createdAt: now,
            reviewedAt: None,
        })
    }

    pub fn kbReview(
        &self,
        proposalId: &str,
        input: KbReviewInput,
    ) -> WorkResult<(KbProposalRecord, Option<DocumentRecord>)> {
        if !matches!(input.action.as_str(), "approve" | "reject") {
            return Err(WorkError::bad("审核动作仅支持 approve 或 reject"));
        }
        let mut conn = self.conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let proposal = tx
            .query_row(
                "SELECT id, spaceId, targetDocId, baseRevision, proposedTitle, proposedMd, metaJson, sourceKind, sourceDetail, secretScanFlagsJson, status, submittedBy, reviewedBy, reviewNote, createdAt, reviewedAt FROM kbProposals WHERE id = ?1",
                params![proposalId],
                mapProposalRow,
            )
            .optional()?
            .ok_or_else(|| WorkError::notFound("找不到目标知识库提案"))?;
        if proposal.status != "pending" {
            return Err(WorkError::conflict("ALREADY_REVIEWED", "该提案已审核完成"));
        }

        let now = nowIsoUtc();
        let reviewer = input
            .reviewerId
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("localOwner")
            .to_owned();

        if input.action == "reject" {
            tx.execute(
                "UPDATE kbProposals SET status = 'rejected', reviewedBy = ?1, reviewNote = ?2, reviewedAt = ?3 WHERE id = ?4",
                params![&reviewer, &input.reviewNote, &now, proposalId],
            )?;
            let updated = tx.query_row(
                "SELECT id, spaceId, targetDocId, baseRevision, proposedTitle, proposedMd, metaJson, sourceKind, sourceDetail, secretScanFlagsJson, status, submittedBy, reviewedBy, reviewNote, createdAt, reviewedAt FROM kbProposals WHERE id = ?1",
                params![proposalId],
                mapProposalRow,
            )?;
            tx.commit()?;
            return Ok((updated, None));
        }

        let finalTitle = input
            .editedTitle
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&proposal.proposedTitle)
            .to_owned();
        let finalMd = input
            .editedMd
            .unwrap_or_else(|| proposal.proposedMd.clone());
        let finalMeta = input.editedMeta.unwrap_or_else(|| proposal.meta.clone());
        let finalFlags = scanSecrets(&format!("{finalTitle}\n{finalMd}"));
        if hasHighSeveritySecretFlags(&finalFlags) && !input.confirmHighRiskSecrets {
            return Err(WorkError::conflictWithData(
                "HIGH_RISK_SECRETS_CONFIRM_REQUIRED",
                "检测到高危敏感凭据命中项，请脱敏编辑或进行二次确认后再发布",
                json!({ "secretScanFlags": finalFlags }),
            ));
        }
        let finalFlagsJson = serde_json::to_string(&finalFlags)?;
        let finalMetaJson = serde_json::to_string(&finalMeta)?;

        let publishedDocId = if let Some(ref targetDocId) = proposal.targetDocId {
            let current = Self::readDocFromConn(&tx, targetDocId)?;
            if let Some(baseRev) = proposal.baseRevision
                && current.revision != baseRev
            {
                return Err(docConflictError(&current));
            }
            let affected = tx.execute(
                "UPDATE documents SET title = ?1, contentMd = ?2, metaJson = ?3, revision = revision + 1, updatedBy = ?4, updatedAt = ?5 WHERE id = ?6 AND revision = ?7 AND deletedAt IS NULL",
                params![
                    &finalTitle,
                    &finalMd,
                    &finalMetaJson,
                    &reviewer,
                    &now,
                    targetDocId,
                    current.revision,
                ],
            )?;
            if affected == 0 {
                let latest = Self::readDocFromConn(&tx, targetDocId)?;
                return Err(docConflictError(&latest));
            }
            upsertDocFts(
                &tx,
                targetDocId,
                &current.spaceId,
                &current.docType,
                &finalTitle,
                &finalMd,
                &finalMeta,
            )?;
            insertRevision(
                &tx,
                targetDocId,
                current.revision + 1,
                &finalTitle,
                &finalMd,
                "审核发布运维知识库修订",
                &reviewer,
                &now,
            )?;
            targetDocId.clone()
        } else {
            let newDocId = format!("doc_{}", Uuid::new_v4().simple());
            tx.execute(
                "INSERT INTO documents (id, spaceId, parentId, docType, title, contentMd, revision, metaJson, updatedBy, updatedAt) VALUES (?1, ?2, NULL, 'runbook', ?3, ?4, 1, ?5, ?6, ?7)",
                params![
                    &newDocId,
                    &proposal.spaceId,
                    &finalTitle,
                    &finalMd,
                    &finalMetaJson,
                    &reviewer,
                    &now,
                ],
            )?;
            upsertDocFts(
                &tx,
                &newDocId,
                &proposal.spaceId,
                "runbook",
                &finalTitle,
                &finalMd,
                &finalMeta,
            )?;
            insertRevision(
                &tx,
                &newDocId,
                1,
                &finalTitle,
                &finalMd,
                "审核发布运维知识库词条",
                &reviewer,
                &now,
            )?;
            newDocId
        };

        tx.execute(
            "UPDATE kbProposals SET targetDocId = ?1, proposedTitle = ?2, proposedMd = ?3, metaJson = ?4, secretScanFlagsJson = ?5, status = 'approved', reviewedBy = ?6, reviewNote = ?7, reviewedAt = ?8 WHERE id = ?9",
            params![
                &publishedDocId,
                &finalTitle,
                &finalMd,
                &finalMetaJson,
                &finalFlagsJson,
                &reviewer,
                &input.reviewNote,
                &now,
                proposalId,
            ],
        )?;
        let updatedProposal = tx.query_row(
            "SELECT id, spaceId, targetDocId, baseRevision, proposedTitle, proposedMd, metaJson, sourceKind, sourceDetail, secretScanFlagsJson, status, submittedBy, reviewedBy, reviewNote, createdAt, reviewedAt FROM kbProposals WHERE id = ?1",
            params![proposalId],
            mapProposalRow,
        )?;
        let doc = Self::readDocFromConn(&tx, &publishedDocId)?;
        tx.commit()?;
        Ok((updatedProposal, Some(doc)))
    }

    pub fn listTodos(
        &self,
        spaceId: Option<&str>,
        status: Option<&str>,
        assigneeId: Option<&str>,
        tag: Option<&str>,
    ) -> WorkResult<Vec<TodoRecord>> {
        let conn = self.conn()?;
        let mut sql = String::from(
            "SELECT id, spaceId, title, bodyMd, status, priority, assigneeId, tagsJson, dueAt, linkedDocId, revision, sortOrder, updatedAt FROM todos WHERE 1=1",
        );
        let mut args: Vec<String> = Vec::new();
        if let Some(sid) = spaceId.filter(|s| !s.is_empty()) {
            sql.push_str(&format!(" AND spaceId = ?{}", args.len() + 1));
            args.push(sid.to_owned());
        }
        if let Some(st) = status.filter(|s| !s.is_empty()) {
            sql.push_str(&format!(" AND status = ?{}", args.len() + 1));
            args.push(st.to_owned());
        }
        if let Some(aid) = assigneeId.filter(|s| !s.is_empty()) {
            sql.push_str(&format!(" AND assigneeId = ?{}", args.len() + 1));
            args.push(aid.to_owned());
        }
        sql.push_str(" ORDER BY sortOrder ASC, updatedAt DESC");
        let mut stmt = conn.prepare(&sql)?;
        let mut items: Vec<TodoRecord> = stmt
            .query_map(rusqlite::params_from_iter(args.iter()), mapTodoRow)?
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(t) = tag.filter(|s| !s.trim().is_empty()) {
            let needle = t.trim();
            items.retain(|todo| todo.tags.iter().any(|x| x.eq_ignore_ascii_case(needle)));
        }
        Ok(items)
    }

    pub fn createTodo(&self, input: CreateTodoInput) -> WorkResult<TodoRecord> {
        let title = input.title.trim();
        if title.is_empty() || title.encode_utf16().count() > 240 {
            return Err(WorkError::bad("TODO 标题不能为空且不超过 240 字符"));
        }
        let status = input.status.as_deref().unwrap_or("todo");
        let priority = input.priority.as_deref().unwrap_or("medium");
        if !matches!(status, "todo" | "doing" | "done" | "archived") {
            return Err(WorkError::bad("不支持的 TODO 状态"));
        }
        if !matches!(priority, "low" | "medium" | "high" | "urgent") {
            return Err(WorkError::bad("不支持的 TODO 优先级"));
        }
        let conn = self.conn()?;
        let id = format!("todo_{}", Uuid::new_v4().simple());
        let now = nowIsoUtc();
        let tags = input.tags.unwrap_or_default();
        let tagsJson = serde_json::to_string(&tags)?;
        let bodyMd = input.bodyMd.unwrap_or_default();
        let sortOrder = input.sortOrder.unwrap_or(0);
        conn.execute(
            "INSERT INTO todos (id, spaceId, title, bodyMd, status, priority, assigneeId, tagsJson, dueAt, linkedDocId, revision, sortOrder, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 1, ?11, ?12)",
            params![
                &id,
                &input.spaceId,
                title,
                &bodyMd,
                status,
                priority,
                &input.assigneeId,
                &tagsJson,
                &input.dueAt,
                &input.linkedDocId,
                sortOrder,
                &now,
            ],
        )?;
        conn.query_row(
            "SELECT id, spaceId, title, bodyMd, status, priority, assigneeId, tagsJson, dueAt, linkedDocId, revision, sortOrder, updatedAt FROM todos WHERE id = ?1",
            params![&id],
            mapTodoRow,
        )
        .map_err(Into::into)
    }

    pub fn updateTodo(&self, todoId: &str, input: UpdateTodoInput) -> WorkResult<TodoRecord> {
        let mut conn = self.conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = tx
            .query_row(
                "SELECT id, spaceId, title, bodyMd, status, priority, assigneeId, tagsJson, dueAt, linkedDocId, revision, sortOrder, updatedAt FROM todos WHERE id = ?1",
                params![todoId],
                mapTodoRow,
            )
            .optional()?
            .ok_or_else(|| WorkError::notFound("找不到目标 TODO"))?;
        if current.revision != input.expectedRevision {
            return Err(todoConflictError(&current));
        }

        let nextTitle = input
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&current.title)
            .to_owned();
        let nextBody = input.bodyMd.unwrap_or_else(|| current.bodyMd.clone());
        let nextStatus = input.status.unwrap_or_else(|| current.status.clone());
        let nextPriority = input.priority.unwrap_or_else(|| current.priority.clone());
        if !matches!(nextStatus.as_str(), "todo" | "doing" | "done" | "archived") {
            return Err(WorkError::bad("不支持的 TODO 状态"));
        }
        if !matches!(
            nextPriority.as_str(),
            "low" | "medium" | "high" | "urgent"
        ) {
            return Err(WorkError::bad("不支持的 TODO 优先级"));
        }
        let nextAssignee = input.assigneeId.unwrap_or(current.assigneeId.clone());
        let nextTags = input.tags.unwrap_or_else(|| current.tags.clone());
        let nextTagsJson = serde_json::to_string(&nextTags)?;
        let nextDueAt = input.dueAt.unwrap_or(current.dueAt.clone());
        let nextLinkedDoc = input.linkedDocId.unwrap_or(current.linkedDocId.clone());
        let nextSortOrder = input.sortOrder.unwrap_or(current.sortOrder);
        let now = nowIsoUtc();

        let affected = tx.execute(
            "UPDATE todos SET title = ?1, bodyMd = ?2, status = ?3, priority = ?4, assigneeId = ?5, tagsJson = ?6, dueAt = ?7, linkedDocId = ?8, sortOrder = ?9, revision = revision + 1, updatedAt = ?10 WHERE id = ?11 AND revision = ?12",
            params![
                &nextTitle,
                &nextBody,
                &nextStatus,
                &nextPriority,
                &nextAssignee,
                &nextTagsJson,
                &nextDueAt,
                &nextLinkedDoc,
                nextSortOrder,
                &now,
                todoId,
                input.expectedRevision,
            ],
        )?;
        if affected == 0 {
            let latest = tx.query_row(
                "SELECT id, spaceId, title, bodyMd, status, priority, assigneeId, tagsJson, dueAt, linkedDocId, revision, sortOrder, updatedAt FROM todos WHERE id = ?1",
                params![todoId],
                mapTodoRow,
            )?;
            return Err(todoConflictError(&latest));
        }
        let updated = tx.query_row(
            "SELECT id, spaceId, title, bodyMd, status, priority, assigneeId, tagsJson, dueAt, linkedDocId, revision, sortOrder, updatedAt FROM todos WHERE id = ?1",
            params![todoId],
            mapTodoRow,
        )?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn deleteTodo(&self, todoId: &str, expectedRevision: i64) -> WorkResult<()> {
        let conn = self.conn()?;
        let current = conn
            .query_row(
                "SELECT id, spaceId, title, bodyMd, status, priority, assigneeId, tagsJson, dueAt, linkedDocId, revision, sortOrder, updatedAt FROM todos WHERE id = ?1",
                params![todoId],
                mapTodoRow,
            )
            .optional()?
            .ok_or_else(|| WorkError::notFound("找不到目标 TODO"))?;
        if current.revision != expectedRevision {
            return Err(todoConflictError(&current));
        }
        let affected = conn.execute(
            "DELETE FROM todos WHERE id = ?1 AND revision = ?2",
            params![todoId, expectedRevision],
        )?;
        if affected == 0 {
            return Err(WorkError::conflict("VERSION_CONFLICT", "TODO 版本冲突"));
        }
        Ok(())
    }

    pub fn listSurveys(&self, spaceId: Option<&str>) -> WorkResult<Vec<SurveyRecord>> {
        let conn = self.conn()?;
        let mut sql = String::from(
            "SELECT id, spaceId, title, introMd, schemaJson, publicSlug, isOpen, startsAt, endsAt, limitPerIp, privacyNotice, allowAttachment, maxFileBytes, linkedReportDocId, revision FROM surveys",
        );
        let mut args: Vec<String> = Vec::new();
        if let Some(sid) = spaceId.filter(|s| !s.is_empty()) {
            sql.push_str(" WHERE spaceId = ?1");
            args.push(sid.to_owned());
        }
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), mapSurveyRow)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn getSurvey(&self, surveyId: &str) -> WorkResult<SurveyRecord> {
        let conn = self.conn()?;
        conn.query_row(
            "SELECT id, spaceId, title, introMd, schemaJson, publicSlug, isOpen, startsAt, endsAt, limitPerIp, privacyNotice, allowAttachment, maxFileBytes, linkedReportDocId, revision FROM surveys WHERE id = ?1",
            params![surveyId],
            mapSurveyRow,
        )
        .optional()?
        .ok_or_else(|| WorkError::notFound("找不到目标调研表"))
    }

    pub fn createSurvey(&self, input: CreateSurveyInput) -> WorkResult<SurveyRecord> {
        let title = input.title.trim();
        if title.is_empty() || title.encode_utf16().count() > 240 {
            return Err(WorkError::bad("调研表标题不能为空"));
        }
        if !input.schema.is_array() {
            return Err(WorkError::bad("调研表字段 schema 必须是数组"));
        }
        let conn = self.conn()?;
        let id = format!("srv_{}", Uuid::new_v4().simple());
        let schemaJson = serde_json::to_string(&input.schema)?;
        conn.execute(
            "INSERT INTO surveys (id, spaceId, title, introMd, schemaJson, isOpen, startsAt, endsAt, limitPerIp, privacyNotice, allowAttachment, maxFileBytes, revision) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 1)",
            params![
                &id,
                &input.spaceId,
                title,
                input.introMd.as_deref().unwrap_or(""),
                &schemaJson,
                if input.isOpen.unwrap_or(true) { 1 } else { 0 },
                &input.startsAt,
                &input.endsAt,
                input.limitPerIp.unwrap_or(0),
                input.privacyNotice.as_deref().unwrap_or("本调研仅用于团队内部产品与运维改进"),
                if input.allowAttachment.unwrap_or(false) { 1 } else { 0 },
                input.maxFileBytes.unwrap_or(10 * 1024 * 1024),
            ],
        )?;
        self.getSurvey(&id)
    }

    pub fn updateSurvey(&self, surveyId: &str, input: UpdateSurveyInput) -> WorkResult<SurveyRecord> {
        let mut conn = self.conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = tx
            .query_row(
                "SELECT id, spaceId, title, introMd, schemaJson, publicSlug, isOpen, startsAt, endsAt, limitPerIp, privacyNotice, allowAttachment, maxFileBytes, linkedReportDocId, revision FROM surveys WHERE id = ?1",
                params![surveyId],
                mapSurveyRow,
            )
            .optional()?
            .ok_or_else(|| WorkError::notFound("找不到目标调研表"))?;
        if current.revision != input.expectedRevision {
            return Err(WorkError::conflictWithData(
                "VERSION_CONFLICT",
                "调研表版本冲突",
                serde_json::to_value(&current)?,
            ));
        }
        let nextTitle = input
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&current.title)
            .to_owned();
        let nextIntro = input.introMd.unwrap_or(current.introMd);
        let nextSchema = input.schema.unwrap_or(current.schema);
        let nextSchemaJson = serde_json::to_string(&nextSchema)?;
        let nextIsOpen = input.isOpen.unwrap_or(current.isOpen);
        let nextStarts = input.startsAt.unwrap_or(current.startsAt);
        let nextEnds = input.endsAt.unwrap_or(current.endsAt);
        let nextLimit = input.limitPerIp.unwrap_or(current.limitPerIp);
        let nextNotice = input.privacyNotice.unwrap_or(current.privacyNotice);
        let nextAllowAtt = input.allowAttachment.unwrap_or(current.allowAttachment);
        let nextMaxBytes = input.maxFileBytes.unwrap_or(current.maxFileBytes);
        let nextReportDoc = input.linkedReportDocId.unwrap_or(current.linkedReportDocId);

        let affected = tx.execute(
            "UPDATE surveys SET title = ?1, introMd = ?2, schemaJson = ?3, isOpen = ?4, startsAt = ?5, endsAt = ?6, limitPerIp = ?7, privacyNotice = ?8, allowAttachment = ?9, maxFileBytes = ?10, linkedReportDocId = ?11, revision = revision + 1 WHERE id = ?12 AND revision = ?13",
            params![
                &nextTitle,
                &nextIntro,
                &nextSchemaJson,
                if nextIsOpen { 1 } else { 0 },
                &nextStarts,
                &nextEnds,
                nextLimit,
                &nextNotice,
                if nextAllowAtt { 1 } else { 0 },
                nextMaxBytes,
                &nextReportDoc,
                surveyId,
                input.expectedRevision,
            ],
        )?;
        if affected == 0 {
            return Err(WorkError::conflict("VERSION_CONFLICT", "调研表版本冲突"));
        }
        tx.commit()?;
        self.getSurvey(surveyId)
    }

    pub fn listSurveyResponses(
        &self,
        surveyId: &str,
        limit: usize,
        offset: usize,
    ) -> WorkResult<Vec<SurveyResponseRecord>> {
        let conn = self.conn()?;
        let capped = limit.clamp(1, 500) as i64;
        let mut stmt = conn.prepare(
            "SELECT id, surveyId, answersJson, submitterIp, submitterIpHash, submitterCountry, userAgent, submittedAt FROM surveyResponses WHERE surveyId = ?1 ORDER BY submittedAt DESC LIMIT ?2 OFFSET ?3",
        )?;
        let rows = stmt.query_map(params![surveyId, capped, offset as i64], mapSurveyResponseRow)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn importSurveyCsv(&self, surveyId: &str, csvText: &str) -> WorkResult<usize> {
        let _ = self.getSurvey(surveyId)?;
        let rows = parseCsvRows(csvText);
        if rows.len() < 2 {
            return Err(WorkError::bad("CSV 至少需要包含表头与一行数据"));
        }
        let headers = &rows[0];
        let mut conn = self.conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut imported = 0usize;
        let now = nowIsoUtc();
        for row in rows.iter().skip(1) {
            if row.iter().all(|c| c.trim().is_empty()) {
                continue;
            }
            let mut answers = Map::new();
            let mut submittedAt = now.clone();
            for (idx, colName) in headers.iter().enumerate() {
                let key = colName.trim();
                if key.is_empty() {
                    continue;
                }
                let val = row.get(idx).map(String::as_str).unwrap_or("").trim();
                if key == "submittedAt" && !val.is_empty() {
                    submittedAt = val.to_owned();
                    continue;
                }
                if matches!(key, "id" | "submitterIp" | "submitterIpHash" | "submitterCountry") {
                    continue;
                }
                answers.insert(key.to_owned(), Value::String(val.to_owned()));
            }
            let id = format!("sr_{}", Uuid::new_v4().simple());
            let answersJson = serde_json::to_string(&Value::Object(answers))?;
            tx.execute(
                "INSERT INTO surveyResponses (id, surveyId, answersJson, submittedAt) VALUES (?1, ?2, ?3, ?4)",
                params![&id, surveyId, &answersJson, &submittedAt],
            )?;
            imported += 1;
        }
        tx.commit()?;
        Ok(imported)
    }

    pub fn exportSurveyCsv(
        &self,
        surveyId: &str,
        ipMode: SurveyIpExportMode,
    ) -> WorkResult<String> {
        let survey = self.getSurvey(surveyId)?;
        let responses = self.listSurveyResponses(surveyId, 5000, 0)?;

        let mut fieldKeys: Vec<String> = Vec::new();
        if let Some(arr) = survey.schema.as_array() {
            for field in arr {
                if let Some(k) = field
                    .get("id")
                    .or_else(|| field.get("key"))
                    .or_else(|| field.get("name"))
                    .and_then(Value::as_str)
                {
                    fieldKeys.push(k.to_owned());
                }
            }
        }
        for resp in &responses {
            if let Some(obj) = resp.answers.as_object() {
                for k in obj.keys() {
                    if !fieldKeys.contains(k) {
                        fieldKeys.push(k.clone());
                    }
                }
            }
        }

        let mut headerCols = vec!["id".to_owned(), "submittedAt".to_owned()];
        match ipMode {
            SurveyIpExportMode::Raw => {
                headerCols.push("submitterIp".to_owned());
                headerCols.push("submitterCountry".to_owned());
            }
            SurveyIpExportMode::Hash => {
                headerCols.push("submitterIpHash".to_owned());
                headerCols.push("submitterCountry".to_owned());
            }
            SurveyIpExportMode::None => {}
        }
        headerCols.extend(fieldKeys.iter().cloned());

        let mut out = String::new();
        out.push_str(&formatCsvRow(&headerCols));
        for resp in responses {
            let mut cols = vec![resp.id, resp.submittedAt];
            match ipMode {
                SurveyIpExportMode::Raw => {
                    cols.push(resp.submitterIp.unwrap_or_default());
                    cols.push(resp.submitterCountry.unwrap_or_default());
                }
                SurveyIpExportMode::Hash => {
                    cols.push(resp.submitterIpHash.unwrap_or_default());
                    cols.push(resp.submitterCountry.unwrap_or_default());
                }
                SurveyIpExportMode::None => {}
            }
            for k in &fieldKeys {
                let cell = resp
                    .answers
                    .get(k)
                    .map(valueToCellText)
                    .unwrap_or_default();
                cols.push(cell);
            }
            out.push_str(&formatCsvRow(&cols));
        }
        Ok(out)
    }

    pub fn getSurveySummary(&self, surveyId: &str) -> WorkResult<SurveySummary> {
        let survey = self.getSurvey(surveyId)?;
        let responses = self.listSurveyResponses(surveyId, 500, 0)?;
        let mut counts: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
        let mut samples = Vec::new();
        for resp in &responses {
            if samples.len() < 30 {
                samples.push(json!({
                    "id": resp.id,
                    "submittedAt": resp.submittedAt,
                    "answers": resp.answers,
                }));
            }
            if let Some(obj) = resp.answers.as_object() {
                for (k, v) in obj {
                    let entry = counts.entry(k.clone()).or_default();
                    let label = valueToCellText(v);
                    if !label.is_empty() {
                        *entry.entry(label).or_insert(0) += 1;
                    }
                }
            }
        }
        Ok(SurveySummary {
            survey,
            totalResponses: responses.len(),
            fieldStats: serde_json::to_value(counts)?,
            sampleAnswers: samples,
        })
    }

    pub fn saveAttachment(
        &self,
        ownerType: &str,
        ownerId: &str,
        fileName: &str,
        mime: &str,
        bytes: &[u8],
        createdBy: Option<&str>,
    ) -> WorkResult<AttachmentRecord> {
        if !matches!(ownerType, "doc" | "todo" | "surveyResponse") {
            return Err(WorkError::bad("不支持的附件归属类型"));
        }
        if bytes.len() > maxAttachmentBytes {
            return Err(WorkError::tooLarge("附件体积超过 64 MiB 安全上限"));
        }
        let cleanName = Path::new(fileName)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("attachment.bin")
            .to_owned();
        let ext = Path::new(&cleanName)
            .extension()
            .and_then(|s| s.to_str())
            .filter(|e| !e.is_empty() && e.len() <= 12 && e.bytes().all(|b| b.is_ascii_alphanumeric()))
            .unwrap_or("bin");
        let id = format!("att_{}", Uuid::new_v4().simple());
        let storageKey = format!("assets/{id}.{ext}");
        writeAtomicViaQueue(&self.root, &storageKey, bytes)?;

        let sha = sha256Hex(bytes);
        let now = nowIsoUtc();
        let creator = createdBy.unwrap_or("localOwner").to_owned();
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO attachments (id, ownerType, ownerId, fileName, mime, sizeBytes, sha256, storageKey, createdBy, createdAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                &id,
                ownerType,
                ownerId,
                &cleanName,
                mime,
                bytes.len() as i64,
                &sha,
                &storageKey,
                &creator,
                &now,
            ],
        )?;
        Ok(AttachmentRecord {
            id,
            ownerType: ownerType.to_owned(),
            ownerId: ownerId.to_owned(),
            fileName: cleanName,
            mime: mime.to_owned(),
            sizeBytes: bytes.len() as i64,
            sha256: sha,
            storageKey,
            createdBy: creator,
            createdAt: now,
        })
    }

    pub fn readAttachment(&self, attachmentId: &str) -> WorkResult<(AttachmentRecord, Vec<u8>)> {
        let conn = self.conn()?;
        let rec = conn
            .query_row(
                "SELECT id, ownerType, ownerId, fileName, mime, sizeBytes, sha256, storageKey, createdBy, createdAt FROM attachments WHERE id = ?1",
                params![attachmentId],
                |r| {
                    Ok(AttachmentRecord {
                        id: r.get(0)?,
                        ownerType: r.get(1)?,
                        ownerId: r.get(2)?,
                        fileName: r.get(3)?,
                        mime: r.get(4)?,
                        sizeBytes: r.get(5)?,
                        sha256: r.get(6)?,
                        storageKey: r.get(7)?,
                        createdBy: r.get(8)?,
                        createdAt: r.get(9)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| WorkError::notFound("找不到目标附件"))?;
        let bytes = readViaQueue(&self.root, &rec.storageKey, maxAttachmentBytes)?;
        Ok((rec, bytes))
    }

    pub fn exportSnapshot(&self) -> WorkResult<WorkspaceExportSnapshot> {
        let conn = self.conn()?;
        let spaces = self.listSpaces()?;
        let documents = self.listDocs(None, None)?;

        let mut revStmt = conn.prepare(
            "SELECT id, docId, revision, title, contentMd, changeSummary, authorId, createdAt FROM docRevisions ORDER BY createdAt ASC",
        )?;
        let docRevisions = revStmt
            .query_map([], |r| {
                Ok(DocRevisionRecord {
                    id: r.get(0)?,
                    docId: r.get(1)?,
                    revision: r.get(2)?,
                    title: r.get(3)?,
                    contentMd: r.get(4)?,
                    changeSummary: r.get(5)?,
                    authorId: r.get(6)?,
                    createdAt: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let kbProposals = self.kbListProposals(None, None)?;
        let todos = self.listTodos(None, None, None, None)?;
        let surveys = self.listSurveys(None)?;

        let mut respStmt = conn.prepare(
            "SELECT id, surveyId, answersJson, submitterIp, submitterIpHash, submitterCountry, userAgent, submittedAt FROM surveyResponses ORDER BY submittedAt ASC",
        )?;
        let surveyResponses = respStmt
            .query_map([], mapSurveyResponseRow)?
            .collect::<Result<Vec<_>, _>>()?;

        let mut attStmt = conn.prepare(
            "SELECT id, ownerType, ownerId, fileName, mime, sizeBytes, sha256, storageKey, createdBy, createdAt FROM attachments ORDER BY createdAt ASC",
        )?;
        let attachments = attStmt
            .query_map([], |r| {
                Ok(AttachmentRecord {
                    id: r.get(0)?,
                    ownerType: r.get(1)?,
                    ownerId: r.get(2)?,
                    fileName: r.get(3)?,
                    mime: r.get(4)?,
                    sizeBytes: r.get(5)?,
                    sha256: r.get(6)?,
                    storageKey: r.get(7)?,
                    createdBy: r.get(8)?,
                    createdAt: r.get(9)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(WorkspaceExportSnapshot {
            schemaVersion: workspaceSchemaVersion,
            workspaceId: self.manifest.workspaceId.clone(),
            name: self.manifest.name.clone(),
            exportedAt: nowIsoUtc(),
            spaces,
            documents,
            docRevisions,
            kbProposals,
            todos,
            surveys,
            surveyResponses,
            attachments,
        })
    }

    pub fn importSnapshot(
        &self,
        snapshot: &WorkspaceExportSnapshot,
        assetPayloads: &HashMap<String, Vec<u8>>,
    ) -> WorkResult<()> {
        for att in &snapshot.attachments {
            if let Some(bytes) = assetPayloads.get(&att.storageKey) {
                if bytes.len() > maxAttachmentBytes {
                    return Err(WorkError::tooLarge("导入附件超过 64 MiB 上限"));
                }
                writeAtomicViaQueue(&self.root, &att.storageKey, bytes)?;
            }
        }
        let mut conn = self.conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for s in &snapshot.spaces {
            tx.execute(
                "INSERT OR REPLACE INTO spaces (id, name, kind, description, sortOrder, createdAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![&s.id, &s.name, &s.kind, &s.description, s.sortOrder, &s.createdAt],
            )?;
        }
        for d in &snapshot.documents {
            let metaJson = serde_json::to_string(&d.meta)?;
            let contentJsonStr = d
                .contentJson
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?;
            let publicConfigStr = d
                .publicConfig
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?;
            tx.execute(
                "INSERT OR REPLACE INTO documents (id, spaceId, parentId, docType, title, contentMd, contentJson, revision, metaJson, publicSlug, publicConfigJson, updatedBy, updatedAt, deletedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    &d.id,
                    &d.spaceId,
                    &d.parentId,
                    &d.docType,
                    &d.title,
                    &d.contentMd,
                    &contentJsonStr,
                    d.revision,
                    &metaJson,
                    &d.publicSlug,
                    &publicConfigStr,
                    &d.updatedBy,
                    &d.updatedAt,
                    &d.deletedAt,
                ],
            )?;
            if d.deletedAt.is_none() {
                upsertDocFts(&tx, &d.id, &d.spaceId, &d.docType, &d.title, &d.contentMd, &d.meta)?;
            }
        }
        for r in &snapshot.docRevisions {
            tx.execute(
                "INSERT OR REPLACE INTO docRevisions (id, docId, revision, title, contentMd, changeSummary, authorId, createdAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![&r.id, &r.docId, r.revision, &r.title, &r.contentMd, &r.changeSummary, &r.authorId, &r.createdAt],
            )?;
        }
        for k in &snapshot.kbProposals {
            let metaJson = serde_json::to_string(&k.meta)?;
            let flagsJson = serde_json::to_string(&k.secretScanFlags)?;
            tx.execute(
                "INSERT OR REPLACE INTO kbProposals (id, spaceId, targetDocId, baseRevision, proposedTitle, proposedMd, metaJson, sourceKind, sourceDetail, secretScanFlagsJson, status, submittedBy, reviewedBy, reviewNote, createdAt, reviewedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                params![
                    &k.id,
                    &k.spaceId,
                    &k.targetDocId,
                    &k.baseRevision,
                    &k.proposedTitle,
                    &k.proposedMd,
                    &metaJson,
                    &k.sourceKind,
                    &k.sourceDetail,
                    &flagsJson,
                    &k.status,
                    &k.submittedBy,
                    &k.reviewedBy,
                    &k.reviewNote,
                    &k.createdAt,
                    &k.reviewedAt,
                ],
            )?;
        }
        for t in &snapshot.todos {
            let tagsJson = serde_json::to_string(&t.tags)?;
            tx.execute(
                "INSERT OR REPLACE INTO todos (id, spaceId, title, bodyMd, status, priority, assigneeId, tagsJson, dueAt, linkedDocId, revision, sortOrder, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    &t.id,
                    &t.spaceId,
                    &t.title,
                    &t.bodyMd,
                    &t.status,
                    &t.priority,
                    &t.assigneeId,
                    &tagsJson,
                    &t.dueAt,
                    &t.linkedDocId,
                    t.revision,
                    t.sortOrder,
                    &t.updatedAt,
                ],
            )?;
        }
        for sv in &snapshot.surveys {
            let schemaJson = serde_json::to_string(&sv.schema)?;
            tx.execute(
                "INSERT OR REPLACE INTO surveys (id, spaceId, title, introMd, schemaJson, publicSlug, isOpen, startsAt, endsAt, limitPerIp, privacyNotice, allowAttachment, maxFileBytes, linkedReportDocId, revision) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                params![
                    &sv.id,
                    &sv.spaceId,
                    &sv.title,
                    &sv.introMd,
                    &schemaJson,
                    &sv.publicSlug,
                    if sv.isOpen { 1 } else { 0 },
                    &sv.startsAt,
                    &sv.endsAt,
                    sv.limitPerIp,
                    &sv.privacyNotice,
                    if sv.allowAttachment { 1 } else { 0 },
                    sv.maxFileBytes,
                    &sv.linkedReportDocId,
                    sv.revision,
                ],
            )?;
        }
        for sr in &snapshot.surveyResponses {
            let answersJson = serde_json::to_string(&sr.answers)?;
            tx.execute(
                "INSERT OR REPLACE INTO surveyResponses (id, surveyId, answersJson, submitterIp, submitterIpHash, submitterCountry, userAgent, submittedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    &sr.id,
                    &sr.surveyId,
                    &answersJson,
                    &sr.submitterIp,
                    &sr.submitterIpHash,
                    &sr.submitterCountry,
                    &sr.userAgent,
                    &sr.submittedAt,
                ],
            )?;
        }
        for a in &snapshot.attachments {
            tx.execute(
                "INSERT OR REPLACE INTO attachments (id, ownerType, ownerId, fileName, mime, sizeBytes, sha256, storageKey, createdBy, createdAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    &a.id,
                    &a.ownerType,
                    &a.ownerId,
                    &a.fileName,
                    &a.mime,
                    a.sizeBytes,
                    &a.sha256,
                    &a.storageKey,
                    &a.createdBy,
                    &a.createdAt,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

pub fn docConflictError(current: &DocumentRecord) -> WorkError {
    WorkError::conflictWithData(
        "VERSION_CONFLICT",
        format!(
            "文档已被 {} 修改为版本 r{}，请合并或选择覆盖策略",
            current.updatedBy, current.revision
        ),
        json!({
            "currentRevision": current.revision,
            "updatedBy": current.updatedBy,
            "updatedAt": current.updatedAt,
            "title": current.title,
            "contentMd": current.contentMd,
            "contentJson": current.contentJson,
            "meta": current.meta,
        }),
    )
}

pub fn todoConflictError(current: &TodoRecord) -> WorkError {
    WorkError::conflictWithData(
        "VERSION_CONFLICT",
        format!("TODO 已被更新为版本 r{}，请刷新后重试", current.revision),
        json!({
            "currentRevision": current.revision,
            "updatedAt": current.updatedAt,
            "todo": current,
        }),
    )
}

fn upsertDocFts(
    conn: &Connection,
    docId: &str,
    spaceId: &str,
    docType: &str,
    title: &str,
    contentMd: &str,
    meta: &Value,
) -> WorkResult<()> {
    conn.execute("DELETE FROM documentsFts WHERE docId = ?1", params![docId])?;
    let metaText = extractMetaText(meta);
    conn.execute(
        "INSERT INTO documentsFts (docId, spaceId, docType, title, contentMd, metaText) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            docId,
            spaceId,
            docType,
            tokenizeForFts(title),
            tokenizeForFts(contentMd),
            tokenizeForFts(&metaText),
        ],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn insertRevision(
    conn: &Connection,
    docId: &str,
    revision: i64,
    title: &str,
    contentMd: &str,
    changeSummary: &str,
    authorId: &str,
    createdAt: &str,
) -> WorkResult<()> {
    let id = format!("rev_{}", Uuid::new_v4().simple());
    conn.execute(
        "INSERT INTO docRevisions (id, docId, revision, title, contentMd, changeSummary, authorId, createdAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![id, docId, revision, title, contentMd, changeSummary, authorId, createdAt],
    )?;
    Ok(())
}

fn mapDocumentRow(r: &rusqlite::Row<'_>) -> rusqlite::Result<DocumentRecord> {
    let contentJsonRaw: Option<String> = r.get(6)?;
    let metaJsonRaw: String = r.get(8)?;
    let publicConfigRaw: Option<String> = r.get(10)?;
    Ok(DocumentRecord {
        id: r.get(0)?,
        spaceId: r.get(1)?,
        parentId: r.get(2)?,
        docType: r.get(3)?,
        title: r.get(4)?,
        contentMd: r.get(5)?,
        contentJson: contentJsonRaw.and_then(|s| serde_json::from_str(&s).ok()),
        revision: r.get(7)?,
        meta: serde_json::from_str(&metaJsonRaw).unwrap_or_else(|_| json!({})),
        publicSlug: r.get(9)?,
        publicConfig: publicConfigRaw.and_then(|s| serde_json::from_str(&s).ok()),
        updatedBy: r.get(11)?,
        updatedAt: r.get(12)?,
        deletedAt: r.get(13)?,
    })
}

fn mapProposalRow(r: &rusqlite::Row<'_>) -> rusqlite::Result<KbProposalRecord> {
    let metaRaw: String = r.get(6)?;
    let flagsRaw: String = r.get(9)?;
    Ok(KbProposalRecord {
        id: r.get(0)?,
        spaceId: r.get(1)?,
        targetDocId: r.get(2)?,
        baseRevision: r.get(3)?,
        proposedTitle: r.get(4)?,
        proposedMd: r.get(5)?,
        meta: serde_json::from_str(&metaRaw).unwrap_or_else(|_| json!({})),
        sourceKind: r.get(7)?,
        sourceDetail: r.get(8)?,
        secretScanFlags: serde_json::from_str(&flagsRaw).unwrap_or_default(),
        status: r.get(10)?,
        submittedBy: r.get(11)?,
        reviewedBy: r.get(12)?,
        reviewNote: r.get(13)?,
        createdAt: r.get(14)?,
        reviewedAt: r.get(15)?,
    })
}

fn mapTodoRow(r: &rusqlite::Row<'_>) -> rusqlite::Result<TodoRecord> {
    let tagsRaw: String = r.get(7)?;
    Ok(TodoRecord {
        id: r.get(0)?,
        spaceId: r.get(1)?,
        title: r.get(2)?,
        bodyMd: r.get(3)?,
        status: r.get(4)?,
        priority: r.get(5)?,
        assigneeId: r.get(6)?,
        tags: serde_json::from_str(&tagsRaw).unwrap_or_default(),
        dueAt: r.get(8)?,
        linkedDocId: r.get(9)?,
        revision: r.get(10)?,
        sortOrder: r.get(11)?,
        updatedAt: r.get(12)?,
    })
}

fn mapSurveyRow(r: &rusqlite::Row<'_>) -> rusqlite::Result<SurveyRecord> {
    let schemaRaw: String = r.get(4)?;
    let isOpenInt: i64 = r.get(6)?;
    let allowAttInt: i64 = r.get(11)?;
    Ok(SurveyRecord {
        id: r.get(0)?,
        spaceId: r.get(1)?,
        title: r.get(2)?,
        introMd: r.get(3)?,
        schema: serde_json::from_str(&schemaRaw).unwrap_or_else(|_| json!([])),
        publicSlug: r.get(5)?,
        isOpen: isOpenInt != 0,
        startsAt: r.get(7)?,
        endsAt: r.get(8)?,
        limitPerIp: r.get(9)?,
        privacyNotice: r.get(10)?,
        allowAttachment: allowAttInt != 0,
        maxFileBytes: r.get(12)?,
        linkedReportDocId: r.get(13)?,
        revision: r.get(14)?,
    })
}

fn mapSurveyResponseRow(r: &rusqlite::Row<'_>) -> rusqlite::Result<SurveyResponseRecord> {
    let answersRaw: String = r.get(2)?;
    Ok(SurveyResponseRecord {
        id: r.get(0)?,
        surveyId: r.get(1)?,
        answers: serde_json::from_str(&answersRaw).unwrap_or_else(|_| json!({})),
        submitterIp: r.get(3)?,
        submitterIpHash: r.get(4)?,
        submitterCountry: r.get(5)?,
        userAgent: r.get(6)?,
        submittedAt: r.get(7)?,
    })
}

fn valueToCellText(val: &Value) -> String {
    match val {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr
            .iter()
            .map(valueToCellText)
            .collect::<Vec<_>>()
            .join("; "),
        Value::Object(_) => serde_json::to_string(val).unwrap_or_default(),
    }
}

fn formatCsvRow(cols: &[String]) -> String {
    let mut line = String::new();
    for (idx, col) in cols.iter().enumerate() {
        if idx > 0 {
            line.push(',');
        }
        if col.contains([',', '"', '\n', '\r']) {
            line.push('"');
            line.push_str(&col.replace('"', "\"\""));
            line.push('"');
        } else {
            line.push_str(col);
        }
    }
    line.push('\n');
    line
}

fn parseCsvRows(input: &str) -> Vec<Vec<String>> {
    let clean = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut inQuotes = false;
    let mut chars = clean.chars().peekable();

    while let Some(c) = chars.next() {
        if inQuotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    inQuotes = false;
                }
            } else {
                cell.push(c);
            }
        } else {
            match c {
                '"' if cell.is_empty() => inQuotes = true,
                ',' => {
                    row.push(std::mem::take(&mut cell));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    row.push(std::mem::take(&mut cell));
                    rows.push(std::mem::take(&mut row));
                }
                '\n' => {
                    row.push(std::mem::take(&mut cell));
                    rows.push(std::mem::take(&mut row));
                }
                other => cell.push(other),
            }
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}
