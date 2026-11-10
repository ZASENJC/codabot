import { randomUUID } from "node:crypto";
import type { TenantId } from "@coda/identity/oidc";
import { formatQuotaToPoints, parsePointsToQuota } from "@coda/billing";
import type { SsoDatabase } from "@/utils/sso/database";
import { maxPostgresBigInt, packageSaveSchema, pointsSaveSchema, usageResolveSchema, userUpdateSchema } from "@/utils/sso/adminSchemas";
import type { AdminContext, AdminSaveInput } from "@/utils/sso/adminContext";
import { writeAudit, revokeUserAccessInTx } from "@/utils/sso/adminActor";

// 用户、积分、套餐与未知计费记录的管理写入。
export function createAdminSaveAccounts(ctx: AdminContext) {
  const { billing } = ctx;

  async function saveUsage(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const input = usageResolveSchema.parse(rawInput);
    const { before, updated, alreadyApplied } = await billing.resolveUnknownUsageInTx(tx, { usageId: input.usageId, decision: input.decision });
    await writeAudit(tx, {
      actorId,
      targetType: "usage",
      targetId: input.usageId,
      beforeSummary: { state: before.state, reconcileReason: before.reconcileReason, heldPoints: formatQuotaToPoints(before.heldPoints) },
      afterSummary: {
        state: updated.state,
        decision: input.decision,
        pointsCharged: formatQuotaToPoints(updated.pointsCharged),
        note: input.note,
        ...(alreadyApplied ? { alreadyApplied: true } : {}),
      },
      ip,
    });
    return { id: input.usageId, state: updated.state, pointsCharged: formatQuotaToPoints(updated.pointsCharged), alreadyApplied };
  }

  async function adjustUserPointsInTx(
    tx: SsoDatabase["sql"],
    {
      actorId,
      ip,
      target,
      deltaInput,
      note,
      requestId,
    }: {
      actorId: string;
      ip: string;
      target: { id: string; tenant: TenantId };
      deltaInput: string;
      note: string;
      requestId: string;
    },
  ) {
    if (target.tenant !== "coda") {
      throw Object.assign(new Error("仅 Coda Bot 账号支持积分调账"), { status: 400 });
    }

    await tx`
            INSERT INTO "wallets" ("userId", "balance", "updatedAt")
            VALUES (${target.id}::uuid, 0, now())
            ON CONFLICT ("userId") DO NOTHING
          `;
    const delta = parsePointsToQuota(deltaInput)!;
    const refId = `adminAdjust:${target.id.toLowerCase()}:${requestId}`;
    const existingLedger = await tx`
            SELECT "id", "delta"::text AS "delta", "balanceAfter"::text AS "balanceAfter", "note"
            FROM "ledger"
            WHERE "userId" = ${target.id}::uuid
              AND "referenceType" = 'adminAdjust'
              AND "referenceId" = ${refId}
            LIMIT 1
          ` as { id: string; delta: string; balanceAfter: string; note: string }[];
    if (existingLedger[0]) {
      if (BigInt(existingLedger[0].delta) !== delta || existingLedger[0].note !== note) {
        throw Object.assign(new Error("幂等调账请求参数冲突"), { status: 409 });
      }
      return {
        ledgerId: existingLedger[0].id,
        userId: target.id,
        delta: formatQuotaToPoints(existingLedger[0].delta),
        balanceAfter: formatQuotaToPoints(existingLedger[0].balanceAfter),
        idempotent: true,
      };
    }

    await tx`SELECT "ssoExpireUserAvailablePoints"(${target.id}::uuid)`;
    const walletRows = await tx`
            SELECT "balance"::text AS "balance"
            FROM "wallets"
            WHERE "userId" = ${target.id}::uuid
            FOR UPDATE
          ` as { balance: string }[];
    const holdSumRows = await tx`
            SELECT COALESCE(SUM("heldPoints"), 0)::text AS "heldPoints"
            FROM "holds"
            WHERE "userId" = ${target.id}::uuid AND "state" = 'held'
          ` as { heldPoints: string }[];
    const activeHeldPoints = BigInt(holdSumRows[0]?.heldPoints ?? "0");
    const balanceBefore = BigInt(walletRows[0]?.balance ?? "0");
    const balanceAfter = balanceBefore + delta;
    if (balanceAfter < 0n) {
      throw Object.assign(new Error("扣减后积分余额不能小于 0"), { status: 400 });
    }
    if (balanceAfter > maxPostgresBigInt || (delta > 0n && balanceAfter + activeHeldPoints > maxPostgresBigInt)) {
      throw Object.assign(new Error("调账后积分余额（含预扣占用）超出系统上限"), { status: 400 });
    }

    await tx`
            UPDATE "wallets"
            SET "balance" = ${balanceAfter.toString()}::bigint,
                "updatedAt" = now()
            WHERE "userId" = ${target.id}::uuid
          `;
    const ledgerId = randomUUID();
    await tx`
            INSERT INTO "ledger" (
              "id", "userId", "type", "delta", "balanceAfter", "referenceType", "referenceId", "note"
            ) VALUES (
              ${ledgerId}::uuid,
              ${target.id}::uuid,
              'adjust',
              ${delta.toString()}::bigint,
              ${balanceAfter.toString()}::bigint,
              'adminAdjust',
              ${refId},
              ${note}
            )
          `;
    await writeAudit(tx, {
      actorId,
      targetType: "wallet",
      targetId: target.id,
      beforeSummary: { balance: formatQuotaToPoints(balanceBefore) },
      afterSummary: {
        balance: formatQuotaToPoints(balanceAfter),
        delta: formatQuotaToPoints(delta),
        requestId,
        note,
      },
      ip,
    });
    return {
      ledgerId,
      userId: target.id,
      delta: formatQuotaToPoints(delta),
      balanceAfter: formatQuotaToPoints(balanceAfter),
      idempotent: false,
    };
  }

  // saveUsers 仅限 root：admin 可读用户列表，但用户状态、角色、显示名、密码重置与用户内调账只允许 root 修改。
  async function saveUsers(tx: SsoDatabase["sql"], { actorId, actorRole, rawInput, ip }: AdminSaveInput) {
    if (actorRole !== "root") {
      throw Object.assign(new Error("仅总管理员可修改用户"), { status: 403 });
    }
    const input = userUpdateSchema.parse(rawInput);
    const targetRows = await tx`
            SELECT "id", "tenant", "role", "status", "displayName", "emailVerified", "totpEnabled"
            FROM "users"
            WHERE "id" = ${input.userId}::uuid
            FOR UPDATE
          ` as {
      id: string;
      tenant: TenantId;
      role: "user" | "admin" | "root";
      status: "active" | "disabled";
      displayName: string;
      emailVerified: boolean;
      totpEnabled: boolean;
    }[];
    const target = targetRows[0];
    if (!target) {
      throw Object.assign(new Error("目标用户不存在"), { status: 404 });
    }

    const hasUserFieldInput =
      input.status !== undefined ||
      input.role !== undefined ||
      input.displayName !== undefined ||
      input.password !== undefined;
    const hasUserFieldChange =
      (input.status !== undefined && input.status !== target.status) ||
      (input.role !== undefined && input.role !== target.role) ||
      (input.displayName !== undefined && input.displayName !== target.displayName) ||
      input.password !== undefined;
    const shouldUpdateUser = hasUserFieldInput && (input.delta === undefined || hasUserFieldChange);

    let afterSummary: {
      status: "active" | "disabled";
      role: "user" | "admin" | "root";
      displayName: string;
      passwordReset?: boolean;
    } | null = null;

    if (shouldUpdateUser) {
      const nextStatus = input.status ?? target.status;
      const nextRole: "user" | "admin" | "root" = input.role ?? target.role;
      const nextDisplayName = input.displayName ?? target.displayName;

      if (target.role === "root") {
        throw Object.assign(new Error("不能修改总管理员账号"), { status: 403 });
      }
      if (input.password !== undefined && target.tenant !== "coda") {
        throw Object.assign(new Error("仅 Coda Bot 账号支持重置密码"), { status: 400 });
      }
      if (target.id.toLowerCase() === actorId && (nextStatus !== "active" || nextRole !== "admin")) {
        throw Object.assign(new Error("不能停用当前登录的管理员自身或降级自身权限"), { status: 400 });
      }
      if ((nextRole === "admin" || nextRole === "root") && target.tenant !== "coda") {
        throw Object.assign(new Error("仅 Coda Bot 账号可设为系统管理员"), { status: 400 });
      }
      if ((nextRole === "admin" || nextRole === "root") && target.role === "user" && (!target.emailVerified || !target.totpEnabled)) {
        throw Object.assign(new Error("设为管理员前，该账号必须已完成邮箱验证并启用双重验证"), { status: 400 });
      }

      // 上面已 return target.role === "root"；此处 target.role 收窄为 'user' | 'admin'。
      const wasActiveAdmin =
        target.tenant === "coda" &&
        target.role === "admin" &&
        target.status === "active" &&
        target.emailVerified &&
        target.totpEnabled;
      const willBeActiveAdmin =
        target.tenant === "coda" &&
        nextRole === "admin" &&
        nextStatus === "active" &&
        target.emailVerified &&
        target.totpEnabled;

      if (wasActiveAdmin && !willBeActiveAdmin) {
        const adminRows = await tx`
                SELECT "id"
                FROM "users"
                WHERE "tenant" = 'coda'
                  AND "role" IN ('admin', 'root')
                  AND "status" = 'active'
                  AND "emailVerified" = true
                  AND "totpEnabled" = true
                  AND "id" <> ${target.id}::uuid
                FOR UPDATE
              ` as { id: string }[];
        if (adminRows.length === 0) {
          throw Object.assign(new Error("系统必须至少保留一名活跃且已启用双重验证的管理员"), { status: 400 });
        }
      }

      const nextPasswordHash = input.password !== undefined
        ? await Bun.password.hash(input.password, { algorithm: "argon2id" })
        : null;

      if (nextPasswordHash !== null) {
        await tx`
                UPDATE "users"
                SET "status" = ${nextStatus},
                    "role" = ${nextRole},
                    "displayName" = ${nextDisplayName},
                    "passwordHash" = ${nextPasswordHash},
                    "updatedAt" = now()
                WHERE "id" = ${target.id}::uuid
              `;
        await tx`DELETE FROM "loginFlows" WHERE "tenant" = 'coda' AND "userId" = ${target.id}::uuid`;
      } else {
        await tx`
                UPDATE "users"
                SET "status" = ${nextStatus},
                    "role" = ${nextRole},
                    "displayName" = ${nextDisplayName},
                    "updatedAt" = now()
                WHERE "id" = ${target.id}::uuid
              `;
      }

      if (nextStatus !== target.status || nextRole !== target.role || nextPasswordHash !== null) {
        await revokeUserAccessInTx(tx, target.id);
      }

      const beforeSummary = {
        status: target.status,
        role: target.role,
        displayName: target.displayName,
      };
      afterSummary = {
        status: nextStatus,
        role: nextRole,
        displayName: nextDisplayName,
        ...(nextPasswordHash !== null ? { passwordReset: true } : {}),
      };
      await writeAudit(tx, {
        actorId,
        targetType: "user",
        targetId: target.id,
        beforeSummary,
        afterSummary,
        ip,
      });
    }

    const adjustResult = input.delta !== undefined
      ? await adjustUserPointsInTx(tx, {
          actorId,
          ip,
          target,
          deltaInput: input.delta,
          note: input.note!,
          requestId: input.requestId!,
        })
      : null;

    return {
      id: target.id,
      ...(afterSummary ?? {
        status: target.status,
        role: target.role,
        displayName: target.displayName,
      }),
      ...(adjustResult
        ? {
            ledgerId: adjustResult.ledgerId,
            delta: adjustResult.delta,
            balanceAfter: adjustResult.balanceAfter,
            idempotent: adjustResult.idempotent,
          }
        : {}),
    };
  }

  async function savePoints(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const input = pointsSaveSchema.parse(rawInput);
    if (input.action === "config") {
      const existingRows = await tx`
              SELECT "value" FROM "ssoConfig" WHERE "key" = 'points' FOR UPDATE
            ` as { value: Record<string, unknown> }[];
      const beforeSummary = existingRows[0]?.value ?? null;
      const prevExpiry = beforeSummary?.expiryDays;
      const normalizedPrevExpiry =
        typeof prevExpiry === "number" && Number.isInteger(prevExpiry) && prevExpiry >= 1 && prevExpiry <= 3650
          ? prevExpiry
          : null;
      const expiryDays = input.expiryDays === undefined ? normalizedPrevExpiry : input.expiryDays;
      const value = {
        pointsPerYuan: input.pointsPerYuan,
        registerGift: Number(input.registerGift),
        expiryDays,
      };
      await tx`
              INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
              VALUES ('points', ${value}::jsonb, now())
              ON CONFLICT ("key") DO UPDATE SET "value" = EXCLUDED."value", "updatedAt" = now()
            `;
      await writeAudit(tx, {
        actorId,
        targetType: "ssoConfig",
        targetId: "points",
        beforeSummary,
        afterSummary: value,
        ip,
      });
      return {
        pointsPerYuan: value.pointsPerYuan,
        registerGift: String(value.registerGift),
        expiryDays,
        expirySupported: true,
      };
    }

    const targetRows = await tx`
            SELECT "id", "tenant", "status"
            FROM "users"
            WHERE "id" = ${input.userId}::uuid
            FOR UPDATE
          ` as { id: string; tenant: TenantId; status: string }[];
    const target = targetRows[0];
    if (!target || target.tenant !== "coda") {
      throw Object.assign(new Error("仅 Coda Bot 账号支持积分调账"), { status: 400 });
    }

    return adjustUserPointsInTx(tx, {
      actorId,
      ip,
      target,
      deltaInput: input.delta,
      note: input.note,
      requestId: input.requestId,
    });
  }

  async function savePackages(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const input = packageSaveSchema.parse(rawInput);
    const pkgId = input.id ?? randomUUID();
    const existingRows = await tx`
            SELECT "id", "name", "amountCents"::text AS "amountCents", "points"::text AS "points",
                   "bonusPoints"::text AS "bonusPoints", "enabled", "sortOrder"
            FROM "rechargePackages"
            WHERE "id" = ${pkgId}::uuid
            FOR UPDATE
          ` as {
      id: string;
      name: string;
      amountCents: string;
      points: string;
      bonusPoints: string;
      enabled: boolean;
      sortOrder: number;
    }[];
    const existing = existingRows[0] ?? null;

    await tx`
            INSERT INTO "rechargePackages" (
              "id", "name", "amountCents", "points", "bonusPoints", "enabled", "sortOrder", "updatedAt"
            ) VALUES (
              ${pkgId}::uuid,
              ${input.name},
              ${input.amountCents}::bigint,
              ${input.points}::bigint,
              ${input.bonusPoints}::bigint,
              ${input.enabled},
              ${input.sortOrder},
              now()
            )
            ON CONFLICT ("id") DO UPDATE SET
              "name" = EXCLUDED."name",
              "amountCents" = EXCLUDED."amountCents",
              "points" = EXCLUDED."points",
              "bonusPoints" = EXCLUDED."bonusPoints",
              "enabled" = EXCLUDED."enabled",
              "sortOrder" = EXCLUDED."sortOrder",
              "updatedAt" = now()
          `;

    const afterSummary = {
      id: pkgId,
      name: input.name,
      amountCents: input.amountCents,
      points: input.points,
      bonusPoints: input.bonusPoints,
      enabled: input.enabled,
      sortOrder: input.sortOrder,
    };
    await writeAudit(tx, {
      actorId,
      targetType: "rechargePackage",
      targetId: pkgId,
      beforeSummary: existing,
      afterSummary,
      ip,
    });
    return afterSummary;
  }

  return {
    saveUsage,
    saveUsers,
    savePoints,
    savePackages,
  };
}

export type AdminSaveAccounts = ReturnType<typeof createAdminSaveAccounts>;
