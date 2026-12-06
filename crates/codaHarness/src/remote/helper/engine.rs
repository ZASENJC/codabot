//! 面向同步引擎的适配：把助手的 `list` / `stat` / `hash` / `watch` 转成引擎既有的数据结构。
//! 每个函数返回 `Option`：`None` 表示「本次不用助手」（未授权、未启动或失败），调用方继续走无代理方案；
//! 通道级故障会同时登记到 [`HelperHub`](super::HelperHub)，之后一段时间内不再尝试。

use super::super::RemoteHub;
use super::super::sync::model::{Entry, EntryKind};
use super::super::sync::names::validRelPath;
use super::super::sync::remoteScan::RemoteScan;
use super::super::sync::rules::RuleSet;
use super::super::syncApi::SyncFilter;
use super::session::{HelperError, HelperEvent, HelperSession};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::mpsc;

const listTimeout: Duration = Duration::from_secs(180);
const statTimeout: Duration = Duration::from_secs(120);
const hashTimeout: Duration = Duration::from_secs(300);
/// 每次哈希请求的路径数。
const hashChunk: usize = 2000;
/// 每次 `stat` 请求的路径数。
const statChunk: usize = 4000;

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

/// 助手回传的路径列表；与条目一样只收合法相对路径（助手输出视同远端不可信数据）。
fn strings(value: Option<&Value>) -> Vec<String> {
    value.and_then(Value::as_array).map(|list| list.iter().filter_map(Value::as_str).filter(|p| validRelPath(p)).map(str::to_owned).collect()).unwrap_or_default()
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
    let isGit = f.get("isGit").and_then(Value::as_bool).unwrap_or(false);
    Some(RemoteScan { entries, rules, ignoredDirs: strings(f.get("ignoredDirs")), isGit })
}

/// 按路径批量取状态（目录递归展开）；返回（存在的条目，已不存在的路径）。
pub(crate) async fn statViaHelper(hub: &RemoteHub, hostId: &str, root: &str, paths: &[String]) -> Option<(HashMap<String, Entry>, Vec<String>)> {
    let session = hub.helperSession(hostId).await?;
    let (mut entries, mut gone) = (HashMap::new(), Vec::new());
    for chunk in paths.chunks(statChunk) {
        let reply = ask(hub, hostId, &session, json!({"op": "stat", "root": root, "paths": chunk}), statTimeout).await?;
        entries.extend(decodeEntries(reply.fields.get("entries")));
        gone.extend(strings(reply.fields.get("gone")));
    }
    Some((entries, gone))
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

/// 运行中的助手监听；丢弃即停止接收（助手侧监听随会话存续）。
/// 刻意不持有会话：主人选择「不使用」或连接断开时会话被丢弃，事件队列随之关闭，监听循环才能结束。
pub(crate) struct HelperWatch {
    pub rx: mpsc::UnboundedReceiver<HelperEvent>,
}

/// 启动（或复用）某个根的助手监听。`Err` 带原因：助手可用但监听降级（如监听数不足）时调用方回退到无代理检测。
pub(crate) async fn watchViaHelper(hub: &RemoteHub, hostId: &str, root: &str, filter: &SyncFilter) -> Option<Result<HelperWatch, String>> {
    let session = hub.helperSession(hostId).await?;
    let (id, rx) = session.subscribe(root);
    let request = json!({"op": "watch", "root": root, "watchId": id, "rules": filter});
    match session.call(request, Vec::new(), Duration::from_secs(120)).await {
        Ok(reply) if reply.fields.get("degraded").and_then(Value::as_bool) == Some(true) => {
            let reason = reply.fields.get("reason").and_then(Value::as_str).unwrap_or("unknown");
            Some(Err(format!("远端 inotify 监听数不足（{reason}），改用无代理检测")))
        }
        Ok(_) => Some(Ok(HelperWatch { rx })),
        Err(HelperError::Remote { message, .. }) => Some(Err(format!("助手无法监听：{message}"))),
        Err(e) => {
            hub.helperNoteError(hostId, &e);
            None
        }
    }
}
