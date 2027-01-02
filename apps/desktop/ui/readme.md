# Coda 桌面界面 (`@coda/desktop-ui`)

[内核更新与兼容](../../../docs/kernelCompatibility.md)由 `src/lib/kernelUpdates.ts` 管理后台查询和提醒，`kernelFeedback.ts` 生成可预览的反馈草稿。

[会话模型](./src/components/modelPopover.vue)和[表单模型](./src/components/modelSelect.vue)复用[来源筛选](./src/components/modelSourceFilter.vue)及[筛选状态](./src/lib/modelSources.ts)。选择站点和账号只过滤列表，选中条目才更新完整模型编号。每行显示实际账号，目录刷新不能自动放宽筛选。筛选使用共享选择器，菜单收起后保留短码。侧边空间不足或使用触屏时，从「当前模型详情」打开同一套详情与上限控件。见[统一登录](../../../docs/unifiedAccountPlan.md)。

[模型供应商设置](./src/components/settings/panels/providers.vue)按完整模型 ID 分别保存视频能力草稿。时长、比例、参考图和音频的可用范围见[媒体兼容层](../../../docs/mediaCompatibilityLayer.md#4-离线自定义-provider-接入约定)。

[权限中心](./src/components/settings/panels/permissions.vue)管理默认模式、角色、工具限制和近期记录，复用权限连接器与文件工具配置。对话菜单见[权限管理](../../../docs/permissionCenterDesign.md)。

[内核选择页](./src/components/kernels/kernelChooser.vue)和[本机内核设置](./src/components/settings/panels/kernels.vue)各用一行展示 Claude Code，默认内核和显示开关按本机 `claude` 与远程 `claudeCode` 分别保存。见[本机 Claude Code](../../../docs/harnessAcpDesign.md#本机-claude-code)。

桌面 Harness 的本机与远程模型弹层共用 [内核模型列表](./src/components/kernels/kernelModelList.vue)。桌面 Harness 可选择本机 [Grok Build](../../../docs/harnessAcpDesign.md#grok-build) 及其原生或 Coda 模型，并通过[本机内核设置](./src/components/settings/panels/kernels.vue)管理[通用 ACP 内核](../../../docs/harnessKernelManagerDesign.md#通用-acp-内核)。设置页向宿主提交动作、内核 ID 和已展示的版本指纹，选择页通过 `kernelChooser` 接收可用状态。

原生 iOS 使用独立的 [UIKit 界面](../../ios/readme.md)。本目录的 `components/harnessRelay.vue` 在电脑本机提供设备审批、撤销与会话收回。跨端调用使用 [C4 生成的入口](../../../packages/contracts/readme.md)，Bot 等待动效使用 [共享像素状态](../../../packages/tokens/readme.md)。

`@coda/desktop-ui` 是桌面宿主提供的 Vue 3、Vite 与 Pinia 界面。桌面窗口、设备互联和经中继进入电脑的浏览器使用这份产物。登录和选机由[浏览器接力服务](../../../services/relayBrowser/readme.md)单独交付。

桌面入口按子路径使用[通用控件](../../../packages/ui/readme.md)与[对话展示](../../../packages/botUi/readme.md)。[桌面浮层适配](./src/lib/floating.ts)在界面初始化时设置协作弹窗优先级与输入设备行为。产品模块通过宿主取得已有的组件引用。

## 目录结构

`src/` 下的一级目录与入口文件：

| 路径 | 职责 |
| --- | --- |
| `src/assets/` | 桌面运行壳层与 `macGlass` 双态样式（`main.scss`）、Element Plus 兼容映射（`elementCompat.scss`）、角色头像（`avatars/`）、左侧一级入口、分屏、引导页与各模块页内标志共用的深浅色透明 SVG（[moduleLogos](./src/assets/moduleLogos/)）、单聊内核选择器使用的各官方 SVG 图标（[kernelLogos](./src/assets/kernelLogos/)）与静态图标图片资源（设计语义 Token 单一真值由 `@coda/tokens` 注入） |
| `src/components/` | 公共与领域组件：`ui/`（桌面专属交互，含 `toast.archive()` / `archiveToast.vue` 归档倒计时可撤销通知动效，跨 Coda Harness 与 Coda for Science 共用的步骤列表 `trajectoryGraph/`——图标表示动作的单列步骤，运行中只露最近 3 行、结束后收成一行图标计数，子代理在原位显示成小块，以及跨四大产品共用的沉浸式空间图片编辑器 `imageEditor/`——支持描述修改、蒙版局部重绘、画面标记、打光、多角度与裁切/旋转/翻转/宫格切分，由 `chatImage.vue`、附件/引用预览与各模块宿主桥统一接入）、`agent/`（Coda Bot 与 Work 内置 Agent 的对话、历史对话按钮与列表的运行中/未读蓝点提示、工具渲染、子代理详情 `subAgentDetail.vue`；Harness 用它查看以前的 Coda 会话，没有输入区，消息只能复制）、`kernels/`（Harness 与 Science 共用的外部内核标志、切换器、思考强度、选择页与安装登录引导，偏好读写在 `lib/kernelPrefs.ts`）、`builtinTools/`（按需动态 `import()` 懒加载的内置工具对话卡片、浏览器实时状态/接管浮窗与面板及原生设置配置面板，含 `registry.ts` 注册表、`browser/` 与 `workspace/{cfDeployCard,openWorkspaceCard}.vue`）、`bot/`（Coda 界面、卡牌与折叠分组的运行中/未读蓝点提示、无主持实时群聊房间 `groupRoomChat.vue` / `groupRoomStream.ts`、授权卡、工具标签 `botToolLabels.ts`、新建预设过滤 `botCreate.vue`、`openScience.ts` / `scienceTaskCard.vue` / `openWorkspace.ts`、产品 Mark `workMark`/`harnessMark`/`scienceMark`/`newsMark` 与左侧垂直居中竖向一级入口胶囊 `modeSwitch.vue`）、`news/`（宿主级全局伴随抽屉容器 `newsDrawerHost.vue`，提供可上下移动和左右吸附的入口、与抽屉同步淡入淡出的背景模糊、开关快捷键（默认 `Cmd/Ctrl+Shift+N`）、悬浮时点击外部收起、宽屏停靠与 `v-show` 保活，`settings/panels/news.vue` 可单独关闭边栏）、`remoteDesktop/`（宿主机桌面远程查看器 `remoteDesktopViewer.vue`、连接统计浮层、本机确认弹窗与提示条）、`feedback/`（问题反馈弹窗与错误提示条）、`memory/`（Bot、Harness 与 Science 三端共用的分层记忆小卡片与 `.memory/MEMORY.md` 档案组件 `memoryPanel.vue`）、`settings/`（桌面双栏设置中心，侧栏按高频主区「通用 / 账号 / 模型供应商 / 个性化 / 记忆」、能力与扩展「模块 / 插件与 MCP / 设备与工具」与底部沉底「关于」三组组织，右侧采用顶部极简下划线子 Tab、`.settingBlock` 细线分隔与 `.workDialog` 设置子弹窗，各模块专属设置在「模块」内经弹窗配置）、`setupGuide/`（本机首次启动的八步毛玻璃悬浮新手引导，叠在真实界面与 `?guidePreview=1` 只读示例内页上逐页切换入口并聚光灯高亮对应元素；仅当目标模块已安装且启用时切换到对应模块预览页，否则保留在 Coda 预览页），以及登录、模型与思考强度选择（`modelPopover.vue`、`thinkingSlider.vue`、`thinkingLevel.ts`）、设备互联、更新提示等组件 |
| `src/lib/` | 前端核心基础设施：工作区文件（`workspaceFiles.ts`）、工程清单与占用租约（`projectManifest.ts`、`projectLease.ts`）、接力身份与桌面账号状态（`relaySession.ts`、`cloudClient.ts`）、桌面回环常驻流多路复用（`streamMux.ts`，桌面 `http:` 入口接管只读常驻流 `fetch` 与 `EventSource` 复用单一 WebSocket `/_coda/streamMux`，握手失败时回退原生实现，切换连接时结束旧订阅，单流未消费数据超过 4 MiB 时中断该流）、宿主与内核能力检测（`host.ts`、`platform.ts`）、桌面构建档产品身份（`appProduct.ts`）、一级入口状态与模块路由（`appMode.ts`、`modeRoute.ts`，含跨模式切换加载态 `loadingMode`、重复点击去重、News 脉搏直达与只预填草稿中转状态）、通用模块包状态与按需加载（`moduleBundleState.ts`、`moduleBundleInstalled.ts`，样式表与 Element Plus 并行拉取并按包并发去重）、工作台 / Harness / Science / News 宿主加载（`workbench*.ts`、`harness*.ts`、`science*.ts`、`news*.ts`）、思考档位展示归一化（`thinkingLevel.ts`）、输入法上屏回车守卫（`imeEnter.ts`）、应用快捷键识别与改键（`appShortcuts.ts`）、菜单命令总线（`menuCommand.ts`）、已打开设置弹窗就地切换分类（`settingsReveal.ts`）与桌面协议/下载/外部链接桥接（`desktopProtocol.ts`、`saveFile.ts`、`externalLinks.ts`） |
| `src/router/` | Vue Router 路由表（`index.ts`），按 `@coda/contracts/productModules` 模块可用性与独立桌面 App 身份管理 `/coda`、`/work`（兼容 `/home` 重定向）、`/workbench`、`/workspace/:id?`、`/harness`（保留 `/module/*` 重定向）、`/science`、`/news` 与一级入口状态同步；各模块页面分别由 [`@coda/workbench`](../../../modules/workbench/readme.md)（`lib/workbench.ts`）、[`@coda/harness`](../../../modules/harness/readme.md)（`lib/harness.ts`）、[`@coda/science`](../../../modules/science/readme.md)（`lib/science.ts`）与 [`@coda/news`](../../../modules/news/readme.md)（`lib/news.ts`）加载 |
| `src/stores/` | Pinia Store：`settings.ts`（应用设置与模型列表）、`workspace.ts`（Work 画布工程列表 `coda.projectList` 与清单/编辑状态）、`harnessWorkspace.ts`（Coda Harness 独立工程列表 `coda.harness.projectList`，不写 `.coda.json`、与 Work 隔离）、`desktopUpdate.ts`（桌面更新状态，后台静默检查与下载，上次安装失败后仍可检查其他构建；就绪弹窗时机见 `docs/development.md`）、`developer.ts`（开发者选项） |
| `src/types/` | 自动生成的组件类型声明（`components.d.ts`） |
| `src/main.ts` | 前端启动入口：最先挂载 `relaySession` 会话拦截器与 `streamMux` 桌面回环常驻流多路复用，再挂载外部链接接管（`registerExternalLinks`）、执行 WebView 内核能力预检、拉取工作台、Harness、Science 与 News 模块状态并通知桌面宿主就绪 |
| `src/App.vue` | 根组件：常驻保活 Coda 页面、后台 Work 画布工作台（切到 `/coda` 或 `/harness` 时保持挂载）、各模块页面层（Work 首页与协作空间、Harness、Science、News 各一层，切走后最后停留的页面隐藏保留；保留规则见 `lib/modeRoute.ts` 的 `kept*Route`）、单屏玻璃模式下由共同父层同步 Bot 与前景模块的互补遮罩、跨模式慢加载超过 120ms 时展示的居中玻璃加载胶囊与桌面全局 `newsDrawerHost` 伴随抽屉 |

其他目录：`public/` 存放站点与品牌静态图标资源。

## 模块边界

[对话输入框辉光](../../../packages/botUi/src/composerLight.vue)用于桌面 Bot 单聊，Harness 与 Science 通过宿主 `components.glowField` 接入。光带位于输入框底色与内容之间，倒影留在底边外。颜色和动效见[设计系统 §9.4](../../../docs/designSystem.md#94-辉光与-ai-状态d59d66d74)。News 锐评卡保留 [glowField.vue](../../../packages/ui/src/glowField.vue)。

[对话内查找](./src/components/bot/chatFind.vue)按当前角色装配，卡片菜单和应用快捷键共用 [botChat.vue](./src/components/bot/botChat.vue) 的 `openFind`。已隐藏的常驻弹窗不阻止查找。过滤范围见 [Bot](../../../docs/botMode.md#对话内查找)。

[开场建议与草稿](./src/components/agent/conversation.vue)、[对话历史](./src/components/agent/conversation/messageList.vue)的虚拟行测量和首次显示见 [Bot 前端](../../../docs/botMode.md#前端)。

[角色删除](./src/components/bot/botRemoveDialog.vue)在桌面与移动页面共用逐会话版本预览。单聊、群聊的删除确认说明[双向传播范围](../../../docs/botContinuity.md#双向删除)。

[聊天工具标签](./src/components/bot/botToolLabels.ts)区分 [Harness 工程查询](../../../docs/botLocalKernelsDesign.md#harness-本机工程)与 Work 工程操作。

[Harness 工作区](./src/stores/harnessWorkspace.ts)向本机桌面提供[本地项目设置](../../../modules/harness/readme.md#本地项目设置)。每个文件夹独立登记，附加文件夹用 `primaryDirectory` 指向主要文件夹。跨窗口重新拉取设置期间，本地刚写入的 Store 键保留到保存完成。可信接力仍按已登记目录选择会话。更换位置与普通设置保存排在同一队列，项目列表和归档以宿主提交结果为准。

[账号面板](./src/components/settings/panels/account.vue)区分浏览器授权和[本机凭据处理](../../../docs/botContinuity.md#登录处理)。面板关闭时收到的登录回调由[桌面协议](./src/lib/desktopProtocol.ts)继续轮询。

[工作台转接](./src/lib/botWorkbench.ts)承接本地 Bot 与签名手机回合的页面操作，参见[主工作机工作台](../../../docs/botContinuity.md#工作台操作)。

「设置 → 设备与工具 → [设备互联](./src/components/settings/panels/deviceLink.vue)」按宿主能力显示账号接力、配对连接和[远程控制](./src/components/remoteDesktop/readme.md)。连接其他电脑后显示当前连接、切换与断开操作。

- 账号接力区分本机开关、中继连接和主工作区。iPhone 与 iPad 的 [Bot 主工作机、Harness 与 Science 可信设备](./src/components/harnessRelay.vue)分别批准和撤销，待处理数量合计显示在账号接力入口。Bot 批准前说明[切换账号前的历史也会同步](../../../docs/botContinuity.md#切换账号与接力权限)。
- 配对连接集中管理网络地址、互联端口和共享工作目录。局域网模式保留公网地址草稿，保存时沿用原公网地址。进入该分区后，已开启共享且当前配置已保存时才自动生成配对码。关闭共享后仍可撤销已配对设备。

[设备屏幕](./src/components/deviceScreen/)是独立页面入口 `deviceScreen.html`，由外壳在虚拟屏上打开，不加载主应用；设置在[设备屏幕面板](./src/components/settings/panels/deviceScreen.vue)。行为见[设计](../../../docs/deviceScreenDesign.md)。

「设置 → 设备互联」下的[设备授权](./src/components/harnessRelay.vue)分别展示 Bot 主工作机、Harness 与 Science 可信设备的批准与撤销入口，见[主工作机](../../../docs/botContinuity.md)。

桌面 Bot 单聊在输入框左侧使用 [Coda 模型菜单](./src/components/modelPopover.vue)或[原生模型菜单](./src/components/bot/kernelModelPicker.vue)，[菜单状态](./src/components/bot/kernelMenu.ts)按会话和内核统一缓存目录、媒体能力与推理档位。右侧复用共享[思考强度滑块](./src/components/thinkingSlider.vue)调节推理强度，并由使用各官方 Logo（[kernelLogo.vue](./src/components/bot/kernelLogo.vue)）的[内核选择器](./src/components/bot/kernelPicker.vue)提供[本机安装提示和分享授权管理](../../../docs/botLocalKernelsDesign.md#查看和撤回分享授权)，经共用对话输入栏发送明确选择，并展示宿主对运行中切换的拒绝原因，见[单聊本地内核](../../../docs/botLocalKernelsDesign.md)。不依赖 Harness 前端。宿主模块活动沿用[工具名称](./src/components/bot/botToolLabels.ts)和原有[授权卡](./src/components/bot/permissionCard.vue)，首次使用可只授权一轮。图片、音频和文件复用消息输入栏和 Bot 上传流程，见[附件输入](../../../docs/botLocalKernelsDesign.md#附件输入)。

[内置会话组件](./src/components/agent/index.vue) 在发出历史列表和改名请求前读取 [AgentScope](./src/components/agent/scope.ts) 中的可选回调。Harness 用它查看以前的 Coda 会话（见[外部内核设计](../../../docs/externalKernelDesign.md#41-旧会话)），借此协调宿主与左栏回执，未提供回调的页面保留本地处理。

- **首页思考强度**的模型详情和滑块共用 [useConversationModel](./src/components/agent/conversation/useConversationModel.ts) 保存队列。确认模型时只更新当前卡片需要的模型标识，对话结算与历史轮询独立处理。
- **Bot 文档预览**由 `botDocPreviewDrawer.vue` 承载，`docQuestion.vue` 管理提问和引用。单聊草稿、跨文档引用定位、修订请求与并排阅读见[文档引擎总纲 §5.1](../../../docs/codaDocsDesign.md#51-在-bot-预览中提问)。
- [安装版模块加载器](./src/lib/moduleBundleInstalled.ts) 为同一窗口复用宿主依赖。Work、Science 按需提供文档引擎，并行加载 Harness 不替换已就绪的编辑器。编辑器载入失败时清理本次模块请求，下次打开可重试。

- **调用与托管方**　[桌面外壳](../shell/readme.md)通过 Rust 宿主网关提供 `build/web`。浏览器进入电脑时，`relaySession.ts` 在业务请求前安装同源身份处理并读取设备账号。普通桌面窗口直接读取本机设置。
- **依赖的内部包**：`@coda/asr`、`@coda/bot`、`@coda/contracts`、`@coda/tokens`（设计语义 Token 单一真值包，取值见 [`docs/designSystem.md`](../../../docs/designSystem.md) v3.0）、`@coda/harness`（仅桌面构建与按需下载；只经 `src/lib/harness.ts` 的 `loadHarness()` 加载公开入口，宿主在加载前注入 `HarnessHost`）、`@coda/science`（仅桌面构建与按需下载；只经 `src/lib/science.ts` 的 `loadScience()` 加载公开入口，宿主在加载前注入 `ScienceHost`）、`@coda/news`（N1 作为桌面 Coda Bot 内置模块打包，不随移动端与独立 App 构建打包或提供；只经 `src/lib/news.ts` 的 `loadNews()` 加载公开入口，宿主在加载前注入 `NewsHost`）、`@coda/i18n`、`@coda/identity`、`@coda/model-icons`、`@coda/music`、`@coda/node-shared`、`@coda/nodes-scaffold`、`@coda/tools-scaffold`（仅保留第三方自定义 v2 插件回退加载）、`@coda/workbench`（仅桌面开发打包与桌面按需下载；工作台只经 `src/lib/workbench.ts` 的 `loadWorkbench()` 加载公开入口，宿主在加载前注入 `WorkbenchHost`）。
- **明确不做**：不直接接触 S3 或持有上游站点 Key；桌面端 OIDC 令牌不进入页面或 `localStorage`，离线自定义供应商 API Key 仅在用户于本机设置页首次录入或更换时经密码框提交给本机宿主，已保存的完整 Key 不回传页面也不进 `localStorage`（列表与管理接口只返回掩码）；不为单端维护分裂的前端代码分支。

## 开发与构建命令

桌面联调在仓库根目录运行 `bun run dev`，由 Tauri 启动后端并挂载 Vite 热更新。下面是 `apps/desktop/ui` 包自己的命令，可在该目录执行，也可从根目录运行 `bun run --cwd apps/desktop/ui <script>`。

- `bun run dev`：启动 Vite 开发服务器，只监听本机（默认代理本地 `127.0.0.1:3000` 的 `/api`、`/mcp`、`/a2a`）；需要让其他设备打开开发页面时手动加 `--host`，此时接口也会经代理对局域网开放
- `bun run build`：构建桌面前端产物到 `build/web`
- `bun run dev:web` 和 `bun run build:web` 兼容原有的接力页面命令，通过 npm 工作区调用接力包的 `dev:ui` 和 `build:ui`。桌面开发服务经 [`@coda/desktop-ui/dev`](./desktopDev.ts) 提供给原生壳。两个 Vite 入口共用源码访问范围，包含[产品模块](../../../modules/readme.md)、[共享包](../../../packages/readme.md)和[插件脚手架](../../../plugins/readme.md)。
- `bun run preview`：执行 `vite preview` 预览构建产物
- `bun run typecheck`：运行 `vue-tsc` 进行类型检查

根目录运行 `bun run dev:desktopUi` 或 `bun run build:desktopUi` 单独启动或构建桌面界面。接力页使用 `dev:relayUi` 与 `build:relayUi`。

本机桌面拖放文件统一使用 [workspaceFiles.importLocal](./src/lib/workspaceFiles.ts)，提交桌面标识、工程目录和租约，由宿主核验来源。

## 受控浏览器

[浏览器卡片](./src/components/builtinTools/browser/browserPanel.vue) 按任务回执展示控制器请求次数与 Token 明细。侧栏打开同一会话时，卡片只保留状态与用量，收起后恢复画面。浏览器运行时，主窗口和模块独立窗口都可在「设置 → 浏览器会话」打开本窗口的接管面板。需要敏感输入时入口显示「浏览器需你输入」。接管面板、消息卡与侧栏共用 [browserClient.ts](./src/components/builtinTools/browser/browserClient.ts) 管理画面流和输入队列，滚动按帧合并。[Harness 浏览器侧栏](./src/components/builtinTools/browser/browserSidebarPane.vue) 支持手动打开空白页，按可用宽高和屏幕倍率订阅高清画面，宿主负责网页重排。视口归属、切换标签页时的输入清理与响应顺序见[受控浏览器设计 §3.6](../../../docs/browserUseDesign.md#36-常驻远程状态与接管面板b4)。

## 远程桌面

[查看器与本机确认](./src/components/remoteDesktop/readme.md)使用宿主机能力选择查看方式和快捷键，画面可播放后启用输入。查看器支持按视口缩放、选择可用显示器和 H.264 回退，统计显示实际编码与三端自适应目标。Linux 桌面通过系统浏览器打开浏览器接力选机页登录并选择接力设备，构建时使用 `CODA_DESKTOP_WORKBENCH_ORIGIN` 指向浏览器接力服务。

## 关键约定

- 更新重启、分屏与模块独立窗口的离开流程见[模块分屏设计](../../../docs/moduleSplitDesign.md)。主会话生成次数按[会话目标预算](../../../docs/sessionGoalDesign.md)计算，不能当作实际扣费。每日用量小票区分估算金额和未计价用量，统计口径见[匿名统计服务](../../../services/telemetry/readme.md)。

- 桌面主人及同账号接力的 Bot 单聊与 Work 顶层会话共用 [useSessionGoal.ts](./src/components/agent/conversation/useSessionGoal.ts)。[对话输入区](./src/components/agent/conversation.vue)在无目标时也可逐项核实中断操作，保留输入草稿，核实后由主人手动继续。接口与决议语义见[会话目标设计](../../../docs/sessionGoalDesign.md#35-中断后的核实与恢复)。

- **小驼峰与 SFC 顺序**：新建文件与文件夹、自有变量与函数、自有组件标签及组件属性（含第三方组件属性）一律用小驼峰；`.vue` 顶层区块顺序固定为 `<template>` → `<script>` → `<style>`；不手改自动生成的声明文件（见 [AGENTS.md §命名与代码风格](../../../AGENTS.md)）。
- **应用快捷键**：命令目录与默认键位在 `@coda/contracts/appShortcuts`（对齐 Claude Desktop：⌘, 设置、⌘/ 查看快捷键、⌘N 新建、⌘B 收放左栏、⌘F 查找当前 Bot 对话、⌘1…⌘5 一级入口、⇧⌘B 在 Coda 与最近模块间切换、⌘ `=` / `-` / `0` 字体大小；Harness 的 ⌘K 搜索、⇧⌘] / ⇧⌘[ 与 Ctrl+Tab / Ctrl+Shift+Tab 切换会话、⇧⌘D 变更面板、Ctrl+`` ` `` 终端面板、`⌘\` 收放右栏、⇧⌘M 放大右栏；Science / News 的 ⇧⌘M；News 伴随抽屉 ⇧⌘N；其他系统把 ⌘ 换成 Ctrl）。`src/lib/appShortcuts.ts` 在 window 冒泡阶段统一识别（页面或编辑器已 `preventDefault` 的按键优先；输入法组字与 Windows / Linux 的 AltGr 打字符不算，非组字态带 ⌘/Ctrl 的按键不受 IME `keyCode === 229` 误拦；终端里不带其他修饰键的 Ctrl+字母等控制字符、富文本（TipTap / ProseMirror）与代码编辑区里的 Ctrl/⌘ + B / I / U 留给焦点处；聊天输入框 `x-sender` 经 `@coda/node-shared/xSenderComposition` 的 `createXSender` + `guardXSenderComposition` 屏蔽其全局 `window` 撤销拦截、接管撤销/重做与常用编辑快捷键并放行 `Ctrl+Tab` / `⌘B` / `⌘N` 等应用快捷键；新手引导期间只响应字体大小），命中后经 `src/lib/menuCommand.ts` 的菜单命令总线交给宿主组件或前台模块页面；字母与常用标点按键盘布局所印字符认键，数字行与反引号键先按物理键位（AZERTY 等布局这一排印的是符号）再按所印字符，其余按物理键位；WebView 自带的页面缩放一律取消；Windows 上 WebView2 自带的页面内查找（Ctrl+F、F3、Ctrl+G）、打印（Ctrl+P）、光标浏览（F7）与前进后退（Alt+←/→、浏览器键）在页面未处理时也取消，Ctrl+R / F5 重新载入保留，与 macOS 的 ⌘R 一致。浏览器宿主（云端接力等）里 Ctrl+N、Ctrl+数字等多被浏览器占用，通用命令只保留一级入口互切，模块命令照常。主人可在「设置 → 通用 → 快捷键」（`src/components/settings/panels/shortcuts.vue`，手机端以外）按「通用」与已安装并启用的各模块分组改键或取消绑定，只列当前用得上的命令（入口栏没有的第 N 个入口不列，也不参与冲突检查），只存与默认不同的项到 `settings.shortcuts`（主人改过的键优先于其他命令的默认键），录制时 Esc 只取消录制；校验要求带 Ctrl 或 ⌘ / Win（F1–F24 除外），拒绝系统保留键（macOS ⌘Q / ⌘W / ⌘H / ⌘M / ⌘R 与编辑键，其他系统 Alt+F4、编辑键与终端复制粘贴）与可同时生效的命令重复。⌘/ 在已开的设置弹窗里就地切到这一栏，否则经 `src/lib/settingsReveal.ts` 挂起切换请求后发出 `settings` 命令，由前台页面打开自己的设置。Work 画布快捷键（`settings.general.canvasShortcuts`）也在这一页的 Work 分组里，「恢复默认」一并复位。宿主经 `appShortcutHint` 把当前键位提供给各模块的提示文字，Harness 终端经 `isAppShortcut`、受控浏览器面板经 `matchAppShortcut`、会话内交互卡片（权限、提问、模型/目标选择、部署等）经 `stopPropagationUnlessAppShortcut` 统一放行已命中的全局与模块应用快捷键（同时继续隔离单键画布快捷键）。macOS 原生菜单的「设置…」「新建」不再带加速键，改键后旧键不会经菜单继续生效，仅在快捷键录制输入（`keyInput.vue`）等显式捕获控件内不响应全局命令，与 Windows / Linux 一致。
- **输入法回车不算提交**：`src/lib/imeEnter.ts` 在窗口捕获阶段拦下属于输入法上屏的回车（组字中、`keyCode` 229，以及 WebKit 上同一输入区在无其他按键或交互插入的极短窗口内紧跟 `compositionend` 的那一下；非回车按键、按键抬起、重新组字、指针按下与失焦时立即清除）及其 keyup，组件里的「回车即发送 / 确认」不必各自判断组字；终端、代码编辑器与富文本编辑器自行处理组字，不受影响。
- **外部链接**：桌面端由 `src/lib/externalLinks.ts` 的 `registerExternalLinks()` 在冒泡阶段统一接管未被业务组件处理的 `http` / `https` / `mailto` 链接点击（含中键与 ⌘/Ctrl 点击，划选文本时不触发），经 `window.open(..., "_blank")` 交外壳用系统浏览器打开（macOS WKWebView 里 `<a target="_blank">` 会被导航白名单取消）；组件需要主动打开外部地址时调用 `openExternalUrl`，不要自己拼外壳命令。
- **通知与提示音**：`src/lib/notifications.ts` 统一处理任务完成、向用户提问与请求授权的提醒，配置持久化在 `settings.notifications`（「设置 → 通用 → 通知与声音」，`src/components/settings/panels/notifications.vue`）。任务完成模式（`unfocused` / `always` / `off`）与请求授权、向你提问两个开关同时决定系统通知与提示音：关闭即完全不提醒，`unfocused` 与授权、提问提醒只在窗口未聚焦或在后台时触发。1.2 秒内连着来的完成提醒合并成一条，授权与提问照样弹出、只是不再响。提示音在 `off`、三套 Web Audio 实时合成风格（`glass` / `marimba` / `rhodes`，系统通知传 `silent: true` 防叠音）与「系统默认」（`system`，由系统通知自带提示音播放）间切换。系统通知在 macOS 经外壳 `POST /api/desktop/notification/{permission,show}` 走 `UNUserNotificationCenter`（WKWebView 没有网页通知接口；只在打包好的 `.app` 里可用，点按通知把主窗口带到前台），Windows 用 WebView2 的网页通知，Linux 由外壳放行 WebKitGTK 的通知授权后用网页通知。Harness 模块包经 `HarnessHost.notifyAttention` 可选桥接复用同一套通知与去重逻辑。
- **线上未开放能力**：登录只有 Coda 账号一个入口，合作站点账号在账户中心关联；桌面图片、视频、语音与音乐生成按账号及关联来源的网关模型目录和操作权限展示，线上向量模型、钱包额度与充值等未开放入口隐藏或明确提示暂未开放；已保存的旧编号只在内存里[对回现在的条目](../../../docs/designSystem.md#1114-模型选择d75)，找不到时提示「模型已下线，请重选」，不批量改写设置。规则以[在线身份与模型网关](../../../docs/rules/identity.md)为准。
- **工作区文件统一入口**：组件与工具统一使用 `src/lib/workspaceFiles.ts` 的 `useWorkspaceFiles`，调用方不另封装 Axios、不手拼 `/api/workspaces/files/*`、不另写环境分支（见[前端工作区文件](../../../docs/rules/storage.md#前端工作区文件)）。
- **目录快照与保存边界**：防抖、保存队列和跨 `await` 的多步操作须在开始时取得目录快照并固定目录实例；错误原样抛出，不吞掉写入失败（见[前端工作区文件](../../../docs/rules/storage.md#前端工作区文件)）。
- **工程清单与账号**：清单读写经 `src/lib/projectManifest.ts`，账号状态与联网生产前清单校验经 `src/lib/cloudClient.ts`（见[工程清单与工程位置](../../../docs/rules/storage.md#工程清单与工程位置)）。
- **Coda、Work、Harness、Science 与 News 切换保活**：Coda（`/coda`）、Work（`/work`、`/workbench`、`/workspace`）、Harness（`/harness`）、Science（`/science`）与 News（`/news`）按路由切换，Coda 页首次进入后隐藏保留，切到 `/coda` 或 `/harness` 时已打开的 `/workbench` 留在后台隐藏保活，切到 `/science` 或 `/news` 前先经离开守卫保存并释放后台 `/workbench` 租约后卸下（仍记着工程，回来时重新挂载并领取租约）；Work 首页与协作空间、Harness、Science 与 News 切走后最后停留的页面隐藏保留，切回时原样继续（见[入口切换](../../../docs/rules/bot.md#入口切换)）。

## 相关文档

- [桌面应用](../readme.md) · [包清单](./package.json) · [开发白皮书](../../../docs/developerWhitepaper.md)
- [开发与构建指南](../../../docs/development.md)
- [模块边界说明](../../../docs/moduleBoundaries.md)
- [Coda 本体与模块入口](../../../docs/botMode.md)
- [跨端接力与工程清单](../../../docs/crossDeviceHandoff.md)

