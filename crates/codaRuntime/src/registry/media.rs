//! N3-D：媒体生成 17 项工具的原生注册与执行器。
//!
//! 硬约束：仅在当前宿主已注入原生媒体引擎并持有 `.coda/tasks.json` 唯一写权，
//! 且 `mediaGeneration` 未由 N2 `PluginRuntime` 装配为 v2 插件时启用，
//! 避免制造 `.coda/tasks.json` 双写者或同名工具重复注册。
//! Coda、Work 与对外 `/mcp` 共用内置媒体工具的描述符与执行函数，本模块只装配后备执行器。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    approval::ApprovedCall,
    driver::{ApprovedExecutor, UpdateSink},
    media::NativeMediaTasks,
};
pub use crate::builtinTools::mediaGeneration::{
    MediaPermissions, executeMediaTool, isMediaToolName, mediaDescriptors,
};
use anyhow::Result;
use async_trait::async_trait;
use coda_contracts::KernelToolResult;
use coda_kernel::embedded::CancellationToken;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct NativeMediaExecutor {
    pub tasks: Arc<NativeMediaTasks>,
    pub workspace: PathBuf,
    pub restricted: bool,
    pub isOwner: bool,
    pub perms: MediaPermissions,
}

#[async_trait]
impl ApprovedExecutor for NativeMediaExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        executeMediaTool(
            &self.tasks,
            &self.workspace,
            self.restricted,
            self.isOwner,
            self.perms,
            approved.name(),
            approved.params(),
            &cancel,
        )
        .await
    }
}

pub(crate) fn isMediaPluginEnabled(
    data: &Path,
    bundleTools: Option<&Path>,
    conf: &Value,
) -> bool {
    let disabled = conf
        .get("disabledTools")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("mediaGeneration")));
    if disabled {
        return false;
    }
    crate::plugins::installedTool(crate::builtinTools::catalog, data, bundleTools, "mediaGeneration")
        .ok()
        .flatten()
        .is_some()
}
