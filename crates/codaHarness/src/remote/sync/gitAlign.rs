//! 联调开启时逐文件同步的起点（`L-D14`）：两端同一提交、都没改过的已跟踪文件内容必然一致，直接记作基准；
//! 其余比对摘要，一致才记。本机没有未提交改动、只是与远端不同的已跟踪文件（旧版本可从本机 git 找回）也记基准，
//! 并标成远端状态未知，下一轮直接换成远端内容；本机自己改过的不记，两端都有时按冲突处理。
//! 没有 Git 的目录只按摘要比对。

use super::super::{RemoteError, RemoteHub};
use super::base::{BaseStore, mergeMax};
use super::db::FileRow;
use super::gitLocal;
use super::gitSides::remoteSide;
use super::localScan::{hashEntry, scanLocal};
use super::model::{Entry, EntryKind};
use super::remoteScan::{hashPaths, scanRemote};
use super::rules::RuleSet;
use super::runtime::Runtime;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// 记录里「远端状态未知」：下一轮对账必然视为有变化（真实修改时间不会是负数）。
const unknown: i64 = -1;

/// 扫描两端并写入基准记录；待审标记保留。调用方须持有 `rt.op`。
pub(crate) async fn seed(hub: &RemoteHub, rt: &Arc<Runtime>) -> Result<(), RemoteError> {
    let b = rt.binding();
    let root = rt.root();
    let scan = scanRemote(hub, &b.hostId, &b.remotePath, &b.filter).await?;
    // 在扫描之后查：扫描后才改的也会列在这里
    let remote = remoteSide(hub, &b, &RuleSet::new(&b.filter, Vec::new(), None)).await?.ok();
    let (r, filter) = (root.clone(), b.filter.clone());
    let (local, tracked, head) = tokio::task::spawn_blocking(move || {
        let head = gitLocal::localHead(&r);
        let tracked: HashSet<String> = head
            .as_ref()
            .and_then(|h| {
                let mut tree: HashSet<String> = gitLocal::lsTree(&r, &h.commit)?.into_keys().collect();
                for path in gitLocal::changedSince(&r, &h.commit)? {
                    tree.remove(&path);
                }
                Some(tree)
            })
            .unwrap_or_default();
        (scanLocal(&r, &filter), tracked, head)
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "本机扫描任务异常"))?;
    *rt.rules.lock() = Some(Arc::new(local.rules));
    let pairs: Vec<(String, Entry, Entry)> = local.entries.into_iter().filter_map(|(rel, l)| scan.entries.get(&rel).map(|r| (rel.clone(), l, r.clone()))).collect();
    // 两端同一提交、且两端都没改过的文件不必比对摘要
    let remote = remote.filter(|r| head.is_some_and(|h| h.commit == r.head.commit));
    let sameTree = |rel: &String| tracked.contains(rel) && remote.as_ref().is_some_and(|r| !r.changed.contains(rel));
    let settled: HashSet<String> = pairs.iter().filter(|(rel, ..)| sameTree(rel)).map(|(rel, ..)| rel.clone()).collect();
    let check: Vec<String> = pairs.iter().filter(|(rel, l, r)| l.kind == EntryKind::File && l.kind == r.kind && !settled.contains(rel) && l.size == r.size).map(|(rel, ..)| rel.clone()).collect();
    let hashes = if check.is_empty() { HashMap::new() } else { hashPaths(hub, &b.hostId, &b.remotePath, &check).await? };
    let rt2 = rt.clone();
    tokio::task::spawn_blocking(move || -> Result<(), RemoteError> {
        let store = BaseStore::new(&rt2.dir);
        let known = rt2.db.all()?;
        let mut rows = Vec::new();
        for (rel, l, r) in pairs {
            let Some(sha) = hashEntry(&root, &rel, &l) else { continue };
            // 本机系统不支持符号链接时 git 会检出成普通文件：记住远端状态、不再动它
            let hold = l.kind != r.kind && settled.contains(&rel);
            let same = settled.contains(&rel)
                || (l.kind == r.kind
                    && match l.kind {
                        EntryKind::Link => l.linkTarget == r.linkTarget,
                        EntryKind::File => hashes.get(&rel) == Some(&sha),
                    });
            if !same && !tracked.contains(&rel) {
                continue;
            }
            if l.kind == EntryKind::File && l.size <= mergeMax {
                store.capture(&root.join(&rel), &sha);
            }
            let mut row = FileRow::new(&rel, l.kind.text());
            if let Some(old) = known.get(&rel).filter(|o| o.reviewState == "pending") {
                (row.reviewState, row.reviewCategory, row.reviewKind, row.reviewAt) = (old.reviewState.clone(), old.reviewCategory.clone(), old.reviewKind.clone(), old.reviewAt);
            }
            (row.baseSha, row.size, row.mode, row.linkTarget) = (Some(sha), r.size as i64, r.mode as i64, r.linkTarget.clone());
            (row.localMtime, row.localSize, row.remoteMtime, row.remoteSize) = (Some(l.mtimeMs), Some(l.size as i64), Some(r.mtimeMs), Some(r.size as i64));
            if !same {
                (row.remoteMtime, row.remoteSize) = (Some(unknown), Some(unknown));
            }
            (row.origin, row.hold) = ("both".to_owned(), hold);
            rows.push(row);
        }
        rt2.db.putMany(&rows)
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "记录同步起点异常"))?
}
