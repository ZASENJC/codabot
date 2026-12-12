//! QQ 记忆的宿主适配。主 Coda 的路径、配置、缓存和模型绑定只从当前实例取得。
use super::{ConsolidationModelInputs, completeAndApply};
use crate::{
    botIdentity::storeId,
    desktop::DesktopHost,
    memory::MemoryStore,
    policy::{BotPolicy, PolicyInput, PolicyOutput},
    qqChatMemory::{ChatMemoryHost, ChatSettings, GroupExtraction, sealed::Sealed},
};
use anyhow::{Context, Result, anyhow, bail};
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::Cancellation;
use parking_lot::Mutex;
use std::{
    borrow::Borrow,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::Duration,
};

static policySlot: LazyLock<Mutex<Option<Arc<BotPolicy>>>> = LazyLock::new(|| Mutex::new(None));

fn sharedPolicy() -> Result<Arc<BotPolicy>> {
    let mut slot = policySlot.lock();
    if let Some(existing) = slot.as_ref() {
        return Ok(existing.clone());
    }
    let started = Arc::new(BotPolicy::start()?);
    *slot = Some(started.clone());
    Ok(started)
}

impl Sealed for DesktopHost {}
impl Sealed for Arc<DesktopHost> {}

// 页面回合借用 DesktopHost，后台任务持有 Arc<DesktopHost>，两类入口使用同一套绑定。
#[async_trait::async_trait]
impl<T> ChatMemoryHost for T
where
    T: Sealed + Borrow<DesktopHost> + Clone + Send + Sync + 'static,
{
    fn mainStore(&self) -> Result<(PathBuf, String)> {
        let host: &DesktopHost = self.borrow();
        let home = host
            .ensureBotHome()
            .map_err(|err| anyhow!(err.message))?;
        let registry = host
            .botRegistry()
            .read()
            .map_err(|err| anyhow!(err.message))?;
        let file = registry
            .bots
            .iter()
            .find(|(_, meta)| meta.members.is_none() && meta.isDefault == Some(true))
            .map(|(file, _)| file.clone())
            .context("找不到主 Coda")?;
        Ok((home, storeId(&file)))
    }

    fn chatSettings(&self) -> Result<ChatSettings> {
        let host: &DesktopHost = self.borrow();
        Ok(ChatSettings::read(&host.settings()?))
    }

    fn openChatStore(&self, dir: &Path, vector: bool) -> Result<Arc<MemoryStore>> {
        let host: &DesktopHost = self.borrow();
        host.qqChatMemoryStore(dir, vector)
    }

    async fn closeChatStore(&self, dir: &Path) {
        let host: &DesktopHost = self.borrow();
        host.closeQqChatMemoryStore(dir).await;
    }

    async fn extractGroup(&self, batch: GroupExtraction) -> Result<()> {
        let GroupExtraction { dir, modelId, store, snapshot, material, name, features } = batch;
        let host: &DesktopHost = self.borrow();
        let authority = host.model().context("模型服务还没就绪")?;
        let cancel = CancellationToken::new();
        let inputs: Arc<dyn crate::model::ModelInputs> = Arc::new(
            ConsolidationModelInputs::new(dir.clone(), modelId, true),
        );
        let model = Arc::new(
            tokio::time::timeout(
                Duration::from_secs(20),
                authority.open(inputs, &dir.to_string_lossy(), &cancel),
            )
            .await
            .context("打开整理模型超时")??,
        );
        let policy = sharedPolicy()?;
        let input = PolicyInput::BuildQqGroupMemoryExtraction {
            summary: material,
            group: format!("QQ 群「{name}」"),
            existing: snapshot
                .candidates()
                .iter()
                .cloned()
                .map(serde_json::from_value)
                .collect::<Result<_, _>>()?,
            rules: features.rules,
            ephemeral: features.ephemeral,
        };
        let PolicyOutput::BuildQqGroupMemoryExtraction(prompt) = policy.callBot(input, Cancellation::new())?
        else {
            bail!("整理策略没有返回提示词")
        };
        let embedder = store.embedder(&model).await?;
        completeAndApply(store, snapshot, &model, embedder, prompt, &policy, &cancel).await
    }
}
