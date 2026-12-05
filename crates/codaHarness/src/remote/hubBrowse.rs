//! 远端文件栏（设计 §6.9）：浏览、预览、拖进上传、拖出暂存与「下载到…」、新建目录与删除，均走同一连接的 SFTP 子系统。
//! H2a 地基：方法签名已定，实现由文件栏工作包补齐。

use super::syncApi::{
    FileDeleteRequest, FileDeleteResult, FileDownloadRequest, FileListRequest, FileMkdirRequest, FilePreview, FilePreviewRequest, FileStage,
    FileStageRequest, FileTransferResult, FileUploadRequest, RemoteFileEntry, RemoteFileList,
};
use super::{RemoteError, RemoteHub};

/// 尚未实现的接口返回 501，不让开发期间的调用崩溃。
pub(super) fn notImplemented() -> RemoteError {
    RemoteError::new(501, Some("NOT_IMPLEMENTED"), "该功能尚未实现")
}

#[allow(unused_variables)] // H2a 地基：文件栏工作包实现后移除
impl RemoteHub {
    pub async fn listFiles(&self, hostId: &str, request: FileListRequest) -> Result<RemoteFileList, RemoteError> {
        Err(notImplemented())
    }

    pub async fn previewFile(&self, hostId: &str, request: FilePreviewRequest) -> Result<FilePreview, RemoteError> {
        Err(notImplemented())
    }

    pub async fn uploadFiles(&self, hostId: &str, request: FileUploadRequest) -> Result<FileTransferResult, RemoteError> {
        Err(notImplemented())
    }

    pub async fn downloadFiles(&self, hostId: &str, request: FileDownloadRequest) -> Result<FileTransferResult, RemoteError> {
        Err(notImplemented())
    }

    pub async fn stageFiles(&self, hostId: &str, request: FileStageRequest) -> Result<FileStage, RemoteError> {
        Err(notImplemented())
    }

    /// 拖拽结束（放下或取消）后删除暂存。
    pub async fn dropStage(&self, stageId: &str) -> Result<(), RemoteError> {
        Err(notImplemented())
    }

    pub async fn makeDir(&self, hostId: &str, request: FileMkdirRequest) -> Result<RemoteFileEntry, RemoteError> {
        Err(notImplemented())
    }

    pub async fn deleteFiles(&self, hostId: &str, request: FileDeleteRequest) -> Result<FileDeleteResult, RemoteError> {
        Err(notImplemented())
    }
}
