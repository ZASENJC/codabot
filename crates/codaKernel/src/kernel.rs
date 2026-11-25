use crate::{
    SessionFile,
    embedded::{EmbeddedEngine, ModelTransport, ToolHost},
    store::Store,
};
use chrono::{DateTime, Utc};
use coda_contracts::{CreateSession, CreateSessionStorage, ResumeSession, SessionHandle};
use coda_core::storage::{ScopedFiles, StorageError, WriteMode};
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
        Self(e.code())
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

struct Disk {
    files: ScopedFiles,
    path: String,
    revision: [u8; 32],
}
pub(crate) struct Record {
    pub tree: SessionFile,
    pub leaf: Option<String>,
    bytes: usize,
    disk: Option<Disk>,
}
impl Record {
    pub fn revision(&self) -> &str {
        self.leaf.as_deref().unwrap_or("")
    }

    /// 空 leaf 用空串作 CAS 修订；C3 条目 ID 永远非空。整批提交成功后才发布新 leaf。
    pub fn save(&mut self, expected: &str, rows: Vec<Value>) -> Result<String> {
        if self.revision() != expected {
            return Err(KernelError("ESTALE"));
        }
        let length = self.tree.entries().len();
        let mut leaf = self.leaf.clone();
        let mut size = self.bytes;
        let result = (|| {
            for mut row in rows {
                let id = uid();
                if row["type"] == "compaction" {
                    row["firstKeptEntryId"] = json!(id);
                }
                row["id"] = json!(id);
                row["parentId"] = json!(leaf);
                row["timestamp"] = json!(now());
                let line = row.to_string();
                size = size.saturating_add(line.len() + 1);
                if size > fileLimit {
                    return Err(KernelError("SESSION_TOO_LARGE"));
                }
                self.tree
                    .append(&line)
                    .map_err(|_| KernelError("INVALID_ENTRY"))?;
                leaf = Some(id);
            }
            if let Some(disk) = &mut self.disk {
                let mut snapshot = Vec::with_capacity(size);
                self.tree
                    .write(&mut snapshot)
                    .map_err(|_| KernelError("SESSION_WRITE"))?;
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

/// 同一工作区/客户端复用一个 Kernel。每个会话的所有调用共用同一嵌入引擎。
#[derive(Clone)]
pub struct Kernel {
    workspace: Arc<str>,
    files: ScopedFiles,
    model: Arc<dyn ModelTransport>,
    tools: Arc<dyn ToolHost>,
    sessions: Arc<Mutex<HashMap<String, Arc<OpenSession>>>>,
}
impl Kernel {
    pub const version: u8 = 2;
    pub fn new(
        workspace: &str,
        files: ScopedFiles,
        model: Arc<dyn ModelTransport>,
        tools: Arc<dyn ToolHost>,
    ) -> Result<Self> {
        if workspace.is_empty() || workspace.encode_utf16().count() > 1024 {
            return Err(KernelError("INVALID_WORKSPACE"));
        }
        Ok(Self {
            workspace: workspace.into(),
            files,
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
            self.files
                .write(&path, &bytes, WriteMode::Exclusive, None)?;
            Some(Disk {
                files: self.files.clone(),
                path,
                revision: sha(&bytes),
            })
        } else {
            None
        };
        let record = Record {
            bytes: tree.header().len() + 1,
            tree,
            leaf: None,
            disk,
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
        let bytes = self.files.read(&input.file, fileLimit)?;
        let disk = Disk {
            files: self.files.clone(),
            path: input.file.to_string(),
            revision: sha(&bytes),
        };
        self.restore(
            &mut sessions,
            &bytes,
            input.leaf_id.as_ref().map(|v| v.as_str()),
            Some(disk),
        )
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
            bytes: bytes.len(),
            disk,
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
            record.clone(),
            self.model.clone(),
            operation.clone(),
        ));
        let engine = EmbeddedEngine::new(store.clone(), self.tools.clone(), store);
        Arc::new(OpenSession {
            record,
            file,
            engine,
            operation,
        })
    }
    /// Revision of the last successful disk CAS, for the host's handoff back to Bun.
    pub fn diskRevision(&self, sessionId: &str) -> Result<Option<String>> {
        use std::fmt::Write;
        let session = self.opened(sessionId)?;
        let record = session.record.lock();
        let Some(disk) = &record.disk else {
            return Ok(None);
        };
        let mut hex = String::with_capacity(64);
        for byte in disk.revision {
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
        session.record.lock().leaf = None;
        Ok(())
    }
    pub fn closeSession(&self, sessionId: &str) -> Result<()> {
        let mut sessions = self.sessions.lock();
        let session = sessions
            .get(sessionId)
            .ok_or(KernelError("UNKNOWN_SESSION"))?;
        if Arc::strong_count(session) != 1 {
            return Err(KernelError("SESSION_BUSY"));
        }
        sessions.remove(sessionId);
        Ok(())
    }
}
