# Coda 通用文档引擎底座设计（D0a–D0c 与文字渲染底座）

> 状态（2026-12-12）：D0a（读取修复）、D0b（画布 `fileNode` 基础版）、D0c（会话与写回骨架）以及随 D1–D3 建立的 `text`/`render` 底座、`/api/docs/*` 全部 11 条路由（含 `tile`、`search`、`create`、`export` 与 `EXVP` 二进制视口帧）与 `@coda/doc-editors` 的 `core`/`viewer`/`word`/`excel` 子入口均已实现（待三端实机 GUI 验收）。本文档隶属 [`docs/codaDocsDesign.md`](./codaDocsDesign.md) 系列，负责 `crates/codaDocs` 的公共底座、全仓读取修复、`/api/docs/*` 会话协议与共享前端包 `packages/docEditors`（`@coda/doc-editors`）基础框架。
> 权威边界：全局架构、依赖与许可、分期与性能预算服从 [`docs/codaDocsDesign.md`](./codaDocsDesign.md)；全仓规范服从 [`AGENTS.md`](../AGENTS.md) 与 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)；视觉与交互服从 [`docs/designSystem.md`](./designSystem.md)。

---

## 1. 范围与核心决策

### 1.1 阶段划分

| 阶段 | 交付 | 本文章节 |
| --- | --- | --- |
| **D0a 读取修复** | `docExtract.rs` 下沉为 `crates/codaDocs`（`read` feature）；接 `files.read` 与 `workspaceAttachmentRead`；改正附件提示词与工具说明；Science 进程内的 PDF / `.doc` 解析改走抽取子进程 | §4 |
| **D0b 画布 `fileNode` 基础版** | 画布接受四类文档拖放，生成带图标、文件名、大小与 `FILE` 输出的节点 | §5 |
| **D0c 会话与写回骨架** | `container` / `ooxml` / `session` / `sandbox`、`coda-core` 流式原子写入、会话子进程协议、`/api/docs/*` 最小集与事件流、`@coda/doc-editors` 的 `core` 与注入契约；以「改 OOXML 文档属性」打通端到端 | §3、§6、§7 |
| **随 D1 建立** | `text` 与 `render` 底座（字体发现、整形、断行、光栅化、Tile 调度） | §8 |

D0a 与 D0b 互不依赖，可并行；D0a 不依赖会话骨架，合入即修复线上读取缺陷。

### 1.2 关键决策（`CDC-D1` ～ `CDC-D12`）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `CDC-D1` | ZIP 读取与原样拷贝写回 | 基于 `zip` crate 读写，自研安全预检；未改条目用 `raw_copy_file` 原样拷贝压缩字节与 CRC32，只重新压缩改过的部件；大部件分块并行压缩 |
| `CDC-D2` | OOXML 局部写回 | Word / Excel / PPT 共用 `ooxml::xmlPatch`：按原字节区间替换脏块，未触碰的字节原样保留；格式模块登记跨块结构并做配对检查，脏块内按属性三方合并，不能安全合并时整块降级为只读原样保留 |
| `CDC-D3` | 会话与编辑模型 | 同一文件同一时刻一个会话；编辑操作只改内存会话，`sessionVersion` 单调递增；撤销重做以 Rust 会话操作日志为准；保存时才对磁盘版本做 CAS |
| `CDC-D4` | 单一写者与 Agent 协同 | 人与 Agent 的改动都经 `DocSessionManager` 进入同一会话、串行执行并标明来源；会话文件并入现有「正在打开的文档」写保护；会话变化经 `/api/docs/events` 推送 |
| `CDC-D5` | 隔离执行 | 一次性抽取沿用现有抽取子进程；可编辑或查看的会话一个会话一个子进程（常驻 ≤ 4，合计堆用量超过 1 GiB 挂起最久未用的会话）；按请求心跳看门狗；子进程崩溃后自动重开并重放操作日志 |
| `CDC-D6` | 安全写回与原件备份 | `coda-core` 新增流式原子写入；首次覆写前按路径哈希备份原件，不自动淘汰；普通文件夹不建 `.coda/`，备份放应用数据目录 |
| `CDC-D7` | `files.read` 读取文档 | 工具在 `spawn_blocking` 之前识别文档格式并等待抽取子进程，结果沿用现有行分页；抽取结果按 `(规范路径, 大小, mtime)` 进程内缓存（合计 ≤ 32 MiB，不落盘） |
| `CDC-D8` | 协作空间附件读取 | `workspaceAttachmentRead` 对 PDF / Office 附件按需抽取正文，带 `truncated` 与 `untrusted: true`，保持既有污点传播 |
| `CDC-D9` | Science 收口 | Science 在宿主进程内直接调用 `lopdf` / `pdf-inspector` / `anydoc` 的地方改为向抽取子进程发请求，`coda-science` 不再直接依赖这三个 crate |
| `CDC-D10` | 二进制传输 | Tile 与媒体只走二进制流（RGBA / PNG / JPEG，不用有损 WebP）；`readRange` 可按 `Accept: application/octet-stream` 返回紧凑帧 |
| `CDC-D11` | 前端包边界 | `@coda/doc-editors` 拆为宿主自带的 `viewer` 与随 Work 模块的编辑器子入口；不导入 `apps/*`；传输、视口信号、TipTap 与提示经 `DocHost` 注入；组合输入期间不触发跳格与提交 |
| `CDC-D12` | 文字与渲染底座 | 随 D1 建立：`Rasterizer`（`vello_cpu`，备选 `tiny-skia`）、`Shaper`（`harfrust` + `skrifa`）、桌面三端 `FontProvider`；Tile 512×512，渲染与 Tile 缓存都在会话子进程内 |

---

## 2. `crates/codaDocs` 目录结构与 feature

目录与文件名遵循全仓小驼峰规则；方括号为所属 feature 与首个阶段：

```text
crates/codaDocs/
├── Cargo.toml                 # 包名 coda-docs，登记于根 workspace
├── readme.md                  # 职责、feature、依赖与 fork 说明、常用检查命令
└── src/
    ├── lib.rs                 # 公开入口与 feature 门控导出
    ├── error.rs               # DocError（错误码、中文文案、HTTP 状态映射）
    ├── format.rs              # 格式魔数与扩展名分类（对齐 documentFormats.ts）
    ├── extract/               # [read · D0a] 由 docExtract.rs 迁入
    │   ├── mod.rs             # 抽取入口、上限、并发信号量与进程内短缓存
    │   ├── worker.rs          # --coda-doc-extract-worker 请求与应答
    │   └── pdfProbe.rs        # Science 用的 PDF 检测、逐页文本层、DOI 线索
    ├── container/             # [ooxml · D0c]
    │   ├── mod.rs
    │   ├── zipPackage.rs      # 安全预检、按需读取、原样拷贝写回、分块并行压缩
    │   └── cfbf.rs            # OLE2 / CFBF 只读（基于 cfb），加密包探测
    ├── ooxml/                 # [ooxml · D0c]
    │   ├── mod.rs
    │   ├── opc.rs             # [Content_Types].xml、*.rels、部件名规范化
    │   ├── xmlPatch.rs        # 字节区间局部写回、跨块结构登记、属性三方合并
    │   ├── docProps.rs        # docProps/core.xml 与 app.xml（D0c 端到端操作）
    │   └── theme.rs           # DrawingML 主题色、字体方案与单位换算
    ├── session/               # [session · D0c]
    │   ├── mod.rs             # DocSession trait、会话状态
    │   ├── manager.rs         # DocSessionManager：会话表、写者、挂起与恢复
    │   ├── opLog.rs           # 操作日志、来源标记、撤销重做
    │   ├── events.rs          # 会话事件
    │   ├── safeWrite.rs       # 保存：租约、写锁、CAS、流式原子写入
    │   └── backup.rs          # 原件备份
    ├── sandbox/               # [desktopWorker · D0c]
    │   ├── mod.rs
    │   └── sessionWorker.rs   # --coda-doc-session-worker 帧协议、心跳、堆用量上报
    ├── text/                  # [render · D1] 字体发现、整形、断行
    ├── render/                # [render · D1] Rasterizer、DisplayList、Tile 调度与缓存
    ├── pdf/                   # [pdf · D1 / D4]
    ├── word/                  # [word · D2]
    ├── excel/                 # [excel · D3]
    ├── formula/               # [excel · D3]
    └── ppt/                   # [ppt · D5]
```

仓库内不建 `benches/`、`tests/` 或样本目录（总纲 §10）。路由在 `crates/codaRuntime/src/routes/docs/`，子进程入口仍在 `apps/desktop/shell/src/main.rs`（与 `BoundedWorkerAlloc` 一起安装）。

---

## 3. 会话、写回与隔离底座（D0c）

### 3.1 `container`：ZIP 安全读取与原样拷贝写回

**读取与安全预检**（继承并强化 [`crates/codaDocs/src/extract/worker.rs`](../crates/codaDocs/src/extract/worker.rs) 的上限）：
- 打开时只读尾部窗口解析 EOCD / ZIP64 定位器，中央目录条目按 OPC 规范化名称（ASCII 不区分大小写、统一 `/`、去掉开头的 `/`）建索引；
- 拒绝：条目数 > 10,000；单条目声明或实际解压 > 64 MiB、合计 > 256 MiB（解压时用 `Read::take(limit + 1)` 二次计数）；加密位（提示「文档已加密，请先解除密码保护后重试」）；含 `..`、反斜杠穿越或 NUL 的条目名；
- **拒绝规范化后重名的条目**：OPC 部件名不区分大小写，同名两份时查看器与写出器可能各取一份；
- **拒绝本地头与中央目录不一致的条目**（名称、压缩方法、压缩长度、CRC32），防止预览看到的与写回拷贝的不是同一份字节；
- 按需读取单个条目，未打开的幻灯片与媒体不解压。

**写回**：
- `PatchPlan` 记录 `replace` / `insert` / `remove`；未改条目经 `zip` 的 `raw_copy_file` 原样拷贝压缩字节、CRC32 与条目元数据，改过的条目重新压缩（PNG / JPEG / 音视频等已压缩媒体用 `Stored`）；
- 大于 4 MiB 的改动部件按 1 MiB 分块并行 Deflate，块间同步刷新后拼接为单个 Deflate 流，CRC32 分块计算后合并（pigz 做法）；
- 输出为流，经 §3.5 的流式原子写入落盘，不在内存拼出整包。

**OLE2 / CFBF**：基于 `cfb` 只读，探测 `EncryptedPackage` / `EncryptionInfo`（加密的 OOXML 包也是 CFBF 外壳），供旧格式只读预览与加密提示。

### 3.2 `ooxml`：OPC 与字节区间局部写回

- **OPC**（`opc.rs`）：解析 `[Content_Types].xml`、根与各部件 `.rels`；`resolveTarget(partPath, target)` 拒绝越出包根；`TargetMode="External"` 只记录不访问。
- **XML 安全扫描**：基于 `quick-xml`，不展开 DTD、拒绝外部实体，嵌套深度 ≤ 256、单元素属性 ≤ 512。
- **字节区间局部写回**（`xmlPatch.rs`）：
  1. 扫描目标部件时为每个顶层可编辑块（Word 的 `w:p` / `w:tbl`，PPT 的 `p:sp` / `p:pic` / `p:graphicFrame`，Excel 的 `<row>`）记录原字节区间与块 ID；
  2. 写回时只替换脏块的字节区间，未改块、注释、命名空间前缀、`mc:AlternateContent` 与未知元素逐字节保留；
  3. **跨块结构**：格式模块登记跨越多个块的结构（Word 的书签、批注范围、权限范围、多段域代码、块级 `w:sdt`、`moveFrom` / `moveTo` 等，见 [`codaDocsWordDesign.md`](./codaDocsWordDesign.md) §3.3）；写回前检查起止标记配对，删除或拆分块会破坏配对时，按格式规则同步修正，或把相关块降级为只读原样保留并在 `roundtripBlockers` 中说明；
  4. **属性三方合并**：脏块不整块重新序列化，而是以「原 XML、由原 XML 解析出的 IR、编辑后的 IR」三方对比，只改变化的属性与子元素，IR 不认识的属性与子元素原样保留；
  5. 新增或删除部件时同步维护 `[Content_Types].xml` 与 `.rels`。
- **文档属性**（`docProps.rs`）：读写 `docProps/core.xml` 与 `app.xml`（标题、作者、主题、关键词），是 D0c 打通「打开 → 编辑 → 保存 → 原样拷贝核对」的第一个真实操作，三种 OOXML 格式通用。
- **主题与单位**（`theme.rs`）：`a:clrScheme`、`a:fontScheme`（含东亚与复杂脚本字体）与 `tint` / `shade` / `lumMod` / `lumOff` / `satMod` / `alpha` 色彩变换；EMU、Twip、Pt、Px 换算。

### 3.3 会话管理、单一写者与 Agent 协同

- **会话表**：`DocSessionManager` 在宿主内按规范路径维护会话；同一文件重复打开（多个面板、聊天预览、Agent 工具）复用同一会话并计数引用；协作空间附件会话只读。
- **编辑**：`/api/docs/patch` 与 Agent `docEdit` 的操作进入同一会话的操作队列串行执行，每条记录来源（`human` 或 `agent` + 工具调用 ID）；请求带客户端最后见到的 `sessionVersion`，不一致返回 `409 SESSION_VERSION`，前端按事件流补齐后重新提交。
- **撤销重做**：以会话操作日志为准，前端编辑器不另维护撤销栈（Word 编辑器关闭 TipTap 自带历史，见 [`codaDocsWordDesign.md`](./codaDocsWordDesign.md) §5）；前端把连续输入合并为一个事务，Agent 的一次工具调用是一个事务，可被主人一键撤销。
- **写保护**：现有 `files.write` / `edit` 对「正在打开的文档」的拒绝（[`files/paths.rs`](../crates/codaRuntime/src/files/paths.rs)）取自页面控制上报的打开文档（`desktop/resources.rs` 的 `openDocuments`）；会话持有的文件并入这份列表，文本工具不能绕过会话改写二进制文档。
- **外部修改**：保存时 CAS 必检；会话持有期间另按 `(大小, mtime)` 定时比对（面板可见时每 2 秒），发现变化经事件通知前端，由主人选择重新载入或另存。
- **事件流**：`GET /api/docs/events` 为单连接多路复用全部会话的 NDJSON 事件流（与 `/api/harness/acp/events` 同一形态），事件类型见 §6.5。

### 3.4 隔离执行：抽取子进程与会话子进程

| | 抽取子进程（D0a，沿用现状） | 会话子进程（D0c 新增） |
| --- | --- | --- |
| 入口 | `--coda-doc-extract-worker` | `--coda-doc-session-worker` |
| 生命周期 | 一次请求一个进程，用完即退 | 一个会话一个进程，会话挂起或关闭时退出 |
| 并发 | 最多 2 个（现有信号量） | 常驻 ≤ 4；合计堆用量超过 1 GiB 时挂起最久未用的会话 |
| 超时 | 30 秒总时限 | 按请求心跳：长任务每 2 秒报一次进度与堆用量，30 秒无心跳即强杀 |
| 共同约束 | 清空环境变量、无宿主凭据、`BoundedWorkerAlloc` 512 MiB 硬上限（超限退出码 74）、`coda_core::supervisor` 独占进程组 / Job Object | 同左 |

- **协议**：stdin / stdout 长度前缀帧，帧头为 JSON（请求号、类型、参数），可带二进制负载（Tile、部件字节、保存输出流）；宿主可发取消帧。
- **会话快照**：会话收到第一个编辑操作时，宿主把当前磁盘版本复制到应用临时目录下的会话目录，子进程此后只从快照解析与原样拷贝；外部程序在保存过程中改动原文件不会混入输出；保存成功后输出流同时写成新快照；会话关闭即删除，宿主启动时清理残留。
- **挂起与恢复**：挂起即结束子进程，宿主保留会话元信息、快照与未保存的操作日志；再次访问时新起子进程从快照打开并重放日志。子进程意外退出时同样自动恢复，前端收到 `workerLost` / `workerRecovered` 事件；同一操作连续两次导致子进程退出时丢弃该操作并告知主人。
- **非桌面平台**：v1 不提供会话子进程，接口返回「当前平台不支持」；移动端执行器后续另行设计（总纲 §9）。

### 3.5 安全写回与原件备份

**保存流程**（`safeWrite.rs`）：
1. 校验工作区写租约（`Leases::assertWrite`）；协作空间文档走协作空间自己的 CAS；
2. 进入 `WriteQueue`（`LockKind::Write`）临界区，对磁盘当前内容做 SHA-256，与会话的 `baseRevision` 比对，不一致返回 `409 ESTALE`，不盲写；
3. 首次原位覆写前写原件备份（见下）；
4. 调用 `coda-core` 新增的**流式原子写入**：同目录临时文件 → 子进程输出流边写边算新 SHA-256 → fsync → 原子替换，返回新 `revision`；现有 `ScopedFiles::write(&[u8])` 不变；
5. 更新会话 `baseRevision`、清空已保存的操作日志段，发 `saved` 事件。

PDF 增量保存走现有 `WriteMode::Append`（CAS 同样适用于追加），只追加新对象与 xref 段（[`codaDocsPdfDesign.md`](./codaDocsPdfDesign.md) §4）。

**原件备份**（`backup.rs`）：
- 位置：含 `.coda.json` 的工程放 `.coda/docs/backups/`；普通文件夹不创建 `.coda/`（白皮书 §2.4 的原则），放应用数据目录的 `docBackups/`；
- 命名：`<sha256(规范化相对路径或绝对路径) 前 16 位>-<安全文件名 ≤ 48 字符>.orig`，与 Science `backupRelPathFor` 同一规则；已存在则保留最初原件（`WriteMode::Exclusive`）；D2 起 Science 文稿备份改用此模块，读取时兼容旧的 `.coda/science/backups/`；
- 不自动淘汰：总量超过 1 GiB 时提示，文档面板「⋯」菜单可查看与恢复原件，设置页可查看占用并清理；
- 备份目录内写 `.gitignore`（内容 `*`），避免被提交进 git；Harness 同步已硬排除 `.coda/`。

---

## 4. D0a 读取修复（先行交付）

1. **新建 `crates/codaDocs`（只开 `read`）**：把原 `crates/codaRuntime/src/docExtract.rs` 迁入 [`crates/codaDocs/src/extract/`](../crates/codaDocs/src/extract/mod.rs)，上限与语义不变（100 MB 输入、单文件 4 MiB 与累计 8 MiB 输出、ZIP 上限与路径穿越拦截、30 秒、并发 2、512 MiB、退出码 74、非桌面平台返回「当前平台不支持原生二进制文档解析」）；`apps/desktop/shell/src/main.rs` 的子进程入口改调 `coda_docs::extract`；`/api/ai/generate` 与 Science 文稿路由改调新位置。
2. **`files.read`**（[`files/mod.rs`](../crates/codaRuntime/src/files/mod.rs)、[`builtinTools/files.rs`](../crates/codaRuntime/src/builtinTools/files.rs)）：
   - `execute` 是在 `spawn_blocking` 里调用的同步函数，抽取要等子进程；因此在 `builtinTools/files.rs` 进入 `spawn_blocking` 之前按扩展名与魔数识别文档格式，命中则异步抽取，再交给现有 `output::page` 按行分页；
   - 输出保留 `anydoc` 给出的页 / Sheet / 幻灯片分隔，缺失的结构标记从 D1 起由各格式后端补齐；
   - 抽取结果按 `(规范路径, 大小, mtime)` 进程内缓存，合计 ≤ 32 MiB，翻页不重复抽取；
   - 加密文档、超出上限与疑似扫描件（抽取不到文字的 PDF）返回明确中文提示，不再输出乱码。
3. **改正说明**：[`catalog.json`](../crates/codaRuntime/src/files/catalog.json) 中 `read` 的工具说明加上文档格式；[`desktop/inputs.rs`](../crates/codaRuntime/src/desktop/inputs.rs) 的附件提示词与实际行为一致。
4. **`workspaceAttachmentRead`**（[`codaWork/src/tools.rs`](../crates/codaWork/src/tools.rs)、`toolCatalog.rs`）：`coda-work` 新增对 `coda-docs`（`read`）的依赖；对 PDF / Office 附件抽取正文，新增可选参数 `offset` / `limit`，结果带 `truncated` 与 `untrusted: true`；工具说明同步。
5. **Science 收口**：抽取子进程增加三种请求——PDF 检测（页数、是否扫描件、需 OCR 的页）、逐页文本层 Markdown、元数据与前几页文本（DOI 线索）——替换 [`ocr.rs`](../crates/codaScience/src/ocr.rs) 的 `inspectPdfBytes` / `extractPdfTextLayerMarkdown`、[`sources/openalex.rs`](../crates/codaScience/src/sources/openalex.rs) 的 `extractDoiFromPdfBytes` 与 [`manuscriptFormat.rs`](../crates/codaScience/src/manuscriptFormat.rs) 的 `.doc` 抽取中对 `lopdf` / `pdf-inspector` / `anydoc` 的进程内调用；`coda-science` 改依赖 `coda-docs`。
6. **格式清单**：[`documentFormats.ts`](../packages/contracts/src/documentFormats.ts) 与 Rust `format.rs` 同步增加 OOXML 模板 `.dotx` / `.xltx` / `.potx`。
7. **同步文档**：新建 `crates/codaDocs/readme.md`，更新 `crates/readme.md`、白皮书 §2.1（workspace 成员数）与 §2.2（依赖表）、[`docs/productFamily.md`](./productFamily.md) §5 代码归属。

---

## 5. D0b 画布 `fileNode` 基础版

- **节点**：新增内置节点 `packages/nodes/fileNode`（类型 `remote-fileNode`，包名 `@coda/node-file`，`environments: ["desktop"]`），遵循白皮书第 4–6 章与 [`packages/nodeScaffold/readme.md`](../packages/nodeScaffold/readme.md)：
  - 输出端口 `out`（`source`，`dataType: "FILE"`，见 [`nodeScaffold/src/values.ts`](../packages/nodeScaffold/src/values.ts)），值为 `{ url: "assets/<nodeId>/<file>", mimeType }`，可连到 [`textNode`](../packages/nodes/textNode/src/index.vue) 的 `in` 端口与接受 `FILE` 参考的 AI 生成节点（经 `/api/ai/generate` 抽取正文）；
  - 卡片显示格式图标（Word / Excel / PDF / PPT）、文件名、大小与修改时间；双击在 Work 文件面板打开（对应格式的查看器尚未落地时用系统默认应用打开）。
- **拖放**：[`canvasDrop.ts`](../packages/workbench/src/workspace/panels/canvas/canvasDrop.ts) 的 `CanvasFileKind` 增加 `"file"`，`resolveCanvasFile` 接受 [`documentFormats.ts`](../packages/contracts/src/documentFormats.ts) 列出的格式；系统拖放沿用 `importLocalCanvasFiles`，经 `files.importLocal` 复制进 `assets/<节点 ID>/` 后创建 `fileNode`；应用内拖入沿用现有处理；保持现有边界（单文件体积校验、拒绝无扩展名与目录、删除节点后清理不再引用的资产目录）。
- **缩略图**：PDF 首页随 D1、PPT 首张幻灯片随 D5 补齐（由 `render` 生成并缓存）；Word 与 Excel 保持格式图标。
- 不依赖 D0a 与 D0c。

---

## 6. `/api/docs/*` 会话协议（D0c）

路由一览、守卫与错误码以总纲 §4.1 为准，本节给出请求与响应形态。

### 6.1 打开（`POST /api/docs/open`）

请求体（工作区文件与协作空间附件共用 `source` 联合类型）：
```json
{ "source": { "kind": "workspaceFile", "directory": "<cwd>", "path": "reports/q4.xlsx" } }
```
协作空间附件为 `{ "kind": "workspaceAttachment", "workspaceId": "...", "attachmentId": "..." }`，只读。

工作区只读查看器和画布缩略图在打开及关闭的请求体顶层都传 `preview: true`。打开时只增加只读引用，关闭时只扣减该类引用，同一调用方打开的可写编辑器仍然有效。未传时保留编辑器入口原有行为。会话的 `reused` 只表示复用同一文档，不表示存在可写编辑器。

响应体：
```json
{
  "code": 200,
  "data": {
    "sessionId": "ds_01J...",
    "format": "xlsx",
    "kind": "excel",
    "revision": "sha256:...",
    "sessionVersion": 0,
    "sizeBytes": 1248000,
    "tileSize": 512,
    "capabilities": {
      "canPreview": true,
      "canEditInPlace": true,
      "canExport": ["xlsx", "csv"],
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
`canExport` 随阶段增长（D4 起表格与 Word 可导出 `pdf`）；`roundtripBlockers` 列出不可无损的特性与所在位置。

### 6.2 视口切片（`POST /api/docs/readRange`）

请求带 `sessionId` 与格式相关的范围（Word 段落块区间、Excel 行列视口、PDF 页文本层、PPT 幻灯片编号），具体形态见各格式文档；`Accept: application/octet-stream` 时返回紧凑二进制帧（Excel 网格见 [`codaDocsExcelDesign.md`](./codaDocsExcelDesign.md) §4）。

### 6.3 编辑（`POST /api/docs/patch`）

```json
{ "sessionId": "ds_01J...", "sessionVersion": 41, "transaction": "t_88", "ops": [ { "op": "setDocProps", "title": "Q4 经营数据（修订）" } ] }
```
返回新 `sessionVersion` 与受影响区域；同一 `transaction` 的多次提交在撤销时合并为一步；撤销与重做是 `{ "op": "undo" }` / `{ "op": "redo" }`。各格式的操作集见各格式文档。

### 6.4 保存（`POST /api/docs/save`）

`{ "sessionId": "...", "mode": "inPlace" | "saveAs", "targetPath": "..." }`；流程见 §3.5。返回新 `revision`；冲突返回 `409 ESTALE`；存在不可无损特性且未确认时返回 `409 LOSSY_ROUNDTRIP_BLOCKED`（`data.blockers` 列出特性，确认后带 `acceptLossy: true` 或改为 `saveAs`）。

### 6.5 事件流（`GET /api/docs/events`）

NDJSON，每行一个事件，带 `sessionId`：

| 事件 | 字段 | 说明 |
| --- | --- | --- |
| `changed` | `sessionVersion`、`origin`（`human` / `agent`）、`toolCallId`、`affected` | 会话内容变化 |
| `saved` | `revision` | 保存完成 |
| `externalChange` | `sizeBytes`、`mtime` | 磁盘文件被外部修改 |
| `recalculated` | `ranges` | Excel 重算结果（D3） |
| `workerLost` / `workerRecovered` | `reason` | 子进程退出与恢复 |
| `closed` | `reason` | 会话被关闭（如文件被删除） |

### 6.6 Tile（`GET /api/docs/tile`，D1 起）

- 参数：`sessionId`、`page`（从 1 开始）、`zoom`（0.25–4.0 离散分档，避免缓存击穿）、`dpr`（1 / 2 / 3）、`tileX`、`tileY`（Tile 网格坐标，尺寸见 `open` 返回的 `tileSize`）、`format`（`rgba` | `png` | `jpeg`，省略时由服务端按内容选择）；
- 响应头：`Content-Type`、`X-Doc-Revision`、`X-Tile-Width`、`X-Tile-Height`、`X-Content-Type-Options: nosniff`、`Cache-Control: private, no-store`；
- 本机直连默认返回 RGBA（`Content-Type: application/octet-stream`），线稿类 Tile 可用 PNG，照片密集 Tile 用 JPEG。

---

## 7. 共享前端包 `@coda/doc-editors` 基础（D0c）

### 7.1 依赖边界与打包

- **目录**：`packages/docEditors/`（`package.json` 名称 `@coda/doc-editors`）。
- **对等依赖**：`vue`、`@coda/i18n/vue`、`@coda/tokens`、`@tabler/icons-vue`；TipTap 经 `DocHost.loadTiptap()` 取得，不依赖 `@coda/workbench` 设置的全局 `codaTiptapHost`。
- **禁止导入**：`apps/*`，以及 `@coda/workbench` / `@coda/science` / `@coda/harness` 内部源码。
- **子入口**：`@coda/doc-editors`（类型、契约与按需加载函数）、`/viewer`（只读查看，由宿主 `apps/desktop/web` 懒加载）、`/word`、`/excel`、`/pdf`、`/ppt`（编辑器，随 Work 模块包）。Work 与 Science 模块包经 `moduleBundleInstalled.ts` 的全局桥共享宿主那份 `@coda/doc-editors`，不重复打包。

### 7.2 `DocTransport` 与 `DocHost`

```ts
export interface DocTransport {
  open(source: DocSource, signal?: AbortSignal): Promise<DocOpenResult>;
  close(sessionId: string): Promise<void>;
  readRange<T = unknown>(req: DocRangeRequest, signal?: AbortSignal): Promise<T | ArrayBuffer>;
  fetchTile(req: DocTileRequest, signal?: AbortSignal): Promise<{ bitmap: ImageBitmap; revision: string }>;
  fetchAsset(sessionId: string, assetId: string, signal?: AbortSignal): Promise<Blob>;
  patch(req: DocPatchRequest, signal?: AbortSignal): Promise<DocPatchResult>;
  save(req: DocSaveRequest, signal?: AbortSignal): Promise<DocSaveResult>;
  search(req: DocSearchRequest, signal?: AbortSignal): Promise<DocSearchResult>;
  exportDoc(req: DocExportRequest, signal?: AbortSignal): Promise<DocExportResult>;
  subscribe(onEvent: (event: DocEvent) => void): () => void;
}

export interface DocHost {
  transport: DocTransport;
  viewport: { narrowScreen: Ref<boolean>; touchInput: Ref<boolean>; keyboardOpen: Ref<boolean> };
  loadTiptap(): Promise<DocTiptapModules>;
  openExternally(path: string): Promise<void>;
  notify(message: string, tone?: "info" | "warning" | "danger"): void;
}
```

只有一种传输实现 `createHttpDocTransport`（本机回环 HTTP），由宿主创建并注入；视口信号来自宿主 [`lib/viewport.ts`](../apps/desktop/web/src/lib/viewport.ts)。

### 7.3 视口手势核（`src/core/`）

- **手势**：Pointer Events 统一状态机：拖动平移与惯性、触控板捏合与 Ctrl / Cmd + 滚轮围绕焦点缩放（先 CSS transform 跟手，停下后再取清晰 Tile）、双击适配页宽 / 100%；触控分支保留但 v1 不专门调校。
- **虚拟视口**：只保留可视页及上下各 1 页预取；滚出视口的 Tile 请求立即 `AbortController.abort()`，服务端对应任务随之取消。
- **布局**：桌面顶部紧凑工具条、可折叠左右侧栏、常用快捷键（`Ctrl/Cmd+S`、`Z`、`Shift+Z`、`F`、`+` / `-`）；按注入的 `narrowScreen` 收起侧栏，不写死桌面尺寸。
- **输入法**：组合输入期间（`isComposing` 或 `compositionstart` 至 `compositionend` 之间）方向键、Tab 与回车不触发跳格或提交；宿主全局 `imeEnter` 守卫只拦回车，编辑器还要自行处理其余按键。

---

## 8. 文字与渲染底座（随 D1 建立）

### 8.1 光栅化与 Tile

- **`Rasterizer` trait**：首选 `vello_cpu`（SIMD、可选多线程），备选 `tiny-skia`；D1 前 spike 比较样本页的速度、抗锯齿质量、体积与 API 稳定性。
- **绘制来源**：PDF 由 `hayro` 解释内容流后经 `Rasterizer` 出图；PPT（以及将来的 Word 分页视图）由自研排版生成 `DisplayList`（路径填充 / 描边、渐变、字形串、图像、裁剪、图层不透明度与常见混合模式），再交给 `Rasterizer`。
- **Tile 调度**：桌面 512×512 物理像素；会话子进程内按 `min(核数 / 2, 4)` 并行渲染可视区 Tile，滚出视口的任务即时取消；子进程内 Tile 缓存 ≤ 128 MiB，前端 `ImageBitmap` 缓存按字节预算 LRU 淘汰。
- **编码**：本机直连默认 RGBA；线稿类 PNG；照片面积占比高的 Tile 用 JPEG（`image` crate 纯 Rust 编码器）。

### 8.2 字体发现与回退

| 平台 | 系统字体目录 |
| --- | --- |
| Windows | `%WINDIR%\Fonts`、`%LOCALAPPDATA%\Microsoft\Windows\Fonts` |
| macOS | `/System/Library/Fonts`、`/Library/Fonts`、`~/Library/Fonts` |
| Linux | `/usr/share/fonts`、`/usr/local/share/fonts`、`~/.local/share/fonts`、`~/.fonts`（不链接 fontconfig） |

- 扫描只读字体表头，索引（家族 / 字重 / 斜体 / 覆盖脚本 → 路径 + 集合内序号）持久化到数据目录缓存，按目录 mtime 增量更新；先评估 `fontdb`，不满足再自研扫描。
- **回退链**：文档内嵌字体 → 精确名称匹配 → 度量等价别名表（Calibri ↔ Carlito、Cambria ↔ Caladea、Arial / Times New Roman / Courier New ↔ Liberation 系列；宋体 / 黑体 / 微软雅黑 ↔ 各平台 CJK 字体）→ 按 Unicode 脚本选系统字体。度量等价字体与 Noto CJK 均为 OFL-1.1，不随安装包分发，系统缺失时提示按需下载。

### 8.3 整形与断行

- `harfrust`（HarfBuzz 官方 Rust 移植）整形，`skrifa` 读字体表与轮廓；D1 前 spike 核对与 `ttf-parser`（已在依赖树）的取舍。
- 断行用 `unicode-linebreak`（UAX #14），双向文本用 `unicode-bidi`（UAX #9），中文避头尾与标点挤压规则自研。
- 字形缓存在会话子进程内，键为 `(字体, 字形, 量化字号, 亚像素位置)`，计入子进程内存预算。

---

## 9. 验证与验收

### 9.1 仓库内检查（各阶段通用）

- `cargo check --workspace --locked`，以及 `apps/desktop/shell` 的 `product-bot` / `product-work` / `product-science` / `product-harness` 构建档组合；
- 受影响 crate 的 `cargo clippy --locked`，`cargo tree -p coda-docs -e normal,build` 核对无新增 C 构建路径（总纲 §3.2）；
- 受影响前端包的 `typecheck`，`@coda/doc-editors` 不出现 `apps/*` 导入；
- 不新增测试模块、测试依赖、基准与样本（总纲 §10）。

### 9.2 仓库外验证（维护者受控环境）

| 阶段 | 验证内容 |
| --- | --- |
| D0a | 真实 `.docx` / `.xlsx` / `.pptx` / `.pdf` / `.doc` / `.odt` / `.epub` 经 `files.read` 返回结构化文本且分页正确；加密件与扫描件给出提示；`workspaceAttachmentRead` 抽取正文并带 `untrusted: true`；Science 导入 PDF 的检测、文本层与 DOI 结果与改动前一致 |
| D0b | 四类文档拖入画布生成 `fileNode`，`FILE` 端口可连接，双击打开 |
| D0c | ZIP 炸弹（高压缩比、超条目数、伪造长度）、重名条目、本地头与中央目录不一致、加密包、XXE、超深嵌套全部被拒且宿主不受影响；改文档属性后保存，未改条目逐字节一致；外部修改触发 `409 ESTALE`；强杀会话子进程后自动恢复且未保存改动不丢；原件备份只写一次；保存时限满足总纲 §7.3 |

### 9.3 后续优化方向

- 桌面评估自定义协议或共享内存传递 RGBA Tile，进一步降低 4K 高刷缩放延迟；
- 会话子进程预热：桌面空闲时预起一个空闲子进程，缩短首次打开的进程启动时间。
