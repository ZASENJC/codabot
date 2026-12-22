//! 工作区「其他文件」：只读浏览用户自己的目录与预览文件，不参与编辑、固定与修改建议。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    knowledge::nextManuscriptCandidate,
    manuscript::{editModeStr, extractManuscriptForView, maxManuscriptTextBytes},
    mapScienceError, requireDirectoryField, resolveAuthorizedDir,
};
use crate::{
    dispatch::RequestSource,
    routes::{Caller, Control, Fail, trimmed, unavailable},
    turn::TurnError,
};
use coda_science::{
    manuscriptFormat::{decodeTextWithGbFallback, maxManuscriptBinaryBytes},
    workspace::{
        isDirectTextManuscriptExtension, isSupportedManuscriptExtension, listWorkspaceDir,
        readWorkspaceBytes, validateRelativeSegments,
    },
};
use serde_json::{Map, Value, json};
use std::path::Path;

/// 左栏已有专门分组的目录里，专门分组是否都已列出；还有别的内容（用户原有的子文件夹、图片等）时才在「其他文件」补列。
fn coveredByGroups(dir: &Path, name: &str) -> bool {
    if !matches!(name, "literature" | "knowledge" | "figures" | "manuscript") {
        return false;
    }
    let Ok(listing) = listWorkspaceDir(dir, name) else {
        return true;
    };
    listing.entries.iter().all(|entry| {
        let isDir = entry.kind == "dir";
        let ext = Path::new(&entry.name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        match name {
            "literature" if isDir => dir.join(&entry.relPath).join("meta.json").is_file(),
            "literature" => entry.name == "references.bib",
            "figures" => isDir && dir.join(&entry.relPath).join("manifest.json").is_file(),
            "knowledge" => !isDir && ext.eq_ignore_ascii_case("md"),
            _ => !isDir && isSupportedManuscriptExtension(ext),
        }
    })
}

/// 系统自动生成的文件不算文件夹内容。
const systemFiles: &[&str] = &[".DS_Store", "desktop.ini", "Thumbs.db"];

fn requireLocal(caller: &Caller) -> Result<(), Fail> {
    if matches!(caller.source, RequestSource::Paired(_) | RequestSource::Relay(_)) {
        return Err(TurnError::forbidden("请在电脑上浏览工作区的其他文件").into());
    }
    Ok(())
}

/// 与 `listWorkspaceDir` 隐藏规则一致：任一层以 `.` 开头（`.coda/`、`.git/`、`.env`）都不开放。
fn visibleRelPath(raw: &str) -> Result<String, Fail> {
    let parts = validateRelativeSegments(raw.trim()).map_err(mapScienceError)?;
    if parts.iter().any(|part| part.starts_with('.')) {
        return Err(TurnError::forbidden("隐藏文件不在工作区浏览范围内").into());
    }
    Ok(parts.join("/"))
}

pub(super) async fn list(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    requireLocal(caller)?;
    let dir = resolveAuthorizedDir(control, caller, requireDirectoryField(input, "directory")?)?;
    let relPath = match input.get("path").and_then(Value::as_str).map(str::trim) {
        Some(raw) if !raw.is_empty() => visibleRelPath(raw)?,
        _ => String::new(),
    };
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let listing = listWorkspaceDir(&dir, &relPath).map_err(mapScienceError)?;
        let atRoot = relPath.is_empty();
        let entries: Vec<_> = listing
            .entries
            .into_iter()
            .filter(|entry| !(atRoot && entry.kind == "dir" && coveredByGroups(&dir, &entry.name)))
            .collect();
        Ok(json!({
            "path": listing.relPath,
            "entries": entries,
            "truncated": listing.truncated,
        }))
    })
    .await
    .map_err(|_| unavailable())?
}

/// 新建工作区前查看所选文件夹：`hasContent` 为已有内容，`hasWorkspaces` 为其下已放着其他工作区。
pub(super) async fn inspect(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    requireLocal(caller)?;
    let dir = resolveAuthorizedDir(control, caller, requireDirectoryField(input, "directory")?)?;
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let mut hasContent = false;
        let mut hasWorkspaces = false;
        for entry in std::fs::read_dir(&dir).map_err(|err| mapScienceError(err.into()))? {
            let entry = entry.map_err(|err| mapScienceError(err.into()))?;
            if entry.file_name().to_str().is_some_and(|name| systemFiles.contains(&name)) {
                continue;
            }
            hasContent = true;
            if entry.file_type().is_ok_and(|kind| kind.is_dir())
                && entry.path().join(".coda.json").is_file()
            {
                hasWorkspaces = true;
                break;
            }
        }
        Ok(json!({
            "hasContent": hasContent,
            "hasWorkspaces": hasWorkspaces,
            "isWorkspace": dir.join(".coda.json").is_file(),
        }))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn read(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    requireLocal(caller)?;
    let relPath = visibleRelPath(trimmed(input, "path", 1, 4096)?)?;
    let dir = resolveAuthorizedDir(control, caller, requireDirectoryField(input, "directory")?)?;
    let fileName = relPath.rsplit('/').next().unwrap_or_default().to_owned();
    let ext = Path::new(&fileName)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let supported = isSupportedManuscriptExtension(&ext);
    let limit = if supported && !isDirectTextManuscriptExtension(&ext) {
        maxManuscriptBinaryBytes
    } else {
        maxManuscriptTextBytes
    };
    let bytes = tokio::task::spawn_blocking({
        let (dir, relPath) = (dir.clone(), relPath.clone());
        move || readWorkspaceBytes(&dir, &relPath, limit).map_err(mapScienceError)
    })
    .await
    .map_err(|_| unavailable())??;

    let (content, editMode) = if supported {
        let (content, mode) = extractManuscriptForView(&fileName, bytes, &ext).await?;
        (content, editModeStr(mode))
    } else {
        if bytes.contains(&0) {
            return Err(TurnError::bad("暂不支持预览此类文件，请用系统应用打开").into());
        }
        (decodeTextWithGbFallback(&bytes).map_err(mapScienceError)?, "text")
    };
    Ok(json!({
        "path": relPath,
        "content": content,
        "sourceFormat": ext,
        "readOnlyOriginal": true,
        // 旧版 .doc 的升级入口只面向 manuscript/，这里统一按只读原件展示。
        "editMode": if editMode == "text" { "text" } else { "readOnly" },
        "editableTargetPath": supported.then(|| nextManuscriptCandidate(&dir, &fileName, "md")),
    }))
}
