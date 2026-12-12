//! 宿主只保留各入口的弱引用。调用前统一检查当前分派器的准入状态。
use super::DesktopHost;
use crate::{request::RequestSource, turn::shutdown::Shutdown, turnError::TurnError};
use axum::{extract::Request, http::StatusCode, response::Response};
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::sync::{Arc, Weak};
use tokio_util::sync::CancellationToken;

pub(crate) trait AppEndpoint: Send + Sync {
    fn invoke(&self, request: Request, source: RequestSource) -> BoxFuture<'_, Response>;
}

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

pub(crate) struct Binding<T: ?Sized> {
    target: Weak<T>,
    shutdown: Shutdown,
}

pub(crate) struct Active<T: ?Sized> {
    pub(crate) target: Arc<T>,
    _entry: tokio::sync::OwnedRwLockReadGuard<()>,
}

impl<T: ?Sized> Binding<T> {
    fn new(target: &Arc<T>, shutdown: &Shutdown) -> Self {
        Self { target: Arc::downgrade(target), shutdown: shutdown.clone() }
    }

    pub(crate) fn enter(&self) -> Result<Active<T>, TurnError> {
        let entry = self.shutdown.enter()?;
        let target = self.target.upgrade().ok_or_else(Shutdown::error)?;
        Ok(Active { target, _entry: entry })
    }
}

pub(crate) type OperationRouter = Arc<Binding<dyn AppEndpoint>>;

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
