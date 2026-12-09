use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum BackgroundRequest {
    Run(Box<BackgroundTurn>),
    Cancel {
        requestId: Uuid,
    },
    GroupStatus {
        thread: String,
        session: String,
        run: String,
        data: Value,
    },
    GroupPost {
        requestId: Uuid,
        thread: String,
        text: String,
        details: Value,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackgroundTurn {
    pub requestId: Uuid,
    pub file: String,
    pub thread: String,
    pub relay: Relay,
    pub prompt: String,
    pub modelId: String,
    pub thinkingLevel: Option<String>,
    pub contextWindow: Option<u32>,
    pub maxOutputTokens: Option<u32>,
    pub localClient: bool,
    pub restricted: bool,
    /// IM 连接器转来的回合：连接器插件与入站会话，由连接器按已验证的入站事件填写。
    pub connector: Option<ConnectorTurn>,
    pub sender: Option<Sender>,
    pub cloudRelay: Option<CloudRelay>,
    pub depth: Option<u32>,
    pub intent: Option<String>,
    pub queryText: Option<String>,
    /// 例行任务运行时的任务 ID，权限连接器按它匹配任务卡授权。
    #[serde(default)]
    pub routineId: Option<String>,
}
/// IM 连接器回合的来源会话。`chatType` 取连接器自己的会话类型（QQ 为 `c2c` / `group` / `channel` / `dms`）。
#[derive(Debug, Clone, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ConnectorTurn {
    pub plugin: String,
    pub chatType: String,
    pub targetId: String,
    /// 触发这一回合的入站消息 ID（被动回复与批准后续跑用）。
    #[serde(default)]
    pub messageId: String,
    /// 发送者的统一 ID（平台提供时），批准后续跑时重新确认主人身份用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub senderUnion: Option<String>,
}
impl ConnectorTurn {
    /// 群聊会话的群 ID；私聊、频道不算群聊。
    pub fn groupId(&self) -> Option<&str> {
        (self.chatType == "group").then_some(self.targetId.as_str())
    }
}
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sender {
    pub id: String,
    pub name: String,
    pub owner: bool,
}
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Relay {
    pub kind: RelayKind,
    pub name: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub direct: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub monitor: bool,
}
#[derive(Debug, Clone, Copy, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RelayKind {
    Bot,
    Group,
    Timer,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudRelay {
    pub userId: String,
    pub tenant: String,
}
impl BackgroundTurn {
    pub fn wasAccepted(&self, history: &crate::history::WorkHistory) -> bool {
        let id = self.requestId.to_string();
        history.rows().iter().any(|row| {
            row["type"] == "custom"
                && row["customType"] == "codaRequestReceipt"
                && row["data"]["requestId"] == id
        })
    }
    pub fn sourceRow(&self, messageId: &str) -> Value {
        let mut data = json!(self.relay);
        data["messageId"] = json!(messageId);
        json!({"type":"custom","customType":"codaRelay","data":data})
    }
}
