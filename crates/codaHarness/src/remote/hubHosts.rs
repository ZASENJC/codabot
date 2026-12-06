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

    /// `aliases` 缺省时只返回预览；给出时导入所选条目（`ProxyJump a,b` 映射为目标→b→a 的跳板链，链上未导入的别名按连接顺序先导入）。
    pub async fn importHosts(&self, request: ImportRequest) -> Result<ImportPreview, RemoteError> {
        let mut failures = Vec::new();
        if let Some(aliases) = &request.aliases {
            let preview = self.sshConfigPreview().await?;
            let mut known: HashMap<String, (String, Option<String>)> = self.hosts.records().await?.into_iter().map(|r| (r.alias.to_ascii_lowercase(), (r.hostId, r.jumpHostId))).collect();
            for mut item in sshConfig::importOrder(&preview, aliases) {
                let alias = item.input.alias.clone();
                if known.contains_key(&alias.to_ascii_lowercase()) {
                    continue;
                }
                item.input.jumpHostId = self.importJumpChain(&preview, &item, &mut known, &mut failures).await?;
                self.importOne(item.input, &mut known, &mut failures).await?;
            }
        }
        let mut preview = self.sshConfigPreview().await?;
        preview.unsupported.extend(failures);
        Ok(preview)
    }

    async fn importOne(&self, input: HostInput, known: &mut HashMap<String, (String, Option<String>)>, failures: &mut Vec<String>) -> Result<Option<String>, RemoteError> {
        let alias = input.alias.clone();
        let jump = input.jumpHostId.clone();
        match self.hosts.create(input).await {
            Ok(view) => {
                known.insert(alias.to_ascii_lowercase(), (view.hostId.clone(), jump));
                Ok(Some(view.hostId))
            }
            Err(e) if e.status < 500 => {
                failures.push(format!("别名 {alias} 未导入：{}", e.message));
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// 按连接顺序补齐 `ProxyJump` 链上的各跳并返回最近一跳的 hostId；链无法映射、或已有别名的跳板与链要求不符时记入 `failures` 并返回 `None`（目标按直连导入）。
    async fn importJumpChain(&self, preview: &ImportPreview, item: &sshConfig::ImportItem, known: &mut HashMap<String, (String, Option<String>)>, failures: &mut Vec<String>) -> Result<Option<String>, RemoteError> {
        let (alias, Some(raw)) = (&item.input.alias, &item.proxyJump) else { return Ok(None) };
        let Some(hops) = &item.hopAliases else {
            failures.push(format!("别名 {alias} 的 ProxyJump {raw} 未能映射为跳板链（须全部是 SSH 配置里的别名，且不超过 {} 跳），已按直连导入", super::hosts::maxJumpHops));
            return Ok(None);
        };
        let mut prev: Option<String> = None;
        for hop in hops {
            let existing = known.get(&hop.to_ascii_lowercase()).cloned();
            let id = match existing {
                Some((id, jump)) if jump == prev => id,
                Some(_) => {
                    failures.push(format!("别名 {alias} 的 ProxyJump {raw} 与已导入的跳板 {hop} 现有的跳板设置不一致，未改写，已按直连导入"));
                    return Ok(None);
                }
                None => match self.importHop(preview, hop, prev.clone(), known, failures).await? {
                    Some(id) => id,
                    None => {
                        failures.push(format!("别名 {alias} 的 ProxyJump {raw} 中的 {hop} 未能导入，已按直连导入"));
                        return Ok(None);
                    }
                },
            };
            prev = Some(id);
        }
        Ok(prev)
    }

    async fn importHop(&self, preview: &ImportPreview, hop: &str, prev: Option<String>, known: &mut HashMap<String, (String, Option<String>)>, failures: &mut Vec<String>) -> Result<Option<String>, RemoteError> {
        let Some(mut item) = sshConfig::importItem(preview, hop) else { return Ok(None) };
        item.input.jumpHostId = prev;
        self.importOne(item.input, known, failures).await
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
