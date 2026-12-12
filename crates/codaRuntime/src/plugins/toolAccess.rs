//! 原生工具仅在已批准的回合内按需取得本次调用所需的宿主能力。
#[cfg(feature = "work")]
use super::TrustedContext;
#[cfg(feature = "work")]
use crate::{approval::Asker, profile::Workbench};
#[cfg(any(feature = "harness", feature = "work", feature = "docsSession"))]
use coda_contracts::HostFailure;
#[cfg(feature = "work")]
use coda_work::{WorkResult, WorkspaceToolContext};
#[cfg(any(feature = "harness", feature = "work", feature = "docsSession"))]
use std::sync::Arc;

pub(crate) trait ToolAccess: Send + Sync {
    #[cfg(feature = "docsSession")]
    fn docsManager(&self) -> Result<Arc<coda_docs::session::DocSessionManager>, HostFailure>;

    #[cfg(feature = "bot")]
    fn permissions(&self) -> crate::permissionConnector::PermissionContext;

    /// 在同一次停服准入内取得中枢与该回合的联调来源。
    #[cfg(feature = "harness")]
    fn remoteSession(
        &self,
        runId: &str,
    ) -> Result<(Arc<coda_harness::remote::RemoteHub>, Option<String>), HostFailure>;

    /// 先检查移动端与模块状态，工具完成调用方检查后才允许初始化协作空间。
    #[cfg(feature = "work")]
    fn workspaceState(&self) -> Result<Workbench, HostFailure>;

    #[cfg(feature = "work")]
    fn workspaceTools(&self, call: WorkspaceCall<'_>) -> WorkResult<WorkspaceToolContext>;
}

#[cfg(feature = "work")]
pub(crate) struct WorkspaceCall<'a> {
    pub trusted: &'a TrustedContext,
    pub toolCallId: &'a str,
    pub workbench: Workbench,
    pub asker: Option<Arc<dyn Asker>>,
    pub update: Option<Arc<dyn Fn(serde_json::Value) + Send + Sync>>,
}

#[cfg(feature = "work")]
impl WorkspaceCall<'_> {
    pub fn isMcp(&self) -> bool {
        self.trusted.sessionId.starts_with("mcp:")
    }

    pub fn ownerNavigation(&self) -> bool {
        !self.isMcp() && self.trusted.isOwner && !self.trusted.restricted
    }

    pub fn localOwner(&self) -> bool {
        self.ownerNavigation() && self.trusted.isLocalDevice
    }
}
