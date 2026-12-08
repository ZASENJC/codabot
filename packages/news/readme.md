# `@coda/news`

Coda News 前端独立模块包，为桌面端 Coda Bot 提供 `/news` 全页三栏刊物工作台与全局右侧伴随抽屉（`newsDrawer`）双形态界面，只通过 `.` 暴露公开入口。

## 规范依据

- 产品边界、混合聚合架构与交互设计见 [docs/newsDesign.md](../../docs/newsDesign.md) 与 [docs/productFamily.md](../../docs/productFamily.md)。
- 视觉语义 Token 与交互规则见 [docs/designSystem.md](../../docs/designSystem.md)。

## 职责边界

- **仅依赖宿主注入**：不直接导入 `apps/*` 或同级模块包（`@coda/workbench`、`@coda/harness`、`@coda/science`），不直接导入 `@coda/tokens/tokens.css`，共享设置、可用模型列表、外部链接打开、跨模块草稿预填与基础 UI 原语统一经 [`installNews`](src/host.ts) 注入的 `NewsHost`（`newsHostVersion = 1`）取用。
- **双形态共享状态**：`src/store.ts` 维护全页与抽屉共用的响应式单例状态（早晚报期次、实时快讯、稍后看与收藏、正文缓存、三口吻 AI 锐评流缓存与引用计数的 `agentPulse` 实时连接）。
- **外部内容安全**：所有 `<component :is="messageMarkdown">` 一律传入 `:remoteImages="false"` 禁止远程图片自动下载，跨模块转接（`askCoda`、`sendToHarness`）只经不可信引用边界模板预填草稿。
- **内部结构**：
  - `src/page/newsPage.vue`：`/news` 三栏刊物台（左侧频道/自选订阅开关、中栏早晚报/快讯与 Agent 脉搏条、右栏正文阅读器与 AI 伴读）。
  - `src/drawer/newsDrawer.vue`：宿主级全局右侧伴随抽屉内容（44px 视图切换顶栏、脉搏条、列表与详情栈切换、停靠回调）。
  - `src/components/`：`editionView.vue`、`feedCard.vue`、`articleReader.vue`、`commentaryBox.vue`、`agentPulseBar.vue`、`handoffMenu.vue`、`sourceManagerDialog.vue`。
  - `src/api.ts`：面向本机 `/api/news/*` 路由的 REST 与 NDJSON 流式请求封装（含 `x-coda-desktop` / `x-coda-workspace` 头与 `local:<hex>` 路径段编码）。
- **构建产物**：`vite build` 输出 IIFE 包至 `../../build/news/news.{js,css}`，全局名 `codaNews`，外部依赖映射到 `codaNewsHost.*`。

## 常用命令

```bash
bun run --cwd packages/news typecheck
bun run --cwd packages/news build
```
