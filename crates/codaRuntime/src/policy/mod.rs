//! 回合私有的内置 Bot 策略。模型、外部插件和页面不能指定导出名或传执行句柄。
#![allow(non_snake_case, non_upper_case_globals)] // 沿用项目及 TS 契约的小驼峰命名。

mod dto;
mod limits;
mod prompt;
mod review;

pub use dto::*;
pub use prompt::*;
pub use review::{
    BuiltinKind, PermissionMode, ReviewDecision, ReviewInput, TrustedReviewContext, validReviewCode,
};

use crate::tools::BotToolPolicy;
use coda_plugin_host::policy::{PolicyOp, PolicyWorker};
use coda_plugin_host::{Cancellation, PluginError, Result};
use limits::{
    inputLimit, maxCardWireBytes, maxInputBytes, maxOutputBytes, validMemoryOperations, wireLimit,
};
use review::ReviewRequest;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::HashSet;

/// 每次回合开始创建，结束时随回合释放。一个 worker 只有一个进度闭包。
pub struct BotPolicy {
    worker: PolicyWorker,
}

fn decode<T: DeserializeOwned>(result: Value, op: PolicyOp) -> Result<T> {
    serde_json::from_value(result).map_err(|_| invalidOutput(op))
}

fn invalidOutput(op: PolicyOp) -> PluginError {
    PluginError::internal(format!("内置策略 {} 返回了无效结果", op.as_str()))
}

fn ensureActive(cancellation: &Cancellation) -> Result<()> {
    if cancellation.isCancelled() {
        Err(PluginError::cancelled())
    } else {
        Ok(())
    }
}

impl BotPolicy {
    pub fn start() -> Result<Self> {
        Ok(Self {
            worker: PolicyWorker::start()?,
        })
    }

    fn invoke(&self, op: PolicyOp, payload: Value, cancellation: &Cancellation) -> Result<Value> {
        ensureActive(cancellation)?;
        let output = self.worker.call(op, payload, cancellation.clone())?;
        ensureActive(cancellation)?;
        let limit = if op == PolicyOp::ParseCharacterCard {
            maxCardWireBytes
        } else {
            maxOutputBytes
        };
        wireLimit(&output, limit)?;
        Ok(output)
    }

    fn request<T: DeserializeOwned>(
        &self,
        op: PolicyOp,
        data: &impl Serialize,
        cancellation: &Cancellation,
    ) -> Result<T> {
        ensureActive(cancellation)?;
        wireLimit(data, maxInputBytes)?;
        let result = self.invoke(op, serde_json::to_value(data)?, cancellation)?;
        decode(result, op)
    }

    pub fn prompt(&self, input: &PromptInput, cancellation: Cancellation) -> Result<PromptOutput> {
        self.request(PolicyOp::Prompt, input, &cancellation)
    }

    pub fn workPrompt(
        &self,
        input: &WorkPromptInput,
        cancellation: Cancellation,
    ) -> Result<String> {
        self.request(PolicyOp::WorkPrompt, input, &cancellation)
    }

    pub fn senderTools(
        &self,
        tools: &[SenderTool],
        sender: &Sender,
        cancellation: Cancellation,
    ) -> Result<Vec<String>> {
        #[derive(Serialize)]
        struct Candidates<'a> {
            tools: &'a [SenderTool],
            sender: &'a Sender,
        }
        let names: Vec<String> = self.request(
            PolicyOp::SenderTools,
            &Candidates { tools, sender },
            &cancellation,
        )?;
        // 只交回受信候选中已有的工具，保留当前注册顺序；策略不能凭名字新注册工具。
        let allowed: HashSet<_> = names.into_iter().collect();
        Ok(tools
            .iter()
            .filter(|tool| allowed.contains(&tool.name))
            .map(|tool| tool.name.clone())
            .collect())
    }

    pub fn botToolPolicy(&self, cancellation: Cancellation) -> Result<BotToolPolicy> {
        self.request(
            PolicyOp::BotToolPolicy,
            &serde_json::Map::<String, Value>::new(),
            &cancellation,
        )
    }

    /// 受信元数据只在 Rust 调用时拼入，页面或模型提供的 JSON 无法设置 review.context。
    pub fn callBot(&self, input: PolicyInput, cancellation: Cancellation) -> Result<PolicyOutput> {
        ensureActive(&cancellation)?;
        let limit = inputLimit(&input)?;
        let invoke = |op| -> Result<Value> {
            wireLimit(&input, limit)?;
            let mut envelope = serde_json::to_value(&input)?;
            let payload = envelope
                .as_object_mut()
                .and_then(|fields| fields.remove("input"))
                .ok_or_else(|| PluginError::internal("策略输入缺少对象"))?;
            self.invoke(op, payload, &cancellation)
        };
        // 每个变体同时锁定操作名和对应的返回类型，不解析随输入指定的输出类型。
        macro_rules! call {
            ($op:ident) => {{
                let op = PolicyOp::$op;
                decode(invoke(op)?, op).map(PolicyOutput::$op)
            }};
        }
        match &input {
            PolicyInput::Prompt(input) => self
                .prompt(input, cancellation.clone())
                .map(PolicyOutput::Prompt),
            PolicyInput::WorkPrompt(input) => self
                .workPrompt(input, cancellation.clone())
                .map(PolicyOutput::WorkPrompt),
            PolicyInput::SenderTools { tools, sender } => self
                .senderTools(tools, sender, cancellation.clone())
                .map(PolicyOutput::SenderTools),
            PolicyInput::BotToolPolicy {} => self
                .botToolPolicy(cancellation.clone())
                .map(PolicyOutput::BotToolPolicy),
            PolicyInput::MemoryAccess(_) => call!(MemoryAccess),
            PolicyInput::BuildMemoryExtraction { .. } => call!(BuildMemoryExtraction),
            PolicyInput::BuildQqGroupMemoryExtraction { .. } => call!(BuildQqGroupMemoryExtraction),
            PolicyInput::ParseMemoryExtraction { .. } => {
                let op = PolicyOp::ParseMemoryExtraction;
                let result: Vec<MemoryOperation> = decode(invoke(op)?, op)?;
                if !validMemoryOperations(&result) {
                    return Err(invalidOutput(op));
                }
                Ok(PolicyOutput::ParseMemoryExtraction(result))
            }
            PolicyInput::NamedByOwner(_) => call!(NamedByOwner),
            PolicyInput::BuildIntentReview(_) => call!(BuildIntentReview),
            PolicyInput::ParseIntentReview { .. } => call!(ParseIntentReview),
            PolicyInput::BuildLinkReview(_) => call!(BuildLinkReview),
            PolicyInput::ParseLinkReview { .. } => call!(ParseLinkReview),
            PolicyInput::ParseCharacterCard(_) => {
                let op = PolicyOp::ParseCharacterCard;
                let result: ParsedCharacterCard = decode(invoke(op)?, op)?;
                if result.persona.is_empty() || result.persona.encode_utf16().count() > 20_000 {
                    return Err(invalidOutput(op));
                }
                Ok(PolicyOutput::ParseCharacterCard(result))
            }
            PolicyInput::ReplaceCardMacros { .. } => call!(ReplaceCardMacros),
            PolicyInput::FormatRelayMessage { .. } => call!(FormatRelayMessage),
            PolicyInput::FormatGroupPost { .. } => call!(FormatGroupPost),
            PolicyInput::SplitThinkingChain { .. } => call!(SplitThinkingChain),
            PolicyInput::StripThinkingChain { .. } => call!(StripThinkingChain),
            PolicyInput::ExtractShortStatusReplies { .. } => call!(ExtractShortStatusReplies),
            PolicyInput::BuildFallbackStatusReply { .. } => call!(BuildFallbackStatusReply),
            PolicyInput::SummarizeBotProgress { .. } => call!(SummarizeBotProgress),
            PolicyInput::StatusTiming {} => call!(StatusTiming),
            PolicyInput::ProgressNote(_) => call!(ProgressNote),
            PolicyInput::Review(review) => {
                let context = review
                    .context
                    .as_ref()
                    .ok_or_else(|| PluginError::invalid("缺少受信的工具审查上下文"))?;
                let request = ReviewRequest {
                    name: &review.name,
                    params: &review.params,
                    context,
                };
                self.request(PolicyOp::Review, &request, &cancellation)
                    .map(PolicyOutput::Review)
            }
            PolicyInput::MatchStandingGrant { grants, .. } => {
                let op = PolicyOp::MatchStandingGrant;
                let result: Option<String> = decode(invoke(op)?, op)?;
                // 只能交回传入的授权编号，策略不能凭空造出授权。
                if result
                    .as_ref()
                    .is_some_and(|id| !grants.iter().any(|grant| &grant.id == id))
                {
                    return Err(invalidOutput(op));
                }
                Ok(PolicyOutput::MatchStandingGrant(result))
            }
            PolicyInput::ParseBotIntro { .. } => call!(ParseBotIntro),
            PolicyInput::PickBotAvatar { .. } => call!(PickBotAvatar),
        }
    }
}
