# Coda News 云端聚合服务

`https://news.codabot.app` 是 **Coda News** 的独立 Cloudflare Worker（`@coda/news-worker`，零 `@coda/*` 运行时依赖），基于 APAC 主库 D1（开启全局 Read Replication + `withSession("first-unconstrained")` 读副本会话）、Cloudflare Workflows（`NewsIngestWorkflow`）、Cache API、Rate Limits 与 Cron Triggers 提供公开只读科技/AI 早晚报与快讯聚合接口，以及受管理员令牌保护的 X 精选入库与早晚报手动触发接口。架构与安全边界见 [`docs/newsDesign.md`](../../docs/newsDesign.md)。

```sh
bun run dev        # 应用本地 D1 迁移后在本地开发端口 5194 启动（本地数据在 .wrangler/，本地密钥写在 .dev.vars，均不提交）
bun run migrate    # 将 migrations/ 应用到线上 D1
bun run deploy     # 先应用线上迁移，再部署 Worker 与 news.codabot.app
bun run typecheck  # 类型检查（需先在仓库根目录执行 bun install）
```

公开仓库中 `wrangler.jsonc` 的 D1 `database_id` 为全零占位；生产部署前需先在 APAC 区域创建 D1 数据库 `coda-news-apac`（开启 Read Replication `auto`）并替换为实际 ID（不入库）。遵循全仓规范，本目录不新增任何测试文件、测试模块或 `test` 脚本。

## 接口

### 公开只读接口（`/v1/*`）

与客户端 `crates/codaNews` 的 `cloudSync.rs` 直接对齐（平铺 JSON，无外层 `{ code, data, message }` 包装；所有时间戳为 Unix 毫秒整数），支持 `GET` / `HEAD` / `OPTIONS`、边缘缓存（`caches.default` + `cacheVersion` 版本键失效）、`ETag` / `If-None-Match`（`304 Not Modified`）与 IP 限流（`IP_LIMIT`，120 次/分钟）：

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/v1/health` | 健康检查，返回 `{ ok, version, time, seeded, latestEditionId? }`（`Cache-Control: no-store`） |
| `GET` | `/v1/channels` | 返回 6 个官方频道（`ai_frontier`、`dev_oss`、`cn_tech`、`global_buzz`、`x_radar`、`fun_toys`）与公开信源目录 |
| `GET` | `/v1/edition/latest` | 返回最新一期早晚报（可选 `?slot=am\|pm`）与历史期次摘要 |
| `GET` | `/v1/edition/:id` | 按期次 ID 返回早晚报详情（不存在返回 `404`） |
| `GET` | `/v1/feed` | 返回实时快讯流（支持 `channel`、`cursor`、`limit`（1–100）、`since` 过滤与分页） |

### 管理员写入接口（`/admin/*`）

默认关闭（未配置或长度不足 32 字符的 `ADMIN_TOKEN` 直接返回 `503`），通过 `ADMIN_LIMIT` 限流（20 次/分钟）、SHA-256 常量时间 Bearer 校验（失败返回 `401`）、流式请求体上限与 `Cache-Control: no-store` 保护：

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `POST` | `/admin/x/ingest` | 合规 X 精选条目录入（仅允许无凭据 `https://` 链接，最多 50 条/次，写入 `curated_x_items` 与 `items` 的 `x_radar` 频道） |
| `POST` | `/admin/edition/trigger` | 手动触发早晚报编排（支持 `{ slot?: "am"\|"pm", crawl?: boolean, force?: boolean }`）；未到定稿时间（早报 10:15、晚报 18:15）只预热不冻结，到点仍会重新编排，返回值 `frozen` 标明是否已定稿 |

## 定时任务、限额熔断与离线回退

- **Cron Triggers + Cloudflare Workflows（`wrangler.jsonc`）**：
  - `*/30 * * * *`：触发 `coda-news-ingest`（`NewsIngestWorkflow`）持久化工作流，拆分为可独立指数退避重试的步骤：并发抓取到期公开源（每轮最多 24 源、4 路并发、单次瞬断自动重试、预算 120 子请求，支持 RSS 2.0、Atom 1.0、JSON Feed 1.1 及公开 API；携带礼貌 `User-Agent`、`ETag` / `If-Modified-Since` 与指数退避/`Retry-After`）→ URL 规范化去重与主题聚类评分 → 快模型预处理（单批上限 `20`，失败自动退回当日配额并回退规则提炼）→ 冻结到期早晚报与每日留存清理；工作流不可用时平滑回退到直跑。
  - `15 2 * * *` 与 `15 10 * * *`：分别冻结北京时间 10:15 早报与 18:15 晚报快照（按 `headline` / `modelsTools` / `funToys` / `communityBuzz` 四栏编排 8–12 条内容）。
  - Worker 配置显式启用 Observability（Logs + Traces）、`limits.cpu_ms: 30000` 并关闭 `workers_dev` 与 `preview_urls`。
- **环境变量与密钥**：
  - 非敏感变量（`wrangler.jsonc` `vars`）：`NEWS_LLM_DAILY_CAP`（默认 `40`）、`NEWS_LLM_BATCH_LIMIT`（默认 `20`）、`NEWS_USER_AGENT`。
  - 机密绑定（通过 `wrangler secret put` 或本地 `.dev.vars` 注入）：`ADMIN_TOKEN`（管理员令牌，至少 32 字符）、可选 `LLM_API_KEY` / `LLM_BASE_URL` / `LLM_MODEL`（OpenAI 兼容接口）。
- **每日上限熔断与确定性回退**：
  - 每次远端快模型调用前在 D1 `daily_llm_usage` 原子预占当日（UTC+8）额度；达到 `NEWS_LLM_DAILY_CAP` 后自动熔断，剩余条目转入 `fallbackPreprocess()` 确定性规则提炼。
  - 首次运行时 `ensureSeeded()` 只写入 6 频道初始信源；示例条目与首期早报是编造的演示内容，仅在本地开发（`bun run dev` 带 `--var NEWS_DEV_SEED:1`）时写入，线上部署不设该变量、绝不写入，确保本地开发开箱可用。

## 表结构变更

表结构迁移位于 `migrations/`（`m001Init.sql` 使用 `STRICT` 表：`sources`、`clusters`、`items`、`editions`、`curated_x_items`、`daily_llm_usage`、`meta`）。新增变更时添加 `m<序号><说明>.sql`，不修改已应用的迁移文件。`m002DailyBriefSources.sql` 补入每日 AI 简报信源橘鸦 AI 早报与 TLDR AI（`INSERT OR IGNORE`，不改已有信源的启停）；标题只有日期的日报入库时改为「来源 月-日｜摘要第一条」。
