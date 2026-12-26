//! N4-D：设置与个性化原生路由（9 个 method/path）与 `settings.json` 单一写者。
//!
//! 接管路径：
//! - `GET /api/settings/get`、`PUT /api/settings/save`
//! - `GET /api/settings/kernelStatus`、`GET /api/settings/systemPrompt`
//! - `GET /api/settings/personalization/get`、`PUT /api/settings/personalization/save`
//! - `POST /api/settings/personalization/clearMemories`、`GET /api/settings/personalization/embeddingModels`
//! - `POST /api/audioTranscription/config`
pub(crate) mod harnessArchive;
mod memory;
mod personalization;
mod restricted;
mod store;
mod validate;
mod zod;

#[cfg(feature = "science")]
pub(crate) use memory::readProjectDisplayName as readWorkspaceDisplayName;
pub use store::{SettingsStore, StoreError};

use super::{Caller, Control, Fail, Reply, guard};
use crate::{
    approval::redactSecrets,
    dispatch::{LocaleService, RequestSource},
    tools::trimJs,
    turn::TurnError,
};
use axum::http::{HeaderMap, StatusCode};
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

pub(super) use crate::settings::harnessProjectKey;

static defaultWorkPrompt: LazyLock<String> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/workPrompt.json")))
        .expect("内置默认系统提示词无效")
});

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Get,
    Save,
    KernelStatus,
    SystemPrompt,
    PersonalizationGet,
    PersonalizationSave,
    PersonalizationClearMemories,
    PersonalizationEmbeddingModels,
    MemoryStatus,
    MemoryArchiveGet,
    MemoryArchiveSave,
    MemorySkillCopy,
    MemoryConsolidate,
    MemoryEntries,
    MemoryPromote,
    AudioTranscriptionConfig,
    HarnessArchivedGet,
    HarnessArchivedSave,
}

impl Op {
    pub(super) fn noStore(self) -> bool {
        matches!(
            self,
            Self::Get
                | Self::KernelStatus
                | Self::SystemPrompt
                | Self::PersonalizationGet
                | Self::PersonalizationSave
                | Self::PersonalizationClearMemories
                | Self::PersonalizationEmbeddingModels
                | Self::MemoryStatus
                | Self::MemoryArchiveGet
                | Self::MemoryArchiveSave
                | Self::MemorySkillCopy
                | Self::MemoryConsolidate
                | Self::MemoryEntries
                | Self::MemoryPromote
                | Self::HarnessArchivedGet
                | Self::HarnessArchivedSave
        )
    }
}

pub(crate) fn storeFail(error: StoreError) -> Fail {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    TurnError {
        status,
        message: if status.is_server_error() {
            "服务暂时不可用，请稍后再试".into()
        } else {
            error.message
        },
        code: error.code.map(str::to_owned),
    }
    .into()
}

fn extractLease(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("x-coda-lease")
        .and_then(|v| v.to_str().ok())
        .map(trimJs)
        .filter(|s| !s.is_empty())
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    headers: &HeaderMap,
    locale: &dyn LocaleService,
    input: &Map<String, Value>,
) -> Reply {
    let lease = extractLease(headers);
    match op {
        Op::Get => getSettings(control, caller).await,
        Op::Save => saveSettings(control, caller, lease, locale, input).await,
        Op::HarnessArchivedGet => harnessArchive::handle(false, control, caller, input).await,
        Op::HarnessArchivedSave => harnessArchive::handle(true, control, caller, input).await,
        Op::KernelStatus => kernelStatus(caller),
        Op::SystemPrompt => systemPrompt(caller),
        Op::PersonalizationGet => personalization::get(control, caller, locale, input).await,
        Op::PersonalizationSave => personalization::save(control, caller, locale, input).await,
        Op::PersonalizationClearMemories => {
            personalization::clearMemories(control, caller, lease, locale, input).await
        }
        Op::PersonalizationEmbeddingModels => {
            personalization::embeddingModels(control, caller).await
        }
        Op::MemoryStatus => memory::status(control, caller).await,
        Op::MemoryArchiveGet => memory::archiveGet(control, caller, lease, input).await,
        Op::MemoryArchiveSave => memory::archiveSave(control, caller, lease, input).await,
        Op::MemorySkillCopy => memory::skillCopy(control, caller, lease, input).await,
        Op::MemoryConsolidate => memory::consolidate(control, caller, lease, input).await,
        Op::MemoryEntries => memory::entries(control, caller, input).await,
        Op::MemoryPromote => memory::promote(control, caller, lease, input).await,
        Op::AudioTranscriptionConfig => {
            audioTranscriptionConfig(control, caller, locale, input).await
        }
    }
}

async fn getSettings(control: &Control, caller: &Caller) -> Reply {
    guard::appRequest(caller)?;
    let store = control.settings.clone();
    let settings = tokio::task::spawn_blocking(move || -> Result<Map<String, Value>, StoreError> {
        let root = store.read()?;
        let mut settings = root
            .get("settings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if restricted::cleanNodeMenu(&mut settings, store.dataDir())? {
            // 在写队列内重读并清理，避免 GET 清理覆盖并发的 PUT 保存。
            settings = store.updateIf(|map| {
                let mut current = map
                    .get("settings")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let changed = restricted::cleanNodeMenu(&mut current, store.dataDir())?;
                if changed {
                    map.insert("settings".into(), Value::Object(current.clone()));
                }
                Ok((current, changed))
            })?;
        }
        Ok(settings)
    })
    .await
    .map_err(|_| super::unavailable())?
    .map_err(storeFail)?;

    let mut view = if matches!(caller.source, RequestSource::Local) {
        Value::Object(settings)
    } else {
        redactSecrets(&Value::Object(settings))
    };
    if let Some(obj) = view.as_object_mut() {
        if caller.agentOperation || !matches!(caller.source, RequestSource::Local) {
            obj.remove("botLocalKernels");
        }
        if caller.agentOperation || !caller.allowLocalCustom() {
            obj.remove(crate::settings::harnessArchivedKey);
        }
        if !caller.allowLocalCustom()
            && let Some(stores) = obj.get_mut("stores").and_then(Value::as_object_mut)
        {
            stores.remove(harnessProjectKey);
        }
        let modelId = obj
            .get("botLastModel")
            .and_then(Value::as_object)
            .and_then(|pick| pick.get("modelId"));
        if restricted::isMagpieModelId(modelId) {
            obj.remove("botLastModel");
        }
    }
    Ok((view, "成功"))
}

// 只对变化的角色检查占用。正在进行的回复和等待授权的回合不能从另一窗口换掉内核。
fn checkKernelChange(
    host: &crate::desktop::DesktopHost,
    current: &Map<String, Value>,
    next: &mut Map<String, Value>,
    canPick: bool,
    registry: Option<&crate::bot::registry::BotRegistry>,
) -> Result<(), StoreError> {
    let field = "botLocalKernels";
    if current.get(field) == next.get(field) {
        return Ok(());
    }
    // 完整的设置快照不带此字段：桌面页面、普通接力和工具保存其他选项时保留磁盘上的选择，
    // 避免旧快照覆盖已批准手机或另一窗口按会话写入的内核。
    if !next.contains_key(field) {
        if let Some(saved) = current.get(field) {
            next.insert(field.into(), saved.clone());
        }
        return Ok(());
    }
    if !canPick {
        return Err(StoreError::forbidden("仅限桌面本机切换内核"));
    }
    let empty = Map::new();
    let before = current.get(field).and_then(Value::as_object).unwrap_or(&empty);
    let after = match next.get(field) {
        Some(Value::Object(choices)) => choices,
        Some(_) => return Err(StoreError::bad("内核选择无效")),
        None => &empty,
    };
    let changed = after.keys().chain(before.keys().filter(|file| !after.contains_key(*file)));
    for file in changed.filter(|file| before.get(*file) != after.get(*file)) {
        if let Some(choice) = after.get(file)
            && (!matches!(choice.as_str(), Some("codex" | "codexCoda" | "agy"))
                || !registry.and_then(|reg| reg.bots.get(file)).is_some_and(|bot| bot.members.is_none()))
        {
            return Err(StoreError::bad("请在已登记的单聊中选择可用内核"));
        }
        if host.hasActiveBotThreads(host.botsDir(), file) {
            return Err(StoreError {
                status: 409,
                code: Some("EBUSY"),
                message: "此角色仍有任务在进行，请结束后再切换内核".into(),
            });
        }
    }
    Ok(())
}

/// 按会话写入单聊内核，供电脑本机主人和已批准的 Bot 设备共用。返回写入后的完整选择表。
#[cfg(feature = "harness")]
pub(crate) async fn saveBotKernel(control: &Control, file: &str, kernel: &str) -> Result<Value, Fail> {
    let host = control.desktopHost.clone();
    if !control.nativeBot || host.isMobile() {
        return Err(TurnError::forbidden("仅限桌面本机切换内核").into());
    }
    if !crate::bot::registry::isValidBotFile(file)
        || !matches!(kernel, "codacli" | "codex" | "codexCoda" | "agy")
    {
        return Err(TurnError::bad("内核选择无效").into());
    }
    let store = control.settings.clone();
    let (file, kernel) = (file.to_owned(), kernel.to_owned());
    tokio::task::spawn_blocking(move || -> Result<Value, StoreError> {
        // 与完整保存相同：先读登记再进设置写队列。
        let registry = host
            .botRegistry()
            .read()
            .map_err(|_| StoreError::bad("读取角色列表失败"))?;
        store.update(|map| {
            let current = map
                .get("settings")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut next = current.clone();
            let mut choices = current
                .get("botLocalKernels")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if kernel == "codacli" {
                choices.remove(&file);
            } else {
                choices.insert(file.clone(), json!(kernel));
            }
            next.insert("botLocalKernels".into(), Value::Object(choices.clone()));
            checkKernelChange(&host, &current, &mut next, true, Some(&registry))?;
            map.insert("settings".into(), Value::Object(next));
            Ok(Value::Object(choices))
        })
    })
    .await
    .map_err(|_| super::unavailable())?
    .map_err(storeFail)
}

#[cfg(feature = "harness")]
const permissionModes: [&str; 3] = ["auto", "ask", "full"];

/// 所有 Coda 共用的权限模式，未知值按默认的「自动」。
#[cfg(feature = "harness")]
pub(crate) fn permissionMode(control: &Control) -> Result<String, Fail> {
    let map = control.settings.read().map_err(|_| super::unavailable())?;
    let mode = map.get("settings").and_then(|s| s["botPermissionMode"].as_str());
    Ok(mode.filter(|m| permissionModes.contains(m)).unwrap_or("auto").to_owned())
}

/// 已批准的 Harness 设备切换权限模式（HD-D11），下一次工具调用生效。
#[cfg(feature = "harness")]
pub(crate) async fn savePermissionMode(control: &Control, mode: &str) -> Result<String, Fail> {
    if !permissionModes.contains(&mode) {
        return Err(TurnError::bad("权限模式无效").into());
    }
    let store = control.settings.clone();
    let mode = mode.to_owned();
    tokio::task::spawn_blocking(move || {
        store.update(|map| {
            let settings = map.entry("settings").or_insert_with(|| json!({}));
            let fields = settings.as_object_mut().ok_or_else(|| StoreError::bad("设置格式无效"))?;
            fields.insert("botPermissionMode".into(), json!(mode));
            Ok(mode.clone())
        })
    })
    .await
    .map_err(|_| super::unavailable())?
    .map_err(storeFail)
}

async fn saveSettings(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    locale: &dyn LocaleService,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    let mut incoming = validate::validateSettingsSave(input, &caller.language, locale)?.clone();
    if incoming.contains_key("botLocalKernels")
        && (caller.agentOperation || !matches!(caller.source, RequestSource::Local))
    {
        return Err(TurnError::forbidden("仅限桌面本机切换内核").into());
    }
    let source = caller.source.clone();
    let host = control.desktopHost.clone();
    let canPickKernel = cfg!(feature = "harness") && control.nativeBot && !host.isMobile()
        && guard::strictLocalWith(caller, "仅限桌面本机切换内核").is_ok() && !caller.agentOperation;
    let localOwner = caller.allowLocalCustom();
    let store = control.settings.clone();
    let memory = control.memory.clone();

    let nodeMenu =
        tokio::task::spawn_blocking(move || -> Result<(Value, crate::memory::MemoryConfig), StoreError> {
        // 先读登记再进设置写队列，避免与角色管理的锁次序相反。启动回合时仍按当前登记复核。
        let registry = if canPickKernel && incoming.contains_key("botLocalKernels") {
            Some(host.botRegistry().read().map_err(|_| StoreError::bad("读取角色列表失败"))?)
        } else {
            None
        };
        let (memoryConfig, nodeMenu) = store.update(|map| {
            let currentStored = map
                .get("settings")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            // 页面只在切换时带权限模式，没带就保留磁盘上的值，手机改过的不会被旧快照盖回去。
            if !incoming.contains_key("botPermissionMode")
                && let Some(mode) = currentStored.get("botPermissionMode")
            {
                incoming.insert("botPermissionMode".into(), mode.clone());
            }
            let mut next = match &source {
                RequestSource::Local => incoming,
                RequestSource::Paired(_) => {
                    restricted::protectDeviceSettings(&incoming, &currentStored)?
                }
                RequestSource::Relay(_) => {
                    let restored = restricted::keepDeviceSecrets(&incoming, &currentStored)?;
                    if restored.get("botPermissionMode") != currentStored.get("botPermissionMode")
                        && (restored.get("botPermissionMode").and_then(Value::as_str)==Some("full")
                            || currentStored.get("botPermissionMode").and_then(Value::as_str)==Some("full")) {
                        return Err(StoreError::forbidden("完全访问只能在电脑本机切换"));
                    }
                    for (section, field) in [
                        ("memory", "embeddingModelId"),
                        ("memory", "extractorModelId"),
                        ("memory", "consolidationModelId"),
                        ("personalization", "embeddingModelId"),
                    ] {
                        let nextId = restored
                            .get(section)
                            .and_then(|v| v.get(field))
                            .and_then(Value::as_str)
                            .map(trimJs);
                        let curId = currentStored
                            .get(section)
                            .and_then(|v| v.get(field))
                            .and_then(Value::as_str)
                            .map(trimJs);
                        if let Some(id) = nextId
                            && id.starts_with("custom:")
                            && Some(id) != curId
                        {
                            return Err(StoreError::forbidden(
                                "远端连接不能新选择本机离线自定义模型",
                            ));
                        }
                    }
                    restored
                }
            };
            checkKernelChange(&host, &currentStored, &mut next, canPickKernel, registry.as_ref())?;
            // 外部会话归档只经专门入口写入：完整保存一律保留磁盘上的表，避免旧快照覆盖手机或另一窗口的改动。
            next.remove(crate::settings::harnessArchivedKey);
            if let Some(saved) = currentStored.get(crate::settings::harnessArchivedKey) {
                next.insert(crate::settings::harnessArchivedKey.into(), saved.clone());
            }
            restricted::sanitizePersistedBotLastModel(&mut next, &currentStored);
            store::stripLegacyKeys(&mut next);
            restricted::cleanNodeMenu(&mut next, store.dataDir())?;

            // 双写同步个性化中的兼容键，防止旧前端入口读写冲突。
            if let Some(memObj) = next.get("memory").and_then(Value::as_object).cloned() {
                let pers = next
                    .entry("personalization")
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Some(persObj) = pers.as_object_mut() {
                    if let Some(enabled) = memObj.get("enabled").and_then(Value::as_bool) {
                        persObj.insert("memoryEnabled".into(), Value::Bool(enabled));
                    }
                    if let Some(emb) = memObj.get("embeddingModelId") {
                        if emb.as_str().is_some_and(|s| !trimJs(s).is_empty()) {
                            persObj.insert("embeddingModelId".into(), emb.clone());
                        } else {
                            persObj.remove("embeddingModelId");
                        }
                    }
                }
            }

            let nodeMenu = next
                .get("general")
                .and_then(Value::as_object)
                .and_then(|g| g.get("nodeMenu"))
                .cloned()
                .unwrap_or(Value::Null);

            if !localOwner {
                if let Some(stores) = next.get_mut("stores").and_then(Value::as_object_mut) {
                    stores.remove(harnessProjectKey);
                }
                if let Some(value) = currentStored.get("stores").and_then(|s| s.get(harnessProjectKey)) {
                    let stores = next.entry("stores").or_insert_with(|| json!({}));
                    let fields = stores.as_object_mut().ok_or_else(|| StoreError::forbidden("工程列表只能在电脑上修改"))?;
                    fields.insert(harnessProjectKey.to_owned(), value.clone());
                }
                for key in ["harness", "botPermissionMode"] {
                    if let Some(value) = currentStored.get(key) {
                        next.insert(key.to_owned(), value.clone());
                    } else { next.remove(key); }
                }
            }

            // 后台常驻与自启设置只经本机 `POST /api/desktop/startup` 写入：通用保存（含配对与接力）一律忽略传入值、保留磁盘原值，
            // 不按传入值报 403，免得远端页面带着加载时的旧快照保存其他设置时被拒。
            match currentStored.get("deviceLink") {
                Some(existing) => {
                    next.insert("deviceLink".into(), existing.clone());
                }
                None => {
                    next.remove("deviceLink");
                }
            }

            map.insert("settings".into(), Value::Object(next));
            let memoryConfig = crate::memory::parseSettingsConfig(&Value::Object(map.clone()));
            Ok((memoryConfig, nodeMenu))
        })?;
            store::removeLegacyProvidersDir(store.dataDir())?;
            memory
                .configureFull(memoryConfig.clone())
                .map_err(|err| StoreError {
                    status: err.status,
                    code: None,
                    message: err.message,
                })?;
            Ok((nodeMenu, memoryConfig))
        })
        .await
        .map_err(|_| super::unavailable())?
        .map_err(storeFail)?;
    let (nodeMenu, savedMemoryConfig) = nodeMenu;
    #[cfg(feature = "harness")]
    if !super::workbench::relayHarnessAvailable(control) {
        control.harnessRelay.reset();
    }
    let scienceStores = control
        .desktopHost
        .refreshScienceMemoryStores(&savedMemoryConfig);

    // 写成功后按旧时点对账：原生 mcpServer / mcpAccess / mcpClients（若开关开启）+ Bun MCP 运行时。
    if let Some(mcpServer) = &control.mcpServer {
        mcpServer.reconcile().await;
    } else if let Some(access) = control.mcpAccess.get() {
        access.current();
    }
    if let Some(mcpClients) = &control.mcpClients {
        mcpClients.reconcile().await.map_err(|err| -> Fail {
            let status =
                StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            TurnError {
                status,
                message: if status.is_server_error() {
                    "服务暂时不可用，请稍后再试".into()
                } else {
                    err.message
                },
                code: None,
            }
            .into()
        })?;
    }

    if let Some(ref model) = control.model {
        let allowLocalCustom = caller.allowLocalCustom();
        let leaseOwned = lease.map(str::to_owned);
        control.memory.spawnIndexMemories(model, allowLocalCustom, None);
        for st in scienceStores {
            st.spawnIndexMemories(model, allowLocalCustom, leaseOwned.clone());
        }
    }

    Ok((json!({ "nodeMenu": nodeMenu }), "设置已保存"))
}

fn kernelStatus(caller: &Caller) -> Reply {
    guard::localClient(caller)?;
    Ok((json!({ "available": true }), "成功"))
}

fn systemPrompt(caller: &Caller) -> Reply {
    guard::appRequest(caller)?;
    Ok((
        json!({
            "defaultSystemPrompt": defaultWorkPrompt.as_str(),
            "maxLength": validate::maxSystemPromptLength,
        }),
        "成功",
    ))
}

async fn audioTranscriptionConfig(
    control: &Control,
    caller: &Caller,
    locale: &dyn LocaleService,
    input: &Map<String, Value>,
) -> Reply {
    let config = validate::validateAudioFields(input, &caller.language, locale)?;
    if !caller.localOwner {
        return Err(TurnError::forbidden("只能在执行设备本机配置音频转写引擎").into());
    }
    validate::checkAudioStrictKeys(input, &caller.language)?;

    let value = json!({
        "engine": config.engine,
        "executablePath": config.executablePath,
        "modelPath": config.modelPath,
    });
    let persisted = value.clone();
    let store = control.settings.clone();
    tokio::task::spawn_blocking(move || {
        store.update(|map| {
            map.insert("audioTranscription".into(), persisted);
            Ok(())
        })
    })
    .await
    .map_err(|_| super::unavailable())?
    .map_err(storeFail)?;

    Ok((value, "成功"))
}
