# SSO 共享数据

`@coda/sso-data` 为 SSO 服务和模型网关提供共用的数据库、身份核验与积分账本能力。

## 公开入口

| 入口 | 源码 | 职责 |
| --- | --- | --- |
| `@coda/sso-data/database` | [src/database.ts](./src/database.ts) | PostgreSQL 连接、迁移和密钥初始化、数据密封与会话存储 |
| `@coda/sso-data/sites` | [src/sites.ts](./src/sites.ts) | 租户与站点配置、身份提供方及站点模型声明 |
| `@coda/sso-data/identity` | [src/identity.ts](./src/identity.ts) | 会话核验、租户解析与模型权益 |
| `@coda/sso-data/siteGroups` | [src/siteGroups.ts](./src/siteGroups.ts) | 站点分组目录收集与管理员隐藏分组的权益过滤（`siteA`、`siteB`） |
| `@coda/sso-data/routeEntries` | [src/routeEntries.ts](./src/routeEntries.ts) | 三租户路由条目归一为 `RouteEntryFact`，供策略合成使用 |
| `@coda/sso-data/groupPolicies` | [src/groupPolicies.ts](./src/groupPolicies.ts) | 分组与分组×模型路由策略的解析、读取与修订号，上游站点设置与站点模型声明 |
| `@coda/sso-data/endpointDeclaration` | [src/endpointDeclaration.ts](./src/endpointDeclaration.ts) | `coda` 租户条目的端点与协议声明解析（分组渠道目录优先，缺失时回落定价来源） |
| `@coda/sso-data/accessToken` | [src/accessToken.ts](./src/accessToken.ts) | OIDC 客户端策略及访问令牌核验 |
| `@coda/sso-data/billing` | [src/billing.ts](./src/billing.ts) | 积分预扣、结算、账本与用量记录 |

## 职责与边界

- 依赖 `@coda/billing`、`@coda/identity`、`@coda/music`、`@coda/providers` 和 `@coda/server-kit`，由 [SSO 服务](../../apps/sso/server)与[模型网关](../../apps/gateway)使用。
- 数据库使用 Bun 内置 `SQL`；SSO 加载并传入迁移以初始化数据库和密钥，网关不传迁移，只连接已初始化的数据库。
- 本包提供共享数据能力，不单独启动 HTTP 服务；注册、登录、OIDC 令牌签发与支付回调由 SSO 服务负责。
- 积分计算规则来自 `@coda/billing`；本包负责与数据库事务关联的账本操作。
- `rejectUnstartedRequest` 与 `holdForRequest` 共用用户行锁：提交前明确拒绝时，事务内核对请求摘要、排除既有用量/预扣，再保存 `failed` 用量永久占用原请求 ID；并发已接受的请求返回原记录，不出具未扣费证据。拒绝记录不创建预扣、不变更钱包，供音乐原请求查询返回未创建终态。

## 常用命令

在本包目录执行：

| 命令 | 用途 |
| --- | --- |
| `bun run typecheck` | 执行本包 TypeScript 类型检查。 |

## 相关规范

- [仓库模块边界](../../AGENTS.md#模块边界)
- [Cloud SSO：模块与目录](../../docs/cloudSso.md#2-模块与目录)、[数据库](../../docs/cloudSso.md#9-数据库)
