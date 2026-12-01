# 双端模块边界

目标是共享核心业务，分别组装轻量在线版和完整客户端。线上首批包含文本对话、图片/视频/音频生成、作品与任务管理；复杂工作台、Agent、插件安装和本机工具先保留在客户端。

## 当前共享边界

| 模块 | 公开入口 | 职责 |
| --- | --- | --- |
| 媒体协议 | `@coda/media/types` | 纯 `modelId` 生成请求、引用素材、生成结果及存储接口，不包含供应商选择、工作台和绝对工作目录 |
| 媒体参数 | `@coda/media/validation` | 图片、视频、音频请求校验，沿用参数和相对资源路径限制 |
| 生成核心 | `@coda/media/generation` | 请求转换、静态协议调用、输出校验和失败回滚；协议与存储由宿主注入 |
| 媒体内容 | `@coda/media/assets` | 媒体类型识别、结果解码、下载和大小上限；不负责磁盘保存 |
| 媒体客户端 | `@coda/media/client` | 单次提交、批量查询、取消和暂时断线处理，不依赖 Vue、Pinia 或工作台 |
| 站点协议 | `@coda/providers/media/newApi`、`@coda/providers/chat` | 服务端内部 NewAPI 图片/视频/音频与文本协议，不读取用户供应商配置 |
| 模型声明 | `@coda/providers/compat` 的 `modelCatalogEntrySchema` | SSO 站点声明与客户端目录共用的严格校验；工作台只消费 SSO 的 `modelSpec`，上游模型配置仅由 SSO 读取 |
| 媒体兼容层 | `@coda/providers/compat` | 图片/视频/音频固定通用端口契约、双站点与离线自定义 BaseURL/Key 路由，以及五大核心模型家族（Seedance、海螺、Suno、MiniMax Music、Lyria）、图片与语音官方端口适配转换；详见 [兼容层规范](./mediaCompatibilityLayer.md) |
| 本地引用读取 | `apps/desktop/server/src/utils/media/storage.ts` | 在已授权工作区内读取并校验媒体引用，不承担旧供应商生成落盘 |
| 持久任务 | `apps/lite/server/src/utils/cloud/tasks.ts` | 云端任务幂等、状态、取消、只查恢复与旧内部令牌冲突阻断，不使用旧内存队列 |
| Work 前端 | `@coda/workbench` | Work 首页、独立模块页（内置 Harness（codacli）与 DSH）、画布、文件面板与素材库；不导入 `apps/*`，宿主经 `apps/desktop/web/src/lib/workbench.ts` 的 `loadWorkbench()` 注入 `WorkbenchHost` 后按需加载，Coda 只经页面控制接口调用工作台。详见 [工作台包说明](../packages/workbench/readme.md) |
| 跨端接力 | `apps/relay`（Worker）、`apps/desktop/server/src/utils/mobileLink/cloudRelay.ts`、`remoteConnection.ts` | 独立中继服务只依赖 SSO：直接核验工作台访问令牌，按账号保管电脑连接、设备与客户端元数据并转发接力请求；线上 Web 只作浏览器入口（`apps/lite/server/src/utils/cloud/relay.ts`），下线不影响桌面与 App 接力。详见 [跨端接力](./crossDeviceHandoff.md) 第 4 节 |

核心模块不从 `apps/*`、节点脚手架或工具插件反向导入。宿主通过公开子路径使用核心，节点和工具再通过现有宿主接口调用业务。音频工作台由 `@coda/node-shared/musicAudioWorkbench` 提供，依赖 `@coda/music-audio`；公共音频操作组件将 Worker 与 WASM 内联在节点插件中，并通过工作区接口写入新素材和创建普通音频节点。

`@coda/tools-scaffold/runtime` 与媒体工具公开同一组纯 `modelId` 类型和校验；旧 `[providerId, modelId]` 只在读取旧选择值时取第二项。`@coda/task-queue`、动态供应商目录、余额/估价刷新和本地直连生成装配已删除。

## 本地与云端的适配方式

生成核心不接收 `directory`，只通过 `MediaStorage` 读取引用和保存结果。桌面本机通过系统浏览器完成 OIDC 授权码 + PKCE 登录，仅密封保存 SSO 令牌；`@coda/providers/compat` 将生成请求发送到 SSO `/v1` 网关，由 SSO 实时鉴权和计费。本机仍直接读取工作区参考素材，将结果写入 `assets/generated/<assetId>.<ext>` 与 `.coda.json`。`apps/sso/server` 独立承担身份、计费、上游对接与 PostgreSQL 数据管理，冻结工作台经 OIDC BFF 接入；云端业务适配器继续管理项目和私有素材，不向浏览器暴露服务器绝对路径。详见 [Cloud SSO 规则](./cloudSso.md)。

云端素材由 SQLite 元数据和 S3 对象共同组成，不再是服务器上的私有素材目录。`apps/lite/server/src/utils/cloud/objectStorage.ts` 是唯一 S3 入口，负责对象键 `users/<userId>/projects/<projectId>/assets/<assetId>`、写入、签名、转发下载和删除；对象级 ACL 已全部移除；私有性不依赖对象 ACL，主要目标 Cloudflare R2 使用默认私有 Bucket 与限定该 Bucket 的 `Object Read & Write` API Token，AWS 兼容服务使用 Bucket Policy 与 Block Public Access。其余模块不得自行初始化 S3。`apps/lite/server/src/utils/cloud/assets.ts` 负责配额、状态机、失败清理和迁移冲突判定，只允许“本地大小等于记录、远端大小不符”这一种情况覆盖已有对象。上传始终经 `/api/cloud/assets/upload` 由服务端限量接收，进程内最多 3 个活动上传（与每用户 3 个并存）；预览和模型引用返回 600 秒单对象签名地址且先核对对象存在与大小，下载由服务端转发以保留文件名和 Range，Bucket 不公开。

媒体客户端通过 `MediaTaskTransport` 提交、查询和取消。工作区传输适配器调用本机 `/api/ai/media/*`，由本机服务凭 `aud=codaGateway` 的 SSO Access Token 请求网关，任务记录保存在工作区 `.coda/tasks.json`；云端传输适配器使用服务端验证归属的项目 ID。提交和恢复在异步预检前登记执行占位，取消共享同一控制器；恢复准备写入失败时保留原状态与结果并释放对应占位。`scope` 只是隔离键，本身不构成身份认证或权限校验。

云端任务由 SQLite 持久化，按用户、工程和 `requestId` 幂等；视频及音乐任务可按原任务标识只查恢复，不重发付费 POST。同身份显式接管须校验身份与工程权限。含未处理旧 relay 令牌的任务停止调度和恢复，手动恢复与重复生成返回 HTTP 409，批量状态接口以每项 `result.code=409` 表示冲突；密封记录中的原结果保留，已成功或取消的任务仍可读取原结果。桌面客户端的 pending 轮询只是视图状态，不是旧 `taskQueue` 内存任务引擎；明确未创建任务的响应携带 `taskNotCreated` 和对应 `requestId`，其他未决情况保留原标识。

## 工程来源与桌面接手

> 2026-11-03 起线上工程、桌面接手与显式上传已下线，工程只保存在本地设备，R2 只作 24 小时生成中继；以下为下线前的历史记录，现行规则见 [crossDeviceHandoff.md](./crossDeviceHandoff.md)。

- `apps/lite/server/src/utils/cloud/projects.ts` 是工程能力的唯一闸门：所有项目、素材、任务、对话调用都必须传入 `{ channel, action }`，由它按 `projects.origin` 判定。渠道只能来自服务端实际状态（Bearer 设备令牌为 `device`，Cookie 会话为 `web`），不读取客户端自报的头。
- `desktop` 来源工程的 `read` 对网页与设备开放，`manage` 两端拒绝，`produce`/`export` 仅设备开放；`cloud` 来源沿用个人工程规则。`POST /tasks/status` 是读语义，网页仍可读桌面工程的任务状态。
- 本机受限代理 `apps/desktop/server/src/utils/desktop/account.ts` 的 `cloudFetch` 按固定动作映射方法与路径，携带 `aud=codaWorkbench` 的 SSO Access Token，令牌不进入页面，不能传任意 URL。文本、媒体、音乐生成及模型目录统一经 SSO `/v1`；本机管理任务记录与生成素材，SSO 不保存媒体字节。上传与下载也使用 DNS 固定、来源白名单和禁止重定向的共享安全出站工具。生成前的 `prepareCloudProject` 在本机核对 SSO 账号并绑定清单；显式导出素材时同步云端工程记录。
- 桌面清单类型与严格解析由 `@coda/contracts/projectManifest` 提供，`apps/desktop/web/src/lib/projectManifest.ts` 复用公开入口并负责读写，接手与云端读取在 `apps/desktop/web/src/lib/cloudClient.ts`；不另建同步服务或第二份文件封装。generated 固定下载到 `assets/generated/<assetId>.<ext>`，input/export 使用既定 `assets/<assetId>.<ext>`；工作台只保存在本地。

## 独立 Harness 模块

> 本节描述的是产品系列中 **Coda Harness** 的现状。文中的“Coda Bot Work”、工作区顶部的「Work」覆盖层都是改名前的叫法，实际指 Harness；拆包与改名计划见 [`productFamily.md`](./productFamily.md) 第 6–7 节。按产品系列 D11（2026-12-01），Coda Harness 不再兼容 DSH，DSH 将在 M2 删除；本节的 DSH 内容只描述删除前的现状。

Coda Bot Work 支持内置的 `builtinHarness`（Coda 内置 Harness，使用 codacli 内核；旧路由 `/module/piCodingAgent` 只做跳转，转到 `/module/builtinHarness`）与运行在本机外部 harness 上的独立模块（如 DeepSeek Harness，模块 ID 仍为 `deepseekHarness` 以沿用已有数据目录与安装记录）；本地 harness 清单维护在 `packages/workbench/src/codaWork.ts`。内置 `builtinHarness` 在具备本机 Agent 能力（`hostCapabilities.agent`）时直接可用，外部模块通过可选模块宿主加载并在「设置 → 独立模块」中启用、停用或卸载。首页入口弹出本地 harness 选择器（含 `Coda 内置 Harness` 与 `DeepSeek Harness（DSH）`），确认后打开所选 harness；页面左上角或顶部可随时更换 harness。内置 `builtinHarness` 独立打开时（`packages/workbench/src/module/piAgent.vue`）直接复用宿主注入的内置 Agent 组件（`components/agent/index.vue`）与 `/api/agent/*` 接口，可在顶部切换最近工程或通过目录选择器打开并登记本地工程文件夹。

打开工程后，工作区顶部唯一的「工作台 | 文件 | Work」切换可一键在工作台、文件面板与 Coda Bot Work 之间切换；Work 模式下顶部另有「返回工作台」按钮。Work 以覆盖层显示，工作区页面保持挂载，画布与文档继续向现有 MCP 页面控制连接注册，Work 期间停用画布的快捷键、缩放与拖放；选择内置 `builtinHarness` 时直接复用当前工作区的 `canvas` 上下文且覆盖层保持挂载以不中断回复，选择外部 harness 时通过模块宿主提供的 Coda Bot MCP 工具（`getAppState`、工作台与文档工具等）控制当前工作区，不另建控制通道。切换时默认把当前工作区目录作为 harness 的项目文件夹打开并选中；工作区在 Work 期间切换工程时同步打开新目录。外部 harness 在 MCP 未开启时先说明本机控制影响并请求确认：确认后生成访问令牌并开启 MCP，选择不开启则仍进入 Work 但不能控制工作区，关闭对话框则留在工作台。没有打开工程时（首页入口）保持原独立行为。进入 DSH 模块时自动检测本机环境并自动选择可用的 DSH（`0.2.x`）直接启动连接：首次打开通过弹窗向用户说明直接使用本地 DSH 环境及读取到的版本号；若未检测到可用 DSH，则在弹窗中说明如何安装或由用户手动定位。模块界面遵循[设计规范](./designSystem.md)，左侧为项目文件夹与会话侧边栏（左上角为退出按钮：独立打开时返回首页，Work 模式下返回工作台），右侧为对话栏。独立入口不依赖打开 Coda Bot 工程；DSH 工作区可添加已有本机文件夹，并在专用数据目录维护 DSH Profile、会话和配置；原 `DSH_HOME` 只提供兼容运行组件，不导入模型与账号凭据配置。模块停用或移除时停止其子进程和本机端口，保留会话、素材和原用户文件。

受管 DSH 只保留 `coda` 模型出口，不导入原 DSH 的供应商配置、`.credentials.yaml` 或 `.env`；原用户环境与文件保持不变。标准 Web Profile 只加载两个官方 bundle，保留浏览器连接必需的凭据服务，关闭内置直连模型、DeepSeek 搜索与运行时模型配置写入口。账号模型按当前三租户权益和分类元数据展示，通过本机随机端口、临时凭据转发到 SSO `/v1`；SSO Access Token 不写入 DSH。选择模型和发送消息都校验 `coda` 与授权模型，每次消息显式选择当前账号模型，转发禁用自动重试并使用 DNS 固定的安全出站工具。切换账号或租户需刷新模块以重启 DSH，旧执行的身份、控制器与临时凭据固定绑定。Coda Bot MCP 使用专用本机连接和临时凭据，媒体生成使用按租户及用户隔离的素材工作区，不自动修改代码目录；桌面媒体提交及每次授权均核对工程绑定身份。工作台和文档操作仍需要现有 MCP 页面控制连接与对应工作区。

## local 模式保留的行为

- 本机 HTTP 路径与响应形状保持现有节点调用方式；新请求只传 `modelId`，校验仍在接口边界执行。
- 生成提交不自动重试，查询失败不会重新提交生成。取消仅请求终止，不能承诺上游撤销费用。
- local 配置与工作区继续按单机方式管理；旧 `customProviders`、`mediaProviderConfigs` 和专用供应商目录只在启动时不可逆清理，cloud 的用户偏好、项目与素材独立隔离。
- 桌面本机以 local 模式启动；联网账号、网关与 Web 工作台使用 生产机 上的 `*.codabot.app`（见[本地测试与桌面落地](../AGENTS.md#本地测试与桌面落地)）。云端 Lite 的镜像与编排在 `apps/lite/Dockerfile` 与 `apps/lite/compose.yaml`。

线上功能限制必须同时作用于后端权限和功能装配；轻量构建应避免加载未启用的重型模块，不能只隐藏菜单。

## 验证边界

使用现有路由生成、类型检查、对应宿主的构建和必要的实际 HTTP/浏览器操作。日常本地测试和桌面落地遵循 [本地测试与桌面落地规则](../AGENTS.md#本地测试与桌面落地)；需要隔离的配置验证使用独立数据目录和隔离的真实 S3 兼容 Bucket，不新增测试模块、临时测试脚本或模拟供应商，不触发真实付费生成。

此前的双站点链路说明与音乐整合、S3、双站点验收记录已移到[归档](./archive/legacyRecords.md#双端模块边界)。
