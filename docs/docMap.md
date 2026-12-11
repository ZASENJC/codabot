# 文档地图

新对话不依赖聊天记录。拿到任务后，**动手前必须先按本文的顺序阅读对应文档**，读到够用就停；文档与源码不一致时以源码为准，**并在完成本次变更后实时同步修改相应文档、清理过期描述，确保同一规则只有唯一权威来源**。

## 第 1 步：所有任务先读

按顺序读这三份，再动手（维护者另按 `AGENTS.md` 开头的说明读私有运维规则）：

1. [`AGENTS.md`](../AGENTS.md)：全仓最高优先级的唯一硬性总纲（文档先行与实时更新、命名、模块边界、权限、桌面落地、输出要求）。它与其他文档冲突时一律以它为准。
2. 本文：确定接下来读哪些主文件夹 `readme.md` 与领域唯一规范文档。
3. `git log -10` 的提交说明：最近做了什么、验证到哪一步、还有哪些已知限制。

然后用 `git status`、`git log --oneline -10` 确认工作树状态和分支，别在别人未完成的改动上直接继续。

## 第 2 步：按任务类型补读

| 任务 | 依次阅读 | 读完应当知道 |
| --- | --- | --- |
| Coda Harness 会话指令 | [会话指令设计](./harnessSlashCommandsDesign.md) → [Harness 模块说明](../packages/harness/readme.md) | 桌面入口已实现。查看工程技能与七个面板动作、ACP 动态命令、同名分派和草稿恢复的验收场景。 |
| 修改或新增客户端 Rust 模块、原生路由、锁或钥匙串能力 | [`crates/readme.md`](../crates/readme.md) → [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 2–3 章 → 目标 crate 的 `readme.md`（如 [`codaRuntime`](../crates/codaRuntime/readme.md)、[`codaCore`](../crates/codaCore/readme.md)、[`codaHost`](../crates/codaHost/readme.md)、[`codaScience`](../crates/codaScience/readme.md)、[`codaNews`](../crates/codaNews/readme.md)、[`codaRemoteDesktop`](../crates/codaRemoteDesktop/readme.md)） | 13 个顶层 crate（含远端助手 `coda-harness-agent` 共 14 个 crate，15 个 Cargo workspace 成员）依赖方向、凭据不出 Rust、单一 `Leases`/`WriteQueue`（`Read`/`Write`/`Owner`）、原生路由 `Route::lookup` 与 `guard`/`resolveWorkspace` 守卫、12 处 TS→Rust 编译期内嵌同步点 |
| 修改跨语言契约（C1 `@coda/host`、C2 插件清单、C3 内核会话、C4 路由清单） | [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 3 章 → [`packages/contracts/readme.md`](../packages/contracts/readme.md) → [`crates/codaContracts/readme.md`](../crates/codaContracts/readme.md) | 契约版本、C1 实时交集门禁、C3 Unicode 纯量与媒体引用块、`exportContracts.ts` + `cargo-typify` 重生成命令与“反序列化不等于授权”红线 |
| 新增或修改内置原生工具 / 自定义 v2 工具插件 | [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 3.2、4–6 章 → [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md) → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md)（自定义 v2 插件另读 [`packages/host/readme.md`](../packages/host/readme.md) 与 [`packages/toolScaffold/readme.md`](../packages/toolScaffold/readme.md)） | 内置工具一律在 `codaRuntime::builtinTools` 原生实现（禁建 `packages/tools/*` 新包）、专属 `.vue` 卡片/面板放 `apps/desktop/web/src/components/builtinTools/` 按需懒加载、自定义 `.tool.js` 走 QuickJS + C1、必登 `reviewToolCall()` / `builtinToolPlugins` / `botToolLabels.ts` |
| 新增或修改节点 | [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 4–6 章 → [`packages/nodeScaffold/readme.md`](../packages/nodeScaffold/readme.md) 的“新增节点” → 参考 `packages/nodes/videoNode` | 节点依赖分类、`environments`、宿主接口 v4 `useNode().ai.generate()`、节点函数经 `workbench`/`nodeTools` 供 Agent 调用 |
| 文件扩展 | [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 4–6 章 → [`packages/extScaffold/readme.md`](../packages/extScaffold/readme.md) → 参考 `packages/ext/txt` | `src/metadata.ts`、`ext-<小驼峰>` 与 `viteConfig.ts` 的写法 |
| 团队或技能 | [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 4–6 章 → [`packages/teamScaffold/readme.md`](../packages/teamScaffold/readme.md) 或 [`packages/skills/readme.md`](../packages/skills/readme.md) | `team.json`、`SKILL.md` frontmatter 的 `metadata.repository` 与 `metadata.license` |
| Bot、Coda 对话、权限审查、记忆系统 | [`docs/botMode.md`](./botMode.md) → [`docs/memoryAndContext.md`](./memoryAndContext.md)（分层记忆演进另读 [`docs/tieredMemoryDesign.md`](./tieredMemoryDesign.md)） → [`docs/corePluginBotArchitecture.md`](./corePluginBotArchitecture.md) | 工具注册与审查链路、上下文折叠、分层记忆与周期整理（M1–M4b 已合入 `dev`：双库四档记忆、睡眠整理、日常提取模型降级与旁路提取 `SidecarExtractor`）、会话与例行任务、客户端 Rust 宿主位置 |
| Coda Bot 群聊架构重构（无主持 / 实时共享房间，V1 阶段 0–3 已落地，待实机验收） | [`docs/botGroupChatDesign.md`](./botGroupChatDesign.md) → [`docs/botMode.md`](./botMode.md) → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) | 状态：V1 阶段 0–3 已合入 `dev`（PR #82），待多模型与实机验收。移除群主持，显式 `@` 直达、未 `@` 全员并行自决、单写者房间日志与级联护栏 |
| 分叉子代理（`subAgent` 的 `context:"fork"` 模式，F1 已默认开放） | [`docs/subagentForkDesign.md`](./subagentForkDesign.md) → [`docs/botMode.md`](./botMode.md) → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) | 状态：F1 已合入 `dev` 并默认开放，待实机验收；F2（缓存共享）、F3 待做。分叉快照规则、只由顶层 Work 回合发起、继承污点 |
| 持久化会话目标与自动续跑（`sessionGoal`，G1–G2 已默认开放） | [`docs/sessionGoalDesign.md`](./sessionGoalDesign.md) → [`docs/botMode.md`](./botMode.md) → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) | 状态：G1、G2 已合入 `dev` 并默认开放，G3（跨平台验收）待做。续跑只由主人显式触发、模型只有 `updateGoal`、运行中写入一律 409 |
| MCP 或对外工具暴露 | `AGENTS.md`“工具化与 MCP” → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) → [`docs/developerWhitepaper.md`](./developerWhitepaper.md) | 一份实现同时对接 Coda、Work 与对外 MCP（`McpHost`/`NativeMcpSource` 与外部 `McpClients`） |
| 受控浏览器（`browser` 内置工具）安全与能力加固（B1+B2 与 B4 已合入 `dev`） | [`docs/browserUseDesign.md`](./browserUseDesign.md) → [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md) §8.2、§9 → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) | 状态：B1、B2、B4 已合入 `dev`，B3（上传下载）推迟，macOS / Linux 管道与过滤代理待实机核实。网页污点、外传闸门、敏感输入交还主人、远程接管面板 |
| Android 客户端宿主与打包 | [`apps/desktop/mobile/readme.md`](../apps/desktop/mobile/readme.md) → [`crates/codaMobile/readme.md`](../crates/codaMobile/readme.md) → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) | Android 进程内单 Rust 宿主（`MobileHost`）、`AndroidKeyStore` 凭据密封、前台服务 JNI 桥接与 APK 构建 |
| Android App 重构（卡牌舞台 MVP，MA1 与本机真机修复已合入 `dev`） | [`docs/mobileCodaDesign.md`](./mobileCodaDesign.md) → [`apps/desktop/mobile/readme.md`](../apps/desktop/mobile/readme.md) → [`docs/designSystem.md`](./designSystem.md) §9.4、§13.2 | 状态：MA1 与 MA2 真机修复已合入 `dev`，自动接力主力机待联机验收。只做 Coda 对话的卡牌舞台、长按语音、登录后接力否则本机宿主 |
| 前端界面 | [`apps/desktop/web/readme.md`](../apps/desktop/web/readme.md) → [`docs/designSystem.md`](./designSystem.md)；各模块另看 [`packages/workbench/readme.md`](../packages/workbench/readme.md)、[`packages/harness/readme.md`](../packages/harness/readme.md)、[`packages/science/readme.md`](../packages/science/readme.md)、[`packages/news/readme.md`](../packages/news/readme.md) | 组件位置、v3.0「辉光」设计 token 与交互规范；各前端模块的宿主契约与加载方式 |
| 在线账号接入与 OIDC 客户端边界 | `AGENTS.md`“在线身份与模型网关接入边界” → [`packages/identity/readme.md`](../packages/identity/readme.md) → [`docs/cloudRuntime.md`](./cloudRuntime.md) | 客户端 OIDC PKCE 接入、三租户隔离、在线 `/v1` 网关调用边界 |
| 媒体生成与兼容层 | [`docs/mediaCompatibilityLayer.md`](./mediaCompatibilityLayer.md) → [`packages/providers/readme.md`](../packages/providers/readme.md) → [`packages/music/readme.md`](../packages/music/readme.md) | 固定通用端口、视频渠道适配器精确 ID 登记、音乐能力档案、未实测付费调用不写成已通过 |
| 自定义供应商、Magpie 桥接 | [`docs/mediaCompatibilityLayer.md`](./mediaCompatibilityLayer.md) 第 1、4 节 → `crates/codaCore/src/offlineProviders.rs` 与 `crates/codaCore/src/modelProxy/` → 设置面板 `apps/desktop/web/src/components/settings/panels/providers.vue` | 供应商 OS 钥匙串 / Android Keystore 保管与按 `customProviderId` 路由；`~/.coda/magpie.json` 的格式、校验与断开后的模型回退；改 UA、文件格式或回环地址校验要同步改配套 Magpie 插件 |
| 线上 Web、跨端接力 | [`docs/moduleBoundaries.md`](./moduleBoundaries.md) → [`docs/crossDeviceHandoff.md`](./crossDeviceHandoff.md) → [`docs/cloudRuntime.md`](./cloudRuntime.md) | 双端组装边界、工程清单、对象存储 |
| 构建、打包、桌面落地 | [`CONTRIBUTING.md`](../CONTRIBUTING.md) → [`docs/development.md`](./development.md)“开发与构建” → `AGENTS.md`“本地测试与桌面落地” | 命令作用范围、平台前置条件、环境变量、安装与回滚 |
| 产品系列、模块归属、一级入口、模块下载与删除、独立 App、自研内核 | [`docs/productFamily.md`](./productFamily.md) → [`packages/workbench/readme.md`](../packages/workbench/readme.md)“签名包、下载与删除” → [`docs/moduleBoundaries.md`](./moduleBoundaries.md)“独立 Harness 模块” | Coda Bot、Harness（含 CLI 形态）、Work、Science 的定位与代码归属、模块与独立 App 规则、Rust 优先、codacli 融合方式、旧标识冲突、M1–M7 与 S0 路线 |
| Coda for Science（模块与独立 App、Coda Bot 嵌入、文献信源、圆桌讨论、绘图留痕） | [`docs/productFamily.md`](./productFamily.md) 第 3、4.5 节 → [`docs/scienceDesign.md`](./scienceDesign.md) → [`crates/codaScience/readme.md`](../crates/codaScience/readme.md) → [`packages/science/readme.md`](../packages/science/readme.md) | 双安装形态边界、`"science"` 折叠工具组与三态门控、强制论文独立工作区、公开学术信源与网关多模态 OCR、异构多模型圆桌、绘图四元组版本留痕及 S1–S3 路线 |
| Coda News（科技/AI 编程间隙资讯模块、混合聚合与全局伴随侧边栏） | [`docs/productFamily.md`](./productFamily.md) 第 3、4.6、7.13 节 → [`docs/newsDesign.md`](./newsDesign.md) → [`crates/codaNews`](../crates/codaNews/readme.md) / [`apps/news`](../apps/news/readme.md) / [`packages/news`](../packages/news/readme.md) | 状态：N1 桌面内置模块已合入 `dev`，线上 Worker 部署与安装包验收待做；N2 待做。`/news` 全页与伴随抽屉、云端聚合 + 本地 SQLite/RSS 混合架构、不可信内容与 SSRF 防护 |
| Coda for Work 协作空间（Workspace：TODO、运维知识库与 MCP、在线文档、调研表、自定义 CF Worker） | [`docs/productFamily.md`](./productFamily.md) 第 4.3、7.9 节 → [`docs/workWorkspaceDesign.md`](./workWorkspaceDesign.md) → [`docs/workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md) → [`docs/workspaceMcpGuide.md`](./workspaceMcpGuide.md) → [`packages/workbench/readme.md`](../packages/workbench/readme.md) → [`crates/codaWork/readme.md`](../crates/codaWork/readme.md) | `/work` `/workbench` `/workspace` 路由边界、离线 SQLite 与自建 `apps/workspace`（D1 + 可选 R2）、版本锁、审稿箱、双通道 MCP 与一键部署 |
| Coda for Work 协作空间工具包（35 个原生 Rust 工具，开放给 codacli / ACP 内核 / 本机与远端 MCP，WT0–WT4） | [`docs/workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md) → [`docs/workWorkspaceDesign.md`](./workWorkspaceDesign.md) 第 7 节 → [`docs/workspaceMcpGuide.md`](./workspaceMcpGuide.md) → [`crates/codaWork/readme.md`](../crates/codaWork/readme.md) | 状态：WT1–WT4 已合入 `dev`，待实机验收。业务路由逐条归入工具或「只给真人」、执行器强制主人授权卡、`coda_wst_` 作用域授权与 `validate:inventory` 防漂移 |
| Coda 通用原生文档引擎（`codaDocs`：Word / Excel / PDF / PPT 预览编辑与生成、五端通用纯 Rust 底座、合并到 Work 并赋能全仓，D0–D4） | 总纲 [`docs/codaDocsDesign.md`](./codaDocsDesign.md) → 按阶段读 [`docs/codaDocsCoreDesign.md`](./codaDocsCoreDesign.md)（D0 底座）/ [`docs/codaDocsWordDesign.md`](./codaDocsWordDesign.md)（D1 Word）/ [`docs/codaDocsExcelDesign.md`](./codaDocsExcelDesign.md)（D2 Excel）/ [`docs/codaDocsPdfDesign.md`](./codaDocsPdfDesign.md)（D3 PDF）/ [`docs/codaDocsPptDesign.md`](./codaDocsPptDesign.md)（D4 PPT 与画布 `fileNode`） | 状态：立项设计定稿，D0–D4 规划中尚未开始实施。基础能力层独立 `crates/codaDocs`（纯 Rust 全自研 + 只借鉴 MIT/BSD/Apache-2.0）、共享前端包 `@coda/doc-editors`、桌面+移动五端一次开发全平台通用、独立 Work 可单独使用 |
| Coda Harness 远程 VPS 侧边栏、真实 TUI 操控与本地工作树镜像（H0–H3） | [`docs/productFamily.md`](./productFamily.md) 第 4.4、7.11 节 → [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md) → [`crates/codaHarness/readme.md`](../crates/codaHarness/readme.md) → [`packages/harness/readme.md`](../packages/harness/readme.md) | 状态：H1a-1 至 H3 已合入 `dev` 并默认开放，部分实机项待复验，M6 独立 App 发布验收待同意。`russh` 连接与单条事件流、受管 tmux、人机同控、工作树镜像（两端只检测、全部手动同步）、信任门与外传闸门 |
| Coda Harness 外部 ACP 内核接入（首期 Antigravity / `agy`，A0–A3） | [`docs/productFamily.md`](./productFamily.md) 第 4.4、7.12 节 → [`docs/harnessAcpDesign.md`](./harnessAcpDesign.md) → [`crates/codaHarness/readme.md`](../crates/codaHarness/readme.md) → [`packages/harness/readme.md`](../packages/harness/readme.md) | 状态：A1–A3 已合入 `dev` 并默认开放，macOS / Linux 界面点测待复验。官方合规红线、单会话单内核、只经 `mcpServers` 注入工具包、`/api/harness/acp/*` 严格本机 |
| Coda Harness 远程工具包开放（侧栏 VPS 功能补齐为工具并开放给 codacli / ACP 内核 / 对外 MCP，T0–T4） | [`docs/harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md) → [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md) 第 8、9 节 → [`docs/harnessAcpDesign.md`](./harnessAcpDesign.md) → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) | 状态：T1–T4 已合入 `dev`，首轮实机验收发现的 7 项缺陷已修复、待复验（§11）。`vps*` 工具与只给真人的操作、外部授权收件箱、接管跟随会话、作用域令牌 |
| Coda Harness 远程联调（远端 Agent 读写本机同步工作区、请求本机命令、与主会话双向联动） | [`docs/harnessRemoteLinkDesign.md`](./harnessRemoteLinkDesign.md) → [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md) 第 6.10、8.5、9 节 → [`docs/harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md) 第 4、7 节 | 状态：L1–L4 已合入 `dev` 并默认开放，待实机验收。按同步绑定开启、复用远端助手通道、本机命令三种授权模式、来信回合带污点 |
| Coda Harness 远程终端会话视图（中栏 Claude Code 内核，以对话形式查看并操作远程终端里的原生 TUI 会话） | [`docs/harnessTermViewDesign.md`](./harnessTermViewDesign.md) → [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md) 第 5 节 → [`docs/harnessAcpDesign.md`](./harnessAcpDesign.md) | 状态：TV0–TV5、TV-D14～TV-D20 与 TV-D21（CLI 内 `/clear`、`/new`、`/resume` 换会话时左栏新起一条、原会话留作历史）已合入 `dev`，待实机验收；TV6（Codex）未开始。不用 `claude -p`、只经原生 TUI，结构层读 CLI 会话记录 + 实时层读屏幕模型 |
| Coda Harness 本机 DeepSeek Harness 内核（经 ACP 接入本机 `dsh`，用 Coda 账号模型、自定义模型或 `dsh` 自带模型对话，已实现待验收） | [`docs/harnessDshDesign.md`](./harnessDshDesign.md) → [`docs/harnessAcpDesign.md`](./harnessAcpDesign.md) → [`crates/codaHarness/readme.md`](../crates/codaHarness/readme.md) | 状态：DS1–DS3 与逐字实时预览、默认思考强度已合入 `dev`，DS4（macOS / Windows 实测与三端验收）待做。只用 `dsh --profile acp` 与 `--patch`、模型路由插件只做传输、与 `agy` 共用 ACP 核心 |
| Coda Bot 宿主机桌面远程控制（RD1a / RD1b 已合入 `dev`，RD1c-1 虚拟指针已合入 `dev`，RD1c 键鼠与 RD2a 待实施） | [`docs/remoteDesktopDesign.md`](./remoteDesktopDesign.md) → [`docs/crossDeviceHandoff.md`](./crossDeviceHandoff.md) | 状态：RD1a、RD1b、RD1c-1（虚拟指针，PR #85）已合入 `dev`，RD1c 键鼠与 RD2a 待做。官方中继只做信令、WebRTC 直连或自建 TURN、双向固定证书指纹、只进 `product-bot` 构建档 |
| 客户端诊断日志（后端 `tracing` 落盘、worker 与更新助手日志、5xx 请求编号、反馈附带后端问题、设置导出与详细日志） | [`docs/diagnosticLogDesign.md`](./diagnosticLogDesign.md) → [`crates/codaCore/readme.md`](../crates/codaCore/readme.md) → [`docs/botMode.md`](./botMode.md)「问题反馈」 | 状态：LG1–LG4 已合入 `dev`，待实机验收。日志只存本机且写盘前脱敏；新代码用 `tracing`，不用打印宏（根目录 `clippy.toml`） |
| IM 连接改造（首期 QQ）：收发分离（任意 Coda 可调用 QQ、收消息交给指定 Coda）、权限连接器插件（群聊认出主人、工具授权与例行任务 / 记忆卡任务卡授权、被拒待批与自动继续）、QQ 会话记忆（每个群聊与私聊独立记忆、全套记忆功能可开关），IC1–IC5 | [`docs/imConnectorDesign.md`](./imConnectorDesign.md) → [`docs/botMode.md`](./botMode.md)「权限」 → [`docs/tieredMemoryDesign.md`](./tieredMemoryDesign.md) → [`packages/bot/readme.md`](../packages/bot/readme.md) | 状态：IC1–IC5 已合入 `dev`，待真实 QQ 与实机验收。长期授权只替代「需要授权」一档、授权数据只经宿主路由写入、QQ 会话记忆白名单且与主记忆隔离 |
| Windows 退出后残留进程（#76，排查与修复，WQ1–WQ3 已合入，待实机复验） | [`docs/windowsQuitLingeringDesign.md`](./windowsQuitLingeringDesign.md) → [`apps/desktop/shell/readme.md`](../apps/desktop/shell/readme.md) → [`docs/diagnosticLogDesign.md`](./diagnosticLogDesign.md) | 状态：WQ1–WQ3 已合入 `dev`（PR #84），待 Windows 实机复验。关窗隐藏到托盘、普通退出限时排空 + 保底退出、MCP 桥接进程随宿主退出、Job 托管与工作目录隔离 |
| 多平台打包验证 | [`docs/development.md`](./development.md)“开发与构建” → `AGENTS.md`“跨平台与桌面发布”“Bot 本体” | 桌面与 Android 单 Rust 宿主现状、多平台构建与真机验收边界 |
| 内置工具全量原生 Rust 化与客户端构建链去 Bun（R1–R5） | [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md) → [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 2–6 章 → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) | 内置工具原生实现于 `codaRuntime::builtinTools`、专属 `.vue` 按需懒加载、`codaBundler` 消除 `build.rs` 调 Bun；`cargo xtask` 全链路去 Bun 为规划 |
| 发布版本 | [`docs/development.md`](./development.md)“发布与更新链路” → `AGENTS.md`“输出要求” | 版本说明格式、分支保护与推送前检查 |
| 多语言 | [`packages/i18n/readme.md`](../packages/i18n/readme.md) | 只有用户明确要求时才做 |

## 第 3 步：文档里查不到时

按这个顺序补信息，**补到的结论在本次改动中实时写回对应文档**：

1. **所属主文件夹与子包的 `readme.md`**：[`apps/readme.md`](../apps/readme.md)、[`crates/readme.md`](../crates/readme.md)、[`packages/readme.md`](../packages/readme.md) 及各子目录 `readme.md`；总目录见 [`docs/readme.md`](./readme.md)。
2. **契约与脚手架源码**：`packages/contracts/src/{pluginManifest,hostApi,kernelEvent,sessionFile}.ts`、`crates/codaHost/src/`、`packages/toolScaffold/`、各脚手架 `index.ts`。
3. **一个现有的同类实现**：照着最接近的插件或 Rust 模块写，不要另起格式。
4. **宿主登记点**：用 `rg -n "<现有同类插件名>" apps crates packages --glob '!**/node_modules/**'` 找出它在宿主里被登记的所有位置，新插件按同样的位置登记。
5. **历史**：`git log --oneline -- <路径>` 与相关提交说明。
6. 仍无法确定、且会影响行为或数据时，停下来问用户，不要猜。

## 第 4 步：交付前

- 按 [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 6.3 节或 `AGENTS.md` 的要求完成验证；没执行的步骤如实说明。
- **实时同步文档与清理过期内容**：行为、路由、契约或目录变化时，必须同步更新对应主文件夹与模块 `readme.md`、唯一规范文档，并在提交说明中写明行为变化、验证与限制；被取代的旧文档直接删除，不留两份冲突规则。
- 临时脚本、临时插件包和临时数据目录用完删除，不提交；只停止自己启动的进程（按 PID 核对）。

## 文档权威与唯一性

| 级别 | 唯一权威文档 | 用法 |
| --- | --- | --- |
| **现行唯一规则** | 全仓总纲：`AGENTS.md`<br>客户端 Rust、契约与插件：`docs/developerWhitepaper.md`<br>产品系列归属：`docs/productFamily.md` 第 1–6 节<br>前端视觉：`docs/designSystem.md` | 严格按规则执行；各目录 `readme.md` 只写局部入口并链接至唯一规范，不另立重复规则 |
| **现状与操作说明** | `docs/projectMap.md`、`docs/development.md`、`docs/botMode.md`、`docs/memoryAndContext.md`、`docs/corePluginBotArchitecture.md`、`docs/cloudRuntime.md`、`docs/crossDeviceHandoff.md`、`docs/moduleBoundaries.md`、`docs/mediaCompatibilityLayer.md`、各主目录与子包 `readme.md` | 描述当前源码与操作流程，与源码不符时以源码为准并实时更正 |
| **规划与交接** | `docs/nativeToolsAndRustBuildDesign.md`、`docs/scienceDesign.md`、`docs/workWorkspaceDesign.md`、`docs/codaDocsDesign.md`、`docs/codaDocsCoreDesign.md`、`docs/codaDocsWordDesign.md`、`docs/codaDocsExcelDesign.md`、`docs/codaDocsPdfDesign.md`、`docs/codaDocsPptDesign.md`、`docs/harnessRemoteDesign.md`、`docs/harnessSlashCommandsDesign.md`、`docs/harnessAcpDesign.md`、`docs/harnessRemoteToolkitDesign.md`、`docs/workWorkspaceToolkitDesign.md`、`docs/harnessRemoteLinkDesign.md`、`docs/harnessTermViewDesign.md`、`docs/harnessDshDesign.md`、`docs/remoteDesktopDesign.md`、`docs/newsDesign.md`、`docs/tieredMemoryDesign.md`、`docs/subagentForkDesign.md`、`docs/sessionGoalDesign.md`、`docs/browserUseDesign.md`、`docs/mobileCodaDesign.md`、`docs/diagnosticLogDesign.md`、`docs/botGroupChatDesign.md`、`docs/imConnectorDesign.md`、`docs/windowsQuitLingeringDesign.md`、`docs/productFamily.md` 第 7–9 节 | 待做阶段与交接依据，各自状态见上表；与 `AGENTS.md`、白皮书或源码冲突时以现行规则和源码为准 |

