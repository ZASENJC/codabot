# 线上轻量工作台应用组（`apps/lite`）

本目录包含线上 Web 工作台后端服务及其容器编排（`Dockerfile`、`compose.yaml`）。线上前端直接由 `apps/desktop/web` 以 `--mode web` 构建为 `build/webWorkbench` 静态产物，不另设 `apps/lite/web`。对象存储与会话规则见 [`docs/cloudRuntime.md`](../../docs/cloudRuntime.md) 与 [`AGENTS.md`](../../AGENTS.md)。

| 内容 | 职责 |
| --- | --- |
| [`server/`](./server/readme.md)（`@coda/lite-server`） | OIDC 机密客户端（BFF）、`/api/cloud/*` 接口、唯一私有 S3/R2 24 小时生成素材中继（`objectStorage.ts`）、内置 `"web"` 环境节点与扩展只读分发 |
| `Dockerfile` / `compose.yaml` | Linux 容器多包构建（使用 `--cwd` 规避 Bun `--filter` 大小写限制）与部署编排 |
