//! 同账号的 Bot 设备接力与对话合并。账号取自已核验的宿主快照，文件和游标不进入云端数据库。
#![allow(non_snake_case, non_upper_case_globals)]
use crate::{turn::TurnError, turnError::turnError};
use coda_core::{
    desktopAccount::DesktopAccountSnapshot,
    storage::{ScopedFiles, WriteMode},
};
use sha2::{Digest, Sha256};
use std::path::Path;

static syncMutex: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

pub(crate) fn syncLock() -> &'static tokio::sync::Mutex<()> {
    &syncMutex
}

pub(crate) fn accountKey(account: &DesktopAccountSnapshot) -> String {
    let input = serde_json::json!([account.issuer, account.tenant.asStr(), account.userId]);
    format!("{:x}", Sha256::digest(input.to_string().as_bytes()))
}

pub(crate) fn storage(data: &Path) -> Result<ScopedFiles, TurnError> {
    let files = ScopedFiles::openUnleased(data).map_err(turnError)?;
    files.mkdir("botContinuity", true).map_err(turnError)?;
    ScopedFiles::openUnleased(&data.join("botContinuity")).map_err(turnError)
}

/// 手机的主工作机按登录账号保存。本机历史不参与接力鉴权。
pub(crate) struct Binding {
    files: ScopedFiles,
    name: String,
}

impl Binding {
    pub(crate) fn open(data: &Path, account: &DesktopAccountSnapshot) -> Result<Self, TurnError> {
        let files = storage(data)?;
        let key = accountKey(account);
        let name = format!("primary{key}");
        // 旧版只有一条 primary。旧摘要只用于迁移这条设备绑定，不参与对话访问或接力鉴权。
        if files.stat("primary").is_ok()
            && files
                .read("owner", 128)
                .is_ok_and(|owner| owner == key.as_bytes())
            && files.stat(&name).is_err_and(|e| e.code() == "ENOENT")
        {
            match files.moveEntry("primary", &name, true) {
                Ok(()) => {}
                Err(e) if matches!(e.code(), "ENOENT" | "EEXIST") => {}
                Err(e) => return Err(turnError(e)),
            }
        }
        Ok(Self { files, name })
    }

    pub(crate) fn device(&self) -> Result<Option<String>, TurnError> {
        let saved = match self.files.read(&self.name, 256) {
            Ok(bytes) => bytes,
            Err(e) if e.code() == "ENOENT" => return Ok(None),
            Err(e) => return Err(turnError(e)),
        };
        Ok(String::from_utf8(saved)
            .ok()
            .filter(|id| uuid::Uuid::parse_str(id).is_ok()))
    }

    pub(crate) fn save(&self, device: &str) -> Result<(), TurnError> {
        self.files
            .write(&self.name, device.as_bytes(), WriteMode::Atomic, None)
            .map_err(turnError)
    }

    pub(crate) fn forget(&self) -> Result<(), TurnError> {
        self.files.remove(&self.name, false).map_err(turnError)
    }
}

mod document;
pub(crate) mod home;
mod made;
mod merge;
mod store;
pub(crate) use store::{IndexCache, recordRemoved};
mod transfer;
pub(crate) use document::uploadPath;
pub(crate) use made::Files;
pub(crate) use merge::{Link, sendFiles, synchronize};
pub(crate) use transfer::exchange;
