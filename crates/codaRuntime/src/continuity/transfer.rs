//! 传输只识别角色标识、会话修订和当前消息已有的附件引用。上传片只写主机私有暂存区。
use super::{document::Document, store, *};
use crate::{desktop::DesktopHost, turnError::turnError};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(super) const chunk: usize = 512 * 1024;
pub(super) const maxSession: usize = 128 * 1024 * 1024;
const maxAsset: usize = 100 * 1024 * 1024;
static writes: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Prefix {
    pub other: String,
    pub revision: String,
    pub count: usize,
    pub messages: String,
}

// 仅存对端实例和确切修订的联合摘要。索引返回的条数和摘要不构成已接收历史的证明。
#[derive(Serialize, Deserialize)]
struct Confirmation {
    marker: String,
    count: usize,
    messages: String,
}

impl Confirmation {
    fn matches(&self, prefix: &Prefix) -> bool {
        self.marker == document::hash(&(&prefix.other, &prefix.revision))
            && self.count == prefix.count
            && self.messages == prefix.messages
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Command {
    Index,
    Read {
        key: String,
        revision: String,
        path: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        prefix: Option<Prefix>,
    },
    Block {
        offset: usize,
        data: String,
        /// 补传文件与对话同步可以同时进行，暂存区分开。
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        file: bool,
    },
    Asset {
        path: String,
        digest: String,
    },
    Ack {
        key: String,
        revision: String,
        other: String,
    },
    Remove {
        key: String,
        revision: String,
        other: String,
    },
    Apply {
        key: String,
        expected: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        extension: Option<(String, String)>,
        digest: String,
    },
    /// 手机列出自己生成的文件，电脑回复其中需要的路径。
    Offer {
        key: String,
        items: Vec<made::Item>,
    },
    /// 把刚暂存的内容写成角色文件夹里的文件。
    Place {
        key: String,
        path: String,
        digest: String,
    },
}

impl Command {
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Index => "Index",
            Self::Read { .. } => "Read",
            Self::Block { .. } => "Block",
            Self::Asset { .. } => "Asset",
            Self::Ack { .. } => "Ack",
            Self::Remove { .. } => "Remove",
            Self::Apply { .. } => "Apply",
            Self::Offer { .. } => "Offer",
            Self::Place { .. } => "Place",
        }
    }
}

fn staleAck() -> TurnError {
    TurnError::busy("双方尚未确认这个版本，无法移除对话")
}
pub(super) fn invalid() -> TurnError {
    TurnError::bad("设备同步数据无效，保留两端原内容")
}
pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn fileStore(host: &DesktopHost) -> Result<ScopedFiles, TurnError> {
    coda_core::lease::Leases::open(host.botsDir(), host.internalClient())
        .and_then(|l| l.scope(""))
        .map_err(turnError)
}

/// 目标附件冲突时保留原件。旧文件只允许与本次内容完全相同。
fn asset(files: &ScopedFiles, path: &str, bytes: &[u8]) -> Result<(), TurnError> {
    if !uploadPath(path) || bytes.is_empty() || bytes.len() > maxAsset {
        return Err(invalid());
    }
    files.mkdir("assets/chat", true).map_err(turnError)?;
    match files.write(path, bytes, WriteMode::Exclusive, None) {
        Ok(()) => Ok(()),
        Err(e) if e.code() == "EEXIST" => files
            .checkRevision(path, maxAsset, &Sha256::digest(bytes).into())
            .map_err(turnError),
        Err(e) => Err(turnError(e)),
    }
}

fn run(
    host: &DesktopHost,
    peer: &str,
    cancel: &CancellationToken,
    request: Command,
) -> Result<Vec<u8>, TurnError> {
    let data = storage(host.dataDir())?;
    if cancel.is_cancelled() {
        return Err(store::stale());
    }
    let record = |key: &str, kind: &str| -> Result<String, TurnError> {
        if !document::validKey(key) {
            return Err(invalid());
        }
        let scope = store::instance(host)?;
        Ok(format!("{kind}{}", document::hash(&(peer, key, scope))))
    };
    let confirmed = |key: &str, prefix: &Prefix| -> Result<bool, TurnError> {
        let name = record(key, "confirmed")?;
        Ok(data
            .read(&name, 512)
            .ok()
            .and_then(|v| serde_json::from_slice::<Confirmation>(&v).ok())
            .is_some_and(|proof| proof.matches(prefix)))
    };
    let stage = format!("part{}", digest(peer.as_bytes()));
    let fileStage = format!("file{}", digest(peer.as_bytes()));
    let load = |stage: &str, sha: &str, limit: usize| -> Result<Vec<u8>, TurnError> {
        let bytes = data.read(stage, limit).map_err(turnError)?;
        if sha != digest(&bytes) || cancel.is_cancelled() {
            return Err(invalid());
        }
        Ok(bytes)
    };
    match request {
        Command::Index => return serde_json::to_vec(&store::index(host)?).map_err(turnError),
        Command::Read {
            key,
            revision,
            path,
            prefix,
        } => {
            let mut doc = store::snapshot(host, &key, &revision)?;
            if let Some(path) = path {
                let item = doc
                    .lines
                    .iter()
                    .flat_map(|line| &line.files)
                    .find(|file| file.path == path)
                    .ok_or_else(invalid)?;
                if prefix.is_some() || item.digest.is_empty() {
                    return Err(invalid());
                }
                let bytes = fileStore(host)?.read(&path, maxAsset).map_err(turnError)?;
                if digest(&bytes) != item.digest {
                    return Err(store::stale());
                }
                return Ok(bytes);
            }
            if let Some(prefix) = prefix {
                let count = prefix.count;
                if !confirmed(&key, &prefix)?
                    || doc
                        .lines
                        .get(..count)
                        .is_none_or(|lines| document::hash(&lines) != prefix.messages)
                {
                    // 对方的历史有撤回、重发或分支变化，退回完整合并。前缀校验失败不发出确认依据。
                    return Ok(b"null".to_vec());
                }
                doc.lines.drain(..count);
                doc.seedPersona = None;
                doc.seedAvatar = None;
                doc.avatarData = None;
            }
            data.write(
                &record(&key, "offer")?,
                revision.as_bytes(),
                WriteMode::Atomic,
                None,
            )
            .map_err(turnError)?;
            return serde_json::to_vec(&doc).map_err(turnError);
        }
        Command::Block {
            offset,
            data: encoded,
            file,
        } => {
            let stage = if file { &fileStage } else { &stage };
            let bytes = STANDARD.decode(encoded).map_err(|_| invalid())?;
            if bytes.is_empty()
                || bytes.len() > chunk
                || offset.saturating_add(bytes.len()) > maxSession
            {
                return Err(invalid());
            }
            let mode = if offset == 0 {
                WriteMode::Atomic
            } else {
                if data.stat(stage).map_err(turnError)?.size != offset as u64 {
                    return Err(store::stale());
                }
                WriteMode::Append
            };
            data.write(stage, &bytes, mode, None).map_err(turnError)?;
        }
        Command::Asset { path, digest } => {
            asset(&fileStore(host)?, &path, &load(&stage, &digest, maxAsset)?)?;
            let _ = data.remove(&stage, false);
        }
        Command::Offer { key, items } => {
            if items.len() > made::maxItems {
                return Err(invalid());
            }
            let known = made::received(&data, &record(&key, "received")?)?;
            let answer = made::Target::open(host, &key)
                .map_err(|_| store::stale())?
                .answer(&items, &known);
            return serde_json::to_vec(&answer).map_err(turnError);
        }
        Command::Place { key, path, digest } => {
            let name = record(&key, "received")?;
            let mut known = made::received(&data, &name)?;
            let bytes = load(&fileStage, &digest, maxAsset)?;
            let _ = data.remove(&fileStage, false);
            // 单个文件没有权限或被占用，不能以失权状态返回，否则手机会断开接力。
            let written = made::Target::open(host, &key)
                .and_then(|target| target.write(&path, &bytes, &known))
                .map_err(|_| store::stale())?;
            if written {
                // 记下收到的内容，之后手机再改同一文件时，只在电脑没动过它时更新。
                known.insert(path, digest);
                data.write(
                    &name,
                    &serde_json::to_vec(&known).map_err(turnError)?,
                    WriteMode::Atomic,
                    None,
                )
                .map_err(turnError)?;
            }
        }
        Command::Ack {
            key,
            revision,
            other,
        } => {
            if data.read(&record(&key, "offer")?, 128).map_err(turnError)? != revision.as_bytes()
                || other.len() != 64
            {
                return Err(staleAck());
            }
            let version = store::snapshot(host, &key, &revision)?.version();
            let confirmation = Confirmation {
                marker: document::hash(&(other, revision)),
                count: version.count,
                messages: version.messages,
            };
            data.write(
                &record(&key, "confirmed")?,
                &serde_json::to_vec(&confirmation).map_err(turnError)?,
                WriteMode::Atomic,
                None,
            )
            .map_err(turnError)?;
        }
        Command::Remove {
            key,
            revision,
            other,
        } => {
            let marker = record(&key, "confirmed")?;
            let expected = document::hash(&(other, &revision));
            if !data.read(&marker, 512).is_ok_and(|bytes| {
                // 旧版的整段确认只可用于原版删除，没有前缀证据时不走增量。
                bytes == expected.as_bytes()
                    || serde_json::from_slice::<Confirmation>(&bytes)
                        .is_ok_and(|saved| saved.marker == expected)
            }) {
                return Err(staleAck());
            }
            store::install(host, &key, Some(&revision), None, cancel)?;
            let _ = data.remove(&marker, false);
        }
        Command::Apply {
            key,
            expected,
            extension,
            digest: sha,
        } => {
            let bytes = load(&stage, &sha, maxSession)?;
            let mut doc: Document = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            doc.validate()?;
            if doc.key != key {
                return Err(invalid());
            }
            let files = fileStore(host)?;
            for item in doc.lines.iter().flat_map(|l| &l.files) {
                if item.digest.is_empty() {
                    if files.stat(&item.path).is_err_and(|e| e.code() == "ENOENT") {
                        continue;
                    }
                    return Err(store::stale());
                }
                let bytes = files.read(&item.path, maxAsset).map_err(turnError)?;
                if bytes.is_empty() || digest(&bytes) != item.digest {
                    return Err(invalid());
                }
            }
            if let Some((target, other)) = extension {
                let prior = expected.as_deref().ok_or_else(invalid)?;
                let mut base = store::snapshot(host, &key, prior)?;
                if !confirmed(
                    &key,
                    &Prefix {
                        other,
                        revision: prior.to_owned(),
                        count: base.lines.len(),
                        messages: document::hash(&base.lines),
                    },
                )? {
                    return Err(staleAck());
                }
                base.lines.append(&mut doc.lines);
                doc.lines = base.lines;
                if target != doc.revision() {
                    return Err(store::stale());
                }
            }
            let revision = doc.revision();
            store::install(host, &key, expected.as_deref(), Some(doc), cancel)?;
            data.write(
                &record(&key, "offer")?,
                revision.as_bytes(),
                WriteMode::Atomic,
                None,
            )
            .map_err(turnError)?;
            let _ = data.remove(&stage, false);
        }
    }
    Ok(b"{}".to_vec())
}

pub(crate) async fn exchange(
    host: Arc<DesktopHost>,
    peer: String,
    cancel: CancellationToken,
    body: serde_json::Value,
) -> Result<Vec<u8>, TurnError> {
    let request: Command = serde_json::from_value(body).map_err(|_| invalid())?;
    let guard = writes.lock().await;
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        run(&host, &peer, &cancel, request)
    })
    .await
    .map_err(turnError)?
}
