# `@coda/doc-editors`（`packages/docEditors`）

Coda 通用原生文档引擎的共享前端包（详见 [`docs/codaDocsDesign.md`](../../docs/codaDocsDesign.md) §5 与 [`docs/codaDocsCoreDesign.md`](../../docs/codaDocsCoreDesign.md) §7）。

## 公开子入口

| 子入口 | 职责 | 承载方 |
| --- | --- | --- |
| `@coda/doc-editors` | 公开类型（含 `DocSource::sciencePaper`、`DocOpenOptions` 与 PDF 文本层/大纲/批注/搜索类型）、`DocTransport`（唯一实现 `createHttpDocTransport`，支持 `password` 与低清图块 `preview=1`，查看器在打开和关闭会话时配对传入 `preview: true`）、全局 `Symbol.for` `DocHost` 注入与按需动态 `import()` 加载函数 | 桌面宿主自带（线上 Web `--mode web` 严格不打包） |
| `@coda/doc-editors/core` | Pointer Events 视口手势与虚拟页窗口（`viewportGesture.ts`）、IME 组合态键盘守卫（`imeGuard.ts`）、按字节预算 LRU 淘汰的 `ImageBitmap` 缓存（`tileCache.ts`）、通用响应式文档外壳（`docShell.vue`）与 D0c 文档属性面板（`docPropsPanel.vue`） | 同上 |
| `@coda/doc-editors/viewer` | 统一只读查看器 `docViewer.vue`、原生 PDF 查看器（`viewer/pdf/{pdfViewer,pdfPageCanvas,pdfSidebar}.vue`：0.5× 低清首绘、512×512 Tile 渐进、透明多列文本层与 Science `data-quote-*`/`data-paper-page` 标注、链接/批注/只读表单叠层、全文正则搜索与大纲/缩略图侧栏）、轻量只读 Word 查看器（`viewer/word/wordViewer.vue`：不加载 TipTap，支持流式/纸张视图、大纲与批注、分块加载与安全图片水合）、轻量只读 Excel/CSV 查看器（`viewer/excel/excelViewer.vue`：HiDPI 2D Canvas 网格、EXVP 二进制帧与多 Sheet 切换）与轻量只读 PPT 查看器及共享全屏放映器（`viewer/ppt/{pptViewer,pptSlideshow}.vue`：Rust 页图缩略图与舞台、全文/备注检索、全屏键盘翻页、激光笔指示点与旧版 `.ppt`/`.odp` 升级导出）；供 Bot 对话抽屉、协作空间附件弹窗、Science 文献阅读器与 `ext-pdf`/`ext-ppt` 共用 | 桌面宿主按需懒加载 |
| `@coda/doc-editors/word` | 原生 Word 编辑器（`word/{wordEditor,wordToolbar,wordReviewRail}.vue`、`docIrBridge.ts`、`extensions/index.ts`）：经 `DocHost.loadTiptap()` 动态构建 TipTap 3 节点/标记（`preservedOpaque`、`wordAnchor`、`contentControl`、`wordPageBreak`、`wordImage`、`trackChange`、`commentAnchor` 与增强表格），关闭 TipTap 内置历史改走 Rust 权威撤销重做，支持修订追踪/接受拒绝、嵌套批注、导出 `.docx`/`.pdf` 与 2 秒防抖自动保存；供 `ext-word` 与 Science 使用 | 桌面端按需懒加载（TipTap 由 Work / Science 模块供应） |
| `@coda/doc-editors/excel` | 编辑与只读网格随主题重绘，深色字色适配仅影响显示。原生 Excel / CSV 编辑器（`excel/{excelEditor.vue,gridCanvas.ts,wireDecoder.ts}`）：HiDPI 2D Canvas 四象限冻结窗格渲染、唯一悬浮输入框与 `createImeGuard()` 组合输入保护、名称框与公式栏、填充柄与 TSV+HTML 剪贴板、Rust 会话撤销重做、Sheet 标签栏与状态栏统计、`.csv` 表格/纯文本切换、未重算/可能过期/循环引用角标、导出 `.xlsx`/`.csv`/`.pdf` 及实时重算同步；供 `ext-excel` 使用 | Work 模块包（经 `moduleBundleInstalled.ts` 全局桥共享宿主基础包） |
| `@coda/doc-editors/pdf` | 原生 PDF 编辑器（`pdf/{pdfEditor,pdfAnnotOverlay,pdfPageOrganizer,pdfWatermarkDialog}.vue`）：复用 `pdfPageCanvas` 分片渲染，叠加 10 类标准批注与交互式 AcroForm 填表/拍平、拖拽缩略图重排/旋转/删除（默认整份重写 vs 快速增量警告）/跨文件提取拆分合并、文字与图片水印（固定非脱敏警示）、书签与元数据编辑、数字签名/DocMDP 与加密确认横幅及增量保存；供 `ext-pdf` 使用 | Work 模块包（经 `moduleBundleInstalled.ts` 全局桥共享宿主基础包，不重复打包） |
| `@coda/doc-editors/ppt` | 原生 PPT 编辑器（`ppt/{pptEditor,slideCanvas,slideElementView}.vue`、`presetCatalog.ts`）：左侧 Rust 缩略图拖拽重排与版式新建/复制/删页、中央等比交互式矢量画布（187 种 ECMA-376 预设形状、单/多选与框选、8 向缩放与旋转手柄、智能吸附对齐线、IME 安全就地文本与表格单元格编辑、SmartArt/原生保留对象保护徽标与删前显式确认）、右侧属性与主题色板/图片裁剪/预设调整值面板、底部 IME 安全备注栏、共享全屏激光笔放映、导出 `.pdf`/`.pptx`、2 秒防抖自动保存与实时事件同步；供 `ext-ppt` 使用 | Work 模块包（经 `moduleBundleInstalled.ts` 全局桥共享宿主基础包，不重复打包） |

`docViewer` 向宿主转发 `pageChange` 与表格 `cellChange(cell, sheetName)`，后者在切换或加载详情时先发空值。Word 与表格在首批数据到达后发出 `ready`，通过 `locateBlock` / `locateCell` 支持跨文件返回。Word 审阅栏支持按 Coda 署名筛选。Bot 引用交互见[总纲 §5.1](../../docs/codaDocsDesign.md#51-在-bot-预览中提问)。

## 依赖与边界约束

- **对等依赖**：`vue`、`@coda/i18n`、`@coda/tokens`、`@tabler/icons-vue`；TipTap 仅经 `DocHost.loadTiptap()` 取得，不依赖 `@coda/workbench` 的全局 `codaTiptapHost`。
- **禁止反向导入**：严禁导入 `apps/*` 以及 `@coda/workbench`、`@coda/science`、`@coda/harness` 内部源码。
- **线上 Web 隔离**：`apps/desktop/web/vite.config.ts` 在 `--mode web` 构建下将 `@/lib/docEditorsSource` 替换为 `docEditorsUnavailable.ts`，绝不把本包打入线上 Web 产物。
- **输入法与视觉规范**：组合输入期间方向键、Tab、回车与 Esc 不触发跳格或提交；样式全部使用 `@coda/tokens` 提供的 `--ui*` 语义变量。

## 常用命令

```sh
bun run --cwd packages/docEditors typecheck
```
