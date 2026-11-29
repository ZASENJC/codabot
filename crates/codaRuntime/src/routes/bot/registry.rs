//! `~/.coda/bots.json` 的单一写者与领域操作（对应旧 `utils/bot/registry.ts` 与 `utils/bot/defaultBot.ts`）。
//!
//! 所有写操作都在 `WriteQueue` 对 `bots.json` 的独占写锁内经 `ScopedFiles::openUnleasedScoped`
//! 原子写回（0600 权限，2 空格缩进 + 换行），确保桌面端只有 Rust 一个写者，绝不丢字段或产生半成品。
use super::avatar::pruneUnusedBotAvatars;
use crate::{
    desktop::reads::storeId,
    policy::{BotPolicy, PolicyInput, PolicyOutput},
    turn::TurnError,
};
use axum::http::StatusCode;
use chrono::{DateTime, Days, Local, LocalResult, NaiveTime, SecondsFormat, TimeZone, Utc};
use coda_core::storage::{LockKind, PathKey, ScopedFiles, StorageError, WriteMode, WriteQueue};
use coda_plugin_host::Cancellation;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};
use uuid::Uuid;

const registryFileName: &str = "bots.json";
const readLimit: usize = 32 * 1024 * 1024;
const lockWait: Duration = Duration::from_secs(10);

pub(crate) const maxPersonaLength: usize = 20_000;
pub(crate) const maxGroupMembers: usize = 12;
pub(crate) const maxTimers: usize = 20;
const maxFolders: usize = 100;
const maxFolderItems: usize = 500;
const maxDockOrderItems: usize = 10_000;

static cards: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/botCards.json")))
        .expect("内置 Coda 卡牌资料无效")
});

pub(crate) fn cardsJson() -> &'static Value {
    &cards
}

pub(crate) fn defaultCodaName() -> &'static str {
    cards["defaultName"].as_str().unwrap_or("Coda")
}

pub(crate) fn introFormat() -> &'static str {
    cards["introFormat"].as_str().unwrap_or_default()
}

pub(crate) fn botAvatarIds() -> Vec<&'static str> {
    cards["avatarIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

pub(crate) fn isBuiltinBotAvatarId(value: &str) -> bool {
    cards["allAvatarIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|id| id == value)
}

pub(crate) fn isExclusiveToolPlugin(name: &str) -> bool {
    cards["exclusiveToolPlugins"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|item| item == name)
}

pub(crate) fn findBotPreset(id: Option<&str>) -> Option<&'static Value> {
    let id = id?;
    cards["presets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["id"].as_str() == Some(id))
}

pub(crate) fn isValidBotFile(file: &str) -> bool {
    file.strip_suffix(".jsonl").is_some_and(|stem| {
        !stem.is_empty()
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    })
}

pub(crate) fn isValidWordId(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(crate) fn isValidDockOrderItem(item: &str) -> bool {
    if let Some(rest) = item.strip_prefix("folder:") {
        isValidWordId(rest)
    } else {
        isValidBotFile(item)
    }
}

pub(crate) fn isValidPresetName(value: &str) -> bool {
    let bytes = value.as_bytes();
    (2..=40).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[1..].iter().all(u8::is_ascii_alphanumeric)
}

pub(crate) fn isCustomBotAvatar(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("assets/avatars/") else {
        return false;
    };
    let Some((hash, ext)) = rest.split_once('.') else {
        return false;
    };
    hash.len() == 16
        && hash
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && matches!(ext, "png" | "jpg" | "webp" | "gif")
}

pub(crate) fn isValidBotAvatarValue(value: &str) -> bool {
    isValidPresetName(value) || isCustomBotAvatar(value)
}

pub(crate) fn isBotStoreId(segment: &str) -> bool {
    let Some(rest) = segment.strip_prefix("cd-") else {
        return false;
    };
    rest.len() == 36 && Uuid::parse_str(rest).is_ok()
}

pub(crate) fn isValidIsoOffset(value: &str) -> bool {
    DateTime::parse_from_rfc3339(value).is_ok()
}

pub(crate) fn parseDailyTime(value: &str) -> Option<(u32, u32)> {
    let bytes = value.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return None;
    }
    let h: u32 = value[..2].parse().ok()?;
    let m: u32 = value[3..].parse().ok()?;
    (h <= 23 && m <= 59).then_some((h, m))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum BotSchedule {
    Daily { time: String },
    Once { at: String },
    Interval { minutes: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudRelayIdentity {
    pub userId: String,
    pub tenant: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotTimer {
    pub id: String,
    pub title: String,
    pub prompt: String,
    pub schedule: BotSchedule,
    pub enabled: bool,
    pub modelId: String,
    #[serde(default)]
    pub localClient: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restricted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloudRelay: Option<CloudRelayIdentity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lastRunAt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lastError: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nextRunAt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotTimerInput {
    #[serde(default)]
    pub id: Option<String>,
    pub title: String,
    pub prompt: String,
    pub schedule: BotSchedule,
    pub enabled: bool,
    pub modelId: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotIntro {
    pub greeting: String,
    pub suggestions: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotPlugins {
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub skills: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub isDefault: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub persona: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intro: Option<BotIntro>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub members: Option<Vec<String>>,
    #[serde(default)]
    pub timers: Vec<BotTimer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugins: Option<BotPlugins>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotFolder {
    pub id: String,
    pub name: String,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotRegistry {
    pub formatVersion: u32,
    pub bots: BTreeMap<String, BotMeta>,
    #[serde(default)]
    pub folders: Vec<BotFolder>,
    #[serde(default)]
    pub dockOrder: Vec<String>,
}

impl Default for BotRegistry {
    fn default() -> Self {
        Self {
            formatVersion: 1,
            bots: BTreeMap::new(),
            folders: Vec::new(),
            dockOrder: Vec::new(),
        }
    }
}

fn utf16Len(s: &str) -> usize {
    s.encode_utf16().count()
}

pub(crate) fn validateSchedule(schedule: &BotSchedule) -> Result<(), &'static str> {
    match schedule {
        BotSchedule::Daily { time } => {
            if parseDailyTime(time).is_none() {
                return Err("schedule");
            }
        }
        BotSchedule::Once { at } => {
            if !isValidIsoOffset(at) {
                return Err("schedule");
            }
        }
        BotSchedule::Interval { minutes } => {
            if !(5..=10080).contains(minutes) {
                return Err("schedule");
            }
        }
    }
    Ok(())
}

pub(crate) fn validateIntro(intro: &BotIntro) -> bool {
    let greeting = intro.greeting.trim();
    if !(1..=120).contains(&utf16Len(greeting)) {
        return false;
    }
    if !(3..=4).contains(&intro.suggestions.len()) {
        return false;
    }
    intro
        .suggestions
        .iter()
        .all(|s| (1..=40).contains(&utf16Len(s.trim())))
}

fn validateTimer(timer: &BotTimer) -> bool {
    if !isValidWordId(&timer.id) {
        return false;
    }
    if !(1..=40).contains(&utf16Len(timer.title.trim())) {
        return false;
    }
    if !(1..=4000).contains(&utf16Len(timer.prompt.trim())) {
        return false;
    }
    if validateSchedule(&timer.schedule).is_err() {
        return false;
    }
    if !(1..=256).contains(&utf16Len(&timer.modelId)) {
        return false;
    }
    if let Some(ref relay) = timer.cloudRelay
        && (!(1..=256).contains(&utf16Len(&relay.userId))
            || !matches!(relay.tenant.as_str(), "coda" | "siteA" | "siteB"))
    {
        return false;
    }
    if let Some(ref v) = timer.lastRunAt
        && !isValidIsoOffset(v)
    {
        return false;
    }
    if let Some(ref v) = timer.nextRunAt
        && !isValidIsoOffset(v)
    {
        return false;
    }
    if let Some(ref v) = timer.lastError
        && utf16Len(v) > 500
    {
        return false;
    }
    true
}

fn validateMeta(meta: &BotMeta) -> bool {
    if let Some(isDefault) = meta.isDefault
        && !isDefault
    {
        return false;
    }
    if let Some(ref preset) = meta.preset
        && !isValidPresetName(preset)
    {
        return false;
    }
    if let Some(ref persona) = meta.persona
        && !(1..=maxPersonaLength).contains(&utf16Len(persona.trim()))
    {
        return false;
    }
    if let Some(ref avatar) = meta.avatar
        && !isValidBotAvatarValue(avatar)
    {
        return false;
    }
    if let Some(ref intro) = meta.intro
        && !validateIntro(intro)
    {
        return false;
    }
    if let Some(ref members) = meta.members
        && (!(2..=maxGroupMembers).contains(&members.len())
            || !members.iter().all(|m| isValidBotFile(m)))
    {
        return false;
    }
    if meta.timers.len() > maxTimers || !meta.timers.iter().all(validateTimer) {
        return false;
    }
    if let Some(ref plugins) = meta.plugins {
        if plugins.tools.len() > 200 || plugins.skills.len() > 200 {
            return false;
        }
        if !plugins
            .tools
            .iter()
            .chain(&plugins.skills)
            .all(|s| (1..=128).contains(&utf16Len(s.trim())))
        {
            return false;
        }
    }
    if let Some(ref ws) = meta.workspace
        && !(1..=4096).contains(&utf16Len(ws.trim()))
    {
        return false;
    }
    true
}

fn validateRegistry(reg: &BotRegistry) -> Result<(), TurnError> {
    let invalid = || {
        TurnError::new(
            StatusCode::CONFLICT,
            "Coda 登记文件 bots.json 结构无效，请检查后重试",
        )
    };
    if reg.formatVersion != 1 {
        return Err(invalid());
    }
    for (file, meta) in &reg.bots {
        if !isValidBotFile(file) || !validateMeta(meta) {
            return Err(invalid());
        }
    }
    if reg.folders.len() > maxFolders {
        return Err(invalid());
    }
    for folder in &reg.folders {
        if !isValidWordId(&folder.id)
            || !(1..=40).contains(&utf16Len(folder.name.trim()))
            || !(1..=maxFolderItems).contains(&folder.items.len())
            || !folder.items.iter().all(|item| isValidBotFile(item))
        {
            return Err(invalid());
        }
    }
    if reg.dockOrder.len() > maxDockOrderItems
        || !reg.dockOrder.iter().all(|s| isValidDockOrderItem(s))
    {
        return Err(invalid());
    }
    Ok(())
}

/// 经 QuickJS 调用 `packages/bot` 的 `pickBotAvatar`，不复制选择逻辑。
pub(crate) fn pickBotAvatarViaPolicy(used: Vec<Option<String>>) -> Result<String, TurnError> {
    let policy = BotPolicy::start()
        .map_err(|e| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    match policy
        .callBot(PolicyInput::PickBotAvatar { used }, Cancellation::new())
        .map_err(|e| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    {
        PolicyOutput::PickBotAvatar(avatar) => Ok(avatar),
        _ => Err(TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "内置策略返回了无效头像",
        )),
    }
}

pub(crate) fn computeNextRunAt(timer: &BotTimer, from: DateTime<Utc>) -> Option<String> {
    if !timer.enabled {
        return None;
    }
    match &timer.schedule {
        BotSchedule::Once { at } => {
            if timer.lastRunAt.is_some() {
                None
            } else {
                Some(at.clone())
            }
        }
        BotSchedule::Interval { minutes } => {
            let fromMs = from.timestamp_millis();
            let dueMs = timer
                .lastRunAt
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.timestamp_millis() + i64::from(*minutes) * 60_000)
                .unwrap_or(fromMs);
            let target = DateTime::<Utc>::from_timestamp_millis(dueMs.max(fromMs))?;
            Some(target.to_rfc3339_opts(SecondsFormat::Millis, true))
        }
        BotSchedule::Daily { time } => {
            let (hour, minute) = parseDailyTime(time)?;
            let localFrom = from.with_timezone(&Local);
            let naiveTime = NaiveTime::from_hms_opt(hour, minute, 0)?;
            let resolveLocal = |date: chrono::NaiveDate| -> Option<DateTime<Utc>> {
                let dt = date.and_time(naiveTime);
                match Local.from_local_datetime(&dt) {
                    LocalResult::Single(t) => Some(t.with_timezone(&Utc)),
                    LocalResult::Ambiguous(t, _) => Some(t.with_timezone(&Utc)),
                    LocalResult::None => {
                        // 夏令时跳变缺口：顺延 1 小时（与 JS Date.setHours 跨 DST 行为一致）
                        let shifted = dt + chrono::Duration::hours(1);
                        Local
                            .from_local_datetime(&shifted)
                            .earliest()
                            .map(|t| t.with_timezone(&Utc))
                    }
                }
            };
            let today = resolveLocal(localFrom.date_naive())?;
            let target = if today <= from {
                let nextDay = localFrom.date_naive().checked_add_days(Days::new(1))?;
                resolveLocal(nextDay)?
            } else {
                today
            };
            Some(target.to_rfc3339_opts(SecondsFormat::Millis, true))
        }
    }
}

pub(crate) fn isTimerDue(timer: &BotTimer, now: DateTime<Utc>) -> bool {
    timer.enabled
        && timer
            .nextRunAt
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .is_some_and(|dt| dt.with_timezone(&Utc) <= now)
}

fn storageErr(error: StorageError) -> TurnError {
    TurnError {
        status: StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        message: error.to_string(),
        code: Some(error.code().to_owned()),
    }
}

fn folderMissing() -> TurnError {
    TurnError::new(StatusCode::NOT_FOUND, "分组不存在，请刷新后重试")
}

fn withoutItems(folders: &[BotFolder], files: &[String]) -> Vec<BotFolder> {
    folders
        .iter()
        .filter_map(|folder| {
            let items: Vec<String> = folder
                .items
                .iter()
                .filter(|f| !files.contains(f))
                .cloned()
                .collect();
            (!items.is_empty()).then(|| BotFolder {
                id: folder.id.clone(),
                name: folder.name.clone(),
                items,
            })
        })
        .collect()
}

pub(crate) fn forgetBot(registry: &mut BotRegistry, file: &str) {
    registry.bots.remove(file);
    let removed = vec![file.to_owned()];
    registry.folders = withoutItems(&registry.folders, &removed);
    let validFolders: HashSet<String> = registry
        .folders
        .iter()
        .map(|f| format!("folder:{}", f.id))
        .collect();
    registry
        .dockOrder
        .retain(|entry| entry != file && (!entry.starts_with("folder:") || validFolders.contains(entry)));
}

pub(crate) fn releaseExclusivePluginsFromOthers(
    registry: &mut BotRegistry,
    ownerFile: &str,
    tools: &[String],
) {
    let claimed: Vec<&str> = tools
        .iter()
        .map(String::as_str)
        .filter(|name| isExclusiveToolPlugin(name))
        .collect();
    if claimed.is_empty() {
        return;
    }
    for (otherFile, otherMeta) in &mut registry.bots {
        if otherFile == ownerFile {
            continue;
        }
        if let Some(plugins) = &mut otherMeta.plugins
            && !plugins.tools.is_empty()
        {
            plugins.tools.retain(|name| !claimed.contains(&name.as_str()));
        }
    }
}

/// 进程内 `bots.json` 的唯一写者。
pub struct BotRegistryStore {
    bots: PathBuf,
}

impl BotRegistryStore {
    pub fn new(bots: PathBuf) -> Self {
        Self { bots }
    }

    pub fn botsRoot(&self) -> &Path {
        &self.bots
    }

    fn canonicalHome(&self) -> Result<PathBuf, TurnError> {
        dunce::canonicalize(&self.bots)
            .map_err(|e| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("无法解析 Coda 目录：{e}")))
    }

    fn parse(bytes: Option<Vec<u8>>) -> Result<BotRegistry, TurnError> {
        let Some(bytes) = bytes else {
            return Ok(BotRegistry::default());
        };
        let reg: BotRegistry = serde_json::from_slice(&bytes).map_err(|_| {
            TurnError::new(
                StatusCode::CONFLICT,
                "Coda 登记文件 bots.json 结构无效，请检查后重试",
            )
        })?;
        validateRegistry(&reg)?;
        Ok(reg)
    }

    fn load(files: &ScopedFiles) -> Result<BotRegistry, TurnError> {
        match files.read(registryFileName, readLimit) {
            Ok(bytes) => Self::parse(Some(bytes)),
            Err(error) if error.code() == "ENOENT" => Ok(BotRegistry::default()),
            Err(error) => Err(storageErr(error)),
        }
    }

    fn save(home: &Path, files: &ScopedFiles, registry: &BotRegistry) -> Result<(), TurnError> {
        validateRegistry(registry)?;
        let mut bytes = serde_json::to_vec_pretty(registry)
            .map_err(|_| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, "序列化 bots.json 失败"))?;
        bytes.push(b'\n');
        files
            .write(registryFileName, &bytes, WriteMode::Atomic, None)
            .map_err(storageErr)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(
                home.join(registryFileName),
                std::fs::Permissions::from_mode(0o600),
            );
        }
        Ok(())
    }

    /// 读当前 `bots.json` 快照（目录或文件不存在时返回空登记，不创建目录）。须在阻塞线程调用。
    pub fn read(&self) -> Result<BotRegistry, TurnError> {
        let home = match dunce::canonicalize(&self.bots) {
            Ok(path) => path,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BotRegistry::default()),
            Err(e) => {
                return Err(TurnError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("无法解析 Coda 目录：{e}"),
                ));
            }
        };
        let files = ScopedFiles::openUnleased(&home).map_err(storageErr)?;
        Self::load(&files)
    }

    /// 进程内 `WriteQueue` 独占写锁串行读改写 `bots.json`。须在阻塞线程调用。
    pub fn update<T>(
        &self,
        mutate: impl FnOnce(&Path, &ScopedFiles, &mut BotRegistry) -> Result<T, TurnError>,
    ) -> Result<(T, BotRegistry), TurnError> {
        let home = self.canonicalHome()?;
        let key = PathKey::resolve(&home)
            .map_err(storageErr)?
            .joinParts(&[registryFileName]);
        let scope = Uuid::new_v4().to_string();
        let _queue = WriteQueue::global()
            .acquireLocal(
                std::slice::from_ref(&key),
                LockKind::Write,
                false,
                Some(&scope),
                Some(lockWait),
            )
            .map_err(storageErr)?;
        let files = ScopedFiles::openUnleasedScoped(&home, &scope).map_err(storageErr)?;
        let mut registry = Self::load(&files)?;
        let result = mutate(&home, &files, &mut registry)?;
        Self::save(&home, &files, &registry)?;
        Ok((result, registry))
    }

    /// 串行读改写并在写盘后执行收尾（如清理孤儿头像）。须在阻塞线程调用。
    pub fn updateAndPruneAvatars<T>(
        &self,
        mutate: impl FnOnce(&Path, &ScopedFiles, &mut BotRegistry) -> Result<T, TurnError>,
    ) -> Result<(T, BotRegistry), TurnError> {
        let home = self.canonicalHome()?;
        let (result, registry) = self.update(mutate)?;
        let _ = pruneUnusedBotAvatars(&home, &registry);
        Ok((result, registry))
    }

    /// 常规路径只读不写盘；默认 Coda 缺失或会话文件被外部删除时持锁自愈重建并清理孤儿头像。
    pub fn ensureDefaultBot(
        &self,
        createSession: impl FnOnce(&Path) -> Result<String, TurnError>,
    ) -> Result<(String, BotRegistry), TurnError> {
        let home = self.canonicalHome()?;
        let files = ScopedFiles::openUnleased(&home).map_err(storageErr)?;
        let current = Self::load(&files)?;
        if let Some(known) = current
            .bots
            .iter()
            .find(|(_, meta)| meta.isDefault == Some(true))
            .map(|(file, _)| file.clone())
        {
            let sessionRel = format!(".agent/sessions/{known}");
            let exists = match files.stat(&sessionRel) {
                Ok(m) => m.kind == coda_core::storage::FileKind::File,
                Err(e) if e.code() == "ENOENT" => false,
                Err(e) => return Err(storageErr(e)),
            };
            if exists {
                files.mkdir(&storeId(&known), true).map_err(storageErr)?;
                return Ok((known, current));
            }
        }
        let mut createOpt = Some(createSession);
        let mut cleanedOld = false;
        let (file, reg) = self.update(|home, scoped, registry| {
            let known = registry
                .bots
                .iter()
                .find(|(_, meta)| meta.isDefault == Some(true))
                .map(|(file, _)| file.clone());
            if let Some(ref existing) = known {
                let exists = match scoped.stat(&format!(".agent/sessions/{existing}")) {
                    Ok(m) => m.kind == coda_core::storage::FileKind::File,
                    Err(e) if e.code() == "ENOENT" => false,
                    Err(e) => return Err(storageErr(e)),
                };
                if exists {
                    scoped.mkdir(&storeId(existing), true).map_err(storageErr)?;
                    return Ok(existing.clone());
                }
            }
            let creator = createOpt.take().ok_or_else(|| {
                TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, "无法创建默认 Coda")
            })?;
            let newFile = creator(home)?;
            scoped.mkdir(&storeId(&newFile), true).map_err(storageErr)?;
            if let Some(old) = known {
                forgetBot(registry, &old);
                cleanedOld = true;
            }
            registry.bots.insert(
                newFile.clone(),
                BotMeta {
                    isDefault: Some(true),
                    timers: Vec::new(),
                    ..Default::default()
                },
            );
            Ok(newFile)
        })?;
        if cleanedOld {
            let _ = pruneUnusedBotAvatars(&home, &reg);
        }
        Ok((file, reg))
    }

    pub fn createFolder(&self, name: String, items: Vec<String>) -> Result<BotFolder, TurnError> {
        let (folder, _) = self.update(|_, _, registry| {
            if registry.folders.len() >= maxFolders {
                return Err(TurnError::new(
                    StatusCode::CONFLICT,
                    format!("最多 {maxFolders} 个分组"),
                ));
            }
            let folder = BotFolder {
                id: Uuid::new_v4().to_string(),
                name,
                items: items.clone(),
            };
            let mut nextFolders = withoutItems(&registry.folders, &items);
            nextFolders.push(folder.clone());
            let validFolderKeys: HashSet<String> = nextFolders
                .iter()
                .map(|f| format!("folder:{}", f.id))
                .collect();
            let folderKey = format!("folder:{}", folder.id);
            let mut inserted = false;
            let mut nextOrder = Vec::new();
            for entry in &registry.dockOrder {
                if items.contains(entry) {
                    if !inserted {
                        nextOrder.push(folderKey.clone());
                        inserted = true;
                    }
                    continue;
                }
                if entry.starts_with("folder:") && !validFolderKeys.contains(entry) {
                    continue;
                }
                nextOrder.push(entry.clone());
            }
            if !registry.dockOrder.is_empty() && !inserted {
                nextOrder.push(folderKey);
            }
            registry.folders = nextFolders;
            registry.dockOrder = nextOrder;
            Ok(folder)
        })?;
        Ok(folder)
    }

    pub fn renameFolder(&self, id: &str, name: String) -> Result<(), TurnError> {
        self.update(|_, _, registry| {
            let Some(folder) = registry.folders.iter_mut().find(|f| f.id == id) else {
                return Err(folderMissing());
            };
            folder.name = name;
            Ok(())
        })?;
        Ok(())
    }

    pub fn moveToFolder(&self, file: &str, id: Option<&str>) -> Result<(), TurnError> {
        self.update(|_, _, registry| {
            if let Some(targetId) = id {
                let Some(target) = registry.folders.iter().find(|f| f.id == targetId) else {
                    return Err(folderMissing());
                };
                if target.items.iter().any(|item| item == file) {
                    return Ok(());
                }
                if target.items.len() >= maxFolderItems {
                    return Err(TurnError::new(
                        StatusCode::CONFLICT,
                        format!("每个分组最多 {maxFolderItems} 个"),
                    ));
                }
            }
            let prevFolderId = registry
                .folders
                .iter()
                .find(|f| f.items.iter().any(|item| item == file))
                .map(|f| f.id.clone());
            let mut nextFolders = withoutItems(&registry.folders, &[file.to_owned()]);
            if let Some(targetId) = id
                && let Some(target) = nextFolders.iter_mut().find(|f| f.id == targetId)
            {
                target.items.push(file.to_owned());
            }
            let validFolderKeys: HashSet<String> = nextFolders
                .iter()
                .map(|f| format!("folder:{}", f.id))
                .collect();
            if !registry.dockOrder.is_empty() {
                let mut cleaned: Vec<String> = registry
                    .dockOrder
                    .iter()
                    .filter(|entry| {
                        entry.as_str() != file
                            && (!entry.starts_with("folder:") || validFolderKeys.contains(*entry))
                    })
                    .cloned()
                    .collect();
                if id.is_none()
                    && let Some(prevId) = prevFolderId
                {
                    let prevKey = format!("folder:{prevId}");
                    let prevIndex = registry.dockOrder.iter().position(|e| e == &prevKey);
                    if let Some(idx) = prevIndex
                        && !validFolderKeys.contains(&prevKey)
                    {
                        let mut nextOrder = registry.dockOrder.clone();
                        nextOrder.splice(idx..=idx, std::iter::once(file.to_owned()));
                        registry.dockOrder = nextOrder
                            .into_iter()
                            .filter(|entry| {
                                !entry.starts_with("folder:") || validFolderKeys.contains(entry)
                            })
                            .collect();
                    } else {
                        if let Some(anchor) = cleaned.iter().position(|e| e == &prevKey) {
                            cleaned.insert(anchor + 1, file.to_owned());
                        } else {
                            cleaned.push(file.to_owned());
                        }
                        registry.dockOrder = cleaned;
                    }
                } else {
                    registry.dockOrder = cleaned;
                }
            }
            registry.folders = nextFolders;
            Ok(())
        })?;
        Ok(())
    }

    pub fn removeFolder(&self, id: &str) -> Result<(), TurnError> {
        self.update(|_, _, registry| {
            let Some(pos) = registry.folders.iter().position(|f| f.id == id) else {
                return Err(folderMissing());
            };
            let target = registry.folders.remove(pos);
            if !registry.dockOrder.is_empty() {
                let folderKey = format!("folder:{id}");
                let mut seen = HashSet::new();
                let mut next = Vec::new();
                for entry in &registry.dockOrder {
                    if entry == &folderKey {
                        for item in &target.items {
                            if seen.insert(item.clone()) {
                                next.push(item.clone());
                            }
                        }
                    } else if seen.insert(entry.clone()) {
                        next.push(entry.clone());
                    }
                }
                next.truncate(maxDockOrderItems);
                registry.dockOrder = next;
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn saveDockOrder(
        &self,
        dockOrder: Option<Vec<String>>,
        folderId: Option<&str>,
        folderItems: Option<Vec<String>>,
    ) -> Result<(), TurnError> {
        self.update(|_, _, registry| {
            if let (Some(fid), Some(items)) = (folderId, folderItems) {
                let Some(target) = registry.folders.iter_mut().find(|f| f.id == fid) else {
                    return Err(folderMissing());
                };
                let currentSet: HashSet<&str> =
                    target.items.iter().map(String::as_str).collect();
                let mut seen = HashSet::new();
                let mut reordered = Vec::with_capacity(target.items.len());
                for item in items {
                    if currentSet.contains(item.as_str()) && seen.insert(item.clone()) {
                        reordered.push(item);
                    }
                }
                for item in &target.items {
                    if seen.insert(item.clone()) {
                        reordered.push(item.clone());
                    }
                }
                target.items = reordered;
            }
            if let Some(order) = dockOrder {
                let mut seen = HashSet::new();
                let mut deduped = Vec::with_capacity(order.len());
                for item in order {
                    if seen.insert(item.clone()) {
                        deduped.push(item);
                    }
                }
                registry.dockOrder = deduped;
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn saveTimer(
        &self,
        file: &str,
        input: BotTimerInput,
        localClient: bool,
        restricted: bool,
        cloudRelay: Option<CloudRelayIdentity>,
    ) -> Result<Vec<BotTimer>, TurnError> {
        let now = Utc::now();
        let (timers, _) = self.update(|_, _, registry| {
            let meta = registry.bots.entry(file.to_owned()).or_default();
            let existingIdx = match input.id.as_deref() {
                Some(id) => match meta.timers.iter().position(|t| t.id == id) {
                    Some(idx) => Some(idx),
                    None => {
                        return Err(TurnError::new(
                            StatusCode::NOT_FOUND,
                            "例行任务不存在，请刷新后重试",
                        ));
                    }
                },
                None => None,
            };
            if existingIdx.is_none() && meta.timers.len() >= maxTimers {
                return Err(TurnError::new(
                    StatusCode::CONFLICT,
                    format!("每个 Coda 最多 {maxTimers} 个例行任务"),
                ));
            }
            let previous = existingIdx.map(|idx| &meta.timers[idx]);
            let rescheduled = previous.is_none_or(|prev| prev.schedule != input.schedule);
            let mut timer = BotTimer {
                id: previous
                    .map(|p| p.id.clone())
                    .unwrap_or_else(|| Uuid::new_v4().to_string()),
                title: input.title,
                prompt: input.prompt,
                schedule: input.schedule,
                enabled: input.enabled,
                modelId: input.modelId,
                localClient,
                restricted: Some(restricted),
                cloudRelay,
                lastRunAt: if rescheduled {
                    None
                } else {
                    previous.and_then(|p| p.lastRunAt.clone())
                },
                lastError: if rescheduled {
                    None
                } else {
                    previous.and_then(|p| p.lastError.clone())
                },
                nextRunAt: None,
            };
            timer.nextRunAt = computeNextRunAt(&timer, now);
            if let Some(idx) = existingIdx {
                meta.timers[idx] = timer;
            } else {
                meta.timers.push(timer);
            }
            Ok(meta.timers.clone())
        })?;
        Ok(timers)
    }

    pub fn removeTimer(&self, file: &str, id: &str) -> Result<Vec<BotTimer>, TurnError> {
        let (timers, _) = self.update(|_, _, registry| {
            let Some(meta) = registry.bots.get_mut(file) else {
                return Err(TurnError::new(
                    StatusCode::NOT_FOUND,
                    "例行任务不存在，请刷新后重试",
                ));
            };
            let before = meta.timers.len();
            meta.timers.retain(|t| t.id != id);
            if meta.timers.len() == before {
                return Err(TurnError::new(
                    StatusCode::NOT_FOUND,
                    "例行任务不存在，请刷新后重试",
                ));
            }
            Ok(meta.timers.clone())
        })?;
        Ok(timers)
    }

    pub fn savePlugins(
        &self,
        file: &str,
        plugins: Option<BotPlugins>,
    ) -> Result<Option<BotPlugins>, TurnError> {
        let (saved, _) = self.update(|_, _, registry| {
            let meta = registry.bots.entry(file.to_owned()).or_default();
            if meta.members.is_some() {
                return Err(TurnError::bad("群聊主持不直接绑定插件，请为群成员分别绑定"));
            }
            let Some(plugins) = plugins else {
                meta.plugins = None;
                return Ok(None);
            };
            let dedup = |items: Vec<String>| -> Vec<String> {
                let mut seen = HashSet::new();
                let mut out = Vec::new();
                for item in items {
                    let trimmed = item.trim().to_owned();
                    if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
                        out.push(trimmed);
                    }
                }
                out
            };
            let saved = BotPlugins {
                tools: dedup(plugins.tools),
                skills: dedup(plugins.skills),
            };
            if saved.tools.iter().any(|t| t == "mailbox") {
                return Err(TurnError::forbidden(
                    "请在「设置 → 扩展 → 插件 → 邮箱」中管理绑定",
                ));
            }
            releaseExclusivePluginsFromOthers(registry, file, &saved.tools);
            let meta = registry.bots.entry(file.to_owned()).or_default();
            meta.plugins = Some(saved.clone());
            Ok(Some(saved))
        })?;
        Ok(saved)
    }

    pub fn bindExclusivePlugin(&self, file: &str, pluginName: &str) -> Result<(), TurnError> {
        if !isExclusiveToolPlugin(pluginName) {
            return Ok(());
        }
        self.update(|_, _, registry| {
            let isGroup = registry
                .bots
                .get(file)
                .is_some_and(|meta| meta.members.is_some());
            if isGroup {
                return Ok(());
            }
            releaseExclusivePluginsFromOthers(registry, file, &[pluginName.to_owned()]);
            let meta = registry.bots.entry(file.to_owned()).or_default();
            if let Some(plugins) = &mut meta.plugins
                && !plugins.tools.iter().any(|t| t == pluginName)
            {
                plugins.tools.push(pluginName.to_owned());
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn savePersona(
        &self,
        file: &str,
        persona: Option<&str>,
    ) -> Result<Option<String>, TurnError> {
        let (saved, _) = self.update(|_, _, registry| {
            let meta = registry.bots.entry(file.to_owned()).or_default();
            if meta.members.is_some() {
                return Err(TurnError::bad(
                    "群聊主持不直接设置角色人设，请为群成员分别设置",
                ));
            }
            if findBotPreset(meta.preset.as_deref()).is_some() {
                return Err(TurnError::bad(
                    "内置预设 Coda 的角色人设是固定的，请新建普通 Coda 设置专属人设",
                ));
            }
            let trimmed = persona.map(str::trim).unwrap_or("");
            if trimmed.is_empty() {
                if meta.persona.is_some() && meta.isDefault != Some(true) {
                    meta.intro = None;
                }
                meta.persona = None;
                return Ok(None);
            }
            if utf16Len(trimmed) > maxPersonaLength {
                return Err(TurnError::bad("参数错误"));
            }
            if meta.persona.as_deref() != Some(trimmed) && meta.isDefault != Some(true) {
                meta.intro = None;
            }
            meta.persona = Some(trimmed.to_owned());
            Ok(Some(trimmed.to_owned()))
        })?;
        Ok(saved)
    }

    pub fn addGroupMembers(
        &self,
        file: &str,
        membersToAdd: &[String],
        validSingleFiles: &HashSet<String>,
    ) -> Result<Vec<String>, TurnError> {
        let (next, _) = self.update(|_, _, registry| {
            if !registry
                .bots
                .get(file)
                .is_some_and(|meta| meta.members.is_some())
            {
                return Err(TurnError::bad("只有已创建的群聊才能新增成员"));
            }
            let mut additions = Vec::new();
            let mut addSeen = HashSet::new();
            for item in membersToAdd {
                if !isValidBotFile(item) {
                    return Err(TurnError::bad("参数错误"));
                }
                if addSeen.insert(item.clone()) {
                    additions.push(item.clone());
                }
            }
            if additions.is_empty() {
                return Err(TurnError::bad("请选择要新增的群聊成员"));
            }
            if additions.iter().any(|member| {
                member == file
                    || !validSingleFiles.contains(member)
                    || registry
                        .bots
                        .get(member)
                        .is_some_and(|m| m.members.is_some())
            }) {
                return Err(TurnError::bad(
                    "群聊成员必须是不重复的已有单个 Coda，请刷新后重试",
                ));
            }
            let existingMembers = registry.bots[file].members.clone().unwrap_or_default();
            let current: Vec<String> = existingMembers
                .into_iter()
                .filter(|member| {
                    validSingleFiles.contains(member)
                        && !registry
                            .bots
                            .get(member)
                            .is_some_and(|m| m.members.is_some())
                })
                .collect();
            let currentLen = current.len();
            let mut next = Vec::new();
            let mut seen = HashSet::new();
            for item in current.into_iter().chain(additions) {
                if seen.insert(item.clone()) {
                    next.push(item);
                }
            }
            if next.len() > maxGroupMembers {
                return Err(TurnError::new(
                    StatusCode::CONFLICT,
                    format!("群聊最多 {maxGroupMembers} 位成员"),
                ));
            }
            if next.len() < 2 {
                return Err(TurnError::bad("群聊至少需要 2 位成员"));
            }
            let meta = registry.bots.get_mut(file).unwrap();
            if next.len() != currentLen {
                meta.intro = None;
            }
            meta.members = Some(next.clone());
            Ok(next)
        })?;
        Ok(next)
    }

    pub fn saveWorkspace(
        &self,
        file: &str,
        workspace: Option<String>,
    ) -> Result<Option<String>, TurnError> {
        let (saved, _) = self.update(|_, _, registry| {
            let meta = registry.bots.entry(file.to_owned()).or_default();
            if meta.members.is_some() {
                return Err(TurnError::bad(
                    "群聊主持不直接绑定工作区，请为群成员分别设置",
                ));
            }
            meta.workspace = workspace.clone();
            Ok(workspace)
        })?;
        Ok(saved)
    }

    pub fn saveIntroIfUnchanged(
        &self,
        file: &str,
        personaSnapshot: Option<&str>,
        membersSnapshot: &str,
        existingFiles: &HashSet<String>,
        intro: BotIntro,
    ) -> Result<(), TurnError> {
        self.update(|_, _, registry| {
            let current = registry.bots.entry(file.to_owned()).or_default();
            if current.persona.as_deref() != personaSnapshot {
                return Ok(());
            }
            let currentMembers = current
                .members
                .as_ref()
                .map(|items| {
                    items
                        .iter()
                        .filter(|m| existingFiles.contains(*m))
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default();
            if currentMembers != membersSnapshot {
                return Ok(());
            }
            current.intro = Some(intro);
            Ok(())
        })?;
        Ok(())
    }

    /// 供后台调度器使用：在串行队列内重新核对并领取到期任务。
    pub fn claimTimer(
        &self,
        file: &str,
        id: &str,
        isBusy: impl FnOnce() -> bool,
        retryMs: i64,
    ) -> Result<Option<(BotTimer, String)>, TurnError> {
        let now = Utc::now();
        let (claimed, _) = self.update(|_, _, registry| {
            let Some(meta) = registry.bots.get_mut(file) else {
                return Ok(None);
            };
            let Some(idx) = meta.timers.iter().position(|t| t.id == id) else {
                return Ok(None);
            };
            let timer = meta.timers[idx].clone();
            if !isTimerDue(&timer, now) {
                return Ok(None);
            }
            if isBusy() {
                let retryAt = DateTime::<Utc>::from_timestamp_millis(now.timestamp_millis() + retryMs)
                    .unwrap_or(now)
                    .to_rfc3339_opts(SecondsFormat::Millis, true);
                meta.timers[idx].nextRunAt = Some(retryAt);
                return Ok(None);
            }
            let lastRunAt = now.to_rfc3339_opts(SecondsFormat::Millis, true);
            let mut next = timer.clone();
            next.lastRunAt = Some(lastRunAt.clone());
            next.lastError = None;
            next.nextRunAt = computeNextRunAt(&next, now);
            meta.timers[idx] = next;
            Ok(Some((timer, lastRunAt)))
        })?;
        Ok(claimed)
    }

    /// 仅当任务自领取后未被修改（`lastRunAt` 未变）时回写错误或 EBUSY 重试。
    pub fn patchTimerAfterRun(
        &self,
        file: &str,
        claimedRunAt: &str,
        previousTimer: &BotTimer,
        busyRetryMs: Option<i64>,
        errorMessage: &str,
    ) -> Result<(), TurnError> {
        let now = Utc::now();
        let id = previousTimer.id.as_str();
        self.update(|_, _, registry| {
            let Some(meta) = registry.bots.get_mut(file) else {
                return Ok(());
            };
            let Some(current) = meta.timers.iter_mut().find(|t| t.id == id) else {
                return Ok(());
            };
            if current.lastRunAt.as_deref() != Some(claimedRunAt) {
                return Ok(());
            }
            if let Some(retryMs) = busyRetryMs {
                current.lastRunAt = previousTimer.lastRunAt.clone();
                current.lastError = previousTimer.lastError.clone();
                current.nextRunAt = if current.enabled {
                    DateTime::<Utc>::from_timestamp_millis(now.timestamp_millis() + retryMs)
                        .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
                } else {
                    None
                };
            } else {
                let clipped: String = errorMessage.chars().take(500).collect();
                current.lastError = Some(clipped);
            }
            Ok(())
        })?;
        Ok(())
    }
}

/// 展开 `~` 目录前缀（对齐 `expandTildeDirectory`）。
pub(crate) fn expandTildeDirectory(rawPath: &str) -> String {
    let trimmed = rawPath.trim();
    let Some(home) = std::env::home_dir() else {
        return trimmed.to_owned();
    };
    if trimmed == "~" {
        return home.to_string_lossy().into_owned();
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        return home.join(rest).to_string_lossy().into_owned();
    }
    trimmed.to_owned()
}

/// 校验并规范化单个 Coda 绑定的外部文件夹工作区（对齐 `normalizeBotWorkspace`）。
pub(crate) fn normalizeBotWorkspace(
    home: &Path,
    file: &str,
    directory: Option<&str>,
    resolveDirectory: impl FnOnce(&str) -> Result<PathBuf, TurnError>,
) -> Result<Option<String>, TurnError> {
    let trimmed = directory.map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return Ok(None);
    }
    let expanded = expandTildeDirectory(trimmed);
    let resolved = resolveDirectory(&expanded)?;
    if resolved.parent().is_none() || resolved.parent() == Some(resolved.as_path()) {
        return Err(TurnError::bad(
            "不能将文件系统根目录直接绑定为工作区，请选择具体文件夹",
        ));
    }
    let canonicalHome = dunce::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    if resolved == canonicalHome {
        return Err(TurnError::bad(
            "不能绑定 ~/.coda 顶层目录，请选择具体工作文件夹",
        ));
    }
    if let Ok(rel) = resolved.strip_prefix(&canonicalHome) {
        let sid = storeId(file);
        if resolved == canonicalHome.join(&sid) {
            return Ok(None);
        }
        let top = rel
            .components()
            .next()
            .and_then(|c| c.as_os_str().to_str())
            .unwrap_or("");
        if top.eq_ignore_ascii_case(".agent")
            || (isBotStoreId(top) && !top.eq_ignore_ascii_case(&sid))
        {
            return Err(TurnError::bad(
                "不能绑定 Coda 内部目录或其他 Coda 的专属文件夹",
            ));
        }
    }
    Ok(Some(resolved.to_string_lossy().into_owned()))
}

/// 将 `BotRegistry` 转为与旧结构兼容的 JSON `Value`（供列表或兼容读取复用）。
pub(crate) fn registryToValue(registry: &BotRegistry) -> Value {
    serde_json::to_value(registry).unwrap_or_else(|_| json!({"formatVersion":1,"bots":{},"folders":[],"dockOrder":[]}))
}

pub(crate) fn parseTimerInput(map: &Map<String, Value>) -> Result<BotTimerInput, TurnError> {
    let invalid = || TurnError::bad("参数错误");
    let id = match map.get("id") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if isValidWordId(s) => Some(s.clone()),
        _ => return Err(invalid()),
    };
    let title = map
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| (1..=40).contains(&utf16Len(s)))
        .ok_or_else(invalid)?
        .to_owned();
    let prompt = map
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| (1..=4000).contains(&utf16Len(s)))
        .ok_or_else(invalid)?
        .to_owned();
    let enabled = map
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(invalid)?;
    let modelId = map
        .get("modelId")
        .and_then(Value::as_str)
        .filter(|s| (1..=256).contains(&utf16Len(s)))
        .ok_or_else(invalid)?
        .to_owned();
    let scheduleVal = map.get("schedule").ok_or_else(invalid)?;
    let schedule: BotSchedule = serde_json::from_value(scheduleVal.clone()).map_err(|_| invalid())?;
    validateSchedule(&schedule).map_err(|_| invalid())?;
    Ok(BotTimerInput {
        id,
        title,
        prompt,
        schedule,
        enabled,
        modelId,
    })
}
