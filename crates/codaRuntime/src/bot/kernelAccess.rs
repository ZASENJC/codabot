//! 单聊分享授权按 Bot 身份和渠道独立保存。管理入口只支持查看与撤回，首次授权只由当前回合答卡写入。
use crate::{harnessAccess::hashToken, turn::TurnError, turnError::turnError};
use coda_contracts::ClientKernelAccess;
use coda_core::storage::{FileKind, ScopedFiles};

use uuid::Uuid;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Consent {
    version: u8,
    attachments: bool,
    modules: bool,
    #[serde(default)]
    id: Uuid,
}

/// 早先版本没有代次。新决定即使渠道和设备相同，也不能被旧确认框撤回。
pub(crate) fn grantId(bytes: &[u8]) -> Option<Uuid> {
    let saved: Consent = serde_json::from_slice(bytes).ok()?;
    (saved.version == 3 && saved.attachments && saved.modules).then_some(saved.id)
}

pub(crate) fn remember(root: &ScopedFiles, file: &str) -> anyhow::Result<()> {
    let consent = Consent {
        version: 3,
        attachments: true,
        modules: true,
        id: Uuid::new_v4(),
    };
    root.write(
        file,
        &serde_json::to_vec(&consent)?,
        coda_core::storage::WriteMode::Atomic,
        None,
    )?;
    Ok(())
}

pub(crate) const channels: [&str; 3] = ["codex", "codexCoda", "agy"];

pub(crate) fn directory(file: &str, session: &str) -> String {
    format!("botKernels/{}", hashToken(&format!("{file}:{session}")))
}

pub(crate) fn grantName(kernel: &str, peer: Option<&str>) -> String {
    format!("{kernel}{}.json", peer.map(hashToken).unwrap_or_default())
}

fn belongs(name: &str, kernel: &str) -> bool {
    name.strip_prefix(kernel)
        .and_then(|rest| rest.strip_suffix(".json"))
        .is_some_and(|key| {
            key.is_empty() || key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
        })
}

pub(crate) fn inspect(
    data: &std::path::Path,
    folder: &str,
    forget: Option<(&str, &str)>,
) -> Result<Vec<ClientKernelAccess>, TurnError> {
    let root = ScopedFiles::openUnleased(data).map_err(turnError)?;
    let entries = match root.list(folder) {
        Ok(entries) => entries,
        Err(error) if error.code() == "ENOENT" => Vec::new(),
        Err(error) => return Err(turnError(error)),
    };
    let codex = coda_harness::codex::binary::resolveCodexBinary("").is_ok();
    let agy = coda_harness::acp::agy::resolveAgyBinary("").is_ok();
    let mut result = Vec::new();
    for channel in channels {
        let mut saved = Vec::new();
        for entry in &entries {
            if entry.kind == FileKind::File
                && belongs(&entry.name, channel)
                && entry.size <= 128
                && let Some(id) = grantId(
                    &root
                        .read(&format!("{folder}/{}", entry.name), 128)
                        .map_err(turnError)?,
                )
            {
                saved.push((entry.name.as_str(), id));
            }
        }
        saved.sort_unstable();
        let revision = |keys: &[(&str, Uuid)]| {
            hashToken(&serde_json::json!([folder, channel, keys]).to_string())
        };
        if let Some((kernel, expected)) = forget
            && kernel == channel
        {
            if revision(&saved) != expected {
                return Err(TurnError::busy("授权状态已变化，请重新打开内核菜单"));
            }
            for (name, _) in saved.drain(..) {
                root.remove(&format!("{folder}/{name}"), false)
                    .map_err(turnError)?;
            }
        }
        let localName = grantName(channel, None);
        let local = saved.iter().any(|(name, _)| *name == localName);
        result.push(ClientKernelAccess {
            kernel: channel.to_owned(),
            detected: if channel == "agy" { agy } else { codex },
            remembered: local,
            devices: saved.len() as i64 - i64::from(local),
            revision: revision(&saved),
        });
    }
    Ok(result)
}
