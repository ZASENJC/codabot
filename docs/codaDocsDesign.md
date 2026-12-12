# Coda 通用原生文档引擎（`codaDocs`）立项与架构总纲

> 状态（2026-12-12）：D0a（读取修复）、D0b（画布内置 `fileNode` 与文档拖放）、D0c（`coda-core` 流式原子写入、`container`/`ooxml`/`sandbox`/`session`、`/api/docs/*` 会话骨架与 `@coda/doc-editors` 底座）、**D1（文字与 2D 渲染底座、原生 PDF 查看、Science OCR 零外部 CLI 栅格化、`ext-pdf` 与全仓 PDF 预览）**、**D2（原生 Word 引擎 `codaDocs::word`、Science 文稿引擎下沉、`/api/docs/{create,export}`、Agent `documents` 读写与修订工具、`@coda/doc-editors/word`、`ext-word` 与协作空间 `.docx` 导入导出）**、**D3（原生 Excel 紧凑网格、100 个 P0 函数自研增量公式引擎、按行局部写回、`EXVP` 视口二进制帧、`@coda/doc-editors/{excel,viewer/excel}` HiDPI Canvas 编辑器与只读预览、`ext-excel` 与协作空间调研 `.xlsx` 导入导出）**、**D4（原生 PDF 增量编辑、10 类批注外观流、AcroForm 填表与拍平、页面组织与跨文件提取/合并/拆分、数字签名与 DocMDP 检测、基于 `krilla 0.8.2` 的 Markdown/Word/Excel/协作空间原生 PDF 生成、`@coda/doc-editors/pdf` 编辑器套件、`ext-pdf` 升级与 Agent PDF 工具）** 与 **D5（原生 PPT 引擎 `codaDocs::ppt`、四级继承、187 种 ECMA-376 数据驱动预设几何、SmartArt `drawingN.xml` 与复杂对象保留、局部写回、2D 光栅化与 `krilla` PDF 导出、4 主题 × 8 版式模板化生成与溢出续页拆分、`@coda/doc-editors/{ppt,viewer/ppt}` 编辑器/只读查看器/全屏激光笔放映、`ext-ppt` 与全仓集成）** 均已实现（待三端实机 GUI 验收）。本文档为系列总纲，配套 5 份子设计文档：[`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md)（D0a 读取修复、D0b 画布 `fileNode` 基础版、D0c 会话与写回骨架，以及随 D1 建立的文字与渲染底座）、[`codaDocsPdfDesign.md`](./codaDocsPdfDesign.md)（D1 PDF 查看、D4 PDF 编辑与生成）、[`codaDocsWordDesign.md`](./codaDocsWordDesign.md)（D2 Word）、[`codaDocsExcelDesign.md`](./codaDocsExcelDesign.md)（D3 Excel）、[`codaDocsPptDesign.md`](./codaDocsPptDesign.md)（D5 PPT）。
> 权威边界：全仓硬性红线服从 [`AGENTS.md`](../AGENTS.md)；客户端单 Rust 宿主、C1–C4 跨语言契约、锁与原生工具规范服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)；产品系列归属与独立 App 构建档边界服从 [`docs/productFamily.md`](./productFamily.md) 第 1–6 节；视觉与交互服从 [`docs/designSystem.md`](./designSystem.md)。

---

## 1. 立项背景、目标与核心决策

### 1.1 现状缺口（2026-12-11 对照源码核实）

1. **读取链路断层（线上缺陷，D0a 已修复）**：附件提示词（[`desktop/inputs.rs`](../crates/codaRuntime/src/desktop/inputs.rs)）告诉模型「Office、OpenDocument、RTF、EPUB、CSV 与 PDF 会解析成 Markdown」，但原原生文件工具 `files.read`（[`files/mod.rs`](../crates/codaRuntime/src/files/mod.rs)）只识别图片，其余一律按 UTF-8 宽松解码分页，模型读聊天附件里的 PDF / Office 只能拿到乱码；原协作空间 `workspaceAttachmentRead`（[`codaWork/src/tools.rs`](../crates/codaWork/src/tools.rs)）对二进制附件只回元数据。原有隔离抽取 `docExtract.rs`（D0a 已迁至 [`crates/codaDocs/src/extract/`](../crates/codaDocs/src/extract/mod.rs)）此前只接在 `/api/ai/generate` 与 Science 文稿路由。
2. **Science 重复建设且绕过隔离**：[`manuscriptFormat.rs`](../crates/codaScience/src/manuscriptFormat.rs)（4881 行）单独维护 DOCX / ODT / RTF / 修订写回；Science 的 PDF 检测、文本层与 DOI 抽取（[`ocr.rs`](../crates/codaScience/src/ocr.rs)、[`sources/openalex.rs`](../crates/codaScience/src/sources/openalex.rs)）以及 `.doc` 抽取在宿主进程内直接调用 `lopdf` / `pdf-inspector` / `anydoc`，只有 `catch_unwind`、没有内存上限——而 `docExtract.rs` 引入子进程正是为了防这些库对多层 FlateDecode 的无上限解压。
3. **PDF 查看与栅格化跨平台不齐**：Science 阅读器用 `<iframe>` 交给 WebView 自带的 PDF 查看器（[`paperInspector.vue`](../packages/science/src/workspace/rightInspector/paperInspector.vue)），WebView2（Windows）与 WKWebView（macOS）可用，Linux WebKitGTK 没有内置查看器；OCR 用的页面栅格化依赖 PATH 中的 `pdftoppm` / `mutool` 或 macOS PDFKit 辅助程序（[`ocr.rs`](../crates/codaScience/src/ocr.rs)），Windows / Linux 未装这些工具时既不能 OCR，也不能把页面给模型看。
4. **Work 缺少文档能力**：文件面板（`packages/ext/*`）只有图片、Markdown、音视频与纯文本；画布拖放拒绝 Office / PDF 且无 `fileNode`；协作空间在线文档不支持 Word / PDF 导入导出，调研表只有 `.csv`。

### 1.2 目标

建设底层原生文档引擎 `crates/codaDocs`（Cargo 包名 `coda-docs`）与共享前端包 `packages/docEditors`（`@coda/doc-editors`）：

- **能力归属**：交互式预览、编辑、画布节点与协作空间导入导出归入 **Coda for Work**（独立安装 `Coda for Work` 与作为模块装入 `Coda Bot` 均可完整使用）；
- **底层通用**：引擎作为基础能力层独立 crate，为 Coda Bot、Coda for Work、Coda for Science、Coda Harness 提供一致的解析、渲染、编辑、导出与 Agent 工具底座；
- **平台范围**：v1 只交付桌面三端（Windows x64 / macOS arm64 / Linux x64）；核心代码保持可移植，移动端（Android / iOS）在移动端开发推进时另行适配（§9）。

### 1.3 已定立项决策（`CD-D1` ～ `CD-D13`）

| 编号 | 议题 | 决定 | 落实位置 |
| --- | --- | --- | --- |
| `CD-D1` | Rust 模块层级与独立 Work 可用性 | 新建基础能力层独立 crate **`crates/codaDocs`**（`coda-docs`），只依赖 `coda-core`，不依赖任何产品 crate；独立 `Coda for Work`（`product-work`）链接完整档，可脱离 Coda Bot 独立运行；Coda Bot、Science、Harness 按 Cargo feature 按需链接 | §2 |
| `CD-D2` | 依赖边界（2026-12-11 修订） | **纯 Rust + 许可白名单依赖 + 接口隔离**：许可白名单内、零 C/C++ 的成熟 crate 可直接依赖（含 PDF 渲染、字形整形、2D 光栅化、公式计算等整块能力）；每个外部引擎包在 `codaDocs` 内部 trait 之后、可替换，必要时 fork 后以固定提交依赖（先例：codacli）；自研集中在开源没有现成实现的差异化部分：OOXML 局部写回、会话与协议、隔离与防损写回、IR 与编辑器、Agent 工具 | §3 |
| `CD-D3` | 许可与代码来源红线 | 依赖与参考只限 MIT、Apache-2.0、BSD-2/3-Clause、ISC、Zlib、Unicode-3.0；OFL-1.1 只用于字体文件；严禁依赖、阅读、借鉴或搬运 GPL / AGPL / LGPL / 专有协议代码；`codaDocs` 新增依赖须零 C/C++ 构建（经 `coda-core` 间接带入的 `ring` 为既有例外） | §3.2 |
| `CD-D4` | 平台范围（2026-12-11 修订） | v1 只交付桌面三端；核心引擎、协议与前端包不写桌面专属假设（平台差异只在执行器与字体发现适配层），移动端后续适配 | §2.2、§9 |
| `CD-D5` | 共享前端包形态 | `@coda/doc-editors` 拆为宿主自带的只读 `viewer` 与随 Work 模块下发的编辑器子入口；`packages/ext/{word,excel,pdf,ppt}` 只做薄扩展壳；宿主能力（传输、视口信号、TipTap、输入法处理）经注入的 `DocHost` 取得 | §5 |
| `CD-D6` | 性能策略 | 按需条目解压 + 未改条目原样拷贝 + 按块 / 按行局部写回 + 流式单遍写盘 + 紧凑单元格存储 + 多线程 Tile + 二进制传输；桌面时延与内存预算见 §7.3 | §7.3 |
| `CD-D7` | 编辑与保存模型 | 编辑操作只改内存会话（带递增的 `sessionVersion`）；保存（防抖自动保存或显式保存）才在写锁内对磁盘版本做 SHA-256 CAS，经 `coda-core` 新增的流式原子写入落盘；PDF 增量保存走 `WriteMode::Append`；首次覆写前按路径哈希保存原件备份，不自动淘汰 | §7.2 |
| `CD-D8` | 隔离执行 | 桌面所有不可信解析与渲染在受监督子进程中执行：一次性抽取沿用现有抽取子进程；可编辑会话一个会话一个子进程（常驻 ≤ 4，合计堆用量超过 1 GiB 时挂起最久未用的会话），宿主保留会话元信息与未保存操作日志，子进程崩溃只影响该文档并自动重开、重放；超时改为按请求的心跳看门狗 | §7.1、[`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §3.4 |
| `CD-D9` | 单一写者与 Agent 协同 | 同一文件同一时刻只有一个会话、一个写者；Agent 文档工具同样经 `DocSessionManager`，文件已在界面打开时改动直接进入该会话（Word 可呈现为修订）；沿用现有「正在打开的文档」写保护；会话变化经事件推送通知前端 | §6、[`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §3.3 |
| `CD-D10` | PDF 与 PPT 的 v1 边界 | PDF：高保真查看 + 文本层 / 搜索 + 页面、书签、批注、表单增量编辑 + 生成；不做流式改字、不执行脚本、**不提供脱敏**。PPT：四级继承 + 文本 / 图片 / 形状 / 表格 / 备注 / 页序编辑 + 复杂对象原样保留 + 模板化生成 | [`codaDocsPdfDesign.md`](./codaDocsPdfDesign.md)、[`codaDocsPptDesign.md`](./codaDocsPptDesign.md) |
| `CD-D11` | 工具化与读取修复 | D0a 先修 `files.read` 与 `workspaceAttachmentRead` 并改正提示词与工具说明；原生文档工具收敛为 `docInspect` / `docRead` / `docRender` / `docEdit` / `docCreate` / `docProposeChanges` 六个，格式差异放进参数 | §6 |
| `CD-D12` | 分期（2026-12-11 修订） | 按「读 → 看 → 改 → 生成」横切：D0a 读取修复 → D0b 画布 `fileNode` 基础版 → D0c 会话与写回骨架 → D1 PDF 查看 → D2 Word → D3 Excel → D4 PDF 编辑与生成 → D5 PPT；文字与渲染底座随 D1 建立，不放进 D0 | §8 |
| `CD-D13` | 测试与验证（2026-12-11 定） | 遵循 `AGENTS.md`「测试与检查边界」：仓库内不新增测试模块、测试依赖、基准、样本或 fixture；样本回归、模糊测试与性能基准放在维护者受控环境的仓库外验证工程，以 path 依赖引用 `crates/codaDocs`；仓库内只跑现有检查与手动验证 | §10 |

---

## 2. 模块边界、单向依赖与构建档

### 2.1 客户端 Rust 单向依赖图

`crates/codaDocs` 位于基础能力层，遵守 `docs/developerWhitepaper.md` §2.2 的单向依赖红线：下层不得反向依赖上层，产品 crate 之间互不依赖。

```mermaid
flowchart TB
  subgraph foundation["基础能力层"]
    contracts["coda-contracts"]
    core["coda-core<br/>(storage · lease · supervisor · path)"]
    docs["coda-docs（新建）<br/>extract · container · ooxml · session · sandbox<br/>text · render · pdf · word · excel · ppt"]
  end

  subgraph products["产品专属层（按 Cargo feature 裁剪，互不依赖）"]
    work["coda-work<br/>(协作空间导入导出 · 附件读取)"]
    science["coda-science<br/>(文稿账本 · 文献索引 · OCR 编排)"]
    harness["coda-harness"]
  end

  subgraph runtime["宿主组装层"]
    rt["coda-runtime<br/>(files.read · /api/docs/* · /api/ai/generate · 文档工具组 · MCP)"]
    shell["apps/desktop/shell<br/>(组合根 + 抽取 / 会话子进程入口)"]
  end

  core --> contracts
  docs --> core
  work --> core & contracts & docs
  science --> core & contracts & docs
  harness --> core
  rt --> core & contracts & docs & work & science & harness
  shell --> rt & core & docs
```

关键边界说明：
- **独立 `Coda for Work` App 可完整独立运行**：`apps/desktop/shell` 以 `--no-default-features --features product-work` 构建时，链接 `coda-core` + `coda-docs`（完整能力）+ `coda-work` + `coda-runtime/work`，不依赖 `coda-science`、`coda-harness` 或 Coda Bot 闲聊本体。
- **Coda Bot 内模块三态门控（与 Work 联动）**：
  - `Workbench::Missing`（未下载或已删除 Work 模块）：不加载 Work 文件面板与编辑器子入口；宿主自带的只读 `viewer`（聊天附件、Agent 产物预览）与后端能力（`files.read`、`/api/ai/generate`、文档只读工具、Science / Harness 文档能力）照常可用。
  - `Workbench::Background`（已下载 Work 但关闭界面开关）：隐藏 `/work`、`/workbench`、`/workspace` 入口；后台文档读写、协作空间导出与 MCP 工具照常可用。
  - `Workbench::Enabled`：Work 文件面板、画布 `fileNode`、协作空间附件预览与导入导出、全仓内联预览与编辑完整开放。
- **与线上 Web（`apps/lite` / `--mode web`）隔离**：沿用 `AGENTS.md` M7 红线，线上 Web 不打包 `@coda/workbench` 与 `@coda/doc-editors`。

### 2.2 Cargo feature 与构建档

`crates/codaDocs/Cargo.toml` 按能力域拆分 feature，精简构建档不链接用不到的渲染与编辑能力：

- `read`（默认最小集，D0a）：`extract`（21 种文档格式及 OOXML 模板的流式文本 / Markdown 抽取，`anydoc` 后端）与一次性抽取子进程协议。
- `ooxml`（D0c）：`container` + OPC / 字节区间局部写回 / 主题。
- `session`（D0c）：会话管理、操作日志、事件与安全写回。
- `render`（D1）：`text`（字体发现与整形）+ `Rasterizer` 与 Tile 调度。
- `pdf`：`render` + PDF 后端（D1 查看，D4 编辑与生成）。
- `word`（D2）：`ooxml` + `session` + Word。
- `excel`（D3）：`ooxml` + `session` + 表格与公式。
- `ppt`（D5）：`ooxml` + `session` + `render` + PPT。
- `desktopWorker`：桌面受监督子进程（抽取子进程与会话子进程），只在桌面三端开启。
- `full`：`read` + `word` + `excel` + `pdf` + `ppt`。

| 构建档 | 目标三元组 | 链接的 `coda-docs` feature | 执行隔离 | 前端承载 |
| --- | --- | --- | --- | --- |
| **桌面 `product-bot`** | Win x64 / macOS arm64 / Linux x64 | `full` + `desktopWorker` | 受监督子进程 | 宿主自带 `viewer`；编辑器子入口与 `packages/ext/*` 随 Work 模块 |
| **独立 `product-work`** | 同上 | `full` + `desktopWorker` | 受监督子进程 | `@coda/workbench` + `viewer` + 编辑器子入口 + `packages/ext/*` |
| **独立 `product-science`** | 同上 | `read` + `word` + `pdf` + `desktopWorker` | 受监督子进程 | `@coda/science` 经 `DocHost` 复用 Word / PDF |
| **独立 `product-harness`** | 同上 | `read` + `desktopWorker` | 受监督子进程 | 只读抽取供编程 Agent |
| **Android / iOS** | — | v1 不链接 | — | 后续适配（§9） |

---

## 3. 依赖边界与许可

### 3.1 自研与依赖分工

「spike」指对应阶段开工前的选型验证：样本通过率、首屏时延、内存、二进制体积增量与传递依赖是否零 C。结论写回对应子文档后再开工；未通过的项改走备选或自研，对外接口不变。

| 能力 | 方案 | 状态 | 内部接口 |
| --- | --- | --- | --- |
| ZIP / ZIP64 读取与未改条目原样拷贝 | `zip`（MIT，`raw_copy_file` 原样拷贝压缩流）+ 自研安全预检 | 已在依赖树（9.9） | `container::ZipPackage` |
| OLE2 / CFBF | `cfb`（MIT） | 已在依赖树 | `container::Cfbf` |
| XML 流式扫描 | `quick-xml`（MIT） | 已在依赖树 | — |
| 文本抽取（D0a 起，长期兜底） | `anydoc`（MIT），经抽取子进程调用 | 已在依赖树 | `extract::Extractor` |
| PDF 解析与渲染（含 JPEG 2000、JBIG2、CCITT） | `hayro 0.10`（`hayro` / `hayro-interpret` / `hayro-syntax` / `hayro-cmap`，MIT / Apache-2.0，纯 Rust 零 C 依赖） | D1 已落地 | `pdf::PdfBackend` |
| PDF 增量写回与整份重写 | `lopdf 0.45`（MIT，`IncrementalDocument` + `TailCaptureWriter` + `LoadOptions::with_password`）+ `ScopedFiles::appendWithCas` | D4 已落地 | `pdf::incremental` / `pdf::rewrite` |
| PDF 生成与字体子集化 | `krilla 0.8.2`（MIT / Apache-2.0，`raster-images`，纯 Rust 零 C 依赖）+ `codaDocs::text` 排版 | D4 已落地 | `pdf::writer` |
| 2D 光栅化 | `vello_cpu 0.4` + `kurbo 0.13`（MIT / Apache-2.0，纯 Rust 零 C 依赖） | D1 已落地 | `render::Rasterizer` |
| 字体解析与字形整形 | `skrifa`（MIT / Apache-2.0）+ `harfrust`（MIT，HarfBuzz 官方 Rust 移植） | D1 已落地 | `text::Shaper` |
| 系统字体发现 | `fontdb`（MIT，仅启 `std`/`fs`，不链 fontconfig）+ 跨平台目录扫描与别名/CJK 回退表 | D1 已落地 | `text::FontProvider` |
| 断行与双向文本 | `unicode-linebreak`（Apache-2.0）、`unicode-bidi` + 自研 CJK 避头尾与标点挤压 | D1 已落地 | `text::layout` |
| 公式计算 | D3 前 spike 排除 `ironcalc_base 0.9.1`（全表全量重算、缺少中文格式与未支持缓存保护）；自研依赖图 + 100 个 P0 函数增量公式引擎 | D3 已落地 | `formula::FormulaBackend` |
| 旧表格格式只读（xls / xlsb / ods） | `calamine 0.40`（MIT，纯 Rust 零 C 依赖） | D3 已落地 | `excel::legacyReader` |
| 新建 xlsx | `rust_xlsxwriter 0.105`（MIT / Apache-2.0，`constant_memory` 纯 Rust 零 C 依赖） | D3 已落地 | `excel::xlsxWriter` |
| 图片解码与 Tile 编码（PNG / JPEG） | `image`（只启纯 Rust 编解码） | 已在依赖树 | — |
| **自研** | OOXML 字节区间局部写回与跨块结构检查、会话与操作日志、`/api/docs/*` 协议、隔离执行与安全写回、DocIR / 表格网格 / SlideIR、编辑器、PDF 文本层 / 批注外观流 / 表单写回、PPT 继承与模板生成、Agent 工具 | — | — |

### 3.2 许可与引入检查

- **许可白名单**（依赖与参考）：MIT、Apache-2.0、BSD-2-Clause、BSD-3-Clause、ISC、Zlib、Unicode-3.0；OFL-1.1 只用于字体文件（如按需下载的 CJK 兜底字体或度量等价字体）。官方规范（ECMA-376、ISO 32000-1/2、MS-CFB / MS-XLS / MS-DOC / MS-PPT、Unicode UAX #9 / #14）可直接参考。
- **禁区**：严禁依赖、阅读、借鉴或搬运 GPL / AGPL / LGPL / 专有协议项目的源码（如 LibreOffice、MuPDF、Ghostscript、Poppler、PPTist）；主路径不调用外部 CLI（`soffice`、`pdftoppm`、`mutool`、`python`）；前端不引入重型黑盒办公引擎（`pdf.js`、Univer、OnlyOffice、SheetJS、Mammoth）。
- **零 C/C++ 构建**：`codaDocs` 新增依赖不得带入 `*-sys` crate 或 `cc` 构建脚本；引入前用 `cargo tree -p coda-docs -e normal,build` 核对，除经 `coda-core` 带入的 `ring` 外不得出现新的 C 构建路径（做法同 `coda-harness` 要求 `cargo tree -i aws-lc-sys` 为空）。
- **版本固定**：随根 `Cargo.lock` 与 `--locked`；fork 的依赖以固定提交引用，并在 `crates/codaDocs/readme.md` 写明原因与回到上游的条件。

---

## 4. 统一协议与前端传输

### 4.1 路由族 `/api/docs/*`

在 `crates/codaRuntime/src/routes/docs/` 实现，登记进 `Route::lookup` 与 `packages/contracts/frontendApi.json`；移动端白名单在后续移动端适配时再评估（§9）。

| 方法与路径 | 用途 | 响应形态 | 守卫与锁 | 首个阶段 |
| --- | --- | --- | --- | --- |
| `POST /api/docs/open` | 打开文档（同一文件复用已有会话），返回 `sessionId`、格式、能力矩阵、元信息、磁盘 `revision`、`sessionVersion` 与 Tile 尺寸 | JSON | `guard::devicePolicy` + `resolveWorkspace` + `pairedGuard` + `LockKind::Read` | D0c |
| `POST /api/docs/close` | 释放会话引用（有未保存改动时需确认） | JSON | 会话归属校验 | D0c |
| `POST /api/docs/readRange` | 视口切片（Word 段落块 / Excel 行列视口 / PDF 文本层 / PPT 指定页 SlideIR） | JSON 或紧凑二进制帧 | 会话归属校验 | D0c |
| `GET /api/docs/tile` | 光栅 Tile 或缩略图（`sessionId`、`page`、`zoom`、`dpr`、`tileX`、`tileY`、`format`） | 二进制（RGBA / PNG / JPEG，`Cache-Control: private, no-store`） | 会话归属校验 + `X-Content-Type-Options: nosniff` | D1 |
| `GET /api/docs/asset` | 文档内嵌媒体 | 二进制（拒绝 SVG / HTML） | 会话归属校验 + `nosniff` | D0c |
| `POST /api/docs/patch` | 提交编辑操作：只改内存会话，带 `sessionVersion`，返回新 `sessionVersion` 与受影响区域 | JSON | 会话归属校验 + 写者校验 | D0c |
| `POST /api/docs/save` | 保存：写锁内对磁盘 `revision` 做 CAS，流式原子写入（PDF 为追加），首次原件备份 | JSON（新 `revision`） | `Leases::assertWrite` + `WriteQueue(LockKind::Write)` | D0c |
| `GET /api/docs/events` | 会话事件推送：内容变化（标明来自人或 Agent）、保存完成、外部修改、重算结果、子进程丢失与恢复 | NDJSON 事件流（单连接多路复用全部会话） | 会话归属校验 | D0c |
| `POST /api/docs/search` | 文档内全文 / 正则检索，返回页码 / 单元格 / 段落位置与高亮框 | JSON | 会话归属校验 | D1 |
| `POST /api/docs/create` | 从零新建 `.docx` / `.xlsx` / `.pdf` / `.pptx`（`WriteMode::Exclusive`） | JSON | `Leases::assertWrite` + 写锁 | D2 |
| `POST /api/docs/export` | 跨格式导出（DocIR / Markdown → `.docx`、表格 → `.xlsx` / `.csv`、文档 → `.pdf`、Word 修订版） | JSON 或二进制下载流 | `resolveWorkspace` + 目标路径写锁 | D2 |

**错误码**遵循白皮书 §2.5，统一 `{ code, data, message }` 信封，不新增 413 / 422：
- `400`：损坏、不支持或超出大小上限（`data` 带细分原因）；
- `403`：越权或加密受限；
- `404`：文件或会话不存在；
- `409`：`ESTALE`（磁盘版本冲突）、`leaseLost`（工程租约被他端持有）、`EBUSY`（写锁冲突）、`LOSSY_ROUNDTRIP_BLOCKED`（存在不可无损特性，沿用 Science 现有错误码，需确认另存）、`SESSION_VERSION`（编辑序号不连续，前端需重新同步）；
- `503`：子进程不可用（会话恢复中时带 `retryAfterMs`），对外文案统一为「服务暂时不可用，请稍后再试」。

### 4.2 传输层约定

- **二进制优先**：Tile 与内嵌媒体一律走二进制流，前端 `createImageBitmap` 绘制，不把大体积 Base64 塞进 JSON；Excel 视口切片统一走紧凑二进制帧（[`codaDocsExcelDesign.md`](./codaDocsExcelDesign.md) §4），Agent 工具读取用 JSON。
- **Tile 编码**：本机直连返回原始 RGBA 或 PNG；照片类 Tile 用 JPEG。仓库在用的纯 Rust WebP 编码器（`image-webp`）只支持无损，不规划有损 WebP。
- **`DocTransport` 只有一种实现**：`createHttpDocTransport` 走本机回环 HTTP；将来移动端经接力或本机回环同样走 HTTP（§9），不经 Tauri Command。

---

## 5. 共享前端包 `@coda/doc-editors` 与全仓复用

新建共享前端包 `packages/docEditors`（npm 包名 `@coda/doc-editors`，遵循 `AGENTS.md` 小驼峰命名与 `.vue` 区块顺序），各子入口按需动态 `import()`：

```text
packages/docEditors/
├── src/
│   ├── index.ts      # 公开类型、DocTransport / DocHost 契约与按需加载函数
│   ├── core/         # 视口手势核、Tile 画布、键盘与输入法处理
│   ├── viewer/       # 只读查看：PDF / PPT 页图、Excel 只读网格、Word 只读流式视图（宿主自带）
│   ├── word/         # Word 编辑器（随 Work 模块）
│   ├── excel/        # Excel 编辑器（随 Work 模块）
│   ├── pdf/          # PDF 批注、表单与页面管理（随 Work 模块）
│   └── ppt/          # PPT 编辑画布与放映（随 Work 模块）
└── readme.md
```

打包与宿主注入：
- **`viewer` 由宿主 `apps/desktop/web` 懒加载**，Bot 聊天、协作空间附件与 Science 阅读器共用；编辑器子入口随 Work 模块包下发。Work、Science 模块包经 `moduleBundleInstalled.ts` 的全局桥共享宿主那份 `@coda/doc-editors`，不在各模块包里重复打包。
- **`DocHost` 注入**：`transport`、视口信号（宿主 `lib/viewport.ts` 的 `narrowScreen` / `touchInput` / `keyboardOpen`）、TipTap 加载函数（不依赖 `@coda/workbench` 设置的全局 `codaTiptapHost`，Work 未安装时 Science 也能用）、i18n 与主题 Token；包内不导入 `apps/*`。
- **输入法**：宿主全局 `imeEnter` 守卫只拦回车；Excel 单元格输入与 PPT 就地改字在组合输入期间，方向键、Tab 与回车都不能触发跳格或提交（以 `isComposing` 与 `compositionstart/end` 判断）。

全仓消费场景：

| 消费模块 | 复用方式 | 首个阶段 |
| --- | --- | --- |
| **Coda Bot 对话** | 对话文件链接 / 附件卡片内联呼出 `viewer` 抽屉（保留「用系统默认应用打开」）；Agent `files.read` 走 `coda-docs` 抽取 | D0a（读取）、D1 起逐格式预览 |
| **Work 文件面板（`/workbench`）** | `packages/ext/{pdf,word,excel,ppt}` 按后缀挂载 `viewer` 或编辑器，支持 Dockview 分屏、自动保存与冲突提示 | D1 起逐格式 |
| **Work 画布（`/workbench`）** | D0b 内置 `fileNode` 并放开四类文档拖放，各格式缩略图随对应阶段补齐 | D0b |
| **Work 协作空间（`/workspace`）** | 附件弹窗内联预览；在线文档 `.docx` / `.pdf` 导入导出；调研表 `.xlsx` 导入导出 | D1 起 |
| **Coda for Science（`/science`）** | 阅读器换用 `viewer` 并去掉外部栅格化依赖；文稿直编复用 `codaDocs::word` | D1（PDF）、D2（Word） |
| **Coda Harness（`/harness`）** | 经 `files.read` 与只读文档工具读取工程内的 Word / Excel / PDF 需求与规格文档 | D0a |

---

### 5.1 在 Bot 预览中提问

在桌面 Bot 当前单聊打开文档，提问区默认使用当前全文。有明确引用时只使用列出的资料。可选中 Word 或 PDF 正文，或定位到 PDF 页、幻灯片、Excel / CSV 单元格，再点「引用」。也可以点「引用全文」。每次最多五处。点「继续选文档」后在同一单聊打开另一份文件，原问题和已选引用保留。只切换文件、页或单元格不会自动加入新资料。

每处引用单独携带原文件路径、编号和定位信息。摘录超过 1200 个 UTF-16 码元时标明节选。点击编号可重开原文件并定位到页、Word 起始块或单元格，移除用独立的关闭按钮。Word 返回原块时按原索引分批加载并核对块 ID，表格按工作表 ID 和行列定位。定位只指示原位置，内容可能随版本变化。对话草稿以文本显示编号和路径，回到原文的按钮位于预览中的引用列表。

「加入对话」或回车把问题、文件路径和引用追加到原会话草稿，保留已有文字与附件。Shift+回车换行。加入草稿后，按住回车产生的重复按键不会触发发送。快捷问题只填入提问区。用户可检查内容后自行发送，发送前不调用模型。默认提示词要求只读核对和标注出处。仅选一处符合条件的 Word 正文时可显式选择[原生修订请求](./codaDocsWordDesign.md#6-全仓集成)。实际访问仍走现有文档工具及授权。输入框锁定或正在编辑历史消息时拒绝追加，保留问题和引用。群聊、其他卡片的资料库只提供预览。

Bot 分区宽度达到 1440 像素时可在抽屉与并排阅读间切换，普通提问加入对话后保留查看器。更窄时或加入修订请求后收起预览并卸载查看器。点「返回文档提问」可回到提问区。上一次加入草稿的引用仅用于回看，点「沿用引用」才用于下一次提问。关闭预览或切换会话清空临时问题和引用，无持久化引用历史。

## 6. Agent 原生文档工具组

遵循 `AGENTS.md`「工具化与 MCP」与 `docs/developerWhitepaper.md` §3.2：一份原生 Rust 实现同时供给 Coda Bot、Work、Harness、ACP 注入与对外 MCP。

1. **只读读取并入现有工具（D0a）**：
   - `files.read` 遇到文档格式时经 `codaDocs::extract` 转为带结构标记（页码 / Sheet 名 / 幻灯片编号）的 Markdown 并支持 `offset` / `limit` 分页；附件提示词与 `catalog.json` 的工具说明改为实际行为；
   - `workspaceAttachmentRead` 对协作空间 PDF / Office 附件按需抽取正文（结果始终带 `untrusted: true`，触发调用方污点标记）。
2. **原生内置工具组 `documents`**（`crates/codaRuntime/src/builtinTools/documents.rs`，登记 `builtinToolPlugins`、`botToolLabels.ts` 与 `reviewToolCall()`）：

   | 工具 | 作用 | 审查归类 | 首个阶段 |
   | --- | --- | --- | --- |
   | `docInspect` | 结构摘要：页数 / Sheet / 幻灯片、大纲、表格、修订与批注、表单字段、加密与扫描页 | 读工作区 | D1 起逐格式扩展 |
   | `docRead` | 按页 / 段落区间 / Sheet 区域 / 幻灯片精准读取，返回可寻址 ID | 读工作区 | D1 |
   | `docRender` | 把指定页或幻灯片渲染为图片块，供多模态模型审阅版面 | 读工作区 | D1 |
   | `docEdit` | 结构化编辑（`ops` 与 `/api/docs/patch` 同构，按格式区分），存在可写编辑器时默认进入其撤销栈，否则默认保存到磁盘 | 改工作区（外部来源或破坏性批量改写升格确认） | D2 |
   | `docCreate` | 从 Markdown / 结构化大纲 / 表格数据生成 `.docx` / `.xlsx` / `.pdf` / `.pptx`（`WriteMode::Exclusive`） | 改工作区 | D2 |
   | `docProposeChanges` | 以 Word 原生修订与批注写入，便于主人逐条审阅 | 改工作区 | D2 |

3. **寻址**：`docRead` 返回的 ID 在同一磁盘 `revision` 内确定（Word 优先用文件自带的 `w14:paraId`，否则用文档顺序号；Excel 用 A1 引用；PPT 用 `(slideId, shapeId, 文档顺序)`），并返回版本标记（磁盘 `revision`，文件已在会话中打开时再加 `sessionVersion`）；`docEdit` 须原样带回，不一致返回 `409`（`ESTALE` 或 `SESSION_VERSION`），由 Agent 重新读取。
   - `docEdit` 与 `docProposeChanges` 仅在可写编辑器仍打开时允许 `save: false`。只读预览、缩略图和并发工具不算编辑器。需要落盘时拒绝已有未保存修改，并在提交后再次核对会话版本，避免把其他编辑一并写入。工具超时或取消时释放本次调用的临时引用。
4. **与现有工具的关系**：
   - 现有 `getDocument` / `openDocument` / `writeDocument` / `switchPanel` 操作 Work 页面里打开的文档：`openDocument` 扩展为可打开四类文档面板；`writeDocument` 保持现有语义（文本类文档），二进制文档的改动统一经 `docEdit`。
   - `files.write` / `edit` 遇到「正在打开的文档」继续拒绝（[`files/paths.rs`](../crates/codaRuntime/src/files/paths.rs) 现有保护）；`docEdit` 是改动已打开二进制文档的唯一入口。
5. **不可信内容与安全红线**：外部来源文档（聊天附件、协作空间附件、下载文件）抽取的文本一律作为参考数据（防提示注入隔离）；不执行 VBA 宏、PDF JavaScript，不自动拉取外部链接、外部关系或远程图片（防 XXE / SSRF）。

---

## 7. 安全、防损与性能

### 7.1 隔离与恶意文档防御

- **解析隔离**：桌面所有二进制文档解析、抽取与光栅化在子进程中执行（清空环境变量、无宿主凭据、`BoundedWorkerAlloc` 512 MiB 硬上限、独占进程组 / Job Object）：一次性抽取沿用 30 秒超时；会话子进程按请求心跳看门狗（单请求无进度超过 30 秒即强杀并自动恢复）。
- **ZIP**：条目数 ≤ 10,000、单条目解压 ≤ 64 MiB、总解压 ≤ 256 MiB、`Read::take(limit + 1)` 二次计数；拒绝加密位与路径穿越；**拒绝按 OPC 规则（部件名不区分大小写）规范化后重名的条目，拒绝本地头与中央目录不一致的条目**，避免预览看到的与写回的不是同一份内容。
- **XML**：禁用 DTD 与外部实体（防 XXE / Billion Laughs），元素嵌套深度 ≤ 256、单元素属性 ≤ 512。
- **PDF**：间接引用深度、单流解压上限与单页操作符上限；不执行 `/JS`、`/Launch`，不自动拉取外部 URI。
- **外链**：OOXML `TargetMode="External"`、Excel 外部链接与 `WEBSERVICE` 等函数一律不自动出网。

### 7.2 编辑、保存与原件备份

1. **编辑**：`/api/docs/patch` 与 `docEdit` 只改内存会话，`sessionVersion` 单调递增；撤销重做以 Rust 会话的操作日志为准，Agent 的改动可被主人一键撤销。
2. **保存**：防抖自动保存（默认停止编辑 2 秒后）或显式保存；写锁内校验磁盘 SHA-256 与会话的 `baseRevision`，不一致返回 `409 ESTALE` 并提示「文件已在外部修改」，由主人选择重新载入或另存。
3. **写盘**：`coda-core` 新增流式原子写入（锁内校验旧版本 → 写同目录临时文件 → 边写边算新 SHA-256 → fsync → 原子替换），现有 `ScopedFiles::write(&[u8])` 保持不变；大包不再整份进内存，新 `revision` 一遍算出。PDF 增量保存经现有 `WriteMode::Append` 只追加新对象与新 xref 段。
4. **原件备份**：首次原位覆写前保存原件；备份名用规范化相对路径的 SHA-256（与 Science 现有 `.coda/science/backups/` 的命名方式一致，D2 起两处合并为一个目录），已存在则保留最初原件；不自动淘汰，总量超过阈值只提示并在界面提供清理入口；备份目录写入 `.gitignore`；不含 `.coda.json` 的普通文件夹不创建 `.coda/`（白皮书 §2.4 的原则），备份改放数据目录。
5. **不可无损特性**：默认保护原件，由主人确认「另存副本」，或以「局部写回 + 保留未改原生对象」执行（`409 LOSSY_ROUNDTRIP_BLOCKED`）。

### 7.3 桌面性能与内存预算

测量条件：桌面参考机（Apple M 系列或 8 核 x86_64、NVMe、页面缓存已热）；保存时限含锁内 CAS 校验与 fsync。各阶段 spike 与 D0c 实测后回写本表；基准放仓库外（§10）。各子文档只补充本格式特有的指标，不另立与本表冲突的数字。

| 指标项 | 预算 | 关键手段 |
| --- | --- | --- |
| 10 MB Word / PDF / PPT 首屏可见 | ≤ 300 ms | ZIP 按需解压、PDF 随机访问、只解首屏页 / 首屏块 |
| 100 万单元格 xlsx 首屏视口可见 | ≤ 500 ms（之后后台继续解析） | 流式解析、视口优先 |
| Excel 单格修改增量重算 | ≤ 16 ms（受影响 ≤ 1 万格） | 依赖图局部重算 |
| 局部写回保存（≤ 10 MB 包） | ≤ 100 ms | 未改条目原样拷贝、按块 / 按行局部写回、单遍哈希 |
| 局部写回保存（50 MB 含图包） | ≤ 300 ms | 同上 + 大部件并行分块压缩 |
| PDF 批注 / 填表增量保存（≤ 80 MB） | ≤ 100 ms | `WriteMode::Append` 只追加 |
| 缩放平移与 Excel 滚动帧率 | 60–120 fps | 二进制 Tile + `ImageBitmap` + Canvas 虚拟视口 + LRU 缓存 |
| 会话子进程内存 | 单进程 ≤ 512 MiB（硬上限）；常驻 ≤ 4，合计超过 1 GiB 时挂起最久未用的会话 | 紧凑存储、Tile 池按预算淘汰 |
| 安装包体积增量 | 目标 ≤ 6 MiB（release strip 后，spike 实测后确认） | 按 feature 裁剪、复用系统字体 |

---

## 8. 分期路线与文档索引

整个立项拆为可独立合入 `dev` 的阶段，按「读 → 看 → 改 → 生成」推进，每个格式先预览后编辑：

```mermaid
flowchart LR
  D0a["D0a 读取修复<br/>files.read · 附件抽取 · Science 收口"]
  D0b["D0b 画布 fileNode<br/>基础版"]
  D0c["D0c 会话与写回骨架<br/>container · ooxml · session · /api/docs/*"]
  D1["D1 PDF 查看<br/>render · text 底座"]
  D2["D2 Word"]
  D3["D3 Excel"]
  D4["D4 PDF 编辑与生成"]
  D5["D5 PPT"]
  M["M 移动端适配（后续另行立项）"]

  D0a --> D0c --> D1
  D0b
  D0c --> D2
  D0c --> D3
  D1 --> D4 --> D5
  D1 --> D5
  D1 -.-> M
```

| 阶段 | 核心产出 | 依赖 | 详细设计 |
| --- | --- | --- | --- |
| **D0a 读取修复** | `docExtract` 下沉为 `crates/codaDocs`（`read`）；接 `files.read`、`workspaceAttachmentRead`；改正附件提示词与工具说明；Science 进程内的 PDF / `.doc` 解析改走抽取子进程 | — | [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §4 |
| **D0b 画布 `fileNode` 基础版** | 内置 `fileNode`（类型图标、文件名、大小、`FILE` 输出）并放开四类文档拖放；缩略图随 D1 / D5 补齐 | — | [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §5 |
| **D0c 会话与写回骨架** | `container` / `ooxml` / `session` / 安全写回（含 `coda-core` 流式原子写入）、会话子进程协议、`/api/docs/*` 最小集与事件推送、`@coda/doc-editors` 的 `core` 与注入契约 | D0a | [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §3、§6、§7 |
| **D1 PDF 查看** | `render` / `text` 底座、PDF 后端、Tile、文本层、搜索、大纲与缩略图；Science 阅读器换下 `<iframe>`、OCR 栅格化去掉外部 CLI；`docInspect` / `docRead` / `docRender` | D0c | [`codaDocsPdfDesign.md`](./codaDocsPdfDesign.md)、[`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §8 |
| **D2 Word** | Science 文稿引擎下沉、DocIR、局部写回、修订与批注、`ext-word`、协作空间 `.docx` 导入导出、`docEdit` / `docCreate` / `docProposeChanges` | D0c | [`codaDocsWordDesign.md`](./codaDocsWordDesign.md) |
| **D3 Excel** | 紧凑网格、公式后端、按行局部写回、`ext-excel`、调研表 `.xlsx` 导入导出、表格工具 | D0c | [`codaDocsExcelDesign.md`](./codaDocsExcelDesign.md) |
| **D4 PDF 编辑与生成** | 批注、表单、页面操作、水印、书签与元数据增量保存；PDF 生成与导出（Markdown / 协作文档 / DocIR / 表格） | D1 | [`codaDocsPdfDesign.md`](./codaDocsPdfDesign.md) |
| **D5 PPT** | 四级继承、SlideIR、局部写回、模板化生成、缩略图与导出 PDF、`ext-ppt` | D1、D4 | [`codaDocsPptDesign.md`](./codaDocsPptDesign.md) |
| **M 移动端适配（后续）** | Android / iOS 查看与编辑适配 | 移动端开发推进时另行立项 | §9 |

---

## 9. 移动端后续适配

v1 不交付移动端。以下是将来适配时的已知约束与建议路线，供另行立项时参考：

- **现状约束**：
  - iOS 是没有 Rust 宿主的瘦客户端（`AGENTS.md`「设备支持」），经本机回环转接层访问桌面；[`crates/codaMobile/readme.md`](../crates/codaMobile/readme.md) 规定 Android / iOS 都不向 WebView 开放通用 invoke 命令；
  - Android 本机模式只做纯对话：工具目录为空，不启动插件、MCP 与例行任务（[`apps/desktop/mobile/readme.md`](../apps/desktop/mobile/readme.md)），也没有 Work 模块。
- **建议路线**：第一步只做「经接力查看」——桌面宿主渲染，手机取 Tile 与切片，`DocTransport` 沿用同一 HTTP 实现；需要把 `/api/docs/*` 加入 iOS 转接层的数据通道白名单与 Android `mobileLocalApiAllowlist`（[`mobile/gateway.rs`](../crates/codaRuntime/src/mobile/gateway.rs)），接力下 Tile 走 JPEG / PNG 并合并请求。移动端本机解析与编辑在有明确需求时再立项（进程内有界执行器、内存预算与系统字体发现另行设计）。
- **v1 期间保持可移植**：执行器与字体发现走 trait；核心逻辑不调用桌面专属 API；前端按注入的 `touchInput` / `narrowScreen` 信号布局，不写死桌面尺寸，手势状态机保留触控分支。

---

## 10. 测试与验证（仓库外）

- **仓库内**：只跑现有检查——`cargo check --workspace --locked`、受影响 crate 的 `cargo clippy --locked`、受影响前端包的 `typecheck`——以及手动验证；不新增测试模块、测试依赖、基准、样本或 fixture（`AGENTS.md`「测试与检查边界」）。
- **仓库外验证工程**（维护者受控环境，不入库）：
  - 以 path 依赖引用 `crates/codaDocs`，复制仓库 `Cargo.lock` 对齐版本；
  - 样本库：各格式真实样本（含维护者私有样本），驱动程序做往返逐字节比对、渲染像素比对与抽取完整率统计；
  - 模糊测试：ZIP 容器、XML、OPC 关系、PDF 对象与内容流、公式解析；
  - 性能基准：按 §7.3 的测量条件执行；
  - 结果按「样本集版本 + 提交 + 指标」记录在仓库外，阶段验收时只把结论（不含样本内容）写回对应子文档。
- **软测与实机**：各阶段合入后由软测人员与维护者在三端实机验收。

---

## 11. 同步规范

每完成一个阶段的源码落地，按 [`AGENTS.md`](../AGENTS.md) 同步更新本总纲及对应子文档的「状态」行、[`docs/docMap.md`](./docMap.md)、[`crates/readme.md`](../crates/readme.md)、[`packages/readme.md`](../packages/readme.md) 与受影响模块的 `readme.md`；D0a 新建 crate 时同步白皮书 §2.1（workspace 成员数）与 §2.2（依赖表）、[`docs/productFamily.md`](./productFamily.md) §5 代码归属。
