# 计费规则

`@coda/billing` 提供积分换算、价格快照计算和计费相关的数据类型与校验。

## 公开入口

| 入口 | 源码 | 职责 |
| --- | --- | --- |
| `@coda/billing` | [src/index.ts](./src/index.ts) | 积分与 quota 换算、规格费率校验、用量与价格快照类型、用量校验和快照计费计算 |

## 职责与边界

- `quotaPerPoint` 定义每积分 500000 quota；`formatQuotaToPoints` 与 `parsePointsToQuota` 在整数 quota 和积分文本之间换算。
- `calculatePointsFromSnapshot` 支持按 token、按次和按秒计算；快照计算支持的模式不等于网关对新请求开放的模式。
- 依赖 `@coda/identity` 的类型和计费表达式工具，以及 Zod 的规格校验。
- [SSO 服务](../../apps/sso/server)、[模型网关](../../apps/gateway)和 [`@coda/sso-data`](../ssoData) 使用本包。
- 本包不连接数据库或写入账本；预扣、结算和账本持久化由 `@coda/sso-data/billing` 实现。

## 常用命令

在本包目录执行：

| 命令 | 用途 |
| --- | --- |
| `bun run typecheck` | 执行本包 TypeScript 类型检查。 |

## 相关规范

- [仓库模块边界](../../AGENTS.md#模块边界)
- [Cloud SSO：积分与计费](../../docs/cloudSso.md#6-积分与计费仅-coda-租户)
