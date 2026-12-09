//! 从宿主授权的实际实例创建当前运行的工具目录。
#![allow(non_snake_case)]
mod active;
mod discovery;
mod state;
use crate::plugins::{NativeState, PluginRuntime, ReadyPlugin, TrustedContext, WorkspaceAccess};
use crate::{
    approval::{ApprovalHost, ApprovalOptions, ApprovedCall, Asker, TurnApproval},
    delegation::Delegation,
    driver::{
        ApprovedExecutor, DriverFilePolicy, DriverHandles, DriverTools, FileExecutor,
        MemoryExecutor, ShellExecutor, UpdateSink,
    },
    files::{FileGrant, ImageOptions, WorkspaceFiles, WorkspaceMode},
    interactions::PageInteractions,
    mcpClient::McpClients,
    memory::{MemoryContext, MemoryStore},
    model::BoundModel,
    policy::BotPolicy,
    profile::{Profile, ScienceState, Workbench},
    registry::{
        control::PageControl,
        tools::{
            DocumentExecutor, DocumentTarget, HarnessExecutor, ResolveDirectory,
            RuntimeInfoExecutor, WorkbenchExecutor, WorkspaceFilesExecutor, documentDescriptors,
            harnessDescriptors, runtimeInfoDescriptor, workbenchDescriptor,
            workspaceFilesDescriptor,
        },
    },
    shell::{self, ShellMode},
    tools::{
        Bindings, PluginState, Registration, RunTarget, RunTools, SingleReference, Source,
        ToolCatalog, ToolChange, ToolSnapshot,
    },
};
use active::{Live, NativeGate};
use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use coda_contracts::{KernelToolResult, ToolDescriptor};
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::Cancellation;
use parking_lot::RwLock;
use serde_json::{Value, json};
use state::{Claims, Roots};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, OnceLock, Weak},
};
type Executors = BTreeMap<String, Arc<dyn ApprovedExecutor>>;
type Clients = BTreeMap<String, (Value, Arc<dyn ApprovedExecutor>)>;
pub(crate) struct CatalogInput {
    /// 权限连接器（IM 主人回合与例行任务运行），其余回合为 None。
    pub standing: Option<Arc<dyn crate::approval::StandingGrants>>,
    pub data: PathBuf,
    pub bots: PathBuf,
    pub file: Option<String>,
    pub bundleTools: Option<PathBuf>,
    pub protectedRoots: Vec<PathBuf>,
    pub openDocuments: Arc<dyn Fn() -> Result<Vec<PathBuf>> + Send + Sync>,
    pub profile: Profile,
    pub target: RunTarget,
    pub fileGrant: FileGrant,
    pub memory: Option<(Arc<MemoryStore>, MemoryContext)>,
    pub model: Arc<BoundModel>,
    pub policy: Arc<BotPolicy>,
    pub pages: Arc<PageInteractions>,
    pub canvas: Option<Value>,
    pub connectionId: Option<String>,
    pub ownerWords: Vec<String>,
    pub loadedGroups: Vec<String>,
    pub delegation: Option<Arc<Delegation>>,
    pub allowedTools: Option<Vec<String>>,
    pub collab: Option<Value>,
    /// 开发期开关启用时由原生客户端提供外部 MCP 工具，Bun 不再送入。
    pub mcp: Option<Arc<McpClients>>,
    /// N2-A：原生插件宿主。None 时所有插件仍由 Bun 工具桥提供。
    pub plugins: Option<Arc<PluginRuntime>>,
    /// N3-C：原生页面控制与原生宿主工具注册开关。None 时沿用旧路径。
    pub pageControl: Option<Arc<PageControl>>,
    pub resolveDirectory: Option<ResolveDirectory>,
    pub checkWorkbench: Option<Arc<dyn Fn() -> Result<Workbench> + Send + Sync>>,
    #[cfg_attr(not(feature = "science"), allow(dead_code))]
    pub checkScience: Option<Arc<dyn Fn() -> Result<ScienceState> + Send + Sync>>,
    pub pinnedWorkPage: Option<(String, uuid::Uuid)>,
    pub accountScope: Option<String>,
    /// 仅 Coda/Work 常规回合传入，供原生协作工具复用 `DesktopHost`、`GroupBus` 与 `NativeDispatch`。
    pub host: Option<crate::desktop::DesktopHost>,
    pub source: crate::dispatch::RequestSource,
    pub lease: Option<String>,
    /// 回合初始安全护栏状态（污点标记与本机内容指纹，供分叉子回合、持久化目标等统一注入）。
    pub initialGuard: crate::approval::InitialTurnGuard,
    /// 持久化会话目标续跑模式句柄；仅续跑模式传入，普通回合为 None。
    pub goal: Option<Arc<crate::goal::ActiveGoalRound>>,
    /// Harness 对话的后台服务归属（规范化工作区与会话文件），仅本机终端开放时传入。
    pub services: Option<crate::shell::services::Owner>,
}

/// 复用桌面宿主同一份受保护路径清单（含 `<data>/toolsV2/{grants.json,bundled.json,.staging}`、`skills/.staging`、
/// 内置插件与 Bot 内部文件），供插件 `FsMounts` 与 ffmpeg/ASR 执行器写守卫共用。
pub fn protectedPaths(
    data: &std::path::Path,
    bots: &std::path::Path,
    bundleTools: Option<&std::path::Path>,
    protectedRoots: &[PathBuf],
) -> Result<Vec<PathBuf>> {
    let snapshot =
        state::collectProtectedPaths(data, bots, bundleTools, protectedRoots, true, false)?;
    Ok(snapshot.paths.into_iter().map(PathBuf::from).collect())
}

/// 复用桌面宿主同一套受保护路径、内置资源清单与只读操作表，供对外 `/mcp` 的安全校验与文件保护使用。
pub(crate) fn reviewContext(
    data: &std::path::Path,
    bots: &std::path::Path,
    bundleTools: Option<&std::path::Path>,
    protectedRoots: &[PathBuf],
    home: &std::path::Path,
    cwd: &std::path::Path,
) -> Result<crate::policy::TrustedReviewContext> {
    let roots = Roots {
        data: data.to_path_buf(),
        bots: bots.to_path_buf(),
        bundle: bundleTools.map(std::path::Path::to_path_buf),
        protected: protectedRoots.to_vec(),
    };
    roots.review(home, cwd, false, false)
}
pub(crate) struct OpenedCatalog {
    pub tools: Arc<DriverTools>,
    pub approval: Arc<TurnApproval>,
    pub descriptors: Vec<Value>,
    live: Arc<Live>,
    goal: Option<Arc<crate::goal::ActiveGoalRound>>,
}
impl OpenedCatalog {
    pub fn attach(&self, handles: DriverHandles) -> Result<()> {
        if let Some(round) = &self.goal {
            round.attachHistory(handles.history.clone());
        }
        self.live
            .handles
            .set(handles.downgrade())
            .map_err(|_| anyhow::anyhow!("目录已绑定运行"))
    }
}
struct Selection<'a> {
    refs: &'a [SingleReference],
    clients: Clients,
    asker: Option<Arc<dyn Asker>>,
}
pub(crate) async fn open(input: CatalogInput, cancel: &CancellationToken) -> Result<OpenedCatalog> {
    assemble(input, None, cancel).await
}
pub(crate) async fn single(
    input: CatalogInput,
    refs: &[SingleReference],
    clients: Clients,
    asker: Option<Arc<dyn Asker>>,
    cancel: &CancellationToken,
) -> Result<OpenedCatalog> {
    assemble(
        input,
        Some(Selection {
            refs,
            clients,
            asker,
        }),
        cancel,
    )
    .await
}
fn native(
    catalog: &mut ToolCatalog,
    source: Source,
    descriptors: Vec<Value>,
    executor: Arc<dyn ApprovedExecutor>,
    execs: &mut Executors,
    metadata: &mut BTreeMap<String, Value>,
) -> Result<()> {
    for raw in descriptors {
        let reg = registration(source.clone(), &raw)?;
        ensure!(
            execs.insert(reg.name().into(), executor.clone()).is_none(),
            "重复的原生工具"
        );
        metadata.insert(reg.name().into(), raw);
        catalog.tools.push(reg);
    }
    Ok(())
}
fn registration(source: Source, raw: &Value) -> Result<Registration> {
    Ok(Registration {
        source,
        descriptor: serde_json::from_value(
            json!({"name":raw["name"],"description":raw["description"],"parameters":raw["parameters"]}),
        )?,
        guidelines: raw
            .get("promptGuidelines")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?
            .unwrap_or_default(),
    })
}
async fn assemble(
    input: CatalogInput,
    single: Option<Selection<'_>>,
    cancel: &CancellationToken,
) -> Result<OpenedCatalog> {
    ensure!(!cancel.is_cancelled(), "运行已取消");
    let roots = Roots {
        data: input.data,
        bots: input.bots,
        bundle: input.bundleTools,
        protected: input.protectedRoots,
    };
    let grant = input.fileGrant;
    let leaseClient = grant.clientId.clone();
    ensure!(
        grant.restricted == input.profile.restricted()
            && grant.botStoreId.is_some() == input.file.is_some()
            && input.file.is_some() == input.profile.channel().is_some(),
        "文件授权与入口不符"
    );
    let home = grant
        .userHome
        .clone()
        .or_else(std::env::home_dir)
        .context("缺少用户主目录")?;
    let workspace = grant.workspace.clone();
    let store = grant.botStoreId.clone();
    let bound = grant.boundWorkspace.clone();
    let thirdPartyGrant = FileGrant {
        userHome: None,
        ..grant.clone()
    };
    let files = Arc::new(WorkspaceFiles::open(grant).map_err(anyhow::Error::msg)?);
    let cwd = files.cwd();
    let settingsEditable = input.profile.editsSettings();
    let _ = roots.review(&home, &cwd, store.is_some(), settingsEditable)?;
    let claims = roots.claims(input.file.as_deref())?;
    if let Some(file) = input.file.as_deref() {
        let canonWorkspace = coda_core::path::canonicalizePath(&workspace)?;
        let canonBots = coda_core::path::canonicalizePath(&roots.bots)?;
        ensure!(
            store.as_deref() == Some(crate::desktop::reads::storeId(file).as_str())
                && coda_core::path::isSameOrWithinPath(&canonBots, &canonWorkspace)
                && coda_core::path::isSameOrWithinPath(&canonWorkspace, &canonBots),
            "Bot 文件授权与登记身份不符"
        );
    }
    if let Some(bound) = &bound {
        let registered = claims
            .workspace
            .as_deref()
            .context("Bot 的目录绑定已撤销")?;
        let canonReg = coda_core::path::canonicalizePath(std::path::Path::new(registered))?;
        let canonBound = coda_core::path::canonicalizePath(bound)?;
        ensure!(
            coda_core::path::isSameOrWithinPath(&canonBound, &canonReg)
                && coda_core::path::isSameOrWithinPath(&canonReg, &canonBound),
            "Bot 的目录绑定已变更"
        );
    }
    let conf = roots.conf()?;
    let mode = roots.mode(&conf)?;
    let nativeRegistry = input.pageControl.is_some();
    let member = input.delegation.as_ref().and_then(|d| d.teamMember());
    let nativeCollab = if let Some(collab) = input.collab {
        ensure!(
            single.is_none()
                && input.allowedTools.is_none()
                && member.is_none()
                && input.profile.channel().is_some()
                && input.profile.ownerContext()
                && !input.profile.chatOnly()
                && collab["file"].as_str() == input.file.as_deref()
                && collab["depth"].as_u64().is_some(),
            "协作上下文与本轮身份不符"
        );
        nativeRegistry.then_some(collab)
    } else {
        None
    };
    let isMember = member.is_some();
    let memberSelection = input
        .delegation
        .as_ref()
        .and_then(|d| d.memberSelection())
        .map(<[String]>::to_vec);
    let _ = (&workspace, &store, &bound, &input.connectionId, &input.canvas);
    let probe = discovery::Discovery {
        roots: roots.clone(),
        profile: input.profile.clone(),
        target: input.target.clone(),
        nativeRegistry,
        plugins: input.plugins.clone(),
    };
    let mut discovered = probe.get(cancel).await?;
    let gates = discovered.gates();
    let mut executors = Executors::new();
    let filePolicy = {
        let roots = roots.clone();
        let home = home.clone();
        let cwd = cwd.clone();
        let bot = input.file.is_some();
        let docs = input.openDocuments;
        let workspaceAvailable = input.profile.hasWorkspace();
        Arc::new(move || {
            ensure!(
                workspaceAvailable,
                "此对话未提供工作目录，无法使用文件或媒体操作"
            );
            let r = roots.review(&home, &cwd, bot, settingsEditable)?;
            Ok(DriverFilePolicy {
                mode: roots.mode(&roots.conf()?)?,
                protectedPaths: r
                    .protectedPluginPaths
                    .into_iter()
                    .map(PathBuf::from)
                    .collect(),
                openDocuments: docs()?,
                builtinSkills: r
                    .builtinNames
                    .get(&crate::policy::BuiltinKind::Skill)
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect(),
            })
        })
    };
    let mut metadata = BTreeMap::new();
    if let Some(runtime) = &input.plugins {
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
            files: files.clone(),
            policy: filePolicy.clone(),
            vision: input.model.description().vision,
        });
        let thirdPartyWorkspaceAccess = if hasWorkspace
            && discovered.native.iter().any(|plugin| !plugin.builtin)
        {
            let restrictedFiles =
                Arc::new(WorkspaceFiles::open(thirdPartyGrant).map_err(anyhow::Error::msg)?);
            Some(WorkspaceAccess {
                files: restrictedFiles,
                policy: filePolicy.clone(),
                vision: input.model.description().vision,
            })
        } else {
            None
        };
        let hostArc = input.host.clone().map(Arc::new);
        for builtinPlugin in &discovered.builtin {
            let executor: Arc<dyn ApprovedExecutor> =
                Arc::new(crate::builtinTools::BuiltinToolExecutor {
                    plugin: builtinPlugin.plugin,
                    config: builtinPlugin.config.clone(),
                    runtime: runtime.clone(),
                    host: hostArc.clone(),
                    context: context.clone(),
                    pages: input.pages.clone(),
                    workspaceAccess: builtinWorkspaceAccess.clone(),
                });
            for spec in &builtinPlugin.tools {
                let toolName = spec.descriptor.name.to_string();
                ensure!(
                    executors.insert(toolName.clone(), executor.clone()).is_none(),
                    "重复的原生工具"
                );
                let mut meta = serde_json::Map::new();
                if let Some(ref label) = spec.label {
                    meta.insert("label".into(), json!(label));
                }
                if let Some(ref mode) = spec.executionMode {
                    meta.insert("executionMode".into(), json!(mode));
                }
                if !meta.is_empty() {
                    metadata.insert(toolName, Value::Object(meta));
                }
            }
        }
        for plugin in &discovered.native {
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
                ensure!(
                    executors
                        .insert(tool.name.to_string(), executor.clone())
                        .is_none(),
                    "重复的原生工具"
                );
            }
        }
    }
    let mut allowedTools = input.allowedTools;
    if !discovered.nativeWorkspace && !input.profile.chatOnly() {
        native(
            &mut discovered.catalog,
            Source::Plugin("files".into()),
            mode.descriptors(),
            Arc::new(FileExecutor {
                files: files.clone(),
                policy: filePolicy.clone(),
                image: ImageOptions {
                    vision: input.model.description().vision,
                    ..Default::default()
                },
            }),
            &mut executors,
            &mut metadata,
        )?;
    }
    if discovered.nativeMedia
        && input.profile.hasWorkspace()
        && let Some(tasks) = crate::media::defaultNativeMedia()
    {
        let perms = crate::registry::media::MediaPermissions::fromConf(&conf);
        let descriptors = crate::registry::media::mediaDescriptors(perms);
        if !descriptors.is_empty() {
            native(
                &mut discovered.catalog,
                Source::Plugin("mediaGeneration".into()),
                descriptors,
                Arc::new(crate::registry::media::NativeMediaExecutor {
                    tasks,
                    workspace: workspace.clone(),
                    restricted: input.profile.restricted(),
                    isOwner: !input.profile.restricted() && input.profile.sender().owner,
                    perms,
                }),
                &mut executors,
                &mut metadata,
            )?;
        }
    }
    if nativeRegistry && single.is_none() && !input.profile.chatOnly() {
        native(
            &mut discovered.catalog,
            Source::Host,
            vec![runtimeInfoDescriptor()],
            Arc::new(RuntimeInfoExecutor),
            &mut executors,
            &mut metadata,
        )?;
        native(
            &mut discovered.catalog,
            Source::Host,
            vec![workspaceFilesDescriptor()],
            Arc::new(WorkspaceFilesExecutor {
                files: files.clone(),
                policy: filePolicy.clone(),
            }),
            &mut executors,
            &mut metadata,
        )?;
        if let Some(host) = &input.host
            && let Some(router) = host.operationRouter()
            && let Some(pageControl) = &input.pageControl
        {
            native(
                &mut discovered.catalog,
                Source::Host,
                vec![
                    crate::registry::operations::listAppOperationsDescriptor(),
                    crate::registry::operations::appOperationDescriptor(),
                ],
                Arc::new(crate::registry::operations::AppOperationsExecutor {
                    router,
                    pageControl: pageControl.clone(),
                    agentDirectory: cwd.to_string_lossy().into_owned(),
                    source: input.source.clone(),
                    localClient: input.profile.localClient(),
                    lease: input.lease.clone(),
                }),
                &mut executors,
                &mut metadata,
            )?;
        } else {
            tracing::error!(
                "原生应用操作工具未装配：缺少 operationRouter 或 pageControl（host={}, router={}, pageControl={}）",
                input.host.is_some(),
                input
                    .host
                    .as_ref()
                    .and_then(|h| h.operationRouter())
                    .is_some(),
                input.pageControl.is_some(),
            );
        }
        let wb = input.profile.workbench();
        let checkWorkbench = input
            .checkWorkbench
            .clone()
            .unwrap_or_else(|| Arc::new(move || Ok(wb)));
        #[cfg(feature = "science")]
        let sci = input.profile.science();
        #[cfg(feature = "science")]
        let checkScience = input
            .checkScience
            .clone()
            .unwrap_or_else(|| Arc::new(move || Ok(sci)));
        if !input.profile.restricted() {
            native(
                &mut discovered.catalog,
                Source::Host,
                vec![crate::registry::otherMemory::otherAgentMemoryDescriptor()],
                Arc::new(crate::registry::otherMemory::OtherAgentMemoryExecutor {
                    userHome: home.clone(),
                }),
                &mut executors,
                &mut metadata,
            )?;
        }
        if input.profile.channel().is_some() {
            #[cfg(feature = "science")]
            if sci != ScienceState::Missing
                && let Some(resolveDirectory) = input.resolveDirectory.clone()
            {
                let sciDescs: Vec<Value> = coda_science::tools::scienceToolDescriptors(false)
                    .into_iter()
                    .filter(|d| d.name.as_str() != "openInScience" || input.profile.hasSciencePageBridge())
                    .filter(|d| d.name.as_str() != "zoteroLibrary" || !input.profile.restricted())
                    .map(serde_json::to_value)
                    .collect::<std::result::Result<_, _>>()?;
                if !sciDescs.is_empty() {
                    let outbound = if let Some(h) = &input.host {
                        h.scienceOutbound()?
                    } else {
                        Arc::new(
                            coda_science::outbound::ScienceOutbound::new()
                                .map_err(|e| anyhow::anyhow!(e.message))?,
                        )
                    };
                    let localOwner = matches!(input.source, crate::dispatch::RequestSource::Local)
                        && input.profile.localClient();
                    let relayIdentity =
                        crate::science::modelBridge::relayIdentityFromSource(&input.source);
                    let executor = Arc::new(crate::science::toolBridge::ScienceHostExecutor {
                        dataRoot: roots.data.clone(),
                        mode: coda_science::tools::ToolCatalogMode::BotGroup,
                        workspace: None,
                        clientId: input.lease.clone().or_else(|| Some(leaseClient.clone())),
                        model: input.host.as_ref().and_then(|h| h.model().cloned()),
                        memory: input
                            .host
                            .as_ref()
                            .map(|h| h.memory().clone())
                            .or_else(|| input.memory.as_ref().map(|(m, _)| m.clone())),
                        outbound,
                        restricted: input.profile.restricted(),
                        localOwner,
                        relayIdentity,
                        resolveDirectory,
                        checkScience: checkScience.clone(),
                        fallbackVisionModelId: None,
                    });
                    native(
                        &mut discovered.catalog,
                        Source::Host,
                        sciDescs,
                        executor,
                        &mut executors,
                        &mut metadata,
                    )?;
                }
            }
            if wb != Workbench::Missing
                && let Some(resolveDirectory) = input.resolveDirectory.clone()
            {
                native(
                    &mut discovered.catalog,
                    Source::Host,
                    harnessDescriptors(wb == Workbench::Enabled),
                    Arc::new(HarnessExecutor {
                        data: roots.data.clone(),
                        resolveDirectory,
                        checkWorkbench: checkWorkbench.clone(),
                    }),
                    &mut executors,
                    &mut metadata,
                )?;
            }
            if input.profile.hasWorkbenchBridge()
                && let Some((channel, authorize)) = input.pages.workbench.clone()
            {
                native(
                    &mut discovered.catalog,
                    Source::Host,
                    vec![workbenchDescriptor()],
                    Arc::new(WorkbenchExecutor {
                        channel: channel.clone(),
                        authorize: authorize.clone(),
                        checkWorkbench: checkWorkbench.clone(),
                    }),
                    &mut executors,
                    &mut metadata,
                )?;
                native(
                    &mut discovered.catalog,
                    Source::Host,
                    documentDescriptors(true),
                    Arc::new(DocumentExecutor {
                        target: DocumentTarget::Coda { channel, authorize },
                        checkWorkbench: checkWorkbench.clone(),
                    }),
                    &mut executors,
                    &mut metadata,
                )?;
            }
        } else if wb != Workbench::Missing
            && let Some(pageControl) = input.pageControl.clone()
        {
            let cwdStr = cwd.to_string_lossy().into_owned();
            let pinned = input.pinnedWorkPage.or_else(|| {
                pageControl
                    .findForWork(&cwdStr, Some(&leaseClient))
                    .map(|c| (c.id, c.instanceId))
            });
            if pinned.is_some() {
                native(
                    &mut discovered.catalog,
                    Source::Host,
                    documentDescriptors(false),
                    Arc::new(DocumentExecutor {
                        target: DocumentTarget::Work {
                            pageControl,
                            cwd: cwd.clone(),
                            leaseClient: Some(leaseClient.clone()),
                            pinned,
                        },
                        checkWorkbench: checkWorkbench.clone(),
                    }),
                    &mut executors,
                    &mut metadata,
                )?;
            }
        }
        if let Some(collab) = nativeCollab
            && let Some(host) = input.host.clone()
            && let Some(selfFile) = input.file.clone()
            && let Some(selfStoreId) = store.clone()
            && let Some(resolveDir) = input.resolveDirectory.clone()
        {
            let botsHome =
                coda_core::path::canonicalizePath(&roots.bots).unwrap_or_else(|_| roots.bots.clone());
            let roomFileOpt = collab
                .get("room")
                .filter(|r| r.is_object() && r["direct"] != true)
                .and_then(|r| r["file"].as_str())
                .map(str::to_owned);
            let hostForReg = host.clone();
            let homeForReg = botsHome.clone();
            let selfFileForReg = selfFile.clone();
            let selfStoreIdForReg = selfStoreId.clone();
            let (isGroupHost, groupRun) = tokio::task::spawn_blocking(move || -> Result<(bool, Option<crate::registry::collab::GroupRunContext>)> {
                let reg = hostForReg
                    .botRegistry()
                    .read()
                    .map_err(|e| anyhow::anyhow!(e.message))?;
                let selfMeta = reg
                    .bots
                    .get(&selfFileForReg)
                    .context("Coda 身份不匹配")?;
                let selfSummary = hostForReg
                    .readBotSummarySync(&homeForReg, &selfFileForReg, Some(&reg))
                    .map_err(|e| anyhow::anyhow!(e.message))?
                    .context("Coda 身份不匹配")?;
                ensure!(
                    selfSummary["storeId"].as_str() == Some(selfStoreIdForReg.as_str()),
                    "Coda 身份不匹配"
                );
                let isGroupHost = selfMeta.members.is_some();
                let groupRun = if let Some(roomFile) = roomFileOpt {
                    reg.bots
                        .get(&roomFile)
                        .and_then(|m| m.members.as_ref())
                        .filter(|members| members.iter().any(|m| m == &selfFileForReg))
                        .map(|roomMembers| {
                            let members = roomMembers
                                .iter()
                                .filter(|f| f.as_str() != selfFileForReg.as_str())
                                .map(|f| {
                                    let name = hostForReg
                                        .readBotSummarySync(&homeForReg, f, Some(&reg))
                                        .ok()
                                        .flatten()
                                        .and_then(|summary| {
                                            summary["name"].as_str().map(str::to_owned)
                                        })
                                        .unwrap_or_else(|| f.clone());
                                    crate::registry::groupBus::GroupMember {
                                        file: f.clone(),
                                        name,
                                    }
                                })
                                .collect();
                            crate::registry::collab::GroupRunContext {
                                file: roomFile,
                                members,
                            }
                        })
                } else {
                    None
                };
                Ok((isGroupHost, groupRun))
            })
            .await
            .context("读取 Coda 协作配置失败")??;
            let cloudRelay = collab.get("cloudRelay").and_then(|cr| {
                Some(crate::registry::collab::CollabCloudRelay {
                    tenant: cr["tenant"].as_str()?.to_owned(),
                    userId: cr["userId"].as_str()?.to_owned(),
                })
            });
            let collabCtx = crate::registry::collab::CollabContext {
                groupBus: host.groupBus().clone(),
                dispatch: host.weakDispatch(),
                host,
                data: roots.data.clone(),
                home: botsHome,
                selfFile,
                selfStoreId,
                isGroupHost,
                modelId: input.model.description().modelId.clone(),
                localClient: input.profile.localClient(),
                restricted: input.profile.restricted(),
                depth: collab["depth"].as_u64().unwrap_or(0) as u32,
                sessionId: input.target.sessionId.clone(),
                runId: input.target.runId.clone(),
                groupRun,
                cloudRelay,
                question: input.pages.question.clone(),
                resolveDirectory: resolveDir,
                plugins: input.plugins.clone(),
                enableTodoPlan: true,
            };
            let collabDescs = crate::registry::collab::buildCollabDescriptors(&collabCtx);
            native(
                &mut discovered.catalog,
                Source::Host,
                collabDescs,
                Arc::new(crate::registry::collab::CollabExecutor { ctx: collabCtx }),
                &mut executors,
                &mut metadata,
            )?;
        }
    }
    if !input.profile.restricted() && !input.profile.chatOnly() && input.file.is_some() {
        native(
            &mut discovered.catalog,
            Source::Host,
            shell::descriptor(ShellMode::Coda).into_iter().collect(),
            Arc::new(ShellExecutor {
                cwd: cwd.clone(),
                shellPath: None,
                mode: ShellMode::Coda,
                services: None,
            }),
            &mut executors,
            &mut metadata,
        )?;
    } else if let Some(owner) = input.services.clone()
        && input.profile.hasHarnessShell()
        && let Some(bash) = shell::descriptor(ShellMode::Work)
    {
        native(
            &mut discovered.catalog,
            Source::Host,
            std::iter::once(bash)
                .chain(shell::serviceDescriptors())
                .collect(),
            Arc::new(ShellExecutor {
                cwd: cwd.clone(),
                shellPath: None,
                mode: ShellMode::Work,
                services: Some(owner),
            }),
            &mut executors,
            &mut metadata,
        )?;
    }
    if !input.profile.chatOnly()
        && let Some((store, context)) = input.memory
        && conf
            .pointer("/settings/memory/enabled")
            .or_else(|| conf.pointer("/settings/personalization/memoryEnabled"))
            != Some(&Value::Bool(false))
    {
        // 记忆卡授权只按主记忆库记与核对：QQ 会话库的卡不交给权限连接器，否则核对时在主库查不到会被当作已删除撤掉。
        let standing = input
            .standing
            .clone()
            .filter(|_| input.host.as_ref().is_none_or(|host| Arc::ptr_eq(host.memory(), &store)));
        native(
            &mut discovered.catalog,
            Source::Host,
            vec![context.descriptor()],
            Arc::new(MemoryExecutor {
                embedder: input.model.embedding(&store).await?,
                store,
                context,
                standing,
            }),
            &mut executors,
            &mut metadata,
        )?;
    }
    if let Some(d) = input.delegation.as_ref() {
        native(
            &mut discovered.catalog,
            if isMember { Source::Team } else { Source::Host },
            d.descriptors(),
            d.clone(),
            &mut executors,
            &mut metadata,
        )?;
    }
    let goal = input.goal;
    if let Some(goalRound) = goal.clone()
        && single.is_none()
        && !input.profile.chatOnly()
    {
        native(
            &mut discovered.catalog,
            Source::Host,
            vec![crate::goal::updateGoalDescriptor()],
            Arc::new(crate::goal::UpdateGoalExecutor::new(goalRound)),
            &mut executors,
            &mut metadata,
        )?;
    }
    if let Some(mcp) = input.mcp.as_ref()
        && single.is_none()
        && !input.profile.restricted()
        && !input.profile.chatOnly()
    {
        for tool in mcp.tools(input.file.is_some(), cancel).await? {
            let source = Source::ExternalMcp {
                enabled: true,
                codaEnabled: tool.codaEnabled,
            };
            let reg = registration(source, &tool.descriptor)?;
            metadata.insert(reg.name().into(), json!({"label":tool.label}));
            ensure!(
                executors.insert(reg.name().into(), tool.executor).is_none(),
                "外部 MCP 工具名称冲突"
            );
            discovered.catalog.tools.push(reg);
        }
    }
    let (run, mut snapshot, asker) = if let Some(selection) = single {
        let tools = crate::tools::singleAgentTools(
            &input.profile,
            &discovered.catalog,
            selection.refs,
            &input.policy,
            Cancellation::new(),
        )?;
        for (name, (raw, executor)) in selection.clients {
            ensure!(
                tools
                    .iter()
                    .any(|r| r.name() == name && r.source == Source::Client),
                "未授权的页面工具"
            );
            metadata.insert(name.clone(), raw);
            ensure!(executors.insert(name, executor).is_none(), "页面工具冲突");
        }
        (
            None,
            ToolSnapshot {
                tools,
                revision: 1,
                groups: vec![],
                loaded: vec![],
            },
            selection.asker,
        )
    } else if isMember {
        let allowed = allowedTools.as_mut().context("成员缺少宿主工具白名单")?;
        let private = discovered
            .catalog
            .tools
            .iter()
            .filter(|t| matches!(t.source, Source::TeamPlugin(_)))
            .cloned()
            .collect::<Vec<_>>();
        if memberSelection.is_none() {
            for t in &private {
                if !allowed.iter().any(|n| n == t.name()) {
                    allowed.push(t.name().into());
                }
            }
        }
        let support = discovered
            .catalog
            .tools
            .iter()
            .filter(|t| t.source == Source::Team)
            .cloned()
            .collect::<Vec<_>>();
        let selection = allowed
            .iter()
            .filter(|n| !support.iter().any(|t| t.name() == n.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        let tools = crate::tools::teamTools(
            &input.profile,
            &discovered.catalog,
            &claims.bindings(),
            crate::tools::TeamMember {
                selection: memberSelection.as_deref().or(Some(&selection)),
                privateTools: &private,
                supportTools: &support,
                fromSubAgent: allowed.iter().any(|n| n == "memory"),
                canDelegate: support.iter().any(|t| t.name() == "delegate"),
                coordinatorInput: support.iter().any(|t| t.name() == "requestInput"),
            },
            &input.policy,
            Cancellation::new(),
        )?;
        (
            None,
            ToolSnapshot {
                revision: 1,
                tools,
                groups: vec![],
                loaded: vec![],
            },
            input.pages.question.clone().map(|q| q as Arc<dyn Asker>),
        )
    } else {
        let run = RunTools::open(
            input.target.clone(),
            input.profile.clone(),
            &discovered.catalog,
            claims.bindings(),
            &input.loadedGroups,
            &input.policy,
            Cancellation::new(),
        )?;
        let snapshot = run.current()?.clone();
        (
            Some(run),
            snapshot,
            input.pages.question.clone().map(|q| q as Arc<dyn Asker>),
        )
    };
    filterAllowed(&mut snapshot, allowedTools.as_deref());
    #[cfg(feature = "harness")]
    let syncHost = input.host.clone();
    let live = Arc::new(Live::new(
        probe,
        run,
        discovered.catalog,
        executors,
        claims,
        input.file,
        cwd,
        home,
        input.model,
        input.policy.clone(),
        input.plugins.map(|runtime| NativeGate {
            runtime,
            plugins: gates,
        }),
        input.delegation,
        allowedTools,
        metadata,
        input.checkWorkbench,
        input.checkScience,
        settingsEditable,
    ));
    let (tools, active) = live.bind(&snapshot).await?;
    *live.active.write() = Some(active);
    let approval = Arc::new(TurnApproval::new(ApprovalOptions {
        target: input.target,
        host: live.clone(),
        policy: input.policy,
        question: asker,
        standing: input.standing.clone(),
        ownerWords: input.ownerWords,
        profile: input.profile,
        initialGuard: input.initialGuard,
    }));
    live.approval.set(Arc::downgrade(&approval)).ok();
    #[cfg(feature = "harness")]
    if let Some(host) = syncHost {
        live.syncGate.set(crate::builtinTools::syncGateFor(host)).ok();
    }
    Ok(OpenedCatalog {
        descriptors: tools.descriptors(),
        tools,
        approval,
        live,
        goal,
    })
}
pub(crate) use discovery::{SingleProbe, singleDescriptors};

fn filterAllowed(snapshot: &mut ToolSnapshot, allowed: Option<&[String]>) {
    if let Some(names) = allowed {
        snapshot
            .tools
            .retain(|tool| names.iter().any(|n| n == tool.name()));
    }
}
