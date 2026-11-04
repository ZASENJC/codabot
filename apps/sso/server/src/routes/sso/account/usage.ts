import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { formatQuotaToPoints } from "@coda/billing";

const querySchema = z.object({
  limit: z.coerce.number().int().min(1).max(100).default(20),
  offset: z.coerce.number().int().min(0).max(100_000).default(0),
  state: z.enum(["running", "succeeded", "failed", "cancelled", "unknown"]).optional(),
  modelId: z.string().trim().min(1).max(256).optional(),
});

// 当前用户自己的模型调用明细；站点租户也有调用记录，但积分由站点计费，这里为 0。
// ACT: 按用户筛选后排序，没有 (userId, createdAt) 专用索引；单用户记录量很大时再加索引或改游标分页。
export default Router().get("/", validateFields(querySchema.shape, "query"), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  const { limit, offset, state, modelId } = querySchema.parse(req.query);
  const sql = runtime.database.sql;
  const [rows, modelRows] = await Promise.all([
    sql`
      SELECT us."id", us."requestId", us."modelId", us."mediaType", us."state",
             us."inputTokens", us."outputTokens", us."cachedTokens", us."cacheCreationTokens",
             us."pointsCharged"::text AS "pointsCharged",
             us."platformSubsidyPoints"::text AS "platformSubsidyPoints",
             h."heldPoints"::text AS "heldPoints",
             us."createdAt", us."updatedAt"
      FROM "usage" us
      LEFT JOIN "holds" h ON h."userId" = us."userId" AND h."requestId" = us."requestId" AND h."state" = 'held'
      WHERE us."userId" = ${session.userId}::uuid
        AND (${state ?? null}::text IS NULL OR us."state" = ${state ?? null})
        AND (${modelId ?? null}::text IS NULL OR us."modelId" = ${modelId ?? null})
      ORDER BY us."createdAt" DESC, us."id" DESC
      LIMIT ${limit + 1} OFFSET ${offset}
    ` as Promise<{
      id: string;
      requestId: string;
      modelId: string;
      mediaType: string;
      state: string;
      inputTokens: number;
      outputTokens: number;
      cachedTokens: number;
      cacheCreationTokens: number;
      pointsCharged: string;
      platformSubsidyPoints: string;
      heldPoints: string | null;
      createdAt: Date;
      updatedAt: Date;
    }[]>,
    sql`SELECT DISTINCT "modelId" FROM "usage" WHERE "userId" = ${session.userId}::uuid ORDER BY "modelId" ASC` as Promise<{ modelId: string }[]>,
  ]);
  res.json(success({
    items: rows.slice(0, limit).map(row => ({
      id: row.id,
      requestId: row.requestId,
      modelId: row.modelId,
      mediaType: row.mediaType,
      state: row.state,
      inputTokens: Number(row.inputTokens),
      outputTokens: Number(row.outputTokens),
      cachedTokens: Number(row.cachedTokens),
      cacheCreationTokens: Number(row.cacheCreationTokens),
      pointsCharged: formatQuotaToPoints(row.pointsCharged),
      platformSubsidyPoints: formatQuotaToPoints(row.platformSubsidyPoints),
      heldPoints: row.heldPoints === null ? null : formatQuotaToPoints(row.heldPoints),
      createdAt: row.createdAt.getTime(),
      updatedAt: row.updatedAt.getTime(),
    })),
    hasMore: rows.length > limit,
    models: modelRows.map(row => row.modelId),
  }));
});
