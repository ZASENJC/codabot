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

Coda Bot Work 支持内置的 `pi-coding-agent`（路由标识 `piCodingAgent`）与运行在本机外部 harness 上的独立模块（如 DeepSeek Harness，模块 ID 仍为 `deepseekHarness` 以沿用已有数据目录与安装记录）；本地 harness 清单维护在 `apps/desktop/web/src/lib/codaWork.ts`。内置 `pi-coding-agent` 在具备本机 Agent 能力（`hostCapabilities.agent`）时直接可用，外部模块通过可选模块宿主加载并在「设置 → 独立模块」中启用、停用或卸载。首页入口弹出本地 harness 选择器（含 `Pi Coding Agent（pi-coding-agent）` 与 `DeepSeek Harness（DSH）`），确认后打开所选 harness；页面左上角或顶部可随时更换 harness。内置 `pi-coding-agent` 独立打开时（`apps/desktop/web/src/pages/module/piAgent.vue`）直接复用 `components/agent/index.vue` 与 `/api/agent/*` 接口，可在顶部切换最近工程或通过目录选择器打开并登记本地工程文件夹。

打开工程后，工作区顶部唯一的「工作台 | 文件 | Work」切换可一键在工作台、文件面板与 Coda Bot Work 之间切换；Work 模式下顶部另有「返回工作台」按钮。Work 以覆盖层显示，工作区页面保持挂载，画布与文档继续向现有 MCP 页面控制连接注册，Work 期间停用画布的快捷键、缩放与拖放；选择内置 `pi-coding-agent` 时直接复用当前工作区的 `canvas` 上下文且覆盖层保持挂载以不中断回复，选择外部 harness 时通过模块宿主提供的 Coda Bot MCP 工具（`getAppState`、工作台与文档工具等）控制当前工作区，不另建控制通道。切换时默认把当前工作区目录作为 harness 的项目文件夹打开并选中；工作区在 Work 期间切换工程时同步打开新目录。外部 harness 在 MCP 未开启时先说明本机控制影响并请求确认：确认后生成访问令牌并开启 MCP，选择不开启则仍进入 Work 但不能控制工作区，关闭对话框则留在工作台。没有打开工程时（首页入口）保持原独立行为。进入 DSH 模块时自动检测本机环境并自动选择可用的 DSH（`0.2.x`）直接启动连接：首次打开通过弹窗向用户说明直接使用本地 DSH 环境及读取到的版本号；若未检测到可用 DSH，则在弹窗中说明如何安装或由用户手动定位。模块界面遵循[设计规范](./designSystem.md)，左侧为项目文件夹与会话侧边栏（左上角为退出按钮：独立打开时返回首页，Work 模式下返回工作台），右侧为对话栏。独立入口不依赖打开 Coda Bot 工程；DSH 工作区可添加已有本机文件夹，并在专用数据目录维护 DSH Profile、会话和配置；原 `DSH_HOME` 只提供兼容运行组件，不导入模型与账号凭据配置。模块停用或移除时停止其子进程和本机端口，保留会话、素材和原用户文件。

受管 DSH 只保留 `coda` 模型出口，不导入原 DSH 的供应商配置、`.credentials.yaml` 或 `.env`；原用户环境与文件保持不变。标准 Web Profile 只加载两个官方 bundle，保留浏览器连接必需的凭据服务，关闭内置直连模型、DeepSeek 搜索与运行时模型配置写入口。账号模型按当前三租户权益和分类元数据展示，通过本机随机端口、临时凭据转发到 SSO `/v1`；SSO Access Token 不写入 DSH。选择模型和发送消息都校验 `coda` 与授权模型，每次消息显式选择当前账号模型，转发禁用自动重试并使用 DNS 固定的安全出站工具。切换账号或租户需刷新模块以重启 DSH，旧执行的身份、控制器与临时凭据固定绑定。Coda Bot MCP 使用专用本机连接和临时凭据，媒体生成使用按租户及用户隔离的素材工作区，不自动修改代码目录；桌面媒体提交及每次授权均核对工程绑定身份。工作台和文档操作仍需要现有 MCP 页面控制连接与对应工作区。

## local 模式保留的行为

- 本机 HTTP 路径与响应形状保持现有节点调用方式；新请求只传 `modelId`，校验仍在接口边界执行。
- 生成提交不自动重试，查询失败不会重新提交生成。取消仅请求终止，不能承诺上游撤销费用。
- local 配置与工作区继续按单机方式管理；旧 `customProviders`、`mediaProviderConfigs` 和专用供应商目录只在启动时不可逆清理，cloud 的用户偏好、项目与素材独立隔离。
- 桌面本机以 local 模式启动；本地测试和安装默认使用 beroDE 生产端 Web 与已配置的 `coda-r2` 桶，保护既有用户数据。Docker APP 仅在构建落地期间需要联调时临时运行，测试后停用并删除；完整流程见 [本地测试与桌面落地](../AGENTS.md#本地测试与桌面落地)。

## 既有跨端链路

以下双站点设备登录与直连说明属于 SSO 拆分前的历史实现与验证记录；本次三租户 OIDC 与网关实现以 [Cloud SSO 规则及验证边界](./cloudSso.md) 为准，不沿用旧登录验收结论。

1. 独立身份模块 `@coda/identity` 提供注册、登录、双重验证、会话及鉴权；固定双 NewAPI 站点按 `siteId` 路由，业务只按 `profile.issuer` 反查站点。见 [身份模块](../packages/identity/readme.md)。
2. cloud API 隔离用户偏好、项目、素材、任务和权益；素材字节存放在 S3 兼容私有 Bucket，SQLite 只保存元数据、对象键和状态。`user_version=6` 不可逆删除旧手工 `credentials` 表，不读取密封值。见 [多用户后端](cloudRuntime.md)。
3. 文本、媒体、音乐与 Agent 推理使用站点目录与权益交集；新请求使用服务端当前登录会话 Access Token，历史伙伴音乐任务保留同宿主身份的伙伴会话只查路径。普通 `chat/send` 幂等返回原记录；`/ai/generate` 的重复流式请求返回 409/`duplicate_request`，两者不混用。
4. 持久媒体任务保存原请求标识、结果和上游任务 ID；结果未确认的任务保持 unknown，NewAPI 视频和音乐任务可按上游 ID 只查恢复，不重提付费请求。音乐结果逐 clip 关联音频及封面并保留其他产物，缺少必需产物或文本时返回明确错误，不将不完整结果当作成功。
5. 完整客户端保留账号面板、工作台、Agent、通用插件、FFmpeg 和更新器。macOS ARM 原生开发客户端的登录、双重验证、冷启动恢复、拒绝/取消、断网恢复及退出联动已验证；Windows/Intel 与正式发布后续验收。详见 [客户端账号接入](cloudRuntime.md#客户端账号接入macos-功能收尾)。
6. 工程来源、显式接手、generated 子目录、下载凭据与显式上传已实现；`desktop` 来源线上只读，不同步工作台。最终交接与 discard 规则见 [跨端工程交接](./crossDeviceHandoff.md)。
7. 旧 TF-Router、第三方供应商、用户手工 Key、动态供应商安装/VM、余额/调试、旧内存队列和公开 `providerId` 已删除；无新旧模式开关。其他平台、迁移与真实付费生成另行验收。

音乐节点保留草稿和历史工具请求标识，输出处理互斥并按身份代次保护；Agent 通过服务端传输接口接入桌面适配器。cloudWeb 保留未完成音乐草稿，按用户和工程隔离本机作品；隐藏作品再次保存时恢复可见，Service Worker 只缓存应用 shell 资源。网易云歌词通过宿主请求接入桌面与 cloudWeb，词典加载失败可重试。当前登录凭证不能使用上游伙伴专用来源上传和作品引用接口，新任务不开放这些来源；已有来源收据和历史任务保留。

线上功能限制必须同时作用于后端权限和功能装配；轻量构建应避免加载未启用的重型模块，不能只隐藏菜单。

## 验证边界

此前音乐整合统一检查 `bun run typecheck && PATH="$HOME/.cargo/bin:$PATH" bun run build && bun run build:cloudWeb && PATH="$HOME/.cargo/bin:$PATH" bun run build:desktop && git diff --check` 退出 0；六个独立评审范围的最终定点复审通过，原 Important 已修复。桌面 tar.zst 中三个日文词典文件与源文件 SHA256 一致，且包含两个音频 nodeUMD。七格式短音频的 WASM、MIME 与 FFprobe 内联验证通过；此前 Vite 实测转换、增益、变速和频谱不等于当前桌面 GUI 全流程验证。

最终 `build/server` 的本地 HTTP 实测：音乐配置默认 false 和显式 true 均返回 200；三个词典文件返回 200、非法词典名返回 400；网易云 search 和 prepare 缺少工作区请求头时返回 403，未调用上游。桌面新包解压后旧安装器在外置卷与用户 Library 之间跨卷 rename 报 `CrossDevice`，尚未进入 GUI；主工作区的修复尚未提交，未混入该包。

此前生产 cloudWeb 在本机 Vite preview 完成内置浏览器缓存后停止服务，确认连接拒绝，再重新打开页面进入本机音乐作品只读入口；该分区没有作品，因此没有保存或播放实证。此前该次未验证真实 cloud 登录；Docker Hub 授权遇到 EOF。这些记录不构成完整音乐域验收。

本轮隔离真实 TreeAPI ARM64 与私有 S3 的 HTTP 验证中，宿主真实登录及 OAuth start/info/decision/callback/status 均成功；2 秒、64044 字节 WAV 上传为 ready，同 requestId 重复 content 仅一次上游 PUT，status/delete 成功。断开后原 content 返回 409 而宿主 `/auth/me` 仍为 200，重新授权后原 requestId 可继续到 ready；另一用户访问管理员工程和来源为 404，未登录为 401。内置浏览器实际完成宿主登录、连接、显式授权链接、上游登录和 callback，返回音乐页刷新显示已连接。上游模型目录为空，未造模型、渠道或结果；未付费生成、未验证作品复用生成端到端、真实 B站或网易云内容。未验证上游会话立即撤销或安装包 GUI。最新完整组合 routes、typecheck、build、build:cloudWeb、build:desktop 和 diff --check 退出 0；本轮文档修改未重新构建。

使用现有路由生成、类型检查、Standalone 构建和必要的实际 HTTP/浏览器操作。日常本地测试和桌面落地遵循 [本地测试与桌面落地规则](../AGENTS.md#本地测试与桌面落地)；需要隔离的配置验证使用独立数据目录和隔离的真实 S3 兼容 Bucket，不新增测试模块、临时测试脚本或模拟供应商，不触发真实付费生成。双站点验收使用两个隔离的真实 NewAPI、真实 HTTP 与真实浏览器，实测覆盖同名账号隔离、跨站 401/403/404、网页换站先退出再登录（普通刷新不串站）、跨标签页换站后整页重载恢复与预期身份拒绝、普通 401 无清 Cookie 副作用、普通双标签页 2FA、退出无响应后按真实 Cookie 恢复、并发转换不丢弃成功登录、转换进行中启动新页时身份读取等待在途写锁、设备按站点授权与冷启动恢复、设备授权记录超过挑战期限后的生命周期、慢退出期间不提前开放登录、两站权益与管理/充值链接、站点恢复后的手动刷新；`quota: null` 文案、慢 2FA 响应、失联计时器的完整处理路径、恢复提示与主题错误并存的组合和 1000 个有效 pending 的容量上限只有代码分支确认或未验证，未专项实测。此前双站点验收未验证 Windows/Intel、正式安装包签名/公证、真实 R2/AWS、真实 Turnstile 和宿主登录 OAuth；音乐伙伴 OAuth 的本轮验证另见上段。S3 已验证范围包括上传、签名预览、服务端下载与 Range、删除、配额、跨用户隔离、S3 故障恢复、24 小时清理、旧文件迁移及冲突拒绝与空 Bucket 首次迁移、请求不携带对象 ACL、进程级上传并发 429、MIME 别名与 BMP/TIFF 识别、缺失对象 409 与存储故障 503、上传 MIME 归一一致性和点号路径下的 cloudWeb 首页；真实 AWS/R2、HTTPS 生产 Endpoint、虚拟主机风格、临时会话令牌和付费生成结果写回 S3 未验证，不作为交付结论。
