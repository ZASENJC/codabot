use crate::SessionFile;
use chrono::{DateTime, Utc};
use coda_contracts::{CreateSession, CreateSessionStorage, ResumeSession, SessionHandle};
use coda_core::{
    model::Cancellation,
    storage::{ScopedFiles, StorageError, WriteMode},
};
use parking_lot::Mutex;
use ring::digest::{SHA256, digest};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    sync::Arc,
    time::SystemTime,
};
use uuid::Uuid;

/// Errors crossing the native boundary carry no paths, content, credentials or tool arguments.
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
pub(crate) fn uid() -> String {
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
    /// Never advance the visible leaf or CAS revision before the host commits the snapshot.
    pub fn save(&mut self, rows: Vec<Value>) -> Result<()> {
        let length = self.tree.entries().len();
        let mut leaf = self.leaf.clone();
        let mut size = self.bytes;
        let result = (|| {
            for mut row in rows {
                let id = uid();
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
        if result.is_ok() {
            self.leaf = leaf;
            self.bytes = size;
        } else {
            self.tree.truncate(length);
        }
        result
    }
}

pub(crate) struct Active {
    pub id: String,
    pub stop: Cancellation,
    pub finished: Cancellation,
}
#[derive(Default)]
pub(crate) struct Registry {
    pub sessions: HashMap<String, Arc<Mutex<Record>>>,
    pub active: HashMap<String, Active>,
    pub used: HashSet<String>,
}

/// One authority per trusted workspace/client. Share this instance among all callers.
#[derive(Clone)]
pub struct Kernel {
    workspace: Arc<str>,
    files: ScopedFiles,
    pub(crate) state: Arc<Mutex<Registry>>,
}
impl Kernel {
    pub const version: u8 = 2;
    pub fn new(workspace: &str, files: ScopedFiles) -> Result<Self> {
        if workspace.is_empty() || workspace.encode_utf16().count() > 1024 {
            return Err(KernelError("INVALID_WORKSPACE"));
        }
        Ok(Self {
            workspace: workspace.into(),
            files,
            state: Default::default(),
        })
    }
    fn workspace(&self, supplied: &str) -> Result<()> {
        if supplied == &*self.workspace {
            Ok(())
        } else {
            Err(KernelError("WORKSPACE_DENIED"))
        }
    }
    /// Blocking storage entry points belong on a host blocking worker.
    pub fn createSession(&self, input: CreateSession) -> Result<SessionHandle> {
        self.workspace(&input.workspace)?;
        let id = uid();
        let mut header = json!({"type":"session","format":"codaSession","version":2,"id":id,"workspace":&*self.workspace,"timestamp":now()});
        if let Some(parent) = input.parent_session {
            header["parentSession"] = json!(parent);
        }
        let tree =
            SessionFile::new(&header.to_string()).map_err(|_| KernelError("INVALID_HEADER"))?;
        let disk = match input.storage {
            CreateSessionStorage::Memory => None,
            CreateSessionStorage::File => {
                let path = format!("{id}.jsonl");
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
            }
        };
        self.attach(
            &id,
            Record {
                bytes: tree.header().len() + 1,
                tree,
                leaf: None,
                disk,
            },
        )
    }
    pub fn resumeSession(&self, input: ResumeSession) -> Result<SessionHandle> {
        self.workspace(&input.workspace)?;
        // A session handle is a filename in the pre-authorized session directory,
        // never a path to another workspace file (even if its contents resemble C3).
        let path = input.file.as_str();
        if path.contains(['/', '\\', ':']) || !path.ends_with(".jsonl") {
            return Err(KernelError("INVALID_SESSION_FILE"));
        }
        let bytes = self.files.read(path, fileLimit)?;
        let tree =
            SessionFile::read(bytes.as_slice()).map_err(|_| KernelError("INVALID_SESSION_FILE"))?;
        if tree.version() != 2 {
            return Err(KernelError("LEGACY_READ_ONLY"));
        }
        #[derive(Deserialize)]
        struct Header {
            id: String,
            workspace: String,
        }
        #[derive(Deserialize)]
        struct Entry {
            id: String,
        }
        let header: Header =
            serde_json::from_str(tree.header()).map_err(|_| KernelError("INVALID_HEADER"))?;
        self.workspace(&header.workspace)?;
        let leaf = match input.leaf_id {
            Some(id) => {
                tree.branch(Some(id.as_str()))
                    .map_err(|_| KernelError("UNKNOWN_LEAF"))?;
                Some(id.to_string())
            }
            None => tree
                .entries()
                .last()
                .map(|row| serde_json::from_str::<Entry>(row).map(|e| e.id))
                .transpose()
                .map_err(|_| KernelError("INVALID_ENTRY"))?,
        };
        let disk = Some(Disk {
            files: self.files.clone(),
            path: path.to_owned(),
            revision: sha(&bytes),
        });
        self.attach(
            &header.id,
            Record {
                tree,
                leaf,
                bytes: bytes.len(),
                disk,
            },
        )
    }
    fn attach(&self, id: &str, record: Record) -> Result<SessionHandle> {
        let path = record.disk.as_ref().map(|d| d.path.as_str());
        let handle = SessionHandle {
            id: id.try_into().map_err(|_| KernelError("INVALID_HEADER"))?,
            file: path
                .map(TryInto::try_into)
                .transpose()
                .map_err(|_| KernelError("INVALID_SESSION_FILE"))?,
        };
        let mut state = self.state.lock();
        if state.active.contains_key(id) {
            return Err(KernelError("SESSION_BUSY"));
        }
        if let Some(old) = state.sessions.get(id) {
            let old = old.lock();
            if path.is_none() || old.disk.as_ref().map(|d| d.path.as_str()) != path {
                return Err(KernelError("SESSION_ID_COLLISION"));
            }
        }
        state
            .sessions
            .insert(id.to_owned(), Arc::new(Mutex::new(record)));
        Ok(handle)
    }
}
