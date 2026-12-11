# Coda 原生 Word 引擎（D1：`codaDocs::word`）设计

> 状态（2026-12-11）：立项设计定稿，尚未开始实施（D1 规划中，前置依赖 [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) D0）。本文档定义纯 Rust Word 预览、结构化直编、修订追踪、跨格式导出、共享前端 Word 编辑器与全仓集成方案。
> 权威边界：全局架构与五端红线服从 [`docs/codaDocsDesign.md`](./codaDocsDesign.md)；通用底座（ZIP 直通写回、OOXML 壳层补丁、字体与渲染、安全写回）服从 [`docs/codaDocsCoreDesign.md`](./codaDocsCoreDesign.md)；全仓规范服从 [`AGENTS.md`](../AGENTS.md) 与 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)。

---

## 1. D1 目标范围与核心决策

D1 将仓库中已在 `codaScience` 验证成熟的纯 Rust Word 编解码资产下沉、重构并全面升级，率先交付一个覆盖 **桌面 + 移动五端**、**高保真无损写回**、**AI 修订原生互通** 的 Word 引擎标杆。

### 1.1 支持格式分层矩阵

| 层级 | 格式 | D1 支持能力 |
| --- | --- | --- |
| **一级原生直编** | `.docx`、`.docm` | 结构化 `DocIR` 解析、样式与表格/图片保留、**节点级壳层增量写回**、Word 原生修订追踪（`<w:del>`/`<w:ins>`）与批注（`comments.xml`）、纯 Rust 从零生成（从 `.docm` 导出 `.docx` 时自动剥离宏与 `vbaProject.bin`） |
| **二级兼容直编 / 升级** | `.rtf`、`.odt`、HTML 伪装 `.doc` | 兼容解析预览与编辑；原位保留壳层或一键升级为 `.docx` 副本 |
| **三级只读兼容 + 一键升级** | 旧版二进制 OLE2 `.doc` | 经 `codaDocs::container::cfbf` + `extract` 解析文本与结构只读预览，支持一键升级生成标准 `.docx` 后再编辑 |

### 1.2 D1 关键决策（`CDW-D1` ～ `CDW-D8`）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `CDW-D1` | 下沉重构 `codaScience` 资产 | 将 [`crates/codaScience/src/manuscriptFormat.rs`](../crates/codaScience/src/manuscriptFormat.rs) 中与科研业务无关的通用 DOCX/ODT/RTF/HTML 编解码、`.doc` 变体嗅探、原件备份与 Word 修订写回逻辑下沉进 `crates/codaDocs/src/word/`；`codaScience` 改为调用 `coda_docs::word`，消除全仓两套实现 |
| `CDW-D2` | 从 Markdown 中间态升级为结构化 `DocIR` | 摒弃仅靠 Markdown 往返的局限（丢失字体、字号、颜色、对齐、合并单元格表格、缩进与图片尺寸），建立完整的结构化 `DocIR` 作为 Rust 与前端之间的权威表达 |
| `CDW-D3` | 节点级壳层增量写回 | 每个顶级块（段落 `w:p`、表格 `w:tbl`）绑定稳定 `nodeId` 与原 `word/document.xml` 字节区间；写回时仅序列化 `dirty` 节点，**未改动的复杂段落、域代码、艺术字、嵌入图表、页眉页脚与主题资源逐字节保留** |
| `CDW-D4` | 分档无损往返保护 | 放宽旧版“遇任意图片/复杂表格就整篇拦截”的限制：仅把单个暂不编辑的复杂块（如嵌套 SmartArt、公式 OMML、OLE 嵌入对象）标为 `PreservedOpaque` 占位块（保存时原样回写）；整篇仅在加密、损坏或旧版 OLE2 `.doc` 时强制只读并提示另存 `.docx` |
| `CDW-D5` | Word 原生修订追踪与批注全仓化 | 不再局限于 Science 论文：Work 文档编辑器与 Agent 工具均可开启「修订模式」或写入原生 `<w:ins>`/`<w:del>` + `word/comments.xml`，支持在界面逐条接受/拒绝，打开 Microsoft Word / WPS 完全原生互通 |
| `CDW-D6` | 前端复用宿主 TipTap 3 + 轻量化分页视图 | `@coda/doc-editors/word` 复用仓库已有的 TipTap 3（ProseMirror）作为核心富文本编辑层，建立 `DocIR ↔ ProseMirror JSON` 精确双向映射（带自定义节点：合并表格、原生修订、批注锚点、保留原生对象占位块），提供「连续流式视图」与「分页纸张视图」切换 |
| `CDW-D7` | 长文档分块虚拟化 | 面对数百页长文档（标书、论文、合同），后端按章节/段落区间分块下发（`/api/docs/readRange`），编辑与搜索均增量同步，避免一次性将整篇 DOM 灌入移动端 WebView |
| `CDW-D8` | 协作空间与 Agent 工具互通 | Work 协作空间在线文档支持「导入 `.docx`」与「导出 `.docx`」；新增原生 `docWord*` 工具供 Coda Bot / Work / MCP 精准读写段落、表格、批注修订与生成标准 `.docx` |

---

## 2. 既有资产下沉切分边界

现有 [`crates/codaScience/src/manuscriptFormat.rs`](../crates/codaScience/src/manuscriptFormat.rs) 约 4800 行，按领域边界清晰拆分为两层：

| 归属层 | 包含能力 |
| --- | --- |
| **下沉至 `crates/codaDocs/src/word/`（通用纯 Rust）** | 文本编码自动检测（UTF-8 / UTF-16 / GB18030）、`.doc` 变体嗅探（`DocxZip` / `HtmlWord` / `Rtf` / `Ole2Binary`）、OOXML ZIP 读写（迁移至 `codaDocs::container`）、`DocIR` 解析与序列化、节点级壳层增量补丁、不可无损特性探测、Word 原生修订 `<w:del>`/`<w:ins>` + `word/comments.xml` + `word/settings.xml` 写入、`.docm → .docx` 宏剥离、`.odt`/`.rtf` 编解码与纯 Rust `.docx` 生成器 |
| **留在 `crates/codaScience`（科研业务特化）** | 论文工作区 `manuscript/` 路径约束、`.coda/science/suggestions/` 非破坏性 AI 改稿建议账本、`[@citeKey]` Pandoc 引文校验与 `references.bib` 联动、圆桌挑刺转建议流程 |

---

## 3. 纯 Rust `codaDocs::word` 架构与核心数据结构

### 3.1 目录划分

```text
crates/codaDocs/src/word/
├── mod.rs            # WordSession 实现 DocSession、公开 API
├── ir.rs             # DocIR 核心数据结构与 Patch 操作枚举
├── styles.rs         # word/styles.xml + numbering.xml 级联样式继承解析
├── docxReader.rs     # 流式解析 document.xml / header / footer / footnotes / comments
├── docxPatcher.rs    # 节点级壳层增量补丁写回与 ZipPassthrough 组装
├── docxWriter.rs     # 从零生成干净标准的 .docx（支持 DocIR / Markdown 输入）
├── trackChanges.rs   # 原生 <w:ins>/<w:del>、word/comments.xml、修订接受/拒绝与合并
├── compat.rs         # .doc 嗅探、.rtf / .odt / HTML-Word 兼容读取与升级 .docx
└── pageLayout.rs     # 二期衔接：基于 codaDocs::text + render 的纯 Rust 真分页布局
```

### 3.2 结构化 `DocIR` 设计

```rust
pub struct WordDocumentIr {
    pub pageSetup: PageSetup,               // 纸张尺寸（twips）、边距、方向
    pub styles: Vec<StyleDef>,              // 解析后的样式表（Normal, Heading1..6 等）
    pub numbering: Vec<NumberingDef>,       // 列表编号定义（无序/有序/多级列表）
    pub headers: Vec<HeaderFooterPart>,     // 页眉（首页/奇偶页/默认）
    pub footers: Vec<HeaderFooterPart>,     // 页脚
    pub blocks: Vec<WordBlock>,             // 顶层块流（按需分页切片返回）
    pub comments: Vec<WordComment>,         // 批注表（id、作者、时间、正文、回复链）
    pub revisions: Vec<WordRevisionMeta>,   // 修订元信息摘要
}

pub enum WordBlock {
    Paragraph {
        nodeId: u32,                        // 对应原 XML 字节区间定位
        styleId: Option<String>,
        headingLevel: Option<u8>,
        listInfo: Option<ListBinding>,      // numId + ilvl
        align: TextAlign,
        indent: ParagraphIndent,            // 首行缩进、左右缩进（twips）
        spacing: ParagraphSpacing,          // 段前、段后、行距
        inlines: Vec<WordInline>,
    },
    Table {
        nodeId: u32,
        colWidthsTwips: Vec<u32>,
        rows: Vec<WordTableRow>,            // 支持 gridSpan 水平合并 + vMerge 垂直合并
        borders: TableBorders,
    },
    PageBreak { nodeId: u32 },
    /// 暂不直编的原生复杂块（SmartArt、OMML 公式、嵌入图表/OLE 等）：
    /// 前端展示占位与纯文本摘要，写回时按原 XML 区间原样直通保留，零丢失。
    PreservedOpaque {
        nodeId: u32,
        kindLabel: String,
        fallbackText: Option<String>,
    },
}

pub enum WordInline {
    Run { text: String, style: RunStyle },  // 加粗/斜体/下划线/删除线/上下标/字号/颜色/高亮/字体
    Image { assetId: String, widthEmu: u64, heightEmu: u64, alt: String },
    Hyperlink { href: String, children: Vec<WordInline> },
    RevisionIns { revId: u64, author: String, dateIso: String, children: Vec<WordInline> },
    RevisionDel { revId: u64, author: String, dateIso: String, children: Vec<WordInline> },
    CommentMarker { commentId: u64, kind: MarkerKind }, // Start / End
    Tab,
    LineBreak,
}
```

### 3.3 样式级联与壳层增量补丁算法

1. **四级样式级联解析（`styles.rs`）**：按 ECMA-376 WordprocessingML 规则计算每个段落与 Run 的有效样式：`Direct Formatting（rPr/pPr） → Character Style → Paragraph Style（沿 basedOn 递归，防循环引用） → DocDefaults（rPrDefault/pPrDefault）`。
2. **字节区间壳层写回（`docxPatcher.rs`）**：
   - 打开解析时为 `word/document.xml` 每个顶层块记录 `OriginalSpan { nodeId, startByte, endByte }`；
   - 用户/Agent 提交 Patch 时，仅标记受影响 `nodeId` 为 `dirty`（支持原地替换、前插、后插、删除）；
   - 保存时按升序遍历变更区间：未改区间的原始 XML 字节直接复制进输出缓冲，仅重新生成 `dirty` 块的合法 OOXML（尽量复用原 `pPr`/`rPr` 中未变动的扩展属性），再经 `ZipPassthroughWriter` 只替换 `word/document.xml`（及如有变动的 `comments.xml`/`rels`/`media/*`），**不重压缩未改动的大图资源**；
   - **图片插入与清理**：新插入图片按 SHA-256 去重写入 `word/media/img_<hash>.<ext>`，同步更新 `word/_rels/document.xml.rels` 与 `[Content_Types].xml`。
3. **Word 原生修订追踪（`trackChanges.rs`）**：
   - 继承并扩展 `codaScience` 已有实现：支持单段与多段修订插入 `<w:ins>`/`<w:del>`，正确处理自闭合 `<w:settings/>` 自动写入 `<w:trackRevisions/>`，支持批注范围标记 `<w:commentRangeStart>`/`<w:commentRangeEnd>` 与 `word/comments.xml` 读写；
   - 支持在 Rust 端直接执行「接受单条/全部修订」与「拒绝单条/全部修订」，生成干净定稿。

### 3.4 纯 Rust 分页预览与 PDF 导出衔接（与 D3 协同）

- D1 阶段前端提供基于 CSS 分页纸张模拟的「纸张视图」+「大纲导航」；
- 待 D0 `codaDocs::text`/`render` 与 D3 `codaDocs::pdf::writer` 就绪后，`word/pageLayout.rs` 将 `DocIR` 排版为 `DisplayList`，实现**纯 Rust 精确分页渲染与直接导出高质量 PDF**（零外部 LibreOffice 依赖）。

---

## 4. Word 增量 Patch 协议清单

经 `POST /api/docs/patch` 提交（必带 `expectedRevision`）：

| `op` 类型 | 参数 | 说明 |
| --- | --- | --- |
| `word.replaceBlock` | `nodeId`、`block: WordBlock` | 替换单个段落或表格节点（支持修订模式自动包裹 `<w:ins>`/`<w:del>`） |
| `word.insertBlocks` | `afterNodeId: Option<u32>`、`blocks: Vec<WordBlock>` | 在指定块后（或文首）插入段落、表格或分页符 |
| `word.deleteBlocks` | `nodeIds: Vec<u32>` | 删除指定块（拒绝静默删除 `PreservedOpaque`，需显式 `allowOpaque: true`） |
| `word.updateTableCell` | `nodeId`、`row`、`col`、`inlines`、`mergeAction?` | 局部更新表格单元格内容与合并状态 |
| `word.insertImage` | `nodeId`、`offset`、`imageBase64` / `workspacePath`、`widthEmu`、`heightEmu` | 校验光栅魔数（拒绝 SVG/脚本）后嵌入 `word/media/` |
| `word.addComment` | `startNodeId`、`startOffset`、`endNodeId`、`endOffset`、`text`、`author` | 写入批注与范围标记 |
| `word.resolveRevision` | `revId`、`action: "accept" \| "reject"` | 接受或拒绝原生修订 |
| `word.updatePageSetup` | `pageSetup` | 修改纸张大小、方向与页边距 |

---

## 5. 共享前端 Word 编辑器与五端适配

### 5.1 组件架构（`packages/docEditors/src/word/`）

- `wordEditor.vue`：主入口组件，接收 `transport: DocTransport` 与 `source: DocSource`；
- `docIrBridge.ts`：`DocIR ↔ TipTap/ProseMirror` 双向无损映射与细粒度脏块追踪器（仅将用户实际改动过的块生成 `word.replaceBlock` / `insertBlocks` / `deleteBlocks` Patch，避免整篇全量回传）；
- `extensions/`：自定义 TipTap 扩展——`preservedOpaqueNode`（不可直编原生对象安全卡片，支持锁定保护）、`trackChangeMark`（原生插入绿/删除红划线渲染）、`commentAnchorMark`（批注高亮联动）、`enhancedTable`（合并单元格与列宽拖拽）；
- `wordToolbar.vue` & `wordMobileBar.vue`：桌面顶栏（标题样式、字体字号、加粗斜体着色高亮、对齐列表、表格、插图、修订模式开关、视图切换、导出）；移动底部紧凑条 + 抽屉式格式与批注面板（热区 ≥ 44px、适配软键盘）；
- `wordReviewRail.vue`：大纲导航、修订审阅列表（一键接受/拒绝）与批注面板。

### 5.2 薄扩展注册（`packages/ext/word/`）

- 扩展 ID：`ext-word`，声明支持后缀：`["docx", "docm", "doc", "rtf", "odt"]`；
- 仅做宿主桥接（绑定当前工作区 `DocTransport`、保存/未保存脏态与冲突提示），组件实体懒加载自 `@coda/doc-editors/word`。

---

## 6. 全仓集成清单

1. **Work 文件面板（`/workbench`）**：双击 `.docx`/`.docm`/`.doc`/`.rtf`/`.odt` 直接在 Dockview 标签页中预览与编辑；支持分屏、查找替换、自动保存与 `409 ESTALE` 冲突提示；
2. **Work 协作空间（`/workspace`）**：
   - [`docEditorView.vue`](../packages/workbench/src/collab/docEditorView.vue) 新增「导入 Word（`.docx`）」与「导出为 Word（`.docx`）」，均经 Rust `codaDocs::word` 完成双向保真转换（内嵌图片同步上传或打包）；
   - 协作空间文档/调研中的 Word 附件点击直接弹窗调用 `@coda/doc-editors/word` 内联预览；
3. **Coda Bot 对话（桌面 + 移动）**：点击对话消息中的 `.docx` 链接或附件卡片默认呼出 `@coda/doc-editors/word` 预览编辑抽屉（桌面保留右键/菜单「用系统默认应用打开」）；
4. **Coda for Science**：切换右栏文稿直编引擎复用 `codaDocs::word`，同步受益于 DocIR 局部写回与 `PreservedOpaque` 能力；
5. **原生 Agent 工具（`documents` 工具组）**：
   - `docWordInspect`（目录大纲、段落数、表格列表、修订与批注摘要）；
   - `docWordRead`（按段落区间或表格索引精准读取）；
   - `docWordEdit` / `docWordProposeChanges`（直接局部编辑或以 Word 原生修订+批注写入，便于主人审阅）；
   - `docWordCreate`（从 Markdown 或结构化章节列表直接生成排版规范的 `.docx`）。

---

## 7. 验收测试、性能基准与后续优化项

### 7.1 验收测试与 Golden Corpus

- **真实文档回归集（≥ 50 份）**：涵盖中文红头/多级编号合同、多合并单元格复杂表格、含页眉页脚与插图的企业报告、带既有修订与批注的审阅稿、`.docm` 含宏文档、旧版 OLE2 `.doc`、GB18030 RTF 与 ODT；
- **往返完整性断言**：编辑 1 个段落后保存，校验：① 未改动段落与 `PreservedOpaque` 节点 XML 逐字节不变；② 未改动 `word/media/*` 压缩流与 CRC32 不变；③ 导出 `.docx` 在 Microsoft Word / WPS / Pages 中打开零修复警告；
- **安全测试**：`.docm → .docx` 导出确认无宏残留；畸形/外部图片关系 `TargetMode="External"` 确认零出网请求；首次原位覆写确认自动生成 `.coda/docBackups/` 原件备份。

### 7.2 性能目标与后续专项优化

- **D1 达标基准**：10 MB 含图 `.docx` 首屏可见 ≤ 250 ms（桌面）/ ≤ 500 ms（移动）；单段落增量写回 ≤ 60 ms（桌面）/ ≤ 180 ms（移动）；300 页长文档滚动保持 60fps；
- **后续专项优化方向**：
  - OMML 数学公式解析与 KaTeX 双向互转（赋能科研与理工文档直编）；
  - 基于 `codaDocs::text + render` 的真分页排版引擎（支持精确页码、目录自动更新与纯 Rust 导出 PDF）；
  - 批注多人协作冲突合并与版本差异高亮视图。
