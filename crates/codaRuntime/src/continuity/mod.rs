//! 同账号的 Bot 设备接力与对话合并。账号取自已核验的宿主快照，文件和游标不进入云端数据库。
#![allow(non_snake_case, non_upper_case_globals)]
use crate::turn::TurnError;
use coda_core::{
    desktopAccount::DesktopAccountSnapshot,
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

/// 当前安装的旧会话没有账号字段。第一次登录独占认领，之后不同账号不得从此根同步。
pub(crate) fn claim(
    data: &Path,
    account: &DesktopAccountSnapshot,
) -> Result<ScopedFiles, TurnError> {
    let files = storage(data)?;
    let owner = accountKey(account);
    let check = || files.read("owner", 128);
    let saved = match check() {
        Ok(bytes) => bytes,
        Err(e) if e.code() == "ENOENT" => {
            match files.write("owner", owner.as_bytes(), WriteMode::Exclusive, None) {
                Ok(()) => return Ok(files),
                Err(e) if e.code() == "EEXIST" => check().map_err(crate::turnError::turnError)?,
                Err(e) => return Err(crate::turnError::turnError(e)),
            }
        }
        Err(e) => return Err(crate::turnError::turnError(e)),
    };
    if saved != owner.as_bytes() {
        return Err(TurnError::forbidden(
            "本机对话已归属其他账号，请切回原账号后同步",
        ));
    }
    Ok(files)
}

mod document;
pub(crate) mod home;
mod merge;
mod store;
pub(crate) use store::{IndexCache, recordRemoved};
mod transfer;
pub(crate) use document::uploadPath;
pub(crate) use merge::{Link, synchronize};
pub(crate) use transfer::exchange;
