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
- 文本 AI：`ai.run(input, signal)` 提供高層生成與私有工具循環；`legacyNodeAi` 是只供已發布 UMD 過渡相容的不透明宿主物件。
- 设置与环境：`settings`、`saveSettings`、`settingsStorage`、`generalSettings`、`modelChoices`、`effectiveCloudSite`、主题、`hostCapabilities`、平台与视口标记、`appMode`、菜单命令、匿名统计。
- 剪贴板与下载：`readClipboardFiles`、`readClipboardText`、`writeClipboardImage`、`writeClipboardText`、`saveFile`。
- 占用与控制：`acquireLease`、`releaseLease`、`registerWorkspaceControl`、`waitForControlValue`、MCP 开关、harness 选择。
- 进出工作台：`staysInBackground(to)`（切到 Coda 时是否留在后台）、`leaveWorkspace()`（失去占用时关闭）、`exitProject()`（菜单退出回到首页）。
- 宿主界面：`qrCode`、`userMenu`、`settings`、`agent`、`mentionThumbnail`、`codaWork`。

宿主实现在 `apps/desktop/web/src/lib/workbench.ts`：`loadWorkbench()` 动态导入本包、安装同一个宿主对象并返回公开入口；路由 `/workspace`、首页素材库与插件管理的“默认打开方式”都只经它加载。工作台内部用 `useHost()` 取用宿主，宿主必须先安装，否则直接报错。改动契约时两边一起改，宿主 `createWorkbenchHost()` 的类型检查会拦下不一致。

`vue`、`vue-router`、`element-plus`、`axios` 是对等依赖，与宿主共用同一实例（`axios` 默认实例上挂有宿主的会话拦截器）。画布、文档与节点运行所需的 `@vue-flow/*`、`dockview-vue`、`three`、`@tiptap/*` 等由本包声明；pi 與 SSE 實作留在宿主 `apps/desktop/web/src/lib/workbenchAi.ts`，本包不依賴 pi。節點的 `NodeAiHost.run` 接入 `ai.run`，既有 `codaNodeHost.ai` 則使用 `legacyNodeAi`。其他节点与文件扩展的宿主全局（`codaTiptapHost`、`codaExtHost`）仍由本包在画布与文档面板中设置。此接口為 `workbenchHostVersion: 2`，TS 與 Rust 工作台驗签檢查同步。

## 目录

| 路径 | 职责 |
| --- | --- |
| `src/workspace/` | 工作台页面：`index.vue`（顶栏、面板切换、页面控制登记、离开守卫）、`panels/canvas/`（画布、节点加载、素材库、任务日志）、`panels/document/`（文件树、编辑器与文件扩展）、`components/`（工作台菜单、浮动 Agent 外框） |
| `src/assetLibraryDialog.vue` | Work 首页的素材库弹窗 |
| `src/extensionAssociationsDialog.vue` | 插件管理中文件扩展的默认打开方式 |
| `src/audioTranscription.ts` | 节点与工作台工具共用的本机音频转写入口 |
| `src/tiptapHost.ts` | 节点与文件扩展需要时加载的 Tiptap 宿主全局 |

## 构建与检查

有两种取用方式，由宿主构建决定（`apps/desktop/web/vite.config.ts`）：

- **打包**：线上 Web（`build:web`）、独立 Server（`build:server`）、开发模式与 shell 的 dev 模式直接以源码打包本包，宿主 `lib/workbenchSource.ts` 动态导入 `@coda/workbench`。
- **按需下载**：桌面客户端构建（shell 构建脚本设置 `CODA_WEB_WORKBENCH=installed`）不打包本包，`lib/workbenchSource.ts` 换成 `lib/workbenchInstalled.ts`，从本机 `/api/workbench/files` 加载已下载的 `workbench.js` 与 `workbench.css`。

`bun run build` 把本包打成一个 IIFE 脚本（全局名 `codaWorkbench`）和一份样式，输出到 `build/workbench/`。`vite.config.ts` 的 `sharedModules`（`vue`、`vue-router`、`element-plus`、`axios`、`@coda/i18n/vue`、`@coda/model-icons` 等）不打进包，运行时从宿主设置的 `window.codaWorkbenchHost` 取用，名单改动时两边同改。宿主注入接口（`WorkbenchHost`）有不兼容变化时，把 `@coda/contracts/desktop` 的 `workbenchHostVersion` 加一，旧包不会被新客户端加载。

在本目录执行 `bun run typecheck` 做独立类型检查；宿主侧执行 `bun run --cwd apps/desktop/web typecheck`、`build`、`build:web`，以及 `CODA_WEB_WORKBENCH=installed bun run --cwd apps/desktop/web build` 确认桌面产物不含工作台。

## 签名包、下载与删除

- **发布**：`apps/desktop/shell/scripts/publishRelease.ts` 调用 `packWorkbench.ts` 构建本包，用桌面更新的同一把 Ed25519 私钥签名，生成 `workbench-<版本>.js`、`.css` 与 `.sig.json`。签名 payload 是 `workbenchReleasePayload`（`kind: "workbench"`、版本、宿主接口版本、两个文件的 SHA-256 与大小），带 `kind` 字段，不能与平台更新签名互相冒用。三个文件先于平台清单上传到主源 `dl.codabot.app/desktop`；同一版本线上已有签名时不再重传。GitHub 备源不含工作台。
- **下载**（`apps/desktop/server/src/utils/workbench`）：用构建时写入的更新公钥验签，核对版本与 Coda 一致、宿主接口版本一致，按签名里的大小与哈希下载两个文件（不跟随重定向），写入 `<数据目录>/workbench/<版本>-<uuid>/` 后才切换 `current.json`；失败时原有安装不受影响。每次进程启动首次读取时重新验签并核对文件哈希，被改动的安装视为未安装。
- **自动下载**：已安装但版本不一致时（应用升级后）在后台更新；没装过时，只有用过 Work（有最近工程或首次选了 Work）且没删除过、开关开着才自动下载，新装用户需在「设置 → 独立模块」手动下载。
- **删除**：先按离开守卫离开 Work，再删除安装目录并留下 `removed` 标记，之后不再自动下载；工程、会话与设置保留。工作台未下载或已删除时与关闭相同：只剩 Coda，Coda 与对外 MCP 的工作台工具停用（服务端 `isWorkbenchAvailable()`、前端 `workbenchAvailable`）。

## 现状与后续

- Work 首页与独立模块页留在宿主，随工作台可用与否显示。
- 启用/关闭开关在「设置 → 独立模块」（`settings.workbench.enabled`，缺省开启）：关闭后宿主路由只放行 `/coda`，不加载本包页面，Coda 的工作台、文档与在 Work 中打开工程的工具及对外 MCP 的工作台工具同时停用；关闭前宿主经 `lib/modeRoute.ts` 的 `leaveWork()` 让工作台按离开守卫保存并释放占用（`staysInBackground` 在关闭时返回 false）。
- 宿主设置里的画布快捷键、节点菜单与插件管理仍在宿主，只经公开入口取用本包。
