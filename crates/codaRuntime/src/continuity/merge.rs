//! 手机是协调端。只在双端都确认之后推进该主机的基线；任意一步失败都可以从已落盘状态重新收敛。
use super::{
    document::*,
    store::{Index, Inventory, Version, stale},
    made::Files,
    transfer::{Command, Prefix, chunk, digest, fileStore, invalid},
    *,
};
use crate::{desktop::DesktopHost, turnError::turnError};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::{Arc, LazyLock, Mutex, PoisonError},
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
    peer: String,
    link: &'a dyn Link,
    cancel: CancellationToken,
    /// 当前会话最近一次失败的请求，只用于日志。
    failed: Mutex<Option<String>>,
}

#[derive(Clone, Copy, Debug)]
enum Side {
    Phone,
    Desktop,
}

impl Pair<'_> {
    async fn send(&self, side: Side, request: Command) -> Result<Vec<u8>, TurnError> {
        self.link.verify().await?;
        let step = request.name();
        let input = serde_json::to_value(request).map_err(turnError)?;
        let result = match side {
            Side::Desktop => self.link.fetch(input).await,
            Side::Phone => {
                exchange(
                    self.host.clone(),
                    self.peer.clone(),
                    self.cancel.clone(),
                    input,
                )
                .await
            }
        };
        if result.is_err() {
            *self.failed.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(format!("{side:?}/{step}"));
        }
        let result = result?;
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
                    prefix: None,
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
        self.blocks(side, bytes, false).await
    }
    async fn blocks(&self, side: Side, bytes: &[u8], file: bool) -> Result<String, TurnError> {
        if bytes.len() > transfer::maxSession || bytes.is_empty() {
            return Err(invalid());
        }
        for (i, part) in bytes.chunks(chunk).enumerate() {
            self.send(
                side,
                Command::Block {
                    offset: i * chunk,
                    data: STANDARD.encode(part),
                    file,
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
        self.deliver(to, doc, current, &source.key, &source.revision(), None)
            .await
    }

    /// 仅当接收端等于已确认基线、发送端保留相同可见前缀时发送尾部。接收端拿本机原件重算目标摘要。
    async fn forward(
        &self,
        key: &str,
        to: Side,
        prior: &Version,
        next: &Version,
        instances: (&str, &str),
    ) -> Result<bool, TurnError> {
        if next.count < prior.count || prior.members.is_some() != next.members.is_some() {
            return Ok(false);
        }
        let from = match to {
            Side::Desktop => Side::Phone,
            Side::Phone => Side::Desktop,
        };
        let raw = self
            .send(
                from,
                Command::Read {
                    key: key.to_owned(),
                    revision: next.revision.clone(),
                    path: None,
                    prefix: Some(Prefix {
                        other: instances.1.to_owned(),
                        revision: prior.revision.clone(),
                        count: prior.count,
                        messages: prior.messages.clone(),
                    }),
                },
            )
            .await?;
        let Some(doc) = serde_json::from_slice::<Option<Document>>(&raw).map_err(|_| invalid())?
        else {
            return Ok(false);
        };
        doc.validate()?;
        if doc.key != key
            || doc.lines.len() != next.count - prior.count
            || doc.members != next.members
            || doc.name != next.title
        {
            return Err(stale());
        }
        match self
            .deliver(
                to,
                &doc,
                None,
                key,
                &next.revision,
                Some((prior.revision.clone(), instances.0.to_owned())),
            )
            .await
        {
            Ok(()) => Ok(true),
            // 另一端丢失确认依据时，重新核对原版本并完整交换，不能跳过前缀验证。
            Err(error) if error.status.as_u16() == 409 => Ok(false),
            Err(error) => Err(error),
        }
    }

    async fn deliver(
        &self,
        to: Side,
        doc: &Document,
        current: Option<&Document>,
        sourceKey: &str,
        sourceRevision: &str,
        base: Option<(String, String)>,
    ) -> Result<(), TurnError> {
        let extension = base
            .as_ref()
            .map(|(_, sender)| (sourceRevision.to_owned(), sender.clone()));
        let expected = base
            .map(|(prior, _)| prior)
            .or_else(|| current.map(Document::revision));
        let from = match to {
            Side::Desktop => Side::Phone,
            Side::Phone => Side::Desktop,
        };
        let mut existing = current
            .into_iter()
            .flat_map(Document::paths)
            .collect::<HashSet<_>>();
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
            // 已丢失的旧附件仅带引用。接收端也要确认本机没有同名文件，不能拿其他内容填补。
            if file.digest.is_empty() {
                continue;
            }
            let bytes = self
                .send(
                    from,
                    Command::Read {
                        key: sourceKey.into(),
                        revision: sourceRevision.into(),
                        path: Some(path.into()),
                        prefix: None,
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
                expected,
                extension,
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
    ) -> Result<bool, TurnError> {
        if missing.missing.is_subset(&other.missing) {
            return Ok(false);
        }
        let mut restored = false;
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
                        prefix: None,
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
            restored = true;
        }
        Ok(restored)
    }

    async fn reconcile(
        &self,
        key: &str,
        phone: Option<&Version>,
        desktop: Option<&Version>,
        base: Option<&Version>,
        deletion: Option<&str>,
        instances: (&str, &str),
    ) -> Result<(Option<Version>, bool), TurnError> {
        if phone == desktop {
            return Ok((phone.cloned(), false));
        }
        // 旧游标不含原件可用性辅助证明。删除和单边传递仍以完整修订为准。
        let unchanged =
            |current: &Version| base.is_some_and(|prior| prior.revision == current.revision);
        match (phone, desktop) {
            (Some(v), None) | (None, Some(v)) => {
                let (from, to) = if phone.is_some() {
                    (Side::Phone, Side::Desktop)
                } else {
                    (Side::Desktop, Side::Phone)
                };
                if unchanged(v)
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
                if unchanged(left)
                    && self
                        .forward(key, Side::Phone, left, right, (instances.1, instances.0))
                        .await?
                {
                    return Ok((Some(right.clone()), false));
                }
                if unchanged(right)
                    && self
                        .forward(key, Side::Desktop, right, left, instances)
                        .await?
                {
                    return Ok((Some(left.clone()), false));
                }
                let local = self.view(Side::Phone, key, left).await?;
                let remote = self.view(Side::Desktop, key, right).await?;
                let files = local
                    .lines
                    .iter()
                    .flat_map(|line| &line.files)
                    .map(|file| (&file.path, &file.digest))
                    .collect::<BTreeMap<_, _>>();
                if remote
                    .lines
                    .iter()
                    .flat_map(|line| &line.files)
                    .any(|file| {
                        files
                            .get(&file.path)
                            .is_some_and(|digest| **digest != file.digest)
                    })
                {
                    return Err(stale());
                }
                let (next, conflict) = if unchanged(right) {
                    (local.clone(), false)
                } else if unchanged(left) {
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
                    let phoneIndex: Inventory =
                        serde_json::from_slice(&self.send(Side::Phone, Command::Index).await?)
                            .map_err(|_| invalid())?;
                    match phoneIndex.docs.get(&fork.key) {
                        None => self.copy(Side::Phone, &fork, None, &fork).await?,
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

/// 断线、限流或失权，继续下去也不会成功。
fn lost(error: &TurnError) -> bool {
    matches!(error.status.as_u16(), 401 | 403 | 429 | 502 | 503 | 504)
}

/// 把手机生成的文件补传到电脑。对话此时已经对齐，这里失败不影响对话，留到以后再传。
/// 不占同步锁，由调用方保证同一时间只有一个在传。
pub(crate) async fn sendFiles(
    host: Arc<DesktopHost>,
    account: &DesktopAccountSnapshot,
    device: &str,
    link: &dyn Link,
    batch: Files,
) -> Result<(), TurnError> {
    let data = storage(host.dataDir())?;
    let cancel = CancellationToken::new();
    let _drop = cancel.clone().drop_guard();
    let pair = Pair {
        host,
        peer: home::peer(account, device),
        link,
        cancel,
        failed: Mutex::new(None),
    };
    if batch.peer != pair.peer {
        return Ok(());
    }
    let name = format!("made{}", batch.cursor);
    let mut ledger: BTreeMap<String, made::Settled> = match data.read(&name, 16 * 1024 * 1024) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(e) if e.code() == "ENOENT" => BTreeMap::new(),
        Err(e) => return Err(turnError(e)),
    };
    for (key, revision) in batch.versions {
        let (host, id, prior) = (pair.host.clone(), key.clone(), ledger.get(&key).cloned());
        let looked =
            tokio::task::spawn_blocking(move || made::pending(&host, &id, &revision, prior.as_ref()))
                .await
                .map_err(turnError)?;
        let (found, mut settled, mut complete) = match looked {
            Ok(Some(found)) => found,
            Ok(None) => continue,
            Err(error) => {
                tracing::warn!(reason = %error.message, "读取手机生成的文件失败");
                continue;
            }
        };
        let sent = if found.is_empty() {
            Ok(true)
        } else {
            pair.sendFound(&key, found, &mut settled).await
        };
        complete &= matches!(sent, Ok(true));
        if !complete {
            // 已传完的不重传。版本留空，下次继续处理剩下的。
            settled.revision.clear();
        }
        ledger.insert(key, settled);
        data.write(
            &name,
            &serde_json::to_vec(&ledger).map_err(turnError)?,
            WriteMode::Atomic,
            None,
        )
        .map_err(turnError)?;
        match sent {
            Err(error) if lost(&error) => return Err(error),
            Err(error) => {
                pair.link.verify().await?;
                tracing::warn!(reason = %error.message, "手机生成的文件未能传到电脑");
            }
            Ok(_) => {}
        }
    }
    Ok(())
}

impl Pair<'_> {
    /// 返回是否全部处理完。单个文件失败只推迟它自己。
    async fn sendFound(
        &self,
        key: &str,
        found: Vec<made::Found>,
        settled: &mut made::Settled,
    ) -> Result<bool, TurnError> {
        let raw = self
            .send(
                Side::Desktop,
                Command::Offer {
                    key: key.to_owned(),
                    items: found.iter().map(|f| f.item.clone()).collect(),
                },
            )
            .await?;
        let answer: made::Answer = serde_json::from_slice(&raw).map_err(|_| invalid())?;
        let mut complete = true;
        for made::Found { item, place, stamp } in found {
            if answer.wanted.contains(&item.path) {
                match self.sendFile(key, &item.path, place).await {
                    Ok(()) => {}
                    Err(error) if lost(&error) => return Err(error),
                    Err(error) => {
                        // 切后台、解绑或换账号时连接已失效，不算这个文件的问题。
                        self.link.verify().await?;
                        tracing::warn!(reason = %error.message, "一个手机生成的文件稍后再传");
                        settled.wait(item.path);
                        complete = false;
                        continue;
                    }
                }
            } else if !answer.settled.contains(&item.path) {
                if answer.later.contains(&item.path) {
                    settled.wait(item.path);
                }
                complete = false;
                continue;
            }
            settled.files.insert(item.path, stamp);
        }
        Ok(complete)
    }

    async fn sendFile(&self, key: &str, path: &str, place: String) -> Result<(), TurnError> {
        let host = self.host.clone();
        let bytes = tokio::task::spawn_blocking(move || {
            fileStore(&host)?.read(&place, 100 * 1024 * 1024).map_err(turnError)
        })
        .await
        .map_err(turnError)?
        // 手机自己的读取错误不能当成接力失权。
        .map_err(|_| stale())?;
        let digest = self.blocks(Side::Desktop, &bytes, true).await?;
        self.send(
            Side::Desktop,
            Command::Place {
                key: key.to_owned(),
                path: path.to_owned(),
                digest,
            },
        )
        .await?;
        Ok(())
    }
}

/// 单个会话失败只会留在「待同步」，原因记进诊断日志。每轮同步都会重试，内容不变时不重复记录。
fn report(failures: BTreeMap<String, usize>) {
    static last: LazyLock<Mutex<BTreeMap<String, usize>>> = LazyLock::new(Mutex::default);
    let mut previous = last.lock().unwrap_or_else(PoisonError::into_inner);
    if *previous != failures {
        for (reason, count) in &failures {
            tracing::warn!(count, reason, "对话同步未完成");
        }
        *previous = failures;
    }
}

fn merge(phone: &Document, desktop: &Document, base: Option<&Version>) -> Option<Document> {
    let mut next = desktop.clone();
    if let Some(base) = base {
        let prefix = phone.lines.get(..base.count)?;
        if prefix != desktop.lines.get(..base.count)? {
            return None;
        }
        if hash(&prefix) != base.messages
            && (base.references.is_none() || referenceHash(prefix) != base.references)
        {
            return None;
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
    if base.is_none() && desktop.lines.is_empty() && !phone.lines.is_empty() {
        next.name = phone.name.clone();
    }
    next.lines = ordered(&phone.lines, &desktop.lines, next.members.is_some())?;
    Some(next)
}

// 两端相同的消息是顺序锚点。即使上次已写完一端、应答丢失，也只合并锚点之间的新内容。
// 单聊保持一次提问与后续回答相邻；群聊已有明确引用，按发生时间合并，两端各自的原顺序不变。
fn ordered(phone: &[Line], desktop: &[Line], room: bool) -> Option<Vec<Line>> {
    let known = desktop
        .iter()
        .enumerate()
        .map(|(i, m)| (m.id.as_str(), i))
        .collect::<BTreeMap<_, _>>();
    let mut lines = Vec::with_capacity(desktop.len().max(phone.len()));
    let (mut p, mut d) = (0, 0);
    for (i, item) in phone.iter().enumerate() {
        let Some(&j) = known.get(item.id.as_str()) else {
            continue;
        };
        if j < d || desktop[j] != *item {
            return None;
        }
        interleave(&mut lines, &phone[p..i], &desktop[d..j], room);
        lines.push(item.clone());
        p = i + 1;
        d = j + 1;
    }
    interleave(&mut lines, &phone[p..], &desktop[d..], room);
    Some(lines)
}

fn interleave(out: &mut Vec<Line>, mut phone: &[Line], mut desktop: &[Line], room: bool) {
    fn take(out: &mut Vec<Line>, rest: &mut &[Line], room: bool) {
        let n = if room {
            1
        } else {
            rest[1..]
                .iter()
                .position(|l| l.user)
                .map_or(rest.len(), |i| i + 1)
        };
        let (block, tail) = rest.split_at(n);
        out.extend_from_slice(block);
        *rest = tail;
    }
    let at = |line: &Line| chrono::DateTime::parse_from_rfc3339(&line.at).ok();
    while let (Some(a), Some(b)) = (phone.first(), desktop.first()) {
        let earlier = if !room && a.user != b.user {
            !a.user
        } else {
            (at(a), &a.id) < (at(b), &b.id)
        };
        if earlier {
            take(out, &mut phone, room)
        } else {
            take(out, &mut desktop, room)
        }
    }
    out.extend_from_slice(phone);
    out.extend_from_slice(desktop);
}

/// `only` 给出时只对齐这一个会话（改执行端前用），其余会话留给下一次完整同步。
/// 电脑能接收手机生成的文件时，另外返回要检查的会话，由调用方在放开同步锁之后上传。
pub(crate) async fn synchronize(
    host: Arc<DesktopHost>,
    account: &DesktopAccountSnapshot,
    device: &str,
    link: &dyn Link,
    only: Option<&str>,
) -> Result<(Value, Option<Files>), TurnError> {
    let _syncGuard = crate::continuity::syncLock().lock().await;
    let data = storage(host.dataDir())?;
    let peer = home::peer(account, device);
    let cancel = CancellationToken::new();
    let _drop = cancel.clone().drop_guard();
    let pair = Pair {
        host,
        peer,
        link,
        cancel,
        failed: Mutex::new(None),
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
    let mut keys = all
        .into_iter()
        .filter(|k| only.is_none_or(|only| only == k.as_str()))
        .collect::<Vec<_>>();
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
    let mut pendingKeys = Vec::new();
    let mut changedKeys = Vec::new();
    let mut conflicts = 0;
    let mut created = Vec::new();
    let mut dirty = false;
    let mut interrupted = None;
    let mut failures = BTreeMap::<String, usize>::new();
    for key in keys.into_iter().cloned().collect::<Vec<_>>() {
        if matches!(phone.get(&key), Some(None)) || matches!(desktop.get(&key), Some(None)) {
            let side = if matches!(phone.get(&key), Some(None)) {
                Side::Phone
            } else {
                Side::Desktop
            };
            *failures
                .entry(format!("{side:?} 会话暂不可读"))
                .or_default() += 1;
            pendingKeys.push(key);
            continue;
        }
        let p = get(&phone, &key);
        let d = get(&desktop, &key);
        let base = get(&saved, &key);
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
        // 单个角色的文件损坏或并发改动只挂起该项。鉴权失效、限流及断线仍终止整个连接。
        let result: Result<_, TurnError> = async {
            if let (Some(left), Some(right)) = (&p, &d) {
                // 补齐原件会改变版本，不能用补齐前的摘要确认。双方都没有原件时仍可正常合并文字。
                let phoneRepaired = pair.repair(Side::Phone, &key, left, right).await?;
                let desktopRepaired = pair.repair(Side::Desktop, &key, right, left).await?;
                if phoneRepaired || desktopRepaired {
                    changedKeys.push(key.clone());
                    return Err(stale());
                }
            }
            let (version, conflict) = pair
                .reconcile(
                    &key,
                    p.as_ref(),
                    d.as_ref(),
                    base.as_ref(),
                    deletion,
                    (&local.instance, &remote.instance),
                )
                .await?;
            if let Some(version) = &version {
                if p == d {
                    pair.view(Side::Desktop, &key, version).await?;
                    pair.view(Side::Phone, &key, version).await?;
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
            }
            Ok((version, conflict))
        }
        .await;
        match result {
            Ok((version, conflict)) => {
                if p != d {
                    changedKeys.push(key.clone());
                }
                if conflict {
                    conflicts += 1;
                }
                // 只有一端有的会话复制到另一端后，记下它最早来自哪一端，供会话一览判断执行端。
                if version.is_some() && p.is_none() != d.is_none() {
                    let side = if p.is_some() {
                        home::local
                    } else {
                        home::remote
                    };
                    created.push((key.clone(), side));
                }
                if let Some(version) = version {
                    saved.insert(key, Some(version));
                } else {
                    saved.remove(&key);
                }
                dirty = true;
            }
            Err(e) if matches!(e.status.as_u16(), 401 | 403 | 429 | 502 | 503 | 504) => {
                interrupted = Some(e);
                break;
            }
            Err(error) => {
                pair.link.verify().await?;
                let step = pair
                    .failed
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
                let step = step.as_deref().unwrap_or("核对");
                *failures
                    .entry(format!(
                        "{step} {} {}",
                        error.status.as_u16(),
                        error.message
                    ))
                    .or_default() += 1;
                pendingKeys.push(key);
            }
        }
    }
    report(failures);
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
    if !created.is_empty() {
        home::update(pair.host.dataDir(), &pair.peer, |homes| {
            for (key, side) in created {
                homes.origin.entry(key).or_insert_with(|| side.into());
            }
        })?;
    }
    if let Some(error) = interrupted {
        return Err(error);
    }
    // 群聊在手机上没有工具，不会生成文件。
    let files = remote.files.then(|| Files {
        peer: pair.peer.clone(),
        cursor,
        versions: saved
            .iter()
            .filter(|(key, _)| only.is_none_or(|only| only == key.as_str()))
            .filter(|(key, _)| !pendingKeys.contains(*key))
            .filter_map(|(key, version)| Some((key, version.as_ref()?)))
            .filter(|(_, version)| version.members.is_none())
            .map(|(key, version)| (key.clone(), version.revision.clone()))
            .collect(),
    });
    pair.link.verify().await?;
    let summary = json!(coda_contracts::ClientBotSync {
        changed: changedKeys.len() as i64,
        pending: pendingKeys.len() as i64,
        total: saved.len() as i64,
        missing_attachments: Some(
            saved
                .values()
                .flatten()
                .flat_map(|v| &v.missing)
                .collect::<BTreeSet<_>>()
                .len() as i64
        ),
        conflicts,
        changed_keys: changedKeys,
        pending_keys: pendingKeys
    });
    Ok((summary, files))
}
