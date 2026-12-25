//! 手机上的 Coda 生成并在回复里链接的文件，在对话对齐之后补传到电脑。
//! 文件不进入对话的修订与摘要。旧版电脑不声明支持时不传，两端对话照常合并。
use super::{document::*, home::nativeLines, store::stale, transfer::fileStore, *};
use crate::{botIdentity::isBotStoreId, desktop::DesktopHost, turnError::turnError};
use coda_core::storage::{FileKind, FileMeta};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const maxFile: u64 = 100 * 1024 * 1024;
pub(super) const maxItems: usize = 200;

/// `path` 是两端通用的写法：`assets/`、`shared/` 开头的在 Coda 顶层目录，其余在角色的专属文件夹。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Item {
    pub path: String,
    pub digest: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Stamp {
    size: u64,
    modified: u64,
}

impl From<&FileMeta> for Stamp {
    fn from(meta: &FileMeta) -> Self {
        Self {
            size: meta.size,
            modified: meta.modifiedMs,
        }
    }
}

/// 手机记下每个会话已处理到的版本与文件，内容不变时下次只看文件时间。
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Settled {
    pub revision: String,
    pub files: BTreeMap<String, Stamp>,
    /// 传不过去的文件和下次再试的时间，避免每轮同步都重传。
    #[serde(default)]
    pub waiting: BTreeMap<String, i64>,
}

const retryAfter: i64 = 10 * 60 * 1000;

impl Settled {
    pub(super) fn wait(&mut self, path: String) {
        self.waiting
            .insert(path, chrono::Utc::now().timestamp_millis() + retryAfter);
    }
}

/// 电脑对清单的答复。`later` 暂时读不了，过一会再问。都没有列出的是电脑还不认识，下次同步就问。
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Answer {
    pub wanted: BTreeSet<String>,
    pub settled: BTreeSet<String>,
    pub later: BTreeSet<String>,
}

/// 对话对齐后待检查的会话和版本。上传较慢，在同步锁之外进行。
pub(crate) struct Files {
    /// 账号与电脑。排队期间换了电脑就作废。
    pub(super) peer: String,
    pub(super) cursor: String,
    pub(super) versions: BTreeMap<String, String>,
}

impl Files {
    /// 上一批还在传时，把新的一批并进来。
    pub(crate) fn merge(&mut self, next: Self) {
        if self.cursor == next.cursor {
            self.versions.extend(next.versions);
        } else {
            *self = next;
        }
    }
}

pub(super) struct Found {
    pub item: Item,
    pub place: String,
    pub stamp: Stamp,
}

fn decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(value) = raw
                .get(i + 1..i + 3)
                .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(value);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_owned())
}

/// 正文里 Markdown 链接与图片的目标。只求找全，是否可用由 `portable` 判断。
fn targets(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (at, _) in text.match_indices("](") {
        let rest = text[at + 2..].trim_start_matches(' ');
        let raw = if let Some(inner) = rest.strip_prefix('<') {
            inner.split(['>', '\n']).next().unwrap_or_default()
        } else {
            let mut depth = 0usize;
            let end = rest
                .char_indices()
                .find(|(_, c)| match c {
                    '(' => {
                        depth += 1;
                        false
                    }
                    ')' if depth > 0 => {
                        depth -= 1;
                        false
                    }
                    ')' | '\n' => true,
                    _ => false,
                })
                .map_or(rest.len(), |(i, _)| i);
            // 链接后面可以带引号标题。
            let body = &rest[..end];
            body.find(" \"").map_or(body, |i| &body[..i])
        };
        found.push(decode(
            raw.split(['?', '#']).next().unwrap_or_default().trim(),
        ));
    }
    found
}

/// 只接受会话自己的文件、生成结果与共享文件夹。隐藏目录、其他角色的文件夹和会被自动读作指令的文件不传。
fn portable(store: &str, raw: &str) -> Option<String> {
    let mut path = raw;
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    if !store.is_empty()
        && let Some(rest) = path.strip_prefix(store).and_then(|r| r.strip_prefix('/'))
    {
        path = rest;
    }
    let parts = path.split('/').collect::<Vec<_>>();
    let first = parts[0].to_ascii_lowercase();
    let name = parts[parts.len() - 1].to_ascii_lowercase();
    let home = matches!(first.as_str(), "assets" | "shared");
    let refused = path.is_empty()
        || path.len() > 1024
        || path.contains(['\\', ':', '\0'])
        || parts.iter().any(|p| p.is_empty() || p.starts_with('.'))
        || home && (parts.len() < 2 || parts[0] != first)
        || first == "skill"
        || isBotStoreId(&first)
        || path.starts_with("assets/chat/")
        || matches!(
            name.as_str(),
            "agents.md"
                | "agents.override.md"
                | "claude.md"
                | "claude.local.md"
                | "gemini.md"
                | "skill.md"
        );
    (!refused).then(|| path.to_owned())
}

fn homeScoped(path: &str) -> bool {
    path.starts_with("assets/") || path.starts_with("shared/")
}

fn linked<'a>(store: &str, lines: impl Iterator<Item = &'a Line>) -> BTreeSet<String> {
    lines
        .filter(|line| !line.user)
        .flat_map(|line| targets(&line.text))
        .filter_map(|raw| portable(store, &raw))
        .collect()
}

fn sha(files: &ScopedFiles, path: &str) -> Result<[u8; 32], TurnError> {
    files
        .readStreaming(path, |input| {
            let mut hash = Sha256::new();
            std::io::copy(input, &mut hash)?;
            Ok(hash.finalize().into())
        })
        .map_err(turnError)
}

fn hex(digest: &[u8; 32]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn stamp(files: &ScopedFiles, place: &str) -> Option<Stamp> {
    files
        .stat(place)
        .ok()
        .filter(|meta| meta.kind == FileKind::File && (1..=maxFile).contains(&meta.size))
        .map(|meta| Stamp::from(&meta))
}

fn places(store: &str, path: &str) -> [String; 2] {
    let own = format!("{store}/{path}");
    if homeScoped(path) {
        [path.to_owned(), own]
    } else {
        [own, path.to_owned()]
    }
}

/// 手机自己生成、还没有处理过的文件。返回空值表示和上次相比没有变化。
pub(super) fn pending(
    host: &DesktopHost,
    id: &str,
    revision: &str,
    prior: Option<&Settled>,
) -> Result<Option<(Vec<Found>, Settled, bool)>, TurnError> {
    let files = fileStore(host)?;
    let reg = host.botRegistry().read()?;
    let Some(file) = fileFor(&reg, id) else {
        return Ok(None);
    };
    let store = crate::botIdentity::storeId(&file);
    let locate = |path: &str| {
        places(&store, path)
            .into_iter()
            .find_map(|place| stamp(&files, &place).map(|s| (place, s)))
    };
    if let Some(prior) = prior
        && prior.revision == revision
        && prior
            .files
            .iter()
            .all(|(path, old)| locate(path).is_none_or(|(_, now)| now == *old))
    {
        return Ok(None);
    }
    let dir = host.openSessionsDirectorySync(host.botsDir())?;
    let view = dir.read(&file).map_err(turnError)?;
    let doc = Document::project(
        &reg,
        &file,
        &reg.bots[&file],
        &view.work,
        view.work.lastLeaf(),
    )
    .map_err(turnError)?;
    let native = nativeLines(&doc, &view.work);
    let mut settled = Settled {
        revision: revision.to_owned(),
        ..Default::default()
    };
    let now = chrono::Utc::now().timestamp_millis();
    // 默认角色在两端的文件夹名不同，带着文件夹名的链接在电脑上打不开，也不传。
    let own = if id == primary { "" } else { store.as_str() };
    let mut found = Vec::new();
    let mut complete = true;
    for path in linked(own, doc.lines.iter().filter(|l| native.contains(&l.id))) {
        let Some((place, stamp)) = locate(&path) else {
            continue;
        };
        if prior.and_then(|p| p.files.get(&path)) == Some(&stamp) {
            settled.files.insert(path, stamp);
            continue;
        }
        if let Some(at) = prior.and_then(|p| p.waiting.get(&path)).filter(|at| **at > now) {
            settled.waiting.insert(path, *at);
            complete = false;
            continue;
        }
        if found.len() == maxItems {
            complete = false;
            continue;
        }
        let Ok(digest) = sha(&files, &place) else {
            settled.wait(path);
            complete = false;
            continue;
        };
        let digest = hex(&digest);
        found.push(Found {
            item: Item { path, digest },
            place,
            stamp,
        });
    }
    // 小文件先传，不被大文件挡住。
    found.sort_by_key(|f| f.stamp.size);
    Ok(Some((found, settled, complete)))
}

/// 电脑端：核对对话里确有这个链接，返回写入位置。
pub(super) struct Target {
    files: ScopedFiles,
    store: String,
    linked: BTreeSet<String>,
}

type Received = BTreeMap<String, String>;

impl Target {
    pub(super) fn open(host: &DesktopHost, id: &str) -> Result<Self, TurnError> {
        if host.isMobile() {
            return Err(transfer::invalid());
        }
        let reg = host.botRegistry().read()?;
        let file = fileFor(&reg, id).ok_or_else(stale)?;
        let dir = host.openSessionsDirectorySync(host.botsDir())?;
        let view = dir.read(&file).map_err(turnError)?;
        let doc = Document::project(
            &reg,
            &file,
            &reg.bots[&file],
            &view.work,
            view.work.lastLeaf(),
        )
        .map_err(turnError)?;
        let store = crate::botIdentity::storeId(&file);
        Ok(Self {
            files: fileStore(host)?,
            linked: linked(&store, doc.lines.iter()),
            store,
        })
    }

    fn place(&self, path: &str) -> Option<String> {
        self.linked
            .contains(path)
            .then(|| places(&self.store, path)[0].clone())
    }

    /// 电脑上从没有过，或仍是上次从手机收到的原样，才需要传。用户或电脑改过、删掉的一律不动。
    pub(super) fn answer(&self, items: &[Item], received: &Received) -> Answer {
        let mut answer = Answer::default();
        for item in items {
            let Some(place) = self.place(&item.path) else {
                continue;
            };
            let known = received.get(&item.path);
            let needed = match self.files.stat(&place) {
                Err(e) if e.code() == "ENOENT" => known.is_none(),
                Ok(meta) if meta.kind == FileKind::File => match known {
                    Some(known) if *known != item.digest => match sha(&self.files, &place) {
                        Ok(current) => hex(&current) == *known,
                        Err(_) => {
                            answer.later.insert(item.path.clone());
                            continue;
                        }
                    },
                    _ => false,
                },
                // 位置被文件夹或链接占用，或路径在这个系统上无效。
                Ok(_) => false,
                Err(e) if matches!(e.code(), "EINVAL" | "EACCES") => false,
                Err(_) => {
                    answer.later.insert(item.path.clone());
                    continue;
                }
            };
            if needed {
                answer.wanted.insert(item.path.clone());
            } else {
                answer.settled.insert(item.path.clone());
            }
        }
        answer
    }

    /// 写入时再核对一次。期间被改过的文件保持原样，返回是否写入。
    pub(super) fn write(
        &self,
        path: &str,
        bytes: &[u8],
        received: &Received,
    ) -> Result<bool, TurnError> {
        let place = self.place(path).ok_or_else(transfer::invalid)?;
        if bytes.is_empty() || bytes.len() as u64 > maxFile {
            return Err(transfer::invalid());
        }
        if let Some((parent, _)) = place.rsplit_once('/') {
            self.files.mkdir(parent, true).map_err(turnError)?;
        }
        match self.files.write(&place, bytes, WriteMode::Exclusive, None) {
            Ok(()) => return Ok(true),
            Err(e) if e.code() == "EEXIST" => {}
            Err(e) => return Err(turnError(e)),
        }
        let Some(known) = received.get(path) else {
            return Ok(false);
        };
        let current = sha(&self.files, &place)?;
        if hex(&current) != *known {
            return Ok(false);
        }
        match self
            .files
            .write(&place, bytes, WriteMode::Atomic, Some(&current))
        {
            Ok(()) => Ok(true),
            Err(e) if e.code() == "ESTALE" => Ok(false),
            Err(e) => Err(turnError(e)),
        }
    }
}

pub(super) fn received(data: &ScopedFiles, name: &str) -> Result<Received, TurnError> {
    match data.read(name, 4 * 1024 * 1024) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
        Err(e) if e.code() == "ENOENT" => Ok(Received::new()),
        Err(e) => Err(turnError(e)),
    }
}
