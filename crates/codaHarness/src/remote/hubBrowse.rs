//! 远端文件栏（设计 §6.9）：浏览、预览、拖进上传、拖出暂存与「下载到…」、新建目录与删除，均走同一连接的 SFTP 子系统。
//! 单步操作见 `browseOps.rs`，批量传输见 `browseXfer.rs`，拖出暂存目录见 `stageCache.rs`。

use super::api::UploadStatus;
use super::browseOps::{self, homeDir, normalize};
use super::browseXfer::{OpProgress, planDownload, walkLocal};
use super::opCancel::CancelSignal;
use super::sftp::Governor;
use super::stageCache;
use super::syncApi::{
    FileDeleteRequest, FileDeleteResult, FileDownloadRequest, FileListRequest, FileMkdirRequest, FilePreview, FilePreviewRequest, FileSkip, FileStage,
    FileStageRequest, FileStatRequest, FileStatResult, FileTransferResult, FileUploadRequest, RemoteFileEntry, RemoteFileList, fileStatMax, stageBytesMax,
};
use super::{RemoteError, RemoteHub};
use std::path::PathBuf;

impl RemoteHub {
    /// 传输类失败（超时、连接中断）后丢弃缓存的 SFTP 会话，下次操作时重建。
    async fn keepLink<T>(&self, hostId: &str, result: Result<T, RemoteError>) -> Result<T, RemoteError> {
        if let Err(error) = &result
            && (error.status == 504 || error.code == Some("NOT_CONNECTED"))
        {
            self.files.dropLink(hostId).await;
        }
        result
    }

    /// 排队取得该主机的传输闸门；要等时先报「等待中」，轮到后报「进行中」。
    async fn takeTurn(&self, hostId: &str, opId: Option<&str>, cancel: &CancelSignal) -> Result<tokio::sync::OwnedMutexGuard<()>, RemoteError> {
        let mut progress = OpProgress::new(self, hostId, opId, 0);
        let turn = self.files.turn(hostId, cancel, || progress.emit("", 0, UploadStatus::Queued, None)).await?;
        OpProgress::new(self, hostId, opId, 0).emit("", 0, UploadStatus::Running, None);
        Ok(turn)
    }

    pub async fn listFiles(&self, hostId: &str, request: FileListRequest) -> Result<RemoteFileList, RemoteError> {
        let host = self.hosts.get(hostId).await?;
        let link = self.sftpLink(hostId).await?;
        let listed = browseOps::listDir(&link, hostId, request.path.as_deref(), host.defaultRemoteDir.as_deref(), request.showHidden).await;
        self.keepLink(hostId, listed).await
    }

    pub async fn previewFile(&self, hostId: &str, request: FilePreviewRequest) -> Result<FilePreview, RemoteError> {
        self.hosts.get(hostId).await?;
        let link = self.sftpLink(hostId).await?;
        let mut governor = Governor::new(|| self.humanActive(hostId));
        let preview = async { browseOps::previewFile(&link, &homeDir(&link).await?, &request.path, &mut governor).await }.await;
        self.keepLink(hostId, preview).await
    }

    /// 批量查询路径类型（远程终端里的文件路径链接用），只读、不占传输闸门。
    pub async fn statFiles(&self, hostId: &str, request: FileStatRequest) -> Result<FileStatResult, RemoteError> {
        self.hosts.get(hostId).await?;
        if request.paths.is_empty() || request.paths.len() > fileStatMax {
            return Err(RemoteError::bad(format!("一次查询 1–{fileStatMax} 个路径")));
        }
        let link = self.sftpLink(hostId).await?;
        let items = browseOps::statPaths(&link, &request.paths).await;
        Ok(FileStatResult { items: self.keepLink(hostId, items).await? })
    }

    pub async fn uploadFiles(&self, hostId: &str, request: FileUploadRequest) -> Result<FileTransferResult, RemoteError> {
        self.hosts.get(hostId).await?;
        if request.localPaths.is_empty() {
            return Err(RemoteError::bad("没有可上传的文件"));
        }
        let cancel = CancelSignal::default();
        let _entry = request.opId.as_deref().map(|opId| self.files.enroll(hostId, opId, &cancel));
        let paths = request.localPaths.clone();
        let plan = tokio::task::spawn_blocking(move || walkLocal(&paths)).await.map_err(|_| RemoteError::new(500, None, "整理上传请求失败"))??;
        // 排队可能很久，轮到后再取 SFTP 会话，免得拿着已失效的
        let _turn = self.takeTurn(hostId, request.opId.as_deref(), &cancel).await?;
        let link = self.sftpLink(hostId).await?;
        let dest = browseOps::existingDir(&link, &request.dir).await?;
        let mut governor = Governor::new(|| self.humanActive(hostId)).cancellable(&cancel);
        let mut progress = OpProgress::new(self, hostId, request.opId.as_deref(), plan.total);
        let outcome = self.runUpload(&link, &dest, plan, request.overwrite, &mut governor, &mut progress).await;
        progress.finish(&outcome.as_ref().map(|_| ()).map_err(Clone::clone));
        self.keepLink(hostId, outcome).await
    }

    pub async fn downloadFiles(&self, hostId: &str, request: FileDownloadRequest) -> Result<FileTransferResult, RemoteError> {
        self.hosts.get(hostId).await?;
        if request.paths.is_empty() {
            return Err(RemoteError::bad("没有可下载的文件"));
        }
        let cancel = CancelSignal::default();
        let _entry = request.opId.as_deref().map(|opId| self.files.enroll(hostId, opId, &cancel));
        let _turn = self.takeTurn(hostId, request.opId.as_deref(), &cancel).await?;
        let link = self.sftpLink(hostId).await?;
        let home = homeDir(&link).await?;
        let remote = request.paths.iter().map(|path| normalize(&home, path)).collect::<Result<Vec<_>, _>>()?;
        let outcome = self.fetchInto(hostId, &link, &remote, &request.localDir, request.overwrite, request.opId.as_deref(), &cancel).await;
        let (done, skipped) = self.keepLink(hostId, outcome).await?;
        Ok(FileTransferResult { done, skipped })
    }

    /// 计划并下载到本机目录，返回已完成项与跳过项。
    #[allow(clippy::too_many_arguments)]
    async fn fetchInto(&self, hostId: &str, link: &super::sftp::SftpLink, remote: &[String], localDir: &str, overwrite: bool, opId: Option<&str>, cancel: &CancelSignal) -> Result<(Vec<super::syncApi::FileTransferItem>, Vec<FileSkip>), RemoteError> {
        let plan = planDownload(link, remote, localDir, overwrite, u64::MAX, cancel).await?;
        let skipped = plan.skipped.clone();
        let mut governor = Governor::new(|| self.humanActive(hostId)).cancellable(cancel);
        let mut progress = OpProgress::new(self, hostId, opId, plan.total);
        let done = self.runDownload(link, plan, &mut governor, &mut progress).await;
        progress.finish(&done.as_ref().map(|_| ()).map_err(Clone::clone));
        Ok((done?, skipped))
    }

    pub async fn stageFiles(&self, hostId: &str, request: FileStageRequest) -> Result<FileStage, RemoteError> {
        self.hosts.get(hostId).await?;
        if request.paths.is_empty() {
            return Err(RemoteError::bad("没有可拖出的文件"));
        }
        let cancel = CancelSignal::default();
        let _entry = request.opId.as_deref().map(|opId| self.files.enroll(hostId, opId, &cancel));
        let _turn = self.takeTurn(hostId, request.opId.as_deref(), &cancel).await?;
        let link = self.sftpLink(hostId).await?;
        let home = homeDir(&link).await?;
        let remote = request.paths.iter().map(|path| normalize(&home, path)).collect::<Result<Vec<_>, _>>()?;
        let root = stageCache::cacheRoot(self.hosts.dataDir());
        let stageId = uuid::Uuid::new_v4().simple().to_string();
        let dir = stageCache::createStage(&root, &stageId).map_err(|_| RemoteError::new(500, None, "无法创建拖拽暂存目录"))?;
        let outcome = self.stageInto(hostId, &link, &remote, &dir, request.opId.as_deref(), &cancel).await;
        match self.keepLink(hostId, outcome).await {
            Ok((localPaths, bytes)) => Ok(FileStage { stageId, localPaths, bytes }),
            Err(error) => {
                stageCache::removeStageQuiet(&root, &stageId);
                Err(error)
            }
        }
    }

    /// 先按远端大小核对上限再下载；返回顶层项的本机路径与实际字节数。
    async fn stageInto(&self, hostId: &str, link: &super::sftp::SftpLink, remote: &[String], dir: &std::path::Path, opId: Option<&str>, cancel: &CancelSignal) -> Result<(Vec<String>, u64), RemoteError> {
        let plan = planDownload(link, remote, &dir.to_string_lossy(), false, stageBytesMax, cancel).await?;
        if plan.total > stageBytesMax {
            return Err(RemoteError::new(413, Some("STAGE_TOO_LARGE"), "所选内容超过 50 MiB，请改用“下载到…”"));
        }
        if plan.tops.is_empty() {
            return Err(browseOps::notFound());
        }
        let tops: Vec<PathBuf> = plan.tops.clone();
        let mut governor = Governor::new(|| self.humanActive(hostId)).cancellable(cancel);
        let mut progress = OpProgress::new(self, hostId, opId, plan.total);
        let done = self.runDownload(link, plan, &mut governor, &mut progress).await;
        progress.finish(&done.as_ref().map(|_| ()).map_err(Clone::clone));
        let bytes = done?.iter().map(|item| item.size).sum();
        Ok((tops.iter().map(|path| path.to_string_lossy().into_owned()).collect(), bytes))
    }

    /// 拖拽结束（放下或取消）后删除暂存。
    pub async fn dropStage(&self, stageId: &str) -> Result<(), RemoteError> {
        let root = stageCache::cacheRoot(self.hosts.dataDir());
        let id = stageId.to_owned();
        tokio::task::spawn_blocking(move || stageCache::removeStage(&root, &id)).await.map_err(|_| RemoteError::new(500, None, "删除拖拽暂存被中断"))?
    }

    /// 校验原生拖拽路径：只放行拖拽暂存目录里的直接子项，返回规范化后的绝对路径；宿主据此发起系统拖拽。
    pub async fn validateDragPaths(&self, paths: Vec<String>) -> Result<Vec<PathBuf>, RemoteError> {
        let root = stageCache::cacheRoot(self.hosts.dataDir());
        tokio::task::spawn_blocking(move || stageCache::validateDragPaths(&root, &paths))
            .await
            .map_err(|_| RemoteError::new(500, None, "校验拖拽路径被中断"))?
    }

    pub async fn makeDir(&self, hostId: &str, request: FileMkdirRequest) -> Result<RemoteFileEntry, RemoteError> {
        self.hosts.get(hostId).await?;
        let link = self.sftpLink(hostId).await?;
        let made = browseOps::makeDir(&link, &request.path).await;
        self.keepLink(hostId, made).await
    }

    pub async fn deleteFiles(&self, hostId: &str, request: FileDeleteRequest) -> Result<FileDeleteResult, RemoteError> {
        self.hosts.get(hostId).await?;
        if request.paths.is_empty() {
            return Err(RemoteError::bad("没有要删除的路径"));
        }
        let link = self.sftpLink(hostId).await?;
        let gate = self.files.gate(hostId);
        let _turn = gate.lock().await;
        let deleted = browseOps::deleteAll(&link, &request.paths).await;
        Ok(FileDeleteResult { deleted: self.keepLink(hostId, deleted).await? })
    }
}
