//! Blocking primitives for a workspace whose **only** file authority is Rust.
#![allow(non_snake_case, non_upper_case_globals)]

pub mod glob;
pub mod queue;
pub mod uncLock;
#[cfg(windows)]
mod winHandleOps;

pub use queue::{
    LockKind, PathKey, WriteGuard, WriteQueue, defaultWaitTimeout, maxConcurrentReaders,
};
pub use uncLock::{UncSqliteAccess, UncSqliteGuard, UncSqliteShare};
#[cfg(windows)]
pub use uncLock::acquireUncSqliteLock;

use crate::lease::Leases;
use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, File, Metadata, OpenOptions},
};
use ring::digest::{Context, SHA256};
use std::{
    fmt,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};
use uuid::Uuid;

const maxTreeDepth: usize = 64;
const maxCopyNodes: usize = 100_000;

pub struct TrustedLayout<'a> {
    /// The shell's install directory (beside the .app or app/), not the executable or cwd.
    pub install: &'a Path,
    pub home: &'a Path,
    pub dataOverride: Option<&'a Path>,
    pub botOverride: Option<&'a Path>,
    pub xdgDataHome: Option<&'a Path>,
    pub tauriDev: bool,
}

pub struct DataRoots {
    pub data: PathBuf,
    pub bots: PathBuf,
}

impl DataRoots {
    pub fn resolve(layout: TrustedLayout<'_>) -> Result<Self, StorageError> {
        let install = absolute(layout.install)?;
        let home = absolute(layout.home)?;
        let data = match layout.dataOverride.filter(|p| !p.as_os_str().is_empty()) {
            Some(path) => absolute(path)?.to_owned(),
            None if layout.tauriDev => install.join(".tauriDev/data"),
            None => installedData(install, home, layout.xdgDataHome)?,
        };
        let bots = match layout.botOverride.filter(|p| !p.as_os_str().is_empty()) {
            Some(path) => absolute(path)?.to_owned(),
            None if layout.tauriDev => install.join(".tauriDev/bots"),
            None if cfg!(windows) => data.join("coda"),
            None => home.join(".coda"),
        };
        Ok(Self { data, bots })
    }
}

fn installedData(
    install: &Path,
    _home: &Path,
    _xdg: Option<&Path>,
) -> Result<PathBuf, StorageError> {
    #[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(unused_variables))]
    let product = crate::update::AppTarget::current()
        .map(|app| app.product())
        .unwrap_or("bot");
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let data = install.join(match product {
        "work" => "data-work",
        "harness" => "data-harness",
        "science" => "data-science",
        _ => "data",
    });
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let data = install.join("data");
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{Access, AtFlags, CWD, accessat};
        // Linux 系统包目录（`/opt`、`/usr`、`/app`）即使在容器或 root 会话下可写，
        // 若未预先挂载专用 data 目录也一律落入 XDG 用户数据目录，避免污染系统包安装树。
        let systemInstall = !data.exists()
            && (install.starts_with("/opt")
                || install.starts_with("/usr")
                || install.starts_with("/app"));
        let candidate = if data.exists() { &data } else { install };
        if systemInstall || accessat(CWD, candidate, Access::WRITE_OK, AtFlags::empty()).is_err() {
            let base = match _xdg.filter(|p| p.is_absolute()) {
                Some(path) => path.to_path_buf(),
                // Freedesktop XDG 规范要求仅接受绝对路径的 XDG_DATA_HOME；
                // 未传入或为相对路径时直接回退显式 `home/.local/share`，不绕过调用方读取进程环境变量。
                None => _home.join(".local").join("share"),
            };
            let dirName = match product {
                "work" => "coda-work/data",
                "harness" => "coda-harness/data",
                "science" => "coda-science/data",
                _ => "coda-bot/data",
            };
            return Ok(base.join(dirName));
        }
    }
    #[cfg(target_os = "macos")]
    {
        use rustix::fs::{Access, AtFlags, CWD, accessat};
        // This is the trusted shell layout, not a scoped plugin path. Keep
        // following an existing data mount/symlink exactly as the shell does.
        let candidate = if data.exists() { &data } else { install };
        if accessat(CWD, candidate, Access::WRITE_OK, AtFlags::empty()).is_err() {
            let base = _home.join("Library/Application Support");
            let dirName = match product {
                "work" => "coda-work/data",
                "harness" => "coda-harness/data",
                "science" => "coda-science/data",
                _ => "coda-bot/data",
            };
            return Ok(base.join(dirName));
        }
    }
    Ok(data)
}

pub(crate) fn absolute(path: &Path) -> Result<&Path, StorageError> {
    path.is_absolute()
        .then_some(path)
        .ok_or(StorageError::Invalid)
}

#[derive(Debug)]
pub enum StorageError {
    Invalid,
    Forbidden,
    Held,
    Lost,
    Stale,
    Busy,
    TooLarge,
    NotFound,
    AlreadyExists,
    TooManyLocks,
    Io(io::Error),
}

impl StorageError {
    pub fn code(&self) -> &'static str {
        use io::ErrorKind as K;
        match self {
            Self::Invalid => "EINVAL",
            Self::Forbidden => "EACCES",
            Self::Held => "leaseHeld",
            Self::Lost => "leaseLost",
            Self::Stale => "ESTALE",
            Self::Busy => "EBUSY",
            Self::TooLarge => "EFBIG",
            Self::NotFound => "ENOENT",
            Self::AlreadyExists => "EEXIST",
            Self::TooManyLocks => "TOO_MANY_LOCKS",
            Self::Io(e) => match e.kind() {
                K::NotFound => "ENOENT",
                K::AlreadyExists => "EEXIST",
                K::PermissionDenied => "EACCES",
                K::NotADirectory => "ENOTDIR",
                K::DirectoryNotEmpty => "ENOTEMPTY",
                _ => "EIO",
            },
        }
    }
    pub fn status(&self) -> u16 {
        match self.code() {
            "EINVAL" | "ENOTDIR" => 400,
            "EACCES" => 403,
            "ENOENT" => 404,
            "leaseHeld" | "leaseLost" | "ESTALE" | "EEXIST" | "EBUSY" | "ENOTEMPTY" => 409,
            "EFBIG" => 413,
            "TOO_MANY_LOCKS" => 429,
            _ => 500,
        }
    }
}

impl From<io::Error> for StorageError {
    fn from(e: io::Error) -> Self {
        #[cfg(unix)]
        if e.raw_os_error() == Some(libc::ELOOP) {
            return Self::Forbidden;
        }
        Self::Io(e)
    }
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for StorageError {}

pub(crate) type DirectoryId = (u64, u64);

pub(crate) fn directoryId(dir: &Dir) -> io::Result<DirectoryId> {
    let m = dir.dir_metadata()?;
    Ok((m.dev(), m.ino()))
}

pub(crate) fn components(relative: &str) -> Result<Vec<&str>, StorageError> {
    if relative.starts_with('/') || relative.encode_utf16().count() > 4096 {
        return Err(StorageError::Invalid);
    }
    let mut parts = Vec::new();
    for part in relative.split('/').filter(|s| !s.is_empty() && *s != ".") {
        let stem = part
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        let device = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|n| {
                matches!(
                    n,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            });
        if part == ".."
            || part.ends_with([' ', '.'])
            || device
            || part.to_ascii_lowercase().starts_with(".codatxn")
            || part
                .chars()
                .any(|c| c.is_control() || "<>:\"\\|?*".contains(c))
        {
            return Err(StorageError::Invalid);
        }
        parts.push(part);
    }
    Ok(parts)
}

pub(crate) fn descend(root: &Dir, parts: &[&str]) -> Result<Dir, StorageError> {
    let mut dir = root.try_clone()?;
    for part in parts {
        let meta = dir.symlink_metadata(part)?;
        if isLink(&meta) {
            return Err(StorageError::Forbidden);
        }
        dir = dir.open_dir_nofollow(part)?;
    }
    Ok(dir)
}

pub(crate) fn isLink(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use cap_std::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

pub(crate) fn isInternalTempName(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with(".codatxn") || (lower.starts_with(".write-") && lower.ends_with(".tmp"))
}

fn modifiedMs(meta: &Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.into_std().duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WriteMode {
    Atomic,
    Exclusive,
    Append,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileKind {
    File,
    Directory,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FileMeta {
    pub kind: FileKind,
    pub size: u64,
    pub modifiedMs: u64,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FileEntry {
    pub name: String,
    pub kind: FileKind,
    pub size: u64,
    pub modifiedMs: u64,
}

pub(crate) fn joinPartsToPath(base: &Path, parts: &[&str]) -> PathBuf {
    let mut out = base.to_path_buf();
    for part in parts {
        out.push(part);
    }
    out
}

pub(crate) fn dirEntryNames(dir: &Dir) -> io::Result<Vec<std::ffi::OsString>> {
    #[cfg(windows)]
    {
        winHandleOps::winReadDirNames(dir)
    }
    #[cfg(not(windows))]
    {
        let mut out = Vec::new();
        for entry in dir.entries()? {
            out.push(entry?.file_name());
        }
        Ok(out)
    }
}

pub(crate) fn dirCreateDir(dir: &Dir, name: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        winHandleOps::winCreateDirAt(dir, name)
    }
    #[cfg(not(windows))]
    {
        dir.create_dir(name)
    }
}

pub(crate) fn dirRename(
    fromDir: &Dir,
    fromName: &str,
    toDir: &Dir,
    toName: &str,
) -> io::Result<()> {
    #[cfg(windows)]
    {
        winHandleOps::winRenameAt(fromDir, fromName, toDir, toName, true)
    }
    #[cfg(not(windows))]
    {
        fromDir.rename(fromName, toDir, toName)
    }
}

pub(crate) fn dirRemoveFile(dir: &Dir, name: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        winHandleOps::winRemoveAt(dir, name, false)
    }
    #[cfg(not(windows))]
    {
        dir.remove_file(name)
    }
}

pub(crate) fn dirRemoveDir(dir: &Dir, name: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        winHandleOps::winRemoveAt(dir, name, true)
    }
    #[cfg(not(windows))]
    {
        dir.remove_dir(name)
    }
}

#[derive(Clone)]
pub struct ScopedFiles {
    pub(crate) dir: Arc<Dir>,
    pub(crate) canonPath: Arc<Path>,
    pub(crate) rootKey: PathKey,
    pub(crate) lease: Option<Leases>,
    pub(crate) sessionQueueScope: Option<Arc<str>>,
}

impl ScopedFiles {
    /// Open an unleased `ScopedFiles` rooted at `grantedDirectory` (e.g. plugin private dir).
    /// Still enforces `cap_std::fs::Dir` boundary, no-symlink traversal, and the unified `WriteQueue`.
    pub fn openUnleased(grantedDirectory: &Path) -> Result<Self, StorageError> {
        let abs = absolute(grantedDirectory)?;
        let canon = crate::path::canonicalizePath(abs)?;
        let rootKey = PathKey::resolve(&canon)?;
        let dir = Dir::open_ambient_dir(&canon, ambient_authority())?;
        Ok(Self {
            dir: Arc::new(dir),
            canonPath: Arc::from(canon.as_path()),
            rootKey,
            lease: None,
            sessionQueueScope: None,
        })
    }

    /// 与 `openUnleased` 相同，但读写都在给定的写队列 scope 内重入：调用方先以同一 scope 持有目标文件的写锁，
    /// 再经本句柄读改写，不会与自己的占有互相等待（设置文件的单一写者用它）。
    pub fn openUnleasedScoped(
        grantedDirectory: &Path,
        scope: &str,
    ) -> Result<Self, StorageError> {
        let mut files = Self::openUnleased(grantedDirectory)?;
        files.sessionQueueScope = Some(Arc::from(scope));
        Ok(files)
    }

    /// 规范化后的根目录路径键（跨平台折叠大小写与解析祖先软链），供宿主保护清单校验复用。
    pub fn rootKey(&self) -> &PathKey {
        &self.rootKey
    }

    fn allowWrite(&self) -> Result<(), StorageError> {
        if let Some(lease) = &self.lease {
            lease.allowWrite()?;
        }
        Ok(())
    }

    pub fn stat(&self, relative: &str) -> Result<FileMeta, StorageError> {
        let parts = components(relative)?;
        let key = self.rootKey.joinParts(&parts);
        let _guard = WriteQueue::global().acquireLocal(
            &[key],
            LockKind::Read,
            false,
            self.sessionQueueScope.as_deref(),
            None,
        )?;
        if parts.is_empty() {
            let meta = self.dir.dir_metadata()?;
            return Ok(FileMeta {
                kind: FileKind::Directory,
                size: meta.len(),
                modifiedMs: modifiedMs(&meta),
            });
        }
        let (name, parents) = parts.split_last().expect("non-empty parts");
        let parent = descend(&self.dir, parents)?;
        let meta = parent.symlink_metadata(name)?;
        if isLink(&meta) {
            return Err(StorageError::Forbidden);
        }
        let kind = if meta.is_file() {
            FileKind::File
        } else if meta.is_dir() {
            FileKind::Directory
        } else {
            return Err(StorageError::Forbidden);
        };
        Ok(FileMeta {
            kind,
            size: meta.len(),
            modifiedMs: modifiedMs(&meta),
        })
    }

    fn openRead(&self, relative: &str) -> Result<(WriteGuard, File), StorageError> {
        let parts = components(relative)?;
        let (name, parents) = parts.split_last().ok_or(StorageError::Invalid)?;
        let key = self.rootKey.joinParts(&parts);
        let guard = WriteQueue::global().acquireLocal(
            &[key],
            LockKind::Read,
            false,
            self.sessionQueueScope.as_deref(),
            None,
        )?;
        let parent = descend(&self.dir, parents)?;
        Ok((guard, openFile(&parent, name, false)?))
    }

    /// 用与写入 CAS 相同的字节摘要校验已持锁的基线，无需把整个文件读进内存。
    pub fn checkRevision(
        &self,
        relative: &str,
        limit: usize,
        expected: &[u8; 32],
    ) -> Result<(), StorageError> {
        let (_guard, file) = self.openRead(relative)?;
        verifyDigest(file, limit as u64, expected)
    }

    pub fn read(&self, relative: &str, limit: usize) -> Result<Vec<u8>, StorageError> {
        let (_guard, file) = self.openRead(relative)?;
        let mut bytes = Vec::new();
        file.take((limit as u64).saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(StorageError::TooLarge);
        }
        Ok(bytes)
    }

    /// 持共享读锁流式读取文件（不将整文件载入内存，拒绝符号链接与多硬链接）。
    pub fn readStreaming<T, F>(&self, relative: &str, reader: F) -> Result<T, StorageError>
    where
        F: FnOnce(&mut dyn Read) -> io::Result<T>,
    {
        let parts = components(relative)?;
        let (name, parents) = parts.split_last().ok_or(StorageError::Invalid)?;
        let key = self.rootKey.joinParts(&parts);
        let _guard = WriteQueue::global().acquireLocal(
            &[key],
            LockKind::Read,
            false,
            self.sessionQueueScope.as_deref(),
            None,
        )?;
        let parent = descend(&self.dir, parents)?;
        let mut file = openFile(&parent, name, false)?;
        Ok(reader(&mut file)?)
    }

    /// 持共享读锁流式计算文件 SHA-256（不将大文件整份载入内存）。
    pub fn sha256(&self, relative: &str) -> Result<[u8; 32], StorageError> {
        self.readStreaming(relative, |file| {
            let mut sha = Context::new(&SHA256);
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                sha.update(&buf[..n]);
            }
            let digest = sha.finish();
            let mut out = [0u8; 32];
            out.copy_from_slice(digest.as_ref());
            Ok(out)
        })
    }

    pub fn list(&self, relative: &str) -> Result<Vec<FileEntry>, StorageError> {
        let parts = components(relative)?;
        let key = self.rootKey.joinParts(&parts);
        let _guard = WriteQueue::global().acquireLocal(
            &[key],
            LockKind::Read,
            false,
            self.sessionQueueScope.as_deref(),
            None,
        )?;
        let dir = if parts.is_empty() {
            self.dir.try_clone()?
        } else {
            descend(&self.dir, &parts)?
        };
        let mut entries = Vec::new();
        for entryName in dirEntryNames(&dir)? {
            let Some(name) = entryName.to_str().map(str::to_owned) else {
                continue;
            };
            if isInternalTempName(&name) {
                continue;
            }
            let meta = match dir.symlink_metadata(&name) {
                Ok(m) => m,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            if isLink(&meta) {
                continue;
            }
            let kind = if meta.is_file() {
                FileKind::File
            } else if meta.is_dir() {
                FileKind::Directory
            } else {
                continue;
            };
            entries.push(FileEntry {
                name,
                kind,
                size: meta.len(),
                modifiedMs: modifiedMs(&meta),
            });
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(entries)
    }

    pub fn glob(
        &self,
        relative: &str,
        pattern: &str,
        limit: usize,
    ) -> Result<Vec<String>, StorageError> {
        let parts = components(relative)?;
        let key = self.rootKey.joinParts(&parts);
        let _guard = WriteQueue::global().acquireLocal(
            &[key],
            LockKind::Read,
            false,
            self.sessionQueueScope.as_deref(),
            None,
        )?;
        let dir = if parts.is_empty() {
            self.dir.try_clone()?
        } else {
            descend(&self.dir, &parts)?
        };
        glob::globDir(&dir, &parts, pattern, limit)
    }

    /// `expected` is the optional SHA-256 of the previous bytes (not JSON or decoded text).
    pub fn write(
        &self,
        relative: &str,
        bytes: &[u8],
        mode: WriteMode,
        expected: Option<&[u8; 32]>,
    ) -> Result<(), StorageError> {
        let parts = components(relative)?;
        let (name, parents) = parts.split_last().ok_or(StorageError::Invalid)?;
        let key = self.rootKey.joinParts(&parts);
        let _guard = WriteQueue::global().acquireLocal(
            &[key],
            LockKind::Write,
            false,
            self.sessionQueueScope.as_deref(),
            None,
        )?;
        self.allowWrite()?;
        let dir = descend(&self.dir, parents)?;

        if let Some(revision) = expected {
            let file = openFile(&dir, name, false).map_err(|e| {
                if e.code() == "ENOENT" {
                    StorageError::Stale
                } else {
                    e
                }
            })?;
            verifyDigest(file, u64::MAX, revision)?;
        }
        if mode == WriteMode::Append {
            let mut file = openFile(&dir, name, true)?;
            // Our process owns all writes; use the same handle for both
            // appending and truncating a partial write (also on Windows).
            let size = file.seek(SeekFrom::End(0))?;
            if let Err(e) = file.write_all(bytes) {
                if file.metadata().is_ok_and(|m| m.len() != size) {
                    // Never disguise the original write failure as an ACL denial.
                    let _ = file.set_len(size);
                }
                return Err(e.into());
            }
            return Ok(());
        }
        checkLeaf(&dir, name)?;
        let temp = format!(".codaTxn{}", Uuid::new_v4().simple());
        let mut opts = options();
        let mut file = dir.open_with(&temp, opts.write(true).create_new(true))?;
        let result = file.write_all(bytes);
        drop(file);
        let result = result.and_then(|()| match mode {
            WriteMode::Exclusive => renameExclusive(&dir, &temp, &dir, name),
            WriteMode::Atomic => dirRename(&dir, &temp, &dir, name),
            WriteMode::Append => unreachable!(),
        });
        if result.is_err() {
            let _ = dirRemoveFile(&dir, &temp);
        }
        Ok(result?)
    }

    /// 流式原子写入：在排他写锁内校验旧版本 SHA-256（可选），边写同目录临时文件边单遍计算新 SHA-256，
    /// `sync_all` 刷盘后原子替换目标文件，返回新 SHA-256。仅支持 `Atomic` 与 `Exclusive`（`Append` 返回 `Invalid`）。
    pub fn writeStreamingAtomic<F>(
        &self,
        relative: &str,
        mode: WriteMode,
        expected: Option<&[u8; 32]>,
        writer: F,
    ) -> Result<[u8; 32], StorageError>
    where
        F: FnOnce(&mut dyn Write) -> io::Result<()>,
    {
        if mode == WriteMode::Append {
            return Err(StorageError::Invalid);
        }
        let parts = components(relative)?;
        let (name, parents) = parts.split_last().ok_or(StorageError::Invalid)?;
        let key = self.rootKey.joinParts(&parts);
        let _guard = WriteQueue::global().acquireLocal(
            &[key],
            LockKind::Write,
            false,
            self.sessionQueueScope.as_deref(),
            None,
        )?;
        self.allowWrite()?;
        let dir = descend(&self.dir, parents)?;

        if let Some(revision) = expected {
            let mut file = openFile(&dir, name, false).map_err(|e| {
                if e.code() == "ENOENT" {
                    StorageError::Stale
                } else {
                    e
                }
            })?;
            let mut sha = Context::new(&SHA256);
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                sha.update(&buf[..n]);
            }
            if sha.finish().as_ref() != revision {
                return Err(StorageError::Stale);
            }
        }
        checkLeaf(&dir, name)?;
        let temp = format!(".codaTxn{}", Uuid::new_v4().simple());
        let mut opts = options();
        let file = dir.open_with(&temp, opts.write(true).create_new(true))?;
        struct HashingWriter<W> {
            inner: W,
            sha: Context,
        }
        impl<W: Write> Write for HashingWriter<W> {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                let n = self.inner.write(buf)?;
                self.sha.update(&buf[..n]);
                Ok(n)
            }
            fn flush(&mut self) -> io::Result<()> {
                self.inner.flush()
            }
        }
        let mut hw = HashingWriter {
            inner: io::BufWriter::with_capacity(64 * 1024, file),
            sha: Context::new(&SHA256),
        };
        let writeRes = writer(&mut hw).and_then(|()| hw.flush()).and_then(|()| {
            let file = hw
                .inner
                .into_inner()
                .map_err(io::IntoInnerError::into_error)?;
            file.sync_all()
        });
        let digest = match writeRes {
            Ok(()) => {
                let finish = hw.sha.finish();
                let mut out = [0u8; 32];
                out.copy_from_slice(finish.as_ref());
                out
            }
            Err(err) => {
                let _ = dirRemoveFile(&dir, &temp);
                return Err(err.into());
            }
        };
        let renameRes = match mode {
            WriteMode::Exclusive => renameExclusive(&dir, &temp, &dir, name),
            WriteMode::Atomic => dirRename(&dir, &temp, &dir, name),
            WriteMode::Append => unreachable!(),
        };
        if let Err(err) = renameRes {
            let _ = dirRemoveFile(&dir, &temp);
            return Err(err.into());
        }
        Ok(digest)
    }

    /// 单遍 CAS 追加写入（专用于 PDF 增量保存 `WriteMode::Append`）：
    /// 在排他写锁内一遍校验旧文件 SHA-256，保留同一哈希上下文向文件尾追加 `tailBytes` 并 `sync_all`，
    /// 写入失败时回滚截断到原长度，成功后直接返回追加后的新 SHA-256 与总字节数（免二次全量读盘）。
    pub fn appendWithCas(
        &self,
        relative: &str,
        expected: &[u8; 32],
        tailBytes: &[u8],
    ) -> Result<([u8; 32], u64), StorageError> {
        let parts = components(relative)?;
        let (name, parents) = parts.split_last().ok_or(StorageError::Invalid)?;
        let key = self.rootKey.joinParts(&parts);
        let _guard = WriteQueue::global().acquireLocal(
            &[key],
            LockKind::Write,
            false,
            self.sessionQueueScope.as_deref(),
            None,
        )?;
        self.allowWrite()?;
        let dir = descend(&self.dir, parents)?;

        let mut file = openFileReadWriteExisting(&dir, name).map_err(|e| {
            if e.code() == "ENOENT" {
                StorageError::Stale
            } else {
                e
            }
        })?;
        let mut sha = Context::new(&SHA256);
        let mut buf = [0u8; 64 * 1024];
        let mut origSize = 0u64;
        loop {
            let n = match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            };
            sha.update(&buf[..n]);
            origSize = origSize.saturating_add(n as u64);
        }
        if sha.clone().finish().as_ref() != expected {
            return Err(StorageError::Stale);
        }

        let endPos = file.seek(SeekFrom::End(0))?;
        if endPos != origSize {
            return Err(StorageError::Stale);
        }
        if let Err(e) = file.write_all(tailBytes).and_then(|()| file.sync_all()) {
            if file.metadata().is_ok_and(|m| m.len() != endPos) {
                let _ = file.set_len(endPos);
            }
            return Err(e.into());
        }

        sha.update(tailBytes);
        let finish = sha.finish();
        let mut out = [0u8; 32];
        out.copy_from_slice(finish.as_ref());
        Ok((out, endPos.saturating_add(tailBytes.len() as u64)))
    }

    /// 只检查 mkdir 所需的父目录是否已经存在，不枚举子项，也不持有整棵目录的锁。
    /// 随后的写入仍在锁内从同一目录句柄重新走一遍路径。
    pub fn directoryExists(&self, relative: &str) -> Result<bool, StorageError> {
        match descend(&self.dir, &components(relative)?) {
            Ok(_) => Ok(true),
            Err(e) if e.code() == "ENOENT" => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn mkdir(&self, relative: &str, recursive: bool) -> Result<(), StorageError> {
        let parts = components(relative)?;
        if parts.is_empty() {
            return Err(StorageError::Invalid);
        }
        let key = self.rootKey.joinParts(&parts);
        let _guard = WriteQueue::global().acquireLocal(
            &[key],
            LockKind::Write,
            false,
            self.sessionQueueScope.as_deref(),
            None,
        )?;
        self.allowWrite()?;

        if !recursive {
            let (name, parents) = parts.split_last().expect("non-empty parts");
            let parent = descend(&self.dir, parents)?;
            match parent.symlink_metadata(name) {
                Ok(m) if isLink(&m) => return Err(StorageError::Forbidden),
                Ok(_) => return Err(StorageError::AlreadyExists),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    dirCreateDir(&parent, name)?;
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            }
        }

        let mut dir = self.dir.try_clone()?;
        for part in &parts {
            match dir.symlink_metadata(part) {
                Ok(m) => {
                    if isLink(&m) {
                        return Err(StorageError::Forbidden);
                    }
                    if !m.is_dir() {
                        return Err(StorageError::Invalid);
                    }
                    dir = dir.open_dir_nofollow(part)?;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    dirCreateDir(&dir, part)?;
                    dir = dir.open_dir_nofollow(part)?;
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    pub fn moveEntry(&self, from: &str, to: &str, exclusive: bool) -> Result<(), StorageError> {
        let fromParts = components(from)?;
        let toParts = components(to)?;
        if fromParts.is_empty() || toParts.is_empty() || fromParts == toParts {
            return Err(StorageError::Invalid);
        }
        let fromKey = self.rootKey.joinParts(&fromParts);
        let toKey = self.rootKey.joinParts(&toParts);
        if fromKey.isPrefixOf(&toKey) && fromParts.len() < toParts.len() {
            return Err(StorageError::Invalid);
        }

        let _guard = WriteQueue::global().acquireLocal(
            &[fromKey, toKey],
            LockKind::Write,
            false,
            self.sessionQueueScope.as_deref(),
            None,
        )?;
        self.allowWrite()?;

        let (fromName, fromParents) = fromParts.split_last().expect("non-empty from");
        let (toName, toParents) = toParts.split_last().expect("non-empty to");
        let fromParent = descend(&self.dir, fromParents)?;
        let toParent = descend(&self.dir, toParents)?;

        let fromMeta = fromParent.symlink_metadata(fromName)?;
        if isLink(&fromMeta) || (!fromMeta.is_file() && !fromMeta.is_dir()) {
            return Err(StorageError::Forbidden);
        }

        match toParent.symlink_metadata(toName) {
            Ok(toMeta) => {
                if isLink(&toMeta) {
                    return Err(StorageError::Forbidden);
                }
                let dev = fromMeta.dev();
                let ino = fromMeta.ino();
                let sameEntity = if dev != 0 || ino != 0 {
                    dev == toMeta.dev() && ino == toMeta.ino()
                } else {
                    cfg!(windows)
                        && !crate::path::isUncPath(&self.canonPath)
                        && fromParents == toParents
                        && fromName.to_lowercase() == toName.to_lowercase()
                };
                if sameEntity {
                    // Case-only rename of the same physical entity on a case-insensitive FS.
                    dirRename(&fromParent, fromName, &toParent, toName)?;
                    return Ok(());
                }
                if exclusive {
                    return Err(StorageError::AlreadyExists);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }

        if exclusive {
            renameExclusive(&fromParent, fromName, &toParent, toName)?;
        } else {
            dirRename(&fromParent, fromName, &toParent, toName)?;
        }
        Ok(())
    }

    pub fn copy(&self, from: &str, to: &str, exclusive: bool) -> Result<(), StorageError> {
        let fromParts = components(from)?;
        let toParts = components(to)?;
        if fromParts.is_empty() || toParts.is_empty() {
            return Err(StorageError::Invalid);
        }
        let fromKey = self.rootKey.joinParts(&fromParts);
        let toKey = self.rootKey.joinParts(&toParts);
        if fromKey.isPrefixOf(&toKey) || toKey.isPrefixOf(&fromKey) {
            return Err(StorageError::Invalid);
        }

        let _guard = WriteQueue::global().acquireLocalMixed(
            &[(fromKey, LockKind::Read), (toKey, LockKind::Write)],
            false,
            self.sessionQueueScope.as_deref(),
            None,
        )?;
        self.allowWrite()?;

        let (fromName, fromParents) = fromParts.split_last().expect("non-empty from");
        let (toName, toParents) = toParts.split_last().expect("non-empty to");
        let fromParent = descend(&self.dir, fromParents)?;
        let toParent = descend(&self.dir, toParents)?;

        let fromMeta = fromParent.symlink_metadata(fromName)?;
        if isLink(&fromMeta) {
            return Err(StorageError::Forbidden);
        }
        if fromMeta.is_file() {
            return copySingleFile(&fromParent, fromName, &toParent, toName, exclusive);
        }
        if !fromMeta.is_dir() {
            return Err(StorageError::Forbidden);
        }

        match toParent.symlink_metadata(toName) {
            Ok(m) if isLink(&m) => return Err(StorageError::Forbidden),
            Ok(_) if exclusive => return Err(StorageError::AlreadyExists),
            Ok(m) if !m.is_dir() => return Err(StorageError::Invalid),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                dirCreateDir(&toParent, toName)?;
            }
            Err(e) => return Err(e.into()),
        }

        let srcRoot = fromParent.open_dir_nofollow(fromName)?;
        let dstRoot = toParent.open_dir_nofollow(toName)?;
        let mut stack = vec![(srcRoot, dstRoot, 0usize)];
        let mut nodes = 0usize;

        while let Some((srcDir, dstDir, depth)) = stack.pop() {
            for entryName in dirEntryNames(&srcDir)? {
                let Some(name) = entryName.to_str().map(str::to_owned) else {
                    continue;
                };
                if isInternalTempName(&name) {
                    continue;
                }
                nodes += 1;
                if nodes > maxCopyNodes {
                    return Err(StorageError::TooLarge);
                }
                let meta = srcDir.symlink_metadata(&name)?;
                if isLink(&meta) {
                    return Err(StorageError::Forbidden);
                }
                if meta.is_file() {
                    copySingleFile(&srcDir, &name, &dstDir, &name, exclusive)?;
                } else if meta.is_dir() {
                    if depth >= maxTreeDepth {
                        return Err(StorageError::Invalid);
                    }
                    match dstDir.symlink_metadata(&name) {
                        Ok(m) if isLink(&m) => return Err(StorageError::Forbidden),
                        Ok(_) if exclusive => return Err(StorageError::AlreadyExists),
                        Ok(m) if !m.is_dir() => return Err(StorageError::Invalid),
                        Ok(_) => {}
                        Err(e) if e.kind() == io::ErrorKind::NotFound => {
                            dirCreateDir(&dstDir, &name)?;
                        }
                        Err(e) => return Err(e.into()),
                    }
                    let nextSrc = srcDir.open_dir_nofollow(&name)?;
                    let nextDst = dstDir.open_dir_nofollow(&name)?;
                    stack.push((nextSrc, nextDst, depth + 1));
                } else {
                    return Err(StorageError::Forbidden);
                }
            }
        }
        Ok(())
    }

    pub fn remove(&self, relative: &str, recursive: bool) -> Result<(), StorageError> {
        let parts = components(relative)?;
        if parts.is_empty() {
            return Err(StorageError::Invalid);
        }
        let key = self.rootKey.joinParts(&parts);
        let _guard = WriteQueue::global().acquireLocal(
            &[key],
            LockKind::Write,
            false,
            self.sessionQueueScope.as_deref(),
            None,
        )?;
        self.allowWrite()?;

        let (name, parents) = parts.split_last().expect("non-empty parts");
        let parent = descend(&self.dir, parents)?;
        let meta = parent.symlink_metadata(name)?;
        if isLink(&meta) {
            return Err(StorageError::Forbidden);
        }
        if meta.is_file() {
            dirRemoveFile(&parent, name)?;
            return Ok(());
        }
        if !meta.is_dir() {
            return Err(StorageError::Forbidden);
        }
        if !recursive {
            dirRemoveDir(&parent, name)?;
            return Ok(());
        }

        struct RemoveFrame {
            dir: Dir,
            nameInParent: String,
            pendingDirs: Vec<String>,
            depth: usize,
            scanned: bool,
        }

        let rootDir = parent.open_dir_nofollow(name)?;
        let mut stack = vec![RemoveFrame {
            dir: rootDir,
            nameInParent: (*name).to_owned(),
            pendingDirs: Vec::new(),
            depth: 0,
            scanned: false,
        }];

        while let Some(frame) = stack.last_mut() {
            if !frame.scanned {
                frame.scanned = true;
                for entryName in dirEntryNames(&frame.dir)? {
                    let childName = entryName
                        .to_str()
                        .ok_or(StorageError::Invalid)?
                        .to_owned();
                    let childMeta = frame.dir.symlink_metadata(&childName)?;
                    if isLink(&childMeta) {
                        return Err(StorageError::Forbidden);
                    }
                    if childMeta.is_file() {
                        dirRemoveFile(&frame.dir, &childName)?;
                    } else if childMeta.is_dir() {
                        if frame.depth >= maxTreeDepth {
                            return Err(StorageError::Invalid);
                        }
                        frame.pendingDirs.push(childName);
                    } else {
                        return Err(StorageError::Forbidden);
                    }
                }
            }

            if let Some(subName) = frame.pendingDirs.pop() {
                let nextDepth = frame.depth + 1;
                let subDir = frame.dir.open_dir_nofollow(&subName)?;
                stack.push(RemoveFrame {
                    dir: subDir,
                    nameInParent: subName,
                    pendingDirs: Vec::new(),
                    depth: nextDepth,
                    scanned: false,
                });
            } else {
                let done = stack.pop().expect("non-empty stack");
                // Drop directory handle before removing it (required on Windows).
                drop(done.dir);
                if let Some(parentFrame) = stack.last() {
                    dirRemoveDir(&parentFrame.dir, &done.nameInParent)?;
                } else {
                    dirRemoveDir(&parent, &done.nameInParent)?;
                }
            }
        }
        Ok(())
    }
}

fn copySingleFile(
    srcDir: &Dir,
    srcName: &str,
    dstDir: &Dir,
    dstName: &str,
    exclusive: bool,
) -> Result<(), StorageError> {
    let mut srcFile = openFile(srcDir, srcName, false)?;
    match dstDir.symlink_metadata(dstName) {
        Ok(m) if isLink(&m) || !m.is_file() => return Err(StorageError::Forbidden),
        Ok(_) if exclusive => return Err(StorageError::AlreadyExists),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let temp = format!(".codaTxn{}", Uuid::new_v4().simple());
    let mut opts = options();
    let mut dstFile = dstDir.open_with(&temp, opts.write(true).create_new(true))?;
    let copyResult = io::copy(&mut srcFile, &mut dstFile).map(|_| ());
    drop(dstFile);
    let commitResult = copyResult.and_then(|()| {
        if exclusive {
            renameExclusive(dstDir, &temp, dstDir, dstName)
        } else {
            dirRename(dstDir, &temp, dstDir, dstName)
        }
    });
    if commitResult.is_err() {
        let _ = dirRemoveFile(dstDir, &temp);
    }
    Ok(commitResult?)
}

#[cfg(not(windows))]
fn renameExclusive(
    fromDir: &Dir,
    fromName: &str,
    toDir: &Dir,
    toName: &str,
) -> io::Result<()> {
    use rustix::{
        fs::{RenameFlags, renameat_with},
        io::Errno,
    };
    match renameat_with(fromDir, fromName, toDir, toName, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        // exFAT、SMB、部分 FUSE 不支持该标志：先独占建同名空条目占位，再替换自己的占位，仍不覆盖已有内容。
        Err(err) if [Errno::INVAL, Errno::NOTSUP, Errno::OPNOTSUPP, Errno::NOSYS].contains(&err) => {
            let isDir = fromDir.symlink_metadata(fromName)?.is_dir();
            if isDir {
                toDir.create_dir(toName)?;
            } else {
                drop(toDir.open_with(toName, options().write(true).create_new(true))?);
            }
            let result = dirRename(fromDir, fromName, toDir, toName);
            // 网络盘可能已改名却报错：源还在才清占位，避免删掉刚移过去的内容
            if result.is_err() && fromDir.symlink_metadata(fromName).is_ok() {
                let _ = if isDir { toDir.remove_dir(toName) } else { dirRemoveFile(toDir, toName) };
            }
            result
        }
        Err(err) => Err(err.into()),
    }
}

#[cfg(windows)]
fn renameExclusive(
    fromDir: &Dir,
    fromName: &str,
    toDir: &Dir,
    toName: &str,
) -> io::Result<()> {
    winHandleOps::winRenameAt(fromDir, fromName, toDir, toName, false)
}

/// 把已写好的临时文件发布到 `to`，已有同名条目时失败而不覆盖。供自行持有写队列锁的进程内受信写者使用。
pub fn renameExclusivePath(from: &Path, to: &Path) -> io::Result<()> {
    let split = |path: &Path| -> io::Result<(Dir, String)> {
        let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(io::ErrorKind::InvalidInput)?;
        Ok((
            Dir::open_ambient_dir(parent, ambient_authority())?,
            name.to_owned(),
        ))
    };
    let ((fromDir, fromName), (toDir, toName)) = (split(from)?, split(to)?);
    renameExclusive(&fromDir, &fromName, &toDir, &toName)
}

fn options() -> OpenOptions {
    let mut o = OpenOptions::new();
    o.follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        o.mode(0o600).custom_flags(libc::O_NONBLOCK);
    }
    o
}

fn checkLeaf(dir: &Dir, name: &str) -> Result<(), StorageError> {
    match dir.symlink_metadata(name) {
        Ok(m) if isLink(&m) || !m.is_file() => Err(StorageError::Forbidden),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn verifyDigest(file: File, limit: u64, expected: &[u8; 32]) -> Result<(), StorageError> {
    let mut reader = file.take(limit.saturating_add(1));
    let mut sha = Context::new(&SHA256);
    let mut buf = [0; 16384];
    let mut size = 0;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > limit {
            return Err(StorageError::TooLarge);
        }
        sha.update(&buf[..n]);
    }
    if sha.finish().as_ref() != expected {
        return Err(StorageError::Stale);
    }
    Ok(())
}

fn openFile(dir: &Dir, name: &str, append: bool) -> Result<File, StorageError> {
    checkLeaf(dir, name)?;
    let mut o = options();
    let file = dir.open_with(
        name,
        if append {
            o.write(true).create(true)
        } else {
            o.read(true)
        },
    )?;
    let meta = file.metadata()?;
    #[cfg(unix)]
    let multiLink = meta.nlink() != 1;
    #[cfg(not(unix))]
    let multiLink = meta.nlink() > 1;
    if !meta.is_file() || isLink(&meta) || multiLink {
        return Err(StorageError::Forbidden);
    }
    Ok(file)
}

fn openFileReadWriteExisting(dir: &Dir, name: &str) -> Result<File, StorageError> {
    checkLeaf(dir, name)?;
    let mut o = options();
    let file = dir.open_with(name, o.read(true).write(true))?;
    let meta = file.metadata()?;
    #[cfg(unix)]
    let multiLink = meta.nlink() != 1;
    #[cfg(not(unix))]
    let multiLink = meta.nlink() > 1;
    if !meta.is_file() || isLink(&meta) || multiLink {
        return Err(StorageError::Forbidden);
    }
    Ok(file)
}
