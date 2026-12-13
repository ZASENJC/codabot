# 工具、插件与 MCP

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。

详见 [`docs/developerWhitepaper.md`](../developerWhitepaper.md) 与 [`docs/nativeToolsAndRustBuildDesign.md`](../nativeToolsAndRustBuildDesign.md)。

## 内置工具与插件

- **内置工具原生化**：客户端内置工具统一由 `crates/codaRuntime`（`codaRuntime::builtinTools`）原生实现，并管理启停（`.disabled`）、卸载（`.removed`）、配置（`<data>/toolData/<id>/config.json`）与系统钥匙串凭据；禁止新增 TS 内置工具包。
  工作区文件工具的标识为 `"files"`，`"workspace"` 标识归 Coda for Work 协作空间工具组。内置工具的对话卡片与设置面板放 `apps/desktop/web/src/components/builtinTools/`，经动态 `import()` 按需懒加载；画布共享类型与 Schema 收口至 `@coda/contracts`。
- **自定义工具插件**：用户导入或经 `pluginBuilder` 构建的自定义/第三方工具插件统一用 v2 单文件 ESM 格式（`<data>/toolsV2/<name>.tool.js`），在 `crates/codaPluginHost` QuickJS 中经 `@coda/host` C1 门禁运行；v1 工具插件已全面移除。
- **画布与文档扩展**：节点、扩展、团队专属的组件、提示词、预设和业务逻辑放在所属插件包内；跨节点共享的放 `packages/nodeShared`（`@coda/node-shared`）；`packages/nodeScaffold` 只放通用节点能力、构建配置和宿主接口。节点、扩展、团队仍按 v1 清单契约运行。

## 工具化与 MCP（Coda 对话可调用，详见 `crates/codaRuntime/readme.md`）

- **一份实现，多处对接**：内置工具、自定义插件与业务模块对外提供的能力，一律以统一工具声明（`name`、`description`、JSON Schema 参数、取消感知执行器；内置工具在 `crates/codaRuntime` 原生实现，自定义 v2 插件经 `ToolPluginV2.createTools` 声明），每项能力只有一份实现。
  Coda、内置 Agent（Work / Harness / Science）与对外 MCP 都由宿主从同一份工具注册（`crates/codaRuntime/src/registry/tools.rs` 与 `ToolCatalog`）对接，不另写 MCP 专用或 Coda 专用实现，也不在 Skill 或提示词里复制工具逻辑。
  新增或改动的能力必须同时能在 Coda 对话中调用、经对外 MCP 暴露，否则视为未完成。另按[单聊本地内核](./bot.md#单聊本地内核)隔离内部回忆接口与主人专属切换操作。其余例外两类：① Harness 远程 VPS 工具组 `harnessRemote`（远端终端操控、文件、端口、Git 审阅与镜像同步，见 [`docs/harnessRemoteDesign.md`](../harnessRemoteDesign.md) 与 [`docs/harnessRemoteToolkitDesign.md`](../harnessRemoteToolkitDesign.md)）：全局 MCP 令牌的会话看不到这些工具；对外只经作用域授权开放——agy 会话由 Coda 随会话自动授权（ACP `mcpServers` 注入），其他 MCP 客户端由主人在 Harness 远程面板「⋯ → 外部 Agent 授权」按客户端签发 `coda_hrt_` 令牌（限定工具子集、主机范围与本机工程目录，可吊销）。
  外部来源需要主人授权的调用只在 Coda Harness 页面弹卡，外部客户端自己的确认不算数；接管随 MCP / ACP 会话结束交还；发往远端的文字做密钥特征扫描、本机路径限授权目录。主机与凭据编辑、信任指纹、批准信任门待审、tmux 与远端助手同意、结束远端会话、删除绑定、OSC 52、清理痕迹只给真人，不做成工具。
  ② **会话内控制与编排原语**：由宿主注入、离开当前对话回合即无语义的工具（如 `todoPlan`、`subAgent` / `report`、`updateGoal`、权限连接器的会话内授予 `permissionConnector`，以及 Harness 会话后台服务的 `bashOutput` / `bashStop`）只在 Coda 对话与内置 Agent 回合内开放，不经对外 MCP 暴露，但仍须在 `reviewToolCall()` 登记风险类别。
  纯人机或系统设施（远程桌面、设备接力、账号与设置管理等）不是模型工具，不适用本节；若后续把这类设施做成 Agent 可调用工具（如远程桌面 RD5），须像 `harnessRemote` 一样在本节单独登记例外。
- **调用路径**：内置内核在进程内直接调用工具。Bot 单聊的本机 Codex、agy 子进程经[回合授权](../botLocalKernelsDesign.md#模块调用)连接宿主，只在该回合内按需查询和调用已注册工具，沿用原始来源、工作区和权限。检索与派发入口本身属于会话内原语，不能转接其他 MCP 或授予对外令牌。对外 MCP 由宿主（`crates/codaRuntime/src/mcpServer` 与 `desktop/mcpSource.rs` 的 `NativeMcpSource`）从同一注册包装，遵守现有开关、Bearer 凭证、Host/Origin 与工作区边界。
  用户接入的外部 MCP 服务由宿主作为客户端接入（`crates/codaRuntime/src/mcpClient` 的 `McpClients`），Coda 与 Work 共用。
- **各类模块的接法**：节点能力经 `workbench` / `nodeTools` 调用，不为每种节点单建工具；团队经 `runTeam`。音乐、语音转写、FFmpeg、媒体生成、联网搜索、受控浏览器、社交/邮箱连接器与 Work 协作空间（`"workspace"` 工具组，工具的唯一目录在 `crates/codaWork/src/toolCatalog.rs`，经 Coda 回合、本机 `/mcp`（含 `coda_wst_` 作用域授权与 ACP 注入）与远端 `apps/workspace` `/mcp` 三个出口同构暴露并附 `coda://workspace/ops-kb-skill` 资源，见 [`docs/workWorkspaceToolkitDesign.md`](../workWorkspaceToolkitDesign.md)）等客户端内置能力统一在 `crates/codaRuntime` 原生工具层实现，支持按工具启停与配置；用户自建扩展能力做成 v2 `.tool.js` 插件。
  `appOperations` 对 Coda 只开放给主人。纯界面扩展（`packages/ext`）不要求工具化；`apps/lite` 是有信任边界的云端服务端，不纳入。
- **协作空间工具包同步硬规则**：任何协作空间功能、`/api/workspace/*` 路由或字段变更，必须在同一改动内同步 Rust 工具目录与执行器（`crates/codaWork/src/{toolCatalog,tools}.rs`）、路由归类（`crates/codaRuntime/src/routes/workspaceCollab/mod.rs` 的 `routeTable` 与 `Op::binding()`；只给真人的操作登记为 `HumanOnly` 并写明理由，绝不做成工具）、远端 Worker MCP（`apps/workspace/src/mcp.ts`、`auth.ts`）、`packages/bot` 工具组与审查分级、`botToolLabels.ts`、插件保留名单、污点来源与团队排除，以及 `docs/workWorkspaceToolkitDesign.md` 第 2、8 节所列文档；提交前跑 `bun run --cwd packages/contracts validate:inventory`（含协作空间工具包防漂移核对）。
  公网暴露、破坏性操作与本机文件上传一律由执行器强制主人授权卡，外部来源的卡只在 Coda 桌面弹。
- **权限登记**：新工具必须在 `packages/bot` 的 `reviewToolCall()` 中登记风险类别（只读、改工作区、改全局、消耗算力、对外发送或上传、删除覆盖）。未登记的工具、外部 MCP 工具与 `appOperations` 写操作默认需要主人授权；硬性禁止的操作在任何模式下都不放行，宿主、插件与外部 MCP 都不能放宽。工具返回中的密钥等敏感字段统一脱敏。
- **Skill 只写流程**：Skill 只描述多步编排、先后顺序与领域规范（如工作台、分集流程），不承担能力，也不能代替工具；给外部 Agent 的说明经 MCP resources（`crates/codaRuntime/src/routes/mcp/skill.md`）提供。
