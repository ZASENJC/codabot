//! 三方对账（设计 §6.5 第 4 步）：把「远端当前状态、本机当前状态、上次一致的基准」归类为拉取、待推回、冲突等动作。
//! H2a 为单向镜像：远端改动直接拉取，本机改动只进入「待推回」，双边都改按 §6.6 进入冲突。

use super::super::syncApi::{SyncChangeKind, SyncConflictReason, SyncSide};
use super::db::FileRow;
use super::localScan::{hashEntry, statLocal};
use super::model::{Entry, EntryKind};
use super::pack::PullItem;
use super::rules::RuleSet;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// 一端的扫描视图：`coverage` 为已覆盖的路径前缀（`""` 表示整棵树），其下没有出现在 `entries` 的路径视为不存在。
pub(crate) struct View {
    pub entries: HashMap<String, Entry>,
    pub coverage: Vec<String>,
}

impl View {
    pub(crate) fn full(entries: HashMap<String, Entry>) -> Self {
        Self { entries, coverage: vec![String::new()] }
    }

    pub(crate) fn covers(&self, rel: &str) -> bool {
        covered(&self.coverage, rel)
    }

    pub(crate) fn isFull(&self) -> bool {
        self.coverage.iter().any(String::is_empty)
    }
}

/// `rel` 是否落在覆盖范围内：空串表示整树，其余为路径本身或其下的路径。
pub(crate) fn covered(coverage: &[String], rel: &str) -> bool {
    coverage.iter().any(|c| c.is_empty() || rel == c || rel.strip_prefix(c.as_str()).is_some_and(|rest| rest.starts_with('/')))
}

pub(crate) enum Decision {
    Nothing,
    /// 内容未变，只刷新两端看到的状态。
    Touch(FileRow),
    /// 路径已不在规则内：忘记记录，不动文件。
    Forget,
    Pull(PullItem),
    PullDelete(FileRow),
    /// 两端都改动：需要远端摘要才能判定。
    Both { rel: String, remote: Entry, local: Entry, row: Option<FileRow> },
    /// 待推回；`remoteBaseline` 为 `Some` 表示「以本机为准」对齐时写入/清空远端基线，常规本机改动传 `None`。
    Push { rel: String, kind: SyncChangeKind, local: Option<Entry>, remoteBaseline: Option<Option<Entry>>, row: Option<FileRow> },
    Conflict { rel: String, reason: SyncConflictReason, row: Option<FileRow>, local: Option<Entry>, remote: Option<Entry> },
}

pub(crate) struct Inputs<'a> {
    pub root: &'a Path,
    pub remote: &'a View,
    pub local: &'a View,
    pub rows: &'a HashMap<String, FileRow>,
    pub localRules: &'a RuleSet,
    pub remoteRules: &'a RuleSet,
    pub prefer: Option<SyncSide>,
    /// 嵌套的工作树与仓库（相对路径）：两端都不同步其中的内容。
    pub nested: &'a [String],
}

/// 候选路径：两端视图内的条目、视图覆盖范围内已有记录的路径。
pub(crate) fn candidates(inputs: &Inputs<'_>, extra: &HashSet<String>) -> Vec<String> {
    let mut set: HashSet<String> = extra.clone();
    set.extend(inputs.remote.entries.keys().cloned());
    set.extend(inputs.local.entries.keys().cloned());
    for rel in inputs.rows.keys() {
        if inputs.remote.covers(rel) || inputs.local.covers(rel) {
            set.insert(rel.clone());
        }
    }
    let mut out: Vec<String> = set.into_iter().collect();
    out.sort();
    out
}

fn remoteSame(row: &FileRow, e: &Entry) -> bool {
    row.remoteMtime == Some(e.mtimeMs) && row.remoteSize == Some(e.size as i64) && (e.kind != EntryKind::Link || row.linkTarget == e.linkTarget)
}

fn localSame(row: &FileRow, e: &Entry) -> bool {
    row.localMtime == Some(e.mtimeMs) && row.localSize == Some(e.size as i64)
}

fn pushKind(local: Option<&Entry>, row: Option<&FileRow>) -> SyncChangeKind {
    match (local, row) {
        (None, _) => SyncChangeKind::Deleted,
        (Some(_), Some(r)) if r.baseSha.is_some() => SyncChangeKind::Modified,
        _ => SyncChangeKind::Added,
    }
}

fn localState(inputs: &Inputs<'_>, rel: &str) -> Option<Entry> {
    if inputs.local.covers(rel) {
        inputs.local.entries.get(rel).cloned()
    } else {
        statLocal(inputs.root, rel).ok().flatten()
    }
}

/// 对一个候选路径给出决定。
pub(crate) fn decide(inputs: &Inputs<'_>, rel: &str) -> Decision {
    let row = inputs.rows.get(rel).cloned();
    if inputs.nested.iter().any(|dir| rel.strip_prefix(dir.as_str()).is_some_and(|rest| rest.starts_with('/'))) {
        return if row.is_some() { Decision::Forget } else { Decision::Nothing };
    }
    if !inputs.localRules.allowed(rel, false) || (inputs.remote.isFull() && !inputs.remoteRules.allowed(rel, false)) {
        return if row.is_some() { Decision::Forget } else { Decision::Nothing };
    }
    let remote = inputs.remote.entries.get(rel).cloned();
    let remoteKnown = inputs.remote.covers(rel);
    let local = localState(inputs, rel);
    let rChanged = remoteKnown
        && match (&remote, &row) {
            (Some(e), Some(b)) => !remoteSame(b, e),
            (Some(_), None) => true,
            (None, Some(b)) => b.remoteMtime.is_some(),
            (None, None) => false,
        };
    if row.as_ref().is_some_and(|b| b.hold) && !rChanged {
        return Decision::Nothing;
    }
    let (lDiff, lHashed) = localDiff(inputs.root, rel, &local, row.as_ref());
    route(inputs, rel, row, remote, local, rChanged, lDiff, lHashed)
}

/// 本机相对基准是否有改动；第二项为已知的本机摘要（只在为得出结论而算过时给出）。
fn localDiff(root: &Path, rel: &str, local: &Option<Entry>, row: Option<&FileRow>) -> (bool, Option<String>) {
    match (local, row) {
        (None, None) => (false, None),
        (None, Some(b)) => (b.localMtime.is_some() || b.pushState == "deleted", None),
        (Some(_), None) => (true, None),
        (Some(e), Some(b)) => {
            if localSame(b, e) {
                return (b.pushState != "none", None);
            }
            let sha = hashEntry(root, rel, e);
            (sha != b.baseSha || b.baseSha.is_none(), sha)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn route(inputs: &Inputs<'_>, rel: &str, row: Option<FileRow>, remote: Option<Entry>, local: Option<Entry>, rChanged: bool, lDiff: bool, lHashed: Option<String>) -> Decision {
    let rel = rel.to_owned();
    let prefer = inputs.prefer;
    if prefer == Some(SyncSide::Remote)
        && (rChanged || (lDiff && inputs.remote.isFull()))
        && let Some(e) = remote.clone()
    {
        // 首次对齐（还没有记录）时两端大小相同的文件先比摘要：相同的只记基准、不传输，不同的再强制拉取（见 `resolveBoths`）
        if row.is_none()
            && e.kind == EntryKind::File
            && let Some(l) = local.clone().filter(|l| l.kind == EntryKind::File && l.size == e.size)
        {
            return Decision::Both { rel, remote: e, local: l, row };
        }
        return Decision::Pull(PullItem { rel, entry: e, row, force: true });
    }
    if prefer == Some(SyncSide::Local) && rChanged {
        match (local.clone(), remote.clone()) {
            (None, None) => return if row.is_some() { Decision::Forget } else { Decision::Nothing },
            (Some(l), Some(r)) => {
                // 两端都有且类型与大小/目标一致时先比摘要：内容相同直接收敛不产生冲突，不同则以本机版本覆盖远端并记录本轮远端基线
                if l.kind == r.kind && ((l.kind == EntryKind::File && l.size == r.size) || (l.kind == EntryKind::Link && l.linkTarget == r.linkTarget)) {
                    return Decision::Both { rel, remote: r, local: l, row };
                }
                return Decision::Push { rel, kind: SyncChangeKind::Modified, local: Some(l), remoteBaseline: Some(Some(r)), row };
            }
            (None, Some(r)) if row.is_some() => {
                return Decision::Push { rel, kind: SyncChangeKind::Deleted, local: None, remoteBaseline: Some(Some(r)), row };
            }
            (Some(l), None) => {
                return Decision::Push { rel, kind: SyncChangeKind::Added, local: Some(l), remoteBaseline: Some(None), row };
            }
            (None, Some(_)) => {}
        }
    }
    // 本机新建、还没推到远端就又删掉：两端都没有，直接忘掉，不留一条空的「删除」待推回（否则会挡住交接与切换工作树）
    if local.is_none() && remote.is_none() && row.as_ref().is_some_and(|r| r.baseSha.is_none() && r.remoteMtime.is_none()) {
        return Decision::Forget;
    }
    match (rChanged, lDiff) {
        (false, false) => touch(row, &local, lHashed),
        (false, true) => Decision::Push { rel, kind: pushKind(local.as_ref(), row.as_ref()), local, remoteBaseline: None, row },
        (true, false) => match remote {
            Some(entry) => Decision::Pull(PullItem { rel, entry, row, force: false }),
            None => row.map_or(Decision::Nothing, Decision::PullDelete),
        },
        (true, true) => match (remote, local) {
            (None, None) => Decision::Forget,
            (None, local) => Decision::Conflict { rel, reason: SyncConflictReason::ModifiedDeleted, row, local, remote: None },
            (Some(remote), None) => Decision::Conflict { rel, reason: SyncConflictReason::ModifiedDeleted, row, local: None, remote: Some(remote) },
            (Some(remote), Some(local)) => Decision::Both { rel, remote, local, row },
        },
    }
}

/// 两端都没有实质改动：本机时间戳变了但内容与基准一致时，刷新记录以免下次重复算摘要。
fn touch(row: Option<FileRow>, local: &Option<Entry>, hashed: Option<String>) -> Decision {
    match (row, local, hashed) {
        (Some(mut r), Some(e), Some(_)) if !localSame(&r, e) => {
            r.localMtime = Some(e.mtimeMs);
            r.localSize = Some(e.size as i64);
            Decision::Touch(r)
        }
        _ => Decision::Nothing,
    }
}
