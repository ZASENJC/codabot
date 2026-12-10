# Coda Bot 文档目录

[返回项目首页](../README.md)

## 项目介绍与开发总纲

[简体中文 README](../README.md) 是唯一持续维护的项目介绍（分「面向用户」「面向插件与扩展开发者」与「面向参与共建的开发者」三篇，配图存放于 `docs/assets/readme/`，提供浅色与深色双模式自适应版本）；[AGENTS.md](../AGENTS.md) 是全仓最高优先级的唯一硬性总纲。任何功能更新、重构或变更前必须先按 [文档地图](./docMap.md) 阅读对应文档，变更完成后必须实时同步更新文档并清理过期内容，保持每类规则唯一权威来源。

## 核心规范白皮书（唯一规则源）

- [开发规范总纲](../AGENTS.md)：文档先行与唯一性、小驼峰命名、模块边界、权限审查、桌面落地与代码审查轮次。
- [开发者规则与架构白皮书](./developerWhitepaper.md)：客户端 Rust 宿主模块（`apps/desktop/shell` + `crates/*`）、C1–C4 跨语言契约、全类型插件体系（原生内置工具 + 自定义 v2 `toolsV2` QuickJS + 节点/扩展/团队/技能）与宿主登记唯一规范。
- [产品系列与模块架构](./productFamily.md)：Coda Bot、Coda Harness（含 CLI）、Coda for Work、Coda for Science 与 Coda News 的定位、代码归属规则（第 1–6 节现行）与后续路线（第 7–9 节规划）。
- [Coda 设计规范 v3.0「辉光」](./designSystem.md)：全产品家族（Coda Bot / Work / Harness / Science）、独立桌面 App、Android 与官网共用的唯一前端视觉与交互规范。

## 使用、运维与架构现状

- [Coda Harness 会话指令](./harnessSlashCommandsDesign.md)：独立 CLI 与桌面分工，技能和面板动作搜索，ACP 命令来源与键盘交互。

- [文档地图](./docMap.md)：按任务类型决定先读哪些文档、查不到时按什么顺序补信息。
- [项目地图](./projectMap.md)：按源码整理的仓库全景快照（目录职责、crate 依赖、492 条前端登记原生路由、插件生态、云端关系与构建期跨语言内嵌点）。
- [使用教程](https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf)：日常操作与创作流程。
- [开发与扩展指南](./development.md)：源码运行、插件扩展、桌面打包和更新发布。
- [贡献指南](../CONTRIBUTING.md)：开发环境准备、代码定位与验证命令。
- [Coda 本体与模块入口](./botMode.md)：Coda Bot 本体的模块划分、共享运行时、与 Work 模块的切换桥接及权限边界。
- [内核、插件与 Bot 架构关系图](./corePluginBotArchitecture.md)：内核、插件接入、Bot 工具调用审查时序与数据边界（桌面 Rust 与 Android 双端对照）。
- [上下文压缩与记忆系统](./memoryAndContext.md)：三层上下文压缩、长期记忆分层与向量混合检索现状；高低熵分层、周期整理、遗忘机制与旁路提取 `SidecarExtractor` 三脑分工（M1–M4b 已合入 `dev`）见 [Coda Bot 分层记忆、周期整理与遗忘系统立项设计](./tieredMemoryDesign.md)。
- [跨端工程交接与最终模型边界](./crossDeviceHandoff.md)：严格工程清单、本地目录权威、Web 端 Coda Cloud 生成产物 24h 保存与跨端接力规则。
- [双端模块边界](./moduleBoundaries.md)：共享业务核心与轻量在线版、客户端的组装边界及独立 Harness 模块现状。
- [多用户后端](./cloudRuntime.md)：线上 Web 工作台的对象存储、任务幂等与会话边界。
- [视频与音频兼容层规范](./mediaCompatibilityLayer.md)：固定通用端口与 `@coda/providers/compat` 多厂商兼容转换。
- [内置工具全量原生 Rust 化与客户端构建链去 Bun 立项设计](./nativeToolsAndRustBuildDesign.md)：15 个内置工具迁入原生 Rust、9 个 `.vue` 组件按需懒加载与 `build.rs` 去 Bun（R1–R3 已落地），以及 `crates/codaTask`（`cargo xtask`）客户端构建发布全链路去 Bun（R4–R5）规划。
- [Coda for Science 立项与架构设计](./scienceDesign.md)：双安装形态边界、嵌入 Coda Bot 三态门控与工具组、强制论文独立工作区、公开学术信源与网关多模态 OCR、异构多模型圆桌及 S1–S3 路线。
- [Coda for Work 协作空间（Workspace）立项与架构设计](./workWorkspaceDesign.md) 与 [Workspace MCP 接入指南](./workspaceMcpGuide.md)：`/work` `/workbench` `/workspace` 路由正名、离线本地与自定义 `apps/workspace`（D1 + 可选 R2）、版本锁异步、TODO 便签、运维知识库强制审稿箱、双通道 MCP（`coda_ws_agent_` 令牌与 `coda://workspace/ops-kb-skill`）、匿名调研表及 Coda Bot 安全部署引导。
- [Coda for Work 协作空间工具包设计（WT0–WT4）](./workWorkspaceToolkitDesign.md)：WT1–WT4 已合入 `dev` 并通过本机静态验证、实机验收待做；53 条协作空间业务路由逐条归入 35 个原生 Rust 工具或「只给真人」，一份执行器经调用方抽象 `WorkspaceCaller` 服务内嵌 codacli、外部 ACP 内核（`mcpServers` 组合注入）与对外 MCP（作用域授权 `coda_wst_`、远端 Worker 对齐子集），删除 / 覆盖恢复 / 公开分享 / 开放调研 / CSV 导入 / 本机文件上传由执行器强制主人授权卡（外部来源只在 Coda 桌面弹），并以 `validate:inventory` 做防漂移核对。
- [Coda Harness 远程 VPS 侧边栏、真实 TUI 操控与本地双向镜像立项设计](./harnessRemoteDesign.md)：H0.3 修订定稿（H1a-1、H1a-2、H1b、H2a、H2b 与 H3 已合入 `dev`、远程侧边栏入口已默认开放，部分实机项待复验，M6 独立 App 发布验收待用户同意），涵盖 `russh` + `ring` SSH 与单条多路复用事件流、`PtyHub` 唯一终端应答者、独立 `tmux` 确认式持久化、参照 Magpie 的原生 TUI 操控（不做无头委派）、人机同控（接管与立即收回）、文件拖进拖出与三级自动清理、零驱动工作树镜像（不做 OS 级挂盘；两端改动只检测、全部手动同步）与本地构建闭环、传输调优与前台优先、信任门、外传闸门与单向隔离红线及 H1a–H3 路线。
- [Coda Harness 外部 ACP 内核接入（首期 Antigravity / `agy`）立项设计](./harnessAcpDesign.md)：A1–A3 已合入 `dev`（macOS 后端真机 E2E 与前后端构建通过，已移除预览开关并在正式构建默认开放、按本机 `agy` 探测结果展示，双平台界面实机项待复验；2026-12-07 补齐 `agy` 权限菜单：模式记忆、终端沙盒与主人亲手开启的「完全访问」`A-D12`），涵盖 6 条官方合规防封禁红线（`C-1`～`C-6`）、会话面板顶栏双内核切换（`codacli` / `agy`）与左栏会话合流、纯 Rust ACP v1 客户端托管与单条多路复用事件流、`/api/harness/acp/*` 17 条严格本机路由、`agy` 原生工具与远程工具包注入（`A-D11`）边界及 A1–A3 路线。
- [Coda Harness 远程工具包开放设计（T0–T4）](./harnessRemoteToolkitDesign.md)：T1–T4 已合入 `dev`（2026-12-06），2026-12-07 首轮 macOS / Windows 实机验收未通过，发现的 7 项缺陷已在 `dev` 修复、待实机复验（详见 §11），把侧边栏 VPS 远程的全部功能补齐为 24 个 `vps*` 工具（一份实现、调用方抽象 `RemoteCaller`），并开放到内嵌 codacli、外部 ACP 内核（`mcpServers` 注入 stdio 桥）与对外 MCP（作用域授权令牌 `coda_hrt_`），涵盖只给真人的操作清单、外部授权收件箱（授权卡只在 Coda 桌面弹）、接管跟随会话、外部来源外传闸门与剩余风险及 T1–T4 路线。
- [Coda Harness 远程联调设计（L0–L4）](./harnessRemoteLinkDesign.md)：L1–L4 与 `L-D13` 已合入 `dev`，入口默认开放，macOS / Windows 实机验收待做（§15–§16）。主人按同步绑定开启联调后，远端 CLI Agent 经复用的远端助手通道（本机发起，远端只监听 Unix 套接字，不实现 `-R`）读写本机同步工作区（排除 `.git/`、硬排除与密钥类文件）、请求执行本机命令（支持「逐条确认 / 智能允许 / 完全访问」三模式，硬性禁止直接拒绝）、经 `ask` / `tell` 与本机 Harness 主会话双向联动（来信回合从第一步起带污点，回复经外传闸门回传），命令行 `coda-local` 与 stdio MCP 两种入口；§15–§16 记录实施出入、验证结果与待验收项。
- [Coda Harness 远程终端会话视图立项设计（TV0–TV5 已合入，TV6 未开始）](./harnessTermViewDesign.md)：TV0–TV5 已合入 `dev`，待实机验收（Q1–Q5 已拍板）；TV6（Codex）未开始。中栏顶栏内核切换加入 Claude Code（除 Coda 外各内核改为图标标志），选它新建的会话跑在远程终端的原生 TUI 里，中栏以对话形式查看并操作：结构层读 CLI 自己的会话记录、按内容块即时推送，实时层从后端屏幕模型取转圈、运行中工具输出与 CLI 已画出的未完成正文，两者合成并尽可能流式；中栏输入等同真人输入走发送流水线；另含终端观感改进。不用 `claude -p`、只用 TUI；MVP（TV0–TV4）只做 Claude Code 与新建的远程会话，本机 CC 内核（本机 TUI + Coda 代理模型）在 MVP 之后。
- [Coda Harness 本机 DeepSeek Harness 内核接入立项设计（DS0–DS4，DS1–DS3 已合入 dev，待三端验收）](./harnessDshDesign.md)：会话面板新增 `acp:dsh` 内核，经官方 `dsh --profile acp`（标准 ACP v1）驱动用户本机安装的 DeepSeek Harness，前端沿用 `agy` 与 Claude Code 内核的设计；Coda 账号模型与自定义模型由 `dsh` 插件「Coda 模型路由」（仅在 Coda 启动的进程里经 `--patch` 加载）交给模型桥，协议在 Rust 处理、凭据不出 Rust，模型列表随账号与供应商变化即时刷新、不重启 `dsh`；`dsh` 自带模型由它自己直连；完全访问用 `dsh` 自己的权限预设，只放行实测过的 `dsh` 版本；不恢复旧 DSH 兼容层、不碰 `dsh` 凭据。
- [Coda Bot 宿主机桌面远程控制立项设计](./remoteDesktopDesign.md)：RD0.2–RD0.3 设计与 RD1a（常驻）、RD1b（Windows 局域网仅查看）随 `v0.2.1` 合入 `dev`，RD1c-1 虚拟指针（光标分离，§10.2）已合入 `dev`（PR #85）并通过 Windows DXGI 单屏实机联调验收，§10.1 已细化 RD1c 其余部分（Windows 键鼠控制与无人值守 PIN）落地方案，下一阶段推进 RD1c 与 RD2a（跨网查看端 TURN 中转）；基于现有账号接力自研宿主机桌面远控：官方中继只做信令，视频流分本地直连（局域网 + STUN 打洞）与自建服务器（标准 TURN）两种方案；WebRTC 与屏幕内容特化的视频流优化（变化驱动、静止补清晰、光标分离、按视口编码）；扫描码 / 文本键盘模式、跨系统修饰键映射、系统组合键捕获与快捷键面板，剪贴板、文件、多屏与音频等周边功能；双向 DTLS 证书指纹固定与无人值守 PIN 等授权安全、平台矩阵，以及 RD1a–RD1d 与 RD2–RD5 路线。
- [分叉子代理（Subagent Fork）立项设计](./subagentForkDesign.md)：F1 分叉核心已合入 `dev` 并默认开放（预览开关已按维护者要求移除，待双平台实机验收），F2–F3 待做，为 Work 入口的 `subAgent` 新增 `context:"fork"` 模式：经内核运行中历史取父会话当前分支快照（自 `firstKeptEntryId` 起、引用经映射表改写）、只由顶层 Work 回合发起、继承发起回合的污点与本机内容指纹、不为缓存放开子回合工具，不改 codacli 内核，F1–F3 分期。
- [Coda Bot / Harness 持久化会话目标（Session Goal）与自动续跑立项设计](./sessionGoalDesign.md)：G1（Coda Bot 单聊）与 G2（Work / Harness / Science 顶层会话）均已合入 `dev`（Windows 本机静态检查与实机验收已完成），入口默认开放（预览开关已按维护者要求移除），待维护者验证与跨平台复验，G3（跨平台验收与收口）待做；定义零 `codacli` 内核改动的宿主有限续跑架构（`G-D1`～`G-D13`）：建目标只经主人界面确认、续跑只由显式触发拉起、模型只能经 `updateGoal` 报告完成或阻断、C3 `codaSessionGoal`/`codaGoalRound` 分支持久化、每段轮数与请求预算、Work 显式停止与租约零孤儿写入协同、`GET`/`POST /api/agent/goal` 控制面及 G1–G3 分期路线。
- [受控浏览器（Browser Use）安全与能力加固立项设计](./browserUseDesign.md)：B1+B2 与 B4（`B-D12` 常驻远程状态与接管面板）已合入 `dev`、B3 推迟，涵盖网页内容纳入回合污点、外传闸门覆盖浏览器输入与网址、敏感输入交还主人、人工输入即刻抢占的人机控制权、CDP 改走管道与出网经本机过滤代理，以及跨模式常驻状态胶囊、`/api/browser/{sessions,close}` 与按需拉流多标签接管面板。
- [Coda News 立项与架构设计](./newsDesign.md)：N0 立项定稿（`N-D1`～`N-D12`）及 N1 桌面内置模块 MVP 随 `v0.2.1` 合入 `dev`，面向 vibe coding / AI 编程间隙的科技与 AI 情报伴侣模块，涵盖 `/news` 一级入口与全局右侧伴随抽屉双形态、`apps/news` 公开只读边缘聚合与 `crates/codaNews` 本地 SQLite/RSS 混合架构、X 仅走云端合规供源、早晚报刊物感与三口吻按需 AI 锐评、Harness Agent 脉搏条与只预填不发送联动及 N1–N3 路线。
- [Coda Bot Android 重构立项设计（卡牌舞台 MVP）](./mobileCodaDesign.md)：MA1 卡牌舞台 MVP 与 MA2 本机真机修复已合入 `dev`（Android 16 真机已完成冷启动、生命周期重开、全量舞台与设置交互、长按语音三态及流式保活实测，线上账号主力机自动接力待联机验收）。按当前单 Rust 宿主架构重做 Android：MVP 只做 Coda 对话，一屏卡牌舞台取代页面栈（底部卡牌带滑到中央即选中会话、常驻辉光输入浮岛），长按输入框进入跟随声波的辉光语音胶囊（松开发送、左取消、右转文字，Android 原生语音识别），登录后自动接力主力机、未接力用本机宿主，以及 Android 目标的桌面专用模块条件编译。
- [客户端诊断日志立项设计（LG1–LG4）](./diagnosticLogDesign.md)：LG1–LG4 已合入 `dev`，待实机验收。后端统一用 `tracing` 写入数据目录 `logs/`（按天切分、7 天 / 50 MB 封顶、写盘前脱敏、只存本机），worker 与更新助手日志并入，5xx 带请求编号，反馈附带后端问题，设置「隐私 → 诊断日志」可导出、清空与临时开详细日志。
- [Coda Bot 群聊架构设计（无主持 / 实时共享房间）](./botGroupChatDesign.md)：V1 阶段 0–3 代码与死代码退役已合入 `dev`（PR #82，含审查修复，待实机验收）。彻底移除群主持 / Router，改为显式 `@` 直达与未 `@` 全员并行自决、两段式 `2s/15s` 防抖合并、共享 Room Log 实时增量注入、成员独立配置与独立 FIFO 队列、强制 `replyTo` 引用、任务前必先应答与 C1 `replyInGroup` 中途回话、`interruptGroupMember` 强行打断重定向与过时标记、180s 短超时 `askUser`、4 层 / 48 条原子级联护栏、5 项全仓通用底层底座及 V2 C2 异步后台任务预留。
- [IM 连接改造立项设计（首期 QQ，IC1–IC5）](./imConnectorDesign.md)：IC1–IC5 已合入 `dev`，待实机验收。去掉 QQ 单会话独占绑定，任意 Coda 都能调用 QQ，收到的消息只交给 QQ 插件设置里指定的 Coda（缺省主 Coda）；新增独立的「权限连接器」插件统一管理所有 IM 平台上的授权（群聊认出主人、工具授权、例行任务与记忆卡的任务卡授权、被拒待批与批准后自动继续）；QQ 会话记忆白名单制，每个群聊与私聊有独立记忆，放在主 Coda 文件夹里，接上全套记忆功能并可逐项开关，群聊记忆所有人可见。
- [Windows 退出后残留进程排查与修复立项设计（#76，WQ0–WQ3）](./windowsQuitLingeringDesign.md)：WQ1–WQ3 已合入 `dev`（PR #84，含审查修复），合入前的审查修复待 Windows 实机复验。完成 WQ0 Windows 实机复现（确认 `--coda-mcp-stdio --runtime` 在外部客户端保持 `stdin` 时不随宿主退出，以及关窗隐藏托盘属于设计行为），并按 Q1–Q3 拍板落地普通退出 12 秒排空 + 3 秒保底退出、`--runtime` 自动结束与安装器识别 `--coda-mcp-stdio`（返回码 `3` + 父进程名）、以及 `audio`/`identity`/`harnessGit`/`openFile` Windows Job 托管与工作目录隔离；常规 Linux WSL 发行版 `\\wsl$\` 工程目录与排空 12 秒强阻塞超时分支待复验。
- [Windows 开始菜单快捷方式修复立项设计（WS1）](./windowsStartMenuShortcutDesign.md)：规划中（WS1），针对 Windows 安装后系统搜索不到应用的问题，在 `apps/desktop/shell/installer/installer.nsi` 安装段补齐开始菜单快捷方式 `$SMPROGRAMS\${appName}.lnk` 创建（与桌面快捷方式独立容错、与卸载段对称，覆盖 Coda Bot 与独立桌面 App）。

## 主目录、应用、Crate 与包说明

每个顶层主目录、应用、Rust crate 和 TS 包目录下都有 `readme.md`，说明职责、入口、边界与常用命令：

- **主目录总览**：[`apps/readme.md`](../apps/readme.md) · [`crates/readme.md`](../crates/readme.md) · [`packages/readme.md`](../packages/readme.md) · [`compat/readme.md`](../compat/readme.md) · [`brand/readme.md`](../brand/readme.md)

### 应用（`apps/`）

| 应用 | 职责 |
| --- | --- |
| [apps/desktop/shell](../apps/desktop/shell/readme.md) | Tauri 2 桌面外壳，单 Rust 宿主：窗口、本机回环网关与原生业务资源的组合根 |
| [apps/desktop/web](../apps/desktop/web/readme.md) | Vue 3 前端，桌面、Android、设备互联与线上 Web 共用 |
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
| [codaWork](../crates/codaWork/readme.md) | Coda for Work 专属后端（工作台规格、离线协作空间 SQLite FTS5、CF 一键部署器与 35 个协作空间工具） |
| [codaHarness](../crates/codaHarness/readme.md) | Coda Harness 专属后端（模块规格、编程工作区目录校验与路由判定、远程 VPS 中枢 `remote/`、外部 ACP 内核 `acp/`；远端助手 `agent/` 为独立 crate `coda-harness-agent`） |
| [codaScience](../crates/codaScience/readme.md) | Coda for Science 原生科研后端（论文独立工作区、四大信源、Zotero、多模态 OCR、圆桌与绘图留痕） |
| [codaNews](../crates/codaNews/readme.md) | Coda News 原生本地资讯与伴读引擎（SQLite `<data>/news/news.db`、RSS/Atom/OPML、防 SSRF 抓正文与云端离线镜像） |
| [codaMobile](../crates/codaMobile/readme.md) | 移动端协议校验、Android 服务桥与 iOS 登录/接力适配 |
| [codaRemoteDesktop](../crates/codaRemoteDesktop/readme.md) | 宿主机桌面远程控制独立媒体工作进程（Windows DXGI/GDI、MF H.264 编解码、`str0m` WebRTC，仅桌面 `product-bot` 可选链接） |
| [codaRuntime](../crates/codaRuntime/readme.md) | 桌面与 Android 全部原生业务：回合、审查、上下文与双库分层记忆、17 个原生内置工具组与执行器、插件编译安装、内外部 MCP、媒体任务、宿主机远控控制面与 492 条前端登记路由 |

### 共享包（`packages/`）

| 分类 | 包 |
| --- | --- |
| 契约与服务端基础 | [contracts](../packages/contracts/readme.md)、[file](../packages/file/readme.md)、[serverKit](../packages/serverKit/readme.md)、[identity](../packages/identity/readme.md) |
| Bot、宿主与 Agent | [bot](../packages/bot/readme.md)、[host](../packages/host/readme.md)、[agentKernel](../packages/agentKernel/readme.md)、[toolScaffold](../packages/toolScaffold/readme.md)、[teamScaffold](../packages/teamScaffold/readme.md) 与 [teams](../packages/teams/readme.md)、[skills](../packages/skills/readme.md) |
| 媒体与音乐 | [media](../packages/media/readme.md)、[providers](../packages/providers/readme.md)、[ffmpeg](../packages/ffmpeg/readme.md)、[music](../packages/music/readme.md)、[musicServer](../packages/musicServer/readme.md)、[asr](../packages/asr/readme.md) |
| 工作台、Harness、Science、News、扩展与多语言 | [workbench](../packages/workbench/readme.md)、[harness](../packages/harness/readme.md)、[science](../packages/science/readme.md)、[news](../packages/news/readme.md)、[nodeScaffold](../packages/nodeScaffold/readme.md) 与 [nodes](../packages/nodes/readme.md)、[nodeShared](../packages/nodeShared/readme.md)、[extScaffold](../packages/extScaffold/readme.md) 与 [ext](../packages/ext/readme.md)、[tokens](../packages/tokens/readme.md)、[i18n](../packages/i18n/readme.md)、[modelIcons](../packages/modelIcons/readme.md) |

移动或删除文档时必须同步更新全仓 Markdown 相对链接。

