//! 桌面 MCP 来源与页面控制共享同一宿主。每次执行前重取目录和目标，不复用先前列举的授权。
use super::DesktopHost;
#[cfg(feature = "science")]
use crate::science::toolBridge::{
    McpScienceWorkspaceOpener, ScienceContextParams, buildScienceToolContext, isScienceToolName,
    wrapScienceMcpResult,
};
use crate::{
    approval::{redactResult, redactSecrets},
    driver::{ApprovedExecutor, DriverFilePolicy},
    files::{FileGrant, FilePolicy, ImageOptions, WorkspaceFiles},
    interactions::{CanvasCaller, PageInteractions},
    mcpServer::{CallContext, SourceFuture, ToolSource},
    plugins::{PluginRuntime, ReadyPlugin, TrustedContext, WorkspaceAccess},
    policy::{BuiltinKind, PermissionMode, TrustedReviewContext},
    profile::Workbench,
    registry::{
        control::{ConnectionSnapshot, PageControl, PageControlCanvasCaller},
        discovery::workspaceToolOnMcp,
        mcpSource::{
            ListedTool, McpCatalog, McpCatalogListing, ReadyBuiltinMcp, makeMcpApprovedCall,
            resolveTarget, validateUpdateSettingsPatch,
        },
        skills::{listSkillResources, readSkillResource},
        tools::{
            executeRuntimeInfo, resolveCanonicalDirectory, resolveWorkspaceMode,
            validateDocumentArgs,
        },
    },
    tools::Source,
};
#[cfg(feature = "science")]
use crate::{profile::ScienceState, registry::mcpSource::matchedConnectionLease};
use anyhow::{Context, Result};
use coda_contracts::KernelToolResult;
use coda_core::lease::Leases;
use coda_kernel::embedded::CancellationToken;
#[cfg(feature = "science")]
use coda_science::{
    error::ScienceError,
    tools::{ToolCatalogMode, executeScienceTool},
};
use rmcp::{
    ErrorData,
    model::{
        CallToolResult, ContentBlock, JsonObject, ListResourcesResult, ListToolsResult,
        ReadResourceResult, Tool,
    },
};
use serde_json::{Map, Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

struct NativeMcpSource {
    desktop: Arc<DesktopHost>,
    pageControl: Arc<PageControl>,
    catalog: McpCatalog,
}

impl DesktopHost {
    /// 不单独传递目录、插件或页面连接，避免列举与执行落到不同宿主。
    pub fn mcpSource(self: &Arc<Self>) -> Option<(Arc<dyn ToolSource>, Arc<PageControl>)> {
        let pageControl = self.pageControl.clone()?;
        let source = Arc::new(NativeMcpSource {
            desktop: self.clone(),
            pageControl: pageControl.clone(),
            catalog: McpCatalog::default(),
        });
        Some((source, pageControl))
    }
}

impl NativeMcpSource {
    async fn assembleListing(&self) -> Result<McpCatalogListing> {
        let host = &self.desktop;
        self.catalog
            .assembleListing(
                &host.data,
                host.bundleTools.as_deref(),
                host.plugins.as_ref(),
                host.workbench()?,
                host.science()?,
                host.nativeMedia().is_some(),
            )
            .await
    }

    fn reviewContextFor(&self, cwd: &Path) -> Result<TrustedReviewContext> {
        let home = std::env::home_dir().context("缺少用户主目录")?;
        let mut ctx = super::catalog::reviewContext(
            &self.desktop.data,
            &self.desktop.bots,
            self.desktop.bundleTools.as_deref(),
            &self.desktop.protectedRoots,
            &home,
            cwd,
        )?;
        ctx.mode = PermissionMode::Full;
        Ok(ctx)
    }

    async fn executeListed(
        &self,
        listing: &McpCatalogListing,
        tool: &ListedTool,
        arguments: JsonObject,
        context: CallContext,
        cancel: CancellationToken,
    ) -> Result<Value, String> {
        let workbench = listing.workbench;
        let pluginError = listing.pluginError.clone();
        let name = tool.name.as_str();
        if name == "getAppState" {
            let workspaceRoot = self.desktop.data.join("workspaces");
            std::fs::create_dir_all(&workspaceRoot)
                .map_err(|e| format!("无法准备工作区根目录：{e}"))?;
            let mut out = json!({
                "connections": self.pageControl.listConnections(),
                "workspaceRoot": workspaceRoot.to_string_lossy()
            });
            if let Some(err) = pluginError {
                out["pluginError"] = json!(err);
            }
            return Ok(out);
        }

        let target = arguments
            .get("target")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let args = arguments.get("args").cloned().unwrap_or_else(|| json!({}));

        match name {
            "openProject" | "getSettings" | "updateSettings" => {
                if name == "openProject" && workbench != Workbench::Enabled {
                    return Err("工作台已关闭或尚未下载，不能打开工程".into());
                }
                if name == "openProject" {
                    let dir = args["directory"].as_str();
                    resolveCanonicalDirectory(dir)?;
                }
                if name == "updateSettings" {
                    validateUpdateSettingsPatch(&args)?;
                }
                let resolved = resolveTarget(&self.pageControl, &target, false)?;
                let Some(conn) = resolved.connection else {
                    return Err("请先打开 Coda Bot 桌面或网页".into());
                };
                let result = self
                    .pageControl
                    .callControl(
                        &conn.id,
                        Some(conn.instanceId),
                        name,
                        args,
                        None,
                        None,
                        &cancel,
                    )
                    .await?;
                Ok(if matches!(name, "getSettings" | "updateSettings") {
                    redactSecrets(&result)
                } else {
                    result
                })
            }
            "switchPanel" | "getDocument" | "openDocument" | "writeDocument" => {
                if workbench == Workbench::Missing {
                    return Err("工作台尚未下载或已删除".into());
                }
                let validated = validateDocumentArgs(name, &args).map_err(|e| e.to_string())?;
                let resolved = resolveTarget(&self.pageControl, &target, true)?;
                let Some(conn) = resolved.connection else {
                    return Err("请先打开 Coda Bot 桌面或网页".into());
                };
                let dir = resolved.directory.expect("requireDirectory");
                if name == "writeDocument" {
                    Leases::assertWrite(&dir, resolved.leaseClient.as_deref())
                        .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
                }
                let dirStr = dir.to_string_lossy().into_owned();
                let expectedCanvas = target.get("canvasId").and_then(Value::as_str);
                self.pageControl
                    .callControl(
                        &conn.id,
                        Some(conn.instanceId),
                        name,
                        validated,
                        Some(&dirStr),
                        expectedCanvas,
                        &cancel,
                    )
                    .await
            }
            "runtimeInfo" => {
                let _ = resolveTarget(&self.pageControl, &target, true)?;
                let info = executeRuntimeInfo();
                Ok(json!({
                    "content": [{ "type": "text", "text": info.to_string() }],
                    "details": info
                }))
            }
            "read" | "write" | "edit" | "ls" | "glob" | "grep" | "workspaceFiles"
                if tool.builtinPlugin.is_none() && tool.nativePlugin.is_none() =>
            {
                let resolved = resolveTarget(&self.pageControl, &target, true)?;
                let dir = resolved.directory.expect("requireDirectory");
                let mutating = matches!(name, "write" | "edit")
                    || (name == "workspaceFiles"
                        && !matches!(args["action"].as_str(), Some("list" | "readBinary")));
                if mutating {
                    Leases::assertWrite(&dir, resolved.leaseClient.as_deref())
                        .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
                }
                let clientId = resolved
                    .leaseClient
                    .unwrap_or_else(|| format!("mcp-{}", Uuid::new_v4()));
                let conf = crate::settings::readJson(&self.desktop.data, "settings.json")
                    .map_err(|e| e.to_string())?;
                let mode = resolveWorkspaceMode(
                    &self.desktop.data,
                    self.desktop.bundleTools.as_deref(),
                    &conf,
                )
                .map_err(|e| e.to_string())?;
                let openDocs = self.pageControl.openDocuments();
                let review = self.reviewContextFor(&dir).map_err(|e| e.to_string())?;
                let protected: Vec<PathBuf> = review
                    .protectedPluginPaths
                    .into_iter()
                    .map(PathBuf::from)
                    .collect();
                let builtinSkills: Vec<String> = review
                    .builtinNames
                    .get(&BuiltinKind::Skill)
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect();
                let grant = FileGrant {
                    workspace: dir,
                    clientId,
                    botStoreId: None,
                    boundWorkspace: None,
                    globalSkills: Some(self.desktop.data.join("skills")),
                    userHome: std::env::home_dir(),
                    restricted: false,
                };
                let toolName = name.to_owned();
                let result = tokio::task::spawn_blocking(move || {
                    let files = WorkspaceFiles::open(grant)?;
                    let policy = FilePolicy {
                        mode,
                        protectedPaths: &protected,
                        openDocuments: &openDocs,
                        builtinSkills: &builtinSkills,
                    };
                    if toolName == "workspaceFiles" {
                        files.executeWorkspaceFiles(&args, &policy, &cancel)
                    } else {
                        files.execute(&toolName, &args, &policy, &ImageOptions::default(), &cancel)
                    }
                })
                .await
                .map_err(|e| e.to_string())??;
                if name == "workspaceFiles" {
                    Ok(redactSecrets(&result))
                } else {
                    let parsed: KernelToolResult =
                        crate::driver::toolResult(result).map_err(|e| e.to_string())?;
                    serde_json::to_value(redactResult(parsed)).map_err(|e| e.to_string())
                }
            }
            "listAppOperations" => {
                let obj = args.as_object().ok_or("参数必须是对象")?;
                for key in obj.keys() {
                    if key != "name" {
                        return Err(format!("不支持的参数：{key}"));
                    }
                }
                let filter = obj.get("name").and_then(Value::as_str);
                Ok(crate::registry::operations::listAppOperationsResult(filter))
            }
            "appOperation" => {
                let obj = args.as_object().ok_or("参数必须是对象")?;
                for key in obj.keys() {
                    if !matches!(key.as_str(), "name" | "parameters") {
                        return Err(format!("不支持的参数：{key}"));
                    }
                }
                let opName = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or("缺少参数 name")?;
                let opParams = obj.get("parameters").cloned().unwrap_or_else(|| json!({}));
                let Some(router) = self.desktop.operationRouter() else {
                    return Err("应用操作路由尚未就绪".to_owned());
                };
                let needsDir = matches!(
                    opName,
                    "listAgentSessions"
                        | "createAgentSession"
                        | "getAgentSession"
                        | "renameAgentSession"
                );
                let (agentDirectory, lease) = if needsDir {
                    let resolved = resolveTarget(&self.pageControl, &target, true)?;
                    let dir = resolved.directory.expect("requireDirectory");
                    Leases::assertWrite(&dir, resolved.leaseClient.as_deref())
                        .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
                    (
                        Some(dir.to_string_lossy().into_owned()),
                        resolved.leaseClient,
                    )
                } else {
                    (None, None)
                };
                crate::registry::operations::executeAppOperation(
                    &router,
                    &self.pageControl,
                    opName,
                    opParams,
                    agentDirectory,
                    crate::dispatch::RequestSource::Local,
                    true,
                    lease.as_deref(),
                    &cancel,
                )
                .await
                .map_err(|e| e.to_string())
            }
            "runTeam" => {
                let resolved = resolveTarget(&self.pageControl, &target, true)?;
                let dir = resolved.directory.expect("requireDirectory");
                Leases::assertWrite(&dir, resolved.leaseClient.as_deref())
                    .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
                let expectedCanvas = target.get("canvasId").and_then(Value::as_str);
                let hostTools: Vec<String> = listing
                    .tools
                    .iter()
                    .filter(|t| t.source != Source::Mcp)
                    .map(|t| t.name.clone())
                    .collect();
                let policy = self.catalog.policy().map_err(|e| e.to_string())?;
                let out = self
                    .desktop
                    .runTeamFromMcp(
                        &dir,
                        resolved.leaseClient.as_deref(),
                        resolved.connection.as_ref(),
                        expectedCanvas,
                        hostTools,
                        args,
                        policy,
                        &cancel,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(redactSecrets(&out))
            }
            "runAgent" => {
                let resolved = resolveTarget(&self.pageControl, &target, true)?;
                let dir = resolved.directory.expect("requireDirectory");
                Leases::assertWrite(&dir, resolved.leaseClient.as_deref())
                    .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
                let expectedCanvas = target.get("canvasId").and_then(Value::as_str);
                let prompt = args["prompt"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or("prompt 不能为空")?
                    .to_owned();
                let modelId = args["modelId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("modelId 不能为空")?
                    .to_owned();
                let sessionFile = args
                    .get("sessionFile")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let thinkingLevel = args
                    .get("thinkingLevel")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let out = self
                    .desktop
                    .runAgentFromMcp(
                        &dir,
                        resolved.leaseClient.as_deref(),
                        resolved.connection.as_ref(),
                        expectedCanvas,
                        prompt,
                        modelId,
                        sessionFile,
                        thinkingLevel,
                        &cancel,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(redactSecrets(&out))
            }
            #[cfg(feature = "science")]
            name if isScienceToolName(name) => {
                self.executeScienceMcp(name, &target, args, &context, &cancel)
                    .await
            }
            _ => {
                // 原生内置工具（R3）与原生 v2 插件（N2-A）优先直接执行；其余仍留在媒体注册表的工具经原生媒体执行器处理。
                if let Some(builtin) = &tool.builtinPlugin
                    && let Some(runtime) = &self.desktop.plugins
                {
                    if !runtime
                        .config()
                        .builtins
                        .isEnabled(&self.desktop.data, builtin.plugin.id())
                    {
                        return Err("工具已禁用或未安装".to_owned());
                    }
                    if builtin.plugin.id() == "harnessRemote" {
                        return Err("对外 MCP 不开放远程 VPS 工具".to_owned());
                    }
                    let isCollabWorkspace = builtin.plugin.id() == "workspace";
                    if isCollabWorkspace && !workspaceToolOnMcp(name) {
                        return Err("对外 MCP 不开放该协作空间工具".to_owned());
                    }
                    let resolved = resolveTarget(&self.pageControl, &target, !isCollabWorkspace)?;
                    let dir = if isCollabWorkspace {
                        resolved
                            .directory
                            .unwrap_or_else(|| self.desktop.data.clone())
                    } else {
                        resolved.directory.expect("requireDirectory")
                    };
                    let isReadOnlyCall = isCollabWorkspace
                        || (builtin.plugin.id() == "files"
                            && matches!(name, "read" | "ls" | "glob" | "grep"))
                        || (builtin.plugin.id() == "mediaGeneration"
                            && matches!(
                                name,
                                "listMediaModels"
                                    | "getMediaStatus"
                                    | "getMusicStatus"
                                    | "getMusicConnection"
                                    | "listMusicWorks"
                                    | "getMusicUpload"
                            ));
                    if !isReadOnlyCall {
                        Leases::assertWrite(&dir, resolved.leaseClient.as_deref())
                            .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
                    }
                    return self
                        .executeMcpPluginCall(
                            runtime,
                            McpPluginTarget::Builtin(builtin),
                            name,
                            &dir,
                            workbench,
                            resolved.connection.as_ref(),
                            target.get("canvasId").and_then(Value::as_str),
                            resolved.leaseClient,
                            args,
                            &context,
                            &cancel,
                        )
                        .await;
                }
                if let Some(plugin) = &tool.nativePlugin
                    && let Some(runtime) = &self.desktop.plugins
                {
                    let resolved = resolveTarget(&self.pageControl, &target, true)?;
                    let dir = resolved.directory.expect("requireDirectory");
                    let workspaceReadOnly = plugin.builtin
                        && plugin.id == "files"
                        && matches!(name, "read" | "ls" | "glob" | "grep");
                    if !workspaceReadOnly {
                        Leases::assertWrite(&dir, resolved.leaseClient.as_deref())
                            .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
                    }
                    return self
                        .executeMcpPluginCall(
                            runtime,
                            McpPluginTarget::Native(plugin),
                            name,
                            &dir,
                            workbench,
                            resolved.connection.as_ref(),
                            target.get("canvasId").and_then(Value::as_str),
                            resolved.leaseClient,
                            args,
                            &context,
                            &cancel,
                        )
                        .await;
                }
                if tool.source == Source::Plugin("mediaGeneration".into())
                    && let Some(tasks) = self.desktop.nativeMedia()
                {
                    let resolved = resolveTarget(&self.pageControl, &target, true)?;
                    let dir = resolved.directory.expect("requireDirectory");
                    if !matches!(
                        name,
                        "listMediaModels"
                            | "getMediaStatus"
                            | "getMusicStatus"
                            | "getMusicConnection"
                            | "listMusicWorks"
                            | "getMusicUpload"
                    ) {
                        Leases::assertWrite(&dir, resolved.leaseClient.as_deref())
                            .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
                    }
                    let conf = crate::settings::readJson(&self.desktop.data, "settings.json")
                        .unwrap_or_else(|_| json!({}));
                    let perms = crate::registry::media::MediaPermissions::fromConf(&conf);
                    let out = crate::registry::media::executeMediaTool(
                        tasks, &dir, false, true, perms, name, &args, &cancel,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    return serde_json::to_value(redactResult(out)).map_err(|e| e.to_string());
                }
                Err("工具已禁用，或缺少原生执行器，请重新读取工具列表".to_owned())
            }
        }
    }

    #[cfg(feature = "science")]
    async fn executeScienceMcp(
        &self,
        name: &str,
        target: &Value,
        mut args: Value,
        context: &CallContext,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        let science = self.desktop.science().map_err(|e| e.to_string())?;
        if science == ScienceState::Missing {
            return Err("Coda for Science 模块尚未下载或已删除".into());
        }
        if name == "openScienceProject" && science != ScienceState::Enabled {
            return Err("Coda for Science 模块已在设置中关闭，不能打开科研工作区".into());
        }

        let targetObj = target.as_object();
        let targetDirStr = targetObj
            .and_then(|m| m.get("directory"))
            .and_then(Value::as_str);

        let mut targetWs: Option<PathBuf> = None;
        let mut leaseClient: Option<String> = None;
        let mut opener: Option<Arc<dyn coda_science::tools::ScienceWorkspaceOpener>> = None;

        match name {
            "openScienceProject" => {
                let resolved = resolveTarget(&self.pageControl, target, false)?;
                let Some(conn) = resolved.connection else {
                    return Err("请先打开 Coda Bot 桌面或网页".into());
                };
                let argDir = args
                    .get("directory")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let dir = resolveCanonicalDirectory(argDir.or(targetDirStr))?;
                if let Some(obj) = args.as_object_mut() {
                    obj.insert(
                        "directory".into(),
                        json!(dir.to_string_lossy().into_owned()),
                    );
                }
                opener = Some(Arc::new(McpScienceWorkspaceOpener {
                    pageControl: self.pageControl.clone(),
                    connectionId: conn.id,
                    instanceId: conn.instanceId,
                }));
                targetWs = Some(dir);
            }
            "scienceKnowledge" | "scienceManuscript" | "runScienceFigure"
            | "scienceOcrWorkflow" => {
                let statusOnly = name == "scienceOcrWorkflow"
                    && args.get("action").and_then(Value::as_str) == Some("status");
                if statusOnly {
                    let _ = resolveTarget(&self.pageControl, target, false)?;
                } else {
                    let argDir = args
                        .get("directory")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    let (dir, resolvedLease) = if let Some(ref d) = argDir {
                        let canon = resolveCanonicalDirectory(Some(d))?;
                        let mut targetWithDir = target.clone();
                        if let Some(obj) = targetWithDir.as_object_mut() {
                            obj.insert(
                                "directory".into(),
                                json!(canon.to_string_lossy().into_owned()),
                            );
                        }
                        let res = resolveTarget(&self.pageControl, &targetWithDir, false)?;
                        let lc = matchedConnectionLease(res.connection.as_ref(), &canon);
                        (canon, lc)
                    } else {
                        let res = resolveTarget(&self.pageControl, target, true)?;
                        let canon = res.directory.expect("requireDirectory");
                        if let Some(obj) = args.as_object_mut() {
                            obj.insert(
                                "directory".into(),
                                json!(canon.to_string_lossy().into_owned()),
                            );
                        }
                        (canon, res.leaseClient)
                    };
                    let mutating = (name == "scienceKnowledge"
                        && matches!(
                            args.get("action").and_then(Value::as_str),
                            Some("saveCard" | "importPaper")
                        ))
                        || (name == "scienceManuscript"
                            && matches!(
                                args.get("action").and_then(Value::as_str),
                                Some("proposeEdit" | "create")
                            ))
                        || (name == "runScienceFigure"
                            && matches!(
                                args.get("action").and_then(Value::as_str),
                                None | Some("run" | "rollback")
                            ))
                        || (name == "scienceOcrWorkflow"
                            && matches!(
                                args.get("action").and_then(Value::as_str),
                                Some("run" | "export")
                            ));
                    if mutating {
                        Leases::assertWrite(&dir, resolvedLease.as_deref())
                            .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
                    }
                    targetWs = Some(dir);
                    leaseClient = resolvedLease;
                }
            }
            "createScienceProject" => {
                let resolved = resolveTarget(&self.pageControl, target, false)?;
                if let Some(raw) = args
                    .get("directory")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let p = Path::new(raw);
                    if !p.is_absolute() {
                        return Err("directory 必须是绝对路径".into());
                    }
                    if p.exists() {
                        let canon = resolveCanonicalDirectory(Some(raw))?;
                        let lc = matchedConnectionLease(resolved.connection.as_ref(), &canon);
                        Leases::assertWrite(&canon, lc.as_deref())
                            .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
                        leaseClient = lc;
                    }
                }
            }
            "literatureFeed" => {
                let resolved = resolveTarget(&self.pageControl, target, false)?;
                let argDir = args
                    .get("directory")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or(targetDirStr);
                if let Some(raw) = argDir {
                    let canon = resolveCanonicalDirectory(Some(raw))?;
                    if let Some(obj) = args.as_object_mut() {
                        obj.insert(
                            "directory".into(),
                            json!(canon.to_string_lossy().into_owned()),
                        );
                    }
                    let lc = matchedConnectionLease(resolved.connection.as_ref(), &canon);
                    if args
                        .get("markSeen")
                        .and_then(Value::as_bool)
                        .unwrap_or(true)
                    {
                        Leases::assertWrite(&canon, lc.as_deref())
                            .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
                    }
                    targetWs = Some(canon);
                    leaseClient = lc;
                }
            }
            _ => {
                let _ = resolveTarget(&self.pageControl, target, false)?;
            }
        }

        let reviewDir = targetWs.as_deref().unwrap_or(&self.desktop.data);
        let review = self
            .reviewContextFor(reviewDir)
            .map_err(|e| e.to_string())?;
        let policy = self.catalog.policy().map_err(|e| e.to_string())?;
        let sessionId = format!("mcp:{}", context.sessionId);
        let runId = Uuid::new_v4().to_string();
        let (_approval, approved) = makeMcpApprovedCall(
            policy, review, sessionId, runId, name, args, science, cancel,
        )
        .await
        .map_err(|e| e.to_string())?;

        let outbound = self.desktop.scienceOutbound().map_err(|e| e.to_string())?;
        let approvedParams = approved.params();
        let visionModelId = approvedParams
            .get("visionModelId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let ctx = buildScienceToolContext(ScienceContextParams {
            dataRoot: self.desktop.data.clone(),
            workspace: targetWs,
            clientId: leaseClient,
            outbound: Some(outbound),
            model: self.desktop.model(),
            memory: Some(self.desktop.memory().as_ref()),
            localOwner: true,
            relayIdentity: None,
            visionModelId,
            resolveDirectory: Some(Arc::new(|raw: &str| {
                resolveCanonicalDirectory(Some(raw)).map_err(ScienceError::forbidden)
            })),
            openWorkspaceHandler: opener,
        })
        .await
        .map_err(|e| e.message)?;

        let result = executeScienceTool(&ctx, ToolCatalogMode::Mcp, name, approvedParams, cancel)
            .await
            .map_err(|e| e.message)?;
        wrapScienceMcpResult(redactSecrets(&result))
    }

    #[allow(clippy::too_many_arguments)]
    async fn executeMcpPluginCall(
        &self,
        runtime: &Arc<PluginRuntime>,
        targetPlugin: McpPluginTarget<'_>,
        name: &str,
        directory: &Path,
        workbench: Workbench,
        connection: Option<&ConnectionSnapshot>,
        expectedCanvasId: Option<&str>,
        leaseClient: Option<String>,
        args: Value,
        context: &CallContext,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        let sessionId = format!("mcp:{}", context.sessionId);
        let runId = Uuid::new_v4().to_string();
        let clientId = leaseClient.unwrap_or_else(|| format!("mcp-{}", Uuid::new_v4()));
        let accountScope = if self.desktop.plugins.is_some() {
            crate::plugins::currentAccountScope(self.desktop.account().map(Arc::as_ref)).await
        } else {
            None
        };
        let trusted = Arc::new(TrustedContext {
            sessionId: sessionId.clone(),
            workspace: Some(directory.to_path_buf()),
            workspaceId: Some(directory.to_string_lossy().into_owned()),
            codaId: None,
            leaseClient: Some(clientId.clone()),
            isOwner: true,
            isLocalDevice: true,
            restricted: false,
            mobile: false,
            accountScope,
        });
        let isBuiltin = match targetPlugin {
            McpPluginTarget::Builtin(_) => true,
            McpPluginTarget::Native(plugin) => plugin.builtin,
        };
        // 为对外 MCP 调用的所有原生插件挂上与本次已解析目录、租约、打开文档和受保护路径一致的
        // WorkspaceAccess，并按已连接页面装配 PageControl 画布通道（无主人提问通道，非空能力安装与 askUser 仍拒绝）。
        // 仅对随包内置插件传 userHome（用于展开 ~），第三方插件不暴露宿主主目录。
        let grant = FileGrant {
            workspace: directory.to_path_buf(),
            clientId,
            botStoreId: None,
            boundWorkspace: None,
            globalSkills: Some(self.desktop.data.join("skills")),
            userHome: isBuiltin.then(std::env::home_dir).flatten(),
            restricted: false,
        };
        let files = Arc::new(WorkspaceFiles::open(grant)?);
        let data = self.desktop.data.clone();
        let bots = self.desktop.bots.clone();
        let bundleTools = self.desktop.bundleTools.clone();
        let protectedRoots = self.desktop.protectedRoots.clone();
        let pageControl = self.pageControl.clone();
        let dir = directory.to_path_buf();
        let policyFn = Arc::new(move || {
            let conf = crate::settings::readJson(&data, "settings.json")?;
            let mode = resolveWorkspaceMode(&data, bundleTools.as_deref(), &conf)?;
            let home = std::env::home_dir().context("缺少用户主目录")?;
            let review = super::catalog::reviewContext(
                &data,
                &bots,
                bundleTools.as_deref(),
                &protectedRoots,
                &home,
                &dir,
            )?;
            Ok(DriverFilePolicy {
                mode,
                protectedPaths: review
                    .protectedPluginPaths
                    .into_iter()
                    .map(PathBuf::from)
                    .collect(),
                openDocuments: pageControl.openDocuments(),
                builtinSkills: review
                    .builtinNames
                    .get(&BuiltinKind::Skill)
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect(),
            })
        });
        let workspaceAccess = Some(WorkspaceAccess {
            files,
            policy: policyFn,
            vision: false,
        });
        let canvasCaller = connection
            .filter(|_| workbench != Workbench::Missing)
            .map(|conn| {
                Arc::new(PageControlCanvasCaller {
                    control: self.pageControl.clone(),
                    connectionId: conn.id.clone(),
                    instanceId: conn.instanceId,
                    directory: directory.to_string_lossy().into_owned(),
                    canvasId: expectedCanvasId.map(str::to_owned),
                }) as Arc<dyn CanvasCaller>
            });
        let pages = Arc::new(PageInteractions {
            canvasCaller,
            ..Default::default()
        });
        let executor: Arc<dyn ApprovedExecutor> = match targetPlugin {
            McpPluginTarget::Builtin(builtin) => {
                Arc::new(crate::builtinTools::BuiltinToolExecutor {
                    plugin: builtin.plugin,
                    config: builtin.config.clone(),
                    runtime: runtime.clone(),
                    host: Some(self.desktop.clone()),
                    model: None,
                    context: trusted,
                    pages,
                    workspaceAccess,
                })
            }
            McpPluginTarget::Native(plugin) => {
                runtime.executor(plugin, trusted, pages, workspaceAccess)
            }
        };
        let review = self
            .reviewContextFor(directory)
            .map_err(|e| e.to_string())?;
        let policy = self.catalog.policy().map_err(|e| e.to_string())?;
        let science = self.desktop.science().map_err(|e| e.to_string())?;
        let (_approval, approved) = makeMcpApprovedCall(
            policy, review, sessionId, runId, name, args, science, cancel,
        )
        .await
        .map_err(|e| e.to_string())?;
        let out = executor
            .execute(approved, cancel.clone(), Arc::new(|_| {}))
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_value(redactResult(out)).map_err(|e| e.to_string())
    }
}

enum McpPluginTarget<'a> {
    Builtin(&'a ReadyBuiltinMcp),
    Native(&'a ReadyPlugin),
}

impl ToolSource for NativeMcpSource {
    fn listTools(&self, _context: CallContext) -> SourceFuture<'_, ListToolsResult> {
        Box::pin(async move {
            let listing = self
                .assembleListing()
                .await
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
            let mut tools = Vec::with_capacity(listing.tools.len());
            for item in listing.tools {
                let mut schemaObj = match item.inputSchema {
                    Value::Object(map) => map,
                    _ => Map::new(),
                };
                schemaObj.insert("type".into(), json!("object"));
                let tool = Tool::new(item.name, item.description, Arc::new(schemaObj));
                tools.push(tool);
            }
            Ok(ListToolsResult {
                tools,
                ..Default::default()
            })
        })
    }

    fn callTool(
        &self,
        name: String,
        arguments: JsonObject,
        context: CallContext,
    ) -> SourceFuture<'_, CallToolResult> {
        Box::pin(async move {
            // future 被丢弃即取消在途工具调用。
            let cancel = CancellationToken::new();
            struct DropCancel(CancellationToken);
            impl Drop for DropCancel {
                fn drop(&mut self) {
                    self.0.cancel();
                }
            }
            let _cancelOnDrop = DropCancel(cancel.clone());

            let listing = self
                .assembleListing()
                .await
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
            let Some(tool) = listing.tools.iter().find(|t| t.name == name) else {
                return Err(ErrorData::invalid_params(
                    format!("工具不存在或已停用：{name}"),
                    None,
                ));
            };

            // 参数校验失败返回 `isError: true`。
            let argsValue = Value::Object(arguments.clone());
            if let Ok(validator) = jsonschema::draft7::new(&tool.inputSchema)
                && let Err(err) = validator.validate(&argsValue)
            {
                return Ok(CallToolResult::error(vec![ContentBlock::text(
                    err.to_string(),
                )]));
            }
            if tool.wrapped {
                if let Some(target) = arguments.get("target")
                    && let Some(connId) = target.get("connectionId").and_then(Value::as_str)
                    && Uuid::parse_str(connId).is_err()
                {
                    return Ok(CallToolResult::error(vec![ContentBlock::text(
                        "target.connectionId 必须是有效的 UUID",
                    )]));
                }
                if !arguments.get("args").is_some_and(Value::is_object) {
                    return Ok(CallToolResult::error(vec![ContentBlock::text(
                        "缺少有效的 args 对象",
                    )]));
                }
            }

            match self
                .executeListed(&listing, tool, arguments, context, cancel)
                .await
            {
                Ok(value) => Ok(crate::mcpServer::toMcpCallToolResult(value)),
                Err(msg) => Ok(CallToolResult::error(vec![ContentBlock::text(msg)])),
            }
        })
    }

    fn listResources(&self, _context: CallContext) -> SourceFuture<'_, ListResourcesResult> {
        Box::pin(async move {
            let data = self.desktop.data.clone();
            #[cfg_attr(not(feature = "work"), allow(unused_mut))]
            let mut result = tokio::task::spawn_blocking(move || listSkillResources(&data))
                .await
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))??;
            #[cfg(feature = "work")]
            if self.desktop.workbench().unwrap_or(Workbench::Missing) != Workbench::Missing {
                let mut res = rmcp::model::Resource::new(
                    "coda://workspace/ops-kb-skill",
                    "workspace/ops-kb-skill",
                );
                res.description =
                    Some("Coda for Work 运维知识库提案规范、格式模板与脱敏红线".into());
                res.mime_type = Some("text/markdown".into());
                result.resources.push(res);
            }
            Ok(result)
        })
    }

    fn readResource(
        &self,
        uri: String,
        _context: CallContext,
    ) -> SourceFuture<'_, ReadResourceResult> {
        Box::pin(async move {
            #[cfg(feature = "work")]
            if uri == "coda://workspace/ops-kb-skill" {
                if self.desktop.workbench().unwrap_or(Workbench::Missing) == Workbench::Missing {
                    return Err(ErrorData::resource_not_found(
                        "Coda for Work 模块尚未下载或已删除",
                        None,
                    ));
                }
                return Ok(rmcp::model::ReadResourceResult::new(vec![
                    rmcp::model::ResourceContents::TextResourceContents {
                        uri,
                        mime_type: Some("text/markdown".into()),
                        text: coda_work::opsKbSkillMarkdown().to_owned(),
                        meta: None,
                    },
                ]));
            }
            let data = self.desktop.data.clone();
            tokio::task::spawn_blocking(move || readSkillResource(&data, &uri))
                .await
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        })
    }
}
