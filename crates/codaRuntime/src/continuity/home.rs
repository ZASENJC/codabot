//! 手机上每个会话的执行端：本机或远端（主工作机）。判定规则见[接力会话一览](../../../../docs/botRelaySessionsDesign.md)的 R-D3。
//! 记录只存在手机的接力目录里，按账号与电脑隔离。不改角色登记，也不进入合并的文档。
use super::{document::*, storage, transfer::digest};
use crate::{
    desktop::DesktopHost,
    history::roomMessage::{customGroupMsg, customGroupUser},
    turn::TurnError,
    turnError::turnError,
};
use coda_core::{
    desktopAccount::DesktopAccountSnapshot,
    storage::{ScopedFiles, WriteMode},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) const local: &str = "local";
pub(crate) const remote: &str = "remote";

/// `origin` 记录会话最早来自哪一端，`location` 记录用户手动改过的执行端。
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Homes {
    #[serde(default)]
    pub origin: BTreeMap<String, String>,
    #[serde(default)]
    pub location: BTreeMap<String, String>,
}

// 同步和会话一览都会改这份记录，写入很少，用进程内的一把锁串行读改写。
static writing: parking_lot::Mutex<()> = parking_lot::const_mutex(());

/// 与合并游标相同的账号加电脑标识。
pub(crate) fn peer(account: &DesktopAccountSnapshot, device: &str) -> String {
    digest(format!("{}:{device}", super::accountKey(account)).as_bytes())
}

fn name(peer: &str) -> String {
    format!("homes{peer}.json")
}

fn load(files: &ScopedFiles, peer: &str) -> Result<Homes, TurnError> {
    match files.read(&name(peer), 4 * 1024 * 1024) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
        Err(e) if e.code() == "ENOENT" => Ok(Homes::default()),
        Err(e) => Err(turnError(e)),
    }
}

pub(crate) fn read(data: &std::path::Path, peer: &str) -> Result<Homes, TurnError> {
    load(&storage(data)?, peer)
}

pub(crate) fn update<T>(
    data: &std::path::Path,
    peer: &str,
    change: impl FnOnce(&mut Homes) -> T,
) -> Result<T, TurnError> {
    let files = storage(data)?;
    let _guard = writing.lock();
    let mut homes = load(&files, peer)?;
    let result = change(&mut homes);
    homes
        .origin
        .retain(|key, side| validKey(key) && matches!(side.as_str(), local | remote));
    homes
        .location
        .retain(|key, side| validKey(key) && matches!(side.as_str(), local | remote));
    let bytes = serde_json::to_vec(&homes).map_err(turnError)?;
    files
        .write(&name(peer), &bytes, WriteMode::Atomic, None)
        .map_err(turnError)?;
    Ok(result)
}

/// 解绑或换电脑时清除这台电脑的记录。
pub(crate) fn forget(data: &std::path::Path, peer: &str) -> Result<(), TurnError> {
    let files = storage(data)?;
    let _guard = writing.lock();
    match files.remove(&name(peer), false) {
        Ok(()) => Ok(()),
        Err(e) if e.code() == "ENOENT" => Ok(()),
        Err(e) => Err(turnError(e)),
    }
}

/// 存量会话按手机副本的第一条消息判断来源：带同步来源标记说明它是从电脑写进来的。
/// 还没有消息时返回 `None`，下次再判断。
pub(crate) fn firstFromSync(host: &DesktopHost, file: &str) -> Option<bool> {
    let dir = host.openSessionsDirectorySync(host.botsDir()).ok()?;
    let view = dir.read(file).ok()?;
    let rows = view.work.branch(view.work.lastLeaf()).ok()?;
    let first = rows.iter().find(|row| {
        (row["type"] == "message"
            && matches!(row["message"]["role"].as_str(), Some("user" | "assistant")))
            || matches!(
                row["customType"].as_str(),
                Some(customGroupMsg | customGroupUser)
            )
    })?;
    let id = first["id"].as_str()?;
    Some(
        rows.iter()
            .any(|row| row["customType"] == "codaSyncOrigin" && row["data"]["messageId"] == id),
    )
}
