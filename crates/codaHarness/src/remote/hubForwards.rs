//! [`RemoteHub`] 的本机正向端口转发方法（路由 `/hosts/:id/forwards`、`/forwards/:forwardId`）。

use super::api::{Forward, ForwardList, ForwardRequest};
use super::{RemoteError, RemoteHub};

impl RemoteHub {
    pub async fn listForwards(&self, hostId: &str) -> Result<ForwardList, RemoteError> {
        self.hosts.get(hostId).await?;
        Ok(ForwardList { forwards: self.forwards.list(hostId) })
    }

    /// 建立 `-L` 转发：只绑定本机 `127.0.0.1`（设计 §4.1）。
    pub async fn openForward(&self, hostId: &str, request: ForwardRequest) -> Result<Forward, RemoteError> {
        self.hosts.get(hostId).await?;
        if self.connections.epoch(hostId).is_none() {
            return Err(RemoteError::conflict("NOT_CONNECTED", "主机尚未连接"));
        }
        self.forwards.open(&self.connections, &self.streams, hostId, request).await
    }

    pub async fn closeForward(&self, forwardId: &str) -> Result<(), RemoteError> {
        self.forwards.close(forwardId)
    }
}
