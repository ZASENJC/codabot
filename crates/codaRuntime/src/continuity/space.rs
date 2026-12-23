//! 只在宿主启动时固定一对数据目录。切换不移动会话、不重写归属，也不热切换运行中的宿主。
use super::{
    DesktopAccountSnapshot, Digest, ScopedFiles, Sha256, TurnError, WriteMode, accountKey,
};
use axum::http::StatusCode;
use coda_contracts::ClientBotSpace;
use coda_core::{desktopAccount::DesktopAccountAuthority, storage::StorageError};
use std::{io, path::PathBuf};

const selector: &str = "botContinuity/selectedSpace";
const original: &str = "original";

pub struct BotSpace {
    files: ScopedFiles,
    active: String,
}

fn validKey(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn selected(files: &ScopedFiles) -> Result<Option<String>, StorageError> {
    match files.read(selector, 64) {
        Ok(raw) => {
            let key = String::from_utf8(raw).map_err(|_| StorageError::Invalid)?;
            if key != original && !validKey(&key) {
                return Err(StorageError::Invalid);
            }
            Ok(Some(key))
        }
        Err(e) if e.code() == "ENOENT" => Ok(None),
        Err(e) => Err(e),
    }
}

fn checkSpace(files: &ScopedFiles, key: &str) -> Result<(), StorageError> {
    let dir = format!("botSpaces/{key}");
    if files.read(&format!("{dir}/data/botContinuity/owner"), 128)? != key.as_bytes()
        || !files.directoryExists(&format!("{dir}/bots"))?
    {
        return Err(StorageError::Invalid);
    }
    Ok(())
}

impl BotSpace {
    /// 组合根已解析原始目录。账号登录仍由原来的 SSO 权威管理。
    pub async fn open(
        data: &mut PathBuf,
        bots: &mut PathBuf,
        authority: Option<&DesktopAccountAuthority>,
        protected: &mut Vec<PathBuf>,
    ) -> io::Result<Self> {
        let unavailable =
            |_: StorageError| io::Error::other("无法安全打开本机独立空间，已保留原数据");
        let files = ScopedFiles::openUnleased(data).map_err(unavailable)?;
        let mut active = selected(&files)
            .map_err(unavailable)?
            .unwrap_or_else(|| original.into());
        if active != original {
            // 切换确认与启动之间可能已退出或换号，不能用新登录加载前一账号的授权和任务。
            let current = match authority {
                Some(auth) => {
                    auth.currentAccount()
                        .await
                        .map_err(|_| io::Error::other("无法核对本机账号，未打开独立空间"))?
                        .snapshot
                }
                None => None,
            };
            if current.as_ref().map(accountKey).as_deref() != Some(active.as_str()) {
                let revision = Sha256::digest(active.as_bytes()).into();
                files
                    .write(
                        selector,
                        original.as_bytes(),
                        WriteMode::Atomic,
                        Some(&revision),
                    )
                    .map_err(unavailable)?;
                active = original.into();
            }
        }
        if active != original {
            checkSpace(&files, &active).map_err(unavailable)?;
            let spaces = data.join("botSpaces");
            // 本次运行不能新建其他空间。保护所有非活动空间，同时保留本空间正常的工作区写入。
            for entry in files.list("botSpaces").map_err(unavailable)? {
                if validKey(&entry.name) && entry.name != active {
                    protected.push(spaces.join(entry.name));
                }
            }
            for name in ["account", "offlineProviders", "botContinuity"] {
                protected.push(data.join(name));
            }
            protected.push(bots.join(".agent"));
            let root = spaces.join(&active);
            *data = root.join("data");
            *bots = root.join("bots");
        }
        Ok(Self { files, active })
    }

    pub fn independent(&self) -> bool {
        self.active != original
    }

    pub(crate) fn key(&self) -> Option<&str> {
        self.independent().then_some(&self.active)
    }

    // 只在原空间确有归属冲突时提供新空间。独立空间和待切换状态可在退出登录后返回或取消。
    pub(crate) fn state(
        &self,
        account: Option<&DesktopAccountSnapshot>,
        change: Option<&str>,
    ) -> Result<Option<ClientBotSpace>, TurnError> {
        self.select(account, change).map_err(|e| match e {
            StorageError::Stale | StorageError::AlreadyExists => TurnError::new(
                StatusCode::CONFLICT,
                "账号或空间选择已变化，请重新打开账号设置",
            ),
            _ => TurnError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "无法核对本机空间，原数据已保留",
            ),
        })
    }

    fn select(
        &self,
        account: Option<&DesktopAccountSnapshot>,
        change: Option<&str>,
    ) -> Result<Option<ClientBotSpace>, StorageError> {
        let saved = selected(&self.files)?;
        let next = saved.as_deref().unwrap_or(original);
        let pending = next != self.active;
        let independent = self.independent();
        let target = if pending {
            self.active.clone()
        } else if independent {
            original.to_owned()
        } else {
            let Some(snapshot) = account else {
                return Ok(None);
            };
            let owner = match self.files.read("botContinuity/owner", 128) {
                Ok(bytes) => String::from_utf8(bytes).map_err(|_| StorageError::Invalid)?,
                Err(e) if e.code() == "ENOENT" => return Ok(None),
                Err(e) => return Err(e),
            };
            let key = accountKey(snapshot);
            if !validKey(&owner) || owner == key {
                return Ok(None);
            }
            key
        };
        let version = serde_json::json!([
            self.active,
            next,
            target,
            account.map(|a| (accountKey(a), a.epoch))
        ]);
        let revision = format!("{:x}", Sha256::digest(version.to_string()));
        if let Some(expected) = change {
            if expected != revision {
                return Err(StorageError::Stale);
            }
            if !pending && !independent {
                self.prepare(&target)?;
            }
            let previous = saved.map(|value| <[u8; 32]>::from(Sha256::digest(value)));
            let mode = if previous.is_some() {
                WriteMode::Atomic
            } else {
                WriteMode::Exclusive
            };
            self.files
                .write(selector, target.as_bytes(), mode, previous.as_ref())?;
        }
        Ok(Some(ClientBotSpace {
            independent,
            pending,
            revision,
        }))
    }

    fn prepare(&self, key: &str) -> Result<(), StorageError> {
        let dir = format!("botSpaces/{key}");
        if !self.files.directoryExists(&dir)? {
            // 先在新目录完成认领，再排他发布。绝不认领已有但归属缺失的目录。
            let temp = format!("botSpaces/new{}", uuid::Uuid::new_v4().simple());
            self.files.mkdir("botSpaces", true)?;
            self.files.mkdir(&temp, false)?;
            let create = || {
                self.files.mkdir(&format!("{temp}/bots"), false)?;
                self.files
                    .mkdir(&format!("{temp}/data/botContinuity"), true)?;
                self.files.write(
                    &format!("{temp}/data/botContinuity/owner"),
                    key.as_bytes(),
                    WriteMode::Exclusive,
                    None,
                )?;
                self.files.moveEntry(&temp, &dir, true)
            };
            if let Err(error) = create() {
                let _ = self.files.remove(&temp, true);
                return Err(error);
            }
        }
        checkSpace(&self.files, key)
    }
}
