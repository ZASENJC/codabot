//! 原生 Rust 内置工具宿主框架（R3-Core）：
//! - `BuiltinToolPlugin`：内置工具统一接口，声明元数据、配置规则、配置校验、工具描述符、执行与管理动作；
//! - `BuiltinToolRegistry`：原生内置工具注册表；
//! - 具体插件在此注册，宿主接口与工具启停状态由 `plugins` 管理；
//! - `BuiltinToolExecutor`：实现 `ApprovedExecutor`，完整走过 `reviewToolCall()` 与 `ApprovedCall` 审查及脱敏链。
#![allow(non_snake_case, non_upper_case_globals)]

mod askUser;
mod biliEyes;
mod browser;
mod browserAgent;
#[cfg(feature = "science")]
pub(crate) use crate::browserProtocol::{browserParameters, browserPrompt, browserToolDescription};
#[cfg(feature = "science")]
pub(crate) use browser::{BrowserTurnCall, callBrowser};
mod canvas;
pub(crate) use canvas::canvasOperations;
#[cfg(feature = "docsSession")]
mod documents;
mod exfilCard;
pub mod ffmpeg;
pub mod files;
#[cfg(feature = "harness")]
mod harnessRemote;
#[cfg(feature = "harness")]
mod harnessRemoteCaller;
#[cfg(feature = "harness")]
mod harnessRemoteCards;
#[cfg(feature = "harness")]
mod harnessRemoteFiles;
#[cfg(feature = "harness")]
mod harnessRemoteSync;
#[cfg(feature = "harness")]
mod harnessRemoteTerminal;
#[cfg(feature = "harness")]
pub(crate) use harnessRemote::{runExternal, toolkitInstructions, toolkitSpecs};
#[cfg(feature = "harness")]
pub(crate) use harnessRemoteCaller::RemoteCaller;
#[cfg(feature = "bot")]
mod fishPet;
#[cfg(feature = "bot")]
mod mailbox;
pub mod mediaGeneration;
pub mod pluginBuilder;
#[cfg(feature = "bot")]
mod permissionConnector;
#[cfg(feature = "bot")]
mod qqOfficial;
pub mod skillOperator;
pub mod webFetch;
mod webSearch;
#[cfg(feature = "work")]
pub mod notionImport;
#[cfg(feature = "work")]
pub mod workspace;

pub use files::migrateLegacyWorkspaceToolToFiles;

pub use crate::plugins::builtin::{
    BuiltinCallContext, BuiltinCatalog, BuiltinManageContext, BuiltinToolOutput, BuiltinToolPlugin,
    BuiltinToolSpec, isDisabled, isRemoved, mergeRuleDefaults,
};
pub(crate) use crate::plugins::{builtinState::isCodaBotToolHeader, hostFailure};
use crate::{
    approval::ApprovedCall,
    driver::{ApprovedExecutor, UpdateSink, toolResult},
    files::WorkspaceMode,
    interactions::PageInteractions,
    plugins::{CallKind, PluginRuntime, TrustedContext, WorkspaceAccess, toolAccess::ToolAccess},
};
use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use coda_contracts::{HostFailure, KernelToolResult};
use coda_kernel::embedded::CancellationToken;
use serde_json::{Map, Value, json};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// 各产品在编译期裁剪的唯一原生目录。外壳将同一份目录交给安装器和运行时。
const registeredBuiltinTools: &[&'static dyn BuiltinToolPlugin] = &[
    &files::FilesBuiltinToolPlugin,
    #[cfg(feature = "docsSession")]
    &documents::DocumentsBuiltinToolPlugin,
    #[cfg(feature = "work")]
    &workspace::WorkspaceBuiltinToolPlugin,
    #[cfg(feature = "work")]
    &notionImport::NotionImportPlugin,
    &ffmpeg::ffmpegPlugin,
    &mediaGeneration::mediaGenerationPlugin,
    &pluginBuilder::pluginBuilderPlugin,
    &webFetch::webFetchPlugin,
    &skillOperator::skillOperatorPlugin,
    #[cfg(feature = "harness")]
    &harnessRemote::plugin,
    &askUser::plugin,
    &browser::plugin,
    &canvas::plugin,
    &webSearch::plugin,
    #[cfg(feature = "bot")]
    &fishPet::plugin,
    &biliEyes::plugin,
    #[cfg(feature = "bot")]
    &mailbox::plugin,
    #[cfg(feature = "bot")]
    &qqOfficial::plugin,
    #[cfg(feature = "bot")]
    &permissionConnector::plugin,
];

pub const catalog: BuiltinCatalog = BuiltinCatalog::new(registeredBuiltinTools);

/// 供直接查询当前产品构建的调用方使用。
pub struct BuiltinToolRegistry;

impl BuiltinToolRegistry {
    pub fn all() -> &'static [&'static dyn BuiltinToolPlugin] {
        catalog.all()
    }

    pub fn get(id: &str) -> Option<&'static dyn BuiltinToolPlugin> {
        catalog.get(id)
    }

    pub fn contains(id: &str) -> bool {
        catalog.contains(id)
    }
}

pub fn isEnabled(dataRoot: &Path, id: &str) -> bool {
    catalog.isEnabled(dataRoot, id)
}

pub fn reconcileStartup(dataRoot: &Path, builtinDir: Option<&Path>) {
    catalog.reconcileStartup(dataRoot, builtinDir);
}

pub(crate) fn cancelledFailure() -> HostFailure {
    hostFailure(409, "CANCELLED", "工具调用已取消")
}

pub(crate) fn badRequest(message: impl Into<String>) -> HostFailure {
    hostFailure(400, "INVALID_INPUT", message)
}

pub(crate) fn forbidden(message: impl Into<String>) -> HostFailure {
    hostFailure(403, "FORBIDDEN", message)
}

pub(crate) fn makeSpec(
    name: &str,
    label: Option<&str>,
    description: &str,
    parameters: Value,
    guidelines: Vec<String>,
    executionMode: Option<&str>,
) -> BuiltinToolSpec {
    BuiltinToolSpec {
        descriptor: serde_json::from_value(json!({
            "name": name,
            "description": description,
            "parameters": parameters,
        }))
        .expect("static builtin tool descriptor"),
        guidelines,
        label: label.map(str::to_owned),
        executionMode: executionMode.map(str::to_owned),
    }
}

pub(crate) fn valueOutput(value: Value) -> Result<BuiltinToolOutput, HostFailure> {
    let res = toolResult(value).map_err(|e| hostFailure(500, "INTERNAL_ERROR", e.to_string()))?;
    Ok(BuiltinToolOutput::fromResult(res))
}

pub(crate) fn textDetailsOutput(
    text: impl Into<String>,
    details: Value,
) -> Result<BuiltinToolOutput, HostFailure> {
    valueOutput(json!({
        "content": [{ "type": "text", "text": text.into() }],
        "details": details,
    }))
}

pub(crate) fn hostFailureToResult(error: &HostFailure) -> Result<KernelToolResult> {
    toolResult(json!({
        "content": [{"type": "text", "text": format!("{} ({})", error.message, error.code.as_str())}],
        "details": {"status": error.status, "code": error.code.as_str()},
        "isError": true,
    }))
}

pub(crate) struct BuiltinToolExecutor {
    pub plugin: &'static dyn BuiltinToolPlugin,
    pub config: Arc<Map<String, Value>>,
    pub runtime: Arc<PluginRuntime>,
    pub host: Option<Arc<dyn ToolAccess>>,
    pub model: Option<Arc<crate::model::BoundModel>>,
    pub context: Arc<TrustedContext>,
    pub pages: Arc<PageInteractions>,
    pub workspaceAccess: Option<WorkspaceAccess>,
}

#[async_trait]
impl ApprovedExecutor for BuiltinToolExecutor {
    fn fileSearch(&self, name: &str) -> Option<crate::driver::FileSearch> {
        let plugin: &dyn std::any::Any = self.plugin;
        if !matches!(name, "glob" | "grep")
            || self.plugin.id() != "files"
            || !plugin.is::<files::FilesBuiltinToolPlugin>()
            || !self.context.isLocalDevice
            || !self.context.isOwner
            || self.context.restricted
            || self.context.mobile
        {
            return None;
        }
        let access = self.workspaceAccess.as_ref()?;
        Some(crate::driver::FileSearch {
            files: access.files.clone(),
            policy: access.policy.clone(),
            builtin: Some(crate::driver::BuiltinSearch {
                timeout: self.plugin.executionTimeout(name),
                onError: |error| {
                    use crate::driver::SearchError;
                    let failure = match error {
                        SearchError::BadRequest(message) => badRequest(message),
                        SearchError::Timeout => hostFailure(504, "TIMEOUT", "工具执行超时"),
                    };
                    hostFailureToResult(&failure)
                },
            }),
        })
    }

    fn effect(&self, name: &str) -> crate::driver::ToolEffect {
        use crate::driver::ToolEffect;
        match (self.plugin.id(), name) {
            ("files", _) => ToolEffect::files(name),
            ("askUser", "askUser") => ToolEffect::Session,
            _ => ToolEffect::External,
        }
    }

    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        let config = self.runtime.config();
        if !config.builtins.isEnabled(&config.dataRoot, self.plugin.id()) {
            bail!("工具已停用或卸载");
        }
        if self.plugin.id() == "files"
            && matches!(approved.name(), "write" | "edit" | "downloadImage")
        {
            if self.config.get("readOnly").and_then(Value::as_bool) == Some(true) {
                bail!("工作区已只读");
            }
            if let Some(access) = &self.workspaceAccess {
                let policy = (access.policy)()?;
                if policy.mode != WorkspaceMode::ReadWrite {
                    bail!("工作区已只读");
                }
            }
        }

        let Value::Object(args) = approved.params().clone() else {
            bail!("工具参数必须是对象");
        };

        let callCancel = CancellationToken::new();
        let capabilityConfirmer = approved.capabilityConfirmer();
        let live = Arc::new(AtomicBool::new(true));
        let guardedUpdate: UpdateSink = {
            let live = live.clone();
            Arc::new(move |part| {
                if live.load(Ordering::Acquire) {
                    update(part);
                }
            })
        };

        let ctx = BuiltinCallContext {
            pluginId: self.plugin.id(),
            trusted: &self.context,
            config: &self.config,
            dataRoot: &self.runtime.config().dataRoot,
            profile: self.runtime.profile(),
            services: self.runtime.services(),
            runtime: &self.runtime,
            host: self.host.as_deref(),
            model: self.model.as_ref(),
            pages: Some(&self.pages),
            workspaceAccess: self.workspaceAccess.as_ref(),
            callKind: CallKind::Tool,
            toolCallId: approved.toolCallId(),
            runId: approved.runId(),
            runEnd: approved.runEnd(),
            turnGuard: Some(approved.turnGuard()),
            capabilityConfirmer: Some(&capabilityConfirmer),
            update: Some(&guardedUpdate),
            cancel: callCancel.clone(),
        };

        let timeout = self.plugin.executionTimeout(approved.name());
        let timed = tokio::time::timeout(timeout, self.plugin.execute(ctx, approved.name(), args));
        tokio::pin!(timed);
        let mut stopped = false;
        let outcome = loop {
            tokio::select! {
                res = &mut timed => break res,
                _ = cancel.cancelled(), if !stopped => {
                    callCancel.cancel();
                    stopped = true;
                }
                _ = approved.cancelled(), if !stopped => {
                    callCancel.cancel();
                    stopped = true;
                }
            }
        };
        live.store(false, Ordering::Release);

        match outcome {
            _ if stopped => bail!("工具调用已取消"),
            Err(_elapsed) => {
                callCancel.cancel();
                approved.uncertain();
                let timeoutErr = hostFailure(504, "TIMEOUT", "工具执行超时");
                Ok(approved.finish(hostFailureToResult(&timeoutErr)?, false))
            }
            Ok(Ok(output)) => {
                for proof in output.answerProofs {
                    approved
                        .recordAnswer(proof)
                        .map_err(|error| anyhow!("{error}"))?;
                }
                Ok(approved.finish(output.result, false))
            }
            Ok(Err(error)) if error.code.as_str() == "CANCELLED" => bail!("工具调用已取消"),
            Ok(Err(error)) => {
                let pageReply =
                    self.plugin.id() == "canvas" && error.code.as_str() == "UPSTREAM_ERROR";
                if !pageReply
                    && (matches!(error.status, 408 | 500 | 502 | 504)
                        || error.code.as_str() == "TIMEOUT")
                {
                    approved.uncertain();
                }
                Ok(approved.finish(hostFailureToResult(&error)?, false))
            }
        }
    }
}
