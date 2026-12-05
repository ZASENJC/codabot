//! [`RemoteHub`] 的主机与连接方法（路由 `/hosts*`）。

use super::api::{ConnectRequest, ConnectResult, HostInput, HostList, HostPatch, HostView, ImportPreview, ImportRequest, Probe};
use super::sshConfig;
use super::{RemoteError, RemoteHub};

impl RemoteHub {
    pub async fn listHosts(&self) -> Result<HostList, RemoteError> {
        let hosts = self.hosts.views().await?;
        let ids: Vec<String> = hosts.iter().map(|h| h.hostId.clone()).collect();
        let states = self.connections.states(&ids);
        Ok(HostList { hosts, states })
    }

    pub async fn createHost(&self, input: HostInput) -> Result<HostView, RemoteError> {
        self.hosts.create(input).await
    }

    /// 连接相关字段（地址、端口、用户、认证方式、凭据）变化时断开现有连接，下次连接按新档案进行。
    pub async fn updateHost(&self, hostId: &str, patch: HostPatch) -> Result<HostView, RemoteError> {
        let (view, changed) = self.hosts.update(hostId, patch).await?;
        if changed {
            self.connections.disconnect(hostId).await;
        }
        Ok(view)
    }

    /// 删除主机档案、其钥匙串凭据与已确认指纹；已连接时先断开。
    pub async fn deleteHost(&self, hostId: &str) -> Result<(), RemoteError> {
        self.hosts.get(hostId).await?;
        self.connections.disconnect(hostId).await;
        self.hosts.delete(hostId).await?;
        self.connections.forget(hostId);
        Ok(())
    }

    /// `aliases` 缺省时只返回预览；给出时导入所选条目。
    pub async fn importHosts(&self, request: ImportRequest) -> Result<ImportPreview, RemoteError> {
        let mut failures = Vec::new();
        if let Some(aliases) = &request.aliases {
            let preview = self.sshConfigPreview().await?;
            for input in sshConfig::inputsFor(&preview, aliases) {
                let alias = input.alias.clone();
                match self.hosts.create(input).await {
                    Ok(_) => {}
                    Err(e) if e.status < 500 => failures.push(format!("别名 {alias} 未导入：{}", e.message)),
                    Err(e) => return Err(e),
                }
            }
        }
        let mut preview = self.sshConfigPreview().await?;
        preview.unsupported.extend(failures);
        Ok(preview)
    }

    async fn sshConfigPreview(&self) -> Result<ImportPreview, RemoteError> {
        let existing: Vec<String> = self.hosts.records().await?.into_iter().map(|r| r.alias).collect();
        tokio::task::spawn_blocking(move || sshConfig::previewFromDisk(&existing)).await.map_err(|_| RemoteError::new(500, None, "读取 SSH 配置失败"))
    }

    pub async fn connect(&self, hostId: &str, request: ConnectRequest) -> Result<ConnectResult, RemoteError> {
        let record = self.hosts.get(hostId).await?;
        self.connections.connect(&self.hosts, record, request).await
    }

    /// 断开连接（该主机上的终端随通道关闭而结束）。
    pub async fn disconnect(&self, hostId: &str) -> Result<(), RemoteError> {
        self.hosts.get(hostId).await?;
        self.connections.disconnect(hostId).await;
        Ok(())
    }

    /// `GET /hosts/:hostId/probe`：连接后的只读探针（H1a-2 工作包 E 实现）。
    pub async fn probe(&self, hostId: &str) -> Result<Probe, RemoteError> {
        let _ = hostId;
        todo!("H1a-2 工作包 E")
    }
}

