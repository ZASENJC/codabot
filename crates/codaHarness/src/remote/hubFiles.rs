//! [`RemoteHub`] 的远端痕迹方法（路由 `/hosts/:id/footprint`）；上传见 `uploads.rs`。

use super::api::Footprint;
use super::sweep;
use super::{RemoteError, RemoteHub};

impl RemoteHub {
    /// 远端痕迹占用（设计 §4.6）。
    pub async fn footprint(&self, hostId: &str) -> Result<Footprint, RemoteError> {
        self.hosts.get(hostId).await?;
        sweep::measure(self, hostId).await
    }

    /// 清理远端痕迹：清空上传与回收目录；`killSessions` 时一并结束全部受管 tmux 会话。返回清理后的占用。
    pub async fn clearFootprint(&self, hostId: &str, killSessions: bool) -> Result<Footprint, RemoteError> {
        self.hosts.get(hostId).await?;
        sweep::clear(self, hostId, killSessions).await
    }
}
