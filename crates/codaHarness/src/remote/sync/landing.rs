//! 本机落盘（设计 §6.5、§6.7）：临时文件 + 原子改名，旧版本先入回收目录，本机 mtime 用当前时间，
//! 可执行位按远端 mode，非法名与大小写、Unicode 碰撞记为冲突而不写入。

use super::super::syncApi::SyncConflictReason;
use super::base::{BaseStore, mergeMax, mergeable};
use super::db::FileRow;
use super::merge3::{Merge, merge3};
use super::localScan::entryOf;
use super::model::hex;
use super::names::{collidesWith, localInvalid};
use super::rules::tempPrefix;
use super::trash::LocalTrash;
use coda_core::storage::{LockKind, PathKey, WriteGuard, WriteQueue};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 单文件落盘/合并/删除在 `WriteQueue` 上等待独占写锁的上限。
const lockWait: Duration = Duration::from_secs(15);

/// 落盘环境。
pub(crate) struct LandCtx {
    pub root: PathBuf,
    pub conflictsDir: PathBuf,
    pub trash: LocalTrash,
    pub base: BaseStore,
    pub caseInsensitive: bool,
    pub windows: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Landed {
    pub sha: String,
    pub size: u64,
    pub mtimeMs: i64,
}

/// 两端都改动、经三方自动合并后落到本机的结果。
#[derive(Clone, Debug)]
pub(crate) struct Merged {
    /// 合并后的本机内容。
    pub landed: Landed,
    /// 被合入的远端版本摘要（合并后的新基准）。
    pub remoteSha: String,
    pub added: u32,
    pub removed: u32,
}

pub(crate) enum Outcome {
    /// 已写入。
    Landed(Landed),
    /// 内容与本机相同，未写入（只更新记录）。
    Same(Landed),
    /// 两端改动不重叠，已自动合并落盘。
    Merged(Merged),
    Conflict(SyncConflictReason),
    Skipped,
    Failed(String),
}

/// 已写入临时文件并核对预期字节数的待提交条目；提交前绝不改动本机工作树，析构时自动清理残留临时文件。
pub(crate) struct StagedFile {
    rel: String,
    row: Option<FileRow>,
    mode: u32,
    force: bool,
    sha: String,
    size: u64,
    temp: Option<PathBuf>,
}

impl StagedFile {
    pub(crate) fn sha(&self) -> &str {
        &self.sha
    }

    pub(crate) fn discard(mut self) {
        if let Some(temp) = self.temp.take() {
            let _ = std::fs::remove_file(temp);
        }
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        if let Some(temp) = self.temp.take() {
            let _ = std::fs::remove_file(temp);
        }
    }
}

fn failed(error: impl std::fmt::Display) -> Outcome {
    Outcome::Failed(error.to_string())
}

/// 逐级确认父目录是真实目录（不穿过符号链接），缺失则创建。上级不是目录属于确定性跳过；创建失败是暂时错误，记为失败留待重试（不能被当作永久跳过而漏掉文件）。
fn ensureParents(root: &Path, rel: &str) -> Result<(), Outcome> {
    let mut cur = root.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    for part in &parts[..parts.len() - 1] {
        cur.push(part);
        match std::fs::symlink_metadata(&cur) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(failed(format!("本机的 {part} 不是目录，放不下 {rel}"))),
            Err(_) => makeDir(&cur)?,
        }
    }
    Ok(())
}

/// 创建单级目录。同一批并发落盘的文件会同时创建同一个父目录，已被别的线程建好不算失败，须复查它确是真实目录。
fn makeDir(path: &Path) -> Result<(), Outcome> {
    match std::fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) => Ok(()),
        Err(_) => Err(failed("无法创建本机目录")),
    }
}

/// 删掉只含空目录的目录；有任何文件时原样保留并返回假。
fn removeEmpty(dir: &Path) -> bool {
    let Ok(list) = std::fs::read_dir(dir) else { return false };
    list.flatten().all(|e| e.file_type().is_ok_and(|t| t.is_dir()) && removeEmpty(&e.path())) && std::fs::remove_dir(dir).is_ok()
}

fn siblingNames(abs: &Path) -> Vec<String> {
    abs.parent().and_then(|p| std::fs::read_dir(p).ok()).map(|r| r.flatten().filter_map(|e| e.file_name().to_str().map(str::to_owned)).collect()).unwrap_or_default()
}

impl LandCtx {
    /// 只对单个目标文件加 `WriteQueue(Write)` 独占写锁；仅在磁盘提交临界区持有（绝不跨网络读取持有）。
    /// 先解析真实父目录再拼接末段文件名，既与 `ScopedFiles` / `fsPath` 的锁键完全一致，也不跟随目标自身符号链接。
    fn lockTarget(&self, abs: &Path) -> Result<WriteGuard, Outcome> {
        let key = if let (Some(parent), Some(name)) = (abs.parent(), abs.file_name().and_then(|n| n.to_str())) {
            PathKey::resolve(parent).map(|p| p.joinParts(&[name]))
        } else {
            PathKey::resolve(abs)
        }
        .map_err(|_| failed("无法解析本机文件路径"))?;
        WriteQueue::global()
            .acquireLocal(&[key], LockKind::Write, false, None, Some(lockWait))
            .map_err(|_| failed("本机文件正在被写入，稍后重试"))
    }

    /// 落盘前检查：名称合法、无碰撞、本机文件自上次同步后未被改动。
    fn precheck(&self, rel: &str, row: Option<&FileRow>, incomingSha: Option<&str>, force: bool) -> Result<Option<LocalState>, Outcome> {
        if localInvalid(rel, self.windows) {
            return Err(Outcome::Conflict(SyncConflictReason::InvalidName));
        }
        let abs = self.root.join(rel);
        let name = rel.rsplit('/').next().unwrap_or(rel);
        if let Some(reason) = collidesWith(name, &siblingNames(&abs), self.caseInsensitive) {
            return Err(Outcome::Conflict(reason));
        }
        let meta = match std::fs::symlink_metadata(&abs) {
            Ok(m) => m,
            Err(_) => return Ok(None),
        };
        if meta.is_dir() {
            // 远端把目录换成了同名文件：里面的文件已随删除移走，只剩空目录时让位
            return if removeEmpty(&abs) { Ok(None) } else { Err(failed(format!("本机的 {rel} 是还有内容的目录，没有替换"))) };
        }
        let Ok(entry) = entryOf(&meta, &abs, rel) else {
            // 硬链接不参与对账：内容已与远端相同就放过，不同才算没能落盘
            let same = meta.is_file() && super::localScan::sha256File(&abs).is_ok_and(|(sha, _)| Some(sha.as_str()) == incomingSha);
            return Err(if same { Outcome::Skipped } else { failed(format!("本机的 {rel} 是硬链接或特殊文件，没有替换")) });
        };
        let sha = super::localScan::hashEntry(&self.root, rel, &entry);
        let unchanged = match row {
            Some(r) if r.pushState == "none" => {
                (r.localSize == Some(entry.size as i64) && r.localMtime == Some(entry.mtimeMs)) || (sha.is_some() && sha == r.baseSha)
            }
            Some(_) => false,
            None => false,
        };
        if !unchanged && !force && sha.as_deref() != incomingSha {
            return Err(Outcome::Conflict(SyncConflictReason::BothModified));
        }
        Ok(Some(LocalState { sha, entry }))
    }

    /// 把一个远端文件的内容流落盘；`reader` 提供内容。
    pub(crate) fn landFile(&self, rel: &str, row: Option<&FileRow>, mode: u32, force: bool, reader: &mut dyn Read) -> Outcome {
        self.landFileWithSize(rel, row, mode, force, None, reader)
    }

    /// 把一个远端文件的内容流落盘，并在加目标写锁前核对预期字节数（不符时删临时文件并记为失败留待重试）。
    pub(crate) fn landFileWithSize(&self, rel: &str, row: Option<&FileRow>, mode: u32, force: bool, expectedSize: Option<u64>, reader: &mut dyn Read) -> Outcome {
        match self.stageFileWithSize(rel, row, mode, force, expectedSize, reader) {
            Ok(staged) => self.commitStaged(staged),
            Err(outcome) => outcome,
        }
    }

    /// 阶段一（暂存）：将远端内容流写入同目录临时文件并校验预期字节数，不加目标写锁也不修改工作树。
    pub(crate) fn stageFileWithSize(&self, rel: &str, row: Option<&FileRow>, mode: u32, force: bool, expectedSize: Option<u64>, reader: &mut dyn Read) -> Result<StagedFile, Outcome> {
        if localInvalid(rel, self.windows) {
            return Err(Outcome::Conflict(SyncConflictReason::InvalidName));
        }
        ensureParents(&self.root, rel)?;
        let abs = self.root.join(rel);
        let temp = abs.with_file_name(format!("{tempPrefix}{}", uuid::Uuid::new_v4().simple()));
        let (sha, size) = match writeTemp(&temp, reader, mode) {
            Ok(v) => v,
            Err(e) => {
                let _ = std::fs::remove_file(&temp);
                return Err(failed(e));
            }
        };
        if expectedSize.is_some_and(|expected| size != expected) {
            let _ = std::fs::remove_file(&temp);
            return Err(failed(format!("传输字节数与预期不符（收到 {size}）")));
        }
        Ok(StagedFile { rel: rel.to_owned(), row: row.cloned(), mode, force, sha, size, temp: Some(temp) })
    }

    /// 阶段二（提交）：持有目标写锁完成前检/合并/旧版入回收/原子改名就位；任一步骤未改名时由 `Drop` 自动清理临时文件。
    pub(crate) fn commitStaged(&self, mut staged: StagedFile) -> Outcome {
        let Some(temp) = staged.temp.clone() else {
            return failed("暂存文件已失效");
        };
        let rel = &staged.rel;
        let abs = self.root.join(rel);
        let _guard = match self.lockTarget(&abs) {
            Ok(guard) => guard,
            Err(outcome) => return outcome,
        };
        let state = match self.precheck(rel, staged.row.as_ref(), Some(&staged.sha), staged.force) {
            Ok(s) => s,
            Err(outcome) => {
                if matches!(outcome, Outcome::Conflict(SyncConflictReason::BothModified)) {
                    if let Some(merged) = self.mergeStagedLocked(rel, staged.row.as_ref(), &temp, staged.mode) {
                        return merged;
                    }
                    self.saveConflict(rel, &temp);
                }
                return outcome;
            }
        };
        let landed = |mtimeMs: i64| Landed { sha: staged.sha.clone(), size: staged.size, mtimeMs };
        if let Some(state) = &state {
            if state.sha.as_deref() == Some(staged.sha.as_str()) {
                self.base.capture(&temp, &staged.sha);
                return Outcome::Same(landed(state.entry.mtimeMs));
            }
            if let Err(e) = self.trash.keep(rel, &abs) {
                return failed(e);
            }
        }
        self.base.capture(&temp, &staged.sha);
        if let Err(e) = std::fs::rename(&temp, &abs) {
            return failed(e);
        }
        staged.temp = None;
        if state.is_none() {
            self.trash.noteAdded(rel);
        }
        let mtimeMs = std::fs::symlink_metadata(&abs).ok().and_then(|m| entryOf(&m, &abs, rel).ok()).map(|e| e.mtimeMs).unwrap_or_else(super::model::nowMs);
        Outcome::Landed(landed(mtimeMs))
    }

    /// 落盘过程中发现本机已被改动（调用方已持有目标文件 `WriteQueue` 写锁）：以暂存的远端内容尝试三方自动合并；不满足条件或有重叠返回 `None`（按冲突处理）。
    fn mergeStagedLocked(&self, rel: &str, row: Option<&FileRow>, staged: &Path, mode: u32) -> Option<Outcome> {
        if std::fs::metadata(staged).ok()?.len() > mergeMax {
            return None;
        }
        let remote = std::fs::read(staged).ok()?;
        let local = readSmall(&self.root.join(rel))?;
        self.mergeAndLandInner(rel, row?.baseSha.as_deref()?, &local, &remote, mode, false)
    }

    /// 三方合并并落盘：基准内容、本机与远端内容都须适合合并，且合并无重叠；落盘前再核对本机文件仍是参与合并的那一份。
    /// 旧本机版本入回收目录，合并结果沿用本机文件的可执行位。成功后把被合入的远端版本留存为新基准。
    pub(crate) fn mergeAndLand(&self, rel: &str, baseSha: &str, local: &[u8], remote: &[u8], mode: u32) -> Option<Outcome> {
        self.mergeAndLandInner(rel, baseSha, local, remote, mode, true)
    }

    fn mergeAndLandInner(&self, rel: &str, baseSha: &str, local: &[u8], remote: &[u8], mode: u32, needLock: bool) -> Option<Outcome> {
        if !mergeable(local) || !mergeable(remote) || localInvalid(rel, self.windows) {
            return None;
        }
        let base = self.base.get(baseSha)?;
        let Merge::Clean { bytes, added, removed } = merge3(&base, local, remote) else { return None };
        let abs = self.root.join(rel);
        let localSha = super::localScan::sha256Bytes(local);
        let temp = abs.with_file_name(format!("{tempPrefix}{}", uuid::Uuid::new_v4().simple()));
        let (sha, size) = match writeTemp(&temp, &mut &bytes[..], localMode(&abs).unwrap_or(mode)) {
            Ok(v) => v,
            Err(e) => {
                let _ = std::fs::remove_file(&temp);
                return Some(failed(e));
            }
        };
        let _guard = if needLock {
            match self.lockTarget(&abs) {
                Ok(guard) => Some(guard),
                Err(outcome) => {
                    let _ = std::fs::remove_file(&temp);
                    return Some(outcome);
                }
            }
        } else {
            None
        };
        let result = self.swapIn(rel, &abs, &temp, &localSha);
        let _ = std::fs::remove_file(&temp);
        match result {
            Ok(mtimeMs) => {
                let remoteSha = self.base.put(remote)?;
                Some(Outcome::Merged(Merged { landed: Landed { sha, size, mtimeMs }, remoteSha, added, removed }))
            }
            Err(None) => None,
            Err(Some(message)) => Some(Outcome::Failed(message)),
        }
    }

    /// 本机文件仍是 `expectSha` 的那一份时，旧版本入回收目录并换入新内容；`Err(None)` 表示本机文件又变了。
    fn swapIn(&self, rel: &str, abs: &Path, temp: &Path, expectSha: &str) -> Result<i64, Option<String>> {
        if super::localScan::sha256File(abs).ok().map(|(s, _)| s).as_deref() != Some(expectSha) {
            return Err(None);
        }
        self.trash.keep(rel, abs).map_err(|e| Some(e.to_string()))?;
        std::fs::rename(temp, abs).map_err(|e| Some(e.to_string()))?;
        Ok(std::fs::symlink_metadata(abs).ok().and_then(|m| entryOf(&m, abs, rel).ok()).map(|e| e.mtimeMs).unwrap_or_else(super::model::nowMs))
    }

    /// 落盘符号链接（先临时链接再改名替换）。
    pub(crate) fn landLink(&self, rel: &str, row: Option<&FileRow>, target: &str, force: bool) -> Outcome {
        if localInvalid(rel, self.windows) {
            return Outcome::Conflict(SyncConflictReason::InvalidName);
        }
        if !super::names::linkTargetInside(rel, target) {
            return Outcome::Skipped;
        }
        if let Err(outcome) = ensureParents(&self.root, rel) {
            return outcome;
        }
        let abs = self.root.join(rel);
        let _guard = match self.lockTarget(&abs) {
            Ok(guard) => guard,
            Err(outcome) => return outcome,
        };
        let sha = hex(&Sha256::digest(format!("link:{target}").as_bytes()));
        let state = match self.precheck(rel, row, Some(&sha), force) {
            Ok(s) => s,
            Err(o) => return o,
        };
        let landed = |mtimeMs| Landed { sha: sha.clone(), size: target.len() as u64, mtimeMs };
        if let Some(state) = &state {
            if state.sha.as_deref() == Some(sha.as_str()) {
                return Outcome::Same(landed(state.entry.mtimeMs));
            }
            if let Err(e) = self.trash.keep(rel, &abs) {
                return failed(e);
            }
        } else {
            self.trash.noteAdded(rel);
        }
        let temp = abs.with_file_name(format!("{tempPrefix}{}", uuid::Uuid::new_v4().simple()));
        if makeSymlink(target, &temp).is_err() {
            return Outcome::Skipped;
        }
        if let Err(e) = std::fs::rename(&temp, &abs) {
            let _ = std::fs::remove_file(&temp);
            return failed(e);
        }
        Outcome::Landed(landed(super::model::nowMs()))
    }

    /// 远端已删除：本机文件入回收目录后删除（本机已改动则返回冲突）。
    pub(crate) fn deleteFile(&self, rel: &str, row: &FileRow) -> Outcome {
        let abs = self.root.join(rel);
        let _guard = match self.lockTarget(&abs) {
            Ok(guard) => guard,
            Err(outcome) => return outcome,
        };
        let Ok(meta) = std::fs::symlink_metadata(&abs) else {
            return Outcome::Same(Landed { sha: String::new(), size: 0, mtimeMs: 0 });
        };
        let Ok(entry) = entryOf(&meta, &abs, rel) else { return Outcome::Skipped };
        let sha = super::localScan::hashEntry(&self.root, rel, &entry);
        let unchanged = (row.localSize == Some(entry.size as i64) && row.localMtime == Some(entry.mtimeMs)) || (sha.is_some() && sha == row.baseSha);
        if !unchanged {
            return Outcome::Conflict(SyncConflictReason::ModifiedDeleted);
        }
        match self.trash.remove(rel, &abs) {
            Ok(()) => Outcome::Landed(Landed { sha: String::new(), size: 0, mtimeMs: 0 }),
            Err(e) => failed(e),
        }
    }

    /// 把冲突一方的远端版本存入 `conflicts/`（不进工作树）。
    pub(crate) fn saveConflict(&self, rel: &str, source: &Path) {
        let target = self.conflictsDir.join(rel);
        if let Some(parent) = target.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::copy(source, &target).is_err() {
            let _ = std::fs::remove_file(&target);
        }
    }
}

/// 读取不超过合并上限的普通文件。
fn readSmall(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > mergeMax {
        return None;
    }
    std::fs::read(path).ok()
}

/// 本机文件当前的权限位（仅 Unix），用来让合并结果沿用本机的可执行位。
fn localMode(path: &Path) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).ok().map(|m| m.permissions().mode())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

struct LocalState {
    sha: Option<String>,
    entry: super::model::Entry,
}

fn makeSymlink(target: &str, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        Err(std::io::Error::other("不支持符号链接"))
    }
}

fn writeTemp(temp: &Path, reader: &mut dyn Read, mode: u32) -> std::io::Result<(String, u64)> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(if mode & 0o111 != 0 { 0o755 } else { 0o644 });
    }
    let _ = mode;
    let mut file = options.open(temp)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 128 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n])?;
        total += n as u64;
    }
    file.flush()?;
    Ok((hex(&hasher.finalize()), total))
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::super::syncApi::SyncTrashReason;
    use std::sync::mpsc;

    fn testCtx(root: &Path, stateDir: &Path) -> LandCtx {
        LandCtx {
            root: root.to_path_buf(),
            conflictsDir: stateDir.join("conflicts"),
            trash: LocalTrash::new(stateDir, SyncTrashReason::Overwrite),
            base: BaseStore::new(stateDir),
            caseInsensitive: cfg!(any(target_os = "macos", target_os = "windows")),
            windows: cfg!(windows),
        }
    }

    struct GatedReader {
        started: Option<mpsc::Sender<()>>,
        release: mpsc::Receiver<Vec<u8>>,
        done: bool,
    }

    impl Read for GatedReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.done {
                return Ok(0);
            }
            if let Some(tx) = self.started.take() {
                let _ = tx.send(());
            }
            match self.release.recv() {
                Ok(data) if !data.is_empty() => {
                    let n = buf.len().min(data.len());
                    buf[..n].copy_from_slice(&data[..n]);
                    self.done = true;
                    Ok(n)
                }
                _ => Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "aborted")),
            }
        }
    }

    #[test]
    fn landFileDoesNotHoldWriteQueueWhileStreaming() {
        let base = std::env::temp_dir().join(format!("codaLandingTest-{}", uuid::Uuid::new_v4().simple()));
        let root = base.join("ws");
        let state = base.join("state");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(root.join("other.txt"), b"hello").unwrap();

        let ctx = testCtx(&root, &state);
        let (startedTx, startedRx) = mpsc::channel();
        let (releaseTx, releaseRx) = mpsc::channel();
        let rootClone = root.clone();
        let worker = std::thread::spawn(move || {
            let mut reader = GatedReader { started: Some(startedTx), release: releaseRx, done: false };
            ctx.landFile("target.txt", None, 0o644, true, &mut reader)
        });

        startedRx.recv_timeout(Duration::from_secs(5)).unwrap();

        // 流式写入临时文件期间，既不锁住工作区其他文件，也不提前锁住目标文件
        let otherKey = PathKey::resolve(&rootClone.join("other.txt")).unwrap();
        let otherGuard = WriteQueue::global().acquireLocal(&[otherKey], LockKind::Read, true, None, None);
        assert!(otherGuard.is_ok(), "streaming landFile must not block reads on sibling files");
        drop(otherGuard);

        let targetKey = PathKey::resolve(&rootClone.join("target.txt")).unwrap();
        let targetGuard = WriteQueue::global().acquireLocal(&[targetKey], LockKind::Read, true, None, None);
        assert!(targetGuard.is_ok(), "streaming landFile must not hold target write lock before commit");
        drop(targetGuard);

        releaseTx.send(b"remote-payload".to_vec()).unwrap();
        let outcome = worker.join().unwrap();
        assert!(matches!(outcome, Outcome::Landed(_)));
        assert_eq!(std::fs::read(root.join("target.txt")).unwrap(), b"remote-payload");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn landFileRemovesTempFileOnStreamFailure() {
        let base = std::env::temp_dir().join(format!("codaLandingFail-{}", uuid::Uuid::new_v4().simple()));
        let root = base.join("ws");
        let state = base.join("state");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&state).unwrap();

        let ctx = testCtx(&root, &state);
        let (startedTx, _startedRx) = mpsc::channel();
        let (releaseTx, releaseRx) = mpsc::channel();
        drop(releaseTx);
        let mut reader = GatedReader { started: Some(startedTx), release: releaseRx, done: false };
        let outcome = ctx.landFile("broken.txt", None, 0o644, true, &mut reader);
        assert!(matches!(outcome, Outcome::Failed(_)));

        let leftover: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(tempPrefix))
            .collect();
        assert!(leftover.is_empty(), "temp file must be removed on stream error");

        let _ = std::fs::remove_dir_all(&base);
    }
}
