//! 面向同步引擎的适配：把助手的 `list` / `stat` / `hash` / `watch` 转成引擎既有的数据结构。
//! 每个函数返回 `Option`：`None` 表示「本次不用助手」（未授权、未启动或失败），调用方继续走无代理方案；
//! 通道级故障会同时登记到 [`HelperHub`](super::HelperHub)，之后一段时间内不再尝试。

use super::super::RemoteHub;
use super::super::sync::model::{Entry, EntryKind};
use super::super::sync::names::validRelPath;
use super::super::sync::remoteScan::RemoteScan;
use super::super::sync::rules::RuleSet;
use super::super::syncApi::SyncFilter;
use super::session::HelperSession;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

const listTimeout: Duration = Duration::from_secs(180);
const hashTimeout: Duration = Duration::from_secs(300);
/// 每次哈希请求的路径数。
const hashChunk: usize = 2000;

/// 助手条目 `[路径, 类型, 大小, 修改时间毫秒, 权限位, 链接目标]` 转引擎条目。
fn decodeEntry(value: &Value) -> Option<(String, Entry)> {
    let items = value.as_array()?;
    let rel = items.first()?.as_str()?.to_owned();
    if !validRelPath(&rel) {
        return None;
    }
    let size = items.get(2)?.as_u64()?;
    let mtimeMs = items.get(3)?.as_i64()?;
    let mode = items.get(4)?.as_u64()? as u32;
    let entry = match items.get(1)?.as_str()? {
        "f" => Entry { kind: EntryKind::File, size, mtimeMs, mode, linkTarget: None },
        "l" => Entry { kind: EntryKind::Link, size, mtimeMs, mode, linkTarget: Some(items.get(5)?.as_str()?.to_owned()) },
        _ => return None,
    };
    Some((rel, entry))
}

fn decodeEntries(value: Option<&Value>) -> HashMap<String, Entry> {
    value.and_then(Value::as_array).map(|list| list.iter().filter_map(decodeEntry).collect()).unwrap_or_default()
}

async fn ask(hub: &RemoteHub, hostId: &str, session: &HelperSession, request: Value, timeout: Duration) -> Option<super::session::Reply> {
    match session.call(request, Vec::new(), timeout).await {
        Ok(reply) => Some(reply),
        Err(e) => {
            hub.helperNoteError(hostId, &e);
            None
        }
    }
}

/// 完整列出远端树（助手侧按规则剪枝，本机再用同一套规则集二次过滤，两端判定一致）。
pub(crate) async fn scanViaHelper(hub: &RemoteHub, hostId: &str, root: &str, filter: &SyncFilter) -> Option<RemoteScan> {
    let session = hub.helperSession(hostId).await?;
    let request = json!({"op": "list", "root": root, "rules": filter});
    let reply = ask(hub, hostId, &session, request, listTimeout).await?;
    let f = &reply.fields;
    let all = decodeEntries(f.get("entries"));
    let mut gitignores = Vec::new();
    let mut info = None;
    for item in f.get("ruleFiles").and_then(Value::as_array).into_iter().flatten() {
        let (Some(path), Some(text)) = (item.get(0).and_then(Value::as_str), item.get(1).and_then(Value::as_str)) else { continue };
        if path == ".git/info/exclude" {
            info = Some(text.to_owned());
        } else {
            let dir = path.strip_suffix(".gitignore").unwrap_or("").trim_end_matches('/').to_owned();
            gitignores.push((dir, text.to_owned()));
        }
    }
    let mut rules = RuleSet::new(filter, gitignores, None);
    if let Some(info) = info {
        rules.setInfo(&info);
    }
    let entries = all.into_iter().filter(|(rel, _)| rules.allowed(rel, false)).collect();
    Some(RemoteScan { entries, rules })
}

/// 批量取远端文件摘要；不存在或不是普通文件的路径不出现在结果里（与无代理方案一致）。
pub(crate) async fn hashViaHelper(hub: &RemoteHub, hostId: &str, root: &str, paths: &[String]) -> Option<HashMap<String, String>> {
    let session = hub.helperSession(hostId).await?;
    let mut out = HashMap::new();
    for chunk in paths.chunks(hashChunk) {
        let reply = ask(hub, hostId, &session, json!({"op": "hash", "root": root, "paths": chunk}), hashTimeout).await?;
        for (path, sha) in reply.fields.get("hashes").and_then(Value::as_object).into_iter().flatten() {
            if let Some(sha) = sha.as_str().filter(|_| validRelPath(path)) {
                out.insert(path.clone(), sha.to_owned());
            }
        }
    }
    Some(out)
}
