use crate::{
    memory::{MemoryContext, MemoryExtraction, MemoryStore},
    model::BoundModel,
    policy::{BotPolicy, PolicyInput, PolicyOutput},
};
use anyhow::{Result, bail};
use coda_kernel::embedded::{
    Block, CancellationToken, Content, Message, ModelRequest, ModelSettings, ModelTransport,
    RequestPurpose,
};
use coda_plugin_host::Cancellation;
use serde_json::Value;
use std::{path::Path, sync::Arc, time::Duration};
use uuid::Uuid;

/// 在启动宿主前打开记忆库并应用初始设置。
pub fn open(data: &Path) -> Result<Arc<MemoryStore>> {
    let store = MemoryStore::openAfterDrain(data, || Ok(()))?;
    let settings = super::readJson(data, "settings.json")?;
    let prefs = &settings["settings"]["personalization"];
    store.configure(
        prefs["memoryEnabled"] != Value::Bool(false),
        prefs["embeddingModelId"].as_str(),
    )?;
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
    let Some(snapshot) = store.prepareExtraction(&context, summary)? else {
        return Ok(());
    };
    let summary = summary.to_owned();
    tokio::spawn(async move {
        let cancel = CancellationToken::new();
        match tokio::time::timeout(
            Duration::from_secs(60),
            extract(store, snapshot, model, policy, summary, &cancel),
        )
        .await
        {
            Ok(Ok(())) => (),
            Ok(Err(error)) => eprintln!("压缩时整理记忆失败：{error}"),
            Err(_) => {
                cancel.cancel();
                eprintln!("压缩时整理记忆超时");
            }
        }
    });
    Ok(())
}

async fn extract(
    store: Arc<MemoryStore>,
    snapshot: MemoryExtraction,
    model: Arc<BoundModel>,
    policy: Arc<BotPolicy>,
    summary: String,
    cancel: &CancellationToken,
) -> Result<()> {
    let input = PolicyInput::BuildMemoryExtraction {
        summary,
        scopes: snapshot.scopeMeanings(),
        existing: snapshot
            .candidates()
            .iter()
            .cloned()
            .map(serde_json::from_value)
            .collect::<Result<_, _>>()?,
    };
    let PolicyOutput::BuildMemoryExtraction(prompt) = policy.callBot(input, Cancellation::new())?
    else {
        bail!("整理策略没有返回提示词")
    };
    let embedder = model.embedding(&store).await?;
    let request = ModelRequest {
        purpose: RequestPurpose::Generation,
        session_id: Uuid::new_v4().to_string(),
        run_id: Some(Uuid::new_v4().to_string()),
        model: model.selectedModel(),
        settings: ModelSettings {
            thinking_level: None,
            context_window: None,
            max_output_tokens: Some(model.description().maxOutputTokens.min(1200)),
        },
        system_prompt: prompt.systemPrompt,
        messages: vec![Message::User {
            content: vec![Content::Text {
                text: prompt.prompt,
            }],
        }],
        tools: vec![],
    };
    model.preflight(&request)?;
    let reply = model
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
    store.applyExtraction(snapshot, &serde_json::to_value(ops)?, embedder)?;
    Ok(())
}
