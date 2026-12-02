//! 科研绘图多版本详情、行级源码 Diff、受限资产安全分发、版本激活与仅限本机的隔离重跑。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    mapScienceError, requireAuthorizedWriteLease, requireDesktopLocalOwner,
    requireDirectoryField, resolveAuthorizedDir,
};
use crate::{
    routes::{Caller, Control, Fail, Out, files::sendFile, trimmed, unavailable},
    turn::TurnError,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts};
use coda_science::{
    figures::{
        DataIntegrityState, FigureVersionRecord, RollbackFigureRequest, RollbackMode,
        checkFigureDataIntegrity, inspectFigure, rollbackFigure, validateVersionTag,
    },
    workspace::{resolveSafeWorkspacePath, validateSlug},
};
use serde::Serialize;
use serde_json::{Map, Value, json};
use similar::{ChangeTag, TextDiff};
use std::path::Path;
use tokio_util::sync::CancellationToken;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DiffLineDto {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    oldLine: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    newLine: Option<usize>,
    content: String,
}

fn computeStructuredDiff(baseText: &str, targetText: &str) -> Vec<DiffLineDto> {
    let diff = TextDiff::from_lines(baseText, targetText);
    let mut out = Vec::new();
    for change in diff.iter_all_changes() {
        let line = change.value().trim_end_matches(['\r', '\n']).to_owned();
        let kind = match change.tag() {
            ChangeTag::Equal => "context",
            ChangeTag::Insert => "add",
            ChangeTag::Delete => "remove",
        };
        out.push(DiffLineDto {
            kind,
            oldLine: change.old_index().map(|i| i + 1),
            newLine: change.new_index().map(|i| i + 1),
            content: line,
        });
    }
    out
}

fn fileNameOnly(relPath: Option<&str>) -> Option<String> {
    relPath
        .and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str())
        .map(str::to_owned)
}

fn integrityStr(state: DataIntegrityState) -> &'static str {
    match state {
        DataIntegrityState::Verified => "verified",
        DataIntegrityState::Modified => "modified",
        DataIntegrityState::Missing => "missing",
    }
}

fn buildIntegrityObject(dir: &Path, rec: &FigureVersionRecord, checkedAt: &str) -> Value {
    let (status, checks) = checkFigureDataIntegrity(dir, &rec.inputFiles);
    let details: Vec<Value> = checks
        .into_iter()
        .map(|c| {
            let bytes = rec
                .inputFiles
                .iter()
                .find(|f| f.relPath == c.relPath)
                .map(|f| f.sizeBytes);
            json!({
                "path": c.relPath,
                "expectedSha256": c.expectedSha256,
                "actualSha256": c.currentSha256,
                "status": integrityStr(c.dataIntegrity),
                "bytes": bytes,
            })
        })
        .collect();
    json!({
        "status": integrityStr(status),
        "checkedAt": checkedAt,
        "details": details,
    })
}

fn mapFigureVersionRecord(dir: &Path, rec: &FigureVersionRecord) -> Value {
    let scriptContent = coda_science::workspace::readWorkspaceText(dir, &rec.scriptRelPath, 2 * 1024 * 1024)
        .ok();
    let integrity = buildIntegrityObject(dir, rec, &rec.createdAt);
    let inputs: Vec<Value> = rec
        .inputFiles
        .iter()
        .map(|f| {
            json!({
                "path": f.relPath,
                "sha256": f.sha256,
                "bytes": f.sizeBytes,
            })
        })
        .collect();
    let interpreter = format!(
        "{} ({})",
        rec.environment.interpreterPath, rec.environment.interpreterVersion
    );
    json!({
        "version": rec.version,
        "createdAt": rec.createdAt,
        "summary": rec.summary,
        "sessionId": rec.sessionId,
        "entryId": rec.entryId,
        "interpreter": interpreter,
        "packages": rec.environment.packages,
        "scriptPath": rec.scriptRelPath,
        "scriptLanguage": rec.language.asStr(),
        "scriptContent": scriptContent,
        "svgFile": fileNameOnly(rec.artifacts.svgRelPath.as_deref()),
        "previewFile": fileNameOnly(rec.artifacts.pngRelPath.as_deref()),
        "pdfFile": fileNameOnly(rec.artifacts.pdfRelPath.as_deref()),
        "integrity": integrity,
        "inputs": inputs,
    })
}

pub(super) async fn detail(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let figId = trimmed(input, "figId", 1, 96)?.to_owned();
    validateSlug(&figId, "figId").map_err(mapScienceError)?;
    let targetVersion = input
        .get("targetVersion")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let baseVersion = input
        .get("baseVersion")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(v) = targetVersion.as_deref() {
        validateVersionTag(v).map_err(mapScienceError)?;
    }
    if let Some(v) = baseVersion.as_deref() {
        validateVersionTag(v).map_err(mapScienceError)?;
    }

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let inspected = inspectFigure(
            &dir,
            &figId,
            targetVersion.as_deref(),
            baseVersion.as_deref(),
        )
        .map_err(mapScienceError)?;

        let versions: Vec<Value> = inspected
            .manifest
            .versions
            .iter()
            .map(|v| mapFigureVersionRecord(&dir, v))
            .collect();

        let targetVerName = inspected.inspectedVersion.version.clone();
        let targetIdx = inspected
            .manifest
            .versions
            .iter()
            .position(|v| v.version == targetVerName)
            .unwrap_or(0);
        let resolvedBase = baseVersion.or_else(|| {
            targetIdx
                .checked_sub(1)
                .and_then(|idx| inspected.manifest.versions.get(idx))
                .map(|v| v.version.clone())
        });

        let scriptDiff = resolvedBase
            .as_deref()
            .and_then(|bv| inspected.manifest.versions.iter().find(|v| v.version == bv))
            .and_then(|baseRec| {
                coda_science::workspace::readWorkspaceText(
                    &dir,
                    &baseRec.scriptRelPath,
                    2 * 1024 * 1024,
                )
                .ok()
            })
            .map(|baseScript| computeStructuredDiff(&baseScript, &inspected.script));

        let integrity = buildIntegrityObject(
            &dir,
            &inspected.inspectedVersion,
            &coda_science::workspace::nowIsoUtc(),
        );

        Ok(json!({
            "figId": inspected.manifest.figId,
            "title": inspected.manifest.title,
            "currentVersion": inspected.manifest.currentVersion,
            "versions": versions,
            "integrity": integrity,
            "baseVersion": resolvedBase,
            "targetVersion": targetVerName,
            "scriptDiff": scriptDiff,
            "scriptContent": inspected.script,
        }))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn asset(
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let figId = trimmed(input, "figId", 1, 96)?.to_owned();
    let version = trimmed(input, "version", 4, 32)?.to_owned();
    let file = trimmed(input, "file", 1, 256)?.to_owned();

    validateSlug(&figId, "figId").map_err(mapScienceError)?;
    validateVersionTag(&version).map_err(mapScienceError)?;
    if file.contains(['/', '\\', '\0']) || file == "." || file == ".." || file.contains("..") {
        return Err(TurnError::forbidden("图表资产文件名非法").into());
    }

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let relPath = format!("figures/{figId}/{version}/{file}");
    let targetPath = resolveSafeWorkspacePath(&dir, &relPath, false).map_err(mapScienceError)?;

    let ext = targetPath
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "svg" | "png" | "pdf" | "jpg" | "jpeg" | "webp") {
        return Err(TurnError::forbidden("不支持预览该扩展名的图表产物").into());
    }

    let mut extra = HeaderMap::new();
    extra.insert(
        header::HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    if ext == "svg" {
        extra.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("image/svg+xml"),
        );
        extra.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'; img-src 'self' data:; style-src 'unsafe-inline'"),
        );
    } else if ext == "pdf" {
        extra.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/pdf"));
        extra.insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("inline"));
    }

    let resp = sendFile::send(targetPath, &parts.method, &parts.headers, extra).await?;
    Ok(Out::Raw(resp))
}

pub(super) async fn activate(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let figId = trimmed(input, "figId", 1, 96)?.to_owned();
    let version = trimmed(input, "version", 4, 32)?.to_owned();
    validateSlug(&figId, "figId").map_err(mapScienceError)?;
    validateVersionTag(&version).map_err(mapScienceError)?;

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(control, caller, &dir, lease)?;
    let cancel = CancellationToken::new();

    let manifest = rollbackFigure(
        &dir,
        leaseOwned.as_deref(),
        RollbackFigureRequest {
            figId,
            targetVersion: version,
            mode: RollbackMode::Pointer,
            summary: None,
            sessionId: None,
            entryId: None,
            timeoutSecs: None,
        },
        &cancel,
    )
    .await
    .map_err(mapScienceError)?;

    Ok(json!({
        "currentVersion": manifest.currentVersion,
    }))
}

pub(super) async fn rerun(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    requireDesktopLocalOwner(caller, "仅限桌面本机客户端重跑科研绘图脚本")?;
    let rawDir = requireDirectoryField(input, "directory")?;
    let figId = trimmed(input, "figId", 1, 96)?.to_owned();
    let baseVersion = trimmed(input, "baseVersion", 4, 32)?.to_owned();
    let notes = input
        .get("notes")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    validateSlug(&figId, "figId").map_err(mapScienceError)?;
    validateVersionTag(&baseVersion).map_err(mapScienceError)?;

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(control, caller, &dir, lease)?;
    let cancel = CancellationToken::new();

    let manifest = rollbackFigure(
        &dir,
        leaseOwned.as_deref(),
        RollbackFigureRequest {
            figId,
            targetVersion: baseVersion,
            mode: RollbackMode::Rerun,
            summary: notes,
            sessionId: None,
            entryId: None,
            timeoutSecs: None,
        },
        &cancel,
    )
    .await
    .map_err(mapScienceError)?;

    let latestRec = manifest
        .versions
        .last()
        .ok_or_else(|| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, "重跑未生成新版本记录"))?;
    let mapped = mapFigureVersionRecord(&dir, latestRec);

    Ok(json!({
        "version": mapped,
        "currentVersion": manifest.currentVersion,
    }))
}
