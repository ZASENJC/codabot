//! 为本轮经过核对的 Coda 身份绑定会话操作。
use crate::{desktop::DesktopHost, history::HistoryDirectory, registry::collab::CollabSessions};
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};

struct Sessions {
    host: DesktopHost,
    home: PathBuf,
    file: String,
}

pub(super) async fn bind(
    host: DesktopHost,
    home: PathBuf,
    file: String,
    storeId: String,
) -> Result<Arc<dyn CollabSessions>> {
    tokio::task::spawn_blocking(move || -> Result<Arc<dyn CollabSessions>> {
        let registry = host.botRegistry().read().map_err(|e| anyhow!(e.message))?;
        ensure!(registry.bots.contains_key(&file), "Coda 身份不匹配");
        let summary = host
            .readBotSummarySync(&home, &file, Some(&registry))
            .map_err(|e| anyhow!(e.message))?
            .context("Coda 身份不匹配")?;
        ensure!(
            summary["storeId"].as_str() == Some(storeId.as_str()),
            "Coda 身份不匹配"
        );
        Ok(Arc::new(Sessions { host, home, file }))
    })
    .await
    .context("读取 Coda 协作配置失败")?
}

impl CollabSessions for Sessions {
    fn list(&self) -> Result<Vec<Value>> {
        self.host
            .listBotSummariesSync(&self.home, false)
            .map_err(|e| anyhow!(e.message))
    }

    fn readChat(&self, file: &str) -> Result<Value> {
        // 只读对话无需接管工作目录的写租约。
        let dir = HistoryDirectory::open(
            self.home.to_str().context("工作目录无效")?,
            ".agent/sessions",
            self.host.internalClient(),
        )?;
        let loaded = dir.read(file)?;
        Ok(loaded.work.detail(file, loaded.work.lastLeaf())?)
    }

    fn renameSelf(&self, name: &str) -> Result<String> {
        self.host
            .renameBotSessionSync(&self.home, &self.file, name)
            .map_err(|e| anyhow!(e.message))
    }
}
