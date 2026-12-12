//! 仅宿主装配权限连接器所需的内置工具状态、记忆、例行任务及待批卡投递。
use super::DesktopHost;
use crate::{
    approval::StandingGrants,
    history::Selection,
    permissionConnector::{DesktopStandingGrants, GrantSource, PermissionContext},
    policy::BotPolicy,
};
use anyhow::{Context as _, Result, bail};
use serde_json::Value;
use std::{sync::Arc, time::Duration};

impl DesktopHost {
    /// 数据目录、记忆和登记表均来自同一宿主实例，调用方不能另选状态目录。
    pub fn permissionContext(&self) -> PermissionContext {
        PermissionContext {
            data: self.data.clone(),
            enabled: crate::builtinTools::isEnabled,
            memory: self.memory().clone(),
            registry: self.botRegistry().clone(),
        }
    }

    pub(super) fn standingGrants(
        &self,
        policy: Arc<BotPolicy>,
        file: &str,
        source: GrantSource,
    ) -> Option<Arc<dyn StandingGrants>> {
        let host = self.clone();
        let grants = DesktopStandingGrants::new(
            self.permissionContext(),
            policy,
            move |file, row| deliverCard(host.clone(), file, row),
            file,
            source,
        )?;
        Some(grants)
    }
}

/// 写进 Coda 主会话；会话正忙时每 5 秒重试，最多 10 分钟。写不进去时待批请求仍在设置的待批列表里。
fn deliverCard(host: DesktopHost, file: String, row: Value) {
    let Some(stopped) = host.dispatch().map(|dispatch| dispatch.turns().shutdown.stopped.clone()) else {
        return;
    };
    tokio::spawn(async move {
        for _ in 0..120 {
            if stopped.is_cancelled() {
                return;
            }
            let hostClone = host.clone();
            let row = row.clone();
            let file = file.clone();
            let outcome = tokio::task::spawn_blocking(move || -> Result<bool> {
                // 仅在实际读写时持有准入守卫，重试等待不能阻塞宿主排空。
                let _entry = hostClone.shutdownEnter().context("宿主已停止")?;
                let home = hostClone.ensureBotHome().map_err(|e| anyhow::anyhow!(e.message))?;
                if hostClone.isSessionActive(&home, &file) {
                    return Ok(false);
                }
                let dir = hostClone
                    .openSessionsDirectorySync(&home)
                    .map_err(|e| anyhow::anyhow!(e.message))?;
                let mut history = match dir.take(&file, Selection::Last) {
                    Ok(history) => history,
                    Err(err) if err.0 == "EBUSY" || err.0 == "SESSION_BUSY" => return Ok(false),
                    Err(err) => bail!("打不开 Coda 会话：{}", err.0),
                };
                history.appendHost(row)?;
                Ok(true)
            })
            .await;
            match outcome {
                Ok(Ok(true)) => return,
                Ok(Ok(false)) => tokio::select! {
                    _ = stopped.cancelled() => return,
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                },
                Ok(Err(_)) if stopped.is_cancelled() => return,
                Ok(Err(err)) => {
                    tracing::warn!("权限连接器待批卡写入 Coda 会话失败：{err:#}");
                    return;
                }
                Err(_) => return,
            }
        }
        tracing::warn!("权限连接器待批卡写入超时：Coda 会话一直在回复");
    });
}
