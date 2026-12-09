# Coda Harness 本机 DeepSeek Harness 内核接入立项设计（DS0–DS4）

> 状态（2026-12-09）：**规划中，未开始实现**。立项分支 `plan/harnessDsh`。本文只写三项增量：把 Harness 现有的 ACP 内核接入从单一 `agy` 扩成多供应商、接入本机 DeepSeek Harness（`dsh --profile acp`），以及让 `dsh` 经 Coda 模型桥使用 Coda 账号模型与自定义模型。ACP 传输、事件流、会话面板与授权卡以 [`harnessAcpDesign.md`](./harnessAcpDesign.md) 为准；模型路由与凭据边界以 [`developerWhitepaper.md`](./developerWhitepaper.md) 与 [`crates/codaCore/readme.md`](../crates/codaCore/readme.md) 为准；视觉以 [`designSystem.md`](./designSystem.md) 为准。文中 `dsh` 的行为依据 `@deepseek-ai/dsh` `0.2.2-rc.5`（2026-12-05 发布）随包文档，标「DS0 核对」的项须实测后才算数。§9 的待决项由维护者拍板后写入 §1.4。

## 1. 目标与决策

### 1.1 背景

- **旧 DSH 兼容层为什么移除**：M2（`productFamily.md` D11，2026-12-02）删掉的是旧做法：启动 `dsh` 的 Web profile，走它私有的 HTTP RPC 与 `remote.mux` WebSocket，复制一份受管 `DSH_HOME`，并用补丁关掉 `dsh` 自己的账号、设置与模型页插件，界面挂在 `/api/modules/*` 与 `ModuleRuntime` 上。私有协议随版本变、要改造对方配置，维护成本高。
- **现在条件变了**：`dsh` 当前版本（`0.2.2-rc.5`）官方提供 ACP profile（`dsh --profile acp`，标准 ACP v1 over stdio，见其 `@deepseek-ai/dsh-acp` 文档），并在用户文档里正式支持「中转站、公司网关、自建服务器」类自定义模型 API（OpenAI Chat Completions / Responses、Anthropic Messages）。`dsh` 以 MIT 许可开源。
- **Harness 已有 ACP 内核**：`agy` 接入时就按「通用 ACP v1 客户端核心 + 供应商适配」两层设计（`A-D2`）。`dsh` 是第二个供应商，不恢复旧兼容层的任何部分。
- **模型代理已有先例**：本机 CC 立项（`plan/localClaudeCode`，设计 `docs/harnessLocalCcDesign.md`，尚未合入 `dev`）规划了 Rust 宿主内的「模型桥」。本立项与它共用同一个模型桥（§5.10）。

### 1.2 目标

- **会话面板第四个内核**：顶栏内核切换加 DeepSeek Harness 段，内核标识 `acp:dsh`。草稿、会话视图、输入浮岛、授权卡、左栏合流、右栏联动与 `agy`（`acp:agy`）和 Claude Code（`tui:claudeCode`）同一套设计与组件。
- **用本机安装的 `dsh`**：用户自己装的、未修改的 `dsh`，沿用用户自己的 `DSH_HOME`（缺省 `~/.dsh`）里的会话、技能与设置。
- **三类模型都能直接对话**：
  - **Coda 账号模型**：登录 Coda 账号后在线模型网关提供的模型。
  - **Coda 自定义模型**：用户在 Coda 设置里添加的离线自定义供应商（OpenAI 或 Anthropic 协议）。
  - **`dsh` 自带的模型**：用户在 `dsh` 里登录的 DeepSeek 账号、配置的 API Key 或自建供应商。由 `dsh` 直连，Coda 不经手（§9 Q1）。
- **凭据不出 Rust**：前两类经模型桥转发，Coda 的上游凭据只在 `modelProxy` 内；`dsh` 只拿到一枚只对回环模型桥有效、随进程吊销的随机令牌。
- **仅限 Harness**：只在桌面端 Coda Harness 会话面板内可用。

### 1.3 不做的事

- **不恢复旧 DSH 兼容层**：不用 Web profile、私有 RPC 与 `remote.mux`，不复制或改写 `DSH_HOME` 下的 profile、设置与凭据，不禁用 `dsh` 的任何插件，不恢复 `/api/modules/*`、`ModuleRuntime` 与 `packages/dshHarness`。
- **不分发、不改 `dsh`**：不打包、不下载、不代装、不修改 `dsh` 及其 Node 运行时，不替用户安装 `dsh` 插件。未安装时只给安装说明。
- **不碰 `dsh` 的凭据**：不读取 `$DSH_HOME/.credentials.yaml`、DeepSeek 账号令牌与项目 / 用户 `.env`；不代办 DeepSeek 登录。
- **不把 `dsh` 用作模型代理**：`dsh` 自带的模型（含 DeepSeek 账号）只在 `dsh` 会话里由 `dsh` 自己使用，不给 `codacli`、Coda Bot、例行任务、IM 连接器、Science 或对外 `/mcp`。
- **模型桥不对外**：不进对外 `/mcp`，不经接力与配对设备，不给后台任务。
- **不做远程 `dsh`**：远程主机上的 `dsh`（`tui:dsh`）不在本立项。
- **不用 `dsh` 的其他入口**：不用 `headless`、`sdk`、`web` profile 与 `dsh plugin`。ACP 不提供的计划、提问表单与会话分叉，本立项不另行补出（§4.4）。

### 1.4 用户已定

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `DS-U1` | 范围 | 只在 Coda Harness 中做兼容，其他产品与模块不涉及 |
| `DS-U2` | 前端 | 与 `agy`（ACP）和 Claude Code 内核一致的设计与实现方式 |
| `DS-U3` | 模型 | 支持直接用用户登录的模型与自定义供应商的模型对话（含义按 §9 Q1 确认） |
| `DS-U4` | 落地方式 | 先出立项文档，确认后再实现 |

### 1.5 方案要点（本文提议，随文档确认）

| 编号 | 议题 | 提议 | 章节 |
| --- | --- | --- | --- |
| `DS-D1` | 接入协议 | 用 `dsh` 官方 ACP profile（`dsh --profile acp`），复用 `crates/codaHarness/src/acp/` 的 ACP 客户端核心，新增 `dsh` 供应商适配；不用 `dsh` 私有的 SDK JSON-RPC | §4 |
| `DS-D2` | 多供应商化 | ACP 核心抽出供应商接口（探测、启动、能力、认证、额度），`agy` 与 `dsh` 各一个实现；连接池按「供应商 + 规范化工程目录」隔离；路由仍是 `/api/harness/acp/*`，请求与事件带 `vendor` | §4.1 |
| `DS-D3` | 启动 | 只用公开启动参数 `--profile acp` 与 `--patch <文件>`；工程目录作 `cwd`；沿用用户自己的 `DSH_HOME` | §4.3 |
| `DS-D4` | 模型接入 | Coda 生成一份单次启动覆盖层（`--patch`），只**新增**一个 `@deepseek-ai/dsh-llm-pi-ai` 实例，把 Coda 模型登记为几条自定义模型 API 路由，地址指向模型桥，凭据引用为环境变量名；不改用户已有的任何配置行 | §5.2 |
| `DS-D5` | 同协议直通 | 每个 Coda 模型以它本来的协议（OpenAI Chat / Responses、Anthropic Messages）暴露给 `dsh`，模型桥只做鉴权、改写模型名并转发，不做协议转换 | §5.5 |
| `DS-D6` | 授权粒度 | 每个 `dsh` 进程一枚 256 位随机令牌，只经子进程环境交付；令牌绑定该进程的工程目录与可用路由表，进程退出即吊销 | §5.4 |
| `DS-D7` | 模型选择 | 模型与思考强度走 ACP 标准 `session/set_config_option`（`model`、`reasoning_effort`），选项由 `dsh` 从自己的模型目录给出，Coda 模型与 `dsh` 自带模型同列；中栏按来源分组 | §5.3、§6.2 |
| `DS-D8` | 目录变化 | Coda 模型目录（登录、退出、换租户、增删自定义供应商）变化后，该进程标为过期，空闲时重启 `dsh` 并按需恢复会话；不在回合中途重启 | §5.7 |
| `DS-D9` | 历史展示 | ACP 的 `session/resume` 不回放历史；打开旧会话时，Coda 只读 `dsh` 自己的会话日志生成展示，不另存内容 | §4.5 |
| `DS-D10` | 工具 | `dsh` 用自己的原生工具；Coda 只经 ACP `mcpServers` 注入远程、协作空间与受控浏览器工具包，规则同 `A-D11`、`A-D13`、`A-D14` | §4.7 |
| `DS-D11` | 权限 | `dsh` 的 `session/request_permission` 在中栏弹授权卡；「完全访问」由 Coda 代答允许，须主人亲手开启并确认，读过不可信内容的会话仍逐次询问 | §4.6 |
| `DS-D12` | 与本机 CC 共用模型桥 | 同一个回环监听与令牌表；公共核心由两个立项中先开工的一方实现，`dsh` 只加路由表授权与 `/dsh/<路由>/` 下三种协议的直通入口 | §5.10 |
| `DS-D13` | 落地方式 | 立项分支 `plan/harnessDsh`，按阶段以 merge commit 合入 `dev`，不设预览开关，入口在 DS3 合入时开放 | §10 |

## 2. 现状与可复用件

| 能力 | 现有实现 | 本立项怎么用 |
| --- | --- | --- |
| ACP 客户端核心 | `crates/codaHarness/src/acp/`：`protocol.rs`（ACP v1 JSON-RPC）、`process.rs`（`supervisor::processGroup` 托管）、`hub.rs`（按工程目录的 `ConnPool`、会话表、权限回执、单条事件流）、`mapper.rs`（`session/update` 映射） | 原样复用，抽出供应商接口；`agy.rs` 变成供应商实现之一 |
| 工具包注入 | `acp/inject.rs` 的 `McpInjector` / `CombinedInjector`（`coda-remote`、`coda-workspace`、`coda-browser`） | 原样复用；`dsh` 支持 stdio MCP，`session/resume` 会重连 MCP |
| 宿主路由 | `crates/codaRuntime/src/routes/harnessAcp/`，16 条 `/api/harness/acp/*`，`strictLocal` + `relayLocalOnly` + `pairedLocalOnly` | 不新增路由族，请求体与查询加 `vendor` |
| 前端 ACP 视图 | `packages/harness/src/acp/`（`acpConversation.vue`、`acpSession.ts`、`acpApi.ts`、授权卡、计划停靠卡、提问卡），公共行组件 `src/rows/` | 复用；按供应商能力隐藏 `dsh` 没有的部件（§4.4） |
| 顶栏切换与左栏合流 | `harnessPage.vue` 的内核切换条、`leftRail/harnessLeftRail.vue` | 加 DeepSeek 段与 `acp:dsh` 会话徽章 |
| 模型权威 | `codaRuntime::model`：`ModelAuthority::open` → `BoundModel`（调用前后复核授权、记用量、`rebind`） | 每个（路由，模型）打开一个 `BoundModel`；新增原样转发方法（与本机 CC 共用，§5.5） |
| 模型代理 | `coda_core::modelProxy` 的 `onlineRouter`（`/m/online/v1/*`）与 `customRouter`（`/m/custom/<id>/<family>/*`），凭据只在 Rust | 模型桥经进程内调用这两组路由转发（旧 DSH 桥 `1d0c7203` 用 `gateway::callLocal` 做过同样的零端口调用，已随 M2 删除） |
| 模型目录 | 宿主 `GET /api/ai/models`（`ResolvedAiModel`：`modelId`、`customProviderId`、`protocol`、`reasoningLevels`、上下文与输出上限等） | 生成覆盖层里的模型表（只取支持流式与工具调用的文本模型） |
| 历史会话登记 | `<data>/harness/acpSessions.json`、`acpHiddenSessions.json` | 条目加 `vendor` |

## 3. 总体结构

```mermaid
flowchart LR
  subgraph Web["前端（packages/harness）"]
    Switch["顶栏切换\nCoda | Antigravity | Claude Code | DeepSeek"]
    View["ACP 会话视图\n（按供应商能力裁剪）"]
  end
  subgraph Rust["Rust 宿主"]
    Hub["AcpHub\n供应商 + 工程目录 → 连接池"]
    Dsh["dsh 适配\n探测 · 覆盖层 · 历史读取"]
    Bridge["模型桥（codaRuntime）\n127.0.0.1:随机端口\n每进程令牌 + 路由表"]
    Auth["ModelAuthority / BoundModel\nmodelProxy（凭据不出 Rust）"]
  end
  DSH["本机 dsh --profile acp\n（用户自己的 DSH_HOME）"]
  Up["在线模型网关 / Coda 自定义供应商"]
  DS["DeepSeek 等（dsh 自带供应商）"]
  Switch --> View <-->|"/api/harness/acp/*\n事件流"| Hub
  Hub --> Dsh -->|"stdio ACP v1"| DSH
  Hub -. "启动前签发令牌\n退出即吊销" .-> Bridge
  DSH -->|"Coda 路由\n原协议请求 + 令牌"| Bridge --> Auth --> Up
  DSH -->|"dsh 自己的凭据\nCoda 不经手"| DS
```

- **`crates/codaHarness`**：`acp/` 新增 `vendor.rs`（供应商接口）、`dsh.rs`（探测、启动、覆盖层生成、版本策略）、`dshLog.rs`（会话日志只读投影）；`hub.rs` 的连接池与会话表加供应商维度。模型桥在 codaHarness 一侧是宿主接口（与本机 CC 的 `LocalModelHost` 合为一个，写法同联调的 `LinkHost`）：启动 `dsh` 前申请令牌与路由表，进程结束时吊销。codaHarness 仍不依赖 `coda-runtime`。
- **`crates/codaRuntime`**：模型桥模块（监听、令牌表、路由表授权、同协议直通、用量与错误映射），实现上述宿主接口；`routes/harnessAcp/` 透传 `vendor`。
- **`packages/harness` 与 `packages/contracts`**：内核标识、供应商字段、顶栏段、模型分组、引导卡与能力裁剪。

## 4. ACP 多供应商化与 `dsh` 适配（DS1）

### 4.1 供应商接口

- **接口内容**：探测（路径、版本、是否可用）、启动命令与环境、`initialize` 后的能力声明、认证处理（`agy` 走官方认证方法，`dsh` 的 `authenticate` 直接成功）、可选额度查询（只有 `agy usage --json`）、设置项。
- **连接池**：键由「规范化工程目录」改为「供应商 + 规范化工程目录」。每个池仍是一个子进程，`cwd` 绑定工程目录，进程组与停服清理不变（`A-D3`）。
- **会话表**：会话键为「供应商 + `sessionId`」。会话级路由（`/sessions/:id/*`）按会话表查供应商，前端不必再传。
- **设置**：`acpSettings.json` 加 `dsh` 分节：`path`（缺省空，自动探测）、`fullAccess`（缺省关）、`remoteToolkit` / `workspaceToolkit` / `browserToolkit`（缺省开）。只存非机密项。
- **重构要求**：`agy` 的行为、合规红线 `C-1`～`C-6` 与现有接口不变，DS1 须做 `agy` 回归（§10）。

### 4.2 探测与版本

- **探测**：按 PATH 与常见 npm 全局目录找 `dsh`，可在设置里指定绝对路径；执行 `dsh --version` 取版本，按应用会话缓存，草稿态可重新探测。
- **Windows**：npm 全局安装得到的是 `dsh.cmd` 垫片。只识别 npm 生成的标准垫片，解析出 `@deepseek-ai/dsh/lib/bin.js` 与旁边或 PATH 上的 `node.exe` 后直接以参数数组启动，不经 `cmd.exe` 拼命令行（旧兼容层用过同一做法，DS0 在当前版本上复核）。
- **前提**：`dsh` 要求 Node.js ≥ 24.9。`dsh` 启动失败时如实显示它的报错与版本要求，Coda 不检查也不安装 Node。
- **版本策略**：DS0 实测通过的版本记入本文，作为最低支持版本，低于它时不可用并提示升级；比它新的版本照常使用，草稿态标「未验证版本」（§9 Q7）。

### 4.3 启动命令与环境

- **命令**：`dsh --profile acp --patch <覆盖层文件>`。没有可用的 Coda 模型时不生成覆盖层，也不带 `--patch`。不用 `--from-default-profile`（会重置用户的 profile）、`--dump-*` 与 `plugin` 子命令。
- **`DSH_HOME`**：沿用用户环境（未设置时 `dsh` 自己用 `~/.dsh`）。`acp` profile 首次使用时由 `dsh` 自己从模板初始化，Coda 不写入。
- **覆盖层文件**：写在 `<data>/harness/dsh/<进程号>.patch.yml`（`0o600`），只含路由地址、模型表与凭据引用的**变量名**，不含令牌；进程结束时删除，Coda 启动时清扫残留。
- **注入的环境变量**（只给这一个子进程）：
  - `CODA_MODEL_BRIDGE_KEY`：模型桥令牌。`dsh` 的凭据解析顺序是「`.credentials.yaml` 已保存值 → 继承的环境 → 项目 `.env` → 用户 `.env`」，用 Coda 专属变量名避免与用户已保存的凭据撞名；继承环境优先于项目 `.env`，仓库里的 `.env` 盖不过它（DS0 核对）。
  - 工具包桥接令牌：同 `agy`（`CODA_*_TOKEN`，由 `McpInjector` 签发）。
  - `DSH_USER_AGENT_SUFFIX`：如实标注由 Coda Harness 启动（只影响 `dsh` 发给自带供应商的归属标记，DS0 核对用法）。
- **不注入**：不改 `PATH` 以外的用户环境；不设代理变量（`dsh` 对回环地址始终直连，不经用户配置的 HTTP 代理）。
- **`clientInfo`**：`initialize` 如实申报 `{ name: "Coda Harness", version }`，同 `C-2`。

### 4.4 能力差异与界面裁剪

`dsh` 的 ACP 是「只面向自动化」的标准子集。中栏按供应商能力显示部件：

| 能力 | `agy` | `dsh`（据 0.2.2 文档） | 中栏处理 |
| --- | --- | --- | --- |
| 消息、思考、工具调用生命周期、上下文用量 | 有 | 有 | 同一套行组件 |
| 模型与思考强度（`set_config_option`） | 有 | 有（`model`、`reasoning_effort`） | 同一套模型弹层与思考滑块，模型按来源分组（§6.2） |
| 权限请求 | 有 | 有（一次性允许 / 拒绝） | 同一授权卡；没有「总是允许」类选项 |
| 会话列表 / 恢复 / 关闭 | 有 | 有 | 同 |
| `session/load` 回放历史 | 有 | **无** | Coda 只读 `dsh` 会话日志（§4.5） |
| 回合中追加输入（Steering） | 有 | **无**（每个会话一次一个提示词） | 回合进行中发送进入排队，回合结束后自动发出，同 CC 中栏 |
| 会话模式、斜线命令、计划、提问表单、分叉、终端 | 有 | **无** | 不显示模式菜单、计划停靠卡、提问卡与分叉；Harness 自己的面板动作照常 |
| 图片输入 | 有 | 视路由能力 | 按 `initialize` 的 `promptCapabilities` 与模型的输入类型决定是否允许 |
| 账号额度 | `agy usage --json` | 无 | 不显示额度胶囊 |

- **`dsh` 自带的待办与子代理工具**：在 ACP 里是普通工具调用，按通用工具行显示。是否给 `todo` 类工具做专门的清单展示，DS0 看到实际的工具名与参数后再定。
- **改文件与命令输出**：ACP 工具调用里的 `diff` 与命令内容是否按标准块给出，DS0 核对；给出时用现有 Diff 块与终端块，否则按参数与输出显示。

### 4.5 历史会话

- **列表**：`session/list` 按工程目录过滤，分页取摘要。规则同 `A-D5`：只列能读到历史的主会话，排除用户在左栏移除的会话；默认 10 条，展开更多。`origin: subagent` 的会话由 `dsh` 自己排除。
- **内容**：打开未在当前进程里活动的会话时，先 `session/resume`（重连 MCP，不回放），再只读 `dsh` 会话日志生成展示：只读 `$DSH_HOME/sessions/` 下该会话的日志（位置以 `dsh` 的 `session-persistence-jsonl` 配置为准，DS0 核对），按 `dsh` 文档公开的持久化事件目录取用户消息、助手消息、思考与工具调用，投影成与 ACP 实时事件相同的行。
- **格式变化**：日志带持久化类型指纹。指纹不在已知集合时不猜格式，只显示标题与「此版本的历史格式暂不支持展示，可以继续对话」，会话照常可用。
- **只读、不留存**：同 `TV-D7`：内容只在内存有界缓存，不复制到 Coda 数据目录，不读 `sessions/` 以外的文件。
- **Coda 之外建的会话**：同工程目录下用户自己用 `dsh` 建的会话也会列出并可续接（§9 Q3）。

### 4.6 权限

- **默认**：`dsh` 的权限请求全部交中栏授权卡，由主人点选。主人不在页面时请求保持挂起，回合等待；取消回合会撤销挂起的请求。
- **完全访问**：输入浮岛盾牌菜单里的开关，开启须主人确认风险说明（文案同 `A-D12`）。开启后 Coda 代答「允许」，但以下情况仍逐次弹卡：本会话已读过远端或网页等不可信内容（污点，`A-D11`）、请求来自 Coda 注入的工具包且执行器要求主人授权。设置项 `dsh.fullAccess` 默认关闭，不随别处带入。
- **`dsh` 自己的策略**：`dsh` 内部的审批策略（如工作区写入 / 询问）照常生效，Coda 不改它的配置；Coda 只决定怎么回答 `dsh` 发来的请求。

### 4.7 工具包注入

- **复用 `McpInjector`**：`session/new` 与 `session/resume` 的 `mcpServers` 注入 `coda-remote`、`coda-workspace`、`coda-browser`，签发、吊销、污点与开关语义同 `A-D11`、`A-D13`、`A-D14`。
- **吊销时机**：会话关闭、恢复失败、重新恢复（旧令牌先吊销）、`dsh` 进程退出或重启（§5.7）、Harness 停服。

## 5. 模型代理：模型桥的 `dsh` 入口（DS2）

### 5.1 思路

在 `dsh` 看来，Coda 只是一个用户添加的「自定义模型 API」：几条路由，每条一个协议、一个地址、一个凭据引用。这是 `dsh` 官方文档支持的用法，`dsh` 不需要知道 Coda 的存在。

- **对 `dsh`**：不改它的配置，不碰它的凭据，不拦它的其他流量。
- **对 Coda**：模型桥只认自己签的令牌，只放行覆盖层里登记的路由与模型，转发全部经 `BoundModel` 复核授权、经 `modelProxy` 注入上游凭据。
- **零转换**：`dsh` 内置的多协议适配器（`dsh-llm-pi-ai`）能说 Coda 模型用到的全部三种协议，所以每个模型都按它本来的协议走，模型桥不做格式转换。推理内容、工具调用流、缓存命中与用量字段都原样保留。这是 `dsh` 入口比本机 CC 入口简单的地方：CC 只说 Anthropic，模型桥要为它做转换（`LC-D6`）。

### 5.2 覆盖层（只新增一行）

`dsh` 的配置是按行叠加的补丁，后写的同 `id` 行会**整行替换**前面的配置。用户在 `dsh` 里配的供应商也在 `llm-pi-ai` 行里，所以覆盖层不改这一行，而是插入一个新 `id` 的同类适配器实例，只拥有 Coda 的路由（两个实例并存由 DS0 核对）：

```yaml
# Coda Harness 为本次启动生成，不含任何密钥
- insert:
    - id: codaModels
      name: '@deepseek-ai/dsh-llm-pi-ai'
      config:
        providers:
          coda:
            displayName: Coda 账号
            api: openai-completions
            baseURL: http://127.0.0.1:<端口>/dsh/coda/v1
            apiKeyEnv: CODA_MODEL_BRIDGE_KEY
            compat: { ... }            # 按账号网关实测填写，见 §5.6
            models:
              - id: <账号模型 ID>
                name: <显示名>
                contextWindow: <上下文窗口>
                maxTokens: <输出上限>
                input: [text, image]   # 按模型是否支持图片
                reasoningEfforts: { low: low, medium: medium, high: high }
          coda-responses:
            displayName: Coda 账号
            api: openai-responses
            baseURL: http://127.0.0.1:<端口>/dsh/coda-responses/v1
            apiKeyEnv: CODA_MODEL_BRIDGE_KEY
            models: [ ... ]
          coda-custom-<稳定键>:
            displayName: Coda 自定义 · <供应商名>
            api: anthropic-messages    # 或 openai-completions / openai-responses
            baseURL: http://127.0.0.1:<端口>/dsh/coda-custom-<稳定键>
            apiKeyEnv: CODA_MODEL_BRIDGE_KEY
            models: [ ... ]
```

- **路由键要稳定**：`dsh` 会把所选路由与模型记进会话日志，恢复会话时按记录还原选择，所以路由键跨启动不能变。账号模型按协议分 `coda` / `coda-responses`；自定义供应商用 `coda-custom-` 加由 `customProviderId` 派生的稳定键（小写，只含 `[a-z0-9-]`）。供应商被删除后它的路由消失，恢复那个会话时中栏提示重选模型。
- **只列能用的模型**：只放支持流式与工具调用的文本模型。没登录 Coda 账号就没有 `coda*` 路由；没有自定义供应商就没有 `coda-custom-*`；两者都没有就不带覆盖层。
- **地址拼接**：各协议的 `baseURL` 写法以 `dsh` 实际请求的路径为准（DS0 核对），模型桥只开放 `chat/completions`、`responses`、`messages` 三个终点。
- **不动 ACP 默认模型**：不改 `acp` 行（改它会整行替换）。新会话建好后，若主人在该工程目录记住过模型，Coda 立即用 `set_config_option` 切过去，再发首条提示词。

### 5.3 路由与模型表

- **授权表**：签发令牌时同时记下本进程的路由表：路由键 → { 来源（账号 / 自定义供应商 id）、协议、模型 ID 集合 }。请求的路由或模型不在表内一律拒绝。
- **模型 ID 映射**：账号路由里的模型 ID 就是 Coda 模型 ID；自定义路由里用上游模型名，模型桥映射回 Coda 的 `custom:<供应商>:<模型>` 选择。
- **中栏分组**：模型弹层按路由键前缀分组：`coda` / `coda-responses` 归「Coda 账号模型」，`coda-custom-*` 归「Coda 自定义模型」，其余归「DeepSeek Harness 自带」（显示 `dsh` 给出的路由名）。

### 5.4 授权

- **令牌**：每个 `dsh` 进程签一枚 256 位随机令牌，常量时间比较；只经子进程环境交付，不进命令行、不落盘、不进日志。进程退出、重启或 Harness 停服即吊销。
- **工程绑定**：令牌绑定该进程的工程目录，按与同目录 Coda 会话相同的规则得出 `ModelInputs`：有 `.coda.json` 的工程按清单绑定，没有清单的目录按「不在工程内」处理；设备访问级别固定为 `LocalOwner`。云端工程的站点 / 账号不一致、未登录或权益变化时，`BoundModel` 每次调用前后的复核会拒绝请求。
- **请求校验**（与本机 CC 相同）：`Host` 必须是 `127.0.0.1:<端口>`；带 `Origin` 的请求一律拒绝，不提供 CORS；请求体上限同 `modelProxy`；每个令牌最多 4 个并发请求，超出返回 `429`。
- **日志**：只记状态码、路由、模型、耗时与用量，不记请求体与令牌。

### 5.5 转发：同协议直通

- **`BoundModel` 缓存**：每个（令牌，路由，模型）首次请求时打开一个 `BoundModel` 并缓存，之后每次请求先复核（`revalidate`）。账号快照变化（退出、换号）时复核失败，返回认证错误。
- **原样转发**：新增 `BoundModel` 的原样转发方法（本机 CC 的 `LC-D6` 原样转发分支要的就是它）：复核授权 → 把请求体的 `model` 改成上游模型 ID → 经进程内的 `onlineRouter` / `customRouter` 转发 → 响应流原样回传。不另开凭据通道，沿用 `modelProxy` 的出站规则（禁止重定向、阻断私网 SSRF、上游错误脱敏）。
- **请求头**：只放行 `content-type`、`accept`、`anthropic-version` 与白名单内的 `anthropic-beta`；丢弃 `authorization`、`x-api-key` 与 `dsh` 的归属头。上游看到的是 Coda 产品 User-Agent，在线模型只用 `aud="codaGateway"` 的令牌。
- **协议探测**：账号模型用 Chat 还是 Responses，按 Coda 现有的协议偏好与探测结果在生成覆盖层时决定。上游明确报协议不支持时记入探测结果，目录指纹随之变化，空闲时重启生效（§5.7）。

### 5.6 思考强度与上限

- **强度**：Coda 模型声明的 `reasoningLevels`（`off`～`xhigh`）与 `dsh` 的强度档位同名，覆盖层按模型声明 `reasoningEfforts`。每档发出的线格式（`reasoning_effort`、`reasoning.effort`、Anthropic `thinking` 等）以 Coda 内核传输层对同一模型的实际发送为准，DS2 用模型桥抓到的请求体逐模型对照；对不上的模型先不提供强度选择。
- **兼容开关**：账号路由的 `compat`（是否接受 `developer` 角色、`stream_options`、`max_tokens` 字段名等）以旧 DSH 桥验证过的取值为起点，DS0 与 DS2 复核。
- **上限**：覆盖层写入模型的上下文窗口与输出上限，`dsh` 据此压缩上下文；模型桥再按模型上限截断输出参数。

### 5.7 目录变化与重载

- **指纹**：账号身份与租户、账号模型表（含协议与上限）、自定义供应商修订号共同算出目录指纹。
- **重载**：指纹变化时，对应进程标为过期。该进程没有进行中的回合时：关闭会话、退出、吊销令牌；下次使用时用新覆盖层重启，中栏正在看的会话自动 `session/resume`。有进行中回合时等它结束再做。模型弹层显示「模型列表已更新」。
- **原因**：`acp` profile 关掉了配置热重载，`dsh` 只在启动时读覆盖层；会话持久化在 `dsh` 里，重启的代价只是一次恢复。

### 5.8 用量与计费

- **用量**：模型桥从响应流里取用量（Chat 的 `usage` 末块、Responses 的 `response.completed`、Anthropic 的 `message_start` / `message_delta`），经 `BoundModel` 记入 Coda 用量统计，来源标为「Harness · DeepSeek Harness」。
- **计费**：账号模型的扣费由在线网关完成，与 Coda 其他会话相同；自定义供应商由用户自己的供应商计费。`dsh` 自带模型的用量与计费归 `dsh` 及其供应商，Coda 不统计。

### 5.9 错误映射

| 来源 | 返回给 `dsh` |
| --- | --- |
| 令牌未知或已吊销、未登录或已退出 Coda 账号 | `401`，提示在 Coda 里登录 |
| 余额不足 | `402`，提示到 Coda 账号充值 |
| 模型未开放、权益变化、路由或模型不在授权表 | `403` |
| 过频、并发超限 | `429` |
| 上游不可达或响应无效 | `503` / `502` |

- **错误体**：OpenAI 路由用 OpenAI 错误格式，Anthropic 路由用 Anthropic 错误格式，让 `dsh` 归入它自己的失败代码（认证、限流、额度等）；文字用中文。
- **重试**：`dsh` 的重试由它自己的重试插件按路由策略执行。DS0 核对 `401`、`402`、`403` 不会被重试；会的话在覆盖层里收窄该路由的可重试代码。
- **流式中途失败**：按各协议的流内错误事件结束流。

### 5.10 与本机 CC 模型桥的关系

| 部分 | 归属 |
| --- | --- |
| 回环监听、令牌表、`Host` / `Origin` 校验、并发与体积上限、日志口径、`BoundModel` 原样转发方法、用量解析、错误映射框架 | **公共核心**，由两个立项中先开工的一方实现，另一方直接复用 |
| 路由表授权、`/dsh/<路由>/` 下 Chat / Responses / Messages 三种协议的直通入口、覆盖层模型表生成、目录指纹与重载 | `dsh` 入口（本立项） |
| 单模型绑定与改绑、`/v1/messages` 入口、Anthropic → 其他协议的转换分支、`count_tokens` | CC 入口（`plan/localClaudeCode`） |

两种令牌在同一张表里，各自只能访问自己入口的路径：`dsh` 令牌只认 `/dsh/<路由>/...`，CC 令牌只认 `/v1/messages*`。宿主接口合为一个：开子进程前申请令牌（`dsh` 附路由表，CC 附单模型绑定），子进程结束时吊销。

## 6. 中栏与前端（DS3）

### 6.1 顶栏与草稿态

- **内核切换条**：本机探测到 `dsh` 时加 DeepSeek Harness 图标段，顺序为 `[ Coda | Antigravity | Claude Code | DeepSeek ]`；没探测到时不显示，也不拉起进程。悬停提示写「DeepSeek Harness（本机）」。图标按 DeepSeek 的品牌使用规范取用，只作识别。
- **草稿态**：与 `agy` 相同：点击即时切换内核，输入框草稿按「工程 + 会话」保留；已有历史的会话点另一个内核直接开新对话。
- **引导卡**：
  - 未安装：说明安装方式（`npm i -g @deepseek-ai/dsh`，需 Node.js ≥ 24.9），提供「指定路径」与「重新检测」。
  - 版本过低：提示升级；未验证的新版本只在草稿态标注，不拦。
  - 没有可用模型：没登录 Coda、没有 Coda 自定义供应商、`dsh` 自己也没配好供应商时，分别给出「登录 Coda 账号」「去设置添加供应商」「在终端运行 `dsh web` 配置 DeepSeek」三个入口。
- **首次使用**：草稿态写明「DeepSeek Harness 在本机运行，可以读写本机文件；工具权限按授权卡执行」。

### 6.2 会话视图与输入浮岛

- **复用 `acpConversation.vue`**：消息、思考、工具行、Diff 与终端块、进度行、上下文进度环、`messageMarkdown` 渲染与右栏 Git 联动都与 `agy` 相同；按 §4.4 隐藏 `dsh` 没有的部件。
- **模型弹层**：三组：「Coda 账号模型」「Coda 自定义模型」「DeepSeek Harness 自带」。图标按真实模型 ID 由 `modelIcon` 渲染。Coda 模型不可用（未登录、余额不足）时该组置灰并写原因。所选模型与强度按工程目录记住（`coda.harness.dsh.model:<目录>`）。
- **排队**：回合进行中发送进入排队（显示在输入浮岛上方，可撤回），回合结束后自动发出。
- **盾牌菜单**：只有「逐次确认 / 完全访问」两项（§4.6），开启完全访问后盾牌换警示色。
- **「+」菜单**：添加图片（模型支持时）、工具包开关（远程、协作空间、受控浏览器）、自定义 `dsh` 路径。没有分叉与退出登录。

### 6.3 左栏与右栏

- **左栏**：本工程的 `acp:dsh` 会话与其他内核会话合列，带 DeepSeek 徽章，按更新时间排序（`A-D5` 规则）。
- **右栏**：回合结束后刷新 Git 状态与 Diff（同 `agy`）；工作区是有待审改动的远端镜像时，顶栏「待审 N」胶囊同样适用于 `acp:dsh`（`A-D9`）。

## 7. 接口与登记清单

- **契约（`@coda/contracts`）**：
  - `HarnessKernelId` 增加 `"acp:dsh"`；新增 `AcpVendor = "agy" | "dsh"`。
  - 不带会话 id 的请求（`status`、`settings`、`sessions/list`、`sessions/create`、`sessions/open`）加可选 `vendor`，缺省 `"agy"` 以兼容现有前端；状态与事件帧带 `vendor`。
  - `AcpStatusResponse` 加供应商能力（是否支持回放、Steering、模式、计划、提问、分叉、额度）与版本校验结果。
  - `AcpSettingsUpdateRequest` 加 `dsh` 分节。
- **路由**：不新增路由族，`/api/harness/acp/*` 守卫不变；`usage`、`auth`、`logout`、`fork`、`elicit` 对 `dsh` 返回 `404 ACP_UNSUPPORTED`。模型桥不是 WebView 入口，不挂任何其他路由。
- **宿主契约**：`HarnessHost` 的 `acp` 桥接本就是通用的，`modelIcon` 已存在，本立项不升 `harnessHostVersion`。
- **不登记的东西**：不新增工具，不进对外 `/mcp`，不改 `reviewToolCall()`。
- **依赖**：不新增 crate。
- **同一改动内须同步的文档**：
  - `AGENTS.md`：
    - 「产品系列 → 组成」：Coda Harness 的「不再兼容 DeepSeek Harness」改为「经 ACP 内核接入本机 DeepSeek Harness，旧 DSH 兼容层不恢复」。
    - 「codacli 内核」处的「唯一的外部内核例外」：登记 `dsh acp` 与 Coda 模型经模型桥供 `dsh` 使用的边界。
    - 「Harness 外部 ACP 内核接入」：改为多供应商表述，`agy` 的合规红线与「不接入模型代理」保持不变，另列 `dsh` 的约束（§8）。
    - 「在线网关与离线供应商隔离」：说明模型桥只服务 Coda 启动的本机内核子进程。
  - `docs/productFamily.md`：第 1 节表格、4.4 节、D11 补记、第 7 节路线与立项摘要。
  - `docs/moduleBoundaries.md`「独立 Harness 模块」：区分已退役的旧兼容层与本立项。
  - `docs/harnessAcpDesign.md`：供应商接口与 `dsh` 适配的指向。
  - `docs/developerWhitepaper.md`：回环入口说明里写明模型桥不是 WebView 入口（与本机 CC 立项合并写一次）。
  - `crates/codaHarness/readme.md`、`crates/codaRuntime/readme.md`、`packages/harness/readme.md`、`packages/contracts/frontendApi.json`（字段变化）。
  - `docs/docMap.md`、`docs/readme.md`。

## 8. 安全、合规与隐私

| 编号 | 约束 | 落实 |
| --- | --- | --- |
| `DS-C1` | 只调用用户自行安装的未修改 `dsh`，只用公开入口 | 不打包、不下载、不改 `dsh` 与 Node；参数只有 `--version`、`--profile acp`、`--patch <文件>`；不装插件、不用 `--from-default-profile` |
| `DS-C2` | 如实申报 | `clientInfo` 为 `Coda Harness`；`DSH_USER_AGENT_SUFFIX` 标注由 Coda Harness 启动 |
| `DS-C3` | `dsh` 凭据零接触，不改用户配置 | 不读 `.credentials.yaml`、DeepSeek 账号令牌与 `.env`；不写 `DSH_HOME` 下的 profile、设置与凭据；只读 `sessions/` 下的会话日志用于展示 |
| `DS-C4` | Coda 凭据不出 Rust | 上游凭据只在 `modelProxy`；模型桥令牌每进程随机、只在内存与子进程环境、退出即吊销；只放行授权表内的路由与模型 |
| `DS-C5` | 严格本机单人 | `/api/harness/acp/*` 守卫不变；模型桥只监听回环、校验 `Host` / `Origin`；不经接力与配对设备，不给后台任务；`dsh` 自带模型不反向供 Coda 其他功能使用 |
| `DS-C6` | 权限透明 | 默认逐次授权卡；完全访问须主人亲手开启并确认，污点会话与工具包执行器要求的授权不被代答 |

**剩余风险（如实写明）**：模型桥令牌在 `dsh` 进程环境里，`dsh` 的命令工具启动的子进程很可能继承它，因此 Agent 运行的命令也能直接调用模型桥。影响限于同一工程绑定、授权表内的模型与并发上限，等同于 Agent 自己多发请求；令牌随进程吊销，拿不到 Coda 的上游凭据。DS0 核对 `dsh` 是否为命令工具清洗环境变量，并在草稿态说明里写清。本机 CC 的令牌有同样的性质。

## 9. 待拍板

| 编号 | 问题 | 建议 |
| --- | --- | --- |
| Q1 | 「用户登录的模型」是否指 **Coda 账号模型**（在线网关），与 Coda 自定义供应商一起经模型桥给 `dsh`；`dsh` 自带的模型（用户在 `dsh` 里登录的 DeepSeek 账号、API Key、自建供应商）是否也同时列出 | 按 Coda 账号模型理解；`dsh` 自带模型也列出，由 `dsh` 直连，Coda 不经手 |
| Q2 | 用用户自己的 `DSH_HOME`（会话、技能、设置与平时用 `dsh` 时共用），还是 Coda 另建一个受管目录 | 用用户自己的；受管目录要复制配置、与用户平时的会话分家，正是旧兼容层的做法 |
| Q3 | 左栏是否列出同工程目录下、用户在 Coda 之外用 `dsh` 建的会话 | 列出并可续接；续接后可以改选 Coda 模型 |
| Q4 | 「完全访问」是否由 Coda 代答允许（污点会话仍逐次询问） | 做；比让 `dsh` 自己跳过审批更可控 |
| Q5 | 是否对 Coda 启动的 `dsh` 关掉遥测（环境变量名 DS0 核对） | 不关，沿用用户自己的 `dsh` 设置；Coda 不替用户改 `dsh` 的行为 |
| Q6 | macOS、Linux、Windows 是否同期 | 同期；ACP 走 stdio，Windows 只多 npm 垫片解析一处 |
| Q7 | 版本策略：只放行实测过的版本，还是新版本照常可用只做标注 | 照常可用、草稿态标「未验证版本」；`dsh` 仍是 0.x 预发布，卡死版本会让用户一升级就用不了 |

## 10. 分期与验证

| 阶段 | 内容 | 验收 |
| --- | --- | --- |
| **DS0 实测与契约** | 用一次性 `DSH_HOME`（不碰用户的配置与登录）和只回固定内容的本机桩端点，让 `dsh` 0.2.2 走一遍 ACP 与自定义路由，记录 §10 下列各项；三端各测一遍 | 本文标「DS0 核对」的项都有结论并写回本文；全程不调用真实模型、不消耗额度；临时脚本放仓库外 |
| **DS1 多供应商与 `dsh` 后端** | 供应商接口与连接池改造、`dsh` 探测与启动、会话列表 / 新建 / 恢复 / 关闭 / 提示词 / 取消 / 权限 / 配置、工具包注入、会话日志只读投影；此阶段 `dsh` 只用它自带的供应商，没有入口 | `agy` 回归（新建、载入回放、权限、工具包注入、停服零残留）不变；`dsh` 经 HTTP 路由用一次性 `DSH_HOME` 里指向桩端点的自建供应商完成多轮带工具调用的对话；`cargo clippy --locked`（含 Windows 目标）通过 |
| **DS2 模型桥 `dsh` 入口** | 公共核心（若本机 CC 尚未实现）、路由表授权、覆盖层生成、三协议同协议直通、强度与上限、目录指纹与重载、用量、错误映射 | 真实 `dsh` 分别接本机模拟的 OpenAI 兼容与 Anthropic 兼容供应商（作为 Coda 自定义模型）完成多轮工具调用；强度线格式与 `codacli` 逐模型对照；账号模型经维护者授权后用真实账号小额验证；令牌错误、`Host` 不符、带 `Origin`、路由或模型不在表内、并发超限都被拒绝 |
| **DS3 中栏与前端** | 顶栏段、引导卡、能力裁剪、模型分组、排队、盾牌菜单、左栏合流与历史展示、契约字段 | `vue-tsc`、`@coda/harness` 与桌面前端构建通过；界面实机走查 |
| **DS4 三端验收与收口** | macOS、Windows、Linux 实机端到端；§7 文档全部同步；`docs/docMap.md` 状态更新 | 维护者实机验收 |

**DS0 要记录的项**：

- `dsh --profile acp` 的 `initialize` 能力、`session/new` 返回的配置项（模型选项的值怎样编码路由与模型）、`session/list` 摘要字段。
- 覆盖层插入第二个 `dsh-llm-pi-ai` 实例能否与用户已有的 `llm-pi-ai` 行并存；Coda 路由是否出现在 ACP 模型选项里。
- 三种协议下 `baseURL` 与实际请求路径的拼接、请求头、是否带 `stream_options`、强度参数的线格式。
- `apiKeyEnv` 的解析优先级（已保存凭据、继承环境、项目 `.env`）。
- `401`、`402`、`403`、`429`、`5xx` 各自是否被 `dsh` 重试，以及在 ACP 里怎样呈现给客户端。
- 工具调用在 ACP 里的 `kind`、`content`（有无 `diff` 与命令输出块）、权限请求的选项。
- 会话日志位置、持久化类型指纹、取历史所需的事件类型。
- 命令工具的子进程是否继承 `CODA_MODEL_BRIDGE_KEY`。
- `DSH_USER_AGENT_SUFFIX` 与遥测相关环境变量的实际用法。
- Windows：npm 垫片结构与直接以 `node.exe` 启动；Node 版本不满足时的报错。

**合入顺序**：DS1、DS2 只有后端、没有入口，可先后合入 `dev`；DS3 合入时开放入口；DS4 收口。每段合入前同步最新 `dev`。DS2 开工时先看本机 CC 立项的进度：它的 LC2 已合入就直接复用公共核心，否则由本立项实现并在其设计文档里登记。

## 11. 风险

- **`dsh` 仍是 0.x 预发布**：ACP 子集、配置字段与日志格式都可能变。草稿态显示版本，协议与日志解析对未知字段宽容，日志指纹不认识时退回只显示标题（§4.5）。
- **ACP 子集偏薄**：没有回放、计划、提问与 Steering，体验比 `agy` 少一截。本立项以日志投影与排队补上最影响使用的两项；若仍不够，以后可评估 `dsh` 的 SDK profile，那需要另立项（私有协议，正是旧兼容层出问题的地方）。
- **覆盖层失效**：若 `dsh` 改了 `dsh-llm-pi-ai` 的配置结构，Coda 路由会注册失败。此时 `dsh` 自带模型照常可用，中栏在模型弹层写明「Coda 模型暂不可用（DeepSeek Harness 版本不兼容）」。
- **账号模型协议变化**：模型从 Chat 改为 Responses（或反之）后，旧会话记录的路由不再有这个模型，恢复时要在模型弹层重选一次。
- **重载打断**：目录变化只在空闲时重启 `dsh`；正在等授权卡的会话不算空闲，不会被重启打断。
