# CODA-CLOUD-SSO 规则

状态：已批准生效（2026-10-30）。本文是 SSO 拆分的硬性规则与设计边界；`AGENTS.md` 已按第 16 节同步修订。

## 1. 定位

CODA-CLOUD-SSO（下称 SSO）是独立部署的中心服务，唯一负责：

1. 用户注册、登录、双重验证、会话与 OIDC 令牌签发。
2. 权益、积分、充值、消费预扣与结算、鉴权。
3. 与上游站点的对接：siteA/siteB 账号代理登录、音乐伙伴授权、上游模型渠道号池。
4. 身份、计费、上游对接数据库（PostgreSQL）的所有权与迁移。

SSO 不承担项目、素材、任务、对话等工作台业务。线上 Web 工作台后端（`apps/lite/server`）只把身份来源切换为 SSO，前端由 `apps/desktop/web` 的 Web 模式（`build/webWorkbench`）提供（旧 `apps/lite/web` 已清理移除）。

## 2. 模块与目录

| 目录 | 包名 | 职责 |
| --- | --- | --- |
| `apps/sso/server` | `@coda/cloud-sso` | SSO 服务端：OIDC、身份 API、计费、支付回调、管理 API，并负责数据库迁移与密钥初始化 |
| `apps/gateway` | `@coda/gateway` | `/v1` 模型网关独立进程：以最小权限角色 `codaGateway` 直连 SSO 的 PostgreSQL，逐请求核验令牌与会话、预扣与结算积分 |
| `packages/ssoData` | `@coda/sso-data` | SSO 与网关共用：数据库连接与密封、站点配置、会话与访问令牌核验、积分账本 |
| `apps/sso/web` | `@coda/cloud-sso-web` | SSO 页面：登录、注册、2FA、授权同意、钱包与充值、调用明细、管理面板 |
| `packages/identity` | `@coda/identity` | 继续提供 NewAPI 适配器、验证码与设备工具；新增 OIDC 客户端子路径供工作台与桌面复用 |

- 服务端沿用 `apps/desktop/server` 的工程约束：Bun + TypeScript + ESM + Express；一个接口一个文件，路径由 `src/routes/**` 生成，`bun run routes` 生成路由表；工具放 `utils/<模块>/`，经 `import u from "@/utils"` 使用；外部输入用 Zod 校验；文件读写只用 `@coda/file`。
- 数据库只用 Bun 内置 `SQL`（`import { SQL } from "bun"`）连接 PostgreSQL，不引入 ORM 或其他驱动。
- 签名、哈希、加密只用 `node:crypto` 与 `Bun.password`，OIDC 不引入第三方 Provider 库。
- `apps/sso/server` 不依赖 `apps/desktop/server`；`apps/desktop/server` 也不导入 `apps/sso/server` 源码，两者只经 HTTP 协议交互。

## 3. 部署与 Origin

- 开发阶段 SSO 与工作台**同 Origin**，由反向代理按路径分流；所有 Origin 由配置驱动，运行时业务代码不硬编码域名（`siteA` 仅在未设置 `CODA_SITE_A_ORIGIN` 时由配置层取默认值 `https://aitreez.com`，并同样经过完整 HTTPS 根地址校验）。
- Host 与 Origin 校验直接比对启动时解析的 `new URL(CODA_SSO_ORIGIN).host` 与 `CODA_SSO_ORIGIN`；绝不信任未经验证的 `X-Forwarded-Host` 或 `X-Forwarded-Proto` 来构造 issuer、回调地址或通过来源校验。
- 路径前缀固定归属：

| 前缀 | 归属 |
| --- | --- |
| `/oidc/*` | SSO OIDC 端点；issuer 为 `${CODA_SSO_ORIGIN}/oidc` |
| `/api/sso/*` | SSO 业务 API（身份、钱包、充值、管理） |
| `/v1/*` | 模型网关（`apps/gateway` 独立进程） |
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
| `CODA_SITE_A_*` / `CODA_SITE_B_*` | 沿用现有双站点变量（Origin、Label、VerifyPath、Models、音乐伙伴客户端），改由 SSO 读取 |

- 其余运营配置（积分汇率、套餐、模型价格、上游渠道、邮件服务、支付商户、OIDC 客户端、注册开关、Turnstile、跨端接力链路）存数据库，由管理面板修改，不放环境变量。
- 站点可选模型声明 `CODA_SITE_A_MODELS` / `CODA_SITE_B_MODELS` 仅由 SSO 在启动时解析。未设置时使用当前上游权益与兼容层声明；显式配置时只开放该声明与实时权益的交集，空字符串或 `[]` 表示没有模型，非法 JSON、模型结构或重复 ID 阻止启动。默认 Compose 不注入这两个可选值；如需限制，在部署覆盖文件中显式设置对应环境变量，不能用默认空值代替“未配置”。

## 4. 租户与用户

- 固定三个租户：`coda`（SSO 自建账号）、`siteA`、`siteB`。不新增其他租户。
- 用户主键为 SSO 内部 UUID；唯一约束为 `tenant + subject`：
  - `coda`：subject 即内部 UUID，邮箱在租户内唯一（小写规范化）。
  - `siteA` / `siteB`：subject 为上游 `issuer + subject`，沿用现有规则。
- 同一邮箱在三个租户是三个用户。**禁止合并账号**、跨租户使用会话、令牌、积分或资源，不做跨租户迁移或故障切换。
- 租户由服务端认证结果决定，写入令牌的 `tenant` 声明；客户端只能传 `tenant_hint` 预选登录页，不能作为授权依据。

### 4.1 coda 租户身份

- 注册：邮箱验证码（6 位、10 分钟、最多 5 次尝试、只存哈希）+ 密码，注册与发码受 Turnstile 保护。
- 密码：`Bun.password` 的 argon2id；长度 8–128；比较用恒定时间实现。
- 双重验证：TOTP（RFC 6238，SHA-1、6 位、30 秒，允许前后 1 个时间窗），同一时间窗的码只能使用一次；密钥密封存储；启用时生成 10 个恢复码，只存哈希、一次性。提交启用时，前端使此前未完成的账号刷新结果失效；恢复码展示期间暂缓钱包触发的账号刷新，并在用户关闭弹窗后重新刷新账号会话，避免刷新失败提前移除仅展示一次的恢复码。
- 找回密码：邮箱验证码，重置后撤销该用户全部会话与刷新令牌。
- 防枚举：注册、发码、找回的响应不区分邮箱是否存在。
- 登录失败计数按账号与 IP 分别限流，超过阈值要求 Turnstile 并延迟；不永久锁定账号。
- Turnstile 必须同时已配置并已启用才视为可用；未启用时注册、注册发码与找回密码返回 403。登录失败达到阈值时：Turnstile 可用则要求人机验证并延迟，不可用则只渐进延迟（最长 5 秒），不返回 429。TOTP 与恢复码按用户累计失败，15 分钟内 5 次后暂停第二步验证 15 分钟。

### 4.2 siteA / siteB 租户身份

- 未配置跳转登录的站点沿用 `@coda/identity/newApi` 代理登录、注册、验证码与 2FA，上游凭据密封存于 SSO；网页与客户端永不接触上游凭据。
- 跳转登录（`@coda/identity/federation`）：站点配置 `CODA_SITE_{A,B}_OIDC_ISSUER` / `_CLIENT_ID` / `_CLIENT_SECRET`（三者同时配置或都不配，只由 SSO 读取，网关不需要）后，登录页不收密码，改为跳转站点自有的 OIDC 身份源。当前用于 siteB（🍑 Code，身份源 XPeach SSO `https://sso.xpeach.codes/t/acme`）。流程：
  1. `POST /api/sso/sites/federation/start` 生成 state、nonce 与 PKCE S256，连同登录页查询串密封进 10 分钟有效、一次性核销的 `__Host-codaSsoFederation` Cookie（loopback HTTP 为 `codaSsoFederation`），返回身份源授权地址（scope `openid profile email peachcode:credentials`，`resource` 为 issuer）。
  2. 身份源回调 `GET /api/sso/sites/federation/callback`（须在身份源登记为该客户端的回调地址）：校验 state，身份源声明支持 RFC 9207 时必须带 `iss` 且与配置一致；以 `client_secret_basic` 换取令牌，ID Token 锁定 `RS256` 与 JWKS 中的 `kid`，逐项校验 `iss`、`aud`/`azp`、`exp`、`iat`、`nonce`。发现文档、JWKS 与凭据桥接都必须与 issuer 同 Origin，每次登录实时读取，不缓存。
  3. 以访问令牌调用身份源凭据桥接 `POST /api/v1/peachcode/credentials`，核对返回的 SSO 用户 ID 与 ID Token `sub` 一致，取得站点用户 ID、系统访问令牌（及可选的 `sk-` 推理密钥），密封存入会话。用户主体仍为「站点 Origin + 站点用户 ID」，与密码登录站点一致；站点 `/api/user/*` 与 `/api/token/*` 请求同时带 `New-Api-User` 头，权益与身份每次实时读取。
  4. 成功后若登录页带着未完成的授权请求，直接回到 `/oidc/authorize`（去掉 `select_account`）；否则回到账户中心。失败只以固定错误码 `federation_error`（`cancelled` / `expired` / `rejected` / `failed`）回到登录页，不透传上游文案。
- ACT: 跳转登录不申请身份源刷新令牌（上游只在每次都要求同意时签发），会话最长 7 天，到期重新跳转。退出只删除本地会话，不调用身份源吊销接口（该接口会连带吊销用户在站点 CLI 的凭据）。2026-11-04 已在 XPeach SSO（`acme` 租户）登记机密客户端 `coda`（内部信任站点、强制 PKCE、JWT 访问令牌，scope 含 `peachcode:credentials`；该 scope 不在对方后台表单选项中，在后台编辑该客户端后需重新补上），vm6 已部署：发起登录可跳到身份源登录页，无流程 Cookie 的伪造回调以 `expired` 回到登录页。同日真实账号（站点用户 3917）完整登录成功：会话建立，凭据桥接返回 32 位系统访问令牌与 `sk-` 密钥，`/api/user/self`、`/api/user/models`（363 个）、`/api/pricing`、`/api/user/self/groups`（21 个分组）均可读取；该站点不带 `New-Api-User` 头也接受系统访问令牌。由于站点 `/v1` 仅接受 `sk-` 令牌而桥接返回的单个 `sk-` 密钥往往只绑定单一分组，网关改为使用系统 `accessToken` 经 `/api/token` 按所请求模型的主分组查找可用令牌或自动创建 `coda:<group>` 令牌（若用户令牌数量达上限则复用已有 `coda` 令牌切换分组），并在进程内缓存令牌 ID 到完整 `sk-` 密钥的映射以避免触发 `/api/token/:id/key` 频控。
- 权益实时读取站点 `GET /api/user/self` 与 `GET /api/user/models`；余额、套餐、充值都在站点，SSO 不记账。充值与管理只跳转 `${origin}/console/topup` 与 `${origin}/console`。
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

- **所有模型调用只能经过 SSO `/v1` 网关**。网关对每个请求实时查库，确认 `sid` 有效、用户状态正常、模型在权益内，并完成积分预扣；不使用缓存结果放行计费请求。退出、改密、封禁、令牌族撤销后，下一请求立即被拒绝。
- 站点租户每个网关请求并行读取 `/api/user/self`、`/api/user/models`、`/api/pricing`、`/api/user/self/groups`，后两者参与模型过滤，不缓存。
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
- 表：`wallets`（余额缓存）、`ledger`（只追加，类型为 `recharge` / `hold` / `settle` / `release` / `adjust` / `gift` / `expire`）、`holds`、`usage`、`modelPrices`、`channels`、`pricingSyncState`。
- 余额变化必须与对应账本记录在同一事务内写入，并对钱包 `SELECT … FOR UPDATE`；账本不更新、不删除，更正只能追加反向记录。
- 定价：Coda 只采用所选上游来源的原始价格与倍率。按上游大分类（`group_hierarchy`）列出全部有可选分组的分类（含只有一个分组的分类，以及没有归属分类的分组，后者归入末位的「未分类分组」），管理员在每个分类内多选启用的计费分组；覆盖相同模型的分组（跨分类同样适用）互斥，启用的分组之间互不重叠，因此每个模型最多命中一个启用分组并按它计价。未保存过选择的分类默认启用与任何其他可选分组都不重叠的分组。文本按输入、输出 token 计价，**所有 Token 模型价格统一按每 1M（百万）Token 展示与存储**；上游按次（`quota_type=1`）与非文本媒体模型按次计价；新请求不使用手动整数价格、手动锁定、按秒或按规格定价。**真实价格以 AITREEZ 计费表达式为准**：`/api/pricing` 中 `billing_mode="tiered_expr"` 的模型，价格取自 `billing_expr`（`tier("standard"|"base", p * X + c * Y + cr * Z + cc * W …)` 的系数即 USD/1M Token，`fixed(x)` 为 USD/次），其 `model_ratio`（常为 37.5）、`completion_ratio` 只是未配置的兜底占位，不参与计价、不记为价格依据；未配置表达式的模型按 `model_ratio × 2`（USD/1M 输入）、`× completion_ratio`（输出）、`× cache_ratio` / `create_cache_ratio`（缓存读写，仅上游配置时）折算为等价表达式，与上游一致。没有 `billing_expr` 的模型，`model_ratio`（包括 37.5）就是有效价格，如 `minimax-m3.1-flash`、`kimi-k2.8`；37.5 占位只在 `tiered_expr` 模型上被忽略。依赖请求内容或任务用量的表达式（`u()`、`param()`、`header()`，如按秒计费的 MiniMax-H3 系列 `u("seconds")`）无法在网关求值，回退到上游基础价：`quota_type=1` 取 `model_price` 按次计费（MiniMax-H3 为 0.1 积分/次，不再按秒），`quota_type=0` 取倍率折算；图片/音频分项计价同样回退基础价。`quota_type=0` 的非文本媒体模型（`seedream-v5-pro`、`music-speech-2`、`music-v6-inspire-2`、`music-v6mini-inspire-2`、`music-v6wild-inspire-2`）按次计价，每次 USD 为 `model_ratio ÷ 500`（37.5 → 0.075 积分/次，再乘 groupRatio）；仅在缺少有效价格或倍率时逐模型记录原因并标记 `unsupported`。所有价格统一以「积分」展示（1 积分 = 1 美元 = 1 人民币 = 500000 quota），含 siteA/siteB 站点目录的价格单位。全局 `pointsPerUsd`（每 1 美元上游费用折算的积分数）默认且标准值为 `1`（1 积分 = 1 美元 = 500000 quota，与 AITREEZ `QuotaPerUnit` 一致，可配置范围 1～1000000000），用它将上游 USD 价格换算为内部精确积分费率（`pricingInputPer1mText`、`pricingOutputPer1mText`、`pricingPerCallText`，基础档价格，单位为积分/1M Token 或积分/次）并持久化计费表达式 `pricingBillingExpr`，预扣时一并写入 `holds.priceSnapshot.exactPricing`（含预扣时刻，时段规则沿用该时刻）。**结算与上游同一公式**：网关从上游 `usage` 读取 `prompt_tokens`、`completion_tokens`、`prompt_tokens_details.cached_tokens`（缓存读，兼容 `prompt_cache_hit_tokens`）、缓存写入（`cached_creation_tokens` / `cache_write_tokens` / `cache_creation_tokens` / `cache_creation_input_tokens` 取最大）与 `claude_cache_creation_1_h_tokens`，按上游 `BuildTieredTokenParams`（OpenAI 语义）得到 `p`（表达式单独计价的缓存分项从 `p` 中扣除，下限 0）、`c`、`len`（完整输入长度，用于长上下文分档）、`cr`、`cc`、`cc1h`，求值后 `quota = round(表达式 ÷ 1e6 × 500000 × groupRatio)`（半值远离零，非零费率的有用量请求至少 1 quota），再乘 `pointsPerUsd` 得到内部 quota；按次模型 `quota = round(单价 × 500000 × groupRatio × 次数)`。表达式求值器在 `packages/identity/src/billingExpr.ts`，仅支持定价所需语法（四则、比较、逻辑、三元、`tier`、`fixed`、`max`/`min`/`abs`/`ceil`/`floor`、`hour`/`minute`/`weekday`/`month`/`day`），与上游同为 float64 计算。上限：缓存分项按 OpenAI 用量语义拆分，Claude 原生语义用量与 OpenRouter 反推缓存写入不支持；预扣仍按预估输入与最大输出的基础档估算，结算超出预扣的部分记为平台补贴（沿用既有规则）。面向用户的价格按 AITREEZ 定价页口径展示（基础价 × 分组倍率，单位 1M Token），实际扣费与之一致。
  - 预扣时快照价格，之后改价、分组变更、模型下线或解绑来源不影响已预扣请求；历史快照继续按保存时的结算语义处理，不改动历史账单。本次新增 `m018UpstreamPricingOnly.sql`，一次性将现有 `synced`/`stale` 模型标为 `missing`，在按分类计费分组同步成功前保持不可用；保留全部历史价格数据与已预扣快照。`m019CategoryPricingGroups.sql` 仅追加 `pricingSyncState.categoryGroups`（分类 id → 分组 id 数组，空串键表示未分类分组；键缺失表示使用默认，`[]` 表示明确不启用该分类；读取时兼容旧版单值字符串，视为只含该分组的数组）与 `categoryGroupReports` 两列（报告含 `selectedGroups`、`invalidGroups`、`conflictGroups` 与各选项的 `conflicts`，旧版单选报告结构读取时丢弃并在下次同步重建），旧 `defaultGroup`、`modelGroupOverrides` 保留但不再读取。旧手动价格、锁定、单模型分组及规格费率等存储字段仅不再参与新请求定价。图像请求的 `metadata` 和 `options` 不得包含数量、时长或其他计费控制字段；生成数量由顶层 `n` 决定，对外权益模型目录继续剥离内部 `specPricing` 费率配置。
- 调用流程：
  1. 按请求上限估算并预扣，余额不足返回 402 `insufficient_points`，不转发上游。文本请求必须带 `max_tokens`（缺失时按模型上限补齐并据此预扣）。
  2. 文本：流结束按上游返回的真实 usage 结算，多退少补；补扣不超过预扣上限，超出部分记入平台成本，不形成负余额。流式请求中客户端断开时，网关继续读取上游至结束，以上游权威 usage 结算。
  3. 媒体与音乐：任务到达终态时结算；明确失败全额释放；结果未知时保持预扣，由对账任务只查询，不重发。同步文本、图片、语音结果未知时保持预扣，`reconcileReason` 为 `sync_dispatch_unknown`、`sync_upstream_5xx`、`sync_stream_incomplete`、`sync_response_invalid` 之一；结果未知且不在自动对账中的记录由管理员人工处置（释放或按预扣扣费），处置写入 `adminAudit`。同步文本、图片预扣后进程中断（跳过 catch/finally）时，孤儿记录 3 分钟后由对账任务归入 `sync_dispatch_unknown`；此前已写成 `missing_task_metadata` 的文本、图片记录同样可人工处置。语音无法从记录区分同步与异步，孤儿记录仍按异步提交未知处理，创建 10 分钟后只允许释放。
  - 异步媒体提交边界：派发前在同一事务中锁定并复核渠道启用状态、地址、模型及密封 Key，写入预派发元数据与完整 `pending_submission` 租约；渠道已变化或用量已终结时不发送请求。上游返回任务 ID 后只绑定未结束用量，绑定失败返回 409 并记录关联 ID，不伪报排队成功。HTTP 状态本身不是未收费证据；只有可信上游明确 `no_charge=true` 且不存在幂等冲突时才释放预扣。408、409、429、5xx 等缺少确证的错误、传输中断、无效响应或缺少任务 ID 均保留 `unknown` 与预扣，不重发。错误日志和收据只保存状态、错误码、关联 ID 及本地固定说明，不透传任意上游错误文本。
  - 可信证据缺口（经 TreeAPI `a909af133` 源码核实）：上游任务提交接受 `Idempotency-Key`（24 小时内同键同体返回同一任务、不重复计费），但按幂等键反查（`GET /api/partner/tone/v1/tasks?idempotency_key=`）与 `no_charge` 标记只对伙伴会话开放，渠道 API Key 调用方没有只查不重发的查询或无扣费证明；用同键重放在首次未建任务时会新建并计费，因此不作为探测手段。网关发往上游的 `Idempotency-Key` 为每次预扣唯一的 usageId（上游按渠道账号而非 SSO 用户划分幂等键），`X-Request-Id` 仍为客户端 `requestId`。上述提交未知记录没有自动对账可结束的路径，保持 `unknown`；只有在取得上游可信证据（上游无该任务且已退款）后，管理员才可人工释放原预扣（不按上游退款额另行计算），这是最后手段，不是正常结算路径。该类记录不提供「按预扣扣费」：没有绑定的上游任务就没有可交付产物，也无法按实际用量结算。为避免与仍在进行的提交或派发租约竞争，记录创建 10 分钟后才可处置。
  - 人工处置可重试：同一处置重复提交返回 `alreadyApplied` 且不再改动钱包、预扣与账本（审计记录标注 `alreadyApplied`）；其他已结束或仍在自动对账的状态返回 409 `usage_not_resolvable`。所有释放与结算都经同一 `settleRequestInTx`：锁用户、钱包、预扣与用量行，预扣非 `held` 或用量已终态时不再变更，终态不会回退。
  - 视频预扣的价格快照额外记录 `requested`（网关从实际转发体提取的分辨率与输入素材类型），仅用于审计核对，不参与计价分支。
  4. 请求以 `requestId` 幂等（同用户唯一），重复请求返回原记录，不重复预扣。
- Coda 新语音与音乐请求仅使用来源提供的受支持按次价格（上游 `model_price` 或 `fixed(x)` 单价 × groupRatio）；音乐网关（`/v1/music/tasks`）固定按次（`perCall`）计费。管理员不能为模型另设价格或计费模式。
- 积分有效期：正数入账（注册赠送、充值、管理员正数调账）写入 `pointLots` 批次；充值订单在创建时快照当前 `expiryDays`（`1..3650` 天或 `null` 长期有效）并在套餐与订单视图中展示，入账时按订单快照自到账时刻起算到期时间。预扣按最早到期优先（`expiresAt ASC NULLS LAST`）占用未过期批次并记录在 `pointHoldLots`；预扣期间占用份额不被后台到期任务清理，释放或结算退回原批次后再立即执行到期清理。任何正数入账均在钱包行锁下校验 `当前余额 + 在途预扣 + 本次入账 <= BIGINT 上限`，保证预扣释放永不溢出。
- 站点租户：不扣积分，只写 `usage` 审计记录。

## 7. `/v1` 模型网关

- 接口形状遵循 `@coda/providers/compat` 与 OpenAI 兼容约定；桌面、DSH 与工作台统一使用 `baseUrl = ${CODA_SSO_ORIGIN}/v1`，凭据为 SSO Access Token（`aud=codaGateway`，scope 含 `coda.gateway`）。
- 路由：
  - coda 租户：请求转发到管理员配置的上游渠道号池。渠道包含 baseUrl、密封 Key、模型列表、权重、优先级和状态；可用模型必须来自所选来源的 `/api/user/models`，在其分类计费分组下具有受支持的上游价格，并有启用的渠道绑定。允许先保存空模型连接；渠道可另外密封保存仅用于管理读取的访问令牌，经 NewAPI `/api/user/self`、`/api/user/models`、`/api/pricing` 与 `/api/user/self/groups` 读取模型、大分类、分组及倍率；访问令牌不用于 `/v1` 模型调用，网关仍只使用独立 API Key。各渠道 API Key 的实际游走分组可能不同，Coda 不按逐用户分组结算。
    - 全局来源卡片是配置唯一上游来源、`pointsPerUsd`（每美元折算整数积分，默认 1）与各分类计费分组 `categoryGroups` 的唯一入口。两个分组只要覆盖了同一个参与目录的模型（在 `/api/user/models` 内、基础价格有效且至少有一个可选分组）即互相冲突，冲突全局计算、不限于同一分类。服务端按「分类上游 `order` 升序（未分类分组最后）→ 组内保存顺序」逐个启用，与已启用分组冲突的分组不生效并记入该分类的 `conflictGroups`，已保存但当前不可选的分组记入 `invalidGroups`；已保存的选择不会被自动清除，来源整体仍照常同步，存在失效或冲突的分类使同步状态为 `partial`。所属分组均未启用的模型下线并记录原因（分组未启用是管理员的主动选择，本身不算 `partial`）；不根据 `self.group`、最低倍率或单模型分组猜测，也不生成单模型分组覆盖。`enable_groups` 含 `all` 的模型视为属于所有已知分组，会使这些分组两两冲突。解绑来源后 Coda 不提供任何模型。
    - 切换来源、修改汇率或分类计费分组以及点击「立即同步」时同步一次，后台按 15 分钟周期（60 秒有界租约）自动同步。仅同步并列出 `/api/user/models` 实际提供且在分类计费分组下可用的受支持模型，不为仅存在价格记录的模型创建占位条目。`unsupported`、`missing`、仅有手动价格及占位模型均不列入 Coda 目录，也不能接受新请求；元数据编辑或旧手动锁定不能恢复其可用性。网络或上游暂时同步故障可将此前成功同步的模型标为 `stale`，沿用最近一次有效上游价格；来源授权已确认被停用或拒绝（读取目录返回 401/403，包括上游账号被停用）时，同步状态设为 `sourceInvalid`，该来源的 `synced` 和 `stale` 模型均标为 `missing` 并下线，保留已存价格与已预扣快照；首次同步失败不回退到手动价、旧占位价或免费调用，已确认的模型缺失、不受支持或分组无效也不作为暂时故障保留可用性。
    - Coda 采用所选来源的真实计费：Token 模型每 1M Token 输入、输出（及缓存读写）USD 单价取自 `billing_expr` 系数（倍率模型为 `modelRatio × 2` 等折算），内部每 1M 精确积分为 `单价 × groupRatio × pointsPerUsd`；默认 `pointsPerUsd = 1` 时每 Token 扣 `单价 × groupRatio × 0.5` quota，与上游扣减的 quota 数一致；上游按次模型精确积分为 `callPrice × groupRatio × pointsPerUsd`（按 quota 四舍五入）。`modelPrices` 的整数费率列 `inputPointsPer1m` / `outputPointsPer1m` 存每 1M Token 的 quota（积分 × 500000，向上取整），精确费率文本 `pricingInputPer1mText` / `pricingOutputPer1mText` 存积分/1M Token；预扣时保存到 `holds.priceSnapshot.exactPricing`，结算由 `billingExpr` 求值（无表达式的历史行按精确费率累加后向上取整）。迁移 `m021PricePer1m` 将四列由每千改名为每百万（数值 ×1000），新增 `pricingBillingExpr`，并把已同步模型标记为 `missing`，由同步任务按上游表达式全量重算；升级前已预扣的请求仍按其旧快照（每千 Token）结算。结算备注写作 `结算:<modelId>:实扣<积分>积分`。快照中 `pointsPerUsd >= 100000` 的历史请求（此前把 500000 直接乘入费率）仍按原公式结算，不再重复乘 500000。权益 `modelMetadata` 使用该模型解析出的计费分组 `group`、`groups: [group]` 与上游 `pricing.groupRatio`；`pricing` 携带基础档 `tokenPrices`（积分/1M Token，含缓存读写与长上下文档，已乘 `pointsPerUsd`）或 `callPrice`（积分/次）、`groupRatio` 与 `currency: "积分"`，不再下发 `model_ratio` 等原始倍率；工作台与桌面端统一以「单价 × 分组倍率」展示实付价（每 1M Token），与扣费一致。siteA/siteB 站点实时目录同理，同样以积分展示。已预扣请求始终按保存的快照结算，包括没有 `exactPricing` 的历史请求。迁移 `m020PointsPerUsdQuota` 将 `pricingSyncState.pointsPerUsd` 默认值设为 1，把非 1 的旧换算比例改为 1，递增 `sourceRevision`、置为 `idle`（未绑定来源则 `disabled`）并把已同步模型标记为 `missing`，由同步任务全量重算；同时对钱包余额小于 100000000 的存量用户（视为尚未转换），把 `wallets.balance`、`pointLots.available`、`pointHoldLots.points`、`holds.heldPoints` / `settledPoints`、`ledger.delta` / `balanceAfter`、`usage.pointsCharged` / `platformSubsidyPoints` 乘以 500000；`ledger` 为只追加表，迁移仅在同一事务内临时停用其更新拦截触发器，完成后立即恢复。已预扣的旧请求仍按其快照结算。
    - 仍不支持的情况：非文本媒体模型缺少有效价格或倍率、未知 `quota_type`、`auto` 动态路由伪分组、订阅专属分组、基础价格为零或非正数（Token 模型要求输入、输出单价均为正，按次模型要求单价为正）、缺失分组倍率、不符合本地 `modelId`/`label`/`specs` 规范的模型；逐模型记录原因，不因单条非法模型导致整批同步回滚。
    - ACT：价格严格透传上游基础倍率 / 单价与分组倍率。`display_currency` 只是上游前端的货币符号，倍率本身是统一的 NewAPI 基准，不再因货币拒绝模型；`cache_ratio`、`create_cache_ratio`、`image_ratio`、`audio_ratio`、`audio_completion_ratio`、`billing_mode`/`billing_expr`（`tiered_expr`）、`billing_usage_schema` 与 `billing_plugin_variants` 仅记录原值，不参与计价，也不再拒绝模型。上限：缓存分项、多模态分项、分档表达式和按秒用量（如 MiniMax-H3 系列，按 `model_price=0.1` 每次透传）均按基础价结算，可能与上游实际结算有差异（例如部分 `tiered_expr` 模型的基础倍率是上游占位值）；若要精确，需要网关按 usage 明细分项结算后再升级。
    - 管理员只能编辑现有 `synced`/`stale` 模型的名称、启停、最大输出 Token 与能力规格等元数据，不能新建手动模型、修改价格或锁定手动定价。同步保留已有模型的名称、能力规格和启用状态，管理员禁用模型不自动启用。自动定价同步不添加或覆盖渠道绑定；价格已同步但没有启用渠道绑定的模型仍不可调用。渠道目录预览与同步只绑定该渠道实际提供且已列入 Coda 目录的模型，以追加合并方式保留既有绑定，绝不导入或写入价格，也不提供独立汇率、分组或切换全局来源的配置。
    - 网络读取在事务外执行，落库时在 `ssoAdmin:write` advisory 锁下核对 `sourceRevision`、租约令牌与渠道 `baseUrl`/`sealedApiKey`/`sealedAccessToken`/`enabled` 快照，阻止过期在途结果覆盖。渠道绑定同步也在事务锁内核验渠道与来源版本快照，冲突返回 409，不覆盖并发元数据修改。管理员触发的定价同步写入事务在取得 advisory 锁后、锁定任何定价表前，先对操作管理员的 `users` 行与 `sessions` 行执行 `FOR UPDATE`，完整核验活跃 Coda Bot 管理员、`emailVerified`、`totpEnabled` 及会话有效性；拉取期间身份失效则拒绝写入、释放租约并返回 401/403，不降级为后台无审计写入。保持与 `holdForRequest` 一致的 `users → modelPrices` 加锁顺序；后台周期同步不锁 `users` 表。同步写入事务异常时，在独立恢复事务中核对 `sourceRevision` 与 `leaseOwner` 后释放租约并置为 `failed`，不残留 `syncing`，也不覆盖已切换的新配置。
    - 管理界面通过「设置计费分组」弹层列出全部有可选分组的分类，每个分类内用复选框多选分组（显示倍率与覆盖模型数）；与已启用分组共享模型的分组置灰不可选并提示冲突对象，已保存的失效或冲突项在弹层中报错，存在冲突时不能确认；同时展示模型不可用原因。全局来源卡片的同步、跨管理模块导航及模块重读遵循未保存草稿保护：前端独立维护服务端已保存配置基准，有未保存修改时禁用关联同步操作，导航或刷新时保留草稿并提供「放弃未保存修改」入口，先通过「保存并立即同步」提交完整配置。音乐模型只同步媒体类型与上游按次价格，不要求 `specs.music`；音乐操作、参数与模型能力由 APP 管理，SSO 执行统一协议校验、鉴权计费与转发，已有能力声明继续兼容校验。本次新增 `m018UpstreamPricingOnly.sql`，一次性将现有 `synced`/`stale` 模型标为 `missing`，在按分类计费分组同步成功前保持不可用；保留全部历史价格数据与已预扣快照。旧手动价格、锁定、单模型分组映射与规格费率等字段保留但不再生效。siteA/siteB 的实时租户行为不变。
  - 站点租户：用 SSO 密封保存的该用户站点会话转发到所属站点；可用模型为站点能力声明与实时权益的交集（沿用现有规则）。
- 只有确定请求未发送时才换渠道：连接被拒、DNS 失败、TLS 校验失败、白名单或私网拦截、渠道配置或密钥解封失败；全部未发送时释放预扣。已收到上游 HTTP 响应时不自动换渠道，401/403/429 也不能仅凭状态码推断未收费。
- 聊天请求只转发标准字段白名单；`service_tier`、`extra_body`、`modalities`、`audio`、`web_search_options`、`prediction` 返回 400；图片与语音请求的 `service_tier`、`extra_body` 返回 400。上游 401/403/429 分别映射为 401 `invalid_api_key`、403 `upstream_forbidden`、429 `rate_limited`，其他 4xx 为 400 `upstream_rejected`，5xx 为 502 `upstream_error`。
- 媒体任务 ID 由网关签发，映射到 `渠道 + 上游任务 ID`；查询与取消固定发往原渠道。渠道 Key、上游任务 ID 和站点凭据不返回给客户端；同步文本、图片和语音 JSON 响应也只返回已校验的结果字段，不原样透传上游响应对象。异步视频与音乐的首次提交返回 `queued`，客户端查询状态，由网关校验产物并确认成功结算后才返回成功；视频状态不含视频地址时先查询产物，音乐内联产物与产物列表统一校验类型、唯一标识及引用。无法确认产物时不重新提交。登记了渠道适配器的视频模型（见下文模型目录说明）在预扣前由适配器校验转发体：上游插件会静默忽略的字段（例如旧客户端发给 Flow2API 的 `first_frame_image`、`content`、`metadata`、`resolution`）直接返回 400，不预扣。渠道停用（`channels.enabled=false`）只从新请求的候选渠道中移除；新提交任务把当次查询 Key 一并密封存入任务绑定，停用渠道或后续轮换凭据后仍按原账号查询与对账；早期未保存查询 Key 的记录仍按原渠道 ID 读取凭据。管理端没有删除渠道的入口，已有调用记录的渠道不允许修改上游地址；渠道仍有 `running` 或 `unknown` 用量时不允许更换 API Key（409 `channel_has_outstanding_tasks`），先停用渠道阻止新请求，待任务结算后再更换。
- 已成功的视频和音乐任务查询与产物获取使用当前认证用户及租户，核对密封任务绑定后只查询原上游并重新校验临时地址；站点租户继续核对当前会话的 issuer 和 subject。不会再次结算或生成，上游查询失败不返回历史签名地址；音乐产物接口明确返回 404 或 405 时使用当前状态响应中经过校验的内联产物。通用请求记录不返回已绑定异步媒体任务的历史收据，重复提交返回任务标识供状态查询。已失败或取消的任务保持原终态，终态取消不转发上游。
- 生成结果可回传 Base64 或上游下载地址，网关不持久化媒体字节；同步图片请求未指定 `response_format` 时向上游请求 `b64_json`。图片结果同时包含 Base64 和 URL 时，校验 Base64 的内容、格式与单文件 100 MiB 上限，只回传 Base64 与必要元数据，不采用附带 URL。仅有 URL 的结果必须命中精确配置的 HTTPS Origin 白名单，禁止包含用户名/密码凭据，禁止私网、loopback 与链路本地 IP 字面量，禁止重定向；站点租户使用 `CODA_CLOUD_DOWNLOAD_ORIGINS`，coda 租户另可配置渠道 `downloadOrigins`，不自动信任上游返回的域名。工作台如需保存，仍走其冻结的 S3 流程。
- 桌面异步视频、音频及音乐的 URL 产物在下载时查询 `GET /v1/requests/:requestId/downloadPolicy`。该接口实时验证网关访问令牌，只按当前用户查询成功的媒体 usage，核对租户及已密封任务的归属、模型和类型；返回请求与会话身份、任务类型及精确 HTTPS 来源，不接收客户端 URL，也不返回凭据或签名 URL。coda 任务使用完整绑定的原渠道下载来源与当前全局白名单；站点任务使用当前全局白名单。历史任务缺少完整来源时只使用当前全局白名单，无法确认异步音频任务归属时拒绝。桌面核对身份与任务后使用安全出站传输校验 DNS、阻断私网、禁止重定向，并限制 100 MiB 和 120 秒；失败保留原任务供查询恢复，不重新提交；账号切换（409）原样返回，其他失败在提示与本机日志中保留下载主机和具体原因（重定向、来源未获允许、超时、连接或 TLS 错误等），不记录下载地址的查询参数。下载由桌面本机直连产物主机（如 `aitreez.com`）。本机 TUN 代理（Clash/Mihomo/Surge）的 Fake-IP 模式会把域名解析到 `198.18.0.0/15`，因此桌面本机的出站（产物下载、SSO 账号请求与 DSH 网关请求）通过 `createSafeOutboundFetch` 的 `allowFakeIp` 选项放行该网段：仅限域名解析结果，IP 字面量仍拦截，仍强制 HTTPS 并按原域名校验证书；SSO 与云端工作台等服务端出站不开启该选项，`198.18.0.0/15` 仍按保留地址拦截。同步图片和直接返回的普通语音下载流程不变。
- 统一出站网络边界：SSO 对上游站点、模型渠道、Resend、Turnstile 与 EZpay 的所有出站请求均强制 HTTPS（仅非生产本机验证允许已显式配置的 loopback HTTP）、`redirect: "error"`（严禁跟随重定向）、显式超时（认证/邮件/支付/查询 15 秒，模型生成 120 秒）、控制面 JSON 响应体上限 2 MiB，并在记录日志或抛出异常前剥离所有上游凭据、渠道 Key、Cookie 与签名参数。同步图片响应单独使用 `ceil(100 MiB / 3) × 4 + 2 MiB` 的整次响应上限（含多图），出站传输与 JSON 读取使用同一限额，避免 Base64 图片被控制面限额截断。
- 出站传输按 HTTP 状态判定重定向：拒绝除 `304` 外的全部 `3xx`，不跟随任何 `Location` 地址；`2xx` 附带的 `Location` 是资源位置元数据，不作为重定向拒绝或另行请求，也不透传给图片调用方。
- 错误格式采用 OpenAI 兼容的 `{ error: { type, code, message } }`，状态码语义沿用第 10 节。图片 5xx 日志带已校验的请求 ID，并以 `upstream_redirect_rejected`、`upstream_response_too_large`、`media_origin_not_allowed`、`invalid_image_json`、`invalid_image_content` 等固定错误码区分原因，不记录图片正文、提示词、下载签名或凭据；结果未知仍不自动重发。

2026-10-31 生图修复实测：在 vm6GB 更新 SSO 后，从现有桌面 APP 通过 siteA 调用 `gpt-image-2.5`，请求 `ce930cda-c7d4-4f02-9a04-8898c01a357b` 在网关约 18 秒后记为 `succeeded`，桌面收到 200 并显示图片；生成 PNG 为 1024×1536、约 2.9 MiB，已核对本地落盘与系统图片解码。本次已验证 Base64 链路，未验证 URL 下载链路；原两笔失败请求无响应正文留存，仍保持 `unknown`，没有重写历史状态或自动重发。

2026-11-01 音乐恢复实测：原 `music-v6mini-generate-2` 任务的两段音频和两张封面均来自 AITREEZ 的 HTTPS 来源。vm6GB SSO 配置该精确下载来源，并支持同账号以当前站点会话查询原任务后，桌面执行原任务恢复，本地任务记录为 `succeeded`，四项产物已落盘；未重发音乐生成。旧版节点需手动查询状态后显示两首音频；新版自动跟踪的桌面界面仍需验证。

### 7.1 音乐伙伴授权

- 音乐伙伴 OAuth 从工作台迁入 SSO，作为站点租户的上游能力；回调地址改为 `${CODA_SSO_ORIGIN}/api/sso/music/connection/callback`，需在站点重新登记。
- 绑定的上游账号必须与当前 SSO 用户的 `issuer + subject` 一致；伙伴会话密封存于 SSO。
- 历史伙伴音乐任务仍只查不重发；伙伴专用的来源上传与作品引用继续不对新任务开放（沿用现有规则）。
- coda 租户的音乐生成只经渠道号池，不使用伙伴授权。
- 站点租户的生成请求由网关以 SSO 密封保存并自动刷新的站点登录 access token 直接调用站点 `/v1`（上游 `treeapi-next` 的 `authenticateDashboardRelay` 将非 `sk-` 令牌按登录令牌中继），不签发站点 `sk-` 令牌。跳转登录的站点（siteB）例外：因站点 `/v1` 仅接受 `sk-` 令牌，网关使用凭据桥接返回的站点系统 `accessToken` 经 `/api/token` 按模型主分组（`modelMetadata.group`）查找可用 `sk-` 令牌或自动创建 `coda:<group>` 令牌（令牌达上限时更新已有 `coda` 令牌分组）调用站点 `/v1` 与任务查询。提交时以 `X-Coda-Group` 指定权益展示与计价所用的主分组（`modelMetadata.group`），分组名可能含非 ASCII 字符，值经 `encodeURIComponent` 编码，站点按 URL 解码；未指定分组且用户有多个可用分组时站点走 `auto`，2026-11-03 实测被拒（403 `access_denied`）。任务查询不传分组。编码分组头需站点部署含解码的版本后才生效，端到端调用尚未验证。2026-11-03 实测线上 aitreez.com（v4.0.59）尚未部署解码（treeapi-next `741cf756e` 仅在本地）：ASCII 分组名可正常选组，中文分组名（如 `生图专用`、`视频分组`、`音乐分组`，覆盖站点约 153/178 个模型）编码后被拒（403 `token_group_invalid`），站点租户生图、视频、音乐因此全部失败；原始 UTF-8 头站点可识别，但 Bun `fetch` 不允许非 ASCII 头值，网关无法改用。`gpt-5.5` 的主分组 `GPT-Plus` 另返回 500 `get_channel_failed`，属站点渠道配置。同步请求被上游拒绝时，网关记录上游状态、错误码与 `x-oneapi-request-id`。
- 已绑定上游任务的站点租户用户主动查询时，SSO 可使用当前有效会话的站点凭据查询原任务；必须核对 SSO 用户、租户、上游 issuer 与 subject 均与任务绑定一致，不改变任务归属或重新提交。非终态任务以原密封任务为条件原子更新密封凭据并恢复对账调度；后台只使用密封保存且尚未过期的查询凭据。后台领取时记录数据库行版本，查询结果仅在该版本未变化时写入，包括运行状态、异常及终态结算；竞争导致版本不符时丢弃旧结果，主动查询返回 409 供调用方重新查询。
- 新音乐任务按请求标识恢复边界（经上游 `treeapi-next` 源码核实）：上游仅在伙伴路由 `GET /api/partner/tone/v1/tasks?idempotency_key=...`（硬性要求 `X-Partner-Session` 与 S2S 签名，且幂等键作用域为 `client:<clientId>\0<key>`）提供只读反查，普通账号或渠道 Bearer Token（`POST /music/v1/tasks`）无任何只查不重发的按 `Idempotency-Key` 查询接口，而重发 `POST /music/v1/tasks` 在首次未建任务释放占位时会触发二次计费。因此：
  1. 当 SSO 已收到上游 `task_id` 并绑定到 `usage.sealedTask`（仅客户端到 SSO 丢失响应）时，`GET /v1/music/requests/:requestId` 返回绑定的网关 `task_id` 并驱动状态对账；
  2. 当 SSO 向所属上游提交 `POST /music/v1/tasks` 仍在进行中时，`GET /v1/music/requests/:requestId` 返回 `200 { status: "pending", task_id: null }`；
  3. 当 SSO 向所属上游提交 `POST /music/v1/tasks` 丢失响应（`usage.state="unknown"` 且无 `upstreamTaskId`）时，SSO 严禁重发 `POST`、保留预扣与 `reconcileReason` 交人工核对，`GET /v1/music/requests/:requestId` 返回 `409 submission_outcome_unknown`（`no_charge: false`）以立即终止客户端轮询并保持 `unknown` 状态。

## 8. 充值

### 8.1 coda 租户：EZpay（易支付协议）

- 套餐由管理面板配置（金额以分为单位，对应积分数）。商户号 `pid`、商户密钥和网关地址密封存库，面板只写不读。
- 下单：创建 `orders`（状态机固定单向迁移：`pending -> paid | expired | disputed`，一旦离开 `pending` 永不回退；默认 30 分钟未支付过期，商户订单号为随机 UUID 去掉连字符），签名后跳转网关 `submit.php`；签名规则为参数按键名 ASCII 排序，排除 `sign`、`sign_type` 和空值，拼接后加商户密钥计算 MD5。
- 异步通知 `POST|GET /api/sso/pay/ezpay/notify`：先校验签名与 `pid`，再在单个 PostgreSQL 事务内对订单行 `SELECT … FOR UPDATE`：
  - 若订单已为 `paid` 且通知的渠道流水号 `trade_no`、金额（精确到分）与已记账记录一致，幂等返回纯文本 `success`，不重复入账。
  - 若订单已为 `expired` / `disputed`，或金额、商户号、`trade_status !== "TRADE_SUCCESS"` 不符，写入通知审计表（必要时将 `pending` 标为 `disputed`）并拒绝入账。
  - 若订单为未过期的 `pending` 且全部字段校验通过，在同一事务内写入唯一渠道流水号约束（防止同一 `trade_no` 跨订单重放）、将订单更新为 `paid`、锁定用户钱包增加积分并追加 `recharge` 账本记录，提交后返回 `success`。
- `return_url` 只用于展示结果，不入账。
- 定时对账：对超时未回调的 `pending` 订单调用网关订单查询接口补单；金额不符的订单标记 `disputed`，由人工处理。
- 首期不对接渠道退款接口；退款由管理员在面板追加 `adjust` 账本记录并在线下处理。
- 网关地址必须是 HTTPS；MD5 签名强度有限，通知端点需要限流并全量审计。
- 每个用户同时最多 5 个未过期的待支付订单，超出返回 429 `too_many_pending_orders`；支付通知按来源 IP 300 次/分钟单独限流。

### 8.2 站点租户

只跳转站点 `/console/topup`，SSO 不新增站点支付功能。

## 9. 数据库

- PostgreSQL 是身份、计费、上游对接数据的唯一存储；工作台冻结期继续使用自己的 SQLite 保存业务数据，`userId` 改为 SSO `sub`，并维护一张只含 `sub` 的影子用户表，保证现有外键成立。工作台业务数据是否迁入 PostgreSQL 随其去向决定。
- 迁移文件为编号 SQL，只前进、不回滚，启动时持 PostgreSQL advisory lock 顺序执行；迁移失败则不监听。
- 新库从空开始，不读取、不迁移现有 SQLite 身份数据与旧单站点数据。
- 金额与积分用 `BIGINT`，时间用 `timestamptz`；私密字段（上游凭据、TOTP 密钥、渠道 Key、商户密钥、签名私钥）统一用 `CODA_SSO_SECRET` 密封；令牌只存 SHA-256 哈希；验证码与恢复码存以数据密钥按用途派生的 HMAC-SHA256（`h1:` 前缀），兼容校验旧哈希。
- ACT：首期单实例部署，限流按用途分桶、进程内有界计数，满额时淘汰最早条目；IPv6 按 /64 聚合；以后多实例时改为 PostgreSQL 或共享缓存。

## 10. HTTP 与错误语义

- `/api/sso/*` 使用 `{ code, data, message }`；`/oidc/*` 使用 OAuth 错误格式（`error`、`error_description`）；`/v1/*` 使用 OpenAI 兼容错误格式。
- 状态码：会话失效 401；权限不足或跨租户操作 403；跨用户或跨租户访问资源 404；积分不足 402；真实状态冲突 409；请求过频 429；上游不可达 503；上游响应无法解析 502。5xx 的对外文案统一为「服务暂时不可用，请稍后再试」，cause 只写入服务端日志。
- 安全头：所有 SSO 页面设置 `frame-ancestors 'none'` 与 `X-Content-Type-Options: nosniff`；API 响应 `Cache-Control: no-store`。
- 写请求校验 Host 与 Origin；公开端点（注册、发码、登录、token、支付通知）按 IP 与账号限流。
- 429 响应带 `Retry-After`。`/v1` 错误码只透传小写蛇形网关错误码，其他一律使用兜底码。管理与 TOTP 接口只接受 SSO 页面 Cookie 会话，Bearer 令牌返回 403 `cookie_session_required`。
- 日志中不得出现密码、验证码、令牌、上游凭据、渠道 Key、商户密钥或完整支付通知签名。

## 11. 管理面板

- 管理员只能是 coda 租户用户，且必须已启用 TOTP；角色存库，首个管理员由 `CODA_SSO_BOOTSTRAP_ADMIN_EMAIL` 在注册后自动授予。
- 功能：用户查询、封禁与积分调整；积分汇率、套餐和注册赠送；全局上游定价来源、积分换算与分类计费分组；现有同步模型的元数据编辑；上游渠道与模型绑定；邮件服务；EZpay 商户；OIDC 客户端；注册开关；Turnstile；跨端接力链路（服务器原生或 Cloudflare Workers，Worker 链路须填写 HTTPS 根地址，切回服务器时保留地址；已登录用户经 `/api/sso/account/relay` 读取，见 `crossDeviceHandoff.md` §4）；订单与对账；用量（审阅调用计量；可按状态筛选，列表展示缓存率并可打开「详情」弹层查看完整调用数据，结果未知且不在自动对账中的记录可人工处置）与账本查询。迁移 `m022UsageCacheTokens` 为 `usage` 新增 `cachedTokens`（缓存读取）与 `cacheCreationTokens`（缓存写入），结算时按上游 `usage` 写入，历史记录为 0；缓存率 = `cachedTokens ÷ inputTokens`（OpenAI 用量语义，输入已含缓存读取），输入为 0 时显示 `-`。模型管理表格一行展示一个模型：名称（悬停显示模型 ID）、类型、计费方式、两行的「费率 / 分组倍率」（悬停显示上游原价）、可用状态徽标（可调用、未配渠道、沿用旧价、已停用）与可直接切换的启用开关，表头提供「按分组筛选」（按已加载模型的计费分组在前端过滤，括号内为模型数）；计费分组弹层按分类分节，每个分组为一张可勾选卡片（分组名、倍率、上游说明与模型数，说明过长时单行截断、悬停查看全文），与已启用分组模型重叠的卡片置灰并标注「与 X 模型重叠」，已勾选却冲突的卡片标红且禁止确定，底栏显示已选分组数；定价来源与计费分组设置只在模型管理页顶部显示（上游模型渠道页仅在列表中标记定价来源渠道），该区将来源渠道、积分 / 美元、计费分组与同步操作排在同一行，「保存并同步」与「放弃修改」只在存在未保存修改时出现，否则显示「立即同步」。
- 页面地址：账户概览 `/sso/`、钱包与充值 `/sso/wallet`、调用明细 `/sso/usage`、安全设置 `/sso/security`、管理后台 `/sso/admin/<section>`；`section` 为用户、积分、套餐、模型、渠道、邮件、Turnstile、注册、接力、支付、客户端、订单、用量、账本、审计和支付回调对应的小驼峰 ID。使用浏览器 History API，不引入额外路由或 UI 依赖；刷新保持当前模块，支持前进后退，管理后台提供分组侧栏与移动端折叠导航。后台使用独立顶栏、纯导航侧栏与全宽内容卡片；侧栏按账户与权限、计费与充值、模型与渠道、认证与接入、审计与流水归类，小标题与导航行距遵循 v1.0 节奏。筛选与分页分行，所有新建、行编辑、单例配置及账户双重验证操作统一通过弹层完成，支持直接点击表格行或配置卡片原位触发；启用状态、允许范围与轮换选项使用带 44px 点击区域的原生 `role="switch"` 开关，页面与弹层均不显示滑动指示条。账户页使用分段导航、可点击权益统计卡片及稳定的套餐与流水分栏。调用明细对三个租户都开放：`GET /api/sso/account/usage` 只返回当前用户自己的 `usage` 记录（支持 `limit`、`offset`、`state`、`modelId`，返回 `hasMore` 与已用模型列表），进行中或待核对的记录附带 `holds` 中尚未结算的预扣积分；站点租户的调用同样登记但不扣 SSO 积分，页面显示“站点计费”并链接站点控制台。旧钱包地址 `/sso/?tab=wallet&order=<id>` 保留兼容跳转；`/oidc/authorize` 与 `/oidc/logout` 重定向回 `/sso/?mode=...` 的协议参数不得因导航丢失。钱包组件在账户页面间切换时保持挂载，保留当前充值请求与收银台链接；创建订单、保存管理配置及展示一次性密钥期间阻止页面内导航。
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
- 工作台与桌面端的模型目录只消费 SSO 返回的 `modelSpec`，经 `@coda/providers/compat` 公开的共享声明 schema 校验，不再自行发现或猜测模型能力。`coda` 租户模型按后台配置的 `mediaType` 下发 `modelSpec`：文本模型默认启用 `streaming` 与 `toolCalls`（显式 `specs` 优先），音乐模型自动补全内置直接音乐能力声明（关闭 `upload` 与 `work` 来源），图片与视频模型按同类型兼容预设补全未声明的 `modes` 与规格字段（视频 `durationResolutionMap` 条目可带 `modes`，表示只适用于这些生成方式；`resolution` 可为空数组，表示该模型不接受分辨率参数）；上游 TreeAPI 视频渠道插件的请求体方言由 `packages/providers/src/compat/videoChannels/` 中的独立适配器负责：`flow2api.ts`（Veo 3.1 Lite/Fast/Quality 文生 4/6/8 秒、图生 1-2 张 4/6 秒，r2v 1-3 张 8 秒，Omni 0-3 张 4/6/8/10 秒，只发送 `prompt`、`seconds`、`aspect_ratio`、`images`）与 `botcf.ts`（Seedance 国内/国际 2.0、Fast、Mini 1-15 秒与 2.5 1-30 秒按档位分辨率，MiniMax H3 768P 1-15 秒，素材按 `content` 角色发送）。适配器按精确模型 ID 登记于 `videoChannels/index.ts` 的 `registrations`（唯一登记点，重复认领同一模型 ID 在首次解析时报错），只提供能力声明、协议校验与序列化；查询、恢复、预扣与结算仍是通用流程，后台显式 `specs` 优先于适配器声明。停用：把该适配器登记的 `enabled` 改为 `false` 并发布 SSO 与客户端——其模型仍由该适配器按精确 ID 认领，不会回落到通用默认能力，客户端提交校验与 SSO 预扣前校验都返回 400 拒绝新请求，不预扣；同时可在 SSO 后台停用这些模型，使其不再出现在目录中。删除：先停用，再删除实现文件、对应 import 和登记项的 `adapter` 引用，保留 `id` 与 `modelIds` 作为停用记录，防止旧模型回落到通用提交路径；已受理或结果未知任务的查询、恢复与对账不经过生成适配器。网关生图接口对上游超额返回的图片数量按请求的 `n` 截断交付与计费，并兼容 `url` 字段返回的 `data:image/*` 内联数据。
- `queued`、`running`、`unknown` 和 `failed` 状态中含未处理旧 relay 凭据的任务不再调度或恢复；这些任务的手动恢复及重复生成返回 HTTP 409，批量状态接口在对应任务的 `result.code` 中返回 409。阻断不覆盖任务原有密封结果，已成功或取消的任务仍可读取原结果。
- 其余项目、素材、S3、任务和接手逻辑不改。

## 13. 桌面与 DSH 接入

Android 首版只提供 Coda，与桌面共用本节账号存储与令牌机制：移动端在账号面板内直接输入账号密码（及两步验证码）登录，由本机服务向 SSO 完成认证并经 PKCE S256 换取 OIDC 令牌，不跳转外部系统浏览器；账号与离线供应商凭据仅密封存于应用私有目录。手机入口仅允许本机账号、供应商、文本模型、聊天、设置与聊天附件接口，保留同源、本机地址与工作区头校验。普通聊天使用手机账号的现有网关；后台工具任务使用已配对电脑自己的模型与权限，设备凭据不进入页面。远程互联与 Web 接力不开放账号管理。构建地址与桌面使用同一组 `CODA_DESKTOP_*_ORIGIN`，不提供第二套模型鉴权或计费链路。

- 桌面登录：打开系统浏览器访问 `/oidc/authorize`（PKCE `S256`），本机服务**仅绑定 `127.0.0.1` 随机端口**（`port: 0`）监听 `/oidc/callback`，严格校验 `state` 与 `nonce`，**仅接受并处理单次回调请求后立即关闭监听**（超时 5 分钟未回调同样自动关闭）。授权请求固定带 `prompt=select_account`，浏览器已有 SSO 会话时不会静默登回上一个账号；桌面「切换账号」或在已登录时选择其他账号渠道，会先退出本机账号再以所选 `tenant_hint` 发起新登录。
- 令牌由桌面本机服务按 SSO issuer 加密保存，不进入页面、localStorage 或日志；替换现有按 `siteId` 保存的设备凭据。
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
   默认监听 `CODA_SSO_HOST=0.0.0.0`、`CODA_SSO_PORT=3010`。启动时自动持有 PostgreSQL advisory lock 顺序执行 `migrations/m001Initial.sql` 至 `m023GatewayRole.sql`。
3. 构建并启动模型网关（SSO 至少成功启动过一次后）：
   ```bash
   bun run build:gateway
   NODE_ENV=production bun build/gateway/index.js
   ```
   默认监听 `CODA_GATEWAY_HOST=0.0.0.0`、`CODA_GATEWAY_PORT=3020`。网关经 `CODA_GATEWAY_DATABASE_URL` 以 `codaGateway` 角色连接同一数据库（§17.6），读取与 SSO 相同的主密钥、Origin、站点与可信代理变量，不执行迁移；库中缺少存储密钥、或连接角色权限超出 §17.6 时拒绝启动。状态未知的计费记录由网关每分钟对账。

### 17.2 环境变量清单

| 服务 | 变量 | 必填 | 说明 |
| --- | --- | --- | --- |
| `apps/sso/server` | `CODA_SSO_ORIGIN` | 是 | 对外公共 HTTPS Origin（如 `https://auth.codabot.app`） |
| `apps/sso/server`、`apps/gateway`、`apps/lite/server` | `CODA_GATEWAY_ORIGIN` | 可选 | 网关 `/v1` 对外 HTTPS Origin（如 `https://gateway.codabot.app`），未设置时与 `CODA_SSO_ORIGIN` 同源；网关进程按它校验 `/v1` 的 Host 与 Origin |
| `apps/sso/server` | `CODA_SSO_HOST` / `CODA_SSO_PORT` | 可选 | 监听地址与端口，默认 `0.0.0.0` / `3010` |
| `apps/gateway` | `CODA_GATEWAY_HOST` / `CODA_GATEWAY_PORT` | 可选 | 网关监听地址与端口，默认 `0.0.0.0` / `3020`；其余变量与 SSO 共用：`CODA_SSO_SECRET`、`CODA_SSO_ORIGIN`、`CODA_SSO_TRUSTED_PROXIES`、站点 Origin/名称/模型声明与 `CODA_CLOUD_DOWNLOAD_ORIGINS` |
| `apps/gateway` | `CODA_GATEWAY_DATABASE_URL` | 是 | 以 `codaGateway` 角色连接 SSO 数据库的连接串（§17.6）；不得复用 `CODA_SSO_DATABASE_URL`，超级用户、表所有者或能读取 SSO 私密列的角色会被拒绝启动 |
| `apps/sso/server` | `CODA_SSO_TRUSTED_PROXIES` | 经代理部署时必填 | 逗号分隔的可信代理 IP 或 CIDR，缺省不信任转发头，禁止 `true`、主机名及 `/0` |
| `apps/sso/server` | `CODA_SSO_DATABASE_URL` | 是 | PostgreSQL 连接串 |
| `apps/sso/server` | `CODA_SSO_SECRET` | 是 | 64 位十六进制主密钥（32 字节），用于 AES-256-GCM 密封 |
| `apps/sso/server` | `CODA_SSO_BOOTSTRAP_ADMIN_EMAIL` | 首次初始化时必填 | 首个管理员邮箱（小写匹配），仅在库中无任何管理员时生效一次 |
| `apps/sso/server` | `CODA_SITE_A_ORIGIN` / `CODA_SITE_A_LABEL` | 可选 | `siteA` 地址与名称，默认 `https://aitreez.com` / `AITREEZ` |
| `apps/sso/server` | `CODA_SITE_B_ORIGIN` / `CODA_SITE_B_LABEL` | 地址必填 | `siteB` HTTPS 地址，名称可选，默认 `🍑Code` |
| `apps/sso/server` | `CODA_SITE_A_MODELS` / `CODA_SITE_B_MODELS` | 可选 | 共享 schema 校验的模型声明 JSON 数组；未设置按上游权益解析，空字符串或 `[]` 明确禁用该站点全部模型 |
| `apps/sso/server` | `CODA_SITE_A_MUSIC_CLIENT_ID` / `CODA_SITE_A_MUSIC_CLIENT_SECRET` | 启用伙伴音乐时必填 | `siteA` 音乐伙伴 OAuth 凭据 |
| `apps/sso/server` | `CODA_SITE_B_MUSIC_CLIENT_ID` / `CODA_SITE_B_MUSIC_CLIENT_SECRET` | 启用伙伴音乐时必填 | `siteB` 音乐伙伴 OAuth 凭据 |
| `apps/sso/server` | `CODA_SITE_A_OIDC_*` / `CODA_SITE_B_OIDC_*`（`ISSUER`、`CLIENT_ID`、`CLIENT_SECRET`） | 启用跳转登录时三者必填 | 站点自有 OIDC 身份源的 issuer 与机密客户端凭据，见 §4.2；siteB 的 issuer 为 `https://sso.xpeach.codes/t/acme` |
| `apps/sso/server` | `CODA_CLOUD_DOWNLOAD_ORIGINS` | 推荐 | 逗号分隔的额外可信媒体下载 HTTPS Origin 白名单 |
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
   脚本在单个 PostgreSQL 事务与 advisory lock 下验证：`users` 表为空、`ssoConfig` 尚未配置 `mail`、且 Turnstile 已启用并同时具备 `siteKey` 与 `secretKey`；随后写入密封的 `mail`、`turnstile` 及开启状态的 `registration`。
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

同 Origin 部署下，反向代理将 `/oidc/`、`/api/sso/`、`/sso/` 转发至 `apps/sso/server`（如 `127.0.0.1:3010`），`/v1/` 转发至 `apps/gateway`（如 `127.0.0.1:3020`），其余路径转发至冻结工作台 `apps/desktop/server`（如 `127.0.0.1:3000`）。将 `CODA_SSO_TRUSTED_PROXIES`（SSO 与网关共用）设为 Express 实际接收到连接的代理地址：原生同机代理通常为 `127.0.0.1/32,::1/128`，Docker 端口映射下可能是专用网络网关地址，应按实际连接核对并仅信任该入口。不得无条件信任全部代理；可信入口必须覆盖 `X-Forwarded-For` 为自己确认的 `$remote_addr`，不追加客户端自带的值，以保证限流与审计使用真实来源。Host 校验始终使用配置的公共 Origin，不依赖转发 Host/Proto。

网关使用独立域名时（设置 `CODA_GATEWAY_ORIGIN=https://gateway.codabot.app`），另建一个 `server_name gateway.codabot.app` 的站点，只将 `location ^~ /v1/` 按下例同样的头部转发到 `apps/gateway`；`auth.codabot.app` 上的 `/v1/` 会被网关的 Host 校验拒绝，可从该站点移除。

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
    proxy_read_timeout 150s;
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

网关启动时用 `has_column_privilege` 核对连接角色：能读取上述任一私密列或 `ssoConfig`（含超级用户与表所有者）即拒绝启动。之后的迁移若让网关读写新的表或列，须在同一迁移中补充对 `codaGateway` 的授权，否则网关对应请求会因权限不足失败。

ACT：网关仍持有主密钥以解封数据库存储密钥，签名私钥等 SSO 私密数据与网关数据共用同一把数据密钥；隔离依靠列级授权，网关拿不到这些密文。若要做到即使数据库凭据外泄也无法解密，需把网关使用的数据改为独立派生密钥密封并迁移存量密文。

## 18. 已验证范围与未验证边界

- 已验证范围：
  - 构建使用 `gemini-4-argon` 生成实现，审查使用 `gpt-6-astra`；OIDC 生命周期、规格计价与账务锁、媒体恢复、音乐伙伴、支付、管理配置和独立部署的所提交静态审查范围均已有通过结论。工作台/SSO 解耦首轮静态审查指出旧 relay 阻断未覆盖后台调度与执行入口；修复后的复审请求收到 HTTP 429，尚未完成复审。临时 SQLite 手动验证覆盖了各一条 `queued` 和 `unknown` 音乐任务：启动后调度表为空，状态结果中的 `code` 为 409，手动恢复抛出状态 409；出站回调替身未被调用。这些结果不证明真实 HTTP 状态码或实际出站门控已验证。静态审查不替代下列未执行的功能验收。
  - 全仓工作区包（含 `apps/sso/server`、`apps/sso/web`、`apps/desktop/server`、`apps/lite/web`、`apps/desktop/web`、`apps/desktop/shell`、`packages/identity`、`packages/music`、`packages/providers`、`packages/dshHarness` 等）的 `bun run typecheck` 通过；SSO 与工作台路由表已重新生成。
  - `apps/sso/server`、`apps/sso/web`、`apps/lite/web`、`apps/desktop/server`、`apps/desktop/web`、`packages/dshHarness`、`packages/mcp`、`build:tools`、`build:ext` 生产构建通过。
  - macOS Apple Silicon 完整桌面构建在显式将 Rustup 的 `~/.cargo/bin` 放到本次命令 `PATH` 首位、并设置 `CODA_DESKTOP_ACCOUNT_ORIGIN` 后通过，生成 DMG 和完整更新包。随后安装到本机 `~/Applications/Coda Bot.app`，真实窗口已显示项目首页及原有项目，本机首页返回 HTTP 200；指定生产测试地址的未登录账号状态接口返回 503。此结果不代表登录后功能通过。
  - 本机独立 Docker Compose 项目 `codassotest` 已启动 SSO 与 PostgreSQL 16，绑定 `127.0.0.1:3310`，健康检查通过；状态、SSO 页面与 OIDC 发现文档返回 HTTP 200，未登录管理接口返回 401。该实例尚未配置真实邮件、Turnstile 或真实站点 B，公开注册保持关闭。
  - 已在本机 Chromium 登录态下验证账户概览、钱包、安全页面及后台多个模块的 URL 切换；后台深链接刷新保持模块，浏览器前进后退、旧钱包返回地址和退出确认取消正常。排版整理后已复查桌面端用户、积分、模型、支付、账户概览与钱包页面，并在窄屏视口下核验账户页、后台折叠导航的呈现及表格横向滚动。未验证真实支付和一次性密钥弹窗的导航拦截；窄屏折叠菜单的展开交互尚未完成核验。
  - 本机测试库已应用 `m014ChannelAccessToken`，`channels.sealedAccessToken` 已创建；Chromium 已核验五类侧栏、渠道访问令牌输入、渠道启用开关状态切换及注册配置弹层。真实 AITREEZ 访问令牌读取初次因本机代理将域名解析为 `198.18.0.0/15` fake-ip、触发 SSRF 保留地址拦截而返回 503；仅在本机测试 Compose 中为该域名设置 DoH 核实地址的精确映射后，真实目录预览成功返回 169 个模型、6 个大分类与 22 个计费分组，未放宽生产 SSRF 规则。模型价格与渠道绑定的最终写入未代替管理员执行。
  - 解除音乐模型强制 `specs.music` 后，真实 AITREEZ 预览中的 `music-v6mini-mashup-3` 已恢复为可选择的自动配置项，按当前换算比例建议 378 积分/次；Coda 与站点音乐任务在缺少能力声明时使用统一 `musicInputSchema` 做协议校验，已有声明时继续兼容模型能力校验。未发起真实音乐生成或扣费。
  - 为本机隔离测试库直接创建了一个邮箱验证状态仅供测试的 Coda Bot 管理员，通过实际 HTTP 接口验证密码登录、启用 TOTP、恢复码二次登录和管理员读取接口。密码、TOTP 密钥及剩余恢复码仅保存在本机受限权限文件；这些操作不代表真实邮箱注册或生产部署验收。
  - `apps/sso/web` 登录、找回密码和不可用租户界面在真实 Chromium 浏览器中的渲染与交互核验；恢复码窗口改动后重新检查了登录和找回密码入口，未输入凭据。恢复码窗口本身仍待登录后验证。
  - 使用独立临时数据目录，经真实宿主 HTTP 模块入口启动本机 DSH `0.2.0-rc.2`，已确认 `running=true`、未登录模型目录为空、导入本机凭据动作返回 403；这不等同于完整桌面 APP 或登录后生成验证。
  - 在隔离的临时 PostgreSQL 16 容器与 `apps/sso/server` 实例上，以直接写入的测试账号执行了部分本机 HTTP 验证，容器已删除。观测结果包括：启用 TOTP 前管理接口返回 403、启用后取得 10 个恢复码；桌面客户端授权码及 PKCE 流程返回令牌；`codaGateway` 令牌访问账户权益接口返回 401、Cookie 权益返回中未包含 `specPricing`；图片规格错误为 400、余额不足为 402；无渠道时图片和视频预扣记录分别为 250、600 积分并进入 `released`；本地签名的 EZpay 成功通知及重放均返回 `success`，错误金额通知返回 `fail`，订单状态为 `disputed`；将会话到期时间手动提前后 Cookie 返回 401、刷新返回 200，重放旧刷新令牌返回 400，之后的网关访问返回 401。该验证使用本机写入的账号和自行构造的支付通知，未覆盖真实注册、第三方支付、实际付费生成、工作台 BFF 或 NewAPI OIDC 用户信息授权；最后一次脚本仅输出状态，未逐项断言错误代码、JWT 声明、账本笔数或积分有效期快照。
  - 在隔离的临时 PostgreSQL 16 容器与本机 `apps/sso/server`、`apps/desktop/server`（工作台 BFF `createCloudIdentity`）上完成了 OIDC BFF 全链路实测（验证后已删除临时容器与临时 SQLite 目录）：修复了 `/oidc/introspect` 在客户端同时使用 HTTP Basic 与表单 `client_id` 时被 `strictObject` 拒绝的问题；实测确认 `beginLogin`、`completeCallback`、`commitCallback` 签发并保存 `profile.issuer="${ssoOrigin}/oidc"`、`profile.tenant="coda"` 的工作台会话，只读验签与写请求实时 `/oidc/introspect` 均通过，`gatewayAccessToken` 换取 `aud="codaGateway"` 令牌并调用 SSO `/v1/models` 返回 200，桌面设备 `aud="codaWorkbench"` Bearer 经 `authenticateBearer` 实时核验通过，工作台 `logout` 调用 `/oidc/revoke` 撤销会话后原桌面 Bearer 再次核验立即返回 401。
  - 在隔离的临时 PostgreSQL 16 容器与本机 `apps/sso/server` 实例上完成了 `newApiSiteA` OIDC 授权与受众隔离实测（验证后已删除临时容器）：首次 `GET /oidc/authorize` 返回 302 跳转至 `?mode=consent` 同意页，`POST /api/sso/oidc/consent` 批准后签发授权码，`POST /oidc/token`（HTTP Basic 客户端认证 + PKCE `S256`）返回 `aud="oidcUserinfo"`、`azp="newApiSiteA"`、`tenant="coda"` 的 ES256 Access Token 与 ID Token 且不签发 `refresh_token`；该令牌调用 `GET /oidc/userinfo` 返回 200（`sub` 为 coda 用户内部 UUID，`tenant="coda"`），调用 `/v1/models` 与 `/api/sso/account/entitlement` 均返回 401，`newApiSiteA` 调用 `/oidc/introspect` 返回 403，请求 `coda.gateway` scope 返回 400。
  - 网关修复了 Zod v4 下禁用倍率字段缺少 `.optional()` 导致普通生成请求被拒的问题。独立 PostgreSQL 16 与本机 SSO 实测：图像请求的顶层 `best_of`、`options.num_outputs`、`metadata.batch_size` 和数组形式的 `options` 均返回 400 `invalid_request` 且没有创建预扣；正常规格请求进入预扣，无渠道时返回 503。该验证未覆盖其他生成协议，也未向真实上游派发。
  - 按 `docs/archive/ssoRemediationPlan.md` 完成 P0 与 W1–W5 整改：`packages/identity`、`apps/sso/server`、`apps/sso/web`、`apps/desktop/server` 的 `bun run typecheck` 与生产构建（`build:cloudSso`、`apps/sso/web build`）通过，路由表校验无变更。隔离数据库下的 `m015SsoIndexes.sql` 迁移执行、未知同步用量人工处置、TOTP 跨挑战限流、流式断连结算与站点上游并行调用仍属静态与编译验证，尚未在真实上游或浏览器环境逐项实测。
- 未验证边界（不宣称为已通过）：
  - 桌面构建首次因 Homebrew Rust 缺少 `wasm32-unknown-unknown` 报 `E0463`，后经用户授权指定已安装该目标的 Rustup 工具链构建成功。已验证隔离数据目录下的进程启动和本机首页响应；最终安装、页面显示、交互及登录后的功能仍需验证。
  - 未连接真实 Resend、Turnstile、EZpay 生产商户或付费模型/音乐上游执行真实扣费、发信或在线支付回调。
  - 共享安全出站工具的流式请求手动验证因根工作区无法解析 `@coda/identity/oidc` 包导出而在发出 HTTP 前受阻，未改用其他路径重复尝试；流式上传已完成类型检查和静态审查，尚无实际大文件传输通过证明。
  - 独立 SSO 镜像已在本机隔离的 PostgreSQL 16 容器中启动，13 个迁移全部执行成功；健康接口、三租户目录、OIDC 发现文档、JWKS、静态前端页面及未登录网关/管理 API 的 401 边界已通过手动 HTTP 检查。错误 Host 与跨来源写请求均返回 403，未支持的 OIDC grant 返回 400；非法支付通知返回纯文本 `fail` 并写入通知审计。上述结果不覆盖积分并发结算、真实支付回调及 OIDC 登录后的管理界面和钱包交互。

