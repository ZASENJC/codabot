// 共享领域操作（文档读写、全文检索、知识库提案与扫描、TODO CAS、调研聚合统计），
// 供 /api/v1/* 与远端 /mcp 共同复用，确保业务规则与安全边界完全一致。

import { newId } from "./crypto";
import { buildFtsMatchQuery, documentFtsStatements } from "./fts";
import { ApiError, safeJsonParse, safeJsonStringify } from "./http";
import { scanSecrets, type SecretScanFlag } from "./secretScan";
import type {
  D1Database,
  DocType,
  ProposalSourceKind,
  TodoPriority,
  TodoStatus,
} from "./workerTypes";

export interface DocumentRow {
  id: string;
  spaceId: string;
  parentId: string | null;
  docType: DocType;
  title: string;
  contentMd: string;
  contentJson: string;
  revision: number;
  metaJson: string;
  publicSlug: string | null;
  publicConfigJson: string;
  updatedBy: string;
  updatedAt: number;
  createdAt: number;
  deletedAt: number | null;
}

export interface DocLockRow {
  docId: string;
  holderId: string;
  holderName: string;
  acquiredAt: number;
  expiresAt: number;
}

export interface TodoRow {
  id: string;
  spaceId: string;
  title: string;
  bodyMd: string;
  status: TodoStatus;
  priority: TodoPriority;
  assigneeId: string | null;
  assigneeName: string;
  tagsJson: string;
  dueAt: number | null;
  linkedDocId: string | null;
  revision: number;
  sortOrder: number;
  updatedBy: string;
  updatedAt: number;
  createdAt: number;
}

export interface KbProposalRow {
  id: string;
  spaceId: string;
  targetDocId: string | null;
  baseRevision: number | null;
  proposedTitle: string;
  proposedMd: string;
  metaJson: string;
  sourceKind: ProposalSourceKind;
  sourceDetail: string;
  secretScanFlagsJson: string;
  status: "pending" | "approved" | "rejected";
  submittedBy: string;
  reviewedBy: string | null;
  reviewNote: string;
  publishedDocId: string | null;
  createdAt: number;
  reviewedAt: number | null;
}

export interface SurveyRow {
  id: string;
  spaceId: string;
  title: string;
  introMd: string;
  introJson: string;
  schemaJson: string;
  publicSlug: string | null;
  isOpen: number;
  startsAt: number | null;
  endsAt: number | null;
  limitPerIp: number;
  privacyNotice: string;
  allowAttachment: number;
  maxFileBytes: number;
  turnstileSiteKey: string;
  linkedReportDocId: string | null;
  revision: number;
  updatedAt: number;
  createdAt: number;
}

export function escapeLikePattern(input: string): string {
  return input.replace(/[\\%_]/g, ch => `\\${ch}`);
}

export function sanitizePublicConfigJson(raw: string): string {
  const cfg = safeJsonParse<Record<string, unknown>>(raw, {});
  return JSON.stringify({
    enabled: Boolean(cfg.enabled),
    passwordProtected: Boolean(cfg.passwordHash),
    expiresAt: typeof cfg.expiresAt === "number" ? cfg.expiresAt : null,
    noindex: Boolean(cfg.noindex),
  });
}

export function sanitizeDocument(doc: DocumentRow): DocumentRow {
  return {
    ...doc,
    publicConfigJson: sanitizePublicConfigJson(doc.publicConfigJson),
  };
}

export async function ensureSpaceExists(db: D1Database, spaceId: string): Promise<void> {
  const row = await db.prepare("SELECT id FROM spaces WHERE id = ? LIMIT 1").bind(spaceId).first<{ id: string }>();
  if (!row) {
    throw new ApiError(404, `空间不存在: ${spaceId}`);
  }
}

export async function getActiveDocLock(db: D1Database, docId: string, now = Date.now()): Promise<DocLockRow | null> {
  const lock = await db
    .prepare("SELECT docId, holderId, holderName, acquiredAt, expiresAt FROM docLocks WHERE docId = ? LIMIT 1")
    .bind(docId)
    .first<DocLockRow>();
  if (!lock || lock.expiresAt <= now) {
    return null;
  }
  return lock;
}

export async function getDocumentById(
  db: D1Database,
  docId: string,
  includeDeleted = false,
): Promise<DocumentRow | null> {
  const sql = includeDeleted
    ? "SELECT * FROM documents WHERE id = ? LIMIT 1"
    : "SELECT * FROM documents WHERE id = ? AND deletedAt IS NULL LIMIT 1";
  return db.prepare(sql).bind(docId).first<DocumentRow>();
}

export interface ProposalApproval {
  proposalId: string;
  flagsJson: string;
  reviewNote: string;
}

export function approveProposal(
  db: D1Database,
  approval: ProposalApproval | undefined,
  docId: string,
  revId: string,
  expectedRevision: number,
  reviewer: string,
  now: number,
) {
  if (!approval) return [];
  return [db.prepare(
    `UPDATE kbProposals SET status = 'approved', secretScanFlagsJson = ?, reviewedBy = ?, reviewNote = ?,
       publishedDocId = ?, reviewedAt = ?
     WHERE id = ? AND status = 'pending' AND EXISTS (SELECT 1 FROM docRevisions WHERE id = ? AND docId = ?)
       AND EXISTS (SELECT 1 FROM documents WHERE id = ? AND revision = ? AND deletedAt IS NULL)`,
  ).bind(approval.flagsJson, reviewer, approval.reviewNote, docId, now, approval.proposalId, revId, docId, docId, expectedRevision)];
}

export async function createDocument(
  db: D1Database,
  params: {
    spaceId: string;
    parentId?: string | null;
    docType: DocType;
    title: string;
    contentMd?: string;
    contentJson?: unknown;
    metaJson?: unknown;
    authorId: string;
    authorName: string;
    changeSummary?: string;
    approval?: ProposalApproval;
  },
): Promise<DocumentRow> {
  await ensureSpaceExists(db, params.spaceId);
  if (params.parentId) {
    const parent = await getDocumentById(db, params.parentId);
    if (!parent) {
      throw new ApiError(404, "父文档不存在");
    }
  }

  const id = newId("doc");
  const revId = newId("rev");
  const now = Date.now();
  const contentMd = params.contentMd ?? "";
  const contentJson = safeJsonStringify(params.contentJson, "{}");
  const metaJson = safeJsonStringify(params.metaJson, "{}");

  const [inserted] = await db.batch<DocumentRow>([
    db
      .prepare(
        `INSERT INTO documents (
          id, spaceId, parentId, docType, title, contentMd, contentJson,
          revision, metaJson, publicSlug, publicConfigJson, updatedBy, updatedAt, createdAt, deletedAt
        ) SELECT ?, ?, ?, ?, ?, ?, ?, 1, ?, NULL, '{}', ?, ?, ?, NULL
          WHERE ? IS NULL OR EXISTS (SELECT 1 FROM kbProposals WHERE id = ? AND status = 'pending')
          RETURNING *`,
      )
      .bind(
        id,
        params.spaceId,
        params.parentId ?? null,
        params.docType,
        params.title,
        contentMd,
        contentJson,
        metaJson,
        params.authorId,
        now,
        now,
        params.approval?.proposalId ?? null,
        params.approval?.proposalId ?? null,
      ),
    db
      .prepare(
        `INSERT INTO docRevisions (
          id, docId, revision, title, contentMd, changeSummary, authorId, authorName, createdAt
        ) SELECT ?, id, 1, title, contentMd, ?, ?, ?, ? FROM documents WHERE id = ? AND revision = 1 AND deletedAt IS NULL`,
      )
      .bind(
        revId,
        params.changeSummary ?? "创建文档",
        params.authorId,
        params.authorName,
        now,
        id,
      ),
    ...approveProposal(db, params.approval, id, revId, 1, params.authorId, now),
    ...documentFtsStatements(db, { id, spaceId: params.spaceId, docType: params.docType, title: params.title, contentMd, metaJson }, 1),
  ]);

  const created = inserted.results[0];
  if (!created) {
    if (params.approval) throw new ApiError(409, "提案状态已变化，请刷新后重试");
    throw new ApiError(500, "创建文档后读取失败");
  }
  return created;
}

export async function searchWorkspace(
  db: D1Database,
  params: { q: string; spaceId?: string; limit?: number },
): Promise<{ docs: DocumentRow[]; todos: TodoRow[] }> {
  const limit = Math.max(1, Math.min(params.limit ?? 20, 50));
  const queryText = params.q.trim();
  const matchExpr = queryText ? buildFtsMatchQuery(queryText) : null;

  let docs: DocumentRow[] = [];
  if (!queryText) {
    const stmt = params.spaceId
      ? db
          .prepare("SELECT * FROM documents WHERE deletedAt IS NULL AND spaceId = ? ORDER BY updatedAt DESC LIMIT ?")
          .bind(params.spaceId, limit)
      : db.prepare("SELECT * FROM documents WHERE deletedAt IS NULL ORDER BY updatedAt DESC LIMIT ?").bind(limit);
    docs = (await stmt.all<DocumentRow>()).results;
  } else if (matchExpr) {
    const sql = params.spaceId
      ? `SELECT d.* FROM documentsFts f
         JOIN documents d ON d.id = f.docId
         WHERE documentsFts MATCH ?1 AND d.deletedAt IS NULL AND d.spaceId = ?2
         ORDER BY bm25(documentsFts) ASC, d.updatedAt DESC
         LIMIT ?3`
      : `SELECT d.* FROM documentsFts f
         JOIN documents d ON d.id = f.docId
         WHERE documentsFts MATCH ?1 AND d.deletedAt IS NULL
         ORDER BY bm25(documentsFts) ASC, d.updatedAt DESC
         LIMIT ?2`;
    docs = (
      params.spaceId
        ? await db.prepare(sql).bind(matchExpr, params.spaceId, limit).all<DocumentRow>()
        : await db.prepare(sql).bind(matchExpr, limit).all<DocumentRow>()
    ).results;
  }

  if (queryText && docs.length === 0) {
    const likePattern = `%${escapeLikePattern(queryText)}%`;
    const stmt = params.spaceId
      ? db
          .prepare(
            `SELECT * FROM documents
             WHERE deletedAt IS NULL AND spaceId = ?1 AND (title LIKE ?2 ESCAPE '\\' OR contentMd LIKE ?2 ESCAPE '\\')
             ORDER BY updatedAt DESC LIMIT ?3`,
          )
          .bind(params.spaceId, likePattern, limit)
      : db
          .prepare(
            `SELECT * FROM documents
             WHERE deletedAt IS NULL AND (title LIKE ?1 ESCAPE '\\' OR contentMd LIKE ?1 ESCAPE '\\')
             ORDER BY updatedAt DESC LIMIT ?2`,
          )
          .bind(likePattern, limit);
    docs = (await stmt.all<DocumentRow>()).results;
  }

  let todos: TodoRow[] = [];
  if (!queryText) {
    const stmt = params.spaceId
      ? db
          .prepare("SELECT * FROM todos WHERE spaceId = ? ORDER BY sortOrder ASC, updatedAt DESC LIMIT ?")
          .bind(params.spaceId, limit)
      : db.prepare("SELECT * FROM todos ORDER BY sortOrder ASC, updatedAt DESC LIMIT ?").bind(limit);
    todos = (await stmt.all<TodoRow>()).results;
  } else {
    const likePattern = `%${escapeLikePattern(queryText)}%`;
    const stmt = params.spaceId
      ? db
          .prepare(
            `SELECT * FROM todos
             WHERE spaceId = ?1 AND (title LIKE ?2 ESCAPE '\\' OR bodyMd LIKE ?2 ESCAPE '\\' OR tagsJson LIKE ?2 ESCAPE '\\')
             ORDER BY updatedAt DESC LIMIT ?3`,
          )
          .bind(params.spaceId, likePattern, limit)
      : db
          .prepare(
            `SELECT * FROM todos
             WHERE title LIKE ?1 ESCAPE '\\' OR bodyMd LIKE ?1 ESCAPE '\\' OR tagsJson LIKE ?1 ESCAPE '\\'
             ORDER BY updatedAt DESC LIMIT ?2`,
          )
          .bind(likePattern, limit);
    todos = (await stmt.all<TodoRow>()).results;
  }

  return { docs: docs.map(sanitizeDocument), todos };
}

export async function searchKbRunbooks(
  db: D1Database,
  params: {
    q?: string;
    serviceName?: string;
    environment?: string;
    tag?: string;
    limit?: number;
  },
): Promise<DocumentRow[]> {
  const limit = Math.max(1, Math.min(params.limit ?? 20, 50));
  const queryText = params.q?.trim() ?? "";
  const matchExpr = queryText ? buildFtsMatchQuery(queryText) : null;
  const fetchCap = 120;

  let candidates: DocumentRow[] = [];
  if (!queryText) {
    candidates = (
      await db
        .prepare("SELECT * FROM documents WHERE deletedAt IS NULL AND docType = 'runbook' ORDER BY updatedAt DESC LIMIT ?")
        .bind(fetchCap)
        .all<DocumentRow>()
    ).results;
  } else if (matchExpr) {
    candidates = (
      await db
        .prepare(
          `SELECT d.* FROM documentsFts f
           JOIN documents d ON d.id = f.docId
           WHERE documentsFts MATCH ?1 AND d.deletedAt IS NULL AND d.docType = 'runbook'
           ORDER BY bm25(documentsFts) ASC, d.updatedAt DESC
           LIMIT ?2`,
        )
        .bind(matchExpr, fetchCap)
        .all<DocumentRow>()
    ).results;
  }

  if (queryText && candidates.length === 0) {
    const likePattern = `%${escapeLikePattern(queryText)}%`;
    candidates = (
      await db
        .prepare(
          `SELECT * FROM documents
           WHERE deletedAt IS NULL AND docType = 'runbook'
             AND (title LIKE ?1 ESCAPE '\\' OR contentMd LIKE ?1 ESCAPE '\\' OR metaJson LIKE ?1 ESCAPE '\\')
           ORDER BY updatedAt DESC LIMIT ?2`,
        )
        .bind(likePattern, fetchCap)
        .all<DocumentRow>()
    ).results;
  }

  const serviceFilter = params.serviceName?.trim().toLowerCase();
  const envFilter = params.environment?.trim().toLowerCase();
  const tagFilter = params.tag?.trim().toLowerCase();

  const filtered: DocumentRow[] = [];
  for (const doc of candidates) {
    const meta = safeJsonParse<Record<string, unknown>>(doc.metaJson, {});
    if (serviceFilter) {
      const val = typeof meta.serviceName === "string" ? meta.serviceName.trim().toLowerCase() : "";
      if (val !== serviceFilter) continue;
    }
    if (envFilter) {
      const val = typeof meta.environment === "string" ? meta.environment.trim().toLowerCase() : "";
      if (val !== envFilter) continue;
    }
    if (tagFilter) {
      const tags = Array.isArray(meta.tags)
        ? meta.tags.filter((t): t is string => typeof t === "string").map(t => t.trim().toLowerCase())
        : [];
      if (!tags.includes(tagFilter)) continue;
    }
    filtered.push(doc);
    if (filtered.length >= limit) break;
  }

  return filtered.map(sanitizeDocument);
}

export async function proposeKbEntry(
  db: D1Database,
  params: {
    spaceId: string;
    targetDocId?: string | null;
    baseRevision?: number | null;
    proposedTitle: string;
    proposedMd: string;
    metaJson?: unknown;
    sourceKind: ProposalSourceKind;
    sourceDetail?: string;
    submittedBy: string;
  },
): Promise<{ proposal: KbProposalRow; secretScanFlags: SecretScanFlag[] }> {
  await ensureSpaceExists(db, params.spaceId);

  let baseRevision: number | null = params.baseRevision ?? null;
  if (params.targetDocId) {
    const target = await getDocumentById(db, params.targetDocId);
    if (!target) {
      throw new ApiError(404, "目标知识库文档不存在");
    }
    if (baseRevision === null) {
      baseRevision = target.revision;
    }
  }

  const secretScanFlags = [
    ...scanSecrets(params.proposedTitle).map(f => ({ ...f, line: 0 })),
    ...scanSecrets(params.proposedMd),
  ];
  const id = newId("kbp");
  const now = Date.now();
  const metaJson = safeJsonStringify(params.metaJson, "{}");
  const flagsJson = JSON.stringify(secretScanFlags);

  await db
    .prepare(
      `INSERT INTO kbProposals (
        id, spaceId, targetDocId, baseRevision, proposedTitle, proposedMd, metaJson,
        sourceKind, sourceDetail, secretScanFlagsJson, status, submittedBy,
        reviewedBy, reviewNote, publishedDocId, createdAt, reviewedAt
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?, NULL, '', NULL, ?, NULL)`,
    )
    .bind(
      id,
      params.spaceId,
      params.targetDocId ?? null,
      baseRevision,
      params.proposedTitle,
      params.proposedMd,
      metaJson,
      params.sourceKind,
      params.sourceDetail ?? "",
      flagsJson,
      params.submittedBy,
      now,
    )
    .run();

  const proposal = await db.prepare("SELECT * FROM kbProposals WHERE id = ? LIMIT 1").bind(id).first<KbProposalRow>();
  if (!proposal) {
    throw new ApiError(500, "写入知识库提案后读取失败");
  }
  return { proposal, secretScanFlags };
}

export async function listTodos(
  db: D1Database,
  filters: {
    spaceId?: string;
    status?: TodoStatus;
    assigneeId?: string;
    tag?: string;
    limit?: number;
  },
): Promise<TodoRow[]> {
  const limit = Math.max(1, Math.min(filters.limit ?? 100, 300));
  const clauses: string[] = [];
  const bindings: unknown[] = [];

  if (filters.spaceId) {
    clauses.push("spaceId = ?");
    bindings.push(filters.spaceId);
  }
  if (filters.status) {
    clauses.push("status = ?");
    bindings.push(filters.status);
  }
  if (filters.assigneeId) {
    clauses.push("assigneeId = ?");
    bindings.push(filters.assigneeId);
  }

  const whereSql = clauses.length > 0 ? `WHERE ${clauses.join(" AND ")}` : "";
  const sql = `SELECT * FROM todos ${whereSql} ORDER BY sortOrder ASC, updatedAt DESC LIMIT ?`;
  bindings.push(limit);

  const rows = (await db.prepare(sql).bind(...bindings).all<TodoRow>()).results;
  const tagFilter = filters.tag?.trim().toLowerCase();
  if (!tagFilter) return rows;

  return rows.filter(row => {
    const tags = safeJsonParse<unknown[]>(row.tagsJson, []);
    return tags.some(t => typeof t === "string" && t.trim().toLowerCase() === tagFilter);
  });
}

export async function upsertTodo(
  db: D1Database,
  params: {
    id?: string;
    spaceId?: string;
    title?: string;
    bodyMd?: string;
    status?: TodoStatus;
    priority?: TodoPriority;
    assigneeId?: string | null;
    assigneeName?: string;
    tags?: unknown;
    dueAt?: number | null;
    linkedDocId?: string | null;
    sortOrder?: number;
    expectedRevision?: number;
    updatedBy: string;
  },
): Promise<TodoRow> {
  const now = Date.now();
  const tagsJson = Array.isArray(params.tags)
    ? JSON.stringify(params.tags.filter((t): t is string => typeof t === "string").map(t => t.trim()).filter(Boolean))
    : safeJsonStringify(params.tags, "[]");

  if (params.id) {
    const existing = await db.prepare("SELECT * FROM todos WHERE id = ? LIMIT 1").bind(params.id).first<TodoRow>();
    if (existing) {
      if (params.expectedRevision === undefined) {
        throw new ApiError(400, "更新已有 TODO 必须提供 expectedRevision");
      }
      const nextSpaceId = params.spaceId?.trim() || existing.spaceId;
      const nextTitle = params.title?.trim() || existing.title;
      const res = await db
        .prepare(
          `UPDATE todos SET
             spaceId = ?, title = ?, bodyMd = ?, status = ?, priority = ?,
             assigneeId = ?, assigneeName = ?, tagsJson = ?, dueAt = ?,
             linkedDocId = ?, sortOrder = ?, revision = revision + 1, updatedBy = ?, updatedAt = ?
           WHERE id = ? AND revision = ?`,
        )
        .bind(
          nextSpaceId,
          nextTitle,
          params.bodyMd ?? existing.bodyMd,
          params.status ?? existing.status,
          params.priority ?? existing.priority,
          params.assigneeId !== undefined ? params.assigneeId : existing.assigneeId,
          params.assigneeName !== undefined ? params.assigneeName : existing.assigneeName,
          params.tags !== undefined && params.tags !== null ? tagsJson : existing.tagsJson,
          params.dueAt !== undefined ? params.dueAt : existing.dueAt,
          params.linkedDocId !== undefined ? params.linkedDocId : existing.linkedDocId,
          params.sortOrder !== undefined ? params.sortOrder : existing.sortOrder,
          params.updatedBy,
          now,
          params.id,
          params.expectedRevision,
        )
        .run();

      if ((res.meta.changes ?? 0) === 0) {
        const latest = await db.prepare("SELECT * FROM todos WHERE id = ? LIMIT 1").bind(params.id).first<TodoRow>();
        throw new ApiError(409, "TODO 版本冲突，请刷新最新内容后重试", {
          conflict: true,
          latest,
        });
      }

      const updated = await db.prepare("SELECT * FROM todos WHERE id = ? LIMIT 1").bind(params.id).first<TodoRow>();
      if (!updated) throw new ApiError(500, "更新 TODO 后读取失败");
      return updated;
    }
  }

  const spaceId = params.spaceId?.trim() ?? "";
  const title = params.title?.trim() ?? "";
  if (!spaceId) {
    throw new ApiError(400, "字段 spaceId 不能为空");
  }
  if (!title) {
    throw new ApiError(400, "字段 title 不能为空");
  }
  await ensureSpaceExists(db, spaceId);
  const id = params.id?.trim() || newId("todo");
  await db
    .prepare(
      `INSERT INTO todos (
        id, spaceId, title, bodyMd, status, priority, assigneeId, assigneeName,
        tagsJson, dueAt, linkedDocId, revision, sortOrder, updatedBy, updatedAt, createdAt
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?, ?)`,
    )
    .bind(
      id,
      spaceId,
      title,
      params.bodyMd ?? "",
      params.status ?? "todo",
      params.priority ?? "medium",
      params.assigneeId ?? null,
      params.assigneeName ?? "",
      tagsJson,
      params.dueAt ?? null,
      params.linkedDocId ?? null,
      params.sortOrder ?? 0,
      params.updatedBy,
      now,
      now,
    )
    .run();

  const created = await db.prepare("SELECT * FROM todos WHERE id = ? LIMIT 1").bind(id).first<TodoRow>();
  if (!created) throw new ApiError(500, "创建 TODO 后读取失败");
  return created;
}

export type CanonicalSurveyFieldType =
  | "singleText"
  | "multiText"
  | "singleSelect"
  | "multiSelect"
  | "rating"
  | "number"
  | "date"
  | "contact"
  | "attachment";

export type SurveyFieldOptionInput = string | { label: string; value: string };

export interface NormalizedSurveyOption {
  label: string;
  value: string;
}

// 与 packages/contracts/src/workspace.ts 的 SurveyFieldSchema、crates/codaWork/src/toolCatalog.rs 的 surveyFieldSchema 对齐。
export interface SurveyFieldDefinition {
  id: string;
  label: string;
  type: CanonicalSurveyFieldType | "shortText" | "longText" | "file";
  description?: string;
  required?: boolean;
  placeholder?: string;
  options?: SurveyFieldOptionInput[];
  min?: number;
  max?: number;
  contactKind?: "email" | "phone" | "any";
  maxFileBytes?: number;
  acceptedMimes?: string[];
}

const surveyContactKinds = ["email", "phone", "any"] as const;

export function normalizeSurveyFieldType(type: string): CanonicalSurveyFieldType | null {
  switch (type) {
    case "singleText":
    case "shortText":
      return "singleText";
    case "multiText":
    case "longText":
      return "multiText";
    case "attachment":
    case "file":
      return "attachment";
    case "singleSelect":
    case "multiSelect":
    case "rating":
    case "number":
    case "date":
    case "contact":
      return type;
    default:
      return null;
  }
}

export function normalizeSurveyOptions(options: unknown): NormalizedSurveyOption[] {
  if (!Array.isArray(options)) return [];
  const result: NormalizedSurveyOption[] = [];
  for (const item of options) {
    if (typeof item === "string") {
      result.push({ label: item, value: item });
    } else if (item && typeof item === "object" && !Array.isArray(item)) {
      const obj = item as Record<string, unknown>;
      const value = typeof obj.value === "string" ? obj.value : typeof obj.label === "string" ? obj.label : "";
      const label = typeof obj.label === "string" ? obj.label : value;
      if (value !== "" || label !== "") {
        result.push({ label, value });
      }
    }
  }
  return result;
}

export function validateSurveySchema(rawSchema: unknown): SurveyFieldDefinition[] {
  if (!Array.isArray(rawSchema)) {
    throw new ApiError(400, "调研 schema 必须是字段数组");
  }
  if (rawSchema.length > 100) {
    throw new ApiError(400, "调研字段数量不能超过 100");
  }
  const fields: SurveyFieldDefinition[] = [];
  for (let i = 0; i < rawSchema.length; i += 1) {
    const raw = rawSchema[i];
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
      throw new ApiError(400, `调研字段 #${i + 1} 必须是对象`);
    }
    const obj = raw as Record<string, unknown>;
    const id = typeof obj.id === "string" ? obj.id.trim() : "";
    const label = typeof obj.label === "string" ? obj.label.trim() : "";
    const rawType = typeof obj.type === "string" ? obj.type.trim() : "";
    const canonicalType = normalizeSurveyFieldType(rawType);
    if (!id || !label || !canonicalType) {
      throw new ApiError(400, `调研字段 #${i + 1} 的 id、label 或 type 无效`);
    }
    if (obj.options !== undefined) {
      if (!Array.isArray(obj.options)) {
        throw new ApiError(400, `调研字段 ${id} 的 options 必须是数组`);
      }
      for (const opt of obj.options) {
        const isStr = typeof opt === "string";
        const isObj =
          Boolean(opt) &&
          typeof opt === "object" &&
          !Array.isArray(opt) &&
          (typeof (opt as Record<string, unknown>).value === "string" ||
            typeof (opt as Record<string, unknown>).label === "string");
        if (!isStr && !isObj) {
          throw new ApiError(400, `调研字段 ${id} 的 options 项格式无效`);
        }
      }
    }
    if (typeof obj.description === "string" && obj.description.length > 2000) {
      throw new ApiError(400, `调研字段 ${id} 的说明不能超过 2000 字`);
    }
    const contactKind = surveyContactKinds.find(kind => kind === obj.contactKind);
    const acceptedMimes = Array.isArray(obj.acceptedMimes)
      ? obj.acceptedMimes.filter((mime): mime is string => typeof mime === "string" && mime.length <= 120).slice(0, 32)
      : undefined;
    fields.push({
      id,
      label,
      type: canonicalType,
      description: typeof obj.description === "string" && obj.description.trim() ? obj.description.trim() : undefined,
      required: typeof obj.required === "boolean" ? obj.required : undefined,
      placeholder: typeof obj.placeholder === "string" ? obj.placeholder : undefined,
      options: Array.isArray(obj.options) ? (obj.options as SurveyFieldOptionInput[]) : undefined,
      min: typeof obj.min === "number" ? obj.min : undefined,
      max: typeof obj.max === "number" ? obj.max : undefined,
      contactKind: canonicalType === "contact" ? contactKind : undefined,
      maxFileBytes:
        canonicalType === "attachment" && typeof obj.maxFileBytes === "number" && Number.isInteger(obj.maxFileBytes) && obj.maxFileBytes > 0
          ? obj.maxFileBytes
          : undefined,
      acceptedMimes: canonicalType === "attachment" && acceptedMimes?.length ? acceptedMimes : undefined,
    });
  }
  return fields;
}

export interface SurveySummaryOutput {
  surveyId: string;
  title: string;
  totalValidResponses: number;
  countryBreakdown: Record<string, number>;
  fields: Array<{
    id: string;
    label: string;
    type: string;
    answeredCount: number;
    optionCounts?: Record<string, number>;
    numericStats?: { count: number; min: number; max: number; avg: number };
    textSamples?: string[];
  }>;
}

export async function getSurveySummary(db: D1Database, surveyId: string): Promise<SurveySummaryOutput> {
  const survey = await db.prepare("SELECT * FROM surveys WHERE id = ? LIMIT 1").bind(surveyId).first<SurveyRow>();
  if (!survey) {
    throw new ApiError(404, "调研表不存在");
  }

  // 严格只查询 answersJson、submitterCountry、submittedAt，物理不读取 submitterIp 与 submitterIpHash。
  const rows = (
    await db
      .prepare(
        "SELECT id, answersJson, submitterCountry, submittedAt FROM surveyResponses WHERE surveyId = ? AND isInvalid = 0 ORDER BY submittedAt DESC LIMIT 2000",
      )
      .bind(surveyId)
      .all<{ id: string; answersJson: string; submitterCountry: string; submittedAt: number }>()
  ).results;

  const schema = safeJsonParse<SurveyFieldDefinition[]>(survey.schemaJson, []);
  const countryBreakdown: Record<string, number> = {};
  const parsedAnswers: Record<string, unknown>[] = [];

  for (const row of rows) {
    const country = row.submitterCountry.trim() || "unknown";
    countryBreakdown[country] = (countryBreakdown[country] ?? 0) + 1;
    parsedAnswers.push(safeJsonParse<Record<string, unknown>>(row.answersJson, {}));
  }

  const fields = schema.map(field => {
    const canonicalType = normalizeSurveyFieldType(field.type) ?? field.type;
    let answeredCount = 0;
    const optionCounts: Record<string, number> = {};
    const numericValues: number[] = [];
    const textSamples: string[] = [];

    for (const ans of parsedAnswers) {
      const val = ans[field.id];
      if (val === undefined || val === null || val === "") continue;
      if (Array.isArray(val) && val.length === 0) continue;

      answeredCount += 1;
      if (canonicalType === "singleSelect") {
        const key = String(val);
        optionCounts[key] = (optionCounts[key] ?? 0) + 1;
      } else if (canonicalType === "multiSelect" && Array.isArray(val)) {
        for (const item of val) {
          const key = String(item);
          optionCounts[key] = (optionCounts[key] ?? 0) + 1;
        }
      } else if (canonicalType === "rating" || canonicalType === "number") {
        const num = typeof val === "number" ? val : Number(val);
        if (Number.isFinite(num)) {
          numericValues.push(num);
        }
      } else if (canonicalType === "singleText" || canonicalType === "multiText") {
        const str = String(val).trim();
        if (str && textSamples.length < 30) {
          textSamples.push(str.slice(0, 500));
        }
      }
    }

    const summaryItem: SurveySummaryOutput["fields"][number] = {
      id: field.id,
      label: field.label,
      type: canonicalType,
      answeredCount,
    };

    if (canonicalType === "singleSelect" || canonicalType === "multiSelect") {
      summaryItem.optionCounts = optionCounts;
    } else if ((canonicalType === "rating" || canonicalType === "number") && numericValues.length > 0) {
      const sum = numericValues.reduce((acc, cur) => acc + cur, 0);
      summaryItem.numericStats = {
        count: numericValues.length,
        min: Math.min(...numericValues),
        max: Math.max(...numericValues),
        avg: Number((sum / numericValues.length).toFixed(2)),
      };
    } else if (canonicalType === "singleText" || canonicalType === "multiText") {
      summaryItem.textSamples = textSamples;
    }

    return summaryItem;
  });

  return {
    surveyId: survey.id,
    title: survey.title,
    totalValidResponses: rows.length,
    countryBreakdown,
    fields,
  };
}
