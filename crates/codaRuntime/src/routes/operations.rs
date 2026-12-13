//! 将控制面已有能力绑定到本次装配的宿主，不为工具提供旁路。
use super::{ControlRoutes, teams};
use crate::{
    desktop::{DesktopHost, operations::TeamEndpoint},
    operationBinding::AppEndpoint,
    request::RequestSource,
};
use axum::{extract::Request, response::Response};
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

impl DesktopHost {
    pub fn setOperationRouter(&self, control: Arc<ControlRoutes>) {
        self.bindOperations(
            control.clone(),
            control.clone(),
            #[cfg(feature = "harness")]
            control,
        );
    }
}

impl AppEndpoint for ControlRoutes {
    #[cfg(feature = "docsSession")]
    fn docsManager(&self) -> Arc<coda_docs::session::DocSessionManager> {
        self.control().docsManager()
    }

    #[cfg(feature = "docsSession")]
    fn openDocSessionPaths(&self) -> Vec<std::path::PathBuf> {
        self.control()
            .docs
            .get()
            .map(|manager| manager.openFilePaths())
            .unwrap_or_default()
    }

    #[cfg(feature = "harness")]
    fn harnessAvailable(&self) -> bool {
        super::workbench::relayHarnessAvailable(self.control())
    }

    #[cfg(feature = "harness")]
    fn readHarnessProject(
        &self,
        query: crate::registry::operations::harness::Query,
        scope: crate::registry::operations::harness::Scope,
    ) -> BoxFuture<'_, anyhow::Result<Value>> {
        Box::pin(super::harnessGit::project::read(self.control(), query, scope))
    }

    fn notifyWorkbench(&self, callId: &str, cancel: bool) -> Result<(), String> {
        self.control().shell.postWindowMessage(
            "main",
            serde_json::json!({
                "type":"botWorkbench", "callId":callId, "cancel":cancel
            }),
        )
    }

    fn invoke(&self, request: Request, source: RequestSource) -> BoxFuture<'_, Response> {
        Box::pin(self.handleVerified(request, source, true))
    }
}

impl TeamEndpoint for ControlRoutes {
    fn prepare<'a>(
        &self,
        name: &'a str,
        prompt: &'a str,
        taskId: Option<&'a str>,
        contextId: Option<&'a str>,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, anyhow::Result<Value>> {
        let settings = self.control().settings().clone();
        let profile = self.control().vaultProfile().to_owned();
        Box::pin(async move {
            teams::runRemoteTeam(&settings, &profile, name, prompt, taskId, contextId, cancel).await
        })
    }
}

#[cfg(feature = "harness")]
impl crate::desktop::operations::ToolkitEndpoint for ControlRoutes {
    fn port(&self) -> Option<u16> {
        let port = self.control().remoteClient()?.localGatewayPort();
        (port != 0).then_some(port)
    }

    fn hub(&self) -> Arc<coda_harness::remote::RemoteHub> {
        self.control().harnessHub()
    }

    fn hubForGate(&self) -> Option<Arc<coda_harness::remote::RemoteHub>> {
        self.control().harnessHubForGate()
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    fn browser(&self) -> Option<Arc<crate::executors::browser::NativeBrowserBridge>> {
        self.control().browserBridge()
    }
}
