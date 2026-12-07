//! [`RemoteHub`] 的本机正向端口转发方法（路由 `/hosts/:id/forwards`、`/forwards/:forwardId`）。

use super::api::{Forward, ForwardList, ForwardRequest, ListeningPortList};
use super::portScan;
use super::remoteExec::ExecOptions;
use super::tmux::shWrap;
use super::{RemoteError, RemoteHub};
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

    /// `GET /hosts/:hostId/ports`：发现远端正在监听的 TCP 端口（只读，不建立转发）；进程详情读不到时照常返回端口。
    pub async fn listeningPorts(&self, hostId: &str) -> Result<ListeningPortList, RemoteError> {
        self.hosts.get(hostId).await?;
        if self.connections.epoch(hostId).is_none() {
            return Err(RemoteError::conflict("NOT_CONNECTED", "主机尚未连接"));
        }
        let options = ExecOptions { timeout: Duration::from_secs(15), maxOutput: 4 * 1024 * 1024, ..ExecOptions::default() };
        let output = self.connections.exec(hostId, &shWrap(portScan::scanCommand()), options).await?;
        let scan = portScan::parseScan(&output.stdoutText());
        let details = match portScan::detailCommand(&scan.pids()) {
            Some(command) => {
                let options = ExecOptions { timeout: Duration::from_secs(10), ..ExecOptions::default() };
                self.connections.exec(hostId, &shWrap(&command), options).await.map(|o| portScan::parseDetails(&o.stdoutText())).unwrap_or_default()
            }
            None => HashMap::new(),
        };
        let scannedAt = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        Ok(ListeningPortList { hostId: hostId.to_owned(), method: scan.method.label(), ports: portScan::assemble(&scan, &details), scannedAt })
    }
}
