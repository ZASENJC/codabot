# 视频与音频固定通用端口及独立兼容层规范

本文定义 Coda Bot 视频与音频固定通用端口及独立兼容层模块 `@coda/providers/compat`（位于 `packages/providers/src/compat/`，桌面 Rust 宿主在 `crates/codaRuntime/src/media/` 按同一规则对照实现）的架构契约与官方端口映射表。未执行的真实付费调用不在本文中标为已实测。

## 1. 架构定位与职责边界

四层架构依次为：**在线网关鉴权层（外部服务） → 本项目固定通用端口层（`fixedCanonicalPorts`） → 独立兼容层模块 `@coda/providers/compat` → 上游官方端口层**。兼容层负责上游地址解析、请求结构转换、上游鉴权注入、响应校验、状态映射和产物归一，不负责用户身份会话、S3 素材持久化或工作台节点 UI。

- **在线模式（经模型网关）**：客户端的在线生成一律调用在线 `/v1` 网关（见[在线网关](./rules/identity.md#在线网关)），不持有站点会话或上游 Key，也不直连上游站点；模型目录消费经 `modelCatalogEntrySchema` 校验的声明，视频参数预检与请求组装复用 `videoChannels/` 适配器（Rust 侧镜像为 `crates/codaRuntime/src/media/videoChannels.rs`，登记规则见[兼容层适配器登记](./rules/identity.md#兼容层适配器登记)），生成产物由桌面下载到本地工作区 `assets/generated/` 并登记 `.coda.json`。[独立 Web 画布](../apps/web/readme.md) 的同源服务以 `mode: "site"` 访问账号模型网关，使用统一的图片、音乐创作和视频通道适配器，结果由浏览器保存。桌面端从 `/v1/models` 读取类型为 `image`、`video` 与 `audio`（含协议为 `newApiMusicAsync` 且音乐能力有效的条目）的账号模型。视频按目录选择统一端点，显式声明的时长、分辨率和比例参与预检。按请求编号续查时核对原模型及任务绑定。画布音乐按操作筛选，提交时核对账号、租户与工程绑定，通过 `/v1/music/tasks` 提交和查询，下载前校验任务与来源白名单。画布区分音乐参数拒绝和无详情的 502，精简排除风格仅作建议，不截断输入，也不据此判定未扣费或重发。关联站点账号的媒体模型以 `linked:` 开头，提交时还原成站点自己的条目编号，任务、音源和下载授权都归那个账号，见[图片、视频、语音和音乐](./unifiedAccountPlan.md#图片视频语音和音乐)。
- **离线自定义 Provider 模式（`mode: "custom"`，桌面端已开放）**：兼容层 `CompatAuthContext` 原生支持传入 `{ mode: "custom", baseUrl, apiKey, endpointStyle, vendor }`。桌面端在任何登录状态下（未登录、已登录、断网、网关故障）都可直接使用已启用的自定义供应商。模型目录先列账号模型，再追加全部自定义模型；自定义模型的目录标识为 `custom:<供应商 ID>:<上游模型 ID>`（`@coda/contracts/customModel`），与网关模型 ID 互不重叠，同名模型并列显示、互不顶替，选中即决定路由与计费来源，网关故障时不会静默切换。选中自定义模型时只读本机供应商配置，不读取账号会话、不请求网关，也不受工程绑定限制；发往供应商的请求使用上游模型 ID，界面与图标也只显示上游模型 ID。旧媒体任务记录的是上游模型 ID，凭任务保存的 `customProviderId` 恢复。图片、视频、语音与音乐统一走同一媒体提交与任务流程；音频模型带音乐能力档案（`@coda/music`）时按音乐任务执行，否则按语音处理。自定义模型 ID 上限 256 字符，不能含逗号或空白（`crates/codaCore/src/offlineProviders.rs` 的 `validateModel`）。

「设置 → 模型供应商」中新建与编辑自定义供应商在宽 560 的工作窗中进行（手机为底部弹层）：「连接」区是名称、接口协议（下方说明所选协议的行为）、Base URL 与 API Key；「模型」区可手动添加，也可点击「获取模型」在带搜索与全选的勾选弹窗中拉取并静默补全上下文窗口与思考程度，已选模型可在行内改类型（仅文本协议下固定为文本：主人主动切换到文本协议时统一改为文本，编辑回填已有配置时保留原分类）并支持经 `/api/desktop/providers/testModel` 执行单模型或批量连通测试。「获取模型」与连通测试的探测请求会携带 API Key，公网地址必须使用 `https`（`http` 直接返回 400），本机与内网服务仍可使用 `http`。供应商未填 API Key 时，拉取模型列表、Agent 对话（OpenAI 兼容与 Anthropic Messages）与媒体请求都不带 `Authorization` / `x-api-key` 头；需要 Key 的上游会直接拒绝（如 HTTP 401），不会收到占位凭据。

Magpie 也能反过来把 Coda Bot 当作自己的 Agent（Magpie 插件 `@magpie-community/agent-coda`，源码不在本仓库，已提交 [magpie-community/plugins#1060](https://github.com/magpie-community/plugins/pull/1060)，合并前用 `magpie plugin add <插件目录>` 按本地路径安装；Coda 侧从 `0.0.2-dev.7` 起带桥接）：在 Magpie 的 Agents 页连接 Coda Bot 后，Magpie 把本机网关地址、agent 令牌、模型目录和默认模型写入 `~/.coda/magpie.json`；断开时 Magpie 只还原它写过的键，文件原先没有这些键时留下空对象 `{}`（不删除文件），Coda 读到后视为未连接（`magpieOnly=1` 返回 `generation:"disconnected"`，文件不存在时为 `"missing"`）。插件只在网关是本机回环地址、且 `v1` 正是 `url` + `/v1` 时写文件，否则连接直接报错，规则与下文 Coda 的校验一致，改其中一边须同步另一边。桌面 Rust 宿主在 `crates/codaRuntime/src/desktop/reads/models.rs` 读取这个文件，并经 `crates/codaCore/src/modelProxy/` 的 `MagpieBridge` 校验：先找 `$CODA_BOT_HOME/magpie.json`，不存在时回退 `~/.coda/magpie.json`；不跟随符号链接打开，上限 2 MiB，要求 `gateway.version === 1`，且 `url` 与 `baseUrl` 是同源的回环地址，否则视为未连接。目录里的模型以保留供应商 `magpie` 的 `custom:magpie:<id>` 并入自定义模型列表，按各模型的 `nativeEndpoints` 选 Anthropic Messages、OpenAI Responses 或 Chat Completions 协议，只对这些请求加 `User-Agent: CodaBot/<版本>`（插件的 `ua` 是 `["codabot"]`，Magpie 取 UA 中 `/` 前的产品名转小写后做前缀匹配来归集用量，改 `MagpieBridge::fromCatalog`（`crates/codaCore/src/modelProxy/catalog.rs`）拼接的 `CodaBot` 前缀须同步改插件）；用户不能新建 ID 为 `magpie` 的自定义供应商，云端接力期间这些模型不列出也不能调用。

`GET /api/ai/models?magpieOnly=1` 只返回桥接状态（`connected`、`generation`、`defaultModel`、`models`），前端在窗口回到前台时据此增删 Magpie 模型，账号网关故障时也不残留，连接与断开都不用重启 Coda。连接期间，Magpie Agents 页为 Coda Bot 选的模型（文件里的 `defaultModel`）是 Coda 的有效默认模型（前端 `magpieDefaultModel`），优先于 `botLastModel` 但不写入它；宿主保存设置时也不让 `custom:magpie:*` 覆盖 `botLastModel`（`crates/codaRuntime/src/routes/settings/restricted.rs`）；这个默认模型不在目录里时不伪造能力，忽略并回退本地默认。显式选的 Magpie 模型在连接期间原样使用；断开或模型下架后，开场介绍经宿主 `resolveRunnableIntroModel`（`crates/codaRuntime/src/routes/bot/intro.rs`）依次回退到 `botLastModel`、当前目录里第一个可流式调用的模型，都没有时返回 400 提示重新连接 Magpie；普通对话回合直接选用已断开的 Magpie 模型会被宿主拒绝，不自动换模型。

## 2. 本项目固定通用端口规范（Canonical Fixed Ports）

以下为内部目标契约，任务标识不包含凭据，提交的 `requestId` 用于关联和幂等；实际幂等能力须由宿主和上游分别保证。所有响应均需验证结构，提交结果不明确时保留未知结果，不自动重发付费请求。

| 能力 | 方法与路径 | 契约 |
| --- | --- | --- |
| 图片提交（文生图） | `POST /v1/images/generations` | JSON 请求：`model`、`prompt`；可选 `n`、`size`、`quality`、`output_format`（`size` 是按所选档位与比例换算出的像素尺寸，见[图片尺寸登记](#图片尺寸登记)，不向接口透传非标准 `ratio`）；兼容数组或对象形 `data`、同条同时含 `url` 与 `b64_json`、单图拆分为 `url` 与 `b64_json` 两项、`revised_prompt` 附加项及 `data:image/*;base64,...` 内联地址，同时存在时优先使用 Base64 |
| 图片编辑（参考图/蒙版） | `POST /v1/images/edits` | `multipart/form-data` 请求：`model`、`prompt`；单张参考图用文件字段 `image`，多张参考图用 `image[]`（PNG/JPG/WebP 魔数校验并配对应文件扩展名），可选 PNG 蒙版 `mask`，以及可选 `n`、`size`、`quality`、`output_format`，`size` 的换算和响应解析与文生图一致 |
| 视频提交 | `POST /v1/video/generations` | `requestId`、`model`、`prompt`；可选 `duration`（秒）、`resolution`、`aspectRatio`、首尾帧及参考素材、音频选项；返回 `taskId` 和状态 |
| 视频查询 | `GET /v1/video/generations/:taskId` | 返回任务状态、可选进度和脱敏错误 |
| 视频产物 | `GET /v1/video/generations/:taskId/artifacts` | 返回 `artifacts` 数组；每项含稳定标识、`type: "video"`、MIME，以及受控的 URL 或内联字节引用，可附封面、时长和尺寸 |
| 视频取消 | `POST /v1/video/generations/:taskId/cancel` | 请求取消；上游不支持时明确返回不支持，不保证撤销费用 |
| 音频提交 | `POST /v1/audio/generations` | `requestId`、`model`、`kind: "music" \| "speech"`、`prompt`；语音可提供文本、音色和格式，音乐可提供歌词、风格、时长和参考素材；返回 `taskId` 和状态 |
| 音频查询 | `GET /v1/audio/generations/:taskId` | 返回任务状态、可选进度和脱敏错误 |
| 音频产物 | `GET /v1/audio/generations/:taskId/artifacts` | 返回文本及多曲目媒体产物数组；音轨含标识、MIME、受控 URL 或内联字节引用，可关联歌词、封面和曲目 ID |
| 音频取消 | `POST /v1/audio/generations/:taskId/cancel` | 与视频取消相同，上游不支持时明确返回不支持 |

状态统一为 `queued | running | succeeded | failed | cancelled`，未知或无法解析的上游状态不得猜成成功；同步响应可由兼容层归一为已完成任务，具体任务保存由宿主负责。URL 的下载、来源授权、大小和 MIME 校验由宿主执行；日志和对外错误不得泄露密钥或完整签名 URL。上游成功但所需媒体或文本缺失时不得返回完整成功。

### 按请求编号续查

提交后没有拿到任务编号时，客户端用原请求编号查网关，不重新提交。视频查 `/v1/requests/{requestId}`，音乐查 `/v1/music/requests/{requestId}`。Web 画布重启后只知道请求编号，音乐也先查前者。

| 网关答复 | 客户端处理 |
| --- | --- |
| 200，有任务编号 | 按任务编号续查 |
| 200，已结束却没有任务 | 提交没有成功，结束为失败。关联账号的注明是否扣费以站点账单为准 |
| 200，没结束也没有任务编号 | 先等，等不到仍为待确认。关联账号提交超过 10 分钟还是这样，说明中途断开，结束为失败并提示到站点核对 |
| 404 且 `X-Coda-No-Charge: true` | 没有提交过，也没有扣费。桌面结束为失败，Web 画布可沿用原编号重传 |
| 404 但没有这个标记 | 仍为待确认，不能当成没有提交 |
| 503 `request_pending`，音乐为 200 `pending` | 正在受理。等它登记完再续查，超时后仍为待确认 |
| 409 `source_changed` | 由另一个账号提交，可能已经扣费。保留待确认，不写未扣费，也不提供重传 |
| 音乐 409 `submission_rejected` | 站点没有受理，任务不会再出现。结束为失败，是否扣费以站点账单为准 |

### 图片尺寸登记

图片接口没有通用的比例字段。OpenAI 与火山方舟的接口都接受像素尺寸，[`imagePresets.json`](../packages/providers/src/compat/imagePresets.json) 按精确的上游模型 ID 登记可选的分辨率档位、比例和对应的像素尺寸。网页由 [TypeScript](../packages/providers/src/compat/imagePresets.ts) 读取，桌面和手机由 [Rust](../crates/codaRuntime/src/media/imagePresets.rs) 读取，用的是同一份文件。

- 模型目录没有声明时，可选项来自这份登记。提交文生图和图片编辑前，把档位与比例换算成 `size`。只给比例时用最低一档，只给档位时按 1:1，都不给时不发 `size`。
- Seedream 的尺寸以火山方舟的推荐表为准。GPT Image 按 OpenAI 的限制计算：边长是 16 的倍数，总像素在规定范围内，最宽到 3:1，所以没有 4:1。
- Seedream 1K 档的 3:2 与 2:3 不用推荐值，沿用 `1536x1024` 和 `1024x1536`，旧画布的出图尺寸不变。2:1 和 4:1 不在推荐表里，供全景图使用，按允许的像素范围取整。
- 没登记的型号只开放 1:1、3:2、2:3，对应 `1024x1024`、`1536x1024`、`1024x1536`。
- 新型号上线后在文件里补上它的 ID，旧 ID 保留。目前每个型号只登记了最低一档。
- 目录自己声明的尺寸或比例不在登记里时，尺寸原样提交，不附带比例。
- 桌面接受代理直接写出的已登记像素尺寸。[模型选择卡](../crates/codaRuntime/src/approval/media.rs)会换成对应的档位与比例再给主人确认。没登记的尺寸只按宽高比对应，用最低一档出图。

### B 站音源

[原生媒体插件](../crates/codaRuntime/src/builtinTools/mediaGeneration/operations.rs)通过 `resolveMusicBilibili` 解析 BV 号、av 号、视频页和短链，返回视频标识、分 P、标题与时长。`extractMusicBilibili` 按选定的公开分 P [提取音频](../crates/codaRuntime/src/builtinTools/mediaGeneration/bilibili.rs)，在内存中把单轨 AAC 重封装为 M4A，限制为 600 秒、20 MiB。

对话、MCP 和画布共用[音乐来源服务](../crates/codaRuntime/src/routes/music/service.rs)。C1 插件调用由[当前回合](../crates/codaRuntime/src/plugins/services/turn.rs)按实际动作和参数重新审批，提取时传递工程租约。新请求通过[账号模型目录](../crates/codaRuntime/src/media/tasks.rs)核对上传权益，目录过期时返回 503。

[上传服务](../crates/codaRuntime/src/routes/music/upload.rs)先在工程的 `.coda/musicUploads` 写入收据，再向 `/v1/music/sources` 提交。收据绑定请求标识、工程、账号、租户和视频分 P。音源给关联账号的模型用时，请求要带上那个 `modelId`，收据也记下它，上传和续查都用同一条关联。已有收据的同一请求只查网关，音源变更时拒绝复用标识。

## 3. 默认内置厂商与官方端口映射

下表是适配目标清单，具体字段和协议版本需在实现前核实；统一视频、音乐及网关兼容路径不应称为厂商官方原生接口。模型能力须显式登记，不能从名称推断。

| 家族与端口 | 请求、轮询和产物映射目标 |
| --- | --- |
| Seedance：火山方舟 `POST /api/v3/contents/generations/tasks`、`GET /api/v3/contents/generations/tasks/:taskId` | 由模型和文本/图片等 `content` 组成请求；读取任务 ID 与状态，成功后提取内容中的视频 URL。实际可用字段和内容类型按方舟版本确认。 |
| Seedance：网关兼容路径 `POST /volcengine/api/v3/contents/generations/tasks`、对应任务查询；统一视频 `POST /v1/videos` 或 `POST /v1/video/generations` | 按网关声明的协议映射模型、提示词、参考图、时长与分辨率；按网关提供的任务查询及产物端点获取 URL，不假设各部署路径一致。 |
| 海螺 Hailuo：MiniMax `POST /v1/video_generation`、`GET /v1/query/video_generation`、`GET /v1/files/retrieve` | 将模型、提示词、首尾帧等映射到原生请求；按返回的任务标识查询，成功后以文件标识取回下载地址，再归一视频产物。 |
| 海螺统一视频：`POST /v1/videos` 或 `POST /v1/video/generations` | 使用站点声明的请求字段、查询和产物接口；包含 `/v1/videos/:task_id` 和 `/v1/tasks/:task_id/artifacts` 等不同站点协议，不能假定所有网关一致。 |
| Suno：`POST /suno/submit/music`、`POST /suno/submit/lyrics`、`POST /suno/submit/concat`、`GET /suno/fetch/:id` | 依操作映射模型、提示词、歌词、曲目引用或拼接输入；按任务 ID 查询，逐曲目提取音频、封面和歌词。此组为待核实的服务/网关协议路径，不宣称为 Suno 官方公开 API。 |
| Suno 统一音乐：`POST /music/v1/tasks`、`GET /music/v1/tasks/:taskId`、`GET /music/v1/tasks/:taskId/artifacts` | 映射 `model`、操作、提示词及受支持选项；按 clip 关联音轨、封面、歌词，保留其他产物。伙伴专用来源能力不因路径存在而开放。 |
| MiniMax Music：`POST /v1/music_generation`、`GET /v1/query/music_generation`、`POST /v1/music_upload` | 映射模型、提示词、歌词、输出格式与受支持的参考音频；按实际 API 版本选择同步结果或支持的任务查询。音频若为 Hex，严格校验并解码为字节；若为 URL，交宿主受控下载。查询与上传路径及字段须先核实，不能假定所有版本提供。 |
| MiniMax Music 统一音乐：`/music/v1/tasks` 及其任务查询、`/artifacts` | 按已声明操作映射输入与产物；返回的多曲目、文本、音频分别归一，禁止将未知格式当作音频。 |
| Lyria：Vertex `POST /v1/publishers/google/models/:model:predict`；Gemini `POST /v1beta/models/:model:predict`、`POST /v1beta/models/:model:generateContent` | 将提示词与模型支持的参数映射至 `instances`/`parameters` 或 `contents` 请求；路径可能需要项目、位置或版本前缀。同步结果直接提取，若实际接口返回 Operation 则按其返回的名称和官方协议轮询；按响应实际声明解码 base64 音频或提取受控 URL。各方法及模型的组合须核实，不假定全部支持。 |
| Lyria 统一音乐：`/music/v1/tasks` 及其任务查询、`/artifacts` | 与统一音乐任务相同，按响应归一文本和音轨；模型和参数支持由站点能力声明决定。 |
| Seed Audio：`POST /v1/tts/create`、`GET /v1/tts/getAudioStatus` | 映射文本、模型、音色与受支持的参考和时长；按实际协议查询任务并提取音频 URL 或字节。此路径为现有站点协议，不能泛称厂商官方原生端口。 |
| OpenAI Speech：`POST /v1/audio/speech` | 映射 `model`、`input`、`voice` 和可选 `response_format`；按返回的音频字节和内容类型归一，通常为同步响应，无须虚构轮询。 |
| OpenAI Images：`POST /v1/images/generations`、`POST /v1/images/edits` | 纯文生图发 JSON 至 `/v1/images/generations`；携带参考图或蒙版时解码为二进制并按真实魔数发 `multipart/form-data` 至 `/v1/images/edits`（单图 `image`、多图 `image[]`、蒙版 `mask`），避免多兆 Base64 JSON 在上游被截断返回 HTTP 400。 |

上述查询、取消、上传及输入格式是否存在取决于具体 API 和站点版本。未支持的能力应显式拒绝，不自动切换其他厂商、站点或账户。状态、数据编码及错误字段应按明确版本的协议映射，不用猜测兜底。

## 4. 离线自定义 Provider 接入约定

[自定义视频能力](../crates/codaRuntime/src/media/validation.rs)按模型配置。专用渠道的时长按生成模式取交集，画幅按支持列表取交集，某项完全冲突时沿用该项渠道规格。仅支持参考图的渠道保留必需的参考模式。Flow 由画幅决定尺寸，音频开关由渠道能力决定。通用预设与专用渠道分别见[兼容层](../packages/providers/src/compat/endpoints.ts)与[渠道登记](../packages/providers/src/compat/videoChannels/index.ts)。

`CompatAuthContext` 以互斥模式区分：`mode: "site"` 由调用方显式传入网关 `origin` 与 `authorize()`，不回退内置站点地址；`mode: "custom"` 由受信宿主注入用户配置的 `baseUrl`、`apiKey`，以及可选的 `endpointStyle: "auto" | "unified" | "official"` 与 `vendor`。节点和任务流只使用固定通用请求，两种模式复用同一流程，无需修改节点；具体能力仍须由对应适配器支持。

客户端实现位于 `crates/codaCore/src/offlineProviders.rs`（供应商存储与探测）、`crates/codaCore/src/modelProxy.rs` 与 `modelProxy/`（本机受信代发与 Magpie 桥接）及 `crates/codaRuntime/src/model/`（模型路由）：Tauri 桌面将 API Key 存入 OS 钥匙串（`data/offlineProviders/vaultState.json` 仅保留非机密 metadata 与 opaque handle，原有旧加密文件在用户同意清理前保留），并由 Rust 本机宿主代发请求，供应商管理接口仅本机页面可调用。供应商协议可选 `openai`（OpenAI 自适应）、`openaiCompletions`（Chat Completions）、`openaiResponses`（文本对话使用 Responses 接口，媒体与向量走标准 OpenAI 接口）或 `anthropic`（Anthropic Messages，仅文本；拉取模型列表使用 `x-api-key` 与 `anthropic-version`，Base URL 末尾的 `/v1` 会被去掉）。Agent 与文本节点由客户端宿主自有的 Anthropic Messages 协议驱动从原始上下文转换，不使用调用方预转换的 OpenAI 消息。自定义异步任务未记录上游任务标识时不做恢复重发；按请求标识恢复音乐任务对自定义供应商不开放。不能把浏览器自报地址或用户身份作为授权依据。当前登录会话链路、伙伴音乐来源限制和历史任务只查规则仍按现有文档执行。
