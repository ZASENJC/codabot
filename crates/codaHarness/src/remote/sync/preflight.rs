//! 开启同步前的预检（设计 §3.2）：两端的 Git 状态与本机目录的处理方式。

use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::gitLocal;
use super::gitSides::localSide;
use super::gitSync::{LocalPlan, localPlan};
use super::names::{findCollisions, localInvalid};
use super::remoteScan::{probeScript, runSh, scanRemote};
use super::rules::RuleSet;
use super::runtime::probeCaseInsensitive;
use super::store::sameDirectory;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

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

/// 预检；`dedicated` 且本机目录为空串时按新目录处理。
pub(crate) async fn preflight(hub: &RemoteHub, request: SyncPreflightRequest) -> Result<SyncPreflight, RemoteError> {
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
    let rules = || RuleSet::new(&filter, Vec::new(), None);
    let probe = probeRemote(hub, &request.hostId, &request.remotePath).await?;
    if !probe.exists {
        return Err(RemoteError::notFound("FILE_NOT_FOUND", "远端目录不存在"));
    }
    let remoteHead = super::worktree::probe(hub, &request.hostId, &request.remotePath).await?.and_then(|p| p.head);
    let remote = SidePreflight { exists: true, empty: probe.empty, isGit: probe.isGit, head: remoteHead, dirtyFiles: probe.dirty, os: probe.os.clone(), arch: probe.arch.clone() };
    let suggested = (request.landing == SyncLanding::Dedicated).then(|| suggestedDirectory(&host.alias, &request.remotePath)).flatten();
    let localDir = PathBuf::from(if emptyLocal { suggested.clone().unwrap_or_default() } else { request.localDirectory.clone() });
    let plan = localPlan(hub, &request.hostId, &request.remotePath, &localDir, rules()).await?;
    let (plan, problem) = match plan {
        Ok(LocalPlan::Clone) => (SyncPlan::Clone, None),
        Ok(LocalPlan::Adopt) => (SyncPlan::Adopt, None),
        Ok(LocalPlan::Files) => (SyncPlan::Files, None),
        Err(reason) => (SyncPlan::Blocked, Some(reason)),
    };
    let (dir, sideRules) = (localDir.clone(), rules());
    let local = tokio::task::spawn_blocking(move || {
        let (os, arch) = localOs();
        let changed = localSide(&dir, &sideRules).map_or(0, |s| s.changed.len() as u32);
        let empty = std::fs::read_dir(&dir).map(|mut r| r.next().is_none()).unwrap_or(true);
        SidePreflight { exists: dir.is_dir(), empty, isGit: gitLocal::worktreeRoot(&dir) == Some(true), head: gitLocal::localHead(&dir), dirtyFiles: changed, os: Some(os), arch: Some(arch) }
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "本机预检任务异常"))?;
    let existing = hub.sync.store.all().into_iter().find(|b| sameDirectory(&b.localDirectory, &localDir.to_string_lossy())).map(|b| b.bindingId);
    let lockedBy = if existing.is_none() && localDir.is_dir() { coda_core::lease::probeSyncBindingLock(&localDir).map(|a| if a.is_empty() { "另一个 Coda App".to_owned() } else { a }) } else { None };
    let entries = scanRemote(hub, &request.hostId, &request.remotePath, &filter).await?.entries;
    let warnings = warningsFor(&entries, &localDir);
    Ok(SyncPreflight { local, remote, plan, problem, lockedBy, existingBindingId: existing, warnings, suggestedLocalDirectory: suggested })
}

fn warningsFor(entries: &std::collections::HashMap<String, super::model::Entry>, localDir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let insensitive = probeCaseInsensitive(&localDir.to_string_lossy());
    let collisions = findCollisions(entries.keys().map(String::as_str), insensitive);
    if !collisions.is_empty() {
        out.push(format!("远端有 {} 个文件名仅大小写或 Unicode 形式不同，在本机会互相覆盖", collisions.len()));
    }
    let invalid: HashSet<&String> = entries.keys().filter(|k| localInvalid(k, cfg!(windows))).collect();
    if !invalid.is_empty() {
        out.push(format!("远端有 {} 个文件名在本机系统上不合法，无法检出", invalid.len()));
    }
    out
}
