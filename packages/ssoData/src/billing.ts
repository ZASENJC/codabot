import { randomUUID } from "node:crypto";
import type { TenantId } from "@coda/identity/oidc";
import {
  calculatePointsFromSnapshot, formatQuotaToPoints, isValidCallCount, isValidDurationSeconds, isValidTokenCount,
  parseCodaModelRef, resolveCodaGroupRatio, safeTokenCount, scaleExactDecimalRate, taskUsageKeysOf, type ExactPricingSnapshot,
  type ModelPriceRecord, type PriceRoutingSnapshot, type PriceSnapshot, type PublicUsageView, type RequestedMedia,
  type SettleRequestInput, type UnknownUsageDecision, type UsageRecord, type UsageTelemetry,
} from "@coda/billing";
import { declaredEndpointsOf, preferredEndpointFromProtocol } from "@coda/identity/endpoints";
import { formatSafeErrorSummary } from "@coda/server-kit/response";
import type { SsoDatabase } from "./database";
import { resolveGroupEndpointDeclaration } from "./endpointDeclaration";
import {
  evaluateRouteEntry,
  formatPolicyRevision,
  isSamePolicyRevision,
  parseRouteGroupModelPolicyRow,
  parseRouteGroupPolicyRow,
  type RawRouteGroupPolicyRow,
  type RouteGroupModelPolicy,
  type RouteGroupPolicy,
} from "./groupPolicies";
import { inferRouteEntryMediaType } from "./routeEntries";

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

  function cleanTelemetry(telemetry: UsageTelemetry | undefined): UsageTelemetry | null {
    if (!telemetry) return null;
    const entries = Object.entries(telemetry).filter(([, value]) => value !== undefined);
    return entries.length > 0 ? (Object.fromEntries(entries) as UsageTelemetry) : null;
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

  type RawModelPriceRow = ModelPriceRecord & {
    pricingSourceChannelId: string | null;
    pricingSyncedAt: Date | null;
    billingGroupId: string | null;
    billingGroupReason: string | null;
  };

  type RawPricingSourceState = {
    sourceChannelId: string | null;
    catalogSourceRevision: string | null;
    channelEnabled: boolean;
    catalogRevision: string | null;
    catalogSyncStatus: string | null;
    lastSuccessAt: Date | null;
  };

  type RawGroupRouteRow = {
    billingGroupId: string;
    billingGroupLabel: string;
    billingGroupRatio: number | null;
    // 分组倍率折扣基点（10000 为原价），预扣与展示都乘在本地倍率上。
    billingGroupDiscountBps: number | null;
    sourceChannelId: string | null;
    upstreamGroupId: string | null;
    sealedApiKey: string | null;
    credentialRevision: string | null;
    bindingRevision: string | null;
    groupSyncStatus: string;
    // 当前模型是否属于该分组（modelBillingGroups）；用户可选非主分组，不能只比对 modelPrices.billingGroupId。
    isMember: boolean;
    baseUrl: string;
    downloadOrigins: string[];
    channelEnabled: boolean;
    catalogRevision: string;
    catalogSyncStatus: string;
    lastSuccessAt: Date | null;
    groupSupportedProtocols?: unknown;
    groupSupportedEndpoints?: unknown;
    groupPolicy?: RouteGroupPolicy;
    groupModelPolicy?: RouteGroupModelPolicy;
  };

  function isPricingSourceValid(base: RawModelPriceRow, pricingSource: RawPricingSourceState | undefined): boolean {
    if (!pricingSource || !pricingSource.sourceChannelId || !base.pricingSourceChannelId || !base.pricingSyncedAt) {
      return false;
    }
    if (base.pricingSourceChannelId.toLowerCase() !== pricingSource.sourceChannelId.toLowerCase()) {
      return false;
    }
    if (base.pricingSyncStatus !== "synced" && base.pricingSyncStatus !== "stale") {
      return false;
    }
    if (!pricingSource.channelEnabled || !pricingSource.lastSuccessAt) {
      return false;
    }
    if (pricingSource.catalogSyncStatus !== "synced" && pricingSource.catalogSyncStatus !== "stale") {
      return false;
    }
    if (!pricingSource.catalogSourceRevision || pricingSource.catalogSourceRevision !== pricingSource.catalogRevision) {
      return false;
    }
    return true;
  }

  function resolveRoutedModelPrice(
    base: RawModelPriceRow,
    pricingSource: RawPricingSourceState | undefined,
    route: RawGroupRouteRow | undefined,
  ):
    | { ok: false; reason: "pricing_source_unavailable" | "route_unavailable" | "invalid_exact_price" }
    | { ok: true; record: ModelPriceRecord; exactPricing: ExactPricingSnapshot; routing: PriceRoutingSnapshot } {
    if (!isPricingSourceValid(base, pricingSource)) {
      return { ok: false, reason: "pricing_source_unavailable" };
    }
    if (!route) return { ok: false, reason: "route_unavailable" };
    const baseGroupRatio = Number(route.billingGroupRatio);
    const groupId = route.billingGroupId?.toLowerCase() ?? "";
    const channelId = route.sourceChannelId?.toLowerCase() ?? "";
    const upstreamGroupId = route.upstreamGroupId?.trim() ?? "";
    const bindingRevNum = Number(route.bindingRevision);
    if (
      base.billingGroupReason ||
      !route.isMember ||
      !Number.isFinite(baseGroupRatio) ||
      baseGroupRatio <= 0 ||
      baseGroupRatio > 1000 ||
      !channelId ||
      !upstreamGroupId ||
      !route.sealedApiKey ||
      !route.credentialRevision ||
      !route.bindingRevision ||
      !Number.isSafeInteger(bindingRevNum) ||
      bindingRevNum < 1 ||
      route.credentialRevision !== route.catalogRevision ||
      (route.groupSyncStatus !== "synced" && route.groupSyncStatus !== "stale") ||
      (route.catalogSyncStatus !== "synced" && route.catalogSyncStatus !== "stale") ||
      !route.lastSuccessAt ||
      !route.channelEnabled
    ) {
      return { ok: false, reason: "route_unavailable" };
    }
    try {
      const aad = `billingGroup:${groupId}:${channelId}:${upstreamGroupId}`;
      const apiKey = unseal<string>(route.sealedApiKey, aad);
      if (typeof apiKey !== "string" || !apiKey.trim()) {
        return { ok: false, reason: "route_unavailable" };
      }
    } catch {
      return { ok: false, reason: "route_unavailable" };
    }

    if (!base.pricingPointsPerUsd) {
      return { ok: false, reason: "invalid_exact_price" };
    }

    const discounted = resolveCodaGroupRatio(baseGroupRatio, Number(route.billingGroupDiscountBps));
    const groupRatio = discounted.ratio;
    const groupRatioText = discounted.ratioText;
    const discountMeta = discounted.originalGroupRatio !== undefined
      ? {
          ...(discounted.groupDiscountBps !== undefined ? { groupDiscountBps: discounted.groupDiscountBps } : {}),
          originalGroupRatio: discounted.originalGroupRatio,
        }
      : {};

    let exactPricing: ExactPricingSnapshot | undefined;
    let inputPointsPer1m = "0";
    let outputPointsPer1m = "0";
    let pointsPerCall = "0";
    let pricingInputPer1mText: string | null = null;
    let pricingOutputPer1mText: string | null = null;
    let pricingPerCallText: string | null = null;

    if (base.billingMode === "tokens") {
      const scaledIn = scaleExactDecimalRate(base.pricingInputPer1mText, groupRatioText);
      const scaledOut = scaleExactDecimalRate(base.pricingOutputPer1mText, groupRatioText);
      if (scaledIn && scaledOut) {
        inputPointsPer1m = scaledIn.quota;
        outputPointsPer1m = scaledOut.quota;
        pricingInputPer1mText = scaledIn.text;
        pricingOutputPer1mText = scaledOut.text;
        exactPricing = {
          rateUnit: "points",
          pointsPerUsd: String(base.pricingPointsPerUsd),
          group: route.billingGroupId,
          groupRatio,
          ...discountMeta,
          ...(base.pricingModelRatio !== null && base.pricingModelRatio !== undefined ? { modelRatio: Number(base.pricingModelRatio) } : {}),
          ...(base.pricingCompletionRatio !== null && base.pricingCompletionRatio !== undefined ? { completionRatio: Number(base.pricingCompletionRatio) } : {}),
          inputPointsPer1mExact: scaledIn.text,
          outputPointsPer1mExact: scaledOut.text,
          ...(base.pricingBillingExpr ? { billingExpr: base.pricingBillingExpr, evaluatedAtMs: Date.now() } : {}),
        };
      }
    } else if (base.billingMode === "perCall" && base.pricingBillingExpr) {
      // 任务用量表达式（视频按秒、按次、按分辨率）：无固定单价，预扣与结算按快照中的请求用量求值。
      exactPricing = {
        rateUnit: "points",
        pointsPerUsd: String(base.pricingPointsPerUsd),
        group: route.billingGroupId,
        groupRatio,
        ...discountMeta,
        billingExpr: base.pricingBillingExpr,
        evaluatedAtMs: Date.now(),
      };
    } else if (base.billingMode === "perCall") {
      const scaledCall = scaleExactDecimalRate(base.pricingPerCallText, groupRatioText);
      if (scaledCall) {
        pointsPerCall = scaledCall.quota;
        pricingPerCallText = scaledCall.text;
        exactPricing = {
          rateUnit: "points",
          pointsPerUsd: String(base.pricingPointsPerUsd),
          group: route.billingGroupId,
          groupRatio,
          ...discountMeta,
          ...(base.pricingModelRatio !== null && base.pricingModelRatio !== undefined ? { modelRatio: Number(base.pricingModelRatio) } : {}),
          ...(base.pricingModelPrice !== null && base.pricingModelPrice !== undefined ? { modelPrice: Number(base.pricingModelPrice) } : {}),
          pointsPerCallExact: scaledCall.text,
        };
      }
    }

    if (!exactPricing) {
      return { ok: false, reason: "invalid_exact_price" };
    }

    const declaration = resolveGroupEndpointDeclaration(
      route.groupSupportedProtocols,
      route.groupSupportedEndpoints,
      base.specs?.supportedProtocols,
    );
    const declared = declaredEndpointsOf(declaration);
    const entryMediaType = inferRouteEntryMediaType(base.modelId, base.mediaType, undefined, declared);
    const modelPreferredEndpoint = base.mediaType === "text"
      ? preferredEndpointFromProtocol(base.specs?.preferredProtocol)
      : undefined;
    const evaluated = evaluateRouteEntry(
      {
        upstreamModelId: base.modelId,
        groupKey: groupId,
        mediaType: entryMediaType,
        ...(declared.length ? { declaredEndpoints: declared } : {}),
        ...(modelPreferredEndpoint ? { modelPreferredEndpoint } : {}),
      },
      route.groupPolicy,
      { modelPolicy: route.groupModelPolicy },
    );
    if (!evaluated.listed) {
      return { ok: false, reason: "route_unavailable" };
    }

    const {
      supportedProtocols: _prevProtocols,
      supportedEndpoints: _prevEndpoints,
      preferredEndpoint: _prevPreferredEndpoint,
      preferredProtocol: _prevPreferredProtocol,
      ...restSpecs
    } = base.specs ?? {};

    const record: ModelPriceRecord = {
      ...base,
      specs: {
        ...restSpecs,
        ...(base.mediaType === "text" && evaluated.effectiveEndpoints.length ? { supportedEndpoints: evaluated.effectiveEndpoints } : {}),
        ...(base.mediaType === "text" && evaluated.supportedProtocols?.length ? { supportedProtocols: evaluated.supportedProtocols } : {}),
        ...(base.mediaType === "text" && evaluated.preferredEndpoint ? { preferredEndpoint: evaluated.preferredEndpoint } : {}),
        ...(base.mediaType === "text" && evaluated.preferredProtocol ? { preferredProtocol: evaluated.preferredProtocol } : {}),
      },
      inputPointsPer1m,
      outputPointsPer1m,
      pointsPerCall,
      pointsPerSecond: "0",
      pricingGroup: upstreamGroupId,
      pricingGroupRatio: groupRatio,
      pricingInputPer1mText,
      pricingOutputPer1mText,
      pricingPerCallText,
      billingGroupId: route.billingGroupId,
      billingGroupLabel: route.billingGroupLabel,
      billingGroupRatio: groupRatio,
      billingGroupReason: null,
      sourceChannelId: route.sourceChannelId,
      upstreamGroupId,
      credentialRevision: route.credentialRevision,
      bindingRevision: route.bindingRevision,
      policyRevision: evaluated.policyRevision,
      effectiveEndpoints: evaluated.effectiveEndpoints,
      ...(evaluated.endpointConstrained ? { endpointConstrained: true } : {}),
      entryMediaType,
    };

    const routing: PriceRoutingSnapshot = {
      billingGroupId: route.billingGroupId,
      sourceChannelId: route.sourceChannelId!,
      upstreamGroupId,
      credentialRevision: route.credentialRevision,
      bindingRevision: route.bindingRevision,
      policyRevision: evaluated.policyRevision,
      effectiveEndpoints: evaluated.effectiveEndpoints,
      ...(evaluated.endpointConstrained ? { endpointConstrained: true } : {}),
      entryMediaType,
      baseUrl: route.baseUrl,
      downloadOrigins: route.downloadOrigins ?? [],
      sealedApiKey: route.sealedApiKey,
    };

    return { ok: true, record, exactPricing, routing };
  }

  // 统一锁序：pricingSyncState(id=1) -> channels(id ASC) -> channelCatalogs(channelId ASC) -> billingGroups(id ASC) -> modelPrices(modelId ASC)
  // modelBillingGroups 只由持有 ssoAdmin:write 独占锁的重算写入，调用方持共享锁读取即可，不逐行加锁。
  // 未指定分组时走主分组（modelPrices.billingGroupId），指定分组时必须是该模型的所属分组之一。
  async function lockModelAndRoutesInTx(
    tx: SsoDatabase["sql"],
    modelId: string,
    expected?: { billingGroupId?: string; routeChannelId?: string },
  ): Promise<{
    basePrice: RawModelPriceRow | undefined;
    pricingSource: RawPricingSourceState | undefined;
    route: RawGroupRouteRow | undefined;
    concurrentChanged: boolean;
  }> {
    const expectedGroupId = expected?.billingGroupId?.toLowerCase() ?? null;
    const preRows = await tx`
      SELECT ps."sourceChannelId" AS "priceChannelId",
             mp."billingGroupId",
             bg."sourceChannelId" AS "routeChannelId"
      FROM "pricingSyncState" ps
      LEFT JOIN "modelPrices" mp ON mp."modelId" = ${modelId}
      LEFT JOIN "billingGroups" bg ON bg."id" = COALESCE(${expectedGroupId}::uuid, mp."billingGroupId")
      WHERE ps."id" = 1
    ` as { priceChannelId: string | null; billingGroupId: string | null; routeChannelId: string | null }[];
    const pre = preRows[0];
    const targetGroupId = expectedGroupId ?? pre?.billingGroupId?.toLowerCase() ?? null;
    const candidateChannels = [...new Set(
      [pre?.priceChannelId, pre?.routeChannelId, expected?.routeChannelId]
        .filter((id): id is string => typeof id === "string" && id.length > 0)
        .map(id => id.toLowerCase()),
    )].sort();

    const psRows = await tx`
      SELECT "sourceChannelId", "catalogSourceRevision"::text AS "catalogSourceRevision"
      FROM "pricingSyncState"
      WHERE "id" = 1
      FOR SHARE
    ` as { sourceChannelId: string | null; catalogSourceRevision: string | null }[];
    const ps = psRows[0];

    type LockedChannel = { id: string; baseUrl: string; downloadOrigins: string[]; enabled: boolean };
    type LockedCatalog = { channelId: string; sourceRevision: string; syncStatus: string; lastSuccessAt: Date | null };
    const channelMap = new Map<string, LockedChannel>();
    const catalogMap = new Map<string, LockedCatalog>();

    // ACT: 逐个按升序加锁，而非 ANY(${candidateChannels}::uuid[])。
    // Bun SQL 在部分版本把单元素数组序列化成标量串，Postgres 报 malformed array literal；
    // candidateChannels 已按 id 升序去重，逐条等值加锁保持同一锁序、避开数组绑定。
    for (const channelId of candidateChannels) {
      const chRows = await tx`
        SELECT "id", "baseUrl", "downloadOrigins", "enabled"
        FROM "channels"
        WHERE "id" = ${channelId}::uuid
        FOR SHARE
      ` as LockedChannel[];
      for (const ch of chRows) channelMap.set(ch.id.toLowerCase(), ch);

      const ccRows = await tx`
        SELECT "channelId", "sourceRevision"::text AS "sourceRevision", "syncStatus", "lastSuccessAt"
        FROM "channelCatalogs"
        WHERE "channelId" = ${channelId}::uuid
        FOR SHARE
      ` as LockedCatalog[];
      for (const cc of ccRows) catalogMap.set(cc.channelId.toLowerCase(), cc);
    }

    type LockedGroup = {
      id: string;
      label: string;
      ratio: number | null;
      discountBps: number | null;
      sourceChannelId: string | null;
      upstreamGroupId: string | null;
      sealedApiKey: string | null;
      credentialRevision: string | null;
      bindingRevision: string | null;
      syncStatus: string;
    };
    let lockedGroup: LockedGroup | undefined;
    let lockedPolicy: RouteGroupPolicy | undefined;
    let lockedModelPolicy: RouteGroupModelPolicy | undefined;
    if (targetGroupId) {
      const bgRows = await tx`
        SELECT "id", "label", "ratio", "discountBps", "sourceChannelId", "upstreamGroupId", "sealedApiKey",
               "credentialRevision"::text AS "credentialRevision", "bindingRevision"::text AS "bindingRevision",
               "syncStatus"
        FROM "billingGroups"
        WHERE "id" = ${targetGroupId}::uuid
        FOR SHARE
      ` as LockedGroup[];
      lockedGroup = bgRows[0];
      // routeGroupPolicies / routeGroupModelPolicies 只在持有 ssoAdmin:write 独占锁的管理事务中写入；预扣与派发已持共享锁，只读查询即可（保持 codaGateway 纯只读权限）。
      const policyRows = await tx`
        SELECT rgp."tenant", rgp."groupKey", rgp."billingGroupId", rgp."hidden", rgp."endpointMode",
               to_jsonb(rgp."endpoints") AS "endpoints",
               rgp."preferredEndpoint", rgp."modelFilterMode",
               to_jsonb(rgp."modelFilter") AS "modelFilter",
               rgp."note", rgp."revision"::text AS "revision", rgp."updatedAt",
               rgmp."hidden" AS "modelPolicyHidden",
               rgmp."endpointMode" AS "modelPolicyEndpointMode",
               to_jsonb(rgmp."endpoints") AS "modelPolicyEndpoints",
               rgmp."preferredEndpoint" AS "modelPolicyPreferredEndpoint",
               rgmp."revision"::text AS "modelPolicyRevision",
               rgmp."updatedAt" AS "modelPolicyUpdatedAt"
        FROM "routeGroupPolicies" rgp
        LEFT JOIN "routeGroupModelPolicies" rgmp
          ON rgmp."tenant" = rgp."tenant" AND rgmp."groupKey" = rgp."groupKey" AND rgmp."modelId" = ${modelId}
        WHERE rgp."tenant" = 'coda' AND rgp."billingGroupId" = ${targetGroupId}::uuid
      ` as (RawRouteGroupPolicyRow & {
        modelPolicyHidden: boolean | null;
        modelPolicyEndpointMode: string | null;
        modelPolicyEndpoints: unknown;
        modelPolicyPreferredEndpoint: string | null;
        modelPolicyRevision: string | null;
        modelPolicyUpdatedAt: Date | null;
      })[];
      if (policyRows[0]) {
        lockedPolicy = parseRouteGroupPolicyRow(policyRows[0]);
        if (policyRows[0].modelPolicyRevision !== null) {
          lockedModelPolicy = parseRouteGroupModelPolicyRow({
            tenant: "coda",
            groupKey: lockedPolicy.groupKey,
            modelId,
            hidden: policyRows[0].modelPolicyHidden === true,
            endpointMode: policyRows[0].modelPolicyEndpointMode ?? "inherit",
            endpoints: policyRows[0].modelPolicyEndpoints,
            preferredEndpoint: policyRows[0].modelPolicyPreferredEndpoint,
            revision: policyRows[0].modelPolicyRevision,
            ...(policyRows[0].modelPolicyUpdatedAt ? { updatedAt: policyRows[0].modelPolicyUpdatedAt } : {}),
          });
        }
      }
    }

    const mpRows = await tx`
      SELECT "modelId", "label", "mediaType", "billingMode", "inputPointsPer1m", "outputPointsPer1m",
             "pointsPerCall", "pointsPerSecond", "defaultMaxTokens", "enabled", "specs",
             "pricingSourceChannelId", "pricingSyncedAt",
             "pricingPointsPerUsd"::text AS "pricingPointsPerUsd", "pricingGroup", "pricingGroupRatio",
             "pricingModelRatio", "pricingCompletionRatio", "pricingModelPrice",
             "pricingInputPer1mText", "pricingOutputPer1mText", "pricingPerCallText", "pricingBillingExpr",
             "pricingSyncStatus", "pricingSyncReason", "billingGroupId", "billingGroupReason"
      FROM "modelPrices"
      WHERE "modelId" = ${modelId}
      FOR SHARE
    ` as RawModelPriceRow[];
    const basePrice = mpRows[0];
    const memberRows = basePrice && targetGroupId
      ? await tx`
          SELECT 1 FROM "modelBillingGroups"
          WHERE "modelId" = ${modelId} AND "billingGroupId" = ${targetGroupId}::uuid
        ` as unknown[]
      : [];

    const lockedPriceChannelId = ps?.sourceChannelId?.toLowerCase() ?? null;
    const lockedPrimaryGroupId = basePrice?.billingGroupId?.toLowerCase() ?? null;
    const lockedRouteChannelId = lockedGroup?.sourceChannelId?.toLowerCase() ?? null;
    const cmeRows = basePrice && lockedRouteChannelId
      ? await tx`
          SELECT "supportedProtocols", "supportedEndpoints"
          FROM "channelModelEndpoints"
          WHERE "channelId" = ${lockedRouteChannelId}::uuid AND "modelId" = ${modelId}
        ` as { supportedProtocols: unknown; supportedEndpoints: unknown }[]
      : [];
    const concurrentChanged = Boolean(
      (lockedPriceChannelId && !candidateChannels.includes(lockedPriceChannelId)) ||
      // 未指定分组时按主分组路由，主分组在预读与加锁之间变化须重新提交；指定分组由归属核对兜底。
      (!expectedGroupId && lockedPrimaryGroupId && lockedPrimaryGroupId !== targetGroupId) ||
      (lockedRouteChannelId && !candidateChannels.includes(lockedRouteChannelId)),
    );

    const priceChannel = lockedPriceChannelId ? channelMap.get(lockedPriceChannelId) : undefined;
    const priceCatalog = lockedPriceChannelId ? catalogMap.get(lockedPriceChannelId) : undefined;
    const pricingSource: RawPricingSourceState | undefined = ps
      ? {
          sourceChannelId: ps.sourceChannelId,
          catalogSourceRevision: ps.catalogSourceRevision,
          channelEnabled: Boolean(priceChannel?.enabled),
          catalogRevision: priceCatalog?.sourceRevision ?? null,
          catalogSyncStatus: priceCatalog?.syncStatus ?? null,
          lastSuccessAt: priceCatalog?.lastSuccessAt ?? null,
        }
      : undefined;

    const routeChannel = lockedRouteChannelId ? channelMap.get(lockedRouteChannelId) : undefined;
    const routeCatalog = lockedRouteChannelId ? catalogMap.get(lockedRouteChannelId) : undefined;
    const route: RawGroupRouteRow | undefined = lockedGroup && routeChannel && routeCatalog
      ? {
          billingGroupId: lockedGroup.id,
          billingGroupLabel: lockedGroup.label,
          billingGroupRatio: lockedGroup.ratio,
          billingGroupDiscountBps: lockedGroup.discountBps,
          sourceChannelId: lockedGroup.sourceChannelId,
          upstreamGroupId: lockedGroup.upstreamGroupId,
          sealedApiKey: lockedGroup.sealedApiKey,
          credentialRevision: lockedGroup.credentialRevision,
          bindingRevision: lockedGroup.bindingRevision,
          groupSyncStatus: lockedGroup.syncStatus,
          isMember: memberRows.length > 0,
          baseUrl: routeChannel.baseUrl,
          downloadOrigins: routeChannel.downloadOrigins ?? [],
          channelEnabled: routeChannel.enabled,
          catalogRevision: routeCatalog.sourceRevision,
          catalogSyncStatus: routeCatalog.syncStatus,
          lastSuccessAt: routeCatalog.lastSuccessAt,
          groupSupportedProtocols: cmeRows[0]?.supportedProtocols,
          groupSupportedEndpoints: cmeRows[0]?.supportedEndpoints,
          ...(lockedPolicy ? { groupPolicy: lockedPolicy } : {}),
          ...(lockedModelPolicy ? { groupModelPolicy: lockedModelPolicy } : {}),
        }
      : undefined;

    return { basePrice, pricingSource, route, concurrentChanged };
  }

  // modelRef 可为分组条目 ID（`<模型 ID>@<分组 UUID>`），未带分组时按主分组读取。
  async function getModelPrice(modelRef: string): Promise<ModelPriceRecord | undefined> {
    const { modelId, billingGroupId: selectedGroupId } = parseCodaModelRef(modelRef);
    const rows = await (
      sql`
        SELECT mp."modelId", mp."label", mp."mediaType", mp."billingMode", mp."inputPointsPer1m", mp."outputPointsPer1m",
               mp."pointsPerCall", mp."pointsPerSecond", mp."defaultMaxTokens", mp."enabled", mp."specs",
               mp."pricingSourceChannelId", mp."pricingSyncedAt",
               mp."pricingPointsPerUsd"::text AS "pricingPointsPerUsd", mp."pricingGroup", mp."pricingGroupRatio",
               mp."pricingModelRatio", mp."pricingCompletionRatio", mp."pricingModelPrice",
               mp."pricingInputPer1mText", mp."pricingOutputPer1mText", mp."pricingPerCallText", mp."pricingBillingExpr",
               mp."pricingSyncStatus", mp."pricingSyncReason", bg."id" AS "billingGroupId", mp."billingGroupReason",
               ps."sourceChannelId" AS "psSourceChannelId",
               ps."catalogSourceRevision"::text AS "psCatalogSourceRevision",
               pc."enabled" AS "priceChannelEnabled",
               pcc."sourceRevision"::text AS "priceCatalogRevision",
               pcc."syncStatus" AS "priceCatalogSyncStatus",
               pcc."lastSuccessAt" AS "priceCatalogLastSuccessAt",
               bg."label" AS "billingGroupLabel", bg."ratio" AS "billingGroupRatio", bg."discountBps" AS "billingGroupDiscountBps",
               bg."sourceChannelId", bg."upstreamGroupId", bg."sealedApiKey",
               bg."credentialRevision"::text AS "credentialRevision",
               bg."bindingRevision"::text AS "bindingRevision",
               bg."syncStatus" AS "groupSyncStatus",
               true AS "isMember",
               c."baseUrl", c."downloadOrigins", c."enabled" AS "channelEnabled",
               cc."sourceRevision"::text AS "catalogRevision", cc."syncStatus" AS "catalogSyncStatus", cc."lastSuccessAt",
               cme."supportedProtocols" AS "groupSupportedProtocols",
               cme."supportedEndpoints" AS "groupSupportedEndpoints",
               rgp."hidden" AS "policyHidden",
               rgp."endpointMode" AS "policyEndpointMode",
               to_jsonb(rgp."endpoints") AS "policyEndpoints",
               rgp."preferredEndpoint" AS "policyPreferredEndpoint",
               rgp."modelFilterMode" AS "policyModelFilterMode",
               to_jsonb(rgp."modelFilter") AS "policyModelFilter",
               rgp."note" AS "policyNote",
               rgp."revision"::text AS "policyRevision",
               rgmp."hidden" AS "modelPolicyHidden",
               rgmp."endpointMode" AS "modelPolicyEndpointMode",
               to_jsonb(rgmp."endpoints") AS "modelPolicyEndpoints",
               rgmp."preferredEndpoint" AS "modelPolicyPreferredEndpoint",
               rgmp."revision"::text AS "modelPolicyRevision"
        FROM "modelPrices" mp
        JOIN "pricingSyncState" ps ON ps."id" = 1
        JOIN "channels" pc ON pc."id" = ps."sourceChannelId"
        JOIN "channelCatalogs" pcc ON pcc."channelId" = pc."id"
        JOIN "modelBillingGroups" mbg ON mbg."modelId" = mp."modelId"
          AND mbg."billingGroupId" = COALESCE(${selectedGroupId}::uuid, mp."billingGroupId")
        JOIN "billingGroups" bg ON bg."id" = mbg."billingGroupId"
        JOIN "channels" c ON c."id" = bg."sourceChannelId"
        JOIN "channelCatalogs" cc ON cc."channelId" = c."id"
        LEFT JOIN "channelModelEndpoints" cme ON cme."channelId" = c."id" AND cme."modelId" = mp."modelId"
        LEFT JOIN "routeGroupPolicies" rgp ON rgp."tenant" = 'coda' AND rgp."billingGroupId" = bg."id"
        LEFT JOIN "routeGroupModelPolicies" rgmp
          ON rgmp."tenant" = rgp."tenant" AND rgmp."groupKey" = rgp."groupKey" AND rgmp."modelId" = mp."modelId"
        WHERE mp."modelId" = ${modelId}
          AND mp."pricingSourceChannelId" = ps."sourceChannelId"
          AND mp."pricingSyncedAt" IS NOT NULL
      ` as Promise<(RawModelPriceRow & RawGroupRouteRow & {
        psSourceChannelId: string | null;
        psCatalogSourceRevision: string | null;
        priceChannelEnabled: boolean;
        priceCatalogRevision: string | null;
        priceCatalogSyncStatus: string | null;
        priceCatalogLastSuccessAt: Date | null;
        groupSupportedProtocols: unknown;
        groupSupportedEndpoints: unknown;
        policyHidden: boolean | null;
        policyEndpointMode: string | null;
        policyEndpoints: unknown;
        policyPreferredEndpoint: string | null;
        policyModelFilterMode: string | null;
        policyModelFilter: unknown;
        policyNote: string | null;
        policyRevision: string | null;
        modelPolicyHidden: boolean | null;
        modelPolicyEndpointMode: string | null;
        modelPolicyEndpoints: unknown;
        modelPolicyPreferredEndpoint: string | null;
        modelPolicyRevision: string | null;
      })[]>
    );
    const row = rows[0];
    if (!row?.enabled) return undefined;
    if (row.pricingSyncStatus !== "synced" && row.pricingSyncStatus !== "stale") return undefined;
    if (row.billingMode !== "tokens" && row.billingMode !== "perCall") return undefined;
    const groupPolicy = row.policyRevision !== null
      ? parseRouteGroupPolicyRow({
          tenant: "coda",
          groupKey: row.billingGroupId.toLowerCase(),
          billingGroupId: row.billingGroupId.toLowerCase(),
          hidden: row.policyHidden === true,
          endpointMode: row.policyEndpointMode ?? "inherit",
          endpoints: row.policyEndpoints,
          preferredEndpoint: row.policyPreferredEndpoint,
          modelFilterMode: row.policyModelFilterMode ?? "all",
          modelFilter: row.policyModelFilter,
          note: row.policyNote,
          revision: row.policyRevision,
        })
      : undefined;
    const groupModelPolicy = row.modelPolicyRevision !== null
      ? parseRouteGroupModelPolicyRow({
          tenant: "coda",
          groupKey: row.billingGroupId.toLowerCase(),
          modelId: row.modelId,
          hidden: row.modelPolicyHidden === true,
          endpointMode: row.modelPolicyEndpointMode ?? "inherit",
          endpoints: row.modelPolicyEndpoints,
          preferredEndpoint: row.modelPolicyPreferredEndpoint,
          revision: row.modelPolicyRevision,
        })
      : undefined;
    const resolved = resolveRoutedModelPrice(
      row,
      {
        sourceChannelId: row.psSourceChannelId,
        catalogSourceRevision: row.psCatalogSourceRevision,
        channelEnabled: row.priceChannelEnabled,
        catalogRevision: row.priceCatalogRevision,
        catalogSyncStatus: row.priceCatalogSyncStatus,
        lastSuccessAt: row.priceCatalogLastSuccessAt,
      },
      {
        ...row,
        ...(groupPolicy ? { groupPolicy } : {}),
        ...(groupModelPolicy ? { groupModelPolicy } : {}),
      },
    );
    if (!resolved.ok) return undefined;
    // 查询辅助列不随价格记录返回；specs 与有效端点已在 resolveRoutedModelPrice 内按同一合成规则填充。
    const {
      groupSupportedProtocols: _groupProtocols,
      groupSupportedEndpoints: _groupEndpoints,
      policyHidden: _policyHidden,
      policyEndpointMode: _policyEndpointMode,
      policyEndpoints: _policyEndpoints,
      policyPreferredEndpoint: _policyPreferred,
      policyModelFilterMode: _policyFilterMode,
      policyModelFilter: _policyFilter,
      policyNote: _policyNote,
      modelPolicyHidden: _modelPolicyHidden,
      modelPolicyEndpointMode: _modelPolicyEndpointMode,
      modelPolicyEndpoints: _modelPolicyEndpoints,
      modelPolicyPreferredEndpoint: _modelPolicyPreferred,
      modelPolicyRevision: _modelPolicyRevision,
      ...record
    } = resolved.record as ModelPriceRecord & Record<string, unknown>;
    return record as ModelPriceRecord;
  }

  // 与预扣共用用户行锁。永久占用被拒请求的 ID，避免出具未扣费证据后同 ID 又并发提交成功。
  async function rejectUnstartedRequest(input: {
    userId: string; tenant: TenantId; requestId: string; requestHash: string;
    modelId: string; mediaType: ModelPriceRecord["mediaType"];
  }): Promise<{ duplicate: boolean; usage: UsageRecord }> {
    if (!input.requestHash) throw Object.assign(new Error("缺少有效的请求摘要"), { status: 400, code: "invalid_request" });
    return sql.begin(async tx => {
      await tx`SELECT "id" FROM "users" WHERE "id" = ${input.userId}::uuid FOR UPDATE`;
      const existing = await tx`
        SELECT * FROM "usage" WHERE "userId" = ${input.userId}::uuid AND "requestId" = ${input.requestId} FOR UPDATE
      ` as UsageRecord[];
      if (existing[0]) {
        assertSameRequestFingerprint(existing[0], input);
        return { duplicate: true, usage: existing[0] };
      }
      const holds = await tx`SELECT "id" FROM "holds" WHERE "userId" = ${input.userId}::uuid AND "requestId" = ${input.requestId}` as { id: string }[];
      if (holds.length) throw Object.assign(new Error("原请求预扣状态待确认，请查询原请求"), { status: 409, code: "request_id_conflict" });
      const rows = await tx`
        INSERT INTO "usage" ("id", "userId", "tenant", "requestId", "requestHash", "modelId", "mediaType", "state")
        VALUES (${randomUUID()}::uuid, ${input.userId}::uuid, ${input.tenant}, ${input.requestId}, ${input.requestHash}, ${input.modelId}, ${input.mediaType}, 'failed')
        RETURNING *
      ` as UsageRecord[];
      return { duplicate: false, usage: rows[0]! };
    });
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
    telemetry?: UsageTelemetry;
  }): Promise<
    | { duplicate: true; usage: UsageRecord }
    | { duplicate: false; usageId: string; heldPoints: bigint; effectiveMaxTokens: number; priceSnapshot: PriceSnapshot | null }
  > {
    if (!input.requestHash || typeof input.requestHash !== "string") {
      throw Object.assign(new Error("缺少有效的请求摘要"), { status: 400, code: "invalid_request" });
    }
    const baseTelemetry = cleanTelemetry(input.telemetry);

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
          INSERT INTO "usage" ("id", "userId", "tenant", "requestId", "requestHash", "modelId", "mediaType", "state", "telemetry")
          VALUES (${usageId}::uuid, ${input.userId}::uuid, ${input.tenant}, ${input.requestId}, ${input.requestHash}, ${input.modelId}, ${input.mediaType}, 'running', ${baseTelemetry}::jsonb)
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
      // 配置写先取同名独占锁；共享锁须在用户行锁之前取得，避免管理保存与预扣反向等待。
      await tx`SELECT pg_advisory_xact_lock_shared(hashtext('ssoAdmin:write'))`;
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
      // 分组条目 ID 解析为真实模型 + 所选分组；usage/holds 仍记录请求的条目 ID，快照 modelId 为真实模型。
      const modelRef = parseCodaModelRef(input.modelId);
      const { basePrice: lockedBase, pricingSource, route, concurrentChanged } = await lockModelAndRoutesInTx(
        tx,
        modelRef.modelId,
        modelRef.billingGroupId ? { billingGroupId: modelRef.billingGroupId } : undefined,
      );
      if (concurrentChanged) {
        throw Object.assign(new Error("模型定价或分组配置已变化，请重新提交请求"), { status: 409, code: "channel_changed" });
      }
      const basePrice = lockedBase?.enabled ? lockedBase : undefined;
      if (!basePrice || basePrice.mediaType !== input.mediaType || (basePrice.billingMode !== "tokens" && basePrice.billingMode !== "perCall")) {
        throw Object.assign(new Error("当前模型未开放或未配置价格"), { status: 403, code: "model_not_available" });
      }
      if (basePrice.pricingSyncStatus !== "synced" && basePrice.pricingSyncStatus !== "stale") {
        throw Object.assign(
          new Error(
            basePrice.pricingSyncReason
              ? `当前模型暂不可用（${basePrice.pricingSyncReason}）`
              : "当前模型上游定价无法自动同步或已下架，暂不可调用",
          ),
          { status: 403, code: "model_not_available" },
        );
      }
      if (!isPricingSourceValid(basePrice, pricingSource)) {
        throw Object.assign(new Error("当前模型价格来源渠道不可用或待重新同步，暂不可调用"), {
          status: 403,
          code: "model_not_available",
        });
      }
      // 只有裸模型 ID 依赖主分组；分组条目由路由的归属核对（isMember）兜底，主分组为空（已删除）时仍可调用。
      if (basePrice.billingGroupReason || (!modelRef.billingGroupId && !basePrice.billingGroupId)) {
        throw Object.assign(
          new Error(
            basePrice.billingGroupReason
              ? `当前模型暂不可用（${basePrice.billingGroupReason}）`
              : "当前模型没有默认计费分组，请改选带分组的模型条目",
          ),
          { status: 403, code: "model_not_available" },
        );
      }
      const resolved = resolveRoutedModelPrice(basePrice, pricingSource, route);
      if (!resolved.ok) {
        throw Object.assign(
          new Error(
            resolved.reason === "invalid_exact_price"
              ? "当前模型缺少有效的上游精确价格，请重新同步"
              : "当前模型所属计费分组或上游渠道暂不可用",
          ),
          { status: 403, code: "model_not_available" },
        );
      }
      const price = resolved.record;
      const exactPricing = resolved.exactPricing;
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
      // 只有按分辨率分档的任务用量表达式才冻结请求分辨率（结算沿用），其余模型不让分辨率参与计价。
      const taskUsageKeys = price.billingMode === "perCall" && exactPricing.billingExpr ? taskUsageKeysOf(exactPricing.billingExpr) : undefined;
      const requestedResolution = taskUsageKeys?.has("resolution") ? input.specification?.resolution?.trim() : undefined;
      if (taskUsageKeys?.has("resolution") && (!requestedResolution || requestedResolution.length > 32)) {
        throw Object.assign(new Error("按分辨率计价的模型必须提供有效的 resolution 参数"), { status: 400, code: "invalid_request" });
      }
      const effectivePointsPerCall = String(price.pointsPerCall);
      const effectivePointsPerSecond = "0";
      const normalizedDuration = input.durationSeconds !== undefined ? Math.ceil(input.durationSeconds) : undefined;
      const normalizedCount = input.count !== undefined ? input.count : 1;
      const effectiveMaxTokens = input.maxTokens && input.maxTokens > 0
        ? Math.min(input.maxTokens, price.defaultMaxTokens * 4)
        : price.defaultMaxTokens;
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
        ...(requestedResolution ? { requestedResolution } : {}),
        ...(input.requested ? { requested: input.requested } : {}),
        exactPricing,
        routing: resolved.routing,
      };
      const heldPoints = calculatePointsFromSnapshot(snapshot, {
        inputTokens: Math.max(1, input.estimatedInputTokens ?? 512),
        outputTokens: effectiveMaxTokens,
        durationSeconds: normalizedDuration,
        count: normalizedCount,
      });
      // 任务用量表达式按本次参数求得零价时视为价格无效，不放行免费任务。
      if (taskUsageKeys && heldPoints <= 0n) {
        throw Object.assign(new Error("当前模型按所选参数没有有效价格，暂不可调用"), { status: 403, code: "model_not_available" });
      }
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
      const initialTelemetry = cleanTelemetry({
        ...input.telemetry,
        ...(route?.billingGroupLabel ? { billingGroupLabel: route.billingGroupLabel } : {}),
        ...(resolved.routing.upstreamGroupId ? { groupId: resolved.routing.upstreamGroupId } : {}),
        groupKey: resolved.routing.billingGroupId.toLowerCase(),
        ...(resolved.routing.policyRevision !== undefined ? { policyRevision: resolved.routing.policyRevision } : {}),
        groupRatio: exactPricing.groupRatio,
        ...(resolved.routing.baseUrl ? { upstreamOrigin: resolved.routing.baseUrl } : {}),
      });
      await tx`
        INSERT INTO "usage" ("id", "userId", "tenant", "requestId", "requestHash", "modelId", "mediaType", "channelId", "state", "telemetry")
        VALUES (
          ${usageId}::uuid, ${input.userId}::uuid, 'coda', ${input.requestId}, ${input.requestHash},
          ${input.modelId}, ${input.mediaType}, ${resolved.routing.sourceChannelId}::uuid, 'running', ${initialTelemetry}::jsonb
        )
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
    const unknownTelemetry = cleanTelemetry(input.telemetry);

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
            "telemetry" = CASE
              WHEN ${unknownTelemetry}::jsonb IS NULL THEN "telemetry"
              ELSE COALESCE("telemetry", '{}'::jsonb) || ${unknownTelemetry}::jsonb
            END,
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
    const fallbackDurationMs = input.telemetry?.durationMs === undefined && usage.telemetry?.durationMs === undefined
      ? Math.max(1, Date.now() - new Date(usage.createdAt).getTime())
      : undefined;
    const finalTelemetry = cleanTelemetry({
      ...input.telemetry,
      ...(input.cacheCreation1hTokens !== undefined && input.cacheCreation1hTokens > 0
        ? { cacheCreation1hTokens: safeTokenCount(input.cacheCreation1hTokens) }
        : {}),
      ...(fallbackDurationMs !== undefined ? { durationMs: fallbackDurationMs } : {}),
    });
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
          "telemetry" = CASE
            WHEN ${finalTelemetry}::jsonb IS NULL THEN "telemetry"
            ELSE COALESCE("telemetry", '{}'::jsonb) || ${finalTelemetry}::jsonb
          END,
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
    channelSnapshot?: {
      modelId: string;
      baseUrl: string;
      billingGroupId: string;
      sourceChannelId?: string;
      upstreamGroupId: string;
      credentialRevision: string;
      bindingRevision: string;
      policyRevision?: string;
      sealedApiKey: string;
    };
  }) {
    await sql.begin(async tx => {
      if (input.channelId) {
        await tx`SELECT pg_advisory_xact_lock_shared(hashtext('ssoAdmin:write'))`;
        const snapshot = input.channelSnapshot;
        if (
          !snapshot ||
          !snapshot.modelId ||
          !snapshot.billingGroupId ||
          !snapshot.upstreamGroupId ||
          !snapshot.credentialRevision ||
          !snapshot.bindingRevision ||
          !snapshot.sealedApiKey
        ) {
          throw Object.assign(new Error("渠道或分组配置已变化，请重新提交请求"), { status: 409, code: "channel_changed", upstreamNotAccepted: true });
        }
        const expectedChannelId = (snapshot.sourceChannelId ?? input.channelId).toLowerCase();
        const { basePrice, pricingSource, route, concurrentChanged } = await lockModelAndRoutesInTx(tx, parseCodaModelRef(snapshot.modelId).modelId, {
          billingGroupId: snapshot.billingGroupId,
          routeChannelId: expectedChannelId,
        });
        const resolved = basePrice?.enabled ? resolveRoutedModelPrice(basePrice, pricingSource, route) : { ok: false as const };
        const currentPolicyRevision = formatPolicyRevision(route?.groupPolicy?.revision, route?.groupModelPolicy?.revision);
        if (
          concurrentChanged ||
          !resolved.ok ||
          !route ||
          route.billingGroupId.toLowerCase() !== snapshot.billingGroupId.toLowerCase() ||
          route.sourceChannelId?.toLowerCase() !== expectedChannelId ||
          route.upstreamGroupId !== snapshot.upstreamGroupId ||
          route.sealedApiKey !== snapshot.sealedApiKey ||
          route.credentialRevision !== String(snapshot.credentialRevision) ||
          route.bindingRevision !== String(snapshot.bindingRevision) ||
          !isSamePolicyRevision(currentPolicyRevision, snapshot.policyRevision) ||
          route.baseUrl !== snapshot.baseUrl
        ) {
          throw Object.assign(new Error("渠道或分组配置已变化，请重新提交请求"), { status: 409, code: "channel_changed", upstreamNotAccepted: true });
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
    telemetry?: UsageTelemetry;
  }) {
    const nextCheckAt = input.nextCheckAt !== undefined ? input.nextCheckAt : new Date(Date.now() + 30_000);
    const reconcileReason = input.reconcileReason !== undefined ? input.reconcileReason : null;
    const patchTelemetry = cleanTelemetry(input.telemetry);
    // 只绑定未结束的用量：已被人工释放或已结算的用量不能被迟到的提交响应改回待对账。
    const rows = await sql`
      UPDATE "usage"
      SET "channelId" = COALESCE("channelId", ${input.channelId}::uuid),
          "sealedTask" = ${input.sealedTask},
          "nextCheckAt" = ${nextCheckAt},
          "reconcileReason" = ${reconcileReason},
          "telemetry" = CASE
            WHEN ${patchTelemetry}::jsonb IS NULL THEN "telemetry"
            ELSE COALESCE("telemetry", '{}'::jsonb) || ${patchTelemetry}::jsonb
          END,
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
    rejectUnstartedRequest,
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
