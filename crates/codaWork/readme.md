# `coda-work`（`crates/codaWork`）

Coda for Work 专属 Rust 后端模块 crate，隶属于客户端 workspace 成员（详见 [`docs/productFamily.md`](../../docs/productFamily.md) 第 3.2、5、7.6 节、[`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md) 与 [`docs/workWorkspaceDesign.md`](../../docs/workWorkspaceDesign.md)）。由 `crates/codaRuntime` 的 `work` Cargo feature 按构建档可选链接：Coda Bot 与独立 `Coda for Work` App 链接本 crate，不包含 Work 的独立桌面 App（如 `Coda Harness`、`Coda for Science`）通过 `--no-default-features` 不链接本 crate。

## 公开模块与职责

- `src/lib.rs`：
  - `workbenchSpec`：Work 前端签名模块包规格（`ModuleSpec { kind: "workbench", expectedHostVersion: 9 }`），供 `crates/codaRuntime/src/routes/workbench.rs` 下载与验签使用。
  - `embeddedWorkerBundle()`：返回编译期由 `coda-bundler` 纯 Rust 打包的 `apps/workspace/src/worker.ts` 单文件 ESM（无 `apps/workspace` 时自动提供合法兜底模块）。
  - `isWorkRoutePath(path)`：判定请求路径是否属于 Work 专属原生路由前缀（`/api/workbench`、`/api/workspace`、`/api/workspaces/projects`、`/api/nodes`、`/api/ext`、`/api/agents`、`/api/teams`、`/a2a`，严格不误拦通用 `/api/workspaces/files/*`）。
  - `computeUnifiedDiff()`：文档冲突对比、历史快照与知识库提案审稿共用的统一行级 Diff。
- `src/types.rs` & `src/error.rs`：协作空间领域结构与语义校验（与 `@coda/contracts/workspace` 对齐）、`WorkError` 错误类型。
- `src/projects.rs`：最近工程列表（`recentProjects.json`）的规范化排序、入参校验与原子持久化原语：`orderProjects`、`parseProjectsInput`、`normalizeSavedProjects`。
- `src/schema.rs` & `src/fts.rs` & `src/secretScanner.rs`：14 张共享业务表 SQLite Schema（与 `apps/workspace` D1 同构；Worker 另多 1 张限频表 `rateLimits`，D1 共 15 张表）、NFKC + CJK 二元组 + ASCII FTS5 分词与安全查询构建、确定性敏感凭据扫描器（`scanSecrets`）。
- 文档提交、历史恢复与编辑锁协议见[协作设计 §5.2](../../docs/workWorkspaceDesign.md#52-版本锁异步协同协议w-d3)。`workspaceDocLock` 续期或释放时传入首次获取回执中的 `acquiredAt`。
- `src/localStore.rs`：离线本地协作空间存储引擎（`.codaWorkspace.json`、`workspace.db`、`assets/`、`exports/`、`<dataRoot>/workspaces/registry.json`），所有文件写经 `coda_core::storage::{ScopedFiles, WriteQueue}` 原子落盘（Windows UNC 工作区按共享锁能力分层：支持 `LockFileEx` 的共享采用 `win32-longpath` VFS + `DELETE` 模式保留 SQLite 原生跨进程锁，不支持 `LockFileEx` 的本机 WSL 9P 共享在连接存续期同时持有 `WriteQueue` 与命名内核互斥体后再启用 `win32-longpath-none` + `DELETE` 模式，无锁远端共享直接拒绝；Linux 经 `coda_core::linuxEnv::isNetworkOrFuseFs` 检测网络或 FUSE 挂载卷自动降级为 `DELETE` 日志模式，本地磁盘保持 `WAL`）；时间戳统一使用 Unix 毫秒 `i64`，支持文档/TODO/调研 `expectedRevision` CAS（`409 Conflict`）、`verifyDoc` 运维核验、审稿箱强制流程与调研样本有效性标记及 CSV 导入导出（`formatSurveyCsv`）。
- `src/vaultStore.rs` & `src/remoteClient.rs`：在线协作空间成员 Token 密封存入系统 OS 钥匙串（`vaultState.json` 仅存非机密元数据与 43 字符 opaque handle，Linux 写入采用 UTF-8 安全的 Base64 封装兼容旧版 KWallet、向后兼容读取原始字节并输出脱敏告警，钥匙串故障硬报错不降级，绝不返回明文 Token）；受信出站客户端（Linux 下经 `tokio::task::spawn_blocking` 隔离 Secret Service 同步调用）复用 `coda_core::origin::resolvePublicAddresses` 固定公网 IP（仅 `debug_assertions` 放行端口 `>= 1024` 的 `http://127.0.0.1:<port>`）、禁重定向，精确对接 `apps/workspace` 路由、D1 原始行 `*Json` 与空值容错规范化转换（含 `409` 冲突 `latest` 快照规范化）。
- `src/adapter.rs` & `src/archive.rs`：统一封装本地与在线协作空间的 `WorkspaceAdapter`（`WorkspaceMode::Local | Online`、`WorkspaceSummary` 含 `localDirectory` / `offlineCacheReady` / `offlineReadOnly`），远端写请求按未传省略与三态清空编码并兼容未重部署旧版 Worker 的部分字段更新，提供 `<dataRoot>/workspaceCache/<workspaceId>/cache.db` 只读离线缓存回退（Linux 网络或 FUSE 挂载卷同样降级为 `DELETE` 日志模式）及 `.codaWorkspace.zip`（`<= 64 MiB`、`<= 2000` 条目、防 Zip Slip）双向无损归档。
- `src/notionImport/`（`mod.rs`、`apiClient.rs`、`zipParser.rs`、`mapping.rs`）：从 Notion 双轨一键导入引擎。轨道 A 直连 Notion REST API（`Notion-Version: 2025-09-03`，兼容 `data_source` 与旧版 `database`、内置 `429 Retry-After` 退避与公网固定 IP 防 SSRF），Integration Token 仅以 `Zeroizing<String>` 驻留内存会话（15 分钟 TTL、导入完成或中止立即清零，不落盘、不入模）；轨道 B 原生解析 Notion `Markdown & CSV (.zip)`（支持外层嵌套 `Export-*.zip`、ZIP64、NFC 路径归一化、`_all.csv` 优先、数据库行页面配对与相对图片/内链重写）；双轨共用 `WorkspaceAdapter` 与附件 MIME 白名单（≤ 20 MiB），同时兼容离线本地空间与在线 Worker（无 R2 自动降级）并按 `meta.notion.notionId` 支持跳过/更新/新建去重。
- `src/cfDeployer.rs` & `src/tools.rs` & `src/opsKbSkill.md`：内存态 `900 秒（15 分钟）` 过期的 Cloudflare 预检与一键部署器（内置 Global API Key 误填识别、Workers/子域/D1/R2 权限预检、实时部署步骤进度推送、新 `*.workers.dev` 全球边缘生效自动重试与 `rotateOwnerToken` 幂等自愈，Token 用完即清、R2 不可用自动降级纯文本）、35 个小驼峰原生协作空间工具的执行器（`workspaceCfPreflight` 预留 `900 秒（15 分钟）` 等待窗口；`workspaceAttachmentRead` 经 `coda-docs` 抽取 PDF / Office / OpenDocument / RTF / EPUB 附件正文，支持 `offset` / `limit` 分页并返回 `truncated` 与 `untrusted: true`；调研统计、样本与 CSV 强制剥离原始 IP），以及供 `McpHost` `resources/read` 暴露的运维知识库规范模板。
- `src/toolCatalog.rs`：协作空间工具的**唯一目录**（设计 [`docs/workWorkspaceToolkitDesign.md`](../../docs/workWorkspaceToolkitDesign.md) §2）：每个工具的风险（`read` / `write` / `guarded` / `ownerCard` / `localOwner`）、授权子集、开放出口（`everywhere` / `local` / `botOnly`）、不可信标记与 JSON Schema；`packages/contracts` 的 `validate:inventory` 逐行解析 `tool(...)` 与路由归类、`packages/bot`、远端 Worker 等交叉核对，改书写格式须同步脚本。
- `src/tools.rs` 的调用方抽象：执行器只认 `WorkspaceCallerBridge`（来源标签、空间范围、`confirmOwner` 主人授权卡、`readLocalFile` 受限本机读、`noteUntrusted` 污点），宿主实现见 `crates/codaRuntime/src/workspaceToolkit/caller.rs`；删除、覆盖恢复、公开分享、开放调研、CSV 导入与本机文件上传由执行器强制弹卡，没有授权通道时拒绝（fail closed）。

## 常用命令

```sh
CARGO_NET_OFFLINE=true cargo check --locked -p coda-work
CARGO_NET_OFFLINE=true cargo clippy --no-deps --locked -p coda-work -- -D warnings
```
