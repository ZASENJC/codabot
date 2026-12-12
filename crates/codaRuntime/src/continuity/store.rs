use super::{document::*, *};
use crate::{
    bot::registry::{self, BotMeta, BotRegistry},
    desktop::DesktopHost,
    history::{HistoryDirectory, Selection},
    turnError::turnError,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;

use crate::bot::avatar;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::collections::BTreeSet;

#[derive(Serialize, Deserialize)]
pub(super) struct Inventory {
    pub instance: String,
    pub removed: BTreeSet<String>,
    pub docs: Index,
}

pub(super) type Index = BTreeMap<String, Option<Version>>;

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Version {
    pub revision: String,
    pub count: usize,
    pub messages: String,
    pub missing: BTreeSet<String>,
    pub title: String,
    pub members: Option<Vec<String>>,
}
impl Document {
    pub fn version(&self) -> Version {
        Version {
            revision: self.revision(),
            missing: self
                .lines
                .iter()
                .flat_map(|l| &l.files)
                .filter(|f| f.digest.is_empty())
                .map(|f| f.path.clone())
                .collect(),
            count: self.lines.len(),
            messages: hash(&self.lines),
            title: self.name.clone(),
            members: self.members.clone(),
        }
    }
}

pub(super) fn stale() -> TurnError {
    TurnError::busy("对话正在变化，将在下一次同步时继续")
}
fn check(host: &DesktopHost, file: &str) -> Result<(), TurnError> {
    if host.hasActiveBotThreads(host.botsDir(), file) {
        return Err(stale());
    }
    Ok(())
}

fn inspectFiles(host: &DesktopHost, doc: &mut Document) -> Result<(), TurnError> {
    let root = transfer::fileStore(host)?;
    let mut seen = BTreeMap::new();
    for item in doc.lines.iter_mut().flat_map(|l| &mut l.files) {
        let digest = if let Some(cached) = seen.get(&item.path) {
            cached
        } else {
            let hash = match root.readStreaming(&item.path, |input| {
                use std::io::Read;
                let mut hash = Sha256::new();
                let bytes = std::io::copy(&mut input.take(100 * 1024 * 1024 + 1), &mut hash)?;
                Ok((bytes, format!("{:x}", hash.finalize())))
            }) {
                Ok((bytes, hash)) if (1..=100 * 1024 * 1024).contains(&bytes) => hash,
                Err(e) if e.code() == "ENOENT" => String::new(),
                _ => return Err(stale()),
            };
            seen.entry(item.path.clone()).or_insert(hash)
        };
        item.digest = digest.clone();
    }
    Ok(())
}

fn read(
    host: &DesktopHost,
    dir: &HistoryDirectory,
    reg: &BotRegistry,
    file: &str,
    meta: &BotMeta,
) -> Result<Document, TurnError> {
    let view = dir.read(file).map_err(turnError)?;
    if view.readonlyReason.is_some() || view.work.parentSession().is_some() {
        return Err(stale());
    }
    let mut doc =
        Document::project(reg, file, meta, &view.work, view.work.lastLeaf()).map_err(turnError)?;
    inspectFiles(host, &mut doc)?;
    doc.validate()?;
    Ok(doc)
}

// 默认会话文件和头部 ID 共同标识一份存储。登记丢失、重装或默认会话自愈都不得沿用删除基线。
pub(super) fn instance(host: &DesktopHost) -> Result<String, TurnError> {
    let reg = host.botRegistry().read()?;
    let file = fileFor(&reg, primary).ok_or_else(stale)?;
    let dir = host.openSessionsDirectorySync(host.botsDir())?;
    let view = dir.read(&file).map_err(turnError)?;
    let id = view
        .work
        .rows()
        .first()
        .and_then(|row| row["id"].as_str())
        .ok_or_else(stale)?;
    Ok(hash(&(file, id)))
}

pub(crate) fn recordRemoved(host: &DesktopHost, file: &str) -> Result<(), TurnError> {
    let scope = instance(host)?;
    let id = crate::botIdentity::storeId(file);
    let data = storage(host.dataDir())?;
    data.mkdir("removed", true).map_err(turnError)?;
    data.write(
        &format!("removed/{scope}{id}"),
        b"1",
        WriteMode::Atomic,
        None,
    )
    .map_err(turnError)
}

pub(super) fn index(host: &DesktopHost) -> Result<Inventory, TurnError> {
    let instance = instance(host)?;
    let reg = host.botRegistry().read()?;
    let data = storage(host.dataDir())?;
    data.mkdir("removed", true).map_err(turnError)?;
    let removed = data
        .list("removed")
        .map_err(turnError)?
        .into_iter()
        .filter_map(|f| f.name.strip_prefix(&instance).map(str::to_owned))
        .filter(|k| validKey(k))
        .collect();
    let dir = host.openSessionsDirectorySync(host.botsDir())?;
    let mut result = Index::new();
    for (file, meta) in &reg.bots {
        let id = key(&reg, file);
        let version = check(host, file)
            .and_then(|_| read(host, &dir, &reg, file, meta))
            .map(|doc| doc.version())
            .ok();
        if result.insert(id, version).is_some() {
            return Err(TurnError::bad("角色标识重复，已暂停合并"));
        }
    }
    Ok(Inventory {
        instance,
        removed,
        docs: result,
    })
}

pub(super) fn snapshot(
    host: &DesktopHost,
    id: &str,
    revision: &str,
) -> Result<Document, TurnError> {
    let reg = host.botRegistry().read()?;
    let file = fileFor(&reg, id).ok_or_else(stale)?;
    check(host, &file)?;
    let dir = host.openSessionsDirectorySync(host.botsDir())?;
    let mut doc = read(host, &dir, &reg, &file, &reg.bots[&file])?;
    if doc.revision() != revision {
        return Err(stale());
    }
    if let Some(path) = doc
        .seedAvatar
        .as_deref()
        .filter(|p| avatar::isCustomBotAvatar(p))
    {
        doc.avatarData = transfer::fileStore(host)?
            .read(path, avatar::maxBotAvatarBytes)
            .ok()
            .map(|b| STANDARD.encode(b));
    }
    Ok(doc)
}

fn localMembers(reg: &BotRegistry, doc: &Document) -> Result<Option<Vec<String>>, TurnError> {
    doc.members
        .as_ref()
        .map(|keys| {
            keys.iter()
                .map(|k| {
                    let file = fileFor(reg, k).ok_or_else(stale)?;
                    if reg.bots[&file].members.is_some() {
                        return Err(TurnError::bad("群聊不能包含群聊"));
                    }
                    Ok(file)
                })
                .collect()
        })
        .transpose()
}

pub(super) fn install(
    host: &DesktopHost,
    id: &str,
    expected: Option<&str>,
    next: Option<Document>,
    cancel: &CancellationToken,
) -> Result<(), TurnError> {
    if !validKey(id)
        || next.as_ref().is_some_and(|d| d.key != id)
        || (next.is_none() && (expected.is_none() || id == primary))
    {
        return Err(TurnError::bad("同步目标无效"));
    }
    if let Some(doc) = &next {
        doc.validate()?;
    }
    let dir = host.openSessionsDirectorySync(host.botsDir())?;
    let mut removed = None;
    host.botRegistry().update(|_, _, reg| {
        if cancel.is_cancelled() {
            return Err(stale());
        }
        let existing = fileFor(reg, id);
        if existing.is_some() != expected.is_some() {
            return Err(stale());
        }
        let members = next
            .as_ref()
            .map(|d| localMembers(reg, d))
            .transpose()?
            .flatten();
        if let Some(file) = existing {
            check(host, &file)?;
            if let Some(hub) = host.existingGroupRooms() {
                hub.evictIfIdle(&file)?;
            }
            let mut history = dir.take(&file, Selection::Last).map_err(turnError)?;
            let work = history.work().map_err(turnError)?;
            if work.parentSession().is_some()
                || !work.recovery(history.leaf()).map_err(turnError)?.is_empty()
            {
                return Err(stale());
            }
            let mut current =
                Document::project(reg, &file, &reg.bots[&file], &work, history.leaf())
                    .map_err(turnError)?;
            inspectFiles(host, &mut current)?;
            if Some(current.revision().as_str()) != expected || cancel.is_cancelled() {
                return Err(stale());
            }
            match next {
                None => {
                    // 撤下登记和会话入口，不级联删除设备上独立的工作目录、原生线程或共享附件。
                    if reg
                        .bots
                        .values()
                        .any(|m| m.members.as_ref().is_some_and(|list| list.contains(&file)))
                    {
                        return Err(stale());
                    }
                    history.setArchived(true).map_err(turnError)?;
                    registry::forgetBot(reg, &file);
                    removed = Some(file);
                }
                Some(doc) => {
                    if current.members.is_some() != members.is_some() {
                        return Err(stale());
                    }
                    history
                        .mergeMessages(|draft| {
                            doc.apply(reg, draft, Some(&current))?;
                            if cancel.is_cancelled() {
                                return Err(coda_kernel::KernelError("ABORTED"));
                            }
                            Ok(())
                        })
                        .map_err(turnError)?;
                    reg.bots.get_mut(&file).ok_or_else(stale)?.members = members;
                }
            }
        } else {
            let doc = next.ok_or_else(stale)?;
            let uid = id.strip_prefix("cd-").ok_or_else(stale)?;
            let file = format!("sync_{}_{}.jsonl", uuid::Uuid::new_v4().simple(), uid);
            if reg
                .bots
                .keys()
                .any(|f| crate::botIdentity::storeId(f) == id)
            {
                return Err(stale());
            }
            dir.createWith(&file, None, &[], |history| {
                doc.apply(reg, history, None)?;
                if cancel.is_cancelled() {
                    return Err(coda_kernel::KernelError("ABORTED"));
                }
                Ok(())
            })
            .map_err(turnError)?;
            let avatar = match doc.seedAvatar.as_deref() {
                Some(name) if registry::isBuiltinBotAvatarId(name) => Some(name.to_owned()),
                Some(name) if avatar::isCustomBotAvatar(name) && doc.avatarData.is_some() => {
                    let raw = avatar::decodeBotAvatarBase64(
                        doc.avatarData.as_deref().unwrap_or_default(),
                    )?;
                    let prepared = avatar::prepareCustomBotAvatar(raw, false)?;
                    if prepared.relativePath != name {
                        return Err(transfer::invalid());
                    }
                    avatar::writePreparedBotAvatar(host.botsDir(), &prepared)?;
                    Some(prepared.relativePath)
                }
                _ => None,
            };
            reg.bots.insert(
                file,
                BotMeta {
                    members,
                    persona: doc.seedPersona,
                    avatar,
                    ..Default::default()
                },
            );
        }
        Ok(())
    })?;
    if let Some(file) = removed {
        recordRemoved(host, &file)?;
    }
    Ok(())
}
