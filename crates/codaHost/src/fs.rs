//! Trusted scoped filesystem capability (`fs.stat`, `fs.read`, `fs.list`, `fs.glob`,
//! `fs.write`, `fs.mkdir`, `fs.remove`, `fs.copy`, `fs.move`).
//!
//! Every root mount is bound exclusively by trusted Rust via `FsMounts` (`ScopedFiles`),
//! intersected with `declared.fs ∩ granted.fs`, and unconditionally disabled when `restricted`.
use crate::{failure, forbidden, lease::storageFailure};
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_contracts::{
    FileEntry, FileEntryKind, FileRoot, HostCapabilitiesFsItem, HostCapabilitiesFsItemAccessItem,
    HostFailure, HostFsCopyInput, HostFsGlobInput, HostFsGlobOutput, HostFsListInput,
    HostFsListOutput, HostFsMkdirInput, HostFsMoveInput, HostFsReadInput, HostFsRemoveInput,
    HostFsStatInput, HostFsWriteInput, HostFsWriteInputMode, ScopedPath, ScopedPathRelative,
};
use coda_core::{
    lease::Leases,
    storage::{FileKind, FileMeta, PathKey, ScopedFiles, StorageError, WriteMode},
};
use serde_json::Value;
use std::{collections::HashMap, io::ErrorKind, path::Path, sync::Arc};
use tokio::task::spawn_blocking;

/// 宿主注入的写/删/改名前保护清单守卫：命中受保护内部文件或正在打开文档时返回 403 `FORBIDDEN`。
pub type WriteGuard = Arc<dyn Fn(&PathKey) -> Result<(), HostFailure> + Send + Sync>;

pub const defaultMaxReadBytes: usize = 16 * 1024 * 1024;
pub const defaultMaxWriteBytes: usize = 16 * 1024 * 1024;
pub const defaultMaxGlobLimit: usize = 10_000;

/// Per-invocation filesystem limits. Custom values are clamped so they never exceed the hard caps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FsLimits {
    pub maxReadBytes: usize,
    pub maxWriteBytes: usize,
    pub maxGlobLimit: usize,
}

impl Default for FsLimits {
    fn default() -> Self {
        Self {
            maxReadBytes: defaultMaxReadBytes,
            maxWriteBytes: defaultMaxWriteBytes,
            maxGlobLimit: defaultMaxGlobLimit,
        }
    }
}

impl FsLimits {
    pub fn clamped(self) -> Self {
        Self {
            maxReadBytes: self.maxReadBytes.min(defaultMaxReadBytes),
            maxWriteBytes: self.maxWriteBytes.min(defaultMaxWriteBytes),
            maxGlobLimit: self.maxGlobLimit.min(defaultMaxGlobLimit),
        }
    }
}

/// Host-constructed map of `FileRoot -> ScopedFiles` mounts available to an `Invocation`.
#[derive(Clone, Default)]
pub struct FsMounts {
    roots: HashMap<FileRoot, Arc<ScopedFiles>>,
    writeGuard: Option<WriteGuard>,
}

impl FsMounts {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn withWriteGuard(mut self, guard: WriteGuard) -> Self {
        self.writeGuard = Some(guard);
        self
    }

    pub fn insert(&mut self, root: FileRoot, files: ScopedFiles) -> &mut Self {
        self.roots.insert(root, Arc::new(files));
        self
    }

    pub fn insertLeased(
        &mut self,
        root: FileRoot,
        leases: &Leases,
        grantedDirectory: &str,
    ) -> Result<&mut Self, HostFailure> {
        let files = leases.scope(grantedDirectory).map_err(storageFailure)?;
        self.roots.insert(root, Arc::new(files));
        Ok(self)
    }

    pub fn insertUnleased(
        &mut self,
        root: FileRoot,
        grantedDirectory: &Path,
    ) -> Result<&mut Self, HostFailure> {
        let files = ScopedFiles::openUnleased(grantedDirectory).map_err(storageFailure)?;
        self.roots.insert(root, Arc::new(files));
        Ok(self)
    }

    pub fn isEmpty(&self) -> bool {
        self.roots.is_empty()
    }

    pub fn containsRoot(&self, root: FileRoot) -> bool {
        self.roots.contains_key(&root)
    }
}

#[derive(Clone, Copy, Default)]
struct RootAccess {
    read: bool,
    write: bool,
    remove: bool,
}

impl RootAccess {
    fn isEmpty(self) -> bool {
        !self.read && !self.write && !self.remove
    }

    fn merge(&mut self, access: &[HostCapabilitiesFsItemAccessItem]) {
        for item in access {
            match item {
                HostCapabilitiesFsItemAccessItem::Read => self.read = true,
                HostCapabilitiesFsItemAccessItem::Write => self.write = true,
                HostCapabilitiesFsItemAccessItem::Remove => self.remove = true,
            }
        }
    }

    fn intersect(self, other: Self) -> Self {
        Self {
            read: self.read && other.read,
            write: self.write && other.write,
            remove: self.remove && other.remove,
        }
    }
}

struct MountedRoot {
    files: Arc<ScopedFiles>,
    access: RootAccess,
}

pub(crate) struct FsAttachment {
    roots: HashMap<FileRoot, MountedRoot>,
    limits: FsLimits,
    restricted: bool,
    writeGuard: Option<WriteGuard>,
}

fn collectAccess(items: &[HostCapabilitiesFsItem]) -> HashMap<FileRoot, RootAccess> {
    let mut map: HashMap<FileRoot, RootAccess> = HashMap::new();
    for item in items {
        map.entry(item.root).or_default().merge(&item.access);
    }
    map
}

fn mapFileKind(kind: FileKind) -> FileEntryKind {
    match kind {
        FileKind::File => FileEntryKind::File,
        FileKind::Directory => FileEntryKind::Directory,
    }
}

fn statEntryName(relative: &str) -> String {
    relative
        .split('/')
        .rfind(|seg| !seg.is_empty() && *seg != ".")
        .unwrap_or("")
        .to_owned()
}

fn toFileSize(size: u64) -> Result<i64, HostFailure> {
    i64::try_from(size).map_err(|_| failure(500, "INTERNAL_ERROR", "File size overflow"))
}

async fn runBlocking<T, F>(task: F) -> Result<T, HostFailure>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, HostFailure> + Send + 'static,
{
    spawn_blocking(task)
        .await
        .map_err(|_| failure(500, "INTERNAL_ERROR", "Filesystem task failed"))?
}

fn isNotFound(err: &StorageError) -> bool {
    matches!(err, StorageError::NotFound)
        || matches!(err, StorageError::Io(e) if e.kind() == ErrorKind::NotFound)
}

pub(crate) fn isValidNumberedSequence(relative: &str) -> bool {
    if relative.is_empty()
        || relative
            .chars()
            .any(|c| matches!(c, '?' | '*' | '[' | ']' | '{' | '}'))
    {
        return false;
    }
    let (parent, name) = match relative.rfind('/') {
        Some(idx) => (&relative[..idx], &relative[idx + 1..]),
        None => ("", relative),
    };
    if parent.contains('%') || name.is_empty() {
        return false;
    }
    let bytes = name.as_bytes();
    let mut i = 0;
    let mut found = false;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            i += 1;
            continue;
        }
        i += 1;
        if i >= bytes.len() {
            return false;
        }
        if bytes[i] == b'd' {
            found = true;
            i += 1;
            continue;
        }
        if bytes[i] == b'0' {
            i += 1;
        }
        if i >= bytes.len() || !(b'1'..=b'9').contains(&bytes[i]) {
            return false;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'd' {
            return false;
        }
        found = true;
        i += 1;
    }
    found
}

impl FsAttachment {
    pub(crate) fn isRestricted(&self) -> bool {
        self.restricted
    }

    pub(crate) async fn verifyReadableFile(
        &self,
        path: &ScopedPath,
    ) -> Result<FileMeta, HostFailure> {
        let files = self.resolveRoot(path.root, true, false, false)?;
        let relative = path.relative.as_str().to_owned();
        runBlocking(move || {
            let meta = files.stat(&relative).map_err(storageFailure)?;
            if meta.kind != FileKind::File {
                return Err(failure(400, "INVALID_INPUT", "Expected a regular file"));
            }
            Ok(meta)
        })
        .await
    }

    pub(crate) async fn verifyReadableDirectory(
        &self,
        path: &ScopedPath,
    ) -> Result<(), HostFailure> {
        let files = self.resolveRoot(path.root, true, false, false)?;
        let relative = path.relative.as_str().to_owned();
        runBlocking(move || {
            let meta = files.stat(&relative).map_err(storageFailure)?;
            if meta.kind != FileKind::Directory {
                return Err(failure(400, "INVALID_INPUT", "Expected a directory"));
            }
            Ok(())
        })
        .await
    }

    fn checkWritable(&self, files: &ScopedFiles, relative: &str) -> Result<(), HostFailure> {
        let Some(guard) = &self.writeGuard else {
            return Ok(());
        };
        let parts: Vec<&str> = relative
            .split('/')
            .filter(|segment| !segment.is_empty() && *segment != ".")
            .collect();
        let key = files.rootKey().joinParts(&parts);
        guard(&key)
    }

    pub(crate) async fn verifyWritableTarget(&self, path: &ScopedPath) -> Result<(), HostFailure> {
        let files = self.resolveRoot(path.root, false, true, false)?;
        let relative = path.relative.as_str().to_owned();
        let hasSegments = relative.split('/').any(|s| !s.is_empty() && s != ".");
        if hasSegments {
            self.checkWritable(&files, &relative)?;
        }
        runBlocking(move || {
            if !hasSegments {
                let meta = files.stat(&relative).map_err(storageFailure)?;
                if meta.kind != FileKind::Directory {
                    return Err(failure(400, "INVALID_INPUT", "Expected a directory"));
                }
                return Ok(());
            }
            if relative.contains('%') {
                if !isValidNumberedSequence(&relative) {
                    return Err(failure(
                        400,
                        "INVALID_INPUT",
                        "Invalid numbered sequence path",
                    ));
                }
                let parent = match relative.rfind('/') {
                    Some(idx) => &relative[..idx],
                    None => "",
                };
                let parentMeta = files.stat(parent).map_err(storageFailure)?;
                if parentMeta.kind != FileKind::Directory {
                    return Err(failure(
                        400,
                        "INVALID_INPUT",
                        "Sequence output parent is not a directory",
                    ));
                }
            }
            match files.stat(&relative) {
                Ok(_) => Ok(()),
                Err(err) if isNotFound(&err) => Ok(()),
                Err(err) => Err(storageFailure(err)),
            }
        })
        .await
    }

    pub(crate) fn new(
        declared: &[HostCapabilitiesFsItem],
        granted: &[HostCapabilitiesFsItem],
        mut mounts: FsMounts,
        restricted: bool,
        limits: FsLimits,
    ) -> Self {
        let clamped = limits.clamped();
        let writeGuard = mounts.writeGuard.take();
        if restricted {
            return Self {
                roots: HashMap::new(),
                limits: clamped,
                restricted: true,
                writeGuard,
            };
        }
        let declaredMap = collectAccess(declared);
        let grantedMap = collectAccess(granted);
        let mut roots = HashMap::new();
        for (root, decAccess) in declaredMap {
            let Some(&grantAccess) = grantedMap.get(&root) else {
                continue;
            };
            let access = decAccess.intersect(grantAccess);
            if access.isEmpty() {
                continue;
            }
            if let Some(files) = mounts.roots.remove(&root) {
                roots.insert(root, MountedRoot { files, access });
            }
        }
        Self {
            roots,
            limits: clamped,
            restricted: false,
            writeGuard,
        }
    }

    fn resolveRoot(
        &self,
        root: FileRoot,
        needRead: bool,
        needWrite: bool,
        needRemove: bool,
    ) -> Result<Arc<ScopedFiles>, HostFailure> {
        if self.restricted {
            return Err(forbidden());
        }
        let Some(mounted) = self.roots.get(&root) else {
            return Err(forbidden());
        };
        if (needRead && !mounted.access.read)
            || (needWrite && !mounted.access.write)
            || (needRemove && !mounted.access.remove)
        {
            return Err(forbidden());
        }
        Ok(Arc::clone(&mounted.files))
    }

    pub(crate) async fn stat(&self, input: HostFsStatInput) -> Result<Value, HostFailure> {
        let files = self.resolveRoot(input.path.root, true, false, false)?;
        let relative = input.path.relative.as_str().to_owned();
        let entry = runBlocking(move || {
            let meta = files.stat(&relative).map_err(storageFailure)?;
            Ok(FileEntry {
                kind: mapFileKind(meta.kind),
                modified_ms: meta.modifiedMs as f64,
                name: statEntryName(&relative),
                size: toFileSize(meta.size)?,
            })
        })
        .await?;
        serde_json::to_value(entry)
            .map_err(|_| failure(500, "INTERNAL_ERROR", "Failed to serialize stat output"))
    }

    pub(crate) async fn read(&self, input: HostFsReadInput) -> Result<Value, HostFailure> {
        let files = self.resolveRoot(input.path.root, true, false, false)?;
        let relative = input.path.relative.as_str().to_owned();
        let limit = self.limits.maxReadBytes;
        let encoded = runBlocking(move || {
            let bytes = files.read(&relative, limit).map_err(storageFailure)?;
            Ok(STANDARD.encode(bytes))
        })
        .await?;
        Ok(Value::String(encoded))
    }

    pub(crate) async fn list(&self, input: HostFsListInput) -> Result<Value, HostFailure> {
        let files = self.resolveRoot(input.path.root, true, false, false)?;
        let relative = input.path.relative.as_str().to_owned();
        let entries = runBlocking(move || {
            let raw = files.list(&relative).map_err(storageFailure)?;
            let mut out = Vec::with_capacity(raw.len());
            for item in raw {
                out.push(FileEntry {
                    kind: mapFileKind(item.kind),
                    modified_ms: item.modifiedMs as f64,
                    name: item.name,
                    size: toFileSize(item.size)?,
                });
            }
            Ok(out)
        })
        .await?;
        serde_json::to_value(HostFsListOutput(entries))
            .map_err(|_| failure(500, "INTERNAL_ERROR", "Failed to serialize list output"))
    }

    pub(crate) async fn glob(&self, input: HostFsGlobInput) -> Result<Value, HostFailure> {
        let root = input.path.root;
        let files = self.resolveRoot(root, true, false, false)?;
        let relative = input.path.relative.as_str().to_owned();
        let pattern = input.pattern;
        let limit = usize::try_from(input.limit.get())
            .unwrap_or(usize::MAX)
            .min(self.limits.maxGlobLimit);
        let paths = runBlocking(move || {
            let matched = files
                .glob(&relative, &pattern, limit)
                .map_err(storageFailure)?;
            let mut out = Vec::with_capacity(matched.len());
            for rel in matched {
                if let Ok(scopedRel) = ScopedPathRelative::try_from(rel) {
                    out.push(ScopedPath {
                        root,
                        relative: scopedRel,
                    });
                }
            }
            Ok(out)
        })
        .await?;
        serde_json::to_value(HostFsGlobOutput(paths))
            .map_err(|_| failure(500, "INTERNAL_ERROR", "Failed to serialize glob output"))
    }

    pub(crate) async fn write(&self, input: HostFsWriteInput) -> Result<Value, HostFailure> {
        let files = self.resolveRoot(input.path.root, false, true, false)?;
        let maxWriteBytes = self.limits.maxWriteBytes;
        let maxWireBytes = maxWriteBytes.div_ceil(3).saturating_mul(4);
        let raw = input.body.as_str();
        if raw.len() > maxWireBytes {
            return Err(failure(413, "EFBIG", "Write payload exceeds limit"));
        }
        let decoded = STANDARD
            .decode(raw)
            .map_err(|_| failure(400, "INVALID_INPUT", "Invalid base64 write payload"))?;
        if decoded.len() > maxWriteBytes {
            return Err(failure(413, "EFBIG", "Write payload exceeds limit"));
        }
        let mode = match input.mode {
            HostFsWriteInputMode::Atomic => WriteMode::Atomic,
            HostFsWriteInputMode::Exclusive => WriteMode::Exclusive,
            HostFsWriteInputMode::Append => WriteMode::Append,
        };
        let relative = input.path.relative.as_str().to_owned();
        self.checkWritable(&files, &relative)?;
        runBlocking(move || {
            files
                .write(&relative, &decoded, mode, None)
                .map_err(storageFailure)
        })
        .await?;
        Ok(Value::Null)
    }

    pub(crate) async fn mkdir(&self, input: HostFsMkdirInput) -> Result<Value, HostFailure> {
        let files = self.resolveRoot(input.path.root, false, true, false)?;
        let relative = input.path.relative.as_str().to_owned();
        self.checkWritable(&files, &relative)?;
        let recursive = input.recursive;
        runBlocking(move || files.mkdir(&relative, recursive).map_err(storageFailure)).await?;
        Ok(Value::Null)
    }

    pub(crate) async fn remove(&self, input: HostFsRemoveInput) -> Result<Value, HostFailure> {
        let files = self.resolveRoot(input.path.root, false, false, true)?;
        let relative = input.path.relative.as_str().to_owned();
        self.checkWritable(&files, &relative)?;
        let recursive = input.recursive;
        runBlocking(move || files.remove(&relative, recursive).map_err(storageFailure)).await?;
        Ok(Value::Null)
    }

    pub(crate) async fn copy(&self, input: HostFsCopyInput) -> Result<Value, HostFailure> {
        if self.restricted {
            return Err(forbidden());
        }
        if input.path.root != input.target.root {
            return Err(failure(
                400,
                "INVALID_INPUT",
                "Cross-root copy is not allowed",
            ));
        }
        let files = self.resolveRoot(input.path.root, true, true, false)?;
        let from = input.path.relative.as_str().to_owned();
        let to = input.target.relative.as_str().to_owned();
        self.checkWritable(&files, &to)?;
        let exclusive = input.exclusive;
        runBlocking(move || files.copy(&from, &to, exclusive).map_err(storageFailure)).await?;
        Ok(Value::Null)
    }

    pub(crate) async fn moveEntry(&self, input: HostFsMoveInput) -> Result<Value, HostFailure> {
        if self.restricted {
            return Err(forbidden());
        }
        if input.path.root != input.target.root {
            return Err(failure(
                400,
                "INVALID_INPUT",
                "Cross-root move is not allowed",
            ));
        }
        let files = self.resolveRoot(input.path.root, true, true, true)?;
        let from = input.path.relative.as_str().to_owned();
        let to = input.target.relative.as_str().to_owned();
        self.checkWritable(&files, &from)?;
        self.checkWritable(&files, &to)?;
        let exclusive = input.exclusive;
        runBlocking(move || {
            files
                .moveEntry(&from, &to, exclusive)
                .map_err(storageFailure)
        })
        .await?;
        Ok(Value::Null)
    }
}
