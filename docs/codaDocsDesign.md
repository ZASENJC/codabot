# Coda 通用原生文档引擎（`codaDocs`）立项与架构总纲

> 状态（2026-12-11）：立项设计定稿，尚未开始实施（D0–D4 全部处于规划阶段，未修改任何业务源码）。本文档为系列总纲，与 5 份可独立落地和持续优化的子设计文档配套使用：[`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md)（D0 通用底座）、[`codaDocsWordDesign.md`](./codaDocsWordDesign.md)（D1 Word）、[`codaDocsExcelDesign.md`](./codaDocsExcelDesign.md)（D2 Excel）、[`codaDocsPdfDesign.md`](./codaDocsPdfDesign.md)（D3 PDF）、[`codaDocsPptDesign.md`](./codaDocsPptDesign.md)（D4 PPT 与画布打通）。
> 权威边界：全仓硬性红线服从 [`AGENTS.md`](../AGENTS.md)；客户端单 Rust 宿主、C1–C4 跨语言契约、锁与原生工具规范服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)；产品系列归属与独立 App 构建档边界服从 [`docs/productFamily.md`](./productFamily.md) 第 1–6 节；视觉与五端交互服从 [`docs/designSystem.md`](./designSystem.md)。

---

## 1. 立项背景、目标与核心决策

### 1.1 现状缺口与立项动机

当前 Coda 仓库对 Word、Excel、PDF、PPT 的支持处于碎片化与能力缺失状态：

1. **Coda for Work 缺少预览、编辑与生成能力**：文件面板（`packages/ext/*`）仅支持图片、Markdown、音视频与纯文本；画布拖放拒绝 Office/PDF 且无内置 `fileNode`；协作空间仅支持二进制附件托管与 `.csv` 导入导出，在线文档不支持 Word/PDF 导入导出。
2. **全仓读取链路存在断层与重复建设**：[`docExtract.rs`](../crates/codaRuntime/src/docExtract.rs) 仅接在 `/api/ai/generate` 与 `codaScience` 中，而原生文件工具 `files.read`（[`crates/codaRuntime/src/files/mod.rs`](../crates/codaRuntime/src/files/mod.rs)）尚未接入文档抽取，导致提示词声称可解析 Office/PDF 为 Markdown 但实际返回二进制乱码；协作空间 `workspaceAttachmentRead` 对 PDF/Office 附件只返回元数据；`codaScience` 内部单独维护了近 5000 行的 DOCX/ODT/RTF/修订写回实现（[`manuscriptFormat.rs`](../crates/codaScience/src/manuscriptFormat.rs)）和平台割裂的 PDF 栅格化链路，Work 与 Bot 均无法复用。
3. **跨平台能力不齐平**：Windows / Linux 缺失与 macOS PDFKit 对等的离线页面渲染能力，Android / iOS 缺少统一的文档直览与轻量编辑基础。

本次立项的目标是建设一套 **性能第一、纯 Rust 全自研、桌面 + 移动五端一次开发全平台通用** 的底层原生文档引擎 `crates/codaDocs`（Cargo 包名 `coda-docs`）与共享前端交互包 `packages/docEditors`（`@coda/doc-editors`）：

- **能力归属**：交互式文档预览、编辑、工作台画布节点与协作空间导入导出合并进 **Coda for Work** 能力体系（独立安装 `Coda for Work` 与作为模块装入 `Coda Bot` 均可完整使用）；
- **底层通用**：引擎本身作为基础能力层独立 Rust crate 存在，为 **Coda Bot、Coda for Work、Coda for Science、Coda Harness、Android 与 iOS** 全部产品与模块提供一致的文档解析、渲染、编辑、导出与 Agent 工具底座。

### 1.2 已定立项决策（`CD-D1` ～ `CD-D12`）

| 编号 | 议题 | 决定 | 落实位置 |
| --- | --- | --- | --- |
| `CD-D1` | Rust 模块层级与独立 Work 可用性 | 新建基础能力层独立 crate **`crates/codaDocs`**（`coda-docs`），与 `codaCore` 紧邻，不依赖任何产品 crate；独立 `Coda for Work`（`product-work`）静态链接 `coda-docs` 完整档，完全可脱离 Coda Bot 独立运行；`Coda Bot`、`Coda for Science`、`Coda Harness` 与移动端按 Cargo feature 按需链接共用 | §2 |
| `CD-D2` | 纯 Rust 自研与底基依赖边界 | 全部文档领域核心能力（容器调度、OOXML 壳层增量补丁、DocIR/Grid/SlideIR、Excel 公式与依赖图、PDF 解析/内容流/增量保存/生成、排版与 2D 光栅化管线）**100% 纯 Rust 自研重写**；通用原子级底层算法允许复用无 C 依赖的 MIT/Apache-2.0 crate（如 `flate2`、`image`、`ttf-parser`、`unicode-linebreak`、`unicode-bidi`、`quick-xml`）；**严禁包装 C/C++ 原生库（如 PDFium/LibreOffice/MuPDF）或引入黑盒重型 JS 办公引擎** | §3 |
| `CD-D3` | 开源参考与许可证红线 | 算法与规范设计只参考官方标准（ECMA-376、ISO 32000、MS-CFB）及 **MIT / BSD / Apache-2.0** 开源项目；**严禁参考、搬运或依赖任何 GPL / AGPL / LGPL 项目代码** | §3.2 |
| `CD-D4` | 五端一次开发全平台通用 | 覆盖 **Windows、macOS、Linux、Android、iOS 五端**；同一套纯 Rust 核心引擎 + 同一套共享前端包 `@coda/doc-editors` + 统一传输协议；仅在进程隔离与字体发现处采用轻量平台适配层 | §2.2、§4 |
| `CD-D5` | 共享前端包承载形态 | 新建共享前端包 **`packages/docEditors`（`@coda/doc-editors`）** 承载 Word / Excel / PDF / PPT 四个轻量交互视图与共用视口/手势核；`packages/ext/{word,excel,pdf,ppt}` 仅做极薄文件扩展注册壳；Work 文件面板、协作空间附件弹窗、Coda Bot 对话直览、Science 阅读器与移动端直接复用 `@coda/doc-editors` | §5 |
| `CD-D6` | 性能第一工程策略 | 按需条目解压 + 未改条目压缩流直通写回 + 64×64 稀疏表格块 + 多线程 SIMD Tile 光栅化与 LRU 缓存 + 紧凑二进制流传输（禁止大体积 Base64 JSON），立项即绑定五端时延与内存硬红线 | §7.2 |
| `CD-D7` | 防损与无损写回铁律 | 所有写回统一走 `codaCore` 的 `ScopedFiles`、`WriteQueue`、`Leases`，全格式强制执行 **SHA-256 CAS（`expectedRevision`）+ 首次原位覆写自动备份 + 不可无损特性拦截（提示另存副本或安全占位保留）**，绝不静默丢内容或改坏原件 | §7.1 |
| `CD-D8` | 安全隔离双模式 | 桌面三端所有不可信解析与重渲染走独立受监督子进程 `--coda-doc-worker`（清空环境变量、`BoundedWorkerAlloc` 512 MiB 硬堆限、30s 超时强杀、ZIP 炸弹中央目录预检）；Android/iOS 走进程内有界执行器（单并发、64–96 MiB 内存预算、`CancellationToken` 协作取消） | §7.1、`codaDocsCoreDesign.md` §3.5 |
| `CD-D9` | iOS 五端衔接策略 | 不打破 `AGENTS.md`「iOS 暂不支持本机对话」约束：接力/在线模式下 iOS 前端经接力调主机 `/api/docs/*` 直接使用全功能；离线本机文档模式下，由 `coda-mobile` 可选静态链接轻量 `coda-docs`（不引 `coda-runtime` / `codacli`），经 Tauri Command 暴露同构接口 | §2.2 |
| `CD-D10` | PDF 与 PPT 的 v1.0 现实边界 | PDF v1.0 聚焦「95%+ 常见电子版办公/学术文档纯 Rust 高保真渲染 + 精确文本层/搜索/OCR 融合 + 页面/书签/标准批注/AcroForm 增量编辑 + 纯 Rust PDF 生成」，不做流式改字；PPT v1.0 聚焦「四级母版/版式/主题继承 + 文本/图片/基础形状/表格/备注/页序编辑 + 复杂原生对象（SmartArt/动画/图表）占位保留不丢失 + 模板化 `.pptx` 生成」 | `codaDocsPdfDesign.md`、`codaDocsPptDesign.md` |
| `CD-D11` | 统一工具化与全仓读取修复 | D0 立刻补齐 `files.read` 与 `workspaceAttachmentRead` 断层并迁入 `docExtract`；随各格式落地统一暴露原生内置文档工具组（`documents`），过 `reviewToolCall()` 审查并同步对接 Coda Bot、Work、Harness、ACP 注入与对外 MCP | §6 |
| `CD-D12` | 分阶段执行与分文档演进 | 按 **`D0 公共底座 → D1 Word → D2 Excel → D3 PDF → D4 PPT 与画布 fileNode`** 顺序分 5 阶段推进，配套 6 份文档支持按阶段与按格式独立执行、验收与专项性能优化 | §8 |

---

## 2. 模块边界、单向依赖与五端组装矩阵

### 2.1 客户端 Rust 单向依赖图

`crates/codaDocs` 位于基础能力层，严格遵守 `docs/developerWhitepaper.md` §2.2 的单向依赖红线：**下层不得反向依赖上层，产品 crate 之间互不依赖**。

```mermaid
flowchart TB
  subgraph foundation["基础能力层（全产品与五端共用）"]
    contracts["coda-contracts"]
    core["coda-core<br/>(storage · lease · supervisor · path)"]
    docs["coda-docs（本次新建）<br/>container · ooxml · text · render · sandbox<br/>extract · word · excel · formula · pdf · ppt"]
  end

  subgraph products["产品专属层（按 Cargo feature 裁剪，互不依赖）"]
    work["coda-work<br/>(Work 协作空间导入导出 · 附件读取 · 工程管理)"]
    science["coda-science<br/>(科研审校账本 · 文献索引 · 圆桌 · 绘图)"]
    harness["coda-harness<br/>(编程工作区 · 远程 VPS · ACP)"]
    mobile["coda-mobile<br/>(Android 桥 · iOS 接力与离线轻量文档桥)"]
  end

  subgraph runtime["宿主组装层"]
    rt["coda-runtime<br/>(files.read · /api/docs/* · /api/ai/generate · documents 工具组 · MCP)"]
    shell["apps/desktop/shell<br/>(Tauri 2 五端组合根 + --coda-doc-worker 入口)"]
  end

  core --> contracts
  docs --> core
  work --> core & contracts & docs
  science --> core & contracts & docs
  harness --> core
  mobile --> core & docs
  rt --> core & contracts & docs & work & science & harness
  shell --> rt & mobile & core & docs
```

关键边界说明：
- **独立 `Coda for Work` App 可完整独立运行**：`apps/desktop/shell` 以 `--no-default-features --features product-work` 构建时，链接 `coda-core` + `coda-docs`（完整 feature）+ `coda-work` + `coda-runtime/work`，不依赖 `coda-science`、`coda-harness` 或 Coda Bot 闲聊本体。
- **Coda Bot 内模块三态门控（与 Work 联动）**：
  - `Workbench::Missing`（未下载或已删除 Work 模块）：前端不加载 Work 文件面板与 `@coda/doc-editors` 完整编辑界面；但 `coda-docs` 底层能力常驻宿主，Coda Bot 的 `files.read`、聊天附件解析、`/api/ai/generate`、`documents` 基础只读/生成工具及 Science/Harness 文档能力不受影响。
  - `Workbench::Background`（已下载 Work 但关闭界面开关）：隐藏 `/work`、`/workbench`、`/workspace` 入口；后台全部文档读写、协作空间导出与 MCP 工具照常可用。
  - `Workbench::Enabled`：Work 文件面板、画布 `fileNode`、协作空间附件预览与导出、以及全仓内联文档预览/编辑完整开放。
- **与线上 Web（`apps/lite` / `--mode web`）隔离**：沿用 `AGENTS.md` M7 红线，线上 Web 绝不打包 `@coda/workbench` 与 `@coda/doc-editors` 桌面编辑套件；公网仅保留用户自建 `apps/workspace` Worker 的只读页与附件下载。

### 2.2 Cargo Feature 切分与五端构建档矩阵

`crates/codaDocs/Cargo.toml` 建议按能力域拆分为细粒度 feature，既保持单 crate 简洁，又避免不需要重渲染能力的精简构建档膨胀：

- `read`（默认最小集）：`container` + `extract`（全部 21 种文档格式流式文本/Markdown 抽取与元信息，纯 Rust 无平台限制）。
- `ooxml`：`container` + OPC / XML 流式解析 / 壳层增量补丁 / Theme。
- `render`：`text`（五端字体发现与整形）+ 纯 Rust SIMD 2D 光栅化与 Tile 缓存。
- `word`：`ooxml` + `word`（DocIR、壳层写回、修订追踪、`.docx` 生成、兼容转换）。
- `excel`：`ooxml` + `excel` + `formula`（稀疏网格、BIFF/XLSX 读写、公式引擎）。
- `pdf`：`render` + `pdf`（ISO 32000 解析、内容流光栅化、增量保存批注/页面、PDF 生成与字体子集化）。
- `ppt`：`ooxml` + `render` + `ppt`（四级继承、SlideIR、壳层写回、模板生成）。
- `desktopWorker`：桌面端 `--coda-doc-worker` 受监督隔离进程模式（依赖 `coda-core/supervisor`，仅桌面三端开启）。
- `full`：`read` + `word` + `excel` + `pdf` + `ppt` + `render`。

| 构建档 / 目标端 | 目标三元组 | 链接的 `coda-docs` Feature | 执行隔离模式 | 前端交互承载 |
| --- | --- | --- | --- | --- |
| **桌面 `product-bot`** | Win x64 / macOS arm64 / Linux x64 | `full` + `desktopWorker` | 受监督子进程（512 MiB 硬限） | 按需加载 `@coda/doc-editors` + `packages/ext/*`（随 Work 模块） |
| **独立 `product-work`** | Win x64 / macOS arm64 / Linux x64 | `full` + `desktopWorker` | 受监督子进程（512 MiB 硬限） | 内置 `@coda/workbench` + `@coda/doc-editors` + `packages/ext/*` |
| **独立 `product-science`** | Win x64 / macOS arm64 / Linux x64 | `read` + `word` + `pdf` + `desktopWorker` | 受监督子进程（512 MiB 硬限） | `@coda/science` 复用 `@coda/doc-editors` Word/PDF 能力 |
| **独立 `product-harness`** | Win x64 / macOS arm64 / Linux x64 | `read` + `desktopWorker` | 受监督子进程（512 MiB 硬限） | 只读文档抽取供编程 Agent（可选按需预览） |
| **Android 端** | `aarch64-linux-android` (`cdylib`) | `full`（不含 `desktopWorker`） | 进程内有界执行器（≤ 96 MiB） | `@coda/doc-editors` 移动触控态（本机与接力双模） |
| **iOS 端** | `aarch64-apple-ios` (`staticlib`) | 接力直连主机 + `coda-mobile` 可选 `full`（不含 `desktopWorker`） | 接力走主机 worker；本机离线走进程内有界执行器（≤ 64–96 MiB） | `@coda/doc-editors` 移动触控态（统一 `DocTransport`） |

---

## 3. 纯 Rust 自研边界与许可合规铁律

### 3.1 自研核心 vs 允许复用的原子底基

为兼顾「完全自主可控、性能极致」与「不把精力浪费在重写 zlib/JPEG 等通用底层编码器上」，明确如下双层边界：

| 层次 | 范围 | 策略 |
| --- | --- | --- |
| **核心引擎层（100% 纯 Rust 自研）** | ZIP/ZIP64 按需解压与直通拷贝器、OLE2/CFBF 解析器、OPC & OOXML 壳层增量补丁引擎、Word DocIR 与修订追踪、Excel 稀疏分块网格与公式依赖图引擎、PDF 对象/XRef/内容流解释器/增量保存/生成器、PPT 四级继承与 SlideIR、2D DisplayList 与 SIMD Tile 光栅化调度、五端字体管理与 CJK 排版管线 | **全部在 `crates/codaDocs` 内按本仓库规范纯 Rust 自研重写**，拥有完整代码控制权、可针对大文档与移动端内存做极限优化 |
| **通用原子原语层（允许选用纯 Rust MIT/Apache-2.0 crate）** | Deflate/zlib 流压缩（`flate2` / `miniz_oxide`）、CRC32（`crc32fast`）、光栅图片编解码（`image` 仅启纯 Rust 解码器）、流式 XML 词法扫描（`quick-xml`）、字符集转码（`encoding_rs`）、Unicode 规范化/断行/双向算法（`icu_normalizer`、`unicode-linebreak`、`unicode-bidi`）、OpenType 字体二进制表只读解析（`ttf-parser`）、哈希与随机（`sha2`、`ring`、`uuid`） | 仅作底层原子原语使用；**要求零 C/C++ FFI、零系统动态库、离线 `--locked` 跨五端一次编过**；任何原语若影响性能或体积（如字体子集化、专用图像解码），可按需替换自研实现 |
| **明确禁止层** | C/C++ 原生绑定（PDFium、Poppler、MuPDF、LibreOfficeKit、Skia C++、HarfBuzz C++）、重型黑盒前端引擎（`pdf.js`、`Univer`、`OnlyOffice`、`SheetJS`、`Mammoth`）、任何调用外部 CLI（`soffice`、`pdftoppm`、`python`）作为主路径 | **禁止作为核心依赖**（原 `anydoc` 与 `lopdf` 仅在 D0–D3 过渡期间作为对照校验/兜底基准，对应自研引擎验收达标后逐步退出 `coda-docs` 主路径） |

### 3.2 开源设计参考白名单与红线

- **允许参考其公开架构、数据建模与标准解读的 MIT / BSD / Apache-2.0 项目**：
  - 官方规范：ECMA-376（OpenXML）、ISO 32000-1/2（PDF 1.7/2.0）、MS-CFB / MS-XLS / MS-DOC / MS-PPT 公开格式规范、Unicode UAX #14 / #9。
  - Word / 文本：`docx-rs`（MIT）、`cosmic-text` / `swash` / `ttf-parser`（MIT/Apache-2.0）。
  - Excel / 公式：`IronCalc`（MIT/Apache-2.0）、`calamine`（MIT）、`rust_xlsxwriter`（MIT/Apache-2.0）。
  - PDF / 2D 渲染：`lopdf`（MIT）、`pdf-rs`（MIT）、`hayro`（Apache-2.0）、`krilla`（MIT/Apache-2.0）、`kurbo` / `vello`（MIT/Apache-2.0）、`tiny-skia`（BSD-3-Clause）。
  - PPT：`PptxGenJS`（MIT）。
- **绝对禁区**：严禁阅读、借鉴或搬运任何 **GPL / AGPL / LGPL / 专有协议**项目（如 LibreOffice、MuPDF、Ghostscript、Poppler、PPTist、Apache POI 商业闭源衍生版等）的源码。

---

## 4. 跨端统一协议与前端传输架构

### 4.1 统一原生路由族 `/api/docs/*`

所有桌面与移动端文档交互收敛到一组统一路由（在 `crates/codaRuntime/src/routes/docs/` 实现，登记进 `Route::lookup` 与 `packages/contracts/frontendApi.json`，并同步接入移动端本机白名单与 iOS 桥）：

| 方法与路径 | 用途 | 响应形态 | 安全守卫与锁 |
| --- | --- | --- | --- |
| `POST /api/docs/open` | 打开文档，返回 `sessionId`、格式、能力矩阵（`canEditInPlace` / `roundtripBlockers`）、元信息、`revision`（SHA-256）与初始结构摘要 | JSON | `guard::devicePolicy` + `resolveWorkspace` + `pairedGuard` + `LockKind::Read` |
| `POST /api/docs/close` | 关闭文档会话，立即释放 Rust 端内存缓存与 Tile 池 | JSON | 会话归属校验 |
| `POST /api/docs/readRange` | 按需读取视口切片（Word 段落块 / Excel 行列视口 / PDF 文本层包围盒 / PPT 指定页 SlideIR） | JSON 或紧凑二进制帧（`application/octet-stream`） | 会话归属校验 |
| `GET /api/docs/tile` | 获取 PDF / PPT / Word 分页的纯 Rust 光栅化 Tile 或缩略图（参数：`sessionId`、`page`、`zoom`、`tileX`、`tileY`、`dpr`） | 二进制流（Raw RGBA/WebP/PNG，配合 `Cache-Control: private, no-store`） | 会话归属校验 + `X-Content-Type-Options: nosniff` |
| `GET /api/docs/asset` | 读取文档内嵌媒体（`word/media/*`、`ppt/media/*`、PDF 图像对象） | 二进制流（拒绝 SVG/HTML 内联脚本） | 会话归属校验 + `nosniff` |
| `POST /api/docs/patch` | 提交结构化增量编辑操作并写回（或暂存草稿后 `commit`），强制携带 `expectedRevision` CAS | JSON（返回新 `revision`、受影响重算/重绘区域） | `Leases::assertWrite` + `WriteQueue(LockKind::Write)` + 首次备份 |
| `POST /api/docs/create` | 从零新建标准 `.docx` / `.xlsx` / `.pdf` / `.pptx`（强制 `WriteMode::Exclusive` 防覆盖） | JSON | `Leases::assertWrite` + `WriteQueue(LockKind::Write)` |
| `POST /api/docs/export` | 跨格式导出（如 DocIR/MD → `.docx`/`.pdf`、表格 → `.xlsx`/`.csv`、PPTX → `.pdf`、DOCX 修订版） | JSON 或二进制下载流 | `resolveWorkspace` + 目标路径写锁 |
| `POST /api/docs/search` | 在文档内执行高速全文/正则检索，返回页码/单元格坐标/段落位置与高亮包围盒 | JSON | 会话归属校验 |

### 4.2 传输层性能红线与五端 `DocTransport`

- **严禁大体积 Base64 塞 JSON**：渲染位图与内嵌媒体一律走二进制流（桌面经本地回环 HTTP `/api/docs/tile`，移动端经原生二进制通道/本地桥），前端直接 `createImageBitmap(blob)` 绘制到 Canvas，避免主线程 JSON 解析与 Base64 33% 膨胀。
- **Excel 大视口紧凑帧**：1000+ 单元格视口数据采用紧凑列式二进制编码（见 `codaDocsExcelDesign.md` §4），减少 WebView GC 压力。
- **前端 `DocTransport` 抽象**：`@coda/doc-editors` 不直接硬编码 `axios` URL，而是经注入的 `DocTransport` 接口请求后端，透明适配三种运行通道：
  1. 桌面本机与 Android 本机回环网关（HTTP + 二进制 `ArrayBuffer`）；
  2. 跨端接力（手机/平板连主机电脑，复用现有接力网关并自动降档 Tile 压缩质量以节省带宽）；
  3. iOS 离线本机模式（直调 `coda-mobile` 挂载的 `coda-docs` Tauri Command）。

---

## 5. 共享前端包 `@coda/doc-editors` 与全仓复用地图

新建共享前端包 `packages/docEditors`（npm 包名 `@coda/doc-editors`，遵循 `AGENTS.md` 小驼峰命名与 `.vue` 区块顺序），内部按子入口完全支持按需动态 `import()` 懒加载：

```text
packages/docEditors/
├── src/
│   ├── index.ts                 # 公开类型、DocTransport 契约与按需加载函数
│   ├── core/                    # 统一视口手势核（双指捏合、惯性平移、Tile 画布、键盘/触控适配栏）
│   ├── word/                    # Word 预览与富文本/修订编辑器（复用宿主 TipTap 3）
│   ├── excel/                   # Excel 2D Canvas 虚拟视口网格 + 公式栏 + Sheet 栏
│   ├── pdf/                     # PDF Tile 渲染层 + 文本选中层 + 批注/表单/页面管理
│   └── ppt/                     # PPT 缩略图 + 缩放矢量编辑画布 + 备注 + 全屏放映
└── readme.md
```

全仓 6 大消费场景统一复用这一份实现：

| 消费模块 | 复用方式 | 体验效果 |
| --- | --- | --- |
| **Work 文件面板（`/workbench`）** | `packages/ext/{word,excel,pdf,ppt}` 作为极薄扩展壳按文件后缀动态挂载 `@coda/doc-editors` | 工作区内双击 `.docx`/`.xlsx`/`.pdf`/`.pptx` 原生预览与编辑，并支持 Dockview 分屏与自动保存/冲突提示 |
| **Work 协作空间（`/workspace`）** | 在线文档工具栏接入 `.docx`/`.pdf` 导入导出；调研表接入 `.xlsx` 导入导出；点击附件直接弹窗调用 `@coda/doc-editors` 内联预览 | 协作文档不再孤立于 Office 生态，团队成员可直接在空间内审阅 PDF/Office 附件 |
| **Work 画布（`/workbench`）** | D4 新增内置 `fileNode` 并放开 `canvasDrop.ts` 四类文档拖放 | 拖入 Word/Excel/PDF/PPT 直接建节点、展示首屏缩略图、连线喂给 `textNode` 和 AI 工作流 |
| **Coda Bot 对话（桌面 + 移动）** | 对话文件链接/附件卡片优先内联呼出 `@coda/doc-editors` 抽屉预览（桌面仍保留「用系统默认应用打开」选项）；Agent `files.read` 直接走 `coda-docs` | 彻底消灭「聊天传了 PDF/Excel 却读出乱码」的断层，手机端也能直接打开看 Agent 生成的报告和表格 |
| **Coda for Science（`/science`）** | 文献 PDF 阅读与分页 OCR 底层切入 `codaDocs::pdf`；右栏文稿直编复用 `codaDocs::word` | 去除对 macOS PDFKit 与外部 CLI 的强依赖，Windows / Linux 科研阅读与多格式直编体验全线齐平 |
| **Coda Harness（`/harness`）** | 经宿主 `files.read` 与 `documents` 只读工具高速读取工程内的需求 Word、接口 Excel、PDF 规格 | 编程 Agent 直接读取非纯文本需求文档，无需额外写临时 Python 脚本解析 |

---

## 6. 统一 Agent 原生文档工具组与安全权限

遵循 `AGENTS.md`「工具化与 MCP」与 `docs/developerWhitepaper.md` §3.2 规范，一份原生 Rust 实现同时供给 Coda Bot、Work、Harness、ACP 注入与对外 MCP：

1. **只读读取并入现有 `files` 与 `workspace` 工具**：
   - `files.read`（[`crates/codaRuntime/src/files/mod.rs`](../crates/codaRuntime/src/files/mod.rs)）遇到 21 种文档格式时，经 `codaDocs::extract` 自动转为带结构标记（页码 / Sheet 名 / 幻灯片编号）的 Markdown 并支持 `offset` / `limit` 分页；
   - `workspaceAttachmentRead`（[`crates/codaWork/src/tools.rs`](../crates/codaWork/src/tools.rs)）支持对协作空间 PDF/Office 附件按需抽取文本（结果始终带 `untrusted: true`，触发调用方污点标记）。
2. **新增原生内置工具组 `documents`**（位于 `crates/codaRuntime/src/builtinTools/documents.rs`，登记进 `builtinToolPlugins`、`botToolLabels.ts` 与 `reviewToolCall()`）：
   - **只读分析类**（`reviewToolCall` 归入「读工作区」）：`docInspect`（查文档结构/Sheet 列表/页数/修订/元数据）、`docRead`（按页/按 Sheet 区域/按幻灯片/按段落精准读取）、`docRenderPage`（将 PDF/PPT 指定页渲染为图片块供多模态模型视觉审稿）。
   - **结构化编辑与生成类**（`reviewToolCall` 归入「改工作区」，外部来源或破坏性批量改写可升格确认）：
     - `docWordEdit` / `docWordProposeChanges` / `docWordCreate`（段落与表格局部修改、写入 Word 原生修订批注、生成 `.docx`）；
     - `docExcelEdit` / `docExcelCreate`（按单元格/区域读写、写入公式并重算、生成 `.xlsx`）；
     - `docPdfEdit` / `docPdfCreate`（页面拆分合并旋转重排、添加标准批注与填表、从 Markdown/DocIR 导出 `.pdf`）；
     - `docPptEdit` / `docPptCreate`（修改页内文本/图片/表格/备注、调页序、按模板生成 `.pptx`）。
3. **不可信内容与安全红线**：
   - 外部来源文档（聊天附件、协作空间附件、下载文件）抽取的文本一律标记为参考数据（遵循防 Prompt 注入隔离规范），严禁执行文档内嵌宏（VBA）、外部链接自动拉取或 PDF JavaScript；
   - 文档内包含外部 HTTP 图片引用或外部关系（XXE / External Relationship / SSRF）时**一律物理禁止自动出网拉取**。

---

## 7. 五端安全、防损与性能硬红线

### 7.1 安全与防损铁律

- **解析隔离**：桌面端所有二进制文档解析、抽取与光栅化必须在 `--coda-doc-worker` 独立子进程中执行（清空环境变量、无宿主凭据、`BoundedWorkerAlloc` 512 MiB 硬熔断、30 秒超时强杀回收）；移动端走进程内有界分配检查与单并发队列，超预算立即中止当前任务并返回明确中文提示，绝不崩溃整个 App。
- **防御恶意畸形文档**：
  - ZIP 中央目录预检：条目数 ≤ 10,000、单条目解压上限 64 MiB、总解压上限 256 MiB、检测高压缩比炸弹与路径穿越（`..`）；
  - XML 防御：禁用 DTD 与外部实体（防 XXE / Billion Laughs），限制元素嵌套深度（≤ 256）与属性总数；
  - PDF 防御：限制间接对象递归引用深度（防循环引用死循环）、单页内容流指令数上限与单流解压倍数上限。
- **防损写回三件套**：
  1. `expectedRevision`（原文件 SHA-256）原子 CAS；
  2. 原位修改已有二进制文档前，首次自动备份原件至工作区受管备份目录（`.coda/docBackups/<sha256前12位>-<原文件名>`，带容量 LRU 清理策略）；
  3. 检测到不可无损往返特性时，默认保护原件并由用户确认“另存副本”或以“壳层局部修补 + 保留未改原生对象”执行。

### 7.2 五端性能与内存预算红线

每次阶段验收与后续专项优化均以本表作为硬基准（Benchmark 纳入 `crates/codaDocs/benches/`）：

| 指标项 | 桌面三端红线 | 移动双端（Android / iOS）红线 | 达成关键手段 |
| --- | --- | --- | --- |
| 10 MB Word / PDF / PPT 首屏可见 | **≤ 300 ms** | **≤ 600 ms** | ZIP 按需条目解压、PDF XRef 随机访问、只解首屏页/首屏块 |
| 100 万单元格 XLSX 首屏视口可见 | **≤ 500 ms** | **≤ 1000 ms** | 流式 XML/BIFF 解析 + 64×64 稀疏分块 + 视口优先解析 |
| Excel 单单元格修改增量重算 | **≤ 16 ms**（依赖 ≤ 1 万格） | **≤ 32 ms** | DAG 脏传播局部重算 + 无依赖分支并行求值 |
| 壳层增量保存（含 50 MB 未改图片） | **≤ 100 ms** | **≤ 250 ms** | 未改 ZIP 条目原始压缩字节直通拷贝，零重压缩；PDF 走 Incremental Save |
| PDF / PPT 缩放平移 & Excel 滚动帧率 | **60–120 fps** | **60 fps** | 二进制 Tile 流 + `ImageBitmap` + 2D Canvas 虚拟视口 + LRU 缓存 |
| 单文档会话内存峰值上限 | **≤ 512 MiB**（worker 硬熔断） | **≤ 96 MiB**（iOS 保守档 ≤ 64 MiB） | 分块稀疏存储 + Tile 池按内存上限即时淘汰 + 禁止整文件常驻 DOM |
| 安装包体积增量（纯 Rust 引擎） | **≤ 6 MiB**（release strip 后） | **≤ 5 MiB** | 纯 Rust 零 C/C++ 大库、按产品 feature 裁剪、字体复用系统字体 |

---

## 8. D0–D4 总体分期路线与文档索引

整个立项拆分为 **5 个垂直可独立交付的阶段**，每个阶段完成后均能独立合入 `dev`、跑通五端交叉编译与真实文档回归集，并支持后续按格式单独开优化任务：

```mermaid
flowchart LR
  D0["D0 通用底座<br/>codaDocsCoreDesign.md<br/>容器·OOXML·字体·2D渲染·隔离<br/>全仓 read 断层修复·@coda/doc-editors 骨架"]
  D1["D1 Word<br/>codaDocsWordDesign.md<br/>Science 下沉升级·DocIR·修订写回<br/>ext-word·协作空间导入导出"]
  D2["D2 Excel<br/>codaDocsExcelDesign.md<br/>稀疏网格·公式引擎·Canvas 虚拟表<br/>ext-excel·调研 xlsx 互通"]
  D3["D3 PDF<br/>codaDocsPdfDesign.md<br/>纯 Rust 解析/光栅化/文本层<br/>增量批注与页面编辑·PDF 生成"]
  D4["D4 PPT & 画布<br/>codaDocsPptDesign.md<br/>四级继承·SlideIR·壳层保留<br/>模板生成·Work 画布 fileNode"]

  D0 --> D1 --> D2 --> D3 --> D4
```

| 阶段 | 对应详细设计文档 | 核心里程碑与产出 |
| --- | --- | --- |
| **总纲** | [`docs/codaDocsDesign.md`](./codaDocsDesign.md) | 模块边界、五端矩阵、自研与许可红线、协议总览、安全与性能预算 |
| **D0** | [`docs/codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) | 建 `crates/codaDocs` 六大共用引擎；修复 `files.read` 与 `workspaceAttachmentRead` 断层；迁移 `docExtract`；落 `/api/docs/*` 框架与 `@coda/doc-editors` 底座；跑通五端 `cargo check` 交叉编译 |
| **D1** | [`docs/codaDocsWordDesign.md`](./codaDocsWordDesign.md) | 下沉重构 `codaScience` 文稿引擎；落地结构化 DocIR 局部壳层写回、Word 原生修订、`packages/ext/word`、协作空间 `.docx` 互通与 Agent Word 工具 |
| **D2** | [`docs/codaDocsExcelDesign.md`](./codaDocsExcelDesign.md) | 落地稀疏分块引擎、纯 Rust 公式计算内核、OOXML 增量写回与高速导出、`packages/ext/excel` 虚拟 Canvas 网格、协作空间调研 `.xlsx` 互通与 Agent Excel 工具 |
| **D3** | [`docs/codaDocsPdfDesign.md`](./codaDocsPdfDesign.md) | 落地纯 Rust PDF 对象/内容流/Tile 光栅化/文本层引擎、Incremental Save 页面与批注/表单编辑、OCR 融合、纯 Rust PDF 生成与字体子集化、`packages/ext/pdf` 与 Golden 视觉回归库 |
| **D4** | [`docs/codaDocsPptDesign.md`](./codaDocsPptDesign.md) | 落地 PresentationML 四级继承、SlideIR 与壳层增量写回、模板化 `.pptx` 生成、`packages/ext/ppt`、Work 画布 `fileNode` 与四类文档拖放闭环 |

> 同步规范提示：每完成一个阶段的源码落地后，须按 [`AGENTS.md`](../AGENTS.md) 实时更新本总纲及对应子文档顶部的「状态」行、[`docs/docMap.md`](./docMap.md)、[`crates/readme.md`](../crates/readme.md)、[`packages/readme.md`](../packages/readme.md) 与受影响模块的 `readme.md`。
