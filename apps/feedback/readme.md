# 问题反馈收集

`https://feedback.codabot.app` 是专用于收集问题反馈的 Cloudflare Worker，完整反馈与日志存在 D1 数据库 `coda-feedback`，并连同完整运行日志同步到私有仓库 `ZASENJC/codabot` 的 issue 供开发者查看。上报端是 `apps/desktop/web/src/lib/feedback.ts`（桌面、Android、设备互联与线上 Web 共用）：只在用户点击「提交反馈」时发送，不带账号信息，日志已在客户端脱敏。

与匿名使用统计（`apps/telemetry`）是两条独立链路：统计是匿名的计数、可在隐私设置里关闭；反馈是用户主动提交的文字与日志，单独存放、单独保留期，不受统计开关影响。

```sh
bun run dev        # 应用本地 D1 迁移后在 http://127.0.0.1:5193 运行（本地数据在 .wrangler/，本地密钥写在 .dev.vars，都不提交）
bun run migrate    # 只把 migrations/ 应用到线上 D1
bun run deploy     # 先应用线上迁移，再部署 Worker 与 feedback.codabot.app
bun run typecheck  # 需要先在仓库根目录 bun install
```

## 接口

### `POST /report`

请求体是 JSON 文本，以 `text/plain` 发送（CORS 简单请求，没有预检），文本与日志部分上限 64 KB，可选附最多 4 张图片（单张解码 ≤ 512 KB、总图 ≤ 2 MB，校验 PNG/JPEG/WebP/GIF 魔数，请求体总上限 3 MB）。字段结构以 `src/report.ts` 的 `parseReport()` 为准，客户端在 `feedback.ts` 的 `buildFeedbackReport()` 里构造，两边同时改。

| 状态码 | 含义 |
| --- | --- |
| 204 | 已入库；GitHub 同步在后台进行，失败不影响响应 |
| 400 | JSON 无法解析，或字段不符合 `schemaVersion: 1` 的结构（描述必填，1–4000 字；图片格式或魔数不符） |
| 413 | 请求体超过 3 MB（或文本部分超过 64 KB、图片超过上限） |
| 429 | 同一出口 IP 每分钟超过 5 次，或当天（北京时间）已收满 500 条 |
| 503 | D1 写入失败（详情只写入 Worker 日志） |

### `GET /images/:id/:token`

仅用于 GitHub issue / 评论正文内联展示反馈附图：每张图片入库时生成随机 UUID 与 24 字节不可枚举随机 `token`（`POST /report` 不返回该地址，防止外部滥用），响应带 `Content-Security-Policy: default-src 'none'` 与 `X-Content-Type-Options: nosniff`，满保留期（180 天）随报告一并清理。

## 防刷

接口是匿名的，任何人都能调用，所以按“最坏情况被刷满也不出事”设计：

| 层 | 限制 | 超出后 |
| --- | --- | --- |
| 单个出口 IP | 每分钟 5 次（Workers 限流绑定） | 429 |
| 当天反馈总数 | 500 条（`src/limits.ts`） | 429，不入库 |
| 当天新建 issue | 20 个 | 只入库，`syncState` 记为 `skipped` |
| 当天 issue 评论 | 100 条 | 只入库，记为 `skipped` |
| 同一错误的评论 | 10 条 | 之后只在 `problems.reportCount` 累计次数 |
| 单条大小 | 64 KB，描述与步骤各 4000 字，日志 200 条 | 413 / 400 |

- 带错误的反馈按错误指纹（错误名 + 规整后的消息取 SHA-256）归为一个问题：第一次建 issue（标签 `feedback`、`bug`），之后在该 issue 下评论。不带错误的反馈（从菜单发起）各建一个 issue（标签 `feedback`）。
- issue 与评论的正文依次是描述、触发步骤、错误、环境表格与完整运行日志（每条一行：北京时间、级别、内容，调用栈缩进接在后面），日志与 D1 里是同一份。GitHub 正文上限 65,536 个字符（按字符算，不按字节），超出时从最早的日志整行省略并在日志开头注明，完整日志仍可在 D1 按反馈编号查到；正常大小的反馈（64 KB 请求体内）日志全部放得下。
- 用户写的文字与日志一律放进代码块（围栏比内容里最长的反引号串多一个），标题里的 `@` 换成全角，不会渲染链接、图片，也不会提及任何人。私有仓库里能看到 issue 的人都能看到这些日志；日志在客户端已脱敏，但仍可能包含页面路径、接口路径与报错原文。
- 每日上限按北京时间切日；被拒绝的请求不占名额（已满时不再加一），但刷满后当天正常用户的反馈也会被拒绝，这是有意的取舍：宁可当天少收，也不让数据库和 issue 列表被刷爆。
- 令牌只授予 `ZASENJC/codabot` 一个仓库的 Issues 读写，泄露也只能动 issue。

## 数据

- `reports`：每次反馈一行，含描述、步骤、环境、错误（JSON）、日志（JSON）与同步状态。`syncState` 为 `pending`（待同步）、`syncing`（正在同步，`syncClaimedAt` 是领取时间，超过 10 分钟视为中途终止、可重新领取）、`synced`（已建 issue 或已评论）、`skipped`（超出上限只入库）、`failed`（重试 5 次仍失败，或超过 3 天未同步）。同一条反馈先原子地从 `pending` 改成 `syncing` 才同步，不会被两边同时选中而重复建 issue。
- `problems`：每个错误指纹一行，记录对应的 issue 编号、累计次数与评论数；`issueClaimedAt` 是建 issue 时的占位，防止同一错误同时建出两个 issue。
- `dailyCounters`：按北京时间每天的计数，保留 7 天。
- 不保存 IP、User-Agent 原文、Referer 或任何请求头；IP 只在限流时使用。时间字段都是服务端接收时的毫秒时间戳。
- 定时任务每 30 分钟一次（`*/30 * * * *`）：补同步至多 4 条一分钟前留下的 `pending`（受免费版每次调用 50 次 D1 查询限制）；北京时间当天第一次运行时删除超过 180 天的反馈与问题、7 天前的计数。新反馈入库后只同步它自己，不顺带补别的。
- 账号是 Workers 免费版，整个账号只有 5 个定时触发器名额（超出时部署报 `code: 10072`）。2026-11-11 删除了 `cloud-mail` Worker 腾出 1 个名额给这里，现在 5 个用满：`cf-server-monitor` 2 个、`coda-feedback`、`coda-telemetry`、`rin-server` 各 1 个。新增定时任务前先确认名额。
- 名额先占后用：GitHub 请求失败时退回当天名额与该错误的评论名额，留给重试；当天名额已满时不发送，记为 `skipped`，不占该错误的评论名额。

改表结构时在 `migrations/` 新增 `m<序号><说明>.sql`，不修改已应用的迁移。

## 密钥与配置

- `GITHUB_REPOSITORY`：写在 `wrangler.jsonc` 的 `vars`，当前为 `ZASENJC/codabot`。
- `GITHUB_TOKEN`：细粒度令牌，资源只选 `ZASENJC/codabot`，权限只开 Issues 读写（Metadata 只读为默认附带），用 `bunx wrangler@4 secret put GITHUB_TOKEN` 写入（在本目录执行，否则找不到 Worker 名）。未配置时反馈照常入库，配置后由定时任务补建 issue（3 天内的）。当前令牌 2026-12-10 到期，到期后 GitHub 返回 401，反馈只入库并在 5 次重试后记为 `failed`；到期前换新，换完不需要重新部署。

## 查询示例

在本目录执行 `bunx wrangler@4 d1 execute coda-feedback --remote --command "<SQL>"`：

```sql
-- 最近 20 条反馈
SELECT id, datetime(receivedAt / 1000, 'unixepoch', '+8 hours') AS time, client, appVersion, route, substr(description, 1, 60) AS description, syncState, issueNumber
FROM reports ORDER BY receivedAt DESC LIMIT 20;

-- 按反馈编号取完整日志（编号写在 issue 表格里；issue 里的日志因超长被省略时用这条查全）
SELECT description, steps, error, logs FROM reports WHERE id = '<反馈编号>';

-- 出现最多的错误
SELECT fingerprint, title, reportCount, issueNumber FROM problems ORDER BY reportCount DESC LIMIT 20;
```
