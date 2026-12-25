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
    request::RequestContext,
    tools::{
        Bindings, PluginState, RunTarget, RunTools, SingleReference, Source, ToolChange,
        ToolSnapshot,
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
type Clients = BTreeMap<String, (Value, Arc<dyn ApprovedExecutor>)>;
pub(super) struct CatalogInput {
    /// 权限连接器（IM 主人回合与例行任务运行），其余回合为 None。
    pub standing: Option<Arc<dyn crate::approval::StandingGrants>>,
    pub scope: Scope,
    pub file: Option<String>,
    pub profile: Profile,
    pub target: RunTarget,
    pub fileGrant: FileGrant,
    pub memory: Option<(Arc<MemoryStore>, MemoryContext)>,
    pub model: Option<Arc<BoundModel>>,
    pub policy: Arc<BotPolicy>,
    pub pages: Arc<PageInteractions>,
    pub ownerWords: Vec<String>,
    pub loadedGroups: Vec<String>,
    pub delegation: Option<Arc<Delegation>>,
    pub allowedTools: Option<Vec<String>>,
    pub collab: Option<Collaboration>,
    pub pinnedWorkPage: Option<(String, uuid::Uuid)>,
    /// 回合初始安全护栏状态（污点标记与本机内容指纹，供分叉子回合、持久化目标等统一注入）。
    pub initialGuard: crate::approval::InitialTurnGuard,
    /// 持久化会话目标续跑模式句柄；仅续跑模式传入，普通回合为 None。
    pub goal: Option<Arc<crate::goal::ActiveGoalRound>>,
    /// Harness 对话的后台服务归属（规范化工作区与会话文件），仅本机终端开放时传入。
    pub services: Option<crate::shell::services::Owner>,
    /// 宿主按通道额外注入的原生工具（如群聊 `replyInGroup` / `interruptGroupMember`）。
    pub extraHostTools: Vec<(ToolDescriptor, Arc<dyn ApprovedExecutor>)>,
}

/// 目录、插件和可用入口都从当前宿主取得。临时会话不装配桌面操作、外部 MCP 或协作入口。
pub(super) struct Scope {
    pub roots: Roots,
    openDocuments: Arc<dyn Fn() -> Result<Vec<PathBuf>> + Send + Sync>,
    plugins: Option<Arc<PluginRuntime>>,
    accountScope: Option<String>,
    access: Option<CatalogAccess>,
}

/// 每次取策略时重查页面和原生文档会话。不持有控制路由，查询也不启动文档引擎。
pub(super) fn documentPaths(
    host: &DesktopHost,
) -> impl Fn() -> Result<Vec<PathBuf>> + Send + Sync + 'static {
    let control = host.pageControl.clone();
    #[cfg(feature = "docsSession")]
    let router = host.operationRouter();
    move || {
        let paths = control
            .as_ref()
            .map(|c| c.openDocuments())
            .unwrap_or_default();
        #[cfg(feature = "docsSession")]
        if let Some(router) = &router {
            let mut all = paths;
            all.extend(router.enter()?.target.openDocSessionPaths());
            return Ok(all);
        }
        Ok(paths)
    }
}

impl Scope {
    pub(super) async fn capture(host: &DesktopHost, caller: Option<&RequestContext>) -> Self {
        let access = caller.map(|ctx| CatalogAccess::new(host, ctx));
        let accountScope = if host.plugins.is_some() {
            crate::plugins::currentAccountScope(host.account().map(Arc::as_ref)).await
        } else {
            None
        };
        Self {
            roots: host.catalogRoots(),
            openDocuments: Arc::new(documentPaths(host)),
            plugins: host.plugins.clone(),
            accountScope,
            access,
        }
    }
}

pub(super) struct Collaboration {
    pub depth: u32,
    pub cloudRelay: Option<crate::delegation::background::CloudRelay>,
}

struct CatalogAccess {
    host: Arc<DesktopHost>,
    context: Arc<RequestContext>,
    resolveDirectory: ResolveDirectory,
    checkWorkbench: Arc<dyn Fn() -> Result<Workbench> + Send + Sync>,
    checkScience: Arc<dyn Fn() -> Result<ScienceState> + Send + Sync>,
}

impl CatalogAccess {
    fn new(host: &DesktopHost, caller: &RequestContext) -> Self {
        let host = Arc::new(host.clone());
        let resolver = host.clone();
        let work = host.clone();
        let science = host.clone();
        let context = Arc::new(caller.clone());
        Self {
            host,
            context: context.clone(),
            resolveDirectory: Arc::new(move |dir| {
                resolver
                    .resolveWorkspace(&context, dir)
                    .map_err(|e| e.message)
            }),
            checkWorkbench: Arc::new(move || work.workbench()),
            checkScience: Arc::new(move || science.science()),
        }
    }
}

impl DesktopHost {
    /// 各 MCP 入口共用宿主的路径快照。只把目录传给插件的策略回调。
    pub(super) fn catalogRoots(&self) -> Roots {
        Roots {
            data: self.data.clone(),
            bots: self.bots.clone(),
            bundle: self.bundleTools.clone(),
            protected: self.protectedRoots.clone(),
        }
    }
}

pub(crate) struct OpenedCatalog {
    pub tools: Arc<DriverTools>,
    pub approval: Arc<TurnApproval>,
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
    assemble(input, None, false, cancel).await
}

/// 仅供桌面 Bot 外部内核的受信调用，保留当前回合的审批与开关，不复用对外 MCP 的身份。
#[cfg(feature = "harness")]
pub(super) async fn forKernel(
    input: CatalogInput,
    cancel: &CancellationToken,
) -> Result<OpenedCatalog> {
    ensure!(
        input.file.is_some()
            && input.profile.ownerContext()
            && !input.profile.restricted()
            && !input.profile.chatOnly(),
        "仅主人单聊可用"
    );
    assemble(input, None, true, cancel).await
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
        false,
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
    fn open(input: &CatalogInput) -> Result<(Self, Value)> {
        let roots = &input.scope.roots;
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
        let conf = roots.conf()?;
        roots.review(
            &conf,
            &home,
            &cwd,
            grant.botStoreId.is_some(),
            settingsEditable,
        )?;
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
            let docs = input.scope.openDocuments.clone();
            let workspaceAvailable = input.profile.hasWorkspace();
            Arc::new(move || {
                ensure!(
                    workspaceAvailable,
                    "此对话未提供工作目录，无法使用文件或媒体操作"
                );
                let conf = roots.conf()?;
                let review = roots.review(&conf, &home, &cwd, bot, settingsEditable)?;
                Ok(review.filePolicy(roots.mode(&conf)?, docs()?))
            })
        };
        Ok((
            Self {
                files,
                policy,
                cwd,
                home,
                claims,
            },
            conf,
        ))
    }
}

impl CatalogInput {
    fn isMember(&self) -> bool {
        self.delegation
            .as_ref()
            .is_some_and(|d| d.teamMember().is_some())
    }

    fn validateCollaboration(&self, single: bool) -> Result<()> {
        if self.collab.is_some() {
            ensure!(
                !single
                    && self.allowedTools.is_none()
                    && !self.isMember()
                    && self.profile.channel().is_some()
                    && self.profile.ownerContext()
                    && !self.profile.chatOnly()
                    && self.file.is_some(),
                "协作上下文与本轮身份不符"
            );
        }
        Ok(())
    }
}

async fn assemble(
    mut input: CatalogInput,
    single: Option<SingleSelection<'_>>,
    external: bool,
    cancel: &CancellationToken,
) -> Result<OpenedCatalog> {
    ensure!(!cancel.is_cancelled(), "运行已取消");
    let (workspace, conf) = Workspace::open(&input)?;
    let mode = input.scope.roots.mode(&conf)?;
    input.validateCollaboration(single.is_some())?;

    let host = input
        .scope
        .access
        .as_ref()
        .map(|access| access.host.as_ref());
    let page = host.and_then(DesktopHost::pageControl);
    let media = host.and_then(DesktopHost::nativeMedia);
    let probe = discovery::Discovery {
        roots: input.scope.roots.clone(),
        profile: input.profile.clone(),
        mediaFallback: page.is_some() && media.is_some(),
        plugins: input.scope.plugins.clone(),
        // 选了不支持工具的模型时仍须能普通聊天。
        phoneTools: input.profile.phoneTools()
            && input
                .model
                .as_ref()
                .is_some_and(|m| m.description().toolCalls),
    };
    let discovered = probe.get(&conf, mode).await;
    let gates = discovered.gates();
    let mut tools = RegisteredTools::fromDiscovery(&input, &workspace, discovered, mode, &conf)?;
    if single.is_none()
        && !input.profile.chatOnly()
        && let (Some(access), Some(page)) = (&input.scope.access, page)
    {
        tools
            .hostTools(&input, &workspace, access, page, external)
            .await?;
    }
    tools
        .turnTools(
            &mut input,
            &workspace,
            &conf,
            single.is_some() || external,
            cancel,
        )
        .await?;
    let selected = tools.select(&mut input, &workspace.claims, single, external)?;
    Live::open(input, workspace, probe, tools, selected, gates).await
}
pub(super) use discovery::singleDescriptors;

fn filterAllowed(snapshot: &mut ToolSnapshot, allowed: Option<&[String]>) {
    if let Some(names) = allowed {
        snapshot
            .tools
            .retain(|tool| names.iter().any(|n| n == tool.name()));
    }
}
