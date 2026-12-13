//! 应用操作入口与分派器共用停服准入。注册只保存弱引用，调用期间持有准入守卫。
#![allow(non_snake_case)]
use crate::{request::RequestSource, turn::shutdown::Shutdown, turnError::TurnError};
use axum::{extract::Request, response::Response};
use futures_util::future::BoxFuture;
use std::sync::{Arc, Weak};
use tokio::sync::OwnedRwLockReadGuard;

pub(crate) trait AppEndpoint: Send + Sync {
    #[cfg(feature = "docsSession")]
    fn docsManager(&self) -> Arc<coda_docs::session::DocSessionManager>;

    #[cfg(feature = "docsSession")]
    fn openDocSessionPaths(&self) -> Vec<std::path::PathBuf>;

    #[cfg(feature = "harness")]
    fn harnessAvailable(&self) -> bool;

    #[cfg(feature = "harness")]
    fn readHarnessProject(
        &self,
        query: crate::registry::operations::harness::Query,
        scope: crate::registry::operations::harness::Scope,
    ) -> BoxFuture<'_, anyhow::Result<serde_json::Value>>;

    /// 主工作机只通知窗口领取已登记的操作，不在窗口广播中传输工具参数。
    fn notifyWorkbench(&self, callId: &str, cancel: bool) -> Result<(), String>;

    fn invoke(&self, request: Request, source: RequestSource) -> BoxFuture<'_, Response>;
}

pub(crate) type OperationRouter = Arc<Binding<dyn AppEndpoint>>;

pub(crate) struct Binding<T: ?Sized> {
    target: Weak<T>,
    shutdown: Shutdown,
}

pub(crate) struct Active<T: ?Sized> {
    pub(crate) target: Arc<T>,
    _entry: OwnedRwLockReadGuard<()>,
}

impl<T: ?Sized> Binding<T> {
    pub(crate) fn new(target: &Arc<T>, shutdown: &Shutdown) -> Self {
        Self {
            target: Arc::downgrade(target),
            shutdown: shutdown.clone(),
        }
    }

    pub(crate) fn enter(&self) -> Result<Active<T>, TurnError> {
        let entry = self.shutdown.enter()?;
        let target = self.target.upgrade().ok_or_else(Shutdown::error)?;
        Ok(Active {
            target,
            _entry: entry,
        })
    }
}
