//! 按 Git 同步（`G-D1`～`G-D3`）：平时两端只交换提交，由 git 自己更新工作区。后台只检测两端差几个提交、各有多少未提交的改动；
//! 取入、推送与切换只在主人或工具发起时进行。未提交的改动从不传输；联调期间直接传文件见 [`super::handoff`]。

use super::super::remoteShell::shellQuote;
use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::db::FileRow;
use super::gitLocal::{self, CheckoutError, CheckoutTo, TreeChange};
use super::gitSides::{localSide, remoteSide};
use super::gitTrust;
use super::history::{fetchRemoteRef, sendCommits};
use super::model::nowMs;
use super::remoteScan::runSh;
use super::rules::RuleSet;
use super::runtime::{Runtime, kindText};
use super::worktree;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// 列出的提交与文件样本数。
const listMax: usize = 15;
/// 状态库 meta：待审文件在首次待审前的版本（路径 → 对象名），供对比「之前」一侧。
const reviewBaseKey: &str = "reviewBase";

fn isHex(s: &str) -> bool {
    s.len() >= 7 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

pub(crate) fn headName(head: &GitHead) -> String {
    match &head.branch {
        Some(branch) => format!("{branch}@{}", short(&head.commit)),
        None => format!("{}（未在分支上）", short(&head.commit)),
    }
}

fn notGit(side: &str) -> RemoteError {
    RemoteError::conflict("NOT_A_REPOSITORY", format!("{side}目录不是 Git 仓库的根目录，或还没有任何提交；同步只按 Git 进行，请先 git init 并提交，或克隆仓库"))
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, RemoteError> {
    tokio::task::spawn_blocking(work).await.map_err(|_| RemoteError::new(500, None, "本机 git 任务异常"))
}

// ---- 检测 ----

/// 本机一侧能得出的关系；本机没有远端提交时 `None`，要到远端去数。
fn relationLocally(root: &Path, local: &GitHead, remote: &GitHead) -> Option<(SyncGitRelation, u32, u32)> {
    if local.commit == remote.commit {
        return Some((if local.branch == remote.branch { SyncGitRelation::Same } else { SyncGitRelation::OtherBranch }, 0, 0));
    }
    if !gitLocal::hasCommit(root, &remote.commit) {
        return None;
    }
    let ahead = gitLocal::countCommits(root, &[&local.commit, &format!("^{}", remote.commit)]);
    let behind = gitLocal::countCommits(root, &[&remote.commit, &format!("^{}", local.commit)]);
    Some((judge(root, local, remote, ahead, behind), ahead, behind))
}

fn judge(root: &Path, local: &GitHead, remote: &GitHead, ahead: u32, behind: u32) -> SyncGitRelation {
    if local.branch != remote.branch {
        return SyncGitRelation::OtherBranch;
    }
    match (ahead, behind) {
        (0, _) => SyncGitRelation::Behind,
        (_, 0) => SyncGitRelation::Ahead,
        _ if gitLocal::wasTipOf(root, &trackingRef(remote), &local.commit) => SyncGitRelation::Rewritten,
        _ => SyncGitRelation::Diverged,
    }
}

fn trackingRef(remote: &GitHead) -> String {
    format!("refs/remotes/coda-remote/{}", remote.branch.as_deref().unwrap_or("HEAD"))
}

/// 本机还没有远端的提交：到远端数两边各差几个。
async fn relationRemotely(hub: &RemoteHub, b: &SyncBinding, root: &Path, local: &GitHead, remote: &GitHead) -> Result<(SyncGitRelation, u32, u32), RemoteError> {
    if !isHex(&local.commit) || !isHex(&remote.commit) {
        return Ok((SyncGitRelation::Unknown, 0, 0));
    }
    let r = root.to_path_buf();
    let tips = blocking(move || gitLocal::refTips(&r, 16)).await?;
    let known: String = tips.iter().map(|(_, oid)| format!("git cat-file -e {oid}^{{commit}} 2>/dev/null && A=\"$A ^{oid}\"\n")).collect();
    let (l, c) = (&local.commit, &remote.commit);
    let script = format!(
        "cd -- {} || exit 3\nif git cat-file -e {l}^{{commit}} 2>/dev/null; then\necho \"K $(git rev-list --count {l} ^{c}) $(git rev-list --count {c} ^{l})\"\nelse\nA=\n{known}echo \"U $(git rev-list --count {c} $A)\"\nfi\nexit 0\n",
        shellQuote(&b.remotePath)
    );
    let out = String::from_utf8_lossy(&runSh(hub, &b.hostId, &script, None, Duration::from_secs(30)).await?).into_owned();
    let mut parts = out.split_whitespace();
    let kind = parts.next().unwrap_or_default().to_owned();
    let mut number = || parts.next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
    let (ahead, behind) = if kind == "K" {
        (number(), number())
    } else {
        // 远端不认得本机的提交：本机至少有一个自己的提交
        let behind = number().max(1);
        let (r, tracking, head) = (root.to_path_buf(), trackingRef(remote), l.clone());
        (blocking(move || gitLocal::countCommits(&r, &[&head, &format!("^{tracking}")])).await?.max(1), behind)
    };
    let (r, l, c) = (root.to_path_buf(), local.clone(), remote.clone());
    let relation = blocking(move || judge(&r, &l, &c, ahead, behind)).await?;
    Ok((relation, ahead, behind))
}

async fn remoteCount(hub: &RemoteHub, b: &SyncBinding) -> Result<u32, RemoteError> {
    let out = runSh(hub, &b.hostId, &format!("cd -- {} || exit 3\ngit rev-list --count HEAD\nexit 0\n", shellQuote(&b.remotePath)), None, Duration::from_secs(30)).await?;
    Ok(String::from_utf8_lossy(&out).trim().parse::<u32>().unwrap_or(1).max(1))
}

/// 检测一次两端状态并写进状态快照。`full` 为真时连同未提交的改动数一起查（要读整个工作区），否则沿用上次的数。
pub(crate) async fn detect(hub: &RemoteHub, rt: &Arc<Runtime>, full: bool) -> Result<(), RemoteError> {
    let b = rt.binding();
    let root = rt.root();
    let probe = worktree::probe(hub, &b.hostId, &b.remotePath).await?;
    let remote = probe.as_ref().and_then(|p| p.head.clone());
    if let Some(p) = probe {
        worktree::note(rt, Some(p.real), p.worktrees);
    }
    let r = root.clone();
    let local = blocking(move || gitLocal::localHead(&r)).await?;
    let mut git = { rt.st.lock().git.clone() };
    git.problem = None;
    match (&local, &remote) {
        (Some(l), Some(c)) => {
            let (r, l2, c2) = (root.clone(), l.clone(), c.clone());
            let found = blocking(move || relationLocally(&r, &l2, &c2)).await?;
            (git.relation, git.ahead, git.behind) = match found {
                Some(found) => found,
                None => relationRemotely(hub, &b, &root, l, c).await?,
            };
        }
        _ => {
            (git.relation, git.ahead, git.behind) = (SyncGitRelation::Unknown, 0, 0);
            // 首次检出没做成（断线等）：本机仓库还没有提交，留下「同步到本机」重试
            if local.is_none() && remote.is_some() && std::fs::symlink_metadata(root.join(".git")).is_ok() {
                (git.relation, git.behind) = (SyncGitRelation::Behind, remoteCount(hub, &b).await?);
            } else {
                git.problem = Some(notGit(if local.is_none() { "本机" } else { "远端" }).message);
            }
        }
    }
    let moved = {
        let st = rt.st.lock();
        st.localHead != local || st.remoteHead != remote
    };
    if git.problem.is_none() && (full || moved) {
        let rules = RuleSet::new(&b.filter, Vec::new(), None);
        if let Ok(side) = remoteSide(hub, &b, &rules).await? {
            git.remoteChanges = side.changed.len() as u32;
        }
        let r = root.clone();
        if let Ok(side) = blocking(move || localSide(&r, &rules)).await? {
            git.localChanges = side.changed.len() as u32;
            git.localOperation = side.operation;
        }
    }
    let changed = {
        let mut st = rt.st.lock();
        let changed = moved || st.git != git || st.error.is_some();
        (st.localHead, st.remoteHead, st.git, st.error) = (local, remote, git, None);
        if st.pause.is_none() && matches!(st.state, SyncState::Error | SyncState::Offline) {
            st.state = SyncState::Idle;
        }
        changed
    };
    if changed {
        rt.emit();
    }
    Ok(())
}

// ---- 同步到本机 ----

/// 一次取入的结果。
pub(crate) struct Landing {
    /// 本机工作区已在远端的提交上（或本来就包含它）。
    pub landed: bool,
    /// 本机新得到的提交数。
    pub commits: u32,
    /// git 改写的文件数。
    pub files: u32,
    pub message: String,
    /// 要主人确认后带上它重来。
    pub needs: Option<SyncAllow>,
    pub branch: Option<String>,
}

impl Landing {
    fn stay(commits: u32, message: String, needs: Option<SyncAllow>) -> Self {
        Self { landed: false, commits, files: 0, message, needs, branch: None }
    }
}

/// 判定后的动作。
enum Step {
    /// 检出远端提交。
    Go,
    Done(Landing),
}

fn plan(root: &Path, local: Option<&GitHead>, remote: &GitHead, fetched: u32, allow: Option<SyncAllow>) -> Result<Step, RemoteError> {
    let stay = |message: String, needs| Ok(Step::Done(Landing::stay(fetched, message, needs)));
    if let Some(operation) = gitLocal::operationInProgress(root) {
        return stay(format!("本机正在{operation}：已取入远端提交，没有动工作区；请先完成或中止它"), None);
    }
    let Some(local) = local else { return Ok(Step::Go) };
    if local.branch != remote.branch {
        let tracking = trackingRef(remote);
        let tracking = tracking.trim_start_matches("refs/remotes/");
        if allow != Some(SyncAllow::SwitchBranch) {
            return stay(format!("远端在 {}，本机在 {}；确认后本机切换到远端的分支", headName(remote), headName(local)), Some(SyncAllow::SwitchBranch));
        }
        if local.branch.is_none() && !gitLocal::reachable(root, &local.commit) {
            return stay("本机未在分支上，且当前提交不在任何分支里：请先给它建一个分支，再切换".to_owned(), None);
        }
        if let Some(branch) = &remote.branch {
            if !gitLocal::validBranch(root, branch) {
                return Err(RemoteError::bad("远端分支名无效"));
            }
            if gitLocal::branchElsewhere(root, branch) {
                return stay(format!("本机分支 {branch} 已在另一个工作树里检出，没有切换"), None);
            }
            if gitLocal::branchTip(root, branch).is_some_and(|tip| tip != remote.commit && !gitLocal::isAncestor(root, &tip, &remote.commit)) {
                return stay(format!("本机分支 {branch} 有远端没有的提交，没有切换；请在本机切到该分支后自行合并 {tracking}"), None);
            }
        }
        return Ok(Step::Go);
    }
    if local.commit == remote.commit {
        return Ok(Step::Done(Landing { landed: true, commits: 0, files: 0, message: format!("两端已在同一个提交 {}", headName(remote)), needs: None, branch: remote.branch.clone() }));
    }
    if gitLocal::isAncestor(root, &local.commit, &remote.commit) {
        return Ok(Step::Go);
    }
    if gitLocal::isAncestor(root, &remote.commit, &local.commit) {
        return Ok(Step::Done(Landing { landed: true, commits: 0, files: 0, message: "本机已包含远端的全部提交".to_owned(), needs: None, branch: remote.branch.clone() }));
    }
    let tracking = trackingRef(remote);
    if gitLocal::wasTipOf(root, &tracking, &local.commit) {
        if allow == Some(SyncAllow::UseRemoteHistory) {
            return Ok(Step::Go);
        }
        return stay(format!("远端改写过提交历史，本机还停在改写前的 {}；确认后改用远端历史（旧提交仍可从引用日志找回）", short(&local.commit)), Some(SyncAllow::UseRemoteHistory));
    }
    stay(format!("两端都有新提交：已取入远端提交，没有动工作区；请在本机合并或变基到 {}，再推到远端", tracking.trim_start_matches("refs/remotes/")), None)
}

/// 联调中由引擎直接传过来、两端内容一致的文件（含两端都已删除的）：工作区内容保留，只让 git 记到新提交上。
fn carried(rt: &Runtime, direct: bool) -> impl Fn(&str) -> bool + Send + 'static {
    let rows = if direct { rt.db.all().unwrap_or_default() } else { HashMap::new() };
    let root = rt.root();
    move |rel: &str| {
        direct
            && match rows.get(rel) {
                Some(r) => r.baseSha.is_some() && r.remoteMtime.is_some() && r.pushState == "none" && !r.hasConflict() && !r.hold,
                None => std::fs::symlink_metadata(root.join(rel)).is_err(),
            }
    }
}

/// 联调中主人选了「跳过这批」（或本机落不了）的路径；值为真表示跳过的是删除。
fn skippedPaths(rt: &Runtime) -> HashMap<String, bool> {
    let rows = rt.db.all().unwrap_or_default();
    rows.into_iter().filter_map(|(rel, r)| if r.hold { Some((rel, false)) } else { (r.pushState == "added" && r.remoteMtime.is_none() && r.baseSha.is_none()).then_some((rel, true)) }).collect()
}

/// 取入远端 `remotePath` 当前提交，并在不丢任何本机内容的前提下让本机检出跟过去。调用方须持有 `rt.op`。
/// `direct` 表示刚做完联调的直接同步。会覆盖未提交的改动时返回 `409 SYNC_LOCAL_CHANGED`，什么都不动。
pub(crate) async fn land(hub: &RemoteHub, rt: &Arc<Runtime>, remotePath: &str, allow: Option<SyncAllow>, direct: bool) -> Result<Landing, RemoteError> {
    let b = rt.binding();
    let root = rt.root();
    let mut remote = worktree::probe(hub, &b.hostId, remotePath).await?.and_then(|p| p.head).ok_or_else(|| notGit("远端"))?;
    if !isHex(&remote.commit) || std::fs::symlink_metadata(root.join(".git")).is_err() {
        return Err(notGit("本机"));
    }
    let tracking = trackingRef(&remote);
    let (r, c) = (root.clone(), remote.commit.clone());
    if !blocking(move || gitLocal::hasCommit(&r, &c)).await? {
        let refName = remote.branch.as_ref().map_or("HEAD".to_owned(), |br| format!("refs/heads/{br}"));
        fetchRemoteRef(hub, &b.hostId, remotePath, &root, &refName, remote.branch.as_deref(), &rt.dir.join("history.bundle")).await?;
        // 取入期间远端可能又前进了：以实际取到的为准
        let (r, t) = (root.clone(), format!("{tracking}^{{commit}}"));
        remote.commit = blocking(move || gitLocal::output(&r, &["rev-parse", "-q", "--verify", &t])).await?.ok_or_else(|| RemoteError::new(502, None, "本机取入提交失败"))?;
    } else {
        let (r, t, c) = (root.clone(), tracking.clone(), remote.commit.clone());
        blocking(move || {
            gitLocal::clearRefConflicts(&r, "refs/remotes/coda-remote", &t);
            gitLocal::git(&r).args(["update-ref", "-m", "coda: sync", &t, &c]).status().is_ok()
        })
        .await?;
    }
    let temp = rt.dir.join("checkout.index");
    let carry = carried(rt, direct);
    let skipped = if direct { skippedPaths(rt) } else { HashMap::new() };
    let work = {
        let (root, remote) = (root.clone(), remote.clone());
        move || -> Result<(Landing, Vec<TreeChange>), RemoteError> {
            let local = gitLocal::localHead(&root);
            let fetched = local.as_ref().map_or(0, |l| gitLocal::countCommits(&root, &[&remote.commit, &format!("^{}", l.commit)]));
            if let Step::Done(done) = plan(&root, local.as_ref(), &remote, fetched, allow)? {
                return Ok((done, Vec::new()));
            }
            if !skipped.is_empty() {
                let changes = gitLocal::treeChanges(&root, local.as_ref().map(|l| l.commit.as_str()), &remote.commit).unwrap_or_default();
                if let Some(c) = changes.iter().find(|c| skipped.get(&c.path).is_some_and(|deleted| !deleted || c.entry.is_none())) {
                    return Ok((Landing::stay(fetched, format!("远端的提交含有联调中没有落到本机的改动（{} 等），没有更新；停止联调后可手动同步", c.path), None), Vec::new()));
                }
            }
            let to = remote.branch.as_deref().map_or(CheckoutTo::Detached, CheckoutTo::Branch);
            let done = gitLocal::checkout(&root, local.as_ref().map(|l| l.commit.as_str()), &remote.commit, &to, &temp, &carry).map_err(|e| match e {
                CheckoutError::Blocked(paths) => {
                    let more = if paths.len() > 5 { format!(" 等 {} 个", paths.len()) } else { String::new() };
                    RemoteError::conflict("SYNC_LOCAL_CHANGED", format!("本机这些文件有未提交的改动，会被远端的提交覆盖，没有同步：{}{more}。请先提交、暂存到 stash 或还原", paths.iter().take(5).cloned().collect::<Vec<_>>().join("、")))
                }
                CheckoutError::Failed(message) => RemoteError::new(500, Some("SYNC_CHECKOUT_FAILED"), message),
            })?;
            let landing = Landing {
                landed: true,
                commits: fetched,
                files: done.written.len() as u32,
                message: format!("本机已到 {}（{} 个文件更新）", headName(&remote), done.written.len()),
                needs: None,
                branch: remote.branch.clone(),
            };
            Ok((landing, done.written))
        }
    };
    let (landing, written) = blocking(work).await??;
    review(rt, &remote.commit, written).await?;
    if landing.landed {
        rt.st.lock().lastSyncAt = Some(nowMs());
    }
    Ok(landing)
}

/// 由提交带来的可执行配置与 Agent 指令文件照常待审；内容早已在本机自己取到过的提交里的除外。
async fn review(rt: &Arc<Runtime>, commit: &str, written: Vec<TreeChange>) -> Result<(), RemoteError> {
    let hits: Vec<(TreeChange, SyncReviewCategory)> = written.into_iter().filter_map(|c| rt.trust.classifyEntry(&c.path, c.entry.as_ref().is_some_and(|(mode, _)| mode == "120000")).map(|k| (c, k))).collect();
    if hits.is_empty() {
        return Ok(());
    }
    let (rt2, commit) = (rt.clone(), commit.to_owned());
    blocking(move || -> Result<(), RemoteError> {
        let present: Vec<String> = hits.iter().filter(|(c, _)| c.entry.is_some()).map(|(c, _)| c.path.clone()).collect();
        let known = gitTrust::knownPaths(&rt2.root(), rt2.db.metaGet(gitTrust::trustHeadKey).as_deref(), &commit, &present);
        let mut bases = reviewBases(&rt2);
        let mut rows = Vec::new();
        for (change, category) in hits.into_iter().filter(|(c, _)| !known.contains(&c.path)) {
            let mut row = rt2.db.get(&change.path)?.unwrap_or_else(|| FileRow::new(&change.path, "file"));
            let kind = match (&change.entry, change.added) {
                (None, _) => SyncChangeKind::Deleted,
                (_, true) => SyncChangeKind::Added,
                _ => SyncChangeKind::Modified,
            };
            if row.reviewState != "pending" {
                bases.remove(&change.path);
            }
            if !change.added {
                bases.entry(change.path.clone()).or_insert(change.oldOid);
            }
            row.reviewState = "pending".to_owned();
            row.reviewCategory = Some(if category == SyncReviewCategory::Agent { "agent" } else { "exec" }.to_owned());
            row.reviewKind = Some(kindText(kind).to_owned());
            let ts = nowMs();
            row.reviewAt = Some(row.reviewAt.map_or(ts, |prev| ts.max(prev.saturating_add(1))));
            rows.push(row);
        }
        rt2.db.putMany(&rows)?;
        saveBases(&rt2, &bases);
        rt2.reloadReviews();
        Ok(())
    })
    .await?
}

fn reviewBases(rt: &Runtime) -> HashMap<String, String> {
    rt.db.metaGet(reviewBaseKey).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn saveBases(rt: &Runtime, bases: &HashMap<String, String>) {
    rt.db.metaSet(reviewBaseKey, &serde_json::to_string(bases).unwrap_or_default());
}

/// 待审文件在首次待审前的内容；不是由提交带来的为 `None`。
pub(crate) fn reviewBefore(rt: &Runtime, rel: &str, max: u64) -> Option<Vec<u8>> {
    let oid = reviewBases(rt).remove(rel)?;
    gitLocal::catBlobs(&rt.root(), std::slice::from_ref(&oid), max).remove(&oid)
}

/// 确认过的待审文件不再需要对比基准。
pub(crate) fn dropReviewBases(rt: &Runtime, rels: &[String]) {
    let mut bases = reviewBases(rt);
    let before = bases.len();
    bases.retain(|rel, _| !rels.contains(rel));
    if bases.len() != before {
        saveBases(rt, &bases);
    }
}

// ---- 推到远端 ----

/// 推送前给主人看的清单；批准绑定本机提交号。
pub(crate) async fn outgoing(hub: &RemoteHub, rt: &Arc<Runtime>) -> Result<SyncOutgoing, RemoteError> {
    let b = rt.binding();
    let root = rt.root();
    let remote = worktree::probe(hub, &b.hostId, &b.remotePath).await?.and_then(|p| p.head).ok_or_else(|| notGit("远端"))?;
    blocking(move || -> Result<SyncOutgoing, RemoteError> {
        let local = gitLocal::localHead(&root).ok_or_else(|| notGit("本机"))?;
        let mut range = vec![local.commit.clone()];
        let base = if gitLocal::hasCommit(&root, &remote.commit) {
            range.push(format!("^{}", remote.commit));
            gitLocal::output(&root, &["merge-base", &remote.commit, &local.commit])
        } else {
            let tracking = trackingRef(&remote);
            let known = gitLocal::output(&root, &["rev-parse", "-q", "--verify", &format!("{tracking}^{{commit}}")]);
            range.extend(known.iter().map(|k| format!("^{k}")));
            known.and_then(|k| gitLocal::output(&root, &["merge-base", &k, &local.commit]))
        };
        let refs: Vec<&str> = range.iter().map(String::as_str).collect();
        let count = gitLocal::countCommits(&root, &refs);
        let mut args = vec!["log", "--format=%H%x09%ct%x09%s", "-n", "50"];
        args.extend(&refs);
        let commits = gitLocal::output(&root, &args)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let mut parts = l.splitn(3, '\t');
                Some(SyncCommitRef { commit: parts.next()?.to_owned(), at: parts.next()?.parse::<i64>().ok()? * 1000, subject: parts.next().unwrap_or_default().to_owned() })
            })
            .collect();
        let changes = if count == 0 { Vec::new() } else { gitLocal::treeChanges(&root, base.as_deref(), &local.commit).unwrap_or_default() };
        let files = changes
            .iter()
            .take(500)
            .map(|c| SyncChange {
                relPath: c.path.clone(),
                kind: match (&c.entry, c.added) {
                    (None, _) => SyncChangeKind::Deleted,
                    (_, true) => SyncChangeKind::Added,
                    _ => SyncChangeKind::Modified,
                },
            })
            .collect();
        Ok(SyncOutgoing { head: local, count, commits, files, fileCount: changes.len() as u32 })
    })
    .await?
}

/// 把本机当前分支的提交发到远端；远端在同一分支、能快进且不会覆盖它未提交的改动时，远端工作区一起更新，否则只留在 `coda-local/<分支>`。
/// `approved` 为主人看过清单时的本机提交，期间又有新提交则拒绝。调用方须持有 `rt.op`。
pub(crate) async fn push(hub: &RemoteHub, rt: &Arc<Runtime>, approved: Option<&str>) -> Result<Landing, RemoteError> {
    let b = rt.binding();
    let root = rt.root();
    let r = root.clone();
    let local = blocking(move || gitLocal::localHead(&r)).await?.ok_or_else(|| notGit("本机"))?;
    if approved.is_some_and(|c| c != local.commit) {
        return Err(RemoteError::conflict("SYNC_PENDING_CHANGED", "授权期间本机又有新提交，请重新确认"));
    }
    let Some(branch) = local.branch.clone() else { return Err(RemoteError::conflict("SYNC_DETACHED", "本机未在分支上，请先切到要推送的分支")) };
    let remote = worktree::probe(hub, &b.hostId, &b.remotePath).await?.and_then(|p| p.head).ok_or_else(|| notGit("远端"))?;
    let (r, l, c) = (root.clone(), local.commit.clone(), remote.commit.clone());
    let (included, forward, count) = blocking(move || {
        let known = gitLocal::hasCommit(&r, &c);
        let count = if known { gitLocal::countCommits(&r, &[&l, &format!("^{c}")]) } else { 0 };
        (known && gitLocal::isAncestor(&r, &l, &c), known && gitLocal::isAncestor(&r, &c, &l), count)
    })
    .await?;
    let sameBranch = remote.branch.as_deref() == Some(branch.as_str());
    if included && sameBranch {
        return Ok(Landing { landed: true, commits: 0, files: 0, message: "远端已包含本机的全部提交".to_owned(), needs: None, branch: Some(branch) });
    }
    let sent = sendCommits(hub, rt, &local, &branch, &remote).await?.max(count);
    let kept = format!("提交已发到远端的 coda-local/{branch}");
    if !sameBranch {
        return Ok(Landing::stay(sent, format!("{kept}；远端在 {}，没有动它的工作区", headName(&remote)), None));
    }
    if !forward {
        return Ok(Landing::stay(sent, format!("{kept}；远端有本机没有的提交，没有动它的工作区。请先同步到本机合并后再推"), None));
    }
    match mergeRemote(hub, &b, &branch, &local.commit).await? {
        None => {
            // 远端已在本机的提交上：记下它，日后远端改写历史时能认出来
            let (r, t, c) = (root, trackingRef(&local), local.commit.clone());
            blocking(move || {
                gitLocal::clearRefConflicts(&r, "refs/remotes/coda-remote", &t);
                gitLocal::git(&r).args(["update-ref", "-m", "coda: sync", &t, &c]).status().is_ok()
            })
            .await?;
            rt.st.lock().lastSyncAt = Some(nowMs());
            Ok(Landing { landed: true, commits: sent, files: 0, message: format!("已推送 {sent} 个提交，远端已到 {}", headName(&local)), needs: None, branch: Some(branch) })
        }
        Some(reason) => Ok(Landing::stay(sent, format!("{kept}；远端工作区没有更新：{reason}"), None)),
    }
}

/// 远端快进到 `commit`；没能快进时返回原因，远端工作区不变。
async fn mergeRemote(hub: &RemoteHub, b: &SyncBinding, branch: &str, commit: &str) -> Result<Option<String>, RemoteError> {
    let operations: String = gitLocal::operations.iter().map(|(name, _)| format!("[ -e \"$(git rev-parse --git-path {name})\" ] && {{ echo O; exit 0; }}\n")).collect();
    let script = format!(
        "cd -- {} || exit 3\n[ \"$(git symbolic-ref -q --short HEAD)\" = {} ] || {{ echo B; exit 0; }}\n{operations}\
         S=$(git -c core.quotepath=off diff-tree -r --no-renames HEAD {commit} | sed -n 's/^:160000 1[02]0[^\t]*\t//p' | while IFS= read -r p; do [ -d \"$p\" ] && [ -n \"$(ls -A -- \"$p\")\" ] && printf '%s\\n' \"$p\"; done)\n\
         [ -z \"$S\" ] || {{ echo S; printf '%s\\n' \"$S\" | head -n 5; exit 0; }}\n\
         E=$(LC_ALL=C git -c core.hooksPath=/dev/null -c merge.autostash=false -c submodule.recurse=false merge --ff-only --no-overwrite-ignore -q {commit} 2>&1 >/dev/null) && {{ echo Y; exit 0; }}\n\
         echo F\nprintf '%s\\n' \"$E\" | head -c 2000\nexit 0\n",
        shellQuote(&b.remotePath),
        shellQuote(branch),
    );
    let out = String::from_utf8_lossy(&runSh(hub, &b.hostId, &script, None, Duration::from_secs(120)).await?).into_owned();
    let (mark, rest) = out.split_once('\n').unwrap_or((out.as_str(), ""));
    Ok(match mark {
        "Y" => None,
        "B" => Some("远端刚切换了分支".to_owned()),
        "S" => Some(format!("子模块目录 {} 要换成文件，里面还有内容，请先在远端处理", rest.lines().next().unwrap_or_default().chars().filter(|c| !c.is_control()).take(120).collect::<String>())),
        "O" => Some("远端有做到一半的合并或变基".to_owned()),
        _ if rest.contains("would be overwritten") => {
            let files: Vec<String> = rest.lines().filter(|l| l.starts_with('\t')).take(5).map(|l| l.trim().chars().filter(|c| !c.is_control()).take(120).collect()).collect();
            Some(format!("远端有未提交的改动会被覆盖（{}）", files.join("、")))
        }
        _ => Some("远端 git 拒绝快进".to_owned()),
    })
}

// ---- 开启同步 ----

/// 本机目录在开启同步时的处理方式。
pub(crate) enum LocalPlan {
    /// 空目录：建仓库并检出远端提交。
    Clone,
    /// 已是同一仓库的工作树：不动文件。
    Adopt,
    /// 至少一端没有 Git：不动文件，只能在联调时直接同步。
    Files,
}

/// 只有 Coda 与系统自己的文件时按空目录处理；留有 `.git` 的不算。
pub(crate) fn emptyDir(dir: &Path, rules: &RuleSet) -> bool {
    std::fs::read_dir(dir).map(|mut r| r.all(|e| e.is_ok_and(|e| e.file_name().to_str().is_some_and(|n| n != ".git" && rules.neverSynced(n))))).unwrap_or(true)
}

/// 判断两端能否按 Git 同步；不能时返回给主人看的原因。
pub(crate) async fn localPlan(hub: &RemoteHub, hostId: &str, remotePath: &str, local: &Path, rules: RuleSet) -> Result<Result<LocalPlan, String>, RemoteError> {
    let remoteGit = worktree::probe(hub, hostId, remotePath).await?.and_then(|p| p.head).is_some();
    if !remoteGit {
        return Ok(Ok(LocalPlan::Files));
    }
    let dir = local.to_path_buf();
    let (plan, tips) = blocking(move || {
        if !dir.exists() || emptyDir(&dir, &rules) {
            return (LocalPlan::Clone, Vec::new());
        }
        if gitLocal::worktreeRoot(&dir) != Some(true) {
            return (LocalPlan::Files, Vec::new());
        }
        // 刚 git init、还没有提交：检出远端提交，会覆盖已有文件时由检出拒绝
        let Some(head) = gitLocal::localHead(&dir) else { return (LocalPlan::Clone, Vec::new()) };
        let tips: Vec<String> = std::iter::once(head.commit).chain(gitLocal::refTips(&dir, 32).into_iter().map(|(_, oid)| oid)).collect();
        (LocalPlan::Adopt, tips)
    })
    .await?;
    if matches!(plan, LocalPlan::Clone) {
        let script = format!("cd -- {} || exit 3\ngit rev-parse --is-shallow-repository\nexit 0\n", shellQuote(remotePath));
        if String::from_utf8_lossy(&runSh(hub, hostId, &script, None, Duration::from_secs(20)).await?).trim() == "true" {
            return Ok(Err("远端仓库是浅克隆，缺少完整历史，无法检出到空目录：请先在远端执行 git fetch --unshallow".to_owned()));
        }
    }
    if matches!(plan, LocalPlan::Adopt) && !related(hub, hostId, remotePath, local, tips).await? {
        return Ok(Err("本机和远端不是同一个 Git 仓库（没有共同的提交），请换一个本机目录".to_owned()));
    }
    Ok(Ok(plan))
}

/// 两端是否同源：最初的提交相同，或一端认得另一端的某个分支。
async fn related(hub: &RemoteHub, hostId: &str, remotePath: &str, local: &Path, tips: Vec<String>) -> Result<bool, RemoteError> {
    let checks: String = tips.iter().filter(|c| isHex(c)).map(|c| format!("git cat-file -e {c}^{{commit}} 2>/dev/null && {{ echo Y; exit 0; }}\n")).collect();
    let script = format!("cd -- {} || exit 3\n{checks}git rev-list --max-parents=0 HEAD 2>/dev/null | head -n 20\ngit rev-parse HEAD\nexit 0\n", shellQuote(remotePath));
    let out = String::from_utf8_lossy(&runSh(hub, hostId, &script, None, Duration::from_secs(60)).await?).into_owned();
    if out.lines().next() == Some("Y") {
        return Ok(true);
    }
    let (root, commits) = (local.to_path_buf(), out.lines().filter(|l| isHex(l)).map(str::to_owned).collect::<Vec<_>>());
    blocking(move || commits.iter().any(|c| gitLocal::hasCommit(&root, c))).await
}

/// 开启同步后的第一步：空目录建仓库并检出远端；已有仓库只记下当前提交作为可信版本。调用方须持有 `rt.op`。
pub(crate) async fn initial(hub: &RemoteHub, rt: &Arc<Runtime>, plan: LocalPlan) -> Result<(), RemoteError> {
    let root = rt.root();
    match plan {
        LocalPlan::Files => {}
        LocalPlan::Adopt => {
            // 工作树工程检出的是刚从远端取来的提交：以本机主工作树的提交为可信版本，之后多出来的改动照常待审
            let main = rt.binding().worktreeOf.filter(|o| o.localGit).map(|o| PathBuf::from(o.localMain));
            let found = blocking(move || {
                let head = gitLocal::localHead(&root)?;
                let Some(main) = main else { return Some((head.commit, None)) };
                let trusted = gitLocal::localHead(&main).map(|h| h.commit);
                let base = trusted.as_ref().and_then(|t| gitLocal::output(&root, &["merge-base", t, &head.commit]));
                let changes = gitLocal::treeChanges(&root, base.as_deref(), &head.commit);
                Some((trusted.unwrap_or_default(), Some((head.commit, changes))))
            })
            .await?;
            if let Some((trusted, fresh)) = found {
                if !trusted.is_empty() {
                    rt.db.metaSet(gitTrust::trustHeadKey, &trusted);
                }
                if let Some((commit, changes)) = fresh {
                    let changes = changes.ok_or_else(|| RemoteError::new(500, None, "读不到新工作树带来的改动"))?;
                    review(rt, &commit, changes).await?;
                }
            }
        }
        LocalPlan::Clone => {
            let made: PathBuf = root;
            if !blocking(move || gitLocal::git(&made).args(["init", "-q"]).status().is_ok_and(|s| s.success())).await? {
                return Err(RemoteError::new(500, None, "本机 git init 失败，请确认已安装 Git"));
            }
            let landing = land(hub, rt, &rt.binding().remotePath, None, false).await?;
            if !landing.landed {
                return Err(RemoteError::new(500, None, landing.message));
            }
        }
    }
    detect(hub, rt, true).await
}

/// 归档工作树时可以随工作树一起删掉的文件：已提交且没有改动的。返回它们与仍有改动的路径。
/// 同步硬排除的路径（如 `.memory`）有改动时不拦归档，但也不算可删，由归档移到保留目录。
pub(crate) fn committedFiles(root: &Path, rules: &RuleSet) -> Result<(HashSet<String>, Vec<String>), String> {
    let (head, changed) = super::gitSides::localChanges(root)?;
    if head.branch.is_none() && !gitLocal::reachable(root, &head.commit) {
        return Err("本机工作树未在分支上，且当前提交不在任何分支里：请先给它建一个分支".to_owned());
    }
    let tree = gitLocal::lsTree(root, &head.commit).ok_or("读不到本机的提交内容")?;
    let dirty: HashSet<&String> = changed.iter().collect();
    let clean = tree.into_keys().filter(|p| !dirty.contains(p)).collect();
    Ok((clean, super::gitSides::relevant(rules, changed.into_iter()).into_iter().collect()))
}

/// 推送授权卡与提示用的提交清单文字。
pub(crate) fn listCommits(list: &SyncOutgoing) -> String {
    let mut lines: Vec<String> = list.commits.iter().take(listMax).map(|c| format!("· {} {}", short(&c.commit), super::super::syncTools::plainName(&c.subject))).collect();
    let more = (list.count as usize).saturating_sub(lines.len());
    if more > 0 {
        lines.push(format!("…另有 {more} 个提交"));
    }
    lines.join("\n")
}
