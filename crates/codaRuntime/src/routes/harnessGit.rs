//! Coda Harness Git 状态、行级 Diff、分支切换、工程文件索引与改动处理原生路由
//! （`/api/harness/git/{status,diff,branches,checkout,files,stage,unstage,discard,commit}`）。
//!
//! 仅在启用 `harness` Cargo feature 时编译挂载；严格复用 `guard::devicePolicy`、`guard::appRequest`
//! 与 `workspace::resolveWorkspace`，不经 shell 拼接命令、禁用外部 diff/fsmonitor 钩子、
//! 读操作禁用可选锁文件（`GIT_OPTIONAL_LOCKS=0`）、分支切换校验本机主人与租约并兼容 Windows WSL UNC 目录。
mod files;
pub(super) mod project;
mod write;

use super::{
    Caller, Control, Fail, Out, files::fsPath, input, invalidField, queryMap, strictObject, text,
    trimmed,
};
use crate::turn::TurnError;
use axum::{
    body::Body,
    http::{Method, StatusCode, request::Parts},
};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    task::JoinHandle,
};

const gitTimeout: Duration = Duration::from_secs(10);
const gitSwitchTimeout: Duration = Duration::from_secs(300);
/// 会运行钩子的命令退出后，等它剩余输出的时间。
const hookOutputGrace: Duration = Duration::from_millis(300);
const maxStatusEntries: usize = 1000;
const maxStatusBytes: usize = 2 * 1024 * 1024;
const maxBranchEntries: usize = 500;
const maxBranchesBytes: usize = 512 * 1024;
const maxDiffBytes: usize = 512 * 1024;
const maxDiffLines: usize = 2500;
const maxStderrBytes: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Status,
    Diff,
    Branches,
    Checkout,
    Files,
    Stage,
    Unstage,
    Discard,
    Commit,
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        match path {
            "/api/harness/git/status" if get => Some(Self::Status),
            "/api/harness/git/diff" if get => Some(Self::Diff),
            "/api/harness/git/branches" if get => Some(Self::Branches),
            "/api/harness/git/checkout" if post => Some(Self::Checkout),
            "/api/harness/git/files" if get => Some(Self::Files),
            "/api/harness/git/stage" if post => Some(Self::Stage),
            "/api/harness/git/unstage" if post => Some(Self::Unstage),
            "/api/harness/git/discard" if post => Some(Self::Discard),
            "/api/harness/git/commit" if post => Some(Self::Commit),
            _ => None,
        }
    }

    pub(super) fn noStore(self) -> bool {
        let _ = self;
        true
    }
}

struct GitOutput {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    truncated: bool,
}

enum GitRunError {
    NotFound,
    Timeout,
    Failed,
}

async fn readCapped<R: AsyncReadExt + Unpin>(
    mut reader: R,
    limit: usize,
    drainUntilEof: bool,
) -> io::Result<(Vec<u8>, bool)> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    let mut truncated = false;
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        if truncated {
            continue;
        }
        let remaining = limit.saturating_sub(out.len());
        if n > remaining {
            out.extend_from_slice(&buf[..remaining]);
            truncated = true;
            if !drainUntilEof {
                break;
            }
        } else {
            out.extend_from_slice(&buf[..n]);
        }
    }
    Ok((out, truncated))
}

/// 管道开头的内容，以及是否还有没留下的部分。
type PipeHead = Arc<Mutex<(Vec<u8>, bool)>>;

/// 在独立任务里把管道读到结束，只留开头至多 `limit` 字节；调用方不等它，也不影响写的一方。
fn drainHead<R: AsyncReadExt + Unpin + Send + 'static>(mut pipe: R, limit: usize) -> (PipeHead, JoinHandle<()>) {
    let head = PipeHead::default();
    let shared = head.clone();
    let task = tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        while let Ok(n @ 1..) = pipe.read(&mut buf).await {
            let mut head = shared.lock();
            let room = n.min(limit - head.0.len());
            head.0.extend_from_slice(&buf[..room]);
            head.1 |= room < n;
        }
    });
    (head, task)
}

async fn runGitWithOptions(
    dir: &Path,
    args: &[&str],
    maxStdout: usize,
    disableOptionalLocks: bool,
    timeout: Duration,
    killOnStdoutCap: bool,
    stdin: Option<&str>,
) -> Result<GitOutput, GitRunError> {
    // `--literal-pathspecs` 经环境变量 GIT_LITERAL_PATHSPECS 传给子进程：`git switch` 与 `git commit` 会触发仓库钩子，
    // 钩子里的通配 pathspec 会因此静默失配，所以这两个不加（它们不带路径参数，不需要字面路径）。
    // `-c` 同样会传进钩子：空的 `diff.external` 让钩子里输出补丁的 `git diff` 直接失败，检查类钩子会被绕过。
    // 其余命令不该运行仓库钩子，写索引的几个却会触发 `post-index-change`，把钩子目录指到空处。
    let runsHooks = matches!(args.first(), Some(&"switch" | &"commit"));
    let safetyArgs: &[&str] = if runsHooks {
        &["-c", "core.fsmonitor=false"]
    } else {
        &[
            "--literal-pathspecs",
            "-c",
            "core.quotepath=false",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.pager=cat",
            "-c",
            "diff.external=",
            "-c",
            "core.hooksPath=/dev/null",
        ]
    };
    let mut cmd = if let Some((distro, linuxPath)) = coda_core::path::parseWslUncPath(dir) {
        let mut wsl = Command::new("wsl.exe");
        // Linux 侧工作目录由 `--cd` 指定，隔离 Win32 CWD 避免占住安装目录。
        wsl.current_dir(coda_core::path::windowsNeutralWorkingDir())
            .arg("-d")
            .arg(distro)
            .arg("--cd")
            .arg(linuxPath)
            // `--exec` 直接执行 env → git、不经发行版默认 shell：`--` 会把剩余参数拼成一行交给 shell 解释，
            // 文件名里的 `$(…)`、分支名里的 `;` 等会被当成命令执行
            .arg("--exec")
            .arg("env");
        if disableOptionalLocks {
            wsl.arg("GIT_OPTIONAL_LOCKS=0").arg("GIT_NO_LAZY_FETCH=1");
        }
        wsl.arg("GIT_TERMINAL_PROMPT=0").arg("git");
        for item in safetyArgs {
            wsl.arg(item);
        }
        for item in args {
            wsl.arg(item);
        }
        wsl
    } else {
        let mut git = Command::new("git");
        #[cfg(target_os = "linux")]
        {
            coda_core::linuxEnv::stripFlatpakLibraryPath(git.as_std_mut());
            git.env("PATH", coda_core::linuxEnv::augmentedPath(None));
        }
        git.current_dir(dir).env("GIT_TERMINAL_PROMPT", "0");
        if disableOptionalLocks {
            git.env("GIT_OPTIONAL_LOCKS", "0").env("GIT_NO_LAZY_FETCH", "1");
        }
        for item in safetyArgs {
            git.arg(item);
        }
        for item in args {
            git.arg(item);
        }
        git
    };
    // 子进程只以已经核准的工程为目标。桌面从另一个仓库或钩子启动时不能继承其 Git 定位。
    // 从终端启动时也不把那个终端交给 GPG 口令输入。
    for name in [
        "GIT_DIR", "GIT_COMMON_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_NAMESPACE", "GPG_TTY",
    ] {
        cmd.env_remove(name);
    }
    // 钩子与签名程序放进没有控制终端的新会话：不会去抢启动 Coda 的终端，超时也能整组结束。
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if runsHooks {
        // SAFETY: setsid 是异步信号安全的系统调用，不分配内存。
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        const createNoWindow: u32 = 0x0800_0000;
        cmd.creation_flags(createNoWindow);
    }
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound {
            GitRunError::NotFound
        } else {
            GitRunError::Failed
        }
    })?;
    // 尽力放进 Job，宿主退出时连同 wsl.exe 拉起的后代一起结束；Job 不可用时照常执行。
    #[cfg(windows)]
    let job = child
        .raw_handle()
        .and_then(coda_core::supervisor::processGroup::Group::tryAdopt);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let session = child.id().filter(|_| runsHooks);
    let mut stdinPipe = child.stdin.take();
    let stdoutPipe = child.stdout.take().ok_or(GitRunError::Failed)?;
    let stderrPipe = child.stderr.take().ok_or(GitRunError::Failed)?;
    #[cfg(windows)]
    let jobRef = job.as_ref();

    let ioTask = async {
        // 提交说明上限远小于管道缓冲，写完即关；git 提前退出时的写入错误以它自己的报错为准。
        if let (Some(mut pipe), Some(text)) = (stdinPipe.take(), stdin) {
            let _ = pipe.write_all(text.as_bytes()).await;
        }
        // 钩子可能留下不关闭输出的后台进程，等管道读完会一直等下去。git 退出后只再等片刻收尾，
        // 后台进程照常运行、继续写也不出错。
        if runsHooks {
            let (stdout, stdoutTask) = drainHead(stdoutPipe, maxStdout);
            let (stderr, stderrTask) = drainHead(stderrPipe, maxStderrBytes);
            let status = child.wait().await?;
            let _ = tokio::time::timeout(hookOutputGrace, async {
                let _ = stdoutTask.await;
                let _ = stderrTask.await;
            })
            .await;
            let (stdout, truncated) = std::mem::take(&mut *stdout.lock());
            let (stderr, _) = std::mem::take(&mut *stderr.lock());
            return Ok(GitOutput {
                code: status.code(),
                stdout,
                stderr,
                truncated,
            });
        }
        // 始终排空 stderr 至 EOF 避免提前关管道触发 SIGPIPE/EPIPE；`killOnStdoutCap` 为假时 stdout 同样排空至 EOF 且不强杀误报成功。
        let mut stdoutRes = None;
        let mut stderrRes = None;
        let mut stdoutDone = false;
        let mut stderrDone = false;
        let mut stdoutFut = std::pin::pin!(readCapped(stdoutPipe, maxStdout, !killOnStdoutCap));
        let mut stderrFut = std::pin::pin!(readCapped(stderrPipe, maxStderrBytes, true));
        while !stdoutDone || !stderrDone {
            tokio::select! {
                res = &mut stdoutFut, if !stdoutDone => {
                    stdoutDone = true;
                    let (out, truncated) = res?;
                    if truncated && killOnStdoutCap {
                        #[cfg(windows)]
                        if let Some(job) = jobRef {
                            let _ = job.terminate();
                        }
                        let _ = child.kill().await;
                    }
                    stdoutRes = Some((out, truncated));
                }
                res = &mut stderrFut, if !stderrDone => {
                    stderrDone = true;
                    stderrRes = Some(res?);
                }
            }
        }
        let (stdout, truncated) = stdoutRes.unwrap_or_default();
        let (stderr, _stderrTrunc) = stderrRes.unwrap_or_default();
        if truncated && killOnStdoutCap {
            let _ = child.wait().await;
            return Ok::<_, io::Error>(GitOutput {
                code: Some(0),
                stdout,
                stderr,
                truncated: true,
            });
        }
        let status = child.wait().await?;
        Ok(GitOutput {
            code: status.code(),
            stdout,
            stderr,
            truncated,
        })
    };

    match tokio::time::timeout(timeout, ioTask).await {
        Ok(Ok(output)) => {
            // 与终端里提交一致：钩子留下的后台进程与签名拉起的 gpg-agent 不随 Job 关闭结束。
            #[cfg(windows)]
            if runsHooks && let Some(job) = job {
                let _ = job.release();
            }
            Ok(output)
        }
        Ok(Err(_)) => {
            #[cfg(windows)]
            if let Some(job) = &job {
                let _ = job.terminate();
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(GitRunError::Failed)
        }
        Err(_) => {
            #[cfg(windows)]
            if let Some(job) = &job {
                let _ = job.terminate();
            }
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            if let Some(id) = session {
                // SAFETY: 子进程尚未回收，会话首进程的编号仍属于它。
                unsafe { libc::kill(-(id as i32), libc::SIGKILL) };
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(GitRunError::Timeout)
        }
    }
}

async fn runGit(dir: &Path, args: &[&str], maxStdout: usize) -> Result<GitOutput, GitRunError> {
    runGitWithOptions(dir, args, maxStdout, true, gitTimeout, true, None).await
}

#[derive(Clone, Copy)]
enum GitView { Page, Tool }

impl GitView {
    // Git 的读取也可能启动 clean 或 process 过滤器。工具只接受可核实、无外部过滤器的配置，
    // 且不递归进入可能具有独立配置的子模块。仅检查配置名称，不读取命令或密钥值。
    async fn checkFilters(dir: &Path) -> Result<(), GitRunError> {
        let config = runGit(dir, &["config", "--list", "--includes", "--name-only", "-z"], 256 * 1024).await?;
        if config.code != Some(0) || config.truncated || config.stdout.split(|&b| b == 0).any(|key| {
            key.get(..7).is_some_and(|head| head.eq_ignore_ascii_case(b"filter."))
                && key.rsplit(|&b| b == b'.').next().is_some_and(|name| {
                    name.eq_ignore_ascii_case(b"clean") || name.eq_ignore_ascii_case(b"smudge")
                        || name.eq_ignore_ascii_case(b"process")
                })
        }) {
            return Err(GitRunError::Failed);
        }
        Ok(())
    }

    async fn read(self, dir: &Path, args: &[&str], maxStdout: usize) -> Result<GitOutput, GitRunError> {
        if matches!(self, Self::Tool) && matches!(args.first(), Some(&"status" | &"diff")) {
            Self::checkFilters(dir).await?;
            let mut safe = args.to_vec();
            safe.insert(1, "--ignore-submodules=all");
            return runGit(dir, &safe, maxStdout).await;
        }
        runGit(dir, args, maxStdout).await
    }
}

#[derive(Default)]
struct BranchInfo {
    branch: String,
    upstream: Option<String>,
    ahead: u32,
    behind: u32,
    detached: bool,
    unborn: bool,
}

fn parseBranchHeader(raw: &str) -> BranchInfo {
    let mut info = BranchInfo::default();
    let header = raw.trim();
    if let Some(rest) = header
        .strip_prefix("No commits yet on ")
        .or_else(|| header.strip_prefix("Initial commit on "))
    {
        info.unborn = true;
        info.branch = rest.trim().to_owned();
        return info;
    }
    if header.starts_with("HEAD (no branch)") {
        info.detached = true;
        info.branch = "HEAD".to_owned();
        return info;
    }
    let (headPart, trackPart) = match header.rfind(" [") {
        Some(idx) if header.ends_with(']') => {
            (&header[..idx], Some(&header[idx + 2..header.len() - 1]))
        }
        _ => (header, None),
    };
    if let Some((local, remote)) = headPart.split_once("...") {
        info.branch = local.trim().to_owned();
        let remote = remote.trim();
        if !remote.is_empty() {
            info.upstream = Some(remote.to_owned());
        }
    } else {
        info.branch = headPart.trim().to_owned();
    }
    if let Some(track) = trackPart {
        for part in track.split(',') {
            let part = part.trim();
            if let Some(num) = part.strip_prefix("ahead ") {
                info.ahead = num.trim().parse().unwrap_or(0);
            } else if let Some(num) = part.strip_prefix("behind ") {
                info.behind = num.trim().parse().unwrap_or(0);
            }
        }
    }
    info
}

#[derive(Clone, Copy, Default)]
struct DiffStat {
    added: u64,
    removed: u64,
    binary: bool,
}

fn parseNumstatZ(bytes: &[u8]) -> HashMap<String, DiffStat> {
    let mut map = HashMap::new();
    let tokens: Vec<&[u8]> = bytes.split(|&b| b == 0).collect();
    let mut idx = 0usize;
    while idx < tokens.len() {
        let token = tokens[idx];
        idx += 1;
        if token.is_empty() {
            continue;
        }
        let line = String::from_utf8_lossy(token);
        let mut parts = line.splitn(3, '\t');
        let Some(addStr) = parts.next() else { continue };
        let Some(delStr) = parts.next() else { continue };
        let Some(pathPart) = parts.next() else {
            continue;
        };
        let stat = if addStr == "-" || delStr == "-" {
            DiffStat {
                added: 0,
                removed: 0,
                binary: true,
            }
        } else {
            DiffStat {
                added: addStr.parse().unwrap_or(0),
                removed: delStr.parse().unwrap_or(0),
                binary: false,
            }
        };
        let path = if pathPart.is_empty() {
            // 重命名/复制在 `--numstat -z` 下后跟两个 NUL 分隔路径：旧路径、新路径。
            let _oldPath = tokens.get(idx).copied();
            let newPath = tokens.get(idx + 1).copied();
            idx += 2;
            match newPath {
                Some(raw) if !raw.is_empty() => String::from_utf8_lossy(raw).into_owned(),
                _ => continue,
            }
        } else {
            pathPart.to_owned()
        };
        let normalized = path.replace('\\', "/");
        let entry = map.entry(normalized).or_insert_with(DiffStat::default);
        entry.added = entry.added.saturating_add(stat.added);
        entry.removed = entry.removed.saturating_add(stat.removed);
        entry.binary |= stat.binary;
    }
    map
}

fn stripPrefixPath(rawPath: &str, prefix: &str) -> Option<String> {
    let normalized = rawPath.replace('\\', "/");
    if prefix.is_empty() {
        return Some(normalized);
    }
    normalized
        .strip_prefix(prefix)
        .map(str::to_owned)
        .filter(|rest| !rest.is_empty())
}

/// `--show-toplevel` 的输出换成本机可用的路径（WSL 工程换回 UNC）。
fn localRepoRoot(root: &Path, top: &str) -> String {
    match coda_core::path::parseWslUncPath(root) {
        Some((distro, _)) if top.starts_with('/') => wslUncFromPath(root, &distro, "/", top)
            .to_string_lossy()
            .into_owned(),
        _ => top.to_owned(),
    }
}

fn isConflictPair(x: char, y: char) -> bool {
    matches!(
        (x, y),
        ('D', 'D') | ('A', 'U') | ('U', 'D') | ('U', 'A') | ('D', 'U') | ('A', 'A') | ('U', 'U')
    )
}

async fn handleStatus(control: &Control, caller: &Caller, parts: &Parts) -> Result<Out, Fail> {
    let query = queryMap(parts);
    strictObject(&query, &["directory", "summaryOnly"])?;
    let directory = text(&query, "directory", 1, 4096)?;
    let summaryOnly = match query.get("summaryOnly") {
        None => false,
        Some(Value::String(s)) => match s.as_str() {
            "true" | "1" => true,
            "false" | "0" => false,
            _ => return Err(invalidField("summaryOnly")),
        },
        Some(_) => return Err(invalidField("summaryOnly")),
    };
    let root = fsPath::workspaceRoot(&control.data, &control.bots, caller, directory)?;
    statusAt(root, summaryOnly, GitView::Page).await
}

async fn statusAt(root: PathBuf, summaryOnly: bool, view: GitView) -> Result<Out, Fail> {
    let probe = match runGit(
        &root,
        &[
            "rev-parse",
            "--is-inside-work-tree",
            "--show-prefix",
            "--show-toplevel",
        ],
        16 * 1024,
    )
    .await
    {
        Ok(out) => out,
        Err(GitRunError::NotFound) => {
            return Ok(Out::Data(json!({
                "isRepo": false,
                "gitAvailable": false,
                "reason": "未检测到 git 命令",
                "entries": [],
                "totalAdded": 0,
                "totalRemoved": 0,
            })));
        }
        Err(GitRunError::Timeout) => {
            return Err(TurnError::new(StatusCode::GATEWAY_TIMEOUT, "读取 Git 状态超时").into());
        }
        Err(GitRunError::Failed) => {
            return Err(super::unavailable());
        }
    };

    if probe.code != Some(0) {
        return Ok(Out::Data(json!({
            "isRepo": false,
            "gitAvailable": true,
            "entries": [],
            "totalAdded": 0,
            "totalRemoved": 0,
        })));
    }

    let probeText = String::from_utf8_lossy(&probe.stdout);
    // 仓库根目录时第 2 行 prefix 为空行，必须严格按行序读取，不可按空白折叠。
    let mut probeLines = probeText.lines();
    let inside = probeLines.next().unwrap_or("").trim() == "true";
    if !inside {
        return Ok(Out::Data(json!({
            "isRepo": false,
            "gitAvailable": true,
            "entries": [],
            "totalAdded": 0,
            "totalRemoved": 0,
        })));
    }
    let rawPrefix = probeLines.next().unwrap_or("").trim().replace('\\', "/");
    let prefix = if rawPrefix.is_empty() || rawPrefix == "./" {
        String::new()
    } else if rawPrefix.ends_with('/') {
        rawPrefix
    } else {
        format!("{rawPrefix}/")
    };
    let rawTop = probeLines.next().unwrap_or("").trim();
    let repoRoot = (!rawTop.is_empty()).then(|| localRepoRoot(&root, rawTop));

    if summaryOnly {
        let (branchName, detached) =
            match runGit(&root, &["symbolic-ref", "--short", "-q", "HEAD"], 1024).await {
                Ok(sym) if sym.code == Some(0) => {
                    let name = String::from_utf8_lossy(&sym.stdout).trim().to_owned();
                    if name.is_empty() {
                        ("HEAD".to_owned(), true)
                    } else {
                        (name, false)
                    }
                }
                Ok(_) => ("HEAD".to_owned(), true),
                Err(GitRunError::Timeout) => {
                    return Err(
                        TurnError::new(StatusCode::GATEWAY_TIMEOUT, "读取 Git 状态超时").into(),
                    );
                }
                Err(GitRunError::NotFound) => {
                    return Ok(Out::Data(json!({
                        "isRepo": false,
                        "gitAvailable": false,
                        "reason": "未检测到 git 命令",
                        "entries": [],
                        "totalAdded": 0,
                        "totalRemoved": 0,
                    })));
                }
                Err(GitRunError::Failed) => return Err(super::unavailable()),
            };
        return Ok(Out::Data(json!({
            "isRepo": true,
            "gitAvailable": true,
            "summaryOnly": true,
            "branch": branchName,
            "detached": detached,
            "prefix": prefix,
            "repoRoot": repoRoot,
            "totalAdded": 0,
            "totalRemoved": 0,
            "entries": [],
        })));
    }

    // 页面提交时带回的暂存内容标记。要在读列表之前取：读列表期间又暂存了别的，标记过期、提交被拒绝，
    // 反过来就会放行页面上没有的文件。
    let stagedRevision = match view {
        GitView::Page => write::stagedOf(&root).await.ok().map(|staged| staged.revision),
        GitView::Tool => None,
    };

    let statusOut = view.read(
        &root,
        &[
            "status",
            "--porcelain=v1",
            "-b",
            "-z",
            "--untracked-files=all",
            "--",
            ".",
        ],
        maxStatusBytes,
    )
    .await
    .map_err(|err| match err {
        GitRunError::Timeout => {
            TurnError::new(StatusCode::GATEWAY_TIMEOUT, "读取 Git 状态超时").into()
        }
        _ => super::unavailable(),
    })?;
    if statusOut.code != Some(0) {
        return Err(TurnError::bad("读取 Git 仓库状态失败").into());
    }

    let tokens: Vec<&[u8]> = statusOut.stdout.split(|&b| b == 0).collect();
    let mut branch = BranchInfo::default();
    let mut startIdx = 0usize;
    if let Some(first) = tokens.first()
        && let Some(rest) = first.strip_prefix(b"## ")
    {
        branch = parseBranchHeader(&String::from_utf8_lossy(rest));
        startIdx = 1;
    }

    // 统计已跟踪文件增删行数；无提交（unborn）时合并暂存与未暂存统计。
    let statsMap = if branch.unborn {
        let mut merged = HashMap::new();
        if let Ok(staged) = view.read(
            &root,
            &[
                "diff",
                "--numstat",
                "-z",
                "--relative",
                "--cached",
                "--no-ext-diff",
                "--no-textconv",
                "--",
                ".",
            ],
            maxStatusBytes,
        )
        .await
            && staged.code == Some(0)
        {
            merged.extend(parseNumstatZ(&staged.stdout));
        }
        if let Ok(unstaged) = view.read(
            &root,
            &[
                "diff",
                "--numstat",
                "-z",
                "--relative",
                "--no-ext-diff",
                "--no-textconv",
                "--",
                ".",
            ],
            maxStatusBytes,
        )
        .await
            && unstaged.code == Some(0)
        {
            for (path, stat) in parseNumstatZ(&unstaged.stdout) {
                let item = merged.entry(path).or_insert_with(DiffStat::default);
                item.added = item.added.saturating_add(stat.added);
                item.removed = item.removed.saturating_add(stat.removed);
                item.binary |= stat.binary;
            }
        }
        merged
    } else {
        match view.read(
            &root,
            &[
                "diff",
                "--numstat",
                "-z",
                "--relative",
                "--no-ext-diff",
                "--no-textconv",
                "HEAD",
                "--",
                ".",
            ],
            maxStatusBytes,
        )
        .await
        {
            Ok(out) if out.code == Some(0) => parseNumstatZ(&out.stdout),
            _ => HashMap::new(),
        }
    };

    let mut entries = Vec::new();
    let mut truncated = statusOut.truncated;
    let mut totalAdded = 0u64;
    let mut totalRemoved = 0u64;
    let mut idx = startIdx;
    while idx < tokens.len() {
        let token = tokens[idx];
        idx += 1;
        if token.len() < 4 || token[2] != b' ' {
            continue;
        }
        let x = token[0] as char;
        let y = token[1] as char;
        let rawPath = String::from_utf8_lossy(&token[3..]).into_owned();
        let rawOldPath = if matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C') {
            let next = tokens.get(idx).copied();
            idx += 1;
            next.map(|raw| String::from_utf8_lossy(raw).into_owned())
        } else {
            None
        };

        let Some(relPath) = stripPrefixPath(&rawPath, &prefix) else {
            continue;
        };
        let oldRelPath = rawOldPath.and_then(|old| stripPrefixPath(&old, &prefix));

        if entries.len() >= maxStatusEntries {
            truncated = true;
            break;
        }

        let untracked = x == '?' && y == '?';
        let conflicted = isConflictPair(x, y);
        let staged = !untracked && !conflicted && x != ' ' && x != '?';
        let unstaged = !untracked && !conflicted && y != ' ' && y != '?';
        let stat = if untracked {
            None
        } else {
            statsMap.get(&relPath).copied()
        };
        if let Some(s) = stat {
            totalAdded = totalAdded.saturating_add(s.added);
            totalRemoved = totalRemoved.saturating_add(s.removed);
        }

        entries.push(json!({
            "path": relPath,
            "oldPath": oldRelPath,
            "indexStatus": x.to_string(),
            "worktreeStatus": y.to_string(),
            "staged": staged,
            "unstaged": unstaged,
            "untracked": untracked,
            "conflicted": conflicted,
            "added": stat.map(|s| s.added),
            "removed": stat.map(|s| s.removed),
            "binary": stat.is_some_and(|s| s.binary),
        }));
    }

    // 页面要能放弃改动，附上每个文件此刻的磁盘状态标记；供模型用的只读工具不带。
    if matches!(view, GitView::Page) {
        entries = tokio::task::spawn_blocking(move || {
            for entry in &mut entries {
                if entry["untracked"] == true || entry["unstaged"] == true {
                    let mark = write::revision(
                        &root.join(entry["path"].as_str().unwrap_or_default()),
                        entry["worktreeStatus"].as_str().unwrap_or_default(),
                    );
                    entry["revision"] = json!(mark);
                }
            }
            entries
        })
        .await
        .map_err(|_| super::unavailable())?;
    }

    Ok(Out::Data(json!({
        "isRepo": true,
        "gitAvailable": true,
        "branch": branch.branch,
        "upstream": branch.upstream,
        "ahead": branch.ahead,
        "behind": branch.behind,
        "detached": branch.detached,
        "unborn": branch.unborn,
        "prefix": prefix,
        "repoRoot": repoRoot,
        "truncated": truncated,
        "totalAdded": totalAdded,
        "totalRemoved": totalRemoved,
        "stagedRevision": stagedRevision,
        "entries": entries,
    })))
}

fn countUnifiedDiff(diff: &str) -> (u64, u64, bool) {
    let mut added = 0u64;
    let mut removed = 0u64;
    let mut binary = false;
    let mut inHunk = false;
    for line in diff.lines() {
        if line.starts_with("Binary files ") || line == "GIT binary patch" {
            binary = true;
        }
        if line.starts_with("@@ ") {
            inHunk = true;
            continue;
        }
        if line.starts_with("diff --git ") {
            inHunk = false;
            continue;
        }
        if !inHunk {
            continue;
        }
        if line.starts_with('+') && !line.starts_with("+++") {
            added = added.saturating_add(1);
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed = removed.saturating_add(1);
        }
    }
    (added, removed, binary)
}

fn buildUntrackedDiff(root: &Path, relPath: &str) -> Result<Value, Fail> {
    let target = fsPath::resolve(root, relPath, false)?;
    let meta = std::fs::symlink_metadata(&target).map_err(fsPath::ioFail)?;
    if coda_core::path::isSymlinkMeta(&meta) {
        return Err(fsPath::forbidden("不能通过符号链接读取未跟踪文件"));
    }
    if !meta.is_file() {
        return Ok(json!({
            "path": relPath,
            "scope": "unstaged",
            "untracked": true,
            "binary": false,
            "truncated": false,
            "added": 0,
            "removed": 0,
            "diff": "",
        }));
    }
    let _guard = fsPath::readLock(&target)?;
    let mut file = File::open(&target).map_err(fsPath::ioFail)?;
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    let mut truncated = false;
    loop {
        let n = file.read(&mut buf).map_err(fsPath::ioFail)?;
        if n == 0 {
            break;
        }
        let remaining = maxDiffBytes.saturating_sub(raw.len());
        if n > remaining {
            raw.extend_from_slice(&buf[..remaining]);
            truncated = true;
            break;
        }
        raw.extend_from_slice(&buf[..n]);
    }
    let probeLen = raw.len().min(8192);
    if raw[..probeLen].contains(&0) {
        return Ok(json!({
            "path": relPath,
            "scope": "unstaged",
            "untracked": true,
            "binary": true,
            "truncated": false,
            "added": 0,
            "removed": 0,
            "diff": "",
        }));
    }
    let text = String::from_utf8_lossy(&raw).replace("\r\n", "\n");
    let mut lines: Vec<&str> = if text.is_empty() {
        Vec::new()
    } else {
        let mut split: Vec<&str> = text.split('\n').collect();
        if split.len() > 1 && split.last() == Some(&"") {
            split.pop();
        }
        split
    };
    if lines.len() > maxDiffLines {
        lines.truncate(maxDiffLines);
        truncated = true;
    }
    let count = lines.len();
    let mut diff = String::new();
    diff.push_str(&format!("--- /dev/null\n+++ b/{relPath}\n"));
    if count > 0 {
        diff.push_str(&format!("@@ -0,0 +1,{count} @@\n"));
        for line in &lines {
            diff.push('+');
            diff.push_str(line);
            diff.push('\n');
        }
    }
    Ok(json!({
        "path": relPath,
        "scope": "unstaged",
        "untracked": true,
        "binary": false,
        "truncated": truncated,
        "added": count,
        "removed": 0,
        "diff": diff,
    }))
}

async fn runGitDiff(
    view: GitView,
    root: &Path,
    relPath: &str,
    oldPath: Option<&str>,
    extraArgs: &[&str],
) -> Result<GitOutput, GitRunError> {
    let mut args = vec![
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--relative",
        "--unified=3",
    ];
    args.extend_from_slice(extraArgs);
    let hasOld = oldPath.is_some_and(|old| !old.is_empty() && old != relPath);
    if hasOld {
        args.push("-M");
    }
    args.push("--");
    if let Some(old) = oldPath.filter(|old| !old.is_empty() && *old != relPath) {
        args.push(old);
    }
    args.push(relPath);
    view.read(root, &args, maxDiffBytes).await
}

async fn handleDiff(control: &Control, caller: &Caller, parts: &Parts) -> Result<Out, Fail> {
    let query = queryMap(parts);
    strictObject(&query, &["directory", "path", "oldPath", "scope"])?;
    let directory = text(&query, "directory", 1, 4096)?;
    let rawPath = text(&query, "path", 1, 2048)?;
    let rawOldPath = match query.get("oldPath") {
        None => None,
        Some(_) => Some(text(&query, "oldPath", 1, 2048)?),
    };
    let scope = match query.get("scope") {
        None => "all",
        Some(Value::String(s)) if matches!(s.as_str(), "all" | "staged" | "unstaged") => s.as_str(),
        Some(_) => return Err(invalidField("scope")),
    };

    let root = fsPath::workspaceRoot(&control.data, &control.bots, caller, directory)?;
    let segments = fsPath::normalize(rawPath)?;
    if segments.is_empty() {
        return Err(invalidField("path"));
    }
    let relPath = segments.join("/");
    let oldRelPath = match rawOldPath {
        None => None,
        Some(rawOld) => {
            let oldSegments = fsPath::normalize(rawOld)?;
            if oldSegments.is_empty() {
                return Err(invalidField("oldPath"));
            }
            Some(oldSegments.join("/"))
        }
    };
    let diffOldPath = if scope == "unstaged" {
        None
    } else {
        oldRelPath.as_deref()
    };

    // 检查是否未跟踪文件（staged 视图或携带重命名旧路径时不走未跟踪判定）。
    if scope != "staged" && oldRelPath.is_none() {
        let untrackedCheck = runGit(
            &root,
            &["ls-files", "--others", "--exclude-standard", "--", &relPath],
            16 * 1024,
        )
        .await;
        if let Ok(out) = untrackedCheck
            && out.code == Some(0)
            && !out.stdout.iter().all(u8::is_ascii_whitespace)
        {
            let rootClone = root.clone();
            let relClone = relPath.clone();
            let payload =
                tokio::task::spawn_blocking(move || buildUntrackedDiff(&rootClone, &relClone))
                    .await
                    .map_err(|_| super::unavailable())??;
            return Ok(Out::Data(payload));
        }
    }

    trackedDiff(GitView::Page, &root, &relPath, diffOldPath, scope).await
}

async fn trackedDiff(
    view: GitView, root: &Path, relPath: &str, diffOldPath: Option<&str>, scope: &str,
) -> Result<Out, Fail> {
    let diffOut = match scope {
        "staged" => runGitDiff(view, root, relPath, diffOldPath, &["--cached"]).await,
        "unstaged" => runGitDiff(view, root, relPath, None, &[]).await,
        _ => {
            let hasHead = runGit(root, &["rev-parse", "--verify", "--quiet", "HEAD"], 1024)
                .await
                .is_ok_and(|out| out.code == Some(0));
            if hasHead {
                runGitDiff(view, root, relPath, diffOldPath, &["HEAD"]).await
            } else {
                match runGitDiff(view, root, relPath, diffOldPath, &["--cached"]).await {
                    Ok(staged) if !staged.stdout.is_empty() => Ok(staged),
                    Ok(_) => runGitDiff(view, root, relPath, None, &[]).await,
                    Err(err) => Err(err),
                }
            }
        }
    }
    .map_err(|err| match err {
        GitRunError::NotFound => TurnError::bad("未检测到 git 命令").into(),
        GitRunError::Timeout => {
            TurnError::new(StatusCode::GATEWAY_TIMEOUT, "读取 Git Diff 超时").into()
        }
        GitRunError::Failed => super::unavailable(),
    })?;

    if diffOut.code != Some(0) && !diffOut.truncated {
        return Err(TurnError::bad("读取 Git Diff 失败").into());
    }

    let mut diffText = String::from_utf8_lossy(&diffOut.stdout).into_owned();
    let mut truncated = diffOut.truncated;
    if truncated && let Some(lastNewline) = diffText.rfind('\n') {
        diffText.truncate(lastNewline + 1);
    }
    let lineCount = diffText.lines().count();
    if lineCount > maxDiffLines {
        diffText = diffText
            .lines()
            .take(maxDiffLines)
            .collect::<Vec<_>>()
            .join("\n");
        diffText.push('\n');
        truncated = true;
    }

    let (added, removed, binary) = countUnifiedDiff(&diffText);
    Ok(Out::Data(json!({
        "path": relPath,
        "scope": scope,
        "untracked": false,
        "binary": binary,
        "truncated": truncated,
        "added": added,
        "removed": removed,
        "diff": if binary { String::new() } else { diffText },
    })))
}

fn isValidBranchName(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 255
        || name == "HEAD"
        || name == "@"
        || name.starts_with('-')
        || name.starts_with('/')
        || name.ends_with('/')
        || name.starts_with('.')
        || name.ends_with('.')
        || name.contains("..")
        || name.contains("@{")
        || name.contains("//")
        || name.contains('\\')
    {
        return false;
    }
    if name.bytes().any(|b| {
        b < 0x20 || b == 0x7f || matches!(b, b' ' | b'\t' | b'~' | b'^' | b':' | b'?' | b'*' | b'[')
    }) {
        return false;
    }
    // 纵深防御：git 允许、但在 shell 里有特殊含义的字符一律拒绝（WSL 工程经 wsl.exe 调 git，
    // 已改为 `--exec` 不经 shell，这里再挡一层）
    if name.bytes().any(|b| {
        matches!(
            b,
            b'$' | b'`' | b';' | b'&' | b'|' | b'<' | b'>' | b'(' | b')' | b'\'' | b'"'
        )
    }) {
        return false;
    }
    for segment in name.split('/') {
        if segment.is_empty() || segment.starts_with('.') || segment.ends_with(".lock") {
            return false;
        }
    }
    true
}

fn translateCheckoutError(stderrBytes: &[u8]) -> TurnError {
    let raw = String::from_utf8_lossy(stderrBytes);
    let lower = raw.to_ascii_lowercase();
    if lower.contains("already used by worktree") || lower.contains("already checked out at") {
        return TurnError::new(
            StatusCode::CONFLICT,
            "该分支已在其他工作树（worktree）中检出，无法重复切换",
        );
    }
    if lower.contains("would be overwritten by")
        || lower.contains("local changes to the following files")
        || lower.contains("untracked working tree files would be overwritten")
    {
        return TurnError::new(
            StatusCode::CONFLICT,
            "工作区存在未提交改动，切换分支会覆盖这些文件，请先提交或暂存",
        );
    }
    if lower.contains("already exists") {
        return TurnError::new(StatusCode::CONFLICT, "同名分支已存在");
    }
    if lower.contains("index.lock") {
        return TurnError::new(
            StatusCode::CONFLICT,
            "检测到 Git 索引锁冲突（index.lock），可能有其他 Git 进程正在运行或上次操作异常中断；请确认无其他 Git 进程后清理锁文件并重试",
        );
    }
    if lower.contains("invalid reference") || lower.contains("not a valid branch name") {
        return TurnError::bad("分支名称无效");
    }
    let detail = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| {
            line.strip_prefix("fatal:")
                .or_else(|| line.strip_prefix("error:"))
                .map(str::trim)
                .unwrap_or(line)
        })
        .unwrap_or("");
    if detail.is_empty() {
        TurnError::new(StatusCode::CONFLICT, "切换分支失败")
    } else {
        TurnError::new(StatusCode::CONFLICT, format!("切换分支失败：{detail}"))
    }
}

fn parseBranchEntries(
    stdout: &[u8],
    byteTruncated: bool,
    expectLocal: bool,
    maxEntries: Option<usize>,
) -> (Vec<Value>, String, bool) {
    // 字节上限截断时丢弃最后一个换行符之后的残缺记录，避免输出半截分支名。
    let slice = if byteTruncated {
        match stdout.iter().rposition(|&b| b == b'\n') {
            Some(pos) => &stdout[..pos],
            None => &[][..],
        }
    } else {
        stdout
    };
    let mut entries = Vec::new();
    let mut currentBranch = String::new();
    let mut listTruncated = byteTruncated;

    for line in slice.split(|&b| b == b'\n') {
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split(|&b| b == 0);
        let headMark = String::from_utf8_lossy(fields.next().unwrap_or_default());
        let shortName = String::from_utf8_lossy(fields.next().unwrap_or_default()).into_owned();
        let fullRef = String::from_utf8_lossy(fields.next().unwrap_or_default()).into_owned();
        let upstream = String::from_utf8_lossy(fields.next().unwrap_or_default()).into_owned();
        let worktreePath = String::from_utf8_lossy(fields.next().unwrap_or_default()).into_owned();
        if shortName.is_empty() || fullRef.is_empty() {
            continue;
        }
        let isLocal = fullRef.starts_with("refs/heads/");
        let isRemote = fullRef.starts_with("refs/remotes/");
        if expectLocal && !isLocal {
            continue;
        }
        if !expectLocal && (!isRemote || fullRef.ends_with("/HEAD") || !shortName.contains('/')) {
            continue;
        }
        if let Some(limit) = maxEntries
            && entries.len() >= limit
        {
            listTruncated = true;
            break;
        }
        let isCurrent = isLocal && headMark.trim() == "*";
        if isCurrent {
            currentBranch = shortName.clone();
        }
        let inOtherWorktree = isLocal && !isCurrent && !worktreePath.trim().is_empty();
        entries.push(json!({
            "name": shortName,
            "kind": if isLocal { "local" } else { "remote" },
            "current": isCurrent,
            "upstream": if upstream.trim().is_empty() { Value::Null } else { Value::String(upstream) },
            "inOtherWorktree": inOtherWorktree,
        }));
    }

    (entries, currentBranch, listTruncated)
}

async fn handleBranches(control: &Control, caller: &Caller, parts: &Parts) -> Result<Out, Fail> {
    let query = queryMap(parts);
    strictObject(&query, &["directory"])?;
    let directory = text(&query, "directory", 1, 4096)?;
    let root = fsPath::workspaceRoot(&control.data, &control.bots, caller, directory)?;
    branchesAt(root).await
}

async fn branchesAt(root: PathBuf) -> Result<Out, Fail> {
    let probe = runGit(&root, &["rev-parse", "--is-inside-work-tree"], 4096)
        .await
        .map_err(|err| match err {
            GitRunError::NotFound => TurnError::bad("未检测到 git 命令").into(),
            GitRunError::Timeout => {
                TurnError::new(StatusCode::GATEWAY_TIMEOUT, "读取 Git 分支超时").into()
            }
            GitRunError::Failed => super::unavailable(),
        })?;
    if probe.code != Some(0) || String::from_utf8_lossy(&probe.stdout).trim() != "true" {
        return Ok(Out::Data(json!({
            "isRepo": false,
            "current": "",
            "detached": false,
            "branches": [],
        })));
    }

    let formatArg =
        "--format=%(HEAD)%00%(refname:short)%00%(refname)%00%(upstream:short)%00%(worktreepath)";
    let localArgs = [
        "for-each-ref",
        "--sort=-committerdate",
        formatArg,
        "refs/heads",
    ];
    let remoteArgs = [
        "for-each-ref",
        "--sort=-committerdate",
        formatArg,
        "--count=550",
        "refs/remotes",
    ];
    let (localOut, remoteOut) = tokio::try_join!(
        runGit(&root, &localArgs, maxBranchesBytes),
        runGit(&root, &remoteArgs, maxBranchesBytes),
    )
    .map_err(|err| match err {
        GitRunError::Timeout => {
            TurnError::new(StatusCode::GATEWAY_TIMEOUT, "读取 Git 分支超时").into()
        }
        _ => super::unavailable(),
    })?;
    if (localOut.code != Some(0) && !localOut.truncated)
        || (remoteOut.code != Some(0) && !remoteOut.truncated)
    {
        return Err(TurnError::bad("读取 Git 分支列表失败").into());
    }

    // 本地分支全量列出不受远端数量挤压，远端分支独立按上限截取。
    let (mut branches, mut currentBranch, _) =
        parseBranchEntries(&localOut.stdout, localOut.truncated, true, None);
    let (remoteBranches, _, remoteTruncated) = parseBranchEntries(
        &remoteOut.stdout,
        remoteOut.truncated,
        false,
        Some(maxBranchEntries),
    );
    branches.extend(remoteBranches);

    let mut detached = false;
    if currentBranch.is_empty() {
        if let Ok(sym) = runGit(&root, &["symbolic-ref", "--short", "-q", "HEAD"], 1024).await
            && sym.code == Some(0)
        {
            currentBranch = String::from_utf8_lossy(&sym.stdout).trim().to_owned();
        } else {
            detached = true;
            currentBranch = "HEAD".to_owned();
        }
    }

    Ok(Out::Data(json!({
        "isRepo": true,
        "current": currentBranch,
        "detached": detached,
        "remoteTruncated": remoteTruncated,
        "branches": branches,
    })))
}

fn wslUncFromPath(root: &Path, distro: &str, linuxRoot: &str, target: &str) -> PathBuf {
    use std::path::{Component, Prefix};
    let server = match root.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::UNC(s, _) | Prefix::VerbatimUNC(s, _) => {
                s.to_str().unwrap_or("wsl.localhost").to_owned()
            }
            _ => "wsl.localhost".to_owned(),
        },
        _ => "wsl.localhost".to_owned(),
    };
    let joined = if target.starts_with('/') {
        target.to_owned()
    } else if linuxRoot == "/" {
        format!("/{target}")
    } else {
        format!("{}/{target}", linuxRoot.trim_end_matches('/'))
    };
    let mut segs: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segs.pop();
            }
            other => segs.push(other),
        }
    }
    let mut unc = format!(r"\\{server}\{distro}");
    if segs.is_empty() {
        unc.push('\\');
    } else {
        for seg in segs {
            unc.push('\\');
            unc.push_str(seg);
        }
    }
    PathBuf::from(unc)
}

async fn hasIndexLock(root: &Path) -> bool {
    if let Ok(out) = runGit(root, &["rev-parse", "--git-path", "index.lock"], 4096).await
        && out.code == Some(0)
    {
        let raw = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !raw.is_empty() {
            let lockPath = if let Some((distro, linuxRoot)) = coda_core::path::parseWslUncPath(root)
            {
                wslUncFromPath(root, &distro, &linuxRoot, &raw)
            } else {
                let p = Path::new(&raw);
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    root.join(p)
                }
            };
            return std::fs::symlink_metadata(&lockPath).is_ok();
        }
    }
    std::fs::symlink_metadata(root.join(".git").join("index.lock")).is_ok()
}

async fn handleCheckout(
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    if !caller.allowLocalCustom() {
        return Err(TurnError::forbidden("仅本机客户端可切换 Git 分支").into());
    }
    let map = input(parts, body).await?;
    strictObject(&map, &["directory", "branch", "create"])?;
    let directory = text(&map, "directory", 1, 4096)?;
    let branch = trimmed(&map, "branch", 1, 255)?;
    let create = match map.get("create") {
        None => false,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => return Err(invalidField("create")),
    };
    if !isValidBranchName(branch) {
        return Err(invalidField("branch"));
    }

    let root = fsPath::workspaceRoot(&control.data, &control.bots, caller, directory)?;
    let lease = parts
        .headers
        .get("x-coda-lease")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    fsPath::assertLease(&root, lease)?;

    let refCheck = runGit(&root, &["check-ref-format", "--branch", branch], 1024)
        .await
        .map_err(|err| match err {
            GitRunError::NotFound => TurnError::bad("未检测到 git 命令").into(),
            GitRunError::Timeout => {
                TurnError::new(StatusCode::GATEWAY_TIMEOUT, "校验分支名称超时").into()
            }
            GitRunError::Failed => super::unavailable(),
        })?;
    if refCheck.code != Some(0) {
        return Err(invalidField("branch"));
    }

    let switchResult = if create {
        runGitWithOptions(
            &root,
            &["switch", "-c", branch],
            16 * 1024,
            false,
            gitSwitchTimeout,
            false,
            None,
        )
        .await
    } else {
        let localRef = format!("refs/heads/{branch}");
        let hasLocal = runGit(&root, &["show-ref", "--verify", "--quiet", &localRef], 256)
            .await
            .is_ok_and(|out| out.code == Some(0));
        if hasLocal {
            runGitWithOptions(
                &root,
                &["switch", "--", branch],
                16 * 1024,
                false,
                gitSwitchTimeout,
                false,
                None,
            )
            .await
        } else {
            let remoteRef = format!("refs/remotes/{branch}");
            let hasRemote = runGit(&root, &["show-ref", "--verify", "--quiet", &remoteRef], 256)
                .await
                .is_ok_and(|out| out.code == Some(0));
            if !hasRemote {
                return Err(TurnError::new(StatusCode::NOT_FOUND, "目标分支不存在").into());
            }
            runGitWithOptions(
                &root,
                &["switch", "--track", "--", branch],
                16 * 1024,
                false,
                gitSwitchTimeout,
                false,
                None,
            )
            .await
        }
    };

    let switchOut = match switchResult {
        Ok(out) => out,
        Err(GitRunError::NotFound) => return Err(TurnError::bad("未检测到 git 命令").into()),
        Err(GitRunError::Timeout) => {
            // 超时后 git switch 已被结束，它持有的 index.lock 多半残留在原地：先说清切换被中途中止，再给锁文件的恢复办法
            let lockHint = if hasIndexLock(&root).await {
                "；仓库里残留了 .git/index.lock，确认没有其他 Git 进程后删除它再重试"
            } else {
                ""
            };
            return Err(TurnError::new(
                StatusCode::GATEWAY_TIMEOUT,
                format!("切换分支超时，已中止；工作区可能停在两个分支之间，请先在终端用 git status 检查{lockHint}"),
            )
            .into());
        }
        Err(GitRunError::Failed) => return Err(super::unavailable()),
    };

    // 失败原因只按 git 的报错判断（translateCheckoutError 已能识别 index.lock）：事后查锁文件会把真正的原因盖掉
    if switchOut.code != Some(0) {
        return Err(translateCheckoutError(&switchOut.stderr).into());
    }

    let resolved = runGit(&root, &["symbolic-ref", "--short", "-q", "HEAD"], 1024)
        .await
        .ok()
        .filter(|out| out.code == Some(0))
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| branch.to_owned());

    Ok(Out::Data(json!({
        "branch": resolved,
        "created": create,
    })))
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    match op {
        Op::Status => handleStatus(control, caller, parts).await,
        Op::Diff => handleDiff(control, caller, parts).await,
        Op::Branches => handleBranches(control, caller, parts).await,
        Op::Checkout => handleCheckout(control, caller, parts, body).await,
        Op::Files => files::handle(control, caller, parts).await,
        Op::Stage | Op::Unstage | Op::Discard | Op::Commit => {
            write::handle(op, control, caller, parts, body).await
        }
    }
}
