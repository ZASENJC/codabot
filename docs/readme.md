# Coda Bot 文档目录

[返回项目首页](../README.md)

## 项目介绍与开发总纲

[简体中文 README](../README.md) 是唯一持续维护的项目介绍（分「面向用户」「面向插件与扩展开发者」与「面向参与共建的开发者」三篇，配图存放于 `docs/assets/readme/`，提供浅色与深色双模式自适应版本）；[AGENTS.md](../AGENTS.md) 是全仓最高优先级的唯一硬性总纲。任何功能更新、重构或变更前必须先按 [文档地图](./docMap.md) 阅读对应文档，变更完成后必须实时同步更新文档并清理过期内容，保持每类规则唯一权威来源。

## 核心规范白皮书（唯一规则源）

- [开发规范总纲](../AGENTS.md)与[按任务加载的强制细则](./rules/)共同生效。按总纲中的触发条件选读，规则只在所属章节修改。
- [开发者规则与架构白皮书](./developerWhitepaper.md)：客户端 Rust 宿主模块（`apps/desktop/shell` + `crates/*`）、C1–C4 跨语言契约、全类型插件体系（原生内置工具 + 自定义 v2 `toolsV2` QuickJS + 节点/扩展/团队/技能）与宿主登记唯一规范。
- [产品系列与模块架构](./productFamily.md)：Coda Bot、Coda Harness（含 CLI）、Coda for Work、Coda for Science 与 Coda News 的定位、代码归属规则（第 1–6 节现行）与后续路线（第 7–9 节规划）。
- [Coda 设计规范 v3.0「辉光」](./designSystem.md)：全产品家族（Coda Bot / Work / Harness / Science）、独立桌面 App、Android 与官网共用的唯一前端视觉与交互规范。

## 使用、运维与架构现状

- [文档地图](./docMap.md)：按任务类型决定先读哪些文档、查不到时按什么顺序补信息；各立项的当前状态也以它为索引。
- [功能架构地图](./featureMap.md) · [查询命令](./featureMap.ts) — 用 `bun run map 文档保存` 从功能名、API 或路径定位代码，按需列出本地依赖、包和工具。用 `bun run map --section docs/developerWhitepaper.md 2.4` 定位具体章节。
- [项目地图](./projectMap.md)：执行设备、宿主与回合、产品状态、插件和构建边界。[Runtime 依赖索引](./codaRuntimeDependencies.md#模块总览)可按模块查直接上游和下游。详细清单按当前检出版本查询。
- [使用教程](https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf)：日常操作与创作流程。
- [开发与扩展指南](./development.md)：源码运行、插件扩展、桌面打包和更新发布。
- [贡献指南](../CONTRIBUTING.md)：开发环境准备、代码定位与验证命令。
- [Coda Harness Linux 端测试规范](./harnessLinuxTestSpec.md)与[空白执行记录表](./harnessLinuxTestRecord.md)：桌面安装、本机与远程内核、性能对照和缺陷复测。
- [Coda 本体与模块入口](./botMode.md)：Coda Bot 本体的模块划分、共享运行时、模块切换与权限边界。
- [内核、插件与 Bot 架构关系图](./corePluginBotArchitecture.md)：内核、插件接入、工具调用审查时序与数据边界。
- [上下文压缩与记忆系统](./memoryAndContext.md)：上下文压缩、长期记忆与向量混合检索现状。
- [跨端工程交接与最终模型边界](./crossDeviceHandoff.md)：工程清单、本地目录权威与跨端接力规则。
- [双端模块边界](./moduleBoundaries.md)：共享业务核心与线上 Web、客户端的组装边界。
- [多用户后端](./cloudRuntime.md)：线上 Web 后端的对象存储、任务幂等与会话边界。
- [视频与音频兼容层规范](./mediaCompatibilityLayer.md)：固定通用端口与 `@coda/providers/compat` 多厂商兼容转换。

## 立项设计

- [0.2.9 版本边界与验收](./integration029.md)（区分原预发布包与后续修复）
- [Windows 开始菜单快捷方式](./windowsStartMenuShortcutDesign.md)

- [宿主与 Harness 解耦方案](./codaDecouplingPlan.md)（[累计性能](./codaDecouplingPlan.md#累计性能实测) · [第八批性能](./codaDecouplingPlan.md#本批性能对照)，待实机验收）及 [Runtime 依赖索引](./codaRuntimeDependencies.md)，覆盖生命周期、列表一致性、研讨保存和工具边界。
- [News 官方推送与客户端同步](./newsOfficialFeedDesign.md)

各立项的阶段状态以文档开头的状态行与 [文档地图](./docMap.md) 为准，这里只列主题。

- [内置工具原生 Rust 化与客户端构建链去 Bun](./nativeToolsAndRustBuildDesign.md)：内置工具原生化与 `build.rs` 去 Bun（已完成），`cargo xtask` 构建发版编排（规划中）。
- [Coda for Science](./scienceDesign.md)：双安装形态、嵌入 Coda Bot、论文工作区、学术信源、多模型圆桌与绘图留痕。
- [Coda for Work 协作空间](./workWorkspaceDesign.md)、[协作空间工具包](./workWorkspaceToolkitDesign.md) 与 [Workspace MCP 接入指南](./workspaceMcpGuide.md)：离线本地与自建 `apps/workspace` 双形态、协作空间原生工具及三个 MCP 出口。
- [Coda 通用原生文档引擎总纲](./codaDocsDesign.md)（附 [D0a–D0c 底座与读取修复](./codaDocsCoreDesign.md)、[D1 / D4 PDF](./codaDocsPdfDesign.md)、[D2 Word](./codaDocsWordDesign.md)、[D3 Excel](./codaDocsExcelDesign.md)、[D5 PPT](./codaDocsPptDesign.md)）：纯 Rust + 许可白名单依赖的 Word / Excel / PDF / PPT 读取、查看、编辑与生成底层模块（`crates/codaDocs`）及共享前端包 `@coda/doc-editors`，能力归 Coda for Work 并服务全仓各模块；v1 只交付桌面三端（D0a–D5 已实现，待跨平台验收）。
- [模块分屏与独立窗口](./moduleSplitDesign.md)：从左侧一级入口导航轨把模块拖到页面里左右 / 上下分屏（分区尺寸可调），或拖出窗口单独显示；仅桌面 Coda Bot（MS0–MS3 已合入 `dev`，Linux 虚拟显示已部分验证）。
- [Coda Harness 远程 VPS 侧边栏](./harnessRemoteDesign.md)：真实 TUI 操控、文件与端口、工作树镜像同步。
- [Coda Harness 远程工具包开放](./harnessRemoteToolkitDesign.md)：侧栏 VPS 能力做成工具，开放给 codacli、ACP 内核与对外 MCP。
- [Coda Harness 远程联调](./harnessRemoteLinkDesign.md)：远端 Agent 读写本机同步工作区、请求本机命令。
- [Coda Harness 远程终端会话视图](./harnessTermViewDesign.md)：中栏以对话形式查看并操作远程终端里的原生 TUI 会话。
- [本机内核管理](./harnessKernelManagerDesign.md)：Codex、`agy`、`dsh` 的安装、更新、版本切换与 `dsh` 插件导入。
- [Coda Harness 外部 ACP 内核接入](./harnessAcpDesign.md) 与 [本机 DeepSeek Harness 内核](./harnessDshDesign.md)：`agy acp` 与 `dsh --profile acp` 两个本机 ACP 内核。
- [Coda Harness 本机 Codex CLI 与会话性能优化](./harnessCodexDesign.md)：原生与 Coda 模型通道、输入栏操作、目标、对话管理、计划模式与技能、会话恢复、Claude Code 与 Antigravity 性能优化和跨平台验收。
- [Coda Harness 会话指令](./harnessSlashCommandsDesign.md)：技能与面板动作搜索、ACP 命令来源与键盘交互。
- [工作连续性与用量可信度修复计划](./productReliabilityPlan.md)（已合入 `dev`，待实机验收）。覆盖草稿与版本保护、独立窗口、远程发送、记忆纠错、生成预算、上下文、费用与统计九项验收。
- [Coda Harness 问题修复计划](./harnessFixPlan.md)：五路只读审查汇总的 6 个工作流 48 条修复与执行规则。
- [受控浏览器安全与能力加固](./browserUseDesign.md)：网页污点、外传闸门、敏感输入交还主人与远程接管面板。
- [Coda Bot 分层记忆与周期整理](./tieredMemoryDesign.md)：高低熵分层、周期整理、遗忘与旁路提取。
- [Coda Bot 群聊架构（无主持）](./botGroupChatDesign.md)：显式 `@` 直达与未 `@` 全员并行自决。
- [分叉子代理](./subagentForkDesign.md)：`subAgent` 的 `context:"fork"` 模式。
- [持久化会话目标与自动续跑](./sessionGoalDesign.md)：`sessionGoal` 与自动续跑。
- [IM 连接改造（首期 QQ）](./imConnectorDesign.md)：收发分离、权限连接器与 QQ 会话记忆。
- [客户端诊断日志](./diagnosticLogDesign.md)：后端 `tracing` 落盘、请求编号与问题反馈附带日志。
- [远控媒体与显示器升级](./remoteDesktopMediaDesign.md)（已合入 `dev`，待实机验收），覆盖动态尺寸、GPU 传递、Wayland、多编码协商、物理与虚拟显示器。
- [Coda Bot 宿主机桌面远程控制](./remoteDesktopDesign.md)：常驻、局域网查看、虚拟指针，以及键鼠控制（RD1c）与自建 TURN 查看端中转（RD2a，已合入 `dev`，含 [`deploy/selfHostedTurn/`](../deploy/selfHostedTurn/readme.md)，待 Windows 跨网与多缩放实机验收）与规划中的官方有限中转节点（RD2c，`RD-D19`）。
- [设备屏幕](./deviceScreenDesign.md)（验证中）：为 UU 远程的控制设备建立比例匹配的虚拟屏并铺满窗口，支持 macOS 与 Windows。
- [Coda News](./newsDesign.md)：科技 / AI 资讯伴侣模块、`apps/news` 聚合与全局伴随抽屉。
- [Bot 单聊本地内核](./botLocalKernelsDesign.md)（已合入，跨机待验）。电脑端内核选择、输入框左侧模型菜单、启动与续接、上下文交接、附件与模块授权。
- [主工作机与对话同步](./botContinuity.md)。[按账号绑定设备](./botContinuity.md#切换账号与接力权限)，追踪增量合并、附件补传、双向删除和授权恢复。
- [接力会话一览与远端续聊](./botRelaySessionsDesign.md)（决策已确认，实施中）。会话栏同时列出本机与远端会话，点远端会话继承电脑的内核与模型，优化打开与观看延迟。
- [iOS 手机本机工具](./iosLocalToolsDesign.md)（第一、二批已实现，待真机验收）。不连电脑时在手机上搜索、读网页、提问、生成媒体、读写文件和 Office 文档。
- [iOS 当前位置与周边服务](./iosLocationDesign.md)（已实现，待真机验收）。手机在用户提问需要时提供当前位置、附近地点和天气，电脑会话与本机会话都可用。
- [iOS Harness 接力直达与新建会话](./harnessRelayDirectDesign.md)（决策已确认，实施中）。进入 Harness 直接列出电脑工程，工程内合并全部内核的会话，新建窗口选内核、模型与强度，透传桌面会话功能。
- [Coda Bot 原生 iOS 与 Harness 可信接力](./iosNativeDesign.md)（已合入，跨机联验待完成）。手机 Bot、四模块接力、电脑端设备授权与会话控制。
- [Coda Bot Android 重构（卡牌舞台）](./mobileCodaDesign.md)：Android 卡牌舞台 MVP。
- [Windows 退出后残留进程（#76）](./windowsQuitLingeringDesign.md)：退出排空限时、MCP 桥接进程随宿主退出与 Job 托管。

## 主目录、应用、Crate 与包说明

每个顶层主目录、应用、Rust crate 和 TS 包目录下都有 `readme.md`，说明职责、入口、边界与常用命令：

- **主目录总览**：[`apps/readme.md`](../apps/readme.md) · [`crates/readme.md`](../crates/readme.md) · [`packages/readme.md`](../packages/readme.md) · [`compat/readme.md`](../compat/readme.md) · [`brand/readme.md`](../brand/readme.md)

### 应用（`apps/`）

| 应用 | 职责 |
| --- | --- |
| [apps/desktop/shell](../apps/desktop/shell/readme.md) | Tauri 2 桌面外壳，单 Rust 宿主：窗口、本机回环网关与原生业务资源的组合根 |
| [apps/desktop/web](../apps/desktop/web/readme.md) | Vue 3 前端，桌面、Android、设备互联与线上 Web 共用 |
| [apps/ios](../apps/ios/readme.md) | 原生 iOS 和 iPadOS 26 客户端，Swift / UIKit 与进程内 Rust 宿主 |
| [apps/desktop/mobile](../apps/desktop/mobile/readme.md) | Android ARM64 客户端（Kotlin 前台服务 + 进程内单 Rust 宿主） |
| [apps/desktop/updateServer](../apps/desktop/updateServer/readme.md) | 独立本地更新静态服务 |
| [apps/lite/server](../apps/lite/server/readme.md) | 线上 Web 工作台后端，OIDC 机密客户端（BFF） |
| [apps/relay](../apps/relay/readme.md) · [apps/site](../apps/site/readme.md) · [apps/workspace](../apps/workspace/readme.md) · [apps/telemetry](../apps/telemetry/readme.md) · [apps/feedback](../apps/feedback/readme.md) · [apps/news](../apps/news/readme.md) | Cloudflare Workers：跨端接力中继、官网与下载、用户自建协作空间模板（D1 / R2）、匿名统计、问题反馈、Coda News 科技/AI 资讯聚合 |

### 客户端 Rust 核心（`crates/`）

| Crate | 职责 |
| --- | --- |
| [codaBundler](../crates/codaBundler/readme.md) | 编译期纯 Rust `oxc` TS 转译与 `@coda/bot` 白名单 ESM 打包（消除 `build.rs` 对 Bun 的调用） |
| [codaContracts](../crates/codaContracts/readme.md) | C1–C4 跨语言契约生成类型 |
| [codaCore](../crates/codaCore/readme.md) | 数据目录、工程租约 `Leases`、写队列 `WriteQueue`、系统钥匙串 `Vault`、桌面账号/接力/离线供应商/LAN TLS、网关、进程组与更新验签 |
| [codaHost](../crates/codaHost/readme.md) | C1 插件宿主能力门禁与受控资源分发 |
| [codaKernel](../crates/codaKernel/readme.md) | `codacli` 进程内嵌入适配、C3 v2 会话树与 `codaKernel/1.1` 媒体引用块 |
| [codaPluginHost](../crates/codaPluginHost/readme.md) | QuickJS（`rquickjs`）自定义 v2 插件沙箱与 `@coda/bot` 策略 `PolicyWorker` |
| [codaWork](../crates/codaWork/readme.md) | Coda for Work 专属后端（工作台规格、离线协作空间 SQLite FTS5、CF 一键部署器与协作空间工具） |
| [codaHarness](../crates/codaHarness/readme.md) | Coda Harness 专属后端（模块规格、编程工作区目录校验与路由判定、远程 VPS 中枢 `remote/`、外部 ACP 内核 `acp/`；远端助手 `agent/` 为独立 crate `coda-harness-agent`） |
| [codaScience](../crates/codaScience/readme.md) | Coda for Science 原生科研后端（论文独立工作区、四大信源、Zotero、多模态 OCR、圆桌与绘图留痕） |
| [codaNews](../crates/codaNews/readme.md) | Coda News 原生本地资讯与伴读引擎（SQLite `<data>/news/news.db`、RSS/Atom/OPML、防 SSRF 抓正文与云端离线镜像） |
| [codaMobile](../crates/codaMobile/readme.md) | Android 移动端协议校验与服务桥，原生 iOS 直接接入 Runtime |
| [codaRemoteDesktop](../crates/codaRemoteDesktop/readme.md) | 宿主机桌面远程控制独立媒体工作进程（Windows、macOS、Linux X11 / Wayland 采集、H.264 与可选 HEVC / AV1 编码、STUN 反射、键鼠注入、`str0m` WebRTC，仅桌面 `product-bot` 可选链接） |
| [codaDeviceScreen](../crates/codaDeviceScreen/readme.md) | 设备屏幕工作进程，为 UU 远程的控制设备建虚拟屏、铺满窗口并翻译触摸手势 |
| [codaRuntime](../crates/codaRuntime/readme.md) | 桌面、Android 与 iOS 全部原生业务：回合、审查、上下文与双库分层记忆、原生内置工具组与执行器、插件编译安装、内外部 MCP、媒体任务、宿主机远控控制面与前端登记路由 |

### 共享包（`packages/`）

| 分类 | 包 |
| --- | --- |
| 契约与服务端基础 | [contracts](../packages/contracts/readme.md)、[file](../packages/file/readme.md)、[serverKit](../packages/serverKit/readme.md)、[identity](../packages/identity/readme.md) |
| Bot、宿主与 Agent | [bot](../packages/bot/readme.md)、[host](../packages/host/readme.md)、[agentKernel](../packages/agentKernel/readme.md)、[toolScaffold](../packages/toolScaffold/readme.md)、[teamScaffold](../packages/teamScaffold/readme.md) 与 [teams](../packages/teams/readme.md)、[skills](../packages/skills/readme.md) |
| 媒体与音乐 | [media](../packages/media/readme.md)、[providers](../packages/providers/readme.md)、[ffmpeg](../packages/ffmpeg/readme.md)、[music](../packages/music/readme.md)、[musicServer](../packages/musicServer/readme.md)、[asr](../packages/asr/readme.md) |
| 工作台、Harness、Science、News、扩展与多语言 | [workbench](../packages/workbench/readme.md)、[harness](../packages/harness/readme.md)、[science](../packages/science/readme.md)、[news](../packages/news/readme.md)、[nodeScaffold](../packages/nodeScaffold/readme.md) 与 [nodes](../packages/nodes/readme.md)、[nodeShared](../packages/nodeShared/readme.md)、[extScaffold](../packages/extScaffold/readme.md) 与 [ext](../packages/ext/readme.md)、[tokens](../packages/tokens/readme.md)、[i18n](../packages/i18n/readme.md)、[modelIcons](../packages/modelIcons/readme.md) |

移动或删除文档时必须同步更新全仓 Markdown 相对链接。

