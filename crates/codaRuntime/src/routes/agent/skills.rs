//! `GET /api/agent/skills`：复用 N2-B / N4-G3 的 `SkillService` 与 N4-D `SettingsStore` 读取当前工作区可见技能。
use super::{
    super::{Caller, Control, Fail, Out, queryMap, text, unavailable},
    resolveAgentWorkspace,
};
use crate::{
    dispatch::RequestSource,
    plugins::services::skills::{Scope, SkillService},
};
use axum::http::request::Parts;
use coda_core::storage::ScopedFiles;
use serde_json::{Value, json};
use std::{collections::HashSet, path::PathBuf};

pub(super) async fn handle(
    control: &Control,
    caller: &Caller,
    parts: &Parts,
) -> Result<Out, Fail> {
    let query = queryMap(parts);
    let directory = text(&query, "directory", 1, 4096)?.to_owned();
    let cwd = resolveAgentWorkspace(control, caller, &directory)?;
    let paired = matches!(caller.source, RequestSource::Paired(_));
    Ok(Out::Data(Value::Array(visible(control, cwd, !paired).await?)))
}

/// 工作区可见技能：工作区自定义技能在前；`global` 时再列出未停用的全局技能（共享连接不列）。
pub(crate) async fn visible(control: &Control, cwd: PathBuf, global: bool) -> Result<Vec<Value>, Fail> {
    let data = control.data.clone();
    let bundle = control.bundleTools().map(std::path::Path::to_path_buf);
    let settings = control.settings.clone();

    tokio::task::spawn_blocking(move || -> Result<Vec<Value>, Fail> {
        let service = SkillService::new(data.clone(), bundle.as_deref());
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut push = |name: String, description: String| {
            if seen.insert(name.clone()) {
                out.push(json!({ "name": name, "description": description }));
            }
        };

        // 自定义技能工作区优先；系统内置技能不会被工作区同名文件覆盖或屏蔽。
        if let Ok(files) = ScopedFiles::openUnleased(&cwd) {
            for skill in service.scan(&files, Scope::Workspace) {
                if !service.isBuiltin(&skill.name) {
                    push(skill.name, skill.description);
                }
            }
        }
        if global {
            let disabled: HashSet<String> = settings
                .read()
                .ok()
                .and_then(|root| root.get("disabledSkills").and_then(Value::as_array).cloned())
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            if let Ok(files) = ScopedFiles::openUnleased(&data) {
                for skill in service.scan(&files, Scope::Global) {
                    if !disabled.contains(&skill.name) {
                        push(skill.name, skill.description);
                    }
                }
            }
        }
        Ok(out)
    })
    .await
    .map_err(|_| unavailable())?
}
