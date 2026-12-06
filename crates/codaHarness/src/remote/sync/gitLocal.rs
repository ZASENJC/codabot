//! 本机 git 调用：`HEAD`、祖先判断、历史回流用的 `bundle` 与 `fetch`，以及切换工作树后的 `HEAD` 跟随。
//! 一律禁用钩子（`core.hooksPath` 指向空设备）、不读用户交互、不触碰工作区文件；只有跟随会移动分支引用、`HEAD` 与暂存区。

use super::super::syncApi::{GitHead, SyncGitFollow, SyncGitFollowOutcome};
use std::path::Path;
use std::process::{Command, Stdio};

#[cfg(windows)]
const nullDevice: &str = "NUL";
#[cfg(not(windows))]
const nullDevice: &str = "/dev/null";

pub(crate) fn git(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(root).args(["-c", &format!("core.hooksPath={nullDevice}"), "-c", "core.fsmonitor=false"]).env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

pub(crate) fn output(root: &Path, args: &[&str]) -> Option<String> {
    let out = git(root).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub(crate) fn localHead(root: &Path) -> Option<GitHead> {
    if std::fs::symlink_metadata(root.join(".git")).is_err() {
        return None;
    }
    let commit = output(root, &["rev-parse", "HEAD"])?;
    let branch = output(root, &["symbolic-ref", "-q", "--short", "HEAD"]).filter(|b| !b.is_empty());
    Some(GitHead { commit, branch })
}

/// `old` 是否为 `new` 的祖先（普通提交推进）。
pub(crate) fn isAncestor(root: &Path, old: &str, new: &str) -> bool {
    git(root).args(["merge-base", "--is-ancestor", old, new]).status().is_ok_and(|s| s.success())
}

/// 本机是否已有该提交对象。
pub(crate) fn hasCommit(root: &Path, commit: &str) -> bool {
    git(root).args(["cat-file", "-e", &format!("{commit}^{{commit}}")]).status().is_ok_and(|s| s.success())
}

pub(crate) fn dirtyCount(root: &Path) -> u32 {
    output(root, &["status", "--porcelain", "-uall"]).map(|t| t.lines().count() as u32).unwrap_or(0)
}

/// 解析 `git status --porcelain=v1 -z`：返回改动与未跟踪的路径（相对仓库根；重命名、复制只取新路径）。
pub(crate) fn parseStatusZ(raw: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut records = raw.split(|b| *b == 0);
    while let Some(record) = records.next() {
        let (Some(status), Some(path)) = (record.get(..2), record.get(3..)) else { continue };
        if let Ok(path) = std::str::from_utf8(path)
            && !path.is_empty()
        {
            out.push(path.to_owned());
        }
        if status.iter().any(|b| matches!(b, b'R' | b'C')) {
            records.next();
        }
    }
    out
}

/// 把相对仓库根的路径换成相对同步根（`prefix` 为 `git rev-parse --show-prefix`），同步根之外的丢弃。
pub(crate) fn underPrefix(prefix: &str, paths: Vec<String>) -> Vec<String> {
    paths.into_iter().filter_map(|p| p.strip_prefix(prefix).filter(|rest| !rest.is_empty()).map(str::to_owned)).collect()
}

/// 本机同步根之下未提交的改动路径（含未跟踪文件），相对同步根；同步根可以是仓库的子目录。
pub(crate) fn dirtyPaths(root: &Path) -> Vec<String> {
    let Some(prefix) = git(root).args(["rev-parse", "--show-prefix"]).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim_end_matches(['\n', '\r']).to_owned()) else {
        return Vec::new();
    };
    git(root).args(["status", "--porcelain=v1", "-z", "-uall", "--", "."]).output().ok().filter(|o| o.status.success()).map(|o| underPrefix(&prefix, parseStatusZ(&o.stdout))).unwrap_or_default()
}

fn run(root: &Path, args: &[&str]) -> bool {
    git(root).args(args).stdout(Stdio::null()).status().is_ok_and(|s| s.success())
}

const followReason: &str = "coda: follow remote worktree";

/// 该分支是否已在本机的另一个工作树里检出（那时移动它会改到别人的工作树）。
fn checkedOutElsewhere(root: &Path, refName: &str) -> bool {
    checkedOutExcept(root, refName, std::fs::canonicalize(root).ok().as_deref())
}

/// 该分支是否在 `except` 之外的某个本机工作树里检出（`except` 为空时任何工作树都算）。
fn checkedOutExcept(root: &Path, refName: &str, except: Option<&Path>) -> bool {
    let Some(text) = output(root, &["worktree", "list", "--porcelain"]) else { return false };
    let mut path: Option<&str> = None;
    for line in text.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            path = Some(p);
        } else if line.strip_prefix("branch ") == Some(refName)
            && let Some(p) = path
            && (except.is_none() || std::fs::canonicalize(p).ok().as_deref() != except)
        {
            return true;
        }
    }
    false
}

/// 本机仓库的主工作树（`git worktree list` 的第一项）；`root` 须是某个工作树的根目录。裸仓库返回 `None`。
pub(crate) fn mainWorktree(root: &Path) -> Option<std::path::PathBuf> {
    let text = output(root, &["worktree", "list", "--porcelain"])?;
    let mut blocks = text.split("\n\n");
    let first = blocks.next()?;
    if first.lines().any(|l| l == "bare") {
        return None;
    }
    first.lines().find_map(|l| l.strip_prefix("worktree ")).map(std::path::PathBuf::from)
}

/// `root` 是否为 git 工作树的根目录（`Some(true)`）、仓库里的子目录（`Some(false)`），或不在任何仓库里（`None`）。
pub(crate) fn worktreeRoot(root: &Path) -> Option<bool> {
    let top = output(root, &["rev-parse", "--show-toplevel"])?;
    let canon = |p: &Path| std::fs::canonicalize(p).ok();
    Some(canon(Path::new(&top)).is_some_and(|t| Some(t) == canon(root)))
}

/// 从本机仓库新建工作树到 `target`，检出远端工作树的同一提交（提交须已在本机）。分支规则与 [`followHead`] 一致：
/// 同名分支不存在就新建；落后且没在任何工作树检出就快进后检出；否则分离在该提交上，不动本机分支。
pub(crate) fn addWorktree(main: &Path, target: &Path, head: &GitHead) -> Result<SyncGitFollow, String> {
    let commit = head.commit.as_str();
    if !commit.bytes().all(|b| b.is_ascii_hexdigit()) || !hasCommit(main, commit) {
        return Err("本机没有远端工作树的提交".to_owned());
    }
    let path = target.to_string_lossy().into_owned();
    let add = |args: &[&str]| git(main).args(["worktree", "add", "-q"]).args(args).stdout(Stdio::null()).status().is_ok_and(|s| s.success());
    let branch = head.branch.as_deref().filter(|b| run(main, &["check-ref-format", "--branch", b]));
    if let Some(branch) = branch {
        let refName = format!("refs/heads/{branch}");
        let current = output(main, &["rev-parse", "-q", "--verify", &format!("{refName}^{{commit}}")]);
        match current.as_deref() {
            None if add(&["-b", branch, &path, commit]) => {
                return Ok(SyncGitFollow { outcome: SyncGitFollowOutcome::Branch, branch: Some(branch.to_owned()), message: format!("本机新建分支 {branch}（{}）并检出到新工作树", short(commit)) });
            }
            Some(c) if (c == commit || isAncestor(main, c, commit)) && !checkedOutExcept(main, &refName, None) => {
                let moved = c == commit || run(main, &["update-ref", "-m", followReason, &refName, commit, c]);
                if moved && add(&[&path, branch]) {
                    let how = if c == commit { "检出本机分支" } else { "把本机分支快进后检出" };
                    return Ok(SyncGitFollow { outcome: SyncGitFollowOutcome::Branch, branch: Some(branch.to_owned()), message: format!("本机{how} {branch}（{}）", short(commit)) });
                }
            }
            _ => {}
        }
        if add(&["--detach", &path, commit]) {
            return Ok(SyncGitFollow {
                outcome: SyncGitFollowOutcome::Detached,
                branch: Some(branch.to_owned()),
                message: format!("本机分支 {branch} 与远端不一致（有远端没有的提交，或已在本机别的工作树检出），没有改动它；新工作树分离在 {} 上", short(commit)),
            });
        }
        return Err("本机 git worktree add 失败".to_owned());
    }
    if add(&["--detach", &path, commit]) {
        return Ok(SyncGitFollow { outcome: SyncGitFollowOutcome::Detached, branch: None, message: format!("远端工作树处于分离状态，本机新工作树也分离在 {} 上", short(commit)) });
    }
    Err("本机 git worktree add 失败".to_owned())
}

/// 删除本机工作树（含未跟踪与被忽略的文件）并清理工作树记录；分支与提交保留。
pub(crate) fn removeWorktree(main: &Path, target: &Path) -> bool {
    let path = target.to_string_lossy().into_owned();
    let removed = run(main, &["worktree", "remove", "--force", &path]);
    let _ = run(main, &["worktree", "prune"]);
    removed
}

fn short(commit: &str) -> &str {
    commit.get(..8).unwrap_or(commit)
}

/// 让本机 `HEAD` 跟到远端工作树的提交（提交须已在本机）：同名分支不存在就新建，落后就快进，再把 `HEAD` 指过去；
/// 本机同名分支有远端没有的提交（或在本机别的工作树检出）时不动它，`HEAD` 分离在远端提交上。
/// 最后 `git reset`（mixed）让暂存区与 `HEAD` 一致；工作区文件由同步负责，这里不改。
pub(crate) fn followHead(root: &Path, head: &GitHead) -> SyncGitFollow {
    let commit = head.commit.as_str();
    let fail = |message: &str| SyncGitFollow { outcome: SyncGitFollowOutcome::Skipped, branch: None, message: message.to_owned() };
    if !commit.bytes().all(|b| b.is_ascii_hexdigit()) || !hasCommit(root, commit) {
        return fail("本机没有远端工作树的提交，git 没有跟随");
    }
    if let Some(branch) = head.branch.as_deref().filter(|b| run(root, &["check-ref-format", "--branch", b])) {
        let refName = format!("refs/heads/{branch}");
        let current = output(root, &["rev-parse", "-q", "--verify", &format!("{refName}^{{commit}}")]);
        let movable = match current.as_deref() {
            None => true,
            Some(c) => c == commit || isAncestor(root, c, commit),
        };
        if movable && !checkedOutElsewhere(root, &refName) {
            let moved = match current.as_deref() {
                Some(c) if c == commit => true,
                Some(c) => run(root, &["update-ref", "-m", followReason, &refName, commit, c]),
                None => run(root, &["update-ref", "-m", followReason, &refName, commit, ""]),
            };
            if !moved || !run(root, &["symbolic-ref", "-m", followReason, "HEAD", &refName]) || !run(root, &["reset", "-q"]) {
                return fail("本机 git 跟随失败（移动分支或 HEAD 时出错）");
            }
            let how = match current.as_deref() {
                None => "新建了本机分支",
                Some(c) if c == commit => "切到本机分支",
                Some(_) => "把本机分支快进后切到",
            };
            return SyncGitFollow { outcome: SyncGitFollowOutcome::Branch, branch: Some(branch.to_owned()), message: format!("本机 git {how} {branch}（{}）", short(commit)) };
        }
        if !detach(root, commit) {
            return fail("本机 git 跟随失败（分离 HEAD 时出错）");
        }
        return SyncGitFollow {
            outcome: SyncGitFollowOutcome::Detached,
            branch: Some(branch.to_owned()),
            message: format!("本机分支 {branch} 与远端不一致（有远端没有的提交，或已在本机别的工作树检出），没有改动它；本机 HEAD 暂时分离在远端提交 {} 上", short(commit)),
        };
    }
    if !detach(root, commit) {
        return fail("本机 git 跟随失败（分离 HEAD 时出错）");
    }
    SyncGitFollow { outcome: SyncGitFollowOutcome::Detached, branch: None, message: format!("远端工作树处于分离状态，本机 HEAD 也分离在 {} 上", short(commit)) }
}

fn detach(root: &Path, commit: &str) -> bool {
    run(root, &["update-ref", "--no-deref", "-m", followReason, "HEAD", commit]) && run(root, &["reset", "-q"])
}
