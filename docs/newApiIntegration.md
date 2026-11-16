# NewAPI 接入契约

> 本文保留 NewAPI 上游协议与历史接入记录。身份、设备授权、站点配置、模型调用和计费的现行职责以 [Cloud SSO 规则](./cloudSso.md) 为准：桌面和工作台均经 SSO，不直接持有上游凭据或调用站点生成接口。
> 本契约不代表任意 NewAPI 部署都已完成全部接口；实施时以实际站点的官方版本和本文映射为准，不猜测缺失能力。

## 1. 资料来源与优先级

1. NewAPI 官方鉴权说明：[Authentication](https://github.com/QuantumNous/new-api/blob/master/docs/authentication.md)。
2. NewAPI 官方接口文档仓库：[NewAPI Docs v1](https://github.com/QuantumNous/new-api-docs-v1)。
3. NewAPI 官方用户字段：[model/user.go](https://github.com/QuantumNous/new-api/blob/master/model/user.go)。
4. 本项目现有实现：
   - `packages/identity/src/newApi.ts`：登录、注册、2FA、刷新、退出和加密。
   - `packages/identity/src/types.ts`：身份、凭据和会话结构。
   - `packages/providers/src/media/newApi.ts`：NewAPI 图片、视频、音频协议与只查恢复。
   - `packages/media/src/types.ts`：统一媒体模型和资源标识。

如果官方接口与项目现有实现不同，以官方接口为基准，项目实现只作为字段、加密和错误处理补充。不得为了兼容旧实现而忽略官方版本差异。

### 1.4 视频与音频兼容层架构边界

视频、音频与音乐的固定通用端口与上游官方端口协议转换统一收敛在独立模块 `@coda/providers/compat`（`packages/providers/src/compat/`），默认覆盖 Seedance、海螺（Hailuo）、Suno、MiniMax Music、Lyria 及 Seed Audio / OpenAI Speech 语音接口。在线双站点模式由登录模块完成用户鉴权，并按用户所属站点路由及站内扣费；兼容层同时内置 `mode: "custom"`（自定义 `baseUrl` + `apiKey`）上下文以支撑后续离线状态自定义 Provider 调用；详见 [视频与音频固定通用端口及独立兼容层规范](./mediaCompatibilityLayer.md)。

## 2. 通用约定

- 固定站点 `siteA`、`siteB`：`siteA` 默认内置 `https://aitreez.com`（显示名「AITREEZ」），可通过 `CODA_SITE_A_ORIGIN` / `CODA_SITE_A_LABEL` 覆盖；`siteB` 的显示名和 Origin 通过 `CODA_SITE_B_ORIGIN`（以及可选的 `CODA_SITE_B_LABEL`）配置，生产由管理员填写。
- 每个站点的 `issuer` 就是该站点的 Origin，`subject` 是 NewAPI 返回的稳定数字用户 ID 的字符串形式。
- 不使用用户名、邮箱或显示名作为用户主键，不跨站点合并账号。
- 时间字段若 NewAPI 使用秒，客户端统一转换为 Unix 毫秒。
- 金额、额度和计价数量使用十进制字符串，不使用浮点金额。
- 生产只使用 HTTPS；本机验证可使用 loopback HTTP，不跟随重定向，不把凭据放在 URL 中。
- 上游访问令牌和刷新凭据只由工具服务端加密保存，浏览器与桌面页面不持有。

## 3. 身份与登录接口

| 能力 | NewAPI 接口 | 统一规则 |
| --- | --- | --- |
| 登录与注册选项 | `GET /api/status` | 读取密码登录、注册、邮箱验证与人机验证配置（优先解析 `captcha` 区分 Cloudflare Turnstile `site_key` 与自托管 Cap 公网 HTTPS `origin` + `site_keys.{login,register,reset_password}`，旧站点回退 `turnstile_check` + `turnstile_site_key`；开启验证但公钥缺失或格式非法时按 503/502 拒绝）；不支持的能力不得展示 |
| 注册 | `POST /api/user/register` | 复用 NewAPI 注册字段，密码只用于当前站点请求，不保存 |
| 注册验证码 | `GET /api/verification?email=<email>` | 只向目标站点请求验证码，不跨站点复用 |
| 密码加密公钥 | `GET /api/user/login/encryption-key` | 站点启用时按返回的 kid 和公钥执行 RSA-OAEP/AES-GCM；禁用时不自行发明加密 |
| 密码登录 | `POST /api/user/login` | 支持官方 `password` 或项目现有的 `password_encrypted` + `encryption_key_id` |
| 双重验证 | 官方 `POST /api/user/login/2fa`；现有适配器为 `POST /api/user/login/verify` | 每个站点只配置一种路径，默认官方 `/2fa`；通过 `CODA_SITE_A_VERIFY_PATH` / `CODA_SITE_B_VERIFY_PATH` 显式改走 `/verify`，不在一次登录中自动尝试两条路径 |
| 当前用户 | `GET /api/user/self` | 返回稳定用户资料、状态和额度字段 |
| 刷新 | `POST /api/user/auth/refresh` | 使用站点 Refresh Cookie 和 `X-Auth-Session`；并发刷新不重复轮换 |
| 退出 | `POST /api/user/auth/logout` | 先撤销工具会话，再尝试撤销上游会话，未知结果不得伪造成功 |

### 登录成功响应映射

官方登录、2FA 和其他 NewAPI 登录方式返回统一的 AuthBundle：

```ts
type SiteAuthBundle = {
  accessToken: string;
  expiresAt: number;             // access_expires_at 秒转毫秒
  refreshToken?: string;         // HttpOnly Refresh Cookie
  refreshExpiresAt?: number;     // session.expires_at 秒转毫秒
  sessionId?: string;            // session.sid
  profile: {
    issuer: string;              // 站点 Origin
    subject: string;             // String(user.id)
    username: string;
    displayName: string;
  };
};
```

- 工具会话最长 7 天，并受上游 Access/Refresh 到期时间进一步限制。
- 浏览器只持有工具服务端签发的随机 HttpOnly 会话，不持有上游 JWT 或 Refresh Cookie。
- 并发刷新合并同一会话的在途检查，不能因多个标签页而重复轮换。
- 同一 Origin 的标签页共享 Cookie，但页面身份不共享：登录、双重验证与退出在跨标签页 Web Locks 内串行，通知只带锁内分配的排序用修订号（不含身份），`localStorage` 只记录**已完成**转换，启动身份读取也在同一把锁内等待在途转换；其他标签页按修订号丢弃迟到消息并在更新的结束后整页重载、按真实 Cookie 恢复（不再各自探测）；普通认证失败不下发清 Cookie，避免清掉另一标签页刚生成的预登录挑战或新会话。业务写请求携带页面预期 `userId`，与服务端会话不一致时返回 409。详情见[双站点设计](./archive/dualSiteIdentityDesign.md) 17.4。
- 会话撤销、密码或安全因子变化必须使旧会话失效；套餐分组变化不强制退出。

## 4. 用户资料到权益的映射

NewAPI `GET /api/user/self` 的官方用户模型包含 `id`、`username`、`display_name`、`status`、`email`、`group`、`quota`、`used_quota`、`request_count`、`role` 等字段。字段必须通过 Zod 或等价校验读取，不能信任未校验响应。

统一映射为：

```ts
type SiteEntitlement = {
  status: "active" | "expired" | "disabled";
  plan: { code: string; name: string };
  modelIds: string[];
  quota: null | {
    unit: string;
    remaining: string;
    resetAt: number | null;
  };
  manageUrl: string;
  rechargeUrl: string;
};
```

| 统一字段 | NewAPI 来源与规则 |
| --- | --- |
| `status` | `status === 1` 映射 `active`；其他状态映射 `disabled`。只有站点明确提供套餐到期状态时才使用 `expired`，不能由额度为 0 推断套餐过期 |
| `plan.code` | `group`，按原值返回 |
| `plan.name` | 默认使用 `group`；站点另有分组显示名时使用其显示名 |
| `modelIds` | 来自 `GET /api/user/models` 的字符串数组，空数组表示无可用模型，不表示全部开放；`/v1/models` 是 `sk-` 令牌路径，登录用户 JWT 不走它 |
| `quota.unit` | 默认 `quota`，站点若定义其他展示单位则使用站点配置 |
| `quota.remaining` | `String(quota)`，即 NewAPI 用户剩余额度，不能使用 `used_quota` 代替 |
| `quota.resetAt` | 没有明确重置时间时为 `null`，不能猜测周期 |
| `manageUrl` | `${origin}/console`，必须是配置站点的 HTTPS 页面 |
| `rechargeUrl` | `${origin}/console/topup`，与官方充值入口一致 |

`used_quota` 可作为后续用量分析字段，但不属于当前统一权益结构，不能与剩余额度混淆。

## 5. 模型目录

本阶段按「当前登录用户」读取模型范围，使用 NewAPI 的用户接口 `GET /api/user/models`（需用户 Access Token）。它在官方实现中按用户当前分组汇总已启用渠道的模型，未配置渠道时返回空数组。响应为 `{ success: true, data: string[] }`：

```json
{
  "success": true,
  "data": ["model-id"]
}
```

- 只接受字符串数组，元素必须是非空字符串，去重后保持站点返回顺序。
- 模型 ID 是调用时的原样标识，不用模型名称猜测类型、价格、上下文或媒体能力。
- 站点权益目录按当前用户凭据请求，空列表表示站点未返回可用模型；媒体目录中保留的语音入口见 5.1。
- 该接口只返回模型 ID，不返回类型或能力；普通媒体能力由部署配置声明，音乐使用精确登记的模型能力，见 5.1。

`GET /v1/models` 与 `/v1/*`、`/music/v1/*` 转发路径同时支持 `sk-` 令牌和用户登录会话 Access Token（`DashboardAccessToken` / PAT）；工具权益与模型范围查询仍统一使用 `GET /api/user/models`，不再提供读取任意 API 地址和用户 Key 的旧模型列表客户端。文本与媒体模型调用直接使用刷新后的登录会话 Access Token，见 5.2。

### 5.1 媒体能力声明

独立模块 `@coda/providers/compat` 将 Seedance、海螺（Hailuo）、Suno、MiniMax Music、Lyria 及语音的官方或统一网关端口映射为本项目固定通用协议；现有目录和调用协议按本节执行。端口分类、适配与验证边界见 [视频与音频固定通用端口及独立兼容层规范](./mediaCompatibilityLayer.md)。

`CODA_SITE_A_MODELS` / `CODA_SITE_B_MODELS` 以 JSON 数组声明每个站点的模型能力。未设置时，`siteA` 使用内置普通模型目录，`siteB` 的普通目录为空；两站均可从当前用户实时 `modelIds` 中匹配精确登记的音乐模型能力。显式设置为空字符串或 `[]` 则关闭该站点模型目录和音乐发现。配置不合法（非 JSON、字段不符、协议不在白名单、模型 ID 重复或包含逗号/空白）会在监听前失败，不退化成空目录。

```json
[
  {
    "id": "video-model",
    "label": "视频模型",
    "type": "video",
    "protocol": "newApiVideoAsync",
    "modes": ["text", "startFrameOptional"],
    "durationResolutionMap": [{ "duration": [5, 10], "resolution": ["720p", "1080p"] }],
    "audio": "optional"
  }
]
```

| 字段 | 规则 |
| --- | --- |
| `id` | 必填，调用时原样作为 `model` 传入；不能含逗号或空白，也不做 `trim`：带首尾空白说明配置有误，直接启动失败，不会被静默修正 |
| `label` | 必填，用户可见名称，会去除首尾空白 |
| `type` | `text`、`image`、`video`、`audio` |
| `protocol` | 只允许 `openaiChatCompletions`、`openaiImages`、`newApiVideoAsync`、`openaiSpeech`、`newApiMusicAsync`，且必须与 `type` 对应；`audio` 支持 `openaiSpeech` 与 `newApiMusicAsync` |
| 类型能力 | 按协议声明：文本 `streaming`/`toolCalls`/`contextWindow`/`maxOutputTokens`/`reasoningLevels`（可选，支持的思考强度，取值 `off`/`minimal`/`low`/`medium`/`high`/`xhigh`/`max`/`ultra`；选中的档位按 OpenAI `reasoning_effort` 原样发送，“关闭”发 `none`。NewAPI 的 `/api/pricing` 没有档位字段，账号模型未在 SSO 声明时由桌面端查 pi-ai 随包的官方供应商目录，再没有才用通用档位 `low`/`medium`/`high`）；图片 `imageSizes`/`imageRatios`；视频 `modes`/`durationResolutionMap`/`audio`；音频 `voices` |

`siteA` 默认视频目录对应 `video-ltg-h3` 任务插件的 `MiniMax-H3-768P`（`768p`）、`MiniMax-H3-2K`（`2K`）与 `MiniMax-H3`（`768p`/`2K`），协议为 `newApiVideoAsync`（对应站点任务插件 `openai_video` 宿主协议：提交 `POST /v1/videos`，轮询 `GET /v1/videos/:task_id`，通过 `GET /v1/tasks/:task_id/artifacts` 获取产物），`modes` 为 `["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"]`，时长 `duration` 为 `[5, 10]`。默认音频目录包含语音模型 `seed-audio-1.0` 和 Suno V6、MiniMax Music、Lyria 的音乐生成模型。语音模式使用 `openaiSpeech` 协议，走 `POST /v1/tts/create`，支持 `image_url`、`audio_url` 参考与以秒为单位的 `duration`。音乐使用 `newApiMusicAsync`：提交 `POST /music/v1/tasks`，轮询 `GET /music/v1/tasks/:task_id`，通过 `GET /music/v1/tasks/:task_id/artifacts` 获取产物。

音频生成节点支持连接视频卡片并读取视频时长；视频配乐采用视觉理解与音乐生成两段式管线：先由 VLM（默认 Gemini 家族模型）理解视频，再由 Suno V6、MiniMax Music 或 Lyria 生成配乐。实际可用模型和参数受站点权益与模型能力限制；真实付费调用的验证范围见第 11 节。

`GET /api/cloud/media/models` 对普通媒体返回声明能力与当前权益 `modelIds` 的交集；未显式覆盖站点目录时，已声明的 `seed-audio-1.0` 保留在媒体目录中，实际调用仍受上游权限约束；`text` 类型不进媒体目录。音乐使用精确登记的模型能力与当前权益匹配，不按名称模糊猜测；允许发现时无需伙伴配置。显式声明的音乐能力也须通过当前权益校验，来源上传和作品引用在登录凭证链路中暂不开放。接单固定 variant 和能力快照，派发前能力变更则拒绝；历史任务查询不依赖新目录。当站点 `/api/pricing` 与 `/api/user/self/groups` 可用时，权益映射会同步提取模型分类、可用分组和价格倍率，供模型选择器展示；站点提供 `coda_usable_groups` 时按该列表过滤，上游未提供时回退为 `"站点模型"`。模型的 `supported_endpoint_types` 规范化为 `supportedEndpoints`（统一短横线小写，`openai_responses`、`chat` 等别名归并，未知值丢弃，按 19 种端点词表排序），`supportedProtocols` 由其中的 `openai`、`openai-response` 派生，取值与改造前一致。模型的 `supported_endpoint_types` 规范化为 `supportedEndpoints`（统一短横线小写，`openai_responses`、`chat` 等别名归并，未知值丢弃，按 19 种端点词表排序），`supportedProtocols` 由其中的 `openai`、`openai-response` 派生，取值与改造前一致。同一模型属于多个可计价分组时，每个分组各列一条模型（主分组沿用原 ID，其余为 `<模型 ID>@<分组>`），选哪条就走哪个分组，规则见 `cloudSso.md`「站点分组条目」。

### 5.2 登录鉴权直连模型

站点 `/v1/*` 与 `/music/v1/*` 转发路径支持直接使用用户登录会话 Access Token（`DashboardAccessToken`）鉴权，按当前登录用户的可用分组（优先遵循站点 `coda_usable_groups` 白名单）自动路由渠道，并按无令牌模式（`TokenId = 0`）直接从用户钱包或有效订阅扣费与结算。工具服务端因此不再按任务调用 `/api/token/*` 创建或销毁临时 `sk-` 令牌：

- 站点与用户由已认证会话决定：每次模型调用与状态轮询前先用会话 id 刷新上游凭据并校验模型权益，再直接使用 `current.credentials.accessToken` 请求站点 `/v1/*` 或 `/music/v1/*` 接口。
- 上游登录 Access Token 只留在服务端内存、加密会话存储和上游请求头，不进入页面、响应、日志、`localStorage` 或普通设置。退出登录或设备退出时立即中止关联的在途文本、对话和媒体任务请求。

### 5.3 当前模型调用边界

图片生成由兼容层 `@coda/providers/compat` 按是否携带参考图或蒙版分流：纯文生图调用 `POST /v1/images/generations`（JSON），携带参考图或蒙版时调用 `POST /v1/images/edits`（`multipart/form-data`，单张参考图为 `image`、多张为 `image[]`、蒙版为 `mask`，按文件魔数赋予 `.png`/`.jpg`/`.webp` 文件名，不透传非标准 `ratio` 字段）。网关对 `/v1/images/edits` 限制总请求体 50 MiB、单图 25 MiB、最多 16 张参考图，按每张素材 SHA-256 摘要参与幂等哈希，并默认补齐 `response_format=b64_json` 以避免上游返回未加白名单的临时外部图片地址。响应支持标准 `data` 数组、对象形 `data`、同一记录同时包含 `url` 与 `b64_json`、单张图片拆分为一条 `url` 记录和一条 `b64_json` 记录、附带仅含 `revised_prompt` 的记录，以及 `data:image/*;base64,...` 内联地址；同时存在 `b64_json` 与 `url` 时优先使用 Base64，保留媒体大小、格式及 URL 来源校验。若未返回图片内容，任务保留结果待确认，不自动重发。

文本、媒体、音乐与 Agent 接入 5.1 的站点目录，新任务使用 5.2 的登录鉴权直连；历史伙伴音乐任务保留伙伴会话只查路径。`CODA_CLOUD_TEXT_ENABLED=1` 与 `CODA_CLOUD_GENERATION_ENABLED=1` 分别是显式启用开关（默认关闭），不再读取 `accountText`、旧文本 Origin/模型列表、`CODA_CLOUD_PROVIDERS` 或用户手工 Key。模型调用刷新宿主会话和权益；公开请求只接受工程/请求标识、纯 `modelId`、消息与声明输入。桌面客户端凭 SSO 登录取得的站点会话，在本机经 `@coda/providers/compat` 直连站点完成文本、媒体与音乐调用，鉴权和扣费由所属站点结算，不经 Web 转交。

媒体生成启用时必须配置 `CODA_CLOUD_DOWNLOAD_ORIGINS`。云端参考素材由 `storage.read` 核对对象存储大小后读取字节并转为 `data:<mime>;base64,...` 提交，避免将私有对象存储预签名地址暴露给外部上游。只有带 `upstreamTaskId` 的 NewAPI 异步视频与异步音乐任务会自动只查恢复（轮询期间单次瞬时 `429/502/503` 查询错误自动在轮询内重试，跨进程中断由后台恢复循环接续）；其他 unknown 任务不会自动重发。普通 `chat/send` 在同用户、同 `requestId`、同摘要时返回原记录；`/ai/generate` 的重复流式 `requestId` 一律返回 409/`duplicate_request`，不重放 SSE。两类幂等语义不得混写。

- **文本流式（`POST /ai/generate`）：** `aiContextSchema` 的工具名须符合 `^[a-zA-Z0-9_-]{1,64}$`，工具数量上限为 128。上游返回 HTTP 4xx（429 除外），且尚未产生任何文本、推理或工具调用增量时，判定为明确拒绝，`aiRequests` 记为 `failed`，记录脱敏后的 200 字内拒绝原因摘要并经 SSE 返回。网络异常、超时、429、5xx 或产生流式增量后的中断仍记为 `unknown`。
- **媒体生成（`POST /tasks/generate`）：** 提交阶段尚未取得 `upstreamTaskId` 时收到上游真实 HTTP 4xx（429 除外），判定为明确拒绝（`upstreamRejected: true`），`tasks` 记为 `failed` 并写入脱敏后的 200 字内拒绝原因摘要。网络异常、超时、429、5xx 及轮询阶段的临时失败仍按原规则记为 `unknown`。

## 6. 充值与管理入口

- 管理入口使用 `${origin}/console`。
- 充值入口使用 `${origin}/console/topup`，与 NewAPI 官方用户充值页面一致。
- 本阶段不调用充值、订单、回调或扣费接口，只打开对应站点的页面。
- 后续若使用 NewAPI 的 `/api/user/topup*` 接口，必须单独定义订单、金额、幂等、回调和对账规则，不能从链接跳转推断支付已完成。

## 7. 桌面设备接口属于工具自身

以下接口是本工具 cloud API，不是 NewAPI 官方接口：

| 工具接口 | 站点绑定规则 |
| --- | --- |
| `POST /api/cloud/auth/device/start` | 必须包含 `siteId`、挑战和设备名称 |
| `POST /api/cloud/auth/device/poll` | 必须包含 `siteId`、设备码和校验值，记录站点必须一致 |
| `GET /api/cloud/auth/device/info` | 从授权记录返回站点、状态和短码，不接受改站点 |
| `POST /api/cloud/auth/device/approve` | 当前会话只能批准同站点设备 |
| `GET /api/cloud/account/entitlement` | 返回当前会话所属站点的统一权益结构 |

设备令牌和桌面加密记录必须按 `siteId` 隔离，不能用 A 站点的确认或令牌访问 B 站点。已确认设备的授权记录保存密封 `siteId` 供设备认证时核对，`device/start` 的过期清理只删除没有被有效 `deviceSessions` 引用的记录；短期挑战容量只统计未过期 `pending`，避免长期 `consumed` 记录耗尽配额。

## 8. 错误映射

| 情况 | 统一处理 |
| --- | --- |
| 无效或撤销的登录凭据 | 401，清理当前工具会话，不删除项目或素材；普通认证失败不下发清 Cookie，失效 Cookie 保留到过期/被覆盖/显式退出，期间持续 401 |
| 站点明确返回人机验证令牌为空、校验失败或供应商配置变更 | 令牌由适配器经 `?turnstile=...` 原样透传至固定上游认证接口，由上游站点在调用外部校验服务前判定：空令牌与校验失败保持原有状态语义，分别提示先完成人机验证或重新验证；上游拦截异构令牌返回的 `CAPTCHA_CONFIG_CHANGED` 映射为 409 `captcha_config_changed` 提示刷新页面；不透传其他上游原始错误文本 |
| 站点账号被停用（`/api/user/self` 的 `status !== 1`） | 401「账号已停用」，按站点登录失效处理，不伪造 `active` 权益 |
| 用户禁用、套餐失效或模型无权限（上游返回 403） | 403，停止新调用，保留历史数据 |
| 跨站点设备批准、跨站点轮询或其他跨站凭据使用 | 403，不泄露另一站点的记录 |
| 跨用户或跨站点资源访问（项目、素材、任务） | 404，不泄露资源是否存在 |
| 会话或设备不匹配、请求标识内容冲突、偏好修订过期、页面预期身份与当前会话不一致等真实状态冲突 | 409，不能继续轮换、批准、领取或覆盖 |
| 达到会话、注册或请求限流 | 429，按 `Retry-After` 或站点提示处理，不自动重试 |
| 上游不可达或返回 5xx | 503，保留原记录，不伪造成功或 active 权益 |
| 上游响应结构无法解析 | 502，不当成成功或空权益 |
| 适配器未实现可选权益能力 | 501 或配置错误，不能静默换接口或降级成其他账号体系 |

错误响应不得包含密码、验证码、访问令牌、完整签名 URL 或内部堆栈。单站故障只影响该站点的登录方式与权益查询，`sites/list` 中该站返回 `available: false`、`options: null`，不使用 409 表示站点故障，也不把另一站点标成不可用。适配器的内部错误文案（如「账号服务响应无效」「账号服务拒绝请求，请检查账号及验证信息」）只用于服务端错误对象与日志；`apps/desktop/server/src/app.ts` 会把对外 5xx 文案统一改写为「服务暂时不可用，请稍后再试」，4xx 仍按适配器给出的具体提示。

## 9. 明确不做

- 不自动尝试 `/api/user/login/verify` 与 `/api/user/login/2fa` 两条路径；每站只配置一种。
- 不用 NewAPI 管理员令牌代替普通用户凭据。
- 不把 `used_quota` 当剩余额度，不把额度为 0 当套餐过期。
- 不从模型名称猜测媒体类型、价格或能力。
- 不实现作为宿主登录方式的 OAuth、Passkey、支付、默认注册策略或本地账号系统；音乐伙伴连接使用下述专用 OAuth 授权，不引入独立账号。
- 不把 NewAPI 的支付成功页面跳转当成订单已支付。
- 不直接复制 NewAPI 代码来规避接口适配。后续直接移植代码必须另行审查其 [AGPL v3 许可证](https://github.com/QuantumNous/new-api/blob/master/LICENSE)。

## 10. 验收映射

- 两个隔离真实 NewAPI 实例中，相同用户名也形成两个独立的 `issuer + subject` 用户。
- 两站分别完成注册、登录、刷新、退出和资料读取，字段映射不串站点。
- A 的凭据不能读取 B 的用户资料、模型或权益；跨用户/跨站资源访问按 404 处理，跨站设备操作按 403 处理。
- 两站的 `quota` 均显示为剩余额度，`used_quota` 不参与该值计算；额度缺失时 `quota` 为 `null`。
- 模型目录为空时不显示任何模型，不显示“全部模型可用”。
- 管理链接与充值链接分别指向对应站点的 `/console` 与 `/console/topup`。
- 桌面设备按 `siteId` 授权、恢复和撤销，不能跨站点使用；设备超过挑战期限（十分钟）后，任一站点的新 `device/start` 不得清除其仍有效的授权记录。
- 多标签页共享 Cookie 时，换站或退出必须让其他标签页同步失效旧身份；旧页面的写请求由服务端预期身份校验拒绝。
- 单站故障只让该站 `available: false`、`options: null`，另一站保持可用；站点恢复后登录页手动刷新列表即可重新选择，无需整页刷新。
- 全仓类型检查与标准构建通过；真实 NewAPI 行为不使用模拟数据替代。

## 11. 本阶段实际验证记录

- 上游：两个独立 `calciumion/new-api` 实例，各自独立数据库与端口，按官方 `/api/setup` 初始化；未使用生产站点、生产账号或真实付费模型。
- 真实页面/HTTP 实测通过：同名账号两站不同 `userId`、工程与权益互相隔离、跨站 404/403/401、网页换站先退出再登录（普通刷新不串站）、按站点设备授权与冷启动恢复、`quota` 与 `used_quota` 区分、空模型目录、管理/充值链接、默认 `/2fa` 与显式 `/verify` 不互相回退。
- 仅代码分支确认：`quota` 缺失时统一结构返回 `null` 且页面显示「站点未提供额度信息」——上游 `/api/user/self` 始终返回 `quota`，本轮未在真实页面观察到该文案；换站后迟到响应被丢弃也未单独构造延迟场景。
- 未验证：Windows/Intel、正式安装包签名与公证、真实 R2/AWS、真实 Turnstile、OAuth/Passkey、真实付费调用，以及 2FA 慢响应的专项复测。

### 音乐扩展协议的验证边界

伙伴音乐的 S2S 配置只放在私有 cloud 环境：每站分别设置 `CODA_SITE_A_MUSIC_CLIENT_ID`、`CODA_SITE_A_MUSIC_CLIENT_SECRET`、`CODA_SITE_A_MUSIC_REDIRECT_URI`，B 站使用对应的 `CODA_SITE_B_MUSIC_*`。回调固定为宿主 `/api/cloud/music/connection/callback`，须在对应站点注册精确地址。授权使用宿主同一 issuer 和 subject，不是旧独立 OAuth 账号；binding、flow 和撤销记录密封保存，关闭会话阻止迟到结果。disconnect 异步撤销，设备退出不踢共享 binding；音乐连接失效返回 409 `MUSIC_CONNECTION_REQUIRED`，不清除宿主登录。上游刷新响应丢失时无法恢复新伙伴会话，需重新连接，不能声称立即撤销。

音乐提交使用当前登录凭证请求 `POST /music/v1/tasks`，携带 `Idempotency-Key` 和持久化的 `requestId`；未知状态不自动重发。已取得上游 task ID 时可继续只查；当前登录凭证没有按 requestId 查询的伙伴接口，提交响应丢失且没有 task ID 时保留 unknown 和原请求标识，提示联系管理员。历史伙伴任务仍可在伙伴会话有效时使用 `GET /api/partner/tone/v1/tasks?idempotency_key=<requestId>` 只查。本地明确未创建任务的响应携带匹配的 `requestId` 和 `taskNotCreated: true`。

现有上游的 `sourceUploads`、作品引用和按请求 ID 查询需要伙伴会话；登录凭证链路不能直接使用这些接口。因此新音乐任务暂不开放上传音频、作品来源和 B站来源，也不会删除已保存的来源收据。伙伴来源实现保留工程权限、素材、大小、有效期和幂等校验，以供原任务维护或后续上游提供用户态接口时接入。

同身份显式接管须重新校验身份与工程权限；涉及旧 relay 时先核销或确认旧任务令牌已过期，不重放付费提交。结果按 clip 关联音频及可选封面，并保留其他产物；上游成功但必需音频、引用产物或文本缺失时返回 `E_RESULT_MISSING` 和 `upstreamTerminal: true`，不能当成完整结果或临时查询故障。真实伙伴生成、多产物与恢复链路尚未实测。

`lyrics` 和 `boost_style` 不初始化媒体存储；其他音乐操作在调用生成服务前创建输出目标，并在失败时回滚本次输出。音乐客户端与旧媒体客户端分别使用独立传输接口；音乐提交和状态查询始终使用调用方持久化的 requestId。音乐查询连续失败 90 秒或本地等待被中止时不发送远端取消，后续可继续查询原任务；主动停止由任务层定义。上游标记成功但文本为空时返回 `E_RESULT_MISSING` 和 `upstreamTerminal: true`，不作为临时查询故障重试。

### 网易云歌词服务（本机接口）

网易云取词默认关闭，受信环境变量 `CODA_SIFENG_ENABLED=1` 与 `CODA_NETEASE_API_BASE` 必须同时配置。基址仅允许 HTTPS；本机调试允许 loopback HTTP。页面不能提交基址。`GET /api/ai/music/search` 接受 `directory` 和 `q`，`POST /api/ai/music/prepare` 接受 `directory` 和 `songId`；两者要求同源本机工作区请求，联网前校验工程绑定与当前设备账号。歌曲名缓存按站点及账号隔离、仅在进程内有界保存。功能关闭返回 501，参数错误 400，无歌词 404，上游失败或响应无效 502；不返回上游错误正文。桌面节点与线上 Web 音乐面板均已接入网易云对话框，分别经宿主请求和云端路由访问；司凤功能配置尚未就绪时不提交，日文读音字典加载失败可重试并保留待处理状态。B站音频入口受部署开关、司凤、来源上传和兼容模型能力共同控制。

最终 `build/server` 的本地 HTTP 实测：音乐配置默认关闭与显式开启均返回 200、配置值分别为 false 和 true；三个词典文件均返回 200，非法词典名返回 400。网易云 search 和 prepare 请求缺少工作区请求头时均返回 403，未调用上游；这不证明真实第三方取词或登录链路通过。

### 词元树受理验证（2026-10-27）

| 模型 | 接口与协议 | 请求字段 | 依据 |
| --- | --- | --- | --- |
| `deepseek-v4.1-flash` | `POST /v1/chat/completions`，`openaiChatCompletions` | `model`、`messages` | 文本接口探测；`glm-5.3-flash` 在 `AITREEZ｜GO` 外分组，探测令牌返回 503 `model_not_found` |
| `MiniMax-H3-768P` / `MiniMax-H3-2K` / `MiniMax-H3` | `POST /v1/videos` + `GET /v1/videos/:task_id` + `GET /v1/tasks/:task_id/artifacts`，`newApiVideoAsync`（`openai_video` 宿主协议） | `model`、`prompt`、`duration`、`resolution`、`first_frame_image`、`last_frame_image` | `上游合作站点` 的 `contrib/video-plugins/video-ltg-h3/plugin.js` 及 `pkg/jsplugin/routing.go`；`grok-imagine-video*` 当前不在站点 `/api/pricing` 目录中，已从默认目录移除 |
| `music-v6-generate-2` | `POST /music/v1/tasks` + `GET /music/v1/tasks/:task_id` + `GET /music/v1/tasks/:task_id/artifacts`，`newApiMusicAsync` | `model`、`prompt` | `上游合作站点` 的 `contrib/music-plugins/music-ttapi/plugin.js` 及线上实测响应；`/v1/audio/speech` 与 `/v1/chat/completions` 返回 503 `model_not_found`；`music-speech-2` 不在探测令牌 `/v1/models` 列表中，已从默认目录移除 |

- **已验证：** `aiContextSchema` 中 128 个含下划线的工具名通过校验；`music-v6-generate-2` 原生异步任务提交、状态轮询、`/artifacts` 解析，以及免鉴权 `content_url` 音频下载和 MIME 嗅探（`audio/mpeg`）；`MiniMax-H3-768P` 经 `/v1/video/generations` 被站点受理并进入上游转发；上游 HTTP 4xx（非 429，例如 400/402）明确拒绝时，`aiRequests` 与 `tasks` 均记为 `failed`、保留脱敏原因并完成内部令牌撤销。
- **未验证：** `MiniMax-H3-768P` 上游渠道当时返回 502，重试耗尽后返回 500 `get_channel_failed`；视频最终 200 成功结果的下载解析仅对照 `上游合作站点` 源码核对，未经真实 200 视频文件响应验证。桌面端提供的 `sk-***` 是转发令牌，并非 `UserAuth` 系统访问令牌或交互式 Turnstile 会话，因此未验证桌面端完整登录链路；`createApp()` 完整链路以本机临时目录实测验证。
