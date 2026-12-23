# 共享契约

`@coda/contracts` 提供前后端共用的类型、工程清单解析和相关数据处理工具。

## 公开入口

`ClientBotSpace` 是本机账号状态和登录结果中可选的空间选择状态。`desktopAccountSpace` 仅接收 `ClientBotSpaceChange` 中的版本摘要，目标目录和归属由宿主确定。

`ClientBotOwnership` 是本机账号状态和登录成功结果中可选的 `botOwnership` 字段，供两端核对[对话归属](../../docs/botContinuity.md#切换账号与对话归属)。主工作机接力通过 `BOT_PHONE_OWNER_MISMATCH` 和 `BOT_DESKTOP_OWNER_MISMATCH` 区分冲突端。

`ClientKernelQuery`、`ClientKernelModel` 与 `ClientKernelCatalog` 对应 [Bot 原生模型](../../docs/botLocalKernelsDesign.md#原生模型与对话)的桌面本机和可信设备入口。回合事件复用同一目录。

[设置保存](./frontendApi.json)与按会话保存内核（桌面 `botKernelSave`、受信设备 `botRelayKernel`）登记运行中切换内核的占用响应。受信设备的 `botRelayList` 返回带内核与修订的会话列表，[接力会话一览](../../docs/botRelaySessionsDesign.md)用它合并本机与远端会话。`ClientKernelAccess` 对应[桌面分享授权](../../docs/botLocalKernelsDesign.md#查看和撤回分享授权)。`ClientLoginProgress` 供两端展示[登录进度](../../docs/botContinuity.md#登录处理)。主工作机的工作台领取和回执使用桌面入口。本机管理和受信设备入口从 C4 清单生成，变更、待同步角色和[缺失附件数量](../../docs/botContinuity.md#存量对话与附件)由 `ClientBotSync` 传递，消息删除、角色移除与保留预览共用 Bot 通道入口，`ClientBotRevision` 逐个绑定删除预览与会话文件，调用位置见[对话同步](../../docs/botContinuity.md)。

| 入口 | 源码 | 职责 |
| --- | --- | --- |
| `@coda/contracts/hostApi` | [src/hostApi.ts](./src/hostApi.ts) | C1 插件宿主能力门禁契约与参数校验 |
| `@coda/contracts/ai` | [src/ai.ts](./src/ai.ts) | 模型、消息与上下文通用校验类型 |
| `@coda/contracts/kernelEvent` | [src/kernelEvent.ts](./src/kernelEvent.ts) | C3 v2 内核命令、事件与正文安全处理工具 |
| `@coda/contracts/sessionFile` | [src/sessionFile.ts](./src/sessionFile.ts) | C3 v2 JSONL 会话头与条目 Schema |
| `@coda/contracts/apiInventory` | [src/apiInventory.ts](./src/apiInventory.ts) | C4 前后端路由清单 `frontendApi.json` 校验 Schema |
| `@coda/contracts/agent/types` | [src/agent/types.ts](./src/agent/types.ts) | Agent 事件、Bot 原生模型菜单与输入能力、引用、上下文、子 Agent 与宿主会话输入动作类型 |
| `@coda/contracts/agent/mentionSources` | [src/agent/mentionSources.ts](./src/agent/mentionSources.ts) | 画布节点输出引用的数据类型、查询和构造（不再有全局素材引用），以及按文件名判断媒体类型的 `mentionAssetType` |
| `@coda/contracts/singleAgent/types` | [src/singleAgent/types.ts](./src/singleAgent/types.ts) | 单 Agent 工具、结果、状态和事件类型 |
| `@coda/contracts/desktop` | [src/desktop.ts](./src/desktop.ts) | 桌面运行时、协议请求、更新信息以及工作台 / Harness / Science / News 模块签名包契约类型 |
| `@coda/contracts/productModules` | [src/productModules.ts](./src/productModules.ts) | 产品系列 ID、模块注册表（`Work`、`Harness`、`Science`、`News`）、固定一级入口顺序与包/设置键元数据 |
| `@coda/contracts/clientPolicy` | [src/clientPolicy.ts](./src/clientPolicy.ts) | 多端共用数据类型与可信接力操作权限分级 |
| `@coda/contracts/clientApi` | [src/clientApi.ts](./src/clientApi.ts) | 从 C4 的 client 登记生成的接口清单，和 Swift、Rust 一同输出 |
| `@coda/contracts/harnessRelay` | [src/harnessRelay.ts](./src/harnessRelay.ts) | 可信设备申请、批准、撤销与会话收回的管理视图及接力事件。仅限原生设备，详见[立项设计](../../docs/iosNativeDesign.md) |
| `@coda/contracts/harnessAcp` | [src/harnessAcp.ts](./src/harnessAcp.ts) | Coda Harness 外部 ACP 内核（`/api/harness/acp/*`，按供应商 `agy` / `dsh` / `codex`，请求带查询参数 `vendor`，含 Codex 会话写入占用标记 `codexWriterBusy`、本机输入栏操作、目标事件与远程内核标识）前后端共用契约 |
| `@coda/contracts/harnessRemote` | [src/harnessRemote.ts](./src/harnessRemote.ts) | Coda Harness 远程 VPS（`/api/harness/remote/*`）前后端共用契约，含远程工具包外部授权卡（`toolkit.approval` / `toolkit.approvalResolved` 事件、`/toolkit/approvals`）与对外 MCP 授权（`/toolkit/grants`） |
| `@coda/contracts/news` | [src/news.ts](./src/news.ts) | Coda News（`/api/news/*`）前后端共用契约：频道/早晚报/快讯条目/正文清洗/三口吻流式锐评/OPML 与 4 源 Agent 脉搏快照 |
| `@coda/contracts/projectManifest` | [src/projectManifest.ts](./src/projectManifest.ts) | 工程清单类型、严格解析和素材路径生成 |
| `@coda/contracts/nodeMenu` | [src/nodeMenu.ts](./src/nodeMenu.ts) | 节点菜单的归一化、解析、过滤和序列化 |
| `@coda/contracts/modelReasoning` | [src/modelReasoning.ts](./src/modelReasoning.ts) | 模型思考等级、类型与中文档位名 `thinkingLevelLabels` |
| `@coda/contracts/modelData` | [src/modelData.ts](./src/modelData.ts) | 内置聊天模型元数据表 `modelGroups`（真相源位于 [data/models.json](./data/models.json)，TS 与 `crates/codaRuntime/build.rs` 双端共读） |
| `@coda/contracts/customModel` | [src/customModel.ts](./src/customModel.ts) | 自定义供应商模型标识的生成、解析与展示 |
| `@coda/contracts/documentFormats` | [src/documentFormats.ts](./src/documentFormats.ts) | 文档和文本格式、MIME 类型识别与文本解码 |
| `@coda/contracts/agent/toolCalls` | [src/agent/toolCalls.ts](./src/agent/toolCalls.ts) | 工作台调用、提问卡片、工具调用状态与工具执行结果的共享类型 |
| `@coda/contracts/canvas` | [src/canvas.ts](./src/canvas.ts) | 工作台画布上下文、节点工具接口与画布操作 Zod Schema（`canvasSchemas`、`canvasOperations`） |
| `@coda/contracts/canvasShortcuts` | [src/canvasShortcuts.ts](./src/canvasShortcuts.ts) | 画布快捷键默认值、字段清单、规范化与按键匹配纯函数 |
| `@coda/contracts/appShortcuts` | [src/appShortcuts.ts](./src/appShortcuts.ts) | 应用快捷键目录（通用与各模块命令、[Bot 对话内查找](../../docs/botMode.md#对话内查找)和默认键位）、系统保留键、绑定校验、冲突判断与按键识别纯函数；应用级快捷键的唯一清单（Work 画布内的键位另见 `canvasShortcuts`） |
| `@coda/contracts/workspace` | [src/workspace.ts](./src/workspace.ts) | Coda for Work 协作空间前后端、Worker 与工作台共享类型契约 |
| `@coda/contracts/pluginManifest` | [src/pluginManifest.ts](./src/pluginManifest.ts) | 四类插件共用的清单字段规则、长度上限、严格 SemVer 比较与文件头解析 |
| `@coda/contracts/settingsSave` | [src/settingsSave.ts](./src/settingsSave.ts) | `PUT /api/settings/save` 的请求结构（Zod）；`exportContracts` 另导出 input JSON Schema [`settingsSaveInput.json`](./settingsSaveInput.json) 供桌面 Rust 宿主先行校验，不可导出的检查见 [`scripts/settingsSchema.ts`](./scripts/settingsSchema.ts) |

## 职责与边界

- C1–C4 跨语言契约入口：`./hostApi`（C1，面向自定义 v2 工具插件）、`./pluginManifest`（C2 v2 与 v1 清单校验）、`./kernelEvent` 与 `./sessionFile`（C3 v2）、`./apiInventory`（C4，校验脚本 [`scripts/validateApiInventory.ts`](./scripts/validateApiInventory.ts)）、`./canvas`（画布上下文与操作 Schema）。修改契约后须按[白皮书第 3.4 节](../../docs/developerWhitepaper.md#34-重新生成跨端契约类型与校验要求)重新导出，跨端生成物位置与适用范围见该节。
- C3 v2 的 `./kernelEvent` 提供严格 schema、`prepareKernelWriteText` 与 `prepareKernelToolResult`；后两者只供新正文的可信生产端，不可用于读取或迁移。`./sessionFile` 严格验证 v2，旧文件先识别版本。详见[写入边界](../agentKernel/readme.md)。
- 运行时只依赖 `@coda/identity` 与 Zod，不依赖 `@coda/tools-scaffold` 或任何插件实现包；四个插件脚手架和 [`@coda/server-kit`](../serverKit) 反向依赖本包。
- [桌面外壳](../../apps/desktop/shell)、[桌面前端](../../apps/desktop/web)、[轻量工作台服务](../../apps/lite/server)、[`@coda/bot`](../bot)、[`@coda/host`](../host)、[`@coda/agent-kernel`](../agentKernel)、Work / Harness / Science / News 模块包（[`@coda/workbench`](../workbench)、[`@coda/harness`](../harness)、[`@coda/science`](../science)、[`@coda/news`](../news)）、[`@coda/server-kit`](../serverKit)、四个插件脚手架和 [`@coda/model-icons`](../modelIcons) 使用这些公开子路径。
- 工程清单入口只定义结构、解析和路径规则；清单文件的读写由宿主负责。清单中的站点和用户标识只用于提示，不是授权依据。
- 本包不提供 Agent 运行时或桌面宿主的具体实现；宿主按契约装配相应能力。

## 常用命令

在本包目录执行：

| 命令 | 用途 |
| --- | --- |
| `bun run typecheck` | 执行本包 TypeScript 类型检查。 |
| `bun run validate:inventory` | 用 `apiInventorySchema` 校验 `frontendApi.json`、Rust 路由、Swift 与 TypeScript 入口和原生像素帧是否同步，并交叉核对协作空间工具目录 `crates/codaWork/src/toolCatalog.rs` 与路由归类等登记点，防止漂移。 |

## 相关规范

- [仓库模块边界](../../AGENTS.md#模块边界)
- [开发者规则与架构白皮书](../../docs/developerWhitepaper.md)
- [跨端接力：工程清单与素材路径](../../docs/crossDeviceHandoff.md#2-严格工程清单与素材路径)
