# 通用身份与 OIDC 基础模块（`@coda/identity`）

[共享包](../readme.md) · [包清单](./package.json) · [开发白皮书](../../docs/developerWhitepaper.md)

`@coda/identity` 提供客户端与轻量服务端共用的通用身份类型、会话摘要核验、Express HttpOnly Cookie 中间件、浏览器身份客户端与 OIDC 客户端 / JWKS 验签 / 安全出站请求工具。业务模块只接收已验证的通用身份，不读取具体上游站点的私有字段或 Cookie。

## 公开入口

| 入口 | 职责 |
| --- | --- |
| `@coda/identity/types` | 通用身份、租户标识、在线权益目录元数据（含文本线协议 `TextWireProtocol`：OpenAI 系列、`anthropic-messages`、`google-generative-ai`，以及 `isPrimary`、`endpointConstrained`）与会话存储接口类型 |
| `@coda/identity/service` | 本站会话令牌摘要核验（`identityTokenHash`） |
| `@coda/identity/express` | Express 的 HttpOnly Cookie、固定 Origin 校验与鉴权中间件；普通鉴权失败只返回 401，清 Cookie 仅发生在显式退出 |
| `@coda/identity/client` | 读取当前身份与退出的浏览器客户端，不依赖 Vue，不保存令牌 |
| `@coda/identity/oidc` | OIDC 客户端、`ES256` JWT 验签（含关联来源的 `coda-source+jwt` 执行令牌）、PKCE、JWKS 读取与禁重定向/防私网 SSRF 的 `createSafeOutboundFetch`；用户资料的 `email`、`email_verified`、`preferred_username`、`name` 均可缺省或为 `null`（站点账号可无邮箱） |

## 边界说明

- 核心模块不依赖 SQLite、工作台或前端 Store；`IdentityStore` 由宿主注入，Express 支持作为可选同伴依赖按需引入。
- `issuer + subject` 是身份的稳定主键来源，`subject` 必须来自身份源的已认证响应，不能用客户端传入的用户 ID、用户名或角色代替认证。
- 账号登录统一走标准 OIDC：桌面/移动端由 `crates/codaCore::desktopAccount` 作为原生公开客户端（PKCE `S256`）接入，浏览器接力登录服务（`services/relayBrowser`）经 `@coda/identity/oidc` 与 `@coda/identity/express` 作为 OIDC 机密客户端（BFF）接入独立部署的 Cloud SSO 服务，详见 [`docs/cloudRuntime.md`](../../docs/cloudRuntime.md)。本包不再提供自建登录、令牌签发或设备授权导出。

## 常用命令

在本包目录执行 `bun run typecheck` 做 TypeScript 类型检查。
