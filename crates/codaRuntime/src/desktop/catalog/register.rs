//! 有序工具清单与同名执行器、展示信息。插件描述由发现阶段给出，额外工具在登记时追加。
use super::{CatalogInput, Executors, Workspace};
use crate::{
    driver::{ApprovedExecutor, FileExecutor, MemoryExecutor, ShellExecutor},
    files::{FileGrant, ImageOptions, WorkspaceFiles, WorkspaceMode},
    plugins::{ReadyPlugin, TrustedContext, WorkspaceAccess},
    registry::{
        discovery::{Discovered, ReadyBuiltinPlugin},
        tools::registrationFromRaw,
    },
    shell::{self, ShellMode},
    tools::{Source, ToolCatalog},
};
use anyhow::{Result, ensure};
use coda_kernel::embedded::CancellationToken;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};

pub(super) struct RegisteredTools {
    pub(super) catalog: ToolCatalog,
    pub(super) executors: Executors,
    pub(super) metadata: BTreeMap<String, Value>,
}

impl RegisteredTools {
    fn bind(&mut self, name: &str, executor: Arc<dyn ApprovedExecutor>) -> Result<()> {
        ensure!(
            self.executors.insert(name.to_owned(), executor).is_none(),
            "重复的原生工具"
        );
        Ok(())
    }

    pub(super) fn host(
        &mut self,
        descriptors: impl IntoIterator<Item = Value>,
        executor: Arc<dyn ApprovedExecutor>,
    ) -> Result<()> {
        self.add(Source::Host, descriptors, executor)
    }

    fn add(
        &mut self,
        source: Source,
        descriptors: impl IntoIterator<Item = Value>,
        executor: Arc<dyn ApprovedExecutor>,
    ) -> Result<()> {
        for raw in descriptors {
            let reg = registrationFromRaw(source.clone(), &raw)?;
            self.bind(reg.name(), executor.clone())?;
            self.metadata.insert(reg.name().into(), raw);
            self.catalog.tools.push(reg);
        }
        Ok(())
    }

    pub(super) fn fromDiscovery(
        input: &CatalogInput,
        ws: &Workspace,
        discovered: Discovered,
        mode: WorkspaceMode,
        conf: &Value,
    ) -> Result<Self> {
        let mut tools = Self {
            catalog: discovered.catalog,
            executors: Executors::new(),
            metadata: BTreeMap::new(),
        };
        tools.bindPlugins(input, ws, &discovered.builtin, &discovered.native)?;
        if !discovered.nativeWorkspace && !input.profile.chatOnly() {
            tools.add(
                Source::Plugin("files".into()),
                mode.descriptors(),
                Arc::new(FileExecutor {
                    files: ws.files.clone(),
                    policy: ws.policy.clone(),
                    image: ImageOptions {
                        vision: input.model.description().vision,
                        ..Default::default()
                    },
                }),
            )?;
        }
        if discovered.nativeMedia
            && input.profile.hasWorkspace()
            && let Some(tasks) = input
                .access
                .as_ref()
                .and_then(|access| access.host.nativeMedia())
                .cloned()
        {
            let perms = crate::registry::media::MediaPermissions::fromConf(conf);
            let descriptors = crate::registry::media::mediaDescriptors(perms);
            if !descriptors.is_empty() {
                tools.add(
                    Source::Plugin("mediaGeneration".into()),
                    descriptors,
                    Arc::new(crate::registry::media::NativeMediaExecutor {
                        tasks,
                        workspace: input.fileGrant.workspace.clone(),
                        restricted: input.profile.restricted(),
                        isOwner: !input.profile.restricted() && input.profile.sender().owner,
                        perms,
                    }),
                )?;
            }
        }

        Ok(tools)
    }

    fn bindPlugins(
        &mut self,
        input: &CatalogInput,
        ws: &Workspace,
        builtin: &[ReadyBuiltinPlugin],
        native: &[ReadyPlugin],
    ) -> Result<()> {
        let Some(runtime) = &input.plugins else {
            return Ok(());
        };
        let workspace = &input.fileGrant.workspace;
        let leaseClient = &input.fileGrant.clientId;

        // 授权后的调用身份只来自本轮已验证的入口，插件与页面都不能改写。
        let hasWorkspace = input.profile.hasWorkspace();
        let context = Arc::new(TrustedContext {
            sessionId: input.target.sessionId.clone(),
            workspace: hasWorkspace.then(|| workspace.clone()),
            workspaceId: hasWorkspace.then(|| workspace.to_string_lossy().into_owned()),
            codaId: input.file.clone(),
            leaseClient: Some(leaseClient.clone()),
            isOwner: !input.profile.restricted() && input.profile.sender().owner,
            isLocalDevice: input.profile.isLocalHost(),
            restricted: input.profile.restricted(),
            mobile: false,
            accountScope: input.accountScope.clone(),
        });
        // 受限会话对内置 workspace 仍须放行只读文件工具（WorkspaceFiles 自身按 FileGrant.restricted 约束边界）；
        // 服务桥（assets / pluginBuilder 等）在 coda_host 与 TurnService 两处均按 restricted 拒绝。
        // 与对外 MCP 一致：仅向随包内置插件提供 userHome（用于展开 ~），第三方插件传 userHome: None。
        let builtinWorkspaceAccess = hasWorkspace.then(|| WorkspaceAccess {
            files: ws.files.clone(),
            policy: ws.policy.clone(),
            vision: input.model.description().vision,
        });
        let thirdPartyWorkspaceAccess =
            if hasWorkspace && native.iter().any(|plugin| !plugin.builtin) {
                let thirdPartyGrant = FileGrant {
                    userHome: None,
                    ..input.fileGrant.clone()
                };
                let restrictedFiles =
                    Arc::new(WorkspaceFiles::open(thirdPartyGrant).map_err(anyhow::Error::msg)?);
                Some(WorkspaceAccess {
                    files: restrictedFiles,
                    policy: ws.policy.clone(),
                    vision: input.model.description().vision,
                })
            } else {
                None
            };
        let hostArc = input
            .access
            .as_ref()
            .map(|access| access.host.clone() as Arc<dyn crate::plugins::toolAccess::ToolAccess>);
        for builtinPlugin in builtin {
            let executor: Arc<dyn ApprovedExecutor> =
                Arc::new(crate::builtinTools::BuiltinToolExecutor {
                    plugin: builtinPlugin.plugin,
                    config: builtinPlugin.config.clone(),
                    runtime: runtime.clone(),
                    host: hostArc.clone(),
                    model: Some(input.model.clone()),
                    context: context.clone(),
                    pages: input.pages.clone(),
                    workspaceAccess: builtinWorkspaceAccess.clone(),
                });
            for spec in &builtinPlugin.tools {
                let toolName = spec.descriptor.name.to_string();
                self.bind(&toolName, executor.clone())?;
                let mut meta = serde_json::Map::new();
                if let Some(ref label) = spec.label {
                    meta.insert("label".into(), json!(label));
                }
                if let Some(ref mode) = spec.executionMode {
                    meta.insert("executionMode".into(), json!(mode));
                }
                if !meta.is_empty() {
                    self.metadata.insert(toolName, Value::Object(meta));
                }
            }
        }
        for plugin in native {
            let workspaceAccess = if plugin.builtin {
                builtinWorkspaceAccess.clone()
            } else {
                thirdPartyWorkspaceAccess.clone()
            };
            let executor: Arc<dyn ApprovedExecutor> = runtime.executor(
                plugin,
                context.clone(),
                input.pages.clone(),
                workspaceAccess,
            );
            for tool in &plugin.tools {
                self.bind(tool.name.as_str(), executor.clone())?;
            }
        }

        Ok(())
    }

    pub(super) async fn turnTools(
        &mut self,
        input: &mut CatalogInput,
        ws: &Workspace,
        conf: &Value,
        single: bool,
        cancel: &CancellationToken,
    ) -> Result<()> {
        for (desc, executor) in std::mem::take(&mut input.extraHostTools) {
            let val = serde_json::to_value(desc)?;
            self.host([val], executor)?;
        }
        if !input.profile.restricted() && !input.profile.chatOnly() && input.file.is_some() {
            self.host(
                shell::descriptor(ShellMode::Coda),
                Arc::new(ShellExecutor {
                    cwd: ws.cwd.clone(),
                    shellPath: None,
                    mode: ShellMode::Coda,
                    services: None,
                }),
            )?;
        } else if let Some(owner) = input.services.clone()
            && input.profile.hasHarnessShell()
            && let Some(bash) = shell::descriptor(ShellMode::Work)
        {
            self.host(
                std::iter::once(bash).chain(shell::serviceDescriptors()),
                Arc::new(ShellExecutor {
                    cwd: ws.cwd.clone(),
                    shellPath: None,
                    mode: ShellMode::Work,
                    services: Some(owner),
                }),
            )?;
        }
        if !input.profile.chatOnly()
            && let Some((store, context)) = input.memory.take()
            && conf
                .pointer("/settings/memory/enabled")
                .or_else(|| conf.pointer("/settings/personalization/memoryEnabled"))
                != Some(&Value::Bool(false))
        {
            // 记忆卡授权只按主记忆库记与核对：QQ 会话库的卡不交给权限连接器，否则核对时在主库查不到会被当作已删除撤掉。
            let standing = input.standing.clone().filter(|_| {
                input
                    .access
                    .as_ref()
                    .is_none_or(|access| Arc::ptr_eq(access.host.memory(), &store))
            });
            self.host(
                [context.descriptor()],
                Arc::new(MemoryExecutor {
                    embedder: store.embedder(&input.model).await?,
                    store,
                    context,
                    standing,
                }),
            )?;
        }
        if let Some(d) = input.delegation.as_ref() {
            self.add(
                if input.isMember() {
                    Source::Team
                } else {
                    Source::Host
                },
                d.descriptors(),
                d.clone(),
            )?;
        }
        if let Some(goalRound) = input.goal.clone()
            && !single
            && !input.profile.chatOnly()
        {
            self.host(
                [crate::goal::updateGoalDescriptor()],
                Arc::new(crate::goal::UpdateGoalExecutor::new(goalRound)),
            )?;
        }
        if let Some(mcp) = input
            .access
            .as_ref()
            .and_then(|access| access.host.mcpClients())
            && !single
            && !input.profile.restricted()
            && !input.profile.chatOnly()
        {
            for tool in mcp.tools(input.file.is_some(), cancel).await? {
                let source = Source::ExternalMcp {
                    enabled: true,
                    codaEnabled: tool.codaEnabled,
                };
                let reg = registrationFromRaw(source, &tool.descriptor)?;
                self.metadata
                    .insert(reg.name().into(), json!({"label":tool.label}));
                ensure!(
                    self.executors
                        .insert(reg.name().into(), tool.executor)
                        .is_none(),
                    "外部 MCP 工具名称冲突"
                );
                self.catalog.tools.push(reg);
            }
        }

        Ok(())
    }
}
