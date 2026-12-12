use crate::{
    SessionFile,
    embedded::{EmbeddedEngine, ModelTransport, ToolHost},
    media::CheckedTools,
    store::{Store, ToolDispatch},
};
use chrono::{DateTime, Utc};
use coda_contracts::{CreateSession, CreateSessionStorage, ResumeSession, SessionHandle};
use coda_core::{
    lease::Leases,
    storage::{ScopedFiles, StorageError, WriteGuard, WriteMode},
};
use parking_lot::Mutex;
use ring::digest::{SHA256, digest};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, fmt, sync::Arc, time::SystemTime};
use uuid::Uuid;

/// 跨宿主边界只传固定代号，不回显路径、正文、凭据或工具参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KernelError(pub &'static str);
impl fmt::Display for KernelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for KernelError {}
impl From<StorageError> for KernelError {
    fn from(e: StorageError) -> Self {
        match e {
            StorageError::Io(e) if e.kind() == std::io::ErrorKind::StorageFull => Self("ENOSPC"),
            other => Self(other.code()),
        }
    }
}
pub(crate) type Result<T> = std::result::Result<T, KernelError>;
fn uid() -> String {
    Uuid::new_v4().to_string()
}
fn now() -> String {
    DateTime::<Utc>::from(SystemTime::now()).to_rfc3339()
}
fn sha(bytes: &[u8]) -> [u8; 32] {
    digest(&SHA256, bytes).as_ref().try_into().unwrap()
}
const fileLimit: usize = 128 * 1024 * 1024;

/// 只供持有会话 Owner 的宿主接管磁盘提交。回调在记录锁内同步执行，不得回调 Kernel。
pub trait HistoryWriter: Send {
    /// 物理主件的 SHA-256。合并旧批次后即使下一批失败，也要保留合并后的修订。
    fn revision(&self) -> [u8; 32];
    /// tree 和 leaf 只含原生行。原生追加传 None，宿主追加传含本批在内的全部宿主行。
    /// 宿主须在同一写队列作用域中复核租约及文件版本，整批发布后才可返回成功。
    fn save(
        &mut self,
        tree: &SessionFile,
        leaf: Option<&str>,
        nativeBytes: usize,
        host: Option<&[Value]>,
    ) -> Result<()>;
    /// 合并并核验已提交的原生行和宿主行，返回最终主件。
    fn finish(&mut self) -> Result<Vec<u8>>;
}

struct Disk {
    files: ScopedFiles,
    path: String,
    revision: [u8; 32],
    // 原生接管时，最后一个存储引用释放前始终持有会话锁。
    ownership: Option<(Leases, Arc<WriteGuard>)>,
}
pub(crate) struct Record {
    pub tree: SessionFile,
    pub leaf: Option<String>,
    // 仅指向本次原生运行中新提交的助手行，不从压缩投影或模型提供的标识推断。
    pub intent: Option<usize>,
    pub dispatch: Option<Arc<ToolDispatch>>,
    pub prompt: Option<PromptContext>,
    bytes: usize,
    // 宿主之后必须接到同一文件的字节（pending 行、重发回滚锚点）。内核写入不得占用。
    reserved: usize,
    disk: Option<Disk>,
    writer: Option<Box<dyn HistoryWriter>>,
}
impl Record {
    fn snapshot(&self) -> Result<(Option<String>, Vec<u8>)> {
        let mut bytes = Vec::with_capacity(self.bytes);
        self.tree
            .write(&mut bytes)
            .map_err(|_| KernelError("SESSION_WRITE"))?;
        Ok((self.leaf.clone(), bytes))
    }

    fn reserve(&mut self, bytes: usize, rows: Option<&[Value]>) -> Result<()> {
        if self.bytes.saturating_add(bytes) > fileLimit {
            return Err(KernelError("EFBIG"));
        }
        if let Some(rows) = rows {
            let writer = self
                .writer
                .as_mut()
                .ok_or(KernelError("HISTORY_READONLY"))?;
            writer.save(&self.tree, self.leaf.as_deref(), self.bytes, Some(rows))?;
        }
        self.reserved = bytes;
        Ok(())
    }

    fn finish(&mut self) -> Result<(Option<String>, Vec<u8>)> {
        match &mut self.writer {
            Some(writer) => Ok((self.leaf.clone(), writer.finish()?)),
            None => self.snapshot(),
        }
    }

    pub fn revision(&self) -> &str {
        self.leaf.as_deref().unwrap_or("")
    }

    /// 空 leaf 用空串作 CAS 修订；C3 条目 ID 永远非空。整批提交成功后才发布新 leaf。
    pub fn save(&mut self, expected: &str, rows: Vec<Value>) -> Result<String> {
        if self.revision() != expected {
            return Err(KernelError("ESTALE"));
        }
        let length = self.tree.entries().len();
        let mut intent = self.intent;
        let mut leaf = self.leaf.clone();
        let mut size = self.bytes;
        let budget = fileLimit.saturating_sub(self.reserved);
        let result = (|| {
            for mut row in rows {
                if row["type"] == "message" {
                    intent = (row["role"] == "assistant"
                        && row["metadata"]["kernel"]["stopReason"] != "aborted")
                        .then(|| self.tree.entries().len());
                }
                let id = uid();
                if row["type"] == "compaction" {
                    row["firstKeptEntryId"] = json!(id);
                }
                row["id"] = json!(id);
                row["parentId"] = json!(leaf);
                row["timestamp"] = json!(now());
                let line = row.to_string();
                size = size.saturating_add(line.len() + 1);
                if size > budget {
                    return Err(KernelError("SESSION_TOO_LARGE"));
                }
                self.tree
                    .append(&line)
                    .map_err(|_| KernelError("INVALID_ENTRY"))?;
                leaf = Some(id);
            }
            if let Some(writer) = &mut self.writer {
                return writer.save(&self.tree, leaf.as_deref(), size, None);
            }
            if let Some(disk) = &mut self.disk {
                let mut snapshot = Vec::with_capacity(size);
                self.tree
                    .write(&mut snapshot)
                    .map_err(|_| KernelError("SESSION_WRITE"))?;
                if let Some((lease, _)) = &disk.ownership {
                    lease.renew()?;
                }
                disk.files.write(
                    &disk.path,
                    &snapshot,
                    WriteMode::Atomic,
                    Some(&disk.revision),
                )?;
                disk.revision = sha(&snapshot);
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.tree.truncate(length);
            return Err(error);
        }
        self.intent = intent;
        self.leaf = leaf;
        self.bytes = size;
        Ok(self.revision().to_owned())
    }
}

#[derive(Default)]
pub(crate) enum Operation {
    #[default]
    Idle,
    Run {
        id: String,
        finished: crate::embedded::CancellationToken,
        started: bool,
        runtimeContext: Option<(usize, Box<crate::embedded::CustomMessage>)>,
        appendError: Option<(&'static str, String)>,
        inputError: Option<KernelError>,
    },
    Compact(u64),
}
pub(crate) struct OpenSession {
    pub record: Arc<Mutex<Record>>,
    pub engine: EmbeddedEngine,
    pub operation: Arc<Mutex<Operation>>,
    file: Option<String>,
}

#[derive(Default)]
pub(crate) struct PromptContext {
    pub snapshot: Option<Box<crate::embedded::CustomMessage>>,
}

/// 仅覆盖宿主同一次 prompt 的独立摘要和生成重试，不随历史或下一次授权复用。
pub struct PromptScope(Arc<OpenSession>);
impl Drop for PromptScope {
    fn drop(&mut self) {
        self.0.record.lock().prompt = None;
    }
}

/// 同一工作区/客户端复用一个 Kernel。每个会话的所有调用共用同一嵌入引擎。
#[derive(Clone)]
pub struct Kernel {
    pub(crate) workspace: Arc<str>,
    files: Option<ScopedFiles>,
    model: Arc<dyn ModelTransport>,
    tools: Arc<dyn ToolHost>,
    sessions: Arc<Mutex<HashMap<String, Arc<OpenSession>>>>,
}
impl Kernel {
    pub const version: u8 = 2;
    pub fn beginPrompt(&self, sessionId: &str) -> Result<PromptScope> {
        let session = self.opened(sessionId)?;
        {
            let operation = session.operation.lock();
            let mut record = session.record.lock();
            if !matches!(*operation, Operation::Idle) || record.prompt.is_some() {
                return Err(KernelError("SESSION_BUSY"));
            }
            record.prompt = Some(PromptContext::default());
        }
        Ok(PromptScope(session))
    }
    pub fn new(
        workspace: &str,
        files: ScopedFiles,
        model: Arc<dyn ModelTransport>,
        tools: Arc<dyn ToolHost>,
    ) -> Result<Self> {
        let mut kernel = Self::memoryOnly(workspace, model, tools)?;
        kernel.files = Some(files);
        Ok(kernel)
    }
    /// 媒体引用路径相对于这个目录核对。
    pub fn workspaceRoot(&self) -> &str {
        &self.workspace
    }
    fn files(&self) -> Result<&ScopedFiles> {
        self.files.as_ref().ok_or(KernelError("MEMORY_ONLY"))
    }
    /// 纯内存会话不持有任何目录写权限。
    pub fn memoryOnly(
        workspace: &str,
        model: Arc<dyn ModelTransport>,
        tools: Arc<dyn ToolHost>,
    ) -> Result<Self> {
        if workspace.is_empty() || workspace.encode_utf16().count() > 1024 {
            return Err(KernelError("INVALID_WORKSPACE"));
        }
        Ok(Self {
            workspace: workspace.into(),
            files: None,
            model,
            tools,
            sessions: Default::default(),
        })
    }
    fn workspace(&self, supplied: &str) -> Result<()> {
        if supplied == &*self.workspace {
            Ok(())
        } else {
            Err(KernelError("WORKSPACE_DENIED"))
        }
    }
    fn filename(path: &str) -> Result<()> {
        if path.contains(['/', '\\', ':', '\0'])
            || !path.ends_with(".jsonl")
            || path.encode_utf16().count() > 1024
        {
            return Err(KernelError("INVALID_SESSION_FILE"));
        }
        Ok(())
    }
    pub(crate) fn opened(&self, id: &str) -> Result<Arc<OpenSession>> {
        self.sessions
            .lock()
            .get(id)
            .cloned()
            .ok_or(KernelError("UNKNOWN_SESSION"))
    }
    /// 文件入口使用宿主 blocking worker；指定文件名永远只在已授权会话目录内解析。
    pub fn createSession(&self, input: CreateSession) -> Result<SessionHandle> {
        self.createSessionWithId(input, &uid(), None)
    }
    pub fn createSessionWithId(
        &self,
        input: CreateSession,
        id: &str,
        file: Option<&str>,
    ) -> Result<SessionHandle> {
        self.workspace(&input.workspace)?;
        let path = match input.storage {
            CreateSessionStorage::Memory if file.is_some() => {
                return Err(KernelError("INVALID_SESSION_FILE"));
            }
            CreateSessionStorage::Memory => None,
            CreateSessionStorage::File => Some(
                file.map(str::to_owned)
                    .unwrap_or_else(|| format!("{id}.jsonl")),
            ),
        };
        let handle = Self::handle(id, path.as_deref())?;
        let mut header = json!({"type":"session","format":"codaSession","version":2,"id":id,"workspace":&*self.workspace,"timestamp":now()});
        if let Some(parent) = input.parent_session {
            header["parentSession"] = json!(parent);
        }
        let tree =
            SessionFile::new(&header.to_string()).map_err(|_| KernelError("INVALID_HEADER"))?;
        let mut sessions = self.sessions.lock();
        if sessions.contains_key(id) {
            return Err(KernelError("SESSION_ID_COLLISION"));
        }
        let disk = if let Some(path) = path {
            let mut bytes = Vec::new();
            tree.write(&mut bytes)
                .map_err(|_| KernelError("SESSION_WRITE"))?;
            self.files()?
                .write(&path, &bytes, WriteMode::Exclusive, None)?;
            Some(Disk {
                files: self.files()?.clone(),
                path,
                revision: sha(&bytes),
                ownership: None,
            })
        } else {
            None
        };
        let record = Record {
            bytes: tree.header().len() + 1,
            tree,
            leaf: None,
            intent: None,
            dispatch: None,
            prompt: None,
            reserved: 0,
            disk,
            writer: None,
        };
        sessions.insert(id.to_owned(), self.session(id, record));
        Ok(handle)
    }
    pub fn resumeSession(&self, input: ResumeSession) -> Result<SessionHandle> {
        self.workspace(&input.workspace)?;
        Self::filename(&input.file)?;
        // 与 close/create/run 的准入串行，避免把并发成功写入前的旧快照装入 registry。
        let mut sessions = self.sessions.lock();
        if sessions
            .values()
            .any(|s| s.file.as_deref() == Some(input.file.as_str()) && Arc::strong_count(s) != 1)
        {
            return Err(KernelError("SESSION_BUSY"));
        }
        let bytes = self.files()?.read(&input.file, fileLimit)?;
        let disk = Disk {
            files: self.files()?.clone(),
            path: input.file.to_string(),
            revision: sha(&bytes),
            ownership: None,
        };
        self.restore(
            &mut sessions,
            &bytes,
            input.leaf_id.as_ref().map(|v| v.as_str()),
            Some(disk),
        )
    }
    /// 接管已校验的原始快照。写入时用同一份字节的摘要做 CAS，不重新读取并接受较新的文件。
    pub fn resumeLocked(
        &self,
        file: &str,
        bytes: &[u8],
        leaf: Option<&str>,
        lease: Leases,
        guard: Arc<WriteGuard>,
    ) -> Result<SessionHandle> {
        Self::filename(file)?;
        lease.renew()?;
        let revision = sha(bytes);
        if sha(&self.files()?.read(file, fileLimit)?) != revision {
            return Err(KernelError("ESTALE"));
        }
        let disk = Disk {
            files: self.files()?.clone(),
            path: file.into(),
            revision,
            ownership: Some((lease, guard)),
        };
        self.restore(&mut self.sessions.lock(), bytes, leaf, Some(disk))
    }
    pub fn resumeMemory(
        &self,
        workspace: &str,
        jsonl: &str,
        leafId: Option<&str>,
    ) -> Result<SessionHandle> {
        self.workspace(workspace)?;
        self.restore(&mut self.sessions.lock(), jsonl.as_bytes(), leafId, None)
    }
    fn restore(
        &self,
        sessions: &mut HashMap<String, Arc<OpenSession>>,
        bytes: &[u8],
        leaf: Option<&str>,
        disk: Option<Disk>,
    ) -> Result<SessionHandle> {
        // 两种磁盘接管都不能绕过活跃写者。先按文件拦截，防止外改头部 ID 后另开会话。
        if let Some(disk) = &disk
            && sessions.values().any(|session| {
                session.file.as_deref() == Some(disk.path.as_str())
                    && session.record.try_lock().is_none_or(|r| r.writer.is_some())
            })
        {
            return Err(KernelError("SESSION_BUSY"));
        }
        if bytes.len() > fileLimit {
            return Err(KernelError("SESSION_TOO_LARGE"));
        }
        let tree = SessionFile::read(bytes).map_err(|_| KernelError("INVALID_SESSION_FILE"))?;
        if tree.version() != 2 {
            return Err(KernelError("LEGACY_READ_ONLY"));
        }
        #[derive(Deserialize)]
        struct Header {
            id: String,
            workspace: String,
        }
        let header: Header =
            serde_json::from_str(tree.header()).map_err(|_| KernelError("INVALID_HEADER"))?;
        self.workspace(&header.workspace)?;
        let path = disk.as_ref().map(|d| d.path.as_str());
        let handle = Self::handle(&header.id, path)?;
        if let Some(old) = sessions.get(&header.id) {
            if Arc::strong_count(old) != 1 {
                return Err(KernelError("SESSION_BUSY"));
            }
            if old.file.as_deref() != path || path.is_none() {
                return Err(KernelError("SESSION_ID_COLLISION"));
            }
        }
        let leaf = tree
            .selectedLeaf(leaf)
            .map_err(|_| KernelError("UNKNOWN_LEAF"))?;
        let record = Record {
            tree,
            leaf,
            intent: None,
            dispatch: None,
            prompt: None,
            bytes: bytes.len(),
            reserved: 0,
            disk,
            writer: None,
        };
        if let Some(old) = sessions.get(&header.id) {
            // 保留同一引擎与已用 runId；只重新选择该文件的快照和分支。
            *old.record.lock() = record;
        } else {
            sessions.insert(header.id.clone(), self.session(&header.id, record));
        }
        Ok(handle)
    }
    fn handle(id: &str, path: Option<&str>) -> Result<SessionHandle> {
        if id.trim().is_empty() || id.encode_utf16().count() > 1024 {
            return Err(KernelError("INVALID_HEADER"));
        }
        if let Some(path) = path {
            Self::filename(path)?;
        }
        Ok(SessionHandle {
            id: id.try_into().map_err(|_| KernelError("INVALID_HEADER"))?,
            file: path
                .map(TryInto::try_into)
                .transpose()
                .map_err(|_| KernelError("INVALID_SESSION_FILE"))?,
        })
    }
    fn session(&self, id: &str, record: Record) -> Arc<OpenSession> {
        let file = record.disk.as_ref().map(|d| d.path.clone());
        let record = Arc::new(Mutex::new(record));
        let operation = Arc::new(Mutex::new(Operation::Idle));
        let store = Arc::new(Store::new(
            id,
            self.workspace.clone(),
            record.clone(),
            self.model.clone(),
            operation.clone(),
        ));
        let tools = Arc::new(CheckedTools {
            inner: self.tools.clone(),
            workspace: self.workspace.clone(),
            record: record.clone(),
        });
        let engine = EmbeddedEngine::new(store.clone(), tools, store);
        Arc::new(OpenSession {
            record,
            file,
            engine,
            operation,
        })
    }
    /// 返回物理主件的摘要。增量日志独立校验，不改变主件修订。
    pub fn diskRevision(&self, sessionId: &str) -> Result<Option<String>> {
        use std::fmt::Write;
        let session = self.opened(sessionId)?;
        let record = session.record.lock();
        let Some(disk) = &record.disk else {
            return Ok(None);
        };
        let mut hex = String::with_capacity(64);
        let revision = record
            .writer
            .as_ref()
            .map_or(disk.revision, |w| w.revision());
        for byte in revision {
            write!(hex, "{byte:02x}").expect("writing to a string");
        }
        Ok(Some(hex))
    }
    pub fn memorySnapshot(&self, sessionId: &str) -> Result<String> {
        let session = self.opened(sessionId)?;
        if session.file.is_some() {
            return Err(KernelError("NOT_MEMORY_SESSION"));
        }
        let mut bytes = Vec::new();
        session
            .record
            .lock()
            .tree
            .write(&mut bytes)
            .map_err(|_| KernelError("SESSION_WRITE"))?;
        String::from_utf8(bytes).map_err(|_| KernelError("INVALID_SESSION_FILE"))
    }
    pub fn selectRoot(&self, sessionId: &str) -> Result<()> {
        let sessions = self.sessions.lock();
        let session = sessions
            .get(sessionId)
            .ok_or(KernelError("UNKNOWN_SESSION"))?;
        if Arc::strong_count(session) != 1 {
            return Err(KernelError("SESSION_BUSY"));
        }
        let mut record = session.record.lock();
        if record.writer.is_some() {
            return Err(KernelError("SESSION_BUSY"));
        }
        record.leaf = None;
        Ok(())
    }
    /// 仅在 resumeLocked 并选好起始叶后绑定一次，直到 closeHistory 收尾。
    pub fn setHistoryWriter(&self, sessionId: &str, writer: Box<dyn HistoryWriter>) -> Result<()> {
        let sessions = self.sessions.lock();
        let session = sessions
            .get(sessionId)
            .ok_or(KernelError("UNKNOWN_SESSION"))?;
        if Arc::strong_count(session) != 1 {
            return Err(KernelError("SESSION_BUSY"));
        }
        let mut record = session.record.lock();
        if record.writer.is_some() {
            return Err(KernelError("SESSION_BUSY"));
        }
        let disk = record
            .disk
            .as_ref()
            .filter(|disk| disk.ownership.is_some())
            .ok_or(KernelError("HISTORY_READONLY"))?;
        if disk.revision != writer.revision() {
            return Err(KernelError("ESTALE"));
        }
        record.writer = Some(writer);
        Ok(())
    }
    /// 宿主为终态合入或中断恢复须追加的字节预留位置。与内核写入同锁核算，任何先后顺序合计都不超上限。
    pub fn reserveHistory(&self, sessionId: &str, bytes: usize) -> Result<()> {
        let session = self.opened(sessionId)?;
        session.record.lock().reserve(bytes, None)
    }
    /// 与原生提交串行。宿主行发布失败时沿用上一批的重发、宿主行及工具决议预留。
    pub fn publishHost(&self, sessionId: &str, reserve: usize, rows: &[Value]) -> Result<()> {
        let session = self.opened(sessionId)?;
        session.record.lock().reserve(reserve, Some(rows))
    }
    /// 回合仍在运行时，只读取同一把 record 锁下已经一起发布的树和叶。
    pub fn historySnapshot(&self, sessionId: &str) -> Result<(Option<String>, Vec<u8>)> {
        let session = self.opened(sessionId)?;
        session.record.lock().snapshot()
    }
    /// 在同一 registry 临界区关闭入口。返回原生末叶；绑定写者时字节已包含宿主行。
    pub fn closeHistory(&self, sessionId: &str) -> Result<(Option<String>, Vec<u8>)> {
        let mut sessions = self.sessions.lock();
        let session = sessions
            .get(sessionId)
            .ok_or(KernelError("UNKNOWN_SESSION"))?;
        if Arc::strong_count(session) != 1 {
            return Err(KernelError("SESSION_BUSY"));
        }
        let snapshot = session.record.lock().finish()?;
        sessions.remove(sessionId);
        Ok(snapshot)
    }
    pub fn closeSession(&self, sessionId: &str) -> Result<()> {
        let mut sessions = self.sessions.lock();
        let session = sessions
            .get(sessionId)
            .ok_or(KernelError("UNKNOWN_SESSION"))?;
        if Arc::strong_count(session) != 1 || session.record.lock().writer.is_some() {
            return Err(KernelError("SESSION_BUSY"));
        }
        sessions.remove(sessionId);
        Ok(())
    }
}
