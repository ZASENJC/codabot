mod consolidate;
#[cfg(feature = "bot")]
mod qq;
#[cfg(feature = "bot")]
pub(crate) use consolidate::ConsolidationModelInputs;
pub use consolidate::{runConsolidation, runTargetConsolidation, tickIfDue};

use crate::{
    memory::{ExtractionMode, ExtractionOutcome, MemoryContext, MemoryExtraction, MemoryStore},
    model::BoundModel,
    policy::{BotPolicy, PolicyInput, PolicyOutput},
};
use anyhow::{Result, bail};
use coda_kernel::embedded::{
    Block, CancellationToken, Content, Message, ModelRequest, ModelSettings, ModelTransport,
    RequestPurpose,
};
use coda_plugin_host::Cancellation;
use std::{path::Path, sync::Arc, time::Duration};
use uuid::Uuid;

/// 在启动宿主前打开记忆库并应用初始设置。
pub fn open(data: &Path) -> Result<Arc<MemoryStore>> {
    let store = MemoryStore::openAfterDrain(data, || Ok(()))?;
    let settings = crate::settings::readJson(data, "settings.json")?;
    store.configureFull(crate::memory::parseSettingsConfig(&settings))?;
    let _ = store.pruneExpiredEphemeral();
    Ok(Arc::new(store))
}

/// 压缩成功时先抓取快照。后台整理失败不影响已保存的摘要或当前回合。
pub fn afterCompaction(
    store: Arc<MemoryStore>,
    context: MemoryContext,
    model: Arc<BoundModel>,
    policy: Arc<BotPolicy>,
    summary: &str,
) -> Result<()> {
    // QQ 非主人会话等只允许降级提取（不产生 S 级）。
    let floor = if context.restrictedExtraction() {
        ExtractionMode::Restricted
    } else {
        ExtractionMode::Current
    };
    let Some((extractorModelId, snapshot)) =
        store.prepareCompactionExtraction(&context, summary, |configured| match configured {
            None => (None, floor),
            Some(id) if id.starts_with("custom:") && !model.isLocalOwner() => (None, floor),
            Some(id) if !id.starts_with("custom:") && model.isCustom() => (None, floor),
            Some(id) => (Some(id.to_owned()), ExtractionMode::Restricted),
        })?
    else {
        return Ok(());
    };
    let summary = summary.to_owned();
    tokio::spawn(async move {
        let cancel = CancellationToken::new();
        match tokio::time::timeout(
            Duration::from_secs(60),
            extract(
                store,
                snapshot,
                model,
                extractorModelId,
                policy,
                summary,
                &cancel,
            ),
        )
        .await
        {
            Ok(Ok(())) => (),
            Ok(Err(error)) => tracing::warn!("压缩时整理记忆失败：{error}"),
            Err(_) => {
                cancel.cancel();
                tracing::warn!("压缩时整理记忆超时");
            }
        }
    });
    Ok(())
}

async fn extract(
    store: Arc<MemoryStore>,
    snapshot: MemoryExtraction,
    model: Arc<BoundModel>,
    extractorModelId: Option<String>,
    policy: Arc<BotPolicy>,
    summary: String,
    cancel: &CancellationToken,
) -> Result<()> {
    let activeModel = match extractorModelId {
        Some(extId) => Arc::new(model.rebind(&extId, cancel).await?),
        None => model.clone(),
    };
    let input = PolicyInput::BuildMemoryExtraction {
        summary,
        scopes: snapshot.scopeMeanings(),
        existing: snapshot
            .candidates()
            .iter()
            .cloned()
            .map(serde_json::from_value)
            .collect::<Result<_, _>>()?,
        restricted: snapshot.mode() != ExtractionMode::Current,
        slice: false,
    };
    let PolicyOutput::BuildMemoryExtraction(prompt) = policy.callBot(input, Cancellation::new())?
    else {
        bail!("整理策略没有返回提示词")
    };
    // 向量调用始终锚定原会话句柄，避免提取模型切到 custom: 时丢失原账号快照。
    let embedder = store.embedder(&model).await?;
    completeAndApply(store, snapshot, &activeModel, embedder, prompt, &policy, cancel).await
}

/// 用给定提示词调一次模型，解析出记忆操作并写入快照对应的记忆库（压缩提取与 QQ 群聊记录提炼共用）。
pub(crate) async fn completeAndApply(
    store: Arc<MemoryStore>,
    snapshot: MemoryExtraction,
    activeModel: &Arc<BoundModel>,
    embedder: Option<Arc<dyn crate::memory::MemoryEmbedder>>,
    prompt: crate::policy::PromptPair,
    policy: &BotPolicy,
    cancel: &CancellationToken,
) -> Result<()> {
    let request = ModelRequest {
        purpose: RequestPurpose::Generation,
        session_id: Uuid::new_v4().to_string(),
        run_id: Some(Uuid::new_v4().to_string()),
        model: activeModel.selectedModel(),
        settings: ModelSettings {
            thinking_level: None,
            context_window: None,
            max_output_tokens: Some(activeModel.description().maxOutputTokens.min(1200)),
        },
        system_prompt: prompt.systemPrompt,
        messages: vec![Message::User {
            content: vec![Content::Text {
                text: prompt.prompt,
            }],
        }],
        tools: vec![],
    };
    activeModel.preflight(&request)?;
    let reply = activeModel
        .complete(&request, &|_| Ok(()), cancel.clone())
        .await?;
    let text = reply
        .blocks
        .into_iter()
        .filter_map(|block| {
            if let Block::Text { text } = block {
                Some(text)
            } else {
                None
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let PolicyOutput::StripThinkingChain(text) = policy.callBot(
        PolicyInput::StripThinkingChain { text },
        Cancellation::new(),
    )?
    else {
        bail!("整理策略没有返回正文")
    };
    let PolicyOutput::ParseMemoryExtraction(ops) = policy.callBot(
        PolicyInput::ParseMemoryExtraction { text },
        Cancellation::new(),
    )?
    else {
        bail!("整理策略没有返回操作")
    };
    match store.applyExtraction(snapshot, &serde_json::to_value(ops)?, embedder)? {
        ExtractionOutcome::Applied(_) => (),
        ExtractionOutcome::Skipped(reason) => tracing::warn!("压缩时整理记忆已跳过：{reason}"),
    }
    Ok(())
}
