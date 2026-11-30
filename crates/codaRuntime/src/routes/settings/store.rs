//! `settings.json` 的单一写者。文件是共享容器：`settings` 与 `audioTranscription` 由原生路由直接写入，
//! 过渡期仍留在 Bun 的其他顶层键（`toolConfigs`、`mcpServers`、`mcpBundles`、`a2a`、`cloudRelay`、
//! `mobileLink`、`knownProjects` 等）经 `/_control/settings/mutate` 同样进入本模块。
//!
//! 不在内存缓存整份配置：每次写操作都在 `WriteQueue` 对 `settings.json` 的写锁内重新读盘、只修改目标顶层键、
//! 再经 `ScopedFiles` 以 0600 临时文件加 rename 原子写回，避免任一边用旧快照覆盖另一边刚写的键。
use coda_core::storage::{LockKind, PathKey, ScopedFiles, StorageError, WriteMode, WriteQueue};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use uuid::Uuid;

const fileName: &str = "settings.json";
const readLimit: usize = 16 * 1024 * 1024;
const lockWait: Duration = Duration::from_secs(10);

/// 由 Rust 原生路由独占的顶层键：Bun 经 `/_control/settings/mutate` 不得直接 `set`/`delete`/`clear`，
/// 避免绕过原生校验、设备保护或产生无锁读改写覆盖。
const nativeOwnedKeys: &[&str] = &[
    "settings",
    "audioTranscription",
    "knownProjects",
    "desktopUpdateAttempt",
];
/// N4-G3：桌面缺省由 Rust 原生团队/A2A/技能路由单一写者独占的顶层键。
const nativeTeamsOwnedKeys: &[&str] = &["disabledSkills", "a2a", "remoteConnections"];
/// N4-H2 开关开启时，额外由 Rust 原生路由独占的 MCP 顶层键，确保同一时刻只有一个写者、不允许半切。
const mcpAdminKeys: &[&str] = &["mcpServers", "mcpBundles"];
/// N4-H1 / N2-E：桌面缺省由原生插件管理路由独占的顶层键。
const pluginAdminKeys: &[&str] = &["toolConfigs", "nodeConfigs", "extConfigs"];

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

/// Bun `conf` 过渡写适配发来的顶层键变更请求。
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum MutateOp {
    Set { entries: Map<String, Value> },
    Delete { key: String },
    Clear,
    /// 仅清理 `settings.general.nodeMenu` 中已卸载的节点项：在写队列锁内读、清理、按需写回，
    /// 供过渡期仍在 Bun 的 `routes/nodes/uninstall.ts` 调用，不向 Bun 暴露对 `settings` 的直接写权限。
    CleanNodeMenu,
}

fn forbiddenSegment(segment: &str) -> bool {
    segment.is_empty()
        || matches!(
            segment,
            "__internal__" | "__proto__" | "constructor" | "prototype"
        )
}

fn containsPlaintextQqSecret(parts: &[&str], value: &Value) -> bool {
    let secret = match parts {
        ["toolConfigs"] => value
            .get("qqOfficial")
            .and_then(|v| v.get("appSecret"))
            .and_then(Value::as_str),
        ["toolConfigs", "qqOfficial"] => value.get("appSecret").and_then(Value::as_str),
        ["toolConfigs", "qqOfficial", "appSecret"] => value.as_str(),
        _ => None,
    };
    secret.is_some_and(|s| !s.trim().is_empty())
}

fn validateKeyPath(
    key: &str,
    ownTeams: bool,
    mcpAdminOwned: bool,
    pluginAdminOwned: bool,
) -> Result<Vec<&str>, StoreError> {
    if key.is_empty() || key.len() > 256 {
        return Err(StoreError::bad("设置键无效"));
    }
    let parts: Vec<&str> = key.split('.').collect();
    if parts.iter().any(|part| forbiddenSegment(part)) {
        return Err(StoreError::bad("设置键无效"));
    }
    if nativeOwnedKeys.contains(&parts[0])
        || (ownTeams && nativeTeamsOwnedKeys.contains(&parts[0]))
        || (mcpAdminOwned && mcpAdminKeys.contains(&parts[0]))
        || (pluginAdminOwned && pluginAdminKeys.contains(&parts[0]))
    {
        return Err(StoreError::forbidden(
            "该设置键由宿主独占，不能经过渡写通道修改",
        ));
    }
    Ok(parts)
}

fn setPath(root: &mut Map<String, Value>, parts: &[&str], value: Value) {
    let Some((first, rest)) = parts.split_first() else {
        return;
    };
    if rest.is_empty() {
        root.insert((*first).to_owned(), value);
        return;
    }
    let entry = root
        .entry((*first).to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    if let Some(child) = entry.as_object_mut() {
        setPath(child, rest, value);
    }
}

fn deletePath(root: &mut Map<String, Value>, parts: &[&str]) {
    let Some((first, rest)) = parts.split_first() else {
        return;
    };
    if rest.is_empty() {
        root.remove(*first);
        return;
    }
    if let Some(child) = root.get_mut(*first).and_then(Value::as_object_mut) {
        deletePath(child, rest);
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
    nativeTeams: std::sync::atomic::AtomicBool,
    mcpAdminOwned: AtomicBool,
    pluginAdminOwned: AtomicBool,
    nativePluginsOwned: AtomicBool,
}

impl SettingsStore {
    pub fn open(data: &Path) -> Result<Self, StorageError> {
        let canonical = std::fs::canonicalize(data)?;
        Ok(Self {
            key: PathKey::resolve(&canonical)?.joinParts(&[fileName]),
            data: canonical,
            nativeTeams: std::sync::atomic::AtomicBool::new(true),
            mcpAdminOwned: AtomicBool::new(false),
            pluginAdminOwned: AtomicBool::new(false),
            nativePluginsOwned: AtomicBool::new(false),
        })
    }

    /// N2-B2 开关开启时启用：过渡写通道拒绝写入非空 `toolConfigs.qqOfficial.appSecret` 明文（纯校验，不碰钥匙串）。
    pub fn setNativePluginsOwned(&self, owned: bool) {
        self.nativePluginsOwned.store(owned, Ordering::Release);
    }

    /// N4-G3：桌面缺省将 `disabledSkills`/`a2a`/`remoteConnections` 纳入 Rust 单一写者独占键。
    pub fn enableNativeTeams(&self) {
        self.nativeTeams
            .store(true, std::sync::atomic::Ordering::Release);
    }

    fn ownsTeams(&self) -> bool {
        self.nativeTeams.load(std::sync::atomic::Ordering::Acquire)
    }

    /// N4-H2（桌面缺省启用）：标记 `mcpServers` 与 `mcpBundles` 由原生管理路由独占写入，禁止 Bun 经过渡写通道修改。
    pub fn setMcpAdminOwned(&self, owned: bool) {
        self.mcpAdminOwned.store(owned, Ordering::Release);
    }

    /// N4-H1 开关开启时标记 `toolConfigs`/`nodeConfigs`/`extConfigs` 由原生插件管理路由独占写入。
    pub fn setPluginAdminOwned(&self, owned: bool) {
        self.pluginAdminOwned.store(owned, Ordering::Release);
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

    /// 供 `/_control/settings/mutate` 调用：Bun 过渡期写入其他顶层键时全部经由此处。
    pub fn mutate(&self, op: MutateOp) -> Result<(), StoreError> {
        let ownTeams = self.ownsTeams();
        let mcpOwned = self.mcpAdminOwned.load(Ordering::Acquire);
        let pluginOwned = self.pluginAdminOwned.load(Ordering::Acquire);
        let pluginsOwned = self.nativePluginsOwned.load(Ordering::Acquire);
        match op {
            MutateOp::Set { entries } => {
                for (key, value) in &entries {
                    let parts = validateKeyPath(key, ownTeams, mcpOwned, pluginOwned)?;
                    if pluginsOwned && containsPlaintextQqSecret(&parts, value) {
                        return Err(StoreError {
                            status: 400,
                            code: Some("FORBIDDEN_PLAINTEXT_SECRET"),
                            message: "QQ 机器人密钥须通过原生凭据库绑定，禁止明文写入 settings.json"
                                .into(),
                        });
                    }
                }
                self.update(|map| {
                    for (key, value) in entries {
                        let parts = validateKeyPath(&key, ownTeams, mcpOwned, pluginOwned)?;
                        setPath(map, &parts, value);
                    }
                    Ok(())
                })
            }
            MutateOp::Delete { key } => {
                validateKeyPath(&key, ownTeams, mcpOwned, pluginOwned)?;
                self.update(|map| {
                    let parts = validateKeyPath(&key, ownTeams, mcpOwned, pluginOwned)?;
                    deletePath(map, &parts);
                    Ok(())
                })
            }
            MutateOp::Clear => self.update(|map| {
                // `clear` 不得清除内部键或 Rust 原生路由独占的顶层键。
                map.retain(|k, _| {
                    k == "__internal__"
                        || nativeOwnedKeys.contains(&k.as_str())
                        || (ownTeams && nativeTeamsOwnedKeys.contains(&k.as_str()))
                        || (mcpOwned && mcpAdminKeys.contains(&k.as_str()))
                        || (pluginOwned && pluginAdminKeys.contains(&k.as_str()))
                });
                Ok(())
            }),
            MutateOp::CleanNodeMenu => {
                let data = self.data.clone();
                self.updateIf(|map| {
                    let Some(settings) = map.get_mut("settings").and_then(Value::as_object_mut)
                    else {
                        return Ok(((), false));
                    };
                    let changed = super::restricted::cleanNodeMenu(settings, &data)?;
                    Ok(((), changed))
                })
            }
        }
    }
}
