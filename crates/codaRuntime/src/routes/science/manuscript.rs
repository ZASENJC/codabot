//! 文稿与知识卡 AI 修改建议账本、多格式直编解析、壳层保留导入/导出及 Word 原生修订追踪写回路由：`/api/science/manuscript/*`。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    mapScienceError, parseMarkdownItemFromEntry, requireAuthorizedWriteLease,
    requireDirectoryField, resolveAuthorizedDir, syncIndexBestEffort,
};
use crate::{
    routes::{Caller, Control, Fail, invalidField, trimmed, unavailable},
    turn::TurnError,
};
use axum::http::StatusCode;
use base64::Engine as _;
use coda_core::storage::WriteMode;
use coda_docs::{
    extract::extractDocumentText,
    format::{DocFormat, FileKind, classifyFile},
};
use coda_science::{
    manuscript::{
        SuggestionStatus, applyPendingTrackChangesToDocx, listManuscriptSuggestions,
        resolveManuscriptSuggestions,
    },
    manuscriptFormat::{
        DocVariant, ManuscriptEditMode, TrackChangeItem, decodeTextWithGbFallback,
        detectDocVariant, ensureOriginalBackup, exportManuscriptDocument,
        extractNativeEditableBytesToMarkdown,
        inspectNativeRoundtripBlockers, maxManuscriptBinaryBytes, parseDocxToMarkdown,
        parseRtfToMarkdown, sanitizeDownloadStem, saveNativeManuscriptBytes, tsvToMarkdown,
    },
    workspace::{
        WorkspaceItemEntry, ensureWorkspaceDirs, isDirectTextManuscriptExtension,
        isDirectlyEditableManuscriptExtension, isNativeRichManuscriptExtension,
        isSupportedManuscriptExtension, nowIsoUtc, readWorkspaceBytes, sanitizeSlug, sha256Hex,
        splitFrontmatter, validateRelativeSegments, writeWorkspaceBytes,
    },
};
use serde_json::{Map, Value, json};
use std::path::Path;

pub(super) const maxManuscriptTextBytes: usize = 8 * 1024 * 1024;

pub(super) fn optionalContentText(
    input: &Map<String, Value>,
    key: &str,
    maxBytes: usize,
) -> Result<Option<String>, Fail> {
    match input.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => {
            if s.len() > maxBytes {
                return Err(TurnError::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    format!("{key} 长度超出 {} MB 字节限制", maxBytes / (1024 * 1024)),
                )
                .into());
            }
            Ok(Some(s.clone()))
        }
        Some(_) => Err(invalidField(key)),
    }
}

pub(super) fn requireContentText(
    input: &Map<String, Value>,
    key: &str,
    maxBytes: usize,
) -> Result<String, Fail> {
    optionalContentText(input, key, maxBytes)?.ok_or_else(|| invalidField(key))
}

pub(super) fn editModeStr(mode: ManuscriptEditMode) -> &'static str {
    match mode {
        ManuscriptEditMode::Text => "text",
        ManuscriptEditMode::NativeRich => "nativeRich",
        ManuscriptEditMode::Ole2Upgrade => "ole2Upgrade",
        ManuscriptEditMode::ReadOnly => "readOnly",
    }
}

pub(super) async fn extractManuscriptForView(
    fileName: &str,
    bytes: Vec<u8>,
    ext: &str,
) -> Result<(String, ManuscriptEditMode), Fail> {
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if isDirectTextManuscriptExtension(&lower) {
        let decoded = decodeTextWithGbFallback(&bytes).map_err(mapScienceError)?;
        return Ok((decoded, ManuscriptEditMode::Text));
    }

    if lower == "doc" {
        match detectDocVariant(&bytes) {
            DocVariant::HtmlWord => {
                if let Some(md) =
                    extractNativeEditableBytesToMarkdown(&bytes, "doc").map_err(mapScienceError)?
                    && !md.trim().is_empty()
                {
                    let blockers =
                        inspectNativeRoundtripBlockers(&bytes, "doc").map_err(mapScienceError)?;
                    let mode = if blockers.is_empty() {
                        ManuscriptEditMode::NativeRich
                    } else {
                        ManuscriptEditMode::ReadOnly
                    };
                    return Ok((md, mode));
                }
            }
            DocVariant::Rtf => {
                let blockers =
                    inspectNativeRoundtripBlockers(&bytes, "doc").map_err(mapScienceError)?;
                let mode = if blockers.is_empty() {
                    ManuscriptEditMode::NativeRich
                } else {
                    ManuscriptEditMode::ReadOnly
                };
                if let Ok(md) = parseRtfToMarkdown(&bytes)
                    && !md.trim().is_empty()
                {
                    return Ok((md, mode));
                }
                let text = extractDocumentText(fileName, bytes, DocFormat::Rtf, None)
                    .await
                    .map_err(|e| {
                        TurnError::new(
                            StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST),
                            e.message,
                        )
                    })?;
                return Ok((text, mode));
            }
            DocVariant::DocxZip => {
                let blockers =
                    inspectNativeRoundtripBlockers(&bytes, "doc").map_err(mapScienceError)?;
                let mode = if blockers.is_empty() {
                    ManuscriptEditMode::NativeRich
                } else {
                    ManuscriptEditMode::ReadOnly
                };
                let md = parseDocxToMarkdown(&bytes).map_err(mapScienceError)?;
                return Ok((md, mode));
            }
            DocVariant::Ole2Binary => {}
        }

        let oleText = extractDocumentText(fileName, bytes, DocFormat::Doc, None)
            .await
            .map_err(|e| {
                TurnError::new(
                    StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST),
                    e.message,
                )
            })?;
        if oleText.trim().is_empty() {
            return Err(TurnError::new(
                StatusCode::BAD_REQUEST,
                format!("未能从 {fileName} 提取到可读正文"),
            )
            .into());
        }
        return Ok((oleText, ManuscriptEditMode::Ole2Upgrade));
    }

    if isNativeRichManuscriptExtension(&lower) {
        let blockers = inspectNativeRoundtripBlockers(&bytes, &lower).map_err(mapScienceError)?;
        let mode = if blockers.is_empty() {
            ManuscriptEditMode::NativeRich
        } else {
            ManuscriptEditMode::ReadOnly
        };
        if lower == "rtf" {
            if let Ok(md) = parseRtfToMarkdown(&bytes)
                && !md.trim().is_empty()
            {
                return Ok((md, mode));
            }
            let text = extractDocumentText(fileName, bytes, DocFormat::Rtf, None)
                .await
                .map_err(|e| {
                    TurnError::new(
                        StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST),
                        e.message,
                    )
                })?;
            return Ok((text, mode));
        }
        let md = extractNativeEditableBytesToMarkdown(&bytes, &lower)
            .map_err(mapScienceError)?
            .ok_or_else(|| {
                TurnError::new(
                    StatusCode::BAD_REQUEST,
                    format!("暂不支持直编 .{lower} 格式文稿"),
                )
            })?;
        return Ok((md, mode));
    }

    if lower == "tsv" {
        let decoded = decodeTextWithGbFallback(&bytes).map_err(mapScienceError)?;
        return Ok((tsvToMarkdown(&decoded), ManuscriptEditMode::ReadOnly));
    }

    let extracted = match classifyFile(fileName, "") {
        Some(FileKind::Document(fmt)) => extractDocumentText(fileName, bytes, fmt, None)
            .await
            .map_err(|e| {
                TurnError::new(
                    StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST),
                    e.message,
                )
            })?,
        Some(FileKind::PlainText) => decodeTextWithGbFallback(&bytes).map_err(mapScienceError)?,
        None => {
            return Err(TurnError::new(
                StatusCode::BAD_REQUEST,
                format!("暂不支持读取 .{lower} 格式文稿"),
            )
            .into());
        }
    };
    Ok((extracted, ManuscriptEditMode::ReadOnly))
}

pub(super) async fn listSuggestions(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let relPath = trimmed(input, "path", 1, 512)?.to_owned();
    let includeResolved = input
        .get("includeResolved")
        .and_then(Value::as_bool)
        .or_else(|| {
            input
                .get("includeResolved")
                .and_then(Value::as_str)
                .map(|s| matches!(s.trim(), "1" | "true"))
        })
        .unwrap_or(false);

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let res = listManuscriptSuggestions(&dir, &relPath, includeResolved).map_err(mapScienceError)?;
        serde_json::to_value(res).map_err(|_| unavailable())
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn resolveSuggestions(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let relPath = trimmed(input, "path", 1, 512)?.to_owned();
    let statusRaw = trimmed(input, "status", 1, 32)?;
    let status = match statusRaw {
        "accepted" => SuggestionStatus::Accepted,
        "rejected" => SuggestionStatus::Rejected,
        _ => return Err(TurnError::bad("status 仅支持 accepted 或 rejected").into()),
    };
    let ids: Vec<String> = input
        .get("ids")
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
    if ids.is_empty() {
        return Err(invalidField("ids"));
    }

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let res = resolveManuscriptSuggestions(
            &dir,
            leaseOwned.as_deref(),
            &relPath,
            &ids,
            status,
        )
        .map_err(mapScienceError)?;
        Ok(json!({
            "path": res.path,
            "updatedIds": res.updatedIds,
            "pendingCount": res.pendingCount,
        }))
    })
    .await
    .map_err(|_| unavailable())?
}

fn yamlQuote(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"manuscript\"".to_owned())
}

fn writeNextAvailableManuscriptBytes(
    dir: &Path,
    lease: Option<&str>,
    slugBase: &str,
    ext: &str,
    bytes: &[u8],
) -> Result<String, Fail> {
    for idx in 1..=99usize {
        let candidate = if idx == 1 {
            format!("manuscript/{slugBase}.{ext}")
        } else {
            format!("manuscript/{slugBase}-{idx}.{ext}")
        };
        match writeWorkspaceBytes(dir, lease, &candidate, bytes, WriteMode::Exclusive, None) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.code == "EEXIST" => continue,
            Err(err) => return Err(mapScienceError(err)),
        }
    }
    Err(TurnError {
        status: StatusCode::CONFLICT,
        message: "同名文稿副本已达上限（99 个），请先重命名或清理后再试".into(),
        code: Some("MANUSCRIPT_EXISTS".into()),
    }
    .into())
}

pub(super) async fn importDoc(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let rawFilename = trimmed(input, "filename", 1, 260)?;
    let baseName = rawFilename
        .rsplit(['/', '\\'])
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| invalidField("filename"))?
        .to_owned();
    let contentBase64 = trimmed(input, "contentBase64", 1, 60_000_000)?;

    let ext = Path::new(&baseName)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !isSupportedManuscriptExtension(&ext) {
        return Err(TurnError::new(
            StatusCode::BAD_REQUEST,
            format!("暂不支持导入 .{ext} 格式文稿"),
        )
        .into());
    }

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(contentBase64.as_bytes())
        .map_err(|_| invalidField("contentBase64"))?;
    if bytes.is_empty() {
        return Err(TurnError::bad("上传的文稿文件为空").into());
    }
    if bytes.len() > maxManuscriptBinaryBytes {
        return Err(TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "导入文稿大小不能超过 40 MB").into());
    }
    if isDirectTextManuscriptExtension(&ext) && bytes.len() > 8 * 1024 * 1024 {
        return Err(TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "文本类文稿大小不能超过 8 MB").into());
    }

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    let (extracted, mode) = extractManuscriptForView(&baseName, bytes.clone(), &ext).await?;
    let rawStem = Path::new(&baseName)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("manuscript")
        .to_owned();
    let slugBase = sanitizeSlug(&rawStem, "manuscript", 56);
    let preserveNative = isDirectlyEditableManuscriptExtension(&ext);
    let targetExt = if preserveNative { ext.clone() } else { "md".to_owned() };

    let convertedContent = if preserveNative {
        None
    } else if splitFrontmatter(&extracted).0.is_none() {
        Some(format!(
            "---\ntitle: {}\nimportedFrom: {}\ncreatedAt: {}\n---\n\n{}",
            yamlQuote(&rawStem),
            yamlQuote(&baseName),
            yamlQuote(&nowIsoUtc()),
            extracted.trim_start()
        ))
    } else {
        Some(extracted.clone())
    };
    let extractedChars = convertedContent
        .as_deref()
        .unwrap_or(&extracted)
        .chars()
        .count();
    if extractedChars > 2_000_000 {
        return Err(TurnError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "文稿正文超过 200 万字符编辑上限，请拆分后再导入",
        )
        .into());
    }

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        ensureWorkspaceDirs(&dir, leaseOwned.as_deref(), &["manuscript"]).map_err(mapScienceError)?;
        let (targetRel, sizeBytes) = if let Some(mdText) = convertedContent {
            let payload = mdText.as_bytes();
            let rel = writeNextAvailableManuscriptBytes(
                &dir,
                leaseOwned.as_deref(),
                &slugBase,
                &targetExt,
                payload,
            )?;
            (rel, payload.len() as u64)
        } else {
            let rel = writeNextAvailableManuscriptBytes(
                &dir,
                leaseOwned.as_deref(),
                &slugBase,
                &targetExt,
                &bytes,
            )?;
            (rel, bytes.len() as u64)
        };
        syncIndexBestEffort(&dir);
        let fileName = Path::new(&targetRel)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("manuscript.md")
            .to_owned();
        let entry = WorkspaceItemEntry {
            name: fileName,
            relPath: targetRel.clone(),
            title: Some(rawStem),
            sizeBytes,
            modifiedAt: nowIsoUtc(),
        };
        let item = parseMarkdownItemFromEntry(&dir, "manuscript", &entry);
        Ok(json!({
            "item": item,
            "path": targetRel,
            "sourceFormat": ext,
            "extractedChars": extractedChars,
            "editMode": editModeStr(mode),
        }))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn exportDoc(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let relPath = trimmed(input, "path", 1, 512)?;
    let format = trimmed(input, "format", 1, 32)?;
    let inlineContent = optionalContentText(input, "content", maxManuscriptTextBytes)?;

    let parts = validateRelativeSegments(relPath).map_err(mapScienceError)?;
    let kind = parts.first().map(String::as_str).unwrap_or("");
    if kind != "manuscript" && kind != "knowledge" {
        return Err(TurnError::bad("仅支持导出 manuscript/ 或 knowledge/ 目录下的文档").into());
    }
    let fileName = parts.last().map(String::as_str).unwrap_or("manuscript.md").to_owned();
    let ext = Path::new(&fileName)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !isSupportedManuscriptExtension(&ext) {
        return Err(TurnError::bad("暂不支持导出该文件格式").into());
    }
    let stem = Path::new(&fileName)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("manuscript")
        .to_owned();

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let wantsDocxShell = matches!(ext.as_str(), "docx" | "docm")
        && (format.eq_ignore_ascii_case("docx") || format.eq_ignore_ascii_case("docxTrackChanges"));
    let rawBytesOpt = if inlineContent.is_none() || wantsDocxShell {
        let rawBytes = tokio::task::spawn_blocking({
            let dir = dir.clone();
            let rel = relPath.to_owned();
            move || readWorkspaceBytes(&dir, &rel, maxManuscriptBinaryBytes).map_err(mapScienceError)
        })
        .await
        .map_err(|_| unavailable())??;
        Some(rawBytes)
    } else {
        None
    };

    let markdown = if let Some(textContent) = inlineContent {
        textContent
    } else {
        let rawBytes = rawBytesOpt.clone().unwrap_or_default();
        extractManuscriptForView(&fileName, rawBytes, &ext).await?.0
    };
    let originalDocx = if wantsDocxShell { rawBytesOpt } else { None };

    if matches!(ext.as_str(), "tex" | "latex") && format.eq_ignore_ascii_case("tex") {
        let safeStem = sanitizeDownloadStem(&stem);
        let bytes = markdown.as_bytes();
        return Ok(json!({
            "filename": format!("{safeStem}.tex"),
            "mimeType": "application/x-tex",
            "contentBase64": base64::engine::general_purpose::STANDARD.encode(bytes),
            "bytes": bytes.len(),
        }));
    }
    if matches!(ext.as_str(), "txt" | "text") && format.eq_ignore_ascii_case("txt") {
        let safeStem = sanitizeDownloadStem(&stem);
        let bytes = markdown.as_bytes();
        return Ok(json!({
            "filename": format!("{safeStem}.txt"),
            "mimeType": "text/plain; charset=utf-8",
            "contentBase64": base64::engine::general_purpose::STANDARD.encode(bytes),
            "bytes": bytes.len(),
        }));
    }

    let trackChanges: Vec<TrackChangeItem> = if format.eq_ignore_ascii_case("docxTrackChanges") {
        let dirClone = dir.clone();
        let relOwned = relPath.to_owned();
        let listed = tokio::task::spawn_blocking(move || {
            listManuscriptSuggestions(&dirClone, &relOwned, false)
        })
        .await
        .map_err(|_| unavailable())?
        .map_err(mapScienceError)?;
        listed
            .suggestions
            .into_iter()
            .map(|view| TrackChangeItem {
                originalText: view.suggestion.originalText,
                replacement: view.suggestion.replacement,
                rationale: view.suggestion.rationale,
                author: view
                    .suggestion
                    .source
                    .as_deref()
                    .map(|src| format!("Coda AI ({src})"))
                    .unwrap_or_else(|| "Coda AI".to_owned()),
                dateIso: view.suggestion.createdAt,
                contextBefore: view.suggestion.contextBefore,
                contextAfter: view.suggestion.contextAfter,
            })
            .collect()
    } else {
        Vec::new()
    };

    let exported = exportManuscriptDocument(
        &stem,
        &stem,
        &markdown,
        format,
        originalDocx.as_deref(),
        &trackChanges,
    )
    .map_err(mapScienceError)?;
    let contentBase64 = base64::engine::general_purpose::STANDARD.encode(&exported.bytes);
    let mut payload = json!({
        "filename": exported.filename,
        "mimeType": exported.mimeType,
        "contentBase64": contentBase64,
        "bytes": exported.bytes.len(),
    });
    if format.eq_ignore_ascii_case("docxTrackChanges")
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("trackChangesCount".into(), json!(exported.appliedTrackChanges));
    }
    Ok(payload)
}

pub(super) async fn applyTrackChanges(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let relPath = trimmed(input, "path", 1, 512)?.to_owned();
    let content = optionalContentText(input, "content", maxManuscriptTextBytes)?;
    let expectedRevision = match input.get("expectedRevision") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmedRev = s.trim();
            if trimmedRev.is_empty() {
                None
            } else {
                Some(trimmedRev.to_owned())
            }
        }
        Some(_) => return Err(invalidField("expectedRevision")),
    };
    if content.is_some() && expectedRevision.is_none() {
        return Err(TurnError::bad("提供正文快照写入 Word 修订时必须传入 expectedRevision").into());
    }
    let idsOpt: Option<Vec<String>> = input
        .get("ids")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty());
    let markResolved = input
        .get("markResolved")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let res = applyPendingTrackChangesToDocx(
            &dir,
            leaseOwned.as_deref(),
            &relPath,
            content.as_deref(),
            expectedRevision.as_deref(),
            idsOpt.as_deref(),
            markResolved,
        )
        .map_err(mapScienceError)?;
        syncIndexBestEffort(&dir);
        serde_json::to_value(res).map_err(|_| unavailable())
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn upgradeDocx(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let relPath = trimmed(input, "path", 1, 512)?.to_owned();
    let inlineContent = optionalContentText(input, "content", maxManuscriptTextBytes)?;

    let parts = validateRelativeSegments(&relPath).map_err(mapScienceError)?;
    if parts.first().map(String::as_str) != Some("manuscript") {
        return Err(TurnError::bad("仅支持升级 manuscript/ 目录下的文稿为 .docx").into());
    }
    let fileName = parts.last().map(String::as_str).unwrap_or("manuscript").to_owned();
    let ext = Path::new(&fileName)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !isSupportedManuscriptExtension(&ext) {
        return Err(TurnError::bad("暂不支持将该文稿格式升级为 .docx").into());
    }
    let rawStem = Path::new(&fileName)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("manuscript")
        .to_owned();
    let targetSlug = sanitizeSlug(&rawStem, "manuscript", 56);

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    let rawBytes = tokio::task::spawn_blocking({
        let dir = dir.clone();
        let rel = relPath.clone();
        move || readWorkspaceBytes(&dir, &rel, maxManuscriptBinaryBytes).map_err(mapScienceError)
    })
    .await
    .map_err(|_| unavailable())??;

    let markdown = if let Some(textContent) = inlineContent {
        textContent
    } else {
        extractManuscriptForView(&fileName, rawBytes.clone(), &ext).await?.0
    };

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        ensureWorkspaceDirs(&dir, leaseOwned.as_deref(), &["manuscript"]).map_err(mapScienceError)?;
        let backupPath = ensureOriginalBackup(&dir, leaseOwned.as_deref(), &relPath, &rawBytes)
            .map_err(mapScienceError)?;
        let docxBytes = saveNativeManuscriptBytes(None, "docx", &rawStem, &markdown)
            .map_err(mapScienceError)?;
        let targetRel = writeNextAvailableManuscriptBytes(
            &dir,
            leaseOwned.as_deref(),
            &targetSlug,
            "docx",
            &docxBytes,
        )?;
        syncIndexBestEffort(&dir);
        let nextFileName = Path::new(&targetRel)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("manuscript.docx")
            .to_owned();
        let entry = WorkspaceItemEntry {
            name: nextFileName,
            relPath: targetRel.clone(),
            title: Some(rawStem),
            sizeBytes: docxBytes.len() as u64,
            modifiedAt: nowIsoUtc(),
        };
        let item = parseMarkdownItemFromEntry(&dir, "manuscript", &entry);
        Ok(json!({
            "item": item,
            "path": targetRel,
            "revision": sha256Hex(&docxBytes),
            "backupPath": backupPath,
        }))
    })
    .await
    .map_err(|_| unavailable())?
}
