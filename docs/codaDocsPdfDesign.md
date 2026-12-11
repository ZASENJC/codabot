# Coda 原生纯 Rust PDF 渲染、编辑与生成引擎（D3：`codaDocs::pdf`）设计

> 状态（2026-12-11）：立项设计定稿，尚未开始实施（D3 规划中，前置依赖 [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) D0）。本文档定义零 `pdf.js`、零 C++ PDFium 的纯 Rust PDF 解析、多线程 SIMD Tile 光栅化、精确文本层与 OCR 融合、增量保存（Incremental Save）页面/批注/表单编辑、纯 Rust PDF 生成与五端前端交互方案。
> 权威边界：全局架构、自研与许可红线服从 [`docs/codaDocsDesign.md`](./codaDocsDesign.md)；通用底座（字体与整形、纯 Rust 2D 光栅化与 Tile 缓存、隔离执行器与二进制流）服从 [`docs/codaDocsCoreDesign.md`](./codaDocsCoreDesign.md)；全仓规范服从 [`AGENTS.md`](../AGENTS.md) 与 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)。

---

## 1. D3 目标范围与核心决策

PDF 是四类格式中规范长尾最深、但同时也是**跨平台痛点最重**的格式。纯 Rust 自研 `codaDocs::pdf` 一旦打通，不仅赋能 Work 的 PDF 预览与批注，也将同步解决 **Coda for Science** 在 Windows/Linux 缺少 macOS PDFKit 级离线渲染的问题，实现 Win / macOS / Linux / Android / iOS 五端像素一致的 PDF 体验。

### 1.1 v1.0 真实世界兼容边界

- **明确要做（覆盖 95%+ 日常办公、合同、发票、学术论文与技术手册）**：
  - 高保真页面光栅化预览（含 CJK 中日韩嵌入字体与 CIDFont、透明混合、矢量图形、多图、表单外观）；
  - 精确字符/词/行包围盒文本层（自由框选复制、全文搜索高亮、多栏阅读顺序还原）；
  - 扫描版/图片型 PDF 自动识别并与 OCR 融合；
  - 实用高频编辑：**页面级编辑**（合并、拆分、提取、旋转、重排、删除、水印、书签大纲、元数据、加解密）、**标准 PDF 批注**（高亮、下划线、删除线、手绘墨迹、矩形/圆形/箭头、便签、文本框、图片签章）与 **AcroForm 表单填写**，全部经增量保存无损写回；
  - 纯 Rust PDF 生成器（支持 Markdown / 协作文档 / Word DocIR / 表格导出为高质量 PDF，含 CJK 字体子集嵌入）。
- **明确不做（避免陷入无底洞）**：
  - 不做“把任意 PDF 当 Word 一样自由流式重排改字”（如需重排编辑正文，可由 `codaDocs::extract` + Word 导出转为 `.docx` 后再编辑）；
  - 不执行 PDF 内嵌 JavaScript（`/JS`、`/JavaScript` 动作一律物理忽略，防安全风险）；
  - 不实现冷门 XFA 动态脚本表单与 3D/Flash/U3D 多媒体注解。

### 1.2 D3 关键决策（`CDP-D1` ～ `CDP-D9`）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `CDP-D1` | 全栈纯 Rust 零外部 PDF 依赖 | 渲染与读写 100% 由 `codaDocs::pdf` + `codaDocs::render` 完成，**不引入 `pdf.js`、不绑定 C++ PDFium / Poppler / MuPDF**；渲染参考 ISO 32000 与 MIT/Apache-2.0 架构思路（`hayro`/`lopdf`/`pdf-rs`/`krilla`），完全重写 |
| `CDP-D2` | 随机访问懒解析 | 打开大 PDF（如 300 页 80 MB 论文/图纸）只解析尾部 XRef、Trailer、Catalog 与 PageTree 骨架，单页对象与内容流按视口翻页按需解析并缓存 |
| `CDP-D3` | 多线程分块 Tile 光栅化 | 渲染管线先将页面内容流翻译为可缓存的 `DisplayList`，再由 `codaDocs::render` 按可视区域 Tile 并行光栅化；缩放平移时复用已解析的 `DisplayList`，无需重复解释内容流 |
| `CDP-D4` | Incremental Save 优先写回 | 批注、填表、页面旋转、书签与元数据修改默认走 **PDF 增量更新（文件尾追加修改对象 + 新 XRef）**：毫秒级落盘、零重编码原页面图像、保留既有数字签名历史版本；仅在页面物理删除/拆分/瘦身导出时执行对象重写（Full Rewrite） |
| `CDP-D5` | 批注外观流（`/AP`）自动生成 | 所有新增/修改的批注与表单值均由 Rust 生成标准外观流（Normal Appearance `/AP /N`），保证保存后的 PDF 在 Apple Preview、Adobe Reader、Chrome、WPS 中打开样式完全一致 |
| `CDP-D6` | 扫描版检测与 OCR 统一融合 | 复用并下沉 `codaScience` 已有 OCR 能力：当页面无文本流或有效字符极少且被大图覆盖时，前端提示「扫描版 PDF」并支持一键触发 OCR（系统离线 OCR 或多模态分页 OCR），结果可叠加为可选中透明文本层或导出 Markdown |
| `CDP-D7` | 纯 Rust PDF 生成 + 字体子集化 | 自研 `pdf::writer`，支持从 `DisplayList` 写出标准 PDF 1.7（含对象流压缩与 TrueType/CFF **CJK 字体子集化**），使单篇含中文字体的导出 PDF 体积控制在数百 KB 级而非几十 MB |
| `CDP-D8` | 严防恶意 PDF 攻击 | 限制对象间接引用深度（≤ 64 防环）、单流解压上限（64 MiB）与单页操作符上限（防指令炸弹）、禁止执行 `/JS`、`/Launch` 与外部 URI 自动拉取；桌面所有解析渲染强制运行在 `--coda-doc-worker` 512 MiB 硬限隔离进程内 |
| `CDP-D9` | Golden 真实文档视觉回归库驱动开发 | 立项即建真实中文/英文 PDF 样本库（电子合同、税票、双栏论文、财报、扫描件、表单、加密件），用结构化断言与像素对比指标驱动长尾解码器迭代 |

---

## 2. 纯 Rust `codaDocs::pdf` 核心模块架构

### 2.1 目录划分

```text
crates/codaDocs/src/pdf/
├── mod.rs              # PdfSession 实现 DocSession、页面缓存与统一入口
├── syntax.rs           # PDF 词法与对象模型（Null/Bool/Int/Real/Name/String/Array/Dict/Stream/Ref）
├── xref.rs             # 传统 XRef、XRef Stream、Hybrid XRef、ObjStm 与损坏文件线性容错重建
├── security.rs         # 标准加密算法（RC4-40/128、AES-128、AES-256 R5/R6）与用户/所有者权限解密
├── filter.rs           # 流解码管线（Flate + PNG/TIFF Predictor、ASCII85、ASCIIHex、LZW、RunLength、DCT、CCITT、JPX）
├── font.rs             # Type1/TrueType/CFF/Type0 CIDFont、CMap、ToUnicode、标准 14 字体映射
├── color.rs            # DeviceGray/RGB/CMYK、Indexed、Separation、DeviceN、ICCBased 色彩转换
├── content.rs          # Content Stream 解释器 → 输出 DisplayList + 原始 GlyphPosition 流
├── textLayer.rs        # 字形坐标聚类、阅读顺序排序、空格/断行推断、多栏还原与包围盒索引
├── annot.rs            # 标准 PDF 批注解析、创建、编辑与标准外观流（/AP）构造
├── form.rs             # AcroForm 字段树解析（Text/Checkbox/Radio/Choice/Signature 占位）与值写回
├── pageOps.rs          # 页面合并、拆分、提取、旋转、重排、删除、水印、书签大纲修改
├── incremental.rs      # Incremental Save 增量更新写出器与 Full Rewrite 压缩写出器
├── writer.rs           # 纯 Rust PDF 1.7 生成器（DisplayList → PDF）与 TrueType/CFF 字体子集化
└── ocrBridge.rs        # 扫描页判定与外部/系统 OCR 文本层注入接口
```

### 2.2 渲染与文本抽取双输出流水线

PDF 最核心的性能技巧是 **「单次解析，双轨复用」**：

```mermaid
flowchart LR
  raw["PDF 文件 (Seek 随机访问)"] --> xref["xref + filter 按需解单页流"]
  xref --> interp["content.rs 内容流解释器"]
  interp --> dl["页面 DisplayList（缓存）"]
  interp --> glyphs["精确 GlyphPosition 流（缓存）"]
  dl --> tile["codaDocs::render<br/>多线程 SIMD Tile 光栅化"]
  glyphs --> tlayer["textLayer.rs<br/>词/行包围盒 + 全文搜索索引"]
  tile --> img["二进制 Tile 流 → 前端 Canvas"]
  tlayer --> dom["轻量透明选中层 + 搜索高亮"]
```

- **缩放零重解析**：用户双指捏合从 100% 缩放到 250% 时，直接复用内存缓存中的页面 `DisplayList` 重新光栅化可见 Tile，耗时降低 70%+；
- **流解码分期策略**：
  - D3 必达：`FlateDecode`（含 PNG Up/Sub/Average/Paeth 与 TIFF Predictor）、`ASCII85Decode`、`ASCIIHexDecode`、`LZWDecode`、`RunLengthDecode`、`DCTDecode`（JPEG）与基础 `CCITTFaxDecode`（Group 3/4 黑白传真扫描图）；
  - D3.1 补齐：`JPXDecode`（JPEG2000）与 `JBIG2Decode`（黑白高压缩扫描图，均坚持纯 Rust 自研，参考公开 ITU/ISO 标准与 MIT/Apache-2.0 思路）。
- **CJK 字体与编码全覆盖**：
  - 优先解析内嵌字体子集（`FontFile`/`FontFile2`/`FontFile3`）与 `ToUnicode` CMap；
  - 对未嵌入字体的常见中文 PDF（依赖 `Adobe-GB1` / `Adobe-CNS1` / `Adobe-Japan1` / `Adobe-Korea1` 预定义 CMap），内置紧凑压缩的 CID 映射表并路由到 `codaDocs::text::FontProvider` 的系统 CJK 字体，杜绝中文发票/合同乱码或空白。

### 2.3 增量保存（Incremental Save）与页面编辑

- **批注/填表/旋转/书签（默认增量写回）**：
  1. 读取原文件字节（不修改原文件前段一个字节），分配递增 `objNum`；
  2. 为修改过的页面字典写入更新的 `/Annots` 数组，为每条新增/修改的批注对象生成字典与 `/AP` 外观流，为填写的 AcroForm 字段更新 `/V` 与 `/AP`；
  3. 依据原文件类型追加新的 XRef 表或 XRef 流（带 `/Prev` 指向旧 XRef）及新 `%%EOF`；
  4. 经 `SafeDocWriter`（SHA-256 CAS + 首次备份 + `WriteMode::Atomic`）落盘。
- **页面合并、拆分、重排与物理删除（`pageOps.rs`）**：
  - 跨文件合并时执行对象编号重映射（Remap）与资源字典防冲突合并，丢弃未引用的孤儿对象（垃圾回收），支持按页码范围拆分为多个新 PDF（强制 `WriteMode::Exclusive`）。

### 2.4 纯 Rust PDF 生成器与字体子集化（`writer.rs`）

- 接收统一 `DisplayList` 序列（可由 Word `pageLayout`、Excel 打印分页、PPT `SlideIR` 或 Markdown/协作空间文档渲染管线生成）；
- **字体子集化**：统计文档实际用到的 `GlyphId` 集合，对 TrueType（`glyf`/`loca`/`hmtx`/`cmap`/`head`/`hhea`/`maxp`/`post`/`OS/2`）或 CFF 字体裁剪为最小子集并生成 `ToUnicode` CMap，内嵌进输出 PDF，实现跨平台 100% 精准复现且体积极小。

---

## 3. PDF 协议扩展与增量 Patch 清单

### 3.1 读取接口（`POST /api/docs/readRange` & `GET /api/docs/tile`）

- `pdfPageMeta`：返回各页物理尺寸（pt）、旋转角度、是否为疑似扫描页、书签大纲树与表单字段列表；
- `pdfTextLayer`：返回指定页的字符/词/行归一化坐标框（0–1 相对坐标，缩放无关）、文本内容与链接区域（内跳页码 / 外链 URI）；
- `pdfAnnotations`：返回指定页已有批注列表（用于高亮与点选编辑）；
- `GET /api/docs/tile`：先返回 0.5x 低清整页预览图（毫秒出图防白屏），再并行下发当前视口 1x–4x 高清分块 Tile。

### 3.2 PDF Patch 操作清单（`POST /api/docs/patch`）

| `op` 类型 | 参数 | 写回策略 |
| --- | --- | --- |
| `pdf.annotAdd` | `page`、`kind`（`highlight`/`underline`/`strikeout`/`ink`/`freeText`/`rect`/`ellipse`/`line`/`stamp`/`note`）、`quads`/`points`/`rect`、`color`、`opacity`、`content`、`imageAsset?` | Incremental Save + 自动生成 `/AP` |
| `pdf.annotUpdate` / `annotDelete` | `page`、`annotId`、`patch?` | Incremental Save |
| `pdf.formFill` | `fields: [{ fieldId, value }]`、`flatten?: boolean` | Incremental Save（`flatten` 时重绘为静态内容流） |
| `pdf.pageRotate` | `pages: [u32]`、`deltaDegrees`（90/180/270） | Incremental Save |
| `pdf.pageReorder` / `pageDelete` | `newOrder: [u32]` / `pages: [u32]` | Incremental Save（逻辑移除）或 Full Rewrite（彻底清理字节） |
| `pdf.pageMerge` / `pageSplit` | 源文件路径数组与页码区间、输出路径 | Full Rewrite（`WriteMode::Exclusive` 新建目标文件） |
| `pdf.watermark` | `text` 或图片、`opacity`、`angle`、`pages` | Incremental Save |
| `pdf.outlineUpdate` / `metaUpdate` | 书签树或标题/作者/关键词 | Incremental Save |

---

## 4. 共享前端 PDF 阅读与批注编辑器（五端统一）

### 4.1 组件架构（`packages/docEditors/src/pdf/`）

- `pdfViewer.vue`：主容器，接入 `@coda/doc-editors/core` 统一手势视口核；
- `pdfPageCanvas.vue`：单页双层渲染组件：
  - 底层 Canvas：先画低清整页缓存占位，高清 Tile 到达后无闪烁覆盖合成；
  - 透明文本层：按 `pdfTextLayer` 归一化坐标定位透明 `<span>`，支持原生划词选中复制、跨行选择与全文搜索命中黄/橙色高亮；
  - 交互批注与表单层：SVG/DOM 叠加层，支持直接划词高亮/下划线、自由手绘墨迹（平滑贝塞尔拟合）、点击插入便签/文本框/图片电子签章、直接填写 AcroForm 表单控件；
- `pdfSidebar.vue`：缩略图（支持拖拽重排、旋转、多选删除/提取拆分）、目录大纲树、批注审阅列表；
- **五端自适应**：
  - 桌面端：顶栏缩放/适应宽/双页对开/搜索/批注工具组 + 左侧缩略图/大纲抽屉；
  - 移动端（Android / iOS）：全屏沉浸阅读 + 双指流畅捏合缩放 + 单击呼出/隐藏底栏（大纲、搜索、批注模式、页面管理）+ Apple Pencil / 手指压感流畅墨迹书写。

### 4.2 薄扩展注册（`packages/ext/pdf/`）

- 扩展 ID：`ext-pdf`，声明支持后缀：`["pdf"]`；懒加载 `@coda/doc-editors/pdf`。

---

## 5. 全仓集成清单

1. **Work 文件面板（`/workbench`）**：双击 `.pdf` 原生高速预览、搜索、批注、填表、页面重排/拆分/合并并自动保存；
2. **Work 协作空间（`/workspace`）**：
   - 在线文档新增「导出为 PDF」（走纯 Rust `codaDocs::pdf::writer`）；
   - 协作空间 PDF 附件直接弹窗内联阅读（替代原本下载后再切外部软件）；
3. **Coda for Science（`/science`）**：
   - 文献阅读器直接复用 `@coda/doc-editors/pdf`（保留划词「插入文稿并附 `[@citeKey, p. N]`」与批注回调）；
   - 文献入库文本层读取与分页无头转图全面切入 `codaDocs::pdf` + `codaDocs::render`，彻底统一 Win/Mac/Linux 三端体验并消除外部栅格化工具依赖；
4. **Coda Bot 对话（桌面 + 移动）**：点击对话中的 `.pdf` 链接或附件直开内联预览抽屉；
5. **原生 Agent 工具（`documents` 工具组）**：
   - `docPdfInspect`（页数、尺寸、书签目录、加密与扫描页检测、表单字段列表）；
   - `docPdfRead`（按页码区间读取文本层；对扫描页可触发提示或协同 OCR）；
   - `docPdfRenderPage`（输出指定页 PNG 供多模态模型直接看图审阅）；
   - `docPdfEdit`（页面合并/拆分/旋转/提取、写入标准批注/高亮、填写表单、加水印）；
   - `docPdfCreate`（从 Markdown / Word / 表格直接生成标准 PDF）。

---

## 6. Golden 视觉回归测试库、性能基准与演进路线

### 6.1 Golden 回归测试库建设（D3 首要质量保障）

建立 `crates/codaDocs/tests/pdfCorpus/` 自动化回归框架（仓库内放合成最小标准用例 + 维护者私有真实样本集经环境变量路径加载，遵守公开仓边界）：
- **覆盖维度（≥ 100 份真实样本）**：中文电子合同与公章图、增值税电子发票（非嵌入 CID 字体）、arXiv/IEEE 双栏数学公式论文、上市公司财报（复杂表格与图表）、政府/企业 AcroForm 填报表、扫描版灰度/黑白传真件、增量修改多版本 PDF、轻微损坏 XRef 的“脏”PDF、RC4/AES 加密 PDF；
- **回归指标**：
  - 解析崩溃率 = **0%**（任何畸形文件只能返回结构化 `DocError`，绝不 panic 或 OOM）；
  - 文本抽取完整率 ≥ **98%**；
  - 像素 SSIM 相似度（与参考渲染基准对比）电子版核心样本 ≥ **0.98**；
  - 批注与填表增量保存后，在 Adobe Reader / Apple Preview / Chrome 核验零警告、外观流一致、原内容零偏移。

### 6.2 性能基准与后续专项优化

- **D3 达标基准**：10 MB 100 页 PDF 首屏可见 ≤ 300 ms（桌面）/ ≤ 600 ms（移动）；单页 1080p Tile 光栅化 ≤ 40 ms（桌面多线程）/ ≤ 90 ms（移动）；批注增量保存 ≤ 30 ms；
- **后续专项优化方向**：
  - 补全 `JPXDecode`（JPEG2000）与 `JBIG2Decode` 纯 Rust 解码器覆盖全部老旧扫描归档件；
  - 补齐高级 PDF Shading（Type 4–7 网格渐变）、Overprint 叠印与 ICC 色彩配置文件（CMS）精确映射；
  - PDF/A 归档合规导出与电子数字签名（PAdES / PKCS#7）验签展示支持。
