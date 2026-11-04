import { randomUUID } from "node:crypto";
import type { TenantId } from "@coda/identity/oidc";
import {
  calculatePointsFromSnapshot, formatQuotaToPoints, isValidCallCount, isValidDurationSeconds, isValidTokenCount, parseExactDecimalRate, safeTokenCount,
  type ExactPricingSnapshot, type ModelPriceRecord, type PriceSnapshot, type PublicUsageView, type RequestedMedia, type SettleRequestInput,
  type UnknownUsageDecision, type UsageRecord,
} from "@coda/billing";
import { formatSafeErrorSummary } from "@coda/server-kit/response";
import type { SsoDatabase } from "./database";

// 计费规则与记录类型由 @coda/billing 提供；本文件只负责数据库账本，SSO 与网关进程共用。

function assertSameRequestFingerprint(
  usage: UsageRecord,
  expected: { tenant: TenantId; modelId: string; mediaType: string; requestHash: string },
) {
  if (
    !usage.requestHash ||
    usage.requestHash !== expected.requestHash ||
    usage.tenant !== expected.tenant ||
    usage.modelId !== expected.modelId ||
    usage.mediaType !== expected.mediaType
  ) {
    throw Object.assign(new Error("相同的 X-Request-Id 已用于其他请求内容，请更换请求标识"), {
      status: 409,
      code: "request_id_conflict",
    });
  }
}

export function createSsoBilling(database: SsoDatabase) {
  const { sql, seal, unseal } = database;

  function sealReceipt(usageId: string, userId: string, receipt: unknown): string | null {
    if (receipt === undefined || receipt === null) return null;
    if (Buffer.byteLength(JSON.stringify(receipt), "utf8") > 2 * 1024 * 1024) throw Object.assign(new Error("请求收据超过大小上限"), { status: 502 });
    return seal(receipt, `usageReceipt:${usageId}:${userId}`);
  }

  function unsealReceipt(usage: UsageRecord): unknown {
    if (!usage.sealedReceipt) return null;
    return unseal(usage.sealedReceipt, `usageReceipt:${usage.id}:${usage.userId}`);
  }

  function viewUsage(usage: UsageRecord): PublicUsageView {
    return {
      id: usage.id,
      requestId: usage.requestId,
      modelId: usage.modelId,
      mediaType: usage.mediaType,
      state: usage.state,
      pointsCharged: formatQuotaToPoints(usage.pointsCharged ?? "0"),
      platformSubsidyPoints: formatQuotaToPoints(usage.platformSubsidyPoints ?? "0"),
      createdAt: usage.createdAt,
      updatedAt: usage.updatedAt,
      reconcileReason: usage.reconcileReason ?? null,
      receipt: unsealReceipt(usage),
    };
  }

  async function getUsageByRequest(userId: string, requestId: string): Promise<UsageRecord | undefined> {
    if (!requestId) return undefined;
    const rows = await sql`
      SELECT *, xmin::text AS "reconcileVersion" FROM "usage" WHERE "userId" = ${userId}::uuid AND "requestId" = ${requestId}
    ` as UsageRecord[];
    return rows[0];
  }

  async function getModelPrice(modelId: string): Promise<ModelPriceRecord | undefined> {
    const rows = await sql`
      SELECT "modelId", "label", "mediaType", "billingMode", "inputPointsPer1m", "outputPointsPer1m",
             "pointsPerCall", "pointsPerSecond", "defaultMaxTokens", "enabled", "specs",
             "pricingPointsPerUsd"::text AS "pricingPointsPerUsd", "pricingGroup", "pricingGroupRatio",
             "pricingModelRatio", "pricingCompletionRatio", "pricingModelPrice",
             "pricingInputPer1mText", "pricingOutputPer1mText", "pricingPerCallText", "pricingBillingExpr",
             "pricingSyncStatus", "pricingSyncReason"
      FROM "modelPrices"
      WHERE "modelId" = ${modelId}
        AND "pricingSourceChannelId" = (SELECT "sourceChannelId" FROM "pricingSyncState" WHERE "id" = 1)
        AND "pricingSyncedAt" IS NOT NULL
        AND EXISTS (SELECT 1 FROM "channels" c WHERE c."enabled" AND c."models" ? "modelPrices"."modelId")
    ` as ModelPriceRecord[];
    const row = rows[0];
    if (!row?.enabled) return undefined;
    if (row.pricingSyncStatus !== "synced" && row.pricingSyncStatus !== "stale") return undefined;
    if (row.billingMode !== "tokens" && row.billingMode !== "perCall") return undefined;
    return row;
  }

  async function holdForRequest(input: {
    userId: string;
    tenant: TenantId;
    requestId: string;
    requestHash: string;
    modelId: string;
    mediaType: ModelPriceRecord["mediaType"];
    allowedBillingModes?: ModelPriceRecord["billingMode"][];
    estimatedInputTokens?: number;
    maxTokens?: number;
    durationSeconds?: number;
    count?: number;
    specification?: {
      size?: string;
      quality?: string;
      resolution?: string;
    };
    requested?: RequestedMedia;
  }): Promise<
    | { duplicate: true; usage: UsageRecord }
    | { duplicate: false; usageId: string; heldPoints: bigint; effectiveMaxTokens: number; priceSnapshot: PriceSnapshot | null }
  > {
    if (!input.requestHash || typeof input.requestHash !== "string") {
      throw Object.assign(new Error("缺少有效的请求摘要"), { status: 400, code: "invalid_request" });
    }

    if (input.tenant !== "coda") {
      return sql.begin(async tx => {
        await tx`SELECT "id" FROM "users" WHERE "id" = ${input.userId}::uuid FOR UPDATE`;
        const existing = await tx`
          SELECT * FROM "usage" WHERE "userId" = ${input.userId}::uuid AND "requestId" = ${input.requestId} FOR UPDATE
        ` as UsageRecord[];
        if (existing[0]) {
          assertSameRequestFingerprint(existing[0], input);
          return { duplicate: true as const, usage: existing[0] };
        }
        const usageId = randomUUID();
        await tx`
          INSERT INTO "usage" ("id", "userId", "tenant", "requestId", "requestHash", "modelId", "mediaType", "state")
          VALUES (${usageId}::uuid, ${input.userId}::uuid, ${input.tenant}, ${input.requestId}, ${input.requestHash}, ${input.modelId}, ${input.mediaType}, 'running')
        `;
        return {
          duplicate: false as const,
          usageId,
          heldPoints: 0n,
          effectiveMaxTokens: input.maxTokens ?? 4096,
          priceSnapshot: null,
        };
      });
    }

    const outcome = await sql.begin(async tx => {
      await tx`SELECT "id" FROM "users" WHERE "id" = ${input.userId}::uuid FOR UPDATE`;
      await tx`
        INSERT INTO "wallets" ("userId", "balance") VALUES (${input.userId}::uuid, 0)
        ON CONFLICT ("userId") DO NOTHING
      `;
      await tx`SELECT "ssoExpireUserAvailablePoints"(${input.userId}::uuid)`;
      const walletRows = await tx`
        SELECT "balance" FROM "wallets" WHERE "userId" = ${input.userId}::uuid FOR UPDATE
      ` as { balance: string }[];
      const existingUsage = await tx`
        SELECT * FROM "usage" WHERE "userId" = ${input.userId}::uuid AND "requestId" = ${input.requestId} FOR UPDATE
      ` as UsageRecord[];
      if (existingUsage[0]) {
        assertSameRequestFingerprint(existingUsage[0], input);
        return { kind: "duplicate" as const, usage: existingUsage[0] };
      }
      const priceRows = await tx`
        SELECT "modelId", "label", "mediaType", "billingMode", "inputPointsPer1m", "outputPointsPer1m",
               "pointsPerCall", "pointsPerSecond", "defaultMaxTokens", "enabled", "specs",
               "pricingPointsPerUsd"::text AS "pricingPointsPerUsd", "pricingGroup", "pricingGroupRatio",
               "pricingModelRatio", "pricingCompletionRatio", "pricingModelPrice",
               "pricingInputPer1mText", "pricingOutputPer1mText", "pricingPerCallText", "pricingBillingExpr",
               "pricingSyncStatus", "pricingSyncReason"
        FROM "modelPrices"
        WHERE "modelId" = ${input.modelId}
          AND "pricingSourceChannelId" = (SELECT "sourceChannelId" FROM "pricingSyncState" WHERE "id" = 1)
          AND "pricingSyncedAt" IS NOT NULL
          AND "billingMode" IN ('tokens', 'perCall')
          AND EXISTS (SELECT 1 FROM "channels" c WHERE c."enabled" AND c."models" ? "modelPrices"."modelId")
        FOR SHARE
      ` as ModelPriceRecord[];
      const price = priceRows[0]?.enabled ? priceRows[0] : undefined;
      if (!price || price.mediaType !== input.mediaType) {
        throw Object.assign(new Error("当前模型未开放或未配置价格"), { status: 403, code: "model_not_available" });
      }
      if (price.pricingSyncStatus !== "synced" && price.pricingSyncStatus !== "stale") {
        throw Object.assign(
          new Error(
            price.pricingSyncReason
              ? `当前模型暂不可用（${price.pricingSyncReason}）`
              : "当前模型上游定价无法自动同步或已下架，暂不可调用",
          ),
          { status: 403, code: "model_not_available" },
        );
      }
      if (input.allowedBillingModes && !input.allowedBillingModes.includes(price.billingMode)) {
        throw Object.assign(new Error("当前接口不支持该模型的计费模式"), { status: 400, code: "unsupported_billing_mode" });
      }
      if (price.billingMode === "perSecond" && !isValidDurationSeconds(input.durationSeconds)) {
        throw Object.assign(new Error("按时长计费模型必须提供有效的 duration 参数"), { status: 400, code: "invalid_duration" });
      }
      if (input.durationSeconds !== undefined && !isValidDurationSeconds(input.durationSeconds)) {
        throw Object.assign(new Error("duration 参数无效"), { status: 400, code: "invalid_duration" });
      }
      if (input.count !== undefined && !isValidCallCount(input.count, 100)) {
        throw Object.assign(new Error("数量参数无效"), { status: 400, code: "invalid_request" });
      }
      const effectivePointsPerCall = String(price.pointsPerCall);
      const effectivePointsPerSecond = "0";
      const normalizedDuration = input.durationSeconds !== undefined ? Math.ceil(input.durationSeconds) : undefined;
      const normalizedCount = input.count !== undefined ? input.count : 1;
      const effectiveMaxTokens = input.maxTokens && input.maxTokens > 0
        ? Math.min(input.maxTokens, price.defaultMaxTokens * 4)
        : price.defaultMaxTokens;
      let exactPricing: ExactPricingSnapshot | undefined;
      if (
        price.pricingPointsPerUsd &&
        price.pricingGroup &&
        price.pricingGroupRatio !== null &&
        price.pricingGroupRatio !== undefined &&
        Number.isFinite(Number(price.pricingGroupRatio)) &&
        Number(price.pricingGroupRatio) > 0
      ) {
        if (
          price.billingMode === "tokens" &&
          price.pricingBillingExpr &&
          parseExactDecimalRate(price.pricingInputPer1mText ?? undefined) &&
          parseExactDecimalRate(price.pricingOutputPer1mText ?? undefined)
        ) {
          exactPricing = {
            pointsPerUsd: String(price.pricingPointsPerUsd),
            group: price.pricingGroup,
            groupRatio: Number(price.pricingGroupRatio),
            ...(price.pricingModelRatio !== null && price.pricingModelRatio !== undefined ? { modelRatio: Number(price.pricingModelRatio) } : {}),
            ...(price.pricingCompletionRatio !== null && price.pricingCompletionRatio !== undefined ? { completionRatio: Number(price.pricingCompletionRatio) } : {}),
            inputPointsPer1mExact: price.pricingInputPer1mText!.trim(),
            outputPointsPer1mExact: price.pricingOutputPer1mText!.trim(),
            billingExpr: price.pricingBillingExpr,
            evaluatedAtMs: Date.now(),
          };
        } else if (
          price.billingMode === "perCall" &&
          parseExactDecimalRate(price.pricingPerCallText ?? undefined)
        ) {
          exactPricing = {
            pointsPerUsd: String(price.pricingPointsPerUsd),
            group: price.pricingGroup,
            groupRatio: Number(price.pricingGroupRatio),
            ...(price.pricingModelRatio !== null && price.pricingModelRatio !== undefined ? { modelRatio: Number(price.pricingModelRatio) } : {}),
            ...(price.pricingModelPrice !== null && price.pricingModelPrice !== undefined ? { modelPrice: Number(price.pricingModelPrice) } : {}),
            pointsPerCallExact: price.pricingPerCallText!.trim(),
          };
        }
      }
      if (!exactPricing) {
        throw Object.assign(new Error("当前模型缺少有效的上游精确价格，请重新同步"), {
          status: 403, code: "model_not_available",
        });
      }
      const snapshot: PriceSnapshot = {
        modelId: price.modelId,
        mediaType: price.mediaType,
        billingMode: price.billingMode,
        inputPointsPer1m: String(price.inputPointsPer1m),
        outputPointsPer1m: String(price.outputPointsPer1m),
        pointsPerCall: effectivePointsPerCall,
        pointsPerSecond: effectivePointsPerSecond,
        defaultMaxTokens: price.defaultMaxTokens,
        ...(normalizedDuration !== undefined ? { requestedDurationSeconds: normalizedDuration } : {}),
        requestedCount: normalizedCount,
        ...(input.requested ? { requested: input.requested } : {}),
        ...(exactPricing ? { exactPricing } : {}),
      };
      const heldPoints = calculatePointsFromSnapshot(snapshot, {
        inputTokens: Math.max(1, input.estimatedInputTokens ?? 512),
        outputTokens: effectiveMaxTokens,
        durationSeconds: normalizedDuration,
        count: normalizedCount,
      });
      const currentBalance = BigInt(walletRows[0]?.balance ?? "0");
      if (currentBalance < heldPoints) {
        return { kind: "insufficient" as const };
      }
      const nextBalance = currentBalance - heldPoints;
      const holdId = randomUUID();
      const usageId = randomUUID();
      await tx`
        UPDATE "wallets" SET "balance" = ${nextBalance.toString()}::bigint, "updatedAt" = now()
        WHERE "userId" = ${input.userId}::uuid
      `;
      await tx`
        INSERT INTO "holds" ("id", "userId", "requestId", "modelId", "heldPoints", "state", "priceSnapshot")
        VALUES (
          ${holdId}::uuid, ${input.userId}::uuid, ${input.requestId}, ${input.modelId},
          ${heldPoints.toString()}::bigint, 'held', ${snapshot}::jsonb
        )
      `;
      if (heldPoints > 0n) {
        await tx`
          INSERT INTO "ledger" ("id", "userId", "type", "delta", "balanceAfter", "referenceType", "referenceId", "note")
          VALUES (
            ${randomUUID()}::uuid, ${input.userId}::uuid, 'hold', ${(-heldPoints).toString()}::bigint,
            ${nextBalance.toString()}::bigint, 'hold', ${holdId}, ${`预扣:${input.modelId}`}
          )
        `;
      }
      await tx`
        INSERT INTO "usage" ("id", "userId", "tenant", "requestId", "requestHash", "modelId", "mediaType", "state")
        VALUES (${usageId}::uuid, ${input.userId}::uuid, 'coda', ${input.requestId}, ${input.requestHash}, ${input.modelId}, ${input.mediaType}, 'running')
      `;
      return { kind: "held" as const, usageId, heldPoints, effectiveMaxTokens, priceSnapshot: snapshot };
    });

    if (outcome.kind === "insufficient") {
      throw Object.assign(new Error("积分余额不足，请先充值"), { status: 402, code: "insufficient_points" });
    }
    if (outcome.kind === "duplicate") {
      return { duplicate: true, usage: outcome.usage };
    }
    return {
      duplicate: false,
      usageId: outcome.usageId,
      heldPoints: outcome.heldPoints,
      effectiveMaxTokens: outcome.effectiveMaxTokens,
      priceSnapshot: outcome.priceSnapshot,
    };
  }


  const syncResolvableReasons = new Set([
    "sync_dispatch_unknown",
    "sync_upstream_5xx",
    "sync_stream_incomplete",
    "sync_response_invalid",
  ]);
  // 异步媒体提交结果未知且未绑定上游任务：没有任务可查询，自动对账无法结束；上游（API Key 调用方）也不提供按幂等键查询或无扣费证明，
  // 因此保持 unknown 与预扣，只在取得上游可信证据（无任务且已退款）后由管理员释放，作为最后手段。
  const asyncSubmitUnknownReasons = new Set([
    "submit_transport_error",
    "submit_upstream_5xx",
    "submit_upstream_conflict",
    "invalid_submit_response",
    "missing_task_id",
    "missing_task_metadata",
  ]);
  // 提交请求超时 120 秒、派发租约 150 秒；创建 10 分钟后才允许处置，确保原请求与派发租约都已结束，迟到的提交响应不会再绑定任务。
  const asyncSubmitSettleDelayMs = 10 * 60_000;

  /** 未知用量可执行的人工处置；异步提交未知不允许扣费：没有绑定的上游任务就没有可交付产物，也无法按实际用量结算。 */
  function unknownUsageDecisions(usage: UsageRecord): UnknownUsageDecision[] {
    if (usage.state !== "unknown" || usage.nextCheckAt !== null) return [];
    const orphanedSync = ["text", "image"].includes(usage.mediaType) && usage.reconcileReason === "missing_task_metadata";
    if (usage.sealedTask === null && ["text", "image", "audio"].includes(usage.mediaType)
      && (usage.reconcileReason === null || syncResolvableReasons.has(usage.reconcileReason) || orphanedSync)) return ["release", "charge"];
    if (!["video", "audio", "music"].includes(usage.mediaType) || !asyncSubmitUnknownReasons.has(usage.reconcileReason ?? "")) return [];
    if (Date.now() - new Date(usage.createdAt).getTime() < asyncSubmitSettleDelayMs) return [];
    if (usage.sealedTask === null) return ["release"];
    try {
      return unseal<{ upstreamTaskId?: unknown }>(usage.sealedTask, `usageTask:${usage.id}:${usage.userId}`).upstreamTaskId ? [] : ["release"];
    } catch {
      return [];
    }
  }

  async function settleRequestInTx(tx: SsoDatabase["sql"], input: SettleRequestInput): Promise<UsageRecord | undefined> {
    await tx`SELECT "id" FROM "users" WHERE "id" = ${input.userId}::uuid FOR UPDATE`;
    const walletRows = await tx`
      SELECT "balance" FROM "wallets" WHERE "userId" = ${input.userId}::uuid FOR UPDATE
    ` as { balance: string }[];
    const holdRows = await tx`
      SELECT "id", "heldPoints", "state", "priceSnapshot"
      FROM "holds"
      WHERE "userId" = ${input.userId}::uuid AND "requestId" = ${input.requestId}
      FOR UPDATE
    ` as { id: string; heldPoints: string; state: "held" | "settled" | "released"; priceSnapshot: PriceSnapshot }[];
    const usageRows = await tx`
      SELECT *, xmin::text AS "reconcileVersion" FROM "usage" WHERE "userId" = ${input.userId}::uuid AND "requestId" = ${input.requestId} FOR UPDATE
    ` as UsageRecord[];
    const usage = usageRows[0];
    if (!usage) return undefined;
    if (input.reconcileVersion !== undefined && usage.reconcileVersion !== input.reconcileVersion) {
      throw Object.assign(new Error("任务状态已变化，请重新查询"), { status: 409, code: "task_changed" });
    }
    if (input.requireDecision && !unknownUsageDecisions(usage).includes(input.requireDecision)) {
      throw Object.assign(new Error("该用量正在自动对账或已结束，不能人工处置"), { status: 409, code: "usage_not_resolvable" });
    }
    input.onLockedBefore?.({
      state: usage.state,
      reconcileReason: usage.reconcileReason ?? null,
      heldPoints: holdRows[0]?.heldPoints ? String(holdRows[0].heldPoints) : "0",
    });
    if (usage.state === "succeeded" || usage.state === "failed" || usage.state === "cancelled") {
      return usage;
    }

    const sealedReceipt = sealReceipt(usage.id, input.userId, input.receipt);

    const markUnknown = async (reasonOverride?: string) => {
      const effectiveReason = input.reconcileReason !== undefined
        ? input.reconcileReason
        : (reasonOverride ?? usage.reconcileReason ?? null);
      const effectiveNextCheck = input.nextCheckAt !== undefined
        ? input.nextCheckAt
        : (usage.nextCheckAt ?? new Date(Date.now() + 30_000));
      const updatedUnknown = await tx`
        UPDATE "usage"
        SET "state" = 'unknown',
            "channelId" = COALESCE("channelId", ${input.channelId ?? null}::uuid),
            "sealedTask" = COALESCE(${input.sealedTask ?? null}, "sealedTask"),
            "sealedReceipt" = COALESCE(${sealedReceipt}, "sealedReceipt"),
            "reconcileReason" = ${effectiveReason},
            "nextCheckAt" = ${effectiveNextCheck},
            "updatedAt" = now()
        WHERE "id" = ${usage.id}::uuid
        RETURNING *
      ` as UsageRecord[];
      return updatedUnknown[0];
    };

    if (input.state === "unknown") {
      return markUnknown();
    }

    if (
      (input.inputTokens !== undefined && !isValidTokenCount(input.inputTokens)) ||
      (input.outputTokens !== undefined && !isValidTokenCount(input.outputTokens)) ||
      (input.durationSeconds !== undefined && !isValidDurationSeconds(input.durationSeconds)) ||
      (input.count !== undefined && !isValidCallCount(input.count, 100))
    ) {
      return markUnknown();
    }

    const hold = holdRows[0];
    let chargedPoints = 0n;
    let subsidyPoints = 0n;

    if (hold && hold.state === "held") {
      const heldPoints = BigInt(hold.heldPoints);
      const currentBalance = BigInt(walletRows[0]?.balance ?? "0");
      if (input.state === "failed" || input.state === "cancelled") {
        const nextBalance = currentBalance + heldPoints;
        if (heldPoints > 0n) {
          await tx`
            UPDATE "wallets" SET "balance" = ${nextBalance.toString()}::bigint, "updatedAt" = now()
            WHERE "userId" = ${input.userId}::uuid
          `;
          await tx`
            INSERT INTO "ledger" ("id", "userId", "type", "delta", "balanceAfter", "referenceType", "referenceId", "note")
            VALUES (
              ${randomUUID()}::uuid, ${input.userId}::uuid, 'release', ${heldPoints.toString()}::bigint,
              ${nextBalance.toString()}::bigint, 'hold', ${hold.id}, ${`释放预扣:${usage.modelId}`}
            )
          `;
        }
        await tx`
          UPDATE "holds" SET "state" = 'released', "settledPoints" = 0, "updatedAt" = now()
          WHERE "id" = ${hold.id}::uuid
        `;
      } else if (input.state === "succeeded") {
        const mode = hold.priceSnapshot.billingMode;
        const forceCharge = input.forceChargeHeld === true;
        if (!forceCharge && mode === "tokens" && (!isValidTokenCount(input.inputTokens) || !isValidTokenCount(input.outputTokens))) {
          return markUnknown();
        }
        const effectiveDuration = input.durationSeconds !== undefined
          ? Math.ceil(input.durationSeconds)
          : hold.priceSnapshot.requestedDurationSeconds;
        if (!forceCharge && mode === "perSecond" && !isValidDurationSeconds(effectiveDuration)) {
          return markUnknown();
        }
        const effectiveCount = input.count ?? hold.priceSnapshot.requestedCount;
        if (!forceCharge && mode === "perCall" && !isValidCallCount(effectiveCount, 100)) {
          return markUnknown();
        }
        const rawActual = forceCharge ? heldPoints : calculatePointsFromSnapshot(hold.priceSnapshot, {
          inputTokens: input.inputTokens,
          outputTokens: input.outputTokens,
          cachedTokens: input.cachedTokens,
          cacheCreationTokens: input.cacheCreationTokens,
          cacheCreation1hTokens: input.cacheCreation1hTokens,
          durationSeconds: effectiveDuration,
          count: effectiveCount,
        });
        chargedPoints = rawActual > heldPoints ? heldPoints : rawActual;
        subsidyPoints = rawActual > heldPoints ? rawActual - heldPoints : 0n;
        const refundPoints = heldPoints - chargedPoints;
        const nextBalance = currentBalance + refundPoints;
        if (refundPoints > 0n) {
          await tx`
            UPDATE "wallets" SET "balance" = ${nextBalance.toString()}::bigint, "updatedAt" = now()
            WHERE "userId" = ${input.userId}::uuid
          `;
        }
        await tx`
          INSERT INTO "ledger" ("id", "userId", "type", "delta", "balanceAfter", "referenceType", "referenceId", "note")
          VALUES (
            ${randomUUID()}::uuid, ${input.userId}::uuid, 'settle', ${refundPoints.toString()}::bigint,
            ${nextBalance.toString()}::bigint, 'hold', ${hold.id},
            ${`结算:${usage.modelId}:实扣${formatQuotaToPoints(chargedPoints)}积分`}
          )
        `;
        await tx`
          UPDATE "holds"
          SET "state" = 'settled', "settledPoints" = ${chargedPoints.toString()}::bigint, "updatedAt" = now()
          WHERE "id" = ${hold.id}::uuid
        `;
      }
      await tx`SELECT "ssoExpireUserAvailablePoints"(${input.userId}::uuid)`;
    }

    const safeInTokens = input.inputTokens !== undefined ? input.inputTokens : usage.inputTokens;
    const safeOutTokens = input.outputTokens !== undefined ? input.outputTokens : usage.outputTokens;
    const terminalReason = input.reconcileReason !== undefined ? input.reconcileReason : null;
    const updated = await tx`
      UPDATE "usage"
      SET "state" = ${input.state},
          "channelId" = COALESCE("channelId", ${input.channelId ?? null}::uuid),
          "inputTokens" = ${safeInTokens},
          "outputTokens" = ${safeOutTokens},
          "cachedTokens" = COALESCE(${input.cachedTokens !== undefined ? safeTokenCount(input.cachedTokens) : null}::integer, "cachedTokens"),
          "cacheCreationTokens" = COALESCE(${input.cacheCreationTokens !== undefined ? safeTokenCount(input.cacheCreationTokens) : null}::integer, "cacheCreationTokens"),
          "pointsCharged" = ${chargedPoints.toString()}::bigint,
          "platformSubsidyPoints" = ${subsidyPoints.toString()}::bigint,
          "sealedTask" = COALESCE(${input.sealedTask ?? null}, "sealedTask"),
          "sealedReceipt" = COALESCE(${sealedReceipt}, "sealedReceipt"),
          "nextCheckAt" = NULL,
          "reconcileReason" = ${terminalReason},
          "updatedAt" = now()
      WHERE "id" = ${usage.id}::uuid
      RETURNING *
    ` as UsageRecord[];
    return updated[0];
  }

  function settleRequest(input: SettleRequestInput): Promise<UsageRecord | undefined> {
    return sql.begin(tx => settleRequestInTx(tx, input));
  }

  type ResolveSnapshot = { state: string; reconcileReason: string | null; heldPoints: string };
  const decisionReasons = { release: "admin_released", charge: "admin_charged" } as const;

  async function lockUsageForDecision(tx: SsoDatabase["sql"], usageId: string): Promise<UsageRecord> {
    const rows = await tx`SELECT "userId" FROM "usage" WHERE "id" = ${usageId}::uuid` as { userId: string }[];
    if (!rows[0]) throw Object.assign(new Error("用量记录不存在"), { status: 404 });
    // 与结算一致先锁用户行，再锁用量行，串行化同一用户的预扣、结算、轮询与人工处置。
    await tx`SELECT "id" FROM "users" WHERE "id" = ${rows[0].userId}::uuid FOR UPDATE`;
    const usageRows = await tx`
      SELECT *, xmin::text AS "reconcileVersion" FROM "usage" WHERE "id" = ${usageId}::uuid FOR UPDATE
    ` as UsageRecord[];
    return usageRows[0]!;
  }

  // 重复提交同一处置（例如超时后重试）返回 alreadyApplied 且不再改动账本；其他已结束状态返回 409。
  async function resolveUnknownUsageInTx(
    tx: SsoDatabase["sql"],
    input: { usageId: string; decision: "release" | "charge" },
  ): Promise<{ before: ResolveSnapshot; updated: UsageRecord; alreadyApplied: boolean }> {
    const locked = await lockUsageForDecision(tx, input.usageId);
    if (locked.reconcileReason === decisionReasons[input.decision] && locked.state === (input.decision === "release" ? "failed" : "succeeded")) {
      return { before: { state: locked.state, reconcileReason: locked.reconcileReason, heldPoints: "0" }, updated: locked, alreadyApplied: true };
    }
    let before: ResolveSnapshot = { state: "unknown", reconcileReason: null, heldPoints: "0" };
    const updated = await settleRequestInTx(tx, {
      userId: locked.userId,
      requestId: locked.requestId,
      state: input.decision === "release" ? "failed" : "succeeded",
      forceChargeHeld: input.decision === "charge",
      requireDecision: input.decision,
      reconcileReason: decisionReasons[input.decision],
      onLockedBefore: snapshot => {
        before = snapshot;
      },
    });
    if (!updated) throw Object.assign(new Error("用量记录不存在"), { status: 404 });
    return { before, updated, alreadyApplied: false };
  }

  async function prepareDispatch(input: {
    userId: string;
    usageId: string;
    channelId: string | null;
    sealedTask: string;
    nextCheckAt: Date;
    channelSnapshot?: { baseUrl: string; sealedApiKey: string; modelId: string };
  }) {
    await sql.begin(async tx => {
      if (input.channelId) {
        const rows = await tx`
          SELECT "baseUrl", "sealedApiKey", "enabled", "models" FROM "channels"
          WHERE "id" = ${input.channelId}::uuid FOR SHARE
        ` as { baseUrl: string; sealedApiKey: string; enabled: boolean; models: string[] }[];
        const channel = rows[0];
        const snapshot = input.channelSnapshot;
        if (!channel || !snapshot || !channel.enabled || !channel.models.includes(snapshot.modelId)
          || channel.baseUrl !== snapshot.baseUrl || channel.sealedApiKey !== snapshot.sealedApiKey) {
          throw Object.assign(new Error("渠道配置已变化，请重新提交请求"), { status: 409, code: "channel_changed", upstreamNotAccepted: true });
        }
      }
      const rows = await tx`
        UPDATE "usage"
        SET "channelId" = ${input.channelId}::uuid,
            "sealedTask" = ${input.sealedTask},
            "reconcileReason" = 'pending_submission',
            "nextCheckAt" = ${input.nextCheckAt},
            "updatedAt" = now()
        WHERE "id" = ${input.usageId}::uuid
          AND "userId" = ${input.userId}::uuid
          AND "state" IN ('running', 'unknown')
        RETURNING "id"
      ` as { id: string }[];
      if (!rows.length) throw Object.assign(new Error("任务状态已变化，请查询原请求"), { status: 409, code: "task_changed", upstreamNotAccepted: true });
    });
  }

  async function bindTaskUpstream(input: {
    userId: string;
    usageId: string;
    channelId: string | null;
    sealedTask: string;
    nextCheckAt?: Date | null;
    reconcileReason?: string | null;
  }) {
    const nextCheckAt = input.nextCheckAt !== undefined ? input.nextCheckAt : new Date(Date.now() + 30_000);
    const reconcileReason = input.reconcileReason !== undefined ? input.reconcileReason : null;
    // 只绑定未结束的用量：已被人工释放或已结算的用量不能被迟到的提交响应改回待对账。
    const rows = await sql`
      UPDATE "usage"
      SET "channelId" = COALESCE("channelId", ${input.channelId}::uuid),
          "sealedTask" = ${input.sealedTask},
          "nextCheckAt" = ${nextCheckAt},
          "reconcileReason" = ${reconcileReason},
          "updatedAt" = now()
      WHERE "id" = ${input.usageId}::uuid
        AND "userId" = ${input.userId}::uuid
        AND "state" IN ('running', 'unknown')
        AND ("channelId" IS NULL OR "channelId" = ${input.channelId}::uuid OR "reconcileReason" = 'pending_submission')
      RETURNING "id"
    ` as { id: string }[];
    return rows.length === 1;
  }

  async function setReconciliation(input: {
    userId: string;
    usageId: string;
    reason: string | null;
    nextCheckAt: Date | null;
    reconcileVersion?: string;
  }) {
    const rows = await sql`
      UPDATE "usage"
      SET "reconcileReason" = ${input.reason},
          "nextCheckAt" = ${input.nextCheckAt},
          "updatedAt" = now()
      WHERE "id" = ${input.usageId}::uuid
        AND "userId" = ${input.userId}::uuid
        AND "state" IN ('running', 'unknown')
        AND (${input.reconcileVersion ?? null}::text IS NULL OR xmin::text = ${input.reconcileVersion ?? null})
      RETURNING "id"
    ` as { id: string }[];
    if (input.reconcileVersion !== undefined && rows.length === 0) {
      throw Object.assign(new Error("任务状态已变化，请重新查询"), { status: 409, code: "task_changed" });
    }
  }

  async function renewTaskCredential(input: {
    userId: string;
    usageId: string;
    tenant: TenantId;
    sealedTask: string;
    previousSealedTask: string;
    reconcileVersion: string;
  }): Promise<string | undefined> {
    const rows = await sql`
      UPDATE "usage"
      SET "sealedTask" = ${input.sealedTask},
          "reconcileReason" = NULL,
          "nextCheckAt" = ${new Date(Date.now() + 30_000)},
          "updatedAt" = now()
      WHERE "id" = ${input.usageId}::uuid
        AND "userId" = ${input.userId}::uuid
        AND "tenant" = ${input.tenant}
        AND "state" IN ('running', 'unknown')
        AND "sealedTask" = ${input.previousSealedTask}
        AND xmin::text = ${input.reconcileVersion}
      RETURNING xmin::text AS "reconcileVersion"
    ` as { reconcileVersion: string }[];
    return rows[0]?.reconcileVersion;
  }

  async function dueForReconciliation(limit = 20): Promise<UsageRecord[]> {
    const safeLimit = Math.max(1, Math.min(Math.floor(limit), 100));
    return sql.begin(async tx => {
      const dueRows = await tx`
        SELECT * FROM "usage"
        WHERE "state" IN ('running', 'unknown') AND "sealedTask" IS NOT NULL AND "nextCheckAt" IS NOT NULL AND "nextCheckAt" <= now()
        ORDER BY "nextCheckAt" ASC
        LIMIT ${safeLimit}
        FOR UPDATE SKIP LOCKED
      ` as UsageRecord[];
      const orphanRows = await tx`
        SELECT * FROM "usage"
        WHERE "state" = 'running' AND "sealedTask" IS NULL AND "updatedAt" <= now() - interval '3 minutes'
          AND ("nextCheckAt" IS NULL OR "nextCheckAt" <= now())
        ORDER BY "updatedAt" ASC
        LIMIT ${safeLimit}
        FOR UPDATE SKIP LOCKED
      ` as UsageRecord[];
      const rows = [...dueRows, ...orphanRows]
        .sort((left, right) => (left.nextCheckAt ?? left.updatedAt).getTime() - (right.nextCheckAt ?? right.updatedAt).getTime())
        .slice(0, safeLimit);
      if (rows.length === 0) return [];
      const nextLease = new Date(Date.now() + 60_000);
      const claimed: UsageRecord[] = [];
      for (const row of rows) {
        const updated = await tx`
          UPDATE "usage"
          SET "nextCheckAt" = ${nextLease}, "updatedAt" = now()
          WHERE "id" = ${row.id}::uuid
          RETURNING *, xmin::text AS "reconcileVersion"
        ` as UsageRecord[];
        claimed.push(updated[0]!);
      }
      return claimed;
    });
  }

  async function getUsageById(userId: string, usageId: string): Promise<UsageRecord | undefined> {
    if (!/^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i.test(usageId)) {
      return undefined;
    }
    const rows = await sql`
      SELECT *, xmin::text AS "reconcileVersion" FROM "usage" WHERE "id" = ${usageId}::uuid AND "userId" = ${userId}::uuid
    ` as UsageRecord[];
    return rows[0];
  }

  async function adjustBalance(input: {
    userId: string;
    delta: bigint;
    type: "recharge" | "adjust" | "gift";
    referenceType: string;
    referenceId: string;
    note: string;
  }): Promise<{ balanceAfter: string }> {
    if (input.type !== "recharge" && input.type !== "adjust" && input.type !== "gift") {
      throw Object.assign(new Error("不支持通过通用调账接口直接写入过期流水"), { status: 400 });
    }
    if (input.delta === 0n) {
      throw Object.assign(new Error("积分变动值不能为 0"), { status: 400 });
    }
    if ((input.type === "gift" || input.type === "recharge") && input.delta <= 0n) {
      throw Object.assign(new Error("赠送或充值积分必须为正数，扣减请使用调账（adjust）类型"), { status: 400 });
    }
    return sql.begin(async tx => {
      await tx`SELECT "id" FROM "users" WHERE "id" = ${input.userId}::uuid FOR UPDATE`;
      await tx`
        INSERT INTO "wallets" ("userId", "balance") VALUES (${input.userId}::uuid, 0)
        ON CONFLICT ("userId") DO NOTHING
      `;
      await tx`SELECT "ssoExpireUserAvailablePoints"(${input.userId}::uuid)`;
      const rows = await tx`
        SELECT "balance" FROM "wallets" WHERE "userId" = ${input.userId}::uuid FOR UPDATE
      ` as { balance: string }[];
      const holdSumRows = await tx`
        SELECT COALESCE(SUM("heldPoints"), 0)::text AS "heldPoints"
        FROM "holds"
        WHERE "userId" = ${input.userId}::uuid AND "state" = 'held'
      ` as { heldPoints: string }[];
      const activeHeldPoints = BigInt(holdSumRows[0]?.heldPoints ?? "0");
      const current = BigInt(rows[0]?.balance ?? "0");
      const next = current + input.delta;
      if (next < 0n) {
        throw Object.assign(new Error("调整后积分余额不能为负数"), { status: 400 });
      }
      if (next > 9223372036854775807n || (input.delta > 0n && next + activeHeldPoints > 9223372036854775807n)) {
        throw Object.assign(new Error("调整后积分余额（含预扣占用）超出系统上限"), { status: 400 });
      }
      await tx`
        UPDATE "wallets" SET "balance" = ${next.toString()}::bigint, "updatedAt" = now()
        WHERE "userId" = ${input.userId}::uuid
      `;
      await tx`
        INSERT INTO "ledger" ("id", "userId", "type", "delta", "balanceAfter", "referenceType", "referenceId", "note")
        VALUES (
          ${randomUUID()}::uuid, ${input.userId}::uuid, ${input.type}, ${input.delta.toString()}::bigint,
          ${next.toString()}::bigint, ${input.referenceType}, ${input.referenceId}, ${input.note}
        )
      `;
      return { balanceAfter: next.toString() };
    });
  }

  const expiryFailedUntil = new Map<string, number>();

  async function expirePoints(limit = 50): Promise<{ expiredUsers: number; expiredPoints: string }> {
    const safeLimit = Math.max(1, Math.min(Math.floor(limit), 200));
    const now = Date.now();
    for (const [userId, until] of expiryFailedUntil) if (until <= now) expiryFailedUntil.delete(userId);
    const dueUsers = await sql`
      SELECT DISTINCT "userId"
      FROM "pointLots"
      WHERE "available" > 0 AND "expiresAt" IS NOT NULL AND "expiresAt" <= now()
      ORDER BY "userId" ASC
      LIMIT ${safeLimit + expiryFailedUntil.size}
    ` as { userId: string }[];
    let expiredUsers = 0;
    let totalExpired = 0n;
    for (const row of dueUsers.filter(item => !expiryFailedUntil.has(item.userId)).slice(0, safeLimit)) {
      try {
        const expired = await sql.begin(async tx => {
          const res = await tx`SELECT "ssoExpireUserAvailablePoints"(${row.userId}::uuid)::text AS "expired"` as { expired: string }[];
          return BigInt(res[0]?.expired ?? "0");
        });
        if (expired > 0n) {
          expiredUsers += 1;
          totalExpired += expired;
        }
      } catch (error) {
        // ACT: 单个用户失败时冷却 1 小时后重试，避免阻塞其他用户；冷却表只在进程内。
        expiryFailedUntil.set(row.userId, now + 60 * 60 * 1000);
        console.error("积分到期处理失败", { userId: row.userId, ...formatSafeErrorSummary(error) });
      }
    }
    return { expiredUsers, expiredPoints: totalExpired.toString() };
  }

  return {
    getModelPrice,
    getUsageByRequest,
    viewUsage,
    holdForRequest,
    settleRequest,
    resolveUnknownUsageInTx,
    unknownUsageDecisions,
    prepareDispatch,
    bindTaskUpstream,
    setReconciliation,
    renewTaskCredential,
    dueForReconciliation,
    getUsageById,
    adjustBalance,
    expirePoints,
  };
}

export type SsoBilling = ReturnType<typeof createSsoBilling>;
