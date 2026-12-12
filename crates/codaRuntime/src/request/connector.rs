use serde::Deserialize;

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
