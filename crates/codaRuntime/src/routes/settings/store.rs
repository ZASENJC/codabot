//! `settings.json` 的单一写者：`settings`、`audioTranscription` 与其他顶层键（`toolConfigs`、`mcpServers`、
//! `mcpBundles`、`a2a`、`knownProjects` 等）都由桌面原生路由经本模块写入。
//!
//! 不在内存缓存整份配置：每次写操作都在 `WriteQueue` 对 `settings.json` 的写锁内重新读盘、只修改目标顶层键、
//! 再经 `ScopedFiles` 以 0600 临时文件加 rename 原子写回，避免任一边用旧快照覆盖另一边刚写的键。
use coda_core::storage::{LockKind, PathKey, ScopedFiles, StorageError, WriteMode, WriteQueue};
use serde::Serialize;
use serde_json::{Map, Value};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

const fileName: &str = "settings.json";
const readLimit: usize = 16 * 1024 * 1024;
const lockWait: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub struct StoreError {
    pub status: u16,
    pub code: Option<&'static str>,
    pub message: String,
}
impl StoreError {
    pub(crate) fn bad(message: impl Into<String>) -> Self {
        Self {
            status: 400,
            code: Some("EINVAL"),
            message: message.into(),
        }
    }
    pub(crate) fn forbidden(message: impl Into<String>) -> Self {
        Self {
            status: 403,
            code: None,
            message: message.into(),
        }
    }
    fn invalid() -> Self {
        Self {
            status: 500,
            code: None,
            message: "设置文件无效".into(),
        }
    }
}
impl From<StorageError> for StoreError {
    fn from(error: StorageError) -> Self {
        Self {
            status: error.status(),
            code: Some(error.code()),
            message: error.to_string(),
        }
    }
}

/// 清理已废弃设置键；与 `utils/conf/index.ts` 的 `removeLegacySettings` 同清单。
pub(super) fn stripLegacyKeys(settings: &mut Map<String, Value>) -> bool {
    let mut changed = false;
    for key in [
        "developerConfirmed",
        "customProviders",
        "mediaProviderConfigs",
        "tide",
    ] {
        if settings.remove(key).is_some() {
            changed = true;
        }
    }
    for (section, key) in [("general", "systemPrompt"), ("stores", "coda.developer")] {
        if let Some(obj) = settings.get_mut(section).and_then(Value::as_object_mut)
            && obj.remove(key).is_some()
        {
            changed = true;
        }
    }
    changed
}

/// 删除已废弃的专用供应商目录（`data/providers`），不存在时静默忽略。
pub(super) fn removeLegacyProvidersDir(data: &Path) -> Result<(), StoreError> {
    let files = ScopedFiles::openUnleased(data)?;
    match files.remove("providers", true) {
        Ok(()) => Ok(()),
        Err(error) if error.code() == "ENOENT" => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub struct SettingsStore {
    data: PathBuf,
    key: PathKey,
}

impl SettingsStore {
    pub fn open(data: &Path) -> Result<Self, StorageError> {
        let canonical = std::fs::canonicalize(data)?;
        Ok(Self {
            key: PathKey::resolve(&canonical)?.joinParts(&[fileName]),
            data: canonical,
        })
    }

    pub fn dataDir(&self) -> &Path {
        &self.data
    }

    fn parse(bytes: Option<Vec<u8>>) -> Result<Map<String, Value>, StoreError> {
        let Some(bytes) = bytes else {
            return Ok(Map::new());
        };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(map)) => Ok(map),
            _ => Err(StoreError::invalid()),
        }
    }

    fn load(files: &ScopedFiles) -> Result<(Map<String, Value>, bool), StoreError> {
        match files.read(fileName, readLimit) {
            Ok(bytes) => Ok((Self::parse(Some(bytes))?, true)),
            Err(error) if error.code() == "ENOENT" => Ok((Map::new(), false)),
            Err(error) => Err(error.into()),
        }
    }

    fn writeMap(files: &ScopedFiles, map: &Map<String, Value>) -> Result<(), StoreError> {
        let mut bytes = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(b"\t");
        let mut serializer = serde_json::Serializer::with_formatter(&mut bytes, formatter);
        Value::Object(map.clone())
            .serialize(&mut serializer)
            .map_err(|_| StoreError::invalid())?;
        files.write(fileName, &bytes, WriteMode::Atomic, None)?;
        Ok(())
    }

    /// 外壳启动第一个 sidecar 前调用：文件不存在时先原子创建 0600 空对象（避免 `conf` 的 `watch` 初始化写盘），
    /// 并清理已废弃的设置键与旧 `providers` 目录。
    pub fn prepareOnStartup(&self) -> Result<(), StoreError> {
        let scope = Uuid::new_v4().to_string();
        let _queue = WriteQueue::global().acquireLocal(
            std::slice::from_ref(&self.key),
            LockKind::Write,
            false,
            Some(&scope),
            Some(lockWait),
        )?;
        let files = ScopedFiles::openUnleasedScoped(&self.data, &scope)?;
        let (mut map, existed) = Self::load(&files)?;
        let mut dirty = !existed;
        if let Some(settings) = map.get_mut("settings").and_then(Value::as_object_mut)
            && stripLegacyKeys(settings)
        {
            dirty = true;
        }
        if dirty {
            Self::writeMap(&files, &map)?;
        }
        drop(_queue);
        removeLegacyProvidersDir(&self.data)?;
        Ok(())
    }

    /// 读取整份文件快照；不存在按空对象。需在阻塞线程调用。
    pub fn read(&self) -> Result<Map<String, Value>, StoreError> {
        let (map, _) = Self::load(&ScopedFiles::openUnleased(&self.data)?)?;
        Ok(map)
    }

    /// 在写队列内读改写：`change` 拿到刚读出的整份内容，只改动目标顶层键，返回 `(output, shouldWrite)`。
    /// `shouldWrite` 为假时跳过落盘。需在阻塞线程调用。
    pub fn updateIf<T>(
        &self,
        change: impl FnOnce(&mut Map<String, Value>) -> Result<(T, bool), StoreError>,
    ) -> Result<T, StoreError> {
        let scope = Uuid::new_v4().to_string();
        let _queue = WriteQueue::global().acquireLocal(
            std::slice::from_ref(&self.key),
            LockKind::Write,
            false,
            Some(&scope),
            Some(lockWait),
        )?;
        let files = ScopedFiles::openUnleasedScoped(&self.data, &scope)?;
        let (mut map, _) = Self::load(&files)?;
        let (output, shouldWrite) = change(&mut map)?;
        if shouldWrite {
            Self::writeMap(&files, &map)?;
        }
        Ok(output)
    }

    /// 在写队列内读改写并落盘。需在阻塞线程调用。
    pub fn update<T>(
        &self,
        change: impl FnOnce(&mut Map<String, Value>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.updateIf(|map| Ok((change(map)?, true)))
    }

    /// 清理 `settings.general.nodeMenu` 中已卸载的节点项：在写队列锁内读、清理，有变化才写回。
    pub fn cleanNodeMenu(&self) -> Result<(), StoreError> {
        let data = self.data.clone();
        self.updateIf(|map| {
            let Some(settings) = map.get_mut("settings").and_then(Value::as_object_mut) else {
                return Ok(((), false));
            };
            let changed = super::restricted::cleanNodeMenu(settings, &data)?;
            Ok(((), changed))
        })
    }
}
