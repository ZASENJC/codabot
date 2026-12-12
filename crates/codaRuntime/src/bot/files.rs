//! Coda 工程绑定与头像、角色卡输入共用的目录约束。
use crate::{
    botIdentity::{isBotStoreId, storeId},
    turnError::TurnError,
};
use axum::http::StatusCode;
use coda_core::storage::{LockKind, PathKey, WriteQueue};
use std::{
    fs,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
    time::Duration,
};

const maxInputBytes: u64 = 20 * 1024 * 1024;

/// 展开 `~` 目录前缀（对齐 `expandTildeDirectory`）。
pub(crate) fn expandTildeDirectory(rawPath: &str) -> String {
    let trimmed = coda_core::path::normalizeDirectoryInput(rawPath);
    let Some(home) = std::env::home_dir() else {
        return trimmed;
    };
    if trimmed == "~" {
        return home.to_string_lossy().into_owned();
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        return home.join(rest).to_string_lossy().into_owned();
    }
    trimmed
}

/// 校验并规范化单个 Coda 绑定的外部文件夹工作区（对齐 `normalizeBotWorkspace`）。
pub(crate) fn normalizeBotWorkspace(
    home: &Path,
    file: &str,
    directory: Option<&str>,
    resolveDirectory: impl FnOnce(&str) -> Result<PathBuf, TurnError>,
) -> Result<Option<String>, TurnError> {
    let trimmed = directory.map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return Ok(None);
    }
    let expanded = expandTildeDirectory(trimmed);
    let resolved = resolveDirectory(&expanded)?;
    if resolved.parent().is_none() || resolved.parent() == Some(resolved.as_path()) {
        return Err(TurnError::bad(
            "不能将文件系统根目录直接绑定为工作区，请选择具体文件夹",
        ));
    }
    let canonicalHome =
        coda_core::path::canonicalizePath(home).unwrap_or_else(|_| home.to_path_buf());
    if coda_core::path::isSameOrWithinPath(&canonicalHome, &resolved)
        && coda_core::path::isSameOrWithinPath(&resolved, &canonicalHome)
    {
        return Err(TurnError::bad(
            "不能绑定 ~/.coda 顶层目录，请选择具体工作文件夹",
        ));
    }
    if let Some(rel) = coda_core::path::stripLogicalPrefix(&canonicalHome, &resolved) {
        let sid = storeId(file);
        let storeRoot = canonicalHome.join(&sid);
        if coda_core::path::isSameOrWithinPath(&storeRoot, &resolved)
            && coda_core::path::isSameOrWithinPath(&resolved, &storeRoot)
        {
            return Ok(None);
        }
        let top = rel
            .components()
            .next()
            .and_then(|c| c.as_os_str().to_str())
            .unwrap_or("");
        if top.eq_ignore_ascii_case(".agent")
            || top.eq_ignore_ascii_case(".memory")
            || (isBotStoreId(top) && !top.eq_ignore_ascii_case(&sid))
        {
            return Err(TurnError::bad(
                "不能绑定 Coda 内部目录或其他 Coda 的专属文件夹",
            ));
        }
    }
    Ok(Some(resolved.to_string_lossy().into_owned()))
}

fn relativeWithinRoot(root: &Path, target: &Path) -> Option<PathBuf> {
    coda_core::path::stripLogicalPrefix(root, target)
}

fn resolveWithinSafe(root: &Path, rel: &Path) -> Result<PathBuf, TurnError> {
    let mut joined = root.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(part) => joined.push(part),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(TurnError::forbidden("只能操作当前工作区内的文件"));
            }
        }
    }
    let realTarget = match coda_core::path::canonicalizePath(&joined) {
        Ok(p) => p,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(joined),
        Err(e) => return Err(TurnError::bad(&format!("无法解析文件路径：{e}"))),
    };
    if relativeWithinRoot(root, &realTarget).is_none() {
        return Err(TurnError::forbidden("只能操作当前工作区内的文件"));
    }
    Ok(realTarget)
}

fn assertNotProtectedBotFile(
    realHome: &Path,
    targetPath: &Path,
    label: &str,
) -> Result<(), TurnError> {
    let realTarget = coda_core::path::canonicalizePath(targetPath)
        .map_err(|_| TurnError::new(StatusCode::NOT_FOUND, format!("找不到{label}文件")))?;
    let Some(rel) = relativeWithinRoot(realHome, &realTarget) else {
        return Ok(());
    };
    let relStr = rel.to_string_lossy().replace('\\', "/").to_lowercase();
    if relStr == ".coda.json"
        || relStr == "bots.json"
        || relStr == ".agent"
        || (relStr.starts_with(".agent/") && !relStr.starts_with(".agent/attachments/"))
    {
        return Err(TurnError::forbidden(&format!(
            "不能读取 Coda 内部配置文件作为{label}"
        )));
    }
    Ok(())
}

/// 解析角色卡或头像本地文件并做边界与大小校验（对齐 `resolveBotInputFile`）。
pub(crate) fn resolveBotInputFile(
    home: &Path,
    storeId: Option<&str>,
    rawPath: &str,
    workspace: Option<&str>,
    label: &str,
) -> Result<(PathBuf, Vec<u8>), TurnError> {
    let realHome = coda_core::path::canonicalizePath(home)
        .map_err(|e| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let realWorkspace = workspace.and_then(|w| {
        let cleaned = coda_core::path::normalizeDirectoryInput(w);
        coda_core::path::canonicalizePath(Path::new(&cleaned)).ok()
    });
    let trimmed = expandTildeDirectory(rawPath);
    let candidatePath = Path::new(&trimmed);

    let resolvedPath = if candidatePath.is_absolute() {
        let absTarget = coda_core::path::canonicalizePath(candidatePath)
            .unwrap_or_else(|_| candidatePath.to_path_buf());
        if let Some(ws) = &realWorkspace
            && let Some(wsRel) = relativeWithinRoot(ws, &absTarget)
        {
            resolveWithinSafe(ws, &wsRel)?
        } else if let Some(homeRel) = relativeWithinRoot(&realHome, &absTarget) {
            resolveWithinSafe(&realHome, &homeRel)?
        } else {
            return Err(TurnError::forbidden("只能操作当前工作区内的文件"));
        }
    } else {
        let mut normalized = trimmed.replace('\\', "/");
        while let Some(rest) = normalized.strip_prefix("./") {
            normalized = rest.to_owned();
        }
        while let Some(rest) = normalized.strip_prefix("../") {
            normalized = rest.to_owned();
        }
        if normalized.is_empty() {
            return Err(TurnError::bad(&format!("请指定有效的{label}文件路径")));
        }
        let lower = normalized.to_lowercase();
        let firstSeg = normalized.split('/').next().unwrap_or("");
        let isHomeRelative = lower.starts_with("assets/")
            || lower.starts_with("shared/")
            || lower.starts_with(".agent/attachments/")
            || isBotStoreId(firstSeg);
        let relPath = Path::new(&normalized);
        let mut found = None;
        if !isHomeRelative
            && let Some(ws) = &realWorkspace
            && let Ok(cand) = resolveWithinSafe(ws, relPath)
            && fs::metadata(&cand).is_ok_and(|m| m.is_file())
        {
            found = Some(cand);
        }
        if found.is_none()
            && !isHomeRelative
            && let Some(sid) = storeId
            && let Ok(storeRoot) = coda_core::path::canonicalizePath(&realHome.join(sid))
            && let Ok(cand) = resolveWithinSafe(&storeRoot, relPath)
            && fs::metadata(&cand).is_ok_and(|m| m.is_file())
        {
            found = Some(cand);
        }
        match found {
            Some(p) => p,
            None => resolveWithinSafe(&realHome, relPath)?,
        }
    };

    let meta = fs::metadata(&resolvedPath).map_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            TurnError::new(StatusCode::NOT_FOUND, format!("找不到{label}文件：{rawPath}"))
        } else {
            TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
        }
    })?;
    if !meta.is_file() {
        return Err(TurnError::bad(&format!("{label}路径必须是普通文件")));
    }
    assertNotProtectedBotFile(&realHome, &resolvedPath, label)?;
    if meta.len() > maxInputBytes {
        return Err(TurnError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("{label}文件不能超过 20MB"),
        ));
    }
    let key = PathKey::resolve(&resolvedPath)
        .map_err(|e| TurnError::new(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::CONFLICT), e.to_string()))?;
    let _guard = WriteQueue::global()
        .acquireLocal(&[key], LockKind::Read, true, None, Some(Duration::from_secs(10)))
        .map_err(|e| TurnError::new(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::CONFLICT), e.to_string()))?;
    let bytes = fs::read(&resolvedPath).map_err(|e| {
        TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("读取{label}文件失败：{e}"),
        )
    })?;
    Ok((resolvedPath, bytes))
}
