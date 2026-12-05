//! 实时双向同步（设计 §6.2、§6.4～§6.6）：本机改动自动推到远端、本机侧熔断，以及越权写（非写者一侧的写入）记录。
//! 推送沿用推回通道（远端暂存区 → 提交脚本 → 远端回收目录）；本机与远端的批量合并、熔断检查与冲突处理仍走同一轮对账。

use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::cycle::{CycleReport, summarize};
use super::db::FileRow;
use super::handoff::pushPending;
use super::heads::checkHeads;
use super::model::nowMs;
use super::runtime::Runtime;
use std::sync::Arc;

/// 越权写样本的保留条数。
const samplesMax: usize = 20;

pub(crate) fn isLive(rt: &Runtime) -> bool {
    rt.binding.lock().delivery == SyncDelivery::Live
}

fn writerOf(rt: &Runtime) -> SyncSide {
    rt.binding.lock().writer
}

impl Runtime {
    /// 记录非写者一侧的写入（仅实时双向模式；`side` 为发生写入的一侧，是写者则忽略）。
    pub(crate) fn recordOverreach(&self, side: SyncSide, items: &[(String, SyncChangeKind)], count: u32) {
        if count == 0 || !isLive(self) || writerOf(self) == side {
            return;
        }
        let at = nowMs();
        let mut st = self.st.lock();
        st.overreachCount = st.overreachCount.saturating_add(count);
        for (relPath, kind) in items.iter().take(samplesMax) {
            st.overreachSamples.push(SyncOverreachSample { relPath: relPath.clone(), kind: *kind, side, at });
        }
        let extra = st.overreachSamples.len().saturating_sub(samplesMax);
        st.overreachSamples.drain(..extra);
    }

    pub(crate) fn resetOverreach(&self) {
        let mut st = self.st.lock();
        st.overreachCount = 0;
        st.overreachSamples.clear();
    }
}

fn changeOf(row: &FileRow) -> (String, SyncChangeKind) {
    (row.relPath.clone(), super::runtime::changeKind(Some(&row.pushState)))
}

/// 本机侧熔断：待推送的新增 / 变更或删除超出阈值。
fn localBurst(rt: &Runtime, rows: &[FileRow]) -> Option<SyncBurst> {
    let limits = rt.binding().limits;
    if !limits.enabled {
        return None;
    }
    let (deleted, present): (Vec<&FileRow>, Vec<&FileRow>) = rows.iter().partition(|r| r.pushState == "deleted");
    let bytes: u64 = present.iter().map(|r| r.localSize.unwrap_or(0).max(0) as u64).sum();
    if present.len() as u32 > limits.addFiles || bytes > limits.addBytes {
        let rels: Vec<String> = present.iter().map(|r| r.relPath.clone()).collect();
        return Some(summarize(SyncSide::Local, SyncBurstKind::Add, &rels, bytes));
    }
    let n = deleted.len() as f64;
    let tracked = rt.db.count("WHERE remoteMtime IS NOT NULL") as f64;
    if deleted.len() as u32 > limits.deleteFiles || (n >= 20.0 && n > limits.deleteRatio * tracked) {
        let rels: Vec<String> = deleted.iter().map(|r| r.relPath.clone()).collect();
        let bytes = deleted.iter().map(|r| r.size.max(0) as u64).sum();
        return Some(summarize(SyncSide::Local, SyncBurstKind::Delete, &rels, bytes));
    }
    None
}

fn pauseForLocalBurst(rt: &Arc<Runtime>, burst: SyncBurst) {
    let message = match burst.kind {
        SyncBurstKind::Add => format!("检测到本机新增或变更 {} 个文件（{} MiB），已暂停向远端推送", burst.files, burst.bytes >> 20),
        SyncBurstKind::Delete => format!("检测到本机删除 {} 个文件，已暂停向远端推送", burst.files),
    };
    rt.st.lock().heldBatch.clear();
    rt.setPause(SyncPause { kind: SyncPauseKind::Burst, message, burst: Some(burst), head: None });
}

/// 本机待推送改动是否因熔断被搁置。
pub(crate) fn isLocalBurst(rt: &Runtime) -> bool {
    rt.st.lock().pause.as_ref().and_then(|p| p.burst.as_ref()).is_some_and(|b| b.side == SyncSide::Local)
}

/// 一轮对账落库之后：记录远端写入的越权，再把本机待推送改动自动推到远端。
pub(crate) async fn afterApply(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, pulled: &[(String, SyncChangeKind)], bypass: bool, report: &mut CycleReport) -> Result<(), RemoteError> {
    if !isLive(rt) {
        return Ok(());
    }
    rt.recordOverreach(SyncSide::Remote, pulled, pulled.len() as u32);
    if rt.isPaused() {
        return Ok(());
    }
    autoPush(hub, rt, bypass, report).await
}

/// 自动推送本机待推送改动（跳过有冲突的路径）；发生熔断或 HEAD 变化时暂停并把 `report.paused` 置位。调用方须持有 `rt.op`。
pub(crate) async fn autoPush(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, bypass: bool, report: &mut CycleReport) -> Result<(), RemoteError> {
    let rows: Vec<FileRow> = rt.db.pushes()?.into_iter().filter(|r| !r.hasConflict()).collect();
    if rows.is_empty() {
        return Ok(());
    }
    if !bypass && let Some(burst) = localBurst(rt, &rows) {
        pauseForLocalBurst(rt, burst);
        rt.requestFull();
        report.paused = true;
        return Ok(());
    }
    let hostId = rt.binding().hostId;
    if checkHeads(hub, rt, &hostId, false).await? {
        rt.requestFull();
        report.paused = true;
        return Ok(());
    }
    let reason = if rows.iter().all(|r| r.pushState == "deleted") { SyncTrashReason::Delete } else { SyncTrashReason::Overwrite };
    let pushedReport = pushPending(hub, rt, reason).await?;
    let items: Vec<(String, SyncChangeKind)> = rows.iter().map(changeOf).collect();
    rt.recordOverreach(SyncSide::Local, &items, pushedReport.pushed);
    report.pushed += pushedReport.pushed;
    report.pushUnverified |= !pushedReport.verified;
    if pushedReport.pushed > 0 {
        rt.st.lock().lastSyncAt = Some(nowMs());
    }
    rt.emit();
    Ok(())
}
