# 统一身份与计费应用组（`apps/sso`）

本目录包含三租户统一身份、OIDC 与计费核心的前后端工程。所有身份、租户隔离、令牌与账本规则唯一以 [`docs/cloudSso.md`](../../docs/cloudSso.md) 与 [`AGENTS.md`](../../AGENTS.md) 为准。

| 子目录 | 包名 | 职责与边界 | 说明文档 |
| --- | --- | --- | --- |
| `server/` | `@coda/cloud-sso` | 唯一负责注册登录、2FA、OIDC 签发与内省、整数积分账本、支付渠道对接、模型能力登记、上游站点/伙伴协议及 PostgreSQL 迁移初始化 | [server/readme.md](./server/readme.md) |
| `web/` | `@coda/cloud-sso-web` | 基于 Vue 3 与原生语义元素的账户中心与管理后台纯前端（无第三方 UI 库，不做任何信任决策，遵循 [`docs/designSystem.md`](../../docs/designSystem.md)） | [web/readme.md](./web/readme.md) |
