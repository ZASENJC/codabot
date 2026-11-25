# Coda 产品系列与模块架构

> 状态（2026-11-25）：第 1–6 节是现行的产品分类与代码归属规则，新代码按此放置；第 7 节起是规划，每个阶段都写明开工条件。与 [`AGENTS.md`](../AGENTS.md) 冲突时以 `AGENTS.md` 为准；“现状”与源码不一致时以源码为准并更正本文。

## 1. 产品系列

Coda 是一个产品系列，以 **Coda Bot** 为主体。另外三个产品都能作为模块装进 Coda Bot：每个模块在 Coda Bot 里有一个前端一级入口，可以单独关闭或删除。

| 产品 | 产品 ID | 定位 | 装进 Coda Bot 后的形态 | 关闭／删除 |
| --- | --- | --- | --- | --- |
| **Coda Bot**（codabot） | `bot` | 主体：个人 Agent（Coda 对话）、账号、设置、插件、记忆、设备互联与接力、模块管理 | 宿主本身 | 不能关闭或删除 |
| **Coda CLI**（codacli） | `cli` | 自研 Agent 核心及其命令行程序；完成后替换现有 pi 内核 | 内核替换 pi 后并入宿主底座常驻；命令行程序与 CLI 入口是模块 | 入口与命令行程序可关可删；内核不随模块删除 |
| **Coda Work**（codawork） | `work` | 工作台画布：工程首页、画布、文件面板、素材库 | 后端深度融合在宿主中常驻；前端是按需下载的签名包 | 可关可删：删的是前端包，后端保留 |
| **Coda Harness**（codaharness） | `harness` | 工程 harness：基于自研核心的内置 harness，并兼容本机 DeepSeek Harness（DSH） | 前端是可下载的模块包；DSH 适配是可启停、可卸载的模块进程；内置 harness 跑在宿主的共享内核上 | 可关可删 |

SSO、模型网关、接力中继、线上 Web 后端、官网、统计与反馈等服务端（`apps/sso`、`apps/gateway`、`apps/relay`、`apps/lite`、`apps/site`、`apps/telemetry`、`apps/feedback`）服务整个系列，不属于任何一个产品模块。`AGENTS.md` 的“四大核心”按部署单元划分，本文按客户端产品划分，两者互不替代。

## 2. 总体结构

```mermaid
flowchart TB
  subgraph bot["Coda Bot（宿主，常驻）"]
    entry["一级入口<br/>Coda · Work · Harness · CLI"]
    codaUi["Coda 对话页"]
    host["宿主后端<br/>Bot 胶水 · 工具注册 · MCP · 工作区文件<br/>页面控制 · 模块进程宿主 · 模块包下载验签"]
    kernel["Agent 内核<br/>现为 pi，完成后换成 codacli"]
  end
  work["Coda Work 前端包<br/>@coda/workbench"]
  harness["Coda Harness 前端包<br/>拆包后为 @coda/harness"]
  dsh["DSH 适配模块进程<br/>@coda/dsh-harness"]
  cli["Coda CLI<br/>自研内核与命令行程序（独立仓库）"]

  entry --> codaUi
  entry -. 已安装且启用 .-> work
  entry -. 已安装且启用 .-> harness
  entry -. 已安装且启用 .-> cli
  codaUi --> host
  work --> host
  harness --> host
  host --> kernel
  host --> dsh
  cli -. 实现 C3 契约 .-> kernel

  classDef base fill:#EFF6FF,stroke:#3B82F6,color:#1E3A8A
  classDef module fill:#F0FDFA,stroke:#14B8A6,color:#134E4A
  classDef core fill:#F5F3FF,stroke:#8B5CF6,color:#4C1D95
  class entry,codaUi,host base
  class work,harness,dsh module
  class kernel,cli core
```

## 3. 模块规则

1. **后端常驻、前端下载、外部进程可删。** 产品模块的后端能力一律放在 Coda Bot 宿主（`apps/desktop/server`，Tauri 桌面建置另有 `crates/*`）。这些能力 Coda 与对外 MCP 同样在用，不随模块删除。模块可下载、可删除的只有两类：前端签名包，以及外部进程（DSH、命令行程序）。
2. **一级入口。** 一级入口由 Coda 加上已安装且启用的模块组成，顺序固定为 Coda → Work → Harness → CLI。模块不可用时，它的入口和路由都不出现，路由守卫回到 `/coda`。手机端只有 Coda。线上 Web 打包 Work，不提供 Harness 与 CLI。接力页面按桌面的 `hostCapabilities` 决定。
3. **关闭与删除。** 统一沿用 Work 已实现的做法（见 [`packages/workbench/readme.md`](../packages/workbench/readme.md)“签名包、下载与删除”“开关与现状”）：
   - **关闭**只管界面：隐藏入口，已下载的部分仍可被 Coda 在后台使用。关闭前，按该模块的离开守卫保存并释放占用。
   - **删除**会删掉前端包与外部进程文件，留下 `removed` 标记，之后不再自动下载；工程、会话、设置与模块数据保留。删除后，依赖该模块的 Coda 工具与 MCP 工具停用，提示词也不再提及。
   - 每个模块有两个门控状态：已安装（服务端 `isXInstalled()`、前端 `xInstalled`），以及可用（已安装且开关开启：`isXAvailable()`、`xAvailable`）。
4. **单一信任根。** 下载的模块包与 Coda 同版本，用桌面更新的同一把 Ed25519 密钥签名。签名 payload 用 `kind` 区分（已有 `workbench`，规划新增 `harness`、`cli`），不同模块的签名不能互相冒用。不另建信任根，不放宽验签。每个模块有自己的宿主接口版本号，接口不兼容时加一。
5. **模块之间不互相导入。** 前端模块包只依赖宿主注入的接口（Work 是 `WorkbenchHost`），不导入 `apps/*`，也不导入其他模块包。模块之间的联动（如在 Work 工作区里打开 Harness）由宿主转接，任一方不可用时，联动入口隐藏。
6. **一份能力实现。** 模块对外提供的能力仍按 `AGENTS.md`“工具化与 MCP”做成工具，由 Coda、内置 Agent 与对外 MCP 共用，不另建 Coda 专用或 MCP 专用实现。
7. **Coda Bot 不做成模块。** 宿主、Coda 对话、账号、设置、插件、记忆与接力都不可关闭或删除。

## 4. 各产品的现状与目标

### 4.1 Coda Bot

- **现状**：Coda（`/coda`）与 Work（`/home`、`/module/*`、`/workspace`）是按路由切换的两种模式（`apps/desktop/web/src/lib/appMode.ts`）。首次启动时分屏选择模式，之后用模式切换按钮来回切换。「设置 → 独立模块」管理工作台的下载、开关与删除，以及模块进程（目前只有 DSH）的启用、停用与卸载（`components/settings/panels/modules.vue`）。
- **目标**：用一级入口取代 Coda / Work 二选一。「设置 → 独立模块」改为「设置 → 模块」，按产品模块注册表列出 Work、Harness、CLI；DSH 作为 Harness 下的子项。

### 4.2 Coda CLI

- **定位**：自研 Agent 核心加命令行程序，在独立项目中开发（仓库位置待登记，见第 8 节 D1）。本仓库只经 C3 v2 契约接入：`@coda/agent-kernel`（TS 接口）、`@coda/contracts` 的 `kernelEvent` 与 `sessionFile`，以及 `packages/contracts/clientSchema.json`。`crates/codaKernel` 是此前在本仓库完成的 E1/E2 阶段成果（会话 codec、受信会话保存与串流内核），没有接入产品。
- **分两层**：
  - **内核层**：替换 pi 后，成为 Coda Bot 与 Coda Harness 共用的执行内核，属于宿主底座，不随 CLI 模块删除。
  - **产品层**：命令行程序，以及它在 Coda Bot 里的 CLI 一级入口，可关可删。
- **现状**：产品继续用 pi。[`clientRefactorMap.md`](./clientRefactorMap.md) 第 4 节的 pi 解耦停在第 5 步，适配器在 `apps/desktop/server/src/agent/kernel/pi/`。适配器以外仍有 39 个源码文件直接引用 `@earendil-works/pi-*`（2026-11-25 统计，主要在 `utils/bot`、`agent/runtime`、`agent/tools`），还没有达到“只剩适配器”。会话仍是 pi 格式。
- **目标**：codacli 实现 C3 v2 后，经内核开关与 pi 双跑对比，再默认启用，最后移除 pi（第 7 节 M3、M4）。

### 4.3 Coda Work

- **现状**：`@coda/workbench` 已经做到后端常驻、前端按需下载签名包、可开关、可删除（`checkpoint/20261125/workFrontend/01`）。但包内还带着 Harness 的页面：`src/module/`、`src/harnessPicker.vue`、`src/codaWork.ts`。
- **目标**：包内只留 Work 本身，即首页、画布、文件面板与素材库。Harness 页面拆到 Coda Harness（M2）。包名、签名 `kind: "workbench"` 与设置 `settings.workbench.enabled` 已经发布，保留不改。

### 4.4 Coda Harness

- **现状**：
  - 独立模块页在 `@coda/workbench` 的 `src/module/`：`index.vue` 用于 DSH 与其他本机模块，`piAgent.vue` 是内置 pi-coding-agent。harness 清单在 `src/codaWork.ts`，所选 harness 存在设置 `codaWork.harness`。
  - DSH 适配由 `packages/dshHarness` 构建为 `deepseekHarness.module.js`，经 `/api/modules/*` 启用、停用与卸载，模块显示名仍是“Coda Bot Work”。
  - 工作区顶部「工作台 | 文件 | Work」中的「Work」覆盖层，实际打开的是 harness。
  - 行为细节见 [`moduleBoundaries.md`](./moduleBoundaries.md)“独立 Harness 模块”。
- **目标**：
  - 拆出前端包 `packages/harness`（`@coda/harness`），定义 `HarnessHost` 契约，签名包为 `kind: "harness"`（M2）。
  - codacli 接入后，内置 harness 改用自研内核；替换完成前，pi-coding-agent 作为过渡入口保留（M3）。
  - DSH 兼容保留，作为 Harness 下的适配项。

## 5. 代码归属

| 归属 | 目录 | 说明 |
| --- | --- | --- |
| Coda Bot 宿主 | `apps/desktop/{shell,server,web,mobile,updateServer}`、`crates/{codaCore,codaHost,codaPluginHost,codaMobile,codaContracts}` | Work、Harness 的后端也在宿主中常驻 |
| Coda Bot 本体与扩展 | `packages/{bot,tools,toolScaffold,teams,teamScaffold,skills,mcp,host}` | 人设与权限审查、工具插件、团队、技能、MCP、插件宿主契约 |
| Coda Work | `packages/workbench`（前端包）、`packages/{nodes,nodeScaffold,nodeShared,ext,extScaffold,musicAudio}` | 宿主中的常驻部分：`apps/desktop/server/src/utils/workbench`（下载与验签）、工作区文件接口、`utils/bot/workbench.ts`（Coda 操作工作台）、前端 `lib/workbench.ts` 与 `lib/workbenchState.ts` |
| Coda Harness | 暂在 `packages/workbench` 的 `src/module/`、`src/harnessPicker.vue`、`src/codaWork.ts`（M2 拆到 `packages/harness`）；`packages/dshHarness` | 宿主中的常驻部分：`utils/modules` 与 `routes/modules/*`（模块进程宿主）、`/api/agent/*`（内置 Agent，Work 画布浮窗也用） |
| Coda CLI | 独立仓库 | 本仓库的接入面：`packages/agentKernel`、`@coda/contracts` 的 `kernelEvent` 与 `sessionFile`、`crates/codaKernel`（E1/E2）、`apps/desktop/server/src/agent/kernel/`（现为 pi 适配器，即被替换的对象） |
| 系列共用基础 | `packages/{contracts,serverKit,file,providers,media,music,musicServer,asr,ffmpeg,modelIcons,i18n,identity,billing,ssoData}` | 契约、文件、模型与媒体协议、身份与计费 |
| 系列共用服务端 | `apps/{sso,gateway,lite,relay,site,telemetry,feedback}` | 不属于任何产品模块 |

新增代码先按上表判断归属。跨产品共用的放进“系列共用基础”或宿主，不放进某个模块包。

## 6. 命名与标识

- **显示名**：产品全称为 Coda Bot、Coda CLI、Coda Work、Coda Harness；一级入口文案为 Coda、Work、Harness、CLI（品牌名不翻译）。
- **产品 ID**：`bot`、`cli`、`work`、`harness`。新代码、设置键、路由与签名 `kind` 都用这组 ID。已经发布的 Work 标识保留：`@coda/workbench`、`kind: "workbench"`、`settings.workbench.enabled`、路由 `/home` 与 `/workspace`。
- **旧标识冲突**：下表的旧标识改名之前，不得与 Coda Harness 混用。

| 旧标识 | 实际指 | 处理 |
| --- | --- | --- |
| `appMode` 的 `"harness"`、设置 `botModeChoice: "harness"` | Coda Work | M1 改为 `"work"`，读到旧值时迁移 |
| 设置 `codaWork.harness`、`packages/workbench/src/codaWork.ts` | Harness 选择 | M2 随拆包移到 Harness，设置键改到 `harness` 下，读到旧键时迁移 |
| 工作区顶部切换里的「Work」覆盖层 | Coda Harness | M1 文案改为「Harness」 |
| DSH 模块显示名“Coda Bot Work” | Coda Harness | M1 改为“Coda Harness”；模块 ID `deepseekHarness` 不改（沿用已有数据目录与安装记录） |
| Coda 工具 `openInHarness` | 在 Coda Work 中打开工程 | 工具名不改（会话历史与 `reviewToolCall()` 登记沿用），只改描述 |
| 路由 `/module/:name?` | Coda Harness | M2 改为 `/harness/:name?`，旧路径重定向 |
| 文档中的“harness 模式”“Coda Bot Work” | Coda Work 或 Coda Harness | 随对应阶段改 |

## 7. 后续工作路线

| 阶段 | 内容 | 开工条件 | 完成标准 |
| --- | --- | --- | --- |
| M0 | 本文：产品分类、代码归属与路线（仅文档） | — | 已完成 |
| M1 | 产品模块注册表、一级入口、设置「模块」页、旧标识改名 | 当前工作树中 `apps/desktop/web`、`packages/workbench`、`packages/contracts` 等未提交改动已由所属会话提交 | 一级入口按模块可用性显示；Work 的关闭、删除行为不回退；旧设置值可读 |
| M2 | Harness 前端拆包与签名包 | M1 完成 | `@coda/workbench` 不含 harness 页；Harness 可单独下载、关闭、删除；桌面产物不含两个模块包 |
| M3 | codacli 接入与双跑 | codacli 交付 C3 v2 实现；D1–D3 已定 | `settings.agent.kernel` 可切换；同一批会话双跑的 KernelEvent 与结果对比通过；内置 harness 可用 codacli |
| M4 | 默认启用 codacli，移除 pi | M3 对比通过，并经用户同意 | 不再依赖 `@earendil-works/pi-*`；规范同步 |

M1 与 M2 改动的是同一批前端文件，在同一条线上依次做。M3 主要改 `apps/desktop/server/src/agent/` 与 codacli 仓库，可与 M1、M2 并行。

### 7.1 M1：入口与命名

1. 在 `@coda/contracts` 新增产品模块注册表，列出各模块的 ID、显示名、签名包 `kind`、宿主接口版本、是否可删除、支持的平台。宿主前后端都只从这里读取。
2. 前端一级入口取代模式切换。`appMode` 的 `"harness"` 改为 `"work"`，读到旧的 `botModeChoice` 值时迁移。路由守卫按模块可用性放行。首次启动的分屏是否保留见 D6。
3. 「设置 → 独立模块」改为「设置 → 模块」，按注册表列出模块，DSH 作为 Harness 的子项。
4. 按第 6 节改文案：工作区覆盖层显示「Harness」，DSH 模块显示“Coda Harness”，`openInHarness` 只改描述。同步修改 `docs/botMode.md` 的术语。
5. 验证：`apps/desktop/web`、`packages/workbench` 的 `typecheck` 与 `build`、`build:web`，以及 `CODA_WEB_WORKBENCH=installed` 构建；在实际应用里点测一级入口，Work 的关闭、删除与重新下载，以及旧设置的迁移。

### 7.2 M2：Harness 拆包

1. 新建 `packages/harness`（`@coda/harness`），移入 `module/index.vue`、`module/piAgent.vue`、`harnessPicker.vue` 与 harness 清单。定义 `HarnessHost` 与 `harnessHostVersion`，宿主经 `lib/harness.ts` 的 `loadHarness()` 加载。
2. 把工作台的下载、验签与删除（`utils/workbench`）抽成按 `kind` 区分的通用实现，Work 与 Harness 共用，仍只有一个信任根。`publishRelease.ts` 增加 `harness-<版本>.*` 的打包、签名与上传（只进 R2，先于平台清单）。
3. Work 工作区的 Harness 覆盖层改为经宿主转接 `@coda/harness` 的公开入口，两个模块都可用时才显示。`workbenchHostVersion` 加一，删掉只给 harness 页用的宿主字段。
4. 路由 `/module/:name?` 改为 `/harness/:name?`，保留重定向。
5. 同步修改 `AGENTS.md`“模块边界 · 工作台”、`packages/workbench/readme.md`、`docs/moduleBoundaries.md`，新增 `packages/harness/readme.md`。
6. 验证：两个包和宿主的 `typecheck` 与构建，确认桌面产物不含两个模块包；Harness 的下载、验签失败、关闭与删除，以及删除后 Work 隐藏 Harness 覆盖层；改动涉及打包脚本，须在 `Windows 构建机` 构建。

### 7.3 M3：codacli 接入

1. 按 D1、D2 确定 codacli 的引入方式。宿主新增 `apps/desktop/server/src/agent/kernel/codacli/`（或 Rust 侧接线）实现同一份 C3 v2。
2. 新增 `settings.agent.kernel = "pi" | "codacli"`，缺省 `pi`，先只在开发者设置里可见。
3. 按 D3 处理会话格式，切换内核后历史会话不丢。
4. 用同一批会话分别跑两个内核，对比 KernelEvent 与最终结果，重点看压缩、工具调度、权限审查与取消。`reviewToolCall()` 的审查链路不得因内核切换而放宽。
5. Coda Harness 的内置 harness 改用 codacli，pi-coding-agent 保留为过渡入口。
6. 按 D4、D5 做 CLI 一级入口与命令行程序的分发。

### 7.4 M4：替换 pi

1. 默认启用 codacli，pi 适配器保留一个版本作为回退。
2. 下一个版本删除 pi 适配器与 `@earendil-works/pi-*` 依赖，同时结束节点 UMD 的 `legacyNodeAi` 过渡期。
3. 同步修改第 9 节列出的规范条目。
4. pi 移除后，[`clientRefactorMap.md`](./clientRefactorMap.md) 第 5 节的“移除 Bun”重新满足前提。是否推进，须用户另行决定。

## 8. 待确认决策

| 编号 | 问题 | 建议 |
| --- | --- | --- |
| D1 | codacli 仓库位置，以及它和 `crates/codaKernel` 的关系 | codacli 仓库作为内核的唯一实现，本仓库的 `crates/codaKernel` 冻结为参考，接入时以依赖引入，不在两处各写一份 |
| D2 | codacli 的接入形态 | Tauri 桌面与 Android 以 Rust crate 链入主进程（与重构地图的终态一致）；Bun 阶段经本机受信通道调用 |
| D3 | 会话格式 | 切换时，把 pi v3 会话按 C3 v2“历史转换”规则无损迁移到 Coda v2 JSONL，原文件保留；不能无损转换的会话保留为 pi 格式只读。C 工作流第 4 步此前被拒绝，替换 pi 时需要重新决定 |
| D4 | CLI 一级入口的页面形态 | 待 codacli 确定命令行交互形态后再定。初步建议是一个内嵌终端，在所选工程目录里运行 codacli |
| D5 | 命令行程序的分发 | 与 Coda 同版本、按平台签名（`kind: "cli"`，平台前缀沿用更新清单），按需下载 |
| D6 | 首次启动的分屏选择 | 保留 Coda / Work 两项，Harness 与 CLI 只经一级入口进入 |
| D7 | Harness 是否进线上 Web | 不进，DSH 与内置 harness 都需要本机；接力时按桌面的 `hostCapabilities` 决定 |

## 9. 实施时需同步修改的规范条目

- `AGENTS.md`“模块边界 · 工作台”：M2 完成后，把 `/module/*` 与 harness 页从 Work 的描述中移出，补 Harness 包的边界。
- `AGENTS.md`“Bot 本体”：M1 改名后，把“harness（界面名 Work）”改为 Work，并补 Harness。
- `AGENTS.md` 中“bot 复用内置 Agent 的 `run()`”“技术栈统一（含 pi 运行时）”：M4 改为 codacli。
- `docs/botMode.md` 的术语，`docs/moduleBoundaries.md`“独立 Harness 模块”，`packages/workbench/readme.md`，`docs/clientRefactorMap.md` 第 4、7、8 节。
