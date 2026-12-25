//! 在实际调用时从同一个桌面实例装配工具服务，后台和管理调用没有该入口。
use super::DesktopHost;
#[cfg(any(feature = "harness", feature = "work", feature = "docsSession"))]
use crate::plugins::hostFailure;
use crate::plugins::toolAccess::ToolAccess;
#[cfg(feature = "work")]
use crate::{
    plugins::toolAccess::WorkspaceCall,
    profile::Workbench,
    workspaceCollab::{HostCfDeployCardBridge, HostWorkspaceOpener},
    workspaceToolkit::WorkspaceCaller,
};
#[cfg(any(feature = "harness", feature = "work", feature = "docsSession"))]
use coda_contracts::HostFailure;
#[cfg(feature = "work")]
use coda_work::{WorkResult, WorkspaceToolContext};
#[cfg(any(feature = "harness", feature = "work", feature = "docsSession"))]
use std::sync::Arc;

impl ToolAccess for DesktopHost {
    #[cfg(feature = "docsSession")]
    fn docsManager(&self) -> Result<Arc<coda_docs::session::DocSessionManager>, HostFailure> {
        if self.isMobile() && !cfg!(target_os = "ios") {
            return Err(hostFailure(
                400,
                "UNSUPPORTED_PLATFORM",
                "当前平台不支持原生文档引擎工具",
            ));
        }
        let router = self
            .operationRouter()
            .ok_or_else(|| hostFailure(503, "SERVICE_UNAVAILABLE", "文档会话管理器未就绪"))?;
        let active = router
            .enter()
            .map_err(|err| hostFailure(503, "SERVICE_UNAVAILABLE", err.message))?;
        Ok(active.target.docsManager())
    }

    #[cfg(feature = "bot")]
    fn permissions(&self) -> crate::permissionConnector::PermissionContext {
        self.permissionContext()
    }

    #[cfg(feature = "harness")]
    fn remoteSession(
        &self,
        runId: &str,
    ) -> Result<(Arc<coda_harness::remote::RemoteHub>, Option<String>), HostFailure> {
        let active = self
            .activeToolkit()
            .map_err(|err| hostFailure(503, "SERVICE_UNAVAILABLE", err.message))?;
        let hub = active.target.hub();
        let linkHost = hub.linkRunHost(runId);
        Ok((hub, linkHost))
    }

    #[cfg(feature = "work")]
    fn workspaceState(&self) -> Result<Workbench, HostFailure> {
        if self.isMobile() {
            return Err(hostFailure(
                403,
                "FORBIDDEN",
                "移动端暂不支持本机 Workspace 协作空间工具",
            ));
        }
        self.workbench()
            .map_err(|err| hostFailure(503, "SERVICE_UNAVAILABLE", err.to_string()))
    }

    #[cfg(feature = "work")]
    fn workspaceTools(&self, call: WorkspaceCall<'_>) -> WorkResult<WorkspaceToolContext> {
        let hub = self.workspaceHub()?;
        let isMcp = call.isMcp();
        let localOwner = call.localOwner();
        let allowOwnerNavigation = call.ownerNavigation();
        // MCP 的授权卡走桌面收件箱。只有本机主人回合可用页面提问通道和本机目录。
        let caller = if isMcp {
            WorkspaceCaller::globalMcp(hub.approvals().clone())
        } else if localOwner {
            WorkspaceCaller::turn(call.asker, call.toolCallId, call.trusted.workspace.clone())
        } else {
            WorkspaceCaller::turn(None, call.toolCallId, None)
        };
        Ok(WorkspaceToolContext {
            adapter: hub.adapter().clone(),
            deployer: hub.deployer().clone(),
            defaultWorkspaceId: None,
            allowLocalOwnerActions: localOwner,
            allowOwnerNavigation,
            workModuleEnabled: call.workbench == Workbench::Enabled,
            openWorkspaceHandler: Some(Arc::new(HostWorkspaceOpener {
                adapter: hub.adapter().clone(),
                pageControl: self.pageControl().cloned(),
                mcpTrigger: isMcp,
            })),
            cfCardBridge: Some(Arc::new(HostCfDeployCardBridge {
                cfCards: hub.cfCards().clone(),
                update: call.update,
            })),
            caller: Some(Arc::new(caller)),
        })
    }
}
