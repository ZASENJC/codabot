//! 工作树跟随（设计 §6.1、`H-D21`）：同步绑定的 `remotePath` 始终是当前同步的工作树，`repoRoot` 记主工作树。
//! `HEAD` 检查时顺带列出远端仓库的工作树（同一条 `exec`），绑定后新出现的标为「新」；切换时先确认本机没有未推回的改动，
//! 再改路径、按远端摘要把内容相同的文件记为已一致（不传输），跑一轮以远端为准的对账，最后让本机 git 的 `HEAD` 跟到同一提交。

use super::super::remoteShell::shellQuote;
use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::cycle::{CycleOptions, runCycle};
use super::db::FileRow;
use super::gitLocal;
use super::handoff::pushPending;
use super::heads::checkHeads;
use super::model::EntryKind;
use super::remoteScan::{hashPaths, remoteHead, runSh, scanRemote};
use super::runtime::{RtState, Runtime};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

/// `git worktree list --porcelain` 的一项。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RemoteWorktree {
    pub path: String,
    pub commit: Option<String>,
    pub branch: Option<String>,
    pub main: bool,
    pub bare: bool,
    pub locked: bool,
    pub prunable: bool,
}

/// 一次探测：当前目录的真实路径、`HEAD` 与仓库的全部工作树。
pub(crate) struct Probe {
    pub real: String,
    pub head: Option<GitHead>,
    pub worktrees: Vec<RemoteWorktree>,
}

const knownKey: &str = "knownWorktrees";

fn cleanPath(raw: &str) -> Option<String> {
    let path = if raw.len() > 1 { raw.trim_end_matches('/') } else { raw };
    (path.starts_with('/') && !path.chars().any(char::is_control)).then(|| path.to_owned())
}

/// 解析 `git worktree list --porcelain`：各项以空行分隔，第一项是主工作树（或裸仓库）。
pub(crate) fn parsePorcelain(text: &str) -> Vec<RemoteWorktree> {
    let mut out: Vec<RemoteWorktree> = Vec::new();
    let mut current: Option<RemoteWorktree> = None;
    for line in text.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            out.extend(current.take());
            current = cleanPath(path).map(|path| RemoteWorktree { path, ..RemoteWorktree::default() });
            continue;
        }
        let Some(item) = current.as_mut() else { continue };
        if let Some(commit) = line.strip_prefix("HEAD ") {
            item.commit = Some(commit.trim().to_owned()).filter(|c| c.len() >= 7 && c.bytes().all(|b| b.is_ascii_hexdigit()));
        } else if let Some(branch) = line.strip_prefix("branch ") {
            item.branch = Some(branch.strip_prefix("refs/heads/").unwrap_or(branch).to_owned()).filter(|b| !b.chars().any(char::is_control));
        } else if line == "bare" {
            item.bare = true;
        } else if line == "locked" || line.starts_with("locked ") {
            item.locked = true;
        } else if line == "prunable" || line.starts_with("prunable ") {
            item.prunable = true;
        } else if line.is_empty() {
            out.extend(current.take());
        }
    }
    out.extend(current);
    if let Some(first) = out.first_mut() {
        first.main = true;
    }
    out
}

/// 在 `dir` 里探测：不是 git 工作树（或目录不存在）时为 `None`。
pub(crate) async fn probe(hub: &RemoteHub, hostId: &str, dir: &str) -> Option<Probe> {
    let script = format!(
        "cd -- {} 2>/dev/null || exit 0\n[ -e .git ] || exit 0\nprintf 'P\\t%s\\n' \"$(pwd -P)\"\nprintf 'H\\t%s\\n' \"$(git rev-parse HEAD 2>/dev/null)\"\nprintf 'B\\t%s\\n' \"$(git symbolic-ref -q --short HEAD 2>/dev/null)\"\nprintf 'W\\n'\ngit worktree list --porcelain 2>/dev/null\nexit 0\n",
        shellQuote(dir)
    );
    let out = runSh(hub, hostId, &script, None, Duration::from_secs(20)).await.ok()?;
    let text = String::from_utf8_lossy(&out).into_owned();
    let (head, list) = text.split_once("\nW\n").unwrap_or((text.as_str(), ""));
    let mut real = None;
    let mut commit = None;
    let mut branch = None;
    for line in head.lines() {
        match line.split_once('\t') {
            Some(("P", value)) => real = cleanPath(value),
            Some(("H", value)) => commit = Some(value.trim().to_owned()).filter(|c| c.len() >= 7),
            Some(("B", value)) => branch = Some(value.trim().to_owned()).filter(|b| !b.is_empty()),
            _ => {}
        }
    }
    Some(Probe { real: real?, head: commit.map(|commit| GitHead { commit, branch }), worktrees: parsePorcelain(list) })
}

/// 启动时载入已见过的工作树。
pub(crate) fn restoreKnown(rt: &Runtime) {
    let known = rt.db.metaGet(knownKey).and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok());
    rt.st.lock().knownWorktrees = known.map(|list| list.into_iter().collect());
}

fn persistKnown(rt: &Runtime, known: &HashSet<String>) {
    let mut list: Vec<&String> = known.iter().collect();
    list.sort();
    rt.db.metaSet(knownKey, &serde_json::to_string(&list).unwrap_or_default());
}

/// 记下最新的工作树列表：第一次列出时全部视为已见；已删除的工作树从「已见」里去掉（同一路径再建会再次提示）。
/// 列表为空（命令失败）时不动，免得已见集合被清空后全部变成「新」。
pub(crate) fn note(rt: &Arc<Runtime>, real: Option<String>, list: Vec<RemoteWorktree>) {
    if list.is_empty() {
        return;
    }
    let paths: HashSet<String> = list.iter().map(|w| w.path.clone()).collect();
    let changed = {
        let mut st = rt.st.lock();
        let known = match st.knownWorktrees.take() {
            None => paths.clone(),
            Some(mut known) => {
                known.retain(|p| paths.contains(p));
                known
            }
        };
        let persist = st.knownWorktrees.as_ref() != Some(&known);
        let changed = st.worktrees != list || (real.is_some() && st.remoteReal != real) || persist;
        if persist {
            persistKnown(rt, &known);
        }
        st.knownWorktrees = Some(known);
        st.worktrees = list;
        if real.is_some() {
            st.remoteReal = real;
        }
        changed
    };
    if changed {
        rt.emit();
    }
}

fn isCurrent(st: &RtState, remotePath: &str, path: &str) -> bool {
    path == remotePath || st.remoteReal.as_deref() == Some(path)
}

/// 不同步的嵌套目录：位于当前工作树之下的其他工作树（远端列表），加上本机扫描遇到的嵌套仓库。
/// 与 git 一致——`git status` 也把它们当作不透明的目录，不列其中的文件。
pub(crate) fn nestedDirs(st: &RtState, remotePath: &str) -> Vec<String> {
    let mut out = st.nestedLocal.clone();
    for w in &st.worktrees {
        let rel = [Some(remotePath), st.remoteReal.as_deref()]
            .into_iter()
            .flatten()
            .find_map(|root| w.path.strip_prefix(root).and_then(|rest| rest.strip_prefix('/')).filter(|rest| !rest.is_empty()));
        if let Some(rel) = rel
            && !out.iter().any(|d| d == rel)
        {
            out.push(rel.to_owned());
        }
    }
    out
}

/// 状态快照里的工作树（裸仓库不列）。
pub(crate) fn views(st: &RtState, remotePath: &str) -> Vec<SyncWorktree> {
    st.worktrees
        .iter()
        .filter(|w| !w.bare)
        .map(|w| {
            let current = isCurrent(st, remotePath, &w.path);
            SyncWorktree {
                path: w.path.clone(),
                branch: w.branch.clone(),
                commit: w.commit.clone(),
                main: w.main,
                current,
                isNew: !current && st.knownWorktrees.as_ref().is_some_and(|k| !k.contains(&w.path)),
                locked: w.locked,
                prunable: w.prunable,
            }
        })
        .collect()
}

fn notConnected() -> RemoteError {
    RemoteError::conflict("NOT_CONNECTED", "主机尚未连接")
}

/// 先在当前工作树里列；它已被删除时退回主工作树。返回当前工作树是否还在。
pub(crate) async fn refresh(hub: &RemoteHub, rt: &Arc<Runtime>) -> Result<bool, RemoteError> {
    let b = rt.binding();
    if hub.connections.epoch(&b.hostId).is_none() {
        return Err(notConnected());
    }
    if let Some(p) = probe(hub, &b.hostId, &b.remotePath).await {
        note(rt, Some(p.real), p.worktrees);
        return Ok(true);
    }
    if let Some(root) = b.repoRoot.as_deref()
        && let Some(p) = probe(hub, &b.hostId, root).await
    {
        note(rt, None, p.worktrees);
        return Ok(false);
    }
    Err(RemoteError::conflict("NOT_A_REPOSITORY", "远端同步目录不是 git 工作树"))
}

/// `GET /sync/bindings/:bindingId/worktrees`：现场列一次。
pub(crate) async fn list(hub: &RemoteHub, rt: &Arc<Runtime>) -> Result<SyncWorktreeList, RemoteError> {
    refresh(hub, rt).await?;
    let remotePath = rt.binding().remotePath;
    let st = rt.st.lock();
    Ok(SyncWorktreeList { bindingId: rt.id.clone(), worktrees: views(&st, &remotePath) })
}

/// 「忽略」新工作树：记为已见，不再提示。
pub(crate) fn dismiss(rt: &Arc<Runtime>, paths: &[String]) {
    {
        let mut st = rt.st.lock();
        let present: HashSet<String> = st.worktrees.iter().map(|w| w.path.clone()).collect();
        let mut known = st.knownWorktrees.take().unwrap_or_else(|| present.clone());
        known.extend(paths.iter().filter(|p| present.contains(*p)).cloned());
        persistKnown(rt, &known);
        st.knownWorktrees = Some(known);
    }
    rt.emit();
}

fn blocked(counts: &SyncCounts) -> Option<String> {
    let mut parts = Vec::new();
    if counts.pendingPush > 0 {
        parts.push(format!("{} 个本机改动未推回远端", counts.pendingPush));
    }
    if counts.conflicts > 0 {
        parts.push(format!("{} 个冲突未解决", counts.conflicts));
    }
    if counts.pendingReview > 0 {
        parts.push(format!("{} 个待审改动", counts.pendingReview));
    }
    (!parts.is_empty()).then(|| format!("还有{}，请先处理再切换工作树（切换会把本机工程改成新工作树的内容）", parts.join("、")))
}

/// `POST /sync/bindings/:bindingId/switchWorktree`。
pub(crate) async fn switch(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, request: SyncWorktreeSwitchRequest) -> Result<SyncWorktreeSwitchResult, RemoteError> {
    let target = cleanPath(request.path.trim()).ok_or_else(|| RemoteError::bad("工作树路径必须是远端绝对路径"))?;
    let hostId = rt.binding().hostId;
    {
        let st = rt.st.lock();
        if st.userPaused {
            return Err(RemoteError::conflict("SYNC_PAUSED", "同步已暂停，请先继续同步再切换工作树"));
        }
        // 分支切换暂停可以直接切换工作树（切换本身就以远端为准重新对齐）；熔断、占用等须先处理
        if let Some(pause) = st.pause.as_ref().filter(|p| p.kind != SyncPauseKind::Head) {
            return Err(RemoteError::conflict("SYNC_PAUSED", format!("同步暂停中（{}），请先处理再切换工作树", pause.message)));
        }
        if st.handoffBusy {
            return Err(RemoteError::conflict("SYNC_BUSY", "另一次同步交接正在进行"));
        }
    }
    // 当前工作树已被删除时没有地方可推，也就不拦未推回的改动（被新工作树覆盖的本机文件照常进回收目录）
    let alive = refresh(hub, rt).await?;
    let remotePath = rt.binding().remotePath;
    let (entry, main) = {
        let st = rt.st.lock();
        if isCurrent(&st, &remotePath, &target) {
            return Err(RemoteError::bad("已经在同步这个工作树"));
        }
        let entry = st.worktrees.iter().find(|w| w.path == target && !w.bare).cloned();
        (entry, st.worktrees.iter().find(|w| w.main && !w.bare).map(|w| w.path.clone()))
    };
    let entry = entry.ok_or_else(|| RemoteError::notFound("WORKTREE_NOT_FOUND", "远端仓库里没有这个工作树"))?;
    if entry.prunable {
        return Err(RemoteError::conflict("WORKTREE_MISSING", "该工作树的目录已不存在"));
    }

    let guard = rt.op.lock().await;
    // 先在旧工作树上把本机刚做、监听还没报上来的改动登记出来，免得被当成新工作树的改动推过去
    if alive && !rt.isPaused() {
        rt.dirty.lock().fullLocal = true;
        runCycle(hub, rt, CycleOptions::default()).await?;
    }
    if let Some(pause) = rt.st.lock().pause.as_ref().filter(|p| p.kind != SyncPauseKind::Head) {
        return Err(RemoteError::conflict("SYNC_PAUSED", format!("同步暂停中（{}），请先处理再切换工作树", pause.message)));
    }
    // 实时双向模式下本机改动本来就自动推送：先推到旧工作树，免得被新工作树的内容覆盖
    if alive && super::live::isLive(rt) && rt.db.count("WHERE pushState<>'none' AND conflictState='none'") > 0 {
        pushPending(hub, rt, SyncTrashReason::Overwrite).await?;
    }
    if alive && let Some(message) = blocked(&rt.snapshot().counts) {
        return Err(RemoteError::conflict("WORKTREE_BLOCKED", message));
    }
    let mut binding = rt.binding();
    binding.remotePath = entry.path.clone();
    if binding.repoRoot.is_none() {
        binding.repoRoot = main;
    }
    // 先写索引：写失败时什么都还没变，后台循环照常运行
    hub.sync.store.put(binding.clone())?;
    rt.abortTasks();
    *rt.binding.lock() = binding;
    {
        let mut rules = rt.rules.lock();
        (rules.local, rules.remote) = (None, None);
    }
    {
        // 路径变了，两端 HEAD 必然不同：清掉旧记录，避免被当成分支切换而暂停
        let mut st = rt.st.lock();
        (st.remoteHead, st.localHead, st.remoteReal) = (None, None, None);
        st.prefer = None;
        st.heldBatch.clear();
    }
    if rt.isPaused() {
        rt.clearPause();
    }
    let outcome = land(hub, rt, &hostId, &entry.path).await;
    let result = match outcome {
        Ok((report, unchanged)) => {
            let git = follow(hub, rt).await;
            {
                let mut st = rt.st.lock();
                (st.remoteHead, st.localHead) = (None, None);
            }
            let _ = checkHeads(hub, rt, &hostId, true).await;
            dismiss(rt, std::slice::from_ref(&entry.path));
            if !rt.isPaused() {
                rt.setState(SyncState::Idle);
            }
            Ok((report, unchanged, git))
        }
        Err(error) => {
            rt.setError(format!("已切到工作树 {}，但首轮同步未完成：{}", entry.path, error.message));
            Err(error)
        }
    };
    drop(guard);
    super::loops::start(hub, rt);
    let (report, unchanged, git) = result?;
    Ok(SyncWorktreeSwitchResult { status: rt.snapshot(), pulled: report.pulled, deleted: report.deleted, unchanged, git })
}

/// 落地新工作树：先按远端摘要认出内容相同的文件（只刷新远端状态，不传输），再强制跑一轮以远端为准的对账（不触发熔断）。
async fn land(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, hostId: &str, root: &str) -> Result<(super::cycle::CycleReport, u32), RemoteError> {
    let unchanged = rebaseline(hub, rt, hostId, root).await?;
    rt.requestFull();
    let report = runCycle(hub, rt, CycleOptions { forceHeads: true, ignoreBurst: true }).await?;
    Ok((report, unchanged))
}

/// 已知路径里远端状态变了但大小一致的文件，批量取远端摘要与基准比对，相同的直接记为远端已一致。
async fn rebaseline(hub: &RemoteHub, rt: &Arc<Runtime>, hostId: &str, root: &str) -> Result<u32, RemoteError> {
    let scan = scanRemote(hub, hostId, root, &rt.binding().filter).await?;
    let rows = rt.db.all()?;
    let mut same: Vec<FileRow> = Vec::new();
    let mut candidates: Vec<String> = Vec::new();
    for (rel, row) in &rows {
        let Some(entry) = scan.entries.get(rel) else { continue };
        if row.remoteMtime == Some(entry.mtimeMs) && row.remoteSize == Some(entry.size as i64) {
            continue;
        }
        match entry.kind {
            EntryKind::Link if row.kind == "link" && row.linkTarget == entry.linkTarget => same.push(refreshed(row, entry)),
            EntryKind::File if row.kind == "file" && row.baseSha.is_some() && row.size == entry.size as i64 && (row.mode & 0o111 != 0) == entry.exec() => candidates.push(rel.clone()),
            _ => {}
        }
    }
    if !candidates.is_empty() {
        let hashes = hashPaths(hub, hostId, root, &candidates).await?;
        for rel in &candidates {
            if let (Some(row), Some(entry)) = (rows.get(rel), scan.entries.get(rel))
                && hashes.get(rel).is_some_and(|sha| row.baseSha.as_deref() == Some(sha.as_str()))
            {
                same.push(refreshed(row, entry));
            }
        }
    }
    rt.db.putMany(&same)?;
    Ok(same.len() as u32)
}

fn refreshed(row: &FileRow, entry: &super::model::Entry) -> FileRow {
    let mut row = row.clone();
    row.remoteMtime = Some(entry.mtimeMs);
    row.remoteSize = Some(entry.size as i64);
    row
}

fn skipped(message: impl Into<String>) -> SyncGitFollow {
    SyncGitFollow { outcome: SyncGitFollowOutcome::Skipped, branch: None, message: message.into() }
}

/// 本机 git 跟到远端工作树的提交：缺的提交经 `git bundle` 取入（只写 `refs/remotes/coda-remote/*`），
/// 再移动分支引用与 `HEAD` 并把暂存区重置到该提交；工作区文件已由同步落好，这里不碰。
pub(crate) async fn follow(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>) -> SyncGitFollow {
    let root = rt.root();
    if std::fs::symlink_metadata(root.join(".git")).is_err() {
        return skipped("本机工程不是 git 仓库，没有跟随分支");
    }
    let b = rt.binding();
    let Some(head) = remoteHead(hub, &b.hostId, &b.remotePath).await else { return skipped("读不到远端工作树的 HEAD，本机 git 没有跟随") };
    let (r, c) = (root.clone(), head.commit.clone());
    let present = tokio::task::spawn_blocking(move || gitLocal::hasCommit(&r, &c)).await.unwrap_or(false);
    if !present && let Err(error) = super::history::historyPull(hub, rt).await {
        return skipped(format!("取入远端提交失败（{}），本机 git 没有跟随", error.message));
    }
    let followed = tokio::task::spawn_blocking(move || gitLocal::followHead(&root, &head)).await;
    followed.unwrap_or_else(|_| skipped("本机 git 跟随失败"))
}
