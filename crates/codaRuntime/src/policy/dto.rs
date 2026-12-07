use super::prompt::{PromptInput, PromptOutput, Sender, SenderTool, WorkPromptInput};
use super::review::{ReviewDecision, ReviewInput};
use crate::tools::BotToolPolicy;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MemoryScope {
    Owner,
    #[serde(rename = "self")]
    SelfMemory,
    Room,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RelayKind {
    Bot,
    Group,
    Timer,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct MemoryAccessInput {
    pub group: bool,
    pub room: bool,
    pub relay: Option<RelayKind>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryAccess {
    pub read: Vec<MemoryScope>,
    pub write: Vec<MemoryScope>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeMeaning {
    pub scope: MemoryScope,
    pub meaning: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryCandidate {
    pub id: String,
    pub scope: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readonly: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PromptPair {
    pub systemPrompt: String,
    pub prompt: String,
}

/// 解析只产出候选操作，宿主写入时还需核对本轮可写范围和展示过的 id。
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum MemoryOperation {
    Add {
        scope: String,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tier: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        why: Option<String>,
    },
    Update {
        id: String,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tier: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        why: Option<String>,
    },
    Invalidate {
        id: String,
        reason: String,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IntentCall {
    pub tool: String,
    pub args: Map<String, Value>,
    pub reason: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerIntentInput {
    pub owner: Vec<String>,
    pub call: IntentCall,
}

/// 二进制是标准带填充 Base64；文本输入保留原导出的字符串语义。
#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum CharacterCardInput {
    Text {
        text: String,
        fileName: Option<String>,
    },
    Bytes {
        base64: String,
        fileName: Option<String>,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CardFormat {
    PngV3,
    PngV2,
    JsonV3,
    JsonV2,
    JsonV1,
    JsonCustom,
    Text,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ParsedCharacterCard {
    pub persona: String,
    pub format: CardFormat,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub greeting: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alternateGreetings: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RelaySource {
    pub kind: RelayKind,
    pub name: String,
    #[serde(default)]
    pub monitor: bool,
    #[serde(default)]
    pub direct: bool,
    #[serde(default)]
    pub connector: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ThinkingChain {
    pub thinking: String,
    pub text: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StatusTiming {
    pub thresholdMs: u64,
    pub intervalMs: u64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProgressInput {
    pub steps: u32,
    pub elapsedMs: u64,
    pub allowStatusReply: Option<bool>,
    #[serde(default)]
    pub canPlan: bool,
    #[serde(default)]
    pub hasTodoPlan: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ParsedBotIntro {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub greeting: Option<String>,
    pub suggestions: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(
    tag = "op",
    content = "input",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum PolicyInput {
    Prompt(PromptInput),
    WorkPrompt(WorkPromptInput),
    SenderTools {
        sender: Sender,
        tools: Vec<SenderTool>,
    },
    BotToolPolicy {},
    MemoryAccess(MemoryAccessInput),
    BuildMemoryExtraction {
        summary: String,
        scopes: Vec<ScopeMeaning>,
        existing: Vec<MemoryCandidate>,
        #[serde(default)]
        restricted: bool,
        #[serde(default)]
        slice: bool,
    },
    BuildQqGroupMemoryExtraction {
        summary: String,
        group: String,
        existing: Vec<MemoryCandidate>,
    },
    ParseMemoryExtraction {
        text: String,
    },
    NamedByOwner(OwnerIntentInput),
    BuildIntentReview(OwnerIntentInput),
    ParseIntentReview {
        text: String,
    },
    ParseCharacterCard(CharacterCardInput),
    ReplaceCardMacros {
        text: String,
        charName: Option<String>,
        userName: Option<String>,
    },
    FormatRelayMessage {
        source: RelaySource,
        content: String,
    },
    FormatGroupPost {
        name: String,
        file: Option<String>,
        #[serde(default)]
        owner: bool,
        #[serde(default)]
        direct: bool,
        content: String,
    },
    SplitThinkingChain {
        text: String,
    },
    StripThinkingChain {
        text: String,
    },
    ExtractShortStatusReplies {
        text: String,
    },
    BuildFallbackStatusReply {
        activeToolName: Option<String>,
    },
    SummarizeBotProgress {
        text: String,
        #[serde(default)]
        explicitOnly: bool,
    },
    StatusTiming {},
    ProgressNote(ProgressInput),
    Review(ReviewInput),
    ParseBotIntro {
        text: String,
    },
    PickBotAvatar {
        used: Vec<Option<String>>,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "op", content = "output", rename_all = "camelCase")]
pub enum PolicyOutput {
    Prompt(PromptOutput),
    WorkPrompt(String),
    SenderTools(Vec<String>),
    BotToolPolicy(BotToolPolicy),
    MemoryAccess(MemoryAccess),
    BuildMemoryExtraction(PromptPair),
    BuildQqGroupMemoryExtraction(PromptPair),
    ParseMemoryExtraction(Vec<MemoryOperation>),
    NamedByOwner(bool),
    BuildIntentReview(PromptPair),
    ParseIntentReview(bool),
    ParseCharacterCard(ParsedCharacterCard),
    ReplaceCardMacros(String),
    FormatRelayMessage(String),
    FormatGroupPost(String),
    SplitThinkingChain(ThinkingChain),
    StripThinkingChain(String),
    ExtractShortStatusReplies(Vec<String>),
    BuildFallbackStatusReply(String),
    SummarizeBotProgress(String),
    StatusTiming(StatusTiming),
    ProgressNote(Option<String>),
    Review(ReviewDecision),
    ParseBotIntro(ParsedBotIntro),
    PickBotAvatar(String),
}
