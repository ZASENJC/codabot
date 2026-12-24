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
/// 暂存区从旧 `HEAD` 换到新提交，主人自己暂存的内容保留；工作区文件由同步负责，这里不改。
/// 合并、变基等操作进行到一半，或暂存的文件在远端提交里也改过时，什么都不动并说明原因。
pub(crate) fn followHead(root: &Path, head: &GitHead) -> SyncGitFollow {
    let commit = head.commit.as_str();
    let fail = |message: &str| SyncGitFollow { outcome: SyncGitFollowOutcome::Skipped, branch: None, message: message.to_owned() };
    if !commit.bytes().all(|b| b.is_ascii_hexdigit()) || !hasCommit(root, commit) {
        return fail("本机没有远端工作树的提交，git 没有跟随");
    }
    if let Some(operation) = operationInProgress(root) {
        return fail(&format!("本机正在{operation}，git 没有跟随；请先完成或中止它再同步"));
    }
    let Some(old) = output(root, &["rev-parse", "-q", "--verify", "HEAD^{commit}"]) else { return fail("读不到本机 HEAD，git 没有跟随") };
    if !moveIndex(root, &old, commit, true) {
        return fail("暂存区里有文件在远端提交中也改过（或本机 git 正被占用），git 没有跟随；请先提交或取消暂存再同步");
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
            if !moved || !run(root, &["symbolic-ref", "-m", followReason, "HEAD", &refName]) || !moveIndex(root, &old, commit, false) {
                return fail("本机 git 跟随失败（移动分支或 HEAD 时出错）");
            }
            let how = match current.as_deref() {
                None => "新建了本机分支",
                Some(c) if c == commit => "切到本机分支",
                Some(_) => "把本机分支快进后切到",
            };
            return SyncGitFollow { outcome: SyncGitFollowOutcome::Branch, branch: Some(branch.to_owned()), message: format!("本机 git {how} {branch}（{}）", short(commit)) };
        }
        if !detach(root, &old, commit) {
            return fail("本机 git 跟随失败（分离 HEAD 时出错）");
        }
        return SyncGitFollow {
            outcome: SyncGitFollowOutcome::Detached,
            branch: Some(branch.to_owned()),
            message: format!("本机分支 {branch} 与远端不一致（有远端没有的提交，或已在本机别的工作树检出），没有改动它；本机 HEAD 暂时分离在远端提交 {} 上", short(commit)),
        };
    }
    if !detach(root, &old, commit) {
        return fail("本机 git 跟随失败（分离 HEAD 时出错）");
    }
    SyncGitFollow { outcome: SyncGitFollowOutcome::Detached, branch: None, message: format!("远端工作树处于分离状态，本机 HEAD 也分离在 {} 上", short(commit)) }
}

fn detach(root: &Path, old: &str, commit: &str) -> bool {
    run(root, &["update-ref", "--no-deref", "-m", followReason, "HEAD", commit]) && moveIndex(root, old, commit, false)
}

/// 本机没做完的 git 操作（合并、变基等）；这时移动 `HEAD` 或暂存区会毁掉它的状态。
pub(crate) fn operationInProgress(root: &Path) -> Option<&'static str> {
    [("MERGE_HEAD", "合并"), ("rebase-merge", "变基"), ("rebase-apply", "变基"), ("CHERRY_PICK_HEAD", "拣选提交"), ("REVERT_HEAD", "还原提交")]
        .into_iter()
        .find(|(name, _)| output(root, &["rev-parse", "--git-path", name]).is_some_and(|path| root.join(path).exists()))
        .map(|(_, text)| text)
}

/// 暂存区从提交 `old` 换到 `new`（两树合并，只动暂存区）：主人暂存的内容保留；暂存的文件在两个提交间也变了时失败、不改动。
/// `dryRun` 只检查能否成功。
fn moveIndex(root: &Path, old: &str, new: &str, dryRun: bool) -> bool {
    let mut args = vec!["read-tree", "-i", "-m"];
    if dryRun {
        args.push("-n");
    }
    args.extend([old, new]);
    let moved = run(root, &args);
    if moved && !dryRun {
        // 只刷新文件状态缓存；工作区有未提交改动时它以非零退出，属正常
        let _ = run(root, &["update-index", "-q", "--refresh"]);
    }
    moved
}

/// 本机 `HEAD` 是否曾是 `reference` 指向过的提交（按引用日志）：是则说明对端改写了历史，而不是本机另有提交。
pub(crate) fn wasTipOf(root: &Path, reference: &str, head: &str) -> bool {
    output(root, &["merge-base", "--fork-point", reference, head]).is_some_and(|c| c == head)
}

// ---- 按 git 对齐与信任门用的批量查询（只读：不改引用、暂存区与工作区） ----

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

impl TreeItem {
    pub(crate) fn isLink(&self) -> bool {
        self.mode == 0o120000
    }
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

/// 工作区（含已删除）相对某提交有改动的已跟踪路径；未跟踪文件不在其中。按 git 的规则比较（换行转换等过滤器生效）。
pub(crate) fn changedSince(root: &Path, commit: &str) -> Option<std::collections::HashSet<String>> {
    let out = git(root).args(["diff", "--no-ext-diff", "--no-renames", "--name-only", "-z", commit, "--"]).output().ok()?;
    out.status.success().then(|| out.stdout.split(|b| *b == 0).filter_map(|p| std::str::from_utf8(p).ok()).filter(|p| !p.is_empty()).map(str::to_owned).collect())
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
