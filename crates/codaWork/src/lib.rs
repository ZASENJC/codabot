//! Coda for Work 专属后端定义与协作空间核心引擎：
//! 包含工作台模块包规格、Work 路由判定、最近工程列表规范化、共享 SQLite+FTS5 本地引擎、
//! 脱敏扫描器、OS 钥匙串凭据隔离、受信出站客户端、便携归档包、CF 一键部署器及 12 个原生工具。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod adapter;
pub mod archive;
pub mod cfDeployer;
pub mod error;
pub mod fts;
pub mod localStore;
pub mod notionImport;
pub mod projects;
pub mod remoteClient;
pub mod schema;
pub mod secretScanner;
pub mod toolCatalog;
pub mod tools;
pub mod types;
pub mod vaultStore;

pub use adapter::WorkspaceAdapter;
pub use archive::{
    exportWorkspaceZip, importWorkspaceZip, maxArchiveBytes, maxArchiveEntries, readZipBounded,
    validateArchiveEntryPath, writeZipAtomic,
};
pub use cfDeployer::{
    CfAccountInfo, CfDeployParams, CfDeployProgress, CfDeployResult, CfDeployer, CfPreflightResult,
};
pub use error::{WorkError, WorkResult};
pub use fts::{buildFtsMatchQuery, extractMetaText, tokenizeForFts};
pub use localStore::{
    CreateDocInput, CreateSurveyInput, CreateTodoInput, KbProposeInput, KbReviewInput,
    LocalRegistryRecord, LocalWorkspaceStore, UpdateDocInput, UpdateSurveyInput, UpdateTodoInput,
    UpsertSpaceInput, UpsertSurveyInput, UpsertTodoInput, formatSurveyCsv, listLocalRegistry,
    maxSurveyCoverBytes, normalizeSurveyIntroJson, nowEpochMs, summarizeSurveyResponses,
    unregisterLocalWorkspace,
};
pub use notionImport::{
    NotionDuplicatePolicy, NotionImportRequest, NotionImportResult, NotionImportSelection,
    NotionImportSource, NotionImportTarget, NotionImporter, NotionItemKind, NotionPreviewItem,
    NotionPreviewResponse, maxNotionZipBytes, maxNotionZipEntries,
};
pub use remoteClient::{
    BootstrapOutcome, RedeemInviteOutcome, RemoteWorkspaceClient, TokenOverviewOutcome,
    WorkerHealthInfo,
};
pub use schema::{applySchema, workspaceSchemaSql, workspaceSchemaVersion};
pub use secretScanner::{hasHighSeveritySecretFlags, scanSecrets};
pub use toolCatalog::{
    WorkspaceToolCatalogMode, WorkspaceToolExit, WorkspaceToolRisk, WorkspaceToolSpec,
    WorkspaceToolSubset, opsKbSkillMarkdown, surveyFieldTypes, workspaceBotToolGroupEntry,
    workspaceToolDescriptors, workspaceToolDescriptorsForMode, workspaceToolSpec,
    workspaceToolSpecs,
};
pub use tools::{
    CfDeployCardBridge, WorkspaceCallerBridge, WorkspaceLocalFile, WorkspaceOwnerCard,
    WorkspacePageOpener, WorkspaceToolContext, executeWorkspaceTool, ownerCardAllow,
    ownerCardDeny,
};
pub use types::{
    AgentTokenRecord, AttachmentRecord, DocLockRecord, DocRevisionRecord, DocumentRecord,
    InviteRecord, KbProposalRecord, MemberRecord, SearchHit, SecretScanFlag, SpaceRecord,
    SurveyDeleteResult, SurveyIpExportMode, SurveyRecord, SurveyResponseRecord, SurveySummary,
    TodoRecord, WorkspaceExportSnapshot, WorkspaceManifest, WorkspaceMode, WorkspaceOverview,
    WorkspaceRole, WorkspaceSummary,
};
pub use vaultStore::{
    SaveRemoteWorkspaceInput, VaultWorkspaceRecord, WorkspaceVaultStore,
    normalizeAndValidateWorkerOrigin,
};

use coda_core::update::ModuleSpec;

/// 生成统一行级 Diff（用于文档冲突对比、历史版本快照与运维知识库提案审稿）。
pub fn computeUnifiedDiff(
    oldLabel: &str,
    newLabel: &str,
    oldText: &str,
    newText: &str,
) -> String {
    similar::TextDiff::from_lines(oldText, newText)
        .unified_diff()
        .context_radius(3)
        .header(oldLabel, newLabel)
        .to_string()
}

/// Coda for Work 前端模块包规格（与 `@coda/contracts/desktop` 的 `workbenchHostVersion = 8` 同步）。
pub const workbenchSpec: ModuleSpec<'static> = ModuleSpec {
    kind: "workbench",
    expectedHostVersion: 9,
    jsName: "workbench.js",
    cssName: "workbench.css",
};

/// 编译期内嵌的自定义 Cloudflare Worker 单文件 ESM 产物（由 `build.rs` 调用 `coda_bundler::bundleWorkerEsm` 生成）。
pub fn embeddedWorkerBundle() -> &'static str {
    include_str!(concat!(env!("OUT_DIR"), "/workspaceWorker.mjs"))
}

fn matchesPrefix(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// 判定请求路径是否属于 Coda for Work 专属后端接口。
/// 注意严格区分单数 `/api/workspace`（协作空间）与复数 `/api/workspaces/files/*`（通用工作区文件），
/// 仅对 `/api/workspaces/projects` 及其子路径按 Work 专属工程接口判定。
pub fn isWorkRoutePath(path: &str) -> bool {
    let normalized = path.strip_suffix('/').unwrap_or(path).to_ascii_lowercase();
    [
        "/api/workbench",
        "/api/workspace",
        "/api/workspaces/projects",
        "/api/nodes",
        "/api/ext",
        "/api/agents",
        "/api/teams",
        "/a2a",
    ]
    .into_iter()
    .any(|prefix| matchesPrefix(&normalized, prefix))
}
