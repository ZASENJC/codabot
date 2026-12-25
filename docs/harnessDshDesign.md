# Coda Harness 本机 DeepSeek Harness 内核接入设计（DS0–DS4）

> 本文所述本机守卫约束原始内核、终端与配置路由。经电脑逐台批准的交互会话使用[可信接力专用接口](./iosNativeDesign.md)，不直接访问上述路由。

> 状态：DS1–DS3 已合入 `dev`（含逐字实时预览与 Coda 模型默认思考强度，§12.6），入口默认开放；只在 Linux 上验证过，macOS / Windows 实测与三端实机验收（DS4）待做。实现与下文的差异和补充见 §12。本文只写三项增量：
>
> - 把 Harness 现有的 ACP 内核接入从单一 `agy` 扩成多供应商。
> - 接入本机 DeepSeek Harness（`dsh --profile acp`）。
> - 经 Coda 模型路由插件与模型桥，让 `dsh` 使用 Coda 账号模型与自定义模型。
>
> 其他部分以下列文档为准：
>
> - ACP 传输、事件流、会话面板与授权卡：[`harnessAcpDesign.md`](./harnessAcpDesign.md)。
> - 模型路由与凭据边界：[`developerWhitepaper.md`](./developerWhitepaper.md) 与 [`crates/codaCore/readme.md`](../crates/codaCore/readme.md)。
> - 视觉：[`designSystem.md`](./designSystem.md)。
>
> 文中 `dsh` 的行为依据 `@deepseek-ai/dsh` `0.2.2-rc.5`（2026-11-18 发布）的随包文档与源码；标「DS0 实测」的项是 Linux 上 rc.5 / rc.4 的实测结论（§10.1），macOS 与 Windows 待实测。`0.3.0-rc.4` 的差异与复测见 §10.2。用户已定事项见 §1.4。

## 1. 目标与决策

### 1.1 背景

- **旧 DSH 兼容层为什么移除**：M2（`productFamily.md` D11，2026-12-02）删掉的是旧做法：
  - 启动 `dsh` 的 Web profile，走它私有的 HTTP RPC 与 `remote.mux` WebSocket。
  - 复制一份受管 `DSH_HOME`，并用补丁关掉 `dsh` 自己的账号、设置与模型页插件。
  - 界面挂在 `/api/modules/*` 与 `ModuleRuntime` 上。

  私有协议随版本变，又要改造对方配置，维护成本高。
- **现在条件变了**：`dsh` 当前版本（`0.2.2-rc.5`）有三点不同：
  - 官方提供 ACP profile（`dsh --profile acp`，标准 ACP v1 over stdio，见其 `@deepseek-ai/dsh-acp` 文档）。
  - 开发文档公开了插件扩展方式：适配器注册、服务注入，以及用 `--patch` 按绝对路径插入本地插件。
  - 以 MIT 许可开源。
- **Harness 已有 ACP 内核**：`agy` 接入时就按「通用 ACP v1 客户端核心 + 供应商适配」两层设计（`A-D2`）。`dsh` 是第二个供应商，不恢复旧兼容层的任何部分。
- **模型桥可共用**：本机 CC 立项（只在未合入 `dev` 的 `plan/localClaudeCode` 分支上，设计文档也只在该分支）规划了 Rust 宿主内的「模型桥」。本立项先落地了模型桥的公共核心，CC 立项落地时复用（§5.10）。

### 1.2 目标

- **会话面板第四个内核**：顶栏内核切换加 DeepSeek Harness 段，内核标识 `acp:dsh`。以下部分与 `agy`（`acp:agy`）和 Claude Code（`tui:claudeCode`）用同一套设计与组件：
  - 草稿、会话视图与输入浮岛。
  - 授权卡。
  - 左栏合流与右栏联动。
- **用本机安装的 `dsh`**：用户自己装的、未修改的 `dsh`，版本须在 Coda 的支持表内（`DS-U10`）。会话、技能与设置沿用用户自己的 `DSH_HOME`（缺省 `~/.dsh`）。
- **三类模型都能直接对话**：
  - **Coda 账号模型**：登录 Coda 账号后在线模型网关提供的模型。
  - **Coda 自定义模型**：用户在 Coda 设置里添加的离线自定义供应商（OpenAI 或 Anthropic 协议）。
  - **`dsh` 自带的模型**：用户在 `dsh` 里登录的 DeepSeek 账号、配置的 API Key 或自建供应商。由 `dsh` 直连，Coda 不经手。
- **模型列表随时刷新**：Coda 账号登录、退出、换租户，站点模型变动，或增删自定义供应商之后，`dsh` 里的模型列表即时更新，不用重启 `dsh`，也不打断进行中的回合（§5.4）。
- **凭据不出 Rust**：
  - 前两类模型由模型路由插件交给模型桥，再由 Rust 选择协议、发往上游；Coda 的上游凭据只在 `modelProxy` 内。
  - 插件只拿到一枚令牌：只对回环模型桥有效，进程结束即吊销。
- **仅限 Harness**：只在桌面端 Coda Harness 会话面板内可用。

### 1.3 不做的事

- **不恢复旧 DSH 兼容层**：
  - 不用 Web profile、私有 RPC 与 `remote.mux`。
  - 不复制、不改写 `DSH_HOME` 下的 profile、设置与凭据。
  - 不禁用 `dsh` 的任何插件。
  - 不恢复 `/api/modules/*`、`ModuleRuntime` 与 `packages/dshHarness`。
- **不分发、不改 `dsh`**：
  - 不打包、不修改 `dsh`。主人确认后可由 Coda 代为安装或更新，见[本机内核管理](./harnessKernelManagerDesign.md)。
  - 不自行往用户的 `dsh` 里安装插件；主人可在本机内核管理里逐个确认，经 `dsh plugin --profile acp` 导入、更新或移除。模型路由插件仍只在 Coda 启动的进程里经 `--patch` 加载，不写入 `DSH_HOME`（§5.2）。
  - 未安装或版本不在支持表内时不启动，引导卡提供安装入口。
- **不碰 `dsh` 的凭据**：不读取 `$DSH_HOME/.credentials.yaml`、DeepSeek 账号令牌与项目 / 用户 `.env`；不代办 DeepSeek 登录。
- **不把 `dsh` 用作模型代理**：`dsh` 自带的模型（含 DeepSeek 账号）只在 `dsh` 会话里由 `dsh` 自己使用。它们不提供给以下功能：
  - `codacli` 与 Coda Bot。
  - 例行任务与 IM 连接器。
  - Science 与对外 `/mcp`。
- **模型桥不对外**：不进对外 `/mcp`，原始接口不经接力与配对设备，不给后台任务。
- **不做远程 `dsh`**：远程主机上的 `dsh`（`tui:dsh`）不在本立项。
- **不用 `dsh` 的其他入口**：不用 `headless`、`sdk`、`web` profile 与 `dsh plugin` 子命令。ACP 不提供的计划、提问表单与会话分叉，本立项不另行补出（§4.4）。

### 1.4 用户已定

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `DS-U1` | 范围 | 只在 Coda Harness 中做兼容，其他产品与模块不涉及 |
| `DS-U2` | 前端 | 与 `agy`（ACP）和 Claude Code 内核一致的设计与实现方式 |
| `DS-U3` | 模型（Q1） | 「用户登录的模型」指 Coda 账号模型，与 Coda 自定义模型一起经模型桥给 `dsh`。`dsh` 自带的模型（DeepSeek 账号、API Key、自建供应商）同时列出，由 `dsh` 直连，Coda 不经手 |
| `DS-U4` | 落地方式 | 先出立项文档，确认后再实现 |
| `DS-U5` | `DSH_HOME`（Q2） | 用用户自己的 `DSH_HOME`，会话、技能与设置和平时用 `dsh` 时共用；不建受管目录 |
| `DS-U6` | 历史会话（Q3） | 左栏列出同工程目录下用户在 Coda 之外用 `dsh` 建的会话，可续接。与 `agy`、CC 相同，只列含有历史对话内容的会话 |
| `DS-U7` | 完全访问（Q4） | 改用 `dsh` 自己的审批策略：切到 `dsh` 的完全访问预设，`dsh` 不再询问；不由 Coda 代答。只在 Coda 启动的进程与会话里生效，不写用户配置 |
| `DS-U8` | 遥测（Q5） | 对 Coda 启动的 `dsh` 进程关掉遥测 |
| `DS-U9` | 平台（Q6） | macOS、Linux、Windows 同期 |
| `DS-U10` | 版本（Q7） | 只放行实测通过的版本，其他版本拦下。首批支持 npm `latest` 标签最近的两个版本，更早的不支持；之后的新版本复测通过后加入，已支持的版本一直保留兼容。alpha 等预览通道不测、不支持。落地第一步先把实测基线更新到当时最新的 `dsh` 版本，再做 DS0 |
| `DS-U11` | 模型接入（Q8） | 用 `dsh` 插件接入 Coda 模型，插件名为「Coda 模型路由」：注册路由、接收目录推送、读写权限预设；协议在 Rust 处理（§5） |

### 1.5 方案要点

| 编号 | 议题 | 提议 | 章节 |
| --- | --- | --- | --- |
| `DS-D1` | 接入协议 | 用 `dsh` 官方 ACP profile（`dsh --profile acp`），复用 `crates/codaHarness/src/acp/` 的 ACP 客户端核心，新增 `dsh` 供应商适配；不用 `dsh` 私有的 SDK JSON-RPC | §4 |
| `DS-D2` | 多供应商化 | ACP 核心抽出供应商接口（探测、启动、能力、认证、额度），`agy` 与 `dsh` 各一个实现。连接池按「供应商 + 规范化工程目录」隔离。路由仍是 `/api/harness/acp/*`，请求与事件带 `vendor` | §4.1 |
| `DS-D3` | 启动 | 只用公开启动参数 `--profile acp` 与 `--patch <文件>`，工程目录作 `cwd`，沿用用户自己的 `DSH_HOME`。只多设一个环境变量 `DSH_TELEMETRY_DISABLED=1` | §4.3 |
| `DS-D4` | 模型接入 | **Coda 模型路由插件**：单文件 ES 模块，随 Coda 内嵌。每次启动时，覆盖层按绝对路径插入这一行。插件注册 `coda` 与 `coda-custom` 两条模型路由，不改用户已有的任何配置行 | §5.1、§5.2 |
| `DS-D5` | 协议在 Rust | 插件只做传输：把 `dsh` 与供应商无关的请求交给模型桥，Rust 经 `codacli` 同一条模型传输发往上游。协议选择、思考强度线格式、上限与用量都与 Coda 自己的对话一致 | §5.6 |
| `DS-D6` | 授权粒度 | 每个 `dsh` 进程一枚 256 位随机令牌，令牌绑定该进程的工程目录。插件用覆盖层里的一次性引导令牌换取它；它不进环境变量，命令工具起的子进程拿不到。进程退出即吊销 | §5.5 |
| `DS-D7` | 模型选择 | 模型与思考强度走 ACP 标准 `session/set_config_option`（`model`、`reasoning_effort`）。选项由 `dsh` 从实时模型目录给出，Coda 模型与 `dsh` 自带模型同列；中栏按来源分组 | §5.3、§6.2 |
| `DS-D8` | 目录刷新 | Coda 模型目录一变就推给插件，插件原子替换路由。`dsh` 随即向该进程的全部会话推送 `config_option_update`。不重启 `dsh`，不打断回合 | §5.4 |
| `DS-D9` | 历史展示 | ACP 的 `session/resume` 不回放历史。打开旧会话时，Coda 只读 `dsh` 自己的会话日志生成展示，不另存内容 | §4.5 |
| `DS-D10` | 工具 | `dsh` 用自己的原生工具。Coda 只经 ACP `mcpServers` 注入远程、协作空间与受控浏览器工具包，规则同 `A-D11`、`A-D13`、`A-D14` | §4.7 |
| `DS-D11` | 权限 | 用 `dsh` 自己的权限预设：插件上报预设表与会话当前预设，按 Coda 指令按会话切换。后端把预设合成为会话模式类配置项，盾牌菜单与 `agy` 共用。完全访问即 `dsh` 的 `danger-full-access` 预设，须主人确认 | §4.6、§5.7 |
| `DS-D12` | 与本机 CC 共用模型桥 | 同一个回环监听与令牌表。公共核心已由本立项实现（`crates/codaRuntime/src/modelBridge/`），本机 CC 立项落地时复用并只加自己的入口 | §5.10 |
| `DS-D13` | 开放方式 | 不设预览开关，入口随 DS3 开放 | §10 |

## 2. 现状与可复用件

| 能力 | 现有实现 | 本立项怎么用 |
| --- | --- | --- |
| ACP 客户端核心 | `crates/codaHarness/src/acp/`：<br>`protocol.rs`：ACP v1 JSON-RPC。<br>`process.rs`：`supervisor::processGroup` 托管。<br>`hub.rs`：按工程目录的 `ConnPool`、会话表、权限回执、单条事件流。<br>`mapper.rs`：`session/update` 映射。 | 原样复用，抽出供应商接口；`agy.rs` 变成供应商实现之一 |
| 工具包注入 | `acp/inject.rs` 的 `McpInjector` / `CombinedInjector`（`coda-remote`、`coda-workspace`、`coda-browser`） | 原样复用；`dsh` 支持 stdio MCP，`session/resume` 会重连 MCP |
| 宿主路由 | `crates/codaRuntime/src/routes/harnessAcp/`，`/api/harness/acp/*`，`strictLocal` + `relayLocalOnly` + `pairedLocalOnly` | 不新增路由族，以查询参数 `vendor` 区分供应商；权限预设走现有 `sessions/:id/config`；`models/refresh` 分别转给 `dsh` 与本机 `codex`（见 §7） |
| 前端 ACP 视图 | `packages/harness/src/acp/`（`acpConversation.vue`、`acpSession.ts`、`acpApi.ts`、授权卡、计划停靠卡、提问卡），公共行组件 `src/rows/` | 复用；按供应商能力隐藏 `dsh` 没有的部件（§4.4） |
| 顶栏切换与左栏合流 | `harnessPage.vue` 的内核切换条、`leftRail/harnessLeftRail.vue` | 加 DeepSeek 段与 `acp:dsh` 会话徽章 |
| 模型权威 | `codaRuntime::model`：`ModelAuthority::open` → `BoundModel`（调用前后复核授权、记用量、`rebind`） | 每个（令牌，路由，模型）打开一个 `BoundModel`，每次生成前复核 |
| 模型传输 | `codaKernel::transport` 的 `DesktopModelTransport`：`codacli` 内核所用。供应商无关的 `ModelRequest` / `ModelDelta` / `ModelReply`，按目录项的协议经 `modelProxy` 发往在线网关或自定义供应商 | 模型桥的 `generate` 入口直接复用，协议与思考强度线格式不另写（§5.6） |
| 模型代理 | `coda_core::modelProxy` 的 `onlineRouter`（`/m/online/v1/*`）与 `customRouter`（`/m/custom/<id>/<family>/*`），凭据只在 Rust | 经上面的模型传输间接使用，不另开凭据通道 |
| 模型目录 | 宿主 `GET /api/ai/models`（`ResolvedAiModel`：`modelId`、`customProviderId`、`protocol`、`reasoningLevels`、上下文与输出上限等）；在线模型表有 30 秒缓存、遇 `401` 重试一次、失败时沿用旧表 | 生成推给插件的目录：只取支持流式与工具调用的文本模型 |
| 历史会话登记 | `<data>/harness/acpSessions.json`、`acpHiddenSessions.json` | `dsh` 另用 `dshSessions.json`、`dshHiddenSessions.json`（§12.1） |

## 3. 总体结构

```mermaid
flowchart LR
  subgraph Web["前端（packages/harness）"]
    Switch["顶栏切换\nCoda | Antigravity | Claude Code | DeepSeek"]
    View["ACP 会话视图\n（按供应商能力裁剪）"]
  end
  subgraph Rust["Rust 宿主"]
    Hub["AcpHub\n供应商 + 工程目录 → 连接池"]
    Dsh["dsh 适配\n探测 · 版本表 · 覆盖层 · 历史读取"]
    Bridge["模型桥（codaRuntime）\n127.0.0.1:随机端口\n每进程令牌 · 目录推送 · generate"]
    Auth["BoundModel + DesktopModelTransport\nmodelProxy（凭据不出 Rust）"]
  end
  subgraph DSH["本机 dsh --profile acp（用户自己的 DSH_HOME）"]
    Acp["ACP 层"]
    Plugin["Coda 模型路由插件\n（仅本次启动加载）"]
    Own["dsh 自带适配器"]
  end
  Up["在线模型网关 / Coda 自定义供应商"]
  DS["DeepSeek 等（dsh 自带供应商）"]
  Switch --> View <-->|"/api/harness/acp/*\n事件流"| Hub
  Hub --> Dsh -->|"stdio ACP v1"| Acp
  Hub -. "启动前签发引导令牌\n退出即吊销" .-> Bridge
  Plugin <-->|"控制通道：目录、预设\ngenerate：请求与流式分片"| Bridge --> Auth --> Up
  Own -->|"dsh 自己的凭据\nCoda 不经手"| DS
```

- **`crates/codaHarness`**：`AcpHub` 按供应商实例化（§12.1），`acp/` 新增以下文件：
  - `vendor.rs`：供应商接口。
  - `dsh.rs`：探测、版本表、启动、覆盖层生成。
  - `dshHost.rs`：模型桥的宿主接口 `DshModelHost`（写法同联调的 `LinkHost`）：启动 `dsh` 前登记并取得引导令牌，进程结束时吊销；转发权限预设指令与目录重算也经这个接口。codaHarness 仍不依赖 `coda-runtime`。
  - `dshRouter.rs`：每个 `dsh` 进程的插件状态、路由注册结果与权限预设（纯数据转换）。
  - `dshLog.rs`：会话日志只读投影。
  - `live.rs`：实时预览对账（§12.6）。
  - `assets/dsh/codaModelRouter.mjs`：模型路由插件源码，以 `include_str!` 内嵌。
- **`crates/codaRuntime`**：模型桥模块（`src/modelBridge/`），实现上述宿主接口，包括：
  - 监听、令牌表、控制通道。
  - 目录计算与推送。
  - `generate` 入口：`dsh` 请求 ↔ `ModelRequest` 的映射，以及用量与错误映射。

  `routes/harnessAcp/` 透传 `vendor`。
- **`packages/harness` 与 `packages/contracts`**：内核标识、供应商字段、顶栏段、模型分组、引导卡、能力裁剪与权限预设菜单。

## 4. ACP 多供应商化与 `dsh` 适配（DS1）

### 4.1 供应商接口

- **接口内容**：
  - 探测：路径、版本、是否在支持表内。
  - 启动命令与环境。
  - `initialize` 后的能力声明。
  - 认证处理：`agy` 走官方认证方法，`dsh` 的 `authenticate` 直接成功。
  - 可选额度查询：只有 `agy usage --json`。
  - 设置项。
- **中枢与连接池**：每个供应商一个 `AcpHub`，连接池、会话表、授权回执与事件流互不相通（§12.1）；中枢内连接池仍按规范化工程目录各起一个子进程，`cwd` 绑定工程目录，进程组与停服清理不变（`A-D3`）。
- **设置**：`dsh` 的非机密设置存在 `dshSettings.json`：
  - `path`：缺省空，自动探测。
  - `preset`：记住的非完全访问权限预设，缺省空，即沿用 `dsh` 的默认。
  - `remoteToolkit` / `workspaceToolkit` / `browserToolkit`：缺省开。
  - 完全访问不写进设置（§4.6、§12.1）。
- **重构要求**：`agy` 的行为、合规红线 `C-1`～`C-6` 与现有接口不变，DS1 须做 `agy` 回归（§10）。

### 4.2 探测与版本（Q7）

- **探测**：按 PATH 与常见 npm 全局目录找 `dsh`，也可在设置里指定绝对路径。执行 `dsh --version` 取版本，按应用会话缓存；草稿态可重新探测。
- **Windows**：npm 全局安装得到的是 `dsh.cmd` 垫片。处理方式：
  - 只识别 npm 生成的标准垫片。
  - 解析出 `@deepseek-ai/dsh/lib/bin.js`，以及旁边或 PATH 上的 `node.exe`。
  - 以参数数组直接启动，不经 `cmd.exe` 拼命令行。

  旧兼容层用过同一做法；目前只做过交叉编译检查，待 Windows 实机复核（§10.1）。
- **前提**：`0.3.0-rc.4` 要求 Node.js `^24.22.3 || >=26.13.1`（`0.2.2` 系列为 ≥ 24.9），引导卡按新版写。`dsh` 启动失败时如实显示它的报错与版本要求；使用用户原有的 `dsh` 时 Coda 不检查 Node；由 Coda 新装时自带一份 Node.js。
- **npm 安装脚本**：npm 11 起默认不执行依赖的安装脚本，`npm i -g @deepseek-ai/dsh` 会跳过 `koffi`、`node-pty`、`protobufjs`、`dsh-subprocess-local` 的脚本。Linux 不受影响（`koffi` 只在 Windows 用，`node-pty` 自带预编译）。macOS（`dsh-subprocess-local` 要给 `node-pty` 的 `spawn-helper` 补执行权限）与 Windows（`koffi`）待实测；受影响时，引导卡里的安装命令带上放行这几个脚本的参数。
- **版本号**：`initialize` 的 `agentInfo.version` 写死为 `0.0.1`，版本只能靠 `dsh --version`。
- **支持版本表**：
  - 内容：只列逐个实测通过的确切版本号，以常量编进 Coda，并记入本文。alpha 等预览通道的版本不测、不列。
  - 当前：`0.3.0-rc.4`（npm `latest`，2026-12-17 发布，复测见 §10.2）、`0.2.2-rc.5`、`0.2.2-rc.4`，新在前，安装与更新都以第一个为目标。
  - 首批：`0.2.2-rc.5`、`0.2.2-rc.4`，更早的版本不支持。两版在 Linux 上通过 DS0 全部场景；两版 `src` 只有 web 搜索相关的 5 个子包不同，ACP、LLM 注册、启动、权限预设、会话持久化、压缩等子包完全相同（§10.1）。macOS、Windows 待实测。
  - 拦截：`dsh --version` 不在表内时不启动 `dsh`，草稿态显示引导卡（§6.1）。
  - 加入新版本：`latest` 出了新版本后，须用 DS0 同一套实测清单（含模型路由插件）复测通过，再随 Coda 版本发布。已在表里的旧版本一直保留，不因新版本加入而移出。

### 4.3 启动命令与环境

- **命令**：`dsh --profile acp --patch <覆盖层文件>`。覆盖层每次都带，因为模型路由插件同时管 Coda 模型与权限预设；进程启动后才登录 Coda 也能直接推送目录。不用以下入口：
  - `--from-default-profile`：会重置用户的 profile。
  - `--dump-*` 与 `plugin` 子命令。
- **`DSH_HOME`**：沿用用户环境（未设置时 `dsh` 自己用 `~/.dsh`）。`acp` profile 首次使用时由 `dsh` 自己从模板初始化，Coda 不写入。
- **覆盖层文件**：写在 `<data>/harness/dsh/<uuid>.patch.yml`（`0600`），内容见 §5.2。`initialize` 完成即删除；中枢启动时清扫 10 分钟前的残留覆盖层与旧版本插件文件。
- **模型路由插件文件**：启动前把内嵌的插件写到 `<data>/harness/dsh/codaModelRouter-<内容哈希前 16 位>.mjs`（只读，按内容核对，被改过就重写），同一内容复用同一文件。
- **降级**：登记或写文件失败、管理连接、宿主没有模型桥时，`dsh` 照常启动、不加载插件，原因只进日志。
- **注入的环境变量**（只给这一个子进程）：
  - `DSH_TELEMETRY_DISABLED=1`（Q5）：启动器读取该变量，任意非空值都在本次启动的配置里停用遥测行（`--dump-config` 不反映这一层）。只作用于这个进程，不改用户的 `dsh` 设置。DS0 实测：设置后会话遥测服务缺席；真实网络下从启动、两轮对话（含命令工具）到关闭，`dsh` 进程树没有任何非回环连接与 DNS 查询（rc.5、rc.4 一致）。
- **不注入**：
  - 模型桥令牌不经环境变量交付（§5.5）；工具包令牌放在 `mcpServers` 条目的 `env` 里（§4.7），也不进 `dsh` 进程环境。
  - 不传 `DSH_PERMISSION_MODE`：非法值会让沙箱与文件工具整体加载失败；预设由插件按会话设置（§4.6）。
  - 不传 `DSH_USER_AGENT_SUFFIX`：启动器会无条件把它改写成 `dsh-profile/acp`，Coda 无法自定义归属标记，如实申报只靠 `clientInfo`。
  - 除上述几项外不改用户环境。
  - 不设代理变量：`dsh` 对回环地址始终直连，不经用户配置的 HTTP 代理。
- **`clientInfo`**：`initialize` 如实申报 `{ name: "Coda Harness", version }`，同 `C-2`。

### 4.4 能力差异与界面裁剪

`dsh` 的 ACP 是「只面向自动化」的标准子集。中栏按供应商能力显示部件：

| 能力 | `agy` | `dsh`（DS0 实测） | 中栏处理 |
| --- | --- | --- | --- |
| 消息、思考、工具调用生命周期、上下文用量 | 有，逐字流式 | 有，但 ACP **不逐字流式**：每个助手步骤提交后，思考（`agent_thought_chunk`）与正文（`agent_message_chunk`）整段一次到达；上下文用量是 `dsh` 自己的估算 | 同一套行组件；模型路由插件另把进程内的实时分片转述给 Coda，中栏逐字显示，定稿仍以 ACP 为准（§12.6） |
| 工具调用内容 | 标准块 | `kind` 恒为 `other`，`rawInput` 为原始参数，结果只有文本块；没有 Diff 块与终端块 | 按工具名与参数显示；改文件的 Diff 只在历史日志里有（`tool/result.meta.diffs`，§4.5） |
| 模型与思考强度（`set_config_option`） | 有 | 有（`model`、`reasoning_effort`，模型目录变化时推送 `config_option_update`） | 同一套模型弹层与思考滑块，模型按来源分组（§6.2） |
| 权限请求 | 有 | 有（一次性允许 / 拒绝） | 同一授权卡；没有「总是允许」类选项 |
| 权限模式 | ACP 模式 + 进程参数 | ACP 无；由模型路由插件读写 `dsh` 的权限预设 | 同一盾牌菜单（§4.6） |
| 会话列表 / 恢复 / 关闭 | 有 | 有 | 同 |
| `session/load` 回放历史 | 有 | **无** | Coda 只读 `dsh` 会话日志（§4.5） |
| 回合中追加输入（Steering） | 有 | **无**（每个会话一次一个提示词） | 回合进行中发送进入排队，回合结束后自动发出，同 CC 中栏 |
| 斜线命令、计划、提问表单、分叉、终端 | 有 | **无** | 不显示计划停靠卡、提问卡与分叉；Harness 自己的面板动作照常 |
| 图片输入 | 有 | `promptCapabilities.image` 只看启动时 `acp` 行的默认模型，只算一次 | 见 §5.2「覆盖层」：Coda 有图片模型时，本次启动把 `acp` 行的默认模型指向它 |
| 账号额度 | `agy usage --json` | 无 | 不显示额度胶囊 |

- **`dsh` 自带的工具**：共 23 个（`bash`、`edit`、`read`、`write`、`glob`、`grep`、`web_fetch`、`subagent*`、`workflow`、`job_*`、`todo_write` 等），在 ACP 里都是普通工具调用，按通用工具行显示。`todo_write` 的清单展示在 DS3 按参数实现，与 `agy` 任务清单共用组件。
- **`web_fetch`**：只在模型调用时外连；Coda 目前不禁用它，是否默认禁用仍是待定的产品决策。

### 4.5 历史会话（Q3）

- **列表**：`session/list` 按工程目录过滤，只返回 `{sessionId, cwd}`（新到旧，页大小 100，子会话已排除），空会话、失败的 `session/new` 残留的只有头行的会话也会列出，当前进程里活动的会话不出现。
  - 规则同 `A-D5`：只列含有历史对话内容的主会话，与 `agy`、CC 一致。Coda 读会话日志判定：存在 `user/message`（`source.kind` 为 `user`）或 `turn/start` 才列；标题取最新的 `session/title`。
  - 排除用户在左栏移除的会话。
  - 默认 10 条，可展开更多。`origin: subagent` 的会话由 `dsh` 自己排除。
  - [日志定位](../crates/codaHarness/src/acp/dshLog/locator.rs) 按当前数据根复用命中路径，一次列表至多枚举一次工程根。按输入位置匹配活动会话和历史候选，始终核对文件修改时间与大小。缺失项在下一次查询重新检查。
- **Coda 之外建的会话**：同工程目录下用户自己用 `dsh` 建的会话同样列出，可续接，续接后可以改选 Coda 模型。
- **载入历史**
  1. 对未在当前进程里活动的会话，先只读 `sessions/<按 cwd 编码>/<sessionId>/session.v4.jsonl.zstd`，在内存中生成待用的历史记录。读取期间不获取写租约。
  2. 发出 `session/resume` 重连 MCP。该请求不回放历史。仅在续接成功且会话仍绑定当前连接时采用已读到的记录。日志读取失败仍允许续接。
  3. 投影规则：
     - 用户消息：`user/message` 中 `source.kind == "user"` 的；`runtime-context`、`user-approval` 等合成消息不显示。
     - 助手消息：`assistant/message.data.message.content[]` 的 `reasoning`（思考）、`text`、`tool-call` 块，按流中出现顺序；`interrupted` 标为已中断。
     - 工具结果：`tool/result`，按 `toolCallId` 挂到调用上；`meta.diffs[{path, oldText, newText}]` 渲染成 Diff 块。
     - 失败回合：`assistant/attempt` 与 `turn/end.reason`（`error` / `aborted` / `max-tokens`）。
     - 模型：最新的 `model/selection`。
- **格式变化**：日志里只有头行带版本（`{"type":"session","version":4,…}`）与文件名里的 `v4`，没有逐行的类型指纹。头行版本不是 4，或出现不在已知集合里的事件类型（集合按支持版本表内各版本的 `dsh-session` 已知事件类型整理），就不猜格式，只显示标题与「此版本的历史格式暂不支持展示，可以继续对话」，会话照常可用。
- **只读、不留存**：同 `TV-D7`：内容只在内存有界缓存，不复制到 Coda 数据目录，不读 `sessions/` 以外的文件。

### 4.6 权限（Q4）

- **用 `dsh` 自己的权限预设**：`dsh` 把沙箱模式与审批策略捆成具名预设，按会话生效，切换记进会话日志。
  - 基础配置自带三个预设：`read-only`、`workspace-write`（询问）、`danger-full-access`（审批策略 `never`）。用户也可以自定义。
  - ACP 不暴露预设，切换后也不发任何通知。模型路由插件经 `dsh` 公开的权限预设服务读取预设表与会话当前预设，按 Coda 指令切换，并在变化时上报（§5.7）。预设表只有键名、没有描述，显示名由 Coda 自配。
  - 后端把预设合成为一个会话模式类配置项，做法同 `A-D12` 对 `agy` 旧版 `modes` 的合成。前端盾牌菜单与 `agy` 共用，切换走现有 `sessions/:id/config`。
- **默认**：沿用 `dsh` 的默认预设（`workspace-write`：工作区内读写与命令照常执行，读不受限）。
  - **什么时候会询问**（DS0 实测）：越界写本身不询问，沙箱直接拒绝并提示模型申请升级；只有模型在工具参数里申请升级（`sandbox_permissions` + `justification`），或工具执行前的钩子要求询问时，`dsh` 才发 `session/request_permission`。
  - 请求只带 `toolCallId` 与「允许一次 / 拒绝」两项；授权卡从对应 `tool_call.rawInput` 取申请的模式与理由显示。
  - `dsh` 发来的 `session/request_permission` 全部交中栏授权卡，由主人点选。
  - 主人不在页面时请求挂起；取消回合会撤销挂起的请求。
  - 读过不可信内容的会话，授权卡带污点提示（`A-D11`）。
- **完全访问**：在盾牌菜单里选 `danger-full-access`：沙箱不限制，审批策略 `never`，`dsh` 不再询问。Coda 不代答任何请求。
  - 开启须主人确认风险说明，文案同 `A-D12`，并写明：不再弹授权卡，越界写文件与命令直接执行；读过远端或网页内容后的提醒失效；建议只在沙箱或可丢弃环境使用。
  - 切换时已经挂着的授权卡不会被 `dsh` 撤销或自动应答，照常由主人处理。
  - Coda 注入的工具包里须主人授权的操作，仍由执行器走 Coda 授权卡（`T-D3`）。**MCP 工具在 `dsh` 里完全绕过它的沙箱与审批**（任何预设下都不询问、不受文件沙箱限制），所以工具包的安全只靠 Coda 执行器，这一点与预设无关。
  - 开启后盾牌换警示色，同 `agy`。
- **记忆与一致**：
  - 主人选定的非完全访问预设存为 `dsh.preset`。`dsh.fullAccess` 默认关闭，不随记忆带到别处。
  - 新建或续接会话时，若会话的实际预设与 Coda 的设置不符（例如用户在 Coda 之外把它设成了完全访问），Coda 切回设置值，并在会话里提示一行。
  - 盾牌显示插件上报的实际预设，不显示 Coda 推测的值。
- **插件不可用时**：盾牌菜单只读显示「由 DeepSeek Harness 决定」，不提供完全访问；授权卡照常。

### 4.7 工具包注入

- **复用 `McpInjector`**：`session/new` 与 `session/resume` 的 `mcpServers` 注入 `coda-remote`、`coda-workspace`、`coda-browser`，签发、吊销、污点与开关语义同 `A-D11`、`A-D13`、`A-D14`。
- **stdio 可用**（DS0 实测）：`initialize` 的 `mcpCapabilities` 只声明 `http`，但 stdio 条目照常连接，Coda 不能按该字段判断。要求与行为：
  - `command` 必须是绝对路径；子进程 `cwd` 固定为会话工作目录。
  - 令牌放在条目的 `env` 里原样交付；`dsh` 会从父环境里丢掉凭据形状的变量（如 `*_TOKEN`），所以不能指望继承。
  - 每次连接会先后启动两次服务进程（第一次只做探测），桥必须幂等。
  - 工具名为 `mcp__<name>__<tool>`；三个条目名原样可用。服务端的 `instructions` 会拼进系统提示词。
  - 任一条目启动失败，整个 `session/new` 失败，并留下只有头行的空会话（列表按 §4.5 过滤）。
  - `session/resume` 带新的 `mcpServers` 会重连并使用新令牌；不带则工具消失。
- **吊销时机**：
  - 会话关闭、恢复失败。
  - 重新恢复：先签新令牌、经 `resume` 重连，再吊销旧令牌。
  - `dsh` 进程退出。
  - Harness 停服。

## 5. 模型代理：Coda 模型路由插件与模型桥（DS2）

### 5.1 为什么用插件

- **`dsh` 的模型路由本来就由插件注册**：适配器插件调用 `ctx.llm.registerAdapter(路由, 适配器)` 注册，返回的句柄支持原子替换路由集（`replace`），每次替换都会发出 `llm/adapters-updated`。
  - `dsh` 的 ACP 层收到这个事件后，给每个会话推送 `config_option_update`。
  - 模型选项是现查各适配器的 `listModels()` 得到的。
  - 所以插件换了模型表，中栏马上看到新列表，不用重启。
- **原覆盖层方案不可行**：原方案在覆盖层里再插入一个 `dsh-llm-pi-ai` 实例，按 `0.2.2-rc.5` 源码核对有三个问题：
  - 每个 `pi-ai` 实例挂载时都把整份内置供应商目录登记为「可配置供应商」，第二个实例会因目录重复（`DUPLICATE_DIRECTORY`）挂载失败。
  - 如果改成整行替换用户的 `llm-pi-ai` 行，就会冲掉用户自己配的供应商。
  - `pi-ai` 的模型表是静态配置，不在表里的模型直接拒绝（`UNKNOWN_MODEL`）。换号或站点模型变动后只能重启 `dsh`。
- **加载方式是公开用法**：`dsh` 开发文档的「第一个插件」教程，就是用 `--patch` 覆盖层按绝对路径插入本地插件。补丁只贡献配置，不改用户的 profile 目录。

### 5.2 插件形态与覆盖层

- **名称**：Coda 模型路由（覆盖层行 `id: coda-model-router`）。
- **形态**：
  - 单文件 ES 模块，零依赖，只用 Node 内置模块与 `dsh` 注入的服务。
  - 不是 TS 包，不经 Bun 构建。源码在 `crates/codaHarness/assets/dsh/codaModelRouter.mjs`，以 `include_str!` 内嵌（§4.3）。
- **职责**：插件只做以下三件事：
  - 注册 Coda 模型路由（适配器）。
  - 接收目录推送。
  - 按 Coda 指令读写会话权限预设。
- **不碰的东西**：插件不持有上游凭据，不含协议代码，不读写磁盘，也不碰 `dsh` 的其他服务与用户配置。
- **覆盖层**：插入这一行；初始目录直接写进配置，因为经 SSE 送达的首份目录比 `initialize` 晚约 50 ms，会与首个 `session/new` 竞态（DS0 实测）。

```yaml
# Coda Harness 为本次启动生成；引导令牌一次性有效
- insert:
    - id: coda-model-router
      name: '<data>/harness/dsh/codaModelRouter-<内容哈希>.mjs'
      config:
        bridge: http://127.0.0.1:<端口>
        bootstrap: <一次性引导令牌>
        catalog: { rev: <修订号>, routes: { ... } }   # 初始目录，不含任何凭据
```

- **`acp` 行的默认模型**：`promptCapabilities.image` 只看启动时 `acp` 行的默认模型。Coda 目录里有支持图片的模型时，覆盖层在本次启动中把 `acp` 行的 `provider` / `model` 指向它（同 `id` 行整行替换，按支持版本内 `acp` 行的结构带上其余字段，DS2 实现）；只影响 Coda 启动的这个进程，不写用户配置。没有图片模型时不改，`dsh` 会话不支持图片输入。

- **为什么不做成 Rust 原生扩展**：
  - `dsh` 的插件是它的 Node 进程里由加载器 `import()` 的 JS 模块。插件要做的事全是对接 `dsh` 的 JS 接口：调用 `ctx.llm.registerAdapter`、实现返回异步迭代器的 `stream()`、调用权限预设服务。不管用什么语言写，都要有一层 JS 对接这些接口。
  - Rust 进入 `dsh` 进程只有两条路：Node 原生扩展（N-API 的 `.node` 文件）或 WebAssembly。两者都还要一个 JS 外壳加载并对接接口（ESM 不能直接 `import` `.node`），只是把几百行转发代码挪进二进制。
  - 原生扩展要按平台与架构各编一份（macOS arm64 / x64、Linux x64 / arm64、Windows x64），并处理 macOS 的签名与库校验。原生代码一旦崩溃会带崩用户的整个 `dsh` 进程，内存安全的责任也延伸到别人的进程里。
  - WebAssembly 没有平台问题，但插件里没有值得放进去的计算，只会多一层转换。
  - 真正的逻辑本来就在 Rust：目录计算、授权、协议、凭据与用量都在模型桥。插件只是 `dsh` 一侧的接口适配，与 Magpie 配套插件同理：用宿主的语言写，逻辑留在 Coda。
- **依赖声明**：`inject` 只放 `llm`。cordis 4.1 没有可选依赖语法，写进 `inject` 的都是必需，缺一个插件就永远挂不上。权限预设、会话、附件等服务用 `ctx.get()` 在用到时取（挂载时它们多半还没就绪）。
- **失败隔离**（DS0 实测）：
  - `apply` 里同步抛错，`dsh` 只停用这个插件（stderr 一行警告），ACP 照常。
  - `apply` 返回被拒绝的 Promise、挂载后任何未捕获的异常或未处理的 Promise 拒绝，都会让整个 `dsh` 进程退出。所以 `apply` 必须是同步函数，全部异步代码（换令牌、SSE、上报）自带 catch。
  - `stream()` 里抛错是安全的，`dsh` 会把它变成该回合的失败。
  - 插件不得写 stdout（ACP 占用）。
- **路径格式**：Linux 上绝对路径与 `file:` URL 都能加载，含空格、中文与 URL 特殊字符的路径也可以（`dsh` 自己做 `pathToFileURL`）；加载不会往 `DSH_HOME` 写任何文件。Windows 盘符路径走同一段转换，待 Windows 实机确认。

### 5.3 路由与模型

- **两条固定路由**：
  - `coda`：显示名「Coda 账号模型」。
  - `coda-custom`：显示名「Coda 自定义模型」。

  路由键与账号、协议无关，跨启动不变。
- **模型 ID**：直接用 Coda 的模型选择 ID：账号模型为模型 ID，自定义模型为 `custom:<供应商>:<模型>`。ACP 选项值是 `["路由","模型"]`。`dsh` 把（路由，模型，强度）记进会话日志，恢复时按记录还原；模型桥不需要另做映射。`dsh` 的系统提示词会写出模型 ID（「…powered by the <模型 ID> model」），自定义模型会露出 `custom:` 前缀（目前沿用，未改成更友好的 ID）。
- **模型元数据**：插件的 `resolveModel()` 返回以下信息，`dsh` 据此压缩上下文、校验强度：
  - 上下文窗口与输出上限（`maxTokens` 即请求里的输出上限）。
  - 思考强度列表：Coda 的 `reasoningLevels`（`off`～`xhigh`），作为不透明 ID 原样给出，显示名用 Coda 的档位名。不声明 `defaultEffort` 时首项是「Provider default」（值为空），请求里不带思考参数；所以目录给每个有档位的模型声明默认强度（§12.6）。切换模型会清空所选强度。
  - **见过的模型都要记住**（tombstone）：所选模型从目录消失后，`resolveModel()` 仍按记住的元数据回答。否则设过强度的会话再发请求会在 `dsh` 内部被拒（报不支持该强度），续接这类会话也会以 `-32603 Internal error` 失败（无详情）。记住后续接成功，发请求时由模型桥以 `403` 拒绝并提示重选。插件启动时，Coda 把本进程要续接的会话所用的 Coda 模型一并放进初始目录。
- **压缩预算**：会话中途切换模型时，`dsh` 要求新模型「上下文窗口 − 输出上限」大于 65536（压缩余量），否则这一轮报「无法切换」。Coda 目录里不满足的模型照常列出，但只能用于新会话的第一轮起；中栏在弹层里标注「上下文较小，不能中途切入」。覆盖层目前不调小这个余量（`compaction-basic.headroomTokens`）。
- **只列能用的模型**：只放支持流式与工具调用的文本模型。没登录 Coda 账号时 `coda` 路由不挂模型；没有自定义供应商时 `coda-custom` 同样不挂。
- **逐条注册与撞名**（DS0 实测）：
  - 覆盖层插入的行排在用户配置之后挂载，用户自己的 `pi-ai` 路由先注册；同名时用户赢。
  - `registerAdapter` 对一次传入的路由全有或全无，所以插件每条路由单独注册并各自 try/catch：撞名只丢那一条，其余照常；注册结果（成功 / 撞名）上报给模型桥，中栏写明原因。Coda 不改用户配置。
  - 不推迟注册：推迟到应用就绪会让首个 `session/new` 缺 Coda 组。
- **中栏分组**：ACP 选项的分组 id 是路由 id，分组名取 `providerInfo().name`（用户路由取其 `displayName`，DeepSeek 官方为「DeepSeek」）。模型弹层按插件上报的注册结果判断哪一组是 Coda 的，不能只看路由 id（撞名时用户的 `coda` 路由也叫 `coda`）：
  - 注册成功的 `coda` 归「Coda 账号模型」，`coda-custom` 归「Coda 自定义模型」。
  - 其余归「DeepSeek Harness 自带」，显示 `dsh` 给出的分组名。
  - 未登录 DeepSeek 时 `deepseek-official` 组为空、不显示。
- **用户自己的供应商**：`dsh` 的 ACP 只读 `acp` profile 与 home 级的配置层，用户在 `dsh web`「设置 → 模型」里配的供应商写在 Web profile，ACP 会话里看不到。引导卡与帮助说明这一点（§6.1）；Coda 不替用户写配置。

### 5.4 目录刷新

- **Coda 侧重算目录**：模型桥为每个 `dsh` 进程维护当前目录，来源同 `GET /api/ai/models`。原定以下时机重算（账号与供应商没有变更通知，实际时机改为轮询加按需，见 §12.2）：
  - Coda 账号登录、退出、换租户。
  - 增删改自定义供应商。
  - 中栏打开模型弹层、页面重新获得焦点、发送提示词之前。
  - 模型桥收到 `401` 或「模型不可用」。

  在线模型表走现有 30 秒缓存，取表失败时沿用旧表，不清空。
- **推送**：目录有变化就带着修订号经控制通道推给插件。
  1. 插件换掉内存里的模型表，对各路由的注册句柄调用 `replace`（同一路由集也要调；只发 `llm/models-updated` 事件不会触发推送，DS0 实测）。
  2. `dsh` 发出 `llm/adapters-updated`，ACP 层给这个进程的所有会话推送完整的 `config_option_update`。
  3. 中栏模型弹层即时更新。

  DS0 实测约 19 ms 送达；回合进行中推送不影响该回合。不重启 `dsh`；进行中的请求仍由模型桥逐次复核。
- **去重与时序**：SSE 每次连上的首份目录也会触发一次推送，重推同一目录也会再推一次；插件按修订号去重。`config_option_update` 可能先于 `session/new` 的结果帧到达（帧里的会话 id 客户端还不认识），Rust 侧先缓存、拿到结果后合并。
- **自愈**：`dsh` 的 ACP 层在 `session/new`、`session/resume` 与 `set_config_option` 时都会现查 `listModels()`，漏掉一次推送也会在下次交互时纠正。
- **所选模型消失**（例如换号后没有这个模型）：ACP 里没有「不可用」标记，`dsh` 保留选择并把它排在分组最前，名字退化为模型 ID。中栏对照 Coda 目录标出「不可用，请重选」；此时发出的请求被模型桥以 `403` 拒绝，不会误用别的模型。插件按上文记住旧模型的元数据，强度选项与续接都不受影响。
- **正确性不靠目录**：目录只决定列表显示什么。是否放行由模型桥在每次生成前经 `BoundModel` 复核，账号快照变化立即生效。

### 5.5 控制通道与授权

- **端点**（都在 `/dsh/v1/` 下）：
  - `GET events`：SSE，Coda → 插件，推送目录修订与权限预设指令。
  - `POST report`：插件 → Coda，上报路由注册结果、预设表与会话当前预设。
  - `POST generate`：流式生成（§5.6）。
  - `POST live`：插件 → Coda，批量转述实时生成分片（§12.6，实现时新增）。
- **令牌**：
  1. 每个 `dsh` 进程签一枚 256 位随机令牌，常量时间比较。
  2. 覆盖层里只有一次性引导令牌。插件首个请求用它换取运行令牌，存在模块内存里；换取后引导令牌立即作废。
  3. 运行令牌不进环境变量、命令行、磁盘与日志，`dsh` 命令工具起的子进程拿不到。
  4. `dsh` 进程退出或 Harness 停服即吊销。
- **工程绑定**：令牌绑定该进程的工程目录，按与同目录 Coda 会话相同的规则得出 `ModelInputs`：
  - 有 `.coda.json` 的工程按清单绑定；没有清单的目录按「不在工程内」处理。
  - 设备访问级别固定为 `LocalOwner`。
  - 云端工程的站点 / 账号不一致、未登录或权益变化时，`BoundModel` 复核会拒绝请求。
- **请求校验**（与本机 CC 相同）：
  - `Host` 必须是 `127.0.0.1:<端口>`。
  - 带 `Origin` 的请求一律拒绝，不提供 CORS。
  - 请求体上限同 `modelProxy`。
  - 每个令牌最多 4 个并发生成，超出时排队（§12.2），排不上才返回 `429`。
- **插件未连上**：启动后 30 秒内插件没来换令牌，视为插件未加载（加载失败或 `dsh` 接口变化）。此时 Coda 模型与权限预设菜单不可用，`dsh` 自带模型照常；中栏如实提示。
- **日志**：只记状态码、路由、模型、耗时与用量，不记请求体与令牌。

### 5.6 生成：插件只做传输，协议在 Rust

- **插件**：实现 `dsh` 的 LLM 适配器接口（`stream()`），中间不做任何协议处理：
  - 把 `dsh` 给的与供应商无关的请求按 JSON 发到 `POST /dsh/v1/generate`。DS0 实测的字段：`provider`、`model`、`reasoningEffort`、`maxTokens`、`messages`、`tools`、`sessionId`（另有 `toolHistory`，内容与 `tools` 重复，不发）。系统提示词是 `messages[0]`（`source.kind == "system-prompt"`），没有单独的 `system`、`temperature`、`stop`。
  - 图片在消息里是附件引用（`attachmentId`、`mediaType`、宽高、字节数），插件经 `ctx.get('attachments').readImage(ref)` 取字节后随请求发出。
  - 把模型桥回的 NDJSON 分片原样产出为 `dsh` 的 `StreamChunk`：块开始 / 增量 / 结束、工具调用、用量与结束原因。
- **模型桥**：把请求映射为 Coda 内核的 `ModelRequest`，经 `codacli` 同一条模型传输（`DesktopModelTransport` → `modelProxy`）发往上游。以下行为与 Coda 自己的对话一致：
  - 选 Chat / Responses / Anthropic 协议。
  - 各档思考强度的线格式。
  - 上限截断。
  - 用量记账。

  上游凭据只在 `modelProxy`。
- **回放状态**（未实现，现行做法见 §12.2）：需要跨轮保留的原生元数据（推理签名、响应 ID 等）由模型桥编码成不透明 JSON。插件把它作为 `finish.replayState` 交给 `dsh` 存进会话日志，下一轮在助手消息的 `source.replayState` 原样带回，跨进程续接后也带。思考签名也可以直接放在 reasoning 块里，`dsh` 原样存储并回放。模型桥只信 `source.provider` 是 Coda 路由且模型一致的回放状态；同一会话里用过别的路由时，历史里会有不带回放状态的助手消息与别家的 `toolCallId`，按无状态处理。
- **`dsh` 自己插入的请求**（DS0 实测），模型桥都要能处理：
  - 切换模型时，`dsh` 在新用户消息后追加一条 `[model changed: …]` 用户消息，请求末尾会有连续两条 user 消息。
  - 历史超过新模型阈值时，`dsh` 先用**旧模型**发一次摘要压缩：`maxTokens` 为 65536（可能超过模型上限，模型桥按模型上限截断），末条是压缩指令。
- **分片约束**（`dsh` 运行时基本不校验顺序，错了也常常不报错，所以由模型桥保证）：
  - 每个块都发 block-end；`usage` 在 `finish` 之前，`finish` 只发一次且最后（缺 `finish` 会丢掉回放状态）。
  - 每个 `tool-call-delta` 都带 `id`；可选字段整个省略，不发 `null`。
  - 停止原因映射：`end_turn` → `stop`，`tool_use` → `tool-calls`，`max_tokens` → `max-tokens`（此时同一步里的工具调用会被 `dsh` 丢弃）。空响应、未知停止原因由模型桥映射成明确结果，`dsh` 不会替它重试。
  - 用户取消走 `dsh` 的中止信号，模型桥不发 `aborted`（那会被当成失败）。
- **取消**：`dsh` 的中止信号传给插件的请求，模型桥随之取消上游请求。
- **代价**：放弃原方案的「同协议直通」，换来三点：
  - 与 Coda 自身对话完全一致的模型行为。
  - 不必逐模型核对 `pi-ai` 的兼容开关与强度线格式。
  - 账号模型改协议也不影响会话里记录的路由。

  DS0 已核对请求与分片的结构；与 `ModelRequest` / `ModelDelta` 的逐字段映射在 DS2 实现时逐项核对。

### 5.7 权限预设

- **取会话**：插件用 `ctx.get('sessions').get(<会话 id>)` 取当前进程里活动的会话（ACP 会话 id 即 `dsh` 会话 id）；会话关闭后取不到，要先 `session/resume`。
- **上报**：启动时读一次预设表（acp 档的预设表启动后不变，表变化事件只在实验性的 Auto review 集成里出现）；插件监听会话事件里的 `permission/preset`、`sandbox/mode`、`approval/policy`，变化时上报各会话当前预设。
- **切换**：Coda 经控制通道下发「会话 → 预设」指令，插件调用权限预设服务的 `set`。回合外与回合中都可以：写入会话日志（`permission/preset`，值变化时再有 `sandbox/mode`、`approval/policy`），下一次模型请求里 `dsh` 自动加一段说明当前权限的上下文；已发出的请求不受影响。重复设置同一预设不写日志；未知预设名同步抛错。
- **时机**：盾牌菜单切换，以及新建 / 续接时按 §4.6 对齐。续接的会话保持日志里的预设，新进程的缺省不会覆盖它。

### 5.8 用量与计费

- **用量**：从 Coda 模型传输的结果里取用量，经 `BoundModel` 记入 Coda 用量统计，来源标为「Harness · DeepSeek Harness」。同时作为 `usage` 分片交给 `dsh`，供它显示上下文用量。
- **计费**：
  - 账号模型由在线网关扣费，与 Coda 其他会话相同。
  - 自定义供应商由用户自己的供应商计费。
  - `dsh` 自带模型的用量与计费归 `dsh` 及其供应商，Coda 不统计。

### 5.9 错误映射

| 来源 | 模型桥返回 | 插件交给 `dsh` |
| --- | --- | --- |
| 令牌未知或已吊销、未登录或已退出 Coda 账号 | `401` | 认证失败，提示在 Coda 里登录 |
| 余额不足 | `402` | 额度不足，提示到 Coda 账号充值 |
| 模型未开放、权益变化、模型不在当前目录 | `403` | 模型不可用，提示重选 |
| 过频、并发超限 | `429` | 限流 |
| 上游不可达或响应无效 | `503` / `502` | 上游故障 |

- **交给 `dsh` 的方式**：开始前的失败抛出带 `code` 与 `failure` 属性的普通 `Error`（插件 import 不到 `dsh` 的 `LlmError`，但这种形状会被当作 `LlmError`）；流式中途的失败用 `finish { kind: "error" }` 结束流。ACP 的错误帧只有 `-32603 Internal error: turn failed: <消息>`，不带失败码，所以消息文字要能直接给人看。
- **重试**（DS0 实测）：`dsh` 按失败码决定重试，默认 1 次 + 5 次重试、退避 0.5–10 秒：
  - `401` → `AUTH`、`402` → `ACCOUNT_QUOTA`、`403` → `MODEL_UNSUPPORTED`：不重试。
  - `429` → `RATE_LIMIT`、`502` / `503` → `SERVER`：重试，最长约 16 秒；带 `Retry-After` 时按它等待，过长则不重试。
  - 插件用 `providerRetryPolicy()` 给 Coda 路由设 `maxRetries: 0`：重试只在模型桥 Rust 侧做（§12.2），不让 `dsh` 再叠一层。
- **文字**：错误说明用中文，不含上游原文与凭据。

### 5.10 与本机 CC 模型桥的关系

本机 CC 立项只在未合入 `dev` 的 `plan/localClaudeCode` 分支上。模型桥的公共核心已由本立项实现在 `crates/codaRuntime/src/modelBridge/`，CC 立项落地时复用，只加自己的入口：

| 部分 | 归属 |
| --- | --- |
| 回环监听、令牌表、`Host` / `Origin` 校验、并发与体积上限、日志口径、用量记账、错误映射框架 | **公共核心**（已实现） |
| 引导令牌换取、控制通道（`events` / `report` / `live`）、目录计算与推送、`generate` 入口（`dsh` 请求 ↔ `ModelRequest` 映射）、模型路由插件 | `dsh` 入口（已实现） |
| 单模型绑定与改绑、`/v1/messages` 入口、`BoundModel` 原样转发与 Anthropic → 其他协议的转换分支、`count_tokens` | CC 入口（未合入） |

约定：两种令牌放在同一张表里，各自只能访问自己入口的路径（`dsh` 令牌只认 `/dsh/v1/*`，CC 令牌只认 `/v1/messages*`）；CC 复用同一种宿主接口，开子进程前申请令牌（CC 附单模型绑定），子进程结束时吊销。

## 6. 中栏与前端（DS3）

### 6.1 顶栏与草稿态

- **内核切换条**：本机探测到 `dsh` 时在末尾显示 DeepSeek Harness 图标段。
  - 没探测到时不显示，也不拉起进程。
  - 悬停提示写「DeepSeek Harness（本机）」。
  - 图标按 DeepSeek 的品牌使用规范取用，只作识别。
- **草稿态**：与 `agy` 相同：点击即时切换内核，输入框草稿按「工程 + 会话」保留；已有历史的会话点另一个内核直接开新对话。
- **引导卡**：
  - 未安装：提供「去安装」（打开设置里的本机内核）、「指定路径」与「重新检测」。
  - 版本不在支持表内：显示当前版本与已验证版本，提供「去处理」，并说明新版本要等 Coda 验证后随更新放行。不启动 `dsh`。
  - 未安装或版本被拦截时后端列不了 `dsh` 会话，左栏里原有的 `dsh` 会话会暂时消失；引导卡写明历史会话都会保留。「重新检测」与 `agy` 一致，带 `connect=1` 重新连接。
  - 没有可用模型：分别给出三个入口：没登录 Coda 时「登录 Coda 账号」，没有 Coda 自定义供应商时「添加供应商」，`dsh` 自己也没配好供应商时展开「使用 DeepSeek 账号」查看终端登录步骤。展开后说明：在 `dsh web`「设置 → 模型」里添加的自建供应商只对 `dsh` 的 Web 界面生效，要在 Coda 里用，需写进 `acp` profile 的配置（Coda 不代写）。
  - 模型路由插件还在连接（`pending`）且没有任何模型时不显示缺模型卡，只显示一行中性提示「正在连接 Coda 模型路由…」（无警告图标）；会话里的卡与消息列同宽、与上一条消息隔 `12px`。
- **首次使用**：草稿态展示本机位置、工程与当前权限，可从盾牌按钮打开权限菜单，具体操作仍按权限和授权卡执行。

### 6.2 会话视图与输入浮岛

- **复用 `acpConversation.vue`**：以下部分与 `agy` 相同，按 §4.4 隐藏 `dsh` 没有的部件：
  - 消息、思考、工具行、Diff 与终端块、进度行。
  - `dsh` 的工具类型都是 `other`，工具行按名称识别（`rows/toolMeta.ts`）：`bash` 运行命令、`read` 读取文件、`write` 写入文件、`edit` 编辑文件、`glob` 查找文件、`grep` 搜索代码、`web_fetch` 获取网页、`subagent` 子代理、`job_*` 后台任务；`glob` / `grep` 的摘要先显示检索模式，再是目录。
  - 上下文进度环与 `messageMarkdown` 渲染。
  - 右栏 Git 联动。
- **模型弹层**：
  - 三组：「Coda 账号模型」「Coda 自定义模型」「DeepSeek Harness 自带」（§5.3）。图标按真实模型 ID 由 `modelIcon` 渲染。
  - Coda 模型不可用（未登录、余额不足、插件未加载、路由撞名）时，该组置灰并写原因。
  - 三组同时出现放不下通用选项菜单的 `320px` 上限：分组模型菜单单独放到 `min(60vh, 440px)`，分区在内部滚动，页脚固定可见；分区标题（`12px`、`600`、次要文字色）与 `dsh` 自己的分组名（`11px`、三级文字色）分两级。
  - 收到 `config_option_update` 即时刷新；打开弹层时顺带触发一次目录重算（§5.4）。
  - 所选模型与强度按工程目录记住（`coda.harness.dsh.model:<目录>`）。新会话建好后，Coda 立即用 `set_config_option` 切到记住的模型，再发首条提示词，不改 `dsh` 的 `acp` 默认配置。
- **发送禁用**：没有可用模型（含插件还在连接）或所选模型已不在目录时，发送钮禁用，输入框占位写明原因（「还没有可用的模型」「正在连接 Coda 模型路由…」「所选模型已不可用，请重新选择模型」），有草稿时按回车弹同一句提示；`403 MODEL_UNSUPPORTED` 只作后端兜底。
- **思考强度**：空值项（真实 `dsh` 的 `Provider default`）显示为「默认」，对应滑块的默认位，选中时原样发回空值；滑块认不全档位而退到弹层时，英文档位名（`off`、`low`、`xhigh` 等）换成滑块用的中文档位名（`thinkingLevelLabels`，`@coda/contracts/modelReasoning`）。
- **排队**：回合进行中发送进入排队，显示在输入浮岛上方，可撤回；回合结束后自动发出。
- **盾牌菜单**：列出插件上报的 `dsh` 权限预设（§4.6），完全访问单独放在下方，须确认；确认文案按短句与要点列出。没有权限预设时只留一行说明，不画分隔线。
- **「+」菜单**：添加图片（模型支持时）、工具包开关（远程、协作空间、受控浏览器）、自定义 `dsh` 路径。没有分叉与退出登录。

### 6.3 左栏与右栏

- **左栏**：本工程的 `acp:dsh` 会话与其他内核会话合列，带 DeepSeek 徽章，按更新时间排序（`A-D5` 规则，只列含有历史对话内容的会话）。
- **右栏**：回合结束后刷新 Git 状态与 Diff，同 `agy`。工作区是有待审改动的远端镜像时，顶栏「待审 N」胶囊同样适用于 `acp:dsh`（`A-D9`）。

## 7. 接口与登记清单

- **契约（`@coda/contracts`）**：
  - `HarnessKernelId` 增加 `"acp:dsh"`；新增 `AcpVendor = "agy" | "dsh"`。
  - 所有请求与事件流以查询参数 `?vendor=agy|dsh` 区分供应商（缺省 `agy`，非法值 `400 ACP_VENDOR_INVALID`）；状态与事件帧带 `vendor`。
  - `AcpStatusResponse` 加三项：
    - 供应商能力：是否支持回放、Steering、模式、计划、提问、分叉、额度。
    - 版本校验结果：当前版本、是否在支持表内、已验证版本列表。
    - 模型路由插件状态：已连接、未加载、路由撞名。
  - `AcpSettingsUpdateRequest` 增加顶层可选字段 `path`、`preset`（与 `agyPath`、三个工具包开关平级，无嵌套分节；`dsh` 不使用 `fullAccess`）。
- **路由**：
  - 不新增路由族，`/api/harness/acp/*` 守卫不变；只新增一条 `POST /api/harness/acp/sessions/:id/models/refresh`。打开模型弹层时 `dsh` 重算目录，同一路由也支持本机 `codex`，由[内核分发](../crates/codaHarness/src/acp/mod.rs)转至 [Codex 中枢](../crates/codaHarness/src/codex/hub.rs)。`agy` 返回 `404 ACP_UNSUPPORTED`。完整路由可用 `bun run map --routes /api/harness/acp` 查询。
  - 权限预设走现有 `sessions/:id/config`。
  - `usage`、`auth`、`logout`、`fork`、`elicit` 对 `dsh` 返回 `404 ACP_UNSUPPORTED`。
  - 模型桥不是 WebView 入口，不挂任何其他路由。
- **宿主契约**：`HarnessHost` 的 `acp` 桥接本就是通用的，`modelIcon` 已存在，本立项不升 `harnessHostVersion`。
- **不登记的东西**：不新增工具，不进对外 `/mcp`，不改 `reviewToolCall()`。
- **依赖**：不新增 crate。模型路由插件是内嵌资源，不是 npm 包，不进任何 `package.json`。
- **相关文档**：`AGENTS.md`（产品组成、外部内核例外、Harness 外部 ACP 内核接入、「客户端后端一律 Rust」的模型路由插件例外、在线网关与离线供应商隔离）、`docs/productFamily.md`、`docs/moduleBoundaries.md`、`docs/harnessAcpDesign.md`、`docs/developerWhitepaper.md`（模型桥不是 WebView 入口）与 `crates/codaHarness`、`crates/codaRuntime`、`packages/harness` 的 `readme.md` 已按本立项同步；改动本立项行为时一并更新。

## 8. 安全、合规与隐私

| 编号 | 约束 | 落实 |
| --- | --- | --- |
| `DS-C1` | 只调用用户自行安装、或经主人确认由 Coda 安装的未修改 `dsh`，只用公开入口 | 不打包、不改 `dsh` 与 Node。会话参数只有 `--version`、`--profile acp`、`--patch <文件>`；插件管理只用 `plugin --profile acp add / remove`。模型路由插件按 `dsh` 开发文档公开的本地插件用法只在本次启动加载，不安装、不写入 `DSH_HOME`。不用 `--from-default-profile`。只启动支持版本表内的版本 |
| `DS-C2` | 如实申报 | `clientInfo` 为 `Coda Harness`。`dsh` 发给自带供应商的归属标记由它自己固定为 `dsh-profile/acp`，Coda 不改 |
| `DS-C3` | `dsh` 凭据零接触，不改用户配置 | 不读 `.credentials.yaml`、DeepSeek 账号令牌与 `.env`；不写 `DSH_HOME` 下的 profile、设置与凭据。只读 `sessions/` 下的会话日志用于展示。权限预设切换由 `dsh` 自己记入会话日志，同用户在 `dsh` 里操作 |
| `DS-C4` | Coda 凭据不出 Rust | 上游凭据只在 `modelProxy`；插件不含协议代码与凭据。模型桥令牌每进程随机，只在 Coda 与插件的内存里，退出即吊销；覆盖层只有一次性引导令牌 |
| `DS-C5` | 严格本机单人 | `/api/harness/acp/*` 守卫不变。模型桥只监听回环，校验 `Host` / `Origin`。原始接口不经接力与配对设备，不给后台任务。`dsh` 自带模型不反向供 Coda 其他功能使用 |
| `DS-C6` | 权限透明 | 默认逐次授权卡；Coda 不代答。完全访问是 `dsh` 自己的预设，须主人亲手选择并确认，`fullAccess` 默认关闭、不自动开启。盾牌显示 `dsh` 上报的实际预设 |
| `DS-C7` | 遥测与外连 | Coda 启动的 `dsh` 进程设 `DSH_TELEMETRY_DISABLED=1`，只作用于该进程，不改用户设置。DS0 实测：未登录且只用 Coda 路由时，`dsh` 进程树无任何非回环连接与 DNS 查询；`dsh` 自带模型与 `web_fetch` 工具的外连由用户自己的选择决定 |

**剩余风险（如实写明）**：

- **插件与 `dsh` 同权**：模型路由插件运行在 `dsh` 进程里，与 `dsh` 的其他插件同权，持有运行令牌。`dsh` 的 Agent 若能在本进程内执行任意脚本，理论上能读到这枚令牌。影响限于同一工程绑定、当前目录内的模型与并发上限，等同于 Agent 自己多发请求；拿不到 Coda 的上游凭据，令牌随进程吊销。
- **引导令牌**：只在覆盖层文件里存活到插件换取为止。
- **MCP 工具不受 `dsh` 沙箱约束**：Coda 注入的工具包在任何预设下都不经 `dsh` 的沙箱与审批，安全只靠 Coda 执行器（`T-D3`），与 `agy` 相同。
- **命令工具的宿主依赖**：Linux 上 `dsh` 的命令工具经 `systemd-run --user` 与 `bwrap` 执行；没有用户 systemd 的环境未测，DS4 在三端实机上确认。

## 9. 待拍板

当前没有待拍板项（Q1–Q8 的决定见 §1.4）。未决的产品选择只有 §4.4 的 `web_fetch` 是否默认禁用。

## 10. 分期与验证

| 阶段 | 内容 | 状态 |
| --- | --- | --- |
| **DS0 实测与契约** | 用一次性 `DSH_HOME` 与只回固定内容的本机桩端点，让 `dsh` 走一遍 ACP、模型路由插件与生成链路，结论写回本文（标「DS0 实测」） | Linux 完成（§10.1）；macOS、Windows 待测 |
| **DS1 多供应商与 `dsh` 后端** | 供应商接口与连接池改造、`dsh` 探测与版本表、启动、会话全流程、工具包注入、会话日志只读投影；`agy` 回归不变 | 已合入 `dev` |
| **DS2 模型路由插件与模型桥** | 模型桥公共核心、模型路由插件、引导令牌与控制通道、目录计算与推送、`generate` 映射、权限预设读写、用量、错误映射 | 已合入 `dev`；账号模型的真实账号小额验证待维护者授权（§12.5） |
| **DS3 中栏与前端** | 顶栏段、引导卡（含版本拦截）、能力裁剪、模型分组、排队、盾牌菜单、左栏合流与历史展示、契约字段 | 已合入 `dev`，入口开放；只用模拟后端走查过 |
| **DS4 三端验收与收口** | macOS、Windows、Linux 实机端到端；支持版本表核对到当时最新版本 | 待做，维护者实机验收 |

### 10.1 DS0 结论（Linux）

- **环境与方法**：Linux x64、Node v26.14，`dsh` `0.2.2-rc.5`（`latest`）与 `0.2.2-rc.4`；一次性 `DSH_HOME`、`DSH_TELEMETRY_DISABLED=1`，除一次外网观测外全部场景在只有回环接口的网络命名空间里运行，不调用真实模型、不登录。测试件与场景脚本放在仓库外，结论已写回本文各节。
- **两个版本**：rc.5 全部场景通过；rc.4 重跑同一套场景，帧序列、字段、重试与取消耗时一致；两版 `src` 只有 web 搜索相关的 5 个子包不同。权限预设、会话日志与 MCP 的场景只在 rc.5 实跑，rc.4 依据对应子包源码相同推定一致。
- **待在 macOS 与 Windows 上实测**：
  - 插件路径写法（Windows 盘符路径）与加载。
  - npm 11 跳过安装脚本的影响（macOS `spawn-helper` 执行权限、Windows `koffi`）。
  - Windows 的 npm 垫片解析与直接以 `node.exe` 启动；Node 版本不满足时的报错。
  - 沙箱后端（macOS Seatbelt、Windows ACL）下权限预设与授权请求的表现。
  - 外网观测在两端各跑一次。

### 10.2 `0.3.0-rc.4` 复测（Linux）

- **环境**：Linux x64、Node v26.14，方法同 §10.1（一次性 `DSH_HOME`、只有回环接口的网络命名空间、本地桩充当上游）。
- **结论**：适配代码不用改，只放行版本。
  - 协议：DS0 的全部场景通过，模型路由插件场景与 `0.2.2-rc.5` 逐项一致。
  - 中枢：端到端（覆盖层、插件状态、权限预设、续接、回合中 `409`、模型目录变化、三种降级、实时预览）在 `0.3.0-rc.4` 上全过，`0.2.2` 两版抽测无回归。
  - 升级：旧版写下的会话能列出、续接；工程目录是符号链接时也能对上。
- **与 `0.2.2` 的差异**：
  - Node.js 要求改为 `^24.22.3 || >=26.13.1`，25.x 不再满足。
  - 供应商显示名「DeepSeek」改为「DeepSeek API」，以 `dsh` 给出的名称为准。
  - 新增 `apply_patch` 工具，归入编辑类；Diff 与 `edit` 一样来自历史日志，进行中显示补丁参数，重新打开会话后显示 Diff；去掉 `working_directory` 工具。
  - 会话日志仍是 `session.v4.jsonl.zstd`，新增 `workspace-root/change` 等事件，投影按未知类型忽略；会话头的 `cwd` 改记规范化后的路径。
  - 完全访问下，工具申请切到更低沙箱不再报错。
- macOS 与 Windows 仍未实测，待测清单同 §10.1。

## 11. 风险

- **`dsh` 仍是 0.x 预发布**：ACP 子集、插件接口、请求结构与日志格式都可能变。应对：
  - 支持版本表只放行实测过的版本，接口变化不会在用户那里突然出错。
  - 协议与日志解析对未知字段宽容。
- **支持表滞后**：`dsh` 发版频繁（rc 约每周一版）。Coda 没跟上时，用户升级 `dsh` 后会被拦下，只能装回已验证版本，或等 Coda 更新。引导卡给出安装命令；每次 Coda 发版前核对一次 `dsh` 的新版本。
- **ACP 子集偏薄**：没有回放、计划、提问与 Steering，体验比 `agy` 少一截。本立项用日志投影与排队补上最影响使用的两项。若仍不够，以后可评估 `dsh` 的 SDK profile；那需要另立项，因为它是私有协议，正是旧兼容层出问题的地方。
- **兼容负担随版本累积**：旧版本一直保留，模型路由插件与日志投影可能要为接口或格式有差异的版本各留一条分支。插件按启动时探测到的版本选择对应写法，日志按持久化类型指纹区分；每次加入新版本都要把表内全部版本的自动化场景重跑一遍。
- **映射损失**：`dsh` 的请求结构与 Coda `ModelRequest` 不完全对等时，个别能力（如某些附件类型）可能先不支持。DS2 逐项处理或在中栏如实标注。
- **小上下文模型**：「上下文 − 输出上限」不超过 65536 的 Coda 模型不能在会话中途切入（§5.3）。
- **不逐字流式**：`dsh` 的 ACP 每步整段到达。§12.6 用插件转述进程内的实时分片补上，但依赖 `dsh` 的进程内事件 `agent/assistant-stream`（不是公开协议）；它变了或插件没加载时，退回整段到达，定稿照常显示。
- **插件未加载**：此时 Coda 模型与权限预设菜单不可用，`dsh` 自带模型照常，中栏写明原因。

## 12. 实现差异与补充（DS1–DS3）

实现与上文的差异和补充；未列出的按上文实现。上文已据此修正的地方不再重复。

### 12.1 ACP 多供应商与 `dsh` 后端

- **一个供应商一个中枢**：`AcpHub` 按供应商实例化，连接池、会话表、授权回执与事件流互不相通。持久化文件按前缀分开：`agy` 沿用 `acpSettings.json`、`acpSessions.json`、`acpHiddenSessions.json`，`dsh` 用 `dshSettings.json`、`dshSessions.json`、`dshHiddenSessions.json`。
- **路由区分供应商**：查询参数 `?vendor=`（§7），事件流也按供应商各开一条。
- **供应商接口**：§4.1 之外多了 `configuredPath`、`previewArgs`、`restartsOn` 与 `fetchUsage`。启动描述 `LaunchSpec` 带程序、参数、环境、工作目录、就绪后删除的临时文件（覆盖层）与模型桥登记号；进程退出时交还供应商吊销登记。
- **管理连接**：列会话与探测用的 `dsh` 进程在 Coda 数据目录下的空目录 `harness/dsh/control` 里运行。
- **授权卡回填**：`dsh` 的 `session/request_permission` 只带 `toolCallId`，标题与参数为空。中枢用该会话先到的 `tool_call` 回填工具名、标题、参数与 Diff。
- **关闭会话**：沿用 `agy` 语义，`session/close` 后写入隐藏名单，重开前左栏不显示。
- **权限预设的接口形态**：预设合成为会话的模式配置项（`id: "mode"`，名「权限」，取值 `read-only`、`workspace-write`、`danger-full-access`）。盾牌菜单经现有 `sessions/:id/config` 切换，中枢转给模型桥、由插件调用权限预设服务，不走 ACP；插件未连上时不合成。
- **回合中再发提示词**：`dsh` 不支持 Steering，前端排队；后端对进行中的回合再收到提示词返回 `409 ACP_TURN_RUNNING` 兜底。
- **插件状态**：每个工程进程一份，`pending`（登记后未换令牌）、`connected`、`notLoaded`（30 秒没换令牌，或事件流断开超过 30 秒；重新连上恢复 `connected`）、`disabled`（宿主没有模型桥或管理连接）。状态与路由摘要随 `acp.session.updated` 的 `router` 推给该进程的所有会话。
- **预设对齐与完全访问**：新建与续接后至多等 3 秒插件就绪，再按 §4.6 对齐一次：有记住的预设就切到它；没有而会话处在完全访问时切回 `workspace-write`（若用户自定义预设表不含 `workspace-write` 则回退至插件上报的非完全访问默认预设）。完全访问只由主人在当前会话亲手开启，不写进设置（`dsh` 不使用 `fullAccess` 设置项），重新打开会话后回到记住的预设，从不自动开启（DS-C6）。§4.6「在会话里提示一行」没有做：会话消息只有用户与助手两种角色，现在只体现在盾牌变化上。

### 12.2 插件与模型桥

- **目录字段**：覆盖层初始目录与 SSE 推送统一用 `rev`。
- **重试**：插件给 Coda 路由的重试策略是 `maxRetries: 0`，`dsh` 不再重试。模型桥在还没写出任何分片时，对上游 `429` / `502` / `503` 重试 2 次（间隔 1 秒、2 秒）。
- **并发**：每个令牌 4 路生成；超出时排队至多 30 秒（队列 8 个），仍拿不到名额才返回 `429`。§5.5 写的是直接 `429`，改为排队是因为 `dsh` 子代理并发时直接失败体验差。
- **响应头与保活**：生成请求最多等 30 秒首个分片再发响应头，让快速失败仍带 HTTP 状态码；之后每 15 秒写一个空行保活。插件所用 undici 的头部与空闲超时是 300 秒，插件改不了。
- **回放状态未实现**：§5.6 的 `replayState` 往返没有做。内核传输层的签名思考与推理项是私有状态，取不出也塞不回，要改须动 `codacli`。模型桥改为按（登记、`dsh` 会话、模型）复用同一个 `BoundModel`：同一进程内的工具续接保留签名；`dsh` 进程重启后丢失，与 Coda 自己的对话一致。
- **路径替换关闭**：模型桥传给内核的工作区为空，关闭 `{workspace}` 路径替换，避免改写 `dsh` 工具结果里的真实路径。
- **目录刷新时机**：账号与自定义供应商没有变更通知，所以 §5.4 的「登录、退出、增删供应商时重算」改为以下时机：
  - 登记时与 `models/refresh`（打开模型弹层）。
  - 每次发提示词前。
  - 插件在线时每 20 秒轮询一次。
  - 请求的模型不在目录里时就地重算一次。

  变化最迟约 20 秒加账号模型 30 秒缓存后可见。目录有变化才升修订号推送；只有「没有模型的原因」变化时只通知中枢，不升修订号。
- **用量来源**：经 `BoundModel` 记入用量账本，但账本没有来源字段，暂显示供应商名，不是 §5.8 的「Harness · DeepSeek Harness」。
- **模型已下架的旧会话**：插件对目录里从没见过的 Coda 路由模型按模型 ID 显示并声明全部思考档位，设过强度的会话也能续接；之后的请求由模型桥以 `403 MODEL_UNSUPPORTED` 拒绝，中栏标出「不可用，请重选」并禁用发送。

### 12.3 中栏前端

- **排队**：不支持 Steering 时，回合中发送进入排队，可撤回或删除，回合结束按序自动发出。主人停止、排队回合出错或自动发送失败时暂停，排队条上可「立即发送」。
- **前端推断**：以下两项现在由前端推断，宜改由后端给明确标记：
  - 所选模型已不在 Coda 目录。
  - 未登录 DeepSeek 时，官方组只剩 `dsh` 兜底塞入的当前项。这一项硬编码了路由 id `deepseek-official`。
- **记住模型**：按工程目录记住模型与思考强度，`localStorage` 键 `coda.harness.dsh.model:<目录>`。新会话建好后先切模型再切强度，然后发首条提示词。

### 12.4 验证（Linux）

全部在仓库外的临时测试件里进行：只有回环网络的命名空间、一次性 `DSH_HOME`、本地桩充当上游，不调用真实模型、不登录、不碰用户的 `~/.dsh`。覆盖模型路由插件（真实 `dsh` 加模拟模型桥，rc.5 与 rc.4）、`dsh` 供应商与历史投影、模型桥（本地 OpenAI 兼容与 Anthropic 兼容桩，含签名思考回传、重试与错误文案）、中枢接线（覆盖层、插件状态、权限预设、`models/refresh`、回合中 `409`、续接与预设对齐、三种降级），以及模拟后端加无头 Chromium 的中栏浅深色走查；均通过。静态检查含 Linux 与 `x86_64-pc-windows-gnu` 交叉 `cargo clippy`、前端包 `typecheck` 与 `validate:inventory`。

### 12.5 尚未覆盖

- **平台**：macOS 与 Windows 未实测；Windows 的 `dsh.cmd` 垫片解析只做过交叉编译检查。
- **账号模型**：账号模型路由只验证了未登录时的状态与拒绝，真实账号小额验证需维护者授权。
- **供应商与模型**：没测带 API Key 的自定义供应商（本机钥匙串）和真正支持图片的模型。
- **流内过载**：Anthropic 流内的 `overloaded_error` 只能映射成通用的「模型调用失败」，内核没把错误类型传出来；HTTP `529` 的文案是明确的。
- **界面**：只用模拟后端走查过，未在真实桌面上实机走查；`skill`、`read_image`、`workflow` 等少用的 `dsh` 工具行仍显示「工具调用」。

### 12.6 实时预览与默认思考强度

要解决的问题：`dsh` 内核「不流式」「看不到思考与执行过程」。原因有两个：

- **整段到达**：ACP 只在一步定稿后整段发出思考与正文，长回复要等这一步结束才出字。
- **默认不思考**：Coda 目录没给模型声明 `defaultEffort`，强度停在空值「默认」，模型桥收到的请求不带思考参数，Claude 等模型根本不思考。

做法：

- **插件转述**：模型路由插件订阅 `dsh` 进程内的 `agent/assistant-stream`（`0.2.2-rc.4` 与 `rc.5` 都有），跳过子代理会话，把 `text-delta`、`reasoning-delta`、`tool-call-delta` 映射为正文、思考与工具块，同一块相邻的增量合并，约每 50 毫秒一批 `POST /dsh/v1/live`（生成结束帧立即发）。
  - 尝试号加本实例随机前缀：`dsh` 重启后从头计数，也不会和旧分片混淆。
  - 结束帧带 ACP 定稿消息的 ID：插件从 `session/event` 的 `assistant/message` 记下「序号 → 消息 ID」。
  - 某批没送到，这次生成的后续增量不再发，保证 Coda 收到的总是前缀；积压超过 4M 字符时同样停发。
  - 监听器只排队，绝不抛错，也不写 stdout。
- **模型桥**：`/dsh/v1/live` 只做形状与长度校验（ID 1–200 字符，一批至多 512 条，请求体上限 1 MiB），坏条目跳过，整批作为 `DshPluginEvent::Live` 交给中枢，回 `204`。内容不记日志。
- **中枢对账**（`crates/codaHarness/src/acp/live.rs`）：每个会话一条「还没定稿的尾巴」。
  - 只接受来自该会话所在进程登记号的分片；回放与载入中的会话忽略。
  - 发给页面的尝试标识是中枢自己生成的随机值，不外发插件的尝试号。
  - ACP 定稿到达时按消息 ID 认领尾巴（插件还没报 ID 时看首块是否吻合）：
    - 与实时块一致：原地转正（`acp.live.commit`），不再下发 `acp.turn.thinking` / `acp.turn.text`。
    - 实时只到了一部分（这批还在路上）：转正后只补差的后缀。
    - 对不上：撤回（`acp.live.drop`），定稿照常下发。
  - 撤回剩余实时块的时机：
    - 这条消息之后来了工具调用、用量或计划更新。
    - 定稿工具调用的 ID 与实时工具块相同，或定稿工具调用先到、实时工具分片后到。只含工具调用的一步没有可对账的正文，靠这一条认出已定稿。
    - 生成作废（重试或失败）、新一次生成开始、回合结束、进程退出。
  - 会话快照（`AcpSessionDetail.live`）带还没定稿的实时块：生成途中打开会话也能接上。
- **前端**（`packages/harness/src/acp/acpLive.ts`）：实时块是带 `live` 标记的消息部件，总排在最后一条助手消息末尾；正式内容插在实时块之前。
  - 实时思考行显示「正在思考」。
  - 实时工具行按「运行中」显示，参数还不完整时只取已写完的短字段（路径、命令等）。
  - 实时增量计入 TPS；工具参数已逐段计入时，不再按定稿参数估算一次。
- **默认思考强度**：模型桥目录给有档位的模型声明 `defaultReasoning`（有 `medium` 取 `medium`，否则取不含 `off` 的中间一档），插件据此设 `defaultEffort`。没选过强度的会话从「默认」变成这一档，请求里带上思考参数；主人选过的强度照旧按工程记住。

限制：

- **Coda 路由的工具参数整段到达**：模型桥用的内核传输层只透出思考与正文增量，工具调用要等完整结果才写出，所以 Coda 模型生成长参数（写大文件）时没有逐段预览，只在进度行显示阶段。`dsh` 自带供应商的工具参数是逐段的，插件照常转述。
- **依赖非公开事件**：`agent/assistant-stream` 是 `dsh` 进程内事件，不在 ACP 里。它变了或插件没加载时，退回整段到达，其余功能不受影响。每次把新的 `dsh` 版本加入支持表时都要复测。
- **只是预览**：定稿始终以 ACP 为准，日志投影与重新打开的会话里只有定稿内容。

验证：Linux 上用真实 `dsh` `0.2.2-rc.5`、正式插件与真实模型桥经中枢跑端到端（逐字预览、原地转正与补后缀、生成途中打开会话、只含工具调用的步、中途断开撤回、默认强度带 `reasoning_effort=medium`），插件与中枢原有场景回归，模拟后端加无头 Chromium 走查实时行的转正与撤回，均通过；macOS / Windows 与真实桌面待 DS4。
