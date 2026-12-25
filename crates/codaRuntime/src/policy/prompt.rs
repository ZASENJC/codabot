use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sender {
    pub id: String,
    pub name: String,
    pub owner: bool,
}

/// 只有名字可进入策略，工具实现和权限句柄留在宿主。
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SenderTool {
    pub name: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkbenchMode {
    Work,
    Background,
    Off,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ScienceMode {
    Science,
    Background,
    Off,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BotPreset {
    Fish,
    LiteratureScout,
    WorkspaceDeployer,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoomMember {
    pub name: String,
    pub file: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GroupPeerEntry {
    pub name: String,
    pub mention: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BotPlugins {
    pub tools: Vec<String>,
    pub skills: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BotIdentity {
    pub name: String,
    pub storeId: Option<String>,
    pub workspace: Option<String>,
    pub workspaceMissing: Option<bool>,
    pub members: Option<Vec<String>>,
    pub isDefault: Option<bool>,
    pub room: Option<String>,
    pub roomMembers: Option<Vec<RoomMember>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groupRoomMode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groupAddressed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groupPeers: Option<Vec<GroupPeerEntry>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groupPreemptedNotice: Option<String>,
    pub preset: Option<BotPreset>,
    pub persona: Option<String>,
    pub plugins: Option<BotPlugins>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PinnedMemory {
    #[serde(rename = "self")]
    pub selfItems: Vec<String>,
    pub room: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PromptInput {
    pub sender: Sender,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userName: Option<String>,
    pub persona: Option<String>,
    pub identity: Option<BotIdentity>,
    pub pinned: Option<PinnedMemory>,
    pub qqGroupMemorySection: Option<String>,
    #[serde(default)]
    pub chatOnly: bool,
    /// 手机本机回合实际带有工具。模型不支持工具时为假。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub phoneTools: bool,
    pub workbench: Option<WorkbenchMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub science: Option<ScienceMode>,
}

/// 宿主注入 Work 默认全文；已保存文本的旧模板在 JS 中按原规则展开。
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkPromptInput {
    pub defaultPrompt: String,
    pub savedPrompt: Option<String>,
    pub hasTools: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PromptOutput {
    pub systemPrompt: String,
    pub runtimeContext: Vec<String>,
}
