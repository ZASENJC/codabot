//! [`RemoteHub`] 的文件上传与远端痕迹方法（路由 `/terminals/:id/files`、`/hosts/:id/footprint`）。
//! 骨架：由 H1a-2 工作包 F 实现（实现时删除下一行的 allow）。
#![allow(unused_variables)]

use super::api::{Footprint, UploadRequest, UploadResult};
use super::{RemoteError, RemoteHub};

impl RemoteHub {
    /// 上传文件到远端并把远端路径粘贴进终端（设计 §5.7）。
    pub async fn upload(&self, terminalId: &str, request: UploadRequest) -> Result<UploadResult, RemoteError> {
        todo!("H1a-2 工作包 F")
    }

    /// 远端痕迹占用（设计 §4.6）。
    pub async fn footprint(&self, hostId: &str) -> Result<Footprint, RemoteError> {
        todo!("H1a-2 工作包 F")
    }

    /// 清理远端痕迹：清空上传与回收目录；`killSessions` 时一并结束全部受管 tmux 会话。
    pub async fn clearFootprint(&self, hostId: &str, killSessions: bool) -> Result<Footprint, RemoteError> {
        todo!("H1a-2 工作包 F")
    }
}
