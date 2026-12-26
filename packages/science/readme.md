# `@coda/science`

`src/api.ts` 和 [原生 iOS](../../apps/ios/readme.md) 使用同一套[工程、文献与圆桌接口](../contracts/readme.md)。工程、模型和知识库执行在电脑上。

Coda for Science 前端独立模块包，供桌面端在内置打包、按需下载模块与独立桌面 App 构建下共同加载使用，只通过 `.` 暴露公开入口（`installScience(host)`、`loadSciencePage()`、`scienceHostVersion` 与契约类型）。

## 规范依据

- 产品边界、页面结构、核心工作流与后端契约见 [docs/scienceDesign.md](../../docs/scienceDesign.md)（§3 界面与宿主契约）与 [docs/productFamily.md](../../docs/productFamily.md)。
- 视觉语义 Token 与交互规则见 [docs/designSystem.md](../../docs/designSystem.md)。

## 职责边界

- **仅依赖宿主注入**：不直接导入 `apps/*`、`packages/workbench/*` 或 `packages/harness/*`。共享设置、可用模型列表、目录/PDF 选择、工程租约与基础组件统一通过 [`installScience`](src/host.ts) 注入的 `ScienceHost` 契约（v5）取用，其中包括 `modelPopover`、`thinkingSlider`、`messageMarkdown`、`memoryPanel`、`toast.archive()`，以及可选的 `imageGenCard`、`imageEditor` 与 `trajectoryGraph`。
- **目录结构**：
  - `src/entry/`：论文工作区入口页（最近工作区卡片、新建/打开、Zotero 只读状态与分类浏览、公开信源订阅收件箱）。
  - `src/workspace/`：三栏工作台。`scienceWorkspace.vue` 负责布局（中栏与右栏共用底板、两栏可互换并持久化、右栏一键放大并滑出保活的 Coda 对话/圆桌抽屉）；`leftRail/` 为文献、知识卡、图表与文稿分组树、工作区「其他文件」只读浏览（`otherFilesGroup.vue`）及导入、课题文献雷达；`centerStage/` 为单模型研讨与 2–4 席位异构圆桌（会话下拉与归档、输入框、五态进度条 `scienceChatProgress.vue`、单模型按回合内块 ID 更新工具状态与步骤列表，宿主未提供 `trajectoryGraph` 时回退到折叠列表。步骤数据见 `scienceTrajectory.ts`［正文、内联授权卡与活跃生图占位卡原位独立呈现，圆桌模式保持席位结构舞台］、席位与流程配置 `seatConfigBar.vue`、多轮轮次切换、`@席位` 插话与收束后追问，已归档会话在追问保存成功后恢复）；`rightInspector/` 为通过 `@coda/doc-editors` 按需加载原生 PDF 阅读器、文献对照与分页 OCR、TipTap 3 文稿与知识卡编辑器（`editor/`：大纲、KaTeX、`[@citeKey]` 引文芯片、内联修改建议与 Word 修订写入/导出）、科研图表版本时间轴、OCR 审校工作流视图与「记忆」标签页；`modelSelect.vue` 为圆桌席位与 OCR/导入处共用的模型下拉；`selectionQuoteMenu.vue` 为跨栏划词内联引用回复气泡。
  - `src/format.ts`：模型显示名。站点同一模型在多个分组各列一条时，`createModelLabeler()` 在名称后附所在分组；历史会话里旧的 `<模型>@<uuid>` 分组模型 ID 按 `isPrimary` / `upstreamModelId` 解析回当前主分组条目显示，找不到的按模型 ID 显示（自定义供应商去掉前缀）。
  - `src/quote.ts`：划词引用的出处描述、多引用去重编号、每条引用独立评论绑定与跨栏溯源徽标（评论随 `quotes[].comment` 持久化至工作区会话文件）。
  - `src/api.ts`：面向 Rust 宿主 `/api/science/*` 路由的类型定义、流式读取（SSE / NDJSON）与统一解包封装。
  - `src/presets.ts`：公开信源选项、思考强度档位映射、内置圆桌预设及其隐藏/恢复（`settings.science.hiddenBuiltInRoundtablePresets`）、自定义圆桌预设（`settings.science.roundtablePresets`，完整保存席位与流程配置，兼容迁移旧预设与旧 `localStorage` 缓存）、上次选中预设（`settings.science.lastRoundtablePresetId`），以及只读脚本 diff 的 `computeLineDiff()`。
- **构建产物**：`vite build` 输出 IIFE 包至 `../../build/science/science.{js,css}`，全局名 `codaScience`，外部依赖映射到 `codaScienceHost.*`。

## 常用命令

```bash
bun run --cwd packages/science typecheck
bun run --cwd packages/science build
```
