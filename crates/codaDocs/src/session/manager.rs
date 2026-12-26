//! `DocSessionManager`：单文件单会话表、单一写者串行、会话快照、LRU 挂起恢复与崩溃自动重放。
#![cfg_attr(
    not(all(
        feature = "sessionWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
    )),
    allow(dead_code, unused_imports, unused_mut)
)]

use crate::{
    error::DocError,
    ooxml::DocProps,
    session::{
        DocAssetResult, DocCapabilities, DocCloseResult, DocMeta, DocOpenResult, DocPatchResult,
        DocSaveMode, DocSaveResult, DocTileResult,
        events::{DocEvent, DocEventBus},
        opLog::{CommittedOp, DocOp, DocOpLog, OpOrigin},
        safeWrite::{
            SafeAppendParams, SafeWriteParams, appendTailToWorkspaceFile,
            copyWorkspaceFileToSnapshot, createPrivateFile, joinNormalizedPath,
            readWorkspaceFileState, saveStagedFileToWorkspace, statWorkspaceFile,
            stripRevisionPrefix, tightenPrivateDirPermissions,
        },
    },
};
#[cfg(target_os = "linux")]
use crate::session::safeWrite::{createPrivateDirAll, tightenPrivateFilePermissions};
#[cfg(all(
    feature = "sessionWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
))]
use crate::sandbox::{
    SessionWorkerClient, WorkerCallError, WorkerOpenOptions, WorkerPdfMergeSource,
    WorkerPdfTransformSpec, WorkerReplayOp, WorkerSerializeMode, WorkerSerializeOutcome,
};
use parking_lot::Mutex as SyncMutex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// 默认桌面光栅 Tile 尺寸（像素）。
pub const defaultTileSize: u32 = 512;
/// 最多同时常驻的会话子进程数量。
pub const maxResidentWorkers: usize = 4;
/// 常驻会话子进程合计堆用量上限（1 GiB），超出时按 LRU 挂起最久未用会话。
pub const maxTotalWorkerHeapBytes: u64 = 1024 * 1024 * 1024;

/// `POST /api/docs/readRange` 的结构化或紧凑二进制返回（Excel `EXVP` 帧走 `Binary`）。
#[derive(Debug, Clone)]
pub enum DocRangeOutput {
    Json(Value),
    Binary {
        contentType: String,
        bytes: Vec<u8>,
    },
}

/// 跨文件 PDF 合并源定位（支持已打开会话或宿主校验过的磁盘路径）。
#[derive(Debug, Clone)]
pub enum PdfMergeSourceRef {
    Session { sessionId: String },
    File { filePath: PathBuf },
}

/// 跨文件 PDF 合并单个输入项。
#[derive(Debug, Clone)]
pub struct PdfMergeSourceInput {
    pub source: PdfMergeSourceRef,
    pub password: Option<String>,
    pub pages: Option<Vec<u32>>,
}

/// 面向磁盘源 PDF 的单进程流式拆分工作器（复用同一 512 MiB 隔离子进程逐组提取，避免 128 份结果同时滞留内存）。
pub struct PdfFileSplitWorker {
    #[cfg(all(
        feature = "sessionWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
    ))]
    worker: Option<SessionWorkerClient>,
    filePath: PathBuf,
    password: Option<String>,
}

impl PdfFileSplitWorker {
    pub async fn extractRange(
        &mut self,
        pages: Vec<u32>,
        cancel: Option<&CancellationToken>,
    ) -> Result<Vec<u8>, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (&self.filePath, &self.password, pages, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持隔离 PDF 拆分",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let mut worker = self.worker.take().ok_or_else(DocError::unavailable)?;
            let spec = WorkerPdfTransformSpec::ExtractFromFile {
                filePath: self.filePath.to_string_lossy().into_owned(),
                password: self.password.clone(),
                pages,
            };
            let cancelTok = cancel.cloned();
            let (workerBack, res) = tokio::task::spawn_blocking(move || {
                let out = worker.transformPdfToBytes(spec, cancelTok.as_ref());
                (worker, out)
            })
            .await
            .map_err(|_| DocError::unavailable())?;
            match res {
                Ok(bytes) => {
                    self.worker = Some(workerBack);
                    Ok(bytes)
                }
                Err(err) => {
                    if matches!(err, WorkerCallError::Doc(_)) && workerBack.isAlive() {
                        self.worker = Some(workerBack);
                    } else {
                        let _ = tokio::task::spawn_blocking(move || workerBack.shutdown()).await;
                    }
                    Err(err.intoDocError())
                }
            }
        }
    }

    pub async fn close(mut self) {
        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        if let Some(worker) = self.worker.take() {
            let _ = tokio::task::spawn_blocking(move || worker.shutdown()).await;
        }
        let _ = (&self.filePath, &self.password);
    }
}

/// 打开工作区文件会话的参数。
#[derive(Debug, Clone)]
pub struct OpenWorkspaceInput {
    pub ownerKey: String,
    pub workspaceRoot: PathBuf,
    pub relPath: String,
    pub readOnly: bool,
    pub readOnlyReason: Option<String>,
    pub password: Option<String>,
}

/// 打开协作空间只读附件会话的参数。
#[derive(Debug, Clone)]
pub struct OpenAttachmentInput {
    pub ownerKey: String,
    pub attachmentKey: String,
    pub fileName: String,
    pub bytes: Vec<u8>,
    pub password: Option<String>,
}

/// 以只读方式打开指定本机文件（如 Science 外部 Zotero PDF）的参数。
#[derive(Debug, Clone)]
pub struct OpenReadOnlyPathInput {
    pub ownerKey: String,
    pub sourceKey: String,
    pub filePath: PathBuf,
    pub fileName: String,
    pub readOnlyReason: Option<String>,
    pub password: Option<String>,
}

/// `GET /api/docs/tile` 渲染参数。
#[derive(Debug, Clone)]
pub struct RenderTileInput {
    pub ownerKey: String,
    pub sessionId: String,
    pub page: u32,
    pub zoom: f32,
    pub dpr: u8,
    pub tileX: u32,
    pub tileY: u32,
    pub preview: bool,
    pub format: Option<String>,
}

/// `POST /api/docs/search` 检索参数。
#[derive(Debug, Clone)]
pub struct SearchSessionInput {
    pub ownerKey: String,
    pub sessionId: String,
    pub query: String,
    pub regex: bool,
    pub caseSensitive: bool,
    pub maxHits: usize,
}

/// 提交编辑操作的参数。
#[derive(Debug, Clone)]
pub struct PatchSessionInput {
    pub ownerKey: String,
    pub sessionId: String,
    pub sessionVersion: u64,
    pub transaction: Option<String>,
    /// 仅写入内存的 Agent 改动必须由仍在打开的编辑器承接。
    pub requireEditor: bool,
    pub origin: OpOrigin,
    pub ops: Vec<DocOp>,
}

/// 保存会话的参数。
#[derive(Debug, Clone)]
pub struct SaveSessionInput {
    pub ownerKey: String,
    pub sessionId: String,
    pub mode: DocSaveMode,
    pub targetPath: Option<String>,
    pub overwriteSaveAs: bool,
    /// Agent 只保存自己刚提交的版本，不能把随后到达的其他操作一并落盘。
    pub expectedSessionVersion: Option<u64>,
    pub acceptLossy: bool,
    pub leaseClient: Option<String>,
}

#[derive(Debug, Clone)]
enum BackingSource {
    WorkspaceFile {
        workspaceRoot: PathBuf,
        relPath: String,
        canonicalPath: PathBuf,
    },
    ReadOnlyAttachment {
        attachmentKey: String,
        fileName: String,
        tempFilePath: PathBuf,
    },
    ReadOnlyPath {
        sourceKey: String,
        fileName: String,
        canonicalPath: PathBuf,
    },
}

#[derive(Debug, Clone, Default)]
struct OwnerRefState {
    writableRefs: usize,
    readOnlyRefs: usize,
    readOnlyReason: Option<String>,
}

impl OwnerRefState {
    fn total(&self) -> usize {
        self.writableRefs + self.readOnlyRefs
    }

    fn canWrite(&self) -> bool {
        self.writableRefs > 0
    }

    fn recordOpen(&mut self, readOnly: bool, reason: Option<String>) {
        if readOnly {
            self.readOnlyRefs += 1;
            if self.readOnlyReason.is_none() {
                self.readOnlyReason = reason;
            }
        } else {
            self.writableRefs += 1;
        }
    }

    fn recordClose(&mut self, preview: bool) {
        // 明确的预览只扣减只读引用；未标注的旧调用仍优先扣减可写引用。
        if !preview && self.writableRefs > 0 {
            self.writableRefs -= 1;
        } else if self.readOnlyRefs > 0 {
            self.readOnlyRefs -= 1;
        }
    }
}

struct SessionMetaState {
    owners: HashMap<String, OwnerRefState>,
    totalRefs: usize,
    lastUsedAt: Instant,
    lastHeapBytes: u64,
    hasResidentWorker: bool,
    dirty: bool,
    canonicalWorkspacePath: Option<PathBuf>,
    workspaceRoot: Option<PathBuf>,
    relPath: Option<String>,
}

impl SessionMetaState {
    fn editorRefs(&self) -> usize {
        self.owners
            .iter()
            .filter(|(owner, _)| !owner.starts_with("agent:"))
            .map(|(_, state)| state.writableRefs)
            .sum()
    }
}

struct SessionInner {
    sessionId: String,
    sessionTempDir: PathBuf,
    source: BackingSource,
    /// 首次编辑时从磁盘拷贝出的私有快照路径；子进程此后只读该快照，避免外部改盘混入输出。
    snapshotPath: Option<PathBuf>,
    format: String,
    kind: String,
    tileSize: u32,
    sizeBytes: u64,
    baseRevision: String,
    lastDiskSize: u64,
    lastDiskModifiedMs: u64,
    sessionVersion: u64,
    capabilities: DocCapabilities,
    partCount: usize,
    pageCount: Option<u32>,
    docProps: DocProps,
    /// 仅保存于内存（绝不落盘或记日志），用于加密 PDF 会话挂起/崩溃恢复及复用鉴权。
    password: Option<String>,
    /// 该文档打开时是否受加密保护（为 true 时复用会话前必须恒定时间核对密码）。
    encrypted: bool,
    opLog: DocOpLog,
    /// 记录上次导致子进程崩溃的操作指纹，同一操作连续两次崩溃则丢弃。
    lastCrashOpFingerprint: Option<String>,
    #[cfg(all(
        feature = "sessionWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
    ))]
    worker: Option<SessionWorkerClient>,
}

impl SessionInner {
    fn activeWorkerFilePath(&self) -> &Path {
        if let Some(ref snap) = self.snapshotPath {
            snap.as_path()
        } else {
            match &self.source {
                BackingSource::WorkspaceFile { canonicalPath, .. } => canonicalPath.as_path(),
                BackingSource::ReadOnlyAttachment { tempFilePath, .. } => tempFilePath.as_path(),
                BackingSource::ReadOnlyPath { canonicalPath, .. } => canonicalPath.as_path(),
            }
        }
    }

    fn hintFileName(&self) -> Option<String> {
        match &self.source {
            BackingSource::WorkspaceFile { relPath, .. } => Path::new(relPath)
                .file_name()
                .and_then(|s| s.to_str())
                .map(str::to_owned),
            BackingSource::ReadOnlyAttachment { fileName, .. }
            | BackingSource::ReadOnlyPath { fileName, .. } => Some(fileName.clone()),
        }
    }

    fn isReadOnly(&self) -> bool {
        !self.capabilities.canEditInPlace
    }

    fn toOpenResultFor(&self, ownerState: Option<&OwnerRefState>, reused: bool) -> DocOpenResult {
        let mut capabilities = self.capabilities.clone();
        let ownerWritable = ownerState.is_some_and(OwnerRefState::canWrite);
        if !ownerWritable {
            capabilities.canEditInPlace = false;
            if capabilities.readOnlyReason.is_none() {
                capabilities.readOnlyReason = ownerState
                    .and_then(|s| s.readOnlyReason.clone())
                    .or_else(|| Some("当前会话以只读模式打开".to_owned()));
            }
        }
        let mut meta = DocMeta::fromDocProps(&self.docProps, self.partCount);
        if self.pageCount.is_some() {
            meta.pageCount = self.pageCount;
        }
        DocOpenResult {
            sessionId: self.sessionId.clone(),
            format: self.format.clone(),
            kind: self.kind.clone(),
            revision: self.baseRevision.clone(),
            sessionVersion: self.sessionVersion,
            sizeBytes: self.sizeBytes,
            tileSize: self.tileSize,
            capabilities,
            meta,
            docProps: self.docProps.clone(),
            dirty: self.opLog.isDirty(),
            canUndo: self.opLog.canUndo(),
            canRedo: self.opLog.canRedo(),
            reused,
        }
    }

    #[cfg(all(
        feature = "sessionWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
    ))]
    fn takeWorker(&mut self) -> Option<SessionWorkerClient> {
        self.worker.take()
    }
}

struct SessionHandle {
    sessionId: String,
    meta: SyncMutex<SessionMetaState>,
    inner: AsyncMutex<SessionInner>,
}

impl SessionHandle {
    fn isOwnedBy(&self, ownerKey: &str) -> bool {
        self.meta
            .lock()
            .owners
            .get(ownerKey)
            .is_some_and(|s| s.total() > 0)
    }

    fn ownerState(&self, ownerKey: &str) -> Option<OwnerRefState> {
        self.meta.lock().owners.get(ownerKey).cloned()
    }

    fn touch(&self) {
        self.meta.lock().lastUsedAt = Instant::now();
    }
}

struct SessionRegistry {
    byId: HashMap<String, Arc<SessionHandle>>,
    byCanonicalPath: HashMap<PathBuf, String>,
    byAttachmentKey: HashMap<String, String>,
}

/// 宿主内全局唯一的文档会话管理器。
pub struct DocSessionManager {
    dataDir: PathBuf,
    tempRoot: PathBuf,
    registry: SyncMutex<SessionRegistry>,
    events: DocEventBus,
}

impl DocSessionManager {
    /// 创建文档会话管理器并清理上次异常退出残留的会话临时目录。
    pub fn new(dataDir: PathBuf) -> Arc<Self> {
        let tempRoot = dataDir.join("docSessionTemp");
        cleanupStaleSessionTemps(&tempRoot);
        Arc::new(Self {
            dataDir,
            tempRoot,
            registry: SyncMutex::new(SessionRegistry {
                byId: HashMap::new(),
                byCanonicalPath: HashMap::new(),
                byAttachmentKey: HashMap::new(),
            }),
            events: DocEventBus::new(),
        })
    }

    pub fn eventBus(&self) -> DocEventBus {
        self.events.clone()
    }

    /// 供调用方校验某 `sessionId` 是否归属指定身份（用于事件流过滤等）。
    pub fn isSessionOwnedBy(&self, sessionId: &str, ownerKey: &str) -> bool {
        let handle = self.registry.lock().byId.get(sessionId).cloned();
        handle.is_some_and(|h| h.isOwnedBy(ownerKey))
    }

    /// 只读预览与单次 Agent 工具引用均不能承接仅在内存中的编辑。
    pub fn hasWorkspaceEditor(&self, sessionId: &str) -> bool {
        self.registry.lock().byId.get(sessionId)
            .is_some_and(|h| h.meta.lock().editorRefs() > 0)
    }

    /// 列出当前归属指定调用方的全部活跃 `sessionId`（用于事件流订阅初始预填，避免遗漏 `closed`）。
    pub fn ownedSessionIds(&self, ownerKey: &str) -> Vec<String> {
        let reg = self.registry.lock();
        let mut out = Vec::new();
        for (sid, handle) in &reg.byId {
            if handle
                .meta
                .lock()
                .owners
                .get(ownerKey)
                .is_some_and(|s| s.total() > 0)
            {
                out.push(sid.clone());
            }
        }
        out
    }

    /// 查询工作区会话的根目录（需归属指定调用方）。
    pub fn workspaceRootForSession(&self, sessionId: &str, ownerKey: &str) -> Option<PathBuf> {
        let handle = self.registry.lock().byId.get(sessionId).cloned()?;
        let meta = handle.meta.lock();
        meta.owners
            .get(ownerKey)
            .is_some_and(|s| s.total() > 0)
            .then(|| meta.workspaceRoot.clone())
            .flatten()
    }

    /// 查询工作区会话的相对路径（需归属指定调用方）。
    pub fn relPathForSession(&self, sessionId: &str, ownerKey: &str) -> Option<String> {
        let handle = self.registry.lock().byId.get(sessionId).cloned()?;
        let meta = handle.meta.lock();
        meta.owners
            .get(ownerKey)
            .is_some_and(|s| s.total() > 0)
            .then(|| meta.relPath.clone())
            .flatten()
    }

    /// 返回当前所有已打开工作区文档的规范路径（接入 `DesktopHost::openDocuments()` 写保护）。
    pub fn openFilePaths(&self) -> Vec<PathBuf> {
        let handles: Vec<Arc<SessionHandle>> =
            self.registry.lock().byId.values().cloned().collect();
        let mut out = Vec::new();
        for h in handles {
            if let Some(path) = h.meta.lock().canonicalWorkspacePath.clone() {
                out.push(path);
            }
        }
        out
    }

    /// 返回当前常驻会话子进程数量（监控与诊断用途）。
    pub fn residentWorkerCount(&self) -> usize {
        let handles: Vec<Arc<SessionHandle>> =
            self.registry.lock().byId.values().cloned().collect();
        handles
            .into_iter()
            .filter(|h| h.meta.lock().hasResidentWorker)
            .count()
    }

    /// 查询指定会话当前常驻子进程的 PID（已挂起或无子进程时返回 `None`）。
    pub async fn workerPid(&self, sessionId: &str) -> Option<u32> {
        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let handle = self.registry.lock().byId.get(sessionId).cloned()?;
            let inner = handle.inner.lock().await;
            inner.worker.as_ref().map(SessionWorkerClient::pid)
        }
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = sessionId;
            None
        }
    }

    /// 主动挂起指定会话子进程（释放内存，保留会话快照与未保存操作日志）。
    pub async fn suspendSession(&self, sessionId: &str) -> bool {
        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let Some(handle) = self.registry.lock().byId.get(sessionId).cloned() else {
                return false;
            };
            let mut inner = handle.inner.lock().await;
            let Some(worker) = inner.takeWorker() else {
                return false;
            };
            let _ = tokio::task::spawn_blocking(move || worker.shutdown()).await;
            let mut meta = handle.meta.lock();
            meta.hasResidentWorker = false;
            meta.lastHeapBytes = 0;
            true
        }
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = sessionId;
            false
        }
    }

    /// 检查指定规范路径是否已在文档会话池中处于打开状态（用于 Agent `docEdit` 判断是否进入活会话）。
    pub fn hasOpenSessionForPath(&self, canonicalPath: &Path) -> bool {
        let reg = self.registry.lock();
        if let Some(id) = reg.byCanonicalPath.get(canonicalPath)
            && let Some(handle) = reg.byId.get(id)
        {
            return handle.meta.lock().totalRefs > 0;
        }
        false
    }

    /// 轮询检查所有打开的工作区文档是否在磁盘上被外部程序修改（按 `(size, mtime)` 比对）。
    pub async fn pollExternalChanges(&self) {
        let handles: Vec<Arc<SessionHandle>> =
            self.registry.lock().byId.values().cloned().collect();
        for handle in handles {
            let Ok(mut inner) = handle.inner.try_lock() else {
                continue;
            };
            let BackingSource::WorkspaceFile {
                workspaceRoot,
                relPath,
                ..
            } = &inner.source
            else {
                continue;
            };
            let root = workspaceRoot.clone();
            let rel = relPath.clone();
            let statRes =
                tokio::task::spawn_blocking(move || statWorkspaceFile(&root, &rel)).await;
            if let Ok(Ok((size, mtime))) = statRes
                && (size != inner.lastDiskSize || mtime != inner.lastDiskModifiedMs)
            {
                inner.lastDiskSize = size;
                inner.lastDiskModifiedMs = mtime;
                self.events.emit(DocEvent::ExternalChange {
                    sessionId: inner.sessionId.clone(),
                    sizeBytes: size,
                    mtime,
                });
            }
        }
    }

    /// 打开工作区文件（同一规范路径复用已有会话并增加引用计数）。
    pub async fn openWorkspaceFile(
        &self,
        input: OpenWorkspaceInput,
        cancel: Option<&CancellationToken>,
    ) -> Result<DocOpenResult, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (input, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持原生文档会话",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let rootForRead = input.workspaceRoot.clone();
            let relForRead = input.relPath.clone();
            let (sha256, diskSize, diskMtime, canonicalPath) =
                tokio::task::spawn_blocking(move || -> Result<_, DocError> {
                    let (sha, size, mtime) = readWorkspaceFileState(&rootForRead, &relForRead)?;
                    let joined = joinNormalizedPath(&rootForRead, &relForRead);
                    let canon = coda_core::path::canonicalizePath(&joined).unwrap_or(joined);
                    Ok((sha, size, mtime, canon))
                })
                .await
                .map_err(|_| DocError::unavailable())??;

            // 查找已有会话并在 inner -> meta 锁顺序下先做加密密码恒定时间校验，校验通过后再登记 ownerKey 并递增引用计数
            let existingHandle = {
                let reg = self.registry.lock();
                reg.byCanonicalPath
                    .get(&canonicalPath)
                    .and_then(|id| reg.byId.get(id).cloned())
            };
            if let Some(handle) = existingHandle {
                let mut inner = handle.inner.lock().await;
                if inner.encrypted
                    && !constantTimePasswordMatches(
                        inner.password.as_deref(),
                        input.password.as_deref(),
                    )
                {
                    return Err(DocError::encrypted("PDF 已加密，请提供正确的打开密码"));
                }
                let ownerSnapshotOpt = {
                    let mut meta = handle.meta.lock();
                    if meta.totalRefs > 0 {
                        let entry = meta.owners.entry(input.ownerKey.clone()).or_default();
                        entry.recordOpen(input.readOnly, input.readOnlyReason.clone());
                        let snapshot = entry.clone();
                        meta.totalRefs += 1;
                        meta.lastUsedAt = Instant::now();
                        Some(snapshot)
                    } else {
                        None
                    }
                };
                if let Some(ownerSnapshot) = ownerSnapshotOpt {
                    if diskSize != inner.lastDiskSize || diskMtime != inner.lastDiskModifiedMs {
                        inner.lastDiskSize = diskSize;
                        inner.lastDiskModifiedMs = diskMtime;
                        self.events.emit(DocEvent::ExternalChange {
                            sessionId: inner.sessionId.clone(),
                            sizeBytes: diskSize,
                            mtime: diskMtime,
                        });
                    }
                    return Ok(inner.toOpenResultFor(Some(&ownerSnapshot), true));
                }
            }

            // 分配新会话前，先按 LRU 限制常驻子进程数与堆用量
            self.enforceWorkerBudget(None).await;

            let sessionId = format!("ds_{}", Uuid::new_v4().simple());
            let sessionTempDir = self.tempRoot.join(&sessionId);
            let hintName = Path::new(&input.relPath)
                .file_name()
                .and_then(|s| s.to_str())
                .map(str::to_owned);
            let openPath = canonicalPath.clone();
            let cancelToken = cancel.cloned();
            let password = input.password.clone();
            let fontCache = Some(self.dataDir.join("fontIndex.json").to_string_lossy().into_owned());
            let baseRev = format!("sha256:{sha256}");
            let revForWorker = Some(baseRev.clone());

            // 工作区文件底层子进程以文件固有能力打开，单调用方只读约束由宿主按 ownerKey 严格执行
            let (worker, opened) = tokio::task::spawn_blocking(move || {
                let mut worker = SessionWorkerClient::spawn()?;
                let out = worker
                    .open(
                        &openPath,
                        WorkerOpenOptions {
                            hintName,
                            readOnly: false,
                            readOnlyReason: None,
                            password,
                            fontCachePath: fontCache,
                            revision: revForWorker,
                        },
                        cancelToken.as_ref(),
                    )
                    .map_err(WorkerCallError::intoDocError)?;
                Ok::<_, DocError>((worker, out))
            })
            .await
            .map_err(|_| DocError::unavailable())??;

            let heapBytes = opened.heapBytes;
            let capabilities = DocCapabilities {
                canPreview: opened.canPreview,
                canEditInPlace: opened.canEditInPlace,
                canExport: opened.canExport,
                canSearch: opened.canSearch,
                readOnlyReason: opened.readOnlyReason,
                roundtripBlockers: opened.roundtripBlockers,
            };

            let mut ownerState = OwnerRefState::default();
            ownerState.recordOpen(input.readOnly, input.readOnlyReason.clone());

            let wsRootForMeta = input.workspaceRoot.clone();
            let relPathForMeta = input.relPath.clone();
            let inner = SessionInner {
                sessionId: sessionId.clone(),
                sessionTempDir,
                source: BackingSource::WorkspaceFile {
                    workspaceRoot: input.workspaceRoot,
                    relPath: input.relPath,
                    canonicalPath: canonicalPath.clone(),
                },
                snapshotPath: None,
                format: opened.format,
                kind: opened.kind,
                tileSize: opened.tileSize,
                sizeBytes: opened.sizeBytes,
                baseRevision: baseRev,
                lastDiskSize: diskSize,
                lastDiskModifiedMs: diskMtime,
                sessionVersion: 0,
                capabilities,
                partCount: opened.partCount,
                pageCount: opened.pageCount,
                docProps: opened.docProps,
                encrypted: opened.encrypted || input.password.is_some(),
                password: input.password,
                opLog: DocOpLog::new(),
                lastCrashOpFingerprint: None,
                worker: Some(worker),
            };
            let openResult = inner.toOpenResultFor(Some(&ownerState), false);

            let mut owners = HashMap::new();
            owners.insert(input.ownerKey.clone(), ownerState);
            let handle = Arc::new(SessionHandle {
                sessionId: sessionId.clone(),
                meta: SyncMutex::new(SessionMetaState {
                    owners,
                    totalRefs: 1,
                    lastUsedAt: Instant::now(),
                    lastHeapBytes: heapBytes,
                    hasResidentWorker: true,
                    dirty: false,
                    canonicalWorkspacePath: Some(canonicalPath.clone()),
                    workspaceRoot: Some(wsRootForMeta),
                    relPath: Some(relPathForMeta),
                }),
                inner: AsyncMutex::new(inner),
            });

            // 二次竞态检查：若并发打开了同一规范路径，原子复用胜出会话并在阻塞线程池回收多余子进程
            let raceWinner = {
                let mut reg = self.registry.lock();
                if let Some(winnerId) = reg.byCanonicalPath.get(&canonicalPath).cloned()
                    && let Some(winnerHandle) = reg.byId.get(&winnerId).cloned()
                {
                    let mut meta = winnerHandle.meta.lock();
                    if meta.totalRefs > 0 {
                        let entry = meta.owners.entry(input.ownerKey).or_default();
                        entry.recordOpen(input.readOnly, input.readOnlyReason);
                        let ownerSnapshot = entry.clone();
                        meta.totalRefs += 1;
                        meta.lastUsedAt = Instant::now();
                        drop(meta);
                        Some((winnerHandle, ownerSnapshot))
                    } else {
                        reg.byCanonicalPath
                            .insert(canonicalPath, sessionId.clone());
                        reg.byId.insert(sessionId, Arc::clone(&handle));
                        None
                    }
                } else {
                    reg.byCanonicalPath
                        .insert(canonicalPath, sessionId.clone());
                    reg.byId.insert(sessionId, Arc::clone(&handle));
                    None
                }
            };

            if let Some((winner, ownerSnapshot)) = raceWinner {
                if let Some(extraWorker) = handle.inner.lock().await.takeWorker() {
                    let _ = tokio::task::spawn_blocking(move || extraWorker.shutdown()).await;
                }
                let res = winner
                    .inner
                    .lock()
                    .await
                    .toOpenResultFor(Some(&ownerSnapshot), true);
                return Ok(res);
            }

            Ok(openResult)
        }
    }

    /// 打开协作空间只读附件（写入受管私有临时文件，始终只读，关闭即清理）。
    pub async fn openReadOnlyAttachment(
        &self,
        input: OpenAttachmentInput,
        cancel: Option<&CancellationToken>,
    ) -> Result<DocOpenResult, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (input, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持原生文档会话",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let roReason = Some("协作空间附件会话为只读模式".to_owned());
            let existingHandle = {
                let reg = self.registry.lock();
                reg.byAttachmentKey
                    .get(&input.attachmentKey)
                    .and_then(|id| reg.byId.get(id).cloned())
            };
            if let Some(handle) = existingHandle {
                let inner = handle.inner.lock().await;
                if inner.encrypted
                    && !constantTimePasswordMatches(
                        inner.password.as_deref(),
                        input.password.as_deref(),
                    )
                {
                    return Err(DocError::encrypted("PDF 已加密，请提供正确的打开密码"));
                }
                let ownerSnapshotOpt = {
                    let mut meta = handle.meta.lock();
                    if meta.totalRefs > 0 {
                        let entry = meta.owners.entry(input.ownerKey.clone()).or_default();
                        entry.recordOpen(true, roReason.clone());
                        let snapshot = entry.clone();
                        meta.totalRefs += 1;
                        meta.lastUsedAt = Instant::now();
                        Some(snapshot)
                    } else {
                        None
                    }
                };
                if let Some(ownerSnapshot) = ownerSnapshotOpt {
                    return Ok(inner.toOpenResultFor(Some(&ownerSnapshot), true));
                }
            }

            self.enforceWorkerBudget(None).await;

            let sessionId = format!("ds_{}", Uuid::new_v4().simple());
            let sessionTempDir = self.tempRoot.join(&sessionId);
            let tempFilePath = sessionTempDir.join("attachment.bin");
            let digest = hexDigest(&input.bytes);
            let byteLen = input.bytes.len() as u64;
            let bytes = input.bytes;
            let tempRootForWrite = self.tempRoot.clone();
            let dirForWrite = sessionTempDir.clone();
            let pathForWrite = tempFilePath.clone();
            let hintName = Some(input.fileName.clone());
            let cancelToken = cancel.cloned();
            let password = input.password.clone();
            let fontCache = Some(self.dataDir.join("fontIndex.json").to_string_lossy().into_owned());
            let baseRev = format!("sha256:{digest}");
            let revForWorker = Some(baseRev.clone());

            let (worker, opened) = tokio::task::spawn_blocking(move || {
                ensurePrivateTempDir(&tempRootForWrite, &dirForWrite)
                    .map_err(|_| DocError::bad("创建附件临时会话目录失败"))?;
                writePrivateFile(&pathForWrite, &bytes)
                    .map_err(|_| DocError::bad("写入附件临时文件失败"))?;
                let mut worker = SessionWorkerClient::spawn()?;
                let out = worker
                    .open(
                        &pathForWrite,
                        WorkerOpenOptions {
                            hintName,
                            readOnly: true,
                            readOnlyReason: Some("协作空间附件会话为只读模式".to_owned()),
                            password,
                            fontCachePath: fontCache,
                            revision: revForWorker,
                        },
                        cancelToken.as_ref(),
                    )
                    .map_err(|err| {
                        let _ = std::fs::remove_dir_all(&dirForWrite);
                        err.intoDocError()
                    })?;
                Ok::<_, DocError>((worker, out))
            })
            .await
            .map_err(|_| DocError::unavailable())??;

            let heapBytes = opened.heapBytes;
            let capabilities = DocCapabilities {
                canPreview: opened.canPreview,
                canEditInPlace: false,
                canExport: opened.canExport,
                canSearch: opened.canSearch,
                readOnlyReason: opened.readOnlyReason.or_else(|| roReason.clone()),
                roundtripBlockers: opened.roundtripBlockers,
            };

            let mut ownerState = OwnerRefState::default();
            ownerState.recordOpen(true, roReason.clone());

            let extraTempDir = sessionTempDir.clone();
            let inner = SessionInner {
                sessionId: sessionId.clone(),
                sessionTempDir,
                source: BackingSource::ReadOnlyAttachment {
                    attachmentKey: input.attachmentKey.clone(),
                    fileName: input.fileName,
                    tempFilePath,
                },
                snapshotPath: None,
                format: opened.format,
                kind: opened.kind,
                tileSize: opened.tileSize,
                sizeBytes: byteLen,
                baseRevision: baseRev,
                lastDiskSize: byteLen,
                lastDiskModifiedMs: 0,
                sessionVersion: 0,
                capabilities,
                partCount: opened.partCount,
                pageCount: opened.pageCount,
                docProps: opened.docProps,
                encrypted: opened.encrypted || input.password.is_some(),
                password: input.password,
                opLog: DocOpLog::new(),
                lastCrashOpFingerprint: None,
                worker: Some(worker),
            };
            let openResult = inner.toOpenResultFor(Some(&ownerState), false);

            let mut owners = HashMap::new();
            owners.insert(input.ownerKey.clone(), ownerState);
            let handle = Arc::new(SessionHandle {
                sessionId: sessionId.clone(),
                meta: SyncMutex::new(SessionMetaState {
                    owners,
                    totalRefs: 1,
                    lastUsedAt: Instant::now(),
                    lastHeapBytes: heapBytes,
                    hasResidentWorker: true,
                    dirty: false,
                    canonicalWorkspacePath: None,
                    workspaceRoot: None,
                    relPath: None,
                }),
                inner: AsyncMutex::new(inner),
            });

            // 附件二次竞态检查：并发打开同一附件时复用胜出会话并清理多余子进程与临时目录
            let raceWinner = {
                let mut reg = self.registry.lock();
                if let Some(winnerId) = reg.byAttachmentKey.get(&input.attachmentKey).cloned()
                    && let Some(winnerHandle) = reg.byId.get(&winnerId).cloned()
                {
                    let mut meta = winnerHandle.meta.lock();
                    if meta.totalRefs > 0 {
                        let entry = meta.owners.entry(input.ownerKey).or_default();
                        entry.recordOpen(true, roReason);
                        let ownerSnapshot = entry.clone();
                        meta.totalRefs += 1;
                        meta.lastUsedAt = Instant::now();
                        drop(meta);
                        Some((winnerHandle, ownerSnapshot))
                    } else {
                        reg.byAttachmentKey
                            .insert(input.attachmentKey, sessionId.clone());
                        reg.byId.insert(sessionId, Arc::clone(&handle));
                        None
                    }
                } else {
                    reg.byAttachmentKey
                        .insert(input.attachmentKey, sessionId.clone());
                    reg.byId.insert(sessionId, Arc::clone(&handle));
                    None
                }
            };

            if let Some((winner, ownerSnapshot)) = raceWinner {
                let extraWorker = handle.inner.lock().await.takeWorker();
                let _ = tokio::task::spawn_blocking(move || {
                    if let Some(w) = extraWorker {
                        w.shutdown();
                    }
                    let _ = std::fs::remove_dir_all(&extraTempDir);
                })
                .await;
                let res = winner
                    .inner
                    .lock()
                    .await
                    .toOpenResultFor(Some(&ownerSnapshot), true);
                return Ok(res);
            }

            Ok(openResult)
        }
    }

    /// 以只读方式打开指定本机文件（如 Science 外部 Zotero PDF，按 `sourceKey` 复用会话）。
    pub async fn openReadOnlyPath(
        &self,
        input: OpenReadOnlyPathInput,
        cancel: Option<&CancellationToken>,
    ) -> Result<DocOpenResult, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (input, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持原生文档会话",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let roReason = input
                .readOnlyReason
                .clone()
                .or_else(|| Some("外部文档会话为只读模式".to_owned()));
            let existingHandle = {
                let reg = self.registry.lock();
                reg.byAttachmentKey
                    .get(&input.sourceKey)
                    .and_then(|id| reg.byId.get(id).cloned())
            };
            if let Some(handle) = existingHandle {
                let inner = handle.inner.lock().await;
                if inner.encrypted
                    && !constantTimePasswordMatches(
                        inner.password.as_deref(),
                        input.password.as_deref(),
                    )
                {
                    return Err(DocError::encrypted("PDF 已加密，请提供正确的打开密码"));
                }
                let ownerSnapshotOpt = {
                    let mut meta = handle.meta.lock();
                    if meta.totalRefs > 0 {
                        let entry = meta.owners.entry(input.ownerKey.clone()).or_default();
                        entry.recordOpen(true, roReason.clone());
                        let snapshot = entry.clone();
                        meta.totalRefs += 1;
                        meta.lastUsedAt = Instant::now();
                        Some(snapshot)
                    } else {
                        None
                    }
                };
                if let Some(ownerSnapshot) = ownerSnapshotOpt {
                    return Ok(inner.toOpenResultFor(Some(&ownerSnapshot), true));
                }
            }

            let rawPath = input.filePath.clone();
            let (canonicalPath, digest, byteLen, mtimeMs) =
                tokio::task::spawn_blocking(move || -> Result<_, DocError> {
                    let canon = coda_core::path::canonicalizePath(&rawPath).unwrap_or(rawPath);
                    let meta = std::fs::metadata(&canon)
                        .map_err(|_| DocError::notFound("目标文档不存在或无法访问"))?;
                    if !meta.is_file() {
                        return Err(DocError::bad("目标路径不是普通文件"));
                    }
                    let mut file =
                        File::open(&canon).map_err(|_| DocError::bad("无法打开目标文档文件"))?;
                    let mut hasher = Sha256::new();
                    let mut buf = [0u8; 64 * 1024];
                    loop {
                        use std::io::Read as _;
                        let n = file
                            .read(&mut buf)
                            .map_err(|_| DocError::bad("读取文档内容失败"))?;
                        if n == 0 {
                            break;
                        }
                        hasher.update(&buf[..n]);
                    }
                    let hash = hasher.finalize();
                    let mut hex = String::with_capacity(64);
                    const hexChars: &[u8; 16] = b"0123456789abcdef";
                    for b in hash {
                        hex.push(hexChars[(b >> 4) as usize] as char);
                        hex.push(hexChars[(b & 0x0f) as usize] as char);
                    }
                    let mtime = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    Ok((canon, hex, meta.len(), mtime))
                })
                .await
                .map_err(|_| DocError::unavailable())??;

            self.enforceWorkerBudget(None).await;

            let sessionId = format!("ds_{}", Uuid::new_v4().simple());
            let sessionTempDir = self.tempRoot.join(&sessionId);
            let openPath = canonicalPath.clone();
            let hintName = Some(input.fileName.clone());
            let cancelToken = cancel.cloned();
            let password = input.password.clone();
            let fontCache = Some(
                self.dataDir
                    .join("fontIndex.json")
                    .to_string_lossy()
                    .into_owned(),
            );
            let baseRev = format!("sha256:{digest}");
            let revForWorker = Some(baseRev.clone());
            let roForWorker = roReason.clone();

            let (worker, opened) = tokio::task::spawn_blocking(move || {
                let mut worker = SessionWorkerClient::spawn()?;
                let out = worker
                    .open(
                        &openPath,
                        WorkerOpenOptions {
                            hintName,
                            readOnly: true,
                            readOnlyReason: roForWorker,
                            password,
                            fontCachePath: fontCache,
                            revision: revForWorker,
                        },
                        cancelToken.as_ref(),
                    )
                    .map_err(WorkerCallError::intoDocError)?;
                Ok::<_, DocError>((worker, out))
            })
            .await
            .map_err(|_| DocError::unavailable())??;

            let heapBytes = opened.heapBytes;
            let capabilities = DocCapabilities {
                canPreview: opened.canPreview,
                canEditInPlace: false,
                canExport: opened.canExport,
                canSearch: opened.canSearch,
                readOnlyReason: opened.readOnlyReason.or_else(|| roReason.clone()),
                roundtripBlockers: opened.roundtripBlockers,
            };

            let mut ownerState = OwnerRefState::default();
            ownerState.recordOpen(true, roReason.clone());

            let inner = SessionInner {
                sessionId: sessionId.clone(),
                sessionTempDir,
                source: BackingSource::ReadOnlyPath {
                    sourceKey: input.sourceKey.clone(),
                    fileName: input.fileName,
                    canonicalPath,
                },
                snapshotPath: None,
                format: opened.format,
                kind: opened.kind,
                tileSize: opened.tileSize,
                sizeBytes: byteLen,
                baseRevision: baseRev,
                lastDiskSize: byteLen,
                lastDiskModifiedMs: mtimeMs,
                sessionVersion: 0,
                capabilities,
                partCount: opened.partCount,
                pageCount: opened.pageCount,
                docProps: opened.docProps,
                encrypted: opened.encrypted || input.password.is_some(),
                password: input.password,
                opLog: DocOpLog::new(),
                lastCrashOpFingerprint: None,
                worker: Some(worker),
            };
            let openResult = inner.toOpenResultFor(Some(&ownerState), false);

            let mut owners = HashMap::new();
            owners.insert(input.ownerKey.clone(), ownerState);
            let handle = Arc::new(SessionHandle {
                sessionId: sessionId.clone(),
                meta: SyncMutex::new(SessionMetaState {
                    owners,
                    totalRefs: 1,
                    lastUsedAt: Instant::now(),
                    lastHeapBytes: heapBytes,
                    hasResidentWorker: true,
                    dirty: false,
                    canonicalWorkspacePath: None,
                    workspaceRoot: None,
                    relPath: None,
                }),
                inner: AsyncMutex::new(inner),
            });

            let raceWinner = {
                let mut reg = self.registry.lock();
                if let Some(winnerId) = reg.byAttachmentKey.get(&input.sourceKey).cloned()
                    && let Some(winnerHandle) = reg.byId.get(&winnerId).cloned()
                {
                    let mut meta = winnerHandle.meta.lock();
                    if meta.totalRefs > 0 {
                        let entry = meta.owners.entry(input.ownerKey).or_default();
                        entry.recordOpen(true, roReason);
                        let ownerSnapshot = entry.clone();
                        meta.totalRefs += 1;
                        meta.lastUsedAt = Instant::now();
                        drop(meta);
                        Some((winnerHandle, ownerSnapshot))
                    } else {
                        reg.byAttachmentKey
                            .insert(input.sourceKey, sessionId.clone());
                        reg.byId.insert(sessionId, Arc::clone(&handle));
                        None
                    }
                } else {
                    reg.byAttachmentKey
                        .insert(input.sourceKey, sessionId.clone());
                    reg.byId.insert(sessionId, Arc::clone(&handle));
                    None
                }
            };

            if let Some((winner, ownerSnapshot)) = raceWinner {
                if let Some(extraWorker) = handle.inner.lock().await.takeWorker() {
                    let _ = tokio::task::spawn_blocking(move || extraWorker.shutdown()).await;
                }
                let res = winner
                    .inner
                    .lock()
                    .await
                    .toOpenResultFor(Some(&ownerSnapshot), true);
                return Ok(res);
            }

            Ok(openResult)
        }
    }

    /// 释放会话引用；若为最后一个引用且存在未保存改动且 `force == false`，返回 `409 UNSAVED_CHANGES`。
    pub async fn closeSession(
        &self,
        ownerKey: &str,
        sessionId: &str,
        force: bool,
    ) -> Result<DocCloseResult, DocError> {
        self.closeSessionRef(ownerKey, sessionId, force, false).await
    }

    pub async fn closeSessionRef(
        &self,
        ownerKey: &str,
        sessionId: &str,
        force: bool,
        preview: bool,
    ) -> Result<DocCloseResult, DocError> {
        let handle = self.requireOwnedSession(ownerKey, sessionId)?;
        let mut inner = handle.inner.lock().await;
        let dirty = inner.opLog.isDirty();

        // 在 inner -> registry -> meta 锁顺序下原子递减并在归零时摘表，避免并发 open 拿到垂死会话
        let (shouldDestroy, remaining) = {
            let mut reg = self.registry.lock();
            let mut meta = handle.meta.lock();
            let totalRefsNow = meta.totalRefs;
            let editors = meta.editorRefs();
            let Some(ownerState) = meta.owners.get_mut(ownerKey) else {
                return Err(DocError::forbidden("当前会话不属于该调用方"));
            };
            if ownerState.total() == 0 || (preview && ownerState.readOnlyRefs == 0) {
                return Err(DocError::forbidden("当前会话不属于该调用方"));
            }
            let lastEditor = !preview && !ownerKey.starts_with("agent:")
                && ownerState.canWrite() && editors == 1;
            if (totalRefsNow == 1 || lastEditor) && dirty && !force {
                return Err(DocError::conflict(
                    "UNSAVED_CHANGES",
                    "文档有未保存改动，请先保存或确认放弃修改后再关闭",
                )
                .withData(json!({ "dirty": true })));
            }
            ownerState.recordClose(preview);
            if ownerState.total() == 0 {
                meta.owners.remove(ownerKey);
            }
            meta.totalRefs = meta.totalRefs.saturating_sub(1);
            let destroy = meta.totalRefs == 0;
            if destroy {
                if reg
                    .byId
                    .get(sessionId)
                    .is_some_and(|h| Arc::ptr_eq(h, &handle))
                {
                    reg.byId.remove(sessionId);
                }
                match &inner.source {
                    BackingSource::WorkspaceFile { canonicalPath, .. } => {
                        if reg
                            .byCanonicalPath
                            .get(canonicalPath)
                            .map(String::as_str)
                            == Some(sessionId)
                        {
                            reg.byCanonicalPath.remove(canonicalPath);
                        }
                    }
                    BackingSource::ReadOnlyAttachment { attachmentKey, .. }
                    | BackingSource::ReadOnlyPath {
                        sourceKey: attachmentKey,
                        ..
                    } => {
                        if reg
                            .byAttachmentKey
                            .get(attachmentKey)
                            .map(String::as_str)
                            == Some(sessionId)
                        {
                            reg.byAttachmentKey.remove(attachmentKey);
                        }
                    }
                }
                meta.hasResidentWorker = false;
                meta.lastHeapBytes = 0;
            }
            (destroy, meta.totalRefs)
        };

        if !shouldDestroy {
            return Ok(DocCloseResult {
                sessionId: sessionId.to_owned(),
                closed: false,
                refCount: remaining,
                hadUnsavedChanges: dirty,
            });
        }

        // 在阻塞线程池中优雅关闭子进程并清理会话临时目录
        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        let workerToStop = inner.takeWorker();
        let tempDirToClean = inner.sessionTempDir.clone();
        let _ = tokio::task::spawn_blocking(move || {
            #[cfg(all(
                feature = "sessionWorker",
                any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
            ))]
            if let Some(worker) = workerToStop {
                worker.shutdown();
            }
            let _ = std::fs::remove_dir_all(&tempDirToClean);
        })
        .await;

        self.events.emit(DocEvent::Closed {
            sessionId: sessionId.to_owned(),
            reason: "closed".to_owned(),
        });

        Ok(DocCloseResult {
            sessionId: sessionId.to_owned(),
            closed: true,
            refCount: 0,
            hadUnsavedChanges: dirty,
        })
    }

    /// 读取视口切片或文档元数据（挂起时自动透明恢复，子进程意外退出自动重建并重放操作日志）。
    pub async fn readRange(
        &self,
        ownerKey: &str,
        sessionId: &str,
        range: Value,
        cancel: Option<&CancellationToken>,
    ) -> Result<Value, DocError> {
        match self
            .readRangeWithBinary(ownerKey, sessionId, range, false, cancel)
            .await?
        {
            DocRangeOutput::Json(v) => Ok(v),
            DocRangeOutput::Binary { bytes, .. } => Ok(json!({ "sizeBytes": bytes.len() })),
        }
    }

    /// 读取视口切片（支持二进制 `EXVP` 帧直出）。
    pub async fn readRangeWithBinary(
        &self,
        ownerKey: &str,
        sessionId: &str,
        range: Value,
        binary: bool,
        cancel: Option<&CancellationToken>,
    ) -> Result<DocRangeOutput, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (ownerKey, sessionId, range, binary, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持原生文档会话",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let handle = self.requireOwnedSession(ownerKey, sessionId)?;
            handle.touch();
            let mut inner = handle.inner.lock().await;
            self.ensureWorkerResident(&handle, &mut inner, cancel)
                .await?;

            for attempt in 0..2 {
                let reqRange = range.clone();
                let cancelTok = cancel.cloned();
                let mut worker = inner.worker.take().ok_or_else(DocError::unavailable)?;
                let (workerBack, callRes) = tokio::task::spawn_blocking(move || {
                    let res = worker.readRangeWithBinary(reqRange, binary, cancelTok.as_ref());
                    (worker, res)
                })
                .await
                .map_err(|_| DocError::unavailable())?;

                match callRes {
                    Ok((val, bytes)) => {
                        let heap = workerBack.lastHeapBytes();
                        inner.worker = Some(workerBack);
                        handle.meta.lock().lastHeapBytes = heap;
                        if binary && !bytes.is_empty() {
                            let contentType = val
                                .get("contentType")
                                .and_then(Value::as_str)
                                .unwrap_or("application/octet-stream")
                                .to_owned();
                            return Ok(DocRangeOutput::Binary { contentType, bytes });
                        }
                        return Ok(DocRangeOutput::Json(val));
                    }
                    Err(WorkerCallError::Doc(err)) => {
                        return Err(self
                            .finishWorkerDocError(&handle, &mut inner, workerBack, err)
                            .await);
                    }
                    Err(WorkerCallError::Crashed { oom, detail }) => {
                        drop(workerBack);
                        handle.meta.lock().hasResidentWorker = false;
                        handle.meta.lock().lastHeapBytes = 0;
                        if oom || attempt == 1 {
                            self.events.emit(DocEvent::WorkerLost {
                                sessionId: inner.sessionId.clone(),
                                reason: detail.clone(),
                            });
                            return Err(WorkerCallError::Crashed { oom, detail }.intoDocError());
                        }
                        self.recoverCrashedWorker(&handle, &mut inner, &detail, cancel)
                            .await?;
                    }
                }
            }
            Err(DocError::unavailableRetry(1000))
        }
    }

    /// 读取内嵌媒体资源（禁止 SVG / HTML，二进制直出）。
    pub async fn readAsset(
        &self,
        ownerKey: &str,
        sessionId: &str,
        assetId: &str,
        cancel: Option<&CancellationToken>,
    ) -> Result<DocAssetResult, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (ownerKey, sessionId, assetId, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持原生文档会话",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let handle = self.requireOwnedSession(ownerKey, sessionId)?;
            handle.touch();
            let mut inner = handle.inner.lock().await;
            self.ensureWorkerResident(&handle, &mut inner, cancel)
                .await?;

            for attempt in 0..2 {
                let idOwned = assetId.to_owned();
                let cancelTok = cancel.cloned();
                let mut worker = inner.worker.take().ok_or_else(DocError::unavailable)?;
                let (workerBack, callRes) = tokio::task::spawn_blocking(move || {
                    let res = worker.readAsset(&idOwned, cancelTok.as_ref());
                    (worker, res)
                })
                .await
                .map_err(|_| DocError::unavailable())?;

                match callRes {
                    Ok(asset) => {
                        let heap = workerBack.lastHeapBytes();
                        inner.worker = Some(workerBack);
                        handle.meta.lock().lastHeapBytes = heap;
                        return Ok(DocAssetResult {
                            contentType: asset.contentType,
                            bytes: asset.bytes,
                        });
                    }
                    Err(WorkerCallError::Doc(err)) => {
                        return Err(self
                            .finishWorkerDocError(&handle, &mut inner, workerBack, err)
                            .await);
                    }
                    Err(WorkerCallError::Crashed { oom, detail }) => {
                        drop(workerBack);
                        handle.meta.lock().hasResidentWorker = false;
                        handle.meta.lock().lastHeapBytes = 0;
                        if oom || attempt == 1 {
                            self.events.emit(DocEvent::WorkerLost {
                                sessionId: inner.sessionId.clone(),
                                reason: detail.clone(),
                            });
                            return Err(WorkerCallError::Crashed { oom, detail }.intoDocError());
                        }
                        self.recoverCrashedWorker(&handle, &mut inner, &detail, cancel)
                            .await?;
                    }
                }
            }
            Err(DocError::unavailableRetry(1000))
        }
    }

    /// 渲染指定页面 Tile 或 0.5× 整页低清预览（二进制直出）。
    pub async fn renderTile(
        &self,
        input: RenderTileInput,
        cancel: Option<&CancellationToken>,
    ) -> Result<DocTileResult, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (input, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持原生文档会话",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let handle = self.requireOwnedSession(&input.ownerKey, &input.sessionId)?;
            handle.touch();
            let mut inner = handle.inner.lock().await;
            self.ensureWorkerResident(&handle, &mut inner, cancel)
                .await?;
            let fallbackRev = inner.baseRevision.clone();

            for attempt in 0..2 {
                let page = input.page;
                let zoom = input.zoom;
                let dpr = input.dpr;
                let tileX = input.tileX;
                let tileY = input.tileY;
                let preview = input.preview;
                let format = input.format.clone();
                let cancelTok = cancel.cloned();
                let mut worker = inner.worker.take().ok_or_else(DocError::unavailable)?;
                let (workerBack, callRes) = tokio::task::spawn_blocking(move || {
                    let res = worker.renderTile(
                        page,
                        zoom,
                        dpr,
                        tileX,
                        tileY,
                        preview,
                        format,
                        cancelTok.as_ref(),
                    );
                    (worker, res)
                })
                .await
                .map_err(|_| DocError::unavailable())?;

                match callRes {
                    Ok(tile) => {
                        let heap = workerBack.lastHeapBytes();
                        inner.worker = Some(workerBack);
                        handle.meta.lock().lastHeapBytes = heap;
                        return Ok(DocTileResult {
                            width: tile.width,
                            height: tile.height,
                            contentType: tile.contentType,
                            revision: if tile.revision.is_empty() {
                                fallbackRev
                            } else {
                                tile.revision
                            },
                            bytes: tile.bytes,
                        });
                    }
                    Err(WorkerCallError::Doc(err)) => {
                        return Err(self
                            .finishWorkerDocError(&handle, &mut inner, workerBack, err)
                            .await);
                    }
                    Err(WorkerCallError::Crashed { oom, detail }) => {
                        drop(workerBack);
                        handle.meta.lock().hasResidentWorker = false;
                        handle.meta.lock().lastHeapBytes = 0;
                        if oom || attempt == 1 {
                            self.events.emit(DocEvent::WorkerLost {
                                sessionId: inner.sessionId.clone(),
                                reason: detail.clone(),
                            });
                            return Err(WorkerCallError::Crashed { oom, detail }.intoDocError());
                        }
                        self.recoverCrashedWorker(&handle, &mut inner, &detail, cancel)
                            .await?;
                    }
                }
            }
            Err(DocError::unavailableRetry(1000))
        }
    }

    /// 渲染单页完整 PNG（供 Agent `docRender` 等多模态审阅场景调用）。
    pub async fn renderPagePng(
        &self,
        ownerKey: &str,
        sessionId: &str,
        page: u32,
        dpi: f32,
        maxEdgePx: u32,
        cancel: Option<&CancellationToken>,
    ) -> Result<DocTileResult, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (ownerKey, sessionId, page, dpi, maxEdgePx, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持原生文档会话",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let handle = self.requireOwnedSession(ownerKey, sessionId)?;
            handle.touch();
            let mut inner = handle.inner.lock().await;
            self.ensureWorkerResident(&handle, &mut inner, cancel)
                .await?;
            let fallbackRev = inner.baseRevision.clone();

            for attempt in 0..2 {
                let cancelTok = cancel.cloned();
                let mut worker = inner.worker.take().ok_or_else(DocError::unavailable)?;
                let (workerBack, callRes) = tokio::task::spawn_blocking(move || {
                    let res = worker.renderPagePng(page, dpi, maxEdgePx, cancelTok.as_ref());
                    (worker, res)
                })
                .await
                .map_err(|_| DocError::unavailable())?;

                match callRes {
                    Ok(tile) => {
                        let heap = workerBack.lastHeapBytes();
                        inner.worker = Some(workerBack);
                        handle.meta.lock().lastHeapBytes = heap;
                        return Ok(DocTileResult {
                            width: tile.width,
                            height: tile.height,
                            contentType: tile.contentType,
                            revision: fallbackRev,
                            bytes: tile.bytes,
                        });
                    }
                    Err(WorkerCallError::Doc(err)) => {
                        return Err(self
                            .finishWorkerDocError(&handle, &mut inner, workerBack, err)
                            .await);
                    }
                    Err(WorkerCallError::Crashed { oom, detail }) => {
                        drop(workerBack);
                        handle.meta.lock().hasResidentWorker = false;
                        handle.meta.lock().lastHeapBytes = 0;
                        if oom || attempt == 1 {
                            self.events.emit(DocEvent::WorkerLost {
                                sessionId: inner.sessionId.clone(),
                                reason: detail.clone(),
                            });
                            return Err(WorkerCallError::Crashed { oom, detail }.intoDocError());
                        }
                        self.recoverCrashedWorker(&handle, &mut inner, &detail, cancel)
                            .await?;
                    }
                }
            }
            Err(DocError::unavailableRetry(1000))
        }
    }

    /// 文档内全文 / 正则检索（对应 `POST /api/docs/search`）。
    pub async fn searchSession(
        &self,
        input: SearchSessionInput,
        cancel: Option<&CancellationToken>,
    ) -> Result<Value, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (input, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持原生文档会话",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let handle = self.requireOwnedSession(&input.ownerKey, &input.sessionId)?;
            handle.touch();
            let mut inner = handle.inner.lock().await;
            self.ensureWorkerResident(&handle, &mut inner, cancel)
                .await?;

            for attempt in 0..2 {
                let query = input.query.clone();
                let regex = input.regex;
                let caseSensitive = input.caseSensitive;
                let maxHits = input.maxHits;
                let cancelTok = cancel.cloned();
                let mut worker = inner.worker.take().ok_or_else(DocError::unavailable)?;
                let (workerBack, callRes) = tokio::task::spawn_blocking(move || {
                    let res =
                        worker.search(&query, regex, caseSensitive, maxHits, cancelTok.as_ref());
                    (worker, res)
                })
                .await
                .map_err(|_| DocError::unavailable())?;

                match callRes {
                    Ok(val) => {
                        let heap = workerBack.lastHeapBytes();
                        inner.worker = Some(workerBack);
                        handle.meta.lock().lastHeapBytes = heap;
                        return Ok(val);
                    }
                    Err(WorkerCallError::Doc(err)) => {
                        return Err(self
                            .finishWorkerDocError(&handle, &mut inner, workerBack, err)
                            .await);
                    }
                    Err(WorkerCallError::Crashed { oom, detail }) => {
                        drop(workerBack);
                        handle.meta.lock().hasResidentWorker = false;
                        handle.meta.lock().lastHeapBytes = 0;
                        if oom || attempt == 1 {
                            self.events.emit(DocEvent::WorkerLost {
                                sessionId: inner.sessionId.clone(),
                                reason: detail.clone(),
                            });
                            return Err(WorkerCallError::Crashed { oom, detail }.intoDocError());
                        }
                        self.recoverCrashedWorker(&handle, &mut inner, &detail, cancel)
                            .await?;
                    }
                }
            }
            Err(DocError::unavailableRetry(1000))
        }
    }

    /// 读取结构化文档检查摘要（供 Agent `docInspect` 使用）。
    pub async fn inspectSession(
        &self,
        ownerKey: &str,
        sessionId: &str,
        cancel: Option<&CancellationToken>,
    ) -> Result<Value, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (ownerKey, sessionId, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持原生文档会话",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let handle = self.requireOwnedSession(ownerKey, sessionId)?;
            handle.touch();
            let mut inner = handle.inner.lock().await;
            self.ensureWorkerResident(&handle, &mut inner, cancel)
                .await?;

            for attempt in 0..2 {
                let cancelTok = cancel.cloned();
                let mut worker = inner.worker.take().ok_or_else(DocError::unavailable)?;
                let (workerBack, callRes) = tokio::task::spawn_blocking(move || {
                    let res = worker.inspect(cancelTok.as_ref());
                    (worker, res)
                })
                .await
                .map_err(|_| DocError::unavailable())?;

                match callRes {
                    Ok(val) => {
                        let heap = workerBack.lastHeapBytes();
                        inner.worker = Some(workerBack);
                        handle.meta.lock().lastHeapBytes = heap;
                        return Ok(val);
                    }
                    Err(WorkerCallError::Doc(err)) => {
                        return Err(self
                            .finishWorkerDocError(&handle, &mut inner, workerBack, err)
                            .await);
                    }
                    Err(WorkerCallError::Crashed { oom, detail }) => {
                        drop(workerBack);
                        handle.meta.lock().hasResidentWorker = false;
                        handle.meta.lock().lastHeapBytes = 0;
                        if oom || attempt == 1 {
                            self.events.emit(DocEvent::WorkerLost {
                                sessionId: inner.sessionId.clone(),
                                reason: detail.clone(),
                            });
                            return Err(WorkerCallError::Crashed { oom, detail }.intoDocError());
                        }
                        self.recoverCrashedWorker(&handle, &mut inner, &detail, cancel)
                            .await?;
                    }
                }
            }
            Err(DocError::unavailableRetry(1000))
        }
    }

    /// 将当前会话（含未保存编辑）导出为目标格式字节流，返回 `(contentType, bytes)`。
    pub async fn exportSession(
        &self,
        ownerKey: &str,
        sessionId: &str,
        targetFormat: &str,
        cancel: Option<&CancellationToken>,
    ) -> Result<(String, Vec<u8>), DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (ownerKey, sessionId, targetFormat, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持原生文档会话导出",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let handle = self.requireOwnedSession(ownerKey, sessionId)?;
            handle.touch();
            let mut inner = handle.inner.lock().await;
            self.ensureWorkerResident(&handle, &mut inner, cancel)
                .await?;

            for attempt in 0..2 {
                let cancelTok = cancel.cloned();
                let fmtOwned = targetFormat.to_owned();
                let mut worker = inner.worker.take().ok_or_else(DocError::unavailable)?;
                let (workerBack, callRes) = tokio::task::spawn_blocking(move || {
                    let res = worker.exportToBytes(&fmtOwned, cancelTok.as_ref());
                    (worker, res)
                })
                .await
                .map_err(|_| DocError::unavailable())?;

                match callRes {
                    Ok(exported) => {
                        let heap = workerBack.lastHeapBytes();
                        inner.worker = Some(workerBack);
                        handle.meta.lock().lastHeapBytes = heap;
                        return Ok(exported);
                    }
                    Err(WorkerCallError::Doc(err)) => {
                        return Err(self
                            .finishWorkerDocError(&handle, &mut inner, workerBack, err)
                            .await);
                    }
                    Err(WorkerCallError::Crashed { oom, detail }) => {
                        drop(workerBack);
                        handle.meta.lock().hasResidentWorker = false;
                        handle.meta.lock().lastHeapBytes = 0;
                        if oom || attempt == 1 {
                            self.events.emit(DocEvent::WorkerLost {
                                sessionId: inner.sessionId.clone(),
                                reason: detail.clone(),
                            });
                            return Err(WorkerCallError::Crashed { oom, detail }.intoDocError());
                        }
                        self.recoverCrashedWorker(&handle, &mut inner, &detail, cancel)
                            .await?;
                    }
                }
            }
            Err(DocError::unavailableRetry(1000))
        }
    }

    /// 在已打开的 PDF 会话隔离进程内提取单组页码为独立纯净 PDF（自动使用会话内存密码与未保存修改）。
    pub async fn extractPdfPagesFromSession(
        &self,
        ownerKey: &str,
        sessionId: &str,
        pages: &[u32],
        cancel: Option<&CancellationToken>,
    ) -> Result<Vec<u8>, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (ownerKey, sessionId, pages, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持隔离 PDF 页面提取",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let handle = self.requireOwnedSession(ownerKey, sessionId)?;
            handle.touch();
            let mut inner = handle.inner.lock().await;
            self.ensureWorkerResident(&handle, &mut inner, cancel)
                .await?;

            for attempt in 0..2 {
                let cancelTok = cancel.cloned();
                let spec = WorkerPdfTransformSpec::ExtractFromSession {
                    pages: pages.to_vec(),
                };
                let mut worker = inner.worker.take().ok_or_else(DocError::unavailable)?;
                let (workerBack, callRes) = tokio::task::spawn_blocking(move || {
                    let res = worker.transformPdfToBytes(spec, cancelTok.as_ref());
                    (worker, res)
                })
                .await
                .map_err(|_| DocError::unavailable())?;

                match callRes {
                    Ok(bytes) => {
                        let heap = workerBack.lastHeapBytes();
                        inner.worker = Some(workerBack);
                        handle.meta.lock().lastHeapBytes = heap;
                        return Ok(bytes);
                    }
                    Err(WorkerCallError::Doc(err)) => {
                        return Err(self
                            .finishWorkerDocError(&handle, &mut inner, workerBack, err)
                            .await);
                    }
                    Err(WorkerCallError::Crashed { oom, detail }) => {
                        drop(workerBack);
                        handle.meta.lock().hasResidentWorker = false;
                        handle.meta.lock().lastHeapBytes = 0;
                        if oom || attempt == 1 {
                            self.events.emit(DocEvent::WorkerLost {
                                sessionId: inner.sessionId.clone(),
                                reason: detail.clone(),
                            });
                            return Err(WorkerCallError::Crashed { oom, detail }.intoDocError());
                        }
                        self.recoverCrashedWorker(&handle, &mut inner, &detail, cancel)
                            .await?;
                    }
                }
            }
            Err(DocError::unavailableRetry(1000))
        }
    }

    /// 启动单个 512 MiB 隔离子进程供磁盘源 PDF 逐组提取或拆分使用（调用完毕后须 `close()`）。
    pub async fn openPdfFileSplitWorker(
        &self,
        filePath: PathBuf,
        password: Option<String>,
    ) -> Result<PdfFileSplitWorker, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (filePath, password);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持隔离 PDF 拆分",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let worker = tokio::task::spawn_blocking(SessionWorkerClient::spawn)
                .await
                .map_err(|_| DocError::unavailable())??;
            Ok(PdfFileSplitWorker {
                worker: Some(worker),
                filePath,
                password,
            })
        }
    }

    /// 在 512 MiB 隔离子进程内从磁盘源 PDF 提取单组页码。
    pub async fn extractPdfPagesFromFile(
        &self,
        filePath: &Path,
        password: Option<&str>,
        pages: &[u32],
        cancel: Option<&CancellationToken>,
    ) -> Result<Vec<u8>, DocError> {
        let mut splitWorker = self
            .openPdfFileSplitWorker(filePath.to_path_buf(), password.map(str::to_owned))
            .await?;
        let res = splitWorker.extractRange(pages.to_vec(), cancel).await;
        splitWorker.close().await;
        res
    }

    /// 在 512 MiB 隔离子进程内合并多份 PDF（支持已打开会话与磁盘文件混合；已解锁加密会话自动复用内存密码）。
    pub async fn mergePdfSources(
        &self,
        ownerKey: &str,
        sources: Vec<PdfMergeSourceInput>,
        cancel: Option<&CancellationToken>,
    ) -> Result<Vec<u8>, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (ownerKey, sources, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持隔离 PDF 合并",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            if sources.len() < 2 || sources.len() > 64 {
                return Err(DocError::bad("合并源 PDF 数量须在 2–64 之间"));
            }
            let mergeDir = self
                .tempRoot
                .join(format!("merge-{}", Uuid::new_v4().simple()));
            let tempRootForMerge = self.tempRoot.clone();
            let mergeDirForCreate = mergeDir.clone();
            tokio::task::spawn_blocking(move || {
                ensurePrivateTempDir(&tempRootForMerge, &mergeDirForCreate)
            })
            .await
            .map_err(|_| DocError::unavailable())?
            .map_err(|_| DocError::bad("创建 PDF 合并临时目录失败"))?;

            struct MergeTempCleanup(PathBuf);
            impl Drop for MergeTempCleanup {
                fn drop(&mut self) {
                    let _ = std::fs::remove_dir_all(&self.0);
                }
            }
            let _cleanupGuard = MergeTempCleanup(mergeDir.clone());

            let mut workerSources: Vec<WorkerPdfMergeSource> = Vec::with_capacity(sources.len());
            for (idx, src) in sources.into_iter().enumerate() {
                match src.source {
                    PdfMergeSourceRef::Session { sessionId } => {
                        let handle = self.requireOwnedSession(ownerKey, &sessionId)?;
                        let sessionPassword = {
                            let inner = handle.inner.lock().await;
                            inner.password.clone()
                        };
                        let (_, bytes) = self
                            .exportSession(ownerKey, &sessionId, "pdf", cancel)
                            .await?;
                        let tmpFile = mergeDir.join(format!("src-{idx}.pdf"));
                        let tmpForWrite = tmpFile.clone();
                        tokio::task::spawn_blocking(move || writePrivateFile(&tmpForWrite, &bytes))
                            .await
                            .map_err(|_| DocError::unavailable())?
                            .map_err(|_| DocError::bad("写入 PDF 合并暂存源失败"))?;
                        workerSources.push(WorkerPdfMergeSource {
                            filePath: tmpFile.to_string_lossy().into_owned(),
                            password: src.password.or(sessionPassword),
                            pages: src.pages,
                        });
                    }
                    PdfMergeSourceRef::File { filePath } => {
                        workerSources.push(WorkerPdfMergeSource {
                            filePath: filePath.to_string_lossy().into_owned(),
                            password: src.password,
                            pages: src.pages,
                        });
                    }
                }
            }

            let cancelTok = cancel.cloned();
            tokio::task::spawn_blocking(move || -> Result<Vec<u8>, DocError> {
                let mut worker = SessionWorkerClient::spawn()?;
                let out = worker
                    .transformPdfToBytes(
                        WorkerPdfTransformSpec::MergeFiles {
                            sources: workerSources,
                        },
                        cancelTok.as_ref(),
                    )
                    .map_err(WorkerCallError::intoDocError);
                worker.shutdown();
                out
            })
            .await
            .map_err(|_| DocError::unavailable())?
        }
    }

    /// 在单会话单一写者队列中提交编辑操作（支持 `setDocProps` / `undo` / `redo`、事务合并与崩溃重放）。
    pub async fn patchSession(
        &self,
        input: PatchSessionInput,
        cancel: Option<&CancellationToken>,
    ) -> Result<DocPatchResult, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (input, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持原生文档会话",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            if input.ops.is_empty() {
                return Err(DocError::bad("编辑操作列表不能为空"));
            }
            let handle = self.requireOwnedSession(&input.ownerKey, &input.sessionId)?;
            handle.touch();
            let mut inner = handle.inner.lock().await;

            let ownerState = handle.ownerState(&input.ownerKey);
            if inner.isReadOnly() {
                return Err(DocError::forbidden(
                    inner
                        .capabilities
                        .readOnlyReason
                        .clone()
                        .unwrap_or_else(|| "当前文档为只读模式，无法编辑".to_owned()),
                ));
            }
            if !ownerState.as_ref().is_some_and(OwnerRefState::canWrite) {
                return Err(DocError::forbidden(
                    ownerState
                        .and_then(|s| s.readOnlyReason)
                        .unwrap_or_else(|| "当前会话以只读模式打开，无法编辑".to_owned()),
                ));
            }
            if input.requireEditor && handle.meta.lock().editorRefs() == 0 {
                return Err(DocError::conflict("SESSION_VERSION", "目标编辑器已关闭，请重新读取文档"));
            }
            if input.sessionVersion != inner.sessionVersion {
                return Err(DocError::conflict(
                    "SESSION_VERSION",
                    "会话版本已过期，请同步最新事件后重试",
                )
                .withData(json!({ "currentSessionVersion": inner.sessionVersion })));
            }

            // 首次编辑时建立私有会话快照并令子进程切换到快照读取，防止外部改盘混入写回
            self.ensureSessionSnapshot(&handle, &mut inner, cancel)
                .await?;
            self.ensureWorkerResident(&handle, &mut inner, cancel)
                .await?;

            // 判断是控制操作（Undo / Redo）还是数据编辑操作
            let isUndoOnly = input.ops.len() == 1 && matches!(input.ops[0], DocOp::Undo);
            let isRedoOnly = input.ops.len() == 1 && matches!(input.ops[0], DocOp::Redo);
            if input.ops.len() > 1
                && input
                    .ops
                    .iter()
                    .any(|o| matches!(o, DocOp::Undo | DocOp::Redo))
            {
                return Err(DocError::bad("undo / redo 操作不可与其它编辑操作混在同一批次提交"));
            }

            let (affected, recalc) = if isUndoOnly {
                let Some(targetOps) = inner.opLog.previewUndoOps() else {
                    return Ok(DocPatchResult {
                        sessionId: inner.sessionId.clone(),
                        sessionVersion: inner.sessionVersion,
                        affected: Vec::new(),
                        docProps: inner.docProps.clone(),
                        dirty: inner.opLog.isDirty(),
                        canUndo: inner.opLog.canUndo(),
                        canRedo: inner.opLog.canRedo(),
                        recalc: None,
                    });
                };
                let replayOut = self
                    .runWorkerReplay(&handle, &mut inner, &targetOps, cancel)
                    .await?;
                inner.opLog.commitUndo();
                inner.docProps = replayOut.docProps;
                (replayOut.affected, replayOut.recalc)
            } else if isRedoOnly {
                let Some(targetOps) = inner.opLog.previewRedoOps() else {
                    return Ok(DocPatchResult {
                        sessionId: inner.sessionId.clone(),
                        sessionVersion: inner.sessionVersion,
                        affected: Vec::new(),
                        docProps: inner.docProps.clone(),
                        dirty: inner.opLog.isDirty(),
                        canUndo: inner.opLog.canUndo(),
                        canRedo: inner.opLog.canRedo(),
                        recalc: None,
                    });
                };
                let replayOut = self
                    .runWorkerReplay(&handle, &mut inner, &targetOps, cancel)
                    .await?;
                inner.opLog.commitRedo();
                inner.docProps = replayOut.docProps;
                (replayOut.affected, replayOut.recalc)
            } else {
                let committed: Vec<CommittedOp> = input
                    .ops
                    .into_iter()
                    .map(|op| match op {
                        DocOp::SetDocProps(p) => CommittedOp::SetDocProps(p),
                        DocOp::Custom(v) => CommittedOp::Custom(v),
                        DocOp::Undo | DocOp::Redo => unreachable!("checked above"),
                    })
                    .collect();
                let batchFp = committed
                    .iter()
                    .map(CommittedOp::fingerprint)
                    .collect::<Vec<_>>()
                    .join("|");
                let patchOut = self
                    .runWorkerPatchWithCrashGuard(&handle, &mut inner, &committed, &batchFp, cancel)
                    .await?;
                inner.lastCrashOpFingerprint = None;
                inner.docProps = patchOut.docProps;
                inner
                    .opLog
                    .pushBatch(input.transaction.as_deref(), input.origin.clone(), committed);
                (patchOut.affected, patchOut.recalc)
            };

            inner.sessionVersion += 1;
            if inner.kind == "pdf" && inner.docProps.pages.is_some() {
                inner.pageCount = inner.docProps.pages;
            }
            let dirty = inner.opLog.isDirty();
            handle.meta.lock().dirty = dirty;

            self.events.emit(DocEvent::Changed {
                sessionId: inner.sessionId.clone(),
                sessionVersion: inner.sessionVersion,
                origin: input.origin.eventOrigin(),
                toolCallId: input.origin.toolCallId(),
                affected: affected.clone(),
            });
            if let Some(ref rc) = recalc
                && let Some(arr) = rc.get("recalculated").and_then(Value::as_array)
                && !arr.is_empty()
            {
                self.events.emit(DocEvent::Recalculated {
                    sessionId: inner.sessionId.clone(),
                    ranges: arr.clone(),
                });
            }

            Ok(DocPatchResult {
                sessionId: inner.sessionId.clone(),
                sessionVersion: inner.sessionVersion,
                affected,
                docProps: inner.docProps.clone(),
                dirty,
                canUndo: inner.opLog.canUndo(),
                canRedo: inner.opLog.canRedo(),
                recalc,
            })
        }
    }

    /// 保存文档会话（租约校验 + 首次原件备份 + 写锁内 SHA-256 CAS + 流式原子写入 + 更新新快照）。
    pub async fn saveSession(
        &self,
        input: SaveSessionInput,
        cancel: Option<&CancellationToken>,
    ) -> Result<DocSaveResult, DocError> {
        #[cfg(not(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        )))]
        {
            let _ = (input, cancel);
            Err(DocError::new(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持原生文档会话",
            ))
        }

        #[cfg(all(
            feature = "sessionWorker",
            any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
        ))]
        {
            let handle = self.requireOwnedSession(&input.ownerKey, &input.sessionId)?;
            handle.touch();
            let mut inner = handle.inner.lock().await;

            if input.expectedSessionVersion.is_some_and(|version| version != inner.sessionVersion) {
                return Err(DocError::conflict("SESSION_VERSION", "文档在提交后发生变化，已停止自动保存"));
            }
            let (workspaceRoot, sourceRelPath, canonicalSourcePath) = match &inner.source {
                BackingSource::WorkspaceFile {
                    workspaceRoot,
                    relPath,
                    canonicalPath,
                } => (workspaceRoot.clone(), relPath.clone(), canonicalPath.clone()),
                BackingSource::ReadOnlyAttachment { .. }
                | BackingSource::ReadOnlyPath { .. } => {
                    return Err(DocError::forbidden("当前只读文档会话不支持直接保存"));
                }
            };

            let ownerState = handle.ownerState(&input.ownerKey);
            if matches!(input.mode, DocSaveMode::InPlace) {
                if inner.isReadOnly() {
                    return Err(DocError::forbidden(
                        inner
                            .capabilities
                            .readOnlyReason
                            .clone()
                            .unwrap_or_else(|| "当前文档为只读模式，无法原位保存".to_owned()),
                    ));
                }
                if !ownerState.as_ref().is_some_and(OwnerRefState::canWrite) {
                    return Err(DocError::forbidden(
                        ownerState
                            .and_then(|s| s.readOnlyReason)
                            .unwrap_or_else(|| "当前会话以只读模式打开，无法原位保存".to_owned()),
                    ));
                }
                if !input.acceptLossy && !inner.capabilities.roundtripBlockers.is_empty() {
                    return Err(DocError::conflict(
                        "LOSSY_ROUNDTRIP_BLOCKED",
                        "文档包含无法完全无损写回的特性，请确认继续或另存为副本",
                    )
                    .withData(json!({ "blockers": inner.capabilities.roundtripBlockers })));
                }
            }

            let targetRelPath = match input.mode {
                DocSaveMode::InPlace => sourceRelPath.clone(),
                DocSaveMode::SaveAs => {
                    let target = input
                        .targetPath
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| DocError::bad("另存为必须提供目标路径 targetPath"))?;
                    target.to_owned()
                }
            };

            // 确保已有当前基线快照（原件备份以快照作为输入，避免锁内再读目标文件）
            self.ensureSessionSnapshot(&handle, &mut inner, cancel)
                .await?;
            self.ensureWorkerResident(&handle, &mut inner, cancel)
                .await?;

            let targetFormat = match input.mode {
                DocSaveMode::InPlace => None,
                DocSaveMode::SaveAs => Path::new(&targetRelPath)
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(str::to_ascii_lowercase)
                    .filter(|s| !s.is_empty()),
            };

            let saveModeStr = match input.mode {
                DocSaveMode::InPlace => "inPlace",
                DocSaveMode::SaveAs => "saveAs",
            };

            // 子进程流式写出到私有暂存文件（不在宿主内存拼整包；PDF 原位常规编辑仅产出增量尾段）
            let stagePath = inner
                .sessionTempDir
                .join(format!("stage-{}.tmp", Uuid::new_v4().simple()));
            let serializeOut = self
                .serializeWorkerToFile(
                    &handle,
                    &mut inner,
                    &stagePath,
                    targetFormat.as_deref(),
                    Some(saveModeStr),
                    input.acceptLossy,
                    cancel,
                )
                .await?;

            if serializeOut.mode == WorkerSerializeMode::Unchanged {
                let stageForDel = stagePath.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = std::fs::remove_file(&stageForDel);
                })
                .await;
                return Ok(DocSaveResult {
                    sessionId: inner.sessionId.clone(),
                    revision: inner.baseRevision.clone(),
                    sizeBytes: inner.sizeBytes,
                    savedPath: targetRelPath,
                    backupPath: None,
                    backupWarning: None,
                });
            }

            // 安全写回工作区（租约校验 → 原件备份 → WriteQueue(Write) CAS 增量追加或流式原子替换）
            let snapshotPath = inner
                .snapshotPath
                .clone()
                .ok_or_else(|| DocError::bad("文档会话快照缺失"))?;
            let expectedSha = stripRevisionPrefix(&inner.baseRevision).to_owned();
            let dataDir = self.dataDir.clone();
            let wsForWrite = workspaceRoot.clone();
            let relForWrite = targetRelPath.clone();
            let canonForWrite = canonicalSourcePath.clone();
            let stageForWrite = stagePath.clone();
            let snapForWrite = snapshotPath.clone();
            let leaseClient = input.leaseClient.clone();
            let mode = input.mode;
            let overwriteSaveAs = input.overwriteSaveAs;
            let isAppendMode = serializeOut.mode == WorkerSerializeMode::Append
                && matches!(input.mode, DocSaveMode::InPlace);

            let writeRes = tokio::task::spawn_blocking(move || {
                if isAppendMode {
                    let tailBytes = std::fs::read(&stageForWrite)
                        .map_err(|_| DocError::bad("读取 PDF 增量保存尾段失败"))?;
                    appendTailToWorkspaceFile(SafeAppendParams {
                        workspaceRoot: &wsForWrite,
                        targetRelPath: &relForWrite,
                        canonicalSourcePath: &canonForWrite,
                        leaseClient: leaseClient.as_deref(),
                        expectedBaseSha256: &expectedSha,
                        snapshotFilePath: &snapForWrite,
                        tailBytes: &tailBytes,
                        dataDir: &dataDir,
                    })
                } else {
                    saveStagedFileToWorkspace(SafeWriteParams {
                        workspaceRoot: &wsForWrite,
                        targetRelPath: &relForWrite,
                        canonicalSourcePath: &canonForWrite,
                        leaseClient: leaseClient.as_deref(),
                        mode,
                        overwriteSaveAs,
                        expectedBaseSha256: &expectedSha,
                        snapshotFilePath: &snapForWrite,
                        stagedFilePath: &stageForWrite,
                        dataDir: &dataDir,
                    })
                }
            })
            .await
            .map_err(|_| DocError::unavailable())?;

            let outcome = match writeRes {
                Ok(out) => out,
                Err(err) => {
                    let stageForDel = stagePath.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = std::fs::remove_file(&stageForDel);
                    })
                    .await;
                    return Err(err);
                }
            };

            // 原位保存成功：生成全新唯一快照文件名并先令子进程重绑（释放旧句柄），随后再删旧快照（兼容 Windows 文件共享锁）
            if matches!(input.mode, DocSaveMode::InPlace) {
                let oldSnapshotPath = inner.snapshotPath.clone();
                let newSnapshotPath = inner
                    .sessionTempDir
                    .join(format!("snapshot-{}.bin", Uuid::new_v4().simple()));
                let stageForMove = stagePath.clone();
                let newSnapForMove = newSnapshotPath.clone();
                let oldSnapForAppend = oldSnapshotPath.clone();
                let moved = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
                    if isAppendMode {
                        let Some(ref oldSnap) = oldSnapForAppend else {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::NotFound,
                                "旧会话快照缺失",
                            ));
                        };
                        #[cfg(target_os = "linux")]
                        {
                            let mut src = File::open(oldSnap)?;
                            let mut dst = createPrivateFile(&newSnapForMove)?;
                            std::io::copy(&mut src, &mut dst)?;
                            let tail = std::fs::read(&stageForMove)?;
                            dst.write_all(&tail)?;
                            dst.flush()?;
                            let _ = std::fs::remove_file(&stageForMove);
                            Ok(())
                        }
                        #[cfg(not(target_os = "linux"))]
                        {
                            std::fs::copy(oldSnap, &newSnapForMove)?;
                            let tail = std::fs::read(&stageForMove)?;
                            let mut f = std::fs::OpenOptions::new()
                                .append(true)
                                .open(&newSnapForMove)?;
                            f.write_all(&tail)?;
                            f.flush()?;
                            let _ = std::fs::remove_file(&stageForMove);
                            Ok(())
                        }
                    } else {
                        std::fs::rename(&stageForMove, &newSnapForMove)?;
                        #[cfg(target_os = "linux")]
                        tightenPrivateFilePermissions(&newSnapForMove);
                        Ok(())
                    }
                })
                .await
                .ok()
                .and_then(Result::ok)
                .is_some();

                if moved {
                    inner.snapshotPath = Some(newSnapshotPath.clone());
                    if let Some(worker) = inner.takeWorker() {
                        let snapForRebind = newSnapshotPath.clone();
                        let (workerBack, rebindRes) = tokio::task::spawn_blocking(move || {
                            let mut w = worker;
                            let res = w.rebindSource(&snapForRebind, true, Vec::new(), None);
                            (w, res)
                        })
                        .await
                        .map_err(|_| DocError::unavailable())?;
                        if rebindRes.is_ok() {
                            handle.meta.lock().lastHeapBytes = workerBack.lastHeapBytes();
                            inner.worker = Some(workerBack);
                        } else {
                            let _ = tokio::task::spawn_blocking(move || workerBack.shutdown()).await;
                            let mut meta = handle.meta.lock();
                            meta.hasResidentWorker = false;
                            meta.lastHeapBytes = 0;
                        }
                    }
                    if let Some(oldSnap) = oldSnapshotPath {
                        let _ = tokio::task::spawn_blocking(move || {
                            let _ = std::fs::remove_file(&oldSnap);
                        })
                        .await;
                    }
                } else {
                    tracing::warn!(
                        sessionId = %inner.sessionId,
                        "原位保存后轮换会话快照失败，将回收子进程并在下次访问时从磁盘重建快照"
                    );
                    inner.snapshotPath = None;
                    let workerToStop = inner.takeWorker();
                    let stageForDel = stagePath.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Some(w) = workerToStop {
                            w.shutdown();
                        }
                        let _ = std::fs::remove_file(&stageForDel);
                        if let Some(oldSnap) = oldSnapshotPath {
                            let _ = std::fs::remove_file(&oldSnap);
                        }
                    })
                    .await;
                    let mut meta = handle.meta.lock();
                    meta.hasResidentWorker = false;
                    meta.lastHeapBytes = 0;
                }

                inner.baseRevision = outcome.revision.clone();
                inner.sizeBytes = outcome.sizeBytes;
                let wsForStat = workspaceRoot.clone();
                let relForStat = sourceRelPath.clone();
                if let Ok(Ok((diskSize, diskMtime))) =
                    tokio::task::spawn_blocking(move || statWorkspaceFile(&wsForStat, &relForStat))
                        .await
                {
                    inner.lastDiskSize = diskSize;
                    inner.lastDiskModifiedMs = diskMtime;
                }
                inner.opLog.clearAfterSave();
                handle.meta.lock().dirty = false;

                self.events.emit(DocEvent::Saved {
                    sessionId: inner.sessionId.clone(),
                    revision: outcome.revision.clone(),
                });
            } else {
                let stageForDel = stagePath.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = std::fs::remove_file(&stageForDel);
                })
                .await;
            }

            Ok(DocSaveResult {
                sessionId: inner.sessionId.clone(),
                revision: outcome.revision,
                sizeBytes: outcome.sizeBytes,
                savedPath: targetRelPath,
                backupPath: outcome
                    .backup
                    .as_ref()
                    .map(|b| b.backupPath.to_string_lossy().into_owned()),
                backupWarning: outcome.backup.and_then(|b| b.warning),
            })
        }
    }

    /// 退出前优雅关闭全部会话子进程并清理临时快照目录。
    pub async fn shutdown(&self) {
        let handles: Vec<Arc<SessionHandle>> = {
            let mut reg = self.registry.lock();
            reg.byCanonicalPath.clear();
            reg.byAttachmentKey.clear();
            reg.byId.drain().map(|(_, v)| v).collect()
        };
        for handle in handles {
            let mut inner = handle.inner.lock().await;
            #[cfg(all(
                feature = "sessionWorker",
                any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
            ))]
            let workerToStop = inner.takeWorker();
            let tempDirToClean = inner.sessionTempDir.clone();
            let _ = tokio::task::spawn_blocking(move || {
                #[cfg(all(
                    feature = "sessionWorker",
                    any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
                ))]
                if let Some(worker) = workerToStop {
                    worker.shutdown();
                }
                let _ = std::fs::remove_dir_all(&tempDirToClean);
            })
            .await;
        }
    }

    fn requireOwnedSession(
        &self,
        ownerKey: &str,
        sessionId: &str,
    ) -> Result<Arc<SessionHandle>, DocError> {
        let handle = self
            .registry
            .lock()
            .byId
            .get(sessionId)
            .cloned()
            .ok_or_else(|| DocError::notFound("文档会话不存在或已关闭"))?;
        if !handle.isOwnedBy(ownerKey) {
            return Err(DocError::forbidden("无权访问其他调用方的文档会话"));
        }
        Ok(handle)
    }

    #[cfg(all(
        feature = "sessionWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
    ))]
    async fn enforceWorkerBudget(&self, excludeSessionId: Option<&str>) {
        let mut candidates: Vec<(Arc<SessionHandle>, Instant, u64)> = Vec::new();
        let mut residentCount = 0usize;
        let mut totalHeap = 0u64;

        {
            let reg = self.registry.lock();
            for handle in reg.byId.values() {
                let meta = handle.meta.lock();
                if !meta.hasResidentWorker {
                    continue;
                }
                residentCount += 1;
                totalHeap = totalHeap.saturating_add(meta.lastHeapBytes);
                if excludeSessionId != Some(handle.sessionId.as_str()) {
                    candidates.push((Arc::clone(handle), meta.lastUsedAt, meta.lastHeapBytes));
                }
            }
        }

        if residentCount < maxResidentWorkers && totalHeap <= maxTotalWorkerHeapBytes {
            return;
        }

        // 最久未用优先挂起
        candidates.sort_by_key(|(_, lastUsed, _)| *lastUsed);

        for (candidate, _, heap) in candidates {
            if residentCount < maxResidentWorkers && totalHeap <= maxTotalWorkerHeapBytes {
                break;
            }
            if let Ok(mut inner) = candidate.inner.try_lock()
                && let Some(worker) = inner.takeWorker()
            {
                let _ = tokio::task::spawn_blocking(move || worker.shutdown()).await;
                let mut meta = candidate.meta.lock();
                meta.hasResidentWorker = false;
                meta.lastHeapBytes = 0;
                residentCount = residentCount.saturating_sub(1);
                totalHeap = totalHeap.saturating_sub(heap);
                tracing::info!(
                    sessionId = %candidate.sessionId,
                    "会话子进程因达到常驻数量或内存预算已按 LRU 挂起"
                );
            }
        }
    }

    #[cfg(all(
        feature = "sessionWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
    ))]
    async fn ensureSessionSnapshot(
        &self,
        handle: &Arc<SessionHandle>,
        inner: &mut SessionInner,
        cancel: Option<&CancellationToken>,
    ) -> Result<(), DocError> {
        if inner.snapshotPath.is_some() {
            return Ok(());
        }
        let BackingSource::WorkspaceFile {
            workspaceRoot,
            relPath,
            ..
        } = &inner.source
        else {
            return Ok(());
        };

        let tempRootForSnap = self.tempRoot.clone();
        let snapDir = inner.sessionTempDir.clone();
        let snapPath = snapDir.join(format!("snapshot-{}.bin", Uuid::new_v4().simple()));
        let snapPathForCopy = snapPath.clone();
        let ws = workspaceRoot.clone();
        let rel = relPath.clone();
        let expectedSha = stripRevisionPrefix(&inner.baseRevision).to_owned();

        let snapRes = tokio::task::spawn_blocking(move || -> Result<(), DocError> {
            ensurePrivateTempDir(&tempRootForSnap, &snapDir)
                .map_err(|_| DocError::bad("创建文档会话快照目录失败"))?;
            let (actualSha, _) = copyWorkspaceFileToSnapshot(&ws, &rel, &snapPathForCopy)?;
            if actualSha != expectedSha {
                let _ = std::fs::remove_file(&snapPathForCopy);
                return Err(DocError::conflict(
                    "ESTALE",
                    "文件已在外部修改，请重新载入后再编辑",
                ));
            }
            Ok(())
        })
        .await
        .map_err(|_| DocError::unavailable())?;
        snapRes?;

        // 若子进程正在运行，仅在重绑成功后才把 snapshotPath 提交到会话状态，防止取消或失败导致读写源分裂
        if let Some(mut worker) = inner.takeWorker() {
            let snapForRebind = snapPath.clone();
            let cancelTok = cancel.cloned();
            let (workerBack, rebindRes) = tokio::task::spawn_blocking(move || {
                let res = worker.rebindSource(&snapForRebind, false, Vec::new(), cancelTok.as_ref());
                (worker, res)
            })
            .await
            .map_err(|_| DocError::unavailable())?;
            match rebindRes {
                Ok(_) => {
                    inner.snapshotPath = Some(snapPath);
                    handle.meta.lock().lastHeapBytes = workerBack.lastHeapBytes();
                    inner.worker = Some(workerBack);
                }
                Err(WorkerCallError::Doc(err)) => {
                    let snapForDel = snapPath;
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = std::fs::remove_file(&snapForDel);
                    })
                    .await;
                    return Err(self
                        .finishWorkerDocError(handle, inner, workerBack, err)
                        .await);
                }
                Err(WorkerCallError::Crashed { detail, .. }) => {
                    inner.snapshotPath = Some(snapPath);
                    let _ = tokio::task::spawn_blocking(move || workerBack.shutdown()).await;
                    handle.meta.lock().hasResidentWorker = false;
                    handle.meta.lock().lastHeapBytes = 0;
                    self.recoverCrashedWorker(handle, inner, &detail, cancel)
                        .await?;
                }
            }
        } else {
            inner.snapshotPath = Some(snapPath);
        }
        Ok(())
    }

    #[cfg(all(
        feature = "sessionWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
    ))]
    async fn ensureWorkerResident(
        &self,
        handle: &Arc<SessionHandle>,
        inner: &mut SessionInner,
        cancel: Option<&CancellationToken>,
    ) -> Result<(), DocError> {
        if inner.worker.is_some() {
            return Ok(());
        }
        self.enforceWorkerBudget(Some(&inner.sessionId)).await;
        self.respawnAndReplayWorker(handle, inner, cancel).await
    }

    #[cfg(all(
        feature = "sessionWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
    ))]
    async fn recoverCrashedWorker(
        &self,
        handle: &Arc<SessionHandle>,
        inner: &mut SessionInner,
        crashReason: &str,
        cancel: Option<&CancellationToken>,
    ) -> Result<(), DocError> {
        self.events.emit(DocEvent::WorkerLost {
            sessionId: inner.sessionId.clone(),
            reason: crashReason.to_owned(),
        });
        self.enforceWorkerBudget(Some(&inner.sessionId)).await;
        self.respawnAndReplayWorker(handle, inner, cancel).await?;
        self.events.emit(DocEvent::WorkerRecovered {
            sessionId: inner.sessionId.clone(),
            reason: "文档会话子进程已自动重建并重放未保存操作".to_owned(),
        });
        Ok(())
    }

    #[cfg(all(
        feature = "sessionWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
    ))]
    async fn respawnAndReplayWorker(
        &self,
        handle: &Arc<SessionHandle>,
        inner: &mut SessionInner,
        cancel: Option<&CancellationToken>,
    ) -> Result<(), DocError> {
        let activePath = inner.activeWorkerFilePath().to_path_buf();
        let hintName = inner.hintFileName();
        let ro = inner.isReadOnly();
        let roReason = inner.capabilities.readOnlyReason.clone();
        let password = inner.password.clone();
        let fontCache = Some(self.dataDir.join("fontIndex.json").to_string_lossy().into_owned());
        let rev = Some(inner.baseRevision.clone());
        let replayOps = toWorkerOps(&inner.opLog.activeOps());
        let cancelTok = cancel.cloned();

        let (worker, docProps, heapBytes) = tokio::task::spawn_blocking(move || {
            let mut worker = SessionWorkerClient::spawn()?;
            let opened = worker
                .open(
                    &activePath,
                    WorkerOpenOptions {
                        hintName,
                        readOnly: ro,
                        readOnlyReason: roReason,
                        password,
                        fontCachePath: fontCache,
                        revision: rev,
                    },
                    cancelTok.as_ref(),
                )
                .map_err(WorkerCallError::intoDocError)?;
            let mut props = opened.docProps;
            let mut heap = opened.heapBytes;
            if !replayOps.is_empty() {
                let replayed = worker
                    .replay(replayOps, cancelTok.as_ref())
                    .map_err(WorkerCallError::intoDocError)?;
                props = replayed.docProps;
                heap = replayed.heapBytes;
            }
            Ok::<_, DocError>((worker, props, heap))
        })
        .await
        .map_err(|_| DocError::unavailable())??;

        inner.docProps = docProps;
        inner.worker = Some(worker);
        let mut meta = handle.meta.lock();
        meta.hasResidentWorker = true;
        meta.lastHeapBytes = heapBytes;
        meta.lastUsedAt = Instant::now();
        Ok(())
    }

    #[cfg(all(
        feature = "sessionWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
    ))]
    async fn runWorkerReplay(
        &self,
        handle: &Arc<SessionHandle>,
        inner: &mut SessionInner,
        ops: &[CommittedOp],
        cancel: Option<&CancellationToken>,
    ) -> Result<crate::sandbox::WorkerPatchOutput, DocError> {
        for attempt in 0..2 {
            let workerOps = toWorkerOps(ops);
            let cancelTok = cancel.cloned();
            let mut worker = inner.worker.take().ok_or_else(DocError::unavailable)?;
            let (workerBack, callRes) = tokio::task::spawn_blocking(move || {
                let res = worker.replay(workerOps, cancelTok.as_ref());
                (worker, res)
            })
            .await
            .map_err(|_| DocError::unavailable())?;

            match callRes {
                Ok(out) => {
                    handle.meta.lock().lastHeapBytes = out.heapBytes;
                    inner.worker = Some(workerBack);
                    return Ok(out);
                }
                Err(WorkerCallError::Doc(err)) => {
                    return Err(self
                        .finishWorkerDocError(handle, inner, workerBack, err)
                        .await);
                }
                Err(WorkerCallError::Crashed { oom, detail }) => {
                    drop(workerBack);
                    handle.meta.lock().hasResidentWorker = false;
                    handle.meta.lock().lastHeapBytes = 0;
                    if oom || attempt == 1 {
                        self.events.emit(DocEvent::WorkerLost {
                            sessionId: inner.sessionId.clone(),
                            reason: detail.clone(),
                        });
                        return Err(WorkerCallError::Crashed { oom, detail }.intoDocError());
                    }
                    self.recoverCrashedWorker(handle, inner, &detail, cancel)
                        .await?;
                }
            }
        }
        Err(DocError::unavailableRetry(1000))
    }

    #[cfg(all(
        feature = "sessionWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
    ))]
    async fn runWorkerPatchWithCrashGuard(
        &self,
        handle: &Arc<SessionHandle>,
        inner: &mut SessionInner,
        ops: &[CommittedOp],
        batchFp: &str,
        cancel: Option<&CancellationToken>,
    ) -> Result<crate::sandbox::WorkerPatchOutput, DocError> {
        for _attempt in 0..2 {
            let workerOps = toWorkerOps(ops);
            let cancelTok = cancel.cloned();
            let mut worker = inner.worker.take().ok_or_else(DocError::unavailable)?;
            let (workerBack, callRes) = tokio::task::spawn_blocking(move || {
                let res = worker.patch(workerOps, cancelTok.as_ref());
                (worker, res)
            })
            .await
            .map_err(|_| DocError::unavailable())?;

            match callRes {
                Ok(out) => {
                    handle.meta.lock().lastHeapBytes = out.heapBytes;
                    inner.worker = Some(workerBack);
                    return Ok(out);
                }
                Err(WorkerCallError::Doc(err)) => {
                    return Err(self
                        .finishWorkerDocError(handle, inner, workerBack, err)
                        .await);
                }
                Err(WorkerCallError::Crashed { oom, detail }) => {
                    drop(workerBack);
                    handle.meta.lock().hasResidentWorker = false;
                    handle.meta.lock().lastHeapBytes = 0;

                    let alreadyCrashedOnce =
                        inner.lastCrashOpFingerprint.as_deref() == Some(batchFp);
                    self.recoverCrashedWorker(handle, inner, &detail, cancel)
                        .await?;

                    if alreadyCrashedOnce {
                        // 同一操作连续两次导致子进程退出：丢弃该操作并保留先前的安全状态
                        inner.lastCrashOpFingerprint = None;
                        return Err(DocError::new(
                            400,
                            if oom {
                                "RESOURCE_LIMIT"
                            } else {
                                "OP_DISCARDED_AFTER_CRASH"
                            },
                            "同一编辑操作连续两次导致文档子进程异常退出，已丢弃该操作并恢复到之前的安全状态",
                        ));
                    }
                    inner.lastCrashOpFingerprint = Some(batchFp.to_owned());
                }
            }
        }
        Err(DocError::unavailableRetry(1000))
    }

    #[cfg(all(
        feature = "sessionWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
    ))]
    #[allow(clippy::too_many_arguments)]
    async fn serializeWorkerToFile(
        &self,
        handle: &Arc<SessionHandle>,
        inner: &mut SessionInner,
        stagePath: &Path,
        targetFormat: Option<&str>,
        saveMode: Option<&str>,
        acceptLossy: bool,
        cancel: Option<&CancellationToken>,
    ) -> Result<WorkerSerializeOutcome, DocError> {
        for attempt in 0..2 {
            let pathForWrite = stagePath.to_path_buf();
            let targetFmtOwned = targetFormat.map(str::to_owned);
            let saveModeOwned = saveMode.map(str::to_owned);
            let cancelTok = cancel.cloned();
            let mut worker = inner.worker.take().ok_or_else(DocError::unavailable)?;
            let (workerBack, callRes) = tokio::task::spawn_blocking(move || {
                let file = match createPrivateFile(&pathForWrite) {
                    Ok(f) => f,
                    Err(_) => {
                        return (
                            worker,
                            Err(WorkerCallError::Doc(DocError::bad("创建保存暂存文件失败"))),
                        );
                    }
                };
                let mut writer = BufWriter::with_capacity(256 * 1024, file);
                let res = worker
                    .serializeToWriter(
                        &mut writer,
                        targetFmtOwned.as_deref(),
                        saveModeOwned.as_deref(),
                        acceptLossy,
                        cancelTok.as_ref(),
                    )
                    .and_then(|outcome| {
                        writer.flush().map_err(|_| {
                            WorkerCallError::Doc(DocError::bad("刷新保存暂存文件失败"))
                        })?;
                        Ok(outcome)
                    });
                (worker, res)
            })
            .await
            .map_err(|_| DocError::unavailable())?;

            match callRes {
                Ok(outcome) => {
                    handle.meta.lock().lastHeapBytes = workerBack.lastHeapBytes();
                    inner.worker = Some(workerBack);
                    return Ok(outcome);
                }
                Err(WorkerCallError::Doc(err)) => {
                    let stageForDel = stagePath.to_path_buf();
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = std::fs::remove_file(&stageForDel);
                    })
                    .await;
                    return Err(self
                        .finishWorkerDocError(handle, inner, workerBack, err)
                        .await);
                }
                Err(WorkerCallError::Crashed { oom, detail }) => {
                    let stageForDel = stagePath.to_path_buf();
                    let _ = tokio::task::spawn_blocking(move || {
                        drop(workerBack);
                        let _ = std::fs::remove_file(&stageForDel);
                    })
                    .await;
                    handle.meta.lock().hasResidentWorker = false;
                    handle.meta.lock().lastHeapBytes = 0;
                    if oom || attempt == 1 {
                        self.events.emit(DocEvent::WorkerLost {
                            sessionId: inner.sessionId.clone(),
                            reason: detail.clone(),
                        });
                        return Err(WorkerCallError::Crashed { oom, detail }.intoDocError());
                    }
                    self.recoverCrashedWorker(handle, inner, &detail, cancel)
                        .await?;
                }
            }
        }
        Err(DocError::unavailableRetry(1000))
    }

    /// 统一处理子进程返回的业务错误：若已被取消或底层子进程已强杀则丢弃而非放回，防止宿主与子进程状态脱节。
    #[cfg(all(
        feature = "sessionWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
    ))]
    async fn finishWorkerDocError(
        &self,
        handle: &Arc<SessionHandle>,
        inner: &mut SessionInner,
        workerBack: SessionWorkerClient,
        err: DocError,
    ) -> DocError {
        if !workerBack.isAlive() || err.code == "CANCELLED" {
            let _ = tokio::task::spawn_blocking(move || workerBack.shutdown()).await;
            let mut meta = handle.meta.lock();
            meta.hasResidentWorker = false;
            meta.lastHeapBytes = 0;
        } else {
            handle.meta.lock().lastHeapBytes = workerBack.lastHeapBytes();
            inner.worker = Some(workerBack);
        }
        err
    }
}

#[cfg(all(
    feature = "sessionWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
))]
fn toWorkerOps(ops: &[CommittedOp]) -> Vec<WorkerReplayOp> {
    ops.iter()
        .map(|op| match op {
            CommittedOp::SetDocProps(p) => WorkerReplayOp::SetDocProps(p.clone()),
            CommittedOp::Custom(v) => WorkerReplayOp::Custom(v.clone()),
        })
        .collect()
}

fn cleanupStaleSessionTemps(tempRoot: &Path) {
    tightenPrivateDirPermissions(tempRoot);
    let Ok(entries) = std::fs::read_dir(tempRoot) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let _ = std::fs::remove_dir_all(&path);
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(all(
    feature = "sessionWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
))]
fn ensurePrivateTempDir(tempRoot: &Path, subDir: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        createPrivateDirAll(tempRoot)?;
        createPrivateDirAll(subDir)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = tempRoot;
        std::fs::create_dir_all(subDir)
    }
}

#[cfg(all(
    feature = "sessionWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
))]
fn writePrivateFile(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        let mut file = createPrivateFile(path)?;
        file.write_all(bytes)?;
        file.flush()
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::fs::write(path, bytes)
    }
}

/// 恒定时间比对加密文档密码（空密码按 `""` 处理）。
#[cfg(all(
    feature = "sessionWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
))]
fn constantTimePasswordMatches(expected: Option<&str>, provided: Option<&str>) -> bool {
    let a = expected.unwrap_or("").as_bytes();
    let b = provided.unwrap_or("").as_bytes();
    let maxLen = a.len().max(b.len());
    let mut diff: usize = a.len() ^ b.len();
    for i in 0..maxLen {
        let ba = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(ba ^ bb);
    }
    diff == 0
}

#[cfg(all(
    feature = "sessionWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
))]
fn hexDigest(bytes: &[u8]) -> String {
    const hexChars: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for &b in &digest {
        out.push(hexChars[(b >> 4) as usize] as char);
        out.push(hexChars[(b & 0x0f) as usize] as char);
    }
    out
}
