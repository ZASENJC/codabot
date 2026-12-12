import type { WorkspaceDocumentSave, WorkspaceTodoChange } from "@coda/contracts/clientPolicy";
import { clientApi } from "@coda/contracts/clientApi";
import axios from "axios";
import type {
  CasConflictPayload,
  CfDeployResult as ContractCfDeployResult,
  CfPreflightResult as ContractCfPreflightResult,
  KbProposal as ContractKbProposal,
  KbProposalSourceKind,
  KbProposalStatus,
  NotionDuplicatePolicy,
  NotionImportRequest,
  NotionImportResult,
  NotionImportSelection,
  NotionImportSource,
  NotionImportTarget,
  NotionItemKind,
  NotionPreviewItem,
  NotionPreviewResponse,
  PublicShareConfig,
  RunbookMeta as ContractRunbookMeta,
  SecretScanFlag,
  SurveyFieldOption,
  SurveyFieldSchema,
  SurveyFieldStat,
  SurveyFieldType,
  SurveyResponseRecord as ContractSurveyResponseRecord,
  SurveySummaryReport,
  WorkspaceAgentScope,
  WorkspaceAgentToken,
  WorkspaceAttachment,
  WorkspaceAttachmentOwnerType,
  WorkspaceDocLock,
  WorkspaceDocRevision,
  WorkspaceDocType,
  WorkspaceDocument as ContractWorkspaceDocument,
  WorkspaceInvite,
  WorkspaceMember,
  WorkspaceMode,
  WorkspaceRole,
  WorkspaceSpace,
  WorkspaceSpaceKind,
  WorkspaceSummary as ContractWorkspaceSummary,
  WorkspaceTodo as ContractWorkspaceTodo,
  WorkspaceTodoPriority,
  WorkspaceTodoStatus,
  WorkspaceToolkitGrantCreate,
  WorkspaceToolkitGrantIssued,
  WorkspaceToolkitGrantsResponse,
} from "@coda/contracts/workspace";

export type {
  CasConflictPayload,
  KbProposalSourceKind,
  KbProposalStatus,
  NotionDuplicatePolicy,
  NotionImportRequest,
  NotionImportResult,
  NotionImportSelection,
  NotionImportSource,
  NotionImportTarget,
  NotionItemKind,
  NotionPreviewItem,
  NotionPreviewResponse,
  PublicShareConfig,
  RunbookMeta as ContractRunbookMeta,
  SecretScanFlag,
  SurveyFieldOption,
  SurveyFieldSchema,
  SurveyFieldStat,
  SurveyFieldType,
  SurveySummaryReport,
  WorkspaceAgentScope,
  WorkspaceAgentToken,
  WorkspaceAttachment,
  WorkspaceAttachmentOwnerType,
  WorkspaceDocLock,
  WorkspaceDocRevision,
  WorkspaceDocType,
  WorkspaceInvite,
  WorkspaceMember,
  WorkspaceMode,
  WorkspaceRole,
  WorkspaceSpace,
  WorkspaceSpaceKind,
  WorkspaceTodoPriority,
  WorkspaceTodoStatus,
};

export interface RunbookMeta extends ContractRunbookMeta {
  serviceName?: string;
}

export interface WorkspaceSummary extends ContractWorkspaceSummary {
  todoOpenCount?: number;
  docCount?: number;
  surveyCount?: number;
  createdAt?: number;
}

export interface WorkspaceDocument extends Omit<ContractWorkspaceDocument, "meta"> {
  meta?: RunbookMeta | null;
  createdAt?: number;
}

export interface KbProposal extends Omit<ContractKbProposal, "meta"> {
  meta?: RunbookMeta | null;
  publishedDocId?: string | null;
}

export interface WorkspaceTodo extends ContractWorkspaceTodo {
  assigneeName?: string | null;
  updatedBy?: string;
  createdAt?: number;
}

export interface WorkspaceSurvey {
  id: string;
  spaceId: string;
  title: string;
  introMd: string;
  introJson?: Record<string, unknown> | null;
  fields: SurveyFieldSchema[];
  publicSlug?: string | null;
  isOpen: boolean;
  startsAt?: number | null;
  endsAt?: number | null;
  limitPerIp?: number | null;
  privacyNotice?: string | null;
  allowAttachment: boolean;
  maxFileBytes?: number | null;
  turnstileSiteKey?: string | null;
  linkedReportDocId?: string | null;
  revision: number;
  responseCount?: number;
  createdAt?: number;
  updatedAt?: number;
}

export interface SurveyResponseRecord extends ContractSurveyResponseRecord {
  isInvalid?: boolean;
}

export interface SearchHit {
  kind: "doc" | "runbook" | "todo" | string;
  id: string;
  spaceId: string;
  docType?: string | null;
  title: string;
  snippet: string;
  revision: number;
  updatedAt: number;
}

export interface CfPreflightResult extends ContractCfPreflightResult {
  sessionId?: string;
  subdomain?: string | null;
  d1Available?: boolean;
}

export interface CfDeployResult extends Omit<ContractCfDeployResult, "workerUrl" | "accountId"> {
  workspaceName?: string;
  workerOrigin?: string;
  workerUrl?: string;
  accountId?: string;
  role?: WorkspaceRole;
}

export interface SurveySummaryData {
  surveyId: string;
  title: string;
  totalResponses: number;
  validResponses: number;
  fieldStats: SurveyFieldStat[];
  sampleAnswers?: unknown[];
  generatedAt?: number;
}

export interface CreateInviteResult {
  invite?: WorkspaceInvite;
  inviteCode?: string;
  code?: string;
  id?: string;
  role?: WorkspaceRole;
}

export interface CreateAgentTokenResult {
  agentToken?: WorkspaceAgentToken;
  token?: string;
  plainToken?: string;
  id?: string;
  name?: string;
  scopes?: WorkspaceAgentScope[];
}

export class CasConflictError<T = unknown> extends Error {
  readonly latest: T;
  readonly conflict = true;

  constructor(latest: T, message = "远端内容已更新，请处理版本冲突") {
    super(message);
    this.name = "CasConflictError";
    this.latest = latest;
  }
}

export function isCasConflictError<T = unknown>(err: unknown): err is CasConflictError<T> {
  return err instanceof CasConflictError;
}

export function formatWorkspaceError(err: unknown, fallback = "操作失败，请重试"): string {
  if (err instanceof CasConflictError) return err.message;
  if (axios.isAxiosError<{ message?: string; error?: string }>(err)) {
    return err.response?.data?.message || err.response?.data?.error || err.message || fallback;
  }
  return err instanceof Error ? err.message || fallback : fallback;
}

interface Envelope<T> {
  code?: number;
  data: T;
  message?: string;
}

const requestHeaders = { "x-coda-workspace": "1" };

async function unwrap<T>(call: Promise<{ data: Envelope<T> }>): Promise<T> {
  try {
    const res = await call;
    const body = res.data;
    if (body && typeof body === "object" && "code" in body && typeof body.code === "number" && body.code >= 400) {
      throw new Error(body.message || `请求失败（${body.code}）`);
    }
    return body.data;
  } catch (err) {
    if (axios.isAxiosError<{ code?: number; message?: string; data?: { conflict?: boolean; latest?: unknown } }>(err) && err.response?.status === 409) {
      const payload = err.response.data?.data;
      const latest = payload && typeof payload === "object" && "latest" in payload ? payload.latest : payload;
      if (latest !== undefined && latest !== null) {
        throw new CasConflictError(latest, err.response.data?.message || "远端已有更新版本（409 冲突）");
      }
    }
    throw err;
  }
}

// 空间注册与连接
export function listWorkspaces(): Promise<{ workspaces: WorkspaceSummary[] }> {
  return unwrap(axios.get(clientApi.workspaceList.path, { headers: requestHeaders }));
}

export function createLocalWorkspace(input: { directory: string; name: string }): Promise<{ workspace: WorkspaceSummary }> {
  return unwrap(axios.post("/api/workspace/createLocal", input, { headers: requestHeaders }));
}

export function openLocalWorkspace(input: { directory: string }): Promise<{ workspace: WorkspaceSummary }> {
  return unwrap(axios.post("/api/workspace/openLocal", input, { headers: requestHeaders }));
}

export function connectOnlineWorkspace(input: {
  workerOrigin: string;
  mode: "invite" | "token" | "bootstrap";
  inviteCode?: string;
  displayName?: string;
  memberToken?: string;
  adminSecret?: string;
  workspaceName?: string;
  rotateOwnerToken?: boolean;
}): Promise<{ workspace: WorkspaceSummary }> {
  return unwrap(axios.post("/api/workspace/connectOnline", input, { headers: requestHeaders }));
}

export function switchWorkspaceOrigin(input: { workspaceId: string; newWorkerOrigin: string }): Promise<{ workspace: WorkspaceSummary }> {
  return unwrap(axios.post("/api/workspace/switchOrigin", input, { headers: requestHeaders }));
}

export function removeWorkspace(input: { workspaceId: string }): Promise<{ removed: boolean }> {
  return unwrap(axios.post("/api/workspace/remove", input, { headers: requestHeaders }));
}

// Cloudflare 预检与一键部署
export function cfPreflight(input: { cfApiToken: string; accountId?: string }): Promise<CfPreflightResult> {
  return unwrap(axios.post("/api/workspace/cf/preflight", input, { headers: requestHeaders }));
}

export function cfDeploy(input: {
  sessionId: string;
  workspaceName: string;
  workerName: string;
  enableR2: boolean;
  ownerDisplayName?: string;
}): Promise<CfDeployResult> {
  return unwrap(axios.post("/api/workspace/cf/deploy", input, { headers: requestHeaders }));
}

export function cfAbort(input: { sessionId: string }): Promise<{ aborted: boolean }> {
  return unwrap(axios.post("/api/workspace/cf/abort", input, { headers: requestHeaders }));
}

// 空间概览与分区
export function getWorkspaceOverview(input: { workspaceId: string }): Promise<{
  workspace: WorkspaceSummary;
  spaces: WorkspaceSpace[];
  offlineReadOnly: boolean;
}> {
  return unwrap(axios.post(clientApi.workspaceOverview.path, input, { headers: requestHeaders }));
}

export function listSpaces(input: { workspaceId: string }): Promise<{ spaces: WorkspaceSpace[] }> {
  return unwrap(axios.post("/api/workspace/spaces/list", input, { headers: requestHeaders }));
}

export function upsertSpace(input: {
  workspaceId: string;
  id?: string;
  name: string;
  kind: WorkspaceSpaceKind;
  description?: string;
  sortOrder?: number;
}): Promise<{ space: WorkspaceSpace }> {
  return unwrap(axios.post("/api/workspace/spaces/upsert", input, { headers: requestHeaders }));
}

// 在线文档、软锁、CAS 版本锁与分享
export function listDocs(input: { workspaceId: string; spaceId?: string; docType?: WorkspaceDocType }): Promise<{ docs: WorkspaceDocument[] }> {
  return unwrap(axios.post(clientApi.workspaceDocsList.path, input, { headers: requestHeaders }));
}

export function getDoc(input: { workspaceId: string; docId: string }): Promise<{ doc: WorkspaceDocument }> {
  return unwrap(axios.post(clientApi.workspaceDocsGet.path, input, { headers: requestHeaders }));
}

export function createDoc(input: {
  workspaceId: string;
  spaceId: string;
  parentId?: string | null;
  docType?: WorkspaceDocType;
  title: string;
  contentMd?: string;
  contentJson?: Record<string, unknown> | null;
  meta?: RunbookMeta;
  changeSummary?: string;
}): Promise<{ doc: WorkspaceDocument }> {
  return unwrap(axios.post(clientApi.workspaceDocsCreate.path, input, { headers: requestHeaders }));
}

export function saveDoc(input: WorkspaceDocumentSave & {
  title?: string;
  contentJson?: Record<string, unknown> | null;
  meta?: RunbookMeta;
  parentId?: string | null;
  changeSummary?: string;
}): Promise<{ doc: WorkspaceDocument }> {
  return unwrap(axios.post(clientApi.workspaceDocsSave.path, input, { headers: requestHeaders }));
}

export function deleteDoc(input: { workspaceId: string; docId: string; expectedRevision: number }): Promise<{ deleted: boolean }> {
  return unwrap(axios.post("/api/workspace/docs/delete", input, { headers: requestHeaders }));
}

export function lockDoc(input: { workspaceId: string; docId: string; force?: boolean; acquiredAt?: number }): Promise<{ lock: WorkspaceDocLock }> {
  return unwrap(axios.post(clientApi.workspaceDocsLock.path, input, { headers: requestHeaders }));
}

export function unlockDoc(input: { workspaceId: string; docId: string; acquiredAt: number }): Promise<{ unlocked: boolean }> {
  return unwrap(axios.post(clientApi.workspaceDocsUnlock.path, input, { headers: requestHeaders }));
}

export function listDocRevisions(input: { workspaceId: string; docId: string }): Promise<{ revisions: WorkspaceDocRevision[] }> {
  return unwrap(axios.post("/api/workspace/docs/revisions", input, { headers: requestHeaders }));
}

export function restoreDocRevision(input: {
  workspaceId: string;
  docId: string;
  revisionId: string;
  expectedRevision: number;
}): Promise<{ doc: WorkspaceDocument }> {
  return unwrap(axios.post("/api/workspace/docs/restore", input, { headers: requestHeaders }));
}

export function shareDoc(input: {
  workspaceId: string;
  docId: string;
  enabled: boolean;
  publicSlug?: string;
  password?: string;
  clearPassword?: boolean;
  expiresAt?: number | null;
  noindex?: boolean;
}): Promise<{ doc: WorkspaceDocument }> {
  return unwrap(axios.post("/api/workspace/docs/share", input, { headers: requestHeaders }));
}

export function verifyDoc(input: { workspaceId: string; docId: string }): Promise<{ doc: WorkspaceDocument }> {
  return unwrap(axios.post("/api/workspace/docs/verify", input, { headers: requestHeaders }));
}

// 全文检索与运维审稿箱
export function searchWorkspace(input: {
  workspaceId: string;
  q: string;
  spaceId?: string;
  docType?: WorkspaceDocType;
  limit?: number;
}): Promise<{ hits: SearchHit[] }> {
  return unwrap(axios.post("/api/workspace/search", input, { headers: requestHeaders }));
}

export function kbSearch(input: {
  workspaceId: string;
  q?: string;
  serviceName?: string;
  environment?: string;
  tag?: string;
  limit?: number;
}): Promise<{ runbooks: WorkspaceDocument[] }> {
  return unwrap(axios.post(clientApi.workspaceKbSearch.path, input, { headers: requestHeaders }));
}

export function kbListProposals(input: {
  workspaceId: string;
  spaceId?: string;
  status?: KbProposalStatus;
}): Promise<{ proposals: KbProposal[] }> {
  return unwrap(axios.post("/api/workspace/kb/proposals", input, { headers: requestHeaders }));
}

export function kbPropose(input: {
  workspaceId: string;
  spaceId?: string;
  targetDocId?: string | null;
  baseRevision?: number | null;
  proposedTitle: string;
  proposedMd: string;
  meta?: RunbookMeta;
  sourceKind?: KbProposalSourceKind;
  sourceDetail?: string;
}): Promise<{ proposal: KbProposal }> {
  return unwrap(axios.post(clientApi.workspaceKbPropose.path, input, { headers: requestHeaders }));
}

export function kbReview(input: {
  workspaceId: string;
  proposalId: string;
  action: "approve" | "reject";
  editedTitle?: string;
  editedMd?: string;
  editedMeta?: RunbookMeta;
  reviewNote?: string;
  confirmHighRiskSecrets?: boolean;
  overrideTargetRevision?: boolean;
}): Promise<{ proposal: KbProposal; doc?: WorkspaceDocument; document?: WorkspaceDocument }> {
  return unwrap(axios.post("/api/workspace/kb/review", input, { headers: requestHeaders }));
}

// TODO 便签
export function listTodos(input: {
  workspaceId: string;
  spaceId?: string;
  status?: WorkspaceTodoStatus;
  assigneeId?: string;
  tag?: string;
}): Promise<{ todos: WorkspaceTodo[] }> {
  return unwrap(axios.post(clientApi.workspaceTodosList.path, input, { headers: requestHeaders }));
}

export function upsertTodo(input: WorkspaceTodoChange & {
  spaceId: string;
  title: string;
  bodyMd?: string;
  status?: WorkspaceTodoStatus;
  priority?: WorkspaceTodoPriority;
  assigneeId?: string | null;
  assigneeName?: string | null;
  tags?: string[];
  dueAt?: number | null;
  linkedDocId?: string | null;
  sortOrder?: number;
}): Promise<{ todo: WorkspaceTodo }> {
  return unwrap(axios.post(clientApi.workspaceTodosUpsert.path, input, { headers: requestHeaders }));
}

export function deleteTodo(input: { workspaceId: string; todoId: string; expectedRevision?: number }): Promise<{ deleted: boolean }> {
  return unwrap(axios.post("/api/workspace/todos/delete", input, { headers: requestHeaders }));
}

// 用户调研
export function listSurveys(input: { workspaceId: string; spaceId?: string }): Promise<{ surveys: WorkspaceSurvey[] }> {
  return unwrap(axios.post(clientApi.workspaceSurveysList.path, input, { headers: requestHeaders }));
}

export function getSurvey(input: { workspaceId: string; surveyId: string }): Promise<{ survey: WorkspaceSurvey }> {
  return unwrap(axios.post("/api/workspace/surveys/get", input, { headers: requestHeaders }));
}

export function upsertSurvey(input: {
  workspaceId: string;
  id?: string;
  spaceId: string;
  title: string;
  introMd?: string;
  introJson?: Record<string, unknown> | null;
  fields: SurveyFieldSchema[];
  publicSlug?: string | null;
  isOpen?: boolean;
  startsAt?: number | null;
  endsAt?: number | null;
  limitPerIp?: number | null;
  privacyNotice?: string | null;
  allowAttachment?: boolean;
  maxFileBytes?: number | null;
  turnstileSiteKey?: string | null;
  linkedReportDocId?: string | null;
  expectedRevision?: number;
}): Promise<{ survey: WorkspaceSurvey }> {
  return unwrap(axios.post("/api/workspace/surveys/upsert", input, { headers: requestHeaders }));
}

/** 删除调研：连同全部回复样本与受访者附件永久删除；在线空间只允许 owner / admin。 */
export function deleteSurvey(input: {
  workspaceId: string;
  surveyId: string;
  expectedRevision?: number;
}): Promise<{ deleted: boolean; responsesDeleted: number; attachmentsDeleted: number }> {
  return unwrap(axios.post("/api/workspace/surveys/delete", input, { headers: requestHeaders }));
}

export function listSurveyResponses(input: {
  workspaceId: string;
  surveyId: string;
  limit?: number;
  offset?: number;
}): Promise<{ responses: SurveyResponseRecord[] }> {
  return unwrap(axios.post(clientApi.workspaceSurveysResponses.path, input, { headers: requestHeaders }));
}

export function setSurveyResponseValidity(input: {
  workspaceId: string;
  surveyId: string;
  responseId: string;
  isInvalid: boolean;
}): Promise<{ updated: boolean }> {
  return unwrap(axios.post("/api/workspace/surveys/validity", input, { headers: requestHeaders }));
}

export function getSurveySummary(input: { workspaceId: string; surveyId: string }): Promise<{ summary: SurveySummaryData | Record<string, unknown> }> {
  return unwrap(axios.post(clientApi.workspaceSurveysSummary.path, input, { headers: requestHeaders }));
}

export function importSurveyCsv(input: { workspaceId: string; surveyId: string; csvText: string }): Promise<{ importedCount: number }> {
  return unwrap(axios.post("/api/workspace/surveys/importCsv", input, { headers: requestHeaders }));
}

export function exportSurveyCsv(input: { workspaceId: string; surveyId: string; ipMode: "raw" | "hash" | "none" }): Promise<{ csv: string; fileName: string }> {
  return unwrap(axios.post("/api/workspace/surveys/exportCsv", input, { headers: requestHeaders }));
}

// 成员、邀请码、Agent Token、附件、归档与缓存
export function listMembers(input: { workspaceId: string }): Promise<{ members: WorkspaceMember[] }> {
  return unwrap(axios.post("/api/workspace/members/list", input, { headers: requestHeaders }));
}

export function updateMember(input: {
  workspaceId: string;
  memberId: string;
  role?: WorkspaceRole;
  status?: "active" | "revoked";
  displayName?: string;
}): Promise<{ member: WorkspaceMember }> {
  return unwrap(
    axios.post(
      "/api/workspace/members/update",
      {
        workspaceId: input.workspaceId,
        id: input.memberId,
        memberId: input.memberId,
        role: input.role,
        status: input.status,
        displayName: input.displayName,
      },
      { headers: requestHeaders },
    ),
  );
}

export function listInvites(input: { workspaceId: string }): Promise<{ invites: WorkspaceInvite[] }> {
  return unwrap(axios.post("/api/workspace/invites/list", input, { headers: requestHeaders }));
}

export function createInvite(input: {
  workspaceId: string;
  role: WorkspaceRole;
  maxUses?: number;
  expiresHours?: number;
}): Promise<CreateInviteResult> {
  return unwrap(
    axios.post(
      "/api/workspace/invites/create",
      {
        workspaceId: input.workspaceId,
        role: input.role,
        maxUses: input.maxUses,
        expiresInHours: input.expiresHours,
        expiresHours: input.expiresHours,
      },
      { headers: requestHeaders },
    ),
  );
}

export function revokeInvite(input: { workspaceId: string; inviteId: string }): Promise<{ revoked: boolean }> {
  return unwrap(
    axios.post(
      "/api/workspace/invites/revoke",
      {
        workspaceId: input.workspaceId,
        id: input.inviteId,
        inviteId: input.inviteId,
      },
      { headers: requestHeaders },
    ),
  );
}

export async function listAgentTokens(input: { workspaceId: string }): Promise<{ tokens: WorkspaceAgentToken[] }> {
  const raw = await unwrap<{ agentTokens?: WorkspaceAgentToken[]; tokens?: WorkspaceAgentToken[] }>(
    axios.post("/api/workspace/agentTokens/list", input, { headers: requestHeaders }),
  );
  return { tokens: raw.agentTokens ?? raw.tokens ?? [] };
}

export function createAgentToken(input: {
  workspaceId: string;
  name: string;
  scopes: WorkspaceAgentScope[];
}): Promise<CreateAgentTokenResult> {
  return unwrap(axios.post("/api/workspace/agentTokens/create", input, { headers: requestHeaders }));
}

export function revokeAgentToken(input: { workspaceId: string; tokenId: string }): Promise<{ revoked: boolean }> {
  return unwrap(
    axios.post(
      "/api/workspace/agentTokens/revoke",
      {
        workspaceId: input.workspaceId,
        id: input.tokenId,
        tokenId: input.tokenId,
      },
      { headers: requestHeaders },
    ),
  );
}

export function uploadAttachment(input: {
  workspaceId: string;
  spaceId?: string;
  ownerType: WorkspaceAttachmentOwnerType;
  ownerId: string;
  fileName: string;
  mime: string;
  dataBase64: string;
}): Promise<{ attachment: WorkspaceAttachment }> {
  return unwrap(axios.post("/api/workspace/attachments/upload", input, { headers: requestHeaders }));
}

export function attachmentReadUrl(workspaceId: string, attachmentId: string): string {
  return `/api/workspace/attachments/read?workspaceId=${encodeURIComponent(workspaceId)}&attachmentId=${encodeURIComponent(attachmentId)}`;
}

export function exportArchive(input: { workspaceId: string }): Promise<{ zipBase64: string; fileName: string }> {
  return unwrap(axios.post("/api/workspace/archive/export", input, { headers: requestHeaders }));
}

export function importArchive(input: {
  workspaceId?: string;
  directory?: string;
  name?: string;
  zipBase64: string;
}): Promise<{ workspace?: WorkspaceSummary; imported?: boolean }> {
  return unwrap(
    axios.post(
      "/api/workspace/archive/import",
      {
        targetWorkspaceId: input.workspaceId,
        workspaceId: input.workspaceId,
        createLocalDir: input.directory,
        directory: input.directory,
        createLocalName: input.name,
        name: input.name,
        zipBase64: input.zipBase64,
      },
      { headers: requestHeaders },
    ),
  );
}

export function syncOfflineCache(input: { workspaceId: string }): Promise<{ workspace: WorkspaceSummary }> {
  return unwrap(axios.post("/api/workspace/cache/sync", input, { headers: requestHeaders }));
}

// ---- 从 Notion 导入（API 直连 + Markdown & CSV ZIP 双轨，作为 Coda for Work 内置插件按开关启停）----

export async function getNotionImportPluginEnabled(): Promise<boolean> {
  try {
    const { data } = await axios.get<{
      code?: number;
      data?: { tools?: Array<{ name?: string; enabled?: boolean; installed?: boolean }> };
    }>("/api/tools/get", {
      headers: { ...requestHeaders, "Cache-Control": "no-cache" },
    });
    if (data?.code !== 200 || !Array.isArray(data.data?.tools)) return false;
    const entry = data.data.tools.find(item => item?.name === "notionImport");
    return Boolean(entry && entry.installed !== false && entry.enabled !== false);
  } catch {
    return false;
  }
}

export function connectNotionApi(input: { token: string }): Promise<NotionPreviewResponse> {
  return unwrap(axios.post("/api/workspace/notion/api/connect", input, { headers: requestHeaders }));
}

export function inspectNotionZip(input: {
  fileName: string;
  zipBase64: string;
}): Promise<NotionPreviewResponse> {
  return unwrap(axios.post("/api/workspace/notion/zip/inspect", input, { headers: requestHeaders }));
}

export function runNotionImport(input: NotionImportRequest): Promise<{
  result: NotionImportResult;
  workspace: WorkspaceSummary;
  spaces: WorkspaceSpace[];
}> {
  return unwrap(axios.post("/api/workspace/notion/import", input, { headers: requestHeaders }));
}

export function abortNotionImport(input: { sessionId: string }): Promise<{ aborted: boolean }> {
  return unwrap(axios.post("/api/workspace/notion/abort", input, { headers: requestHeaders }));
}

export function normalizeSurveySummary(raw: SurveySummaryData | Record<string, unknown>): SurveySummaryData {
  const rec = raw as Record<string, unknown>;
  const nestedSurvey = rec.survey && typeof rec.survey === "object" ? (rec.survey as Record<string, unknown>) : undefined;
  return {
    surveyId: String(rec.surveyId ?? nestedSurvey?.id ?? ""),
    title: String(rec.title ?? nestedSurvey?.title ?? "调研统计"),
    totalResponses: Number(rec.totalResponses ?? 0),
    validResponses: Number(rec.validResponses ?? rec.totalResponses ?? 0),
    fieldStats: Array.isArray(rec.fieldStats) ? (rec.fieldStats as SurveyFieldStat[]) : [],
    sampleAnswers: Array.isArray(rec.sampleAnswers) ? rec.sampleAnswers : undefined,
    generatedAt: typeof rec.generatedAt === "number" ? rec.generatedAt : Date.now(),
  };
}

export async function fileToBase64(file: Blob): Promise<string> {
  const buffer = await file.arrayBuffer();
  const bytes = new Uint8Array(buffer);
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

export function base64ToBlob(base64: string, mime = "application/zip"): Blob {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return new Blob([bytes], { type: mime });
}

// ---- 协作空间工具包：外部 Agent 授权（设计 workWorkspaceToolkitDesign §5，只在本机桌面可用）----

export async function listToolkitGrants(): Promise<WorkspaceToolkitGrantsResponse> {
  return unwrap<WorkspaceToolkitGrantsResponse>(axios.post("/api/workspace/toolkit/grants/list", {}, { headers: requestHeaders }));
}

export async function createToolkitGrant(input: WorkspaceToolkitGrantCreate): Promise<WorkspaceToolkitGrantIssued> {
  return unwrap<WorkspaceToolkitGrantIssued>(axios.post("/api/workspace/toolkit/grants/create", input, { headers: requestHeaders }));
}

export async function revokeToolkitGrant(grantId: string): Promise<void> {
  await unwrap<unknown>(axios.post("/api/workspace/toolkit/grants/revoke", { grantId }, { headers: requestHeaders }));
}

/** 本机文件夹选择器（授权的本机目录）；非本机客户端返回 `null`。 */
export async function selectToolkitDirectory(): Promise<string | null> {
  const raw = await unwrap<{ native: boolean; directory: string | null }>(
    axios.post("/api/workspaces/selectDirectory", null, { headers: requestHeaders }),
  );
  return raw.native ? raw.directory : null;
}

// ---- 协作文档 Word（.docx）原生导入导出（复用桌面宿主 /api/docs/export）----

export interface ImportedDocxAsset {
  assetId: string;
  fileName: string;
  mimeType: string;
  dataBase64: string;
}

function desktopDocHeaders(): Record<string, string> {
  return {
    ...requestHeaders,
    ...(typeof window !== "undefined" && new URLSearchParams(window.location.search).get("desktop") === "1"
      ? { "x-coda-desktop": "1" }
      : {}),
  };
}

export async function importDocxAsMarkdown(docxBase64: string): Promise<{
  markdown: string;
  assets: ImportedDocxAsset[];
  blockCount: number;
  roundtripBlockers: string[];
}> {
  return unwrap(
    axios.post(
      "/api/docs/export",
      { format: "markdownWithAssets", docxBase64 },
      { headers: desktopDocHeaders() },
    ),
  );
}

export async function exportMarkdownAsDocx(input: { title: string; markdown: string }): Promise<Blob> {
  const res = await axios.post<Blob>(
    "/api/docs/export",
    { format: "docx", title: input.title, markdown: input.markdown },
    { headers: desktopDocHeaders(), responseType: "blob" },
  );
  return res.data;
}

export async function exportMarkdownAsPdf(input: { title: string; markdown: string }): Promise<Blob> {
  const res = await axios.post<Blob>(
    "/api/docs/export",
    { format: "pdf", title: input.title, markdown: input.markdown },
    { headers: desktopDocHeaders(), responseType: "blob" },
  );
  return res.data;
}

export async function exportMarkdownAsPptx(input: { title: string; markdown: string; theme?: string }): Promise<Blob> {
  const res = await axios.post<Blob>(
    "/api/docs/export",
    { format: "pptx", title: input.title, markdown: input.markdown, theme: input.theme },
    { headers: desktopDocHeaders(), responseType: "blob" },
  );
  return res.data;
}

// ---- 协作空间调研 Excel（.xlsx）导入导出（复用桌面宿主 /api/docs/export）----

export interface SurveyFieldExportSpec {
  id: string;
  label: string;
  fieldType: string;
  options?: string[];
}

export interface SurveyXlsxExportSpec {
  title: string;
  includeIpColumn: boolean;
  fields: SurveyFieldExportSpec[];
  rows: Array<Array<string | number | boolean | null>>;
}

export async function exportSurveyAsXlsx(spec: SurveyXlsxExportSpec): Promise<Blob> {
  const res = await axios.post<Blob>(
    "/api/docs/export",
    { format: "surveyXlsx", ...spec },
    { headers: desktopDocHeaders(), responseType: "blob" },
  );
  return res.data;
}

export async function importSurveyXlsx(input: {
  xlsxBase64: string;
  fileName?: string;
}): Promise<{
  sheetName: string;
  headers: string[];
  rows: string[][];
  totalRows: number;
}> {
  return unwrap(
    axios.post(
      "/api/docs/export",
      { format: "surveyXlsxImport", xlsxBase64: input.xlsxBase64, fileName: input.fileName },
      { headers: desktopDocHeaders() },
    ),
  );
}
