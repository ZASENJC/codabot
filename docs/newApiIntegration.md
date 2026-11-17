# NewAPI 与合作站点接入契约

> 本文定义上游 NewAPI 站点的 **标准接口适配** 与 **Coda 合作站点协议 v1（`codaPartnerV1`）** 契约，并保留关键验证记录。三租户身份、OIDC 签发、积分账本与网关路由总则以 [Cloud SSO 规则](./cloudSso.md) 为准：桌面端、移动端、DSH 与线上 Web 工作台统一持 SSO 签发的访问令牌（`aud="codaGateway"`）请求独立网关 `apps/gateway`（`/v1/*`、`/v1beta/*`），绝不直接持有上游凭据或直连站点生成接口。
> 本契约不代表任意 NewAPI 部署都已启用全部扩展能力；实施时以目标站点实际部署版本与本文映射规则为准，不猜测缺失能力。

## 1. 资料来源与优先级

1. NewAPI 官方鉴权说明：[Authentication](https://github.com/QuantumNous/new-api/blob/master/docs/authentication.md)。
2. NewAPI 官方接口文档仓库：[NewAPI Docs v1](https://github.com/QuantumNous/new-api-docs-v1)。
3. NewAPI 官方用户字段：[model/user.go](https://github.com/QuantumNous/new-api/blob/master/model/user.go)。
4. Coda 上游统一管理顶层设计：[Coda SSO / Gateway 上游统一管理架构设计](./codaSsoGatewayUnifiedDesign.md)。
5. 本仓库核心实现：
   - `packages/identity/src/newApi.ts`：标准账密登录、注册、2FA、刷新、退出、权益解析，以及对 `pts_` 伙伴会话的 `/api/partner/coda/v1/models/*` 路径映射与分组级端点 60 秒缓存。
   - `packages/identity/src/partnerSignature.ts`：`codaPartnerV1` 的 S2S HMAC-SHA256 签名器（`X-Coda-*`）、`isPartnerSession`（`pts_` 前缀识别）与伙伴客户端（`401 invalid_signature` 转 `502` 并按站点 60 秒节流告警）。
   - `packages/identity/src/partnerSite.ts`：合作站点 OAuth 2.0 授权登录（`/oauth/coda/authorize`、`scope=coda.models`、PKCE `S256`、换取 `pts_` 会话）。
   - `packages/identity/src/federation.ts`：站点自有外部 OIDC 身份源跳转登录与凭据桥（如 `siteB` XPeach SSO `peachcode:credentials`）。
   - `packages/identity/src/endpoints.ts` 与 `types.ts`：19 种 `EndpointType` 词表、10 个端点族、两阶段策略合成（`synthesizeEntryEndpoints`）与分组请求头解析。
   - `packages/ssoData/src/{sites.ts,identity.ts,groupPolicies.ts,routeEntries.ts,siteGroups.ts}`：站点登录模式装配、权益合成、分组×模型两阶段策略、站点观察目录（`siteGroups`、`siteGroupModels`）、站点模型声明首次种子与运行时合并读取。
   - `apps/gateway/src/utils/gateway/{siteAuth.ts,upstream.ts,taskQuery.ts,protocols/}`：网关站点派发鉴权分流（`pts_` S2S 签名 vs `Bearer`）、可配分组请求头发送及多协议入口注册表。
   - `packages/providers/src/media/newApi.ts` 与 `packages/providers/src/compat/`：NewAPI 图片、视频、语音、音乐协议适配及视频渠道插件精确适配器（`videoChannels/`）。

如果官方接口与旧有兼容分支不同，以官方或站点已部署协议为基准，项目实现只作字段校验、密封与错误映射补充。

### 1.1 多模态兼容层与视频适配器边界

视频、音频与音乐的固定通用端口与上游端口协议转换收敛在独立模块 `@coda/providers/compat`（`packages/providers/src/compat/`），覆盖 Seedance、海螺（Hailuo）、Veo（Flow2API）、<上游供应商> Video 03、Suno、MiniMax Music、Lyria 及 Seed Audio / OpenAI Speech 语音接口；详见 [视频与音频固定通用端口及独立兼容层规范](./mediaCompatibilityLayer.md)。在线三租户统一由 SSO 认证、经 `/v1` 网关路由（`coda` 租户扣 SSO 积分，站点租户由所属站点结算、SSO 只记审计）；上游视频任务插件的请求体方言与参数预检必须在 `packages/providers/src/compat/videoChannels/` 按精确模型 ID 登记，流程见 [`videoChannelRegistration.md`](./videoChannelRegistration.md)。

## 2. 通用约定

- 固定两个外部站点租户 `siteA`、`siteB`：`siteA` 默认 `https://aitreez.com`（显示名 `AITREEZ`，可由 `CODA_SITE_A_ORIGIN` / `CODA_SITE_A_LABEL` 覆盖）；`siteB` 通过 `CODA_SITE_B_ORIGIN`（必填）与 `CODA_SITE_B_LABEL`（默认 `🍑Code`）配置。
- 每个站点的 `issuer` 为该站点的规范化 Origin，`subject` 为站点返回的稳定数字用户 ID 字符串 `String(user.id)`。无论站点采用账密代理、外部 OIDC 凭据桥还是 `codaPartnerV1` 授权登录，身份锚点 `issuer + subject` 保持不变，切换登录模式不改变 Coda 用户主键、本地工程归属与历史记录。
- 不使用用户名、邮箱或显示名作为用户主键，绝不跨站点或跨租户合并账号。
- 时间字段若上游使用 Unix 秒，服务端统一转换为毫秒时间戳；金额、额度和计价数量统一使用十进制字符串或 `BigInt` 定点换算，不使用浮点金额。
- 生产环境强制 HTTPS；本机隔离验证允许已显式配置的 loopback HTTP，所有出站请求禁止跟随重定向（`redirect: "error"`），不在 URL 中传递上游站点凭据。
- 上游站点凭据（Dashboard 登录令牌、凭据桥系统令牌 / `sk-` 密钥、伙伴 `pts_` 会话）仅由 SSO 服务端以 `CODA_SSO_SECRET` 密封保存在 PostgreSQL 中，网关进程以最小权限角色 `codaGateway` 按需读取解封；浏览器、桌面与移动端页面永不接触上游凭据。

## 3. 身份与登录接口

### 3.1 两种站点接入模式对照（`password` vs `partner`）

站点登录方式由环境变量 `CODA_SITE_{A,B}_LOGIN_MODE` 控制（默认 `password`）：

| 维度 | `password` 模式（账密代理 / 外部 OIDC 凭据桥） | `partner` 模式（合作站点协议 `codaPartnerV1`） |
| --- | --- | --- |
| 适用配置 | `CODA_SITE_{A,B}_LOGIN_MODE=password`（默认）。未配 `*_OIDC_*` 时走 NewAPI 原生账密代理；配置 `CODA_SITE_{A,B}_OIDC_{ISSUER,CLIENT_ID,CLIENT_SECRET}`（仅 SSO 持有）时走外部 OIDC 身份源跳转 + 凭据桥（如 `siteB` XPeach） | `CODA_SITE_{A,B}_LOGIN_MODE=partner`。必须配置伙伴客户端凭据（`readSitePartnerConfig` 优先整对读取 `CODA_SITE_{A,B}_PARTNER_CLIENT_{ID,SECRET}`，均为空时整对回退 `*_MUSIC_CLIENT_{ID,SECRET}`）；与同站点 `*_OIDC_*` 互斥，同时配置阻止启动 |
| 登录与风控 | 原生账密由 SSO 代收密码/2FA 并透传 `?turnstile=...`；外部 OIDC 跳转站点身份源 | 浏览器 `302` 跳转站点托管页 `${origin}/oauth/coda/authorize`（`scope=coda.models`，PKCE `S256` + `state`）；账密、2FA、Passkey、Cap/Turnstile 全在站点完成，Coda 不接触密码，用户可在站点「已授权应用」随时撤销「Coda」 |
| SSO 回调地址 | 外部 OIDC 使用 `${CODA_SSO_ORIGIN}/api/sso/sites/federation/callback` | 与外部 OIDC 共用 `${CODA_SSO_ORIGIN}/api/sso/sites/federation/callback`（音乐连接独立使用 `/api/sso/music/connection/callback`） |
| 密封凭据与寿命 | 原生账密存 Dashboard `accessToken` + Refresh Cookie；凭据桥存站点系统 `accessToken` + `siteUserId`（最长 7 天） | 存 `pts_` 伙伴会话（站点侧 12 小时有效、临期 30 秒在会话锁下自动轮换，SSO 侧刷新上限最长 7 天） |
| 权益与端点读取 | 读 `/api/user/self`、`/api/user/models`、`/api/pricing`、`/api/user/self/groups`（模型级端点并集） | 以 S2S 签名 + `X-Partner-Session` 读 5 个 `/api/partner/coda/v1/models/*` 接口（含 `/models/endpoints` 分组级端点声明） |
| 网关模型派发 | 原生账密发 `Authorization: Bearer <DashboardAccessToken>`（令牌名 `TONEAGENT`，`TokenId=0`）；凭据桥按分组查找/创建 `coda:<group>` 并发 `Bearer sk-...` | 发 S2S 签名头 `X-Coda-*` + `X-Partner-Session`（不发 `Authorization`；站点日志令牌名 `CODA`，`TokenId=0`） |
| 平滑切换与兜底 | 切至 `partner` 后，升级前未过期的旧账密会话继续按 Bearer 正常调用至自然过期 | `partnerSigner` 在两种模式下均注入 SSO 与网关；切回 `password` 后存量 `pts_` 会话仍可签名调用、轮换与退出至过期；缺伙伴密钥时 `pts_` 请求直接返回 503（失败关闭，绝不退回 Bearer） |

### 3.2 `password` 模式的身份接口

| 能力 | NewAPI 接口 | 统一规则 |
| --- | --- | --- |
| 登录与注册选项 | `GET /api/status` | 读取密码登录、注册、邮箱验证与人机验证配置（优先解析 `captcha` 区分 Cloudflare Turnstile `site_key` 与自托管 Cap 公网 HTTPS `origin` + `site_keys.{login,register,reset_password}`，旧站点回退 `turnstile_check` + `turnstile_site_key`；开启验证但公钥缺失或格式非法时按 503/502 拒绝）；不支持的能力不展示 |
| 注册 | `POST /api/user/register` | 复用 NewAPI 注册字段，密码只用于当次站点请求，不落盘 |
| 注册验证码 | `GET /api/verification?email=<email>` | 只向目标站点请求验证码，不跨站点复用 |
| 密码加密公钥 | `GET /api/user/login/encryption-key` | 站点启用时按返回的 `kid` 和公钥执行 RSA-OAEP/AES-GCM；禁用时不自行发明加密 |
| 密码登录 | `POST /api/user/login` | 支持官方 `password` 或 `password_encrypted` + `encryption_key_id` |
| 双重验证 | 官方 `POST /api/user/login/2fa`；可选 `POST /api/user/login/verify` | 每站只配置一种路径，默认官方 `/2fa`；通过 `CODA_SITE_A_VERIFY_PATH` / `CODA_SITE_B_VERIFY_PATH` 显式改走 `/verify`，不在一次登录中尝试两条路径 |
| 当前用户 | `GET /api/user/self` | 返回稳定用户资料、状态和额度字段 |
| 刷新 | `POST /api/user/auth/refresh` | 使用站点 Refresh Cookie 和 `X-Auth-Session`；并发刷新合并单飞不重复轮换 |
| 退出 | `POST /api/user/auth/logout` | 先撤销 SSO 本地会话与关联刷新族，再尝试撤销上游会话，如实返回 `upstreamSignedOut` |

登录或换码成功后，身份适配器统一产出 `SiteAuthBundle`：

```ts
type SiteAuthBundle = {
  accessToken: string;           // DashboardAccessToken、系统令牌或 pts_ 伙伴会话
  expiresAt: number;             // 毫秒时间戳
  refreshToken?: string;
  refreshExpiresAt?: number;
  sessionId?: string;
  profile: {
    issuer: string;              // 站点 Origin
    subject: string;             // String(user.id)
    username: string;
    displayName: string;
  };
};
```

- SSO 会话最长 7 天，并受上游凭据刷新上限约束；浏览器只持有 SSO 签发的随机 `HttpOnly` Cookie（`__Host-codaSso`）。
- 线上 Web 工作台会话的跨标签页 Web Locks 串行、`revision` 广播与 `x-coda-user` 比对见 [Cloud SSO 规则](./cloudSso.md) §12 与 [双站点设计](./archive/dualSiteIdentityDesign.md) §17.4。

### 3.3 合作站点协议 `codaPartnerV1` 完整契约

1. **命名规范（`tone` → `coda`，无旧名兼容）**：
   - 路由前缀固定为 `/api/partner/coda/v1/*`、`/api/partner/coda/oauth/*`，浏览器授权页为 `/oauth/coda/authorize` 与 `/oauth/coda/consent`，签名头为 `X-Coda-*`，权限范围为 `coda.basic`、`coda.music`、`coda.models`、`coda.admin`，客户端显示名默认 `Coda`。
   - 旧 `/api/partner/tone/*` 返回 404，旧 `X-Tone-*` 头按未签名返回 `401 invalid_signature`，旧 `tone.*` scope 返回 `invalid_scope`；存量 `partner_sessions` 与 `partner_grants` 由站点启动迁移 `MigratePartnerScopesToCoda` 幂等改写。
   - 站点分组开放白名单统一为 `coda_usable_groups`（后台设置键 `group_ratio_setting.coda_usable_groups`，由 `MigrateCodaUsableGroupsOption` 迁入并删除旧 `toneagent_usable_groups`）。站点内部存储键（如 `partner_tone_setting`、`<合作方密钥变量>`、`<合作方密钥前缀>`、`<合作方存储前缀>`）保持原名不变。
2. **OAuth 2.0 授权、Scope 隔离与总开关**：
   - 浏览器跳转 `GET /oauth/coda/authorize`（纯 OAuth 2.0 授权码 + PKCE `S256`，不签发 `id_token`），`scope` 必须为 `{coda.music, coda.models}` 的非空单空格分隔子集。
   - 站点 `partner_grants` 记录用户已同意的 scope 并集（只增不减，生产 `skip_consent = false`），授权码表 `partner_o_auth_codes.scope` 精确记录当次请求范围，`POST /api/partner/coda/v1/oauth/token` 签发的 `pts_` 会话仅携带该授权码的 scope（因此音乐连接会话绝无 `coda.models` 权限；非 OAuth 登录签发的伙伴会话自动剥离 `coda.models`）。
   - 站点开关 `partner_tone_setting.models_scope_enabled`（默认 `false`）：关闭时新授权请求返回 `invalid_scope`，存量含 `coda.models` 的会话调用 `/models/*` 或模型转发接口一律返回 `401 invalid_session`，音乐 `coda.music` 不受影响。
   - 会话轮换调用 `POST /api/partner/coda/v1/sessions/refresh`；退出登录只调用 `DELETE /api/partner/coda/v1/sessions/current`（严禁调用撤销同客户端全部会话的 `DELETE /sessions`，确保退出 Coda 登录不断开音乐连接）。
3. **S2S HMAC-SHA256 签名规范**：
   - 待签字符串：
     ```text
     METHOD.toUpperCase() + "\n" + pathWithQuery + "\n" + timestamp + "\n" + nonce + "\n" + hex(sha256(bodyBytes))
     ```
   - 请求头：`X-Coda-Client: <clientId>`、`X-Coda-Timestamp: <unixSeconds>`（±300 秒时间窗）、`X-Coda-Nonce: <base64url>`（24 随机字节，站点侧 10 分钟一次性防重放）、`X-Coda-Signature: v1=<hex>`；携带用户会话时附加 `X-Partner-Session: pts_...`（不发送 `Authorization`、`Cookie` 或 `New-Api-User`）。
   - `pathWithQuery` 必须与实际发出请求行完全一致（例如 Gemini 流式的 `?alt=sse`）；GET/DELETE 空体取空字节 SHA-256，POST JSON 或 `multipart/form-data` 均先固定为同一份 `Buffer` 再计算摘要并原样发送。
4. **5 个只读目录与资料接口（均要求 S2S 签名 + `X-Partner-Session` + `coda.models`）**：
   - `GET /api/partner/coda/v1/models/self`：返回最小用户字段 `{ success: true, data: { id, username, display_name, status, role, group, quota, used_quota } }`（不含推广码、个人设置或支付客户号）。
   - `GET /api/partner/coda/v1/models/user-models`：结构同 `GET /api/user/models`（`{ success: true, data: string[] }`）。
   - `GET /api/partner/coda/v1/models/groups`：结构同 `GET /api/user/self/groups`（含 `coda_usable_groups` 与分组倍率）。
   - `GET /api/partner/coda/v1/models/pricing`：结构同已登录 `GET /api/pricing`（含 `coda_usable_groups`、分组倍率与模型级 `supported_endpoint_types`）。
   - `GET /api/partner/coda/v1/models/endpoints`：返回 `{ success: true, data: { groups: Record<string, Record<string, string[]>> } }`，仅输出用户可用分组与 `coda_usable_groups` 交集下各已启用渠道聚合出的「分组 → 模型 → 端点类型」列表（Coda 进程内按会话摘要缓存 60 秒、最多 512 项；仅站点明确返回 404 时回退到 `pricing` 的模型级端点并集并短缓存，其他非 2xx、无效 envelope、schema 校验失败及签名错误按协议失败且不写负缓存）。
5. **模型转发、令牌名 `CODA` 与分组上限**：
   - 伙伴模型调用放行 `/v1/*`、`/v1beta/models/*` 以及「具备 `coda.models` 且不具备 `coda.music`」会话的 `/music/v1/*`；明确拒绝 `/v1/realtime*`、`/v1/dashboard/*` 与一切 WebSocket 升级请求，不放行 `/mj/*`、`/pg/*` 或其他 `/api/*`。
   - 站点中间件打标 `partner_model_relay` 并清空音乐专属 `partner_purpose`（不走音乐严格路径、不记伙伴作品、不解析伙伴上传来源），复用 `setupUserRelayToken` 以 `TokenId = 0`、日志令牌名 **`CODA`** 直接从用户站点钱包或有效订阅扣费；候选分组限定为「用户可用分组 ∩ `coda_usable_groups`」（钱包分组优先于订阅分组），请求头优先读取 URL 编码的 `X-Coda-Group`（兼容 `X-ToneAgent-Group`），不在候选分组内或触发 `group_allow_ips` 限制时返回 403。

## 4. 用户资料到权益的映射

SSO 与网关将站点用户资料（`password` 模式的 `/api/user/self` 或 `partner` 模式的 `/api/partner/coda/v1/models/self`）及模型/定价数据统一映射为 `SiteEntitlement`：

```ts
type SiteEntitlement = {
  status: "active" | "expired" | "disabled";
  plan: { code: string; name: string };
  modelIds: string[];
  modelMetadata?: Record<string, SiteModelMetadata>;
  quota: null | {
    unit: string;
    remaining: string;
    resetAt: number | null;
  };
  manageUrl: string;
  rechargeUrl: string;
};
```

| 统一字段 | 来源与映射规则 |
| --- | --- |
| `status` | `status === 1` 映射 `active`；其他状态映射 `disabled`。只有站点明确提供套餐到期状态时才使用 `expired`，不能由额度为 `0` 推断过期 |
| `plan.code` / `plan.name` | 取用户 `group`（站点另有显示名时 `name` 取显示名） |
| `modelIds` / `modelMetadata` | 基于 `/api/user/models`（或 `/models/user-models`）结合 `pricing`、`groups`、`/models/endpoints`，经站点 `coda_usable_groups` 上限、数据库 `siteModelDeclarations` / `upstreamSiteSettings` 与两阶段分组策略（§5.1–§5.2）合成；同一模型属于多个可计价分组时，主分组沿用原 ID，其余分组生成 `<modelId>@<encodeURIComponent(group)>` 条目；空数组表示无可用模型 |
| `quota.unit` / `remaining` | 站点剩余额度换算展示（1 积分 = 500000 quota），严禁用 `used_quota` 代替剩余额度；未提供时 `quota` 为 `null` |
| `quota.resetAt` | 无明确重置时间时固定为 `null` |
| `manageUrl` / `rechargeUrl` | 固定为配置站点的 `${origin}/console` 与 `${origin}/console/topup` |

## 5. 模型目录、端点词表、能力声明与网关派发

网关对外统一提供三种模型列表格式（共享同一份实时合成后的 `SiteEntitlement`）：
- `GET /v1/models`：默认返回 OpenAI 兼容列表格式；请求携带 `anthropic-version` 头时返回 Anthropic 模型列表格式。
- `GET /v1beta/models`：返回 Gemini 模型列表格式（按条目有效端点生成 `supportedGenerationMethods`）。

### 5.1 站点模型能力声明数据库化与视频适配器边界

迁移 `m042GroupModelAndSiteDeclarations` 将站点模型能力声明与目录模式迁入 PostgreSQL（`siteModelDeclarations` 与 `upstreamSiteSettings`，`codaGateway` 角色只读 `SELECT`）：

1. **环境变量降级为首次启动幂等种子**：
   - `CODA_SITE_A_MODELS` / `CODA_SITE_B_MODELS` 仅在 SSO 启动执行 `seedUpstreamSiteDeclarations` 且数据库 `upstreamSiteSettings` 尚无对应站点行时运行一次：未设置环境变量时写入 `declaredModelsOnly = false`；显式设置非空 JSON 数组时写入 `declaredModelsOnly = true` 并将模型写入 `siteModelDeclarations`（`enabled = true`）；设为空串或 `[]` 时写入 `declaredModelsOnly = true` 且初始白名单为空。非法 JSON、字段结构不符或重复/含空白逗号的模型 ID 仍在监听前报错退出。
   - 一旦 `upstreamSiteSettings` 中已有该站点记录，运行时完全以数据库为准，重启或后台清空声明绝不会被环境变量覆盖回写。
2. **数据库声明结构与运行时过滤**：
   - `siteModelDeclarations.spec` JSONB 采用与 `@coda/providers/compat` `modelCatalogEntrySchema` 及 `coda` 后台「能力规格（JSON）」一致的严格校验：

| 字段 | 规则 |
| --- | --- |
| `id` / `modelId` | 必填，调用时原样作为真实模型 ID 匹配，禁含空白字符或英文逗号，长度 1–256 |
| `label` | 必填，用户可见名称（1–128 字符） |
| `type` + `protocol` | 固定对应五种模态：文本 `text` + `openaiChatCompletions`、图像 `image` + `openaiImages`、视频 `video` + `newApiVideoAsync`、语音 `audio` + `openaiSpeech`、音乐 `audio` + `newApiMusicAsync` |
| 类型能力规格 | 文本可选 `maxOutputTokens`、`contextWindow`、`reasoningLevels`、`streaming`、`toolCalls`；图像可选 `vendor`、`endpointStyle`、`modes`、`imageSizes`、`imageRatios`、`qualities`、`outputFormats`、`maxReferences`、`supportsMask`；视频可选 `vendor`、`endpointStyle`、`modes`、`durationResolutionMap`、`audio`；语音/音乐可选 `vendor`、`endpointStyle`、`voices`、`formats`、`sampleRates`、`maxReferences`（音乐另可内联 `music`，其 `music.modelId` 须与模型 ID 一致） |

   - `enabled = false` 的声明模型在对应站点目录中强制屏蔽；`upstreamSiteSettings.declaredModelsOnly = true` 时仅放行已声明且启用的模型与实时权益的交集，`declaredModelsOnly = false` 时未声明模型按 `@coda/providers/compat`（`resolveUpstreamCompatModel`）与 `@coda/music`（`getDirectMusicCapabilities`）推导通用规格。
   - 管理员在 SSO 后台「模型与能力」（顶部切换 `AITREEZ` / `🍑Code`）维护声明，并可从下方聚合自 `siteGroupModels` 的「未声明观察候选」一键预填登记（自动识别模态并提示 `videoAdapter` / `musicCapability` / `genericSpecs` 缺口）。
3. **视频渠道代码适配器硬边界**：
   - 上游 NewAPI 视频模型由任务插件（如 Flow2API Veo、BotCF Seedance/H3、<上游供应商> `video-03`）执行，其专有请求体组装与时长/分辨率/参考图校验必须在代码侧 `packages/providers/src/compat/videoChannels/`（唯一登记点 `videoChannels/index.ts`）按精确模型 ID 登记，遵循 [`videoChannelRegistration.md`](./videoChannelRegistration.md)；仅在后台新增 JSON 声明不能替代代码适配器。

#4. **声明写入版本与音乐能力门槛**：
   - 新建声明必须提交 `expectedUpdatedAt: null`，编辑、启停与删除必须提交读取时的 `expectedUpdatedAt`；服务端在管理事务行锁内核对，记录已存在、已更新或已删除时返回 409，不用 UPSERT 覆盖或复活陈旧版本。
   - 启用的音乐模型必须已有 `specs.music` 或代码音乐档案；后台保存与环境变量首次种子都执行同一校验，缺少能力的预登记只能保持停用。

## 5.2 19 种端点类型词表、观察目录与两阶段分组策略

1. **19 种规范化 `EndpointType` 与 10 个端点族**：
   - 上游 `supported_endpoint_types` 与 `/models/endpoints` 经 `parseSupportedEndpoints` 统一转为短横线小写、归并常见别名（如 `openai_responses` → `openai-response`、`chat` → `openai`）、丢弃未知值并按固定词表排序：
     - **文本族 `text`（6）**：`openai`、`openai-response`、`openai-response-compact`、`openai-completion`、`anthropic`、`gemini`（除 `openai-response-compact` 外均可设为文本 `preferredEndpoint`；`supportedProtocols` 与 `preferredProtocol` 由其中的 `openai`、`openai-response` 派生）。
     - **向量族 `embedding`（2）**：`embeddings`、`gemini-embedding`。
     - **重排族 `rerank`（1）**：`jina-rerank`。
     - **图片族 `image`（2，另兼容 `gemini`）**：`image-generation`、`image-edit`。
     - **语音合成族 `speech`（1）**：`audio-speech`。
     - **语音识别族 `stt`（2）**：`audio-transcription`、`audio-translation`。
     - **音频生成族 `audioGeneration`（1）**：`audio-generation`。
     - **视频族 `video`（2）**：`openai-video`、`video-generation`。
     - **音乐族 `music`（1）**：`music`。
     - **审核族 `moderation`（1）**：`moderation`。
   - 未受策略显式收窄/覆盖时，基础端点自动推出 Coda 扩展端点（`openai → openai-completion`、`gemini → gemini-embedding`、`image-generation → image-edit`、`openai-video → video-generation`）；网关在预扣前与派发前校验端点支持性，不支持返回 `400 endpoint_not_supported`（`no_charge: true`），不预扣、不占用 `requestId`。
2. **站点分组与模型观察目录（`siteGroups` + `siteGroupModels`）**：
   - `@coda/sso-data/siteGroups` 在读取站点权益时按同进程 1 小时节流（或端点声明变化时立即刷新）将分组与 `(tenant, groupId, modelId, declaredEndpoints, lastSeenAt)` 异步批量写入 PostgreSQL（`codaGateway` 仅拥有观察列读写权限，不含任何用户信息），供后台分组策略预览与未声明候选展示使用。
3. **两阶段分组路由策略（`routeGroupPolicies` → `routeGroupModelPolicies`）**：
   - 三租户统一按 `evaluateRouteEntry` 顺序求值：① 站点 `coda_usable_groups` 硬上限 → ② 分组 `hidden` → ③ 分组模型筛选（`all` / `allow` / `deny`） → ④ 分组×模型 `hidden` → ⑤ 两阶段端点模式（组级 `inherit` / `restrict` / `override` 后再叠模型级 `inherit` / `restrict` / `override`） → ⑥ 三级文本首选端点（`groupModel > group > model`）。
   - 策略修订号采用 `<groupRev>:<modelRev>` 双段单调递增格式（后台重置原地 `UPDATE` 递增修订号，严禁 `DELETE`），派发前发现修订号变化立即返回 `409 channel_changed`。

### 5.3 站点派发鉴权与可配分组请求头

- **派发鉴权分流**：网关 `createSiteAuth` 对 `pts_` 伙伴会话固定发送 `X-Coda-*` 签名头 + `X-Partner-Session`（不发 `Authorization`，缺签名器返回 503）；对 `password` 模式原生会话发送 `Authorization: Bearer <DashboardAccessToken>`；对 `siteB` OIDC 凭据桥按所选分组查找或创建 `coda:<group>` 令牌并发送 `Authorization: Bearer sk-...`。
- **可配置分组请求头（`upstreamSiteSettings.groupHeaders`）**：
  - 数据库约束限定为 `['X-Coda-Group', 'X-ToneAgent-Group']` 的非空无重复子集（1–2 项），发送值统一经 `encodeURIComponent(group)` 编码（任务状态查询不附带分组头）。
  - 过渡期默认双发 `['X-Coda-Group', 'X-ToneAgent-Group']` 以兼容尚未升级识别 `X-Coda-Group` 的旧版站点 Dashboard Relay；当目标站点已上线识别并 URL 解码 `X-Coda-Group` 的版本且验证分组路由正常后，管理员可在 SSO 后台「上游与分组 → 对应站点 → 站点运行参数」取消勾选 `X-ToneAgent-Group`，切换为单头 `['X-Coda-Group']`（生产切换与彻底下线步骤见 [Cloud SSO 规则](./cloudSso.md) §17.7）。

### 5.4 当前模型调用边界

- **全客户端经网关统一接入**：桌面端、移动端、DSH 与线上 Web 工作台一律凭 SSO Access Token（`aud="codaGateway"`）经 `apps/gateway`（`/v1/*`、`/v1beta/models/*`）调用文本、向量、重排、审核、图片、语音、视频与音乐接口，不存在客户端直连上游站点的路径；客户端可使用 Bearer、`x-api-key`（Anthropic）或 `x-goog-api-key` / `?key=`（Gemini）向网关鉴权，网关向站点出站时统一替换为 §5.3 的服务端派发鉴权头。
- **图片生成与编辑**：纯文生图走 `POST /v1/images/generations`（JSON），带参考图或蒙版走 `POST /v1/images/edits`（`multipart/form-data`，总大小 ≤ 50 MiB、单图 ≤ 25 MiB、≤ 16 张参考图，按素材 SHA-256 摘要计算幂等哈希；伙伴会话对编码后的整段 multipart `Buffer` 签名），默认补齐 `response_format=b64_json`，同时返回 Base64 与 URL 时优先采用经校验的 Base64。
- **媒体下载与异步恢复**：返回外部 URL 的媒体产物必须命中 `CODA_CLOUD_DOWNLOAD_ORIGINS`（coda 租户另含渠道 `downloadOrigins`）HTTPS 白名单并禁止私网与重定向；云端工作台私有对象存储参考素材转为内联 `data:<mime>;base64,...` 提交，不向外部上游暴露预签名地址。只有已取得 `upstreamTaskId` 的异步视频、音频与音乐任务支持只查恢复，结果未知任务绝不自动重发生成。

## 6. 充值与管理入口

- 站点租户管理入口固定跳转 `${origin}/console`，充值入口固定跳转 `${origin}/console/topup`。
- SSO 不调用站点的充值、下单或支付回调接口，也不把页面跳转推断为支付完成；站点账单与额度完全由所属站点负责。

## 7. 桌面与移动端授权边界

- 早期工作台设备码接口（`/api/cloud/auth/device/*`）已随 Cloud SSO 上线下线。
- 桌面端与 Android 客户端统一通过系统浏览器发起 SSO OIDC 授权码 + PKCE `S256` 流程（回调本机单次监听端口 `http://127.0.0.1:{随机端口}/oidc/callback`），刷新令牌与访问令牌由本机服务端按 SSO `issuer` 密封存储并严格按服务端认证的 `tenant` 隔离，详见 [Cloud SSO 规则](./cloudSso.md) §5 与 §13。

## 8. 错误映射

| 情况 | 统一处理 |
| --- | --- |
| 无效、过期或已撤销的登录会话 / 伙伴返回 `401 invalid_session` | 401，清理失效会话（普通认证失败不下发清 Cookie），不删除本地工程或素材 |
| 合作站点返回 `401 invalid_signature`（伙伴密钥不匹配或时钟偏移） | 502 `partner_invalid_signature`，按站点 60 秒节流记录服务端配置告警，**不删除用户会话** |
| 站点人机验证令牌为空、校验失败或供应商变更（`CAPTCHA_CONFIG_CHANGED`） | `?turnstile=...` 原样透传上游判定；空令牌与失败保持 400 提示，`CAPTCHA_CONFIG_CHANGED` 映射为 409 `captcha_config_changed` 提示刷新页面 |
| 站点账号被停用（`self.status !== 1`） | 401「账号已停用」，不伪造 `active` 权益 |
| 用户无权访问模型、分组不在 `coda_usable_groups` 内或被路由策略隐藏 | 403 `model_not_entitled` / `model_not_available` / `upstream_forbidden`（未派发时 `no_charge: true`） |
| 请求端点不在条目有效端点集合内 | 400 `endpoint_not_supported`（附 `no_charge: true` 与 `X-Coda-No-Charge: true`，按 OpenAI / Anthropic / Gemini 客户端协议格式返回，不占用 `requestId`） |
| 预扣后、派发前路由或双段 `policyRevision` 发生变化 | 409 `channel_changed`，释放未派发预扣并提示重试 |
| 跨用户或跨租户访问工程、素材、任务 | 404，不泄露资源是否存在 |
| 请求过频或并发超限 | 429，透传或附带 `Retry-After` |
| 上游站点不可达或明确返回 5xx | 503 `upstream_error`（脱敏截断的 `upstreamMessage` 只写服务端日志，不返客户端） |
| 上游响应无法解析或协议格式损坏 | 502，不当作成功或空权益 |

错误响应不得包含密码、验证码、访问令牌、伙伴会话、渠道 Key 或内部堆栈；`apps/sso/server`、`apps/gateway` 与 `apps/desktop/server` 对外 5xx 文案统一为「服务暂时不可用，请稍后再试」。

## 9. 明确不做

- 不在一次密码登录中自动尝试 `/api/user/login/2fa` 与 `/api/user/login/verify` 两条路径；每站固定一种。
- 不用站点管理员令牌代替普通用户凭据，也不把 `used_quota` 当作剩余额度或把 `0` 额度当作套餐过期。
- 不在网关做跨协议请求体翻译（例如把 Anthropic Messages 翻译成 OpenAI Chat）；客户端按条目声明支持的原生端点调用。
- v1 不开放有状态或长连接接口（OpenAI Realtime、Responses WebSocket、Gemini Live、Files、Batch、Fine-tuning、Assistants）。
- 不在 SSO 覆盖上游站点的分组显示名或排序，不跨站点/跨租户合并账号或共享额度。
- 不直接复制 NewAPI 源码以规避协议适配（遵循其 [AGPL v3 许可证](https://github.com/QuantumNous/new-api/blob/master/LICENSE) 边界）。

## 10. 验收映射

- 两个隔离站点中相同用户名映射为独立的 `issuer + subject` 用户；同一站点从 `password` 切换到 `partner` 模式登录进入同一个 Coda 用户。
- A 站凭据不能访问 B 站资料、模型或任务；跨用户/跨租户资源返回 404，无权模型或隐藏分组返回 403。
- `quota` 准确展示站点剩余额度，缺失时为 `null`；模型列表为空时不显示“全部可用”；管理与充值链接指向对应站点 `/console` 与 `/console/topup`。
- 单站故障只使 `sites/list` 中该站 `available: false`，不影响 `coda` 与另一站点登录。
- 全仓类型检查、构建与真实 PostgreSQL / 站点 HTTP 实测通过，未实测环节如实记录。

## 11. 实际验证记录

### 早期双实例与基础适配验证
- 两个独立 `calciumion/new-api` 实例（独立数据库与端口）：实测通过同名账号隔离、跨站 404/403/401、换站退出重登、`quota` 与 `used_quota` 区分、空目录展示、管理/充值跳转及 `/2fa` 与 `/verify` 路径隔离。

### 音乐扩展协议与网易云歌词验证边界
- **音乐伙伴 OAuth**：已迁入 SSO，凭据通过 `readSitePartnerConfig` 整对读取（`CODA_SITE_{A,B}_PARTNER_CLIENT_{ID,SECRET}` 优先，未设时回退 `CODA_SITE_{A,B}_MUSIC_CLIENT_{ID,SECRET}`），授权跳转 `${origin}/oauth/coda/authorize?scope=coda.music`，精确回调地址为 `${CODA_SSO_ORIGIN}/api/sso/music/connection/callback`（旧 `/api/cloud/music/connection/callback` 与 `*_MUSIC_REDIRECT_URI` 已废弃）。连接与当前 SSO 用户 `issuer + subject` 绑定并密封存库，Coda 退出登录不踢音乐连接；音乐连接失效返回 409 `MUSIC_CONNECTION_REQUIRED`。
- **音乐任务与恢复**：提交走网关 `/v1/music/tasks` → 上游 `POST /music/v1/tasks`；新任务暂不开放伙伴专属 `sourceUploads`、作品引用与 B 站来源；已取得 `upstreamTaskId` 的任务支持只查恢复，提交响应丢失且无任务 ID 的记录保持 `unknown` 并返回 `409 submission_outcome_unknown` 停止轮询，绝不重发生成。
- **网易云歌词本机接口**：需同时配置 `CODA_SIFENG_ENABLED=1` 与 `CODA_NETEASE_API_BASE`（HTTPS，本机调试允许 loopback HTTP），仅限同源本机工作区请求访问 `/api/ai/music/{search,prepare}`。
- **词元树早期受理验证（2026-10-27）**：验证了 `deepseek-v4.1-flash`、`music-v6-generate-2` 异步提交/轮询/产物下载及 `MiniMax-H3-768P` 任务受理与 4xx 拒绝处理。

### 上游统一管理与合作站点协议联调记录（2026-11-16 ~ 2026-11-17）
- **实测环境**：本机一次性 PostgreSQL 16（跑完 `m001`–`m042` 迁移）+ 真实 SSO + 真实网关（`codaGateway` 最小权限角色自检通过），对接本地 AITREEZ 测试站 `<合作方测试栈>`（部署 `codaPartnerV1` 分支 `2714997da`，测试分组 `Coda-E2E` 绑定本地模拟渠道）与模拟伙伴站点/渠道。
- **已验证通过**：
  1. `codaPartnerV1` 协议：`/oauth/coda/authorize`（`scope=coda.models`）同意与拒绝回跳、老账密用户切换 `partner` 登录进入同一 Coda 用户 UUID、`pts_` 会话轮换、站点解除授权立即 401、退出登录只撤当前 `coda.models` 会话且保留 `coda.music` 连接；旧 `/api/partner/tone/v1/*` 返回 404，未签名请求返回 `401 invalid_signature`。
  2. 网关签名与全协议入口：`pts_` 会话经网关调用 `/v1/chat/completions`（流式与非流式）、`/v1/responses`、`/v1/messages`（Anthropic）、`/v1beta/models/*`（Gemini `alt=sse` 与向量）、`/v1/embeddings`、`/v1/images/{generations,edits}`（含 multipart 整段字节签名）、`/v1/{completions,responses/compact,rerank,moderations}`、`/v1/audio/{transcriptions,translations}` 及三种模型列表格式全部通过；AITREEZ 日志记录令牌名 `CODA`、`TokenId = 0`、分组 `Coda-E2E`；错误伙伴密钥返回 `502` 不删会话，关闭 `models_scope_enabled` 立即 401。
  3. 两阶段分组策略、观察目录与站点声明：分组级 `restrict: ["openai-response"]` 使客户端首次直连 `/v1/responses`、直调 Chat 返回 `400 endpoint_not_supported`（`no_charge: true`，`requestId` 可复用）；同组单模型 `override: ["anthropic"]` 放行 `/v1/messages`、单模型 `hidden` 返回 403；子表 `resetModel` 原地更新递增修订号并触发未派发预扣 `409 channel_changed` 全额退分；`CODA_SITE_*_MODELS` 首次启动幂等种入且重启不覆盖修改；`siteGroupModels` 观察落库与候选缺口推导、5 种模态声明往返、`declaredModelsOnly` 白名单过滤及 `groupHeaders` 切换单头 `["X-Coda-Group"]`（上游不再收到 `X-ToneAgent-Group`）全部通过。
- **未验证边界**：语音合成（E8）与视频/音频/音乐异步任务（E9）在伙伴签名链路下的状态轮询与 12 小时临期刷新未端到端跑通；真实 Claude Code / Gemini CLI / Codex CLI 客户端及付费上游真实用量字段未实测；生产环境（`生产机` 与生产 AITREEZ）尚未执行上线切换，分步上线、回滚与下线 `X-ToneAgent-Group` 操作清单见 [Cloud SSO 规则](./cloudSso.md) §17.7 与 [`productionDeployment.md`](./productionDeployment.md)。
