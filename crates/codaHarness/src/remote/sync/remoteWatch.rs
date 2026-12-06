//! 远端改动检测（设计 §6.5 第 3 步）：按可用性依次选用 `inotifywait -m -r` → `git status --porcelain=v2` → `find -newer 标记文件`。
//! 不向 VPS 安装常驻进程；`inotifywait` 以流式 `exec` 运行，通道关闭即退出。

use super::super::execStream::{StreamClass, StreamItem};
use super::super::remoteShell::{cacheRootExpr, shellQuote};
use super::super::{RemoteError, RemoteHub};
use super::model::Entry;
use super::remoteScan::{parseListing, runSh};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// 远端工具可用性（每个连接代次探测一次）。
#[derive(Clone, Debug, Default)]
pub(crate) struct Tools {
    pub tar: bool,
    pub zstd: bool,
    pub gzip: bool,
    pub inotify: bool,
    pub git: bool,
    /// `fs.inotify.max_user_watches`，读不到为 0。
    pub maxWatches: u64,
}

pub(crate) async fn probeTools(hub: &RemoteHub, hostId: &str) -> Result<Tools, RemoteError> {
    let script = "for t in tar zstd gzip inotifywait git; do command -v $t >/dev/null 2>&1 && echo \"has $t\"; done\necho \"watches $(cat /proc/sys/fs/inotify/max_user_watches 2>/dev/null)\"\nexit 0\n";
    let out = String::from_utf8_lossy(&runSh(hub, hostId, script, None, Duration::from_secs(20)).await?).into_owned();
    let has = |name: &str| out.lines().any(|l| l.trim() == format!("has {name}"));
    let maxWatches = out.lines().find_map(|l| l.strip_prefix("watches ")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    Ok(Tools { tar: has("tar"), zstd: has("zstd"), gzip: has("gzip"), inotify: has("inotifywait"), git: has("git"), maxWatches })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WatchMode {
    Inotify,
    GitStatus,
    FindNewer,
    /// 可选远端助手的 inotify 监听（H2b）。
    Helper,
}

/// 选择检测方式；`dirs` 为当前被同步的目录数（估算需要的监听数，留 20% 余量）。
pub(crate) fn chooseMode(tools: &Tools, isGit: bool, dirs: usize, forced: Option<WatchMode>) -> WatchMode {
    if let Some(mode) = forced {
        return mode;
    }
    if tools.inotify && (tools.maxWatches == 0 || tools.maxWatches as usize > dirs * 12 / 10 + 64) {
        WatchMode::Inotify
    } else if tools.git && isGit {
        WatchMode::GitStatus
    } else {
        WatchMode::FindNewer
    }
}

/// 监听端发给引擎的消息。
pub(crate) enum WatchMsg {
    Paths(Vec<String>),
    /// 监听进程结束（需回退或重连）。
    Ended,
}

/// 运行中的 `inotifywait` 监听；丢弃即取消。
pub(crate) struct InotifyWatch {
    pub rx: mpsc::UnboundedReceiver<WatchMsg>,
    task: JoinHandle<()>,
}

impl Drop for InotifyWatch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// `inotifywait` 在无事件时不会写输出，通道关闭后也不会自行退出，会一直占着远端会话名额。
/// 所以放到后台，前台 `cat` 等标准输入关闭（通道关闭或 EOF）后由 EXIT 陷阱杀掉监听与看门狗；
/// 看门狗每秒确认监听仍在，监听自己退出时让外层 shell 随之结束，调用方才能看到 `Exit`。
fn inotifyBody(excludeRegex: &str) -> String {
    format!(
        "inotifywait -m -r -q --format '%w%f' -e modify,create,delete,move,close_write,attrib --exclude {} . &\nP=$!\n(while kill -0 $P 2>/dev/null; do sleep 1; done; kill $$ 2>/dev/null) >/dev/null 2>&1 </dev/null &\nW=$!\ntrap 'kill $P $W 2>/dev/null' EXIT\ncat >/dev/null 2>&1\n",
        shellQuote(excludeRegex)
    )
}

pub(crate) async fn startInotify(hub: &RemoteHub, hostId: &str, root: &str, excludeRegex: &str) -> Result<InotifyWatch, RemoteError> {
    let script = format!(
        "cd -- {} || exit 3\n{}\n",
        shellQuote(root),
        inotifyBody(excludeRegex)
    );
    let mut stream = hub.connections.openStream(hostId, &script, StreamClass::Watch, Duration::from_millis(1)).await?;
    let (tx, rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        let mut pending = Vec::<u8>::new();
        while let Some(item) = stream.items.recv().await {
            match item {
                StreamItem::Stdout(bytes) => {
                    pending.extend_from_slice(&bytes);
                    let mut paths = Vec::new();
                    while let Some(pos) = pending.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = pending.drain(..=pos).collect();
                        if let Ok(text) = std::str::from_utf8(&line[..line.len() - 1]) {
                            paths.push(text.trim_start_matches("./").to_owned());
                        }
                    }
                    if !paths.is_empty() && tx.send(WatchMsg::Paths(paths)).is_err() {
                        return;
                    }
                }
                StreamItem::Stderr => {}
                StreamItem::Exit(_) => break,
            }
        }
        let _ = tx.send(WatchMsg::Ended);
    });
    Ok(InotifyWatch { rx, task })
}

/// 解析 `git status --porcelain=v2 -z --untracked-files=all` 的路径集合。
pub(crate) fn parseStatusPaths(data: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut fields = data.split(|b| *b == 0).filter(|f| !f.is_empty());
    while let Some(field) = fields.next() {
        let text = String::from_utf8_lossy(field);
        let path = match text.chars().next() {
            Some('1') => text.splitn(9, ' ').nth(8).map(str::to_owned),
            Some('2') => {
                let new = text.splitn(10, ' ').nth(9).map(str::to_owned);
                if let Some(orig) = fields.next() {
                    out.push(String::from_utf8_lossy(orig).into_owned());
                }
                new
            }
            Some('u') => text.splitn(11, ' ').nth(10).map(str::to_owned),
            Some('?') => text.get(2..).map(str::to_owned),
            _ => None,
        };
        out.extend(path);
    }
    out
}

/// 回退一：工作区改动路径（利用 git 索引缓存，一次往返）。
pub(crate) async fn gitDirtyPaths(hub: &RemoteHub, hostId: &str, root: &str) -> Result<Vec<String>, RemoteError> {
    let script = format!("cd -- {} || exit 3\ngit -c core.excludesFile=/dev/null status --porcelain=v2 -z --untracked-files=all 2>/dev/null\nexit 0\n", shellQuote(root));
    Ok(parseStatusPaths(&runSh(hub, hostId, &script, None, Duration::from_secs(60)).await?))
}

/// 回退二：`find -newer 标记文件`；首次（无标记）只建立标记并返回 `None`，由调用方做一次完整对账。
pub(crate) async fn findNewer(hub: &RemoteHub, hostId: &str, root: &str, bindingId: &str) -> Result<Option<HashMap<String, Entry>>, RemoteError> {
    let marker = format!("\"{cacheRootExpr}/sync/{bindingId}.marker\"");
    let script = format!(
        "M={marker}\nmkdir -p \"$(dirname \"$M\")\"\ncd -- {root} || exit 3\nif [ ! -f \"$M\" ]; then touch \"$M\"; echo init; exit 0; fi\ntouch \"$M.new\"\nfind . -name .git -prune -o -newer \"$M\" -not -type d -printf '%y\\0%s\\0%T@\\0%m\\0%n\\0%l\\0%p\\0' 2>/dev/null\nmv -f \"$M.new\" \"$M\"\nexit 0\n",
        root = shellQuote(root)
    );
    let out = runSh(hub, hostId, &script, None, Duration::from_secs(60)).await?;
    if out.starts_with(b"init") {
        return Ok(None);
    }
    Ok(Some(parseListing(&out).0))
}
