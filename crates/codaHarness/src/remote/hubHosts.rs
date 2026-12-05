//! [`RemoteHub`] 的主机与连接方法（路由 `/hosts*`）。

use super::api::{ConnectRequest, ConnectResult, HostInput, HostList, HostPatch, HostView, ImportPreview, ImportRequest, Probe, TmuxInfo, TmuxSession};
use super::probe::{self, ProbeData};
use super::sshConfig;
use super::tmux::{TmuxTarget, belongsToLocal};
use super::{RemoteError, RemoteHub};
use std::collections::HashMap;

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
        self.hosts.ensureNotJump(hostId).await?;
        self.connections.disconnect(hostId).await;
        self.hosts.delete(hostId).await?;
        self.connections.forget(hostId);
        Ok(())
    }

    /// `aliases` 缺省时只返回预览；给出时导入所选条目（被引用的跳板先导入，单跳 `ProxyJump` 映射为 `jumpHostId`）。
    pub async fn importHosts(&self, request: ImportRequest) -> Result<ImportPreview, RemoteError> {
        let mut failures = Vec::new();
        if let Some(aliases) = &request.aliases {
            let preview = self.sshConfigPreview().await?;
            let mut known: HashMap<String, String> = self.hosts.records().await?.into_iter().map(|r| (r.alias.to_ascii_lowercase(), r.hostId)).collect();
            for mut item in sshConfig::importOrder(&preview, aliases) {
                let alias = item.input.alias.clone();
                if let Some(jump) = &item.jumpAlias {
                    match known.get(&jump.to_ascii_lowercase()) {
                        Some(id) => item.input.jumpHostId = Some(id.clone()),
                        None => failures.push(format!("别名 {alias} 的 ProxyJump {jump} 未能映射为跳板，已按直连导入")),
                    }
                }
                match self.hosts.create(item.input).await {
                    Ok(view) => {
                        known.insert(alias.to_ascii_lowercase(), view.hostId);
                    }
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

    /// `GET /hosts/:hostId/probe`：连接后的只读探针（一次 `exec` 往返，不写任何文件）。未连接返回 409 `NOT_CONNECTED`。
    pub async fn probe(&self, hostId: &str) -> Result<Probe, RemoteError> {
        self.hosts.get(hostId).await?;
        let epoch = self.connections.epoch(hostId);
        let data = probe::collect(&self.connections, hostId).await?;
        if let (Some(epoch), Some(version), true) = (epoch, data.tmuxVersion, data.tmuxUsable()) {
            self.terminals.cacheTmuxTarget(hostId, epoch, TmuxTarget { terminfo: data.terminfo, version });
        }
        let localId = self.hosts.localId().await?;
        Ok(self.probeView(hostId, data, &localId))
    }

    fn probeView(&self, hostId: &str, data: ProbeData, localId: &str) -> Probe {
        let attached = self.terminals.sessionTerminals(hostId);
        let sessions = data
            .sessions
            .iter()
            .map(|s| TmuxSession {
                name: s.name.clone(),
                createdAt: s.createdAt,
                lastActivity: s.lastActivity,
                attachedClients: s.attachedClients,
                local: belongsToLocal(&s.name, localId),
                terminalId: attached.get(&s.name).cloned(),
                command: s.command.clone(),
            })
            .collect();
        let usable = data.tmuxUsable();
        let killsUserProcesses = data.killsUserProcesses;
        Probe {
            hostId: hostId.to_owned(),
            system: data.system,
            tmux: TmuxInfo { installed: data.tmuxInstalled, version: data.tmuxVersionText, usable },
            terminfo: data.terminfo,
            killsUserProcesses,
            lingerCommand: killsUserProcesses.then(|| probe::lingerCommand(&data.user)),
            installCommand: if data.tmuxInstalled { None } else { probe::installCommand(&data.osIds) },
            sessions,
        }
    }
}
