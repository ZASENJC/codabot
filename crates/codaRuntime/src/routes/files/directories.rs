//! 工作目录核验、服务器工作区浏览与最近项目。
use super::{
    super::{Caller, Control, Fail, invalidField, strictObject, workspace},
    super::{guard, text},
    Op, Out, Scope,
    assets::compareNames,
    fsPath::{self, coded, fail, forbidden, ioFail},
    optional,
};
use crate::{desktop::readJson, turn::TurnError};
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const maxProjects: usize = 500;
const maxSavedProjects: usize = 200;

pub(super) fn handle(op: Op, scope: &Scope, input: &Map<String, Value>) -> Result<Out, Fail> {
    match op {
        Op::Check => {
            let directory = scope.root(text(input, "directory", 1, 4096)?)?;
            Ok(Out::Data(json!({"directory": directory.to_string_lossy()})))
        }
        Op::List => list(scope, optional(input, "path", 0, 4096)?.unwrap_or_default()),
        _ => projects(scope),
    }
}

fn unreadable(error: io::Error) -> Fail {
    match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => {
            fail(StatusCode::NOT_FOUND, "目录不存在")
        }
        io::ErrorKind::PermissionDenied => forbidden("没有权限访问此目录"),
        _ => ioFail(error),
    }
}

/// 只在 `<data>/workspaces` 内浏览。
fn list(scope: &Scope, requested: &str) -> Result<Out, Fail> {
    guard::appRequest(&scope.caller)?;
    let workspaces = scope.data.join("workspaces");
    fs::create_dir_all(&workspaces).map_err(ioFail)?;
    let root = fsPath::canonical(&workspaces)?;
    let target = fsPath::lexical(&root, requested);
    let outside = || forbidden("只能选择服务器工作区内的目录");
    if !fsPath::isWithin(&root, &target) {
        return Err(outside());
    }
    let actual = dunce::canonicalize(&target).map_err(unreadable)?;
    let directory = workspace::resolveWorkspace(
        &scope.data,
        &scope.bots,
        &scope.caller,
        &actual.to_string_lossy(),
    )?;
    if !fsPath::isWithin(&root, &directory) {
        return Err(outside());
    }
    let path = fsPath::relative(&root, &directory);
    let mut names = Vec::new();
    for entry in fs::read_dir(&directory).map_err(unreadable)? {
        let entry = entry.map_err(unreadable)?;
        if entry.file_type().map_err(unreadable)?.is_dir() {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort_by(|a, b| compareNames(a, b));
    let directories: Vec<Value> = names
        .into_iter()
        .map(|name| {
            let child = if path.is_empty() {
                name.clone()
            } else {
                format!("{path}/{name}")
            };
            json!({"name": name, "path": child})
        })
        .collect();
    let parent = directory
        .parent()
        .filter(|_| !path.is_empty())
        .map(|parent| fsPath::relative(&root, parent));
    Ok(Out::Data(json!({
        "path": path,
        "absolutePath": directory.to_string_lossy(),
        "parent": parent,
        "directories": directories,
    })))
}

/// 只读 `settings.json`；主工作区置顶，只返回当前来源打得开的项目。
fn projects(scope: &Scope) -> Result<Out, Fail> {
    let settings =
        readJson(&scope.data, "settings.json").map_err(|_| super::super::unavailable())?;
    let mut projects = settings["knownProjects"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let primary = settings["cloudRelay"]["primaryDirectory"]
        .as_str()
        .unwrap_or_default();
    if !primary.is_empty() {
        match projects
            .iter()
            .position(|item| item["directory"] == primary)
        {
            Some(index) => {
                let item = projects.remove(index);
                projects.insert(0, item);
            }
            None => {
                let name = Path::new(primary)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "主工作区".into());
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                projects.insert(
                    0,
                    json!({"directory": primary, "name": name, "lastOpenedAt": now}),
                );
            }
        }
    }
    projects.retain(|item| {
        item["directory"]
            .as_str()
            .is_some_and(|directory| scope.root(directory).is_ok())
    });
    Ok(Out::Data(Value::Array(projects)))
}

fn project(value: &Value) -> Result<Value, Fail> {
    let invalid = || invalidField("projects");
    let item = value.as_object().ok_or_else(invalid)?;
    strictObject(item, &["directory", "name", "projectId", "lastOpenedAt"])?;
    let directory = text(item, "directory", 1, 4096)?;
    let name = super::super::trimmed(item, "name", 1, 200)?;
    let opened = item
        .get("lastOpenedAt")
        .and_then(Value::as_f64)
        .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n <= 9_007_199_254_740_991.0)
        .ok_or_else(invalid)?;
    let mut clean = json!({"directory": directory, "name": name, "lastOpenedAt": opened as u64});
    if let Some(id) = item.get("projectId") {
        let id = id
            .as_str()
            .filter(|id| id.len() == 36 && Uuid::parse_str(id).is_ok())
            .ok_or_else(invalid)?;
        clean["projectId"] = Value::String(id.to_owned());
    }
    Ok(clean)
}

/// 只有本机页面可以登记最近项目；经 `SettingsStore` 单一写者原子落盘，保留 `settings.json` 其余记录。
pub(super) async fn save(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["projects"])?;
    let items = input
        .get("projects")
        .and_then(Value::as_array)
        .filter(|items| items.len() <= maxProjects)
        .ok_or_else(|| invalidField("projects"))?;
    let mut projects = items.iter().map(project).collect::<Result<Vec<_>, _>>()?;
    if !caller.localOwner {
        return Err(forbidden("只有本机客户端可以登记项目"));
    }
    let store = control.settings.clone();
    let saved = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, Fail> {
        // 与旧 saveKnownProjects 一致：按 lastOpenedAt 降序取前 200 条，跳过非绝对路径、不存在、非目录或重复路径。
        projects.sort_by(|left, right| {
            let l = left["lastOpenedAt"].as_u64().unwrap_or(0);
            let r = right["lastOpenedAt"].as_u64().unwrap_or(0);
            r.cmp(&l)
        });
        let mut cleaned = Vec::new();
        let mut seen: HashSet<PathBuf> = HashSet::new();
        for mut item in projects.into_iter().take(maxSavedProjects) {
            let Some(rawDir) = item["directory"].as_str() else {
                continue;
            };
            let path = Path::new(rawDir);
            if !path.is_absolute() {
                continue;
            }
            let Ok(canonical) = dunce::canonicalize(path) else {
                continue;
            };
            if !fs::metadata(&canonical).is_ok_and(|meta| meta.is_dir()) {
                continue;
            }
            if !seen.insert(canonical.clone()) {
                continue;
            }
            item["directory"] = Value::String(canonical.to_string_lossy().into_owned());
            cleaned.push(item);
        }
        store
            .update(|map| {
                map.insert("knownProjects".into(), Value::Array(cleaned.clone()));
                Ok(())
            })
            .map_err(|error| -> Fail {
                let status =
                    StatusCode::from_u16(error.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
                match error.code {
                    Some(code) => coded(status, error.message, code),
                    None => TurnError::new(status, error.message).into(),
                }
            })?;
        Ok(cleaned)
    })
    .await
    .map_err(|_| super::super::unavailable())??;
    Ok(Out::Data(Value::Array(saved)))
}
