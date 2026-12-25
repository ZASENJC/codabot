//! [`RemoteHub`] 的主机与连接方法（路由 `/hosts*`）。

use super::api::{AuthKind, ConnectRequest, ConnectResult, HostInput, HostList, HostPatch, HostView, ImportField, ImportPreview, ImportRequest, Probe, TmuxInfo, TmuxSession};
use super::probe::{self, ProbeData};
use super::sshConfig;
use super::tmux::{TmuxTarget, belongsToLocal};
use super::{RemoteError, RemoteHub};
use std::collections::HashMap;

/// 一次导入 / 更新的过程状态：已有别名（小写）→（hostId，跳板 hostId），以及未成功条目的说明。
struct ImportRun {
    known: HashMap<String, (String, Option<String>)>,
    failures: Vec<String>,
}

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
        if self.sync.store.all().iter().any(|b| b.hostId == hostId) || !self.sync.forHost(hostId).is_empty() {
            return Err(RemoteError::conflict("HOST_HAS_BINDINGS", "该主机仍有工作树同步绑定，请先删除对应同步绑定后再删除主机"));
        }
        self.connections.disconnect(hostId).await;
        self.hosts.delete(hostId).await?;
        self.connections.forget(hostId);
        self.clearHostUsageCache(hostId);
        self.convCache.removeHost(hostId);
        Ok(())
    }

    /// `aliases` 与 `updates` 都缺省时只返回预览；否则先按配置更新所选的已有主机，再导入所选的新主机
    /// （`ProxyJump a,b` 映射为目标→b→a 的跳板链，链上未导入的跳板按连接顺序先导入，含 `user@host:port` 这类
    /// 不是 `Host` 别名的写法）。未成功的条目逐条列入 `failures`。
    pub async fn importHosts(&self, request: ImportRequest) -> Result<ImportPreview, RemoteError> {
        let mut failures = Vec::new();
        if request.aliases.is_some() || request.updates.is_some() {
            let preview = self.sshConfigPreview().await?;
            let known = self.hosts.records().await?.into_iter().map(|r| (r.alias.to_ascii_lowercase(), (r.hostId, r.jumpHostId))).collect();
            let mut run = ImportRun { known, failures: Vec::new() };
            for alias in request.updates.iter().flatten() {
                self.updateFromConfig(&preview, alias, &mut run).await?;
            }
            for mut item in sshConfig::importOrder(&preview, request.aliases.as_deref().unwrap_or_default()) {
                let alias = item.input.alias.clone();
                if run.known.contains_key(&alias.to_ascii_lowercase()) {
                    continue;
                }
                if let Some(raw) = &item.proxyJump {
                    item.input.jumpHostId = self.ensureJumpChain(&preview, &alias, raw, item.hopAliases.as_deref(), &mut run, "已按直连导入").await?;
                }
                self.importOne(item.input, &mut run).await?;
            }
            failures = run.failures;
        }
        let mut preview = self.sshConfigPreview().await?;
        preview.failures = failures;
        Ok(preview)
    }

    async fn importOne(&self, input: HostInput, run: &mut ImportRun) -> Result<Option<String>, RemoteError> {
        let alias = input.alias.clone();
        if input.username.is_empty() {
            run.failures.push(format!("别名 {alias} 未导入：SSH 配置没有写 User，也读不到本机用户名，请在配置里补上 User 或手动添加"));
            return Ok(None);
        }
        let jump = input.jumpHostId.clone();
        match self.hosts.create(input).await {
            Ok(view) => {
                run.known.insert(alias.to_ascii_lowercase(), (view.hostId.clone(), jump));
                Ok(Some(view.hostId))
            }
            Err(e) if e.status < 500 => {
                run.failures.push(format!("别名 {alias} 未导入：{}", e.message));
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// 按配置更新一台已有主机，只应用预览列出的差异；跳板链补不齐时只跳过跳板这一项，其余差异照常更新。
    async fn updateFromConfig(&self, preview: &ImportPreview, alias: &str, run: &mut ImportRun) -> Result<(), RemoteError> {
        let Some(entry) = preview.entries.iter().find(|e| e.exists && !e.changes.is_empty() && e.alias.eq_ignore_ascii_case(alias)) else { return Ok(()) };
        let key = entry.alias.to_ascii_lowercase();
        let Some((hostId, _)) = run.known.get(&key).cloned() else { return Ok(()) };
        let mut patch = HostPatch::default();
        let mut touched = false;
        for change in &entry.changes {
            match change.field {
                ImportField::Host => patch.host = Some(entry.host.clone()),
                ImportField::Port => patch.port = Some(entry.port),
                ImportField::Username => patch.username = Some(entry.username.clone()),
                ImportField::KeyPath => {
                    patch.authKind = Some(if entry.keyPath.is_some() { AuthKind::KeyFile } else { AuthKind::Agent });
                    patch.keyPath = entry.keyPath.clone();
                }
                ImportField::Jump => match &entry.proxyJump {
                    None => patch.clearJumpHost = true,
                    Some(raw) => {
                        let hops = sshConfig::hopAliases(Some(raw));
                        match self.ensureJumpChain(preview, &entry.alias, raw, hops.as_deref(), run, "跳板设置未更新").await? {
                            Some(id) => patch.jumpHostId = Some(id),
                            None => continue,
                        }
                    }
                },
            }
            touched = true;
        }
        if !touched {
            return Ok(());
        }
        match self.updateHost(&hostId, patch).await {
            Ok(view) => {
                run.known.insert(key, (view.hostId, view.jumpHostId));
                Ok(())
            }
            Err(e) if e.status < 500 => {
                run.failures.push(format!("别名 {} 未更新：{}", entry.alias, e.message));
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    /// 按连接顺序补齐 `ProxyJump` 链上的各跳并返回最近一跳的 hostId；链无法映射、或已有别名的跳板与链要求不符时
    /// 记入 `failures`（末尾附 `fallback` 说明目标如何处理）并返回 `None`。
    async fn ensureJumpChain(&self, preview: &ImportPreview, alias: &str, raw: &str, hops: Option<&[String]>, run: &mut ImportRun, fallback: &str) -> Result<Option<String>, RemoteError> {
        let Some(hops) = hops else {
            run.failures.push(format!("别名 {alias} 的 ProxyJump {raw} 未能映射为跳板链（每跳须写成别名或 [user@]host[:port]，且不超过 {} 跳），{fallback}", super::hosts::maxJumpHops));
            return Ok(None);
        };
        let mut prev: Option<String> = None;
        for hop in hops {
            let id = match run.known.get(&hop.to_ascii_lowercase()).cloned() {
                Some((id, jump)) if jump == prev => id,
                Some(_) => {
                    run.failures.push(format!("别名 {alias} 的 ProxyJump {raw} 与已导入的跳板 {hop} 现有的跳板设置不一致，未改写，{fallback}"));
                    return Ok(None);
                }
                None => match self.importHop(preview, hop, prev.clone(), run).await? {
                    Some(id) => id,
                    None => {
                        run.failures.push(format!("别名 {alias} 的 ProxyJump {raw} 中的 {hop} 未能导入，{fallback}"));
                        return Ok(None);
                    }
                },
            };
            prev = Some(id);
        }
        Ok(prev)
    }

    async fn importHop(&self, preview: &ImportPreview, hop: &str, prev: Option<String>, run: &mut ImportRun) -> Result<Option<String>, RemoteError> {
        let Some(mut item) = sshConfig::importItem(preview, hop) else { return Ok(None) };
        item.input.jumpHostId = prev;
        self.importOne(item.input, run).await
    }

    async fn sshConfigPreview(&self) -> Result<ImportPreview, RemoteError> {
        let records = self.hosts.records().await?;
        tokio::task::spawn_blocking(move || sshConfig::previewFromDisk(&records)).await.map_err(|_| RemoteError::new(500, None, "读取 SSH 配置失败"))
    }

    pub async fn connect(&self, hostId: &str, request: ConnectRequest) -> Result<ConnectResult, RemoteError> {
        let record = self.hosts.get(hostId).await?;
        self.connections.connect(&self.hosts, record, request).await
    }

    /// 断开连接：普通终端随通道关闭而结束；tmux 终端留着，再次连上时接回。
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
                cwd: s.cwd.clone(),
                title: self.ccTitleByTmux(hostId, &s.name).or_else(|| s.title.clone()),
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
