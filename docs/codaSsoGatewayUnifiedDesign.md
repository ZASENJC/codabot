# Coda SSO / Gateway 上游统一管理：顶层架构设计

| 项目 | 内容 |
| --- | --- |
| 适用范围 | Coda SSO、网关与三类上游（coda 渠道、AITREEZ、PeachCode）之间的登录、权益、分组策略与全端点模型调用 |
| 代码基线 | Coda `dev` 分支 `f6482a3`（0.0.2-dev.13）；上游合作站点 `42a7e3b43`（v4.0.63） |
| 参考实现与测试站 | AITREEZ（上游合作站点），本地栈 `http://<合作方测试栈>` |
| 状态 | 设计定稿。阶段 0–7 实现与阶段 8 文档收口已完成；生产发布按 §13 与现行部署文档执行 |

> 本文初始基于两个仓库的源码只读分析形成，「现状」均对应到上述基线的具体文件；后续实现偏差、实际验证与保留限制以 `cloudSso.md`、`newApiIntegration.md` 和 `versionCheckpoints.md` 为准。

---

## 0. 结论先行

1. **三条链路本质相同**：都是「用户 → 网关 → 某个 NewAPI 类站点的某个分组」。差别只在三件事：上游凭据归谁、账单归谁、事实（模型、分组、价格、端点）从哪里来。现状把这三件事和「管理策略」混在一起，所以 coda 一侧很完善，站点一侧几乎不可配置。
2. **接入层统一为「Coda 合作站点协议」**（原方案 D）。用户在站点托管页授权后，Coda 拿到绑定「Coda × 用户」的委托会话。网关用「S2S 签名 + 会话 + `X-Coda-Group`」以用户身份调用站点全部模型接口，费用仍由站点扣。
   - AITREEZ 先实现，用作参考实现和测试站：在现有伙伴协议上加一个授权范围 `coda.models`，签名、会话、刷新、撤销全部复用。
   - 伙伴协议对外命名一次性从 `tone` 切到 `coda`（scope、接口路径、签名头，见 §6.9），不保留旧名兼容；客户端显示名统一为「Coda」。
   - PeachCode 在 XPeach 实现同一契约前，先按 §16 收敛现有令牌桥。
3. **端点层统一为「端点类型」**，覆盖市面主流协议：OpenAI Chat / Responses / Completions、Anthropic Messages、Gemini generateContent，以及向量、重排、图片、语音合成与识别、视频、音乐。
   - 网关用「协议适配器注册表」逐个接入，客户端和第三方工具（Claude Code、Codex、Gemini CLI 等）都可以直连。
   - 词表直接沿用 NewAPI 的 `EndpointType`，NewAPI 没有的类型再由 Coda 扩展。
4. **端点事实不改 `/api/pricing`**。
   - 模型级声明直接读 NewAPI 已有字段：`/api/pricing` 的 `supported_endpoint_types` 与 `supported_endpoint`。
   - 分组级声明由合作站点协议新增的只读接口 `/models/endpoints` 提供。
   - 两者都缺时，由 SSO 分组策略修正。
5. **管理层统一为「路由分组 + 分组策略」**：三租户共用一张策略表、一个合成函数、一个后台页面。策略可以配置可见性、端点（模式、勾选、首选）和模型筛选。
   - 策略只能收窄授权、修正端点声明，不能放宽授权。
   - 站点侧的 `coda_usable_groups` 是上限，SSO 策略只在它之下收窄。
   - 不提供分组展示名和排序覆盖。
6. Coda 自有体系（凭据密封、修订号 CAS、预扣幂等、列级授权、审计）已经很完整。需要补的是：协议来源错位、首选协议只到模型级、单一全局定价来源、单分组单渠道、熔断限流仅进程内（§15）。

---

## 1. 现状梳理

### 1.1 三条链路对照

| 维度 | coda | siteA（AITREEZ） | siteB（PeachCode） |
| --- | --- | --- | --- |
| 登录 | SSO 自建账号 + OIDC | SSO 代收站点账密，调 `/api/user/login`（`@coda/identity/newApi`） | 联邦 XPeach SSO，`peachcode:credentials` 凭据桥 |
| 上游凭据 | 管理员渠道签发的分组固定 sk-，AAD 绑定 `billingGroup:<id>:<channelId>:<upstreamGroupId>` | 用户 Dashboard 登录令牌（整站登录态），上游合作站点 Dashboard Relay | 用户系统 accessToken，经 `/api/token` 查找或创建 `coda:<group>` sk- |
| 账单 | SSO 积分账本，预扣 / 结算 | 站点扣费，SSO 只写用量审计 | 同左 |
| 模型与分组事实 | `channels` → `channelCatalogs` → `billingGroups` → `modelBillingGroups` → `modelPrices` | 每请求实时读 `/api/user/self`、`/api/user/models`、`/api/pricing`、`/api/user/self/groups` | 同左 |
| 条目 ID | 主分组裸模型 ID，其余 `<model>@<分组UUID>` | 主分组裸模型 ID，其余 `<model>@<encodeURIComponent(group)>` | 同左 |
| 端点声明来源 | `modelPrices.specs.supportedProtocols`（全局定价来源）+ 模型级 `preferredProtocol` | `/api/pricing` 模型级 `supported_endpoint_types`，复制到所有分组条目，且只解析 Chat / Responses | 同左 |
| 网关支持的协议 | `/v1/chat/completions`、`/v1/responses` 两种文本协议，加向量、图片、语音合成、视频、音乐 | 同左 | 同左 |
| 后台可配置 | 渠道、分组、模型（启用、能力规格、首选协议） | 仅「分组显示」开关（`siteGroups.hidden`） | 同左 |
| 模型能力声明 | 后台「能力规格（JSON）」 | `CODA_SITE_A_MODELS` 环境变量 | `CODA_SITE_B_MODELS` |

关键代码位置：

- 权益合成：`packages/ssoData/src/identity.ts`（coda 大 JOIN；站点 `shapeSiteEntitlement` + `hideSiteGroups`）
- 站点条目生成：`packages/identity/src/newApi.ts` `resolveModelMetadata`、`parseSupportedProtocols`（L39，只识别 Chat 与 Responses）
- 网关协议校验：`apps/gateway/src/utils/gateway/text.ts` `assertDeclaredProtocolSupport`
- 网关派发：`apps/gateway/src/utils/gateway/upstream.ts`（站点分支，`${site.origin}${path}`，只发标准 `X-Coda-Group`）
- 网关鉴权：`apps/gateway/src/utils/gateway/auth.ts` L15，只认 `Authorization: Bearer`
- AITREEZ 侧：`middleware/auth.go` `authenticateDashboardRelay`（L433–565）；伙伴协议 `router/partner-router.go`、`controller/partner_oauth.go`、`middleware/partner_key.go`

### 1.2 现状链路示意

```mermaid
flowchart LR
  C[客户端] -->|Coda Access Token<br/>仅 Chat / Responses 等 OpenAI 形态| GW[apps/gateway]
  GW -->|coda：分组 sk-| UP1[Coda 渠道]
  GW -->|siteA：Dashboard 登录令牌 + 分组头| SA[AITREEZ]
  GW -->|siteB：系统令牌建的 coda:group sk-| SB[PeachCode]
  ADMIN[SSO 后台] -->|完整配置| DB[(PostgreSQL)]
  ADMIN -->|只有 hidden 开关| SG[(siteGroups)]
  ENV[[CODA_SITE_*_MODELS]] -.启动时.-> GW
```

### 1.3 问题清单

| # | 问题 | 说明 |
| --- | --- | --- |
| P1 | 端点声明是模型级 | NewAPI 的 `supported_endpoint_types` 是一个模型在所有渠道上的并集（上游站点 `model/pricing.go` L243–256），分组差异被抹平。实际常见「某分组背后是 Codex 类渠道，只接 Responses」。coda 侧取全局定价来源的声明，也不按分组 |
| P2 | 回退不可靠 | 网关只有在上游返回 `no_charge` 或 `x-partner-no-charge` 时才改写为 `endpoint_not_supported` 让客户端回退；其他拒绝直接失败或进入对账，且每个客户端要先失败一次 |
| P3 | 两套分组模型不对称 | coda `billingGroups` 完整；站点 `siteGroups` 只有 `hidden` |
| P4 | 配置分散 | 站点模型声明在环境变量；`coda_usable_groups` 在站点后台；分组头硬编码 |
| P5 | 看不到「分组下有哪些模型」 | 无法做分组 × 模型配置 |
| P6 | siteA 凭据过大 | Coda 经手用户的 AITREEZ 密码，持有的是整站登录态；用户在 AITREEZ 侧看不到也撤不掉 Coda |
| P7 | siteB 凭据过大且留痕 | 持有系统访问令牌；在用户账号里自动建永久 `sk-`；每请求列令牌、按用户串行（§16） |
| P8 | 协议覆盖不全 | 网关没有 Anthropic Messages、Gemini、Responses compact、Completions、语音识别、重排、审核等入口；端点词表只有两种文本协议 |
| P9 | 字段漂移 | Coda 读 `coda_usable_groups`，上游合作站点 HEAD 输出的是 `toneagent_usable_groups`（`controller/group.go:93`、`controller/pricing.go:161`）。若生产相同，会出现「目录能选、调用 403」 |

---

## 2. 设计目标与不变量

### 2.1 目标

- 一个后台、一套概念管理三租户的分组：可见性、端点（模式、勾选、首选）、模型筛选、必要时的分组 × 模型覆盖。
- 「某分组只支持 Responses」可以独立设置，客户端第一次就选对端点，不依赖失败回退。
- 网关支持市面主流协议端点，第三方客户端可以直接接入。
- 站点接入使用委托凭据：最小权限、可刷新、可过期、用户可在站点侧撤销。
- SSO 展示与网关强制使用同一个合成函数。

### 2.2 不变量（来自 `AGENTS.md` 与现有实现）

- 固定三租户，不合并账号，不跨租户共享会话、令牌、积分或资源。
- 站点账单由站点负责，SSO 对站点租户只写用量审计。
- 网关逐请求实时核验 `sid`、用户状态与模型权益，不用缓存放行。端点声明不是授权输入，可以短缓存（§7.4）。
- 站点 Origin、issuer、OIDC 与伙伴客户端配置由环境变量驱动，监听前校验。
- 策略只收窄授权；条目 ID 含义不因策略改变；已持久化的条目 ID 格式不变。
- `codaGateway` 数据库角色保持最小列级权限，对策略表只读。
- 伙伴会话值只在服务端密封保存，不进页面、响应或日志。

### 2.3 非目标

- 不新增租户，不做站点间故障切换。
- 不在 SSO 侧为站点重算价格或倍率。
- 不做分组展示名、排序覆盖（站点展示与站点控制台保持一致）。
- v1 不支持 WebSocket 类协议（OpenAI Realtime、Responses WebSocket、Gemini Live）。
- 不做跨协议转换（例如把 Anthropic Messages 转成 Chat）。需要转换时由上游 NewAPI 完成（§7.6）。

---

## 3. 目标架构

### 3.1 分层总览

```mermaid
flowchart TB
  subgraph Access[接入层：凭据与身份]
    A1[coda：SSO 自建账号 / OIDC]
    A2[siteA：合作站点协议<br/>伙伴 OAuth + pts_ 会话 + S2S 签名]
    A3[siteB：联邦登录 + 令牌桥<br/>目标为同一合作站点协议]
  end
  subgraph Facts[事实层：上游说了什么]
    F1[coda：channelCatalogs / billingGroups / modelPrices]
    F2[站点：实时权益 4 读<br/>+ 分组端点声明 /models/endpoints]
  end
  subgraph Policy[策略层：管理员要求什么]
    P1[(routeGroupPolicies)]
    P2[(routeGroupModelPolicies)]
    P3[(siteModelDeclarations)]
    P4[(upstreamSiteSettings)]
  end
  subgraph Compose["合成层：@coda/sso-data"]
    N[normalize → RouteEntryFact] --> AP[applyPolicies<br/>可见性 / 模型筛选 / 端点] --> O[SiteEntitlement]
  end
  subgraph Gateway[网关：协议适配器注册表]
    G1[鉴权头解析<br/>Bearer / x-api-key / x-goog-api-key]
    G2[端点校验<br/>条目 effectiveEndpoints]
    G3[派发<br/>coda 分组 sk- / 站点签名 + 会话]
  end
  Access --> Facts
  F1 --> N
  F2 --> N
  P1 --> AP
  P2 --> AP
  P3 --> N
  O --> SSOUI[SSO 账户页 / 工作台目录]
  O --> G2
  G1 --> G2 --> G3
  ADMIN[SSO 后台「上游与分组」] --> Policy
```

核心思想：事实和策略分开存，用一个纯函数合成；凭据和端点各自抽象成独立的一层，三租户只在接入层和派发出口有差异。

### 3.2 三租户在目标架构中的位置

| 维度 | coda | siteA（AITREEZ） | siteB（PeachCode） |
| --- | --- | --- | --- |
| 登录 | 不变 | 伙伴 OAuth（`scope=coda.models`），旧账密模式保留为开关 | 现状联邦登录；XPeach 实现契约后切换 |
| 上游凭据 | 不变 | `pts_` 会话（12 小时，轮换刷新）+ 网关 S2S 签名 | 收敛后的持久化 `coda:<group>` 令牌（§16 方案 A） |
| 权益读取 | 不变 | `/api/partner/coda/v1/models/*`（5 个只读接口） | 现状 4 接口 |
| 端点声明 | 来源渠道目录 + 策略 | 分组级 `/models/endpoints` + 模型级 `/api/pricing` + 策略 | 模型级 `/api/pricing` + 策略 |
| 分组选择 | 条目绑定 `billingGroups` | `X-Coda-Group` | 一组一个令牌 |
| 账单 | SSO 预扣结算 | 站点扣费，SSO 审计 | 同左 |

---

## 4. 登录阶段链路

### 4.1 siteA：伙伴授权登录（目标）

```mermaid
sequenceDiagram
  participant U as 用户浏览器
  participant S as Coda SSO
  participant A as AITREEZ
  U->>S: 打开 Coda 登录页，选择 AITREEZ（无需事先有 Coda 会话）
  S->>S: 生成 state + PKCE（S256）
  S-->>U: 302 /oauth/coda/authorize?response_type=code&client_id&redirect_uri&scope=coda.models&state&code_challenge
  U->>A: AITREEZ 自有登录（账密 / 2FA / Passkey / Turnstile）
  A-->>U: 授权确认页（客户端名 Coda，模型调用与扣费说明）
  U->>A: 同意
  A->>A: grant 合并 scope 并集；授权码记录本次 scope
  A-->>U: 302 {ssoOrigin}/api/sso/sites/federation/callback?code&state
  U->>S: 回调
  S->>A: S2S POST /api/partner/coda/v1/oauth/token { code, redirect_uri, code_verifier }
  A-->>S: { user:{id, username, display_name}, session: "pts_…", session_expires_at }
  S->>A: S2S + 会话 GET /models/self（校验状态）
  S->>S: 密封 pts_ 进站点会话；profile = { issuer: AITREEZ Origin, subject: String(user.id) }
  S-->>U: 签发 Coda 令牌（tenant=siteA）
```

要点：

- 身份锚点与旧密码登录相同：`subject = String(user.id)`（`newApi.ts:387–391`），所以老用户进入同一个 Coda 账号，项目与历史不受影响。
- 伙伴授权是 OAuth 2.0，不是 OIDC，没有 `id_token`。防重放靠 state + PKCE + 一次性授权码。
- Coda 永远不接触用户的 AITREEZ 密码。登录方式、2FA、风控全在 AITREEZ 侧。
- 会话期限：`refreshExpiresAt` 取 Coda 站点会话上限（7 天），由现有 `min(sessionTtl, refreshExpiresAt)` 计算。
- 音乐连接仍是独立的 `scope=coda.music` 会话，互不影响。

### 4.2 coda 租户

保持现状：SSO 自建账号或 OIDC 登录，签发 Coda 令牌。上游凭据是管理员渠道的分组 sk-，与用户登录无关。

### 4.3 siteB：PeachCode

现状（`packages/identity/src/federation.ts`）：XPeach SSO 授权（PKCE，scope 含 `peachcode:credentials`）→ 校验 `id_token` → 调 `/api/v1/peachcode/credentials` 拿系统访问令牌 → 密封进会话（最长 7 天）。

目标：XPeach 实现合作站点协议后，登录链路与 §4.1 完全相同，只是授权地址、scope 名与接口前缀取自站点配置。在此之前按 §16 收敛。

### 4.4 刷新、退出与撤销（siteA）

| 事件 | 链路 |
| --- | --- |
| 刷新 | SSO 或网关在凭据临期 30 秒内，经现有 `authenticateStoredSession`（加锁）调用 S2S + 会话 `POST /api/partner/coda/v1/sessions/refresh`。会话轮换，旧值立即失效，新值重新密封 |
| 退出 | S2S + 会话 `DELETE /api/partner/coda/v1/sessions/current`；`401 invalid_session` 视为已退出。不得调用 `DELETE /sessions`，那会踢掉音乐连接 |
| 撤销 | 用户在 AITREEZ「已授权应用」撤销 → 该客户端所有会话失效 → Coda 下一次请求收到 `401 invalid_session` → 删除 SSO 会话，要求重新登录 |
| 刷新响应丢失 | v1 按重新登录处理，与音乐连接一致 |

---

## 5. 调用阶段链路

### 5.1 总流程（以 siteA 为例）

```mermaid
sequenceDiagram
  participant C as 客户端 / 第三方工具
  participant G as Coda 网关
  participant D as PostgreSQL
  participant A as AITREEZ
  C->>G: POST /v1/messages（x-api-key 或 Bearer = Coda 令牌，model = 条目 ID）
  G->>G: 协议适配器：解析鉴权头、读取 model、判定端点类型 anthropic
  G->>D: 核验 sid、用户状态；读取密封的 pts_（临期则加锁刷新）
  par 实时权益（S2S 签名 + X-Partner-Session）
    G->>A: GET /models/self
    G->>A: GET /models/user-models
    G->>A: GET /models/groups
    G->>A: GET /models/pricing
  and 端点声明（进程内 60 秒缓存）
    G->>A: GET /models/endpoints
  end
  G->>D: 分组策略 + 分组模型策略（替换现有 hiddenGroups 查询，次数不变）
  G->>G: 合成函数 → 条目：upstreamModelId、group、effectiveEndpoints
  alt anthropic 不在 effectiveEndpoints
    G-->>C: 400 endpoint_not_supported（Anthropic 错误格式，不计费）
  else 允许
    G->>D: 用量审计 hold（站点不计费）
    G->>A: POST /v1/messages（同一份字节签名；X-Partner-Session；X-Coda-Group；Idempotency-Key = usageId）
    A->>A: TokenAuth → 会话 → coda.models → 分组选择（Dashboard Relay 同款）→ 渠道
    A-->>G: SSE 流（用户钱包或订阅扣费）
    G-->>C: SSE 流（按协议原样透传）
    G->>D: 结算审计（usage 按协议解析）
  end
```

### 5.2 网关发往站点的请求

```
POST {siteOrigin}{同路径，模型在路径里的协议改写为 upstreamModelId}
X-Coda-Client: <client_id>
X-Coda-Timestamp: <unix 秒>
X-Coda-Nonce: <随机>
X-Coda-Signature: v1=<hex(HMAC-SHA256(secret, StringToSign))>
X-Partner-Session: pts_…
X-Coda-Group: <URL 编码的分组名>
Idempotency-Key: <usageId>
X-Request-Id: <requestId>
Content-Type: <原样>
```

- 不发 `Authorization`、`x-api-key`、`x-goog-api-key`。站点侧 `X-Partner-Session` 优先于任何密钥头（上游站点 `middleware/auth.go` L625）。
- 签名覆盖实际发送的原始字节：JSON 先序列化成 `Buffer` 再签名并发送同一个 `Buffer`；multipart（图片编辑、语音识别）对已编码的整段字节签名。
- 凭据按前缀分流：`pts_` 走签名 + 会话；其他值（旧 Dashboard 令牌、siteB 的 sk-）走 Bearer。进行中的异步任务保留原 `queryCredentials`，不会中途切换。

### 5.3 AITREEZ 侧处理

```
TokenAuth
 ├─ 读到 X-Partner-Session → authenticatePartnerSession
 │    ├─ 路径预检：所有 scope 的放行并集
 │    ├─ S2S 验签、时间窗 ±300 秒、nonce 10 分钟一次性
 │    ├─ 会话解析 → 按会话 scope 复核路径
 │    └─ coda.models 且路径不在 /api/partner/ 下 → 打标 ContextKeyPartnerModelRelay
 ├─ 打标请求：清空 partner_purpose（关掉音乐专属严格逻辑）
 │    → setupUserRelayToken(c, userID, userCache, "CODA")
 │      （即 authenticateDashboardRelay 后半段：候选分组、X-Coda-Group、IP 限制、TokenId=0 合成令牌、auto 分组）
 └─ 后续 Distribute → Relay → 渠道，与 Coda 现在生产使用的 Dashboard Relay 完全相同
```

清空 `partner_purpose` 是关键：音乐专属逻辑全部以它为开关（`distributor.go:51/69`、`relay.go:782/1029`、`utils.go:40`、`music_moderation.go`、`task_sensitive.go`）。

### 5.4 coda 租户

不变：鉴权 → `getModelPrice` + 分组策略（同一查询）→ 合成得到条目 `effectiveEndpoints` → 写入预扣路由快照 → 派发到分组来源渠道（Bearer 分组 sk-）→ 按协议解析 usage 结算。新协议的计费解析见 §7.2。

### 5.5 siteB（现状保留）

实时权益 4 读 → 合成 → 解析或创建 `coda:<group>` 令牌（§16 收敛为持久映射）→ `Bearer sk-` 派发。端点校验与 siteA 走同一个合成函数，只是声明来源缺少分组级。

---

## 6. Coda 合作站点协议 v1

本节是站点需要实现的契约。AITREEZ 的实现方式是复用现有伙伴协议，新增 scope 与几个只读接口，同时把对外命名从 `tone` 切到 `coda`（§6.9）。下文所有路径、头、scope 均为切换后的名字。

### 6.1 角色与凭据

| 角色 | 持有 | 职责 |
| --- | --- | --- |
| 站点 | 授权服务器 + 资源服务器 | 签发会话；计费与渠道调度 |
| Coda SSO | `client_id` + `client_secret` | 发起授权、换取 / 刷新 / 退出会话、读取权益 |
| Coda 网关 | 同一组 `client_id` + `client_secret` | 签名调用模型接口、读取权益、必要时刷新 |
| 用户会话 | `pts_` 值（12 小时，轮换刷新） | 只在 Coda 服务端密封保存 |

### 6.2 授权范围

| scope | 状态 | 含义 |
| --- | --- | --- |
| `coda.basic` | 已有，改名（原 `tone.basic`） | 账号注册 / 登录类会话的默认范围 |
| `coda.admin` | 已有，改名（原 `tone.admin`） | 伙伴管理接口 |
| `coda.music` | 已有，改名（原 `tone.music`） | 音乐创作、作品历史、来源上传 |
| `coda.models` | 新增 | 读取用户可用分组、模型、价格、端点与余额；以用户身份调用全部模型接口；费用从用户站点余额或订阅扣除 |

命名约定：全部 scope 统一 `coda.` 前缀，后续扩展同样遵守（`coda.xxx`）。`tone.*` 不再被识别，按未知 scope 处理。

规则：

- `scope` 是空格分隔集合，授权请求必须是 `{coda.music, coda.models}` 的非空子集；未知值（包括旧的 `tone.*`）返回 `invalid_scope`。
- grant 按客户端保存 scope 并集，只增不减；是否需要再次确认，看「请求 scope 是否已全部被授权」。
- 授权码记录本次请求的 scope，换取的会话只拿本次 scope，所以音乐连接会话不会获得模型调用权。
- 站点总开关 `models_scope_enabled`（默认关闭）：关闭时新授权返回 `invalid_scope`，已有 `coda.models` 会话的模型调用返回 401。
- 客户端显示名统一为「Coda」：由于全部 scope 都是 `coda.*`，「按 scope 显示」即固定显示「Coda」。前端常量 `PARTNER_CLIENT_NAME` 改为 `Coda`，服务端 `ClientDisplayName` 默认值同步改为 `Coda`（授权确认页与「已授权应用」卡片都用它）。

### 6.3 签名（与现有协议逐字节一致）

```
StringToSign     = METHOD + "\n" + pathWithQuery + "\n" + timestamp + "\n" + nonce + "\n" + hex(sha256(body))
X-Coda-Signature = "v1=" + hex(HMAC-SHA256(client_secret, StringToSign))
时间窗 ±300 秒；nonce 10 分钟内一次性
```

`pathWithQuery` 必须与实际 `RequestURI` 完全一致（Gemini 的 `?alt=sse` 也在内）。以后对接 XPeach 时，可以给头名加中性别名 `X-Partner-*`。

### 6.4 接口清单

| 方法 | 路径 | 鉴权 | 用途 | AITREEZ 状态 |
| --- | --- | --- | --- | --- |
| GET | `/oauth/coda/authorize` | 浏览器 | 授权入口 | 已有，放宽 scope |
| POST | `/api/partner/coda/v1/oauth/token` | S2S | 授权码换会话 | 已有，会话 scope 取自授权码 |
| POST | `/api/partner/coda/v1/sessions/refresh` | S2S + 会话 | 轮换会话 | 已有 |
| DELETE | `/api/partner/coda/v1/sessions/current` | S2S + 会话 | 退出当前会话 | 已有 |
| GET | `/api/partner/coda/v1/models/self` | S2S + 会话 + `coda.models` | `{id, username, display_name, status, role, group, quota, used_quota}` | 新增小处理器（不复用 `GetSelf`，它会带出 `aff_code`、`setting`、`stripe_customer`） |
| GET | `/api/partner/coda/v1/models/user-models` | 同上 | 与 `/api/user/models` 相同 | 挂现有 `GetUserModels` |
| GET | `/api/partner/coda/v1/models/groups` | 同上 | 与 `/api/user/self/groups` 相同 | 挂现有 `GetUserGroups` |
| GET | `/api/partner/coda/v1/models/pricing` | 同上 | 与 `/api/pricing`（已登录视角）相同 | 挂现有 `GetPricing`，不改其输出 |
| GET | `/api/partner/coda/v1/models/endpoints` | 同上 | 分组 × 模型的端点类型（§7.4） | 新增 |
| * | `/v1/*`、`/v1beta/models/*`、`/music/v1/*` | S2S + 会话 + `coda.models` | 全部模型调用 | 放行 |

前四个只读接口的响应结构与原接口相同，所以 Coda `newApi.ts` 的解析代码不用改，只需要做路径映射。

### 6.5 分组选择

- `X-Coda-Group`（URL 编码）是 Coda 唯一发送的分组头。
- 候选分组 = 用户可用分组 ∩ `coda_usable_groups`（配置时）；钱包分组在前，订阅分组在后。
- 指定分组不在候选内返回 403；分组 IP 限制照常生效。
- 不指定时：一个候选直接用，多个候选走 `auto` 加跨组重试，与 Dashboard Relay 相同。音乐固定调用组不作用于 `coda.models`。

### 6.6 路径放行

| 类别 | 路径 |
| --- | --- |
| 放行 | `/v1/`、`/v1beta/models/`、`/music/v1/`、`/api/partner/coda/v1/models/`、`/api/partner/coda/v1/sessions/` |
| 显式拒绝 | `/v1/realtime`、任何 WebSocket 升级（含 `GET /v1/responses` 的 WebSocket 形态） |
| 不放行 | `/mj/*`、`/pg/*`、伙伴前缀以外的 `/api/*` |

### 6.7 错误语义

| 状态 | code | 含义 | Coda 处理 |
| --- | --- | --- | --- |
| 401 | `invalid_session` | 会话无效、过期、被撤销或 scope 不足 | 删除 SSO 会话，要求重新登录 |
| 401 | `invalid_signature` | 签名、时间窗或 nonce 不通过 | 返回 502，记录配置告警，不删会话 |
| 403 | 上游原格式 | 分组无权或 IP 不允许 | 按客户端协议格式原样提示 |
| 503 | `service_unavailable` | 伙伴功能关闭或存储不可用 | 返回 503 |
| 其他 | 上游原格式 | 模型调用本身的错误 | 与现状相同 |

### 6.8 计费与幂等

- 费用由站点从用户钱包或订阅扣除（TokenId=0），Coda 对站点租户只写不计费的用量审计（`billing.ts` 站点分支，已是现状）。
- `Idempotency-Key` 用 Coda 每次预扣唯一的 `usageId`，`X-Request-Id` 透传。
- `X-Partner-No-Charge` 只属于音乐严格路径，`coda.models` 不输出。

---

### 6.9 命名切换：tone → coda

伙伴协议对外命名一次性切换为 `coda`。旧服务已下线，不保留任何旧名兼容：旧路径直接 404，旧签名头视为缺失签名返回 401，旧 scope 返回 `invalid_scope`。

对外契约（全部改名）：

| 类别 | 原名 | 新名 |
| --- | --- | --- |
| scope | `tone.basic` / `tone.music` / `tone.admin` | `coda.basic` / `coda.music` / `coda.admin`；新增 `coda.models` |
| 伙伴 API 前缀 | `/api/partner/tone/v1/*` | `/api/partner/coda/v1/*`（含 `/models/*`、`/sessions/*`、`/tasks`、`/works`、`/source-uploads`、`/catalog`、`/admin/*` 等全部子路径） |
| OAuth 后端前缀 | `/api/partner/tone/oauth/*` | `/api/partner/coda/oauth/*`（如 `/decision`） |
| 浏览器授权页 | `/oauth/tone/authorize`、`/oauth/tone/consent` | `/oauth/coda/authorize`、`/oauth/coda/consent` |
| 签名头 | `X-Tone-Client` / `X-Tone-Timestamp` / `X-Tone-Nonce` / `X-Tone-Signature` | `X-Coda-Client` / `X-Coda-Timestamp` / `X-Coda-Nonce` / `X-Coda-Signature` |
| 客户端显示名 | 全音创作助手 | Coda |

签名算法与 StringToSign 不变（`METHOD\npathWithQuery\nts\nnonce\nhex(sha256(body))`，不含头名）；路径改名后 `pathWithQuery` 自然变为新路径。

AITREEZ 涉及位置：

- 常量与路由：`service/partner/s2s.go`（4 个头常量）、`router/partner-router.go`（3 个路由组前缀）、`controller/partner_oauth.go`（scope 常量、`PartnerOAuthConsentPath`）、`controller/partner_session.go`（`partnerDefaultScope`、`partnerAdminScope` 及硬编码的 `"tone.admin"`）。
- 中间件路径前缀：`middleware/partner_key.go`、`partner_upload.go`、`partner_noframe.go`、`log_query.go`、`partner_s2s.go`。
- 前端：`web/src/routes/oauth/tone/consent.tsx` 移到 `routes/oauth/coda/consent.tsx` 并重新生成 `routeTree.gen.ts`；`partner-consent/api.ts`、`shared/partner/grant-api.ts` 的请求路径；`shared/partner/scopes.ts` 的 scope 键与 `PARTNER_CLIENT_NAME`。
- 测试与文档：`router/partner_*_test.go`、`middleware/partner_*_test.go` 等用例中的路径、头与 scope；`docs/partner-tone.md`、`docs/partner-source-uploads.md`、`docs/partner-source-uploads.openapi.json`、`docs/authentication.md`。

Coda 涉及位置：

- `apps/sso/server/src/utils/sso/musicPartner.ts`：`accountPrefix`、签名头、授权地址、`scope: "coda.music"`。
- `apps/lite/server/src/utils/music/sourceUploads.ts`、`bilibiliSources.ts`：伙伴路径。
- 新增的 `partnerSignature.ts`（C1）与网关签名（G2）直接使用新头名。
- `docs/newApiIntegration.md`、`docs/cloudSso.md` 中的路径引用。

不改名（内部标识，改名需要数据迁移或会使已有数据失效，且不对外暴露）：

| 标识 | 位置 | 原因 |
| --- | --- | --- |
| 令牌用途 `tone`、影子令牌前缀 `toneshadow`、专用 key 前缀 `tone_` | `model/partner_key.go`、`service/partner/secrets.go` | 已写入令牌表，改名需迁移存量令牌 |
| 密钥加密 AAD `<合作方密钥前缀>` | `service/partner/keys.go` | 改了会导致已加密的 key 无法解密 |
| 对象存储前缀 `<合作方存储前缀>` | `service/partner_upload.go` | 已有上传对象的存储路径 |
| 注册来源 `tone`、Turnstile action `tone_oauth_consent` | `controller/partner_tone.go`、`partner_oauth.go` | 已写入 grant 记录 / 与验证码配置绑定 |
| 环境变量 `<合作方密钥变量>(_PREVIOUS)` | `service/partner/secrets.go` | 部署配置；可在后续运维窗口单独改 |
| Go 文件名、设置名 `partner_tone_setting` | 源码与 options 表 | 不影响对外契约 |
| `X-ToneAgent-Group` | Dashboard Relay | Coda 已不再发送；`m043StandardSiteGroupHeader` 固化仅使用 `X-Coda-Group` |

存量数据：

- `partner_sessions.scope`、`partner_grants.scope` 一次性改写（授权码现无 scope 列且 60 秒过期，不需处理）：把 `tone.` 前缀替换为 `coda.`（三库通用的 `REPLACE(scope, 'tone.', 'coda.')`），作为一次性迁移随阶段 1 上线，保证现有音乐连接不需要重新授权。
- 如果选择不迁移，则上线后所有旧会话的 scope 校验失败，用户需重新连接一次；两种方式都不需要代码兼容层。

---

## 7. 端点与协议全支持

### 7.1 端点类型词表与网关入口

词表沿用 NewAPI 的 `EndpointType` 字符串（`relaykit/types/endpoint_type.go`），站点声明可以原样使用，不用翻译。NewAPI 没有的类型由 Coda 扩展（标「扩展」）。

| 端点类型 | 族 | 网关入口 | 客户端鉴权头 | 流式 | coda 计费 | 网关现状 |
| --- | --- | --- | --- | --- | --- | --- |
| `openai` | 文本 | `POST /v1/chat/completions` | Bearer | SSE | tokens / perCall | 已有 |
| `openai-response` | 文本 | `POST /v1/responses` | Bearer | SSE | tokens / perCall | 已有 |
| `openai-response-compact` | 文本 | `POST /v1/responses/compact` | Bearer | 否 | tokens | 新增 |
| `openai-completion`（扩展） | 文本 | `POST /v1/completions` | Bearer | SSE | tokens | 新增 |
| `anthropic` | 文本 | `POST /v1/messages`；`POST /v1/messages/count_tokens` | `x-api-key` 或 Bearer | SSE | tokens（含缓存读写） | 新增 |
| `gemini` | 文本 / 图片 | `POST /v1beta/models/{model}:generateContent`、`:streamGenerateContent?alt=sse`、`:countTokens` | `x-goog-api-key`、`?key=` 或 Bearer | SSE | tokens | 新增 |
| `embeddings` | 向量 | `POST /v1/embeddings` | Bearer | 否 | tokens | 已有 |
| `gemini-embedding`（扩展） | 向量 | `POST /v1beta/models/{model}:embedContent`、`:batchEmbedContents` | 同 gemini | 否 | tokens | 新增 |
| `jina-rerank` | 重排 | `POST /v1/rerank` | Bearer | 否 | tokens / perCall | 新增 |
| `image-generation` | 图片 | `POST /v1/images/generations` | Bearer | 否 | perCall | 已有 |
| `image-edit`（扩展） | 图片 | `POST /v1/images/edits`（multipart） | Bearer | 否 | perCall | 已有 |
| `audio-speech`（扩展） | 语音合成 | `POST /v1/audio/speech`；`/v1/tts/create`、`/v1/tts/getAudioStatus` | Bearer | 二进制 | perCall | 已有 |
| `audio-transcription`（扩展） | 语音识别 | `POST /v1/audio/transcriptions`（multipart） | Bearer | 可选 SSE | tokens / perSecond / perCall | 新增 |
| `audio-translation`（扩展） | 语音识别 | `POST /v1/audio/translations`（multipart） | Bearer | 否 | 同上 | 新增 |
| `audio-generation`（扩展） | 音频生成 | `/v1/audio/generations`（任务） | Bearer | 任务 | perCall | 已有 |
| `openai-video` | 视频 | `/v1/videos`（任务） | Bearer | 任务 | perSecond / perCall | 已有 |
| `video-generation`（扩展） | 视频 | `/v1/video/generations`（任务） | Bearer | 任务 | perSecond / perCall | 已有 |
| `music`（扩展） | 音乐 | `/v1/music/tasks` → 上游 `/music/v1/tasks` | Bearer | 任务 | perCall | 已有 |
| `moderation`（扩展） | 审核 | `POST /v1/moderations` | Bearer | 否 | 免费或 perCall | 新增 |

模型列表：`GET /v1/models` 默认 OpenAI 格式；带 `anthropic-version` 头时返回 Anthropic 格式；`GET /v1beta/models` 返回 Gemini 格式。与 NewAPI `router/relay-router.go` 的分流规则一致。

不支持（v1）：OpenAI Realtime、Responses WebSocket、Gemini Live（均为 WebSocket）；Files、Batch、Fine-tuning、Assistants（有状态资源，与逐请求计费模型不符）；NewAPI 私有的 `openai-alpha-search`。

### 7.2 网关协议适配器

在 `apps/gateway/src/utils/gateway/protocols/` 新建注册表，每个端点类型一个适配器：

```ts
interface EndpointAdapter {
  type: EndpointType;
  family: EndpointFamily;                 // text / embedding / rerank / image / speech / stt / video / music / moderation
  routes: { method: "POST" | "GET"; path: string }[];
  credentials: ("bearer" | "x-api-key" | "x-goog-api-key" | "query-key")[];
  readModel(req): string;                 // body.model，或 Gemini 路径里的模型段
  upstreamPath(req, upstreamModelId): string;
  body: { schema; forwardKeys; maxTokensField?; isStream(req): boolean };
  billing: { modes; estimate(body): number; usageFromJson(body); usageFromSse(event) };
  errorFormat: "openai" | "anthropic" | "gemini";
}
```

最小改动原则：

- 现有 `text.ts`、`embeddings.ts`、`image.ts`、`audio.ts`、`asyncMedia.ts`、`music.ts` 的处理器不重写，只登记为适配器（声明 `type`、`family`）。端点校验由硬编码的 `assertDeclaredProtocolSupport` 改为读取注册表。
- 新适配器复用同一套 `holdForRequest`、`dispatchUpstream`、`settleRequest`、`settleSyncUnknown`，只实现自己的请求体白名单、usage 解析和错误格式。

新增适配器的计费要点（coda 租户；站点租户只写审计）：

| 适配器 | 最大输出字段 | usage 来源 |
| --- | --- | --- |
| Anthropic Messages | `max_tokens`（必填） | `message_start.message.usage` + `message_delta.usage`：`input_tokens`、`output_tokens`、`cache_read_input_tokens`、`cache_creation_input_tokens` |
| Gemini | `generationConfig.maxOutputTokens` | `usageMetadata`：`promptTokenCount`、`candidatesTokenCount`、`thoughtsTokenCount`、`cachedContentTokenCount` |
| Responses compact | 无 | 与 Responses 相同 |
| Completions | `max_tokens` | 与 Chat 相同 |
| 语音识别 | 无 | `usage`（tokens 或 seconds）；缺失时按 perCall |
| 重排 | 无 | `usage.total_tokens`（缺失按 perCall） |
| `count_tokens` / `countTokens` | 无 | 不计费、不预扣；仍做鉴权与权益校验。上游不支持时（上游站点 的 `/v1/messages/count_tokens` 目前未开）由网关用现有 `estimatePromptTokens` 本地估算，并在响应头标注为估算 |

Gemini 流式 v1 只支持 `alt=sse`；没有 `alt=sse` 的 JSON 数组流返回 400。主流 SDK（google-genai、Gemini CLI）默认使用 `alt=sse`。

### 7.3 鉴权头与错误格式

- 网关鉴权按适配器声明读取：`Authorization: Bearer`、`x-api-key`（Anthropic）、`x-goog-api-key` 或 `?key=`（Gemini）。值都是 Coda 令牌，校验逻辑不变。`?key=` 在进入日志前脱敏。
- 错误按客户端协议返回：OpenAI `{error:{message,type,code}}`；Anthropic `{type:"error", error:{type,message}}`；Gemini `{error:{code,message,status}}`。`endpoint_not_supported` 与 `no_charge` 语义在三种格式里都保留（Anthropic 与 Gemini 放在扩展字段和 `x-coda-no-charge` 响应头）。
- 发往上游：coda 租户统一用 `Bearer 分组 sk-`（NewAPI 在没有 `x-goog-api-key` 时读 `Authorization`，Messages 同理）；站点租户按 §5.2。

### 7.4 端点能力的事实来源

NewAPI 现有接口里，能拿到端点类型的有：

| 接口 | 字段 | 粒度 | 结论 |
| --- | --- | --- | --- |
| `/api/pricing` | `data[].supported_endpoint_types` | 模型级，所有渠道并集（`model/pricing.go` L243–256） | 作为模型级声明，Coda 已在读，但只解析了两种文本协议 |
| `/api/pricing` | 顶层 `supported_endpoint`（类型 → `{path, method}`） | 全局，含模型元数据里的自定义端点 | 作为路径映射参考；Coda 网关入口固定，仅用于识别站点自定义端点 |
| `/v1/models`（令牌鉴权） | `data[].supported_endpoint_types` | 模型列表按令牌分组过滤，但端点类型仍是同一个全局值（`controller/model.go:179`） | 不能解决分组差异 |
| `/api/user/models` | 模型名数组 | 用户 × 分组 | 无端点信息 |
| `/api/models`、`/api/models/*` | 渠道类型 → 模型；模型元数据 `endpoints` | 管理员视角 | 不可用于用户 |

结论：NewAPI 没有按分组返回端点类型的接口。不扩展 `/api/pricing`，采用三层来源：

1. 模型级：继续读 `/api/pricing` 的 `supported_endpoint_types`，`parseSupportedProtocols` 扩展为解析完整词表（新增 `parseSupportedEndpoints`），写入条目 `declaredEndpoints`。
2. 分组级：合作站点协议新增 `GET /api/partner/coda/v1/models/endpoints`，只返回当前用户可用分组（再与 `coda_usable_groups` 求交）：

```json
{
  "success": true,
  "data": {
    "groups": {
      "default": { "gpt-5.1": ["openai", "openai-response"], "claude-sonnet-4.5": ["anthropic", "openai"] },
      "codex":   { "gpt-5.1": ["openai-response", "openai-response-compact"] }
    }
  }
}
```

   AITREEZ 实现：在 `updatePricing` 遍历 abilities 的同一个循环里，按 `ability.Group` 多建一张 `group → model → []EndpointType`（复用 `getPricingEndpointTypesForAbility`），模型元数据自定义端点按现有规则追加。`/api/pricing` 的输出不变。
3. 策略：SSO 分组策略按 §8.2 修正，覆盖上面两层都不准或缺失的情况（例如 PeachCode，或 NewAPI 低报了会做格式转换的端点）。

缓存：端点声明只决定「用哪个端点调」，不是授权，网关按「站点 + 站点用户」在进程内缓存 60 秒。授权相关的 4 个读取仍逐请求实时。接口返回 404 时（站点未实现）静默回退到模型级。

### 7.5 端点校验规则

对请求端点 `E`（族 `F`）与条目的 `effectiveEndpoints`（记为 `S`）：

```
S ∩ F 非空：E ∈ S 放行；否则 400 endpoint_not_supported，no_charge
S ∩ F 为空：该族没有任何声明 → 按模型 mediaType 判断：与 F 相符放行，不符返回 400
```

这与现在 `assertDeclaredProtocolSupport`「没有声明就放行」的语义一致，只是从两种文本协议扩展到全部族。`count_tokens` 跟随所属生成端点判断。

### 7.6 客户端影响

- 条目 metadata 新增 `supportedEndpoints?: EndpointType[]` 与 `preferredEndpoint?`。原有 `supportedProtocols` / `preferredProtocol` 从中派生（`openai` → `openai-completions`，`openai-response` → `openai-responses`），桌面端、`serverKit/ai`、Web 工作台不用改，「仅 Responses」分组第一次就走 `/v1/responses`。
- 第三方工具直连：Claude Code 配 `ANTHROPIC_BASE_URL` 指向网关；Codex 走 Responses；Gemini CLI 配 `GOOGLE_GEMINI_BASE_URL`。条目 ID 带 `@分组` 时，Gemini 路径里需要 URL 编码（`%40`）。
- 跨协议转换不在网关做。某些上游 NewAPI 能把 Messages 转成 OpenAI 渠道请求，但不会在 `supported_endpoint_types` 里声明；这种情况由管理员用策略 `override` 补上声明。

---

## 8. 分组统一管理

### 8.1 归一后的条目事实

```ts
// packages/ssoData/src/routeEntries.ts（新增）
interface RouteEntryFact {
  tenant: "coda" | "siteA" | "siteB";
  entryId: string;                       // 对外条目 ID，格式沿用现状，视为不透明字符串
  upstreamModelId: string;
  groupKey: string;                      // coda：billingGroups.id；站点：上游分组名
  groupLabel: string;
  isPrimary: boolean;
  ratio?: number;
  mediaType: "text" | "image" | "video" | "audio" | "music" | "embedding";
  declaredEndpoints?: EndpointType[];    // §7.4：分组级优先，其次模型级
  modelSpec: ModelSpec;
  pricing: SiteModelPricing;
  categoryOrder?: number;                // 来自上游，不可覆盖
}
```

### 8.2 合成规则

对每个条目按顺序计算，任何一步判定「不列出」即终止，并记录原因供后台预览：

1. **站点上限**：站点配置了 `coda_usable_groups` 时，不在其中的分组不列出（站点决定，SSO 不能放开）。
2. **分组可见性**：`groupPolicy.hidden = true` → 不列出。
3. **分组模型筛选**：`allow` 且不在列表 → 不列出；`deny` 且在列表 → 不列出。
4. **分组 × 模型覆盖**：`groupModelPolicy.hidden = true` → 不列出。
5. **端点**：

```
base      = declaredEndpoints ?? 按 mediaType 推导的默认集合
group     = groupPolicy.endpointMode:
              inherit  → base
              restrict → base ∩ groupPolicy.endpoints
              override → groupPolicy.endpoints          （管理员声明替换上游声明）
effective = groupModelPolicy.endpoints 存在 ? （同上三种模式再算一次） : group
effective 与条目 mediaType 对应的族无交集 → 不列出，原因「端点约束无交集」
```

6. **首选端点**（仅文本族）：`groupModelPolicy.preferred ?? groupPolicy.preferred ?? modelPrices.preferredProtocol（仅 coda）`，不在 `effective` 内则丢弃。

端点允许 `override`（放宽声明），而分组与模型只能收窄，原因是端点声明只决定「用哪个端点调」，不是授权。真正的授权与扣费仍由上游决定，声明错了只会被上游拒绝。

### 8.3 `coda_usable_groups` 与 SSO 策略叠加

- 保留在站点后台，作为站点侧上限：AITREEZ 的分组选择（§6.5）、`/models/endpoints` 与目录都按它过滤。
- SSO 策略在其之下收窄。两者叠加，不互相替代。
- 修复字段漂移（P9）：Coda 先读 `/api/pricing` 的 `coda_usable_groups`，缺失时回退读 `/api/user/self/groups` 的同名字段，读取逻辑不变。AITREEZ 一次性去掉旧名 `toneagent_usable_groups`，只保留 `coda_usable_groups`：`/api/pricing` 与 `/api/user/self/groups` 的响应字段、后台设置键 `group_ratio_setting.coda_usable_groups` 与后台界面同时改名；存量设置由启动迁移 `MigrateCodaUsableGroupsOption` 把旧键改写为新键（新键已存在时以新键为准并删除旧键），不保留旧名兼容。

### 8.4 coda 租户端点来源修正

| 现状 | 修正 |
| --- | --- |
| 全局定价来源（`pricingSyncState.sourceChannelId`）的 `supportedProtocols`，复制给该模型所有分组条目 | 优先取条目所属分组来源渠道的目录（`channelCatalogs.catalog.modelMetadata[model]`，同样解析完整词表），缺失时回落到定价来源；同一渠道不同上游分组之间的差异由策略层表达 |

### 8.5 网关职责

- 站点租户：每次请求原本要查一次 `siteGroups.hidden`，改为查策略表，查询次数不变。
- coda 租户：端点校验从「按模型」改为「按条目」。`effectiveEndpoints` 与 `policyRevision` 写进 `PriceRoutingSnapshot`，派发前与当前策略比对：未派发的请求在策略变化后拒绝并释放预扣，已派发的继续执行（与 `bindingRevision` 相同）。
- telemetry 增加 `groupKey`、`policyRevision`、`endpointType`。
- 协议探测缓存的键是 `scopeKey + 条目 ID`，同模型不同分组天然隔离，不用改。

---

## 9. 数据模型

迁移编号接在 `m039` 之后，camelCase 与双引号风格。端点词表在 SQL 中以 `CHECK (... <@ ARRAY[...])` 约束，TS 侧在 `packages/identity/src/types.ts` 定义同一份常量。

### 9.1 分组策略（三租户共用）

```sql
-- m040RouteGroupPolicies.sql
CREATE TABLE IF NOT EXISTS "routeGroupPolicies" (
  "tenant" TEXT NOT NULL CHECK ("tenant" IN ('coda', 'siteA', 'siteB')),
  "groupKey" TEXT NOT NULL CHECK (length("groupKey") BETWEEN 1 AND 256),
  "billingGroupId" UUID REFERENCES "billingGroups"("id") ON DELETE CASCADE,
  "hidden" BOOLEAN NOT NULL DEFAULT false,
  "endpointMode" TEXT NOT NULL DEFAULT 'inherit' CHECK ("endpointMode" IN ('inherit', 'restrict', 'override')),
  "endpoints" TEXT[] NOT NULL DEFAULT '{}' CHECK ("endpoints" <@ ARRAY[
    'openai', 'openai-response', 'openai-response-compact', 'openai-completion', 'anthropic', 'gemini',
    'embeddings', 'gemini-embedding', 'jina-rerank', 'image-generation', 'image-edit',
    'audio-speech', 'audio-transcription', 'audio-translation', 'audio-generation',
    'openai-video', 'video-generation', 'music', 'moderation'
  ]::text[]),
  "preferredEndpoint" TEXT CHECK ("preferredEndpoint" IN ('openai', 'openai-response', 'openai-completion', 'anthropic', 'gemini')),
  "modelFilterMode" TEXT NOT NULL DEFAULT 'all' CHECK ("modelFilterMode" IN ('all', 'allow', 'deny')),
  "modelFilter" TEXT[] NOT NULL DEFAULT '{}',
  "note" TEXT CHECK ("note" IS NULL OR length("note") <= 512),
  "revision" BIGINT NOT NULL DEFAULT 1,
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY ("tenant", "groupKey"),
  CHECK (("tenant" = 'coda') = ("billingGroupId" IS NOT NULL)),
  CHECK ("tenant" <> 'coda' OR "groupKey" = "billingGroupId"::text),
  CHECK ("endpointMode" = 'inherit' OR cardinality("endpoints") > 0)
);

INSERT INTO "routeGroupPolicies" ("tenant", "groupKey", "hidden")
SELECT "tenant", "groupId", true FROM "siteGroups" WHERE "hidden" = true
ON CONFLICT DO NOTHING;

GRANT SELECT ON "routeGroupPolicies" TO "codaGateway";
```

`siteGroups` 保留为「观察到的分组目录」，`hidden` 列双写一个版本后停用。升级顺序沿用 `docs/cloudSso.md`：先停旧网关，SSO 完成迁移后再起同版本网关。

### 9.2 分组 × 模型覆盖

```sql
CREATE TABLE IF NOT EXISTS "routeGroupModelPolicies" (
  "tenant" TEXT NOT NULL,
  "groupKey" TEXT NOT NULL,
  "modelId" TEXT NOT NULL CHECK (length("modelId") BETWEEN 1 AND 256), -- 真实模型 ID，不是条目 ID
  "hidden" BOOLEAN NOT NULL DEFAULT false,
  "endpointMode" TEXT NOT NULL DEFAULT 'inherit' CHECK ("endpointMode" IN ('inherit', 'restrict', 'override')),
  "endpoints" TEXT[] NOT NULL DEFAULT '{}',   -- 同 9.1 词表约束
  "preferredEndpoint" TEXT,
  "revision" BIGINT NOT NULL DEFAULT 1,
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY ("tenant", "groupKey", "modelId"),
  FOREIGN KEY ("tenant", "groupKey") REFERENCES "routeGroupPolicies"("tenant", "groupKey") ON DELETE CASCADE
);
GRANT SELECT ON "routeGroupModelPolicies" TO "codaGateway";
```

### 9.3 站点分组模型观察目录

```sql
CREATE TABLE IF NOT EXISTS "siteGroupModels" (
  "tenant" TEXT NOT NULL CHECK ("tenant" IN ('siteA', 'siteB')),
  "groupId" TEXT NOT NULL,
  "modelId" TEXT NOT NULL,
  "declaredEndpoints" TEXT[] NOT NULL DEFAULT '{}',
  "lastSeenAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY ("tenant", "groupId", "modelId")
);
GRANT SELECT ("tenant", "groupId", "modelId", "declaredEndpoints", "lastSeenAt"),
      INSERT ("tenant", "groupId", "modelId", "declaredEndpoints", "lastSeenAt"),
      UPDATE ("declaredEndpoints", "lastSeenAt") ON "siteGroupModels" TO "codaGateway";
```

写入方式与 `siteGroups.record` 相同：从实时权益与 `/models/endpoints` 汇总，同进程每小时最多刷新一次，后台写入，失败只记日志。只存分组、模型与端点，不存用户信息。

站点上限观察记录（`m044SiteUsableGroups`）：

```sql
CREATE TABLE IF NOT EXISTS "siteUsableGroups" (
  "tenant" TEXT PRIMARY KEY CHECK ("tenant" IN ('siteA', 'siteB')),
  "codaUsableGroups" TEXT[] CHECK ("codaUsableGroups" IS NULL OR cardinality("codaUsableGroups") <= 1024),
  "observedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);
GRANT SELECT ("tenant", "codaUsableGroups", "observedAt"),
      INSERT ("tenant", "codaUsableGroups", "observedAt"),
      UPDATE ("codaUsableGroups", "observedAt") ON "siteUsableGroups" TO "codaGateway";
```

`@coda/identity` 的站点提供方在实时权益里带出登录态读到的 `coda_usable_groups`（`/api/pricing` 优先，缺失回退 `/api/user/self/groups`；NULL 表示站点未配置上限，本次未读到定价则不带），`@coda/sso-data` 的 `siteEntitlementView` 先剥离该字段再合成对外权益，由 `siteGroups.record` 按租户写入：内容变化立即写，否则同进程每小时最多刷新一次，超过 1024 个分组不写。站点上限是站点全局配置，不随用户变化；记录只供后台展示（§10.1），不作授权或计费输入。

### 9.4 站点模型能力声明

```sql
CREATE TABLE IF NOT EXISTS "siteModelDeclarations" (
  "tenant" TEXT NOT NULL CHECK ("tenant" IN ('siteA', 'siteB')),
  "modelId" TEXT NOT NULL,
  "spec" JSONB NOT NULL,      -- 与 coda「能力规格（JSON）」同一套 schema
  "enabled" BOOLEAN NOT NULL DEFAULT true,
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY ("tenant", "modelId")
);
GRANT SELECT ON "siteModelDeclarations" TO "codaGateway";
```

`CODA_SITE_*_MODELS` 降级为首次启动种子。它非空时同时是白名单（`shapeSiteEntitlement` 会过滤未声明模型），迁移时显式保留为站点级「仅列出已声明模型」开关。

### 9.5 站点运行参数

```sql
CREATE TABLE IF NOT EXISTS "upstreamSiteSettings" (
  "tenant" TEXT PRIMARY KEY CHECK ("tenant" IN ('siteA', 'siteB')),
  "groupHeaders" TEXT[] NOT NULL DEFAULT ARRAY['X-Coda-Group'],
  "declaredModelsOnly" BOOLEAN NOT NULL DEFAULT false,
  "revision" BIGINT NOT NULL DEFAULT 1,
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);
GRANT SELECT ON "upstreamSiteSettings" TO "codaGateway";
```

`groupHeaders` 由 `m043StandardSiteGroupHeader` 约束为固定 `['X-Coda-Group']`，不再提供旧头选择。站点 Origin、登录模式、伙伴客户端、OIDC 仍在环境变量。

---

## 10. 后台信息架构

### 10.1 导航

- **上游与分组**（新）：顶部切换 `Coda 渠道` / `AITREEZ` / `PeachCode`
  - Coda 渠道：沿用「渠道」「分组」两张表，分组表增加「端点」「首选」两列与策略抽屉
  - 站点：一张分组表，列为：分组、倍率（只读）、站点上限（是否在 `coda_usable_groups` 内，只读）、可见、端点、首选、模型数、最近出现、策略版本
  - 站点上限优先取站点匿名公开 `/api/pricing`（进程内缓存 30 秒）。站点把定价页设为需要登录（如 siteB 返回 401）等读取失败时，改用 §9.3 的 `siteUsableGroups` 观察记录：在记录的 `coda_usable_groups` 内标「允许」，不在其内标「站点未开放」，记录为 NULL（站点未配置上限）标「未限制」，并注明「来自用户实时权益，观察于 `observedAt`」；从未观察到时仍为「未知」。倍率列没有回退来源，显示「-」。不用 `siteGroups` 推断上限：它记的是权益里出现过的分组，可能含上限之外的分组（例如模型的上限内分组都是订阅分组时，主分组会回退到上限外分组），生产 siteB 也确有 6 个这样的分组。回退只用于后台展示，不作授权或计费输入
- **模型价格**：保持，仅服务 coda
- **模型能力**：新增站点 Tab，编辑 `siteModelDeclarations`

### 10.2 分组策略抽屉

| 区块 | 内容 |
| --- | --- |
| 基本 | 可见 |
| 端点 | 模式（继承 / 收窄 / 覆盖）；按族分组勾选端点类型（文本、向量、重排、图片、语音、视频、音乐、审核）；文本族首选端点；每项旁显示上游声明原值与来源（分组级 / 模型级 / 无） |
| 模型 | 分组下的模型列表（coda 来自 `modelBillingGroups`，站点来自 `siteGroupModels`），筛选模式，每行可展开做分组 × 模型覆盖 |
| 预览 | 保存前计算差异：「将不再列出 N 个条目」「M 个条目端点变化」，列出被剔除条目及原因 |

写操作复用 `lockAdminWrite`、TOTP 与 `adminAudit`。

### 10.3 端点建议（可选）

网关遇到 `endpoint_not_supported` 或「无可用渠道」类拒绝时，按 `(tenant, groupKey, modelId, endpointType)` 计数。后台提示：「近 24 小时该分组 Chat 请求被拒 N 次，Responses 正常，建议设为仅 Responses」。只提示，不自动改策略。

---

## 11. 改动清单

### 11.1 AITREEZ（上游合作站点）

| # | 文件 | 改动 | 估算 |
| --- | --- | --- | --- |
| T1 | `setting/operation_setting/partner_tone_setting.go` | `ModelsScopeEnabled`（`models_scope_enabled`，默认关闭） | 3 |
| T2 | `controller/partner_oauth.go` | `normalizePartnerScope` 替换常量校验；Info / Decide 用请求 scope；grant 合并；授权码写 scope；换会话传授权码 scope（旧授权码为空时回退 grant） | 40–60 |
| T3 | `model/partner_store.go` | `PartnerOAuthCode.Scope varchar(64)`；`HasPartnerGrantScope` 改「覆盖」语义；`SavePartnerGrantTx` 合并 | 25–35 |
| T4 | `controller/partner_tone.go` / `partner_session.go` | `partnerRespondLoginGuarded` 增加 scope 参数；`RequirePartnerScope`；`PartnerModelsSelf`；`partnerScopeHas` 下沉到 `service/partner` | 30–40 |
| T5 | `middleware/partner_key.go` | 两段式路径校验；放行前缀含 `/v1beta/models/`；拒绝 realtime 与 WebSocket；打标 `ContextKeyPartnerModelRelay` | 35–50 |
| T6 | `middleware/auth.go` | 抽出 `setupUserRelayToken`；读取 `X-Coda-Group`；伙伴会话打标请求清空 `partner_purpose` 后走公共函数（令牌名 `CODA`） | 50–70（大部分为移动） |
| T7 | `router/partner-router.go` | `/models` 路由组（5 个 GET） | 12 |
| T8 | `controller/group.go`、`controller/pricing.go`、`setting/ratio_setting`、`model/coda_option_migration.go`、后台分组设置页 | 去掉 `toneagent_usable_groups`，响应字段与设置键统一为 `coda_usable_groups`；旧设置键启动时迁移 | 30–40 |
| T9 | `model/pricing.go` + `controller/partner_models.go` | `updatePricing` 同循环建分组端点表；`GetGroupModelEndpointTypes`；`PartnerModelsEndpoints`（按用户可用分组与 `coda_usable_groups` 过滤） | 50–70 |
| T10 | `web/src/shared/partner/scopes.ts` + i18n | `coda.models` 授权文案；scope 键改 `coda.*`；`PARTNER_CLIENT_NAME` 改为 `Coda` | 15–25 |
| T11 | `docs/partner-tone.md` 等 4 份文档 | `coda.models` 一节；全文路径、头、scope 改名（与工作树未提交改动合并） | 文档 |
| T12 | Go 单测 | 见 §14.2 | 测试 |
| T13 | §6.9 所列文件 | 命名切换：头常量、路由前缀、scope 常量、中间件前缀、前端路由与请求路径、`ClientDisplayName` 默认值；存量 scope 一次性改写迁移；同步更新现有测试 | 40–60（以替换为主） |

### 11.2 Coda：身份与 SSO

| # | 文件 | 改动 | 估算 |
| --- | --- | --- | --- |
| C1 | `packages/identity/src/partnerSignature.ts`（新） | `createPartnerSigner({clientId, secret})` → `headers(method, pathWithQuery, bytes)`；`isPartnerSession`（`pts_` 前缀） | 40 |
| C2 | `packages/identity/src/newApi.ts` | `send()` 遇到伙伴会话时走伙伴通道：4 个权益路径映射到 `/models/*` + 签名头，不发 `Authorization` / Cookie；令牌管理类路径拒绝；伙伴模式多读 `/models/endpoints`（404 静默） | 60–80 |
| C3 | `packages/identity/src/newApi.ts`、`types.ts` | `EndpointType` 词表常量；`parseSupportedEndpoints`；条目 `supportedEndpoints` / `preferredEndpoint`，派生旧字段 | 40–60 |
| C4 | `packages/identity/src/partnerSite.ts`（新） | `createPartnerSiteProvider`：授权地址、换码、`profile`、`refresh`、`logout`；结构对照 `federation.ts` | 120–150 |
| C5 | `packages/ssoData/src/sites.ts` | `CODA_SITE_A_LOGIN_MODE`（`password` 或 `partner`）、`CODA_SITE_A_PARTNER_CLIENT_ID/SECRET`（回退 `MUSIC_` 变量）；与 OIDC 互斥；站点条目暴露签名器 | 30–40 |
| C6 | 文档 | `cloudSso.md`、`newApiIntegration.md`、`versionCheckpoints.md`；网关持伙伴密钥的约定同步 `AGENTS.md` | 文档 |
| C7 | `apps/sso/server/src/utils/sso/musicPartner.ts`、`apps/lite/server/src/utils/music/sourceUploads.ts`、`bilibiliSources.ts` | 音乐连接切到新命名：`/api/partner/coda/v1`、`X-Coda-*` 签名头、`/oauth/coda/authorize`、`scope: "coda.music"`；与 AITREEZ T13 同一窗口发布 | 10–15 |

回调地址沿用 `${ssoOrigin}/api/sso/sites/federation/callback`，加入 AITREEZ `redirect_uris`；`authPanel.vue` 已支持跳转登录渠道，不用改。

### 11.3 Coda：网关

| # | 文件 | 改动 | 估算 |
| --- | --- | --- | --- |
| G1 | `utils/gateway/siteAuth.ts`（新） | `siteRequestHeaders(site, credential, method, pathWithQuery, bytes)`：`pts_` 走签名 + 会话，否则 Bearer | 30 |
| G2 | `utils/gateway/upstream.ts` | 站点分支先把请求体定为字节，再用 G1 生成头，签名与发送同一个 `Buffer` | 15–20 |
| G3 | `utils/gateway/taskQuery.ts` | L150、L305 改用 G1 | 10 |
| G4 | `utils/gateway/protocols/`（新） | 注册表、`EndpointAdapter` 接口、族与默认集合；现有处理器登记；端点校验改读注册表 | 150–200 |
| G5 | `utils/gateway/auth.ts` | 按适配器读取 `x-api-key`、`x-goog-api-key`、`?key=`；日志脱敏 | 30 |
| G6 | `protocols/anthropic.ts` + `routes/messages*` | Messages 与 count_tokens；SSE usage 解析；Anthropic 错误格式 | 250–320 |
| G7 | `protocols/gemini.ts` + `routes/v1beta/*` | generateContent / streamGenerateContent / countTokens / embedContent / batchEmbedContents；路径模型改写；Gemini 错误格式 | 300–380 |
| G8 | `protocols/openaiExtra.ts` + 路由 | Responses compact、Completions、语音识别与翻译（multipart）、重排、审核 | 300–400 |
| G9 | `routes/models.ts`、`routes/v1beta/models.ts` | OpenAI / Anthropic / Gemini 三种模型列表格式 | 60–80 |

### 11.4 Coda：分组策略

| # | 文件 | 改动 |
| --- | --- | --- |
| S1 | `apps/sso/server/src/migrations/m040*`、`m041*` | §9 各表 |
| S2 | `packages/ssoData/src/routeEntries.ts`、`groupPolicies.ts`（新） | 归一 + 合成纯函数，替换 `hideSiteGroups` 与 coda 分支 metadata 拼装 |
| S3 | `packages/ssoData/src/identity.ts`、`billing.ts` | coda 端点来源修正；路由快照写入 `effectiveEndpoints`、`policyRevision` |
| S4 | 后台 API 与 `adminSchemas.ts` | 策略读写 section |
| S5 | 后台 UI | 「上游与分组」页、策略抽屉、预览 |

---

## 12. 实施分期

| 阶段 | 内容 | 退出条件 |
| --- | --- | --- |
| 0 小修 | AITREEZ T8；Coda C3（只读解析完整词表，行为不变）与 §8.4 coda 端点来源修正；在 本地合作方测试栈 实测 P9 | 只输出 `coda_usable_groups`；同模型两分组不同声明的用例通过 |
| 1 AITREEZ 协议 | T1–T7、T9、T12、T13，独立 worktree | Go 单测全绿（SQLite 必跑，条件允许三库）；Dashboard Relay 回归通过 |
| 2 AITREEZ 前端与本地部署 | T10、T11；本地合作方测试栈 只重建应用容器 | 浏览器走通授权与拒绝（E1、E2） |
| 3 Coda 登录 | C1、C2、C4、C5、C7 | E1–E4、E11–E13、E16 |
| 4 网关签名 | G1–G3 | 现有全部模态经签名调用通过（E5–E10、E14、E15） |
| 5 端点全支持 | G4–G9 | §14.3 协议矩阵 E17–E24 通过 |
| 6 分组策略 | S1–S5（分组级），后台合并两个「分组显示」页 | 「仅 Responses」分组首次即走 `/v1/responses`；Chat 直调返回 400 不扣费 |
| 7 分组 × 模型与站点声明 | `routeGroupModelPolicies`、`siteGroupModels`、`siteModelDeclarations`、`upstreamSiteSettings`；环境变量降级为种子 | 后台按分组看模型并覆盖 |
| 8 文档与发布 | C6；版本检查点；生产配置清单；`m043StandardSiteGroupHeader` 移除 `X-ToneAgent-Group` | 标准头迁移与协议候选验证后安排生产发布 |
| 后续 | 协议桥接、分组级 API Origin 覆盖、coda 多来源故障转移、XPeach 接入契约、刷新幂等重放 | 单独评审 |

阶段 1–4 与阶段 5–7 互不依赖，可以并行排期；每个阶段验证完成后停下确认。

---

## 13. 迁移与回滚

上线顺序：

1. 命名切换窗口：AITREEZ 阶段 0–2（含 T13 与 scope 改写迁移）与 Coda C7 在同一窗口发布。命名切换不做兼容，两边之间的间隔内音乐连接不可用，因此先发 AITREEZ、紧接着发 Coda，窗口控制在分钟级。其余改动向后兼容：`models_scope_enabled` 默认关闭；Dashboard Relay 只多认一个头；分组白名单字段改名为 `coda_usable_groups`（Coda 早已只读新名）。可走现有蓝绿发布。
2. 打开 `models_scope_enabled`，`redirect_uris` 加入 Coda SSO 回调。
3. Coda 上线阶段 3–4，`CODA_SITE_A_LOGIN_MODE` 仍为 `password`，行为不变；再切换为 `partner`。
4. 阶段 5–7 按常规版本发布；策略表迁移按「先停旧网关」规则。

已有数据：

| 对象 | 处理 |
| --- | --- |
| 已登录的 siteA 会话（Dashboard 凭据） | 继续有效到过期；按凭据前缀分流，不强制下线 |
| 进行中的异步任务 | 保留原 `queryCredentials`，按前缀选择 Bearer 或签名 |
| Coda 用户、项目、历史 | issuer + subject 不变 |
| 音乐连接 | 存量 `tone.music` 会话与 grant 经一次性迁移改写为 `coda.music`，无需重新授权；之后与 `coda.models` 会话相互独立 |
| `siteGroups.hidden` | 迁入 `routeGroupPolicies`，双写一个版本 |

回滚：命名切换只能整体回滚（AITREEZ 与 Coda C7 一起回退，scope 反向改写 `coda.` → `tone.`，`coda.models` 会话在回滚前删除）；Coda 改回 `password`（代码路径保留）；AITREEZ 关闭 `models_scope_enabled` 作为总开关（音乐不受影响）；策略可一键回到继承；新协议入口可按适配器单独下线。

---

## 14. 测试计划

### 14.1 环境

- AITREEZ 本地栈：compose 项目 `new-api-tree-v2-12-beta`（`<本机外置卷>/Code/上游站点/work/new-api-tree-v2.12-beta/compose.yml`），只重建应用：`docker compose up -d --no-deps --force-recreate new-api`，不重启数据库、Redis、代理。
- 伙伴设置：启用、测试客户端、`redirect_uris` 含本地 SSO 回调、`models_scope_enabled=true`、`skip_consent=false`。
- 渠道：每种模态配置 mock 或免费渠道；准备一个只支持 Responses 的分组（Codex 类渠道）、一个 Anthropic 渠道分组、一个 Gemini 渠道分组、一个订阅分组、一个用户无权分组。未经授权不发起付费调用。
- Coda：本地 SSO 与网关，`CODA_SITE_A_ORIGIN=http://<合作方测试栈>`，`CODA_SITE_A_LOGIN_MODE=partner`。

### 14.2 AITREEZ Go 单测

| 用例 | 断言 |
| --- | --- |
| scope 解析 | 合法子集通过、顺序无关；未知 / 空 / 开关关闭返回 `invalid_scope` |
| grant 合并 | `coda.music` 后再授权 `coda.models` 得并集；子集不再要求确认；不降级 |
| 授权码 scope | 会话 scope 等于授权码 scope；旧授权码回退 grant |
| 路径复核 | `coda.music` 会话调 `/v1/chat/completions` 返回 401；`coda.models` 调 `/v1/realtime` 或 WebSocket 返回 401；`/v1beta/models/*` 放行；`/api/user/*` 不可达 |
| 模型调用上下文 | `partner_purpose` 为空、TokenId=0、按 `X-Coda-Group` 选组；不在候选返回 403 |
| Dashboard Relay 回归 | 原有用例全部通过；`X-Coda-Group` 优先级 |
| 权益接口 | 5 个接口在 `coda.models` 下可用、结构与原接口一致；`coda.music` 会话返回 403 |
| 分组端点 | 同模型在两个分组背后渠道类型不同，`/models/endpoints` 返回不同集合；只含用户可用分组；与 `coda_usable_groups` 求交 |
| 字段改名 | 配置白名单后 `/api/user/self/groups` 与 `/api/pricing` 只输出 `coda_usable_groups`；旧设置键迁移为新键且重复执行幂等 |
| 命名切换 | 新路径、`X-Coda-*` 头、`coda.*` scope 全部通过；旧前缀 `/api/partner/tone/*`、`/oauth/tone/*` 返回 404；只带 `X-Tone-*` 头返回 401；`tone.*` scope 返回 `invalid_scope` |
| scope 改写迁移 | SQLite / MySQL / PostgreSQL 下 `tone.music`、`tone.basic tone.music` 等存量值改写为 `coda.*`；重复执行幂等 |

### 14.3 端到端矩阵（经 Coda 网关）

| # | 场景 | 通过标准 |
| --- | --- | --- |
| E1 | 无 Coda 会话直接选 AITREEZ 登录 | 跳转登录与确认页，回到 Coda 已登录；确认页客户端名为「Coda」，含模型调用与扣费说明；「已授权应用」同样显示「Coda」 |
| E2 | 拒绝授权 | 回到登录页提示已取消 |
| E3 | 旧密码登录用户改用伙伴登录 | 进入同一个 Coda 用户 |
| E4 | 模型目录 | 分组、模型、倍率与 AITREEZ 控制台一致；`coda_usable_groups` 生效；条目带分组级 `supportedEndpoints` |
| E5 | Chat / Responses（含流式） | 成功；AITREEZ 日志显示该用户、所选分组、令牌名 `CODA` |
| E6 | Responses-only 分组 | 客户端首次即走 `/v1/responses`；Chat 直调 400 `endpoint_not_supported` 不扣费 |
| E7 | 向量、图片生成、图片编辑（multipart） | 成功，签名通过 |
| E8 | 语音合成、Seed 语音 | 成功，异步查询可用 |
| E9 | 视频、音频生成、音乐异步任务 | 提交、轮询、产物、下载全部成功 |
| E10 | 无权分组 | 403，不扣费 |
| E11 | 会话刷新 | 临期自动轮换，请求成功，旧 `pts_` 失效 |
| E12 | AITREEZ 撤销授权 | 下一次请求 401，SSO 会话删除 |
| E13 | Coda 退出 | 只撤销当前会话，音乐连接保留 |
| E14 | 篡改签名 / 重放 nonce / 时间偏移 | 401 `invalid_signature`，Coda 返回 502 并告警 |
| E15 | 关闭 `models_scope_enabled` | 新授权 `invalid_scope`，已有会话模型调用 401，音乐正常 |
| E16 | `LOGIN_MODE=password` 回归 | 账密登录与全部模态不受影响 |
| E17 | Anthropic Messages（`x-api-key` 与 Bearer，流式与非流式） | 成功；coda 租户 usage 含缓存读写；错误为 Anthropic 格式 |
| E18 | Claude Code 指向网关 | 对话、工具调用、count_tokens 可用 |
| E19 | Gemini generateContent / streamGenerateContent（`alt=sse`）/ countTokens | 成功；条目 `@分组` 经 `%40` 编码可用；错误为 Gemini 格式 |
| E20 | Gemini embedContent / batchEmbedContents | 成功 |
| E21 | Responses compact、Completions | 成功 |
| E22 | 语音识别、翻译（multipart，签名覆盖整段字节） | 成功 |
| E23 | 重排、审核 | 成功 |
| E24 | 三种格式的模型列表 | 格式正确，条目与目录一致 |
| E25 | 命名切换后的音乐连接 | 迁移前已连接的用户无需重新授权即可提交、查询音乐任务与上传来源；新连接走 `/oauth/coda/authorize`，确认页显示「Coda」 |

coda 租户对 E17–E24 同样跑一遍（预扣、结算、幂等）。Coda 侧按仓库规则不写测试文件，用类型检查、lint 与真实流程验证。

---

## 15. Coda 自有体系评估

### 15.1 做得好的地方

- 凭据安全：分组固定持久密钥密封存储，AAD 绑定分组、渠道与上游分组；派发前核对 `credentialRevision` 与 `bindingRevision`。
- 计费一致性：预扣快照基础价、分组倍率与固定路由；展示价与预扣同一算法；`requestId` 幂等，`usageId` 作上游幂等键。
- 最小权限：网关独立 DB 角色，列级授权。
- 管理面：TOTP、咨询锁、只追加审计、模型能力登记提醒。

### 15.2 建议补强

1. 协议来源错位（阶段 0，§8.4）。
2. 首选协议只到模型级：归入分组策略的首选端点。
3. 单一全局定价来源：可考虑「分组级定价来源」可选项，未设置沿用全局。
4. 单分组单渠道：如需故障转移，新建有序来源列表，每个来源独立密钥与修订号，预扣快照记录实际来源；不复用遗留的 `billingGroupSources`。
5. 熔断与限流仅进程内：水平扩展前需改为共享状态。
6. 回退依赖站点扩展字段：端点声明落地后回退只作兜底；确认 PeachCode 是否实现 `no_charge` 约定。

---

## 16. siteB（PeachCode）接入路线

### 16.1 现状调用链路

```mermaid
sequenceDiagram
  participant C as 客户端
  participant G as 网关
  participant P as PeachCode
  C->>G: /v1/...（Coda 令牌，model = 条目 ID）
  par 实时权益（系统访问令牌）
    G->>P: /api/user/self、/api/user/models、/api/pricing、/api/user/self/groups
  end
  Note over G: 按用户串行（进程内队列）
  G->>P: GET /api/token/?p=1..N（每次请求都列）
  alt 有单绑该分组的令牌
    G->>P: POST /api/token/:id/key（缓存命中跳过）
  else 没有
    G->>P: POST /api/token/ 创建 coda:<group>（无限额、永不过期）
    opt 创建失败
      G->>P: PUT 把已有 coda* 令牌改绑到该分组
    end
  end
  G->>P: /v1/...（Bearer sk-）
```

问题：系统访问令牌权限过大且不过期；在用户账号留下永久 `sk-`；可能借用用户自建令牌；令牌改绑抖动；每请求列令牌且串行；PeachCode 不认分组头。

### 16.2 路线

1. **现在（方案 A，不需对方配合）**：`(siteB 用户, 分组) → 令牌 ID + 密封 sk-` 持久化，只有 `/v1` 返回 401/403 才重建；只认精确命名的 Coda 令牌，不借用、不改绑；创建时设过期并轮换；账户页提供一键撤销。端点校验与分组策略照常适用（只有模型级声明）。
2. **与 XPeach 沟通**：以 §6 契约为讨论稿。可接受的最小子集依次是：
   - 方案 B：`sk-` 绑定多个分组 + 按 `X-Coda-Group` 选组；
   - 方案 C：`/v1` 接受 XPeach SSO 签发的窄 scope 访问令牌（OAuth 资源服务器），并为受信客户端签发免重复同意的刷新令牌；
   - 完整契约：伙伴 OAuth + S2S 签名 + 会话 + 5 个只读接口 + `/v1*` 放行。同为 NewAPI 二开的站点，改动量与 AITREEZ 相当。
3. 需先向 XPeach 确认：凭据桥是否会重新生成系统令牌；`sk-` 是否支持多分组；能否签发免重复同意的刷新令牌。
4. 完整契约的 PeachCode 侧参考实现（只含 `coda.models`，可插拔）与 Coda 侧切换步骤见 [`xpeachPartner/readme.md`](./xpeachPartner/readme.md)。

---

## 17. 风险与权衡

| 风险 | 说明 | 处理 |
| --- | --- | --- |
| 网关持有伙伴密钥 | 与「站点客户端密钥只由 SSO 读取」的现有约定不同 | 推荐网关持有（网关本就持有 `CODA_SSO_SECRET`），写入 `cloudSso.md` 与 `AGENTS.md`；替代方案是 AITREEZ 对 `coda.models` 免签名，但 `pts_` 泄露后 12 小时内可被直接使用 |
| 策略误配导致条目消失 | 唯一分组被设成上游不支持的端点 | 保存前差异预览；审计；一键回到继承 |
| SSO 展示与网关不一致 | 两处实现合成规则会漂移 | 合成函数只在 `@coda/sso-data` 一处 |
| 站点分组改名 | 旧策略成孤儿 | 按 `lastSeenAt` 标记长期未出现，不自动删除 |
| 每请求开销 | siteA 由 4 读变为 4 读 + 端点声明 | 端点声明 60 秒缓存且并行；策略查询替换 `hiddenGroups` 查询，次数不变 |
| 端点 override 被滥用 | 声明上游不支持的端点 | 只会被上游拒绝，不影响授权与账单；配合 §10.3 提示 |
| 新协议计费偏差 | Anthropic 与 Gemini 的 usage 字段与 OpenAI 不同 | 适配器各自解析并有单独端到端用例；缺 usage 时走现有 `settleSyncUnknown` 对账 |
| 本地 count_tokens 估算 | 与上游真实计数有偏差 | 只用于客户端预算提示，不参与计费，响应头标注估算 |
| 刷新响应丢失 | 旧会话已失效 | v1 重新登录；后续让刷新接口支持幂等重放 |
| S2S 读全量请求体 | 图片编辑、语音识别最大 50 MB 入内存算哈希 | v1 可接受；后续改为边读边哈希 |
| 撤销 grant 连带音乐连接 | 同一客户端 | 文档写明 |
| 命名切换无兼容 | AITREEZ 与 Coda 发布间隔内音乐连接不可用；漏改一处即 404 / 401 | 同一窗口连续发布；上线前全仓检索旧名（§6.9 清单）为零；E25 作为发布门禁 |
| `skip_consent=true` 时新 scope 自动授权 | `coda.models` 涉及扣费 | 生产保持 `false` |
| 上游合作站点 工作树有未提交改动 | 其他会话的修改 | 独立 worktree；`docs/partner-tone.md` 合并处理 |

---

## 18. 决策记录与待确认

### 18.1 已确认

| # | 事项 | 决策 |
| --- | --- | --- |
| 1 | 请求端点 / 协议范围 | 市面主流协议端点全支持（§7.1），WebSocket 类与有状态资源类除外 |
| 2 | 端点能力来源 | 不扩展 `/api/pricing`；模型级读其现有 `supported_endpoint_types`，分组级由伙伴接口 `/models/endpoints` 提供，策略兜底（§7.4） |
| 3 | `coda_usable_groups` | 保留为站点侧上限，SSO 策略在其之下收窄；AITREEZ 去掉旧名 `toneagent_usable_groups`，响应字段与设置键只保留 `coda_usable_groups`（§8.3） |
| 4 | 分组展示名 / 排序覆盖 | 不支持，已从数据模型与后台移除 |
| 5 | 站点接入方式 | 采用合作站点协议（原方案 D），AITREEZ 先行并作为测试站 |
| 6 | 客户端显示名 | 统一显示「Coda」（全部 scope 均为 `coda.*`，§6.2、T10） |
| 7 | 命名切换 | scope、伙伴接口路径、签名头全部由 `tone` 改为 `coda`，旧服务已下线，不做兼容；内部存储标识不改（§6.9、T13、C7） |

### 18.2 待确认

1. 网关持有伙伴客户端密钥（推荐，见 §17 第一行）。
