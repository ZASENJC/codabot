use crate::{
    memory::{MemoryContext, MemoryExtraction, MemoryStore, control::Command},
    model::BoundModel,
    policy::{BotPolicy, PolicyInput, PolicyOutput},
};
use anyhow::{Result, bail};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Request, State},
    http::StatusCode,
    routing::post,
};
use coda_kernel::embedded::{
    Block, CancellationToken, Content, Message, ModelRequest, ModelSettings, ModelTransport,
    RequestPurpose,
};
use coda_plugin_host::Cancellation;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};
use uuid::Uuid;

/// 在启动第一个 sidecar 前调用。此后每一代 Bun 仅持有该代 vault 的访问权。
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

pub fn router(store: Arc<MemoryStore>, token: String) -> Router {
    Router::new()
        .route("/_control/memory", post(handle))
        .with_state((store, Arc::<str>::from(token)))
}

async fn handle(
    State((store, token)): State<(Arc<MemoryStore>, Arc<str>)>,
    request: Request,
) -> (StatusCode, Json<Value>) {
    let candidate = request
        .headers()
        .get("x-coda-vault-proxy-token")
        .map(|h| h.as_bytes())
        .unwrap_or_default();
    let valid = candidate.len() == token.len()
        && candidate
            .iter()
            .zip(token.as_bytes())
            .fold(0u8, |d, (x, y)| d | (x ^ y))
            == 0;
    if !valid {
        return (StatusCode::UNAUTHORIZED, Json(json!({"ok":false})));
    }
    let Ok(bytes) = to_bytes(request.into_body(), 64 * 1024 * 1024).await else {
        return (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({"ok":false})));
    };
    let Ok(command) = serde_json::from_slice::<Command>(&bytes) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok":false,"message":"记忆请求无效"})),
        );
    };
    match tokio::task::spawn_blocking(move || store.control(command)).await {
        Ok(Ok(value)) => (StatusCode::OK, Json(json!({"ok":true,"value":value}))),
        Ok(Err(error)) => (
            StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            Json(
                json!({"ok":false,"message":if error.status>=500 {"服务暂时不可用，请稍后再试"} else {&error.message}}),
            ),
        ),
        Err(_) => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"ok":false}))),
    }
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
