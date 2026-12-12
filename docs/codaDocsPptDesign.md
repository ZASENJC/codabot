# Coda 原生 PPT 引擎（D5：`codaDocs::ppt`）设计

> 状态（2026-12-12）：**已实现**（待 Windows / Linux 三端实机与商业样本库验收）。已完成：`codaDocs::ppt` 原生引擎（`ir`/`presetGeom` 全部 187 种 ECMA-376 数据驱动预设几何/`cascade` 四级继承/`smartArt` `drawingN.xml`/`pptxReader`/`compat` 旧版 `.ppt` 与 `.odp`/`pptxPatcher` 局部写回/`pptxRender` 2D 光栅化与 `krilla` PDF 导出/`pptxGenerator` 4 主题 × 8 版式模板生成与真实溢出缩字拆页/`PptSession` 全部 9 组 `ppt.*` 操作）、`sessionWorker` + `/api/docs/*` + Agent `documents` 工具与 Bot 审查规则、`@coda/doc-editors/{ppt,viewer/ppt}` 矢量编辑器/只读查看器/全屏激光笔放映、`packages/ext/ppt`（`ext-ppt`）、`fileNode` 首张缩略图、协作空间导出 `.pptx` 与附件预览及 Bot 对话预览抽屉。前置 D1（文字与渲染底座）与 D4（PDF 写出器）。
> 权威边界：全局架构、依赖与许可、分期与性能预算服从 [`docs/codaDocsDesign.md`](./codaDocsDesign.md)；会话、局部写回、主题配色、字体与渲染底座服从 [`docs/codaDocsCoreDesign.md`](./codaDocsCoreDesign.md)；全仓规范服从 [`AGENTS.md`](../AGENTS.md) 与 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)。

---

## 1. 范围与核心决策

商业幻灯片常夹杂 SmartArt、图表、3D 效果与动画。D5 走「四级继承保版式 + 局部写回不丢件 + 高频元素直编 + 模板化生成」的路线。

### 1.1 支持格式

| 层级 | 格式 | 能力 |
| --- | --- | --- |
| **原生预览与编辑** | `.pptx`、`.pptm`、`.ppsx`、`.ppsm`、`.potx` | 四级继承、SlideIR 预览与缩略图、文本框 / 图片 / 形状 / 表格 / 备注 / 页序编辑、局部写回（未改的动画、切换、SmartArt、图表原样保留）、模板化生成、导出 PDF；打开 `.potx` 默认「按模板新建 `.pptx`」 |
| **只读 + 升级** | 旧版 `.ppt`、`.pps`、`.pot` 与 `.odp` | 经 `cfb` 与抽取得到逐页标题、正文、备注的只读大纲，可生成 `.pptx` 副本后编辑 |

### 1.2 关键决策（`CDT-D1` ～ `CDT-D9`）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `CDT-D1` | 四级继承 | 按 ECMA-376 实现 `Slide → SlideLayout → SlideMaster → Theme`：占位符 `p:ph` 按类型与索引继承、`lstStyle` 九级列表缩进与字号、主题配色与色彩变换、背景层级 |
| `CDT-D2` | 局部写回 | 每个顶层形状 / 组 / 表格绑定原 XML 字节区间，只替换脏对象；未触碰的 `p:timing`、`p:transition`、SmartArt、图表、音视频及其 `.rels` 原样保留 |
| `CDT-D3` | 元素寻址 | 以 `(slideId, shapeId)` 定位；同页 `p:cNvPr/@id` 有重复时，该页改用 `(slideId, shapeId, 文档顺序)`；会话内新建元素分配页内未用的 ID |
| `CDT-D4` | 预设形状 | 按 ECMA-376 附带的 `presetShapeDefinitions.xml` 数据驱动生成全部约 180 种预设几何（解析 `avLst` / `gdLst` 公式与 `pathLst`），不手写少数常用形状；由此生成的数据表入库并注明来源与 Ecma 版权声明 |
| `CDT-D5` | 复杂对象 | SmartArt 用 PowerPoint 保存的已排版图形部件（`ppt/diagrams/drawingN.xml`，关系类型 `diagramDrawing`）按普通形状树渲染，没有该部件时显示占位；图表、OLE、3D 效果先用包内回退图（`mc:AlternateContent` 回退或 OLE 预览图），没有则在原边界框显示「原生对象（已保留，保存时不丢失）」；这些对象删除需显式确认 |
| `CDT-D6` | 双模渲染 | 缩略图、只读预览、放映、导出 PDF 与 Agent 审稿由 `SlideIR → DisplayList → render` 出图；编辑态前端按 SlideIR 渲染可交互矢量层（选框、拖拽、缩放、旋转、吸附、就地改字），预设形状路径由 Rust 算好随 SlideIR 下发 |
| `CDT-D7` | 模板化生成 | 内置母版骨架（封面、目录、章节页、单栏要点、双栏对比、左图右文、数据表格、总结页）与配色（浅色「纸墨」、深色「曜石」、商务蓝、科研青），Markdown 大纲或结构化 JSON 生成 `.pptx`；用 `text` 底座实测文本高度，超框时缩字或拆续页并返回布局摘要 |
| `CDT-D8` | 按页懒加载 | 打开时只解析 `presentation.xml`、主题、母版与前 3 页，其余页随缩略图栏滚动与切页按需解析 |
| `CDT-D9` | 许可 | 只参考 ECMA-376 与白名单许可项目的思路（如 MIT 的 `PptxGenJS`），不参考 GPL / AGPL 演示文稿项目 |

---

## 2. `codaDocs::ppt` 架构

### 2.1 目录

```text
crates/codaDocs/src/ppt/
├── mod.rs              # PptSession（实现 DocSession）、按页懒加载
├── ir.rs               # PresentationIr、SlideIr、SlideElement、TransformEmu
├── cascade.rs          # 四级继承与占位符解析
├── pptxReader.rs       # presentation / slideMaster / slideLayout / slideN / notesSlide 解析
├── presetGeom.rs       # 预设几何：由 presetShapeDefinitions.xml 生成的数据表与公式求值
├── smartArt.rs         # diagrams/drawingN.xml 形状树读取
├── pptxPatcher.rs      # 局部写回、增删 / 复制 / 重排幻灯片与关系维护
├── pptxRender.rs       # SlideIR → DisplayList（页图、缩略图、PDF）
├── pptxGenerator.rs    # 模板化生成（自动排布与溢出检测）
└── compat.rs           # 旧版 .ppt / .odp 只读大纲与升级
```

### 2.2 四级继承（`cascade.rs`）

加载时按顺序建立不可变继承索引：
1. **Theme**（`ppt/theme/themeN.xml`）：经 `ooxml::theme` 取 12 个主题色槽与主 / 副字体（`majorFont` / `minorFont` 的 `latin` / `ea` / `cs`）；
2. **SlideMaster**：`p:txStyles`（`titleStyle`、`bodyStyle`、`otherStyle` 的 `lvl1pPr` … `lvl9pPr`）、母版背景与占位符位置；
3. **SlideLayout**：按 `(phType, phIdx)` 继承并覆盖母版的 `a:xfrm`、对齐与文本层级样式；
4. **Slide**：形状按 `p:ph` 回溯 Layout → Master 补齐省略的坐标与字号，再套用内联 `a:rPr` / `a:pPr`，`schemeClr` 与色彩变换展开为确切的 sRGB 值。

字体按主题字体名经 `FontProvider` 解析（[`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §8.2），中文走 `ea` 字体。

### 2.3 SlideIR

```rust
pub struct PresentationIr {
    pub slideWidthEmu: i64,                 // 16:9 常见为 12_192_000 × 6_858_000
    pub slideHeightEmu: i64,
    pub themePalette: ThemePalette,
    pub slides: Vec<SlideSummary>,          // 摘要（id、index、titlePreview、hasNotes），正文按页懒加载
}

pub struct SlideIr {
    pub slideId: u32,
    pub index: usize,
    pub layoutName: String,
    pub background: SlideBackground,        // 纯色 / 渐变 / 图片（已解析继承）
    pub elements: Vec<SlideElement>,        // 按 Z 序
    pub notesText: String,
    pub hasPreservedAnimations: bool,       // 有保留的动画或切换（界面轻提示）
}

pub struct ElementKey { pub shapeId: u32, pub order: u32 }   // order 只在 shapeId 重复时参与定位

pub enum SlideElement {
    Shape {
        key: ElementKey,
        transform: TransformEmu,            // x、y、cx、cy、旋转、水平 / 垂直翻转
        geometry: ShapeGeometry,            // 预设名 + 调整值 + Rust 算好的路径，或自定义几何路径
        fill: Option<FillStyle>,
        stroke: Option<StrokeStyle>,
        textBody: Option<TextBodyIr>,       // 段落、项目符号、对齐、垂直居中、自动缩字、run 样式
    },
    Image { key: ElementKey, transform: TransformEmu, assetId: String, cropRect: Option<CropRect>, alt: String },
    Table { key: ElementKey, transform: TransformEmu, colWidthsEmu: Vec<i64>, rows: Vec<PptTableRow> },
    Group { key: ElementKey, transform: TransformEmu, childSpace: ChildTransformSpace, children: Vec<SlideElement> },
    SmartArt { key: ElementKey, transform: TransformEmu, drawing: Option<Vec<SlideElement>> }, // 来自 drawingN.xml，只读
    /// 图表、OLE、3D、音视频等：写回时整段 XML 与关系原样保留。
    PreservedObject { key: ElementKey, transform: TransformEmu, kindLabel: String, fallbackAssetId: Option<String> },
}
```

### 2.4 局部写回与模板化生成

- **局部写回**（`pptxPatcher.rs`，基于 [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §3.2）：
  - 改文本、位置尺寸、表格或换图只替换 `slideN.xml` 中对应元素的字节区间；文本框内按属性三方合并，保留未认识的 run 属性与扩展；
  - 增删、复制、重排幻灯片时同步更新 `presentation.xml`（`p:sldIdLst`）、`presentation.xml.rels`、`[Content_Types].xml` 与新增或变更的 `slideN.xml` / `notesSlideN.xml`；复制幻灯片时一并复制其关系（版式、媒体引用、图表部件另存一份）；
  - 未改的页面与 `ppt/media/*` 原样拷贝。
- **模板化生成**（`pptxGenerator.rs`）：组装 16:9 演示文稿（`CDT-D7`）；生成后可直接经 `pptxRender` 渲染缩略图，供多模态模型自检后再修改。

---

## 3. 编辑操作（`POST /api/docs/patch`）

请求形态与 `sessionVersion` 规则见 [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §6.3；元素以 `key`（§2.3）定位。

| `op` | 参数 | 说明 |
| --- | --- | --- |
| `ppt.updateText` | `slideId`、`key`、`textBody` | 文本与段落 / run 样式 |
| `ppt.transform` | `slideId`、`key`、`transform` | 移动、缩放、旋转、翻转 |
| `ppt.updateStyle` | `slideId`、`key`、`fill?`、`stroke?`、`adjust?` | 填充、描边、预设形状调整值 |
| `ppt.updateTableCell` | `slideId`、`key`、`row`、`col`、`textBody`、`fill?` | 表格单元格 |
| `ppt.addElement` / `ppt.deleteElement` | `slideId`、`element` / `key`、`confirmPreserved?` | 新增文本框 / 形状 / 图片 / 表格，或删除元素（SmartArt 与 `PreservedObject` 须 `confirmPreserved: true`） |
| `ppt.replaceImage` | `slideId`、`key`、`workspacePath` 或 `assetBytes` | 校验魔数后写入 `ppt/media/` 并更新 `.rels` |
| `ppt.updateNotes` | `slideId`、`notesText` | 演讲者备注 |
| `ppt.slideManage` | `action: "add" \| "duplicate" \| "delete" \| "reorder"`、`slideId?`、`layout?`、`targetIndex?` | 增删、复制、重排幻灯片 |

---

## 4. 前端 PPT 编辑器（`packages/docEditors/src/ppt/`）

- `pptEditor.vue`：左侧缩略图排序栏 + 中央等比画布 + 可折叠右侧属性栏 + 底部备注栏；全屏放映（方向键 / 空格翻页、`Esc` 退出、激光笔指示点）。
- `slideCanvas.vue`：按 SlideIR 渲染等比矢量画布（预设形状用 Rust 下发的路径、富文本就地编辑、图片裁剪、表格编辑），提供选框、8 向缩放手柄、旋转手柄、多选框选与吸附对齐线。编辑层文本用 Rust 解析出的字体与字号排版，换行可能与 Rust 渲染略有差异，缩略图、放映与导出以 Rust 渲染为准。
- 缩略图栏用 `/api/docs/tile` 的 Rust 页图，与导出一致。
- 只读查看（聊天附件、协作空间附件）用 `viewer` 里的页图浏览与放映，不加载编辑器。
- **薄扩展**：`packages/ext/ppt`（扩展 ID `ext-ppt`，后缀 `["pptx", "pptm", "ppsx", "ppsm", "potx", "ppt", "pps", "pot", "odp"]`），懒加载 `@coda/doc-editors/ppt`。

---

## 5. 全仓集成

1. **Work 文件面板**：预览、编辑与放映 `.pptx`。
2. **Work 画布**：`fileNode`（D0b 建立）显示 PPT 首张幻灯片缩略图。
3. **Work 协作空间**：PPT 附件弹窗内联预览；在线文档大纲可导出为 `.pptx`。
4. **Coda Bot 对话**：`.pptx` 链接与附件卡片呼出只读预览与放映，可「在 Work 中编辑」或用系统默认应用打开。
5. **Agent 工具**：`docInspect`（页数、尺寸、每页标题与元素摘要、备注、保留的原生对象）、`docRead`（按页读文本、表格与备注）、`docRender`（指定页渲染为图片供多模态模型审稿）、`docEdit`（改文案 / 表格 / 备注、换图、增删与重排页，保留复杂特效）、`docCreate`（按主题与结构化大纲从内置模板生成 `.pptx`）。

---

## 6. 验证与性能

### 6.1 仓库外样本回归

样本与驱动放在维护者受控环境（总纲 §10）：
- **覆盖（≥ 40 份）**：企业汇报（深浅主题与母版继承）、复杂表格与多图的发布稿、含 SmartArt / 动画 / 图表的商业稿、多级项目符号、带备注的课件、同页 `shapeId` 重复的文件、旧版 `.ppt`；
- **断言**：改含动画与 SmartArt 文件第 2 页的标题并保存，在 Microsoft PowerPoint / Keynote / WPS 中动画、切换与 SmartArt 完好、无修复提示；未改页面与媒体逐字节一致；全部预设形状与参考渲染对比通过。

### 6.2 指标与后续优化

- 首屏与保存时限以总纲 §7.3 为准；单页 1080p 渲染 ≤ 60 ms（桌面多线程）。
- **仓库外验证已通过结论（2026-12-12，macOS arm64，release 构建）**：
  - 全部 187 种 ECMA-376 预设形状求值与 `VelloRasterizer` 光栅化 100% 通过（0 NaN / 0 panic）；
  - 四级继承（`Theme → SlideMaster → SlideLayout → Slide`、`clrMap`、`+mj-lt`/`+mj-ea`、`p:ph` 占位符回溯）验证通过；
  - 4 主题（`paperInk`/`obsidian`/`businessBlue`/`scienceTeal`）× 8 版式骨架、Markdown 大纲生成与基于 `codaDocs::text` 的溢出缩字及续页拆分（`（续）`）验证通过；
  - 局部写回验证通过：修改第 2 页标题、重复 `shapeId` 精确消歧元素、图片裁剪、第 3 页表格与文档属性并保存后，未改第 1 页与未改媒体字节级 CRC32 完全一致，`<p:timing>`、`<p:transition>`、SmartArt 与 `PreservedObject` 原样保留；未带 `confirmPreserved` 删除受保护对象返回 `409 LOSSY_ROUNDTRIP_BLOCKED`，拒绝 SVG 换图与 SVG 资源读取；`krilla` 导出 4 页 PDF 合法有效；`.odp` 与 OLE2 `.ppt` 只读大纲及升级 `.pptx` 通过；
  - 实测耗时：局部写回保存 `0.41 ms`（预算 ≤ 100 ms），1080p（1920×1080）单页光栅化均值 `1.81 ms`（预算 ≤ 60 ms）；商业 40 份多端互操作样本回归待维护者受控样本库复验。
- **后续优化**：图表（`c:chart`）数据只读解析与渲染；放映时还原基础进入 / 退出动画与切换；导入团队品牌母版，供 AI 按统一模板批量生成。
