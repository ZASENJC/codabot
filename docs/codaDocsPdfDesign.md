# Coda 原生 PDF 查看、编辑与生成（D1 / D4：`codaDocs::pdf`）设计

> 状态（2026-12-12）：**D1 原生 PDF 查看与 D4 原生 PDF 编辑/生成均已实施**（D1：基于纯 Rust `hayro 0.10` + `vello_cpu 0.4` + `harfrust`/`skrifa`/`fontdb` 文字渲染底座，`PdfBackend`/`HayroPdfBackend`、Tile 与 0.5× 预渲染、多列文本层与正则检索、大纲/批注/AcroForm/安全链接过滤、扫描页判定、Science 零外部 CLI OCR 栅格化与 `paperInspector.vue` 替换 `<iframe>`；D4：基于 `lopdf 0.45` `IncrementalDocument` + `ScopedFiles::appendWithCas` 单遍 CAS 增量保存、`krilla 0.8.2` 纯 Rust 零 C 字体子集化生成、10 类标准批注 `/AP /N` 外观流、AcroForm 填写与拍平、页面旋转/重排/默认整份重写删除/跨文件提取合并拆分、数字签名与 DocMDP 检测保护、加密 PDF 增量重加密与未加密另存、`@coda/doc-editors/pdf` 原生编辑器、`ext-pdf` 升级、Word/Excel/协作空间导出 PDF 与 Agent `docEdit`/`docCreate` PDF 能力；待三端实机 GUI 验收）。D1 前置 [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) 的 D0c，D4 前置 D1。
> 权威边界：全局架构、依赖与许可、分期与性能预算服从 [`docs/codaDocsDesign.md`](./codaDocsDesign.md)；会话、写回、隔离与 Tile 协议服从 [`docs/codaDocsCoreDesign.md`](./codaDocsCoreDesign.md)；全仓规范服从 [`AGENTS.md`](../AGENTS.md) 与 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)。

---

## 1. 范围与核心决策

PDF 是四类格式里跨平台缺口最大的一类：Science 阅读器依赖 WebView 自带查看器（Linux 没有），OCR 栅格化依赖外部 CLI 或 macOS PDFKit。D1 先把「看」做全，Agent 同时获得按页渲染给多模态模型的能力；D4 再做编辑与生成。

### 1.1 范围

- **D1 查看**：高保真页面渲染（CJK 嵌入字体与 CIDFont、透明混合、矢量图形、JPEG 2000 / JBIG2 / CCITT 扫描图、表单与批注外观）；字符 / 词 / 行包围盒文本层（框选复制、全文搜索高亮、多栏阅读顺序）；大纲、链接、缩略图；扫描页识别；已有批注与表单只读展示；加密 PDF 输入密码后查看。
- **D4 编辑与生成**：页面旋转、重排、删除、提取、合并、拆分；标准批注（高亮、下划线、删除线、墨迹、矩形 / 椭圆 / 线条、便签、文本框、图片印章）；AcroForm 填写与拍平；文字 / 图片水印；书签与元数据；以上默认增量保存。PDF 生成：Markdown、协作空间文档、Word DocIR、表格导出为 PDF（CJK 字体子集嵌入）。
- **不做**：
  - 不把任意 PDF 当流式文档改字（需要时经抽取或 Word 导出转为 `.docx` 后编辑）；
  - 不执行 PDF JavaScript（`/JS`、`/JavaScript` 动作一律忽略），不支持 XFA 动态表单与 3D / 多媒体批注；
  - **不提供脱敏（Redaction）**：矩形遮盖、白色方块与水印都不会删除下面的文字和图像，原内容仍可被选中、复制或抽取；界面与 Agent 工具说明都要写明这一点；
  - 不做数字签名的签署与验签，只检测签名是否存在并在保存前提示（§4.3）。

### 1.2 关键决策（`CDP-D1` ～ `CDP-D10`）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `CDP-D1` | 解析与渲染后端 | 首选 `hayro`（纯 Rust，MIT / Apache-2.0，含 JPEG 2000 与 JBIG2 解码 crate），隔离在 `PdfBackend` trait 之后；D1 前 spike 验证样本通过率、Tile 区域出图、懒加载与体积；有缺口时按固定提交 fork 补齐，不引入 C 库，也不引入 `pdf.js`、PDFium、Poppler、MuPDF |
| `CDP-D2` | 随机访问懒解析 | 打开大文件只解析 xref、trailer、Catalog 与页树骨架，页面对象与内容流随视口按需解析并缓存；损坏的 xref 由后端按对象扫描重建 |
| `CDP-D3` | Tile 渲染 | 按总纲 Tile 协议（512×512、离散缩放分档）只渲染可视区域；先发 0.5 倍整页低清图防白屏，再补可视区高清 Tile；同一页的解析结果在会话子进程内复用 |
| `CDP-D4` | 增量保存优先（D4） | 批注、填表、旋转、水印、书签与元数据默认追加新对象与新 xref 段（`WriteMode::Append`），不改原文件前段字节；优先用 `lopdf` 的 `IncrementalDocument`，整文档加载开销不可接受时用自研追加写出器；保存时限见总纲 §7.3 |
| `CDP-D5` | 删除页面默认整份重写 | 删除页面默认 Full Rewrite，彻底去掉页面内容；主人选择快速增量删除时明确提示「删除的页面内容仍留在文件中」 |
| `CDP-D6` | 加密与签名 | 加密 PDF 的增量保存必须用原加密参数加密新对象与新字符串，做不到时只允许确认后另存为未加密副本；含签名的 PDF 保存前按 DocMDP 权限提示改动是否会使签名显示为已更改，由主人确认或另存副本 |
| `CDP-D7` | 外观流（D4） | 新增或修改的批注与表单值由 Rust 生成标准外观流（`/AP /N`），在常见阅读器中显示一致 |
| `CDP-D8` | 扫描件与 OCR | `codaDocs` 提供扫描页判定与页面渲染；OCR 编排仍归 Science（[`ocr.rs`](../crates/codaScience/src/ocr.rs)），D1 起其栅格化改用 `codaDocs` 渲染，不再依赖 `pdftoppm` / `mutool` / PDFKit 辅助程序；把 OCR 结果写成不可见文本层属于后续优化 |
| `CDP-D9` | PDF 生成（D4） | 排版由 `codaDocs` 的 `text` 底座完成，`krilla` 负责写出 PDF 对象、字体子集化与 `ToUnicode`；D4 前 spike |
| `CDP-D10` | 恶意 PDF 防御与验证 | 间接引用深度 ≤ 64、单流解压 ≤ 64 MiB、单页操作符上限；忽略 `/JS`、`/Launch`，不自动访问外部 URI；全部解析与渲染在会话子进程内；样本库与视觉回归放仓库外（§6） |

---

## 2. `codaDocs::pdf` 模块结构

### 2.1 目录

```text
crates/codaDocs/src/pdf/
├── mod.rs           # PdfSession（实现 DocSession）、PdfBackend trait、页面缓存
├── backend.rs       # hayro 适配：打开、密码、页树、按 Tile 出图、字形位置输出（D1）
├── textLayer.rs     # 字形位置 → 词 / 行包围盒、阅读顺序、多栏还原、搜索索引（D1）
├── outline.rs       # 书签大纲、链接、页标签（D1 只读，D4 可写）
├── scanDetect.rs    # 扫描页判定（D1）
├── annot.rs         # 批注读取（D1）与创建、编辑、外观流（D4）
├── form.rs          # AcroForm 字段树读取（D1）与填写、拍平（D4）
├── pageOps.rs       # 旋转、重排、删除、提取、合并、拆分、水印（D4）
├── incremental.rs   # 增量保存（D4）
├── rewrite.rs       # 整份重写：删除页面、合并、拆分、瘦身导出（D4）
├── signature.rs     # 签名与 DocMDP 检测（D4，只检测与提示）
└── writer.rs        # PDF 生成（D4，基于 krilla）
```

### 2.2 渲染与文本层共用一次解析

```mermaid
flowchart LR
  raw["PDF 文件（随机访问）"] --> backend["PdfBackend（hayro）<br/>xref · 过滤器 · 字体 · 色彩"]
  backend --> page["页面解析结果（会话子进程内缓存）"]
  page --> tile["按 Tile 区域出图<br/>（render 底座）"]
  page --> glyphs["字形位置流"]
  tile --> img["二进制 Tile → 前端 Canvas"]
  glyphs --> tlayer["textLayer.rs<br/>词 / 行包围盒 · 搜索索引"]
  tlayer --> dom["透明选中层 + 搜索高亮"]
```

- **字体与编码**：优先用内嵌字体子集与 `ToUnicode`；未嵌入字体的中文 PDF（预定义 CMap `Adobe-GB1` / `Adobe-CNS1` / `Adobe-Japan1` / `Adobe-Korea1`）按 `FontProvider` 路由到系统 CJK 字体（[`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §8.2），后端缺的部分经字体回调补齐。
- **文本层**：没有 `ToUnicode` 的字体按字形名与编码推断；推断不出的字符在文本层标为未知，不臆造。

---

## 3. D1 查看

### 3.1 读取接口

- `readRange` 的 PDF 范围类型：
  - `pdfPageMeta`：各页尺寸（pt）、旋转角、是否疑似扫描页；
  - `pdfTextLayer`：指定页的字符 / 词 / 行归一化坐标框（0–1，与缩放无关）、文本与链接区域（页内跳转 / 外部 URI，外部链接只在主人点击时用系统浏览器打开）；
  - `pdfOutline`：书签大纲树与页标签；
  - `pdfAnnotations`：已有批注与表单字段（只读展示）。
- `GET /api/docs/tile`：先取 0.5 倍整页低清图，再并行取可视区高清 Tile。
- `POST /api/docs/search`：全文 / 正则检索，返回页码与高亮框。

### 3.2 前端查看器（`packages/docEditors/src/viewer/pdf/`）

- `pdfViewer.vue`：接入 `core` 视口手势核；单页 / 连续滚动、适应宽度、缩放、搜索。
- `pdfPageCanvas.vue`：底层 Canvas 先画低清整页图，高清 Tile 到达后覆盖；透明文本层按归一化坐标放置，支持划词复制、跨行选择与搜索高亮；只读批注层显示已有批注。
- `pdfSidebar.vue`：缩略图与大纲。
- 加密文档：打开时提示输入密码，密码只在本次会话内存中使用，不持久化。

### 3.3 全仓集成（D1）

1. **Coda for Science**：阅读器把 `<iframe>`（[`paperInspector.vue`](../packages/science/src/workspace/rightInspector/paperInspector.vue)）换为 `viewer`，保留划词「插入文稿并附 `[@citeKey, p. N]`」回调；Linux 从此可在应用内看 PDF；OCR 栅格化改用 `codaDocs` 渲染，去掉对 `pdftoppm` / `mutool` / PDFKit 辅助程序的依赖。
2. **Coda Bot 对话**：对话中的 `.pdf` 链接与附件可在内联抽屉预览。
3. **Work 文件面板**：`packages/ext/pdf`（扩展 ID `ext-pdf`，后缀 `["pdf"]`）挂载查看器；协作空间 PDF 附件弹窗内联阅读。
4. **画布**：`fileNode` 显示 PDF 首页缩略图。
5. **Agent 工具**：`docInspect`（页数、尺寸、大纲、加密、扫描页、表单字段）、`docRead`（按页区间读文本层，扫描页给出提示）、`docRender`（指定页渲染为图片，供多模态模型审阅）。

---

## 4. D4 编辑与生成

### 4.1 增量保存

1. 原文件前段字节不变，新对象从原最大对象号之后编号；
2. 修改过的页面字典写入新的 `/Annots`、`/Contents` 或 `/Rotate`；新增或修改的批注与表单字段带生成的外观流；
3. 按原文件的 xref 形态追加 xref 表或 xref 流（`/Prev` 指向上一段）与新的 `%%EOF`；
4. 经 [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §3.5 保存流程以 `WriteMode::Append` 落盘（锁内 CAS 校验后追加）。

### 4.2 编辑操作（`POST /api/docs/patch`）

| `op` | 参数 | 写回方式 |
| --- | --- | --- |
| `pdf.annotAdd` | `page`、`kind`（`highlight` / `underline` / `strikeout` / `ink` / `freeText` / `rect` / `ellipse` / `line` / `stamp` / `note`）、`quads` / `points` / `rect`、`color`、`opacity`、`content`、`imageBase64?`（PNG/JPEG，≤ 16 MiB，拒绝 SVG/HTML） | 增量 + 外观流 |
| `pdf.annotUpdate` / `pdf.annotDelete` | `page`、`annotId`、`patch?` | 增量 |
| `pdf.formFill` | `fields: [{ fieldId, value }]`、`flatten?` | 增量（`flatten` 时把外观流画进页面内容并移除控件） |
| `pdf.pageRotate` | `pages`、`deltaDegrees`（90 / 180 / 270） | 增量 |
| `pdf.pageReorder` | `newOrder` | 增量（只改页树） |
| `pdf.pageDelete` | `pages`、`mode`（`rewrite` 默认 / `fast`） | 默认整份重写；`fast` 为增量逻辑移除并提示内容仍在文件中 |
| `pdf.pageExtract` / `pdf.pageMerge` / `pdf.pageSplit` | 源文件与页码区间、输出路径 | 整份重写到新文件（`WriteMode::Exclusive`），对象重新编号、资源去冲突、丢弃未引用对象 |
| `pdf.watermark` | 文字或图片、`opacity`、`angle`、`pages` | 增量（追加页面内容流）；不是脱敏 |
| `pdf.outlineUpdate` / `pdf.metaUpdate` | 书签树 / 标题、作者、关键词 | 增量 |

### 4.3 加密与签名

- **加密**：标准安全处理器的增量保存，用原文档的加密参数加密新对象中的字符串与流；后端或写出器做不到时，保存返回 `409 LOSSY_ROUNDTRIP_BLOCKED`，只允许确认后另存为未加密副本。
- **签名**：检测签名字段与 DocMDP 权限（`P` = 1 不允许任何改动；2 允许填表与签名；3 另允许批注）；本次改动超出许可时，保存前提示「保存后签名将显示为文档已更改」，由主人确认或另存副本；只做增量追加，已签名的字节区间永不改写。

### 4.4 PDF 生成与导出

- 输入：Markdown、协作空间在线文档、Word DocIR、表格打印区域；排版由 `text` 底座完成（中文断行与避头尾、表格、图片、页眉页脚、页码），`krilla` 写出对象、子集化字体（TrueType / CFF）并生成 `ToUnicode`，中文文档导出体积控制在字体子集大小量级。
- 入口：`/api/docs/create` 与 `/api/docs/export`（`.pdf`）、协作空间在线文档「导出为 PDF」、Agent `docCreate`。

### 4.5 前端编辑（`packages/docEditors/src/pdf/`）

- 批注与表单交互层（SVG / DOM 叠加）：划词高亮 / 下划线 / 删除线、墨迹（平滑贝塞尔拟合）、矩形 / 椭圆 / 线条、便签、文本框、图片印章、直接填写表单控件；
- 侧栏缩略图支持拖拽重排、旋转、多选删除与提取；批注审阅列表；
- 遮盖类工具旁固定提示「仅视觉遮盖，不删除原内容」。

### 4.6 Agent 工具（D4）

`docEdit` 增加 PDF 操作集（与 §4.2 同构）；`docCreate` 支持生成 PDF；工具说明写明水印与遮盖不是脱敏。

---

## 5. 安全与资源上限

- 全部解析与渲染在会话子进程内（512 MiB 硬上限、心跳看门狗，见 [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §3.4）；
- 间接引用深度 ≤ 64（防环）、单流解压 ≤ 64 MiB、单页操作符数与嵌套 XObject 深度设上限；
- 忽略 `/JS`、`/JavaScript`、`/Launch`、`/SubmitForm`、`/ImportData` 动作；外部 URI 只在主人点击时交给系统浏览器；
- 文件附件（`/EmbeddedFiles`）只列出名称与大小，导出到磁盘需主人确认，不自动打开。

---

## 6. 验证与性能

### 6.1 仓库外样本库与视觉回归

样本与驱动放在维护者受控环境（总纲 §10），不进仓库：
- **覆盖**：中文电子合同与公章图、未嵌入 CID 字体的电子发票、双栏论文与公式、财报（复杂表格与图表）、AcroForm 表单、灰度与黑白扫描件（CCITT / JBIG2 / JPEG 2000）、多次增量修改的文件、xref 损坏文件、RC4 / AES 加密件、含签名与 DocMDP 的文件；
- **指标**：解析崩溃率 0%（畸形文件只返回结构化错误，不 panic、不越过内存上限）；文本抽取完整率 ≥ 98%；电子版核心样本与参考渲染的 SSIM ≥ 0.98；增量保存后在常见阅读器中打开无警告、外观一致、原内容无偏移；
- **D1 选型验证结论（已落地 `codaDocs` `render` + `pdf` feature）**：
  - 渲染与解析后端正式采用纯 Rust 零 C 链组合：`hayro 0.10`（含 `hayro-interpret 0.10` / `hayro-syntax 0.10` / `hayro-cmap 0.1`，MIT / Apache-2.0）+ `vello_cpu 0.4`（与 `hayro 0.10` 精确对齐，避免重复依赖）+ `kurbo 0.13` + `harfrust 0.16` + `skrifa 0.50` + `fontdb 0.24`（仅 `std`/`fs`，禁 fontconfig）+ `unicode-linebreak 0.1.5` + `unicode-bidi 0.3` + `image 0.25`（仅 `png`/`jpeg`）；经 `cargo tree -e normal,build -i cc -i pkg-config` 复核无新增 C/C++ 构建路径。
  - 原生 PDF 查看已支持密码解密与 `403 ENCRYPTED`、未嵌入 CJK CID 字体别名与集合回退、0.5× 预渲染与 512×512 仿射 Tile 裁剪、500k 操作符上限、0..1 归一化多列文本层、正则/子串检索、大纲/页码标签/只读批注与 AcroForm、安全链接过滤与扫描页探测；Science OCR 栅格化已全面迁入 `codaDocs::extract::rasterizePdfPages`，彻底移除 `pdftoppm`/`mutool`/`swift`/`magick` 外部 CLI 依赖。
  - **D4 选型与仓外回归验证结论（已落地 `codaDocs` `pdf` feature 与 `@coda/doc-editors/pdf`）**：
    - PDF 生成采用 `krilla 0.8.2`（`default-features = false, features = ["raster-images"]`，MIT / Apache-2.0，纯 Rust 零 C 依赖，经 `cargo tree --locked -p coda-docs --no-default-features --features pdf -e normal,build` 核对零新增 C/C++ 构建路径），排版复用 `codaDocs::text`（中英混排自动优先采非 ASCII 字符以避免拉丁字体缺失中文字形）。
    - PDF 增量写回采用 `lopdf 0.45.0` `IncrementalDocument` + `TailCaptureWriter`（零拷贝跳过原文件前段）+ `ScopedFiles::appendWithCas`（`WriteQueue(LockKind::Write)` 内单遍读盘 SHA-256 CAS 校验、尾段追加、`sync_all` 及失败截断回滚），加密 PDF 通过 `LoadOptions::with_password` 解包 `/ObjStm` 并沿用原 `EncryptionState` 重加密新增对象。
    - 仓外 release 回归与基准实测通过：Markdown → PDF（含中英混排标题、避头尾、表格、代码块与 `/Outlines`，约 42 KB / 108.5 ms）、Word DocIR → PDF（约 16.8 KB）、10 列宽表 Excel → PDF（自动横版与列带分页，约 18.4 KB）均在 `HayroPdfBackend` 完整回读中英文文本；10 类批注 + 更新/删除 + 旋转 + 中文水印 + 大纲 + 元数据增量追加后原文件前段字节一字不改；50 MiB PDF 单次增量 `appendWithCas` 实测 24.4 ms（尾段 934 字节，远优于总纲 100 ms 预算）；AcroForm 填表/只读与签名字段拒改/DocMDP `P=2` 守卫（`409 LOSSY_ROUNDTRIP_BLOCKED`）/表单全拍平、删除页默认 Full Rewrite 物理清除被删流、跨文件提取/拆分/合并及 RC4-128 加密 PDF（含 `/ObjStm`）增量保存与未加密另存均验证通过。三端实机 GUI 验收待后续执行。

### 6.2 PDF 专项指标（桌面，补充总纲 §7.3）

- 单个 512×512 Tile 光栅化 ≤ 15 ms（多线程，电子版常见页面）；
- 0.5 倍整页低清图 ≤ 80 ms；
- 首屏、增量保存时限以总纲 §7.3 为准。

### 6.3 后续优化

- OCR 结果写成不可见文本层（渲染模式 3）增量保存，使扫描件可搜索；
- 真正的脱敏：删除区域内的文字、图像与矢量内容并整份重写（单独立项）；
- PDF/A 归档导出；签名验签展示；
- 高级着色（Type 4–7 网格渐变）、叠印与 ICC 色彩管理的覆盖率提升（视后端支持）。
