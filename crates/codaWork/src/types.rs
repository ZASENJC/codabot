use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceMode {
    Local,
    Remote,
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
    pub createdAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSummary {
    pub workspaceId: String,
    pub name: String,
    pub mode: WorkspaceMode,
    pub role: WorkspaceRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workerOrigin: Option<String>,
    pub r2Enabled: bool,
    pub pendingKbCount: usize,
    pub todoOpenCount: usize,
    pub docCount: usize,
    pub surveyCount: usize,
    pub hasOfflineCache: bool,
    pub offlineReadOnly: bool,
    pub createdAt: String,
    pub updatedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceRecord {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub description: String,
    pub sortOrder: i64,
    pub createdAt: String,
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
    pub updatedBy: String,
    pub updatedAt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deletedAt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocLockRecord {
    pub docId: String,
    pub holderId: String,
    pub holderName: String,
    pub acquiredAt: String,
    pub expiresAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocRevisionRecord {
    pub id: String,
    pub docId: String,
    pub revision: i64,
    pub title: String,
    pub contentMd: String,
    pub changeSummary: String,
    pub authorId: String,
    pub createdAt: String,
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
    pub baseRevision: Option<i64>,
    pub proposedTitle: String,
    pub proposedMd: String,
    #[serde(default)]
    pub meta: Value,
    pub sourceKind: String,
    pub sourceDetail: String,
    #[serde(default)]
    pub secretScanFlags: Vec<SecretScanFlag>,
    pub status: String,
    pub submittedBy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewedBy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewNote: Option<String>,
    pub createdAt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewedAt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoRecord {
    pub id: String,
    pub spaceId: String,
    pub title: String,
    pub bodyMd: String,
    pub status: String,
    pub priority: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigneeId: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dueAt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linkedDocId: Option<String>,
    pub revision: i64,
    pub sortOrder: i64,
    pub updatedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurveyRecord {
    pub id: String,
    pub spaceId: String,
    pub title: String,
    pub introMd: String,
    pub schema: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publicSlug: Option<String>,
    pub isOpen: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startsAt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endsAt: Option<String>,
    pub limitPerIp: i64,
    pub privacyNotice: String,
    pub allowAttachment: bool,
    pub maxFileBytes: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linkedReportDocId: Option<String>,
    pub revision: i64,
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
    pub submittedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentRecord {
    pub id: String,
    pub ownerType: String,
    pub ownerId: String,
    pub fileName: String,
    pub mime: String,
    pub sizeBytes: i64,
    pub sha256: String,
    pub storageKey: String,
    pub createdBy: String,
    pub createdAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberRecord {
    pub id: String,
    pub displayName: String,
    pub role: String,
    pub status: String,
    pub createdAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteRecord {
    pub id: String,
    pub role: String,
    pub createdBy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiresAt: Option<String>,
    pub maxUses: i64,
    pub usedCount: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revokedAt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTokenRecord {
    pub id: String,
    pub name: String,
    pub scopes: Vec<String>,
    pub createdBy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lastUsedAt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revokedAt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub kind: String,
    pub id: String,
    pub spaceId: String,
    pub docType: Option<String>,
    pub title: String,
    pub snippet: String,
    pub revision: i64,
    pub updatedAt: String,
    pub score: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SurveyIpExportMode {
    Raw,
    Hash,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurveySummary {
    pub survey: SurveyRecord,
    pub totalResponses: usize,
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
    pub exportedAt: String,
    pub spaces: Vec<SpaceRecord>,
    pub documents: Vec<DocumentRecord>,
    pub docRevisions: Vec<DocRevisionRecord>,
    pub kbProposals: Vec<KbProposalRecord>,
    pub todos: Vec<TodoRecord>,
    pub surveys: Vec<SurveyRecord>,
    pub surveyResponses: Vec<SurveyResponseRecord>,
    pub attachments: Vec<AttachmentRecord>,
}
