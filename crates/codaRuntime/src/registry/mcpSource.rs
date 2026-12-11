//! 对外 `/mcp` 的原生 `ToolSource`（取代 N3-B 的 `BunSource`）。
//!
//! 与 Coda/Work 原生回合共用同一份 `ToolCatalog`、`registry::tools`、Work 三态、页面控制与权限/脱敏规则。
//! - 列举时固定 `includeMcp = false`，外部 MCP 永不出现在对外列举中；
//! - 插件损坏或 Bun 离线时仍保留独立管理工具（`getAppState`、`openProject`、`getSettings`、`updateSettings`、文档工具、`listAppOperations`、`appOperation`、`runAgent`），并由 `getAppState` 报告 `pluginError`；
//! - 调用时重核页面连接/revision、活动目录、工作区租约、Work 三态与打开文档保护，并对返回统一脱敏。
use super::{
    control::{ConnectionSnapshot, PageControl, PageControlCanvasCaller, sameDirectory},
    skills::{listSkillResources, readSkillResource},
    teams::listEnabledTeams,
    tools::{
        executeRuntimeInfo, mcpIndependentDescriptors, registrationFromRaw,
        resolveCanonicalDirectory, runtimeInfoDescriptor, validateDocumentArgs,
        workspaceFilesDescriptor, wrapMcpSchema,
    },
};
use crate::{
    approval::{ApprovedCall, ApprovalHost, ApprovalOptions, ToolCall, TurnApproval, redactResult, redactSecrets},
    desktop::DesktopHost,
    driver::{ApprovedExecutor, DriverFilePolicy},
    files::{
        FileGrant, FilePolicy, ImageOptions, OwnedFilePolicy, WorkspaceFiles, WorkspaceMode,
    },
    interactions::{CanvasCaller, PageInteractions},
    mcpServer::{CallContext, SourceFuture, ToolSource},
    plugins::{NativeState, PluginRuntime, ReadyPlugin, TrustedContext, WorkspaceAccess},
    policy::{BotPolicy, BuiltinKind, PermissionMode, TrustedReviewContext},
    profile::{Entry, Platform, Profile, ScienceState, Workbench},
    tools::{PluginState, Registration, RunTarget, Source, ToolCatalog},
};
#[cfg(feature = "science")]
use crate::science::toolBridge::{
    McpScienceWorkspaceOpener, ScienceContextParams, buildScienceToolContext,
    isScienceToolName, wrapScienceMcpResult,
};
use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use coda_contracts::KernelToolResult;
use coda_core::lease::Leases;
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::Cancellation;
#[cfg(feature = "science")]
use coda_science::{
    error::ScienceError,
    tools::{ToolCatalogMode, executeScienceTool, scienceMcpDescriptors},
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
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

/// 协作空间工具是否在本机 `/mcp` 开放：以唯一工具目录（`coda_work::toolCatalog`）的出口为准，
/// 只在 Coda 对话里用的工具（CF 预检 / 部署、页面跳转）不开放（设计 workWorkspaceToolkitDesign §5.3）。
#[cfg(feature = "work")]
fn workspaceToolOnMcp(name: &str) -> bool {
    coda_work::workspaceToolSpec(name).is_some_and(|spec| spec.openIn(coda_work::WorkspaceToolCatalogMode::LocalMcp))
}

#[cfg(not(feature = "work"))]
fn workspaceToolOnMcp(_name: &str) -> bool {
    false
}

pub struct NativeMcpSource {
    data: PathBuf,
    bots: PathBuf,
    bundleTools: Option<PathBuf>,
    protectedRoots: Vec<PathBuf>,
    pageControl: Arc<PageControl>,
    plugins: Option<Arc<PluginRuntime>>,
    desktop: Arc<DesktopHost>,
    policy: parking_lot::Mutex<Option<Arc<BotPolicy>>>,
}

#[derive(Clone)]
struct ReadyBuiltinMcp {
    plugin: &'static dyn crate::builtinTools::BuiltinToolPlugin,
    config: Arc<Map<String, Value>>,
}

struct ListedTool {
    name: String,
    source: Source,
    description: String,
    inputSchema: Value,
    wrapped: bool,
    nativePlugin: Option<ReadyPlugin>,
    builtinPlugin: Option<ReadyBuiltinMcp>,
}

struct McpCatalogListing {
    workbench: Workbench,
    tools: Vec<ListedTool>,
    pluginError: Option<String>,
}

struct ResolvedTarget {
    connection: Option<ConnectionSnapshot>,
    directory: Option<PathBuf>,
    leaseClient: Option<String>,
}

#[cfg(feature = "science")]
fn matchedConnectionLease(conn: Option<&ConnectionSnapshot>, canon: &Path) -> Option<String> {
    let conn = conn?;
    let connDir = conn
        .state
        .directory
        .as_deref()
        .and_then(|d| coda_core::path::canonicalizePath(Path::new(d)).ok())?;
    (coda_core::path::isSameOrWithinPath(&connDir, canon)
        && coda_core::path::isSameOrWithinPath(canon, &connDir))
    .then(|| conn.leaseClient.clone())
    .flatten()
}

impl NativeMcpSource {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        data: PathBuf,
        bots: PathBuf,
        bundleTools: Option<PathBuf>,
        protectedRoots: Vec<PathBuf>,
        pageControl: Arc<PageControl>,
        plugins: Option<Arc<PluginRuntime>>,
        desktop: Arc<DesktopHost>,
    ) -> Arc<Self> {
        Arc::new(Self {
            data,
            bots,
            bundleTools,
            protectedRoots,
            pageControl,
            plugins,
            desktop,
            policy: parking_lot::Mutex::new(None),
        })
    }

    fn policy(&self) -> Result<Arc<BotPolicy>> {
        let mut slot = self.policy.lock();
        if let Some(existing) = slot.as_ref() {
            return Ok(existing.clone());
        }
        let started = Arc::new(BotPolicy::start()?);
        *slot = Some(started.clone());
        Ok(started)
    }

    fn reviewContextFor(&self, cwd: &Path) -> Result<TrustedReviewContext> {
        let home = std::env::home_dir().context("缺少用户主目录")?;
        let mut ctx = crate::desktop::catalog::reviewContext(
            &self.data,
            &self.bots,
            self.bundleTools.as_deref(),
            &self.protectedRoots,
            &home,
            cwd,
        )?;
        ctx.mode = PermissionMode::Full;
        Ok(ctx)
    }

    fn workspaceMode(&self, conf: &Value) -> Result<WorkspaceMode> {
        resolveWorkspaceMode(&self.data, self.bundleTools.as_deref(), conf)
    }

    /// 组装对外 MCP 的权威工具清单：与 Coda/Work 共用 `ToolCatalog` 与 `tools::mcpTools`。
    async fn assembleListing(&self, _cancel: &CancellationToken) -> Result<McpCatalogListing> {
        let workbench = self.desktop.workbench()?;
        let science = self.desktop.science()?;
        let profile = Profile::new(Platform::Desktop, Entry::Mcp, workbench, false)
            .withScience(science);
        let conf = crate::desktop::readJson(&self.data, "settings.json")?;
        let mode = self.workspaceMode(&conf)?;

        let mut catalog = ToolCatalog::default();
        if mode != WorkspaceMode::Unavailable {
            catalog.plugins.insert(
                "files".into(),
                PluginState::Ready {
                    prompt: String::new(),
                    readOnly: mode == WorkspaceMode::ReadOnly,
                    builtin: true,
                },
            );
        }

        // 1. 独立 MCP 管理工具（即使插件损坏或 Bun 未连接，也必须保留）。
        for raw in mcpIndependentDescriptors(workbench) {
            catalog
                .tools
                .push(registrationFromRaw(Source::Mcp, &raw)?);
        }
        #[cfg(feature = "science")]
        if science != ScienceState::Missing {
            for desc in scienceMcpDescriptors() {
                let raw = serde_json::to_value(desc)?;
                catalog
                    .tools
                    .push(registrationFromRaw(Source::Mcp, &raw)?);
            }
        }

        // 2. 原生内置工具（`BuiltinToolRegistry`）与 N2 原生插件（如已启用）。先对账原生实现，避免 `workspace` 与 N1-F 静态文件工具重复登记。
        let mut owned = BTreeSet::new();
        let mut nativePlugins = BTreeMap::<String, ReadyPlugin>::new();
        let mut builtinPlugins = BTreeMap::<String, ReadyBuiltinMcp>::new();
        let mut nativeWorkspace = false;
        if self.plugins.is_some() {
            for &plugin in crate::builtinTools::BuiltinToolRegistry::all() {
                let id = plugin.id();
                if id == "workspace" && workbench == Workbench::Missing {
                    continue;
                }
                if id == "files" {
                    nativeWorkspace = true;
                }
                owned.insert(id.to_owned());
                // 远程 VPS 原生工具与纯界面 Notion 导入插件不对外 MCP 暴露。
                if matches!(id, "harnessRemote" | "notionImport") {
                    continue;
                }
                match crate::builtinTools::isRemoved(&self.data, id) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(message) => {
                        catalog
                            .plugins
                            .insert(id.to_owned(), PluginState::Failed(message));
                        continue;
                    }
                }
                match crate::builtinTools::isDisabled(&self.data, id) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(message) => {
                        catalog
                            .plugins
                            .insert(id.to_owned(), PluginState::Failed(message));
                        continue;
                    }
                }
                let merged = crate::builtinTools::mergeRuleDefaults(
                    &plugin.configRules(),
                    conf.pointer(&format!("/toolConfigs/{id}")),
                );
                let state = match plugin.validateConfig(merged) {
                    Err(message) => PluginState::Failed(message),
                    Ok(validated) => {
                        let readOnly = id == "files"
                            && validated
                                .get("readOnly")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                        let configArc = Arc::new(validated);
                        let ready = ReadyBuiltinMcp {
                            plugin,
                            config: configArc.clone(),
                        };
                        for spec in plugin.describeTools(&configArc) {
                            if id == "workspace" && !workspaceToolOnMcp(spec.descriptor.name.as_str()) {
                                continue;
                            }
                            builtinPlugins.insert(spec.descriptor.name.to_string(), ready.clone());
                            catalog.tools.push(Registration {
                                source: Source::Plugin(id.to_owned()),
                                descriptor: spec.descriptor,
                                guidelines: spec.guidelines,
                            });
                        }
                        PluginState::Ready {
                            prompt: plugin.prompt().to_owned(),
                            readOnly,
                            builtin: true,
                        }
                    }
                };
                catalog.plugins.insert(id.to_owned(), state);
            }
        }
        if let Some(runtime) = &self.plugins {
            for item in runtime.snapshot(&conf, None).await {
                if item.id == "files" {
                    nativeWorkspace = true;
                }
                owned.insert(item.id.clone());
                let state = match item.state {
                    NativeState::Failed(message) => PluginState::Failed(message),
                    NativeState::Ready(plugin) => {
                        let state = PluginState::Ready {
                            prompt: plugin.prompt.clone(),
                            readOnly: plugin.readOnly,
                            builtin: plugin.builtin,
                        };
                        for desc in &plugin.tools {
                            nativePlugins.insert(desc.name.to_string(), (*plugin).clone());
                            catalog.tools.push(Registration {
                                source: Source::Plugin(plugin.id.clone()),
                                descriptor: desc.clone(),
                                guidelines: vec![],
                            });
                        }
                        state
                    }
                };
                catalog.plugins.insert(item.id, state);
            }
        }

        // 3. 原生文件工具（仅在 workspace 未被 v2 插件接管时登记）、原生媒体工具（仅 N4-E1 开启且未由 v2 插件接管时）与原生宿主工具。
        if !nativeWorkspace {
            for raw in mode.descriptors() {
                catalog
                    .tools
                    .push(registrationFromRaw(Source::Plugin("files".into()), &raw)?);
            }
        }
        if !owned.contains("mediaGeneration")
            && crate::media::defaultNativeMedia().is_some()
            && crate::registry::media::isMediaPluginEnabled(
                &self.data,
                self.bundleTools.as_deref(),
                &conf,
            )
        {
            owned.insert("mediaGeneration".into());
            catalog.plugins.insert(
                "mediaGeneration".into(),
                PluginState::Ready {
                    prompt: String::new(),
                    readOnly: false,
                    builtin: true,
                },
            );
            let perms = crate::registry::media::MediaPermissions::fromConf(&conf);
            for raw in crate::registry::media::mediaDescriptors(perms) {
                catalog.tools.push(registrationFromRaw(
                    Source::Plugin("mediaGeneration".into()),
                    &raw,
                )?);
            }
        }
        catalog
            .tools
            .push(registrationFromRaw(Source::Host, &runtimeInfoDescriptor())?);
        catalog.tools.push(registrationFromRaw(
            Source::Host,
            &workspaceFilesDescriptor(),
        )?);
        let teams = listEnabledTeams(&self.data);
        let runTeamDesc = runTeamMcpDescriptor(&teams);
        catalog
            .tools
            .push(registrationFromRaw(Source::Host, &runTeamDesc)?);

        let policy = self.policy()?;
        let filtered = crate::tools::mcpTools(&profile, &catalog, &policy, Cancellation::new())?;

        let mut tools = Vec::with_capacity(filtered.tools.len());
        for reg in filtered.tools {
            let name = reg.name().to_owned();
            let rawSchema = serde_json::to_value(&reg.descriptor.parameters)?;
            let wrapped = name != "getAppState";
            let inputSchema = if wrapped {
                wrapMcpSchema(&rawSchema)
            } else {
                rawSchema
            };
            let nativePlugin = nativePlugins.get(&name).cloned();
            let builtinPlugin = builtinPlugins.get(&name).cloned();
            tools.push(ListedTool {
                name,
                source: reg.source,
                description: reg.descriptor.description,
                inputSchema,
                wrapped,
                nativePlugin,
                builtinPlugin,
            });
        }
        Ok(McpCatalogListing {
            workbench,
            tools,
            pluginError: filtered.pluginError.map(|e| e.message),
        })
    }

    /// 对应 `utils/mcp/tools.ts::resolveTarget`，在调用时重核连接、目录、画布与租约客户端。
    fn resolveTarget(
        &self,
        target: &Value,
        requireDirectory: bool,
    ) -> Result<ResolvedTarget, String> {
        let obj = target.as_object();
        let connId = obj.and_then(|m| m.get("connectionId")).and_then(Value::as_str);
        let rawDir = obj.and_then(|m| m.get("directory")).and_then(Value::as_str);
        let canvasId = obj.and_then(|m| m.get("canvasId")).and_then(Value::as_str);

        let requestedDir = match rawDir {
            Some(d) => Some(resolveCanonicalDirectory(Some(d))?),
            None => None,
        };
        let requestedStr = requestedDir
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        let connection = self
            .pageControl
            .getConnection(connId, requestedStr.as_deref())?;
        if connId.is_some()
            && let Some(req) = requestedStr.as_deref()
            && !sameDirectory(
                connection
                    .as_ref()
                    .and_then(|c| c.state.directory.as_deref()),
                req,
            )
        {
            return Err("目标页面的工作区已切换，请重新获取 getAppState".into());
        }
        if let Some(expectedCanvas) = canvasId
            && connection
                .as_ref()
                .and_then(|c| c.state.canvasId.as_deref())
                != Some(expectedCanvas)
        {
            return Err("目标工作台已切换，请重新获取 getAppState".into());
        }
        let directory = if requireDirectory {
            match requestedDir {
                Some(d) => Some(d),
                None => {
                    let pageDir = connection
                        .as_ref()
                        .and_then(|c| c.state.directory.as_deref());
                    Some(resolveCanonicalDirectory(pageDir)?)
                }
            }
        } else {
            requestedDir
        };
        let leaseClient = connection
            .as_ref()
            .filter(|conn| {
                directory.as_ref().is_none_or(|dir| {
                    sameDirectory(conn.state.directory.as_deref(), &dir.to_string_lossy())
                })
            })
            .and_then(|conn| conn.leaseClient.clone());
        Ok(ResolvedTarget {
            connection,
            directory,
            leaseClient,
        })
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
            let workspaceRoot = self.data.join("workspaces");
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
        let args = arguments
            .get("args")
            .cloned()
            .unwrap_or_else(|| json!({}));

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
                let resolved = self.resolveTarget(&target, false)?;
                let Some(conn) = resolved.connection else {
                    return Err("请先打开 Coda Bot 桌面或网页".into());
                };
                let result = self
                    .pageControl
                    .callControl(&conn.id, Some(conn.instanceId), name, args, None, None, &cancel)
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
                let resolved = self.resolveTarget(&target, true)?;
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
                let _ = self.resolveTarget(&target, true)?;
                let info = executeRuntimeInfo();
                Ok(json!({
                    "content": [{ "type": "text", "text": info.to_string() }],
                    "details": info
                }))
            }
            "read" | "write" | "edit" | "ls" | "glob" | "grep" | "workspaceFiles"
                if tool.builtinPlugin.is_none() && tool.nativePlugin.is_none() =>
            {
                let resolved = self.resolveTarget(&target, true)?;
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
                let conf =
                    crate::desktop::readJson(&self.data, "settings.json").map_err(|e| e.to_string())?;
                let mode = self.workspaceMode(&conf).map_err(|e| e.to_string())?;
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
                    globalSkills: Some(self.data.join("skills")),
                    userHome: std::env::home_dir(),
                    restricted: false,
                };
                let toolName = name.to_owned();
                let result = if toolName == "workspaceFiles" {
                    tokio::task::spawn_blocking(move || {
                        let files = WorkspaceFiles::open(grant)?;
                        let policy = FilePolicy {
                            mode,
                            protectedPaths: &protected,
                            openDocuments: &openDocs,
                            builtinSkills: &builtinSkills,
                        };
                        files.executeWorkspaceFiles(&args, &policy, &cancel)
                    })
                    .await
                    .map_err(|e| e.to_string())??
                } else {
                    let files = tokio::task::spawn_blocking(move || WorkspaceFiles::open(grant))
                        .await
                        .map_err(|e| e.to_string())??;
                    Arc::new(files)
                        .executeAsync(
                            toolName,
                            args,
                            OwnedFilePolicy {
                                mode,
                                protectedPaths: protected,
                                openDocuments: openDocs,
                                builtinSkills,
                            },
                            ImageOptions::default(),
                            cancel,
                        )
                        .await?
                };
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
                let opParams = obj
                    .get("parameters")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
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
                    let resolved = self.resolveTarget(&target, true)?;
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
                let resolved = self.resolveTarget(&target, true)?;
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
                let policy = self.policy().map_err(|e| e.to_string())?;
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
                let resolved = self.resolveTarget(&target, true)?;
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
                    && let Some(runtime) = &self.plugins
                {
                    if !crate::builtinTools::isEnabled(&self.data, builtin.plugin.id()) {
                        return Err("工具已禁用或未安装".to_owned());
                    }
                    if builtin.plugin.id() == "harnessRemote" {
                        return Err("对外 MCP 不开放远程 VPS 工具".to_owned());
                    }
                    let isCollabWorkspace = builtin.plugin.id() == "workspace";
                    if isCollabWorkspace && !workspaceToolOnMcp(name) {
                        return Err("对外 MCP 不开放该协作空间工具".to_owned());
                    }
                    let resolved = self.resolveTarget(&target, !isCollabWorkspace)?;
                    let dir = if isCollabWorkspace {
                        resolved.directory.unwrap_or_else(|| self.data.clone())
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
                    && let Some(runtime) = &self.plugins
                {
                    let resolved = self.resolveTarget(&target, true)?;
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
                    && let Some(tasks) = crate::media::defaultNativeMedia()
                {
                    let resolved = self.resolveTarget(&target, true)?;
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
                    let conf = crate::desktop::readJson(&self.data, "settings.json")
                        .unwrap_or_else(|_| json!({}));
                    let perms = crate::registry::media::MediaPermissions::fromConf(&conf);
                    let out = crate::registry::media::executeMediaTool(
                        &tasks, &dir, false, true, perms, name, &args, &cancel,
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
        let targetDirStr = targetObj.and_then(|m| m.get("directory")).and_then(Value::as_str);

        let mut targetWs: Option<PathBuf> = None;
        let mut leaseClient: Option<String> = None;
        let mut opener: Option<Arc<dyn coda_science::tools::ScienceWorkspaceOpener>> = None;

        match name {
            "openScienceProject" => {
                let resolved = self.resolveTarget(target, false)?;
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
                    obj.insert("directory".into(), json!(dir.to_string_lossy().into_owned()));
                }
                opener = Some(Arc::new(McpScienceWorkspaceOpener {
                    pageControl: self.pageControl.clone(),
                    connectionId: conn.id,
                    instanceId: conn.instanceId,
                }));
                targetWs = Some(dir);
            }
            "scienceKnowledge" | "scienceManuscript" | "runScienceFigure" | "scienceOcrWorkflow" => {
                let statusOnly = name == "scienceOcrWorkflow"
                    && args.get("action").and_then(Value::as_str) == Some("status");
                if statusOnly {
                    let _ = self.resolveTarget(target, false)?;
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
                            obj.insert("directory".into(), json!(canon.to_string_lossy().into_owned()));
                        }
                        let res = self.resolveTarget(&targetWithDir, false)?;
                        let lc = matchedConnectionLease(res.connection.as_ref(), &canon);
                        (canon, lc)
                    } else {
                        let res = self.resolveTarget(target, true)?;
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
                let resolved = self.resolveTarget(target, false)?;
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
                let resolved = self.resolveTarget(target, false)?;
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
                    if args.get("markSeen").and_then(Value::as_bool).unwrap_or(true) {
                        Leases::assertWrite(&canon, lc.as_deref())
                            .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
                    }
                    targetWs = Some(canon);
                    leaseClient = lc;
                }
            }
            _ => {
                let _ = self.resolveTarget(target, false)?;
            }
        }

        let reviewDir = targetWs.as_deref().unwrap_or(&self.data);
        let review = self.reviewContextFor(reviewDir).map_err(|e| e.to_string())?;
        let policy = self.policy().map_err(|e| e.to_string())?;
        let sessionId = format!("mcp:{}", context.sessionId);
        let runId = Uuid::new_v4().to_string();
        let (_approval, approved) = makeMcpApprovedCall(
            policy,
            review,
            sessionId,
            runId,
            name,
            args,
            science,
            cancel,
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
            dataRoot: self.data.clone(),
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
        let accountScope = if self.plugins.is_some() {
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
            globalSkills: Some(self.data.join("skills")),
            userHome: isBuiltin.then(std::env::home_dir).flatten(),
            restricted: false,
        };
        let files = Arc::new(WorkspaceFiles::open(grant)?);
        let data = self.data.clone();
        let bots = self.bots.clone();
        let bundleTools = self.bundleTools.clone();
        let protectedRoots = self.protectedRoots.clone();
        let pageControl = self.pageControl.clone();
        let dir = directory.to_path_buf();
        let policyFn = Arc::new(move || {
            let conf = crate::desktop::readJson(&data, "settings.json")?;
            let mode = resolveWorkspaceMode(&data, bundleTools.as_deref(), &conf)?;
            let home = std::env::home_dir().context("缺少用户主目录")?;
            let review = crate::desktop::catalog::reviewContext(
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
        let policy = self.policy().map_err(|e| e.to_string())?;
        let science = self.desktop.science().map_err(|e| e.to_string())?;
        let (_approval, approved) =
            makeMcpApprovedCall(policy, review, sessionId, runId, name, args, science, cancel)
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
            let cancel = CancellationToken::new();
            let listing = self
                .assembleListing(&cancel)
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
                .assembleListing(&cancel)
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
                Ok(value) => Ok(toMcpCallToolResult(value)),
                Err(msg) => Ok(CallToolResult::error(vec![ContentBlock::text(msg)])),
            }
        })
    }

    fn listResources(&self, _context: CallContext) -> SourceFuture<'_, ListResourcesResult> {
        Box::pin(async move {
            let data = self.data.clone();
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
            let data = self.data.clone();
            tokio::task::spawn_blocking(move || readSkillResource(&data, &uri))
                .await
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        })
    }
}

fn validateUpdateSettingsPatch(args: &Value) -> Result<(), String> {
    let Some(patch) = args.get("patch").and_then(Value::as_object) else {
        return Err("设置 patch 必须是对象".into());
    };
    if patch.contains_key("mcp") || patch.contains_key("stores") {
        return Err("不能通过 MCP 修改连接凭证或项目列表".into());
    }
    fn hasRedacted(value: &Value) -> bool {
        match value {
            Value::String(s) => s == "[REDACTED]",
            Value::Array(items) => items.iter().any(hasRedacted),
            Value::Object(map) => map.values().any(hasRedacted),
            _ => false,
        }
    }
    if hasRedacted(&Value::Object(patch.clone())) {
        return Err("不能将脱敏占位符保存为设置，请填写实际值".into());
    }
    Ok(())
}

fn runTeamMcpDescriptor(teams: &[Value]) -> Value {
    let teamsJson = serde_json::to_string(teams).unwrap_or_else(|_| "[]".into());
    let taskItem = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string", "minLength": 1, "maxLength": 80, "description": "Task name; defaults to the team name" },
            "team": { "type": "string", "pattern": "^[a-z][a-zA-Z0-9]{0,95}$", "description": "Installed local team or remote A2A team name" },
            "task": { "type": "string", "minLength": 1, "maxLength": 24000, "description": "Full task, needed context, relative paths, granted authorizations and expected deliverables; the main conversation history is not inherited" },
            "taskId": { "type": "string", "minLength": 1, "maxLength": 512, "description": "Pass back unchanged to continue a remote A2A task awaiting input" },
            "contextId": { "type": "string", "minLength": 1, "maxLength": 512, "description": "Pass back unchanged to continue a remote A2A conversation" }
        },
        "required": ["team", "task"],
        "additionalProperties": false
    });
    json!({
        "name": "runTeam",
        "label": "调用团队",
        "description": format!("Run a task with an installed multi-member team or a remote A2A team. Available teams: {teamsJson}. Pass team and task for one task, or tasks to run several in parallel."),
        "promptGuidelines": [
            "Give full context, relative paths and expected deliverables. Parallel tasks must not modify the same file or workbench. Remote teams receive only the task text and cannot access local tools or unsent files.",
            "Check the returned status. inputRequired means the remote team needs more input: confirm with the user, then call again with the original taskId/contextId."
        ],
        "parameters": {
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "team": { "type": "string", "pattern": "^[a-z][a-zA-Z0-9]{0,95}$", "description": "For a single team task: installed local team or remote A2A team name" },
                "task": { "type": "string", "minLength": 1, "maxLength": 24000, "description": "For a single team task: full task description" },
                "name": { "type": "string", "minLength": 1, "maxLength": 80, "description": "Single team task name; defaults to the team name" },
                "taskId": { "type": "string", "minLength": 1, "maxLength": 512, "description": "taskId to pass back when continuing a single remote A2A task" },
                "contextId": { "type": "string", "minLength": 1, "maxLength": 512, "description": "contextId to pass back when continuing a single remote A2A conversation" },
                "tasks": {
                    "type": "array",
                    "minItems": 1,
                    "description": "Multiple team tasks to run in parallel; use either this or top-level team/task",
                    "items": taskItem
                },
                "modelId": { "type": "string", "minLength": 1, "description": "Text model ID for local teams; defaults to the current conversation model" },
                "thinkingLevel": {
                    "type": "string",
                    "enum": ["off", "minimal", "low", "medium", "high", "xhigh", "ultra"],
                    "description": "Thinking level for local teams"
                }
            },
            "additionalProperties": false
        },
        "executionMode": "sequential"
    })
}

/// 将任意工具结果映射为 MCP `CallToolResult`。
pub(crate) fn toMcpCallToolResult(value: Value) -> CallToolResult {
    if let Some(obj) = value.as_object()
        && let Some(contentArr) = obj.get("content").and_then(Value::as_array)
    {
        let mut blocks = Vec::with_capacity(contentArr.len());
        for part in contentArr {
            match part["type"].as_str() {
                Some("text") => {
                    blocks.push(ContentBlock::text(
                        part["text"].as_str().unwrap_or_default(),
                    ));
                }
                Some("image") => {
                    let data = part["data"].as_str().unwrap_or_default();
                    let mime = part["mimeType"].as_str().unwrap_or("image/png");
                    blocks.push(ContentBlock::image(data, mime));
                }
                _ => {
                    blocks.push(ContentBlock::text(part.to_string()));
                }
            }
        }
        let isError = obj.get("isError").and_then(Value::as_bool);
        let structured = obj
            .get("structuredContent")
            .cloned()
            .or_else(|| obj.get("details").map(|d| json!({ "details": d })));
        let mut res = if isError == Some(true) {
            CallToolResult::error(blocks)
        } else {
            CallToolResult::success(blocks)
        };
        res.structured_content = structured;
        return res;
    }
    let text = match &value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let structured = match &value {
        Value::Object(_) => value,
        other => json!({ "result": other }),
    };
    let mut res = CallToolResult::success(vec![ContentBlock::text(text)]);
    res.structured_content = Some(structured);
    res
}

/// 对外 MCP 调用已通过 Bearer 鉴权（本机外部 Agent 显式发起），构造单次 `ApprovedCall` 以满足插件/工具桥执行契约，
/// 并继续交由 `packages/bot` 的 `reviewToolCall()` 执行硬性禁止拦截与受保护路径检查。
struct McpApprovalHost {
    review: TrustedReviewContext,
}

#[async_trait]
impl ApprovalHost for McpApprovalHost {
    fn activeRevision(&self, _target: &RunTarget, _name: &str) -> Option<u64> {
        Some(1)
    }

    async fn reviewContext(&self) -> Result<TrustedReviewContext> {
        Ok(self.review.clone())
    }

    fn hasMediaModels(&self) -> bool {
        false
    }

    async fn mediaModels(&self, _cancel: &CancellationToken) -> Result<Vec<Value>> {
        bail!("MCP 不经授权卡查询媒体模型")
    }

    async fn intentModel(
        &self,
        _system: String,
        _prompt: String,
        _cancel: &CancellationToken,
    ) -> Result<String> {
        bail!("MCP 不经意图模型复核")
    }
}

fn resolveWorkspaceMode(
    data: &Path,
    bundleTools: Option<&Path>,
    conf: &Value,
) -> Result<WorkspaceMode> {
    let Some((_, true)) = crate::plugins::installedTool(data, bundleTools, "files")? else {
        return Ok(WorkspaceMode::Unavailable);
    };
    let cfg = conf.pointer("/toolConfigs/files");
    if let Some(value) = cfg {
        anyhow::ensure!(value.is_object(), "工作区配置无效");
    }
    let ro = cfg
        .and_then(|v| v.get("readOnly"))
        .map(|v| v.as_bool().context("工作区只读配置无效"))
        .transpose()?
        .unwrap_or(false);
    Ok(if ro {
        WorkspaceMode::ReadOnly
    } else {
        WorkspaceMode::ReadWrite
    })
}

#[allow(clippy::too_many_arguments)]
async fn makeMcpApprovedCall(
    policy: Arc<BotPolicy>,
    review: TrustedReviewContext,
    sessionId: String,
    runId: String,
    name: &str,
    params: Value,
    science: ScienceState,
    cancel: &CancellationToken,
) -> Result<(TurnApproval, ApprovedCall)> {
    let target = RunTarget { sessionId, runId };
    let approval = TurnApproval::new(ApprovalOptions {
        target,
        host: Arc::new(McpApprovalHost { review }),
        policy,
        standing: None,
        question: None,
        ownerWords: vec![],
        profile: Profile::new(Platform::Desktop, Entry::Mcp, Workbench::Enabled, false)
            .withScience(science),
        initialGuard: Default::default(),
    });
    let call = ToolCall {
        toolCallId: Uuid::new_v4().to_string(),
        name: name.to_owned(),
        revision: 1,
        label: None,
        params,
    };
    approval
        .review(&call, cancel)
        .await
        .map_err(|e| anyhow!(e.to_string()))?;
    let approved = approval.take(&call).map_err(|e| anyhow!(e.to_string()))?;
    Ok((approval, approved))
}
