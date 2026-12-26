# `coda-docs`（`crates/codaDocs`）

Coda 通用原生文档引擎的基础能力层独立 crate，隶属于客户端根 Cargo workspace（详见 [`docs/codaDocsDesign.md`](../../docs/codaDocsDesign.md)、[`docs/codaDocsCoreDesign.md`](../../docs/codaDocsCoreDesign.md) 与 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)）。本 crate 只依赖 `coda-core`，不依赖任何产品 crate，按 Cargo feature 供 `coda-work`、`coda-science`、`coda-runtime` 与 `apps/desktop/shell` 复用。

## Cargo Features

| Feature | 默认 | 依赖与职责 |
| --- | --- | --- |
| `read` | 是 | 格式识别（`format`）、错误映射（`error`）、抽取上限与进程内有界缓存（`extract`）；跨平台可编译（非桌面平台抽取返回明确不支持提示） |
| `ooxml` | 否 | 启用 `read` + `zip`、`cfb`、`quick-xml`、`flate2`、`crc32fast`、`rayon`：安全 ZIP/CFBF 容器与原样拷贝写回（`container`）、OPC / 安全 XML 扫描 / 字节区间局部写回 / `docProps` / DrawingML 主题与单位换算（`ooxml`） |
| `session` | 否 | 启用 `ooxml` + `coda-core/storage` + `uuid`：单文件单会话管理器（`DocSessionManager`）、权威操作日志与撤销重做（`opLog`）、多路复用事件总线（`events`）、原件备份（`backup`）与安全流式写回（`safeWrite`） |
| `render` | 否 | 启用 `vello_cpu`、`kurbo`、`harfrust`、`skrifa`、`fontdb`（仅 `std`/`fs`，不链 fontconfig）、`unicode-linebreak`、`unicode-bidi`、`image`（仅 `png`/`jpeg`）：纯 Rust 文字整形与排版（`text`）及 2D 矢量光栅化与分片缓存（`render`） |
| `pdf` | 否 | 启用 `session` + `render` + `hayro 0.10` / `lopdf 0.45` / `krilla 0.8.2`（`raster-images`）+ `base64`（纯 Rust 零 C 依赖）：原生 PDF 查看、Tile 与整页预览、多列文本层、10 类标准批注与 `/AP /N` 外观流、AcroForm 填表与拍平、页面旋转/重排/整份重写删除/跨文件提取合并拆分、水印/书签/元数据增量写回、数字签名与 DocMDP 检测、加密 PDF 增量与未加密另存以及 Markdown/Word/Excel → PDF 生成 |
| `word` | 否 | 启用 `ooxml` + `session`（零新增 crate）：原生 Word 引擎（`word`），含结构化 DocIR、稳定块 ID、ECMA-376 样式级联、DOCX/DOCM/DOTX 安全读取、跨块结构配对修正、字节区间局部写回与属性三方合并、原生修订/嵌套批注、从零生成以及 `.doc`/`.rtf`/`.odt`/HTML 兼容读取与升级 |
| `excel` | 否 | 启用 `ooxml` + `session` + `calamine 0.40` + `rust_xlsxwriter 0.105`（`constant_memory`）+ `chrono`（纯 Rust 零 C 依赖）：原生 Excel 16 字节 NaN-boxed 紧凑网格、自适应分块与 100 个 P0 函数增量依赖图公式引擎（`excel`、`formula`），含按行局部写回、`inlineStr`、`calcChain.xml` 删除与 `fullCalcOnLoad="1"`、`EXVP` 视口二进制帧、`.xls`/`.xlsb`/`.ods` 只读预览、CSV/TSV 编码与分隔符嗅探及调研双表 `.xlsx` 导出 |
| `ppt` | 否 | 启用 `ooxml` + `session` + `render` + `base64`（零新增外部 crate、零 C 依赖）：原生 PPT 引擎（`ppt`），含 `SlideIR`、`ElementKey { shapeId, order }` 消歧、四级 ECMA-376 继承、数据驱动 187 种 ECMA-376 预设形状与 `a:custGeom`、SmartArt `drawingN.xml` 与复杂对象保留、局部写回、`VelloRasterizer` 2D 光栅化与 `krilla` PDF 导出、4 主题 × 8 版式模板生成与溢出缩字拆页及旧版 `.ppt`/`.pps`/`.pot`/`.odp` 只读大纲升级 |
| `desktopWorker` | 否 | 启用 `read`、`coda-core/supervisor` 以及桌面目标下的 `anydoc`、`lopdf`、`pdf-inspector`，承载一次性抽取/光栅化子进程（`--coda-doc-extract-worker`）、`BoundedWorkerAlloc` 与 Science PDF 探测/栅格化；与 `session` 同时启用时额外承载常驻文档会话子进程（`--coda-doc-session-worker`） |
| `full` | 否 | `read` + `ooxml` + `session` + `render` + `pdf` + `word` + `excel` + `ppt` |

## 模块结构与公开入口

| 模块 | 所属 feature | 核心职责 |
| --- | --- | --- |
| `error` | 始终 | `DocError` 错误结构（HTTP 状态码、错误码、中文文案与可选结构化 `data` 负载，遵循白皮书 §2.5） |
| `format` | 始终 | 24 种二进制 / 格式文档扩展名与 MIME 映射（含 `.dotx` / `.xltx` / `.potx`，对齐 `packages/contracts/src/documentFormats.ts`）、零解压宿主侧魔数探测（`detectBinaryDocument` / `detectBinaryDocumentByMagic`）与纯文本严格解码（`decodeTextBytes`） |
| `text` | `render` | `FontProvider` / `SystemFontProvider`（跨平台字体扫描、mtime 索引缓存、精确/度量等价/CJK 别名表与 CID 集合回退；Linux 覆盖 XDG / NixOS 字体目录、大型可变 CJK `.ttc` 与 cmap 字形覆盖核验）、`Shaper`（`harfrust` + `skrifa` 整形与 16 MiB 字形轮廓缓存）与 `layoutParagraph`（UAX #9 双向、UAX #14 断行、CJK 避头尾、标点挤压，Linux 支持缺失字形按子段回退） |
| `render` | `render` | `Rasterizer` trait / `DisplayList` / `VelloRasterizer`（基于 `vello_cpu 0.4`）、RGBA/PNG/JPEG 编码器、`TileCache`（128 MiB LRU）与受控并发瓦片渲染（`min(CPU/2, 4)`） |
| `pdf` | `pdf` | `PdfBackend` / `HayroPdfBackend`（`hayro 0.10`：密码解密、CJK CMap 字体解析、0.5× 预渲染与 512×512 仿射 Tile、500k 操作符上限、多列文本层、正则检索、安全链接过滤与扫描页探测）、`PdfSession`、`annot`/`form`/`pageOps`/`incremental`/`rewrite`/`signature`/`writer`（10 类标准批注 `/AP /N`、AcroForm 填写与拍平、旋转/重排/删除/水印/书签/元数据增量追加、`ScopedFiles::appendWithCas` 单遍 CAS 落盘、整份重写物理清除删页与提取/拆分/合并、数字签名与 DocMDP 检测、`krilla 0.8.2` 原生 PDF 生成与跨格式导出） |
| `word` | `word` | `WordSession` 与 `ir`/`ids`/`styles`/`docxReader`/`crossBlock`/`docxPatcher`/`trackChanges`/`docxWriter`/`compat`：`w14:paraId` 稳定块 ID、ECMA-376 样式与编号级联、`PreservedOpaque` 复杂块与格式/表格修订分档保护、跨块结构配对与 `sectPr` 修正、字节区间局部写回与属性三方合并、原生 `w:ins`/`w:del` 修订与 `comments*` 嵌套批注、DocIR/Markdown 从零生成 `.docx`、`.docm → .docx` 宏剥离及 `.doc`/`.rtf`/`.odt`/HTML 兼容读取 |
| `excel` | `excel` | `WorkbookSession` 与 `grid`/`style`/`numFmt`/`xlsxReader`/`legacyReader`/`csv`/`xlsxPatcher`/`xlsxWriter`/`wireFrame`：16 字节 `PackedCell`、自适应分块、`StringPool`、`MergeIndex`、ECMA-376 样式与 1900/1904/中文数字格式（`[DBNum1..3]`、`[$-804]`、`aaa`/`aaaa`）、按 Sheet 懒加载流式解析与 `<row>` 字节区间定位、按行局部写回（`inlineStr`、删 `calcChain.xml` + `fullCalcOnLoad="1"`、原样保留图表/透视表/条件格式/VBA/未重算 `<v>`）、`calamine` 旧格式只读、`rust_xlsxwriter` 流式写出与调研双表导出、CSV/TSV 嗅探与防公式注入转义及 `EXVP` 视口二进制帧 |
| `formula` | `excel` | `FormulaBackend` trait 与自研 `NativeFormulaEngine`（`lexer`/`parser`/`graph`/`eval`/`functions/{math,stat,logic,lookup,text,date}`）：O(公式数) 直接+区域依赖图、易变函数集合、Kahn 拓扑层与循环引用/迭代计算、100 个 P0 Excel 函数、`_xlfn.` 往返、`CDE-D5` 未支持缓存值保护与 `possiblyStale` 传播、增删行列公式与合并区引用重写 |
| `ppt` | `ppt` | `PptSession` 与 `ir`/`cascade`/`presetGeom`/`presetShapeDefinitions.dat`/`smartArt`/`pptxReader`/`pptxPatcher`/`pptxRender`/`pptxGenerator`/`compat`：四级继承（Theme→SlideMaster→SlideLayout→Slide、`clrMap`/`clrMapOvr`、`p:ph` 与 `+mj-ea`/`+mn-ea`）、数据驱动 187 种 ECMA-376 预设形状与 17 种公式求值、`ElementKey { shapeId, order }` 同页重复 ID 严格消歧、SmartArt `diagrams/drawingN.xml` 与 `PreservedObject`/`p:timing`/`p:transition` 保留、字节区间局部写回与未改页 `raw_copy_file`、全部 9 组 `ppt.*` 操作、2D 瓦片/PNG 渲染与 `krilla` PDF 导出、4 主题 × 8 版式模板生成与溢出缩字拆页及 `.ppt`/`.pps`/`.pot`/`.odp` 只读大纲升级 |
| `extract` | `read` / `desktopWorker` | 桌面受监督一次性抽取与光栅化子进程（`tryRunDocExtractWorker`、`BoundedWorkerAlloc`、`extractDocumentText`、`rasterizePdfPages`）、进程内 LRU 短缓存（`32 MiB`，不落盘）与 `pdfProbe`（`inspectPdf*`、`extractPdfTextLayer*`、`probePdfDoiText*`） |
| `container` | `ooxml` | `ZipPackage`（安全预检、OPC 大小写无关去重拦截、本地头与中央目录一致性核验、按需解压、未改条目 `raw_copy_file` 原样拷贝、>4 MiB 部件 1 MiB 分块并行 Deflate 与 `writePatchedToStream` 流式写出）与 `cfbf`（OLE2 / CFBF 只读解析与加密 OOXML 探测） |
| `ooxml` | `ooxml` | `opc`（`ContentTypes`、`Relationships`、`resolveOpcTarget` 与 `validateSafeXml` 禁 DTD/XXE、嵌套深度 ≤ 256、属性 ≤ 512）、`xmlPatch`（字节区间局部替换、跨块结构配对检查与属性三方合并）、`docProps`（`docProps/core.xml` 与 `app.xml` 局部修补）与 `theme`（DrawingML 配色变换与 EMU/Twip/Pt/Px 换算） |
| `sandbox` | 公开入口（`session` + `desktopWorker` 桌面下启用实装） | `--coda-doc-session-worker` 隐藏会话子进程与 `SessionWorkerClient`：长度前缀帧协议（`CDS1`）、取消帧、每 2 秒心跳/堆用量上报与 30 秒无进度强杀看门狗 |
| `session` | `session` | `DocSessionManager`（同规范路径单会话复用，区分只读预览、可写编辑器和工具临时引用、首次编辑生成私有快照、常驻子进程 ≤ 4 与总堆用量 ≤ 1 GiB LRU 挂起/恢复、崩溃自动重建并重放操作日志、同一操作连续两次崩溃丢弃）、`DocOpLog`（事务合并与权威撤销/重做）、`DocEventBus`、`backup`（工程 `.coda/docs/backups/` 或普通目录 `<dataDir>/docBackups/`，`WriteMode::Exclusive` 保留原件 + `.gitignore`）与 `safeWrite`（`Leases::assertWrite` + `WriteQueue(LockKind::Write)` SHA-256 CAS + `ScopedFiles::writeStreamingAtomic`）；Linux 下会话临时目录与备份目录收紧为 `0o700`，快照与备份文件收紧为 `0o600` |

## 安全边界与硬上限

- **隔离执行**：桌面所有不可信二进制文档抽取、打开、编辑与序列化均在隔离受限子进程内运行——清空宿主环境变量（Windows 仅保留系统根目录，Linux 经 `coda_core::linuxEnv::applyIsolatedWorkerEnv` 保留最小动态库与字体目录白名单）、无凭据、由 `coda_core::supervisor::processGroup` 独占进程组 / Job Object 托管、`BoundedWorkerAlloc` 512 MiB 物理堆硬上限（超限退出码 74，Linux 64 位辅以 `RLIMIT_AS` 4 GiB 虚存上限兼容 GTK/glibc 映射）；一次性抽取上限 30 秒 / 并发 2，会话子进程常驻 ≤ 4 / 合计堆用量 ≤ 1 GiB / 按请求 30 秒心跳看门狗。
- **容器与 XML 上限**：ZIP 条目 ≤ 10,000、单条目解压 ≤ 64 MiB、总解压 ≤ 256 MiB、`Read::take(limit + 1)` 二次计数；拒绝加密位、路径穿越、OPC 忽略大小写重名与 LFH/CD 不一致；XML 禁 DTD 与外部实体、深度 ≤ 256、单元素属性 ≤ 512；内嵌资源读取强制拒绝 SVG/HTML。
- **许可与零 C 构建红线**：遵循 `CD-D2` / `CD-D3`，仅引入许可白名单内纯 Rust 依赖，除经 `coda-core` 既有传递链外不得新增 C/C++ 构建路径；测试、样本与基准位于仓库外，不在本 crate 内建测试模块或样本夹。

## 常用检查命令

```sh
cargo check --locked -p coda-docs --all-features
cargo clippy --locked -p coda-docs --all-features -- -D warnings
cargo clippy --locked -p coda-docs --no-default-features --features read -- -D warnings
cargo clippy --locked -p coda-docs --no-default-features --features "read,desktopWorker" -- -D warnings
cargo clippy --locked -p coda-docs --no-default-features --features ooxml -- -D warnings
cargo clippy --locked -p coda-docs --no-default-features --features session -- -D warnings
cargo tree --locked -p coda-docs --all-features -e normal,build
```
