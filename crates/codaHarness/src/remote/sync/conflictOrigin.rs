//! 冲突两端的来历（设计 §6.6、`H-D23`）：本机与远端文件的修改时间、远端是否已提交及最近改动它的提交，
//! 以及远端该文件最近若干个提交版本里与本机版本最接近的一个。界面据此标出较新的一端、推荐处理方式，
//! 并让「本机其实是远端某个旧提交前后的草稿」一眼可见。只读：远端一次查询加一次取内容，不改动两端。

use super::super::remoteShell::shellQuote;
use super::super::syncApi::{SyncClosestVersion, SyncCommitRef, SyncConflictOrigin, SyncConflictOriginsRequest};
use super::super::{RemoteError, RemoteHub};
use super::gitLocal::parseCatBatch;
use super::names::validRelPath;
use super::remoteScan::runSh;
use super::runtime::Runtime;
use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 一次最多查的冲突数。
const pathMax: usize = 30;
/// 每个文件比对的提交版本数。
const versionMax: usize = 12;
/// 参与最接近版本比对的单个版本大小上限（本机版本同样）。
const compareMax: u64 = 512 << 10;
/// 一次取回的历史内容总量上限。
const fetchMax: u64 = 24 << 20;

/// 远端一个路径的查询结果。
#[derive(Default, Debug)]
struct RemoteFacts {
    mtime: Option<i64>,
    committed: Option<bool>,
    /// 最近的提交在前：（对象名、大小、提交）。对象名为空表示该提交里没有这个文件（被删除）。
    versions: Vec<(String, u64, SyncCommitRef)>,
}

/// 解析远端脚本输出：`B\0<分支>\0`，每个路径 `P\0<路径>\0M\0<修改时间>\0[C\0<0|1>\0][H\0<对象名> <类型> <大小>\t<提交>\t<时间>\t<标题>\0…]`。
fn parseFacts(raw: &[u8]) -> (Option<String>, HashMap<String, RemoteFacts>) {
    let mut branch = None;
    let mut out: HashMap<String, RemoteFacts> = HashMap::new();
    let mut current: Option<String> = None;
    let mut tokens = raw.split(|b| *b == 0);
    while let Some(tag) = tokens.next() {
        let Some(value) = tokens.next() else { break };
        let value = String::from_utf8_lossy(value).into_owned();
        match tag {
            b"B" => branch = Some(value.trim().to_owned()).filter(|b| !b.is_empty()),
            b"P" => {
                out.entry(value.clone()).or_default();
                current = Some(value);
            }
            b"M" => {
                if let Some(f) = current.as_ref().and_then(|c| out.get_mut(c)) {
                    f.mtime = value.trim().parse::<f64>().ok().map(|s| (s * 1000.0) as i64);
                }
            }
            b"C" => {
                if let Some(f) = current.as_ref().and_then(|c| out.get_mut(c)) {
                    f.committed = Some(value.trim() == "1");
                }
            }
            b"H" => {
                let Some(f) = current.as_ref().and_then(|c| out.get_mut(c)) else { continue };
                let mut parts = value.splitn(4, '\t');
                let (Some(object), Some(commit), Some(at), subject) = (parts.next(), parts.next(), parts.next(), parts.next()) else { continue };
                let mut head = object.split(' ');
                let (oid, kind, size) = (head.next().unwrap_or(""), head.next().unwrap_or(""), head.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0));
                let oid = if kind == "blob" { oid.to_owned() } else { String::new() };
                let Ok(at) = at.trim().parse::<i64>() else { continue };
                f.versions.push((oid, size, SyncCommitRef { commit: commit.to_owned(), at: at * 1000, subject: subject.unwrap_or("").trim_end().to_owned() }));
            }
            _ => {}
        }
    }
    (branch, out)
}

fn factsScript(root: &str) -> String {
    format!(
        r#"cd -- {root} || exit 3
T=$(mktemp) || exit 4
trap 'rm -f "$T" "$T.l" "$T.o"' EXIT
cat > "$T"
G=0
if [ -e .git ] && git rev-parse -q --verify HEAD >/dev/null 2>&1; then G=1; printf 'B\0%s\0' "$(git symbolic-ref -q --short HEAD 2>/dev/null)"; fi
tr '\0' '\n' < "$T" | while IFS= read -r p; do
  printf 'P\0%s\0' "$p"
  printf 'M\0%s\0' "$(find "./$p" -maxdepth 0 -printf '%T@' 2>/dev/null)"
  [ $G = 1 ] || continue
  if git --literal-pathspecs ls-files --error-unmatch -- "$p" >/dev/null 2>&1 && [ -z "$(git --literal-pathspecs status --porcelain -- "$p" 2>/dev/null)" ]; then printf 'C\0%s\0' 1; else printf 'C\0%s\0' 0; fi
  git --literal-pathspecs log -n {versionMax} --format='%H%x09%ct%x09%s' -- "$p" > "$T.l" 2>/dev/null
  cut -f1 "$T.l" | while IFS= read -r c; do printf '%s:./%s\n' "$c" "$p"; done | git cat-file --batch-check='%(objectname) %(objecttype) %(objectsize)' > "$T.o" 2>/dev/null
  paste "$T.o" "$T.l" | while IFS= read -r line; do printf 'H\0%s\0' "$line"; done
done
exit 0
"#,
        root = shellQuote(root)
    )
}

/// 与本机文本相差的行数；超时按不可比。
fn changedLines(local: &[&str], other: &str, deadline: Instant) -> Option<u32> {
    let lines: Vec<&str> = other.lines().collect();
    let ops = capture_diff_slices_deadline(Algorithm::Myers, local, &lines, Some(deadline));
    if Instant::now() > deadline {
        return None;
    }
    Some(
        ops.iter()
            .map(|op| match *op {
                DiffOp::Equal { .. } => 0,
                DiffOp::Delete { old_len, .. } => old_len,
                DiffOp::Insert { new_len, .. } => new_len,
                DiffOp::Replace { old_len, new_len, .. } => old_len + new_len,
            })
            .sum::<usize>() as u32,
    )
}

/// 在各版本中找与本机文本最接近的（相差行数最少，相同时取较新的）。
fn closest(local: &str, versions: &[(String, u64, SyncCommitRef)], blobs: &HashMap<String, Vec<u8>>) -> Option<SyncClosestVersion> {
    let localLines: Vec<&str> = local.lines().collect();
    let mut best: Option<(u32, &SyncCommitRef)> = None;
    let mut compared = 0;
    for (oid, _, commit) in versions {
        let Some(text) = blobs.get(oid).and_then(|b| std::str::from_utf8(b).ok()) else { continue };
        compared += 1;
        let Some(n) = changedLines(&localLines, text, Instant::now() + Duration::from_millis(150)) else { continue };
        if best.is_none_or(|(m, _)| n < m) {
            best = Some((n, commit));
        }
        if n == 0 {
            break;
        }
    }
    best.map(|(changedLines, commit)| SyncClosestVersion { commit: commit.clone(), changedLines, compared })
}

pub(crate) async fn origins(hub: &RemoteHub, rt: &Arc<Runtime>, request: SyncConflictOriginsRequest) -> Result<Vec<SyncConflictOrigin>, RemoteError> {
    let conflicts: HashSet<String> = rt.db.conflicts()?.into_iter().map(|r| r.relPath).collect();
    let mut seen = HashSet::new();
    let paths: Vec<String> = request.relPaths.into_iter().filter(|p| validRelPath(p) && !p.contains('\n') && conflicts.contains(p) && seen.insert(p.clone())).take(pathMax).collect();
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let b = rt.binding();
    let root = rt.root();
    // 本机：修改时间与可比对的文本
    let local: HashMap<String, (Option<i64>, Option<String>)> = paths
        .iter()
        .map(|rel| {
            let path = root.join(rel);
            let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file());
            let at = meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
            let text = meta.filter(|m| m.len() <= compareMax).and_then(|_| std::fs::read(&path).ok()).and_then(|b| String::from_utf8(b).ok());
            (rel.clone(), (at, text))
        })
        .collect();

    let stdin: Vec<u8> = paths.iter().flat_map(|p| p.bytes().chain(std::iter::once(0))).collect();
    let raw = runSh(hub, &b.hostId, &factsScript(&b.remotePath), Some(stdin), Duration::from_secs(60)).await?;
    let (branch, facts) = parseFacts(&raw);

    // 取回本机有文本的路径的历史内容（去重、限量）
    let mut wanted: Vec<String> = Vec::new();
    let mut total = 0u64;
    for rel in &paths {
        if local.get(rel).is_none_or(|(_, text)| text.is_none()) {
            continue;
        }
        for (oid, size, _) in facts.get(rel).map(|f| f.versions.as_slice()).unwrap_or_default() {
            if !oid.is_empty() && *size <= compareMax && total + size <= fetchMax && !wanted.contains(oid) {
                total += size;
                wanted.push(oid.clone());
            }
        }
    }
    let mut blobs = HashMap::new();
    if !wanted.is_empty() {
        let script = format!("cd -- {} || exit 3\ngit cat-file --batch 2>/dev/null\nexit 0\n", shellQuote(&b.remotePath));
        let input: Vec<u8> = wanted.iter().flat_map(|o| format!("{o}\n").into_bytes()).collect();
        let raw = runSh(hub, &b.hostId, &script, Some(input), Duration::from_secs(60)).await?;
        let refs: Vec<&String> = wanted.iter().collect();
        parseCatBatch(&raw, &refs, compareMax, &mut blobs);
    }

    let list = tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|rel| {
                let (localAt, text) = local.get(&rel).cloned().unwrap_or_default();
                let f = facts.get(&rel);
                let versions = f.map(|f| f.versions.as_slice()).unwrap_or_default();
                SyncConflictOrigin {
                    localAt,
                    remoteAt: f.and_then(|f| f.mtime),
                    remoteCommitted: f.and_then(|f| f.committed),
                    remoteCommit: versions.first().filter(|(oid, ..)| !oid.is_empty()).map(|(_, _, c)| c.clone()),
                    remoteBranch: f.and_then(|f| f.committed).and(branch.clone()),
                    closest: text.as_deref().and_then(|t| closest(t, versions, &blobs)),
                    relPath: rel,
                }
            })
            .collect()
    })
    .await
    .map_err(|_| RemoteError::new(500, None, "冲突来历计算异常"))?;
    Ok(list)
}
