# `coda-runtime`（`crates/codaRuntime`）

客户端（Tauri 桌面与 Android）的全部原生业务运行时核心，整合 `coda-core`、`coda-kernel`、`coda-host`、`coda-plugin-host` 及按 Cargo feature 可选链接的 `coda-work`、`coda-harness`、`coda-science`，对外提供对话回合、科研工作区原生后端、工具与插件宿主、内外部 MCP、媒体任务引擎、手机端回环网关及原生 HTTP 路由（含 `/api/workbench/*`、`/api/harness/*` 与 `/api/science/*` 通用模块包分发），由桌面外壳 [`apps/desktop/shell/src/native.rs`](../../apps/desktop/shell/src/native.rs) 与移动端 [`apps/desktop/shell/src/mobile.rs`](../../apps/desktop/shell/src/mobile.rs) 统一装配。完整开发规则、锁模型与跨语言内嵌清单唯一以 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md) 为准。

## 产品特性门控

- 默认 feature 为 `default = ["bot", "work", "harness", "science"]`（供 Coda Bot 桌面全能力使用，保持全部路由与 `packages/contracts/frontendApi.json` 一致）。
- `bot`：控制 `/api/bot/*`（含 `/api/bot/workbenchResult`、`/api/bot/state`、`/api/bot/list`）、Bot 定时调度挂载，以及内置个人伴侣与社交连接器（`fishPet`、`mailbox`、`qqOfficial`）和 `BackgroundPlugins` 后台协调器。
- `work = ["dep:coda-work"]`：链接 `coda-work`，控制 `/api/workbench/*`、52 条 `/api/workspace/*`（`src/routes/workspaceCollab/`）、`/api/nodes/*`、`/api/ext/*`、`/api/agents/*`、`/a2a/*`、`/api/workspaces/projects/{list,save}` 及原生内置协作空间工具组 `"workspace"`（`src/builtinTools/workspace.rs`、`src/workspaceCollab/`）。
- `harness = ["dep:coda-harness", "coda-core/harnessSsh"]`：链接 `coda-harness`，控制 `/api/harness/*`、`/api/harness/remote/*`（远程 VPS 主机、终端与事件流，`src/routes/harnessRemote/`）与 `coda_harness::validateCodingDirectory`，并启用 `coda-core` 的 Harness SSH 钥匙串作用域；Android 与移动端不启用该 feature，移动端宿主不创建、也不关闭远程中枢。
- `science = ["dep:coda-science"]`：链接 `coda-science`，控制 `/api/science/*`（含 4 条签名包管理路由与 50 条科研工作区业务路由，共 54 条前端登记路由；含 `routes/science/sessions.rs` 研讨会话归档与 `routes/science/manuscript.rs` 复用 `coda_science::manuscriptFormat` 与 `docExtract` 实现 36 种格式分层直编/兼容预览、`.coda/science/backups/` 首写备份、`upgradeDocx` 升级、`applyTrackChanges` 原生修订写回与 8 种导出）及 Coda for Science 三态门控（未启用时 `DesktopHost::science()` 固定返回 `ScienceState::Missing`）。

## 模块分区

| 分区 | 目录 / 文件 | 核心职责 |
| --- | --- | --- |
| **宿主组合与路由入口** | `src/desktop/`、`src/mobile/`、`src/dispatch.rs`、`src/routes/`、`src/loopback.rs` | `DesktopHost`、`MobileHost`（Android 单进程宿主与回环网关）、`routesWithRegistry`、`NativeDispatch`（对话流式端点）与 `ControlRoutes`（全部 `/api/*` 业务路由，含 `routes/workbench.rs` 通用模块包管理、`routes/workspaceCollab/` 协作空间业务路由与 `routes/science/` 科研业务路由） |
| **协作空间与科研集成** | `src/workspaceCollab/`、`src/routes/workspaceCollab/`、`src/science/`、`src/routes/science/` | `WorkspaceHub`（持有唯一 `WorkspaceAdapter`、`CfDeployer` 与 `CfCardRegistry` 预检交互等待通道）及 52 条 `/api/workspace/*` 原生路由（`localClient` 与 `devicePolicy` 守卫、`{ code: 0, data, message }` 信封与 `409` 冲突数据透传）；以及 `coda-science`、`ScienceRunRegistry`、Science 三态门控与 50 条 `/api/science/*` 科研工作区业务路由 |
| **对话回合与历史** | `src/turn/`、`src/driver/`、`src/events/`、`src/steering.rs`、`src/profile.rs`、`src/history/`、`src/management/` | Coda / Work / Harness / 临时会话共用的回合驱动、NDJSON 事件流、插话队列、C3 v2 历史树（`LockKind::Owner` 会话占有锁 + 原文件 SHA-256 CAS + `PATCH /api/agent/archive` 会话归档状态 + 旧会话转换） |
| **权限审查与页面交互** | `src/policy/`、`src/approval/`、`src/interactions.rs` | 调用 `PolicyWorker` 执行 `reviewToolCall`、签发一次性执行许可 `TurnApproval`、结算主人授权卡/提问卡/模型选择卡与工作台页面桥调用 |
| **模型、上下文与记忆** | `src/model/`、`src/context/`、`src/memory/` | `ModelAuthority` 逐次复核模型授权并记录 `dailyUsage.json`；请求前消息裁剪投影、Token 估算与压缩；基于 `rusqlite` 的双库四档分层记忆 `MemoryStore`（主库 `memory.db` + 独立遗忘池 `ephemeral.db`、`.memory/MEMORY.md` 双向同步、周期睡眠整理器 `MemoryConsolidator` 与加权 RRF 向量混合检索） |
| **工具注册、原生内置工具与执行器** | `src/tools.rs`、`src/builtinTools/`、`src/registry/`、`src/files/`、`src/shell/`、`src/executors/` | 统一 `ToolCatalog`（供 Coda、Work/Harness/Science 与对外 `/mcp` 共用）、`PageControl`、原生内置工具宿主框架（`BuiltinToolPlugin`、`BuiltinToolRegistry`、`BuiltinToolExecutor` 与启动期对账，共 16 个原生内置工具组：含 R3a 改名迁移后的 `builtinTools::files`（`id = "files"`，`migrateLegacyWorkspaceToolToFiles` 一次性幂等启动迁移）与 `builtinTools::workspace`（`id = "workspace"`，12 小驼峰工具 + MCP 资源 `coda://workspace/ops-kb-skill`）以及其余 14 个原生工具）、进程组/Job 托管终端命令（Windows 下当工作区位于 WSL UNC 且未指定 `shellPath` 时自动经 `wsl.exe -d <Distro> --cd <linuxPath>` 执行）与原生浏览器 CDP、FFmpeg、ASR 及科研工具执行器 `ScienceHostExecutor` |
| **自定义 v2 插件与后台连接器** | `src/plugins/` | `PluginRuntime`、`PluginServices`、受 `bot` feature 门控的 `BackgroundPlugins`（`mailbox`/`qqOfficial`/`fishPet`）、`oxc` 隔离子进程编译器与安装器（`<data>/toolsV2` 专供用户自定义 v2 工具插件；原 `packages/tools/*` 15 个内置工具已按 [`nativeToolsAndRustBuildDesign.md`](../../docs/nativeToolsAndRustBuildDesign.md) R1–R3 全量迁入 `src/builtinTools/` 并退役删除） |
| **MCP 与多智能体协作** | `src/mcpClient/`、`src/mcpServer/`、`src/delegation/` | 外部 MCP 客户端 `McpClients`（stdio/HTTP/SSE/DXT）；对外 `McpHost`（`/mcp`、独立回环端口与 `--coda-mcp-stdio`）；`runTeam`、子任务与远端 A2A（凭据仅存系统钥匙串） |
| **媒体任务与辅助模块** | `src/media/`、`src/docExtract.rs`、`src/remoteDesktop/` | `MediaTaskEngine`（`.coda/tasks.json` 单一写者）、二进制参考文档抽取工作进程；`src/remoteDesktop/` 为 RD0 图形桌面远程适配契约预留空位（见 [`docs/remoteDesktopDesign.md`](../../docs/remoteDesktopDesign.md)，占位期无运行时副作用） |

## 路由与编译期内嵌要点

- **新增或修改路由**：统一在 `src/routes/mod.rs`（`Route::lookup`）或 `src/dispatch.rs` 登记，必须复用 `routes/guard.rs`（`devicePolicy`、`localClient`、`appRequest`）、`routes/workspace.rs`（`resolveWorkspace`，统一借助 `coda_core::path` 规范化并兼容 WSL UNC）、`routes/files/fsPath.rs` 及 `routes/files/pairedGuard.rs`，不得手写绕过守卫。
- **远程 VPS 路由（`/api/harness/remote/*`，49 条，仅 `harness` feature）**：`src/routes/harnessRemote/mod.rs` 的 `Op::lookup` 只在 `coda_harness::isHarnessRoutePath` 判定为 Harness 路径时匹配，未编入 `harness` 的构建不编译该模块，该前缀与其他未知路径同样落入未接管分支。路由先过 `devicePolicy`（`/api/harness/remote` 已列入 `relayLocalOnly` 与 `pairedLocalOnly`），再过 `guard::strictLocal`（要求 `RequestSource::Local` 且 `appPage && desktop && localClient && localOwner`，GET 与事件流同样适用，不复用对非本机来源放行的 `localClient`）；正文反序列化为 `coda_harness::remote::api` 类型，非空正文须为 `application/json`，普通请求上限 64 KiB、终端输入上限 1.5 MiB，解析错误不回显 serde 文本；`RemoteError` 映射为 `{ code, data: { code }, message }` 信封并带原 HTTP 状态；`GET /events` 以 `events::pipe`（`StreamKind::Persistent` 心跳与响应头）输出 `RemoteHub::openStream` 的 NDJSON，响应体被丢弃时调用 `closeStream`。H1a-1 的 14 条为主机（列表 / 新建 / 导入 / 更新 / 删除 / 连接 / 断开）、事件流与订阅、终端（列表 / 新建 / 关闭 / 输入 / 改尺寸）；H1a-2 新增 8 条：`GET /terminals/:id/history`（`capture-pane` 历史）、`POST /terminals/:id/files`（文件与截图上传）、`GET /hosts/:id/probe`（远端探针）、`GET` / `DELETE /hosts/:id/footprint`（远端痕迹统计与清理）、`GET` / `POST /hosts/:id/forwards` 与 `DELETE /forwards/:id`（本机正向转发）；H1b 新增 `POST /terminals/:id/reclaim`（真人收回控制权）；H2a 新增 26 条：远端文件栏 8 条（`POST /hosts/:id/files/{list,preview,upload,download,stage,mkdir,delete}` 与 `DELETE /stages/:id`，路径一律放在 JSON 正文里）与工作树镜像同步 18 条（`/sync/bindings`、`/sync/preflight` 与绑定级的状态、设置、暂停 / 继续、同步屏障、熔断与冲突处理、待审、回收目录、对比、历史回流），尚未实现的接口返回 501 `NOT_IMPLEMENTED`。`Control` 在首次使用时创建 `RemoteHub`（目录 `<data>/harness/`），桌面停服路径经 `Control::shutdownHarness()` 关闭全部终端与 SSH 连接。
- **Harness 远程 VPS 原生工具（`src/builtinTools/harnessRemote.rs`、`harnessRemoteCards.rs`，仅 `harness` feature）**：内置插件 `harnessRemote` 提供 `vpsListSessions`、`vpsTerminalOpen`、`vpsTerminalTakeover`、`vpsTerminalSnapshot`、`vpsTerminalSend`、`vpsTerminalWait`、`vpsAgentTranscript`、`vpsExec`，经 `RemoteHub` 操作远端原生 TUI。只对电脑本机主人的页面对话回合展开（`tools.rs` 可见性判定），不进对外 `/mcp`，工具名保留不得被插件与 MCP 来源占用；开新终端与申请接管每次授权，借用、代答远端对话框、疑似本机内容外传与上传本机文件由执行器弹卡，主人拒绝返回 `OWNER_DENIED`；回合结束经 `runEnd` 统一交还该回合持有的接管与借用。读屏、等待、会话记录与远端命令输出是回合污点源（`approval/guard.rs`），污点回合内的本机高风险操作一律要主人确认。
- **Harness SSH 凭据（`SecretStore`）**：`routes/harnessRemote/secrets.rs` 的 `VaultSecrets` 以 `Control::vaultProfile()` 为作用域，经 `coda_core::credentials::Vault::harnessSsh` 的分片存储（单条上限 16 KiB）保存私钥正文、密码与口令，磁盘只见 43 字符随机句柄；钥匙串不可用时返回 `503 VAULT_UNAVAILABLE`，绝不降级为明文。
- **构建期内嵌（`build.rs`）**：严禁新增 `Command::new("bun")` 调用；`build.rs` 已完全去 Bun 化，统一通过 `coda-bundler`（`oxc`）编译期转译内嵌脚本并校验读取静态 `.json` 真相源（`canvasOperations.json`、`mediaSchemas.json` 位于 `crates/codaRuntime/data/`），完整映射见 [`docs/developerWhitepaper.md` 第 2.6 节](../../docs/developerWhitepaper.md#26-构建期跨语言内嵌同步清单必查项)，修改任一内嵌源后必须重编本 crate。

## 常用命令

```sh
cargo check -p coda-runtime --locked
cargo clippy -p coda-runtime --locked
```
