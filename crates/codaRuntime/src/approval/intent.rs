use super::RunTarget;
use crate::model::BoundModel;
use coda_contracts::RunOptionsThinkingLevel::{High, Low, Max, Medium, Minimal, Ultra, Xhigh};
use coda_kernel::embedded::{
    Block, CancellationToken, Content, Message, Model, ModelRequest, ModelSettings, ModelTransport,
    RequestPurpose,
};

/// 供 `ApprovalHost::intentModel` 调用。沿用该轮已经授权的模型与供应商，复核请求只有主人原话和脱敏参数。
pub async fn boundIntentText(
    bound: &BoundModel,
    target: &RunTarget,
    selected: &Model,
    systemPrompt: String,
    prompt: String,
    cancel: &CancellationToken,
) -> anyhow::Result<String> {
    let description = bound.description();
    let thinking = [Minimal, Low, Medium, High, Xhigh, Max, Ultra]
        .into_iter()
        .find(|level| description.reasoningLevels.contains(level));
    let request = ModelRequest {
        purpose: RequestPurpose::Generation,
        session_id: target.sessionId.clone(),
        run_id: Some(target.runId.clone()),
        model: selected.clone(),
        settings: ModelSettings {
            thinking_level: thinking.map(|level| level.to_string()),
            context_window: None,
            max_output_tokens: Some(200),
        },
        system_prompt: systemPrompt,
        messages: vec![Message::User {
            content: vec![Content::Text { text: prompt }],
        }],
        tools: vec![],
    };
    bound.preflight(&request)?;
    let reply = bound
        .complete(&request, &|_| Ok(()), cancel.clone())
        .await?;
    Ok(reply
        .blocks
        .into_iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n"))
}
