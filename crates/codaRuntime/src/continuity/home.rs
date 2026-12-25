//! 手机上每个会话的执行端：本机或远端（主工作机）。判定规则见[接力会话一览](../../../../docs/botRelaySessionsDesign.md)的 R-D3。
//! 记录只存在手机的接力目录里，按账号与电脑隔离。不改角色登记，也不进入合并的文档。
use super::{document::*, storage, transfer::digest};
use crate::{
    desktop::DesktopHost,
    history::{
        WorkHistory,
        roomMessage::{customGroupMsg, customGroupUser},
    },
    turn::TurnError,
    turnError::turnError,
};
use coda_core::{
    desktopAccount::DesktopAccountSnapshot,
    storage::{ScopedFiles, WriteMode},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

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

/// 由本机生成的消息标识。合并可能把本机自己的消息重写到新分支，来源标识仍由原来那一行算出，原行保留在旧分支。
pub(super) fn nativeLines(doc: &Document, work: &WorkHistory) -> HashSet<String> {
    work.rows()
        .iter()
        .filter_map(|row| row["id"].as_str())
        .map(|row| hash(&(&doc.key, row)))
        .collect()
}

/// 手机生成的文件，原件在手机上，电脑上的一份由 [`super::made`] 补传。
/// `message` 是所点消息全文的 SHA-256。只有它对应手机自己生成的消息，才返回手机里的位置。
/// 还没同步过来的电脑消息查不到，电脑也有同样全文的消息时无法分辨，都不返回。
pub(crate) fn madeHere(
    host: &DesktopHost,
    id: &str,
    path: &str,
    message: &str,
) -> Result<Option<String>, TurnError> {
    if path.contains(['\\', '\0'])
        || path
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.'))
    {
        return Err(TurnError::bad("文件参数无效"));
    }
    let reg = host.botRegistry().read()?;
    let Some(file) = fileFor(&reg, id) else {
        return Ok(None);
    };
    let dir = host.openSessionsDirectorySync(host.botsDir())?;
    let view = dir.read(&file).map_err(turnError)?;
    let work = &view.work;
    let doc = Document::project(&reg, &file, &reg.bots[&file], work, work.lastLeaf())
        .map_err(turnError)?;
    let native = nativeLines(&doc, work);
    let (mut here, mut elsewhere) = (false, false);
    for line in doc.lines.iter().filter(|line| !line.user) {
        if digest(line.text.as_bytes()) == message {
            if native.contains(&line.id) {
                here = true;
            } else {
                elsewhere = true;
            }
        }
    }
    if !here || elsewhere {
        return Ok(None);
    }
    // 工具的相对路径以专属文件夹为准，附件、生成结果与共享文件夹在上一级。
    let store = crate::botIdentity::storeId(&file);
    let own = format!("{store}/{path}");
    let top = ["assets/", "shared/", "cd-"]
        .iter()
        .any(|p| path.starts_with(p));
    let places = if top {
        [path.to_owned(), own]
    } else {
        [own, path.to_owned()]
    };
    let files = super::transfer::fileStore(host)?;
    Ok(places.into_iter().find(|place| files.stat(place).is_ok()))
}
