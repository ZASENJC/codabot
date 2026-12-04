//! 最近工程列表的规范化、排序与保存前校验（供 `coda-runtime` 工作区目录路由调用）。
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub const maxProjects: usize = 500;
pub const maxSavedProjects: usize = 200;

fn checkAllowedKeys(map: &Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    match map.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(key) => Err(key.clone()),
        None => Ok(()),
    }
}

fn readBoundedText<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
    trim: bool,
) -> Result<&'a str, String> {
    let Some(Value::String(raw)) = map.get(key) else {
        return Err(key.to_owned());
    };
    let text = if trim { raw.trim() } else { raw.as_str() };
    let units = text.encode_utf16().count();
    (min..=max)
        .contains(&units)
        .then_some(text)
        .ok_or_else(|| key.to_owned())
}

fn parseProjectEntry(value: &Value) -> Result<Value, String> {
    let invalid = || "projects".to_owned();
    let item = value.as_object().ok_or_else(invalid)?;
    checkAllowedKeys(item, &["directory", "name", "projectId", "lastOpenedAt"])?;
    let directory = readBoundedText(item, "directory", 1, 4096, false)?;
    let name = readBoundedText(item, "name", 1, 200, true)?;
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

/// 解析 `/api/workspaces/projects/save` 请求负载，返回校验后的项目列表或首个无效字段名。
pub fn parseProjectsInput(input: &Map<String, Value>) -> Result<Vec<Value>, String> {
    checkAllowedKeys(input, &["projects"])?;
    let items = input
        .get("projects")
        .and_then(Value::as_array)
        .filter(|items| items.len() <= maxProjects)
        .ok_or_else(|| "projects".to_owned())?;
    items.iter().map(parseProjectEntry).collect()
}

/// 按最近打开时间降序去重，并跳过不存在、非绝对或非目录的工程路径。
pub fn normalizeSavedProjects(mut projects: Vec<Value>) -> Vec<Value> {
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
        let Ok(canonical) = coda_core::path::canonicalizePath(path) else {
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
    cleaned
}

/// 从 `settings.json` 读取 `knownProjects` 并将 `cloudRelay.primaryDirectory` 置顶。
pub fn orderProjects(settings: &Value) -> Vec<Value> {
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
    projects
}
