// GET /stats?days=7|30|90：管理后台「使用统计」页的汇总数据，只返回聚合后的数字，不返回会话或匿名 ID。
// 只认 Authorization: Bearer <STATS_SECRET>，由管理后台服务端转发管理员请求时携带；浏览器不直接访问。
// 日期按北京时间切日。新客户端每日换会话，结算补报排除在线，后台心跳只计入在线。
// 汇总数据由每小时定时任务预计算并写入 D1 statsSnapshots，请求侧优先命中本机房缓存或 D1 读副本快照，仅在缺失或过期时回源重算。

import type { D1PreparedStatement, D1QueryExecutor, Env, ExecutionContext } from "./bindings";

const dayMs = 86_400_000;
const offsetMs = 8 * 3_600_000;
const liveWindowMs = 120_000;
const liveCacheSeconds = 30;
const summaryCacheSeconds = 300;
// 汇总口径变化时同时让机房缓存与 D1 旧快照失效，独立于上报协议版本。
const summaryVersion = 2;
const snapshotMaxAgeMs = 65 * 60_000;
const allowedDays = [7, 30, 90] as const;
const distributionFields = ["client", "appVersion", "platform", "language"] as const;
const distributionLimit = 10;

type Row = Record<string, unknown>;
type SnapshotRow = { day: number; generatedAt: number; payload: string };
type Outcomes = { success: number; failed: number; cancelled: number; paused: number; blocked: number };
type AgentTotals = Outcomes & { started: number; durationMs: Outcomes };

const dayOf = (column: string) => `((${column} + ${offsetMs}) / ${dayMs})`;
const dateOf = (day: number) => new Date(day * dayMs).toISOString().slice(0, 10);
const num = (value: unknown) => (typeof value === "number" && Number.isFinite(value) ? value : 0);
const readExecutor = (env: Env): D1QueryExecutor =>
  typeof env.DB.withSession === "function" ? env.DB.withSession("first-unconstrained") : env.DB;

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

const agentColumns = ["coda", "work", "harness"].flatMap(scope =>
  ["started", "success", "failed", "cancelled", "paused", "blocked"].map(key => `sum(json_extract(agent, '$.${scope}.${key}')) AS ${scope}_${key}`)
    .concat(["success", "failed", "cancelled", "paused", "blocked"].map(key => `sum(json_extract(agent, '$.${scope}.durationMs.${key}')) AS ${scope}_ms_${key}`)),
).join(", ");

function agentTotals(row: Row | undefined, scope: "coda" | "work" | "harness"): AgentTotals {
  const read = (key: string) => num(row?.[`${scope}_${key}`]);
  return {
    started: read("started"), success: read("success"), failed: read("failed"), cancelled: read("cancelled"), paused: read("paused"), blocked: read("blocked"),
    durationMs: { success: read("ms_success"), failed: read("ms_failed"), cancelled: read("ms_cancelled"), paused: read("ms_paused"), blocked: read("ms_blocked") },
  };
}

const liveQuery = "SELECT count(DISTINCT anonymousId) AS users, count(*) AS sessions FROM sessions WHERE lastReceivedAt >= ?1 AND settledSessionAt IS NULL";
const snapshotQuery = "SELECT day, generatedAt, payload FROM statsSnapshots WHERE days = ?1";
const upsertSnapshotQuery = `
INSERT INTO statsSnapshots (days, day, generatedAt, payload) VALUES (?1, ?2, ?3, ?4)
ON CONFLICT (days) DO UPDATE SET day = excluded.day, generatedAt = excluded.generatedAt, payload = excluded.payload
WHERE excluded.generatedAt >= statsSnapshots.generatedAt`;

// 跨日结算和首包延迟按收集端校正后的日期归属。首个活跃日即为新用户日。
const activityTime = "coalesce(settledSessionAt, firstReceivedAt)";
const activeSession = `(activitySamples > 0 OR json_extract(agent, '$.coda.started') > 0
  OR json_extract(agent, '$.work.started') > 0 OR json_extract(agent, '$.harness.started') > 0)`;
const cohortQuery = `
WITH perUser AS (
  SELECT
    min(${dayOf(activityTime)}) AS f,
    ',' || group_concat(DISTINCT ${dayOf(activityTime)}) || ',' AS days
  FROM sessions WHERE ${activeSession}
  GROUP BY anonymousId
)
SELECT f AS day, count(*) AS newUsers,
  sum(instr(days, ',' || (f + 1) || ',') > 0) AS retained1,
  sum(instr(days, ',' || (f + 7) || ',') > 0) AS retained7
FROM perUser WHERE f >= ?1 GROUP BY f`;

// 画布按每个匿名 ID 最近一次上报的快照计，同一块画布不会因多次打开被重复计数。
const latestCanvas = `
WITH latest AS (
  SELECT canvas, row_number() OVER (PARTITION BY anonymousId ORDER BY ${dayOf(activityTime)} DESC, lastReceivedAt DESC) AS rn
  FROM sessions WHERE ${activityTime} >= ?1 AND ${activeSession} AND canvas IS NOT NULL
)`;

function liveStats(row: Row | undefined) {
  return { users: num(row?.users), sessions: num(row?.sessions), windowSeconds: liveWindowMs / 1000 };
}

function putCache(ctx: ExecutionContext, key: Request, body: string, maxAge: number) {
  ctx.waitUntil(caches.default.put(key, new Response(body, {
    headers: { "Content-Type": "application/json", "Cache-Control": `public, max-age=${maxAge}` },
  })));
}

async function computeStats(db: D1QueryExecutor, days: number, now: number, today: number) {
  const firstDay = today - days + 1;
  const since = firstDay * dayMs - offsetMs;
  const statement = (query: string, ...values: unknown[]): D1PreparedStatement => db.prepare(query).bind(...values);
  const results = await db.batch([
    statement(liveQuery, now - liveWindowMs),
    statement(`SELECT ${dayOf(activityTime)} AS day, count(DISTINCT anonymousId) AS users, count(*) AS sessions,
      sum(activeDurationSeconds) AS activeSeconds, ${agentColumns}
      FROM sessions WHERE ${activityTime} >= ?1 AND ${activeSession} GROUP BY day`, since),
    statement(cohortQuery, firstDay - 7),
    ...distributionFields.map(field => statement(`SELECT ${field} AS key, count(DISTINCT anonymousId) AS users, count(*) AS sessions
      FROM sessions WHERE ${activityTime} >= ?1 AND ${activeSession} GROUP BY ${field} ORDER BY users DESC, sessions DESC LIMIT ${distributionLimit}`, since)),
    statement(`SELECT e.key AS key, sum(e.value) AS total, count(DISTINCT s.anonymousId) AS users
      FROM sessions s, json_each(s.events) e WHERE ${activityTime} >= ?1 AND ${activeSession} AND e.value > 0 GROUP BY e.key`, since),
    statement(`SELECT count(DISTINCT anonymousId) AS users,
      count(DISTINCT CASE WHEN json_extract(events, '$."page.coda"') > 0 OR json_extract(agent, '$.coda.started') > 0 THEN anonymousId END) AS codaUsers,
      count(DISTINCT CASE WHEN json_extract(events, '$."page.home"') > 0 OR json_extract(events, '$."page.workspace"') > 0
        OR json_extract(agent, '$.work.started') > 0 THEN anonymousId END) AS workUsers,
      count(DISTINCT CASE WHEN json_extract(agent, '$.harness.started') > 0 THEN anonymousId END) AS harnessUsers,
      ${agentColumns} FROM sessions WHERE ${activityTime} >= ?1 AND ${activeSession}`, since),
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
    const harness = agentTotals(row, "harness");
    return {
      date: dateOf(day),
      users: num(row?.users), sessions: num(row?.sessions), activeSeconds: num(row?.activeSeconds),
      newUsers: num(cohort?.newUsers),
      // 次日留存只在次日已完整过去时给出，否则为 null。
      retainedNextDay: day + 1 < today ? num(cohort?.retained1) : null,
      agentStarted: { coda: coda.started, work: work.started, harness: harness.started },
      agentSuccess: { coda: coda.success, work: work.success, harness: harness.success },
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
    live: liveStats(live![0]),
    summary: {
      summaryVersion,
      timeZone: "Asia/Shanghai",
      days,
      today: dateOf(today),
      series,
      retention: { nextDay: retention(1, "retained1"), day7: retention(7, "retained7") },
      distributions: Object.fromEntries(distributionFields.map((field, index) => [
        field,
        distributions[index]!.map(row => ({ key: String(row.key ?? ""), users: num(row.users), sessions: num(row.sessions) })),
      ])),
      features: {
        users: num(featureRow?.users), codaUsers: num(featureRow?.codaUsers), workUsers: num(featureRow?.workUsers), harnessUsers: num(featureRow?.harnessUsers),
        events: events!.map(row => ({ key: String(row.key), total: num(row.total), users: num(row.users) })),
      },
      canvas: {
        canvases: num(canvasRow?.canvases), avgNodes: num(canvasRow?.avgNodes), avgEdges: num(canvasRow?.avgEdges),
        nodeTypes: nodeTypes!.map(row => ({ key: String(row.key), nodes: num(row.nodes), canvases: num(row.canvases) })),
      },
      agent: { coda: agentTotals(featureRow, "coda"), work: agentTotals(featureRow, "work"), harness: agentTotals(featureRow, "harness") },
    },
  };
}

async function saveSnapshot(env: Env, days: number, today: number, now: number, summaryJson: string): Promise<void> {
  try {
    await env.DB.prepare(upsertSnapshotQuery).bind(days, today, now, summaryJson).run();
  } catch (error) {
    console.error(JSON.stringify({ message: "telemetry snapshot save failed", days, error: error instanceof Error ? error.message : String(error) }));
  }
}

export async function refreshStatsSnapshots(env: Env, now = Date.now()): Promise<number> {
  const today = Math.floor((now + offsetMs) / dayMs);
  const readDb = readExecutor(env);
  const statements: D1PreparedStatement[] = [];
  for (const days of allowedDays) {
    const { summary } = await computeStats(readDb, days, now, today);
    statements.push(env.DB.prepare(upsertSnapshotQuery).bind(days, today, now, JSON.stringify(summary)));
  }
  await env.DB.batch(statements);
  return allowedDays.length;
}

export async function handleStats(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  if (request.method !== "GET") return json(405, undefined, { Allow: "GET" });
  if (!env.STATS_SECRET || env.STATS_SECRET.length < 32) return json(503, { message: "统计接口未配置" });
  const token = /^Bearer ([\w.~+/=-]{32,256})$/.exec(request.headers.get("authorization") ?? "")?.[1];
  if (!token || !(await secretMatches(token, env.STATS_SECRET))) return json(401, { message: "unauthorized" });
  const days = Number(new URL(request.url).searchParams.get("days") ?? 30);
  if (!(allowedDays as readonly number[]).includes(days)) return json(400, { message: "days 只能是 7、30 或 90" });

  const now = Date.now();
  const today = Math.floor((now + offsetMs) / dayMs);
  // 缓存键不含密钥且按北京时间自然日切分（零点自动换新）；完整响应缓存 30 秒，历史聚合部分缓存 5 分钟。
  // 跨机房缓存未命中时优先复用 D1 读副本里的每小时预汇总快照，仅查一次覆盖索引实时在线。
  const cacheParams = `days=${days}&day=${today}&v=${summaryVersion}`;
  const responseKey = new Request(`https://telemetry.internal/stats?${cacheParams}`);
  const cached = await caches.default.match(responseKey);
  if (cached) return json(200, await cached.text());
  const summaryKey = new Request(`https://telemetry.internal/stats/summary?${cacheParams}`);
  const readDb = readExecutor(env);
  try {
    const cachedSummary = await caches.default.match(summaryKey);
    if (cachedSummary) {
      const [summaryText, liveResult] = await Promise.all([
        cachedSummary.text(),
        readDb.prepare(liveQuery).bind(now - liveWindowMs).all(),
      ]);
      const summary = JSON.parse(summaryText) as Record<string, unknown>;
      const body = JSON.stringify({ generatedAt: now, ...summary, live: liveStats(liveResult.results[0]) });
      putCache(ctx, responseKey, body, liveCacheSeconds);
      return json(200, body);
    }
    const [liveBatch, snapshotBatch] = await readDb.batch([
      readDb.prepare(liveQuery).bind(now - liveWindowMs),
      readDb.prepare(snapshotQuery).bind(days),
    ]);
    const snapshot = snapshotBatch?.results[0] as SnapshotRow | undefined;
    if (snapshot && snapshot.day === today && now - snapshot.generatedAt < snapshotMaxAgeMs) {
      try {
        const summary = JSON.parse(snapshot.payload) as Record<string, unknown>;
        if (summary.summaryVersion === summaryVersion) {
          const body = JSON.stringify({ generatedAt: now, ...summary, live: liveStats(liveBatch?.results[0]) });
          putCache(ctx, summaryKey, snapshot.payload, summaryCacheSeconds);
          putCache(ctx, responseKey, body, liveCacheSeconds);
          return json(200, body);
        }
      } catch {
        // 快照损坏时回退现场重算并覆盖写回。
      }
    }
    const { live, summary } = await computeStats(readDb, days, now, today);
    const summaryJson = JSON.stringify(summary);
    const body = JSON.stringify({ generatedAt: now, ...summary, live });
    ctx.waitUntil(saveSnapshot(env, days, today, now, summaryJson));
    putCache(ctx, summaryKey, summaryJson, summaryCacheSeconds);
    putCache(ctx, responseKey, body, liveCacheSeconds);
    return json(200, body);
  } catch (error) {
    console.error(JSON.stringify({ message: "telemetry stats failed", days, error: error instanceof Error ? error.message : String(error) }));
    return json(503, { message: "统计查询失败" });
  }
}
