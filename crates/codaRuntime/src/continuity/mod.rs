//! 同账号的 Bot 设备接力与对话合并。账号取自已核验的宿主快照，文件和游标不进入云端数据库。
#![allow(non_snake_case, non_upper_case_globals)]
use crate::turn::TurnError;
use coda_contracts::ClientBotOwnership;
use coda_core::{
    desktopAccount::{DesktopAccountSnapshot, DesktopAccountUser},
    oidc::Tenant,
    storage::{ScopedFiles, WriteMode},
};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) fn accountKey(account: &DesktopAccountSnapshot) -> String {
    let input = serde_json::json!([account.issuer, account.tenant.asStr(), account.userId]);
    format!("{:x}", Sha256::digest(input.to_string().as_bytes()))
}

pub(crate) fn storage(data: &Path) -> Result<ScopedFiles, TurnError> {
    let files = ScopedFiles::openUnleased(data).map_err(crate::turnError::turnError)?;
    files
        .mkdir("botContinuity", true)
        .map_err(crate::turnError::turnError)?;
    ScopedFiles::openUnleased(&data.join("botContinuity")).map_err(crate::turnError::turnError)
}

#[derive(Clone, Copy)]
pub(crate) enum Side {
    Phone,
    Desktop,
}

impl Side {
    pub(crate) fn ownerMismatch(self) -> TurnError {
        let (code, message) = match self {
            Self::Phone => (
                "BOT_PHONE_OWNER_MISMATCH",
                "本机对话属于其他账号。请在手机或平板的「设置 → 账号」核对归属，切回原账号或选择独立空间。",
            ),
            Self::Desktop => (
                "BOT_DESKTOP_OWNER_MISMATCH",
                "所选电脑的对话属于其他账号。请在电脑「设置 → 账号」核对归属，切回原账号或选择独立空间。",
            ),
        };
        TurnError {
            code: Some(code.into()),
            ..TurnError::forbidden(message)
        }
    }
}

enum Ownership {
    Current(ScopedFiles),
    Other(ScopedFiles, Vec<u8>),
}

/// 旧会话没有账号字段。保留原始摘要格式和首次登录的独占写入。
fn ownership(data: &Path, account: &DesktopAccountSnapshot) -> Result<Ownership, TurnError> {
    let files = storage(data)?;
    let owner = accountKey(account);
    let check = || files.read("owner", 128);
    let saved = match check() {
        Ok(bytes) => bytes,
        Err(e) if e.code() == "ENOENT" => {
            match files.write("owner", owner.as_bytes(), WriteMode::Exclusive, None) {
                Ok(()) => return Ok(Ownership::Current(files)),
                Err(e) if e.code() == "EEXIST" => check().map_err(crate::turnError::turnError)?,
                Err(e) => return Err(crate::turnError::turnError(e)),
            }
        }
        Err(e) => return Err(crate::turnError::turnError(e)),
    };
    if saved == owner.as_bytes() {
        Ok(Ownership::Current(files))
    } else {
        Ok(Ownership::Other(files, saved))
    }
}

pub(crate) fn claim(
    data: &Path,
    account: &DesktopAccountSnapshot,
    side: Side,
) -> Result<ScopedFiles, TurnError> {
    match ownership(data, account)? {
        Ownership::Current(files) => Ok(files),
        Ownership::Other(..) => Err(side.ownerMismatch()),
    }
}

/// 仅供本机账号设置辨认，不能作为授权依据或随接力错误传给另一台设备。
#[derive(serde::Serialize, serde::Deserialize)]
struct OwnerHint {
    owner: String,
    tenant: Tenant,
    edges: Option<(char, char)>,
}

fn usernameEdges(user: &DesktopAccountUser) -> Option<(char, char)> {
    let name = user.username.split('@').next()?.trim();
    if user.username == user.id || name == user.id || name.chars().count() < 4 {
        return None;
    }
    let mut chars = name.chars();
    Some((chars.next()?, chars.next_back()?))
}

/// 提示缺失或损坏时仍按原摘要核对。只有匹配的账号能补齐或更新提示。
pub(crate) fn loginOwnership(
    data: &Path,
    account: &DesktopAccountSnapshot,
    localUser: Option<&DesktopAccountUser>,
) -> Option<ClientBotOwnership> {
    const hintFile: &str = "ownerHint.json";
    // 归属检查失败不能让一次成功的登录变成失败，也不能推断成其他账号。
    let stored = ownership(data, account).ok()?;
    let user = localUser.filter(|u| u.id == account.userId && u.tenant == account.tenant)?;
    let mut result = ClientBotOwnership {
        matches: false,
        tenant: None,
        username_hint: None,
    };
    match stored {
        Ownership::Current(files) => {
            result.matches = true;
            let hint = OwnerHint {
                owner: accountKey(account),
                tenant: account.tenant,
                edges: usernameEdges(user),
            };
            let bytes = serde_json::to_vec(&hint).ok()?;
            if files.read(hintFile, 512).ok().as_ref() != Some(&bytes) {
                // 辅助提示写入失败不影响已有归属和登录。
                let _ = files.write(hintFile, &bytes, WriteMode::Atomic, None);
            }
        }
        Ownership::Other(files, saved) => {
            if let Ok(bytes) = files.read(hintFile, 512)
                && let Ok(hint) = serde_json::from_slice::<OwnerHint>(&bytes)
                && hint.owner.as_bytes() == saved
            {
                result.tenant = Some(hint.tenant.asStr().into());
                if let Some((first, last)) = hint.edges
                    && first.is_alphanumeric()
                    && last.is_alphanumeric()
                {
                    result.username_hint = Some(format!("{first}•••{last}"));
                }
            }
        }
    }
    Some(result)
}

mod document;
mod space;
pub use space::BotSpace;
pub(crate) mod home;
mod merge;
mod store;
pub(crate) use store::{IndexCache, recordRemoved};
mod transfer;
pub(crate) use document::uploadPath;
pub(crate) use merge::{Link, synchronize};
pub(crate) use transfer::exchange;
