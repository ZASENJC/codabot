//! 两端 `HEAD` 跟踪与「分支切换」暂停（设计 §6.4）、远端新提交计数。

use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::gitLocal;
use super::remoteScan::runSh;
use super::runtime::Runtime;
use super::super::remoteShell::shellQuote;
use std::sync::Arc;
use std::time::{Duration, Instant};

const headGap: Duration = Duration::from_secs(3);

fn headJson(head: &Option<GitHead>) -> String {
    head.as_ref().and_then(|h| serde_json::to_string(h).ok()).unwrap_or_default()
}

/// 启动时从状态库恢复上次记录的两端 `HEAD`（重启后仍能发现离线期间的切换）。
pub(crate) fn restoreHeads(rt: &Runtime) {
    let load = |key: &str| rt.db.metaGet(key).and_then(|t| serde_json::from_str::<GitHead>(&t).ok());
    let mut st = rt.st.lock();
    st.localHead = load("localHead");
    st.remoteHead = load("remoteHead");
}

fn persistHeads(rt: &Runtime) {
    let st = rt.st.lock();
    rt.db.metaSet("localHead", &headJson(&st.localHead));
    rt.db.metaSet("remoteHead", &headJson(&st.remoteHead));
}

async fn remoteIsAncestor(hub: &RemoteHub, hostId: &str, root: &str, old: &str, new: &str) -> bool {
    if !old.bytes().all(|b| b.is_ascii_hexdigit()) || !new.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let script = format!("cd -- {} || exit 0\ngit merge-base --is-ancestor {old} {new} && echo y\nexit 0\n", shellQuote(root));
    runSh(hub, hostId, &script, None, Duration::from_secs(20)).await.map(|o| o.starts_with(b"y")).unwrap_or(false)
}

fn changed(old: &GitHead, new: &GitHead) -> Option<bool> {
    if old == new {
        return Some(false);
    }
    if old.branch != new.branch { Some(true) } else { None }
}

fn describe(side: SyncSide, to: &Option<GitHead>) -> String {
    let who = if side == SyncSide::Remote { "远端" } else { "本机" };
    match to.as_ref().and_then(|h| h.branch.clone()) {
        Some(branch) => format!("{who}切换到 {branch}"),
        None => format!("{who}的提交历史被改写或处于分离状态"),
    }
}

/// 检查两端 `HEAD`；发现切换分支、重写历史时暂停并返回 `true`。`force` 跳过节流。
pub(crate) async fn checkHeads(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, hostId: &str, force: bool) -> Result<bool, RemoteError> {
    {
        let mut st = rt.st.lock();
        if !force && st.lastHeadCheck.is_some_and(|t| t.elapsed() < headGap) {
            return Ok(false);
        }
        st.lastHeadCheck = Some(Instant::now());
    }
    let binding = rt.binding();
    let root = rt.root();
    // 同一条 exec 顺带列出仓库的工作树（新工作树提示、切换列表）
    let probe = super::worktree::probe(hub, hostId, &binding.remotePath).await;
    let remote = probe.as_ref().and_then(|p| p.head.clone());
    if let Some(p) = probe {
        super::worktree::note(rt, Some(p.real), p.worktrees);
    }
    let localRoot = root.clone();
    let local = tokio::task::spawn_blocking(move || gitLocal::localHead(&localRoot)).await.unwrap_or(None);
    let (prevR, prevL) = {
        let st = rt.st.lock();
        (st.remoteHead.clone(), st.localHead.clone())
    };
    let mut pause = None;
    for (side, old, new) in [(SyncSide::Remote, prevR, remote.clone()), (SyncSide::Local, prevL, local.clone())] {
        let (Some(old), Some(newHead)) = (old, new.clone()) else { continue };
        let moved = match changed(&old, &newHead) {
            Some(v) => v,
            None => !match side {
                SyncSide::Remote => remoteIsAncestor(hub, hostId, &binding.remotePath, &old.commit, &newHead.commit).await,
                SyncSide::Local => {
                    let (r, o, n) = (root.clone(), old.commit.clone(), newHead.commit.clone());
                    tokio::task::spawn_blocking(move || gitLocal::isAncestor(&r, &o, &n)).await.unwrap_or(false)
                }
            },
        };
        if moved && pause.is_none() {
            pause = Some(SyncPause {
                kind: SyncPauseKind::Head,
                message: describe(side, &new),
                burst: None,
                head: Some(SyncHeadChange { side, from: Some(old), to: new }),
            });
        }
    }
    let commits = newRemoteCommits(hub, hostId, &binding.remotePath, &root, &remote, &local).await;
    {
        let mut st = rt.st.lock();
        st.remoteHead = remote;
        st.localHead = local;
        st.newRemoteCommits = commits;
    }
    persistHeads(rt);
    match pause {
        Some(p) if !rt.isPaused() => {
            rt.setPause(p);
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// 本机 git 还没跟上的远端提交数：本机已取入远端提交时，本机 `HEAD` 落后（是远端 `HEAD` 的祖先）才在本机数出差几个，
/// 本机有远端没有的提交则为 0（「拉取并跟上」不会动它）；本机还没有远端提交时在远端数出本机 `HEAD` 之后的提交。
async fn newRemoteCommits(hub: &RemoteHub, hostId: &str, remoteRoot: &str, localRoot: &std::path::Path, remote: &Option<GitHead>, local: &Option<GitHead>) -> u32 {
    let (Some(r), Some(l)) = (remote, local) else { return 0 };
    if r.commit == l.commit {
        return 0;
    }
    let (root, commit, mine) = (localRoot.to_path_buf(), r.commit.clone(), l.commit.clone());
    let behindLocally = tokio::task::spawn_blocking(move || {
        if !gitLocal::hasCommit(&root, &commit) {
            return None;
        }
        if !gitLocal::isAncestor(&root, &mine, &commit) {
            return Some(0);
        }
        Some(gitLocal::output(&root, &["rev-list", "--count", &format!("{mine}..{commit}")]).and_then(|n| n.trim().parse().ok()).unwrap_or(0))
    })
    .await
    .unwrap_or(Some(0));
    if let Some(count) = behindLocally {
        return count;
    }
    let script = format!("cd -- {} || exit 0\ngit rev-list --count HEAD ^{} 2>/dev/null || git rev-list --count HEAD 2>/dev/null\nexit 0\n", shellQuote(remoteRoot), l.commit);
    if !l.commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return 0;
    }
    runSh(hub, hostId, &script, None, Duration::from_secs(20)).await.ok().and_then(|o| String::from_utf8_lossy(&o).trim().parse().ok()).unwrap_or(0)
}
