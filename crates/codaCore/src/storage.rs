//! Blocking primitives for a workspace whose **only** file authority is Rust.
#![allow(non_snake_case, non_upper_case_globals)]
use crate::lease::Leases;
use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, File, Metadata, OpenOptions};
use parking_lot::{FairMutex, Mutex};
use ring::digest::{Context, SHA256};
use std::{
    collections::HashMap,
    fmt,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Weak},
    time::Duration,
};
use uuid::Uuid;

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
    let data = install.join("data");
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{Access, AtFlags, CWD, accessat};
        // This is the trusted shell layout, not a scoped plugin path. Keep
        // following an existing data mount/symlink exactly as the shell does.
        let candidate = if data.exists() { &data } else { install };
        if accessat(CWD, candidate, Access::WRITE_OK, AtFlags::empty()).is_err() {
            let base = match _xdg.filter(|p| !p.as_os_str().is_empty()) {
                Some(path) => absolute(path)?.to_owned(),
                None => _home.join(".local/share"),
            };
            return Ok(base.join("coda-bot/data"));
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
            Self::Io(e) => match e.kind() {
                K::NotFound => "ENOENT",
                K::AlreadyExists => "EEXIST",
                K::PermissionDenied => "EACCES",
                K::NotADirectory => "ENOTDIR",
                _ => "EIO",
            },
        }
    }
    pub fn status(&self) -> u16 {
        match self.code() {
            "EINVAL" | "ENOTDIR" => 400,
            "EACCES" => 403,
            "ENOENT" => 404,
            "leaseHeld" | "leaseLost" | "ESTALE" | "EEXIST" | "EBUSY" => 409,
            "EFBIG" => 413,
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

fn components(relative: &str) -> Result<Vec<&str>, StorageError> {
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

fn descend(root: &Dir, parts: &[&str]) -> Result<Dir, StorageError> {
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

fn isLink(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use cap_std::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

pub(crate) fn subdirectory(root: &Dir, path: &str) -> Result<Dir, StorageError> {
    descend(root, &components(path)?)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WriteMode {
    Atomic,
    Exclusive,
    Append,
}

#[derive(Clone)]
pub struct ScopedFiles {
    pub(crate) dir: Arc<Dir>,
    pub(crate) lease: Leases,
}

type Gate = FairMutex<()>;
static gates: LazyLock<Mutex<HashMap<DirectoryId, Weak<Gate>>>> = LazyLock::new(Default::default);

impl ScopedFiles {
    fn locked<T>(
        &self,
        path: &str,
        run: impl FnOnce(&Dir, &str) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let parts = components(path)?;
        let (name, parents) = parts.split_last().ok_or(StorageError::Invalid)?;
        let parent = descend(&self.dir, parents)?;
        let id = directoryId(&parent)?;
        // ACT: queue the directory, not the spelling. Case, Unicode and Windows short names
        // cannot split the gate. Unrelated parent directories can run concurrently.
        let gate = {
            let mut table = gates.lock();
            match table.get(&id).and_then(Weak::upgrade) {
                Some(g) => g,
                None => {
                    table.retain(|_, g| g.strong_count() != 0);
                    let g = Arc::new(Gate::new(()));
                    table.insert(id, Arc::downgrade(&g));
                    g
                }
            }
        };
        let _guard = gate
            .try_lock_for(Duration::from_secs(30))
            .ok_or(StorageError::Busy)?;
        run(&parent, name)
    }

    pub fn read(&self, relative: &str, limit: usize) -> Result<Vec<u8>, StorageError> {
        self.locked(relative, |dir, name| {
            let mut bytes = Vec::new();
            openFile(dir, name, false)?
                .take((limit as u64).saturating_add(1))
                .read_to_end(&mut bytes)?;
            if bytes.len() > limit {
                return Err(StorageError::TooLarge);
            }
            Ok(bytes)
        })
    }

    /// `expected` is the optional SHA-256 of the previous bytes (not JSON or decoded text).
    pub fn write(
        &self,
        relative: &str,
        bytes: &[u8],
        mode: WriteMode,
        expected: Option<&[u8; 32]>,
    ) -> Result<(), StorageError> {
        self.locked(relative, |dir, name| {
            self.lease.allowWrite()?;
            if let Some(revision) = expected {
                let mut file = openFile(dir, name, false).map_err(|e| {
                    if e.code() == "ENOENT" {
                        StorageError::Stale
                    } else {
                        e
                    }
                })?;
                let mut sha = Context::new(&SHA256);
                let mut buf = [0; 16384];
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
            if mode == WriteMode::Append {
                let mut file = openFile(dir, name, true)?;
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
            checkLeaf(dir, name)?;
            let temp = format!(".codaTxn{}", Uuid::new_v4().simple());
            let mut options = options();
            let mut file = dir.open_with(&temp, options.write(true).create_new(true))?;
            let result = file.write_all(bytes);
            drop(file);
            let result = result.and_then(|()| match mode {
                WriteMode::Exclusive => exclusive(dir, &temp, name),
                WriteMode::Atomic => dir.rename(&temp, dir, name),
                WriteMode::Append => unreachable!(),
            });
            if result.is_err() {
                let _ = dir.remove_file(&temp);
            }
            Ok(result?)
        })
    }
}

#[cfg(not(windows))]
fn exclusive(dir: &Dir, temp: &str, name: &str) -> io::Result<()> {
    use rustix::fs::{RenameFlags, renameat_with};
    Ok(renameat_with(dir, temp, dir, name, RenameFlags::NOREPLACE)?)
}

#[cfg(windows)]
fn exclusive(dir: &Dir, temp: &str, name: &str) -> io::Result<()> {
    // cap-std opens directory handles without FILE_SHARE_DELETE; keep the
    // parent pinned while MoveFileExW publishes the validated single leaf.
    let parent = winx::file::get_file_path(&dir.try_clone()?.into_std_file())?;
    tempfile::TempPath::try_from_path(parent.join(temp))?
        .persist_noclobber(parent.join(name))
        .map_err(|e| e.error)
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
    if !meta.is_file() || isLink(&meta) || meta.nlink() != 1 {
        return Err(StorageError::Forbidden);
    }
    Ok(file)
}
