# Coda for Work 协作空间自建 Worker (`apps/workspace`)

> 托管实例状态（2026-12-11）：因 Coda Web 暂时停止开发，官方托管的 `coda-workspace` Worker（`work.codabot.app`）已停止并删除（对应 DNS 记录已清理）；底层 D1 数据库 `coda-workspace-db` 与 R2 存储桶 `coda-workspace-assets` 数据保持原样未删除。本目录继续作为用户自部署与桌面端内嵌模板保留。

`apps/workspace` 是面向 Coda for Work 团队协作空间（Workspace）的自包含 Cloudflare Worker 模板工程，零 `@coda/*`、零 `Bun.*` 与零第三方运行时依赖，仅使用标准 Cloudflare Workers API（`D1Database`、可选 `R2Bucket`、`fetch`、Web Crypto）实现。该目录同时支持用户通过 `wrangler` 独立部署，以及由桌面端 `crates/codaBundler` 在构建期纯 Rust 打包内嵌并一键部署。

文档正文、历史、全文索引及知识库审核在 D1 批事务内提交。软锁续期与释放使用获取回执，升级与同号历史核对见[协作协议](../../docs/workWorkspaceDesign.md#52-版本锁异步协同协议w-d3)。

## 目录结构

| 路径 | 用途 |
| --- | --- |
| `wrangler.jsonc` | Wrangler 配置（默认绑定 D1 `DB`，可选注释说明 R2 `BUCKET`） |
| `migrations/0001_init.sql` | D1 共 15 张表的初始化迁移 SQL（14 张与离线 SQLite 同构的共享业务表 + Worker 专用的 `rateLimits` 限频表） |
| `src/worker.ts` | Worker 唯一入口与路由分发 |
| `src/workerTypes.ts` | 最小精简 D1 / R2 / ExecutionContext / Env 类型声明 |
| `src/schemaSql.ts` | 与 `0001_init.sql` 一致的建表 SQL 数组，供 `/api/bootstrap` 幂等建表 |
| `src/bootstrap.ts` | `/api/health` 与 `/api/bootstrap` 幂等初始化逻辑 |
| `src/auth.ts` | `ADMIN_SECRET`、成员 Token（`coda_ws_mem_*`）与 Agent Token（`coda_ws_agent_*`）校验 |
| `src/crypto.ts` | Web Crypto 哈希、随机令牌、常量时间比对、HMAC 签名与 IP 加盐哈希 |
| `src/apiRoutes.ts` | `/api/v1/*` 业务接口（成员、邀请、Token、空间、文档与版本锁、KB 审稿、TODO、调研、导入导出，支持部分字段更新保留原值与三态置空） |
| `src/domainOps.ts` | 共享领域操作（FTS5 检索、知识库提案与扫描、TODO 乐观锁部分更新、调研剥离 IP 汇总） |
| `src/fts.ts` | 确定性 NFKC + 中日韩 UTF-16 二元组分词辅助 `tokenizeForFts` |
| `src/secretScan.ts` | 运维知识库敏感凭据预检 `scanSecrets` |
| `src/http.ts` | 请求体长度校验、安全响应头与防 `"null"` 形态污染的 `safeJsonStringify` / `safeJsonParse` |
| `src/storage.ts` | R2 私有桶单入口附件读写模块（唯一接触 `env.BUCKET`） |
| `src/rateLimit.ts` | 基于 D1 `rateLimits` 表的限频与 `CF-Connecting-IP` 提取 |
| `src/markdown.ts` | 防 XSS Markdown 转 HTML 渲染器 |
| `src/publicPages.ts` | 对外公开只读文档页 `/p/:slug` 与匿名调研填表 `/f/:slug`、`/f/:slug/submit`（文档页与调研页共用顶栏：左上角 Coda 标志与「Coda for Work」，点击在新页面打开官网，右上角两行说明；调研页有头图时贴卡片顶边显示） |
| `src/surveyCover.ts` | 调研头图规则：`introJson.cover.dataUrl` 校验（PNG / JPEG / WebP / GIF，≤ 512 KiB）、解析与解码 |
| `src/brandMark.ts` | 内嵌的 Coda 品牌标记 SVG（与 `brand/logo/mark/logoMark.svg` 逐字一致），由 `GET /brand/codaMark.svg` 提供 |
| `src/mcp.ts` | 远端受限 MCP Streamable HTTP 端点 `POST /mcp`（15 个受限工具与 `opsKbSkill` 资源；工具集合是 `crates/codaWork/src/toolCatalog.rs` 中出口为 `everywhere` 的子集，同名同参，由 `packages/contracts` 的 `validate:inventory` 核对，见 `docs/workWorkspaceToolkitDesign.md` §5.3；调研样本在查询层不读 IP、IP 哈希与 UA） |

## 环境变量与绑定

| 名称 | 类型 | 必填 | 说明 |
| --- | --- | :---: | --- |
| `DB` | D1 Binding | 是 | 协作空间主数据库（绑定名固定为 `DB`） |
| `BUCKET` | R2 Binding | 否 | 可选私有附件桶；未绑定时 `/api/health` 返回 `r2Enabled: false` 并自动降级为纯文本模式 |
| `ADMIN_SECRET` | Secret | 是 | 初始化密钥（`wrangler secret put ADMIN_SECRET`），用于 `POST /api/bootstrap` |
| `TURNSTILE_SECRET_KEY` | Secret | 否 | 可选 Cloudflare Turnstile 后端校验密钥（与调研表 `turnstileSiteKey` 配合使用） |

## 公开入口

- `GET /api/health`：返回服务版本、`r2Enabled` 与初始化状态
- `POST /api/bootstrap`：凭 `ADMIN_SECRET` 幂等建表、初始化 4 个默认空间并签发首个 Owner Token
- `/api/v1/*`：成员 Bearer 鉴权管理与协同读写接口（`POST /api/v1/invites/accept` 为免令牌兑换入口并附带 `workspaceId` / `name` / `r2Enabled`；普通文档接口出站自动剥离 `publicConfigJson` 中的 `passwordHash` 与 `passwordSalt`，仅 `owner/admin` 专用的全量备份导出 `GET /api/v1/export` 保留原始备份结构；`POST /api/v1/surveys/:id/delete` 仅 `owner/admin`，连同回复样本与 R2 附件一起删除）
- `GET/POST /p/:slug`：公开只读文档页（支持可选访问密码、过期时间与 `noindex`）
- `GET /f/:slug`、`POST /f/:slug/submit`：公开匿名调研页与提交接口（仅采信 `CF-Connecting-IP`）
- `GET /f/:slug/cover`：调研头图（只在问卷可填写时返回，内容类型取白名单、禁止嗅探，页面以 `?v=<revision>` 引用并缓存一天）
- `GET /brand/codaMark.svg`：公开页引用的 Coda 品牌标记（缓存一天，CSP 禁脚本）
- `POST /mcp`：远端受限 MCP Streamable HTTP（仅接受 `coda_ws_agent_*` 令牌；scope 共 7 个，`survey:read` 解锁去 IP 单条样本；删除、公开分享、开放调研等需主人授权卡的操作与审稿、成员、令牌管理一样不在远端提供）

## 常用命令

```sh
bun run typecheck   # 在仓库根安装依赖后执行类型检查
bun run dev         # 应用本地 D1 迁移并在 http://127.0.0.1:8787 启动本地调试
bun run migrate     # 将 migrations/ 应用到远端 D1
bun run deploy      # 应用远端迁移并部署 Worker
```

`migrate` / `deploy` 只适用于按本目录 `wrangler.jsonc` 独立建的空间；桌面端一键部署的空间没有 `d1_migrations` 记录，更新时不要跑这两个脚本，做法见 [`docs/workWorkspaceToolkitDesign.md`](../../docs/workWorkspaceToolkitDesign.md) §10。

## 相关文档

- [Coda for Work 协作空间（Workspace）立项与架构设计](../../docs/workWorkspaceDesign.md)
- [协作空间工具包设计](../../docs/workWorkspaceToolkitDesign.md)
- [协作空间 MCP 接入指南](../../docs/workspaceMcpGuide.md)
