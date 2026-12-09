use serde::Serialize;

/// 随包策略唯一允许调用的操作；这里的名字同时是 ESM 分派键。
macro_rules! policyOperations {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
        pub enum PolicyOp {
            $(#[serde(rename = $name)] $variant),+
        }

        impl PolicyOp {
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $name),+ }
            }
        }
    };
}

policyOperations! {
    Prompt => "prompt",
    WorkPrompt => "workPrompt",
    SenderTools => "senderTools",
    BotToolPolicy => "botToolPolicy",
    MemoryAccess => "memoryAccess",
    BuildMemoryExtraction => "buildMemoryExtraction",
    BuildQqGroupMemoryExtraction => "buildQqGroupMemoryExtraction",
    ParseMemoryExtraction => "parseMemoryExtraction",
    NamedByOwner => "namedByOwner",
    BuildIntentReview => "buildIntentReview",
    ParseIntentReview => "parseIntentReview",
    BuildLinkReview => "buildLinkReview",
    ParseLinkReview => "parseLinkReview",
    ParseCharacterCard => "parseCharacterCard",
    ReplaceCardMacros => "replaceCardMacros",
    FormatRelayMessage => "formatRelayMessage",
    FormatGroupPost => "formatGroupPost",
    SplitThinkingChain => "splitThinkingChain",
    StripThinkingChain => "stripThinkingChain",
    ExtractShortStatusReplies => "extractShortStatusReplies",
    BuildFallbackStatusReply => "buildFallbackStatusReply",
    SummarizeBotProgress => "summarizeBotProgress",
    StatusTiming => "statusTiming",
    ProgressNote => "progressNote",
    Review => "review",
    MatchStandingGrant => "matchStandingGrant",
    ParseBotIntro => "parseBotIntro",
    PickBotAvatar => "pickBotAvatar",
}
