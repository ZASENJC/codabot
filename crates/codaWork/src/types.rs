use serde::{Deserialize, Serialize};
use serde_json::Value;

fn defaultGeneralSpaceId() -> String {
    "sp-general".to_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceMode {
    Local,
    #[serde(alias = "remote")]
    Online,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceRole {
    Owner,
    Admin,
    Editor,
    Viewer,
}

impl WorkspaceRole {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Editor => "editor",
            Self::Viewer => "viewer",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "owner" => Some(Self::Owner),
            "admin" => Some(Self::Admin),
            "editor" => Some(Self::Editor),
            "viewer" => Some(Self::Viewer),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceManifest {
    pub workspaceId: String,
    pub name: String,
    pub mode: String,
    pub schemaVersion: u32,
    pub createdAt: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSummary {
    pub workspaceId: String,
    pub name: String,
    pub mode: WorkspaceMode,
    pub role: WorkspaceRole,
    #[serde(default, alias = "directory", skip_serializing_if = "Option::is_none")]
    pub localDirectory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workerOrigin: Option<String>,
    pub r2Enabled: bool,
    pub pendingKbCount: usize,
    pub todoOpenCount: usize,
    pub docCount: usize,
    pub surveyCount: usize,
    #[serde(default, alias = "hasOfflineCache")]
    pub offlineCacheReady: bool,
    #[serde(default)]
    pub offlineReadOnly: bool,
    pub createdAt: i64,
    pub updatedAt: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceRecord {
    pub id: String,
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub sortOrder: i64,
    pub createdAt: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentRecord {
    pub id: String,
    pub spaceId: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parentId: Option<String>,
    pub docType: String,
    pub title: String,
    #[serde(default)]
    pub contentMd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contentJson: Option<Value>,
    pub revision: i64,
    #[serde(default)]
    pub meta: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publicSlug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publicConfig: Option<Value>,
    #[serde(default)]
    pub updatedBy: String,
    #[serde(default)]
    pub createdAt: i64,
    pub updatedAt: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deletedAt: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock: Option<DocLockRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocLockRecord {
    pub docId: String,
    pub holderId: String,
    pub holderName: String,
    pub acquiredAt: i64,
    pub expiresAt: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocRevisionRecord {
    pub id: String,
    pub docId: String,
    pub revision: i64,
    pub title: String,
    pub contentMd: String,
    #[serde(default)]
    pub changeSummary: String,
    #[serde(default)]
    pub authorId: String,
    #[serde(default)]
    pub authorName: String,
    pub createdAt: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SecretScanFlag {
    pub line: usize,
    pub rule: String,
    pub severity: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KbProposalRecord {
    pub id: String,
    pub spaceId: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targetDocId: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publishedDocId: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseRevision: Option<i64>,
    pub proposedTitle: String,
    pub proposedMd: String,
    #[serde(default)]
    pub meta: Value,
    pub sourceKind: String,
    #[serde(default)]
    pub sourceDetail: String,
    #[serde(default)]
    pub secretScanFlags: Vec<SecretScanFlag>,
    pub status: String,
    #[serde(default)]
    pub submittedBy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewedBy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewNote: Option<String>,
    pub createdAt: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewedAt: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoRecord {
    pub id: String,
    pub spaceId: String,
    pub title: String,
    #[serde(default)]
    pub bodyMd: String,
    pub status: String,
    pub priority: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigneeId: Option<String>,
    #[serde(default)]
    pub assigneeName: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dueAt: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linkedDocId: Option<String>,
    pub revision: i64,
    #[serde(default)]
    pub sortOrder: i64,
    #[serde(default)]
    pub updatedBy: String,
    #[serde(default)]
    pub createdAt: i64,
    pub updatedAt: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurveyRecord {
    pub id: String,
    pub spaceId: String,
    pub title: String,
    #[serde(default)]
    pub introMd: String,
    #[serde(default)]
    pub introJson: Value,
    #[serde(default, alias = "schema")]
    pub fields: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publicSlug: Option<String>,
    pub isOpen: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startsAt: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endsAt: Option<i64>,
    #[serde(default)]
    pub limitPerIp: i64,
    #[serde(default)]
    pub privacyNotice: String,
    #[serde(default)]
    pub allowAttachment: bool,
    #[serde(default)]
    pub maxFileBytes: i64,
    #[serde(default)]
    pub turnstileSiteKey: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linkedReportDocId: Option<String>,
    pub revision: i64,
    #[serde(default)]
    pub createdAt: i64,
    #[serde(default)]
    pub updatedAt: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurveyResponseRecord {
    pub id: String,
    pub surveyId: String,
    pub answers: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submitterIp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submitterIpHash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submitterCountry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userAgent: Option<String>,
    #[serde(default, alias = "isInvalid")]
    pub flaggedInvalid: bool,
    pub submittedAt: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentRecord {
    pub id: String,
    #[serde(default = "defaultGeneralSpaceId")]
    pub spaceId: String,
    pub ownerType: String,
    pub ownerId: String,
    pub fileName: String,
    pub mime: String,
    pub sizeBytes: i64,
    pub sha256: String,
    pub storageKey: String,
    #[serde(default)]
    pub createdBy: String,
    pub createdAt: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberRecord {
    pub id: String,
    pub displayName: String,
    pub role: String,
    pub status: String,
    pub createdAt: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteRecord {
    pub id: String,
    pub role: String,
    pub createdBy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiresAt: Option<i64>,
    pub maxUses: i64,
    pub usedCount: i64,
    #[serde(default)]
    pub createdAt: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revokedAt: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTokenRecord {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    pub createdBy: String,
    #[serde(default)]
    pub createdAt: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lastUsedAt: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revokedAt: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub kind: String,
    pub id: String,
    pub spaceId: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docType: Option<String>,
    pub title: String,
    pub snippet: String,
    pub revision: i64,
    pub updatedAt: i64,
    #[serde(default)]
    pub score: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SurveyIpExportMode {
    Raw,
    Hash,
    None,
}

/// 删除调研的结果：调研连同回复样本与受访者附件一起删除。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurveyDeleteResult {
    pub deleted: bool,
    pub responsesDeleted: usize,
    pub attachmentsDeleted: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurveySummary {
    pub survey: SurveyRecord,
    pub totalResponses: usize,
    #[serde(default)]
    pub validResponses: usize,
    pub fieldStats: Value,
    pub sampleAnswers: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceOverview {
    pub workspace: WorkspaceSummary,
    pub spaces: Vec<SpaceRecord>,
    pub offlineReadOnly: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceExportSnapshot {
    pub schemaVersion: u32,
    pub workspaceId: String,
    pub name: String,
    pub exportedAt: i64,
    pub spaces: Vec<SpaceRecord>,
    pub documents: Vec<DocumentRecord>,
    pub docRevisions: Vec<DocRevisionRecord>,
    pub kbProposals: Vec<KbProposalRecord>,
    pub todos: Vec<TodoRecord>,
    pub surveys: Vec<SurveyRecord>,
    pub surveyResponses: Vec<SurveyResponseRecord>,
    pub attachments: Vec<AttachmentRecord>,
}
