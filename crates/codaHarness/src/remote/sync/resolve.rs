//! 暂停、冲突与待审的处理动作，回收目录的列出与恢复，待推回与差异查看（设计 §6.4、§6.6、§6.8）。

use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::cycle::{CycleOptions, Held, kindFrom, runCycle};
use super::db::FileRow;
use super::landing::{LandCtx, Outcome};
use super::localScan::{hashEntry, statLocal};
use super::model::nowMs;
use super::push::{listRemoteTrash, restoreRemoteBatch};
use super::runtime::{Incoming, Runtime};
use super::trash::{LocalTrash, findBatch, latestVersion, listLocal};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

const diffMax: usize = 256 * 1024;

fn notFound(what: &str) -> RemoteError {
    RemoteError::notFound("FILE_NOT_FOUND", format!("{what}不存在"))
}

// ---- 暂停 ----

/// 处理熔断与分支切换的停顿。同步只由主人发起：「继续同步」「排除后继续」「以远端 / 本机为准」都在这里立即同步一次，
/// 「跳过这批」只记下不拉取的路径、恢复检测。
pub(crate) async fn resolvePause(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, request: SyncResolvePauseRequest) -> Result<(), RemoteError> {
    let _op = rt.op.lock().await;
    // 只答复等主人确认的停顿；主人停止与目录占用要在状态条「恢复同步」，不能借这里绕过去同步
    let kind = match rt.st.lock().pause.as_ref().map(|p| p.kind) {
        Some(kind @ (SyncPauseKind::Burst | SyncPauseKind::Head | SyncPauseKind::Attention)) => kind,
        Some(SyncPauseKind::User | SyncPauseKind::Lock) => return Err(RemoteError::conflict("NOT_PAUSED", "同步已停止或目录不可用，请先恢复同步")),
        None => return Err(RemoteError::conflict("NOT_PAUSED", "这条同步当前没有等待确认的停顿")),
    };
    if request.action == SyncPauseAction::StayPaused {
        return Ok(());
    }
    if request.action == SyncPauseAction::Undo {
        if kind != SyncPauseKind::Burst {
            return Err(RemoteError::bad("当前没有等待确认的批次"));
        }
        undoHeld(rt)?;
        rt.clearPause();
        if hub.connections.epoch(&rt.binding().hostId).is_none() {
            rt.setState(SyncState::Offline);
        }
        rt.requestFull();
        return Ok(());
    }
    // 其余动作都要立即同步一次：先确认连着主机，再改规则与停顿，免得离线时卡片被清掉却什么也没同步
    if hub.connections.epoch(&rt.binding().hostId).is_none() {
        return Err(RemoteError::conflict("NOT_CONNECTED", "主机尚未连接"));
    }
    let ignoreBurst = match request.action {
        SyncPauseAction::Exclude => {
            addExcludes(hub, rt, &request.rules)?;
            false
        }
        SyncPauseAction::PreferRemote | SyncPauseAction::PreferLocal => {
            rt.st.lock().prefer = Some(if request.action == SyncPauseAction::PreferRemote { SyncSide::Remote } else { SyncSide::Local });
            // 分支切换卡就是这一批的确认，不再二次熔断
            true
        }
        _ => kind == SyncPauseKind::Burst,
    };
    rt.clearPause();
    rt.requestFull();
    runCycle(hub, rt, CycleOptions::landing(ignoreBurst)).await?;
    Ok(())
}

fn addExcludes(hub: &RemoteHub, rt: &Arc<Runtime>, rules: &[String]) -> Result<(), RemoteError> {
    if rules.is_empty() {
        return Err(RemoteError::bad("请提供要加入排除的规则"));
    }
    if super::rules::firstInvalidRule(rules).is_some() {
        return Err(RemoteError::bad("排除规则语法无效"));
    }
    let mut binding = rt.binding();
    for rule in rules {
        if !binding.filter.exclude.contains(rule) {
            binding.filter.exclude.push(rule.clone());
        }
    }
    hub.sync.store.put(binding.clone())?;
    *rt.binding.lock() = binding;
    let mut cache = rt.rules.lock();
    (cache.local, cache.remote) = (None, None);
    Ok(())
}

/// 「跳过这批」：被搁置的批次整批不同步。远端新增的版本记为已拒绝（远端再变化前不再提示），
/// 远端删除的文件在本机保留并进入「待推回」（可经推回在远端恢复）。
fn undoHeld(rt: &Arc<Runtime>) -> Result<(), RemoteError> {
    let held: Vec<Held> = std::mem::take(&mut rt.st.lock().heldBatch);
    if held.is_empty() {
        return Err(RemoteError::bad("这批改动已不在待确认队列中（可能已跳过），请重新同步"));
    }
    let mut rows = Vec::new();
    for h in held {
        let mut row = rt.db.get(&h.rel)?.unwrap_or_else(|| FileRow::new(&h.rel, "file"));
        match (h.kind, h.remote) {
            (SyncBurstKind::Add, Some(entry)) => {
                row.hold = true;
                (row.remoteMtime, row.remoteSize) = (Some(entry.mtimeMs), Some(entry.size as i64));
            }
            _ => {
                (row.remoteMtime, row.remoteSize, row.baseSha) = (None, None, None);
                (row.pushState, row.pushAt) = ("added".to_owned(), Some(nowMs()));
            }
        }
        rows.push(row);
    }
    rt.db.putMany(&rows)
}

// ---- 冲突 ----

pub(crate) async fn resolveConflict(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, request: SyncResolveConflictRequest) -> Result<(), RemoteError> {
    let _op = rt.op.lock().await;
    let mut row = rt.db.get(&request.relPath)?.filter(FileRow::hasConflict).ok_or_else(|| notFound("该冲突"))?;
    let conflictFile = rt.dir.join("conflicts").join(&request.relPath);
    match request.action {
        SyncConflictAction::KeepLocal | SyncConflictAction::Resolved => {
            keepLocal(&mut row, rt);
            rt.db.put(&row)?;
        }
        SyncConflictAction::TakeRemote => takeRemote(hub, rt, row, &conflictFile).await?,
    }
    let _ = std::fs::remove_file(&conflictFile);
    rt.emit();
    rt.wake.notify_one();
    Ok(())
}

fn keepLocal(row: &mut FileRow, rt: &Runtime) {
    let present = statLocal(&rt.root(), &row.relPath).ok().flatten().is_some();
    row.conflictState = "none".to_owned();
    row.conflictAt = None;
    if matches!(row.pushState.as_str(), "none") || !present {
        row.pushState = if !present { "deleted" } else if row.remoteMtime.is_some() { "modified" } else { "added" }.to_owned();
        row.pushAt = Some(nowMs());
    }
    if row.remoteMtime.is_none() {
        row.baseSha = None;
    }
}

async fn takeRemote(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, row: FileRow, conflictFile: &Path) -> Result<(), RemoteError> {
    let b = rt.binding();
    let ctx = landCtx(rt, SyncTrashReason::Overwrite);
    if row.remoteMtime.is_none() {
        // 远端已删除：采纳远端 = 删除本机文件（先入回收目录）
        let (c, r) = (ctx.clone(), row.clone());
        let outcome = tokio::task::spawn_blocking(move || {
            let mut forced = r.clone();
            forced.pushState = "none".to_owned();
            forced.localMtime = None;
            c.deleteFile(&r.relPath, &forced)
        })
        .await
        .map_err(|_| RemoteError::new(500, None, "删除任务异常"))?;
        ctx.trash.finish();
        if matches!(outcome, Outcome::Failed(_) | Outcome::Skipped) {
            return Err(RemoteError::new(500, None, "无法删除本机文件"));
        }
        return rt.db.removeMany(&[row.relPath]);
    }
    // 冲突副本缺失时先把远端版本流式取到 conflicts/，再从文件落盘（不整块读入内存）
    if !conflictFile.is_file() {
        let link = hub.sftpLink(&b.hostId).await?;
        super::pack::copyRemoteFile(&link, &format!("{}/{}", b.remotePath.trim_end_matches('/'), row.relPath), conflictFile).await?;
    }
    let (c, r, mode, source) = (ctx.clone(), row.clone(), row.mode as u32, conflictFile.to_path_buf());
    let outcome = tokio::task::spawn_blocking(move || match std::fs::File::open(&source) {
        Ok(mut file) => c.landFile(&r.relPath, Some(&r), mode, true, &mut file),
        Err(e) => Outcome::Failed(e.to_string()),
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "落盘任务异常"))?;
    ctx.trash.finish();
    match outcome {
        Outcome::Landed(l) | Outcome::Same(l) => {
            let mut n = row;
            (n.baseSha, n.size, n.localMtime, n.localSize) = (Some(l.sha), l.size as i64, Some(l.mtimeMs), Some(l.size as i64));
            (n.conflictState, n.conflictAt, n.pushState, n.pushAt, n.hold) = ("none".to_owned(), None, "none".to_owned(), None, false);
            rt.db.put(&n)
        }
        Outcome::Conflict(_) => Err(RemoteError::conflict("INVALID_NAME", "该文件名在本机无法落盘，请改用「保留本机」")),
        _ => Err(RemoteError::new(500, None, "采纳远端版本失败")),
    }
}

fn landCtx(rt: &Runtime, reason: SyncTrashReason) -> Arc<LandCtx> {
    Arc::new(LandCtx { root: rt.root(), conflictsDir: rt.dir.join("conflicts"), trash: LocalTrash::new(&rt.dir, reason), base: super::base::BaseStore::new(&rt.dir), caseInsensitive: rt.caseInsensitive, windows: cfg!(windows) })
}

// ---- 待审 ----

pub(crate) async fn approve(rt: &Arc<Runtime>, request: SyncApproveRequest) -> Result<SyncApproveResult, RemoteError> {
    if request.items.is_empty() || request.items.iter().any(|i| i.relPath.trim().is_empty() || i.version.trim().is_empty()) {
        return Err(RemoteError::bad("请提供要确认的待审项及版本标记"));
    }
    let _op = rt.op.lock().await;
    let dbRt = rt.clone();
    let items = request.items;
    let (approved, stale) = tokio::task::spawn_blocking(move || -> Result<(Vec<String>, Vec<String>), RemoteError> {
        let byRel: HashMap<String, FileRow> = dbRt.db.reviews()?.into_iter().map(|r| (r.relPath.clone(), r)).collect();
        let (mut seen, mut update, mut remove, mut approved, mut stale) = (HashSet::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for item in items {
            if !seen.insert(item.relPath.clone()) {
                continue;
            }
            let Some(row) = byRel.get(&item.relPath) else {
                continue;
            };
            if super::runtime::reviewVersion(row) != item.version {
                stale.push(item.relPath);
                continue;
            }
            let mut r = row.clone();
            r.reviewState = "none".to_owned();
            (r.reviewCategory, r.reviewKind, r.reviewAt) = (None, None, None);
            if r.baseSha.is_none() && r.remoteMtime.is_none() && r.localMtime.is_none() && r.pushState == "none" {
                remove.push(r.relPath.clone());
            } else {
                update.push(r);
            }
            approved.push(item.relPath);
        }
        if !approved.is_empty() {
            dbRt.db.putMany(&update)?;
            dbRt.db.removeMany(&remove)?;
            dbRt.reloadReviews();
        }
        Ok((approved, stale))
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "待审确认任务异常"))??;
    if !approved.is_empty() {
        rt.emit();
    }
    Ok(SyncApproveResult { status: rt.snapshot(), approved, stale })
}

// ---- 回收目录 ----

pub(crate) async fn listTrash(hub: &RemoteHub, rt: &Arc<Runtime>) -> Result<Vec<SyncTrashBatch>, RemoteError> {
    let mut out = listLocal(&rt.dir);
    let b = rt.binding();
    if hub.connections.epoch(&b.hostId).is_some()
        && let Ok(remote) = listRemoteTrash(hub, &b.hostId, &rt.id).await
    {
        for (batchId, at, reason, files, bytes, samples) in remote {
            let reason = match reason.as_str() {
                "delete" => SyncTrashReason::Delete,
                "initial" => SyncTrashReason::Initial,
                _ => SyncTrashReason::Overwrite,
            };
            out.push(SyncTrashBatch { batchId, side: SyncSide::Remote, at, reason, files, bytes, samples });
        }
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.at));
    Ok(out)
}

pub(crate) async fn restoreTrash(hub: &RemoteHub, rt: &Arc<Runtime>, batchId: &str) -> Result<u32, RemoteError> {
    let _op = rt.op.lock().await;
    if let Some((dir, meta)) = findBatch(&rt.dir, batchId) {
        let n = restoreLocal(rt, &dir, &meta)?;
        let _ = std::fs::remove_dir_all(&dir);
        rt.requestFull();
        return Ok(n);
    }
    let b = rt.binding();
    // 部分恢复失败时已有文件落回原位，同样要对账。
    let restored = restoreRemoteBatch(hub, &b.hostId, &b.remotePath, &rt.id, batchId).await;
    rt.requestFull();
    restored
}

fn restoreLocal(rt: &Arc<Runtime>, dir: &Path, meta: &super::trash::TrashMeta) -> Result<u32, RemoteError> {
    let root = rt.root();
    let undo = LocalTrash::new(&rt.dir, SyncTrashReason::Overwrite);
    let mut rows = Vec::new();
    let mut restored = 0;
    for (rel, _) in &meta.files {
        let (from, to) = (dir.join("files").join(rel), root.join(rel));
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|_| RemoteError::new(500, None, "无法创建本机目录"))?;
        }
        if to.exists() {
            let _ = undo.keep(rel, &to);
        }
        let temp = to.with_file_name(format!("{}{}", super::rules::tempPrefix, uuid::Uuid::new_v4().simple()));
        std::fs::copy(&from, &temp).and_then(|_| std::fs::rename(&temp, &to)).map_err(|_| RemoteError::new(500, None, "恢复本机文件失败"))?;
        restored += 1;
        rows.push(restoredRow(rt, rel));
    }
    for rel in &meta.added {
        let abs = root.join(rel);
        if abs.exists() {
            let _ = undo.remove(rel, &abs);
            restored += 1;
        }
        let mut row = rt.db.get(rel)?.unwrap_or_else(|| FileRow::new(rel, "file"));
        (row.hold, row.baseSha, row.localMtime, row.localSize, row.pushState) = (true, None, None, None, "none".to_owned());
        rows.push(row);
    }
    undo.finish();
    rt.db.putMany(&rows)?;
    Ok(restored)
}

/// 恢复旧版本后的记录：以恢复出的内容为本机基准，远端这个新版本记为已拒绝。
fn restoredRow(rt: &Runtime, rel: &str) -> FileRow {
    let root = rt.root();
    let mut row = rt.db.get(rel).ok().flatten().unwrap_or_else(|| FileRow::new(rel, "file"));
    if let Some(e) = statLocal(&root, rel).ok().flatten() {
        row.baseSha = hashEntry(&root, rel, &e);
        (row.localMtime, row.localSize, row.size) = (Some(e.mtimeMs), Some(e.size as i64), e.size as i64);
        row.pushState = "none".to_owned();
        if row.remoteMtime.is_none() {
            row.baseSha = None;
            (row.pushState, row.pushAt) = ("added".to_owned(), Some(nowMs()));
        }
        row.hold = row.remoteMtime.is_some();
    }
    row
}

// ---- 待推回与差异 ----

const pendingMax: usize = 500;

pub(crate) fn pending(rt: &Runtime) -> SyncPending {
    // 界面拿到的待审版本标记要和确认时按库现算的一致，先按库刷新内存列表（同信任门卡片）
    rt.reloadReviews();
    let rows = rt.db.pushes().unwrap_or_default();
    let listed: HashSet<String> = rows.iter().map(|r| r.relPath.clone()).collect();
    let mut pushes: Vec<SyncChange> = rows
        .into_iter()
        .take(pendingMax)
        .map(|r| SyncChange { size: (r.pushState != "deleted").then_some(r.localSize.unwrap_or(0).max(0) as u64), kind: kindFrom(Some(&r.pushState)), at: r.pushAt.unwrap_or(0), relPath: r.relPath })
        .collect();
    let mut truncated = listed.len() > pendingMax;
    // 两端都改了的文件不入库，等同步时合并；合并结果随推回发往远端，所以本机这一侧同样列为待推回（推回授权卡据此列出）
    let boths: Vec<String> = rt.st.lock().incoming.iter().filter(|(rel, kind)| matches!(kind, Incoming::Both { .. }) && !listed.contains(*rel)).map(|(rel, _)| rel.clone()).collect();
    truncated |= pushes.len() + boths.len() > pendingMax;
    let root = rt.root();
    for rel in boths.into_iter().take(pendingMax.saturating_sub(pushes.len())) {
        let local = statLocal(&root, &rel).ok().flatten();
        let kind = if local.is_some() { SyncChangeKind::Modified } else { SyncChangeKind::Deleted };
        pushes.push(SyncChange { size: local.as_ref().map(|e| e.size), kind, at: local.map_or(0, |e| e.mtimeMs), relPath: rel });
    }
    SyncPending { pushes, reviews: rt.reviews.lock().clone(), truncated, remoteHead: None }
}

/// 列出待推回与待审，并给待审项标出远端是否已提交（远端工作区与 `HEAD` 一致、内容仍是落地时的版本），
/// 供界面把「远端已提交」与「远端未提交」分开确认。主机未连接或远端不是 git 工作树时不标。
pub(crate) async fn pendingWithOrigins(hub: &RemoteHub, rt: &Arc<Runtime>) -> SyncPending {
    let mut out = pending(rt);
    let b = rt.binding();
    if out.reviews.is_empty() || hub.connections.epoch(&b.hostId).is_none() {
        return out;
    }
    let paths: Vec<String> = out.reviews.iter().take(pendingMax).map(|r| r.relPath.clone()).collect();
    let script = format!(
        "cd -- {} || exit 3\n[ -e .git ] || exit 0\nprintf 'G\\t%s\\t%s\\n' \"$(git rev-parse -q --verify HEAD 2>/dev/null)\" \"$(git symbolic-ref -q --short HEAD 2>/dev/null)\"\nxargs -0 -r git --literal-pathspecs status --porcelain=v1 -z -uall -- 2>/dev/null\nexit 0\n",
        super::super::remoteShell::shellQuote(&b.remotePath)
    );
    let stdin: Vec<u8> = paths.iter().flat_map(|p| p.bytes().chain(std::iter::once(0))).collect();
    let Ok(raw) = super::remoteScan::runSh(hub, &b.hostId, &script, Some(stdin), std::time::Duration::from_secs(30)).await else { return out };
    let Some(end) = raw.iter().position(|c| *c == b'\n').filter(|_| raw.starts_with(b"G\t")) else { return out };
    let header = String::from_utf8_lossy(&raw[2..end]).into_owned();
    let (commit, branch) = header.split_once('\t').unwrap_or((header.as_str(), ""));
    if commit.len() < 7 {
        return out;
    }
    out.remoteHead = Some(GitHead { commit: commit.to_owned(), branch: Some(branch.trim().to_owned()).filter(|b| !b.is_empty()) });
    let dirty: HashSet<String> = super::gitLocal::parseStatusZ(&raw[end + 1..]).into_iter().collect();
    let shas: HashMap<String, Option<String>> = rt.db.reviews().unwrap_or_default().into_iter().map(|r| (r.relPath, r.baseSha)).collect();
    let clean: Vec<String> = out.reviews.iter().filter(|r| r.kind != SyncChangeKind::Deleted && paths.contains(&r.relPath) && !dirty.contains(&r.relPath)).map(|r| r.relPath.clone()).collect();
    let remote = super::remoteScan::hashPaths(hub, &b.hostId, &b.remotePath, &clean).await.unwrap_or_default();
    for item in out.reviews.iter_mut().filter(|r| paths.contains(&r.relPath)) {
        item.committed = Some(!dirty.contains(&item.relPath) && (item.kind == SyncChangeKind::Deleted || remote.get(&item.relPath).is_some_and(|sha| shas.get(&item.relPath).is_some_and(|s| s.as_deref() == Some(sha.as_str())))));
    }
    out
}

fn textOf(bytes: &[u8]) -> (Option<String>, bool, bool) {
    let truncated = bytes.len() > diffMax;
    let part = &bytes[..bytes.len().min(diffMax)];
    if part.contains(&0) {
        return (None, true, truncated);
    }
    match std::str::from_utf8(part) {
        Ok(t) => (Some(t.to_owned()), false, truncated),
        Err(e) if truncated && e.valid_up_to() > part.len().saturating_sub(4) => (Some(String::from_utf8_lossy(&part[..e.valid_up_to()]).into_owned()), false, true),
        Err(_) => (None, true, truncated),
    }
}

pub(crate) async fn diff(hub: &RemoteHub, rt: &Arc<Runtime>, request: SyncDiffRequest) -> Result<SyncDiff, RemoteError> {
    if !super::names::validRelPath(&request.relPath) {
        return Err(RemoteError::bad("路径无效"));
    }
    let rel = &request.relPath;
    let local = std::fs::read(rt.root().join(rel)).ok();
    let (beforeLabel, afterLabel, before, after) = match request.source {
        SyncDiffSource::Conflict => ("本机版本", "远端版本", local, std::fs::read(rt.dir.join("conflicts").join(rel)).ok()),
        SyncDiffSource::Review => ("同步前的本机版本", "同步后的当前版本", latestVersion(&rt.dir, rel).and_then(|p| std::fs::read(p).ok()), local),
        SyncDiffSource::Push => {
            let b = rt.binding();
            let remote = match hub.sftpLink(&b.hostId).await {
                Ok(link) => super::pack::readRemoteFile(&link, &format!("{}/{}", b.remotePath.trim_end_matches('/'), rel), diffMax as u64 + 1).await.ok(),
                Err(_) => None,
            };
            ("远端当前版本", "本机待推回版本", remote, local)
        }
    };
    let (beforeText, binB, trB) = before.as_deref().map_or((None, false, false), textOf);
    let (afterText, binA, trA) = after.as_deref().map_or((None, false, false), textOf);
    Ok(SyncDiff { relPath: request.relPath, beforeLabel: beforeLabel.to_owned(), afterLabel: afterLabel.to_owned(), binary: binB || binA, truncated: trB || trA, before: beforeText, after: afterText })
}
