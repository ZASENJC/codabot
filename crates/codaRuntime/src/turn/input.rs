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
    pub localKernel: Option<String>,
    /// 仅接受宿主给出的原生选项摘要，或显式请求发送前询问模型。
    pub kernelModel: Option<String>,
    pub kernelEffort: Option<String>,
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
    #[serde(skip)]
    pub goal: Option<crate::goal::GoalTurnInput>,
    /// Work 回合来自 Harness 页面；是否开放本机终端仍由 `Profile::hasHarnessShell` 按来源判定。
    #[serde(default)]
    pub harness: bool,
    /// 发起页面能代为查询当前位置、附近地点与天气。是否开放仍由 `Profile::hasDevice` 按来源判定。
    #[serde(default)]
    pub deviceTools: bool,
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
        // Work 保持独立端点语义：只额外开放显式停止（写 userStopped 区别于断页）与会话目标，不开放追加或群传话。
        if ["localKernel", "kernelModel", "kernelEffort"]
            .iter()
            .any(|key| fields.contains_key(*key))
            && (entry != Entry::Bot || !cfg!(feature = "harness"))
        {
            return Err(TurnError::forbidden("此入口不支持本地内核"));
        }
        let allowed = match entry {
            Entry::Bot => &[
                "clientRequestId",
                "append",
                "stop",
                "goal",
                "localKernel",
                "kernelModel",
                "kernelEffort",
                "deviceTools",
            ][..],
            Entry::Work => &[
                "directory",
                "canvas",
                "harness",
                "linkMessageId",
                "goal",
                "stop",
            ][..],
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
        let goal = match fields.remove("goal") {
            Some(goalValue) => Some(
                crate::goal::parseGoalTurnInput(&goalValue)
                    .map_err(|message| TurnError::bad(&message))?,
            ),
            None => None,
        };
        let mut input: Self = serde_json::from_value(value).map_err(|_| invalid())?;
        input.goal = goal;
        if input.sessionFile.as_deref().is_some_and(|s| !validFile(s))
            || (entry == Entry::Bot && input.sessionFile.is_none())
            || (entry == Entry::Work
                && (input.directory.as_deref().is_none_or(str::is_empty)
                    || (input.stop && input.sessionFile.is_none())
                    || (!input.stop
                        && input.prompt.is_none()
                        && !matches!(input.goal, Some(crate::goal::GoalTurnInput::Resume { .. })))))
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
        let trimmedPrompt = input.prompt.as_deref().unwrap_or("").trim().to_owned();
        if let Some(goalInput) = &input.goal {
            if input.stop || input.append || input.resendFrom.is_some() {
                return Err(TurnError::bad("会话目标请求不能与停止、追加或重发同时使用"));
            }
            if matches!(goalInput, crate::goal::GoalTurnInput::Start { .. }) {
                let goalPrompt = crate::goal::trimText(input.prompt.as_deref().unwrap_or(""));
                let len = crate::goal::utf16Len(goalPrompt);
                if !(crate::goal::minObjectiveChars..=crate::goal::maxObjectiveChars).contains(&len)
                {
                    return Err(TurnError::bad(&format!(
                        "目标描述长度须为 {} 至 {} 个字符",
                        crate::goal::minObjectiveChars,
                        crate::goal::maxObjectiveChars
                    )));
                }
            }
        }
        if input.kernelModel.is_some() || input.kernelEffort.is_some() {
            let valid = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
            if !matches!(input.localKernel.as_deref(), Some("codex" | "agy"))
                || input
                    .kernelModel
                    .as_deref()
                    .is_some_and(|m| m != "ask" && !valid(m))
                || input.kernelEffort.as_deref().is_some_and(|e| {
                    !valid(e) || input.kernelModel.as_deref().is_none_or(|m| m == "ask")
                })
            {
                return Err(TurnError::bad("原生模型选项无效，请重新选择"));
            }
        }
        if let Some(kernel) = input.localKernel.as_deref()
            && (!matches!(kernel, "codex" | "codexCoda" | "agy")
                || input.stop
                || input.append
                || input.goal.is_some()
                || input.mentions.as_ref().is_some_and(|m| !m.is_empty())
                || (trimmedPrompt.is_empty() && !input.hasReferences()))
        {
            return Err(TurnError::bad(
                "外部内核仅支持单聊文字和附件，不支持提及或目标",
            ));
        }
        if !input.stop
            && input.modelId.is_none()
            && !matches!(input.localKernel.as_deref(), Some("codex" | "agy"))
        {
            return Err(TurnError::bad("请先选择模型"));
        }
        input.prompt = Some(trimmedPrompt);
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
