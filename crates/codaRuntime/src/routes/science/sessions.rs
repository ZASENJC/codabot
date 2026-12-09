//! Science 工作区研讨会话列表、创建、重命名、归档、已归档删除与混合历史读取（统一持久化单模型研讨与圆桌轮次）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    mapScienceError, requireAuthorizedWriteLease, requireDirectoryField, resolveAuthorizedDir,
    roundtable::parseModeratorSections,
};
use crate::{
    routes::{Caller, Control, Fail, invalidField, trimmed, unavailable},
    turn::TurnError,
};
use axum::http::StatusCode;
use coda_core::storage::WriteMode;
use coda_science::{
    error::ScienceResult,
    roundtable::{RoundtableSession, VoteStance, loadRoundtableSession},
    workspace::{
        ensureWorkspaceDirs, maxJsonReadBytes, nowIsoUtc, readWorkspaceText, removeWorkspaceFile,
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
        Ok(raw) => Ok(serde_json::from_str(&raw)?),
        Err(err) if err.code == "NOT_FOUND" => {
            if let Ok(rt) = loadRoundtableSession(dir, sessionId) {
                return Ok(convertLegacyRoundtableSession(rt));
            }
            Err(err)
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
    let text = serde_json::to_string_pretty(stored)?;
    writeWorkspaceText(dir, lease, &rel, &text, WriteMode::Atomic, None)
}

pub(super) fn saveStoredSession(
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
        let seats: Vec<Value> = r
            .seats
            .iter()
            .map(|s| {
                let blind = r.blindOutputs.iter().find(|b| b.seatId == s.seatId);
                let critique = r.critiqueOutputs.iter().find(|c| c.seatId == s.seatId);
                let primaryVote = critique.and_then(|c| {
                    c.votes
                        .iter()
                        .max_by_key(|v| match v.stance {
                            VoteStance::Oppose => 3,
                            VoteStance::Reserve => 2,
                            VoteStance::Approve => 1,
                        })
                });
                let voteStr = primaryVote.map(|v| match v.stance {
                    VoteStance::Approve => "approve",
                    VoteStance::Reserve => "reserve",
                    VoteStance::Oppose => "reject",
                });
                let reason = critique.and_then(|c| {
                    let parts: Vec<String> = c
                        .votes
                        .iter()
                        .filter(|v| !v.reason.is_empty())
                        .map(|v| format!("{}：{}", v.targetAlias, v.reason))
                        .collect();
                    (!parts.is_empty()).then(|| parts.join("；"))
                });
                let targets = critique.and_then(|c| {
                    let aliases: Vec<&str> = c.votes.iter().map(|v| v.targetAlias.as_str()).collect();
                    (!aliases.is_empty()).then(|| aliases.join("、"))
                });
                json!({
                    "seatId": s.seatId,
                    "roleName": s.label,
                    "modelId": s.modelId,
                    "thinkingLevel": s.thinkingLevel,
                    "status": "done",
                    "thinking": blind.and_then(|b| b.thinking.clone()).unwrap_or_default(),
                    "thinkingCollapsed": true,
                    "content": blind.map(|b| b.content.clone()).unwrap_or_default(),
                    "reviewTargetLabel": targets,
                    "reviewThinking": critique.and_then(|c| c.thinking.clone()),
                    "reviewContent": critique.map(|c| c.content.clone()),
                    "vote": voteStr,
                    "voteReason": reason,
                })
            })
            .collect();
        let steers: Vec<Value> = r
            .steerings
            .iter()
            .map(|st| {
                json!({
                    "id": st.id,
                    "content": st.content,
                    "targetSeatId": st.targetSeatId,
                    "createdAt": st.createdAt,
                })
            })
            .collect();
        let followUps: Vec<Value> = r
            .followUps
            .iter()
            .map(|fu| {
                json!({
                    "id": fu.entryId,
                    "prompt": fu.userPrompt,
                    "targetSeatId": fu.seatId,
                    "targetSeatName": fu.label,
                    "modelId": fu.modelId,
                    "thinkingLevel": fu.thinkingLevel,
                    "status": if fu.error.is_some() { "error" } else { "done" },
                    "error": fu.error,
                    "thinking": fu.thinking.clone().unwrap_or_default(),
                    "thinkingCollapsed": true,
                    "content": fu.content,
                    "createdAt": fu.createdAt,
                })
            })
            .collect();
        let sec = parseModeratorSections(&r.synthesis);
        messages.push(json!({
            "id": format!("rt-{}", r.roundId),
            "entryId": r.synthesisEntryId,
            "role": "roundtable",
            "content": r.synthesis,
            "roundtable": {
                "roundId": r.roundId,
                "entryId": r.synthesisEntryId,
                "status": "done",
                "enablePeerReview": r.enablePeerReview,
                "seats": seats,
                "moderator": {
                    "modelId": r.moderator.modelId,
                    "thinkingLevel": r.moderator.thinkingLevel,
                    "status": "done",
                    "thinking": r.synthesisThinking.unwrap_or_default(),
                    "thinkingCollapsed": true,
                    "content": r.synthesis,
                    "consensus": sec.consensus,
                    "divergences": sec.divergences,
                    "openQuestions": sec.openQuestions,
                },
                "steers": steers,
                "followUps": followUps,
            },
            "createdAt": r.completedAt,
        }));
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
        let stored = loadStoredSession(&dir, &sessionId).map_err(mapScienceError)?;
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
