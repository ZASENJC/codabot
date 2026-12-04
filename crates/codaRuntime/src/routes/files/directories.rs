//! 工作目录核验、服务器工作区浏览与最近项目。
#[cfg(feature = "work")]
use super::super::{Caller, Control, invalidField};
use super::{
    super::{guard, text},
    Fail, Op, Out, Scope,
    assets::compareNames,
    fsPath::{self, fail, forbidden, ioFail},
    optional,
};
#[cfg(feature = "work")]
use super::{super::workspace, fsPath::coded};
#[cfg(not(feature = "work"))]
use super::super::workspace;
#[cfg(feature = "work")]
use crate::{desktop::readJson, turn::TurnError};
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use std::{fs, io};

pub(super) fn handle(op: Op, scope: &Scope, input: &Map<String, Value>) -> Result<Out, Fail> {
    match op {
        Op::Check => {
            let directory = scope.root(text(input, "directory", 1, 4096)?)?;
            Ok(Out::Data(json!({"directory": directory.to_string_lossy()})))
        }
        Op::List => list(scope, optional(input, "path", 0, 4096)?.unwrap_or_default()),
        #[cfg(feature = "work")]
        Op::ProjectList => projects(scope),
        _ => Err(super::super::unavailable()),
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
    let actual = coda_core::path::canonicalizePath(&target).map_err(unreadable)?;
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
#[cfg(feature = "work")]
fn projects(scope: &Scope) -> Result<Out, Fail> {
    let settings =
        readJson(&scope.data, "settings.json").map_err(|_| super::super::unavailable())?;
    let mut projects = coda_work::projects::orderProjects(&settings);
    projects.retain(|item| {
        item["directory"]
            .as_str()
            .is_some_and(|directory| scope.root(directory).is_ok())
    });
    Ok(Out::Data(Value::Array(projects)))
}

/// 只有本机页面可以登记最近项目；经 `SettingsStore` 单一写者原子落盘，保留 `settings.json` 其余记录。
#[cfg(feature = "work")]
pub(super) async fn save(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    let projects = coda_work::projects::parseProjectsInput(input)
        .map_err(|field| invalidField(&field))?;
    if !caller.localOwner {
        return Err(forbidden("只有本机客户端可以登记项目"));
    }
    let store = control.settings.clone();
    let saved = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, Fail> {
        let cleaned = coda_work::projects::normalizeSavedProjects(projects);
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
