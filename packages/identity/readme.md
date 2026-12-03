# 通用身份与 OIDC 基础模块（`@coda/identity`）

`@coda/identity` 提供客户端与轻量服务端共用的通用身份类型、会话摘要核验、Express HttpOnly Cookie 中间件、浏览器身份客户端、设备授权校验码与 OIDC / JWKS / 安全出站请求工具。业务模块只接收已验证的通用身份，不读取具体上游站点的私有字段或 Cookie。

## 公开入口

| 入口 | 职责 |
| --- | --- |
| `@coda/identity/types` | `IdentityProvider`、通用身份、租户标识、权益目录元数据与存储接口类型 |
| `@coda/identity/service` | 通用会话令牌摘要核验（`identityTokenHash`）、预登录挑战与会话签发/刷新/退出流程 |
| `@coda/identity/express` | Express 的 HttpOnly Cookie、固定 Origin 校验与鉴权中间件；普通鉴权失败只返回 401，清 Cookie 仅发生在显式退出 |
| `@coda/identity/client` | 注册、验证码、登录、双重验证、当前身份及退出的浏览器客户端，不依赖 Vue，不保存令牌 |
| `@coda/identity/device` | 设备校验值生成、SHA-256 校验及用户可核对的短码 |
| `@coda/identity/oidc` | OIDC `ES256` JWT 签名与验签、PKCE、JWKS 读取与禁重定向/防私网 SSRF 的 `createSafeOutboundFetch` |

## 边界说明

- 核心模块不依赖 SQLite、工作台或前端 Store；`IdentityStore` 由宿主注入，Express 支持作为可选同伴依赖按需引入。
- `issuer + subject` 是身份的稳定主键来源，`subject` 必须来自身份源的已认证响应，不能用客户端传入的用户 ID、用户名或角色代替认证。
- 线上 Web（`apps/lite/server`）通过 `@coda/identity/oidc` 与 `@coda/identity/express` 作为 OIDC 机密客户端（BFF）接入独立部署的 Cloud SSO 服务，详见 [`docs/cloudRuntime.md`](../../docs/cloudRuntime.md)。
