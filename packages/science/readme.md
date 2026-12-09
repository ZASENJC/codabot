# `@coda/science`

Coda for Science 前端独立模块包，供桌面端在内置打包、按需下载模块与独立桌面 App 构建下共同加载使用，只通过 `.` 暴露公开入口。

## 规范依据

- 产品边界、核心工作流与后端契约见 [docs/scienceDesign.md](../../docs/scienceDesign.md) 与 [docs/productFamily.md](../../docs/productFamily.md)。
- 视觉语义 Token 与交互规则见 [docs/designSystem.md](../../docs/designSystem.md)。

## 职责边界

- **仅依赖宿主注入**：不直接导入 `apps/*`、`packages/workbench/*` 或 `packages/harness/*`，共享设置、可用模型列表、目录/PDF 选择、工程租约与基础组件统一通过 [`installScience`](src/host.ts) 注入的 `ScienceHost` 契约取用。
- **页面结构**：
  - `src/entry/`：强制论文工作区入口页（最近工作区卡片、新建/打开、Zotero 只读状态与分类浏览器、公开信源订阅收件箱）。
  - `src/workspace/`：三栏克制学术工作台（左栏桌面态无底色透明、直接承接页面基底；中栏与右栏共用一张 `16px` `bgSurface` 圆角底板 `.workspacePlate`，右栏在底板内留 `6px` 边距并自带 `12px` 圆角分割底板与轻微明度区分；左右侧边栏缩放展开按钮 `IconLayoutSidebar` / `IconLayoutSidebarRight` 始终固定在工作区最左侧与最右侧，不随侧栏收放、中右互换或右栏放大位移，左栏顶栏为最左侧按钮预留位置后紧接「返回论文工作区入口」按钮与工作区标题；桌面端支持中栏对话与右栏功能区在共用底板内一键互换位置并持久化布局偏好，支持右栏一键放大专注写作并在共用底板右侧滑出保活的 Coda 对话/圆桌抽屉），包含左栏文献与知识脉络（`literature/`、`knowledge/`、`figures/ & manuscript/`、三合一导入文献、课题文献雷达、保留原生格式或转 `.md` 的多格式文稿导入与独占创建多种可编辑格式、固定参考持久化）、中栏强对话与 2–4 席位异构多模型圆桌（全宽 44px 顶栏对齐 Harness 左右贴边布局：左侧依次为会话下拉、重命名研讨标题、新建研讨及位于其右侧的归档/取消归档、已归档删除与已归档列表入口，右侧依次为固定参考计数与在 Harness 中打开；支持经 `ScienceHost` v5 `toast.archive()` 倒计时撤销与已归档弹窗查阅、恢复及二次确认永久删除；单模型研讨输入栏直接复用宿主注入的 `modelPopover` 按账号模型分组显示、支持智能搜索/倍率与侧边详情卡并随窄宽自动收起为图标胶囊，圆桌席位与 OCR/文献导入各处模型下拉共用 `workspace/modelSelect.vue` 按宿主同规则分组并展示图标与倍率，站点同一模型在多个分组各列一条（名称相同）时，下拉选项、选中文字、圆桌席位卡与 `@席位` 候选统一经 `format.ts` 的 `createModelLabeler()` 在名称后附所在分组；单模型研讨中调用 `generateImage` 或运行 `runScienceFigure` 绘图时复用宿主注入的可选 `imageGenCard` 展示色散点阵波纹占位动效；会话中图片经 `messageMarkdown` 直接打开共用图片编辑器；输入框正上方情境化五态矢量加载/思考状态条 `centerStage/scienceChatProgress.vue`（多轮圆桌自动展示当前轮次、顺序接力/修订观点/交叉互评/主持综合实时文案）、右侧复用宿主 `thinkingSlider` 横向思考强度滑块及最高档像素虹彩动效、底部可折叠对齐式圆桌席位与流程配置表（支持并行盲答 / 顺序接力切换、1–5 轮多轮迭代与「达成共识即停」开关、交叉互评与主持综合独立开关——关闭主持综合时隐藏主持席位且不强制选主持模型、可选 ≤2000 字自定义流程规则折叠输入）、可删除/隐藏（持久化至 `settings.science.hiddenBuiltInRoundtablePresets` 并支持一键「恢复默认」）的内置圆桌预设与持久化在 `settings.science.roundtablePresets` 的自定义保存/覆盖/删除圆桌预设（完整保存席位与全部流程配置并自动兼容迁移旧预设与旧 `localStorage` 缓存）、多引用叠加托盘与回复绑定溯源条、多轮演进轮次切换条与弹窗跨轮回看（流式运行中自动跟随活跃轮次，手动点击历史轮次后停留对比，标注共识收敛/达上限与流程特征）、并发盲答/顺序接力与修订迭代、匿名互评表决、主持结构化收束（跳过主持综合时展示极简收尾并支持汇总各席发言沉淀知识卡）与手动「转为文稿修改建议」、流中 `@席位名` 定向插话与收束后追问、沉淀知识卡）、右栏上下文检视抽屉（页锚点对照阅读与分页 OCR、基于 TipTap 3 的所见即所得富文本/Markdown 源码双模文稿与知识卡编辑器 `rightInspector/editor/`——含 H1–H4 大纲导航、KaTeX 行内/块级公式、`[@citeKey]` Pandoc 引文芯片与悬停按序列防竞态回看原文页、切换文稿自动重建编辑器清空撤销栈、非 Markdown 文本与含不可序列化 Markdown 节点自动源码直编并完整支持源码模式建议定位与逐条/批量接受、AI 内联 diff 建议唯一消歧与原子节点边界保护、带 `expectedRevision` CAS 与写回锁定的写入/导出 Word 原生修订与批注、无损可直编 `.docx`/`.docm`/`.odt`/`.rtf`/`.html` 原位直编、含不可无损原生元素的文稿与旧版 `.doc` 只读并加载建议直接导出修订版及一键转为 `.md`/`.docx`、以及 `.docx`/修订版 `.docx`/`.doc`/`.rtf`/`.tex`/`.html`/`.md`/`.txt` 导出、科研图表版本时间轴/SHA-256 数据校验/环境指纹与只读脚本 diff（支持点击渲染图或「编辑图片」复用宿主注入的可选 `imageEditor` 打开沉浸式图片编辑器）、可自由编排的「OCR 审校」工作流视图，以及复用宿主 `memoryPanel` 展示本论文工作区垂直隔离记忆小卡片的「记忆」标签页），以及与 Harness 对齐的选区原位内联引用回复气泡（`workspace/selectionQuoteMenu.vue` 选中文献/知识卡/文稿/对话回复后直接浮现带竖条摘录、右上学术快捷操作图标与底部内联回复输入+添加按钮的气泡，支持连续多选叠加一一对应回复；`editor/editorSelectionMenu.vue` 在文稿编辑器划词工具条点击「引用回复」后切入同款内联气泡）。
  - `src/quote.ts`：划词引用的出处描述、多引用去重/编号拼装、每条引用独立评论 1 对 1 绑定、用户气泡结构化绑定剥离与跨栏溯源徽标（评论随 `quotes[].comment` 持久化至工作区会话文件）。
  - `src/api.ts`：面向 Rust 宿主 `/api/science/*` 路由的类型定义、流式读取（SSE / NDJSON）与统一解包封装。
  - `src/presets.ts`：公开信源选项、思考强度档位映射、内置圆桌预设（社科思辨组 / 方法论挑刺组 / 定量实证组）及其隐藏/恢复持久化读写（`settings.science.hiddenBuiltInRoundtablePresets`）、持久化至 `settings.science.roundtablePresets` 的自定义圆桌预设读写（含发言方式、互评/主持综合开关、1–5 轮迭代与共识提前收敛、自定义流程规则持久化及旧预设兼容、自动合并迁移旧 `localStorage` 缓存）与上次选中预设记忆（`settings.science.lastRoundtablePresetId`），以及只读脚本 diff 的行级比对 `computeLineDiff()`。
- **构建产物**：`vite build` 输出 IIFE 包至 `../../build/science/science.{js,css}`，全局名 `codaScience`，外部依赖映射到 `codaScienceHost.*`。

## 常用命令

```bash
bun run --cwd packages/science typecheck
bun run --cwd packages/science build
```
