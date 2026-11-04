import type { Request, Response as ExpressResponse } from "express";
import { createSafeOutboundFetch, isPrivateOrReservedIp } from "@coda/identity/oidc";
import type { OidcAccessTokenClaims } from "@coda/identity/oidc";
import { formatSafeErrorSummary } from "@coda/server-kit/response";
import { assertHttpsOrLoopbackOrigin } from "@coda/server-kit/net";
import type { ChannelRecord, SealedGatewayTask } from "./schemas";
import { upstreamUnavailable, weightedOrder } from "./helpers";
import type { GatewayContext } from "./context";
import type { GatewayAuth } from "./auth";

// 上游分发：渠道与站点选路、下载地址白名单、同步请求未知结算与重复请求回放。
export function createUpstream(ctx: GatewayContext, { resolveSiteTarget }: GatewayAuth) {
  const { database, billing, globalDownloadOrigins } = ctx;

  async function loadChannelsForModel(modelId: string): Promise<ChannelRecord[]> {
    const rows = await database.sql`
      SELECT "id", "name", "baseUrl", "sealedApiKey", "models", "weight", "priority", "downloadOrigins", "enabled"
      FROM "channels"
      WHERE "enabled" = true AND "models" ? ${modelId}
      ORDER BY "priority" DESC, "createdAt" ASC
    ` as ChannelRecord[];
    return weightedOrder(rows);
  }

  function validateDownloadUrl(rawUrl: string, allowedOrigins: readonly string[]) {
    let parsed: URL;
    try { parsed = new URL(rawUrl); }
    catch { throw Object.assign(new Error("上游返回的媒体地址无效"), { status: 502, code: "invalid_media_url" }); }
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

  async function settleSyncUnknown(claims: OidcAccessTokenClaims, requestId: string, channelId: string | null, reason: SyncUnknownReason) {
    await billing.settleRequest({ userId: claims.sub, requestId, state: "unknown", channelId, reconcileReason: reason, nextCheckAt: null });
  }

  async function dispatchUpstream(input: {
    claims: OidcAccessTokenClaims;
    modelId: string;
    path: string;
    method: "GET" | "POST" | "DELETE";
    body?: unknown;
    timeoutMs: number;
    maxResponseBytes?: number;
    requestId?: string;
    usageId: string;
    mediaType?: "video" | "audio" | "music";
    musicAction?: string;
    resolvedSiteTarget?: Awaited<ReturnType<typeof resolveSiteTarget>>;
  }): Promise<{
    response: Response;
    channelId: string | null;
    upstreamOrigin: string;
    downloadOrigins: string[];
    channelApiKey?: string;
    siteTarget?: Awaited<ReturnType<typeof resolveSiteTarget>>;
  }> {
    // 上游按渠道账号而非 SSO 用户划分幂等键：只用每次预扣唯一的 usageId，不透传客户端可控的 requestId，避免不同用户相同 requestId 时重放到别人的任务。
    const idempotencyHeaders: Record<string, string> = input.requestId
      ? { "Idempotency-Key": input.usageId, "X-Request-Id": input.requestId }
      : {};

    if (input.claims.tenant !== "coda") {
      const target = input.resolvedSiteTarget ?? await resolveSiteTarget(input.claims, input.modelId);
      if (input.usageId && input.mediaType) {
        const preTask: SealedGatewayTask = {
          channelId: null,
          upstreamOrigin: target.origin,
          upstreamSubmitPath: input.path,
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
      const safeFetch = createSafeOutboundFetch([target.origin], input.maxResponseBytes ?? 2 * 1024 * 1024, { timeoutMs: input.timeoutMs });
      let response: Response;
      try {
        response = await safeFetch(`${target.origin}${input.path}`, {
          method: input.method,
          headers: {
            Authorization: `Bearer ${target.apiKey}`,
            Accept: "application/json, text/event-stream",
            ...idempotencyHeaders,
            ...(input.body !== undefined ? { "Content-Type": "application/json" } : {}),
            // 站点按登录令牌中继时不指定分组会走 auto 而被拒；用权益展示与计价所用的主分组，分组名可能含非 ASCII，按 URL 编码传递。
            ...(target.modelMetadata?.group ? { "X-Coda-Group": encodeURIComponent(target.modelMetadata.group) } : {}),
          },
          ...(input.body !== undefined ? { body: JSON.stringify(input.body) } : {}),
          signal: AbortSignal.timeout(input.timeoutMs),
        });
      } catch (error) {
        if ((error as { upstreamNotAccepted?: boolean })?.upstreamNotAccepted === true) throw upstreamUnavailable();
        if ((error as { status?: number })?.status === 502) throw error;
        throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
      }
      return {
        response,
        channelId: null,
        upstreamOrigin: target.origin,
        downloadOrigins: target.downloadOrigins,
        siteTarget: target,
      };
    }

    const channels = await loadChannelsForModel(input.modelId);
    if (!channels.length) {
      throw Object.assign(new Error("当前模型暂无可用上游渠道"), {
        status: 503,
        code: "no_available_channel",
        upstreamNotAccepted: true,
      });
    }

    let lastStatus = 503;
    for (let i = 0; i < channels.length; i++) {
      const channel = channels[i]!;
      const isLast = i + 1 === channels.length;
      let originUrl: URL;
      let channelOrigins: string[];
      let apiKey: string;
      try {
        originUrl = assertHttpsOrLoopbackOrigin(channel.baseUrl, `渠道 ${channel.name}`);
        channelOrigins = (channel.downloadOrigins ?? []).map(o => assertHttpsOrLoopbackOrigin(o, "渠道下载白名单").origin);
        apiKey = database.unseal<string>(channel.sealedApiKey, `channel:${channel.id}`);
      } catch (error) {
        console.error("上游渠道配置无效", { channelId: channel.id, ...formatSafeErrorSummary(error) });
        lastStatus = 503;
        if (!isLast) continue;
        throw upstreamUnavailable(lastStatus);
      }
      if (input.usageId && input.mediaType) {
        const preTask: SealedGatewayTask = {
          channelId: channel.id,
          channelApiKey: apiKey,
          upstreamOrigin: originUrl.origin,
          upstreamSubmitPath: input.path,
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
          channelId: channel.id,
          sealedTask: sealed,
          nextCheckAt: new Date(Date.now() + Math.max(input.timeoutMs + 30_000, 150_000)),
          channelSnapshot: { baseUrl: channel.baseUrl, sealedApiKey: channel.sealedApiKey, modelId: input.modelId },
        });
      }
      const safeFetch = createSafeOutboundFetch([originUrl.origin], input.maxResponseBytes ?? 2 * 1024 * 1024, { timeoutMs: input.timeoutMs });
      let response: Response;
      try {
        response = await safeFetch(`${originUrl.origin}${input.path}`, {
          method: input.method,
          headers: {
            Authorization: `Bearer ${apiKey}`,
            Accept: "application/json, text/event-stream",
            ...idempotencyHeaders,
            ...(input.body !== undefined ? { "Content-Type": "application/json" } : {}),
          },
          ...(input.body !== undefined ? { body: JSON.stringify(input.body) } : {}),
          signal: AbortSignal.timeout(input.timeoutMs),
        });
      } catch (error) {
        if ((error as { upstreamNotAccepted?: boolean })?.upstreamNotAccepted === true) {
          lastStatus = 503;
          if (!isLast) continue;
          throw upstreamUnavailable(lastStatus);
        }
        if ((error as { status?: number })?.status === 502) throw error;
        throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
      }

      return {
        response,
        channelId: channel.id,
        upstreamOrigin: originUrl.origin,
        downloadOrigins: channelOrigins,
        channelApiKey: apiKey,
      };
    }

    throw upstreamUnavailable(lastStatus);
  }

  function respondDuplicateUsage(res: ExpressResponse, usage: Awaited<ReturnType<typeof billing.getUsageByRequest>> & {}) {
    const view = billing.viewUsage(usage);
    if (usage.state === "succeeded" && view.receipt && typeof view.receipt === "object" && !Array.isArray(view.receipt)) {
      const rec = view.receipt as Record<string, unknown>;
      if (rec.object === "chat.completion" || Array.isArray(rec.data)) {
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
    respondDuplicateUsage,
  };
}

export type GatewayUpstream = ReturnType<typeof createUpstream>;
