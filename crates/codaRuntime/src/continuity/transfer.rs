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
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Command {
    Index,
    Read {
        key: String,
        revision: String,
        path: Option<String>,
    },
    Block {
        offset: usize,
        data: String,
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
        digest: String,
    },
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
    owner: &str,
    peer: &str,
    cancel: &CancellationToken,
    request: Command,
) -> Result<Vec<u8>, TurnError> {
    let data = storage(host.dataDir())?;
    if data.read("owner", 128).map_err(turnError)? != owner.as_bytes() || cancel.is_cancelled() {
        return Err(store::stale());
    }
    let record = |key: &str, kind: &str| -> Result<String, TurnError> {
        if !document::validKey(key) {
            return Err(invalid());
        }
        let scope = store::instance(host)?;
        Ok(format!("{kind}{}", document::hash(&(peer, key, scope))))
    };
    let stage = format!("part{}", digest(peer.as_bytes()));
    let load = |sha: &str, limit: usize| -> Result<Vec<u8>, TurnError> {
        let bytes = data.read(&stage, limit).map_err(turnError)?;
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
        } => {
            let doc = store::snapshot(host, &key, &revision)?;
            if let Some(path) = path {
                if !doc.paths().any(|p| p == path) {
                    return Err(invalid());
                }
                return fileStore(host)?.read(&path, maxAsset).map_err(turnError);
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
        } => {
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
                if data.stat(&stage).map_err(turnError)?.size != offset as u64 {
                    return Err(store::stale());
                }
                WriteMode::Append
            };
            data.write(&stage, &bytes, mode, None).map_err(turnError)?;
        }
        Command::Asset { path, digest } => {
            asset(&fileStore(host)?, &path, &load(&digest, maxAsset)?)?;
            let _ = data.remove(&stage, false);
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
            store::snapshot(host, &key, &revision)?;
            let marker = document::hash(&(other, revision));
            data.write(
                &record(&key, "confirmed")?,
                marker.as_bytes(),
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
            if !data
                .read(&marker, 128)
                .is_ok_and(|bytes| bytes == document::hash(&(other, &revision)).as_bytes())
            {
                return Err(staleAck());
            }
            store::install(host, &key, Some(&revision), None, cancel)?;
            let _ = data.remove(&marker, false);
        }
        Command::Apply {
            key,
            expected,
            digest: sha,
        } => {
            let bytes = load(&sha, maxSession)?;
            let doc: Document = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            doc.validate()?;
            let files = fileStore(host)?;
            for item in doc.lines.iter().flat_map(|l| &l.files) {
                let bytes = files.read(&item.path, maxAsset).map_err(turnError)?;
                if bytes.is_empty() || digest(&bytes) != item.digest {
                    return Err(invalid());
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
    owner: String,
    peer: String,
    cancel: CancellationToken,
    body: serde_json::Value,
) -> Result<Vec<u8>, TurnError> {
    let request: Command = serde_json::from_value(body).map_err(|_| invalid())?;
    let guard = writes.lock().await;
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        run(&host, &owner, &peer, &cancel, request)
    })
    .await
    .map_err(turnError)?
}
