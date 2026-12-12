# `coda-science`（`crates/codaScience`）

Coda for Science 的原生 Rust 科研核心 crate，负责论文独立工作区账本、本地派生混合索引、四大公开合规学术信源、Zotero 本地快照只读桥接、受监管多模态分页 OCR、异构多模型圆桌编排与科研绘图不可变版本留痕。设计规格与全仓约束见 [`docs/scienceDesign.md`](../../docs/scienceDesign.md) 与 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)。

## 模块结构与公开入口

| 模块 | 职责与公开接口 |
| --- | --- |
| `workspace` / `bibtex` | `workspaceRelativePath`（工具参数路径化成工作区相对路径：`\` 视作分隔符，落在当前工作区内的绝对路径——含 WSL 的 UNC 与发行版内 Linux 写法——换成相对路径，其余拒绝）与只读目录浏览 `listWorkspaceDir`（隐藏 `.` 开头条目、不列符号链接、目录在前、最多 300 条）；论文独立工作区目录初始化（`manuscript/` 按直接文本、原生富文本/兼容直编 `.doc` 与只读可转格式三级分层覆盖 36 种文稿扩展名）、严格 `.coda.json`（`@coda/contracts/projectManifest`）校验、`<dataRoot>/science/projects.json` 已知工程账本（`createScienceProject`、`openScienceProject`、`listScienceProjects`）、以及基于 `literature/*/meta.json` 的确定性 `references.bib` 同步 |
| `paperIndex` | 基于 `rusqlite`（默认 WAL + `SQLITE_OPEN_NOFOLLOW`；Windows UNC 工作区在支持文件锁的共享上使用 `win32-longpath` VFS + `DELETE` 模式保留 SQLite 原生锁，在不支持 `LockFileEx` 的本机 WSL 9P 共享上于连接存续期持有 `WriteQueue` 与命名内核互斥体后启用 `win32-longpath-none` + `DELETE` 模式）的 `.coda/science/index.db` 派生索引：涵盖 `literature/`、`knowledge/` 与直接可编辑 `manuscript/` 文稿（含 `.docx`/`.odt`/`.rtf`/`.html`/`.doc`），Markdown/原文按 SHA-256 增量更新、删库自动全量重建、NFKC + CJK UTF-16 二元组 FTS5、宿主注入 `ScienceEmbedder` 向量补齐与 RRF（`k = 60`）混合排序 |
| `outbound` / `sources/` / `feed` | 受控出站客户端 `ScienceOutbound`（`rustls` + `ring` + `coda_core::origin::resolvePublicAddresses` 公网单播核验、HTTPS 强制、OA PDF 最多 5 跳重验重定向）、`arXiv` / `bioRxiv & medRxiv`（配对 Europe PMC）/ `PubMed & PMC` / `OpenAlex & Crossref`（含倒排摘要还原、正反向引文滚雪球、本地 PDF DOI 抽取），以及 `runLiteratureFeed` 增量订阅去重 |
| `zotero` | 零配置探测系统 Zotero 目录（含 `prefs.js` 自定义 `dataDir`）、只读拷贝 `zotero.sqlite*` 快照查询分类/题录/PDF 附件与 `127.0.0.1:23119` 本机端口状态 |
| `ocr` / `systemOcr` / `ocrWorkflow` | 受监督进程组 PDF 栅格化与 `systemOcr` 原生辅助程序封装（公共探测原语 `SystemOcrStatus`/`normalizeOcrLanguage`/`resolveSystemOcrBinary`/`probeSystemOcr` 复用并重导出自 `coda_core::systemOcr`；macOS 13+ Vision 实况文本 + PDFKit 离线快速识别，其余平台优雅回退）、`pdf-inspector`/`anydoc` 文本层快速入库、多模态分页 OCR，以及可自由编排三阶段审校工作流（① 系统级快速识别/已有底本——直接支持 `.docx`/`.docm`/`.odt`/`.rtf`/`.html`/`.doc`/GB18030 文稿提取 → ② 可选多模态模型中文遣词造句标红标黄与未配置提醒 → ③ 可选三大模型独立审校、匿名交叉表决与一致定稿合入，持久化于 `.coda/science/ocrWorkflows/`） |
| `roundtable` | `RoundtableCoordinator`（2–4 异构席位 + 可选 1 主持席位、可调圆桌流程与多轮共识迭代、5s 心跳保活）：支持 `openingMode`（`parallel` 并发盲答 / `sequential` 顺序接力发言）、`enablePeerReview`（可选匿名交叉评议与表决）、`enableSynthesis`（可选主持结构化收束，关闭时可不指定主持模型且记录中 `synthesis` 为 `None`）、`maxIterations`（`1..=5` 多轮迭代修订 `revise`）、`stopOnConsensus`（全席位有效互评且全部投票 `approve` 且无未消费插话时提前收敛退出）与 `workflowInstructions`（≤2000 字自定义流程规则，注入各阶段系统提示词）；持久化多轮演进 `iterations`、`completedIterations`、`converged` 并以末轮结果兼容填充 `blindOutputs`/`critiqueOutputs`；支持运行时全局/定向 `@席位` 插话、收束后单席位唤醒续答、导出 `knowledge/<cardSlug>.md` 并立即刷新索引；盲答/修订/互评与 `@席位` 续答的 `ChatRequest` 带 `workspaceLookup: true`，由宿主决定是否让席位只读查阅工作区，主持收束与 OCR 校对恒为 `false`；运行中 `@席位` 补答与收束后续答没答完时（取消除外）记为带 `error` 的 `FollowUpRecord`，不拖垮整轮 |
| `manuscript` / `manuscriptFormat` | 多格式文稿与知识卡切片读取（`readManuscriptDoc`，统一 UTF-8/UTF-16/GB18030 解码）、独占新建文稿（`createManuscriptDoc`，`WriteMode::Exclusive` 防覆盖）、AI 非破坏性修改建议账本持久化于 `.coda/science/suggestions/`（`proposeManuscriptEdit` / `listManuscriptSuggestions` / `resolveManuscriptSuggestions`，路径锁串行化 + 重叠候选枚举与上下文唯一消歧 + 原文件哈希 CAS + 200 待审上限 / 8 MiB 自动剪裁与保护）、原生多格式直编解析与无损往返防护（`inspectNativeRoundtripBlockers`、`saveNativeManuscriptBytes`，含插图/Word 编号列表 `w:numPr`/批注/既有修订/复杂表格/HTML 上下标与内联样式/ODT 自定义 `style-name`/RTF 页眉页脚富样式未配对代理字符及非标准或混用代码页等不可无损往返节点时拦截原位覆盖仅允许另存副本；可直编 `.docx`/`.docm` 保留未编辑原生段落、样式、页眉页脚与归档资源，首次覆盖自动原子备份原件至 `.coda/science/backups/`）、Word 原生修订追踪与批注写入/导出（`applyPendingTrackChangesToDocx` 带 `expectedRevision` CAS 并与账本锁共用临界区；`exportManuscriptDocument` 从 `.docm` 导出 `.docx` 时自动剥离宏；兼容自闭合 `<w:settings/>` 并跳过跨段落建议，仅按实际生成单段 `<w:del>`/`<w:ins>` 节点结算仍为待审的建议状态），以及按 `citeKey`/`slug` 读取文献单页原文摘录（`readPaperPageExcerpt`） |
| `figures` | `runScienceFigure` / `inspectFigure` / `rollbackFigure`：从系统 `PATH` 与平台常见安装位置（Windows：python.org 安装目录、conda / Miniforge 根目录、CRAN R 各版本 `bin` 与 `bin\x64`，最后兜底 `py -3` 启动器；macOS：conda / Miniforge、python.org 框架、Homebrew、R 框架；Linux：conda / Miniforge；Unix 另含 `~/.local/bin`，这些目录插在系统目录之前）按序查找 Python 3 / Rscript，全部排除工作区内部路径，逐个以 `--version` 实测、取第一个能运行的（跳过 Microsoft Store 占位程序、坏掉的 shim 与 Python 2），找不到时报错列出已查找位置与安装建议；所选解释器目录置于子进程 `PATH` 最前，在受监督进程组与独立 `TempDir`（隔离 `TMPDIR`/`TEMP`/`TMP`/`MPLCONFIGDIR`/`XDG_CACHE_HOME`/`PYTHONPYCACHEPREFIX` 并设置 `PYTHONSAFEPATH=1` 与 R `--no-save --no-restore --no-init-file --no-site-file`，同时保留用户级包库，Windows 透传 `APPDATA`/`LOCALAPPDATA`）中执行绘图脚本，按递增版本 `vNNN` 不可变落盘脚本快照、输入数据 SHA-256（≤5 MiB 可选复制快照）、环境指纹、矢量/位图产物与只读源码 `diff` |
| `tools` / `prompts` / `lib` | 导出 Draft-07 JSON Schema 与统一异步执行入口 `executeScienceTool`（支持 `ScienceWorkspace`、`BotGroup`、`Mcp` 三种模式）、只读查阅子集 `scienceWorkspaceLookupDescriptors()` / `isWorkspaceLookupCall()`（`scienceKnowledge` 的 search / read / list 与 `scienceManuscript` 的 read / listSuggestions，供圆桌席位，执行仍走 `ScienceWorkspace` 模式）、`scienceSystemPromptGuidelines()` 信源权威分级提示词，以及 `scienceSpec` 模块规格与 `isScienceRoutePath()` 路由判定 |

圆桌协调器追加轮次、保存定向追问时核对读取时的文件版本。追问遇到并发修改只对同一轮次重新定位一次。公开会话结构和历史 JSON 格式不变。与统一会话的衔接见[科研设计](../../docs/scienceDesign.md#42-锁并发与轻量混合检索底座)。

## 宿主注入 Trait 与安全边界

- **宿主注入 Trait**：`ScienceEmbedder`（向量嵌入）、`ScienceVisionClient`（多模态分页 OCR）、`ScienceChatClient`（流式文本/思考模型生成）、`ScienceWorkspaceOpener`（`openInScience` 界面导航回调）与 `DirectoryAuthorizer`（工作区路径授权回调）；明文凭据与模型鉴权一律留在宿主 `codaCore` / `codaRuntime`，本 crate 不持有任何密钥。
- **锁与写边界**：工作区写入与受管文件/目录清理（含 `removeWorkspaceFile`、`removeWorkspaceDir`）统一经 `coda_core::lease::Leases::assertWrite` 与 `coda_core::storage::WriteQueue`（`ScopedFiles` / `WriteMode::Atomic`）执行，严格阻断 `..`、绝对路径越界与符号链接。
- **子进程隔离**：PDF 栅格化与 Python/R 绘图统一经 `process` 模块在 `coda_core::supervisor::processGroup` 中运行，清空宿主敏感环境变量、排除工作区内解释器与 `PATH` 项、通过独立 `TempDir` 隔离缓存与临时目录并实施硬超时回收。

## 常用检查命令

```sh
cargo check -p coda-science --locked
cargo clippy -p coda-science --locked -- -D warnings
```
