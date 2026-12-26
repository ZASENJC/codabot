//! 「变更」页处理改动：单文件暂存、取消暂存、放弃修改，以及提交已暂存的内容。
//! 只限电脑本机主人，租约与工程目录校验同切换分支；不做推送、拉取、改写历史与整仓放弃。
use super::{
    super::{
        Caller, Control, Fail, Out,
        files::fsPath::{self, badRequest, coded},
        input, strictObject, text, trimmed, unavailable,
    },
    GitOutput, GitRunError, Op, gitSwitchTimeout, isConflictPair, localRepoRoot, runGit,
    runGitWithOptions,
};
use crate::turn::TurnError;
use axum::{
    body::Body,
    http::{StatusCode, request::Parts},
};
use coda_harness::remote::RemoteHub;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};

/// 报错原文最多带给页面的字符数。
const maxErrorChars: usize = 4000;

/// 文件此刻的磁盘状态标记：工作区状态、大小与修改时间（Unix 另含 ctime 与 inode）。
/// 放弃修改时页面带回看到的标记，不一致说明磁盘已经变了。
pub(super) fn revision(path: &Path, worktree: &str) -> String {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return format!("{worktree}-missing");
    };
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_nanos());
    #[cfg(unix)]
    let extra = {
        use std::os::unix::fs::MetadataExt;
        format!("-{}.{}-{}", meta.ctime(), meta.ctime_nsec(), meta.ino())
    };
    #[cfg(not(unix))]
    let extra = "";
    format!("{worktree}-{}-{modified}{extra}", meta.len())
}

fn conflict(message: impl Into<String>) -> Fail {
    TurnError::new(StatusCode::CONFLICT, message.into()).into()
}

fn changed(path: &str) -> Fail {
    coded(
        StatusCode::CONFLICT,
        format!("「{path}」已经变化，请刷新后再试"),
        "ESTALE",
    )
}

fn runFail(error: GitRunError) -> Fail {
    match error {
        GitRunError::NotFound => badRequest("未检测到 git 命令"),
        GitRunError::Timeout => TurnError::new(
            StatusCode::GATEWAY_TIMEOUT,
            "Git 操作超时，已中止；请先在终端用 git status 检查，若残留 .git/index.lock，确认没有其他 Git 进程后删除它再重试",
        )
        .into(),
        GitRunError::Failed => unavailable(),
    }
}

/// 失败时把 git 的报错原文交给用户（钩子的输出也在其中）。
fn checked(out: GitOutput) -> Result<GitOutput, Fail> {
    if out.code == Some(0) {
        return Ok(out);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let raw = if stderr.trim().is_empty() {
        String::from_utf8_lossy(&out.stdout)
    } else {
        stderr
    };
    let detail: String = raw.trim().chars().take(maxErrorChars).collect();
    Err(conflict(if detail.is_empty() {
        "Git 操作失败".to_owned()
    } else {
        detail
    }))
}

async fn writeGit(root: &Path, args: &[&str], stdin: Option<&str>) -> Result<GitOutput, Fail> {
    let out = runGitWithOptions(root, args, 16 * 1024, false, gitSwitchTimeout, false, stdin);
    checked(out.await.map_err(runFail)?)
}

/// 单个文件此刻的 `(暂存区, 工作区)` 状态。路径按字面匹配，只认文件本身：
/// 目录、嵌套仓库或已被目录顶替的文件会带出别的路径，一律按「已变化」拒绝。
/// 从暂存区删掉又留在磁盘上的文件同时有「已删除」与「未跟踪」两条。
async fn statesOf(root: &Path, path: &str) -> Result<Vec<(char, char)>, Fail> {
    let args = [
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--no-renames",
        "--",
        path,
    ];
    let out = checked(runGit(root, &args, 64 * 1024).await.map_err(runFail)?)?;
    let mut states = Vec::new();
    for token in out.stdout.split(|&b| b == 0).filter(|token| !token.is_empty()) {
        let line = String::from_utf8_lossy(token);
        let (Some(pair), Some(full)) = (line.get(..2), line.get(3..)) else {
            return Err(changed(path));
        };
        // git 给的是相对仓库根的路径，工程可能是仓库的子目录。
        let same = full
            .strip_suffix(path)
            .is_some_and(|head| head.is_empty() || head.ends_with('/'));
        let mut pair = pair.chars();
        let (Some(x), Some(y)) = (pair.next(), pair.next()) else {
            return Err(changed(path));
        };
        if !same {
            return Err(changed(path));
        }
        if isConflictPair(x, y) {
            return Err(conflict(format!("「{path}」有合并冲突，请先在终端里解决")));
        }
        states.push((x, y));
    }
    Ok(states)
}

/// 暂存区相对上次提交的全部改动，范围是整个仓库。
pub(super) struct Staged {
    /// 内容标记：页面提交时带回看到的那个，不一致说明暂存内容已经变了。
    pub(super) revision: String,
    /// 相对仓库根的路径。
    names: Vec<String>,
}

pub(super) async fn stagedOf(root: &Path) -> Result<Staged, Fail> {
    // `diff.relative` 会把工程目录之外的改动藏起来，子模块的 `ignore` 设置会把已暂存的新指针藏起来。
    let args = [
        "-c",
        "diff.relative=false",
        "diff",
        "--cached",
        "--raw",
        "--no-abbrev",
        "--no-renames",
        "--ignore-submodules=none",
        "-z",
    ];
    let out = checked(runGit(root, &args, 8 * 1024 * 1024).await.map_err(runFail)?)?;
    if out.truncated {
        return Err(conflict("已暂存的文件过多，请在终端里提交"));
    }
    // 每个文件两段：`:旧模式 新模式 旧哈希 新哈希 状态` 与路径。
    let names = out.stdout.split(|&b| b == 0).skip(1).step_by(2);
    Ok(Staged {
        revision: format!("{:x}", Sha256::digest(&out.stdout)),
        names: names.map(|name| String::from_utf8_lossy(name).into_owned()).collect(),
    })
}

/// 要放弃的文件的绝对路径。各级父目录都不能是链接，文件自身是链接时只动链接本身。
fn targetOf(root: &Path, path: &str) -> Result<PathBuf, Fail> {
    // 原来的目录换成了同名文件时，git 恢复里面的文件会先删掉它。Windows 把这种路径报成「不存在」，要逐级看。
    let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
    let mut dir = root.to_path_buf();
    for part in parent.split('/').filter(|part| !part.is_empty()) {
        dir.push(part);
        match fsPath::lstat(&dir)? {
            Some(meta) if meta.is_file() => {
                return Err(conflict(format!(
                    "「{path}」所在的文件夹现在是同名文件「{part}」，恢复会删掉它，请先移走或改名"
                )));
            }
            Some(_) => {}
            None => break,
        }
    }
    // 逐段拼接，Windows 回收站接口只认反斜杠。
    let mut target = root.to_path_buf();
    target.extend(path.split('/'));
    let expected = target.parent().unwrap_or(root);
    let actual = fsPath::resolve(root, parent, true)?;
    if !fsPath::isWithin(expected, &actual) || !fsPath::isWithin(&actual, expected) {
        return Err(fsPath::forbidden("不能通过符号链接操作文件"));
    }
    if fsPath::lstat(&target)?.is_some_and(|meta| meta.is_dir()) {
        return Err(badRequest("只能放弃单个文件的修改"));
    }
    Ok(target)
}

/// 移到系统回收站；没有回收站或放不进去时返回 `false`，由调用方直接删除。
async fn moveToTrash(target: &Path) -> bool {
    if coda_core::path::parseWslUncPath(target).is_some() {
        return false;
    }
    #[cfg(windows)]
    {
        let target = target.to_path_buf();
        tokio::task::spawn_blocking(move || recycle(&target)).await.unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        use std::{process::Stdio, time::Duration};
        let mut command = if cfg!(target_os = "macos") {
            tokio::process::Command::new("/usr/bin/trash")
        } else {
            let mut command = tokio::process::Command::new("gio");
            #[cfg(target_os = "linux")]
            {
                coda_core::linuxEnv::stripFlatpakLibraryPath(command.as_std_mut());
                command.env("PATH", coda_core::linuxEnv::augmentedPath(None));
            }
            command.args(["trash", "--"]);
            command
        };
        // 路径是绝对路径，不会被当成选项。
        command
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        tokio::time::timeout(Duration::from_secs(10), command.status())
            .await
            .is_ok_and(|status| status.is_ok_and(|status| status.success()))
    }
}

/// 只用于本机固定磁盘：网络盘与可移动盘没有回收站，系统会直接删除却同样报成功。
#[cfg(windows)]
fn recycle(target: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Storage::FileSystem::GetDriveTypeW,
        UI::Shell::{
            FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
            SHFILEOPSTRUCTW, SHFileOperationW,
        },
    };
    const driveFixed: u32 = 3;
    let text = target.as_os_str().to_string_lossy();
    let Some(drive) = text.get(..2).filter(|drive| drive.ends_with(':')) else {
        return false;
    };
    let drive: Vec<u16> = format!("{drive}\\").encode_utf16().chain([0]).collect();
    // 双 NUL 结尾的路径列表，只有一项。
    let from: Vec<u16> = target.as_os_str().encode_wide().chain([0, 0]).collect();
    // SAFETY: 两个缓冲区都以 NUL 结尾并在调用期间有效，其余指针按接口约定可为空。
    unsafe {
        if GetDriveTypeW(drive.as_ptr()) != driveFixed {
            return false;
        }
        let mut operation: SHFILEOPSTRUCTW = std::mem::zeroed();
        operation.wFunc = FO_DELETE;
        operation.pFrom = from.as_ptr();
        operation.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16;
        SHFileOperationW(&mut operation) == 0 && operation.fAnyOperationsAborted == 0
    }
}

async fn discard(root: &Path, path: &str, seen: &str, lease: Option<&str>) -> Result<Out, Fail> {
    let target = targetOf(root, path)?;
    let _guard = fsPath::writeLock(&[&target])?;
    fsPath::assertLease(root, lease)?;
    let states = statesOf(root, path).await?;
    // 只放弃工作区里的改动：已暂存的部分保留，未跟踪的文件则是删除它。
    let Some(&(_, worktree)) = states.iter().find(|(_, y)| matches!(y, '?' | 'M' | 'D' | 'T')) else {
        return Err(changed(path));
    };
    if revision(&target, &worktree.to_string()) != seen {
        return Err(changed(path));
    }
    if worktree != '?' {
        // checkout-index 从暂存区取回单个文件，参数按字面当文件名。
        writeGit(root, &["checkout-index", "-f", "-u", "--", path], None).await?;
        return Ok(Out::Data(json!({ "trashed": false })));
    }
    let trashed = moveToTrash(&target).await;
    if !trashed {
        std::fs::remove_file(&target).map_err(fsPath::ioFail)?;
    }
    Ok(Out::Data(json!({ "trashed": trashed })))
}

async fn commit(
    root: &Path,
    message: &str,
    seen: &str,
    gate: Option<Arc<RemoteHub>>,
) -> Result<Out, Fail> {
    let probe = checked(
        runGit(root, &["rev-parse", "--show-prefix", "--show-toplevel"], 16 * 1024)
            .await
            .map_err(runFail)?,
    )?;
    let probe = String::from_utf8_lossy(&probe.stdout);
    let mut lines = probe.lines();
    let prefix = lines.next().unwrap_or_default();
    let top = localRepoRoot(root, lines.next().unwrap_or_default());
    // 提交会运行仓库钩子，与本机 bash 同一道信任门：远端同步来的可执行配置还没确认时不执行。
    if let Some(hub) = gate
        && (hub.hasSyncReviews(&root.to_string_lossy()) || hub.hasSyncReviews(&top))
    {
        return Err(conflict(
            "远端同步来的改动里有可执行配置或 Agent 指令文件还没确认。提交会运行仓库钩子，请先在同步面板审阅这些改动",
        ));
    }
    let staged = stagedOf(root).await?;
    if staged.names.is_empty() {
        return Err(conflict("没有已暂存的改动"));
    }
    // 工程是仓库的子目录时，页面看不到外面的暂存内容，不能替用户一起提交。
    let outside: Vec<&String> = staged.names.iter().filter(|name| !name.starts_with(prefix)).collect();
    if let Some(first) = outside.first() {
        return Err(conflict(format!(
            "仓库里工程目录之外还有 {} 个已暂存的文件（如 {first}），这里看不到它们，请在终端里提交或取消暂存",
            outside.len()
        )));
    }
    if staged.revision != seen {
        return Err(coded(
            StatusCode::CONFLICT,
            "已暂存的内容刚刚有变化，请核对后再提交",
            "ESTALE",
        ));
    }
    writeGit(root, &["commit", "--quiet", "-F", "-"], Some(message)).await?;
    let head = runGit(root, &["rev-parse", "--short", "HEAD"], 1024).await.ok();
    Ok(Out::Data(json!({
        "commit": head.map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned()),
    })))
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    if !caller.allowLocalCustom() {
        return Err(TurnError::forbidden("仅本机客户端可处理 Git 改动").into());
    }
    let map = input(parts, body).await?;
    strictObject(
        &map,
        match op {
            Op::Commit => &["directory", "message", "revision"][..],
            Op::Discard => &["directory", "path", "revision"],
            Op::Unstage => &["directory", "path", "oldPath"],
            _ => &["directory", "path"],
        },
    )?;
    let directory = text(&map, "directory", 1, 4096)?;
    let root = fsPath::workspaceRoot(&control.data, &control.bots, caller, directory)?;
    let lease = parts
        .headers
        .get("x-coda-lease")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    fsPath::assertLease(&root, lease)?;
    if op == Op::Commit {
        let message = trimmed(&map, "message", 1, 8192)?;
        let seen = text(&map, "revision", 0, 256)?;
        return commit(&root, message, seen, control.harnessHubForGate()).await;
    }

    let path = relative(&map, "path")?;
    match op {
        Op::Stage => {
            if !statesOf(&root, &path).await?.iter().any(|(_, y)| *y != ' ') {
                return Err(changed(&path));
            }
            writeGit(&root, &["add", "-A", "--", &path], None).await?;
        }
        Op::Unstage => {
            // 重命名在暂存区里是旧路径删除加新路径新增，一起退回。
            let mut paths = vec![path];
            if map.contains_key("oldPath") {
                paths.push(relative(&map, "oldPath")?);
            }
            for path in &paths {
                if !statesOf(&root, path).await?.iter().any(|(x, _)| !matches!(x, ' ' | '?')) {
                    return Err(changed(path));
                }
            }
            let mut args = vec!["reset", "--quiet", "--"];
            args.extend(paths.iter().map(String::as_str));
            writeGit(&root, &args, None).await?;
        }
        _ => return discard(&root, &path, text(&map, "revision", 1, 256)?, lease).await,
    }
    Ok(Out::Data(json!({})))
}

fn relative(map: &Map<String, Value>, key: &str) -> Result<String, Fail> {
    let segments = fsPath::normalize(text(map, key, 1, 2048)?)?;
    if segments.is_empty() {
        return Err(super::super::invalidField(key));
    }
    Ok(segments.join("/"))
}
