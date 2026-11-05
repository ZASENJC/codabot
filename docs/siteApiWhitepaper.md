# 站点接口规范白皮书（v1）

> 状态：目标接口契约，日期为 2026-10-24。本文交给用户站点维护方适配，不表示站点当前已经实现这些接口。
> 架构约束见[视频生产 SaaS 顶层架构与工程规则](./videoSaasArchitecture.md)。本文按每个站点独立适用；当前身份与权益阶段以[双 NewAPI 站点身份与权益设计](./archive/dualSiteIdentityDesign.md)为准，本地账号、管理员和计费规范后续另行设计。

## 1. 目的与角色

本规范定义单个用户站点向视频生产工具提供的账号、权益和模型 API。该站点同时承担通常所称的主站与中转站职责。工具固定接入两个互相独立的站点实例（`siteA`、`siteB`），本文对每个站点分别适用；两站之间不做账号合并、令牌交换、额度共享或故障转移。

```text
网页 / 桌面 → 工具 SaaS 服务端 → 当前登录站点的 API
```

- 浏览器和桌面不直接调用站点模型 API，不持有站点访问令牌或内部模型令牌。
- 工具 SaaS 服务端保存自己的工程、任务和 S3 素材；站点无需实现这些工具内部接口。
- 站点负责其自身的登录/OAuth、用户身份、套餐、额度、支付、模型调用、任务和计量。站点用户级访问凭据用于身份、权益与内部令牌管理；实际模型调用只在工具服务端按任务创建限单模型、最长 60 分钟、可撤销的内部令牌，不能用于另一个站点。
- 官方中转站不属于本规范，也不得作为本规范的兼容或回退目标。

文中“必须”表示验收要求，“应”表示无特殊理由须遵守，“可”表示可选能力。站点已有等价接口时可在工具适配层映射，但不得改变本文的归属、安全和幂等语义。

**目标接口与官方能力的区分：**本文 `/v1/account/*`、`/v1/tasks*`、`/v1/price` 等是交给站点维护方的目标契约，不声称 NewAPI 官方已经实现。当前 NewAPI 适配实际使用的官方能力是 `/api/user/self`、`/api/user/models`、`POST /api/token/`、`GET /api/token/search`、`POST /api/token/:id/key`、`DELETE /api/token/:id`，以及 `/v1/chat/completions`、`/v1/embeddings`（网关原样转发文本向量请求，2026-11-05 尚未在真实站点跑通）、`/v1/images/generations`、`/v1/video/generations`（含 `/{task_id}` 查询）和 `/v1/audio/speech`。目标接口是否可用必须按真实站点验证，不能由本文或 NewAPI 的名称相似推断。

## 2. 基本约定

### 2.1 地址与传输

- `{siteOrigin}` 表示站点 HTTPS 根地址，例如 `https://api.example.com`；示例值不是实际配置。
- 本规范版本化路径前缀为 `{siteOrigin}/v1`。
- 生产必须使用 HTTPS。API 不跟随重定向，不在 URL 中放置令牌或密钥。
- JSON 使用 UTF-8；未明确说明时请求与响应均为 `application/json`。
- 时间戳统一为 Unix 毫秒整数；金额、额度和计价数量使用十进制字符串，不使用浮点金额。
- `requestId` 使用 UUID；`taskId`、`modelId` 和 `subject` 为 1 到 256 个字符的字符串。

### 2.2 认证请求头

```http
Authorization: Bearer <siteUserAccessToken>
Accept: application/json
Content-Type: application/json
Idempotency-Key: <requestId>
```

- 身份、权益与内部令牌管理使用当前用户 Access Token，不接受全站管理令牌。实际模型调用使用工具服务端按任务创建的限模型、60 分钟内、可撤销内部令牌；页面与桌面不持有两类凭据。
- 所有会创建模型调用或费用的 POST 必须携带 `Idempotency-Key`；安全查询 GET 不需要。
- 模型 API 不依赖浏览器 Cookie，不接受同时混入 Cookie 与 Bearer 的歧义请求。
- 每次响应应返回 `X-Request-Id` 作为站点追踪标识；它与客户端幂等 `requestId` 不是同一个值。

内部令牌必须使用唯一任务名，启用状态、严格单模型、非无限额度、正剩余额度、禁止跨组重试，且不允许借令牌查询其他用户额度；有效期最长 60 分钟。站点必须支持创建、按全名查找、读取完整 key 和撤销，撤销结果不明时不得伪报成功。工具只在服务端保存完整 key，结束、失败、中止和退出都进入撤销流程；签发或撤销结果不明时保留待核实记录，不自动重发付费请求。

### 2.3 错误结构

所有错误，包括 OpenAI 兼容接口的错误，至少包含：

```json
{
  "error": {
    "code": "quota_exhausted",
    "message": "当前套餐额度不足",
    "requestId": "01JEXAMPLEREQUESTID",
    "retryable": false
  }
}
```

`message` 用于可读诊断，客户端逻辑只依赖 `error.code` 和 HTTP 状态。响应不得包含访问令牌、签名 URL、上游密钥或内部堆栈。

## 3. 身份与会话

### 3.1 登录边界

站点继续负责既有注册、登录、双重验证和 OAuth 页面。工具不分别实现第三方 Google、GitHub 等 OAuth，也不接收站点以外的用户身份声明。

站点须让工具身份适配器完成以下操作：

1. 通过站点既有登录/OAuth 流程获得用户级访问令牌及可选刷新令牌。
2. 验证令牌并取得稳定用户资料。
3. 刷新即将过期的令牌，处理明确失效与撤销。
4. 退出时撤销站点会话；撤销结果未知时不得向用户虚构成功。

工具首版可复用当前 `IdentityProvider` 契约和已有站点登录适配。站点尚未提供其中任一能力时，应优先补齐下列标准接口，而不是让工具保存用户密码或共享管理密钥。

### 3.2 当前用户

`GET /v1/account/me`

成功 `200`：

```json
{
  "issuer": "https://api.example.com",
  "subject": "user-stable-id",
  "username": "creator",
  "displayName": "创作者",
  "status": "active",
  "expiresAt": 1792800000000
}
```

规则：

- `issuer + subject` 是工具用户归属主键，必须来自已认证记录。
- `subject` 不得随用户名、邮箱或显示名修改而改变，不得回收分配给其他用户。
- `status` 为 `active`、`expired` 或 `disabled`。
- 无效或撤销令牌返回 `401`，不得用请求参数中的用户 ID 替代令牌鉴权。

### 3.3 刷新与退出

站点已有等价协议时可沿用；需要补齐时采用：

- `POST /v1/auth/refresh`：请求 `{ "refreshToken": "..." }`，返回新的 `accessToken`、可选轮换后的 `refreshToken`、`expiresAt` 和可选 `refreshExpiresAt`。
- `POST /v1/auth/logout`：使用当前 Bearer，并可携带 `{ "refreshToken": "..." }` 同时撤销刷新会话。
- 刷新令牌轮换后，旧令牌必须失效；明确撤销后的访问令牌不得继续通过 `/account/me`。
- 刷新或撤销网络结果未知时使用可区分错误，不得返回伪造的新会话。

## 4. 用户权益与商业链路

`GET /v1/account/entitlement`

成功 `200`：

```json
{
  "status": "active",
  "plan": {
    "code": "personal",
    "name": "个人版"
  },
  "modelIds": ["text-model", "image-model", "video-model"],
  "quota": {
    "unit": "credit",
    "remaining": "25.50",
    "resetAt": 1792800000000
  },
  "manageUrl": "https://api.example.com/account/plan",
  "rechargeUrl": "https://api.example.com/account/recharge"
}
```

规则：

- `modelIds` 是当前账号允许使用的模型白名单；空数组表示没有可用模型，不表示全部开放。
- `quota` 可为 `null`，表示站点不提供可展示的剩余量，不表示无限额度。
- `manageUrl` 和 `rechargeUrl` 必须为站点允许的 HTTPS 页面，工具只跳转，不重新实现支付。
- 此接口用于展示和提交前预检；模型调用的最终权限、计量和扣费仍由站点执行。
- 套餐变化后，`/account/me` 不得因此改变 `subject`；模型目录与权益须在合理缓存周期内一致。

## 5. 模型目录与能力声明

`GET /v1/models`

> 使用范围：本节描述交给用户站点维护方实现的目标契约，面向 `sk-` 调用令牌路径，用于后续媒体能力声明。当前身份与权益阶段不调用该路径读取登录用户的可用模型：NewAPI 官方的 `/v1/models` 只接受 `sk-` 令牌，登录用户 Access Token 会被拒绝。当前实际使用的是 `GET /api/user/models`（用户 Access Token），只返回模型 ID 字符串数组，见 [NewAPI 接入契约](./newApiIntegration.md#5-模型目录)。

成功 `200`：

```json
{
  "data": [
    {
      "id": "video-model",
      "object": "model",
      "type": "video",
      "label": "视频模型",
      "protocol": "site-media-v1",
      "capabilities": {
        "modes": ["text", "startFrameOptional"],
        "durationResolutionMap": [
          { "duration": [5, 10], "resolution": ["720p", "1080p"] }
        ],
        "audio": "optional",
        "referenceLimits": { "image": 9, "video": 3, "audio": 3 },
        "supportsPrice": true
      }
    }
  ]
}
```

通用字段：

| 字段 | 规则 |
| --- | --- |
| `id` | 必填，稳定模型 ID，调用时原样传入 `model` |
| `type` | `text`、`image`、`video`、`audio` |
| `label` | 用户可见名称 |
| `protocol` | 文本为 `openai-chat-completions-v1`，媒体为 `site-media-v1` |
| `capabilities` | 按模型声明实际能力；缺失表示不支持，不得按默认值强行补齐 |
| `deprecated` | 可选布尔值；弃用模型不可用于新任务 |
| `sunsetAt` | 可选毫秒时间戳，表示计划停止服务时间 |

能力字段复用项目现有语义：

- 文本：`streaming`、`toolCalls` 为布尔值，`contextWindow`、`maxOutputTokens` 为正整数；可选 `reasoningLevels` 为支持的思考强度数组（`off`/`minimal`/`low`/`medium`/`high`/`xhigh`/`max`/`ultra`，不重复；只有 `off` 表示不支持思考）。SSO 后台在文本模型 specs 里填写，自定义供应商在模型配置里填写；不填时自动回退，见 `docs/botMode.md` 的输入框说明。
- 图片：`modes` 为 `text`、`singleImage`、`multiReference` 的数组；`imageSizes`、`imageRatios`、`qualities`、`outputFormats` 为字符串数组；`maxReferences` 为非负整数；`supportsMask` 为布尔值。
- 视频：`modes` 为字符串或引用声明数组；`durationResolutionMap` 为 `{ duration: number[], resolution: string[] }[]`；`audio` 为布尔值或 `optional`；`watermark` 为布尔值。
- 音频：`voices` 为 `{ title: string, voice: string }[]`，`formats`、`sampleRates` 为字符串或正整数数组。
- 图片、视频和音频的 `referenceLimits` 均为 `{ image?: number, video?: number, audio?: number }`，数量为非负整数，缺省为 0。
- 通用：`supportsPrice` 为布尔值，表示是否支持第 12 节的只读估价。

首版目录最多返回 1000 个当前可用模型，不分页。工具再与 `/account/entitlement` 的 `modelIds` 求交集。站点不得返回当前令牌无权调用的模型并宣称可用。

## 6. 媒体输入共同格式

图片、视频和音频请求中的引用使用：

```json
{
  "type": "url",
  "url": "https://objects.example.com/signed-reference",
  "mimeType": "image/png",
  "name": "reference.png"
}
```

或：

```json
{
  "type": "base64",
  "data": "iVBORw0KGgo...",
  "mimeType": "image/png",
  "name": "reference.png"
}
```

规则：

- `url` 必须为 HTTPS；站点在接收后自行验证来源、类型、大小和拉取超时，禁止内网地址与重定向逃逸。
- 工具的签名引用地址有效期为 10 分钟。站点必须在失效前完成素材拉取或私有暂存，任务排队后不得继续依赖该地址。
- 单个 base64 引用解码后不得超过 10 MB；更大的素材必须使用 URL。单次 JSON 请求体不得超过 20 MB。
- `mimeType` 必须与实际内容一致；扩展名和声明均不能代替内容检测。
- 每类引用数组最多 64 项，模型可声明更低上限。`prompt` 最长 100000 字符。
- 不支持的字段或组合必须返回 `unsupported_parameter`，不能静默忽略后继续计费。
- 站点不得要求工具提供桌面绝对路径、S3 访问密钥或长期公开素材地址。

## 7. 文本与 Agent 推理

### 7.1 接口

`POST /v1/chat/completions`

成功响应遵循 OpenAI Chat Completions 结构。首版必须支持：

- `model`、`messages`、`stream`、`max_tokens`。
- `system`、`user`、`assistant`、`tool` 消息角色。
- `tools`、`tool_choice`，以及响应中的 `tool_calls`。
- `stream: false` 的完整 JSON 响应。
- `stream: true` 的 SSE，包含文本 delta、工具调用 delta、结束事件和 `usage`。
- `usage.prompt_tokens`、`usage.completion_tokens`、`usage.total_tokens`。

非流式示例：

```json
{
  "model": "text-model",
  "messages": [
    { "role": "system", "content": "你是视频创作助手" },
    { "role": "user", "content": "整理一个五镜头短片方案" }
  ],
  "stream": false,
  "max_tokens": 4096
}
```

工具调用由工具客户端或桌面宿主执行，站点只负责模型推理，不能直接执行桌面本地工具。

### 7.2 安全与恢复

- 工具禁用 SDK 自动重试；站点不得把客户端网络重试当成新调用重复扣费。
- 非流式请求必须实现第 11 节的幂等规则，重复请求返回原结果。
- 流式请求同样携带幂等键；站点对重复键返回 `409` 和 `duplicate_request`，不得重放流或再次计费。需要新生成时由用户明确操作并使用新 `requestId`。
- 流式请求一旦开始输出，中断不能伪装成完整成功；工具保留原请求及已接收内容并标记结果待确认。
- 站点应返回可追踪的请求 ID 和已发生用量，不能把超时统一描述为“未扣费”。
- 站点可以在内部适配其他模型协议，但对工具只暴露本节的统一 Profile。

## 8. 图片生成

`POST /v1/images/generations`

请求字段：

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `model` | 是 | 图片模型 ID |
| `prompt` | 是 | 非空提示词，最长 100000 字符 |
| `images` | 否 | 单图或多图引用 |
| `mask` | 否 | 遮罩图片，仅模型声明支持时使用 |
| `n` | 否 | 生成数量，受模型上限约束 |
| `ratio` | 否 | 如 `16:9` |
| `size` | 否 | 如 `1K`、`2K` 或模型声明的尺寸 |
| `quality` | 否 | 模型声明的画质档位 |
| `outputFormat` | 否 | 模型声明的编码格式 |

成功 `202` 返回第 10 节的任务受理结构。站点可在内部同步执行，但对工具仍返回统一任务，不把长时间生成绑定在一次 HTTP 连接上。

## 9. 视频与音频生成

### 9.1 视频

`POST /v1/videos/generations`

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `model` | 是 | 视频模型 ID |
| `prompt` | 是 | 非空提示词 |
| `mode` | 否 | `text`、`singleImage`、`startEndRequired`、`endFrameOptional`、`startFrameOptional` 或引用声明数组 |
| `images` | 否 | 图片引用数组 |
| `videos` | 否 | 视频引用数组 |
| `audios` | 否 | 音频引用数组 |
| `firstFrame`、`lastFrame` | 否 | 独立首尾帧图片 |
| `duration` | 否 | 正数秒，接口绝对上限 3600，模型可更严格 |
| `ratio` | 否 | 画面比例 |
| `resolution` | 否 | 模型声明的档位 |
| `generateAudio` | 否 | 是否生成音频 |
| `watermark` | 否 | 仅模型声明支持时使用 |

成功 `202` 返回任务受理结构。引用模式与实际素材数量不一致时返回 `400` 或 `422`，不得自动改成另一种计费模式。

### 9.2 音频

`POST /v1/audio/generations`

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `model` | 是 | 音频模型 ID |
| `text` | 条件必填 | 待朗读文本；`text` 与 `prompt` 至少一项非空 |
| `prompt` | 条件必填 | 音频创作或风格提示词 |
| `audios` | 否 | 音频引用，可附带该段准确转写 `text` |
| `images` | 否 | 模型允许时的参考图片 |
| `voice` | 否 | 模型目录声明的音色 ID |
| `speed` | 否 | 正数语速倍率，1 为原速 |
| `volume` | 否 | dB 增益，0 为原始音量 |
| `pitch` | 否 | 半音偏移，0 为原始音调 |
| `emotion` | 否 | 模型支持的情绪标识 |
| `language` | 否 | 如 `zh-CN`、`en`、`yue` |
| `normalizeText` | 否 | 是否规范化数字等文本读法 |
| `format` | 否 | `mp3`、`wav`、`pcm`、`flac`、`opus` 或模型声明值 |
| `sampleRate` | 否 | 正整数 Hz |
| `bitrateKbps` | 否 | 正整数 kbps，仅适用于支持码率的格式 |

成功 `202` 返回任务受理结构。模型不支持某项参数时必须拒绝，不得忽略音色、语言或格式后按其他配置收费。

## 10. 异步任务与结果

### 10.1 受理结构

所有媒体生成成功受理返回 `202`：

```json
{
  "taskId": "site-task-id",
  "requestId": "8b57e46c-980f-4f0f-a692-98b1eb70de09",
  "status": "queued",
  "createdAt": 1792800000000
}
```

- `taskId` 是站点主生成任务 ID，不得用参考素材上传等辅助任务 ID 代替。
- `requestId` 必须等于本次 `Idempotency-Key`。
- `status` 为 `queued`、`running`、`succeeded`、`failed`、`cancelled` 或 `unknown`。

### 10.2 查询

- `GET /v1/tasks/{taskId}`：按站点任务 ID 查询。
- `GET /v1/tasks?requestId={uuid}`：按当前用户的原幂等标识回查，用于提交响应丢失后的恢复。
- 两个接口都只能访问当前令牌用户的任务，跨用户返回 `404`。

任务结构：

```json
{
  "taskId": "site-task-id",
  "requestId": "8b57e46c-980f-4f0f-a692-98b1eb70de09",
  "status": "succeeded",
  "result": {
    "assets": [
      {
        "mediaType": "video",
        "mimeType": "video/mp4",
        "name": "result.mp4",
        "sizeBytes": 10485760,
        "sha256": "optional-lowercase-hex",
        "url": "https://api.example.com/result/signed-url"
      }
    ]
  },
  "usage": {
    "amount": "0.12",
    "unit": "credit"
  },
  "createdAt": 1792800000000,
  "updatedAt": 1792800001000
}
```

规则：

- 结果 URL 必须为站点或工具允许资源 Origin 的 HTTPS 地址，不跟随到未授权主机。
- 结果 URL 失效后可再次查询任务获取新地址；站点结果字节至少保留到成功后 24 小时，工具成功保存到自己的 S3 后不再依赖站点副本。
- 单个结果不得超过工具当前媒体类型的接收上限；超限须返回明确错误，不能静默截断。
- `usage` 可包含 token、时长或其他计量字段；有金额或额度时必须使用十进制字符串和明确 `unit`。
- 任务及幂等回查记录至少保留 30 天，历史记录查询不得创建新任务或再次扣费。

### 10.3 取消

`POST /v1/tasks/{taskId}/cancel`

- 尚未开始上游调用的任务可取消为 `cancelled`。
- 已调用上游的任务若无法可靠撤销，返回 `409` 或保持 `unknown`，不得虚假承诺取消和退款。
- 取消接口具有幂等性，重复取消同一终态任务返回当前状态。

## 11. 幂等与重试

除第 7.2 节流式请求的专用重复规则外，所有创建费用的请求遵循：

1. 站点以“用户 + Idempotency-Key”在所有模型调用接口间全局定位原请求，并保存包含方法、路由和正文的请求摘要。
2. 相同用户、相同标识且方法、路由和正文均相同，返回原任务或原结果，不再次调用模型、不再次扣费。
3. 相同标识用于不同方法、路由或正文时返回 `409` 和 `idempotency_conflict`，因此 `requestId` 也能在所有媒体接口间唯一回查。
4. 已结束请求也不得因客户端重复提交而重新执行。
5. 工具在收到明确“未跨过调用边界”的失败前不自动重发 POST；提交响应丢失时先按 `requestId` 回查。
6. GET 查询可在超时后保守重试；重试不得改变任务状态。
7. SDK、网关和站点内部重试必须共享同一幂等键，不能每层各生成新标识。

## 12. 只读估价与额度

支持估价的模型实现：

`POST /v1/price`

请求包含 `type`、`model` 和对应生成参数；参考素材只传元信息，不传 URL、base64 或文件内容：

```json
{
  "type": "video",
  "model": "video-model",
  "prompt": "示例",
  "duration": 5,
  "resolution": "720p",
  "videos": [
    { "mimeType": "video/mp4", "sizeBytes": 1024000, "duration": 3, "frameRate": 25 }
  ]
}
```

成功 `200`：

```json
{
  "price": "0.12 credit",
  "tips": "以实际扣费为准"
}
```

无法估价时返回 `200` 且 `price: null`、`tips` 为空字符串。估价不得创建任务、占用素材或扣费。

额度不足返回 `quota_exhausted`，套餐失效返回 `plan_required`，模型未授权返回 `model_not_allowed`。这些错误不得被映射成可自动重试的限流。

## 13. 状态码与机器错误

| HTTP | `error.code` 示例 | 语义 |
| --- | --- | --- |
| 400 | `invalid_request` |  JSON、字段或引用格式错误 |
| 401 | `authentication_required`、`token_expired` | 未认证、令牌失效或撤销 |
| 403 | `account_disabled`、`plan_required`、`model_not_allowed` | 账号、套餐或模型无权限 |
| 404 | `not_found` | 当前用户下资源不存在，避免泄露他人资源 |
| 409 | `idempotency_conflict`、`duplicate_request`、`invalid_task_state` | 幂等冲突、流式重复请求或任务状态不允许操作 |
| 413 | `payload_too_large`、`media_too_large` | 请求或媒体超过上限 |
| 415 | `unsupported_media_type` | 媒体类型不支持或声明与内容不符 |
| 422 | `unsupported_parameter`、`invalid_reference_mode` | 模型不支持参数组合 |
| 429 | `rate_limited`、`quota_exhausted` | 请求限流或额度不足，二者不得混用 |
| 500 | `upstream_failed` | 已确认失败，是否可重试由 `retryable` 表示 |
| 503 | `temporarily_unavailable`、`upstream_unknown` | 暂时不可用或结果待确认 |

`rate_limited` 应返回 `Retry-After`。`quota_exhausted`、`plan_required` 和 `model_not_allowed` 不得诱导客户端自动重试。

## 14. 安全、隐私与资源限制

- 站点只签发用户级最小权限令牌，工具不得使用全站管理 Key 代替所有用户。
- 访问令牌和刷新令牌只在工具服务端加密保存，日志不得记录 Authorization、Cookie、签名 URL 和完整敏感正文。
- 模型 API 不接受工具客户端传入的任意上游 URL、供应商 ID、角色或用户 ID。
- 拉取引用和结果时双方都必须限制重定向、响应大小、超时和允许来源，防止 SSRF 与内存耗尽。
- 站点在受理前验证模型权益；后台执行前还应重新确认账号和套餐仍有效。
- 工具负责 S3 上传与配额校验，站点无需也不能索取工具 S3 长期密钥；模型引用只使用单个对象的短时下载签名。
- API 响应使用 `Cache-Control: no-store`；公开静态模型资源如需缓存必须另行定义，不能缓存用户私有响应。

## 15. 版本与兼容规则

- 当前契约为 `/v1`。破坏字段含义、状态语义、鉴权或幂等行为必须升级主版本。
- 新增可选响应字段不属于破坏变更，接收方应忽略未知可选字段。
- 新增必填请求字段、删除字段、改变模型 ID 含义或把无权限改成有权限均属于破坏变更。
- 模型能力必须通过目录声明，不得仅按模型名称在客户端硬编码分支。
- 不支持的参数必须显式拒绝，不能为了“兼容”静默降级并产生不同费用。
- 历史供应商协议只作为字段语义参考，不构成对用户站点以外的运行时兼容要求。

## 16. 站点适配验收清单

以下使用隔离的真实站点账号、真实 API 和受控素材完成，不用 mock 结果代替：

- 登录、刷新、退出、撤销后的身份行为正确，`subject` 稳定。
- 不同用户的权益、模型目录和任务严格隔离。
- 文本非流式、SSE、工具调用和 usage 符合协议。
- 已开放的图片、视频、音频分别完成最小真实调用；未开放的类型明确拒绝。
- URL 与 base64 引用、类型不符、超限、过期签名和非法来源均被正确处理。
- 相同幂等键与正文只产生一次任务和一次费用；不同正文返回 409。
- 提交响应丢失后能按 `requestId` 找回原任务，不能找回时保持待确认而非自动重提。
- 排队取消、运行取消、失败、成功和结果 URL 刷新行为符合本文。
- 额度不足、套餐失效、模型无权限和限流返回可区分错误。
- 结果内容、MIME、大小和用量回执一致，工具保存到自己的 S3 后可独立读取。
- 付费验收须事先获得明确授权，使用受控账号和最低成本参数；未执行的媒体类型如实标记未验证。

## 17. 与现有代码的协议来源映射

白皮书字段优先来自当前已解耦协议，而不是重新发明模型能力体系：

| 现有位置 | 可复用内容 |
| --- | --- |
| `packages/providers/types.d.ts` | 媒体输入和图片/视频/音频参数，不含动态供应商、余额或估价运行时 |
| `packages/media/src/types.ts` | 纯 `modelId` 媒体请求、结果、存储与资源引用 |
| `packages/media/src/validation.ts` | 路径隔离、参数边界、引用数量和时长限制 |
| `packages/providers/src/media/newApi.ts` | NewAPI 图片/视频/音频协议、主任务 ID、只查恢复和响应边界 |
| `packages/providers/src/chat.ts` | OpenAI Chat Completions 调用、禁用自动重试和响应边界 |
| `packages/identity/src/types.ts` | 稳定身份、访问/刷新凭据、内部令牌与身份适配契约 |

复用这些成果不等于保留原供应商、官方地址、用户 Key 或多供应商运行时。最终工具为固定双站点分别装配同一内置 NewAPI 协议，公开请求只使用 `modelId`。
