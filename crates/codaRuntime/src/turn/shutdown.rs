use super::{StatusCode, TurnError};
use std::sync::Arc;
use tokio::sync::{OwnedRwLockReadGuard, RwLock};
use tokio_util::sync::CancellationToken;

/// HTTP 准入与脱离连接后继续工作的任务都领一份守卫。正式停服先撤销，再等存量守卫退出。
#[derive(Clone, Default)]
pub(crate) struct Shutdown {
    pub stopped: CancellationToken,
    tasks: Arc<RwLock<()>>,
}
impl Shutdown {
    pub fn error() -> TurnError {
        TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务正在停止")
    }
    pub fn enter(&self) -> Result<OwnedRwLockReadGuard<()>, TurnError> {
        let guard = self
            .tasks
            .clone()
            .try_read_owned()
            .map_err(|_| Self::error())?;
        if self.stopped.is_cancelled() {
            return Err(Self::error());
        }
        Ok(guard)
    }
    pub fn closeAdmission(&self) {
        self.stopped.cancel();
    }
    pub async fn drain(&self) {
        drop(self.tasks.write().await);
    }
}
