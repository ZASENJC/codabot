//! Coda 协作管理类工具：`copyBotFile`、`routine`、`botGroupMembers`、`todoPlan`、`botPlugins`、`botPersona`、`botAvatar`、`botWorkspace`。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    CollabContext, botMembers, ensureStrictKeys, findBotInList, isGroupBot, listAllBots,
    normalizeBotLookupName, optTrimmedString, reqTrimmedString,
};
use crate::{
    routes::bot::{
        avatar::{BotAvatarMutation, prepareCustomBotAvatar, resolveBotInputFile, saveBotAvatarValue},
        crud::parseCharacterCardViaPolicy,
        registry::{
            BotPlugins, CloudRelayIdentity, botAvatarIds, cardsJson, expandTildeDirectory,
            findBotPreset, isCustomBotAvatar, maxGroupMembers, maxPersonaLength,
            normalizeBotWorkspace, parseTimerInput,
        },
    },
};
use anyhow::{Context, Result, anyhow, bail};
use coda_core::storage::{LockKind, PathKey, WriteQueue};
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
    time::Duration,
};

const coreBotToolPlugins: &[&str] = &["files", "askUser", "canvas", "pluginBuilder"];
const maxCopyBytes: u64 = 100 * 1024 * 1024;
const maxCopyFiles: usize = 2000;
const maxTodoPlanItems: usize = 20;

fn normalizeRelSubpath(raw: &str) -> Result<PathBuf> {
    let cleaned = raw.replace('\\', "/");
    let trimmed = cleaned.trim().trim_start_matches("./");
    if trimmed.is_empty() {
        bail!("路径无效");
    }
    let mut out = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => bail!("路径不能越出工作区边界"),
        }
    }
    if out.as_os_str().is_empty() {
        bail!("路径无效");
    }
    Ok(out)
}

fn ensureWithinRoot(root: &Path, candidate: &Path) -> Result<()> {
    let realRoot = coda_core::path::canonicalizePath(root).context("工作区目录不可用")?;
    let mut probe = candidate.to_path_buf();
    while !probe.exists() {
        let Some(parent) = probe.parent() else {
            bail!("目标路径越出边界");
        };
        probe = parent.to_path_buf();
    }
    let realProbe = coda_core::path::canonicalizePath(&probe).context("无法解析目标路径")?;
    if !coda_core::path::isSameOrWithinPath(&realRoot, &realProbe) {
        bail!("只能操作当前工作区内的文件");
    }
    Ok(())
}

fn isProtectedEntry(root: &Path, target: &Path) -> bool {
    let Some(rel) = coda_core::path::stripLogicalPrefix(root, target) else {
        return false;
    };
    let s = rel.to_string_lossy().replace('\\', "/").to_lowercase();
    if s.is_empty() {
        return true;
    }
    s.split('/').any(|seg| matches!(seg, ".coda.json" | "bots.json" | ".agent"))
}

fn copyRecursiveNoOverwrite(
    sourceRoot: &Path,
    targetRoot: &Path,
    home: &Path,
    src: &Path,
    dst: &Path,
    count: &mut usize,
) -> Result<()> {
    if isProtectedEntry(sourceRoot, src) || isProtectedEntry(home, src) {
        bail!("不能复制受保护的内部文件");
    }
    if isProtectedEntry(targetRoot, dst) || isProtectedEntry(home, dst) {
        bail!("不能写入受保护的内部路径");
    }
    let meta = fs::symlink_metadata(src).context("找不到源文件")?;
    if meta.file_type().is_symlink() {
        bail!("不支持复制符号链接");
    }
    if fs::symlink_metadata(dst).is_ok() {
        bail!("目标路径已存在，不能覆盖已有文件");
    }
    if meta.is_file() {
        if meta.len() > maxCopyBytes {
            bail!("单个复制文件不能超过 100MB");
        }
        *count += 1;
        if *count > maxCopyFiles {
            bail!("单次复制文件数量超过上限");
        }
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut reader = fs::File::open(src)?;
        let mut writer = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dst)
            .context("目标文件已存在或无法创建")?;
        std::io::copy(&mut reader, &mut writer)?;
        return Ok(());
    }
    if meta.is_dir() {
        fs::create_dir(dst).context("目标目录已存在或无法创建")?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copyRecursiveNoOverwrite(
                sourceRoot,
                targetRoot,
                home,
                &entry.path(),
                &dst.join(entry.file_name()),
                count,
            )?;
        }
        return Ok(());
    }
    bail!("只能复制普通文件或目录");
}

pub(super) async fn execCopyBotFile(ctx: &CollabContext, args: &Value) -> Result<Value> {
    ensureStrictKeys(args, &["fromBot", "sourcePath", "targetPath"])?;
    let fromBot = reqTrimmedString(args, "fromBot", 128)?;
    let sourcePathArg = reqTrimmedString(args, "sourcePath", 1024)?;
    let targetPathArg = optTrimmedString(args, "targetPath", 1024)?;

    let all = listAllBots(ctx).await?;
    let selfBot = all
        .iter()
        .find(|b| b["file"].as_str() == Some(&ctx.selfFile))
        .cloned()
        .context("找不到当前 Coda")?;
    let cleanFrom = normalizeBotLookupName(&fromBot);
    let byId = all.iter().find(|item| {
        item["file"].as_str() == Some(fromBot.as_str())
            || item["storeId"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(&fromBot))
    });
    let sourceBot = if let Some(found) = byId {
        found.clone()
    } else {
        let byName: Vec<&Value> = all
            .iter()
            .filter(|item| {
                !isGroupBot(item)
                    && item["name"]
                        .as_str()
                        .unwrap_or_default()
                        .trim()
                        .to_lowercase()
                        == cleanFrom
            })
            .collect();
        if byName.len() > 1 {
            bail!("存在多个名为「{fromBot}」的源 Coda，请先用 listBots 确认 file 或 storeId");
        }
        byName
            .first()
            .copied()
            .cloned()
            .context("找不到源 Coda，请先用 listBots 确认名称、file 或 storeId")?
    };
    if sourceBot["file"].as_str() == Some(&ctx.selfFile) {
        bail!("不能从自己的文件夹复制，请直接操作当前文件夹");
    }

    let sourceStoreId = sourceBot["storeId"]
        .as_str()
        .context("源 Coda 缺少 storeId")?
        .to_owned();
    let sourceBotName = sourceBot["name"].as_str().unwrap_or_default().to_owned();
    let sourceWorkspace = sourceBot
        .get("workspace")
        .and_then(Value::as_str)
        .and_then(|w| (ctx.resolveDirectory)(w).ok());
    let selfWorkspace = selfBot
        .get("workspace")
        .and_then(Value::as_str)
        .and_then(|w| (ctx.resolveDirectory)(w).ok());
    let home = ctx.home.clone();
    let selfStoreId = ctx.selfStoreId.clone();

    tokio::task::spawn_blocking(move || -> Result<Value> {
        let srcRel = normalizeRelSubpath(&sourcePathArg)?;
        let defaultSourceRoot = home.join(&sourceStoreId);
        let (sourceRoot, source) = if let Some(bound) = sourceWorkspace {
            let candidate = bound.join(&srcRel);
            if candidate.exists() && ensureWithinRoot(&bound, &candidate).is_ok() {
                (bound, coda_core::path::canonicalizePath(&candidate)?)
            } else {
                let c = defaultSourceRoot.join(&srcRel);
                ensureWithinRoot(&defaultSourceRoot, &c)?;
                (
                    defaultSourceRoot,
                    coda_core::path::canonicalizePath(&c).context("找不到源文件")?,
                )
            }
        } else {
            let c = defaultSourceRoot.join(&srcRel);
            ensureWithinRoot(&defaultSourceRoot, &c)?;
            (
                defaultSourceRoot,
                coda_core::path::canonicalizePath(&c).context("找不到源文件")?,
            )
        };
        let realHome = coda_core::path::canonicalizePath(&home).unwrap_or_else(|_| home.clone());
        let realSourceRoot =
            coda_core::path::canonicalizePath(&sourceRoot).unwrap_or(sourceRoot.clone());
        if isProtectedEntry(&realSourceRoot, &source) || isProtectedEntry(&realHome, &source) {
            bail!("不能复制受保护的内部文件");
        }

        let defaultName = source
            .file_name()
            .and_then(|s| s.to_str())
            .context("无法确定目标文件名")?
            .to_owned();
        let rawTarget = targetPathArg
            .unwrap_or(defaultName)
            .replace('\\', "/");
        let rawTarget = rawTarget.trim_start_matches("./");
        let toShared = rawTarget.starts_with("shared/") || rawTarget.starts_with("../shared/");
        let targetRoot = if toShared {
            home.join("shared")
        } else {
            selfWorkspace.unwrap_or_else(|| home.join(&selfStoreId))
        };
        let cleanTarget = if toShared {
            rawTarget
                .trim_start_matches("../")
                .trim_start_matches("shared/")
                .trim_start_matches('/')
                .to_owned()
        } else {
            let prefix = format!("{}/", selfStoreId.to_lowercase());
            if rawTarget.to_lowercase().starts_with(&prefix) {
                rawTarget[selfStoreId.len() + 1..].to_owned()
            } else {
                rawTarget.to_owned()
            }
        };
        let dstRel = normalizeRelSubpath(&cleanTarget).context("请指定有效的目标文件名或相对路径")?;
        fs::create_dir_all(&targetRoot)?;
        let realTargetRoot = coda_core::path::canonicalizePath(&targetRoot)?;
        let destination = realTargetRoot.join(&dstRel);
        ensureWithinRoot(&realTargetRoot, &destination)?;
        if isProtectedEntry(&realTargetRoot, &destination)
            || isProtectedEntry(&realHome, &destination)
        {
            bail!("不能写入受保护的内部路径");
        }

        let srcKey = PathKey::resolve(&source).map_err(|e| anyhow!("{e}"))?;
        let dstParentKey = PathKey::resolve(destination.parent().unwrap_or(&realTargetRoot))
            .map_err(|e| anyhow!("{e}"))?;
        let dstKey = dstParentKey.joinParts(&[destination
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()]);
        let _lock = WriteQueue::global()
            .acquireLocal(
                &[srcKey, dstKey],
                LockKind::Write,
                false,
                None,
                Some(Duration::from_secs(30)),
            )
            .map_err(|e| anyhow!("{e}"))?;

        let mut copied = 0usize;
        copyRecursiveNoOverwrite(
            &realSourceRoot,
            &realTargetRoot,
            &realHome,
            &source,
            &destination,
            &mut copied,
        )?;

        let relSource = source
            .strip_prefix(&realSourceRoot)
            .unwrap_or(&source)
            .to_string_lossy()
            .replace('\\', "/");
        let relTarget = destination
            .strip_prefix(&realHome)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| destination.to_string_lossy().into_owned());
        Ok(json!({
            "fromBot": sourceBotName,
            "storeId": sourceStoreId,
            "sourcePath": relSource,
            "targetPath": relTarget,
        }))
    })
    .await
    .context("复制文件失败")?
}

pub(super) async fn execRoutine(ctx: &CollabContext, args: &Value) -> Result<Value> {
    ensureStrictKeys(args, &["action", "id", "title", "prompt", "schedule", "enabled"])?;
    let action = reqTrimmedString(args, "action", 16)?;
    let store = ctx.host.botRegistry().clone();
    let selfFile = ctx.selfFile.clone();
    match action.as_str() {
        "list" => {
            let all = listAllBots(ctx).await?;
            let me = findBotInList(&all, &ctx.selfFile, &ctx.selfFile)?;
            Ok(json!({ "timers": me.get("timers").cloned().unwrap_or_else(|| json!([])) }))
        }
        "remove" => {
            let id = reqTrimmedString(args, "id", 64).context("删除例行任务需要 id，请先 list")?;
            let data = ctx.data.clone();
            let timers = tokio::task::spawn_blocking(move || {
                let timers = store.removeTimer(&selfFile, &id)?;
                #[cfg(feature = "bot")]
                crate::permissionConnector::forgetRoutine(
                    &data,
                    &crate::desktop::reads::storeId(&selfFile),
                    &id,
                );
                #[cfg(not(feature = "bot"))]
                let _ = data;
                Ok::<_, crate::turn::TurnError>(timers)
            })
            .await
            .context("删除例行任务失败")?
            .map_err(|e| anyhow!("{}", e.message))?;
            Ok(json!({ "action": "remove", "timers": timers }))
        }
        "save" => {
            let title = optTrimmedString(args, "title", 40)?;
            let prompt = optTrimmedString(args, "prompt", 4000)?;
            if title.is_none() || prompt.is_none() || args.get("schedule").is_none() {
                bail!("保存例行任务需要 title、prompt 和 schedule");
            }
            let mut map = Map::new();
            if let Some(id) = optTrimmedString(args, "id", 64)? {
                map.insert("id".into(), json!(id));
            }
            let titleText = title.unwrap();
            map.insert("title".into(), json!(titleText));
            map.insert("prompt".into(), json!(prompt.unwrap()));
            map.insert("schedule".into(), args["schedule"].clone());
            map.insert(
                "enabled".into(),
                json!(args.get("enabled").and_then(Value::as_bool).unwrap_or(true)),
            );
            map.insert("modelId".into(), json!(ctx.modelId));
            let timerInput = parseTimerInput(&map).map_err(|e| anyhow!("{}", e.message))?;
            let localClient = ctx.localClient;
            let restricted = ctx.restricted;
            let cloudRelay = ctx.cloudRelay.as_ref().map(|c| CloudRelayIdentity {
                userId: c.userId.clone(),
                tenant: c.tenant.clone(),
            });
            let timers = tokio::task::spawn_blocking(move || {
                store.saveTimer(&selfFile, timerInput, localClient, restricted, cloudRelay)
            })
            .await
            .context("保存例行任务失败")?
            .map_err(|e| anyhow!("{}", e.message))?;
            Ok(json!({ "action": "save", "title": titleText, "timers": timers }))
        }
        _ => bail!("不支持的 routine action：{action}"),
    }
}

pub(super) async fn execBotGroupMembers(ctx: &CollabContext, args: &Value) -> Result<Value> {
    ensureStrictKeys(args, &["action", "group", "members"])?;
    let action = reqTrimmedString(args, "action", 16)?;
    let groupArg = optTrimmedString(args, "group", 128)?;
    let all = listAllBots(ctx).await?;
    let groups: Vec<&Value> = all.iter().filter(|b| isGroupBot(b)).collect();
    let targetGroup = if let Some(query) = groupArg {
        if let Some(byFile) = groups.iter().find(|g| g["file"].as_str() == Some(query.as_str())) {
            (*byFile).clone()
        } else {
            let byName: Vec<&&Value> = groups
                .iter()
                .filter(|g| {
                    g["name"]
                        .as_str()
                        .unwrap_or_default()
                        .trim()
                        .to_lowercase()
                        == query.to_lowercase()
                })
                .collect();
            if byName.len() > 1 {
                let files: Vec<&str> = byName
                    .iter()
                    .filter_map(|g| g["file"].as_str())
                    .collect();
                bail!("存在多个同名群聊「{query}」，请传入具体的群聊 file（{}）", files.join("、"));
            }
            if let Some(found) = byName.first() {
                (**found).clone()
            } else if groups.is_empty() {
                bail!("当前还没有已创建的群聊");
            } else {
                let desc: Vec<String> = groups
                    .iter()
                    .map(|g| {
                        format!(
                            "{}（{}）",
                            g["name"].as_str().unwrap_or_default(),
                            g["file"].as_str().unwrap_or_default()
                        )
                    })
                    .collect();
                bail!("找不到该群聊；当前已有的群聊：{}", desc.join("、"));
            }
        }
    } else {
        if !ctx.isGroupHost {
            bail!("当前不是群聊会话，请通过 group 参数指定目标群聊的名称或 file");
        }
        groups
            .iter()
            .find(|g| g["file"].as_str() == Some(&ctx.selfFile))
            .copied()
            .cloned()
            .context("找不到当前群聊")?
    };

    let groupFile = targetGroup["file"].as_str().context("群聊缺少 file")?.to_owned();
    let groupName = targetGroup["name"].as_str().unwrap_or_default().to_owned();
    let singles: Vec<&Value> = all.iter().filter(|b| !isGroupBot(b)).collect();

    if action == "list" {
        let currentMembers = botMembers(&targetGroup);
        let currentSet: HashSet<&str> = currentMembers.iter().map(String::as_str).collect();
        let members: Vec<Value> = currentMembers
            .iter()
            .filter_map(|f| singles.iter().find(|s| s["file"].as_str() == Some(f.as_str())))
            .map(|m| json!({ "name": m["name"], "file": m["file"], "storeId": m["storeId"] }))
            .collect();
        let candidates: Vec<Value> = singles
            .iter()
            .filter(|s| !currentSet.contains(s["file"].as_str().unwrap_or_default()))
            .map(|m| json!({ "name": m["name"], "file": m["file"], "storeId": m["storeId"] }))
            .collect();
        return Ok(json!({
            "group": { "name": groupName, "file": groupFile },
            "maxMembers": maxGroupMembers,
            "members": members,
            "candidates": candidates,
        }));
    }
    if action != "add" {
        bail!("不支持的 botGroupMembers action：{action}");
    }
    let rawMembers = args
        .get("members")
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty() && arr.len() <= maxGroupMembers)
        .context("新增群聊成员需要提供 members 列表")?;
    let mut resolvedFiles = Vec::new();
    for item in rawMembers {
        let raw = item.as_str().context("members 项必须是字符串")?;
        let query = raw.trim().trim_start_matches('@').trim();
        if let Some(byFile) = singles.iter().find(|s| {
            s["file"].as_str() == Some(query)
                || s["storeId"]
                    .as_str()
                    .is_some_and(|sid| sid.eq_ignore_ascii_case(query))
        }) {
            resolvedFiles.push(byFile["file"].as_str().unwrap_or_default().to_owned());
            continue;
        }
        let byName: Vec<&&Value> = singles
            .iter()
            .filter(|s| {
                s["name"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase()
                    == query.to_lowercase()
            })
            .collect();
        if byName.len() > 1 {
            let files: Vec<&str> = byName.iter().filter_map(|s| s["file"].as_str()).collect();
            bail!("存在多个名为「{query}」的单个 Coda，请传入具体 file（{}）", files.join("、"));
        }
        let Some(found) = byName.first() else {
            let names: Vec<&str> = singles.iter().filter_map(|s| s["name"].as_str()).collect();
            bail!("找不到名为「{raw}」的单个 Coda；可选的单个 Coda：{}", names.join("、"));
        };
        resolvedFiles.push(found["file"].as_str().unwrap_or_default().to_owned());
    }

    let validSingleFiles: HashSet<String> = singles
        .iter()
        .filter_map(|s| s["file"].as_str().map(str::to_owned))
        .collect();
    let store = ctx.host.botRegistry().clone();
    let gFile = groupFile.clone();
    let savedFiles = tokio::task::spawn_blocking(move || {
        store.addGroupMembers(&gFile, &resolvedFiles, &validSingleFiles)
    })
    .await
    .context("新增群聊成员失败")?
    .map_err(|e| anyhow!("{}", e.message))?;

    let savedBots: Vec<Value> = savedFiles
        .iter()
        .filter_map(|f| singles.iter().find(|s| s["file"].as_str() == Some(f.as_str())))
        .map(|m| json!({ "name": m["name"], "file": m["file"], "storeId": m["storeId"] }))
        .collect();
    Ok(json!({
        "action": "add",
        "group": { "name": groupName, "file": groupFile },
        "members": savedBots,
    }))
}

pub(super) fn execTodoPlan(args: &Value) -> Result<Value> {
    ensureStrictKeys(args, &["title", "items"])?;
    let title = optTrimmedString(args, "title", 60)?;
    let rawItems = args
        .get("items")
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty() && arr.len() <= maxTodoPlanItems)
        .context("请提供至少 1 条有效的规划步骤")?;
    let mut items = Vec::new();
    let mut usedIds = HashSet::new();
    for (idx, raw) in rawItems.iter().enumerate() {
        ensureStrictKeys(raw, &["id", "content", "status"])?;
        let content = reqTrimmedString(raw, "content", 200)?;
        let rawStatus = reqTrimmedString(raw, "status", 32)?;
        let status = match rawStatus.as_str() {
            "pending" => "pending",
            "inProgress" | "in_progress" => "inProgress",
            "completed" => "completed",
            "cancelled" => "cancelled",
            _ => bail!("无效的步骤状态：{rawStatus}"),
        };
        let mut id = optTrimmedString(raw, "id", 64)?.unwrap_or_else(|| (idx + 1).to_string());
        if !usedIds.insert(id.clone()) {
            id = format!("{}_{}", id, idx + 1);
            usedIds.insert(id.clone());
        }
        items.push(json!({ "id": id, "content": content, "status": status }));
    }
    let activeCount = items
        .iter()
        .filter(|i| i["status"].as_str() != Some("cancelled"))
        .count();
    let completed = items
        .iter()
        .filter(|i| i["status"].as_str() == Some("completed"))
        .count();
    let inProgress = items
        .iter()
        .filter(|i| i["status"].as_str() == Some("inProgress"))
        .count();
    let total = if activeCount > 0 { activeCount } else { items.len() };
    let mut out = json!({
        "items": items,
        "summary": {
            "completed": completed,
            "inProgress": inProgress,
            "total": total,
        }
    });
    if let Some(t) = title {
        out["title"] = json!(t);
    }
    Ok(out)
}

#[derive(Clone)]
struct ToolPluginEntry {
    name: String,
    displayName: String,
    description: String,
    enabled: bool,
    loadError: Option<String>,
}

async fn collectAvailableTools(ctx: &CollabContext) -> Vec<ToolPluginEntry> {
    let mut map: std::collections::BTreeMap<String, ToolPluginEntry> = Default::default();
    // N2-E / N3-D ⑩：有原生 PluginRuntime 时优先汇总原生内置工具与 QuickJS v2 快照，不再合并旧 v1 插件。
    if let Some(runtime) = &ctx.plugins {
        if let Ok(conf) = crate::desktop::readJson(&ctx.data, "settings.json") {
            for &plugin in crate::builtinTools::BuiltinToolRegistry::all() {
                let id = plugin.id();
                if id == "workspace"
                    && ctx
                        .host
                        .workbench()
                        .unwrap_or(crate::profile::Workbench::Missing)
                        == crate::profile::Workbench::Missing
                {
                    continue;
                }
                if matches!(crate::builtinTools::isRemoved(&ctx.data, id), Ok(true)) {
                    continue;
                }
                let enabled = crate::builtinTools::isEnabled(&ctx.data, id);
                if !enabled && id != "fishPet" {
                    continue;
                }
                let merged = crate::builtinTools::mergeRuleDefaults(
                    &plugin.configRules(),
                    conf.pointer(&format!("/toolConfigs/{id}")),
                );
                let loadError = plugin.validateConfig(merged).err();
                let desc = if plugin.description().is_empty() {
                    plugin.prompt().lines().next().unwrap_or_default().to_owned()
                } else {
                    plugin.description().to_owned()
                };
                map.insert(
                    id.to_owned(),
                    ToolPluginEntry {
                        name: id.to_owned(),
                        displayName: plugin.displayName().to_owned(),
                        description: desc,
                        enabled,
                        loadError,
                    },
                );
            }
            for item in runtime.snapshot(&conf, None).await {
                if map.contains_key(&item.id) {
                    continue;
                }
                let (displayName, description, loadError) = match &item.state {
                    crate::plugins::NativeState::Ready(plugin) => {
                        let desc = plugin.description();
                        let desc = if desc.is_empty() {
                            plugin.prompt.lines().next().unwrap_or_default().to_owned()
                        } else {
                            desc.to_owned()
                        };
                        (plugin.displayName().to_owned(), desc, None)
                    }
                    crate::plugins::NativeState::Failed(err) => {
                        (item.id.clone(), String::new(), Some(err.clone()))
                    }
                };
                map.insert(
                    item.id.clone(),
                    ToolPluginEntry {
                        name: item.id,
                        displayName,
                        description,
                        enabled: true,
                        loadError,
                    },
                );
            }
        }
        // 首装默认停用的 fishPet 仍允许显式绑定（由后续绑定逻辑处理），过渡期检查 toolsV2 存在性补录。
        if !map.contains_key("fishPet")
            && !crate::builtinTools::BuiltinToolRegistry::contains("fishPet")
            && ctx.data.join("toolsV2").join("fishPet.tool.js").is_file()
        {
            map.insert(
                "fishPet".into(),
                ToolPluginEntry {
                    name: "fishPet".into(),
                    displayName: "fishPet".into(),
                    description: String::new(),
                    enabled: false,
                    loadError: None,
                },
            );
        }
        return map.into_values().collect();
    }
    map.into_values().collect()
}

fn optStringList(args: &Value, key: &str, maxItems: usize) -> Result<Option<Vec<String>>> {
    let Some(val) = args.get(key) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let arr = val.as_array().with_context(|| format!("参数 {key} 必须是数组"))?;
    if arr.len() > maxItems {
        bail!("参数 {key} 项数超过上限");
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .with_context(|| format!("参数 {key} 包含无效项"))?;
        out.push(s.to_owned());
    }
    Ok(Some(out))
}

pub(super) async fn execBotPlugins(ctx: &CollabContext, args: &Value) -> Result<Value> {
    ensureStrictKeys(args, &["action", "tools", "skills"])?;
    let action = reqTrimmedString(args, "action", 16)?;
    let toolsArg = optStringList(args, "tools", 200)?;
    let skillsArg = optStringList(args, "skills", 200)?;

    let allBots = listAllBots(ctx).await?;
    let me = findBotInList(&allBots, &ctx.selfFile, &ctx.selfFile)?;
    let allTools = collectAvailableTools(ctx).await;
    let coreSet: HashSet<&str> = coreBotToolPlugins.iter().copied().collect();
    let bindableTools: Vec<&ToolPluginEntry> = allTools
        .iter()
        .filter(|t| {
            t.enabled
                && t.loadError.is_none()
                && !coreSet.contains(t.name.as_str())
                && !crate::routes::bot::registry::isConnectorToolPlugin(&t.name)
                && t.name != "mailbox"
        })
        .collect();
    let data = ctx.data.clone();
    let home = ctx.home.clone();
    let bindableSkills = tokio::task::spawn_blocking(move || {
        crate::registry::skills::listEnabledSkills(&data, &home)
    })
    .await
    .context("读取可用技能失败")?;

    let current: Option<BotPlugins> = me
        .get("plugins")
        .filter(|v| v.is_object())
        .and_then(|v| serde_json::from_value(v.clone()).ok());

    if action == "list" {
        let preset = findBotPreset(me.get("preset").and_then(Value::as_str));
        let mut out = json!({
            "mode": if current.is_some() { "bound" } else { "all" },
            "coreTools": coreBotToolPlugins,
            "connectorTools": allTools
                .iter()
                .filter(|t| t.enabled
                    && t.loadError.is_none()
                    && crate::routes::bot::registry::isConnectorToolPlugin(&t.name))
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            "bound": current,
            "available": {
                "tools": bindableTools.iter().map(|t| json!({
                    "name": t.name,
                    "displayName": t.displayName,
                    "description": t.description,
                    "bound": current.as_ref().is_none_or(|c| c.tools.contains(&t.name)),
                })).collect::<Vec<_>>(),
                "skills": bindableSkills.iter().map(|(name, desc)| json!({
                    "name": name,
                    "description": desc,
                    "bound": current.as_ref().is_none_or(|c| c.skills.contains(name)),
                })).collect::<Vec<_>>(),
            }
        });
        if let Some(p) = preset
            && let Some(rec) = p.get("plugins")
        {
            out["presetRecommended"] = rec.clone();
        }
        return Ok(out);
    }

    let store = ctx.host.botRegistry().clone();
    let selfFile = ctx.selfFile.clone();
    if action == "reset" {
        tokio::task::spawn_blocking(move || store.savePlugins(&selfFile, None))
            .await
            .context("重置插件绑定失败")?
            .map_err(|e| anyhow!("{}", e.message))?;
        return Ok(json!({ "action": "reset", "mode": "all", "bound": null }));
    }

    let mut validTools: HashSet<String> = bindableTools.iter().map(|t| t.name.clone()).collect();
    for t in &allTools {
        if t.name == "fishPet" && t.loadError.is_none() {
            validTools.insert(t.name.clone());
        }
    }
    let validSkills: HashSet<String> = bindableSkills.iter().map(|(n, _)| n.clone()).collect();
    let reqTools: Vec<String> = toolsArg
        .clone()
        .unwrap_or_default()
        .into_iter()
        .filter(|n| {
            !coreSet.contains(n.as_str()) && !crate::routes::bot::registry::isConnectorToolPlugin(n)
        })
        .collect();
    let reqSkills: Vec<String> = skillsArg.clone().unwrap_or_default();

    if action != "unbind" {
        let unknownTools: Vec<&str> = reqTools
            .iter()
            .filter(|n| !validTools.contains(*n))
            .map(String::as_str)
            .collect();
        let unknownSkills: Vec<&str> = reqSkills
            .iter()
            .filter(|n| !validSkills.contains(*n))
            .map(String::as_str)
            .collect();
        if !unknownTools.is_empty() || !unknownSkills.is_empty() {
            let mut parts = Vec::new();
            if !unknownTools.is_empty() {
                parts.push(format!(
                    "未知、未安装或未启用的工具插件：{}（如需使用内置可选插件，请先在「设置 → 插件」中安装并启用）",
                    unknownTools.join("、")
                ));
            }
            if !unknownSkills.is_empty() {
                parts.push(format!("未知或未启用的技能：{}", unknownSkills.join("、")));
            }
            parts.push("请先用 botPlugins 的 list 查看可用名称".into());
            bail!("{}", parts.join("；"));
        }
    }

    let next = match action.as_str() {
        "set" => BotPlugins {
            tools: if toolsArg.is_some() {
                reqTools
            } else {
                current.as_ref().map(|c| c.tools.clone()).unwrap_or_default()
            },
            skills: if skillsArg.is_some() {
                reqSkills
            } else {
                current.as_ref().map(|c| c.skills.clone()).unwrap_or_default()
            },
        },
        "bind" => {
            let mut tools = current.as_ref().map(|c| c.tools.clone()).unwrap_or_default();
            for t in reqTools {
                if !tools.contains(&t) {
                    tools.push(t);
                }
            }
            let mut skills = current.as_ref().map(|c| c.skills.clone()).unwrap_or_default();
            for s in reqSkills {
                if !skills.contains(&s) {
                    skills.push(s);
                }
            }
            BotPlugins { tools, skills }
        }
        "unbind" => {
            let baseTools = current.as_ref().map(|c| c.tools.clone()).unwrap_or_else(|| {
                if !bindableTools.is_empty() {
                    bindableTools.iter().map(|t| t.name.clone()).collect()
                } else {
                    validTools.into_iter().collect()
                }
            });
            let baseSkills = current
                .as_ref()
                .map(|c| c.skills.clone())
                .unwrap_or_else(|| bindableSkills.iter().map(|(n, _)| n.clone()).collect());
            BotPlugins {
                tools: baseTools.into_iter().filter(|n| !reqTools.contains(n)).collect(),
                skills: baseSkills.into_iter().filter(|n| !reqSkills.contains(n)).collect(),
            }
        }
        _ => bail!("不支持的 botPlugins action：{action}"),
    };

    let saved = tokio::task::spawn_blocking(move || store.savePlugins(&selfFile, Some(next)))
        .await
        .context("保存插件绑定失败")?
        .map_err(|e| anyhow!("{}", e.message))?;
    Ok(json!({
        "action": action,
        "mode": "bound",
        "bound": saved,
        "note": "注意：qqOfficial 为单会话独占插件，绑定到当前会话后会自动从其他 Coda 会话解绑，由当前 Coda 在后台处理与回复 QQ 消息（聊天正文不进入 Coda 会话上下文，触发对话时在会话内显示提示条）。",
    }))
}

pub(super) async fn execBotPersona(ctx: &CollabContext, args: &Value) -> Result<Value> {
    ensureStrictKeys(args, &["action", "path", "persona", "name", "renameToCard"])?;
    let action = reqTrimmedString(args, "action", 16)?;
    let pathArg = optTrimmedString(args, "path", 1024)?;
    let personaArg = optTrimmedString(args, "persona", maxPersonaLength)?;
    let nameArg = optTrimmedString(args, "name", 40)?;
    let renameToCard = args.get("renameToCard").and_then(Value::as_bool);

    let allBots = listAllBots(ctx).await?;
    let me = findBotInList(&allBots, &ctx.selfFile, &ctx.selfFile)?;
    let isDefault = me["isDefault"] == true;
    let botName = me["name"].as_str().unwrap_or_default().to_owned();
    let botPreset = me.get("preset").and_then(Value::as_str).map(str::to_owned);
    let botWorkspace = me.get("workspace").and_then(Value::as_str).map(str::to_owned);
    let store = ctx.host.botRegistry().clone();

    if action == "get" {
        let selfFile = ctx.selfFile.clone();
        let reg = tokio::task::spawn_blocking(move || store.read())
            .await
            .context("读取人设失败")?
            .map_err(|e| anyhow!("{}", e.message))?;
        let customOverride = reg
            .bots
            .get(&selfFile)
            .and_then(|m| m.persona.clone());
        let preset = findBotPreset(botPreset.as_deref());
        let mode = if preset.is_some() {
            "preset"
        } else if customOverride.is_some() {
            "custom"
        } else if isDefault {
            "defaultCard"
        } else {
            "global"
        };
        let personaVal = if let Some(p) = preset {
            p.get("persona").cloned().unwrap_or(Value::Null)
        } else if let Some(c) = customOverride {
            json!(c)
        } else if isDefault {
            cardsJson().get("persona").cloned().unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        return Ok(json!({
            "name": botName,
            "mode": mode,
            "preset": preset.and_then(|p| p.get("id")).cloned().unwrap_or(Value::Null),
            "persona": personaVal,
        }));
    }

    if isGroupBot(&me) {
        bail!("群聊主持不直接设置角色人设，请为群成员分别设置");
    }
    if findBotPreset(botPreset.as_deref()).is_some() {
        bail!("内置预设 Coda 的角色人设是固定的，请新建普通 Coda 设置专属人设");
    }

    let host = ctx.host.clone();
    let home = ctx.home.clone();
    let selfFile = ctx.selfFile.clone();
    let selfStoreId = ctx.selfStoreId.clone();
    tokio::task::spawn_blocking(move || -> Result<Value> {
        let commit = |nextPersona: Option<&str>, targetName: Option<&str>| -> Result<(String, Option<String>)> {
            let trimmedName = targetName
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    let units: Vec<u16> = s.encode_utf16().take(40).collect();
                    String::from_utf16_lossy(&units)
                });
            let mut nextName = botName.clone();
            let mut renamed = false;
            if let Some(ref target) = trimmedName
                && target != &botName
            {
                nextName = host
                    .renameBotSessionSync(&home, &selfFile, target)
                    .map_err(|e| anyhow!("{}", e.message))?;
                renamed = true;
            }
            match store.savePersona(&selfFile, nextPersona) {
                Ok(saved) => Ok((nextName, saved)),
                Err(err) => {
                    if renamed {
                        let _ = host.renameBotSessionSync(&home, &selfFile, &botName);
                    }
                    Err(anyhow!("{}", err.message))
                }
            }
        };

        match action.as_str() {
            "reset" => {
                let (nextName, _) = commit(None, nameArg.as_deref())?;
                let defaultPersona = if isDefault {
                    cardsJson().get("persona").cloned().unwrap_or(Value::Null)
                } else {
                    Value::Null
                };
                Ok(json!({
                    "action": "reset",
                    "name": nextName,
                    "persona": defaultPersona,
                }))
            }
            "set" => {
                let text = personaArg
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .context("设置角色人设需要提供 persona 内容")?;
                let (nextName, saved) = commit(Some(text), nameArg.as_deref())?;
                Ok(json!({
                    "action": "set",
                    "name": nextName,
                    "persona": saved,
                }))
            }
            "import" => {
                let rawPath = pathArg
                    .as_deref()
                    .context("导入角色卡需要提供 path 文件路径")?;
                let (cardPath, bytes) = resolveBotInputFile(
                    &home,
                    Some(&selfStoreId),
                    rawPath,
                    botWorkspace.as_deref(),
                    "角色卡",
                    20 * 1024 * 1024,
                    "20MB",
                )
                .map_err(|e| anyhow!("{}", e.message))?;
                let fileName = cardPath
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("card");
                let parsed = parseCharacterCardViaPolicy(&bytes, fileName)
                    .map_err(|e| anyhow!("{}", e.message))?;
                let combined = if let Some(extra) = personaArg.as_deref().filter(|s| !s.trim().is_empty()) {
                    let full = format!("{}\n\n### 补充要求\n{}", parsed.persona, extra.trim());
                    let units: Vec<u16> = full.encode_utf16().take(maxPersonaLength).collect();
                    String::from_utf16_lossy(&units).trim().to_owned()
                } else {
                    parsed.persona.clone()
                };
                let targetName = nameArg.or_else(|| {
                    if renameToCard != Some(false) && !isDefault {
                        parsed.name.clone()
                    } else {
                        None
                    }
                });
                let (nextName, saved) = commit(Some(&combined), targetName.as_deref())?;
                Ok(json!({
                    "action": "import",
                    "format": parsed.format,
                    "name": nextName,
                    "cardName": parsed.name,
                    "persona": saved,
                    "greeting": parsed.greeting,
                }))
            }
            _ => bail!("不支持的 botPersona action：{action}"),
        }
    })
    .await
    .context("更新角色人设失败")?
}

pub(super) async fn execBotAvatar(ctx: &CollabContext, args: &Value) -> Result<Value> {
    ensureStrictKeys(args, &["action", "avatar", "path"])?;
    let action = reqTrimmedString(args, "action", 16)?;
    let avatarArg = optTrimmedString(args, "avatar", 64)?;
    let pathArg = optTrimmedString(args, "path", 1024)?;

    let allBots = listAllBots(ctx).await?;
    let me = findBotInList(&allBots, &ctx.selfFile, &ctx.selfFile)?;
    if action == "get" {
        let mut builtin = vec!["codaAvatar"];
        builtin.extend(botAvatarIds());
        builtin.push("fishMaid");
        let avatarVal = me.get("avatar").and_then(Value::as_str);
        let mode = match avatarVal {
            Some(v) if isCustomBotAvatar(v) => "custom",
            Some(_) => "builtin",
            None => "color",
        };
        return Ok(json!({
            "name": me["name"],
            "mode": mode,
            "avatar": avatarVal,
            "builtinAvatars": builtin,
        }));
    }
    if isGroupBot(&me) {
        bail!("群聊使用成员的头像，不支持直接设置群头像");
    }

    let store = ctx.host.botRegistry().clone();
    let home = ctx.home.clone();
    let selfFile = ctx.selfFile.clone();
    let selfStoreId = ctx.selfStoreId.clone();
    let workspace = me.get("workspace").and_then(Value::as_str).map(str::to_owned);
    tokio::task::spawn_blocking(move || -> Result<Value> {
        match action.as_str() {
            "reset" => {
                let saved = saveBotAvatarValue(&store, &selfFile, BotAvatarMutation::Reset)
                    .map_err(|e| anyhow!("{}", e.message))?;
                Ok(json!({ "action": "reset", "mode": "builtin", "avatar": saved }))
            }
            "set" => {
                match (avatarArg, pathArg) {
                    (None, None) => bail!("设置头像需要提供内置形象 avatar 或图片文件路径 path"),
                    (Some(_), Some(_)) => bail!("设置头像时 avatar 和 path 不能同时提供，请只指定其中一种"),
                    (Some(avatarId), None) => {
                        let saved = saveBotAvatarValue(
                            &store,
                            &selfFile,
                            BotAvatarMutation::Builtin(avatarId),
                        )
                        .map_err(|e| anyhow!("{}", e.message))?;
                        Ok(json!({ "action": "set", "mode": "builtin", "avatar": saved }))
                    }
                    (None, Some(filePath)) => {
                        let (_, bytes) = resolveBotInputFile(
                            &home,
                            Some(&selfStoreId),
                            &filePath,
                            workspace.as_deref(),
                            "头像图片",
                            20 * 1024 * 1024,
                            "20MB",
                        )
                        .map_err(|e| anyhow!("{}", e.message))?;
                        let prepared = prepareCustomBotAvatar(bytes, true)
                            .map_err(|e| anyhow!("{}", e.message))?;
                        let saved = saveBotAvatarValue(
                            &store,
                            &selfFile,
                            BotAvatarMutation::Custom(prepared),
                        )
                        .map_err(|e| anyhow!("{}", e.message))?;
                        Ok(json!({ "action": "set", "mode": "custom", "avatar": saved }))
                    }
                }
            }
            _ => bail!("不支持的 botAvatar action：{action}"),
        }
    })
    .await
    .context("更新头像失败")?
}

pub(super) async fn execBotWorkspace(ctx: &CollabContext, args: &Value) -> Result<Value> {
    ensureStrictKeys(args, &["action", "directory"])?;
    let action = reqTrimmedString(args, "action", 16)?;
    let directoryArg = optTrimmedString(args, "directory", 4096)?;

    let allBots = listAllBots(ctx).await?;
    let me = findBotInList(&allBots, &ctx.selfFile, &ctx.selfFile)?;
    let defaultDir = ctx.home.join(&ctx.selfStoreId).to_string_lossy().into_owned();
    if action == "get" {
        let bound = me.get("workspace").and_then(Value::as_str).map(str::to_owned);
        let exists = match &bound {
            Some(b) => coda_core::path::canonicalizePath(Path::new(b)).is_ok_and(|p| p.is_dir()),
            None => true,
        };
        let activeDirectory = match (&bound, exists) {
            (Some(b), true) => b.clone(),
            _ => defaultDir.clone(),
        };
        let mut out = json!({
            "mode": if bound.is_some() { "bound" } else { "default" },
            "workspace": bound,
            "activeDirectory": activeDirectory,
            "defaultDirectory": defaultDir,
        });
        if bound.is_some() && !exists {
            out["missing"] = json!(true);
        }
        return Ok(out);
    }

    let store = ctx.host.botRegistry().clone();
    let selfFile = ctx.selfFile.clone();
    if action == "reset" {
        tokio::task::spawn_blocking(move || store.saveWorkspace(&selfFile, None))
            .await
            .context("重置工作区失败")?
            .map_err(|e| anyhow!("{}", e.message))?;
        return Ok(json!({
            "action": "reset",
            "mode": "default",
            "workspace": null,
            "activeDirectory": defaultDir,
            "defaultDirectory": defaultDir,
        }));
    }
    if action != "set" {
        bail!("不支持的 botWorkspace action：{action}");
    }
    let dirRaw = directoryArg.context("绑定工作区需要提供文件夹路径 directory")?;
    let home = ctx.home.clone();
    let resolveDir = ctx.resolveDirectory.clone();
    let saved = tokio::task::spawn_blocking(move || -> Result<Option<String>> {
        let expanded = expandTildeDirectory(&dirRaw);
        let normalized = normalizeBotWorkspace(&home, &selfFile, Some(&expanded), |target| {
            resolveDir(target).map_err(|msg| crate::turn::TurnError::bad(&msg))
        })
        .map_err(|e| anyhow!("{}", e.message))?;
        store
            .saveWorkspace(&selfFile, normalized)
            .map_err(|e| anyhow!("{}", e.message))
    })
    .await
    .context("保存工作区绑定失败")??;
    Ok(json!({
        "action": "set",
        "mode": if saved.is_some() { "bound" } else { "default" },
        "workspace": saved,
        "activeDirectory": saved.clone().unwrap_or_else(|| defaultDir.clone()),
        "defaultDirectory": defaultDir,
    }))
}

