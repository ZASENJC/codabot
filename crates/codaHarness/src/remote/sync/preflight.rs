//! 开启同步前的双边差异预检（设计 §3.2）。

use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::gitLocal;
use super::localScan::{hashEntry, scanLocal};
use super::model::EntryKind;
use super::names::{findCollisions, localInvalid};
use super::super::remoteShell::shellQuote;
use super::remoteScan::{hashPaths, probeScript, remoteHead, runSh, scanRemote};
use super::runtime::probeCaseInsensitive;
use super::store::sameDirectory;
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

/// 同大小文件需要比摘要的上限；超出的保守按「有差异」计。
const hashCompareMax: usize = 20_000;

pub(crate) fn defaultFilter() -> SyncFilter {
    SyncFilter { mode: SyncFilterMode::Gitignore, syncEnv: false, syncMemory: false, rules: Vec::new(), forceInclude: Vec::new(), exclude: Vec::new() }
}

pub(crate) fn pathInvalid(message: &str) -> RemoteError {
    RemoteError::new(400, Some("PATH_INVALID"), message)
}

/// 方式 A 的建议目录：`~/CodaRemote/<hostAlias>/<远端目录名>`。
pub(crate) fn suggestedDirectory(alias: &str, remotePath: &str) -> Option<String> {
    let home = std::env::home_dir()?;
    let name = remotePath.trim_end_matches('/').rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("root");
    let clean = |s: &str| s.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect::<String>();
    Some(home.join("CodaRemote").join(clean(alias)).join(clean(name)).to_string_lossy().into_owned())
}

struct RemoteProbe {
    exists: bool,
    empty: bool,
    isGit: bool,
    dirty: u32,
    os: Option<String>,
    arch: Option<String>,
}

async fn probeRemote(hub: &RemoteHub, hostId: &str, root: &str) -> Result<RemoteProbe, RemoteError> {
    let out = String::from_utf8_lossy(&runSh(hub, hostId, &probeScript(root), None, Duration::from_secs(30)).await?).into_owned();
    let parts: Vec<&str> = out.split_whitespace().collect();
    if parts.first() != Some(&"ok") {
        return Ok(RemoteProbe { exists: false, empty: true, isGit: false, dirty: 0, os: None, arch: None });
    }
    Ok(RemoteProbe {
        exists: true,
        empty: parts.get(1) == Some(&"1"),
        isGit: parts.get(2) == Some(&"1"),
        dirty: parts.get(3).and_then(|n| n.parse().ok()).unwrap_or(0),
        os: parts.get(4).map(|s| (*s).to_owned()),
        arch: parts.get(5).map(|s| (*s).to_owned()),
    })
}

fn localOs() -> (String, String) {
    let os = match std::env::consts::OS {
        "linux" => "Linux",
        "macos" => "Darwin",
        "windows" => "Windows",
        other => other,
    };
    (os.to_owned(), std::env::consts::ARCH.replace("aarch64", "arm64"))
}

fn dirIsEmpty(dir: &Path) -> bool {
    std::fs::read_dir(dir).map(|mut r| r.next().is_none()).unwrap_or(true)
}

/// 完整预检；`dedicated` 且本机目录为空串时只返回远端侧与建议目录。
pub(crate) async fn preflight(hub: &RemoteHub, request: SyncPreflightRequest) -> Result<SyncPreflight, RemoteError> {
    Ok(preflightWith(hub, request, true).await?.0)
}

/// 预检；第二项为能否按 git 对齐。`detail` 为假时只判断能否对齐，不查远端历史、不给预计结果（开启同步时用）。
pub(crate) async fn preflightWith(hub: &RemoteHub, request: SyncPreflightRequest, detail: bool) -> Result<(SyncPreflight, bool), RemoteError> {
    let host = hub.hosts.get(&request.hostId).await?;
    if hub.connections.epoch(&request.hostId).is_none() {
        return Err(RemoteError::conflict("NOT_CONNECTED", "主机尚未连接"));
    }
    if !request.remotePath.starts_with('/') {
        return Err(pathInvalid("远端路径必须是绝对路径"));
    }
    let emptyLocal = request.localDirectory.trim().is_empty();
    if emptyLocal && request.landing == SyncLanding::Current {
        return Err(pathInvalid("本机目录不能为空"));
    }
    if !emptyLocal && !Path::new(&request.localDirectory).is_absolute() {
        return Err(pathInvalid("本机目录必须是绝对路径"));
    }
    let filter = request.filter.clone().unwrap_or_else(defaultFilter);
    let remoteProbe = probeRemote(hub, &request.hostId, &request.remotePath).await?;
    let remoteScan = if remoteProbe.exists { Some(scanRemote(hub, &request.hostId, &request.remotePath, &filter).await?) } else { None };
    let remote = remoteSide(hub, &request, &remoteProbe, remoteScan.as_ref().map(|s| &s.entries)).await;
    let suggested = (request.landing == SyncLanding::Dedicated).then(|| suggestedDirectory(&host.alias, &request.remotePath)).flatten();
    if emptyLocal {
        let relation = if remote.files == 0 { SyncRelation::BothEmpty } else { SyncRelation::LocalEmpty };
        let local = SidePreflight { exists: false, empty: true, os: Some(localOs().0), arch: Some(localOs().1), ..SidePreflight::default() };
        return Ok((SyncPreflight { local, remote, relation, differences: None, needsChoice: false, gitAlign: None, lockedBy: None, existingBindingId: None, warnings: Vec::new(), suggestedLocalDirectory: suggested }, false));
    }
    let localDir = Path::new(&request.localDirectory);
    let localScan = localDir.is_dir().then(|| scanLocal(localDir, &filter));
    let local = localSide(localDir, localScan.as_ref());
    let mut gitAlign = None;
    let mut alignable = false;
    let differences = match (&remoteScan, &localScan) {
        (Some(r), Some(l)) => {
            let compared = compareSides(hub, &request.hostId, &request.remotePath, &r.entries, &l.entries, localDir).await?;
            let mut diff = compared.summary();
            let differing: HashSet<String> = compared.differing.iter().cloned().collect();
            // 初始化方向会覆盖内容不同的文件：其中属于哪一端未提交改动的，界面须点名提示。
            // 不看 isGit / dirtyFiles：同步根是仓库子目录时它们只认根下的 `.git`，不是 git 仓库时下面直接返回空
            if !differing.is_empty() {
                diff.localDirty = overlap(&gitLocal::dirtyPaths(localDir), &differing);
                diff.remoteDirty = overlap(&remoteDirtyPaths(hub, &request.hostId, &request.remotePath).await, &differing);
            }
            // 远端是 git 工作树（或同一对目录留有旧绑定的同步记录）、两端都有内容且有差异：按 git 对齐，不再三选一
            // （本机是不同源的 git 仓库且没有记录时除外）
            let hasDiff = !(compared.differing.is_empty() && compared.onlyLocal.is_empty() && compared.onlyRemote.is_empty());
            let recordDir = hub.sync.store.recordDir();
            let hasRecord = super::record::exists(&recordDir, &request.hostId, &request.remotePath, &request.localDirectory);
            if (remoteProbe.isGit || hasRecord) && hasDiff && !r.entries.is_empty() && !l.entries.is_empty() {
                if detail {
                    let syncRecord = if hasRecord { super::record::load(&recordDir, &request.hostId, &request.remotePath, &request.localDirectory) } else { None };
                    gitAlign = super::gitAlign::analyze(hub, &request.hostId, &request.remotePath, localDir, &l.entries, &r.entries, &compared, syncRecord.as_ref()).await?.map(|plan| plan.summary);
                    alignable = gitAlign.is_some();
                } else {
                    alignable = super::gitAlign::alignable(hub, &request.hostId, &request.remotePath, localDir, hasRecord).await;
                }
            }
            Some(diff)
        }
        _ => None,
    };
    let relation = relationOf(&local, &remote, differences.as_ref());
    let needsChoice = !alignable && local.files > 0 && remote.files > 0 && differences.as_ref().is_some_and(|d| d.onlyLocal + d.onlyRemote + d.differing > 0);
    let existing = hub.sync.store.all().into_iter().find(|b| sameDirectory(&b.localDirectory, &request.localDirectory)).map(|b| b.bindingId);
    let lockedBy = if existing.is_none() && localDir.is_dir() { coda_core::lease::probeSyncBindingLock(localDir).map(|a| if a.is_empty() { "另一个 Coda App".to_owned() } else { a }) } else { None };
    let warnings = warningsFor(&filter, &local, &remote, remoteScan.as_ref().map(|s| &s.entries), localDir);
    Ok((SyncPreflight { local, remote, relation, differences, needsChoice, gitAlign, lockedBy, existingBindingId: existing, warnings, suggestedLocalDirectory: suggested }, alignable))
}

async fn remoteSide(hub: &RemoteHub, request: &SyncPreflightRequest, probe: &RemoteProbe, entries: Option<&std::collections::HashMap<String, super::model::Entry>>) -> SidePreflight {
    let head = if probe.isGit { remoteHead(hub, &request.hostId, &request.remotePath).await } else { None };
    SidePreflight {
        exists: probe.exists,
        empty: probe.empty,
        isGit: probe.isGit,
        head,
        dirtyFiles: probe.dirty,
        files: entries.map_or(0, |e| e.len() as u32),
        bytes: entries.map_or(0, |e| e.values().map(|x| x.size).sum()),
        os: probe.os.clone(),
        arch: probe.arch.clone(),
    }
}

fn localSide(dir: &Path, scan: Option<&super::localScan::LocalScan>) -> SidePreflight {
    let (os, arch) = localOs();
    let Some(scan) = scan else { return SidePreflight { exists: false, empty: true, os: Some(os), arch: Some(arch), ..SidePreflight::default() } };
    let head = gitLocal::localHead(dir);
    SidePreflight {
        exists: true,
        empty: dirIsEmpty(dir),
        isGit: scan.isGit,
        dirtyFiles: if scan.isGit { gitLocal::dirtyCount(dir) } else { 0 },
        head,
        files: scan.entries.len() as u32,
        bytes: scan.entries.values().map(|e| e.size).sum(),
        os: Some(os),
        arch: Some(arch),
    }
}

/// 远端同步根之下未提交的改动路径（含未跟踪文件），相对同步根：第一行是 `--show-prefix`，其后是 `git status -z` 输出。
pub(crate) async fn remoteDirtyPaths(hub: &RemoteHub, hostId: &str, root: &str) -> Vec<String> {
    let script = format!(
        "cd -- {} 2>/dev/null || exit 0\nP=$(git rev-parse --show-prefix 2>/dev/null) || exit 0\nprintf '%s\\n' \"$P\"\ngit status --porcelain=v1 -z -uall -- . 2>/dev/null | head -c 8388608\nexit 0\n",
        shellQuote(root)
    );
    let Ok(raw) = runSh(hub, hostId, &script, None, Duration::from_secs(30)).await else { return Vec::new() };
    let Some(end) = raw.iter().position(|b| *b == b'\n') else { return Vec::new() };
    gitLocal::underPrefix(&String::from_utf8_lossy(&raw[..end]), gitLocal::parseStatusZ(&raw[end + 1..]))
}

fn overlap(dirty: &[String], differing: &HashSet<String>) -> SyncDirtyOverlap {
    let mut hit: Vec<&String> = dirty.iter().filter(|p| differing.contains(*p)).collect();
    hit.sort();
    hit.dedup();
    SyncDirtyOverlap { count: hit.len() as u32, samples: hit.into_iter().take(8).cloned().collect() }
}

/// 两端比对的逐路径结果（预检与按 git 对齐共用）。
#[derive(Default)]
pub(crate) struct Compared {
    /// 两端都有且内容一致的文件与其摘要。
    pub same: Vec<(String, String)>,
    /// 两端都有、内容不同（含来不及逐个核对摘要、按不同计）的路径。
    pub differing: Vec<String>,
    pub onlyLocal: Vec<String>,
    pub onlyRemote: Vec<String>,
    /// 已算出的两端摘要（同大小文件）。
    pub localSha: std::collections::HashMap<String, String>,
    pub remoteSha: std::collections::HashMap<String, String>,
}

impl Compared {
    fn summary(&self) -> SyncDifferences {
        let mut samples: Vec<String> = Vec::new();
        for rel in self.differing.iter().chain(&self.onlyRemote).chain(&self.onlyLocal) {
            if samples.len() >= 20 {
                break;
            }
            samples.push(rel.clone());
        }
        SyncDifferences {
            onlyLocal: self.onlyLocal.len() as u32,
            onlyRemote: self.onlyRemote.len() as u32,
            differing: self.differing.len() as u32,
            samples,
            localDirty: SyncDirtyOverlap::default(),
            remoteDirty: SyncDirtyOverlap::default(),
        }
    }
}

/// 比对两端：大小不同即不同，同大小的（至多 `hashCompareMax` 个）比摘要，超出的保守按不同计。
pub(crate) async fn compareSides(
    hub: &RemoteHub,
    hostId: &str,
    remotePath: &str,
    remote: &std::collections::HashMap<String, super::model::Entry>,
    local: &std::collections::HashMap<String, super::model::Entry>,
    localDir: &Path,
) -> Result<Compared, RemoteError> {
    let mut out = Compared::default();
    let mut sameSize = Vec::new();
    for (rel, r) in remote {
        match local.get(rel) {
            None => out.onlyRemote.push(rel.clone()),
            Some(l) if l.kind != r.kind || l.size != r.size => out.differing.push(rel.clone()),
            Some(_) => sameSize.push(rel.clone()),
        }
    }
    out.onlyLocal = local.keys().filter(|k| !remote.contains_key(*k)).cloned().collect();
    sameSize.sort();
    let (check, rest) = sameSize.split_at(sameSize.len().min(hashCompareMax));
    out.differing.extend(rest.iter().cloned());
    let files: Vec<String> = check.iter().filter(|r| remote[*r].kind == EntryKind::File).cloned().collect();
    out.remoteSha = hashPaths(hub, hostId, remotePath, &files).await?;
    for rel in check {
        let l = &local[rel];
        let (lSha, rSha) = match remote[rel].kind {
            EntryKind::Link => {
                let sha = |e: &super::model::Entry| e.linkTarget.as_deref().map(|t| super::localScan::sha256Bytes(format!("link:{t}").as_bytes()));
                (sha(l), sha(&remote[rel]))
            }
            EntryKind::File => (hashEntry(localDir, rel, l), out.remoteSha.get(rel).cloned()),
        };
        if let Some(sha) = &lSha {
            out.localSha.insert(rel.clone(), sha.clone());
        }
        match (lSha, rSha) {
            (Some(a), Some(b)) if a == b => out.same.push((rel.clone(), a)),
            _ => out.differing.push(rel.clone()),
        }
    }
    for list in [&mut out.differing, &mut out.onlyLocal, &mut out.onlyRemote] {
        list.sort();
    }
    Ok(out)
}

fn relationOf(local: &SidePreflight, remote: &SidePreflight, diff: Option<&SyncDifferences>) -> SyncRelation {
    match (local.files == 0, remote.files == 0) {
        (true, true) => return SyncRelation::BothEmpty,
        (true, false) => return SyncRelation::LocalEmpty,
        (false, true) => return SyncRelation::RemoteEmpty,
        _ => {}
    }
    let gitBoth = local.isGit && remote.isGit;
    if gitBoth && let (Some(l), Some(r)) = (&local.head, &remote.head) {
        return if l.commit == r.commit { SyncRelation::SameCommit } else { SyncRelation::DifferentCommit };
    }
    match diff {
        Some(d) if d.onlyLocal + d.onlyRemote + d.differing == 0 => SyncRelation::Identical,
        _ => SyncRelation::Diverged,
    }
}

fn warningsFor(filter: &SyncFilter, local: &SidePreflight, remote: &SidePreflight, entries: Option<&std::collections::HashMap<String, super::model::Entry>>, localDir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if filter.mode == SyncFilterMode::All && (local.os != remote.os || local.arch != remote.arch) && remote.exists {
        out.push("两端系统或 CPU 架构不一致：全量直同步会让 node_modules、target 等原生构建产物互相覆盖，建议改用「跟随 .gitignore」或排除这些子目录".to_owned());
    }
    let Some(entries) = entries else { return out };
    let insensitive = probeCaseInsensitive(&localDir.to_string_lossy());
    let collisions = findCollisions(entries.keys().map(String::as_str), insensitive);
    if !collisions.is_empty() {
        out.push(format!("远端有 {} 个文件名仅大小写或 Unicode 形式不同，本机落盘时会作为冲突处理", collisions.len()));
    }
    let invalid: HashSet<&String> = entries.keys().filter(|k| localInvalid(k, cfg!(windows))).collect();
    if !invalid.is_empty() {
        out.push(format!("远端有 {} 个文件名在本机系统上不合法，将被跳过并记为冲突", invalid.len()));
    }
    out
}
