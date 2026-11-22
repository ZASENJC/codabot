# CODA-CLOUD-SSO 规则

状态：已批准生效（2026-10-30）。本文是 SSO 拆分的硬性规则与设计边界；`AGENTS.md` 已按第 16 节同步修订。

## 1. 定位

CODA-CLOUD-SSO（下称 SSO）是独立部署的中心服务，唯一负责：

1. 用户注册、登录、双重验证、会话与 OIDC 令牌签发。
2. 权益、积分、充值、消费预扣与结算、鉴权。
3. 与上游站点的对接：siteA/siteB 合作站点协议登录（`coda.models`）、OIDC 跳转登录与账密代理登录，音乐伙伴授权（`coda.music`），上游模型渠道目录、三租户分组路由策略与站点模型能力声明。
4. 身份、计费、上游对接数据库（PostgreSQL）的所有权与迁移。

SSO 不承担项目、素材、任务、对话等工作台业务。线上 Web 工作台后端（`apps/lite/server`）只把身份来源切换为 SSO，前端由 `apps/desktop/web` 的 Web 模式（`build/webWorkbench`）提供（旧 `apps/lite/web` 已清理移除）。

## 2. 模块与目录

| 目录 | 包名 | 职责 |
| --- | --- | --- |
| `apps/sso/server` | `@coda/cloud-sso` | SSO 服务端：OIDC、身份 API、计费、支付回调、管理 API，并负责数据库迁移与密钥初始化 |
| `apps/gateway` | `@coda/gateway` | 模型网关独立进程（`/v1/*`、`/v1beta/*`）：以最小权限角色 `codaGateway` 直连 SSO 的 PostgreSQL，逐请求核验令牌、会话与路由策略，预扣与结算积分，并以伙伴客户端签名派发站点 `pts_` 会话请求 |
| `packages/ssoData` | `@coda/sso-data` | SSO 与网关共用：数据库连接与密封、站点配置、会话与访问令牌核验、积分账本、三租户分组路由策略合成、站点模型声明与分组观察目录 |
| `apps/sso/web` | `@coda/cloud-sso-web` | SSO 页面：登录、注册、2FA、授权同意、钱包与充值、调用明细、管理面板 |
| `packages/identity` | `@coda/identity` | 提供 NewAPI 适配器、合作站点 S2S 签名与 OAuth 登录（`partnerSignature`、`partnerSite`）、19 种端点词表与策略合成纯函数（`endpoints`）、验证码与设备工具，以及 OIDC 客户端子路径 |

- 服务端沿用 `apps/desktop/server` 的工程约束：Bun + TypeScript + ESM + Express；一个接口一个文件，路径由 `src/routes/**` 生成，`bun run routes` 生成路由表；工具放 `utils/<模块>/`，经 `import u from "@/utils"` 使用；外部输入用 Zod 校验；文件读写只用 `@coda/file`。
- 数据库只用 Bun 内置 `SQL`（`import { SQL } from "bun"`）连接 PostgreSQL，不引入 ORM 或其他驱动。
- 签名、哈希、加密只用 `node:crypto` 与 `Bun.password`，OIDC 不引入第三方 Provider 库。
- `apps/sso/server` 不依赖 `apps/desktop/server`；`apps/desktop/server` 也不导入 `apps/sso/server` 源码，两者只经 HTTP 协议交互。

## 3. 部署与 Origin

- SSO、网关与工作台支持同 Origin 按路径分流，当前生产在 生产机 使用三个独立域名；所有 Origin 由配置驱动，运行时业务代码不硬编码域名（`siteA` 仅在未设置 `CODA_SITE_A_ORIGIN` 时由配置层取默认值 `https://aitreez.com`，并同样经过完整 HTTPS 根地址校验）。
- Host 与 Origin 校验直接比对启动时解析的 `new URL(CODA_SSO_ORIGIN).host` 与 `CODA_SSO_ORIGIN`；绝不信任未经验证的 `X-Forwarded-Host` 或 `X-Forwarded-Proto` 来构造 issuer、回调地址或通过来源校验。
- 2026-11-15 起生产入口为 生产机 上的 Nginx，实际配置 `<服务器路径>`，维护流程见 [`productionDeployment.md`](./productionDeployment.md)。gateway 的全部路径转发到同一个 Bun + Express 进程，并统一执行 Host/Origin、IP 限流与 Bearer 认证；编码或非规范路径不会通过重写获得业务路由，认证后的未匹配路径返回 JSON 404。网关 HTTPS 应用响应统一带 HSTS、默认拒绝资源的 CSP、Referrer Policy、Permissions Policy 与 `no-store`。
- 生产 Nginx 只从可信 Cloudflare 来源解析真实客户端地址，以 `$remote_addr` 覆盖 `X-Forwarded-For`，清空 `X-Forwarded-Host`；SSO/Gateway 仅信任 Docker 宿主网关 `<内网地址>`。源站要求 SNI/Host 一致并拒绝未知 Host；这不能校验已经由 Cloudflare 终结和规范化的浏览器到边缘连接。旧开发机 的 Coda 应用与数据库已停止，旧 Caddy 仅为缓存请求转发新机并保留其他业务；[`apps/sso/server/caddyfile`](../apps/sso/server/caddyfile) 是 Caddy 部署参考，不是当前生产配置。
- SSO 应用响应默认带 CSP、`X-Frame-Options: DENY`、`X-Content-Type-Options: nosniff`、`Referrer-Policy: strict-origin-when-cross-origin` 与禁用摄像头、麦克风、定位、支付和 USB 的 Permissions Policy。CSP 默认拒绝资源，允许 `data:` 图片和现有组件必需的内联样式，禁止未授权内联脚本（`unsafe-inline` 脚本）、动态求值（`unsafe-eval`）、对象嵌入、基址改写与跨站表单提交，音乐回调页保留更严格的 `default-src 'none'`：API 与 OIDC 响应固定使用仅允许本站源（无外部脚本/连接/iframe 源）的静态严格 CSP，不按请求读取数据库；仅 SSO 前端 HTML 页面（`/`、`/sso`、`/sso/*`）从本地受信配置 `ssoConfig.turnstile` 读取人机验证元数据下发 `Cache-Control: no-store` 与最小 CSP——未在本地配置受信 `cap.origin` 时仅额外放行 `https://challenges.cloudflare.com` 的 `script-src`、`connect-src`、`frame-src` 且无内联脚本；一旦本地受信配置保存了合法 `<capOrigin>`（无论 Coda 自建租户当前生效供应商选择 Cap 还是 Cloudflare Turnstile），每次 HTML 响应均生成随机 base64 `nonce` 注入 `window.CAP_SCRIPT_NONCE` 与 `window.CAP_CSP_ORIGIN`，同时放行带该 `nonce` 的脚本、该本地受信 `<capOrigin>` 与 `https://challenges.cloudflare.com`（`script-src 'self' 'nonce-<nonce>' 'wasm-unsafe-eval' <capOrigin> https://challenges.cloudflare.com; worker-src blob:; connect-src 'self' <capOrigin> https://challenges.cloudflare.com; frame-src 'self' https://challenges.cloudflare.com`），从而同时支持「Coda 选 Cap + 外部站点选 CF」与「Coda 选 CF + 外部站点使用同一已授信 Cap 实例」两种跨租户组合；绝不信任上游 `/api/status` 返回的未授权 Cap 地址动态拼入 CSP 或加 `nonce`，不放行 `cdn.jsdelivr.net`，也不在每次 HTML 响应时同步请求上游。`<capOrigin>` 在保存与读取时均须通过公网 HTTPS 根地址及无 CSP 元字符的规范域名/公网 IPv4 校验。
- 配置的 SSO Origin 为 HTTPS 时发送 `Strict-Transport-Security: max-age=31536000`，不依赖代理提供的 Proto；本机 HTTP 不发送。该策略覆盖当前认证域名，不自动声明 `includeSubDomains` 或 `preload`，其启用需另行确认子域 HTTPS 覆盖及预加载承诺。
- 路径前缀固定归属：

| 前缀 | 归属 |
| --- | --- |
| `/oidc/*` | SSO OIDC 端点；issuer 为 `${CODA_SSO_ORIGIN}/oidc` |
| `/api/sso/*` | SSO 业务 API（身份、钱包、充值、管理） |
| `/v1/*`、`/v1beta/*` | 模型网关（`apps/gateway` 独立进程，覆盖 OpenAI / Anthropic / Gemini 协议入口） |
| `/sso/*` | SSO 页面 |
| `/api/cloud/*`、`/` 及其余 | 冻结的工作台 |

- 同 Origin 下 Cookie 名必须区分：SSO 会话为 `__Host-codaSso`，工作台保留现有名称；两者互不读取。所有 Cookie 为 `HttpOnly`、`Secure`（仅本机 loopback HTTP 例外）、`SameSite=Lax`、`Path=/`。
- SSO 启动配置（缺失或非法时在监听前退出）：

| 变量 | 说明 |
| --- | --- |
| `CODA_SSO_ORIGIN` | 对外 Origin，必须 HTTPS（loopback HTTP 除外）；写请求的 Origin 必须与它完全一致 |
| `CODA_SSO_DATABASE_URL` | PostgreSQL 连接串，仅 SSO 持有；网关改用 `CODA_GATEWAY_DATABASE_URL`（见 §17.6） |
| `CODA_SSO_SECRET` | 64 位十六进制主密钥，AES-256-GCM 密封所有私密字段；丢失即无法解密，不得复用其他密钥 |
| `CODA_SSO_BOOTSTRAP_ADMIN_EMAIL` | 可选。首个管理员邮箱，启动时读取一次并规范化为小写；仅在数据库 `users` 表不存在任何 `role='admin'` 记录时，于串行化事务内授予该邮箱已验证的 `coda` 租户用户，且该用户必须启用 TOTP 后才可调用管理接口。一旦库中已有任一管理员，后续修改该环境变量不产生任何权限变更 |
| `CODA_SITE_A_*` / `CODA_SITE_B_*` | 双站点变量（`ORIGIN`、`LABEL`、`LOGIN_MODE`、`PARTNER_CLIENT_ID/SECRET`、`MUSIC_CLIENT_ID/SECRET`、`OIDC_*`、`VERIFY_PATH` 与首次种子 `MODELS`）：其中站点 `ORIGIN`/`LABEL` 与伙伴客户端密钥由 SSO 和网关共同读取，站点 `OIDC_*` 与首次种子 `MODELS` 仅由 SSO 读取（详见 §17.2） |

- 其余运营配置（积分汇率、套餐、模型价格、上游渠道、三租户分组路由策略、站点模型能力声明、站点运行参数（分组请求头与已声明模型白名单开关）、邮件服务、支付商户、OIDC 客户端、注册开关、人机验证 Turnstile / Cap 单选与各自密钥、跨端接力链路）存数据库，由管理面板修改，不放环境变量。
- 站点可选模型声明环境变量 `CODA_SITE_A_MODELS` / `CODA_SITE_B_MODELS` 已降级为 **SSO 首次启动幂等种子**（`seedUpstreamSiteDeclarations`，持事务咨询锁 `70645894`，以 `upstreamSiteSettings` 表是否已有该租户行作为永久初始化标记）：首次启动库内尚无该站点 `upstreamSiteSettings` 行时，未设置环境变量则种入 `declaredModelsOnly = false`（开放列出实时权益模型）与默认 `groupHeaders = ['X-Coda-Group']`，显式设置非空 JSON 数组时种入 `declaredModelsOnly = true` 并将模型写入 `siteModelDeclarations`（`enabled = true`），设为空串或 `[]` 时种入 `declaredModelsOnly = true` 且初始白名单为空（非法 JSON、模型结构不符或重复/含空白逗号的模型 ID 仍在监听前报错退出）；一旦库内已存在该站点 `upstreamSiteSettings` 行，运行时完全以数据库为准，后续重启、清空或修改后台声明绝不会被环境变量覆盖回写。默认 Compose 不注入这两个可选值，避免首次冷启动误将空值种成白名单空目录。

## 4. 租户与用户

- 固定三个租户：`coda`（SSO 自建账号）、`siteA`、`siteB`。不新增其他租户。
- 用户主键为 SSO 内部 UUID；唯一约束为 `tenant + subject`：
  - `coda`：subject 即内部 UUID，邮箱在租户内唯一（小写规范化）。
  - `siteA` / `siteB`：subject 为上游 `issuer + subject`，沿用现有规则。
- 同一邮箱在三个租户是三个用户。**禁止合并账号**、跨租户使用会话、令牌、积分或资源，不做跨租户迁移或故障切换。
- 租户由服务端认证结果决定，写入令牌的 `tenant` 声明；客户端只能传 `tenant_hint` 预选登录页，不能作为授权依据。

### 4.1 coda 租户身份

- 注册：邮箱验证码（6 位、10 分钟、最多 5 次尝试、只存哈希）+ 密码，注册与发码受人机验证（Cloudflare Turnstile 或自托管 Cap，管理员持久化二选一）保护。
- 密码：`Bun.password` 的 argon2id；长度 8–128；比较用恒定时间实现。
- 双重验证（身份验证器与通行密钥可同时启用）：支持 TOTP（RFC 6238，SHA-1、6 位、30 秒，允许前后 1 个时间窗，同一时间窗的码只能使用一次，密钥密封存储）与 WebAuthn 通行密钥（Passkey，ES256 / EdDSA / RS256，校验 `rpIdHash`、`origin`、一次性 `challenge`、UP 标志与签名计数，凭据公钥密封存储）；两者可同时启用，登录时在已启用的方式与恢复码中任选一种；`totpEnabled` 沿用为「已启用任一方式」，由约束 `usersTwoFactorStateCheck` 保证与两份凭据一致（迁移 `m031TwoFactorCoexist` 移除旧的互斥约束与 `twoFactorMethod` 列）。首次启用时生成 10 个一次性恢复码（只存哈希），之后新增、重新配置或删除单个方式都不重发恢复码，全部删除时清空。已启用双重验证后，安全设置里新增、重新配置或删除任一方式都须当前密码加任一已启用方式或恢复码核验（`stepUp`，失败 5 次锁 15 分钟），成功后轮换 `authVersion` 并撤销其他会话；管理员必须保留至少一种方式。接口：`/account/{totp,passkey}/setup|enable|disable`，通行密钥核验挑战为 `/account/passkey/stepUp`；`/auth/me` 与后台用户列表返回 `twoFactor: { totp, passkey }`。提交启用时，前端使此前未完成的账号刷新结果失效；恢复码展示期间暂缓钱包触发的账号刷新，并在用户关闭弹窗后重新刷新账号会话，避免刷新失败提前移除仅展示一次的恢复码。
- 找回与修改密码：未登录时通过邮箱验证码找回，重置后撤销该用户全部会话与刷新令牌；已登录 coda 用户可在 `/sso/security` 安全设置页校验当前密码后修改密码（`POST /api/sso/account/password`，仅限页面 Cookie 会话），修改后保留当前会话并撤销该用户其他会话与刷新令牌。
- 防枚举：注册、发码、找回的响应不区分邮箱是否存在。
- 每次 coda 密码登录、注册、注册发码、找回密码发码，均必须先完成当前生效供应商的人机验证，再查询账号和验证密码；首次请求、计数过期、进程重启与并发请求均无免验证码窗口。登录失败计数仍按账号与 IP 分别累计，超过阈值额外延迟（最长 2 秒），不永久锁定账号；公开接口的 IP 与账号限速继续返回 429。
- 人机验证统一存于 `ssoConfig` 的 `turnstile` 行，支持 `provider: "turnstile" | "cap"` 管理员持久化单选（缺省历史记录解释为 `"turnstile"`），两套配置并存保留、切换不丢失另一方已加密密钥，运行时严格只使用当前选中的唯一供应商，无自动故障回退。对应供应商未启用或配置不完整时，受保护操作一律拒绝（403），配置结构损坏返回 503，不降级为仅密码校验。每次校验实时读取一次数据库配置，前端只提交 `turnstileToken`，不能指定后端实际供应商、验证地址或 Site Key。
- **Cloudflare Turnstile 校验**：密钥以 AAD `ssoConfig:turnstile:secret` 密封；服务端只接受长度不超过 2048 且不带 `cap:` 前缀的非空令牌，Siteverify 必须返回严格布尔值 `success:true`、与 `CODA_SSO_ORIGIN` 一致的 `hostname` 及当前表单用途 `action`（登录为 `login`，注册与注册发码为 `register`，找回密码发码为 `resetPassword`）。
- **自托管 Cap 校验**：Cap 官方 `/:siteKey/siteverify` 只核销一次性令牌并返回 `success`（可选附带风险评估信号），不返回 `hostname` 或 `action`；因此按 `login`、`register`、`resetPassword` 配置三个互不重复的独立正式 Site Key（保持默认 `hashwx` + `instrumentation` 防护，Cap 站点级 CORS 仅放行 `CODA_SSO_ORIGIN`，但不把浏览器 CORS 等同于服务端来源认证），每把 Secret Key 按 AAD `ssoConfig:cap:secret:<origin>:<action>:<siteKey>` 独立密封，修改 `origin` 或某用途 `siteKey` 必须同时重新提供对应 `secretKey` 或清空。前端 Cap 组件封装提交 `cap:<siteKey>:<id>:<sig>`：服务端在选中 Cap 时先本地校验 `cap:` 前缀与第一段 `<siteKey>` 精确等于当前 `action` 配置的 Site Key（跨供应商旧页面令牌前缀不匹配统一返回 409 `captcha_config_changed` 提示刷新页面，绝不跨供应商外发令牌），再经 `createSafeOutboundFetch`（强制公网 HTTPS、拒私网/回环/重定向、15 秒超时、64 KiB 响应上限）调用 `${origin}/${siteKey}/siteverify`。无效、过期或已消费令牌返回 400，密钥异常或 5xx/非法响应返回 502，网络与超时故障返回 503 并保留安全 cause 日志。
- **前端按需加载与中文支持**：`apps/sso/web/src/turnstile.ts` 只挂载并加载当前选中租户所需供应商的单个验证组件，不自动同时加载两个组件，允许必要受信 CSP 源不代表跨供应商自动故障回退。Coda 租户严格使用后台单选的生效供应商；外部账密站点的人机验证由其上游决定（如 AITREEZ 开启 Turnstile 时按上游返回的 `turnstileSiteKey` 加载 Cloudflare Turnstile 并交由上游核验）。Turnstile 保持按页面单次加载与慢网络不打断策略；Cap 加载受信 Cap 源 `${capOrigin}/assets/widget.js`（并预置自托管 `${capOrigin}/assets/{cap_wasm_bg.wasm,hashwx.wasm,pakoInflate.js}`，核对 HTML 注入的 `CAP_SCRIPT_NONCE` 与 `CAP_CSP_ORIGIN`，同页地址或供应商变更时要求刷新页面），`<cap-widget>` 显式设置官方 `data-cap-lang="zh-cn"` 启用简体中文（`capd 4.0.7` 管理后台自身无官方中文界面开关）。每次提交消费、过期重置、切换用途/租户或组件卸载时立即清空已缓存令牌。
- TOTP 与恢复码按用户累计失败，15 分钟内 5 次后暂停第二步验证 15 分钟。

### 4.2 siteA / siteB 租户身份

- 未配置跳转登录的站点沿用 `@coda/identity/newApi` 代理登录、注册、验证码与 2FA，上游凭据密封存于 SSO；网页与客户端永不接触上游凭据。外部站点人机验证由其上游独立要求并单选核验，各租户互不替代且无跨供应商回退：`@coda/identity/newApi` 优先解析上游 `/api/status` 的 `captcha`（Cap 三用途 `login`/`register`/`reset_password` 或 Turnstile `site_key`，旧站点回退 `turnstileSiteKey`），登录、注册与发码将验证令牌经 `?turnstile=...` 原样透传至固定上游认证接口（Coda 不在发往上游前本地拦截令牌前缀），跨供应商不匹配令牌由上游站点在调用外部校验服务前拒绝并返回 `CAPTCHA_CONFIG_CHANGED`（适配器映射为 409 `captcha_config_changed`）；当外部站点使用 Cap 时，其 `origin` 必须与 SSO 本地受信配置 `CAP_CSP_ORIGIN` 完全一致方可加载组件，未授权第三方源一律由前端与 CSP 拒绝。
- 跳转登录（`@coda/identity/federation`）：站点配置 `CODA_SITE_{A,B}_OIDC_ISSUER` / `_CLIENT_ID` / `_CLIENT_SECRET`（三者同时配置或都不配，只由 SSO 读取，网关不需要）后，登录页不收密码，改为跳转站点自有的 OIDC 身份源。当前用于 siteB（🍑 Code，身份源 XPeach SSO `https://sso.xpeach.codes/t/acme`）。流程：
  1. `POST /api/sso/sites/federation/start` 生成 state、nonce 与 PKCE S256，连同登录页查询串密封进 10 分钟有效、一次性核销的 `__Host-codaSsoFederation` Cookie（loopback HTTP 为 `codaSsoFederation`），返回身份源授权地址（scope `openid profile email peachcode:credentials`，`resource` 为 issuer）。
  2. 身份源回调 `GET /api/sso/sites/federation/callback`（须在身份源登记为该客户端的回调地址）：校验 state，身份源声明支持 RFC 9207 时必须带 `iss` 且与配置一致；以 `client_secret_basic` 换取令牌，ID Token 锁定 `RS256` 与 JWKS 中的 `kid`，逐项校验 `iss`、`aud`/`azp`、`exp`、`iat`、`nonce`。发现文档、JWKS 与凭据桥接都必须与 issuer 同 Origin，每次登录实时读取，不缓存。
  3. 以访问令牌调用身份源凭据桥接 `POST /api/v1/peachcode/credentials`，核对返回的 SSO 用户 ID 与 ID Token `sub` 一致，取得站点用户 ID、系统访问令牌（及可选的 `sk-` 推理密钥），密封存入会话。用户主体仍为「站点 Origin + 站点用户 ID」，与密码登录站点一致；站点 `/api/user/*` 与 `/api/token/*` 请求同时带 `New-Api-User` 头，权益与身份每次实时读取。
  4. 成功后若登录页带着未完成的授权请求，直接回到 `/oidc/authorize`（去掉 `select_account`）；否则回到账户中心。失败只以固定错误码 `federation_error`（`cancelled` / `expired` / `rejected` / `failed`）回到登录页，不透传上游文案。
- ACT: 跳转登录不申请身份源刷新令牌（上游只在每次都要求同意时签发），会话最长 7 天，到期重新跳转。退出只删除本地会话，不调用身份源吊销接口（该接口会连带吊销用户在站点 CLI 的凭据）。2026-11-04 已在 XPeach SSO（`acme` 租户）登记机密客户端 `coda`（内部信任站点、强制 PKCE、JWT 访问令牌，scope 含 `peachcode:credentials`；该 scope 不在对方后台表单选项中，在后台编辑该客户端后需重新补上），旧开发机 已部署：发起登录可跳到身份源登录页，无流程 Cookie 的伪造回调以 `expired` 回到登录页。同日真实账号（站点用户 3917）完整登录成功：会话建立，凭据桥接返回 32 位系统访问令牌与 `sk-` 密钥，`/api/user/self`、`/api/user/models`（363 个）、`/api/pricing`、`/api/user/self/groups`（21 个分组）均可读取；该站点不带 `New-Api-User` 头也接受系统访问令牌。由于站点 `/v1` 仅接受 `sk-` 令牌而桥接返回的单个 `sk-` 密钥往往只绑定单一分组，网关改为使用系统 `accessToken` 经 `/api/token` 按所选模型条目的分组（见下文「站点分组条目」）查找可用令牌或自动创建 `coda:<group>` 令牌（若用户令牌数量达上限则复用已有 `coda` 令牌切换分组），并在进程内缓存令牌 ID 到完整 `sk-` 密钥的映射以避免触发 `/api/token/:id/key` 频控。
- **合作站点协议登录**（`CODA_SITE_{A,B}_LOGIN_MODE=partner`，`@coda/identity/partnerSite` + `@coda/identity/partnerSignature`）：
  1. `LOGIN_MODE` 取 `password`（默认）或 `partner`；`partner` 不能与同站点 `CODA_SITE_*_OIDC_*` 同时配置（否则监听前退出）。`readSitePartnerConfig` 优先整对读取 `CODA_SITE_{A,B}_PARTNER_CLIENT_ID` + `_SECRET`，两者皆空时整对回退 `*_MUSIC_CLIENT_ID` + `_SECRET`（禁止单配一半或跨组混拼）；`LOGIN_MODE=partner` 下凭据缺失或非法阻止启动，其余模式下告警并按未配置处理。签名器在两种 `LOGIN_MODE` 下均注入适配器，切回 `password` 后存量 `pts_` 会话仍可正常读取权益、轮换与退出直至过期。
  2. 复用 `POST /api/sso/sites/federation/start` 与 `GET /api/sso/sites/federation/callback`（10 分钟一次性 `__Host-codaSsoFederation` Cookie 密封 `state` 与 PKCE `S256`），跳转 `${origin}/oauth/coda/authorize`（`scope=coda.models`，客户端显示名 `Coda`）；账密、2FA、Passkey 与 Cap/Turnstile 全部由站点自身托管。回调后以 `X-Coda-Client` / `X-Coda-Timestamp` / `X-Coda-Nonce` / `X-Coda-Signature: v1=<hex(HMAC-SHA256(secret, METHOD\npathWithQuery\nts\nnonce\nhex(sha256(body))))>` 签名调用 `POST /api/partner/coda/v1/oauth/token` 换取 `pts_` 会话（已过期或距过期不足 60 秒直接拒绝），再签名调用 `GET /api/partner/coda/v1/models/self` 核验账号状态。
  3. 身份锚点仍为 `issuer = 站点 Origin`、`subject = String(user.id)`，与账密登录进入同一个 Coda 用户。SSO 侧会话刷新上限最长 7 天；站点 `pts_` 会话 12 小时有效，临期 30 秒内在会话锁下调用 `POST /api/partner/coda/v1/sessions/refresh` 轮换（旧 `pts_` 立即失效）。Coda 退出只调用 `DELETE /api/partner/coda/v1/sessions/current`（401 视为已退出），保留同客户端独立的 `scope=coda.music` 音乐连接。用户在站点「已授权应用」撤销 Coda 授权（会同时使同客户端的 `coda.models` 与 `coda.music` 会话失效）或站点关闭 `partner_tone_setting.models_scope_enabled` 后，权益与模型调用立即 401，`/auth/me` 在既有 60 秒资料核验缓存过后返回 401 并删除 SSO 会话。上游若返回 `401 invalid_signature`，统一映射为 `502` 并按站点 60 秒节流记录配置告警，不删除用户会话。
  4. 已知边界：换码成功但随后资料核验或本地会话落库失败时，站点侧新签发的 `pts_` 会话不会自动撤销，待 12 小时自然过期或由用户在站点撤销；上游非 OAuth 途径（密码/2FA/注册）签发的伙伴会话不含 `coda.models`。
- 权益实时读取：非伙伴凭据请求站点 `GET /api/user/self`、`GET /api/user/models`、`GET /api/pricing`、`GET /api/user/self/groups`；`pts_` 伙伴会话只发 `X-Coda-*` 签名头与 `X-Partner-Session`（不发 `Authorization`、Cookie、`New-Api-User`），映射读取 `/api/partner/coda/v1/models/{self,user-models,pricing,groups}` 并读取分组级端点声明 `GET /api/partner/coda/v1/models/endpoints`；余额、套餐、充值都在站点，SSO 不记账。充值与管理只跳转 `${origin}/console/topup` 与 `${origin}/console`。
- 现有双站点规则继续有效：站点固定两个、HTTPS、不同 Origin，不回退到 `CODA_ACCOUNT_ORIGIN`；`quota: null` 表示未提供，不是无限额度。

### 4.3 邮件

- 统一发信接口 `sendMail({ to, subject, text, html })`，具体服务商由管理面板选择；首个实现为 Resend HTTP API。
- API Key 密封存储，面板只显示末 4 位且只写不读；发信失败如实返回，不静默吞掉，验证码不写日志。

## 5. OIDC Provider

自实现最小子集，逐项对照 OpenID Connect Core 1.0、RFC 6749、RFC 7636、RFC 8252、RFC 7009、RFC 7662。

### 5.1 端点

| 端点 | 说明 |
| --- | --- |
| `GET /oidc/.well-known/openid-configuration` | 发现文档 |
| `GET /oidc/jwks` | 公钥集合 |
| `GET /oidc/authorize` | 授权端点，只支持 `response_type=code`、`response_mode=query`；`prompt` 支持 `none`、`login`、`consent`、`select_account`（已有会话时跳转 `/sso?mode=select` 由用户选择「继续使用此账号」或「使用其他账号」（后者退出当前 SSO 会话后重新登录），确认后去掉 `select_account` 回到授权端点） |
| `POST /oidc/token` | `authorization_code`、`refresh_token` 两种 grant |
| `GET /oidc/userinfo` | 用户信息 |
| `POST /oidc/revoke` | 撤销刷新令牌（RFC 7009） |
| `POST /oidc/introspect` | 仅机密客户端可用（RFC 7662），供工作台实时核验 |
| `GET /oidc/logout` | RP 发起的退出，`post_logout_redirect_uri` 精确匹配 |

明确不支持：implicit、hybrid、password grant、client credentials、动态客户端注册、`request` / `request_uri` 参数。

### 5.2 客户端

客户端只能由管理面板登记，固定以下几类：

| 客户端 | 类型 | 认证 | 允许租户 | 同意页 |
| --- | --- | --- | --- | --- |
| `codaWorkbench` | 机密 | `client_secret_basic` | 全部 | 无（自有） |
| `codaDesktop` | 公开 | 无密钥，PKCE | 全部 | 无（自有） |
| `newApiSiteA` / `newApiSiteB` | 机密 | `client_secret_basic` | 仅 `coda` | 首次授权需同意，记录同意范围 |

- 所有客户端强制 PKCE `S256`，强制 `state`；请求 `openid` 时强制 `nonce`。
- `redirect_uri` 与 `client_id` 在数据库中绑定并逐字精确匹配；`POST /oidc/token` 必须传入与 `GET /oidc/authorize` 完全一致的 `redirect_uri` 与 `client_id`。只有公开原生客户端允许 `http://127.0.0.1:{任意端口}/oidc/callback`（RFC 8252，仅端口可变，禁用 `localhost` 主机名）。
- 客户端密钥只存哈希，创建时显示一次。
- 授权页面配套的 `/api/sso/oidc/info` 与 `/api/sso/oidc/consent` 只接受 SSO Cookie 页面会话；即使 Bearer 的工作台受众、scope 和会话有效，也返回 403 `cookie_session_required`，不能用 API 访问令牌代替用户同意并签发新的授权。

### 5.3 授权码与令牌

| 令牌 | 形式 | 有效期 | 规则 |
| --- | --- | --- | --- |
| 授权码 | 随机 32 字节，只存哈希 | 60 秒 | 一次性；在单个 PostgreSQL 事务内 `SELECT … FOR UPDATE` 核销，重复使用时在同一事务内撤销由它签发的全部令牌与 `sid` 并提交后再返回 `400 invalid_grant` |
| ID Token | JWT ES256（`typ="JWT"`） | 5 分钟 | 只用于登录结果，不得作为 API 凭据 |
| Access Token | JWT ES256（`typ="at+jwt"`），含 `iss`、`sub`、`sid`、`tenant`、`aud`、`azp`、`scope`、`jti`、`iat`、`nbf`、`exp` | 5 分钟 | `aud` 按目标资源严格区分：`codaGateway`、`codaWorkbench` 或 `oidcUserinfo` |
| Refresh Token | 随机 32 字节，只存哈希 | coda：空闲 30 天、绝对 90 天；站点租户：不超过上游凭据期限且最长 7 天 | 每次使用必须在单个 PostgreSQL 事务内对令牌族 `SELECT … FOR UPDATE` 原子轮换：将旧令牌标为 `consumed` 并写入新令牌；若检测到已 `consumed`/`revoked` 的旧令牌被重用，在同一事务内将该 `familyId` 全部令牌及关联 `sid` 标为 `revoked` 并提交事务，然后返回 `400 invalid_grant` |

- 签名密钥使用 ES256，私钥密封存库；轮换时新公钥先发布到 JWKS，再开始签发；旧公钥保留到其签发的令牌全部过期。
- JWT 验签硬性约束：只接受 `alg="ES256"` 且 `kid` 命中当前有效 JWKS，显式拒绝 `alg="none"` 或其他算法；逐项校验 `iss === "${CODA_SSO_ORIGIN}/oidc"`、`typ`、`aud`、`azp`、`scope`、`tenant`、`sid`、`exp`、`nbf`、`iat`（时钟偏移上限 30 秒）。
- Scope 与 Audience 绑定：
  - `codaWorkbench` 客户端分别获取 `aud="codaWorkbench"`（含 `coda.workbench`）与 `aud="codaGateway"`（含 `coda.gateway`）的 Access Token；每枚令牌只对应一个受众。BFF 使用同一会话队列串行轮换刷新令牌，网关令牌仅保存在服务端。
  - `codaDesktop` 客户端按请求签发 `aud="codaGateway"`（含 `coda.gateway`）或 `aud="codaWorkbench"`（含 `coda.workbench`）的 Access Token，不签发跨资源通配令牌。
  - `newApiSiteA` / `newApiSiteB` 客户端只允许 `coda` 租户用户授权，Scope 仅限 `openid profile email`，签发的 Access Token 固定 `aud="oidcUserinfo"`、`tenant="coda"`，**只能**调用 `GET /oidc/userinfo`（同时要求 `scope` 含 `openid` 且 `sid` 在库中有效），被 `/v1/*` 与工作台一律拒绝。
- `userinfo` 与 ID Token 声明：`sub`、`tenant`、`email`、`email_verified`、`preferred_username`、`name`。给 NewAPI 的 `sub` 是 coda 用户内部 UUID，字段以站点实际版本验证为准。
- 签名材料（公钥 JWKS、`KeyObject`、签名私钥）进程内缓存不超过 30 秒，遇到未知 kid 时在冷却后强制刷新；不缓存会话、用户、客户端或权益状态。

### 5.4 实时校验（计费安全底线）

- **所有模型调用只能经过模型网关（`/v1/*`、`/v1beta/*`）**。网关对每个请求实时查库，确认 `sid` 有效、用户状态正常、模型与路由策略均在授权范围内，并完成积分预扣；不使用缓存结果放行计费请求。退出、改密、封禁、令牌族撤销后，下一请求立即被拒绝。
- 站点租户每个网关请求实时并行读取用户资料、可用模型、定价与分组上限（非伙伴凭据读 `/api/user/{self,models}`、`/api/pricing`、`/api/user/self/groups`；`pts_` 伙伴会话经 S2S 签名读 `/api/partner/coda/v1/models/{self,user-models,pricing,groups}`，4 项授权输入绝不缓存；仅非授权输入的分组级端点声明 `/models/endpoints` 按会话摘要进程内缓存 60 秒、上限 512 项，仅明确 404 时回退模型级声明并短缓存；401、429、5xx、无效响应及签名错误按协议失败且不写负缓存；分组开放上限统一读取 `coda_usable_groups`，AITREEZ 已移除旧字段 `toneagent_usable_groups`）。
- 工作台：只读请求可本地验证 JWT 签名、`aud`、`exp`（最长 5 分钟滞后）；写请求必须调用 `/oidc/introspect` 实时核验。
- 桌面不持有任何上游 Key 或站点会话，也就不存在绕过 SSO 计费的直连路径。
- ACT：首期不做 DPoP 发送方绑定，靠 5 分钟访问令牌加刷新令牌轮换与重用检测控制泄露窗口；以后升级为桌面客户端 DPoP（RFC 9449）。

### 5.5 SSO 会话与退出

- SSO 页面会话 `__Host-codaSso` 最长 7 天；到期 Cookie 只返回 401，不延长期限，也不因此撤销 coda 用户尚有效的 OIDC 刷新族。会话内的上游凭据（站点租户）按现有规则刷新，刷新结果未知时删除会话。
- coda Bearer 身份读取与 Cookie 会话独立：每次实时核对签发客户端、用户状态、租户、`sid`、密封凭据的认证版本；带离线刷新的 Access Token 绑定 `familyId`，要求对应客户端的刷新族仍有未失效、未作废且未超过空闲/绝对期限的活跃令牌。请求上下文使用 Access Token 的有效期，不写回 Cookie 会话期限。后台只保留仍被有效刷新族引用的过期页面会话。
- 退出撤销 `sid` 及其全部刷新令牌，站点租户同时尝试撤销上游会话，并如实返回 `upstreamSignedOut`。
- 普通 401 不清除 Cookie，只有显式退出才清除（沿用现有规则）。

## 6. 积分与计费（仅 coda 租户）

- **计量单位**：1 积分 = 1 美元 = 1 人民币 = 500000 quota（AITREEZ 自定义货币也是积分，两边完全一致）。账本类 `BIGINT` 列（`wallets.balance`、`pointLots.available`、`pointHoldLots.points`、`holds.heldPoints` / `settledPoints`、`ledger.delta` / `balanceAfter`、`usage.pointsCharged` / `platformSubsidyPoints`，以及 `modelPrices.inputPointsPer1m` / `outputPointsPer1m` / `pointsPerCall`）统一存最小整数单位 quota，PostgreSQL 函数 `ssoExpireUserAvailablePoints` 与触发器 `ssoSyncPointLotsFromLedger` 的整数运算保持原子一致；不允许负余额。所有面向用户与管理员的接口响应（余额、账本流水、用量扣费、模型价格摘要、人工调账、权益 `quota.remaining`）一律为积分，即 `quota ÷ 500000`，由 `formatQuotaToPoints` 以 `quota × 2 ÷ 10^6` 的 BigInt 定点运算得到最多 6 位小数的十进制字符串（去除末尾多余的 0 与小数点，不使用浮点）。充值套餐、订单 `points`、注册赠送、汇率（每元多少积分，默认 1）在管理面板与配置中均以积分计，入账时乘 `quotaPerPoint = 500000n` 写入 quota 列；管理员调账 `delta` 接受非零整数或最多 6 位小数的积分字符串（`parsePointsToQuota`，第 6 位小数为奇数即半个 quota 时拒绝）。配置变更只影响之后的订单与调用。
- 表与视图：`wallets`（余额缓存）、`ledger`（只追加，类型为 `recharge` / `hold` / `settle` / `release` / `adjust` / `gift` / `expire`）、`holds`、`usage`、`modelPrices`、`channels`、`channelCatalogs`（含只读端点声明视图 `channelModelEndpoints`）、`billingGroups`、`modelBillingGroups`、`pricingSyncState`，以及路由策略与站点配置表 `routeGroupPolicies`、`routeGroupModelPolicies`、`siteGroups`、`siteGroupModels`、`siteUsableGroups`（站点上限观察记录，`m044`）、`siteModelDeclarations`、`upstreamSiteSettings`。
- 余额变化必须与对应账本记录在同一事务内写入，并对钱包 `SELECT … FOR UPDATE`；账本不更新、不删除，更正只能追加反向记录。预扣同时减少钱包余额和批次可用额，因此到期清理后的不变量是 `wallets.balance = SUM(pointLots.available)`；在途 `holds.heldPoints` 与对应 `pointHoldLots.points` 单独核对，不再从可用余额重复扣除。`m028FixPointLotReconciliation.sql` 修正 m026 的函数，不改写历史迁移或账务数据。
- 定价分为三个独立层次：`channelCatalogs` 按上游渠道保存完整目录，`modelPrices` 从全局绑定的一个上游同步基础价格，`billingGroups` 保存 SSO 自有倍率与单一上游分组映射。同一模型可同时属于多个本地分组（归属记录在 `modelBillingGroups`），用户按分组条目选择，实际计费为「基础价格 × 本地分组倍率 × 分组倍率折扣 × pointsPerUsd」（折扣见 §7「分组定价管理」，未打折即 ×1）；上游分组倍率仅作参考，不再次参与 Coda 扣费。价格来源与路由来源可以不同，但两者必须包含同一个 `modelId`。文本按输入、输出 token 计价，**所有 Token 模型价格统一按每 1M（百万）Token 展示与存储**；上游按次（`quota_type=1`）与非文本媒体模型按次计价；新请求不使用手动整数价格、手动锁定、按秒或按规格定价。**真实价格以 AITREEZ 计费表达式为准**：`/api/pricing` 中 `billing_mode="tiered_expr"` 的模型，价格取自 `billing_expr`（`tier("standard"|"base", p * X + c * Y + cr * Z + cc * W …)` 的系数即 USD/1M Token，`fixed(x)` 为 USD/次），其 `model_ratio`（常为 37.5）、`completion_ratio` 只是未配置的兜底占位，不参与计价、不记为价格依据；未配置表达式的模型按 `model_ratio × 2`（USD/1M 输入）、`× completion_ratio`（输出）、`× cache_ratio` / `create_cache_ratio`（缓存读写，仅上游配置时）折算为等价表达式，与上游一致。没有 `billing_expr` 的模型，`model_ratio`（包括 37.5）就是有效价格，如 `minimax-m3.1-flash`、`kimi-k2.8`；37.5 占位只在 `tiered_expr` 模型上被忽略。**任务用量表达式**（视频等异步任务的 `u("seconds")`、`u("requests")`、`u("resolution")`，如 `tier("base", u("seconds") * 0.3)`、`u("resolution") == "480p" ? tier("480p", u("requests") * 2.44) : tier("720p", u("requests") * 3.66)`）与上游同一语义：表达式结果直接是美元（不除 1e6），`quota = round(表达式 × 500000 × groupRatio)`，非零费用至少 1 quota，再乘 `pointsPerUsd`。同步时这类模型记为 `perCall`、`pricingBillingExpr` 保存原表达式、`pricingPerCallText` 为空；预扣按请求的时长（`duration`/`seconds`）、次数与分辨率求值并冻结到价格快照（`requestedDurationSeconds`、`requestedCount`、`requestedResolution`）；结算与上游「完成时以实测值覆盖提交值」一致：任务结果带回有效时长时按实际时长重算，否则沿用提交时长，分辨率与次数沿用快照，结算额不超过预扣（超出部分记平台补贴）。表达式用到 `u("seconds")` 而请求缺少时长、用到 `u("resolution")` 而缺少分辨率时直接返回 400，不预扣。只支持上游可视化编辑器的规范形状（常数 + 用量 × 单价、按分辨率三元分档）：同步时逐个分辨率档按若干时长、次数取值核对线性，其他用量键、探测到的非线性、负价或零价逐模型记为 `unsupported`；预扣求得非正费用时拒绝请求（403），不放行零价任务。ACT：线性只按探测点核对，探测点之外才变化的分支写法不能完全排除，上游改用这类写法时需扩展为按语法树限定。`tiered_expr` 模型的表达式无法解析时（`param()`、`header()`、`has()`、图片或音频分项等）一律记为 `unsupported`，不再回退到 `model_ratio`（37.5 占位）或 `model_price` 折算，避免把占位值当价格。`quota_type=0` 的非文本媒体模型（`seedream-v5-pro`、`music-speech-2`、`music-v6-inspire-2`、`music-v6mini-inspire-2`、`music-v6wild-inspire-2`）按次计价，每次 USD 为 `model_ratio ÷ 500`（37.5 → 0.075 积分/次，再乘 groupRatio）；仅在缺少有效价格或倍率时逐模型记录原因并标记 `unsupported`。所有价格统一以「积分」展示（1 积分 = 1 美元 = 1 人民币 = 500000 quota），含 siteA/siteB 站点目录的价格单位。全局 `pointsPerUsd`（每 1 美元上游费用折算的积分数）默认且标准值为 `1`（1 积分 = 1 美元 = 500000 quota，与 AITREEZ `QuotaPerUnit` 一致，可配置范围 1～1000000000），用它将上游 USD 价格换算为内部精确积分费率（`pricingInputPer1mText`、`pricingOutputPer1mText`、`pricingPerCallText`，基础档价格，单位为积分/1M Token 或积分/次）并持久化计费表达式 `pricingBillingExpr`，预扣时一并写入 `holds.priceSnapshot.exactPricing`（含预扣时刻，时段规则沿用该时刻）。新快照明确写入 `rateUnit:"points"`，精确费率始终按积分换算 quota，不再按 `pointsPerUsd` 的数值推断单位；缺少该标记的历史快照保留原结算语义，不批量重写。**结算使用上游基础表达式与 SSO 本地倍率**：以下 `groupRatio` 均指本地 `billingGroups.ratio`。网关从上游 `usage` 读取 `prompt_tokens`、`completion_tokens`、`prompt_tokens_details.cached_tokens`（缓存读，兼容 `prompt_cache_hit_tokens`）、缓存写入（`cached_creation_tokens` / `cache_write_tokens` / `cache_creation_tokens` / `cache_creation_input_tokens` 取最大）与 `claude_cache_creation_1_h_tokens`，按上游 `BuildTieredTokenParams`（OpenAI 语义）得到 `p`（表达式单独计价的缓存分项从 `p` 中扣除，下限 0）、`c`、`len`（完整输入长度，用于长上下文分档）、`cr`、`cc`、`cc1h`，求值后 `quota = round(表达式 ÷ 1e6 × 500000 × groupRatio)`（半值远离零，非零费率的有用量请求至少 1 quota），再乘 `pointsPerUsd` 得到内部 quota；按次模型 `quota = round(单价 × 500000 × groupRatio × 次数)`。表达式求值器在 `packages/identity/src/billingExpr.ts`，仅支持定价所需语法（四则、比较、逻辑、三元、`tier`、`fixed`、`max`/`min`/`abs`/`ceil`/`floor`、`hour`/`minute`/`weekday`/`month`/`day`，以及任务用量 `u("seconds"|"requests"|"resolution")`），与上游同为 float64 计算。上限：缓存分项按 OpenAI 用量语义拆分，Claude 原生语义用量与 OpenRouter 反推缓存写入不支持；预扣仍按预估输入与最大输出的基础档估算，结算超出预扣的部分记为平台补贴（沿用既有规则）。面向用户的价格按 AITREEZ 定价页口径展示（基础价 × 分组倍率，单位 1M Token），实际扣费与之一致；任务用量模型在权益目录下发 `usagePrices`（各分辨率档的每秒、每次单价，不带 `callPrice`），客户端按档展示，并按所选时长与分辨率给出预计费用。
  - 预扣时快照基础价格、本地分组 ID、倍率及固定路由。预扣之后若绑定或凭据改变，尚未派发的请求拒绝发送并按既有未发送路径释放预扣；已派发的请求和异步任务继续使用原价格快照、原渠道及密封查询凭据，改价、模型下线或解绑来源不重算历史账单。`m025IndependentPricing.sql` 新增独立目录与分组定价字段，将旧 `synced`/`stale` 模型标为 `missing` 后按无分组倍率的基础价格重建，不改管理员保存的模型开关。升级时先停止旧网关，由 SSO 完成迁移后再启动同版本网关，避免旧网关把新的基础价格当作最终价格。旧 `categoryGroups`、`categoryGroupIds`、`defaultGroup`、`modelGroupOverrides` 与 `billingGroupSources` 只保留历史数据，不再参与新配置；旧分组仅在来源映射唯一且历史模型倍率全部有效、一致时迁入新字段并保留倍率；多映射、倍率缺失或不一致时不猜测取舍，须重新配置。旧手动价格、锁定、按秒及规格费率不参与新请求定价。图像请求的 `metadata` 和 `options` 不得包含数量、时长或其他计费控制字段；生成数量由顶层 `n` 决定，对外权益目录继续剥离内部 `specPricing`。
- 调用流程：
  1. 按请求上限估算并预扣，余额不足返回 402 `insufficient_points`，不转发上游。文本请求必须带 `max_tokens`（缺失时按模型上限补齐并据此预扣）。
  2. 文本：流结束按上游返回的真实 usage 结算，多退少补；补扣不超过预扣上限，超出部分记入平台成本，不形成负余额。流式请求中客户端断开时，网关继续读取上游至结束，以上游权威 usage 结算。
  3. 媒体与音乐：任务到达终态时结算；明确失败全额释放；结果未知时保持预扣，由对账任务只查询，不重发。同步文本、图片、语音结果未知时保持预扣，`reconcileReason` 为 `sync_dispatch_unknown`、`sync_upstream_5xx`、`sync_stream_incomplete`、`sync_response_invalid` 之一；结果未知且不在自动对账中的记录由管理员人工处置（释放或按预扣扣费），处置写入 `adminAudit`。同步文本、图片预扣后进程中断（跳过 catch/finally）时，孤儿记录 3 分钟后由对账任务归入 `sync_dispatch_unknown`；此前已写成 `missing_task_metadata` 的文本、图片记录同样可人工处置。语音无法从记录区分同步与异步，孤儿记录仍按异步提交未知处理，创建 10 分钟后只允许释放。
  - 异步媒体提交边界：派发前在同一事务中锁定并复核渠道启用状态、地址、模型及密封 Key，写入预派发元数据与完整 `pending_submission` 租约；渠道已变化或用量已终结时不发送请求。上游返回任务 ID 后只绑定未结束用量，绑定失败返回 409 并记录关联 ID，不伪报排队成功。HTTP 状态本身不是未收费证据；只有可信上游明确 `no_charge=true` 且不存在幂等冲突时才释放预扣。408、409、429、5xx 等缺少确证的错误、传输中断、无效响应或缺少任务 ID 均保留 `unknown` 与预扣，不重发。错误日志和收据只保存状态、错误码、关联 ID 及本地固定说明，不透传任意上游错误文本。
  - 可信证据缺口（经 上游站点 `a909af133` 源码核实）：上游任务提交接受 `Idempotency-Key`（24 小时内同键同体返回同一任务、不重复计费），但按幂等键反查（`GET /api/partner/coda/v1/tasks?idempotency_key=`）与 `no_charge` 标记只对伙伴会话开放，渠道 API Key 调用方没有只查不重发的查询或无扣费证明；用同键重放在首次未建任务时会新建并计费，因此不作为探测手段。网关发往上游的 `Idempotency-Key` 为每次预扣唯一的 usageId（上游按渠道账号而非 SSO 用户划分幂等键），`X-Request-Id` 仍为客户端 `requestId`。上述提交未知记录没有自动对账可结束的路径，保持 `unknown`；只有在取得上游可信证据（上游无该任务且已退款）后，管理员才可人工释放原预扣（不按上游退款额另行计算），这是最后手段，不是正常结算路径。该类记录不提供「按预扣扣费」：没有绑定的上游任务就没有可交付产物，也无法按实际用量结算。为避免与仍在进行的提交或派发租约竞争，记录创建 10 分钟后才可处置。
  - 人工处置可重试：同一处置重复提交返回 `alreadyApplied` 且不再改动钱包、预扣与账本（审计记录标注 `alreadyApplied`）；其他已结束或仍在自动对账的状态返回 409 `usage_not_resolvable`。所有释放与结算都经同一 `settleRequestInTx`：锁用户、钱包、预扣与用量行，预扣非 `held` 或用量已终态时不再变更，终态不会回退。
  - 视频预扣的价格快照额外记录 `requested`（网关从实际转发体提取的分辨率与输入素材类型），仅用于审计核对，不参与计价分支。
  4. 请求以 `requestId` 幂等（同用户唯一），重复请求返回原记录，不重复预扣。
- Coda 新语音与音乐请求仅使用来源提供的受支持按次价格（上游 `model_price` 或 `fixed(x)` 单价 × groupRatio）；音乐网关（`/v1/music/tasks`）固定按次（`perCall`）计费。管理员不能为模型另设价格或计费模式。异步音频上游返回成功时，必须先取得有效音频内容地址或已校验的 audio 产物；audio 产物地址统一映射为 `audio_url` 供语音调用方读取。没有音频结果时保留 `unknown` 与预扣，标记 `missing_audio_result` 并在 60 秒后只查询原任务，对外返回 503，不成功扣费也不重发生成。
- 积分有效期：正数入账（注册赠送、充值、管理员正数调账）写入 `pointLots` 批次；充值订单在创建时快照当前 `expiryDays`（`1..3650` 天或 `null` 长期有效）并在套餐与订单视图中展示，入账时按订单快照自到账时刻起算到期时间。预扣按最早到期优先（`expiresAt ASC NULLS LAST`）占用未过期批次并记录在 `pointHoldLots`；预扣期间占用份额不被后台到期任务清理，释放或结算退回原批次后再立即执行到期清理。任何正数入账均在钱包行锁下校验 `当前余额 + 在途预扣 + 本次入账 <= BIGINT 上限`，保证预扣释放永不溢出。
- 站点租户：不扣积分，只写 `usage` 审计记录。

### 6.1 DeepSeek 限时活动（已下线）

- 2026-11-12 下线：迁移 `m039RemoveDeepseekPromo` 删除 `deepseekPromoConfig`、`siteCodaLinks`、`siteRebates` 及返利扫描索引 `usageSiteSucceededTextCreatedIdx`（网关对活动配置的列授权随表删除）；管理后台「DeepSeek 活动」页、账户概览返利卡片与 `/api/sso/account/siteRebate/*`、每 60 秒的返利对账任务、Coda 指定模型的活动折扣以及桌面端「关联 Coda 账号领返利」入口一并移除。`siteA`/`siteB` 用户与 `coda` 账号之间不再存在任何关联，三个租户完全隔离。
- Coda 实付分组倍率只乘分组自身折扣（§7「分组定价管理」）。已发放的活动赠分保留在账本（`type='gift'`、`referenceType='siteRebate'`，钱包流水显示「活动返利」）、积分批次与钱包余额中，不回收；历史预扣快照中的 `promoDiscountBps` 只作审计，结算仍按快照 `groupRatio`。
- 网关在三租户派发时向 `usage.telemetry` 补充 `groupKey`、`policyRevision`、`endpointType`（站点请求另含 `upstreamModelId`、`subscriptionOnly`、`evaluatedAtMs` 与 `pricing` 详情；coda 结算时记录 `cacheCreation1hTokens`），供用量日志展示。

## 7. `/v1` 模型网关

- 接口形状遵循 `@coda/providers/compat` 与 OpenAI 兼容约定；桌面、DSH 与工作台统一使用 `baseUrl = ${CODA_SSO_ORIGIN}/v1`，凭据为 SSO Access Token（`aud=codaGateway`，scope 含 `coda.gateway`）。
- 路由：
  - coda 租户：按用户所选分组条目固定转发到 `billingGroups.sourceChannelId + upstreamGroupId`，不在渠道池中按权重挑选或自动换组。权益为模型的每个所属分组各列一条：主分组（`modelPrices.billingGroupId`，首次归属时取最早创建的所属分组，此后固定不改指）沿用模型 ID，其余分组条目 ID 为 `<模型 ID>@<分组 UUID>`，并在元数据中登记 `upstreamModelId` 与分组名称；分组改名不改变条目 ID。主分组不再包含该模型时裸模型 ID 失效、不换到其他分组，用户须改选其他分组条目，主分组重新包含后恢复。真实模型 ID 本身形如 `<ID>@<UUID>` 的不列入 Coda 权益，计费与网关对这种形式一律按分组条目解析。客户端仍只提交 `modelId`（即条目 ID），不能另传倍率、渠道或上游分组；预扣解析条目、核对模型确属该分组（`modelBillingGroups`），快照记录真实模型与所选分组，网关发往上游前换回真实模型 ID。所有 Coda 账号共用 SSO 本地分组倍率。
    - **上游模型渠道**：只用 Access Token 添加；换上游地址须重新提供令牌，编辑留空保留原令牌。不手填 API Key 或模型列表，也不配置权重和优先级。SSO 经 NewAPI `/api/user/self`、`/api/user/models`、`/api/pricing` 与 `/api/user/self/groups` 拉取该凭据可见的完整分组、模型、基础价格及能力；每个渠道以 UUID 固定关联 `channelCatalogs` 中的一份目录快照，不为每个上游动态建 SQL 表。目录包含不受支持模型的原因以及 auto/订阅分组标记，不能因为本地未选分组而丢失上游条目。
    - **固定组调用凭据**：SSO 用渠道 Access Token 查找或签发固定上游分组的调用密钥，密封保存在 `billingGroups.sealedApiKey`。该密钥须无模型限制、无到期时间、无限额且禁止跨组重试；无法取得时明确记录失败，不能修改其他分组正在使用的令牌来凑数。网关只读取这份密封调用密钥，仍无权读取 `channels.sealedAccessToken`；API 响应和日志均不暴露凭据。
    - **分组定价管理**：每组有稳定 UUID、名称和独立正倍率，且只绑定一个上游渠道及其一个真实分组。分组内模型集合来自该上游目录，按 `modelId` 对应基础价格表。除分组名称不能重复（不区分大小写，重复返回 409）外不加限制：不同分组可以包含相同模型、绑定不同或相同的上游渠道与分组，每组单独签发调用密钥；同一模型在各分组下各成一条可选条目，按各自上游与倍率计费，不在分组之间自动切换。后台刷新按目录重算 `modelBillingGroups`，主分组只在从未指定时补上；模型只要有一个所属分组可用即可调用，全部不可用时 `billingGroupReason` 记录主分组的原因。旧 `conflictModelIds` 列保留但不再写入。上游分组改名或消失后保留原本地分组 ID，标记映射失效，等待管理员重新选择。
    - **删除分组**：分组编辑弹窗「删除分组」经二次确认后提交 `{ action: "delete", id }`（section 仍为 `groups`），在 `ssoAdmin:write` 锁内按 channels → channelCatalogs → billingGroups 顺序加锁后删行并重算归属，写管理审计（`beforeSummary` 为原名称、倍率、折扣与映射，`afterSummary` 为空）。`modelBillingGroups` 级联删除；删除前先把以它为主分组的模型标记 `modelPrices."primaryGroupRetired" = true`（`m038ModelPrimaryGroupRetired`；网关代码不读取，网关角色经 `m023` 的表级 `SELECT` 可读不可写），外键随后把主分组置空，重算对已标记的模型不再补主分组：裸模型 ID 永久失效，用户须改选该模型的其他分组条目（预扣只对裸 ID 要求主分组，分组条目照常按归属核对），没有其他分组的模型不可用；即使之后新分组覆盖该模型也不补位，只有从未指定过（未标记）的模型才取最早创建的所属分组。未派发的预扣在网关核对路由时拒绝并释放，已派发请求与异步任务按快照及任务内凭据结算。分组正在签发密钥（进程内标记或租约未过期）返回 409，分组不存在返回 404。上游站点为该分组签发的密钥不删除（与换绑一致），需要时在上游控制台清理。限制：后台没有手动指定主分组的入口，被标记模型的裸 ID 不能恢复；模型行被价格同步删除重建时标记随之重置，按新模型处理。
    - **分组倍率折扣**（`m037BillingGroupDiscount`）：每组另有 `billingGroups.discountBps`（1–10000 的整数基点，10000 为原价、8000 为八折，迁移前已有分组默认原价），在分组编辑弹窗「倍率折扣（基点）」中填写，保存写管理审计（`discountBps` 前后值）；保存请求省略该字段时保留原值，不重置。Coda 实付倍率 = `ratio × discountBps ÷ 10000`，由 `@coda/billing` 的 `resolveCodaGroupRatio` 以 BigInt 十进制定点计算，权益展示与预扣共用。改折扣不换绑、不重签分组密钥，只影响之后的预扣，在途请求按原快照结算。打折时预扣快照 `exactPricing` 记 `groupRatio`（折后）、`groupDiscountBps` 与 `originalGroupRatio`（折前），权益 `pricing` 带 `originalGroupRatio`，桌面、安卓与线上 Web 的模型列表行内先划线显示原倍率、再显示折后倍率（`modelPopover.vue`）。网关角色只获授该列 `SELECT`。分组列表「计费倍率」列显示如「×0.2 · 八折 → ×0.16」；模型定价页的分组倍率仍为折扣前本地倍率。
    - 新建渠道自动同步；每个有效上游目录独立按 30 分钟刷新，也可点击「刷新目录」。价格来源绑定和「立即同步」从所选目录更新全部基础价格，不再按分类勾选分组。网络或上游暂时故障只有在同一凭据版本已有成功快照时才允许 `stale`；401/403 或账号停用标记 `sourceInvalid` 并阻止新调用。首次同步失败、模型已消失、不受支持或分组失效均不能回退为免费调用、旧手动价格或其他来源。单个渠道失败不阻止其他渠道刷新。
    - **基础价格与实际扣费**：`modelPrices` 的整数费率列存未乘分组倍率的 quota/1M Token 或 quota/次，精确文本列存基础积分价，`pricingGroupRatio` 固定为 1。预扣时实时读取 `billingGroups.ratio` 与 `discountBps`，Token 表达式以折后倍率求值，按次及精确费率文本只乘一次折后倍率；随后按 `holds.priceSnapshot.exactPricing` 结算，不重读当前分组价格。Coda 权益 `modelMetadata.category`、`group` 与 `groups` 统一使用 `billingGroups.label`，使桌面聊天、工作台节点及媒体模型列表都按「分组定价管理」中的本地名称分组；上游 `pricingCategory` 仅保留用于管理与价格来源记录，不再覆盖客户端分组标题。分组倍率取本地 `billingGroups.ratio`，基础 `tokenPrices` / `callPrice` 已含 `pointsPerUsd`，客户端按「基础价 × 折后本地倍率」展示实付价。结算备注继续为 `结算:<modelId>:实扣<积分>积分`。已有每千 Token 快照、没有 `exactPricing` 的快照，以及未标记 `rateUnit` 且 `pointsPerUsd >= 100000` 的历史换算语义均保持原样；新快照使用显式积分单位，本次不再次转换钱包或账本。siteA/siteB 仍由各自站点定价和结算。
    - 仍不支持的情况：非文本媒体模型缺少有效价格或倍率、未知 `quota_type`、`auto` 动态路由伪分组、订阅专属分组、基础价格为零或非正数（Token 模型要求输入、输出单价均为正，按次模型要求单价为正）、缺失分组倍率、不符合本地 `modelId`/`label`/`specs` 规范的模型；逐模型记录原因，不因单条非法模型导致整批同步回滚。
    - ACT：基础价格继续使用现有表达式解析与媒体按次折算能力，支持范围见 §6。`display_currency` 只是上游展示符号，不改计费基准；按秒、按次、按分辨率的任务用量表达式按请求求值，其他无法求值的表达式标为不支持，不回退占位价格。独立本地倍率只决定 Coda 售价，不承诺与路由上游的成本一致。
    - **模型定价管理**仅提供已有 `coda` 模型的名称、启停、最大输出 Token、能力规格与文本模型首选协议编辑，不能手建模型价格或锁定手动价格。模型级首选协议存于 `specs.preferredProtocol`（自动 / Responses / Chat Completions，缺省为自动），作为最低优先级默认值参与两阶段策略首选端点合成（优先级：`分组 preferredEndpoint > coda 模型 specs.preferredProtocol`，不在合成后有效端点集合内时自动丢弃），最终合成出的 `preferredEndpoint` 与派生 `preferredProtocol` 统一下发给三租户客户端（桌面端、Web 工作台与 DSH 先尝试首选协议，回退严格限制在合成后的 `supportedProtocols` 内；唯一文本端点自动成为首选，仅声明 Responses 时不再尝试 Chat。30 分钟探测缓存只记录确认不支持的协议，不压过首选协议；桌面 Agent 后台调用目录有 30 秒缓存，页面目录在打开模型选择或窗口回到前台时热刷新，已运行的 DSH 需刷新模型才载入新设置）。上游端点类型兼容短横线与下划线写法（如 `openai-response`、`openai_responses`）。协议声明按条目来源取值：同一模型的各本地分组条目优先使用该分组来源渠道目录中的声明（经视图 `channelModelEndpoints` 读取 `channelCatalogs.catalog.modelMetadata[模型]` 的两个声明字段），该渠道目录对此模型没有任何端点声明时，回落到价格同步写入的 `specs.supportedProtocols`，随后统一经两阶段分组路由策略（§7.1）合成最终 `supportedEndpoints`；`coda` 租户权益展示、网关校验与后台模型列表 `canRoute` 可用判定完全同源。Chat 与 Responses 客户端均设置 `supportsStrictMode=false`，省略工具定义中的 `strict` 字段但保留完整 JSON Schema，避免不支持该字段的上游适配器返回 400。自动同步保留管理员设置（含首选协议）；模型没有任何可用本地分组、固定组凭据、策略放行端点或可用上游时，仍展示管理诊断但拒绝新调用。模型页列出模型所属的全部本地分组及倍率，支持名称/ID搜索和按分组定价管理中的本地 UUID 筛选（任一所属分组命中即显示）。
    - 网络读取与固定组密钥获取在事务外执行，落库时在 `ssoAdmin:write` advisory 锁下核对来源版本、目录租约与渠道地址/凭据状态，阻止过期请求覆盖新配置。切换渠道地址或凭据时递增目录 `sourceRevision` 并失效旧分组凭据；网关核对 `billingGroups.credentialRevision` 与目录版本。管理员触发操作落库前再次检查活跃 Coda 管理员、邮箱、TOTP 和会话，身份已失效则拒绝写入，不降级成后台无审计操作。事务与预扣遵守一致的行锁顺序，异常时只释放本次持有的租约。
    - 管理界面移除旧分类多选分组弹层和渠道手选模型弹层。分组编辑依次选择上游渠道、该渠道已同步目录中的分组，再填写本地倍率；上游倍率仅显示为参考。全局价格来源的未保存草稿继续受保护，刷新或跨模块操作不得静默覆盖；保存失败保留输入。音乐模型继续只同步媒体类型与受支持按次基础价格，不要求 `specs.music`；音乐操作和参数能力仍由 APP 管理。
  - 站点租户：用 SSO 密封保存的该用户站点会话转发到所属站点（`pts_` 伙伴会话走 S2S 签名 + `X-Partner-Session`，其余凭据走 `Bearer`）；可用模型先经数据库 `siteModelDeclarations`（`enabled = false` 强制屏蔽）与 `upstreamSiteSettings.declaredModelsOnly`（白名单或开放列出）过滤，再按两阶段分组路由策略合成。
- coda 固定分组请求不自动换渠道。只有确定请求未发送（连接拒绝、DNS/TLS、白名单或私网拦截、配置变化或密钥解封失败）时才按未派发路径释放预扣。已收到上游 HTTP 响应时，401/403/429 也不能仅凭状态码推断未收费。
- 聊天请求只转发标准字段白名单；`service_tier`、`extra_body`、`modalities`、`audio`、`web_search_options`、`prediction` 返回 400；图片与语音请求的 `service_tier`、`extra_body` 返回 400。上游 401/403/429 分别映射为 401 `invalid_api_key`、403 `upstream_forbidden`、429 `rate_limited`，其他 4xx 为 400 `upstream_rejected`，5xx 为 503 `upstream_error`（上游明确返回 5xx 属于上游不可用；502 只用于上游响应无法解析，Cloudflare 还会把源站 502/504 换成自己的错误页，客户端看不到网关文案）。
- **模型网关协议入口与 19 种端点词表**：`@coda/identity/endpoints` 维护与 NewAPI 对齐并带 Coda 扩展的 **10 个端点族、19 种 `EndpointType` 词表**：文本族 `text`（`openai` → `POST /v1/chat/completions`、`openai-response` → `POST /v1/responses`、`openai-response-compact` → `POST /v1/responses/compact`、`openai-completion` → `POST /v1/completions` 限 `n=1`、`anthropic` → `POST /v1/messages` 与 `/v1/messages/count_tokens`、`gemini` → `POST /v1beta/models/{model}:generateContent` / `:streamGenerateContent?alt=sse` / `:countTokens`，其中除 `openai-response-compact` 外的 5 种可设为文本 `preferredEndpoint`；条目 ID 中的 `@` 在 Gemini 路径里须编码为 `%40`）、向量族 `embedding`（`embeddings` → `POST /v1/embeddings`、`gemini-embedding` → `:embedContent` / `:batchEmbedContents`）、重排族 `rerank`（`jina-rerank` → `POST /v1/rerank`）、图片族 `image`（`image-generation` → `POST /v1/images/generations`、`image-edit` → `POST /v1/images/edits` multipart）、语音合成族 `speech`（`audio-speech` → `POST /v1/audio/speech`、`/v1/tts/create`、`/v1/tts/getAudioStatus`）、语音识别族 `stt`（`audio-transcription` → `POST /v1/audio/transcriptions` multipart、`audio-translation` → `POST /v1/audio/translations` multipart）、音频生成族 `audioGeneration`（`audio-generation` → `/v1/audio/generations`）、视频族 `video`（`openai-video` → `/v1/videos`、`video-generation` → `/v1/video/generations`）、音乐族 `music`（`music` → `/v1/music/tasks` 转发上游 `/music/v1/tasks`）与审核族 `moderation`（`moderation` → `POST /v1/moderations`）。客户端令牌一律为 Coda 访问令牌：Bearer 通用，Anthropic 入口另认 `x-api-key`，Gemini 入口另认 `x-goog-api-key` 与 `?key=`（优先用 `x-goog-api-key`，因 `?key=` 会进入反向代理访问日志）。模型列表 `GET /v1/models` 默认 OpenAI 格式，带 `anthropic-version` 返回 Anthropic 格式，`GET /v1beta/models` 返回 Gemini 格式。端点校验在预扣前 `precheckEndpoint` 与派发时 `dispatchUpstream` 各执行一次：当条目未被策略显式约束（`endpointConstrained=false`）时，请求端点所属族在声明中有值则必须命中声明或由 4 条基础端点推出（`openai → openai-completion`、`gemini → gemini-embedding`、`image-generation → image-edit`、`openai-video → video-generation`；仅声明 `embeddings` 不自动推出 `gemini-embedding`，需用策略 `override` 补声明），该族无声明时按模型媒体类型放行；一旦分组设为自定义端点（`override`，库内旧的 `restrict` 同样）（`endpointConstrained=true`），严格按合成后的精确集合校验。不支持的端点一律返回 400 `endpoint_not_supported`（`no_charge: true`、`X-Coda-No-Charge: true`），不预扣、不占用 `requestId`。Chat 与 Responses 另按固定白名单转发会话跟踪头（`session_id`、`session-id`、`x-session-id`、`x-conversation-id`、`thread-id`、`thread_id`、`x-thread-id`、`x-client-request-id`），值须为不超过 256 字符的可见 ASCII；Coda 自有 `x-coda-session-id` 在缺少其他会话头时映射为标准 `session_id`，不透传该自有头。请求按白名单字段转发；coda 租户拒绝未计价的服务端工具（Anthropic `web_search` / `web_fetch` / `code_execution` / `mcp`、Gemini 非函数声明工具）、前缀白名单（`prompt-caching`、`extended-cache-ttl`、`interleaved-thinking`、`fine-grained-tool-streaming`、`token-efficient-tools`、`output-128k`）以外的 `anthropic-beta`（如 `context-1m`）、Gemini 非 `TEXT` `responseModalities` / `speechConfig` / `mediaResolution`，按 token 计费的语音识别只接受 `json` / `verbose_json` / `diarized_json` 返回格式（按派发前计费方式判断，派发前后后台恰改计费模式时文本格式结算返 502；上游返回时长用量时按预扣同口径估算结算并标注 `usageEstimated`）；站点租户由站点计费，上述参数原样透传。`count_tokens` / `countTokens` 不预扣、不计费：站点租户先完整转发上游，上游未开放（404/405/501）或 coda 租户时本地按约 3 字节/token 估算并返回 `X-Coda-Token-Estimate: true`。Anthropic 用量计费输入为 `input_tokens + cache_read + cache_creation`，缓存分项另计；Gemini 原生向量不返回用量，coda 租户按输入估算结算并标注 `usageEstimated`；流式响应头已发出后中途出错时直接断开连接，不补协议错误帧。不支持 WebSocket 类（Realtime、Responses WebSocket、Gemini Live）、Files / Batch / Fine-tuning / Assistants，以及 Gemini 非 `alt=sse` 流式与语音识别流式。
- 媒体任务 ID 由网关签发，映射到 `渠道 + 上游任务 ID`；查询与取消固定发往原渠道。渠道 Key、上游任务 ID 和站点凭据不返回给客户端；同步文本、图片和语音 JSON 响应也只返回已校验的结果字段，不原样透传上游响应对象。异步视频与音乐的首次提交返回 `queued`，客户端查询状态，由网关校验产物并确认成功结算后才返回成功；视频状态不含视频地址时先查询产物，音乐内联产物与产物列表统一校验类型、唯一标识及引用。无法确认产物时不重新提交。登记了渠道适配器的视频模型（见下文模型目录说明）在预扣前由适配器校验转发体：上游插件会静默忽略的字段（例如旧客户端发给 Flow2API 的 `first_frame_image`、`content`、`metadata`、`resolution`）直接返回 400，不预扣。渠道停用（`channels.enabled=false`）阻止该渠道上的新请求；新任务将当次固定分组调用 Key 密封保存，停用渠道、调整本地分组或后续轮换 Access Token 不改写已保存的查询凭据；早期未保存查询 Key 的记录仍按原渠道 ID 读取历史凭据。管理端没有删除渠道的入口，已有调用记录的渠道不允许修改上游地址。
- 已成功的视频和音乐任务查询与产物获取使用当前认证用户及租户，核对密封任务绑定后只查询原上游并重新校验临时地址；站点租户继续核对当前会话的 issuer 和 subject。不会再次结算或生成，上游查询失败不返回历史签名地址；音乐产物接口明确返回 404 或 405 时使用当前状态响应中经过校验的内联产物。通用请求记录不返回已绑定异步媒体任务的历史收据，重复提交返回任务标识供状态查询。已失败或取消的任务保持原终态，终态取消不转发上游。
- 生成结果可回传 Base64 或上游下载地址，网关不持久化媒体字节；同步图片同时提供 `POST /v1/images/generations`（JSON 文生图）与 `POST /v1/images/edits`（`multipart/form-data` 参考图与蒙版编辑：限制总请求体 50 MiB、单张图片 25 MiB、最多 16 张经文件魔数核验的 PNG/JPG/WebP 参考图与可选 PNG 蒙版，严格字段白名单，按每张素材 SHA-256 摘要参与 `requestHash` 幂等计算，并在发往上游前将分组条目 `model` 改写为真实模型 ID），未指定 `response_format` 时均向上游请求 `b64_json`。图片结果同时包含 Base64 和 URL 时，校验 Base64 的内容、格式与单文件 100 MiB 上限，只回传 Base64 与必要元数据，不采用附带 URL。仅有 URL 的结果必须命中精确配置的 HTTPS Origin 白名单，禁止包含用户名/密码凭据，禁止私网、loopback 与链路本地 IP 字面量，禁止重定向；站点租户使用 `CODA_CLOUD_DOWNLOAD_ORIGINS`，coda 租户另可配置渠道 `downloadOrigins`，不自动信任上游返回的域名。工作台如需保存，仍走其冻结的 S3 流程。
- 桌面异步视频、音频及音乐的 URL 产物在下载时查询 `GET /v1/requests/:requestId/downloadPolicy`。该接口实时验证网关访问令牌，只按当前用户查询成功的媒体 usage，核对租户及已密封任务的归属、模型和类型；返回请求与会话身份、任务类型及精确 HTTPS 来源，不接收客户端 URL，也不返回凭据或签名 URL。coda 任务使用完整绑定的原渠道下载来源与当前全局白名单；站点任务使用当前全局白名单。历史任务缺少完整来源时只使用当前全局白名单，无法确认异步音频任务归属时拒绝。桌面核对身份与任务后使用安全出站传输校验 DNS、阻断私网、禁止重定向，并限制 100 MiB 和 120 秒；失败保留原任务供查询恢复，不重新提交；账号切换（409）原样返回，其他失败在提示与本机日志中保留下载主机和具体原因（重定向、来源未获允许、超时、连接或 TLS 错误等），不记录下载地址的查询参数。下载由桌面本机直连产物主机（如 `aitreez.com`）。本机 TUN 代理（Clash/Mihomo/Surge）的 Fake-IP 模式会把域名解析到 `198.18.0.0/15`，因此桌面本机的出站（产物下载、SSO 账号请求与 DSH 网关请求）通过 `createSafeOutboundFetch` 的 `allowFakeIp` 选项放行该网段：仅限域名解析结果，IP 字面量仍拦截，仍强制 HTTPS 并按原域名校验证书；SSO 与云端工作台等服务端出站不开启该选项，`198.18.0.0/15` 仍按保留地址拦截。同步图片和直接返回的普通语音下载流程不变。
- 统一出站网络边界：SSO 对上游站点、模型渠道、Resend、Turnstile、Cap 与 EZpay 的所有出站请求均强制 HTTPS（仅非生产本机验证允许部分已显式配置的 loopback HTTP，Cap 服务地址始终强制公网 HTTPS 根地址）、`redirect: "error"`（严禁跟随重定向）、显式超时（认证/邮件/支付/人机验证/查询 15 秒，非流式模型生成 120 秒；`/v1/chat/completions` 流式文本生成采用 120 秒响应头等待、120 秒分块空闲超时与 600 秒总时长上限，`/v1/responses` 响应头等待为 360 秒（与 Nginx 对齐），分块空闲与总时长上限相同）、控制面 JSON 响应体上限 2 MiB（Cap siteverify 单独限制 64 KiB），并在记录日志或抛出异常前剥离所有上游凭据、渠道 Key、Cookie 与签名参数。`/v1/responses` 强制无状态 `store: false`，拒绝跨请求资源引用（`previous_response_id`、`conversation`、`item_reference`、`file_id`、远程多模态 URL 等）与未计价服务端内置工具，并在确认未扣费且端点不支持时返回带 `no_charge: true` 的 `endpoint_not_supported` 供客户端自适应回退。同步图片响应单独使用 `ceil(100 MiB / 3) × 4 + 2 MiB` 的整次响应上限（含多图），出站传输与 JSON 读取使用同一限额，避免 Base64 图片被控制面限额截断。
- 出站传输按 HTTP 状态判定重定向：拒绝除 `304` 外的全部 `3xx`，不跟随任何 `Location` 地址；`2xx` 附带的 `Location` 是资源位置元数据，不作为重定向拒绝或另行请求，也不透传给图片调用方。
- 错误格式按客户端协议返回：默认 OpenAI 兼容格式 `{ error: { type, code, message, no_charge? } }`，Anthropic 入口返回 `{ type: "error", error: { type, message, code, no_charge? } }`，Gemini 入口返回 `{ error: { code, message, status, details: [ErrorInfo] } }`；状态码语义沿用第 10 节，`code`、`no_charge` 与 `X-Coda-No-Charge` 头在三种格式中一致保留。图片 5xx 日志带已校验的请求 ID，并以 `upstream_redirect_rejected`、`upstream_response_too_large`、`media_origin_not_allowed`、`invalid_image_json`、`invalid_image_content` 等固定错误码区分原因，不记录图片正文、提示词、下载签名或凭据；结果未知仍不自动重发。

### 7.1 合作站点协议转发、分组条目与三租户路由策略

- 音乐伙伴 OAuth 从工作台迁入 SSO，作为站点租户的上游能力；协议路径与命名统一为 `coda`（授权地址 `${origin}/oauth/coda/authorize`、`scope=coda.music`、接口前缀 `/api/partner/coda/v1/*`、`X-Coda-*` 签名头，不兼容旧 `tone` 命名），回调地址为 `${CODA_SSO_ORIGIN}/api/sso/music/connection/callback`，须在站点精确登记。
- 绑定的上游账号必须与当前 SSO 用户的 `issuer + subject` 一致；伙伴会话密封存于 SSO。
- 历史伙伴音乐任务仍只查不重发；伙伴专用的来源上传与作品引用继续不对新任务开放（沿用现有规则）。
- coda 租户的音乐生成只经渠道号池，不使用伙伴授权。
- **站点网关派发鉴权与标准分组请求头**：网关 `createSiteAuth` 按凭据前缀严格分流——凡 `pts_` 前缀的伙伴会话一律使用站点伙伴签名器生成 `X-Coda-Client` / `X-Coda-Timestamp` / `X-Coda-Nonce` / `X-Coda-Signature` 头加 `X-Partner-Session`（不发 `Authorization`；请求体先固定为 `Buffer`——JSON 序列化字节或 multipart 整段字节——签名与发送使用同一份 `Buffer`，且鉴权头在 `prepareDispatch` 登记派发前生成；网关未配置该站点伙伴密钥或 `pts_` 格式非法时直接返回 503，失败关闭、绝不退回 Bearer），上游站点以 `TokenId = 0`、令牌名 `CODA` 从用户钱包或订阅扣费；非 `pts_` 凭据（`password` 模式的站点登录 access token 走 Dashboard Relay 令牌名 `TONEAGENT`，`siteB` OIDC 凭据桥用系统 `accessToken` 经 `/api/token` 按所选分组查找或创建 `coda:<group>` 的 `sk-` 令牌并进程内缓存 ID→完整密钥映射）发 `Authorization: Bearer`。异步任务状态查询与产物列表（`taskQuery.ts`，含 Seed 语音 POST 查询）共用同一签名函数（已知边界：若上游返回仅由 `.` 组成的异常任务 ID，URL 规范化会导致签名不符而失败关闭；任务内密封的 `pts_` 在站点 12 小时轮换后失效时，无用户上下文的后台对账收到 401 以 `query_auth_required` 停止对账，待用户再次主动查询该任务时从当前会话补取新凭据）。请求提交时，网关按数据库 `upstreamSiteSettings.groupHeaders` 的固定标准配置 `['X-Coda-Group']` 发送 `encodeURIComponent(group)` 指定所选条目分组（`m043StandardSiteGroupHeader` 已移除旧头兼容，详见 §17.7）；任务状态查询不传分组头。同步请求被上游拒绝时，网关记录上游状态、错误码、`x-oneapi-request-id` 与脱敏截断至 300 字符的 `upstreamMessage`（只写服务端日志，不返回客户端、不入库）。
- **站点分组条目**（siteA/siteB 通用）：站点实时权益先经数据库 `siteModelDeclarations`（`enabled = false` 屏蔽）与 `upstreamSiteSettings.declaredModelsOnly`（白名单或开放模式）过滤，随后当模型同时属于多个可计价的非订阅分组（且在站点 `coda_usable_groups` 上限内）时，主分组（用户默认分组可用时取默认分组，否则取倍率最低的分组）沿用原模型 ID，其余分组各列一条 `<模型 ID>@<encodeURIComponent(分组)>` 条目，选哪条就走哪个分组；只有一个分组的模型保持原样。条目元数据带 `upstreamModelId`（站点真实模型 ID），`group`、`groups`、`groupRatios` 与 `pricing.groupRatio` 均为该分组；主条目与分组条目的展示分类 `category` 统一取条目实际所属的小分组 ID（`group_hierarchy` 仅提供大类排序权重 `categoryOrder`）；各条目名称与真实模型相同、不加分组后缀，模型列表靠小分组标题与倍率区分，能力声明照搬真实模型。网关只按实时权益中的 `upstreamModelId` 与 `group` 路由，转发前把请求体 `model` 换回真实 ID，按 `upstreamSiteSettings.groupHeaders` 发送分组头；分组条目不在当前权益中或缺少明确分组时返回 403（主分组被隐藏时裸模型 ID 403，不会改指其他分组条目）。ACT：条目 ID 与真实模型重名或超过 256 字符时不列；订阅专属或缺少倍率的分组不列条目；桌面 `/v1/models` 与权益读取上限放宽到 8192 条、8 MiB。已知限制：司凤化（V6 音乐）按精确模型 ID 识别，音乐分组条目不支持。
- **三租户两阶段分组路由策略、站点观察目录与双段修订号**（`m041RouteGroupPolicies` + `m042GroupModelAndSiteDeclarations`）：
  1. **观察目录与双写兼容**：`@coda/sso-data/siteGroups` 在读取站点权益时按 1 小时节流（或端点声明变化时立即更新）后台异步刷新 `siteGroups` 与 `siteGroupModels(tenant, groupId, modelId, declaredEndpoints, lastSeenAt)`（仅存分组、模型与观察端点，不存用户信息）；保存站点分组可见性在过渡期同步双写 `siteGroups.hidden`。
  2. **两阶段合成规则（`@coda/identity/endpoints` + `@coda/sso-data/groupPolicies`）**：SSO 权益展示、网关路由校验、管理后台差异预览共用同一 `evaluateRouteEntry` 顺序求值——① 站点 `coda_usable_groups` 硬上限（SSO 策略只收窄不放宽）→ ② 分组级 `routeGroupPolicies.hidden` → ③ 分组级模型筛选 `modelFilterMode`（`all` / `allow` / `deny`）→ ④ 分组×模型级 `routeGroupModelPolicies.hidden` → ⑤ 分组端点策略（`inherit` 继承上游声明，`override` 即后台「自定义」只开放勾选端点；后台不再写入 `restrict`，库内旧行保存前仍按收窄求值，重新保存后改为自定义；端点只按分组配置，`routeGroupModelPolicies` 的端点字段不再参与求值，管理员重新保存分组时写回继承；与条目 `mediaType` 兼容族无交集则剔除条目）→ ⑥ 文本首选端点两级优先级（`group > coda modelPrices.preferredProtocol`，不在有效端点内则丢弃），派生 `supportedProtocols` 与 `preferredProtocol`；只有一个文本首选候选端点时自动设为首选，客户端协议回退不得超出最终 `supportedProtocols`，仅 Responses 时不再尝试 Chat。
  3. **双段 `policyRevision`（`<groupRev>:<modelRev>`）在途预扣保护与无 `DELETE` 原地重置**：`readTenantPolicyBundle` / `readSiteRoutingBundle` 以单条 SQL 在同一 MVCC 快照内原子读取父子策略（站点另含模型声明与运行参数）；`coda` 预扣快照冻结双段 `policyRevision`（向下兼容阶段 6 单段快照 `<groupRev>:0`）与 `effectiveEndpoints`，同步流式派发与异步 `prepareDispatch` 派发前均核对当前双段修订号与可见性，未派发请求遇父表或子表策略变更立即返回 `409 channel_changed` 并全额释放预扣，已派发异步任务不受影响。管理后台执行整组 `reset`、单模型 `resetModel` 或在 `save` 中移除单模型覆盖时，**一律对已有行原地执行 `UPDATE ... SET "revision" = "revision" + 1` 恢复默认继承（修改子表同步递增父表 `revision`），严禁 `DELETE` 策略行**，杜绝修订号回退 `0` 造成在途预扣 ABA 漏检。
- 已绑定上游任务的站点租户用户主动查询时，SSO 可使用当前有效会话的站点凭据查询原任务；必须核对 SSO 用户、租户、上游 issuer 与 subject 均与任务绑定一致，不改变任务归属或重新提交。非终态任务以原密封任务为条件原子更新密封凭据并恢复对账调度；后台只使用密封保存且尚未过期的查询凭据。后台领取时记录数据库行版本，查询结果仅在该版本未变化时写入，包括运行状态、异常及终态结算；竞争导致版本不符时丢弃旧结果，主动查询返回 409 供调用方重新查询。
- 新音乐任务按请求标识恢复边界（经上游 `上游合作站点` 源码核实）：上游仅在伙伴路由 `GET /api/partner/coda/v1/tasks?idempotency_key=...`（硬性要求 `X-Partner-Session` 与 S2S 签名，且幂等键作用域为 `client:<clientId>\0<key>`）提供只读反查，普通账号或渠道 Bearer Token（`POST /music/v1/tasks`）无任何只查不重发的按 `Idempotency-Key` 查询接口，而重发 `POST /music/v1/tasks` 在首次未建任务释放占位时会触发二次计费。因此：
  1. 当 SSO 已收到上游 `task_id` 并绑定到 `usage.sealedTask`（仅客户端到 SSO 丢失响应）时，`GET /v1/music/requests/:requestId` 返回绑定的网关 `task_id` 并驱动状态对账；
  2. 当 SSO 向所属上游提交 `POST /music/v1/tasks` 仍在进行中时，`GET /v1/music/requests/:requestId` 返回 `200 { status: "pending", task_id: null }`；
  3. 当 SSO 向所属上游提交 `POST /music/v1/tasks` 丢失响应（`usage.state="unknown"` 且无 `upstreamTaskId`）时，SSO 严禁重发 `POST`、保留预扣与 `reconcileReason` 交人工核对，`GET /v1/music/requests/:requestId` 返回 `409 submission_outcome_unknown`（`no_charge: false`）以立即终止客户端轮询并保持 `unknown` 状态。

## 8. 充值

### 8.1 coda 租户：充值金额与收款渠道

- **充值金额**：三种来源可同时开放。① 充值套餐（`rechargePackages`，金额以分计，可带赠送积分）；② 快捷金额与 ③ 自定义金额由管理面板「充值金额选项」（`ssoConfig.rechargeOptions`：`presetYuan` 最多 12 个整数元、`customEnabled`、`customMinYuan`/`customMaxYuan`）配置，按整数元计价，到账积分 = 金额 × 积分规则 `pointsPerYuan`。与套餐同价的快捷金额在页面上不重复显示。下单 `POST /api/sso/pay/create` 只接受 `packageId` 与 `amountYuan` 之一，金额与到账积分一律由服务端按当时配置计算；快捷金额不受自定义上下限约束，其他金额须在自定义开放且在上下限之内。`GET /api/sso/pay/options` 返回当前可用的支付方式、汇率与金额选项。
- **收款渠道**：订单 `provider` 记录实际渠道（`m034PaymentProviders`），`payType` 为用户选择的支付方式（`alipay` / `wxpay` / `stripe`）。支付宝、微信支付优先走已启用的官方接口，未启用官方接口时回落到已启用的 EZpay；银行卡只走 Stripe。四个渠道的凭据各自整体密封存于 `ssoConfig`（`payEzpay`、`payAlipay`、`payWechat`、`payStripe`），面板只写不读，留空沿用已保存的值；更换 APPID、商户号、证书序列号或公钥 ID 时必须同时重新提供对应密钥。下单时把当时的凭据快照以订单号与用户 ID 为附加数据密封进订单，回调验签与对账都用订单快照（微信支付回调资源加密，只能用当前配置验签解密，结算时再核对订单记录的商户号；换钥前未付订单的回调会验签失败，由对账补单）。
- **EZpay（易支付协议）**：签名后跳转网关 `submit.php`；签名规则为参数按键名 ASCII 排序，排除 `sign`、`sign_type` 和空值，拼接后加商户密钥计算 MD5。异步通知 `GET|POST /api/sso/pay/ezpay/notify`，按订单快照验签与核对 `pid`，结算成功回纯文本 `success`，否则 `fail`。网关地址必须是 HTTPS；MD5 签名强度有限。
- **支付宝官方接口**（开放平台「电脑网站支付」，RSA2 公钥模式）：`alipay.trade.page.pay` 生成签名后的收银台地址，`time_expire` 设为本地订单过期时间；可选沙箱网关。异步通知 `POST /api/sso/pay/alipay/notify`（表单），用支付宝公钥对除 `sign`、`sign_type` 外的参数验签，`TRADE_SUCCESS` / `TRADE_FINISHED` 视为成功；验签通过后无论结算结果都回 `success`（结果已写审计），验签失败回 `fail`。对账调用 `alipay.trade.query`：成功应答必须验签；失败应答带签名时验签，网关级错误（如 APPID 无效）不带签名，只按错误码处理，最多让未付订单过期，不会入账。
- **微信支付官方接口**（APIv3「Native 支付」）：下单返回 `code_url`，页面以白底二维码弹层展示（`@coda/node-shared/qrCode`），打开期间每 3 秒只读轮询订单状态。请求用商户 API 私钥按 `WECHATPAY2-SHA256-RSA2048` 签名；2xx 应答与回调用微信支付公钥（或平台证书）验签，校验 `Wechatpay-Serial` 与 5 分钟时间窗。回调 `POST /api/sso/pay/wechat/notify` 按原始报文验签后用 APIv3 密钥 AES-256-GCM 解密资源；验签通过回 204，失败回 401 让微信支付重发。商品描述按 UTF-8 截到 127 字节，金额只认 `CNY` 分。
- **Stripe 官方接口**（Checkout Session，人民币，仅银行卡）：以订单号为 `client_reference_id` 与幂等键创建会话，会话 ID 存于订单 `pid` 列；会话至少 31 分钟后过期（Stripe 下限），因此 Stripe 订单本地有效期同为 31 分钟。Webhook `POST /api/sso/pay/stripe/webhook` 按原始报文校验 `Stripe-Signature`（HMAC-SHA256，5 分钟时间窗），只处理 `checkout.session.completed` 与 `checkout.session.async_payment_succeeded` 且 `payment_status = paid`、币种为 `cny`；验签失败回 400，其余 200。渠道流水号记 PaymentIntent ID。
- **订单与入账**：`orders` 状态机固定单向迁移 `pending -> paid | expired | disputed`，一旦离开 `pending` 永不回退；商户订单号为随机 UUID 去掉连字符。官方渠道需先登记订单再在事务外请求渠道下单：渠道未受理时订单立即作废并解除 `requestId` 幂等键（同一请求可重试新建），已受理的订单写入收银台地址后才对用户可见。入账在单个 PostgreSQL 事务内对订单行 `SELECT … FOR UPDATE`：
  - 若订单已为 `paid` 且通知的渠道流水号、金额（精确到分）、收款方标识与支付方式与已记账记录一致，幂等确认，不重复入账。
  - 若订单已为 `expired` / `disputed`，或金额、收款方标识（`pid` 列：EZpay 商户号、支付宝 APPID、微信支付商户号、Stripe 会话 ID）、支付方式不符，写入通知审计表（必要时将 `pending` 标为 `disputed`）并拒绝入账。
  - 若订单为 `pending` 且全部字段校验通过，在同一事务内按渠道流水号加 advisory 锁并核对唯一（防止同一流水号跨订单重放）、将订单更新为 `paid`、锁定用户钱包增加积分并追加 `recharge` 账本记录（备注写明渠道）。EZpay 没有渠道侧关单，过期后才到账的成功通知按异常处理；官方渠道由渠道按订单过期时间关单，成功通知即视为有效期内付款。
- `return_url` / `success_url` 只用于展示结果，不入账；钱包页从收银台切回时自动核对一次订单。
- 定时对账（每分钟）：对创建满 30 秒仍 `pending` 的订单按渠道查单补单；金额不符标记 `disputed` 由人工处理；查询失败按分类审计并重试，过期后转 `disputed`。官方渠道过期后再等 2 分钟才把未付订单标为 `expired`，避免边缘付款的通知晚到。
- 首期不对接渠道退款接口；退款由管理员在面板追加 `adjust` 账本记录并在线下处理。
- 每个用户同时最多 5 个未过期的待支付订单，超出返回 429 `too_many_pending_orders`；所有支付通知按来源 IP 300 次/分钟单独限流，不校验页面来源，由各自签名验签，全量写入 `payNotifications` 审计（不记录密钥或完整签名）。

### 8.2 站点租户

只跳转站点 `/console/topup`，SSO 不新增站点支付功能。

## 9. 数据库

- PostgreSQL 是身份、计费、上游对接数据的唯一存储；工作台冻结期继续使用自己的 SQLite 保存业务数据，`userId` 改为 SSO `sub`，并维护一张只含 `sub` 的影子用户表，保证现有外键成立。工作台业务数据是否迁入 PostgreSQL 随其去向决定。
- 迁移文件为编号 SQL，只前进、不回滚，启动时持 PostgreSQL advisory lock 顺序执行；迁移失败则不监听。
- 新库从空开始，不读取、不迁移现有 SQLite 身份数据与旧单站点数据。
- 金额与积分用 `BIGINT`，时间用 `timestamptz`；私密字段（上游凭据、TOTP 密钥、渠道 Key、商户密钥、签名私钥）统一用 `CODA_SSO_SECRET` 密封；令牌只存 SHA-256 哈希；验证码与恢复码存以数据密钥按用途派生的 HMAC-SHA256（`h1:` 前缀），兼容校验旧哈希。
- ACT：首期单实例部署，限流按用途分桶、进程内有界计数，满额时淘汰最早条目；IPv6 按 /64 聚合；以后多实例时改为 PostgreSQL 或共享缓存。
- 网关突发保护（进程内，多实例时改为共享状态）：同一用户同时处理中的 `/v1` 请求最多 16 个（含流式响应，连接关闭即释放），超出返回 429 `too_many_concurrent_requests`；上游熔断只用于 coda 租户，按计费分组 + 渠道计数（上游 5xx 会让预扣停在 `unknown` 等待人工处置，熔断限制故障期间锁住的预扣笔数），上游 429 按 `Retry-After` 冷却（最长 60 秒），连续 3 次 5xx、超时或连接失败后冷却 5 秒并逐次翻倍至 60 秒，任一非 5xx 响应清零；冷却期内不发送请求，按未派发释放预扣并返回 429 或 503。站点租户（siteA/siteB）不经网关熔断：站点自带渠道调度、重试与自动禁用，网关看到的 5xx 已是站点重试后的结果，按「站点 + 用户」熔断会让一个分组的故障连带拦下同账号的其他分组；站点 429 的 `Retry-After` 照常透传给客户端。网关数据库连接池默认 20（`CODA_GATEWAY_DATABASE_POOL_MAX`，2–200），建连超时 10 秒。

## 10. HTTP 与错误语义

- `/api/sso/*` 使用 `{ code, data, message }`；`/oidc/*` 使用 OAuth 错误格式（`error`、`error_description`）；模型网关默认使用 OpenAI 兼容错误格式，Anthropic（`/v1/messages*`）与 Gemini（`/v1beta/*`）入口分别返回各自原生错误格式。
- 状态码：会话失效 401；权限不足或跨租户操作 403；跨用户或跨租户访问资源 404；积分不足 402；真实状态冲突 409；请求过频 429；上游不可达 503；上游响应无法解析 502。5xx 的对外文案统一为「服务暂时不可用，请稍后再试」，cause 只写入服务端日志。
- 安全头：所有 SSO 页面设置 `frame-ancestors 'none'` 与 `X-Content-Type-Options: nosniff`；API 响应 `Cache-Control: no-store`。
- 写请求校验 Host 与 Origin；公开端点（注册、发码、登录、token、支付通知）按 IP 与账号限流。
- 429 响应带 `Retry-After`。模型请求在路由前被限流，或同步派发已确认未送达／被上游明确拒绝且已释放预扣时，网关以 `X-Coda-Retry-Safe: true` 指示客户端可安全重试；结果未知时不提供此标记。`/v1` 错误码只透传小写蛇形网关错误码，其他一律使用兜底码。管理、TOTP 与 `/api/sso/oidc/*` 授权页面接口只接受 SSO 页面 Cookie 会话，Bearer 令牌返回 403 `cookie_session_required`。
- 日志中不得出现密码、验证码、令牌、上游凭据、渠道 Key、商户密钥或完整支付通知签名。

## 11. 管理面板

- 管理员只能是 coda 租户用户，且必须已启用 TOTP；角色存库，首个管理员由 `CODA_SSO_BOOTSTRAP_ADMIN_EMAIL` 在注册后自动授予。
- 功能：用户查询、封禁、角色修改、coda 账号密码重置与积分调整；积分汇率、套餐和注册赠送；「上游与分组」（`/sso/admin/upstreams`，顶部切换 `Coda 渠道` / `AITREEZ` / `🍑Code`：`Coda 渠道` 管理上游模型渠道目录与本地计费分组及路由策略；站点页签顶部展示站点运行参数卡片 `section="siteSettings"`，固定使用标准分组请求头 `X-Coda-Group` 并配置「仅列出已声明模型」`declaredModelsOnly` 开关，下方分组表展示只读倍率、`coda_usable_groups` 站点上限状态（站点匿名 `/api/pricing` 读取失败时回退为 `siteUsableGroups` 记录的登录态 `coda_usable_groups`，并注明「来自用户实时权益，观察于 …」，从未观察到时为「未知」，只作展示，见 `codaSsoGatewayUnifiedDesign.md` §9.3、§10.1）、可见开关、端点策略摘要、首选端点、模型数与隐藏模型数、最近出现时间与策略版本，点击行打开 `groupPolicyModal.vue` 编辑分组策略：端点只选「继承上游 / 自定义」（自定义时勾选端点与文本首选），组内模型只能逐个隐藏，不再单独配置端点，并实时计算差异预览，支持 `expectedRevision` 乐观并发校验与一键恢复默认继承）；「模型与能力」（`/sso/admin/models`，顶部同样支持三租户切换：`Coda 渠道` 管理全局基础价格来源与同步模型的名称/启停/最大输出/能力规格/文本首选协议；`AITREEZ` 与 `🍑Code` 页签经 `siteModelsPanel.vue` 读写 `section="siteModels"`，支持五种模态模型能力声明的新建/编辑/删除/启停，以及从 `siteGroupModels` 观察目录聚合未声明候选并自动标记视频适配器/音乐能力缺口、一键预填登记；打开与刷新后台时比对上游声明的视频分辨率与当前生效声明，有变化时弹窗由管理员选择「直接同步」写入后台声明或「手动同步」复制 Agent 任务，见 `modelRegistration.md` 第 2 节）；邮件服务；充值金额选项与收款渠道（EZpay、支付宝、微信支付、Stripe 官方接口，见 §8.1）；OIDC 客户端；注册开关；Turnstile / Cap；跨端接力链路（填写中继服务 `apps/relay` 的 HTTPS 根地址；已登录用户经 `/api/sso/account/relay` 读取其中的 `workerOrigin`。0.0.2-dev.17 起接力只走独立中继服务，后台的服务器原生/Worker 模式切换已不再生效，客户端只读地址，见 `crossDeviceHandoff.md` §4）；订单与对账；用量（模型调用计量：可按用户与状态筛选，列表按时间、上游渠道、具体调用用户（行内只显示用户名，不显示头像或编号）、分组与倍率、模型、流/非流与生成速度 `t/s`、输入/输出 Token 与缓存率、费用、首字与总耗时、计费摘要十列排版，点击行打开分卡片排版的「日志详情」弹层查看请求转换、策略决策、推理强度、Token 明细、计费详情与动态计费分档价格表，结果未知且不在自动对账中的记录可人工处置）与账本查询。迁移 `m022UsageCacheTokens` 为 `usage` 新增 `cachedTokens`（缓存读取）与 `cacheCreationTokens`（缓存写入），`m033UsageTelemetry` 新增 `telemetry` JSONB 记录流/非流、请求路径、推理强度、首字耗时 `firstTokenMs`、总耗时 `durationMs`、上游来源与站点分组价格摘要；缓存率 = `cachedTokens ÷ inputTokens`（OpenAI 用量语义，输入已含缓存读取），输入为 0 时显示 `-`。Coda 模型定价管理表格一行展示一个模型：名称（悬停显示模型 ID）、类型、计费方式、基础费率、本地分组倍率、可用状态与直接启停开关；支持模型名称/ID搜索和按分组定价管理里的本地分组筛选。顶部只配置价格来源与积分换算，存在未保存修改时显示「保存并同步」和「放弃修改」，否则显示「立即同步」。上游模型渠道展示独立目录的模型数、分组数、同步时间和错误，提供「刷新目录」；分组定价管理展示独立 ID、倍率和固定上游映射，编辑时从所选上游已同步分组中单选。未分组、映射失效与重名明确提示，不再提示模型重叠，也不再提供旧的分类勾选弹层。
- 使用统计（`/sso/admin/telemetry`，侧栏「运营数据」）：只读，管理员核验（含 TOTP）后由 SSO 服务端经 `GET /api/sso/admin/telemetry?days=7|30|90` 带共享密钥向匿名统计 Worker（`apps/telemetry`）的 `GET /stats` 取汇总数据，经 zod 校验后返回；浏览器不直接访问 Worker，Worker 只返回聚合数字（不含会话或匿名 ID），结果在 Worker 侧缓存 30 秒，页面在前台时每 30 秒刷新。展示实时在线（最近 2 分钟有上报）、今日指标、日活/新用户/会话与人均活跃趋势、次日与第 7 天留存、客户端/版本/系统/语言分布、功能与节点类型、Coda 与 Work 的 Agent 结果与耗时；图表为自绘 SVG，序列色 `--vizSeries1..3` 定义在 `style.scss` 各主题块。Worker 不可达或返回非 2xx 时为 503，响应无法解析或格式不符为 502。
- 页面地址：账户概览 `/sso/`、钱包与充值 `/sso/wallet`、调用明细 `/sso/usage`、安全设置 `/sso/security`、管理后台 `/sso/admin/<section>`；`section` 包含聚合页 `upstreams`（上游与分组）、`telemetry`（使用统计）以及接口模块 `users`、`points`、`packages`、`models`、`siteModels`、`channels`、`groups`、`groupPolicies`、`siteSettings`、`siteGroups`、`mail`、`turnstile`、`registration`、`relay`、`payment`、`rechargeOptions`、`payAlipay`、`payWechat`、`payStripe`、`clients`、`orders`、`usage`、`ledger`、`audit`、`payNotifications`。使用浏览器 History API，不引入额外路由或 UI 依赖；刷新保持当前模块，支持前进后退，管理后台提供分组侧栏与移动端折叠导航。后台使用独立顶栏、纯导航侧栏与全宽内容卡片；侧栏按运营数据（使用统计）、基础设置（用户与权限、计费与充值、认证与接入）、模型与渠道（上游与分组、模型与能力）、审计与流水归类，分组小标题用淡主题色区分，小标题与导航行距遵循 v1.0 节奏；只有一组配置的模块不单列菜单，以配置卡片并入所属页面：公开注册在用户与权限页（coda 账号人工调账并入用户编辑弹层），积分规则、充值金额选项与四个收款渠道在计费与充值页（与充值套餐同页），邮件服务、人机验证、跨端接力在认证与接入页（与 OIDC 客户端同页）；旧地址 `/sso/admin/{channels,groups,groupPolicies}` 自动落到 `/sso/admin/upstreams`（`coda` 页签），`/sso/admin/{siteSettings,siteAGroups}` 落到 `/sso/admin/upstreams?tenant=siteA`，`/sso/admin/siteGroups` 落到 `/sso/admin/upstreams?tenant=siteB`，`/sso/admin/siteModels` 落到 `/sso/admin/models`（站点页签），`upstreams` 与 `models` 均支持 `?tenant=coda|siteA|siteB`。筛选与分页分行，所有新建、行编辑、单例配置及账户双重验证操作统一通过弹层完成，支持直接点击表格行或配置卡片原位触发；启用状态、允许范围与轮换选项使用带 44px 点击区域的原生 `role="switch"` 开关，页面与弹层均不显示滑动指示条。账户页使用分段导航、可点击权益统计卡片及稳定的套餐与流水分栏。调用明细对三个租户都开放：`GET /api/sso/account/usage` 只返回当前用户自己的 `usage` 记录（支持 `limit`、`offset`、`state`、`modelId`，返回 `hasMore` 与已用模型列表），进行中或待核对的记录附带 `holds` 中尚未结算的预扣积分；站点租户的调用同样登记但不扣 SSO 积分，页面显示“站点计费”并链接站点控制台。旧钱包地址 `/sso/?tab=wallet&order=<id>` 保留兼容跳转；`/oidc/authorize` 与 `/oidc/logout` 重定向回 `/sso/?mode=...` 的协议参数不得因导航丢失。钱包组件在账户页面间切换时保持挂载，保留当前充值请求与收银台链接；创建订单、保存管理配置及展示一次性密钥期间阻止页面内导航。
- 所有管理写操作写入只追加的 `adminAudit`（操作者、对象、变更前后摘要、IP、时间），不记录密钥明文。

### 11.1 前端设计规范硬性约束（`apps/sso/web`）

对照 [Coda Bot 设计规范 v1.2](./designSystem.md)（§2、§4、§5、§6、§7、§9、§11、§12、§14、§15.4）：

- **组件与依赖边界**：`apps/sso/web` 只使用 Vue 3 与原生语义 HTML 元素，**不安装、不引入** Element Plus、TDesign 或任何第三方 UI 组件库。所有自有变量、函数、组件文件、本地标签与 CSS 类名一律小驼峰；`.vue` 顺序固定为 `<template>` → `<script>` → `<style>`。
- **共享语义 Token（D12、D14）**：与 `apps/desktop/web` 共用同一套 `:root` / `html.dark` `--ui*` 语义变量（背景 `--uiBgCanvas`/`--uiBgSurface`/`--uiBgElevated`，填充 `--uiFillSubtle`/`--uiFillDefault`/`--uiFillStrong`，文字 `--uiTextPrimary`/`--uiTextSecondary`/`--uiTextTertiary`/`--uiTextDisabled`，边框 `--uiBorderSubtle`/`--uiBorderDefault`/`--uiBorderControl`，品牌 `--uiBrand` `#FF3D24` / `--uiBrandFill` `#D02E19` / `--uiBrandFillHover` / `--uiBrandFillPressed` / `--uiBrandText` / `--uiBrandTint` / `--uiBrandTintStrong`，语义状态 `--uiDanger*`/`--uiWarning*`/`--uiSuccess*`/`--uiInfo*`，圆角 `--uiRadiusSm` 8px / `--uiRadiusMd` 12px / `--uiRadiusLg` 18px / `--uiRadiusFull` 9999px，阴影 `--uiShadowNode` eNode / `--uiShadowFloat` e1 / `--uiShadowMenu` e2 / `--uiShadowDialog` e3，遮罩 `--uiScrim`，动效 `--uiDurationInstant` 80ms / `--uiDurationFast` 140ms / `--uiDurationBase` 200ms / `--uiDurationSlow` 280ms 与 `--uiEaseStandard`）。组件样式禁止直接写裸色值、裸圆角或裸阴影（仅主按钮 `--uiBrandFill` 上的 `#FFFFFF` 白字与 `--uiOnNodeSolid` `#18181B` 例外）。
- **输入、按钮与危险态（D8、D15、D18、D20）**：
  - 单行控件（按钮、单行输入框、选择器触发器、分段控件、徽章）使用 `--uiRadiusFull` 或规范指定圆角；多行输入与卡片用 `--uiRadiusMd`（12px）；弹出层与对话框用 `--uiRadiusLg`（18px）。
  - 输入框、选择器、文本域默认无描边、`--uiFillDefault` 底板，悬停为 `--uiFillStrong`，聚焦抬起为 `--uiBgElevated` + `--uiShadowNode`（eNode），错误态用 `--uiDangerTint` 底板并在下方展示带图标的 `--uiDangerText` 说明。
  - 主按钮用 `--uiBrandFill` 底 + `#FFFFFF` 字；危险按钮永不实心（使用 `--uiDangerTint` 底 + `--uiDangerText` 字 + `--uiDangerIcon` 图标，悬停 `--uiDangerTintHover`）。
  - 禁用态统一 `opacity: 0.4; cursor: not-allowed` 且无悬停变色；提交中设置 `aria-busy="true"` 并禁用重复提交。
- **对话框、移动端弹层与无障碍（§11.3、§14、D13）**：
  - 对话框为竖向卡片（`designSystem.md` §11.3、D26、D30）：宽 300（工作窗 420 / 520 / 600），高度随内容、最高 85vh；顶部居中 48 图标徽章与居中标题，标题到正文 12px，按钮竖排铺满宽度、主操作在上；使用 `--uiBgElevated`、无描边、`--uiRadiusLg`（18px）、四边内边距 20px、阴影 `--uiShadowDialog`（e3）、背景遮罩 `--uiScrim`（不加模糊）；打开时焦点进入首个可操作元素并锁定在对话框内，按 `Esc` 关闭并还原焦点。
  - 移动端（`<= 640px`）对话框自动转为底部弹层（全宽、上沿圆角 18px、顶部居中 `4×36px` 拖拽条、适配安全区 `env(safe-area-inset-bottom)`），菜单与触控行高提升至 44px。
  - 仅含图标的按钮必须提供 `aria-label`，动态错误提示区使用 `role="alert"` 或 `aria-live="polite"`。

## 12. 冻结工作台的接入

- 工作台改为 OIDC 机密客户端（服务端 BFF）：`/api/cloud/auth/login` 跳转 SSO `/oidc/authorize`，`/api/cloud/auth/callback` 校验 `state` 后用授权码换取令牌并密封保存在工作台会话中，浏览器只持有工作台 Cookie。
- 工作台原有的注册、发码、2FA、设备授权和站点列表接口删除，由 SSO 承担；`runCookieChange`、跨标签页 `revision` 广播、`x-coda-user` 比对规则继续适用于工作台会话。
- 工作台的文本、媒体与音乐生成改为以用户 Access Token（`aud="codaGateway"`）调用 SSO `/v1`（后台任务使用刷新令牌续期），不再持有站点凭据。
- 工作台不读取 `CODA_SITE_A_*` / `CODA_SITE_B_*`，也不初始化 NewAPI 身份适配器；只配置自身 Origin、业务数据/S3、SSO Origin 与 `codaWorkbench` 客户端密钥。缺少 SSO Origin 时在监听前失败。
- 工作台会话的 `profile.issuer` 固定为 SSO issuer，`profile.tenant` 仅由已验签的 ID/Access Token 写入密封会话；刷新和实时核验都比对该租户。音乐伙伴 HTTP 请求从这个已认证字段确定租户，真实上游地址仍由 SSO 决定。
- 工作台与桌面端的模型目录只消费 SSO 返回的 `modelSpec`，经 `@coda/providers/compat` 公开的共享声明 schema 校验，不再自行发现或猜测模型能力。`coda` 租户模型按后台配置的 `mediaType` 下发 `modelSpec`：文本模型默认启用 `streaming` 与 `toolCalls`（显式 `specs` 优先），音乐模型自动补全内置直接音乐能力声明（关闭 `upload` 与 `work` 来源），图片与视频模型按同类型兼容预设补全未声明的 `modes` 与规格字段（视频 `durationResolutionMap` 条目可带 `modes`，表示只适用于这些生成方式；`resolution` 可为空数组，表示该模型不接受分辨率参数）；上游 上游站点 视频渠道插件的请求体方言由 `packages/providers/src/compat/videoChannels/` 中的独立适配器负责：`flow2api.ts`（Veo 3.1 Lite/Fast/Quality 文生 4/6/8 秒、图生 1-2 张 4/6 秒，r2v 1-3 张 8 秒，Omni 0-3 张 4/6/8/10 秒，只发送 `prompt`、`seconds`、`aspect_ratio`、`images`）与 `botcf.ts`（Seedance 国内/国际 2.0、Fast、Mini 1-15 秒与 2.5 1-30 秒按档位分辨率，MiniMax H3 768P 1-15 秒，素材按 `content` 角色发送）与 `video03.ts`（插件 `video-03` 1.0.1，渠道 <上游供应商> Video (03)：Seedance 2.0/Fast/GW/Fast GW 4-15 秒、Mini 720p 5-15 秒、2.5/2.5 GW 4-30 秒、2.5 Pro 720p 10-30 秒，MiniMax H3 768P/2K 4-15 秒可选音频、H3 按次 720p/1080p 4-15 秒，Wan 3.0 Pro 720p/1080p 4-30 秒；只发送 `prompt`、`seconds`、`resolution`、`aspect_ratio`、`images` 与 H3 的 `enable_audio`，插件不区分首尾帧且参考视频、音频只收公开地址，故只声明文生与参考图，其中 2.0 普通版、Fast 与 Fast GW 必须带参考图，2.0 普通版另限制六种比例与 8000 字提示词）。适配器按精确模型 ID 登记于 `videoChannels/index.ts` 的 `registrations`（唯一登记点，重复认领同一模型 ID 在首次解析时报错；多分组条目经 `SiteModelMetadata.upstreamModelId` 或 Coda 分组后缀解析真实模型 ID 后匹配适配器，请求体 `model` 仍保留分组条目 ID 供网关计费路由；已匹配渠道适配器的模型由适配器校验比例参数），登记流程、待登记提醒与检查清单见 [`videoChannelRegistration.md`](./videoChannelRegistration.md)，只提供能力声明、协议校验与序列化；查询、恢复、预扣与结算仍是通用流程，后台显式 `specs` 优先于适配器声明。停用：把该适配器登记的 `enabled` 改为 `false` 并发布 SSO 与客户端——其模型仍由该适配器按精确 ID 认领，不会回落到通用默认能力，客户端提交校验与 SSO 预扣前校验都返回 400 拒绝新请求，不预扣；同时可在 SSO 后台停用这些模型，使其不再出现在目录中。删除：先停用，再删除实现文件、对应 import 和登记项的 `adapter` 引用，保留 `id` 与 `modelIds` 作为停用记录，防止旧模型回落到通用提交路径；已受理或结果未知任务的查询、恢复与对账不经过生成适配器。网关生图接口对上游超额返回的图片数量按请求的 `n` 截断交付与计费，并兼容 `url` 字段返回的 `data:image/*` 内联数据。
- `queued`、`running`、`unknown` 和 `failed` 状态中含未处理旧 relay 凭据的任务不再调度或恢复；这些任务的手动恢复及重复生成返回 HTTP 409，批量状态接口在对应任务的 `result.code` 中返回 409。阻断不覆盖任务原有密封结果，已成功或取消的任务仍可读取原结果。
- 其余项目、素材、S3、任务和接手逻辑不改。

## 13. 桌面与 DSH 接入

Android 首版只提供 Coda，与桌面共用本节账号存储、令牌机制与下方「桌面登录」流程：所有渠道都打开系统浏览器在 SSO 页面完成账密、双重验证与人机验证，回调手机本机 `127.0.0.1` 随机端口后由本机服务换取 OIDC 令牌，回到应用时自动同步；应用内不提供账密表单，桌面本机服务也不提供账密直登接口。账号与离线供应商凭据仅密封存于应用私有目录。手机入口仅允许本机账号、供应商、文本模型、聊天、设置、聊天附件与媒体生成（模型目录、提交与任务查询）接口，保留同源、本机地址与工作区头校验。普通聊天使用手机账号的现有网关；后台工具任务使用已配对电脑自己的模型与权限，设备凭据不进入页面。远程互联与 Web 接力不开放账号管理。构建地址与桌面使用同一组 `CODA_DESKTOP_*_ORIGIN`，不提供第二套模型鉴权或计费链路。

- 桌面登录：打开系统浏览器访问 `/oidc/authorize`（PKCE `S256`），本机服务**仅绑定 `127.0.0.1` 随机端口**（`port: 0`）监听 `/oidc/callback`，严格校验 `state` 与 `nonce`，**仅接受并处理单次回调请求后立即关闭监听**（超时 5 分钟未回调同样自动关闭）。授权请求固定带 `prompt=select_account`，浏览器已有 SSO 会话时不会静默登回上一个账号；桌面「切换账号」或在已登录时选择其他账号渠道，会先退出本机账号再以所选 `tenant_hint` 发起新登录。
- 令牌在 Electrobun、独立 Server 与 Android 下由本机服务按 SSO issuer 加密保存，替换现有按 `siteId` 保存的设备凭据；在 Tauri 桌面建置下由 `coda_core::desktopAccount` 迁入 OS 钥匙串（`data/account/vaultState<hash>.json` 仅存非机密 metadata 与 handle，旧 `data/account/state*.json`、`key` 备份留存至用户同意清理），经仅绑 `127.0.0.1:0` 的 Rust 本机受信代理（`/_control/account/*` 与 `/a/{gateway,workbench,relay-cloud,relay-lan}`，带每代随机 256-bit 代理权杖）代发带凭据请求，不提供 `getToken` 且明文令牌不进入 Bun，代理／钥匙串故障直接回 503/401/403/409 不静默降级回旧加密文件（当前仅完成静态检查与类型检查，实机 OS 钥匙串与真 SSO 端到端登录／刷新尚未验证）。均不进入页面、localStorage 或日志。用户自定义头像按 `(issuer, tenant, userId)` 哈希保存在本机 `account/avatars/`（`0o700` 目录、`0o600` 原子写并校验图片文件头与符号链接），由 `GET /api/desktop/account/avatar` 读取、`POST /api/desktop/account/avatar/save` 上传或恢复默认（受限设备仅开放只读读取，写入仅限本机客户端）。
- 安全出站请求（`createSafeOutboundFetch`）对域名解析出的全部记录逐条校验非私网/保留地址后，先在零业务字节阶段按双栈交错顺序建立 TCP/TLS 连接（前序候选短超时自动回退下一候选 IP，连接建立前失败标为 `upstreamNotAccepted`），握手成功后再发送请求且不再重放。桌面刷新令牌轮换仅在收到 OAuth `400`/`401` 永久拒绝时清除本机账号；遇到网络超时、连接或响应断流、`429`、`5xx` 及反代异常（或 SSO 显式返回 `X-Coda-Refresh-Unconsumed: 1`）时统一保留刷新令牌并在短冷却后重试，优先避免网络抖动导致本机掉线。桌面 `/api/desktop/account/status` 在账号串行锁外合并刷新公共站点列表并回退固定三站点，页面维护绑定连接后端与登录代次的展示快照，瞬时 5xx/超时不将界面状态或模型列表冲为未登录。
- 文本、媒体、音乐生成与模型目录全部改为调用 SSO `/v1`；删除桌面直连站点的路径与本机站点会话。
- DSH 账号模型：本机随机端口转发时附加当前 Access Token 并转发到 SSO `/v1`，DSH 只拿到本机临时凭据。受管实例的有效模型配置与选择入口只允许 `coda`；不导入本机供应商 Key、`.credentials.yaml`、`.env` 或原供应商模型配置，发送消息时显式选用当前账号授权模型，阻止通过历史会话或其他 Provider 绕过网关。
- 桌面访问工作台的受限代理 `cloudFetch` 改为携带 `aud="codaWorkbench"` 的 Access Token，动作白名单不变。
- 桌面构建时显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN=https://auth.codabot.app` 与 `CODA_DESKTOP_GATEWAY_ORIGIN=https://gateway.codabot.app`、`CODA_DESKTOP_WORKBENCH_ORIGIN=https://web.codabot.app`；账户中心总览直接在 `https://auth.codabot.app/`（不跳转），钱包、安全与管理子页面在 `/sso/` 下，`/sso/` 不是 API 前缀。站点列表使用 `https://auth.codabot.app/api/sso/sites/list`，OIDC issuer 为 `https://auth.codabot.app/oidc`，`/v1` 请求发往网关地址。旧 issuer 签发的令牌失效，需要重新登录。不再使用旧域名。

## 14. NewAPI 站点使用 SSO 登录（严格租户隔离）

- siteA/siteB 可在站点的 OIDC 登录设置中登记 SSO（`newApiSiteA` / `newApiSiteB` 客户端），为 `coda` 租户用户提供“使用 Coda Bot 账号登录站点控制台”。
- 完整身份与令牌边界：
  1. 用户在 SSO 以 `coda` 租户完成认证并同意授权后，SSO 向站点签发 `tenant="coda"`、`sub=<codaUserUUID>`、`aud="oidcUserinfo"`、Scope 仅限 `openid profile email` 的令牌。该令牌只能调用 SSO `GET /oidc/userinfo`，不能调用 SSO `/v1` 或工作台。
  2. 站点收到 `userinfo` 后，在**站点自身的数据库**中创建或关联一个站点本地用户（`siteUserId`），其套餐与额度完全存放在该站点内部；SSO 内部**不会**因此自动创建或关联任何 `siteA`/`siteB` 租户用户。
  3. 若该用户日后在 Coda Bot 登录页选择 `siteA` 或 `siteB` 租户登录，SSO 会向上游站点认证并映射为独立的 `(tenant="siteA"|"siteB", subject="<siteOrigin>:<siteUserId>")` 用户，与原 `(tenant="coda", subject="<codaUserUUID>")` 用户在 SSO 数据库中完全隔离，互不合并、互不共享积分、会话或工程资源。
- 站点原生账号登录方式不变；SSO 不读取、不修改站点账号数据库。

## 15. 实施阶段

按用户已批准的连续执行方式，各阶段由 `gemini-4-argon` 构建、`gpt-6-astra` 审查并修复后复审；无需逐阶段再次确认。执行 `bun run routes`、受影响的 `typecheck`、构建和实际 HTTP 验证；受阻的验证按仓库规则停止重试、记录未验证范围，不以类型检查或模型审查代替功能验证。

| 阶段 | 内容 |
| --- | --- |
| P0 | 批准本文，修订 `AGENTS.md`，在 `dualSiteIdentityDesign.md` 中标注被取代的章节 |
| P1 | `apps/sso/server` 骨架、PostgreSQL 迁移、密封与签名密钥、OIDC 端点、siteA/siteB 身份迁入 |
| P2 | coda 注册、登录、TOTP、找回密码、Resend 发信、`apps/sso/web` 登录相关页面 |
| P3 | 工作台改为 OIDC BFF 并接入实时核验 |
| P4 | 积分账本、定价、渠道号池、`/v1` 网关（文本流式、图片、视频、音频、任务结算），站点租户转发 |
| P5 | 音乐伙伴授权迁入 SSO |
| P6 | EZpay 充值与对账 |
| P7 | 桌面与 DSH 切换为 OIDC + `/v1` |
| P8 | 管理面板，NewAPI 客户端登记 |
| P9 | 部署文档：SSO + PostgreSQL + 反向代理 |

## 16. 需修订的 `AGENTS.md` 条目

批准后修订以下条目：

- 「双站点身份」：从“只支持 siteA/siteB”改为“coda、siteA、siteB 三个租户”；客户端提交的 `siteId` 改为 `tenant_hint`，仅用于预选登录页；设备授权改为 OIDC 授权码 + PKCE；跨标签页规则只适用于工作台会话。
- 「权益只展示站点数据……不新增支付功能」：限定为站点租户；coda 租户使用 SSO 积分与 EZpay。
- 「工程清单与线上接手」中“新媒体与音乐任务使用服务端当前登录会话 Access Token”：改为使用 SSO Access Token 调用 `/v1`。
- 「本地测试与桌面落地」：桌面构建的账号 Origin 改为指向 SSO。
- 新增「Cloud SSO」小节，引用本文。

## 17. 部署、首次冷启动初始化与反向代理（P9）

### 17.1 构建与运行入口

1. 构建 SSO 前端与服务端：
   ```bash
   bun run build:cloudSsoWeb
   bun run build:cloudSso
   ```
   构建产物位于 `build/cloudSsoWeb/`（由 `apps/sso/server` 在 `/sso` 下托管静态资源与 SPA 回退）与 `build/cloudSso/`（含 `index.js`、`bootstrap.js` 与 `migrations/*.sql`）。
2. 启动 SSO 服务：
   ```bash
   NODE_ENV=production bun build/cloudSso/index.js
   ```
   默认监听 `CODA_SSO_HOST=0.0.0.0`、`CODA_SSO_PORT=3010`。启动时自动持有 PostgreSQL advisory lock 顺序执行 `migrations/m001Initial.sql` 至 `m042GroupModelAndSiteDeclarations.sql`，并执行一次幂等的 `seedUpstreamSiteDeclarations` 首次站点声明种子初始化。
3. 构建并启动模型网关（SSO 至少成功启动过一次后）：
   ```bash
   bun run build:gateway
   NODE_ENV=production bun build/gateway/index.js
   ```
   默认监听 `CODA_GATEWAY_HOST=0.0.0.0`、`CODA_GATEWAY_PORT=3020`。网关经 `CODA_GATEWAY_DATABASE_URL` 以 `codaGateway` 角色连接同一数据库（§17.6），读取与 SSO 相同的主密钥、Origin、站点标识、站点伙伴客户端密钥与可信代理变量，不执行迁移；库中缺少存储密钥、或连接角色权限超出 §17.6 时拒绝启动。状态未知的计费记录由网关每分钟对账。

### 17.2 环境变量清单

| 服务 | 变量 | 必填 | 说明 |
| --- | --- | --- | --- |
| `apps/sso/server` | `CODA_SSO_ORIGIN` | 是 | 对外公共 HTTPS Origin（如 `https://auth.codabot.app`） |
| `apps/sso/server`、`apps/gateway`、`apps/lite/server` | `CODA_GATEWAY_ORIGIN` | 可选 | 网关（`/v1/*`、`/v1beta/*`）对外 HTTPS Origin（如 `https://gateway.codabot.app`），未设置时与 `CODA_SSO_ORIGIN` 同源；网关进程按它校验 Host 与 Origin |
| `apps/sso/server` | `CODA_SSO_HOST` / `CODA_SSO_PORT` | 可选 | 监听地址与端口，默认 `0.0.0.0` / `3010` |
| `apps/gateway` | `CODA_GATEWAY_HOST` / `CODA_GATEWAY_PORT` | 可选 | 网关监听地址与端口，默认 `0.0.0.0` / `3020`；其余变量与 SSO 共用：`CODA_SSO_SECRET`、`CODA_SSO_ORIGIN`、`CODA_SSO_TRUSTED_PROXIES`、站点 Origin/名称、伙伴客户端凭据与 `CODA_CLOUD_DOWNLOAD_ORIGINS`（站点模型声明与分组请求头实时从数据库读取） |
| `apps/gateway` | `CODA_GATEWAY_DATABASE_URL` | 是 | 以 `codaGateway` 角色连接 SSO 数据库的连接串（§17.6）；不得复用 `CODA_SSO_DATABASE_URL`，超级用户、表所有者或能读取 SSO 私密列的角色会被拒绝启动 |
| `apps/gateway` | `CODA_SITE_A_PARTNER_CLIENT_ID` / `CODA_SITE_A_PARTNER_CLIENT_SECRET`（siteB 同理） | 站点有 `pts_` 会话时必填 | 与 SSO 同一组伙伴客户端（`readSitePartnerConfig` 优先整对读取 `PARTNER`，均未设时整对回退 `*_MUSIC_*`）。网关以它对 `pts_` 会话的模型调用、任务查询、权益读取与会话刷新做 S2S 签名，签名覆盖实际发送的字节；未配置时这类请求返回 503，绝不退回 Bearer。**生产 `生产机` 蓝绿发布使用服务器 `<服务器路径>{blue,green}.json`（不读仓库 `compose.yaml`），将 SSO 切到 `LOGIN_MODE=partner` 前必须先在蓝绿两槽配置中给 `gateway` 透传伙伴客户端变量** |
| `apps/gateway` | `CODA_GATEWAY_DATABASE_POOL_MAX` | 否 | 网关数据库连接池上限，默认 20，取值 2–200；须小于 PostgreSQL `max_connections` 减去 SSO 占用 |
| `apps/sso/server` | `CODA_SSO_TRUSTED_PROXIES` | 经代理部署时必填 | 逗号分隔的可信代理 IP 或 CIDR，缺省不信任转发头，禁止 `true`、主机名及 `/0` |
| `apps/sso/server` | `CODA_SSO_DATABASE_URL` | 是 | PostgreSQL 连接串 |
| `apps/sso/server` | `CODA_SSO_SECRET` | 是 | 64 位十六进制主密钥（32 字节），用于 AES-256-GCM 密封 |
| `apps/sso/server` | `CODA_SSO_BOOTSTRAP_ADMIN_EMAIL` | 首次初始化时必填 | 首个管理员邮箱（小写匹配），仅在库中无任何管理员时生效一次 |
| `apps/sso/server` | `CODA_SITE_A_ORIGIN` / `CODA_SITE_A_LABEL` | 可选 | `siteA` 地址与名称，默认 `https://aitreez.com` / `AITREEZ` |
| `apps/sso/server` | `CODA_SITE_B_ORIGIN` / `CODA_SITE_B_LABEL` | 地址必填 | `siteB` HTTPS 地址，名称可选，默认 `🍑Code` |
| `apps/sso/server` | `CODA_SITE_A_MODELS` / `CODA_SITE_B_MODELS` | 可选（首次启动种子） | 共享 schema 校验的模型声明 JSON 数组；仅当数据库 `upstreamSiteSettings` 尚无对应站点行时生效一次（未设置种入 `declaredModelsOnly=false`，非空数组种入 `declaredModelsOnly=true` 与声明行，空串或 `[]` 种入空白名单），初始化完成后重启不再覆盖数据库，日常在管理后台「模型与能力」「上游与分组」维护 |
| `apps/sso/server` | `CODA_SITE_A_MUSIC_CLIENT_ID` / `CODA_SITE_A_MUSIC_CLIENT_SECRET` | 启用伙伴音乐时必填 | `siteA` 音乐伙伴 OAuth 凭据 |
| `apps/sso/server` | `CODA_SITE_B_MUSIC_CLIENT_ID` / `CODA_SITE_B_MUSIC_CLIENT_SECRET` | 启用伙伴音乐时必填 | `siteB` 音乐伙伴 OAuth 凭据 |
| `apps/sso/server` | `CODA_SITE_A_LOGIN_MODE` / `CODA_SITE_B_LOGIN_MODE` | 可选 | 站点登录方式：`password`（默认，SSO 代收站点账密）或 `partner`（跳转站点授权 `coda.models`，Coda 合作站点协议）；`partner` 需配置伙伴客户端，且不能与同站点 `*_OIDC_*` 同时配置 |
| `apps/sso/server` | `CODA_SITE_A_PARTNER_CLIENT_ID` / `CODA_SITE_A_PARTNER_CLIENT_SECRET`（siteB 同理） | `LOGIN_MODE=partner` 时必填 | 站点伙伴客户端；未配置时回退同站点 `*_MUSIC_CLIENT_ID/SECRET`（站点只登记一个伙伴客户端）。配置后 `pts_` 会话凭据经 S2S 签名读取 `/api/partner/coda/v1/models/*`、刷新与退出，两种登录方式下都生效，切回 `password` 后已有伙伴会话仍可用到过期。网关须同时配置同一组伙伴客户端（见下方 `apps/gateway` 行） |
| `apps/sso/server` | `CODA_SITE_A_OIDC_*` / `CODA_SITE_B_OIDC_*`（`ISSUER`、`CLIENT_ID`、`CLIENT_SECRET`） | 启用跳转登录时三者必填 | 站点自有 OIDC 身份源的 issuer 与机密客户端凭据，见 §4.2；siteB 的 issuer 为 `https://sso.xpeach.codes/t/acme` |
| `apps/sso/server` | `CODA_CLOUD_DOWNLOAD_ORIGINS` | 推荐 | 逗号分隔的额外可信媒体下载 HTTPS Origin 白名单 |
| `apps/sso/server` | `CODA_TELEMETRY_ORIGIN` / `CODA_TELEMETRY_STATS_SECRET` | 启用「使用统计」时两者必填 | 匿名统计 Worker 的 HTTPS 根地址（如 `https://telemetry.codabot.app`）与读取汇总数据的共享密钥（32–256 位，同 Worker 的 `STATS_SECRET`）；都不配置时管理后台显示未配置，只配一个时启动失败 |
| `apps/desktop/server` (cloud) | `CODA_CLOUD_ORIGIN` | 是 | 工作台对外公共 HTTPS Origin |
| `apps/desktop/server` (cloud) | `CODA_SSO_ORIGIN` | 是 | 与 SSO 对外 Origin 完全一致 |
| `apps/desktop/server` (cloud) | `CODA_WORKBENCH_CLIENT_SECRET` | 是 | 工作台机密客户端（`codaWorkbench`）密钥 |

### 17.3 首次冷启动初始化（解决首个管理员注册前的发信与人机校验配置）

新数据库尚无管理员时，无法调用 `/api/sso/admin/*`，而首个管理员注册又依赖 Resend 发信与 Turnstile 校验。首次部署按以下步骤一次性写入基础配置：

1. 在目标机器创建权限为 `0600` 的普通 JSON 文件（严禁软链接，大小不超过 16 KiB）：
   ```bash
   umask 077
   cat > /tmp/ssoBootstrap.json <<'EOF'
   {
     "mail": {
       "from": "Coda Bot <noreply@example.com>",
       "apiKey": "re_xxxxxxxxxxxxxxxxx",
       "apiBaseUrl": "https://api.resend.com"
     },
     "turnstile": {
       "enabled": true,
       "siteKey": "0x4AAAAAAA...",
       "secretKey": "0x4AAAAAAA..."
     }
   }
   EOF
   chmod 600 /tmp/ssoBootstrap.json
   ```
2. 执行一次性冷启动脚本：
   ```bash
   bun run --cwd apps/sso/server bootstrap /tmp/ssoBootstrap.json
   ```
   脚本在单个 PostgreSQL 事务与 advisory lock 下验证：`users` 表为空、`ssoConfig` 尚未配置 `mail`、且人机验证已启用并具备所选供应商（默认 `turnstile`，或 `provider: "cap"` 下的 `cap.origin` 与三用途独立密钥）的完整配置；随后写入密封的 `mail`、`turnstile` 及开启状态的 `registration`。
3. 立即删除本地配置文件 `rm -f /tmp/ssoBootstrap.json`。
4. 启动 `apps/sso/server`（设置 `CODA_SSO_BOOTSTRAP_ADMIN_EMAIL`），在浏览器访问 `/sso/` 使用该邮箱完成注册、邮箱验证码核验与 TOTP 绑定；首个管理员自动获授 `role='admin'`，后续所有配置（EZpay、模型定价、渠道、OIDC 客户端等）均在管理面板内完成。

### 17.4 独立 SSO 容器部署

仓库根目录执行以下命令。`apps/sso/server/dockerfile` 只构建身份服务和对应前端，不构建桌面、Rust 音频模块或工作台；`apps/sso/server/compose.yaml` 启动 PostgreSQL 16、SSO 与模型网关（`apps/gateway/dockerfile`，SSO 健康后才启动），数据库没有对外端口，SSO 与网关只发布本机端口（默认 3010 与 3020，可用 `CODA_SSO_LOCAL_PORT`、`CODA_GATEWAY_LOCAL_PORT` 改）。反向代理和冻结工作台单独管理。

1. 在部署主机配置权限 `0600` 的环境文件（示例文件名 `ssoDeployment.env`），包含上表必填项及 `CODA_SSO_POSTGRES_PASSWORD`。SSO 连接串使用 `postgresql://codaSso:<URL编码后的数据库密码>@database:5432/codaSso`，密码必须与 PostgreSQL 配置一致；网关连接串 `CODA_GATEWAY_DATABASE_URL` 使用 `postgresql://codaGateway:<URL编码后的网关口令>@database:5432/codaSso`，口令按 §17.6 设置。主密钥应由安全随机源生成，并与数据库备份一起按独立权限备份；不要提交环境文件。
2. 构建镜像，先启动数据库：
   ```bash
   docker compose --env-file ssoDeployment.env -f apps/sso/server/compose.yaml build sso
   docker compose --env-file ssoDeployment.env -f apps/sso/server/compose.yaml up -d --wait database
   ```
3. 按 §17.3 准备真实的 `0600` 初始化 JSON。运行镜像不含源码，用打包后的入口执行一次性初始化；下面的临时 root 用户仅用于读取宿主机所属的 `0600` 文件，正式服务仍以 `bun` 用户运行：
   ```bash
   docker compose --env-file ssoDeployment.env -f apps/sso/server/compose.yaml run --rm --no-deps --user 0:0 --volume /absolute/path/ssoBootstrap.json:/run/ssoBootstrap.json:ro sso bun build/cloudSso/bootstrap.js /run/ssoBootstrap.json
   ```
   确认初始化成功后安全删除宿主机该临时文件。
4. 启动身份服务：
   ```bash
   docker compose --env-file ssoDeployment.env -f apps/sso/server/compose.yaml up -d --wait sso gateway
   docker compose --env-file ssoDeployment.env -f apps/sso/server/compose.yaml ps
   ```
   首次部署或升级到 `m023GatewayRole` 时，先只启动 `sso` 让迁移创建 `codaGateway` 角色，按 §17.6 设置口令后再启动 `gateway`。服务启动自动执行尚未应用的迁移；健康检查保留真实公共 Host 头。正式环境必须使用 HTTPS 对外 Origin，通过反向代理访问 `/sso/`，完成首个管理员注册与 TOTP 绑定。
5. 运维备份与停止：备份 PostgreSQL 的 `ssoPostgresData` 持久卷和密钥，不使用 `down --volumes`。临时验收结束执行 `docker compose ... down` 删除本次容器与网络，保留数据库卷；生产环境升级前先备份，并使用同一项目名与环境文件重新构建启动。

### 17.5 同 Origin 反向代理配置（Nginx 示例）

同 Origin 部署下，反向代理将 `/oidc/`、`/api/sso/`、`/sso/` 转发至 `apps/sso/server`（如 `127.0.0.1:3010`），将 `/v1/` 与 `/v1beta/` 转发至 `apps/gateway`（如 `127.0.0.1:3020`），其余路径转发至冻结工作台 `apps/desktop/server`（如 `127.0.0.1:3000`）。将 `CODA_SSO_TRUSTED_PROXIES`（SSO 与网关共用）设为 Express 实际接收到连接的代理地址：原生同机代理通常为 `127.0.0.1/32,::1/128`，Docker 端口映射下可能是专用网络网关地址，应按实际连接核对并仅信任该入口。不得无条件信任全部代理；可信入口必须覆盖 `X-Forwarded-For` 为自己确认的 `$remote_addr`，不追加客户端自带的值，以保证限流与审计使用真实来源。Host 校验始终使用配置的公共 Origin，不依赖转发 Host/Proto。

网关使用独立域名时（设置 `CODA_GATEWAY_ORIGIN=https://gateway.codabot.app`），另建一个 `server_name gateway.codabot.app` 的站点，将该域名的全部路径（或 `location ^~ /v1/` 与 `location ^~ /v1beta/`）按下例同样的头部转发到 `apps/gateway`；`auth.codabot.app` 上的 `/v1/` 与 `/v1beta/` 会被网关的 Host 校验拒绝，可从该站点移除。Gemini 客户端建议优先使用 `x-goog-api-key` 请求头，避免 `?key=` 查询串进入反向代理访问日志。

```nginx
server {
  listen 443 ssl http2;
  server_name auth.codabot.app;
  ssl_certificate /etc/nginx/tls/fullchain.pem;
  ssl_certificate_key /etc/nginx/tls/privkey.pem;

  client_max_body_size 200m;

  location ^~ /oidc/ {
    proxy_pass http://127.0.0.1:3010;
    proxy_http_version 1.1;
    proxy_set_header Host $http_host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_set_header X-Forwarded-Proto $scheme;
  }

  location ^~ /api/sso/ {
    proxy_pass http://127.0.0.1:3010;
    proxy_http_version 1.1;
    proxy_set_header Host $http_host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_set_header X-Forwarded-Proto $scheme;
  }

  location ^~ /v1/ {
    proxy_pass http://127.0.0.1:3020;
    proxy_http_version 1.1;
    proxy_buffering off;
    proxy_connect_timeout 360s;
    proxy_read_timeout 360s;
    proxy_send_timeout 360s;
    proxy_set_header Host $http_host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_set_header X-Forwarded-Proto $scheme;
  }

  location ^~ /v1beta/ {
    proxy_pass http://127.0.0.1:3020;
    proxy_http_version 1.1;
    proxy_buffering off;
    proxy_connect_timeout 360s;
    proxy_read_timeout 360s;
    proxy_send_timeout 360s;
    proxy_set_header Host $http_host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_set_header X-Forwarded-Proto $scheme;
  }

  location = /sso {
    return 302 /sso/;
  }

  location ^~ /sso/ {
    proxy_pass http://127.0.0.1:3010;
    proxy_http_version 1.1;
    proxy_set_header Host $http_host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_set_header X-Forwarded-Proto $scheme;
  }

  location / {
    proxy_pass http://127.0.0.1:3000;
    proxy_http_version 1.1;
    proxy_read_timeout 600s;
    proxy_send_timeout 600s;
    proxy_request_buffering off;
    proxy_set_header Host $http_host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_set_header X-Forwarded-Proto $scheme;
  }
}
```

### 17.6 网关数据库角色

迁移 `m023GatewayRole.sql` 创建 `NOLOGIN` 角色 `codaGateway`，只授予网关实际执行的 SQL 所需的表与列：会话（读取、更新密封凭据与撤销）、刷新令牌族（读取、撤销）、用户的状态与资料列、钱包、预扣、账本追加、积分批次、usage 记录（不能改写所属用户、租户与请求标识）、模型价格、定价来源与渠道 API Key，以及签名公钥。`signingKeys.sealedPrivateJwk`、`users` 的密码哈希 / TOTP / 恢复码 / 邮箱 / 角色、`oidcClients.secretHash`、`channels.sealedAccessToken` 与 `ssoConfig`、订单、管理审计等表一律不可读，因此网关被攻破也无法签发令牌或读取登录凭据。行锁所需的 UPDATE 权限只落在无业务含义的时间列上。迁移需要 SSO 的数据库用户具备 `CREATEROLE`（模板中的 `codaSso` 为初始化超级用户）。

设置登录口令（一次性，口令用安全随机源生成，只写入网关的环境变量）：

```bash
docker compose --env-file ssoDeployment.env -f apps/sso/server/compose.yaml exec database psql -U codaSso -d codaSso -c "ALTER ROLE \"codaGateway\" WITH LOGIN PASSWORD '<网关口令>'"
```

网关启动时用 `has_column_privilege` 核对连接角色：能读取上述任一私密列或 `ssoConfig`（含超级用户与表所有者）即拒绝启动。之后的迁移若让网关读写新的表或列，须在同一迁移中补充对 `codaGateway` 的授权，否则网关对应请求会因权限不足失败。网关不能读取 `channelCatalogs.catalog` 整列；端点声明经 `m040ChannelModelEndpoints` 的视图 `channelModelEndpoints` 读取，视图只含渠道、模型与 `supportedProtocols` / `supportedEndpoints` 两个声明字段。`m041RouteGroupPolicies.sql` 与 `m042GroupModelAndSiteDeclarations.sql` 授予网关对 `routeGroupPolicies`、`routeGroupModelPolicies`、`siteModelDeclarations`、`upstreamSiteSettings` 的只读 `SELECT` 权限（策略、站点声明与运行参数只由 SSO 在启动种子或管理事务 `ssoAdmin:write` 独占锁下写入）；`m030SiteGroupVisibility.sql`、`m032DropSiteGroupLabel.sql` 与 `m042GroupModelAndSiteDeclarations.sql` 授予网关对 `siteGroups`（分组 ID、隐藏状态、最近出现时间，仅可更新 `lastSeenAt`）与 `siteGroupModels`（`tenant`、`groupId`、`modelId`、`declaredEndpoints`、`lastSeenAt` 的 `SELECT`/`INSERT` 及 `declaredEndpoints`、`lastSeenAt` 的 `UPDATE`，无 `DELETE`）的观察目录最小写入权限；`m033UsageTelemetry.sql` 授予网关在预扣与结算时写入/更新 `usage.channelId` 与 `usage.telemetry`（仅含非敏感计量指标，不含任何凭据或请求正文）。

ACT：网关仍持有主密钥以解封数据库存储密钥，签名私钥等 SSO 私密数据与网关数据共用同一把数据密钥；隔离依靠列级授权，网关拿不到这些密文。若要做到即使数据库凭据外泄也无法解密，需把网关使用的数据改为独立派生密钥密封并迁移存量密文。

### 17.7 合作站点协议上线、回滚与标准分组头

生产机器 `生产机` 的蓝绿部署基础命令与门闸规则见 [`productionDeployment.md`](./productionDeployment.md)。由于 Coda 升级包已将音乐伙伴路径与签名头一次性切换为 `coda` 命名（`/api/partner/coda/v1`、`X-Coda-*`、`coda.music`），而 AITREEZ `codaPartnerV1` 下线了旧 `/api/partner/tone/*` 路径，**第 1 步与第 2 步须在同一维护窗口内紧凑连续执行**（间隔期内 `CODA_SITE_A_LOGIN_MODE=password` 的站点账密登录、模型调用、`coda` 与 `siteB` 均完全无感，仅 AITREEZ 音乐连接短暂不可用）。

1. **第 0 步：前置门闸核查与全量备份**：
   - 执行 `python3 -I <服务器路径> status` 与 `canHotUpdate`、`<服务器路径> can-hot-update`，记录当前活动槽位与三个运行镜像完整 `sha256`；核对 AITREEZ `security_setting.group_allow_ips` 已同时放行 Coda blue/green 网关（`<内网地址>`、`<内网地址>`）。
   - 执行 `<服务器路径>` 完成在线加密备份并备份 `<服务器路径>*.env`、`<服务器路径>{blue,green}.json`、`state.json`（`0600`）；在不动数据库/Redis 容器的前提下用 `pg_dump` 导出 AITREEZ 库的 `options` 与全部 `partner_*` 表。
2. **第 1 步：Coda 受控维护窗口升级（执行 `m040`–`m042` 迁移，保持 `CODA_SITE_A_LOGIN_MODE=password`）**：
   - **状态（2026-11-17）**：第 1–3 步已完成。Coda 生产当前 `live=green`、发布 `gatewayConversationTimeouts5`，`m040`–`m043` 已应用；AITREEZ 生产为 `v4.0.65`，`CODA_SITE_A_LOGIN_MODE=partner`，伙伴授权 URL 与 S2S 签名验证通过。第 4 步的生产配置已提前收窄为单头：只读核对当前 `siteA` / `siteB` 均为 `['X-Coda-Group']`；代码侧由 `m043StandardSiteGroupHeader` 固定该行为，待后续发布应用。执行记录见 [`productionDeployment.md`](./productionDeployment.md) 的 `v0.0.2-dev.14 受控迁移发布` 与 `AITREEZ v4.0.65 与 Coda partner 模式`。
   - 在 `<服务器路径>{blue,green}.json` 与 `<服务器路径>*.env` 双槽同步核对：`sso` 设 `CODA_SITE_A_LOGIN_MODE=password`、`CODA_SITE_B_LOGIN_MODE=password`（勿把配置了 `OIDC` 的 `siteB` 设为 `partner`）；**`gateway` 必须新增透传 `CODA_SITE_{A,B}_PARTNER_CLIENT_{ID,SECRET}` 与 `CODA_SITE_{A,B}_MUSIC_CLIENT_{ID,SECRET}` 共 8 项**；确认未残留意外的 `CODA_SITE_{A,B}_MODELS=[]`（未设置时首次种子自动写入 `declaredModelsOnly=false` 与标准请求头 `['X-Coda-Group']`）。
   - **迁移门闸硬性约束**：本次升级包含 `m040`–`m042` 数据库迁移及 `seedUpstreamSiteDeclarations` 首次写入，按 `AGENTS.md` 与 [`productionDeployment.md`](./productionDeployment.md) 规则**严禁传 `--compatible` 绕过自动热更新门闸**。须先在隔离网络基于生产 PostgreSQL 快照预演迁移与网关最小权限自检，经用户确认进入受控维护窗口后：开启维护入口 503 并排空在途请求 → 按 Web、Gateway、SSO 顺序停旧槽 → 执行切流前冷备并验签 → 启动新槽 SSO 完成 `m040`–`m042` 迁移与首次种子并健康检查通过 → 按顺序启动新槽 Gateway（通过 `assertLeastPrivilege` 自检）与 Web 并核验健康 → 切换 Nginx 指向新槽、开放入口观察 ≥ 60 秒并更新 `state.json` / `compose.current.json` 基线。核验三服务健康、重启数 0，OpenAI/Anthropic/Gemini 模型列表与账密调用正常。
3. **第 2 步：AITREEZ 生产升级（合入 `codaPartnerV1` 并启用 `models_scope_enabled`）**：
   - 将 `codaPartnerV1`（含 `coda_usable_groups` 迁移、`codaPartnerV1` 协议与 `tone. → coda.` 范围迁移、授权页文案及 Cap 隐藏断连忽略 `reset` 修复）合入 `上游合作站点` 构建镜像并经 `<服务器路径>` 蓝绿发布（严禁重建 postgres/redis）。
   - 核验启动自动迁移：`GET https://aitreez.com/api/pricing` 输出 `coda_usable_groups` 且无 `toneagent_usable_groups`；`partner_sessions` / `partner_grants` 中 `tone.` 已迁为 `coda.`；`/api/partner/tone/v1/*` 返回 404。
   - 确认 `<合作方密钥变量>` 与 Coda 伙伴密钥一致，在 AITREEZ 后台保存并回读 `partner_tone_setting`：`enabled = true`、`models_scope_enabled = true`、`client_display_name = "Coda"`、`skip_consent = false`（生产强制要求用户首次显式同意），`redirect_uris` 同时包含 `https://auth.codabot.app/api/sso/sites/federation/callback` 与 `https://auth.codabot.app/api/sso/music/connection/callback`。核验存量音乐连接免重绑可用、新建音乐连接授权正常。
4. **第 3 步：切换 `CODA_SITE_A_LOGIN_MODE=partner` 并验收端到端签名链路**：
   - 待第 1 步后的 30 分钟保留槽保护窗口期满且确认数据库无新迁移后，在 `<服务器路径>*.env`（双槽一致）将 `CODA_SITE_A_LOGIN_MODE` 改为 `partner`（`siteB` 仍保持 `password`），使用同一组三个固定镜像完整 ID 按标准蓝绿流程执行 `deploy.py prepare --compatible ...` 与 `deploy.py activate --observeSeconds 60` 平滑切槽生效（不得绕过 `deploy.py` 手工 `docker compose` 重建单个活动容器）。
   - 验收：SSO 登录页选 AITREEZ → 302 跳转 `https://aitreez.com/oauth/coda/authorize`（`scope=coda.models`）→ 拒绝优雅返回不死循环、同意后进入原同一 Coda 用户 UUID；网关调用流式文本/Responses/向量/图片返回 200，AITREEZ 日志令牌名为 `CODA`、`TokenId = 0` 且命中所选分组；退出 Coda 不影响同账号音乐连接；升级前未过期的旧账密会话继续按 Bearer 正常可用至过期。
5. **第 4 步：代码侧固定标准分组请求头**：
   - 生产 `siteA` / `siteB` 的 `upstreamSiteSettings.groupHeaders` 已只读确认为 `['X-Coda-Group']`。后续发布通过 `m043StandardSiteGroupHeader` 将其他存量双头或旧头配置统一改写为标准头并递增修订号，随后把列默认值与 `CHECK` 约束固定为该项；该迁移已随 `siteRoutePolicyFixes` 发布应用，`@coda/identity`、管理保存与后台界面不再提供 `X-ToneAgent-Group`。
   - 本迁移属于数据库结构变更，发布时沿用受控维护窗口，不传 `--compatible` 绕过门闸。旧版 Coda 镜像仍能读取标准单头配置，但新版不再提供恢复旧头的界面或配置路径。
6. **分级快速回滚预案**：
   - **第 4 步回滚**：按蓝绿恢复流程回退应用镜像即可，旧版读取 `['X-Coda-Group']` 不受影响；不得手工恢复旧头或回灌数据库覆盖新数据。
   - **第 3 步回滚**：双槽同步将 `CODA_SITE_A_LOGIN_MODE` 改回 `password` 后经 `deploy.py prepare --compatible ...` 与 `deploy.py activate` 切槽恢复（网关保留伙伴密钥，已签发的 `pts_` 会话仍可用至过期，新登录立即恢复账密）；若需紧急阻断全部伙伴模型调用，在 AITREEZ 后台将 `partner_tone_setting.models_scope_enabled` 设为 `false`（已有 `pts_` 立即 401，音乐连接不受影响）。
   - **第 2 步回滚**：若须切回仅识别 `tone.*` 与 `toneagent_usable_groups` 的旧版 AITREEZ 槽位，切流前须按顺序：① 删除含 `coda.models` 的 `partner_sessions` 记录并从 `partner_grants.scope` 中剥离 `coda.models`；② 将存量 `partner_sessions.scope` 与 `partner_grants.scope` 中的 `coda.` 反向改写回 `tone.`；③ 在旧槽实例启动加载前（或启动后经旧版管理接口）回补 `options` 表的 `group_ratio_setting.toneagent_usable_groups`，经 `<服务器路径>` 切回保留旧槽并与 Coda 第 1 步前镜像同步回退（严禁导入整库旧备份覆盖新订单与消费记录）。
   - **第 1 步回滚**：因生产库已应用 `m040`–`m042`（`schemaMigrations` 与新增表/视图已变化，会触发 `deploy.py` 对称 schema 保护门），回退上一版镜像须按 [`productionDeployment.md`](./productionDeployment.md)「失败与恢复」的手工受控流程执行：维持维护入口 503 并停新槽 → 人工核对当前库仅含 `m040`–`m042` 纯新增视图/表且 `siteGroups.hidden` 已双写兼容、SQLite 完整性无误（严禁回灌旧数据库备份覆盖切流后的新账本与订单）→ 按保存的旧槽配置顺序启动第 0 步记录的上一版 SSO、Gateway、Web 固定 `sha256` 镜像并验证健康 → 恢复 `nginxBefore.conf` 重载切流、核对 TLS 与部署标头后恢复 `stateBefore.json`。

## 18. 已验证范围与未验证边界

- 2026-11-10 登录验证码与响应头修复已部署至 Linux 构建机，已完成类型检查、构建、17 次公网负向请求及固定来源限速验证；根因分析、部署镜像与浏览器验证限制见 [SSO 安全修复记录](./ssoAuthSecurity.md)。本次未完成真实验证码成功登录和重放验证，不覆盖下列历史未验证边界。
- 2026-11-10 15:07 UTC 将工作区全部改动（站点分组条目、站点分组显示、通行密钥双重验证等）同步部署至 Linux 构建机：同步前核对 旧开发机 代码目录除本次 52 个改动文件外与 `HEAD` 一致，旧文件备份为 `backups/codaSrcBefore20261110T150435Z.tgz`；SSO 镜像 `e23804832730` 启动健康，迁移 `m029PasskeyTwoFactor`、`m030SiteGroupVisibility` 已应用；网关镜像 `ffa8025fccf2` 通过启动权限自检，`siteGroups` 列授权与迁移一致；Web 工作台镜像 `96f1c61c75b9` 同时重建上线。三个容器重启计数均为 0、近 10 分钟日志无错误；部署时 `siteGroups` 尚为空，需 XPeach 用户读取一次模型后后台才有分组可选。公网 `/api/sso/status`、`/sso/admin/siteGroups`、OIDC 发现文档为 200，`https://web.codabot.app/` 为 200，未认证的后台读取、工作台 `/api/cloud/auth/me` 与 `/v1/models` 为 401，`/sso/` 引用的 JS 与本地构建逐字节一致。未完成：后台页面浏览器实测、真实 XPeach 账号调用、通行密钥真机注册。
- 2026-11-10 15:59 UTC 将后台侧栏合并与双重验证并存部署至 Linux 构建机：只同步本次 19 个改动文件并删除已改名的 `passkey/challenge.ts`，同步后逐文件校验一致，旧文件备份为 `backups/codaSrcBefore20261110T155902Z.tgz`；只重建 `codasso` 的 SSO（镜像 `3fb941d2942b`），网关与 Web 工作台未变。迁移 `m031TwoFactorCoexist` 已应用、`usersTwoFactorStateCheck` 生效，原有 1 个 TOTP 用户与 1 个通行密钥用户的状态保留；SSO 重启计数 0、启动日志无错误。公网 `/api/sso/status`、`/sso/admin/clients`、OIDC 发现文档为 200，未认证的 `/auth/me`、`/account/passkey/stepUp` 与 `/v1/models` 为 401，`/sso/` 引用的 JS 与本地构建一致。未完成：登录后的浏览器实测（由用户自行测试）。
- 2026-11-10 16:26 UTC 将人工调账并入用户编辑弹层部署至 Linux 构建机：同步本次 4 个 SSO 前后端改动文件，旧文件备份为 `backups/codaSrcBefore20261110T162605Z.tgz`；重建 `codasso` 的 SSO（镜像 `49e6d2db9ca7`），健康检查通过、重启计数 0，网关与 Web 工作台保持不变。公网 `/api/sso/status`、`/sso/admin/users` 为 200，未认证的 `/api/sso/admin/read?section=users` 为 401，`/sso/` 引用的 `index-Cx10TEC8.js` 与 `index--L9en2q5.css` 与本地构建一致。未完成：管理员登录后的浏览器调账实测。
- 2026-11-11 移除站点分组介绍读取与后台「分组名称」列并部署至 Linux 构建机：`@coda/identity/newApi` 不再读取 `user/self/groups` 的 `desc` 与 `pricing.usable_group` 的分组介绍文本，移除 `SiteModelMetadata.groupLabel`；多分组条目在模型选择栏只标出分组 ID（` · <groupId>`），不再显示分组介绍；新增迁移 `m032DropSiteGroupLabel` 删除 `siteGroups.label` 列，后台「🍑Code 分组显示」去掉「分组名称」列、仅展示分组 ID、显示开关与最近出现时间。同步 7 个改动文件至 Linux 构建机 并重建 `codasso` 的 SSO（镜像 `822719f1e630`）与网关（镜像 `57dd0d21b10c`），迁移 `m032` 已应用，`codaGateway` 角色读写 `siteGroups` 核验通过，两容器健康运行、重启计数 0，公网 `/api/sso/status`、`/sso/admin/siteGroups` 为 200，未认证管理读取与 `/v1/models` 为 401，前端产物 `index-CemZ2nfZ.js` / `index-COE1bqSw.css` 与本地一致。限制：未在已登录管理员浏览器会话与真实 XPeach 桌面会话目视核对。
- 2026-11-11 升级 SSO 管理后台「模型调用计量」行内与「日志详情」弹层并部署至 Linux 构建机：新增迁移 `m033UsageTelemetry` 为 `usage` 增加 `telemetry` JSONB 列并补齐 `codaGateway` 对 `channelId`/`telemetry` 的写入与合并更新授权；网关在流式/非流式及异步任务入口采集 `stream`、`requestPath`、`reasoningEffort`、首字耗时 `firstTokenMs`、总耗时 `durationMs`、上游来源与站点分组价格摘要；管理查询 `adminUsageView` 关联 `users`、`holds`、`channels`、`billingGroups` 并解析 `billingExpr` 命中阶梯与分档价格表；前端新增 `usageTableCell.vue`、`usageDetailModal.vue` 与 `usageFormat.ts`，实现十列紧凑行内排版与分卡片「日志详情」弹窗。类型检查、构建、本地预览深浅色视觉核验及 Linux 构建机 部署验证通过（SSO 镜像 `2e4453b13863`、网关镜像 `ba04355307e2`），迁移 `m033` 已应用，`codaGateway` 写入与合并 `telemetry` 及真实历史记录关联查询通过，公网 `/sso/admin/usage` 静态资源 `index-NjUQ7Qu0.js` / `index-CeJsPQ8D.css` 与本地一致。限制：历史已落库记录不含新采集的首字耗时与流标记（显示 `-`），新请求起完整记录。
- 2026-11-12 接入自托管 Cap 人机验证（与 Cloudflare Turnstile 持久化二选一）并部署至 Linux 构建机：扩展 `ssoConfig.turnstile` 支持 `provider` 与 `cap.{origin,login,register,resetPassword}`，Coda 供应商单选无自动回退，外部站点人机验证由其上游独立要求；三用途独立 Site Key 禁重并按 `ssoConfig:cap:secret:<origin>:<action>:<siteKey>` 独立密封，跨供应商旧页面令牌前缀不匹配本地拦截返回 409 `captcha_config_changed`；API 使用静态严格 CSP，HTML 按 Coda 生效供应商动态下发 CSP，Cap 模式注入单次随机 `nonce`（`CAP_SCRIPT_NONCE` + `CAP_CSP_ORIGIN`）并固定保留 `https://challenges.cloudflare.com` 白名单以支持同页 AITREEZ 上游 Turnstile；前端 `<cap-widget>` 配置官方 `zh-cn` 与全自托管 WASM/HashWX/pako（`xpCN` 新增 `/assets/pakoInflate.js` 托管 `pako@2.1.0`，SHA-256 `fa226c8e…308f8bb43`）。`xpCN` 已创建三用途正式密钥（`f7bba9500e`、`2721b97241`、`af60b7a219`，`hashwx` + `instrumentation`，CORS 锁定 `https://auth.codabot.app`）并经 `storageKey` 解封 `dataKey` 密封写入 `Linux 构建机`（原配置备份于 `<服务器路径>` `0600`），首次重建 `codasso-sso-1`（镜像 `bc44bdf7c491`，重启计数 0，前端产物 `index-D758uwGF.js` / `index-Bu6JI3UE.css` 与本地一致），容器内按 `database.ts` 同构 AES-256-GCM 流程回读解封 4 把密文通过（直接挂载宿主机源码树调用 `createSsoDatabase` 因宿主机未安装根工作区 `zod` 报错，按规则未绕行重跑）。用户在后台将 Coda 生效供应商切换为 Cap 后，针对同页 AITREEZ 登录受 CSP 拦截问题仅单文件同步 `apps/sso/server/src/app.ts`（原镜像备份为 `codasso-sso:backup-before-cap-csp-20261112`、原文件备份于 `<服务器路径>`）并重建 `codasso-sso-1`（新镜像 `2e9ac910b51d`，健康运行、重启计数 0，`codasso-gateway-1` 未受影响）：公网 HTML CSP 已确认同时放行 `https://cap.quanyin.art` 与 `https://challenges.cloudflare.com`（保留 `nonce`、`wasm-unsafe-eval`、`worker-src blob:` 与 `frame-src 'self'`），API/OIDC CSP 仍无外部源，`coda` 保持 `provider: "cap"`、`siteA` 保持上游 `turnstileSiteKey`。限制：AITREEZ 页面的 Cloudflare Turnstile 挑战渲染与完整登录待主线程浏览器验收，未在此处记为已通过；`capd 4.0.7` 管理后台无官方中文界面开关。
- 2026-11-12 Cap 接入补充验收：独立比对原配置备份，CF Site Key 与密文均未改变，三用途 Cap 配置齐全且 Site Key 互异；SSO 前端产物与本地构建逐字节一致，Linux 构建机 到 Cap 的 HTTPS 健康接口返回 200。AITREEZ CSP 修复部署后的浏览器复核遇到站点选项短暂不可用，未完成 CF 挑战渲染与真实账号登录；随后单独查询 AITREEZ 选项及上游状态接口均为 200。Cap 模式完整登录/发码链路仍未实测，不将连通性、编译和协议检查计为端到端通过。源码 checkpoint 为 `checkpoint/20261112/ssoCapProvider/01`，不包含远端凭据和运行数据。
- 2026-11-12 开放 AITREEZ（`siteA`）分组显示开关编辑页并部署至 Linux 构建机：`@coda/sso-data/siteGroups` 将 `siteGroupVisibilityTenants` 扩展为 `["siteA", "siteB"]`，`readSiteGroups` 支持按 `tenant` 校验与单租户 SQL 过滤；管理后台新增独立页面「AITREEZ 分组显示」（`/sso/admin/siteAGroups`），与「🍑Code 分组显示」（`/sso/admin/siteGroups`）按各自站点隔离读取、保存与审计。全仓 60 个工作区 `typecheck` 及 SSO 前后端、网关构建通过，经 Astra（`group/astra`）预审与第 1 轮代码审查签收通过。已同步至 Linux 构建机 重建 `codasso-sso-1`（新镜像 `39fcb9dea831`，原镜像备份为 `codasso-sso:backup-before-sitea-groups-20261112`）与 `codasso-gateway-1`（新镜像 `a666f0e5ecc6`，原镜像备份为 `codasso-gateway:backup-before-sitea-groups-20261112`），两容器健康运行、重启计数 0，公网 `/api/sso/status`、`/sso/admin/siteAGroups`、`/sso/admin/siteGroups` 返回 200，未认证管理读取与 `/v1/models` 返回 401，线上静态产物 `index-CRm0G-iG.js` / `index-imw21v7R.css` 与本机构建逐字节一致。限制：首次部署后需待 AITREEZ 用户读取一次权益后后台才收集到可选分组；未在已登录管理员浏览器会话与真实 AITREEZ 账号下端到端点击实测；上游定价元数据读取失败退回无分组元数据列表时 `hideSiteGroups` 保留无 `group` 标记的模型属既有行为。
- 2026-11-12 基于 `v0.0.2-dev.3`（`a7a30e6`）全量重建部署 Linux 构建机 身份、网关与 Web 工作台：修正 `<服务器路径>` 的 `origin` 远端地址并检出 `origin/dev`，覆盖前备份 PostgreSQL 数据库（`codaSsoBefore002Dev3-20261112.dump`）、原运行镜像（`*:backup-before-002dev3-20261112`）与此前手工同步文件；经 `deploy.sh` 重建 `codasso-sso-1`（镜像 `21bb706136d3`，包含站点小分组分类映射 `siteSubgroupCategory`）、`codasso-gateway-1`（镜像 `0a878ea59d99`，包含上游 5xx 转 503 脱敏日志与移除站点租户熔断）及 `codaweb-web-1`（镜像 `7f3f8a7f46b3`）。三个容器全部正常运行、重启计数 0（SSO `healthy`），公网 `/api/sso/status`、`/oidc/.well-known/openid-configuration`、`/sso/` 与 `https://web.codabot.app/` 返回 200，未认证 `/v1/models` 与 `/api/cloud/auth/me` 返回 401；同期重新部署 Cloudflare 上的 `coda-site`、`coda-feedback`、`coda-telemetry` 与 `coda-relay`。限制：未在已登录真实 AITREEZ 会话下做浏览器端目视核验。
- 2026-11-12 基于 `v0.0.2-dev.4`（`e89992a4`）重建部署 Linux 构建机 网关（Issue #10 在线流式空闲续期修复）：`/v1/chat/completions` 流式请求改为 120s 响应头等待、120s 分块空闲超时与 600s 总时长上限（非流式保持 120s），备份原镜像 `codasso-gateway:backup-before-002dev4-20261112`（`0a878ea59d99`）后经 compose 重建 `codasso-gateway-1`（新镜像 `127191420635`），容器正常运行、重启计数 0，公网未认证 `/v1/models` 返回 401。
- 2026-11-12 11:50 UTC 基于本地 `dev`（`038ddf9`，含 `adaptiveChatResponses` 与 `multiGroupModels`，未推送 GitHub，经 git bundle 同步）重建部署 Linux 构建机 身份、网关与 Web 工作台：`<服务器路径>` 由 `198555b` 切到游离的 `038ddf9`（切换前逐字核对原有 4 个 dockerfile 未提交改动与目标提交一致后才丢弃）；部署前备份三服务镜像（`codasso-sso`、`codasso-gateway`、`codaweb-web` 的 `backup-before-multigroup-20261112` 标签，`c8446e90fb80`、`3a565083140c`、`013ef69c7eba`）与数据库（`<服务器路径>`）；经 `deploy.sh` 重建 `codasso-sso-1`（`c7841cf55da8`，healthy）、`codasso-gateway-1`（`8769c984ab31`）、`codaweb-web-1`（`34ef5a7e3d2d`），重启计数均为 0，启动后日志无错误。迁移 `m036ModelBillingGroups` 已执行，`modelBillingGroups` 回填 104 行，与部署前可路由模型数一致（未归属 147 个不变），残留冲突记录 0，10 个分组名称不区分大小写互不重复；以 `codaGateway` 角色执行网关派发同结构的归属连接查询返回 104 行。公网 `/api/sso/status`、`/sso/`、`web.codabot.app/` 返回 200，未认证 `/v1/models` 返回 401。限制：当前分组之间没有重叠模型，未在 Linux 构建机 新建重叠分组（会在上游站点签发新的分组密钥），也未以真实账号调用验证非主分组条目；`dev` 推送后部署目录需改回 `origin/dev`。
- 2026-11-12 12:31 UTC 基于本地 `1272db9`（`modelPreferredProtocol`，未推送 GitHub，经 git bundle 同步标签 `checkpoint/20261112/modelPreferredProtocol/01`）重建部署 Linux 构建机 身份、网关与 Web 工作台：`<服务器路径>` 由 `038ddf9` 切到游离的 `1272db9`，工作树干净；未包含之后的 `e35aa26`（`groupRatioDiscount`，含迁移 `m037`）与 `60605e6`。按开发环境约定未备份。`deploy.sh` 在 Web 工作台镜像解包时本机 SSH 超时断开（退出码 255），远端 Docker 已完成重建：`codasso-sso-1`（`b8ca1b877dc9`，healthy）、`codasso-gateway-1`（`0266c1cf18cd`）、`codaweb-web-1`（`8f5e7391744c`）均运行新镜像，重启计数 0，近 10 分钟日志无错误。本次无迁移；`modelPrices` 中 92 个文本模型有 87 个带同步的 `supportedProtocols`，尚无 `preferredProtocol`。公网 `/api/sso/status`、`/sso/`、`web.codabot.app/` 返回 200，未认证 `/v1/models` 返回 401；线上 SSO 后台脚本含「首选协议」，三服务后端包含 `preferredProtocol` 处理。限制：未以管理员身份在线上后台保存首选协议，也未以真实账号经网关调用验证协议顺序。
- 2026-11-12 12:43 UTC 基于本地 `dev` 最新 `d4baea9`（代码同 `60605e6`，含 `groupRatioDiscount` 与 `qqGroupMentionPolicyAndRemoveOnebot`，未推送 GitHub，经 git bundle 同步标签 `checkpoint/20261112/modelPreferredProtocol/02`）重建部署 Linux 构建机 身份、网关与 Web 工作台：`<服务器路径>` 由 `1272db9` 切到游离的 `d4baea9`，工作树干净，按开发环境约定未备份；`deploy.sh` 改为在 Linux 构建机 上 `setsid nohup` 脱离 SSH 运行（日志 `/tmp/codaDeployLatest.log`），退出码 0。`codasso-sso-1`（`dd0eab5fac69`，healthy）、`codasso-gateway-1`（`3c0f1886fd7a`）、`codaweb-web-1`（`35a4f92c096c`）重启计数 0，近 15 分钟日志无错误。迁移 `m037BillingGroupDiscount` 于 12:43:14 执行：`billingGroups.discountBps` 为 INTEGER、非空、默认 10000，现有 11 个分组均为 10000；`codaGateway` 对该列 SELECT 为真、UPDATE 为假，以该角色读取 11 行正常。公网 `/api/sso/status`、`/sso/`、`web.codabot.app/` 返回 200，未认证 `/v1/models` 返回 401；线上 SSO 后台脚本含「折扣」与「首选协议」，SSO 与网关后端含 `discountBps`、`originalGroupRatio`、`preferredProtocol`。限制：未在线上后台设置折扣或首选协议，也未以真实账号预扣结算或经网关调用验证。
- 2026-11-12 13:41 UTC 基于本地 `dev` 最新 `3a198fe`（含 `groupDelete` 的 `5637536` 与 `deepseekPromoRemoval`，未推送 GitHub，经 git bundle 同步）重建部署 Linux 构建机 身份、网关与 Web 工作台：`<服务器路径>` 由 `d4baea9` 切到游离的 `3a198fe`，工作树干净，按开发环境约定未备份。部署脚本先构建三服务镜像，再停旧网关（13:43:46），最后经 `deploy.sh` 重建，SSO 完成迁移并健康后才启动新网关，避免旧网关读取已删除的活动表；在 Linux 构建机 上脱离 SSH 运行，退出码 0（日志 `/tmp/codaDeployLatest.log`）。`codasso-sso-1`（healthy）、`codasso-gateway-1`、`codaweb-web-1` 重启计数 0，部署后日志无错误。迁移 `m038ModelPrimaryGroupRetired` 与 `m039RemoveDeepseekPromo` 于 13:43:55 执行：`primaryGroupRetired` 为非空布尔、默认 false，251 个模型均未标记（105 个有主分组）；`deepseekPromoConfig`、`siteCodaLinks`、`siteRebates` 与 `usageSiteSucceededTextCreatedIdx` 已删除，账本中没有 `referenceType='siteRebate'` 的赠分记录；11 个分组与 110 条归属不变，以 `codaGateway` 角色执行归属连接查询返回 110 行，该角色对 `modelPrices` 只读。公网 `/api/sso/status`、`/sso/`、`web.codabot.app/` 返回 200，未认证 `/v1/models` 与已删除的 `/api/sso/account/siteRebate/status` 返回 401（账户接口先校验会话）；线上 SSO 前端脚本 `index-CqQxMmjv.js` 与本地构建一致，含「删除分组」，不含「DeepSeek 活动」与「领返利」。限制：未在线上后台实际删除分组，未以真实账号预扣结算或调用模型；已登录时访问已删除接口应返回 404，未验证。
- 2026-11-13 基于 `v0.0.2-dev.9`（`dd4b808`）同步 `<服务器路径>` 至 `origin/dev` 并经 `deploy.sh` 全量重建部署 Linux 构建机 身份、网关与 Web 工作台（包含网关 `/v1/images/edits` multipart 路由及 `codaweb-web` 前端更新，无新数据库迁移）。`codasso-sso-1`（镜像 `6df17c83d7a2`，healthy）、`codasso-gateway-1`（镜像 `f519b150f447`）与 `codaweb-web-1`（镜像 `61f70efd0881`）重启计数均为 0，启动耗时分别为 108ms / 48ms / 87ms；容器内 `/app/build/gateway/index.js` 含 `/images/edits` 路由，公网 `auth.codabot.app/api/sso/status`、`/oidc/.well-known/openid-configuration`、`/sso/` 与 `web.codabot.app/` 返回 200（静态入口 `assets/index-DYBW6ksi.js` 与容器产物一致），未认证 `gateway.codabot.app/v1/models`、`POST /v1/images/edits` 与 `web.codabot.app/api/cloud/auth/me` 返回 401。限制：未用真实已登录账号经在线网关实测 `/v1/images/edits` 参考图生图或接力全权限操作；Cloudflare Workers（`site`/`feedback`/`telemetry`/`relay`）自 `0.0.2-dev.6` 以来无改动，本次未重部署。
- 2026-11-13 基于 `v0.0.2-dev.10`（`a231005`）把 Linux 构建机 部署仓库 `<服务器路径>` 从 `885cd87` 快进到 `origin/dev`，只重建重启 Web 工作台 `codaweb-web-1`（`docker compose --env-file codaWebDeployment.env -f codaWebCompose.yaml up -d --build --remove-orphans`），使 `apps/lite/server` 中继的旧格式设备记录清理与 `apps/desktop/web` 前端更新生效，无新数据库迁移。SSO 与网关自 `dd4b808` 起无代码改动，本次未重建，`codasso-sso-1` 与 `codasso-gateway-1` 保持原容器运行。新镜像 `7c96e7992009`，`codaweb-web-1` 重启计数 0、启动耗时 90ms、日志无错误；容器内 `/app/build/liteServer/index.js` 含 `idScheme`，`webWorkbench` 产物含「条提醒」与「没有匹配的模型」；公网 `web.codabot.app/` 与 `auth.codabot.app/api/sso/status` 返回 200，页面入口 `assets/index-D1XOIwQk.js` 与容器一致，未认证 `/api/cloud/auth/me` 返回 401。未用真实已登录账号实测 Web 接力与新设备标识；`apps/feedback`（Cloudflare Worker 与 D1 迁移 `m003FeedbackImages.sql`）仍未部署；未核对 `apps/lite/relayWorker` 是否需要同步同样的清理逻辑。
- 2026-11-13 14:31 UTC 基于本地 `373a2c8`（`videoUsagePricing`，未推送 GitHub，经 git bundle 同步标签 `checkpoint/20261113/videoUsagePricing/01`）只重建部署 Linux 构建机 身份与网关：`<服务器路径>` 由 `a231005` 切到游离的 `373a2c8`，工作树干净，期间本地新增提交只改 `packages/contracts` 一行 Agent 类型，不进 SSO 与网关镜像；按开发环境约定未备份。在 Linux 构建机 上脱离 SSH 运行 `docker compose -p codasso … up -d --build`，退出码 0（日志 `/tmp/codaDeployVideoPricing.log`），`codasso-sso-1`（镜像 `ec26a0a84703`，healthy）与 `codasso-gateway-1`（镜像 `627a210f75db`）重启计数 0，启动后日志无错误；本次无数据库迁移。Web 工作台未重建，工作台里的视频价格展示要等下次重建 `codaweb` 才生效。为让新规则立即生效，把 AITREEZ 渠道目录的 `lastAttemptAt` 前移 31 分钟，14:34:55 由新容器重新拉取目录并重算：18 个视频模型均为 `perCall`，`pricingPerCallText` 为空、`pointsPerCall` 为 0，`pricingBillingExpr` 为上游任务表达式（如 veo-3.1-quality `tier("base", u("seconds") * 0.3)`）；其余 129 个已同步模型价格不变，9 个本地分组的归属数与重算前一致。管理员已于 14:05:48 UTC 删除本地分组「视频生成」，并于 14:05:52 隐藏 siteA「视频分组」，所以视频模型当前未归属任何计费分组、不可调用；重建分组后，主分组已退役的模型只能经分组条目 ID 调用。限制：未实际提交付费视频任务，预扣与结算只经本机手动计算核对。
- 2026-11-13 基于本地 `2521a75`（`videoModelRegistration`，未推送 GitHub，经 git bundle 同步标签 `checkpoint/20261113/videoModelRegistration/01`）只重建部署 Linux 构建机 身份服务：`<服务器路径>` 由 `373a2c8` 切到游离的 `2521a75`，在 Linux 构建机 上脱离 SSH 运行 `docker compose -p codasso … up -d --build sso`，退出码 0（日志 `/tmp/codaDeployVideoRegistration.log`）。`codasso-sso-1`（镜像 `ef79448357ee`，healthy）重启计数 0、启动后日志无错误；网关未改动、未重建（仍为 `627a210f75db`）；本次无数据库迁移。容器内服务端产物含 `/api/sso/admin/videoModels` 路由，前端产物含待登记提醒弹窗；公网未登录请求该接口返回 401，`/api/sso/status` 返回 200。限制：需管理员登录，未在浏览器实测弹窗；按当前数据应提醒 12 个 `-03` 视频模型待登记。
- 2026-11-13 15:32 UTC 基于本地 `5e21ae7`（`allModelRegistration`，未推送 GitHub，经 git bundle 同步标签 `checkpoint/20261113/allModelRegistration/01`）只重建部署 Linux 构建机 身份服务：`<服务器路径>` 由 `13fd969`（`video03Registration`，该会话已重建身份、网关与 Web 工作台）切到游离的 `5e21ae7`，在 Linux 构建机 上脱离 SSH 运行 `docker compose -p codasso … up -d --build sso`，退出码 0（日志 `/tmp/codaDeployAllModelRegistration.log`）。`codasso-sso-1`（镜像 `8a97a373410b`，healthy）重启计数 0、启动后日志无错误；网关未重建（`c982109679b3`）；本次无数据库迁移。容器内服务端产物含 `/api/sso/admin/pendingModels` 且不再含旧 `videoModels` 路由，前端产物含全模型待登记提醒；公网未登录请求新接口返回 401，`/api/sso/status` 返回 200。按当前数据应提醒 100 个模型待核对（图片 7、文本 93），视频已由 `video03Registration/01` 全部登记、音乐全部有档案。限制：未用管理员账号在浏览器实测弹窗。
- 2026-11-13 15:26 UTC 基于本地 `13fd969`（`video03Registration`，未推送 GitHub，经 git bundle 同步标签 `checkpoint/20261113/video03Registration/01`）重建部署 Linux 构建机 身份服务、网关与 Web 工作台：`<服务器路径>` 由 `2521a75` 切到游离的 `13fd969`，在 Linux 构建机 上脱离 SSH 依次运行 `docker compose -p codasso … up -d --build sso gateway` 与 `docker compose -p codaweb -f codaWebCompose.yaml up -d --build web`，均退出码 0（日志 `/tmp/codaDeployVideo03.log`）。网关 `codasso-gateway-1`（镜像 `c982109679b3`）与 Web 工作台 `codaweb-web-1`（镜像 `e073c2909b30`）重启计数 0、启动后日志无错误，产物均含 `video-03` 登记的模型 ID；身份服务随后由上一条 `5e21ae7`（含本提交）覆盖。以 旧开发机 数据库中定价同步已收录的 18 个视频模型核对 `findVideoChannelAdapter`：`video-03` 认领 12 个、`flow2api` 认领 6 个，待登记 0；公网 `/api/sso/status` 200、网关未带令牌 401、工作台入口 200。限制：「视频生成」计费分组已被删除，视频模型当前不可调用，未发起付费生成。
- 2026-11-16 至 2026-11-17 完成上游统一管理架构改造（阶段 0–7，对应 `checkpoint/20261116/endpointVocabulary/01`、`partnerLogin/01`、`checkpoint/20261117/partnerGatewaySigning/01`、`gatewayEndpoints/01`、`groupPolicies/01`、`groupModelAndSiteDeclarations/01`）：全仓 60 个工作区 `bun run typecheck`、`build:cloudSsoWeb`、`build:cloudSso`、`build:gateway` 与多轮独立只读代码与安全审查全部通过。本机隔离 PostgreSQL 16 + 真实 SSO + 真实网关对接本地 AITREEZ 测试容器 `<合作方测试栈>`（运行 `codaPartnerV1` 分支 `2714997da`，配模拟渠道杜绝误调付费上游）及模拟伙伴站点/渠道完成端到端实测：
  - 合作站点协议登录与签名转发：`coda.models` 授权页同意/拒绝、同用户锚点衔接、12 小时会话轮换、解除授权立即 401、退出保留 `coda.music` 连接；网关 `pts_` S2S 签名转发 Chat（流式/非流式）、向量、生图与 multipart 修图全部 200（AITREEZ 日志令牌名 `CODA`、`TokenId = 0`、分组 `Coda-E2E`），错误密钥返 502 不删会话，关闭 `models_scope_enabled` 立即 401。
  - 全协议入口与两阶段路由策略：`m040`–`m042` 迁移与 `codaGateway` 最小权限自检通过；Anthropic `/v1/messages`（含缓存分项结算与 `count_tokens` 估算）、Gemini `/v1beta/models/*`（`alt=sse` 流式与向量）、`/v1/completions`、`/v1/responses/compact`、`/v1/rerank`、`/v1/moderations`、`/v1/audio/{transcriptions,translations}` 及三种格式模型列表全部通过；「仅 Responses」分组首次直连 `/v1/responses`、直调 Chat 返 400 `endpoint_not_supported`（0 扣费、`requestId` 可复用）；分组 `restrict` 下单模型 `override: ["anthropic"]` 放行 `/v1/messages`、单模型 `hidden` 返 403；子表 `resetModel` 无 `DELETE` 单调递增修订号并触发在途未派发预扣 `409 channel_changed` 全额退回积分。
  - 站点声明与运行参数：`CODA_SITE_*_MODELS` 首次启动幂等种入并在管理员修改/删除后重启不回写；`siteGroupModels` 后台观察落库与后台未声明候选模态/视频适配器缺口推导准确；5 种模态声明无损往返、停用屏蔽、`declaredModelsOnly` 白名单过滤生效；`upstreamSiteSettings.groupHeaders` 切为单头 `["X-Coda-Group"]` 后上游不再收到 `X-ToneAgent-Group`。
  - 未验证边界（如实记录）：尚未执行 §17.7 生产 `生产机` 与生产 AITREEZ 上线切换（AITREEZ `codaPartnerV1` 分支尚未合入 `上游合作站点` 主线，其 scope 迁移在 MySQL 下未实测）；语音生成（E8）与视频/音频/音乐异步任务的 `pts_` 签名轮询及 12 小时临期自动刷新未端到端跑通；未用真实 Claude Code、Gemini CLI、Codex CLI 客户端及真实付费上游核验 Anthropic/Gemini 用量字段与站点原生 `count_tokens` 转发分支；阶段 6–7 新增后台界面因本机缺 Playwright 浏览器二进制未做无头页面点测（已通过 `vue-tsc`、生产构建、SPA 路由与真实后端 API 核验）；按秒计价的语音识别/翻译仍未实现，现行 `perCall + u("seconds")` 需要上传音频真实时长，不能以文件大小估算；AITREEZ 同一用户同一客户端首次并行授权存在唯一键竞争，一方可能返回 503，需顺序重试；本机桌面客户端尚未重新打包安装。
- 已验证范围：OIDC 生命周期、计价与账务锁、媒体恢复、音乐伙伴、支付、管理配置与独立部署已完成静态审查、类型检查、生产构建，以及隔离 PostgreSQL 16 上的本机 HTTP 与浏览器实测；逐项记录见[归档](./archive/legacyRecords.md#cloud-sso-实测记录)。
- 未验证边界（不宣称为已通过）：
  - 桌面构建首次因 Homebrew Rust 缺少 `wasm32-unknown-unknown` 报 `E0463`，后经用户授权指定已安装该目标的 Rustup 工具链构建成功。已验证隔离数据目录下的进程启动和本机首页响应；最终安装、页面显示、交互及登录后的功能仍需验证。
  - 未连接真实 Resend、Turnstile、EZpay 生产商户或付费模型/音乐上游执行真实扣费、发信或在线支付回调。
  - 共享安全出站工具的流式请求手动验证因根工作区无法解析 `@coda/identity/oidc` 包导出而在发出 HTTP 前受阻，未改用其他路径重复尝试；流式上传已完成类型检查和静态审查，尚无实际大文件传输通过证明。
  - 独立 SSO 镜像已在本机隔离的 PostgreSQL 16 容器中启动，13 个迁移全部执行成功；健康接口、三租户目录、OIDC 发现文档、JWKS、静态前端页面及未登录网关/管理 API 的 401 边界已通过手动 HTTP 检查。错误 Host 与跨来源写请求均返回 403，未支持的 OIDC grant 返回 400；非法支付通知返回纯文本 `fail` 并写入通知审计。上述结果不覆盖积分并发结算、真实支付回调及 OIDC 登录后的管理界面和钱包交互。

