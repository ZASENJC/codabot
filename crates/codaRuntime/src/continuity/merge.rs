//! 手机是协调端。只在双端都确认之后推进该主机的基线；任意一步失败都可以从已落盘状态重新收敛。
use super::{
    document::*,
    store::{Index, Inventory, Version, stale},
    transfer::{Command, chunk, digest, invalid},
    *,
};
use crate::{desktop::DesktopHost, turnError::turnError};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[async_trait::async_trait]
pub(crate) trait Link: Sync {
    async fn verify(&self) -> Result<(), TurnError>;
    async fn fetch(&self, request: Value) -> Result<Vec<u8>, TurnError>;
}

struct Pair<'a> {
    host: Arc<DesktopHost>,
    owner: String,
    peer: String,
    link: &'a dyn Link,
    cancel: CancellationToken,
}

#[derive(Clone, Copy)]
enum Side {
    Phone,
    Desktop,
}

impl Pair<'_> {
    async fn send(&self, side: Side, request: Command) -> Result<Vec<u8>, TurnError> {
        self.link.verify().await?;
        let input = serde_json::to_value(request).map_err(turnError)?;
        let result = match side {
            Side::Desktop => self.link.fetch(input).await?,
            Side::Phone => {
                exchange(
                    self.host.clone(),
                    self.owner.clone(),
                    self.peer.clone(),
                    self.cancel.clone(),
                    input,
                )
                .await?
            }
        };
        self.link.verify().await?;
        Ok(result)
    }
    async fn view(&self, side: Side, key: &str, version: &Version) -> Result<Document, TurnError> {
        let bytes = self
            .send(
                side,
                Command::Read {
                    key: key.into(),
                    revision: version.revision.clone(),
                    path: None,
                },
            )
            .await?;
        let doc: Document = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        doc.validate()?;
        if doc.key != key || &doc.version() != version {
            return Err(stale());
        }
        Ok(doc)
    }
    async fn stage(&self, side: Side, bytes: &[u8]) -> Result<String, TurnError> {
        if bytes.len() > transfer::maxSession || bytes.is_empty() {
            return Err(invalid());
        }
        for (i, part) in bytes.chunks(chunk).enumerate() {
            self.send(
                side,
                Command::Block {
                    offset: i * chunk,
                    data: STANDARD.encode(part),
                },
            )
            .await?;
        }
        Ok(digest(bytes))
    }
    async fn copy(
        &self,
        to: Side,
        doc: &Document,
        current: Option<&Document>,
        source: &Document,
    ) -> Result<(), TurnError> {
        if current.is_some_and(|d| d.revision() == doc.revision()) {
            return Ok(());
        }
        let from = match to {
            Side::Desktop => Side::Phone,
            Side::Phone => Side::Desktop,
        };
        let mut existing = current
            .into_iter()
            .flat_map(Document::paths)
            .collect::<HashSet<_>>();
        let revision = source.revision();
        for file in doc.lines.iter().flat_map(|l| &l.files) {
            let path = file.path.as_str();
            if !existing.insert(path) {
                if let Some(other) = current.and_then(|d| {
                    d.lines
                        .iter()
                        .flat_map(|l| &l.files)
                        .find(|f| f.path == path)
                }) && other.digest != file.digest
                {
                    return Err(stale());
                }
                continue;
            }
            let bytes = self
                .send(
                    from,
                    Command::Read {
                        key: source.key.clone(),
                        revision: revision.clone(),
                        path: Some(path.into()),
                    },
                )
                .await?;
            if digest(&bytes) != file.digest {
                return Err(stale());
            }
            let digest = self.stage(to, &bytes).await?;
            self.send(
                to,
                Command::Asset {
                    path: path.into(),
                    digest,
                },
            )
            .await?;
        }
        let bytes = serde_json::to_vec(doc).map_err(turnError)?;
        let digest = self.stage(to, &bytes).await?;
        self.send(
            to,
            Command::Apply {
                key: doc.key.clone(),
                expected: current.map(Document::revision),
                digest,
            },
        )
        .await?;
        Ok(())
    }

    async fn repair(
        &self,
        to: Side,
        key: &str,
        missing: &Version,
        other: &Version,
    ) -> Result<(), TurnError> {
        let from = match to {
            Side::Desktop => Side::Phone,
            Side::Phone => Side::Desktop,
        };
        let source = self.view(from, key, other).await?;
        for path in missing.missing.difference(&other.missing) {
            let Some(file) = source
                .lines
                .iter()
                .flat_map(|l| &l.files)
                .find(|f| f.path == *path)
            else {
                continue;
            };
            let bytes = self
                .send(
                    from,
                    Command::Read {
                        key: key.to_owned(),
                        revision: other.revision.clone(),
                        path: Some(path.clone()),
                    },
                )
                .await?;
            if digest(&bytes) != file.digest {
                return Err(stale());
            }
            let digest = self.stage(to, &bytes).await?;
            self.send(
                to,
                Command::Asset {
                    path: path.clone(),
                    digest,
                },
            )
            .await?;
        }
        Ok(())
    }

    async fn reconcile(
        &self,
        key: &str,
        phone: Option<&Version>,
        desktop: Option<&Version>,
        base: Option<&Version>,
        deletion: Option<&str>,
    ) -> Result<(Option<Version>, bool), TurnError> {
        if phone == desktop {
            return Ok((phone.cloned(), false));
        }
        match (phone, desktop) {
            (Some(v), None) | (None, Some(v)) => {
                let (from, to) = if phone.is_some() {
                    (Side::Phone, Side::Desktop)
                } else {
                    (Side::Desktop, Side::Phone)
                };
                if base == Some(v)
                    && key != primary
                    && let Some(other) = deletion
                {
                    self.send(
                        from,
                        Command::Remove {
                            key: key.into(),
                            revision: v.revision.clone(),
                            other: other.into(),
                        },
                    )
                    .await?;
                    return Ok((None, false));
                }
                // 删除与离线新增相撞时优先保住仍在写的一份，禁止把新消息当作已确认删除。
                let doc = self.view(from, key, v).await?;
                self.copy(to, &doc, None, &doc).await?;
                Ok((Some(v.clone()), base.is_some()))
            }
            (Some(left), Some(right)) => {
                let local = self.view(Side::Phone, key, left).await?;
                let remote = self.view(Side::Desktop, key, right).await?;
                let (next, conflict) = if base == Some(right) {
                    (local.clone(), false)
                } else if base == Some(left) {
                    (remote.clone(), false)
                } else if let Some(merged) = merge(&local, &remote, base) {
                    (merged, false)
                } else {
                    // 确定性的副本身份允许丢失确认后重新发现，原件仍留在手机直到电脑确认收到副本。
                    let mut fork = local.clone();
                    let bytes = Sha256::digest(format!("conflict:{}:{}", self.peer, left.revision));
                    let mut raw = [0u8; 16];
                    raw.copy_from_slice(&bytes[..16]);
                    fork.key = format!("cd-{}", Uuid::from_bytes(raw));
                    fork.name = format!(
                        "{}（冲突副本）",
                        local.name.chars().take(30).collect::<String>()
                    );
                    let index: Inventory =
                        serde_json::from_slice(&self.send(Side::Desktop, Command::Index).await?)
                            .map_err(|_| invalid())?;
                    match index.docs.get(&fork.key) {
                        None => self.copy(Side::Desktop, &fork, None, &local).await?,
                        Some(Some(v)) if v == &fork.version() => {}
                        _ => return Err(stale()),
                    }
                    (remote.clone(), true)
                };
                // 用两端原版本做 CAS。先给电脑补齐手机增量，再给手机补齐电脑增量。
                self.copy(Side::Desktop, &next, Some(&remote), &local)
                    .await?;
                self.copy(Side::Phone, &next, Some(&local), &next).await?;
                Ok((Some(next.version()), conflict))
            }
            (None, None) => Ok((None, false)),
        }
    }
}

fn merge(phone: &Document, desktop: &Document, base: Option<&Version>) -> Option<Document> {
    let mut next = desktop.clone();
    if let Some(base) = base {
        for doc in [phone, desktop] {
            if hash(&doc.lines.get(..base.count)?) != base.messages {
                return None;
            }
        }
        if desktop.name == base.title {
            next.name = phone.name.clone();
        } else if phone.name != base.title && phone.name != desktop.name {
            return None;
        }
        if desktop.members == base.members {
            next.members = phone.members.clone();
        } else if phone.members != base.members && phone.members != desktop.members {
            return None;
        }
    } else if phone.key != primary && phone.members != desktop.members {
        return None;
    }
    if desktop.lines.is_empty() && !phone.lines.is_empty() {
        next.name = phone.name.clone();
    }
    let known = desktop
        .lines
        .iter()
        .map(|m| (&m.id, m))
        .collect::<BTreeMap<_, _>>();
    for line in &phone.lines {
        match known.get(&line.id) {
            Some(old) if *old != line => return None,
            Some(_) => {}
            None => next.lines.push(line.clone()),
        }
    }
    Some(next)
}

pub(crate) async fn synchronize(
    host: Arc<DesktopHost>,
    account: &DesktopAccountSnapshot,
    device: &str,
    link: &dyn Link,
) -> Result<Value, TurnError> {
    let data = claim(host.dataDir(), account)?;
    let owner = accountKey(account);
    let peer = digest(format!("{owner}:{device}").as_bytes());
    let cancel = CancellationToken::new();
    let _drop = cancel.clone().drop_guard();
    let pair = Pair {
        host,
        owner,
        peer,
        link,
        cancel,
    };
    let local: Inventory = serde_json::from_slice(&pair.send(Side::Phone, Command::Index).await?)
        .map_err(|_| invalid())?;
    let remote: Inventory =
        serde_json::from_slice(&pair.send(Side::Desktop, Command::Index).await?)
            .map_err(|_| invalid())?;
    let cursor = format!(
        "sync{}.json",
        hash(&(&pair.peer, &local.instance, &remote.instance))
    );
    let phone = local.docs;
    let desktop = remote.docs;
    let mut saved: Index = match data.read(&cursor, 16 * 1024 * 1024) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| invalid())?,
        Err(e) if e.code() == "ENOENT" => Index::new(),
        Err(e) => return Err(turnError(e)),
    };
    if !phone.contains_key(primary) || !desktop.contains_key(primary) {
        return Err(stale());
    }
    let all = phone
        .keys()
        .chain(desktop.keys())
        .chain(saved.keys())
        .collect::<BTreeSet<_>>();
    let mut keys = all.into_iter().collect::<Vec<_>>();
    let get = |idx: &Index, k: &str| idx.get(k).cloned().flatten();
    // 创建普通成员在前，删除时先同步房间再移除成员。
    keys.sort_by_key(|k| {
        let prior = get(&saved, k);
        let p = get(&phone, k);
        let d = get(&desktop, k);
        let room = p
            .as_ref()
            .or(d.as_ref())
            .or(prior.as_ref())
            .is_some_and(|v| v.members.is_some());
        if !room && prior.is_some() && (p.is_none() || d.is_none()) {
            2
        } else {
            u8::from(room)
        }
    });
    let (mut changed, mut pending, mut conflicts) = (0, 0, 0);
    let mut dirty = false;
    for key in keys.into_iter().cloned().collect::<Vec<_>>() {
        if matches!(phone.get(&key), Some(None)) || matches!(desktop.get(&key), Some(None)) {
            pending += 1;
            continue;
        }
        let p = get(&phone, &key);
        let d = get(&desktop, &key);
        let base = get(&saved, &key);
        if p.as_ref().is_some_and(|v| !v.missing.is_empty())
            || d.as_ref().is_some_and(|v| !v.missing.is_empty())
        {
            if let (Some(left), Some(right)) = (&p, &d) {
                if !left.missing.is_empty() {
                    pair.repair(Side::Phone, &key, left, right).await?;
                }
                if !right.missing.is_empty() {
                    pair.repair(Side::Desktop, &key, right, left).await?;
                }
            }
            pending += 1;
            continue;
        }
        if p == d && p == base {
            continue;
        }
        let deletion = if p.is_none() && local.removed.contains(&key) {
            Some(local.instance.as_str())
        } else if d.is_none() && remote.removed.contains(&key) {
            Some(remote.instance.as_str())
        } else {
            None
        };
        let (version, conflict) = match pair
            .reconcile(&key, p.as_ref(), d.as_ref(), base.as_ref(), deletion)
            .await
        {
            Ok(result) => result,
            Err(e) if matches!(e.status.as_u16(), 401 | 403 | 429 | 502 | 503 | 504) => {
                return Err(e);
            }
            Err(_) => {
                pending += 1;
                continue;
            }
        };
        if let Some(version) = version {
            // 双方相同但游标缺失时，先显式交换版本，索引摘要本身不授予删除权限。
            if p == d {
                pair.view(Side::Desktop, &key, &version).await?;
                pair.view(Side::Phone, &key, &version).await?;
            }
            for (side, other) in [
                (Side::Phone, &remote.instance),
                (Side::Desktop, &local.instance),
            ] {
                pair.send(
                    side,
                    Command::Ack {
                        key: key.clone(),
                        revision: version.revision.clone(),
                        other: other.clone(),
                    },
                )
                .await?;
            }
            saved.insert(key, Some(version));
        } else {
            saved.remove(&key);
        }
        if p != d {
            changed += 1;
        }
        if conflict {
            conflicts += 1;
        }
        dirty = true;
    }
    if dirty {
        pair.link.verify().await?;
        data.write(
            &cursor,
            &serde_json::to_vec(&saved).map_err(turnError)?,
            WriteMode::Atomic,
            None,
        )
        .map_err(turnError)?;
    }
    Ok(json!({"changed":changed,"pending":pending,"conflicts":conflicts,"total":saved.len()}))
}
