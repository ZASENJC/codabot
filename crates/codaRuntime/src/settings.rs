//! `settings.json` 的单一写者：`settings`、`audioTranscription` 与其他顶层键（`toolConfigs`、`mcpServers`、
//! `mcpBundles`、`a2a`、`knownProjects` 等）都由各业务模块经本模块写入。
//!
//! 不在内存缓存整份配置：每次写操作都在 `WriteQueue` 对 `settings.json` 的写锁内重新读盘、只修改目标顶层键、
//! 再经 `ScopedFiles` 以 0600 临时文件加 rename 原子写回，避免任一边用旧快照覆盖另一边刚写的键。
#![allow(non_snake_case, non_upper_case_globals)]
use coda_core::storage::{LockKind, PathKey, ScopedFiles, StorageError, WriteMode, WriteQueue};
use serde::Serialize;
use serde_json::{Map, Value};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

// Harness 登记项目单独管理。工具只按目标工作区取得范围内的项目，不通过完整设置枚举。
pub(crate) const harnessProjectKey: &str = "coda.harness.projectList";
/// Harness 外部会话（ACP、远程 TUI）的归档表 `{工程目录: [会话键]}`，桌面与已批准的手机共用；只经专门入口写入。
pub(crate) const harnessArchivedKey: &str = "harnessArchived";
const fileName: &str = "settings.json";
const readLimit: usize = 16 * 1024 * 1024;
const lockWait: Duration = Duration::from_secs(10);

fn readConfigBytes(files: &ScopedFiles, name: &str) -> Result<Option<Vec<u8>>, StorageError> {
    match files.read(name, readLimit) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.code() == "ENOENT" => Ok(None),
        Err(error) => Err(error),
    }
}

/// 设置、Bot 登记和随包清单共用同一读取上限。保留缺失与非法结构的区别。
pub(crate) fn readOptionalJson(files: &ScopedFiles, name: &str) -> anyhow::Result<Option<Value>> {
    readConfigBytes(files, name)?
        .map(|bytes| serde_json::from_slice(&bytes).map_err(Into::into))
        .transpose()
}

/// 按需读取 settings.json 或 bots.json。仅缺失时返回空对象，保留解析和存储错误。
pub(crate) fn readJson(dir: &Path, name: &str) -> anyhow::Result<Value> {
    let files = ScopedFiles::openUnleased(dir)?;
    let Some(value) = readOptionalJson(&files, name)? else {
        return Ok(Value::Object(Map::new()));
    };
    anyhow::ensure!(value.is_object(), "配置必须是对象");
    Ok(value)
}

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
pub(crate) fn stripLegacyKeys(settings: &mut Map<String, Value>) -> bool {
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
pub(crate) fn removeLegacyProvidersDir(data: &Path) -> Result<(), StoreError> {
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

    fn parse(bytes: &[u8]) -> Result<Map<String, Value>, StoreError> {
        match serde_json::from_slice::<Value>(bytes) {
            Ok(Value::Object(map)) => Ok(map),
            _ => Err(StoreError::invalid()),
        }
    }

    fn load(files: &ScopedFiles) -> Result<(Map<String, Value>, bool), StoreError> {
        match readConfigBytes(files, fileName)? {
            Some(bytes) => Ok((Self::parse(&bytes)?, true)),
            None => Ok((Map::new(), false)),
        }
    }

    fn writeMap(files: &ScopedFiles, map: &Map<String, Value>) -> Result<(), StoreError> {
        let mut bytes = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(b"\t");
        let mut serializer = serde_json::Serializer::with_formatter(&mut bytes, formatter);
        map.serialize(&mut serializer)
            .map_err(|_| StoreError::invalid())?;
        files.write(fileName, &bytes, WriteMode::Atomic, None)?;
        Ok(())
    }

    /// 初始化缺失的设置文件并清理废弃键。释放写锁后再移除旧目录。
    pub fn prepareOnStartup(&self) -> Result<(), StoreError> {
        self.transaction(|map, existed| {
            let changed = map
                .get_mut("settings")
                .and_then(Value::as_object_mut)
                .is_some_and(stripLegacyKeys);
            Ok(((), !existed || changed))
        })?;
        removeLegacyProvidersDir(&self.data)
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
        self.transaction(|map, _| change(map))
    }

    fn transaction<T>(
        &self,
        change: impl FnOnce(&mut Map<String, Value>, bool) -> Result<(T, bool), StoreError>,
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
        let (mut map, existed) = Self::load(&files)?;
        let (output, shouldWrite) = change(&mut map, existed)?;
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
}
