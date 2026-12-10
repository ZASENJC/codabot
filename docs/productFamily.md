# Coda 产品系列与模块架构

> 状态（2026-12-09，第三版：D1–D15 已定）：第 1–6 节是现行的产品分类与代码归属规则，新代码按此放置；其中标为“目标”的内容尚未实现，按第 7 节的阶段推进，每个阶段都写明开工条件，进度以第 7 节状态表为准。当前快照：M0–M4、M7、S0、W0、H0、A0、T0、N0 已完成，N1（N1a–N1d 桌面内置模块 MVP）、宿主机桌面远控 RD1a/RD1b、分层记忆 M4a/M4b、`subagentFork` F1、`sessionGoal` G1–G2、受控浏览器 B1+B2 与 B4、Android 卡牌舞台 MVP（MA1/MA2 本机真机修复）均已合入 `dev`（N2 按需签名包与 `"news"` 工具组待做），M5 底座已完成（首次 `npm publish` 暂不执行）；Harness 远程 VPS 侧边栏 H1a-1～H3、远程工具包 T1–T4（首轮实机验收发现的 7 项缺陷已修复，待复验）、远程联调 L1–L4（含 `L-D13`）、远程终端会话视图 TV0–TV5（含 `TV-D14`～`TV-D17`）、会话指令（`869d4384`）与外部 ACP 内核 A1–A3（含 `A-D12` 完全访问与按工程目录隔离 `ConnPool`）均已合入 `dev` 并默认开放；M6 独立 App 发布验收待用户同意。各立项后续分期详见 [`docMap.md`](./docMap.md)。与 [`AGENTS.md`](../AGENTS.md) 冲突时以 `AGENTS.md` 为准；“现状”与源码不一致时以源码为准并更正本文。

## 1. 产品系列

Coda 是一个产品系列，以 **Coda Bot** 为主体，连接系列内的所有产品。

- **Coda Harness**、**Coda for Work**、**Coda for Science** 都有两种安装形态：独立桌面 App，或作为模块包装进 Coda Bot（D8）。Coda Harness 另有终端 CLI 形态。
- **codacli** 是系列共用的 Agent 内核，不再单列为产品（D12）。内核名保留 codacli，仓库仍是 NoHumanCode；它的终端程序就是 Coda Harness 的 CLI 形态。
- 客户端的后端与内核尽量用原生 Rust 实现（D13，见 3.3）。

| 产品 | 产品 ID | 定位 | 平台与形态 | 关闭／删除 |
| --- | --- | --- | --- | --- |
| **Coda Bot**（codabot） | `bot` | 主体：全平台个人 Agent（Coda 对话）、账号、设置、插件、记忆、设备互联与接力、模块管理；连接系列内的所有产品 | 桌面与移动端；宿主本身 | 不能关闭或删除 |
| **Coda Harness** | `harness` | 面向专业开发者的编程 Agent，界面与易用性同时照顾 vibe coding 用户；经 ACP 内核接入本机 DeepSeek Harness，旧 DSH 兼容层不恢复（D11） | 仅桌面：Coda Bot 模块、独立 App、终端 CLI | 作为模块可关可删 |
| **Coda for Work** | `work` | 工作台画布、工作管理与 workspace，面向专业用户与协作任务用户；协作先限定为单人跨设备（D10） | 仅桌面：Coda Bot 模块、独立 App | 作为模块可关可删 |
| **Coda for Science** | `science` | 面向科研工作者；范围由单独立项确定（D9） | 仅桌面：Coda Bot 模块、独立 App | 作为模块可关可删 |
| **Coda News** | `news` | 面向 AI 编程间隙的科技/AI 资讯、早晚报刊物与 Harness 脉搏守望伴侣（`N-D1`～`N-D12`） | 仅桌面：N1 为 Coda Bot 桌面内置模块（`/news` 与全局伴随抽屉），不进线上 Web、移动端与独立 App | N1 支持「设置 → 模块」开关隐藏；N2 补齐按需下载签名包与删除 |

接力中继、线上 Web 后端、官网、统计、反馈与资讯聚合等服务端（`apps/relay`、`apps/lite`、`apps/site`、`apps/telemetry`、`apps/feedback`、`apps/news`）服务整个系列，不属于任何一个产品。`AGENTS.md` 按部署单元划分，本文按客户端产品划分，两者互不替代。

## 2. 总体结构

```mermaid
flowchart TB
  subgraph shared["共用 Rust 核心"]
    codaCore["codaCore<br/>网关 · 数据目录 · 钥匙串与账号 · 更新验签 · lease · 接力"]
    runtime["codaRuntime<br/>回合 · 工具注册与审查 · MCP · 工作区文件"]
    kernel["codaKernel<br/>链接 codacli 内核"]
    pluginHost["codaPluginHost<br/>QuickJS：packages/bot 与插件"]
  end
  subgraph backends["产品后端（Rust）"]
    workBackend["Work"]
    harnessBackend["Harness"]
    scienceBackend["Science"]
  end
  bot["Coda Bot App<br/>一级入口 Coda · Work · Harness · Science<br/>链接全部产品后端，产品前端按需下载"]
  appHarness["Coda Harness App"]
  appWork["Coda for Work App"]
  appScience["Coda for Science App"]
  cli["Harness CLI 形态<br/>codacli 终端程序（NoHumanCode）"]

  bot --> shared
  bot --> backends
  appHarness --> shared
  appHarness --> harnessBackend
  appWork --> shared
  appWork --> workBackend
  appScience --> shared
  appScience --> scienceBackend
  cli -. 同一内核 .- kernel

  classDef base fill:#EFF6FF,stroke:#3B82F6,color:#1E3A8A
  classDef module fill:#F0FDFA,stroke:#14B8A6,color:#134E4A
  classDef core fill:#F5F3FF,stroke:#8B5CF6,color:#4C1D95
  class bot base
  class appHarness,appWork,appScience,workBackend,harnessBackend,scienceBackend module
  class codaCore,runtime,kernel,pluginHost,cli core
```

上图是目标形态。现状：桌面与 Android 均已全面收敛为单 Rust 宿主（旧 Bun `apps/desktop/server` 已退役），产品后端已拆分为 `crates/codaWork`（`coda-work`）、`crates/codaHarness`（`coda-harness`）、`crates/codaScience`（`coda-science`）与 `crates/codaNews`（`coda-news`）并由 `crates/codaRuntime` 按构建档特性组装（3.3 第 2 条、7.6）；Coda for Science 已落地 `@coda/science` 前端包、`crates/codaScience` 可选原生后端（`science` feature）、10 个工具（含 `scienceOcrWorkflow` 与 `scienceManuscript`）的宿主/MCP 统一注册与 `TurnApproval`/`reviewToolCall()` 审查闭环、绘图环境隔离以及 macOS arm64 独立桌面 App 本机共存验证（见 [`scienceDesign.md`](./scienceDesign.md)），线上付费多模态模型生成与 Windows/Linux 独立安装包编译验收待推进（三平台独立 App 对外发布归属 S3）；Coda News 已随 `v0.2.1` 合入 `dev` 并落地 `@coda/news` 前端包、`crates/codaNews` 原生引擎（`news` feature）与 `apps/news` 云端聚合 Worker（N1 Coda Bot 桌面内置模块 MVP，详见 [`newsDesign.md`](./newsDesign.md)）；Coda for Work 与 Coda Harness 独立桌面 App 待后续分别单独立项开发。

## 3. 模块与独立 App 规则

### 3.1 模块（装进 Coda Bot）

本节的“模块”指装进 Coda Bot 的 Work、Harness、Science 与 News（其中 News 在 N1 阶段作为 Coda Bot 桌面内置模块提供，N2 补齐按需下载签名包与删除）。

1. **后端常驻、前端下载。** 模块的后端能力一律链接进 Coda Bot 宿主并常驻，Coda 与对外 MCP 同样在用，不随模块删除。可下载、可删除的只有前端签名包。DSH 移除后（D11）不再有外部模块进程。
2. **一级入口。** 一级入口由 Coda 加上已安装且启用的模块组成，顺序固定为 Coda → Work → Harness → Science → News（`packages/contracts/src/productModules.ts` 的 `productModuleOrder` 为 `["work", "harness", "science", "news"]`）。模块不可用时，它的入口和路由都不出现，路由守卫回到 `/coda`。各端的入口：
   - 手机端只有 Coda。
   - 线上 Web 只留 Coda（Coda Cloud 与跨端接力入口）；Work、Harness、Science 与 News 均不进线上 Web（D7、D10，见 7.7）。
   - 接力页面按桌面的 `hostCapabilities` 决定。
3. **关闭与删除。** 统一沿用 Work 已实现的做法（见 [`packages/workbench/readme.md`](../packages/workbench/readme.md)“签名包、下载与删除”“开关与现状”）：
   - **关闭**只管界面：隐藏入口，已下载的部分仍可被 Coda 在后台使用。关闭前，按该模块的离开守卫保存并释放占用。
   - **删除**会删掉前端包，留下 `removed` 标记，之后不再自动下载；工程、会话、设置与模块数据保留。删除后，依赖该模块的 Coda 工具与 MCP 工具停用，提示词也不再提及。
   - 每个模块有两个门控状态：已安装（服务端 `isXInstalled()`、前端 `xInstalled`），以及可用（已安装且开关开启：`isXAvailable()`、`xAvailable`）。
4. **单一信任根。** 下载的模块包与 Coda 同版本，用桌面更新的同一把 Ed25519 密钥签名。签名 payload 用 `kind` 区分（已有 `workbench`、`harness`、`science`，契约已预留 `news` 对应 `newsHostVersion = 1`，N2 补齐签名包下载链路），不同模块的签名不能互相冒用。不另建信任根，不放宽验签。每个模块有自己的宿主接口版本号，接口不兼容时加一。
5. **模块之间不互相导入。** 前端模块包只依赖宿主注入的接口（Work 是 `WorkbenchHost`、Harness 是 `HarnessHost`、Science 是 `ScienceHost`、News 是 `NewsHost`），不导入 `apps/*`，也不导入其他模块包。模块之间的联动（如在 Work 工作区里打开 Harness，从 Coda / Science 打开目标工作区，或从 News 跳转目标会话并预填只读调研草稿）由宿主转接，任一方不可用时，联动入口隐藏。
6. **一份能力实现。** 模块对外提供的能力仍按 `AGENTS.md`“工具化与 MCP”做成工具，由 Coda、内置 Agent 与对外 MCP 共用，不另建 Coda 专用或 MCP 专用实现。
7. **不做成模块的部分。** 以下部分都不可关闭或删除：宿主、Coda 对话、账号、设置、插件、记忆、接力，以及 codacli 内核。

### 3.2 独立 App（D8）

1. **同一套源码，按构建档组装。** 独立 App 与 Coda Bot 共用 Tauri 外壳源码与第 2 节的共用 Rust 核心，按构建档选择链接的产品后端与打包的前端：Coda Bot 链接全部产品后端，产品前端按需下载；独立 App 只链接本产品的后端，本产品前端随包打包。不为独立 App 另写宿主、账号、工具审查或更新实现。
2. **共用能力。** 账号登录（同一 SSO，沿用三租户规则）、模型网关与离线自定义供应商、工具注册与 `reviewToolCall()` 审查、对外 MCP、插件与更新，都与 Coda Bot 是同一份实现。Coda Bot 独有的能力（Coda 对话与人设、记忆、社交插件、Bot 协作与例行任务）缺省不进独立 App，需要时由该产品立项决定。
3. **身份与数据。** 每个 App 有自己的应用名、bundle ID、图标与数据目录（位置规则同 `AGENTS.md`“模块边界 · 文件、数据与凭据”中的数据目录条，即 `coda_core::storage::DataRoots::resolve`），设置、会话与凭据各自独立，各自登录。Coda Bot 沿用现有的应用名、bundle ID `local.coda.desktop`、签名与安装位置；独立 App 的 bundle ID 在 7.6 确定，发布后不改。
4. **同机共存。** 同一台机器可以同时装 Coda Bot 与独立 App，二者可能打开同一个工程文件夹（工程身份仍是 `.coda.json`）。`coda_core::lease::Leases` 已对含 `.coda.json` 的工程目录经 `.coda/lease.{lock,json}` 跨进程与跨 App 互斥（M6A）；他端接管仍须用户确认。
5. **更新。** 独立 App 使用同一把更新密钥，签名内容须绑定 App 身份，不同 App 的更新包不能互相冒用。独立 App 使用带产品段的前缀 `stable-<product>-<平台>-<架构>-tauri-*`，由 `coda_core::update::AppTarget` 绑定 App 身份验签；Coda Bot 的现有前缀（`<channel>-<平台>-<架构>-tauri-*`）与清单不变。版本号沿用仓库统一版本。
6. **平台。** 独立 App 只有桌面版（Windows x64、macOS arm64、Linux x64）。
7. **不互相调用源码。** 独立 App 与 Coda Bot 是两个进程，不互相导入，也不直连对方的私有通道；需要联动时只经对外 MCP 等公开接口。

### 3.3 Rust 优先（D13 及 R0 深化）

1. 客户端各产品的后端、内核与**内置工具**统一用原生 Rust 实现（客户端遗留 `apps/desktop/server` 已退役，不得恢复）。新增客户端能力与内置工具的后端一律直接写在 Rust crate（`crates/codaRuntime::builtinTools` 等，严禁在 `packages/tools/*` 新建 TS 工具包），内置工具附带的 `.vue` 卡片与设置面板放 `apps/desktop/web` 按需懒加载；原 15 个 `packages/tools/*` 内置包已按 [`nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)（R1–R3）迁入原生 Rust 并退役，现有 17 个原生内置工具组；客户端构建发版脚本待按 R4–R5 迁入 `crates/codaTask`（`cargo xtask`，尚未创建）。
2. 产品后端拆成可单独链接的 Rust crate（目录命名按 `AGENTS.md`，如 `crates/codaWork`、`crates/codaHarness`、`crates/codaScience`），这是独立 App 只链接本产品后端的前提。
3. 例外仅限两类：宿主无关的纯策略 TS（`packages/bot` 的提示词与 `reviewToolCall()`，构建期经 `oxc` 内嵌）与**用户自定义/第三方 v2 工具插件**（`.tool.js`）在 `codaPluginHost` 的 QuickJS 中运行；界面仍是 Vue。
4. 客户端与独立 App 运行时不打包 Bun，客户端编译、构建与打包发布工具链同步按 R1–R5 去 Bun 化。
5. 云端服务端与边缘 Worker（`apps/lite`、`apps/relay`、`apps/site`、`apps/workspace` 等）暂不纳入本条（D15），继续使用 Bun/TS。

## 4. 各产品的现状与目标

### 4.1 Coda Bot

- **现状**：
  - Coda（`/coda`）、Work（`/work`、`/workbench`、`/workspace`）、Harness（`/harness`）、Science（`/science`）与 News（`/news`）通过左侧垂直居中竖向一级入口胶囊（`modeSwitch.vue`）按路由切换（`apps/desktop/web/src/lib/appMode.ts`）。
  - 首次启动直接落在 Coda，本机设备另有一次性的设置引导（`components/setupGuide/`，介绍各入口并记在设置 `setupGuideDone`）；设备互联、接力、线上 Web 与手机不出现引导。
  - 「设置 → 模块」（`components/settings/panels/modules.vue`）按产品模块注册表管理 Coda for Work、Coda Harness、Coda for Science 模块包的下载、开关与删除，以及 Coda News 的开关（N1 为内置开关，关闭后同时隐藏 `/news` 入口与全局伴随抽屉）；DSH 及 `/api/modules/*` 已随 M2 彻底移除。
- **目标**：
  - 随着 Science 后端整合完成全链路文献推送、知识库入库与异构多模型圆桌联调（S1）。

### 4.2 codacli 内核

- **仓库**：[Waitforw1nd/NoHumanCode](https://github.com/Waitforw1nd/NoHumanCode)（D1），内核名 codacli。原先的产品名 Coda CLI 不再使用，终端程序归入 Coda Harness（D12）。以下按该仓库 2026-11-18 的项目地图整理：
  - Rust 2024，主包与二进制都叫 `coda`，共享协议包是 `coda-protocol`。
  - 底座是 `Engine`（工具循环与调度）和 `Store`（SQLite）。
  - 有两条执行链：进程内 CLI（`coda init`、`coda chat`、`coda ask`），以及本机 HTTP/SSE 宿主（`coda serve`）。
  - 自带 OpenAI、Anthropic、Gemini 原生流式，以及工具审批、检查点恢复与 MCP。
  - 目前以 Windows 为主（DPAPI 凭据、`build.ps1`），图形界面在它的第二阶段。
- **两种形态**（D4、D12）：
  - **在 Coda Bot 与独立 App 里**：底层内核，深度融合进宿主、接替 pi 的位置。Coda 对话、Work 画布浮窗 Agent、团队与 Harness 的内置 harness 都用它。没有一级入口，不可关闭或删除。
  - **终端程序**：Coda Harness 的 CLI 形态，用户在终端直接调用，不经 Coda Bot 安装或管理。分发见 7.5。
- **融合方式**（D2，Tauri 桌面 M3 接线）：

| 职责 | 归属 |
| --- | --- |
| 模型循环、工具调度、上下文压缩、流式事件、取消 | codacli `Engine` |
| 模型路由与凭据 | Coda 宿主：在线走 SSO 网关（令牌由 Rust 注入，见 `crates/codaCore`），离线按 `customProviderId` 路由；不用 codacli 自带的凭据与路由 |
| 工具注册与审查 | Coda 宿主：`crates/codaRuntime/src/registry/tools.rs`（`ToolCatalog`）注册，`packages/bot` 的 `reviewToolCall()` 审查；codacli 的 `[y/n/a]` 审批在 Coda Bot 内由宿主审查代替，不能放宽 |
| 会话存储 | Coda v2 JSONL，存在工作区里（随工程与 `~/.coda` 走，接力可读）；终端程序保留自己的 SQLite |
| 身份、人设、权限模式、记忆、外部 MCP 客户端 | Coda 宿主（`packages/bot`、`crates/codaRuntime`；原 `apps/desktop/server` 已退役），M3 不迁移 |

  - **进程内链接**：Tauri 主进程以 Cargo 依赖（固定提交）链入 `coda` 库与 `coda-protocol`，不通过子进程或 `coda serve` 的 HTTP 接口。Android 同样链入。
  - **两侧边界仍是 C3 v2**：`@coda/agent-kernel`、`@coda/contracts` 的 `kernelEvent` 与 `sessionFile`。
  - **Rust 侧适配**：`crates/codaKernel` 改为适配层，保留 E1 的会话 codec 与 E2 的宿主接口（`ModelGateway` 预检、`ToolHost` 审查与执行、`abort` 语义），把 E2 自带的模型循环换成 codacli 的 `Engine`。
  - **已完成的 codacli 前置能力**：
    - 可嵌入的库接口：模型传输、工具宿主回调（审查与执行）、会话存储都可以由宿主替换。
    - 在 Windows x64、macOS arm64、Linux x64、Android arm64 上能编译运行。
    - 在 Coda Bot 内不依赖 DPAPI，凭据统一由 `codaCore` 存入系统钥匙串。
- **现状**：
  - Tauri 桌面统一使用 codacli，开发者设置显示内核状态并支持批量转换。旧会话在首次续写前校验并转换为 Coda v2，无法无损转换时只读。桌面开发入口同样使用 Rust 宿主。Android 本机运行单 Rust 宿主纯对话（`Platform::Phone`），也可连接电脑使用。
  - `@earendil-works/pi-*` 只剩线上 Lite 的 `apps/lite/server/src/utils/cloud/piAi.ts` 引用（2026-12-07 核对）。
- **目标**：已在 N0a 完成，默认启用 codacli 并移除 pi（第 7 节 M3、M4）。

### 4.3 Coda for Work

- **现状**：`@coda/workbench`（`workbenchHostVersion = 8`）已做到后端常驻、前端按需下载签名包、可开关、可删除，包内只留 Work 本身（`/work` 首页、`/workbench` 画布与文件面板、`/workspace` 协作空间；原全局素材库已于 2026-12-08 移除，由按工程的「库」取代）；原暂留的 Harness 页面与 DSH 兼容已随 M2 拆出/移除；工作区顶部的「Harness」覆盖层曾经宿主 `embeddedHarness` 转接 `@coda/harness`，2026-12-08 起移除，画布工作台内只保留 Coda Bot 浮窗一个 Agent 入口。线上 Web 打包与冗余中继已随 M7 移除。
- **目标**：
  - 仅桌面：线上 Web 不再提供 Work（D10，7.7 已完成）。
  - 单人跨设备画布与团队协作空间双轨演进：现有本地画布工程（`.coda.json`）继续沿用单端独占租约与跨端接力（[`crossDeviceHandoff.md`](./crossDeviceHandoff.md)）；**团队协作空间（Workspace）**已落地 W1 宿主与前端底座（详见 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md) 与 [`workspaceMcpGuide.md`](./workspaceMcpGuide.md)），包含 `/work`（首页）、`/workbench`（画布）、`/workspace`（协作空间）路由正名、离线 SQLite + 自建 `apps/workspace` Cloudflare Worker（D1 + 可选 R2）双形态、版本锁异步协同、强制审稿箱 + Secret Scanner、双通道同构 MCP（`coda_ws_agent_` 令牌与 `coda://workspace/ops-kb-skill`）以及 Coda Bot `workspaceDeployer` 安全部署引导（53 条业务 + 6 条工具包管理 `/api/workspace/*` 原生路由与 `"workspace"` 35 工具组；工具包开放给 codacli、ACP 内核与本机 / 远端 MCP，见 [`workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md)）。
  - 独立 App：Coda for Work 共用构建档与 `coda-work` 底座已在 M6 就绪，产品本身待后续单独立项开发（7.6）。

### 4.4 Coda Harness

- **现状**：
  - 独立前端包 `packages/harness`（`@coda/harness`，`harnessHostVersion = 6`，签名 `kind: "harness"`）已拆出并升级为三栏式编程工作台（左栏多工程与历史会话、中栏对话与可点击分支切换、顶栏 Coda / Antigravity / 远程 Claude Code 切换与会话斜线指令、右栏文件预览编辑 / Git Diff 与分支切换 `/api/harness/git/{status,diff,branches,checkout}` / 工程记忆，以及独立顶栏的远程面：终端与远端文件），通过 `HarnessHost` 与宿主转接（`apps/desktop/web/src/lib/harness.ts`）加载，路由为主路由 `/harness`（保留 `/module/*` 重定向）；桌面正式构建不打包 `@coda/harness`，按需下载验签后提供，线上 Web 绝不打包也不提供。
  - DSH 兼容层与 `/api/modules/*`、`ModuleRuntime` 已随 M2 退役，不得恢复；harness 统一使用基于 codacli 的内置能力。
  - 终端 CLI 形态（`coda`）已随 M5 接入统一发布链路并支持组装 npm 包目录（首次 `npm publish` 暂不执行）。
  - 远程 VPS 侧边栏 H1a-1～H3、远程工具包 T1–T4、远程联调 L1–L4（含 `L-D13`）与远程终端会话视图 TV0–TV5（含 `TV-D14`～`TV-D17`）均已合入 `dev`（`crates/codaHarness/src/remote/`、`packages/harness/src/{remote,cc,rows}/`；`/api/harness/remote/*` 93 条已实现，82 条登记于 `frontendApi.json`，系统钥匙串 `harnessSsh` 凭据作用域，可选远端助手 `crates/codaHarness/agent`）；原生工具组 `harnessRemote` 现有 24 个 `vps*` 工具，另经作用域授权开放给 agy 会话与主人签发的对外 MCP 客户端（见 [`harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md)）。2026-12-07 首轮 macOS / Windows 实机验收发现的 7 项缺陷已在 `dev` 修复、待复验；远程侧边栏前端入口已移除预览开关并默认开放。
  - 行为细节见 [`moduleBoundaries.md`](./moduleBoundaries.md)“独立 Harness 模块”。
- **目标**：
  - 定位：面向专业开发者的编程 Agent，界面与易用性同时照顾 vibe coding 用户（D11）。
  - 三种形态：Coda Bot 模块（已完成 M2）、独立 App Coda Harness（共用构建档与 `coda-harness` 底座已在 M6 就绪，产品本身待后续单独立项开发，7.6）、终端 CLI（codacli 终端程序，7.5）。
  - 远程 VPS 侧边栏与本地工作树镜像（H1a-1～H3 已合入 `dev`、待实机验收，详见 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md) 与 7.11）：在侧边栏提供纯 Rust SSH 真实 TUI（运行远端 Claude Code / Codex，文件与截图可直接拖入远端 TUI；人机同控：真人直接操作，或经授权交给本地 Harness 接管并随时立即收回，Harness 只经远端 CLI 的原生交互 TUI 操控它，不做无头委派）、零驱动工作树镜像同步（不做 OS 级挂盘；支持本机快速构建安装测试、文件栏拖进拖出与本地 Harness 接力开发）以及严格单向隔离边界（禁止远端触碰本机环境，同步内容在本机执行前经主人确认）。
  - 外部 ACP 内核接入（A1–A3 与 `A-D12`、`A-D13` 已合入 `dev`，前端已移除预览开关并按本机 `agy` 探测结果默认开放，详见 [`harnessAcpDesign.md`](./harnessAcpDesign.md) 与 7.12）：仅限桌面端 Harness 会话面板，在顶栏支持切换 `codacli`、官方 `agy acp`（按工程目录隔离 `ConnPool`）或远程 Claude Code，遵循官方合规红线（未修改官方运行程序与公开参数白名单、如实申报 `clientInfo`、凭据零接触、禁止用作底层模型代理、严格本机单人可用），使用 `agy` 原生工具，经 ACP `mcpServers` 注入远程工具包（`A-D11`）与协作空间工具包（`workspaceToolkit`），左栏多内核会话合流显示。
  - 本机 DeepSeek Harness 内核（DS1–DS3 已在立项分支实现，待三端实机验收，详见 [`harnessDshDesign.md`](./harnessDshDesign.md) 与 7.14）：ACP 接入按供应商各建一个中枢，顶栏切换条增加 DeepSeek 段，只启动用户自行安装、未修改且在支持版本表内的 `dsh --profile acp`；`dsh` 用自己的原生工具与权限预设，Coda 只读它的会话日志用于展示历史；经内嵌的「Coda 模型路由」插件与宿主本机模型桥使用 Coda 账号模型与自定义模型，凭据与协议转换只在 Rust。
  - 不进线上 Web（D7，已落实）。

### 4.5 Coda for Science

- **现状**：`@coda/contracts/desktop`（`scienceHostVersion = 5`、`scienceReleasePayload`）、前端包 `packages/science`（`@coda/science`）、`crates/codaScience` 可选原生后端（`science` feature）、桌面宿主三态按需加载（`apps/desktop/web/src/lib/science*.ts`、`/science` 路由、设置模块页与 `openInScience` 卡片跳入）、`@coda/bot` 的 `scienceTools` / `"science"` 折叠工具组 / 10 工具（含 `scienceOcrWorkflow` 与 `scienceManuscript`）宿主与 MCP 统一注册及 `TurnApproval`/`reviewToolCall()` 审查闭环、`literatureScout`（「文献情报员」）预设、绘图可信解释器与缓存隔离、`packScience.ts` 签名发布链路，以及 macOS arm64 独立桌面 App（`local.coda.science`）本机共存验证均已落地；线上付费多模态模型生成与 Windows/Linux 独立安装包编译验收待推进（三平台独立 App 对外发布归属 S3，详见 [`scienceDesign.md`](./scienceDesign.md)）。
- **目标**（D9）：
  - 作为家族产品单独立项开发，仅桌面，两种安装形态同 3.2。
  - 产品形态以“强对话（异构多模型圆桌） + 本地透明知识库 + 强制论文独立工作区”为主（不做无工作区支持，无工作区对话统一在 Coda Bot 进行；不做 IDE 功能），先做 S1 MVP 再迭代（见 7.8 与 [`scienceDesign.md`](./scienceDesign.md)）。
  - 按 3.1–3.3 接入：前端包 `@coda/science`（签名 `kind: "science"`），后端为原生 Rust crate，能力按“工具化与 MCP”做成单一工具实现，在 Coda Bot 内经 `"science"` 折叠工具组按需展开。
  - 代码放在本仓库（D14）：前端包 `packages/science`，后端 crate `crates/codaScience`（Cargo 包 `coda-science`），沿用仓库统一版本与发布链路。

### 4.6 Coda News

- **现状**：已随 `v0.2.1` 合入 `dev` 并落地 N1（N1a–N1d）桌面内置模块 MVP（详见 [`newsDesign.md`](./newsDesign.md)）：
  - 共享契约 `@coda/contracts/news`（`productModules.news`、`newsHostVersion = 1` 与 17 条 `/api/news/*` 前端登记路由）；
  - 云端聚合 `apps/news`（Cloudflare Worker + D1 + Cron，零 `@coda/*` 依赖，含每日快模型熔断与确定性离线回退，合规精选 X 仅经 `/admin/x/ingest` 入库）；
  - 本机原生引擎 `crates/codaNews`（`<data>/news/news.db` SQLite WAL、离线镜像、本地 RSS/Atom/JSON Feed 与 OPML、`NewsOutbound` 防 SSRF、正文清洗与 `ModelAuthority` 三口吻伴读流缓存）及 `crates/codaRuntime/src/routes/news/`（含 `guard::strictLocalWith` 与 4 源只读 `agentPulse`）；
  - 独立前端模块包 `packages/news`（`@coda/news`，`/news` 三栏刊物台 + 全局右侧伴随抽屉 `Cmd/Ctrl+Shift+N`、早晚报进度与收尾卡、`agentPulseBar` 一键跳回 Coda / Harness / 远程终端、`askCoda` / `sendToHarness` 只预填不发送草稿与 `MemoryStore` 沉淀）与 `apps/desktop/web` 桌面内置宿主接线（`--mode web` 严格不打包）。
- **目标**：
  - N1 本地运行时联调冒烟与双平台实机点测；N2 补齐 Ed25519 按需下载签名包链路（`BundleKind::News`、`packNews.ts`、`lib/newsInstalled.ts`）、`@coda/bot` `"news"` 折叠工具组（对外 MCP 同构且标注 `untrusted`）及 `routine` 每日早晚报推送；N3 再评估跨设备同步、Android 轻量早晚报与独立 App 必要性。

## 5. 代码归属

| 归属 | 目录 | 说明 |
| --- | --- | --- |
| Coda Bot 宿主 | `apps/desktop/{shell,web,mobile,updateServer}`、`crates/{codaCore,codaHost,codaPluginHost,codaMobile,codaContracts,codaRuntime}` | 产品后端也在宿主中常驻（含 `builtinTools::{files,workspace}` 与 `/api/workspace/*` 等）；独立 App 共用同一外壳源码与这些 crate（3.2） |
| Coda Bot 本体与扩展 | `packages/{bot,toolScaffold,teams,teamScaffold,skills,host}` | 人设与权限审查、自定义工具插件、团队、技能、插件宿主契约（原 `packages/tools/*` 15 个内置工具已按 R1–R3 全量迁入 `crates/codaRuntime/src/builtinTools/`（原工作区文件工具已改名为 `"files"`）后整目录退役） |
| Coda for Work | `packages/workbench`（前端包）、`crates/codaWork`（后端引擎）、`apps/workspace`（自建 CF Worker 模板）、`packages/{nodes,nodeScaffold,nodeShared,ext,extScaffold}` | 宿主中的常驻部分：工作区文件接口、`crates/codaRuntime` 的工作台、协作空间（`routes/workspaceCollab/`、`builtinTools/workspace.rs`）与通用模块包路由（`routes/workbench.rs`）、前端 `lib/workbench.ts` 与 `lib/workbenchState.ts` |
| Coda Harness | `packages/harness`（前端包，含 `src/remote/` 远程侧边栏、`src/acp/` 外部 ACP 内核与 `src/cc/` 远程 Claude Code 界面）、`crates/codaHarness`（后端：`harnessSpec`、目录校验、`remote/` 远程 VPS 中枢与 `acp/` 外部 ACP 中枢）；CLI 形态在 NoHumanCode 仓库（由 `apps/desktop/shell/scripts/{cliRelease,packCli}.ts` 打包分发） | 宿主中的常驻部分：`/api/agent/*`（内置 Agent，Work 画布浮窗也用）、`crates/codaRuntime/src/routes/harnessRemote/`（`/api/harness/remote/*` 93 条已实现、82 条登记于 `frontendApi.json`，仅 `harness` feature）、`crates/codaRuntime/src/routes/harnessAcp/`（`/api/harness/acp/*` 共 16 条严格本机路由，仅 `harness` feature）、`crates/codaRuntime/src/routes/workbench.rs`（通用模块包分发）、前端 `lib/harness.ts` 与 `lib/harnessState.ts` |
| Coda for Science | `packages/science`（前端包）、`crates/codaScience`（后端，D14） | 宿主侧常驻接入：`lib/science.ts`、`lib/scienceState.ts`、`openScience.ts`、`crates/codaRuntime/src/routes/workbench.rs`（通用模块包分发）与 `@coda/bot` `"science"` 工具组 |
| Coda News | `packages/news`（前端包）、`crates/codaNews`（本机引擎）、`apps/news`（CF Worker 公开只读聚合） | 宿主侧常驻接入：`lib/news*.ts`、`components/news/newsDrawerHost.vue`、`components/bot/newsMark.vue`、`crates/codaRuntime/src/routes/news/`（17 条 `/api/news/*` 与只读 `agentPulse`）、`packages/contracts/src/news.ts` |
| codacli 内核 | [Waitforw1nd/NoHumanCode](https://github.com/Waitforw1nd/NoHumanCode) | 本仓库的接入面：`packages/agentKernel`、`@coda/contracts` 的 `kernelEvent` 与 `sessionFile`、`crates/codaKernel`（codacli `Engine` 嵌入适配层）、`crates/codaRuntime/src/history/legacy.rs`（旧 pi 格式转换） |
| 系列共用基础 | `packages/{contracts,serverKit,file,providers,media,music,musicServer,asr,ffmpeg,modelIcons,i18n,identity,tokens}` | 契约、文件、模型与媒体协议、通用身份与 OIDC、多语言与设计 Token |
| 系列共用服务端 | `apps/{lite,relay,site,telemetry,feedback,news}` | 不属于任何单一产品（`apps/news` 为公开只读科技/AI 聚合服务） |

新增代码先按上表判断归属。跨产品共用的放进“系列共用基础”或宿主，不放进某个模块包。内核能力在 NoHumanCode 仓库实现，本仓库只写适配，不在两处各写一份。新增后端按 3.3 优先写在 Rust。

## 6. 命名与标识

- **显示名**：产品全称为 Coda Bot、Coda Harness、Coda for Work、Coda for Science、Coda News；一级入口文案为 Coda、Work、Harness、Science、News（品牌名不翻译）。内核名为 codacli，终端命令沿用 NoHumanCode 的 `coda`。
- **产品 ID**：`bot`、`harness`、`work`、`science`、`news`。新代码、设置键、路由与签名 `kind` 都用这组 ID（`news` 在 N1 为桌面内置模块，N2 补齐签名包 `kind: "news"`）。`cli` 不再是产品 ID（D12），只作终端程序发布产物的签名 `kind`（7.5）。旧内核设置 `"pi" | "codacli"` 只作读写兼容。Work 前端标识沿用 `@coda/workbench`、`kind: "workbench"`、`settings.workbench.enabled`，路由已重构为 `/work`（首页）、`/workbench`（画布工作台）与 `/workspace`（协作空间），详见 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md) §2.1。
- **旧标识冲突**：下表的旧标识改名之前，不得与 Coda Harness 混用。

| 旧标识 | 实际指 | 处理 |
| --- | --- | --- |
| `appMode` 的 `"harness"`（本地存储 `coda.appMode`） | Coda for Work | M1 改为 `"work"`，读到旧值时迁移 |
| 设置 `botModeChoice`、`resetModeChoice()` | 首次分屏的选择 | M1 去掉分屏后不再使用，读到旧值时忽略 |
| 设置 `codaWork.harness`、`packages/workbench/src/codaWork.ts` | Harness 选择 | M2 移除 DSH 后只剩内置 harness，选择取消；读到旧键时忽略 |
| 工作区顶部切换里的「Work」覆盖层 | Coda Harness | M1 文案改为「Harness」 |
| DSH 模块显示名“Coda Bot Work” | DSH 适配 | M2 随 DSH 一并移除，不再改名 |
| 显示名“Coda Work” | Coda for Work | M1 界面与文档文案改为 Coda for Work（一级入口仍为 Work） |
| Coda 工具 `openInHarness` | 在 Coda for Work 中打开工程 | 工具名不改（会话历史与 `reviewToolCall()` 登记沿用），只改描述 |
| 路由 `/module/:name?` | Coda Harness | M2 改为 `/harness`，旧路径重定向 |
| 文档中的“harness 模式”“Coda Bot Work”“Coda CLI” | Coda for Work、Coda Harness 或 codacli | 随对应阶段改 |

## 7. 后续工作路线

| 阶段 | 内容 | 开工条件 | 完成标准 |
| --- | --- | --- | --- |
| M0 | 本文：产品分类、代码归属、路线与决策（仅文档） | — | 第三版已完成（2026-12-01） |
| M1 | 产品模块注册表、一级入口、去掉首次分屏、设置「模块」页、旧标识改名 | M0 | **已完成**（2026-12-02）：一级入口按模块可用性显示；首次启动只走设置引导；Work 的关闭、删除行为不回退；旧设置值可读 |
| M2 | Harness 前端拆包与签名包；移除 DSH 兼容 | M1 完成 | **已完成**（2026-12-02）：`@coda/harness` 独立成包并可按需下载、关闭、删除；`/harness` 迁移与后台工作区保活完成；桌面产物不含两个模块包；仓库不再有 DSH 与 `/api/modules/*` 兼容代码 |
| M3 | codacli 融合接入与双跑 | 前置 A（本仓库 pi 收口）与前置 B（codacli 嵌入接口与跨平台）完成 | **已完成**：Tauri 桌面统一使用 codacli，旧会话兼容读取并可一键转换；见 §7.3 |
| M4 | 默认启用 codacli，移除 pi | M3 对比通过，并经用户同意 | **已完成**：桌面与前端不再依赖 `@earendil-works/pi-*`（线上 Lite 的 `piAi.ts` 除外）；见 §7.4 |
| M5 | Harness CLI 形态（codacli 终端程序）的统一分发与 npm 包 | 前置 B 完成；首次发布 npm 前经用户同意 | **底座已完成**（2026-12-02）：各平台 `coda` 二进制打包、`kind: "cli"` 签名与 `@codabot/cli` 包生成已接入统一发布链路；首次执行 `npm publish` 按决定暂不执行 |
| M6 | 独立 App：构建档、产品后端拆 crate、跨 App 工程占用、按 App 的更新 | M1；该产品的后端已能不经 Bun 运行；首个独立 App 发布前经用户同意 | **共用底座已完成**（2026-12-02）：构建档、`coda-work`/`coda-harness` 拆 crate、跨应用工程租约与绑定 `AppTarget` 更新验签已落地；`Coda for Work` 与 `Coda Harness` 独立桌面 App 分别待立项，后续单独立项开发（见 7.6） |
| M7 | Work 退出线上 Web | M2 | **已完成**：线上 Web 只剩 Coda Cloud 与跨端接力入口，已移除工作台打包及冗余中继/路由；见 7.7 |
| S0 | Coda for Science 立项 | 用户确认立项范围 | 已完成（2026-12-02，详见 [`scienceDesign.md`](./scienceDesign.md)），后续按 S1–S3 推进；见 7.8 |
| S1 | Coda for Science 首期 MVP（前端宿主、原生后端、10 工具/MCP/审查闭环、绘图隔离与打包发布链路） | S0 完成 | `@coda/science` 前端包、`crates/codaScience` 可选原生后端（`science` feature）、10 个工具（含 `scienceOcrWorkflow` 与 `scienceManuscript`）宿主/MCP 统一注册与 `TurnApproval`/`reviewToolCall()` 审查闭环、绘图环境隔离及 macOS arm64 独立桌面 App 本机共存验证已落地；线上付费多模态模型生成与 Windows/Linux 独立安装包编译验收待推进（三平台独立 App 对外发布归属 S3） |
| W0 | Coda for Work 协作空间（Workspace）立项 | 用户拍板 `W-D1`～`W-D11` | **已完成**（2026-12-02，详见 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md)），后续按 W1–W3 推进；见 7.9 |
| W1 | Coda for Work 协作空间首期 MVP（路由正名、离线/CF Worker 底座、四大业务、AI 安全部署引导与 MCP 接入文档） | W0 完成 | **已落地并完成本地实测**（W1a/W1b：`files` 改名与启动迁移、53 条业务 `/api/workspace/*` 路由、后续由 WT1–WT4 扩至 `"workspace"` 35 工具组、`workspaceDeployer` 预设、`cfDeployCard.vue`/`openWorkspaceCard.vue` 与 [`workspaceMcpGuide.md`](./workspaceMcpGuide.md)；离线 SQLite、本地 `wrangler dev` Worker 与双通道 MCP 已本地实测）；连接真实 Cloudflare 账号的一键部署待实测验收 |
| H0 | Coda Harness 远程 VPS 侧边栏、真实 TUI 操控与本地双向镜像立项 | 用户拍板 `H-D1`～`H-D20`（含同日 H0.1～H0.3 修订） | **已完成**（2026-12-05，详见 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md)），后续按 H1a-1 → H1a-2 → H1b → H2a → H2b → H3 推进；见 7.11 |
| H1a-1 | 远程 VPS：SSH 引擎与终端侧边栏 | H0 完成 | **已合入 `dev` 并默认开放**；待真实 VPS TUI 流畅度等专项实机复验 |
| H1a-2 | 远程 VPS：tmux 持久会话、`-L` 转发、文件与截图拖入 | H1a-1 合入 | **已合入 `dev`**；待实机验收：真实线路上传期间输入流畅度、systemd linger 提示、外壳拖放转发编译 |
| H1b | 远程 VPS：原生 TUI 操控与人机同控 | H1a-2 合入 | **已合入 `dev`**（适配器、发送流水线、控制权与收回、8 个工具、回合污点护栏与外传闸门）；待实机验收：真实 Claude Code 权限对话框与工作中状态、真实 CLI 长粘贴折叠、Codex 信任与审批对话框、授权卡界面 |
| H2a | 远程 VPS：工作树单向镜像、远端文件栏与本地构建闭环 | H1b 合入 | **已合入 `dev`**（远端文件栏、拖出到系统、单向镜像同步引擎、`vpsSyncStatus` / `vpsSyncHandoff` 与信任门）；待实机验收：macOS / Windows 外壳原生拖出、真实授权卡与 `AGENTS.md` 暂不载入提示、大工作树耗时 |
| H2b | 远程 VPS：实时双向与单写者令牌、三方自动合并、可选会话级远端助手 | H2a 合入 | **已合入 `dev`**（基准内容三方自动合并、签名 musl 远端助手与主机级同意；实时双向、写者交接、运行时写者申请与读后延迟落盘已于 2026-12-10 随「全手动同步」移除）；待实机验收：aarch64 助手实机与真实发布密钥下载链路、同意卡与面板 |
| H3 | 远程 VPS：多跳 `ProxyJump` 与远端 Git 审阅视图，衔接 M6 发布验收 | H2b 合入 | 多跳（最多 4 跳）与只读 Git 审阅视图**已合入 `dev`**；M6 独立 `Coda Harness` App 发布验收**待用户同意**并在真实设备上进行；待实机验收：跨真实服务器的跳板链、交互认证跳板与长链断网恢复 |
| A0 | Coda Harness 外部 ACP 内核接入（首期 Antigravity / `agy`）立项 | 用户拍板 `A-D1`～`A-D10` | **已完成（2026-12-06）**：详见 [`harnessAcpDesign.md`](./harnessAcpDesign.md) 与 7.12 |
| A1 | 外部 ACP 内核：Rust ACP v1 客户端、`agy` 合规启动器与 `/api/harness/acp/*` 严格本机路由 | A0 设计合入 `dev` | **已合入 `dev` 并通过 macOS 真机 E2E**：`crates/codaHarness/src/acp/*` 与 `crates/codaRuntime/src/routes/harnessAcp/*`（13 条路由）完成，已实测真实 `agy 1.5.0` 握手、权限放行、回放与零残留退出 |
| A2 | 外部 ACP 内核：会话面板顶栏切换 UI、左栏双内核合流与工具卡片映射 | A1 合入 `dev` | **已合入 `dev` 并默认开放**：`packages/contracts/src/harnessAcp.ts`、`HarnessHost` v6、顶栏滑块胶囊、引导/登录卡与右栏 Diff 刷新通过类型检查与构建，已移除本机预览开关 |
| A3 | 外部 ACP 内核：Steering、图片/文件上下文、Slash Commands、`--sandbox` 与双平台开放 | A2 合入 `dev` | **已合入 `dev` 并默认开放**：Steering、附件、斜线命令与 `--sandbox` 已实现；2026-12-07 追加的 `A-D12`（权限菜单补齐会话模式、终端沙盒与主人亲手开启的「完全访问」）与会话显示统一已在 `dev` 实现，预览开关已移除；macOS 界面点测与 Windows x64 专项待实机复验 |
| DS0–DS4 | Coda Harness 本机 DeepSeek Harness 内核接入（ACP 多供应商、`dsh` 适配、Coda 模型路由插件与本机模型桥、中栏前端） | 用户拍板 Q1–Q8 | **DS0 Linux 实测完成，DS1–DS3 已实现并合入 `dev`**（立项分支 `plan/harnessDsh`）：支持版本 `0.2.2-rc.5`、`0.2.2-rc.4`；待 macOS / Windows 实测与三端实机验收（DS4），详见 [`harnessDshDesign.md`](./harnessDshDesign.md) |
| WT0 | Coda for Work 协作空间工具包（53 条业务路由逐条归入 35 个原生 Rust 工具或「只给真人」，开放给内嵌 codacli、外部 ACP 内核与本机 / 远端 MCP） | W1 完成 | **WT1–WT4 已合入 `dev` 并通过本机静态验证**（决策 `WT-D1`～`WT-D10`，详见 [`workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md)）；实机验收（该设计 §11）待做 |
| T0 | Coda Harness 远程工具包开放立项（侧栏 VPS 功能补齐为工具并开放给内嵌 codacli、外部 ACP 内核与对外 MCP） | 用户拍板 `T-D1`～`T-D10` | **已合入 `dev`**（2026-12-06，详见 [`harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md)），**T1–T4 已合入 `dev`**（T1 工具补齐、T2 外部授权收件箱与作用域授权及 agy 注入、T3 对外授权签发界面、T4 文档与实机验收清单）；2026-12-07 完成 macOS / Windows 首轮实机验收，发现的 7 项缺陷已在 `dev` 修复、待实机复验（详见该设计 §11）；界面入口已随远程侧边栏默认开放 |
| L0–L4 | Coda Harness 远程联调（远端 Agent 读写同步工作区、请求本机命令与主会话双向联动） | H2b 完成 | **已合入 `dev` 并默认开放**（含 `L-D13` 三种本机命令授权模式，详见 [`harnessRemoteLinkDesign.md`](./harnessRemoteLinkDesign.md)）；双平台实机验收待做 |
| TV0–TV5 | Coda Harness 远程终端会话视图（中栏远程 Claude Code 内核、结构层 + 实时层合成与输入浮岛统一） | H1b 完成 | **TV0–TV5 与 `TV-D14`～`TV-D17` 已合入 `dev`**（端到端经测试 sshd + 模拟 TUI 跑通，详见 [`harnessTermViewDesign.md`](./harnessTermViewDesign.md)）；TV6（Codex）未开始，实机验收待做 |
| N0 | Coda News 科技与 AI 编程间隙资讯模块立项（双形态入口、云端+本地混合聚合与 Harness 间隙守望联动） | 用户拍板 `N-D1`～`N-D12` | **已定稿（2026-12-08）**：详见 [`newsDesign.md`](./newsDesign.md) 与 7.13 |
| N1 | Coda News 桌面内置模块 MVP（`N1a` 契约/原生引擎、`N1b` `apps/news`、`N1c` `@coda/news` 双形态前端、`N1d` 脉搏条与只预填不发送联动） | N0 完成 | **已随 `v0.2.1` 合入 `dev`（2026-12-09，`575d6940`）**：静态/构建校验与本地 Worker/桌面联调通过；线上 Worker 部署与多平台正式安装包验收待做 |
| N2 | Coda News 按需下载签名包、`@coda/bot` `"news"` 折叠工具组与 `routine` 早晚报推送 | N1 完成验收 | 待做：补齐 `BundleKind::News`、`packNews.ts`、`lib/newsInstalled.ts`、设置页三态管理与不可信标注工具组 |

### 7.1 M1：入口与命名（已完成）

已于 2026-12-02 完成：产品模块注册表在 `@coda/contracts/productModules`（模块 ID、显示名、签名包 `kind`、宿主接口版本、是否可删除与支持平台，宿主前后端只从这里读取）；一级入口取代模式切换（`appMode` 旧值 `"harness"` 迁移为 `"work"`）；去掉首次分屏，首次启动落在 Coda，本机设备先显示设置引导（`components/setupGuide/`）；「设置 → 模块」按注册表列出模块；文案按第 6 节改名。

### 7.2 M2：Harness 拆包与移除 DSH（已完成）

已于 2026-12-02 完成：内置 harness 页拆为 `packages/harness`（`@coda/harness`，经 `lib/harness.ts` 的 `loadHarness()` 加载）；DSH 兼容（`packages/dshHarness`、`crates/codaRuntime/src/dshHarness/`、`/api/modules/*` 等）已删除，不得恢复；模块包的下载、验签与删除抽成按 `kind` 区分的通用实现（`crates/codaRuntime/src/routes/workbench.rs`），仍只有一个信任根，`publishRelease.ts` 同时发布 `harness-<版本>.*`；Work 工作区的 Harness 覆盖层经宿主 `embeddedHarness` 转接；路由 `/module/:name?` 改为 `/harness` 并保留重定向。

### 7.3 M3：codacli 融合接入

本节说明 codacli 嵌入宿主的接线语义与运行边界（Tauri 单 Rust 宿主现状亦见 §4.2 与 §7.4）。

- **Cargo 来源与宿主集成**：`crates/codaKernel` 进程内链入 `coda` 与 `coda-protocol`（现用版本来自上游集成线），由宿主注入模型传输、工具审查/执行与会话存储，不经过独立子进程 HTTP 接口。旧 pi 会话在首次续写前按 [`packages/agentKernel/readme.md`](../packages/agentKernel/readme.md)“历史转换”规则校验并无损转为 Coda v2 JSONL（原件保留，无法无损表示时维持只读）。桌面模型传输接入 Chat Completions、无状态 Responses（`store: false`，思考档与加密思考项随同轮工具续轮回传，输出预算至少 16 token）与 Anthropic Messages，取消与重试遵循宿主 B4 通道约定；`custom:magpie:*` 仅本机可用、接力禁止使用，普通自定义供应商由钥匙串凭据代理。
- **上下文预算与自动压缩**：默认压缩预留为 `16,384` token，按当前分支投影（最近有效助手用量加之后消息估值，含系统提示与工具声明；预检按 UTF-16 每 4 单位约 1 token、图片每张约 1200 token 估算）在轮前及回合内请求边界判断是否先执行无工具摘要；首轮本地预检返回 `MODEL_CONTEXT_LIMIT` 时按 `overflow` 压缩并重试一次（二次仍超限提示中文错误）。`compaction: false` 关闭自动压缩；`shouldCompactEarly` 在连续两次压缩的压后用量均超过各自压前用量 90% 时暂停提前压缩，并在记录一次有效压缩后恢复。已转换的 pi 系统行与压缩保存的 `systemMessage` 在模型投影中省略，统一由宿主提供当轮系统提示与工具集合。
- **回合插话、工具审查与附件裁剪**：回合内追加文字、群聊发言与子会话报告按到达顺序进入队列，在请求边界整批预检落盘后投递，结束或取消时按原序取回未投递项（队列驻留内存，进程意外退出无跨进程恢复保证）；`setActiveTools()` 在下一次请求边界更新工具声明，并在审查与执行阶段复核启用状态。工具正常结果经脱敏快照与 C3 `toolResult` 信封保存；通过 `reviewToolCall()` 审查的工具抛出普通异常时以脱敏 `isError: true` 结果交回模型续轮，审查拒绝、显式取消或控制通道故障则终止本轮。工具调用满 3 步或耗时达到 15 秒追加 `codaToolProgressNote`，长上下文按边界执行早期工具输出裁剪（`codaPrune`），归档保留原始正文；工具图片存至 `.agent/attachments`，C3 正文仅写附件引用，单轮内联超 20 MiB 或预计请求超 32 MiB 时按出现顺序卸载最早观察并持久化 `codaImageOffload`。
- **已知限制**：含旧版 pi 用户图片记录或异常声明的归档保持只读；对既有投影增删、重排或修改工具正文以外字段会返回 `KERNEL_CONTEXT_UNSUPPORTED`，需重新发起回合；独立 CLI 按自定义网关路径识别协议与部分网络错误提示仍有待细化。

### 7.4 M4：替换 pi

历史与压缩估算、文件与终端工具、模型协议驱动与官方模型目录均已迁出 pi 适配器，由宿主原生实现。桌面本机对话统一使用 codacli，开发者设置保留内核状态展示与旧会话一键转换入口；旧配置值仅作读写兼容，`/module/piCodingAgent` 重定向至内置 Harness。

- **媒体与兼容边界**：`@IMAGE` / `@MASK` 提及采用宿主校验后的工作区快照，账号模型图像能力随目录配置透传，自定义离线与 Magpie 模型仅在明确声明图像输入时放行；视频不写入 C3 内容块。运行中系统提示与会话上下文变更后，须重新发起回合生效。
- **模型目录来源与许可**：官方聊天模型目录维护于托管表（源自 `pi-ai` v1.5.0 各内置供应商聊天表去重整理，保留精确模型 ID、上下文窗口、最大输出与思考档位，更新只增不删，不按前缀猜测）。

<details><summary>模型目录摘录许可（MIT）</summary>

Copyright (c) 2025 Mario Zechner

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

[上游 v1.5.0 许可](https://github.com/earendil-works/pi/blob/v1.5.0/LICENSE)

</details>

- **N0 迁移完成事项**：
  1. 默认启用 codacli，并移除桌面端与前端对 `@earendil-works/pi-*` 的直接依赖与适配层（线上 Lite 的 `piAi.ts` 除外）。
  2. 结束节点 UMD 的 `legacyNodeAi` 过渡期，节点统一经 `useNode().ai.generate()` 调用 `/api/ai/generate` 处理单轮传输；线上账号凭据与网关请求留在服务端。
  3. 没有 Rust 宿主的轻量端不提供本机对话；Android 本机使用单 Rust 宿主运行对话。

### 7.5 M5：Harness CLI 形态分发

1. **统一分发**（D5、D12）：各平台的 `coda` 二进制（codacli 终端程序）由自部署发布链路 `selfBuild.ts` 构建，再经 `publishRelease.ts` 发布：
   - 构建主机沿用现有分工：macOS 在维护者本机，Windows 在 Windows 构建机，Linux 在 Linux 构建机的原生 amd64 容器。
   - 发布产物带 `SHA256SUMS`，上传 R2 主源，并用同一把更新密钥签名（`kind: "cli"`）。
   - 对外作为 Coda Harness 的 CLI 形态介绍；版本号沿用 codacli 自己的版本，Coda Bot 发布时在版本说明里记录所链入的 codacli 提交。
2. **npm 包**：主包经 `optionalDependencies` 加 `os`/`cpu` 字段，按平台安装与发布产物同一份二进制；包名为 `@codabot/cli` 及三个平台子包（见 `docs/development.md`“Harness CLI 形态分发与 npm 包”）。发布到 npm 是对外操作，首次发布须用户同意。

### 7.6 M6：独立 App

按产品逐个开放，每个产品满足开工条件后单独实施。M6A（跨 App 工程租约 `.coda/lease.{lock,json}` 与 `coda_core::update::AppTarget`）及 M6B（构建档、后端拆 crate、按 App 更新脚手架与独立前端装配）已完成源码落地与本地/Windows 编译构建校验；其中 `Coda for Science` 已按 S0 立项完成 macOS arm64 独立桌面 App 本机共存验证，Windows/Linux 独立安装包编译验收与三平台对外发布归属 S3，**`Coda for Work` 与 `Coda Harness` 的独立桌面 App 分别待立项，须后续单独立项开发后再对外发布**。

1. **构建档**：`apps/desktop/shell/scripts/desktopConfig.ts` 按 `CODA_APP_PRODUCT`（`"bot" | "work" | "harness" | "science"`，缺省 `"bot"`）汇总产品构建档，与 `coda_core::update::AppTarget` 一一对应：`bot`（`Coda Bot` / `local.coda.desktop` / `product-bot`）、`work`（`Coda for Work` / `local.coda.work` / `product-work` / 内嵌 `@coda/workbench` 并停用 Harness）、`harness`（`Coda Harness` / `local.coda.harness` / `product-harness` / 内嵌 `@coda/harness` 并停用 Workbench）、`science`（`Coda for Science` / `local.coda.science` / `product-science` / 内嵌 `@coda/science` 并停用 Work 与 Harness）。`apps/desktop/web` 按 `VITE_CODA_PRODUCT` 在独立 App 下直接进入自身主路由（`/work`、`/harness` 或 `/science`），不挂载 `botMode` 与左侧垂直居中 `modeSwitch`，隐藏不适用模块页、退出按钮，且前后端均已剔除个人伴侣与社交连接器（`fishPet`、`mailbox`、`qqOfficial` 仅在 `bot` 特性下启用）。
2. **拆 crate**：新增 `crates/codaWork`（`coda-work`）、`crates/codaHarness`（`coda-harness`）、`crates/codaScience`（`coda-science`）与 `crates/codaNews`（`coda-news`），并在 `crates/codaRuntime/Cargo.toml` 定义 `default = ["bot", "work", "harness", "science", "news"]` 及 `bot` / `work` / `harness` / `science` / `news` features（产品与资讯后端 crate 均为 `optional` 按特性裁剪）按构建档控制路由暴露与依赖链接。Coda Bot 仍链接全部产品与内置模块 crate，前端登记路由完整可用（共 492 条，见 `packages/contracts/frontendApi.json`）。
3. **跨 App 工程占用**：M6A 已通过 `coda_core::lease::Leases` 对含 `.coda.json` 的工程目录同步 `.coda/lease.{lock,json}` 文件锁（支持按 `appName` 展示占用方）；M6B 在 `native.rs` 启动时注入各产品 `setAppName`。
4. **更新**：独立 App 使用带产品段的前缀 `stable-<product>-<平台>-<架构>-tauri-*`（由 `coda_core::update::AppTarget` 与 `releaseShared.ts`/`signUpdate.ts` 绑定验证）；`selfBuild.ts`、`publishRelease.ts` 与 `releaseNotes.ts` 支持按 `CODA_APP_PRODUCT` 发布独立版本（tag 为 `<product>-v<版本>`，不上传 Coda Bot 专属模块按需包与 CLI 归档，不覆盖 Coda Bot 的 GitHub `latest`）。Coda Bot 的现有前缀与清单不变。
5. **账号**（已定）：独立 App 统一沿用 SSO 已登记的公开原生客户端 `codaDesktop`（回环回调 `http://127.0.0.1:{port}/oidc/callback`），无需修改 SSO；本机系统钥匙串与数据目录按各自独立的安装位置、`identifier`（`local.coda.<product>`）及独立 App vault profile 自然隔离。
6. **验证**：三个桌面平台构建与启动（Windows 在 Windows 构建机）；同机同时安装 Coda Bot 与独立 App 时，同一工程的占用与接管；更新包不能跨 App 安装；独立 App 安装包不含 Bun。

### 7.7 M7：Work 退出线上 Web

1. **已完成（源码）**：线上 Web 不再打包工作台（`VITE_CODA_WORKBENCH=disabled`、`workbenchUnavailable.ts`、`productModules.work.webBundled = false`、`canvasShortcuts` 已下沉至 `@coda/contracts/canvasShortcuts`、线上 Web 零导入 `@coda/workbench`），`/work`、`/workbench`、`/workspace`（含 `/home`、`/canvas` 重定向）等非 `/coda` 路由在线上 Web 统一守卫回 `/coda`，入口只剩 Coda（Coda Cloud 与跨端接力入口）。用户在浏览器选的工程本来就在本地文件夹里，文件不受影响；可改用桌面版打开。
2. **已完成（源码）**：已移除 `webRelay.ts`、`localDirectory.ts` 及其全部前端引用，清理 `apps/lite/server` 中零调用的节点/扩展/AI/项目/云端设置/上传及多余音乐路由与 `apps/lite/Dockerfile` 工作台插件构建步骤（保留 Coda Cloud、跨端接力入口、登录设置与桌面仍在调用的音乐伙伴/B 站提取接口），并已同步 `docs/cloudRuntime.md`、`AGENTS.md` 等文档。
3. **线上 Web 当前形态**：线上 Web 仅保留 Coda Cloud 轻量会话与跨端接力入口，不再打包或提供工作台及相关中继/上传路由（生产运维与部署记录保存在维护者私有运维文档）。

### 7.8 S0：Coda for Science 立项摘要

完整立项边界、双形态对照、Coda Bot 嵌入机制、工作区布局、工具契约与 S1–S3 分期路线唯一以 [`scienceDesign.md`](./scienceDesign.md) 为准，摘要如下：

1. **定位与硬边界（S-D1～S-D3）**：首期面向社科/文科及重度纯 API 科研用户，走**强对话 + 本地透明知识库 + 强制论文独立工作区**路线（**不做无工作区支持**，无工作区对话统一在 Coda Bot 进行；**不做任何代码编辑器或终端等 IDE 功能**，复杂代码交同目录 Coda Harness）。异构多模型协同采用**结构化圆桌研讨（并发盲答 → 交叉评议/表决 → 主持收束）与中途实时打断/`@席位` 插话**结合。
2. **首期 MVP（S1）**：
   - **强制论文独立工作区**：一论文一工作区，以本地可读 Markdown 原文为事实源、`rusqlite`（FTS5 + 向量 RRF）为可重建派生索引。
   - **合规文献获取与入库（S-D4～S-D6）**：内置 `arXiv / bioRxiv / PubMed / OpenAlex` 公开 API 检索与追新工具（配合升级原生 `webSearch` 按次域名治理参数）；跨课题日常“bio推送 / 文献早报”在 Coda Bot 借力既有 `routine` 定时任务承接，课题定向检索、引文滚雪球与本地 Zotero 只读联动落在 Science；PDF（含扫描件与公式）首期直连网关 `/v1` 多模态模型分页转译为 Markdown。
   - **强对话与知识流转**：圆桌结论与深度回复一键导出带会话与文献溯源的 Markdown 卡片至 `knowledge/`。
   - **科研绘图版本留痕**：受审执行绘图脚本，锁定输入数据 SHA-256、脚本快照、环境指纹与产物，前端只展示渲染结果、只读源码 `diff` 与无损回滚。
3. **双形态与 Coda Bot 嵌入（S-D7）**：模块态按 `Missing | Installed | Enabled` 三态门控，在 Coda Bot 内经 `"science"` 折叠工具组按需展开并由 `crates/codaScience` 100% 原生直调（不依赖前端后台挂载页面）；独立 App 剔除个人伴侣卡牌与社交插件，启动直入论文工作区选择页。
4. **后续迭代（S2–S3）与宿主前置**：S2 推进期刊 RSS、双语翻译、可视滚雪球、Obsidian 联动、LaTeX 编译、Git 快照与研究流可视化；S3 推进成文 AI 同行评审、投稿追踪与 M6 独立 App 发布。对话显式工作区绑定、思考强度透明可控、长耗时流式保活与高速浏览器自动化归入 Coda Bot 宿主同步补齐。

### 7.9 W0：Coda for Work 协作空间（Workspace）立项摘要

完整立项边界、路由破坏性正名、离线与自定义 Cloudflare Worker 双部署形态、Coda Bot 对话式安全部署引导、共享 SQLite/D1 Schema、四大业务模块、MCP 契约与 W1–W3 分期路线唯一以 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md) 为准，摘要如下：

1. **定位与核心决策（`W-D1`～`W-D11`）**：面向团队轻量协作与运维知识沉淀，MVP 覆盖 **TODO 类文档便签、团队运维知识库（强制人工审稿 + MCP AI 自动总结导入）、在线文档（Tiptap + 版本锁异步协同）、面向外部用户的调研文档/表格（匿名填表并收集 `CF-Connecting-IP`）** 四项核心能力。
2. **双形态与零托管边界**：支持**离线本地模式**（本地目录 + SQLite FTS5 + `assets/`）与**用户自定义 Cloudflare Worker 模式**（仓库独立模板 `apps/workspace`，D1 + 仅 R2 可选，不建设官方团队云）；不限定同租户，由自建 Worker 独立管理成员与邀请 Token；一期 Team 内部协作仅桌面端，公网 Web 仅由自建 Worker 提供极简公开只读页与调研填表页，继续严守 M7 边界。
3. **路由破坏性重构与入口布局**：W1 将 Work 路由统一正名为 `/work`（Work 首页，并列呈现画布工程与 Workspace 协作空间）、`/workbench`（原有画布工作台）与 `/workspace`（协作空间），`workbenchHostVersion` 升至 `6`。
4. **AI 对话式安全部署引导、双通道 MCP 与 R 线去 Bun 对齐**：支持通过 **Coda Bot 对话引导**（独立 App 走 Work 浮窗 Agent，并保留手工兜底弹窗）完成 Cloudflare 一键部署与幂等 `/api/bootstrap` 初始化，**CF API Token 严格通过 `apps/desktop/web/src/components/builtinTools/workspace/cfDeployCard.vue` 按需懒加载安全卡直交本机 Rust 内存、绝不进模型上下文并即用即清**；客户端内嵌预编译 Worker 经纯 Rust `crates/codaBundler` 内存打包（严禁 `build.rs` 调 Bun）；原生工具在 R3a 将原文件工具改名为 `"files"` 并完成老用户一次性迁移后统一使用 `"workspace"` 折叠工具组与全小驼峰命名，经本机宿主 `ToolCatalog` + 自建 Worker 远端 `/mcp` 同构双通道暴露，物理禁止直发正式知识库，并随 W1 交付完整接入文档与 `skill.md`。

### 7.10 R0：内置工具全量原生 Rust 化与客户端构建链去 Bun 立项摘要

完整立项决策、15 个内置工具迁移账本、9 个 `.vue` 视图按需懒加载设计、`build.rs` 去 Bun 与 `crates/codaTask`（`cargo xtask`）全链路方案唯一以 [`nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md) 为准。R1–R3 已完成；R4–R5 尚未开工（`crates/codaTask` 尚未创建，客户端脚本仍由 Bun 运行）。摘要如下：

1. **内置工具全量原生化与视图按需懒加载（`R-D1`～`R-D3`）**：`packages/tools/*` 全部 15 个内置工具后端迁入 `crates/codaRuntime/src/builtinTools/` 原生实现，8 个工具共 9 个 `.vue` 卡片/配置面板收口至 `apps/desktop/web/src/components/builtinTools/` 按需懒加载，画布共享类型收口至 `@coda/contracts/canvas`；保留 QuickJS `PluginHost` + C1 门禁 + `oxc` 子进程编译器专供用户自定义 `.tool.js` 插件使用，老用户配置、启停/卸载标记与钥匙串凭据 100% 原位继承。
2. **客户端编译、打包与发布全链路去 Bun 化（`R-D4`～`R-D5`）**：新建基于 `oxc` 的纯 Rust `crates/codaBundler` 加静态 `.json` 真相源清零 `build.rs` 全部 `Command::new("bun")` 调用（解锁纯 Rust 离线 `cargo build`）；新建 `crates/codaTask`（`cargo xtask`）全量接管客户端开发、多产品打包、模块包与 CLI 打包、更新签名（直接复用 `coda_core::updateLayout`）与发布脚本，移除客户端构建容器对 `oven/bun` 的依赖（GitHub Actions 托管构建工作流已移除）。

### 7.11 H0：Coda Harness 远程 VPS 侧边栏、真实 TUI 操控与本地双向镜像立项摘要

完整立项边界（含 2026-12-05 H0.1 源码对照修订、H0.2 愿景对齐修订与 H0.3 传输性能修订）、三层配置与工作区切换逻辑、SSH 与终端管线、原生 TUI 操控、工作树镜像引擎、工具契约与单向隔离红线唯一以 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md) 为准，摘要如下：

1. **平台、SSH、终端与传输（`H-D1`～`H-D4`、`H-D11`、`H-D17`、`H-D20`）**：仅桌面端（Coda Bot 的 Harness 模块与独立 `Coda Harness` App 共用，重点保障 macOS arm64 与 Windows x64 零驱动开箱即用，不进线上 Web 与移动端）。`crates/codaHarness` 以 `russh`（关闭默认 `aws-lc-rs`、显式启用 `ring`）+ `russh-sftp` 构建单连接多路复用栈，认证支持本机 ssh-agent（只认证不转发）并可导入 `~/.ssh/config`；`PtyHub` 是唯一终端应答者，前端每页只开一条多路复用事件流（回环网关为 HTTP/1.1）。持久化采用 `tmux -L coda-harness -f /dev/null`（`prefix None`、`mouse off`，不读不改 `~/.tmux.conf`），首次配置或安装前弹窗确认；`-L` 仅本机回环并可对 `localhost:<port>` 自动提议转发，主机栏「端口转发」弹层主动发现远端监听端口（`ss -ltnp`，没有时读 `/proc`）并可手动添加，转发按工程记住、重连或重启后自动恢复，打开本机浏览器只由用户点击。终端与传输共用一条连接：开启 `nodelay`，按 OpenSSH `MaxSessions` 管理会话通道配额（终端优先），上传并发用满服务端窗口、下载与大文件多通道并行，增量改动超过阈值改走 `tar` + `zstd` 打包流，终端有输入时批量传输自动降档，可按主机限速。
2. **原生 TUI 操控、人机同控与文件拖入（`H-D13`、`H-D14`、`H-D18`）**：本地 Harness 只经远端 CLI Agent 的原生交互 TUI 操控它，不使用 `-p`、`exec --json` 等无头委派；参照 Magpie（`yetone/magpie`）的 `tuidrive` / `claudetui` 以 Rust 重写 CLI 适配器（就绪与对话框判定、清洗后分段粘贴、回显确认、回车重试至会话记录出现、从会话记录读回答），信任、登录、权限类对话框只由真人或主人授权卡作答。每个终端默认「我控制」，Harness 单次发送须逐次弹授权卡；经授权卡交给 Harness 接管或开新会话后可连续操作，真人按任意键或点「收回」立即收回控制权且不中断远端正在运行的任务，接管随发起回合结束自动交还。拖入的任意文件或粘贴的截图经 SFTP 上传到远端 `~/.cache/coda-harness/uploads/` 后粘贴路径，按「CLI 已读入会话即删 → 会话结束即删（tmux 钩子远端兜底）→ 孤儿与超期清扫」三级自动清理。
3. **工作树镜像、拖出与本地构建（`H-D5`～`H-D9`、`H-D15`、`H-D16`、`H-D19`、`H-D21`、`H-D22`）**：零驱动工作树镜像（不做任何 OS 级挂盘），`.git/` 两端独立、永不同步（历史经 `git bundle` 回流）；两端改动只检测、全部手动同步（远端改动弹蓝色提醒卡由主人点「同步到本机」，本机改动进「待推回」由主人点「推回远端」；停止同步后重启、重连仍保持停止），另有基准内容三方自动合并与可选会话级远端助手。三档过滤（默认跟随 `.gitignore`）两端规则对称，新增、删除与分支切换均可熔断暂停，覆盖与删除先入回收目录，冲突副本不进工作树，不跨端传播 mtime。主机档案与同步元数据存本机 `<data>/harness/`（凭据只进钥匙串），同一目录的同步绑定经跨 App 绑定锁互斥（锁文件在用户级共享状态目录 `coda-shared/syncBindingLocks/`），拖出暂存在 `<data>/harness/dragCache/`，可选远端助手包在 `<data>/harnessAgent/`；落点限定在当前已打开的工程之内（工程根目录或可新建的子目录，禁止上下级嵌套绑定；早期独立目录绑定照常运行），工程的同步绑定即其远端工作区（重启后自动选中所在主机、新建终端在绑定远端目录启动）；远端仓库有多个工作树时可在状态条切换同步的工作树（远端新建时提示），本机仍是同一工程文件夹，切换前确认没有未推回改动、被覆盖文件进回收目录、构建缓存保留，本机 git 跟到同一分支（`H-D21`），嵌套在工作树里的其他工作树与仓库两端都不同步；并行开发按「一个工作树 = 一个本机文件夹 = 一个工程」组织，两端一致的同级布局 `<仓库目录名>.worktrees/<名称>/`（`H-D22`：工作树下拉或对话工具 `vpsWorktreeOpen` 一步在两端建工作树、取入提交、开新绑定并切到新工程，左栏把工作树工程归在主工程下、终端标出所在工作树；归档分只归档本机与两端归档，分支保留、会话并入主工程、未同步的本机文件进主工程归档目录、远端未提交改动确认后存入 git stash），会话与附件目录 `.agent/` 等本机专属目录永不同步，开启同步时预检点名会被覆盖的未提交改动，镜像目录纳入顶栏工程下拉框，SSH 连接池应用级常驻。SFTP 文件栏可浏览整台 VPS，支持拖进上传与经本机拖拽缓存拖出到桌面；每个镜像可保存本地构建命令，「同步并在本地构建」先同步到本机再交由左侧 Harness 在本机执行。
4. **单向隔离与宿主边界（`H-D10`、`H-D12`）**：不实现并显式拒绝 `-A` / `-R` / X11 通道，OSC 52 读永久禁用、写默认禁用；同步过来的可执行配置与 Agent 指令文件进入待审，本地构建、执行与指令加载前经主人确认；回合污点护栏与外传闸门（阻止被诱导把镜像目录以外的本机内容发往远端）默认开启。`harnessRemote` 工具以折叠组按需展开、全部经 `reviewToolCall()` 审查，对本机桌面主人开放，全局 MCP 令牌看不到（`AGENTS.md` 已登记例外）；T0 起扩为 24 个 `vps*` 工具，并经作用域授权开放给 agy 会话与主人签发的对外 MCP 客户端（见 [`harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md)）；`/api/harness/remote` 列入 `relayLocalOnly` 与 `pairedLocalOnly`，路由（含 GET 与事件流）要求严格本机守卫。

### 7.12 A0：Coda Harness 外部 ACP 内核接入（首期 Antigravity / `agy`）立项摘要

完整立项边界、官方合规防封禁红线（`C-1`～`C-6`）、ACP v1 协议接线、子进程托管、路由清单、会话面板顶栏切换交互与 A1–A3 分期路线唯一以 [`harnessAcpDesign.md`](./harnessAcpDesign.md) 为准，摘要如下（**A1–A3 与 `A-D11`、`A-D12` 已合入 `dev` 并默认开放**）：

1. **产品范围与合规红线（`A-D1`、`C-1`～`C-6`）**：仅限桌面端 Coda Harness（Coda Bot 内置模块与独立 App 共用，不进 Bot 主对话、Work、Science、Android 与线上 Web）。仅调用用户本机未修改的官方 `agy acp` 与公开参数白名单；`initialize.clientInfo` 如实申报 `Coda Harness`（无需向 Google 申请，绝不伪装白名单 IDE，如实使用官方开放的 Gemini 模型）；凭据零接触、零提取、不入钥匙串，认证完全委托 `agy` 官方流程；严禁改造成底层模型代理（不入 `modelProxy` / `offlineProviders`）；`/api/harness/acp/*` 列入 `relayLocalOnly` 与 `pairedLocalOnly` 并过 `guard::strictLocal`，仅本机桌面主人可用。
2. **Rust ACP 引擎与事件流（`A-D2`、`A-D3`、`A-D7`）**：后端落在 `crates/codaHarness/src/acp/`（仅 `harness` feature 编译），以「通用 ACP v1 客户端 + `agy` 官方适配」两层实现，子进程统一纳入 `coda_core::supervisor` 跨平台进程组 / Windows Job Object 并随 `Control::shutdownHarness()` 回收；提供单条多路复用 NDJSON 事件流 `GET /api/harness/acp/events`，规避回环网关 HTTP/1.1 连接上限。
3. **会话面板顶栏切换与原生工具注入（`A-D4`～`A-D6`、`A-D8`～`A-D13`）**：单会话固定绑定单内核，顶栏右侧分支选择旁常驻 `[ Coda | Antigravity 标志 | Claude Code 标志 ]` 切换条（草稿态即时切核，已有历史会话点击另一侧直接以目标内核开新对话，不使用弹层）；左栏合并展示多内核会话并附内核徽章；未安装或未登录时提供内嵌引导与官方登录卡；使用 `agy` 原生工具与本机权限规则，经 ACP `mcpServers` 注入远程工具包（`A-D11`）与协作空间工具包（`workspaceToolkit`），按工程目录隔离 `ConnPool`（镜像目录存在待审改动时顶栏提醒），`HarnessHost` 为 v6，前端默认按本机 `agy` 探测结果开放。

### 7.13 N0：Coda News 立项摘要

完整立项边界、混合云端与本地 Rust 架构、双形态界面布局、Harness 间隙联动、原生路由与宿主契约及 N1–N3 分期路线唯一以 [`newsDesign.md`](./newsDesign.md) 为准，摘要如下：

1. **定位与双形态界面（`N-D1`、`N-D6`）**：面向 vibe coding 与 AI 编程回合等待间隙的科技/AI 资讯伴侣，采用左侧一级入口全页 `/news`（三栏刊物台，N1 落地后并列于 `Coda → Work → Harness → Science → News`）+ 宿主级全局右侧伴随抽屉（`Cmd/Ctrl+Shift+N` 与边缘轻触发柄，宽屏可选并排停靠、`v-show` 保活阅读位置、进入 `/news` 自动隐藏并支持一键展开全页）双形态；围绕四大核心体验组织：① 30 秒高密度快讯卡 + 三口吻按需 AI 锐评（一句话吃瓜 / 极客毒舌 / 技术深挖）；② 反无限下滑的定量 8–12 条「今日 AI 早晚报」刊物感（已逛进度、收尾卡与 `fun_toys` 今日好玩开源玩具/科技梗栏目）；③ Harness 间隙守望 `agentPulseBar`（`waitingApproval > running > settled`）与双向预填联动；④ 干净正文阅读器（原文 / 双语对照 / 中文精读、划词问 Coda 与 `MemoryStore` 沉淀）。
2. **混合云端 + 本地 Rust 架构与安全合规（`N-D2`～`N-D5`、`N-D7`、`N-D8`）**：云端 `apps/news` 为零 `@coda/*` 依赖的公开只读 Cloudflare Worker + D1 + Cron（30 分钟增量抓取公开源、URL 去重聚类、含每日硬上限熔断的快模型预加工，以及每日两次冻结早晚报快照，经边缘缓存暴露 `/v1/*`）；严守 X 合规红线，X 热点**仅由云端合规渠道写入 D1 `curated_x_items` 下发**，客户端绝不直连 X 账号或破解反爬/付费墙。本机 `crates/codaNews` 基于 `<data>/news/news.db`（SQLite WAL）承接云端离线镜像、自定义 RSS/Atom/JSON Feed 与 OPML 导入导出、`NewsOutbound` SSRF 防护（复用 `coda_core::origin::resolvePublicAddresses` 锁定公网 IP、仅限 `https://`、禁凭据 URL、手工限 5 跳与 4 MiB 封顶）、静态 HTML 转 Clean Markdown 阅读器（带不可抽取优雅降级）及复用 `ModelAuthority` 的流式三口吻锐评/双语译文（按 `(itemId, kind, tone)` 缓存）。所有新闻摘要、RSS 与网页正文统一视作不可信外部输入（`untrusted`），`askCoda` 与 `sendToHarness` **仅跳转并预填输入框草稿（附不可信引用边界，绝不静默自动发送或执行）**；`/api/news/pulse*`、`/api/news/sources*`、`/api/news/items/*/remember` 与 N2 安装/卸载路由纳入 `guard.rs` 的 `pairedLocalOnly` / `relayLocalOnly` 限权。
3. **模块边界与 N1–N3 分期路线（`N-D9`～`N-D12`）**：前端独立包 `packages/news`（`@coda/news`）与原生后端 `crates/codaNews`（`coda-news`）严格遵守零跨模块互导边界，只经 `NewsHost` v1（`newsHostVersion = 1`）与 `/api/news/*` 通信；N1 聚焦 Coda Bot 桌面内置 MVP（不进 `--mode web` 线上 Web、移动端与独立桌面 App），第 1–6 节现行产品清单及全仓目录索引（`readme.md` / `docMap.md`）随 N1 源码落地同步更新；N2 补齐 Ed25519 按需下载签名包（`BundleKind::News`）、设置页三态管理、`@coda/bot` `"news"` 折叠工具组（对外 MCP 同构且标注 `untrusted`）及 `routine` 每日早晚报推送；N3 再评估跨设备同步、Android 轻量阅读入口与独立 App 必要性。

### 7.14 DS0：Coda Harness 本机 DeepSeek Harness 内核接入立项摘要

完整边界、合规约束（`DS-C1`～`DS-C7`）、插件与模型桥协议和分期验收唯一以 [`harnessDshDesign.md`](./harnessDshDesign.md) 为准，摘要如下：

1. **范围**：仅桌面端 Coda Harness 会话面板；只启动用户自行安装、未修改且在支持版本表内的 `dsh`（`--profile acp`），旧 DSH 兼容层不恢复。`dsh` 凭据零接触、不写用户配置，只读 `sessions/` 下的会话日志用于展示。
2. **多供应商**：ACP 接入抽出供应商接口，`agy` 与 `dsh` 各建一个中枢，同一组 `/api/harness/acp/*` 路由以 `?vendor=` 区分；能力差异（认证、额度、分叉、提问、Steering）由 `vendorFeatures` 下发、前端裁剪。
3. **模型**：内嵌插件「Coda 模型路由」经覆盖层随本次启动加载，注册 `coda` / `coda-custom` 两条路由，生成请求经回环模型桥转给宿主模型路由；插件只做传输，不含协议代码与凭据。
4. **权限**：盾牌菜单显示 `dsh` 的权限预设（只读、工作区可写、完全访问），完全访问须主人亲手选择并确认；Coda 不代答授权。

## 8. 已定决策

**2026-11-25**

| 编号 | 问题 | 决定 | 落实位置 |
| --- | --- | --- | --- |
| D1 | codacli 仓库 | [Waitforw1nd/NoHumanCode](https://github.com/Waitforw1nd/NoHumanCode)。内核只在该仓库实现，本仓库的 `crates/codaKernel` 改作适配层 | 4.2、第 5 节 |
| D2 | 接入形态 | 深度融合，接替 pi 的位置：进程内链接，模型路由、工具审查、会话存储与身份由宿主负责（具体为本文建议） | 4.2、7.3 |
| D3 | 会话格式 | 替换版本兼容旧 pi 会话，并提供一键转换 | 7.3 |
| D4 | CLI 一级入口 | 没有。codacli 在 Coda Bot 里是底层内核；终端程序在终端直接调用（D12 后归入 Harness） | 第 1 节、3.1、4.2 |
| D5 | CLI 分发 | 沿用统一分发，另加一个 npm 包（D12 后作为 Harness 的 CLI 形态） | 7.5 |
| D6 | 首次启动分屏 | 去掉，改用现有设置引导介绍 | 4.1、7.1 |
| D7 | Harness 进线上 Web | 不进 | 3.1、4.4 |

**2026-12-01**

| 编号 | 问题 | 决定 | 落实位置 |
| --- | --- | --- | --- |
| D8 | 家族产品的安装形态 | Harness、Work、Science 都可作为独立桌面 App 安装，也可作为模块包装进 Coda Bot；两种形态共用同一套源码与 Rust 核心，按构建档组装 | 第 1 节、3.2、7.6 |
| D9 | Coda for Science | 作为家族产品独立出来，单独立项开发；仅桌面 | 第 1 节、4.5、S0 |
| D10 | Work 的协作与平台 | 协作先限定为单人跨设备，多人协作后续单独立项；仅桌面，退出线上 Web | 4.3、7.7 |
| D11 | Harness 定位 | 移除 DSH 兼容；面向专业开发者，界面与易用性同时照顾 vibe coding 用户（2026-12-09 补记：旧兼容层不恢复，本机 DeepSeek Harness 改经 ACP 内核接入，见 7.14） | 4.4、7.2、7.14 |
| D12 | Coda CLI 的去向 | 并入 Harness，作为 Harness 的 CLI 形态；内核名保留 codacli；`cli` 不再是产品 ID | 第 1 节、4.2、第 6 节、7.5 |
| D13 | 实现语言 | 客户端的后端与内核尽量用原生 Rust | 3.3 |
| D14 | Coda for Science 的代码位置 | 放本仓库，共用 Rust 核心、统一版本与发布链路 | 4.5、第 5 节 |
| D15 | 服务端是否纳入 Rust 优先 | 暂不纳入，先不处理；`apps/lite`、`apps/relay` 等服务端继续用 Bun/TS | 3.3 |

## 9. 实施时需同步修改的规范条目

第 7 节每个阶段落地时，在同一次改动中同步 `AGENTS.md` 受影响条目、相关领域文档、目录 `readme.md`、[`docMap.md`](./docMap.md) 与根 `README.md`“产品系列”表。原列出的 M1、M2、M5–M7、W1 与 N0–N1 文档同步条目已全部完成（2026-12-09 核对）；M6 独立 App 对外发布与 N2 按需签名包落地时再补发布与工具组说明。
