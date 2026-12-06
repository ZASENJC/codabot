//! 单写者令牌（设计 §6.2）：实时双向模式下的写者交接屏障、本机写者请求，以及「远端终端正在工作」的交回提示。

use super::super::procTree;
use super::super::syncApi::*;
use super::super::terminal::Terminal;
use super::super::{RemoteError, RemoteHub};
use super::cycle::{CycleOptions, CycleReport, runCycle};
use super::handoff::{listConflicts, pushPending, syncPaused, verifyPulled};
use super::runtime::Runtime;
use std::sync::Arc;

/// 屏障里「排空 → 复查」最多重复的轮数（用户仍在持续写入时不会无限等下去）。
const drainRounds: usize = 3;

fn conflictsPending() -> RemoteError {
    RemoteError::conflict("SYNC_CONFLICTS", "存在未决冲突，请先在同步面板处理冲突再交接写者")
}

fn notVerified() -> RemoteError {
    RemoteError::conflict("SYNC_UNVERIFIED", "两端内容未能核对一致，写者未交接")
}

/// 一轮排空结果的累计。
#[derive(Default)]
struct Drain {
    pushed: u32,
    pulled: u32,
    touched: Vec<String>,
    verified: bool,
}

fn absorb(total: &mut Drain, report: &CycleReport) {
    total.pushed += report.pushed;
    total.pulled += report.pulled + report.deleted;
    total.touched.extend(report.touched.iter().cloned());
    total.verified &= report.retry == 0 && !report.pushUnverified;
}

/// 实时双向模式的同步屏障：暂停新事件（调用方已置 `handoffBusy`）→ 排空两端队列（拉取远端待处理、推送本机待推送）
/// → 核对两端摘要与「再扫描无改动」→ 才把写者交给 `to`；存在未决冲突或核对失败时不交接。
pub(crate) async fn liveBarrier(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, to: SyncSide) -> Result<SyncHandoffResult, RemoteError> {
    let _op = rt.op.lock().await;
    // 屏障期间放行因本机回合读过而延迟的落盘（设计 §6.5 第 6 项）。
    let _bypass = rt.deferral.bypass();
    let mut total = Drain { verified: true, ..Drain::default() };
    let mut quiet = false;
    for _ in 0..drainRounds {
        rt.requestFull();
        let report = runCycle(hub, rt, CycleOptions { forceHeads: true, ignoreBurst: false }).await?;
        if report.paused || rt.isPaused() {
            return Err(syncPaused());
        }
        absorb(&mut total, &report);
        if !listConflicts(rt).is_empty() {
            break;
        }
        let leftover = pushPending(hub, rt, SyncTrashReason::Overwrite).await?;
        total.pushed += leftover.pushed;
        total.verified &= leftover.verified;
        quiet = report.pulled + report.deleted + report.pushed + report.retry == 0 && leftover.pushed == 0;
        if quiet {
            break;
        }
    }
    let conflicts = listConflicts(rt);
    let verified = total.verified && quiet && conflicts.is_empty() && verifyPulled(hub, rt, &total.touched).await?;
    let writer = if verified { setWriter(hub, rt, to)? } else { rt.binding.lock().writer };
    rt.emit();
    Ok(SyncHandoffResult { pushed: total.pushed, pulled: total.pulled, verified, conflicts, durationMs: 0, writer })
}

/// 把写者令牌交给 `to`：持久化、清空越权写统计。
fn setWriter(hub: &RemoteHub, rt: &Arc<Runtime>, to: SyncSide) -> Result<SyncSide, RemoteError> {
    let mut binding = rt.binding();
    if binding.writer != to {
        binding.writer = to;
        hub.sync.store.put(binding.clone())?;
        *rt.binding.lock() = binding;
    }
    rt.resetOverreach();
    Ok(to)
}

/// 本机 Harness 回合首次写入某镜像目录：目录在实时双向绑定内且写者在远端时，跑屏障并把写者交给本机。
/// 绑定不存在返回 404；非实时双向或写者已在本机时原样返回状态。
pub(crate) async fn requestLocalWriter(hub: &Arc<RemoteHub>, directory: &str) -> Result<SyncStatus, RemoteError> {
    let rt = hub.bindingFor(directory).ok_or_else(|| RemoteError::notFound("BINDING_NOT_FOUND", "该目录没有同步绑定"))?;
    let binding = rt.binding();
    if binding.delivery != SyncDelivery::Live || binding.writer == SyncSide::Local {
        return Ok(rt.snapshot());
    }
    if hub.connections.epoch(&binding.hostId).is_none() {
        return Err(RemoteError::conflict("NOT_CONNECTED", "主机尚未连接"));
    }
    let result = super::handoff::handoff(hub, &rt, SyncHandoffRequest { to: Some(SyncSide::Local), timeoutMs: None }).await?;
    if !result.conflicts.is_empty() {
        return Err(conflictsPending());
    }
    if !result.verified {
        return Err(notVerified());
    }
    Ok(rt.snapshot())
}

/// 切换同步方式。镜像 → 实时双向先跑一次屏障（推完待推回改动，有冲突或核对失败则不切换）。
pub(crate) async fn switchDelivery(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, target: SyncDelivery) -> Result<(), RemoteError> {
    if rt.binding().delivery == target {
        return Ok(());
    }
    if target == SyncDelivery::Live {
        let hostId = rt.binding().hostId;
        if hub.connections.epoch(&hostId).is_none() {
            return Err(RemoteError::conflict("NOT_CONNECTED", "主机尚未连接"));
        }
        let result = super::handoff::handoff(hub, rt, SyncHandoffRequest { to: Some(SyncSide::Remote), timeoutMs: None }).await?;
        if !result.conflicts.is_empty() {
            return Err(conflictsPending());
        }
        if !result.verified {
            return Err(notVerified());
        }
    }
    let _op = rt.op.lock().await;
    let mut binding = rt.binding();
    (binding.delivery, binding.writer) = (target, SyncSide::Remote);
    hub.sync.store.put(binding.clone())?;
    *rt.binding.lock() = binding;
    rt.resetOverreach();
    rt.st.lock().remoteWorking.clear();
    rt.requestFull();
    rt.emit();
    Ok(())
}

// ---- 「交回远端」提示 ----

fn insideRoot(cwd: &str, root: &str) -> bool {
    let root = root.trim_end_matches('/');
    cwd == root || cwd.strip_prefix(root).is_some_and(|rest| rest.starts_with('/'))
}

/// 终端当前的工作目录：优先取 CLI Agent 进程，其次取终端根进程（shell）。取不到返回 `None`。
async fn terminalCwd(hub: &RemoteHub, term: &Terminal) -> Option<String> {
    let snap = procTree::snapshot(hub, term).await.ok()?;
    let pid = snap.findAgent().map(|(_, p)| p.pid).or(snap.root)?;
    procTree::processCwd(hub, term.hostId(), pid).await
}

impl RemoteHub {
    /// 适配器进入或离开 `working`：匹配到的实时双向绑定记下（或移除）该终端，写者在本机时界面提示「把写者交回远端？」，从不自动交回。
    /// 匹配方式见 [`matchBindings`]。
    pub(crate) fn noteTerminalWorking(self: &Arc<Self>, term: &Arc<Terminal>, working: bool) {
        let hostId = term.hostId().to_owned();
        let live: Vec<Arc<Runtime>> = self.sync.forHost(&hostId).into_iter().filter(|rt| rt.binding.lock().delivery == SyncDelivery::Live).collect();
        if live.is_empty() {
            return;
        }
        let (hub, term) = (self.clone(), term.clone());
        tokio::spawn(async move {
            let id = term.terminalId().to_owned();
            if !working {
                forgetTerminal(&live, &id);
                return;
            }
            let hit = matchBindings(&hub, &term, &live).await;
            for rt in &live {
                let present = hit.iter().any(|h| h.id == rt.id);
                let changed = {
                    let mut st = rt.st.lock();
                    if present { st.remoteWorking.insert(id.clone()) } else { st.remoteWorking.remove(&id) }
                };
                if changed {
                    rt.emit();
                }
            }
        });
    }

    /// 终端结束或跟踪退出：从各绑定的「远端正在工作」集合里移除。
    pub(crate) fn noteTerminalGone(&self, term: &Terminal) {
        let live: Vec<Arc<Runtime>> = self.sync.forHost(term.hostId());
        forgetTerminal(&live, term.terminalId());
    }
}

fn forgetTerminal(list: &[Arc<Runtime>], terminalId: &str) {
    for rt in list {
        let changed = rt.st.lock().remoteWorking.remove(terminalId);
        if changed {
            rt.emit();
        }
    }
}

/// 尽力匹配终端与绑定：终端（或其 Agent 进程）的当前目录在绑定的远端目录之内才算；
/// 取不到目录时，仅当该主机上只有一个实时双向绑定才视为匹配，否则不提示。
async fn matchBindings(hub: &RemoteHub, term: &Terminal, live: &[Arc<Runtime>]) -> Vec<Arc<Runtime>> {
    match terminalCwd(hub, term).await {
        Some(cwd) => live.iter().filter(|rt| insideRoot(&cwd, &rt.binding().remotePath)).cloned().collect(),
        None if live.len() == 1 => live.to_vec(),
        None => Vec::new(),
    }
}
