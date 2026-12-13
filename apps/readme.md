# 应用主目录（`apps`）

本目录存放本仓库可独立运行或部署的客户端、线上轻量 Web 与边缘 Cloudflare Worker 应用工程。全仓硬性约束见 [`AGENTS.md`](../AGENTS.md)，客户端宿主架构见 [`docs/developerWhitepaper.md`](../docs/developerWhitepaper.md)。

## 目录索引与边界

| 目录 | 定位 | 运行时与职责 | 说明文档 |
| --- | --- | --- | --- |
| `desktop/` | 客户端核心 | Tauri 2 单 Rust 桌面外壳、桌面、Android 与 Web 共用 Vue 3 前端、Android 进程内单 Rust 客户端与本地更新测试服 | [desktop/readme.md](./desktop/readme.md) |
| `ios/` | 原生 iOS / iPadOS | Swift / UIKit、Rust 本机 Bot、四个接力模块、独立签名和本地导出 | [ios/readme.md](./ios/readme.md) |
| `lite/` | 线上 Web 核心 | 线上 Web 后端（OIDC BFF + R2 24h 生成结果中继）及容器编排 | [lite/readme.md](./lite/readme.md) |
| `relay/` | 跨端接力中继 | Cloudflare Worker + Durable Object（仅依赖 SSO 验签，不保存工程副本） | [relay/readme.md](./relay/readme.md) |
| `site/` | 官网与下载分发 | Cloudflare Worker（静态页、语言分流、只读 R2 更新包下载） | [site/readme.md](./site/readme.md) |
| `workspace/` | 自建协作空间模板 | 用户自部署 Cloudflare Worker（D1 + 可选 R2，零 `@coda/*` 依赖，提供 TODO/文档/知识库/调研与 `/mcp`）；托管实例 `coda-workspace`（`work.codabot.app`）因 Coda Web 暂停开发已停止并移除，底层 D1/R2 数据保留 | [workspace/readme.md](./workspace/readme.md) |
| `feedback/` | 问题反馈收集 | Cloudflare Worker + D1（含读副本与容错定时同步），脱敏摘要由 `codabot-app` 同步公开仓库 Issue，附图与日志留存私有 D1 | [feedback/readme.md](./feedback/readme.md) |
| `telemetry/` | 匿名使用统计 | Cloudflare Worker + D1（覆盖索引、读副本与每小时预汇总快照，可在隐私设置中关闭） | [telemetry/readme.md](./telemetry/readme.md) |
| `news/` | 科技/AI 资讯聚合 | Cloudflare Worker + APAC D1（读副本）+ Workflows + Cron（零 `@coda/*` 依赖，公开只读早晚报/快讯与合规 X 入库，支持离线确定性回退） | [news/readme.md](./news/readme.md) |

## 硬性边界摘要

- **禁止跨应用穿透导入**：`apps/*` 之间绝不直接导入彼此源码，共享类型放 [`packages/contracts`](../packages/contracts/readme.md)，路由生成与校验放 [`packages/serverKit`](../packages/serverKit/readme.md)。
- **桌面与服务端栈分工**：Tauri 桌面客户端后端统一写在 [`crates/*`](../crates/readme.md)（不携带 Bun）；线上轻量后端（`lite`）与独立 Worker 使用 Bun / TypeScript。
- **修改规范**：变更任一应用前先阅读对应子目录 `readme.md` 与 [`docs/docMap.md`](../docs/docMap.md)，修改完成后实时同步更新对应文档。

## 边缘 Cloudflare Worker 统一约定

- **生产安全与观测基线**：线上常驻 Worker（`coda-site`、`coda-relay`、`coda-news`、`coda-telemetry`、`coda-feedback`）统一在 `wrangler.jsonc` 关闭 `workers_dev` 与 `preview_urls`（仅经自定义域名提供服务），开启 `observability`（Logs 与 Traces，全量采样），并显式设置 `limits.cpu_ms`（API / 官网 / 接力 `10000`，含 Cron 批处理的统计 / 资讯 / 反馈 `30000`）。
- **Workers Builds（Monorepo）接入配置**：五个常驻 Worker 的 Cloudflare Workers Builds 跟踪公开仓 `ZASENJC/codabot` 的 `main` 分支，不自动部署 `dev`，统一关闭 Preview URLs。
  - `apps/relay`（`coda-relay`）：零外部依赖且无 D1 占位符；Root Directory `/apps/relay`、Watch Paths `apps/relay/**`、部署命令 `npx wrangler@4 deploy`。
  - `apps/site`（`coda-site`）：依赖工作区包 `@coda/tokens`；Root Directory `/`、Watch Paths `apps/site/**` 与 `packages/tokens/**`、构建命令 `bun install --frozen-lockfile && bun run --cwd apps/site build`、部署命令 `bunx wrangler@4 deploy --cwd apps/site`。
  - `apps/telemetry`、`apps/news`、`apps/feedback` 各自监听 `apps/<app>/**`。公开仓的 `wrangler.jsonc` 保留全零 `database_id` 占位。构建容器在对应 Worker 目录用加密环境变量 `D1_DATABASE_ID` 替换占位，生成仅供本次构建使用的 `wrangler.deploy.jsonc`。迁移和部署显式使用同一份临时配置，仅在迁移成功后部署。

    ```sh
    wrangler d1 migrations apply DB --remote --config wrangler.deploy.jsonc &&
      wrangler deploy --config wrangler.deploy.jsonc
    ```
