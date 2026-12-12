use super::prompt::{PromptInput, PromptOutput, Sender, SenderTool, WorkPromptInput};
use super::review::{ReviewDecision, ReviewInput};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ToolGroup {
    pub name: String,
    pub label: String,
    pub description: String,
    pub tools: Vec<String>,
}

#[derive(Clone, Default, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BotToolPolicy {
    pub botToolGroups: Vec<ToolGroup>,
    pub builtinToolPlugins: BTreeMap<String, Vec<String>>,
    pub connectorBotToolPlugins: Vec<String>,
    pub coreBotToolPlugins: Vec<String>,
    pub readOnlyTools: Vec<String>,
}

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

/// 远程联调本机命令的授权模式（harnessRemoteLinkDesign §16）。
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LinkCommandMode {
    Ask,
    Smart,
    Full,
}

/// 远程联调命令审查的输入：路径与受保护目录由宿主装配，命令来自远端。
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LinkReviewInput {
    pub command: String,
    /// 本机执行目录（绝对路径）。
    pub cwd: String,
    /// 相对本机工作区的执行目录（根为空）。
    pub cwdRel: String,
    /// 本机工作区根（绝对路径）。
    pub workspace: String,
    pub home: String,
    pub protectedPluginPaths: Vec<String>,
    /// `macos`、`windows` 或 `linux`。
    pub platform: String,
    pub mode: LinkCommandMode,
}

/// 规则判定：拒绝、请主人确认、直接执行，或交给判断模型（附提示词）。
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "decision", rename_all = "camelCase", deny_unknown_fields)]
pub enum LinkReview {
    Blocked { reason: String },
    Confirm { reason: String },
    Allow,
    Model { systemPrompt: String, prompt: String },
}

/// 判断模型的回答：只有明确放行才为 true；否则带上给主人看的原因。
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LinkJudgement {
    pub allow: bool,
    pub reason: String,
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

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProgressTrackerState {
    #[serde(default)]
    pub lastSteps: u32,
    #[serde(default)]
    pub lastTimeMs: u64,
    #[serde(default)]
    pub lastStatusPromptMs: u64,
    #[serde(default)]
    pub planSuggested: bool,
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
    #[serde(default)]
    pub state: ProgressTrackerState,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProgressNoteOutput {
    pub note: Option<String>,
    pub state: ProgressTrackerState,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ParsedBotIntro {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub greeting: Option<String>,
    pub suggestions: Vec<String>,
}

/// 权限连接器长期授权的作用范围（docs/imConnectorDesign.md §5.1）：IM 平台、一条例行任务或一张记忆卡。
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum GrantScope {
    Connector { connector: String },
    Routine { coda: String, routineId: String },
    Memory { store: String, memoryId: String },
}

impl GrantScope {
    /// 与 `packages/bot` 的 `standingGrantScopeKey()` 一致。
    pub fn key(&self) -> String {
        match self {
            Self::Connector { connector } => format!("connector:{connector}"),
            Self::Routine { coda, routineId } => format!("routine:{coda}:{routineId}"),
            Self::Memory { store, memoryId } => format!("memory:{store}:{memoryId}"),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StandingGrantRule {
    pub id: String,
    pub scope: GrantScope,
    pub tool: String,
    pub codes: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StandingGrantCall {
    pub tool: String,
    pub codes: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(
    tag = "op",
    content = "input",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum PolicyInput {
    Prompt(Box<PromptInput>),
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
    /// QQ 群聊记录提炼（docs/imConnectorDesign.md §7.4）：写入本群记忆库的 `self` 作用域，只出 A、B 级。
    BuildQqGroupMemoryExtraction {
        summary: String,
        group: String,
        existing: Vec<MemoryCandidate>,
        #[serde(default)]
        rules: bool,
        #[serde(default)]
        ephemeral: bool,
    },
    ParseMemoryExtraction {
        text: String,
    },
    NamedByOwner(OwnerIntentInput),
    BuildIntentReview(OwnerIntentInput),
    ParseIntentReview {
        text: String,
    },
    BuildLinkReview(LinkReviewInput),
    ParseLinkReview {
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
    MatchStandingGrant {
        grants: Vec<StandingGrantRule>,
        call: StandingGrantCall,
        scopes: Vec<String>,
    },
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
    BuildLinkReview(LinkReview),
    ParseLinkReview(LinkJudgement),
    ParseCharacterCard(ParsedCharacterCard),
    ReplaceCardMacros(String),
    FormatRelayMessage(String),
    SplitThinkingChain(ThinkingChain),
    StripThinkingChain(String),
    ExtractShortStatusReplies(Vec<String>),
    BuildFallbackStatusReply(String),
    SummarizeBotProgress(String),
    StatusTiming(StatusTiming),
    ProgressNote(ProgressNoteOutput),
    Review(ReviewDecision),
    MatchStandingGrant(Option<String>),
    ParseBotIntro(ParsedBotIntro),
    PickBotAvatar(String),
}
