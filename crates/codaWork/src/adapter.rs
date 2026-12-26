use crate::{
    archive::{exportWorkspaceZip, importWorkspaceZip},
    error::{WorkError, WorkResult},
    fts::{buildFtsMatchQuery, extractMetaText, tokenizeForFts},
    localStore::{
        CreateDocInput, CreateSurveyInput, CreateTodoInput, KbProposeInput, KbReviewInput,
        LocalWorkspaceStore, UpdateDocInput, UpdateSurveyInput, UpdateTodoInput, UpsertSpaceInput,
        UpsertSurveyInput, UpsertTodoInput, listLocalRegistry, nowEpochMs,
        requireAbsoluteDataRoot, unregisterLocalWorkspace,
    },
    remoteClient::RemoteWorkspaceClient,
    schema::applySchema,
    types::{
        AgentTokenRecord, AttachmentRecord, DocLockRecord, DocRevisionRecord, DocumentRecord,
        InviteRecord, KbProposalRecord, MemberRecord, SearchHit, SpaceRecord, SurveyDeleteResult,
        SurveyIpExportMode, SurveyRecord, SurveyResponseRecord, SurveySummary, TodoRecord,
        WorkspaceMode, WorkspaceOverview, WorkspaceRole, WorkspaceSummary,
    },
    vaultStore::{SaveRemoteWorkspaceInput, VaultWorkspaceRecord, WorkspaceVaultStore},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct WorkspaceAdapter {
    dataRoot: PathBuf,
    vault: WorkspaceVaultStore,
    remote: RemoteWorkspaceClient,
}

enum WorkspaceTarget {
    Local(LocalWorkspaceStore),
    Remote(VaultWorkspaceRecord),
}

fn isNetworkOfflineError(err: &WorkError) -> bool {
    matches!(err.status, 502..=504)
}

fn offlineWriteBlockedError() -> WorkError {
    WorkError::unavailable("当前在线空间无法连接 Worker，已自动降级为离线只读缓存模式；网络恢复后才可执行写入")
}

fn insertOpt<T: serde::Serialize>(
    body: &mut serde_json::Map<String, Value>,
    key: &str,
    val: Option<T>,
) {
    if let Some(v) = val
        && let Ok(jv) = serde_json::to_value(v)
        && !jv.is_null()
    {
        body.insert(key.to_owned(), jv);
    }
}

fn insertTriState<T: serde::Serialize>(
    body: &mut serde_json::Map<String, Value>,
    key: &str,
    val: Option<Option<T>>,
) {
    match val {
        None => {}
        Some(None) => {
            body.insert(key.to_owned(), Value::Null);
        }
        Some(Some(v)) => {
            if let Ok(jv) = serde_json::to_value(v) {
                body.insert(key.to_owned(), jv);
            }
        }
    }
}

impl WorkspaceAdapter {
    pub fn new(dataRoot: PathBuf, vaultProfile: impl Into<String>) -> WorkResult<Self> {
        let root = requireAbsoluteDataRoot(&dataRoot)?;
        let vault = WorkspaceVaultStore::new(root.clone(), vaultProfile)?;
        let remote = RemoteWorkspaceClient::new()?;
        Ok(Self {
            dataRoot: root,
            vault,
            remote,
        })
    }

    pub fn dataRoot(&self) -> &Path {
        &self.dataRoot
    }

    pub fn vault(&self) -> &WorkspaceVaultStore {
        &self.vault
    }

    pub fn remoteClient(&self) -> &RemoteWorkspaceClient {
        &self.remote
    }

    fn resolveTarget(&self, workspaceId: &str) -> WorkResult<WorkspaceTarget> {
        if let Some(remoteRec) = self.vault.getRemoteWorkspace(workspaceId)? {
            return Ok(WorkspaceTarget::Remote(remoteRec));
        }
        let local = LocalWorkspaceStore::openById(&self.dataRoot, workspaceId)?;
        Ok(WorkspaceTarget::Local(local))
    }

    fn cacheDbPath(&self, workspaceId: &str) -> WorkResult<PathBuf> {
        if workspaceId.is_empty()
            || workspaceId.contains(['/', '\\', '\0'])
            || workspaceId == "."
            || workspaceId == ".."
        {
            return Err(WorkError::bad("workspaceId 格式无效"));
        }
        let rawDir = self
            .dataRoot
            .join("workspaceCache")
            .join(workspaceId);
        let resolvedDir = coda_core::path::canonicalizePath(&rawDir).unwrap_or_else(|_| {
            coda_core::path::canonicalizePath(&self.dataRoot)
                .unwrap_or_else(|_| self.dataRoot.clone())
                .join("workspaceCache")
                .join(workspaceId)
        });
        Ok(resolvedDir.join("cache.db"))
    }

    fn hasOfflineCache(&self, workspaceId: &str) -> bool {
        self.cacheDbPath(workspaceId)
            .is_ok_and(|p| fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()))
    }

    fn openCacheConn(&self, workspaceId: &str) -> WorkResult<Option<Connection>> {
        let dbPath = self.cacheDbPath(workspaceId)?;
        match fs::symlink_metadata(&dbPath) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(WorkError::forbidden("拒绝访问符号链接离线缓存库"));
                }
                if !meta.is_file() {
                    return Ok(None);
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let conn = Connection::open_with_flags(&dbPath, flags)?;
        Ok(Some(conn))
    }

    pub async fn syncOfflineCache(
        &self,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<WorkspaceSummary> {
        let rec = self
            .vault
            .getRemoteWorkspace(workspaceId)?
            .ok_or_else(|| WorkError::bad("仅在线协作空间支持同步离线只读缓存"))?;
        let snapshot = self
            .remote
            .exportSnapshot(&self.vault, workspaceId, cancel)
            .await?;

        let rawCacheDir = self.dataRoot.join("workspaceCache").join(workspaceId);
        fs::create_dir_all(&rawCacheDir)?;
        let dbPath = self.cacheDbPath(workspaceId)?;
        if let Ok(meta) = fs::symlink_metadata(&dbPath) {
            if meta.file_type().is_symlink() {
                return Err(WorkError::forbidden("拒绝写入符号链接离线缓存库"));
            }
            let _ = fs::remove_file(&dbPath);
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let mut conn = Connection::open_with_flags(&dbPath, flags)?;
        #[cfg(target_os = "linux")]
        {
            let journalPragma = if coda_core::linuxEnv::isNetworkOrFuseFs(&dbPath) {
                "PRAGMA journal_mode = DELETE;"
            } else {
                "PRAGMA journal_mode = WAL;"
            };
            conn.execute_batch(&format!(
                "
                {journalPragma}
                PRAGMA synchronous = NORMAL;
                PRAGMA busy_timeout = 5000;
                "
            ))?;
        }
        #[cfg(not(target_os = "linux"))]
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA busy_timeout = 5000;
            ",
        )?;
        applySchema(&conn)?;

        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('workspaceId', ?1), ('cachedAt', ?2)",
            params![workspaceId, nowEpochMs().to_string()],
        )?;
        for s in &snapshot.spaces {
            tx.execute(
                "INSERT INTO spaces (id, name, kind, description, sortOrder, createdAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![&s.id, &s.name, &s.kind, &s.description, s.sortOrder, s.createdAt],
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
            let createdAt = if d.createdAt > 0 { d.createdAt } else { d.updatedAt };
            tx.execute(
                "INSERT INTO documents (id, spaceId, parentId, docType, title, contentMd, contentJson, revision, metaJson, publicSlug, publicConfigJson, updatedBy, createdAt, updatedAt, deletedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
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
                    createdAt,
                    d.updatedAt,
                    d.deletedAt,
                ],
            )?;
            if d.deletedAt.is_none() {
                let metaText = extractMetaText(&d.meta);
                tx.execute(
                    "INSERT INTO documentsFts (docId, spaceId, docType, title, contentMd, metaText) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        &d.id,
                        &d.spaceId,
                        &d.docType,
                        tokenizeForFts(&d.title),
                        tokenizeForFts(&d.contentMd),
                        tokenizeForFts(&metaText),
                    ],
                )?;
            }
        }
        for t in &snapshot.todos {
            let tagsJson = serde_json::to_string(&t.tags)?;
            let createdAt = if t.createdAt > 0 { t.createdAt } else { t.updatedAt };
            tx.execute(
                "INSERT INTO todos (id, spaceId, title, bodyMd, status, priority, assigneeId, assigneeName, tagsJson, dueAt, linkedDocId, revision, sortOrder, updatedBy, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                params![
                    &t.id,
                    &t.spaceId,
                    &t.title,
                    &t.bodyMd,
                    &t.status,
                    &t.priority,
                    &t.assigneeId,
                    &t.assigneeName,
                    &tagsJson,
                    t.dueAt,
                    &t.linkedDocId,
                    t.revision,
                    t.sortOrder,
                    &t.updatedBy,
                    createdAt,
                    t.updatedAt,
                ],
            )?;
        }
        for sv in &snapshot.surveys {
            let introJson = serde_json::to_string(&sv.introJson)?;
            let schemaJson = serde_json::to_string(&sv.fields)?;
            let now = nowEpochMs();
            let createdAt = if sv.createdAt > 0 { sv.createdAt } else { now };
            let updatedAt = if sv.updatedAt > 0 { sv.updatedAt } else { now };
            tx.execute(
                "INSERT INTO surveys (id, spaceId, title, introMd, introJson, schemaJson, publicSlug, isOpen, startsAt, endsAt, limitPerIp, privacyNotice, allowAttachment, maxFileBytes, turnstileSiteKey, linkedReportDocId, revision, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
                params![
                    &sv.id,
                    &sv.spaceId,
                    &sv.title,
                    &sv.introMd,
                    &introJson,
                    &schemaJson,
                    &sv.publicSlug,
                    if sv.isOpen { 1 } else { 0 },
                    sv.startsAt,
                    sv.endsAt,
                    sv.limitPerIp,
                    &sv.privacyNotice,
                    if sv.allowAttachment { 1 } else { 0 },
                    sv.maxFileBytes,
                    &sv.turnstileSiteKey,
                    &sv.linkedReportDocId,
                    sv.revision,
                    createdAt,
                    updatedAt,
                ],
            )?;
        }
        tx.commit()?;

        Ok(WorkspaceSummary {
            workspaceId: rec.workspaceId,
            name: rec.name,
            mode: WorkspaceMode::Online,
            role: rec.role,
            localDirectory: None,
            workerOrigin: Some(rec.workerOrigin),
            r2Enabled: rec.r2Enabled,
            pendingKbCount: snapshot
                .kbProposals
                .iter()
                .filter(|p| p.status == "pending")
                .count(),
            todoOpenCount: snapshot
                .todos
                .iter()
                .filter(|t| matches!(t.status.as_str(), "todo" | "doing"))
                .count(),
            docCount: snapshot
                .documents
                .iter()
                .filter(|d| d.deletedAt.is_none())
                .count(),
            surveyCount: snapshot.surveys.len(),
            offlineCacheReady: true,
            offlineReadOnly: false,
            createdAt: rec.createdAt,
            updatedAt: nowEpochMs(),
        })
    }

    pub async fn listWorkspaces(&self, cancel: &CancellationToken) -> WorkResult<Vec<WorkspaceSummary>> {
        let mut out = Vec::new();
        for reg in listLocalRegistry(&self.dataRoot)? {
            if let Ok(store) = LocalWorkspaceStore::open(&self.dataRoot, Path::new(&reg.directory))
                && let Ok(summary) = store.summary()
            {
                out.push(summary);
            }
        }
        for remoteRec in self.vault.listRemoteWorkspaces()? {
            let hasCache = self.hasOfflineCache(&remoteRec.workspaceId);
            match self
                .remote
                .getOverview(&self.vault, &remoteRec.workspaceId, cancel)
                .await
            {
                Ok(mut overview) => {
                    overview.workspace.offlineCacheReady = hasCache;
                    overview.workspace.offlineReadOnly = false;
                    out.push(overview.workspace);
                }
                Err(err) if isNetworkOfflineError(&err) && hasCache => {
                    if let Ok(summary) = self.cachedSummary(&remoteRec) {
                        out.push(summary);
                    }
                }
                Err(_) => {
                    out.push(WorkspaceSummary {
                        workspaceId: remoteRec.workspaceId,
                        name: remoteRec.name,
                        mode: WorkspaceMode::Online,
                        role: remoteRec.role,
                        localDirectory: None,
                        workerOrigin: Some(remoteRec.workerOrigin),
                        r2Enabled: remoteRec.r2Enabled,
                        pendingKbCount: 0,
                        todoOpenCount: 0,
                        docCount: 0,
                        surveyCount: 0,
                        offlineCacheReady: hasCache,
                        offlineReadOnly: hasCache,
                        createdAt: remoteRec.createdAt,
                        updatedAt: remoteRec.updatedAt,
                    });
                }
            }
        }
        Ok(out)
    }

    fn cachedSummary(&self, rec: &VaultWorkspaceRecord) -> WorkResult<WorkspaceSummary> {
        let conn = self
            .openCacheConn(&rec.workspaceId)?
            .ok_or_else(|| WorkError::notFound("缺少离线缓存"))?;
        let docCount: i64 = conn.query_row(
            "SELECT COUNT(*) FROM documents WHERE deletedAt IS NULL",
            [],
            |r| r.get(0),
        )?;
        let todoOpenCount: i64 = conn.query_row(
            "SELECT COUNT(*) FROM todos WHERE status IN ('todo', 'doing')",
            [],
            |r| r.get(0),
        )?;
        let surveyCount: i64 = conn.query_row("SELECT COUNT(*) FROM surveys", [], |r| r.get(0))?;
        Ok(WorkspaceSummary {
            workspaceId: rec.workspaceId.clone(),
            name: rec.name.clone(),
            mode: WorkspaceMode::Online,
            role: rec.role,
            localDirectory: None,
            workerOrigin: Some(rec.workerOrigin.clone()),
            r2Enabled: rec.r2Enabled,
            pendingKbCount: 0,
            todoOpenCount: todoOpenCount.max(0) as usize,
            docCount: docCount.max(0) as usize,
            surveyCount: surveyCount.max(0) as usize,
            offlineCacheReady: true,
            offlineReadOnly: true,
            createdAt: rec.createdAt,
            updatedAt: rec.updatedAt,
        })
    }

    pub fn createLocalWorkspace(&self, directory: &Path, name: &str) -> WorkResult<WorkspaceSummary> {
        LocalWorkspaceStore::init(&self.dataRoot, directory, name)?.summary()
    }

    pub fn openLocalWorkspace(&self, directory: &Path) -> WorkResult<WorkspaceSummary> {
        LocalWorkspaceStore::open(&self.dataRoot, directory)?.summary()
    }

    pub async fn connectRemoteByInvite(
        &self,
        workerOrigin: &str,
        inviteCode: Zeroizing<String>,
        displayName: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<WorkspaceSummary> {
        if inviteCode.trim().eq_ignore_ascii_case("[REDACTED]") {
            return Err(WorkError::bad("邀请码不能为脱敏占位符 [REDACTED]"));
        }
        let redeemed = self
            .remote
            .redeemInvite(workerOrigin, inviteCode, displayName, cancel)
            .await?;
        let rec = self.vault.saveRemoteWorkspace(
            SaveRemoteWorkspaceInput {
                workspaceId: redeemed.workspaceId.clone(),
                name: redeemed.name.clone(),
                workerOrigin: workerOrigin.to_owned(),
                role: redeemed.role,
                r2Enabled: redeemed.r2Enabled,
            },
            redeemed.memberToken,
        )?;
        Ok(WorkspaceSummary {
            workspaceId: rec.workspaceId,
            name: rec.name,
            mode: WorkspaceMode::Online,
            role: rec.role,
            localDirectory: None,
            workerOrigin: Some(rec.workerOrigin),
            r2Enabled: rec.r2Enabled,
            pendingKbCount: 0,
            todoOpenCount: 0,
            docCount: 0,
            surveyCount: 0,
            offlineCacheReady: false,
            offlineReadOnly: false,
            createdAt: rec.createdAt,
            updatedAt: rec.updatedAt,
        })
    }

    pub async fn connectRemoteByToken(
        &self,
        workerOrigin: &str,
        memberToken: Zeroizing<String>,
        cancel: &CancellationToken,
    ) -> WorkResult<WorkspaceSummary> {
        if memberToken.trim().eq_ignore_ascii_case("[REDACTED]") {
            return Err(WorkError::bad("成员访问令牌不能为脱敏占位符 [REDACTED]"));
        }
        let info = self
            .remote
            .inspectOverviewWithToken(workerOrigin, &memberToken, cancel)
            .await?;
        let rec = self.vault.saveRemoteWorkspace(
            SaveRemoteWorkspaceInput {
                workspaceId: info.workspaceId.clone(),
                name: info.name.clone(),
                workerOrigin: workerOrigin.to_owned(),
                role: info.role,
                r2Enabled: info.r2Enabled,
            },
            memberToken,
        )?;
        match self.getOverview(&rec.workspaceId, cancel).await {
            Ok(overview) => Ok(overview.workspace),
            Err(_) => Ok(WorkspaceSummary {
                workspaceId: rec.workspaceId,
                name: rec.name,
                mode: WorkspaceMode::Online,
                role: rec.role,
                localDirectory: None,
                workerOrigin: Some(rec.workerOrigin),
                r2Enabled: rec.r2Enabled,
                pendingKbCount: 0,
                todoOpenCount: 0,
                docCount: 0,
                surveyCount: 0,
                offlineCacheReady: false,
                offlineReadOnly: false,
                createdAt: rec.createdAt,
                updatedAt: rec.updatedAt,
            }),
        }
    }

    pub async fn bootstrapAndSaveRemote(
        &self,
        workerOrigin: &str,
        adminSecret: Zeroizing<String>,
        workspaceName: &str,
        ownerDisplayName: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<WorkspaceSummary> {
        self.bootstrapAndSaveRemoteWithRotate(
            workerOrigin,
            adminSecret,
            workspaceName,
            ownerDisplayName,
            false,
            cancel,
        )
        .await
    }

    pub async fn bootstrapAndSaveRemoteWithRotate(
        &self,
        workerOrigin: &str,
        adminSecret: Zeroizing<String>,
        workspaceName: &str,
        ownerDisplayName: &str,
        rotateOwnerToken: bool,
        cancel: &CancellationToken,
    ) -> WorkResult<WorkspaceSummary> {
        if adminSecret.trim().eq_ignore_ascii_case("[REDACTED]") {
            return Err(WorkError::bad("ADMIN_SECRET 不能为脱敏占位符 [REDACTED]"));
        }
        let boot = self
            .remote
            .bootstrapWorker(
                workerOrigin,
                adminSecret,
                workspaceName,
                ownerDisplayName,
                rotateOwnerToken,
                cancel,
            )
            .await?;
        let rec = self.vault.saveRemoteWorkspace(
            SaveRemoteWorkspaceInput {
                workspaceId: boot.workspaceId.clone(),
                name: boot.name.clone(),
                workerOrigin: workerOrigin.to_owned(),
                role: boot.role,
                r2Enabled: boot.r2Enabled,
            },
            boot.ownerToken,
        )?;
        Ok(WorkspaceSummary {
            workspaceId: rec.workspaceId,
            name: rec.name,
            mode: WorkspaceMode::Online,
            role: rec.role,
            localDirectory: None,
            workerOrigin: Some(rec.workerOrigin),
            r2Enabled: rec.r2Enabled,
            pendingKbCount: 0,
            todoOpenCount: 0,
            docCount: 0,
            surveyCount: 0,
            offlineCacheReady: false,
            offlineReadOnly: false,
            createdAt: rec.createdAt,
            updatedAt: rec.updatedAt,
        })
    }

    pub async fn switchRemoteWorkerOrigin(
        &self,
        workspaceId: &str,
        newOrigin: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<WorkspaceSummary> {
        let health = self.remote.checkHealth(newOrigin, cancel).await?;
        if !health.ok {
            return Err(WorkError::unavailable("目标域名 /api/health 未返回就绪状态"));
        }
        let rec = self.vault.updateWorkerOrigin(workspaceId, newOrigin)?;
        let _ = self
            .vault
            .updateMetadata(workspaceId, None, None, Some(health.r2Enabled));
        self.getOverview(workspaceId, cancel)
            .await
            .map(|o| o.workspace)
            .or_else(|_| {
                Ok(WorkspaceSummary {
                    workspaceId: rec.workspaceId,
                    name: rec.name,
                    mode: WorkspaceMode::Online,
                    role: rec.role,
                    localDirectory: None,
                    workerOrigin: Some(rec.workerOrigin),
                    r2Enabled: health.r2Enabled,
                    pendingKbCount: 0,
                    todoOpenCount: 0,
                    docCount: 0,
                    surveyCount: 0,
                    offlineCacheReady: self.hasOfflineCache(workspaceId),
                    offlineReadOnly: false,
                    createdAt: rec.createdAt,
                    updatedAt: rec.updatedAt,
                })
            })
    }

    pub fn removeWorkspace(&self, workspaceId: &str) -> WorkResult<bool> {
        if self.vault.getRemoteWorkspace(workspaceId)?.is_some() {
            let removed = self.vault.removeRemoteWorkspace(workspaceId)?;
            if let Ok(cachePath) = self.cacheDbPath(workspaceId)
                && let Some(dir) = cachePath.parent()
            {
                let _ = fs::remove_dir_all(dir);
            }
            return Ok(removed);
        }
        unregisterLocalWorkspace(&self.dataRoot, workspaceId)
    }

    pub async fn getOverview(
        &self,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<WorkspaceOverview> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => Ok(WorkspaceOverview {
                workspace: local.summary()?,
                spaces: local.listSpaces()?,
                offlineReadOnly: false,
            }),
            WorkspaceTarget::Remote(rec) => {
                match self.remote.getOverview(&self.vault, workspaceId, cancel).await {
                    Ok(mut overview) => {
                        overview.workspace.offlineCacheReady = self.hasOfflineCache(workspaceId);
                        overview.workspace.offlineReadOnly = false;
                        overview.offlineReadOnly = false;
                        Ok(overview)
                    }
                    Err(err) if isNetworkOfflineError(&err) => {
                        let Some(conn) = self.openCacheConn(workspaceId)? else {
                            return Err(err);
                        };
                        let spaces = readSpacesFromConn(&conn)?;
                        let summary = self.cachedSummary(&rec)?;
                        Ok(WorkspaceOverview {
                            workspace: summary,
                            spaces,
                            offlineReadOnly: true,
                        })
                    }
                    Err(err) => Err(err),
                }
            }
        }
    }

    pub async fn listSpaces(
        &self,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<SpaceRecord>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.listSpaces(),
            WorkspaceTarget::Remote(_) => {
                match self.remote.listSpaces(&self.vault, workspaceId, cancel).await {
                    Ok(v) => Ok(v),
                    Err(err) if isNetworkOfflineError(&err) => {
                        let Some(conn) = self.openCacheConn(workspaceId)? else {
                            return Err(err);
                        };
                        readSpacesFromConn(&conn)
                    }
                    Err(err) => Err(err),
                }
            }
        }
    }

    pub async fn upsertSpace(
        &self,
        workspaceId: &str,
        input: UpsertSpaceInput,
        cancel: &CancellationToken,
    ) -> WorkResult<SpaceRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.upsertSpace(input),
            WorkspaceTarget::Remote(_) => {
                let mut body = serde_json::Map::new();
                insertOpt(&mut body, "id", input.id);
                body.insert("name".to_owned(), json!(input.name));
                body.insert("kind".to_owned(), json!(input.kind));
                insertOpt(&mut body, "description", input.description);
                insertOpt(&mut body, "sortOrder", input.sortOrder);
                self.remote
                    .upsertSpace(&self.vault, workspaceId, &Value::Object(body), cancel)
                    .await
                    .map_err(|e| if isNetworkOfflineError(&e) && self.hasOfflineCache(workspaceId) { offlineWriteBlockedError() } else { e })
            }
        }
    }

    pub async fn createSpace(
        &self,
        workspaceId: &str,
        name: &str,
        kind: &str,
        description: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<SpaceRecord> {
        self.upsertSpace(
            workspaceId,
            UpsertSpaceInput {
                id: None,
                name: name.to_owned(),
                kind: kind.to_owned(),
                description: description.map(str::to_owned),
                sortOrder: None,
            },
            cancel,
        )
        .await
    }

    pub async fn listDocs(
        &self,
        workspaceId: &str,
        spaceId: Option<&str>,
        docType: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<DocumentRecord>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.listDocs(spaceId, docType),
            WorkspaceTarget::Remote(_) => {
                match self
                    .remote
                    .listDocs(&self.vault, workspaceId, spaceId, docType, cancel)
                    .await
                {
                    Ok(v) => Ok(v),
                    Err(err) if isNetworkOfflineError(&err) => {
                        let Some(conn) = self.openCacheConn(workspaceId)? else {
                            return Err(err);
                        };
                        readDocsFromConn(&conn, spaceId, docType)
                    }
                    Err(err) => Err(err),
                }
            }
        }
    }

    pub async fn getDoc(
        &self,
        workspaceId: &str,
        docId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.getDoc(docId),
            WorkspaceTarget::Remote(_) => {
                match self.remote.getDoc(&self.vault, workspaceId, docId, cancel).await {
                    Ok(v) => Ok(v),
                    Err(err) if isNetworkOfflineError(&err) => {
                        let Some(conn) = self.openCacheConn(workspaceId)? else {
                            return Err(err);
                        };
                        readDocFromConn(&conn, docId)
                    }
                    Err(err) => Err(err),
                }
            }
        }
    }

    pub async fn createDoc(
        &self,
        workspaceId: &str,
        input: CreateDocInput,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.createDoc(input),
            WorkspaceTarget::Remote(_) => {
                let mut body = serde_json::Map::new();
                body.insert("spaceId".to_owned(), json!(input.spaceId));
                insertOpt(&mut body, "parentId", input.parentId);
                body.insert("docType".to_owned(), json!(input.docType));
                body.insert("title".to_owned(), json!(input.title));
                body.insert("contentMd".to_owned(), json!(input.contentMd));
                insertOpt(&mut body, "contentJson", input.contentJson);
                body.insert("metaJson".to_owned(), input.meta.unwrap_or_else(|| json!({})));
                self.remote
                    .createDoc(&self.vault, workspaceId, &Value::Object(body), cancel)
                    .await
                    .map_err(|e| if isNetworkOfflineError(&e) && self.hasOfflineCache(workspaceId) { offlineWriteBlockedError() } else { e })
            }
        }
    }

    pub async fn updateDoc(
        &self,
        workspaceId: &str,
        docId: &str,
        input: UpdateDocInput,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.updateDoc(docId, input),
            WorkspaceTarget::Remote(_) => {
                let mut body = serde_json::Map::new();
                body.insert("expectedRevision".to_owned(), json!(input.expectedRevision));
                insertOpt(&mut body, "title", input.title);
                insertOpt(&mut body, "contentMd", input.contentMd);
                insertOpt(&mut body, "contentJson", input.contentJson);
                insertOpt(&mut body, "metaJson", input.meta);
                insertOpt(&mut body, "changeSummary", input.changeSummary);
                self.remote
                    .updateDoc(&self.vault, workspaceId, docId, &Value::Object(body), cancel)
                    .await
                    .map_err(|e| if isNetworkOfflineError(&e) && self.hasOfflineCache(workspaceId) { offlineWriteBlockedError() } else { e })
            }
        }
    }

    pub async fn verifyDoc(
        &self,
        workspaceId: &str,
        docId: &str,
        expectedRevision: Option<i64>,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.verifyDoc(docId, expectedRevision),
            WorkspaceTarget::Remote(_) => self
                .remote
                .verifyDoc(&self.vault, workspaceId, docId, expectedRevision, cancel)
                .await
                .map_err(|e| if isNetworkOfflineError(&e) && self.hasOfflineCache(workspaceId) { offlineWriteBlockedError() } else { e }),
        }
    }

    pub async fn deleteDoc(
        &self,
        workspaceId: &str,
        docId: &str,
        expectedRevision: i64,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.deleteDoc(docId, expectedRevision),
            WorkspaceTarget::Remote(_) => self
                .remote
                .deleteDoc(&self.vault, workspaceId, docId, expectedRevision, cancel)
                .await
                .map_err(|e| if isNetworkOfflineError(&e) && self.hasOfflineCache(workspaceId) { offlineWriteBlockedError() } else { e }),
        }
    }

    pub async fn listDocRevisions(
        &self,
        workspaceId: &str,
        docId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<DocRevisionRecord>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.listDocRevisions(docId),
            WorkspaceTarget::Remote(_) => self
                .remote
                .listDocRevisions(&self.vault, workspaceId, docId, cancel)
                .await,
        }
    }

    pub async fn restoreDocRevision(
        &self,
        workspaceId: &str,
        docId: &str,
        targetRevision: &Value,
        expectedRevision: i64,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        let targetField = match targetRevision {
            Value::String(id) if !id.trim().is_empty() => "revisionId",
            Value::Number(rev) if rev.as_i64().is_some_and(|n| n > 0) => "targetRevision",
            _ => return Err(WorkError::bad("请提供历史快照 ID 或正整数版本号")),
        };
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => {
                local.restoreDocRevision(docId, targetRevision, expectedRevision, None)
            }
            WorkspaceTarget::Remote(_) => self
                .remote
                .restoreDocRevision(
                    &self.vault,
                    workspaceId,
                    docId,
                    &json!({ (targetField): targetRevision, "expectedRevision": expectedRevision }),
                    cancel,
                )
                .await
                .map_err(|e| if isNetworkOfflineError(&e) && self.hasOfflineCache(workspaceId) { offlineWriteBlockedError() } else { e }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn acquireDocLock(
        &self,
        workspaceId: &str,
        docId: &str,
        holderId: &str,
        holderName: &str,
        ttlSeconds: i64,
        force: bool,
        acquiredAt: Option<i64>,
        cancel: &CancellationToken,
    ) -> WorkResult<DocLockRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => {
                local.acquireDocLock(docId, holderId, holderName, ttlSeconds, force, acquiredAt)
            }
            WorkspaceTarget::Remote(_) => self
                .remote
                .acquireDocLock(
                    &self.vault,
                    workspaceId,
                    docId,
                    &json!({ "ttlSeconds": ttlSeconds, "force": force, "acquiredAt": acquiredAt }),
                    cancel,
                )
                .await,
        }
    }

    pub async fn releaseDocLock(
        &self,
        workspaceId: &str,
        docId: &str,
        holderId: &str,
        acquiredAt: i64,
        cancel: &CancellationToken,
    ) -> WorkResult<bool> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.releaseDocLock(docId, holderId, acquiredAt),
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .releaseDocLock(&self.vault, workspaceId, docId, acquiredAt, cancel)
                    .await
            }
        }
    }

    pub async fn shareDoc(
        &self,
        workspaceId: &str,
        docId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(_) => {
                Err(WorkError::bad("离线本地空间不支持公开网页分享，请先部署或连接在线 Worker"))
            }
            WorkspaceTarget::Remote(_) => self
                .remote
                .shareDoc(&self.vault, workspaceId, docId, body, cancel)
                .await,
        }
    }

    pub async fn search(
        &self,
        workspaceId: &str,
        query: &str,
        spaceId: Option<&str>,
        docType: Option<&str>,
        limit: usize,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<SearchHit>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.search(query, spaceId, docType, limit),
            WorkspaceTarget::Remote(_) => {
                match self
                    .remote
                    .search(&self.vault, workspaceId, query, spaceId, docType, limit, cancel)
                    .await
                {
                    Ok(v) => Ok(v),
                    Err(err) if isNetworkOfflineError(&err) => {
                        let Some(conn) = self.openCacheConn(workspaceId)? else {
                            return Err(err);
                        };
                        searchFromConn(&conn, query, spaceId, docType, limit)
                    }
                    Err(err) => Err(err),
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn kbSearch(
        &self,
        workspaceId: &str,
        query: Option<&str>,
        serviceName: Option<&str>,
        environment: Option<&str>,
        tag: Option<&str>,
        limit: usize,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<DocumentRecord>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => {
                local.kbSearch(query, serviceName, environment, tag, limit)
            }
            WorkspaceTarget::Remote(_) => {
                match self
                    .remote
                    .kbSearch(
                        &self.vault,
                        workspaceId,
                        query,
                        serviceName,
                        environment,
                        tag,
                        limit,
                        cancel,
                    )
                    .await
                {
                    Ok(v) => Ok(v),
                    Err(err) if isNetworkOfflineError(&err) => {
                        let Some(conn) = self.openCacheConn(workspaceId)? else {
                            return Err(err);
                        };
                        kbSearchFromConn(&conn, query, serviceName, environment, tag, limit)
                    }
                    Err(err) => Err(err),
                }
            }
        }
    }

    pub async fn kbListProposals(
        &self,
        workspaceId: &str,
        spaceId: Option<&str>,
        status: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<KbProposalRecord>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.kbListProposals(spaceId, status),
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .kbListProposals(&self.vault, workspaceId, spaceId, status, cancel)
                    .await
            }
        }
    }

    pub async fn kbPropose(
        &self,
        workspaceId: &str,
        input: KbProposeInput,
        cancel: &CancellationToken,
    ) -> WorkResult<KbProposalRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.kbPropose(input),
            WorkspaceTarget::Remote(_) => {
                let mut body = serde_json::Map::new();
                body.insert("spaceId".to_owned(), json!(input.spaceId));
                insertOpt(&mut body, "targetDocId", input.targetDocId);
                insertOpt(&mut body, "baseRevision", input.baseRevision);
                body.insert("proposedTitle".to_owned(), json!(input.proposedTitle));
                body.insert("proposedMd".to_owned(), json!(input.proposedMd));
                body.insert("metaJson".to_owned(), input.meta.unwrap_or_else(|| json!({})));
                body.insert("sourceKind".to_owned(), json!(input.sourceKind));
                body.insert("sourceDetail".to_owned(), json!(input.sourceDetail.unwrap_or_default()));
                self.remote
                    .kbPropose(&self.vault, workspaceId, &Value::Object(body), cancel)
                    .await
                    .map_err(|e| if isNetworkOfflineError(&e) && self.hasOfflineCache(workspaceId) { offlineWriteBlockedError() } else { e })
            }
        }
    }

    pub async fn kbReview(
        &self,
        workspaceId: &str,
        proposalId: &str,
        input: KbReviewInput,
        cancel: &CancellationToken,
    ) -> WorkResult<Value> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => {
                let (prop, doc) = local.kbReview(proposalId, input)?;
                Ok(json!({ "proposal": prop, "document": doc }))
            }
            WorkspaceTarget::Remote(_) => {
                let mut body = serde_json::Map::new();
                body.insert("action".to_owned(), json!(input.action));
                insertOpt(&mut body, "reviewNote", input.reviewNote);
                insertOpt(&mut body, "editedTitle", input.editedTitle);
                insertOpt(&mut body, "editedMd", input.editedMd);
                insertOpt(&mut body, "editedMetaJson", input.editedMeta);
                body.insert("confirmHighRiskSecrets".to_owned(), json!(input.confirmHighRiskSecrets));
                self.remote
                    .kbReview(&self.vault, workspaceId, proposalId, &Value::Object(body), cancel)
                    .await
                    .map_err(|e| if isNetworkOfflineError(&e) && self.hasOfflineCache(workspaceId) { offlineWriteBlockedError() } else { e })
            }
        }
    }

    pub async fn listTodos(
        &self,
        workspaceId: &str,
        spaceId: Option<&str>,
        status: Option<&str>,
        assigneeId: Option<&str>,
        tag: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<TodoRecord>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.listTodos(spaceId, status, assigneeId, tag),
            WorkspaceTarget::Remote(_) => {
                match self
                    .remote
                    .listTodos(&self.vault, workspaceId, spaceId, status, assigneeId, tag, cancel)
                    .await
                {
                    Ok(v) => Ok(v),
                    Err(err) if isNetworkOfflineError(&err) => {
                        let Some(conn) = self.openCacheConn(workspaceId)? else {
                            return Err(err);
                        };
                        readTodosFromConn(&conn, spaceId, status, assigneeId, tag)
                    }
                    Err(err) => Err(err),
                }
            }
        }
    }

    pub async fn upsertTodo(
        &self,
        workspaceId: &str,
        input: UpsertTodoInput,
        cancel: &CancellationToken,
    ) -> WorkResult<TodoRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.upsertTodo(input),
            WorkspaceTarget::Remote(_) => {
                let mut spaceId = input.spaceId;
                let mut title = input.title;
                // 兼容尚未重部署的旧版 Worker：更新已有 TODO 但调用方未重复传 spaceId / title 时自动补齐原值。
                if let Some(tid) = input.id.as_deref().filter(|s| !s.is_empty())
                    && (spaceId.is_none() || title.is_none())
                    && let Ok(existingList) = self
                        .remote
                        .listTodos(&self.vault, workspaceId, spaceId.as_deref(), None, None, None, cancel)
                        .await
                    && let Some(existing) = existingList.into_iter().find(|item| item.id == tid)
                {
                    if spaceId.is_none() {
                        spaceId = Some(existing.spaceId);
                    }
                    if title.is_none() {
                        title = Some(existing.title);
                    }
                }
                let mut body = serde_json::Map::new();
                insertOpt(&mut body, "id", input.id);
                insertOpt(&mut body, "expectedRevision", input.expectedRevision);
                insertOpt(&mut body, "spaceId", spaceId);
                insertOpt(&mut body, "title", title);
                insertOpt(&mut body, "bodyMd", input.bodyMd);
                insertOpt(&mut body, "status", input.status);
                insertOpt(&mut body, "priority", input.priority);
                insertTriState(&mut body, "assigneeId", input.assigneeId);
                insertOpt(&mut body, "assigneeName", input.assigneeName);
                insertOpt(&mut body, "tags", input.tags);
                insertTriState(&mut body, "dueAt", input.dueAt);
                insertTriState(&mut body, "linkedDocId", input.linkedDocId);
                insertOpt(&mut body, "sortOrder", input.sortOrder);
                self.remote
                    .upsertTodo(&self.vault, workspaceId, &Value::Object(body), cancel)
                    .await
                    .map_err(|e| if isNetworkOfflineError(&e) && self.hasOfflineCache(workspaceId) { offlineWriteBlockedError() } else { e })
            }
        }
    }

    pub async fn createTodo(
        &self,
        workspaceId: &str,
        input: CreateTodoInput,
        cancel: &CancellationToken,
    ) -> WorkResult<TodoRecord> {
        self.upsertTodo(
            workspaceId,
            UpsertTodoInput {
                id: None,
                expectedRevision: None,
                spaceId: Some(input.spaceId),
                title: Some(input.title),
                bodyMd: input.bodyMd,
                status: input.status,
                priority: input.priority,
                assigneeId: input.assigneeId.map(Some),
                assigneeName: input.assigneeName,
                tags: input.tags,
                dueAt: input.dueAt.map(Some),
                linkedDocId: input.linkedDocId.map(Some),
                sortOrder: input.sortOrder,
            },
            cancel,
        )
        .await
    }

    pub async fn updateTodo(
        &self,
        workspaceId: &str,
        todoId: &str,
        input: UpdateTodoInput,
        cancel: &CancellationToken,
    ) -> WorkResult<TodoRecord> {
        self.upsertTodo(
            workspaceId,
            UpsertTodoInput {
                id: Some(todoId.to_owned()),
                expectedRevision: Some(input.expectedRevision),
                spaceId: None,
                title: input.title,
                bodyMd: input.bodyMd,
                status: input.status,
                priority: input.priority,
                assigneeId: input.assigneeId,
                assigneeName: input.assigneeName,
                tags: input.tags,
                dueAt: input.dueAt,
                linkedDocId: input.linkedDocId,
                sortOrder: input.sortOrder,
            },
            cancel,
        )
        .await
    }

    pub async fn deleteTodo(
        &self,
        workspaceId: &str,
        todoId: &str,
        expectedRevision: Option<i64>,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.deleteTodo(todoId, expectedRevision),
            WorkspaceTarget::Remote(_) => self
                .remote
                .deleteTodo(&self.vault, workspaceId, todoId, expectedRevision, cancel)
                .await
                .map_err(|e| if isNetworkOfflineError(&e) && self.hasOfflineCache(workspaceId) { offlineWriteBlockedError() } else { e }),
        }
    }

    pub async fn deleteSurvey(
        &self,
        workspaceId: &str,
        surveyId: &str,
        expectedRevision: Option<i64>,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveyDeleteResult> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.deleteSurvey(surveyId, expectedRevision),
            WorkspaceTarget::Remote(_) => self
                .remote
                .deleteSurvey(&self.vault, workspaceId, surveyId, expectedRevision, cancel)
                .await
                .map_err(|e| if isNetworkOfflineError(&e) && self.hasOfflineCache(workspaceId) { offlineWriteBlockedError() } else { e }),
        }
    }

    pub async fn listSurveys(
        &self,
        workspaceId: &str,
        spaceId: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<SurveyRecord>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.listSurveys(spaceId),
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .listSurveys(&self.vault, workspaceId, spaceId, cancel)
                    .await
            }
        }
    }

    pub async fn getSurvey(
        &self,
        workspaceId: &str,
        surveyId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveyRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.getSurvey(surveyId),
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .getSurvey(&self.vault, workspaceId, surveyId, cancel)
                    .await
            }
        }
    }

    pub async fn upsertSurvey(
        &self,
        workspaceId: &str,
        input: UpsertSurveyInput,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveyRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.upsertSurvey(input),
            WorkspaceTarget::Remote(_) => {
                let UpsertSurveyInput {
                    id,
                    expectedRevision,
                    mut spaceId,
                    mut title,
                    mut introMd,
                    mut introJson,
                    mut fields,
                    mut publicSlug,
                    mut isOpen,
                    mut startsAt,
                    mut endsAt,
                    mut limitPerIp,
                    mut privacyNotice,
                    mut allowAttachment,
                    mut maxFileBytes,
                    mut turnstileSiteKey,
                    mut linkedReportDocId,
                } = input;

                let hasOmittedField = spaceId.is_none()
                    || title.is_none()
                    || introMd.is_none()
                    || introJson.is_none()
                    || fields.is_none()
                    || publicSlug.is_none()
                    || isOpen.is_none()
                    || startsAt.is_none()
                    || endsAt.is_none()
                    || limitPerIp.is_none()
                    || privacyNotice.is_none()
                    || allowAttachment.is_none()
                    || maxFileBytes.is_none()
                    || turnstileSiteKey.is_none()
                    || linkedReportDocId.is_none();

                // 兼容尚未重部署的旧版 Worker：部分字段更新时先读取现有记录回填未传字段，防止缺省值覆盖原配置。
                if let Some(sid) = id.as_deref().filter(|s| !s.is_empty())
                    && hasOmittedField
                    && let Ok(existing) = self
                        .remote
                        .getSurvey(&self.vault, workspaceId, sid, cancel)
                        .await
                {
                    if spaceId.is_none() {
                        spaceId = Some(existing.spaceId);
                    }
                    if title.is_none() {
                        title = Some(existing.title);
                    }
                    if introMd.is_none() {
                        introMd = Some(existing.introMd);
                    }
                    if introJson.is_none() {
                        introJson = Some(existing.introJson);
                    }
                    if fields.is_none() {
                        fields = Some(existing.fields);
                    }
                    if publicSlug.is_none() {
                        publicSlug = Some(existing.publicSlug);
                    }
                    if isOpen.is_none() {
                        isOpen = Some(existing.isOpen);
                    }
                    if startsAt.is_none() {
                        startsAt = Some(existing.startsAt);
                    }
                    if endsAt.is_none() {
                        endsAt = Some(existing.endsAt);
                    }
                    if limitPerIp.is_none() {
                        limitPerIp = Some(existing.limitPerIp);
                    }
                    if privacyNotice.is_none() {
                        privacyNotice = Some(existing.privacyNotice);
                    }
                    if allowAttachment.is_none() {
                        allowAttachment = Some(existing.allowAttachment);
                    }
                    if maxFileBytes.is_none() {
                        maxFileBytes = Some(existing.maxFileBytes);
                    }
                    if turnstileSiteKey.is_none() {
                        turnstileSiteKey = Some(existing.turnstileSiteKey);
                    }
                    if linkedReportDocId.is_none() {
                        linkedReportDocId = Some(existing.linkedReportDocId);
                    }
                }

                let mut body = serde_json::Map::new();
                insertOpt(&mut body, "id", id);
                insertOpt(&mut body, "expectedRevision", expectedRevision);
                insertOpt(&mut body, "spaceId", spaceId);
                insertOpt(&mut body, "title", title);
                insertOpt(&mut body, "introMd", introMd);
                insertOpt(&mut body, "introJson", introJson);
                insertOpt(&mut body, "schema", fields);
                match publicSlug {
                    None => {}
                    // 空字符串在新旧版本 Worker 中均将 publicSlug 置为 NULL。
                    Some(None) => {
                        body.insert("publicSlug".to_owned(), Value::String(String::new()));
                    }
                    Some(Some(slug)) => {
                        body.insert("publicSlug".to_owned(), Value::String(slug));
                    }
                }
                insertOpt(&mut body, "isOpen", isOpen);
                insertTriState(&mut body, "startsAt", startsAt);
                insertTriState(&mut body, "endsAt", endsAt);
                insertOpt(&mut body, "limitPerIp", limitPerIp);
                insertOpt(&mut body, "privacyNotice", privacyNotice);
                insertOpt(&mut body, "allowAttachment", allowAttachment);
                insertOpt(&mut body, "maxFileBytes", maxFileBytes);
                insertOpt(&mut body, "turnstileSiteKey", turnstileSiteKey);
                insertTriState(&mut body, "linkedReportDocId", linkedReportDocId);
                self.remote
                    .upsertSurvey(&self.vault, workspaceId, &Value::Object(body), cancel)
                    .await
            }
        }
    }

    pub async fn createSurvey(
        &self,
        workspaceId: &str,
        input: CreateSurveyInput,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveyRecord> {
        self.upsertSurvey(
            workspaceId,
            UpsertSurveyInput {
                id: None,
                expectedRevision: None,
                spaceId: Some(input.spaceId),
                title: Some(input.title),
                introMd: input.introMd,
                introJson: input.introJson,
                fields: Some(input.fields),
                publicSlug: None,
                isOpen: input.isOpen,
                startsAt: input.startsAt.map(Some),
                endsAt: input.endsAt.map(Some),
                limitPerIp: input.limitPerIp,
                privacyNotice: input.privacyNotice,
                allowAttachment: input.allowAttachment,
                maxFileBytes: input.maxFileBytes,
                turnstileSiteKey: input.turnstileSiteKey,
                linkedReportDocId: None,
            },
            cancel,
        )
        .await
    }

    pub async fn updateSurvey(
        &self,
        workspaceId: &str,
        surveyId: &str,
        input: UpdateSurveyInput,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveyRecord> {
        self.upsertSurvey(
            workspaceId,
            UpsertSurveyInput {
                id: Some(surveyId.to_owned()),
                expectedRevision: Some(input.expectedRevision),
                spaceId: None,
                title: input.title,
                introMd: input.introMd,
                introJson: input.introJson,
                fields: input.fields,
                publicSlug: None,
                isOpen: input.isOpen,
                startsAt: input.startsAt,
                endsAt: input.endsAt,
                limitPerIp: input.limitPerIp,
                privacyNotice: input.privacyNotice,
                allowAttachment: input.allowAttachment,
                maxFileBytes: input.maxFileBytes,
                turnstileSiteKey: input.turnstileSiteKey,
                linkedReportDocId: input.linkedReportDocId,
            },
            cancel,
        )
        .await
    }

    pub async fn listSurveyResponses(
        &self,
        workspaceId: &str,
        surveyId: &str,
        limit: usize,
        offset: usize,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<SurveyResponseRecord>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.listSurveyResponses(surveyId, limit, offset),
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .listSurveyResponses(&self.vault, workspaceId, surveyId, limit, offset, cancel)
                    .await
            }
        }
    }

    pub async fn setSurveyResponseValidity(
        &self,
        workspaceId: &str,
        surveyId: &str,
        responseId: &str,
        isInvalid: bool,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveyResponseRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => {
                local.setSurveyResponseValidity(surveyId, responseId, isInvalid)
            }
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .setSurveyResponseValidity(
                        &self.vault,
                        workspaceId,
                        surveyId,
                        responseId,
                        isInvalid,
                        cancel,
                    )
                    .await
            }
        }
    }

    pub async fn getSurveySummary(
        &self,
        workspaceId: &str,
        surveyId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveySummary> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.getSurveySummary(surveyId),
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .getSurveySummary(&self.vault, workspaceId, surveyId, cancel)
                    .await
            }
        }
    }

    pub async fn importSurveyCsv(
        &self,
        workspaceId: &str,
        surveyId: &str,
        csvText: &str,
    ) -> WorkResult<usize> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.importSurveyCsv(surveyId, csvText),
            WorkspaceTarget::Remote(_) => {
                Err(WorkError::bad("在线空间调研样本通过公开 /f/* 页面回收，或导出本地后再导入"))
            }
        }
    }

    pub async fn exportSurveyCsv(
        &self,
        workspaceId: &str,
        surveyId: &str,
        ipMode: SurveyIpExportMode,
        cancel: &CancellationToken,
    ) -> WorkResult<String> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.exportSurveyCsv(surveyId, ipMode),
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .exportSurveyCsv(&self.vault, workspaceId, surveyId, ipMode, cancel)
                    .await
            }
        }
    }

    pub async fn listMembers(
        &self,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<MemberRecord>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(_) => Ok(vec![MemberRecord {
                id: "localOwner".to_owned(),
                displayName: "本地所有者".to_owned(),
                role: "owner".to_owned(),
                status: "active".to_owned(),
                createdAt: nowEpochMs(),
            }]),
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .listMembers(&self.vault, workspaceId, cancel)
                    .await
            }
        }
    }

    pub async fn updateMember(
        &self,
        workspaceId: &str,
        memberId: &str,
        role: Option<WorkspaceRole>,
        status: Option<&str>,
        displayName: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<MemberRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(_) => {
                Err(WorkError::bad("离线本地空间仅包含单一本地所有者"))
            }
            WorkspaceTarget::Remote(_) => {
                let mut body = serde_json::Map::new();
                body.insert("id".to_owned(), json!(memberId));
                insertOpt(&mut body, "role", role.map(WorkspaceRole::asStr));
                insertOpt(&mut body, "status", status);
                insertOpt(&mut body, "displayName", displayName);
                self.remote
                    .updateMember(&self.vault, workspaceId, &Value::Object(body), cancel)
                    .await
            }
        }
    }

    pub async fn listInvites(
        &self,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<InviteRecord>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(_) => Ok(Vec::new()),
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .listInvites(&self.vault, workspaceId, cancel)
                    .await
            }
        }
    }

    pub async fn createInvite(
        &self,
        workspaceId: &str,
        role: WorkspaceRole,
        maxUses: i64,
        expiresHours: Option<i64>,
        cancel: &CancellationToken,
    ) -> WorkResult<Value> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(_) => {
                Err(WorkError::bad("离线本地空间不支持生成团队邀请码，请先部署或连接在线 Worker"))
            }
            WorkspaceTarget::Remote(_) => {
                let mut body = serde_json::Map::new();
                body.insert("role".to_owned(), json!(role.asStr()));
                body.insert("maxUses".to_owned(), json!(maxUses));
                insertOpt(&mut body, "expiresInHours", expiresHours);
                self.remote
                    .createInvite(&self.vault, workspaceId, &Value::Object(body), cancel)
                    .await
            }
        }
    }

    pub async fn revokeInvite(
        &self,
        workspaceId: &str,
        inviteId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(_) => Err(WorkError::bad("离线本地空间无邀请码")),
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .revokeInvite(&self.vault, workspaceId, inviteId, cancel)
                    .await
            }
        }
    }

    pub async fn listAgentTokens(
        &self,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<AgentTokenRecord>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(_) => Ok(Vec::new()),
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .listAgentTokens(&self.vault, workspaceId, cancel)
                    .await
            }
        }
    }

    pub async fn createAgentToken(
        &self,
        workspaceId: &str,
        name: &str,
        scopes: &[String],
        cancel: &CancellationToken,
    ) -> WorkResult<Value> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(_) => {
                Err(WorkError::bad("离线本地空间使用本机 Coda MCP 通道，无需签发远端 Agent Token"))
            }
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .createAgentToken(
                        &self.vault,
                        workspaceId,
                        &json!({ "name": name, "scopes": scopes }),
                        cancel,
                    )
                    .await
            }
        }
    }

    pub async fn revokeAgentToken(
        &self,
        workspaceId: &str,
        tokenId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(_) => Err(WorkError::bad("离线本地空间无远端 Agent Token")),
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .revokeAgentToken(&self.vault, workspaceId, tokenId, cancel)
                    .await
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn saveAttachment(
        &self,
        workspaceId: &str,
        spaceId: Option<&str>,
        ownerType: &str,
        ownerId: &str,
        fileName: &str,
        mime: &str,
        bytes: &[u8],
        cancel: &CancellationToken,
    ) -> WorkResult<AttachmentRecord> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => {
                local.saveAttachment(spaceId, ownerType, ownerId, fileName, mime, bytes, None)
            }
            WorkspaceTarget::Remote(rec) => {
                if !rec.r2Enabled {
                    return Err(WorkError::bad("当前 Worker 未绑定 R2 存储桶，处于纯文本降级模式"));
                }
                let sid = spaceId
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("sp-general");
                self.remote
                    .uploadAttachment(
                        &self.vault,
                        workspaceId,
                        sid,
                        ownerType,
                        ownerId,
                        fileName,
                        mime,
                        bytes,
                        cancel,
                    )
                    .await
            }
        }
    }

    pub async fn readAttachmentWithMeta(
        &self,
        workspaceId: &str,
        attachmentId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<(Option<String>, Option<String>, Vec<u8>)> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local
                .readAttachment(attachmentId)
                .map(|(rec, b)| (Some(rec.fileName), Some(rec.mime), b)),
            WorkspaceTarget::Remote(_) => {
                let (mime, bytes) = self
                    .remote
                    .downloadAttachmentWithMeta(&self.vault, workspaceId, attachmentId, cancel)
                    .await?;
                Ok((None, mime, bytes))
            }
        }
    }

    pub async fn readAttachment(
        &self,
        workspaceId: &str,
        attachmentId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<u8>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => local.readAttachment(attachmentId).map(|(_, b)| b),
            WorkspaceTarget::Remote(_) => {
                self.remote
                    .downloadAttachment(&self.vault, workspaceId, attachmentId, cancel)
                    .await
            }
        }
    }

    pub async fn exportPortableZip(
        &self,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<u8>> {
        match self.resolveTarget(workspaceId)? {
            WorkspaceTarget::Local(local) => {
                let snapshot = local.exportSnapshot()?;
                exportWorkspaceZip(&snapshot, |att| {
                    local.readAttachment(&att.id).map(|(_, bytes)| bytes)
                })
            }
            WorkspaceTarget::Remote(rec) => {
                let mut snapshot = self
                    .remote
                    .exportSnapshot(&self.vault, workspaceId, cancel)
                    .await?;
                let mut assetBytes = HashMap::new();
                if rec.r2Enabled {
                    for att in &snapshot.attachments {
                        if let Ok(bytes) = self
                            .remote
                            .downloadAttachment(&self.vault, workspaceId, &att.id, cancel)
                            .await
                        {
                            assetBytes.insert(att.id.clone(), bytes);
                        }
                    }
                }
                for att in &mut snapshot.attachments {
                    if !att.storageKey.starts_with("assets/") {
                        let safeId: String = att
                            .id
                            .chars()
                            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                            .collect();
                        let ext: String = Path::new(&att.fileName)
                            .extension()
                            .and_then(|s| s.to_str())
                            .unwrap_or("bin")
                            .chars()
                            .filter(char::is_ascii_alphanumeric)
                            .take(12)
                            .collect();
                        let base = if safeId.is_empty() { "att" } else { &safeId };
                        let suffix = if ext.is_empty() { "bin" } else { &ext };
                        att.storageKey = format!("assets/{base}.{suffix}");
                    }
                }
                exportWorkspaceZip(&snapshot, |att| {
                    Ok(assetBytes.get(&att.id).cloned().unwrap_or_default())
                })
            }
        }
    }

    pub fn importPortableZipIntoLocal(
        &self,
        directory: &Path,
        nameOverride: Option<&str>,
        zipBytes: &[u8],
    ) -> WorkResult<WorkspaceSummary> {
        let (snapshot, assets) = importWorkspaceZip(zipBytes)?;
        let wsName = nameOverride
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&snapshot.name);
        let store = LocalWorkspaceStore::init(&self.dataRoot, directory, wsName)?;
        store.importSnapshot(&snapshot, &assets)?;
        store.summary()
    }

    pub async fn importPortableZipIntoRemote(
        &self,
        workspaceId: &str,
        zipBytes: &[u8],
        cancel: &CancellationToken,
    ) -> WorkResult<Value> {
        let rec = self
            .vault
            .getRemoteWorkspace(workspaceId)?
            .ok_or_else(|| WorkError::notFound("目标在线协作空间不存在"))?;
        let (mut snapshot, assets) = importWorkspaceZip(zipBytes)?;
        let pendingAttachments = if rec.r2Enabled {
            std::mem::take(&mut snapshot.attachments)
        } else {
            Vec::new()
        };
        let res = self
            .remote
            .importSnapshot(&self.vault, workspaceId, &snapshot, cancel)
            .await?;
        let mut uploadedAssets = 0usize;
        if rec.r2Enabled {
            for att in &pendingAttachments {
                if let Some(bytes) = assets.get(&att.storageKey)
                    && self
                        .remote
                        .uploadAttachment(
                            &self.vault,
                            workspaceId,
                            &att.spaceId,
                            &att.ownerType,
                            &att.ownerId,
                            &att.fileName,
                            &att.mime,
                            bytes,
                            cancel,
                        )
                        .await
                        .is_ok()
                {
                    uploadedAssets += 1;
                }
            }
        }
        Ok(json!({
            "imported": res,
            "uploadedAttachments": uploadedAssets,
        }))
    }
}

fn readSpacesFromConn(conn: &Connection) -> WorkResult<Vec<SpaceRecord>> {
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

fn readDocsFromConn(
    conn: &Connection,
    spaceId: Option<&str>,
    docType: Option<&str>,
) -> WorkResult<Vec<DocumentRecord>> {
    let mut sql = String::from(
        "SELECT id, spaceId, parentId, docType, title, contentMd, contentJson, revision, metaJson, publicSlug, publicConfigJson, updatedBy, createdAt, updatedAt, deletedAt FROM documents WHERE deletedAt IS NULL",
    );
    let mut args = Vec::new();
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
    let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), mapCacheDocRow)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn readDocFromConn(conn: &Connection, docId: &str) -> WorkResult<DocumentRecord> {
    conn.query_row(
        "SELECT id, spaceId, parentId, docType, title, contentMd, contentJson, revision, metaJson, publicSlug, publicConfigJson, updatedBy, createdAt, updatedAt, deletedAt FROM documents WHERE id = ?1 AND deletedAt IS NULL",
        params![docId],
        mapCacheDocRow,
    )
    .optional()?
    .ok_or_else(|| WorkError::notFound("离线缓存中未找到该文档"))
}

fn searchFromConn(
    conn: &Connection,
    query: &str,
    spaceId: Option<&str>,
    docType: Option<&str>,
    limit: usize,
) -> WorkResult<Vec<SearchHit>> {
    let Some(matchQuery) = buildFtsMatchQuery(query) else {
        return Ok(Vec::new());
    };
    let capped = limit.clamp(1, 50) as i64;
    let mut sql = String::from(
        "SELECT d.id, d.spaceId, d.docType, d.title, d.contentMd, d.revision, d.updatedAt, bm25(documentsFts) AS score
         FROM documentsFts
         JOIN documents d ON d.id = documentsFts.docId
         WHERE documentsFts MATCH ?1 AND d.deletedAt IS NULL",
    );
    let mut args = vec![matchQuery];
    if let Some(sid) = spaceId.filter(|s| !s.is_empty()) {
        sql.push_str(&format!(" AND d.spaceId = ?{}", args.len() + 1));
        args.push(sid.to_owned());
    }
    if let Some(dt) = docType.filter(|s| !s.is_empty()) {
        sql.push_str(&format!(" AND d.docType = ?{}", args.len() + 1));
        args.push(dt.to_owned());
    }
    sql.push_str(&format!(" ORDER BY score ASC LIMIT {capped}"));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), |r| {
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
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn kbSearchFromConn(
    conn: &Connection,
    query: Option<&str>,
    serviceName: Option<&str>,
    environment: Option<&str>,
    tag: Option<&str>,
    limit: usize,
) -> WorkResult<Vec<DocumentRecord>> {
    let mut docs = if let Some(q) = query.filter(|s| !s.trim().is_empty()) {
        let hits = searchFromConn(conn, q, None, Some("runbook"), limit.saturating_mul(2).max(20))?;
        let mut list = Vec::with_capacity(hits.len());
        for h in hits {
            if let Ok(d) = readDocFromConn(conn, &h.id) {
                list.push(d);
            }
        }
        list
    } else {
        readDocsFromConn(conn, None, Some("runbook"))?
    };

    docs.retain(|doc| {
        if let Some(svc) = serviceName.filter(|s| !s.trim().is_empty())
            && !doc
                .meta
                .get("serviceName")
                .or_else(|| doc.meta.get("service"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .eq_ignore_ascii_case(svc.trim())
        {
            return false;
        }
        if let Some(env) = environment.filter(|s| !s.trim().is_empty())
            && !doc
                .meta
                .get("environment")
                .and_then(Value::as_str)
                .unwrap_or("")
                .eq_ignore_ascii_case(env.trim())
        {
            return false;
        }
        if let Some(t) = tag.filter(|s| !s.trim().is_empty()) {
            let needle = t.trim();
            if !doc
                .meta
                .get("tags")
                .and_then(Value::as_array)
                .is_some_and(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .any(|x| x.eq_ignore_ascii_case(needle))
                })
            {
                return false;
            }
        }
        true
    });
    docs.truncate(limit.clamp(1, 50));
    Ok(docs)
}

fn readTodosFromConn(
    conn: &Connection,
    spaceId: Option<&str>,
    status: Option<&str>,
    assigneeId: Option<&str>,
    tag: Option<&str>,
) -> WorkResult<Vec<TodoRecord>> {
    let mut sql = String::from(
        "SELECT id, spaceId, title, bodyMd, status, priority, assigneeId, assigneeName, tagsJson, dueAt, linkedDocId, revision, sortOrder, updatedBy, createdAt, updatedAt FROM todos WHERE 1=1",
    );
    let mut args = Vec::new();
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
        .query_map(rusqlite::params_from_iter(args.iter()), |r| {
            let tagsRaw: String = r.get(8)?;
            Ok(TodoRecord {
                id: r.get(0)?,
                spaceId: r.get(1)?,
                title: r.get(2)?,
                bodyMd: r.get(3)?,
                status: r.get(4)?,
                priority: r.get(5)?,
                assigneeId: r.get(6)?,
                assigneeName: r.get(7)?,
                tags: serde_json::from_str(&tagsRaw).unwrap_or_default(),
                dueAt: r.get(9)?,
                linkedDocId: r.get(10)?,
                revision: r.get(11)?,
                sortOrder: r.get(12)?,
                updatedBy: r.get(13)?,
                createdAt: r.get(14)?,
                updatedAt: r.get(15)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(t) = tag.filter(|s| !s.trim().is_empty()) {
        let needle = t.trim();
        items.retain(|todo| todo.tags.iter().any(|x| x.eq_ignore_ascii_case(needle)));
    }
    Ok(items)
}

fn mapCacheDocRow(r: &rusqlite::Row<'_>) -> rusqlite::Result<DocumentRecord> {
    let contentJsonRaw: Option<String> = r.get(6)?;
    let metaJsonRaw: String = r.get(8)?;
    let publicConfigRaw: Option<String> = r.get(10)?;
    let metaVal = serde_json::from_str::<Value>(&metaJsonRaw)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    Ok(DocumentRecord {
        id: r.get(0)?,
        spaceId: r.get(1)?,
        parentId: r.get(2)?,
        docType: r.get(3)?,
        title: r.get(4)?,
        contentMd: r.get(5)?,
        contentJson: contentJsonRaw
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .filter(|v| !v.is_null()),
        revision: r.get(7)?,
        meta: metaVal,
        publicSlug: r.get(9)?,
        publicConfig: publicConfigRaw
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .filter(|v| !v.is_null()),
        updatedBy: r.get(11)?,
        createdAt: r.get(12)?,
        updatedAt: r.get(13)?,
        deletedAt: r.get(14)?,
        lock: None,
    })
}

pub fn buildSurveyReportStatsHelper(summary: &SurveySummary) -> BTreeMap<String, Value> {
    let mut map = BTreeMap::new();
    map.insert("surveyId".to_owned(), json!(summary.survey.id));
    map.insert("title".to_owned(), json!(summary.survey.title));
    map.insert("totalResponses".to_owned(), json!(summary.totalResponses));
    map.insert("validResponses".to_owned(), json!(summary.validResponses));
    map.insert("fieldStats".to_owned(), summary.fieldStats.clone());
    map
}
