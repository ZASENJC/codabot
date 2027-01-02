# `coda-runtime`（`crates/codaRuntime`）

`routes/harnessKernels/policy.rs` 管理签名清单缓存和读取，更新源与桌面模块相同。

[内核更新与兼容](../../docs/kernelCompatibility.md)的本机查询与安装任务位于 `routes/harnessKernels`，渠道查询见 `releases.rs`。

Harness 通过 `modelBridge/codex/messages.rs` 转换 Claude Code 的 Messages 流和排队失败事件，注册独立的 `claude` 中枢，桌面与可信接力共用工程审阅和会话控制。见[本机 Claude Code](../../docs/harnessAcpDesign.md#本机-claude-code)。

[移动传输](./src/mobile/transport.rs)接收请求元数据和字节，校验大小、方法与路径后，通过有界通道返回状态、数据和结束标记。[平台适配](./src/mobile/platform.rs)按编译目标选择历史恢复、设备名称与内置工具装配。原生移动入口 [mobile/native.rs](./src/mobile/native.rs) 按 C4 通道把请求送到当前设备或固定的电脑，`mobile/signing.rs` 绑定当前账号和目标设备。iOS 启动时通过 [history/ios.rs](./src/history/ios.rs) 核对容器路径别名与已登记角色，处理[覆盖安装后的会话恢复](../../docs/iosNativeDesign.md#43-覆盖安装后的会话恢复)。电脑的 `routes/harnessRelay/` 负责设备授权与单会话接管。详见[原生 iOS 设计](../../docs/iosNativeDesign.md)。

桌面画布的账号图片、视频、语音与音乐目录及任务选择在 [media/tasks.rs](./src/media/tasks.rs)，移动宿主只开放原有的在线音乐能力。网关轮询和产物下载见[媒体兼容层](../../docs/mediaCompatibilityLayer.md)。

自定义供应商的[模型分类](./src/routes/compat.rs)先匹配已登记模型，再按标记和端点判断。视频能力由[参数校验](./src/media/validation.rs)结合[渠道规格](./src/media/videoChannels.rs)生成，图片的分辨率与比例来自[尺寸登记](./src/media/imagePresets.rs)。

本机用量账本仅按目录提供的单价估算文本用量，各类 Token 缺价时分别计入未计价量，详见 [用量说明](../../docs/botMode.md)。

协作文档续期和解锁须带首次取得的 `acquiredAt`，解锁返回实际结果，详见[协作空间设计](../../docs/workWorkspaceDesign.md)。记忆失效与分叉裁剪见[上下文与记忆](../../docs/memoryAndContext.md)，主会话生成预算见[会话目标](../../docs/sessionGoalDesign.md)。

客户端（Tauri 桌面与原生 iOS）的全部原生业务运行时核心，整合 `coda-core`、`coda-docs`、`coda-kernel`、`coda-host`、`coda-plugin-host` 及按 Cargo feature 可选链接的 `coda-work`、`coda-harness`、`coda-science`、`coda-news`，对外提供对话回合、科研工作区原生后端、资讯聚合与伴读引擎、工具与插件宿主、内外部 MCP、媒体任务引擎、iOS 进程内请求及原生 HTTP 路由（含 `/api/workbench/*`、`/api/harness/*` 与 `/api/science/*` 通用模块包分发），由桌面外壳 [`apps/desktop/shell/src/native.rs`](../../apps/desktop/shell/src/native.rs) 与原生 iOS [`apps/ios/src/lib.rs`](../../apps/ios/src/lib.rs) 分别装配。完整开发规则、锁模型与跨语言内嵌清单唯一以 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md) 为准。

`bun run map --deps` 列出当前源码中的双向引用，加模块名看它的上下游。排查对话合并时同时查看 [continuity](./src/continuity/) 与 [desktop](./src/desktop/)，排查工具绑定时对照 [operationBinding](./src/operationBinding.rs) 与 [registry](./src/registry/)。

[在线文本目录](./src/model/catalog.rs)与[媒体目录](./src/media/tasks.rs)同时展示当前登录可用的关联站点来源。[模型解析](./src/model/routes.rs)将选择固定到原关联和版本，失效要求重新选择。详见[统一登录方案](../../docs/unifiedAccountPlan.md)。

## 装配与生命周期

### 宿主生命周期

媒体服务在构造 `NativeServicesConfig` 和调用 `desktop::routesWithRegistry` 时显式注入，均来自当前宿主同一份引擎。无媒体服务时不能回退到其他实例。邮箱分派和本机任务准入检查通过弱引用访问宿主。iOS 在 `MobileHost::startNative` 中注册生命周期检查，退到后台时拒绝新任务。

媒体任务停服时拒收新任务并取消上游等待。已受理的上游标识提交、素材批次与失败回滚保留写入资格，阻塞线程完成后才释放。按工作区串行获取任务快照并写回，关闭实例不会把未决生成标成已取消或重新提交。

请求来源、租约与语言服务类型由 [request.rs](./src/request.rs) 定义。回合、管理操作和群聊直接使用这些类型。`dispatch` 保留旧导出，并负责根据已认证入口构造上下文与翻译 HTTP 错误。后台请求仍是本机来源，且没有本机主人权限。

桌面与 iOS 在 `Control::setRemoteClient` 中绑定远端切换和端口通知。[Toolkits](./src/routes/toolkits.rs) 统一装配远程终端、浏览器、Work、工程记忆、会话互通和论文工具包，端口变化时按现有模块和运行状态分发。客户端回调仅弱持有本次装配的 A2A 服务与工具包。端口已确定时立即通知，停服时先移除监听，再清理工具包运行文件。切换到其他电脑时仍停止本机 A2A 任务。

`DesktopHost` 与应用操作执行器只保存控制路由的弱句柄。调用前取得当前实例的准入守卫与短期路由引用，应用操作仍走 `handleVerified`。完整宿主未就绪或进入停服时，同步审查和指令装配返回错误。仅创建分派器的 `desktop::routes` 明确不带控制面。

主分派器通过 `DesktopEndpoints` 惰性持有一份群聊注册表，`DesktopHost` 经弱引用访问。桌面与 iOS 停服时先调用 `closeAdmission`，停止后台服务后由 `shutdown` 排空存量任务。查询、停服与历史变更不会为未使用的群聊创建房间。房间写者的关闭规则见[群聊设计](../../docs/botGroupChatDesign.md#49-宿主持有与停服)。

### 分派与房间

[会话用量](./src/history/work/mod.rs) 只遍历当前叶的祖先链。驱动的统计事件与会话详情共享同一计数逻辑，统计时不生成消息列表、分支列表或子任务。

[回合准备](./src/desktop/execution/preparation.rs) 装配模型、历史、授权、提示和驱动。[执行循环](./src/desktop/execution.rs) 负责登记、启动、发送事件、等待结束和回收。普通回合复用独占的历史视图，模型或推理设置写入后重新取视图。目标续跑允许轮间写入，每轮在锁内重新核对。工具组按当前分支最近的记录恢复。

[子回合委派](./src/desktop/children.rs) 只在调用时临时取得父执行，避免普通回合收尾失败后，驱动回调经委派继续持有父执行。插话队列仍可由外层完成补写。独立 MCP 与 A2A 团队自行持有执行上下文，等待输入后可以继续使用。

[RunRegistry](./src/desktop/runs.rs) 按工作区和线程登记活动执行。普通回合用作用域守卫绑定登记寿命，目标续跑保持整段登记。取消或退出时只撤销同一次登记。同名线程被新回合接替后，旧守卫不能移除新条目。

`dispatch.rs` 负责读路径识别、来源与权限判断。`desktop/reads.rs` 通过 `DispatchHost` 提供读取和房间停服操作。主分派器的适配器持有房间槽，宿主仅有弱句柄。附加只读入口不能关闭原宿主的房间。

[房间接口](./src/groupRoom/host.rs) 连接队列和[成员装配](./src/desktop/groupMember.rs)。成员出队后才选择模型、打开工作区和记忆，并按该成员的身份组装工具。窗口投影、级联、插话和终态由 `groupRoom` 管理。

### 进程内应用操作

`operationBinding.rs` 定义应用操作入口，统一处理弱引用和停服准入。`desktop/operations.rs` 装配应用操作、远端团队与工具包。`routes/operations.rs` 实现并绑定三类弱句柄。调用前统一核对停服状态，应用请求仍经 `ControlRoutes::handleVerified`，远端网络等待只持有本次任务配置。

`desktop/catalog/collab.rs` 为当前身份绑定会话列表、只读历史和本人改名。`registry/collab` 负责业务规则和投递，工作台状态按调用重查。

### 页面控制与 MCP

[驱动工具](./src/driver/tools.rs) 持有描述、校验器和执行器。普通回合直接判断工具集合是否为空，临时会话借用描述核对选项，驱动刷新时才复制完整清单。

`pageControl.rs` 持有页面连接、修订号和待处理命令。目录绑定与语言解析归 `request`，`mcpServer/control.rs` 负责 HTTP、事件流及回执，`registry/control.rs` 保留画布适配与原类型导出。工具包共用 MCP 层的结果转换，不依赖整个工具注册表。

`DesktopHost::mcpSource` 返回同一宿主的来源与页面控制。`registry/discovery.rs` 统一读取内置和 v2 插件状态，[清单与单次审批](./src/registry/mcpSource.rs) 按筛选后声明的插件 ID 查找实现。每个插件只保留一份绑定，目录与执行共用筛选出的注册项。列举时构造全部参数结构，调用时只构造并校验命中的一项。[目标解析](./src/registry/mcpTarget.rs) 按本次请求核对页面、目录、画布和租约。回合按插件名排列，对外清单保留独立管理工具优先及编译期注册顺序。

[桌面 MCP 来源](./src/desktop/mcpSource.rs) 处理协议和分派。页面操作及团队入口见 [control.rs](./src/desktop/mcpSource/control.rs)，文件与插件的运行约束见 [workspace.rs](./src/desktop/mcpSource/workspace.rs)，科研目录和动作选择见 [science.rs](./src/desktop/mcpSource/science.rs)。Harness 联调和 Science 研讨共用目录快照，权限模式仍由各自入口选择。

`Control` 和桌面回合共用同一宿主的科研出站客户端。外部内核、模型桥和工具包的创建、枚举及关闭由各自的生命周期对象负责，状态查询只列出已启动的实例。

### 模块包校验

`productState/bundle.rs` 负责签名包规格、目录指针、移除标志、验签与内容哈希。产品可用性和下载管理共用验证逻辑，安装缓存与写入仍归原管理服务。启动时切换预取包保留旧版目录，更新助手确认前保留交接记录，回滚后按原版本重新验签激活。模块和远端助手由主源或选定的自定义源提供。

## 对话、身份与权限

[权限管理](./src/permissions.rs)提供本机角色覆盖、工具限制和本次运行中的审批记录。[对话工具授权](../../docs/permissionCenterDesign.md)与外部内核选项独立。

[单聊模型菜单](./src/desktop/execution/localKernel/preview.rs)在临时空目录中取原生选项，经[本机路由](./src/routes/bot/mod.rs)或[签名接力](./src/routes/harnessRelay/bot.rs)返回。与实际回合共用[目录投影](./src/desktop/execution/localKernel/options.rs)，见[原生模型与对话](../../docs/botLocalKernelsDesign.md#原生模型与对话)。

[本机内核准备](./src/desktop/execution/localKernel.rs)复用当前账号的有效目录预备辅助模型，实际调用仍由[模型权威](./src/model/mod.rs)逐次复核。适用范围和超时行为见[启动和续接](../../docs/botLocalKernelsDesign.md#启动和续接)。

[交互登记](./src/interactions.rs)同时处理[主工作机工作台](../../docs/botContinuity.md#工作台操作)的本机一次性领取、回执与取消。

[账号入口](./src/routes/account.rs)维护登录状态，[设备绑定](./src/continuity/mod.rs)按账号选择主工作机，见[切换账号与接力权限](../../docs/botContinuity.md#切换账号与接力权限)。

[本机连接状态](./src/routes/connection/mod.rs)向手机提供已登录账号的主工作机标识，[手机接力](./src/mobile/companion.rs)在解除本机绑定时单独核对原目标，见[离线和手动断开](../../docs/botContinuity.md#离线和手动断开)。

[对话合并](./src/continuity/)处理可见消息和附件，与列表共用[旧会话候选](./src/desktop/reads/bots.rs)，支持[原件补传](../../docs/botContinuity.md#存量对话与附件)，按已确认的前缀传增量，冲突或重发时核对完整视图。[消息删除](./src/history/work/delete.rs)一并处理显示行及原始标识，保留相邻回复边界。[手机](./src/mobile/companion.rs)与[电脑](./src/routes/harnessRelay/bot.rs)复用设备证明而分开授权，签名回合的停止及撤权由[回合管理](./src/turn/mod.rs)核对来源，边界见[主工作机](../../docs/botContinuity.md)。

[Harness 工程工具](./src/registry/operations/harness.rs)供单聊与对外 MCP 共用。[工程范围与分页](./src/routes/harnessGit/project.rs)和[原生 Git 读取](./src/routes/harnessGit.rs)见[本机工程](../../docs/botLocalKernelsDesign.md#harness-本机工程)。

[设置路由](./src/routes/settings/mod.rs)按角色核对桌面内核选择和运行占用，[MCP 页面控制](./src/desktop/mcpSource/control.rs)和[写入校验](./src/registry/mcpSource.rs)隔离本机内核和权限选项，见[本地内核立项](../../docs/botLocalKernelsDesign.md#回忆)。

[外部内核分享授权](./src/bot/kernelAccess.rs)与单聊答卡共用记录，桌面[本机查询和撤回](./src/routes/bot/kernelAccess.rs)不启动内核，见[授权管理](../../docs/botLocalKernelsDesign.md#查看和撤回分享授权)。

[单聊外部内核](./src/desktop/execution/localKernel.rs)在现有回合内接入本机 Codex 和 agy。[交接](./src/desktop/execution/localKernel/handoff.rs)核对人设、已知前缀和[笔记预算](../../docs/botLocalKernelsDesign.md#上下文交接)。[原生选项](./src/desktop/execution/localKernel/options.rs)按本次会话目录核对模型，[提问适配](./src/desktop/execution/localKernel/questions.rs)转交普通表单。[单聊附件](./src/desktop/execution/localKernel/attachments.rs)按上传目录和模型能力读取，[音频兼容](./src/desktop/execution/localKernel/audio.rs)复用宿主 FFmpeg 解析与进程管理。[回忆授权](./src/desktop/recall.rs)与[模块调用](./src/desktop/execution/localKernel/actions.rs)分开注册到 MCP，单个匹配的工具直接带回参数声明。[资讯](./src/registry/operations/news.rs)复用本机读取、刷新和阅读状态路由，生命周期和交接约束见[立项设计](../../docs/botLocalKernelsDesign.md)。

### Bot 登记与资料

`bot/registry.rs` 是 `bots.json` 的单一写者。头像、角色卡与工作区文件解析由 `bot/` 下的共享实现负责，管理路由和协作工具共用相同的校验及大小限制。`routes::bot::registry` 继续导出登记类型。

### 身份与模块状态

[回合资源](./src/desktop/resources.rs) 负责选择入口、身份、记忆和文件授权。Bot 会话从同一份登记表解析成员和所属房间。团队保留工作区已解析的记忆与产品开关，按本机 MCP 或 A2A 入口调整页面能力。

[模块状态](./src/desktop/modules.rs) 先判断平台和本机包是否可用。在回合装配和 MCP 列表中，Work、Science 与其他设置共用当次读取结果。执行前需要独立确认模块状态时再读取最新值。

Bot 专属目录的生成与校验共用 `botIdentity.rs`，保留旧文件名哈希与 UUID 格式。`productState.rs` 只读现有启用设置，供签名包路由、工具发现与远程工具包共用。没有显式关闭时行为不变。

### 连接器与模型授权

`request::ConnectorTurn` 只承载已核对的连接器会话标识，`delegation::background` 保留旧导出。设备访问级别、主人身份和来源审查仍在入口与回合策略中判定。

工程清单绑定由 `model/project.rs` 统一解析。回合和本机模型桥都按原目录句柄读取最新 `.coda.json` 并执行现有清单契约；没有清单的普通文件夹按不在工程内处理，回合在开始时判定一次，模型桥每次请求重新判定。

[Responses 模型桥](./src/modelBridge/codex.rs)供 Codex 和 [Grok Build](../../docs/harnessAcpDesign.md#grok-build) 按内核分别登记。Grok Build 账号模型复核登记时的账号快照，保留 `custom:` 前缀给自定义供应商。模型桥为每个 SSE 事件填写递增序号，同一响应的创建时间保持一致。模型绑定、请求预检和生成错误补充阶段、模型来源和已知协议，复用[错误映射](./src/modelBridge/failure.rs)的固定提示。[联网搜索](./src/modelBridge/codex/search.rs)按主人选的搜索服务代 Codex 搜索，见[设计](../../docs/harnessCodexDesign.md#25-联网搜索)。
超限目录在[工具分组](./src/modelBridge/codex/toolGroups.rs)中转换，历史和返回调用使用同一份请求内映射。限制和调用边界见[本机模型桥](../../docs/harnessCodexDesign.md#21-本机模型桥)。

科研工具直接使用页面控制和当前请求提供的目录解析器。`registry::tools::ResolveDirectory` 保留兼容导出。

### 外部内核回合

[本地项目编辑](./src/routes/harnessSessions/project.rs)通过 `POST /api/harness/sessions/project` 接收已登记的原项目和逐项位置。只有本机桌面主人可以编辑。更换时校验旧项目快照并排除正在运行的回合，把项目列表、归档表、会话归属和迁移时间 `harnessSessionOrigins`、旧 Coda 转录副本索引 `harnessHistoryCopies` 一次写回。远端会话保留原主机和远端目录。保存设置时若原文件夹重新成为项目、搬去的位置已经不是项目，同一次写入把会话、归档和副本索引收回来。

[旧 Coda 会话](./src/history/storage.rs)从新旧目录读取，按会话头确认原工作区，保留原件。副本在应用数据目录的 `harness/history` 中，随项目继续迁移。[桌面历史入口](./src/desktop/history.rs)按文件名和会话实例识别迁出的原件，迁回时优先使用副本的归档和名称。目录里有 `.coda.json` 的是 Work 工程，原件照常列出并优先。读不出内容的旧会话留在原处。

[kernelTurn](./src/kernelTurn/mod.rs) 执行外部内核的一个回合：只订阅该会话的事件，投递提示后收到结束为止。Bot 单聊、Science 单聊与联调来信共用，正文、工具、授权和提问怎么处理由调用方决定。[历史交接](./src/kernelTurn/history.rs)按预算从最近往前取原文，[提问](./src/kernelTurn/questions.rs)逐题转成普通提问卡，提问不能创建授权。

Harness 的主人消息经 [ownerPrompt](./src/routes/harnessAcp/mod.rs) 发出，先核对镜像里有没有待审的改动，再接上旧 Coda 会话的[对话记录](./src/routes/harnessAcp/handover.rs)。[联调来信](./src/routes/harnessRemote/linkTurn.rs)由宿主选会话、取原文、固定逐项确认。会话之间的消息见 [harnessSessions](./src/routes/harnessSessions/mod.rs)。

### 后台续跑

例行任务批准后的补跑复用 `BotScheduler::routineResumer`。插件只传递已处理的请求和批准说明，调度器复核目标、账号与停用状态。QQ 接收者和备选模型来自同一登记快照，补跑时原接收者失效则终止。

`plugins/background/qqOfficial.rs` 负责连接、投递和任务生命周期。其私有模块分别处理[消息投影](./src/plugins/background/qqOfficial/message.rs)、[群聊上下文](./src/plugins/background/qqOfficial/context.rs)、[模型选择](./src/plugins/background/qqOfficial/model.rs) 和[二维码编码](./src/plugins/background/qqOfficial/qr.rs)。这些模块不持有宿主或连接。

`desktop/background.rs` 向后台注入 QQ 线程查询、记忆、入站回合与邮箱投递能力。`desktop/mailbox.rs` 核对主会话与忙碌状态，服务端在同一写锁内去重、追加。`NativeServices` 只保留投递接口的弱引用。

### 权限连接器

`DesktopHost::permissionContext()` 提供同一实例的状态目录、记忆库、登记表和实时开关校验。审批层不再持有完整桌面宿主。待批卡写入使用既有停服守卫，等待重试期间不占用守卫。

### 会话目标

`goalState.rs` 持有会话目标格式、状态转换、分支还原及请求上限。历史投影和事件展示只使用这一层。`goal` 保留续跑决策、工具执行器和 `goal::state` 导出。

### 回合错误与提问

[研讨历史](./src/routes/science/sessions.rs) 在提交时核对文件版本，超过 16 MiB 时保留原件。保存失败通过现有错误事件返回。席位追问在调用模型前核对轮次，保存时沿用发起版本，归档处理、并发追加与旧圆桌迁移遵循[科研设计](../../docs/scienceDesign.md#42-锁并发与轻量混合检索底座)。

[科研单聊入口](./src/routes/science/chat.rs) 和[圆桌入口](./src/routes/science/roundtable.rs) 共用会话载入、用户消息和运行登记。单聊由外部内核回答，线程的打开、补历史与自带工具的记录见 [kernel](./src/routes/science/chat/kernel.rs)，论文工具的审批与结果见 [toolCalls](./src/routes/science/chat/toolCalls.rs)，设计见[外部内核](../../docs/externalKernelDesign.md#6-science)。圆桌仍直接调用模型。[轨迹记录](./src/routes/science/chat/trajectory.rs) 按轮次保存文本、思考与工具块的顺序和时间。圆桌的事件顺序及中断快照见 [events](./src/routes/science/roundtable/events.rs)。

`turnError.rs` 集中定义执行错误和网关、存储、内核错误的映射。不带模型状态码的本地失败不再提示切换模型。`turn::TurnError`、`driver::KernelFailure`、`driver::ToolStopped` 保留原公开路径。HTTP 和事件封装仍归入口层。`interactions` 共同定义提问接口与单次回答凭据，审批只消费通过来源核对的回答。

## 工具和插件

### 工具策略与绑定

文件工具异步执行时复用 `FilePolicySnapshot`。回合与 MCP 经当前宿主的 `ToolAccess` 和弱绑定的应用路由访问同一文档管理器，每次操作同时核对页面与原生会话打开的路径。

[文本写入](./src/files/mod.rs)的 `write` 默认用 `WriteMode::Exclusive` 原子新建，同名返回 `EEXIST`。仅显式传入 `overwrite: true` 时允许整文件替换。局部 `edit` 仍核对原文件摘要。

回合准备阶段核对未决工具记录。一次目标确认的 128 次生成预算由首轮和续跑共享，不改变无目标普通回合上限。用量账本按模型目录的实际价格分项统计未计价 Token。

[回合目录](./src/desktop/catalog.rs) 依次核对文件授权、发现插件、登记工具、选择可见集合，再交给 [Live](./src/desktop/catalog/active.rs) 激活。插件、记忆和回合工具在 [register.rs](./src/desktop/catalog/register.rs) 登记，页面、应用操作及协作工具由 [host.rs](./src/desktop/catalog/host.rs) 绑定。[selection.rs](./src/desktop/catalog/selection.rs) 区分临时会话、团队白名单和普通回合可展开工具。

`Scope::capture` 从同一宿主取得目录、插件、账号范围和打开文档的查询入口。普通回合与群成员从同一请求上下文取来源和租约，群成员沿用房间已固定的 Bot 根。协作工具读取本回合的 Bot 文件、委派深度与可选中继身份。临时会话只在实际绑定时提供运行目标，不装配桌面操作、外部 MCP 和协作入口。

`RegisteredTools` 用有序清单保留声明顺序，按工具名将执行器、标签与执行模式绑定为一条记录。重名时拒绝新绑定。动态展开只从当前声明和已绑定的展示字段生成描述，仍须核对版本、插件代次及当前权限。

[目录检查](./src/desktop/catalog/state.rs) 在一次装配或文件策略计算中只读一次设置，用同一份内容决定权限和工作区模式。仅构造文件策略时跳过只读应用操作表。每次新调用、授权和动态展开仍重新核对。外部插件与科研工具在执行前重新取设置，模块状态和本次审批都用该次读取结果。文件策略只在需要时获取打开的文档路径，不持有页面控制器。

[文件策略](./src/files/mod.rs) 在执行前通过 `FilePolicyProvider` 取得当前快照，文件执行器通过 `asPolicy()` 借用路径、打开文档和内置技能集合。普通回合和对外 MCP 共用 [Review::filePolicy](./src/desktop/catalog/state.rs) 从审查结果取得这些集合，仍按各自入口实时检查工作区模式。旧的 `driver::DriverFilePolicy` 导出指向同一类型。

安装器、保护路径、节点、扩展及团队管理共用 `packages/bot/data/builtinNames.json` 保留名。开发态从 [plugins/skills](../../plugins/skills/readme.md) 同步内置技能，节点、文件扩展和团队从构建产物识别。外部源码与系统保留 ID 冲突时拒绝覆盖，已有文件和配置不做自动迁移。内置工具恢复继续按当前构建已注册的 ID 处理。

`policy/dto.rs` 定义 `BotToolPolicy` 和 `ToolGroup` 的序列化形状，`tools` 保留原导出、运行时来源核对、绑定过滤和分组展开。策略只提供候选范围。

非空 `OwnerApproval` 只能由审批模块签发。`approval/capabilities.rs` 统一能力集合运算。`plugins/grant.rs` 继续核对制品摘要、版本与持久授权，零能力凭据不授予非空能力。

### 插件清单

[构建入口](./src/plugins/services/builder.rs) 统一校验名称和包元数据。[工具构建](./src/plugins/services/builder/tool.rs) 先试加载，自动说明按实际导出项重新生成并二次打包。[技能构建](./src/plugins/services/builder/skill.rs) 复用规范化正文和附加资源完成打包及可选安装。

[原生工具契约](./src/plugins/builtin.rs) 由插件宿主定义，[内置工具](./src/builtinTools/mod.rs) 实现并注册。外壳把 `builtinTools::catalog` 交给 `PluginRuntimeConfig.builtins`。安装器用 `ToolInstallation` 绑定运行时与发行目录，离线调用显式提供编译期目录。设置列表在一次请求内复用发行名，安装、卸载和执行重新检查当前状态。

[回合能力](./src/plugins/toolAccess.rs) 按产品特性提供权限连接器、Harness 和协作空间的调用入口。桌面负责装配，后台调用没有页面回合能力。

`plugins/metadata.rs` 统一安装名称、节点、扩展、工具客户端与旧版工具清单的严格解析。安装同步和管理路由复用名称、版本、配置表单及内容校验。路由负责内置身份与错误响应，解析成功不授予运行权限。

`plugins/installer.rs` 负责包的安装顺序、持锁范围与即时回滚。[归档处理](./src/plugins/archive.rs) 解析 ZIP 和 TAR，[事务恢复](./src/plugins/installRecovery.rs) 负责日志及重启后的恢复。两者都不依赖安装器或插件运行时。[制品摘要](./src/plugins/artifact.rs) 供安装、管理和历史迁移使用，[表单遍历](./src/plugins/configRules.rs) 共用子项和条件分支的访问顺序。

### 工具声明与适配

[B 站工具](./src/builtinTools/biliEyes.rs) 的声明和执行共用参数字段集合。列表与搜索见 [browse](./src/builtinTools/biliEyes/browse.rs)，分 P 选择、详情和评论见 [video](./src/builtinTools/biliEyes/video.rs)。[弹幕](./src/builtinTools/biliEyes/danmaku.rs)、[字幕](./src/builtinTools/biliEyes/subtitles.rs) 和[截帧](./src/builtinTools/biliEyes/frames.rs) 各自处理数据解析与回退。临时视频在截帧返回后清理，只有明确标为封面回退的结果才以封面代替帧列表。

[QQ 网关](./src/plugins/background/qqOfficial/gateway.rs) 负责单次连接、心跳、就绪和事件分派。重连等待与订阅轮转由后台实例的 `gatewayLoop` 处理。

[QQ 官方工具](./src/builtinTools/qqOfficial.rs) 保留规格、配置和动作分派。连接状态与联系人由 [connection](./src/builtinTools/qqOfficial/connection.rs) 处理，消息筛选、已读与群记忆查询由 [messages](./src/builtinTools/qqOfficial/messages.rs) 处理。[policy](./src/builtinTools/qqOfficial/policy.rs) 负责回复策略和主动评估，[images](./src/builtinTools/qqOfficial/images.rs) 处理工作区附件，[send](./src/builtinTools/qqOfficial/send.rs) 选择发送渠道和回复序号。

画布操作声明归 `builtinTools/canvas.rs`。媒体描述符、权限裁剪和动作映射归 `builtinTools/mediaGeneration/operations.rs`。注册表复用它们并保留原有媒体导出及后备执行器。

### 浏览器协议

`browserProtocol.rs` 定义单步和多步任务参数。内置工具、Harness 与 Science 的 `coda-browser` 复用 [浏览器控制器](src/builtinTools/browserAgent.rs)，宿主桥和控制器内部只接收单步动作。控制器在只读观察后也核对控制权，后续请求失败保留已结算用量。模型选择与返回格式见[浏览器任务委派](../../docs/browserUseDesign.md#37-会话模型与高层浏览器任务委派)。

### 协作工具包

协作空间授权收件箱归 `workspaceCollab` 持有。`HostCfDeployCardBridge` 通过回调发出脱敏进度值，内置工具负责文本和详情组装，不向协作模块传入执行驱动。

Work 工具包只保存查询协作空间的回调。装配层弱持有当前宿主，每次请求都重新核对平台与 Work 安装状态，宿主释放后不再提供协作服务。

### 媒体动作

[原生 FFmpeg](./src/builtinTools/ffmpeg.rs) 与 FFprobe、转写共用 [WorkspaceFiles](./src/files/paths.rs) 的相对路径解析，C1 挂载和执行器使用同一授权根。滤镜输入别名映射仅随桌面[执行器](./src/executors/ffmpeg/mod.rs)编译。执行器在创建截图目录和启动转码前核对写租约，释放写锁前检查文件输出。`outputs` 提供相对路径和字节数。序列汇总新增或大小、修改时间发生变化的匹配文件，`null` 复用器不计入文件输出。

[媒体执行](./src/media/tasks/execution.rs) 直接接管原任务预留，从中取得工作区、请求编号和取消令牌。恢复时核对原模型和上游编号，收到新编号后先登记再保存。素材写入和补偿仍共用同一批写入许可，任务结束或被取消时按原登记编号释放。

[媒体插件的 B 站音源](./src/builtinTools/mediaGeneration/bilibili.rs)在本机解析和提取，复用[音乐来源上传](./src/routes/music/upload.rs)及收据，见[媒体兼容层](../../docs/mediaCompatibilityLayer.md)。

媒体实例只接收已解析的音乐操作。`routes/music/service.rs` 在宿主装配时注入当前账号与工具配置，复用工程绑定、上传和作品目录操作。插件入口仍从 `ServiceContext` 取得已授权工作区。

## 记忆和持久化

### 记忆与模型

`memory/embedding.rs` 负责向量检索降级、后台索引调度和租约核对。`model/embedding.rs` 只提供已绑定的自定义向量请求，凭据、供应商和目标地址保留在模型层。

[model/catalog.rs](./src/model/catalog.rs) 提供统一文本模型目录和无凭据的快照。关联条目保留站点、账号显示名、关联编号及模型原名，选择和发送使用包含来源与版本的完整模型编号。页面只在 `desktop/reads/models.rs` 转换响应和缓存标志，插件调用继续按原来源与刷新要求读取。

### 记忆整理

`desktop::memory::{tickIfDue, runConsolidation, runTargetConsolidation}` 负责周期、目标枚举和模型选择。`memory::consolidate` 在锁内读取快照，释放锁后才为非空目标请求模型，提交前复核版本和租约。旧的调度调用点需从 `memory` 改为 `desktop::memory`。

### QQ 会话记忆

`qqChatMemory` 按白名单选择会话和受限快照。`desktop/memory/qq.rs` 通过 `ChatMemoryHost` 绑定主 Coda 目录、设置、会话库及群提炼请求，不让 QQ 记忆模块读取完整宿主对象。

### 模型用量

[用量账本](./src/usage.rs) 独立负责 `dailyUsage.json` 的校验、聚合及异步写入。并发写在同一 `WriteQueue` 中有界排队，锁内按同一作用域读取并原子替换。记录按收到用量时的本地日期归档，未计价量单独累计，解析失败保留旧文件。HTTP 路由只负责本机主人准入、参数及错误映射。媒体与账本共用 [定价判定](./src/pricing.rs)。

### 设置存储

`settings.rs` 是 `settings.json` 的唯一写者。`readOptionalJson` 只将不存在的文件视为缺失，`readJson` 要求顶层为对象。`policy/protection.rs` 统一生成审查、插件挂载和媒体执行器的受保护路径。启动清理与按键更新共用锁内事务，坏文件保留原样。路由保留设备限制和节点菜单逻辑。节点卸载先释放节点文件锁，再在一次设置事务中更新菜单并移除对应配置。

### 宿主私有文件

`privateFile::writeAtomicFile` 只做同目录临时写入、权限设置、同步与原子替换，沿用 Windows 专属访问控制和 Unix 文件权限。路径来源、队列和业务锁仍归各调用方。

## 产品特性门控

- 默认 feature 为 `default = ["bot", "work", "harness", "science", "news", "remoteDesktop", "deviceScreen"]`（供 Coda Bot 桌面全能力使用，前端登记路由见 [API 清单](../../packages/contracts/frontendApi.json)，含 5 条模块独立窗口路由 `/api/desktop/window/{open,focus,close,list,post}`（`desktopPost` 守卫，经 `Shell::{openModuleWindow, focusModuleWindow, closeModuleWindow, listModuleWindows, postWindowMessage}` 交给外壳，移动端默认回报不支持；连接另一台电脑时仍由本机执行）、`POST /api/bot/group/send`、`GET /api/bot/group/events`、`POST /api/bot/group/stop`、`GET`/`POST /api/agent/goal`、`GET`/`POST /api/desktop/startup`、`GET /api/browser/sessions`、`POST /api/browser/close`、11 条 `/api/docs/*` 文档会话与转换路由、19 条 `/api/remoteDesktop/*` 与 17 条 `/api/news/*` 路由）。
- `bot = ["docsSession", "docsPpt", "coda-docs/full"]`：控制 `/api/bot/*`（含 `/api/bot/workbenchResult`、`/api/bot/state`、`/api/bot/list`）、Bot 定时调度挂载，以及内置个人伴侣与社交连接器（`fishPet`、`mailbox`、`qqOfficial`）、权限连接器 `permissionConnector`（`src/permissionConnector.rs`：IM 与例行任务的长期授权、群聊主人身份、待批请求与批准后续跑）和 `BackgroundPlugins` 后台协调器，并开启完整文档会话路由（含 PPT）。
- `work = ["dep:coda-work", "docsSession", "docsPpt", "coda-docs/full"]`：链接 `coda-work` 与 `coda-docs/full`，控制 `/api/workbench/*`、`/api/docs/*`、57 条业务 + 6 条工具包管理 `/api/workspace/*`（`src/routes/workspaceCollab/`）、`/api/nodes/*`、`/api/ext/*`、`/api/agents/*`、`/a2a/*`、`/api/workspaces/projects/{list,save}` 及原生内置协作空间工具组 `"workspace"` 与可自由开关的协作空间导入插件 `"notionImport"`（`src/builtinTools/{workspace,notionImport}.rs`、`src/workspaceCollab/`、`src/workspaceToolkit/`）。
- `localKernel = ["dep:coda-local-kernel"]`：链接 [`coda-local-kernel`](../codaLocalKernel/readme.md)，由 `harness` 与 `science` 带上，`bot` 不单独打开。控制 `routes/harnessAcp/` 的 19 条外部内核路由、`routes/harnessKernels/` 的内核管理路由、本机模型桥 `modelBridge/`、工具注入 `kernelToolkit/`、外部内核回合 `kernelTurn/`、受控浏览器工具包 `browserToolkit/` 与 `grantToken.rs`。独立 Science App 因此有本机内核，但不带 SSH 和同步。
- `harness = ["localKernel", "dep:coda-harness", "coda-core/harnessSsh"]`：链接 `coda-harness`，控制 `/api/harness/*`（含 4 条签名包管理路由、5 条手机接力路由、`routes/harnessGit.rs` 与 `routes/harnessGit/` 的 9 条 Git 路由 `/api/harness/git/{status,diff,branches,checkout,files,stage,unstage,discard,commit}`（`status` 支持 `summaryOnly=true` O(1) 摘要与 `repoRoot` 返回，`diff` 支持 `oldPath` 重命名对比，`checkout` 放宽至 300 秒并检测 `index.lock` 返回 `409`，`files` 见 `routes/harnessGit/files.rs`：只返回工程内文件的相对路径，Git 工程列出已跟踪与未忽略的文件，其余目录有界遍历并跳过依赖与构建目录，都不含已删除文件与符号链接，最多 50000 个，不完整时 `truncated=true`）、`routes/harnessRemote/` 的 95 条远程 VPS/联调/远程 CC 路由（均已登记 `frontendApi.json`）），并启用 `coda-core` 的 Harness SSH 钥匙串作用域；独立 `product-harness` 只链接 `coda-docs/read` + `desktopWorker`（不启 `docsSession`）；iOS 不启用该 feature，移动端宿主不创建、也不关闭远程与内核中枢。
- `science = ["localKernel", "dep:coda-science", "docsSession", "coda-docs/pdf", "coda-docs/word"]`：链接 `coda-science`、`coda-local-kernel` 与 `coda-docs/session`，控制 `/api/science/*`（含 4 条签名包管理路由与 57 条科研工作区业务路由，共 61 条前端登记路由；单聊路由 `/api/science/chat/{kernel,option,stream,answer,stop}` 由外部内核执行；含 `routes/science/sessions.rs` 研讨会话创建、重命名、归档与已归档删除——删除仅放行已归档非运行会话并列入 `pairedLocalOnly`、先清理遗留 `rt-*.json` 再删 `sci-*.json`，以及 `routes/science/manuscript.rs` 复用 `coda_science::manuscriptFormat` 与 `coda_docs::extract` 实现 36 种格式分层直编/兼容预览、`.coda/science/backups/` 首写备份、`upgradeDocx` 升级、`applyTrackChanges` 原生修订写回与 8 种导出）、`/api/docs/*` 文档会话路由及 Coda for Science 三态门控（未启用时 `DesktopHost::science()` 固定返回 `ScienceState::Missing`）。
- `docsSession = ["coda-docs/session", "coda-docs/word", "coda-docs/excel"]` / `docsPpt = ["coda-docs/ppt"]`：控制 `src/routes/docs/mod.rs` 的 11 条 `/api/docs/*` 文档会话与转换路由（`open`、`close`、`readRange`、`asset`、`tile`、`search`、`patch`、`save`、`create`、`export`、`events`，支持 PDF 增量追加保存与跨文件提取/拆分/合并、Markdown/Word/Excel/PPT → PDF 生成、Markdown/JSON 模板化生成 `.pptx`、PPT 宿主侧 `workspacePath` 安全换图水合、`EXVP` 二进制视口帧与调研 `.xlsx`/`.docx` 无状态导入导出）、原生内置文档工具组 `"documents"`（`src/builtinTools/documents.rs`：`docInspect`/`docRead`/`docRender`/`docEdit`/`docCreate`/`docProposeChanges`，全线支持 Word/Excel/PDF/PPT）与 `Control::docsManager()` / `shutdownDocs()`；活跃会话规范路径并入 `desktop/catalog.rs 的 documentPaths` 写保护，使 `files.write` / `edit` 拒绝绕过会话覆盖已打开文档。
- `remoteDesktop = ["coda-core/remoteDesktop"]`：受非移动目标 `not(target_os = "ios")` 门控，启用宿主机桌面远程控制控制面（`src/remoteDesktop/`）与 19 条 `/api/remoteDesktop/*` 原生路由（`src/routes/remoteDesktop.rs`），由桌面 Coda Bot（`product-bot`）启用；原生 iOS与独立桌面 App 均不编入该控制面，媒体面隔离在独立 crate `crates/codaRemoteDesktop`（重依赖不进本 crate）。
- `deviceScreen = ["dep:coda-device-screen"]`：非移动目标的设备屏幕宿主侧（`src/deviceScreen.rs`）与 4 条 `/api/deviceScreen/*` 路由。
- `news = ["dep:coda-news"]`：链接 `coda-news`，控制 `/api/news/*` 17 条资讯、本地订阅与只读 Agent 脉搏路由（`src/routes/news/`），并在不依赖 `science` 的前提下单独通过 `--no-default-features --features news` 编译。

## 模块分区

| 分区 | 目录 / 文件 | 核心职责 |
| --- | --- | --- |
| **宿主组合与路由入口** | `src/desktop/`、`src/mobile/`、`src/dispatch.rs`、`src/routes/`、`src/loopback.rs` | `DesktopHost`、`MobileHost`（iOS 进程内宿主与接力）、`routesWithRegistry`、`NativeDispatch`（对话流式端点）与 `ControlRoutes`（全部 `/api/*` 业务路由，含 `routes/workbench.rs` 通用模块包管理、`routes/workspaceCollab/` 协作空间业务路由与 `routes/science/` 科研业务路由）；`DesktopHost` 的回指边（`OperationRouter`、`dispatch`、`runs`）、`NativeServices::desktopHost` 与 `InboundRouter::controlRoutes` 经 `Arc`/`Weak<dyn Any + Send + Sync>` 安全类型擦除断开具体类型环，避免 rustc 在 `async fn` 借用检查期展开自反 `Send`/`Sync` 图 |
| **协作空间、科研与资讯集成** | `src/workspaceCollab/`、`src/routes/workspaceCollab/`、`src/science/`、`src/routes/science/`、`src/routes/news/` | `WorkspaceHub`（持有唯一 `WorkspaceAdapter`、`CfDeployer`、`NotionImporter` 与 `CfCardRegistry` 预检交互等待通道）及 57 条业务 + 6 条工具包管理 `/api/workspace/*` 原生路由（唯一登记表 `routeTable` 与穷举的 `Op::binding()` 把每条路由归入工具或「只给真人」；`localClient` 与 `devicePolicy` 守卫、`{ code: 0, data, message }` 信封与 `409` 冲突数据透传）；`coda-science`、`ScienceRunRegistry`、Science 三态门控与 57 条 `/api/science/*` 科研工作区业务路由；以及 `coda-news` 懒初始化 `NewsDb` / `NewsOutbound`、17 条 `/api/news/*` 路由（含 `ModelAuthority` 伴读 NDJSON 流、`MemoryStore::addNewsMemory` 沉淀与不触发懒创建的 4 源只读 `agentPulse` 脉搏流） |
| **对话回合与历史** | `src/turn/`、`src/driver/`、`src/events/`、`src/steering.rs`、`src/profile.rs`、`src/history/`、`src/management/`、`src/activity.rs` | Bot / Work / 临时会话共用的回合驱动、NDJSON 事件流（含通用流式思考链过滤 `events/thinkingFilter.rs`、轨迹语义轨道分类 `events/lane.rs` 与 `events/snapshotStream.rs` 快照+增量订阅原语；实时与历史投影透传 `lane`、`startedAt`、`durationMs` 供多轨轨迹图使用，Science 单聊 `routes/science/chat.rs` 按轮次保存交错顺序，`routes/science/sessions.rs` 读取历史时还原 `parts`）、插话队列（含群聊实时增量注入 `groupLiveUpdate`）、C3 v2 历史树（含 `history/roomMessage.rs` 群聊消息读写投影与 `appendHostFast`、`LockKind::Owner` 会话占有锁 + 原文件 SHA-256 CAS + `PATCH /api/agent/archive` 会话归档状态 + `GET`/`POST /api/agent/goal` 目标管理 + 旧会话转换）及全局资源活动租约表 `ActivityRegistry` |
| **无主持实时群聊** | `src/groupRoom/`、`src/desktop/groupMember.rs`、`src/routes/bot/group.rs` | `GroupRoomHub` / `GroupRoom` 去中心化群聊引擎：确定性 `@` 解析、`[NO_REPLY]` 首字门控、单写者 `RoomLogWriter`（20–30 条锚定窗口 + 滚动群纪要）、两段式 `2s/15s` 防抖合并、成员独立 FIFO 队列与 4 层 / 48 条原子级联护栏、每成员单 `MemberWorker`（沿用成员自身模型/思考/人设/工作区/插件/记忆）、原生 `replyInGroup` 与 `interruptGroupMember` 工具、3 条 `/api/bot/group/{send,events,stop}` 路由（详见 [`docs/botGroupChatDesign.md`](../../docs/botGroupChatDesign.md)） |
| **持久化会话目标** | `src/goal/` | 持久化会话目标状态归约、预算与空转熔断、`updateGoal` 宿主工具 |
| **权限审查与页面交互** | `src/policy/`、`src/approval/`、`src/interactions.rs` | 预热多 worker `PolicyPool`（无状态进度评估 `evaluateProgressNote` 与 `reviewToolCall`）、签发一次性执行许可 `TurnApproval`、维护回合污点与可跨成员共享的 `LocalFingerprints`、结算主人授权卡/提问卡（支持通用 `QuestionChannel` 超时与 `questionSettled` 事件）/模型选择卡与工作台页面桥调用 |
| **模型、上下文与记忆** | `src/model/`、`src/context/`、`src/memory/` | `ModelAuthority` 逐次复核模型授权（含 `BoundModel::rebind` 按同安全上下文重绑提取模型；回复已计费，只有确认授权失效才作废，暂时核对不了不算）并记录 `dailyUsage.json`；请求前消息裁剪投影、Token 估算与压缩（`RequestPurpose::Compaction` 在 `preflight` 与 `complete` 双点复用无生成副作用的旧工具输出裁剪及超窗从旧到新渐进截短；首轮本地预检或上游上下文超长触发一次溢出压缩并更换内核 `runId` 重跑、抑制重复首条 `userMessage`）；基于 `rusqlite` 的双库四档分层记忆 `MemoryStore`（主库 `memory.db` + 独立遗忘池 `ephemeral.db` + 旁路游标表 `extractionCursors`；本机磁盘用 WAL，论文工作区位于 Windows 网络共享 / WSL 时两库经 `coda_core::storage::UncSqliteShare` 换用对应 VFS 与 `DELETE` 日志，每次 `lock()` 都进入同一把跨进程锁；Science 单聊与圆桌在工作区记忆库打不开时把原因写进提示，不再静默去掉 `memory` 工具、`.memory/MEMORY.md` 双向同步、周期睡眠整理器 `MemoryConsolidator`、支持 `extractorModelId` 压缩提取降级与旁路提取调度器 `SidecarExtractor`（`memory/{secret.rs,slice.rs,sidecar/}`、`desktop/execution/sidecar.rs`、`ExtractionMode`/`ExtractionOutcome`）及加权 RRF 向量混合检索） |
| **工具注册、原生内置工具与执行器** | `src/tools.rs`、`src/builtinTools/`、`src/registry/`、`src/files/`、`src/shell/`、`src/executors/` | `ToolCatalog` 供 Bot、Work 与对外 MCP 共用。运行 `bun run map --tools` 查[注册表](./src/builtinTools/mod.rs)与编译特性。[保留名](../../packages/bot/data/builtinNames.json)用于冲突保护。`files` 负责本机文件，`workspace` 负责协作空间，`documents` 负责原生文档。终端、受控浏览器、FFmpeg、ASR 与科研工具由各自执行器承接 |
| **自定义 v2 插件与后台连接器** | `src/plugins/` | `PluginRuntime`、`PluginServices`、受 `bot` feature 门控的 `BackgroundPlugins`（`mailbox`/`qqOfficial`/`fishPet`）、`oxc` 隔离子进程编译器与安装器（`<data>/toolsV2` 专供用户自定义 v2 工具插件；内置工具一律在 `src/builtinTools/` 原生实现，见 [`nativeToolsAndRustBuildDesign.md`](../../docs/nativeToolsAndRustBuildDesign.md)） |
| **MCP 与多智能体协作** | `src/mcpClient/`、`src/mcpServer/`、`src/delegation/` | 外部 MCP 客户端 `McpClients`（stdio/HTTP/SSE/DXT）；对外 `McpHost`（`/mcp`、独立回环端口与 `--coda-mcp-stdio`（`--runtime` 模式在本机宿主进程退出时自动结束）；`/mcp` 另认 Harness 远程工具包的 `coda_hrt_`、桌面受控浏览器工具包的 `coda_brt_`、协作空间工具包的 `coda_wst_`、工程记忆的 `coda_mem_` 与论文工具包的 `coda_sci_` 作用域授权，会话与凭据身份绑定，吊销即关会话）；`runTeam`、Work 子代理 `subAgent`（`fresh` 缺省与 `context: "fork"` 分叉模式，见下文要点与 [`docs/subagentForkDesign.md`](../../docs/subagentForkDesign.md)）与远端 A2A（凭据仅存系统钥匙串） |
| **桌面远程控制（控制面）** | `src/remoteDesktop/`、`src/routes/remoteDesktop.rs` | 仅非移动目标 `remoteDesktop` feature 启用：`RemoteDesktopManager` 状态机、`SecurityStore`（宿主机持久 DTLS 证书与 365 天有效期校验、双向指纹固定、短码、设备信任、无人值守 6–8 位 PIN 挑战应答与审计）、`SettingsHandle`、跨平台能力探测与媒体工作进程监管 `workerClient` 及 19 条 `/api/remoteDesktop/*` 原生路由（详见 [`src/remoteDesktop/readme.md`](src/remoteDesktop/readme.md)） |
| **设备屏幕（宿主侧）** | `src/deviceScreen.rs`、`src/routes/deviceScreen.rs` | 独占 `<data>/deviceScreen/settings.json`，按设置启停[工作进程](../codaDeviceScreen/readme.md)，为新设备建配置，经 `Shell::showDeviceScreen` 在虚拟屏上放置界面。意外退出后重启，1 分钟内连续 3 次则停止 |
| **媒体任务与文档引擎集成** | `src/media/`、`src/files/`、`src/routes/docs/` | `MediaTaskEngine`（`.coda/tasks.json` 单一写者）；`WorkspaceFiles::executeAsync` 经 `coda-docs` 对 24 种二进制/格式文档异步隔离子进程抽取并缓存分页（≤ 32 MiB 进程内缓存，`/api/ai/generate` 与 Science 路由同步改用 `coda-docs`）；`routes/docs/mod.rs`（`docsSession` feature）承载 11 条 `/api/docs/*` 会话/转换路由、EXVP 二进制视口帧与 NDJSON 事件流，并与 `desktop/catalog.rs` 的 `documentPaths` 联动写保护。`documents` 工具仅在有可写编辑器时允许只改内存，工具取消时回收本次临时引用 |

## 路由与编译期内嵌要点

[桌面路由](./src/routes/desktop.rs) 在分派前按入口核对调用来源，文件与目录选择共用路径规范化逻辑。[剪贴板](./src/routes/desktop/clipboard.rs) 负责文本、图片及原始响应，[自启设置](./src/routes/desktop/startup.rs) 负责读写、持久化和失败回滚。

[ControlRoutes](./src/routes/mod.rs) 的 `serve` 组装请求来源和响应，`dispatchRoute` 在读取正文前执行统一的设备准入，再分派到专用处理器或 `jsonRoute`。各处理器继续检查本机限制、入参和业务权限。文件、音乐与其余路由共用 `Out`，流式输出直接交还原始响应。


- **工具组展开**由 `src/tools/groups.rs` 按本分支 `codaToolGroups` 的组序重建。声明先列常驻工具与 `loadTools`，再按展开顺序追加各组，组内沿用目录注册顺序。每次更新仍按当前目录与授权筛选，`src/desktop/catalog/active.rs` 按新修订绑定执行器。组序不授予执行权限。
- **新增或修改路由**：统一在 `src/routes/mod.rs`（`Route::lookup`）或 `src/dispatch.rs` 登记，必须复用 `routes/guard.rs`（`devicePolicy`、`localClient`、`appRequest`）、`routes/workspace.rs`（`resolveWorkspace`，统一借助 `coda_core::path` 规范化并兼容 WSL UNC）、`routes/files/fsPath.rs` 及 `routes/files/pairedGuard.rs`，不得手写绕过守卫。其中 `GET` / `POST /api/desktop/startup`（`routes/desktop.rs`，`desktopPost` + `localOwner` 本机独占、`Control::startupLock` 串行化且写盘失败回滚系统自启项，同步登记于 `packages/contracts/frontendApi.json`）是 `settings.deviceLink.{autoStart, startHidden}` 与系统开机自启的唯一写入口，经 `Shell::{autoStartStatus, setAutoStart}` 同步平台状态；`PUT /api/settings/save` 对 `settings.deviceLink` 只做类型校验，任何来源（含配对与接力）传入的值都被忽略、落盘时始终保留磁盘原值，不经通用设置路由修改系统自启。
- **远程 VPS 路由（`/api/harness/remote/*`，95 条，均登记于 `frontendApi.json`，仅 `harness` feature）**：`src/routes/harnessRemote/mod.rs` 的 `Op::lookup` 只在 `coda_harness::isHarnessRoutePath` 判定为 Harness 路径时匹配，未编入 `harness` 的构建不编译该模块，该前缀与其他未知路径同样落入未接管分支。路由先过 `devicePolicy`（`/api/harness/remote` 已列入 `relayLocalOnly` 与 `pairedLocalOnly`），再过 `guard::strictLocal`（要求 `RequestSource::Local` 且 `appPage && desktop && localClient && localOwner`，GET 与事件流同样适用，不复用对非本机来源放行的 `localClient`）；正文反序列化为 `coda_harness::remote::api` 类型，非空正文须为 `application/json`，普通请求上限 64 KiB、终端输入上限 1.5 MiB，解析错误不回显 serde 文本；`RemoteError` 映射为 `{ code, data: { code }, message }` 信封并带原 HTTP 状态；`GET /events` 以 `events::pipe`（`StreamKind::Persistent` 心跳与响应头）输出 `RemoteHub::openStream` 的 NDJSON，响应体被丢弃时调用 `closeStream`。路由按功能分为：主机（列表 / 新建 / 导入 / 更新 / 删除 / 连接 / 断开，以及探针、远端痕迹统计与清理、后台会话清理 `DELETE /hosts/:id/sessions/:name`、监听端口扫描、额度 `GET /hosts/:id/usage`、自检 `GET /hosts/:id/selfCheck` 与远端助手主机级同意 `GET` / `POST /hosts/:id/helper`）、事件流与订阅、终端（列表 / 新建 / 关闭 / 输入 / 改尺寸、`capture-pane` 历史、文件与截图上传、真人收回控制权 `reclaim`）、本机正向转发、远端文件栏（`POST /hosts/:id/files/{list,preview,upload,download,stage,mkdir,delete,stat}` 与 `DELETE /stages/:id`，路径一律放在 JSON 正文里；`POST /stages/drag` 校验暂存路径后经 `Shell::startFileDrag` 由桌面外壳发起原生拖拽，拖拽结束才返回）、工作树镜像同步（`/sync/bindings`、`/sync/preflight` 与绑定级的状态、设置、暂停 / 继续、同步屏障、熔断、冲突处理与冲突来历、待审、回收目录、对比、历史回流）、工作树切换 / 工程 / 归档、远端 Git 只读审阅 `POST /hosts/:id/git/{status,diff}`、远程工具包外部授权收件箱与对外授权管理（`/toolkit/approvals*`、`/toolkit/grants*`）、远程联调 13 条（`/link*` 与绑定级的来信投递 `linkDeliver`，见 `linkTurn.rs`）、远程终端会话视图 11 条（`GET /terminals/:id/conversation{,/item,/subagent}`、`POST /terminals/:id/compose`、`/cc/sessions*`、`/cc/attach`、`/hosts/:id/cc/history`）与远程 CC 历史批量扫描，以上 95 条均已登记 `frontendApi.json`。`routes/harnessRemote/helperFetch.rs` 在主人同意后从与前端模块包相同的更新源下载助手签名声明与各架构静态二进制，经 `coda_core::update::verifyHarnessAgent`（独立 `harnessAgent` 签名类型）逐项验签并核对大小与 SHA-256 后存入 `<data>/harnessAgent/`。`Control` 在首次使用时创建 `RemoteHub`（目录 `<data>/harness/`），桌面停服路径经 `Control::shutdownHarness()` 关闭全部终端与 SSH 连接。
- **本机外部内核路由（`/api/harness/acp/*`，19 条，仅 `localKernel` feature）**：`POST /sessions/:id/action` 把内核操作（`KernelAction`）转交 [Grok Build](../../docs/harnessAcpDesign.md#grok-build)（改名）、[`dsh`](../../docs/harnessDshDesign.md) 或 [Codex](../../docs/harnessCodexDesign.md#24-本机与远程) 的中枢，`agy` 返回 `404 ACP_UNSUPPORTED`。Harness 与 Science 的桌面页面共用，Science 的回合走 `/api/science/chat/*`。发送消息与会让内核开工的操作先过 `requireReviewed`，工作区有待审的远端可执行配置或 Agent 指令时返回 `409 SYNC_REVIEW_REQUIRED`。路由先过 `devicePolicy`（`/api/harness/acp` 已列入 `relayLocalOnly` 与 `pairedLocalOnly`），再过 `guard::strictLocal`（GET 与事件流同样适用）；覆盖状态探针（`GET /status`）、账号额度（`GET /usage`）、非机密设置（`PATCH /settings`）、官方认证与登出委派（`POST /auth`、`POST /logout`）、会话管理（`POST /sessions/{list,create,open,close}`、`POST /sessions/:id/fork`）、配置与交互（`POST /sessions/:id/{config,prompt,cancel,permission,elicit}`、`POST /sessions/:id/models/refresh`（`dsh` / `codex` 触发重算 Coda 模型目录，`agy` 返回 `404 ACP_UNSUPPORTED`））及单条多路复用事件流（`GET /events`，走 `events::pipe` + `StreamKind::Persistent`）。所有路由接受可选查询参数 `vendor=agy|dsh|codex`（缺省 `agy`，非法值 `400 ACP_VENDOR_INVALID`），按供应商选中对应中枢与事件流；[Kernels](./src/routes/harnessAcp/kernels.rs) 按供应商懒初始化 `coda_local_kernel::acp::KernelHub`（`agy` 与 `dsh` 是 `AcpHub`，`codex` 是 `CodexHub`，`dsh` 与 `codex` 接上模型桥，三者共用同一套工具包注入），供应商不支持的操作（`dsh` 的额度、认证、分叉与提问）返回 `404 ACP_UNSUPPORTED`，桌面停服经 `Control::shutdownHarness()` 逐个关闭已创建的中枢并终止其子进程组 / Job Object。
- **会话互通与工作流（`src/routes/harnessSessions/`，仅 `harness` feature，设计见 `docs/harnessSessionToolkitDesign.md`）**：`tools.rs` 执行 `coda-sessions` 的五个工具并弹授权卡，`peers.rs` 把本机内核与远端终端统一成同一组操作，`rounds.rs` 把两种会话记录整理成一问一答，`post.rs` 按收件会话排队投递、把结论交回发起方，`book.rs` 存来往记录、「之后都允许」与自动来往轮数（`<data>/harness/sessionLinks.json`，只留开头摘要，会话编号换成重启后仍有效的）。工作流的派活和叫醒走同一套队列：`plan.rs` 执行另外两个工具，核对计划、开好子会话并弹授权卡，`drive.rs` 派活、跑检查、收结论、叫醒主会话，以及暂停、继续和停止，`flows.rs` 存每步的状态（`<data>/harness/workflows.json`），所有状态变化都在这一把锁里。页面接口 `/api/harness/sessions/*` 共 9 条，列入 `relayLocalOnly` 与 `pairedLocalOnly` 并过 `guard::strictLocal`；来往或工作流有变化时经远程事件流发 `sessions.changed`。
- **Coda News 路由（`/api/news/*`，17 条，仅 `news` feature）**：`src/routes/news/` 的读取、刷新、正文抽取、已读收藏与三口吻 AI 伴读流经 `guard::appRequest` 校验且拒绝移动端（`!isMobile()`）；`/api/news/pulse*`、`/api/news/sources*`（写操作与 OPML 导入导出）与 `/api/news/items/:id/remember`（`isNewsRememberPath`）均列入 `relayLocalOnly` 与 `pairedLocalOnly` 并强制 `guard::strictLocalWith`。`GET /api/news/pulse/stream` 走 `events::pipe`（`StreamKind::Persistent` 20 秒心跳）以 2 秒间隔轮询并保留 25 秒已结束条目状态。
- **Harness 远程 VPS 原生工具（`src/builtinTools/harnessRemote*.rs`，仅 `harness` feature）**：内置插件 `harnessRemote` 提供 24 个 `vps*` 工具，经 `RemoteHub` 操作侧边栏同一套主机、远端原生 TUI、文件栏、端口转发、Git 审阅与镜像同步：`harnessRemote.rs` 是插件外壳，`harnessRemoteCaller.rs` 定义调用方抽象 `RemoteCaller`（租约键、结束令牌、授权通道与外传闸门都从它取，见 `docs/harnessRemoteToolkitDesign.md` §3），`harnessRemoteTerminal.rs`（主机连接、会话、终端与 `vpsExec`）、`harnessRemoteFiles.rs`（文件、端口与 Git 审阅）、`harnessRemoteSync.rs`（同步状态、明细、控制、冲突与工作树工程）按功能分派，授权卡在 `harnessRemoteCards.rs`。只对电脑本机主人在 Coda 与 Work 页面的对话回合展开（`tools.rs` 可见性判定），Harness 里的本机内核会话经下面的远程工具包使用，全局 MCP 令牌的会话看不到，对外只经下面的远程工具包作用域授权开放，工具名保留不得被插件与 MCP 来源占用；开新终端与申请接管每次授权，借用、代答远端对话框、疑似本机内容外传与上传本机文件由执行器弹卡，主人拒绝返回 `OWNER_DENIED`；回合结束经 `runEnd` 统一交还该回合持有的接管与借用。读屏、等待、会话记录与远端命令输出是回合污点源（`approval/guard.rs`），污点回合内的本机高风险操作要主人逐次确认（完全访问模式除外）。同一工具组另有 `vpsSyncStatus`（只读查看镜像绑定状态与待审 / 冲突清单，含远端名字时带污点）、`vpsSyncHandoff`（只传提交：`to=local` 取入并更新本机工作区，切换分支或改用远端历史弹主人卡；`to=remote` 推送且必弹主人卡）与 `vpsWorktreeOpen`（在来源绑定的远端仓库新建或打开工作树并开成本机工作树工程，必弹主人卡，对话留在原工程；打开已有远端工作树时结果里的分支名取自远端，该次结果带污点）。
- **协作空间工具包（`src/workspaceToolkit/`，仅 `work` feature，设计见 `docs/workWorkspaceToolkitDesign.md`）**：`caller.rs` 的 `WorkspaceCaller` 实现 `coda_work::WorkspaceCallerBridge`（Coda 回合走本回合提问通道；本机 MCP 全局令牌、`coda_wst_` 授权与 ACP 注入走外部授权收件箱；本机文件只读授权目录内的普通文件）；`src/workspaceCollab/inbox.rs` 是挂在 `WorkspaceHub` 上的外部授权收件箱（事件流订阅即主人在线，否则 `OWNER_UNAVAILABLE`；最多 20 张待批）；`grants.rs` 管 `coda_wst_` 授权（只存 SHA-256 摘要，对外授权存 `<data>/workspace/toolkitGrants.json`、上限 32 条，经 `privateFile::writeAtomicFile` 写成仅当前用户可读写；ACP 授权只在内存）；`WorkspaceToolkit` 实现 `GrantAuthority`（`WorkspaceMcpSource` 按授权子集与空间范围列工具、经同一执行器调用），网关端口确定时写 `<data>/workspace/toolkitRuntime.json` 供 stdio 桥使用。`mcpServer::access` 按令牌前缀分派授权方；收件箱与授权管理路由在 `routes/workspaceCollab/toolkit.rs`，桌面授权卡为 `apps/desktop/ui/src/components/builtinTools/workspace/workspaceApprovalStack.vue`。
- [本机 Codex 草稿](./src/routes/harnessAcp/mod.rs)由 `createDesktopDraft` 新建，复用空草稿时经 `sessions/open` 对齐[工程权限](../../docs/harnessCodexDesign.md#22-会话恢复与性能)。[手机接力](./src/routes/harnessRelay/kernels.rs)只修改当前会话的权限。
- [Grok Build](./src/routes/harnessAcp/kernels.rs) 由启用了 Harness 的电脑按需装配。桌面与[接力](./src/routes/harnessRelay/kernels.rs)共用本机进程，关闭或移除 Harness 时释放连接。
- [通用 ACP 登记表](./src/routes/harnessKernels/registry.rs)由启用了 Harness 的桌面宿主管理。`GET /api/harness/acp/registry` 提供已登记内核，`GET/POST /api/harness/kernels/registry` 用于查看候选及确认变更。连接按登记标识和工程隔离，发送前沿用镜像审阅。关闭或删除 Harness 后，宿主收回通用内核的进程。
- **本机内核管理（`/api/harness/kernels*`，10 条，仅 `localKernel` feature，`routes/harnessKernels/`）**：Codex、`agy`、`dsh` 的安装、更新、切换与 `dsh` 插件增删，仅限本机桌面主人；每个内核同时一个任务，跨应用用文件锁互斥。下载与校验在 `routes/verifiedDownload.rs`，与 FFmpeg 共用。设计见 `docs/harnessKernelManagerDesign.md`。
- **受控浏览器工具包（`src/browserToolkit/`，桌面 + `localKernel` feature，设计见 `docs/harnessAcpDesign.md` `A-D14`）**：`BrowserToolkit` 实现 `GrantAuthority`（`/mcp` 认内存态 `coda_brt_` 令牌，尊重内置 `browser` 工具的禁用/卸载状态）并由 `kernelToolkit::Injector` 与其他工具包组合注入（独立 `Coda Harness` App 无 `work` feature 同样可用）。`BrowserMcpSource` 复用 `NativeBrowserBridge` 与 `builtinTools::browser` 参数校验/结果规范化，除 `close` 外每次调用标记会话污点；MCP 说明和工具描述按当前内核与模型通道提供委派指引，并经 `addActivitySink`（由 `Injector::setBrowserSink` 接到内核中枢）在每次浏览器操作与授权吊销时回传活跃 `browserSessionId`，使子代理调用浏览器时前端仍能实时联动内嵌小窗与右侧边栏；授权吊销时自动调用 `bridge.closeOwner` 关闭该会话启动的受控浏览器进程。
- **本机模型桥（`src/modelBridge/`，仅 `localKernel` feature，设计见 `docs/harnessDshDesign.md` §5）**：回环 HTTP 服务，让本机内核子进程（`dsh` 模型路由插件与本机 `codex app-server`）用 Coda 账号模型与自定义供应商模型生成，凭据与上游请求始终留在 Rust 里。`server.rs` 是公共核心（`Kernels` 首次使用才在 `127.0.0.1:0` 起监听，dsh 与 codex 共用同一回环端口、按 `Kind` 前缀严格隔离；256 位随机令牌常量时间比较、只认自己入口的路径前缀；`Host` 必须是 `127.0.0.1:<端口>`、带 `Origin` 一律 403 且无 CORS；请求体上限生成 32 MiB、插件上报 8 MiB、实时分片 1 MiB、其余 64 KiB；每个令牌同时 8 路生成，满了排队最多 2 分钟（队列 16 个）再回 429；日志只记路由、状态码、模型、耗时与用量，不记令牌与正文），`dsh.rs` 是 `/dsh/v1/{token,events,report,generate,live,search}` 入口（`live` 收插件批量转述的实时生成分片，只做形状与长度校验后整批交给中枢，回 `204`，不记内容；`search` 按主人选的搜索服务代 `dsh` 联网搜索）并实现 `coda_local_kernel::acp::dshHost::DshModelHost`（登记返回一次性引导令牌与初始目录，插件首个请求换运行令牌，引导令牌只能用一次；登记后或事件流断开超过 30 秒报 `Lost`）；`codex.rs` 是 `/codex/v1/responses` 入口并实现 `coda_local_kernel::codex::host::CodexModelHost`（支持 OpenAI Responses API 请求转换，涵盖 `instructions`、`input` 消息 / `reasoning` / `function_call` / `custom_tool_call` / `*_output` / `input_image`、顶层 `tools` 与 `input` 内 `additional_tools`、`namespace` 与顶层同名工具的双向映射、`custom` 工具适配，以及 OpenAI Responses SSE 流式回写（转换后释放原始请求，按帧直接编码）与 15 秒保活；写出内容之前的失败也以 `response.failed` 交回，见 `docs/harnessCodexDesign.md` §2.1）。`retry.rs` 是两个入口共用的重试，只在写出内容之前进行，每次都告诉主人（规则见 `docs/harnessDshDesign.md` §12.2），其中模型传输自己的重试由 `src/model/retries.rs` 计数。`catalog.rs` 与 `/api/ai/models` 同源（`ModelAuthority::listTextCatalog`）：账号模型归 `coda` 路由、`custom:<供应商>:<模型>` 归 `coda-custom` 路由，只放流式且支持工具调用的文本模型，有思考档位的模型声明 `defaultReasoning`（有 `medium` 取它，否则取不含 `off` 的中间一档，插件据此设 `dsh` 的默认强度，免得请求不带思考参数），内容有变才升修订并经事件流推送，账号与供应商没有变更通知，故靠 `refreshCatalog` 与 20 秒低频轮询（`ACT:`）。`generate.rs` 每次请求按登记目录（有 `.coda.json` 按清单绑定，否则不在工程内）与设备级别 `LocalOwner` 经 `ModelAuthority::open` 授权，模型不在目录里返回 `403 MODEL_UNSUPPORTED`，把 `ModelDelta` / `ModelReply` 写成 dsh 的 NDJSON 分片（用量由 `BoundModel` 写账本；响应头最多等 30 秒首个分片，之后每 15 秒写一个空行保活）；`request.rs` 做请求映射与工具调用配对修复，`failure.rs` 统一错误映射（固定中文文案，不带上游原文）。同一 dsh / codex 会话同一模型复用一个 `BoundModel`，保持 Anthropic 签名思考块与 Responses 推理项在内核传输里的同一次运行内续接（`ACT:`，不回传 `replayState`）。
- **Harness 远程工具包对外开放（`src/harnessToolkit/`，仅 `harness` feature，设计见 `docs/harnessRemoteToolkitDesign.md`）**：`Toolkit` 实现 `mcpServer::access::GrantAuthority`（`/mcp` 认 `coda_hrt_` 令牌，不依赖全局 MCP 开关，仍要求回环 `Host` 与同源 `Origin`），并为 `kernelToolkit::Injector` 签发 `coda-remote` 条目。`src/harnessAccess/mod.rs` 管授权（令牌只存 SHA-256 摘要；ACP 授权只在内存，对外授权存 `<data>/harness/toolkitGrants.json`，上限 32 条；与运行信息文件一样经 `privateFile::writeAtomicFile` 写成仅当前用户可读写：unix `0600`，Windows 受保护 DACL），`secrets.rs` 是外部来源发往远端文字的密钥特征扫描，`ToolkitMcpSource` 是授权会话专用的工具来源（只列子集内的 `vps*` 工具，调用经 `RemoteCaller::external` 走同一套执行器，结果脱敏）。外部来源的主人授权卡由 `RemoteCaller::askOwner` 直接送进 `RemoteHub` 的外部授权收件箱，`OWNER_UNAVAILABLE`、`TOO_MANY_APPROVALS` 原样返回；Coda 回合由 `reviewToolCall` 审的开新终端、申请接管与远端命令，外部来源不经那一层，由执行器补弹卡（远端命令可选「本会话都允许」，按主机）。网关端口确定时写 `<data>/harness/toolkitRuntime.json`（只含进程号与 `/mcp` 地址），对外客户端的 stdio 桥据此找到当前端口、令牌从环境变量读；授权管理路由在 `routes/harnessRemote/toolkit.rs`。
- **本机内核的工具注入（`src/kernelToolkit/`，仅 `localKernel` feature，设计见 `docs/externalKernelDesign.md` §4.4、§6.2）**：`Injector` 实现 `coda_local_kernel::acp::McpInjector`，每个会话一个组合授权 ID，关闭或断开时一起吊销，任一方有污点即算会话有污点。`memory.rs` 是工程记忆 `coda-memory`，只开放当前工程的作用域，读过不可信内容后改写要主人确认，写入沿用记忆库自己的规则。`science.rs` 是论文工具包 `coda-science` / `coda-memory` / `coda-browser`，执行交给进行中的研讨回合，走 `reviewToolCall()`，没有进行中的回合一律拒绝。`sessions.rs` 是会话工具包 `coda-sessions`，只管授权与工具说明，执行在 `routes/harnessSessions/`；内核有工具说明上限时最后签发，按剩余空间少给几个。`grants.rs` 管它们的内存态授权，令牌由 `grantToken.rs` 生成。
- **同步挂钩（`src/approval/syncGate.rs`、`src/desktop/syncGate.rs`，仅 `harness` feature 有实现，未编入时全部为空操作）**：审批层的 `SyncGate` trait 由 `desktop/syncGate.rs` 接到 `RemoteHub`。信任门：本机回合工作区位于某镜像绑定内且有待审的远端可执行配置 / Agent 指令改动时，`bash` 运行前弹 diff 卡（不受权限模式、「本轮都允许」与接管豁免，拒绝或无提问通道即拒绝执行并告知模型不得绕过），工作区根 `AGENTS.md` 待审时本回合不载入并注入待审提示（`withheldInstructions`）。外部内核的命令不经过这里，由 `requireReviewed` 在发送前整条拦下。同步全部手动进行（没有写者申请与读后延迟挂钩）。无绑定时挂钩只有一次内存判断。
- **Harness SSH 凭据（`SecretStore`）**：`routes/harnessRemote/secrets.rs` 的 `VaultSecrets` 以 `Control::vaultProfile()` 为作用域，经 `coda_core::credentials::Vault::harnessSsh` 的分片存储（单条上限 16 KiB）保存私钥正文、密码与口令，磁盘只见 43 字符随机句柄；钥匙串不可用时返回 `503 VAULT_UNAVAILABLE`，绝不降级为明文。
- **Work 子代理与分叉模式（`src/delegation/`、`history::fork`，设计见 [`docs/subagentForkDesign.md`](../../docs/subagentForkDesign.md)）**：`subAgent`（含子会话 `report`）属会话内编排原语，仅在 Work 入口开放、不经 Coda 对话或对外 `/mcp` 暴露。`subAgent` 支持缺省 `fresh` 模式与 `context: "fork"` 分叉模式；`context` 参数只出现在顶层主人 Work 回合（`Delegation` 的 `workTopLevel`），不设预览开关（F2 提示缓存共享与 F3 实机验收属后续阶段）。分叉时经 `history::HistoryReader` 读取内核运行中带 pending 的父会话当前分支快照，由 `history::fork` 截取自最近 `compaction.firstKeptEntryId`（无压缩时自首行）至发起消息父节点的区间，剔除越界引用与会话级行并按新旧 `id` 映射重写关联引用，使子会话逐行通过 C3 历史树校验。分叉仅限顶层主人 Work 回合发起（非主人、受限设备或任何子回合均拒绝）；分叉子回合不追加 `report`、不装配压缩记忆提取、拒绝一切嵌套 `subAgent`，并通过 `approval::InitialTurnGuard` 继承父回合当前的回合污点与本机内容指纹（该初始护栏入口同时供后续持久化会话目标复用）。
- **持久化会话目标与自动续跑（`src/goal/`、`src/desktop/goal.rs`、`src/desktop/execution/goal.rs`，G1–G2，设计见 [`docs/sessionGoalDesign.md`](../../docs/sessionGoalDesign.md)）**：不改 `codacli` 内核，在 C3 v2 历史中只追加 `codaSessionGoal`（状态快照）与 `codaGoalRound`（续跑轮提示标注，纳入删除关联表）两种宿主自定义行；归约遵循全文件终态规则（当前分支取末条合法快照，若全文件同 `goalId` 任一分支已终态则以终态为准，防止切分支复活）。`desktop/goal.rs` 提供统一目标资格门禁与预检（`ensureGoalEligible` / `preflightGoal`），`desktop/execution/goal.rs` 承载多轮续跑编排：只在带 `goal.start` / `goal.resume` 的桌面本机或同账号接力 Coda 单聊（`BotSeat::Default | BotSeat::Solo`）或 Work 顶层会话（`Entry::Work { child: false }`）请求下进入有限续跑循环，严格拦截群聊（ASCII 大小写无关）、`WorkChild`（`parentSession().is_some()`）与 `Device::Paired`（`Turns::handle` 前置 403 且 `/api/agent/goal` 列入 `pairedLocalOnly`）；循环外持续持有 `host.runs` 登记与 `directHistory` 回落视图，新建 Work 会话首轮先发幂等 `session` 帧再发 `goalEvent`，拦截非末轮 `done`（整段仅交出唯一终态帧，单轮撞 `REQUEST_LIMIT` 时按剩余预算续跑或以 `requestBudgetReached` 暂停），并在每轮落盘后清空 `tracker`；空转熔断使用 `packages/bot` 经 `botToolPolicy` 返回的 `BotToolPolicy.readOnlyTools` 显式白名单（含只读 `workspaceTools.*`，不含 `bash`）。Work 同步开放显式 `POST /api/agent { directory, sessionFile, stop: true }`（校验 `source`/`localOwner`/`lease` → `userStopped`），与独立 `detached` 令牌（`pageDetached`）及 `leaseLost` 令牌（`TurnError(leaseLost)`）解耦；`routes/lease.rs` 的 `Op::Release` 在释放租约前同步调用 `Turns::detachWorkspace` 等待活动回合落盘收尾，`Op::Claim` 在任一 `LeaseOutcome::Granted` 调用 `Turns::revokeWorkspace` 立即中止旧持有端回合，且 `appendGoalRow` 写入前再次校验 `Leases::assertWrite`，保障切工程与抢占租约零孤儿写入。宿主工具 `updateGoal`（仅 `complete`/`blocked`）登记于 `tools.rs`（`hostReserved`、`hostVisible` 限 Bot 单聊及顶层 Work 续跑回合，排除 `WorkChild` 与对外 `/mcp`；`delegation/team.rs` 同步排除）与 `plugins/installer.rs` 保留名；管理路由 `GET`/`POST /api/agent/goal`（`WorkAction::GoalGet`/`GoalCancel`）运行中写入返回 `409 GOAL_RUNNING`；目标快照（含 `GET /api/agent/get` 的 `goal`）只在活动执行器是续跑循环时投影为 `running`，普通回合运行时残留的 `active` 仍投影为「已中断」。每轮新建 `TurnApproval`（不跨轮继承「本轮都允许」），复用 `approval::InitialTurnGuard` 做段内污点继承并记录 `ownerDenied` 供轮末暂停。宿主停服经 `TurnSignals::shutdown` 识别为应用退出，续跑循环不写 `paused`，磁盘 `active` 读取时投影为「已中断」。
- **在线账号模型解析与网关错误（`src/model/routes.rs`、`src/turnError.rs`、`src/driver/operation.rs`）**：`ModelAuthority` 经 `coda_core::desktopAccount::resolveOnlineModelEntryId` 在内存中把已保存的旧编号对回现在的条目（[规则](../../docs/designSystem.md#1114-模型选择d75)），不改写会话与设置。拿已保存的编号查文本目录时用 `model::findTextModel`，不直接比编号，QQ 所选模型、例行任务、Bot 的 Codex · Coda 通道和手机 Science 识别扫描件都走它；本机模型桥对内核请求用 `Computed::currentId`；解析不到或已不是可用文本模型时报 `MODEL_OFFLINE`（404「模型已下线，请重选」），网关声明端点受限且没有本端支持的文本协议时报 `ENDPOINT_NOT_SUPPORTED`（400）。模型目录（`desktop/reads/models.rs`、记忆设置）经 `dedupAndSortGatewayModels` 按 `isPrimary` 去重排序。网关错误文案统一由 `coda_core::desktopAccount::mapGatewayErrorMessage` 映射，驱动与 `turnError` 保留 `KernelFailure`（含可选 HTTP 状态与 `noCharge`）及 `transportFailureKind` 结构化错误码（覆盖 `REQUEST_LIMIT`、输出截断、流超时、拒绝生成、存储磁盘故障、`MODEL_COMPLETE` 与带状态码的上游 5xx/429；无 JSON 错误码的上游失败经 `UPSTREAM_ERROR` 透出而不被 `MODEL_COMPLETE` 覆盖，并同步覆盖常规/Goal/群聊与 `SingleAgent` 入口，`SingleAgent` 流内 `error` 帧按契约透出可选 `code` 与 `noCharge`），上游带 `X-Coda-No-Charge` 时对话回合、`/api/ai/generate`、News 与 Science 的错误输出带 `noCharge: true`。[媒体任务](./src/media/tasks.rs)按账号网关目录与操作权限处理账号图片、视频、语音和音乐模型；账号向量检索降级为关键词检索。离线自定义供应商沿用本机配置。
- 中断后核实工具执行结果与防止重复执行见 [会话目标设计](../../docs/sessionGoalDesign.md) 和 `src/history/work/recovery.rs`。
- **受控浏览器路由与安全加固（`src/routes/browser.rs`、`src/builtinTools/browser.rs`、`src/executors/browser/`，设计见 [`docs/browserUseDesign.md`](../../docs/browserUseDesign.md)）**：
  - **路由**：`GET /api/browser/sessions`（按启动时间列出运行中受控浏览器的脱敏来源、`BrowserSessionState`、`attention` 与实时 `tabs`，未初始化桥接器直接返回空列表）、`GET /api/browser/stream`（NDJSON 画面与状态流，`BrowserSessionState` 携带 `control: "agent" | "human"`、可选 `attention` 与实时 `tabs`）、`POST /api/browser/input`（人工键鼠、导航与 `selectTab` / `newTab` / `closeTab` 标签页输入，响应返回最新 `BrowserSessionState`）、`POST /api/browser/handback`（将控制权交还 Agent 并清空全部元素 `ref`，返回 `control: "agent"` 的 `BrowserSessionState`）与 `POST /api/browser/close`（关闭浏览器进程树并释放槽位，返回 `status: "closed"`）。`stream` / `input` / `handback` / `close` 除 `{ directory | toolSessionId, sessionId }` 作用域外，已核验的本机主人与同账号接力（`localOwner && !restricted`）亦可从全局常驻面板省略作用域按 `sessionId` 直接访问；全部五条路由均过 `guard::appRequest` 与主人鉴权，本地配对受限设备（`RequestSource::Paired`）拒绝（403），非桌面目标返回 404。
  - **B1 护栏（默认开启，前端控制权/交还与敏感输入界面入口默认显示）**：① 网页污点：`browser` 整体并入 `approval/guard.rs` 的 `taintSources`（网页结果不记本机内容指纹），污点回合内本机高风险操作一律走 `reviewTaintedTurn` 逐次确认；`packages/bot` 的 `isTaintSafe` 放行 `browser`（不含受控上传），`taintedReason` 同时说明远端终端与网页内容。② 外传闸门：`type` 文本使用整行与片段指纹比对本回合本机内容指纹；`navigate` / `open` / `newTab` 的网址先做百分号解码（`+` 视为空格）再按高精度凭据子集比对（各行从行首及任一非字母数字字符之后按已登记凭据长度截取子串、经滚动哈希预筛，覆盖拼接前后缀、子域名、路径与文件名写法），命中一律经 `src/builtinTools/` 公共 `exfilCard`（与 `harnessRemote` 共用）弹主人授权卡（自动与完全访问模式也不免，只显示来源标签不展示原文）。③ 敏感输入：目标或当前聚焦元素匹配密码、支付卡或验证码类字段（`type="password"`、`autocomplete` 含 `current-password` / `new-password` / `one-time-code` / `cc-*`）时，`type` 与 `pressKey` 拒绝代填并返回 `SENSITIVE_INPUT`，交由主人在画面中亲自输入。④ 人机控制权：会话缺省 `control: "agent"`，主人在画面中的点击、按键或滚动立即抢占为 `"human"` 且触发抢占的那一下不送达页面；抢占期间 Agent 的交互、写入与导航动作返回 `CONTROL_RECLAIMED`（`snapshot`、`read`、`screenshot`、`tabs` 只读动作仍可用），Agent 不能自行恢复，仅主人经 `POST /api/browser/handback` 确认交还后恢复 `"agent"` 并清空全部 `ref`。对外 `/mcp` 单次调用不共享回合污点与指纹、v2 插件桥结果归于插件名下，均属已知限制。
  - **开放面与执行模型（`src/builtinTools/browserAgent.rs`）**：原生对话回合（`BuiltinToolExecutor`）与 Science 单聊（经论文工具包 `coda-browser` 交给外部内核，仅桌面本机主人且内置 `browser` 启用时开放）共用 `builtinTools::browser::callBrowser`（参数校验、①② 闸门、执行器与结果规范化只有一份；`exfilCard::confirmTurnExfil` 由调用方传入本回合主人提问通道），两者都经 `ApprovedCall::finish` 记回合污点与指纹；Science 的浏览器归属为「论文工作区 + `science:<sessionId>`」。内置 `browser` 工具另提供高层动作 `action: "task"` 与配置项 `controlModel`，默认沿用已授权的会话模型，旧值 `auto` 也跟随会话。指定其他模型时重新核验授权。控制器在独立子循环内操作浏览器，将冗长网页快照隔离在主对话上下文之外（不污染主对话前缀缓存），同时完整复用父回合的 `TurnGuard` 污点与外传闸门（`B-D1` / `B-D3`）、`SENSITIVE_INPUT`（`B-D6`）、`CONTROL_RECLAIMED`（`B-D7`）立即交还及 `emitUpdate` 实时画面预览（`B-D12`）。Harness 的本机内核会话另经 `browserToolkit`（`coda_brt_`）开放，见上文「受控浏览器工具包」。
  - [浏览器动作](./src/browserProtocol.rs)支持首次 `newTab` 打开内置浏览器、`read` 与 `snapshot` 核验当前标签、快照深度限制和按标签关闭。动作预算用完且最后一批回执齐全时，控制器可用一轮纯文本请求汇总结果。详见[浏览器任务](../../docs/browserUseDesign.md#37-会话模型与高层浏览器任务委派)。
  - [浏览器会话](./src/executors/browser/session.rs) 按活跃侧栏的画面订阅调整网页视口与显示倍率，重排时清理旧引用并核对坐标所属的画面尺寸。滚轮按网页坐标分发，导航信息随页面事件更新。普通预览沿用当前视口。`POST /api/browser/open` 供 Harness 主人手动打开空白页，按工程复用独立会话，不向模型开放。
  - **浏览器任务结果**：`browser` 的 `task` 按动作尝试次数限步，结果用 `details.taskStatus` 区分模型摘要、未完成与人工接管。控制器可将动作与随后读取交给同一轮模型决策，`browserUsage` 汇总这项任务的模型用量，不重复写入账本。会话 `status` 仍只描述浏览器本身。计数和终态见[受控浏览器设计 §3.7](../../docs/browserUseDesign.md)。
  - **B2 连接面收紧**：① CDP 连接以 `--remote-debugging-pipe` 匿名管道取代 `--remote-debugging-port=0`，不再开放回环调试端口，`cdp.rs` 经管道收发以 NUL 分隔的 JSON（仍由进程组 / Windows Job Object 托管；跨平台实机核实状态以设计文档验收记录为准）；会话以浏览器主进程退出为结束信号（每 0.5 秒轮询，不只依赖管道 EOF），关闭会话即让进行中的 CDP 调用立即失败。② 直连环境启动宿主进程内回环过滤代理接管 HTTP 转发与 `CONNECT` 隧道（不解密 TLS），配合 `--proxy-server`、`--proxy-bypass-list=<-loopback>`、`--disable-quic` 与 WebRTC 代理策略按实际连接的 IP 拦私网（覆盖 WebSocket 与 Worker），且开启 `allowPrivateNetwork` 后**回环地址仍始终拦截**，同时保留 `Fetch` 拦截提供可读报错；检测到系统代理或 PAC（标准代理环境变量；Windows WinHTTP 设置与 WPAD；macOS `scutil --proxy`；Linux GNOME `gsettings` 与 KDE `kioslaverc`，其中 KDE `ProxyType=4` 仅在进程环境实际存在非空代理变量时视为已配置）时不启用过滤代理，检测超过 3 秒或无法确认时同样不启用，退回现行 `Fetch` + DNS 预检（此时存在 DNS 重绑定、WebSocket/独立 Worker 与上游代理侧解析的残余窗口）；TUN 模式代理的 fake-ip 环境（`198.18.0.0/15`）检测不出，DNS 结果中的 fake-ip 地址照常放行，真实解析在 TUN 代理侧，残余窗口相同（见设计文档 §7）。
- **宿主机桌面远程控制路由（`/api/remoteDesktop/*`，19 条，仅非移动目标 `remoteDesktop` feature）**：`src/routes/remoteDesktop.rs` 提供 7 条会话路由（`GET /status`、`POST /sessions`、`GET /sessions/:id/events`、`POST /sessions/:id/candidates`、`POST /sessions/:id/offer`、`POST /sessions/:id/relay`、`DELETE /sessions/:id`）与 12 条本机管理路由（`GET` / `POST /settings`、`GET /settings/events`、`POST /settings/{confirm,disconnect,trusted/revoke,audit/clear,identity/rotate,turn,turn/test,pin,mode}`）。会话路由仅允许同账号接力（`RequestSource::Relay`）或本机桌面主人页面（`RequestSource::Local` 且 `appPage && desktop && localClient && localOwner`），显式拒绝本地配对设备（`pairedLocalOnly` 登记 `/api/remotedesktop`），绝不进入对外 `/mcp`；管理路由登记于 `relayLocalOnly` 与 `pairedLocalOnly` 并一律再过 `guard::strictLocalWith`；确认前响应仅下发 STUN、绝不下发 TURN 凭据；两条事件流（`/sessions/:id/events` 与 `/settings/events`）以 `application/x-ndjson` 输出并每 20 秒发送心跳帧；`Control` 按需懒初始化 `RemoteDesktopManager`，桌面停服路径统一回收活跃会话与媒体工作进程。
- **设备屏幕路由（`/api/deviceScreen`，4 条，仅非移动目标 `deviceScreen` feature）**：读取状态、保存设置、转发会话指令、安装或卸载 Windows 驱动。仅限本机桌面客户端，接力与配对设备一律拒绝。
- **Linux 运行边界与桌面适配（全部受 `#[cfg(target_os = "linux")]` 隔离，非 Linux 目标零行为差异）**：插件编译隔离子进程（`plugins/compiler.rs`）经 `coda_core::linuxEnv::applyIsolatedWorkerEnv` 恢复最小动态库运行环境；远控媒体工作进程（`remoteDesktop/workerClient.rs`）透传非空 `LD_LIBRARY_PATH`、PipeWire 与桌面会话变量；外部终端（`shell/process.rs`）、外部 MCP stdio 与 DXT（`mcpClient/{stdio,dxt}.rs`，补充安全环境变量白名单并经 `xdgUserDir` 解析本地化用户目录）、受控浏览器（`executors/browser/launch.rs`，兼容 Snap Chromium 临时 profile 并保留脱敏 stderr 摘要）、FFmpeg / ASR / 音频校验（`executors/{process,asr}.rs`、`routes/{audio,ffmpeg/catalog,files/audio}.rs`，`whisper-cli` 模型软链接兼容与脱敏 `stderrTail`）、本机 Git（`routes/harnessGit*`）及本机内核安装作业（`routes/harnessKernels/jobs.rs`，按 `augmentedPath` 定位 `bash` 兼容 NixOS，安装锁收紧为 `0o700` / `0o600`）统一复用 `coda_core::linuxEnv::augmentedPath` 并在 Flatpak 下调用 `stripFlatpakLibraryPath`；分层记忆库（`memory/store.rs`）在网络或 FUSE 挂载卷自动降级为 `DELETE` 日志模式；工具/节点/文件扩展安装拦截 ASCII 大小写冲突，`botStoreId` 写守卫（`files/paths.rs`）强制精确匹配；白名单文档打开（`routes/files/openFile.rs`）按 `+x` 位结合 ELF/Shebang/Mach-O 魔数拦截可执行文件，定位文件优先调 D-Bus `org.freedesktop.FileManager1.ShowItems` 并回退 `xdg-open`；文件重命名（`routes/files/fsPath.rs`）优先原子 `hard_link` 并在跨设备时回退独占复制；`localhost` OAuth 回调（`plugins/routes.rs`）同端口双栈绑定 `127.0.0.1` 与 `[::1]`；无 IPC 悬浮页（`plugins/services/overlay.html`）仅在桌面 Linux 下注入中文字体回退。
- **诊断日志路由（`/api/diagnostics/*`，8 条，设计见 [`docs/diagnosticLogDesign.md`](../../docs/diagnosticLogDesign.md)）**：`src/routes/diagnostics.rs` 提供前端汇入 `POST logs`、反馈取后端问题 `GET recent`、`GET status`、`GET export`（文本）、`POST clear`、`POST verbose`、`POST reveal`（仅桌面）与 `POST previousExit`，只接受本机来源的应用页面（并列入 `guard.rs` 的 `relayLocalOnly` / `pairedLocalOnly`）。`ControlRoutes` 的 `handle` / `handleVerified` 经 `observe()` 把 5xx（附 `TurnError` 带出的错误码扩展）与超过 10 秒的请求写进日志，5xx 响应加 `x-coda-request-id`。插件编译、文档解析与远程桌面 worker 的 stderr 经管道由 `coda_core::diagnostics::forwardStderr` 并入主日志。新代码用 `tracing` 记日志，不用 `println!` / `eprintln!`（根目录 `clippy.toml`）。
- **构建期内嵌（`build.rs`）**：严禁新增 `Command::new("bun")` 调用；`build.rs` 已完全去 Bun 化，统一通过 `coda-bundler`（`oxc`）编译期转译内嵌脚本并校验读取静态 `.json` 真相源（`canvasOperations.json`、`mediaSchemas.json` 位于 `crates/codaRuntime/data/`），完整映射见 [`docs/developerWhitepaper.md` 第 2.6 节](../../docs/developerWhitepaper.md#26-构建期跨语言内嵌同步清单必查项)，修改任一内嵌源后必须重编本 crate。

## 常用命令

```sh
cargo check -p coda-runtime --locked
cargo clippy -p coda-runtime --locked
```
