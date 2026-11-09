import { randomUUID } from "node:crypto";
import type { SsoDatabase } from "@/utils/sso/database";
import { lockUserGraph } from "@/utils/sso/database";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import { uuidSchema } from "@/utils/sso/adminSchemas";

// 管理员身份：校验 Coda Bot 管理员与 TOTP、写入审计、撤销用户的会话与令牌。
// root 拥有 admin 的全部能力；只有 root 能修改用户账号（saveUsers 在调用方另行校验）。
export type AdminActorRole = "admin" | "root";
export async function verifyAdminActor(
  sqlOrTx: SsoDatabase["sql"],
  session: SsoAuthenticatedSession,
  lockForUpdate: boolean,
): Promise<{ actorId: string; sessionId: string; role: AdminActorRole }> {
  if (!session?.id || !session?.userId || session.tenant !== "coda") {
    throw Object.assign(new Error("仅 Coda Bot 管理员可访问管理后台"), { status: 403 });
  }
  const parsedUserId = uuidSchema.safeParse(session.userId);
  if (!parsedUserId.success) {
    throw Object.assign(new Error("管理员身份无效"), { status: 403 });
  }
  const actorId = parsedUserId.data;
  const userRows = (lockForUpdate
    ? await sqlOrTx`
          SELECT "id", "tenant", "role", "status", "emailVerified", "totpEnabled"
          FROM "users"
          WHERE "id" = ${actorId}::uuid
          FOR UPDATE
        `
    : await sqlOrTx`
          SELECT "id", "tenant", "role", "status", "emailVerified", "totpEnabled"
          FROM "users"
          WHERE "id" = ${actorId}::uuid
        `) as {
    id: string;
    tenant: string;
    role: string;
    status: string;
    emailVerified: boolean;
    totpEnabled: boolean;
  }[];
  const actor = userRows[0];
  const actorRole = actor?.role === "admin" || actor?.role === "root" ? actor.role : null;
  if (
    !actor ||
    actor.tenant !== "coda" ||
    actorRole === null ||
    actor.status !== "active" ||
    !actor.emailVerified ||
    !actor.totpEnabled
  ) {
    throw Object.assign(new Error("需要已启用 TOTP 且验证邮箱的活跃 Coda Bot 管理员权限"), { status: 403 });
  }

  const sessionRows = (lockForUpdate
    ? await sqlOrTx`
          SELECT "id", "userId", "tenant", "revoked", "expiresAt"
          FROM "sessions"
          WHERE "id" = ${session.id} AND "userId" = ${actorId}::uuid
          FOR UPDATE
        `
    : await sqlOrTx`
          SELECT "id", "userId", "tenant", "revoked", "expiresAt"
          FROM "sessions"
          WHERE "id" = ${session.id} AND "userId" = ${actorId}::uuid
        `) as {
    id: string;
    userId: string;
    tenant: string;
    revoked: boolean;
    expiresAt: Date;
  }[];
  const liveSession = sessionRows[0];
  if (
    !liveSession ||
    liveSession.tenant !== "coda" ||
    liveSession.revoked ||
    session.expiresAt <= Date.now()
  ) {
    throw Object.assign(new Error("管理员会话已失效，请重新登录"), { status: 401 });
  }

  return { actorId: actor.id.toLowerCase(), sessionId: liveSession.id, role: actorRole };
}

export async function writeAudit(
  tx: SsoDatabase["sql"],
  entry: {
    actorId: string;
    targetType: string;
    targetId: string;
    beforeSummary: Record<string, unknown> | null;
    afterSummary: Record<string, unknown> | null;
    ip: string;
  },
) {
  await tx`
      INSERT INTO "adminAudit" (
        "id", "actorId", "targetType", "targetId", "beforeSummary", "afterSummary", "ip"
      ) VALUES (
        ${randomUUID()}::uuid,
        ${entry.actorId}::uuid,
        ${entry.targetType.slice(0, 64)},
        ${entry.targetId.slice(0, 256)},
        ${entry.beforeSummary}::jsonb,
        ${entry.afterSummary}::jsonb,
        ${(entry.ip || "unknown").slice(0, 128)}
      )
    `;
}

export async function revokeUserAccessInTx(tx: SsoDatabase["sql"], userId: string) {
  await lockUserGraph(tx, userId);
  await tx`
      UPDATE "users"
      SET "authVersion" = COALESCE("authVersion", 0) + 1,
          "updatedAt" = now()
      WHERE "id" = ${userId}::uuid
    `;
  await tx`UPDATE "sessions" SET "revoked" = true WHERE "userId" = ${userId}::uuid`;
  await tx`UPDATE "oidcAuthCodes" SET "consumed" = true WHERE "userId" = ${userId}::uuid`;
  await tx`UPDATE "oidcRefreshTokens" SET "state" = 'revoked' WHERE "userId" = ${userId}::uuid`;
}
