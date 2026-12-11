# Coda 通用文档引擎底座与全仓读取统一（D0）设计

> 状态（2026-12-11）：立项设计定稿，尚未开始实施（D0 规划中）。本文档隶属 [`docs/codaDocsDesign.md`](./codaDocsDesign.md) 系列，负责定义 `crates/codaDocs` 六大纯 Rust 公共底座、全仓读取断层修复、统一 `/api/docs/*` 会话协议与共享前端包 `packages/docEditors`（`@coda/doc-editors`）基础框架。
> 权威边界：全局架构、五端矩阵、自研与许可红线服从 [`docs/codaDocsDesign.md`](./codaDocsDesign.md)；全仓规范服从 [`AGENTS.md`](../AGENTS.md) 与 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)；视觉与触控交互服从 [`docs/designSystem.md`](./designSystem.md)。

---

## 1. D0 目标定位与核心决策

D0 是整个 `codaDocs` 系列的基建阶段，完成后即便尚未进入具体格式编辑器（D1–D4），全仓立刻获得三项高价值收益：

1. 建立独立纯 Rust crate `crates/codaDocs` 与五端可交叉编译的六大公共引擎底座；
2. 一次性修补当前全仓 Office/PDF 读取断层（`files.read`、协作空间 `workspaceAttachmentRead`、`/api/ai/generate`、`codaScience` 统一共用）；
3. 跑通 `/api/docs/*` 会话/二进制 Tile 传输协议与 `@coda/doc-editors` 五端前端底座（手势视口核 + `DocTransport`）。

### 1.1 D0 关键决策（`CDC-D1` ～ `CDC-D10`）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `CDC-D1` | ZIP 读写零重压缩策略 | 自研流式 ZIP/ZIP64 中央目录索引器与直通写出器（Passthrough Writer）：读取时按需定位并解压单一目标条目；写回时仅重新压缩已修改条目，未改条目直接按原压缩字节与 CRC32 拷贝进新包 |
| `CDC-D2` | OOXML 壳层增量补丁 | Word / Excel / PPT 共用 `ooxml::patch` 节点级补丁管线：以原始 XML 字节区间 + 节点路径/ID 定位脏节点，未触碰的命名空间声明、扩展标记（`mc:AlternateContent`）、SmartArt、VBA 宏与未知元素原样保留 |
| `CDC-D3` | 五端统一字体与整形 | 定义 `FontProvider` trait，Win / macOS / Linux / Android / iOS 五端分别实现只读系统字体表发现；叠加文档内嵌字体与轻量兜底策略；字形整形与断行全纯 Rust 实现，确保五端排版一致 |
| `CDC-D4` | 纯 Rust SIMD 2D 光栅化 | `codaDocs::render` 以统一 `DisplayList` 为输入，采用纯 Rust SIMD CPU 软件光栅化 + 多线程 Tile（256×256 或 512×512）分块渲染与多级内存预算 LRU 缓存；不依赖 GPU 驱动或平台原生 PDF/图形库 |
| `CDC-D5` | 桌面与移动双执行器 | 抽象 `DocExecutor`：桌面三端经受监督独立子进程 `--coda-doc-worker`（`BoundedWorkerAlloc` 512 MiB 硬熔断 + 30s 超时强杀）；Android / iOS 走进程内有界执行器（单并发、64–96 MiB 内存预算、`CancellationToken` 协作取消） |
| `CDC-D6` | `files.read` 补齐与分页缓存 | `crates/codaRuntime/src/files/mod.rs` 的 `read` 遇到 21 种文档格式时走 `codaDocs::extract`，输出带页码/Sheet/幻灯片标记的结构化 Markdown 并支持 `offset`/`limit` 分页；按 `(canonicalPath, mtime, size)` 维护有界磁盘/内存短缓存（≤ 32 MiB），避免模型多次翻页重复解析 |
| `CDC-D7` | 协作空间附件提取与污点 | `codaWork` 的 `workspaceAttachmentRead` 对 PDF 与 Office 二进制附件支持经 `codaDocs::extract` 按需返回正文片段（上限可控、带 `truncated` 与 `untrusted: true`），保持既有污点传播与外传保护 |
| `CDC-D8` | 会话内存与并发上限 | 宿主维护全局 `DocSessionManager`：桌面最多 12 个活跃文档会话、总内存预算受限；移动端最多 2 个活跃会话（iOS 保守档 1 个）、切后台主动释放 Tile 缓存 |
| `CDC-D9` | 二进制帧替代大 Base64 JSON | `/api/docs/tile` 与 `/api/docs/asset` 恒返原始二进制流（`image/webp` / `image/png` / 紧凑 RGBA 帧）；`/api/docs/readRange` 支持按 `Accept: application/octet-stream` 返回列式紧凑二进制帧 |
| `CDC-D10` | `@coda/doc-editors` 宿主无关原则 | `packages/docEditors` 不导入任何 `apps/*`、不依赖特定路由或 Store；全部后端通信经 `DocTransport` 接口注入，视觉样式全部使用 `@coda/tokens` 变量，遵循 `docs/designSystem.md` 浅深双模式与 `narrowScreen`/`touchInput` 规范 |

---

## 2. `crates/codaDocs` 目录结构与公开入口

目录与文件名严格遵循全仓小驼峰规则（单单词优先，多词小驼峰）：

```text
crates/codaDocs/
├── Cargo.toml                   # 包名 coda-docs，登记于根 workspace
├── readme.md                    # 职责、feature、常用检查命令
├── benches/                     # criterion 性能基准（zip/xml/render/extract）
└── src/
    ├── lib.rs                   # 公开入口、Format 枚举、Feature 门控导出
    ├── error.rs                 # DocError（错误码、用户友好中文文案、HTTP 状态映射）
    ├── format.rs                # 21+ 文档格式魔数与扩展名分类（对齐 documentFormats.ts）
    ├── container/
    │   ├── mod.rs
    │   ├── zipReader.rs         # 流式 ZIP/ZIP64 中央目录索引、炸弹预检、按需单条目解压
    │   ├── zipWriter.rs         # 增量直通拷贝写回器（未改条目零重压缩直通复制）
    │   └── cfbf.rs              # OLE2/CFBF 复合文档只读解析（兼容 .doc/.xls/.ppt 嗅探与读取）
    ├── ooxml/
    │   ├── mod.rs
    │   ├── opc.rs               # [Content_Types].xml、*.rels 关系解析与路径规范化（防路径穿越）
    │   ├── xmlPatch.rs          # 流式 XML 扫描与字节区间级壳层增量补丁引擎
    │   └── theme.rs             # DrawingML 主题色板（clrScheme）、tint/shade/lumMod 与 EMU 换算
    ├── text/
    │   ├── mod.rs
    │   ├── fontProvider.rs      # 五端统一系统字体发现、内嵌字体注册与字形缓存
    │   ├── shaping.rs           # 纯 Rust 字形整形、回退链与度量计算
    │   └── layout.rs            # Unicode 断行、Bidi 重排与 CJK 避头尾排版原语
    ├── render/
    │   ├── mod.rs
    │   ├── displayList.rs       # 平台无关矢量绘制指令集（路径/文本/图像/裁剪/混合）
    │   ├── rasterizer.rs        # 纯 Rust SIMD CPU 2D 光栅化器（支持抗锯齿与常见 BlendMode）
    │   └── tileCache.rs         # 多线程 Tile 调度池与按字节预算淘汰的 LRU 缓存
    ├── sandbox/
    │   ├── mod.rs
    │   ├── executor.rs          # DocExecutor trait：桌面 worker 子进程 vs 移动有界执行器
    │   ├── worker.rs            # --coda-doc-worker 协议、BoundedWorkerAlloc、进程组超时强杀
    │   └── safeWrite.rs         # 基于 ScopedFiles/WriteQueue 的 CAS + 首次备份写回封装
    ├── extract/
    │   ├── mod.rs               # 统一纯文本/结构化 Markdown 抽取、分页切片与短缓存
    │   └── legacyBridge.rs      # 过渡期对照/兜底适配（各格式自研达标后移除）
    ├── session.rs               # 跨格式统一 DocSession trait 与会话管理器
    ├── word/                    # D1 落地（见 codaDocsWordDesign.md）
    ├── excel/                   # D2 落地（见 codaDocsExcelDesign.md）
    ├── formula/                 # D2 落地（见 codaDocsExcelDesign.md）
    ├── pdf/                     # D3 落地（见 codaDocsPdfDesign.md）
    └── ppt/                     # D4 落地（见 codaDocsPptDesign.md）
```

---

## 3. 六大纯 Rust 核心底座细化设计

### 3.1 `container`：高性能流式容器与直通写回

#### A. ZIP / ZIP64 按需读取与安全预检（`zipReader.rs`）
- **中央目录一次扫描建索引**：打开文件时只 `Seek` 到尾部窗口（末尾 22 B + 最多 64 KiB 注释）解析 EOCD 与 ZIP64 定位器，将全部条目元信息（规范化名称、压缩方法、压缩/未压长度、CRC32、本地头偏移、加密位）存入 `HashMap<CompactString, ZipEntryMeta>`。打开 100 MB 的 PPTX 只需读取尾部几十 KB，耗时 < 2 ms。
- **继承并强化安全预检**（对齐现 [`docExtract.rs`](../crates/codaRuntime/src/docExtract.rs) 逻辑）：
  - 拒绝条目数 > `10_000`；
  - 拒绝单条目解压后 > `64 MiB`、总解压 > `256 MiB`（移动端收紧为单条目 `16 MiB`、总解压 `48 MiB`）；
  - 拒绝 ZIP 加密位（返回明确中文提示「文档已加密，请先解除密码保护后重试」）；
  - 拒绝含 `..`、前导 `/`、反斜杠穿越或 NUL 字节的畸形条目名；
  - 实际流式解压时强制用 `Read::take(limit + 1)` 二次计数，防御声明长度造假的压缩炸弹。
- **按需条目解压**：支持 `readEntry(name)` 流式读取单个条目（支持 `Stored` 与 `Deflate`），未访问的媒体图片和未打开的幻灯片永不解压、不占内存。

#### B. 增量直通写回器（`zipWriter.rs`）
传统库修改 OOXML 时往往全量解压再全量重压缩，修改 50 MB 含高清图片的 DOCX/PPTX 的 1 个错别字耗时数秒且占百兆内存。自研 `ZipPassthroughWriter` 采用：
- `PatchPlan`：记录 `replace(name, newBytes)`、`insert(name, newBytes)`、`remove(name)` 三类变更；
- 遍历源 ZIP 条目：
  - 被 `remove` 的跳过；
  - 被 `replace` 的重算 CRC32 并按 Deflate 写入新流（对已知不可再压的 PNG/JPEG/MP4 使用 `Stored` 零压缩加速）；
  - **未改动的条目**：直接从源文件按 `localHeaderOffset` 复制已压缩原始字节流与原 CRC32 到输出流（保留精确压缩形态，仅更新目标偏移并重写中央目录）。
- 结果：修改 50 MB 含图 PPTX/DOCX 文本，实际 CPU 压缩量仅几十 KB，桌面端写盘 **< 50 ms**。

#### C. OLE2 / CFBF 只读解析（`cfbf.rs`）
- 纯 Rust 解析 512/4096 字节扇区、FAT、MiniFAT 与目录流，支持探测加密流（`EncryptedPackage` / `EncryptionInfo`）及提取旧版 `.doc`（`WordDocument`/`1Table`）、`.xls`（`Workbook`）、`.ppt`（`PowerPoint Document`）数据流供只读预览与一键升级现代 OOXML 格式。

---

### 3.2 `ooxml`：统一 OPC 与节点级壳层增量补丁

- **OPC 关系图（`opc.rs`）**：解析 `[Content_Types].xml`、根 `_rels/.rels` 与各部件 `.rels`，提供安全的相对目标路径解析（`resolveTarget(partPath, target)`，拒绝越出包根与 `TargetMode="External"` 自动出网访问）。
- **流式 XML 安全扫描与壳层补丁（`xmlPatch.rs`）**：
  - 基于 `quick-xml` 流式事件扫描，禁止 DTD 展开，硬限制嵌套深度（≤ 256）与单元素属性数（≤ 512）；
  - 扫描目标部件时，为每个顶层可编辑块（如 Word 的 `w:p`/`w:tbl`、PPT 的 `p:sp`/`p:pic`/`p:graphicFrame`）记录精确的**原字节范围 `Range<usize>`** 与稳定逻辑 ID；
  - 写回时，仅对 `dirty` 集合中的节点序列化新 XML 并按字节范围拼接替换，**未修改的节点、注释、命名空间前缀、扩展块与未知属性逐字节原样保留**；
  - 若文件结构发生整体重写（如新建文档或批量增删节点），自动维护对应的 `[Content_Types].xml` 与 `.rels` 一致性。
- **DrawingML 主题与单位（`theme.rs`）**：统一解析 `theme1.xml` 的 `a:clrScheme`（12 组主题色）、`a:fontScheme`（主/副字体及 EA/CS 东亚与复杂脚本字体）和色彩变换管线（`tint`/`shade`/`lumMod`/`lumOff`/`satMod`/`alpha`），统一提供 EMU（1 inch = 914,400 EMU）、Twip（1 pt = 20 twips）、Pt、Px 的精确换算。

---

### 3.3 `text`：五端统一字体发现、整形与排版

跨五端最容易翻车的是「字体缺失导致的方块字（Tofu）与行宽跑版」。设计要点：

1. **五端 `FontProvider` 适配表**：
   | 平台 | 系统字体发现策略 | 约束 |
   | --- | --- | --- |
   | **Windows** | 扫描 `%WINDIR%\Fonts` 与 `%LOCALAPPDATA%\Microsoft\Windows\Fonts`（只读 mmap/文件头扫描，不整文件加载进内存） | 启动后台建轻量索引缓存（family/weight/italic/script → path + faceIndex） |
   | **macOS** | 扫描 `/System/Library/Fonts`、`/Library/Fonts`、`~/Library/Fonts` | 支持 `.ttc` 集合索引与中文常见别名（苹方 / 宋体 / 黑体 ↔ SimSun / SimHei / Microsoft YaHei 映射表） |
   | **Linux** | 扫描 `/usr/share/fonts`、`/usr/local/share/fonts`、`~/.local/share/fonts`、`~/.fonts`（可选读 `fonts.conf` 别名） | 零 `libfontconfig.so` C 绑定，纯 Rust 路径扫描 |
   | **Android** | 扫描 `/system/fonts`、`/product/fonts`、`/system_ext/fonts`（优先识别 `NotoSansCJK`、`Roboto`） | 仅保留索引表，按需单面加载 + 字体句柄 LRU 淘汰（≤ 16 MiB） |
   | **iOS** | 扫描只读可读系统字体路径，并经 `coda-mobile` 极薄系统字体查询桥（`CTFontDescriptor` 获取系统字体的只读数据引用） | 不引入第三方 C 库，遵守 iOS 沙箱与低内存限制 |
2. **字体匹配与回退链**：
   - 优先级：**文档内嵌字体（PDF Embedded / OOXML Embedded） → 精确字体名匹配 → 跨平台度量等价别名表（如微软雅黑/宋体/黑体/Calibri/Arial/Times New Roman 在 macOS/Linux/Android/iOS 的等宽等价映射） → 按 Unicode Script 的系统 CJK/Latin/Emoji 回退字体**。
   - 字体元数据解析基于 `ttf-parser`（零拷贝只读解析 TrueType / OpenType / CFF 表，不复制整份字体文件）。
3. **纯 Rust 文本整形与排版（`shaping.rs` + `layout.rs`）**：
   - 解析 `cmap`、`hmtx`、`kern` / 基础 `GPOS`/`GSUB` 连字与字距，支持拉丁/CJK/标点挤压与常见脚本；
   - 基于 UAX #9（`unicode-bidi`）与 UAX #14（`unicode-linebreak`）实现混合双向文本与中英文混排断行，并叠加中文避头尾标点规则；
   - 维护进程/会话级 `GlyphCache`（key: `(fontId, glyphId, quantizedSizePx, subpixelBin)` → 栅格化 Alpha Mask），受严格内存上限控制。

---

### 3.4 `render`：纯 Rust SIMD 2D 光栅化与 Tile 缓存

- **统一绘制指令（`DisplayList`）**：PDF 内容流、PPT SlideIR、Word 分页引擎均翻译为同一套不可变 `DisplayList`（命令紧凑连续存储，支持区域裁剪 Bounding Box 剔除）：
  - `FillPath` / `StrokePath`（非零与奇偶填充规则、线帽/连接/虚线、线性与径向渐变）；
  - `DrawGlyphRun`（走 `GlyphCache` 高速位图混合，超大字号走轮廓路径填充）；
  - `DrawImage`（双线性/Lanczos 缩放、支持 Alpha/SoftMask、色彩空间转换至 sRGB premultiplied RGBA8）；
  - `PushClip` / `PopClip`、`PushLayer(opacity, blendMode)` / `PopLayer`（支持 Normal / Multiply / Screen / Overlay / Darken / Lighten 等高频 PDF/DrawingML 混合模式）。
- **纯 Rust SIMD CPU 光栅化器（`rasterizer.rs`）**：
  - 扫描线解析抗锯齿（Analytic AA）+ 透明预乘 Porter-Duff 混合；
  - 在 `x86_64`（AVX2/SSE2）与 `aarch64`（NEON，覆盖 Apple Silicon、Android、iOS）提供 SIMD 像素混合快路径，纯 Rust 标量实现作为通用后备，全平台结果完全一致。
- **多线程 Tile 渲染池与缓存（`tileCache.rs`）**：
  - 页面按逻辑 Tile 网格切分（桌面默认 `512×512` 物理像素，移动端默认 `256×256` 物理像素）；
  - 桌面端按并发上限（如 `min(cores / 2, 4)`）并行光栅化可视区内 Tile，优先级队列支持**滚动时即时取消已滚出视口的旧 Tile 任务**（`CancellationToken`）；
  - 编码输出：纯色/线稿为主的页面快速编码无损 PNG，照片密集 Tile 支持高速压缩；本机高帧率场景可选直接返回紧凑 RGBA 帧省去编解码耗时；
  - 多级内存预算 LRU：桌面 Tile 缓存上限 128 MiB，Android 上限 32 MiB，iOS 上限 24 MiB。

---

### 3.5 `sandbox`：双模隔离执行器与统一防损写回

#### A. 执行调度器（`executor.rs` + `worker.rs`）
- **桌面模式（`#[cfg(feature = "desktopWorker")]`）**：
  - 将现 `apps/desktop/shell/src/main.rs` 中的 `--coda-doc-extract-worker` 演进为统一的 `--coda-doc-worker`，保留并复用已验证的 `BoundedWorkerAlloc`（512 MiB 硬堆限，超限 `_exit(74)` / `ExitProcess(74)`）、清空宿主环境变量、`coda_core::supervisor::processGroup` 独占进程组 / Job Object 与 30s 超时强杀；
  - 并发信号量：最多 2 个重型解析/渲染 worker 常驻复用（短空闲 60s 自动退出释放内存），最坏峰值严格 ≤ 1 GiB；
  - 通信协议：基于 stdin/stdout 长度前缀二进制帧（支持单 worker 多请求复用与请求级取消帧）。
- **移动端模式（Android / iOS）**：
  - 进程内单并发/低并发 `BoundedInProcessExecutor`；
  - 每次解析与渲染前显式核对输入文件大小上限（如默认单文件 ≤ 32 MiB，超限时进入只读流式分页降级模式）、累计解压字节计数器与 Tile 预算计数器；
  - 全链路穿插 `CancellationToken` 检查点，页面切换或 App 退后台时毫秒级中止并释放缓冲。

#### B. 统一防损写回封装（`safeWrite.rs`）
所有原位写回统一经过 `SafeDocWriter`：
1. 校验调用方已持有工作区写租约（`Leases::assertWrite`，协作空间文档则走协作空间 CAS）；
2. 在 `WriteQueue`（`LockKind::Write`）临界区内读取当前磁盘字节并计算 SHA-256，与入参 `expectedRevision` 比对；不一致立即返回 `409 Conflict`（`ESTALE`），绝不盲写；
3. **首次原位覆写备份**：检查工作区 `.coda/docBackups/<sha256前12位>-<安全文件名>` 是否存在；若无则先原子写入原件备份（总备份目录超过 200 MiB 时按最旧访问时间清理非活跃备份）；
4. 调用 `ScopedFiles::write(..., WriteMode::Atomic, Some(&expectedSha256))` 原子替换落盘，并返回新 `revision`。

---

## 4. 全仓读取断层修复与既有模块迁移（D0 立即交付）

D0 结束时，必须完成以下 4 处既有代码的无缝接入与去重：

1. **修复原生 `files.read` 断层**（[`crates/codaRuntime/src/files/mod.rs`](../crates/codaRuntime/src/files/mod.rs) 与 [`catalog.json`](../crates/codaRuntime/src/files/catalog.json)）：
   - 在 `image::read` 判断之后、`output::page` 之前，调用 `codaDocs::format::classifyFile(path, "")`；
   - 若命中 21 种文档格式，调用 `codaDocs::extract::extractToMarkdownPaged(path, bytes, offset, limit)`（带 `(path, mtime, size)` 有界缓存），返回带 `<!-- page: N -->` / `## Sheet: ...` / `## Slide N` 结构标记的 Markdown 分页文本；
   - 同步更新 `crates/codaRuntime/src/files/catalog.json` 中 `read` 的工具说明，使提示词、工具声明与实际实现三者完全一致；
   - 若遇到加密文档或需 OCR 的扫描版 PDF，返回清晰结构化中文提示（不吐二进制乱码）。
2. **迁移 `docExtract.rs` 并接入 `/api/ai/generate`**：
   - 将 [`crates/codaRuntime/src/docExtract.rs`](../crates/codaRuntime/src/docExtract.rs) 迁入 `crates/codaDocs/src/sandbox/` 与 `extract/`；
   - `crates/codaRuntime/src/routes/ai/generate.rs` 直接调用 `coda_docs::extract`，保持 100 MB 输入 / 4 MiB 单文件输出 / 8 MiB 累计输出契约完全兼容。
3. **升级协作空间 `workspaceAttachmentRead`**（[`crates/codaWork/src/tools.rs`](../crates/codaWork/src/tools.rs)）：
   - 新增可选参数 `extractText: boolean`（默认 `true`）与 `offset`/`limit`；
   - 对 PDF / Word / Excel / PPT 附件，除返回 `mime` 与 `sizeBytes` 元数据外，经 `codaDocs::extract` 抽取安全长度上限内的文本正文并保持 `untrusted: true`（继续触发污点标记）。
4. **为 `codaScience` 腾挪共用接口**：
   - D0 先在 `codaDocs` 暴露统一 `extract` 与 `container` 接口，`codaScience` 移除对 `anydoc` 的直接重复调用；D1/D3 再把 `manuscriptFormat.rs` 的通用 DOCX 引擎与 PDF 文本/光栅化彻底下沉进 `codaDocs`。

---

## 5. `/api/docs/*` 统一会话协议规范

### 5.1 会话打开与能力矩阵（`POST /api/docs/open`）

请求体（工作区文件与协作空间附件共用统一 `source` 联合类型）：
```json
{
  "source": { "kind": "workspaceFile", "directory": "<cwd>", "path": "reports/q4.xlsx" }
}
```
（也支持 `{ "kind": "workspaceAttachment", "workspaceId": "...", "attachmentId": "..." }`，只读预览；移动端本地离线打开走同构参数经 `DocTransport` 直调本地引擎。）

响应体：
```json
{
  "code": 200,
  "data": {
    "sessionId": "ds_01J...",
    "format": "xlsx",
    "kind": "excel",
    "revision": "sha256:...",
    "sizeBytes": 1248000,
    "capabilities": {
      "canPreview": true,
      "canEditInPlace": true,
      "canExport": ["xlsx", "csv", "pdf"],
      "canSearch": true,
      "readOnlyReason": null,
      "roundtripBlockers": []
    },
    "meta": {
      "title": "Q4 经营数据",
      "pageCount": null,
      "sheets": [{ "id": "s1", "name": "总览", "rowCount": 12000, "colCount": 36 }]
    }
  },
  "message": "ok"
}
```

### 5.2 二进制 Tile 与紧凑帧约定

- **`GET /api/docs/tile`**：
  - 查询参数：`sessionId`、`page`（1-based）、`zoom`（0.25–4.0 离散化分档防缓存击穿）、`dpr`（1/2/3）、`x`、`y`、`w`、`h`、`format`（`webp` | `png` | `rgba`）；
  - 响应头：`Content-Type`、`X-Doc-Revision`、`X-Tile-Width`、`X-Tile-Height`、`X-Content-Type-Options: nosniff`、`Cache-Control: private, no-store`；
  - 跨端接力模式下自动协商压缩格式（优先 WebP / 压缩 PNG），本机直连大缩放图可选 `rgba` 零编码直传。
- **错误码规范**：对齐 `docs/developerWhitepaper.md` §2.5（`400` 损坏或不支持格式、`403` 越权或加密受限、`404` 文件/会话不存在、`409` `ESTALE` 版本冲突或租约冲突、`413` 超大小上限、`422` 存在不可无损特性需确认另存、`503` worker 不可用）。

---

## 6. 共享前端包 `packages/docEditors`（`@coda/doc-editors`）基础架构

### 6.1 职责与依赖边界

- **目录**：`packages/docEditors/`（`package.json` 名称 `@coda/doc-editors`）；
- **对等依赖**：与宿主及 `@coda/workbench` 共用 `vue`、`@coda/i18n/vue`、`@coda/tokens`、`@tabler/icons-vue`（编辑 Word 时按需复用宿主已加载的 `codaTiptapHost`）；
- **严禁直接导入**：不导入 `apps/*`、不导入 `@coda/workbench` / `@coda/science` / `@coda/harness` 内部源码；
- **按需拆包**：提供 4 个独立子入口（`@coda/doc-editors/word`、`excel`、`pdf`、`ppt`）及统一按格式动态路由组件 `<docViewerHost />`，未打开对应文档时零脚本加载。

### 6.2 `DocTransport` 五端传输抽象

```ts
export interface DocTransport {
  readonly platform: "desktop" | "android" | "ios" | "relay";
  open(source: DocSource, signal?: AbortSignal): Promise<DocOpenResult>;
  close(sessionId: string): Promise<void>;
  readRange<T = unknown>(req: DocRangeRequest, signal?: AbortSignal): Promise<T | ArrayBuffer>;
  fetchTile(req: DocTileRequest, signal?: AbortSignal): Promise<{ bitmap: ImageBitmap; revision: string }>;
  fetchAsset(sessionId: string, assetId: string, signal?: AbortSignal): Promise<Blob>;
  patch(req: DocPatchRequest, signal?: AbortSignal): Promise<DocPatchResult>;
  search(req: DocSearchRequest, signal?: AbortSignal): Promise<DocSearchResult>;
  exportDoc(req: DocExportRequest, signal?: AbortSignal): Promise<DocExportResult>;
}
```

三种标准实现由宿主层提供（`@coda/doc-editors` 只消费接口）：
- `createHttpDocTransport`：桌面本机、Android 本机与跨端接力（接力自动启用带宽友好 Tile 格式）；
- `createNativeBridgeDocTransport`：iOS 离线本机模式直连 `coda-mobile` Tauri Command。

### 6.3 五端统一手势视口核（`packages/docEditors/src/core/`）

为 PDF、PPT 与 Excel Canvas 提供同一套 60/120fps 交互底层：
- **Pointer Events 统一手势状态机**：单指平移 + 惯性衰减、双指捏合围绕焦点缩放（Pinch-to-Zoom，同步避免触发布局重排，先 CSS transform 实时跟手再防抖拉取高清 Tile）、双击智能适配页宽/100%、桌面 Ctrl/Cmd+滚轮无级缩放与触控板捏合；
- **虚拟视口与取消调度**：仅保留可视页 + 上下各 1 页预取，快速滑动时立即 `AbortController.abort()` 取消已滑出视口的 Tile 请求；
- **辉光设计系统双端自适应**：
  - 桌面宽屏：顶部紧凑工具条 + 可折叠左/右侧栏 + 完整快捷键（`Cmd/Ctrl+S`、`Z`、`Shift+Z`、`F`、`+/-`）；
  - 移动窄屏（`narrowScreen` / `touchInput`）：底部浮动主工具条 + 底部抽屉属性/大纲/Sheet 切换器 + ≥ 44px 触控热区 + 虚拟键盘弹出自动调整视口底部安全区。

---

## 7. D0 验收清单与后续专项优化方向

### 7.1 D0 验收标准

1. **五端编译全绿**：
   - `cargo check --workspace --locked`（含 `coda-docs` 全 feature、`product-bot`、`product-work`、`product-science`、`product-harness` 裁剪组合）；
   - `cargo check --locked -p coda-desktop --lib --target aarch64-linux-android`；
   - `cargo check --locked -p coda-mobile --features docs`（含 iOS 目标校验配置）。
2. **单元测试与安全测试**：
   - ZIP 炸弹（高压缩比、超条目数、伪造未压长度、`..` 路径穿越）、加密 ZIP、畸形 XML（XXE / 超深嵌套）全部被拒绝且宿主进程不崩溃、内存不泄漏；
   - `ZipPassthroughWriter` 修改 50 MB 含图测试包中单个 XML 节点：保存耗时 < 100 ms、未改图片条目字节与 CRC32 逐位一致；
   - `files.read` 对真实 `.docx`/`.xlsx`/`.pdf`/`.pptx` 返回清晰结构化 Markdown 并支持 `offset`/`limit` 分页；`workspaceAttachmentRead` 正确抽取正文且保留 `untrusted: true`。
3. **前端骨架验证**：
   - `@coda/doc-editors` 独立 `typecheck` 与构建通过，不引入 `apps/*` 依赖；
   - 桌面与移动视口（393×852）验证统一手势视口核缩放、平移、取消调度与浅深双模式样式。

### 7.2 D0 后续可独立执行的专项优化项

- **SIMD 光栅化深度加速**：针对 `aarch64` NEON 与 `x86_64` AVX2 编写专门的扫描线填充与 Porter-Duff Alpha 合成微基准与优化；
- **零拷贝共享内存 Tile 通道**：桌面端评估以本地共享内存/自定义 Tauri 协议替代回环 HTTP 传递 Raw RGBA Tile，进一步压低高刷屏（120Hz）4K 缩放延迟；
- **字体索引冷启动持久化**：将系统字体索引持久化至数据目录缓存并按目录 `mtime` 增量更新，冷启动字体发现降至 < 5 ms。
