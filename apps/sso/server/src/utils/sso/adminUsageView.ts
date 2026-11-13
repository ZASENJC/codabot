import { buildBillingTokens, compileBillingExpr, evaluateBillingExpr } from "@coda/identity/billingExpr";
import type { TenantId } from "@coda/identity/oidc";
import { formatQuotaToPoints, type PriceSnapshot, type UsageRecord, type UsageTelemetry } from "@coda/billing";
import type { AdminContext } from "@/utils/sso/adminContext";
import { describeBillingExpr, usageStateFilterSchema } from "@/utils/sso/adminSchemas";

export type AdminUsagePricingTier = {
  name: string;
  matched: boolean;
  input: number;
  output: number;
  cacheRead?: number;
  cacheWrite?: number;
};

export type AdminUsagePricingView = {
  mode: "dynamic" | "tokens" | "perCall" | "perSecond" | "site";
  matchedTier: string | null;
  inputPer1m: number | null;
  outputPer1m: number | null;
  cacheReadPer1m: number | null;
  cacheWritePer1m: number | null;
  callPrice: number | null;
  requestedCount: number | null;
  heldPoints: string | null;
  holdState: "held" | "settled" | "released" | null;
  timeBased: boolean;
  tiers: AdminUsagePricingTier[];
};

const uuidPattern = "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$";

function defaultPathByMedia(mediaType: string): string {
  switch (mediaType) {
    case "image": return "/v1/images/generations";
    case "video": return "/v1/videos";
    case "audio": return "/v1/audio/speech";
    case "music": return "/music/v1/tasks";
    default: return "/v1/chat/completions";
  }
}

function scaleRate(value: number | undefined, scale: number): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? Number((value * scale).toPrecision(12)) : undefined;
}

function resolveExprPricingView(input: {
  expr: string;
  pointsScale: number;
  evaluatedAt: Date;
  inputTokens: number;
  outputTokens: number;
  cachedTokens: number;
  cacheCreationTokens: number;
}): Omit<AdminUsagePricingView, "heldPoints" | "holdState" | "callPrice" | "requestedCount"> | null {
  const described = describeBillingExpr(input.expr);
  if (!described) return null;
  let matchedTierName: string | null = null;
  let hitLongContext = false;
  try {
    const compiled = compileBillingExpr(input.expr);
    const tokens = buildBillingTokens({
      promptTokens: input.inputTokens,
      completionTokens: input.outputTokens,
      cachedTokens: input.cachedTokens,
      cacheCreationTokens: input.cacheCreationTokens,
    }, compiled.vars);
    const evaluated = evaluateBillingExpr(compiled, tokens, { at: input.evaluatedAt });
    matchedTierName = evaluated.tier;
    if (described.longContext) {
      const probe = evaluateBillingExpr(
        compiled,
        { p: 1, c: 0, len: Math.max(0, input.inputTokens), cr: 0, cc: 0, cc1h: 0, img: 0, imgCr: 0, imgO: 0, ai: 0, ao: 0 },
        { at: new Date("2026-01-04T12:00:00Z") },
      );
      hitLongContext = Math.abs(probe.cost - described.longContext.input) < 1e-9
        && Math.abs(described.longContext.input - described.base.input) > 1e-9;
    }
  } catch {
    matchedTierName = null;
  }

  const toTier = (name: string, matched: boolean, rates: typeof described.base): AdminUsagePricingTier => ({
    name,
    matched,
    input: scaleRate(rates.input, input.pointsScale) ?? 0,
    output: scaleRate(rates.output, input.pointsScale) ?? 0,
    ...(rates.cacheRead !== undefined ? { cacheRead: scaleRate(rates.cacheRead, input.pointsScale) } : {}),
    ...(rates.cacheWrite !== undefined ? { cacheWrite: scaleRate(rates.cacheWrite, input.pointsScale) } : {}),
  });

  const baseName = !hitLongContext && matchedTierName ? matchedTierName : "base";
  const longName = hitLongContext && matchedTierName ? matchedTierName : "longContext";
  const tiers: AdminUsagePricingTier[] = [
    toTier(baseName, !hitLongContext, described.base),
    ...(described.longContext ? [toTier(longName, hitLongContext, described.longContext)] : []),
  ];
  const activeTier = tiers.find(tier => tier.matched) ?? tiers[0]!;
  return {
    mode: described.longContext || described.timeBased || Boolean(matchedTierName) ? "dynamic" : "tokens",
    matchedTier: activeTier.name,
    inputPer1m: activeTier.input,
    outputPer1m: activeTier.output,
    cacheReadPer1m: activeTier.cacheRead ?? null,
    cacheWritePer1m: activeTier.cacheWrite ?? null,
    timeBased: described.timeBased,
    tiers,
  };
}

function buildUsagePricingView(row: {
  tenant: TenantId;
  inputTokens: number;
  outputTokens: number;
  cachedTokens: number;
  cacheCreationTokens: number;
  createdAt: Date;
  heldPoints: string | null;
  holdState: "held" | "settled" | "released" | null;
  priceSnapshot: PriceSnapshot | null;
  telemetry: UsageTelemetry | null;
}): AdminUsagePricingView {
  const heldPoints = row.heldPoints !== null ? formatQuotaToPoints(row.heldPoints) : null;
  const holdState = row.holdState ?? null;
  const snapshot = row.priceSnapshot;

  if (snapshot) {
    const exact = snapshot.exactPricing;
    const pointsScale = Number(exact?.pointsPerUsd ?? "1") || 1;
    const ratio = typeof exact?.groupRatio === "number" && exact.groupRatio > 0 ? exact.groupRatio : 1;
    if (snapshot.billingMode === "perCall" && exact?.billingExpr) {
      // 任务用量表达式：按快照冻结的时长、次数与分辨率求出本次任务基础价（未乘分组倍率）。
      let callPrice: number | null = null;
      let matchedTier: string | null = null;
      try {
        const seconds = snapshot.requestedDurationSeconds;
        const evaluated = evaluateBillingExpr(
          compileBillingExpr(exact.billingExpr),
          { p: 0, c: 0, len: 0, cr: 0, cc: 0, cc1h: 0, img: 0, imgCr: 0, imgO: 0, ai: 0, ao: 0 },
          {
            at: new Date(exact.evaluatedAtMs ?? row.createdAt.getTime()),
            usage: {
              ...(seconds !== undefined ? { seconds } : {}),
              requests: snapshot.requestedCount ?? 1,
              ...(snapshot.requestedResolution ? { resolution: snapshot.requestedResolution } : {}),
            },
          },
        );
        callPrice = Number((evaluated.cost * pointsScale).toPrecision(12));
        matchedTier = evaluated.tier;
      } catch {
        callPrice = null;
      }
      return {
        mode: "perCall",
        matchedTier,
        inputPer1m: null,
        outputPer1m: null,
        cacheReadPer1m: null,
        cacheWritePer1m: null,
        callPrice,
        requestedCount: 1,
        heldPoints,
        holdState,
        timeBased: false,
        tiers: [],
      };
    }
    if (snapshot.billingMode === "perCall") {
      const exactCall = exact?.pointsPerCallExact ? Number(exact.pointsPerCallExact) : Number(formatQuotaToPoints(snapshot.pointsPerCall || "0"));
      const baseCall = Number.isFinite(exactCall) ? Number((exactCall / (exact?.pointsPerCallExact ? ratio : 1)).toPrecision(12)) : null;
      return {
        mode: "perCall",
        matchedTier: null,
        inputPer1m: null,
        outputPer1m: null,
        cacheReadPer1m: null,
        cacheWritePer1m: null,
        callPrice: baseCall,
        requestedCount: snapshot.requestedCount ?? 1,
        heldPoints,
        holdState,
        timeBased: false,
        tiers: [],
      };
    }
    if (snapshot.billingMode === "tokens" && exact?.billingExpr) {
      const exprView = resolveExprPricingView({
        expr: exact.billingExpr,
        pointsScale,
        evaluatedAt: new Date(exact.evaluatedAtMs ?? row.createdAt.getTime()),
        inputTokens: row.inputTokens,
        outputTokens: row.outputTokens,
        cachedTokens: row.cachedTokens,
        cacheCreationTokens: row.cacheCreationTokens,
      });
      if (exprView) {
        return { ...exprView, callPrice: null, requestedCount: null, heldPoints, holdState };
      }
    }
    if (snapshot.billingMode === "tokens") {
      const rawIn = exact?.inputPointsPer1mExact ? Number(exact.inputPointsPer1mExact) / ratio : null;
      const rawOut = exact?.outputPointsPer1mExact ? Number(exact.outputPointsPer1mExact) / ratio : null;
      const inputPer1m = rawIn !== null && Number.isFinite(rawIn) ? Number(rawIn.toPrecision(12)) : null;
      const outputPer1m = rawOut !== null && Number.isFinite(rawOut) ? Number(rawOut.toPrecision(12)) : null;
      return {
        mode: "tokens",
        matchedTier: inputPer1m !== null ? "base" : null,
        inputPer1m,
        outputPer1m,
        cacheReadPer1m: null,
        cacheWritePer1m: null,
        callPrice: null,
        requestedCount: null,
        heldPoints,
        holdState,
        timeBased: false,
        tiers: inputPer1m !== null && outputPer1m !== null ? [{ name: "base", matched: true, input: inputPer1m, output: outputPer1m }] : [],
      };
    }
  }

  const sitePricing = row.telemetry?.pricing;
  if (sitePricing) {
    if (sitePricing.quotaType === 1) {
      return {
        mode: "perCall",
        matchedTier: null,
        inputPer1m: null,
        outputPer1m: null,
        cacheReadPer1m: null,
        cacheWritePer1m: null,
        callPrice: sitePricing.callPrice ?? null,
        requestedCount: 1,
        heldPoints: null,
        holdState: null,
        timeBased: false,
        tiers: [],
      };
    }
    if (sitePricing.billingExpr) {
      const exprView = resolveExprPricingView({
        expr: sitePricing.billingExpr,
        pointsScale: 1,
        evaluatedAt: row.createdAt,
        inputTokens: row.inputTokens,
        outputTokens: row.outputTokens,
        cachedTokens: row.cachedTokens,
        cacheCreationTokens: row.cacheCreationTokens,
      });
      if (exprView) {
        return { ...exprView, callPrice: null, requestedCount: null, heldPoints: null, holdState: null };
      }
    }
    const inputPer1m = sitePricing.input ?? null;
    const outputPer1m = sitePricing.output ?? null;
    return {
      mode: "tokens",
      matchedTier: inputPer1m !== null ? "base" : null,
      inputPer1m,
      outputPer1m,
      cacheReadPer1m: sitePricing.cacheRead ?? null,
      cacheWritePer1m: sitePricing.cacheWrite ?? null,
      callPrice: null,
      requestedCount: null,
      heldPoints: null,
      holdState: null,
      timeBased: false,
      tiers: inputPer1m !== null && outputPer1m !== null
        ? [{
            name: "base",
            matched: true,
            input: inputPer1m,
            output: outputPer1m,
            ...(sitePricing.cacheRead !== undefined ? { cacheRead: sitePricing.cacheRead } : {}),
            ...(sitePricing.cacheWrite !== undefined ? { cacheWrite: sitePricing.cacheWrite } : {}),
          }]
        : [],
    };
  }

  return {
    mode: row.tenant === "coda" ? (snapshot?.billingMode ?? "tokens") : "site",
    matchedTier: null,
    inputPer1m: null,
    outputPer1m: null,
    cacheReadPer1m: null,
    cacheWritePer1m: null,
    callPrice: null,
    requestedCount: null,
    heldPoints,
    holdState,
    timeBased: false,
    tiers: [],
  };
}

export async function readAdminUsage(
  sql: AdminContext["sql"],
  billing: AdminContext["billing"],
  query: { limit: number; offset: number; userId?: string },
  rawState: unknown,
) {
  const usageState = usageStateFilterSchema.parse(rawState === "" ? undefined : rawState);
  const rows = await sql`
    SELECT us."id", us."userId", us."tenant", us."requestId", us."modelId", us."mediaType", us."channelId",
           us."inputTokens", us."outputTokens", us."cachedTokens", us."cacheCreationTokens",
           us."pointsCharged"::text AS "pointsCharged",
           us."platformSubsidyPoints"::text AS "platformSubsidyPoints",
           us."state", us."reconcileReason", us."telemetry", us."createdAt", us."updatedAt", us."sealedTask", us."nextCheckAt",
           u."username", u."displayName", u."email" AS "userEmail", u."subject" AS "userSubject",
           COALESCE(c."name", hc."name") AS "channelName",
           COALESCE(c."baseUrl", hc."baseUrl") AS "channelBaseUrl",
           h."heldPoints"::text AS "heldPoints",
           h."state" AS "holdState",
           h."priceSnapshot",
           bg."label" AS "currentBillingGroupLabel"
    FROM "usage" us
    LEFT JOIN "users" u ON u."id" = us."userId"
    LEFT JOIN "holds" h ON h."userId" = us."userId" AND h."requestId" = us."requestId"
    LEFT JOIN "channels" c ON c."id" = us."channelId"
    LEFT JOIN "channels" hc ON us."channelId" IS NULL
      AND (h."priceSnapshot"->'routing'->>'sourceChannelId') ~* ${uuidPattern}
      AND hc."id" = (h."priceSnapshot"->'routing'->>'sourceChannelId')::uuid
    LEFT JOIN "billingGroups" bg ON (h."priceSnapshot"->'routing'->>'billingGroupId') ~* ${uuidPattern}
      AND bg."id" = (h."priceSnapshot"->'routing'->>'billingGroupId')::uuid
    WHERE (${query.userId ?? null}::uuid IS NULL OR us."userId" = ${query.userId ?? null}::uuid)
      AND (${usageState ?? null}::text IS NULL OR us."state" = ${usageState ?? null})
    ORDER BY us."createdAt" DESC, us."id" DESC
    LIMIT ${query.limit} OFFSET ${query.offset}
  ` as {
    id: string;
    userId: string;
    tenant: TenantId;
    requestId: string;
    modelId: string;
    mediaType: string;
    channelId: string | null;
    inputTokens: number;
    outputTokens: number;
    cachedTokens: number;
    cacheCreationTokens: number;
    pointsCharged: string;
    platformSubsidyPoints: string;
    state: string;
    reconcileReason?: string | null;
    telemetry: UsageTelemetry | null;
    createdAt: Date;
    updatedAt: Date;
    sealedTask: string | null;
    nextCheckAt: Date | null;
    username: string | null;
    displayName: string | null;
    userEmail: string | null;
    userSubject: string | null;
    channelName: string | null;
    channelBaseUrl: string | null;
    heldPoints: string | null;
    holdState: "held" | "settled" | "released" | null;
    priceSnapshot: PriceSnapshot | null;
    currentBillingGroupLabel: string | null;
  }[];

  return {
    items: rows.map(r => {
      const resolveDecisions = billing.unknownUsageDecisions(r as unknown as UsageRecord);
      const inputTokens = Number(r.inputTokens);
      const outputTokens = Number(r.outputTokens);
      const cachedTokens = Number(r.cachedTokens);
      const cacheCreationTokens = Number(r.cacheCreationTokens);
      const telemetry = r.telemetry && typeof r.telemetry === "object" ? r.telemetry : null;
      const snapshot = r.priceSnapshot && typeof r.priceSnapshot === "object" ? r.priceSnapshot : null;
      const effectiveChannelId = r.channelId ?? snapshot?.routing?.sourceChannelId ?? null;
      const groupRatio = typeof snapshot?.exactPricing?.groupRatio === "number"
        ? snapshot.exactPricing.groupRatio
        : (typeof telemetry?.groupRatio === "number" ? telemetry.groupRatio : null);

      return {
        id: r.id,
        userId: r.userId,
        tenant: r.tenant,
        requestId: r.requestId,
        modelId: r.modelId,
        mediaType: r.mediaType,
        channelId: effectiveChannelId,
        channelName: r.channelName ?? null,
        upstreamOrigin: telemetry?.upstreamOrigin ?? r.channelBaseUrl ?? snapshot?.routing?.baseUrl ?? null,
        user: {
          username: r.username ?? null,
          displayName: r.displayName ?? null,
          email: r.userEmail ?? null,
          subject: r.userSubject ?? null,
        },
        groupLabel: telemetry?.billingGroupLabel ?? r.currentBillingGroupLabel ?? null,
        upstreamGroup: snapshot?.routing?.upstreamGroupId ?? telemetry?.groupId ?? snapshot?.exactPricing?.group ?? null,
        groupRatio,
        stream: typeof telemetry?.stream === "boolean" ? telemetry.stream : (r.mediaType === "text" ? null : false),
        requestPath: telemetry?.requestPath ?? defaultPathByMedia(r.mediaType),
        reasoningEffort: telemetry?.reasoningEffort ?? null,
        firstTokenMs: typeof telemetry?.firstTokenMs === "number" && telemetry.firstTokenMs > 0 ? telemetry.firstTokenMs : null,
        durationMs: typeof telemetry?.durationMs === "number" && telemetry.durationMs > 0 ? telemetry.durationMs : null,
        inputTokens,
        outputTokens,
        cachedTokens,
        cacheCreationTokens,
        pointsCharged: formatQuotaToPoints(r.pointsCharged),
        platformSubsidyPoints: formatQuotaToPoints(r.platformSubsidyPoints),
        pricing: buildUsagePricingView({
          tenant: r.tenant,
          inputTokens,
          outputTokens,
          cachedTokens,
          cacheCreationTokens,
          createdAt: r.createdAt,
          heldPoints: r.heldPoints,
          holdState: r.holdState,
          priceSnapshot: snapshot,
          telemetry,
        }),
        state: r.state,
        reconcileReason: r.reconcileReason ?? null,
        resolvable: resolveDecisions.length > 0,
        resolveDecisions,
        createdAt: r.createdAt.toISOString(),
        updatedAt: r.updatedAt.toISOString(),
      };
    }),
    limit: query.limit,
    offset: query.offset,
  };
}
