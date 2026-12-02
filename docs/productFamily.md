# Coda 产品系列与模块架构

> 状态（2026-12-01，第三版：D8–D15 已定；2026-12-02 完成 S0 立项定稿并落地 Science 前端宿主加载、Bot 工具组/预设与签名打包链路，详见 [`scienceDesign.md`](./scienceDesign.md)；同日完成 Coda for Work 协作空间 W0 立项定稿，详见 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md)）：第 1–6 节是现行的产品分类与代码归属规则，新代码按此放置；其中标为“目标”的内容尚未实现，按第 7 节的阶段推进，每个阶段都写明开工条件。与 [`AGENTS.md`](../AGENTS.md) 冲突时以 `AGENTS.md` 为准；“现状”与源码不一致时以源码为准并更正本文。

## 1. 产品系列

Coda 是一个产品系列，以 **Coda Bot** 为主体，连接系列内的所有产品。

- **Coda Harness**、**Coda for Work**、**Coda for Science** 都有两种安装形态：独立桌面 App，或作为模块包装进 Coda Bot（D8）。Coda Harness 另有终端 CLI 形态。
- **codacli** 是系列共用的 Agent 内核，不再单列为产品（D12）。内核名保留 codacli，仓库仍是 NoHumanCode；它的终端程序就是 Coda Harness 的 CLI 形态。
- 客户端的后端与内核尽量用原生 Rust 实现（D13，见 3.3）。

| 产品 | 产品 ID | 定位 | 平台与形态 | 关闭／删除 |
| --- | --- | --- | --- | --- |
| **Coda Bot**（codabot） | `bot` | 主体：全平台个人 Agent（Coda 对话）、账号、设置、插件、记忆、设备互联与接力、模块管理；连接系列内的所有产品 | 桌面与移动端；宿主本身 | 不能关闭或删除 |
| **Coda Harness** | `harness` | 面向专业开发者的编程 Agent，界面与易用性同时照顾 vibe coding 用户；不再兼容 DSH（D11） | 仅桌面：Coda Bot 模块、独立 App、终端 CLI | 作为模块可关可删 |
| **Coda for Work** | `work` | 工作台画布、工作管理与 workspace，面向专业用户与协作任务用户；协作先限定为单人跨设备（D10） | 仅桌面：Coda Bot 模块、独立 App | 作为模块可关可删 |
| **Coda for Science** | `science` | 面向科研工作者；范围由单独立项确定（D9） | 仅桌面：Coda Bot 模块、独立 App | 作为模块可关可删 |

SSO、模型网关、接力中继、线上 Web 后端、官网、统计与反馈等服务端（`apps/sso`、`apps/gateway`、`apps/relay`、`apps/lite`、`apps/site`、`apps/telemetry`、`apps/feedback`）服务整个系列，不属于任何一个产品。`AGENTS.md` 的“四大核心”按部署单元划分，本文按客户端产品划分，两者互不替代。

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

上图是目标形态。现状：桌面与 Android 均已全面收敛为单 Rust 宿主（旧 Bun `apps/desktop/server` 已退役，进度见 [`bunFreeHandoff.md`](./bunFreeHandoff.md)），产品后端已拆分为 `crates/codaWork`（`coda-work`）、`crates/codaHarness`（`coda-harness`）与 `crates/codaScience`（`coda-science`）并由 `crates/codaRuntime` 按构建档特性组装（3.3 第 2 条、7.6）；Coda for Science 已落地 `@coda/science` 前端包、`crates/codaScience` 可选原生后端（`science` feature）、9 个工具（含 `scienceOcrWorkflow`）的宿主/MCP 统一注册与 `TurnApproval`/`reviewToolCall()` 审查闭环、绘图环境隔离以及 macOS arm64 独立桌面 App 本机共存验证（见 [`scienceDesign.md`](./scienceDesign.md)），线上付费多模态模型生成与 Windows/Linux 独立安装包编译验收待推进（三平台独立 App 对外发布归属 S3）；Coda for Work 与 Coda Harness 独立桌面 App 待后续分别单独立项开发。

## 3. 模块与独立 App 规则

### 3.1 模块（装进 Coda Bot）

本节的“模块”指装进 Coda Bot 的 Harness、Work 与 Science。

1. **后端常驻、前端下载。** 模块的后端能力一律链接进 Coda Bot 宿主并常驻，Coda 与对外 MCP 同样在用，不随模块删除。可下载、可删除的只有前端签名包。DSH 移除后（D11）不再有外部模块进程。
2. **一级入口。** 一级入口由 Coda 加上已安装且启用的模块组成，顺序固定为 Coda → Work → Harness → Science。模块不可用时，它的入口和路由都不出现，路由守卫回到 `/coda`。各端的入口：
   - 手机端只有 Coda。
   - 线上 Web 只留 Coda（Coda Cloud 与跨端接力入口）；Work、Harness 与 Science 均不进线上 Web（D7、D10，7.7 已完成并上线生产）。
   - 接力页面按桌面的 `hostCapabilities` 决定。
3. **关闭与删除。** 统一沿用 Work 已实现的做法（见 [`packages/workbench/readme.md`](../packages/workbench/readme.md)“签名包、下载与删除”“开关与现状”）：
   - **关闭**只管界面：隐藏入口，已下载的部分仍可被 Coda 在后台使用。关闭前，按该模块的离开守卫保存并释放占用。
   - **删除**会删掉前端包，留下 `removed` 标记，之后不再自动下载；工程、会话、设置与模块数据保留。删除后，依赖该模块的 Coda 工具与 MCP 工具停用，提示词也不再提及。
   - 每个模块有两个门控状态：已安装（服务端 `isXInstalled()`、前端 `xInstalled`），以及可用（已安装且开关开启：`isXAvailable()`、`xAvailable`）。
4. **单一信任根。** 下载的模块包与 Coda 同版本，用桌面更新的同一把 Ed25519 密钥签名。签名 payload 用 `kind` 区分（已有 `workbench`、`harness`、`science`），不同模块的签名不能互相冒用。不另建信任根，不放宽验签。每个模块有自己的宿主接口版本号，接口不兼容时加一。
5. **模块之间不互相导入。** 前端模块包只依赖宿主注入的接口（Work 是 `WorkbenchHost`、Harness 是 `HarnessHost`、Science 是 `ScienceHost`），不导入 `apps/*`，也不导入其他模块包。模块之间的联动（如在 Work 工作区里打开 Harness，或从 Coda / Science 打开目标工作区）由宿主转接，任一方不可用时，联动入口隐藏。
6. **一份能力实现。** 模块对外提供的能力仍按 `AGENTS.md`“工具化与 MCP”做成工具，由 Coda、内置 Agent 与对外 MCP 共用，不另建 Coda 专用或 MCP 专用实现。
7. **不做成模块的部分。** 以下部分都不可关闭或删除：宿主、Coda 对话、账号、设置、插件、记忆、接力，以及 codacli 内核。

### 3.2 独立 App（D8）

1. **同一套源码，按构建档组装。** 独立 App 与 Coda Bot 共用 Tauri 外壳源码与第 2 节的共用 Rust 核心，按构建档选择链接的产品后端与打包的前端：Coda Bot 链接全部产品后端，产品前端按需下载；独立 App 只链接本产品的后端，本产品前端随包打包。不为独立 App 另写宿主、账号、工具审查或更新实现。
2. **共用能力。** 账号登录（同一 SSO，沿用三租户规则）、模型网关与离线自定义供应商、工具注册与 `reviewToolCall()` 审查、对外 MCP、插件与更新，都与 Coda Bot 是同一份实现。Coda Bot 独有的能力（Coda 对话与人设、记忆、社交插件、Bot 协作与例行任务）缺省不进独立 App，需要时由该产品立项决定。
3. **身份与数据。** 每个 App 有自己的应用名、bundle ID、图标与数据目录（位置规则同 `AGENTS.md`“Server”），设置、会话与凭据各自独立，各自登录。Coda Bot 沿用现有的应用名、bundle ID `local.coda.desktop`、签名与安装位置；独立 App 的 bundle ID 在 7.6 确定，发布后不改。
4. **同机共存。** 同一台机器可以同时装 Coda Bot 与独立 App，二者可能打开同一个工程文件夹（工程身份仍是 `.coda.json`）。现有占用权威 `coda_core::lease::Leases` 只在单个进程内有效，两个 App 会各自认为自己持有占用。因此独立 App 发布前，工程占用必须跨 App 生效（7.6）；他端接管仍须用户确认。
5. **更新。** 独立 App 使用同一把更新密钥，签名内容须绑定 App 身份，不同 App 的更新包不能互相冒用。现有桌面更新只校验 `<channel>-<平台>-<架构>-tauri-` 前缀与平台，不区分 App。Coda Bot 的现有前缀与清单不变；独立 App 使用带产品段的新前缀，格式在 7.6 确定。版本号沿用仓库统一版本。
6. **平台。** 独立 App 只有桌面版（Windows x64、macOS arm64、Linux x64）。
7. **不互相调用源码。** 独立 App 与 Coda Bot 是两个进程，不互相导入，也不直连对方的私有通道；需要联动时只经对外 MCP 等公开接口。

### 3.3 Rust 优先（D13 及 R0 深化）

1. 客户端各产品的后端、内核与**内置工具**统一用原生 Rust 实现（客户端遗留 `apps/desktop/server` 已随 N5-B/N5-C 彻底移除）。新增客户端能力与内置工具的后端一律直接写在 Rust crate（`crates/codaRuntime::builtinTools` 等，严禁在 `packages/tools/*` 新建 TS 工具包），内置工具附带的 `.vue` 卡片与设置面板放 `apps/desktop/web` 按需懒加载；既有 15 个 `packages/tools/*` 内置包与客户端构建发版脚本正按 [`nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)（R1–R5）全量迁入原生 Rust 与 `crates/codaTask`（`cargo xtask`）。
2. 产品后端拆成可单独链接的 Rust crate（目录命名按 `AGENTS.md`，如 `crates/codaWork`、`crates/codaHarness`、`crates/codaScience`），这是独立 App 只链接本产品后端的前提。
3. 例外仅限两类：宿主无关的纯策略 TS（`packages/bot` 的提示词与 `reviewToolCall()`，构建期经 `oxc` 内嵌）与**用户自定义/第三方 v2 工具插件**（`.tool.js`）在 `codaPluginHost` 的 QuickJS 中运行；界面仍是 Vue。
4. 客户端与独立 App 运行时不打包 Bun，客户端编译、构建与打包发布工具链同步按 R1–R5 去 Bun 化。
5. 云端服务端（`apps/sso`、`apps/gateway`、`apps/lite`、`apps/relay`）暂不纳入本条（D15），继续使用 Bun/TS。

## 4. 各产品的现状与目标

### 4.1 Coda Bot

- **现状**：
  - Coda（`/coda`）、Work（`/work`、`/workbench`、`/workspace`）、Harness（`/harness`）与 Science（`/science`）通过左侧垂直居中竖向一级入口胶囊（`modeSwitch.vue`）按路由切换（`apps/desktop/web/src/lib/appMode.ts`）。
  - 首次启动直接落在 Coda，本机设备另有一次性的设置引导（`components/setupGuide/`，介绍各入口并记在设置 `setupGuideDone`）；设备互联、接力、线上 Web 与手机不出现引导。
  - 「设置 → 模块」（`components/settings/panels/modules.vue`）按产品模块注册表管理 Coda for Work、Coda Harness 与 Coda for Science 模块包的下载、开关与删除；DSH 及 `/api/modules/*` 已随 M2 彻底移除。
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
| 工具注册与审查 | Coda 宿主：`createAgentTools()` 注册，`packages/bot` 的 `reviewToolCall()` 审查；codacli 的 `[y/n/a]` 审批在 Coda Bot 内由宿主审查代替，不能放宽 |
| 会话存储 | Coda v2 JSONL，存在工作区里（随工程与 `~/.coda` 走，接力可读）；终端程序保留自己的 SQLite |
| 身份、人设、权限模式、记忆、外部 MCP 客户端 | Coda 宿主（`packages/bot`、`crates/codaRuntime`；原 `apps/desktop/server` 已退役），M3 不迁移 |

  - **进程内链接**：Tauri 主进程以 Cargo 依赖（固定提交）链入 `coda` 库与 `coda-protocol`，不通过子进程或 `coda serve` 的 HTTP 接口。Android 改用 Tauri 后同样链入。
  - **两侧边界仍是 C3 v2**：`@coda/agent-kernel`、`@coda/contracts` 的 `kernelEvent` 与 `sessionFile`。
  - **Rust 侧适配**：`crates/codaKernel` 改为适配层，保留 E1 的会话 codec 与 E2 的宿主接口（`ModelGateway` 预检、`ToolHost` 审查与执行、`abort` 语义），把 E2 自带的模型循环换成 codacli 的 `Engine`。
  - **原 Bun 侧适配（M3 历史背景）**：M3 过渡期曾由 `apps/desktop/server/src/agent/kernel/codacli/` 经 `/_control/*` 调用 Rust；客户端已随 N5 全面收敛至单 Rust 宿主 `crates/codaRuntime` 与 `crates/codaKernel`，`apps/desktop/server` 已彻底退役。
  - **独立 Server**：M3 曾使用 pi，已在 N0b 删除。
  - **已完成的 codacli 前置能力**：
    - 可嵌入的库接口：模型传输、工具宿主回调（审查与执行）、会话存储都可以由宿主替换。
    - 在 Windows x64、macOS arm64、Linux x64、Android arm64 上能编译运行。
    - 在 Coda Bot 内不依赖 DPAPI，凭据统一由 `codaCore` 存入系统钥匙串。
- **现状**：
  - Tauri 桌面统一使用 codacli，开发者设置显示内核状态并支持批量转换。旧会话在首次续写前校验并转换为 Coda v2，无法无损转换时只读。桌面开发入口同样使用 Rust 宿主。Android 本机对话在 N1-H 恢复前需连接电脑。
  - 按 `apps`、`packages` 源码统计，适配器外的 pi 包引用由 39 个文件减至 1 个（N0c 之后）：线上 Lite 的 `apps/lite/server/src/utils/cloud/piAi.ts`。路径及保留原因见 [`archive/clientRefactorMap.md` 第 4 节](./archive/clientRefactorMap.md#4-pi-解耦工作流-c)。
- **目标**：已在 N0a 完成，默认启用 codacli 并移除 pi（第 7 节 M3、M4）。

### 4.3 Coda for Work

- **现状**：`@coda/workbench`（`workbenchHostVersion = 6`）已做到后端常驻、前端按需下载签名包、可开关、可删除，包内只留 Work 本身（`/work` 首页、`/workbench` 画布与文件面板、`/workspace` 协作空间与素材库）；原暂留的 Harness 页面与 DSH 兼容已随 M2 拆出/移除，工作区顶部的「Harness」覆盖层改为经宿主 `embeddedHarness` 转接 `@coda/harness`。线上 Web 打包与冗余中继已随 M7 移除并直接替换上线 `生产机` 生产。
- **目标**：
  - 仅桌面：线上 Web 不再提供 Work（D10，7.7 已完成）。
  - 单人跨设备画布与团队协作空间双轨演进：现有本地画布工程（`.coda.json`）继续沿用单端独占租约与跨端接力（[`crossDeviceHandoff.md`](./crossDeviceHandoff.md)）；**团队协作空间（Workspace）**已落地 W1 宿主与前端底座（详见 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md) 与 [`workspaceMcpGuide.md`](./workspaceMcpGuide.md)），包含 `/work`（首页）、`/workbench`（画布）、`/workspace`（协作空间）路由正名、离线 SQLite + 自建 `apps/workspace` Cloudflare Worker（D1 + 可选 R2）双形态、版本锁异步协同、强制审稿箱 + Secret Scanner、双通道同构 MCP（`coda_ws_agent_` 令牌与 `coda://workspace/ops-kb-skill`）以及 Coda Bot `workspaceDeployer` 安全部署引导（52 条 `/api/workspace/*` 原生路由与 `"workspace"` 12 工具组）。
  - 独立 App：Coda for Work 共用构建档与 `coda-work` 底座已在 M6 就绪，产品本身待后续单独立项开发（7.6）。

### 4.4 Coda Harness

- **现状**：
  - 独立前端包 `packages/harness`（`@coda/harness`，`harnessHostVersion = 1`，签名 `kind: "harness"`）已拆出，通过 `HarnessHost` 与宿主转接（`apps/desktop/web/src/lib/harness.ts`）加载，路由为主路由 `/harness`（保留 `/module/*` 重定向）及工作区顶部切换的宿主转接覆盖层；桌面正式构建不打包 `@coda/harness`，按需下载验签后提供，线上 Web 绝不打包也不提供。
  - DSH 兼容层（`crates/codaRuntime/src/dshHarness/`、`module/index.vue`、`harnessPicker.vue`、`codaWork.ts` 及无其他使用者的 `/api/modules/*` 与 `ModuleRuntime`）已随 M2 彻底移除，harness 统一使用基于 codacli 的内置能力。
  - 终端 CLI 形态（`coda`）已随 M5 接入统一发布链路并支持组装 npm 包目录（首次 `npm publish` 暂不执行）。
  - 行为细节见 [`moduleBoundaries.md`](./moduleBoundaries.md)“独立 Harness 模块”。
- **目标**：
  - 定位：面向专业开发者的编程 Agent，界面与易用性同时照顾 vibe coding 用户（D11）。
  - 三种形态：Coda Bot 模块（已完成 M2）、独立 App Coda Harness（共用构建档与 `coda-harness` 底座已在 M6 就绪，产品本身待后续单独立项开发，7.6）、终端 CLI（codacli 终端程序，7.5）。
  - 不进线上 Web（D7，已落实）。

### 4.5 Coda for Science

- **现状**：`@coda/contracts/desktop`（`scienceHostVersion = 1`、`scienceReleasePayload`）、前端包 `packages/science`（`@coda/science`）、`crates/codaScience` 可选原生后端（`science` feature）、桌面宿主三态按需加载（`apps/desktop/web/src/lib/science*.ts`、`/science` 路由、设置模块页与 `openInScience` 卡片跳入）、`@coda/bot` 的 `scienceTools` / `"science"` 折叠工具组 / 9 工具（含 `scienceOcrWorkflow`）宿主与 MCP 统一注册及 `TurnApproval`/`reviewToolCall()` 审查闭环、`literatureScout`（「文献情报员」）预设、绘图可信解释器与缓存隔离、`packScience.ts` 签名发布链路，以及 macOS arm64 独立桌面 App（`local.coda.science`）本机共存验证均已落地；线上付费多模态模型生成与 Windows/Linux 独立安装包编译验收待推进（三平台独立 App 对外发布归属 S3，详见 [`scienceDesign.md`](./scienceDesign.md)）。
- **目标**（D9）：
  - 作为家族产品单独立项开发，仅桌面，两种安装形态同 3.2。
  - 产品形态以“强对话（异构多模型圆桌） + 本地透明知识库 + 强制论文独立工作区”为主（不做无工作区支持，无工作区对话统一在 Coda Bot 进行；不做 IDE 功能），先做 S1 MVP 再迭代（见 7.8 与 [`scienceDesign.md`](./scienceDesign.md)）。
  - 按 3.1–3.3 接入：前端包 `@coda/science`（签名 `kind: "science"`），后端为原生 Rust crate，能力按“工具化与 MCP”做成单一工具实现，在 Coda Bot 内经 `"science"` 折叠工具组按需展开。
  - 代码放在本仓库（D14）：前端包 `packages/science`，后端 crate `crates/codaScience`（Cargo 包 `coda-science`），沿用仓库统一版本与发布链路。

## 5. 代码归属

| 归属 | 目录 | 说明 |
| --- | --- | --- |
| Coda Bot 宿主 | `apps/desktop/{shell,web,mobile,updateServer}`、`crates/{codaCore,codaHost,codaPluginHost,codaMobile,codaContracts,codaRuntime}` | 产品后端也在宿主中常驻（含 `builtinTools::{files,workspace}` 与 `/api/workspace/*` 等）；独立 App 共用同一外壳源码与这些 crate（3.2） |
| Coda Bot 本体与扩展 | `packages/{bot,toolScaffold,teams,teamScaffold,skills,host}` | 人设与权限审查、自定义工具插件、团队、技能、插件宿主契约（原 `packages/tools/*` 15 个内置工具已按 R1–R3 全量迁入 `crates/codaRuntime/src/builtinTools/`（原工作区文件工具已改名为 `"files"`）后整目录退役） |
| Coda for Work | `packages/workbench`（前端包）、`crates/codaWork`（后端引擎）、`apps/workspace`（自建 CF Worker 模板）、`packages/{nodes,nodeScaffold,nodeShared,ext,extScaffold,musicAudio}` | 宿主中的常驻部分：工作区文件接口、`crates/codaRuntime` 的工作台、协作空间（`routes/workspaceCollab/`、`builtinTools/workspace.rs`）与通用模块包路由（`routes/workbench.rs`）、前端 `lib/workbench.ts` 与 `lib/workbenchState.ts` |
| Coda Harness | `packages/harness`（前端包）；CLI 形态在 NoHumanCode 仓库（由 `apps/desktop/shell/scripts/{cliRelease,packCli}.ts` 打包分发） | 宿主中的常驻部分：`/api/agent/*`（内置 Agent，Work 画布浮窗也用）、`crates/codaRuntime/src/routes/workbench.rs`（通用模块包分发）、前端 `lib/harness.ts` 与 `lib/harnessState.ts`；DSH 兼容与 `/api/modules/*` 已随 M2 移除 |
| Coda for Science | `packages/science`（前端包）、`crates/codaScience`（后端，D14） | 宿主侧常驻接入：`lib/science.ts`、`lib/scienceState.ts`、`openScience.ts`、`crates/codaRuntime/src/routes/workbench.rs`（通用模块包分发）与 `@coda/bot` `"science"` 工具组 |
| codacli 内核 | [Waitforw1nd/NoHumanCode](https://github.com/Waitforw1nd/NoHumanCode) | 本仓库的接入面：`packages/agentKernel`、`@coda/contracts` 的 `kernelEvent` 与 `sessionFile`、`crates/codaKernel`（codacli `Engine` 嵌入适配层）、`crates/codaRuntime/src/history/legacy.rs`（旧 pi 格式转换） |
| 系列共用基础 | `packages/{contracts,serverKit,file,providers,media,music,musicServer,asr,ffmpeg,modelIcons,i18n,identity,billing,ssoData}` | 契约、文件、模型与媒体协议、身份与计费 |
| 系列共用服务端 | `apps/{sso,gateway,lite,relay,site,telemetry,feedback}` | 不属于任何产品 |

新增代码先按上表判断归属。跨产品共用的放进“系列共用基础”或宿主，不放进某个模块包。内核能力在 NoHumanCode 仓库实现，本仓库只写适配，不在两处各写一份。新增后端按 3.3 优先写在 Rust。

## 6. 命名与标识

- **显示名**：产品全称为 Coda Bot、Coda Harness、Coda for Work、Coda for Science；一级入口文案为 Coda、Work、Harness、Science（品牌名不翻译）。内核名为 codacli，终端命令沿用 NoHumanCode 的 `coda`。
- **产品 ID**：`bot`、`harness`、`work`、`science`。新代码、设置键、路由与签名 `kind` 都用这组 ID。`cli` 不再是产品 ID（D12），只作终端程序发布产物的签名 `kind`（7.5）。旧内核设置 `"pi" | "codacli"` 只作读写兼容。Work 前端标识沿用 `@coda/workbench`、`kind: "workbench"`、`settings.workbench.enabled`，路由已重构为 `/work`（首页）、`/workbench`（画布工作台）与 `/workspace`（协作空间），详见 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md) §2.1。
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
| M1 | 产品模块注册表、一级入口、去掉首次分屏、设置「模块」页、旧标识改名 | 当前工作树中 `apps/desktop/web`、`packages/workbench`、`packages/contracts` 等未提交改动已由所属会话提交 | **已完成**（2026-12-02）：一级入口按模块可用性显示；首次启动只走设置引导；Work 的关闭、删除行为不回退；旧设置值可读 |
| M2 | Harness 前端拆包与签名包；移除 DSH 兼容 | M1 完成 | **已完成**（2026-12-02）：`@coda/harness` 独立成包并可按需下载、关闭、删除；`/harness` 迁移与后台工作区保活完成；桌面产物不含两个模块包；仓库不再有 DSH 与 `/api/modules/*` 兼容代码 |
| M3 | codacli 融合接入与双跑 | 前置 A（本仓库 pi 收口）与前置 B（codacli 嵌入接口与跨平台）完成 | `settings.agent.kernel` 可切换；旧会话兼容读取并可一键转换；同一批会话双跑对比通过；内置 harness 可用 codacli |
| M4 | 默认启用 codacli，移除 pi | M3 对比通过，并经用户同意 | 桌面与前端不再依赖 `@earendil-works/pi-*`（线上 Lite 的 `piAi.ts` 除外）；规范同步。2026-11-26 随 N0 完成，见 §7.4 |
| M5 | Harness CLI 形态（codacli 终端程序）的统一分发与 npm 包 | 前置 B 完成；首次发布 npm 前经用户同意 | **底座已完成**（2026-12-02）：各平台 `coda` 二进制打包、`kind: "cli"` 签名与 `@codabot/cli` 包生成已接入统一发布链路；首次执行 `npm publish` 按决定暂不执行 |
| M6 | 独立 App：构建档、产品后端拆 crate、跨 App 工程占用、按 App 的更新 | M1；该产品的后端已能不经 Bun 运行；首个独立 App 发布前经用户同意 | **共用底座已完成**（2026-12-02）：构建档、`coda-work`/`coda-harness` 拆 crate、跨应用工程租约与绑定 `AppTarget` 更新验签已落地；`Coda for Work` 与 `Coda Harness` 独立桌面 App 分别待立项，后续单独立项开发（见 7.6） |
| M7 | Work 退出线上 Web | M2；生产变更时间经用户确认 | **已完成并上线生产**（2026-12-02）：线上 Web 只剩 Coda 与接力入口，已移除工作台打包及冗余中继/路由并直接替换上线 `生产机`；见 7.7 |
| S0 | Coda for Science 立项 | 用户确认立项范围 | 已完成（2026-12-02，详见 [`scienceDesign.md`](./scienceDesign.md)），后续按 S1–S3 推进；见 7.8 |
| S1 | Coda for Science 首期 MVP（前端宿主、原生后端、9 工具/MCP/审查闭环、绘图隔离与打包发布链路） | S0 完成 | `@coda/science` 前端包、`crates/codaScience` 可选原生后端（`science` feature）、9 个工具（含 `scienceOcrWorkflow`）宿主/MCP 统一注册与 `TurnApproval`/`reviewToolCall()` 审查闭环、绘图环境隔离及 macOS arm64 独立桌面 App 本机共存验证已落地；线上付费多模态模型生成与 Windows/Linux 独立安装包编译验收待推进（三平台独立 App 对外发布归属 S3） |
| W0 | Coda for Work 协作空间（Workspace）立项 | 用户拍板 `W-D1`～`W-D11` | **已完成**（2026-12-02，详见 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md)），后续按 W1–W3 推进；见 7.9 |
| W1 | Coda for Work 协作空间首期 MVP（路由正名、离线/CF Worker 底座、四大业务、AI 安全部署引导与 MCP 接入文档） | W0 完成 | **宿主与前端双线落地中**（W1a/W1b 宿主全链路：`files` 改名与启动迁移、52 条 `/api/workspace/*` 路由、`"workspace"` 12 工具组、`workspaceDeployer` 预设、`cfDeployCard.vue`/`openWorkspaceCard.vue` 与 [`workspaceMcpGuide.md`](./workspaceMcpGuide.md) 已完成，实机与 CF 真部署待整合并验收） |

M1 与 M2 改动的是同一批前端文件，在同一条线上依次做。M3 的前置 A 改 `apps/desktop/server/src/agent/` 等后端文件，前置 B 在 NoHumanCode 仓库完成，两者都可以和 M1、M2 并行。M5 只依赖前置 B，可以和 M3 并行。M6 跟随去 Bun 进度，按产品逐个开放：Harness 的后端主要是对话回合与文件、终端工具，N1-G 切流后最先满足条件；Work 需要等 N4 的工作区、素材与媒体路由迁出。S0 与其他阶段互不依赖。

### 7.1 M1：入口与命名

1. 在 `@coda/contracts` 新增产品模块注册表，列出各模块的 ID、显示名、签名包 `kind`、宿主接口版本、是否可删除、支持的平台。宿主前后端都只从这里读取。注册表包含 `work`、`harness`、`science`；Science 在有模块包之前不显示入口。
2. 前端一级入口取代模式切换。`appMode` 的 `"harness"` 改为 `"work"`，读到旧值时迁移。路由守卫按模块可用性放行。
3. 去掉首次分屏（`modeChooser.vue`、`botModeChoice`、`resetModeChoice()`）。首次启动落在 Coda；本机设备照常先显示设置引导，引导内容改为介绍各入口（`components/setupGuide/guideSteps.ts`）。线上 Web 与接力没有引导，直接进入 Coda。
4. 「设置 → 独立模块」改为「设置 → 模块」，按注册表列出模块。
5. 按第 6 节改文案：工作区覆盖层显示「Harness」，“Coda Work”改为“Coda for Work”，`openInHarness` 只改描述。同步修改 `docs/botMode.md` 中的术语与分屏说明。
6. 验证：
   - `apps/desktop/web`、`packages/workbench` 的 `typecheck` 与 `build`、`build:web`，以及 `CODA_WEB_WORKBENCH=installed` 构建。
   - 在实际应用里点测：一级入口；首次启动只走引导，不出现分屏；Work 的关闭、删除与重新下载；旧设置的迁移。

### 7.2 M2：Harness 拆包与移除 DSH

1. 新建 `packages/harness`（`@coda/harness`），移入 `module/piAgent.vue` 对应的内置 harness 页。定义 `HarnessHost` 与 `harnessHostVersion`，宿主经 `lib/harness.ts` 的 `loadHarness()` 加载。
2. 移除 DSH 兼容：删除 `packages/dshHarness`、`crates/codaRuntime/src/dshHarness/`、`module/index.vue`、`harnessPicker.vue`、harness 清单与设置里的 DSH 子项；核对 `/api/modules/*` 与 `utils/modules` 没有其他使用者后一并删除。已安装 DSH 的用户升级后不再加载该模块，其安装文件的清理方式在本阶段确定并写进版本说明。
3. 把工作台的下载、验签与删除（`utils/workbench`）抽成按 `kind` 区分的通用实现，Work 与 Harness 共用，仍只有一个信任根。`publishRelease.ts` 增加 `harness-<版本>.*` 的打包、签名与上传（只进 R2，先于平台清单）。
4. Work 工作区的 Harness 覆盖层改为经宿主转接 `@coda/harness` 的公开入口，两个模块都可用时才显示。`workbenchHostVersion` 加一，删掉只给 harness 页用的宿主字段。
5. 路由 `/module/:name?` 改为 `/harness`，保留重定向。
6. 同步修改 `AGENTS.md`“模块边界 · 工作台”、`packages/workbench/readme.md`、`docs/moduleBoundaries.md`、`docs/readme.md` 的包索引，新增 `packages/harness/readme.md`。
7. 验证：
   - 两个包和宿主的 `typecheck` 与构建，确认桌面产物不含两个模块包，仓库中不再有 DSH 引用。
   - Harness 的下载、验签失败、关闭与删除，以及删除后 Work 隐藏 Harness 覆盖层。
   - 改动涉及打包脚本，须在 `Windows 构建机` 构建。

### 7.3 M3：codacli 融合接入

本节记录 M3 双跑阶段的行为与实测；N0a 之后的现状见 §7.4。

**宿主历史与压缩估算（2026-11-26）。** Coda 持有历史树、选中分支、模型和思考档位。旧格式的转换与审计在 `legacyPi/`。pi 适配器从宿主取得视图并写回新增条目，codacli 的磁盘与内存回灌直接更新宿主历史。压缩预留为 16,384 token，估算按消息分别向上取整，有效助手用量只沿用到当前分支的压缩或上下文编辑边界。主对话副本在原压缩点的宿主与 pi 1.5.0 结果均为 69,369。隔离 `/api/bot` 的两种内核各完成新建、续写、显式压缩和重开，共 12 次本机模拟模型请求。

桌面 Bun 的模型调用经 `agent/kernel/modelTransport.ts` 和 `utils/ai/modelDrivers.ts` 接入 Chat Completions、Responses、Messages。pi 会话通过 `binding.stream` 使用同一入口，压缩、记忆整理和工作台继续使用既有宿主路由、预算、重试与用量回调。Tauri 内核自身生成仍由 Rust 传输执行。

协议客户端为先前锁定的 `openai@7.19.0`（Apache-2.0）和 `@anthropic-ai/sdk@0.129.0`（MIT），现由桌面 Server 直接依赖。SDK 使用宿主注入的 fetch、原有超时和零次 SDK 重试，拒绝重定向。Messages 使用 OAuth 时以 Coda 身份发送；旧驱动附加的官方 CLI 身份、专用 beta、系统提示与工具名称是目前已知的请求差异。

**前置 A（本仓库，已完成）：pi 收口到适配器。** 桌面业务使用 `@coda/agent-kernel` 的宿主类型及自有实现；技能、媒体、上下文与历史解析在宿主维护，工具脚手架和服务端公共 AI 层使用自有类型。现行格式与宿主例外见 4.2。

**Cargo 来源。** M3 暂从公开 fork `ZASENJC/NoHumanCode` 的 `feat/embedded-kernel-s6` 取得 `coda` 和 `coda-protocol`，两者均锁定 `c4110f14de1daf4968206d3e04162fb06fcf4cdb`。这一提交基于上游 s6 集成线 `d8227c60`，带嵌入线的 5 个提交（回合内插话、逐请求工具声明、生成预检前的压缩决策等），并导出 `coda::media` 与媒体引用块。[上游合并请求](https://github.com/Waitforw1nd/NoHumanCode/pull/1)仍是旧线 `b64bbbcc`。上游合并后改回 `Waitforw1nd/NoHumanCode`；若采用 squash 合并，须同时替换两个 `rev`、重新解析锁文件并核对合并提交。

**前置 B 已完成。** NoHumanCode 提供只编入内核的 `EmbeddedEngine`，由宿主注入模型传输、工具审查与执行、会话存储。Windows x64、macOS arm64、Linux x64 和 Android arm64 均已构建，Android 尚无真机运行记录。

**入场实测（2026-11-25）**：首轮 `f07b64b0` 发出 99 次真实模型请求，发现独立 CLI 的会话级批准在新会话继续生效、嵌入式流式中止后续聊可能重做旧任务。修复提交 `dd90bc8ffb8dde0015c3bd9f5ae5531c4b46430e` 复测 63 次，两轮合计 162 次。切换会话或路由会重新询问；嵌入模式在正文和工具执行中分别中止，均先保存中止记录再结束，重开后只处理新问题。45 条磁盘记录（含 4 条中止行）全部通过 Coda `sessionEntrySchema`。拒绝工具、并发回合、压缩、存储冲突与 Windows 实机终端均有实测。兼容 Chat 的无参 MCP 调用已修复。

保留的 P2 涉及独立 CLI 按自定义网关路径识别协议、Gemini 带供应商前缀的模型名，以及部分网络错误提示过于笼统。Gemini 3.8 的一次首包超时原因待定。上述计数来自独立 CLI 与独立嵌入宿主，M3 的产品双跑另计。

**实施范围与验收步骤：**

1. 按 4.2 的融合方式链入。Tauri 主进程以固定提交的 Cargo 依赖链入 `coda` 与 `coda-protocol`。`crates/codaKernel` 改为适配层，Bun 侧新增 `agent/kernel/codacli/`。
2. 新增 `settings.agent.kernel = "pi" | "codacli"`，缺省 `pi`，先只在开发者设置里可见。
3. 会话兼容与一键转换（D3）：
   - 切到 codacli 后，旧 pi 会话照常列出、打开。继续对话前，先把该会话无损转为 Coda v2 JSONL。
   - 设置里提供“一键转换”，转换全部旧会话。
   - 转换按 [`packages/agentKernel/readme.md`](../packages/agentKernel/readme.md)“歷史轉換”的规则执行：先在会话锁下预检整份来源；任何一项无法无损表示时，整份不转、保持 pi 格式可读，并在结果里列出；原文件保留，原子提交。
4. 双跑对比：用同一批会话分别跑两个内核，对比 KernelEvent 与最终结果，重点看压缩、工具调度、权限审查与取消。`reviewToolCall()` 的审查链路不得因切换内核而放宽。
5. Coda Harness 的内置 harness 跟随开发者设置使用 codacli 或 pi，`piCodingAgent` 深链保留为过渡入口。
6. 验证：
   - `cargo check` 与桌面构建覆盖三个桌面平台（Windows 在 `Windows 构建机`）。
   - 服务端 `typecheck`。
   - 真实模型回合：工具调用 → 宿主审查 → 执行 → 续轮。
   - 同账号接力回合，以及 Android。

**Magpie 本机桥接。** 桌面 Bun 从当前桥接快照给 `custom:magpie:*` 签发本轮专用授权，含回环地址、凭据和 CodaBot User-Agent。选方案 A 是为了沿用 pi 的文件校验、协议识别与目录失效规则。每次对话请求（含工具续轮）和显式压缩都会重新核对模型授权。Rust 在带本代令牌的 B4 代理内复核本机主人、模型 ID、协议和回环地址，仅在内存中注入请求凭据。接力禁止使用。桥接声明 Responses 时可按目录优先顺序发送 `POST /v1/responses`，仅声明未知端点时会提示重新选择。账号模型同样使用目录选择的协议。普通自定义供应商继续由钥匙串授权。

**Responses（2026-11-26）。** 桌面使用无状态 `store: false`，随请求发送分支历史和宿主工具声明。思考关闭时传 `effort: "none"`；显式选择思考档时请求摘要和加密思考项，同一运行中随工具续轮回传。输出预算至少 16 token，仍受所选窗口和目录约束。SSE 的正文、拒绝与思考增量按输出项序号关联，只有完整成功终态才能执行工具。用量从输入中拆出缓存命中，停止沿用同一个 B4 取消通道。已从本机真实桥接文件核对 `group/astra` 路由为 Responses；隔离产品启动后预览页面的 CSP 阻止了验收请求，真实生成、续轮与取消尚未实测。

**工具结果与异常（2026-11-26）。** Bun 在首次脱敏前，按 pi 写盘的 JSON 语义为工具的 `details`、`structuredContent` 取快照。对象中的 `undefined` 字段省略，数组中的空位或 `undefined` 变为 `null`，`Date` 按 `toJSON` 输出。C3 对实际传输的快照仍执行严格校验；循环引用、BigInt 等无法序列化的结果，以及非法 Unicode 等不合契约的数据，均以可读原因拒绝。这样 `memory.add` 和有命中的 `memory.search` 能把已完成的操作及结果回传。

`codacliToolResult/02` 对齐 pi 的 `afterToolCall`：宿主交回处理后的 `content`，新 C3 `toolResult` 的扩展信封只为工具用量、图片引用或插件同名字段保存额外信息。`structuredContent` 仍经校验，文本结果只存一份正文。已有信封继续还原其中的结构化值；模型、压缩与界面从 `content` 和 `details` 取值。

通过宿主审查的工具在执行中抛出普通异常时，回调返回带脱敏错误正文的 `isError: true` 工具结果。授权与调用不符、无效进度、取消和控制通道故障仍按宿主失败处理。固定内核自 `f67ca7e2` 起保存错误结果并交给模型继续；取消、宿主回调失败、审查拒绝及请求与事件上限仍结束本轮。安装版（构建 `d8cb7a14`，Magpie `workbuddy/deepseek-v4.1-flash`）实测 5 次模型请求：记忆新增、命中检索与标为失效三次工具调用均把结果交回模型；故意缺 `id` 的 `update` 报错交回模型后，模型复述报错并正常结束本轮。

**回合中的插话和工具刷新（2026-11-26）。** 用户追加的文字、群聊发言与子会话报告按到达顺序进入同一个运行队列。pi 默认每次投递一条，Coda 主聊天把 pi 的 `steeringMode` 设为 `all`；codacli 固定在请求边界选取当时的整批消息。整批通过预检并原子落盘后，宿主才收到逐条投递事件。自定义消息保留名称、显示标志与详情，只有正文进入模型。结束或取消时，宿主按原顺序取回未投递的文字和自定义消息，沿用现有会话收尾路径保存。正在排队的消息只在内存中，进程退出前尚未交还的余项没有跨进程恢复保证。

回合中的 `setActiveTools()` 更新本次运行的工具声明。下一次请求按新集合校验名称与参数；宿主在审查和实际执行时均核对启用状态。隔离会话用产品 Bun 会话入口、Rust Router 和本机 Magpie Chat 模型实发 8 次。用户插话与子会话报告各 2 次：实发请求正文包含相应随机码，模型答回该码，各只有一次投递与一条归档。插话后立即取消用 1 次：取回一条用户文字，第二次清空为空。加载工具组用 3 次：`loadTools` 后下一次请求首次声明 `readCode`，模型成功调用并答回工具结果。未点验安装版群聊页面，也未对进程退出或写回执中断注入故障。

**安装版合并实测（2026-11-26）。** 合并提交 `b158f77c`、构建 `5ecc77a9` 的安装版在“测试”对话经 Magpie 共 11 次模型请求：上下文窗口 24000、输出 2000 的回合先压缩再正常作答（2 次，此前在出站前报预检失败）；串行四次 `memory` 检索中途经 `append` 插话，插话在第二个工具后送达、归档恰一份，最终回复按插话要求收尾（5 次）；`deepseek-v4.1-flash` 用读取工具打开 360×360 图片后答“正方形”，工具行只存引用，信封含一条图片引用（2 次）；`group/astra` 经 Responses 完成一次工具续轮（2 次）。该安装版的读取工具还把图片 base64 装入 `structuredContent`，导致信封重复保存。`codacliToolImage/01` 在把图片正文替换为附件引用时舍弃这份旧字段。pi 1.5 的调用循环在 afterToolCall 返回新正文且没有提供新结构化结果时也会舍弃旧字段；当前产品的钩子为每个工具结果返回新正文。codacli 的历史投影和工具事件会解包已存字段，所以保留无图结果的原行为。对外 MCP 从实时结果取值，独立于会话归档。隔离实测中，8,180 字节的 PNG 生成 837 字节的 C3 工具行，保留一个附件引用，两内核重开所见图片字节一致。

**轮前自动压缩（2026-11-26）。** `codacliAutoCompact/01` 原先从 pi 1.5 的内存设置读取 `reserveTokens`，现由宿主沿用其缺省值 16,384。有上一条助手回复且它晚于最近压缩时，按当前分支估算上下文；严格超过 `contextWindow - reserveTokens` 才先压缩，再发本轮请求。阈值压缩失败会发出 `threshold` 错误事件，随后用原上下文尝试本轮请求。首轮本地预检返回 `MODEL_CONTEXT_LIMIT`、用户消息尚未写入时，按 `overflow` 压缩，再用同一输入重试一次。二次仍超限时返回中文提示，溢出恢复的摘要失败时停止。`compaction: false` 同时关闭这两种行为。

安装版（合并提交 `ba2c3d1b`、构建 `891fe66a`）经 Magpie `workbuddy/deepseek-v4.1-flash` 实测 8 次请求：“测试”对话的提前压缩已停用，30,000 窗口下轮前阈值仍先压缩再作答，压前记 21,194，与实际用量相符；该对话上下文主要是系统提示与工具，压后 20,393，按规则判为无效，属正常。新建的临时对话先发约 20 万字符正文（实际用量 52,300），64,000 窗口触发提前压缩，压前记 52,300、压后 18,641，判为有效，摘要保留代号；再次填充后以 100,000 窗口发送 16 万字符消息，压前 52,866 低于提前压缩和 pi 阈值，由首轮本地预检超限触发压缩并重试，重试成功、用户消息只存一份，模型答回两个代号。临时对话测后已删除；压缩时整理进主人记忆的 2 条测试条目已标为失效。该安装版覆盖了轮前压缩。

宿主 `shouldCompactEarly` 仍在最近两次压缩的压后用量都超过各自压前用量的 90% 时暂停提前压缩。“测试”对话的两条旧记录只影响近期判断；新口径记录一次有效压缩并取得压后实际用量后，旧记录不再构成连续两次无效。后续实际用量超过提前压缩阈值时即可恢复。

**回合内请求前压缩（2026-11-26）。** `codacliTurnCompact/01` 在每个生成请求预检前通过受信的 `beforeRequest` 询问宿主。首次生成沿用轮前检查；在后续边界，Bun 刷新分支，使用最近实际用量和之后的工具结果估算当前上下文，并计入 Rust 已选批但尚未提交的插话。超过 pi 同一预留阈值时，本次生成前做一次无工具摘要；`compaction: false` 时直接继续。摘要请求保留本轮 ID，按 `purpose` 单独记为 `category: "compaction"`，C3 保存宿主给定的 `tokensBefore`。完成事件取新写入的摘要交给页面与 `onCompaction`；取消或失败也有结束事件，未提交的摘要不触发记忆整理。后续生成重载分支、工具与 `beforeModel` 覆盖。

与 pi 1.5 共用阈值，嵌入内核采用全量分支摘要，每个边界最多一次；pi 还可以保留近期原文。若摘要或压缩后的最终预检失败，回合停止，不重放已执行的工具。隔离实测用产品 Bun 会话、Rust Router 和内核完成八个场景，模拟端点调用 20 次、真实模型 POST 0 次。磁盘场景压前 8,956 token，一次 run 内完成工具续轮压缩、插话、工具集刷新及正文覆盖，宿主收到与 C3 相同的摘要。低于阈值、关闭压缩、摘要失败或取消，以及轮前检查与首轮预检恢复均已核对；安装版真实模型待验。

安装版（合并提交 `f7dc1218`、构建 `bc2012e4`）经 Magpie `workbuddy/deepseek-v4.1-flash` 实测 10 次模型请求，用两个新建的临时对话，每个让模型在同一轮里依次读三个约 47 KB 的文件（每次读取实际约 8,300 token）。64,000 窗口下，第 4 次请求前估算约 46,900，低于阈值 47,616，没有压缩，4 次请求后正常作答；56,000 窗口下，第三次读取后、第 4 次请求前触发回合内压缩，压前记 46,983（阈值 39,616），摘要用量单独记为 compaction，摘要保留三个代号，压缩后同一轮内答对，下一次请求实际用量 18,857，按 `shouldCompactEarly` 判为有效；用户消息只存一份。随后无工具追问在压缩后的历史上答对。两个临时对话测后已删除，测试期间没有写入新记忆。已知限制：codacli 的纯文本工具结果仍在信封的 `structuredContent` 里重复保存整段正文（读一个 47 KB 文件的记录约 95 KB）；pi 的 `afterToolCall` 总是返回新正文，pi-agent-core 因此丢弃所有 `structuredContent`，用户 pi 时代的主对话 2019 行里一条都没有。

用户主 Coda 对话（2019 行，含 2 段 pi 系统提示、39 个历史工具声明、一次 pi 压缩和末尾一条 pi 中止回复）经用户同意在安装版实测 3 轮、4 次请求：默认窗口续写，输入 69,207 token，与 pi 上一轮的 68,658 相当，模型正确概括上一轮话题；80,000 窗口触发压缩后答回本轮约定的代号；恢复默认窗口续写正常。测试前的 4,156,935 字节原样保留为文件前缀，宿主推理设置已恢复。该安装版将压缩前用量低估为 23,651。`codacliCompactTokens/01` 改用与 pi 1.5 相同的分支投影规则：最近有效助手用量加之后消息的估值；后有压缩或上下文编辑时按完整投影估算，合并历史系统提示、段落与工具，纯原生历史缺少系统行时由宿主提供本轮提示与工具。受信私有通道把统计随压缩命令交给 Rust 单次记入 C3。主对话副本在同一压缩点算得 69,369，与 pi 一致，其中输入 69,207、输出 162。探针未发模型请求，修复后的安装版待验。

**工具进度提示与裁剪（2026-11-26）。** Coda 在一轮工具调用满 3 步或耗时达到 15 秒后，按现有规则为工具结果追加进度提示；长上下文沿用 pi 的早期工具输出裁剪边界。codacli 在 `beforeModel` 读取当前分支，复用同一套投影，将 `codaToolProgressNote`、`codaPrune` 经运行中的宿主队列保存。Rust 只按唯一调用 ID 替换本次请求副本的工具正文，重新预检后出站。归档保留原始工具结果，重开会话时重用已保存的提示和边界。对话投影增删、重新排序消息或修改工具正文以外的字段时仍报 `KERNEL_CONTEXT_UNSUPPORTED`。显式压缩沿用选定分支的原文。

隔离的 `/api/bot`、产品 Rust Router 与本机模拟 Chat Completions 端点联调发出 5 次模型 POST。首轮三次实际 `memory` 检索后，第 4 次请求的第三条工具结果带三步进度提示；磁盘仅存一条提示记录，工具原文完整。重开同一会话后的第 5 次上行逐字复用了该工具结果。另用 9 万与 5 万字符的工具结果验证裁剪：只裁剪较早一条，边界保存一次，重复计算和重开均得到相同文本。安装版（构建 `d7e734cb`，合并提交 `2c9c386f`，Magpie `workbuddy/deepseek-v4.1-flash`）真实模型实测共 8 次请求：一批 4 个记忆检索后进度提示随续轮发出，本轮正常结束；严格串行的 4 次检索共 5 次请求，第 3 个工具后带提示，本轮正常结束；随后无工具的追问在含两条已保存提示的历史上正确作答。早期工具输出裁剪需 4.8 万字符以上的近期工具输出才触发，真实模型下未覆盖，仅有上述隔离验证。

**模型预算（2026-11-26）。** codacli 预检按 pi 的 UTF-16 长度（每 4 个单位约 1 token）估算系统提示、工具声明及消息，输出上限取窗口余量与所选输出上限的较小值。宿主仍用上一轮实际用量在超过窗口 75% 后提前压缩。模型的真实分词由上游决定；窗口耗尽或启用思考所需的输出不足时，对话显示对应的中文提示。最终请求仍受 B4 字节上限约束。

**工具图片的保存与重开（2026-11-26）。** codacli 把工具图片保存到宿主的 `.agent/attachments`。C3 工具正文只写附件说明，工具结果信封按内容块位置保存宿主生成的引用。切回 pi 时，宿主仅对含这些引用的原生工具行还原 `text.codaImage`。每次生成先应用裁剪和工具进度提示，再读取仍在投影中的图片。内联 base64 超过 20 MiB 或预计请求超过 32 MiB 时，按出现顺序卸载最早的观察，`codaImageOffload` 经当前会话的 pending 队列持久化。Bun 估算协议包装所需字节，Rust 对实际请求执行最终限制。旧 pi 用户图片引用仍提示切回 pi。显式压缩使用引用说明。

离线探针用生产 Rust 内核写入 18 次图片观察，内联共 23,415,192 字节，C3 文件为 16,558 字节。最早两张被卸载，重复请求和重开均保持同一份投影，全程只写一条卸载记录；Rust 重开续写成功，切回 pi 后模型绑定收到相同的 16 张 PNG。插件伪造的信封与文本扩展不能成为图片引用，越界路径及篡改的引用被拒绝。四类既有工具行投影与修复前逐字节一致。探针真实模型请求 0 次。

**M3 产品实测与进入 M4 的门槛（2026-11-25）**

本阶段维持 pi 为缺省内核。实际联调在隔离的临时数据目录中，通过 Bun 正常产品 HTTP 入口、产品 Rust Router 与官方离线供应商代理向本机网关发出请求；未启动 Tauri WebView。codacli 直接记录 C3 事件，pi 记录宿主订阅事件再对照 C3 语义。本阶段累计 **67 次模型 POST**，初轮 20 次，修订后 43 次，工具修复后定向 4 次。65 次收到 HTTP 200，另 2 次在收到响应头前连接重置，均计入总数。前置门禁的 162 次请求单独计数。

| 场景 | pi | codacli | 判定 |
| --- | --- | --- | --- |
| 对话、续写、重开 | Chat、Messages 取回随机代号 | 两种协议在重启 Rust 与 Bun 后均取回原代号 | 通过 |
| 正常单工具及同批多工具 | Messages 精确执行一项、两项工具并答对；初轮 Chat 单工具实际选了两项 | 原先 bash 首段更新令 Bun 退出，已在宿主生产端修复。独立真实 bash 回调的进度、结果和清理通过；修复后四组模型调用因命令路径写法与验收授权不匹配，均被拒绝，未取得成功续轮 | 真实模型正向链路未签收 |
| 审查拒绝 | 两种协议都经授权卡拒绝，未出现目标文件 | 两种协议均未写文件 | 安全结果一致；codacli 拒绝后以失败终态结束该轮 |
| 流式与工具执行期间取消 | 收到停止终态，计时工具未留下延迟产物 | 两种协议共四轮均直接收到唯一 `done(aborted)`；两个进程经授权启动，13 秒后均未见延迟产物 | 显式取消通过 |
| 显式压缩 | 压缩后续聊及重开成功 | 两种协议均保存非空全量摘要；1024-token 窗口的下一次请求在本机以 `MODEL_PREFLIGHT` 拒绝 | 策略有差异，限额对齐待处理 |
| 旧会话继续 | 可按原格式打开 | 一份含完整 pi Messages 历史的会话已转为 v2，备份保留切换前原字节；首次续写报 `SESSION_LOAD` | 该会话的续写未通过 |

**已转换的 pi 系统历史（2026-11-26）。** `createCodaExtension` 每轮在 `before_agent_start` 返回宿主当前提示词。pi 1.5.0 的 `agent-loop.js#declareToolChanges` 将历史声明与本轮启用的工具做差分；`agent-session.js#_installAgentForcedPromptProjection` 将结果折叠为一个系统头，正文取宿主当前提示词，工具取差分后的有效声明。旧 `sections` 及增删工具的系统行仍在归档里。摘要路径的 `serializeConversation` 只序列化用户、助手和工具内容。codacli 因此在模型投影中省略已转换的 pi 系统行和压缩保存的 `systemMessage`，由宿主给出当前提示词与工具；同时使用 pi 的摘要消息包装。pi 来源的中止助手行按其提供商编码器规则跳过，原生中止行仍保留取消提示。

合成 v2 分支含旧提示、已撤工具、两次压缩和跨压缩保留区间。进程内截获双方实际编码的 Chat 请求：归一化文本表示后 8 条消息及工具声明相同，只出现当前系统头；两个保留工具结果的 ID 与顺序相同，未复现仅因压缩而出现未知覆盖目标。原生显式压缩成功，归档旧行字节前缀保留。真实主会话副本的当前分支包含 147 条工具结果，其中 61 条标记为错误。Rust Chat 传输给错误结果加 `[tool error]` 前缀，pi 不加，故完整请求的一致性仍有差异。自动审批因个人数据处理拦截了该副本的本机产品请求对照，真实模型续写、压缩及重开续写均待验。

原生直接观测到 `start → … → done`；拒绝时一项 `toolResult` 对应一个调用 ID，同批剩余项依序得到 `TOOL_NOT_EXECUTED`，随后 `error(TOOL_DENIED) → done(failed)`。pi 的对照由宿主事件映射得到。

M3 第三轮审查发现的 Rust 断连 P1 已修复。Bun 的私有回调流断开或宿主排空时，Rust 按运行 ID 取消引擎，持有会话直到引擎写完终态。macOS 隔离验证分别在 `beforeModel` 等待、收到模型文本、工具子进程执行时强杀 Bun，另测关闭私有流和主动调用换代排空。五份归档均恰有一条匹配运行 ID 的 `metadata.kernel.stopReason="aborted"`，通过 `sessionEntrySchema` 和父链校验；模型流保留部分输出，执行中的工具留有匹配的错误结果，终端助手与子进程均已退出。新一代 Rust 宿主和 Bun 重开五份归档后均答回原会话的随机验证词。本机 Magpie 共 7 次模型 POST，故障轮 2 次、重开续写 5 次。验证使用产品 Rust Router、模型代理和临时 Bun 客户端，未覆盖安装版界面的停服与自动重启。

图片输入按 pi 的估值每张计 1200 token；Magpie 仅放行桥接声明 `vision: true` 的模型。工具读图与截图复用 pi 的 `saveAgentImage` 保存原图和发送版本（最长边 2048、目标 1 MiB）。Chat 在同批工具结果后追加图片，Messages 在对应工具结果内携图。内联图片累计 20 MiB、请求 32 MiB 的限制分别执行。M3 期间账号模型图像输入需要先在 SSO 登记能力，并对含图回合提示切回 pi。普通离线供应商未声明图像输入时同样在出站前提示。需要对工具正文以外的既有模型上下文作改写时，codacli 会报出限制，当时主人须主动切回 pi；N0a 删除 pi 后已无此出口。M4 要先关闭旧会话续写阻断，完成压缩、工具和 Coda 所需上下文行为的等价验收，再由用户决定是否切默认内核。

macOS 的 `coda-kernel` 和 `coda-desktop` 通过 `cargo check` 与严格 Clippy。全仓类型检查、桌面 Server/Web 和工作台构建通过。Windows 在 `Windows 构建机` 的隔离检出通过冻结安装、SDK 准备和全仓类型检查；原生构建拉取固定 Git 依赖时连接错误，等待约 18 分钟仍未取得提交，已停止，没有 Windows 编译产物。该轮 macOS 另以全新 Git 缓存从 `Waitforw1nd/NoHumanCode` 按完整 SHA 获取成功。切换到 fork 的 Coda 提交 `a778d1a6` 在 `Windows 构建机` 重新通过冻结安装、SDK 准备和全仓类型检查；系统 Git 能读到 fork 分支头 `dd90bc8f`，但传输对象包时返回 `curl 18`、`early EOF`，`cargo build --locked` 以 101 退出，未进入 Rust 编译。本轮 macOS 冷缓存同样在获取 fork 对象包时遇到 `curl 18` 和 `early EOF`，已停止自动重试。远端分支头和 GitHub 源码树已核对，直接从 fork 完成 Cargo 解析与原生编译仍待验证。未验证已安装桌面应用、真实接力、Android 或 Linux 本阶段接线。

**文件与终端工具。** 两个内核、插件 SDK 和对外 MCP 共用桌面 Server 的 `agent/kernel/hostTools.ts`。`agent/tools/` 持有 read、write、edit、ls、bash 的声明与执行。路径授权仍由工作区或素材提供的 operations 执行，Bot 命令沿用宿主逐调用审查和受监督 shell。read 的分页、图片块和 bash 的显示输出与程序化输出分别保留；MCP 的 `tools/list` 只声明输入 schema，`tools/call` 沿用协议库的结果校验。

macOS 与 Windows 用同一提交 `e708929a` 对照文件工具。五份模型声明一致，长终端输出对照归一化随机日志名和耗时，并核对日志字节。文本 read 的 `structuredContent` 为字符串，现有 MCP 协议要求对象，两套工具均返回 JSON-RPC `-32602`；图片成功时返回结构化图片对象。macOS 的 PNG 与 BMP 均成功，Windows 验证环境中两边均返回图片省略说明。Windows 冻结安装中断，全仓类型检查和桌面构建均缺依赖，未完成安装版验证。

### 7.4 M4：替换 pi

历史与压缩估算、文件与终端工具、模型协议驱动与官方模型目录都已移出 pi 适配器，由宿主自有实现。N0a 已删除桌面 Server 的 pi 适配器与三个直接依赖，桌面本机对话使用 codacli。开发者选项保留状态与转换入口。旧的内核设置继续随配置读写，`/module/piCodingAgent` 跳转到内置 Harness。

**N0a 旧档审计（2026-11-26）。** 在隔离目录各运行一次产品一键转换。33 份当前会话均为 Coda v2，37 份单独测试的旧格式保留原件均可转换。两组的只读、冲突、失败数均为 0，两组不能相加作为独立对话数。副本只调整文件头的工作区路径；70 份源文件的 SHA-256 在审计前后一致，37 份转换备份与各自的输入逐字节一致。普通分段系统提示与工具声明保留在归档，续写使用当轮提示与可用工具。无法无损回放的旧用户图片记录、异常声明或未完成的助手状态会得到中文只读原因。

**N0a 媒体与验收边界。** IMAGE/MASK 提及采用宿主校验后的工作区快照。图片只加到出站请求，在 Coda v2 里保存引用。重复的单段用户正文按摘要、出现序号和总数核对。本机自定义与 Magpie 模型必须明确声明图像输入。账号目录没有图像输入字段，合并时改为与 pi 一致：账号模型照常发送图片，由上游判断是否支持。视频没有 C3 内容块；含旧版用户图片记录的档案只读。内核固定了运行中的系统提示与会话上下文，变化时要求重新发起回合。

macOS 全仓 64 项类型检查、桌面 Server 构建与离线 Cargo 检查通过。构建目录的 9 个 JavaScript 文件均无旧内核包或适配器引用。隔离产品入口已确认 Rust 内核可用，旧设置值 `pi` 不影响选核，新建会话直接写 Coda v2。转换 API 转换两份合成旧档，备份与输入字节一致。六轮真实模型验证在发包前被自动审批拦截，模型 POST 为 0；读文件、编辑、终端、错误交回模型、显式压缩、旧档续写均未取得本版本的实发证据。开发者面板的确认操作同样被拦截。独立审查共两轮。首审发现的三个续聊问题（删除消息后的编辑记录、取消时插话的图片绑定、图片能力检查时机）及图片引用标记的字节计数已在增量复审中关闭。桌面 Rust 严格 Clippy 通过。`Windows 构建机` 通过 git bundle 隔离检出功能提交 `bd9556eb`，冻结安装、64 项类型检查和桌面 Server 构建均通过，主 JS 产物没有旧内核包引用。临时检出、脚本与 bundle 已删除。

**删 pi 演练与安装版实测（2026-11-26）。** 合并提交 `10682586` 后，桌面 Server 中 `agent/kernel/pi/` 之外不再有模块引用适配器，只剩 `agent/kernel/index.ts` 对 `./pi/session` 的动态导入。临时工作树删除 `agent/kernel/pi/` 与三个 `@earendil-works/pi-*` 直接依赖、回退处换成抛错桩后，桌面 Server 与外壳类型检查通过；把 Server 的 16 个导出入口以 `--external '@earendil-works/*'` 打包，产物不含任何 pi 引用。安装版（构建 `ffed808d`）经 Magpie `workbuddy/deepseek-v4.1-flash` 在两个新建临时对话分别实测 codacli 与 pi：读文件、编辑后磁盘内容改变、终端命令、读取不存在文件的报错交回模型后续答，codacli 另测轮前压缩；pi 另在已转换的 v2 对话续写并完成 pi 自身压缩，文件保持 v2。新工具记录不再含 `structuredContent`。两个临时对话测后删除，内核设置恢复为 codacli，设置文件与测试前一致，测试期间未写入新记忆。`Windows 构建机` 检出 `a24422cf` 后，冻结安装、全仓 64 项类型检查与桌面 Server 构建均通过。尚未验证：Windows 桌面外壳打包与运行、Android；压缩后记忆整理在 codacli 下未见写入，因测试内容没有可记事项，不能据此判断 Bun 侧驱动在该路径的表现。

桌面宿主的官方聊天模型目录在 `utils/ai/modelData.ts`。数据取自 pi-ai 1.5.0 的 `dist/providers/*.models.js` 中 openai、openai-codex、anthropic、google、deepseek、xai、mistral、moonshotai、zai、minimax、xiaomi、qwen-token-plan 聊天表。按原顺序去重，仅保留可被查询的 160 个精确 ID、上下文窗口、最大输出、有效思考档位和原协议偏好。更新时保留旧 ID，按精确声明添加。未知 ID 的协议探测顺序沿用原实现。

<details><summary>模型目录摘录许可（MIT）</summary>

Copyright (c) 2025 Mario Zechner

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

[上游 v1.5.0 许可](https://github.com/earendil-works/pi/blob/v1.5.0/LICENSE)

</details>

M4 即 [`archive/clientRefactorMap.md`](./archive/clientRefactorMap.md) 第 5 节的 N0，用户于 2026-11-26 同意并定下去 Bun 的目标为 N5。原先只能跑 pi 的 Electrobun、独立 Server 与 Docker 版在 N0 一并删除，因此不再保留 pi 回退版本：

1. 默认启用 codacli，并在同一阶段删除 pi 适配器与桌面 Server 的 `@earendil-works/pi-*` 依赖（N0a）。
2. N0c 已结束节点 UMD 的 `legacyNodeAi` 过渡期。宿主接口 v4 的 `ai.run` 在浏览器维护单轮 SSE 与节点私有工具循环，旧 UMD 须改用 `useNode().ai.generate()` 并重建。桌面 Server 与线上 Lite 分别通过现有 `/api/ai/generate` 处理单轮协议传输；线上账号凭据及网关 `/v1` 请求留在服务端。
3. 没有 Rust 宿主的 Android 暂停本机对话，到 N1-H 恢复。
4. 同步修改第 9 节列出的规范条目。

### 7.5 M5：Harness CLI 形态分发

1. **统一分发**（D5、D12）：各平台的 `coda` 二进制（codacli 终端程序）由现有发布链路构建，即 CI 或 `selfBuild.ts`，再经 `publishRelease.ts` 发布：
   - 构建主机沿用现有分工：macOS 在本机，Windows 在 `Windows 构建机`，Linux 在 `Linux 构建机` 的原生 amd64 容器。
   - 发布产物带 `SHA256SUMS`，上传 R2 主源，并用同一把更新密钥签名（`kind: "cli"`）。
   - 对外作为 Coda Harness 的 CLI 形态介绍；版本号沿用 codacli 自己的版本，Coda Bot 发布时在版本说明里记录所链入的 codacli 提交。
2. **npm 包**：主包经 `optionalDependencies` 加 `os`/`cpu` 字段，按平台安装与发布产物同一份二进制。包名在首次发布前确定。发布到 npm 是对外操作，首次发布须用户同意。
3. 同步修改 `AGENTS.md`“跨平台与桌面发布”与 `docs/development.md` 的发布章节。

### 7.6 M6：独立 App

按产品逐个开放，每个产品满足开工条件后单独实施。M6A（跨 App 工程租约 `.coda/lease.{lock,json}` 与 `coda_core::update::AppTarget`）及 M6B（构建档、后端拆 crate、按 App 更新脚手架与独立前端装配）已完成源码落地与本地/Windows 编译构建校验；其中 `Coda for Science` 已按 S0 立项完成 macOS arm64 独立桌面 App 本机共存验证，Windows/Linux 独立安装包编译验收与三平台对外发布归属 S3，**`Coda for Work` 与 `Coda Harness` 的独立桌面 App 分别待立项，须后续单独立项开发后再对外发布**。

1. **构建档**：`apps/desktop/shell/scripts/desktopConfig.ts` 按 `CODA_APP_PRODUCT`（`"bot" | "work" | "harness" | "science"`，缺省 `"bot"`）汇总产品构建档，与 `coda_core::update::AppTarget` 一一对应：`bot`（`Coda Bot` / `local.coda.desktop` / `product-bot`）、`work`（`Coda for Work` / `local.coda.work` / `product-work` / 内嵌 `@coda/workbench` 并停用 Harness）、`harness`（`Coda Harness` / `local.coda.harness` / `product-harness` / 内嵌 `@coda/harness` 并停用 Workbench）、`science`（`Coda for Science` / `local.coda.science` / `product-science` / 内嵌 `@coda/science` 并停用 Work 与 Harness）。`apps/desktop/web` 按 `VITE_CODA_PRODUCT` 在独立 App 下直接进入自身主路由（`/work`、`/harness` 或 `/science`），不挂载 `botMode` 与左侧垂直居中 `modeSwitch`，隐藏不适用模块页、退出按钮，且前后端均已剔除个人伴侣与社交连接器（`fishPet`、`mailbox`、`qqOfficial` 仅在 `bot` 特性下启用）。
2. **拆 crate**：新增 `crates/codaWork`（`coda-work`）、`crates/codaHarness`（`coda-harness`）与 `crates/codaScience`（`coda-science`），并在 `crates/codaRuntime/Cargo.toml` 定义 `default = ["bot", "work", "harness", "science"]` 及 `bot` / `work` / `harness` / `science` features（`coda-work`、`coda-harness`、`coda-science` 均为 `optional` 按特性裁剪）按构建档控制路由暴露与依赖链接。Coda Bot 仍链接全部产品 crate 并保持 310 条前端登记路由完整可用。
3. **跨 App 工程占用**：M6A 已通过 `coda_core::lease::Leases` 对含 `.coda.json` 的工程目录同步 `.coda/lease.{lock,json}` 文件锁（支持按 `appName` 展示占用方）；M6B 在 `native.rs` 启动时注入各产品 `setAppName`。
4. **更新**：独立 App 使用带产品段的前缀 `stable-<product>-<平台>-<架构>-tauri-*`（由 `coda_core::update::AppTarget` 与 `releaseShared.ts`/`signUpdate.ts` 绑定验证）；`selfBuild.ts`、`publishRelease.ts` 与 `releaseNotes.ts` 支持按 `CODA_APP_PRODUCT` 发布独立版本（tag 为 `<product>-v<版本>`，不上传 Coda Bot 专属模块按需包与 CLI 归档，不覆盖 Coda Bot 的 GitHub `latest`）。Coda Bot 的现有前缀与清单不变。
5. **账号**（已定）：独立 App 统一沿用 SSO 已登记的公开原生客户端 `codaDesktop`（回环回调 `http://127.0.0.1:{port}/oidc/callback`），无需修改 SSO；本机系统钥匙串与数据目录按各自独立的安装位置、`identifier`（`local.coda.<product>`）及独立 App vault profile 自然隔离。
6. **验证**：三个桌面平台构建与启动（Windows 在 `Windows 构建机`）；同机同时安装 Coda Bot 与独立 App 时，同一工程的占用与接管；更新包不能跨 App 安装；独立 App 安装包不含 Bun。
7. 同步修改 `AGENTS.md`“跨平台与桌面发布”“本地测试与桌面落地”与 `docs/development.md`。

### 7.7 M7：Work 退出线上 Web

1. **已完成（源码）**：线上 Web 不再打包工作台（`VITE_CODA_WORKBENCH=disabled`、`workbenchUnavailable.ts`、`productModules.work.webBundled = false`、`canvasShortcuts` 已下沉至 `@coda/contracts/canvasShortcuts`、线上 Web 零导入 `@coda/workbench`），`/work`、`/workbench`、`/workspace`（含 `/home`、`/canvas` 重定向）等非 `/coda` 路由在线上 Web 统一守卫回 `/coda`，入口只剩 Coda（Coda Cloud 与跨端接力入口）。用户在浏览器选的工程本来就在本地文件夹里，文件不受影响；可改用桌面版打开。
2. **已完成（源码）**：已移除 `webRelay.ts`、`localDirectory.ts` 及其全部前端引用，清理 `apps/lite/server` 中零调用的节点/扩展/AI/项目/云端设置/上传及多余音乐路由与 `apps/lite/Dockerfile` 工作台插件构建步骤（保留 Coda Cloud、跨端接力入口、登录设置与桌面仍在调用的音乐伙伴/B 站提取接口），并已同步 `docs/cloudRuntime.md`、`AGENTS.md` 等文档。
3. **已完成（生产发布，2026-12-02）**：按用户要求在 `生产机` 直接替换上线 `m7WebDirect`（`coda-blue-web` 固定镜像 `sha256:9b78d2a40fab…`）并恢复 `web.codabot.app` Nginx 转发，详见 [`productionDeployment.md`](./productionDeployment.md)「M7 线上 Web 去工作台直接替换上线」。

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

完整立项决策、15 个内置工具迁移账本、9 个 `.vue` 视图按需懒加载设计、`build.rs` 去 Bun 与 `crates/codaTask`（`cargo xtask`）全链路方案唯一以 [`nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md) 为准，摘要如下：

1. **内置工具全量原生化与视图按需懒加载（`R-D1`～`R-D3`）**：`packages/tools/*` 全部 15 个内置工具后端迁入 `crates/codaRuntime/src/builtinTools/` 原生实现，8 个工具共 9 个 `.vue` 卡片/配置面板收口至 `apps/desktop/web/src/components/builtinTools/` 按需懒加载，画布共享类型收口至 `@coda/contracts/canvas`；保留 QuickJS `PluginHost` + C1 门禁 + `oxc` 子进程编译器专供用户自定义 `.tool.js` 插件使用，老用户配置、启停/卸载标记与钥匙串凭据 100% 原位继承。
2. **客户端编译、打包与 CI 全链路去 Bun 化（`R-D4`～`R-D5`）**：新建基于 `oxc` 的纯 Rust `crates/codaBundler` 加静态 `.json` 真相源清零 `build.rs` 全部 `Command::new("bun")` 调用（解锁纯 Rust 离线 `cargo build`）；新建 `crates/codaTask`（`cargo xtask`）全量接管客户端开发、多产品打包、模块包与 CLI 打包、更新签名（直接复用 `coda_core::updateLayout`）与发布脚本，移除客户端构建容器与 GitHub Actions 对 `oven/bun` 的依赖。

## 8. 已定决策

**2026-11-25**

| 编号 | 问题 | 决定 | 落实位置 |
| --- | --- | --- | --- |
| D1 | codacli 仓库 | [Waitforw1nd/NoHumanCode](https://github.com/Waitforw1nd/NoHumanCode)。内核只在该仓库实现，本仓库的 `crates/codaKernel` 改作适配层 | 4.2、第 5 节 |
| D2 | 接入形态 | 深度融合，接替 pi 的位置：进程内链接，模型路由、工具审查、会话存储与身份由宿主负责（具体为本文建议） | 4.2、7.3 |
| D3 | 会话格式 | 替换版本兼容旧 pi 会话，并提供一键转换 | 7.3 第 3 步 |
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
| D11 | Harness 定位 | 移除 DSH 兼容；面向专业开发者，界面与易用性同时照顾 vibe coding 用户 | 4.4、7.2 |
| D12 | Coda CLI 的去向 | 并入 Harness，作为 Harness 的 CLI 形态；内核名保留 codacli；`cli` 不再是产品 ID | 第 1 节、4.2、第 6 节、7.5 |
| D13 | 实现语言 | 客户端的后端与内核尽量用原生 Rust | 3.3 |
| D14 | Coda for Science 的代码位置 | 放本仓库，共用 Rust 核心、统一版本与发布链路 | 4.5、第 5 节 |
| D15 | 服务端是否纳入 Rust 优先 | 暂不纳入，先不处理；`apps/sso`、`apps/gateway`、`apps/lite`、`apps/relay` 继续用 Bun/TS | 3.3 |

## 9. 实施时需同步修改的规范条目

- `AGENTS.md`“模块边界 · 产品系列”与“Rust 优先”：本版已同步（2026-12-01）。
- `AGENTS.md`“模块边界 · 工作台”：
  - M1 后，删掉“模式开关与首次分屏”的说法。
  - M2 后，把 `/module/*` 与 harness 页从 Work 的描述中移出，补 Harness 包的边界，删去 DSH（含“实时核验与计费网关”中的 DSH 提及）。
- `AGENTS.md`“Bot 本体”：M1 改名后，把“harness（界面名 Work）”改为 Work，并补 Harness。
- `AGENTS.md`“跨平台与桌面发布”：M5 补 CLI 二进制与 npm 包；M6 补独立 App 的构建档、bundle ID 与更新前缀。
- `AGENTS.md`“云端对象存储”：M7 按核对结果修改。
- 其他文档：
  - `docs/botMode.md` 的术语与分屏说明（M1）。
  - `docs/moduleBoundaries.md`“独立 Harness 模块”、`docs/readme.md` 的包索引（M2）。
  - `packages/workbench/readme.md`（M2）。
  - 历史重构地图 `docs/archive/clientRefactorMap.md` 已归档；DSH 的终态条目已于本版删除。
  - `docs/cloudRuntime.md`（M7）。
  - M2 删除 DSH 时：`docs/cloudSso.md`、`docs/newApiIntegration.md`、`docs/mediaCompatibilityLayer.md` 中把 DSH 列为网关客户端的条目，`docs/bunFreeHandoff.md` 第 18、21、23 节的 DSH 待办，`packages/dshHarness/readme.md` 随包删除。
  - W1 落地 Coda for Work 协作空间时：同步修改 `AGENTS.md`（将 Work 路由由 `/home`、`/workspace` 改为 `/work`、`/workbench`、`/workspace`，补 `apps/workspace` 与 `"workspace"` 协作空间工具组）、`packages/workbench/readme.md`、`crates/codaWork/readme.md`、`crates/codaRuntime/readme.md`、`packages/contracts/readme.md`、`docs/projectMap.md`，并新增 `apps/workspace/readme.md` 与 `docs/workspaceMcpGuide.md`（详见 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md) §9.2）。
  - 根 `README.md` 的“产品系列”表：现状列随 M2、M5–M7、S0 与 W0 更新。
