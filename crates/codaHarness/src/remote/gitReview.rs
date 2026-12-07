//! 远端 `git diff` 审阅视图（设计 §10.1 H3）：只读查看远端工作树的改动状态与单文件差异。
//! 全部经同一连接的短命令通道执行；远端输出一律视为不可信文本，仓库配置不得借此运行额外程序
//! （禁用 fsmonitor、外部 diff 与 textconv，路径按字面匹配，且不取可选锁）。

use super::gitApi::{GitCounts, GitDiff, GitDiffRequest, GitEntry, GitStatus, GitStatusRequest, gitDiffMax, gitEntriesMax};
use super::remoteExec::{ExecOptions, ExecOutput};
use super::remoteShell::shellQuote;
use super::{RemoteError, RemoteHub};
use std::collections::HashMap;
use std::time::Duration;

const statusTimeout: Duration = Duration::from_secs(60);
const diffTimeout: Duration = Duration::from_secs(30);
const statusOutputMax: usize = 8 << 20;
const numstatOutputMax: usize = 8 << 20;
const pathMax: usize = 4096;

/// 每条命令的公共前导：定位仓库根并切入，再固定环境。退出码 3 目录不存在，4 不在仓库内，5 无 git。
const preamble: &str = "unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_EXTERNAL_DIFF GIT_PAGER GIT_CONFIG_PARAMETERS; \
export LC_ALL=C GIT_OPTIONAL_LOCKS=0 GIT_TERMINAL_PROMPT=0 GIT_PAGER=cat GIT_LITERAL_PATHSPECS=1; \
command -v git >/dev/null 2>&1 || exit 5; \
cd -- \"$DIR\" 2>/dev/null || exit 3; \
root=$(git --no-optional-locks -c core.fsmonitor=false rev-parse --show-toplevel 2>/dev/null) || exit 4; \
cd -- \"$root\" || exit 4; ";

/// 所有 git 调用共用的全局参数。
const gitBase: &str = "git --no-optional-locks --literal-pathspecs -c core.fsmonitor=false -c core.quotePath=false -c core.pager=cat";

fn pathInvalid(message: &str) -> RemoteError {
    RemoteError::new(400, Some("PATH_INVALID"), message)
}

/// 目录路径转 shell 词：`~` 展开为家目录，相对路径相对家目录，其余按字面加引号。
fn dirWord(input: &str) -> Result<String, RemoteError> {
    let text = input.trim();
    if text.is_empty() || text.contains('\0') || text.len() > pathMax {
        return Err(pathInvalid("路径为空或含有非法字符"));
    }
    Ok(match text {
        "~" => "\"$HOME\"".to_owned(),
        _ if text.starts_with("~/") => format!("\"$HOME\"/{}", shellQuote(&text[2..])),
        _ if text.starts_with('~') => return Err(pathInvalid("不支持 ~用户名 写法，请使用绝对路径")),
        _ if text.starts_with('/') => shellQuote(text),
        _ => format!("\"$HOME\"/{}", shellQuote(text)),
    })
}

/// 仓库内相对路径：不得为空、含 NUL、绝对路径或 `..` 分量。
fn relPath(input: &str) -> Result<&str, RemoteError> {
    if input.is_empty() || input.contains('\0') || input.len() > pathMax || input.starts_with('/') || input.split('/').any(|part| part == "..") {
        return Err(pathInvalid("文件路径无效"));
    }
    Ok(input)
}

fn notRepo() -> RemoteError {
    RemoteError::conflict("NOT_GIT_REPO", "该目录不在 Git 仓库内（或仓库归属其他用户而被 Git 拒绝）")
}

/// 把脚本退出码映射为错误；`okCodes` 之外的退出码均视为失败。
fn checkExit(output: &ExecOutput, okCodes: &[u32]) -> Result<(), RemoteError> {
    match output.exitStatus {
        Some(code) if okCodes.contains(&code) => Ok(()),
        Some(3) => Err(RemoteError::new(404, Some("FILE_NOT_FOUND"), "远端目录不存在")),
        Some(4) => Err(notRepo()),
        Some(5) => Err(RemoteError::conflict("GIT_UNAVAILABLE", "远端未安装 git")),
        _ => Err(RemoteError::new(502, None, "远端 git 命令失败")),
    }
}

impl RemoteHub {
    async fn runGit(&self, hostId: &str, dir: &str, body: &str, timeout: Duration, maxOutput: usize) -> Result<ExecOutput, RemoteError> {
        let script = format!("DIR={}; {preamble}{body}", dirWord(dir)?);
        let command = format!("/bin/sh -c {}", shellQuote(&script));
        self.connections.exec(hostId, &command, ExecOptions { timeout, maxOutput, stdin: None }).await
    }

    pub async fn gitStatus(&self, hostId: &str, request: GitStatusRequest) -> Result<GitStatus, RemoteError> {
        self.hosts.get(hostId).await?;
        let dir = request.path.as_str();
        let body = format!("printf '%s\\0' \"$root\"; {gitBase} status --porcelain=v2 -z --branch --untracked-files=all");
        let status = self.runGit(hostId, dir, &body, statusTimeout, statusOutputMax).await?;
        checkExit(&status, &[0])?;
        let staged = self.numstat(hostId, dir, true).await?;
        let unstaged = self.numstat(hostId, dir, false).await?;
        let (root, rest) = splitRoot(&status.stdout);
        Ok(assemble(root, rest, status.truncated, &staged, &unstaged))
    }

    async fn numstat(&self, hostId: &str, dir: &str, staged: bool) -> Result<HashMap<String, GitCounts>, RemoteError> {
        let cached = if staged { " --cached" } else { "" };
        let body = format!("{gitBase} diff --numstat -z --no-ext-diff --no-textconv{cached}");
        let output = self.runGit(hostId, dir, &body, statusTimeout, numstatOutputMax).await?;
        checkExit(&output, &[0])?;
        Ok(parseNumstat(&output.stdout, output.truncated))
    }

    pub async fn gitDiff(&self, hostId: &str, request: GitDiffRequest) -> Result<GitDiff, RemoteError> {
        self.hosts.get(hostId).await?;
        let file = shellQuote(relPath(&request.file)?);
        let orig = request.origPath.as_deref().map(relPath).transpose()?.map(shellQuote);
        let body = diffCommand(&file, orig.as_deref(), request.staged, request.untracked);
        let output = self.runGit(hostId, &request.path, &body, diffTimeout, gitDiffMax).await?;
        // `--no-index` 在存在差异时退出码为 1，属正常。
        checkExit(&output, if request.untracked { &[0, 1] } else { &[0] })?;
        Ok(diffResult(&output))
    }
}

fn diffCommand(file: &str, orig: Option<&str>, staged: bool, untracked: bool) -> String {
    let flags = "--no-ext-diff --no-textconv --no-color";
    if untracked {
        return format!("{gitBase} diff --no-index {flags} -- /dev/null {file}");
    }
    let cached = if staged { " --cached" } else { "" };
    let specs = orig.map_or(file.to_owned(), |old| format!("{old} {file}"));
    format!("{gitBase} diff {flags}{cached} -- {specs}")
}

// ---- 解析 ----

/// 拆出首个 NUL 之前的仓库根与其后的状态输出。
fn splitRoot(data: &[u8]) -> (String, &[u8]) {
    let end = data.iter().position(|b| *b == 0).unwrap_or(data.len());
    let root = String::from_utf8_lossy(&data[..end]).into_owned();
    (root, data.get(end + 1..).unwrap_or(&[]))
}

fn text(field: &[u8]) -> String {
    String::from_utf8_lossy(field).into_owned()
}

/// 解析 `diff --numstat -z`：普通记录 `增\t删\t路径`，重命名与复制为 `增\t删\t` 后跟旧、新路径两条记录；键为新路径。
fn parseNumstat(data: &[u8], truncated: bool) -> HashMap<String, GitCounts> {
    let mut map = HashMap::new();
    let mut records = data.split(|b| *b == 0).peekable();
    while let Some(record) = records.next() {
        let mut cols = record.splitn(3, |b| *b == b'\t');
        let (Some(added), Some(removed), Some(path)) = (cols.next(), cols.next(), cols.next()) else { continue };
        let counts = GitCounts { added: count(added), removed: count(removed) };
        if !path.is_empty() {
            map.insert(text(path), counts);
            continue;
        }
        let (Some(_old), Some(new)) = (records.next(), records.next()) else { break };
        map.insert(text(new), counts);
    }
    // 输出被截断时末条记录可能不完整，丢弃以免错配。
    if truncated {
        map.clear();
    }
    map
}

fn count(field: &[u8]) -> Option<u64> {
    std::str::from_utf8(field).ok()?.parse().ok()
}

#[derive(Default)]
struct Branch {
    name: Option<String>,
    detached: bool,
    head: Option<String>,
    upstream: Option<String>,
    ahead: Option<u64>,
    behind: Option<u64>,
}

fn applyHeader(branch: &mut Branch, header: &str) {
    let Some((key, value)) = header.split_once(' ') else { return };
    match key {
        "branch.oid" => branch.head = (value != "(initial)").then(|| value.chars().take(8).collect()),
        "branch.head" if value == "(detached)" => branch.detached = true,
        "branch.head" => branch.name = Some(value.to_owned()),
        "branch.upstream" => branch.upstream = Some(value.to_owned()),
        "branch.ab" => {
            let mut nums = value.split(' ').map(|n| n.trim_start_matches(['+', '-']).parse::<u64>().ok());
            branch.ahead = nums.next().flatten();
            branch.behind = nums.next().flatten();
        }
        _ => {}
    }
}

fn letter(code: char) -> String {
    if code == '.' { String::new() } else { code.to_string() }
}

struct Pending {
    path: String,
    origPath: Option<String>,
    xy: [char; 2],
    untracked: bool,
    conflicted: bool,
}

/// 解析 `status --porcelain=v2 -z --branch`：返回分支信息与条目（超出上限则 `truncated`）。
fn parseStatus(data: &[u8], outputCut: bool) -> (Branch, Vec<Pending>, bool) {
    let mut branch = Branch::default();
    let mut entries = Vec::new();
    let mut truncated = outputCut;
    let mut records: Vec<&[u8]> = data.split(|b| *b == 0).collect();
    // 输出被截断时末条记录可能不完整。
    if outputCut {
        records.pop();
    }
    let mut it = records.into_iter();
    while let Some(record) = it.next() {
        let line = text(record);
        if let Some(header) = line.strip_prefix("# ") {
            applyHeader(&mut branch, header);
            continue;
        }
        let orig = if line.starts_with("2 ") { it.next().map(text) } else { None };
        let Some(entry) = pendingFrom(&line, orig) else { continue };
        if entries.len() >= gitEntriesMax {
            truncated = true;
            break;
        }
        entries.push(entry);
    }
    (branch, entries, truncated)
}

fn pendingFrom(line: &str, orig: Option<String>) -> Option<Pending> {
    let kind = line.chars().next()?;
    let xyOf = |s: &str| {
        let mut chars = s.chars();
        [chars.next().unwrap_or('.'), chars.next().unwrap_or('.')]
    };
    match kind {
        '?' => Some(Pending { path: line.get(2..)?.to_owned(), origPath: None, xy: ['.', '.'], untracked: true, conflicted: false }),
        '1' => {
            let parts: Vec<&str> = line.splitn(9, ' ').collect();
            Some(Pending { path: parts.get(8)?.to_string(), origPath: None, xy: xyOf(parts.get(1)?), untracked: false, conflicted: false })
        }
        '2' => {
            let parts: Vec<&str> = line.splitn(10, ' ').collect();
            Some(Pending { path: parts.get(9)?.to_string(), origPath: orig, xy: xyOf(parts.get(1)?), untracked: false, conflicted: false })
        }
        'u' => {
            let parts: Vec<&str> = line.splitn(11, ' ').collect();
            Some(Pending { path: parts.get(10)?.to_string(), origPath: None, xy: xyOf(parts.get(1)?), untracked: false, conflicted: true })
        }
        _ => None,
    }
}

fn assemble(root: String, data: &[u8], outputCut: bool, staged: &HashMap<String, GitCounts>, unstaged: &HashMap<String, GitCounts>) -> GitStatus {
    let (branch, pending, truncated) = parseStatus(data, outputCut);
    let entries = pending
        .into_iter()
        .map(|p| GitEntry {
            staged: (p.xy[0] != '.' && !p.untracked).then(|| staged.get(&p.path).copied()).flatten(),
            unstaged: (p.xy[1] != '.' && !p.untracked).then(|| unstaged.get(&p.path).copied()).flatten(),
            index: letter(p.xy[0]),
            worktree: letter(p.xy[1]),
            path: p.path,
            origPath: p.origPath,
            untracked: p.untracked,
            conflicted: p.conflicted,
        })
        .collect();
    let hasUpstream = branch.upstream.is_some();
    GitStatus {
        root,
        branch: branch.name,
        detached: branch.detached,
        head: branch.head,
        upstream: branch.upstream,
        ahead: branch.ahead.filter(|_| hasUpstream),
        behind: branch.behind.filter(|_| hasUpstream),
        entries,
        truncated,
    }
}

/// 把差异输出整理为结果：二进制文件（含 `Binary files … differ` 且无 hunk）不返回文本；截断时回退到最后一个完整行。
fn diffResult(output: &ExecOutput) -> GitDiff {
    let mut bytes: &[u8] = &output.stdout;
    if output.truncated
        && let Some(last) = bytes.iter().rposition(|b| *b == b'\n')
    {
        bytes = &bytes[..=last];
    }
    let body = String::from_utf8_lossy(bytes).into_owned();
    let hasHunk = body.lines().any(|line| line.starts_with("@@"));
    let binary = !hasHunk && body.lines().any(|line| (line.starts_with("Binary files ") || line.starts_with("Files ")) && line.ends_with(" differ"));
    if binary {
        return GitDiff { text: String::new(), binary: true, truncated: false };
    }
    GitDiff { text: body, binary: false, truncated: output.truncated }
}
