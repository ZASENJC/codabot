# 新版本内核、插件与 Bot 架构关系图

桌面、Android 与原生 iOS 客户端均为进程内单 Rust 宿主（`crates/codaRuntime`，旧 Bun 后端已退役）；原生内置工具组在 `crates/codaRuntime/src/builtinTools/` 实现（工作区文件工具为 `files`，文档会话工具为 [`documents`](../crates/codaRuntime/src/builtinTools/documents.rs)，Work 协作空间 35 工具组 `workspace` 受 `work` 构建特性门控，远程 VPS 24 工具组 `harnessRemote` 受 `harness` 构建特性门控），各工具专属 `.vue` 卡片、面板与浏览器状态视图在 `apps/desktop/web/src/components/builtinTools/` 按需懒加载（构建路线见 [`nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)），QuickJS 沙箱（`crates/codaPluginHost` + C1 门禁）专用于用户自定义/第三方 v2 工具插件与 `@coda/bot` 纯策略求值。图示不代表已安装客户端或线上部署版本。

Coda 默认与 Work 共用 codacli。桌面本机和经主工作机批准的 iOS 电脑单聊还可选用[本地外部内核](./botLocalKernelsDesign.md)。Bot 核心提供身份与策略。三种内核共用[角色人设解析](../packages/bot/src/index.ts)，[交接与增量笔记](./botLocalKernelsDesign.md#上下文交接)由宿主按线程管理。宿主负责装配和持久化，插件通过各自的接口提供能力。产品层面的划分（Coda Bot、Coda Harness、Coda for Work、Coda for Science，以及共用内核 codacli）见 [产品系列与模块架构](./productFamily.md)；本文只描述内核与插件的关系。“共享 Agent 内核”是自研内核 codacli（N0a 起取代 pi），桌面经 `crates/codaKernel` 进程内链接。

## 总体关系

从上到下读：**产品模式 → 共享内核 → 扩展能力**。主图只表示调用关系，注册和权限细节放在下表。

```mermaid
flowchart TB
  coda["Coda / Bot<br/>人设 · 权限 · 多 Bot 协作"]
  work["Work<br/>工作台 · 内置 Agent"]
  kernel["共享 Agent 内核<br/>模型循环 · 会话 · 上下文 · 流式输出"]
  tools["工具插件<br/>文件 · 搜索 · 媒体 · 社交"]
  nodes["节点插件<br/>画布节点 · 节点函数"]
  teams["团队插件<br/>成员分工 · 任务协作"]

  ios["UIKit 对话页"] -->|手机本机| phone["手机 Rust 宿主"]
  phone -->|本机 Bot| kernel
  ios -->|选择电脑执行| coda
  coda -->|本机或可信主工作机单聊| native["本机 Codex / agy"]
  native -->|回合授权| recall["只读 MCP · 单聊历史与记忆"]
  native -->|独立回合授权| actions["按需检索 · 模块工具"]
  actions -->|原始上下文与宿主审查| tools
  coda -->|宿主注入 Bot 身份| kernel
  work -->|默认 Agent 身份| kernel
  kernel -->|调用已装配工具| tools
  kernel -->|经工作台页面桥接| nodes
  kernel -->|统一 runTeam 与 Work subAgent| teams

  classDef mode fill:#EFF6FF,stroke:#3B82F6,color:#1E3A8A
  classDef runtime fill:#F5F3FF,stroke:#8B5CF6,color:#4C1D95
  classDef plugin fill:#F0FDFA,stroke:#14B8A6,color:#134E4A
  class coda,work mode
  class kernel runtime
  class tools,nodes,teams plugin
```

| 层级 | 负责什么 | 桌面（Rust） | Android（Rust 手机本机 / 连接电脑） |
| --- | --- | --- | --- |
| Bot 核心 | 人设、提示词、发送者权限与工具审查规则 | `packages/bot`，构建期内嵌进 `crates/codaPluginHost`，由 `crates/codaRuntime/src/policy` 在 QuickJS 中执行 | 同左（连接电脑时走桌面宿主） |
| Bot 宿主 | 登记、独立目录、协作、定时任务；把身份与工具装配为 profile | `crates/codaRuntime` 的 `profile.rs`、`bot/registry.rs`（`BotRegistryStore`）、`routes/bot/`（管理与 `BotScheduler`）、`registry/collab/` | 未连电脑运行 `crates/codaRuntime/src/mobile/`（`Platform::Phone` 纯聊天，不含群聊协作） |
| 共享执行内核 | 运行模型循环，维护会话、上下文、取消和流式输出 | codacli（`crates/codaKernel`）+ `crates/codaRuntime` 的 `turn`、`driver`、`history`、`context` | 同左（`mobile` 回环网关驱动） |
| 工具装配 | 汇聚原生内置工具与自定义 v2 插件，Bot 再应用绑定与审查 | `crates/codaRuntime` 的 `registry/tools.rs`、`builtinTools/` 与 `plugins/`（`PluginRuntime` 自定义 v2） | 手机本机工具目录为空；连接电脑时代理至桌面 |
| 扩展能力 | 内置原生工具、自定义工具插件、画布节点、团队各自实现业务 | `codaRuntime::builtinTools`、`data/toolsV2`、`packages/nodes`、`packages/teams` | 手机本机不加载插件 |

`packages/bot` 不访问磁盘或网络，模型循环由宿主中的共享运行时执行。本仓库没有独立的 `packages/kernel`，内核能力在 codacli 仓库实现。文档编辑器与预览器属于前端扩展，由 Work 页面加载，详见下方插件接入表。

## 配套关系

### 模型调用

```mermaid
flowchart LR
  kernel["共享内核"] --> router["模型路由"]
  router -->|在线| gateway["在线模型网关 /v1<br/>（外部服务）"]
  router -->|显式离线配置| custom["自定义供应商"]
```

在线身份认证服务独立负责登录、OIDC 与账号管理，为在线模型访问签发令牌；在线模型网关为独立外部服务。`packages/media`、`packages/providers`、`packages/file` 等提供共享业务与基础能力。

### MCP 接入

两行分别表示对外提供能力和接入外部能力。

```mermaid
flowchart LR
  external["外部 Agent / MCP 客户端"] --> server["本机 MCP 服务"]
  server --> adapter["NativeMcpSource"]
  adapter --> shared["共享工具注册（ToolCatalog）"]

  work["Coda / Work Agent"] --> client["MCP 客户端"]
  client --> remote["外部 MCP 服务"]
```

对外 MCP 与 Coda/Work 回合共用同一份工具注册，走自己的凭证与工作区校验：桌面由 `crates/codaRuntime/src/mcpServer`（`McpHost`，含 `/mcp`、独立监听与 stdio）经 `desktop/mcpSource.rs` 的 `NativeMcpSource` 调用 `registry/mcpSource.rs`，与对话共用 `registry/discovery.rs` 和 `registry/tools.rs`（Android 手机本机工具目录为空，`/mcp*` 返回 403）。例外按 [`AGENTS.md`「工具化与 MCP」](../AGENTS.md#工具化与-mcpcoda-对话可调用详见-cratescodaruntimereadmemd)：全局 MCP 令牌看不到 `harnessRemote`，该组只经作用域授权开放（`mcpServer/access.rs` 认 `coda_hrt_` 令牌，授权在 `harnessAccess/mod.rs`）；协作空间工具包（`coda_wst_` 令牌，授权在 `workspaceToolkit/grants.rs`）与桌面受控浏览器工具包（`coda_brt_` 令牌，`browserToolkit/`）同样支持作用域授权与 ACP 注入；`todoPlan`、`subAgent` / `report`、`updateGoal`、`bashOutput` / `bashStop` 等会话内编排原语不经对外 MCP 暴露。外部 MCP 客户端在桌面是 `mcpClient`（`McpClients`）。Coda 与 Work 均可加载外部 MCP，服务可单独关闭 Coda 可用；Coda 调用继续经过工具审查。Bot、Work 和 MCP 的可用工具受各自上下文限制。


## 插件怎样接入

| 类型 | 定义与构建 | 运行时接法 | 与 Bot 的关系 |
| --- | --- | --- | --- |
| 内置工具（原生） | `crates/codaRuntime/src/builtinTools/` + `apps/desktop/web/src/components/builtinTools/`（原 `packages/tools/*` 已于 R1–R3 迁入并退役） | 原生注册至 `ToolCatalog`，专属 `.vue` 卡片/配置面板在前端按需懒加载 | Bot 按绑定过滤，统一经 `toolsForSender` 与 `reviewToolCall` 审查 |
| 自定义工具插件（v2） | `pluginBuilder` / `@coda/tools-scaffold`，单文件 `.tool.js` 存于 `data/toolsV2/` | `createTools` 返回工具定义，在 `crates/codaPluginHost` QuickJS 中运行，I/O 只经 `@coda/host` C1 门禁 | 同上；安装带宿主能力的插件须主人授权写入 `grants.json` |
| 节点插件 | `packages/nodes` + `nodeScaffold`，产物 `.umd.js` | Work 页面加载 UI，注册节点函数 | Bot 通过 `workbench` 向页面发出操作，再调用实际节点函数 |
| 团队 | `packages/teams` + `teamScaffold`，产物 `.agent.zip` | 统一 `runTeam` 供 Coda、Work 与 MCP 使用，Work 另有 `subAgent`；成员按团队清单获得能力 | Bot 团队调用受插件绑定与工具审查约束；Bot 之间的 `messageBot` 协作是另一条链路 |
| 文档扩展 | `packages/ext` + `extScaffold` | 前端通过宿主 context 加载编辑器、预览器 | 属于界面扩展；文档操作使用既有工具与页面控制链路 |
| Skill | `packages/skills` 及宿主支持的技能目录 | 作为流程说明和领域规则加载 | 可按单个 Bot 的技能绑定过滤；不承担工具执行实现 |

内置工具与自定义工具插件均可提供后端工具、对话结果卡片与配置面板（内置工具 `.vue` 视图由 `apps/desktop/web` 动态 `import()` 懒加载，自定义第三方插件回退经 `/api/tools/renderers` 与 `/api/tools/client` 下发客户端脚本，绝不暴露后端代码与凭据）。`qqOfficial`、`biliEyes`、`fishPet`、`mailbox` 等内置能力在 `codaRuntime` 内生实现并保持可独立启停、配置与卸载。

一个插件可以提供多个工具。宿主向插件注入工作目录、该插件配置、专属数据目录及文件等能力，不把应用全局设置直接交给插件。插件机制和 shell 均不等于操作系统级沙箱。

## Bot 调用插件的链路

```mermaid
sequenceDiagram
  actor owner as 用户
  participant ui as Coda 页面
  participant host as Bot 宿主
  participant core as packages/bot
  participant runtime as 共享 Agent run
  participant review as 宿主 reviewTools
  participant tool as 插件工具
  owner->>ui: 发送消息
  ui->>host: POST /api/bot
  host->>core: 获取人设、提示词与发送者权限规则
  host->>host: 加载插件、应用绑定、包装审查
  host->>runtime: 注入 profile 并运行
  runtime->>review: 调用插件工具
  review->>core: reviewToolCall 判定
  alt 允许执行
    review->>tool: 执行
    tool-->>review: 结果
  else 需要授权
    opt 自动模式
      review->>review: 复核主人本轮原话
    end
    opt 仍需授权且存在提问通道
      review->>ui: 显示授权卡
      owner->>ui: 允许或拒绝
      ui->>review: 返回决定
    end
    alt 已获准
      review->>tool: 执行
      tool-->>review: 结果
    else 未获准或无法提问
      review->>review: 拒绝执行
    end
  else 硬性禁止
    review->>review: 拒绝执行
  end
  review-->>runtime: 返回结果或错误
  runtime-->>ui: NDJSON 流式事件
```

该时序描述经审查包装的工具调用。“宿主 reviewTools”对应 `crates/codaRuntime` 的 `policy`（QuickJS 中的 `reviewToolCall`）、`approval`（一次性执行许可）与 `interactions`（授权卡、提问卡）。运行时另行装配记忆、工具组展开等内部工具，其边界由各自实现负责。

媒体生成还有专门的模型选择流程：用户在场时，宿主先提供模型选择卡，选中同时授权本次生成；无提问通道时走普通审查。自动模式的原话复核失败会退回授权流程；硬性禁止不因“完全访问”而放行。

## 数据与运行边界

```mermaid
flowchart LR
  bot["Bot 宿主"] --> home["~/.coda" ]
  home --> sessions[".agent/sessions<br/>Bot 与群聊会话"]
  home --> register["bots.json<br/>Bot / 分组 / 插件绑定 / 定时任务"]
  home --> own["cd-uuid<br/>每个 Bot 的专属文件夹"]
  home --> shared["shared / assets / skill<br/>共享文件、媒体与技能"]
  work["Work"] --> project["用户工程目录<br/>工程文件与独立的 .agent 会话"]
  bot --> memories["应用数据目录<br/>persona.md / memory.md / memories/{memory,ephemeral}.db"]
  work -->|共享主人记忆| memories
```

- Bot 文件工具写入限定在当前 Bot 的 `cd-<uuid>/` 与顶层 `shared/`、`assets/`、`skill/`；其他 Bot 的专属目录可读，协作复制使用 `copyBotFile`。内部会话、清单和登记文件受写保护。shell 的能力另外由权限模式约束。
- Bot 操作 Work 经 `workbenchCall` 下发到当前对话页面，再由页面回传结果；必须核对最近项目、工作区授权与工程占用。转达、群聊成员回合与例行任务没有这条页面通道。
- Bot 与 Work 共享执行实现，分别保存会话；主人记忆可共享，个人与群聊记忆按作用域读写。
- [原生 iOS](../apps/ios/readme.md) 本机使用内置内核。电脑单聊的外部进程运行在电脑上。[Bot 主工作机](./botContinuity.md)与 [Harness 设备授权](./iosNativeDesign.md#64-harness)分别审批。
- Android 独立运行时只做模型对话，不启用本机工具；连接电脑后使用电脑宿主上的能力和数据。
- 设备互联与 Web 接力把请求交给执行设备。云端中继不承担 Bot 内核，也不保存工程副本。

## 当前接入与权限边界

| 项目 | 当前源码 | 图示处理 |
| --- | --- | --- |
| 外部 MCP 供 Coda/Work 共用 | 桌面 `mcpClient` 的 `McpClients` 由 Coda 与 Work 回合共用，并遵守各服务的 Coda 开关 | Coda 与 Work 共用 MCP 客户端 |
| 团队统一 `runTeam` 入口 | 桌面由 `registry/tools.rs` 登记、`delegation/team.rs` 执行；Work 另有 `subAgent` | 两种入口复用团队执行实现 |
| 一份工具实现供 Coda、Work、MCP 使用 | 桌面三者共用 `registry/tools.rs` 与 `ToolCatalog`；可用工具还受配置、页面和调用上下文限制，`harnessRemote` 与会话内编排原语按上文例外 | 表示工具实现复用，不表示所有入口能力完全相同 |
| Bot 与 MCP 权限 | Bot 使用发送者过滤、插件绑定和调用审查；MCP 使用自身开关、凭证、目标目录与页面校验 | 不把 Bot 授权卡串到对外 MCP 请求中 |

## 源码索引

| 关系 | 客户端宿主（Rust，`crates/codaRuntime/src/`） |
| --- | --- |
| Bot HTTP 入口与回合 | [dispatch.rs](../crates/codaRuntime/src/dispatch.rs)、[turn/](../crates/codaRuntime/src/turn/mod.rs)、[driver/](../crates/codaRuntime/src/driver/mod.rs)（Android 本机见 `mobile/`） |
| Bot profile、绑定过滤、跨 Bot 协作与群聊 | [profile.rs](../crates/codaRuntime/src/profile.rs)、[registry/collab/](../crates/codaRuntime/src/registry/collab/mod.rs)、[routes/bot/](../crates/codaRuntime/src/routes/bot/mod.rs)、[groupRoom/](../crates/codaRuntime/src/groupRoom/mod.rs)（无主持群聊，见 [群聊设计](./botGroupChatDesign.md)） |
| Bot 纯策略与权限规则 | [packages/bot](../packages/bot/readme.md)，经 [policy/](../crates/codaRuntime/src/policy/mod.rs) 在 QuickJS 中执行 |
| 工具统一注册（原生内置工具 + 自定义 v2 插件） | [registry/tools.rs](../crates/codaRuntime/src/registry/tools.rs)、[tools.rs](../crates/codaRuntime/src/tools.rs)、[plugins/](../crates/codaRuntime/src/plugins/mod.rs)、[builtinTools/](../crates/codaRuntime/src/builtinTools/mod.rs) |
| 调用审查、授权卡与模型选择 | [approval/](../crates/codaRuntime/src/approval/mod.rs)、[interactions.rs](../crates/codaRuntime/src/interactions.rs) |
| 工作台页面桥接 | [interactions.rs](../crates/codaRuntime/src/interactions.rs)、[pageControl.rs](../crates/codaRuntime/src/pageControl.rs)（连接与命令）、[mcpServer/control.rs](../crates/codaRuntime/src/mcpServer/control.rs)（HTTP 适配）、[registry/control.rs](../crates/codaRuntime/src/registry/control.rs)（画布适配） |
| 对外 MCP 复用工具注册 | [mcpServer/](../crates/codaRuntime/src/mcpServer/mod.rs)、[共享目录](../crates/codaRuntime/src/registry/discovery.rs)、[MCP 清单](../crates/codaRuntime/src/registry/mcpSource.rs)、[目标与租约](../crates/codaRuntime/src/registry/mcpTarget.rs)、[桌面来源](../crates/codaRuntime/src/desktop/mcpSource.rs)、[harnessToolkit/](../crates/codaRuntime/src/harnessToolkit/mod.rs)（远程工具包）、[harnessAccess/](../crates/codaRuntime/src/harnessAccess/mod.rs)（作用域授权） |
| 内置工具、自定义插件、节点、团队与扩展规范 | [白皮书](./developerWhitepaper.md)、[原生工具与构建去 Bun 设计](./nativeToolsAndRustBuildDesign.md)、[工具脚手架](../packages/toolScaffold/readme.md)、[节点](../packages/nodeScaffold/readme.md)、[团队](../packages/teamScaffold/readme.md)、[界面扩展](../packages/extScaffold/readme.md) |

详细行为参见 [Coda 本体与模块入口](./botMode.md)、[记忆与上下文](./memoryAndContext.md) 与 [跨端接力](./crossDeviceHandoff.md)。
