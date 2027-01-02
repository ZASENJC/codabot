# 在线身份与模型网关

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。接入说明见 [OIDC 客户端](../../packages/identity/readme.md)与[云端运行](../cloudRuntime.md)。

## 身份与网关

### 登录契约与租户隔离

- 在线身份认证服务只经 HTTP / OIDC 接入，三种接入方：
  - 客户端（`crates/codaCore::desktopAccount`）是公开原生 OIDC 客户端（授权码 + PKCE `S256`），服务地址为 `CODA_DESKTOP_ACCOUNT_ORIGIN`。
  - `services/relayBrowser` 与[独立 Web 画布](../../apps/web/readme.md) 均以 OIDC 机密客户端（BFF）接入，服务地址为 `CODA_SSO_ORIGIN`。
  - `services/relay` 直接通过远端 JWKS 公钥与内省接口核验工作台访问令牌。
- 只识别 `coda`、`siteA`、`siteB` 三个租户，用户唯一约束为 `tenant + subject`。**严禁合并账号**或跨租户使用会话、令牌与资源。
- 客户端不能提交站点地址、issuer、用户 ID 或角色。
- 合作站点账号不能单独登录，只经 Coda 账号关联使用。

- 支持[长期关联](../unifiedAccountPlan.md)的服务中，客户端始终使用主账号身份做接力和本机归属校验。已选合作站点使用独立来源执行令牌，按主会话、绑定编号和版本隔离。令牌仅在可信 Rust 或 Web 画布同源服务的内存中使用。失效时不能自动切换来源或回落到个人密钥。

### 在线网关

- 所有在线模型调用只能携带 `aud="codaGateway"` 的访问令牌请求在线模型网关（`/v1`、`/v1beta`）。桌面、Harness、Work、Science 与移动端 均不持有上游站点 Key、不直连上游站点。
- 所有出站与下载禁止重定向并阻断私网 / loopback SSRF。
- 桌面端代理原样保留网关按协议封装的错误体、`X-Coda-No-Charge` 与 `Retry-After`，区分 `upstream_error`、`upstream_rate_limited`、`upstream_invalid_request`。`502 upstream_error` 不触发重登或刷新模型列表，免扣费标记 `noCharge` 透传至回合错误事件。
- 展示模型目录按 `isPrimary` 去重并优先主条目。已保存的旧编号仅在内存对回主条目，不擅自批量改写用户文件，找不到时提示「模型已下线，请重选」：旧 `<模型 ID>@<UUID>` 计费分组条目归到 `isPrimary` 或裸模型 ID 条目，所在分组已成为主分组的 `<模型 ID>@<分组>` 归到该分组的 `isPrimary` 条目。
- 只支持 Anthropic / Gemini 的条目按声明协议选路。
- 客户端任何生成、展示或注入 Claude Code 连接 Coda 网关的配置，须同时设置 `CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS=1` 并优先使用主分组裸模型 ID。
- 桌面画布图片、视频、语音与音乐生成按当前账号及其关联来源的网关目录与操作权限开放，见[媒体兼容层](../mediaCompatibilityLayer.md)。
- 独立 Web 画布只按当前账号及其关联来源的网关目录开放图片、音乐和视频生成。
- 原生移动端本机的线上图片、视频和语音生成继续隐藏或提示暂未开放，离线自定义供应商不受影响。
- 线上向量模型、音乐伙伴连接、钱包额度 / 充值与注册 / 找回密码 / 改密入口，由客户端隐藏或明确提示暂未开放（离线自定义供应商不受影响）。

### 本机模型桥

- `crates/codaRuntime/src/modelBridge/` 只服务 Coda 自己启动的本机内核子进程（`dsh` 模型路由插件、本机 `codex app-server` 与 Harness 的 [Claude Code](../harnessAcpDesign.md#本机-claude-code)、[Grok Build](./harness.md#grok-build) Coda 模型通道），不是 WebView 入口、不挂任何 `/api` 路由。
- 只监听回环、校验 `Host` 并拒绝带 `Origin` 的请求。令牌每进程随机、随进程吊销。
- 上游凭据与协议转换仍只在宿主模型路由内。

### 离线自定义供应商

- 只能经桌面 / 移动本机 `/api/desktop/providers/*` 访问，API Key 密封于系统钥匙串。
- 任务恢复严格绑定原 `customProviderId`，在线网关异常时绝不静默切换到同名自定义供应商。

### 会话与状态码

- [选机页会话](../../services/relayBrowser/ui/src/webSession.ts)以 Web Locks 串行切换身份并广播 `revision`。[登录服务](../../services/relayBrowser/src/runtime.ts)核对 `x-coda-user` 和 `x-coda-tenant`。受保护的写请求缺少身份头，或请求携带的身份与会话不符时，返回 409 与 `x-coda-identity: mismatch`。`GET /api/cloud/auth/me` 用于取得当前身份，豁免这项比对。
- 普通 401 不清除 Cookie，只有显式退出才清除。
- 工作台授权请求须同时申请 `coda.workbench` 与 `coda.gateway` 并显式带 `audience=codaWorkbench`，按同一把会话锁串行轮换刷新令牌。遇 `400 invalid_target` 时清会话转重新登录，不当暂时故障重试，桌面端与 iOS 端同策略。
- 站点账号资料允许无 `email` / `email_verified`。

| 状态码 | 含义 |
| --- | --- |
| 401 | 会话失效，按 `missing_api_key`、`invalid_api_key`、`session_revoked` 区分处理。关联来源的 `source_token_expired` 只换来源令牌 |
| 402 | 余额不足，区分 `insufficient_points` 与合作站点 `site_insufficient_quota` |
| 403 | 权限不足或跨租户操作 |
| 404 | 跨用户资源 |
| 409 | 状态冲突 |
| 429 | 过频或上游限流 |
| 502 | 上游拒收网关请求 |
| 503 | 上游不可达 |

### 兼容层适配器登记

- 视频渠道适配器在 `packages/providers/src/compat/videoChannels/` 的唯一登记点 `registrations` 按精确模型 ID 登记，Rust 侧 `crates/codaRuntime/src/media/videoChannels.rs` 同步镜像。
- 音乐能力档案在 `packages/music/src/catalog.ts`（及 `crates/codaRuntime/src/media/musicCatalog.rs`）按精确模型 ID 登记。
- 旧 ID 只增不删，不按模型名前缀猜测。

## 模型请求

- 只使用 `modelId`。旧的 `[providerId, modelId]` 只读第二项，`providerId` 与 `newApi` 仅作审计。
- 在线任务统一以 SSO Access Token 调用 `/v1`，后台任务以刷新令牌续期。
- 离线或自定义供应商模型由客户端 Rust 宿主（`coda_core::offlineProviders` 与 `coda_runtime::model`）按显式 `customProviderId` 路由。
- 历史伙伴音乐任务只查不重发。伙伴专用的来源上传与作品引用不能用登录凭证冒充，继续不对新任务开放。
- 音乐改编续写与分轨提取的直连来源统一经在线模型网关 `/v1/music/sources*`（`aud="codaGateway"`）上传。
