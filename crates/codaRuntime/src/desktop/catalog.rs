//! 从宿主授权的实际实例创建当前运行的工具目录。
#![allow(non_snake_case)]
mod active;
mod collab;
mod discovery;
mod host;
mod register;
mod selection;
mod state;
use super::DesktopHost;
use crate::plugins::PluginRuntime;
use crate::{
    approval::{ApprovalHost, ApprovalOptions, ApprovedCall, Asker, TurnApproval},
    delegation::Delegation,
    driver::{ApprovedExecutor, DriverHandles, DriverTools, UpdateSink},
    files::{FileGrant, FilePolicyProvider, FilePolicySnapshot, WorkspaceFiles, WorkspaceMode},
    interactions::PageInteractions,
    memory::{MemoryContext, MemoryStore},
    model::BoundModel,
    policy::BotPolicy,
    profile::{Profile, ScienceState, Workbench},
    registry::tools::{ResolveDirectory, registrationFromRaw},
    tools::{
        Bindings, PluginState, RunTarget, RunTools, SingleReference, Source, ToolCatalog,
        ToolChange, ToolSnapshot,
    },
};
use active::Live;
use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use coda_contracts::{KernelToolResult, ToolDescriptor};
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::Cancellation;
use parking_lot::RwLock;
use register::RegisteredTools;
use serde_json::{Value, json};
use state::Claims;
pub(crate) use state::Roots;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, OnceLock, Weak},
};
type Executors = BTreeMap<String, Arc<dyn ApprovedExecutor>>;
type Clients = BTreeMap<String, (Value, Arc<dyn ApprovedExecutor>)>;
pub(super) struct CatalogInput {
    /// 权限连接器（IM 主人回合与例行任务运行），其余回合为 None。
    pub standing: Option<Arc<dyn crate::approval::StandingGrants>>,
    pub roots: Roots,
    pub file: Option<String>,
    pub openDocuments: Arc<dyn Fn() -> Result<Vec<PathBuf>> + Send + Sync>,
    pub profile: Profile,
    pub target: RunTarget,
    pub fileGrant: FileGrant,
    pub memory: Option<(Arc<MemoryStore>, MemoryContext)>,
    pub model: Arc<BoundModel>,
    pub policy: Arc<BotPolicy>,
    pub pages: Arc<PageInteractions>,
    pub ownerWords: Vec<String>,
    pub loadedGroups: Vec<String>,
    pub delegation: Option<Arc<Delegation>>,
    pub allowedTools: Option<Vec<String>>,
    pub collab: Option<Value>,
    pub plugins: Option<Arc<PluginRuntime>>,
    pub pinnedWorkPage: Option<(String, uuid::Uuid)>,
    pub accountScope: Option<String>,
    /// 临时会话不装配桌面操作、外部 MCP 或协作入口。
    pub access: Option<CatalogAccess>,
    pub source: crate::dispatch::RequestSource,
    pub lease: Option<String>,
    /// 回合初始安全护栏状态（污点标记与本机内容指纹，供分叉子回合、持久化目标等统一注入）。
    pub initialGuard: crate::approval::InitialTurnGuard,
    /// 持久化会话目标续跑模式句柄；仅续跑模式传入，普通回合为 None。
    pub goal: Option<Arc<crate::goal::ActiveGoalRound>>,
    /// Harness 对话的后台服务归属（规范化工作区与会话文件），仅本机终端开放时传入。
    pub services: Option<crate::shell::services::Owner>,
    /// 宿主按通道额外注入的原生工具（如群聊 `replyInGroup` / `interruptGroupMember`）。
    pub extraHostTools: Vec<(ToolDescriptor, Arc<dyn ApprovedExecutor>)>,
}

pub(super) struct CatalogAccess {
    host: Arc<DesktopHost>,
    resolveDirectory: ResolveDirectory,
    checkWorkbench: Arc<dyn Fn() -> Result<Workbench> + Send + Sync>,
    checkScience: Arc<dyn Fn() -> Result<ScienceState> + Send + Sync>,
}

impl DesktopHost {
    pub(super) fn catalogAccess(&self, context: &crate::request::RequestContext) -> CatalogAccess {
        let host = Arc::new(self.clone());
        let resolver = host.clone();
        let work = host.clone();
        let science = host.clone();
        let context = context.clone();
        CatalogAccess {
            host,
            resolveDirectory: Arc::new(move |dir| {
                resolver
                    .resolveWorkspace(&context, dir)
                    .map_err(|e| e.message)
            }),
            checkWorkbench: Arc::new(move || work.workbench()),
            checkScience: Arc::new(move || science.science()),
        }
    }

    pub(super) async fn pluginAccountScope(&self) -> Option<String> {
        self.plugins.as_ref()?;
        crate::plugins::currentAccountScope(self.account().map(Arc::as_ref)).await
    }

    /// 各 MCP 入口共用宿主的路径快照。只把目录传给插件的策略回调。
    pub(super) fn catalogRoots(&self) -> Roots {
        Roots {
            data: self.data.clone(),
            bots: self.bots.clone(),
            bundle: self.bundleTools.clone(),
            protected: self.protectedRoots.clone(),
        }
    }

    pub(super) fn mcpReview(
        &self,
        cwd: &std::path::Path,
    ) -> Result<crate::policy::TrustedReviewContext> {
        let mut review = self.catalogRoots().workspaceReview(cwd)?;
        review.mode = crate::policy::PermissionMode::Full;
        Ok(review)
    }
}

/// 普通回合和对外 MCP 使用相同的受保护路径与技能集合。各入口负责取得当前模式和打开的文档。
pub(super) fn filePolicy(
    mut review: crate::policy::TrustedReviewContext,
    mode: WorkspaceMode,
    openDocuments: Vec<PathBuf>,
) -> FilePolicySnapshot {
    FilePolicySnapshot {
        mode,
        protectedPaths: review
            .protectedPluginPaths
            .into_iter()
            .map(PathBuf::from)
            .collect(),
        openDocuments,
        builtinSkills: review
            .builtinNames
            .remove(&crate::policy::BuiltinKind::Skill)
            .into_iter()
            .flatten()
            .collect(),
    }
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
struct SingleSelection<'a> {
    refs: &'a [SingleReference],
    clients: Clients,
    asker: Option<Arc<dyn Asker>>,
}
pub(super) async fn open(input: CatalogInput, cancel: &CancellationToken) -> Result<OpenedCatalog> {
    assemble(input, None, cancel).await
}
pub(super) async fn single(
    input: CatalogInput,
    refs: &[SingleReference],
    clients: Clients,
    asker: Option<Arc<dyn Asker>>,
    cancel: &CancellationToken,
) -> Result<OpenedCatalog> {
    assemble(
        input,
        Some(SingleSelection {
            refs,
            clients,
            asker,
        }),
        cancel,
    )
    .await
}
/// 在扫描插件之前校验目录、绑定和身份，之后的登记只使用已打开的文件句柄。
struct Workspace {
    files: Arc<WorkspaceFiles>,
    policy: FilePolicyProvider,
    cwd: PathBuf,
    home: PathBuf,
    claims: Claims,
}

impl Workspace {
    fn open(input: &CatalogInput) -> Result<Self> {
        let roots = &input.roots;
        let grant = &input.fileGrant;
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
        let files = Arc::new(WorkspaceFiles::open(grant.clone()).map_err(anyhow::Error::msg)?);
        let cwd = files.cwd();
        let settingsEditable = input.profile.editsSettings();
        roots.review(&home, &cwd, grant.botStoreId.is_some(), settingsEditable)?;
        let claims = roots.claims(input.file.as_deref())?;
        if let Some(file) = input.file.as_deref() {
            let canonWorkspace = coda_core::path::canonicalizePath(&grant.workspace)?;
            let canonBots = coda_core::path::canonicalizePath(&roots.bots)?;
            ensure!(
                grant.botStoreId.as_deref() == Some(crate::desktop::reads::storeId(file).as_str())
                    && coda_core::path::isSameOrWithinPath(&canonBots, &canonWorkspace)
                    && coda_core::path::isSameOrWithinPath(&canonWorkspace, &canonBots),
                "Bot 文件授权与登记身份不符"
            );
        }
        if let Some(bound) = &grant.boundWorkspace {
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
        let policy = {
            let roots = roots.clone();
            let home = home.clone();
            let cwd = cwd.clone();
            let bot = input.file.is_some();
            let docs = input.openDocuments.clone();
            let workspaceAvailable = input.profile.hasWorkspace();
            Arc::new(move || {
                ensure!(
                    workspaceAvailable,
                    "此对话未提供工作目录，无法使用文件或媒体操作"
                );
                let review = roots.review(&home, &cwd, bot, settingsEditable)?;
                Ok(filePolicy(review, roots.mode(&roots.conf()?)?, docs()?))
            })
        };
        Ok(Self {
            files,
            policy,
            cwd,
            home,
            claims,
        })
    }
}

impl CatalogInput {
    fn isMember(&self) -> bool {
        self.delegation
            .as_ref()
            .is_some_and(|d| d.teamMember().is_some())
    }

    fn validateCollaboration(&self, single: bool) -> Result<()> {
        if let Some(collab) = &self.collab {
            ensure!(
                !single
                    && self.allowedTools.is_none()
                    && !self.isMember()
                    && self.profile.channel().is_some()
                    && self.profile.ownerContext()
                    && !self.profile.chatOnly()
                    && collab["file"].as_str() == self.file.as_deref()
                    && collab["depth"].as_u64().is_some(),
                "协作上下文与本轮身份不符"
            );
        }
        Ok(())
    }
}

async fn assemble(
    mut input: CatalogInput,
    single: Option<SingleSelection<'_>>,
    cancel: &CancellationToken,
) -> Result<OpenedCatalog> {
    ensure!(!cancel.is_cancelled(), "运行已取消");
    let workspace = Workspace::open(&input)?;
    let conf = input.roots.conf()?;
    let mode = input.roots.mode(&conf)?;
    input.validateCollaboration(single.is_some())?;

    let host = input.access.as_ref().map(|access| access.host.as_ref());
    let page = host.and_then(DesktopHost::pageControl);
    let media = host.and_then(DesktopHost::nativeMedia);
    let probe = discovery::Discovery {
        roots: input.roots.clone(),
        profile: input.profile.clone(),
        target: input.target.clone(),
        mediaFallback: page.is_some() && media.is_some(),
        plugins: input.plugins.clone(),
    };
    let discovered = probe.get(&conf, mode).await;
    let gates = discovered.gates();
    let mut tools = RegisteredTools::fromDiscovery(&input, &workspace, discovered, mode, &conf)?;
    if single.is_none()
        && !input.profile.chatOnly()
        && let (Some(access), Some(page)) = (&input.access, page)
    {
        tools.hostTools(&input, &workspace, access, page).await?;
    }
    tools
        .turnTools(&mut input, &workspace, &conf, single.is_some(), cancel)
        .await?;
    let selected = tools.select(&mut input, &workspace.claims, single)?;
    Live::open(input, workspace, probe, tools, selected, gates).await
}
pub(crate) use discovery::{SingleProbe, singleDescriptors};

fn filterAllowed(snapshot: &mut ToolSnapshot, allowed: Option<&[String]>) {
    if let Some(names) = allowed {
        snapshot
            .tools
            .retain(|tool| names.iter().any(|n| n == tool.name()));
    }
}
