# `@coda/news`

`src/api.ts` 和 [原生 iOS](../../apps/ios/readme.md) 消费同一套[资讯接口与阅读状态契约](../contracts/readme.md)。iOS 连接电脑执行，不加载本前端包。

Coda News 前端独立模块包，为桌面端 Coda Bot 提供 `/news` 单栏全屏刊物工作台（左侧频道栏默认收起）与全局伴随抽屉（`newsDrawer`）双形态界面，只通过 `.` 暴露公开入口。

## 规范依据

- 产品边界、混合聚合架构与交互设计见 [docs/newsDesign.md](../../docs/newsDesign.md) 与 [docs/productFamily.md](../../docs/productFamily.md)。
- 视觉语义 Token 与交互规则见 [docs/designSystem.md](../../docs/designSystem.md)。

## 职责边界

- **仅依赖宿主注入**：不直接导入 `apps/*` 或同级模块包（`@coda/workbench`、`@coda/harness`、`@coda/science`），不直接导入 `@coda/tokens/tokens.css`，共享设置、可用模型列表、外部链接打开、跨模块草稿预填与基础 UI 原语统一经 [`installNews`](src/host.ts) 注入的 `NewsHost`（`newsHostVersion = 1`）取用。
- **双形态共享状态**：`src/store.ts` 维护全页与抽屉共用的响应式单例状态（早晚报期次、实时快讯、稍后看与收藏、正文缓存、三口吻 AI 锐评流缓存、引用计数的 `agentPulse` 实时连接（初始 `fetchPulse` 不覆盖已到达的流式快照）与 `MemoryStore` 沉淀反馈）；首次加载后每 10 分钟检查一次，距上次同步超过 30 分钟即后台静默同步云端（只刷新期次与未读数）。
- **自定义信源管理**：`newsPage.vue` 左栏「我的订阅源」与「管理信源 / 导入 OPML」入口接入 `sourceManagerDialog.vue`，支持自定义 RSS / Atom / JSON Feed 的新增、启停、刷新、删除与 OPML 导入/导出。
- **外部内容安全与脉搏联动**：所有 `<component :is="messageMarkdown">` 一律传入 `:remoteImages="false" :localFiles="false"`（宿主同步关闭 `previewers` 禁用 HTML 等代码块预览器），禁止远程图片自动下载、本地/工作区/UNC 文件解析与 `iframe srcdoc` 预览执行，跨模块转接（`askCoda`、`sendToHarness`）只经不可信引用边界模板预填草稿（永不自动发送）；`articleReader.vue` 在 `document` 捕获阶段处理 `Escape` 先收起划词浮窗而不误关外层抽屉；`agentPulseBar.vue` 按 `waitingApproval > running > settled` 排序、对 `settled` 条目执行 12–15 秒渐隐退场、在 `/harness` 隐藏当前工程自身的 `running` 态并传完整 `NewsPulseItem` 供宿主路由到对应会话或远程终端。
- **内部结构**：
  - `src/page/newsPage.vue`：`/news` 单栏全屏刊物台（左侧频道/自选订阅栏默认收起可展开；主工作区全屏单栏展示早晚报/快讯与 Agent 脉搏条，点击资讯切入全屏单栏正文阅读与 AI 伴读，返回保留列表滚动位置）。
  - `src/drawer/newsDrawer.vue`：宿主级全局伴随抽屉内容（单行视图工具条、脉搏条、悬浮卡片列表、从选中卡片原位展开和收回详情、阅读器通过 `src/components/asciiReveal.ts` 按首屏字位逐行解码、停靠回调）。
  - `src/components/`：`editionView.vue`、`feedCard.vue`、`articleReader.vue`、`commentaryBox.vue`、`agentPulseBar.vue`、`handoffMenu.vue`、`sourceManagerDialog.vue`。
  - `src/api.ts`：面向本机 `/api/news/*` 路由的 REST 与 NDJSON 流式请求封装（含 `x-coda-desktop` / `x-coda-workspace` 头与 `local:<hex>` 路径段编码）。
- **构建产物**：`vite build` 输出 IIFE 包至 `../../build/news/news.{js,css}`，全局名 `codaNews`，外部依赖映射到 `codaNewsHost.*`。

## 常用命令

```bash
bun run --cwd packages/news typecheck
bun run --cwd packages/news build
```
