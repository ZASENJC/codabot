// 问题反馈收集 Worker（feedback.codabot.app）。只接收 apps/desktop/web/src/lib/feedback.ts 在用户点击提交后发来的反馈：
//   POST /report → 校验后写入 D1，再在后台同步到 GitHub issue；成功返回 204
//   定时任务（每 30 分钟）→ 补同步积压的反馈；北京时间每天第一次运行时清理超过保留期的数据
// 反馈不带账号信息，日志已在客户端脱敏。不记录 IP、User-Agent 原文或任何请求头；IP 只用于限流。

import type { Env, ExecutionContext } from "./bindings";
import { retryPending, problemTitle, syncReport } from "./github";
import { reserveDaily } from "./limits";
import { beijingDay, fingerprintOf, InvalidReport, parseReport } from "./report";

const maxBodyBytes = 64 * 1024;
const retentionDays = 180;
const dayMs = 86_400_000;

const corsHeaders = { "Access-Control-Allow-Origin": "*", "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" };

function respond(status: number, extra: Record<string, string> = {}): Response {
  return new Response(null, { status, headers: { ...corsHeaders, ...extra } });
}

// 超过上限返回 undefined；按实际读到的字节计数，不只信任 Content-Length。
async function readBody(request: Request): Promise<string | undefined> {
  if (Number(request.headers.get("content-length") ?? 0) > maxBodyBytes) return undefined;
  if (!request.body) return "";
  const reader = request.body.getReader();
  const chunks: Uint8Array<ArrayBuffer>[] = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > maxBodyBytes) {
      await reader.cancel();
      return undefined;
    }
    chunks.push(value);
  }
  return new Blob(chunks).text();
}

async function handleReport(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  const ip = request.headers.get("cf-connecting-ip") ?? "unknown";
  if (!(await env.IP_LIMIT.limit({ key: ip })).success) return respond(429, { "Retry-After": "60" });
  const body = await readBody(request);
  if (body === undefined) return respond(413);
  const now = Date.now();
  let report: ReturnType<typeof parseReport>;
  try {
    report = parseReport(JSON.parse(body), now);
  } catch (error) {
    if (error instanceof SyntaxError || error instanceof InvalidReport) return respond(400);
    throw error;
  }
  // 当天总量用完后直接拒绝，不入库，避免批量提交占满数据库。
  if (!(await reserveDaily(env.DB, "reports", now))) return respond(429, { "Retry-After": "3600" });
  const id = crypto.randomUUID();
  const fingerprint = report.error ? await fingerprintOf(report.error) : null;
  const statements = [];
  if (report.error && fingerprint) {
    statements.push(env.DB.prepare(
      `INSERT INTO problems (fingerprint, title, reportCount, firstReceivedAt, lastReceivedAt) VALUES (?1, ?2, 1, ?3, ?3)
       ON CONFLICT (fingerprint) DO UPDATE SET reportCount = reportCount + 1, lastReceivedAt = excluded.lastReceivedAt`,
    ).bind(fingerprint, problemTitle(report.error), now));
  }
  statements.push(env.DB.prepare(
    `INSERT INTO reports (id, receivedAt, fingerprint, description, steps, appVersion, client, platform, browser, language, route, error, logs, syncState)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 'pending')`,
  ).bind(
    id, now, fingerprint, report.description, report.steps, report.appVersion, report.client, report.platform, report.browser,
    report.language, report.route, report.error && JSON.stringify(report.error), JSON.stringify(report.logs),
  ));
  await env.DB.batch(statements);
  ctx.waitUntil(syncReport(env, id, now).catch(error => console.error("feedback sync failed", id, error)));
  return respond(204);
}

// 当天第一次运行时删除超过保留期的反馈与问题、7 天前的计数；当天已清理过则跳过。
async function cleanupDaily(env: Env, now: number): Promise<void> {
  if (!(await reserveDaily(env.DB, "cleanup", now))) return;
  await env.DB.batch([
    env.DB.prepare("DELETE FROM reports WHERE receivedAt < ?1").bind(now - retentionDays * dayMs),
    env.DB.prepare("DELETE FROM problems WHERE lastReceivedAt < ?1").bind(now - retentionDays * dayMs),
    env.DB.prepare("DELETE FROM dailyCounters WHERE day < ?1").bind(beijingDay(now - 7 * dayMs)),
  ]);
}

export default {
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    if (new URL(request.url).pathname !== "/report") return respond(404);
    if (request.method === "OPTIONS") {
      return respond(204, { "Access-Control-Allow-Methods": "POST", "Access-Control-Allow-Headers": "Content-Type", "Access-Control-Max-Age": "86400" });
    }
    if (request.method !== "POST") return respond(405, { Allow: "POST, OPTIONS" });
    try {
      return await handleReport(request, env, ctx);
    } catch (error) {
      console.error("feedback report failed", error);
      return respond(503);
    }
  },

  // 每 30 分钟一次（wrangler.jsonc 的 triggers）：先补同步，再做每天一次的清理。失败会记在定时任务的运行记录里，下次照常运行。
  async scheduled(_controller: unknown, env: Env): Promise<void> {
    const now = Date.now();
    await retryPending(env, now);
    await cleanupDaily(env, now);
  },
};
