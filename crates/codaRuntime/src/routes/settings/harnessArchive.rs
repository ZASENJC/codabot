//! `/api/settings/harnessArchived`：Harness 外部会话（ACP、远程 TUI）的归档表（HD-D10）。
//! 表存在电脑设置里，桌面与已批准的手机共用；完整保存设置时保留磁盘上的表，只经这里写入。
use super::{
    super::{Caller, Control, Fail, Reply, guard, unavailable},
    storeFail,
};
use crate::{settings::harnessArchivedKey, turn::TurnError};
use serde_json::{Map, Value, json};
use std::path::Path;

/// 每个工程最多记多少条，超出时丢掉最早归档的。
const listLimit: usize = 2000;
const prefixes: [&str; 6] = [
    "acp:agy:",
    "acp:dsh:",
    "acp:codex:",
    "tui:claudeCode:",
    "tui:agy:",
    "tui:codex:",
];

/// 会话键与桌面一致：`acp:<vendor>:<id>` 或 `tui:<adapter>:<id>`。
pub(crate) fn validKey(key: &str) -> bool {
    prefixes.iter().any(|prefix| {
        key.strip_prefix(prefix)
            .is_some_and(|id| !id.is_empty() && id.len() <= 256 && !id.contains(char::is_control))
    })
}

/// 整张表 `{工程目录: [会话键]}`。
pub(crate) fn read(control: &Control) -> Result<Value, Fail> {
    let map = control.settings.read().map_err(|_| unavailable())?;
    Ok(map
        .get("settings")
        .and_then(|s| s.get(harnessArchivedKey))
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({})))
}

/// 表里与这个工程同一路径的键：接力用规范化后的目录，桌面用工程列表里的写法，按路径比较。
fn tableKey<'a>(table: &'a Map<String, Value>, directory: &str) -> Option<&'a String> {
    table
        .keys()
        .find(|key| Path::new(key.as_str()) == Path::new(directory))
}

/// 某个工程已归档的会话键。
pub(crate) fn listed(table: &Value, directory: &str) -> Vec<String> {
    table
        .as_object()
        .and_then(|map| tableKey(map, directory).and_then(|key| map.get(key)))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// 归档或恢复同一工程的若干会话，返回写入后的整张表。
pub(crate) async fn set(
    control: &Control,
    directory: &str,
    files: Vec<String>,
    archived: bool,
) -> Result<Value, Fail> {
    if directory.is_empty()
        || directory.len() > 4096
        || files.is_empty()
        || files.len() > 200
        || !files.iter().all(|f| validKey(f))
    {
        return Err(TurnError::bad("参数错误").into());
    }
    let store = control.settings.clone();
    let directory = directory.to_owned();
    tokio::task::spawn_blocking(move || {
        store.update(|map| {
            let mut settings = map
                .get("settings")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut table = settings
                .get(harnessArchivedKey)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let directory = tableKey(&table, &directory).cloned().unwrap_or(directory);
            let mut list = listed(&Value::Object(table.clone()), &directory);
            list.retain(|f| !files.contains(f));
            if archived {
                list.splice(0..0, files.iter().cloned());
                list.truncate(listLimit);
            }
            if list.is_empty() {
                table.remove(&directory);
            } else {
                table.insert(directory.clone(), json!(list));
            }
            settings.insert(harnessArchivedKey.into(), Value::Object(table.clone()));
            map.insert("settings".into(), Value::Object(settings));
            Ok(Value::Object(table))
        })
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(storeFail)
}

/// 桌面本机页面读写，与工程列表同一可见范围；手机经可信接力的 `archive` 动作写入。
pub(super) async fn handle(
    save: bool,
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    if caller.agentOperation || !caller.allowLocalCustom() {
        return Err(TurnError::forbidden("仅限电脑本机的 Harness 页面").into());
    }
    if !save {
        return Ok((read(control)?, "成功"));
    }
    let directory = input
        .get("directory")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let files = input
        .get("files")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let archived = input
        .get("archived")
        .and_then(Value::as_bool)
        .ok_or_else(|| TurnError::bad("参数错误"))?;
    Ok((set(control, directory, files, archived).await?, "成功"))
}
