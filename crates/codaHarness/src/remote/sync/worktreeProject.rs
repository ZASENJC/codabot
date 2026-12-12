//! 工作树工程（设计 §3.4、`H-D22`）：一个工作树 = 一个本机文件夹 = 一个 Harness 工程 = 一条同步绑定。
//! 新建：远端在主工作树旁的 `<目录名>.worktrees/<名称>/` 执行 `git worktree add`（或打开已有的远端工作树），
//! 本机从主克隆检出同一提交到同名目录，再建立以远端为准的同步绑定（内容相同的文件按摘要跳过，不传输）。
//! 归档：停止同步并删除本机工作树（会话并入主工程，没同步到远端的本机文件移入归档目录），两端归档时远端工作树一并删除。
//! 两种归档都保留两端的分支与提交。

use super::super::api::Event;
use super::super::remoteShell::shellQuote;
use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::cycle::{CycleOptions, runCycle};
use super::db::FileRow;
use super::gitLocal;
use super::history::fetchRemoteRef;
use super::localScan::entryOf;
use super::model::nowMs;
use super::preflight::remoteDirtyPaths;
use super::remoteScan::runSh;
use super::runtime::Runtime;
use super::worktree::{self, RemoteWorktree};
use coda_core::lease::Leases;
use coda_core::path::isSymlinkMeta;
use coda_core::storage::{LockKind, PathKey, ScopedFiles, WriteGuard, WriteQueue};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// 目录名重名时依次尝试 `-2` … `-20`。
const nameCandidates: usize = 20;
/// 归档时不保留的构建缓存目录（任意层级，按目录名）。
const cacheDirs: &[&str] = &[
    "target", "node_modules", "dist", "build", "out", ".next", ".nuxt", ".svelte-kit", ".turbo", ".cache", ".parcel-cache", ".gradle", ".venv", "venv", "__pycache__",
    ".pytest_cache", ".mypy_cache", ".ruff_cache", ".tox", "coverage", ".dart_tool", ".angular",
];
/// 归档时保留的本机文件上限：超过就拒绝，请主人先自行清理。
const keepMaxBytes: u64 = 64 << 20;
const keepMaxFiles: usize = 5000;
/// 会话文件这么近被写过，视为还有对话在运行。
const busyWindow: Duration = Duration::from_secs(30);

fn bad(message: impl Into<String>) -> RemoteError {
    RemoteError::bad(message)
}

/// 分支名 → 两端目录名：`/` 换为 `-`，只留字母、数字与 `._-`，去掉开头的 `.`、`-` 与结尾的 `.`。
pub(crate) fn dirName(branch: &str) -> String {
    let mapped: String = branch.chars().map(|c| if c == '/' { '-' } else { c }).filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')).collect();
    mapped.trim_start_matches(['.', '-']).trim_end_matches('.').chars().take(80).collect()
}

/// 与 `git check-ref-format --branch` 大致一致的预检（远端仍会再查一次）。
fn validBranch(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with(['-', '/', '.'])
        && !name.ends_with(['/', '.'])
        && !name.ends_with(".lock")
        && !name.contains("..")
        && !name.contains("//")
        && !name.contains("@{")
        && !name.split('/').any(|part| part.starts_with('.') || part.ends_with(".lock"))
        && name.chars().all(|c| !c.is_control() && !matches!(c, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\'))
}

/// 基于的分支或提交：只接受引用名或提交号常用的字符。
fn validBase(name: &str) -> bool {
    !name.is_empty() && name.len() <= 200 && !name.starts_with('-') && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-' | b'~' | b'^'))
}

fn candidates(base: &str) -> Vec<String> {
    std::iter::once(base.to_owned()).chain((2..=nameCandidates).map(|n| format!("{base}-{n}"))).collect()
}

/// 本机主工作树旁的工作树目录 `<父目录>/<主目录名>.worktrees`。
fn localSibling(main: &Path) -> Option<PathBuf> {
    let name = main.file_name()?.to_string_lossy().into_owned();
    Some(main.parent()?.join(format!("{name}.worktrees")))
}

/// 远端主工作树旁的工作树目录。
fn remoteSibling(main: &str) -> Option<String> {
    let (parent, name) = main.trim_end_matches('/').rsplit_once('/')?;
    (!name.is_empty()).then(|| format!("{parent}/{name}.worktrees"))
}

fn baseName(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

fn pathText(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

struct LocalMain {
    main: PathBuf,
    git: bool,
}

/// 本机一侧的主工作树：工作树工程沿用来历里记的；否则本机工程须是 git 仓库的根目录（或根本不是 git 仓库，按普通目录处理）。
fn localMain(b: &SyncBinding) -> Result<LocalMain, RemoteError> {
    if let Some(origin) = &b.worktreeOf {
        return Ok(LocalMain { main: PathBuf::from(&origin.localMain), git: origin.localGit });
    }
    let root = PathBuf::from(&b.localDirectory);
    match gitLocal::worktreeRoot(&root) {
        Some(true) => gitLocal::mainWorktree(&root).map(|main| LocalMain { main, git: true }).ok_or_else(|| RemoteError::conflict("LOCAL_NOT_SUPPORTED", "本机仓库是裸仓库，无法在旁边放工作树")),
        Some(false) => Err(RemoteError::conflict("LOCAL_NOT_SUPPORTED", "本机同步目录是 git 仓库里的子目录，无法在它旁边放工作树；请从同步仓库根目录的工程新建")),
        None => Ok(LocalMain { main: root, git: false }),
    }
}

fn partial(remotePath: &str, why: impl std::fmt::Display) -> RemoteError {
    RemoteError::new(502, Some("WORKTREE_PARTIAL"), format!("远端工作树已就绪（{remotePath}），但{why}。可在工作树菜单里对它选「开成新工程」重试"))
}

/// 远端新建工作树的结果。
struct Created {
    path: String,
    commit: String,
    createdBranch: bool,
}

/// 在远端主工作树旁新建工作树：分支已存在就检出它（已在别的工作树检出时报 `BRANCH_CHECKED_OUT`），否则从 `base` 新建；
/// 目录名取 `names` 里第一个远端也不存在的。一律禁用钩子。
async fn createRemote(hub: &RemoteHub, hostId: &str, main: &str, parent: &str, names: &[String], branch: &str, base: &str) -> Result<Created, RemoteError> {
    let list = names.iter().map(|n| shellQuote(n)).collect::<Vec<_>>().join(" ");
    let script = format!(
        "cd -- {main} || exit 3\nB={branch}\nBASE={base}\nP={parent}\nG='git -c core.hooksPath=/dev/null'\n\
         git check-ref-format --branch \"$B\" >/dev/null 2>&1 || {{ printf 'R\\tbadBranch\\n'; exit 0; }}\n\
         T=''\nfor N in {list}; do if [ ! -e \"$P/$N\" ]; then T=\"$P/$N\"; break; fi; done\n\
         [ -n \"$T\" ] || {{ printf 'R\\tnoName\\n'; exit 0; }}\n\
         if git show-ref --verify --quiet \"refs/heads/$B\"; then\n\
           W=$(git worktree list --porcelain 2>/dev/null | awk -v r=\"branch refs/heads/$B\" '/^worktree /{{w=substr($0,10)}} $0==r{{print w; exit}}')\n\
           [ -z \"$W\" ] || {{ printf 'R\\tchecked\\t%s\\n' \"$W\"; exit 0; }}\n\
           mkdir -p -- \"$P\" || {{ printf 'R\\tmkdir\\n'; exit 0; }}\n\
           OUT=$($G worktree add -q \"$T\" \"$B\" 2>&1) || {{ printf 'R\\tfailed\\t%s\\n' \"$OUT\"; exit 0; }}\n\
           printf 'C\\t0\\n'\n\
         else\n\
           git rev-parse -q --verify \"$BASE^{{commit}}\" >/dev/null 2>&1 || {{ printf 'R\\tbadBase\\n'; exit 0; }}\n\
           mkdir -p -- \"$P\" || {{ printf 'R\\tmkdir\\n'; exit 0; }}\n\
           OUT=$($G worktree add -q -b \"$B\" \"$T\" \"$BASE\" 2>&1) || {{ printf 'R\\tfailed\\t%s\\n' \"$OUT\"; exit 0; }}\n\
           printf 'C\\t1\\n'\n\
         fi\n\
         printf 'T\\t%s\\n' \"$(cd -- \"$T\" && pwd -P)\"\nprintf 'H\\t%s\\n' \"$(git -C \"$T\" rev-parse HEAD 2>/dev/null)\"\nexit 0\n",
        main = shellQuote(main),
        branch = shellQuote(branch),
        base = shellQuote(base),
        parent = shellQuote(parent),
    );
    let out = runSh(hub, hostId, &script, None, Duration::from_secs(120)).await?;
    let text = String::from_utf8_lossy(&out).into_owned();
    let (mut path, mut commit, mut createdBranch) = (None, None, false);
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        match (parts.next(), parts.next()) {
            (Some("R"), Some(code)) => {
                let detail: String = text.split_once(&format!("R\t{code}")).map(|(_, rest)| rest.trim_start_matches('\t').trim().chars().take(400).collect()).unwrap_or_default();
                return Err(match code {
                    "badBranch" => bad("分支名不合法"),
                    "badBase" => RemoteError::bad(format!("远端仓库里找不到「{base}」")),
                    "noName" => RemoteError::conflict("WORKTREE_EXISTS", "远端同名工作树目录都已存在"),
                    "checked" => RemoteError::conflict("BRANCH_CHECKED_OUT", format!("分支 {branch} 已在远端工作树 {detail} 中检出，请直接打开那个工作树")),
                    "mkdir" => RemoteError::new(502, None, "远端无法创建工作树目录"),
                    _ => RemoteError::new(502, None, format!("远端 git worktree add 失败：{detail}")),
                });
            }
            (Some("C"), Some(flag)) => createdBranch = flag == "1",
            (Some("T"), Some(value)) => path = Some(value.trim().to_owned()).filter(|p| p.starts_with('/')),
            (Some("H"), Some(value)) => commit = Some(value.trim().to_owned()).filter(|c| c.len() >= 7 && c.bytes().all(|b| b.is_ascii_hexdigit())),
            _ => {}
        }
    }
    match (path, commit) {
        (Some(path), Some(commit)) => Ok(Created { path, commit, createdBranch }),
        _ => Err(RemoteError::new(502, None, "远端新建工作树后读不到它的路径或提交")),
    }
}

/// `POST /sync/bindings/:bindingId/worktreeProject`：在 `src` 所同步的仓库里新建工作树（`branch`）或打开已有的（`path`），
/// 在本机建好同名工作树并建立同步绑定。不动 `src` 本身的同步。
pub(crate) async fn create(hub: &Arc<RemoteHub>, src: &Arc<Runtime>, request: SyncWorktreeProjectRequest, source: SyncWorktreeProjectSource) -> Result<SyncWorktreeProjectResult, RemoteError> {
    let trimmed = |v: &Option<String>| v.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let (path, branch, base) = (trimmed(&request.path), trimmed(&request.branch), trimmed(&request.base));
    if path.is_some() == branch.is_some() {
        return Err(bad("path（打开已有工作树）与 branch（新建工作树）须二选一"));
    }
    if path.is_some() && base.is_some() {
        return Err(bad("打开已有工作树时不能指定 base"));
    }
    if branch.as_deref().is_some_and(|b| !validBranch(b)) {
        return Err(bad("分支名不合法"));
    }
    if base.as_deref().is_some_and(|b| !validBase(b)) {
        return Err(bad("base 含不支持的字符"));
    }
    let b = src.binding();
    let local = localMain(&b)?;
    let localParent = localSibling(&local.main).ok_or_else(|| bad("本机主工作树路径无效"))?;
    worktree::refresh(hub, src).await?;
    let (list, current): (Vec<RemoteWorktree>, Option<RemoteWorktree>) = {
        let st = src.st.lock();
        let current = st.worktrees.iter().find(|w| w.path == b.remotePath || st.remoteReal.as_deref() == Some(w.path.as_str())).cloned();
        (st.worktrees.clone(), current)
    };
    let main = list.iter().find(|w| w.main).cloned().ok_or_else(|| RemoteError::conflict("NOT_A_REPOSITORY", "远端同步目录不是 git 工作树"))?;
    let remoteParent = remoteSibling(&main.path).ok_or_else(|| bad("远端主工作树路径无效"))?;
    let freeLocal = |base: &str| candidates(base).into_iter().filter(|n| !localParent.join(n).exists()).collect::<Vec<_>>();

    let (created, entryBranch, createdWorktree) = if let Some(path) = path {
        let path = path.trim_end_matches('/').to_owned();
        let entry = list.iter().find(|w| w.path == path && !w.bare).cloned().ok_or_else(|| RemoteError::notFound("WORKTREE_NOT_FOUND", "远端仓库里没有这个工作树"))?;
        if entry.prunable {
            return Err(RemoteError::conflict("WORKTREE_MISSING", "该工作树的目录已不存在"));
        }
        if entry.main {
            return Err(bad("主工作树就是主工程，请直接打开它"));
        }
        if current.as_ref().is_some_and(|c| c.path == entry.path) {
            return Err(bad("这是当前工程正在同步的工作树"));
        }
        if let Some(other) = hub.sync.store.all().into_iter().find(|o| o.hostId == b.hostId && o.remotePath.trim_end_matches('/') == entry.path) {
            return Err(RemoteError::conflict("WORKTREE_BOUND", format!("这个工作树已在工程「{}」中打开", other.localDirectory)));
        }
        let commit = entry.commit.clone().ok_or_else(|| RemoteError::conflict("NOT_A_REPOSITORY", "读不到该工作树的提交"))?;
        let name = entry.branch.as_deref().map(dirName).filter(|n| !n.is_empty()).unwrap_or_else(|| dirName(baseName(&entry.path)));
        let name = freeLocal(if name.is_empty() { "worktree" } else { &name }).into_iter().next().ok_or_else(|| RemoteError::conflict("WORKTREE_EXISTS", "本机同名工作树目录都已存在"))?;
        (Created { path: entry.path.clone(), commit, createdBranch: false }, (entry.branch.clone(), name), false)
    } else {
        let branch = branch.unwrap_or_default();
        let name = dirName(&branch);
        let names = freeLocal(if name.is_empty() { "worktree" } else { &name });
        if names.is_empty() {
            return Err(RemoteError::conflict("WORKTREE_EXISTS", "本机同名工作树目录都已存在"));
        }
        let base = base.or_else(|| current.as_ref().and_then(|c| c.commit.clone())).unwrap_or_else(|| "HEAD".to_owned());
        let made = createRemote(hub, &b.hostId, &main.path, &remoteParent, &names, &branch, &base).await?;
        let name = baseName(&made.path).to_owned();
        (made, (Some(branch), name), true)
    };
    let (branch, name) = entryBranch;
    let remotePath = created.path.clone();
    // 新工作树不在 `src` 之下（同级），只需不再把它当作「新工作树」提示
    let _ = worktree::refresh(hub, src).await;
    worktree::dismiss(src, std::slice::from_ref(&remotePath));

    let localTarget = localParent.join(&name);
    if localTarget.exists() {
        return Err(partial(&remotePath, format!("本机目录 {} 已存在", pathText(&localTarget))));
    }
    let git = if local.git {
        let (m, c) = (local.main.clone(), created.commit.clone());
        let present = tokio::task::spawn_blocking(move || gitLocal::hasCommit(&m, &c)).await.unwrap_or(false);
        if !present {
            let refName = branch.as_ref().map_or("HEAD".to_owned(), |br| format!("refs/heads/{br}"));
            fetchRemoteRef(hub, &b.hostId, &remotePath, &local.main, &refName, branch.as_deref(), &src.dir.join("worktree.bundle")).await.map_err(|e| partial(&remotePath, format!("本机取入提交失败（{}）", e.message)))?;
        }
        std::fs::create_dir_all(&localParent).map_err(|_| partial(&remotePath, "本机无法创建工作树目录"))?;
        let head = GitHead { commit: created.commit.clone(), branch: branch.clone() };
        let (m, t) = (local.main.clone(), localTarget.clone());
        tokio::task::spawn_blocking(move || gitLocal::addWorktree(&m, &t, &head)).await.map_err(|_| partial(&remotePath, "本机 git worktree add 异常"))?.map_err(|e| partial(&remotePath, e))?
    } else {
        std::fs::create_dir_all(&localTarget).map_err(|_| partial(&remotePath, "本机无法创建工作树目录"))?;
        SyncGitFollow { outcome: SyncGitFollowOutcome::Skipped, branch: None, message: "本机工程不是 git 仓库：新工程是普通目录，文件由同步落下".to_owned() }
    };

    let origin = SyncWorktreeOrigin { localMain: pathText(&local.main), remoteMain: main.path.clone(), name, localGit: local.git };
    let input = SyncBindingInput {
        hostId: b.hostId.clone(),
        remotePath: remotePath.clone(),
        localDirectory: pathText(&localTarget),
        landing: SyncLanding::Current,
        filter: b.filter.clone(),
        limits: Some(b.limits.clone()),
        // 本机是刚检出的同一提交：以远端为准补齐远端未提交的改动，内容相同的文件只比摘要不传输
        initial: Some(SyncInitial::Remote),
        buildPresets: b.buildPresets.clone(),
    };
    let status = match hub.createBindingWith(input, Some(origin)).await {
        Ok(status) => status,
        Err(error) => {
            // 刚建的本机工作树里还没有任何人的改动，撤掉它
            let (m, t, isGit) = (local.main.clone(), localTarget.clone(), local.git);
            let _ = tokio::task::spawn_blocking(move || if isGit { gitLocal::removeWorktree(&m, &t) } else { std::fs::remove_dir(&t).is_ok() }).await;
            return Err(partial(&remotePath, format!("建立同步失败：{}", error.message)));
        }
    };
    let localDirectory = pathText(&localTarget);
    hub.streams.broadcast(Event::SyncWorktreeProject { bindingId: status.binding.bindingId.clone(), localDirectory: localDirectory.clone(), remotePath: remotePath.clone(), branch: branch.clone(), source });
    Ok(SyncWorktreeProjectResult { status, localDirectory, remotePath, branch, createdBranch: created.createdBranch, createdWorktree, git })
}

// ---------------------------------------------------------------- 归档

fn archiveBlocked(counts: &SyncCounts) -> Option<String> {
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
    (!parts.is_empty()).then(|| format!("还有{}，请先处理再归档", parts.join("、")))
}

/// 归档时要保留的本机文件：没有同步到远端（被忽略、被排除，或最近一次同步后又改过）且不在构建缓存目录里的。
struct Keep {
    files: Vec<String>,
    bytes: u64,
    nested: Option<String>,
}

fn synced(row: Option<&FileRow>, meta: &std::fs::Metadata, abs: &Path, rel: &str) -> bool {
    let Some(row) = row else { return false };
    if row.baseSha.is_none() || row.pushState != "none" || row.conflictState != "none" {
        return false;
    }
    entryOf(meta, abs, rel).is_ok_and(|e| row.localSize == Some(e.size as i64) && row.localMtime == Some(e.mtimeMs))
}

fn collectKeep(root: &Path, rows: &HashMap<String, FileRow>) -> io::Result<Keep> {
    let mut keep = Keep { files: Vec::new(), bytes: 0, nested: None };
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let name = entry.file_name().into_string().map_err(|_| io::Error::other("文件名无法识别"))?;
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            if prefix.is_empty() && matches!(name.as_str(), ".git" | ".agent" | ".coda" | ".coda.json") {
                continue;
            }
            let meta = std::fs::symlink_metadata(entry.path())?;
            if meta.is_dir() {
                if cacheDirs.contains(&name.as_str()) {
                    continue;
                }
                if isSymlinkMeta(&meta) {
                    return Err(io::Error::other("本机工作树含目录链接"));
                }
                if entry.path().join(".git").try_exists()? {
                    keep.nested.get_or_insert(rel);
                    continue;
                }
                stack.push((entry.path(), rel));
                continue;
            }
            if name.starts_with(".codaSync-") || synced(rows.get(&rel), &meta, &entry.path(), &rel) {
                continue;
            }
            keep.bytes += meta.len();
            keep.files.push(rel);
        }
    }
    keep.files.sort();
    Ok(keep)
}

/// 移动一个文件或符号链接（跨文件系统时复制后删除）。
fn moveEntry(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let meta = std::fs::symlink_metadata(from)?;
    if meta.is_dir() {
        copyTree(from, to)?;
        return std::fs::remove_dir_all(from);
    }
    copyOne(from, to, &meta)?;
    std::fs::remove_file(from)
}

fn copyOne(from: &Path, to: &Path, meta: &std::fs::Metadata) -> std::io::Result<()> {
    #[cfg(unix)]
    if meta.file_type().is_symlink() {
        return std::os::unix::fs::symlink(std::fs::read_link(from)?, to);
    }
    let _ = meta;
    std::fs::copy(from, to).map(|_| ())
}

fn copyTree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let meta = std::fs::symlink_metadata(entry.path())?;
        let target = to.join(entry.file_name());
        if meta.is_dir() { copyTree(&entry.path(), &target)? } else { copyOne(&entry.path(), &target, &meta)? }
    }
    Ok(())
}

fn sessionFile(name: &str) -> bool {
    let stem = name.strip_suffix(".jsonl").or_else(|| name.strip_suffix(".jsonl.piOriginal"));
    stem.is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
}

/// 缺失可接受，读错误、断链与 Windows 重解析点都不能当成空目录或空闲目标。
fn archiveMeta(path: &Path) -> io::Result<Option<std::fs::Metadata>> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if isSymlinkMeta(&meta) => Err(io::Error::other("归档路径含链接")),
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn archiveLock(keys: &[PathKey], scope: Option<&str>) -> io::Result<WriteGuard> {
    WriteQueue::global().acquireLocal(keys, LockKind::Write, true, scope, None).map_err(|_| io::Error::other("文件正被使用"))
}

struct ArchiveLease(Leases);

impl Drop for ArchiveLease {
    fn drop(&mut self) {
        self.0.release();
    }
}

fn lockSource(local: &Path) -> io::Result<(WriteGuard, Option<ArchiveLease>)> {
    if let Some(parent) = local.parent() {
        archiveMeta(parent)?;
    }
    if !archiveMeta(local)?.is_some_and(|m| m.is_dir()) {
        return Err(io::Error::other("本机工作树目录无效"));
    }
    // 普通目录没有跨进程工程租约。受管工程只申请空闲占用，不替用户接管。
    let lease = if archiveMeta(&local.join(".coda.json"))?.is_some() {
        let lease = Leases::open(local, &uuid::Uuid::new_v4().to_string()).map_err(io::Error::other)?;
        lease.claim().map_err(|_| io::Error::other("工作树工程正被占用或无法核验占用"))?;
        Some(ArchiveLease(lease))
    } else {
        None
    };
    let guard = archiveLock(&[PathKey::resolve(local).map_err(io::Error::other)?], None)?;
    Ok((guard, lease))
}

/// 调用者始终持有同步绑定锁和源工作树写锁。Windows 工程租约的目录句柄会拦住最后一次删除空根。
fn removeArchivedRoot(target: &Path, gitAttempted: bool, lease: Option<ArchiveLease>) -> io::Result<bool> {
    if !cfg!(windows) || lease.is_none() {
        return Ok(std::fs::remove_dir_all(target).is_ok());
    }
    let Some(root) = archiveMeta(target)?.filter(|meta| meta.is_dir()) else { return Ok(false) };
    // Git 已尝试移除整棵树，若仍有文件，不能再递归清空。
    let removed = if gitAttempted { std::fs::remove_dir(target) } else { std::fs::remove_dir_all(target) };
    match removed {
        Ok(()) => return Ok(true),
        Err(e) if e.raw_os_error() == Some(32) => {}
        Err(_) => return Ok(false),
    }
    if std::fs::read_dir(target)?.next().transpose()?.is_some() {
        return Ok(false);
    }
    let created = root.created()?;
    drop(lease);
    if let Some(parent) = target.parent() {
        archiveMeta(parent)?;
    }
    let Some(current) = archiveMeta(target)? else { return Ok(false) };
    // 释放句柄的间隙有新写入时，非递归删除会失败并原地保留内容。
    Ok(current.is_dir() && current.created()? == created && std::fs::remove_dir(target).is_ok())
}

fn scanSessions(sessions: &Path) -> io::Result<Option<Vec<String>>> {
    if archiveMeta(sessions)?.is_none() {
        return Ok(None);
    }
    let mut targets = Vec::new();
    let mut dirs = vec![sessions.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let file = entry.file_name().into_string().map_err(|_| io::Error::other("会话文件名无法识别"))?;
            let meta = archiveMeta(&entry.path())?.ok_or_else(|| io::Error::other("会话文件已变化"))?;
            let lower = file.to_ascii_lowercase();
            if lower.ends_with(".jsonl.pending") || lower.ends_with(".jsonl.resend") {
                return Err(io::Error::other("工作树有未合并的会话日志，请先恢复会话"));
            }
            if meta.is_dir() {
                dirs.push(entry.path());
                continue;
            }
            if SystemTime::now().duration_since(meta.modified()?).is_ok_and(|age| age < busyWindow) {
                return Err(io::Error::other("工作树会话刚刚还在写入"));
            }
            if dir == sessions && meta.is_file() && sessionFile(&file) {
                targets.push(file);
            }
        }
    }
    targets.sort();
    Ok(Some(targets))
}

struct MergeTargets {
    _guard: WriteGuard,
    files: ScopedFiles,
    sessions: Option<Vec<String>>,
}

fn checkTarget(target: &Path) -> io::Result<bool> {
    let exists = archiveMeta(target)?.is_some();
    if target.extension().is_some_and(|ext| ext == "jsonl") && (archiveMeta(&target.with_extension("jsonl.pending"))?.is_some() || archiveMeta(&target.with_extension("jsonl.resend"))?.is_some()) {
        return Err(io::Error::other("主工程同名会话有未合并的日志，请先恢复会话"));
    }
    Ok(exists)
}

/// 源工作树已独占。对主工程只锁要写入的目标，允许主工程内其他会话继续运行。
fn lockMerge(local: &Path, main: &Path, archive: &Path) -> io::Result<MergeTargets> {
    let from = local.join(".agent");
    let to = main.join(".agent");
    let scope = uuid::Uuid::new_v4().to_string();
    let files = ScopedFiles::openUnleasedScoped(main, &scope).map_err(io::Error::other)?;
    let dest = files.rootKey().joinParts(&[".agent"]);
    let mut keys = vec![dest.joinParts(&["archive", "worktrees"])];
    if archiveMeta(&from)?.is_some() {
        for entry in std::fs::read_dir(&from)? {
            archiveMeta(&entry?.path())?;
        }
    }
    let sessions = scanSessions(&from.join("sessions"))?;
    for file in sessions.as_deref().unwrap_or_default() {
        keys.push(dest.joinParts(&["sessions", file]));
        if file.ends_with(".jsonl") {
            for suffix in ["pending", "resend"] {
                keys.push(dest.joinParts(&["sessions", &format!("{file}.{suffix}")]));
            }
        }
    }
    if archiveMeta(&from.join("attachments"))?.is_some() {
        for item in std::fs::read_dir(from.join("attachments"))? {
            archiveMeta(&item?.path())?;
        }
        keys.push(dest.joinParts(&["attachments"]));
    }
    let guard = archiveLock(&keys, Some(&scope))?;
    if !archiveMeta(main)?.is_some_and(|m| m.is_dir()) {
        return Err(io::Error::other("主工程目录无效"));
    }
    for path in [to.clone(), to.join("sessions"), to.join("attachments"), to.join("archive"), to.join("archive/worktrees")] {
        if archiveMeta(&path)?.is_some_and(|meta| !meta.is_dir()) {
            return Err(io::Error::other("主工程的归档目录无效"));
        }
    }
    if archiveMeta(archive)?.is_some() {
        return Err(io::Error::other("同名归档已存在"));
    }
    for file in sessions.as_deref().unwrap_or_default() {
        checkTarget(&to.join("sessions").join(file))?;
    }
    Ok(MergeTargets { _guard: guard, files, sessions })
}

/// 已打开的目录句柄仍可发布日志。只允许整目录同卷改名，原件始终和日志留在一起。
fn mergeSessions(source: &Path, mainAgent: &Path, archive: &Path, targets: &MergeTargets) -> io::Result<u32> {
    let Some(expected) = &targets.sessions else { return Ok(0) };
    let name = archive.file_name().and_then(|n| n.to_str()).ok_or_else(|| io::Error::other("归档目录名无效"))?;
    let kept = archive.join("agent").join("sessions");
    std::fs::create_dir_all(archive)?;
    std::fs::create_dir(archive.join("agent"))?;
    std::fs::rename(source, &kept)?;
    let verify = || -> io::Result<()> {
        if scanSessions(&kept)?.as_ref() != Some(expected) || archiveMeta(source)?.is_some() {
            return Err(io::Error::other("归档期间会话目录已变化"));
        }
        Ok(())
    };
    let result = (|| {
        verify()?;
        let mut count = 0;
        let dest = mainAgent.join("sessions");
        for file in expected {
            if checkTarget(&dest.join(file))? {
                continue;
            }
            std::fs::create_dir_all(&dest)?;
            // 同目录临时文件写完才独占发布，不覆盖主工程已有的会话。
            let from = format!(".agent/archive/worktrees/{name}/agent/sessions/{file}");
            targets.files.copy(&from, &format!(".agent/sessions/{file}"), true).map_err(io::Error::other)?;
            count += u32::from(file.ends_with(".jsonl"));
        }
        verify()?;
        Ok(count)
    })();
    if result.is_err() && matches!(archiveMeta(source), Ok(None)) {
        // 不能还原时保留归档内完整目录，绝不逐个搬回或覆盖新建的源会话。
        let _ = std::fs::rename(&kept, source);
    }
    result
}

/// 仅在源工作树与合并目标持锁时调用。重名文件保留在归档目录。
fn mergeAgent(local: &Path, mainAgent: &Path, archive: &Path, targets: &MergeTargets) -> io::Result<u32> {
    let agent = local.join(".agent");
    let sessions = mergeSessions(&agent.join("sessions"), mainAgent, archive, targets)?;
    if archiveMeta(&agent)?.is_none() {
        return Ok(sessions);
    }
    for entry in std::fs::read_dir(&agent)? {
        let entry = entry?;
        let name = entry.file_name();
        let kept = archive.join("agent").join(&name);
        if name == "sessions" {
            return Err(io::Error::other("归档期间又有新会话"));
        }
        if name != "attachments" {
            moveEntry(&entry.path(), &kept)?;
            continue;
        }
        for item in std::fs::read_dir(entry.path())? {
            let item = item?;
            let file = item.file_name();
            let target = mainAgent.join(&name).join(&file);
            if item.file_type()?.is_file() && archiveMeta(&target)?.is_none() {
                moveEntry(&item.path(), &target)?;
            } else {
                moveEntry(&item.path(), &kept.join(&file))?;
            }
        }
        std::fs::remove_dir(entry.path())?;
    }
    std::fs::remove_dir(agent)?;
    Ok(sessions)
}

/// `20261206-153012`（UTC）。
fn stamp(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // 公历换算（Howard Hinnant 的 civil_from_days）
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}-{:02}{:02}{:02}", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// 两端归档时删除远端工作树：有未提交改动先 `git stash push -u`（存在仓库共用的 stash 里），再 `git worktree remove --force` 并清理记录。
async fn removeRemote(hub: &RemoteHub, hostId: &str, main: &str, path: &str, message: &str) -> Result<bool, RemoteError> {
    let script = format!(
        "M={main}\nT={path}\nS=0\n\
         if cd -- \"$T\" 2>/dev/null; then\n\
           if [ -n \"$(git status --porcelain -uall 2>/dev/null | head -c 1)\" ]; then\n\
             git -c core.hooksPath=/dev/null stash push -u -q -m {message} >/dev/null 2>&1 || {{ printf 'R\\tstash\\n'; exit 0; }}\n\
             S=1\n\
           fi\n\
           cd / || exit 0\n\
           OUT=$(git -C \"$M\" -c core.hooksPath=/dev/null worktree remove --force \"$T\" 2>&1) || {{ printf 'R\\tremove\\t%s\\n' \"$OUT\"; exit 0; }}\n\
         fi\n\
         git -C \"$M\" worktree prune 2>/dev/null\nprintf 'S\\t%s\\n' \"$S\"\nexit 0\n",
        main = shellQuote(main),
        path = shellQuote(path),
        message = shellQuote(message),
    );
    let out = String::from_utf8_lossy(&runSh(hub, hostId, &script, None, Duration::from_secs(120)).await?).into_owned();
    if out.starts_with("R\tstash") {
        return Err(RemoteError::new(502, None, "远端存入 git stash 失败，远端工作树没有删除"));
    }
    if let Some(rest) = out.strip_prefix("R\tremove") {
        return Err(RemoteError::new(502, None, format!("远端删除工作树失败：{}", rest.trim().chars().take(400).collect::<String>())));
    }
    Ok(out.lines().any(|l| l == "S\t1"))
}

/// `POST /sync/bindings/:bindingId/archive`。
pub(crate) async fn archive(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, request: SyncArchiveRequest, source: SyncWorktreeProjectSource) -> Result<SyncArchiveResult, RemoteError> {
    let b = rt.binding();
    let origin = b.worktreeOf.clone().ok_or_else(|| RemoteError::conflict("NOT_WORKTREE_PROJECT", "只有经 Harness 新建或打开的工作树工程可以归档"))?;
    let local = rt.root();
    let expected = localSibling(Path::new(&origin.localMain)).map(|p| p.join(&origin.name));
    let canon = |p: &Path| std::fs::canonicalize(p).ok();
    if expected.as_deref().and_then(canon).is_none() || expected.as_deref().and_then(canon) != canon(&local) {
        return Err(RemoteError::conflict("NOT_WORKTREE_PROJECT", "本机目录与工作树工程的记录不符，不能自动归档"));
    }
    if hub.connections.epoch(&b.hostId).is_none() {
        return Err(RemoteError::conflict("NOT_CONNECTED", "主机尚未连接：归档前要确认本机改动都已同步到远端"));
    }
    let alive = worktree::refresh(hub, rt).await?;
    let entry = {
        let st = rt.st.lock();
        st.worktrees.iter().find(|w| w.path == b.remotePath || st.remoteReal.as_deref() == Some(w.path.as_str())).cloned()
    };
    if entry.as_ref().is_some_and(|e| e.main) {
        return Err(RemoteError::conflict("NOT_WORKTREE_PROJECT", "主工作树不能归档"));
    }
    if request.scope == SyncArchiveScope::Both && entry.as_ref().is_some_and(|e| e.locked) {
        return Err(RemoteError::conflict("WORKTREE_LOCKED", "远端工作树已被锁定（git worktree lock），请先解锁"));
    }

    let op = rt.op.lock().await;
    {
        if alive && !rt.isPaused() {
            rt.dirty.lock().fullLocal = true;
            runCycle(hub, rt, CycleOptions::default()).await?;
        }
        if let Some(pause) = rt.st.lock().pause.as_ref().filter(|p| p.kind != SyncPauseKind::Head) {
            return Err(RemoteError::conflict("SYNC_PAUSED", format!("同步暂停中（{}），请先处理再归档", pause.message)));
        }
        if let Some(message) = archiveBlocked(&rt.snapshot().counts) {
            return Err(RemoteError::conflict("ARCHIVE_BLOCKED", message));
        }
    }
    let both = request.scope == SyncArchiveScope::Both && alive;
    if both && !request.stashRemote {
        let dirty = remoteDirtyPaths(hub, &b.hostId, &b.remotePath).await;
        if !dirty.is_empty() {
            let samples = dirty.iter().take(5).cloned().collect::<Vec<_>>().join("、");
            let more = if dirty.len() > 5 { format!(" 等 {} 个", dirty.len()) } else { String::new() };
            return Err(RemoteError::conflict("ARCHIVE_REMOTE_DIRTY", format!("远端工作树有 {} 个未提交改动（{samples}{more}）：确认后先存入 git stash（可在任一工作树用 git stash list 找回）再删除", dirty.len())));
        }
    }
    let main = PathBuf::from(&origin.localMain);
    hub.lockBinding(rt)?;
    let mainAgent = main.join(".agent");
    let archiveDir = mainAgent.join("archive").join("worktrees").join(format!("{}-{}", origin.name, stamp(nowMs())));
    let rows = rt.db.all()?;
    let (scanRoot, scanMain, scanArchive) = (local.clone(), main.clone(), archiveDir.clone());
    let (keep, rows, sourceGuard, targets) = tokio::task::spawn_blocking(move || -> io::Result<_> {
        let source = lockSource(&scanRoot)?;
        let keep = collectKeep(&scanRoot, &rows)?;
        let targets = lockMerge(&scanRoot, &scanMain, &scanArchive)?;
        Ok((keep, rows, source, targets))
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "扫描本机文件异常"))?
    .map_err(|e| RemoteError::conflict("ARCHIVE_BUSY", format!("暂时不能归档：{e}")))?;
    if let Some(nested) = &keep.nested {
        return Err(RemoteError::conflict("ARCHIVE_BLOCKED", format!("本机工作树里有嵌套仓库「{nested}」，请先把它移走再归档")));
    }
    if keep.bytes > keepMaxBytes || keep.files.len() > keepMaxFiles {
        let samples = keep.files.iter().take(5).cloned().collect::<Vec<_>>().join("、");
        return Err(RemoteError::conflict("ARCHIVE_TOO_LARGE", format!("本机有 {} 个没同步到远端的文件（共 {} MiB，如 {samples}），超过归档保留上限：请先清理或移走再归档", keep.files.len(), keep.bytes >> 20)));
    }

    // 先停同步，再动本机文件：否则搬走的文件会被当成本机删除推到远端
    rt.abortTasks();
    hub.deleteBindingLocal(rt)?;
    let binding = Arc::new(rt.lock.lock().take().ok_or_else(|| RemoteError::conflict("ARCHIVE_BUSY", "同步绑定锁已释放，未移动本机文件"))?);
    drop(op);
    let (localRoot, dir, files) = (local.clone(), archiveDir.clone(), keep.files.clone());
    let moving = binding.clone();
    let moved = tokio::task::spawn_blocking(move || -> std::io::Result<u32> {
        let _guards = (moving, sourceGuard);
        for rel in &files {
            moveEntry(&localRoot.join(rel), &dir.join("files").join(rel))?;
        }
        mergeAgent(&localRoot, &mainAgent, &dir, &targets)
    })
    .await;
    hub.clearBindingRemote(&b).await;
    let moved = moved.map_err(|_| RemoteError::new(500, None, "保留本机文件异常"))?;
    let sessions = moved.map_err(|e| RemoteError::new(500, None, format!("同步已停止，但保留本机文件时出错（{e}），本机工作树没有删除")))?;
    let archiveDirectory = archiveDir.exists().then(|| pathText(&archiveDir));

    let mut remoteStash = None;
    let mut remoteRemoved = false;
    if both {
        let message = format!("coda 归档工作树 {}", origin.name);
        let stashed = removeRemote(hub, &b.hostId, &origin.remoteMain, &b.remotePath, &message)
            .await
            .map_err(|e| RemoteError::new(e.status, e.code, format!("同步已停止、本机文件已保留，但{}；本机工作树没有删除", e.message)))?;
        remoteStash = stashed.then_some(message);
        remoteRemoved = true;
    }
    // 网络操作不能持文件锁。再次独占源工作树，期间若又有会话或本机改动，原地保留。
    let (target, isGit) = (local.clone(), origin.localGit);
    let removed = tokio::task::spawn_blocking(move || -> io::Result<bool> {
        let _binding = binding;
        let (_sourceGuard, lease) = lockSource(&target)?;
        let remaining = collectKeep(&target, &rows)?;
        if remaining.nested.is_some() || !remaining.files.is_empty() || archiveMeta(&target.join(".agent"))?.is_some() {
            return Err(io::Error::other("归档期间又有本机改动"));
        }
        if isGit && gitLocal::removeWorktree(&main, &target) && !target.exists() {
            return Ok(true);
        }
        removeArchivedRoot(&target, isGit, lease)
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "删除本机工作树异常"))?
    .map_err(|e| RemoteError::conflict("ARCHIVE_BUSY", format!("同步已停止、本机文件已保留，未删除工作树：{e}")))?;
    if !removed {
        return Err(RemoteError::new(500, None, format!("同步已停止、本机文件已保留，但删除本机工作树目录 {} 失败，请手动删除", pathText(&local))));
    }
    hub.streams.broadcast(Event::SyncWorktreeArchived {
        bindingId: b.bindingId.clone(),
        localDirectory: pathText(&local),
        parentDirectory: origin.localMain.clone(),
        source,
    });
    Ok(SyncArchiveResult {
        scope: request.scope,
        localDirectory: pathText(&local),
        remotePath: b.remotePath,
        branch: entry.and_then(|e| e.branch),
        sessions,
        keptFiles: keep.files.len() as u32,
        archiveDirectory,
        remoteStash,
        remoteRemoved,
    })
}

