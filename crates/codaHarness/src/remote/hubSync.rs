//! 工作树镜像同步（设计 §3.1～§3.3、§6）：绑定管理、预检、状态、暂停与恢复、同步屏障、熔断与冲突处理、待审、回收目录与历史回流。
//! H2a 地基：方法签名已定，实现由同步引擎工作包补齐。

use super::hubBrowse::notImplemented;
use super::syncApi::{
    SyncApproveRequest, SyncBindingInput, SyncBindingPatch, SyncConflict, SyncDiff, SyncDiffRequest, SyncHandoffRequest, SyncHandoffResult,
    SyncHistoryRequest, SyncHistoryResult, SyncPending, SyncPreflight, SyncPreflightRequest, SyncResolveConflictRequest, SyncResolvePauseRequest,
    SyncRestoreRequest, SyncRestoreResult, SyncStatus, SyncTrashBatch,
};
use super::{RemoteError, RemoteHub};

#[allow(unused_variables)] // H2a 地基：同步引擎工作包实现后移除
impl RemoteHub {
    pub async fn listBindings(&self) -> Result<Vec<SyncStatus>, RemoteError> {
        Ok(Vec::new())
    }

    pub async fn preflight(&self, request: SyncPreflightRequest) -> Result<SyncPreflight, RemoteError> {
        Err(notImplemented())
    }

    pub async fn createBinding(&self, input: SyncBindingInput) -> Result<SyncStatus, RemoteError> {
        Err(notImplemented())
    }

    pub async fn bindingStatus(&self, bindingId: &str) -> Result<SyncStatus, RemoteError> {
        Err(notImplemented())
    }

    pub async fn updateBinding(&self, bindingId: &str, patch: SyncBindingPatch) -> Result<SyncStatus, RemoteError> {
        Err(notImplemented())
    }

    /// 删除绑定只停止同步并释放绑定锁，从不删除任一端的文件。
    pub async fn deleteBinding(&self, bindingId: &str) -> Result<(), RemoteError> {
        Err(notImplemented())
    }

    pub async fn pauseBinding(&self, bindingId: &str) -> Result<SyncStatus, RemoteError> {
        Err(notImplemented())
    }

    pub async fn resumeBinding(&self, bindingId: &str) -> Result<SyncStatus, RemoteError> {
        Err(notImplemented())
    }

    pub async fn handoff(&self, bindingId: &str, request: SyncHandoffRequest) -> Result<SyncHandoffResult, RemoteError> {
        Err(notImplemented())
    }

    pub async fn resolvePause(&self, bindingId: &str, request: SyncResolvePauseRequest) -> Result<SyncStatus, RemoteError> {
        Err(notImplemented())
    }

    pub async fn resolveConflict(&self, bindingId: &str, request: SyncResolveConflictRequest) -> Result<SyncStatus, RemoteError> {
        Err(notImplemented())
    }

    pub async fn approveReview(&self, bindingId: &str, request: SyncApproveRequest) -> Result<SyncStatus, RemoteError> {
        Err(notImplemented())
    }

    pub async fn restoreTrash(&self, bindingId: &str, request: SyncRestoreRequest) -> Result<SyncRestoreResult, RemoteError> {
        Err(notImplemented())
    }

    pub async fn listConflicts(&self, bindingId: &str) -> Result<Vec<SyncConflict>, RemoteError> {
        Err(notImplemented())
    }

    pub async fn listTrash(&self, bindingId: &str) -> Result<Vec<SyncTrashBatch>, RemoteError> {
        Err(notImplemented())
    }

    pub async fn pendingChanges(&self, bindingId: &str) -> Result<SyncPending, RemoteError> {
        Err(notImplemented())
    }

    pub async fn syncDiff(&self, bindingId: &str, request: SyncDiffRequest) -> Result<SyncDiff, RemoteError> {
        Err(notImplemented())
    }

    pub async fn historyPull(&self, bindingId: &str, request: SyncHistoryRequest) -> Result<SyncHistoryResult, RemoteError> {
        Err(notImplemented())
    }
}
