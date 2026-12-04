//! `POST /api/desktop/convertHistories`：仅本机、保留原件、只转换已知工程的旧 pi 会话。
//!
//! 复用 N1 `history::convertHistoryFile`（会话锁 + 无主租约校验 + pending/resend 恢复 +
//! `.piOriginal` 独占备份 + SHA-256 CAS 原子写），配置来源取自 `SettingsStore` 与 `BotRegistryStore`。
use super::super::{
    Caller, Control, Fail, Out,
    files::fsPath,
    guard, input as parseInput, queryMap, strictObject, unavailable,
};
use crate::{
    dispatch::RequestSource,
    history::{ConvertStatus, convertHistoryFile},
    turn::TurnError,
};
use axum::{
    body::Body,
    http::{StatusCode, request::Parts},
};
use coda_kernel::KernelError;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

struct ConvertingGuard(Arc<AtomicBool>);
impl Drop for ConvertingGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn itemJson(workspace: &str, file: &str, status: &str, reason: Option<&str>) -> Value {
    let mut item = json!({
        "workspace": workspace,
        "file": file,
        "status": status,
    });
    if let Some(reason) = reason {
        item["reason"] = json!(reason);
    }
    item
}

fn failureFromCode(workspace: &str, file: &str, code: Option<&str>, conflictStatus: bool) -> Value {
    let conflict = conflictStatus
        || matches!(
            code,
            Some("EBUSY" | "ESTALE" | "EEXIST" | "LEASE_HELD" | "LEASE_LOST" | "leaseHeld" | "leaseLost")
        );
    if conflict {
        itemJson(workspace, file, "conflict", Some("会话正在使用或版本已变化"))
    } else {
        itemJson(
            workspace,
            file,
            "failed",
            Some(code.filter(|c| !c.is_empty()).unwrap_or("无法读取或保存会话")),
        )
    }
}

fn ioErrorCode(error: &io::Error) -> &'static str {
    coda_core::storage::StorageError::from(io::Error::from(error.kind())).code()
}

fn validSessionStem(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn validSessionFile(name: &str) -> bool {
    name.strip_suffix(".jsonl").is_some_and(validSessionStem)
}

fn scan(workspace: &Path, subdir: &str, items: &mut Vec<Value>, bot: bool) {
    let workspaceStr = workspace.to_string_lossy();
    let dir = if subdir.is_empty() {
        workspace.join(".agent").join("sessions")
    } else {
        workspace.join(".agent").join("sessions").join(subdir)
    };
    let label = if subdir.is_empty() {
        ".agent/sessions"
    } else {
        subdir
    };
    let meta = match fs::symlink_metadata(&dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => {
            items.push(failureFromCode(&workspaceStr, label, Some(ioErrorCode(&error)), false));
            return;
        }
    };
    let canonical = match coda_core::path::canonicalizePath(&dir) {
        Ok(path) => path,
        Err(error) => {
            items.push(failureFromCode(&workspaceStr, label, Some(ioErrorCode(&error)), false));
            return;
        }
    };
    if !meta.is_dir()
        || coda_core::path::isSymlinkMeta(&meta)
        || !coda_core::path::isSameOrWithinPath(&dir, &canonical)
        || !coda_core::path::isSameOrWithinPath(&canonical, &dir)
    {
        items.push(itemJson(
            &workspaceStr,
            label,
            "failed",
            Some("无法读取或保存会话"),
        ));
        return;
    }
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => {
            items.push(failureFromCode(&workspaceStr, label, Some(ioErrorCode(&error)), false));
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                items.push(failureFromCode(&workspaceStr, label, Some(ioErrorCode(&error)), false));
                continue;
            }
        };
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let file = if subdir.is_empty() {
            name.clone()
        } else {
            format!("{subdir}/{name}")
        };
        let isDir = entry.file_type().is_ok_and(|t| t.is_dir());
        if bot
            && isDir
            && ((subdir.is_empty() && matches!(name.as_str(), "devices" | "groups" | "qq"))
                || (matches!(subdir, "groups" | "qq") && validSessionStem(&name)))
        {
            scan(workspace, &file, items, bot);
            continue;
        }
        if !validSessionFile(&name) {
            continue;
        }
        match convertHistoryFile(workspace, subdir, &name) {
            Ok(ConvertStatus::Converted) => {
                items.push(itemJson(&workspaceStr, &file, "converted", None));
            }
            Ok(ConvertStatus::Current) => {
                items.push(itemJson(&workspaceStr, &file, "current", None));
            }
            Ok(ConvertStatus::Readonly(reason)) => {
                items.push(itemJson(&workspaceStr, &file, "readonly", Some(&reason)));
            }
            Err(KernelError(code)) => {
                items.push(failureFromCode(&workspaceStr, &file, Some(code), false));
            }
        }
    }
}

pub(super) async fn handle(
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    guard::desktopPost(caller)?;
    if !matches!(caller.source, RequestSource::Local)
        || caller.agentOperation
        || !caller.desktop
        || !caller.localOwner
    {
        return Err(TurnError::forbidden("请在本机设置中转换会话").into());
    }
    guard::appRequest(caller)?;

    let bodyMap = parseInput(parts, body).await?;
    strictObject(&bodyMap, &[])?;
    let query = queryMap(parts);
    strictObject(&query, &[])?;

    if control
        .convertingHistories
        .swap(true, Ordering::AcqRel)
    {
        return Err(fsPath::coded(
            StatusCode::CONFLICT,
            "会话转换正在进行",
            "EBUSY",
        ));
    }
    let guardFlag = ConvertingGuard(control.convertingHistories.clone());
    let home = control.bots.clone();
    let settings = control.settings.clone();
    let botRegistry = control.botRegistry.clone();

    let items = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, Fail> {
        let _guard = guardFlag;
        let mut items = Vec::new();
        let mut rootOrder: Vec<PathBuf> = Vec::new();
        let mut rootAdded: HashSet<PathBuf> = HashSet::new();
        let mut addRoot = |path: PathBuf| {
            if path.is_absolute() && rootAdded.insert(path.clone()) {
                rootOrder.push(path);
            }
        };
        addRoot(home.clone());

        if let Ok(conf) = settings.read() {
            if let Some(projects) = conf.get("knownProjects").and_then(Value::as_array) {
                for item in projects {
                    if let Some(dir) = item
                        .get("directory")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        addRoot(PathBuf::from(dir));
                    }
                }
            }
            if let Some(primary) = conf
                .get("cloudRelay")
                .and_then(|v| v.get("primaryDirectory"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                addRoot(PathBuf::from(primary));
            }
            if let Some(dirs) = conf
                .get("mobileLink")
                .and_then(|v| v.get("directories"))
                .and_then(Value::as_array)
            {
                for dir in dirs {
                    if let Some(path) = dir.as_str().filter(|s| !s.is_empty()) {
                        addRoot(PathBuf::from(path));
                    }
                }
            }
        }

        match botRegistry.read() {
            Ok(registry) => {
                for bot in registry.bots.values() {
                    if let Some(dir) = bot.workspace.as_deref().filter(|s| !s.is_empty()) {
                        addRoot(PathBuf::from(dir));
                    }
                }
            }
            Err(error) => {
                items.push(failureFromCode(
                    &home.to_string_lossy(),
                    "bots.json",
                    error.code.as_deref(),
                    error.status == StatusCode::CONFLICT,
                ));
            }
        }

        let mut seen: HashSet<PathBuf> = HashSet::new();
        for root in rootOrder {
            let isHome = root == home;
            match coda_core::path::canonicalizePath(&root) {
                Ok(workspace) => {
                    if !seen.insert(workspace.clone()) {
                        continue;
                    }
                    scan(&workspace, "", &mut items, isHome);
                }
                Err(error) => {
                    if !(isHome && error.kind() == io::ErrorKind::NotFound) {
                        items.push(failureFromCode(
                            &root.to_string_lossy(),
                            ".agent/sessions",
                            Some(ioErrorCode(&error)),
                            false,
                        ));
                    }
                }
            }
        }
        Ok(items)
    })
    .await
    .map_err(|_| unavailable())??;

    Ok(Out::Data(json!({ "items": items })))
}
