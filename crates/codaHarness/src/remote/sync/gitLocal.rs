//! 本机 git 调用：`HEAD`、祖先判断、历史回流用的 `bundle` 与 `fetch`。
//! 一律禁用钩子（`core.hooksPath` 指向空设备）、不读用户交互、不触碰工作树与当前分支。

use super::super::syncApi::GitHead;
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
