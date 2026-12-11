// 匿名使用统计的收集 Worker（telemetry.codabot.app）。只接收 apps/desktop/web/src/lib/anonymousData.ts 上报的数据：
//   POST /report  → 校验后按会话写入 D1，成功（含重复或过期的上报）一律 204
//   GET  /stats   → 只给管理后台用的汇总数据，凭共享密钥访问（见 stats.ts）
// 客户端在同一会话内每次都发累计值并递增 sequence，这里每个 sessionId 只保留 sequence 最大的一份，
// 汇总时直接对会话求和，不会因为重复或乱序上报而重复计数。不记录 IP、User-Agent 原文或任何请求头。

import type { Env, ExecutionContext, ScheduledController } from "./bindings";
import { handleStats, refreshStatsSnapshots } from "./stats";

const maxBodyBytes = 16 * 1024;
const retentionDays = 365;
const retentionBatchSize = 5000;
const retentionMaxBatches = 10;
const maxCount = 10_000_000;
const maxSeconds = 100_000_000;
const maxDurationMs = 1_000_000_000_000;
const earliestSession = Date.UTC(2025, 0, 1);
const dayMs = 86_400_000;
const offsetMs = 8 * 3_600_000;

const uuidPattern = /^[\da-f]{8}-[\da-f]{4}-[\da-f]{4}-[\da-f]{4}-[\da-f]{12}$/i;
const versionPattern = /^[\w.+-]{1,40}$/;
const platformPattern = /^[\w .,()/-]{0,40}$/;
const browserPattern = /^(?:[A-Za-z]{2,8}\/\d{1,4}|other)$/;
const languagePattern = /^[A-Za-z]{2,3}(?:-[A-Za-z\d]{1,8}){0,3}$/;
// 以下三张表与上报端 anonymousData.ts 保持一致；新增事件或节点类型时两边同时改。
const clients = ["desktop", "mobile", "web", "relay", "browser"];
const eventNames = ["page.coda", "page.home", "page.workspace", "workspace.canvas", "workspace.document"];
const nodeTypes = ["textNode", "imageNode", "videoNode", "audioNode", "imageGenerationNode", "videoGenerationNode", "audioGenerationNode", "director3dNode", "canvasGroup", "other"];
const agentScopes = ["coda", "work"];
const outcomes = ["success", "failed", "cancelled", "paused", "blocked"];

const corsHeaders = { "Access-Control-Allow-Origin": "*", "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" };

class InvalidReport extends Error {}

function fail(field: string): never {
  throw new InvalidReport(field);
}

function record(value: unknown, field: string): Record<string, unknown> {
  return value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : fail(field);
}

function integer(value: unknown, max: number, field: string, min = 0): number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= min && value <= max ? value : fail(field);
}

function text(value: unknown, pattern: RegExp, field: string): string {
  return typeof value === "string" && pattern.test(value) ? value : fail(field);
}

// 运行环境字段来自浏览器，个别内核会给出不常见的写法；不合规时记为 other，不因此丢弃整次上报。
function label(value: unknown, pattern: RegExp): string {
  return typeof value === "string" && pattern.test(value) ? value : "other";
}

function oneOf(value: unknown, allowed: string[], field: string): string {
  return typeof value === "string" && allowed.includes(value) ? value : fail(field);
}

// 只接受登记过的键；缺省的键按 0 处理，不写入。
function counters(value: unknown, keys: string[], field: string): Record<string, number> {
  const source = record(value, field);
  const result: Record<string, number> = {};
  for (const [key, count] of Object.entries(source)) {
    if (!keys.includes(key)) fail(`${field}.${key}`);
    const parsed = integer(count, maxCount, `${field}.${key}`);
    if (parsed) result[key] = parsed;
  }
  return result;
}

function agentStats(value: unknown, field: string) {
  const source = record(value, field);
  const durations = record(source.durationMs, `${field}.durationMs`);
  const started = integer(source.started, maxCount, `${field}.started`);
  // 旧 v3 没有暂停与受阻这两项。仅在缺省时补零，显式传 null 等非法值仍拒绝。
  const readOutcomes = (values: Record<string, unknown>, max: number, path: string) => Object.fromEntries(outcomes.map(key => {
    const missing = values[key] === undefined && (key === "paused" || key === "blocked");
    return [key, missing ? 0 : integer(values[key], max, `${path}.${key}`)] as const;
  }));
  const finished = readOutcomes(source, maxCount, field);
  // 已结束的次数不会多于发起次数；进行中的请求只计入 started。
  if (Object.values(finished).reduce((sum, count) => sum + count, 0) > started) fail(field);
  return {
    started,
    ...finished,
    durationMs: readOutcomes(durations, maxDurationMs, `${field}.durationMs`),
  };
}

function parseReport(body: unknown, now: number) {
  const report = record(body, "body");
  integer(report.schemaVersion, 3, "schemaVersion", 3);
  const sessionStartedAt = integer(report.sessionStartedAt, now + dayMs, "sessionStartedAt", earliestSession);
  if (report.settled !== undefined && typeof report.settled !== "boolean") fail("settled");
  // 首次收到的恰好是跨日结算时，只允许回溯至北京时间昨天，绝不改写实际收件时间。
  const midnight = Math.floor((now + offsetMs) / dayMs) * dayMs - offsetMs;
  const yesterday = sessionStartedAt >= midnight - dayMs && sessionStartedAt < midnight;
  const durationSeconds = integer(report.durationSeconds, maxSeconds, "durationSeconds");
  const visibleDurationSeconds = integer(report.visibleDurationSeconds, durationSeconds, "visibleDurationSeconds");
  const app = record(report.app, "app");
  const environment = record(report.environment, "environment");
  const usage = record(report.usage, "usage");
  const agent = record(report.agent, "agent");
  if (Object.keys(agent).some(key => !agentScopes.includes(key))) fail("agent");
  let canvas: { nodeCount: number; edgeCount: number; types: Record<string, number> } | null = null;
  if (report.canvas !== undefined) {
    const source = record(report.canvas, "canvas");
    canvas = {
      nodeCount: integer(source.nodeCount, maxCount, "canvas.nodeCount"),
      edgeCount: integer(source.edgeCount, maxCount, "canvas.edgeCount"),
      types: counters(source.types, nodeTypes, "canvas.types"),
    };
  }
  return {
    anonymousId: text(report.anonymousId, uuidPattern, "anonymousId").toLowerCase(),
    sessionId: text(report.sessionId, uuidPattern, "sessionId").toLowerCase(),
    sessionStartedAt,
    settledSessionAt: report.settled ? (yesterday ? sessionStartedAt : now) : null,
    sequence: integer(report.sequence, maxCount, "sequence", 1),
    durationSeconds,
    visibleDurationSeconds,
    activeDurationSeconds: integer(report.activeDurationSeconds, visibleDurationSeconds, "activeDurationSeconds"),
    activitySamples: integer(report.activitySamples, maxCount, "activitySamples"),
    appVersion: text(app.version, versionPattern, "app.version"),
    client: oneOf(app.client, clients, "app.client"),
    platform: label(environment.platform, platformPattern),
    browser: label(environment.browser, browserPattern),
    language: label(environment.language, languagePattern),
    projectCount: integer(usage.projectCount, maxCount, "usage.projectCount"),
    projectOpen: typeof usage.projectOpen === "boolean" ? usage.projectOpen : fail("usage.projectOpen"),
    canvas,
    events: counters(report.events, eventNames, "events"),
    agent: {
      ...Object.fromEntries(agentScopes.map(scope => [scope, agentStats(agent[scope], `agent.${scope}`)])),
      ...(report.harnessAgent === undefined ? {} : { harness: agentStats(report.harnessAgent, "harnessAgent") }),
    },
  };
}

// 同一会话只在 sequence 更大且匿名 ID 一致时覆盖；重复、乱序或冒用他人会话的上报不改变已有数据。
const upsertSession = `
INSERT INTO sessions (
  sessionId, anonymousId, sessionStartedAt, firstReceivedAt, lastReceivedAt, sequence,
  durationSeconds, visibleDurationSeconds, activeDurationSeconds, activitySamples,
  appVersion, client, platform, browser, language, projectCount, projectOpen, canvas, events, agent, settledSessionAt
) VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
ON CONFLICT (sessionId) DO UPDATE SET
  lastReceivedAt = excluded.lastReceivedAt, sequence = excluded.sequence,
  settledSessionAt = coalesce(sessions.settledSessionAt, min(sessions.firstReceivedAt, excluded.settledSessionAt)),
  durationSeconds = excluded.durationSeconds, visibleDurationSeconds = excluded.visibleDurationSeconds,
  activeDurationSeconds = excluded.activeDurationSeconds, activitySamples = excluded.activitySamples,
  appVersion = excluded.appVersion, client = excluded.client, platform = excluded.platform,
  browser = excluded.browser, language = excluded.language, projectCount = excluded.projectCount,
  projectOpen = excluded.projectOpen, canvas = excluded.canvas, events = excluded.events, agent = excluded.agent
WHERE excluded.sequence > sessions.sequence AND excluded.anonymousId = sessions.anonymousId`;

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

async function handleReport(request: Request, env: Env): Promise<Response> {
  // ACT: 只用 IP 做限流键，不落库也不写日志；共享出口（校园网、运营商 NAT）按每分钟 600 次放宽。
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
  if (!(await env.SESSION_LIMIT.limit({ key: report.sessionId })).success) return respond(429, { "Retry-After": "60" });
  await env.DB.prepare(upsertSession).bind(
    report.sessionId, report.anonymousId, report.sessionStartedAt, now, report.sequence,
    report.durationSeconds, report.visibleDurationSeconds, report.activeDurationSeconds, report.activitySamples,
    report.appVersion, report.client, report.platform, report.browser, report.language,
    report.projectCount, report.projectOpen ? 1 : 0, report.canvas && JSON.stringify(report.canvas),
    JSON.stringify(report.events), JSON.stringify(report.agent), report.settledSessionAt,
  ).run();
  return respond(204);
}

export default {
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    const { pathname } = new URL(request.url);
    if (pathname === "/stats") return handleStats(request, env, ctx);
    if (pathname !== "/report") return respond(404);
    if (request.method === "OPTIONS") {
      return respond(204, { "Access-Control-Allow-Methods": "POST", "Access-Control-Allow-Headers": "Content-Type", "Access-Control-Max-Age": "86400" });
    }
    if (request.method !== "POST") return respond(405, { Allow: "POST, OPTIONS" });
    try {
      return await handleReport(request, env);
    } catch (error) {
      console.error(JSON.stringify({ message: "telemetry report failed", error: error instanceof Error ? error.message : String(error) }));
      return respond(503);
    }
  },

  // 每小时刷新 7/30/90 天统计预汇总快照；每天 UTC 19:00（北京时间凌晨 3 点）分批清理超过保留期的会话。
  async scheduled(controller: ScheduledController, env: Env): Promise<void> {
    const now = Date.now();
    let refreshed = 0;
    try {
      refreshed = await refreshStatsSnapshots(env, now);
    } catch (error) {
      console.error(JSON.stringify({ message: "telemetry snapshot refresh failed", cron: controller.cron, error: error instanceof Error ? error.message : String(error) }));
    }
    let deleted = 0;
    if (new Date(now).getUTCHours() === 19) {
      const cutoff = now - retentionDays * dayMs;
      try {
        for (let batch = 0; batch < retentionMaxBatches; batch += 1) {
          const result = await env.DB.prepare(
            "DELETE FROM sessions WHERE sessionId IN (SELECT sessionId FROM sessions WHERE lastReceivedAt < ?1 LIMIT ?2)",
          ).bind(cutoff, retentionBatchSize).run();
          deleted += result.meta.changes;
          if (result.meta.changes < retentionBatchSize) break;
        }
      } catch (error) {
        console.error(JSON.stringify({ message: "telemetry retention cleanup failed", deleted, error: error instanceof Error ? error.message : String(error) }));
      }
    }
    console.log(JSON.stringify({ message: "telemetry scheduled completed", cron: controller.cron, refreshed, deleted }));
  },
};
