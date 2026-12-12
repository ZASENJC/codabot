//! 页面和业务工具按入口装配。只有已绑定页面控制的常规回合与群成员回合进入这里。
use super::{CatalogAccess, CatalogInput, RegisteredTools, Workspace, collab};
#[cfg(feature = "science")]
use crate::profile::ScienceState;
use crate::{
    profile::Workbench,
    registry::{
        control::PageControl,
        tools::{
            DocumentExecutor, DocumentTarget, HarnessExecutor, RuntimeInfoExecutor,
            WorkbenchExecutor, WorkspaceFilesExecutor, documentDescriptors, harnessDescriptors,
            runtimeInfoDescriptor, workbenchDescriptor, workspaceFilesDescriptor,
        },
    },
};
use anyhow::Result;
#[cfg(feature = "science")]
use serde_json::Value;
use std::sync::Arc;

impl RegisteredTools {
    pub(super) async fn hostTools(
        &mut self,
        input: &CatalogInput,
        ws: &Workspace,
        access: &CatalogAccess,
        pageControl: &Arc<PageControl>,
    ) -> Result<()> {
        self.host([runtimeInfoDescriptor()], Arc::new(RuntimeInfoExecutor))?;
        self.host(
            [workspaceFilesDescriptor()],
            Arc::new(WorkspaceFilesExecutor {
                files: ws.files.clone(),
                policy: ws.policy.clone(),
            }),
        )?;

        if let Some(router) = access.host.operationRouter() {
            self.host(
                [
                    crate::registry::operations::listAppOperationsDescriptor(),
                    crate::registry::operations::appOperationDescriptor(),
                ],
                Arc::new(crate::registry::operations::AppOperationsExecutor {
                    router,
                    pageControl: pageControl.clone(),
                    agentDirectory: ws.cwd.to_string_lossy().into_owned(),
                    source: input.source.clone(),
                    localClient: input.profile.localClient(),
                    lease: input.lease.clone(),
                }),
            )?;
        } else {
            tracing::error!("原生应用操作工具未装配，应用操作路由尚未就绪");
        }
        if !input.profile.restricted() {
            self.host(
                [crate::registry::otherMemory::otherAgentMemoryDescriptor()],
                Arc::new(crate::registry::otherMemory::OtherAgentMemoryExecutor {
                    userHome: ws.home.clone(),
                }),
            )?;
        }

        if input.profile.channel().is_some() {
            #[cfg(feature = "science")]
            self.scienceTools(input, access)?;
            self.botWorkTools(input, access)?;
        } else if input.profile.workbench() != Workbench::Missing {
            self.workDocuments(input, ws, access, pageControl)?;
        }
        self.collaboration(input, access).await
    }

    #[cfg(feature = "science")]
    fn scienceTools(&mut self, input: &CatalogInput, access: &CatalogAccess) -> Result<()> {
        if input.profile.science() == ScienceState::Missing {
            return Ok(());
        }
        let sciDescs: Vec<Value> = coda_science::tools::scienceToolDescriptors(false)
            .into_iter()
            .filter(|d| d.name.as_str() != "openInScience" || input.profile.hasSciencePageBridge())
            .filter(|d| d.name.as_str() != "zoteroLibrary" || !input.profile.restricted())
            .map(serde_json::to_value)
            .collect::<std::result::Result<_, _>>()?;
        if !sciDescs.is_empty() {
            let outbound = access.host.scienceOutbound()?;
            let localOwner = matches!(input.source, crate::dispatch::RequestSource::Local)
                && input.profile.localClient();
            let relayIdentity = crate::science::modelBridge::relayIdentityFromSource(&input.source);
            let executor = Arc::new(crate::science::toolBridge::ScienceHostExecutor {
                dataRoot: input.roots.data.clone(),
                mode: coda_science::tools::ToolCatalogMode::BotGroup,
                workspace: None,
                clientId: input
                    .lease
                    .clone()
                    .or_else(|| Some(input.fileGrant.clientId.clone())),
                model: access.host.model().cloned(),
                memory: Some(access.host.memory().clone()),
                outbound,
                restricted: input.profile.restricted(),
                localOwner,
                relayIdentity,
                resolveDirectory: access.resolveDirectory.clone(),
                checkScience: access.checkScience.clone(),
                fallbackVisionModelId: None,
            });
            self.host(sciDescs, executor)?;
        }

        Ok(())
    }

    fn botWorkTools(&mut self, input: &CatalogInput, access: &CatalogAccess) -> Result<()> {
        let wb = input.profile.workbench();
        if wb != Workbench::Missing {
            self.host(
                harnessDescriptors(wb == Workbench::Enabled),
                Arc::new(HarnessExecutor {
                    data: input.roots.data.clone(),
                    resolveDirectory: access.resolveDirectory.clone(),
                    checkWorkbench: access.checkWorkbench.clone(),
                }),
            )?;
        }
        if input.profile.hasWorkbenchBridge()
            && let Some((channel, authorize)) = input.pages.workbench.clone()
        {
            self.host(
                [workbenchDescriptor()],
                Arc::new(WorkbenchExecutor {
                    channel: channel.clone(),
                    authorize: authorize.clone(),
                    checkWorkbench: access.checkWorkbench.clone(),
                }),
            )?;
            self.host(
                documentDescriptors(true),
                Arc::new(DocumentExecutor {
                    target: DocumentTarget::Coda { channel, authorize },
                    checkWorkbench: access.checkWorkbench.clone(),
                }),
            )?;
        }

        Ok(())
    }

    fn workDocuments(
        &mut self,
        input: &CatalogInput,
        ws: &Workspace,
        access: &CatalogAccess,
        pageControl: &Arc<PageControl>,
    ) -> Result<()> {
        let cwd = &ws.cwd;
        let leaseClient = &input.fileGrant.clientId;
        let cwdStr = cwd.to_string_lossy().into_owned();
        let pinned = input.pinnedWorkPage.clone().or_else(|| {
            pageControl
                .findForWork(&cwdStr, Some(leaseClient.as_str()))
                .map(|c| (c.id, c.instanceId))
        });
        if pinned.is_some() {
            self.host(
                documentDescriptors(false),
                Arc::new(DocumentExecutor {
                    target: DocumentTarget::Work {
                        pageControl: pageControl.clone(),
                        cwd: cwd.clone(),
                        leaseClient: Some(leaseClient.clone()),
                        pinned,
                    },
                    checkWorkbench: access.checkWorkbench.clone(),
                }),
            )?;
        }

        Ok(())
    }

    async fn collaboration(&mut self, input: &CatalogInput, access: &CatalogAccess) -> Result<()> {
        let Some(collab) = &input.collab else {
            return Ok(());
        };
        let (Some(selfFile), Some(selfStoreId)) =
            (input.file.clone(), input.fileGrant.botStoreId.clone())
        else {
            return Ok(());
        };
        let roots = &input.roots;
        let host = access.host.as_ref().clone();
        let botsHome =
            coda_core::path::canonicalizePath(&roots.bots).unwrap_or_else(|_| roots.bots.clone());
        let cloudRelay = collab.get("cloudRelay").and_then(|cr| {
            Some(crate::delegation::background::CloudRelay {
                tenant: cr["tenant"].as_str()?.to_owned(),
                userId: cr["userId"].as_str()?.to_owned(),
            })
        });
        let collabCtx = crate::registry::collab::CollabContext {
            dispatch: host.weakDispatch(),
            botRegistry: host.botRegistry().clone(),
            sessions: collab::bind(
                host,
                botsHome.clone(),
                selfFile.clone(),
                selfStoreId.clone(),
            )
            .await?,
            checkWorkbench: access.checkWorkbench.clone(),
            data: roots.data.clone(),
            home: botsHome,
            selfFile,
            selfStoreId,
            modelId: input.model.description().modelId.clone(),
            localClient: input.profile.localClient(),
            restricted: input.profile.restricted(),
            depth: collab["depth"].as_u64().unwrap_or(0) as u32,
            cloudRelay,
            question: input.pages.question.clone(),
            resolveDirectory: access.resolveDirectory.clone(),
            plugins: input.plugins.clone(),
        };
        let collabDescs = crate::registry::collab::buildCollabDescriptors();
        self.host(
            collabDescs,
            Arc::new(crate::registry::collab::CollabExecutor { ctx: collabCtx }),
        )?;

        Ok(())
    }
}
