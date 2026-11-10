import { z } from "zod";
import { readResponseTextLimited } from "@coda/identity/oidc";
import type { SsoDatabase } from "@/utils/sso/database";
import { assertHttpsOrLoopbackOrigin, createSafeOutboundFetch } from "@/utils/sso/database";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import { verifyAdminActor } from "@/utils/sso/adminActor";

// 管理后台「使用统计」：管理员身份核验后，带共享密钥向匿名统计 Worker（apps/telemetry）的 GET /stats 取汇总数据。
// 浏览器只访问 SSO；Worker 只返回聚合数字，不含会话或匿名 ID。两个环境变量都不配置时功能关闭，只配一个视为配置错误。
export const telemetryDays = ["7", "30", "90"] as const;

const count = z.number().finite().nonnegative();
const agentSchema = z.object({
  started: count, success: count, failed: count, cancelled: count,
  durationMs: z.object({ success: count, failed: count, cancelled: count }),
});
const scopePair = z.object({ coda: count, work: count });
const bucket = z.object({ key: z.string().max(80), users: count, sessions: count });
const statsSchema = z.object({
  generatedAt: count,
  timeZone: z.string().max(64),
  days: z.union([z.literal(7), z.literal(30), z.literal(90)]),
  today: z.string().regex(/^\d{4}-\d{2}-\d{2}$/),
  live: z.object({ users: count, sessions: count, windowSeconds: count }),
  series: z.array(z.object({
    date: z.string().regex(/^\d{4}-\d{2}-\d{2}$/),
    users: count, sessions: count, activeSeconds: count, newUsers: count,
    retainedNextDay: count.nullable(),
    agentStarted: scopePair, agentSuccess: scopePair,
  })).max(90),
  retention: z.object({
    nextDay: z.object({ cohort: count, retained: count }),
    day7: z.object({ cohort: count, retained: count }),
  }),
  distributions: z.object({
    client: z.array(bucket).max(20), appVersion: z.array(bucket).max(20),
    platform: z.array(bucket).max(20), language: z.array(bucket).max(20),
  }),
  features: z.object({
    users: count, codaUsers: count, workUsers: count,
    events: z.array(z.object({ key: z.string().max(64), total: count, users: count })).max(50),
  }),
  canvas: z.object({
    canvases: count, avgNodes: count, avgEdges: count,
    nodeTypes: z.array(z.object({ key: z.string().max(64), nodes: count, canvases: count })).max(50),
  }),
  agent: z.object({ coda: agentSchema, work: agentSchema }),
});

export type TelemetryStats = z.infer<typeof statsSchema>;

function readConfig(env: Record<string, string | undefined>) {
  const origin = env.CODA_TELEMETRY_ORIGIN?.trim() ?? "";
  const secret = env.CODA_TELEMETRY_STATS_SECRET?.trim() ?? "";
  if (!origin && !secret) return null;
  if (!origin || !secret) throw new Error("CODA_TELEMETRY_ORIGIN 与 CODA_TELEMETRY_STATS_SECRET 必须同时配置或同时留空");
  assertHttpsOrLoopbackOrigin(origin, "CODA_TELEMETRY_ORIGIN");
  if (!/^[\w.~+/=-]{32,256}$/.test(secret)) throw new Error("CODA_TELEMETRY_STATS_SECRET 须为 32–256 位且不含空白的字符串");
  return { origin, secret };
}

export function createAdminTelemetry({ database, env = process.env }: { database: SsoDatabase; env?: Record<string, string | undefined> }) {
  const config = readConfig(env);
  const safeFetch = config ? createSafeOutboundFetch([config.origin], 512 * 1024, { timeoutMs: 15_000 }) : undefined;

  async function read(session: SsoAuthenticatedSession, days: (typeof telemetryDays)[number]): Promise<{ configured: false } | ({ configured: true } & TelemetryStats)> {
    await verifyAdminActor(database.sql, session, false);
    if (!config || !safeFetch) return { configured: false };
    let response: Response;
    try {
      response = await safeFetch(`${config.origin}/stats?days=${days}`, {
        headers: { Authorization: `Bearer ${config.secret}`, Accept: "application/json" },
        redirect: "error",
      });
    } catch (error) {
      throw Object.assign(new Error("使用统计服务不可达"), { status: 503, cause: error });
    }
    const text = await readResponseTextLimited(response, 512 * 1024);
    if (!response.ok) throw Object.assign(new Error(`使用统计服务返回 ${response.status}`), { status: 503 });
    let parsed: unknown;
    try { parsed = JSON.parse(text); }
    catch { throw Object.assign(new Error("使用统计服务响应无法解析"), { status: 502 }); }
    const stats = statsSchema.safeParse(parsed);
    if (!stats.success) throw Object.assign(new Error("使用统计服务响应格式不正确"), { status: 502 });
    return { configured: true, ...stats.data };
  }

  return { read };
}

export type SsoAdminTelemetry = ReturnType<typeof createAdminTelemetry>;
