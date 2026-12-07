// /api/v1/* 成员鉴权管理与业务接口路由。

import {
  authenticateMember,
  filterAllowedAgentScopes,
  requireRole,
  type AuthenticatedMember,
} from "./auth";
import { readMetaMap } from "./bootstrap";
import { newId, randomToken, sha256Hex } from "./crypto";
import {
  createDocument,
  ensureSpaceExists,
  getActiveDocLock,
  getDocumentById,
  getSurveySummary,
  listTodos,
  proposeKbEntry,
  sanitizeDocument,
  searchKbRunbooks,
  searchWorkspace,
  upsertTodo,
  validateSurveySchema,
  type DocLockRow,
  type DocumentRow,
  type KbProposalRow,
  type SurveyRow,
  type TodoRow,
} from "./domainOps";
import { deleteDocumentFts, upsertDocumentFts } from "./fts";
import {
  ApiError,
  asBoolean,
  asInteger,
  asNonEmptyString,
  asOneOf,
  asOptionalInteger,
  asOptionalString,
  asString,
  jsonOk,
  maxJsonBodyBytes,
  readJsonBody,
  safeJsonParse,
  safeJsonStringify,
} from "./http";
import type { PublicDocConfig } from "./publicPages";
import { scanSecrets } from "./secretScan";
import { normalizeSurveyIntroJson } from "./surveyCover";
import {
  deleteAttachments,
  isR2Enabled,
  maxAdminAttachmentBytes,
  readAttachmentResponse,
  uploadAttachment,
} from "./storage";
import type {
  AttachmentOwnerType,
  DocType,
  Env,
  MemberRole,
  MemberStatus,
  ProposalSourceKind,
  SpaceKind,
  TodoPriority,
  TodoStatus,
} from "./workerTypes";

const docLockTtlMs = 60_000;
const slugPattern = /^[a-zA-Z0-9_-]{3,64}$/;

const memberRoles = ["owner", "admin", "editor", "viewer"] as const;
const inviteRoles = ["admin", "editor", "viewer"] as const;
const memberStatuses = ["active", "revoked"] as const;
const spaceKinds = ["general", "docs", "opsKb", "research"] as const;
const docTypes = ["doc", "runbook", "report"] as const;
const sourceKinds = ["codaBot", "localMcp", "remoteMcp", "manual"] as const;
const todoStatuses = ["todo", "doing", "done", "archived"] as const;
const todoPriorities = ["low", "medium", "high", "urgent"] as const;
const attachmentOwnerTypes = ["doc", "todo", "surveyResponse"] as const;

interface PublicMemberRow {
  id: string;
  displayName: string;
  role: MemberRole;
  status: MemberStatus;
  createdAt: number;
}

function matchPath(path: string, pattern: RegExp): string[] | null {
  const m = pattern.exec(path);
  return m ? m.slice(1).map(s => decodeURIComponent(s)) : null;
}

async function handleAcceptInvite(request: Request, env: Env): Promise<Response> {
  const body = await readJsonBody(request);
  const code = asNonEmptyString(body.code, "code", 256);
  const displayName = asNonEmptyString(body.displayName, "displayName", 80);
  const codeHash = await sha256Hex(code);
  const now = Date.now();

  const invite = await env.DB
    .prepare("SELECT id, role, expiresAt, maxUses, usedCount, revokedAt FROM invites WHERE codeHash = ? LIMIT 1")
    .bind(codeHash)
    .first<{
      id: string;
      role: "admin" | "editor" | "viewer";
      expiresAt: number;
      maxUses: number;
      usedCount: number;
      revokedAt: number | null;
    }>();

  if (!invite) {
    throw new ApiError(404, "邀请码无效");
  }
  if (invite.revokedAt !== null) {
    throw new ApiError(409, "邀请码已被吊销");
  }
  if (invite.expiresAt <= now) {
    throw new ApiError(409, "邀请码已过期");
  }
  if (invite.usedCount >= invite.maxUses) {
    throw new ApiError(409, "邀请码使用次数已达上限");
  }

  const updateRes = await env.DB
    .prepare(
      `UPDATE invites SET usedCount = usedCount + 1
       WHERE id = ? AND revokedAt IS NULL AND expiresAt > ? AND usedCount < maxUses`,
    )
    .bind(invite.id, now)
    .run();

  if ((updateRes.meta.changes ?? 0) === 0) {
    throw new ApiError(409, "邀请码已失效或已被抢先使用");
  }

  const memberId = newId("mem");
  const token = randomToken("coda_ws_mem_", 32);
  const tokenHash = await sha256Hex(token);

  await env.DB
    .prepare(
      "INSERT INTO members (id, displayName, role, tokenHash, status, createdAt) VALUES (?, ?, ?, ?, 'active', ?)",
    )
    .bind(memberId, displayName, invite.role, tokenHash, now)
    .run();

  const meta = await readMetaMap(env.DB);
  return jsonOk(
    {
      workspaceId: meta.get("workspaceId") ?? null,
      name: meta.get("name") ?? "团队协作空间",
      r2Enabled: isR2Enabled(env),
      member: {
        id: memberId,
        displayName,
        role: invite.role,
        status: "active" as MemberStatus,
        createdAt: now,
      },
      token,
    },
    201,
  );
}

async function handleOverview(env: Env, member: AuthenticatedMember): Promise<Response> {
  const [meta, spacesRes, docsRow, runbooksRow, pendingRow, todosRow, surveysRow, membersRow] = await Promise.all([
    readMetaMap(env.DB),
    env.DB.prepare("SELECT * FROM spaces ORDER BY sortOrder ASC, createdAt ASC").all(),
    env.DB.prepare("SELECT COUNT(*) AS cnt FROM documents WHERE deletedAt IS NULL").first<{ cnt: number }>(),
    env.DB
      .prepare("SELECT COUNT(*) AS cnt FROM documents WHERE deletedAt IS NULL AND docType = 'runbook'")
      .first<{ cnt: number }>(),
    env.DB
      .prepare("SELECT COUNT(*) AS cnt FROM kbProposals WHERE status = 'pending'")
      .first<{ cnt: number }>(),
    env.DB
      .prepare("SELECT COUNT(*) AS cnt FROM todos WHERE status IN ('todo','doing')")
      .first<{ cnt: number }>(),
    env.DB.prepare("SELECT COUNT(*) AS cnt FROM surveys").first<{ cnt: number }>(),
    env.DB.prepare("SELECT COUNT(*) AS cnt FROM members WHERE status = 'active'").first<{ cnt: number }>(),
  ]);

  return jsonOk({
    workspaceId: meta.get("workspaceId") ?? null,
    name: meta.get("name") ?? "团队协作空间",
    schemaVersion: Number(meta.get("schemaVersion") ?? "1") || 1,
    syncMode: meta.get("syncMode") ?? "async-cas",
    r2Enabled: isR2Enabled(env),
    currentMember: member,
    spaces: spacesRes.results,
    counts: {
      docs: docsRow?.cnt ?? 0,
      runbooks: runbooksRow?.cnt ?? 0,
      pendingProposals: pendingRow?.cnt ?? 0,
      openTodos: todosRow?.cnt ?? 0,
      surveys: surveysRow?.cnt ?? 0,
      activeMembers: membersRow?.cnt ?? 0,
    },
  });
}

async function handleMemberUpdate(request: Request, env: Env, actor: AuthenticatedMember): Promise<Response> {
  requireRole(actor, ["owner", "admin"]);
  const body = await readJsonBody(request);
  const id = asNonEmptyString(body.id, "id", 100);
  const target = await env.DB
    .prepare("SELECT id, displayName, role, status, createdAt FROM members WHERE id = ? LIMIT 1")
    .bind(id)
    .first<PublicMemberRow>();

  if (!target) {
    throw new ApiError(404, "成员不存在");
  }

  const nextRole =
    body.role !== undefined && body.role !== null ? asOneOf(body.role, memberRoles, "role") : target.role;
  const nextStatus =
    body.status !== undefined && body.status !== null ? asOneOf(body.status, memberStatuses, "status") : target.status;
  const nextDisplayName =
    body.displayName !== undefined && body.displayName !== null
      ? asNonEmptyString(body.displayName, "displayName", 80)
      : target.displayName;

  if (actor.role !== "owner") {
    if (target.role === "owner" || target.role === "admin" || nextRole === "owner" || nextRole === "admin") {
      throw new ApiError(403, "仅 owner 可管理 owner 或 admin 角色");
    }
  }

  if (target.role === "owner" && target.status === "active" && (nextRole !== "owner" || nextStatus !== "active")) {
    const ownersCount = await env.DB
      .prepare("SELECT COUNT(*) AS cnt FROM members WHERE role = 'owner' AND status = 'active'")
      .first<{ cnt: number }>();
    if ((ownersCount?.cnt ?? 0) <= 1) {
      throw new ApiError(409, "不能降级或停用最后一个活跃 owner");
    }
  }

  await env.DB
    .prepare("UPDATE members SET displayName = ?, role = ?, status = ? WHERE id = ?")
    .bind(nextDisplayName, nextRole, nextStatus, id)
    .run();

  return jsonOk({
    member: {
      id,
      displayName: nextDisplayName,
      role: nextRole,
      status: nextStatus,
      createdAt: target.createdAt,
    },
  });
}

async function handleDocSave(request: Request, env: Env, member: AuthenticatedMember, docId: string): Promise<Response> {
  requireRole(member, ["owner", "admin", "editor"]);
  const body = await readJsonBody(request);
  const expectedRevision = asInteger(body.expectedRevision, "expectedRevision", 1);

  const existing = await getDocumentById(env.DB, docId);
  if (!existing) {
    throw new ApiError(404, "文档不存在或已删除");
  }

  const nextTitle =
    body.title !== undefined && body.title !== null ? asNonEmptyString(body.title, "title", 240) : existing.title;
  const nextContentMd =
    body.contentMd !== undefined && body.contentMd !== null
      ? asString(body.contentMd, "contentMd", 1_500_000)
      : existing.contentMd;
  const nextContentJson =
    body.contentJson !== undefined && body.contentJson !== null
      ? safeJsonStringify(body.contentJson, "{}")
      : existing.contentJson;
  const nextMetaJson =
    body.metaJson !== undefined && body.metaJson !== null
      ? safeJsonStringify(body.metaJson, "{}")
      : existing.metaJson;
  const nextParentId =
    body.parentId !== undefined ? (body.parentId === null ? null : asNonEmptyString(body.parentId, "parentId", 100)) : existing.parentId;
  const nextDocType =
    body.docType !== undefined && body.docType !== null ? asOneOf(body.docType, docTypes, "docType") : existing.docType;
  const changeSummary = asOptionalString(body.changeSummary, "changeSummary", 200) ?? "";
  const now = Date.now();

  if (nextParentId === docId) {
    throw new ApiError(400, "parentId 不能指向文档自身");
  }

  const updateRes = await env.DB
    .prepare(
      `UPDATE documents SET
         parentId = ?, docType = ?, title = ?, contentMd = ?, contentJson = ?, metaJson = ?,
         revision = revision + 1, updatedBy = ?, updatedAt = ?
       WHERE id = ? AND revision = ? AND deletedAt IS NULL`,
    )
    .bind(
      nextParentId,
      nextDocType,
      nextTitle,
      nextContentMd,
      nextContentJson,
      nextMetaJson,
      member.id,
      now,
      docId,
      expectedRevision,
    )
    .run();

  if ((updateRes.meta.changes ?? 0) === 0) {
    const latest = await getDocumentById(env.DB, docId);
    if (!latest) {
      throw new ApiError(404, "文档不存在或已删除");
    }
    throw new ApiError(409, "文档版本冲突，请先比对最新版本后合并", {
      conflict: true,
      latest: sanitizeDocument(latest),
    });
  }

  const latest = await getDocumentById(env.DB, docId);
  if (!latest) {
    throw new ApiError(500, "保存文档后读取失败");
  }

  await env.DB
    .prepare(
      `INSERT INTO docRevisions (
        id, docId, revision, title, contentMd, changeSummary, authorId, authorName, createdAt
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    )
    .bind(
      newId("rev"),
      docId,
      latest.revision,
      latest.title,
      latest.contentMd,
      changeSummary,
      member.id,
      member.displayName,
      now,
    )
    .run();

  await upsertDocumentFts(env.DB, latest);
  return jsonOk(sanitizeDocument(latest));
}

async function handleDocDelete(request: Request, env: Env, member: AuthenticatedMember, docId: string): Promise<Response> {
  requireRole(member, ["owner", "admin", "editor"]);
  const body = await readJsonBody(request, maxJsonBodyBytes, true);
  const expectedRevision = asOptionalInteger(body.expectedRevision, "expectedRevision", 1);

  const existing = await getDocumentById(env.DB, docId);
  if (!existing) {
    throw new ApiError(404, "文档不存在或已删除");
  }

  const now = Date.now();
  const res =
    expectedRevision !== undefined
      ? await env.DB
          .prepare("UPDATE documents SET deletedAt = ?, publicSlug = NULL, updatedBy = ?, updatedAt = ? WHERE id = ? AND revision = ? AND deletedAt IS NULL")
          .bind(now, member.id, now, docId, expectedRevision)
          .run()
      : await env.DB
          .prepare("UPDATE documents SET deletedAt = ?, publicSlug = NULL, updatedBy = ?, updatedAt = ? WHERE id = ? AND deletedAt IS NULL")
          .bind(now, member.id, now, docId)
          .run();

  if ((res.meta.changes ?? 0) === 0) {
    const latest = await getDocumentById(env.DB, docId);
    throw new ApiError(409, "文档版本冲突，无法删除", {
      conflict: true,
      latest: latest ? sanitizeDocument(latest) : null,
    });
  }

  await deleteDocumentFts(env.DB, docId);
  await env.DB.prepare("DELETE FROM docLocks WHERE docId = ?").bind(docId).run();
  return jsonOk({ id: docId, deletedAt: now });
}

async function handleDocLock(request: Request, env: Env, member: AuthenticatedMember, docId: string): Promise<Response> {
  requireRole(member, ["owner", "admin", "editor"]);
  const body = await readJsonBody(request, maxJsonBodyBytes, true);
  const force = body.force !== undefined ? asBoolean(body.force, "force") : false;

  const doc = await getDocumentById(env.DB, docId);
  if (!doc) {
    throw new ApiError(404, "文档不存在或已删除");
  }

  const now = Date.now();
  const existingLock = await getActiveDocLock(env.DB, docId, now);
  if (existingLock && existingLock.holderId !== member.id && !force) {
    throw new ApiError(409, `文档正由 ${existingLock.holderName} 编辑中`, {
      conflict: true,
      lock: existingLock,
    });
  }

  const expiresAt = now + docLockTtlMs;
  await env.DB
    .prepare(
      `INSERT INTO docLocks (docId, holderId, holderName, acquiredAt, expiresAt)
       VALUES (?, ?, ?, ?, ?)
       ON CONFLICT(docId) DO UPDATE SET
         holderId = excluded.holderId,
         holderName = excluded.holderName,
         acquiredAt = excluded.acquiredAt,
         expiresAt = excluded.expiresAt`,
    )
    .bind(docId, member.id, member.displayName, now, expiresAt)
    .run();

  const lock: DocLockRow = {
    docId,
    holderId: member.id,
    holderName: member.displayName,
    acquiredAt: now,
    expiresAt,
  };
  return jsonOk({ lock });
}

async function handleDocUnlock(env: Env, member: AuthenticatedMember, docId: string): Promise<Response> {
  requireRole(member, ["owner", "admin", "editor"]);
  const existingLock = await getActiveDocLock(env.DB, docId);
  if (existingLock && existingLock.holderId !== member.id && member.role !== "owner" && member.role !== "admin") {
    throw new ApiError(403, "仅锁持有者或管理员可释放编辑锁");
  }
  await env.DB.prepare("DELETE FROM docLocks WHERE docId = ?").bind(docId).run();
  return jsonOk({ docId, unlocked: true });
}

async function handleDocRestore(request: Request, env: Env, member: AuthenticatedMember, docId: string): Promise<Response> {
  requireRole(member, ["owner", "admin", "editor"]);
  const body = await readJsonBody(request);
  const revisionId = asOptionalString(body.revisionId, "revisionId", 100);
  const targetRevision = asOptionalInteger(body.targetRevision, "targetRevision", 1);
  const expectedRevision = asOptionalInteger(body.expectedRevision, "expectedRevision", 1);

  if (!revisionId && targetRevision === undefined) {
    throw new ApiError(400, "必须提供 revisionId 或 targetRevision");
  }

  const existingDoc = await getDocumentById(env.DB, docId);
  if (!existingDoc) {
    throw new ApiError(404, "文档不存在或已删除");
  }

  const revRow = revisionId
    ? await env.DB
        .prepare("SELECT * FROM docRevisions WHERE id = ? AND docId = ? LIMIT 1")
        .bind(revisionId, docId)
        .first<{ id: string; revision: number; title: string; contentMd: string }>()
    : await env.DB
        .prepare("SELECT * FROM docRevisions WHERE docId = ? AND revision = ? ORDER BY createdAt DESC LIMIT 1")
        .bind(docId, targetRevision)
        .first<{ id: string; revision: number; title: string; contentMd: string }>();

  if (!revRow) {
    throw new ApiError(404, "目标历史版本不存在");
  }

  const checkRevision = expectedRevision ?? existingDoc.revision;
  const now = Date.now();
  const updateRes = await env.DB
    .prepare(
      `UPDATE documents SET
         title = ?, contentMd = ?, revision = revision + 1, updatedBy = ?, updatedAt = ?
       WHERE id = ? AND revision = ? AND deletedAt IS NULL`,
    )
    .bind(revRow.title, revRow.contentMd, member.id, now, docId, checkRevision)
    .run();

  if ((updateRes.meta.changes ?? 0) === 0) {
    const latest = await getDocumentById(env.DB, docId);
    throw new ApiError(409, "文档版本冲突，请刷新后重试恢复", {
      conflict: true,
      latest: latest ? sanitizeDocument(latest) : null,
    });
  }

  const latest = await getDocumentById(env.DB, docId);
  if (!latest) throw new ApiError(500, "恢复版本后读取文档失败");

  await env.DB
    .prepare(
      `INSERT INTO docRevisions (
        id, docId, revision, title, contentMd, changeSummary, authorId, authorName, createdAt
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    )
    .bind(
      newId("rev"),
      docId,
      latest.revision,
      latest.title,
      latest.contentMd,
      `从历史版本 v${revRow.revision} 恢复`,
      member.id,
      member.displayName,
      now,
    )
    .run();

  await upsertDocumentFts(env.DB, latest);
  return jsonOk(sanitizeDocument(latest));
}

async function handleDocShare(request: Request, env: Env, member: AuthenticatedMember, docId: string): Promise<Response> {
  requireRole(member, ["owner", "admin", "editor"]);
  const body = await readJsonBody(request);
  const enabled = asBoolean(body.enabled, "enabled");

  const doc = await getDocumentById(env.DB, docId);
  if (!doc) {
    throw new ApiError(404, "文档不存在或已删除");
  }

  const prevConfig = safeJsonParse<PublicDocConfig>(doc.publicConfigJson, {});
  const requestedSlug = asOptionalString(body.slug, "slug", 64)?.trim();
  const nextSlug = enabled ? requestedSlug || doc.publicSlug || randomToken("", 9) : requestedSlug ?? doc.publicSlug;

  if (enabled && (!nextSlug || !slugPattern.test(nextSlug))) {
    throw new ApiError(400, "公开 slug 仅允许 3-64 位字母、数字、下划线或连字符");
  }

  if (nextSlug) {
    const conflictDoc = await env.DB
      .prepare("SELECT id FROM documents WHERE publicSlug = ? AND id != ? LIMIT 1")
      .bind(nextSlug, docId)
      .first<{ id: string }>();
    if (conflictDoc) {
      throw new ApiError(409, "公开 slug 已被其他文档占用");
    }
  }

  const nextConfig: PublicDocConfig = {
    enabled,
    noindex: body.noindex !== undefined ? asBoolean(body.noindex, "noindex") : Boolean(prevConfig.noindex),
    expiresAt:
      body.expiresAt === null
        ? null
        : body.expiresAt !== undefined
          ? asInteger(body.expiresAt, "expiresAt", 1)
          : (prevConfig.expiresAt ?? null),
    passwordHash: prevConfig.passwordHash,
    passwordSalt: prevConfig.passwordSalt,
  };

  if (body.clearPassword === true) {
    delete nextConfig.passwordHash;
    delete nextConfig.passwordSalt;
  } else if (body.password !== undefined && body.password !== null && String(body.password) !== "") {
    const password = asNonEmptyString(body.password, "password", 128);
    const salt = randomToken("ps_", 12);
    nextConfig.passwordSalt = salt;
    nextConfig.passwordHash = await sha256Hex(`${salt}:${password}`);
  }

  await env.DB
    .prepare("UPDATE documents SET publicSlug = ?, publicConfigJson = ?, updatedAt = ? WHERE id = ?")
    .bind(nextSlug ?? null, JSON.stringify(nextConfig), Date.now(), docId)
    .run();

  return jsonOk({
    id: docId,
    publicSlug: nextSlug ?? null,
    publicConfig: {
      enabled: nextConfig.enabled,
      passwordProtected: Boolean(nextConfig.passwordHash),
      expiresAt: nextConfig.expiresAt ?? null,
      noindex: Boolean(nextConfig.noindex),
    },
  });
}

async function handleDocVerify(request: Request, env: Env, member: AuthenticatedMember, docId: string): Promise<Response> {
  requireRole(member, ["owner", "admin", "editor"]);
  const body = await readJsonBody(request, maxJsonBodyBytes, true);
  const expectedRevision = asOptionalInteger(body.expectedRevision, "expectedRevision", 1);
  const note = asOptionalString(body.note, "note", 300)?.trim();

  const doc = await getDocumentById(env.DB, docId);
  if (!doc) {
    throw new ApiError(404, "文档不存在或已删除");
  }
  if (doc.docType !== "runbook") {
    throw new ApiError(400, "仅运维知识库词条支持核验操作");
  }

  const meta = safeJsonParse<Record<string, unknown>>(doc.metaJson, {});
  const now = Date.now();
  meta.lastVerifiedAt = now;
  meta.verifiedBy = member.displayName;
  if (note !== undefined) {
    meta.verifyNote = note;
  }
  const nextMetaJson = JSON.stringify(meta);
  const checkRev = expectedRevision ?? doc.revision;

  const res = await env.DB
    .prepare(
      `UPDATE documents SET metaJson = ?, revision = revision + 1, updatedBy = ?, updatedAt = ?
       WHERE id = ? AND revision = ? AND deletedAt IS NULL`,
    )
    .bind(nextMetaJson, member.id, now, docId, checkRev)
    .run();

  if ((res.meta.changes ?? 0) === 0) {
    const latest = await getDocumentById(env.DB, docId);
    throw new ApiError(409, "文档版本冲突，请刷新后重试核验", {
      conflict: true,
      latest: latest ? sanitizeDocument(latest) : null,
    });
  }

  const latest = await getDocumentById(env.DB, docId);
  if (latest) {
    await upsertDocumentFts(env.DB, latest);
  }
  return jsonOk(latest ? sanitizeDocument(latest) : null);
}

async function handleKbProposalReview(
  request: Request,
  env: Env,
  member: AuthenticatedMember,
  proposalId: string,
): Promise<Response> {
  requireRole(member, ["owner", "admin", "editor"]);
  const body = await readJsonBody(request);
  const action = asOneOf(body.action, ["approve", "reject"] as const, "action");
  const reviewNote = asOptionalString(body.reviewNote, "reviewNote", 1000) ?? "";
  const confirmHighRiskSecrets =
    body.confirmHighRiskSecrets !== undefined ? asBoolean(body.confirmHighRiskSecrets, "confirmHighRiskSecrets") : false;

  const proposal = await env.DB
    .prepare("SELECT * FROM kbProposals WHERE id = ? LIMIT 1")
    .bind(proposalId)
    .first<KbProposalRow>();

  if (!proposal) {
    throw new ApiError(404, "知识库提案不存在");
  }
  if (proposal.status !== "pending") {
    throw new ApiError(409, `该提案已处理 (status=${proposal.status})`);
  }

  const now = Date.now();
  if (action === "reject") {
    const rejectRes = await env.DB
      .prepare(
        "UPDATE kbProposals SET status = 'rejected', reviewedBy = ?, reviewNote = ?, reviewedAt = ? WHERE id = ? AND status = 'pending'",
      )
      .bind(member.id, reviewNote, now, proposalId)
      .run();
    if ((rejectRes.meta.changes ?? 0) === 0) {
      throw new ApiError(409, "提案状态已变化，请刷新后重试");
    }
    const updated = await env.DB.prepare("SELECT * FROM kbProposals WHERE id = ? LIMIT 1").bind(proposalId).first();
    return jsonOk({ proposal: updated });
  }

  const finalTitle =
    body.editedTitle !== undefined && body.editedTitle !== null
      ? asNonEmptyString(body.editedTitle, "editedTitle", 240)
      : proposal.proposedTitle;
  const finalMd =
    body.editedMd !== undefined && body.editedMd !== null
      ? asString(body.editedMd, "editedMd", 1_500_000)
      : proposal.proposedMd;
  const finalMetaJson =
    body.editedMetaJson !== undefined && body.editedMetaJson !== null
      ? safeJsonStringify(body.editedMetaJson, "{}")
      : proposal.metaJson;

  const effectiveFlags = [
    ...scanSecrets(finalTitle).map(f => ({ ...f, line: 0 })),
    ...scanSecrets(finalMd),
  ];
  const hasHighRisk = effectiveFlags.some(flag => flag.severity === "high");
  if (hasHighRisk && !confirmHighRiskSecrets) {
    throw new ApiError(409, "检测到高危敏感信息告警，请编辑脱敏或二次确认后再发布", {
      requiresConfirm: true,
      secretScanFlags: effectiveFlags,
    });
  }

  let publishedDoc: DocumentRow;
  if (proposal.targetDocId) {
    const targetDoc = await getDocumentById(env.DB, proposal.targetDocId);
    if (!targetDoc) {
      throw new ApiError(404, "待修订的目标文档不存在或已删除");
    }
    const expectedBaseRevision =
      asOptionalInteger(body.baseRevision, "baseRevision", 1) ?? proposal.baseRevision ?? targetDoc.revision;

    const updateRes = await env.DB
      .prepare(
        `UPDATE documents SET
           docType = 'runbook', title = ?, contentMd = ?, metaJson = ?,
           revision = revision + 1, updatedBy = ?, updatedAt = ?
         WHERE id = ? AND revision = ? AND deletedAt IS NULL`,
      )
      .bind(finalTitle, finalMd, finalMetaJson, member.id, now, targetDoc.id, expectedBaseRevision)
      .run();

    if ((updateRes.meta.changes ?? 0) === 0) {
      const latest = await getDocumentById(env.DB, targetDoc.id);
      throw new ApiError(409, "目标知识库文档版本冲突，请先合并最新内容", {
        conflict: true,
        latest: latest ? sanitizeDocument(latest) : null,
      });
    }

    const updated = await getDocumentById(env.DB, targetDoc.id);
    if (!updated) throw new ApiError(500, "发布知识库修订后读取失败");
    publishedDoc = updated;

    await env.DB
      .prepare(
        `INSERT INTO docRevisions (
          id, docId, revision, title, contentMd, changeSummary, authorId, authorName, createdAt
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      )
      .bind(
        newId("rev"),
        publishedDoc.id,
        publishedDoc.revision,
        publishedDoc.title,
        publishedDoc.contentMd,
        `审核发布提案 ${proposalId}`,
        member.id,
        member.displayName,
        now,
      )
      .run();

    await upsertDocumentFts(env.DB, publishedDoc);
  } else {
    publishedDoc = await createDocument(env.DB, {
      spaceId: proposal.spaceId,
      docType: "runbook",
      title: finalTitle,
      contentMd: finalMd,
      metaJson: finalMetaJson,
      authorId: member.id,
      authorName: member.displayName,
      changeSummary: `审核发布新词条 ${proposalId}`,
    });
  }

  await env.DB
    .prepare(
      `UPDATE kbProposals SET
         status = 'approved', secretScanFlagsJson = ?, reviewedBy = ?, reviewNote = ?,
         publishedDocId = ?, reviewedAt = ?
       WHERE id = ?`,
    )
    .bind(JSON.stringify(effectiveFlags), member.id, reviewNote, publishedDoc.id, now, proposalId)
    .run();

  const updatedProposal = await env.DB.prepare("SELECT * FROM kbProposals WHERE id = ? LIMIT 1").bind(proposalId).first();
  return jsonOk({ proposal: updatedProposal, document: sanitizeDocument(publishedDoc) });
}

// 删除调研：连同全部回复样本（含原始 IP）与受访者附件（R2 对象）一起永久删除，公开链接随即失效。
// 不可恢复，所以只给 owner / admin；关联的洞察报告文档是独立文档，保留不动。
async function handleSurveyDelete(request: Request, env: Env, member: AuthenticatedMember, surveyId: string): Promise<Response> {
  requireRole(member, ["owner", "admin"]);
  const body = await readJsonBody(request);
  const expectedRevision = asOptionalInteger(body.expectedRevision, "expectedRevision", 1);
  const survey = await env.DB.prepare("SELECT * FROM surveys WHERE id = ? LIMIT 1").bind(surveyId).first<SurveyRow>();
  if (!survey) throw new ApiError(404, "调研表不存在");
  if (expectedRevision !== undefined && survey.revision !== expectedRevision) {
    throw new ApiError(409, "调研表已在其他端更新，请刷新后再删除", { conflict: true, latest: survey });
  }

  const attachmentRows = await env.DB
    .prepare(
      "SELECT id, storageKey FROM attachments WHERE ownerType = 'surveyResponse' AND ownerId IN (SELECT id FROM surveyResponses WHERE surveyId = ?)",
    )
    .bind(survey.id)
    .all<{ id: string; storageKey: string }>();
  // 先按版本删调研，回复只在调研确实删掉后才删：版本对不上时两者都不动，不会只删一半。
  const [surveyRes, responsesRes] = await env.DB.batch([
    env.DB.prepare("DELETE FROM surveys WHERE id = ? AND revision = ?").bind(survey.id, survey.revision),
    env.DB
      .prepare("DELETE FROM surveyResponses WHERE surveyId = ? AND NOT EXISTS (SELECT 1 FROM surveys WHERE id = ?)")
      .bind(survey.id, survey.id),
  ]);
  if ((surveyRes?.meta.changes ?? 0) === 0) {
    throw new ApiError(409, "调研表已在其他端更新，请刷新后再删除");
  }
  const attachments = attachmentRows.results ?? [];
  await deleteAttachments(env.DB, env, attachments);
  return jsonOk({
    id: survey.id,
    deleted: true,
    responsesDeleted: responsesRes?.meta.changes ?? 0,
    attachmentsDeleted: attachments.length,
  });
}

async function handleSurveyUpsert(request: Request, env: Env, member: AuthenticatedMember): Promise<Response> {
  requireRole(member, ["owner", "admin", "editor"]);
  const body = await readJsonBody(request);
  const id = asOptionalString(body.id, "id", 100)?.trim();
  const spaceIdOpt = asOptionalString(body.spaceId, "spaceId", 100)?.trim();
  const titleOpt = asOptionalString(body.title, "title", 240)?.trim();
  const introMdOpt = asOptionalString(body.introMd, "introMd", 200_000);
  const introJsonOpt =
    body.introJson !== undefined && body.introJson !== null ? normalizeSurveyIntroJson(body.introJson) : undefined;
  let schemaJsonOpt: string | undefined;
  if (body.schema !== undefined && body.schema !== null) {
    schemaJsonOpt = JSON.stringify(validateSurveySchema(body.schema));
  } else if (body.schemaJson !== undefined && body.schemaJson !== null) {
    const rawSchema =
      typeof body.schemaJson === "string" ? safeJsonParse<unknown>(body.schemaJson, null) : body.schemaJson;
    if (rawSchema === null) {
      throw new ApiError(400, "schemaJson 不是有效 JSON 数组");
    }
    schemaJsonOpt = JSON.stringify(validateSurveySchema(rawSchema));
  }
  const hasPublicSlug = body.publicSlug !== undefined;
  const publicSlugRaw = body.publicSlug === null ? "" : asOptionalString(body.publicSlug, "publicSlug", 64)?.trim();
  const isOpenOpt =
    body.isOpen !== undefined && body.isOpen !== null ? (asBoolean(body.isOpen, "isOpen") ? 1 : 0) : undefined;
  const hasStartsAt = body.startsAt !== undefined;
  const startsAtVal = body.startsAt === null ? null : (asOptionalInteger(body.startsAt, "startsAt", 0) ?? null);
  const hasEndsAt = body.endsAt !== undefined;
  const endsAtVal = body.endsAt === null ? null : (asOptionalInteger(body.endsAt, "endsAt", 0) ?? null);
  const limitPerIpOpt = asOptionalInteger(body.limitPerIp, "limitPerIp", 0, 10_000);
  const privacyNoticeOpt = asOptionalString(body.privacyNotice, "privacyNotice", 1000);
  const allowAttachmentOpt =
    body.allowAttachment !== undefined && body.allowAttachment !== null
      ? (asBoolean(body.allowAttachment, "allowAttachment") ? 1 : 0)
      : undefined;
  const maxFileBytesOpt = asOptionalInteger(body.maxFileBytes, "maxFileBytes", 1024, 50 * 1024 * 1024);
  const turnstileSiteKeyOpt = asOptionalString(body.turnstileSiteKey, "turnstileSiteKey", 120)?.trim();
  const hasLinkedReportDocId = body.linkedReportDocId !== undefined;
  const linkedReportDocIdVal =
    body.linkedReportDocId === null
      ? null
      : (asOptionalString(body.linkedReportDocId, "linkedReportDocId", 100) ?? null);

  if (publicSlugRaw && !slugPattern.test(publicSlugRaw)) {
    throw new ApiError(400, "publicSlug 仅允许 3-64 位字母、数字、下划线或连字符");
  }

  const now = Date.now();
  if (id) {
    const existing = await env.DB.prepare("SELECT * FROM surveys WHERE id = ? LIMIT 1").bind(id).first<SurveyRow>();
    if (existing) {
      const expectedRevision = asInteger(body.expectedRevision, "expectedRevision", 1);
      const nextSlug = hasPublicSlug ? (publicSlugRaw || null) : existing.publicSlug;
      if (nextSlug) {
        const dup = await env.DB
          .prepare("SELECT id FROM surveys WHERE publicSlug = ? AND id != ? LIMIT 1")
          .bind(nextSlug, id)
          .first<{ id: string }>();
        if (dup) throw new ApiError(409, "publicSlug 已被其他调研占用");
      }

      const res = await env.DB
        .prepare(
          `UPDATE surveys SET
             spaceId = ?, title = ?, introMd = ?, introJson = ?, schemaJson = ?,
             publicSlug = ?, isOpen = ?, startsAt = ?, endsAt = ?, limitPerIp = ?,
             privacyNotice = ?, allowAttachment = ?, maxFileBytes = ?, turnstileSiteKey = ?,
             linkedReportDocId = ?, revision = revision + 1, updatedAt = ?
           WHERE id = ? AND revision = ?`,
        )
        .bind(
          spaceIdOpt || existing.spaceId,
          titleOpt || existing.title,
          introMdOpt ?? existing.introMd,
          introJsonOpt ?? existing.introJson,
          schemaJsonOpt ?? existing.schemaJson,
          nextSlug,
          isOpenOpt ?? existing.isOpen,
          hasStartsAt ? startsAtVal : existing.startsAt,
          hasEndsAt ? endsAtVal : existing.endsAt,
          limitPerIpOpt ?? existing.limitPerIp,
          privacyNoticeOpt ?? existing.privacyNotice,
          allowAttachmentOpt ?? existing.allowAttachment,
          maxFileBytesOpt ?? existing.maxFileBytes,
          turnstileSiteKeyOpt ?? existing.turnstileSiteKey,
          hasLinkedReportDocId ? linkedReportDocIdVal : existing.linkedReportDocId,
          now,
          id,
          expectedRevision,
        )
        .run();

      if ((res.meta.changes ?? 0) === 0) {
        const latest = await env.DB.prepare("SELECT * FROM surveys WHERE id = ? LIMIT 1").bind(id).first<SurveyRow>();
        throw new ApiError(409, "调研表版本冲突，请刷新后重试", { conflict: true, latest });
      }

      const updated = await env.DB.prepare("SELECT * FROM surveys WHERE id = ? LIMIT 1").bind(id).first<SurveyRow>();
      return jsonOk(updated);
    }
  }

  const spaceId = spaceIdOpt || asNonEmptyString(body.spaceId, "spaceId", 100);
  const title = titleOpt || asNonEmptyString(body.title, "title", 240);
  const introMd = introMdOpt ?? "";
  const introJson = introJsonOpt ?? "{}";
  const schemaJson = schemaJsonOpt ?? "[]";
  const isOpen = isOpenOpt ?? 0;
  const startsAt = startsAtVal;
  const endsAt = endsAtVal;
  const limitPerIp = limitPerIpOpt ?? 3;
  const privacyNotice =
    privacyNoticeOpt ?? "本调研为匿名提交，系统仅记录提交来源 IP 用于防刷与去重保护。";
  const allowAttachment = allowAttachmentOpt ?? 0;
  const maxFileBytes = maxFileBytesOpt ?? 5_242_880;
  const turnstileSiteKey = turnstileSiteKeyOpt ?? "";
  const linkedReportDocId = linkedReportDocIdVal;

  await ensureSpaceExists(env.DB, spaceId);
  const newSurveyId = id || newId("srv");
  const slug = publicSlugRaw || null;
  if (slug) {
    const dup = await env.DB
      .prepare("SELECT id FROM surveys WHERE publicSlug = ? LIMIT 1")
      .bind(slug)
      .first<{ id: string }>();
    if (dup) throw new ApiError(409, "publicSlug 已被其他调研占用");
  }

  await env.DB
    .prepare(
      `INSERT INTO surveys (
        id, spaceId, title, introMd, introJson, schemaJson, publicSlug, isOpen,
        startsAt, endsAt, limitPerIp, privacyNotice, allowAttachment, maxFileBytes,
        turnstileSiteKey, linkedReportDocId, revision, updatedAt, createdAt
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?)`,
    )
    .bind(
      newSurveyId,
      spaceId,
      title,
      introMd,
      introJson,
      schemaJson,
      slug,
      isOpen,
      startsAt,
      endsAt,
      limitPerIp,
      privacyNotice,
      allowAttachment,
      maxFileBytes,
      turnstileSiteKey,
      linkedReportDocId,
      now,
      now,
    )
    .run();

  const created = await env.DB.prepare("SELECT * FROM surveys WHERE id = ? LIMIT 1").bind(newSurveyId).first<SurveyRow>();
  return jsonOk(created, 201);
}

async function handleAttachmentUpload(request: Request, env: Env, member: AuthenticatedMember): Promise<Response> {
  requireRole(member, ["owner", "admin", "editor"]);
  const contentType = request.headers.get("Content-Type") ?? "";
  if (!contentType.includes("multipart/form-data")) {
    throw new ApiError(400, "请使用 multipart/form-data 上传附件");
  }
  const formData = await request.formData();
  const fileEntry = formData.get("file");
  if (!fileEntry || typeof fileEntry === "string") {
    throw new ApiError(400, "缺少 file 字段");
  }
  const spaceId = asNonEmptyString(formData.get("spaceId"), "spaceId", 100);
  const ownerType = asOneOf(formData.get("ownerType"), attachmentOwnerTypes, "ownerType") as AttachmentOwnerType;
  const ownerId = asNonEmptyString(formData.get("ownerId"), "ownerId", 100);

  await ensureSpaceExists(env.DB, spaceId);
  const record = await uploadAttachment(env.DB, env, {
    spaceId,
    ownerType,
    ownerId,
    file: fileEntry,
    maxBytes: maxAdminAttachmentBytes,
    createdBy: member.id,
  });
  return jsonOk(record, 201);
}

async function handleExport(env: Env, actor: AuthenticatedMember): Promise<Response> {
  requireRole(actor, ["owner", "admin"]);
  const [meta, spaces, documents, docRevisions, kbProposals, todos, surveys, surveyResponses, attachments] =
    await Promise.all([
      readMetaMap(env.DB),
      env.DB.prepare("SELECT * FROM spaces ORDER BY sortOrder ASC, createdAt ASC").all(),
      env.DB.prepare("SELECT * FROM documents WHERE deletedAt IS NULL ORDER BY createdAt ASC").all(),
      env.DB.prepare("SELECT * FROM docRevisions ORDER BY createdAt ASC").all(),
      env.DB.prepare("SELECT * FROM kbProposals ORDER BY createdAt ASC").all(),
      env.DB.prepare("SELECT * FROM todos ORDER BY createdAt ASC").all(),
      env.DB.prepare("SELECT * FROM surveys ORDER BY createdAt ASC").all(),
      env.DB.prepare("SELECT * FROM surveyResponses ORDER BY submittedAt ASC").all(),
      env.DB.prepare("SELECT * FROM attachments ORDER BY createdAt ASC").all(),
    ]);

  return jsonOk({
    exportVersion: 1,
    exportedAt: Date.now(),
    workspaceId: meta.get("workspaceId") ?? null,
    name: meta.get("name") ?? null,
    schemaVersion: Number(meta.get("schemaVersion") ?? "1") || 1,
    spaces: spaces.results,
    documents: documents.results,
    docRevisions: docRevisions.results,
    kbProposals: kbProposals.results,
    todos: todos.results,
    surveys: surveys.results,
    surveyResponses: surveyResponses.results,
    attachments: attachments.results,
  });
}

function toJsonColumnText(primary: unknown, secondary: unknown, fallback: string): string {
  const candidate = primary !== undefined && primary !== null ? primary : secondary;
  return safeJsonStringify(candidate, fallback);
}

function toSqliteIntBool(primary: unknown, secondary: unknown, fallback: number): number {
  const candidate = primary !== undefined && primary !== null ? primary : secondary;
  if (typeof candidate === "boolean") return candidate ? 1 : 0;
  if (typeof candidate === "number" && Number.isFinite(candidate)) return candidate !== 0 ? 1 : 0;
  return fallback;
}

async function handleImport(request: Request, env: Env, actor: AuthenticatedMember): Promise<Response> {
  requireRole(actor, ["owner", "admin"]);
  const body = await readJsonBody(request, 10 * 1024 * 1024);

  const spaces = Array.isArray(body.spaces) ? (body.spaces as Record<string, unknown>[]) : [];
  const documents = Array.isArray(body.documents) ? (body.documents as Record<string, unknown>[]) : [];
  const docRevisions = Array.isArray(body.docRevisions) ? (body.docRevisions as Record<string, unknown>[]) : [];
  const kbProposals = Array.isArray(body.kbProposals) ? (body.kbProposals as Record<string, unknown>[]) : [];
  const todos = Array.isArray(body.todos) ? (body.todos as Record<string, unknown>[]) : [];
  const surveys = Array.isArray(body.surveys) ? (body.surveys as Record<string, unknown>[]) : [];
  const surveyResponses = Array.isArray(body.surveyResponses) ? (body.surveyResponses as Record<string, unknown>[]) : [];
  const attachments = Array.isArray(body.attachments) ? (body.attachments as Record<string, unknown>[]) : [];

  for (const sp of spaces) {
    await env.DB
      .prepare(
        `INSERT INTO spaces (id, name, kind, description, sortOrder, createdAt)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, kind = excluded.kind, description = excluded.description, sortOrder = excluded.sortOrder`,
      )
      .bind(sp.id, sp.name, sp.kind, sp.description ?? "", sp.sortOrder ?? 0, sp.createdAt ?? Date.now())
      .run();
  }

  for (const doc of documents) {
    const contentJsonStr = toJsonColumnText(doc.contentJson, undefined, "{}");
    const metaJsonStr = toJsonColumnText(doc.metaJson, doc.meta, "{}");
    const publicConfigJsonStr = toJsonColumnText(doc.publicConfigJson, doc.publicConfig, "{}");
    const docRow: DocumentRow = {
      id: String(doc.id ?? ""),
      spaceId: String(doc.spaceId ?? "sp-docs"),
      parentId: typeof doc.parentId === "string" ? doc.parentId : null,
      docType: (doc.docType === "runbook" ? "runbook" : "doc"),
      title: String(doc.title ?? ""),
      contentMd: typeof doc.contentMd === "string" ? doc.contentMd : "",
      contentJson: contentJsonStr,
      revision: typeof doc.revision === "number" ? doc.revision : 1,
      metaJson: metaJsonStr,
      publicSlug: typeof doc.publicSlug === "string" ? doc.publicSlug : null,
      publicConfigJson: publicConfigJsonStr,
      updatedBy: typeof doc.updatedBy === "string" ? doc.updatedBy : actor.id,
      updatedAt: typeof doc.updatedAt === "number" ? doc.updatedAt : Date.now(),
      createdAt: typeof doc.createdAt === "number" && doc.createdAt > 0
        ? doc.createdAt
        : (typeof doc.updatedAt === "number" ? doc.updatedAt : Date.now()),
      deletedAt: typeof doc.deletedAt === "number" ? doc.deletedAt : null,
    };
    await env.DB
      .prepare(
        `INSERT INTO documents (
          id, spaceId, parentId, docType, title, contentMd, contentJson, revision, metaJson,
          publicSlug, publicConfigJson, updatedBy, updatedAt, createdAt, deletedAt
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(id) DO UPDATE SET
          spaceId = excluded.spaceId, parentId = excluded.parentId, docType = excluded.docType,
          title = excluded.title, contentMd = excluded.contentMd, contentJson = excluded.contentJson,
          revision = excluded.revision, metaJson = excluded.metaJson, publicSlug = excluded.publicSlug,
          publicConfigJson = excluded.publicConfigJson, updatedBy = excluded.updatedBy,
          updatedAt = excluded.updatedAt, deletedAt = excluded.deletedAt`,
      )
      .bind(
        docRow.id,
        docRow.spaceId,
        docRow.parentId,
        docRow.docType,
        docRow.title,
        docRow.contentMd,
        docRow.contentJson,
        docRow.revision,
        docRow.metaJson,
        docRow.publicSlug,
        docRow.publicConfigJson,
        docRow.updatedBy,
        docRow.updatedAt,
        docRow.createdAt,
        docRow.deletedAt,
      )
      .run();

    if (!docRow.deletedAt) {
      await upsertDocumentFts(env.DB, docRow);
    }
  }

  for (const rev of docRevisions) {
    await env.DB
      .prepare(
        `INSERT OR IGNORE INTO docRevisions (
          id, docId, revision, title, contentMd, changeSummary, authorId, authorName, createdAt
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      )
      .bind(
        rev.id,
        rev.docId,
        rev.revision,
        rev.title,
        rev.contentMd ?? "",
        rev.changeSummary ?? "",
        rev.authorId ?? actor.id,
        rev.authorName ?? "",
        rev.createdAt ?? Date.now(),
      )
      .run();
  }

  for (const prop of kbProposals) {
    const metaJsonStr = toJsonColumnText(prop.metaJson, prop.meta, "{}");
    const flagsJsonStr = toJsonColumnText(prop.secretScanFlagsJson, prop.secretScanFlags, "[]");
    await env.DB
      .prepare(
        `INSERT OR IGNORE INTO kbProposals (
          id, spaceId, targetDocId, baseRevision, proposedTitle, proposedMd, metaJson,
          sourceKind, sourceDetail, secretScanFlagsJson, status, submittedBy,
          reviewedBy, reviewNote, publishedDocId, createdAt, reviewedAt
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      )
      .bind(
        prop.id,
        prop.spaceId ?? "sp-ops-kb",
        prop.targetDocId ?? null,
        prop.baseRevision ?? null,
        prop.proposedTitle,
        prop.proposedMd ?? "",
        metaJsonStr,
        prop.sourceKind ?? "manual",
        prop.sourceDetail ?? "",
        flagsJsonStr,
        prop.status ?? "pending",
        prop.submittedBy ?? actor.id,
        prop.reviewedBy ?? null,
        prop.reviewNote ?? "",
        prop.publishedDocId ?? null,
        prop.createdAt ?? Date.now(),
        prop.reviewedAt ?? null,
      )
      .run();
  }

  for (const todo of todos) {
    const tagsJsonStr = toJsonColumnText(todo.tagsJson, todo.tags, "[]");
    await env.DB
      .prepare(
        `INSERT INTO todos (
          id, spaceId, title, bodyMd, status, priority, assigneeId, assigneeName,
          tagsJson, dueAt, linkedDocId, revision, sortOrder, updatedBy, updatedAt, createdAt
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(id) DO UPDATE SET
          title = excluded.title, bodyMd = excluded.bodyMd, status = excluded.status,
          priority = excluded.priority, assigneeId = excluded.assigneeId, assigneeName = excluded.assigneeName,
          tagsJson = excluded.tagsJson, dueAt = excluded.dueAt, linkedDocId = excluded.linkedDocId,
          revision = excluded.revision, sortOrder = excluded.sortOrder, updatedBy = excluded.updatedBy,
          updatedAt = excluded.updatedAt`,
      )
      .bind(
        todo.id,
        todo.spaceId ?? "sp-general",
        todo.title,
        todo.bodyMd ?? "",
        todo.status ?? "todo",
        todo.priority ?? "medium",
        todo.assigneeId ?? null,
        todo.assigneeName ?? "",
        tagsJsonStr,
        todo.dueAt ?? null,
        todo.linkedDocId ?? null,
        todo.revision ?? 1,
        todo.sortOrder ?? 0,
        todo.updatedBy ?? actor.id,
        todo.updatedAt ?? Date.now(),
        typeof todo.createdAt === "number" && todo.createdAt > 0 ? todo.createdAt : (todo.updatedAt ?? Date.now()),
      )
      .run();
  }

  for (const srv of surveys) {
    const introJsonStr = toJsonColumnText(srv.introJson, undefined, "{}");
    const schemaJsonStr = toJsonColumnText(srv.schemaJson, srv.fields ?? srv.schema, "[]");
    const isOpenInt = toSqliteIntBool(srv.isOpen, undefined, 1);
    const allowAttInt = toSqliteIntBool(srv.allowAttachment, undefined, 0);
    const nowMs = Date.now();
    await env.DB
      .prepare(
        `INSERT INTO surveys (
          id, spaceId, title, introMd, introJson, schemaJson, publicSlug, isOpen,
          startsAt, endsAt, limitPerIp, privacyNotice, allowAttachment, maxFileBytes,
          turnstileSiteKey, linkedReportDocId, revision, updatedAt, createdAt
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(id) DO UPDATE SET
          title = excluded.title, introMd = excluded.introMd, introJson = excluded.introJson,
          schemaJson = excluded.schemaJson, publicSlug = excluded.publicSlug, isOpen = excluded.isOpen,
          startsAt = excluded.startsAt, endsAt = excluded.endsAt, limitPerIp = excluded.limitPerIp,
          privacyNotice = excluded.privacyNotice, allowAttachment = excluded.allowAttachment,
          maxFileBytes = excluded.maxFileBytes, turnstileSiteKey = excluded.turnstileSiteKey,
          linkedReportDocId = excluded.linkedReportDocId, revision = excluded.revision, updatedAt = excluded.updatedAt`,
      )
      .bind(
        srv.id,
        srv.spaceId ?? "sp-research",
        srv.title,
        srv.introMd ?? "",
        introJsonStr,
        schemaJsonStr,
        srv.publicSlug ?? null,
        isOpenInt,
        srv.startsAt ?? null,
        srv.endsAt ?? null,
        srv.limitPerIp ?? 3,
        srv.privacyNotice ?? "",
        allowAttInt,
        srv.maxFileBytes ?? 5_242_880,
        srv.turnstileSiteKey ?? "",
        srv.linkedReportDocId ?? null,
        srv.revision ?? 1,
        typeof srv.updatedAt === "number" && srv.updatedAt > 0 ? srv.updatedAt : nowMs,
        typeof srv.createdAt === "number" && srv.createdAt > 0 ? srv.createdAt : nowMs,
      )
      .run();
  }

  for (const resp of surveyResponses) {
    const answersJsonStr = toJsonColumnText(resp.answersJson, resp.answers, "{}");
    const isInvalidInt = toSqliteIntBool(resp.isInvalid, resp.flaggedInvalid, 0);
    await env.DB
      .prepare(
        `INSERT OR IGNORE INTO surveyResponses (
          id, surveyId, answersJson, isInvalid, submitterIp, submitterIpHash,
          submitterCountry, userAgent, submittedAt
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      )
      .bind(
        resp.id,
        resp.surveyId,
        answersJsonStr,
        isInvalidInt,
        resp.submitterIp ?? "",
        resp.submitterIpHash ?? "",
        resp.submitterCountry ?? "",
        resp.userAgent ?? "",
        resp.submittedAt ?? Date.now(),
      )
      .run();
  }

  for (const att of attachments) {
    await env.DB
      .prepare(
        `INSERT OR IGNORE INTO attachments (
          id, spaceId, ownerType, ownerId, fileName, mime, sizeBytes, sha256, storageKey, createdBy, createdAt
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      )
      .bind(
        att.id,
        att.spaceId,
        att.ownerType,
        att.ownerId,
        att.fileName,
        att.mime,
        att.sizeBytes,
        att.sha256,
        att.storageKey,
        att.createdBy ?? "",
        att.createdAt ?? Date.now(),
      )
      .run();
  }

  return jsonOk({
    imported: {
      spaces: spaces.length,
      documents: documents.length,
      docRevisions: docRevisions.length,
      kbProposals: kbProposals.length,
      todos: todos.length,
      surveys: surveys.length,
      surveyResponses: surveyResponses.length,
      attachments: attachments.length,
    },
  });
}

export async function handleApiV1(request: Request, env: Env, url: URL): Promise<Response> {
  const path = url.pathname;
  const method = request.method;

  if (path === "/api/v1/invites/accept" && method === "POST") {
    return handleAcceptInvite(request, env);
  }

  const member = await authenticateMember(request, env.DB);

  if (path === "/api/v1/overview" && method === "GET") {
    return handleOverview(env, member);
  }

  if (path === "/api/v1/members" && method === "GET") {
    const rows = await env.DB
      .prepare("SELECT id, displayName, role, status, createdAt FROM members ORDER BY createdAt ASC")
      .all<PublicMemberRow>();
    return jsonOk({ members: rows.results });
  }

  if (path === "/api/v1/members/update" && method === "POST") {
    return handleMemberUpdate(request, env, member);
  }

  if (path === "/api/v1/invites" && method === "GET") {
    requireRole(member, ["owner", "admin"]);
    const rows = await env.DB
      .prepare("SELECT id, role, createdBy, expiresAt, maxUses, usedCount, revokedAt, createdAt FROM invites ORDER BY createdAt DESC")
      .all();
    return jsonOk({ invites: rows.results });
  }

  if (path === "/api/v1/invites/create" && method === "POST") {
    requireRole(member, ["owner", "admin"]);
    const body = await readJsonBody(request);
    const role = asOneOf(body.role, inviteRoles, "role");
    if (member.role !== "owner" && role === "admin") {
      throw new ApiError(403, "仅 owner 可创建 admin 邀请码");
    }
    const expiresInHours = asOptionalInteger(body.expiresInHours, "expiresInHours", 1, 24 * 365) ?? 72;
    const maxUses = asOptionalInteger(body.maxUses, "maxUses", 1, 1000) ?? 1;
    const now = Date.now();
    const expiresAt = now + expiresInHours * 3600 * 1000;
    const id = newId("inv");
    const code = randomToken("coda_ws_inv_", 24);
    const codeHash = await sha256Hex(code);

    await env.DB
      .prepare(
        "INSERT INTO invites (id, codeHash, role, createdBy, expiresAt, maxUses, usedCount, revokedAt, createdAt) VALUES (?, ?, ?, ?, ?, ?, 0, NULL, ?)",
      )
      .bind(id, codeHash, role, member.id, expiresAt, maxUses, now)
      .run();

    return jsonOk(
      {
        invite: { id, role, createdBy: member.id, expiresAt, maxUses, usedCount: 0, revokedAt: null, createdAt: now },
        code,
      },
      201,
    );
  }

  if (path === "/api/v1/invites/revoke" && method === "POST") {
    requireRole(member, ["owner", "admin"]);
    const body = await readJsonBody(request);
    const id = asNonEmptyString(body.id, "id", 100);
    const res = await env.DB
      .prepare("UPDATE invites SET revokedAt = ? WHERE id = ? AND revokedAt IS NULL")
      .bind(Date.now(), id)
      .run();
    if ((res.meta.changes ?? 0) === 0) {
      throw new ApiError(404, "邀请码不存在或已吊销");
    }
    return jsonOk({ id, revoked: true });
  }

  if (path === "/api/v1/agentTokens" && method === "GET") {
    requireRole(member, ["owner", "admin"]);
    const rows = await env.DB
      .prepare("SELECT id, name, scopesJson, createdBy, lastUsedAt, revokedAt, createdAt FROM agentTokens ORDER BY createdAt DESC")
      .all();
    return jsonOk({ agentTokens: rows.results });
  }

  if (path === "/api/v1/agentTokens/create" && method === "POST") {
    requireRole(member, ["owner", "admin"]);
    const body = await readJsonBody(request);
    const name = asNonEmptyString(body.name, "name", 100);
    const scopes = filterAllowedAgentScopes(body.scopes);
    const now = Date.now();
    const id = newId("agt");
    const token = randomToken("coda_ws_agent_", 32);
    const tokenHash = await sha256Hex(token);
    const scopesJson = JSON.stringify(scopes);

    await env.DB
      .prepare(
        "INSERT INTO agentTokens (id, name, tokenHash, scopesJson, createdBy, lastUsedAt, revokedAt, createdAt) VALUES (?, ?, ?, ?, ?, NULL, NULL, ?)",
      )
      .bind(id, name, tokenHash, scopesJson, member.id, now)
      .run();

    return jsonOk(
      {
        agentToken: { id, name, scopes, createdBy: member.id, lastUsedAt: null, revokedAt: null, createdAt: now },
        token,
      },
      201,
    );
  }

  if (path === "/api/v1/agentTokens/revoke" && method === "POST") {
    requireRole(member, ["owner", "admin"]);
    const body = await readJsonBody(request);
    const id = asNonEmptyString(body.id, "id", 100);
    const res = await env.DB
      .prepare("UPDATE agentTokens SET revokedAt = ? WHERE id = ? AND revokedAt IS NULL")
      .bind(Date.now(), id)
      .run();
    if ((res.meta.changes ?? 0) === 0) {
      throw new ApiError(404, "Agent Token 不存在或已吊销");
    }
    return jsonOk({ id, revoked: true });
  }

  if (path === "/api/v1/spaces" && method === "GET") {
    const rows = await env.DB.prepare("SELECT * FROM spaces ORDER BY sortOrder ASC, createdAt ASC").all();
    return jsonOk({ spaces: rows.results });
  }

  if (path === "/api/v1/spaces/upsert" && method === "POST") {
    requireRole(member, ["owner", "admin"]);
    const body = await readJsonBody(request);
    const id = asOptionalString(body.id, "id", 100)?.trim() || newId("sp");
    const name = asNonEmptyString(body.name, "name", 120);
    const kind = asOneOf(body.kind, spaceKinds, "kind") as SpaceKind;
    const description = asOptionalString(body.description, "description", 500) ?? "";
    const sortOrder = asOptionalInteger(body.sortOrder, "sortOrder", 0, 10_000) ?? 10;
    const now = Date.now();

    await env.DB
      .prepare(
        `INSERT INTO spaces (id, name, kind, description, sortOrder, createdAt)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, kind = excluded.kind, description = excluded.description, sortOrder = excluded.sortOrder`,
      )
      .bind(id, name, kind, description, sortOrder, now)
      .run();

    const space = await env.DB.prepare("SELECT * FROM spaces WHERE id = ? LIMIT 1").bind(id).first();
    return jsonOk({ space });
  }

  if (path === "/api/v1/docs" && method === "GET") {
    const spaceId = url.searchParams.get("spaceId")?.trim() || undefined;
    const docType = url.searchParams.get("docType")?.trim() || undefined;
    const parentId = url.searchParams.get("parentId")?.trim() || undefined;
    const includeDeleted = url.searchParams.get("includeDeleted") === "true";

    const clauses: string[] = [];
    const bindings: unknown[] = [];
    if (!includeDeleted) clauses.push("deletedAt IS NULL");
    if (spaceId) {
      clauses.push("spaceId = ?");
      bindings.push(spaceId);
    }
    if (docType) {
      clauses.push("docType = ?");
      bindings.push(docType);
    }
    if (parentId) {
      clauses.push("parentId = ?");
      bindings.push(parentId);
    }
    const whereSql = clauses.length > 0 ? `WHERE ${clauses.join(" AND ")}` : "";
    const rows = await env.DB
      .prepare(`SELECT * FROM documents ${whereSql} ORDER BY updatedAt DESC LIMIT 300`)
      .bind(...bindings)
      .all<DocumentRow>();
    return jsonOk({ docs: rows.results.map(sanitizeDocument) });
  }

  if (path === "/api/v1/docs/create" && method === "POST") {
    requireRole(member, ["owner", "admin", "editor"]);
    const body = await readJsonBody(request);
    const spaceId = asNonEmptyString(body.spaceId, "spaceId", 100);
    const parentId = body.parentId === null ? null : asOptionalString(body.parentId, "parentId", 100);
    const docType = (body.docType !== undefined ? asOneOf(body.docType, docTypes, "docType") : "doc") as DocType;
    const title = asNonEmptyString(body.title, "title", 240);
    const contentMd = asOptionalString(body.contentMd, "contentMd", 1_500_000) ?? "";
    const changeSummary = asOptionalString(body.changeSummary, "changeSummary", 200);

    const doc = await createDocument(env.DB, {
      spaceId,
      parentId,
      docType,
      title,
      contentMd,
      contentJson: body.contentJson,
      metaJson: body.metaJson,
      authorId: member.id,
      authorName: member.displayName,
      changeSummary,
    });
    return jsonOk(sanitizeDocument(doc), 201);
  }

  let params: string[] | null;
  if ((params = matchPath(path, /^\/api\/v1\/docs\/([^/]+)$/)) && method === "GET") {
    const doc = await getDocumentById(env.DB, params[0]!);
    if (!doc) throw new ApiError(404, "文档不存在");
    const lock = await getActiveDocLock(env.DB, doc.id);
    return jsonOk({ ...sanitizeDocument(doc), lock });
  }
  if ((params = matchPath(path, /^\/api\/v1\/docs\/([^/]+)\/save$/)) && method === "POST") {
    return handleDocSave(request, env, member, params[0]!);
  }
  if ((params = matchPath(path, /^\/api\/v1\/docs\/([^/]+)\/delete$/)) && method === "POST") {
    return handleDocDelete(request, env, member, params[0]!);
  }
  if ((params = matchPath(path, /^\/api\/v1\/docs\/([^/]+)\/lock$/)) && method === "POST") {
    return handleDocLock(request, env, member, params[0]!);
  }
  if ((params = matchPath(path, /^\/api\/v1\/docs\/([^/]+)\/unlock$/)) && method === "POST") {
    return handleDocUnlock(env, member, params[0]!);
  }
  if ((params = matchPath(path, /^\/api\/v1\/docs\/([^/]+)\/revisions$/)) && method === "GET") {
    const doc = await getDocumentById(env.DB, params[0]!);
    if (!doc) throw new ApiError(404, "文档不存在");
    const rows = await env.DB
      .prepare("SELECT * FROM docRevisions WHERE docId = ? ORDER BY revision DESC LIMIT 100")
      .bind(doc.id)
      .all();
    return jsonOk({ revisions: rows.results });
  }
  if ((params = matchPath(path, /^\/api\/v1\/docs\/([^/]+)\/restore$/)) && method === "POST") {
    return handleDocRestore(request, env, member, params[0]!);
  }
  if ((params = matchPath(path, /^\/api\/v1\/docs\/([^/]+)\/share$/)) && method === "POST") {
    return handleDocShare(request, env, member, params[0]!);
  }
  if ((params = matchPath(path, /^\/api\/v1\/docs\/([^/]+)\/verify$/)) && method === "POST") {
    return handleDocVerify(request, env, member, params[0]!);
  }

  if (path === "/api/v1/search" && method === "GET") {
    const q = url.searchParams.get("q") ?? "";
    const spaceId = url.searchParams.get("spaceId")?.trim() || undefined;
    const limitRaw = Number(url.searchParams.get("limit") ?? "20");
    const result = await searchWorkspace(env.DB, {
      q,
      spaceId,
      limit: Number.isFinite(limitRaw) ? limitRaw : 20,
    });
    return jsonOk(result);
  }

  if (path === "/api/v1/kb/search" && method === "GET") {
    const q = url.searchParams.get("q") ?? undefined;
    const serviceName = url.searchParams.get("serviceName") ?? undefined;
    const environment = url.searchParams.get("environment") ?? undefined;
    const tag = url.searchParams.get("tag") ?? undefined;
    const limitRaw = Number(url.searchParams.get("limit") ?? "20");
    const runbooks = await searchKbRunbooks(env.DB, {
      q,
      serviceName,
      environment,
      tag,
      limit: Number.isFinite(limitRaw) ? limitRaw : 20,
    });
    return jsonOk({ runbooks });
  }

  if (path === "/api/v1/kb/proposals" && method === "GET") {
    const status = url.searchParams.get("status")?.trim() || undefined;
    const spaceId = url.searchParams.get("spaceId")?.trim() || undefined;
    const clauses: string[] = [];
    const bindings: unknown[] = [];
    if (status) {
      clauses.push("status = ?");
      bindings.push(status);
    }
    if (spaceId) {
      clauses.push("spaceId = ?");
      bindings.push(spaceId);
    }
    const whereSql = clauses.length > 0 ? `WHERE ${clauses.join(" AND ")}` : "";
    const rows = await env.DB
      .prepare(`SELECT * FROM kbProposals ${whereSql} ORDER BY createdAt DESC LIMIT 200`)
      .bind(...bindings)
      .all<KbProposalRow>();
    return jsonOk({ proposals: rows.results });
  }

  if (path === "/api/v1/kb/propose" && method === "POST") {
    requireRole(member, ["owner", "admin", "editor"]);
    const body = await readJsonBody(request);
    const spaceId = asNonEmptyString(body.spaceId, "spaceId", 100);
    const targetDocId = body.targetDocId === null ? null : asOptionalString(body.targetDocId, "targetDocId", 100);
    const baseRevision = asOptionalInteger(body.baseRevision, "baseRevision", 1);
    const proposedTitle = asNonEmptyString(body.proposedTitle, "proposedTitle", 240);
    const proposedMd = asNonEmptyString(body.proposedMd, "proposedMd", 1_500_000);
    const sourceKind = (body.sourceKind !== undefined
      ? asOneOf(body.sourceKind, sourceKinds, "sourceKind")
      : "manual") as ProposalSourceKind;
    const sourceDetail = asOptionalString(body.sourceDetail, "sourceDetail", 300) ?? "";

    const result = await proposeKbEntry(env.DB, {
      spaceId,
      targetDocId,
      baseRevision,
      proposedTitle,
      proposedMd,
      metaJson: body.metaJson,
      sourceKind,
      sourceDetail,
      submittedBy: member.id,
    });
    return jsonOk(result, 201);
  }

  if ((params = matchPath(path, /^\/api\/v1\/kb\/proposals\/([^/]+)\/review$/)) && method === "POST") {
    return handleKbProposalReview(request, env, member, params[0]!);
  }

  if (path === "/api/v1/todos" && method === "GET") {
    const spaceId = url.searchParams.get("spaceId")?.trim() || undefined;
    const statusParam = url.searchParams.get("status")?.trim();
    const status = statusParam ? (asOneOf(statusParam, todoStatuses, "status") as TodoStatus) : undefined;
    const assigneeId = url.searchParams.get("assigneeId")?.trim() || undefined;
    const tag = url.searchParams.get("tag")?.trim() || undefined;
    const todos = await listTodos(env.DB, { spaceId, status, assigneeId, tag });
    return jsonOk({ todos });
  }

  if (path === "/api/v1/todos/upsert" && method === "POST") {
    requireRole(member, ["owner", "admin", "editor"]);
    const body = await readJsonBody(request);
    const todo = await upsertTodo(env.DB, {
      id: asOptionalString(body.id, "id", 100)?.trim(),
      spaceId: asOptionalString(body.spaceId, "spaceId", 100)?.trim(),
      title: asOptionalString(body.title, "title", 240)?.trim(),
      bodyMd: asOptionalString(body.bodyMd, "bodyMd", 100_000),
      status:
        body.status !== undefined && body.status !== null
          ? (asOneOf(body.status, todoStatuses, "status") as TodoStatus)
          : undefined,
      priority:
        body.priority !== undefined && body.priority !== null
          ? (asOneOf(body.priority, todoPriorities, "priority") as TodoPriority)
          : undefined,
      assigneeId:
        body.assigneeId === null
          ? null
          : body.assigneeId !== undefined
            ? (asOptionalString(body.assigneeId, "assigneeId", 100)?.trim() || null)
            : undefined,
      assigneeName: body.assigneeName === null ? "" : asOptionalString(body.assigneeName, "assigneeName", 80),
      tags:
        body.tags !== undefined && body.tags !== null
          ? body.tags
          : body.tagsJson !== null
            ? body.tagsJson
            : undefined,
      dueAt: body.dueAt === null ? null : asOptionalInteger(body.dueAt, "dueAt", 0),
      linkedDocId:
        body.linkedDocId === null
          ? null
          : body.linkedDocId !== undefined
            ? (asOptionalString(body.linkedDocId, "linkedDocId", 100)?.trim() || null)
            : undefined,
      sortOrder: asOptionalInteger(body.sortOrder, "sortOrder", -1_000_000, 1_000_000),
      expectedRevision: asOptionalInteger(body.expectedRevision, "expectedRevision", 1),
      updatedBy: member.id,
    });
    return jsonOk(todo);
  }

  if ((params = matchPath(path, /^\/api\/v1\/todos\/([^/]+)\/delete$/)) && method === "POST") {
    requireRole(member, ["owner", "admin", "editor"]);
    const res = await env.DB.prepare("DELETE FROM todos WHERE id = ?").bind(params[0]!).run();
    if ((res.meta.changes ?? 0) === 0) {
      throw new ApiError(404, "TODO 不存在");
    }
    return jsonOk({ id: params[0]!, deleted: true });
  }

  if (path === "/api/v1/surveys" && method === "GET") {
    const spaceId = url.searchParams.get("spaceId")?.trim() || undefined;
    const rows = spaceId
      ? await env.DB.prepare("SELECT * FROM surveys WHERE spaceId = ? ORDER BY updatedAt DESC LIMIT 200").bind(spaceId).all()
      : await env.DB.prepare("SELECT * FROM surveys ORDER BY updatedAt DESC LIMIT 200").all();
    return jsonOk({ surveys: rows.results });
  }

  if (path === "/api/v1/surveys/upsert" && method === "POST") {
    return handleSurveyUpsert(request, env, member);
  }

  if ((params = matchPath(path, /^\/api\/v1\/surveys\/([^/]+)\/delete$/)) && method === "POST") {
    return handleSurveyDelete(request, env, member, params[0]!);
  }

  if ((params = matchPath(path, /^\/api\/v1\/surveys\/([^/]+)$/)) && method === "GET") {
    const survey = await env.DB.prepare("SELECT * FROM surveys WHERE id = ? LIMIT 1").bind(params[0]!).first<SurveyRow>();
    if (!survey) throw new ApiError(404, "调研表不存在");
    const countRow = await env.DB
      .prepare("SELECT COUNT(*) AS cnt FROM surveyResponses WHERE surveyId = ?")
      .bind(survey.id)
      .first<{ cnt: number }>();
    return jsonOk({ ...survey, responseCount: countRow?.cnt ?? 0 });
  }

  if ((params = matchPath(path, /^\/api\/v1\/surveys\/([^/]+)\/responses$/)) && method === "GET") {
    const survey = await env.DB.prepare("SELECT id FROM surveys WHERE id = ? LIMIT 1").bind(params[0]!).first();
    if (!survey) throw new ApiError(404, "调研表不存在");
    const rows = await env.DB
      .prepare("SELECT * FROM surveyResponses WHERE surveyId = ? ORDER BY submittedAt DESC LIMIT 1000")
      .bind(params[0]!)
      .all();
    return jsonOk({ responses: rows.results });
  }

  if ((params = matchPath(path, /^\/api\/v1\/surveys\/([^/]+)\/responses\/([^/]+)\/validity$/)) && method === "POST") {
    requireRole(member, ["owner", "admin", "editor"]);
    const body = await readJsonBody(request);
    const isInvalid = asBoolean(body.isInvalid, "isInvalid") ? 1 : 0;
    const res = await env.DB
      .prepare("UPDATE surveyResponses SET isInvalid = ? WHERE id = ? AND surveyId = ?")
      .bind(isInvalid, params[1]!, params[0]!)
      .run();
    if ((res.meta.changes ?? 0) === 0) {
      throw new ApiError(404, "调研回复不存在");
    }
    return jsonOk({ surveyId: params[0]!, responseId: params[1]!, isInvalid: Boolean(isInvalid) });
  }

  if ((params = matchPath(path, /^\/api\/v1\/surveys\/([^/]+)\/summary$/)) && method === "GET") {
    const summary = await getSurveySummary(env.DB, params[0]!);
    return jsonOk(summary);
  }

  if (path === "/api/v1/attachments/upload" && method === "POST") {
    return handleAttachmentUpload(request, env, member);
  }

  if ((params = matchPath(path, /^\/api\/v1\/attachments\/([^/]+)$/)) && method === "GET") {
    return readAttachmentResponse(request, env, env.DB, params[0]!);
  }

  if (path === "/api/v1/export" && method === "GET") {
    return handleExport(env, member);
  }

  if (path === "/api/v1/import" && method === "POST") {
    return handleImport(request, env, member);
  }

  throw new ApiError(404, `未知接口路径: ${method} ${path}`);
}
