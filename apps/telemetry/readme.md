# 匿名使用统计收集

`https://telemetry.codabot.app` 是专用于收集匿名使用统计的 Cloudflare Worker，数据存在 D1 数据库 `coda-telemetry`。上报端是 `apps/desktop/web/src/lib/anonymousData.ts`（桌面、Android、设备互联与线上 Web 共用），用户在「设置 → 隐私」里关闭后不再上报。

```sh
bun run dev        # 应用本地 D1 迁移后在 http://127.0.0.1:5192 运行（本地数据在 .wrangler/，本地密钥写在 .dev.vars，都不提交）
bun run migrate    # 只把 migrations/ 应用到线上 D1
bun run deploy     # 先应用线上迁移，再部署 Worker 与 telemetry.codabot.app
bun run typecheck  # 需要先在仓库根目录 bun install
```

公开仓库中 `wrangler.jsonc` 的 D1 `database_id` 为全零占位，线上部署前先 `bunx wrangler@4 d1 create coda-telemetry` 并替换为实际 ID。

## 接口

### `POST /report`（客户端上报）

请求体是 JSON 文本，以 `text/plain` 发送（CORS 简单请求，没有预检，页面关闭时的 keepalive 请求也能送出），上限 16 KB。

| 状态码 | 含义 |
| --- | --- |
| 204 | 已接收；重复、乱序或过期的上报也返回 204，但不改变已有数据 |
| 400 | JSON 无法解析，或字段不符合 `schemaVersion: 3` 的结构 |
| 413 | 请求体超过 16 KB |
| 429 | 同一会话每分钟超过 20 次，或同一出口 IP 每分钟超过 600 次 |
| 503 | D1 写入失败（详情只写入 Worker 日志） |

字段结构以 `src/worker.ts` 的 `parseReport()` 为准，客户端在 `anonymousData.ts` 的 `report()` 里构造。事件名、节点类型和客户端类型两边各有一份登记表，新增时两边同时改：上报端登记了而收集端没有的事件或节点类型会让整次上报被拒绝（上报端没登记的节点类型本来就归为 `other`）。运行环境字段（系统、浏览器、语言）不合规时记为 `other`，不拒绝。

### `GET /stats?days=7|30|90`（管理后台汇总）

只给管理后台「使用统计」页用：管理端服务端带 `Authorization: Bearer <STATS_SECRET>` 来取。实现在 `src/stats.ts`，只返回聚合数字（实时在线、每日序列、留存、分布、功能、画布、Agent），不含会话或匿名 ID；完整结果按 `days` 与北京时间自然日在本机房缓存 30 秒，历史聚合部分缓存 5 分钟；跨机房缓存未命中时优先经 D1 读副本会话（`withSession("first-unconstrained")`）复用 `statsSnapshots` 表里的每小时预汇总快照并仅查覆盖索引实时在线，快照缺失或过期时回源重算并异步回写。

- 密钥：`bunx wrangler@4 secret put STATS_SECRET` 写入，至少 32 位，与管理后台调用方配置的共享密钥相同；换密钥时两边一起换。未配置返回 503，密钥不对返回 401，`days` 不合法返回 400。
- 口径：按北京时间切日，会话计入最后一次上报那天；“当前在线”是最近 2 分钟有上报的匿名 ID 数；匿名 ID 首个活跃日为新用户日，次日或第 7 天再出现计为留存（只统计已完整过去的日子）；画布与节点类型取每个匿名 ID 最近一次带画布的上报。
- 索引与预汇总：`m002IndexesAndSnapshots.sql` 移除未使用的 `sessionsFirstReceivedAt` 索引，将 `sessionsAnonymousId (anonymousId, firstReceivedAt, lastReceivedAt)` 与 `sessionsLastReceivedAt (lastReceivedAt, anonymousId)` 升级为覆盖索引、新增带画布部分索引 `sessionsCanvasLastReceived`，并由每小时定时任务（`0 * * * *`）刷新 7/30/90 天 `statsSnapshots` 预汇总快照。

## 去重与存储

客户端在一个会话内每次都发**累计值**并递增 `sequence`。`sessions` 表每个 `sessionId` 一行，只有 `sequence` 更大且 `anonymousId` 一致的上报才会覆盖，所以按会话直接求和就是准确总数，不需要取差值。

- 不保存 IP、User-Agent 原文、Referer 或任何请求头；IP 只在限流时使用。
- 时间字段都是毫秒时间戳：`sessionStartedAt` 来自客户端时钟，`firstReceivedAt`、`lastReceivedAt` 是服务端接收时间，统计按服务端时间。
- `canvas`、`events`、`agent` 是 JSON 文本，用 `json_extract` 查询。
- 每小时（`0 * * * *`）刷新 `statsSnapshots` 预汇总快照，并在每天 UTC 19:00 分批删除最后一次上报超过 365 天的会话。
- Worker 配置显式启用 Observability（Logs + Traces）、`limits.cpu_ms: 30000` 并关闭 `workers_dev` 与 `preview_urls`。

改表结构时在 `migrations/` 新增 `m<序号><说明>.sql`，不修改已应用的迁移。

## 查询示例

在本目录执行 `bunx wrangler@4 d1 execute coda-telemetry --remote --command "<SQL>"`：

```sql
-- 最近 30 天每日活跃用户、会话数与人均活跃分钟（按北京时间）
SELECT date(lastReceivedAt / 1000, 'unixepoch', '+8 hours') AS day,
       count(DISTINCT anonymousId) AS users, count(*) AS sessions,
       round(sum(activeDurationSeconds) / 60.0 / count(DISTINCT anonymousId), 1) AS activeMinutesPerUser
FROM sessions WHERE lastReceivedAt > (strftime('%s', 'now') - 30 * 86400) * 1000
GROUP BY day ORDER BY day;

-- 客户端与版本分布
SELECT client, appVersion, count(DISTINCT anonymousId) AS users FROM sessions GROUP BY client, appVersion ORDER BY users DESC;

-- Coda 与 Work 的 Agent 成功率
SELECT sum(json_extract(agent, '$.coda.started')) AS codaStarted, sum(json_extract(agent, '$.coda.success')) AS codaSuccess,
       sum(json_extract(agent, '$.work.started')) AS workStarted, sum(json_extract(agent, '$.work.success')) AS workSuccess
FROM sessions;
```
