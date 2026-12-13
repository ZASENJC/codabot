# 双端模块边界

原生 iOS 的 Swift 界面与 Rust 入口在 [apps/ios](../apps/ios/readme.md)。它与 Vue 客户端共用接口与 Rust 业务，四个模块只消费电脑接力，没有桌面模块包。

目标是共享核心业务，分别组装轻量在线版和完整客户端。线上 Web 只保留 Coda Cloud（轻量对话与持久媒体任务；Rust 网关 MVP 阶段只开放文本，媒体目录为空、新媒体任务返回 501，见 [多用户后端](./cloudRuntime.md#api-入口)）与跨端接力入口；工作台、Agent、插件安装和本机工具只在客户端。

Bot 可调用的桌面模块工具由 [Rust 宿主](./botLocalKernelsDesign.md#模块调用)统一装配。[Harness 本机工程](./botLocalKernelsDesign.md#harness-本机工程)与 Work 页面工程各自使用原有登记来源。

## 当前共享边界

| 模块 | 公开入口 | 职责 |
| --- | --- | --- |
| 媒体协议 | `@coda/media/types` | 纯 `modelId` 生成请求、引用素材、生成结果及存储接口，不包含供应商选择、工作台和绝对工作目录 |
| 媒体参数 | `@coda/media/validation` | 图片、视频、音频请求校验，沿用参数和相对资源路径限制 |
| 生成核心 | `@coda/media/generation` | 请求转换、静态协议调用、输出校验和失败回滚；协议与存储由宿主注入 |
| 媒体内容 | `@coda/media/assets` | 媒体类型识别、结果解码、下载和大小上限；不负责磁盘保存 |
| 媒体客户端 | `@coda/media/client` | 单次提交、批量查询、取消和暂时断线处理，不依赖 Vue、Pinia 或工作台 |
| 网关协议 | `@coda/providers/media/newApi`、`@coda/providers/chat` | 服务端在线图片/视频/音频与文本协议适配（文本按模型声明在 OpenAI 系列、`anthropic-messages`、`google-generative-ai` 间选路），不读取用户供应商配置 |
| 模型声明 | `@coda/providers/compat` 的 `modelCatalogEntrySchema` | 在线模型目录与客户端共用的严格校验；客户端与线上 Web 只消费已校验的 `modelSpec` |
| 媒体兼容层 | `@coda/providers/compat` | 图片/视频/音频固定通用端口契约、离线自定义 BaseURL/Key 路由，以及五大核心模型家族（Seedance、海螺、Suno、MiniMax Music、Lyria）、图片与语音官方端口适配转换；详见 [兼容层规范](./mediaCompatibilityLayer.md) |
| 本地引用读取 | `crates/codaRuntime/src/media/` | 在已授权工作区内读取并校验媒体引用，不承担旧供应商生成落盘 |
| 持久任务 | `apps/lite/server/src/utils/cloud/tasks.ts` | 云端任务幂等、状态、取消、只查恢复与旧凭据冲突阻断，不使用旧内存队列 |
| Work 前端 | `@coda/workbench` | 仅桌面与按需下载（不进线上 Web）：Work 首页、画布与文件面板（全局素材库已移除，由按工程的「库」取代：库是工程 `assets/` 里生成与导入媒体的虚拟视图，显示名记在 `.coda/library.json`，接口为 `/api/workspaces/files/library/*`）；不导入 `apps/*` 或 `@coda/harness` / `@coda/science`，宿主经 `apps/desktop/web/src/lib/workbench.ts` 的 `loadWorkbench()` 注入 `WorkbenchHost`（`workbenchHostVersion = 8`）后按需加载，Coda 只经页面控制接口调用工作台。详见 [工作台包说明](../packages/workbench/readme.md) |
| Harness 前端 | `@coda/harness` | 仅桌面与按需下载（不进线上 Web）：三栏式编程 Agent 工作台（`/harness`，左栏多工程与历史会话、中栏对话舞台与顶栏 Coda / 可选 ACP 内核 / 远程 Claude Code 切换及会话斜线指令、右栏文件预览编辑 / Git Diff / 工程记忆及远程 VPS 终端与远端文件）；宿主经 `apps/desktop/web/src/lib/harness.ts` 的 `loadHarness()` 注入 `HarnessHost`（`harnessHostVersion = 6`，含通用 `remote` 与 `acp` 桥、`useWorkspaceFiles`、`confirmDialog`、`checkBox`、`textInput` 与共享 `memoryPanel`）。详见 [Harness 包说明](../packages/harness/readme.md) |
| Science 前端 | `@coda/science` | 仅桌面与按需下载（不进线上 Web）：论文工作区入口、文献与知识脉络、异构多模型圆桌与对照/图表/记忆检视（`/science`）；宿主经 `apps/desktop/web/src/lib/science.ts` 的 `loadScience()` 注入 `ScienceHost`（`scienceHostVersion = 6`，含共享 `memoryPanel`、`modelPopover`、`thinkingSlider` 与 `toast.archive`），安装版经 `moduleBundleInstalled.ts` 同时挂载 `codaScienceHost`。详见 [Science 包说明](../packages/science/readme.md) |
| 跨端接力 | `apps/relay`（Worker）；客户端：`crates/codaCore/src/desktopAccount/`、`crates/codaRuntime/src/routes/connection/` | 独立中继服务只依赖在线身份服务：核验工作台访问令牌，按账号保管电脑连接、设备与客户端元数据并转发接力请求；线上 Web 只作浏览器入口（`apps/lite/server/src/utils/cloud/relay.ts`），下线不影响桌面与 App 接力。详见 [跨端接力](./crossDeviceHandoff.md) 第 4 节 |

核心模块不从 `apps/*`、节点脚手架或工具插件反向导入。宿主通过公开子路径使用核心，节点和工具再通过现有宿主接口调用业务。音频工作台由 `@coda/node-shared/audioWorkbench` 提供：前端使用标准 Vue 3、Element Plus、Web Audio API 与纯 TS FFT/ZIP 完成即时试听、波形与频谱分析，剪辑导出、变速变调与多格式转换统一经宿主 FFmpeg（`useNodeFfmpeg()`）执行，并通过工作区接口写入新素材和创建普通音频节点。

`@coda/tools-scaffold/runtime` 与媒体工具公开同一组纯 `modelId` 类型和校验；旧 `[providerId, modelId]` 只在读取旧选择值时取第二项。`@coda/task-queue`、动态供应商目录、余额/估价刷新和本地直连生成装配已删除。

## 本地与云端的适配方式

生成核心不接收 `directory`，只通过 `MediaStorage` 读取引用和保存结果。客户端本机通过系统浏览器完成 OIDC 授权码 + PKCE 登录，在系统钥匙串中密封保存访问令牌，将在线生成请求发送到 `/v1` 模型网关鉴权并把结果写入 `assets/generated/<assetId>.<ext>` 与 `.coda.json`。线上轻量后端经 OIDC BFF 接入同一身份服务，管理云端会话任务与 R2 生成产物，不向浏览器暴露服务器绝对路径。详见 [`AGENTS.md`](../AGENTS.md#在线身份与模型网关接入边界)。

云端素材由 SQLite 元数据和 S3 对象共同组成，不再是服务器上的私有素材目录。`apps/lite/server/src/utils/cloud/objectStorage.ts` 是唯一 S3 入口，负责对象键 `users/<userId>/projects/<projectId>/assets/<assetId>`、写入、签名、转发下载和删除；对象级 ACL 已全部移除；私有性不依赖对象 ACL，主要目标 Cloudflare R2 使用默认私有 Bucket 与限定该 Bucket 的 `Object Read & Write` API Token，AWS 兼容服务使用 Bucket Policy 与 Block Public Access。其余模块不得自行初始化 S3。`apps/lite/server/src/utils/cloud/assets.ts` 负责配额、状态机、失败清理、24 小时自动清理与迁移冲突判定，只允许“本地大小等于记录、远端大小不符”这一种情况覆盖已有对象。Work 退出线上 Web 后，浏览器素材上传入口 `/api/cloud/assets/upload` 已移除，R2 仅保存 Coda Cloud 异步生成结果与内部音乐提取写入，预览返回 600 秒单对象签名地址且先核对对象存在与大小，下载由服务端转发以保留文件名和 Range，Bucket 不公开。

媒体客户端通过 `MediaTaskTransport` 提交、查询和取消。工作区传输适配器调用本机 `/api/ai/media/*`，由本机服务凭 `aud=codaGateway` 的 SSO Access Token 请求网关，任务记录保存在工作区 `.coda/tasks.json`；云端传输适配器使用服务端验证归属的项目 ID。提交和恢复在异步预检前登记执行占位，取消共享同一控制器；恢复准备写入失败时保留原状态与结果并释放对应占位。`scope` 只是隔离键，本身不构成身份认证或权限校验。

云端任务由 SQLite 持久化，按用户、工程和 `requestId` 幂等；视频及音乐任务可按原任务标识只查恢复，不重发付费 POST。同身份显式接管须校验身份与工程权限。含未处理旧 relay 令牌的任务停止调度和恢复，手动恢复与重复生成返回 HTTP 409，批量状态接口以每项 `result.code=409` 表示冲突；密封记录中的原结果保留，已成功或取消的任务仍可读取原结果。桌面客户端的 pending 轮询只是视图状态，不是旧 `taskQueue` 内存任务引擎；明确未创建任务的响应携带 `taskNotCreated` 和对应 `requestId`，其他未决情况保留原标识。

## 工程位置与跨端接力边界

线上工程副本、桌面接手与显式上传已下线，Work 工作台、浏览器本地文件夹与浏览器端接力页已退出线上 Web（`--mode web` 仅保留 Coda Cloud 与跨端接力入口），均不恢复。工程只保存在本地设备，工程清单（`@coda/contracts/projectManifest`）、素材路径与跨端接力的唯一现行规则见 [跨端工程交接与最终模型边界](./crossDeviceHandoff.md)。

## 独立 Harness 模块

Coda Harness 已独立为前端包 `packages/harness`（`@coda/harness`，仅桌面与按需下载，不进入线上 Web `--mode web` 构建）；DSH 兼容层（含 `/api/modules/*` 与 `ModuleRuntime`）已退役，不得恢复。本机 DeepSeek Harness 改经 ACP 内核接入（`crates/codaHarness/src/acp/dsh.rs`，见 [`harnessDshDesign.md`](./harnessDshDesign.md)），与已退役的旧兼容层无关：不恢复 `/api/modules/*`、`ModuleRuntime` 与 `packages/dshHarness`，`dsh` 作为用户自行安装的外部进程经 `/api/harness/acp/*?vendor=dsh` 接入。Harness 统一使用基于 codacli 的内置对话与工具能力，在独立页（`/harness`，保留 `/module/*` 重定向）可直接复用宿主的内置 Agent 组件（`components/agent/index.vue`）与 `/api/agent/*` 接口，在顶部切换最近工程或通过目录选择器打开并登记本地工程文件夹。

打开 Work 工程后，工作区顶部只有「工作台 | 文件」两段切换，工作台内的 Agent 入口只有右上角的 Coda Bot 浮窗，不再内嵌 Harness 覆盖层；在「设置 → 模块」关闭/删除 Harness 时若在 `/harness` 路由则回到 `/coda`。用户在 `/workbench` 打开工程后通过一级入口切到 `/coda` 或 `/harness` 时，已打开的工作区均保留在后台保活（不卸载、不释放租约），直到回到 `/workbench` 或退出工程。模块界面的下载、开关与删除由桌面 Rust 宿主 `crates/codaRuntime/src/routes/workbench.rs`（基于 `coda_core::update::verifyModule`）与 `apps/desktop/web/src/components/settings/panels/modules.vue` 统一管理。

## 独立 Science 模块

Coda for Science 前端包 `packages/science`（`@coda/science`，`scienceHostVersion = 6`，签名 `kind: "science"`）同样仅用于桌面（源码打包、独立桌面 App 内嵌或经 `CODA_WEB_SCIENCE=installed` 按需下载），**不进入线上 Web（`--mode web`）构建**。宿主在 `apps/desktop/web/src/lib/science.ts` 注入 `ScienceHost`（包含可用模型及账号分组/倍率/视觉/思考档位目录、默认思考强度、`modelPopover`、`selectDirectory`、工程租约 `clientId` 与 `pendingDirectory` 跳转目标），安装版由 `moduleBundleInstalled.ts` 同时暴露 `codaScienceHost` 全局桥；主路由为 `/science`（`Missing` / `Installed` 下隐藏入口并重定向回 `/coda`），离开、关闭开关或删除前均经 `registerScienceLeaveGuard` 保存并释放租约（切入 `/science` 时亦先经离开守卫保存并释放后台 `/workbench` 租约）。Coda 对话中的 `openInScience` 卡片（`openScience.ts` / `scienceTaskCard.vue`）及「文献情报员」预设（`botPresetIds` 中的 `"literatureScout"`）严格受 `scienceAvailable` 门控；已安装但关闭界面（`Installed`）时仅保留 `"science"` 折叠工具组的后台纯数据能力。

四个模块包的宿主接口（`WorkbenchHost` / `HarnessHost` / `ScienceHost` / `NewsHost`）都带可选的**分区上下文** `pane`（`@coda/contracts/pane` 的 `PaneContext`：`isActive` 活动分区、`isVisible` 在屏上、`size` / `origin` 分区尺寸与原点、`narrow` 窄分区）。模块分屏或独立窗口时，模块按它排版并限定快捷键（见 [`moduleSplitDesign.md`](./moduleSplitDesign.md) §4.5）；宿主没给时（旧宿主、线上 Web）按视口与 `appMode` 判断。

## local 模式保留的行为

- 本机 HTTP 路径与响应形状保持现有节点调用方式；新请求只传 `modelId`，校验仍在接口边界执行。
- 生成提交不自动重试，查询失败不会重新提交生成。取消仅请求终止，不能承诺上游撤销费用。
- local 配置与工作区继续按单机方式管理；旧 `customProviders`、`mediaProviderConfigs` 和专用供应商目录只在启动时不可逆清理，cloud 的用户偏好、项目与素材独立隔离。
- 桌面本机以 local 模式启动；联网账号、网关与 Web 工作台使用生产机上的 `*.codabot.app`（见[本地测试与桌面落地](../AGENTS.md#本地测试与桌面落地)）。云端 Lite 的镜像与编排在 `apps/lite/Dockerfile` 与 `apps/lite/compose.yaml`。

线上功能限制必须同时作用于后端权限和功能装配；轻量构建应避免加载未启用的重型模块，不能只隐藏菜单。

## 验证边界

使用现有路由生成、类型检查、对应宿主的构建和必要的实际 HTTP/浏览器操作。日常本地测试和桌面落地遵循 [本地测试与桌面落地规则](../AGENTS.md#本地测试与桌面落地)；需要隔离的配置验证使用独立数据目录和隔离的真实 S3 兼容 Bucket，不新增测试模块、临时测试脚本或模拟供应商，不触发真实付费生成。
