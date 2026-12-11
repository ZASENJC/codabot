# 问题反馈收集

`https://feedback.codabot.app` 是专用于收集问题反馈的 Cloudflare Worker：完整反馈、附图与运行日志存在私有 D1 数据库 `coda-feedback`，并由专用反馈机器人账号 `codabot-app` 将**脱敏后的文字描述、触发步骤、报错摘要与环境表格**同步到公开主仓 `GITHUB_REPOSITORY`（`ZASENJC/codabot`）的 Issues；附图原件与完整运行日志仅留存私有 D1（在公开 Issue 表格中仅展示张数与条数，按反馈编号查询），不对外公开。上报端是 `apps/desktop/web/src/lib/feedback.ts`（桌面、Android、设备互联与线上 Web 共用）：只在用户点击「提交反馈」时发送，不带账号信息。

与匿名使用统计（`apps/telemetry`）是两条独立链路：统计是匿名的计数、可在隐私设置里关闭；反馈是用户主动提交的文字与日志，单独存放、单独保留期，不受统计开关影响。

```sh
bun run dev        # 应用本地 D1 迁移后在 http://127.0.0.1:5193 运行（本地数据在 .wrangler/，本地密钥写在 .dev.vars，都不提交）
bun run migrate    # 只把 migrations/ 应用到线上 D1
bun run deploy     # 先应用线上迁移，再部署 Worker 与 feedback.codabot.app
bun run typecheck  # 需要先在仓库根目录 bun install
```

## 接口

### `POST /report`

请求体是 JSON 文本，以 `text/plain` 发送（CORS 简单请求，没有预检），文本与日志部分上限 64 KB，可选附最多 4 张图片（单张解码 ≤ 512 KB、总图 ≤ 2 MB，校验 PNG/JPEG/WebP/GIF 魔数，请求体总上限 3 MB）。字段结构以 `src/report.ts` 的 `parseReport()` 为准，客户端在 `feedback.ts` 的 `buildFeedbackReport()` 里构造，两边同时改。本机客户端会把宿主诊断日志里最近的 error / warn 合并进 `logs`（契约不变，级别仍只用 `error` / `warn`）：这类条目的 `message` 以来源前缀开头，`[rust <模块>]` 是宿主 Rust 代码，`[worker:<名> stderr]` 是插件编译、文档解析、远程桌面子进程的输出，`[rust panic]` 是 panic（更新助手自己的 `update.log` 不进反馈，只在导出的诊断日志里；助手失败时外壳另记一条 `[rust coda_desktop_lib::update]`）；没有前缀的是前端自己的记录。5xx 失败请求会带「请求编号」，与用户导出的诊断日志对应。

入库成功后，仅当客户端显式声明已知悉公开 Issue 同步（`publicIssueSync: true`）时，Worker 才在 5 秒窗口内等待 GitHub Issue 同步完成并返回 Issue 链接供客户端一键跳转；若 GitHub 响应超时或未配置令牌则保留 `pending` 交由 `ctx.waitUntil()` 与定时任务在后台补同步；若触达当日建单/评论上限，或来自未携带 `publicIssueSync: true` 的旧版客户端及升级前历史记录，则直接记为 `skipped` 仅留存私有 D1，不触发公开建单或定时补发。

| 状态码 | 含义 |
| --- | --- |
| 200 | 已入库并关联到公开 GitHub Issue，返回 JSON `{ issueNumber, issueUrl }` |
| 204 | 已入库；未启用公开同步、触达当日上限（记为 `skipped` 仅后台留存），或 GitHub 同步超时转由后台异步/定时任务处理 |
| 400 | JSON 无法解析，或字段不符合 `schemaVersion: 1` 的结构（描述必填，1–4000 字；图片格式或魔数不符） |
| 413 | 请求体超过 3 MB（或文本部分超过 64 KB、图片超过上限） |
| 429 | 同一出口 IP 每分钟超过 5 次，或当天（北京时间）已收满 500 条 |
| 503 | D1 写入失败（详情只写入 Worker 日志） |

### `GET /images/:id/:token`

仅限维护者按私有 D1 中查询到的随机 UUID 与 24 字节不可枚举随机 `token` 查看反馈附图（`POST /report` 响应与公开 GitHub Issue 均不输出该地址），响应带 `Content-Security-Policy: default-src 'none'` 与 `X-Content-Type-Options: nosniff`，满保留期（180 天）随报告一并清理。

## 防刷与公开脱敏

接口是匿名的，任何人都能调用，所以按“最坏情况被刷满也不出事”设计：

| 层 | 限制 | 超出后 |
| --- | --- | --- |
| 单个出口 IP | 每分钟 5 次（Workers 限流绑定） | 429 |
| 当天反馈总数 | 500 条（`src/limits.ts`） | 429，不入库 |
| 当天新建 issue | 20 个 | 只入库，`syncState` 记为 `skipped` |
| 当天 issue 评论 | 100 条 | 只入库，记为 `skipped`（已有同类 Issue 时仍返回该 Issue 链接） |
| 同一错误的评论 | 10 条 | 之后只在 `problems.reportCount` 累计次数（仍返回该 Issue 链接） |
| 单条大小 | 64 KB，描述与步骤各 4000 字，日志 200 条 | 413 / 400 |

- 带错误的反馈按错误指纹（错误名 + 规整后的消息取 SHA-256）归为一个问题：第一次在目标仓库建 issue（标签 `feedback`、`bug`），之后在该 issue 下评论。不带错误的反馈（从菜单发起）各建一个 issue（标签 `feedback`）。
- 公开 issue 与评论正文只放脱敏后的描述、触发步骤、报错摘要与环境表格（附反馈编号，以及后台留存的附图张数、日志条数）；附图与运行日志原文绝不写入公开 issue。
- 服务端 `redactPublicText()` 对将写入公开 issue 的标题、描述、步骤与错误文本统一做二次脱敏（整行/整值移除 `Cookie`、`Set-Cookie`、`Authorization` 等认证头及多段 Cookie，隐藏独立出现的 20 位 AWS Access Key ID、云厂商与 AI/Git/IM 密钥前缀、密钥/令牌赋值、JWT、URL 账密、邮箱、链接查询参数与本机绝对路径）。
- 用户写的文字一律放进代码块（围栏比内容里最长的反引号串多一个），标题里的 `@` 换成全角，不会渲染外部链接、图片，也不会提及任何人。
- 每日上限按北京时间切日；被拒绝的请求不占名额（已满时不再加一），但刷满后当天正常用户的反馈也会被拒绝，这是有意的取舍：宁可当天少收，也不让数据库和 issue 列表被刷爆。

## 数据

- `reports`：每次反馈一行，含描述、步骤、环境、错误（JSON）、日志（JSON）、公开同步标记 `publicIssueSync`（`m005ReportPublicSync.sql`，新版客户端提交 `true` 时持久化为 `1`，旧版客户端与升级前历史记录为 `0` 仅私有留存）与同步状态。`syncState` 为 `pending`（待同步，仅 `publicIssueSync = 1`）、`syncing`（正在同步，`syncClaimedAt` 是领取时间，超过 10 分钟视为中途终止、可重新领取）、`synced`（已建 issue 或已评论）、`skipped`（未声明公开同步或超出上限，只入库不补发）、`failed`（重试 5 次仍失败，或超过 3 天未同步）。同一条反馈先原子地从 `pending` 改成 `syncing` 才同步，不会被两边同时选中而重复建 issue。
- `problems`：每个错误指纹一行，记录对应的 `issueNumber`、所属仓库 `issueRepo`（`m004ProblemIssueRepo.sql`）、累计次数与评论数；切换 `GITHUB_REPOSITORY` 后旧仓库编号不会跨仓复用，自动在新目标仓库重新建单；`issueClaimedAt` 是建 issue 时的占位，防止同一错误同时建出两个 issue。
- `reportImages`：每张反馈附图一行，仅保存在私有 D1，满 180 天随报告清理。
- `dailyCounters`：按北京时间每天的计数，保留 7 天。
- 不保存 IP、User-Agent 原文、Referer 或任何请求头；IP 只在限流时使用。时间字段都是服务端接收时的毫秒时间戳。
- 定时任务每 30 分钟一次（`*/30 * * * *`）：补同步至多 16 条一分钟前留下的 `pending`（GitHub 5xx/网络错误自动指数退避重试 2 次；命中 429/403 限流时保留 `pending` 不耗重试次数并提前结束本轮）；北京时间当天第一次运行时删除超过 180 天的反馈与问题、7 天前的计数；补同步与清理隔离容错，单步瞬态故障自动重试并记结构化日志。新反馈入库后只同步它自己，不顺带补别的。
- `GET /images/:id/:token` 通过 `withSession("first-unconstrained")` 读取 D1 读副本并使用 SHA-256 常量时间令牌校验；Worker 配置显式启用 Observability（Logs + Traces）、`limits.cpu_ms: 30000` 并关闭 `workers_dev` 与 `preview_urls`。
- 名额先占后用：GitHub 请求失败时退回当天名额与该错误的评论名额，留给重试；当天名额已满时不发送，记为 `skipped`，不占该错误的评论名额。

改表结构时在 `migrations/` 新增 `m<序号><说明>.sql`，不修改已应用的迁移。

## 密钥与配置

- `GITHUB_REPOSITORY`：写在 `wrangler.jsonc` 的 `vars`（默认为公开主仓 `ZASENJC/codabot`）。
- D1 `database_id`：公开仓库中为全零占位，部署前先创建或填入实际 `coda-feedback` 数据库 ID（实际 ID 不提交回公开仓库）。
- `GITHUB_TOKEN`：专用反馈账号 `codabot-app` 生成的 Classic PAT（仅勾选 `public_repo` 权限；该账号不加入目标仓库协作者，确保令牌零代码推送权限），用 `bunx wrangler@4 secret put GITHUB_TOKEN` 写入（在本目录执行）。未配置时反馈照常入库，配置后由定时任务补建 issue（3 天内的）；到期前换新无需重新部署。
- `GITHUB_LABEL_TOKEN`（可选）：仓库所有者生成的细粒度令牌，资源只选目标仓库，权限只开 `Issues: Read and write`（无代码读写权限），用于在 `codabot-app` 非协作者时为新建 issue 自动补打 `feedback` / `bug` 标签；用 `bunx wrangler@4 secret put GITHUB_LABEL_TOKEN` 写入，未配置时仅跳过补打标签。

## 查询示例

在本目录执行 `bunx wrangler@4 d1 execute coda-feedback --remote --command "<SQL>"`：

```sql
-- 最近 20 条反馈
SELECT id, datetime(receivedAt / 1000, 'unixepoch', '+8 hours') AS time, client, appVersion, route, substr(description, 1, 60) AS description, syncState, issueNumber
FROM reports ORDER BY receivedAt DESC LIMIT 20;

-- 按反馈编号（写在公开 issue 表格里）取原始描述、复现步骤、错误与完整运行日志
SELECT description, steps, error, logs FROM reports WHERE id = '<反馈编号>';

-- 按反馈编号拼出私有附图的查看地址
SELECT width, height, mimeType, 'https://feedback.codabot.app/images/' || id || '/' || token AS url
FROM reportImages WHERE reportId = '<反馈编号>' ORDER BY rowid ASC;

-- 出现最多的错误
SELECT fingerprint, title, reportCount, issueRepo, issueNumber FROM problems ORDER BY reportCount DESC LIMIT 20;
```
