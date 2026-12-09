# Coda News 云端聚合服务

`https://news.codabot.app` 是 **Coda News** 的独立 Cloudflare Worker（`@coda/news-worker`，零 `@coda/*` 运行时依赖），基于 D1、Cache API、Rate Limits 与 Cron Triggers 提供公开只读科技/AI 早晚报与快讯聚合接口，以及受管理员令牌保护的 X 精选入库与早晚报手动触发接口。架构与安全边界见 [`docs/newsDesign.md`](../../docs/newsDesign.md)。

```sh
bun run dev        # 应用本地 D1 迁移后在本地开发端口 5194 启动（本地数据在 .wrangler/，本地密钥写在 .dev.vars，均不提交）
bun run migrate    # 将 migrations/ 应用到线上 D1
bun run deploy     # 先应用线上迁移，再部署 Worker 与 news.codabot.app
bun run typecheck  # 类型检查（需先在仓库根目录执行 bun install）
```

公开仓库中 `wrangler.jsonc` 的 D1 `database_id` 为全零占位；生产部署前需先创建 D1 数据库并替换为实际 ID（不入库）。遵循全仓规范，本目录不新增任何测试文件、测试模块或 `test` 脚本。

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
| `POST` | `/admin/edition/trigger` | 手动触发早晚报编排（支持 `{ slot?: "am"\|"pm", crawl?: boolean, force?: boolean }`） |

## 定时任务、限额熔断与离线回退

- **Cron Triggers（`wrangler.jsonc`）**：
  - `*/30 * * * *`：先把 `src/sources.ts` 的官方信源目录同步到 D1（目录摘要未变时跳过；地址变更的源清空条件请求缓存并立即重抓，目录外旧源停用），再按 `nextFetchAt` 每轮最多拉取 12 个到期公开源（支持 RSS 2.0、Atom 1.0、JSON Feed 1.1 及公开 API；携带礼貌 `User-Agent`、`ETag` / `If-Modified-Since` 与指数退避/`Retry-After`），执行 URL 规范化去重、主题聚类与评分、快模型预处理及每日留存清理。
  - `15 2 * * *` 与 `15 10 * * *`：分别冻结北京时间 10:15 早报与 18:15 晚报快照（与 `src/edition.ts` 的 `amFreezeCron` / `pmFreezeCron` 一致；冻结漏跑时由 30 分钟抓取按分钟补上）（按 `headline` / `modelsTools` / `funToys` / `communityBuzz` 四栏编排 8–12 条内容）。
- **环境变量与密钥**：
  - 非敏感变量（`wrangler.jsonc` `vars`）：`NEWS_LLM_DAILY_CAP`（默认 `40`）、`NEWS_LLM_BATCH_LIMIT`（默认 `10`）、`NEWS_USER_AGENT`。
  - 机密绑定（通过 `wrangler secret put` 或本地 `.dev.vars` 注入）：`ADMIN_TOKEN`（管理员令牌，至少 32 字符）、可选 `LLM_API_KEY` / `LLM_BASE_URL` / `LLM_MODEL`（OpenAI 兼容接口）。
- **每日上限熔断与确定性回退**：
  - 每次远端快模型调用前在 D1 `daily_llm_usage` 原子预占当日（UTC+8）额度；达到 `NEWS_LLM_DAILY_CAP` 后自动熔断，剩余条目转入 `fallbackPreprocess()` 确定性规则提炼。
  - 首次运行时 `ensureSeeded()` 只写入 6 频道初始信源；示例条目与首期早报是编造的演示内容，仅在本地开发（`bun run dev` 带 `--var NEWS_DEV_SEED:1`）时写入，线上部署不设该变量、绝不写入，确保本地开发开箱可用。

## 表结构变更

表结构迁移位于 `migrations/`（`m001Init.sql` 使用 `STRICT` 表：`sources`、`clusters`、`items`、`editions`、`curated_x_items`、`daily_llm_usage`、`meta`）。新增变更时添加 `m<序号><说明>.sql`，不修改已应用的迁移文件。
