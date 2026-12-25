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
    /// 能接收手机生成的文件。旧版电脑没有这一项。
    #[serde(default)]
    pub files: bool,
}

pub(super) type Index = BTreeMap<String, Option<Version>>;

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Version {
    pub revision: String,
    pub count: usize,
    pub messages: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub references: Option<String>,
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
            references: referenceHash(&self.lines),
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
    if view.readonlyReason.is_some() || view.work.parentSession().is_some() || view.work.archived()
    {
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
    let id = dir.syncIdentity(&file).map_err(turnError)?;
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

// 缓存里没有原文和附件字节。只用于索引的相等性提示，读取、确认、覆盖与移除仍核对完整投影。
use coda_core::storage::FileMeta;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct IndexCache(parking_lot::Mutex<BTreeMap<String, std::sync::Arc<Cached>>>);
struct Cached {
    observed: Instant,
    identity: String,
    stamp: FileMeta,
    assets: BTreeMap<String, Option<FileMeta>>,
    version: Version,
}

fn assetStamp(files: &ScopedFiles, path: &str) -> Result<Option<FileMeta>, TurnError> {
    match files.stat(path) {
        Ok(stamp) => Ok(Some(stamp)),
        Err(error) if error.code() == "ENOENT" => Ok(None),
        Err(error) => Err(turnError(error)),
    }
}

fn indexEntry(
    host: &DesktopHost,
    dir: &HistoryDirectory,
    reg: &BotRegistry,
    file: &str,
    meta: &BotMeta,
    instance: &str,
) -> Result<Version, TurnError> {
    let identity = hash(&(instance, meta));
    let cached = host.continuityIndex.0.lock().get(file).cloned();
    let stamp = dir.syncStamp(file);
    let files = transfer::fileStore(host)?;
    if let (Some(item), Some(current)) = (cached, stamp.as_ref())
        && item.identity == identity
        && &item.stamp == current
        && item.observed.elapsed() < Duration::from_secs(120)
        && item
            .assets
            .iter()
            .all(|(path, prior)| assetStamp(&files, path).is_ok_and(|s| s == *prior))
    {
        return Ok(item.version.clone());
    }
    let doc = read(host, dir, reg, file, meta)?;
    let version = doc.version();
    if let Some(stamp) = stamp
        && dir.syncStamp(file).as_ref() == Some(&stamp)
        && let Some(assets) = doc
            .paths()
            .map(|path| {
                let item = assetStamp(&files, path).ok()?;
                (item.is_none() == version.missing.contains(path)).then(|| (path.to_owned(), item))
            })
            .collect::<Option<BTreeMap<_, _>>>()
    {
        host.continuityIndex.0.lock().insert(
            file.to_owned(),
            std::sync::Arc::new(Cached {
                identity,
                stamp,
                assets,
                observed: Instant::now(),
                version: version.clone(),
            }),
        );
    } else {
        host.continuityIndex.0.lock().remove(file);
    }
    Ok(version)
}

/// 旧版列表按会话文件枚举，个别可见单聊没有角色条目。仅认领现有可写的独立对话。
fn legacySolo(host: &DesktopHost, dir: &HistoryDirectory, file: &str) -> bool {
    use crate::history::roomMessage::{customGroupMsg, customGroupSummary, customGroupUser};
    if file.starts_with("sync_") || check(host, file).is_err() || dir.syncStamp(file).is_none() {
        return false;
    }
    let Ok(view) = dir.read(file) else {
        return false;
    };
    let work = &view.work;
    if view.readonlyReason.is_some()
        || work.parentSession().is_some()
        || work.archived()
        || work.subAgentInfo().is_some()
        || work.rows().iter().any(|row| {
            matches!(
                row["customType"].as_str(),
                Some(customGroupMsg | customGroupSummary | customGroupUser | "codaSyncOrigin")
            )
        })
    {
        return false;
    }
    let leaf = work.lastLeaf();
    work.recovery(leaf).is_ok_and(|entries| entries.is_empty())
        && work.detail(file, leaf).is_ok_and(|detail| {
            detail["messages"].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|row| row["role"] == "user" || row["role"] == "assistant")
            })
        })
}

fn registerLegacy(
    host: &DesktopHost,
    dir: &HistoryDirectory,
    reg: BotRegistry,
    removed: &BTreeSet<String>,
) -> Result<BotRegistry, TurnError> {
    let candidates = crate::desktop::reads::candidateFiles(host.botsDir())?
        .into_iter()
        .filter(|file| {
            !reg.bots.contains_key(file) && !removed.contains(&crate::botIdentity::storeId(file))
        })
        .filter(|file| legacySolo(host, dir, file))
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return Ok(reg);
    }
    // 在登记锁内重读候选项，不能覆盖并发创建的角色，也不恢复删除后的条目。
    let (_, current) = host.botRegistry().update(|_, _, registry| {
        for file in candidates {
            let id = crate::botIdentity::storeId(&file);
            if !registry
                .bots
                .keys()
                .any(|known| crate::botIdentity::storeId(known) == id)
                && legacySolo(host, dir, &file)
            {
                registry.bots.insert(file, BotMeta::default());
            }
        }
        Ok(())
    })?;
    Ok(current)
}

/// 手机清理本机历史后，旧版会留下没有会话文件的角色登记，每轮都读不出来，电脑上的内容也补不下来。
/// 只撤下登记，不写删除标记，电脑仍有的角色会在本轮重新复制。
fn dropAbsent(
    host: &DesktopHost,
    dir: &HistoryDirectory,
    reg: BotRegistry,
) -> Result<BotRegistry, TurnError> {
    let absent = |reg: &BotRegistry| {
        reg.bots
            .iter()
            .filter(|(file, meta)| {
                meta.isDefault != Some(true) && check(host, file).is_ok() && dir.absent(file)
            })
            .map(|(file, _)| file.clone())
            .collect::<Vec<_>>()
    };
    if !host.isMobile() || absent(&reg).is_empty() {
        return Ok(reg);
    }
    let (count, current) = host.botRegistry().update(|_, _, registry| {
        let files = absent(registry);
        for file in &files {
            registry::forgetBot(registry, file);
        }
        Ok(files.len())
    })?;
    tracing::info!(count, "撤下没有会话文件的角色登记");
    Ok(current)
}

pub(super) fn index(host: &DesktopHost) -> Result<Inventory, TurnError> {
    let (primaryFile, reg) = host.botRegistry().ensureDefaultBot(|home| {
        host.createBotSessionSync(home, registry::defaultCodaName(), None)
    })?;
    let dir = host.openSessionsDirectorySync(host.botsDir())?;
    let instance = hash(&(
        &primaryFile,
        dir.syncIdentity(&primaryFile).map_err(turnError)?,
    ));
    let data = storage(host.dataDir())?;
    data.mkdir("removed", true).map_err(turnError)?;
    let removed = data
        .list("removed")
        .map_err(turnError)?
        .into_iter()
        .filter_map(|f| f.name.strip_prefix(&instance).map(str::to_owned))
        .filter(|k| validKey(k))
        .collect();
    let reg = dropAbsent(host, &dir, reg)?;
    let reg = registerLegacy(host, &dir, reg, &removed)?;
    let mut result = Index::new();
    host.continuityIndex
        .0
        .lock()
        .retain(|file, _| reg.bots.contains_key(file));
    for (file, meta) in &reg.bots {
        let id = key(&reg, file);
        let version = check(host, file)
            .and_then(|_| indexEntry(host, &dir, &reg, file, meta, &instance))
            .ok();
        if result.insert(id, version).is_some() {
            return Err(TurnError::bad("角色标识重复，已暂停合并"));
        }
    }
    Ok(Inventory {
        instance,
        removed,
        docs: result,
        files: !host.isMobile(),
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
                    let Some(file) = fileFor(reg, k) else {
                        // 原群聊允许已经离开的角色保留旧消息。这里不创建角色，成员名册仍只接纳在册者。
                        let uid = k.strip_prefix("cd-").ok_or_else(stale)?;
                        return Ok(format!("removed_{uid}.jsonl"));
                    };
                    if reg.bots[&file].members.is_some() {
                        return Err(TurnError::bad("群聊不能包含群聊"));
                    }
                    Ok(file)
                })
                .collect()
        })
        .transpose()
}

// 在临时内存树上重读一次展示投影。不能无损还原时保留原档，不把异常投影发布成新的同步版本。
fn applyProjection(
    reg: &BotRegistry,
    file: &str,
    members: &Option<Vec<String>>,
    history: &mut crate::history::History,
    doc: &Document,
    current: Option<&Document>,
    cancel: &CancellationToken,
) -> crate::history::Result<()> {
    doc.apply(reg, history, current)?;
    let meta = BotMeta {
        members: members.clone(),
        ..Default::default()
    };
    let mut actual = Document::project(reg, file, &meta, &history.work()?, history.leaf())?;
    let digests = doc
        .lines
        .iter()
        .flat_map(|line| &line.files)
        .map(|file| (&file.path, &file.digest))
        .collect::<BTreeMap<_, _>>();
    for file in actual.lines.iter_mut().flat_map(|line| &mut line.files) {
        if let Some(digest) = digests.get(&file.path) {
            file.digest = (*digest).clone();
        }
    }
    if actual.revision() != doc.revision() {
        return Err(coda_kernel::KernelError("ESTALE"));
    }
    if cancel.is_cancelled() {
        return Err(coda_kernel::KernelError("ABORTED"));
    }
    Ok(())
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
    let mut affected = Vec::new();
    // 释放房间写者会刷新其成员表，不能在 bots.json 写锁内反向请求同一个读锁。
    let observed = fileFor(&host.botRegistry().read()?, id);
    if let (Some(hub), Some(file)) = (host.existingGroupRooms(), observed.as_deref()) {
        hub.evictIfIdle(file)?;
    }
    host.botRegistry().update(|_, _, reg| {
        if cancel.is_cancelled() {
            return Err(stale());
        }
        let existing = fileFor(reg, id);
        if let Some(file) = &existing {
            host.continuityIndex.0.lock().remove(file);
        }
        if existing != observed || existing.is_some() != expected.is_some() {
            return Err(stale());
        }
        let members = next
            .as_ref()
            .map(|d| localMembers(reg, d))
            .transpose()?
            .flatten();
        if let Some(file) = existing {
            check(host, &file)?;
            if host
                .existingGroupRooms()
                .is_some_and(|hub| hub.isGroupActive(&file) || hub.isMemberActiveAnywhere(&file))
            {
                return Err(stale());
            }
            affected.push(file.clone());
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
                            applyProjection(
                                reg,
                                &file,
                                &members,
                                draft,
                                &doc,
                                Some(&current),
                                cancel,
                            )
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
            if members.is_none() {
                for (room, meta) in &mut reg.bots {
                    if let Some(list) = &mut meta.members {
                        for member in list
                            .iter_mut()
                            .filter(|name| crate::botIdentity::storeId(name) == id)
                        {
                            if host
                                .existingGroupRooms()
                                .is_some_and(|hub| hub.isGroupActive(room))
                            {
                                return Err(stale());
                            }
                            *member = file.clone();
                            affected.push(room.clone());
                        }
                    }
                }
            }
            dir.createWith(&file, None, &[], |history| {
                applyProjection(reg, &file, &members, history, &doc, None, cancel)
            })
            .map_err(turnError)?;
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
    if let Some(hub) = host.existingGroupRooms() {
        for file in affected {
            hub.notifyRosterOrConfigChanged(&file);
        }
    }
    if let Some(file) = removed {
        recordRemoved(host, &file)?;
    } else if expected.is_none() {
        // 删除与离线新增相撞后，重新登记的角色不能继承早先那一代的删除标记。
        let data = storage(host.dataDir())?;
        let scope = instance(host)?;
        if let Err(e) = data.remove(&format!("removed/{scope}{id}"), false)
            && e.code() != "ENOENT"
        {
            return Err(turnError(e));
        }
    }
    Ok(())
}
