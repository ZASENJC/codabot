//! Cross-process synchronization helpers for Windows UNC and WSL 9P shares.
#![allow(non_snake_case, non_upper_case_globals)]

use crate::storage::{StorageError, WriteGuard};
use std::marker::PhantomData;
#[cfg(windows)]
use std::{
    io,
    path::Path,
    time::Duration,
};

#[cfg(windows)]
pub(crate) struct WinNamedMutexGuard {
    handle: windows_sys::Win32::Foundation::HANDLE,
    /// Win32 mutexes have OS-thread ownership affinity (`ReleaseMutex` must run on the acquiring thread).
    _notSend: PhantomData<*mut ()>,
}

#[cfg(windows)]
impl Drop for WinNamedMutexGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows_sys::Win32::System::Threading::ReleaseMutex(self.handle);
            let _ = windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

#[cfg(windows)]
pub(crate) fn wslLockKey(domain: &str, distro: &str, linuxPath: &str) -> String {
    use ring::digest::{SHA256, digest};
    let mut material = Vec::with_capacity(domain.len() + distro.len() + linuxPath.len() + 4);
    material.extend_from_slice(domain.as_bytes());
    material.push(0);
    material.extend_from_slice(distro.to_ascii_lowercase().as_bytes());
    material.push(0);
    material.extend_from_slice(linuxPath.as_bytes());
    let hash = digest(&SHA256, &material);
    let mut hex = String::with_capacity(64);
    for b in hash.as_ref() {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    format!(r"Global\CodaWslLock_{hex}")
}

#[cfg(windows)]
impl WinNamedMutexGuard {
    pub(crate) fn acquire(mutexName: &str, timeout: Duration) -> Result<Self, StorageError> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::{
            Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT},
            System::Threading::{CreateMutexW, WaitForSingleObject},
        };

        let wide: Vec<u16> = std::ffi::OsStr::new(mutexName)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
        if handle == 0 {
            return Err(StorageError::Io(io::Error::last_os_error()));
        }
        let timeoutMs = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX - 1);
        let wait = unsafe { WaitForSingleObject(handle, timeoutMs) };
        match wait {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self {
                handle,
                _notSend: PhantomData,
            }),
            WAIT_TIMEOUT => {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                Err(StorageError::Busy)
            }
            _ => {
                let err = io::Error::last_os_error();
                unsafe {
                    let _ = CloseHandle(handle);
                }
                Err(StorageError::Io(err))
            }
        }
    }
}

/// Guard held for the entire lifetime of a SQLite connection on a Windows UNC share.
/// Drops any cross-process mutex before releasing the in-process `WriteQueue` hold.
pub struct UncSqliteGuard {
    #[cfg(windows)]
    _mutex: Option<WinNamedMutexGuard>,
    #[allow(dead_code)]
    _queue: WriteGuard,
    _notSend: PhantomData<*mut ()>,
}

impl UncSqliteGuard {
    #[cfg(windows)]
    fn fromNativeLock(queue: WriteGuard) -> Self {
        Self {
            _mutex: None,
            _queue: queue,
            _notSend: PhantomData,
        }
    }

    #[cfg(windows)]
    fn fromWslMutex(mutex: WinNamedMutexGuard, queue: WriteGuard) -> Self {
        Self {
            _mutex: Some(mutex),
            _queue: queue,
            _notSend: PhantomData,
        }
    }
}

/// Probes whether a UNC share supports native Win32 `LockFileEx` byte-range locks:
/// - If supported (e.g. SMB2/SMB3), returns `"win32-longpath"` so SQLite retains its native
///   cross-process and cross-host file locking.
/// - If unsupported (`ERROR_INVALID_FUNCTION` / `ERROR_NOT_SUPPORTED`) on a local WSL UNC share,
///   acquires both the in-process `WriteQueue` write lock and a machine-wide kernel mutex for the
///   lifetime of the connection before allowing `"win32-longpath-none"`.
/// - If unsupported on a non-WSL remote share, returns an error instead of running lockless SQLite.
#[cfg(windows)]
pub fn acquireUncSqliteLock(dbPath: &Path) -> Result<(&'static str, UncSqliteGuard), StorageError> {
    use crate::storage::{LockKind, PathKey, WriteQueue, defaultWaitTimeout};

    let supportsFileLock = probeNativeFileLock(dbPath)?;
    let dbKey = PathKey::resolve(dbPath)?;
    let queueGuard = WriteQueue::global().acquireLocal(
        &[dbKey],
        LockKind::Write,
        false,
        None,
        Some(defaultWaitTimeout),
    )?;

    if supportsFileLock {
        return Ok(("win32-longpath", UncSqliteGuard::fromNativeLock(queueGuard)));
    }

    let mutexGuard =
        WinNamedMutexGuard::acquire(&wslSqliteMutexName(dbPath)?, defaultWaitTimeout)?;
    Ok((
        "win32-longpath-none",
        UncSqliteGuard::fromWslMutex(mutexGuard, queueGuard),
    ))
}

/// For a SQLite connection that stays open for a long time on a Windows UNC share, where holding a
/// cross-process lock for the connection's lifetime would lock out every other Coda app.
/// The caller opens the connection with [`Self::vfs`] in `DELETE` journal mode, serializes its own
/// in-process use (one connection behind one mutex), and holds [`Self::enter`] around every use.
/// On a share with native `LockFileEx` support SQLite locks the file itself and `enter` is a no-op;
/// on a local WSL share `enter` takes the same machine-wide mutex as [`acquireUncSqliteLock`].
#[derive(Clone, Debug)]
pub struct UncSqliteShare {
    vfs: &'static str,
    #[cfg(windows)]
    mutexName: Option<String>,
}

impl UncSqliteShare {
    /// Probes the share that holds `dbPath`; errors on a non-WSL share without file locks.
    #[cfg(windows)]
    pub fn probe(dbPath: &Path) -> Result<Self, StorageError> {
        if probeNativeFileLock(dbPath)? {
            return Ok(Self {
                vfs: "win32-longpath",
                mutexName: None,
            });
        }
        Ok(Self {
            vfs: "win32-longpath-none",
            mutexName: Some(wslSqliteMutexName(dbPath)?),
        })
    }

    pub fn vfs(&self) -> &'static str {
        self.vfs
    }

    /// Blocks (up to the default wait timeout, then `Busy`) until no other process uses the database.
    /// The returned access must be dropped on the thread that created it.
    pub fn enter(&self) -> Result<UncSqliteAccess, StorageError> {
        #[cfg(windows)]
        if let Some(name) = &self.mutexName {
            return Ok(UncSqliteAccess {
                _mutex: Some(WinNamedMutexGuard::acquire(
                    name,
                    crate::storage::defaultWaitTimeout,
                )?),
                _notSend: PhantomData,
            });
        }
        Ok(UncSqliteAccess {
            #[cfg(windows)]
            _mutex: None,
            _notSend: PhantomData,
        })
    }
}

/// One use of an [`UncSqliteShare`] connection; releases the cross-process mutex on drop.
pub struct UncSqliteAccess {
    #[cfg(windows)]
    _mutex: Option<WinNamedMutexGuard>,
    _notSend: PhantomData<*mut ()>,
}

#[cfg(windows)]
fn wslSqliteMutexName(dbPath: &Path) -> Result<String, StorageError> {
    let Some((distro, linuxDbPath)) = crate::path::parseWslUncPath(dbPath) else {
        return Err(StorageError::Io(io::Error::new(
            io::ErrorKind::Unsupported,
            "该网络共享不支持文件锁，无法安全访问本地数据库",
        )));
    };
    Ok(wslLockKey("sqlite", &distro, &linuxDbPath))
}

/// Whether the share holding `dbPath` supports `LockFileEx`, probed on a sibling `<name>.lock` file.
#[cfg(windows)]
fn probeNativeFileLock(dbPath: &Path) -> Result<bool, StorageError> {
    use crate::storage::isLink;
    use cap_fs_ext::{FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
    use cap_std::{
        ambient_authority,
        fs::{Dir, OpenOptions},
    };

    let parent = dbPath.parent().ok_or(StorageError::Invalid)?;
    let fileName = dbPath
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .ok_or(StorageError::Invalid)?;
    let lockName = format!("{fileName}.lock");

    let parentDir = Dir::open_ambient_dir(parent, ambient_authority())?;
    match parentDir.symlink_metadata(&lockName) {
        Ok(meta) if isLink(&meta) || !meta.is_file() => return Err(StorageError::Forbidden),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let mut opts = OpenOptions::new();
    opts.follow(FollowSymlinks::No)
        .read(true)
        .write(true)
        .create(true);
    let probeCapFile = parentDir.open_with(&lockName, &opts)?;
    let probeMeta = probeCapFile.metadata()?;
    if !probeMeta.is_file() || isLink(&probeMeta) || probeMeta.nlink() > 1 {
        return Err(StorageError::Forbidden);
    }
    let probeStd = probeCapFile.into_std();
    match probeStd.try_lock_shared() {
        Ok(()) => {
            let _ = probeStd.unlock();
            Ok(true)
        }
        Err(std::fs::TryLockError::WouldBlock) => Ok(true),
        Err(std::fs::TryLockError::Error(e)) if matches!(e.raw_os_error(), Some(1 | 50)) => Ok(false),
        Err(std::fs::TryLockError::Error(e)) => Err(StorageError::Io(e)),
    }
}
