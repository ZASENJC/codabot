# Coda 产品系列与模块架构

> 状态（第三版，D1–D15 已定）：第 1–6 节是现行的产品分类与代码归属规则，新代码按此放置；标为“目标”的内容尚未实现，按第 7 节分阶段推进，进度以第 7 节状态表为准（各立项后续分期见 [`docMap.md`](./docMap.md)）。与 [`AGENTS.md`](../AGENTS.md) 冲突时以 `AGENTS.md` 为准；“现状”与源码不一致时以源码为准并更正本文。

## 1. 产品系列

Coda 是一个产品系列，以 **Coda Bot** 为主体，连接系列内的所有产品。

- **Coda Harness**、**Coda for Work**、**Coda for Science** 都有两种安装形态：独立桌面 App，或作为模块包装进 Coda Bot（D8）。Coda Harness 另有终端 CLI 形态。
- **codacli** 是系列共用的 Agent 内核，不再单列为产品（D12）。内核与仓库都叫 codacli（仓库原名 NoHumanCode，2026-12-11 改名）；它的终端程序就是 Coda Harness 的 CLI 形态。
- 客户端的后端与内核尽量用原生 Rust 实现（D13，见 3.3）。

| 产品 | 产品 ID | 定位 | 平台与形态 | 关闭／删除 |
| --- | --- | --- | --- | --- |
| **Coda Bot**（codabot） | `bot` | 主体：全平台个人 Agent（Coda 对话）、账号、设置、插件、记忆、设备互联与接力、模块管理；连接系列内的所有产品 | 桌面与移动端；宿主本身 | 不能关闭或删除 |
| **Coda Harness** | `harness` | 面向专业开发者的编程 Agent，界面与易用性同时照顾 vibe coding 用户；经 ACP 内核接入本机 DeepSeek Harness，旧 DSH 兼容层不恢复（D11） | 仅桌面：Coda Bot 模块、独立 App、终端 CLI | 作为模块可关可删 |
| **Coda for Work** | `work` | 工作台画布、工作管理与 workspace，面向专业用户与协作任务用户；协作先限定为单人跨设备（D10） | 仅桌面：Coda Bot 模块、独立 App | 作为模块可关可删 |
| **Coda for Science** | `science` | 面向科研工作者；范围由单独立项确定（D9） | 仅桌面：Coda Bot 模块、独立 App | 作为模块可关可删 |
| **Coda News** | `news` | 面向 AI 编程间隙的科技/AI 资讯、早晚报刊物与 Harness 脉搏守望伴侣（`N-D1`～`N-D12`） | 仅桌面：N1 为 Coda Bot 桌面内置模块（`/news` 与全局伴随抽屉），不在移动端、线上 Web 与独立 App 中安装该模块，iOS 可接力桌面资讯 | N1 支持「设置 → 模块」开关隐藏；N2 补齐按需下载签名包与删除 |

表中的平台指模块安装与执行位置。[原生 iOS](./iosNativeDesign.md) 有独立的 UIKit 操作页，可连接电脑使用 Work 协作空间、Harness、Science 和 News。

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
  cli["Harness CLI 形态<br/>codacli 终端程序"]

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

上图是目标形态。现状：桌面、Android 与原生 iOS 均为单 Rust 宿主，产品后端拆为 `crates/codaWork`（`coda-work`）、`crates/codaHarness`（`coda-harness`）、`crates/codaScience`（`coda-science`）与 `crates/codaNews`（`coda-news`），由 `crates/codaRuntime` 按构建档特性组装（3.3 第 2 条、7.6）；Coda News 在 N1 是 Coda Bot 桌面内置模块（4.6）；独立桌面 App 只有 Coda for Science 已在 macOS arm64 本机验证（4.5），Coda for Work 与 Coda Harness 的独立 App 待分别立项。

## 3. 模块与独立 App 规则

### 3.1 模块（装进 Coda Bot）

本节的“模块”指装进 Coda Bot 的 Work、Harness、Science 与 News（其中 News 在 N1 阶段作为 Coda Bot 桌面内置模块提供，N2 补齐按需下载签名包与删除）。

1. **后端常驻、前端下载。** 模块的后端能力一律链接进 Coda Bot 宿主并常驻，Coda 与对外 MCP 同样在用，不随模块删除。可下载、可删除的只有前端签名包。没有外部模块进程（D11）。
2. **一级入口。** 一级入口由 Coda 加上已安装且启用的模块组成，顺序固定为 Coda → Work → Harness → Science → News（`packages/contracts/src/productModules.ts` 的 `productModuleOrder` 为 `["work", "harness", "science", "news"]`）。模块不可用时，它的入口和路由都不出现，路由守卫回到 `/coda`。各端的入口：
   - Android 只有 Coda。原生 iOS 启动显示 Coda 和模块收纳入口，按需固定其余模块，Coda 可在手机上独立运行，四个模块经接力使用电脑已安装启用的能力，Work 仅开放协作空间。见[原生 iOS 设计](./iosNativeDesign.md)。
   - 线上 Web 只留 Coda（Coda Cloud 与跨端接力入口）；Work、Harness、Science 与 News 均不进线上 Web（D7、D10，见 7.7）。
   - 接力页面按桌面的 `hostCapabilities` 决定。
3. **关闭与删除。** 统一沿用 Work 已实现的做法（见 [`packages/workbench/readme.md`](../packages/workbench/readme.md)“签名包、下载与删除”“开关与现状”）：
   - **关闭**只管界面：隐藏入口，已下载的部分仍可被 Coda 在后台使用。关闭前，按该模块的离开守卫保存并释放占用。
   - **删除**会删掉前端包，留下 `removed` 标记，之后不再自动下载；工程、会话、设置与模块数据保留。删除后，依赖该模块的 Coda 工具与 MCP 工具停用，提示词也不再提及。
   - 每个模块有两个门控状态：已安装（服务端 `isXInstalled()`、前端 `xInstalled`），以及可用（已安装且开关开启：`isXAvailable()`、`xAvailable`）。
4. **单一信任根。** 下载的模块包与 Coda 同版本，用桌面更新的同一把 Ed25519 密钥签名。签名 payload 用 `kind` 区分（已有 `workbench`、`harness`、`science`，契约已预留 `news` 对应 `newsHostVersion = 2`，N2 补齐签名包下载链路），不同模块的签名不能互相冒用。不另建信任根，不放宽验签。每个模块有自己的宿主接口版本号，接口不兼容时加一。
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

1. 客户端各产品的后端、内核与**内置工具**统一用原生 Rust 实现（客户端遗留 `apps/desktop/server` 已退役，不得恢复）。新增客户端能力与内置工具的后端一律直接写在 Rust crate（`crates/codaRuntime::builtinTools` 等，严禁在 `packages/tools/*` 新建 TS 工具包），内置工具附带的 `.vue` 卡片与设置面板放 `apps/desktop/web` 按需懒加载；原生内置插件按[注册表](../crates/codaRuntime/src/builtinTools/mod.rs)与编译特性装配（构建路线见 [`nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)），客户端构建发版脚本待按 R4–R5 迁入 `crates/codaTask`（`cargo xtask`，尚未创建）。
2. 产品后端拆成可单独链接的 Rust crate（目录命名按 `AGENTS.md`，如 `crates/codaWork`、`crates/codaHarness`、`crates/codaScience`），这是独立 App 只链接本产品后端的前提。
3. 例外仅限两类：宿主无关的纯策略 TS（`packages/bot` 的提示词与 `reviewToolCall()`，构建期经 `oxc` 内嵌）与**用户自定义/第三方 v2 工具插件**（`.tool.js`）在 `codaPluginHost` 的 QuickJS 中运行；界面仍是 Vue。
4. 客户端与独立 App 运行时不打包 Bun，客户端编译、构建与打包发布工具链同步按 R1–R5 去 Bun 化。
5. 云端服务端与边缘 Worker（`apps/lite`、`apps/relay`、`apps/site`、`apps/workspace` 等）暂不纳入本条（D15），继续使用 Bun/TS。

## 4. 各产品的现状与目标

### 4.1 Coda Bot

桌面本机主人和已获主工作机授权的 iOS 用户可在电脑单聊输入栏选择 Codex 或 Antigravity。页面和聊天记录归 Bot，Rust 适配与 Harness 共用，独立授权，不依赖其前端包。[单聊立项与验收](./botLocalKernelsDesign.md)

- **现状**：
  - Coda（`/coda`）、Work（`/work`、`/workbench`、`/workspace`）、Harness（`/harness`）、Science（`/science`）与 News（`/news`）通过左侧垂直居中竖向一级入口胶囊（`modeSwitch.vue`）按路由切换（`apps/desktop/web/src/lib/appMode.ts`）。
  - 首次启动直接落在 Coda，本机设备另有一次性的设置引导（`components/setupGuide/`，介绍各入口并记在设置 `setupGuideDone`）；设备互联、接力、线上 Web 与手机不出现引导。
  - 「设置 → 模块」（`components/settings/panels/modules.vue`）按产品模块注册表管理 Coda for Work、Coda Harness、Coda for Science 模块包的下载、开关与删除，以及 Coda News 的开关（N1 为内置开关，关闭后同时隐藏 `/news` 入口与全局伴随抽屉）。
- **目标**：
  - 随着 Science 后端整合完成全链路文献推送、知识库入库与异构多模型圆桌联调（S1）。

### 4.2 codacli 内核

- **仓库**：[Waitforw1nd/codacli](https://github.com/Waitforw1nd/codacli)（D1，原名 NoHumanCode），内核名 codacli。原先的产品名 Coda CLI 不再使用，终端程序归入 Coda Harness（D12）。以下按该仓库 2026-11-18 的项目地图整理：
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

  - **进程内链接**：Tauri 主进程以 Cargo 依赖（固定提交）链入 `coda` 库与 `coda-protocol`，不通过子进程或 `coda serve` 的 HTTP 接口。Android 与原生 iOS 同样链入。
  - **两侧边界仍是 C3 v2**：`@coda/agent-kernel`、`@coda/contracts` 的 `kernelEvent` 与 `sessionFile`。
  - **Rust 侧适配**：`crates/codaKernel` 是适配层，保留会话 codec 与宿主接口（`ModelGateway` 预检、`ToolHost` 审查与执行、`abort` 语义），模型循环由 codacli 的 `Engine` 执行。codacli 的嵌入接口允许宿主替换模型传输、工具宿主回调与会话存储，在 Windows x64、macOS arm64、Linux x64、Android arm64 上编译运行；在 Coda Bot 内不依赖 DPAPI，凭据统一由 `codaCore` 存入系统钥匙串。
- **现状**：
  - Tauri 桌面统一使用 codacli，开发者设置显示内核状态并支持批量转换。旧会话在首次续写前校验并转换为 Coda v2，无法无损转换时只读。Android 与原生 iOS 本机通过 `Platform::Phone` 运行纯聊天，不启动桌面工具。iOS 另支持本机群聊、角色记忆、单聊自动提取与可信设备接力。
  - `@earendil-works/pi-*` 只剩线上 Lite 的 `apps/lite/server/src/utils/cloud/piAi.ts` 引用。

### 4.3 Coda for Work

- **现状**：`@coda/workbench`（`workbenchHostVersion = 9`）已做到后端常驻、前端按需下载签名包、可开关、可删除，包内只留 Work 本身（`/work` 首页、`/workbench` 画布与文件面板、`/workspace` 协作空间）；工程素材由按工程的「库」管理，画布工作台内只保留 Coda Bot 浮窗一个 Agent 入口。仅桌面，线上 Web 不提供 Work（D10，见 7.7）。因 Coda Web 暂时停止开发，托管测试 Worker `coda-workspace`（`work.codabot.app`）已于 2026-12-11 停止并删除（底层 D1/R2 数据保留），`apps/workspace` 继续作为用户自建与桌面端一键部署模板保留。
- **目标**：
  - 单人跨设备画布与团队协作空间双轨演进：现有本地画布工程（`.coda.json`）继续沿用单端独占租约与跨端接力（[`crossDeviceHandoff.md`](./crossDeviceHandoff.md)）；**团队协作空间（Workspace）**已落地 W1 宿主与前端底座（详见 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md) 与 [`workspaceMcpGuide.md`](./workspaceMcpGuide.md)），包含 `/work`（首页）、`/workbench`（画布）、`/workspace`（协作空间）路由正名、离线 SQLite + 自建 `apps/workspace` Cloudflare Worker（D1 + 可选 R2）双形态、版本锁异步协同、强制审稿箱 + Secret Scanner、双通道同构 MCP（`coda_ws_agent_` 令牌与 `coda://workspace/ops-kb-skill`）以及 Coda Bot `workspaceDeployer` 安全部署引导（57 条业务 + 6 条工具包管理 `/api/workspace/*` 原生路由与 `"workspace"` 35 工具组；工具包开放给 codacli、ACP 内核与本机 / 远端 MCP，见 [`workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md)）。
  - 独立 App：Coda for Work 共用构建档与 `coda-work` 底座已在 M6 就绪，产品本身待后续单独立项开发（7.6）。

### 4.4 Coda Harness

- **现状**：
  - 独立前端包 `packages/harness`（`@coda/harness`，`harnessHostVersion = 7`，签名 `kind: "harness"`）已拆出并升级为三栏式编程工作台（左栏多工程与历史会话、中栏对话与可点击分支切换、顶栏 Coda / Antigravity / DeepSeek / Codex（本机或远程）/ 远程 Claude Code 切换、会话斜线指令与对话回退、分支、右栏文件预览编辑 / Git Diff、单文件暂存 / 放弃、提交与分支切换 `/api/harness/git/{status,diff,branches,checkout,stage,unstage,discard,commit}` / 工程记忆，以及独立顶栏的远程面：终端与远端文件），通过 `HarnessHost` 与宿主转接（`apps/desktop/web/src/lib/harness.ts`）加载，路由为主路由 `/harness`（保留 `/module/*` 重定向）；桌面正式构建不打包 `@coda/harness`，按需下载验签后提供，线上 Web 绝不打包也不提供。
  - DSH 兼容层、`/api/modules/*` 与 `ModuleRuntime` 已退役，不得恢复；harness 统一使用基于 codacli 的内置能力。
  - 终端 CLI 形态（`coda`）已接入统一发布链路并支持组装 npm 包目录（首次 `npm publish` 暂不执行，7.5）。
  - 远程 VPS 侧边栏、远程工具包、远程联调与远程终端会话视图已合入并默认开放（`crates/codaHarness/src/remote/`、`packages/harness/src/{remote,cc,rows}/`；路由清单见 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md)，系统钥匙串 `harnessSsh` 凭据作用域，可选远端助手 `crates/codaHarness/agent`）；原生工具组 `harnessRemote` 现有 24 个 `vps*` 工具，另经作用域授权开放给 agy 会话与主人签发的对外 MCP 客户端（见 [`harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md)）。首轮实机验收发现的 7 项缺陷已修复、待复验。
  - 外部 ACP 内核（`agy` 与本机 DeepSeek Harness `dsh`）已合入并默认开放，按本机探测结果在顶栏切换条展示入口（7.12、7.14）。本机 Codex 通过官方 app-server 接入，支持范围见[本机 Codex 设计](./harnessCodexDesign.md)。
  - 行为细节见 [`moduleBoundaries.md`](./moduleBoundaries.md)“独立 Harness 模块”。
- **目标**：
  - 定位：面向专业开发者的编程 Agent，界面与易用性同时照顾 vibe coding 用户（D11）。
  - 三种形态：Coda Bot 模块（已完成）、独立 App Coda Harness（共用构建档与 `coda-harness` 底座已就绪，产品本身待单独立项，7.6）、终端 CLI（codacli 终端程序，7.5）。
  - 远程 VPS 侧边栏与本地工作树镜像（待实机验收，详见 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md) 与 7.11）：侧边栏提供纯 Rust SSH 真实 TUI（运行远端 Claude Code / Codex，文件与截图可直接拖入；人机同控：真人直接操作，或经授权交给本地 Harness 接管并随时立即收回，只经远端 CLI 的原生交互 TUI 操控，不做无头委派）、零驱动工作树镜像同步（不做 OS 级挂盘）以及严格单向隔离边界（禁止远端触碰本机环境，同步内容在本机执行前经主人确认）。
  - 外部 ACP 内核接入（`agy` 的 macOS / Windows 专项待实机复验，详见 [`harnessAcpDesign.md`](./harnessAcpDesign.md) 与 7.12）：内核运行在桌面端，原生客户端按[可信接力规则](./iosNativeDesign.md)操作 Harness 会话，顶栏切换 `codacli`、官方 `agy acp`（按工程目录隔离 `ConnPool`）、本机 `dsh` 或远程 Claude Code，遵循官方合规红线（未修改官方运行程序与公开参数白名单、如实申报 `clientInfo`、凭据零接触、禁止用作底层模型代理、严格本机单人可用），使用内核原生工具，经 ACP `mcpServers` 注入远程工具包（`A-D11`）、协作空间工具包（`workspaceToolkit`）与受控浏览器工具包（`browserToolkit`），左栏多内核会话合流显示。
  - 本机 DeepSeek Harness 内核（DS1–DS3 已合入，DS4 三端实机与真实账号模型验收待做，详见 [`harnessDshDesign.md`](./harnessDshDesign.md) 与 7.14）：只启动用户自行安装、未修改且在支持版本表内的 `dsh --profile acp`；`dsh` 用自己的原生工具与权限预设，Coda 只读它的会话日志用于展示历史；经内嵌的「Coda 模型路由」插件与宿主本机模型桥使用 Coda 账号模型与自定义模型，凭据与协议转换只在 Rust。
  - 不进线上 Web（D7）。

### 4.5 Coda for Science

- **现状**：`@coda/contracts/desktop`（`scienceHostVersion = 6`、`scienceReleasePayload`）、前端包 `packages/science`（`@coda/science`）、`crates/codaScience` 可选原生后端（`science` feature）、桌面宿主三态按需加载（`apps/desktop/web/src/lib/science*.ts`、`/science` 路由、设置模块页与 `openInScience` 卡片跳入）、`@coda/bot` 的 `scienceTools` / `"science"` 折叠工具组 / 10 工具（含 `scienceOcrWorkflow` 与 `scienceManuscript`）宿主与 MCP 统一注册及 `TurnApproval`/`reviewToolCall()` 审查闭环、`literatureScout`（「文献情报员」）预设、绘图可信解释器与缓存隔离、`packScience.ts` 签名发布链路，以及 macOS arm64 独立桌面 App（`local.coda.science`）本机共存验证均已落地；线上付费多模态模型生成与 Windows/Linux 独立安装包编译验收待推进（三平台独立 App 对外发布归属 S3，详见 [`scienceDesign.md`](./scienceDesign.md)）。
- **目标**（D9）：
  - 作为家族产品单独立项开发，仅桌面，两种安装形态同 3.2。
  - 产品形态以“强对话（异构多模型圆桌） + 本地透明知识库 + 强制论文独立工作区”为主（不做无工作区支持，无工作区对话统一在 Coda Bot 进行；不做 IDE 功能），先做 S1 MVP 再迭代（见 7.8 与 [`scienceDesign.md`](./scienceDesign.md)）。
  - 按 3.1–3.3 接入：前端包 `@coda/science`（签名 `kind: "science"`），后端为原生 Rust crate，能力按“工具化与 MCP”做成单一工具实现，在 Coda Bot 内经 `"science"` 折叠工具组按需展开。
  - 代码放在本仓库（D14）：前端包 `packages/science`，后端 crate `crates/codaScience`（Cargo 包 `coda-science`），沿用仓库统一版本与发布链路。

### 4.6 Coda News

- **现状**：已随 `v0.2.1` 合入 `dev` 并落地 N1（N1a–N1d）桌面内置模块 MVP（详见 [`newsDesign.md`](./newsDesign.md)）：
  - 共享契约 `@coda/contracts/news`（`productModules.news`、`newsHostVersion = 2` 与 17 条 `/api/news/*` 前端登记路由）；
  - 云端聚合 `apps/news`（Cloudflare Worker `coda-news` 已上线 `news.codabot.app`，APAC D1 `coda-news-apac` + Read Replication + Workflows `NewsIngestWorkflow` + Cron，零 `@coda/*` 依赖，含每日快模型熔断与确定性离线回退，合规精选 X 仅经 `/admin/x/ingest` 入库）；
  - 本机原生引擎 `crates/codaNews`（`<data>/news/news.db` SQLite WAL、离线镜像、本地 RSS/Atom/JSON Feed 与 OPML、`NewsOutbound` 防 SSRF、正文清洗与 `ModelAuthority` 三口吻伴读流缓存）及 `crates/codaRuntime/src/routes/news/`（含 `guard::strictLocalWith` 与 4 源只读 `agentPulse`）；
  - 独立前端模块包 `packages/news`（`@coda/news`，`/news` 单栏全屏刊物台 + 全局伴随抽屉 `Cmd/Ctrl+Shift+N`、早晚报进度与收尾卡、`agentPulseBar` 一键跳回 Coda / Harness / 远程终端、`askCoda` / `sendToHarness` 只预填不发送草稿与 `MemoryStore` 沉淀）与 `apps/desktop/web` 桌面内置宿主接线（`--mode web` 严格不打包）。
- **目标**：
  - N1 本地运行时联调冒烟与双平台实机点测；N2 补齐 Ed25519 按需下载签名包链路（`BundleKind::News`、`packNews.ts`、`lib/newsInstalled.ts`）、`@coda/bot` `"news"` 折叠工具组（对外 MCP 同构且标注 `untrusted`）及 `routine` 每日早晚报推送；N3 再评估跨设备同步、Android 轻量早晚报与独立 App 必要性。

## 5. 代码归属

| 归属 | 目录 | 说明 |
| --- | --- | --- |
| Coda Bot 宿主 | `apps/ios`、`apps/desktop/{shell,web,mobile,updateServer}`、`crates/{codaCore,codaHost,codaPluginHost,codaMobile,codaContracts,codaRuntime,codaBundler}`、`crates/codaRemoteDesktop`（宿主机桌面远控，仅 `product-bot` 档链接）、`crates/codaDeviceScreen`（设备屏幕，仅桌面 `product-bot` 档链接） | 产品后端也在宿主中常驻（含 `builtinTools::{files,workspace}` 与 `/api/workspace/*` 等）；独立 App 共用同一外壳源码与这些 crate（3.2） |
| Coda Bot 本体与扩展 | `packages/{bot,toolScaffold,teams,teamScaffold,skills,host}` | 人设与权限审查、自定义工具插件、团队、技能、插件宿主契约（内置工具后端在 `crates/codaRuntime/src/builtinTools/`） |
| Coda for Work | `packages/workbench`（前端包）、`crates/codaWork`（后端引擎）、`apps/workspace`（自建 CF Worker 模板）、`packages/{nodes,nodeScaffold,nodeShared,ext,extScaffold}` | 宿主中的常驻部分：工作区文件接口、`crates/codaRuntime` 的工作台、协作空间（`routes/workspaceCollab/`、`builtinTools/workspace.rs`）与通用模块包路由（`routes/workbench.rs`）、前端 `lib/workbench.ts` 与 `lib/workbenchState.ts` |
| Coda Harness | `packages/harness`（前端包，含 `src/remote/` 远程侧边栏、`src/acp/` 外部 ACP 内核与 `src/cc/` 远程 Claude Code、Codex 与 Antigravity 会话视图）、`crates/codaHarness`（后端：`harnessSpec`、目录校验、`remote/` 远程 VPS 中枢与 `acp/` 外部 ACP 中枢（`agy` / `dsh`）、`codex/` 本机 Codex 中枢，`assets/dsh/` 内嵌「Coda 模型路由」插件）；CLI 形态在 codacli 仓库（由 `apps/desktop/shell/scripts/{cliRelease,packCli}.ts` 打包分发） | 宿主中的常驻部分：`/api/agent/*`（内置 Agent，Work 画布浮窗也用）、`crates/codaRuntime/src/routes/harnessRemote/`（`/api/harness/remote/*`，仅 `harness` feature）、`crates/codaRuntime/src/routes/harnessAcp/`（`/api/harness/acp/*` 严格本机路由，含 [Codex 会话操作](../crates/codaHarness/src/codex/hub/actions.rs)，仅 `harness` feature）、`routes/harnessGit.rs`（`/api/harness/git/*`）、`crates/codaRuntime/src/routes/workbench.rs`（通用模块包分发）、前端 `lib/harness.ts` 与 `lib/harnessState.ts` |
| Coda for Science | `packages/science`（前端包）、`crates/codaScience`（后端，D14） | 宿主侧常驻接入：`lib/science.ts`、`lib/scienceState.ts`、`openScience.ts`、`crates/codaRuntime/src/routes/workbench.rs`（通用模块包分发）与 `@coda/bot` `"science"` 工具组 |
| Coda News | `packages/news`（前端包）、`crates/codaNews`（本机引擎）、`apps/news`（CF Worker 公开只读聚合） | 宿主侧常驻接入：`lib/news*.ts`、`components/news/newsDrawerHost.vue`、`components/bot/newsMark.vue`、`crates/codaRuntime/src/routes/news/`（17 条 `/api/news/*` 与只读 `agentPulse`）、`packages/contracts/src/news.ts` |
| codacli 内核 | [Waitforw1nd/codacli](https://github.com/Waitforw1nd/codacli) | 本仓库的接入面：`packages/agentKernel`、`@coda/contracts` 的 `kernelEvent` 与 `sessionFile`、`crates/codaKernel`（codacli `Engine` 嵌入适配层）、`crates/codaRuntime/src/history/legacy.rs`（旧 pi 格式转换） |
| 系列共用基础 | `packages/{contracts,docEditors,serverKit,file,providers,media,music,musicServer,asr,ffmpeg,modelIcons,i18n,identity,tokens}` | 契约、通用文档编辑器共享包（仅桌面）、文件、模型与媒体协议、通用身份与 OIDC、多语言与设计 Token |
| 系列共用服务端 | `apps/{lite,relay,site,telemetry,feedback,news}` | 不属于任何单一产品（`apps/news` 为公开只读科技/AI 聚合服务） |

新增代码先按上表判断归属。跨产品共用的放进“系列共用基础”或宿主，不放进某个模块包。内核能力在 codacli 仓库实现，本仓库只写适配，不在两处各写一份。新增后端按 3.3 优先写在 Rust。

## 6. 命名与标识

- **显示名**：产品全称为 Coda Bot、Coda Harness、Coda for Work、Coda for Science、Coda News；一级入口文案为 Coda、Work、Harness、Science、News（品牌名不翻译）。内核名为 codacli，终端命令沿用 codacli 的 `coda`。
- **产品 ID**：`bot`、`harness`、`work`、`science`、`news`。新代码、设置键、路由与签名 `kind` 都用这组 ID（`news` 在 N1 为桌面内置模块，N2 补齐签名包 `kind: "news"`）。`cli` 不再是产品 ID（D12），只作终端程序发布产物的签名 `kind`（7.5）。旧内核设置 `"pi" | "codacli"` 只作读写兼容。Work 前端标识沿用 `@coda/workbench`、`kind: "workbench"`、`settings.workbench.enabled`，路由已重构为 `/work`（首页）、`/workbench`（画布工作台）与 `/workspace`（协作空间），详见 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md) §2.1。
- **旧标识兼容**：以下旧标识只作兼容读取，新代码不再使用：

| 旧标识 | 实际指 | 现行处理 |
| --- | --- | --- |
| `appMode` 的 `"harness"`（本地存储 `coda.appMode`） | Coda for Work | 读到旧值时迁移为 `"work"` |
| 设置 `botModeChoice` 为 `"harness"`、`codaWork.harness` | 旧首次分屏选 Work、旧 Harness 选择 | 只作老用户升级时判断是否维护 Work / Harness 模块包的线索（`routes/workbench.rs`），不再用于切换 |
| Coda 工具 `openInHarness` | 在 Coda for Work 中打开工程 | 工具名不改（会话历史与 `reviewToolCall()` 登记沿用），只改描述 |
| 路由 `/module/:name?` | Coda Harness | 重定向到 `/harness` |

## 7. 后续工作路线

| 阶段 | 内容 | 开工条件 | 状态 |
| --- | --- | --- | --- |
| M0 | 本文：产品分类、代码归属、路线与决策 | — | 已完成（第三版） |
| M1 | 产品模块注册表、一级入口、去掉首次分屏、设置「模块」页、旧标识改名 | M0 | 已完成（7.1） |
| M2 | Harness 前端拆包与签名包；移除 DSH 兼容 | M1 | 已完成（7.2） |
| M3 | codacli 融合接入 | 本仓库 pi 收口与 codacli 嵌入接口、跨平台完成 | 已完成（7.3） |
| M4 | 默认启用 codacli，移除 pi | M3 对比通过并经用户同意 | 已完成：桌面与前端不再依赖 `@earendil-works/pi-*`（线上 Lite 的 `piAi.ts` 除外，7.4） |
| M5 | Harness CLI 形态的统一分发与 npm 包 | codacli 嵌入接口完成；首次发布 npm 前经用户同意 | 底座已完成：`coda` 二进制打包、`kind: "cli"` 签名与 `@codabot/cli` 包已接入统一发布链路；首次 `npm publish` 暂不执行（7.5） |
| M6 | 独立 App：构建档、产品后端拆 crate、跨 App 工程占用、按 App 的更新 | M1；该产品后端不经 Bun 运行；首个独立 App 发布前经用户同意 | 共用底座已完成；Coda for Work 与 Coda Harness 独立 App 待分别立项，发布验收待用户同意（7.6） |
| M7 | Work 退出线上 Web | M2 | 已完成（7.7） |
| S0–S3 | Coda for Science 立项与分期 | 用户确认立项范围 | S0 已完成；S1 MVP 已落地，线上付费多模态生成与 Windows / Linux 独立安装包编译验收待推进；三平台独立 App 发布归 S3（7.8） |
| W0–W1 | Coda for Work 协作空间立项与首期 MVP | 用户拍板 `W-D1`～`W-D11` | 已落地并完成本地实测；连接真实 Cloudflare 账号的一键部署待验收（7.9） |
| WT0–WT4 | Coda for Work 协作空间工具包（35 个原生工具，开放给内嵌 codacli、外部 ACP 内核与本机 / 远端 MCP） | W1 完成 | 已合入并通过本机静态验证；实机验收待做（[`workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md) §11） |
| R0–R5 | 内置工具全量原生化与客户端构建链去 Bun | 用户拍板 `R-D1`～`R-D5` | R1–R3 已完成；R4–R5（`crates/codaTask`）未开工（7.10） |
| H0–H3 | Coda Harness 远程 VPS 侧边栏、真实 TUI 操控与工作树镜像 | 用户拍板 `H-D1`～`H-D23` | 已合入并默认开放；同步全手动且只传 Git 提交，联调期间选中的终端可直接同步文件；真实线路、外壳拖出、aarch64 远端助手与跨服务器跳板链等待实机验收（7.11） |
| T0–T4 | Coda Harness 远程工具包开放 | 用户拍板 `T-D1`～`T-D10` | 已合入；首轮 macOS / Windows 实机验收发现的 7 项缺陷已修复、待复验（[`harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md) §11） |
| L0–L4 | Coda Harness 远程联调 | H2b 完成 | 已合入并默认开放（含 `L-D13` 三种本机命令授权模式）；双平台实机验收待做（[`harnessRemoteLinkDesign.md`](./harnessRemoteLinkDesign.md)） |
| TV0–TV6 | Coda Harness 远程终端会话视图（中栏远程 Claude Code、Codex 与 Antigravity 内核） | H1b 完成 | TV0–TV5 已合入；TV6（Codex）已接线，实机验收待做（[`harnessTermViewDesign.md`](./harnessTermViewDesign.md)） |
| A0–A3 | Coda Harness 外部 ACP 内核接入（`agy`） | 用户拍板 `A-D1`～`A-D10` | 已合入并默认开放（含 `A-D12` 完全访问与按工程目录隔离 `ConnPool`）；macOS 界面点测与 Windows 专项待实机复验（7.12） |
| DS0–DS4 | Coda Harness 本机 DeepSeek Harness 内核接入 | 用户拍板 Q1–Q8 | DS1–DS3 已合入（支持版本 `0.3.0-rc.4`、`0.2.2-rc.5`、`0.2.2-rc.4`）；DS4 macOS / Windows 实机与真实账号模型验收待做（7.14） |
| N0–N3 | Coda News | 用户拍板 `N-D1`～`N-D12` | N1 桌面内置模块 MVP 已合入，云端 Worker（`news.codabot.app`）已部署上线（APAC D1 + 读副本 + Workflows），多平台安装包 GUI 验收待做；N2 待做：`BundleKind::News`、`packNews.ts`、`lib/newsInstalled.ts`、设置页三态管理与不可信标注工具组（7.13） |
| D0a–D5 | Coda 通用原生文档引擎（`codaDocs`：Word / Excel / PDF / PPT 读取、查看、编辑与生成，能力归 Coda for Work 并供全仓复用） | 用户拍板 `CD-D1`～`CD-D13` | D0a–D5（读取修复、画布 `fileNode`、会话骨架、原生 PDF 查看/编辑/生成、原生 Word 引擎、原生 Excel 与公式引擎、原生 PPT 引擎与全仓集成）已全部实现（待三端实机 GUI 验收）（7.15） |

### 7.1 M1：入口与命名（已完成）

产品模块注册表在 `@coda/contracts/productModules`（模块 ID、显示名、签名包 `kind`、宿主接口版本、是否可删除与支持平台，宿主前后端只从这里读取）；一级入口取代模式切换；首次启动落在 Coda，本机设备先显示设置引导（`components/setupGuide/`）；「设置 → 模块」按注册表列出模块；旧标识兼容见第 6 节。

### 7.2 M2：Harness 拆包与移除 DSH（已完成）

Harness 前端为 `packages/harness`（经 `lib/harness.ts` 的 `loadHarness()` 加载）；模块包的下载、验签与删除是按 `kind` 区分的通用实现（`crates/codaRuntime/src/routes/workbench.rs`），只有一个信任根；DSH 兼容已删除，不得恢复。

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

- **节点与轻量端**：节点统一经 `useNode().ai.generate()` 调用 `/api/ai/generate` 处理单轮传输，线上账号凭据与网关请求留在服务端；没有 Rust 宿主的轻量端不提供本机对话。

### 7.5 M5：Harness CLI 形态分发

1. **统一分发**（D5、D12）：各平台的 `coda` 二进制（codacli 终端程序）由自部署发布链路 `selfBuild.ts` 构建，再经 `publishRelease.ts` 发布：
   - 构建主机沿用现有分工：macOS 在维护者本机，Windows 在 Windows 构建机，Linux 在 Linux 构建机的原生 amd64 容器。
   - 发布产物带 `SHA256SUMS`，上传 R2 主源，并用同一把更新密钥签名（`kind: "cli"`）。
   - 对外作为 Coda Harness 的 CLI 形态介绍；版本号沿用 codacli 自己的版本，Coda Bot 发布时在版本说明里记录所链入的 codacli 提交。
2. **npm 包**：主包经 `optionalDependencies` 加 `os`/`cpu` 字段，按平台安装与发布产物同一份二进制；包名为 `@codabot/cli` 及三个平台子包（见 `docs/development.md`“Harness CLI 形态分发与 npm 包”）。发布到 npm 是对外操作，首次发布须用户同意。

### 7.6 M6：独立 App

按产品逐个开放，每个产品满足开工条件后单独实施。共用底座（跨 App 工程租约、`AppTarget` 更新验签、构建档、后端拆 crate 与独立前端装配）已落地；`Coda for Science` 已完成 macOS arm64 独立 App 本机共存验证（Windows / Linux 与对外发布归 S3），**`Coda for Work` 与 `Coda Harness` 的独立桌面 App 须分别单独立项开发后再对外发布**。

1. **构建档**：`apps/desktop/shell/scripts/desktopConfig.ts` 按 `CODA_APP_PRODUCT`（`"bot" | "work" | "harness" | "science"`，缺省 `"bot"`）汇总产品构建档，与 `coda_core::update::AppTarget` 一一对应：`bot`（`Coda Bot` / `local.coda.desktop` / `product-bot`）、`work`（`Coda for Work` / `local.coda.work` / `product-work` / 内嵌 `@coda/workbench` 并停用 Harness）、`harness`（`Coda Harness` / `local.coda.harness` / `product-harness` / 内嵌 `@coda/harness` 并停用 Workbench）、`science`（`Coda for Science` / `local.coda.science` / `product-science` / 内嵌 `@coda/science` 并停用 Work 与 Harness）。`apps/desktop/web` 按 `VITE_CODA_PRODUCT` 在独立 App 下直接进入自身主路由（`/work`、`/harness` 或 `/science`），不挂载 `botMode` 与左侧垂直居中 `modeSwitch`，隐藏不适用模块页、退出按钮，且前后端均已剔除个人伴侣与社交连接器（`fishPet`、`mailbox`、`qqOfficial` 仅在 `bot` 特性下启用）。
2. **拆 crate**：产品后端为 `crates/codaWork`（`coda-work`）、`crates/codaHarness`（`coda-harness`）、`crates/codaScience`（`coda-science`）与 `crates/codaNews`（`coda-news`），`crates/codaRuntime/Cargo.toml` 以 `default = ["bot", "work", "harness", "science", "news", "remoteDesktop"]` 及同名 features（产品后端 crate 均为 `optional`）按构建档控制路由暴露与依赖链接。Coda Bot 链接全部产品 crate，前端登记路由见 `packages/contracts/frontendApi.json`。
3. **跨 App 工程占用**：`coda_core::lease::Leases` 对含 `.coda.json` 的工程目录同步 `.coda/lease.{lock,json}` 文件锁（按 `appName` 展示占用方），`native.rs` 启动时注入各产品 `setAppName`。
4. **更新**：独立 App 使用带产品段的前缀 `stable-<product>-<平台>-<架构>-tauri-*`（由 `coda_core::update::AppTarget` 与 `releaseShared.ts`/`signUpdate.ts` 绑定验证）；`selfBuild.ts`、`publishRelease.ts` 与 `releaseNotes.ts` 支持按 `CODA_APP_PRODUCT` 发布独立版本（tag 为 `<product>-v<版本>`，不上传 Coda Bot 专属模块按需包与 CLI 归档，不覆盖 Coda Bot 的 GitHub `latest`）。Coda Bot 的现有前缀与清单不变。
5. **账号**（已定）：独立 App 统一沿用 SSO 已登记的公开原生客户端 `codaDesktop`（回环回调 `http://127.0.0.1:{port}/oidc/callback`），无需修改 SSO；本机系统钥匙串与数据目录按各自独立的安装位置、`identifier`（`local.coda.<product>`）及独立 App vault profile 自然隔离。
6. **验证**：三个桌面平台构建与启动（Windows 在 Windows 构建机）；同机同时安装 Coda Bot 与独立 App 时，同一工程的占用与接管；更新包不能跨 App 安装；独立 App 安装包不含 Bun。

### 7.7 M7：Work 退出线上 Web（已完成）

线上 Web（`--mode web`）只保留 Coda Cloud 轻量会话与跨端接力入口：不打包工作台（`VITE_CODA_WORKBENCH=disabled`、`productModules.work.webBundled = false`，画布快捷键下沉至 `@coda/contracts/canvasShortcuts`），`/work`、`/workbench`、`/workspace`（含 `/home`、`/canvas` 重定向）等非 `/coda` 路由统一守卫回 `/coda`；`apps/lite/server` 只保留 Coda Cloud、接力入口、登录设置与桌面仍在调用的音乐伙伴 / B 站提取接口（见 [`cloudRuntime.md`](./cloudRuntime.md)）。用户在浏览器选的工程仍在本地文件夹，可改用桌面版打开。

### 7.8 S0：Coda for Science 立项摘要

唯一以 [`scienceDesign.md`](./scienceDesign.md) 为准。要点（S-D1～S-D7）：面向社科/文科及重度纯 API 科研用户，走“强对话（异构多模型结构化圆桌）+ 本地透明知识库 + 强制论文独立工作区”路线，不做无工作区支持与 IDE 功能；S1 覆盖公开学术信源检索与入库、多模态 OCR、知识卡片导出与绘图版本留痕；模块态按 `Missing | Installed | Enabled` 三态门控，经 `"science"` 折叠工具组由 `crates/codaScience` 原生直调；S2–S3 推进期刊订阅、翻译、LaTeX、同行评审与独立 App 发布。

### 7.9 W0：Coda for Work 协作空间（Workspace）立项摘要

唯一以 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md) 为准。要点（`W-D1`～`W-D11`）：TODO 便签、运维知识库（强制审稿 + MCP 导入）、在线文档（版本锁异步协同）与外部调研表四项能力；离线本地（SQLite FTS5）与用户自建 Cloudflare Worker（`apps/workspace`，D1 + 可选 R2）双形态，不建官方团队云；路由为 `/work`、`/workbench`、`/workspace`；Cloudflare 一键部署经 Coda Bot 对话引导，CF API Token 只经 `cfDeployCard.vue` 直交本机 Rust 内存、不进模型上下文；工具经本机 `ToolCatalog` 与自建 Worker `/mcp` 同构双通道暴露，禁止直发正式知识库。

### 7.10 R0：内置工具全量原生 Rust 化与客户端构建链去 Bun 立项摘要

唯一以 [`nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md) 为准：内置工具后端全部在 `crates/codaRuntime/src/builtinTools/` 原生实现，专属 `.vue` 视图在 `apps/desktop/web/src/components/builtinTools/` 按需懒加载，QuickJS 沙箱只给用户自定义 `.tool.js` 插件；`build.rs` 经纯 Rust `crates/codaBundler` 转译打包（R1–R3 已完成）；R4–R5 计划以 `crates/codaTask`（`cargo xtask`）接管客户端开发、打包、签名与发布脚本并移除客户端构建链对 Bun 的依赖。

### 7.11 H0：Coda Harness 远程 VPS 侧边栏、真实 TUI 操控与本地工作树镜像立项摘要

唯一以 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md) 为准。要点：仅桌面端（Coda Bot 的 Harness 模块与独立 App 共用）；`crates/codaHarness` 以 `russh`（仅 `ring`）+ `russh-sftp` 构建单连接多路复用栈，独立 `tmux -L coda-harness -f /dev/null` 持久化；本地 Harness 只经远端 CLI 的原生交互 TUI 操控（参照 Magpie 以 Rust 重写适配器），信任、登录与权限类对话框只由真人或主人授权卡作答，真人随时立即收回控制权；零驱动工作树镜像（两端各有仓库、手动交换提交，未提交的改动只在联调中直接同步；熔断、回收目录与信任门），多工作树按“一个工作树 = 一个本机文件夹 = 一个工程”组织；不实现并显式拒绝 `-A` / `-R` / X11，回合污点护栏与外传闸门默认开启，`harnessRemote` 工具全部经 `reviewToolCall()` 审查，`/api/harness/remote/*` 经严格本机守卫。

### 7.12 A0：Coda Harness 外部 ACP 内核接入（首期 Antigravity / `agy`）立项摘要

唯一以 [`harnessAcpDesign.md`](./harnessAcpDesign.md) 为准。要点（`A-D1`～`A-D13`、`C-1`～`C-6`）：内核运行在桌面端，原生客户端按[可信接力规则](./iosNativeDesign.md)操作 Harness 会话；只调用本机未修改的官方 `agy acp` 与公开参数白名单，如实申报 `clientInfo`，凭据零接触，不做模型代理；后端在 `crates/codaHarness/src/acp/`（仅 `harness` feature），子进程由 `coda_core::supervisor` 托管，单条多路复用 NDJSON 事件流 `GET /api/harness/acp/events`；单会话固定绑定单内核，顶栏切换条即时切核，左栏多内核会话合流；`/api/harness/acp/*` 列入 `relayLocalOnly` 与 `pairedLocalOnly` 并过 `guard::strictLocal`。

### 7.13 N0：Coda News 立项摘要

唯一以 [`newsDesign.md`](./newsDesign.md) 为准。要点（`N-D1`～`N-D12`）：AI 编程间隙的科技/AI 资讯伴侣，`/news` 单栏全屏刊物台 + 全局伴随抽屉（`Cmd/Ctrl+Shift+N`）双形态；云端 `apps/news`（零 `@coda/*` 依赖的公开只读 Worker + D1 + Cron，X 热点只经云端合规渠道入库）+ 本机 `crates/codaNews`（SQLite 离线镜像、RSS/OPML、`NewsOutbound` SSRF 防护、正文清洗与三口吻伴读）；资讯内容一律视为不可信输入，`askCoda` / `sendToHarness` 只预填草稿不发送；N1 只做 Coda Bot 桌面内置模块，N2 补签名包、`"news"` 工具组与早晚报推送，N3 再评估跨设备与独立 App。

### 7.14 DS0：Coda Harness 本机 DeepSeek Harness 内核接入立项摘要

唯一以 [`harnessDshDesign.md`](./harnessDshDesign.md) 为准。要点（`DS-C1`～`DS-C7`）：桌面端执行，允许[已批准的原生客户端](./iosNativeDesign.md)交互；只启动用户自行安装、未修改且在支持版本表内的 `dsh --profile acp`，凭据零接触、不写用户配置，只读 `sessions/` 会话日志；ACP 接入按供应商各建一个中枢，同一组 `/api/harness/acp/*` 路由以 `?vendor=` 区分，能力差异由 `vendorFeatures` 下发；内嵌「Coda 模型路由」插件经覆盖层随本次启动加载，生成请求经回环模型桥转给宿主模型路由；完全访问是 `dsh` 自己的权限预设，须主人亲手选择并确认，Coda 不代答授权。

### 7.15 CD0：Coda 通用原生文档引擎（`codaDocs`）立项摘要

唯一以 [`codaDocsDesign.md`](./codaDocsDesign.md) 为准。要点（`CD-D1`～`CD-D13`）：基础能力层新建 `crates/codaDocs`（`coda-docs`，只依赖 `coda-core`），能力入口归 Coda for Work，Coda Bot、Science、Harness 按 feature 复用；依赖边界为纯 Rust + 许可白名单 crate + 内部接口隔离，自研集中在 OOXML 局部写回、会话与协议、隔离执行、编辑器与 Agent 工具；按「读 → 看 → 改 → 生成」分期：D0a 修 `files.read` 与协作空间附件读取、D0b 画布 `fileNode`、D0c 会话与写回骨架、D1 PDF 查看、D2 Word、D3 Excel、D4 PDF 编辑与生成、D5 PPT；v1 只交付桌面三端，移动端待移动端开发推进后另行适配；测试、样本与基准放仓库外。

## 8. 已定决策

**2026-11-25**

| 编号 | 问题 | 决定 | 落实位置 |
| --- | --- | --- | --- |
| D1 | codacli 仓库 | [Waitforw1nd/codacli](https://github.com/Waitforw1nd/codacli)（2026-12-11 由 NoHumanCode 改名）。内核只在该仓库实现，本仓库的 `crates/codaKernel` 改作适配层 | 4.2、第 5 节 |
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
| D11 | Harness 定位 | 移除 DSH 兼容；面向专业开发者，界面与易用性同时照顾 vibe coding 用户（补记：旧兼容层不恢复，本机 DeepSeek Harness 改经 ACP 内核接入，见 7.14） | 4.4、7.2、7.14 |
| D12 | Coda CLI 的去向 | 并入 Harness，作为 Harness 的 CLI 形态；内核名保留 codacli；`cli` 不再是产品 ID | 第 1 节、4.2、第 6 节、7.5 |
| D13 | 实现语言 | 客户端的后端与内核尽量用原生 Rust | 3.3 |
| D14 | Coda for Science 的代码位置 | 放本仓库，共用 Rust 核心、统一版本与发布链路 | 4.5、第 5 节 |
| D15 | 服务端是否纳入 Rust 优先 | 暂不纳入，先不处理；`apps/lite`、`apps/relay` 等服务端继续用 Bun/TS | 3.3 |

## 9. 实施时需同步修改的规范条目

第 7 节每个阶段落地时，在同一次改动中同步 `AGENTS.md` 受影响条目、相关领域文档、目录 `readme.md`、[`docMap.md`](./docMap.md) 与根 `README.md`“产品系列”表。待补：M6 独立 App 对外发布与 N2 按需签名包落地时的发布与工具组说明。
