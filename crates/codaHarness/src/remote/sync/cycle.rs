//! 一轮对账（设计 §6.2、§6.4～§6.6）：扫描两端、三方对账。后台检测只登记本机改动（待推回）与待同步的远端改动；
//! 主人、工具或同步屏障发起的同步（[`CycleOptions::land`]）才做熔断检查、拉取落盘、自动合并、冲突与待审登记。

use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::base::{BaseStore, mergeMax};
use super::classify::{Decision, Inputs, View, candidates, decide};
use super::db::FileRow;
use super::heads::checkHeads;
use super::landing::{LandCtx, Landed, Merged, Outcome};
use super::localScan::{hashEntry, scanLocal, statLocal};
use super::model::{Entry, EntryKind, nowMs};
use super::names::findCollisions;
use super::pack::{Progress, PullEnv, PullItem, pullItems};
use super::remoteScan::{hashPaths, scanRemote, statPaths};
use super::runtime::{Incoming, Runtime, TransferGuard, TransferInfo, changeKind, kindText};
use super::trash::LocalTrash;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

/// 超过这个数量的脏路径直接做完整扫描。
const targetedMax: usize = 200;

/// 一条待登记的冲突：路径、原因、原记录、本机与远端条目。
type ConflictItem = (String, SyncConflictReason, Option<FileRow>, Option<Entry>, Option<Entry>);

/// 熔断暂停时被搁置的路径（供「撤销本批」）。
#[derive(Clone)]
pub(crate) struct Held {
    pub rel: String,
    pub kind: SyncBurstKind,
    pub remote: Option<Entry>,
}

/// 缺省为后台检测：不落盘，远端改动只记入待同步列表。
#[derive(Default, Clone, Copy)]
pub(crate) struct CycleOptions {
    pub forceHeads: bool,
    pub ignoreBurst: bool,
    /// 落地远端改动（拉取、删除、合并与冲突登记，先过熔断检查）；只在主人、工具或屏障发起同步时为真。
    pub land: bool,
}

/// 「以哪端为准」只对主人确认的这一次同步有效：一轮落地结束（含出错、提前返回与被取消）就清掉，
/// 免得留到几小时后的另一次同步里强制覆盖。
struct PreferOnce<'a>(&'a Runtime);

impl Drop for PreferOnce<'_> {
    fn drop(&mut self) {
        self.0.st.lock().prefer = None;
    }
}

impl CycleOptions {
    /// 一次手动发起的同步：落地远端改动，`ignoreBurst` 为真时不做熔断检查（主人已确认过这批改动）。
    pub(crate) fn landing(ignoreBurst: bool) -> Self {
        Self { forceHeads: true, ignoreBurst, land: true }
    }
}

#[derive(Default)]
pub(crate) struct CycleReport {
    pub pulled: u32,
    pub deleted: u32,
    pub conflicts: u32,
    pub paused: bool,
    /// 因失败或被搁置而留待下一轮的路径数。
    pub retry: u32,
    /// 本轮落盘（含内容已一致）的路径，供屏障后核对两端摘要。
    pub touched: Vec<String>,
}

fn disconnected() -> RemoteError {
    RemoteError::conflict("NOT_CONNECTED", "主机尚未连接")
}

/// 一条待登记的推回：路径、动作种类、本机条目、可选远端基线（`PreferLocal` 时填写）与原记录。
type PushPlanItem = (String, SyncChangeKind, Option<Entry>, Option<Option<Entry>>, Option<FileRow>);

#[derive(Default)]
struct Plan {
    pulls: Vec<PullItem>,
    deletes: Vec<FileRow>,
    boths: Vec<(String, Entry, Entry, Option<FileRow>)>,
    pushes: Vec<PushPlanItem>,
    conflicts: Vec<ConflictItem>,
    touches: Vec<FileRow>,
    forgets: Vec<String>,
}

fn aggregate(decisions: Vec<Decision>) -> Plan {
    let mut plan = Plan::default();
    for d in decisions {
        match d {
            Decision::Nothing => {}
            Decision::Touch(row) => plan.touches.push(row),
            Decision::Forget => {}
            Decision::Pull(item) => plan.pulls.push(item),
            Decision::PullDelete(row) => plan.deletes.push(row),
            Decision::Both { rel, remote, local, row } => plan.boths.push((rel, remote, local, row)),
            Decision::Push { rel, kind, local, remoteBaseline, row } => plan.pushes.push((rel, kind, local, remoteBaseline, row)),
            Decision::Conflict { rel, reason, row, local, remote } => plan.conflicts.push((rel, reason, row, local, remote)),
        }
    }
    plan
}

pub(crate) async fn hostRoot(rt: &Runtime) -> (String, String) {
    let b = rt.binding();
    (b.hostId, b.remotePath)
}

/// 构造远端视图：脏路径少时按路径批量取状态，否则整树列出。
async fn remoteView(hub: &RemoteHub, rt: &Arc<Runtime>, hostId: &str, root: &str, dirty: &mut super::runtime::Dirty) -> Result<(View, Vec<String>), RemoteError> {
    let binding = rt.binding();
    let rulesHit = dirty.remote.iter().any(|p| super::rules::RuleSet::isRuleFile(p));
    let full = dirty.fullRemote || rulesHit || dirty.remote.len() > targetedMax || rt.rules.lock().remote.is_none();
    if full {
        let scan = scanRemote(hub, hostId, root, &binding.filter).await?;
        let dirCount = scan.entries.keys().filter_map(|k| k.rsplit_once('/').map(|(d, _)| d)).collect::<HashSet<_>>().len();
        hub.sync.noteScan(&rt.id, scan.isGit, dirCount, scan.ignoredDirs.clone());
        rt.rules.lock().remote = Some(Arc::new(scan.rules));
        dirty.remote.clear();
        return Ok((View::full(scan.entries), Vec::new()));
    }
    if dirty.remote.is_empty() {
        return Ok((View { entries: HashMap::new(), coverage: Vec::new() }, Vec::new()));
    }
    let rules = rt.rules.lock().remote.clone();
    let paths: Vec<String> = dirty.remote.drain().filter(|p| super::names::validRelPath(p)).collect();
    let (entries, _gone, _skipped) = statPaths(hub, hostId, root, &paths).await?;
    let entries = entries.into_iter().filter(|(rel, _)| rules.as_ref().is_none_or(|r| r.allowed(rel, false))).collect();
    Ok((View { entries, coverage: paths }, Vec::new()))
}

async fn localView(rt: &Arc<Runtime>, dirty: &mut super::runtime::Dirty) -> View {
    let root = rt.root();
    let filter = rt.binding().filter;
    let rulesHit = dirty.local.iter().any(|p| super::rules::RuleSet::isRuleFile(p));
    let rules = rt.rules.lock().local.clone();
    let needFull = dirty.fullLocal || rulesHit || dirty.local.len() > targetedMax || rules.is_none();
    if !needFull {
        let paths: Vec<String> = dirty.local.drain().collect();
        let rootForStat = root.clone();
        let rulesForStat = rules.clone();
        let checked = tokio::task::spawn_blocking(move || {
            if paths.iter().any(|p| rulesForStat.as_ref().is_none_or(|r| r.allowed(p, true)) && rootForStat.join(p).is_dir()) {
                return None;
            }
            let mut entries = HashMap::new();
            for p in &paths {
                if rulesForStat.as_ref().is_none_or(|r| r.allowed(p, false))
                    && let Ok(Some(e)) = statLocal(&rootForStat, p)
                {
                    entries.insert(p.clone(), e);
                }
            }
            Some(View { entries, coverage: paths })
        })
        .await
        .ok()
        .flatten();
        if let Some(view) = checked {
            return view;
        }
    } else {
        dirty.local.clear();
    }
    let scan = tokio::task::spawn_blocking(move || scanLocal(&root, &filter)).await.unwrap_or_else(|_| panic!("本机扫描任务异常"));
    rt.st.lock().nestedLocal = scan.nested;
    rt.rules.lock().local = Some(Arc::new(scan.rules));
    View::full(scan.entries)
}

/// 取（并缓存）该主机当前连接代次的远端工具探测结果。
pub(crate) async fn toolsFor(hub: &RemoteHub, hostId: &str) -> Result<super::remoteWatch::Tools, RemoteError> {
    let epoch = hub.connections.epoch(hostId).ok_or_else(disconnected)?;
    if let Some((e, t)) = hub.sync.tools.lock().get(hostId)
        && *e == epoch
    {
        return Ok(t.clone());
    }
    let tools = super::remoteWatch::probeTools(hub, hostId).await?;
    hub.sync.tools.lock().insert(hostId.to_owned(), (epoch, tools.clone()));
    Ok(tools)
}

pub(crate) fn summarize(kind: SyncBurstKind, rels: &[String], bytes: u64) -> SyncBurst {
    let dirOf = |r: &String| r.split('/').next().filter(|_| r.contains('/')).map(str::to_owned);
    let first = rels.first().and_then(dirOf);
    let common = first.filter(|d| rels.iter().all(|r| dirOf(r).as_deref() == Some(d.as_str())));
    SyncBurst { kind, files: rels.len() as u32, bytes, samples: rels.iter().take(20).cloned().collect(), dir: common }
}

fn burstOf(rt: &Runtime, plan: &Plan, tracked: f64) -> Option<SyncBurst> {
    let limits = rt.binding().limits;
    if !limits.enabled {
        return None;
    }
    let bytes: u64 = plan.pulls.iter().map(|p| p.entry.size).sum();
    if plan.pulls.len() as u32 > limits.addFiles || bytes > limits.addBytes {
        let rels: Vec<String> = plan.pulls.iter().map(|p| p.rel.clone()).collect();
        return Some(summarize(SyncBurstKind::Add, &rels, bytes));
    }
    let n = plan.deletes.len() as f64;
    if plan.deletes.len() as u32 > limits.deleteFiles || (n >= 20.0 && n > limits.deleteRatio * tracked) {
        let rels: Vec<String> = plan.deletes.iter().map(|r| r.relPath.clone()).collect();
        let bytes = plan.deletes.iter().map(|r| r.size.max(0) as u64).sum();
        return Some(summarize(SyncBurstKind::Delete, &rels, bytes));
    }
    None
}

fn pauseForBurst(rt: &Arc<Runtime>, burst: SyncBurst, plan: &Plan) {
    let held: Vec<Held> = if burst.kind == SyncBurstKind::Add {
        plan.pulls.iter().map(|p| Held { rel: p.rel.clone(), kind: SyncBurstKind::Add, remote: Some(p.entry.clone()) }).collect()
    } else {
        plan.deletes.iter().map(|r| Held { rel: r.relPath.clone(), kind: SyncBurstKind::Delete, remote: None }).collect()
    };
    let message = match burst.kind {
        SyncBurstKind::Add => format!("这次同步要拉取新增或变更的 {} 个文件（{} MiB），先停下等你确认", burst.files, burst.bytes >> 20),
        SyncBurstKind::Delete => format!("这次同步会删除本机 {} 个文件（远端已删除），先停下等你确认", burst.files),
    };
    rt.st.lock().heldBatch = held;
    rt.setPause(SyncPause { kind: SyncPauseKind::Burst, message, burst: Some(burst), head: None });
}

fn conflictRow(rel: &str, reason: SyncConflictReason, row: Option<FileRow>, local: &Option<Entry>, remote: &Option<Entry>) -> FileRow {
    let mut r = row.unwrap_or_else(|| FileRow::new(rel, "file"));
    r.conflictState = conflictText(reason).to_owned();
    r.conflictAt = Some(nowMs());
    r.conflictLocalSize = local.as_ref().map(|e| e.size as i64);
    r.conflictRemoteSize = remote.as_ref().map(|e| e.size as i64);
    if let Some(e) = remote {
        r.remoteMtime = Some(e.mtimeMs);
        r.remoteSize = Some(e.size as i64);
        r.linkTarget = e.linkTarget.clone();
    } else {
        r.remoteMtime = None;
        r.remoteSize = None;
    }
    if let Some(e) = local {
        r.localMtime = Some(e.mtimeMs);
        r.localSize = Some(e.size as i64);
        if r.pushState == "none" {
            r.pushState = "modified".to_owned();
            r.pushAt = Some(nowMs());
        }
    }
    r
}

pub(crate) fn conflictText(reason: SyncConflictReason) -> &'static str {
    match reason {
        SyncConflictReason::BothModified => "bothModified",
        SyncConflictReason::ModifiedDeleted => "modifiedDeleted",
        SyncConflictReason::CaseCollision => "caseCollision",
        SyncConflictReason::UnicodeCollision => "unicodeCollision",
        SyncConflictReason::InvalidName => "invalidName",
    }
}

pub(crate) fn conflictOf(text: &str) -> SyncConflictReason {
    match text {
        "modifiedDeleted" => SyncConflictReason::ModifiedDeleted,
        "caseCollision" => SyncConflictReason::CaseCollision,
        "unicodeCollision" => SyncConflictReason::UnicodeCollision,
        "invalidName" => SyncConflictReason::InvalidName,
        _ => SyncConflictReason::BothModified,
    }
}

/// 把远端版本读下来存入 `conflicts/`（经 SFTP；冲突通常很少）。
async fn saveRemoteCopies(hub: &RemoteHub, hostId: &str, root: &str, conflictsDir: &std::path::Path, rels: &[String]) {
    let Ok(link) = hub.sftpLink(hostId).await else { return };
    for rel in rels {
        let path = format!("{}/{}", root.trim_end_matches('/'), rel);
        let _ = super::pack::copyRemoteFile(&link, &path, &conflictsDir.join(rel)).await;
    }
}

/// 解决「两端都改动」：摘要相同视为已收敛；文本文件且基准内容在库时尝试三方自动合并；其余登记冲突并保存远端版本。
async fn resolveBoths(hub: &RemoteHub, rt: &Arc<Runtime>, hostId: &str, root: &str, plan: &mut Plan, prefer: Option<SyncSide>) -> Result<(), RemoteError> {
    if plan.boths.is_empty() {
        return Ok(());
    }
    let files: Vec<String> = plan.boths.iter().filter(|(_, r, _, _)| r.kind == EntryKind::File).map(|(rel, ..)| rel.clone()).collect();
    let remoteHashes = hashPaths(hub, hostId, root, &files).await?;
    let localRoot = rt.root();
    let ctx = Arc::new(LandCtx { root: localRoot.clone(), conflictsDir: rt.dir.join("conflicts"), trash: LocalTrash::new(&rt.dir, SyncTrashReason::Overwrite), base: BaseStore::new(&rt.dir), caseInsensitive: rt.caseInsensitive, windows: cfg!(windows) });
    let boths = std::mem::take(&mut plan.boths);
    // 先在阻塞线程批量算本机摘要并把两端已一致的基准内容入库，避免在 Tokio 异步线程上同步读盘或跨 SFTP 持写锁。
    let toHash: Vec<(String, Entry, Option<String>)> = boths
        .iter()
        .map(|(rel, remote, local, _)| {
            let rSha = if remote.kind == EntryKind::Link {
                remote.linkTarget.as_ref().map(|t| super::localScan::sha256Bytes(format!("link:{t}").as_bytes()))
            } else {
                remoteHashes.get(rel).cloned()
            };
            (rel.clone(), local.clone(), rSha)
        })
        .collect();
    let (hashRoot, hashCtx) = (localRoot.clone(), ctx.clone());
    let hashed = tokio::task::spawn_blocking(move || {
        toHash
            .into_iter()
            .map(|(rel, local, rSha)| {
                let lSha = hashEntry(&hashRoot, &rel, &local);
                if rSha.is_some() && rSha == lSha
                    && let Some(sha) = &lSha
                {
                    hashCtx.base.capture(&hashRoot.join(&rel), sha);
                }
                (rSha, lSha)
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "本机摘要计算异常"))?;
    let mut copies = Vec::new();
    for ((rel, remote, local, row), (rSha, lSha)) in boths.into_iter().zip(hashed) {
        if rSha.is_some() && rSha == lSha {
            let mut r = row.unwrap_or_else(|| FileRow::new(&rel, remote.kind.text()));
            r.kind = remote.kind.text().to_owned();
            r.baseSha = lSha;
            r.size = remote.size as i64;
            r.mode = remote.mode as i64;
            r.linkTarget = remote.linkTarget.clone();
            (r.localMtime, r.localSize, r.remoteMtime, r.remoteSize) = (Some(local.mtimeMs), Some(local.size as i64), Some(remote.mtimeMs), Some(remote.size as i64));
            (r.pushState, r.pushAt, r.conflictState, r.conflictAt, r.hold, r.origin) = ("none".to_owned(), None, "none".to_owned(), None, false, "both".to_owned());
            plan.touches.push(r);
            continue;
        }
        // 以远端为准的首次对齐：内容不同就强制拉取（本机旧版本进回收目录），不尝试合并
        if prefer == Some(SyncSide::Remote) && row.is_none() {
            plan.pulls.push(PullItem { rel, entry: remote, row, force: true });
            continue;
        }
        // 以本机为准的对齐：内容不同时保留本机版本进入待推回，并记录本轮观察到的远端基线（不尝试合并也不进冲突）
        if prefer == Some(SyncSide::Local) {
            plan.pushes.push((rel, SyncChangeKind::Modified, Some(local), Some(Some(remote)), row));
            continue;
        }
        match tryMerge(hub, rt, &ctx, hostId, root, (&rel, &remote, &local), (row.as_ref(), rSha.as_deref(), lSha.as_deref())).await {
            Some(merged) => {
                rt.recordMerge(&rel, merged.added, merged.removed);
                plan.touches.push(mergedRow(rt, &rel, row, &remote, &merged));
            }
            None => {
                copies.push(rel.clone());
                plan.conflicts.push((rel, SyncConflictReason::BothModified, row, Some(local), Some(remote)));
            }
        }
    }
    let trashCtx = ctx.clone();
    let _ = tokio::task::spawn_blocking(move || trashCtx.trash.finish()).await;
    saveRemoteCopies(hub, hostId, root, &rt.dir.join("conflicts"), &copies).await;
    Ok(())
}

/// 尝试自动合并一个两端都改动的文件：须是普通文本文件、两端都不超过上限、基准内容在库，且两侧改动不重叠。
async fn tryMerge(hub: &RemoteHub, rt: &Arc<Runtime>, ctx: &Arc<LandCtx>, hostId: &str, root: &str, file: (&str, &Entry, &Entry), shas: (Option<&FileRow>, Option<&str>, Option<&str>)) -> Option<Merged> {
    let ((rel, remote, local), (row, rSha, lSha)) = (file, shas);
    if remote.kind != EntryKind::File || local.kind != EntryKind::File || remote.size > mergeMax || local.size > mergeMax {
        return None;
    }
    let (baseSha, rSha, lSha) = (row?.baseSha.clone()?, rSha?.to_owned(), lSha?.to_owned());
    let link = hub.sftpLink(hostId).await.ok()?;
    let remoteBytes = super::pack::readRemoteFile(&link, &format!("{}/{}", root.trim_end_matches('/'), rel), mergeMax + 1).await.ok()?;
    if super::localScan::sha256Bytes(&remoteBytes) != rSha {
        return None;
    }
    let (c, rel, mode, abs) = (ctx.clone(), rel.to_owned(), local.mode, rt.root().join(rel));
    let outcome = tokio::task::spawn_blocking(move || {
        let localBytes = std::fs::read(abs).ok().filter(|b| super::localScan::sha256Bytes(b) == lSha)?;
        c.mergeAndLand(&rel, &baseSha, &localBytes, &remoteBytes, mode)
    })
    .await
    .ok()??;
    match outcome {
        Outcome::Merged(m) => Some(m),
        _ => None,
    }
}

/// 合并落盘后的记录：基准取被合入的远端版本，合并结果作为本机改动待推回；命中信任门的路径照常进入待审。
fn mergedRow(rt: &Runtime, rel: &str, row: Option<FileRow>, remote: &Entry, merged: &Merged) -> FileRow {
    let mut r = row.unwrap_or_else(|| FileRow::new(rel, "file"));
    let existed = r.baseSha.is_some();
    r.kind = "file".to_owned();
    r.baseSha = Some(merged.remoteSha.clone());
    (r.size, r.mode, r.linkTarget) = (remote.size as i64, remote.mode as i64, None);
    (r.localMtime, r.localSize) = (Some(merged.landed.mtimeMs), Some(merged.landed.size as i64));
    (r.remoteMtime, r.remoteSize) = (Some(remote.mtimeMs), Some(remote.size as i64));
    (r.origin, r.conflictState, r.hold) = ("both".to_owned(), "none".to_owned(), false);
    r.conflictAt = None;
    if merged.landed.sha == merged.remoteSha {
        (r.pushState, r.pushAt) = ("none".to_owned(), None);
    } else {
        (r.pushState, r.pushAt) = ("modified".to_owned(), Some(nowMs()));
    }
    markReview(rt, &mut r, rel, existed);
    r
}

/// 远端写入的文件命中可执行配置或 Agent 指令名单时标记待审。
fn markReview(rt: &Runtime, r: &mut FileRow, rel: &str, existed: bool) {
    if let Some(category) = rt.trust.classify(rel) {
        r.reviewState = "pending".to_owned();
        r.reviewCategory = Some(if category == SyncReviewCategory::Agent { "agent" } else { "exec" }.to_owned());
        r.reviewKind = Some(kindText(if existed { SyncChangeKind::Modified } else { SyncChangeKind::Added }).to_owned());
        let ts = nowMs();
        r.reviewAt = Some(r.reviewAt.map_or(ts, |prev| ts.max(prev.saturating_add(1))));
    }
}

fn landedRow(item: &PullItem, landed: &Landed, rt: &Runtime) -> FileRow {
    let mut r = item.row.clone().unwrap_or_else(|| FileRow::new(&item.rel, item.entry.kind.text()));
    let existed = item.row.as_ref().is_some_and(|b| b.baseSha.is_some());
    r.kind = item.entry.kind.text().to_owned();
    r.baseSha = Some(landed.sha.clone());
    r.size = landed.size as i64;
    r.mode = item.entry.mode as i64;
    r.linkTarget = item.entry.linkTarget.clone();
    (r.localMtime, r.localSize) = (Some(landed.mtimeMs), Some(landed.size as i64));
    (r.remoteMtime, r.remoteSize) = (Some(item.entry.mtimeMs), Some(item.entry.size as i64));
    (r.origin, r.pushState, r.conflictState, r.hold) = ("remote".to_owned(), "none".to_owned(), "none".to_owned(), false);
    r.pushAt = None;
    r.conflictAt = None;
    markReview(rt, &mut r, &item.rel, existed);
    r
}

struct Applied {
    rows: Vec<FileRow>,
    removes: Vec<String>,
    retry: Vec<String>,
    errors: Vec<String>,
    conflicts: Vec<ConflictItem>,
    pulled: u32,
    deleted: u32,
    touched: Vec<String>,
}

fn collect(rt: &Runtime, items: &[PullItem], mut results: HashMap<String, Outcome>) -> Applied {
    let mut a = Applied { rows: Vec::new(), removes: Vec::new(), retry: Vec::new(), errors: Vec::new(), conflicts: Vec::new(), pulled: 0, deleted: 0, touched: Vec::new() };
    for item in items {
        match results.remove(&item.rel) {
            Some(Outcome::Landed(l)) => {
                a.pulled += 1;
                a.touched.push(item.rel.clone());
                a.rows.push(landedRow(item, &l, rt));
            }
            Some(Outcome::Same(l)) => {
                a.touched.push(item.rel.clone());
                a.rows.push(landedRow(item, &l, rt));
            }
            Some(Outcome::Merged(m)) => {
                rt.recordMerge(&item.rel, m.added, m.removed);
                a.rows.push(mergedRow(rt, &item.rel, item.row.clone(), &item.entry, &m));
            }
            Some(Outcome::Conflict(reason)) => a.conflicts.push((item.rel.clone(), reason, item.row.clone(), None, Some(item.entry.clone()))),
            Some(Outcome::Skipped) => a.rows.push(skippedRow(item)),
            Some(Outcome::Failed(message)) => {
                a.errors.push(message);
                a.retry.push(item.rel.clone());
            }
            None => a.retry.push(item.rel.clone()),
        }
    }
    a
}

/// 被跳过的条目（如 Windows 无法建符号链接）：记下远端状态以免每轮重试。
fn skippedRow(item: &PullItem) -> FileRow {
    let mut r = item.row.clone().unwrap_or_else(|| FileRow::new(&item.rel, item.entry.kind.text()));
    (r.remoteMtime, r.remoteSize) = (Some(item.entry.mtimeMs), Some(item.entry.size as i64));
    r.hold = true;
    r
}

/// 对一批远端改动落盘并更新状态库；返回（成功数，删除数，待重试路径，新增冲突）。
/// 单文件 `WriteQueue(Write)` 写锁下沉到 `LandCtx` 磁盘提交临界区，不再跨 SFTP/tar 网络传输锁住整个根目录。
async fn applyPulls(hub: &RemoteHub, rt: &Arc<Runtime>, hostId: &str, root: &str, plan: &mut Plan, localTools: super::remoteWatch::Tools) -> Result<Applied, RemoteError> {
    let reason = if plan.pulls.is_empty() && !plan.deletes.is_empty() { SyncTrashReason::Delete } else { SyncTrashReason::Overwrite };
    let caseInsensitive = rt.caseInsensitive;
    let collisions = findCollisions(plan.pulls.iter().map(|p| p.rel.as_str()), caseInsensitive);
    let (blocked, pulls): (Vec<PullItem>, Vec<PullItem>) = std::mem::take(&mut plan.pulls).into_iter().partition(|p| collisions.contains_key(&p.rel));
    let ctx = Arc::new(LandCtx { root: rt.root(), conflictsDir: rt.dir.join("conflicts"), trash: LocalTrash::new(&rt.dir, reason), base: BaseStore::new(&rt.dir), caseInsensitive, windows: cfg!(windows) });
    let progress = Arc::new(Progress::default());
    let bytes: u64 = pulls.iter().map(|p| p.entry.size).sum();
    let _transfer = TransferGuard::start(rt, TransferInfo { direction: SyncDirection::Pull, files: pulls.len() as u32, bytes, progress: progress.clone(), started: Instant::now() });
    let env = PullEnv { hub, hostId, root, ctx: ctx.clone(), tools: localTools, progress: &progress };
    let results = pullItems(&env, pulls.clone()).await;
    let mut applied = collect(rt, &pulls, results);
    for p in blocked {
        let reason = collisions[&p.rel];
        applied.conflicts.push((p.rel.clone(), reason, p.row.clone(), None, Some(p.entry.clone())));
    }
    applyDeletes(rt, &ctx, &plan.deletes, &mut applied).await;
    let trashCtx = ctx.clone();
    let _ = tokio::task::spawn_blocking(move || trashCtx.trash.finish()).await;
    drop(_transfer);
    Ok(applied)
}

async fn applyDeletes(rt: &Arc<Runtime>, ctx: &Arc<LandCtx>, deletes: &[FileRow], applied: &mut Applied) {
    for row in deletes {
        let (c, r) = (ctx.clone(), row.clone());
        let rel = row.relPath.clone();
        let outcome = tokio::task::spawn_blocking(move || c.deleteFile(&r.relPath, &r)).await.unwrap_or_else(|_| Outcome::Failed("删除任务异常".to_owned()));
        match outcome {
            Outcome::Landed(_) | Outcome::Same(_) => {
                applied.deleted += 1;
                match rt.trust.classify(&rel) {
                    Some(category) => {
                        let mut t = FileRow::new(&rel, &row.kind);
                        t.reviewState = "pending".to_owned();
                        t.reviewCategory = Some(if category == SyncReviewCategory::Agent { "agent" } else { "exec" }.to_owned());
                        t.reviewKind = Some("deleted".to_owned());
                        let ts = nowMs();
                        t.reviewAt = Some(row.reviewAt.map_or(ts, |prev| ts.max(prev.saturating_add(1))));
                        applied.rows.push(t);
                    }
                    None => applied.removes.push(rel),
                }
            }
            Outcome::Conflict(reason) => applied.conflicts.push((rel, reason, Some(row.clone()), None, None)),
            _ => applied.retry.push(rel),
        }
    }
}

fn pushRow(rel: &str, kind: SyncChangeKind, local: &Option<Entry>, remoteBaseline: Option<Option<&Entry>>, row: Option<FileRow>) -> FileRow {
    let mut r = row.unwrap_or_else(|| FileRow::new(rel, local.as_ref().map_or("file", |e| e.kind.text())));
    if r.pushState == "none" || r.pushState != kindText(kind) {
        r.pushAt = Some(nowMs());
    }
    r.pushState = kindText(kind).to_owned();
    if let Some(e) = local {
        r.localMtime = Some(e.mtimeMs);
        r.localSize = Some(e.size as i64);
        r.mode = e.mode as i64;
        r.kind = e.kind.text().to_owned();
        if remoteBaseline.is_none() && r.remoteMtime.is_none() {
            r.linkTarget = e.linkTarget.clone();
        }
    } else {
        r.localMtime = None;
        r.localSize = None;
    }
    if let Some(baseline) = remoteBaseline {
        r.conflictState = "none".to_owned();
        r.conflictAt = None;
        r.hold = false;
        match baseline {
            Some(re) => {
                r.remoteMtime = Some(re.mtimeMs);
                r.remoteSize = Some(re.size as i64);
                r.linkTarget = re.linkTarget.clone();
            }
            None => {
                r.remoteMtime = None;
                r.remoteSize = None;
                r.baseSha = None;
                r.linkTarget = local.as_ref().and_then(|e| e.linkTarget.clone());
            }
        }
    }
    r.origin = if r.baseSha.is_some() { "both" } else { "local" }.to_owned();
    r
}

/// 一轮同步。调用方须已持有 `rt.op`。
pub(crate) async fn runCycle(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, opts: CycleOptions) -> Result<CycleReport, RemoteError> {
    let _prefer = opts.land.then(|| PreferOnce(rt));
    let (hostId, root) = hostRoot(rt).await;
    if hub.connections.epoch(&hostId).is_none() {
        return Err(disconnected());
    }
    let tools = toolsFor(hub, &hostId).await?;
    let mut dirty = std::mem::take(&mut *rt.dirty.lock());
    let wantHeads = dirty.headCheck || opts.forceHeads;
    if dirty.local.is_empty() && dirty.remote.is_empty() && !dirty.fullLocal && !dirty.fullRemote && !wantHeads {
        return Ok(CycleReport::default());
    }
    if opts.land {
        rt.setState(if rt.st.lock().lastSyncAt.is_none() { SyncState::Initializing } else { SyncState::Syncing });
    }
    let outcome = async {
        // 远端有改动时一律先核对 HEAD：分支切换带来的大批改动先停下让主人选以哪一端为准
        let forceCheck = wantHeads || !dirty.remote.is_empty() || dirty.fullRemote;
        if checkHeads(hub, rt, &hostId, forceCheck).await? {
            rt.requestFull();
            return Ok(CycleReport { paused: true, ..Default::default() });
        }
        let (rview, _) = remoteView(hub, rt, &hostId, &root, &mut dirty).await?;
        let lview = localView(rt, &mut dirty).await;
        process(hub, rt, &hostId, &root, tools, rview, lview, opts).await
    }
    .await;
    if outcome.is_err() {
        rt.requestFull();
    }
    outcome
}

#[allow(clippy::too_many_arguments)]
async fn process(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, hostId: &str, root: &str, tools: super::remoteWatch::Tools, rview: View, lview: View, opts: CycleOptions) -> Result<CycleReport, RemoteError> {
    let fullQuery = rview.isFull() || lview.isFull();
    // 待同步列表按远端视图的覆盖范围刷新：本机视图再全也判断不了远端没扫到的路径
    let remoteCoverage = rview.coverage.clone();
    let coverage: Vec<String> = if fullQuery {
        Vec::new()
    } else {
        rview.coverage.iter().chain(lview.coverage.iter()).cloned().collect()
    };
    let dbRt = rt.clone();
    let rows = tokio::task::spawn_blocking(move || -> Result<HashMap<String, FileRow>, RemoteError> {
        if fullQuery {
            dbRt.db.all()
        } else {
            let mut map = HashMap::new();
            for c in &coverage {
                map.extend(dbRt.db.under(c)?);
            }
            Ok(map)
        }
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "状态库读取异常"))??;
    let (localRules, remoteRules) = {
        let r = rt.rules.lock();
        (r.local.clone(), r.remote.clone())
    };
    let (Some(localRules), Some(remoteRules)) = (localRules, remoteRules) else {
        rt.requestFull();
        return Ok(CycleReport::default());
    };
    let remotePath = rt.binding().remotePath;
    let (prefer, nested) = {
        let st = rt.st.lock();
        (if opts.land { st.prefer } else { None }, super::worktree::nestedDirs(&st, &remotePath))
    };
    let localRoot = rt.root();
    let decisions = tokio::task::spawn_blocking(move || {
        let inputs = Inputs { root: &localRoot, remote: &rview, local: &lview, rows: &rows, localRules: &localRules, remoteRules: &remoteRules, prefer, nested: &nested };
        let list = candidates(&inputs, &HashSet::new());
        let mut forgets = Vec::new();
        let decisions: Vec<Decision> = list
            .iter()
            .map(|rel| {
                let d = decide(&inputs, rel);
                if matches!(d, Decision::Forget) {
                    forgets.push(rel.clone());
                }
                d
            })
            .collect();
        (decisions, forgets)
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "对账任务异常"))?;
    let (decisions, forgets) = decisions;
    let mut plan = aggregate(decisions);
    plan.forgets = forgets;
    if !opts.land {
        return detectOnly(rt, plan, &remoteCoverage).await;
    }
    resolveBoths(hub, rt, hostId, root, &mut plan, prefer).await?;
    let bypass = opts.ignoreBurst;
    let tracked = if !bypass && !plan.deletes.is_empty() {
        let dbRt = rt.clone();
        tokio::task::spawn_blocking(move || dbRt.db.count("WHERE remoteMtime IS NOT NULL") as f64)
            .await
            .unwrap_or(0.0)
    } else {
        0.0
    };
    if !bypass && let Some(burst) = burstOf(rt, &plan, tracked) {
        pauseForBurst(rt, burst, &plan);
        rt.requestFull();
        return Ok(CycleReport { paused: true, ..Default::default() });
    }
    let mut report = CycleReport::default();
    let mut rowsOut: Vec<FileRow> = plan.touches.clone();
    for (rel, kind, local, remoteBaseline, row) in std::mem::take(&mut plan.pushes) {
        rowsOut.push(pushRow(&rel, kind, &local, remoteBaseline.as_ref().map(Option::as_ref), row));
    }
    let mut applied = if plan.pulls.is_empty() && plan.deletes.is_empty() {
        Applied { rows: Vec::new(), removes: Vec::new(), retry: Vec::new(), errors: Vec::new(), conflicts: Vec::new(), pulled: 0, deleted: 0, touched: Vec::new() }
    } else {
        applyPulls(hub, rt, hostId, root, &mut plan, tools).await?
    };
    let mut conflicts = std::mem::take(&mut plan.conflicts);
    conflicts.append(&mut applied.conflicts);
    recordConflicts(rt, &mut rowsOut, &conflicts, &mut report);
    rowsOut.append(&mut applied.rows);
    // 待审名单命中的远端改动，内容已为本机 git 所知（本机从 origin 等取到过）的不再待审
    super::gitTrust::clearKnown(rt, &mut rowsOut).await;
    let mut removes = std::mem::take(&mut plan.forgets);
    removes.append(&mut applied.removes);
    let dbRt = rt.clone();
    tokio::task::spawn_blocking(move || -> Result<(), RemoteError> {
        dbRt.db.putMany(&rowsOut)?;
        dbRt.db.removeMany(&removes)?;
        dbRt.reloadReviews();
        Ok(())
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "状态库写入异常"))??;
    // 已落地（或转为冲突）的远端改动移出待同步列表；失败待重试的路径已重新标脏，由下一轮检测再列出来
    rt.noteIncoming(&remoteCoverage, Vec::new());
    finish(rt, &applied, &mut report);
    Ok(report)
}

/// 后台检测：两端一致的状态、本机改动（待推回）与已不在规则内的记录照常入库；远端改动只记入待同步列表，
/// 不落盘、不合并、不登记冲突，等主人或工具发起同步（设计 §6.2）。
/// 两端都改了的文件不入库（入库的待推回标记在本机改回原样后清不掉，会变成假冲突），由待推回清单从待同步列表并入（`resolve::pending`）。
async fn detectOnly(rt: &Arc<Runtime>, plan: Plan, remoteCoverage: &[String]) -> Result<CycleReport, RemoteError> {
    let mut found: Vec<(String, Incoming)> = plan
        .pulls
        .iter()
        .map(|p| (p.rel.clone(), if p.row.as_ref().is_some_and(|r| r.baseSha.is_some()) { Incoming::Modified(p.entry.size) } else { Incoming::Added(p.entry.size) }))
        .collect();
    found.extend(plan.deletes.iter().map(|r| (r.relPath.clone(), Incoming::Deleted)));
    let listed = |row: &Option<FileRow>| row.as_ref().is_some_and(|r| r.pushState != "none");
    found.extend(plan.boths.iter().map(|(rel, _, _, row)| (rel.clone(), Incoming::Both { listed: listed(row) })));
    found.extend(plan.conflicts.iter().map(|(rel, _, row, ..)| (rel.clone(), Incoming::Both { listed: listed(row) })));
    let mut rows = plan.touches;
    rows.extend(plan.pushes.into_iter().map(|(rel, kind, local, remoteBaseline, row)| pushRow(&rel, kind, &local, remoteBaseline.as_ref().map(Option::as_ref), row)));
    let removes = plan.forgets;
    let dbRt = rt.clone();
    tokio::task::spawn_blocking(move || -> Result<(), RemoteError> {
        let touched = !rows.is_empty() || !removes.is_empty();
        dbRt.db.putMany(&rows)?;
        dbRt.db.removeMany(&removes)?;
        // 待审记录的基准可能随之改变，内存里的待审列表（信任门卡片与界面的版本标记）要跟着库刷新
        if touched {
            dbRt.reloadReviews();
        }
        Ok(())
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "状态库写入异常"))??;
    rt.noteIncoming(remoteCoverage, found);
    {
        let mut st = rt.st.lock();
        if st.pause.is_none() {
            st.state = SyncState::Idle;
            st.error = None;
        }
    }
    rt.emit();
    Ok(CycleReport::default())
}

fn recordConflicts(rt: &Arc<Runtime>, rows: &mut Vec<FileRow>, conflicts: &[ConflictItem], report: &mut CycleReport) {
    let mut attention = None;
    for (rel, reason, row, local, remote) in conflicts {
        rows.push(conflictRow(rel, *reason, row.clone(), local, remote));
        report.conflicts += 1;
        if matches!(reason, SyncConflictReason::CaseCollision | SyncConflictReason::UnicodeCollision) {
            attention = Some(format!("文件名“{rel}”与已有文件仅大小写或 Unicode 形式不同，已暂停，请处理后继续"));
        }
    }
    if let Some(message) = attention
        && !rt.isPaused()
    {
        rt.setPause(SyncPause { kind: SyncPauseKind::Attention, message, burst: None, head: None });
    }
}

fn finish(rt: &Arc<Runtime>, applied: &Applied, report: &mut CycleReport) {
    report.pulled = applied.pulled;
    report.touched = applied.touched.clone();
    report.deleted = applied.deleted;
    report.retry += applied.retry.len() as u32;
    if !applied.retry.is_empty() {
        rt.markDirtyRemote(applied.retry.clone());
    }
    {
        let mut st = rt.st.lock();
        st.prefer = None;
        st.error = applied.errors.first().cloned();
        if st.pause.is_none() {
            st.state = SyncState::Idle;
            st.lastSyncAt = Some(nowMs());
        }
    }
    rt.emit();
}

/// 把 `changeKind` 暴露给解决动作模块使用。
pub(crate) fn kindFrom(text: Option<&str>) -> SyncChangeKind {
    changeKind(text)
}
