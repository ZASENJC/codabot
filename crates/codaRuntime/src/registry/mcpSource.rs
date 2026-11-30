//! 对外 `/mcp` 的原生 `ToolSource`（取代 N3-B 的 `BunSource`）。
//!
//! 与 Coda/Work 原生回合共用同一份 `ToolCatalog`、`registry::tools`、Work 三态、页面控制与权限/脱敏规则。
//! - 列举时固定 `includeMcp = false`，外部 MCP 永不出现在对外列举中；
//! - 插件损坏或 Bun 离线时仍保留独立管理工具（`getAppState`、`openProject`、`getSettings`、`updateSettings`、文档工具、`listAppOperations`、`appOperation`、`runAgent`），并由 `getAppState` 报告 `pluginError`；
//! - 调用时重核页面连接/revision、活动目录、工作区租约、Work 三态与打开文档保护，并对返回统一脱敏。
use super::{
    control::{ConnectionSnapshot, PageControl, PageControlCanvasCaller, StubCanvasCaller, sameDirectory},
    skills::{listSkillResources, readSkillResource},
    teams::listEnabledTeams,
    tools::{
        appOperationRefresh, broadcastResourceRefresh, executeRuntimeInfo,
        isNativeOwnedHostTool, mcpIndependentDescriptors, registrationFromRaw,
        resolveCanonicalDirectory, runtimeInfoDescriptor, validateDocumentArgs,
        workspaceFilesDescriptor, wrapMcpSchema,
    },
};
use crate::{
    approval::{ApprovedCall, ApprovalHost, ApprovalOptions, ToolCall, TurnApproval, redactResult, redactSecrets},
    bridge::{Execution as BridgeExecution, PageInteractions, ToolBridge},
    desktop::DesktopHost,
    driver::{ApprovedExecutor, DriverFilePolicy},
    files::{FileGrant, FilePolicy, ImageOptions, WorkspaceFiles, WorkspaceMode},
    mcpServer::{CallContext, SourceFuture, ToolSource},
    plugins::{NativeState, PluginRuntime, ReadyPlugin, TrustedContext, WorkspaceAccess},
    policy::{BotPolicy, BuiltinKind, PermissionMode, TrustedReviewContext},
    profile::{Entry, Platform, Profile, Workbench},
    tools::{PluginState, Registration, RunTarget, Source, ToolCatalog, ToolSnapshot},
};
use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use coda_contracts::{KernelContent, KernelToolResult};
use coda_core::lease::Leases;
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::Cancellation;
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
    time::Duration,
};
use uuid::Uuid;

pub struct NativeMcpSource {
    data: PathBuf,
    bots: PathBuf,
    bundleTools: Option<PathBuf>,
    protectedRoots: Vec<PathBuf>,
    pageControl: Arc<PageControl>,
    bridge: Arc<ToolBridge>,
    plugins: Option<Arc<PluginRuntime>>,
    desktop: Arc<DesktopHost>,
    policy: parking_lot::Mutex<Option<Arc<BotPolicy>>>,
}

struct ListedTool {
    name: String,
    source: Source,
    description: String,
    inputSchema: Value,
    wrapped: bool,
    nativePlugin: Option<ReadyPlugin>,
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

impl NativeMcpSource {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        data: PathBuf,
        bots: PathBuf,
        bundleTools: Option<PathBuf>,
        protectedRoots: Vec<PathBuf>,
        pageControl: Arc<PageControl>,
        bridge: Arc<ToolBridge>,
        plugins: Option<Arc<PluginRuntime>>,
        desktop: Arc<DesktopHost>,
    ) -> Arc<Self> {
        Arc::new(Self {
            data,
            bots,
            bundleTools,
            protectedRoots,
            pageControl,
            bridge,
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
    async fn assembleListing(&self, cancel: &CancellationToken) -> Result<McpCatalogListing> {
        let workbench = self.desktop.workbench()?;
        let profile = Profile::new(Platform::Desktop, Entry::Mcp, workbench, false);
        let conf = crate::desktop::readJson(&self.data, "settings.json")?;
        let mode = self.workspaceMode(&conf)?;

        let mut catalog = ToolCatalog::default();
        if mode != WorkspaceMode::Unavailable {
            catalog.plugins.insert(
                "workspace".into(),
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

        // 2. N2 原生插件（如已启用）。先对账原生插件，避免 `workspace` v2 与 N1-F 静态文件工具重复登记。
        let mut owned = BTreeSet::new();
        let mut nativePlugins = BTreeMap::<String, ReadyPlugin>::new();
        let mut nativeWorkspace = false;
        if let Some(runtime) = &self.plugins {
            for item in runtime.snapshot(&conf, None).await {
                if item.id == "workspace" {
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
                    .push(registrationFromRaw(Source::Plugin("workspace".into()), &raw)?);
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

        // 4. N2-E 后桌面所有插件由原生 `PluginRuntime` 承载，不再经工具桥探测旧 v1 插件（避免老用户残留 v1 触发降级）。
        // 仅当无原生 `PluginRuntime` 时退回工具桥探测；若插件损坏或加载失败，记录 `pluginError` 并保留独立工具。
        let mut bridgeError: Option<String> = None;
        if self.plugins.is_none()
            && let Some(generation) = self.bridge.current().filter(|g| g.catalog().is_some())
        {
            match self
                .probeBunPlugins(&generation, &profile, workbench, mode, &owned, cancel)
                .await
            {
                Ok((plugins, regs)) => {
                    for (name, state) in plugins {
                        catalog.plugins.insert(name, state);
                    }
                    catalog.tools.extend(regs);
                }
                Err(err) => {
                    bridgeError = Some(err.to_string());
                }
            }
        }

        let policy = self.policy()?;
        let filtered = if let Some(err) = bridgeError {
            // Bun 发现失败时走独立工具降级，保留 getAppState / 设置 / 应用管理等工具。
            let mut fallback = ToolCatalog::default();
            for item in catalog.tools.into_iter().filter(|t| t.source == Source::Mcp) {
                fallback.tools.push(item);
            }
            let mut result = crate::tools::mcpTools(&profile, &fallback, &policy, Cancellation::new())?;
            result.pluginError = Some(coda_plugin_host::PluginError::new(
                500,
                "PLUGIN_LOAD_FAILED",
                err,
            ));
            result
        } else {
            crate::tools::mcpTools(&profile, &catalog, &policy, Cancellation::new())?
        };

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
            tools.push(ListedTool {
                name,
                source: reg.source,
                description: reg.descriptor.description,
                inputSchema,
                wrapped,
                nativePlugin,
            });
        }
        Ok(McpCatalogListing {
            workbench,
            tools,
            pluginError: filtered.pluginError.map(|e| e.message),
        })
    }

    async fn probeBunPlugins(
        &self,
        generation: &Arc<crate::bridge::Generation>,
        profile: &Profile,
        workbench: Workbench,
        mode: WorkspaceMode,
        owned: &BTreeSet<String>,
        cancel: &CancellationToken,
    ) -> Result<(BTreeMap<String, PluginState>, Vec<Registration>)> {
        let listing = generation
            .refreshCatalog(cancel)
            .await?
            .context("工具桥目录缺失")?;
        let mut plugins = BTreeMap::new();
        for raw in &listing.plugins {
            let name = raw["name"].as_str().context("工具桥目录缺少名称")?;
            if owned.contains(name) {
                continue;
            }
            let enabled = raw["enabled"].as_bool().context("工具桥启用状态无效")?;
            let state = if !enabled {
                PluginState::Disabled
            } else if let Some(err) = raw["loadError"].as_str().filter(|s| !s.is_empty()) {
                PluginState::Failed(err.into())
            } else {
                let Some((_, builtin)) =
                    crate::plugins::installedTool(&self.data, self.bundleTools.as_deref(), name)?
                else {
                    bail!("插件在读取期间已停用：{name}")
                };
                PluginState::Ready {
                    prompt: String::new(),
                    readOnly: name == "workspace" && mode != WorkspaceMode::ReadWrite,
                    builtin,
                }
            };
            plugins.insert(name.to_owned(), state);
        }
        let target = RunTarget {
            sessionId: "mcp-probe".into(),
            runId: Uuid::new_v4().to_string(),
        };
        let mut binding = json!({
            "cwd": self.data,
            "protectedPaths": [],
            "botStoreId": null,
            "botWorkspace": null,
            "restricted": false,
            "localClient": true,
            "includeMcp": false,
            "question": false,
            "canvas": if workbench != Workbench::Missing { json!({"id": "mcp", "tools": []}) } else { Value::Null },
            "documents": false,
            "sessionId": target.sessionId,
            "runId": target.runId,
            "modelId": null,
            "mainMailbox": "mcp",
            "nativeRegistry": true
        });
        if !owned.is_empty() {
            binding["nativePlugins"] = json!(owned);
        }
        let interactions = Arc::new(PageInteractions {
            canvasCaller: (workbench != Workbench::Missing)
                .then(|| Arc::new(StubCanvasCaller) as Arc<dyn crate::bridge::CanvasCaller>),
            ..Default::default()
        });
        let candidates = generation
            .discover(target, profile, interactions, &listing, binding, cancel)
            .await?;
        let mut regs = Vec::new();
        for item in candidates.tools() {
            let name = item.descriptor.name.as_str();
            if isNativeOwnedHostTool(name)
                || matches!(name, "listAppOperations" | "appOperation")
            {
                continue;
            }
            let Some(id) = item.origin.strip_prefix("plugin:") else {
                continue;
            };
            if !matches!(plugins.get(id), Some(PluginState::Ready { .. })) {
                continue;
            }
            regs.push(Registration {
                source: Source::Plugin(id.into()),
                descriptor: item.descriptor.clone(),
                guidelines: item.guidelines.clone(),
            });
        }
        Ok((plugins, regs))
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
            "read" | "write" | "edit" | "ls" | "glob" | "grep" | "workspaceFiles" => {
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
                let opParams = obj
                    .get("parameters")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let Some(router) = self.desktop.operationRouter() else {
                    return self
                        .executeViaBridge(tool, workbench, &target, args, &context, &cancel)
                        .await;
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
                    false,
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
            _ => {
                // 原生 v2 插件（N2-A）优先直接执行；其余仍留在 Bun 的工具（N3-D）经工具桥执行。
                if let Some(plugin) = &tool.nativePlugin
                    && let Some(runtime) = &self.plugins
                {
                    let resolved = self.resolveTarget(&target, true)?;
                    let dir = resolved.directory.expect("requireDirectory");
                    let workspaceReadOnly = plugin.builtin
                        && plugin.id == "workspace"
                        && matches!(name, "read" | "ls" | "glob" | "grep");
                    if !workspaceReadOnly {
                        Leases::assertWrite(&dir, resolved.leaseClient.as_deref())
                            .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
                    }
                    return self
                        .executeNativePlugin(
                            runtime,
                            plugin,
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
                self.executeViaBridge(tool, workbench, &target, args, &context, &cancel)
                    .await
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn executeNativePlugin(
        &self,
        runtime: &Arc<PluginRuntime>,
        plugin: &ReadyPlugin,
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
            restricted: false,
            mobile: false,
            accountScope,
        });
        // 为对外 MCP 调用的所有原生插件挂上与本次已解析目录、租约、打开文档和受保护路径一致的
        // WorkspaceAccess，并按已连接页面装配 PageControl 画布通道（无主人提问通道，非空能力安装与 askUser 仍拒绝）。
        // 仅对随包内置插件传 userHome（用于展开 ~），第三方插件不暴露宿主主目录。
        let grant = FileGrant {
            workspace: directory.to_path_buf(),
            clientId,
            botStoreId: None,
            boundWorkspace: None,
            globalSkills: Some(self.data.join("skills")),
            userHome: plugin.builtin.then(std::env::home_dir).flatten(),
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
                }) as Arc<dyn crate::bridge::CanvasCaller>
            });
        let pages = Arc::new(PageInteractions {
            canvasCaller,
            ..Default::default()
        });
        let executor = runtime.executor(plugin, trusted, pages, workspaceAccess);
        let review = self
            .reviewContextFor(directory)
            .map_err(|e| e.to_string())?;
        let policy = self.policy().map_err(|e| e.to_string())?;
        let (_approval, approved) =
            makeMcpApprovedCall(policy, review, sessionId, runId, name, args, cancel)
                .await
                .map_err(|e| e.to_string())?;
        let out = executor
            .execute(approved, cancel.clone(), Arc::new(|_| {}))
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_value(redactResult(out)).map_err(|e| e.to_string())
    }

    async fn executeViaBridge(
        &self,
        tool: &ListedTool,
        workbench: Workbench,
        target: &Value,
        args: Value,
        context: &CallContext,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        let name = tool.name.as_str();
        let requireDir = !matches!(name, "listAppOperations" | "appOperation")
            || (name == "appOperation"
                && args["name"]
                    .as_str()
                    .is_some_and(|op| matches!(op, "listAgentSessions" | "createAgentSession" | "getAgentSession" | "renameAgentSession")));
        let resolved = self.resolveTarget(target, requireDir)?;
        let cwd = resolved.directory.clone().unwrap_or_else(|| self.data.clone());
        if requireDir {
            Leases::assertWrite(&cwd, resolved.leaseClient.as_deref())
                .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
        }
        let generation = self
            .bridge
            .current()
            .filter(|g| g.catalog().is_some())
            .ok_or_else(|| "桌面服务未连接".to_owned())?;
        let listing = generation
            .refreshCatalog(cancel)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "工具桥目录缺失".to_owned())?;
        let profile = Profile::new(Platform::Desktop, Entry::Mcp, workbench, false);
        let runTarget = RunTarget {
            sessionId: format!("mcp:{}", context.sessionId),
            runId: Uuid::new_v4().to_string(),
        };
        let canvasInfo = resolved
            .connection
            .as_ref()
            .filter(|_| workbench != Workbench::Missing)
            .map(|conn| {
                json!({
                    "id": conn.state.canvasId.as_deref().unwrap_or("mcp"),
                    "tools": conn.state.tools
                })
            });
        let canvasCaller = resolved
            .connection
            .as_ref()
            .filter(|_| workbench != Workbench::Missing)
            .map(|conn| {
                Arc::new(PageControlCanvasCaller {
                    control: self.pageControl.clone(),
                    connectionId: conn.id.clone(),
                    instanceId: conn.instanceId,
                    directory: cwd.to_string_lossy().into_owned(),
                    canvasId: target
                        .get("canvasId")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                }) as Arc<dyn crate::bridge::CanvasCaller>
            });
        let review = self.reviewContextFor(&cwd).map_err(|e| e.to_string())?;
        let mut binding = json!({
            "cwd": cwd,
            "protectedPaths": review.protectedPluginPaths,
            "botStoreId": null,
            "botWorkspace": null,
            "restricted": false,
            "localClient": true,
            "includeMcp": false,
            "question": false,
            "canvas": canvasInfo,
            "documents": false,
            "sessionId": runTarget.sessionId,
            "runId": runTarget.runId,
            "modelId": null,
            "mainMailbox": "mcp",
            "nativeRegistry": true
        });
        if let Some(conn) = &resolved.connection {
            binding["connectionId"] = json!(conn.id);
        }
        let interactions = Arc::new(PageInteractions {
            canvasCaller,
            ..Default::default()
        });
        let candidates = generation
            .discover(
                runTarget.clone(),
                &profile,
                interactions,
                &listing,
                binding,
                cancel,
            )
            .await
            .map_err(|e| e.to_string())?;
        let candidate = candidates
            .tools()
            .iter()
            .find(|c| c.descriptor.name.as_str() == name)
            .ok_or_else(|| "工具已禁用，或所需 Coda Bot 页面未连接，请重新读取工具列表".to_owned())?;
        let reg = Registration {
            source: if let Some(id) = candidate.origin.strip_prefix("plugin:") {
                Source::Plugin(id.into())
            } else {
                Source::Host
            },
            descriptor: candidate.descriptor.clone(),
            guidelines: candidate.guidelines.clone(),
        };
        let snapshot = ToolSnapshot {
            revision: 1,
            tools: vec![reg],
            groups: vec![],
            loaded: vec![],
        };
        let bound = candidates
            .select(&snapshot, cancel)
            .await
            .map_err(|e| e.to_string())?;
        let policy = self.policy().map_err(|e| e.to_string())?;
        let (_approval, approved) = makeMcpApprovedCall(
            policy,
            review,
            runTarget.sessionId,
            runTarget.runId,
            name,
            args.clone(),
            cancel,
        )
        .await
        .map_err(|e| e.to_string())?;
        let mut out = bound
            .execute(
                BridgeExecution {
                    approved,
                    deadline: Duration::from_secs(600),
                    onUpdate: Arc::new(|_| {}),
                },
                cancel,
            )
            .await
            .map_err(|e| e.to_string())?;
        out = redactResult(out);
        if name == "appOperation"
            && out.is_error != Some(true)
            && let Some(opName) = args["name"].as_str()
            && let Some((kind, nameField)) = appOperationRefresh(opName)
        {
            let opParams = args.get("parameters").cloned().unwrap_or_else(|| json!({}));
            let resourceName = nameField
                .and_then(|f| opParams.get(f).and_then(Value::as_str).map(str::to_owned))
                .or_else(|| {
                    out.details
                        .0
                        .get("result")
                        .and_then(|r| r.get("name"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                });
            let refreshErrors =
                broadcastResourceRefresh(&self.pageControl, kind, resourceName.as_deref(), cancel)
                    .await;
            if !refreshErrors.is_empty()
                && let Some(obj) = out.details.0.as_object_mut()
            {
                let mut existing: Vec<Value> = obj
                    .get("refreshErrors")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                existing.extend(refreshErrors.into_iter().map(Value::String));
                obj.insert("refreshErrors".into(), Value::Array(existing));
                if let Ok(text) = serde_json::to_string(&out.details.0) {
                    out.content = vec![KernelContent::Text { text }];
                }
            }
        }
        serde_json::to_value(out).map_err(|e| e.to_string())
    }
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

            // 参数校验失败返回 `isError: true`，与 `packages/mcp/src/index.ts::callMcpTool` 一致。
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
            tokio::task::spawn_blocking(move || listSkillResources(&data))
                .await
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        })
    }

    fn readResource(
        &self,
        uri: String,
        _context: CallContext,
    ) -> SourceFuture<'_, ReadResourceResult> {
        Box::pin(async move {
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

/// 将任意工具结果映射为 MCP `CallToolResult`（对齐 `packages/mcp/src/index.ts::toToolResult`）。
fn toMcpCallToolResult(value: Value) -> CallToolResult {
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
    let Some((_, true)) = crate::plugins::installedTool(data, bundleTools, "workspace")? else {
        return Ok(WorkspaceMode::Unavailable);
    };
    let cfg = conf.pointer("/toolConfigs/workspace");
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

async fn makeMcpApprovedCall(
    policy: Arc<BotPolicy>,
    review: TrustedReviewContext,
    sessionId: String,
    runId: String,
    name: &str,
    params: Value,
    cancel: &CancellationToken,
) -> Result<(TurnApproval, ApprovedCall)> {
    let target = RunTarget { sessionId, runId };
    let approval = TurnApproval::new(ApprovalOptions {
        target,
        host: Arc::new(McpApprovalHost { review }),
        policy,
        question: None,
        ownerWords: vec![],
        profile: Profile::new(Platform::Desktop, Entry::Mcp, Workbench::Enabled, false),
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
