//! 知识卡与文稿防覆盖读写 + 溯源知识卡沉淀路由。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    manuscript::{editModeStr, extractManuscriptForView, maxManuscriptTextBytes, requireContentText},
    mapScienceError, parseMarkdownItemFromEntry, requireAuthorizedWriteLease,
    requireDirectoryField, resolveAuthorizedDir, syncIndexBestEffort,
};
use crate::{
    routes::{Caller, Control, Fail, invalidField, trimmed, unavailable},
    turn::TurnError,
};
use axum::http::StatusCode;
use coda_core::storage::WriteMode;
use coda_science::{
    manuscriptFormat::{
        ManuscriptEditMode, decodeTextWithGbFallback, ensureOriginalBackup, hasOriginalBackup,
        inspectNativeRoundtripBlockers, maxManuscriptBinaryBytes, saveNativeManuscriptBytes,
    },
    roundtable::{SaveKnowledgeCardRequest, saveKnowledgeCard},
    workspace::{
        WorkspaceItemEntry, decodeSha256Hex, isDirectTextManuscriptExtension,
        isDirectlyEditableManuscriptExtension, isNativeRichManuscriptExtension,
        isSupportedManuscriptExtension, nowIsoUtc, readWorkspaceBytes, readWorkspaceText,
        resolveSafeWorkspacePath, sanitizeSlug, sha256Hex, splitFrontmatter,
        validateRelativeSegments, writeWorkspaceBytes, writeWorkspaceText,
    },
};
use serde_json::{Map, Value, json};
use std::{fs, path::Path};

const maxMarkdownBytes: usize = maxManuscriptTextBytes;

fn validateKnowledgeOrManuscriptPath(
    relPath: &str,
    allowConvertibleRead: bool,
) -> Result<(&'static str, String, String, bool), Fail> {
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
    let ext = Path::new(file)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    if kind == "knowledge" {
        if !matches!(ext.as_str(), "md" | "markdown") {
            return Err(TurnError::bad("知识卡仅支持 .md 格式").into());
        }
        return Ok((kind, file.to_owned(), ext, true));
    }

    let isDirectText = isDirectTextManuscriptExtension(&ext);
    let isDirectlyEditable = isDirectlyEditableManuscriptExtension(&ext);
    let allowed = isDirectlyEditable
        || (allowConvertibleRead && isSupportedManuscriptExtension(&ext));
    if !allowed {
        return Err(TurnError::bad(if allowConvertibleRead {
            "暂不支持该文稿文件格式"
        } else {
            "该文稿格式为只读原件，请先转为可编辑 .md 或 .docx"
        })
        .into());
    }
    Ok((kind, file.to_owned(), ext, isDirectText))
}

/// 转换副本的落点：`manuscript/<slug>.<ext>`，已存在则依次加序号。
pub(super) fn nextManuscriptCandidate(dir: &Path, fileName: &str, targetExt: &str) -> String {
    let rawStem = Path::new(fileName)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("manuscript");
    let targetSlug = sanitizeSlug(rawStem, "manuscript", 56);
    let mut candidate = format!("manuscript/{targetSlug}.{targetExt}");
    for idx in 2..=99usize {
        if !dir.join(&candidate).exists() {
            break;
        }
        candidate = format!("manuscript/{targetSlug}-{idx}.{targetExt}");
    }
    candidate
}

pub(super) async fn read(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let relPath = trimmed(input, "path", 1, 512)?;
    let (kind, fileName, ext, isDirectText) = validateKnowledgeOrManuscriptPath(relPath, true)?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let relOwned = relPath.to_owned();

    let rawBytes = tokio::task::spawn_blocking({
        let dir = dir.clone();
        let relOwned = relOwned.clone();
        move || {
            let limit = if isDirectText {
                maxMarkdownBytes
            } else {
                maxManuscriptBinaryBytes
            };
            readWorkspaceBytes(&dir, &relOwned, limit).map_err(mapScienceError)
        }
    })
    .await
    .map_err(|_| unavailable())??;

    let nextCandidatePath = |targetExt: &str| nextManuscriptCandidate(&dir, &fileName, targetExt);

    let revision = sha256Hex(&rawBytes);
    if isDirectText || kind == "knowledge" {
        let content = decodeTextWithGbFallback(&rawBytes).map_err(mapScienceError)?;
        let editableTargetPath = if kind == "manuscript" && !matches!(ext.as_str(), "md" | "markdown" | "mdx") {
            Some(nextCandidatePath("md"))
        } else {
            None
        };
        return Ok(json!({
            "path": relOwned,
            "content": content,
            "revision": revision,
            "sourceFormat": ext,
            "readOnlyOriginal": false,
            "nativeRich": false,
            "editMode": "text",
            "hasBackup": false,
            "editableTargetPath": editableTargetPath,
        }));
    }

    let lossyBlockers: Vec<&'static str> = if !isDirectText && kind == "manuscript" {
        inspectNativeRoundtripBlockers(&rawBytes, &ext).map_err(mapScienceError)?
    } else {
        Vec::new()
    };
    let (content, mode) = extractManuscriptForView(&fileName, rawBytes, &ext).await?;
    let hasBackup = hasOriginalBackup(&dir, &relOwned);
    let editableTargetPath = if matches!(mode, ManuscriptEditMode::ReadOnly | ManuscriptEditMode::Ole2Upgrade) {
        Some(nextCandidatePath("md"))
    } else {
        None
    };
    let upgradeTargetPath = if matches!(mode, ManuscriptEditMode::ReadOnly | ManuscriptEditMode::Ole2Upgrade) {
        Some(nextCandidatePath("docx"))
    } else {
        None
    };
    Ok(json!({
        "path": relOwned,
        "content": content,
        "revision": revision,
        "sourceFormat": ext,
        "readOnlyOriginal": matches!(mode, ManuscriptEditMode::ReadOnly | ManuscriptEditMode::Ole2Upgrade),
        "nativeRich": isNativeRichManuscriptExtension(&ext),
        "editMode": editModeStr(mode),
        "hasBackup": hasBackup,
        "lossyBlockers": lossyBlockers,
        "editableTargetPath": editableTargetPath,
        "upgradeTargetPath": upgradeTargetPath,
    }))
}

pub(super) async fn save(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let relPath = trimmed(input, "path", 1, 512)?;
    let (kind, fileName, ext, isDirectText) = validateKnowledgeOrManuscriptPath(relPath, false)?;
    let content = requireContentText(input, "content", maxManuscriptTextBytes)?;
    let createOnly = input
        .get("createOnly")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let expectedRevision = input
        .get("expectedRevision")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if createOnly && expectedRevision.is_some() {
        return Err(TurnError::bad("createOnly 与 expectedRevision 不能同时使用").into());
    }

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    let relOwned = relPath.to_owned();
    let titleHint = Path::new(&fileName)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("manuscript")
        .to_owned();
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        if createOnly {
            let nextBytes = if isDirectText || kind == "knowledge" {
                content.as_bytes().to_vec()
            } else {
                saveNativeManuscriptBytes(None, &ext, &titleHint, &content)
                    .map_err(mapScienceError)?
            };
            if let Err(err) = writeWorkspaceBytes(
                &dir,
                leaseOwned.as_deref(),
                &relOwned,
                &nextBytes,
                WriteMode::Exclusive,
                None,
            ) {
                if err.code == "EEXIST" {
                    return Err(TurnError {
                        status: StatusCode::CONFLICT,
                        message: format!("文档 {relOwned} 已存在，请更换名称"),
                        code: Some("MANUSCRIPT_EXISTS".into()),
                    }
                    .into());
                }
                return Err(mapScienceError(err));
            }
            syncIndexBestEffort(&dir);
            let revision = sha256Hex(&nextBytes);
            return Ok(json!({
                "path": relOwned,
                "revision": revision,
                "backupPath": Value::Null,
            }));
        }

        let limit = if isDirectText || kind == "knowledge" {
            maxMarkdownBytes
        } else {
            maxManuscriptBinaryBytes
        };
        let rawExisting = match readWorkspaceBytes(&dir, &relOwned, limit) {
            Ok(existing) => Some(existing),
            Err(err) if err.code == "NOT_FOUND" => None,
            Err(err) => return Err(mapScienceError(err)),
        };
        let existingHash = rawExisting.as_deref().map(sha256Hex);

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

        if kind == "manuscript"
            && !isDirectText
            && let Some(origBytes) = rawExisting.as_deref()
        {
            let blockers =
                inspectNativeRoundtripBlockers(origBytes, &ext).map_err(mapScienceError)?;
            if !blockers.is_empty() {
                return Err(TurnError {
                    status: StatusCode::CONFLICT,
                    message: format!(
                        "原稿包含{}，原位保存会丢失这些原生内容，请另存为 .md 或 .docx 副本",
                        blockers.join("、")
                    ),
                    code: Some("LOSSY_ROUNDTRIP_BLOCKED".into()),
                }
                .into());
            }
        }

        let backupPath = if kind == "manuscript" && !isDirectText {
            if let Some(origBytes) = rawExisting.as_deref() {
                ensureOriginalBackup(&dir, leaseOwned.as_deref(), &relOwned, origBytes)
                    .map_err(mapScienceError)?
            } else {
                None
            }
        } else {
            None
        };

        let nextBytes = if isDirectText || kind == "knowledge" {
            content.as_bytes().to_vec()
        } else {
            saveNativeManuscriptBytes(rawExisting.as_deref(), &ext, &titleHint, &content)
                .map_err(mapScienceError)?
        };

        let expectedArr: Option<[u8; 32]> = expectedRevision.as_deref().and_then(decodeSha256Hex);
        writeWorkspaceBytes(
            &dir,
            leaseOwned.as_deref(),
            &relOwned,
            &nextBytes,
            WriteMode::Atomic,
            expectedArr.as_ref(),
        )
        .map_err(mapScienceError)?;
        syncIndexBestEffort(&dir);
        let revision = sha256Hex(&nextBytes);
        Ok(json!({
            "path": relOwned,
            "revision": revision,
            "backupPath": backupPath,
        }))
    })
    .await
    .map_err(|_| unavailable())?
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
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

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
