//! 提交历史回流（设计 §6.1）：只含对端缺失提交的 `git bundle` 经 `exec` 通道流式传输，
//! 再由接收端 `git fetch <bundle>` 取入独立的远程跟踪引用（不执行钩子、不动工作树与当前分支）。

use super::super::execStream::{StreamClass, StreamItem};
use super::super::remoteShell::{cacheRootExpr, shellQuote};
use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::gitLocal;
use super::remoteScan::runSh;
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
    let target = target.to_owned();
    let ok = tokio::task::spawn_blocking(move || {
        gitLocal::clearRefConflicts(&root, "refs/remotes/coda-remote", &target);
        gitLocal::git(&root).args(["fetch", "--no-recurse-submodules"]).arg(&bundle).arg(&spec).status().is_ok_and(|s| s.success())
    })
    .await
    .unwrap_or(false);
    if ok { Ok(()) } else { Err(fail("本机取入提交失败")) }
}

/// 把本机分支 `branch` 上远端缺的提交发到远端的 `refs/remotes/coda-local/<branch>`，返回提交数；远端工作区不动。
pub(crate) async fn sendCommits(hub: &RemoteHub, rt: &Arc<Runtime>, local: &GitHead, branch: &str, remote: &GitHead) -> Result<u32, RemoteError> {
    let b = rt.binding();
    let root = rt.root();
    let refName = format!("refs/heads/{branch}");
    if !safeRef(&refName) {
        return Err(RemoteError::bad("分支名含不支持的字符"));
    }
    let target = shellQuote(&format!("refs/remotes/coda-local/{branch}"));
    let bundle = rt.dir.join("history-push.bundle");
    let (made, commit) = (bundle.clone(), local.commit.clone());
    let known = [remote.commit.clone(), format!("refs/remotes/coda-remote/{}", remote.branch.as_deref().unwrap_or("HEAD"))];
    let count = tokio::task::spawn_blocking(move || -> Option<u32> {
        // 远端认得的提交：它现在的，或上次从它取来的
        let exclude: Vec<String> = known.iter().filter_map(|k| gitLocal::output(&root, &["rev-parse", "-q", "--verify", &format!("{k}^{{commit}}")])).map(|c| format!("^{c}")).collect();
        let mut range = vec![commit.as_str()];
        range.extend(exclude.iter().map(String::as_str));
        let count = gitLocal::countCommits(&root, &range);
        if count > 0 {
            let ok = gitLocal::git(&root).args(["bundle", "create", "-q"]).arg(&made).arg(&refName).args(&exclude).stdout(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
            return ok.then_some(count);
        }
        Some(0)
    })
    .await
    .ok()
    .flatten()
    .ok_or_else(|| fail("本机打包提交失败"))?;
    let repo = shellQuote(&b.remotePath);
    // 与目标互为前缀的旧引用会挡住它
    let clear = format!("git for-each-ref --format='%(refname)' refs/remotes/coda-local | while IFS= read -r o; do\ncase {target} in \"$o\"/*) git update-ref -d \"$o\";; esac\ncase \"$o\" in {target}/*) git update-ref -d \"$o\";; esac\ndone\n");
    let commit = &local.commit;
    if count == 0 {
        // 远端早有这些提交，只差引用
        runSh(hub, &b.hostId, &format!("cd -- {repo} || exit 3\n{clear}git update-ref {target} {commit}\n"), None, Duration::from_secs(30)).await?;
        return Ok(0);
    }
    let tmp = format!("\"{cacheRootExpr}/sync/{}/push.bundle\"", rt.id);
    // 取到的必须正是主人确认过的那个提交
    let script = format!(
        "T={tmp}\nmkdir -p \"$(dirname \"$T\")\"\ncat > \"$T\" || exit 4\ncd -- {repo} || exit 3\ngit -c core.hooksPath=/dev/null fetch -q --no-recurse-submodules \"$T\" {src} >/dev/null 2>&1; rc=$?\nrm -f \"$T\"\n[ $rc -eq 0 ] || exit $rc\n{clear}git update-ref {target} {commit}\n",
        src = shellQuote(&format!("refs/heads/{branch}")),
    );
    let sent = sendBundle(hub, &b.hostId, &script, &bundle).await;
    let _ = std::fs::remove_file(&bundle);
    sent.map(|()| count)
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
