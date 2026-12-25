//! 手动同步的入口与联调的直接同步。`handoff` 只传提交（「同步到本机」「推到远端」与 `vpsSyncHandoff`）；
//! `direct` 只供联调选中的终端执行本机命令前调用（`L-D14`）：把远端未提交的改动也直接传过来，再让本机 git 跟上远端提交。

use super::super::syncApi::*;
use super::super::link::Cancel;
use super::super::{RemoteError, RemoteHub};
use super::cycle::runCycle;
use super::db::FileRow;
use super::gitSync::{self, Landing};
use super::localScan::{hashEntry, statLocal};
use super::model::EntryKind;
use super::remoteScan::hashPaths;
use super::runtime::Runtime;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

const handoffDefault: Duration = Duration::from_secs(180);
const handoffMinMs: u64 = 1000;
const handoffMaxMs: u64 = 600_000;

/// 同步在正常返回、出错或任务异常时都复位占用状态并唤醒检测。
struct BusyGuard(Arc<Runtime>);

impl BusyGuard {
    fn acquire(rt: &Arc<Runtime>) -> Result<Self, RemoteError> {
        {
            let mut st = rt.st.lock();
            if st.userPaused || st.pause.is_some() {
                return Err(syncPaused());
            }
            if st.handoffBusy || st.state == SyncState::Initializing {
                return Err(syncBusy());
            }
            st.handoffBusy = true;
            st.state = SyncState::Syncing;
        }
        rt.emit();
        Ok(Self(rt.clone()))
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        {
            let mut st = self.0.st.lock();
            st.handoffBusy = false;
            if st.state == SyncState::Syncing {
                st.state = SyncState::Idle;
            }
        }
        self.0.emit();
        self.0.requestCheck();
    }
}

pub(crate) fn syncPaused() -> RemoteError {
    RemoteError::conflict("SYNC_PAUSED", "同步已停止，或联调中有一批改动在等主人确认，请先在同步提示里处理")
}

pub(crate) fn syncBusy() -> RemoteError {
    RemoteError::conflict("SYNC_BUSY", "另一次同步正在进行")
}

/// 在独立任务里执行：超时只是不再等，检出等本机操作照常做完并放开占用，不会停在半路。
async fn guarded<T: Send + 'static>(rt: &Arc<Runtime>, timeoutMs: Option<u64>, work: impl Future<Output = Result<T, RemoteError>> + Send + 'static) -> Result<T, RemoteError> {
    let guard = BusyGuard::acquire(rt)?;
    let owner = rt.clone();
    let task = tokio::spawn(async move {
        let _guard = guard;
        let _op = owner.op.lock().await;
        work.await
    });
    let timeout = timeoutMs.map_or(handoffDefault, |ms| Duration::from_millis(ms.clamp(handoffMinMs, handoffMaxMs)));
    match tokio::time::timeout(timeout, task).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(RemoteError::new(500, None, "同步任务异常")),
        Err(_) => Err(RemoteError::new(504, None, "同步超时，仍在后台进行")),
    }
}

/// 手动同步：`to: local` 取入远端提交并更新本机工作区，`to: remote`（默认）把本机提交推到远端。
/// `approved` 为工具推送时主人看过清单的本机提交。
pub(crate) async fn handoff(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, request: SyncHandoffRequest, approved: Option<String>) -> Result<SyncHandoffResult, RemoteError> {
    let started = Instant::now();
    let (hub, rt2, to, allow) = (hub.clone(), rt.clone(), request.to.unwrap_or(SyncSide::Remote), request.allow);
    let landing = guarded(rt, request.timeoutMs, async move {
        let landing = match to {
            SyncSide::Local => gitSync::land(&hub, &rt2, &rt2.binding().remotePath, allow, false).await?,
            SyncSide::Remote => gitSync::push(&hub, &rt2, approved.as_deref()).await?,
        };
        let _ = gitSync::detect(&hub, &rt2, true).await;
        Ok(landing)
    })
    .await?;
    let Landing { landed, commits, files, message, needs, .. } = landing;
    Ok(SyncHandoffResult { landed, commits, files, message, needs, durationMs: started.elapsed().as_millis() as u64 })
}

/// 联调直接同步的结果。
pub(crate) struct Direct {
    pub verified: bool,
    /// 没能一致时第一个失败的原因。
    pub error: Option<String>,
    pub conflicts: Vec<SyncConflict>,
    /// 本机 git 没跟上远端提交的原因（不影响文件一致）。
    pub note: Option<String>,
}

/// 联调执行命令前：把远端工作区的改动（含未提交的）直接同步到本机并核对，再让本机 git 跟上远端提交。
/// `stop` 置位（联调停止）后不再写剩下的文件。
pub(crate) async fn direct(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, unaligned: bool, stop: Cancel, timeout: Duration) -> Result<Direct, RemoteError> {
    let (hub, rt2) = (hub.clone(), rt.clone());
    guarded(rt, Some(timeout.as_millis() as u64), async move {
        let rt = &rt2;
        let stopped = || RemoteError::conflict("LINK_NOT_ACTIVE", "联调已停止，没有继续同步");
        if stop.isCancelled() {
            return Err(stopped());
        }
        *rt.directStop.lock() = Some(stop.clone());
        gitSync::detect(&hub, rt, false).await?;
        let (local, remote) = {
            let st = rt.st.lock();
            (st.localHead.clone(), st.remoteHead.clone())
        };
        // 对齐后开启的联调，途中有一端换了分支就停下：否则会把整个分支的差异当成文件改动传过来
        let sameBranch = matches!((&local, &remote), (Some(l), Some(r)) if l.branch == r.branch);
        if !sameBranch && !unaligned {
            let name = |h: &Option<GitHead>| h.as_ref().map_or("没有提交".to_owned(), gitSync::headName);
            return Err(RemoteError::conflict("SYNC_OTHER_BRANCH", format!("远端在 {}，本机在 {}：请让两边回到同一分支，或停止联调后重新开启", name(&remote), name(&local))));
        }
        let report = runCycle(&hub, rt, false).await?;
        if report.paused || rt.isPaused() {
            return Err(syncPaused());
        }
        let conflicts = listConflicts(rt);
        let mut note = None;
        let checked = verifyPulled(&hub, rt, &report.touched).await;
        let verified = report.retry == 0 && *checked.as_ref().unwrap_or(&false);
        let mut seeded = Ok(());
        if !stop.isCancelled() && conflicts.is_empty() && verified && sameBranch && local != remote {
            match gitSync::land(&hub, rt, &rt.binding().remotePath, None, true).await {
                // git 改写过文件（引擎不管的路径）后，记录要按新内容重记
                Ok(landing) if landing.files > 0 => seeded = super::gitAlign::seed(&hub, rt).await,
                Ok(landing) if !landing.landed => note = Some(landing.message),
                Ok(_) => {}
                Err(e) => note = Some(e.message),
            }
        }
        if stop.isCancelled() {
            clearDirect(rt)?;
            settleState(&hub, rt);
            return Err(stopped());
        }
        checked?;
        seeded?;
        Ok(Direct { verified, error: report.error, conflicts, note })
    })
    .await
}

/// 开启联调：清掉上次的残留，记下逐文件同步的起点。
pub(crate) async fn startDirect(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>) -> Result<(), RemoteError> {
    {
        let _op = rt.op.lock().await;
        clearDirect(rt)?;
        *rt.directStop.lock() = None;
    }
    let (hub, rt2) = (hub.clone(), rt.clone());
    guarded(rt, None, async move { super::gitAlign::seed(&hub, &rt2).await }).await
}

/// 只留待审标记的记录：逐文件同步的内容清掉，主人确认前待审不丢。
pub(crate) fn reviewOnly(row: FileRow) -> FileRow {
    let mut kept = FileRow::new(&row.relPath, &row.kind);
    (kept.reviewState, kept.reviewCategory, kept.reviewKind, kept.reviewAt) = (row.reviewState, row.reviewCategory, row.reviewKind, row.reviewAt);
    kept
}

/// 联调结束（或启动时发现上次没收尾）：清掉逐文件同步的记录与它留下的停顿，只留待审。两端文件都不动。
pub(crate) fn clearDirect(rt: &Arc<Runtime>) -> Result<(), RemoteError> {
    let (mut keep, mut remove) = (Vec::new(), Vec::new());
    for (rel, row) in rt.db.all()? {
        if row.reviewState == "pending" {
            keep.push(reviewOnly(row));
        } else {
            remove.push(rel);
        }
    }
    rt.db.putMany(&keep)?;
    rt.db.removeMany(&remove)?;
    let waiting = {
        let mut st = rt.st.lock();
        st.heldBatch.clear();
        st.pause.as_ref().is_some_and(|p| matches!(p.kind, SyncPauseKind::Burst | SyncPauseKind::Attention))
    };
    if waiting {
        rt.clearPause();
    }
    rt.emit();
    Ok(())
}

/// 停顿清掉后按连接状态显示：停顿期间断线的不能显示成在线。
pub(crate) fn settleState(hub: &RemoteHub, rt: &Arc<Runtime>) {
    if !rt.isPaused() && hub.connections.epoch(&rt.binding().hostId).is_none() {
        rt.setState(SyncState::Offline);
    }
}

/// 核对本轮拉取的文件两端摘要一致。
async fn verifyPulled(hub: &RemoteHub, rt: &Arc<Runtime>, touched: &[String]) -> Result<bool, RemoteError> {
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
