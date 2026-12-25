# Coda News 官方信源推送完成计划（N1e）

> 状态（2026-12-13）：F1 相关修复已随 [0.2.9 整合](./integration029.md) 进入 `dev`。本次未验证线上部署，F3 由维护者执行。
> 权威边界：News 的产品边界、混合聚合架构与安全红线以 [`newsDesign.md`](./newsDesign.md) 为准，本文只规划其中「官方每日推送真实可用」这一阶段（`newsDesign.md` 第 6 节的 N1e）的完成步骤与验收。官方信源清单以 `apps/news/src/sources.ts` 的 `initialSources` 为准。

---

## 1. 目标与范围

- **目标**：用户打开 Coda News 就能看到当天真实的官方早晚报与快讯，之后无需手动刷新也会随时间自动更新。
- **范围内**：云端官方信源修复与新增、早晚报冻结时间、信源目录同步、客户端自动同步与提示文案；自定义信源管理与 OPML 导入导出恢复开放。
- **范围外**：N2（按需签名包、`"news"` 工具组、`routine` 推送）、橘鸦 AI 早报拆成单条、X 精选运营。

## 2. 问题清单（2026-12-09 实测）

| # | 问题 | 影响 |
| --- | --- | --- |
| 1 | 云端未部署：`news.codabot.app` 没有 DNS 解析，`apps/news/wrangler.jsonc` 的 D1 `database_id` 仍是占位 | 客户端官方频道与早晚报全空，只显示离线提示期 |
| 2 | 19 个官方源中 7 个失效：Anthropic RSS 404、机器之心 RSS 跳转到 HTML、36Kr RSS 返回反爬页、B 站排行接口风控（`-352`）、Reddit 两个源 403/429、GitHub Fun Toys 查询 422 | 即使部署，「中文科技」「海外热议」频道也几乎为空 |
| 3 | `ensureSeeded()` 只在信源表为空时写入一次 | 已部署的 D1 不会跟随代码里的信源调整 |
| 4 | 客户端只在本机没有云端内容时同步一次；触发柄提示点只在启动时读一次本地库 | 新一期早晚报要手动刷新才看得到，提示点不会亮 |
| 5 | 早报 08:15 冻结，且 30 分钟抓取按整点小时补冻结（实际 08:00 就冻结） | 赶不上约 9:30 发布的橘鸦 AI 早报 |
| 6 | 未配快模型时每期都标 `degraded`，客户端把它当离线，显示「离线精选示例」；离线提示期引导用户导入自定义 RSS | 真实内容被标成示例；引导用户去用尚未完成的功能 |
| 7 | 每轮只抓 6 个源 | 源增多后每个源的实际轮询间隔被拉长 |

## 3. 已定决策

| 编号 | 决策 |
| --- | --- |
| `OF-D1` | 坚持 `N-D2` / `N-D3` 的云端聚合：官方内容只由 `apps/news` 抓取与编排，不做客户端直连官方源的兜底。 |
| `OF-D2` | 信源准入：只收有官方公开订阅地址或公开 API 的来源，不绕反爬、风控或登录墙（Reddit、B 站排行、公众号类不接入）。云端只存标题、≤360 字摘要与原文链接，卡片与阅读器显示来源名与「在浏览器中打开原文」。 |
| `OF-D3` | 每日 AI 简报接入橘鸦 AI 早报（`https://daily.juya.uk/rss.xml`）与 TLDR AI（`https://tldr.tech/api/rss/ai`），一期一条、归入 `ai_frontier`；标题只有日期的日报展示为「来源 月-日｜第一条要闻」。拆成单条需先征得作者同意（F4）。 |
| `OF-D4` | 早报改为北京时间 10:15（cron `15 2 * * *`），晚报 18:15 不变；冻结漏跑时由 30 分钟抓取按分钟补冻结。 |
| `OF-D5` | 官方信源目录以代码为准自动同步 D1：目录有变化时按 id 写入或更新，地址变更的源清空条件请求缓存与失败退避并立即重抓，换 id 沿用地址或互换地址时先腾出原地址，同步失败只记日志并沿用现有信源继续抓取，目录外的旧源停用。每轮最多抓 24 个到期源，周更博客轮询放宽到 3 小时。 |
| `OF-D6` | 客户端自动同步：`@coda/news` 成功初始化后每 10 分钟检查，距上次同步超过 30 分钟就后台静默同步云端（只刷新期次与未读数，不重载快讯列表、不显示加载态、不改已选口吻；正在看最新一期时跟随切到新一期）；模块首次回报未读状态前，启用边栏的本机宿主每 30 分钟同步并更新触发柄提示点。`offlineFallback` 只表示从未连上云端，`degraded` 期次照常展示。 |
| `OF-D7` | 已恢复管理信源与 OPML 入口，支持逐源刷新或刷新全部本地源。|

## 4. 信源调整（F1）

| 频道 | 调整 | 原因 |
| --- | --- | --- |
| `ai_frontier` | 新增橘鸦 AI 早报、TLDR AI、Hugging Face Blog；删除 Anthropic News | 每日简报（`OF-D3`）；Anthropic 没有官方 RSS |
| `dev_oss` | GitHub 高星 AI 仓库改为每 6 小时取 3 条；HN、Lobsters、Product Hunt 不变 | 按最近推送排序，每轮几乎都是新仓库，原来每小时 15 条会占满快讯 |
| `cn_tech` | 新增量子位；删除机器之心、B 站科技排行、36Kr | 机器之心 RSS 已失效；B 站需绕风控；36Kr 公开 RSS 以财经快讯为主（实测会把「发行 A 股」类快讯排进头条） |
| `global_buzz` | 新增 Interconnects、One Useful Thing；Latent Space 改为 `https://latent.space/feed`；删除 Reddit 两个源 | Reddit 对未授权请求返回 403/429 |
| `fun_toys` | GitHub Fun Toys 查询改为 `topic:cli stars:>50`，每 6 小时取 2 条 | 原查询用 `OR` 连接 topic 限定词，GitHub 返回 422；条数同上，避免占满快讯 |

不接入的候选：smol.ai AI News（订阅文件超过 2 MiB 单次上限，且近期未更新）、宝玉（非日更）、AI 工具集（官方订阅为空，第三方 RSSHub 路由属于抓取）、IT之家（内容过杂，需按 AI 关键词过滤后再评估，见 F4）。

## 5. 分期与验收

| 阶段 | 内容 | 执行 | 完成标准 |
| --- | --- | --- | --- |
| **F1** | 第 3、4 节的代码改动：`apps/news`（信源目录、目录同步、日期标题、10:15 早报、每轮最多 24 源）、`crates/codaNews`（`offlineFallback` 语义与离线提示期文案）、`packages/news`（定时静默同步、「未连接云端」标记、恢复自定义信源入口）、`apps/desktop/web` 触发柄定时探测，以及文档同步 | 立项分支（已完成） | `apps/news` 类型检查通过；`cargo check -p coda-news -p coda-runtime --locked` 通过，clippy 在 `coda-news` 内无告警；本地 `wrangler dev` + 本地 D1 用真实信源抓取：20 个启用源全部成功、生成 12 条四栏早报、`/v1/*` 字段与客户端 DTO 对齐、目录变化后旧源自动停用 |
| **F2** | 维护者验证并合入 `dev`：`bun install --frozen-lockfile`；`packages/news` 与 `apps/desktop/web` 的 `typecheck` / `build`（含 `--mode web` 隔离）；在 `apps/news` 应用本地迁移后用 `bun x wrangler@4 dev --ip 127.0.0.1 --port 5194 --test-scheduled` 启动（不带 `NEWS_DEV_SEED`，避免写入演示数据），经 `/__scheduled?cron=*/30+*+*+*+*` 触发抓取、`/__scheduled?cron=15+2+*+*+*` 冻结早报，再以 `CODA_NEWS_CLOUD_URL=http://127.0.0.1:5194 bun run dev` 启动桌面端打开 `/news` 与抽屉 | 维护者 | 类型检查与构建通过；桌面端看到真实早晚报与快讯，「未连接云端」只在未连上时出现，自定义信源管理、刷新与 OPML 导入导出可用 → 以 merge commit 合入 `dev` |
| **F3** | 部署上线：复用已部署的 APAC D1（`database_id` 不入公开仓库）、`ADMIN_TOKEN`（≥32 字符）、可选 `LLM_API_KEY` / `LLM_BASE_URL` / `LLM_MODEL`，执行 `bun run --cwd apps/news deploy`；多次调用 `POST /admin/edition/trigger {"crawl":true,"force":true}` 预热（未到定稿时间不冻结，不影响当天定时定稿）；查询 D1 `sources` 的 `failCount` / `lastError` | 维护者 | `/v1/health` 正常；`/v1/edition/latest` 有 8–12 条；`sources` 无持续失败（Cloudflare 出口被拦的源按 `OF-D2` 替换）；次日 10:15 早报包含当天橘鸦 AI 早报；安装版桌面端无需手动刷新即出现内容 |
| **F4** | 内容质量：选定快模型生成中文标题与导语；`x_radar` 开始运营或先在客户端默认隐藏；征得作者同意后把橘鸦 AI 早报拆成单条（每条附原始出处并注明「via 橘鸦 AI 早报」）；综合源按 AI 关键词过滤后再评估接入 | 待定 | 按第 6 节决定后另行验收 |
| **F5** | 已恢复自定义信源管理与 OPML 入口 | 待实机验收 | 新增、导入、导出、删除与刷新在桌面端实测通过 |

## 6. 待定事项

1. 云端快模型的供应商、模型与每日上限（`NEWS_LLM_DAILY_CAP`）。
2. `x_radar` 在没有运营录入期间是否在客户端默认隐藏。
3. 橘鸦 AI 早报拆条前与作者沟通授权。
4. 自定义信源恢复（F5）的时间。

## 7. 风险

- **出口差异**：本地实测可达不代表 Cloudflare 出口可达，F3 以 D1 `sources.lastError` 为准调整信源。
- **上游变化**：订阅地址或格式变化时改 `initialSources` 即可，部署后由目录同步自动生效。
- **子请求预算**：每轮最多 24 个到期源，4 路并发，120 次子请求。冻结前另外优先抓取橘鸦与 TLDR AI。
- **版权与撤下**：云端只存摘要与链接；作者要求撤下时从目录移除，下一轮抓取即停用，已入库条目按 14 天留存清理。

## 8. 同步修改的文档

`docs/newsDesign.md`（状态、§3.1、§4.1、§4.2、§6 N1e）、`apps/news/readme.md`、`packages/news/readme.md`、`docs/docMap.md` 与 `docs/readme.md`。
