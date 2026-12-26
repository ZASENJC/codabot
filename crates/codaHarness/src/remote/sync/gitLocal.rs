//! 本机 git 调用：`HEAD`、祖先判断、提交差异与检出。一律禁用钩子（`core.hooksPath` 指向空设备）、不读用户交互；
//! 只有 [`checkout`] 会改动分支、`HEAD`、暂存区与工作区，且从不覆盖未提交的改动。

use super::super::syncApi::{GitHead, SyncGitFollow, SyncGitFollowOutcome};
use std::path::Path;
use std::process::{Command, Stdio};

#[cfg(windows)]
const nullDevice: &str = "NUL";
#[cfg(not(windows))]
const nullDevice: &str = "/dev/null";

pub(crate) fn git(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    #[cfg(target_os = "linux")]
    {
        coda_core::linuxEnv::stripFlatpakLibraryPath(&mut cmd);
        cmd.env("PATH", coda_core::linuxEnv::augmentedPath(None));
    }
    cmd.current_dir(root)
        .args(["-c", &format!("core.hooksPath={nullDevice}"), "-c", "core.fsmonitor=false"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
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

fn run(root: &Path, args: &[&str]) -> bool {
    git(root).args(args).stdout(Stdio::null()).status().is_ok_and(|s| s.success())
}

const moveReason: &str = "coda: sync";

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

/// 从本机仓库新建工作树到 `target`，检出远端工作树的同一提交（提交须已在本机）。同名分支不存在就新建；落后且没在任何工作树检出就快进后检出；否则分离在该提交上，不动本机分支。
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
                let moved = c == commit || run(main, &["update-ref", "-m", moveReason, &refName, commit, c]);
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

/// 没做完的 git 操作留下的标记（相对 git 目录）与名称。
pub(crate) const operations: [(&str, &str); 5] = [("MERGE_HEAD", "合并"), ("rebase-merge", "变基"), ("rebase-apply", "变基"), ("CHERRY_PICK_HEAD", "拣选提交"), ("REVERT_HEAD", "还原提交")];

/// 分支当前的提交；分支不存在为 `None`。
pub(crate) fn branchTip(root: &Path, branch: &str) -> Option<String> {
    output(root, &["rev-parse", "-q", "--verify", &format!("refs/heads/{branch}^{{commit}}")])
}

pub(crate) fn validBranch(root: &Path, branch: &str) -> bool {
    !branch.starts_with('-') && run(root, &["check-ref-format", "--branch", branch])
}

/// 分支是否已在本机的另一个工作树里检出。
pub(crate) fn branchElsewhere(root: &Path, branch: &str) -> bool {
    checkedOutElsewhere(root, &format!("refs/heads/{branch}"))
}

/// 该提交是否能从某个引用到达（离开分离的 `HEAD` 前确认不会丢掉提交）。
pub(crate) fn reachable(root: &Path, commit: &str) -> bool {
    output(root, &["for-each-ref", "--contains", commit, "--count=1", "--format=%(refname)"]).is_some_and(|o| !o.is_empty())
}

/// `range` 里的提交数。
pub(crate) fn countCommits(root: &Path, range: &[&str]) -> u32 {
    let mut args = vec!["rev-list", "--count"];
    args.extend(range);
    output(root, &args).and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// 本机没做完的 git 操作（合并、变基等）；这时移动 `HEAD` 或暂存区会毁掉它的状态。
pub(crate) fn operationInProgress(root: &Path) -> Option<&'static str> {
    operations
        .into_iter()
        .find(|(name, _)| output(root, &["rev-parse", "--git-path", name]).is_some_and(|path| root.join(path).exists()))
        .map(|(_, text)| text)
}

const gitlinkMode: &str = "160000";

/// 两个提交间的一处文件差异；`entry` 为新提交里的模式与对象名，删除时为 `None`。
#[derive(Clone, Debug)]
pub(crate) struct TreeChange {
    pub path: String,
    pub added: bool,
    pub oldOid: String,
    /// 旧一侧、新一侧是否为子模块（只记提交号，内容由子模块自己管）。
    pub gitlink: (bool, bool),
    pub entry: Option<(String, String)>,
}

/// 空树：还没有提交的仓库按它比较（git 内置认得，不必写入对象库）。
fn emptyTree(root: &Path) -> Option<String> {
    piped(root, &["hash-object", "-t", "tree", "--stdin"], Vec::new()).map(|o| String::from_utf8_lossy(&o).trim().to_owned())
}

/// `old` 到 `new` 的全部文件差异；`old` 为 `None` 表示从空开始。
pub(crate) fn treeChanges(root: &Path, old: Option<&str>, new: &str) -> Option<Vec<TreeChange>> {
    let base = match old {
        Some(c) => c.to_owned(),
        None => emptyTree(root)?,
    };
    let out = git(root).args(["diff-tree", "-r", "-z", "--raw", "--no-abbrev", "--no-renames", &base, new]).output().ok().filter(|o| o.status.success())?;
    let mut fields = out.stdout.split(|b| *b == 0);
    let mut list = Vec::new();
    while let Some(header) = fields.next().filter(|h| !h.is_empty()) {
        let path = String::from_utf8(fields.next()?.to_vec()).ok()?;
        let header = String::from_utf8_lossy(header).into_owned();
        let parts: Vec<&str> = header.trim_start_matches(':').split(' ').collect();
        let [oldMode, mode, oldOid, oid, status] = parts[..] else { return None };
        list.push(TreeChange { path, added: status == "A", oldOid: oldOid.to_owned(), gitlink: (oldMode == gitlinkMode, mode == gitlinkMode), entry: (status != "D").then(|| (mode.to_owned(), oid.to_owned())) });
    }
    Some(list)
}

/// `git diff` 列出的路径；失败为 `None`。
fn diffNames(root: &Path, index: Option<&Path>, args: &[&str]) -> Option<std::collections::HashSet<String>> {
    let mut cmd = git(root);
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    let out = cmd.args(["diff", "--no-ext-diff", "--no-renames", "--name-only", "-z"]).args(args).output().ok().filter(|o| o.status.success())?;
    Some(out.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect())
}

/// 工作区（含已删除）相对某提交有改动的已跟踪路径，按 git 的规则比较（换行转换等过滤器生效）。
pub(crate) fn changedSince(root: &Path, commit: &str) -> Option<std::collections::HashSet<String>> {
    let mut changed = diffNames(root, None, &[commit, "--"])?;
    changed.extend(hiddenChanges(root, commit)?);
    Some(changed)
}

/// 标了 `skip-worktree` 或 `assume-unchanged`、内容却与 `commit` 不同的路径：`git diff` 不报它们，但仍是主人没提交的改动。
/// 稀疏检出中本来就不在工作区的不算。
pub(crate) fn hiddenChanges(root: &Path, commit: &str) -> Option<Vec<String>> {
    let out = git(root).args(["ls-files", "-v", "-z"]).output().ok().filter(|o| o.status.success())?;
    let marked: Vec<(bool, String)> = out
        .stdout
        .split(|b| *b == 0)
        .filter(|r| r.len() > 2 && (r[0] == b'S' || r[0].is_ascii_lowercase()))
        .map(|r| (r[0].eq_ignore_ascii_case(&b's'), String::from_utf8_lossy(&r[2..]).into_owned()))
        .collect();
    if marked.is_empty() {
        return Some(Vec::new());
    }
    let tree = lsTree(root, commit)?;
    let mut changed = Vec::new();
    let mut files = Vec::new();
    for (skipped, path) in marked {
        match std::fs::symlink_metadata(root.join(&path)) {
            Ok(m) if m.is_file() && !path.contains('\n') => files.push(path),
            Ok(m) if m.is_dir() => {}
            Err(_) if skipped => {}
            _ => changed.push(path),
        }
    }
    if !files.is_empty() {
        // 按路径套用换行转换等过滤器后再比
        let input: Vec<u8> = files.iter().flat_map(|p| format!("{p}\n").into_bytes()).collect();
        let raw = piped(root, &["hash-object", "--stdin-paths"], input)?;
        let text = String::from_utf8_lossy(&raw).into_owned();
        let oids: Vec<&str> = text.lines().collect();
        if oids.len() != files.len() {
            return None;
        }
        changed.extend(files.into_iter().zip(oids).filter(|(p, oid)| tree.get(p).is_none_or(|t| t.oid != *oid)).map(|(p, _)| p));
    }
    Some(changed)
}

/// 把这些路径在暂存区里的条目换成新提交里的（删除的去掉）。
fn stageEntries(root: &Path, index: Option<&Path>, items: &[&TreeChange]) -> bool {
    let zero = "0".repeat(items.first().map_or(40, |c| c.oldOid.len()));
    let mut input = Vec::new();
    for c in items {
        match &c.entry {
            Some((mode, oid)) => input.extend(format!("{mode} {oid}\t{}\0", c.path).into_bytes()),
            None => input.extend(format!("0 {zero}\t{}\0", c.path).into_bytes()),
        }
    }
    let mut cmd = git(root);
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    let Ok(mut child) = cmd.args(["update-index", "-z", "--index-info"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn() else { return false };
    let written = child.stdin.take().is_some_and(|mut stdin| {
        use std::io::Write;
        stdin.write_all(&input).is_ok()
    });
    child.wait().is_ok_and(|s| s.success()) && written
}

/// 是否为还有内容的目录。
fn occupied(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) && std::fs::read_dir(path).map_or(true, |mut d| d.next().is_some())
}

/// 两个路径是否为同一个文件。
fn sameFile(a: &Path, b: &Path) -> bool {
    let (Ok(x), Ok(y)) = (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (x.dev(), x.ino()) == (y.dev(), y.ino())
    }
    #[cfg(not(unix))]
    {
        x.len() == y.len() && x.modified().ok() == y.modified().ok()
    }
}

/// 清掉 `prefix` 下与 `target` 互为前缀、会让它建不出来的引用（对端先有 `feat`，删掉后又建了 `feat/x`）。
pub(crate) fn clearRefConflicts(root: &Path, prefix: &str, target: &str) {
    for old in output(root, &["for-each-ref", "--format=%(refname)", prefix]).unwrap_or_default().lines() {
        if target.starts_with(&format!("{old}/")) || old.starts_with(&format!("{target}/")) {
            let _ = run(root, &["update-ref", "-d", old]);
        }
    }
}

/// 检出失败的原因。
pub(crate) enum CheckoutError {
    /// 这些文件有未提交的改动，检出会覆盖它们；什么都没动。
    Blocked(Vec<String>),
    Failed(String),
}

/// 检出要去的位置。
pub(crate) enum CheckoutTo<'a> {
    /// 分支指到该提交并检出（分支不存在就新建）；调用方须先确认不会丢掉分支自己的提交。
    Branch(&'a str),
    Detached,
}

/// 检出结果：由 git 写入工作区的改动（原本就已是新内容的不算）。
pub(crate) struct Checkout {
    pub written: Vec<TreeChange>,
}

/// 工作区从 `old` 换到提交 `new`。与新提交无关的未提交改动和暂存内容原样保留；会被覆盖时拒绝并列出文件，什么都不动。
/// 工作区里已经是新提交内容的文件（联调时直接传过来的）先写进暂存区再检出，不当作会被覆盖的改动；
/// `carry` 认定的文件保留工作区内容，只让 git 记到新提交上。
pub(crate) fn checkout(root: &Path, old: Option<&str>, new: &str, to: &CheckoutTo<'_>, temp: &Path, carry: &dyn Fn(&str) -> bool) -> Result<Checkout, CheckoutError> {
    let failed = |m: &str| CheckoutError::Failed(m.to_owned());
    let changes = treeChanges(root, old, new).ok_or_else(|| failed("读不到两个提交之间的差异"))?;
    let (dirty, staged) = match old {
        Some(c) => (changedSince(root, c).ok_or_else(|| failed("读不到本机未提交的改动"))?, diffNames(root, None, &["--cached", c, "--"]).ok_or_else(|| failed("读不到本机暂存区"))?),
        None => Default::default(),
    };
    let exists = |p: &str| std::fs::symlink_metadata(root.join(p)).is_ok();
    // 只改大小写或 Unicode 形式的改名：不区分的文件系统上新名字已经“存在”，其实就是要删的旧文件，交给 git 处理
    let removed: std::collections::HashMap<String, &str> = changes.iter().filter(|c| c.entry.is_none()).map(|c| (super::names::caseKey(&c.path, true), c.path.as_str())).collect();
    let renamed = |p: &str| removed.get(&super::names::caseKey(p, true)).is_some_and(|old| sameFile(&root.join(old), &root.join(p)));
    let touched: Vec<&TreeChange> =
        changes.iter().filter(|c| c.gitlink == (false, false) && (dirty.contains(&c.path) || staged.contains(&c.path) || (c.added && exists(&c.path) && !renamed(&c.path)))).collect();
    let mut ready: Vec<&TreeChange> = Vec::new();
    // 子模块换成同名文件或链接时 git 会连目录一起删掉，里面可能有主人的内容
    let mut blocked: Vec<String> = changes.iter().filter(|c| c.gitlink == (true, false) && c.entry.is_some() && occupied(&root.join(&c.path))).map(|c| c.path.clone()).collect();
    if !touched.is_empty() {
        // 用一份只含这些条目的临时暂存区比较工作区与新提交，换行转换等过滤规则照常生效
        let present: Vec<&TreeChange> = touched.iter().copied().filter(|c| c.entry.is_some()).collect();
        let _ = std::fs::remove_file(temp);
        let differing = if present.is_empty() {
            Some(Default::default())
        } else {
            stageEntries(root, Some(temp), &present).then(|| diffNames(root, Some(temp), &["--"])).flatten()
        };
        let _ = std::fs::remove_file(temp);
        let differing = differing.ok_or_else(|| failed("核对本机文件失败"))?;
        // 主人另外暂存过、又与新提交不同的内容只存在于暂存区，不能替他换掉
        let stagedOther = if staged.is_empty() { Default::default() } else { diffNames(root, None, &["--cached", new, "--"]).ok_or_else(|| failed("读不到本机暂存区"))? };
        for c in touched {
            let same = if c.entry.is_some() { !differing.contains(&c.path) } else { !exists(&c.path) };
            if (same || carry(&c.path)) && !(staged.contains(&c.path) && stagedOther.contains(&c.path)) {
                ready.push(c);
            } else {
                blocked.push(c.path.clone());
            }
        }
    }
    if !blocked.is_empty() {
        return Err(CheckoutError::Blocked(blocked));
    }
    let index = output(root, &["rev-parse", "--git-path", "index"]).map(|p| root.join(p));
    let backup = if ready.is_empty() { None } else { index.as_ref().map(|p| (p.clone(), std::fs::read(p).ok())) };
    if !ready.is_empty() && !stageEntries(root, None, &ready) {
        return Err(failed("本机暂存区正被占用，请稍后重试"));
    }
    let mut args = vec!["-c", "submodule.recurse=false", "checkout", "-q", "--no-overwrite-ignore"];
    match to {
        CheckoutTo::Branch(branch) => args.extend(["-B", branch, new, "--"]),
        CheckoutTo::Detached => args.extend(["--detach", new, "--"]),
    }
    let result = git(root).env("LC_ALL", "C").args(&args).stdout(Stdio::null()).stderr(Stdio::piped()).output();
    let error = match result {
        Ok(out) if out.status.success() => {
            let _ = run(root, &["update-index", "-q", "--refresh"]);
            let kept: std::collections::HashSet<String> = ready.iter().map(|c| c.path.clone()).collect();
            return Ok(Checkout { written: changes.into_iter().filter(|c| !kept.contains(&c.path)).collect() });
        }
        Ok(out) => String::from_utf8_lossy(&out.stderr).lines().take(4).map(str::trim).collect::<Vec<_>>().join(" "),
        Err(e) => e.to_string(),
    };
    if let Some((path, content)) = backup {
        let _ = match content {
            Some(content) => std::fs::write(path, content),
            None => std::fs::remove_file(path),
        };
    }
    Err(CheckoutError::Failed(format!("git 没有完成检出：{}", error.chars().take(400).collect::<String>())))
}

/// 本机 `HEAD` 是否曾是 `reference` 指向过的提交（按引用日志）：是则说明对端改写了历史，而不是本机另有提交。
pub(crate) fn wasTipOf(root: &Path, reference: &str, head: &str) -> bool {
    output(root, &["merge-base", "--fork-point", reference, head]).is_some_and(|c| c == head)
}

// ---- 联调起点与信任门用的批量查询（只读：不改引用、暂存区与工作区） ----

/// 运行 git 并把 `input` 写入标准输入（另起线程写，避免输出塞满管道时互相等待），返回标准输出；失败为 `None`。
pub(crate) fn piped(root: &Path, args: &[&str], input: Vec<u8>) -> Option<Vec<u8>> {
    let mut child = git(root).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().ok()?;
    let mut stdin = child.stdin.take()?;
    let writer = std::thread::spawn(move || {
        use std::io::Write;
        let _ = stdin.write_all(&input);
    });
    let out = child.wait_with_output().ok();
    let _ = writer.join();
    out.filter(|o| o.status.success()).map(|o| o.stdout)
}

/// 已跟踪文件的一项：`git ls-tree` 的模式与对象名。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TreeItem {
    pub mode: u32,
    pub oid: String,
}

/// 解析 `git ls-tree -r -z`：`<模式> <类型> <对象>\t<路径>`，只取文件与符号链接（子模块等跳过）。
pub(crate) fn parseLsTree(raw: &[u8]) -> std::collections::HashMap<String, TreeItem> {
    let mut out = std::collections::HashMap::new();
    for record in raw.split(|b| *b == 0) {
        let Some(tab) = record.iter().position(|b| *b == b'\t') else { continue };
        let (Ok(head), Ok(path)) = (std::str::from_utf8(&record[..tab]), std::str::from_utf8(&record[tab + 1..])) else { continue };
        let mut parts = head.split(' ');
        let (Some(mode), Some(kind), Some(oid)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let Ok(mode) = u32::from_str_radix(mode, 8) else { continue };
        if kind == "blob" && !path.is_empty() {
            out.insert(path.to_owned(), TreeItem { mode, oid: oid.to_owned() });
        }
    }
    out
}

/// 某提交里同步根之下的全部已跟踪文件（同步根须是工作树根目录）。
pub(crate) fn lsTree(root: &Path, commit: &str) -> Option<std::collections::HashMap<String, TreeItem>> {
    let out = git(root).args(["ls-tree", "-r", "-z", "--full-tree", commit]).output().ok()?;
    out.status.success().then(|| parseLsTree(&out.stdout))
}

/// 批量读出对象内容（`git cat-file --batch`）；超过 `maxEach` 字节或读不到的对象不返回。
pub(crate) fn catBlobs(root: &Path, oids: &[String], maxEach: u64) -> std::collections::HashMap<String, Vec<u8>> {
    let mut out = std::collections::HashMap::new();
    let wanted: Vec<&String> = oids.iter().filter(|o| o.len() >= 40 && o.bytes().all(|b| b.is_ascii_hexdigit())).collect();
    if wanted.is_empty() {
        return out;
    }
    let input: Vec<u8> = wanted.iter().flat_map(|o| format!("{o}\n").into_bytes()).collect();
    let Some(raw) = piped(root, &["cat-file", "--batch"], input) else { return out };
    parseCatBatch(&raw, &wanted, maxEach, &mut out);
    out
}

/// 解析 `git cat-file --batch` 的输出（`<对象名> <类型> <大小>\n<内容>\n`，缺失为 `<名> missing\n`），按 `wanted` 的顺序。
pub(crate) fn parseCatBatch(raw: &[u8], wanted: &[&String], maxEach: u64, out: &mut std::collections::HashMap<String, Vec<u8>>) {
    let mut rest = raw;
    for oid in wanted {
        let Some(nl) = rest.iter().position(|b| *b == b'\n') else { break };
        let header = String::from_utf8_lossy(&rest[..nl]).into_owned();
        rest = &rest[nl + 1..];
        let mut parts = header.split(' ');
        let (Some(name), Some(_kind), Some(size)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let Ok(size) = size.parse::<usize>() else { continue };
        if rest.len() < size + 1 {
            break;
        }
        if name == oid.as_str() && size as u64 <= maxEach {
            out.insert((*oid).clone(), rest[..size].to_vec());
        }
        rest = &rest[size + 1..];
    }
}

/// 本机文件内容的 git 对象名（`git hash-object --no-filters`，不写入对象库；同步根不是仓库时也能用，按 SHA-1 计）。
pub(crate) fn hashObjects(root: &Path, rels: &[String]) -> std::collections::HashMap<String, String> {
    let rels: Vec<&String> = rels.iter().filter(|r| !r.contains('\n') && !r.is_empty()).collect();
    if rels.is_empty() {
        return std::collections::HashMap::new();
    }
    let input: Vec<u8> = rels.iter().flat_map(|r| format!("{r}\n").into_bytes()).collect();
    let Some(raw) = piped(root, &["hash-object", "--no-filters", "--stdin-paths"], input) else { return std::collections::HashMap::new() };
    let text = String::from_utf8_lossy(&raw);
    let oids: Vec<&str> = text.lines().collect();
    if oids.len() != rels.len() {
        return std::collections::HashMap::new();
    }
    rels.into_iter().cloned().zip(oids.into_iter().map(str::to_owned)).collect()
}

/// 本机引用的提交（`refs/heads`、`refs/remotes`，按提交时间从新到旧，最多 `limit` 个），供远端判断两端是否同源。
pub(crate) fn refTips(root: &Path, limit: usize) -> Vec<(String, String)> {
    let Some(text) = output(root, &["for-each-ref", "--sort=-committerdate", "--format=%(refname) %(objectname)", "refs/heads", "refs/remotes"]) else { return Vec::new() };
    text.lines().filter_map(|l| l.split_once(' ')).map(|(r, o)| (r.to_owned(), o.to_owned())).filter(|(_, o)| o.bytes().all(|b| b.is_ascii_hexdigit())).take(limit).collect()
}

/// `<提交>:<路径>` 对应的对象名（`git cat-file --batch-check`），不存在为 `None`；与 `specs` 一一对应。
pub(crate) fn objectNames(root: &Path, specs: &[String]) -> Vec<Option<String>> {
    if specs.is_empty() || specs.iter().any(|s| s.contains('\n')) {
        return vec![None; specs.len()];
    }
    let input: Vec<u8> = specs.iter().flat_map(|s| format!("{s}\n").into_bytes()).collect();
    let Some(raw) = piped(root, &["cat-file", "--batch-check=%(objectname) %(objecttype)"], input) else { return vec![None; specs.len()] };
    let text = String::from_utf8_lossy(&raw);
    let mut lines = text.lines();
    specs
        .iter()
        .map(|_| lines.next().and_then(|l| l.split_once(' ')).filter(|(_, kind)| *kind == "blob").map(|(oid, _)| oid.to_owned()))
        .collect()
}
