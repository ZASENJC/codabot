import type { Request, Response as ExpressResponse } from "express";
import { isPrivateOrReservedIp } from "@coda/identity/oidc";
import { assertHttpsOrLoopbackOrigin } from "@coda/server-kit/net";
import type { SealedGatewayTask } from "./schemas";
import type { GatewayContext } from "./context";
import type { GatewayAuth } from "./auth";

// 请求查询：按 requestId 查询计费记录与下载策略。
export function createRequests(ctx: GatewayContext, { authenticateRequest }: GatewayAuth) {
  const { database, billing, globalDownloadOrigins } = ctx;

  async function getDownloadPolicy(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const requestId = typeof req.params.requestId === "string" ? req.params.requestId : "";
    if (!requestId || requestId.length > 128 || !/^[A-Za-z0-9_.:-]+$/.test(requestId) || Object.keys(req.query).length) {
      throw Object.assign(new Error("请求参数无效"), { status: 400, code: "invalid_request" });
    }
    const usage = await billing.getUsageByRequest(claims.sub, requestId);
    if (!usage || usage.userId !== claims.sub || usage.tenant !== claims.tenant || !["video", "audio", "music"].includes(usage.mediaType)) {
      throw Object.assign(new Error("任务不存在"), { status: 404, code: "task_not_found" });
    }
    if (usage.state !== "succeeded") throw Object.assign(new Error("任务尚未成功"), { status: 409, code: "task_not_succeeded" });
    let mediaType = usage.mediaType;
    let taskOrigins: string[] = [];
    if (usage.sealedTask) {
      let meta: SealedGatewayTask;
      try { meta = database.unseal<SealedGatewayTask>(usage.sealedTask, `usageTask:${usage.id}:${claims.sub}`); }
      catch { throw Object.assign(new Error("任务来源不可用"), { status: 409, code: "invalid_task_metadata" }); }
      if (!meta || meta.tenant !== usage.tenant || meta.modelId !== usage.modelId || meta.channelId !== usage.channelId
        || (meta.submitRequestId !== undefined && meta.submitRequestId !== requestId)
        || !(meta.mediaType === usage.mediaType || (usage.mediaType === "audio" && meta.mediaType === "music"))) {
        throw Object.assign(new Error("任务来源不可用"), { status: 409, code: "invalid_task_metadata" });
      }
      mediaType = meta.mediaType;
      const hasBoundTask = typeof meta.upstreamTaskId === "string" && meta.upstreamTaskId.length > 0;
      if (usage.mediaType === "audio" && !hasBoundTask) {
        throw Object.assign(new Error("任务来源不可用"), { status: 409, code: "invalid_task_metadata" });
      }
      if (claims.tenant === "coda" && hasBoundTask && typeof meta.channelId === "string"
        && meta.submitRequestId === requestId && typeof meta.upstreamOrigin === "string"
        && Array.isArray(meta.downloadOrigins) && meta.downloadOrigins.every(value => typeof value === "string")) {
        const upstream = assertHttpsOrLoopbackOrigin(meta.upstreamOrigin, "任务上游来源");
        if (upstream.origin === meta.upstreamOrigin) taskOrigins = meta.downloadOrigins;
      }
    } else if (usage.mediaType === "audio") {
      throw Object.assign(new Error("任务来源不可用"), { status: 409, code: "invalid_task_metadata" });
    }
    const origins = [...new Set([...globalDownloadOrigins, ...taskOrigins].map(value => {
      const url = assertHttpsOrLoopbackOrigin(value, "素材下载白名单");
      if (url.protocol !== "https:" || url.origin !== value || url.hostname === "localhost" || isPrivateOrReservedIp(url.hostname)) {
        throw Object.assign(new Error("素材下载来源配置无效"), { status: 503 });
      }
      return url.origin;
    }))];
    res.json({ requestId, taskId: usage.id, userId: claims.sub, tenant: claims.tenant, sessionId: claims.sid, mediaType, origins });
  }

  async function getRequest(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const requestId = typeof req.params.requestId === "string" ? req.params.requestId.trim() : "";
    if (!requestId || requestId.length > 128 || !/^[A-Za-z0-9_.:-]+$/.test(requestId)) {
      throw Object.assign(new Error("requestId 格式无效"), { status: 400, code: "invalid_request_id" });
    }
    const usage = await billing.getUsageByRequest(claims.sub, requestId);
    if (!usage || usage.tenant !== claims.tenant) {
      throw Object.assign(new Error("请求记录不存在"), { status: 404, code: "request_not_found" });
    }
    const view = billing.viewUsage(usage);
    if (usage.sealedTask && (usage.mediaType === "video" || usage.mediaType === "music" || usage.mediaType === "audio")) {
      let taskBound = false;
      if (usage.mediaType === "video") {
        try {
          const meta = database.unseal<SealedGatewayTask>(usage.sealedTask, `usageTask:${usage.id}:${claims.sub}`);
          taskBound = meta.tenant === claims.tenant && meta.mediaType === "video" && meta.modelId === usage.modelId
            && meta.channelId === usage.channelId && meta.submitRequestId === requestId
            && typeof meta.upstreamTaskId === "string" && meta.upstreamTaskId.trim().length > 0
            && meta.upstreamTaskId === meta.upstreamTaskId.trim() && meta.upstreamTaskId.length <= 256;
        } catch { /* 不完整的任务保持待确认。 */ }
      }
      res.json({ object: "request", ...view, receipt: null, ...(usage.mediaType === "video" ? { taskBound } : {}) });
      return;
    }
    res.json({ object: "request", ...view });
  }

  return {
    getRequest,
    getDownloadPolicy,
  };
}

export type GatewayRequests = ReturnType<typeof createRequests>;
