//! 手动同步与推回（设计 §6.2）：`handoff` 是唯一落地远端改动的入口（「同步到本机」「推回远端」「同步并在本地构建」与
//! `vpsSyncHandoff`），依次拉齐远端、检测冲突、（`to=remote` 时）推回、核对两端摘要；本机待推回改动经远端暂存区就位。

use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::cycle::{CycleOptions, runCycle, toolsFor};
use super::db::FileRow;
use super::localScan::{hashEntry, statLocal};
use super::model::{Entry, EntryKind, nowMs};
use super::pack::Progress;
use super::push::{PushEnv, PushItem, pushItems};
use super::remoteScan::{hashPaths, statPaths};
use super::runtime::{Runtime, TransferGuard, TransferInfo};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const handoffDefault: Duration = Duration::from_secs(180);
const handoffMinMs: u64 = 1000;
const handoffMaxMs: u64 = 600_000;
/// 超过此大小的普通文件在推回批准核对中退化为比对元数据（类型、大小、修改时间、可执行位），避免对超大文件重复算全量摘要。
/// ACT: 常规源码与配置文件均在 4 MiB 以内，超出时仅核对元数据。
const stampHashMax: u64 = 4 << 20;

/// 主人批准推回时对应单条路径的本机快照指纹，用于在同步屏障内核对清单与内容未被篡改或新增。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PushEntryStamp {
    Deleted,
    Present { kind: EntryKind, size: u64, mtimeMs: i64, exec: bool, linkTarget: Option<String>, sha: Option<String> },
}

impl PushEntryStamp {
    pub(crate) fn matches(&self, actual: &Self) -> bool {
        match (self, actual) {
            (Self::Deleted, Self::Deleted) => true,
            (
                Self::Present { kind: ek, size: es, mtimeMs: em, exec: ex, linkTarget: el, sha: esha },
                Self::Present { kind: ak, size: as_, mtimeMs: am, exec: ax, linkTarget: al, sha: asha },
            ) => {
                if ek != ak || es != as_ || ex != ax || el != al {
                    return false;
                }
                if *ek == EntryKind::File {
                    match (esha, asha) {
                        (Some(a), Some(b)) => a == b,
                        (None, None) => em == am,
                        _ => false,
                    }
                } else {
                    true
                }
            }
            _ => false,
        }
    }
}

/// 工具推回前由主人确认过的完整待推回指纹清单（不透明封装，未截断）；空清单同样受核对以防空快照绕过。
#[derive(Clone, Debug, Default)]
pub struct ApprovedPush {
    pub(crate) entries: HashMap<String, PushEntryStamp>,
}

pub(crate) fn stampForLocal(root: &Path, rel: &str, entry: &Entry, row: Option<&FileRow>) -> Option<PushEntryStamp> {
    let exec = if cfg!(unix) { entry.exec() } else { row.is_some_and(|r| r.mode & 0o111 != 0) };
    let sha = if entry.kind == EntryKind::File && entry.size <= stampHashMax { Some(hashEntry(root, rel, entry)?) } else { None };
    Some(PushEntryStamp::Present { kind: entry.kind, size: entry.size, mtimeMs: entry.mtimeMs, exec, linkTarget: entry.linkTarget.clone(), sha })
}

pub(crate) fn stampForRow(root: &Path, row: &FileRow) -> Option<PushEntryStamp> {
    if row.pushState == "deleted" {
        return Some(PushEntryStamp::Deleted);
    }
    match statLocal(root, &row.relPath) {
        Ok(Some(entry)) => stampForLocal(root, &row.relPath, &entry, Some(row)),
        Ok(None) => Some(PushEntryStamp::Deleted),
        Err(_) => None,
    }
}

fn pendingChanged() -> RemoteError {
    RemoteError::conflict("SYNC_PENDING_CHANGED", "授权期间本机待推回改动已变化，请重新确认最新清单")
}

fn verifyRowsApproved(root: &Path, rows: &[FileRow], approved: &ApprovedPush) -> Result<(), RemoteError> {
    for row in rows {
        let Some(expected) = approved.entries.get(&row.relPath) else { return Err(pendingChanged()) };
        let Some(actual) = stampForRow(root, row) else { return Err(pendingChanged()) };
        if !expected.matches(&actual) {
            return Err(pendingChanged());
        }
    }
    Ok(())
}

/// 保证同步交接在正常返回、出错、超时或 future 被取消丢弃时都复位占用状态并唤醒检测循环。
struct HandoffGuard<'a> {
    rt: &'a Arc<Runtime>,
    completed: bool,
}

impl<'a> HandoffGuard<'a> {
    fn acquire(rt: &'a Arc<Runtime>) -> Result<Self, RemoteError> {
        let mut st = rt.st.lock();
        if st.handoffBusy || st.state == SyncState::Initializing {
            return Err(syncBusy());
        }
        st.handoffBusy = true;
        Ok(Self { rt, completed: false })
    }
}

impl Drop for HandoffGuard<'_> {
    fn drop(&mut self) {
        let resetState = {
            let mut st = self.rt.st.lock();
            st.handoffBusy = false;
            if matches!(st.state, SyncState::Syncing | SyncState::Initializing) && st.pause.is_none() {
                st.state = SyncState::Idle;
                true
            } else {
                false
            }
        };
        if self.completed {
            self.rt.wake.notify_one();
        } else {
            // 超时或 future 被丢弃时，内层 `runCycle` 可能已取出脏集合，补一次全量标记再唤醒检测循环
            self.rt.requestFull();
        }
        if resetState {
            self.rt.emit();
        }
    }
}

pub(crate) fn syncPaused() -> RemoteError {
    RemoteError::conflict("SYNC_PAUSED", "同步已停止，或在等主人确认（改动过多、分支切换），请先在同步提示里处理")
}

pub(crate) fn syncBusy() -> RemoteError {
    RemoteError::conflict("SYNC_BUSY", "另一次同步正在进行")
}

/// 推回结果：已推数量与摘要核对是否一致。
pub(crate) struct PushReport {
    pub pushed: u32,
    pub verified: bool,
}

struct PreparedPush {
    files: Vec<PushItem>,
    deletes: Vec<String>,
    done: Vec<FileRow>,
}

/// 推回本机全部待推回改动（跳过有冲突的路径）。调用方须持有 `rt.op`。
/// 传入 `approved` 时，在 `guardRemoteUnchanged` 前后核对待推回路径与指纹均未超出主人批准清单。
pub(crate) async fn pushPending(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, reason: SyncTrashReason, approved: Option<&ApprovedPush>) -> Result<PushReport, RemoteError> {
    let b = rt.binding();
    let rows: Vec<FileRow> = rt.db.pushes()?.into_iter().filter(|r| !r.hasConflict()).collect();
    if rows.is_empty() {
        return Ok(PushReport { pushed: 0, verified: true });
    }
    let root = rt.root();
    if let Some(ap) = approved {
        let (checkRoot, checkRows, checkApproved) = (root.clone(), rows.clone(), ap.clone());
        tokio::task::spawn_blocking(move || verifyRowsApproved(&checkRoot, &checkRows, &checkApproved))
            .await
            .map_err(|_| RemoteError::new(500, None, "待推回核对任务异常"))??;
    }
    let rows = guardRemoteUnchanged(hub, rt, &b.hostId, &b.remotePath, rows).await?;
    if rows.is_empty() {
        return Ok(PushReport { pushed: 0, verified: true });
    }
    let buildRoot = root.clone();
    let buildApproved = approved.cloned();
    let PreparedPush { files, deletes, done } = tokio::task::spawn_blocking(move || -> Result<PreparedPush, RemoteError> {
        let (mut files, mut deletes, mut done) = (Vec::new(), Vec::new(), Vec::new());
        for row in rows {
            let actualStamp = if row.pushState == "deleted" {
                deletes.push(row.relPath.clone());
                Some(PushEntryStamp::Deleted)
            } else {
                match statLocal(&buildRoot, &row.relPath) {
                    Ok(Some(entry)) => {
                        let stamp = stampForLocal(&buildRoot, &row.relPath, &entry, Some(&row));
                        let exec = if cfg!(unix) { entry.exec() } else { row.mode & 0o111 != 0 };
                        files.push(PushItem { rel: row.relPath.clone(), entry, exec });
                        stamp
                    }
                    Ok(None) => {
                        deletes.push(row.relPath.clone());
                        Some(PushEntryStamp::Deleted)
                    }
                    Err(_) if buildApproved.is_some() => return Err(pendingChanged()),
                    Err(_) => {
                        deletes.push(row.relPath.clone());
                        None
                    }
                }
            };
            if let Some(ap) = &buildApproved {
                let matched = actualStamp.as_ref().is_some_and(|actual| ap.entries.get(&row.relPath).is_some_and(|expected| expected.matches(actual)));
                if !matched {
                    return Err(pendingChanged());
                }
            }
            done.push(row);
        }
        Ok(PreparedPush { files, deletes, done })
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "待推回准备任务异常"))??;
    let tools = toolsFor(hub, &b.hostId).await?;
    let progress = Arc::new(Progress::default());
    let bytes: u64 = files.iter().map(|f| f.entry.size).sum();
    let _transfer = TransferGuard::start(rt, TransferInfo { direction: SyncDirection::Push, files: files.len() as u32, bytes, progress: progress.clone(), started: Instant::now() });
    let env = PushEnv { hub, hostId: &b.hostId, root: &b.remotePath, localRoot: root.clone(), bindingId: &rt.id, tools, progress: &progress, reason };
    let result = pushItems(&env, files.clone(), deletes.clone()).await;
    drop(_transfer);
    result?;
    let verified = settlePushed(hub, rt, &b.hostId, &b.remotePath, &done, &files, &deletes).await?;
    Ok(PushReport { pushed: done.len() as u32, verified })
}

/// 推回前确认远端自上次同步后没有再变（变了则转为冲突，不覆盖）。
async fn guardRemoteUnchanged(hub: &RemoteHub, rt: &Arc<Runtime>, hostId: &str, root: &str, rows: Vec<FileRow>) -> Result<Vec<FileRow>, RemoteError> {
    let paths: Vec<String> = rows.iter().map(|r| r.relPath.clone()).collect();
    let (now, _, _) = statPaths(hub, hostId, root, &paths).await?;
    let mut keep = Vec::new();
    let mut conflicted = Vec::new();
    for mut row in rows {
        let current = now.get(&row.relPath);
        let same = match (current, row.remoteMtime) {
            (None, None) => true,
            (Some(e), Some(m)) => e.mtimeMs == m && Some(e.size as i64) == row.remoteSize,
            _ => row.pushState == "deleted" && current.is_none(),
        };
        if same {
            keep.push(row);
        } else {
            row.conflictState = "bothModified".to_owned();
            row.conflictAt = Some(nowMs());
            row.conflictRemoteSize = current.map(|e| e.size as i64);
            conflicted.push(row);
        }
    }
    // 远端的新版本再走一轮对账：两端文本改动不重叠时在那里自动合并
    rt.markDirtyRemote(conflicted.iter().map(|r| r.relPath.clone()));
    rt.db.putMany(&conflicted)?;
    Ok(keep)
}

/// 推回后：取远端新状态与摘要，核对一致并更新基准。
async fn settlePushed(hub: &RemoteHub, rt: &Arc<Runtime>, hostId: &str, root: &str, rows: &[FileRow], files: &[PushItem], deletes: &[String]) -> Result<bool, RemoteError> {
    let localRoot = rt.root();
    let paths: Vec<String> = files.iter().map(|f| f.rel.clone()).collect();
    let (remote, _, _) = statPaths(hub, hostId, root, &paths).await?;
    let regular: Vec<String> = files.iter().filter(|f| f.entry.kind == EntryKind::File).map(|f| f.rel.clone()).collect();
    let hashes = hashPaths(hub, hostId, root, &regular).await?;
    let (mut verified, mut update, mut remove): (bool, Vec<FileRow>, Vec<String>) = (true, Vec::new(), deletes.to_vec());
    let byRel: HashMap<&str, &FileRow> = rows.iter().map(|r| (r.relPath.as_str(), r)).collect();
    for f in files {
        let local = hashEntry(&localRoot, &f.rel, &f.entry);
        let ok = match f.entry.kind {
            EntryKind::File => local.is_some() && hashes.get(&f.rel) == local.as_ref(),
            _ => remote.get(&f.rel).is_some_and(|r| r.linkTarget == f.entry.linkTarget),
        };
        verified &= ok;
        let (Some(row), Some(r)) = (byRel.get(f.rel.as_str()), remote.get(&f.rel)) else { continue };
        if ok {
            if let Some(sha) = &local {
                super::base::BaseStore::new(&rt.dir).capture(&localRoot.join(&f.rel), sha);
            }
            let mut n = (*row).clone();
            n.kind = f.entry.kind.text().to_owned();
            n.linkTarget = r.linkTarget.clone();
            (n.baseSha, n.size, n.pushState, n.pushAt, n.origin) = (local, f.entry.size as i64, "none".to_owned(), None, "both".to_owned());
            (n.localMtime, n.localSize, n.remoteMtime, n.remoteSize) = (Some(f.entry.mtimeMs), Some(f.entry.size as i64), Some(r.mtimeMs), Some(r.size as i64));
            update.push(n);
        }
    }
    let gone = if deletes.is_empty() { Vec::new() } else { statPaths(hub, hostId, root, deletes).await?.1 };
    verified &= gone.len() == deletes.len();
    remove.retain(|d| gone.contains(d));
    rt.db.putMany(&update)?;
    rt.db.removeMany(&remove)?;
    // 推回改了基准摘要，待审列表的版本标记要跟着库刷新，否则信任门确认会一直判为已变化
    rt.reloadReviews();
    Ok(verified)
}

/// 手动同步（`to: remote` 默认）：暂停检测 → 拉齐远端（先过熔断检查）→ 检测冲突（不覆盖）→ 推回 → 核对两端摘要 → 恢复检测。
pub(crate) async fn handoff(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, request: SyncHandoffRequest, approved: Option<ApprovedPush>) -> Result<SyncHandoffResult, RemoteError> {
    let started = Instant::now();
    let timeout = request.timeoutMs.map_or(handoffDefault, |ms| Duration::from_millis(ms.clamp(handoffMinMs, handoffMaxMs)));
    if rt.isPaused() {
        return Err(syncPaused());
    }
    let mut guard = HandoffGuard::acquire(rt)?;
    let outcome = tokio::time::timeout(timeout, barrier(hub, rt, request.to.unwrap_or(SyncSide::Remote), approved.as_ref())).await;
    let mut result = match outcome {
        Ok(r) => {
            guard.completed = r.is_ok();
            drop(guard);
            r?
        }
        Err(_) => {
            drop(guard);
            return Err(RemoteError::new(504, None, "同步超时"));
        }
    };
    result.durationMs = started.elapsed().as_millis() as u64;
    Ok(result)
}

async fn barrier(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, to: SyncSide, approved: Option<&ApprovedPush>) -> Result<SyncHandoffResult, RemoteError> {
    let _op = rt.op.lock().await;
    rt.requestFull();
    let report = runCycle(hub, rt, CycleOptions::landing(false)).await?;
    if report.paused || rt.isPaused() {
        return Err(syncPaused());
    }
    let conflicts = listConflicts(rt);
    let mut pushed = 0;
    let mut verified = report.retry == 0;
    if to == SyncSide::Remote && conflicts.is_empty() {
        let p = pushPending(hub, rt, SyncTrashReason::Overwrite, approved).await?;
        (pushed, verified) = (p.pushed, verified && p.verified);
    }
    verified &= conflicts.is_empty() && verifyPulled(hub, rt, &report.touched).await?;
    Ok(SyncHandoffResult { pushed, pulled: report.pulled + report.deleted, verified, conflicts, durationMs: 0 })
}

/// 核对本轮拉取的文件两端摘要一致。
pub(crate) async fn verifyPulled(hub: &RemoteHub, rt: &Arc<Runtime>, touched: &[String]) -> Result<bool, RemoteError> {
    if touched.is_empty() {
        return Ok(true);
    }
    let b = rt.binding();
    let root = rt.root();
    let remote = hashPaths(hub, &b.hostId, &b.remotePath, touched).await?;
    let mut ok = true;
    for rel in touched {
        let Some(entry) = statLocal(&root, rel).ok().flatten() else { continue };
        if entry.kind == EntryKind::File {
            ok &= hashEntry(&root, rel, &entry).as_ref() == remote.get(rel);
        }
    }
    Ok(ok)
}

pub(crate) fn listConflicts(rt: &Runtime) -> Vec<SyncConflict> {
    rt.db
        .conflicts()
        .unwrap_or_default()
        .into_iter()
        .map(|r| SyncConflict {
            relPath: r.relPath,
            reason: super::cycle::conflictOf(&r.conflictState),
            at: r.conflictAt.unwrap_or(0),
            localSize: r.conflictLocalSize.map(|n| n as u64),
            remoteSize: r.conflictRemoteSize.map(|n| n as u64),
        })
        .collect()
}
