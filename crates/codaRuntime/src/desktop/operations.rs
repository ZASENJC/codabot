//! 将应用、团队和工具箱入口绑定到当前宿主的分派器。
use super::DesktopHost;
use crate::{
    operationBinding::{Active, AppEndpoint, Binding, OperationRouter},
    turnError::TurnError,
};
use axum::http::StatusCode;
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(crate) trait TeamEndpoint: Send + Sync {
    // 启动后只持有本次任务的配置，不把控制面或准入锁带进远端网络等待。
    fn prepare<'a>(
        &self,
        name: &'a str,
        prompt: &'a str,
        taskId: Option<&'a str>,
        contextId: Option<&'a str>,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, anyhow::Result<Value>>;
}

#[cfg(feature = "harness")]
pub(crate) trait ToolkitEndpoint: Send + Sync {
    fn port(&self) -> Option<u16>;
    fn hub(&self) -> Arc<coda_harness::remote::RemoteHub>;
    fn hubForGate(&self) -> Option<Arc<coda_harness::remote::RemoteHub>>;
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    fn browser(&self) -> Option<Arc<crate::executors::browser::NativeBrowserBridge>>;
}

pub(super) struct Bindings {
    app: OperationRouter,
    team: Binding<dyn TeamEndpoint>,
    #[cfg(feature = "harness")]
    toolkit: Binding<dyn ToolkitEndpoint>,
}

impl DesktopHost {
    pub(crate) fn bindOperations(
        &self,
        app: Arc<dyn AppEndpoint>,
        team: Arc<dyn TeamEndpoint>,
        #[cfg(feature = "harness")] toolkit: Arc<dyn ToolkitEndpoint>,
    ) {
        let Some(dispatch) = self.dispatch() else { return };
        let shutdown = &dispatch.turns().shutdown;
        let _ = self.operations.set(Some(Bindings {
            app: Arc::new(Binding::new(&app, shutdown)),
            team: Binding::new(&team, shutdown),
            #[cfg(feature = "harness")]
            toolkit: Binding::new(&toolkit, shutdown),
        }));
    }

    pub(crate) fn operationRouter(&self) -> Option<OperationRouter> {
        self.operations.get()?.as_ref().map(|bindings| bindings.app.clone())
    }

    fn bindings(&self) -> Result<&Bindings, TurnError> {
        self.operations.get().and_then(Option::as_ref)
            .ok_or_else(|| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "应用操作路由尚未就绪"))
    }

    pub(super) fn activeTeam(&self) -> Result<Active<dyn TeamEndpoint>, TurnError> {
        self.bindings()?.team.enter()
    }

    #[cfg(feature = "harness")]
    pub(crate) fn activeToolkit(&self) -> Result<Active<dyn ToolkitEndpoint>, TurnError> {
        self.bindings()?.toolkit.enter()
    }

    /// 显式无控制面与停服必须区分，不能在关停时把未知状态当作无待审。
    #[cfg(feature = "harness")]
    pub(crate) fn harnessHubForGate(&self) -> Result<Option<Arc<coda_harness::remote::RemoteHub>>, TurnError> {
        if matches!(self.operations.get(), Some(None)) {
            return Ok(None);
        }
        Ok(self.activeToolkit()?.target.hubForGate())
    }
}
