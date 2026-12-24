//! 工作树跟随（设计 §6.1、`H-D21`）：同步绑定的 `remotePath` 始终是当前同步的工作树，`repoRoot` 记主工作树。
//! 检测两端 `HEAD` 时顺带列出远端仓库的工作树（同一条 `exec`），绑定后新出现的标为「新」；
//! 切换时本机检出跟到那个工作树的分支，由 git 更新文件。

use super::super::remoteShell::shellQuote;
use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::remoteScan::runSh;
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
pub(crate) async fn probe(hub: &RemoteHub, hostId: &str, dir: &str) -> Result<Option<Probe>, RemoteError> {
    let script = format!(
        "cd -- {} 2>/dev/null || exit 0\n[ -e .git ] || exit 0\nprintf 'P\\t%s\\n' \"$(pwd -P)\"\nprintf 'H\\t%s\\n' \"$(git rev-parse HEAD 2>/dev/null)\"\nprintf 'B\\t%s\\n' \"$(git symbolic-ref -q --short HEAD 2>/dev/null)\"\nprintf 'W\\n'\ngit worktree list --porcelain 2>/dev/null\nexit 0\n",
        shellQuote(dir)
    );
    let out = runSh(hub, hostId, &script, None, Duration::from_secs(20)).await?;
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
    Ok(real.map(|real| Probe { real, head: commit.map(|commit| GitHead { commit, branch }), worktrees: parsePorcelain(list) }))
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
    if let Some(p) = probe(hub, &b.hostId, &b.remotePath).await? {
        note(rt, Some(p.real), p.worktrees);
        return Ok(true);
    }
    if let Some(root) = b.repoRoot.as_deref()
        && let Some(p) = probe(hub, &b.hostId, root).await?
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

/// `POST /sync/bindings/:bindingId/switchWorktree`：本机检出跟到另一个远端工作树的分支。会覆盖本机未提交的改动、
/// 或本机同名分支另有提交时拒绝，仍同步原来的工作树。
pub(crate) async fn switch(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, request: SyncWorktreeSwitchRequest) -> Result<SyncWorktreeSwitchResult, RemoteError> {
    let target = cleanPath(request.path.trim()).ok_or_else(|| RemoteError::bad("工作树路径必须是远端绝对路径"))?;
    if hub.link.find(&rt.id).is_some() {
        return Err(RemoteError::conflict("LINK_ACTIVE", "联调进行中，请先停止联调再切换工作树"));
    }
    if rt.isPaused() {
        return Err(super::handoff::syncPaused());
    }
    if rt.st.lock().handoffBusy {
        return Err(super::handoff::syncBusy());
    }
    refresh(hub, rt).await?;
    let _op = rt.op.lock().await;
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
    let landing = super::gitSync::land(hub, rt, &entry.path, Some(SyncAllow::SwitchBranch), false).await?;
    if !landing.landed {
        return Err(RemoteError::conflict("WORKTREE_BLOCKED", landing.message));
    }
    let mut binding = rt.binding();
    binding.remotePath = entry.path.clone();
    if binding.repoRoot.is_none() {
        binding.repoRoot = main;
    }
    hub.sync.store.put(binding.clone())?;
    *rt.binding.lock() = binding;
    rt.st.lock().remoteReal = None;
    dismiss(rt, std::slice::from_ref(&entry.path));
    let _ = super::gitSync::detect(hub, rt, true).await;
    Ok(SyncWorktreeSwitchResult { status: rt.snapshot(), files: landing.files, branch: landing.branch, message: landing.message })
}
