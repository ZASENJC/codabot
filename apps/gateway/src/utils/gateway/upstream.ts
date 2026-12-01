import type { Request, Response as ExpressResponse } from "express";
import { createSafeOutboundFetch, isPrivateOrReservedIp } from "@coda/identity/oidc";
import type { OidcAccessTokenClaims } from "@coda/identity/oidc";
import { parseCodaModelRef, type PriceRoutingSnapshot, type PriceSnapshot, type UsageTelemetry } from "@coda/billing";
import { formatSafeErrorSummary } from "@coda/server-kit/response";
import { assertHttpsOrLoopbackOrigin } from "@coda/server-kit/net";
import type { SealedGatewayTask } from "./schemas";
import { upstreamUnavailable } from "./helpers";
import { createUpstreamBreaker } from "./breaker";
import type { GatewayContext } from "./context";
import type { GatewayAuth } from "./auth";
import { createSiteAuth } from "./siteAuth";
import type { EndpointType } from "@coda/identity/types";
import { declaredEndpointsOf, parseSiteGroupHeaders, preferredEndpointFromProtocol } from "@coda/identity/endpoints";
import { resolveGroupEndpointDeclaration } from "@coda/sso-data/endpointDeclaration";
import {
  evaluateRouteEntry,
  formatPolicyRevision,
  isSamePolicyRevision,
  parseRouteGroupModelPolicyRow,
  parseRouteGroupPolicyRow,
} from "@coda/sso-data/groupPolicies";
import { inferRouteEntryMediaType } from "@coda/sso-data/routeEntries";
import { assertEndpointSupported, assertMetadataEndpointSupported, assertPriceEndpointSupported } from "./protocols/registry";

// 网关转发到上游站点的请求统一以 Coda 网关身份发出，不带运行时默认的 Bun 标识。
const gatewayUserAgent = "coda-gateway (+https://codabot.app)";

// 上游分发：分组固定映射核验、站点选路、下载地址白名单、同步请求未知结算与重复请求回放。
export function createUpstream(ctx: GatewayContext, { resolveSiteTarget }: GatewayAuth) {
  const { database, billing, globalDownloadOrigins, forbiddenDownloadOrigins } = ctx;
  const { siteRequestHeaders, assertSiteResponse } = createSiteAuth(ctx.sites);
  const breaker = createUpstreamBreaker();

  // 发送并按结果更新熔断状态；连接失败与超时计入失败，响应过大（502）不计入。
  async function fetchWithBreaker(breakerKey: string, send: () => Promise<Response>): Promise<Response> {
    try {
      const response = await send();
      breaker.recordResponse(breakerKey, response.status, response.headers.get("retry-after"));
      return response;
    } catch (error) {
      if ((error as { status?: number })?.status !== 502) breaker.recordFailure(breakerKey);
      throw error;
    }
  }

  async function readHoldRouting(
    userId: string,
    requestId: string | undefined,
    priceSnapshot: PriceSnapshot | null | undefined,
  ): Promise<PriceRoutingSnapshot | undefined> {
    if (priceSnapshot?.routing) return priceSnapshot.routing;
    if (!requestId) return undefined;
    const rows = await database.sql`
      SELECT "priceSnapshot" FROM "holds"
      WHERE "userId" = ${userId}::uuid AND "requestId" = ${requestId}
    ` as { priceSnapshot: PriceSnapshot | null }[];
    return rows[0]?.priceSnapshot?.routing;
  }

  function validateDownloadUrl(rawUrl: string, allowedOrigins: readonly string[]) {
    let parsed: URL;
    try { parsed = new URL(rawUrl); }
    catch { throw Object.assign(new Error("上游返回的媒体地址无效"), { status: 502, code: "invalid_media_url" }); }
    if (forbiddenDownloadOrigins.has(parsed.origin)) {
      throw Object.assign(new Error("上游返回的媒体地址不在允许的下载来源白名单内"), { status: 502, code: "media_origin_not_allowed" });
    }
    const allowed = new Set([...globalDownloadOrigins, ...allowedOrigins]);
    if (!allowed.has(parsed.origin) || parsed.username || parsed.password) {
      throw Object.assign(new Error("上游返回的媒体地址不在允许的下载来源白名单内"), { status: 502, code: "media_origin_not_allowed" });
    }
    const isDevLoopback = process.env.NODE_ENV !== "production" && ["localhost", "127.0.0.1", "[::1]"].includes(parsed.hostname);
    if (!isDevLoopback && (parsed.protocol !== "https:" || isPrivateOrReservedIp(parsed.hostname))) {
      throw Object.assign(new Error("上游返回的媒体地址不安全"), { status: 502, code: "unsafe_media_url" });
    }
  }

  function validateMediaUrlsInPayload(payload: unknown, allowedOrigins: readonly string[]) {
    if (!payload || typeof payload !== "object") return;
    if (Array.isArray(payload)) {
      for (const item of payload) validateMediaUrlsInPayload(item, allowedOrigins);
      return;
    }
    for (const [key, value] of Object.entries(payload as Record<string, unknown>)) {
      if (
        typeof value === "string" &&
        (key === "url" || key.endsWith("_url") || key.endsWith("Url")) &&
        (value.startsWith("http://") || value.startsWith("https://"))
      ) {
        validateDownloadUrl(value, allowedOrigins);
      } else if (value && typeof value === "object") {
        validateMediaUrlsInPayload(value, allowedOrigins);
      }
    }
  }

  type SyncUnknownReason = "sync_dispatch_unknown" | "sync_upstream_5xx" | "sync_stream_incomplete" | "sync_response_invalid";

  async function settleSyncUnknown(
    claims: OidcAccessTokenClaims,
    requestId: string,
    channelId: string | null,
    reason: SyncUnknownReason,
    telemetry?: UsageTelemetry,
  ) {
    await billing.settleRequest({ userId: claims.sub, requestId, state: "unknown", channelId, reconcileReason: reason, nextCheckAt: null, ...(telemetry ? { telemetry } : {}) });
  }

  function buildDispatchTelemetry(
    path: string,
    endpoint: EndpointType,
    rawBody: unknown,
    upstreamOrigin: string,
    siteTarget?: Awaited<ReturnType<typeof resolveSiteTarget>>,
    codaRouting?: { groupKey: string; policyRevision?: string },
  ): UsageTelemetry {
    const bodyObj = rawBody && typeof rawBody === "object" && !Array.isArray(rawBody) ? (rawBody as Record<string, unknown>) : undefined;
    const nestedEffort = bodyObj?.reasoning && typeof bodyObj.reasoning === "object" && !Array.isArray(bodyObj.reasoning)
      ? (bodyObj.reasoning as { effort?: unknown }).effort
      : undefined;
    const rawEffort = typeof bodyObj?.reasoning_effort === "string"
      ? bodyObj.reasoning_effort.trim().slice(0, 32)
      : typeof nestedEffort === "string"
        ? nestedEffort.trim().slice(0, 32)
        : "";
    const sitePricing = siteTarget?.modelMetadata?.pricing;
    const siteGroupKey = siteTarget?.modelMetadata?.group?.trim() || "";
    return {
      requestPath: path,
      endpointType: endpoint,
      // Gemini 流式由查询串 alt=sse 表示，请求体里没有 stream 字段。
      stream: bodyObj?.stream === true || /[?&]alt=sse(?:&|$)/.test(path),
      ...(rawEffort ? { reasoningEffort: rawEffort } : {}),
      upstreamOrigin,
      ...(siteTarget?.upstreamModelId ? { upstreamModelId: siteTarget.upstreamModelId } : {}),
      ...(siteTarget?.modelMetadata?.subscriptionOnly !== undefined
        ? { subscriptionOnly: siteTarget.modelMetadata.subscriptionOnly === true }
        : {}),
      ...(siteTarget ? { evaluatedAtMs: Date.now() } : {}),
      ...(siteGroupKey ? { groupId: siteGroupKey, groupKey: siteGroupKey } : {}),
      ...(siteTarget?.policyRevision !== undefined ? { policyRevision: siteTarget.policyRevision } : {}),
      ...(codaRouting ? {
        groupKey: codaRouting.groupKey,
        ...(codaRouting.policyRevision !== undefined ? { policyRevision: codaRouting.policyRevision } : {}),
      } : {}),
      ...(typeof sitePricing?.groupRatio === "number" && Number.isFinite(sitePricing.groupRatio) ? { groupRatio: sitePricing.groupRatio } : {}),
      ...(sitePricing ? {
        pricing: {
          quotaType: sitePricing.quotaType,
          ...(sitePricing.tokenPrices?.input !== undefined ? { input: sitePricing.tokenPrices.input } : {}),
          ...(sitePricing.tokenPrices?.output !== undefined ? { output: sitePricing.tokenPrices.output } : {}),
          ...(sitePricing.tokenPrices?.cacheRead !== undefined ? { cacheRead: sitePricing.tokenPrices.cacheRead } : {}),
          ...(sitePricing.tokenPrices?.cacheWrite !== undefined ? { cacheWrite: sitePricing.tokenPrices.cacheWrite } : {}),
          ...(sitePricing.callPrice !== undefined ? { callPrice: sitePricing.callPrice } : {}),
          ...(sitePricing.effectiveExpr || sitePricing.billingExpr ? { billingExpr: sitePricing.effectiveExpr ?? sitePricing.billingExpr } : {}),
          ...(sitePricing.unsupportedReason ? { unsupportedReason: sitePricing.unsupportedReason } : {}),
        },
      } : {}),
    };
  }

  async function dispatchUpstream(input: {
    claims: OidcAccessTokenClaims;
    modelId: string;
    // 本次请求的端点类型：派发前按条目端点声明校验（设计文档 §7.5），不支持时 400 且不计费。
    endpoint: EndpointType;
    path: string;
    // 模型在路径里的协议（Gemini）：按真实模型 ID 生成上游路径，覆盖 path。
    pathFor?: (upstreamModelId: string) => string;
    method: "GET" | "POST" | "DELETE";
    body?: unknown;
    // 协议必需的附加请求头（如 anthropic-version），由调用方先行校验。
    extraHeaders?: Record<string, string>;
    rawBody?: (upstreamModelId: string) => { bytes: Uint8Array; contentType: string };
    timeoutMs: number;
    headersTimeoutMs?: number;
    bodyIdleTimeoutMs?: number;
    maxResponseBytes?: number;
    requestId?: string;
    usageId: string;
    mediaType?: "video" | "audio" | "music";
    musicAction?: string;
    priceSnapshot?: PriceSnapshot | null;
    resolvedSiteTarget?: Awaited<ReturnType<typeof resolveSiteTarget>>;
  }): Promise<{
    response: Response;
    channelId: string | null;
    upstreamOrigin: string;
    downloadOrigins: string[];
    channelApiKey?: string;
    siteTarget?: Awaited<ReturnType<typeof resolveSiteTarget>>;
    startedAt: number;
    telemetry: UsageTelemetry;
  }> {
    // 上游按渠道账号而非 SSO 用户划分幂等键：只用每次预扣唯一的 usageId，不透传客户端可控的 requestId，避免不同用户相同 requestId 时重放到别人的任务。
    const idempotencyHeaders: Record<string, string> = input.requestId
      ? { "Idempotency-Key": input.usageId, "X-Request-Id": input.requestId }
      : {};

    if (input.claims.tenant !== "coda") {
      const target = input.resolvedSiteTarget ?? await resolveSiteTarget(input.claims, input.modelId);
      assertMetadataEndpointSupported(target.modelMetadata, input.endpoint);
      const path = input.pathFor ? input.pathFor(target.upstreamModelId) : input.path;
      // 分组条目提交给站点时换回真实模型 ID，分组由下方分组头与按分组取得的令牌决定。
      const body = target.upstreamModelId !== input.modelId && input.body && typeof input.body === "object" && !Array.isArray(input.body)
        && (input.body as Record<string, unknown>).model === input.modelId
        ? { ...(input.body as Record<string, unknown>), model: target.upstreamModelId }
        : input.body;
      const rawPayload = input.rawBody ? input.rawBody(target.upstreamModelId) : undefined;
      // 请求体先定为字节：伙伴会话的签名覆盖这份字节，发送的也是同一个 Buffer（multipart 对已编码的整段字节签名）。
      const bodyBuffer = rawPayload
        ? Buffer.from(rawPayload.bytes.buffer, rawPayload.bytes.byteOffset, rawPayload.bytes.byteLength)
        : body !== undefined ? Buffer.from(JSON.stringify(body)) : undefined;
      // 在登记派发前确定鉴权头：缺少伙伴签名器时直接失败，不留下已登记但未发出的派发。
      const authHeaders = siteRequestHeaders(target.origin, target.apiKey, input.method, path, bodyBuffer);
      if (input.usageId && input.mediaType) {
        const preTask: SealedGatewayTask = {
          channelId: null,
          upstreamOrigin: target.origin,
          upstreamSubmitPath: path,
          tenant: input.claims.tenant,
          modelId: input.modelId,
          mediaType: input.mediaType,
          ...(input.musicAction ? { musicAction: input.musicAction } : {}),
          downloadOrigins: target.downloadOrigins,
          ...(input.requestId ? { submitRequestId: input.requestId } : {}),
          upstreamSubject: target.subject,
          queryCredentials: target.credentials,
        };
        const sealed = database.seal(preTask, `usageTask:${input.usageId}:${input.claims.sub}`);
        await billing.prepareDispatch({
          userId: input.claims.sub,
          usageId: input.usageId,
          channelId: null,
          sealedTask: sealed,
          nextCheckAt: new Date(Date.now() + Math.max(input.timeoutMs + 30_000, 150_000)),
        });
      }
      const safeFetch = createSafeOutboundFetch([target.origin], input.maxResponseBytes ?? 2 * 1024 * 1024, {
        timeoutMs: input.timeoutMs,
        ...(input.headersTimeoutMs !== undefined ? { headersTimeoutMs: input.headersTimeoutMs } : {}),
        ...(input.bodyIdleTimeoutMs !== undefined ? { bodyIdleTimeoutMs: input.bodyIdleTimeoutMs } : {}),
      });
      const startedAt = performance.now();
      const telemetry = buildDispatchTelemetry(path, input.endpoint, body, target.origin, target);
      let response: Response;
      try {
        // 站点自带渠道调度、重试与自动禁用，返回的 5xx 已是站点重试后的结果；网关不再按站点 + 用户熔断，以免一个分组故障连带拦下其他分组。
        response = await safeFetch(`${target.origin}${path}`, {
          method: input.method,
          headers: {
            ...input.extraHeaders,
            ...authHeaders,
            "User-Agent": gatewayUserAgent,
            Accept: "application/json, text/event-stream",
            ...idempotencyHeaders,
            ...(rawPayload ? { "Content-Type": rawPayload.contentType } : body !== undefined ? { "Content-Type": "application/json" } : {}),
            // 站点按所选条目的分组发送标准 X-Coda-Group（URL 编码传递）。
            ...(target.modelMetadata?.group
              ? Object.fromEntries(
                  parseSiteGroupHeaders(target.groupHeaders).map(name => [
                    name,
                    encodeURIComponent(target.modelMetadata!.group!),
                  ]),
                )
              : {}),
          },
          ...(bodyBuffer ? { body: bodyBuffer } : {}),
          signal: AbortSignal.timeout(input.timeoutMs),
        });
      } catch (error) {
        if ((error as { upstreamNotAccepted?: boolean })?.upstreamNotAccepted === true) throw upstreamUnavailable();
        if ((error as { status?: number })?.status === 502) throw error;
        throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
      }
      await assertSiteResponse(target.origin, target.apiKey, response);
      return {
        response,
        channelId: null,
        upstreamOrigin: target.origin,
        downloadOrigins: target.downloadOrigins,
        siteTarget: target,
        startedAt,
        telemetry,
      };
    }

    const routing = await readHoldRouting(input.claims.sub, input.requestId, input.priceSnapshot);
    if (
      !routing ||
      !routing.billingGroupId ||
      !routing.sourceChannelId ||
      !routing.upstreamGroupId ||
      !routing.credentialRevision ||
      !routing.bindingRevision
    ) {
      throw Object.assign(new Error("当前模型暂无可用上游渠道"), {
        status: 503,
        code: "no_available_channel",
        upstreamNotAccepted: true,
      });
    }

    // 分组条目按预扣快照里的分组路由，发往上游前换回真实模型 ID；条目所选分组必须与快照一致。
    const { modelId: upstreamModelId, billingGroupId: selectedGroupId } = parseCodaModelRef(input.modelId);
    if (selectedGroupId && selectedGroupId !== routing.billingGroupId.toLowerCase()) {
      throw Object.assign(new Error("渠道或分组配置已变化，请重新提交请求"), {
        status: 409,
        code: "channel_changed",
        upstreamNotAccepted: true,
      });
    }
    const routeRows = await database.sql`
      SELECT mp."enabled" AS "modelEnabled",
             mp."mediaType",
             mp."pricingSyncStatus",
             mp."pricingSourceChannelId",
             mp."pricingSyncedAt",
             mp."billingGroupReason",
             ps."sourceChannelId" AS "psSourceChannelId",
             ps."catalogSourceRevision"::text AS "psCatalogSourceRevision",
             pc."enabled" AS "priceChannelEnabled",
             pcc."sourceRevision"::text AS "priceCatalogRevision",
             pcc."syncStatus" AS "priceCatalogSyncStatus",
             pcc."lastSuccessAt" AS "priceCatalogLastSuccessAt",
             bg."id" AS "billingGroupId",
             bg."ratio" AS "billingGroupRatio",
             bg."sourceChannelId",
             bg."upstreamGroupId",
             bg."sealedApiKey",
             bg."credentialRevision"::text AS "credentialRevision",
             bg."bindingRevision"::text AS "bindingRevision",
             bg."syncStatus" AS "groupSyncStatus",
             c."id" AS "channelId",
             c."name" AS "channelName",
             c."baseUrl",
             c."downloadOrigins",
             c."enabled" AS "channelEnabled",
             cc."sourceRevision"::text AS "catalogRevision",
             cc."syncStatus" AS "catalogSyncStatus",
             cc."lastSuccessAt",
             cme."supportedProtocols" AS "groupSupportedProtocols",
             cme."supportedEndpoints" AS "groupSupportedEndpoints",
             mp."specs"->'supportedProtocols' AS "specSupportedProtocols",
             mp."specs"->>'preferredProtocol' AS "specPreferredProtocol",
             rgp."hidden" AS "policyHidden",
             rgp."endpointMode" AS "policyEndpointMode",
             to_jsonb(rgp."endpoints") AS "policyEndpoints",
             rgp."preferredEndpoint" AS "policyPreferredEndpoint",
             rgp."modelFilterMode" AS "policyModelFilterMode",
             to_jsonb(rgp."modelFilter") AS "policyModelFilter",
             rgp."note" AS "policyNote",
             rgp."revision"::text AS "rawPolicyRevision",
             rgmp."hidden" AS "modelPolicyHidden",
             rgmp."endpointMode" AS "modelPolicyEndpointMode",
             to_jsonb(rgmp."endpoints") AS "modelPolicyEndpoints",
             rgmp."preferredEndpoint" AS "modelPolicyPreferredEndpoint",
             rgmp."revision"::text AS "rawModelPolicyRevision"
      FROM "modelPrices" mp
      JOIN "pricingSyncState" ps ON ps."id" = 1
      JOIN "channels" pc ON pc."id" = ps."sourceChannelId"
      JOIN "channelCatalogs" pcc ON pcc."channelId" = pc."id"
      JOIN "modelBillingGroups" mbg ON mbg."modelId" = mp."modelId" AND mbg."billingGroupId" = ${routing.billingGroupId}::uuid
      JOIN "billingGroups" bg ON bg."id" = mbg."billingGroupId"
      JOIN "channels" c ON c."id" = bg."sourceChannelId"
      JOIN "channelCatalogs" cc ON cc."channelId" = c."id"
      LEFT JOIN "channelModelEndpoints" cme ON cme."channelId" = c."id" AND cme."modelId" = mp."modelId"
      LEFT JOIN "routeGroupPolicies" rgp ON rgp."tenant" = 'coda' AND rgp."billingGroupId" = bg."id"
      LEFT JOIN "routeGroupModelPolicies" rgmp
        ON rgmp."tenant" = rgp."tenant" AND rgmp."groupKey" = rgp."groupKey" AND rgmp."modelId" = mp."modelId"
      WHERE mp."modelId" = ${upstreamModelId}
        AND c."id" = ${routing.sourceChannelId}::uuid
    ` as {
      modelEnabled: boolean;
      mediaType: "text" | "image" | "video" | "audio" | "music";
      pricingSyncStatus: string;
      pricingSourceChannelId: string | null;
      pricingSyncedAt: Date | null;
      billingGroupId: string;
      billingGroupReason: string | null;
      psSourceChannelId: string | null;
      psCatalogSourceRevision: string | null;
      priceChannelEnabled: boolean;
      priceCatalogRevision: string | null;
      priceCatalogSyncStatus: string | null;
      priceCatalogLastSuccessAt: Date | null;
      billingGroupRatio: number | null;
      sourceChannelId: string;
      upstreamGroupId: string;
      sealedApiKey: string | null;
      credentialRevision: string | null;
      bindingRevision: string | null;
      groupSyncStatus: string;
      channelId: string;
      channelName: string;
      baseUrl: string;
      downloadOrigins: string[];
      channelEnabled: boolean;
      catalogRevision: string;
      catalogSyncStatus: string;
      lastSuccessAt: Date | null;
      groupSupportedProtocols: unknown;
      groupSupportedEndpoints: unknown;
      specSupportedProtocols: unknown;
      specPreferredProtocol: string | null;
      policyHidden: boolean | null;
      policyEndpointMode: string | null;
      policyEndpoints: unknown;
      policyPreferredEndpoint: string | null;
      policyModelFilterMode: string | null;
      policyModelFilter: unknown;
      policyNote: string | null;
      rawPolicyRevision: string | null;
      modelPolicyHidden: boolean | null;
      modelPolicyEndpointMode: string | null;
      modelPolicyEndpoints: unknown;
      modelPolicyPreferredEndpoint: string | null;
      rawModelPolicyRevision: string | null;
    }[];

    const route = routeRows[0];
    const groupRatio = Number(route?.billingGroupRatio);
    const currentDeclaration = route
      ? declaredEndpointsOf(resolveGroupEndpointDeclaration(route.groupSupportedProtocols, route.groupSupportedEndpoints, route.specSupportedProtocols))
      : [];
    const currentMediaType = route
      ? inferRouteEntryMediaType(upstreamModelId, route.mediaType, undefined, currentDeclaration)
      : "text";
    const currentGroupPolicy = route?.rawPolicyRevision !== null && route?.rawPolicyRevision !== undefined
      ? parseRouteGroupPolicyRow({
          tenant: "coda",
          groupKey: route.billingGroupId.toLowerCase(),
          billingGroupId: route.billingGroupId.toLowerCase(),
          hidden: route.policyHidden === true,
          endpointMode: route.policyEndpointMode ?? "inherit",
          endpoints: route.policyEndpoints,
          preferredEndpoint: route.policyPreferredEndpoint,
          modelFilterMode: route.policyModelFilterMode ?? "all",
          modelFilter: route.policyModelFilter,
          note: route.policyNote,
          revision: route.rawPolicyRevision,
        })
      : undefined;
    const currentModelPolicy = route?.rawModelPolicyRevision !== null && route?.rawModelPolicyRevision !== undefined
      ? parseRouteGroupModelPolicyRow({
          tenant: "coda",
          groupKey: route.billingGroupId.toLowerCase(),
          modelId: upstreamModelId,
          hidden: route.modelPolicyHidden === true,
          endpointMode: route.modelPolicyEndpointMode ?? "inherit",
          endpoints: route.modelPolicyEndpoints,
          preferredEndpoint: route.modelPolicyPreferredEndpoint,
          revision: route.rawModelPolicyRevision,
        })
      : undefined;
    const currentPolicyRevision = formatPolicyRevision(route?.rawPolicyRevision, route?.rawModelPolicyRevision);
    const currentEvaluated = route
      ? evaluateRouteEntry(
          {
            upstreamModelId,
            groupKey: route.billingGroupId.toLowerCase(),
            mediaType: currentMediaType,
            ...(currentDeclaration.length ? { declaredEndpoints: currentDeclaration } : {}),
            ...(route.mediaType === "text" && preferredEndpointFromProtocol(route.specPreferredProtocol)
              ? { modelPreferredEndpoint: preferredEndpointFromProtocol(route.specPreferredProtocol) }
              : {}),
          },
          currentGroupPolicy,
          { modelPolicy: currentModelPolicy },
        )
      : { listed: false as const };
    if (
      !route ||
      !currentEvaluated.listed ||
      !route.modelEnabled ||
      (route.pricingSyncStatus !== "synced" && route.pricingSyncStatus !== "stale") ||
      !route.pricingSyncedAt ||
      !route.pricingSourceChannelId ||
      !route.psSourceChannelId ||
      route.pricingSourceChannelId.toLowerCase() !== route.psSourceChannelId.toLowerCase() ||
      !route.priceChannelEnabled ||
      !route.priceCatalogLastSuccessAt ||
      (route.priceCatalogSyncStatus !== "synced" && route.priceCatalogSyncStatus !== "stale") ||
      !route.psCatalogSourceRevision ||
      route.psCatalogSourceRevision !== route.priceCatalogRevision ||
      route.billingGroupReason !== null ||
      route.billingGroupId.toLowerCase() !== routing.billingGroupId.toLowerCase() ||
      route.sourceChannelId.toLowerCase() !== routing.sourceChannelId.toLowerCase() ||
      route.upstreamGroupId !== routing.upstreamGroupId ||
      !Number.isFinite(groupRatio) ||
      groupRatio <= 0 ||
      groupRatio > 1000 ||
      !route.sealedApiKey ||
      (routing.sealedApiKey !== undefined && route.sealedApiKey !== routing.sealedApiKey) ||
      route.credentialRevision !== String(routing.credentialRevision) ||
      route.bindingRevision !== String(routing.bindingRevision) ||
      !isSamePolicyRevision(currentPolicyRevision, routing.policyRevision) ||
      route.catalogRevision !== String(routing.credentialRevision) ||
      (route.groupSyncStatus !== "synced" && route.groupSyncStatus !== "stale") ||
      (route.catalogSyncStatus !== "synced" && route.catalogSyncStatus !== "stale") ||
      !route.lastSuccessAt ||
      !route.channelEnabled ||
      (routing.baseUrl !== undefined && route.baseUrl !== routing.baseUrl)
    ) {
      throw Object.assign(new Error("渠道或分组配置已变化，请重新提交请求"), {
        status: 409,
        code: "channel_changed",
        upstreamNotAccepted: true,
      });
    }

    // 端点按预扣快照冻结的条目有效集合校验（未带快照字段的旧在途预扣退回当前合成结果，§8.5）。
    assertEndpointSupported(
      routing.effectiveEndpoints ?? currentEvaluated.effectiveEndpoints,
      input.endpoint,
      {
        constrained: routing.endpointConstrained ?? currentEvaluated.endpointConstrained,
        mediaType: routing.entryMediaType ?? currentMediaType,
      },
    );
    const path = input.pathFor ? input.pathFor(upstreamModelId) : input.path;

    let originUrl: URL;
    let channelOrigins: string[];
    let apiKey: string;
    try {
      originUrl = assertHttpsOrLoopbackOrigin(route.baseUrl, `渠道 ${route.channelName}`);
      channelOrigins = (route.downloadOrigins ?? []).map(o => assertHttpsOrLoopbackOrigin(o, "渠道下载白名单").origin);
      const aad = `billingGroup:${route.billingGroupId.toLowerCase()}:${route.sourceChannelId.toLowerCase()}:${route.upstreamGroupId}`;
      apiKey = database.unseal<string>(route.sealedApiKey, aad);
      if (typeof apiKey !== "string" || !apiKey.trim()) {
        throw new Error("empty_group_api_key");
      }
    } catch (error) {
      console.error("上游分组或渠道配置无效", { channelId: route.channelId, billingGroupId: route.billingGroupId, ...formatSafeErrorSummary(error) });
      throw upstreamUnavailable(503);
    }

    const breakerKey = `group:${route.billingGroupId.toLowerCase()}:${route.channelId.toLowerCase()}`;
    breaker.assertClosed(breakerKey);

    if (input.usageId && input.mediaType) {
      const preTask: SealedGatewayTask = {
        channelId: route.channelId,
        channelApiKey: apiKey,
        upstreamOrigin: originUrl.origin,
        upstreamSubmitPath: path,
        tenant: input.claims.tenant,
        modelId: input.modelId,
        mediaType: input.mediaType,
        ...(input.musicAction ? { musicAction: input.musicAction } : {}),
        downloadOrigins: channelOrigins,
        ...(input.requestId ? { submitRequestId: input.requestId } : {}),
      };
      const sealed = database.seal(preTask, `usageTask:${input.usageId}:${input.claims.sub}`);
      await billing.prepareDispatch({
        userId: input.claims.sub,
        usageId: input.usageId,
        channelId: route.channelId,
        sealedTask: sealed,
        nextCheckAt: new Date(Date.now() + Math.max(input.timeoutMs + 30_000, 150_000)),
        channelSnapshot: {
          modelId: upstreamModelId,
          baseUrl: route.baseUrl,
          billingGroupId: route.billingGroupId,
          sourceChannelId: route.sourceChannelId,
          upstreamGroupId: route.upstreamGroupId,
          credentialRevision: route.credentialRevision,
          bindingRevision: route.bindingRevision,
          ...(routing.policyRevision !== undefined ? { policyRevision: String(routing.policyRevision) } : {}),
          sealedApiKey: route.sealedApiKey,
        },
      });
    }

    const safeFetch = createSafeOutboundFetch([originUrl.origin], input.maxResponseBytes ?? 2 * 1024 * 1024, {
      timeoutMs: input.timeoutMs,
      ...(input.headersTimeoutMs !== undefined ? { headersTimeoutMs: input.headersTimeoutMs } : {}),
      ...(input.bodyIdleTimeoutMs !== undefined ? { bodyIdleTimeoutMs: input.bodyIdleTimeoutMs } : {}),
    });
    const body = upstreamModelId !== input.modelId && input.body && typeof input.body === "object" && !Array.isArray(input.body)
      && (input.body as Record<string, unknown>).model === input.modelId
      ? { ...(input.body as Record<string, unknown>), model: upstreamModelId }
      : input.body;
    const rawPayload = input.rawBody ? input.rawBody(upstreamModelId) : undefined;
    const rawPayloadBuffer = rawPayload ? Buffer.from(rawPayload.bytes.buffer, rawPayload.bytes.byteOffset, rawPayload.bytes.byteLength) : undefined;
    const startedAt = performance.now();
    const telemetry = buildDispatchTelemetry(path, input.endpoint, body, originUrl.origin, undefined, {
      groupKey: route.billingGroupId.toLowerCase(),
      policyRevision: routing.policyRevision ?? currentPolicyRevision,
    });
    let response: Response;
    try {
      response = await fetchWithBreaker(breakerKey, () => safeFetch(`${originUrl.origin}${path}`, {
        method: input.method,
        headers: {
          ...input.extraHeaders,
          Authorization: `Bearer ${apiKey}`,
          "User-Agent": gatewayUserAgent,
          Accept: "application/json, text/event-stream",
          ...idempotencyHeaders,
          ...(rawPayload ? { "Content-Type": rawPayload.contentType } : body !== undefined ? { "Content-Type": "application/json" } : {}),
        },
        ...(rawPayloadBuffer ? { body: rawPayloadBuffer } : body !== undefined ? { body: JSON.stringify(body) } : {}),
        signal: AbortSignal.timeout(input.timeoutMs),
      }));
    } catch (error) {
      if ((error as { upstreamNotAccepted?: boolean })?.upstreamNotAccepted === true) {
        throw upstreamUnavailable(503);
      }
      if ((error as { status?: number })?.status === 502) throw error;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
    }

    return {
      response,
      channelId: route.channelId,
      upstreamOrigin: originUrl.origin,
      downloadOrigins: channelOrigins,
      channelApiKey: apiKey,
      startedAt,
      telemetry,
    };
  }

  // 预扣前按当前权益先查一次端点声明，被拒请求不占用 requestId；派发时按预扣快照再核对一次（策略在两者之间变化时以派发为准）。
  // coda 租户的 getModelPrice 已按条目所选分组合成声明；按时长计费等未返回价格的模型留给派发时校验。
  async function precheckEndpoint(
    claims: OidcAccessTokenClaims,
    modelId: string,
    endpoint: EndpointType,
    siteTarget?: Awaited<ReturnType<typeof resolveSiteTarget>>,
  ): Promise<Awaited<ReturnType<typeof resolveSiteTarget>> | undefined> {
    if (claims.tenant !== "coda") {
      const target = siteTarget ?? await resolveSiteTarget(claims, modelId);
      assertMetadataEndpointSupported(target.modelMetadata, endpoint);
      return target;
    }
    assertPriceEndpointSupported(await billing.getModelPrice(modelId), endpoint);
    return undefined;
  }

  function respondDuplicateUsage(res: ExpressResponse, usage: Awaited<ReturnType<typeof billing.getUsageByRequest>> & {}, isStream = false) {
    const view = billing.viewUsage(usage);
    if (!isStream && usage.state === "succeeded" && view.receipt && typeof view.receipt === "object" && !Array.isArray(view.receipt)) {
      const rec = view.receipt as Record<string, unknown>;
      if (rec.object === "chat.completion" || rec.object === "response" || Array.isArray(rec.data)) {
        res.json(rec);
        return;
      }
    }
    res.status(202).json({ object: "request", ...view });
  }

  return {
    validateDownloadUrl,
    validateMediaUrlsInPayload,
    settleSyncUnknown,
    dispatchUpstream,
    precheckEndpoint,
    respondDuplicateUsage,
  };
}

export type GatewayUpstream = ReturnType<typeof createUpstream>;
