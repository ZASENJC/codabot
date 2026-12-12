//! 画布工具的页面控制适配，保留原有页面控制类型导出。
use crate::interactions::{CanvasCaller, PageFailure};
pub use crate::pageControl::{
    ConnectionSnapshot, ControlState, NodeToolInfo, PageControl, ProjectItem,
};
pub(crate) use crate::request::sameDirectory;
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// 将原生 `canvas` 插件的回调转发到原生 `PageControl`，调用时重核连接、目录与画布。
pub struct PageControlCanvasCaller {
    pub control: Arc<PageControl>,
    pub connectionId: String,
    pub instanceId: Uuid,
    pub directory: String,
    pub canvasId: Option<String>,
}

#[async_trait::async_trait]
impl CanvasCaller for PageControlCanvasCaller {
    async fn call(
        &self,
        name: &str,
        args: Value,
        _timeout: Option<Duration>,
        cancel: &CancellationToken,
    ) -> Result<Value, PageFailure> {
        self.control
            .callPage(
                &self.connectionId,
                Some(self.instanceId),
                name,
                args,
                Some(&self.directory),
                self.canvasId.as_deref(),
                cancel,
            )
            .await
    }
}
