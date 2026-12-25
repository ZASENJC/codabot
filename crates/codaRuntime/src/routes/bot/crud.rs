//! Bot 管理类路由（create / remove / avatar / persona / workspace / members / model / folder / dock / timer）。
use crate::bot::{
    avatar::{
        BotAvatarMutation, decodeBotAvatarBase64, maxAvatarBase64Length,
        prepareCustomBotAvatar, writePreparedBotAvatar,
    },
    characterCard::parseCharacterCardViaPolicy,
    files::{normalizeBotWorkspace, resolveBotInputFile},
    registry::{
        BotMeta, BotPlugins, BotRegistry, CloudRelayIdentity,
        findBotPreset, forgetBot, isBuiltinBotAvatarId, isValidBotFile, isValidDockOrderItem,
        isValidWordId, maxGroupMembers, maxPersonaLength, parseTimerInput,
        isConnectorToolPlugin, pickBotAvatarViaPolicy, pruneUnusedBotAvatars, saveBotAvatarValue,
    },
};
use crate::{
    desktop::{DesktopHost, reads::storeId},
    dispatch::RequestSource,
    history::Selection,
    routes::{Caller, Control, Fail, guard, invalidField, resolveWorkspace, trimmed},
    turn::TurnError,
};
use axum::http::StatusCode;
use coda_core::storage::{FileKind, LockKind, PathKey, ScopedFiles, StorageError, WriteQueue};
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

pub(crate) fn findBotSync(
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
    if presetId.as_deref() == Some("literatureScout")
        && !matches!(control.scienceState(), crate::profile::ScienceState::Enabled)
    {
        return Err(TurnError::new(
            StatusCode::CONFLICT,
            "Coda for Science 未启用或尚未下载，请先在「设置 → 模块」中启用后再创建该预设",
        )
        .into());
    }
    if presetId.as_deref() == Some("workspaceDeployer")
        && !matches!(
            control.desktopHost.workbench(),
            Ok(crate::profile::Workbench::Enabled)
        )
    {
        return Err(TurnError::new(
            StatusCode::CONFLICT,
            "Coda for Work 未启用或尚未下载，请先在「设置 → 模块」中启用后再创建该预设",
        )
        .into());
    }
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
    if control.desktopHost.isMobile() && !cfg!(target_os = "ios") && members.is_some() {
        return Err(
            TurnError::forbidden("手机首版只支持独立聊天，群聊协作请在电脑端使用").into(),
        );
    }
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
                        serde_json::from_value::<BotPlugins>(presetObj["plugins"].clone())
                            .ok()
                            .map(|mut p| {
                                p.tools.retain(|name| !isConnectorToolPlugin(name));
                                p
                            });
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

fn removalError(error: StorageError) -> TurnError {
    TurnError::new(
        StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        error.to_string(),
    )
}

/// 仅 QQ 专属目录和本群旧目录整体移除。其他群只移除该成员的线程，主会话最后删除。
fn botThreadTargets(files: &ScopedFiles, file: &str) -> Result<Vec<(String, bool)>, TurnError> {
    let sessions = ".agent/sessions";
    let stem = file.strip_suffix(".jsonl").unwrap_or(file);
    let groups = match files.list(&format!("{sessions}/groups")) {
        Ok(entries) => entries,
        Err(e) if e.code() == "ENOENT" => Vec::new(),
        Err(e) => return Err(removalError(e)),
    };
    let mut targets = Vec::new();
    for group in groups {
        if group.kind != FileKind::Directory {
            continue;
        }
        let dir = format!("{sessions}/groups/{}", group.name);
        targets.push((format!("{dir}/{file}"), false));
        if group.name == stem {
            targets.push((dir, true));
        }
    }
    targets.push((format!("{sessions}/qq/{stem}"), true));
    targets.push((format!("{sessions}/devices/{file}"), false));
    targets.push((format!("{sessions}/{file}"), false));
    Ok(targets)
}

/// 禁用 `fishPet` 工具插件：原生注册时直接写 `tools/fishPet.disabled`，
/// 否则桌面优先检查 `toolsV2/fishPet.tool.js` 并写 `toolsV2/fishPet.disabled`。
fn disableFishPetMarker(dataDir: &Path) {
    if crate::builtinTools::BuiltinToolRegistry::contains("fishPet") {
        if matches!(crate::builtinTools::isRemoved(dataDir, "fishPet"), Ok(false)) {
            let dir = dataDir.join("tools");
            let _ = fs::create_dir_all(&dir);
            let marker = dir.join("fishPet.disabled");
            if !marker.exists() {
                let _ = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&marker);
            }
        }
        return;
    }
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

/// 删除确认以主会话的实际字节为准，不能靠文件时间戳判断两次请求之间是否有新消息。
pub(super) fn removalRevision(files: &ScopedFiles, file: &str) -> Result<String, TurnError> {
    let hash = files
        .sha256(&format!(".agent/sessions/{file}"))
        .map_err(removalError)?;
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

pub(super) async fn remove(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let file = reqBotFile(input, "file")?;
    let expected = input
        .get("expectedRevision")
        .and_then(Value::as_str)
        .filter(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_owned);
    let retainMemSet: Option<HashSet<String>> = match input.get("retainMemoryIds") {
        None | Some(Value::Null) => None,
        Some(Value::Array(arr)) => {
            if arr.len() > 10_000 {
                return Err(invalidField("retainMemoryIds"));
            }
            let mut set = HashSet::with_capacity(arr.len());
            for item in arr {
                let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty() && s.len() <= 64) else {
                    return Err(invalidField("retainMemoryIds"));
                };
                set.insert(s.to_owned());
            }
            Some(set)
        }
        Some(_) => return Err(invalidField("retainMemoryIds")),
    };
    let retainSkillSet: Option<HashSet<String>> = match input.get("retainSkills") {
        None | Some(Value::Null) => None,
        Some(Value::Array(arr)) => {
            if arr.len() > 500 {
                return Err(invalidField("retainSkills"));
            }
            let mut set = HashSet::with_capacity(arr.len());
            for item in arr {
                let Some(s) = item
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.len() <= 96 && s.chars().all(|c| c.is_ascii_alphanumeric()))
                else {
                    return Err(invalidField("retainSkills"));
                };
                set.insert(s.to_owned());
            }
            Some(set)
        }
        Some(_) => return Err(invalidField("retainSkills")),
    };

    let host = control.desktopHost.clone();
    let store = control.botRegistry.clone();
    let memory = control.memory.clone();
    let dataDir = control.data.clone();

    let (homeReal, sessionOwnerId, retainedMemories) =
        tokio::task::spawn_blocking(move || -> Result<(String, Option<String>, usize), TurnError> {
            let home = host.ensureBotHome()?;
            let (bot, _) = findBotSync(&host, &home, &file)?;
            if bot["isDefault"].as_bool() == Some(true) {
                return Err(TurnError::forbidden("默认 Coda 无法删除"));
            }
            if bot.get("members").is_none()
                && retainMemSet.as_ref().is_some_and(|s| !s.is_empty())
            {
                let botName = bot["name"].as_str().unwrap_or("对话");
                let target = crate::memory::ArchiveTarget::botSession(&home, &file, botName);
                memory
                    .reconcileTargetIfPresent(&target)
                    .map_err(|e| {
                        TurnError::new(
                            StatusCode::from_u16(e.status).unwrap_or(StatusCode::CONFLICT),
                            e.message,
                        )
                    })?;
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
            if let Some(hub) = host.existingGroupRooms() {
                hub.evictIfIdle(&file)?;
            }

            let scope = uuid::Uuid::new_v4().to_string();
            let files = ScopedFiles::openUnleasedScoped(&home, &scope).map_err(removalError)?;
            let targets = botThreadTargets(&files, &file)?;
            let journals: Vec<_> = targets
                .iter()
                .filter(|(_, recursive)| !*recursive)
                .flat_map(|(path, _)| [format!("{path}.pending"), format!("{path}.resend")])
                .collect();
            let mut keys = vec![PathKey::resolve(&botDir).map_err(removalError)?];
            for path in targets.iter().map(|(path, _)| path).chain(&journals) {
                keys.push(files.rootKey().joinParts(&path.split('/').collect::<Vec<_>>()));
            }
            let lock = WriteQueue::global()
                .acquireLocal(&keys, LockKind::Write, true, Some(&scope), None)
                .map_err(removalError)?;
            // 在迁移或删除任何内容前核对全部单文件线程，避免留下含已确认输入或工具回执的孤立日志。
            for journal in journals {
                match files.stat(&journal) {
                    Err(e) if e.code() == "ENOENT" => {}
                    Err(e) => return Err(removalError(e)),
                    Ok(_) => return Err(TurnError::new(
                        StatusCode::CONFLICT,
                        "存在未合并的会话日志，请先恢复会话再删除",
                    )),
                }
            }

            if expected.as_deref() != Some(removalRevision(&files, &file)?.as_str()) {
                return Err(TurnError::busy("会话内容已变化或缺少当前预览，请重新核对后删除"));
            }

            // 删除前经 ScopedFiles 完整读取并校验所有勾选技能，缺失、符号链接或体积越界一律中止删除。
            let mut pendingSkills: Vec<(String, String)> = Vec::new();
            if let Some(ref slugs) = retainSkillSet
                && !slugs.is_empty()
            {
                let botScoped = ScopedFiles::openUnleasedScoped(&botDir, &scope)
                    .map_err(|e| {
                        TurnError::new(
                            StatusCode::from_u16(e.status()).unwrap_or(StatusCode::CONFLICT),
                            format!("无法读取会话技能目录，已取消删除：{e}"),
                        )
                    })?;
                let mut sortedSlugs: Vec<&String> = slugs.iter().collect();
                sortedSlugs.sort();
                for slug in sortedSlugs {
                    let relPath = format!("skill/{slug}/SKILL.md");
                    let bytes = botScoped.read(&relPath, 256 * 1024).map_err(|err| {
                        TurnError::new(
                            StatusCode::CONFLICT,
                            format!("勾选保留的技能「{slug}」不存在、为非法链接或超出大小限制（{}），已取消删除，请刷新后重试", err.code()),
                        )
                    })?;
                    let raw = String::from_utf8(bytes).map_err(|_| {
                        TurnError::new(
                            StatusCode::CONFLICT,
                            format!("勾选保留的技能「{slug}」不是有效 UTF-8 文本，已取消删除"),
                        )
                    })?;
                    pendingSkills.push((slug.clone(), raw));
                }
            }

            // 删除会话目录前先将全部勾选技能迁移至全局技能库并确认逐一落盘；任一重名无法分配或写入失败即回滚并中止删除。
            let mut createdSkillDirs: Vec<String> = Vec::new();
            let rollbackSkills = |scoped: &coda_core::storage::ScopedFiles, dirs: &[String]| {
                for dirRel in dirs {
                    let _ = scoped.remove(dirRel, true);
                }
            };
            let globalScopedOpt = if !pendingSkills.is_empty() {
                let globalScoped = coda_core::storage::ScopedFiles::openUnleased(&dataDir)
                    .map_err(|e| {
                        TurnError::new(
                            StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                            format!("无法打开全局技能目录，已取消删除：{e}"),
                        )
                    })?;
                let suffix: String = file
                    .strip_suffix(".jsonl")
                    .unwrap_or(&file)
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .take(6)
                    .collect();
                for (slug, content) in pendingSkills {
                    let mut migrated = false;
                    let mut candidates: Vec<String> = Vec::with_capacity(100);
                    candidates.push(slug.clone());
                    candidates.push(format!("{slug}Saved{suffix}"));
                    for n in 2..=99u32 {
                        candidates.push(format!("{slug}Saved{suffix}{n}"));
                    }
                    for target in candidates {
                        let destDir = format!("skills/{target}");
                        let dest = format!("{destDir}/SKILL.md");
                        if globalScoped.stat(&dest).is_ok() {
                            continue;
                        }
                        let createdDir = !globalScoped.directoryExists(&destDir).unwrap_or(false);
                        if createdDir
                            && let Err(e) = globalScoped.mkdir(&destDir, true)
                        {
                            rollbackSkills(&globalScoped, &createdSkillDirs);
                            return Err(TurnError::new(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                format!("迁移保留技能「{slug}」失败，已取消删除：{e}"),
                            ));
                        }
                        let finalText = if target != slug {
                            crate::memory::rewriteSkillFrontmatterName(&content, &target)
                        } else {
                            content.clone()
                        };
                        match globalScoped.write(
                            &dest,
                            finalText.as_bytes(),
                            coda_core::storage::WriteMode::Exclusive,
                            None,
                        ) {
                            Ok(()) => {
                                if createdDir {
                                    createdSkillDirs.push(destDir);
                                } else {
                                    createdSkillDirs.push(dest);
                                }
                                migrated = true;
                                break;
                            }
                            Err(e) if e.code() == "EEXIST" => continue,
                            Err(e) => {
                                if createdDir {
                                    let _ = globalScoped.remove(&destDir, true);
                                }
                                rollbackSkills(&globalScoped, &createdSkillDirs);
                                return Err(TurnError::new(
                                    StatusCode::INTERNAL_SERVER_ERROR,
                                    format!("迁移保留技能「{slug}」失败，已取消删除：{e}"),
                                ));
                            }
                        }
                    }
                    if !migrated {
                        rollbackSkills(&globalScoped, &createdSkillDirs);
                        return Err(TurnError::new(
                            StatusCode::CONFLICT,
                            format!(
                                "全局技能库中与「{slug}」重名的备用槽位已满，无法自动迁移，请先手动处理后再删除会话"
                            ),
                        ));
                    }
                }
                Some(globalScoped)
            } else {
                None
            };

            // 删除会话目录前先校验并复制勾选的核心记忆至全局共享层；任一勾选条目缺失或写库失败均回滚技能并中止删除。
            let (retainedCount, insertedOwnerIds) = if let Some(ref keepIds) = retainMemSet
                && !keepIds.is_empty()
            {
                match memory.retainBotMemoriesToOwner(&file, keepIds) {
                    Ok(res) => res,
                    Err(err) => {
                        if let Some(ref gs) = globalScopedOpt {
                            rollbackSkills(gs, &createdSkillDirs);
                        }
                        return Err(TurnError::new(
                            StatusCode::from_u16(err.status).unwrap_or(StatusCode::CONFLICT),
                            err.message,
                        ));
                    }
                }
            } else {
                (0, Vec::new())
            };

            let sessionOwnerId = fs::read_to_string(&sessionPath)
                .ok()
                .and_then(|raw| raw.lines().next().map(str::to_owned))
                .and_then(|line| serde_json::from_str::<Value>(&line).ok())
                .and_then(|header| header["id"].as_str().map(str::to_owned));
            let homeReal = coda_core::path::canonicalizePath(&home)
                .unwrap_or_else(|_| home.clone())
                .to_string_lossy()
                .into_owned();

            let deleteFilesRes: Result<(), TurnError> = (|| {
                for (path, recursive) in &targets {
                    if let Err(e) = files.remove(path, *recursive)
                        && e.code() != "ENOENT"
                    {
                        return Err(removalError(e));
                    }
                }
                if let Err(e) = fs::remove_dir_all(&botDir)
                    && e.kind() != ErrorKind::NotFound
                {
                    return Err(TurnError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!("删除 Coda 专属目录失败：{e}"),
                    ));
                }
                Ok(())
            })();
            if let Err(err) = deleteFilesRes {
                memory.rollbackRetainedOwnerMemories(&insertedOwnerIds);
                if let Some(ref gs) = globalScopedOpt {
                    rollbackSkills(gs, &createdSkillDirs);
                }
                return Err(err);
            }

            let _ = memory.removeBotScopesOnly(&file);
            drop(lock);

            if retainedCount > 0 {
                let _ = memory.exportArchiveToDisk(&home, None, "全局共享");
            }

            let (hasRemainingFish, _) = store.updateAndPruneAvatars(|_, _, registry| {
                forgetBot(registry, &file);
                Ok(registry
                    .bots
                    .values()
                    .any(|meta| meta.preset.as_deref() == Some("fish")))
            })?;
            // 只有明确的角色删除落盘后才发布墓碑。缺档与自愈都不调用此入口。
            crate::continuity::recordRemoved(&host,&file)?;
            if bot["preset"].as_str() == Some("fish") || !hasRemainingFish {
                disableFishPetMarker(&dataDir);
            }
            Ok((homeReal, sessionOwnerId, retainedCount))
        })
        .await
        .map_err(|_| super::super::unavailable())?
        .map_err(Fail::from)?;

    if retainedMemories > 0
        && let Some(ref model) = control.model
    {
        control.memory.spawnIndexMemories(model, caller.allowLocalCustom(), None);
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    {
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
    let _ = (homeReal, sessionOwnerId);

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
        if let Some(hub) = host.existingGroupRooms() {
            hub.notifyRosterOrConfigChanged(&file);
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
        if let Some(hub) = host.existingGroupRooms() {
            hub.notifyRosterOrConfigChanged(&file);
        }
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
        if let Some(hub) = host.existingGroupRooms() {
            hub.notifyRosterOrConfigChanged(&file);
        }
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
    let isGroupBot = tokio::task::spawn_blocking(move || -> Result<bool, TurnError> {
        let home = host.ensureBotHome()?;
        let summary = findBotSync(&host, &home, &fileCheck)?;
        Ok(summary.0["members"].is_array())
    })
    .await
    .map_err(|_| super::super::unavailable())??;

    let cloudRelay = relayIdentityFromSource(&caller.source);
    let localOwner = matches!(caller.source, RequestSource::Local) && caller.localOwner;
    // D8：群聊例行任务不绑定群级固定模型，触发时由各成员各自沿用自身模型，跳过群级模型校验。
    if timer.enabled && !isGroupBot {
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
    let data = control.data.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let _ = host.ensureBotHome()?;
        let timers = store.removeTimer(&file, &id)?;
        #[cfg(feature = "bot")]
        crate::permissionConnector::forgetRoutine(
            &data,
            &crate::desktop::reads::storeId(&file),
            &id,
        );
        #[cfg(not(feature = "bot"))]
        let _ = data;
        Ok(serde_json::to_value(timers).unwrap_or_else(|_| json!([])))
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}

/// iOS 切换账号时清理本机会话、附件、Bot 私有存储与接力游标。
/// 电脑上的历史不经此接口删除，账号不变的换主工作机也不调用此接口。
pub(super) async fn clearLocalHistory(control: &Control, caller: &Caller) -> Result<Value, Fail> {
    guard::strictLocalWith(caller, "仅允许本机客户端清理本机历史")?;
    if !control.desktopHost.isMobile() || !cfg!(target_os = "ios") {
        return Err(TurnError::forbidden("仅限 iOS 本机清理历史").into());
    }
    let host = control.desktopHost.clone();
    let store = control.botRegistry.clone();
    let data = control.data.clone();
    let _syncGuard = crate::continuity::syncLock().lock().await;
    tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
        let home = host.ensureBotHome()?;
        let registry = store.read()?;
        for file in registry.bots.keys() {
            if host.isSessionActive(&home, file) || host.hasActiveBotThreads(&home, file) {
                return Err(TurnError::busy("存在进行中的 Coda 回合，请结束后再切换账号"));
            }
        }
        let files = ScopedFiles::openUnleased(&home).map_err(crate::turnError::turnError)?;
        if files.stat(".agent").is_ok() {
            files.remove(".agent", true).map_err(crate::turnError::turnError)?;
        }
        for file in registry.bots.keys() {
            let dir = storeId(file);
            if files.stat(&dir).is_ok() {
                files.remove(&dir, true).map_err(crate::turnError::turnError)?;
            }
        }
        if files.stat("assets/chat").is_ok() {
            files.remove("assets/chat", true).map_err(crate::turnError::turnError)?;
        }
        // 登记与会话文件一起清空。留下空登记会让之后的同步一直读不出这些角色。
        store.update(|_, _, registry| {
            for file in registry.bots.keys().cloned().collect::<Vec<_>>() {
                crate::bot::registry::forgetBot(registry, &file);
            }
            Ok(())
        })?;
        let dataFiles = ScopedFiles::openUnleased(&data).map_err(crate::turnError::turnError)?;
        if dataFiles.stat("botContinuity").is_ok() {
            dataFiles
                .remove("botContinuity", true)
                .map_err(crate::turnError::turnError)?;
        }
        crate::continuity::storage(&data)?;
        Ok(json!({"cleared": true}))
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(Fail::from)
}
