use super::crud::{findBotSync, removalRevision};
use super::registry::isValidBotFile;
use crate::{
    memory::{MemoryError, listSessionSkillsFromDisk, migrateSessionSkillsToGlobal},
    routes::{Caller, Control, Fail, invalidField, strictObject, unavailable},
    tools::trimJs,
    turn::TurnError,
};
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

fn memFail(err: MemoryError) -> Fail {
    TurnError {
        status: StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        message: if err.status >= 500 {
            "服务暂时不可用，请稍后再试".into()
        } else {
            err.message
        },
        code: None,
    }
    .into()
}

pub(super) async fn getSessionMemory(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let file = input
        .get("file")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| isValidBotFile(s))
        .ok_or_else(|| invalidField("file"))?
        .to_owned();
    let host = control.desktopHost.clone();
    let memory = control.memory.clone();
    let view = tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let home = host.ensureBotHome()?;
        let (bot, _) = findBotSync(&host, &home, &file)?;
        if bot.get("members").is_some() {
            return Err(TurnError::bad("群聊不支持单会话记忆档案").into());
        }
        let botName = bot["name"].as_str().unwrap_or("对话").to_owned();
        memory
            .readSessionMemoryView(&home, &file, &botName)
            .map_err(memFail)
    })
    .await
    .map_err(|_| unavailable())??;

    if let Some(ref model) = control.model {
        control.memory.spawnIndexMemories(model, caller.allowLocalCustom(), None);
    }
    Ok(view)
}

pub(super) async fn saveSessionMemory(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    strictObject(input, &["file", "content", "revision"])?;
    let file = input
        .get("file")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| isValidBotFile(s))
        .ok_or_else(|| invalidField("file"))?
        .to_owned();
    let content = input
        .get("content")
        .and_then(Value::as_str)
        .filter(|s| s.encode_utf16().count() <= 40_000)
        .ok_or_else(|| invalidField("content"))?
        .to_owned();
    let revision = input
        .get("revision")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| invalidField("revision"))?
        .to_owned();

    let host = control.desktopHost.clone();
    let memory = control.memory.clone();
    let saved = tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let home = host.ensureBotHome()?;
        let (bot, _) = findBotSync(&host, &home, &file)?;
        if bot.get("members").is_some() {
            return Err(TurnError::bad("群聊不支持单会话记忆档案").into());
        }
        let botName = bot["name"].as_str().unwrap_or("对话").to_owned();
        memory
            .saveSessionMemoryDocument(&home, &file, &botName, &content, &revision)
            .map_err(memFail)
    })
    .await
    .map_err(|_| unavailable())??;

    if let Some(ref model) = control.model {
        control.memory.spawnIndexMemories(model, caller.allowLocalCustom(), None);
    }
    Ok(saved)
}

pub(super) async fn copySessionSkillGlobal(
    control: &Control,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    strictObject(input, &["file", "slug"])?;
    let file = input
        .get("file")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| isValidBotFile(s))
        .ok_or_else(|| invalidField("file"))?
        .to_owned();
    let slug = input
        .get("slug")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| !s.is_empty() && s.len() <= 96 && s.chars().all(|c| c.is_ascii_alphanumeric()))
        .ok_or_else(|| invalidField("slug"))?
        .to_owned();
    let host = control.desktopHost.clone();
    let dataDir = control.data.clone();
    let migrated = tokio::task::spawn_blocking(move || -> Result<usize, Fail> {
        let home = host.ensureBotHome()?;
        let mut slugs = HashSet::new();
        slugs.insert(slug);
        migrateSessionSkillsToGlobal(&home, &dataDir, &file, &slugs).map_err(memFail)
    })
    .await
    .map_err(|_| unavailable())??;
    Ok(json!({ "copied": migrated }))
}

pub(super) async fn removePreview(
    control: &Control,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let mut files = Vec::new();
    if let Some(single) = input.get("file").and_then(Value::as_str).map(trimJs)
        && !single.is_empty()
    {
        if !isValidBotFile(single) {
            return Err(invalidField("file"));
        }
        files.push(single.to_owned());
    }
    if let Some(rawList) = input.get("files").and_then(Value::as_str) {
        for part in rawList.split(',').map(trimJs).filter(|s| !s.is_empty()) {
            if !isValidBotFile(part) {
                return Err(invalidField("files"));
            }
            if !files.iter().any(|f| f == part) {
                files.push(part.to_owned());
            }
        }
    }
    if files.is_empty() || files.len() > 100 {
        return Err(invalidField("file"));
    }

    let host = control.desktopHost.clone();
    let memory = control.memory.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let home = host.ensureBotHome()?;
        let bots = host.listBotSummariesSync(&home, false)?;
        let mut nameByFile = HashMap::new();
        let root = coda_core::storage::ScopedFiles::openUnleased(&home)
            .map_err(crate::turnError::turnError)?;
        let mut revisions = Vec::new();
        let mut singles = Vec::new();
        for file in &files {
            let bot = bots
                .iter()
                .find(|b| b["file"] == file.as_str())
                .ok_or_else(|| invalidField("file"))?;
            revisions.push(coda_contracts::ClientBotRevision {
                file: file.clone(),
                revision: removalRevision(&root, file)?,
            });
            if !bot["members"].is_array() {
                singles.push(file.clone());
            }
        }
        let files = singles;
        if files.is_empty() {
            return Ok(json!({"revisions":revisions,"memories":[],"skills":[]}));
        }
        for b in &bots {
            if let Some(f) = b["file"].as_str() {
                let name = b["name"].as_str().unwrap_or("对话").to_owned();
                nameByFile.insert(f.to_owned(), name);
                // 先对齐外部编辑过的记忆档案，确保用户刚手写的 S 级规则也能进入预览。
                if b.get("members").is_none() && files.iter().any(|target| target == f) {
                    let _ = memory.reconcileArchiveFromDisk(
                        &home,
                        Some(f),
                        b["name"].as_str().unwrap_or("对话"),
                    );
                }
            }
        }

        let rawMemories = memory.retainableMemoriesForBots(&files).map_err(memFail)?;
        let memoriesJson: Vec<Value> = rawMemories
            .into_iter()
            .map(|m| {
                let botFile = m.scope.strip_prefix("agent:").unwrap_or("").to_owned();
                let botName = nameByFile.get(&botFile).cloned().unwrap_or_default();
                json!({
                    "id": m.id,
                    "botFile": botFile,
                    "botName": botName,
                    "kind": m.kind,
                    "content": m.content,
                    "why": m.why,
                    "updatedAt": m.updatedAt,
                })
            })
            .collect();

        let mut skillsJson = Vec::new();
        for f in &files {
            if let Ok(skills) = listSessionSkillsFromDisk(&home, f) {
                let botName = nameByFile.get(f).cloned().unwrap_or_default();
                for s in skills {
                    skillsJson.push(json!({
                        "key": format!("{f}:{}", s.slug),
                        "botFile": f,
                        "botName": botName,
                        "slug": s.slug,
                        "name": s.name,
                        "description": s.description,
                    }));
                }
            }
        }

        Ok(json!({
            "revisions": revisions,
            "memories": memoriesJson,
            "skills": skillsJson,
        }))
    })
    .await
    .map_err(|_| unavailable())?
}
