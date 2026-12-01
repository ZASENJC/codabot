# Cloud SSO 服务端 (`@coda/cloud-sso`)

三租户统一身份与计费服务端，唯一负责服务端注册、登录、双重验证（2FA/TOTP）、OIDC 令牌签发与核验、积分账本与充值（EZpay、支付宝、微信支付、Stripe 官方接口）、上游站点与音乐伙伴对接，以及 PostgreSQL 数据库结构与密钥初始化。

## 目录结构

`src/` 下的一级目录与入口文件：

| 路径 | 用途 |
| --- | --- |
| `src/lib/` | 响应格式化（`responseFormat.ts`）、入参校验中间件（`middleware.ts`）与多语言处理（`i18n.ts`） |
| `src/migrations/` | PostgreSQL 数据库 SQL 迁移脚本（`m001Initial.sql` 起按编号递增，截至 2026-12-02 共 45 个，最新为 `m045MusicDirectSources.sql`），启动时自动执行并在打包时复制到 `build/cloudSso/migrations/` |
| `src/routes/` | 路由文件目录：`src/routes/oidc/` 挂载在 `/oidc/*`（`discovery.ts`、`authorize.ts`、`token.ts`、`userinfo.ts`、`introspect.ts`、`revoke.ts`、`jwks.ts`、`logout.ts`），`src/routes/sso/` 挂载在 `/api/sso/*`（`auth/`、`account/`、`oidc/`、`sites/`、`pay/`、`music/`、`admin/`、`status.ts`） |
| `src/utils/` | `src/utils/sso/` 下的数据库与密封（`database.ts`）、自建账号身份源（`codaProvider.ts`）、三租户身份（`identity.ts`）、站点联邦登录（`federation.ts`）、OIDC 协议（`oidc.ts`）、TOTP（`totp.ts`）、充值订单与结算（`pay.ts`）、收款渠道（`payEzpay.ts`、`payAlipay.ts`、`payWechat.ts`、`payStripe.ts`，配置与共用工具在 `payConfig.ts`、`payShared.ts`）、邮件（`mail.ts`）、Turnstile（`turnstile.ts`）、音乐伙伴（`musicPartner.ts`）与管理后台（`admin*.ts`） |
| `src/app.ts` | `createApp()` 装配 Express 应用、安全响应头、`/oidc` 与 `/api/sso` 中间件及 `build/cloudSsoWeb` 静态资源托管 |
| `src/core.ts` | 调用 `@coda/server-kit/routes` 生成 `/oidc` 与 `/api/sso` 路由表 `src/router.ts` |
| `src/index.ts` | 进程监听入口（默认端口 `3010`） |
| `src/router.ts` | 自动生成的路由注册表 |
| `src/utils.ts` | 聚合导出 `src/utils/sso` |

## 与其他应用和包的边界

- **调用方**：SSO 前端页面（`apps/sso/web`）调用 `/api/sso/*`；客户端（桌面与 Android 单 Rust 宿主，`crates/codaCore` 的 `desktopAccount`）、轻量工作台（`apps/lite/server`）及 NewAPI 站点作为 OIDC 客户端调用 `/oidc/*`；支付渠道回调 `/api/sso/pay/ezpay/notify`、`/api/sso/pay/alipay/notify`、`/api/sso/pay/wechat/notify`、`/api/sso/pay/stripe/webhook`。
- **依赖的 `@coda/*` 包**：`@coda/billing`、`@coda/file`、`@coda/i18n`、`@coda/identity`、`@coda/media`、`@coda/music`、`@coda/providers`、`@coda/server-kit`、`@coda/sso-data`。
- **边界与不做事项**：与 `apps/gateway`、`apps/lite/server` 及客户端源码互不导入，只经 HTTP 交互；**不提供 `/v1` 模型网关接口**（由 `apps/gateway` 独立进程提供）；数据库只用 Bun 内置 `SQL` 连接 PostgreSQL，密码、签名与加密只用 `Bun.password` 与 `node:crypto`，不引入 ORM 或第三方 OIDC 库。

## 开发与构建命令

仓库根目录 `package.json`：

- `bun run dev:cloudSso`：开发模式启动 SSO 服务端
- `bun run build:cloudSso`：构建 SSO 服务端与 `bootstrap` 脚本至 `build/cloudSso`

本目录 `apps/sso/server/package.json`：

- `bun run routes`：根据 `src/routes/` 生成 `src/router.ts`
- `bun run dev`：以 `NODE_ENV=dev` 监听运行 `src/index.ts`
- `bun run build`：执行 `scripts/build.ts` 打包 `src/index.ts`、`scripts/bootstrap.ts` 并复制 `src/migrations/` 到 `../../../build/cloudSso`
- `bun run start`：运行 `../../../build/cloudSso/index.js`
- `bun run bootstrap`：执行 `scripts/bootstrap.ts <config-path>` 写入首次冷启动邮件与 Turnstile 配置（权限须为 `0600`）
- `bun run typecheck`：运行 `tsc` 类型检查

## 部署相关文件

- `dockerfile`：构建 `@coda/cloud-sso-web` 与 `@coda/cloud-sso`，生成暴露 `3010` 端口并带 `/api/sso/status` 健康检查的运行镜像。
- `compose.yaml`：编排 PostgreSQL（`database`）、SSO（`sso`）与模型网关（`gateway`）容器服务。

## 关键约定

- 固定只支持 `coda`、`siteA`、`siteB` 三个租户，用户唯一约束为 `tenant + subject`，严禁合并账号或跨租户共用会话、令牌、积分与资源（见 [`AGENTS.md` 三租户身份与 Cloud SSO](../../../AGENTS.md#三租户身份与-cloud-sso)）。
- 统一使用 OIDC 授权码 + PKCE `S256` 与 `ES256` JWT，刷新令牌轮换在单个 PostgreSQL 事务内 `SELECT … FOR UPDATE` 原子完成，重用已消费令牌时同事务撤销整个令牌族与 `sid`（见 [`AGENTS.md` 三租户身份与 Cloud SSO](../../../AGENTS.md#三租户身份与-cloud-sso)）。
- `coda` 租户钱包扣费、入账与充值订单状态流转均在同一事务内加锁完成，首个管理员由 `CODA_SSO_BOOTSTRAP_ADMIN_EMAIL` 授予且必须启用 TOTP 后才可执行管理操作；线上域名为 `https://auth.codabot.app`（见 [`AGENTS.md` 三租户身份与 Cloud SSO](../../../AGENTS.md#三租户身份与-cloud-sso)、[`AGENTS.md` 本地测试与桌面落地](../../../AGENTS.md#本地测试与桌面落地)）。

## 相关文档

- [三租户身份与 Cloud SSO](../../../docs/cloudSso.md)
- [模块边界](../../../docs/moduleBoundaries.md)
- [NewAPI 接入说明](../../../docs/newApiIntegration.md)
- [开发指南](../../../docs/development.md)
