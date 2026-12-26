//! One workspace authority across processes for `.coda.json` projects, and in-process for plain folders.
#![allow(non_snake_case, non_upper_case_globals)]
#[cfg(not(unix))]
use crate::storage::dirCreateDir;
#[cfg(windows)]
use crate::storage::{
    LockKind, WriteGuard, WriteQueue,
    uncLock::{WinNamedMutexGuard, wslLockKey},
};
use crate::storage::{
    DirectoryId, PathKey, ScopedFiles, StorageError, absolute, components, descend,
    dirRemoveFile, dirRename, directoryId, isLink, joinPartsToPath,
};
use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, DirBuilder, OpenOptions},
};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::File as StdFile,
    io::{self, Read, Write},
    path::Path,
    sync::{Arc, LazyLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

#[derive(Clone)]
pub struct Leases {
    dir: Arc<Dir>,
    canonPath: Arc<Path>,
    rootKey: PathKey,
    id: WorkspaceId,
    client: Arc<str>,
    label: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeaseOutcome {
    Granted { expiresAt: u64 },
    Held { holderLabel: Option<String> },
    Lost { holderLabel: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum WorkspaceId {
    Physical(DirectoryId, Option<cap_std::time::SystemTime>),
    Logical(PathKey),
}

struct LeaseHolder {
    client: Arc<str>,
    label: Arc<str>,
    expires: Instant,
}

#[derive(Default)]
struct Workspace {
    dir: Option<(Arc<Dir>, Arc<Path>)>,
    owner: Option<LeaseHolder>,
    revoked: HashSet<Arc<str>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskLeaseOwner {
    instance: String,
    pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pidNs: Option<String>,
    #[serde(default)]
    appName: String,
    client: String,
    #[serde(default)]
    label: String,
    expiresAtMs: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskRevoked {
    instance: String,
    client: String,
    expiresAtMs: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskLeaseState {
    #[serde(default)]
    owner: Option<DiskLeaseOwner>,
    #[serde(default)]
    revoked: Vec<DiskRevoked>,
}

struct FileLockDropGuard(StdFile);

impl Drop for FileLockDropGuard {
    fn drop(&mut self) {
        let _ = unlockFile(&self.0);
    }
}

enum LeaseLockGuard {
    File(#[allow(dead_code)] FileLockDropGuard),
    #[cfg(windows)]
    Wsl {
        _mutex: WinNamedMutexGuard,
        _queue: WriteGuard,
    },
}

static workspaces: LazyLock<Mutex<HashMap<WorkspaceId, Workspace>>> =
    LazyLock::new(Default::default);
static currentProcessInstanceId: LazyLock<String> =
    LazyLock::new(|| Uuid::new_v4().simple().to_string());
#[cfg(target_os = "linux")]
static currentProcessPidNs: LazyLock<Option<String>> = LazyLock::new(|| {
    std::fs::read_link("/proc/self/ns/pid")
        .ok()
        .and_then(|p| p.into_os_string().into_string().ok())
        .filter(|s| !s.is_empty())
});
static customAppName: LazyLock<RwLock<Option<String>>> = LazyLock::new(Default::default);

const lifetime: Duration = Duration::from_secs(90);
const revokedLifetimeMs: u64 = 2 * 60 * 60 * 1000;
const maxRevokedEntries: usize = 64;
const maxLeaseFileBytes: usize = 256 * 1024;
const maxLabelBytes: usize = 128;
const compiledAppName: Option<&str> = option_env!("CODA_APP_NAME");

fn validLabel(text: &str) -> bool {
    text.len() <= maxLabelBytes && !text.bytes().any(|b| b < 0x20 || b == 0x7f)
}

pub fn setAppName(name: &str) -> Result<(), StorageError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || !validLabel(trimmed) {
        return Err(StorageError::Invalid);
    }
    *customAppName.write() = Some(trimmed.to_owned());
    Ok(())
}

pub fn appName() -> String {
    if let Some(name) = customAppName.read().as_ref() {
        return name.clone();
    }
    compiledAppName
        .map(str::trim)
        .filter(|s| !s.is_empty() && validLabel(s))
        .unwrap_or("Coda Bot")
        .to_owned()
}

pub fn processInstanceId() -> &'static str {
    &currentProcessInstanceId
}

fn openWorkspaceDir(
    workspace: &Path,
) -> Result<(Arc<Dir>, Arc<Path>, PathKey, WorkspaceId), StorageError> {
    let abs = absolute(workspace)?;
    let canon = crate::path::canonicalizePath(abs)?;
    let rootKey = PathKey::resolve(&canon)?;
    let dir = Arc::new(Dir::open_ambient_dir(&canon, ambient_authority())?);
    let dirId = directoryId(&dir)?;
    let id = if dirId == (0, 0) || crate::path::isUncPath(&canon) {
        WorkspaceId::Logical(rootKey.clone())
    } else {
        WorkspaceId::Physical(dirId, dir.dir_metadata()?.created().ok())
    };
    Ok((dir, Arc::from(canon.as_path()), rootKey, id))
}

fn nonEmptyLabel(label: &str) -> Option<String> {
    (!label.is_empty()).then(|| label.to_owned())
}

fn currentTimeMs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn expiresAtMsFrom(nowMs: u64) -> u64 {
    nowMs.saturating_add(lifetime.as_millis() as u64)
}

fn expiresAt() -> u64 {
    expiresAtMsFrom(currentTimeMs())
}

fn isMobileTarget() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
}

fn isCodaProject(dir: &Dir) -> Result<bool, StorageError> {
    match dir.symlink_metadata(".coda.json") {
        Ok(meta) => Ok(meta.is_file() && !isLink(&meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn openCodaDir(dir: &Dir, create: bool) -> Result<Option<Dir>, StorageError> {
    match dir.symlink_metadata(".coda") {
        Ok(meta) => {
            if isLink(&meta) || !meta.is_dir() {
                return Err(StorageError::Forbidden);
            }
            Ok(Some(dir.open_dir_nofollow(".coda")?))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if !create {
                return Ok(None);
            }
            #[cfg(unix)]
            let createRes = {
                use cap_std::fs::DirBuilderExt;
                let mut builder = DirBuilder::new();
                builder.mode(0o700);
                dir.create_dir_with(".coda", &builder)
            };
            #[cfg(not(unix))]
            let createRes = dirCreateDir(dir, ".coda");
            #[cfg(not(unix))]
            let _ = DirBuilder::new;
            match createRes {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err.into()),
            }
            let meta = dir.symlink_metadata(".coda")?;
            if isLink(&meta) || !meta.is_dir() {
                return Err(StorageError::Forbidden);
            }
            Ok(Some(dir.open_dir_nofollow(".coda")?))
        }
        Err(e) => Err(e.into()),
    }
}

fn lockFileExclusive(file: &StdFile) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let fd = file.as_raw_fd();
        loop {
            if unsafe { libc::flock(fd, libc::LOCK_EX) } == 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(err);
            }
        }
    }
    #[cfg(not(unix))]
    {
        file.lock()
    }
}

fn unlockFile(file: &StdFile) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(not(unix))]
    {
        file.unlock()
    }
}

fn lockCodaLease(
    codaDir: &Dir,
    #[cfg_attr(not(windows), allow(unused_variables))] codaCanonPath: &Path,
) -> Result<LeaseLockGuard, StorageError> {
    match codaDir.symlink_metadata("lease.lock") {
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
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = codaDir.open_with("lease.lock", &opts)?;
    let meta = file.metadata()?;
    #[cfg(unix)]
    let multiLink = meta.nlink() != 1;
    #[cfg(not(unix))]
    let multiLink = meta.nlink() > 1;
    if !meta.is_file() || isLink(&meta) || multiLink {
        return Err(StorageError::Forbidden);
    }
    let stdFile = file.into_std();
    match lockFileExclusive(&stdFile) {
        Ok(()) => Ok(LeaseLockGuard::File(FileLockDropGuard(stdFile))),
        #[cfg(windows)]
        Err(e) if matches!(e.raw_os_error(), Some(1 | 50)) => {
            let Some((distro, linuxPath)) = crate::path::parseWslUncPath(codaCanonPath) else {
                return Err(StorageError::Io(e));
            };
            let lockKey = PathKey::resolve(&codaCanonPath.join("lease.lock"))?;
            let queueGuard = WriteQueue::global().acquireLocal(
                &[lockKey],
                LockKind::Write,
                false,
                None,
                Some(Duration::from_secs(15)),
            )?;
            let mutexGuard = WinNamedMutexGuard::acquire(
                &wslLockKey("lease", &distro, &linuxPath),
                Duration::from_secs(15),
            )?;
            Ok(LeaseLockGuard::Wsl {
                _mutex: mutexGuard,
                _queue: queueGuard,
            })
        }
        Err(e) => Err(e.into()),
    }
}

fn readDiskLease(codaDir: &Dir) -> Result<DiskLeaseState, StorageError> {
    match codaDir.symlink_metadata("lease.json") {
        Ok(meta) => {
            if isLink(&meta) || !meta.is_file() {
                return Err(StorageError::Forbidden);
            }
            if meta.len() > maxLeaseFileBytes as u64 {
                return Err(StorageError::TooLarge);
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(DiskLeaseState::default()),
        Err(e) => return Err(e.into()),
    }
    let mut opts = OpenOptions::new();
    opts.follow(FollowSymlinks::No).read(true);
    let file = codaDir.open_with("lease.json", &opts)?;
    let meta = file.metadata()?;
    #[cfg(unix)]
    let multiLink = meta.nlink() != 1;
    #[cfg(not(unix))]
    let multiLink = meta.nlink() > 1;
    if !meta.is_file() || isLink(&meta) || multiLink {
        return Err(StorageError::Forbidden);
    }
    let mut bytes = Vec::new();
    file.take((maxLeaseFileBytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() > maxLeaseFileBytes {
        return Err(StorageError::TooLarge);
    }
    Ok(serde_json::from_slice(&bytes).unwrap_or_default())
}

fn writeDiskLease(codaDir: &Dir, state: &DiskLeaseState) -> Result<(), StorageError> {
    if state.owner.is_none() && state.revoked.is_empty() {
        return match dirRemoveFile(codaDir, "lease.json") {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        };
    }
    let bytes = serde_json::to_vec(state)
        .map_err(|err| StorageError::Io(io::Error::new(io::ErrorKind::InvalidData, err)))?;
    let temp = format!(".codaTxn{}", Uuid::new_v4().simple());
    let mut opts = OpenOptions::new();
    opts.follow(FollowSymlinks::No).write(true).create_new(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = codaDir.open_with(&temp, &opts)?;
    let writeResult = file.write_all(&bytes).and_then(|()| file.flush());
    drop(file);
    let commitResult = writeResult.and_then(|()| dirRename(codaDir, &temp, codaDir, "lease.json"));
    if commitResult.is_err() {
        let _ = dirRemoveFile(codaDir, &temp);
    }
    Ok(commitResult?)
}

#[cfg(target_os = "linux")]
fn currentPidNs() -> Option<&'static str> {
    currentProcessPidNs.as_deref()
}

#[cfg(not(target_os = "linux"))]
fn currentPidNs() -> Option<&'static str> {
    None
}

#[cfg(target_os = "linux")]
fn isLinuxZombieOrDead(pid: i32) -> bool {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        && let Some(afterComm) = stat.rsplit_once(')').map(|(_, rest)| rest.trim_start())
        && matches!(afterComm.as_bytes().first(), Some(b'Z' | b'X' | b'x'))
    {
        return true;
    }
    false
}

#[cfg(target_os = "linux")]
fn isLinuxProcessAlive(pid: u32, samePidNs: bool) -> bool {
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        return true;
    }
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    if unsafe { libc::kill(pid, 0) } == 0 {
        if samePidNs && isLinuxZombieOrDead(pid) {
            return false;
        }
        return true;
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::ESRCH) {
        return false;
    }
    if err.raw_os_error() == Some(libc::EPERM) && samePidNs && isLinuxZombieOrDead(pid) {
        return false;
    }
    // EPERM 或其他未知错误（含缺失 pidNs 的旧记录命中 pid<=2 / 内核线程）保守视为未知，
    // 严格回退租约过期时间，绝不静默强抢跨容器或权限隔离的活租约。
    true
}

#[cfg(not(target_os = "linux"))]
fn isProcessAlive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        return true;
    }
    #[cfg(unix)]
    {
        let Ok(pid) = i32::try_from(pid) else {
            return false;
        };
        if pid <= 0 {
            return false;
        }
        if unsafe { libc::kill(pid, 0) } == 0 {
            return true;
        }
        let err = io::Error::last_os_error();
        err.raw_os_error() != Some(libc::ESRCH)
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows_sys::Win32::{
            Foundation::{ERROR_INVALID_PARAMETER, WAIT_OBJECT_0},
            System::Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
                WaitForSingleObject,
            },
        };
        let raw = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        if raw == 0 {
            let err = io::Error::last_os_error();
            return err.raw_os_error() != Some(ERROR_INVALID_PARAMETER as i32);
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(raw as _) };
        let wait = unsafe { WaitForSingleObject(raw, 0) };
        drop(handle);
        wait != WAIT_OBJECT_0
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        true
    }
}

#[cfg(target_os = "linux")]
fn ownerActive(holder: &DiskLeaseOwner, nowMs: u64) -> bool {
    if holder.expiresAtMs <= nowMs {
        return false;
    }
    if holder.instance == processInstanceId() {
        return true;
    }
    let samePidNs = match (holder.pidNs.as_deref(), currentPidNs()) {
        (Some(ownerNs), Some(selfNs)) => {
            if ownerNs != selfNs {
                // 跨 PID 命名空间（如 Flatpak 沙箱与宿主机）的 PID 不可互查，
                // 跳过本机 PID 探测并严格按租约过期时间判定存活。
                return true;
            }
            true
        }
        _ => false,
    };
    isLinuxProcessAlive(holder.pid, samePidNs)
}

#[cfg(not(target_os = "linux"))]
fn ownerActive(holder: &DiskLeaseOwner, nowMs: u64) -> bool {
    holder.expiresAtMs > nowMs
        && (holder.instance == processInstanceId() || isProcessAlive(holder.pid))
}

fn sameHolder(holder: &DiskLeaseOwner, client: &str) -> bool {
    holder.instance == processInstanceId() && holder.client == client
}

fn conflictLabel(holder: &DiskLeaseOwner) -> Option<String> {
    if holder.instance == processInstanceId() {
        nonEmptyLabel(&holder.label)
    } else {
        nonEmptyLabel(&holder.label).or_else(|| nonEmptyLabel(&holder.appName))
    }
}

fn pruneRevoked(revoked: &mut Vec<DiskRevoked>, nowMs: u64) {
    revoked.retain(|entry| entry.expiresAtMs > nowMs);
    if revoked.len() > maxRevokedEntries {
        let excess = revoked.len() - maxRevokedEntries;
        revoked.drain(..excess);
    }
}

fn recordRevoked(revoked: &mut Vec<DiskRevoked>, instance: String, client: String, nowMs: u64) {
    revoked.retain(|entry| !(entry.instance == instance && entry.client == client));
    revoked.push(DiskRevoked {
        instance,
        client,
        expiresAtMs: nowMs.saturating_add(revokedLifetimeMs),
    });
    pruneRevoked(revoked, nowMs);
}

fn isClientRevoked(revoked: &[DiskRevoked], client: &str, nowMs: u64) -> bool {
    revoked
        .iter()
        .any(|entry| entry.instance == processInstanceId() && entry.client == client && entry.expiresAtMs > nowMs)
}

fn assertWriteInMemory(id: &WorkspaceId, client: Option<&str>) -> Result<(), StorageError> {
    let now = Instant::now();
    if let Some(entry) = workspaces.lock().get(id) {
        let heldByOther = entry
            .owner
            .as_ref()
            .is_some_and(|holder| client != Some(holder.client.as_ref()) && holder.expires > now);
        let isRevoked = client.is_some_and(|id| entry.revoked.contains(id));
        if heldByOther || isRevoked {
            return Err(StorageError::Lost);
        }
    }
    Ok(())
}

fn assertWriteByDir(
    dir: &Dir,
    dirPath: &Path,
    id: &WorkspaceId,
    client: Option<&str>,
) -> Result<(), StorageError> {
    let client = client.filter(|c| !c.is_empty());
    if isCodaProject(dir)? {
        let diskCheck = (|| -> Result<Option<()>, StorageError> {
            let Some(codaDir) = openCodaDir(dir, false)? else {
                return Ok(None);
            };
            let codaPath = dirPath.join(".coda");
            let _lock = lockCodaLease(&codaDir, &codaPath)?;
            let disk = readDiskLease(&codaDir)?;
            let nowMs = currentTimeMs();
            if let Some(holder) = disk.owner.as_ref()
                && ownerActive(holder, nowMs)
                && !client.is_some_and(|c| sameHolder(holder, c))
            {
                return Err(StorageError::Lost);
            }
            if let Some(c) = client
                && isClientRevoked(&disk.revoked, c, nowMs)
            {
                return Err(StorageError::Lost);
            }
            Ok(Some(()))
        })();
        match diskCheck {
            Ok(Some(())) => return Ok(()),
            Ok(None) => {}
            Err(StorageError::Lost) => return Err(StorageError::Lost),
            Err(_) if isMobileTarget() => {}
            Err(err) => return Err(err),
        }
    }
    assertWriteInMemory(id, client)
}

impl Leases {
    pub fn open(workspace: &Path, trustedClient: &str) -> Result<Self, StorageError> {
        Self::openWithLabel(workspace, trustedClient, "")
    }

    pub fn openWithLabel(
        workspace: &Path,
        trustedClient: &str,
        label: &str,
    ) -> Result<Self, StorageError> {
        if trustedClient.is_empty() || !validLabel(label) {
            return Err(StorageError::Invalid);
        }
        let (dir, canonPath, rootKey, id) = openWorkspaceDir(workspace)?;
        Ok(Self {
            dir,
            canonPath,
            rootKey,
            id,
            client: trustedClient.into(),
            label: label.into(),
        })
    }

    /// Read-only write guard matching desktop lease semantics:
    /// allows writes without a `clientId` when no other client holds an active lease;
    /// rejects writes when another client holds an active lease or this `clientId` was revoked.
    pub fn assertWrite(workspace: &Path, clientId: Option<&str>) -> Result<(), StorageError> {
        let (dir, canonPath, _, id) = openWorkspaceDir(workspace)?;
        assertWriteByDir(&dir, &canonPath, &id, clientId)
    }

    /// Derive the granted subdirectory from this workspace, not from a caller's path or client ID.
    pub fn scope(&self, grantedDirectory: &str) -> Result<ScopedFiles, StorageError> {
        self.scopeInQueue(grantedDirectory, None)
    }

    /// The trusted host passes its current WriteQueue scope for session-file reads and CAS.
    pub fn scopeInQueue(
        &self,
        grantedDirectory: &str,
        scope: Option<&str>,
    ) -> Result<ScopedFiles, StorageError> {
        let parts = components(grantedDirectory)?;
        let dir = descend(&self.dir, &parts)?;
        let canonPath = Arc::from(joinPartsToPath(&self.canonPath, &parts));
        let rootKey = self.rootKey.joinParts(&parts);
        Ok(ScopedFiles {
            dir: Arc::new(dir),
            canonPath,
            rootKey,
            lease: Some(self.clone()),
            sessionQueueScope: scope.map(Arc::from),
        })
    }

    pub fn claim(&self) -> Result<u64, StorageError> {
        match self.claimSync(false)? {
            LeaseOutcome::Granted { expiresAt } => Ok(expiresAt),
            LeaseOutcome::Held { .. } => Err(StorageError::Held),
            LeaseOutcome::Lost { .. } => Err(StorageError::Lost),
        }
    }

    /// Not a C1 operation. The host must have the owner's explicit confirmation.
    pub fn takeOver(&self) -> Result<u64, StorageError> {
        match self.claimSync(true)? {
            LeaseOutcome::Granted { expiresAt } => Ok(expiresAt),
            LeaseOutcome::Held { .. } => Err(StorageError::Held),
            LeaseOutcome::Lost { .. } => Err(StorageError::Lost),
        }
    }

    /// Atomically claims or takes over the workspace lease and returns holder label on conflict.
    /// Storage failures stay `Err`; they are not reported as a lost lease.
    pub fn claimDetailed(&self, confirmed: bool) -> Result<LeaseOutcome, StorageError> {
        self.claimSync(confirmed)
    }

    fn diskOwner(&self, label: &str, expiresAtMs: u64) -> DiskLeaseOwner {
        DiskLeaseOwner {
            instance: processInstanceId().to_owned(),
            pid: std::process::id(),
            pidNs: currentPidNs().map(str::to_owned),
            appName: appName(),
            client: self.client.to_string(),
            label: label.to_owned(),
            expiresAtMs,
        }
    }

    fn claimSync(&self, confirmed: bool) -> Result<LeaseOutcome, StorageError> {
        if isCodaProject(&self.dir)? {
            let diskResult = (|| -> Result<LeaseOutcome, StorageError> {
                let codaDir = openCodaDir(&self.dir, true)?.ok_or(StorageError::NotFound)?;
                let codaPath = self.canonPath.join(".coda");
                let _lock = lockCodaLease(&codaDir, &codaPath)?;
                let mut table = workspaces.lock();
                let entry = table.entry(self.id.clone()).or_default();
                entry.dir = Some((self.dir.clone(), self.canonPath.clone()));
                let mut disk = readDiskLease(&codaDir)?;
                let now = Instant::now();
                let nowMs = currentTimeMs();
                pruneRevoked(&mut disk.revoked, nowMs);
                if let Some(holder) = disk.owner.as_ref()
                    && !sameHolder(holder, &self.client)
                {
                    if ownerActive(holder, nowMs) && !confirmed {
                        return Ok(LeaseOutcome::Held {
                            holderLabel: conflictLabel(holder),
                        });
                    }
                    let oldInstance = holder.instance.clone();
                    let oldClient = holder.client.clone();
                    if oldInstance == processInstanceId() {
                        entry.revoked.insert(Arc::from(oldClient.as_str()));
                    }
                    recordRevoked(&mut disk.revoked, oldInstance, oldClient, nowMs);
                } else if disk.owner.is_none()
                    && let Some(memHolder) = &entry.owner
                    && memHolder.client != self.client
                {
                    if memHolder.expires > now && !confirmed {
                        return Ok(LeaseOutcome::Held {
                            holderLabel: Some(memHolder.label.to_string()),
                        });
                    }
                    let oldClient = memHolder.client.to_string();
                    entry.revoked.insert(memHolder.client.clone());
                    recordRevoked(
                        &mut disk.revoked,
                        processInstanceId().to_owned(),
                        oldClient,
                        nowMs,
                    );
                }
                disk.revoked.retain(|item| {
                    !(item.instance == processInstanceId() && item.client == self.client.as_ref())
                });
                entry.revoked.remove(&self.client);
                let nextExpiresMs = expiresAtMsFrom(nowMs);
                disk.owner = Some(self.diskOwner(&self.label, nextExpiresMs));
                writeDiskLease(&codaDir, &disk)?;
                entry.owner = Some(LeaseHolder {
                    client: self.client.clone(),
                    label: self.label.clone(),
                    expires: now + lifetime,
                });
                Ok(LeaseOutcome::Granted {
                    expiresAt: nextExpiresMs,
                })
            })();
            match diskResult {
                Ok(outcome) => return Ok(outcome),
                Err(_) if isMobileTarget() => {}
                Err(err) => return Err(err),
            }
        }
        Ok(self.claimMemory(confirmed))
    }

    fn claimMemory(&self, confirmed: bool) -> LeaseOutcome {
        let mut table = workspaces.lock();
        let entry = table.entry(self.id.clone()).or_default();
        entry.dir = Some((self.dir.clone(), self.canonPath.clone()));
        let now = Instant::now();
        if let Some(holder) = &entry.owner
            && holder.client != self.client
        {
            if holder.expires > now && !confirmed {
                return LeaseOutcome::Held {
                    holderLabel: nonEmptyLabel(&holder.label),
                };
            }
            entry.revoked.insert(holder.client.clone());
        }
        entry.revoked.remove(&self.client);
        entry.owner = Some(LeaseHolder {
            client: self.client.clone(),
            label: self.label.clone(),
            expires: now + lifetime,
        });
        LeaseOutcome::Granted {
            expiresAt: expiresAt(),
        }
    }

    pub fn renew(&self) -> Result<u64, StorageError> {
        match self.renewSync()? {
            LeaseOutcome::Granted { expiresAt } => Ok(expiresAt),
            LeaseOutcome::Held { .. } => Err(StorageError::Held),
            LeaseOutcome::Lost { .. } => Err(StorageError::Lost),
        }
    }

    /// Atomically renews the lease and returns current holder label if lost.
    /// Storage failures stay `Err` so callers can treat them as transient instead of a lost lease.
    pub fn renewDetailed(&self) -> Result<LeaseOutcome, StorageError> {
        self.renewSync()
    }

    fn renewSync(&self) -> Result<LeaseOutcome, StorageError> {
        if isCodaProject(&self.dir)? {
            let diskResult = (|| -> Result<LeaseOutcome, StorageError> {
                let Some(codaDir) = openCodaDir(&self.dir, false)? else {
                    let mut table = workspaces.lock();
                    if let Some(entry) = table.get_mut(&self.id)
                        && entry
                            .owner
                            .as_ref()
                            .is_some_and(|holder| holder.client == self.client)
                    {
                        entry.owner = None;
                    }
                    return Ok(LeaseOutcome::Lost { holderLabel: None });
                };
                let codaPath = self.canonPath.join(".coda");
                let _lock = lockCodaLease(&codaDir, &codaPath)?;
                let mut table = workspaces.lock();
                let mut disk = readDiskLease(&codaDir)?;
                let now = Instant::now();
                let nowMs = currentTimeMs();
                pruneRevoked(&mut disk.revoked, nowMs);
                let holder = match disk.owner.take() {
                    Some(holder) => holder,
                    None => {
                        // 领取时目录还没有 `.coda.json`（如 Science 打开空文件夹后才初始化成工程），占用只登记在进程内表。
                        // 磁盘尚无主人、本端未被吊销且进程内表仍记本端持有时，在已持有的 `lease.lock` 下把占用迁到磁盘，
                        // 不把工程初始化误判为失去占用。
                        // ACT: 只凭进程内表认定本端一直持有，分不清 `lease.json` 从未写入与被网盘同步或外部程序删除，两者都写回本端；
                        // 迁移前（至多一个心跳间隔）若他进程按无主领取，下一拍以对方为准失去占用。要更严需在工程初始化处显式补领取。
                        let memoryLabel = table
                            .get(&self.id)
                            .and_then(|entry| entry.owner.as_ref())
                            // 进程内占用已过期（期间他进程可能领取、编辑后又释放）就不再迁移，按失去占用处理。
                            .filter(|h| h.client == self.client && h.expires > now)
                            .map(|h| h.label.to_string());
                        match memoryLabel {
                            Some(label) if !isClientRevoked(&disk.revoked, &self.client, nowMs) => {
                                self.diskOwner(&label, expiresAtMsFrom(nowMs))
                            }
                            _ => {
                                if let Some(entry) = table.get_mut(&self.id)
                                    && entry
                                        .owner
                                        .as_ref()
                                        .is_some_and(|h| h.client == self.client)
                                {
                                    entry.owner = None;
                                }
                                return Ok(LeaseOutcome::Lost { holderLabel: None });
                            }
                        }
                    }
                };
                let holder = disk.owner.insert(holder);
                if !sameHolder(holder, &self.client) {
                    let holderLabel = ownerActive(holder, nowMs)
                        .then(|| conflictLabel(holder))
                        .flatten();
                    if let Some(entry) = table.get_mut(&self.id)
                        && entry
                            .owner
                            .as_ref()
                            .is_some_and(|h| h.client == self.client)
                    {
                        entry.owner = None;
                    }
                    return Ok(LeaseOutcome::Lost { holderLabel });
                }
                if isClientRevoked(&disk.revoked, &self.client, nowMs) {
                    disk.owner = None;
                    let _ = writeDiskLease(&codaDir, &disk);
                    if let Some(entry) = table.get_mut(&self.id)
                        && entry
                            .owner
                            .as_ref()
                            .is_some_and(|h| h.client == self.client)
                    {
                        entry.owner = None;
                    }
                    return Ok(LeaseOutcome::Lost { holderLabel: None });
                }
                let nextExpiresMs = expiresAtMsFrom(nowMs);
                holder.expiresAtMs = nextExpiresMs;
                holder.pid = std::process::id();
                holder.pidNs = currentPidNs().map(str::to_owned);
                holder.appName = appName();
                let holderLabel = holder.label.clone();
                writeDiskLease(&codaDir, &disk)?;
                let entry = table.entry(self.id.clone()).or_default();
                entry.dir = Some((self.dir.clone(), self.canonPath.clone()));
                entry.revoked.remove(&self.client);
                entry.owner = Some(LeaseHolder {
                    client: self.client.clone(),
                    label: Arc::from(holderLabel.as_str()),
                    expires: now + lifetime,
                });
                Ok(LeaseOutcome::Granted {
                    expiresAt: nextExpiresMs,
                })
            })();
            match diskResult {
                Ok(outcome) => return Ok(outcome),
                Err(_) if isMobileTarget() => {}
                Err(err) => return Err(err),
            }
        }
        Ok(self.renewMemory())
    }

    fn renewMemory(&self) -> LeaseOutcome {
        let mut table = workspaces.lock();
        let Some(holder) = table.get_mut(&self.id).and_then(|e| e.owner.as_mut()) else {
            return LeaseOutcome::Lost { holderLabel: None };
        };
        if holder.client != self.client {
            return LeaseOutcome::Lost {
                holderLabel: nonEmptyLabel(&holder.label),
            };
        }
        holder.expires = Instant::now() + lifetime;
        LeaseOutcome::Granted {
            expiresAt: expiresAt(),
        }
    }

    pub fn release(&self) {
        let codaPath = self.canonPath.join(".coda");
        if matches!(isCodaProject(&self.dir), Ok(true))
            && let Ok(Some(codaDir)) = openCodaDir(&self.dir, false)
            && let Ok(_lock) = lockCodaLease(&codaDir, &codaPath)
        {
            self.releaseMemory();
            if let Ok(mut disk) = readDiskLease(&codaDir)
                && disk
                    .owner
                    .as_ref()
                    .is_some_and(|holder| sameHolder(holder, &self.client))
            {
                disk.owner = None;
                pruneRevoked(&mut disk.revoked, currentTimeMs());
                let _ = writeDiskLease(&codaDir, &disk);
            }
            return;
        }
        self.releaseMemory();
    }

    fn releaseMemory(&self) {
        let mut table = workspaces.lock();
        if let Some(entry) = table.get_mut(&self.id)
            && entry
                .owner
                .as_ref()
                .is_some_and(|holder| holder.client == self.client)
        {
            entry.owner = None;
            // 保留撤销记录时也要放开目录句柄，否则 Windows 无法删除已释放的工程目录。
            entry.dir = None;
            if entry.revoked.is_empty() {
                table.remove(&self.id);
            }
        }
    }

    /// Clears all active workspace leases owned by this process and returns how many entries were cleared.
    pub fn releaseAll() -> usize {
        let (count, dirs) = {
            let mut table = workspaces.lock();
            let count = table.len();
            let dirs: Vec<(Arc<Dir>, Arc<Path>)> = table
                .drain()
                .filter_map(|(_, entry)| entry.owner.and(entry.dir))
                .collect();
            (count, dirs)
        };
        for (dir, dirPath) in dirs {
            if !matches!(isCodaProject(&dir), Ok(true)) {
                continue;
            }
            let Ok(Some(codaDir)) = openCodaDir(&dir, false) else {
                continue;
            };
            let codaPath = dirPath.join(".coda");
            let Ok(_lock) = lockCodaLease(&codaDir, &codaPath) else {
                continue;
            };
            let Ok(mut disk) = readDiskLease(&codaDir) else {
                continue;
            };
            if disk
                .owner
                .as_ref()
                .is_some_and(|holder| holder.instance == processInstanceId())
            {
                disk.owner = None;
                pruneRevoked(&mut disk.revoked, currentTimeMs());
                let _ = writeDiskLease(&codaDir, &disk);
            }
        }
        count
    }

    pub(crate) fn allowWrite(&self) -> Result<(), StorageError> {
        assertWriteByDir(&self.dir, &self.canonPath, &self.id, Some(&self.client))
    }
}

// ---- 跨 App 同步绑定锁（Harness 工作树镜像同步，见 docs/harnessRemoteDesign.md §3.1） ----

/// 绑定锁持有者信息文件的最大字节数。
const maxBindingInfoBytes: u64 = 4096;

/// 同步绑定锁的持有句柄：丢弃（含进程退出、崩溃）即释放，锁文件由操作系统自动回收。
pub struct SyncBindingLock {
    _file: StdFile,
    infoPath: std::path::PathBuf,
}

impl Drop for SyncBindingLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.infoPath);
    }
}

#[derive(Debug)]
pub enum SyncBindingLockError {
    /// 已被另一个绑定持有；`holder` 为持有方的 App 名（读不到时为空）。
    Held { holder: Option<String> },
    /// 本地目录不存在（被删除、改名或所在磁盘未挂载）。
    DirectoryMissing,
    /// 目录无法访问或锁位置不可写；`detail` 为操作系统给出的原因，供界面展示与排查。
    Unavailable { detail: String },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BindingLockInfo {
    appName: String,
    pid: u32,
}

/// 所有产品共用的用户级锁目录：位于各产品数据目录之外，绝不进入项目目录。
/// Linux：`$XDG_STATE_HOME/coda-shared/syncBindingLocks`（缺省 `~/.local/state/…`）；
/// macOS：`~/Library/Application Support/coda-shared/syncBindingLocks`；
/// Windows：`%LOCALAPPDATA%\coda-shared\syncBindingLocks`。
pub fn syncBindingLockRoot() -> Option<std::path::PathBuf> {
    let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
    #[cfg(windows)]
    let base = env("LOCALAPPDATA").or_else(|| env("USERPROFILE").map(|p| p.join("AppData").join("Local")));
    #[cfg(target_os = "macos")]
    let base = env("HOME").map(|p| p.join("Library").join("Application Support"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = env("XDG_STATE_HOME").filter(|p| p.is_absolute()).or_else(|| env("HOME").map(|p| p.join(".local").join("state")));
    base.map(|p| p.join("coda-shared").join("syncBindingLocks"))
}

/// 以本地目录身份（`DirectoryId`，取不到时退回规范化路径）为键的锁文件名。
fn bindingLockKey(directory: &Path) -> Result<String, StorageError> {
    use ring::digest::{SHA256, digest};
    let abs = absolute(directory)?;
    let canon = crate::path::canonicalizePath(abs)?;
    let dir = Dir::open_ambient_dir(&canon, ambient_authority())?;
    let id = directoryId(&dir)?;
    let material = if id == (0, 0) {
        format!("path\0{}", canon.to_string_lossy().to_lowercase())
    } else {
        format!("id\0{}\0{}", id.0, id.1)
    };
    let hash = digest(&SHA256, material.as_bytes());
    Ok(hash.as_ref().iter().take(16).map(|b| format!("{b:02x}")).collect())
}

fn readBindingHolder(infoPath: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    StdFile::open(infoPath).ok()?.take(maxBindingInfoBytes).read_to_end(&mut bytes).ok()?;
    let info: BindingLockInfo = serde_json::from_slice(&bytes).ok()?;
    (validLabel(&info.appName) && !info.appName.is_empty()).then_some(info.appName)
}

fn openBindingLockFile(path: &Path) -> io::Result<StdFile> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

fn prepareBindingLockRoot(root: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(root)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(root)
    }
}

/// 取得某本地目录的同步绑定锁；被其他绑定（含其他 Coda App）持有时返回 [`SyncBindingLockError::Held`]。
pub fn acquireSyncBindingLock(directory: &Path) -> Result<SyncBindingLock, SyncBindingLockError> {
    let unavailable = |what: &str, err: &dyn std::fmt::Display| SyncBindingLockError::Unavailable { detail: format!("{what}：{err}") };
    match std::fs::metadata(directory) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(SyncBindingLockError::DirectoryMissing),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(SyncBindingLockError::DirectoryMissing),
        Err(err) => return Err(unavailable("无法访问本机目录", &err)),
    }
    let root = syncBindingLockRoot().ok_or_else(|| SyncBindingLockError::Unavailable { detail: "找不到用户目录，无法确定锁文件位置".to_owned() })?;
    let key = bindingLockKey(directory).map_err(|err| unavailable("无法识别本机目录", &err))?;
    prepareBindingLockRoot(&root).map_err(|err| unavailable(&format!("无法创建锁目录 {}", root.display()), &err))?;
    let infoPath = root.join(format!("{key}.json"));
    let file = openBindingLockFile(&root.join(format!("{key}.lock"))).map_err(|err| unavailable("无法打开锁文件", &err))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Err(SyncBindingLockError::Held { holder: readBindingHolder(&infoPath) }),
        Err(std::fs::TryLockError::Error(err)) => return Err(unavailable("无法加锁", &err)),
    }
    let info = BindingLockInfo { appName: appName(), pid: std::process::id() };
    if let Ok(bytes) = serde_json::to_vec(&info) {
        let _ = std::fs::write(&infoPath, bytes);
    }
    Ok(SyncBindingLock { _file: file, infoPath })
}

/// 只探测不持有：目录是否正被他处的同步绑定占用，返回持有方 App 名（读不到时为 `Some("")`）。
pub fn probeSyncBindingLock(directory: &Path) -> Option<String> {
    match acquireSyncBindingLock(directory) {
        Err(SyncBindingLockError::Held { holder }) => Some(holder.unwrap_or_default()),
        _ => None,
    }
}

#[cfg(test)]
mod syncBindingLockTests {
    use super::*;

    #[test]
    fn missingDirectoryIsReportedAsMissing() {
        let tmp = tempfile::tempdir().unwrap();
        let gone = tmp.path().join("gone");
        assert!(matches!(acquireSyncBindingLock(&gone), Err(SyncBindingLockError::DirectoryMissing)));
        let file = tmp.path().join("file");
        std::fs::write(&file, b"x").unwrap();
        assert!(matches!(acquireSyncBindingLock(&file), Err(SyncBindingLockError::DirectoryMissing)));
        assert_eq!(probeSyncBindingLock(&gone), None);
    }
}
