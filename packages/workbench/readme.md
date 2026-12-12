# Work 工作台（`@coda/workbench`）

协作空间 API 适配器 `src/collab/api.ts` 和 [原生 iOS](../../apps/ios/readme.md) 共用 [C4 契约](../contracts/readme.md)。iOS 只经接力使用协作空间，画布保留在桌面端。

`@coda/workbench` 是 Work 的桌面前端：首页（`/work`）、画布工作台（`/workbench`）、团队协作空间（`/workspace`）与文件面板；媒体管理用按工程的「库」（见下文），不再有全局素材库。画布与协作空间从宿主独立拆包，本包不导入任何 `apps/*` 或其他模块包源码；需要的共享能力（工作区文件、当前工程、设置、单端占用、页面控制、剪贴板、系统文件拖放、提示框与宿主界面组件，以及 Cloudflare 部署引导跳入 `startCfDeployGuide` 等）由宿主在加载前注入。Work 只负责前端的下载、安装与嵌入界面；它用到的后端能力（`/api/agent/*`、插件、工作区文件、57 条业务 + 6 条工具包管理 `/api/workspace/*` 原生协作空间路由）常驻客户端 Rust 宿主（`crates/codaRuntime` + `crates/codaWork`），Coda 同样在用，不随本包删除。

本包属于产品系列中的 **Coda for Work**。编程 Agent 在独立的 [`@coda/harness`](../harness/readme.md)，画布工作台不内嵌 Harness，工作台内的 Agent 入口只有右上角的 Coda Bot 浮窗。

## 公开入口

| 入口 | 源文件 | 职责 |
| --- | --- | --- |
| `@coda/workbench` | `src/index.ts` | `installWorkbench(host)` 安装宿主；`loadHomePage()`（`/work`）、`loadWorkbenchPage()`（`/workbench`）、`loadWorkspacePage()`（`/workspace/:id?`）、`loadExtensionAssociationsDialog()` 按需加载页面与组件；导出 `WorkbenchHost`、`WorkbenchControl` 等契约类型 |
| `@coda/workbench/canvasShortcuts` | `src/canvasShortcuts.ts` | 纯重导出 `@coda/contracts/canvasShortcuts`（保留兼容旧引用，宿主与设置页直接从 `@coda/contracts/canvasShortcuts` 导入） |

内部文件只能经这些加载函数取用，`package.json` 的 `exports` 不开放深层路径。

## 宿主契约

`src/host.ts` 的 `WorkbenchHost`（当前宿主接口版本 `workbenchHostVersion = 9`）列出工作台对宿主的全部依赖，字段与宿主原导出同名，实现就是宿主那一份：

- 文件与工程：`useWorkspaceFiles`（含库接口 `listLibrary`、`renameLibraryItem`、`recordLibraryImports`、`exportLibraryItems`）、`workspace`（当前工程 Pinia store：当前工程、最近工程列表、清单与加载状态，新建、打开、重命名、移除工程，`loadRelayProjects`、`blankCanvas`）、`prepareCloudProject`。
- 文本 AI：`ai.run(input, signal)` 提供文本生成、流式正文与思考，以及顺序执行的节点私有工具。
- 设置与环境：`settings`、`saveSettings`、`settingsStorage`、`generalSettings`、`modelChoices`、`effectiveCloudSite`、主题、`hostCapabilities`（`agent`、`revealFile`）、平台、接力、独立 Work 应用标记（`isStandaloneWorkApp`）与视口标记、`appMode`、菜单命令、匿名统计。
- 登录状态：`requireLogin`、`sessionUser`。
- 剪贴板与下载：`readClipboardFiles`、`readClipboardText`、`writeClipboardImage`、`writeClipboardText`、`saveFile`。
- 占用与控制：`acquireLease`、`releaseLease`、`registerWorkspaceControl`、`waitForControlValue`。
- 进出工作台与协作空间联动：`staysInBackground(to)`（离开当前 Work 页面时是否留在后台：画布工作台只在切到 `/coda` 或 `/harness` 时，首页与协作空间切到任何其他一级入口时，均不保存、不释放占用、不确认放弃）、`leaveWorkspace()`（失去占用时关闭）、`exitProject()`（菜单退出回到首页）、`pendingWorkspaceId`（`openInWorkspace` 卡片或外部命令传入的待进入协作空间 ID）、`startCfDeployGuide`（唤起 Cloudflare 部署引导，Coda Bot 下切回 `/coda` 激活引导，独立 Work App 下由浮窗 Agent 承接）、`registerCollabLeaveGuard`（登记协作空间未保存离开守卫）。
- 提示与动效：`toast`、`confirmDialog`、`createEasedFollow`。
- 宿主界面组件（`components`）：`qrCode`、`userMenu`、`settings`、`agent`、`mentionThumbnail`、`workspacePicker`、`workMark` 与界面基础组件（`actionButton`、`dropdownMenu`、`dropdownItem`、可选 `imageEditor`、`spinnerIcon`）。画布 `panels/canvas/index.vue` 通过 `provide("openImageEditor", ...)` 将宿主 `imageEditor` 提供给图片节点与图片生成节点全屏打开并支持保存/宫格切分回写为连线图片节点；「库」面板 `libraryPanel.vue` 打开图片时同样优先复用 `imageEditor` 并支持保存与切分入库。

宿主实现在 `apps/desktop/web/src/lib/workbench.ts`：`loadWorkbench()` 动态导入本包、安装同一个宿主对象并返回公开入口；路由 `/work`、`/workbench`、`/workspace/:id?` 与插件管理的“默认打开方式”都只经它加载。工作台内部用 `useHost()` 取用宿主，宿主必须先安装，否则直接报错。改动契约时两边一起改，宿主 `createWorkbenchHost()` 的类型检查会拦下不一致。

画布接收系统文件拖放：桌面外壳接管系统拖放后页面的 HTML5 放置区收不到本机文件，外壳改以 `coda:file-drop` 事件转发阶段、本机路径与物理像素坐标，宿主经 `onFileDrop` 交给画布；画布按 `devicePixelRatio` 换算坐标，只接受落在当前画布空白处（`.vue-flow__pane`）的拖放并显示淡蓝提示，松开后经工作区文件 `importLocal`（`POST /api/workspaces/files/importLocal`，仅本机桌面页面）由本机服务把文件流式复制进 `assets/<节点 ID>/`，再按图片、音频、视频、文档（`documentFormats.ts` 全量 24 种格式建 `fileNode`，非空且上限 100 MB）、文本建节点；文本与网页拖入一致，读出内容存进节点后删除临时副本（上限 20 MB），文件夹与无扩展名文件提示不支持，音视频单个文件上限 4 GiB。

「库」绑定当前工程：画布左上菜单的「库」按钮打开 `panels/canvas/components/libraryPanel.vue`，列出工程 `assets/` 下生成（`assets/generated/`）与导入（`assets/<节点 ID>/` 第一层）的图片、视频、音频。库是虚拟视图，不另存副本、也不用软链接（工作区文件接口拒绝软链接）：库里的文件就是画布节点引用的那份，路径随工程目录走。显示名依次取用户在库里起的名字、导入时的原始文件名、生成歌曲的歌名、磁盘文件名；改名只改显示名，记在工程 `.coda/library.json`（不放进严格校验的 `.coda.json`），生成提示词与模型取自 `.coda/tasks.json`。面板支持搜索、按类型与来源（生成 / 导入）筛选、⌘ / Ctrl / Shift 多选、双击预览、右键菜单；拖到画布时 `canvasDrop.ts` 的 `startLibraryDrag` 只带工程内路径，新节点直接引用原文件；导出在本机桌面由 `/api/workspaces/files/library/export` 直接复制到所选文件夹（同名自动编号、不覆盖），其他环境逐个另存；「在访达中显示」复用 `reveal`。从系统、网页拖入或选择上传的媒体在导入成功后经 `recordLibraryImports` 记下原始文件名。删除工作台时不再被其他工作台引用的节点目录照旧清理，库里随之消失；`assets/generated/` 不随工作台删除。已移除的旧全局素材库 `<data>/assets` 里的文件原样留在磁盘，不迁移。

`vue`、`vue-router`、`element-plus`、`axios` 是对等依赖，与宿主共用同一实例（`axios` 默认实例上挂有宿主的会话拦截器）。画布、文档与节点运行所需的 `@vue-flow/*`、`dockview-vue`、`three`、`@tiptap/*` 等由本包声明，画布上下文与操作 Schema 统一从 `@coda/contracts/canvas` 导入。节点的 `NodeAiHost.run` 接入宿主 `apps/desktop/web/src/lib/workbenchAi.ts`。其他节点与文件扩展的宿主全局（`codaTiptapHost`、`codaExtHost`）由本包在画布与文档面板中设置。TS 与 Rust 按同一宿主接口版本核验签名包。

## 目录

| 路径 | 职责 |
| --- | --- |
| `src/home/` | Work 首页：`index.vue`（双轨切换「画布工程」与「Workspace 协作空间」、最近工程、新建与打开工程）、`homeHero`、`projectCarousel`、`projectGrid`、`projectCard`、`projectCover`、协作空间新建/连接弹窗 `collabSetupDialog`（本地空间、Cloudflare 一键建云空间、连接在线空间） |
| `src/workspace/` | 画布工作台页面：`index.vue`（顶栏、工作台/文件切换、Coda Bot 浮窗入口、页面控制登记、离开守卫）、`panels/canvas/`（画布、节点加载、任务日志）、`panels/document/`（文件树、编辑器与文件扩展）、`components/`（工作台菜单、浮动 Agent 外框） |
| `src/collab/` | 团队协作空间页面（`/workspace/:id?`）：`index.vue`、`collabSidebar.vue`、`todoBoardView.vue`（TODO 便签双视图）、`docEditorView.vue` & `mermaidBlock.vue` & `docConflictModal.vue`（Tiptap 文档、`.docx` 原生导入导出、`.pdf` 原生排版导出与 `409` 冲突合并）、`opsKbView.vue` & `diffUtils.ts`（运维知识库与强制审稿箱）、`surveyView.vue`（调研设计、CSV/`.xlsx` 样本导入导出与 AI 洞察分析）、`attachmentPreviewModal.vue`（基于 `@coda/doc-editors/viewer` 的 PDF / Word / Excel 附件内联预览）、`collabModal.vue`、`notionImportModal.vue`（从 Notion API 直连 / Markdown & CSV ZIP 双轨三步导入向导，受 Coda for Work 内置插件 `notionImport` 开关门控，关闭时同步隐藏侧栏与设置页入口）、`workspaceSettingsModal.vue`（成员与邀请码、远端 Agent Token，以及本机协作空间工具包「外部 Agent 授权」`coda_wst_` 的签发、接入片段、吊销与只给真人的接口清单，见 `docs/workWorkspaceToolkitDesign.md` §5）、`api.ts` |
| `src/extensionAssociationsDialog.vue` | 插件管理中文件扩展的默认打开方式（基于 `collab/collabModal.vue` 与宿主下拉原语） |
| `src/audioTranscription.ts` | 节点与工作台工具共用的本机音频转写入口 |
| `src/tiptapHost.ts` | 节点与文件扩展需要时加载的 Tiptap 宿主全局 |

## 协作文档编辑

每个空间和文档使用独立编辑器。保存期间可继续输入，回执只推进对应版本，后续修改仍需再次保存。恢复历史前请先保存草稿或退出编辑并确认放弃。合并提交期间合并区只读，再次冲突只刷新远端对照，另存副本使用当前合并稿。Markdown 源码和合并稿保存时清除旧富文本缓存。在线编辑的续期和解锁使用首次取得的锁时间，避免旧窗口释放新锁。

## 构建与检查

有三种取用方式，由宿主构建决定（`apps/desktop/web/vite.config.ts`）：

- **打包**：桌面开发模式直接以源码打包本包，宿主 `lib/workbenchSource.ts` 动态导入 `@coda/workbench`。
- **按需下载**：桌面客户端构建（shell 构建脚本设置 `CODA_WEB_WORKBENCH=installed`）不打包本包，`lib/workbenchSource.ts` 换成 `lib/workbenchInstalled.ts`，从本机 `/api/workbench/files` 加载已下载的 `workbench.js` 与 `workbench.css`。
- **线上 Web 停用**：`build:web`（`--mode web`）设置 `VITE_CODA_WORKBENCH=disabled` 并把 `lib/workbenchSource.ts` 换成 `lib/workbenchUnavailable.ts`，绝不打包也不提供 `@coda/workbench`。

`bun run build` 把本包打成一个 IIFE 脚本（全局名 `codaWorkbench`）和一份样式，输出到 `build/workbench/`。`vite.config.ts` 的 `sharedModules`（`vue`、`vue-router`、`element-plus`、`axios`、`@coda/i18n/vue`、`@coda/model-icons` 等）不打进包，运行时从宿主设置的 `window.codaWorkbenchHost` 取用，名单改动时两边同改。独立构建没有宿主的组件自动注册：本包模板用到的宿主组件都要经 `useHost().components` 显式取用，否则按需下载模式下会解析不到（构建后可在 `workbench.js` 中搜 `resolveComponent` 核对）。宿主注入接口（`WorkbenchHost`）有不兼容变化时，把 `@coda/contracts/desktop` 的 `workbenchHostVersion` 加一，旧包不会被新客户端加载。

在本目录执行 `bun run typecheck` 做独立类型检查；宿主侧执行 `bun run --cwd apps/desktop/web typecheck`、`build`、`build:web`，以及 `CODA_WEB_WORKBENCH=installed CODA_WEB_HARNESS=installed CODA_WEB_SCIENCE=installed bun run --cwd apps/desktop/web build` 确认桌面产物不含这三个按需下载的模块包。

## 签名包、下载与删除

- **发布**：`apps/desktop/shell/scripts/publishRelease.ts` 调用 `packWorkbench.ts`（底层复用 `packModule.ts`）构建本包，用桌面更新的同一把 Ed25519 私钥签名，生成 `workbench-<版本>.js`、`.css` 与 `.sig.json`。签名 payload 是 `workbenchReleasePayload`（`kind: "workbench"`、版本、宿主接口版本、两个文件的 SHA-256 与大小），带 `kind` 字段，不能与平台更新或其他模块包签名互相冒用。三个文件先于平台清单上传到主源 `dl.codabot.app/desktop`；同一版本线上已有签名时不再重传。GitHub 备源不含模块包。
- **下载**（桌面在 `crates/codaRuntime/src/routes/workbench.rs`，验签复用 `crates/codaWork/src/lib.rs` 的 `workbenchSpec` 与 `crates/codaCore/src/update.rs` 的 `ModuleSpec::verify` / `verifyModule`）：用构建时写入的更新公钥验签，核对版本与 Coda 一致、宿主接口版本一致，按签名里的大小与哈希下载两个文件（不跟随重定向），写入 `<数据目录>/workbench/<版本>-<uuid>/` 后才切换 `current.json`；失败时原有安装不受影响。签名里的哈希与本机已装（或已预取）的文件相同时直接复制本机那份、不再下载，版本升级而模块内容没变时只取几 KB 的签名。每次进程启动首次读取时重新验签并核对文件哈希，被改动的安装视为未安装。三个模块（工作台、Harness、Science）共用这套实现，目录分别是 `<数据目录>/workbench/`、`harness/` 与 `science/`。
- **随应用更新预取**：签名绑定 Coda 版本号，所以每次应用升级，已安装的模块都要换成新版本的包。应用内更新下载并校验完安装包后，会顺带预取新版本的模块包（进度阶段 `modules`，界面显示「正在下载模块更新」），只处理已安装、未删除、当前没在下载或删除的模块：按上一条沿用本机相同的文件，其余下载，写入 `<版本>-<uuid>/` 新目录但不切换 `current.json`。预取时旧版本不认识新版本的宿主接口版本，所以只核对签名、类型、目标版本与文件（`ModuleSpec::verifyStaged`）。新版本进程启动时（`Control::new`，以及首次读取状态时）找到本版本的预取目录，按完整规则（含宿主接口版本）复核通过才切换 `current.json` 并清理旧版本，重启后不再联网下载。预取尽力而为，总时长上限 3 分钟，失败、超时或复核不过都退回下一条的自动下载。
- **自动下载**：已安装但版本不一致、也没有可用的预取包时（应用升级后）在后台更新，开关关闭时也更新（Coda 仍在后台用它）；没装过时，只有用过 Work（有最近工程或首次选了 Work）且没删除过、开关开着才自动下载，新装用户需在「设置 → 模块」手动下载。
- **清理旧版本**：只删名字为 `<版本>-<uuid>` 的安装目录，同级的其他数据一律不碰（`harness/` 下还有远程侧栏的同步绑定 `syncBindings/`、同步记录 `syncRecords/`、拖出暂存与主机列表等）。安装新版本后保留比它新的预取目录；下一次预取时清掉其他预取目录（保留当前安装）。
- **删除**：先按离开守卫离开 Work，再删除全部安装目录（含预取目录，同样只认 `<版本>-<uuid>`）并留下 `removed` 标记，之后不再自动下载或预取；工程、会话与设置保留。工作台未下载或已删除时界面只剩 Coda（若已装 Harness 则仍保留 Harness），Coda 与对外 MCP 的工作台、文档工具也停用（服务端 `isWorkbenchInstalled()`、前端 `workbenchInstalled`）。

## 开关与现状

- 启用/关闭开关在「设置 → 模块」（`settings.workbench.enabled`，缺省开启），只管 Work 界面（Rust `DesktopHost::workbench()` 对应三态 `Workbench::Missing | Background | Enabled`，前端对应 `workbenchAvailable`）：关闭后宿主路由不再放行 `/work`、`/workbench` 与 `/workspace`（若桌面 Harness 可用，仍放行 `/harness`），不显示本包 Work 页面，在 Work 中打开工程与协作空间（Coda 的 `openInHarness` / `openInWorkspace`、对外 MCP 的 `openProject` / `openWorkspace`）停用；已下载的工作台仍供 Coda 在后台打开工程、操作画布与文档（`lib/modeRoute.ts` 的 `runWorkbenchCall`），对外 MCP 照常暴露文档、画布与 32 个协作空间工具（以 `crates/codaWork/src/toolCatalog.rs` 的出口为准）。关闭前宿主经 `leaveWork()` 让工作台按离开守卫保存并释放占用（`staysInBackground` 在关闭时返回 false）。
- 宿主「设置 → 模块 → Coda for Work 设置」（独立 Coda for Work 应用位于「设置 → 通用 → Coda for Work」）提供「显示画布」（`settings.general.workCanvasVisible`，缺省开启）与「显示协作空间」（`settings.general.workCollabVisible`，缺省开启）开关，两者至少保留一项开启；关闭其中一项前会先按离开守卫安全离开对应页面（`/workbench` 或 `/workspace`），`/work` 首页随之隐藏顶部双轨切换胶囊并直接展示剩余视图（关闭画布时同时隐藏画布专属设置项），路由与快捷打开入口同步拦截被隐藏页面。画布快捷键、节点菜单与插件管理仍在宿主，只经公开入口取用本包。
