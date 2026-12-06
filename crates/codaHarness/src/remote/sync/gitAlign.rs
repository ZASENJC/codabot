//! 按 git 对齐的首次初始化（设计 §3.2、`H-D23`）：远端同步目录是 git 工作树时不再让主人三选一。
//! 对两端内容不同的每个路径，用 git 判断哪一端较新，把判断写成基准记录，交给常规三方对账去拉取、保留或登记冲突：
//! - 本机文件相对本机 `HEAD` 没改（本机不是 git 仓库时看文件本身），且这份内容在远端仓库该路径的历史里出现过：
//!   本机是旧版本，更新为远端版本；远端已删除的，删除本机文件（先进回收目录）。
//! - 本机相对 `HEAD` 改过、远端仍是本机 `HEAD` 的版本：只有本机改了，保留本机版本并列入「待推回」。
//! - 两端相对本机 `HEAD` 都改了：以 `HEAD` 版本为基准先尝试三方自动合并，合并不了进入冲突。
//! - 判断不了的（远端历史里没有、本机也说明不了）照双向合并：只在一端的补齐（本机独有的进「待推回」），内容不同的进入冲突。
//!
//!
//! 同一对目录留有旧绑定的同步记录（`record.rs`）时先按记录判断，远端不是 git 工作树也能对齐：本机文件仍是上次两端一致时的内容，
//! 本机没改过，按上面「本机是旧版本」处理；远端仍是那份内容，只有本机改了，留在「待推回」。记录说明不了的再按 git 判断。
//!
//! 首次对齐不改动远端：本机删掉、远端没动的已跟踪文件从远端恢复，本机的改动都留在「待推回」等主人确认。

use super::super::remoteShell::shellQuote;
use super::super::syncApi::{GitHead, SyncGitAlign, SyncGitAlignSamples};
use super::super::{RemoteError, RemoteHub};
use super::base::{BaseStore, mergeMax};
use super::db::FileRow;
use super::gitLocal::{self, TreeItem};
use super::localScan::{hashEntry, scanLocal, sha256Bytes};
use super::model::{Entry, EntryKind};
use super::preflight::{Compared, compareSides};
use super::record::{self, SyncRecord};
use super::remoteScan::{hashPaths, runSh, scanRemote};
use super::runtime::Runtime;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// 记录里「这一端的状态未知」：下一轮对账必然视为有变化（真实修改时间不会是负数）。
const unknown: i64 = -1;
/// 查远端历史的路径上限；超出的按「判断不了」处理。
const historyMax: usize = 5000;
/// 读本机 `HEAD` 版本内容（算摘要、做合并基准）的单文件上限。
const blobMax: u64 = 64 << 20;
/// 每类样本条数。
const sampleMax: usize = 6;

/// 本机 git 的事实（同步根须是 git 工作树的根目录）。
pub(crate) struct LocalGit {
    pub head: GitHead,
    pub tree: HashMap<String, TreeItem>,
    /// 工作区相对 `HEAD` 改过（含删除）的已跟踪路径。
    pub changed: HashSet<String>,
}

pub(crate) fn localGit(root: &Path) -> Option<LocalGit> {
    let head = gitLocal::localHead(root)?;
    if gitLocal::worktreeRoot(root) != Some(true) {
        return None;
    }
    let tree = gitLocal::lsTree(root, &head.commit)?;
    let changed = gitLocal::changedSince(root, &head.commit)?;
    Some(LocalGit { head, tree, changed })
}

/// 远端仓库的事实。
#[derive(Default)]
pub(crate) struct RemoteGit {
    pub head: Option<GitHead>,
    /// 本机 `HEAD` 在远端仓库里：`Some(true)` 是远端 `HEAD` 的祖先（本机落后或相同），`Some(false)` 不是；远端没有为 `None`。
    pub localHeadAncestor: Option<bool>,
    /// 远端认得本机的某个提交（两端同源）。
    pub related: bool,
    /// 路径 → 远端历史里该路径出现过的对象名。
    pub history: HashMap<String, HashSet<String>>,
}

fn isHex(s: &str) -> bool {
    s.len() >= 7 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// 解析 `git log --raw -z --no-abbrev`：`:<模式> <模式> <旧对象> <新对象> <状态>\0<路径>\0`。
pub(crate) fn parseRawLog(raw: &[u8], into: &mut HashMap<String, HashSet<String>>) {
    let mut tokens = raw.split(|b| *b == 0);
    while let Some(token) = tokens.next() {
        let token = token.trim_ascii_start();
        let Some(header) = token.strip_prefix(b":") else { continue };
        let Some(path) = tokens.next().and_then(|p| std::str::from_utf8(p).ok()).filter(|p| !p.is_empty()) else { break };
        let header = String::from_utf8_lossy(header);
        let fields: Vec<&str> = header.split(' ').collect();
        let set = into.entry(path.to_owned()).or_default();
        for oid in fields.iter().skip(2).take(2) {
            if isHex(oid) && !oid.bytes().all(|b| b == b'0') {
                set.insert((*oid).to_owned());
            }
        }
    }
}

/// 在远端查：`HEAD`、本机提交是否在远端（同源、本机是否落后），以及 `paths` 各自出现过的版本。远端不是 git 工作树为 `None`。
pub(crate) async fn remoteGit(hub: &RemoteHub, hostId: &str, root: &str, localHead: Option<&str>, candidates: &[String], paths: &[String]) -> Result<Option<RemoteGit>, RemoteError> {
    let check: String = candidates.iter().filter(|c| isHex(c)).map(|c| format!("git cat-file -e {c}^{{commit}} 2>/dev/null && printf 'K\\t%s\\n' {c}\n")).collect();
    let ancestor = localHead
        .filter(|c| isHex(c))
        .map(|c| format!("if git cat-file -e {c}^{{commit}} 2>/dev/null; then if git merge-base --is-ancestor {c} HEAD 2>/dev/null; then echo A; else echo N; fi; fi\n"))
        .unwrap_or_default();
    let script = format!(
        "cd -- {} || exit 3\n[ -e .git ] || {{ cat >/dev/null; exit 0; }}\nprintf 'G\\t%s\\t%s\\n' \"$(git rev-parse -q --verify HEAD 2>/dev/null)\" \"$(git symbolic-ref -q --short HEAD 2>/dev/null)\"\n{check}{ancestor}echo P\nxargs -0 -r git --literal-pathspecs log --format= --raw --no-abbrev --no-renames --full-history -z HEAD -- 2>/dev/null | head -c 100663296\nexit 0\n",
        shellQuote(root)
    );
    let stdin: Vec<u8> = paths.iter().take(historyMax).flat_map(|p| p.bytes().chain(std::iter::once(0))).collect();
    let raw = runSh(hub, hostId, &script, Some(stdin), Duration::from_secs(180)).await?;
    let Some(split) = raw.windows(3).position(|w| w == b"\nP\n").map(|i| i + 1).or_else(|| raw.starts_with(b"P\n").then_some(0)) else {
        return Ok(None);
    };
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut out = RemoteGit::default();
    let mut isGit = false;
    for line in head.lines() {
        let mut parts = line.split('\t');
        match parts.next() {
            Some("G") => {
                isGit = true;
                let commit = parts.next().unwrap_or("").trim();
                let branch = parts.next().map(str::trim).filter(|b| !b.is_empty());
                out.head = isHex(commit).then(|| GitHead { commit: commit.to_owned(), branch: branch.map(str::to_owned) });
            }
            Some("K") => out.related = true,
            Some("A") => out.localHeadAncestor = Some(true),
            Some("N") => out.localHeadAncestor = Some(false),
            _ => {}
        }
    }
    if !isGit {
        return Ok(None);
    }
    parseRawLog(&raw[split + 2..], &mut out.history);
    Ok(Some(out))
}

/// 一条路径的判定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// 本机是旧版本：远端有就更新，远端已删除就删除本机。
    Stale,
    /// 只有本机改了：以远端当前版本（摘要）为基准，本机改动进「待推回」。
    Keep { baseSha: String },
    /// 两端相对本机 `HEAD` 都改了：以 `HEAD` 版本为基准（三方合并或冲突）。
    Both { baseOid: String },
    /// 判断不了：交给常规对账（只在远端的拉取、只在本机的进「待推回」、内容不同的进入冲突）。
    Default,
}

/// 判定所需的输入（全部已算好，判定本身不做 IO）。
pub(crate) struct Facts<'a> {
    pub local: &'a HashMap<String, Entry>,
    pub remote: &'a HashMap<String, Entry>,
    pub git: Option<&'a LocalGit>,
    pub history: &'a HashMap<String, HashSet<String>>,
    /// 本机不是 git 仓库时，本机文件内容的对象名。
    pub localOids: &'a HashMap<String, String>,
    pub remoteSha: &'a HashMap<String, String>,
    /// 本机 `HEAD` 版本的摘要（按对象名）。
    pub blobSha: &'a HashMap<String, String>,
    /// 旧绑定留存的同步记录：路径 → 最后一次两端一致时的摘要。
    pub record: Option<&'a HashMap<String, String>>,
    /// 有记录的路径上本机内容的摘要。
    pub localSha: &'a HashMap<String, String>,
}

/// 按同步记录判定；记录说明不了时为 `None`（再按 git 判定）。
pub(crate) fn recordVerdict(f: &Facts<'_>, rel: &str) -> Option<Verdict> {
    let sha = f.record?.get(rel)?;
    let (l, r) = (f.local.get(rel), f.remote.get(rel));
    l?;
    if f.localSha.get(rel) == Some(sha) {
        return Some(Verdict::Stale);
    }
    (r.is_some() && f.remoteSha.get(rel) == Some(sha)).then(|| Verdict::Keep { baseSha: sha.clone() })
}

pub(crate) fn verdict(f: &Facts<'_>, rel: &str) -> Verdict {
    let (l, r) = (f.local.get(rel), f.remote.get(rel));
    let seen = |oid: &str| f.history.get(rel).is_some_and(|set| set.contains(oid));
    let Some(git) = f.git else {
        return match (l, f.localOids.get(rel)) {
            (Some(_), Some(oid)) if seen(oid) => Verdict::Stale,
            _ => Verdict::Default,
        };
    };
    let base = git.tree.get(rel);
    let changed = match (l, base) {
        (Some(_), None) | (None, Some(_)) => true,
        (None, None) => false,
        (Some(_), Some(_)) => git.changed.contains(rel),
    };
    if !changed {
        return match (l, base) {
            (Some(_), Some(b)) if seen(&b.oid) => Verdict::Stale,
            _ => Verdict::Default,
        };
    }
    // 本机相对 HEAD 改过：远端还是 HEAD 的版本就只有本机改了；远端也变了就是两端都改了
    let (Some(_), Some(b)) = (l, base) else { return Verdict::Default };
    let Some(bSha) = f.blobSha.get(&b.oid) else { return Verdict::Default };
    match r {
        Some(_) if f.remoteSha.get(rel) == Some(bSha) => Verdict::Keep { baseSha: bSha.clone() },
        _ => Verdict::Both { baseOid: b.oid.clone() },
    }
}

/// 对齐计划：写入状态库的基准记录、供合并的基准内容与预计结果。
pub(crate) struct AlignPlan {
    pub seeds: Vec<FileRow>,
    pub bases: Vec<Vec<u8>>,
    /// 两端一致、要留存基准内容的文件（相对路径、摘要）。
    pub captures: Vec<(String, String)>,
    pub summary: SyncGitAlign,
    /// 对齐后本机 git 跟到远端提交。
    pub follow: bool,
    pub localHead: Option<GitHead>,
}

fn stamp(row: &mut FileRow, side: Option<&Entry>, local: bool) {
    let (mtime, size) = side.map_or((unknown, unknown), |e| (e.mtimeMs, e.size as i64));
    if local {
        (row.localMtime, row.localSize) = (Some(mtime), Some(size));
    } else {
        (row.remoteMtime, row.remoteSize) = (Some(mtime), Some(size));
    }
}

fn rowFrom(rel: &str, entry: &Entry, sha: String) -> FileRow {
    let mut row = FileRow::new(rel, entry.kind.text());
    row.baseSha = Some(sha);
    (row.size, row.mode, row.linkTarget) = (entry.size as i64, entry.mode as i64, entry.linkTarget.clone());
    row.origin = "both".to_owned();
    row
}

fn sample(list: &mut Vec<String>, rel: &str) {
    if list.len() < sampleMax {
        list.push(rel.to_owned());
    }
}

/// 链接条目的摘要与对账一致：`link:<目标>`。
fn entrySha(root: &Path, rel: &str, entry: &Entry, known: Option<&String>) -> Option<String> {
    known.cloned().or_else(|| hashEntry(root, rel, entry))
}

/// 把判定变成计划。`compared` 为两端比对结果，`localRoot` 用于补算本机摘要。
pub(crate) fn build(f: &Facts<'_>, compared: &Compared, localRoot: &Path, remoteHead: Option<GitHead>, follow: bool, localAhead: bool, blobs: &HashMap<String, Vec<u8>>) -> AlignPlan {
    let mut summary = SyncGitAlign { localHead: f.git.map(|g| g.head.clone()), remoteHead, follow, localAhead, same: compared.same.len() as u32, ..SyncGitAlign::default() };
    let mut samples = SyncGitAlignSamples::default();
    let mut seeds = Vec::new();
    let mut bases = Vec::new();
    let mut captures = Vec::new();
    for (rel, sha) in &compared.same {
        if let (Some(l), Some(r)) = (f.local.get(rel), f.remote.get(rel)) {
            let mut row = rowFrom(rel, r, sha.clone());
            stamp(&mut row, Some(l), true);
            stamp(&mut row, Some(r), false);
            if r.kind == EntryKind::File && r.size <= mergeMax {
                captures.push((rel.clone(), sha.clone()));
            }
            seeds.push(row);
        }
    }
    for rel in compared.differing.iter().chain(&compared.onlyLocal).chain(&compared.onlyRemote) {
        let (l, r) = (f.local.get(rel), f.remote.get(rel));
        let decided = match recordVerdict(f, rel) {
            Some(v) => {
                summary.byRecord += 1;
                v
            }
            None => verdict(f, rel),
        };
        match decided {
            Verdict::Stale => {
                let Some(l) = l else { continue };
                let Some(sha) = entrySha(localRoot, rel, l, f.localSha.get(rel).or(compared.localSha.get(rel))) else { continue };
                let mut row = rowFrom(rel, l, sha);
                stamp(&mut row, Some(l), true);
                stamp(&mut row, None, false);
                seeds.push(row);
                if r.is_some() {
                    summary.pull += 1;
                    sample(&mut samples.pull, rel);
                } else {
                    summary.delete += 1;
                    sample(&mut samples.delete, rel);
                }
            }
            Verdict::Keep { baseSha } => {
                let Some(r) = r else { continue };
                let mut row = rowFrom(rel, r, baseSha);
                stamp(&mut row, None, true);
                stamp(&mut row, Some(r), false);
                seeds.push(row);
                summary.keep += 1;
                sample(&mut samples.keep, rel);
            }
            Verdict::Both { baseOid } => {
                let (Some(sha), Some(item)) = (f.blobSha.get(&baseOid), f.git.and_then(|g| g.tree.get(rel))) else { continue };
                let content = blobs.get(&baseOid);
                let mut row = FileRow::new(rel, if item.isLink() { "link" } else { "file" });
                row.baseSha = Some(sha.clone());
                row.size = content.map_or(0, |c| c.len() as i64);
                row.mode = if item.mode == 0o100755 { 0o755 } else { 0o644 };
                row.linkTarget = item.isLink().then(|| content.map(|c| String::from_utf8_lossy(c).into_owned())).flatten();
                row.origin = "both".to_owned();
                stamp(&mut row, None, true);
                stamp(&mut row, None, false);
                seeds.push(row);
                if let Some(c) = content.filter(|_| !item.isLink()) {
                    bases.push(c.clone());
                }
                summary.conflict += 1;
                sample(&mut samples.conflict, rel);
            }
            Verdict::Default => match (l, r) {
                (Some(_), Some(_)) => {
                    summary.conflict += 1;
                    sample(&mut samples.conflict, rel);
                }
                (Some(_), None) => {
                    summary.keep += 1;
                    sample(&mut samples.keep, rel);
                }
                _ => {
                    summary.pull += 1;
                    sample(&mut samples.pull, rel);
                }
            },
        }
    }
    summary.samples = samples;
    AlignPlan { seeds, bases, captures, summary, follow, localHead: f.git.map(|g| g.head.clone()) }
}

/// 判定两端：既没有同步记录、远端又不是 git 工作树（或本机是与远端不同源的 git 仓库）时为 `None`（回到三选一）。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn analyze(
    hub: &RemoteHub,
    hostId: &str,
    remotePath: &str,
    localRoot: &Path,
    local: &HashMap<String, Entry>,
    remote: &HashMap<String, Entry>,
    compared: &Compared,
    syncRecord: Option<&SyncRecord>,
) -> Result<Option<AlignPlan>, RemoteError> {
    let syncRecord = syncRecord.filter(|r| !r.files.is_empty());
    let root = localRoot.to_path_buf();
    let (git, tips) = tokio::task::spawn_blocking(move || {
        let git = localGit(&root);
        let tips = if git.is_some() { gitLocal::refTips(&root, 16) } else { Vec::new() };
        (git, tips)
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "本机 git 查询异常"))?;
    let localHead = git.as_ref().map(|g| g.head.commit.clone());
    let candidates = uniqueCommits(localHead.iter().cloned().chain(tips.into_iter().map(|(_, oid)| oid)));
    // 只有本机有内容的路径才需要远端历史（只在远端的一律拉取）
    let mut paths: Vec<String> = compared.differing.iter().chain(&compared.onlyLocal).cloned().collect();
    paths.sort();
    let remoteFacts = remoteGit(hub, hostId, remotePath, localHead.as_deref(), &candidates, &paths).await?;
    // git 判定只在远端是 git 工作树、且本机不是 git 仓库或与远端同源时可用
    let gitUsable = remoteFacts.as_ref().is_some_and(|r| git.is_none() || r.related);
    if !gitUsable && syncRecord.is_none() {
        return Ok(None);
    }
    let remoteFacts = remoteFacts.filter(|_| gitUsable).unwrap_or_default();
    let git = git.filter(|_| gitUsable);

    // 本机不是 git 仓库：按文件内容算对象名，与远端历史比
    let (root, list) = (localRoot.to_path_buf(), paths.clone());
    let localOids = if git.is_none() && gitUsable { tokio::task::spawn_blocking(move || gitLocal::hashObjects(&root, &list)).await.unwrap_or_default() } else { HashMap::new() };

    // 有记录的路径：补算本机摘要（与记录比，看本机是否改过）
    let recordFiles = syncRecord.map(|r| &r.files);
    let mut localSha = HashMap::new();
    if let Some(files) = recordFiles {
        let want: Vec<(String, Entry)> = paths.iter().filter(|p| files.contains_key(*p)).filter_map(|p| local.get(p).map(|e| (p.clone(), e.clone()))).collect();
        let (root, known) = (localRoot.to_path_buf(), compared.localSha.clone());
        localSha = tokio::task::spawn_blocking(move || want.into_iter().filter_map(|(rel, e)| known.get(&rel).cloned().or_else(|| hashEntry(&root, &rel, &e)).map(|sha| (rel, sha))).collect()).await.unwrap_or_default();
    }

    // 本机改过的已跟踪文件：读出 HEAD 版本，算摘要（与远端比）并留作合并基准
    let mut blobs = HashMap::new();
    let mut blobSha = HashMap::new();
    if let Some(g) = &git {
        let wanted: HashMap<String, bool> = paths.iter().filter(|p| g.changed.contains(*p) && local.contains_key(*p)).filter_map(|p| g.tree.get(p).map(|t| (t.oid.clone(), t.isLink()))).collect();
        let (root, oids) = (localRoot.to_path_buf(), wanted.keys().cloned().collect::<Vec<_>>());
        blobs = tokio::task::spawn_blocking(move || gitLocal::catBlobs(&root, &oids, blobMax)).await.unwrap_or_default();
        for (oid, content) in &blobs {
            let isLink = wanted.get(oid).copied().unwrap_or(false);
            blobSha.insert(oid.clone(), if isLink { sha256Bytes(format!("link:{}", String::from_utf8_lossy(content)).as_bytes()) } else { sha256Bytes(content) });
        }
    }
    // 远端摘要：同大小的预检时已算；补算大小不同、但可能仍是基准版本的——与本机 HEAD 版本同大小的（看远端是否仍是 HEAD 版本），
    // 以及有记录、本机已改过的（看远端是否仍是记录里的版本）
    let mut remoteSha = compared.remoteSha.clone();
    for rel in &compared.differing {
        if let Some(e) = remote.get(rel).filter(|e| e.kind == EntryKind::Link)
            && let Some(t) = &e.linkTarget
        {
            remoteSha.insert(rel.clone(), sha256Bytes(format!("link:{t}").as_bytes()));
        }
    }
    let remoteFile = |p: &String| !remoteSha.contains_key(p) && remote.get(p).is_some_and(|e| e.kind == EntryKind::File);
    let mut extra: Vec<String> = Vec::new();
    if let Some(g) = &git {
        extra.extend(
            compared
                .differing
                .iter()
                .filter(|p| remoteFile(p) && g.changed.contains(*p))
                .filter(|p| g.tree.get(*p).and_then(|t| blobs.get(&t.oid)).is_some_and(|c| Some(c.len() as u64) == remote.get(*p).map(|e| e.size)))
                .cloned(),
        );
    }
    if let Some(files) = recordFiles {
        extra.extend(compared.differing.iter().filter(|p| remoteFile(p) && files.get(*p).is_some_and(|sha| localSha.get(*p) != Some(sha))).cloned());
    }
    extra.sort();
    extra.dedup();
    if !extra.is_empty() {
        remoteSha.extend(hashPaths(hub, hostId, remotePath, &extra).await?);
    }
    let follow = git.as_ref().is_some_and(|g| remoteFacts.localHeadAncestor == Some(true) && remoteFacts.head.as_ref().is_some_and(|h| h.commit != g.head.commit));
    let localAhead = git.is_some() && remoteFacts.localHeadAncestor != Some(true);
    let facts = Facts { local, remote, git: git.as_ref(), history: &remoteFacts.history, localOids: &localOids, remoteSha: &remoteSha, blobSha: &blobSha, record: recordFiles, localSha: &localSha };
    let mut plan = build(&facts, compared, localRoot, remoteFacts.head.clone(), follow, localAhead, &blobs);
    plan.summary.recordAt = syncRecord.map(|r| r.savedAt);
    Ok(Some(plan))
}

/// 去重并保持顺序。
fn uniqueCommits(list: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    list.filter(|c| seen.insert(c.clone())).collect()
}

/// 两端是否能按 git 对齐（不查历史）：留有同一对目录的同步记录，或远端是 git 工作树、本机不是 git 仓库或与远端同源。
pub(crate) async fn alignable(hub: &RemoteHub, hostId: &str, remotePath: &str, localRoot: &Path, hasRecord: bool) -> bool {
    if hasRecord {
        return true;
    }
    let root = localRoot.to_path_buf();
    let (head, tips) = tokio::task::spawn_blocking(move || {
        let head = gitLocal::localHead(&root).filter(|_| gitLocal::worktreeRoot(&root) == Some(true));
        let tips = if head.is_some() { gitLocal::refTips(&root, 16) } else { Vec::new() };
        (head, tips)
    })
    .await
    .unwrap_or((None, Vec::new()));
    let candidates = uniqueCommits(head.iter().map(|h| h.commit.clone()).chain(tips.into_iter().map(|(_, oid)| oid)));
    match remoteGit(hub, hostId, remotePath, head.as_ref().map(|h| h.commit.as_str()), &candidates, &[]).await {
        Ok(Some(facts)) => head.is_none() || facts.related,
        _ => false,
    }
}

/// 首次初始化：扫描两端、比对、判定并写入基准记录与合并基准。返回 `None` 表示不能按 git 对齐（照双向合并对账，但不推回）。
pub(crate) async fn seedInitial(hub: &RemoteHub, rt: &Arc<Runtime>) -> Result<Option<AlignPlan>, RemoteError> {
    let b = rt.binding();
    let root = rt.root();
    let scan = scanRemote(hub, &b.hostId, &b.remotePath, &b.filter).await?;
    let (lroot, filter) = (root.clone(), b.filter.clone());
    let localScan = tokio::task::spawn_blocking(move || scanLocal(&lroot, &filter)).await.map_err(|_| RemoteError::new(500, None, "本机扫描任务异常"))?;
    // 与对账一致：两端的规则都允许、不在嵌套仓库或工作树里的路径才参与
    let nested = localScan.nested.clone();
    let keep = |rel: &String| localScan.rules.allowed(rel, false) && scan.rules.allowed(rel, false) && !nested.iter().any(|d| rel.strip_prefix(d.as_str()).is_some_and(|rest| rest.starts_with('/')));
    let remote: HashMap<String, Entry> = scan.entries.iter().filter(|(rel, _)| keep(rel)).map(|(k, v)| (k.clone(), v.clone())).collect();
    let local: HashMap<String, Entry> = localScan.entries.iter().filter(|(rel, _)| keep(rel)).map(|(k, v)| (k.clone(), v.clone())).collect();
    let compared = compareSides(hub, &b.hostId, &b.remotePath, &remote, &local, &root).await?;
    let recordDir = hub.sync.store.recordDir();
    let syncRecord = record::load(&recordDir, &b.hostId, &b.remotePath, &b.localDirectory);
    let Some(plan) = analyze(hub, &b.hostId, &b.remotePath, &root, &local, &remote, &compared, syncRecord.as_ref()).await? else { return Ok(None) };
    let (dir, root2, bases, captures) = (rt.dir.clone(), root.clone(), plan.bases.clone(), plan.captures.clone());
    tokio::task::spawn_blocking(move || {
        let store = BaseStore::new(&dir);
        for content in &bases {
            store.put(content);
        }
        for (rel, sha) in &captures {
            store.capture(&root2.join(rel), sha);
        }
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "留存基准内容异常"))?;
    rt.db.putMany(&plan.seeds)?;
    // 记录已化为新绑定的基准记录
    record::discard(&recordDir, &b.hostId, &b.remotePath, &b.localDirectory);
    Ok(Some(plan))
}
