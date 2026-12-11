# Coda 原生 PPT 引擎与 Work 画布文档打通（D4：`codaDocs::ppt` + `fileNode`）设计

> 状态（2026-12-11）：立项设计定稿，尚未开始实施（D4 规划中，前置依赖 [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) D0）。本文档定义纯 Rust PresentationML/DrawingML 四级继承引擎、SlideIR 壳层增量编辑、纯 Rust 幻灯片光栅化与模板化 `.pptx` 生成、五端前端 PPT 编辑器，以及 Coda for Work 画布 `fileNode` 与四类文档拖放闭环。
> 权威边界：全局架构、自研与许可红线服从 [`docs/codaDocsDesign.md`](./codaDocsDesign.md)；通用底座（ZIP 直通写回、OOXML 壳层补丁、Theme 配色、字体与 2D 渲染）服从 [`docs/codaDocsCoreDesign.md`](./codaDocsCoreDesign.md)；Work 画布节点规范服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 4–6 章与 [`packages/nodeScaffold/readme.md`](../packages/nodeScaffold/readme.md)。

---

## 1. D4 目标范围与核心决策

PPT（PresentationML + DrawingML）规范极度庞大，商业幻灯片中往往夹杂复杂 SmartArt、3D 变换、嵌套图表与时间轴动画。D4 采取 **「四级继承保版式 + 壳层保留零丢件 + 高频元素直编 + AI 模板化生成」** 的务实高性能路线，并顺带完成 **Work 画布对 Word/Excel/PDF/PPT 四类文档的完整节点化打通**。

### 1.1 支持格式分层矩阵

| 层级 | 格式 | D4 支持能力 |
| --- | --- | --- |
| **一级原生预览与编辑** | `.pptx`、`.pptm`、`.ppsx`、`.ppsm` | 四级母版/版式/主题样式继承、SlideIR 预览与缩略图光栅化、文本框/图片/基础形状/表格/演讲者备注/页序编辑、**节点级壳层增量写回**（未改动的复杂动画、切换、SmartArt、原生图表原样保留不丢失）、纯 Rust 模板化生成新 `.pptx`、导出 PDF（联动 D3） |
| **二级只读兼容 + 一键升级** | 旧版二进制 `.ppt`、`.pps`、`.pot` 及 `.odp` | 通过 `codaDocs::container::cfbf` + `extract` 提取逐页标题/正文/备注大纲只读预览，支持一键生成 `.pptx` 副本进入编辑 |

### 1.2 D4 关键决策（`CDT-D1` ～ `CDT-D8`）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `CDT-D1` | 四级级联样式继承引擎 | 严格实现 ECMA-376 `Slide → SlideLayout → SlideMaster → Theme` 四级继承（含占位符 `p:ph` 类型/索引定位继承、文本框 `lstStyle` 九级列表缩进与字号继承、主题配色 `a:clrScheme` + 色彩变换 `tint/shade/lumMod/lumOff`、背景层级继承），从根上解决常见开源 PPT 解析器“字号错乱、位置飘飞、黑底黑字”的顽疾 |
| `CDT-D2` | 节点级壳层写回 + 原生复杂对象零丢失 | `slideN.xml` 中每个顶层形状/组/表格以 `p:cNvPr/@id` 绑定原 XML 字节区间；编辑时仅修补脏对象，**未触碰的动画时间轴（`p:timing`）、页间切换（`p:transition`）、SmartArt（`dgm:*`）、图表（`c:chart`）与音频视频保留原始 XML 与 `.rels` 关系，零丢失** |
| `CDT-D3` | 复杂原生对象诚实占位 | 对暂不支持交互编辑的复杂对象（3D SmartArt、复杂图表、OLE 嵌入、自定义自由曲线特效），优先渲染包内自带的回退图像（若有）或在精确边界框内展示「原生对象（已保留，保存时不丢失）」占位框并禁止误删（除非显式确认） |
| `CDT-D4` | 双模渲染：纯 Rust 光栅缩略图/放映 + 前端矢量编辑层 | 缩略图、只读预览、导出 PDF 与 Agent 视觉审稿由 `SlideIR → DisplayList → codaDocs::render` 纯 Rust 出图（五端像素一致）；编辑态前端基于 `SlideIR` 渲染可交互缩放矢量层（选框、拖拽、缩放、旋转、吸附对齐线、就地改字），兼顾流畅交互与保真度 |
| `CDT-D5` | 纯 Rust 模板化 `.pptx` 生成引擎 | 内置一套遵循现代审美与 Coda 视觉克制风格的母版骨架库（封面、目录、章节过渡、单栏要点、双栏对比、左图右文、数据表格、总结致谢 8 类标准版式），支持 Markdown 大纲或结构化 JSON 一键由 Rust 组装高质量标准 `.pptx`（赋能 Coda Bot 与 Work 自动做 PPT） |
| `CDT-D6` | 按页懒加载与并发缩略图 | 打开含 80 页高清图片的 `.pptx` 时，仅解析 `presentation.xml`、主题与前 3 页；其余页面按缩略图栏滚动与切页按需解压，内存保持低位 |
| `CDT-D7` | Work 画布内置 `fileNode` 与四类文档拖放闭环 | 新增内置节点 `packages/nodes/fileNode`（`remote-fileNode`），放开 [`canvasDrop.ts`](../packages/workbench/src/workspace/panels/canvas/canvasDrop.ts) 对 Word/Excel/PDF/PPT 的拖放拦截；节点卡片展示文档类型徽标、首屏缩略图与页数/表数摘要，输出标准 `FILE` 端口直接连线 `textNode` 及 AI 工作流，双击一键在文档面板打开编辑 |
| `CDT-D8` | 许可边界再确认 | PPT 解析与生成严格参考 ECMA-376 官方规范与 MIT 项目思路（如 `PptxGenJS`），绝不参考任何 AGPL/GPL PPT 编辑器项目代码 |

---

## 2. 纯 Rust `codaDocs::ppt` 架构与核心引擎

### 2.1 目录划分

```text
crates/codaDocs/src/ppt/
├── mod.rs              # PptSession 实现 DocSession、按页懒加载与撤销栈
├── ir.rs               # PresentationIr、SlideIr、SlideElement、TransformEmu 定义
├── cascade.rs          # Slide → Layout → Master → Theme 四级级联样式与占位符继承引擎
├── pptxReader.rs       # presentation.xml / slideMaster / slideLayout / slideN / notesSlide 解析
├── geom.rs             # DrawingML 预设几何形状（a:prstGeom）路径生成器（矩形/圆角/椭圆/箭头/星形/连接线等）
├── pptxPatcher.rs      # 按 shapeId 节点级壳层增量写回、增删/复制/重排幻灯片与关系维护
├── pptxRender.rs       # SlideIR → DisplayList 翻译器（接入 codaDocs::render 输出页图/缩略图/PDF）
├── pptxGenerator.rs    # 基于内置纯 Rust 母版骨架的模板化 .pptx 生成器（自动排布与溢出检测）
└── compat.rs           # 旧版 OLE2 .ppt / .odp 只读大纲提取与转换 .pptx 副本
```

### 2.2 四级级联继承核心模型（`cascade.rs`）

PPT 解析保真度 80% 取决于继承解析。加载时按以下顺序预建不可变继承索引：

1. **Theme 层（`ppt/theme/themeN.xml`）**：复用 `codaDocs::ooxml::theme` 提取 12 个主题色槽（`dk1`/`lt1`/`dk2`/`lt2`/`accent1..6`/`hlink`/`folHlink`）与主/副字体（`majorFont`/`minorFont` 的 `latin`/`ea`/`cs`）；
2. **SlideMaster 层（`ppt/slideMasters/slideMasterN.xml`）**：提取 `p:txStyles`（`titleStyle`、`bodyStyle`、`otherStyle` 的 9 级 `lvl1pPr..lvl9pPr`）、母版背景与母版占位符几何位置；
3. **SlideLayout 层（`ppt/slideLayouts/slideLayoutN.xml`）**：按占位符 `(phType, phIdx)` 继承并覆盖母版几何位置（`a:xfrm`）、默认对齐与文本层级样式；
4. **Slide 实例层（`ppt/slides/slideN.xml`）**：每个形状按 `p:ph` 回溯 Layout → Master 补齐省略的坐标与字号；最终应用节点内联 `a:rPr`/`a:pPr` 覆盖，并经 `theme::resolveColor` 展开全部 `schemeClr + lumMod/tint/shade` 为确切 sRGB RGBA 值。

### 2.3 结构化 `SlideIR` 设计

```rust
pub struct PresentationIr {
    pub slideWidthEmu: i64,                 // 常见 16:9 为 12_192_000 × 6_858_000 EMU
    pub slideHeightEmu: i64,
    pub themePalette: ThemePalette,
    pub slides: Vec<SlideSummary>,          // 仅摘要（id、index、titlePreview、hasNotes），正文按页懒加载
}

pub struct SlideIr {
    pub slideId: u32,
    pub index: usize,
    pub layoutName: String,
    pub background: SlideBackground,        // 纯色 / 线性径向渐变 / 背景图片（继承解析完毕）
    pub elements: Vec<SlideElement>,        // 按 Z-order 排序
    pub notesText: String,                  // 演讲者备注（ppt/notesSlides/notesSlideN.xml）
    pub hasPreservedAnimations: bool,       // 存在已保留的原生动画/切换（界面轻提示）
}

pub struct TransformEmu {
    pub x: i64,
    pub y: i64,
    pub cx: i64,
    pub cy: i64,
    pub rotationDeg: f32,
    pub flipH: bool,
    pub flipV: bool,
}

pub enum SlideElement {
    Shape {
        shapeId: u32,                       // 对应 p:cNvPr/@id 与原 XML 字节区间
        transform: TransformEmu,
        presetGeom: PresetGeometry,         // rect / roundRect / ellipse / rightArrow / line 等 40+ 高频预设
        fill: Option<FillStyle>,
        stroke: Option<StrokeStyle>,
        textBody: Option<TextBodyIr>,       // 段落、列表符号、对齐、垂直居中、自动缩字拟合、Run 样式
    },
    Image {
        shapeId: u32,
        transform: TransformEmu,
        assetId: String,                    // 映射至 ppt/media/*，经 /api/docs/asset 安全读取
        cropRect: Option<CropRect>,         // a:srcRect 四边裁剪百分比
        alt: String,
    },
    Table {
        shapeId: u32,
        transform: TransformEmu,
        colWidthsEmu: Vec<i64>,
        rows: Vec<PptTableRow>,             // 支持 gridSpan / rowSpan 合并与单元格填充/边框/文本
    },
    Group {
        shapeId: u32,
        transform: TransformEmu,
        childSpace: ChildTransformSpace,    // chOff / chExt 子坐标系映射
        children: Vec<SlideElement>,
    },
    /// 复杂原生对象（SmartArt、图表、3D 艺术字、音频/视频、OLE 嵌入）：
    /// 写回时整段 XML 与关系原样直通保留；若包内含回退图片则展示预览图，否则显示安全占位框。
    PreservedObject {
        shapeId: u32,
        transform: TransformEmu,
        kindLabel: String,
        fallbackAssetId: Option<String>,
    },
}
```

### 2.4 壳层增量写回与模板化 `.pptx` 生成

- **节点级壳层写回（`pptxPatcher.rs`）**：
  - 修改文本、形状位置尺寸、表格单元格或替换图片时，仅重写 `ppt/slides/slideN.xml` 中对应 `shapeId` 所在 XML 区间；
  - 增删、复制或重排幻灯片时，原子更新 `ppt/presentation.xml`（`<p:sldIdLst>`）、`ppt/_rels/presentation.xml.rels`、`[Content_Types].xml` 与新增/变更的 `slideN.xml` / `notesSlideN.xml`；
  - 未修改的其他页面与 `ppt/media/*` 媒体流通过 `ZipPassthroughWriter` 零重压缩直通拷贝。
- **内置模板化 `.pptx` 生成（`pptxGenerator.rs`）**：
  - 纯 Rust 组装规范的 16:9 宽屏演示文稿，内置多套配色主题（浅色「纸墨」、深色「曜石」、商务蓝、科研青）与 8 种版式（封面、目录、章节页、单栏要点、双栏对比、左图右文、数据表格、总结页）；
  - **防溢出自动字号/分页检测**：生成时经 `codaDocs::text` 实测文本框高度，内容超框时自动微调字号或拆分为续页（并向调用方/Agent 返回布局摘要），避免生成“文字冲出幻灯片底部”的烂片；
  - 支持直接调用 `pptxRender` 渲染生成页缩略图，供 Coda Bot / 多模态模型视觉自检后再精修。

---

## 3. PPT 协议与增量 Patch 清单

经 `POST /api/docs/patch` 提交（必带 `expectedRevision`）：

| `op` 类型 | 参数 | 说明 |
| --- | --- | --- |
| `ppt.updateText` | `slideId`、`shapeId`、`textBody` | 更新文本框内容与段落/Run 样式 |
| `ppt.transform` | `slideId`、`shapeId`、`transform` | 移动、缩放、旋转、翻转元素 |
| `ppt.updateStyle` | `slideId`、`shapeId`、`fill?`、`stroke?` | 修改形状填充、描边与圆角 |
| `ppt.updateTableCell` | `slideId`、`shapeId`、`row`、`col`、`textBody`、`fill?` | 编辑幻灯片内嵌表格 |
| `ppt.addElement` / `deleteElement` | `slideId`、`element` / `shapeId` | 新增文本框/基础形状/图片/表格或删除元素（删除 `PreservedObject` 需显式确认） |
| `ppt.replaceImage` | `slideId`、`shapeId`、`imageBase64` / `workspacePath` | 校验光栅魔数后写入 `ppt/media/` 并更新 `.rels` |
| `ppt.updateNotes` | `slideId`、`notesText` | 编辑演讲者备注 |
| `ppt.slideManage` | `action: "add" \| "duplicate" \| "delete" \| "reorder"`、`slideId?`、`layout?`、`targetIndex?` | 增删、复制、重排幻灯片 |

---

## 4. 共享前端 PPT 编辑器与五端适配

### 4.1 组件架构（`packages/docEditors/src/ppt/`）

- `pptEditor.vue`：主容器，桌面采用「左侧缩略图排序栏 + 中央等比缩放画布 + 可折叠右侧精简属性栏 + 底部演讲者备注栏」，并支持一键进入**全屏演示放映模式**（键盘方向键/空格翻页、ESC 退出、激光笔指示点）；
- `slideCanvas.vue`：基于 `SlideIR` 渲染精准等比画布（支持 SVG 预设形状 + 富文本就地编辑 + 图片裁剪展示 + 表格编辑），集成选框、8 方向缩放手柄、旋转手柄、多选框选与**智能吸附对齐参考线**；缩略图栏复用 `/api/docs/tile` 纯 Rust 光栅缩略图（确保缩略图与导出完全一致）；
- **移动端适配（Android / iOS）**：
  - 默认进入沉浸式预览与放映态（左右轻扫翻页、双指捏合缩放看细节）；
  - 底部横向缩略图条快速跳页，支持点击进入轻量编辑态（点选改字、替换图片、改备注、长按缩略图调页序/删页），属性调整收纳进底部抽屉。

### 4.2 薄扩展注册（`packages/ext/ppt/`）

- 扩展 ID：`ext-ppt`，声明支持后缀：`["pptx", "pptm", "ppsx", "ppsm", "ppt", "pps", "pot", "odp"]`；懒加载 `@coda/doc-editors/ppt`。

---

## 5. Work 画布内置 `fileNode` 与四类文档拖放闭环

D4 同步补全 Coda for Work 画布工作台（`/workbench`）最后一环，打通「画布创作流 ↔ 办公文档」：

1. **新增内置画布节点 `packages/nodes/fileNode`**（遵循 `docs/developerWhitepaper.md` 第 4–6 章与 `packages/nodeScaffold/readme.md`）：
   - 节点类型：`remote-fileNode`（包名 `@coda/node-file`，`environments: ["desktop"]`）；
   - 输出端口：`out`（`source`，`dataType: "FILE"`，值 `{ url: "assets/<nodeId>/<file>", mimeType }`），可直接连线至现有 [`textNode`](../packages/nodes/textNode/src/index.vue) 的 `in` 端口以及任何接受 `FILE` 参考的 AI 生成节点；
   - 节点卡片 UI：展示文档类型图标（Word / Excel / PDF / PPT）、文件名、页数/工作表数/文件大小摘要、首页缩略图预览（由 `codaDocs::render` 生成并缓存）以及快捷动作按钮「在文档面板打开编辑」「预览全文抽取摘要」。
2. **放开画布拖放限制**（[`packages/workbench/src/workspace/panels/canvas/canvasDrop.ts`](../packages/workbench/src/workspace/panels/canvas/canvasDrop.ts)）：
   - `CanvasFileKind` 扩展为 `"image" | "audio" | "video" | "text" | "file"`；
   - 将 [`@coda/contracts/documentFormats`](../packages/contracts/src/documentFormats.ts) 的 21 种文档格式纳入 `resolveCanvasFile`，从系统文件管理器或网页拖入 Word / Excel / PDF / PPT 到画布空白处时，自动经 `importLocal` 流式复制进 `assets/<nodeId>/` 并创建 `fileNode`；
   - 保持现有安全边界：单文件导入体积校验、拒绝无扩展名与目录拖入、删除画布时清理不再引用的节点资产目录。

---

## 6. 全仓集成、Agent 工具与验收路线

### 6.1 全仓集成与原生 Agent 工具

1. **Work 文件面板与画布**：双击编辑 `.pptx`，画布拖入四类文档直接参与 AI 节点流水线；
2. **Work 协作空间（`/workspace`）**：附件弹窗内联预览 PPT，支持一键将协作文档大纲导出为 `.pptx` 演示稿；
3. **Coda Bot 对话（桌面 + 移动）**：点击 `.pptx` 文件链接或附件卡片直接内联放映/编辑；
4. **原生 Agent 工具（`documents` 工具组）**：
   - `docPptInspect`（页数、尺寸、每页标题/元素摘要、是否含备注与保留原生对象）；
   - `docPptRead`（按页码读取文本、表格与演讲者备注）；
   - `docPptRenderSlide`（将指定页渲染为 PNG 供多模态模型审稿检查排版）；
   - `docPptEdit`（修改文案/表格/备注、换图、增删或重排页，保留原复杂特效）；
   - `docPptCreate`（按主题与结构化大纲从内置模板一键生成美观标准 `.pptx`）。

### 6.2 验收基准与后续专项优化方向

- **Golden 回归样本集（≥ 40 份）**：涵盖企业汇报（深浅主题色与母版继承）、含复杂表格与多图的产品发布稿、含 SmartArt/动画/图表的商业 PPTX、多级项目符号列表、带演讲者备注的课件、旧版 `.ppt`；
- **核心验收断言**：
  - 修改含动画与 SmartArt 的商业 `.pptx` 第 2 页标题并保存，在 Microsoft PowerPoint / Keynote / WPS 打开确认动画、切换与 SmartArt 100% 完好、零修复弹窗；
  - 10 MB 含图 `.pptx` 首屏可见 ≤ 300 ms（桌面）/ ≤ 600 ms（移动）；壳层增量写回 ≤ 100 ms（桌面）；
  - 拖放 `.docx`/`.xlsx`/`.pdf`/`.pptx` 到 Work 画布成功建 `fileNode`，连线 `textNode` 调用 `/api/ai/generate` 正常抽取正文生成内容。
- **后续专项优化方向**：
  - 原生图表（`c:chart`）数据只读解析与 `codaDocs::render` 可视化渲染（柱状/折线/饼图）；
  - 基础进入/退场动画与页间切换在放映模式的轻量化还原；
  - 自定义用户 `.pptx` 品牌母版导入，供 AI 按团队统一 VI 模板批量生成演示文稿。
