//! 信任门的本机 git 例外（设计 §6.7、`H-D23`）：远端写入、命中待审名单的文件，内容若与本机 git 里同一路径的某个可信版本相同，
//! 说明本机早已有这份内容，不再列入待审。可信版本只来自本机自己的来源：本机 git 从远程（origin 等）取到的引用 `refs/remotes/*`，
//! 以及首次按 git 对齐前本机检出的提交。Coda 从远端主机取入的提交（`refs/remotes/coda-remote/*`、`coda-local/*`）
//! 与被跟随移动过的本机分支都不算——它们的内容来自远端主机本身。

use super::db::FileRow;
use super::gitLocal;
use super::localScan::sha256File;
use super::runtime::Runtime;
use std::collections::HashSet;
use std::path::Path;

/// 状态库 meta：首次按 git 对齐前本机检出的提交。
pub(crate) const trustHeadKey: &str = "trustHead";
/// 参与比对的可信引用上限（按提交时间从新到旧）。
const tipMax: usize = 24;

fn untrustedRef(name: &str) -> bool {
    name.starts_with("refs/remotes/coda-remote/") || name.starts_with("refs/remotes/coda-local/") || name.ends_with("/HEAD")
}

/// 本机可信的提交：`refs/remotes/*`（Coda 自己的除外），加上对齐前检出的提交。
pub(crate) fn trustedTips(root: &Path, trustHead: Option<&str>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut tips: Vec<String> = trustHead.filter(|c| c.len() >= 7 && c.bytes().all(|b| b.is_ascii_hexdigit())).map(str::to_owned).into_iter().collect();
    if let Some(text) = gitLocal::output(root, &["for-each-ref", "--sort=-committerdate", "--format=%(refname) %(objectname)", "refs/remotes"]) {
        tips.extend(text.lines().filter_map(|l| l.split_once(' ')).filter(|(name, _)| !untrustedRef(name)).map(|(_, oid)| oid.to_owned()).take(tipMax));
    }
    tips.retain(|t| seen.insert(t.clone()));
    tips
}

/// `items`（相对路径、落地内容的摘要）中，当前文件仍是该内容、且与某个可信提交里同一路径的版本相同的路径。
/// 同步根须是 git 工作树的根目录，否则返回空集。
pub(crate) fn knownPaths(root: &Path, trustHead: Option<&str>, items: &[(String, String)]) -> HashSet<String> {
    let mut known = HashSet::new();
    if items.is_empty() || std::fs::symlink_metadata(root.join(".git")).is_err() || gitLocal::worktreeRoot(root) != Some(true) {
        return known;
    }
    let tips = trustedTips(root, trustHead);
    if tips.is_empty() {
        return known;
    }
    let current: Vec<String> = items.iter().filter(|(rel, sha)| sha256File(&root.join(rel)).is_ok_and(|(s, _)| &s == sha)).map(|(rel, _)| rel.clone()).collect();
    let oids = gitLocal::hashObjects(root, &current);
    let rels: Vec<&String> = current.iter().filter(|r| oids.contains_key(*r)).collect();
    let specs: Vec<String> = tips.iter().flat_map(|tip| rels.iter().map(move |rel| format!("{tip}:{rel}"))).collect();
    let names = gitLocal::objectNames(root, &specs);
    for (i, name) in names.into_iter().enumerate() {
        let rel = rels[i % rels.len().max(1)];
        if name.is_some_and(|n| oids.get(rel) == Some(&n)) {
            known.insert(rel.clone());
        }
    }
    known
}

/// 本轮要写入的记录里，待审内容已为本机 git 所知的撤销待审标记。
pub(crate) async fn clearKnown(rt: &Runtime, rows: &mut [FileRow]) {
    let items: Vec<(String, String)> = rows
        .iter()
        .filter(|r| r.reviewState == "pending" && r.kind == "file" && r.reviewKind.as_deref() != Some("deleted"))
        .filter_map(|r| r.baseSha.clone().map(|sha| (r.relPath.clone(), sha)))
        .collect();
    if items.is_empty() {
        return;
    }
    let (root, head) = (rt.root(), rt.db.metaGet(trustHeadKey));
    let known = tokio::task::spawn_blocking(move || knownPaths(&root, head.as_deref(), &items)).await.unwrap_or_default();
    for row in rows.iter_mut().filter(|r| known.contains(&r.relPath)) {
        row.reviewState = "none".to_owned();
        (row.reviewCategory, row.reviewKind, row.reviewAt) = (None, None, None);
    }
}
