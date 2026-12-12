//! Process-wide unified FIFO read/write lock queue for all in-process file writers.
#![allow(non_snake_case, non_upper_case_globals)]

use crate::storage::StorageError;
use parking_lot::{Condvar, Mutex};
use std::{
    collections::VecDeque,
    io::ErrorKind,
    path::{Component, Path, PathBuf, Prefix},
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

pub const maxConcurrentReaders: usize = 64;
pub const defaultWaitTimeout: Duration = Duration::from_secs(30);

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn foldSegment(seg: &str) -> String {
    seg.to_lowercase()
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn foldSegment(seg: &str) -> String {
    seg.to_owned()
}

fn canonToSegments(canon: &Path) -> Result<Vec<String>, StorageError> {
    let mut segments = Vec::new();
    let mut hasRoot = false;
    for comp in canon.components() {
        match comp {
            Component::Prefix(prefixComp) => {
                hasRoot = true;
                let rootSeg = match prefixComp.kind() {
                    Prefix::VerbatimDisk(d) | Prefix::Disk(d) => {
                        format!("{}:", (d as char).to_ascii_lowercase())
                    }
                    Prefix::VerbatimUNC(server, share) | Prefix::UNC(server, share) => {
                        let s = server.to_str().ok_or(StorageError::Invalid)?;
                        let sh = share.to_str().ok_or(StorageError::Invalid)?;
                        let normServer = if s.eq_ignore_ascii_case("wsl$") {
                            "wsl.localhost"
                        } else {
                            s
                        };
                        format!("\\\\{}\\{}", foldSegment(normServer), foldSegment(sh))
                    }
                    Prefix::Verbatim(rest) => {
                        let r = rest.to_str().ok_or(StorageError::Invalid)?;
                        foldSegment(r)
                    }
                    Prefix::DeviceNS(_) => return Err(StorageError::Invalid),
                };
                segments.push(rootSeg);
            }
            Component::RootDir => {
                if !hasRoot {
                    hasRoot = true;
                    segments.push("/".to_owned());
                }
            }
            Component::Normal(os) => {
                let s = os.to_str().ok_or(StorageError::Invalid)?;
                if s.contains('\0') {
                    return Err(StorageError::Invalid);
                }
                segments.push(foldSegment(s));
            }
            Component::CurDir | Component::ParentDir => return Err(StorageError::Invalid),
        }
    }
    if !hasRoot || segments.is_empty() {
        return Err(StorageError::Invalid);
    }
    Ok(segments)
}

/// Canonical logical path segments used as a stable lock key across directory creation,
/// move, and deletion. Case-folded on Windows and macOS; case-sensitive on Linux.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PathKey(Vec<String>);

impl PathKey {
    /// Resolve any absolute path into a stable `PathKey` by canonicalizing its deepest
    /// existing ancestor and normalizing remaining non-existent segments on top.
    pub fn resolve(path: &Path) -> Result<Self, StorageError> {
        if !path.is_absolute() {
            return Err(StorageError::Invalid);
        }
        if path.as_os_str().as_encoded_bytes().contains(&0) {
            return Err(StorageError::Invalid);
        }
        let comps: Vec<Component<'_>> = path.components().collect();
        let rootLen = comps
            .iter()
            .take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
            .count();
        if rootLen == 0 {
            return Err(StorageError::Invalid);
        }

        for i in (rootLen..=comps.len()).rev() {
            let mut candidate = PathBuf::new();
            for comp in &comps[..i] {
                candidate.push(comp.as_os_str());
            }
            match crate::path::canonicalizePath(&candidate) {
                Ok(canon) => {
                    let mut segments = canonToSegments(&canon)?;
                    let minRootLen = 1usize;
                    for comp in &comps[i..] {
                        match comp {
                            Component::CurDir => {}
                            Component::ParentDir => {
                                if segments.len() <= minRootLen {
                                    return Err(StorageError::Invalid);
                                }
                                segments.pop();
                            }
                            Component::Normal(os) => {
                                let s = os.to_str().ok_or(StorageError::Invalid)?;
                                if s.contains('\0') {
                                    return Err(StorageError::Invalid);
                                }
                                segments.push(foldSegment(s));
                            }
                            Component::Prefix(_) | Component::RootDir => {
                                return Err(StorageError::Invalid);
                            }
                        }
                    }
                    return Ok(Self(segments));
                }
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                    continue;
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(StorageError::Invalid)
    }

    pub fn joinParts(&self, parts: &[&str]) -> Self {
        let mut segments = Vec::with_capacity(self.0.len() + parts.len());
        segments.extend(self.0.iter().cloned());
        for part in parts {
            segments.push(foldSegment(part));
        }
        Self(segments)
    }

    pub fn isPrefixOf(&self, other: &Self) -> bool {
        self.0.len() <= other.0.len() && self.0.iter().zip(other.0.iter()).all(|(a, b)| a == b)
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        self.isPrefixOf(other) || other.isPrefixOf(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockKind {
    Read,
    Write,
    /// 对原子替换文件的长期单写者占有（如整轮持有会话文件）。排斥重叠路径上的 `Write` 与 `Owner`，
    /// 但不排斥 `Read`：写者只经临时文件加 rename 发布整份快照，读者永远看到完整版本。
    /// 只供进程内的受信写者使用。
    Owner,
}

impl LockKind {
    /// 重叠路径上两种占有能否同时存在。
    fn conflicts(self, other: Self) -> bool {
        !matches!(
            (self, other),
            (Self::Read, Self::Read) | (Self::Read, Self::Owner) | (Self::Owner, Self::Read)
        )
    }

    /// 同一 scope 内，持有者是否覆盖后代路径上的重入请求。
    fn writes(self) -> bool {
        self != Self::Read
    }
}

#[derive(Clone)]
struct LockItem {
    path: PathKey,
    kind: LockKind,
}

struct ActiveHold {
    id: u64,
    scopeId: Option<String>,
    items: Vec<LockItem>,
}

struct Waiter {
    id: u64,
    scopeId: Option<String>,
    items: Vec<LockItem>,
    wake: Arc<(Mutex<bool>, Condvar)>,
}

#[derive(Default)]
struct QueueState {
    nextId: u64,
    active: Vec<ActiveHold>,
    waiters: VecDeque<Waiter>,
}

impl QueueState {
    fn allocId(&mut self) -> u64 {
        self.nextId = self.nextId.wrapping_add(1).max(1);
        self.nextId
    }

    /// Check same-`scopeId` reentrancy rules and return which requested items still need
    /// external conflict checks. None means an Owner must wait for current readers.
    ///
    /// Rules (Gate 2):
    /// - Same scope holds covering `Write` (`held.path.isPrefixOf(target)`): `Read` and `Write`
    ///   reenter safely.
    /// - Same scope holds covering `Read`: `Read` reenters safely; `Write` is strictly forbidden
    ///   (no read-to-write upgrade -> `StorageError::Busy`).
    /// - Same scope holds any conflicting non-covering overlapping lock (e.g. strict descendant):
    ///   immediately `StorageError::Busy` to prevent self-deadlock.
    fn classifyScope<'a>(
        &self,
        items: &'a [LockItem],
        scopeId: Option<&str>,
    ) -> Result<Option<Vec<&'a LockItem>>, StorageError> {
        let Some(sid) = scopeId else {
            return Ok(Some(items.iter().collect()));
        };
        let mut uncovered = Vec::new();
        for item in items {
            let mut coveredByWrite = false;
            let mut coveredByOwner = false;
            let mut coveredByRead = false;
            let mut selfConflict = false;

            for hold in &self.active {
                if hold.scopeId.as_deref() != Some(sid) {
                    continue;
                }
                for held in &hold.items {
                    if held.path.isPrefixOf(&item.path) {
                        match held.kind {
                            LockKind::Write => coveredByWrite = true,
                            LockKind::Owner => coveredByOwner = true,
                            LockKind::Read => coveredByRead = true,
                        }
                    } else if held.path.overlaps(&item.path) && held.kind.conflicts(item.kind) {
                        selfConflict = true;
                    }
                }
            }

            if coveredByWrite {
                continue;
            }
            if selfConflict {
                return Err(StorageError::Busy);
            }
            if coveredByRead {
                if item.kind.writes() {
                    return Err(StorageError::Busy);
                }
                continue;
            }
            if coveredByOwner {
                // Owner 允许其他 scope 读取。发布前须等它们退出，但不能在被本 Owner
                // 挡住的外部写者后排队，否则整轮无法结束。同 scope 的 Write 仍优先重入。
                if item.kind == LockKind::Write
                    && self.active.iter().any(|hold| {
                        hold.scopeId.as_deref() != Some(sid)
                            && hold.items.iter().any(|held| {
                                held.kind == LockKind::Read && held.path.overlaps(&item.path)
                            })
                    })
                {
                    return Ok(None);
                }
                continue;
            }
            uncovered.push(item);
        }
        Ok(Some(uncovered))
    }

    fn canGrant(
        &self,
        items: &[LockItem],
        scopeId: Option<&str>,
        earlierWaiters: usize,
    ) -> Result<bool, StorageError> {
        let Some(uncovered) = self.classifyScope(items, scopeId)? else {
            return Ok(false);
        };
        if uncovered.is_empty() {
            return Ok(true);
        }

        // Check active holds
        for req in &uncovered {
            let mut overlappingReaders = 0usize;
            for hold in &self.active {
                let sameScope = scopeId.is_some() && hold.scopeId.as_deref() == scopeId;
                for held in &hold.items {
                    if !held.path.overlaps(&req.path) {
                        continue;
                    }
                    if held.kind.conflicts(req.kind) {
                        if sameScope && held.kind.writes() && held.path.isPrefixOf(&req.path) {
                            continue;
                        }
                        return Ok(false);
                    }
                    if held.kind == LockKind::Read && req.kind == LockKind::Read {
                        overlappingReaders += 1;
                        if overlappingReaders >= maxConcurrentReaders {
                            return Ok(false);
                        }
                    }
                }
            }
        }

        // Strict FIFO: check earlier waiters ahead in the queue
        for waiter in self.waiters.iter().take(earlierWaiters) {
            for req in &uncovered {
                for wItem in &waiter.items {
                    if wItem.kind.conflicts(req.kind) && wItem.path.overlaps(&req.path) {
                        return Ok(false);
                    }
                }
            }
        }

        Ok(true)
    }

    fn pumpWaiters(&mut self) {
        let mut idx = 0;
        while idx < self.waiters.len() {
            let grantable = {
                let w = &self.waiters[idx];
                self.canGrant(&w.items, w.scopeId.as_deref(), idx)
            };
            match grantable {
                Ok(true) => {
                    let waiter = self.waiters.remove(idx).expect("valid waiter index");
                    self.active.push(ActiveHold {
                        id: waiter.id,
                        scopeId: waiter.scopeId,
                        items: waiter.items,
                    });
                    let (lock, cvar) = &*waiter.wake;
                    let mut granted = lock.lock();
                    *granted = true;
                    cvar.notify_one();
                }
                Ok(false) => {
                    idx += 1;
                }
                Err(_) => {
                    // Scope hazard developed while waiting: drop waiter so it fails with Busy.
                    let waiter = self.waiters.remove(idx).expect("valid waiter index");
                    waiter.wake.1.notify_one();
                }
            }
        }
    }
}

fn normalizeUniform(paths: &[PathKey], kind: LockKind) -> Result<Vec<LockItem>, StorageError> {
    if paths.is_empty() {
        return Err(StorageError::Invalid);
    }
    let mut sorted = paths.to_vec();
    sorted.sort();
    sorted.dedup();
    let mut minimal: Vec<LockItem> = Vec::with_capacity(sorted.len());
    for path in sorted {
        if minimal
            .last()
            .is_some_and(|prev| prev.path.isPrefixOf(&path))
        {
            continue;
        }
        minimal.push(LockItem { path, kind });
    }
    Ok(minimal)
}

fn normalizeMixed(entries: &[(PathKey, LockKind)]) -> Result<Vec<LockItem>, StorageError> {
    if entries.is_empty() {
        return Err(StorageError::Invalid);
    }
    let mut sorted: Vec<(PathKey, LockKind)> = entries.to_vec();
    sorted.sort_by(|a, b| {
        a.0.cmp(&b.0).then_with(|| {
            // Write before Read on identical path so Write takes precedence
            let rank = |k: LockKind| match k {
                LockKind::Write => 0u8,
                LockKind::Owner => 1u8,
                LockKind::Read => 2u8,
            };
            rank(a.1).cmp(&rank(b.1))
        })
    });
    let mut items: Vec<LockItem> = Vec::with_capacity(sorted.len());
    for (path, kind) in sorted {
        if items.iter().any(|prev| {
            prev.path.isPrefixOf(&path) && (prev.kind == LockKind::Write || prev.kind == kind)
        }) {
            continue;
        }
        items.push(LockItem { path, kind });
    }
    Ok(items)
}

/// Process-wide unified write queue.
pub struct WriteQueue {
    state: Mutex<QueueState>,
}

static globalQueue: LazyLock<WriteQueue> = LazyLock::new(WriteQueue::new);

pub struct WriteGuard {
    queue: &'static WriteQueue,
    holdId: u64,
}

impl Drop for WriteGuard {
    fn drop(&mut self) {
        self.queue.releaseHold(self.holdId);
    }
}

struct SyncWaiterGuard<'a> {
    queue: &'a WriteQueue,
    holdId: u64,
    committed: bool,
}

impl Drop for SyncWaiterGuard<'_> {
    fn drop(&mut self) {
        if !self.committed {
            self.queue.cancelLocalWaiter(self.holdId);
        }
    }
}

impl WriteQueue {
    fn new() -> Self {
        Self {
            state: Mutex::new(QueueState::default()),
        }
    }

    pub fn global() -> &'static Self {
        &globalQueue
    }

    fn releaseHold(&self, holdId: u64) {
        let mut state = self.state.lock();
        state.active.retain(|h| h.id != holdId);
        state.pumpWaiters();
    }

    fn cancelLocalWaiter(&self, holdId: u64) {
        let mut state = self.state.lock();
        state.waiters.retain(|w| w.id != holdId);
        state.active.retain(|h| h.id != holdId);
        state.pumpWaiters();
    }

    pub fn acquireLocal(
        &'static self,
        paths: &[PathKey],
        kind: LockKind,
        nowait: bool,
        scopeId: Option<&str>,
        timeout: Option<Duration>,
    ) -> Result<WriteGuard, StorageError> {
        let items = normalizeUniform(paths, kind)?;
        self.acquireLocalItems(items, nowait, scopeId, timeout)
    }

    pub(crate) fn acquireLocalMixed(
        &'static self,
        entries: &[(PathKey, LockKind)],
        nowait: bool,
        scopeId: Option<&str>,
        timeout: Option<Duration>,
    ) -> Result<WriteGuard, StorageError> {
        let items = normalizeMixed(entries)?;
        self.acquireLocalItems(items, nowait, scopeId, timeout)
    }

    fn acquireLocalItems(
        &'static self,
        items: Vec<LockItem>,
        nowait: bool,
        scopeId: Option<&str>,
        timeout: Option<Duration>,
    ) -> Result<WriteGuard, StorageError> {
        let waitBudget = timeout.unwrap_or(defaultWaitTimeout);
        let deadline = Instant::now() + waitBudget;
        let pair = Arc::new((Mutex::new(false), Condvar::new()));
        let holdId = {
            let mut state = self.state.lock();
            let waiterCount = state.waiters.len();
            if state.canGrant(&items, scopeId, waiterCount)? {
                let id = state.allocId();
                state.active.push(ActiveHold {
                    id,
                    scopeId: scopeId.map(str::to_owned),
                    items,
                });
                return Ok(WriteGuard {
                    queue: self,
                    holdId: id,
                });
            }
            if nowait {
                return Err(StorageError::Busy);
            }
            let id = state.allocId();
            state.waiters.push_back(Waiter {
                id,
                scopeId: scopeId.map(str::to_owned),
                items,
                wake: Arc::clone(&pair),
            });
            id
        };

        let mut guard = SyncWaiterGuard {
            queue: self,
            holdId,
            committed: false,
        };
        let (lock, cvar) = &*pair;
        loop {
            {
                let mut granted = lock.lock();
                if *granted {
                    guard.committed = true;
                    return Ok(WriteGuard {
                        queue: self,
                        holdId,
                    });
                }
                let now = Instant::now();
                if now >= deadline {
                    return Err(StorageError::Busy);
                }
                cvar.wait_until(&mut granted, deadline);
                if *granted {
                    guard.committed = true;
                    return Ok(WriteGuard {
                        queue: self,
                        holdId,
                    });
                }
            }
            // Check if waiter was evicted due to a scope hazard
            let stillPresent = {
                let state = self.state.lock();
                state.waiters.iter().any(|w| w.id == holdId)
                    || state.active.iter().any(|h| h.id == holdId)
            };
            if !stillPresent {
                return Err(StorageError::Busy);
            }
        }
    }

    /// Check that none of `paths` (nor their ancestors or descendants) hold an active
    /// conflicting `Write` lock from another scope.
    pub fn assertAncestorsIdle(
        &self,
        paths: &[PathKey],
        scopeId: Option<&str>,
    ) -> Result<(), StorageError> {
        if paths.is_empty() {
            return Err(StorageError::Invalid);
        }
        let state = self.state.lock();
        for target in paths {
            for hold in &state.active {
                let sameScope = scopeId.is_some() && hold.scopeId.as_deref() == scopeId;
                for held in &hold.items {
                    // Owner 同 Write：祖先或后代目录被删除、移动时仍要挡住。
                    if held.kind.writes() && held.path.overlaps(target) {
                        if sameScope && held.path.isPrefixOf(target) {
                            continue;
                        }
                        return Err(StorageError::Busy);
                    }
                }
            }
        }
        Ok(())
    }
}
