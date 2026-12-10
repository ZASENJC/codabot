//! 工作树镜像同步（设计 §3.1～§3.3、§6）的 [`RemoteHub`] 门面：绑定管理、预检、状态、停止与恢复、手动同步、
//! 熔断与冲突处理、待审、回收目录与历史回流。引擎在 `sync/` 下，此处只做参数校验与转发。

use super::sync::{conflictOrigin, handoff, history, preflight, resolve, worktree, worktreeProject};
use super::syncApi::{
    SyncApproveRequest, SyncApproveResult, SyncBindingInput, SyncBindingPatch, SyncConflict, SyncConflictOrigin, SyncConflictOriginsRequest, SyncDiff, SyncDiffRequest, SyncDirection, SyncHandoffRequest, SyncHandoffResult, SyncHistoryRequest,
    SyncHistoryResult, SyncPending, SyncPreflight, SyncPreflightRequest, SyncResolveConflictRequest, SyncResolvePauseRequest, SyncRestoreRequest, SyncRestoreResult, SyncStatus,
    SyncTrashBatch, SyncWorktreeDismissRequest, SyncWorktreeList, SyncWorktreeSwitchRequest, SyncWorktreeSwitchResult, SyncArchiveRequest, SyncArchiveResult,
    SyncWorktreeProjectRequest, SyncWorktreeProjectResult, SyncWorktreeProjectSource,
};
use super::{RemoteError, RemoteHub};
use std::sync::Arc;

impl RemoteHub {
    pub(crate) fn arcSelf(&self) -> Result<Arc<RemoteHub>, RemoteError> {
        self.sync.weak.get().and_then(|w| w.upgrade()).ok_or_else(|| RemoteError::new(503, None, "同步引擎尚未就绪"))
    }

    pub async fn listBindings(&self) -> Result<Vec<SyncStatus>, RemoteError> {
        Ok(self.bindingList().await)
    }

    pub async fn preflight(&self, request: SyncPreflightRequest) -> Result<SyncPreflight, RemoteError> {
        preflight::preflight(self, request).await
    }

    pub async fn createBinding(&self, input: SyncBindingInput) -> Result<SyncStatus, RemoteError> {
        self.arcSelf()?.createBindingImpl(input).await
    }

    pub async fn bindingStatus(&self, bindingId: &str) -> Result<SyncStatus, RemoteError> {
        self.bindingStatusOf(bindingId).await
    }

    pub async fn updateBinding(&self, bindingId: &str, patch: SyncBindingPatch) -> Result<SyncStatus, RemoteError> {
        self.arcSelf()?.updateBindingImpl(bindingId, patch).await
    }

    /// 删除绑定只停止同步并释放绑定锁，从不删除任一端的文件。
    pub async fn deleteBinding(&self, bindingId: &str) -> Result<(), RemoteError> {
        self.linkBindingRemoved(bindingId).await;
        self.deleteBindingImpl(bindingId).await
    }

    pub async fn pauseBinding(&self, bindingId: &str) -> Result<SyncStatus, RemoteError> {
        self.pauseBindingImpl(bindingId).await
    }

    pub async fn resumeBinding(&self, bindingId: &str) -> Result<SyncStatus, RemoteError> {
        self.arcSelf()?.resumeBindingImpl(bindingId).await
    }

    pub async fn handoff(&self, bindingId: &str, request: SyncHandoffRequest) -> Result<SyncHandoffResult, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        if self.connections.epoch(&rt.binding().hostId).is_none() {
            return Err(RemoteError::conflict("NOT_CONNECTED", "主机尚未连接"));
        }
        handoff::handoff(&self.arcSelf()?, &rt, request, None).await
    }

    /// 工具推回入口：在同步屏障内核对主人批准的完整待推回清单与内容指纹。
    pub async fn handoffApproved(&self, bindingId: &str, request: SyncHandoffRequest, approved: handoff::ApprovedPush) -> Result<SyncHandoffResult, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        if self.connections.epoch(&rt.binding().hostId).is_none() {
            return Err(RemoteError::conflict("NOT_CONNECTED", "主机尚未连接"));
        }
        handoff::handoff(&self.arcSelf()?, &rt, request, Some(approved)).await
    }

    pub async fn resolvePause(&self, bindingId: &str, request: SyncResolvePauseRequest) -> Result<SyncStatus, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        resolve::resolvePause(&self.arcSelf()?, &rt, request).await?;
        Ok(rt.snapshot())
    }

    pub async fn resolveConflict(&self, bindingId: &str, request: SyncResolveConflictRequest) -> Result<SyncStatus, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        resolve::resolveConflict(&self.arcSelf()?, &rt, request).await?;
        Ok(rt.snapshot())
    }

    pub async fn approveReview(&self, bindingId: &str, request: SyncApproveRequest) -> Result<SyncApproveResult, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        resolve::approve(&rt, request).await
    }

    pub async fn restoreTrash(&self, bindingId: &str, request: SyncRestoreRequest) -> Result<SyncRestoreResult, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        Ok(SyncRestoreResult { restored: resolve::restoreTrash(self, &rt, &request.batchId).await? })
    }

    pub async fn listConflicts(&self, bindingId: &str) -> Result<Vec<SyncConflict>, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        Ok(handoff::listConflicts(&rt))
    }

    pub async fn listTrash(&self, bindingId: &str) -> Result<Vec<SyncTrashBatch>, RemoteError> {
        resolve::listTrash(self, &self.runtimeFor(bindingId)?).await
    }

    pub async fn pendingChanges(&self, bindingId: &str) -> Result<SyncPending, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        Ok(resolve::pending(&rt))
    }

    /// 同 [`Self::pendingChanges`]，并给待审项标出远端是否已提交（供同步详情按提交分组确认）。
    pub async fn pendingWithOrigins(&self, bindingId: &str) -> Result<SyncPending, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        Ok(resolve::pendingWithOrigins(self, &rt).await)
    }

    /// 冲突两端的来历：修改时间、远端是否已提交与最近的提交、本机版本最接近的远端提交版本。
    pub async fn conflictOrigins(&self, bindingId: &str, request: SyncConflictOriginsRequest) -> Result<Vec<SyncConflictOrigin>, RemoteError> {
        conflictOrigin::origins(self, &self.runtimeFor(bindingId)?, request).await
    }

    pub async fn syncDiff(&self, bindingId: &str, request: SyncDiffRequest) -> Result<SyncDiff, RemoteError> {
        resolve::diff(self, &self.runtimeFor(bindingId)?, request).await
    }

    /// 远端仓库的工作树（现场列一次，同时刷新状态里的列表）。
    pub async fn listWorktrees(&self, bindingId: &str) -> Result<SyncWorktreeList, RemoteError> {
        worktree::list(self, &self.runtimeFor(bindingId)?).await
    }

    /// 切换同步的工作树：本机工程改为该工作树的内容，本机 git 跟到同一提交。
    pub async fn switchWorktree(&self, bindingId: &str, request: SyncWorktreeSwitchRequest) -> Result<SyncWorktreeSwitchResult, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        worktree::switch(&self.arcSelf()?, &rt, request).await
    }

    /// 忽略新工作树提示。
    pub async fn dismissWorktrees(&self, bindingId: &str, request: SyncWorktreeDismissRequest) -> Result<SyncStatus, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        worktree::dismiss(&rt, &request.paths);
        Ok(rt.snapshot())
    }

    /// 工作树工程（设计 §3.4）：在该绑定同步的仓库里新建工作树或打开已有的，本机放同名工作树并建立新的同步绑定。
    pub async fn openWorktreeProject(&self, bindingId: &str, request: SyncWorktreeProjectRequest, source: SyncWorktreeProjectSource) -> Result<SyncWorktreeProjectResult, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        worktreeProject::create(&self.arcSelf()?, &rt, request, source).await
    }

    /// 归档工作树工程：停止同步、删除本机工作树（会话并入主工程），两端归档时远端工作树一并删除；分支与提交保留。
    pub async fn archiveWorktreeProject(&self, bindingId: &str, request: SyncArchiveRequest, source: SyncWorktreeProjectSource) -> Result<SyncArchiveResult, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        worktreeProject::archive(&self.arcSelf()?, &rt, request, source).await
    }

    pub async fn historyPull(&self, bindingId: &str, request: SyncHistoryRequest) -> Result<SyncHistoryResult, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        let hub = self.arcSelf()?;
        let _op = rt.op.lock().await;
        match request.direction {
            SyncDirection::Pull => history::pullAndFollow(&hub, &rt).await,
            SyncDirection::Push => history::historyPush(&hub, &rt).await,
        }
    }
}
