//! 远端进程树探测：识别终端里手动启动的 `claude` / `codex` / `agy`（设计 §5.3「手动启动识别」），
//! 并在 `vpsTerminalWait` 超时时列出前台进程的子进程与运行时长（设计 §5.2「在等什么」）。
//! 根进程：tmux 终端取窗格进程（`tmux display -p '#{pane_pid}'`），普通终端取包装 shell 记录在缓存目录里的 pid。

use super::RemoteHub;
use super::RemoteError;
use super::agentApi::RemoteProcess;
use super::api::Adapter;
use super::remoteExec::{ExecOptions, ExecOutput};
use super::remoteShell::{cacheRootExpr, shellQuote, tmuxBase, validUploadKey};
use super::terminal::Terminal;
use bytes::Bytes;
use std::time::Duration;

/// 远端 `sh` 的启动命令：先读完 stdin 再 `eval`。
const shellRunner: &str = "sh -c 'eval \"$(cat)\"'";
/// 命令行展示的最大字符数。
const argsShown: usize = 100;
/// `waitingOn` 最多列出的子进程数。
const childrenMax: usize = 12;

/// 经 stdin 把脚本交给远端 `sh` 执行（不受登录 shell 种类与引号规则影响）。
pub(crate) async fn runSh(hub: &RemoteHub, hostId: &str, script: &str, timeout: Duration, maxOutput: usize) -> Result<ExecOutput, RemoteError> {
    let options = ExecOptions { timeout, maxOutput, stdin: Some(Bytes::from(script.to_owned())) };
    hub.connections.exec(hostId, shellRunner, options).await
}

#[derive(Clone, Debug)]
pub(crate) struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    pub elapsed: u64,
    pub args: String,
}

/// 一次进程快照。
pub(crate) struct ProcSnapshot {
    /// 远端当前时间（Unix 秒）。
    pub now: u64,
    pub root: Option<u32>,
    pub procs: Vec<ProcInfo>,
}

/// 记录根进程 pid 的位置（普通终端的包装 shell 写入，见 `ptyChannel`）。
pub(crate) fn pidFileExpr(terminalId: &str) -> String {
    format!("{cacheRootExpr}/pids/{terminalId}")
}

fn rootScript(term: &Terminal) -> Option<String> {
    if let Some(binding) = term.tmux() {
        let target = shellQuote(&format!("={}:", binding.sessionName));
        return Some(format!("R=$({tmuxBase} display -p -t {target} '#{{pane_pid}}' 2>/dev/null)"));
    }
    validUploadKey(term.terminalId()).then(|| format!("R=$(cat \"{}\" 2>/dev/null)", pidFileExpr(term.terminalId())))
}

fn snapshotScript(term: &Terminal) -> Option<String> {
    let root = rootScript(term)?;
    Some(format!("{root}\necho \"ROOT ${{R:-0}}\"\necho \"NOW $(date +%s)\"\nps -e -o pid=,ppid=,etimes=,args= 2>/dev/null\nexit 0\n"))
}

fn parseSnapshot(text: &str) -> ProcSnapshot {
    let (mut now, mut root, mut procs) = (0u64, None, Vec::new());
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("ROOT ") {
            root = v.trim().parse::<u32>().ok().filter(|p| *p > 0);
        } else if let Some(v) = line.strip_prefix("NOW ") {
            now = v.trim().parse().unwrap_or(0);
        } else if let Some(p) = parseProc(line) {
            procs.push(p);
        }
    }
    ProcSnapshot { now, root, procs }
}

fn parseProc(line: &str) -> Option<ProcInfo> {
    let mut it = line.split_whitespace();
    let (pid, ppid, elapsed) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    let args: Vec<&str> = it.collect();
    Some(ProcInfo { pid, ppid, elapsed, args: args.join(" ") })
}

/// 取该终端的进程快照；窗格进程取不到（如 tmux 会话已不在）时 `root` 为空。
pub(crate) async fn snapshot(hub: &RemoteHub, term: &Terminal) -> Result<ProcSnapshot, RemoteError> {
    let script = snapshotScript(term).ok_or_else(|| RemoteError::bad("终端标识无效"))?;
    let out = runSh(hub, term.hostId(), &script, Duration::from_secs(8), 512 * 1024).await?;
    Ok(parseSnapshot(&out.stdoutText()))
}

fn baseName(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `agy` 的非交互子命令：在 shell 里运行这些命令时不把终端切到 `agy` TUI 适配器。
const agySubcommands: &[&str] = &[
    "acp", "agent", "agents", "changelog", "conversations", "help", "install", "mcp", "mic-serve", "models", "plugin", "plugins", "remote-control", "update", "usage",
];
/// `claude` 的非交互子命令：在终端或工具子进程里运行这些短命令时不误认作交互式 Claude Code TUI。
const claudeSubcommands: &[&str] = &[
    "auth", "config", "doctor", "help", "install", "mcp", "migrate-installer", "plugin", "plugins", "setup-token", "update", "upgrade",
];

/// 命令行是否是某个 CLI Agent：可执行文件名为 `claude` / `codex` / `agy`（含原生版本路径 `~/.local/share/claude/versions/...`），或由 `node` / `bun` 运行其脚本。
fn agentOf(args: &str) -> Option<Adapter> {
    let mut words = args.split_whitespace();
    let rawProgram = words.next()?;
    let program = baseName(rawProgram);
    let script = words.next().unwrap_or("");
    let isWrapper = matches!(program, "node" | "bun");
    let byName = |name: &str| program == name || (isWrapper && (baseName(script) == name || script.contains(&format!("/{name}/")) || script.contains(&format!("{name}-code/"))));
    if byName("claude")
        || (isWrapper && script.contains("claude-code/"))
        || rawProgram.contains("/claude/versions/")
        || rawProgram.contains("/claude-code/")
    {
        let mut rest: Vec<&str> = if isWrapper {
            words.collect()
        } else {
            std::iter::once(script).chain(words).filter(|w| !w.is_empty()).collect()
        };
        let first = rest.first().copied().unwrap_or("");
        let nonInteractive = claudeSubcommands.contains(&first)
            || rest
                .drain(..)
                .any(|w| matches!(w, "-p" | "--print" | "-h" | "--help" | "-v" | "--version") || w.starts_with("--print="));
        if !nonInteractive {
            return Some(Adapter::ClaudeCode);
        }
        return None;
    }
    if byName("codex") {
        return Some(Adapter::Codex);
    }
    if program == "agy" && !agySubcommands.contains(&script) {
        let nonInteractive = std::iter::once(script)
            .chain(words)
            .any(|w| matches!(w, "-p" | "--print" | "--prompt" | "-h" | "--help" | "--version") || w.starts_with("--print=") || w.starts_with("--prompt="));
        if !nonInteractive {
            return Some(Adapter::Agy);
        }
    }
    None
}

impl ProcSnapshot {
    /// `root` 的全部后代（含自身），按 BFS 由浅到深并附带层级深度。
    fn subtreeWithDepth(&self, root: u32) -> Vec<(usize, &ProcInfo)> {
        let mut out: Vec<(usize, &ProcInfo)> = self.procs.iter().filter(|p| p.pid == root).map(|p| (0, p)).collect();
        let mut at = 0;
        while at < out.len() && out.len() < 4096 {
            let (depth, pid) = (out[at].0, out[at].1.pid);
            out.extend(self.procs.iter().filter(|p| p.ppid == pid && p.pid != pid).map(|p| (depth + 1, p)));
            at += 1;
        }
        out
    }

    /// `root` 的全部后代（含自身），由浅到深。
    pub(crate) fn subtree(&self, root: u32) -> Vec<&ProcInfo> {
        self.subtreeWithDepth(root).into_iter().map(|(_, p)| p).collect()
    }

    /// 根进程下最外层（同层取最新启动）的交互式 CLI Agent 进程：避免工具子进程里的嵌套命令抢占主 TUI PID。
    pub(crate) fn findAgent(&self) -> Option<(Adapter, &ProcInfo)> {
        let root = self.root?;
        self.subtreeWithDepth(root)
            .into_iter()
            .filter_map(|(depth, p)| agentOf(&p.args).map(|a| (depth, a, p)))
            .min_by_key(|(depth, _, p)| (*depth, p.elapsed))
            .map(|(_, a, p)| (a, p))
    }

    /// 「在等什么」：优先列出 CLI Agent 进程的后代，否则列出根进程的后代（不含根与 Agent 本身）。
    pub(crate) fn waitingOn(&self) -> Vec<RemoteProcess> {
        let base = self.findAgent().map(|(_, p)| p.pid).or(self.root);
        let Some(base) = base else { return Vec::new() };
        self.subtree(base)
            .into_iter()
            .filter(|p| p.pid != base)
            .take(childrenMax)
            .map(|p| RemoteProcess { pid: p.pid, command: p.args.chars().take(argsShown).collect(), elapsedSecs: p.elapsed })
            .collect()
    }
}

/// 进程的当前工作目录；取不到返回 `None`。
pub(crate) async fn processCwd(hub: &RemoteHub, hostId: &str, pid: u32) -> Option<String> {
    let script = format!("readlink /proc/{pid}/cwd 2>/dev/null\nexit 0\n");
    let out = runSh(hub, hostId, &script, Duration::from_secs(8), 4096).await.ok()?;
    let cwd = out.stdoutText().trim().to_owned();
    (cwd.starts_with('/') && !cwd.contains('\n')).then_some(cwd)
}
