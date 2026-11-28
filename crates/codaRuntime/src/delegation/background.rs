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
    pub externalConnector: bool,
    pub sender: Option<Sender>,
    pub cloudRelay: Option<CloudRelay>,
    pub qqGroup: Option<Value>,
    pub depth: Option<u32>,
    pub intent: Option<String>,
    pub queryText: Option<String>,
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
