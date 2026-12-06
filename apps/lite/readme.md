# 线上 Web 轻量端应用组（`apps/lite`）

本目录包含线上 Web 后端服务及其容器编排（`Dockerfile`、`compose.yaml`）。线上前端直接由 `apps/desktop/web` 以 `--mode web` 构建为 `build/webWorkbench` 静态产物（仅含 Coda Cloud 与浏览器接力入口，不打包工作台与 Harness），不另设 `apps/lite/web`。对象存储与会话规则见 [`docs/cloudRuntime.md`](../../docs/cloudRuntime.md) 与 [`AGENTS.md`](../../AGENTS.md)。

| 内容 | 职责 |
| --- | --- |
| [`server/`](./server/readme.md)（`@coda/lite-server`） | OIDC 机密客户端（BFF）、Coda Cloud（`/api/cloud/{lite,chat,media,tasks,assets/read}`）、跨端接力浏览器入口（`/api/cloud/relay/*`）、唯一私有 S3/R2 24 小时生成素材存储（`objectStorage.ts`）、线上 Web 设置（`/api/settings/*`）与桌面保留的音乐伙伴/B 站来源接口 |
| `Dockerfile` / `Dockerfile.dockerignore` / `compose.yaml` | Linux 容器多包构建（使用 `--cwd` 规避 Bun `--filter` 大小写限制）、构建上下文排除与部署编排（项目名 `coda`，只绑定 `127.0.0.1:3000`） |
