//! 本机文件与插件执行。即使清单在本次请求内生成，仍需在执行时核对启停、写租约和文件策略。
use super::{McpCall, NativeMcpSource};
use crate::{
    approval::{redactResult, redactSecrets},
    desktop::catalog,
    driver::{ApprovedExecutor, toolResult},
    files::{FileGrant, ImageOptions, WorkspaceFiles},
    interactions::{CanvasCaller, PageInteractions},
    media::NativeMediaTasks,
    plugins::{PluginRuntime, TrustedContext, WorkspaceAccess, currentAccountScope},
    profile::Workbench,
    registry::{
        control::PageControlCanvasCaller,
        discovery::workspaceToolOnMcp,
        mcpSource::{McpPlugin, McpScope, makeMcpApprovedCall},
        mcpTarget::McpWorkspace,
        media::{MediaPermissions, executeMediaTool},
        tools::resolveWorkspaceMode,
    },
    settings::readJson,
};
use coda_contracts::KernelToolResult;
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

fn mediaReadOnly(name: &str) -> bool {
    matches!(
        name,
        "listMediaModels"
            | "getMediaStatus"
            | "getMusicStatus"
            | "getMusicConnection"
            | "listMusicWorks"
            | "getMusicUpload"
    )
}

fn resultValue(out: KernelToolResult) -> Result<Value, String> {
    serde_json::to_value(redactResult(out)).map_err(|e| e.to_string())
}

impl NativeMcpSource {
    fn grant(&self, ws: &McpWorkspace, builtin: bool) -> FileGrant {
        FileGrant {
            workspace: ws.directory.clone(),
            clientId: ws
                .leaseClient
                .clone()
                .unwrap_or_else(|| format!("mcp-{}", Uuid::new_v4())),
            botStoreId: None,
            boundWorkspace: None,
            globalSkills: Some(self.desktop.data.join("skills")),
            // 只有内置实现可以展开用户主目录。
            userHome: builtin.then(std::env::home_dir).flatten(),
            restricted: false,
        }
    }

    pub(super) async fn files(&self, call: McpCall<'_>) -> Result<Value, String> {
        let ws = call.target.workspace()?;
        let mutating = matches!(call.name, "write" | "edit")
            || (call.name == "workspaceFiles"
                && !matches!(call.args["action"].as_str(), Some("list" | "readBinary")));
        if mutating {
            ws.checkWrite()?;
        }
        let grant = self.grant(&ws, true);
        let conf = readJson(&self.desktop.data, "settings.json").map_err(|e| e.to_string())?;
        let mode = resolveWorkspaceMode(
            &self.desktop.data,
            self.desktop.bundleTools.as_deref(),
            &conf,
        )
        .map_err(|e| e.to_string())?;
        let docs = self.pageControl.openDocuments();
        let review = self
            .desktop
            .mcpReview(&ws.directory)
            .map_err(|e| e.to_string())?;
        let snapshot = catalog::filePolicy(review, mode, docs);
        let name = call.name.to_owned();
        let args = call.args;
        let cancel = call.cancel.clone();
        tokio::task::spawn_blocking(move || {
            let files = WorkspaceFiles::open(grant)?;
            let policy = snapshot.asPolicy();
            if name == "workspaceFiles" {
                let result = files.executeWorkspaceFiles(&args, &policy, &cancel)?;
                return Ok(redactSecrets(&result));
            }
            let result = files.execute(&name, &args, &policy, &ImageOptions::default(), &cancel)?;
            resultValue(toolResult(result).map_err(|e| e.to_string())?)
        })
        .await
        .map_err(|e| e.to_string())?
    }

    pub(super) async fn media(
        &self,
        call: McpCall<'_>,
        tasks: &NativeMediaTasks,
    ) -> Result<Value, String> {
        let ws = call.target.workspace()?;
        if !mediaReadOnly(call.name) {
            ws.checkWrite()?;
        }
        let conf = readJson(&self.desktop.data, "settings.json").unwrap_or_else(|_| json!({}));
        let perms = MediaPermissions::fromConf(&conf);
        let out = executeMediaTool(
            tasks,
            &ws.directory,
            false,
            true,
            perms,
            call.name,
            &call.args,
            call.cancel,
        )
        .await
        .map_err(|e| e.to_string())?;
        resultValue(out)
    }

    fn pluginWorkspace(
        &self,
        call: &McpCall<'_>,
        binding: &McpPlugin,
        runtime: &PluginRuntime,
    ) -> Result<McpWorkspace, String> {
        let fileRead = matches!(call.name, "read" | "ls" | "glob" | "grep");
        let readOnly = match binding {
            McpPlugin::Builtin { plugin, .. } => {
                let id = plugin.id();
                if !runtime.config().builtins.isEnabled(&self.desktop.data, id) {
                    return Err("工具已禁用或未安装".into());
                }
                match id {
                    "harnessRemote" => return Err("对外 MCP 不开放远程 VPS 工具".into()),
                    "workspace" => {
                        if !workspaceToolOnMcp(call.name) {
                            return Err("对外 MCP 不开放该协作空间工具".into());
                        }
                        return call.target.collaboration(&self.desktop.data);
                    }
                    "files" => fileRead,
                    "mediaGeneration" => mediaReadOnly(call.name),
                    _ => false,
                }
            }
            McpPlugin::Native(plugin) => plugin.builtin && plugin.id == "files" && fileRead,
        };
        let workspace = call.target.workspace()?;
        if !readOnly {
            workspace.checkWrite()?;
        }
        Ok(workspace)
    }

    fn workspaceAccess(&self, grant: FileGrant) -> Result<WorkspaceAccess, String> {
        let dir = grant.workspace.clone();
        let files = Arc::new(WorkspaceFiles::open(grant)?);
        let roots = self.desktop.catalogRoots();
        let control = self.pageControl.clone();
        let policy = Arc::new(move || {
            let conf = readJson(&roots.data, "settings.json")?;
            let mode = roots.mode(&conf)?;
            let review = roots.workspaceReview(&dir)?;
            Ok(catalog::filePolicy(review, mode, control.openDocuments()))
        });
        Ok(WorkspaceAccess {
            files,
            policy,
            vision: false,
        })
    }

    fn pluginPages(&self, ws: &McpWorkspace, workbench: Workbench) -> Arc<PageInteractions> {
        let canvasCaller = ws
            .connection
            .as_ref()
            .filter(|_| workbench != Workbench::Missing)
            .map(|conn| {
                Arc::new(PageControlCanvasCaller {
                    control: self.pageControl.clone(),
                    connectionId: conn.id.clone(),
                    instanceId: conn.instanceId,
                    directory: ws.directory.to_string_lossy().into_owned(),
                    canvasId: ws.canvasId.clone(),
                }) as Arc<dyn CanvasCaller>
            });
        Arc::new(PageInteractions {
            canvasCaller,
            ..Default::default()
        })
    }

    pub(super) async fn plugin(
        &self,
        call: McpCall<'_>,
        binding: &McpPlugin,
        runtime: &Arc<PluginRuntime>,
        workbench: Workbench,
    ) -> Result<Value, String> {
        let ws = self.pluginWorkspace(&call, binding, runtime)?;
        let target = call.runTarget();
        let builtin = match binding {
            McpPlugin::Builtin { .. } => true,
            McpPlugin::Native(plugin) => plugin.builtin,
        };
        let grant = self.grant(&ws, builtin);
        let trusted = Arc::new(TrustedContext {
            sessionId: target.sessionId.clone(),
            workspace: Some(ws.directory.clone()),
            workspaceId: Some(ws.directory.to_string_lossy().into_owned()),
            codaId: None,
            leaseClient: Some(grant.clientId.clone()),
            isOwner: true,
            isLocalDevice: true,
            restricted: false,
            mobile: false,
            accountScope: currentAccountScope(self.desktop.account().map(Arc::as_ref)).await,
        });
        let workspaceAccess = Some(self.workspaceAccess(grant)?);
        let pages = self.pluginPages(&ws, workbench);
        let executor: Arc<dyn ApprovedExecutor> = match binding {
            McpPlugin::Builtin { plugin, config } => {
                Arc::new(crate::builtinTools::BuiltinToolExecutor {
                    plugin: *plugin,
                    config: config.clone(),
                    runtime: runtime.clone(),
                    host: Some(self.desktop.clone()),
                    model: None,
                    context: trusted,
                    pages,
                    workspaceAccess,
                })
            }
            McpPlugin::Native(plugin) => runtime.executor(plugin, trusted, pages, workspaceAccess),
        };
        let review = self
            .desktop
            .mcpReview(&ws.directory)
            .map_err(|e| e.to_string())?;
        let policy = self.catalog.policy().map_err(|e| e.to_string())?;
        let science = self.desktop.science().map_err(|e| e.to_string())?;
        let (_approval, approved) = makeMcpApprovedCall(
            policy,
            review,
            target,
            call.name,
            call.args,
            McpScope::Tool(science),
            call.cancel,
        )
        .await
        .map_err(|e| e.to_string())?;
        let out = executor
            .execute(approved, call.cancel.clone(), Arc::new(|_| {}))
            .await
            .map_err(|e| e.to_string())?;
        resultValue(out)
    }
}
