import { createHash, randomBytes } from "node:crypto";
import type { Request, Response as ExpressResponse } from "express";
import type { TenantId } from "@coda/identity/types";
import { formatSafeErrorSummary } from "@coda/server-kit/response";
import { extractMultipartBoundary, readMultipartRequestBuffer, splitMultipart } from "./multipart";
import { inspectDirectMusicAudio, maxDirectSourceBytes, maxDirectSourceDurationMs } from "./musicAudioInspect";
import { directSourcePresignTtlSeconds, type MusicSourceStorage } from "./musicSourceStorage";
import type { GatewayContext } from "./context";
import type { GatewayAuth } from "./auth";

const maxMultipartOverhead = 64 * 1024;
const maxMultipartBodyBytes = maxDirectSourceBytes + maxMultipartOverhead;

const quotaLimits = {
  concurrentPerUser: 2,
  concurrentGlobal: 8,
  hourlyCountPerUser: 20,
  dailyBytesPerUser: 200n * 1024n * 1024n,
  activeBytesPerUser: 100n * 1024n * 1024n,
  activeBytesGlobal: 10n * 1024n * 1024n * 1024n,
  retentionMs: 24 * 3600 * 1000,
  leaseMs: 24 * 3600 * 1000,
} as const;

const sourceIdPattern = /^msrc_[0-9a-f]{32}$/;
const uuidPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

type DirectSourceRow = {
  id: string;
  userId: string;
  tenant: TenantId;
  requestId: string;
  sha256: string;
  objectKey: string;
  mimeType: string;
  bytes: string | number;
  durationMs: number | null;
  state: "uploading" | "ready" | "failed" | "deleted" | "expired";
  errorCode: string | null;
  leaseUntil: Date | string | null;
  expiresAt: Date | string;
  cleanedAt: Date | string | null;
  createdAt: Date | string;
  updatedAt: Date | string;
};

export type PublicMusicDirectSource = {
  source_id: string;
  request_id: string;
  state: DirectSourceRow["state"];
  bytes: number;
  mime_type: string | null;
  duration_ms: number | null;
  created_at: number;
  expires_at: number;
  error_code: string | null;
};

function toUnixSeconds(value: Date | string): number {
  const ms = value instanceof Date ? value.getTime() : Date.parse(value);
  return Math.floor(ms / 1000);
}

function toDateMs(value: Date | string): number {
  return value instanceof Date ? value.getTime() : Date.parse(value);
}

function publicView(row: DirectSourceRow): PublicMusicDirectSource {
  const effectiveState = row.state === "ready" && toDateMs(row.expiresAt) <= Date.now() ? "expired" : row.state;
  return {
    source_id: row.id,
    request_id: row.requestId,
    state: effectiveState,
    bytes: Number(row.bytes),
    mime_type: effectiveState === "ready" ? row.mimeType : null,
    duration_ms: effectiveState === "ready" ? row.durationMs : null,
    created_at: toUnixSeconds(row.createdAt),
    expires_at: toUnixSeconds(row.expiresAt),
    error_code: row.errorCode,
  };
}

function failSource(message: string, status: number, code: string, extra?: Record<string, unknown>): never {
  throw Object.assign(new Error(message), { status, code, noCharge: true, upstreamNotAccepted: true, ...extra });
}

function parseUploadMultipart(raw: Buffer, boundary: string): { requestId?: string; file: Buffer } {
  const parts = splitMultipart(raw, boundary, 8);
  let requestId: string | undefined;
  let file: Buffer | undefined;
  for (const part of parts) {
    if (!part.isFile && (part.name === "request_id" || part.name === "requestId")) {
      if (requestId !== undefined) failSource("multipart 包含重复的 request_id 字段", 400, "invalid_request");
      const value = part.content.toString("utf8").trim();
      if (!value || value.length > 128) failSource("request_id 格式无效", 400, "invalid_request");
      requestId = value;
      continue;
    }
    if (part.isFile && part.name === "file") {
      if (file !== undefined) failSource("单次只允许上传一个音频文件", 400, "invalid_request");
      file = part.content;
      continue;
    }
    failSource("multipart 包含不支持的字段", 400, "invalid_request");
  }
  if (!file) failSource("缺少待上传的音频文件字段 file", 400, "invalid_request");
  return { requestId, file };
}

export function createMusicSources(
  ctx: GatewayContext,
  { authenticateRequest }: Pick<GatewayAuth, "authenticateRequest">,
  storage: MusicSourceStorage | null,
) {
  const { database } = ctx;
  const activePerUser = new Map<string, number>();
  let activeGlobal = 0;

  function acquireUploadSlot(userId: string): () => void {
    const userCount = activePerUser.get(userId) ?? 0;
    if (userCount >= quotaLimits.concurrentPerUser || activeGlobal >= quotaLimits.concurrentGlobal) {
      failSource("音乐来源上传并发已达上限，请稍后再试", 429, "rate_limited", { retryAfterSeconds: 10 });
    }
    activePerUser.set(userId, userCount + 1);
    activeGlobal++;
    let released = false;
    return () => {
      if (released) return;
      released = true;
      activeGlobal = Math.max(0, activeGlobal - 1);
      const next = (activePerUser.get(userId) ?? 1) - 1;
      if (next > 0) activePerUser.set(userId, next);
      else activePerUser.delete(userId);
    };
  }

  function requireEnabled(): MusicSourceStorage {
    if (!storage) {
      failSource("当前模型网关未开放直连音乐来源上传", 403, "music_source_disabled");
    }
    return storage;
  }

  async function uploadMusicSource(req: Request, res: ExpressResponse): Promise<void> {
    const claims = await authenticateRequest(req);
    const activeStorage = requireEnabled();
    const boundary = extractMultipartBoundary(req.headers["content-type"]);

    const declaredLength = Number(req.headers["content-length"]);
    if (Number.isFinite(declaredLength) && declaredLength > maxMultipartBodyBytes) {
      failSource("上传内容总大小超出上限", 413, "payload_too_large");
    }

    // 先抢占并发槽位并做小时配额快速拒绝，再读取请求体，避免慢速或超限上传占用内存。
    const releaseSlot = acquireUploadSlot(claims.sub);
    try {
      const preHeaderKey = req.get("idempotency-key")?.trim();
      const fastHourlyRows = await database.sql`
        SELECT COUNT(*)::int AS "count"
        FROM "musicDirectSources"
        WHERE "userId" = ${claims.sub}::uuid
          AND "createdAt" > now() - interval '1 hour'
      ` as { count: number }[];
      if ((fastHourlyRows[0]?.count ?? 0) >= quotaLimits.hourlyCountPerUser) {
        let isExistingReplay = false;
        if (preHeaderKey && uuidPattern.test(preHeaderKey)) {
          const hit = await database.sql`
            SELECT 1 FROM "musicDirectSources"
            WHERE "userId" = ${claims.sub}::uuid AND "requestId" = ${preHeaderKey.toLowerCase()}
            LIMIT 1
          ` as unknown[];
          isExistingReplay = hit.length > 0;
        }
        if (!isExistingReplay) {
          failSource("每小时音乐来源上传次数已达上限（20 次），请稍后再试", 429, "quota_exceeded", { retryAfterSeconds: 60 });
        }
      }

      const rawBuffer = await readMultipartRequestBuffer(req, maxMultipartBodyBytes);
      const parsed = parseUploadMultipart(rawBuffer, boundary);

      if (preHeaderKey && parsed.requestId && preHeaderKey.toLowerCase() !== parsed.requestId.toLowerCase()) {
        failSource("Idempotency-Key 与 request_id 不一致", 400, "invalid_request");
      }
      const requestId = (parsed.requestId ?? preHeaderKey ?? "").trim();
      if (!uuidPattern.test(requestId)) {
        failSource("缺少有效的 UUID 格式 request_id", 400, "invalid_request");
      }
      const normalizedRequestId = requestId.toLowerCase();
      res.locals.gatewayRequestId = normalizedRequestId;

      const inspected = inspectDirectMusicAudio(parsed.file);
      const sha256 = createHash("sha256").update(parsed.file).digest("hex");
      const byteLength = parsed.file.byteLength;
      const now = Date.now();
      const expiresAt = new Date(now + quotaLimits.retentionMs);
      const newSourceId = `msrc_${randomBytes(16).toString("hex")}`;
      const newObjectKey = activeStorage.objectKey(claims.tenant, claims.sub, newSourceId);

      const reserveResult = await database.sql.begin(async tx => {
        // 锁定用户行，串行化同一用户的幂等检查与滚动配额扣占。
        await tx`SELECT "id" FROM "users" WHERE "id" = ${claims.sub}::uuid FOR UPDATE`;

        const existingRows = await tx`
          SELECT * FROM "musicDirectSources"
          WHERE "userId" = ${claims.sub}::uuid AND "requestId" = ${normalizedRequestId}
          FOR UPDATE
        ` as DirectSourceRow[];
        const existing = existingRows[0];
        if (existing) {
          if (
            existing.tenant !== claims.tenant ||
            existing.sha256 !== sha256 ||
            Number(existing.bytes) !== byteLength
          ) {
            failSource("请求标识已绑定其他音频或租户", 409, "request_id_conflict");
          }
          if (existing.state === "uploading") {
            failSource("该音频仍在上传处理中，请稍后查询原请求", 409, "upload_in_progress");
          }
          return { replayed: true as const, row: existing };
        }

        const hourlyRows = await tx`
          SELECT COUNT(*)::int AS "count"
          FROM "musicDirectSources"
          WHERE "userId" = ${claims.sub}::uuid
            AND "createdAt" > now() - interval '1 hour'
        ` as { count: number }[];
        if ((hourlyRows[0]?.count ?? 0) >= quotaLimits.hourlyCountPerUser) {
          failSource("每小时音乐来源上传次数已达上限（20 次），请稍后再试", 429, "quota_exceeded", { retryAfterSeconds: 60 });
        }

        const dailyRows = await tx`
          SELECT COALESCE(SUM("bytes"), 0)::text AS "total"
          FROM "musicDirectSources"
          WHERE "userId" = ${claims.sub}::uuid
            AND "createdAt" > now() - interval '24 hours'
        ` as { total: string }[];
        if (BigInt(dailyRows[0]?.total ?? "0") + BigInt(byteLength) > quotaLimits.dailyBytesPerUser) {
          failSource("24 小时音乐来源累计上传量已达上限（200 MiB），请稍后再试", 429, "quota_exceeded", { retryAfterSeconds: 600 });
        }

        const userActiveRows = await tx`
          SELECT COALESCE(SUM("bytes"), 0)::text AS "total"
          FROM "musicDirectSources"
          WHERE "userId" = ${claims.sub}::uuid
            AND "cleanedAt" IS NULL
            AND "state" IN ('uploading', 'ready', 'deleted', 'expired')
        ` as { total: string }[];
        if (BigInt(userActiveRows[0]?.total ?? "0") + BigInt(byteLength) > quotaLimits.activeBytesPerUser) {
          failSource("当前账号活跃来源总容量已达上限（100 MiB），请删除旧来源或等待到期清理", 429, "quota_exceeded", { retryAfterSeconds: 60 });
        }

        const globalActiveRows = await tx`
          SELECT COALESCE(SUM("bytes"), 0)::text AS "total"
          FROM "musicDirectSources"
          WHERE "cleanedAt" IS NULL
            AND "state" IN ('uploading', 'ready', 'deleted', 'expired')
        ` as { total: string }[];
        if (BigInt(globalActiveRows[0]?.total ?? "0") + BigInt(byteLength) > quotaLimits.activeBytesGlobal) {
          failSource("音乐来源中转存储已满，请稍后再试", 429, "quota_exceeded", { retryAfterSeconds: 60 });
        }

        const inserted = await tx`
          INSERT INTO "musicDirectSources" (
            "id", "userId", "tenant", "requestId", "sha256", "objectKey",
            "mimeType", "bytes", "durationMs", "state", "expiresAt"
          ) VALUES (
            ${newSourceId}, ${claims.sub}::uuid, ${claims.tenant}, ${normalizedRequestId},
            ${sha256}, ${newObjectKey}, ${inspected.mimeType}, ${byteLength},
            ${inspected.durationMs}, 'uploading', ${expiresAt}
          )
          RETURNING *
        ` as DirectSourceRow[];

        return { replayed: false as const, row: inserted[0]! };
      });

      if (reserveResult.replayed) {
        res.status(200).json(publicView(reserveResult.row));
        return;
      }

      try {
        await activeStorage.write(newObjectKey, parsed.file, inspected.mimeType);
      } catch (error) {
        // 写入失败时不置 cleanedAt，由后台 cleanupExpiredSources 再次确认清理可能残留的孤儿对象。
        await database.sql`
          UPDATE "musicDirectSources"
          SET "state" = 'failed',
              "errorCode" = 'storage_write_failed',
              "updatedAt" = now()
          WHERE "id" = ${newSourceId} AND "state" = 'uploading'
        `.catch(() => {});
        throw error;
      }

      const readyExpiresAt = new Date(Date.now() + quotaLimits.retentionMs);
      const updated = await database.sql`
        UPDATE "musicDirectSources"
        SET "state" = 'ready',
            "expiresAt" = ${readyExpiresAt},
            "updatedAt" = now()
        WHERE "id" = ${newSourceId} AND "state" = 'uploading'
        RETURNING *
      ` as DirectSourceRow[];
      const finalRow = updated[0];
      if (!finalRow) {
        await activeStorage.remove(newObjectKey).catch(() => {});
        failSource("音频来源状态已变化，请重新查询", 409, "upload_state_changed");
      }

      res.status(201).json(publicView(finalRow));
    } finally {
      releaseSlot();
    }
  }

  async function getMusicSource(req: Request, res: ExpressResponse): Promise<void> {
    const claims = await authenticateRequest(req);
    const sourceId = typeof req.params.sourceId === "string" ? req.params.sourceId.trim() : "";
    if (!sourceIdPattern.test(sourceId)) {
      failSource("sourceId 格式无效", 400, "invalid_request");
    }
    const rows = await database.sql`
      SELECT * FROM "musicDirectSources"
      WHERE "id" = ${sourceId}
        AND "userId" = ${claims.sub}::uuid
        AND "tenant" = ${claims.tenant}
    ` as DirectSourceRow[];
    const row = rows[0];
    if (!row) {
      failSource("音乐来源不存在", 404, "source_not_found");
    }
    res.json(publicView(row));
  }

  async function getMusicSourceByRequest(req: Request, res: ExpressResponse): Promise<void> {
    const claims = await authenticateRequest(req);
    const requestId = typeof req.params.requestId === "string" ? req.params.requestId.trim().toLowerCase() : "";
    if (!uuidPattern.test(requestId)) {
      failSource("requestId 格式无效", 400, "invalid_request");
    }
    const rows = await database.sql`
      SELECT * FROM "musicDirectSources"
      WHERE "userId" = ${claims.sub}::uuid
        AND "tenant" = ${claims.tenant}
        AND "requestId" = ${requestId}
    ` as DirectSourceRow[];
    const row = rows[0];
    if (!row) {
      failSource("音乐来源不存在", 404, "source_not_found");
    }
    res.json(publicView(row));
  }

  async function deleteMusicSource(req: Request, res: ExpressResponse): Promise<void> {
    const claims = await authenticateRequest(req);
    const sourceId = typeof req.params.sourceId === "string" ? req.params.sourceId.trim() : "";
    if (!sourceIdPattern.test(sourceId)) {
      failSource("sourceId 格式无效", 400, "invalid_request");
    }

    const row = await database.sql.begin(async tx => {
      const rows = await tx`
        SELECT * FROM "musicDirectSources"
        WHERE "id" = ${sourceId}
          AND "userId" = ${claims.sub}::uuid
          AND "tenant" = ${claims.tenant}
        FOR UPDATE
      ` as DirectSourceRow[];
      const current = rows[0];
      if (!current) {
        failSource("音乐来源不存在", 404, "source_not_found");
      }
      if (current.state === "deleted") return current;
      const updated = await tx`
        UPDATE "musicDirectSources"
        SET "state" = 'deleted',
            "updatedAt" = now()
        WHERE "id" = ${sourceId}
        RETURNING *
      ` as DirectSourceRow[];
      return updated[0]!;
    });

    // 若未在租约保护期内且对象尚未清理，立即尝试删除 R2 对象；失败留给后台定时清理重试。
    const leaseActive = row.leaseUntil !== null && toDateMs(row.leaseUntil) > Date.now();
    if (storage && !row.cleanedAt && !leaseActive) {
      try {
        await storage.remove(row.objectKey);
        await database.sql`
          UPDATE "musicDirectSources"
          SET "cleanedAt" = now(), "updatedAt" = now()
          WHERE "id" = ${row.id} AND "cleanedAt" IS NULL
        `;
      } catch (error) {
        console.warn("删除音乐直连来源对象失败，待后台清理重试", {
          sourceId: row.id,
          ...formatSafeErrorSummary(error),
        });
      }
    }

    res.json(publicView(row));
  }

  // 在预扣积分前原子校验全部直连来源的归属、租户、状态、大小、时长并续租 24 小时，
  // 随后即时生成 6 小时 SigV4 预签名 GET 地址（仅在内存传递，绝不写入数据库、收据或日志）。
  async function resolveForTask(input: {
    userId: string;
    tenant: TenantId;
    sourceIds: readonly string[];
    maxDurationMs?: number;
  }): Promise<{ urls: string[]; sourceIds: string[] }> {
    const activeStorage = requireEnabled();
    if (input.sourceIds.length === 0 || input.sourceIds.length > 5) {
      failSource("来源音频数量无效", 400, "invalid_request");
    }
    const durationLimitMs = input.maxDurationMs !== undefined
      ? Math.min(maxDirectSourceDurationMs, input.maxDurationMs)
      : maxDirectSourceDurationMs;
    for (const id of input.sourceIds) {
      if (!sourceIdPattern.test(id)) {
        failSource("来源音频标识无效", 400, "invalid_request");
      }
    }
    const uniqueSorted = [...new Set(input.sourceIds)].sort();
    const leasedUntil = new Date(Date.now() + quotaLimits.leaseMs);

    const keyById = await database.sql.begin(async tx => {
      const map = new Map<string, string>();
      for (const id of uniqueSorted) {
        const rows = await tx`
          SELECT * FROM "musicDirectSources"
          WHERE "id" = ${id}
            AND "userId" = ${input.userId}::uuid
            AND "tenant" = ${input.tenant}
          FOR UPDATE
        ` as DirectSourceRow[];
        const row = rows[0];
        if (!row) {
          // 跨用户、跨租户或不存在的资源统一返回 404，不泄露存在性（AGENTS.md 状态码语义）。
          failSource("来源音频不存在或无权使用", 404, "source_not_found");
        }
        if (
          row.state !== "ready" ||
          row.cleanedAt !== null ||
          toDateMs(row.expiresAt) <= Date.now() ||
          Number(row.bytes) <= 0 ||
          Number(row.bytes) > maxDirectSourceBytes ||
          (row.durationMs !== null && row.durationMs <= 0)
        ) {
          failSource("来源音频已过期或不可用，请重新上传", 400, "source_unavailable");
        }
        if (row.durationMs !== null && row.durationMs > durationLimitMs) {
          const limitSeconds = Math.floor(durationLimitMs / 1000);
          failSource(`来源音频时长超过当前操作上限（${limitSeconds} 秒），请剪辑后再提交`, 400, "audio_too_long");
        }
        await tx`
          UPDATE "musicDirectSources"
          SET "leaseUntil" = GREATEST(COALESCE("leaseUntil", now()), ${leasedUntil}),
              "updatedAt" = now()
          WHERE "id" = ${id}
        `;
        map.set(id, row.objectKey);
      }
      return map;
    });

    const urls = input.sourceIds.map(id => {
      const objectKey = keyById.get(id);
      if (!objectKey) failSource("来源音频不可用", 400, "source_unavailable");
      return activeStorage.presignGet(objectKey, directSourcePresignTtlSeconds);
    });
    return { urls, sourceIds: [...input.sourceIds] };
  }

  async function cleanupExpiredSources(): Promise<void> {
    if (!storage) return;
    await database.sql`
      UPDATE "musicDirectSources"
      SET "state" = 'failed',
          "errorCode" = 'upload_timeout',
          "updatedAt" = now()
      WHERE "state" = 'uploading'
        AND "createdAt" <= now() - interval '5 minutes'
    `;
    await database.sql`
      UPDATE "musicDirectSources"
      SET "state" = 'expired',
          "updatedAt" = now()
      WHERE "state" = 'ready'
        AND "expiresAt" <= now()
    `;
    const due = await database.sql`
      SELECT "id", "objectKey"
      FROM "musicDirectSources"
      WHERE "cleanedAt" IS NULL
        AND "state" IN ('expired', 'deleted', 'failed')
        AND ("leaseUntil" IS NULL OR "leaseUntil" <= now())
        AND "updatedAt" <= now() - interval '1 minute'
      ORDER BY "updatedAt" ASC
      LIMIT 100
    ` as { id: string; objectKey: string }[];
    for (const row of due) {
      try {
        await storage.remove(row.objectKey);
        await database.sql`
          UPDATE "musicDirectSources"
          SET "cleanedAt" = now(), "updatedAt" = now()
          WHERE "id" = ${row.id} AND "cleanedAt" IS NULL
        `;
      } catch (error) {
        console.error("清理过期音乐直连来源对象失败", {
          sourceId: row.id,
          ...formatSafeErrorSummary(error),
        });
      }
    }
  }

  return {
    enabled: storage !== null,
    uploadMusicSource,
    getMusicSource,
    getMusicSourceByRequest,
    deleteMusicSource,
    resolveForTask,
    cleanupExpiredSources,
  };
}

export type GatewayMusicSources = ReturnType<typeof createMusicSources>;
