//! 知识卡与文稿防覆盖读写 + 溯源知识卡沉淀路由。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    mapScienceError, parseMarkdownItemFromEntry, requireAuthorizedWriteLease,
    requireDirectoryField, resolveAuthorizedDir, syncIndexBestEffort,
};
use crate::{
    routes::{Caller, Control, Fail, invalidField, text, trimmed, unavailable},
    turn::TurnError,
};
use axum::http::StatusCode;
use coda_core::storage::WriteMode;
use coda_science::{
    roundtable::{SaveKnowledgeCardRequest, saveKnowledgeCard},
    workspace::{
        WorkspaceItemEntry, nowIsoUtc, readWorkspaceText, resolveSafeWorkspacePath, sha256Hex,
        splitFrontmatter, validateRelativeSegments, writeWorkspaceText,
    },
};
use serde_json::{Map, Value, json};
use std::{fs, path::Path};

const maxMarkdownBytes: usize = 8 * 1024 * 1024;

fn validateKnowledgeOrManuscriptPath(relPath: &str) -> Result<&'static str, Fail> {
    let trimmed = relPath.trim();
    let parts = validateRelativeSegments(trimmed).map_err(mapScienceError)?;
    let kind = match parts.first().map(String::as_str) {
        Some("knowledge") => "knowledge",
        Some("manuscript") => "manuscript",
        _ => {
            return Err(TurnError::bad("仅支持读写 knowledge/ 或 manuscript/ 目录下的文档").into());
        }
    };
    let file = parts.last().map(String::as_str).unwrap_or("");
    if !file.ends_with(".md") && !(kind == "manuscript" && file.ends_with(".tex")) {
        return Err(TurnError::bad("文档仅支持 .md 或 manuscript/*.tex 格式").into());
    }
    Ok(kind)
}

pub(super) async fn read(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let relPath = trimmed(input, "path", 1, 512)?;
    let _kind = validateKnowledgeOrManuscriptPath(relPath)?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let relOwned = relPath.to_owned();

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let content =
            readWorkspaceText(&dir, &relOwned, maxMarkdownBytes).map_err(mapScienceError)?;
        let revision = sha256Hex(content.as_bytes());
        Ok(json!({
            "path": relOwned,
            "content": content,
            "revision": revision,
        }))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn save(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let relPath = trimmed(input, "path", 1, 512)?;
    let _kind = validateKnowledgeOrManuscriptPath(relPath)?;
    let content = text(input, "content", 0, 2_000_000)?.to_owned();
    let expectedRevision = input
        .get("expectedRevision")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(control, caller, &dir, lease)?;

    let relOwned = relPath.to_owned();
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let existingHash = match readWorkspaceText(&dir, &relOwned, maxMarkdownBytes) {
            Ok(existing) => Some(sha256Hex(existing.as_bytes())),
            Err(err) if err.code == "NOT_FOUND" => None,
            Err(err) => return Err(mapScienceError(err)),
        };

        if let Some(expected) = expectedRevision.as_deref() {
            match existingHash.as_deref() {
                Some(actual) if actual == expected => {}
                Some(_) => {
                    return Err(TurnError {
                        status: StatusCode::CONFLICT,
                        message: "文档已被其他操作更新，请刷新后再保存".into(),
                        code: Some("REVISION_CONFLICT".into()),
                    }
                    .into());
                }
                None => {
                    return Err(TurnError {
                        status: StatusCode::CONFLICT,
                        message: "文档尚不存在或已被删除，无法按旧修订号保存".into(),
                        code: Some("REVISION_CONFLICT".into()),
                    }
                    .into());
                }
            }
        }

        let expectedArr: Option<[u8; 32]> = expectedRevision.as_deref().and_then(decodeSha256Hex);
        writeWorkspaceText(
            &dir,
            leaseOwned.as_deref(),
            &relOwned,
            &content,
            WriteMode::Atomic,
            expectedArr.as_ref(),
        )
        .map_err(mapScienceError)?;
        syncIndexBestEffort(&dir);
        let revision = sha256Hex(content.as_bytes());
        Ok(json!({
            "path": relOwned,
            "revision": revision,
        }))
    })
    .await
    .map_err(|_| unavailable())?
}

fn decodeSha256Hex(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    let (pairs, _) = hex.as_bytes().as_chunks::<2>();
    for (idx, chunk) in pairs.iter().enumerate() {
        let s = std::str::from_utf8(chunk).ok()?;
        out[idx] = u8::from_str_radix(s, 16).ok()?;
    }
    Some(out)
}

pub(super) async fn saveCard(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let title = trimmed(input, "title", 1, 300)?.to_owned();
    let slug = input
        .get("slug")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let content = input
        .get("content")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let sessionId = input
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let entryId = input
        .get("entryId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let paperSlugs: Vec<String> = input
        .get("paperSlugs")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let seatsOpt = input
        .get("seats")
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())
        .cloned();
    let voteSummaryOpt = input
        .get("voteSummary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    if content.as_deref().is_none_or(|c| c.trim().is_empty()) && sessionId.is_none() {
        return Err(invalidField("content"));
    }

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(control, caller, &dir, lease)?;

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let saved = saveKnowledgeCard(
            &dir,
            leaseOwned.as_deref(),
            SaveKnowledgeCardRequest {
                title: title.clone(),
                cardSlug: slug,
                content,
                sourceSessionId: sessionId,
                sourceEntryId: entryId,
                citedPapers: paperSlugs,
            },
        )
        .map_err(mapScienceError)?;

        if seatsOpt.is_some() || voteSummaryOpt.is_some() {
            enrichCardFrontmatter(
                &dir,
                leaseOwned.as_deref(),
                &saved.relPath,
                seatsOpt,
                voteSummaryOpt,
            )?;
            syncIndexBestEffort(&dir);
        }

        let item = buildMarkdownItemSnapshot(&dir, &saved.relPath, &title);
        Ok(json!({
            "item": item,
            "path": saved.relPath,
        }))
    })
    .await
    .map_err(|_| unavailable())?
}

fn enrichCardFrontmatter(
    dir: &Path,
    lease: Option<&str>,
    relPath: &str,
    seats: Option<Vec<Value>>,
    voteSummary: Option<String>,
) -> Result<(), Fail> {
    let raw = readWorkspaceText(dir, relPath, maxMarkdownBytes).map_err(mapScienceError)?;
    let (Some(fmStr), body) = splitFrontmatter(&raw) else {
        return Ok(());
    };
    let mut fm: Value = serde_yaml_ng::from_str(fmStr).unwrap_or_else(|_| json!({}));
    if let Some(obj) = fm.as_object_mut() {
        if let Some(s) = seats {
            obj.insert("seats".into(), Value::Array(s));
        }
        if let Some(vs) = voteSummary {
            obj.insert("voteSummary".into(), Value::String(vs));
        }
    }
    let yamlStr = serde_yaml_ng::to_string(&fm).unwrap_or_default();
    let yamlBody = yamlStr.trim_start_matches("---\n").trim_end();
    let next = format!("---\n{yamlBody}\n---\n\n{}", body.trim_start());
    writeWorkspaceText(dir, lease, relPath, &next, WriteMode::Atomic, None)
        .map_err(mapScienceError)
}

fn buildMarkdownItemSnapshot(dir: &Path, relPath: &str, title: &str) -> Value {
    let full = resolveSafeWorkspacePath(dir, relPath, false).ok();
    let meta = full.and_then(|p| fs::metadata(p).ok());
    let sizeBytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let modifiedAt = nowIsoUtc();
    let name = Path::new(relPath)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("card.md")
        .to_owned();
    let entry = WorkspaceItemEntry {
        name,
        relPath: relPath.to_owned(),
        title: Some(title.to_owned()),
        sizeBytes,
        modifiedAt,
    };
    parseMarkdownItemFromEntry(dir, "knowledge", &entry)
}
