# 通用身份与 OIDC 基础模块（`@coda/identity`）

`@coda/identity` 提供客户端与轻量服务端共用的通用身份类型、会话摘要核验、Express HttpOnly Cookie 中间件、浏览器身份客户端与 OIDC 客户端 / JWKS 验签 / 安全出站请求工具。业务模块只接收已验证的通用身份，不读取具体上游站点的私有字段或 Cookie。

## 公开入口

| 入口 | 职责 |
| --- | --- |
| `@coda/identity/types` | 通用身份、租户标识、在线权益目录元数据与会话存储接口类型 |
| `@coda/identity/service` | 本站会话令牌摘要核验（`identityTokenHash`） |
| `@coda/identity/express` | Express 的 HttpOnly Cookie、固定 Origin 校验与鉴权中间件；普通鉴权失败只返回 401，清 Cookie 仅发生在显式退出 |
| `@coda/identity/client` | 读取当前身份与退出的浏览器客户端，不依赖 Vue，不保存令牌 |
| `@coda/identity/oidc` | OIDC 客户端、`ES256` JWT 验签、PKCE、JWKS 读取与禁重定向/防私网 SSRF 的 `createSafeOutboundFetch` |

## 边界说明

- 核心模块不依赖 SQLite、工作台或前端 Store；`IdentityStore` 由宿主注入，Express 支持作为可选同伴依赖按需引入。
- `issuer + subject` 是身份的稳定主键来源，`subject` 必须来自身份源的已认证响应，不能用客户端传入的用户 ID、用户名或角色代替认证。
- 线上 Web（`apps/lite/server`）通过 `@coda/identity/oidc` 与 `@coda/identity/express` 作为 OIDC 机密客户端（BFF）接入独立部署的 Cloud SSO 服务，详见 [`docs/cloudRuntime.md`](../../docs/cloudRuntime.md)。

## 0.1.2 源码集成升级说明

- 已移除工作区导出 `@coda/identity/device` 与 `@coda/file/sqlite`，并移除 `@coda/identity` 中的旧版自建登录与签发导出（含 `createIdentityService`、`identityUserId`、`IdentityClientLogin` 及服务端 `OidcPrivateJwk`、`oidcTokenHash`、`verifyPkceS256`、`generateEs256SigningKey`、`signEs256Jwt` 辅助函数）。
- 账号登录统一改走标准 OIDC：桌面/移动端由 `crates/codaCore::desktopAccount` 作为原生公开客户端通过 PKCE `S256` 接入，线上 Web 由 `apps/lite/server` 作为 BFF 经 `@coda/identity/oidc` 与 `@coda/identity/express` 接入。
