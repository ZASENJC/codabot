//! 对外 MCP 的工具目录、目标校验与单次审查。桌面执行和生命周期由 desktop 装配。
use super::{
    control::{ConnectionSnapshot, PageControl, sameDirectory},
    discovery::{Discovered, Surface},
    teams::listEnabledTeams,
    tools::{
        mcpIndependentDescriptors, registrationFromRaw, resolveCanonicalDirectory,
        resolveWorkspaceMode, runtimeInfoDescriptor, workspaceFilesDescriptor, wrapMcpSchema,
    },
};
use crate::{
    approval::{ApprovalHost, ApprovalOptions, ApprovedCall, ToolCall, TurnApproval},
    plugins::{PluginRuntime, ReadyPlugin, builtin::BuiltinToolPlugin},
    policy::{BotPolicy, TrustedReviewContext},
    profile::{Entry, Platform, Profile, ScienceState, Workbench},
    tools::{Registration, RunTarget, Source},
};
use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::Cancellation;
#[cfg(feature = "science")]
use coda_science::tools::scienceMcpDescriptors;
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Default)]
pub(crate) struct McpCatalog {
    policy: parking_lot::Mutex<Option<Arc<BotPolicy>>>,
}

#[derive(Clone)]
pub(crate) struct ReadyBuiltinMcp {
    pub(crate) plugin: &'static dyn BuiltinToolPlugin,
    pub(crate) config: Arc<Map<String, Value>>,
}

pub(crate) struct ListedTool {
    pub(crate) name: String,
    pub(crate) source: Source,
    pub(crate) description: String,
    pub(crate) inputSchema: Value,
    pub(crate) wrapped: bool,
    pub(crate) nativePlugin: Option<Arc<ReadyPlugin>>,
    pub(crate) builtinPlugin: Option<ReadyBuiltinMcp>,
}

pub(crate) struct McpCatalogListing {
    pub(crate) workbench: Workbench,
    pub(crate) tools: Vec<ListedTool>,
    pub(crate) pluginError: Option<String>,
}

pub(crate) struct ResolvedTarget {
    pub(crate) connection: Option<ConnectionSnapshot>,
    pub(crate) directory: Option<PathBuf>,
    pub(crate) leaseClient: Option<String>,
}

#[cfg(feature = "science")]
pub(crate) fn matchedConnectionLease(
    conn: Option<&ConnectionSnapshot>,
    canon: &Path,
) -> Option<String> {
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

impl McpCatalog {
    pub(crate) fn policy(&self) -> Result<Arc<BotPolicy>> {
        let mut slot = self.policy.lock();
        if let Some(existing) = slot.as_ref() {
            return Ok(existing.clone());
        }
        let started = Arc::new(BotPolicy::start()?);
        *slot = Some(started.clone());
        Ok(started)
    }

    /// 组装对外 MCP 清单。政策引擎按来源懒加载，插件状态与工作区权限每次重新读取。
    pub(crate) async fn assembleListing(
        &self,
        data: &Path,
        bundleTools: Option<&Path>,
        plugins: Option<&Arc<PluginRuntime>>,
        workbench: Workbench,
        science: ScienceState,
        hasNativeMedia: bool,
    ) -> Result<McpCatalogListing> {
        let profile =
            Profile::new(Platform::Desktop, Entry::Mcp, workbench, false).withScience(science);
        let conf = crate::settings::readJson(data, "settings.json")?;
        let mode = resolveWorkspaceMode(data, bundleTools, &conf)?;

        let mut discovered = Discovered::new(mode);
        let catalog = &mut discovered.catalog;

        // 1. 独立 MCP 管理工具（即使插件损坏或 Bun 未连接，也必须保留）。
        for raw in mcpIndependentDescriptors(workbench) {
            catalog.tools.push(registrationFromRaw(Source::Mcp, &raw)?);
        }
        #[cfg(feature = "science")]
        if science != ScienceState::Missing {
            for desc in scienceMcpDescriptors() {
                let raw = serde_json::to_value(desc)?;
                catalog.tools.push(registrationFromRaw(Source::Mcp, &raw)?);
            }
        }

        // 原生内置工具按编译期顺序排列，随后追加 v2；同一插件的所有工具共享一份实例和配置。
        discovered
            .addPlugins(
                Surface::Mcp(workbench),
                data,
                bundleTools,
                plugins,
                &conf,
                hasNativeMedia,
            )
            .await;
        let mut catalog = discovered.catalog;
        let mut builtinPlugins = BTreeMap::new();
        for ready in discovered.builtin {
            let builtin = ReadyBuiltinMcp {
                plugin: ready.plugin,
                config: ready.config,
            };
            for spec in ready.tools {
                builtinPlugins.insert(spec.descriptor.name.to_string(), builtin.clone());
                catalog.tools.push(Registration {
                    source: Source::Plugin(builtin.plugin.id().to_owned()),
                    descriptor: spec.descriptor,
                    guidelines: spec.guidelines,
                });
            }
        }
        let mut nativePlugins = BTreeMap::new();
        for plugin in discovered.native {
            let plugin = Arc::new(plugin);
            for desc in &plugin.tools {
                nativePlugins.insert(desc.name.to_string(), plugin.clone());
                catalog.tools.push(Registration {
                    source: Source::Plugin(plugin.id.clone()),
                    descriptor: desc.clone(),
                    guidelines: vec![],
                });
            }
        }
        if !discovered.nativeWorkspace {
            for raw in mode.descriptors() {
                catalog
                    .tools
                    .push(registrationFromRaw(Source::Plugin("files".into()), &raw)?);
            }
        }
        if discovered.nativeMedia {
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
        let teams = listEnabledTeams(data);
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
}

/// 对应 `utils/mcp/tools.ts::resolveTarget`，在调用时重核连接、目录、画布与租约客户端。
pub(crate) fn resolveTarget(
    pageControl: &PageControl,
    target: &Value,
    requireDirectory: bool,
) -> Result<ResolvedTarget, String> {
    let obj = target.as_object();
    let connId = obj
        .and_then(|m| m.get("connectionId"))
        .and_then(Value::as_str);
    let rawDir = obj.and_then(|m| m.get("directory")).and_then(Value::as_str);
    let canvasId = obj.and_then(|m| m.get("canvasId")).and_then(Value::as_str);

    let requestedDir = match rawDir {
        Some(d) => Some(resolveCanonicalDirectory(Some(d))?),
        None => None,
    };
    let requestedStr = requestedDir
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned());
    let connection = pageControl.getConnection(connId, requestedStr.as_deref())?;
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

pub(crate) fn validateUpdateSettingsPatch(args: &Value) -> Result<(), String> {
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

#[allow(clippy::too_many_arguments)]
pub(crate) async fn makeMcpApprovedCall(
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
