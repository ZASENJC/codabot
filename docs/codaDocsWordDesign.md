# Coda 原生 Word 引擎（D2：`codaDocs::word`）设计

> 状态（2026-12-11）：D2 原生 Word 引擎（`codaDocs::word`、Science 资产下沉、`/api/docs/{create,export}`、Agent `documents` 写工具、`@coda/doc-editors/{viewer/word,word}`、`ext-word` 与协作空间 `.docx` 导入导出）已实施；导出 PDF 分页排版仍留待 D4。
> 权威边界：全局架构、依赖与许可、分期与性能预算服从 [`docs/codaDocsDesign.md`](./codaDocsDesign.md)；会话、局部写回、安全写回与前端注入契约服从 [`docs/codaDocsCoreDesign.md`](./codaDocsCoreDesign.md)；全仓规范服从 [`AGENTS.md`](../AGENTS.md) 与 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)。

---

## 1. 范围与核心决策

D2 把 Science 已验证的 Word 编解码与修订写回下沉为通用引擎，并在其上建立结构化 DocIR、局部无损写回、原生修订与批注、Work 编辑器与 Agent 工具。

### 1.1 支持格式

| 层级 | 格式 | 能力 |
| --- | --- | --- |
| **原生直编** | `.docx`、`.docm`、`.dotx` | DocIR 解析、样式 / 表格 / 图片保留、局部写回、原生修订与批注、从零生成；`.docm` 保存为 `.docx` 时剥离宏与 `vbaProject.bin`；打开 `.dotx` 默认「按模板新建 `.docx`」，也可直接编辑模板本身 |
| **兼容直编 / 升级** | `.rtf`、`.odt` | 兼容解析、预览与编辑；原位保存或升级为 `.docx` 副本 |
| **只读 + 升级** | 旧版 OLE2 `.doc`、HTML 伪装的 `.doc` | 经 `cfb` / HTML 解析只读预览（禁止以 `.docx` 二进制原位覆盖 `.doc`），可另存/升级生成 `.docx` 后编辑 |

### 1.2 关键决策（`CDW-D1` ～ `CDW-D10`）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `CDW-D1` | 下沉 Science 资产 | [`manuscriptFormat.rs`](../crates/codaScience/src/manuscriptFormat.rs) 中通用的 DOCX / ODT / RTF / HTML 编解码、`.doc` 变体嗅探、原件备份与修订写回下沉到 `crates/codaDocs/src/word/`；Science 改调 `coda_docs::word`，全仓只留一套实现 |
| `CDW-D2` | 结构化 DocIR | 以 DocIR（而非 Markdown 往返）作为 Rust 与前端之间的权威表达，保留字体、字号、颜色、对齐、合并单元格、缩进与图片尺寸 |
| `CDW-D3` | 局部写回 | 顶层块（`w:p`、`w:tbl`、块级 `w:sdt`）绑定块 ID 与原字节区间，只替换脏块；脏块内按属性三方合并（§3.4），未改动的域代码、艺术字、嵌入图表、页眉页脚与主题逐字节保留 |
| `CDW-D4` | 跨块结构 | 书签、批注范围、权限范围、跨段域代码（含目录）、块级 `w:sdt`、`moveFrom` / `moveTo`、末段 `w:sectPr` 在写回前做配对检查与修正（§3.3）；无法安全处理时把相关块降级为只读原样保留 |
| `CDW-D5` | 分档保护 | 暂不直编的复杂块（SmartArt、OMML 公式、OLE 对象、图表）为 `PreservedOpaque`，保存时原样写回；含格式修订（`w:rPrChange` / `w:pPrChange` 等）或表格行 / 单元格修订的块只读，修订解决后恢复可编辑；整篇只读只限加密、损坏与旧版 OLE2 `.doc` |
| `CDW-D6` | 修订与批注 | Work 编辑器与 Agent 都能开启修订模式或写入原生 `w:ins` / `w:del` 与批注；批注线程同时维护 `comments.xml`、`commentsExtended.xml`、`commentsIds.xml`（以及已存在的 `commentsExtensible.xml`、`people.xml`），与 Microsoft Word / WPS 互通 |
| `CDW-D7` | 稳定块 ID | 同一磁盘版本内确定：优先用段落自带的 `w14:paraId`（文件内有重复时整篇改用文档顺序号），否则用文档顺序号；会话内新建块分配新 ID；Agent 编辑须带回读取时的版本标记，不一致返回 409 |
| `CDW-D8` | 前端编辑层 | 复用 TipTap 3（ProseMirror），经 `DocHost.loadTiptap()` 取得；`DocIR ↔ ProseMirror` 双向映射；关闭 TipTap 自带历史，撤销重做走 Rust 会话；v1 提供连续流式视图与按页宽排版的纸张宽度视图（不分页） |
| `CDW-D9` | 长文档 | 后端按段落区间分块下发（`readRange`），编辑与搜索增量同步，不把整篇灌进 DOM |
| `CDW-D10` | 协作空间与 Agent | 协作空间在线文档支持导入 / 导出 `.docx`；Agent 用通用工具 `docInspect` / `docRead` / `docEdit` / `docCreate` / `docProposeChanges` |

---

## 2. Science 资产下沉边界

| 归属 | 能力 |
| --- | --- |
| **下沉到 `crates/codaDocs/src/word/`** | 文本编码检测（UTF-8 / UTF-16 / GB18030）、`.doc` 变体嗅探（`DocxZip` / `HtmlWord` / `Rtf` / `Ole2Binary`）、DocIR 解析与序列化、局部写回、不可无损特性探测、原生修订与批注写入、`.docm → .docx` 宏剥离、`.odt` / `.rtf` 编解码、`.docx` 生成；ZIP 读写改用 `codaDocs::container`；原件备份改用 `codaDocs` 备份模块（[`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §3.5，兼容读取旧的 `.coda/science/backups/`） |
| **留在 `crates/codaScience`** | 论文工作区 `manuscript/` 路径约束、`.coda/science/suggestions/` AI 改稿建议账本、`[@citeKey]` 引文校验与 `references.bib` 联动、圆桌挑刺转建议流程；对外错误码 `409 LOSSY_ROUNDTRIP_BLOCKED` 保持不变 |

---

## 3. `codaDocs::word` 架构

### 3.1 目录

```text
crates/codaDocs/src/word/
├── mod.rs            # WordSession（实现 DocSession）、公开 API
├── ir.rs             # DocIR 与操作枚举
├── ids.rs            # 块 ID 分配（w14:paraId 优先）
├── styles.rs         # styles.xml + numbering.xml 样式级联
├── docxReader.rs     # 解析 document / header / footer / footnotes / comments*
├── crossBlock.rs     # 跨块结构索引、配对检查与修正
├── docxPatcher.rs    # 局部写回与属性三方合并
├── docxWriter.rs     # 从零生成 .docx（DocIR / Markdown 输入）
├── trackChanges.rs   # 修订与批注读写、接受 / 拒绝
├── compat.rs         # .doc 嗅探、.rtf / .odt / HTML-Word 读取与升级
└── pageLayout.rs     # 导出 PDF 用的分页排版（D4 起）
```

### 3.2 DocIR

```rust
pub struct WordDocumentIr {
    pub pageSetup: PageSetup,               // 纸张尺寸（twips）、边距、方向
    pub styles: Vec<StyleDef>,
    pub numbering: Vec<NumberingDef>,       // 无序 / 有序 / 多级列表
    pub headers: Vec<HeaderFooterPart>,     // 首页 / 奇偶页 / 默认
    pub footers: Vec<HeaderFooterPart>,
    pub blocks: Vec<WordBlock>,             // 顶层块流（按需分块返回）
    pub comments: Vec<WordCommentThread>,   // 批注线程（根批注 + 回复、已解决状态）
    pub revisions: Vec<WordRevisionMeta>,
}

pub struct BlockId(pub String);             // "p:1A2B3C4D"（paraId）或 "o:57"（文档顺序）

pub enum WordBlock {
    Paragraph {
        id: BlockId,
        styleId: Option<String>,
        headingLevel: Option<u8>,
        listInfo: Option<ListBinding>,      // numId + ilvl
        align: TextAlign,
        indent: ParagraphIndent,            // twips
        spacing: ParagraphSpacing,
        sectionBreak: bool,                 // 本段 pPr 带 sectPr（节的最后一段）
        inlines: Vec<WordInline>,
    },
    Table {
        id: BlockId,
        colWidthsTwips: Vec<u32>,
        rows: Vec<WordTableRow>,            // gridSpan 水平合并 + vMerge 垂直合并
        borders: TableBorders,
    },
    ContentControl {                        // 块级 w:sdt：内部段落可改文字，不能拆出
        id: BlockId,
        tag: Option<String>,
        children: Vec<WordBlock>,
    },
    PageBreak { id: BlockId },
    /// 暂不直编或只读的块：前端显示占位卡片与文字摘要，保存时原样写回。
    PreservedOpaque {
        id: BlockId,
        reason: PreservedReason,            // SmartArt / Omml / OleObject / Chart / FormattingRevision / TableRevision / FieldSpan / CrossBlockConflict
        fallbackText: Option<String>,
    },
}

pub enum WordInline {
    Run { text: String, style: RunStyle },
    Image { assetId: String, widthEmu: u64, heightEmu: u64, alt: String },
    Hyperlink { href: String, children: Vec<WordInline> },
    RevisionIns { revId: u64, author: String, dateIso: String, children: Vec<WordInline> },
    RevisionDel { revId: u64, author: String, dateIso: String, children: Vec<WordInline> },
    /// 跨块结构的起止标记：书签、批注范围、权限范围、移动修订范围、复杂域的 begin / separate / end
    Anchor { kind: AnchorKind, anchorId: u64, edge: AnchorEdge },
    Tab,
    LineBreak,
}
```

### 3.3 跨块结构

解析时建立跨块结构索引（结构 ID → 起止所在块），写回前检查配对：

| 结构 | 规则 |
| --- | --- |
| 书签（`w:bookmarkStart` / `End`）、权限范围（`w:permStart` / `End`） | 标记在编辑器中是零宽原子，随所在位置移动；删除块时，起止都在删除范围内则整体删除，只删掉一端则把孤立的一端移到相邻保留块的边界（范围收缩） |
| 批注范围（`w:commentRangeStart` / `End` + `w:commentReference`） | 同上；整体删除时同步删除 `comments*.xml` 中对应条目与回复 |
| 跨段复杂域（`w:fldChar` begin / separate / end，如目录） | 域覆盖的段落整组为 `PreservedOpaque`（`FieldSpan`），只能整体保留或整体删除；目录更新属于后续优化 |
| 块级 `w:sdt` | 整体为 `ContentControl` 容器块：内部段落可改文字，不能拆出或跨边界合并，只能整体删除 |
| 移动修订（`w:moveFrom` / `w:moveTo` 及其范围标记） | 所在块只读，接受 / 拒绝时成对处理 |
| 节属性（段落 `w:pPr` 内的 `w:sectPr`） | 编辑文字不动 `sectPr`；删除或合并带 `sectPr` 的段落时，`sectPr` 移到保留的段落，或提示「将删除分节符」后由主人确认 |

任何一条不能安全执行时，把涉及的块降级为 `PreservedOpaque`（`CrossBlockConflict`）并在 `roundtripBlockers` 中说明。

### 3.4 属性三方合并

脏段落不整段重新序列化，而是比较三方：原 XML、由原 XML 解析出的 IR、编辑后的 IR：
- `w:pPr` 只改变化的属性，其余字节（含 `sectPr`、`w14:*` 扩展、`rsid` 属性）保留；
- 文字与格式都没变的 run 原样保留；格式变化的 run 以原 `w:rPr` 为底只改变化的属性；新 run 复制相邻 run 的 `w:rPr` 再套用变化；
- IR 不认识的子元素与属性（`w:proofErr`、`w:lastRenderedPageBreak`、扩展命名空间等）随所在 run 或段落保留；所在 run 被删除时一并删除。

### 3.5 样式级联

按 ECMA-376 计算段落与 run 的有效样式：直接格式（`rPr` / `pPr`）→ 字符样式 → 段落样式（沿 `basedOn` 递归，防循环）→ 文档默认（`rPrDefault` / `pPrDefault`）。

### 3.6 修订与批注

- **插入与删除**（`trackChanges.rs`，继承 Science 实现）：单段与多段 `w:ins` / `w:del`；自闭合 `<w:settings/>` 时正确写入 `<w:trackRevisions/>`；接受 / 拒绝单条或全部修订，生成定稿。
- **格式修订与表格修订**：`w:rPrChange`、`w:pPrChange`、`w:sectPrChange`、`w:tblPrChange`，以及表格行插入 / 删除（`w:trPr` 下的 `w:ins` / `w:del`）和单元格插入 / 删除 / 合并修订：v1 显示为「格式修订」「表格修订」标记，所在块只读；可逐条或全部接受（去掉修订元素）/ 拒绝（恢复修订元素中保存的旧属性，或删除插入的行），解决后块恢复可编辑。
- **批注线程**：读取时由 `commentsExtended.xml`（`w15:paraIdParent` 回复关系、`w15:done` 已解决）与 `commentsIds.xml`（`w16cid:durableId`）重建线程；新增批注与回复时同步写这些部件，已有的 `commentsExtensible.xml`（`w16cex:dateUtc`）与 `people.xml`（作者）一并维护；文件原本没有这些部件且只新增单条批注时只写 `comments.xml`。
- **图片**：新图片按 SHA-256 去重写入 `word/media/img_<hash>.<ext>`，同步更新 `document.xml.rels` 与 `[Content_Types].xml`；只接受校验过魔数的 PNG / JPEG / GIF / BMP，拒绝 SVG 与脚本。

### 3.7 分页与 PDF 导出

- v1 编辑器提供连续流式视图与纸张宽度视图（按页宽与边距排版，不分页，不显示页码）。
- D4 起 `pageLayout.rs` 用 `text` 底座把 DocIR 排成页面并交给 PDF 写出器导出；分页位置可能与 Word 不同，导出前提示。精确分页、目录页码更新属于后续优化。

---

## 4. 编辑操作（`POST /api/docs/patch`）

请求形态与 `sessionVersion` 规则见 [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §6.3。修订模式开启时，文字改动自动包成 `w:ins` / `w:del`。

| `op` | 参数 | 说明 |
| --- | --- | --- |
| `word.replaceBlock` | `blockId`、`block` | 替换段落或表格 |
| `word.insertBlocks` | `afterBlockId?`、`blocks` | 在指定块后（或文首）插入段落、表格或分页符 |
| `word.deleteBlocks` | `blockIds`、`allowOpaque?` | 删除块；涉及 `PreservedOpaque` 须显式 `allowOpaque: true`；跨块结构按 §3.3 处理 |
| `word.updateTableCell` | `blockId`、`row`、`col`、`inlines`、`mergeAction?` | 改单元格内容与合并状态 |
| `word.insertImage` | `blockId`、`offset`、`workspacePath` 或 `assetBytes`、`widthEmu`、`heightEmu` | 校验魔数后嵌入 |
| `word.addComment` / `word.replyComment` / `word.resolveComment` | 范围（`startBlockId`、`startOffset`、`endBlockId`、`endOffset`）或 `commentId`、`text`、`author` | 批注与回复，维护线程部件 |
| `word.resolveRevision` | `revId` 或 `all: true`、`action: "accept" \| "reject"` | 含格式修订与表格修订 |
| `word.updatePageSetup` | `pageSetup` | 纸张大小、方向、页边距 |

---

## 5. 前端 Word 编辑器（`packages/docEditors/src/word/`）

- `wordEditor.vue`：主入口，取 `DocHost` 与 `DocSource`。
- `docIrBridge.ts`：`DocIR ↔ ProseMirror` 双向映射与脏块追踪，只为改过的块生成操作；连续输入合并为一个事务，组合输入（输入法）结束后再提交。
- `extensions/`：`preservedOpaqueNode`（只读占位卡片，标明原因）、`anchorNode`（跨块结构的零宽原子）、`contentControlNode`、`trackChangeMark`（插入 / 删除标色）、`commentAnchorMark`（批注高亮联动）、`enhancedTable`（合并单元格与列宽拖拽）。
- **撤销**：关闭 TipTap 自带历史；`Ctrl/Cmd+Z` / `Shift+Z` 发 `undo` / `redo` 给 Rust 会话，按返回的受影响块刷新视图；Agent 的改动经事件流到达，同样能被撤销。
- `wordToolbar.vue`：标题样式、字体字号、加粗 / 斜体 / 颜色 / 高亮、对齐与列表、表格、插图、修订模式开关、视图切换、导出。
- `wordReviewRail.vue`：大纲、修订列表（逐条或全部接受 / 拒绝）、批注线程（回复、标记已解决）。
- 只读查看（聊天附件、协作空间附件）用 `viewer` 里的流式只读视图，不加载 TipTap。
- **薄扩展**：`packages/ext/word`（扩展 ID `ext-word`，后缀 `["docx", "docm", "dotx", "doc", "rtf", "odt"]`），只做宿主桥接（`DocHost`、脏态与冲突提示），组件懒加载自 `@coda/doc-editors/word`。

---

## 6. 全仓集成

1. **Work 文件面板**：`.docx` / `.docm` / `.dotx` / `.doc` / `.rtf` / `.odt` 在 Dockview 标签页中预览与编辑；分屏、查找替换、自动保存与 `409 ESTALE` 冲突提示。
2. **Work 协作空间**：[`docEditorView.vue`](../packages/workbench/src/collab/docEditorView.vue) 新增「导入 Word（`.docx`）」与「导出为 Word（`.docx`）」，经 `codaDocs::word` 转换（内嵌图片同步上传或打包）；Word 附件弹窗内联预览。
3. **Coda Bot 对话**：`.docx` 链接与附件卡片呼出只读预览抽屉，可「在 Work 中编辑」（Work 已安装时）或「用系统默认应用打开」。
4. **Coda for Science**：文稿直编改用 `codaDocs::word`，获得 DocIR 局部写回与 `PreservedOpaque`；建议账本与引文逻辑不变。
5. **Agent 工具**：`docInspect`（大纲、段落数、表格、修订与批注摘要）、`docRead`（按块区间或表格读取，返回块 ID 与版本标记）、`docEdit`（局部编辑；文件已打开时进入活会话）、`docProposeChanges`（以原生修订与批注写入，供主人逐条审阅）、`docCreate`（从 Markdown 或章节大纲生成 `.docx`）。

---

### 6.1 从 Bot 选段发起修订请求

在当前单聊中引用一个 `.docx`、`.docm` 或 `.dotx` 的单段正文后，符合条件的选段显示「Word 修订」。选段必须在当前预览段落中唯一，未截短，且该段不含可见插入或删除修订。表格、多段、多个引用和旧格式只提供普通提问。

切换到修订模式后，「加入修订请求」仍只追加对话草稿，收起预览以释放查看器。发送后提示 Agent 先用 `docRead` 核对块、原文与版本，仅用 `docProposeChanges` 提交署名 Coda 的原生修订和理由。请求依赖工具可用性、权限与原文匹配，写入和保存结果以工具回执为准。已打开的 Work 编辑会话遵循原有保存规则。

Work 的修订栏可按作者字段筛选 Coda 署名，署名只用于筛选。删除与插入分别展示、逐条接受或拒绝。筛选时隐藏全部接受和全部拒绝，避免处理其他作者的修订。输入法组字、正文同步、加载或保存期间暂缓处理修订。只有编号为安全整数且在完整修订列表中唯一时才允许单条处理。若外部修订与本地输入冲突，编辑器暂停提交和保存，保留屏幕上的正文。先复制需保留的输入，再点「已备份，载入会话正文」同步。未同步输入仅保留在当前编辑器，关闭前须自行备份。

## 7. 验证与性能

### 7.1 仓库外样本回归

样本与驱动放在维护者受控环境（总纲 §10）：
- **覆盖（≥ 50 份）**：中文红头与多级编号合同、多合并单元格表格、含页眉页脚与插图的报告、带修订（含格式修订与表格修订）和批注线程的审阅稿、含目录与跨段书签的长文档、内容控件模板、`.docm`、`.dotx`、旧版 `.doc`、GB18030 RTF 与 ODT；
- **往返断言**：改 1 个段落后保存：① 未改块与 `PreservedOpaque` 逐字节不变；② 未改的 `word/media/*` 压缩流与 CRC32 不变；③ 书签、批注范围、域与 `sectPr` 配对完整；④ 在 Microsoft Word / WPS / Pages 中打开无修复提示；
- **安全**：`.docm → .docx` 无宏残留；`TargetMode="External"` 的图片与链接不出网；首次覆写生成原件备份。

### 7.2 Word 专项指标（桌面，补充总纲 §7.3）

- 单段编辑在会话内应用并返回 ≤ 16 ms；
- 300 页文档滚动保持 60 fps；
- 首屏与保存时限以总纲 §7.3 为准。

### 7.3 后续优化

- OMML 公式解析与 KaTeX 双向转换；
- 精确分页排版（页码、目录更新、分页视图）；
- 批注多人协作冲突合并与版本差异视图。
