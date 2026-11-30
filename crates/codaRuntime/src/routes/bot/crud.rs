//! Bot 管理类路由（create / remove / avatar / persona / workspace / members / model / folder / dock / timer）
//! 以及供桌面 Bun 侧过渡工具使用的私有单一写者控制动作。
use super::{
    avatar::{
        BotAvatarMutation, decodeBotAvatarBase64, maxAvatarBase64Length, maxCharacterCardBytes,
        prepareCustomBotAvatar, pruneUnusedBotAvatars, resolveBotInputFile, saveBotAvatarValue,
        writePreparedBotAvatar,
    },
    registry::{
        BotMeta, BotPlugins, BotRegistry, CloudRelayIdentity,
        findBotPreset, forgetBot, isBuiltinBotAvatarId, isValidBotFile, isValidDockOrderItem,
        isValidWordId, maxGroupMembers, maxPersonaLength, normalizeBotWorkspace, parseTimerInput,
        pickBotAvatarViaPolicy, releaseExclusivePluginsFromOthers,
    },
};
use crate::{
    desktop::{DesktopHost, reads::storeId},
    dispatch::RequestSource,
    history::Selection,
    policy::{BotPolicy, CharacterCardInput, ParsedCharacterCard, PolicyInput, PolicyOutput},
    routes::{Caller, Control, Fail, invalidField, resolveWorkspace, trimmed},
    turn::TurnError,
};
use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_core::storage::{LockKind, PathKey, WriteQueue};
use coda_plugin_host::Cancellation;
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

const thinkingLevels: &[&str] = &[
    "off", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

fn utf16Len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn isThinkingLevel(s: &str) -> bool {
    thinkingLevels.contains(&s)
}

fn isCustomModelKey(modelId: &str) -> bool {
    modelId.strip_prefix("custom:").is_some_and(|rest| {
        rest.split_once(':')
            .is_some_and(|(provider, model)| !provider.is_empty() && !model.is_empty())
    })
}

fn optTrimmed(
    map: &Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
) -> Result<Option<String>, Fail> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::String(raw)) => {
            let text = raw.trim();
            if (min..=max).contains(&utf16Len(text)) {
                Ok(Some(text.to_owned()))
            } else {
                Err(invalidField(key))
            }
        }
        Some(_) => Err(invalidField(key)),
    }
}

fn reqBotFile(map: &Map<String, Value>, key: &str) -> Result<String, Fail> {
    let Some(Value::String(s)) = map.get(key) else {
        return Err(invalidField(key));
    };
    if isValidBotFile(s) {
        Ok(s.clone())
    } else {
        Err(invalidField(key))
    }
}

fn reqWordId(map: &Map<String, Value>, key: &str) -> Result<String, Fail> {
    let Some(Value::String(s)) = map.get(key) else {
        return Err(invalidField(key));
    };
    if isValidWordId(s) {
        Ok(s.clone())
    } else {
        Err(invalidField(key))
    }
}

fn optBotFileArray(
    map: &Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
) -> Result<Option<Vec<String>>, Fail> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::Array(arr)) if (min..=max).contains(&arr.len()) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(s) = item.as_str().filter(|v| isValidBotFile(v)) else {
                    return Err(invalidField(key));
                };
                out.push(s.to_owned());
            }
            Ok(Some(out))
        }
        Some(_) => Err(invalidField(key)),
    }
}

pub(crate) fn parseCharacterCardViaPolicy(
    bytes: &[u8],
    fileName: &str,
) -> Result<ParsedCharacterCard, TurnError> {
    let input = if fileName.to_ascii_lowercase().ends_with(".png")
        || bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47])
    {
        CharacterCardInput::Bytes {
            base64: STANDARD.encode(bytes),
            fileName: Some(fileName.to_owned()),
        }
    } else {
        match std::str::from_utf8(bytes) {
            Ok(text) => CharacterCardInput::Text {
                text: text.to_owned(),
                fileName: Some(fileName.to_owned()),
            },
            Err(_) => CharacterCardInput::Bytes {
                base64: STANDARD.encode(bytes),
                fileName: Some(fileName.to_owned()),
            },
        }
    };
    let policy = BotPolicy::start()
        .map_err(|e| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    match policy
        .callBot(PolicyInput::ParseCharacterCard(input), Cancellation::new())
        .map_err(|e| {
            let status = u16::try_from(e.status)
                .ok()
                .and_then(|code| StatusCode::from_u16(code).ok())
                .unwrap_or(StatusCode::BAD_REQUEST);
            TurnError::new(status, e.message)
        })? {
        PolicyOutput::ParseCharacterCard(parsed) => Ok(parsed),
        _ => Err(TurnError::bad("解析角色卡失败")),
    }
}

fn clipUtf16(s: &str, max: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().take(max).collect();
    String::from_utf16_lossy(&units)
}

fn ensureBotDirectorySync(home: &Path, file: &str) -> Result<(String, PathBuf), TurnError> {
    let sid = storeId(file);
    let dir = home.join(&sid);
    fs::create_dir_all(dir.join("tmp")).map_err(|e| {
        TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("创建 Coda 专属目录失败：{e}"),
        )
    })?;
    Ok((sid, dir))
}

fn findBotSync(
    host: &DesktopHost,
    home: &Path,
    file: &str,
) -> Result<(Value, Vec<Value>), TurnError> {
    let bots = host.listBotSummariesSync(home, false)?;
    let Some(bot) = bots
        .iter()
        .find(|item| item["file"].as_str() == Some(file))
        .cloned()
    else {
        return Err(TurnError::new(
            StatusCode::NOT_FOUND,
            "Coda 不存在，请刷新列表",
        ));
    };
    Ok((bot, bots))
}

pub(super) async fn create(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let name = trimmed(input, "name", 1, 40)?.to_owned();
    let presetId = match input.get("preset") {
        None => None,
        Some(Value::String(s)) if findBotPreset(Some(s.as_str())).is_some() => Some(s.clone()),
        Some(_) => return Err(invalidField("preset")),
    };
    let persona = optTrimmed(input, "persona", 1, maxPersonaLength)?;
    let cardPath = optTrimmed(input, "cardPath", 1, 1024)?;
    let avatar = match input.get("avatar") {
        None => None,
        Some(Value::String(s)) if isBuiltinBotAvatarId(s) => Some(s.clone()),
        Some(_) => return Err(invalidField("avatar")),
    };
    let avatarDataBase64 = optTrimmed(input, "avatarDataBase64", 1, maxAvatarBase64Length)?;
    let workspace = optTrimmed(input, "workspace", 1, 4096)?;
    let members = optBotFileArray(input, "members", 2, maxGroupMembers)?;
    let modelId = match input.get("modelId") {
        None => None,
        Some(Value::String(s)) if (1..=256).contains(&utf16Len(s)) => Some(s.clone()),
        Some(_) => return Err(invalidField("modelId")),
    };
    let thinkingLevel = match input.get("thinkingLevel") {
        None => None,
        Some(Value::String(s)) if isThinkingLevel(s) => Some(s.clone()),
        Some(_) => return Err(invalidField("thinkingLevel")),
    };

    if avatar.is_some() && avatarDataBase64.is_some() {
        return Err(TurnError::bad("新建 Coda 时 avatar 与 avatarDataBase64 不能同时提供").into());
    }
    if members.is_some() && (avatar.is_some() || avatarDataBase64.is_some()) {
        return Err(TurnError::bad("群聊使用成员的头像，不支持直接设置群头像").into());
    }

    let host = control.desktopHost.clone();
    let store = control.botRegistry.clone();
    let dataDir = control.data.clone();
    let botsRoot = control.bots.clone();
    let callerClone = caller.clone();

    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let preparedAvatar = if members.is_none() {
            if let Some(rawB64) = avatarDataBase64.as_deref() {
                let bytes = decodeBotAvatarBase64(rawB64)?;
                Some(prepareCustomBotAvatar(bytes, false)?)
            } else {
                None
            }
        } else {
            None
        };
        let home = host.ensureBotHome()?;
        let preset = if members.is_none() {
            findBotPreset(presetId.as_deref())
        } else {
            None
        };

        if members.is_some() || preset.is_some() {
            let registry = store.read()?;
            if let Some(ref memberList) = members {
                let unique: HashSet<&str> = memberList.iter().map(String::as_str).collect();
                if unique.len() != memberList.len() {
                    return Err(TurnError::bad(
                        "群聊成员必须是不重复的已有 Coda，请刷新后重试",
                    ));
                }
                for mFile in memberList {
                    let Some(existing) = host.readBotSummarySync(&home, mFile, Some(&registry))?
                    else {
                        return Err(TurnError::bad(
                            "群聊成员必须是不重复的已有 Coda，请刷新后重试",
                        ));
                    };
                    if existing.get("members").is_some_and(Value::is_array) {
                        return Err(TurnError::bad(
                            "群聊成员必须是不重复的已有 Coda，请刷新后重试",
                        ));
                    }
                }
            }
            if let Some(presetObj) = preset {
                let targetId = presetObj["id"].as_str().unwrap_or_default();
                let defaultName = presetObj["defaultName"].as_str().unwrap_or(targetId);
                for (candFile, meta) in &registry.bots {
                    if meta.members.is_some() || meta.preset.as_deref() != Some(targetId) {
                        continue;
                    }
                    if let Some(existing) = host.readBotSummarySync(&home, candFile, Some(&registry))?
                    {
                        let existingName = existing["name"].as_str().unwrap_or(candFile);
                        return Err(TurnError::new(
                            StatusCode::CONFLICT,
                            format!("「{defaultName}」预设只能创建一个，已存在会话「{existingName}」"),
                        ));
                    }
                }
            }
        }

        let mut resolvedPersona = if members.is_none() && preset.is_none() {
            persona.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
        } else {
            None
        };
        let mut finalName = name;
        if members.is_none()
            && preset.is_none()
            && let Some(rawCardPath) = cardPath.as_deref()
        {
            let (resolvedCardPath, bytes) = resolveBotInputFile(
                &home,
                None,
                rawCardPath,
                None,
                "角色卡",
                maxCharacterCardBytes,
                "20MB",
            )?;
            let fileName = resolvedCardPath
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("card.txt");
            let parsed = parseCharacterCardViaPolicy(&bytes, fileName)?;
            resolvedPersona = Some(match resolvedPersona {
                Some(extra) => {
                    clipUtf16(&format!("{}\n\n### 补充要求\n{extra}", parsed.persona), maxPersonaLength)
                        .trim()
                        .to_owned()
                }
                None => parsed.persona,
            });
            if finalName.is_empty()
                && let Some(cardName) = parsed.name
            {
                finalName = cardName;
            }
        }

        let file = host.createBotSessionSync(
            &home,
            &finalName,
            modelId.as_deref().map(|m| (m, thinkingLevel.as_deref())),
        )?;
        let sessionPath = home.join(".agent").join("sessions").join(&file);
        let (_, botDir) = ensureBotDirectorySync(&home, &file)?;

        let commitResult: Result<BotRegistry, TurnError> = (|| {
            let normalizedWs = if members.is_none() {
                if let Some(ws) = workspace.as_deref() {
                    normalizeBotWorkspace(&home, &file, Some(ws), |target| {
                        resolveWorkspace(&dataDir, &botsRoot, &callerClone, target)
                    })?
                } else {
                    None
                }
            } else {
                None
            };
            let mut cleanedOrphanPreset = false;
            let (_, savedRegistry) = store.update(|homePath, _, registry| {
                if let Some(presetObj) = preset {
                    let targetId = presetObj["id"].as_str().unwrap_or_default();
                    let defaultName = presetObj["defaultName"].as_str().unwrap_or(targetId);
                    let candidates: Vec<String> = registry
                        .bots
                        .iter()
                        .filter(|(otherFile, meta)| {
                            otherFile.as_str() != file.as_str()
                                && meta.members.is_none()
                                && meta.preset.as_deref() == Some(targetId)
                        })
                        .map(|(f, _)| f.clone())
                        .collect();
                    for otherFile in candidates {
                        if let Some(existing) =
                            host.readBotSummarySync(homePath, &otherFile, Some(registry))?
                        {
                            let existingName = existing["name"].as_str().unwrap_or(&otherFile);
                            return Err(TurnError::new(
                                StatusCode::CONFLICT,
                                format!(
                                    "「{defaultName}」预设只能创建一个，已存在会话「{existingName}」"
                                ),
                            ));
                        }
                        forgetBot(registry, &otherFile);
                        cleanedOrphanPreset = true;
                    }
                    let presetTools: Vec<String> = presetObj["plugins"]["tools"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect();
                    releaseExclusivePluginsFromOthers(registry, &file, &presetTools);
                }
                if let Some(ref prepared) = preparedAvatar {
                    writePreparedBotAvatar(homePath, prepared)?;
                }
                let chosenAvatar = preparedAvatar
                    .as_ref()
                    .map(|p| p.relativePath.clone())
                    .or_else(|| avatar.clone());

                let meta = if let Some(ref memberList) = members {
                    BotMeta {
                        members: Some(memberList.clone()),
                        timers: Vec::new(),
                        ..Default::default()
                    }
                } else if let Some(presetObj) = preset {
                    let intro = serde_json::from_value(presetObj["intro"].clone()).ok();
                    let plugins: Option<BotPlugins> =
                        serde_json::from_value(presetObj["plugins"].clone()).ok();
                    BotMeta {
                        preset: presetObj["id"].as_str().map(str::to_owned),
                        avatar: chosenAvatar
                            .or_else(|| presetObj["avatar"].as_str().map(str::to_owned)),
                        intro,
                        plugins,
                        workspace: normalizedWs.clone(),
                        timers: Vec::new(),
                        ..Default::default()
                    }
                } else {
                    let finalAvatar = match chosenAvatar {
                        Some(a) => a,
                        None => {
                            let used: Vec<Option<String>> =
                                registry.bots.values().map(|m| m.avatar.clone()).collect();
                            pickBotAvatarViaPolicy(used)?
                        }
                    };
                    BotMeta {
                        avatar: Some(finalAvatar),
                        persona: resolvedPersona.clone(),
                        workspace: normalizedWs.clone(),
                        timers: Vec::new(),
                        ..Default::default()
                    }
                };
                registry.bots.insert(file.clone(), meta);
                Ok(())
            })?;
            if cleanedOrphanPreset {
                let _ = pruneUnusedBotAvatars(&home, &savedRegistry);
            }
            Ok(savedRegistry)
        })();

        let savedRegistry = match commitResult {
            Ok(reg) => reg,
            Err(err) => {
                let _ = fs::remove_file(&sessionPath);
                let _ = fs::remove_dir_all(&botDir);
                return Err(err);
            }
        };
        host.readBotSummarySync(&home, &file, Some(&savedRegistry))?
            .ok_or_else(|| TurnError::new(StatusCode::NOT_FOUND, "Coda 不存在，请刷新列表"))
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}

fn removeGroupThreadsSync(home: &Path, file: &str) -> Result<(), TurnError> {
    let sessionsDir = home.join(".agent").join("sessions");
    let groupsRoot = sessionsDir.join("groups");
    let stem = file.strip_suffix(".jsonl").unwrap_or(file);
    let mut targets = Vec::new();
    if let Ok(entries) = fs::read_dir(&groupsRoot) {
        for entry in entries.flatten() {
            let Ok(groupName) = entry.file_name().into_string() else {
                continue;
            };
            if format!("{groupName}.jsonl") == file {
                targets.push(groupsRoot.join(&groupName));
            }
            targets.push(groupsRoot.join(&groupName).join(file));
        }
    }
    targets.push(sessionsDir.join("qq").join(stem));
    targets.push(sessionsDir.join("devices").join(file));

    let keys: Vec<PathKey> = targets
        .iter()
        .filter_map(|p| PathKey::resolve(p).ok())
        .collect();
    let _guard = if !keys.is_empty() {
        Some(
            WriteQueue::global()
                .acquireLocal(&keys, LockKind::Write, true, None, None)
                .map_err(|e| {
                    TurnError::new(
                        StatusCode::from_u16(e.status()).unwrap_or(StatusCode::CONFLICT),
                        e.to_string(),
                    )
                })?,
        )
    } else {
        None
    };
    for target in &targets {
        match fs::symlink_metadata(target) {
            Ok(m) if m.is_dir() => {
                let _ = fs::remove_dir_all(target);
            }
            Ok(_) => {
                let _ = fs::remove_file(target);
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                return Err(TurnError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("清理群聊线程失败：{e}"),
                ));
            }
        }
    }
    Ok(())
}

/// 禁用 `fishPet` 工具插件：桌面优先检查 `toolsV2/fishPet.tool.js` 并写 `toolsV2/fishPet.disabled`，
/// 旧 `tools/fishPet.tool.js` 存在时兼容补写旧标记。
fn disableFishPetMarker(dataDir: &Path) {
    for folder in ["toolsV2", "tools"] {
        let dir = dataDir.join(folder);
        let toolFile = dir.join("fishPet.tool.js");
        if !toolFile.is_file() {
            continue;
        }
        let marker = dir.join("fishPet.disabled");
        if !marker.exists() {
            let _ = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&marker);
        }
    }
}

pub(super) async fn remove(control: &Control, input: &Map<String, Value>) -> Result<Value, Fail> {
    let file = reqBotFile(input, "file")?;
    let host = control.desktopHost.clone();
    let store = control.botRegistry.clone();
    let memory = control.memory.clone();
    let dataDir = control.data.clone();

    let removed = tokio::task::spawn_blocking(move || -> Result<(String, Option<String>), TurnError> {
        let home = host.ensureBotHome()?;
        let (bot, _) = findBotSync(&host, &home, &file)?;
        if bot["isDefault"].as_bool() == Some(true) {
            return Err(TurnError::forbidden("默认 Coda 无法删除"));
        }
        let sessionPath = home.join(".agent").join("sessions").join(&file);
        let sid = bot["storeId"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| storeId(&file));
        let botDir = home.join(&sid);
        if host.isSessionActive(&home, &file) || host.hasActiveBotThreads(&home, &file) {
            return Err(TurnError::new(
                StatusCode::CONFLICT,
                "它正在回复，请等回复结束后再删除",
            ));
        }

        let keys = [
            PathKey::resolve(&sessionPath).map_err(|e| {
                TurnError::new(
                    StatusCode::from_u16(e.status()).unwrap_or(StatusCode::CONFLICT),
                    e.to_string(),
                )
            })?,
            PathKey::resolve(&botDir).map_err(|e| {
                TurnError::new(
                    StatusCode::from_u16(e.status()).unwrap_or(StatusCode::CONFLICT),
                    e.to_string(),
                )
            })?,
        ];
        let _lock = WriteQueue::global()
            .acquireLocal(&keys, LockKind::Write, true, None, None)
            .map_err(|e| {
                TurnError::new(
                    StatusCode::from_u16(e.status()).unwrap_or(StatusCode::CONFLICT),
                    e.to_string(),
                )
            })?;

        let sessionOwnerId = fs::read_to_string(&sessionPath)
            .ok()
            .and_then(|raw| raw.lines().next().map(str::to_owned))
            .and_then(|line| serde_json::from_str::<Value>(&line).ok())
            .and_then(|header| header["id"].as_str().map(str::to_owned));
        let homeReal = dunce::canonicalize(&home)
            .unwrap_or_else(|_| home.clone())
            .to_string_lossy()
            .into_owned();

        removeGroupThreadsSync(&home, &file)?;
        if let Err(e) = fs::remove_file(&sessionPath)
            && e.kind() != ErrorKind::NotFound
        {
            return Err(TurnError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("删除会话文件失败：{e}"),
            ));
        }
        if let Err(e) = fs::remove_dir_all(&botDir)
            && e.kind() != ErrorKind::NotFound
        {
            return Err(TurnError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("删除 Coda 专属目录失败：{e}"),
            ));
        }
        let _ = memory.removeMemoryScopes(&[format!("agent:{file}"), format!("room:{file}")]);
        let (hasRemainingFish, _) = store.updateAndPruneAvatars(|_, _, registry| {
            forgetBot(registry, &file);
            Ok(registry
                .bots
                .values()
                .any(|meta| meta.preset.as_deref() == Some("fish")))
        })?;
        if bot["preset"].as_str() == Some("fish") || !hasRemainingFish {
            disableFishPetMarker(&dataDir);
        }
        Ok((homeReal, sessionOwnerId))
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)?;

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    {
        let (homeReal, sessionOwnerId) = removed;
        if let Some(ownerSessionId) = sessionOwnerId
            && let Some(browser) = control.browser.get()
        {
            browser
                .closeOwner(&crate::executors::browser::BrowserOwner {
                    workspaceId: Some(homeReal),
                    ownerSessionId,
                })
                .await;
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let _ = removed;

    Ok(Value::Null)
}

pub(super) async fn avatarSave(
    control: &Control,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let file = reqBotFile(input, "file")?;
    let action = match input.get("action") {
        None => None,
        Some(Value::String(s)) if matches!(s.as_str(), "set" | "reset") => Some(s.clone()),
        Some(_) => return Err(invalidField("action")),
    };
    let avatar = match input.get("avatar") {
        None => None,
        Some(Value::String(s)) if isBuiltinBotAvatarId(s) => Some(s.clone()),
        Some(_) => return Err(invalidField("avatar")),
    };
    let path = optTrimmed(input, "path", 1, 1024)?;
    let dataBase64 = optTrimmed(input, "dataBase64", 1, maxAvatarBase64Length)?;

    let host = control.desktopHost.clone();
    let store = control.botRegistry.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let home = host.ensureBotHome()?;
        let (bot, _) = findBotSync(&host, &home, &file)?;
        if bot.get("members").is_some_and(Value::is_array) {
            return Err(TurnError::bad("群聊使用成员的头像，不支持直接设置群头像"));
        }
        let resolvedAction = action.as_deref().unwrap_or_else(|| {
            if avatar.is_some() || path.is_some() || dataBase64.is_some() {
                "set"
            } else {
                "reset"
            }
        });
        if resolvedAction == "reset" {
            saveBotAvatarValue(&store, &file, BotAvatarMutation::Reset)?;
        } else {
            let sources = usize::from(avatar.is_some())
                + usize::from(path.is_some())
                + usize::from(dataBase64.is_some());
            if sources == 0 {
                return Err(TurnError::bad(
                    "设置头像需要提供内置形象 avatar、图片文件路径 path 或图片数据 dataBase64",
                ));
            }
            if sources > 1 {
                return Err(TurnError::bad(
                    "设置头像时 avatar、path、dataBase64 不能同时提供，请只指定其中一种",
                ));
            }
            if let Some(avatarId) = avatar {
                saveBotAvatarValue(&store, &file, BotAvatarMutation::Builtin(avatarId))?;
            } else if let Some(b64) = dataBase64 {
                let prepared = prepareCustomBotAvatar(decodeBotAvatarBase64(&b64)?, false)?;
                saveBotAvatarValue(&store, &file, BotAvatarMutation::Custom(prepared))?;
            } else if let Some(filePath) = path {
                let sid = bot["storeId"].as_str();
                let ws = bot["workspace"].as_str();
                let (_, bytes) = resolveBotInputFile(
                    &home,
                    sid,
                    &filePath,
                    ws,
                    "头像图片",
                    maxCharacterCardBytes,
                    "20MB",
                )?;
                let prepared = prepareCustomBotAvatar(bytes, true)?;
                saveBotAvatarValue(&store, &file, BotAvatarMutation::Custom(prepared))?;
            }
        }
        let (updated, _) = findBotSync(&host, &home, &file)?;
        Ok(updated)
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}

pub(super) async fn personaSave(
    control: &Control,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let file = reqBotFile(input, "file")?;
    let action = match input.get("action") {
        None => None,
        Some(Value::String(s)) if matches!(s.as_str(), "set" | "import" | "reset") => {
            Some(s.clone())
        }
        Some(_) => return Err(invalidField("action")),
    };
    let path = optTrimmed(input, "path", 1, 1024)?;
    let persona = match input.get("persona") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => {
            let t = raw.trim();
            if (1..=maxPersonaLength).contains(&utf16Len(t)) {
                Some(t.to_owned())
            } else {
                return Err(invalidField("persona"));
            }
        }
        Some(_) => return Err(invalidField("persona")),
    };
    let name = optTrimmed(input, "name", 1, 40)?;
    let renameToCard = match input.get("renameToCard") {
        None => None,
        Some(Value::Bool(v)) => Some(*v),
        Some(_) => return Err(invalidField("renameToCard")),
    };

    let host = control.desktopHost.clone();
    let store = control.botRegistry.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let home = host.ensureBotHome()?;
        let (bot, _) = findBotSync(&host, &home, &file)?;
        if bot.get("members").is_some_and(Value::is_array) {
            return Err(TurnError::bad(
                "群聊主持不直接设置角色人设，请为群成员分别设置",
            ));
        }
        if findBotPreset(bot["preset"].as_str()).is_some() {
            return Err(TurnError::bad(
                "内置预设 Coda 的角色人设是固定的，请新建普通 Coda 设置专属人设",
            ));
        }
        let resolvedAction = action.as_deref().unwrap_or_else(|| {
            if path.is_some() {
                "import"
            } else if persona.is_some() {
                "set"
            } else {
                "reset"
            }
        });
        let (nextPersona, targetName) = match resolvedAction {
            "reset" => (None, name),
            "set" => {
                let p = persona
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| TurnError::bad("设置角色人设需要提供 persona 内容"))?;
                (Some(p), name)
            }
            "import" => {
                let rawPath = path
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| TurnError::bad("导入角色卡需要提供 path 文件路径"))?;
                let sid = bot["storeId"].as_str();
                let ws = bot["workspace"].as_str();
                let (cardPath, bytes) = resolveBotInputFile(
                    &home,
                    sid,
                    &rawPath,
                    ws,
                    "角色卡",
                    maxCharacterCardBytes,
                    "20MB",
                )?;
                let fileName = cardPath
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("card.txt");
                let parsed = parseCharacterCardViaPolicy(&bytes, fileName)?;
                let combined = match persona {
                    Some(extra) if !extra.trim().is_empty() => clipUtf16(
                        &format!("{}\n\n### 补充要求\n{}", parsed.persona, extra.trim()),
                        maxPersonaLength,
                    )
                    .trim()
                    .to_owned(),
                    _ => parsed.persona,
                };
                let isDefault = bot["isDefault"].as_bool() == Some(true);
                let resolvedName = name.or_else(|| {
                    if renameToCard != Some(false) && !isDefault {
                        parsed.name
                    } else {
                        None
                    }
                });
                (Some(combined), resolvedName)
            }
            _ => return Err(TurnError::bad("参数错误")),
        };

        let oldName = bot["name"].as_str().unwrap_or_default().to_owned();
        let trimmedTarget = targetName
            .as_deref()
            .map(|s| clipUtf16(s.trim(), 40))
            .filter(|s| !s.is_empty());
        let mut renamed = false;
        if let Some(ref newName) = trimmedTarget
            && newName != &oldName
        {
            host.renameBotSessionSync(&home, &file, newName)?;
            renamed = true;
        }
        if let Err(err) = store.savePersona(&file, nextPersona.as_deref()) {
            if renamed && !oldName.is_empty() {
                let _ = host.renameBotSessionSync(&home, &file, &oldName);
            }
            return Err(err);
        }
        let (updated, _) = findBotSync(&host, &home, &file)?;
        Ok(updated)
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}

pub(super) async fn workspaceSave(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let file = reqBotFile(input, "file")?;
    let directory = match input.get("directory") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => {
            let t = raw.trim();
            if utf16Len(t) > 4096 {
                return Err(invalidField("directory"));
            }
            (!t.is_empty()).then(|| t.to_owned())
        }
        Some(_) => return Err(invalidField("directory")),
    };

    let host = control.desktopHost.clone();
    let store = control.botRegistry.clone();
    let dataDir = control.data.clone();
    let botsRoot = control.bots.clone();
    let callerClone = caller.clone();

    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let home = host.ensureBotHome()?;
        let (bot, _) = findBotSync(&host, &home, &file)?;
        if bot.get("members").is_some_and(Value::is_array) {
            return Err(TurnError::bad(
                "群聊主持不直接绑定工作区，请为群成员分别设置",
            ));
        }
        let normalized = normalizeBotWorkspace(&home, &file, directory.as_deref(), |target| {
            resolveWorkspace(&dataDir, &botsRoot, &callerClone, target)
        })?;
        store.saveWorkspace(&file, normalized)?;
        let (updated, _) = findBotSync(&host, &home, &file)?;
        Ok(updated)
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}

pub(super) async fn membersSave(
    control: &Control,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let file = reqBotFile(input, "file")?;
    let Some(members) = optBotFileArray(input, "members", 1, maxGroupMembers)? else {
        return Err(invalidField("members"));
    };

    let host = control.desktopHost.clone();
    let store = control.botRegistry.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let home = host.ensureBotHome()?;
        let (bot, bots) = findBotSync(&host, &home, &file)?;
        if !bot.get("members").is_some_and(Value::is_array) {
            return Err(TurnError::bad("只有已创建的群聊才能新增成员"));
        }
        let validSingleFiles: HashSet<String> = bots
            .iter()
            .filter(|item| !item.get("members").is_some_and(Value::is_array))
            .filter_map(|item| item["file"].as_str().map(str::to_owned))
            .collect();
        store.addGroupMembers(&file, &members, &validSingleFiles)?;
        let (updated, _) = findBotSync(&host, &home, &file)?;
        Ok(updated)
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}

pub(super) async fn modelSave(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    if matches!(caller.source, RequestSource::Paired(_)) {
        return Err(TurnError::forbidden("共享设备不能修改主人的模型配置").into());
    }
    let file = reqBotFile(input, "file")?;
    let modelId = trimmed(input, "modelId", 1, 1024)?.to_owned();
    let thinkingLevel = match input.get("thinkingLevel") {
        None => None,
        Some(Value::String(s)) if isThinkingLevel(s) => Some(s.clone()),
        Some(_) => return Err(invalidField("thinkingLevel")),
    };
    let contextWindow = match input.get("contextWindow") {
        None => None,
        Some(Value::Number(n))
            if n.as_u64()
                .is_some_and(|v| (1..=10_485_760).contains(&v)) =>
        {
            Some(n.as_u64().unwrap() as u32)
        }
        Some(_) => return Err(invalidField("contextWindow")),
    };
    let maxOutputTokens = match input.get("maxOutputTokens") {
        None => None,
        Some(Value::Number(n))
            if n.as_u64()
                .is_some_and(|v| (1..=1_048_576).contains(&v)) =>
        {
            Some(n.as_u64().unwrap() as u32)
        }
        Some(_) => return Err(invalidField("maxOutputTokens")),
    };

    if matches!(caller.source, RequestSource::Relay(_)) && isCustomModelKey(&modelId) {
        return Err(TurnError::forbidden("接力设备只能选择账号模型").into());
    }

    let host = control.desktopHost.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let home = host.ensureBotHome()?;
        let _ = findBotSync(&host, &home, &file)?;
        if host.isSessionActive(&home, &file) {
            return Err(TurnError::new(
                StatusCode::CONFLICT,
                "请等当前回复结束后再切换模型",
            ));
        }
        saveBotSessionModelSync(
            &host,
            &home,
            &file,
            &modelId,
            thinkingLevel.as_deref(),
            contextWindow,
            maxOutputTokens,
        )
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}

pub(crate) fn saveBotSessionModelSync(
    host: &DesktopHost,
    home: &Path,
    file: &str,
    modelId: &str,
    thinkingLevel: Option<&str>,
    contextWindow: Option<u32>,
    maxOutputTokens: Option<u32>,
) -> Result<Value, TurnError> {
    if host.isSessionActive(home, file) {
        return Err(TurnError::new(
            StatusCode::CONFLICT,
            "请等当前回复结束后再切换模型",
        ));
    }
    let dir = host.openSessionsDirectorySync(home)?;
    let mut history = dir.take(file, Selection::Last).map_err(|e| match e.0 {
        "ENOENT" => TurnError::new(StatusCode::NOT_FOUND, "这位成员已不在了，请刷新后重试"),
        "EBUSY" | "ESTALE" | "SESSION_BUSY" => {
            TurnError::new(StatusCode::CONFLICT, "请等当前回复结束后再切换模型")
        }
        "HISTORY_READONLY" | "INVALID_SESSION_FILE" => {
            TurnError::bad("成员会话记录结构损坏，请检查后重试")
        }
        _ => TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, "服务暂时不可用，请稍后再试"),
    })?;
    history
        .appendHost(json!({
            "type": "model_change",
            "provider": "newApi",
            "modelId": modelId,
        }))
        .map_err(|e| TurnError::new(StatusCode::CONFLICT, format!("保存模型配置失败：{}", e.0)))?;
    history
        .appendHost(json!({
            "type": "custom",
            "customType": "codaReasoning",
            "data": {
                "thinkingLevel": thinkingLevel,
                "contextWindow": contextWindow,
                "maxOutputTokens": maxOutputTokens,
            },
        }))
        .map_err(|e| TurnError::new(StatusCode::CONFLICT, format!("保存推理配置失败：{}", e.0)))?;
    let mut out = Map::new();
    out.insert("modelId".into(), json!(modelId));
    if let Some(level) = thinkingLevel {
        out.insert("thinkingLevel".into(), json!(level));
    }
    if let Some(cw) = contextWindow {
        out.insert("contextWindow".into(), json!(cw));
    }
    if let Some(mo) = maxOutputTokens {
        out.insert("maxOutputTokens".into(), json!(mo));
    }
    Ok(Value::Object(out))
}

pub(super) async fn folderSave(
    control: &Control,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let id = match input.get("id") {
        None => None,
        Some(Value::String(s)) if isValidWordId(s) => Some(s.clone()),
        Some(_) => return Err(invalidField("id")),
    };
    let name = trimmed(input, "name", 1, 40)?.to_owned();
    let items = optBotFileArray(input, "items", 1, 500)?;

    let host = control.desktopHost.clone();
    let store = control.botRegistry.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let home = host.ensureBotHome()?;
        if let Some(folderId) = id {
            if items.is_some() {
                return Err(TurnError::bad("重命名分组时不能同时修改成员"));
            }
            store.renameFolder(&folderId, name)?;
            return Ok(Value::Null);
        }
        let Some(items) = items else {
            return Err(TurnError::bad("新建分组需要至少一位成员"));
        };
        let bots = host.listBotSummariesSync(&home, false)?;
        let botFiles: HashSet<&str> = bots.iter().filter_map(|b| b["file"].as_str()).collect();
        let unique: HashSet<&str> = items.iter().map(String::as_str).collect();
        if unique.len() != items.len() || items.iter().any(|f| !botFiles.contains(f.as_str())) {
            return Err(TurnError::bad(
                "分组成员必须是不重复的已有 Coda，请刷新后重试",
            ));
        }
        let folder = store.createFolder(name, items)?;
        Ok(serde_json::to_value(folder).unwrap_or(Value::Null))
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}

pub(super) async fn folderMove(
    control: &Control,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let file = reqBotFile(input, "file")?;
    let folder = match input.get("folder") {
        Some(Value::Null) => None,
        Some(Value::String(s)) if isValidWordId(s) => Some(s.clone()),
        _ => return Err(invalidField("folder")),
    };

    let host = control.desktopHost.clone();
    let store = control.botRegistry.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let home = host.ensureBotHome()?;
        let _ = findBotSync(&host, &home, &file)?;
        store.moveToFolder(&file, folder.as_deref())?;
        Ok(Value::Null)
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}

pub(super) async fn folderRemove(
    control: &Control,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let id = reqWordId(input, "id")?;
    let host = control.desktopHost.clone();
    let store = control.botRegistry.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let _ = host.ensureBotHome()?;
        store.removeFolder(&id)?;
        Ok(Value::Null)
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}

pub(super) async fn dockOrder(
    control: &Control,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let dockOrder = match input.get("dockOrder") {
        None => None,
        Some(Value::Array(arr)) if arr.len() <= 10_000 => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(s) = item.as_str().filter(|v| isValidDockOrderItem(v)) else {
                    return Err(invalidField("dockOrder"));
                };
                out.push(s.to_owned());
            }
            Some(out)
        }
        Some(_) => return Err(invalidField("dockOrder")),
    };
    let folderId = match input.get("folderId") {
        None => None,
        Some(Value::String(s)) if isValidWordId(s) => Some(s.clone()),
        Some(_) => return Err(invalidField("folderId")),
    };
    let folderItems = optBotFileArray(input, "folderItems", 1, 500)?;

    if dockOrder.is_none() && (folderId.is_none() || folderItems.is_none()) {
        return Err(TurnError::bad("请提供要保存的卡片顺序").into());
    }

    let host = control.desktopHost.clone();
    let store = control.botRegistry.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let _ = host.ensureBotHome()?;
        store.saveDockOrder(dockOrder, folderId.as_deref(), folderItems)?;
        Ok(Value::Null)
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}

pub(crate) async fn verifyStreamingModel(
    control: &Control,
    modelId: &str,
    localOwner: bool,
) -> Result<(), TurnError> {
    let authority = control
        .model
        .as_ref()
        .ok_or_else(|| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "模型网关未就绪"))?;
    let catalog = authority.listTextCatalog(localOwner, None, false).await?;
    let matched = catalog
        .iter()
        .find(|m| m["modelId"].as_str() == Some(modelId));
    if !matched.is_some_and(|m| m["streaming"].as_bool() == Some(true)) {
        return Err(TurnError::bad(
            "例行任务模型未开放流式生成，请选择当前可用的模型",
        ));
    }
    Ok(())
}

fn relayIdentityFromSource(source: &RequestSource) -> Option<CloudRelayIdentity> {
    let RequestSource::Relay(scope) = source else {
        return None;
    };
    let (tenant, userId) = scope.split_once(':')?;
    if userId.is_empty() || !matches!(tenant, "coda" | "siteA" | "siteB") {
        return None;
    }
    Some(CloudRelayIdentity {
        tenant: tenant.to_owned(),
        userId: userId.to_owned(),
    })
}

pub(super) async fn timerSave(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let file = reqBotFile(input, "file")?;
    let timer = parseTimerInput(input)?;

    let host = control.desktopHost.clone();
    let fileCheck = file.clone();
    tokio::task::spawn_blocking(move || -> Result<(), TurnError> {
        let home = host.ensureBotHome()?;
        let _ = findBotSync(&host, &home, &fileCheck)?;
        Ok(())
    })
    .await
    .map_err(|_| super::super::unavailable())??;

    let cloudRelay = relayIdentityFromSource(&caller.source);
    let localOwner = matches!(caller.source, RequestSource::Local) && caller.localOwner;
    if timer.enabled {
        verifyStreamingModel(control, &timer.modelId, localOwner).await?;
    }

    let localClient = matches!(caller.source, RequestSource::Local | RequestSource::Relay(_))
        && caller.localOwner;
    let restricted = matches!(caller.source, RequestSource::Paired(_));
    let store = control.botRegistry.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let timers = store.saveTimer(&file, timer, localClient, restricted, cloudRelay)?;
        Ok(serde_json::to_value(timers).unwrap_or_else(|_| json!([])))
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}

pub(super) async fn timerRemove(
    control: &Control,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let file = reqBotFile(input, "file")?;
    let id = reqWordId(input, "id")?;
    let host = control.desktopHost.clone();
    let store = control.botRegistry.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let _ = host.ensureBotHome()?;
        let timers = store.removeTimer(&file, &id)?;
        Ok(serde_json::to_value(timers).unwrap_or_else(|_| json!([])))
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}

/// 供桌面外壳 `/_control/native/bot` 私有通道调用，服务于过渡期仍在 Bun 侧运行的协作工具、
/// QQ 入站桥与邮箱插件，确保桌面端 `bots.json` 与头像始终只有 Rust 一个写者。
pub async fn handlePrivateControl(
    control: &Control,
    action: &str,
    args: &Map<String, Value>,
) -> Result<Value, TurnError> {
    let store = control.botRegistry.clone();
    let host = control.desktopHost.clone();
    match action {
        "readRegistry" => tokio::task::spawn_blocking(move || {
            let _ = host.ensureBotHome()?;
            let reg = store.read()?;
            Ok(serde_json::to_value(reg).unwrap_or(Value::Null))
        })
        .await
        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?,
        "ensureDefaultBot" => tokio::task::spawn_blocking(move || {
            let home = host.ensureBotHome()?;
            let (file, _) = store.ensureDefaultBot(|h| {
                host.createBotSessionSync(h, super::registry::defaultCodaName(), None)
            })?;
            let _ = home;
            Ok(json!(file))
        })
        .await
        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?,
        "saveTimer" => {
            let file = args
                .get("file")
                .and_then(Value::as_str)
                .filter(|s| isValidBotFile(s))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let timerMap = args
                .get("input")
                .and_then(Value::as_object)
                .ok_or_else(|| TurnError::bad("参数错误"))?;
            let timer = parseTimerInput(timerMap)?;
            let localClient = args
                .get("localClient")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let restricted = args
                .get("restricted")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let cloudRelay: Option<CloudRelayIdentity> = args
                .get("cloudRelay")
                .and_then(|v| {
                    if v.is_null() {
                        None
                    } else {
                        serde_json::from_value(v.clone()).ok()
                    }
                });
            if timer.enabled {
                verifyStreamingModel(control, &timer.modelId, localClient && !restricted && cloudRelay.is_none()).await?;
            }
            tokio::task::spawn_blocking(move || {
                let _ = host.ensureBotHome()?;
                let timers = store.saveTimer(&file, timer, localClient, restricted, cloudRelay)?;
                Ok(serde_json::to_value(timers).unwrap_or_else(|_| json!([])))
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        "removeTimer" => {
            let file = args
                .get("file")
                .and_then(Value::as_str)
                .filter(|s| isValidBotFile(s))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| isValidWordId(s))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            tokio::task::spawn_blocking(move || {
                let _ = host.ensureBotHome()?;
                let timers = store.removeTimer(&file, &id)?;
                Ok(serde_json::to_value(timers).unwrap_or_else(|_| json!([])))
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        "savePlugins" => {
            let file = args
                .get("file")
                .and_then(Value::as_str)
                .filter(|s| isValidBotFile(s))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let plugins: Option<BotPlugins> = match args.get("plugins") {
                None | Some(Value::Null) => None,
                Some(v) => Some(serde_json::from_value(v.clone()).map_err(|_| TurnError::bad("参数错误"))?),
            };
            tokio::task::spawn_blocking(move || {
                let _ = host.ensureBotHome()?;
                let saved = store.savePlugins(&file, plugins)?;
                Ok(serde_json::to_value(saved).unwrap_or(Value::Null))
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        "bindExclusivePlugin" => {
            let file = args
                .get("file")
                .and_then(Value::as_str)
                .filter(|s| isValidBotFile(s))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let pluginName = args
                .get("pluginName")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            tokio::task::spawn_blocking(move || {
                let _ = host.ensureBotHome()?;
                store.bindExclusivePlugin(&file, &pluginName)?;
                Ok(Value::Null)
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        "savePersona" => {
            let file = args
                .get("file")
                .and_then(Value::as_str)
                .filter(|s| isValidBotFile(s))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let persona = args
                .get("persona")
                .and_then(Value::as_str)
                .map(str::to_owned);
            tokio::task::spawn_blocking(move || {
                let _ = host.ensureBotHome()?;
                let saved = store.savePersona(&file, persona.as_deref())?;
                Ok(serde_json::to_value(saved).unwrap_or(Value::Null))
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        "saveAvatar" => {
            let file = args
                .get("file")
                .and_then(Value::as_str)
                .filter(|s| isValidBotFile(s))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let kind = args
                .get("kind")
                .and_then(Value::as_str)
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let avatarArg = args.get("avatar").and_then(Value::as_str).map(str::to_owned);
            let dataBase64Arg = args
                .get("dataBase64")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let allowResize = args
                .get("allowResize")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            tokio::task::spawn_blocking(move || {
                let _ = host.ensureBotHome()?;
                let mutation = match kind.as_str() {
                    "reset" => BotAvatarMutation::Reset,
                    "builtin" => BotAvatarMutation::Builtin(
                        avatarArg.ok_or_else(|| TurnError::bad("参数错误"))?,
                    ),
                    "custom" => {
                        let b64 = dataBase64Arg.ok_or_else(|| TurnError::bad("参数错误"))?;
                        let bytes = STANDARD
                            .decode(b64.trim())
                            .map_err(|_| TurnError::bad("头像图片 base64 编码格式无效"))?;
                        let prepared = prepareCustomBotAvatar(bytes, allowResize)?;
                        BotAvatarMutation::Custom(prepared)
                    }
                    _ => return Err(TurnError::bad("参数错误")),
                };
                let saved = saveBotAvatarValue(&store, &file, mutation)?;
                Ok(json!(saved))
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        "addGroupMembers" => {
            let file = args
                .get("file")
                .and_then(Value::as_str)
                .filter(|s| isValidBotFile(s))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let members: Vec<String> = args
                .get("members")
                .and_then(Value::as_array)
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            let validSingle: HashSet<String> = args
                .get("validSingleFiles")
                .and_then(Value::as_array)
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            tokio::task::spawn_blocking(move || {
                let _ = host.ensureBotHome()?;
                let saved = store.addGroupMembers(&file, &members, &validSingle)?;
                Ok(serde_json::to_value(saved).unwrap_or_else(|_| json!([])))
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        "saveWorkspace" => {
            let file = args
                .get("file")
                .and_then(Value::as_str)
                .filter(|s| isValidBotFile(s))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let workspace = args
                .get("workspace")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned);
            tokio::task::spawn_blocking(move || {
                let _ = host.ensureBotHome()?;
                let saved = store.saveWorkspace(&file, workspace)?;
                Ok(serde_json::to_value(saved).unwrap_or(Value::Null))
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        "saveSessionModel" => {
            let file = args
                .get("file")
                .and_then(Value::as_str)
                .filter(|s| isValidBotFile(s))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let modelId = args
                .get("modelId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| (1..=1024).contains(&utf16Len(s)))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let thinkingLevel = args
                .get("thinkingLevel")
                .and_then(Value::as_str)
                .filter(|s| isThinkingLevel(s))
                .map(str::to_owned);
            let contextWindow = args
                .get("contextWindow")
                .and_then(Value::as_u64)
                .map(|v| v as u32);
            let maxOutputTokens = args
                .get("maxOutputTokens")
                .and_then(Value::as_u64)
                .map(|v| v as u32);
            tokio::task::spawn_blocking(move || {
                let home = host.ensureBotHome()?;
                saveBotSessionModelSync(
                    &host,
                    &home,
                    &file,
                    &modelId,
                    thinkingLevel.as_deref(),
                    contextWindow,
                    maxOutputTokens,
                )
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        "createFolder" => {
            let name = args
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| (1..=40).contains(&utf16Len(s)))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let items: Vec<String> = args
                .get("items")
                .and_then(Value::as_array)
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            tokio::task::spawn_blocking(move || {
                let _ = host.ensureBotHome()?;
                let folder = store.createFolder(name, items)?;
                Ok(serde_json::to_value(folder).unwrap_or(Value::Null))
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        "renameFolder" => {
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| isValidWordId(s))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let name = args
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| (1..=40).contains(&utf16Len(s)))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            tokio::task::spawn_blocking(move || {
                let _ = host.ensureBotHome()?;
                store.renameFolder(&id, name)?;
                Ok(Value::Null)
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        "moveToFolder" => {
            let file = args
                .get("file")
                .and_then(Value::as_str)
                .filter(|s| isValidBotFile(s))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            let folder = args
                .get("folder")
                .and_then(Value::as_str)
                .filter(|s| isValidWordId(s))
                .map(str::to_owned);
            tokio::task::spawn_blocking(move || {
                let _ = host.ensureBotHome()?;
                store.moveToFolder(&file, folder.as_deref())?;
                Ok(Value::Null)
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        "removeFolder" => {
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| isValidWordId(s))
                .ok_or_else(|| TurnError::bad("参数错误"))?
                .to_owned();
            tokio::task::spawn_blocking(move || {
                let _ = host.ensureBotHome()?;
                store.removeFolder(&id)?;
                Ok(Value::Null)
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        "saveDockOrder" => {
            let dockOrder = args
                .get("dockOrder")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect::<Vec<_>>()
                });
            let folderId = args
                .get("folderId")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let folderItems = args
                .get("folderItems")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect::<Vec<_>>()
                });
            tokio::task::spawn_blocking(move || {
                let _ = host.ensureBotHome()?;
                store.saveDockOrder(dockOrder, folderId.as_deref(), folderItems)?;
                Ok(Value::Null)
            })
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试"))?
        }
        _ => Err(TurnError::bad("未知的 Bot 控制动作")),
    }
}
