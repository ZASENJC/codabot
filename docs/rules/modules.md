# 工作台、Harness 与 Science 模块包

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。

详见 [`docs/moduleBoundaries.md`](../moduleBoundaries.md)。

## 模块装配

- **包与职责**：Work 前端（`/work` 首页、`/workbench` 画布工作台与文件面板、`/workspace` 协作空间）在 `packages/workbench`（`@coda/workbench`）；Harness 前端（独立编程 Agent 页）在 `packages/harness`（`@coda/harness`）；Science 前端（论文工作区入口、三栏文献/圆桌/对照图表工作区）在 `packages/science`（`@coda/science`）；News 前端（`/news` 单栏全屏刊物台与全局伴随抽屉）在 `packages/news`（`@coda/news`）。
  宿主 `apps/desktop/web` 只保留 Coda 与多方共用组件。各模块的后端能力（`/api/agent/*`、插件、工作区文件、`/api/workspace/*`、`/api/science/*`、`/api/news/*` 等）常驻客户端 Rust 宿主（`crates/codaRuntime`），不随前端包下载或删除。
- **加载与隔离**：宿主只经 `apps/desktop/web/src/lib/workbench.ts` 的 `loadWorkbench()`、`lib/harness.ts` 的 `loadHarness()`、`lib/science.ts` 的 `loadScience()` 与 `lib/news.ts` 的 `loadNews()` 加载各自公开入口，不导入内部文件。
  模块包互不导入、不导入 `apps/*`，共享能力只经加载前注入的 `WorkbenchHost` / `HarnessHost` / `ScienceHost` / `NewsHost` 取用（安装版全局桥 `moduleBundleInstalled.ts` 挂载按需模块包宿主），契约变化两边同改。
  Coda 不依赖模块包内部实现，只经页面控制接口调用。
- **打包与下载**：桌面 Coda Bot 正式构建不打包三个按需模块包（`CODA_WEB_WORKBENCH=installed`、`CODA_WEB_HARNESS=installed`、`CODA_WEB_SCIENCE=installed`），按需从主更新源下载与 Coda 同版本的签名包（同一把更新密钥，`kind` 分别为 `"workbench"`、`"harness"`、`"science"`；`news` 在 N1 作为桌面内置模块打包，N2 补齐签名包下载），不得为下载另建信任根或放宽验签。
  开发模式直接打包；独立桌面 App 按 `CODA_APP_PRODUCT` 内嵌对应模块前端并停用其他模块。线上 Web（`--mode web`）**绝不打包也不提供 Work / Harness / Science / News 四个模块包**，只保留 Coda Cloud 与跨端接力入口。

## 模块退出

- **关闭与删除**：三模块均可在「设置 → 模块」下载、删除与关闭（`settings.workbench.enabled`、`settings.harness.enabled`、`settings.science.enabled`，缺省开启），其他 Coda 与 Work 能力不受影响。
  - Work：后端 `isWorkbenchInstalled()` / `workbenchInstalled` 与前端 `workbenchAvailable` 语义沿用；开关只管 Work 界面，关闭前先按工作台离开守卫保存并释放占用；关闭后已下载的工作台仍供 Coda 后台操作，未下载或删除后不提供。
  - Harness：关闭或删除前先离开 `/harness`（页面留在后台时经 `registerHarnessLeaveGuard` 确认暂停进行中的对话后卸下），只隐藏入口并保留工程与会话。
  - Science：关闭或删除前先经 `registerScienceLeaveGuard` 保存状态并释放工程租约后离开 `/science`；关闭界面后已安装的 `"science"` 折叠工具组仍保留后台数据能力，删除后完全停用。
