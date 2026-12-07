use super::{Entry, TurnError};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

/// HTTP 可接受的字段。身份、工作区授权、活动线程和执行句柄均不从正文反序列化。
#[derive(Deserialize)]
pub struct TurnInput {
    pub prompt: Option<String>,
    pub directory: Option<String>,
    pub sessionFile: Option<String>,
    pub modelId: Option<String>,
    pub thinkingLevel: Option<String>,
    pub contextWindow: Option<u32>,
    pub maxOutputTokens: Option<u32>,
    pub attachments: Option<Vec<Value>>,
    pub mentions: Option<Vec<Value>>,
    pub canvas: Option<Value>,
    pub clientRequestId: Option<Uuid>,
    pub resendFrom: Option<String>,
    #[serde(default)]
    pub append: bool,
    #[serde(default)]
    pub stop: bool,
    pub directTo: Option<String>,
    #[serde(default)]
    pub subagentForkPreview: bool,
    /// Work 回合来自 Harness 页面；是否开放本机终端仍由 `Profile::hasHarnessShell` 按来源判定。
    #[serde(default)]
    pub harness: bool,
    /// 远程联调来信编号（harnessRemoteLinkDesign §9.2）：页面代办投递，宿主按编号取出原文作为本回合的输入，
    /// 不信任页面传来的正文；回合从第一步起带污点。
    pub linkMessageId: Option<String>,
}

fn validFile(name: &str) -> bool {
    name.strip_suffix(".jsonl").is_some_and(|stem| {
        !stem.is_empty()
            && stem
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_' || ch == b'-')
    })
}

impl TurnInput {
    pub(crate) fn parse(entry: Entry, mut value: Value) -> Result<Self, TurnError> {
        let invalid = || TurnError::bad("参数错误");
        let fields = value.as_object_mut().ok_or_else(invalid)?;
        // 与原端点的字段选择一致，Work 不能借用 Coda 的停止、追加或群传话语义。
        let allowed = match entry {
            Entry::Bot => &["clientRequestId", "append", "stop", "directTo"][..],
            Entry::Work => &["directory", "canvas", "subagentForkPreview", "harness", "linkMessageId"][..],
        };
        fields.retain(|name, _| {
            matches!(
                name.as_str(),
                "prompt"
                    | "attachments"
                    | "mentions"
                    | "modelId"
                    | "thinkingLevel"
                    | "contextWindow"
                    | "maxOutputTokens"
                    | "sessionFile"
                    | "resendFrom"
            ) || allowed.contains(&name.as_str())
        });
        if fields.values().any(Value::is_null) {
            return Err(invalid());
        }
        let mut input: Self = serde_json::from_value(value).map_err(|_| invalid())?;
        if input.sessionFile.as_deref().is_some_and(|s| !validFile(s))
            || input.directTo.as_deref().is_some_and(|s| !validFile(s))
            || (entry == Entry::Bot && input.sessionFile.is_none())
            || (entry == Entry::Work
                && (input.directory.as_deref().is_none_or(str::is_empty) || input.prompt.is_none()))
            || input.modelId.as_deref() == Some("")
            || input
                .contextWindow
                .is_some_and(|n| !(1..=10_485_760).contains(&n))
            || input
                .maxOutputTokens
                .is_some_and(|n| !(1..=1_048_576).contains(&n))
            || input.thinkingLevel.as_deref().is_some_and(|s| {
                !matches!(
                    s,
                    "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra"
                )
            })
            || input
                .resendFrom
                .as_deref()
                .is_some_and(|s| s.is_empty() || s.encode_utf16().count() > 128)
            || input.attachments.as_ref().is_some_and(|v| v.len() > 20)
            || input.mentions.as_ref().is_some_and(|v| v.len() > 20)
            || input.linkMessageId.as_deref().is_some_and(|id| {
                !input.harness
                    || input.sessionFile.is_none()
                    || input.hasReferences()
                    || input.resendFrom.is_some()
                    || input.canvas.is_some()
                    || !(1..=32).contains(&id.len())
                    || !id.bytes().all(|b| b.is_ascii_alphanumeric())
            })
        {
            return Err(invalid());
        }
        if !input.stop && input.modelId.is_none() {
            return Err(TurnError::bad("请先选择模型"));
        }
        input.prompt = Some(input.prompt.as_deref().unwrap_or("").trim().to_owned());
        Ok(input)
    }
    pub fn text(&self) -> &str {
        self.prompt.as_deref().unwrap_or("")
    }
    pub fn hasReferences(&self) -> bool {
        self.attachments.as_ref().is_some_and(|v| !v.is_empty())
            || self.mentions.as_ref().is_some_and(|v| !v.is_empty())
    }
}
