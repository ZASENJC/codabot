//! 本地已完成音乐作品清单，对照 `apps/desktop/server/src/utils/desktop/media.ts` 的 `listDesktopLocalMusicWorks`。
//! 只读取工作区 `.coda/tasks.json` 中已持久化的已完成音频任务，按 14 天有效窗口筛选并按创建时间倒序返回。
use super::{
    super::{
        Fail,
        files::fsPath::{self, forbidden},
    },
    manifest::{conflict, isValidUuid, safeInt},
};
use coda_core::oidc::Tenant;
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    fs, io,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const workLifetimeMs: i64 = 14 * 24 * 60 * 60 * 1000;

fn nowMillis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn readTasksFile(directory: &Path) -> Result<Vec<Value>, Fail> {
    let target = fsPath::resolve(directory, ".coda/tasks.json", true)?;
    let Some(meta) = fsPath::lstat(&target)? else {
        return Ok(Vec::new());
    };
    if !meta.is_file() || meta.is_symlink() {
        return Err(forbidden("生成素材或下载凭据必须是普通文件"));
    }
    let _guard = fsPath::readLock(&target)?;
    let raw = match fs::read_to_string(&target) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(conflict("媒体任务记录无法读取，已保留原文件")),
    };
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|_| conflict("媒体任务记录无法读取，已保留原文件"))?;
    let Some(items) = parsed.as_array() else {
        return Err(conflict("媒体任务记录格式无效，已保留原文件"));
    };
    let mut seen = HashSet::with_capacity(items.len());
    for item in items {
        let Some(obj) = item.as_object() else {
            return Err(conflict("媒体任务记录格式无效，已保留原文件"));
        };
        let Some(requestId) = obj.get("requestId").and_then(Value::as_str) else {
            return Err(conflict("媒体任务记录格式无效，已保留原文件"));
        };
        if !isValidUuid(requestId) || !seen.insert(requestId.to_owned()) {
            return Err(conflict("媒体任务记录格式无效，已保留原文件"));
        }
        let validState = matches!(
            obj.get("state").and_then(Value::as_str),
            Some("queued" | "running" | "succeeded" | "failed" | "cancelled" | "unknown")
        );
        if !validState {
            return Err(conflict("媒体任务记录格式无效，已保留原文件"));
        }
    }
    Ok(items.clone())
}

pub(crate) fn list(directory: &Path, projectId: &str, siteId: Tenant) -> Result<Value, Fail> {
    let tasks = readTasksFile(directory)?;
    let now = nowMillis();
    let expectedSite = siteId.asStr();
    let mut matched: Vec<&Map<String, Value>> = tasks
        .iter()
        .filter_map(Value::as_object)
        .filter(|task| {
            task.get("projectId").and_then(Value::as_str) == Some(projectId)
                && task.get("siteId").and_then(Value::as_str) == Some(expectedSite)
                && task.get("state").and_then(Value::as_str) == Some("succeeded")
                && task
                    .get("upstreamTaskId")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
        })
        .collect();
    matched.sort_by(|left, right| {
        let l = left
            .get("createdAt")
            .and_then(Value::as_f64)
            .unwrap_or(f64::NEG_INFINITY);
        let r = right
            .get("createdAt")
            .and_then(Value::as_f64)
            .unwrap_or(f64::NEG_INFINITY);
        r.total_cmp(&l)
    });

    let mut works = Vec::new();
    for task in matched {
        let Some(createdAt) = task.get("createdAt").and_then(safeInt) else {
            continue;
        };
        let Some(expiresAt) = createdAt.checked_add(workLifetimeMs) else {
            continue;
        };
        if createdAt > now || expiresAt <= now {
            continue;
        }
        let Some(result) = task.get("result").and_then(Value::as_object) else {
            continue;
        };
        if result.get("code").and_then(safeInt) != Some(200) {
            continue;
        }
        let Some(data) = result.get("data").and_then(Value::as_object) else {
            continue;
        };
        if data.get("kind").and_then(Value::as_str) != Some("media") {
            continue;
        }
        let Some(assets) = data.get("assets").and_then(Value::as_array) else {
            continue;
        };
        let Some(upstreamTaskId) = task.get("upstreamTaskId").and_then(Value::as_str) else {
            continue;
        };
        for asset in assets {
            let Some(assetObj) = asset.as_object() else {
                continue;
            };
            if assetObj.get("mediaType").and_then(Value::as_str) != Some("audio") {
                continue;
            }
            let Some(music) = assetObj.get("music").and_then(Value::as_object) else {
                continue;
            };
            if music.get("upstreamTaskId").and_then(Value::as_str) != Some(upstreamTaskId) {
                continue;
            }
            let Some(clip) = music.get("clip").and_then(safeInt).filter(|&c| c >= 0) else {
                continue;
            };
            let title = music
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mut entry = Map::new();
            entry.insert("taskId".into(), json!(upstreamTaskId));
            entry.insert("clip".into(), json!(clip));
            entry.insert("title".into(), json!(title));
            entry.insert("createdAt".into(), json!(createdAt));
            entry.insert("expiresAt".into(), json!(expiresAt));
            if let Some(duration) = music
                .get("duration")
                .and_then(Value::as_f64)
                .filter(|d| d.is_finite() && *d >= 0.0)
            {
                entry.insert("duration".into(), json!(duration));
            }
            works.push(Value::Object(entry));
        }
    }
    Ok(json!({ "works": works }))
}
