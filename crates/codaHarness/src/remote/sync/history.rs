//! 提交历史回流（设计 §6.1）：只含对端缺失提交的 `git bundle` 经 `exec` 通道流式传输，
//! 再由接收端 `git fetch <bundle>` 取入独立的远程跟踪引用（不执行钩子、不动工作树与当前分支）。

use super::super::execStream::{StreamClass, StreamItem};
use super::super::remoteShell::{cacheRootExpr, shellQuote};
use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::gitLocal;
use super::remoteScan::{remoteHead, runSh};
use super::runtime::Runtime;
use bytes::Bytes;
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

fn safeRef(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && !name.contains("..") && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'))
}

fn isHex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn fail(message: &str) -> RemoteError {
    RemoteError::new(502, None, message)
}

pub(crate) async fn historyPull(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>) -> Result<SyncHistoryResult, RemoteError> {
    let b = rt.binding();
    let root = rt.root();
    let Some(remote) = remoteHead(hub, &b.hostId, &b.remotePath).await else { return Err(RemoteError::bad("远端目录不是 git 仓库")) };
    if !root.join(".git").exists() {
        return Err(RemoteError::bad("本机目录还不是 git 仓库，请先在本机执行 git init 再取入历史"));
    }
    let refName = remote.branch.as_ref().map_or("HEAD".to_owned(), |br| format!("refs/heads/{br}"));
    // 本机已有远端提交（例如之前取入过）：只把远程跟踪引用指过去，不再传输
    let (r, commit, target) = (root.clone(), remote.commit.clone(), format!("refs/remotes/coda-remote/{}", remote.branch.as_deref().unwrap_or("HEAD")));
    let present = tokio::task::spawn_blocking(move || {
        gitLocal::hasCommit(&r, &commit) && gitLocal::git(&r).args(["update-ref", "-m", "coda: history pull", &target, &commit]).status().is_ok_and(|s| s.success())
    })
    .await
    .unwrap_or(false);
    if present {
        return Ok(SyncHistoryResult { commits: 0, branch: remote.branch, followed: false, message: "本机已包含远端的全部提交".to_owned() });
    }
    let counted = fetchRemoteRef(hub, &b.hostId, &b.remotePath, &root, &refName, remote.branch.as_deref(), &rt.dir.join("history.bundle")).await?;
    if counted == 0 {
        return Ok(SyncHistoryResult { commits: 0, branch: remote.branch, followed: false, message: "本机已包含远端的全部提交".to_owned() });
    }
    let target = format!("refs/remotes/coda-remote/{}", remote.branch.as_deref().unwrap_or("HEAD"));
    Ok(SyncHistoryResult { commits: counted, branch: remote.branch, followed: false, message: format!("已把 {counted} 个远端提交取入本机（{target}），工作区未改动") })
}

/// 拉取并跟上：先取入本机缺的远端提交；本机 `HEAD` 是远端 `HEAD` 的祖先（本机落后）时，再让本机分支与 `HEAD` 跟到远端提交、
/// 暂存区换到该提交并保留主人暂存的内容（工作区文件早由同步落好，不碰）。本机有远端没有的提交、远端改写过历史，
/// 或本机合并、变基进行到一半时只取入，说明原因。
/// 调用方须持有 `rt.op`（避免对账在跟随途中把本机 `HEAD` 的移动当成切换分支而暂停）。
pub(crate) async fn pullAndFollow(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>) -> Result<SyncHistoryResult, RemoteError> {
    let fetched = historyPull(hub, rt).await?;
    let b = rt.binding();
    let root = rt.root();
    let Some(remote) = remoteHead(hub, &b.hostId, &b.remotePath).await else { return Ok(fetched) };
    let (r, target) = (root.clone(), remote.clone());
    let (local, behind) = tokio::task::spawn_blocking(move || {
        let local = gitLocal::localHead(&r);
        let behind = local.as_ref().is_some_and(|l| l.commit != target.commit && gitLocal::isAncestor(&r, &l.commit, &target.commit));
        (local, behind)
    })
    .await
    .map_err(|_| fail("本机 git 查询异常"))?;
    let Some(local) = local else { return Ok(fetched) };
    let branchText = remote.branch.as_deref().unwrap_or("HEAD");
    if local.commit == remote.commit {
        return Ok(SyncHistoryResult { followed: true, message: format!("本机 git 已在远端提交 {}（{branchText}）", short(&remote.commit)), ..fetched });
    }
    if !behind {
        let (r, reference, head) = (root.clone(), format!("refs/remotes/coda-remote/{branchText}"), local.commit.clone());
        if tokio::task::spawn_blocking(move || gitLocal::wasTipOf(&r, &reference, &head)).await.unwrap_or(false) {
            let message = format!("{}；远端改写过提交历史，本机还停在改写前的提交 {}，没有自动移动——确认不再需要它后，可在本机执行 git reset coda-remote/{branchText}", fetched.message, short(&local.commit));
            return Ok(SyncHistoryResult { message, ..fetched });
        }
        let message = format!("{}；本机 git 有远端没有的提交，没有跟上——先把本机提交推到远端，或在本机自行合并 coda-remote/{branchText}", fetched.message);
        return Ok(SyncHistoryResult { message, ..fetched });
    }
    let (r, head) = (root.clone(), remote.clone());
    let git = tokio::task::spawn_blocking(move || gitLocal::followHead(&r, &head)).await.map_err(|_| fail("本机 git 跟随异常"))?;
    // 本机 HEAD 是我们移动的：重新记下两端 HEAD，不当作切换分支暂停，并刷新「远端有新提交」
    {
        let mut st = rt.st.lock();
        (st.remoteHead, st.localHead) = (None, None);
    }
    let _ = super::heads::checkHeads(hub, rt, &b.hostId, true).await;
    let followed = !matches!(git.outcome, SyncGitFollowOutcome::Skipped);
    let message = if fetched.commits > 0 { format!("已取入 {} 个远端提交；{}", fetched.commits, git.message) } else { git.message };
    Ok(SyncHistoryResult { followed, message, ..fetched })
}

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// 把远端 `dir` 里 `refName`（`refs/heads/<分支>` 或 `HEAD`）本机缺的提交经 `git bundle` 取入本机仓库 `root`，
/// 写到 `refs/remotes/coda-remote/<分支或 HEAD>`（不执行钩子、不动工作树与当前分支）；返回取入的提交数，本机已全有时为 0。
pub(crate) async fn fetchRemoteRef(hub: &RemoteHub, hostId: &str, dir: &str, root: &std::path::Path, refName: &str, branch: Option<&str>, bundle: &std::path::Path) -> Result<u32, RemoteError> {
    if !safeRef(refName) {
        return Err(RemoteError::bad("分支名含不支持的字符"));
    }
    // 本机已有的提交（HEAD 与最近的分支、远程跟踪引用）里远端认得的都排除，只传本机真正缺的
    let mut known: Vec<String> = gitLocal::localHead(root).map(|l| l.commit).into_iter().collect();
    known.extend(gitLocal::refTips(root, 16).into_iter().map(|(_, oid)| oid));
    known.retain(|c| isHex(c));
    known.dedup();
    let pre = std::iter::once("A=''\n".to_owned())
        .chain(known.iter().map(|c| format!("EX=$(git rev-parse -q --verify {c}^{{commit}} 2>/dev/null) && A=\"$A ^$EX\"\n")))
        .collect::<String>();
    let quoted = shellQuote(dir);
    let countScript = format!("cd -- {quoted} || exit 3\n{pre}git rev-list --count {refName} $A\nexit 0\n");
    let script = format!("cd -- {quoted} || exit 3\n{pre}git -c core.hooksPath=/dev/null bundle create - {refName} $A 2>/dev/null || exit 4\n");
    let counted = String::from_utf8_lossy(&runSh(hub, hostId, &countScript, None, Duration::from_secs(30)).await?).trim().parse::<u32>().unwrap_or(0);
    if counted == 0 {
        return Ok(0);
    }
    receiveBundle(hub, hostId, &script, bundle).await?;
    let target = format!("refs/remotes/coda-remote/{}", branch.unwrap_or("HEAD"));
    let fetched = fetchBundle(root, bundle, refName, &target).await;
    let _ = std::fs::remove_file(bundle);
    fetched.map(|()| counted)
}

async fn receiveBundle(hub: &RemoteHub, hostId: &str, script: &str, path: &std::path::Path) -> Result<(), RemoteError> {
    let mut stream = hub.connections.openStream(hostId, script, StreamClass::Bulk, Duration::from_secs(30)).await?;
    let mut file = std::fs::File::create(path).map_err(|_| fail("无法写入临时文件"))?;
    let mut exit = None;
    while let Some(item) = stream.items.recv().await {
        match item {
            StreamItem::Stdout(bytes) => file.write_all(&bytes).map_err(|_| fail("无法写入临时文件"))?,
            StreamItem::Exit(code) => {
                exit = code;
                break;
            }
            StreamItem::Stderr => {}
        }
    }
    if exit != Some(0) {
        let _ = std::fs::remove_file(path);
        return Err(fail("远端生成提交包失败"));
    }
    Ok(())
}

/// 目标是 Coda 自己的远程跟踪引用，对端改写历史（amend、变基）后也要能更新，所以强制。
async fn fetchBundle(root: &std::path::Path, bundle: &std::path::Path, refName: &str, target: &str) -> Result<(), RemoteError> {
    let (root, bundle, spec) = (root.to_path_buf(), bundle.to_path_buf(), format!("+{refName}:{target}"));
    let ok = tokio::task::spawn_blocking(move || gitLocal::git(&root).arg("fetch").arg(&bundle).arg(&spec).status().is_ok_and(|s| s.success())).await.unwrap_or(false);
    if ok { Ok(()) } else { Err(fail("本机取入提交失败")) }
}

pub(crate) async fn historyPush(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>) -> Result<SyncHistoryResult, RemoteError> {
    let b = rt.binding();
    let root = rt.root();
    let local = gitLocal::localHead(&root).ok_or_else(|| RemoteError::bad("本机目录不是 git 仓库"))?;
    let refName = local.branch.as_ref().map_or("HEAD".to_owned(), |br| format!("refs/heads/{br}"));
    if !safeRef(&refName) {
        return Err(RemoteError::bad("分支名含不支持的字符"));
    }
    let remote = remoteHead(hub, &b.hostId, &b.remotePath).await;
    let exclude = remote.as_ref().map(|r| r.commit.clone()).filter(|c| isHex(c) && gitLocal::hasCommit(&root, c));
    let (r2, ref2, ex2) = (root.clone(), refName.clone(), exclude.clone());
    let bundle = rt.dir.join("history-push.bundle");
    let (bundlePath, count) = {
        let bundle = bundle.clone();
        tokio::task::spawn_blocking(move || -> Option<(std::path::PathBuf, u32)> {
            let mut args = vec!["rev-list".to_owned(), "--count".to_owned(), ref2.clone()];
            if let Some(e) = &ex2 {
                args.push(format!("^{e}"));
            }
            let n = gitLocal::output(&r2, &args.iter().map(String::as_str).collect::<Vec<_>>())?.parse().ok()?;
            let mut make = gitLocal::git(&r2);
            make.args(["bundle", "create"]).arg(&bundle).arg(&ref2);
            if let Some(e) = &ex2 {
                make.arg(format!("^{e}"));
            }
            make.status().ok()?.success().then_some((bundle, n))
        })
        .await
        .ok()
        .flatten()
        .ok_or_else(|| fail("本机没有可推送的新提交"))?
    };
    if count == 0 {
        let _ = std::fs::remove_file(&bundlePath);
        return Ok(SyncHistoryResult { commits: 0, branch: local.branch, followed: false, message: "远端已包含本机的全部提交".to_owned() });
    }
    let target = format!("refs/remotes/coda-local/{}", local.branch.as_deref().unwrap_or("HEAD"));
    let tmp = format!("\"{cacheRootExpr}/sync/{}/push.bundle\"", rt.id);
    let script = format!(
        "T={tmp}\nmkdir -p \"$(dirname \"$T\")\"\ncat > \"$T\" || exit 4\ncd -- {} || exit 3\ngit -c core.hooksPath=/dev/null fetch \"$T\" +{}:{} >/dev/null 2>&1; rc=$?\nrm -f \"$T\"\nexit $rc\n",
        shellQuote(&b.remotePath),
        shellQuote(&refName),
        shellQuote(&target)
    );
    let sent = sendBundle(hub, &b.hostId, &script, &bundlePath).await;
    let _ = std::fs::remove_file(&bundlePath);
    sent?;
    Ok(SyncHistoryResult { commits: count, branch: local.branch, followed: false, message: format!("已把 {count} 个本机提交取入远端（{target}），远端工作区未改动") })
}

async fn sendBundle(hub: &RemoteHub, hostId: &str, script: &str, path: &std::path::Path) -> Result<(), RemoteError> {
    let mut stream = hub.connections.openStream(hostId, script, StreamClass::Bulk, Duration::from_secs(30)).await?;
    let input = stream.input();
    let data = std::fs::read(path).map_err(|_| fail("无法读取提交包"))?;
    tokio::spawn(async move {
        for chunk in data.chunks(64 * 1024) {
            if input.write(Bytes::copy_from_slice(chunk)).await.is_err() {
                return;
            }
        }
        input.finish().await;
    });
    while let Some(item) = stream.items.recv().await {
        if let StreamItem::Exit(code) = item {
            return if code == Some(0) { Ok(()) } else { Err(fail("远端取入提交失败")) };
        }
    }
    Err(fail("远端取入提交失败"))
}
