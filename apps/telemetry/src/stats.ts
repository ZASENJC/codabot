// GET /stats?days=7|30|90：SSO 管理后台「使用统计」页的汇总数据，只返回聚合后的数字，不返回会话或匿名 ID。
// 只认 Authorization: Bearer <STATS_SECRET>，由 SSO 服务端转发管理员请求时携带；浏览器不直接访问。
// 日期一律按北京时间（UTC+8）切日。一个会话按最后一次上报所在的那天计入活跃，跨零点的会话只算一天。
// ACT: 每次请求直接在原始表上聚合，结果缓存 30 秒；会话量到百万行级别时改为每天定时预汇总，这里只读汇总表。

import type { D1PreparedStatement, Env, ExecutionContext } from "./bindings";

const dayMs = 86_400_000;
const offsetMs = 8 * 3_600_000;
const liveWindowMs = 120_000;
const cacheSeconds = 30;
const allowedDays = [7, 30, 90];
const distributionFields = ["client", "appVersion", "platform", "language"] as const;
const distributionLimit = 10;

type Row = Record<string, unknown>;
type AgentTotals = { started: number; success: number; failed: number; cancelled: number; durationMs: { success: number; failed: number; cancelled: number } };

const dayOf = (column: string) => `((${column} + ${offsetMs}) / ${dayMs})`;
const dateOf = (day: number) => new Date(day * dayMs).toISOString().slice(0, 10);
const num = (value: unknown) => (typeof value === "number" && Number.isFinite(value) ? value : 0);

const jsonHeaders = { "Content-Type": "application/json; charset=utf-8", "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" };

function json(status: number, body?: unknown, extra: Record<string, string> = {}): Response {
  return new Response(body === undefined ? null : typeof body === "string" ? body : JSON.stringify(body), { status, headers: { ...jsonHeaders, ...extra } });
}

// 先各自取 SHA-256 再逐字节比较，比较耗时与密钥内容无关。
async function secretMatches(given: string, expected: string): Promise<boolean> {
  const encoder = new TextEncoder();
  const [a, b] = await Promise.all([given, expected].map(value => crypto.subtle.digest("SHA-256", encoder.encode(value))));
  const left = new Uint8Array(a!);
  const right = new Uint8Array(b!);
  let diff = 0;
  for (let i = 0; i < left.length; i++) diff |= left[i]! ^ right[i]!;
  return diff === 0;
}

const agentColumns = ["coda", "work"].flatMap(scope =>
  ["started", "success", "failed", "cancelled"].map(key => `sum(json_extract(agent, '$.${scope}.${key}')) AS ${scope}_${key}`)
    .concat(["success", "failed", "cancelled"].map(key => `sum(json_extract(agent, '$.${scope}.durationMs.${key}')) AS ${scope}_ms_${key}`)),
).join(", ");

function agentTotals(row: Row | undefined, scope: "coda" | "work"): AgentTotals {
  const read = (key: string) => num(row?.[`${scope}_${key}`]);
  return {
    started: read("started"), success: read("success"), failed: read("failed"), cancelled: read("cancelled"),
    durationMs: { success: read("ms_success"), failed: read("ms_failed"), cancelled: read("ms_cancelled") },
  };
}

// 每个匿名 ID 的活跃日取各会话首次与最后一次上报所在日；首个活跃日即为新用户日，次日、第 7 天再出现记为留存。
// ACT: 首日要看全部历史才能判断，这条查询扫全表；数据量变大时与日活一起改为预汇总。
const cohortQuery = `
WITH act AS (
  SELECT anonymousId, ${dayOf("firstReceivedAt")} AS d FROM sessions
  UNION SELECT anonymousId, ${dayOf("lastReceivedAt")} FROM sessions
), first AS (SELECT anonymousId, min(d) AS f FROM act GROUP BY anonymousId)
SELECT f AS day, count(*) AS newUsers,
  sum(EXISTS (SELECT 1 FROM act a WHERE a.anonymousId = first.anonymousId AND a.d = first.f + 1)) AS retained1,
  sum(EXISTS (SELECT 1 FROM act a WHERE a.anonymousId = first.anonymousId AND a.d = first.f + 7)) AS retained7
FROM first WHERE f >= ?1 GROUP BY f`;

// 画布按每个匿名 ID 最近一次上报的快照计，同一块画布不会因多次打开被重复计数。
const latestCanvas = `
WITH latest AS (
  SELECT canvas, row_number() OVER (PARTITION BY anonymousId ORDER BY lastReceivedAt DESC) AS rn
  FROM sessions WHERE lastReceivedAt >= ?1 AND canvas IS NOT NULL
)`;

async function computeStats(env: Env, days: number) {
  const now = Date.now();
  const today = Math.floor((now + offsetMs) / dayMs);
  const firstDay = today - days + 1;
  const since = firstDay * dayMs - offsetMs;
  const statement = (query: string, ...values: unknown[]): D1PreparedStatement => env.DB.prepare(query).bind(...values);
  const results = await env.DB.batch([
    statement("SELECT count(DISTINCT anonymousId) AS users, count(*) AS sessions FROM sessions WHERE lastReceivedAt >= ?1", now - liveWindowMs),
    statement(`SELECT ${dayOf("lastReceivedAt")} AS day, count(DISTINCT anonymousId) AS users, count(*) AS sessions,
      sum(activeDurationSeconds) AS activeSeconds, ${agentColumns}
      FROM sessions WHERE lastReceivedAt >= ?1 GROUP BY day`, since),
    statement(cohortQuery, firstDay - 7),
    ...distributionFields.map(field => statement(`SELECT ${field} AS key, count(DISTINCT anonymousId) AS users, count(*) AS sessions
      FROM sessions WHERE lastReceivedAt >= ?1 GROUP BY ${field} ORDER BY users DESC, sessions DESC LIMIT ${distributionLimit}`, since)),
    statement(`SELECT e.key AS key, sum(e.value) AS total, count(DISTINCT s.anonymousId) AS users
      FROM sessions s, json_each(s.events) e WHERE s.lastReceivedAt >= ?1 AND e.value > 0 GROUP BY e.key`, since),
    statement(`SELECT count(DISTINCT anonymousId) AS users,
      count(DISTINCT CASE WHEN json_extract(events, '$."page.coda"') > 0 OR json_extract(agent, '$.coda.started') > 0 THEN anonymousId END) AS codaUsers,
      count(DISTINCT CASE WHEN json_extract(events, '$."page.home"') > 0 OR json_extract(events, '$."page.workspace"') > 0
        OR json_extract(agent, '$.work.started') > 0 THEN anonymousId END) AS workUsers,
      ${agentColumns} FROM sessions WHERE lastReceivedAt >= ?1`, since),
    statement(`${latestCanvas} SELECT count(*) AS canvases, avg(json_extract(canvas, '$.nodeCount')) AS avgNodes,
      avg(json_extract(canvas, '$.edgeCount')) AS avgEdges FROM latest WHERE rn = 1`, since),
    statement(`${latestCanvas} SELECT t.key AS key, sum(t.value) AS nodes, count(*) AS canvases
      FROM latest, json_each(latest.canvas, '$.types') t WHERE rn = 1 AND t.value > 0 GROUP BY t.key ORDER BY nodes DESC`, since),
  ]);
  const [live, daily, cohorts, ...rest] = results.map(result => result.results);
  const distributions = rest.slice(0, distributionFields.length);
  const [events, features, canvas, nodeTypes] = rest.slice(distributionFields.length);

  const dailyByDay = new Map(daily!.map(row => [num(row.day), row]));
  const cohortByDay = new Map(cohorts!.map(row => [num(row.day), row]));
  const series = Array.from({ length: days }, (_, index) => {
    const day = firstDay + index;
    const row = dailyByDay.get(day);
    const cohort = cohortByDay.get(day);
    const coda = agentTotals(row, "coda");
    const work = agentTotals(row, "work");
    return {
      date: dateOf(day),
      users: num(row?.users), sessions: num(row?.sessions), activeSeconds: num(row?.activeSeconds),
      newUsers: num(cohort?.newUsers),
      // 次日留存只在次日已完整过去时给出，否则为 null。
      retainedNextDay: day + 1 < today ? num(cohort?.retained1) : null,
      agentStarted: { coda: coda.started, work: work.started },
      agentSuccess: { coda: coda.success, work: work.success },
    };
  });

  // 留存汇总只取已完整过去的日子；第 7 天留存往前多看 7 天，保证窗口较短时也有样本。
  const retention = (offset: number, key: "retained1" | "retained7") => {
    let cohort = 0;
    let retained = 0;
    for (const [day, row] of cohortByDay) {
      if (day < firstDay - (offset === 7 ? 7 : 0) || day + offset >= today) continue;
      cohort += num(row.newUsers);
      retained += num(row[key]);
    }
    return { cohort, retained };
  };

  const featureRow = features![0];
  const canvasRow = canvas![0];
  return {
    generatedAt: now,
    timeZone: "Asia/Shanghai",
    days,
    today: dateOf(today),
    live: { users: num(live![0]?.users), sessions: num(live![0]?.sessions), windowSeconds: liveWindowMs / 1000 },
    series,
    retention: { nextDay: retention(1, "retained1"), day7: retention(7, "retained7") },
    distributions: Object.fromEntries(distributionFields.map((field, index) => [
      field,
      distributions[index]!.map(row => ({ key: String(row.key ?? ""), users: num(row.users), sessions: num(row.sessions) })),
    ])),
    features: {
      users: num(featureRow?.users), codaUsers: num(featureRow?.codaUsers), workUsers: num(featureRow?.workUsers),
      events: events!.map(row => ({ key: String(row.key), total: num(row.total), users: num(row.users) })),
    },
    canvas: {
      canvases: num(canvasRow?.canvases), avgNodes: num(canvasRow?.avgNodes), avgEdges: num(canvasRow?.avgEdges),
      nodeTypes: nodeTypes!.map(row => ({ key: String(row.key), nodes: num(row.nodes), canvases: num(row.canvases) })),
    },
    agent: { coda: agentTotals(featureRow, "coda"), work: agentTotals(featureRow, "work") },
  };
}

export async function handleStats(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  if (request.method !== "GET") return json(405, undefined, { Allow: "GET" });
  if (!env.STATS_SECRET || env.STATS_SECRET.length < 32) return json(503, { message: "统计接口未配置" });
  const token = /^Bearer ([\w.~+/=-]{32,256})$/.exec(request.headers.get("authorization") ?? "")?.[1];
  if (!token || !(await secretMatches(token, env.STATS_SECRET))) return json(401, { message: "unauthorized" });
  const days = Number(new URL(request.url).searchParams.get("days") ?? 30);
  if (!allowedDays.includes(days)) return json(400, { message: "days 只能是 7、30 或 90" });

  // 缓存键不含密钥；缓存只在本机房生效，多个管理员同时轮询时只查一次 D1。
  const cacheKey = new Request(`https://telemetry.internal/stats?days=${days}`);
  const cached = await caches.default.match(cacheKey);
  if (cached) return json(200, await cached.text());
  try {
    const body = JSON.stringify(await computeStats(env, days));
    ctx.waitUntil(caches.default.put(cacheKey, new Response(body, { headers: { "Content-Type": "application/json", "Cache-Control": `max-age=${cacheSeconds}` } })));
    return json(200, body);
  } catch (error) {
    console.error("telemetry stats failed", error);
    return json(503, { message: "统计查询失败" });
  }
}
