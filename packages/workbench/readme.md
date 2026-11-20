# Work 工作台（`@coda/workbench`）

`@coda/workbench` 是 Work 的画布工作台、文件面板与素材库。它从 `apps/desktop/web/src/pages/workspace` 拆出，不导入任何 `apps/*` 源码；需要的共享能力（工作区文件、当前工程、设置、单端占用、页面控制、剪贴板、宿主界面等）由宿主在加载前注入。目标是让工作台可以单独启用、关闭，后续单独下载、删除，Coda 作为主体不依赖它的内部实现。

## 公开入口

| 入口 | 源文件 | 职责 |
| --- | --- | --- |
| `@coda/workbench` | `src/index.ts` | `installWorkbench(host)` 安装宿主；`loadWorkspacePage()`、`loadAssetLibraryDialog()`、`loadExtensionAssociationsDialog()` 按需加载页面与组件；导出 `WorkbenchHost`、`WorkbenchControl` 等契约类型 |
| `@coda/workbench/canvasShortcuts` | `src/canvasShortcuts.ts` | 画布快捷键的默认值、规范化与匹配；纯函数，不依赖宿主，供宿主设置页与设置规范化使用 |

内部文件只能经这些加载函数取用，`package.json` 的 `exports` 不开放深层路径。

## 宿主契约

`src/host.ts` 的 `WorkbenchHost` 列出工作台对宿主的全部依赖，字段与宿主原导出同名，实现就是宿主那一份：

- 文件与工程：`useWorkspaceFiles`、`workspace`（当前工程 Pinia store 的只读工程、加载状态、`updateManifest`、`renameProject`）、`prepareCloudProject`。
- 设置与环境：`settings`、`saveSettings`、`settingsStorage`、`generalSettings`、`modelChoices`、`effectiveCloudSite`、主题、`hostCapabilities`、平台与视口标记、`appMode`、菜单命令、匿名统计。
- 剪贴板与下载：`readClipboardFiles`、`readClipboardText`、`writeClipboardImage`、`writeClipboardText`、`saveFile`。
- 占用与控制：`acquireLease`、`releaseLease`、`registerWorkspaceControl`、`waitForControlValue`、MCP 开关、harness 选择。
- 进出工作台：`staysInBackground(to)`（切到 Coda 时是否留在后台）、`leaveWorkspace()`（失去占用时关闭）、`exitProject()`（菜单退出回到首页）。
- 宿主界面：`qrCode`、`userMenu`、`settings`、`agent`、`mentionThumbnail`、`codaWork`。

宿主实现在 `apps/desktop/web/src/lib/workbench.ts`：`loadWorkbench()` 动态导入本包、安装同一个宿主对象并返回公开入口；路由 `/workspace`、首页素材库与插件管理的“默认打开方式”都只经它加载。工作台内部用 `useHost()` 取用宿主，宿主必须先安装，否则直接报错。改动契约时两边一起改，宿主 `createWorkbenchHost()` 的类型检查会拦下不一致。

`vue`、`vue-router`、`element-plus`、`axios` 是对等依赖，与宿主共用同一实例（`axios` 默认实例上挂有宿主的会话拦截器）。画布、文档与节点运行所需的 `@vue-flow/*`、`dockview-vue`、`three`、`@tiptap/*`、pi SDK 等只由本包声明，节点与文件扩展的宿主全局（`codaNodeHost`、`codaTiptapHost`、`codaExtHost`）仍由本包在画布与文档面板中设置。

## 目录

| 路径 | 职责 |
| --- | --- |
| `src/workspace/` | 工作台页面：`index.vue`（顶栏、面板切换、页面控制登记、离开守卫）、`panels/canvas/`（画布、节点加载、素材库、任务日志）、`panels/document/`（文件树、编辑器与文件扩展）、`components/`（工作台菜单、浮动 Agent 外框） |
| `src/assetLibraryDialog.vue` | Work 首页的素材库弹窗 |
| `src/extensionAssociationsDialog.vue` | 插件管理中文件扩展的默认打开方式 |
| `src/audioTranscription.ts` | 节点与工作台工具共用的本机音频转写入口 |
| `src/tiptapHost.ts` | 节点与文件扩展需要时加载的 Tiptap 宿主全局 |

## 构建与检查

本包以源码形式由 `apps/desktop/web` 的 Vite 构建打包（元素与图标标签由宿主的自动导入解析）。在本目录执行 `bun run typecheck` 做独立类型检查；宿主侧执行 `bun run --cwd apps/desktop/web typecheck`、`build` 与 `build:web`。

## 现状与后续

- 当前仍随宿主一起构建，Work 首页与独立模块页留在宿主。
- 启用/关闭开关在「设置 → 独立模块」（`settings.workbench.enabled`，缺省开启）：关闭后宿主路由只放行 `/coda`，不加载本包页面，Coda 的工作台、文档与在 Work 中打开工程的工具及对外 MCP 的工作台工具同时停用；关闭前宿主经 `lib/modeRoute.ts` 的 `leaveWork()` 让工作台按离开守卫保存并释放占用（`staysInBackground` 在关闭时返回 false）。
- 在线下载、删除按后续阶段实现。
- 宿主设置里的画布快捷键、节点菜单与插件管理仍在宿主，只经公开入口取用本包。
