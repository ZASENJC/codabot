//! 远端侧扫描（设计 §6.5 第 3 步、§6.12）：一次往返列出整棵树、批量取摘要、按路径批量取状态与读取规则文件。
//! 全部经 `exec` 通道执行，**不用 SFTP 逐目录扫描**。依赖 GNU `find` / `xargs` / `sha256sum`（常见 Linux VPS 自带）。

use super::super::remoteExec::ExecOptions;
use super::super::remoteShell::shellQuote;
use super::super::syncApi::{GitHead, SyncFilter, SyncFilterMode};
use super::super::{RemoteError, RemoteHub};
use super::model::{Entry, EntryKind};
use super::rules::RuleSet;
use bytes::Bytes;
use std::collections::HashMap;
use std::time::Duration;

/// `find -printf` 的记录格式：类型、大小、修改时间、权限、硬链接数、链接目标、路径，均以 NUL 结尾。
const findFormat: &str = r"%y\0%s\0%T@\0%m\0%n\0%l\0%p\0";
const listTimeout: Duration = Duration::from_secs(180);
const outputMax: usize = 192 << 20;

pub(crate) struct RemoteScan {
    pub entries: HashMap<String, Entry>,
    pub rules: RuleSet,
    /// 被忽略的目录（用于 `inotifywait --exclude`）。
    pub ignoredDirs: Vec<String>,
    pub isGit: bool,
}

/// 在远端以 `/bin/sh -c` 执行脚本，标准输入可选；返回标准输出（退出码非零且无输出时报错）。
pub(crate) async fn runSh(hub: &RemoteHub, hostId: &str, script: &str, stdin: Option<Vec<u8>>, timeout: Duration) -> Result<Vec<u8>, RemoteError> {
    let options = ExecOptions { timeout, maxOutput: outputMax, stdin: stdin.map(Bytes::from) };
    let command = format!("/bin/sh -c {}", shellQuote(script));
    let output = hub.connections.exec(hostId, &command, options).await?;
    if output.exitStatus == Some(3) {
        return Err(RemoteError::new(404, Some("FILE_NOT_FOUND"), "远端目录不存在"));
    }
    Ok(output.stdout)
}

fn fields(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.split(|b| *b == 0)
}

fn text(field: &[u8]) -> Option<String> {
    std::str::from_utf8(field).ok().map(str::to_owned)
}

fn entryFrom(kind: &[u8], size: &[u8], mtime: &[u8], mode: &[u8], nlink: &[u8], link: &[u8]) -> Result<Entry, &'static str> {
    let num = |f: &[u8]| text(f).and_then(|s| s.parse::<u64>().ok());
    let mtimeMs = text(mtime).and_then(|s| s.parse::<f64>().ok()).map(|s| (s * 1000.0) as i64).unwrap_or(0);
    let modeBits = text(mode).and_then(|s| u32::from_str_radix(&s, 8).ok()).unwrap_or(0o644);
    match kind {
        b"f" => {
            if num(nlink).unwrap_or(1) > 1 {
                return Err("硬链接");
            }
            Ok(Entry { kind: EntryKind::File, size: num(size).unwrap_or(0), mtimeMs, mode: modeBits, linkTarget: None })
        }
        b"l" => {
            let target = text(link).ok_or("符号链接目标含非法字符")?;
            Ok(Entry { kind: EntryKind::Link, size: target.len() as u64, mtimeMs, mode: modeBits, linkTarget: Some(target) })
        }
        _ => Err("设备、管道等特殊文件"),
    }
}

/// 解析结果：条目、被跳过的条目及原因、已不存在的路径。
type Listing = (HashMap<String, Entry>, Vec<(String, &'static str)>, Vec<String>);

/// 解析 `find -printf` 的 NUL 分隔输出（`%p` 以 `./` 开头）；`X\0<path>\0` 记录表示该路径已不存在。
pub(crate) fn parseListing(data: &[u8]) -> Listing {
    let mut entries = HashMap::new();
    let mut skipped = Vec::new();
    let mut gone = Vec::new();
    let mut it = fields(data);
    while let Some(first) = it.next() {
        if first.is_empty() {
            continue;
        }
        if first == b"X" {
            if let Some(path) = it.next().and_then(text) {
                gone.push(path.trim_start_matches("./").to_owned());
            }
            continue;
        }
        let rest: Vec<&[u8]> = it.by_ref().take(6).collect();
        let [size, mtime, mode, nlink, link, path] = rest[..] else { break };
        let Some(path) = text(path) else {
            skipped.push(("?".to_owned(), "文件名含非法字符"));
            continue;
        };
        let rel = path.trim_start_matches("./").to_owned();
        if rel.is_empty() {
            continue;
        }
        match entryFrom(first, size, mtime, mode, nlink, link) {
            Ok(entry) => {
                entries.insert(rel, entry);
            }
            Err(reason) => skipped.push((rel, reason)),
        }
    }
    (entries, skipped, gone)
}

/// 远端目录是否存在、是否为 git 仓库根。
pub(crate) fn probeScript(root: &str) -> String {
    format!(
        "R={r}\nif [ ! -d \"$R\" ]; then echo missing; exit 0; fi\ncd -- \"$R\" || exit 3\nif [ -z \"$(ls -A 2>/dev/null | head -n 1)\" ]; then e=1; else e=0; fi\nif [ -e .git ]; then g=1; else g=0; fi\nn=0; if [ $g -eq 1 ]; then n=$(git status --porcelain -uall 2>/dev/null | wc -l); fi\necho \"ok $e $g $n $(uname -s) $(uname -m)\"\n",
        r = shellQuote(root)
    )
}

fn listScript(root: &str, useGit: bool) -> String {
    let prelude = format!("cd -- {} || exit 3\n", shellQuote(root));
    if useGit {
        format!(
            "{prelude}git -c core.excludesFile=/dev/null ls-files -z --cached --others --exclude-standard 2>/dev/null | sed -z 's|^|./|' | xargs -0 -r sh -c 'f=$1; shift; find \"$@\" -maxdepth 0 -printf \"$f\"' sh '{findFormat}' 2>/dev/null\nexit 0\n"
        )
    } else {
        format!("{prelude}find . \\( -name .git -o -path ./.coda -o -path ./.coda.json \\) -prune -o -not -type d -printf '{findFormat}' 2>/dev/null\nexit 0\n")
    }
}

fn nulList(paths: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for path in paths {
        out.extend_from_slice(b"./");
        out.extend_from_slice(path.as_bytes());
        out.push(0);
    }
    out
}

/// 完整列出远端树：gitignore 模式且远端为 git 仓库根时用 `git ls-files` 剪枝，否则 `find`；
/// 随后取回各级 `.gitignore` 构造规则集，并以本机同一套判定函数二次过滤（两端规则对称）。
pub(crate) async fn scanRemote(hub: &RemoteHub, hostId: &str, root: &str, filter: &SyncFilter) -> Result<RemoteScan, RemoteError> {
    if let Some(scan) = super::super::helper::scanViaHelper(hub, hostId, root, filter).await {
        return Ok(scan);
    }
    let probe = String::from_utf8_lossy(&runSh(hub, hostId, &probeScript(root), None, Duration::from_secs(30)).await?).into_owned();
    if probe.trim() == "missing" {
        return Err(RemoteError::new(404, Some("FILE_NOT_FOUND"), "远端目录不存在"));
    }
    let isGit = probe.split_whitespace().nth(2) == Some("1");
    let gitMode = filter.mode == SyncFilterMode::Gitignore;
    let raw = runSh(hub, hostId, &listScript(root, gitMode && isGit), None, listTimeout).await?;
    let (all, _, _) = parseListing(&raw);
    let (gitignores, info, ignoredDirs) = if gitMode { fetchRules(hub, hostId, root, &all, isGit).await? } else { (Vec::new(), None, Vec::new()) };
    let mut rules = RuleSet::new(filter, gitignores, None);
    if let Some(info) = info {
        rules.setInfo(&info);
    }
    let mut entries = HashMap::new();
    for (rel, entry) in all {
        if rules.allowed(&rel, false) {
            if entry.kind == EntryKind::Link && !entry.linkTarget.as_deref().is_some_and(|t| super::names::linkTargetInside(&rel, t)) {
                continue;
            } else {
                entries.insert(rel, entry);
            }
        }
    }
    Ok(RemoteScan { entries, rules, ignoredDirs, isGit })
}

type RuleFiles = (Vec<(String, String)>, Option<String>, Vec<String>);

/// 取回规则文件内容与被忽略目录。
pub(crate) async fn fetchRules(hub: &RemoteHub, hostId: &str, root: &str, listing: &HashMap<String, Entry>, git: bool) -> Result<RuleFiles, RemoteError> {
    let paths: Vec<String> = listing.keys().filter(|p| p.rsplit('/').next() == Some(".gitignore")).cloned().collect();
    let mut script = format!("cd -- {} || exit 3\n", shellQuote(root));
    if !paths.is_empty() {
        script.push_str("xargs -0 -r sh -c 'for f; do printf \"G\\0%s\\0%s\\0\" \"$f\" \"$(wc -c < \"$f\")\"; cat \"$f\"; printf \"\\0\"; done' sh\n");
    }
    if git {
        script.push_str("git -c core.excludesFile=/dev/null ls-files -z --others --ignored --exclude-standard --directory 2>/dev/null | xargs -0 -r sh -c 'for d; do case \"$d\" in */) printf \"D\\0%s\\0\" \"$d\";; esac; done' sh\n");
    }
    script.push_str("[ -f .git/info/exclude ] && { printf 'G\\0.git/info/exclude\\0%s\\0' \"$(wc -c < .git/info/exclude)\"; cat .git/info/exclude; printf '\\0'; }\nexit 0\n");
    let out = runSh(hub, hostId, &script, Some(nulList(&paths)), Duration::from_secs(60)).await?;
    Ok(parseRules(&out))
}

fn parseRules(data: &[u8]) -> RuleFiles {
    let mut gitignores = Vec::new();
    let mut info = None;
    let mut dirs = Vec::new();
    let mut pos = 0usize;
    let nextField = |pos: &mut usize| -> Option<&[u8]> {
        let rest = data.get(*pos..)?;
        let end = rest.iter().position(|b| *b == 0)?;
        *pos += end + 1;
        Some(&rest[..end])
    };
    while pos < data.len() {
        let Some(tag) = nextField(&mut pos) else { break };
        match tag {
            b"D" => {
                if let Some(d) = nextField(&mut pos).and_then(text) {
                    dirs.push(d.trim_start_matches("./").to_owned());
                }
            }
            b"G" => {
                let (Some(path), Some(len)) = (nextField(&mut pos).and_then(text), nextField(&mut pos).and_then(text).and_then(|l| l.trim().parse::<usize>().ok())) else { break };
                let Some(body) = data.get(pos..pos + len) else { break };
                pos += len + 1;
                let content = String::from_utf8_lossy(body).into_owned();
                let rel = path.trim_start_matches("./");
                if rel == ".git/info/exclude" {
                    info = Some(content);
                } else {
                    let dir = rel.strip_suffix(".gitignore").unwrap_or("").trim_end_matches('/').to_owned();
                    gitignores.push((dir, content));
                }
            }
            _ => {}
        }
    }
    (gitignores, info, dirs)
}

/// 按路径批量取状态（目录会递归展开）；返回（存在的条目，已不存在的路径）。
pub(crate) async fn statPaths(hub: &RemoteHub, hostId: &str, root: &str, paths: &[String]) -> Result<(HashMap<String, Entry>, Vec<String>, Vec<(String, &'static str)>), RemoteError> {
    if let Some((entries, gone)) = super::super::helper::statViaHelper(hub, hostId, root, paths).await {
        return Ok((entries, gone, Vec::new()));
    }
    let script = format!(
        "cd -- {} || exit 3\nxargs -0 -r sh -c 'for p; do if [ -e \"$p\" ] || [ -L \"$p\" ]; then find \"$p\" -name .git -prune -o -not -type d -printf \"{}\"; else printf \"X\\0%s\\0\" \"$p\"; fi; done' sh\nexit 0\n",
        shellQuote(root),
        findFormat
    );
    let out = runSh(hub, hostId, &script, Some(nulList(paths)), Duration::from_secs(120)).await?;
    let (entries, skipped, gone) = parseListing(&out);
    Ok((entries, gone, skipped))
}

/// 批量取远端文件摘要；符号链接按目标文本在本地推算，不在此处理。
pub(crate) async fn hashPaths(hub: &RemoteHub, hostId: &str, root: &str, paths: &[String]) -> Result<HashMap<String, String>, RemoteError> {
    if let Some(hashes) = super::super::helper::hashViaHelper(hub, hostId, root, paths).await {
        return Ok(hashes);
    }
    let mut out = HashMap::new();
    for chunk in paths.chunks(800) {
        let script = format!("cd -- {} || exit 3\nxargs -0 -r sha256sum -z -- 2>/dev/null\nexit 0\n", shellQuote(root));
        let raw = runSh(hub, hostId, &script, Some(nulList(chunk)), Duration::from_secs(300)).await?;
        for record in fields(&raw) {
            let Some(line) = text(record) else { continue };
            // `sha256sum -z` 每条为「64 位十六进制 + 空格 + 空格或 * + 原样文件名」；只切掉这两个分隔字节，
            // 文件名自身开头的空格或 * 要保留。
            let bytes = line.as_bytes();
            if bytes.len() > 66 && bytes[..64].iter().all(u8::is_ascii_hexdigit) && bytes[64] == b' ' && matches!(bytes[65], b' ' | b'*') {
                let name = &line[66..];
                out.insert(name.strip_prefix("./").unwrap_or(name).to_owned(), line[..64].to_owned());
            }
        }
    }
    Ok(out)
}

/// 远端 `HEAD`：提交与分支名；非 git 目录返回 `None`。
pub(crate) async fn remoteHead(hub: &RemoteHub, hostId: &str, root: &str) -> Option<GitHead> {
    let script = format!("cd -- {} 2>/dev/null || exit 0\n[ -e .git ] || exit 0\ngit rev-parse HEAD 2>/dev/null\ngit symbolic-ref -q --short HEAD 2>/dev/null\nexit 0\n", shellQuote(root));
    let out = runSh(hub, hostId, &script, None, Duration::from_secs(20)).await.ok()?;
    let text = String::from_utf8_lossy(&out).into_owned();
    let mut lines = text.lines();
    let commit = lines.next()?.trim().to_owned();
    (commit.len() >= 7).then(|| GitHead { commit, branch: lines.next().map(|b| b.trim().to_owned()).filter(|b| !b.is_empty()) })
}
