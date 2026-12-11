// 问题反馈收集 Worker（feedback.codabot.app）。只接收 apps/desktop/web/src/lib/feedback.ts 在用户点击提交后发来的反馈：
//   POST /report → 校验后写入 D1，优先等待同步到 GitHub issue 并返回 200 `{ issueNumber, issueUrl }`（超时或限流回退后台补同步并返回 204）
//   定时任务（每 30 分钟）→ 补同步积压的反馈；北京时间每天第一次运行时清理超过保留期的数据
// 反馈不带账号信息，日志已在客户端脱敏。不记录 IP、User-Agent 原文或任何请求头；IP 只用于限流。

import type { Env, ExecutionContext, ScheduledController } from "./bindings";
import { retryPending, problemTitle, syncReport } from "./github";
import { reserveDaily } from "./limits";
import { beijingDay, fingerprintOf, InvalidReport, parseReport } from "./report";

const maxBodyBytes = 3 * 1024 * 1024;
const syncWaitMs = 5_000;
const retentionDays = 180;
const dayMs = 86_400_000;
const allowedImageMimes = new Set(["image/png", "image/jpeg", "image/webp", "image/gif"]);
const imagePathPattern = /^\/images\/([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\/([A-Za-z0-9_-]{24,64})$/i;

const corsHeaders = { "Access-Control-Allow-Origin": "*", "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" };

function randomImageToken(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(24));
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

async function timingSafeStringMatch(left: string, right: string): Promise<boolean> {
  const encoder = new TextEncoder();
  const [a, b] = await Promise.all([
    crypto.subtle.digest("SHA-256", encoder.encode(left)),
    crypto.subtle.digest("SHA-256", encoder.encode(right)),
  ]);
  const leftBytes = new Uint8Array(a);
  const rightBytes = new Uint8Array(b);
  let diff = 0;
  for (let index = 0; index < leftBytes.length; index += 1) {
    diff |= leftBytes[index]! ^ rightBytes[index]!;
  }
  return diff === 0;
}

async function withTransientRetry<T>(fn: () => Promise<T>): Promise<T> {
  try {
    return await fn();
  } catch {
    await new Promise(resolve => setTimeout(resolve, 1_000));
    return await fn();
  }
}

function respond(status: number, extra: Record<string, string> = {}): Response {
  return new Response(null, { status, headers: { ...corsHeaders, ...extra } });
}

function respondJson(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { ...corsHeaders, "Content-Type": "application/json; charset=utf-8" },
  });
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
  const syncState = report.publicIssueSync ? "pending" : "skipped";
  const statements = [];
  if (report.error && fingerprint) {
    statements.push(env.DB.prepare(
      `INSERT INTO problems (fingerprint, title, reportCount, firstReceivedAt, lastReceivedAt) VALUES (?1, ?2, 1, ?3, ?3)
       ON CONFLICT (fingerprint) DO UPDATE SET title = excluded.title, reportCount = reportCount + 1, lastReceivedAt = excluded.lastReceivedAt`,
    ).bind(fingerprint, problemTitle(report.error), now));
  }
  statements.push(env.DB.prepare(
    `INSERT INTO reports (id, receivedAt, fingerprint, description, steps, appVersion, client, platform, browser, language, route, error, logs, publicIssueSync, syncState)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)`,
  ).bind(
    id, now, fingerprint, report.description, report.steps, report.appVersion, report.client, report.platform, report.browser,
    report.language, report.route, report.error && JSON.stringify(report.error), JSON.stringify(report.logs),
    report.publicIssueSync ? 1 : 0, syncState,
  ));
  for (const image of report.images) {
    statements.push(env.DB.prepare(
      `INSERT INTO reportImages (id, reportId, token, receivedAt, mimeType, width, height, data)
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)`,
    ).bind(
      crypto.randomUUID(), id, randomImageToken(), now, image.mimeType, image.width, image.height, image.bytes.buffer,
    ));
  }
  await env.DB.batch(statements);
  if (!report.publicIssueSync) return respond(204);
  let timer: ReturnType<typeof setTimeout> | undefined;
  const syncTask = syncReport(env, id, now).catch(error => {
    console.error(JSON.stringify({ message: "feedback sync failed", reportId: id, error: error instanceof Error ? error.message : String(error) }));
    return null;
  });
  ctx.waitUntil(syncTask);
  const synced = await Promise.race([
    syncTask,
    new Promise<null>(resolve => {
      timer = setTimeout(() => resolve(null), syncWaitMs);
    }),
  ]).finally(() => clearTimeout(timer));
  if (synced) return respondJson(200, synced);
  return respond(204);
}

async function handleImage(pathname: string, env: Env): Promise<Response> {
  const match = imagePathPattern.exec(pathname);
  if (!match) return respond(404);
  const [, id, token] = match;
  const readDb = typeof env.DB.withSession === "function" ? env.DB.withSession("first-unconstrained") : env.DB;
  const row = await readDb.prepare(
    "SELECT token, mimeType, data FROM reportImages WHERE id = ?1",
  ).bind(id!.toLowerCase()).first<{ token: string; mimeType: string; data: ArrayBuffer | number[] }>();
  if (!row || !(await timingSafeStringMatch(row.token, token!)) || !allowedImageMimes.has(row.mimeType)) {
    return respond(404);
  }
  const bytes = row.data instanceof ArrayBuffer ? new Uint8Array(row.data) : new Uint8Array(row.data);
  return new Response(bytes, {
    status: 200,
    headers: {
      "Content-Type": row.mimeType,
      "Content-Security-Policy": "default-src 'none'",
      "X-Content-Type-Options": "nosniff",
      "Referrer-Policy": "no-referrer",
      "Cache-Control": "private, max-age=86400, immutable",
    },
  });
}

// 当天第一次运行时删除超过保留期的反馈与问题、7 天前的计数；当天已清理过则跳过。
async function cleanupDaily(env: Env, now: number): Promise<void> {
  if (!(await reserveDaily(env.DB, "cleanup", now))) return;
  const cutoff = now - retentionDays * dayMs;
  await env.DB.batch([
    env.DB.prepare("DELETE FROM reportImages WHERE receivedAt < ?1").bind(cutoff),
    env.DB.prepare("DELETE FROM reports WHERE receivedAt < ?1").bind(cutoff),
    env.DB.prepare("DELETE FROM problems WHERE lastReceivedAt < ?1").bind(cutoff),
    env.DB.prepare("DELETE FROM dailyCounters WHERE day < ?1").bind(beijingDay(now - 7 * dayMs)),
  ]);
}

export default {
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    const pathname = new URL(request.url).pathname;
    if (pathname.startsWith("/images/")) {
      if (request.method !== "GET" && request.method !== "HEAD") return respond(405, { Allow: "GET, HEAD" });
      try {
        return await handleImage(pathname, env);
      } catch (error) {
        console.error(JSON.stringify({ message: "feedback image read failed", error: error instanceof Error ? error.message : String(error) }));
        return respond(503);
      }
    }
    if (pathname !== "/report") return respond(404);
    if (request.method === "OPTIONS") {
      return respond(204, { "Access-Control-Allow-Methods": "POST", "Access-Control-Allow-Headers": "Content-Type", "Access-Control-Max-Age": "86400" });
    }
    if (request.method !== "POST") return respond(405, { Allow: "POST, OPTIONS" });
    try {
      return await handleReport(request, env, ctx);
    } catch (error) {
      console.error(JSON.stringify({ message: "feedback report failed", error: error instanceof Error ? error.message : String(error) }));
      return respond(503);
    }
  },

  // 每 30 分钟一次（wrangler.jsonc 的 triggers）：补同步与每日清理隔离容错，单步短暂 D1/网络故障自动重试一次并记结构化日志。
  async scheduled(controller: ScheduledController, env: Env): Promise<void> {
    const now = Date.now();
    let retrySummary: { attempted: number; synced: number; rateLimited: boolean } | null = null;
    try {
      retrySummary = await withTransientRetry(() => retryPending(env, now));
    } catch (error) {
      console.error(JSON.stringify({ message: "feedback scheduled retryPending failed", cron: controller.cron, error: error instanceof Error ? error.message : String(error) }));
    }
    let cleanupOk = false;
    try {
      await withTransientRetry(() => cleanupDaily(env, now));
      cleanupOk = true;
    } catch (error) {
      console.error(JSON.stringify({ message: "feedback scheduled cleanupDaily failed", cron: controller.cron, error: error instanceof Error ? error.message : String(error) }));
    }
    console.log(JSON.stringify({ message: "feedback scheduled completed", cron: controller.cron, retry: retrySummary, cleanupOk }));
  },
};
