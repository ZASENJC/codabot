# Work 工作台（`@coda/workbench`）

`@coda/workbench` 是 Work 的全部前端：首页、独立模块页（内置 Harness 与 DSH）、画布工作台、文件面板与素材库。画布从 `apps/desktop/web/src/pages/workspace` 拆出，首页与模块页从 `pages/home`、`pages/module` 搬入。本包不导入任何 `apps/*` 源码；需要的共享能力（工作区文件、当前工程、设置、账号、单端占用、页面控制、剪贴板、提示框与宿主界面组件等）由宿主在加载前注入。Work 只负责前端的下载、安装与嵌入界面；它用到的后端能力（`/api/agent/*`、模块进程、插件、工作区文件）常驻宿主：桌面在 `crates/codaRuntime`，Android 在 `apps/desktop/server`。Coda 同样在用，不随本包删除。

本包属于产品系列中的 **Coda for Work**。其中 `src/module/`、`src/harnessPicker.vue` 与 `src/codaWork.ts` 属于 **Coda Harness**，计划拆到独立的 `@coda/harness`，拆出之前暂留本包；其中 DSH 相关的页面与 harness 选择按 D11 删除（见 [`docs/productFamily.md`](../../docs/productFamily.md) 第 4.3、4.4、7.2 节）。

## 公开入口

| 入口 | 源文件 | 职责 |
| --- | --- | --- |
| `@coda/workbench` | `src/index.ts` | `installWorkbench(host)` 安装宿主；`loadHomePage()`、`loadModulePage()`、`loadWorkspacePage()`、`loadAssetLibraryDialog()`、`loadExtensionAssociationsDialog()` 按需加载页面与组件；导出 `WorkbenchHost`、`WorkbenchControl` 等契约类型 |
| `@coda/workbench/canvasShortcuts` | `src/canvasShortcuts.ts` | 画布快捷键的默认值、规范化与匹配；纯函数，不依赖宿主，供宿主设置页与设置规范化使用 |

内部文件只能经这些加载函数取用，`package.json` 的 `exports` 不开放深层路径。

## 宿主契约

`src/host.ts` 的 `WorkbenchHost` 列出工作台对宿主的全部依赖，字段与宿主原导出同名，实现就是宿主那一份：

- 文件与工程：`useWorkspaceFiles`、`workspace`（当前工程 Pinia store：当前工程、最近工程列表、清单与加载状态，新建、打开、重命名、移除工程，`loadRelayProjects`、`blankCanvas`）、`prepareCloudProject`。
- 文本 AI：`ai.run(input, signal)` 提供文本生成、流式正文与思考，以及顺序执行的节点私有工具。
- 设置与环境：`settings`、`saveSettings`、`settingsStorage`、`generalSettings`、`modelChoices`、`effectiveCloudSite`、主题、`hostCapabilities`、平台、接力与视口标记、`appMode`、`modeChosen`（已移除首次分屏，保留只读 `true` 兼容已发布的 v4 工作台签名包）、菜单命令、匿名统计。
- 账号与线上 Web：`requireLogin`、`sessionUser`、`forgetLocalDirectory`、`localDirectorySupported`；DSH 模块页用的 `peekDesktopAccount`、`readAccount`、`isStaleAccountError`、`selectedSite`、`selectSite`、`refreshAiModels`。
- 剪贴板与下载：`readClipboardFiles`、`readClipboardText`、`writeClipboardImage`、`writeClipboardText`、`saveFile`。
- 占用与控制：`acquireLease`、`releaseLease`、`registerWorkspaceControl`、`waitForControlValue`、MCP 开关、内置 Agent 的作用域 `agentScopeKey`。harness 清单与选择在本包 `src/codaWork.ts`。
- 进出工作台：`staysInBackground(to)`（切到 Coda 时是否留在后台）、`leaveWorkspace()`（失去占用时关闭）、`exitProject()`（菜单退出回到首页）。
- 提示与动效：`toast`、`confirmDialog`、`createEasedFollow`。
- 宿主界面组件（`components`）：`qrCode`、`userMenu`、`settings`、`accountPanel`、`agent`、`mentionThumbnail`、`messageMarkdown`、`workspacePicker`、`workMark`、`bg` 与界面基础组件（`actionButton`、`modalDialog`、`dropdownMenu`、`dropdownItem`、`selectBox`、`selectGroup`、`selectOption`、`textInput`）。这些 Coda 也在用，由宿主提供同一份。

宿主实现在 `apps/desktop/web/src/lib/workbench.ts`：`loadWorkbench()` 动态导入本包、安装同一个宿主对象并返回公开入口；路由 `/home`、`/module/*`、`/workspace` 与插件管理的“默认打开方式”都只经它加载。工作台内部用 `useHost()` 取用宿主，宿主必须先安装，否则直接报错。改动契约时两边一起改，宿主 `createWorkbenchHost()` 的类型检查会拦下不一致。

`vue`、`vue-router`、`element-plus`、`axios` 是对等依赖，与宿主共用同一实例（`axios` 默认实例上挂有宿主的会话拦截器）。画布、文档与节点运行所需的 `@vue-flow/*`、`dockview-vue`、`three`、`@tiptap/*` 等由本包声明。节点的 `NodeAiHost.run` 接入宿主 `apps/desktop/web/src/lib/workbenchAi.ts`。宿主接口 v4 移除了旧节点 AI 命名空间；依赖它的 UMD 加载时会提示维护者更新调用并重建。其他节点与文件扩展的宿主全局（`codaTiptapHost`、`codaExtHost`）由本包在画布与文档面板中设置。TS 与 Rust 按同一宿主接口版本核验签名包。

## 目录

| 路径 | 职责 |
| --- | --- |
| `src/home/` | Work 首页：`index.vue`（最近工程、新建与打开工程、素材库与本地 harness 入口）、`homeHero`、`homeRail`、`projectCarousel`、`projectGrid`、`projectCard`、`projectCover` 与弹窗动效 `dockMotion.ts` |
| `src/module/` | 独立模块页：`index.vue`（DSH 与其他本机模块，也作为工作区里的 Work 覆盖层嵌入）、`piAgent.vue`（内置 Harness） |
| `src/harnessPicker.vue`、`src/codaWork.ts` | 本地 harness 选择弹窗与 harness 清单、所选 harness 的读写 |
| `src/workspace/` | 工作台页面：`index.vue`（顶栏、面板切换、页面控制登记、离开守卫）、`panels/canvas/`（画布、节点加载、素材库、任务日志）、`panels/document/`（文件树、编辑器与文件扩展）、`components/`（工作台菜单、浮动 Agent 外框） |
| `src/assetLibraryDialog.vue` | Work 首页的素材库弹窗 |
| `src/extensionAssociationsDialog.vue` | 插件管理中文件扩展的默认打开方式 |
| `src/audioTranscription.ts` | 节点与工作台工具共用的本机音频转写入口 |
| `src/tiptapHost.ts` | 节点与文件扩展需要时加载的 Tiptap 宿主全局 |

## 构建与检查

有两种取用方式，由宿主构建决定（`apps/desktop/web/vite.config.ts`）：

- **打包**：线上 Web（`build:web`）与桌面开发模式直接以源码打包本包，宿主 `lib/workbenchSource.ts` 动态导入 `@coda/workbench`。
- **按需下载**：桌面客户端构建（shell 构建脚本设置 `CODA_WEB_WORKBENCH=installed`）不打包本包，`lib/workbenchSource.ts` 换成 `lib/workbenchInstalled.ts`，从本机 `/api/workbench/files` 加载已下载的 `workbench.js` 与 `workbench.css`。

`bun run build` 把本包打成一个 IIFE 脚本（全局名 `codaWorkbench`）和一份样式，输出到 `build/workbench/`。`vite.config.ts` 的 `sharedModules`（`vue`、`vue-router`、`element-plus`、`axios`、`@coda/i18n/vue`、`@coda/model-icons` 等）不打进包，运行时从宿主设置的 `window.codaWorkbenchHost` 取用，名单改动时两边同改。独立构建没有宿主的组件自动注册：本包模板用到的宿主组件都要经 `useHost().components` 显式取用，否则按需下载模式下会解析不到（构建后可在 `workbench.js` 中搜 `resolveComponent` 核对）。宿主注入接口（`WorkbenchHost`）有不兼容变化时，把 `@coda/contracts/desktop` 的 `workbenchHostVersion` 加一，旧包不会被新客户端加载。

在本目录执行 `bun run typecheck` 做独立类型检查；宿主侧执行 `bun run --cwd apps/desktop/web typecheck`、`build`、`build:web`，以及 `CODA_WEB_WORKBENCH=installed bun run --cwd apps/desktop/web build` 确认桌面产物不含工作台。

## 签名包、下载与删除

- **发布**：`apps/desktop/shell/scripts/publishRelease.ts` 调用 `packWorkbench.ts` 构建本包，用桌面更新的同一把 Ed25519 私钥签名，生成 `workbench-<版本>.js`、`.css` 与 `.sig.json`。签名 payload 是 `workbenchReleasePayload`（`kind: "workbench"`、版本、宿主接口版本、两个文件的 SHA-256 与大小），带 `kind` 字段，不能与平台更新签名互相冒用。三个文件先于平台清单上传到主源 `dl.codabot.app/desktop`；同一版本线上已有签名时不再重传。GitHub 备源不含工作台。
- **下载**（桌面在 `crates/codaRuntime/src/routes/workbench.rs`，验签用 `crates/codaCore/src/update.rs` 的 `verifyWorkbench`；Android 仍为 `apps/desktop/server/src/utils/workbench`）：用构建时写入的更新公钥验签，核对版本与 Coda 一致、宿主接口版本一致，按签名里的大小与哈希下载两个文件（不跟随重定向），写入 `<数据目录>/workbench/<版本>-<uuid>/` 后才切换 `current.json`；失败时原有安装不受影响。每次进程启动首次读取时重新验签并核对文件哈希，被改动的安装视为未安装。
- **自动下载**：已安装但版本不一致时（应用升级后）在后台更新，开关关闭时也更新（Coda 仍在后台用它）；没装过时，只有用过 Work（有最近工程或首次选了 Work）且没删除过、开关开着才自动下载，新装用户需在「设置 → 独立模块」手动下载。
- **删除**：先按离开守卫离开 Work，再删除安装目录并留下 `removed` 标记，之后不再自动下载；工程、会话与设置保留。工作台未下载或已删除时界面只剩 Coda，Coda 与对外 MCP 的工作台、文档工具也停用（服务端 `isWorkbenchInstalled()`、前端 `workbenchInstalled`）。

## 开关与现状

- 启用/关闭开关在「设置 → 独立模块」（`settings.workbench.enabled`，缺省开启），只管 Work 界面（服务端 `isWorkbenchAvailable()`、前端 `workbenchAvailable`）：关闭后宿主路由只放行 `/coda`，不显示本包页面，在 Work 中打开工程（Coda 的 `openInHarness`、对外 MCP 的 `openProject`）停用；已下载的工作台仍供 Coda 在后台打开工程、操作画布与文档（`lib/modeRoute.ts` 的 `runWorkbenchCall`），对外 MCP 照常暴露文档与画布工具。关闭前宿主经 `leaveWork()` 让工作台按离开守卫保存并释放占用（`staysInBackground` 在关闭时返回 false）。
- 宿主设置里的画布快捷键、节点菜单与插件管理仍在宿主，只经公开入口取用本包。
