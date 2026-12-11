// Coda for Work 协作空间（Workspace）前后端、Worker 与 @coda/workbench 共享类型契约。

export type WorkspaceMode = "local" | "online";
export type WorkspaceRole = "owner" | "admin" | "editor" | "viewer";
export type WorkspaceSpaceKind = "general" | "docs" | "opsKb" | "research";
export type WorkspaceDocType = "doc" | "runbook" | "report";
export type KbProposalSourceKind = "codaBot" | "localMcp" | "remoteMcp" | "manual";
export type KbProposalStatus = "pending" | "approved" | "rejected";
export type WorkspaceTodoStatus = "todo" | "doing" | "done" | "archived";
export type WorkspaceTodoPriority = "low" | "medium" | "high" | "urgent";
export type WorkspaceAttachmentOwnerType = "doc" | "todo" | "surveyResponse";

export const workspaceAgentScopes = [
  "kb:read",
  "kb:propose",
  "doc:read",
  "doc:draft",
  "todo:write",
  "survey:summary",
  "survey:read",
] as const;
export type WorkspaceAgentScope = (typeof workspaceAgentScopes)[number];

export interface WorkspaceSummary {
  workspaceId: string;
  name: string;
  mode: WorkspaceMode;
  localDirectory?: string;
  workerOrigin?: string;
  role: WorkspaceRole;
  r2Enabled: boolean;
  offlineCacheReady: boolean;
  offlineReadOnly?: boolean;
  pendingKbCount: number;
  updatedAt: number;
}

export interface WorkspaceSpace {
  id: string;
  name: string;
  kind: WorkspaceSpaceKind;
  description?: string | null;
  sortOrder: number;
  createdAt: number;
}

export interface RunbookMeta {
  service?: string;
  environment?: string;
  severity?: string;
  category?: string;
  maintainer?: string;
  tags?: string[];
  lastVerifiedAt?: number | null;
  sourceKind?: KbProposalSourceKind;
  sourceDetail?: string;
}

export interface PublicShareConfig {
  enabled: boolean;
  passwordProtected?: boolean;
  expiresAt?: number | null;
  noindex?: boolean;
  updatedAt?: number;
}

export interface WorkspaceDocLock {
  docId: string;
  holderId: string;
  holderName: string;
  acquiredAt: number;
  expiresAt: number;
}

export interface WorkspaceDocSummary {
  id: string;
  spaceId: string;
  parentId: string | null;
  docType: WorkspaceDocType;
  title: string;
  revision: number;
  meta?: RunbookMeta | null;
  publicSlug?: string | null;
  publicConfig?: PublicShareConfig | null;
  updatedBy: string;
  updatedAt: number;
  deletedAt?: number | null;
}

export interface WorkspaceDocument extends WorkspaceDocSummary {
  contentMd: string;
  contentJson?: Record<string, unknown> | null;
  lock?: WorkspaceDocLock | null;
}

export interface WorkspaceDocRevision {
  id: string;
  docId: string;
  revision: number;
  title: string;
  contentMd: string;
  changeSummary?: string | null;
  authorId: string;
  authorName?: string;
  createdAt: number;
}

export interface CasConflictPayload<T> {
  conflict: true;
  latest: T;
}

export interface SecretScanFlag {
  line: number;
  rule: string;
  severity: "high" | "medium";
  snippet: string;
}

export interface KbProposal {
  id: string;
  spaceId: string;
  targetDocId: string | null;
  baseRevision: number | null;
  proposedTitle: string;
  proposedMd: string;
  meta?: RunbookMeta | null;
  sourceKind: KbProposalSourceKind;
  sourceDetail?: string | null;
  secretScanFlags: SecretScanFlag[];
  status: KbProposalStatus;
  submittedBy: string;
  reviewedBy?: string | null;
  reviewNote?: string | null;
  createdAt: number;
  reviewedAt?: number | null;
}

export interface WorkspaceTodo {
  id: string;
  spaceId: string;
  title: string;
  bodyMd: string;
  status: WorkspaceTodoStatus;
  priority: WorkspaceTodoPriority;
  assigneeId?: string | null;
  tags: string[];
  dueAt?: number | null;
  linkedDocId?: string | null;
  revision: number;
  sortOrder: number;
  updatedAt: number;
}

export type SurveyFieldType =
  | "singleText"
  | "multiText"
  | "singleSelect"
  | "multiSelect"
  | "rating"
  | "number"
  | "date"
  | "contact"
  | "attachment";

export interface SurveyFieldOption {
  label: string;
  value: string;
}

export interface SurveyFieldSchema {
  id: string;
  type: SurveyFieldType;
  label: string;
  description?: string;
  required?: boolean;
  placeholder?: string;
  options?: SurveyFieldOption[];
  min?: number;
  max?: number;
  contactKind?: "email" | "phone" | "any";
  maxFileBytes?: number;
  acceptedMimes?: string[];
}

export interface WorkspaceSurvey {
  id: string;
  spaceId: string;
  title: string;
  introMd: string;
  fields: SurveyFieldSchema[];
  publicSlug?: string | null;
  isOpen: boolean;
  startsAt?: number | null;
  endsAt?: number | null;
  limitPerIp?: number | null;
  privacyNotice?: string | null;
  allowAttachment: boolean;
  maxFileBytes?: number | null;
  linkedReportDocId?: string | null;
  revision: number;
  responseCount?: number;
  updatedAt?: number;
}

export type SurveyAnswerValue = string | number | string[] | null;

export interface SurveyResponseRecord {
  id: string;
  surveyId: string;
  answers: Record<string, SurveyAnswerValue>;
  submitterIp?: string | null;
  submitterIpHash?: string | null;
  submitterCountry?: string | null;
  userAgent?: string | null;
  flaggedInvalid?: boolean;
  submittedAt: number;
}

export interface SurveyFieldStat {
  fieldId: string;
  label: string;
  type: SurveyFieldType;
  answeredCount: number;
  distribution?: Record<string, number>;
  average?: number;
  sampleTexts?: string[];
}

export interface SurveySummaryReport {
  surveyId: string;
  title: string;
  totalResponses: number;
  validResponses: number;
  fieldStats: SurveyFieldStat[];
  generatedAt: number;
}

export interface WorkspaceMember {
  id: string;
  displayName: string;
  role: WorkspaceRole;
  status: "active" | "revoked";
  createdAt: number;
  lastActiveAt?: number | null;
}

export interface WorkspaceInvite {
  id: string;
  role: WorkspaceRole;
  createdBy: string;
  expiresAt?: number | null;
  maxUses?: number | null;
  usedCount: number;
  revokedAt?: number | null;
  createdAt: number;
}

export interface WorkspaceAgentToken {
  id: string;
  name: string;
  scopes: WorkspaceAgentScope[];
  createdBy: string;
  createdAt: number;
  lastUsedAt?: number | null;
  revokedAt?: number | null;
}

export interface WorkspaceAttachment {
  id: string;
  ownerType: WorkspaceAttachmentOwnerType;
  ownerId: string;
  fileName: string;
  mime: string;
  sizeBytes: number;
  sha256?: string | null;
  storageKey: string;
  createdBy: string;
  createdAt: number;
}

export interface CfPreflightResult {
  ok: boolean;
  accountId?: string;
  accountName?: string;
  accounts?: { id: string; name: string }[];
  subdomainReady: boolean;
  workersSubdomain?: string | null;
  r2Available: boolean;
  missingPermissions?: string[];
  errorCode?: string;
  message?: string;
}

export interface CfDeployInput {
  workspaceName: string;
  accountId?: string;
  workerName?: string;
  enableR2: boolean;
  enablePublicSurvey?: boolean;
}

export interface CfDeployResult {
  ok: boolean;
  workspaceId: string;
  workerUrl: string;
  workerName: string;
  accountId: string;
  r2Enabled: boolean;
  d1DatabaseId: string;
  r2BucketName?: string | null;
  errorCode?: string;
  message?: string;
}

// ---- 协作空间工具包对外开放（设计 workWorkspaceToolkitDesign §4–§5）----

/** 对外授权可勾选的工具子集（与 `crates/codaWork/src/toolCatalog.rs` 的 `WorkspaceToolSubset::grantable` 一致）。 */
export const workspaceToolSubsets = ["read", "docs", "kb", "todo", "survey", "files"] as const;
export type WorkspaceToolSubset = (typeof workspaceToolSubsets)[number];
export type WorkspaceToolRisk = "read" | "write" | "guarded" | "ownerCard" | "localOwner";

/** 外部来源发起、只在 Coda 桌面弹出的主人授权卡。 */
export interface WorkspaceToolkitApproval {
  approvalId: string;
  source: string;
  toolName: string;
  title: string;
  question: string;
  options: string[];
  toolArgs: unknown;
  createdAt: number;
}

export type WorkspaceToolkitEvent =
  | { type: "snapshot"; approvals: WorkspaceToolkitApproval[] }
  | { type: "approval"; approval: WorkspaceToolkitApproval }
  | { type: "approvalResolved"; approvalId: string };

export interface WorkspaceToolkitGrant {
  grantId: string;
  kind: "acp" | "client";
  name: string;
  subsets: (WorkspaceToolSubset | "localOwner")[];
  workspaces?: string[];
  localRoot?: string;
  createdAt: number;
  lastUsedAt?: number;
}

export interface WorkspaceToolkitConnection {
  url: string | null;
  command: string | null;
  args: string[];
  tokenEnv: string;
}

export interface WorkspaceToolkitCatalog {
  tools: { name: string; risk: WorkspaceToolRisk; subset: WorkspaceToolSubset | "localOwner"; routes: string[] }[];
  humanOnly: { method: string; path: string; reason: string }[];
}

export interface WorkspaceToolkitGrantsResponse {
  grants: WorkspaceToolkitGrant[];
  catalog: WorkspaceToolkitCatalog;
  connection: WorkspaceToolkitConnection;
}

export interface WorkspaceToolkitGrantCreate {
  name: string;
  subsets: WorkspaceToolSubset[];
  /** 空间范围；省略或 `null` 为全部空间。 */
  workspaces?: string[] | null;
  /** 本机目录（附件上传与 CSV 导入读文件的范围）；勾选 `files` 时必填。 */
  directory?: string | null;
  acceptRisk: boolean;
}

export interface WorkspaceToolkitGrantIssued {
  grant: WorkspaceToolkitGrant;
  /** 令牌明文只出现这一次。 */
  token: string;
  connection: WorkspaceToolkitConnection;
}

// ---- 从 Notion 导入（API 直连 + Markdown & CSV ZIP 双轨，仅限本机桌面真人操作）----

export type NotionImportSource = "api" | "zip";
export type NotionItemKind = "page" | "database";
export type NotionImportTarget = "doc" | "runbook" | "todo" | "skip";
export type NotionDuplicatePolicy = "skipExisting" | "updateExisting" | "createNew";

export interface NotionPreviewItem {
  id: string;
  notionId?: string;
  parentId?: string;
  kind: NotionItemKind;
  title: string;
  path: string;
  suggestedTarget: NotionImportTarget;
  childCount: number;
  rowCount: number;
  columns: string[];
  lastEditedAt?: string;
}

export interface NotionPreviewResponse {
  sessionId: string;
  source: NotionImportSource;
  sourceLabel: string;
  workspaceName?: string;
  items: NotionPreviewItem[];
  attachmentCount: number;
  truncated: boolean;
  warnings: string[];
}

export interface NotionImportSelection {
  id: string;
  target: NotionImportTarget;
}

export interface NotionImportRequest {
  workspaceId: string;
  sessionId: string;
  spaceId?: string;
  newSpaceName?: string;
  newSpaceKind?: WorkspaceSpaceKind;
  selections: NotionImportSelection[];
  importAttachments?: boolean;
  duplicatePolicy?: NotionDuplicatePolicy;
}

export interface NotionImportResult {
  spaceId: string;
  spaceName: string;
  docsCreated: number;
  docsUpdated: number;
  docsSkipped: number;
  runbooksCreated: number;
  runbooksUpdated: number;
  todosCreated: number;
  todosUpdated: number;
  todosSkipped: number;
  attachmentsUploaded: number;
  warnings: string[];
  firstDocId?: string;
}
