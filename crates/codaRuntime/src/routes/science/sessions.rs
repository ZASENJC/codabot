//! Science 工作区研讨会话列表、创建、重命名、归档、已归档删除与混合历史读取（统一持久化单模型研讨与圆桌轮次）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    mapScienceError, requireAuthorizedWriteLease, requireDirectoryField, resolveAuthorizedDir,
    roundtable::roundRecordToMessage,
};
use crate::{
    routes::{Caller, Control, Fail, invalidField, trimmed, unavailable},
    turn::TurnError,
};
use axum::http::StatusCode;
use coda_core::storage::WriteMode;
use coda_science::{
    error::{ScienceError, ScienceResult},
    roundtable::{RoundtableSession, loadRoundtableSession},
    workspace::{
        ensureWorkspaceDirs, maxJsonReadBytes, nowIsoUtc, readWorkspaceText, removeWorkspaceFile, sha256Bytes,
        validateSlug, writeWorkspaceText,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{collections::HashSet, fs, path::Path};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ScienceSessionSummaryRecord {
    pub sessionId: String,
    pub title: String,
    #[serde(default = "defaultSingleMode")]
    pub mode: String,
    pub updatedAt: String,
    #[serde(default)]
    pub messageCount: usize,
    #[serde(default)]
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archivedAt: Option<String>,
}

fn defaultSingleMode() -> String {
    "single".to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StoredScienceSession {
    // 只用于本次提交的原始文件版本，不写入已有 JSON 格式。
    #[serde(skip)]
    revision: Option<[u8; 32]>,
    pub session: ScienceSessionSummaryRecord,
    #[serde(default)]
    pub messages: Vec<Value>,
}

pub(super) fn validateSessionId(raw: &str) -> Result<String, Fail> {
    let trimmed = raw.trim();
    validateSlug(trimmed, "sessionId").map_err(mapScienceError)?;
    Ok(trimmed.to_owned())
}

const maxSessionTitleUtf16: usize = 80;

pub(super) fn sessionRelPath(sessionId: &str) -> String {
    format!(".coda/sessions/sci-{sessionId}.json")
}

fn roundtableSessionRelPath(sessionId: &str) -> String {
    format!(".coda/sessions/rt-{sessionId}.json")
}

fn normalizeSessionTitle(raw: &str) -> Option<String> {
    let trimmedOuter = raw.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'));
    if trimmedOuter.is_empty() {
        return None;
    }
    let mut normalized = String::with_capacity(trimmedOuter.len());
    let mut prevSpace = false;
    for ch in trimmedOuter.chars() {
        if matches!(ch, '\r' | '\n' | '\t') {
            if !prevSpace {
                normalized.push(' ');
                prevSpace = true;
            }
            continue;
        }
        if ch.is_control() {
            return None;
        }
        prevSpace = ch == ' ';
        normalized.push(ch);
    }
    let finalTitle = normalized.trim();
    if finalTitle.is_empty() || finalTitle.encode_utf16().count() > maxSessionTitleUtf16 {
        return None;
    }
    Some(finalTitle.to_owned())
}

pub(super) fn loadStoredSession(
    dir: &Path,
    sessionId: &str,
) -> ScienceResult<StoredScienceSession> {
    let rel = sessionRelPath(sessionId);
    match readWorkspaceText(dir, &rel, maxJsonReadBytes) {
        Ok(raw) => {
            let mut stored: StoredScienceSession = serde_json::from_str(&raw)?;
            if stored.session.sessionId != sessionId {
                return Err(ScienceError::bad("研讨会话标识与文件不匹配"));
            }
            stored.revision = Some(sha256Bytes(raw.as_bytes()));
            Ok(stored)
        }
        // 旧文件也必须明确不存在，才能允许调用方创建空会话。
        Err(err) if err.code == "NOT_FOUND" => {
            loadRoundtableSession(dir, sessionId).map(convertLegacyRoundtableSession)
        }
        Err(err) => Err(err),
    }
}

fn writeStoredSession(
    dir: &Path,
    lease: Option<&str>,
    stored: &StoredScienceSession,
) -> ScienceResult<()> {
    ensureWorkspaceDirs(dir, lease, &[".coda/sessions"])?;
    let rel = sessionRelPath(&stored.session.sessionId);
    let text = serde_json::to_string(stored)?;
    if text.len() > maxJsonReadBytes {
        return Err(ScienceError::tooLarge("研讨会话已达容量上限，请新建会话"));
    }
    let mode = if stored.revision.is_some() {
        WriteMode::Atomic
    } else {
        WriteMode::Exclusive
    };
    writeWorkspaceText(dir, lease, &rel, &text, mode, stored.revision.as_ref())
}

fn saveStoredSession(
    dir: &Path,
    lease: Option<&str>,
    stored: &mut StoredScienceSession,
) -> ScienceResult<()> {
    stored.session.messageCount = stored.messages.len();
    stored.session.updatedAt = nowIsoUtc();
    stored.session.archived = false;
    stored.session.archivedAt = None;
    writeStoredSession(dir, lease, stored)
}

/// 后台回合只提交新消息。文件已变化时仅允许在历史前缀完整保留的会话上接续一次。
pub(super) fn appendTurn(
    dir: &Path,
    lease: Option<&str>,
    mut stored: StoredScienceSession,
    messages: [Value; 2],
) -> ScienceResult<()> {
    let offset = stored.messages.len();
    stored.messages.extend(messages);
    match saveStoredSession(dir, lease, &mut stored) {
        Err(err) if matches!(err.code, "ESTALE" | "EEXIST") => (),
        result => return result,
    }

    let mut current = loadStoredSession(dir, &stored.session.sessionId)?;
    if current.revision.is_none()
        || current.session.archived
        || !current.messages.starts_with(&stored.messages[..offset])
    {
        return Err(ScienceError::conflict(
            "ESTALE",
            "研讨会话已更改，请刷新后核对本轮记录",
        ));
    }
    let additions = &stored.messages[offset..];
    if !mergePublishedRound(
        &mut current.messages[offset..],
        &additions[0],
        &additions[1],
    )? {
        current.messages.extend(stored.messages.drain(offset..));
    }
    saveStoredSession(dir, lease, &mut current)
}

/// 核心圆桌文件可能先于统一历史落盘。若另一写者已经迁移了本轮，只补齐界面引用。
fn mergePublishedRound(rows: &mut [Value], user: &Value, reply: &Value) -> ScienceResult<bool> {
    let Some(id) = reply["roundtable"]["roundId"]
        .as_str()
        .filter(|s| !s.is_empty())
    else {
        return Ok(false);
    };
    let Some(index) = rows
        .iter()
        .position(|row| row["roundtable"]["roundId"] == id)
    else {
        return Ok(false);
    };
    let (prior, rest) = rows.split_at_mut(index);
    let prompt = prior
        .last_mut()
        .filter(|row| row["role"] == "user")
        .ok_or_else(|| ScienceError::conflict("ESTALE", "已保存的圆桌轮次缺少对应提问"))?;
    // 旧投影的正文可能包含圆桌内部拼接的上下文，使用用户实际提交的提问。
    if prompt["id"] == format!("u-{id}") {
        prompt["content"] = user["content"].clone();
    }
    for (saved, incoming) in [(prompt, user), (&mut rest[0], reply)] {
        for field in ["quotes", "pinnedRefs"] {
            if saved[field].is_null() && !incoming[field].is_null() {
                saved[field] = incoming[field].clone();
            }
        }
    }
    Ok(true)
}

fn followUpEntries<'a>(
    stored: &'a mut StoredScienceSession,
    roundId: &str,
) -> ScienceResult<&'a mut Vec<Value>> {
    let round = stored
        .messages
        .iter_mut()
        .rev()
        .filter_map(|msg| msg.get_mut("roundtable").and_then(Value::as_object_mut))
        .find(|round| round.get("roundId").and_then(Value::as_str) == Some(roundId))
        .ok_or_else(|| ScienceError::notFound("目标圆桌轮次不存在"))?;
    round
        .entry("followUps")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| ScienceError::bad("圆桌追问记录格式无效"))
}

/// 先确认可接续的轮次，保留生成开始时的版本。此时不恢复归档，也不写文件。
pub(super) fn loadFollowUpSession(
    dir: &Path,
    sessionId: &str,
    roundId: &str,
) -> ScienceResult<StoredScienceSession> {
    let mut stored = loadStoredSession(dir, sessionId)?;
    followUpEntries(&mut stored, roundId)?;
    Ok(stored)
}

pub(super) fn saveFollowUp(
    dir: &Path,
    lease: Option<&str>,
    mut stored: StoredScienceSession,
    roundId: &str,
    followUp: Value,
) -> ScienceResult<()> {
    let save = |session: &mut StoredScienceSession| {
        let entries = followUpEntries(session, roundId)?;
        if let Some(item) = entries.iter_mut().find(|item| item["id"] == followUp["id"]) {
            item.clone_from(&followUp);
        } else {
            entries.push(followUp.clone());
        }
        saveStoredSession(dir, lease, session)
    };

    // 与新回合一致，原本已归档的会话随回复一次写回并恢复。生成期间的新归档不能被覆盖。
    if stored.revision.is_some() {
        match save(&mut stored) {
            Err(err) if err.code == "ESTALE" => (),
            result => return result,
        }
    }

    // 只有旧圆桌时，核心层已先记下本条追问。重新投影后按 ID 补齐引用，保留同时追加的记录。
    let mut current = loadStoredSession(dir, &stored.session.sessionId)?;
    if current.session.archived || (stored.revision.is_some() && current.revision.is_none()) {
        return Err(ScienceError::conflict("ESTALE", "研讨会话已更改，请刷新后核对本轮记录"));
    }
    save(&mut current)
}

/// 流已开始，保存失败须通过原有错误事件返回，不能再发送成功终态。
pub(super) async fn persist(
    write: impl FnOnce() -> ScienceResult<()> + Send + 'static,
) -> Result<(), Value> {
    let message = match tokio::task::spawn_blocking(write).await {
        Ok(Ok(())) => return Ok(()),
        Ok(Err(err)) if err.status == 413 => "研讨会话已达容量上限，本轮未保存，请新建会话",
        Ok(Err(err)) if err.code == "ESTALE" => "研讨会话已更改，本轮未保存，请刷新后核对记录",
        _ => "本轮研讨未能保存，请检查工作区占用及磁盘状态",
    };
    Err(json!({"type": "error", "code": "SESSION_SAVE_FAILED", "message": message}))
}

pub(super) fn loadOrCreateStoredSession(
    dir: &Path,
    sessionId: &str,
    defaultTitle: &str,
    defaultMode: &str,
) -> ScienceResult<StoredScienceSession> {
    match loadStoredSession(dir, sessionId) {
        Ok(sess) => Ok(sess),
        Err(err) if err.code == "NOT_FOUND" => {
            let now = nowIsoUtc();
            let title = if defaultTitle.trim().is_empty() {
                "科研研讨".to_owned()
            } else {
                defaultTitle.trim().chars().take(48).collect()
            };
            Ok(StoredScienceSession {
                revision: None,
                session: ScienceSessionSummaryRecord {
                    sessionId: sessionId.to_owned(),
                    title,
                    mode: defaultMode.to_owned(),
                    updatedAt: now,
                    messageCount: 0,
                    archived: false,
                    archivedAt: None,
                },
                messages: Vec::new(),
            })
        }
        Err(err) => Err(err),
    }
}

fn convertLegacyRoundtableSession(rt: RoundtableSession) -> StoredScienceSession {
    let mut messages = Vec::new();
    for r in rt.rounds {
        let userId = format!("u-{}", r.roundId);
        messages.push(json!({
            "id": userId,
            "role": "user",
            "content": r.prompt,
            "createdAt": r.createdAt,
        }));
        messages.push(roundRecordToMessage(&r, &r.seats, &[]));
    }
    let title = messages
        .first()
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .map(|s| s.chars().take(48).collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "圆桌研讨".to_owned());
    let messageCount = messages.len();
    StoredScienceSession {
        revision: None,
        session: ScienceSessionSummaryRecord {
            sessionId: rt.sessionId,
            title,
            mode: "roundtable".to_owned(),
            updatedAt: rt.updatedAt,
            messageCount,
            archived: false,
            archivedAt: None,
        },
        messages,
    }
}

pub(super) async fn list(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let sessDir = dir.join(".coda").join("sessions");
        let mut sessions = Vec::new();
        let mut seenIds = HashSet::new();
        if let Ok(rd) = fs::read_dir(&sessDir) {
            let mut files = Vec::new();
            for entry in rd.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    files.push(name.to_owned());
                }
            }
            for name in &files {
                if let Some(id) = name.strip_prefix("sci-").and_then(|s| s.strip_suffix(".json"))
                    && validateSlug(id, "sessionId").is_ok()
                    && let Ok(stored) = loadStoredSession(&dir, id)
                {
                    seenIds.insert(id.to_owned());
                    sessions.push(stored.session);
                }
            }
            for name in &files {
                if let Some(id) = name.strip_prefix("rt-").and_then(|s| s.strip_suffix(".json"))
                    && !seenIds.contains(id)
                    && validateSlug(id, "sessionId").is_ok()
                    && let Ok(rt) = loadRoundtableSession(&dir, id)
                {
                    sessions.push(convertLegacyRoundtableSession(rt).session);
                }
            }
        }
        sessions.sort_by(|a, b| b.updatedAt.cmp(&a.updatedAt));
        Ok(serde_json::to_value(sessions).unwrap_or_else(|_| json!([])))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn create(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    let mode = match input.get("mode").and_then(Value::as_str) {
        None => "single".to_owned(),
        Some("single") => "single".to_owned(),
        Some("roundtable") => "roundtable".to_owned(),
        Some(_) => return Err(invalidField("mode")),
    };
    let title = match input.get("title") {
        None | Some(Value::Null) => {
            if mode == "roundtable" {
                "新圆桌研讨".to_owned()
            } else {
                "新科研研讨".to_owned()
            }
        }
        Some(Value::String(raw)) if raw.trim().is_empty() => {
            if mode == "roundtable" {
                "新圆桌研讨".to_owned()
            } else {
                "新科研研讨".to_owned()
            }
        }
        Some(Value::String(raw)) => {
            normalizeSessionTitle(raw).ok_or_else(|| invalidField("title"))?
        }
        Some(_) => return Err(invalidField("title")),
    };

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let sessionId = Uuid::new_v4().to_string();
        let now = nowIsoUtc();
        let mut stored = StoredScienceSession {
            revision: None,
            session: ScienceSessionSummaryRecord {
                sessionId,
                title,
                mode,
                updatedAt: now,
                messageCount: 0,
                archived: false,
                archivedAt: None,
            },
            messages: Vec::new(),
        };
        saveStoredSession(&dir, leaseOwned.as_deref(), &mut stored).map_err(mapScienceError)?;
        Ok(serde_json::to_value(stored.session).unwrap_or_else(|_| json!({})))
    })
    .await
    .map_err(|_| unavailable())?
}

/// 正文和思考各自用两个换行拼接，工具按出现顺序单独保存。只在返回历史时还原交错块。
fn expandParts(message: &Value, mut layout: Vec<Value>) -> Option<Vec<Value>> {
    let mut text = message.get("content")?.as_str()?;
    let mut thinking = message.get("thinking").and_then(Value::as_str).unwrap_or_default();
    let mut tools = message.get("tools").and_then(Value::as_array).into_iter().flatten();
    for part in &mut layout {
        let obj = part.as_object_mut()?;
        let remaining = match obj.get("type")?.as_str()? {
            "text" => &mut text,
            "thinking" => &mut thinking,
            "tool" => {
                obj.insert("tool".into(), tools.next()?.clone());
                continue;
            }
            _ => return None,
        };
        let len = usize::try_from(obj.remove("byteLength")?.as_u64()?).ok()?;
        let (content, rest) = remaining.split_at_checked(len)?;
        obj.insert("content".into(), Value::String(content.to_owned()));
        *remaining = if rest.is_empty() { rest } else { rest.strip_prefix("\n\n")? };
    }
    (text.is_empty() && thinking.is_empty() && tools.next().is_none()).then_some(layout)
}

pub(super) async fn history(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let sessionIdRaw = trimmed(input, "sessionId", 1, 96)?;
    let sessionId = validateSessionId(sessionIdRaw)?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let mut stored = loadStoredSession(&dir, &sessionId).map_err(mapScienceError)?;
        for message in &mut stored.messages {
            if let Some(Value::Array(layout)) = message.as_object_mut().and_then(|obj| obj.remove("partLayout"))
                && let Some(parts) = expandParts(message, layout)
            {
                message["parts"] = Value::Array(parts);
            }
        }
        Ok(serde_json::to_value(stored).unwrap_or_else(|_| json!({})))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn archive(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let sessionIdRaw = trimmed(input, "sessionId", 1, 96)?;
    let sessionId = validateSessionId(sessionIdRaw)?;
    let archived = input
        .get("archived")
        .and_then(Value::as_bool)
        .ok_or_else(|| invalidField("archived"))?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;
    if archived && control.scienceRuns.isSessionActive(&dir, &sessionId) {
        return Err(TurnError::new(
            StatusCode::CONFLICT,
            "当前研讨会话正在生成中，请等待结束后再归档",
        )
        .into());
    }

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let mut stored = loadStoredSession(&dir, &sessionId).map_err(mapScienceError)?;
        stored.session.archived = archived;
        stored.session.archivedAt = archived.then(nowIsoUtc);
        stored.session.messageCount = stored.messages.len();
        writeStoredSession(&dir, leaseOwned.as_deref(), &stored).map_err(mapScienceError)?;
        Ok(serde_json::to_value(stored.session).unwrap_or_else(|_| json!({})))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn rename(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let sessionIdRaw = trimmed(input, "sessionId", 1, 96)?;
    let sessionId = validateSessionId(sessionIdRaw)?;
    let rawTitle = input
        .get("title")
        .and_then(Value::as_str)
        .ok_or_else(|| invalidField("title"))?;
    let title = normalizeSessionTitle(rawTitle).ok_or_else(|| invalidField("title"))?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;
    if control.scienceRuns.isSessionActive(&dir, &sessionId) {
        return Err(TurnError::new(
            StatusCode::CONFLICT,
            "当前研讨会话正在生成中，请等待结束后再重命名",
        )
        .into());
    }

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let mut stored = loadStoredSession(&dir, &sessionId).map_err(mapScienceError)?;
        stored.session.title = title;
        stored.session.messageCount = stored.messages.len();
        writeStoredSession(&dir, leaseOwned.as_deref(), &stored).map_err(mapScienceError)?;
        Ok(serde_json::to_value(stored.session).unwrap_or_else(|_| json!({})))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn delete(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let sessionIdRaw = trimmed(input, "sessionId", 1, 96)?;
    let sessionId = validateSessionId(sessionIdRaw)?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;
    if control.scienceRuns.isSessionActive(&dir, &sessionId) {
        return Err(TurnError::new(
            StatusCode::CONFLICT,
            "当前研讨会话正在生成中，无法删除",
        )
        .into());
    }

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let stored = loadStoredSession(&dir, &sessionId).map_err(mapScienceError)?;
        if !stored.session.archived {
            return Err(TurnError::new(
                StatusCode::CONFLICT,
                "仅允许删除已归档的研讨会话，请先归档后再删除",
            )
            .into());
        }
        // 先清理遗留/伴生圆桌文件再删统一会话文件，避免部分失败时会话以未归档态重新浮现。
        let rtRel = roundtableSessionRelPath(&sessionId);
        let sciRel = sessionRelPath(&sessionId);
        removeWorkspaceFile(&dir, leaseOwned.as_deref(), &rtRel).map_err(mapScienceError)?;
        removeWorkspaceFile(&dir, leaseOwned.as_deref(), &sciRel).map_err(mapScienceError)?;
        Ok(json!({ "deleted": true, "sessionId": sessionId }))
    })
    .await
    .map_err(|_| unavailable())?
}
