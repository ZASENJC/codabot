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
| 修改或新增客户端 Rust 模块、原生路由、锁或钥匙串能力 | [`crates/readme.md`](../crates/readme.md) → [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 2–3 章 → 目标 crate 的 `readme.md`（如 [`codaRuntime`](../crates/codaRuntime/readme.md)、[`codaCore`](../crates/codaCore/readme.md)、[`codaHost`](../crates/codaHost/readme.md)、[`codaScience`](../crates/codaScience/readme.md)） | 11 个 crate 依赖方向、凭据不出 Rust、单一 `Leases`/`WriteQueue`（`Read`/`Write`/`Owner`）、原生路由 `Route::lookup` 与 `guard`/`resolveWorkspace` 守卫、12 处 TS→Rust 编译期内嵌同步点 |
| 修改跨语言契约（C1 `@coda/host`、C2 插件清单、C3 内核会话、C4 路由清单） | [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 3 章 → [`packages/contracts/readme.md`](../packages/contracts/readme.md) → [`crates/codaContracts/readme.md`](../crates/codaContracts/readme.md) | 契约版本、C1 实时交集门禁、C3 Unicode 纯量与媒体引用块、`exportContracts.ts` + `cargo-typify` 重生成命令与“反序列化不等于授权”红线 |
| 新增或修改内置原生工具 / 自定义 v2 工具插件 | [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 3.2、4–6 章 → [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md) → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md)（自定义 v2 插件另读 [`packages/host/readme.md`](../packages/host/readme.md) 与 [`packages/toolScaffold/readme.md`](../packages/toolScaffold/readme.md)） | 内置工具一律在 `codaRuntime::builtinTools` 原生实现（禁建 `packages/tools/*` 新包）、专属 `.vue` 卡片/面板放 `apps/desktop/web/src/components/builtinTools/` 按需懒加载、自定义 `.tool.js` 走 QuickJS + C1、必登 `reviewToolCall()` / `builtinToolPlugins` / `botToolLabels.ts` |
| 新增或修改节点 | [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 4–6 章 → [`packages/nodeScaffold/readme.md`](../packages/nodeScaffold/readme.md) 的“新增节点” → 参考 `packages/nodes/videoNode` | 节点依赖分类、`environments`、宿主接口 v4 `useNode().ai.generate()`、节点函数经 `workbench`/`nodeTools` 供 Agent 调用 |
| 文件扩展 | [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 4–6 章 → [`packages/extScaffold/readme.md`](../packages/extScaffold/readme.md) → 参考 `packages/ext/txt` | `src/metadata.ts`、`ext-<小驼峰>` 与 `viteConfig.ts` 的写法 |
| 团队或技能 | [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 4–6 章 → [`packages/teamScaffold/readme.md`](../packages/teamScaffold/readme.md) 或 [`packages/skills/readme.md`](../packages/skills/readme.md) | `team.json`、`SKILL.md` frontmatter 的 `metadata.repository` 与 `metadata.license` |
| Bot、Coda 对话、权限审查、记忆系统 | [`docs/botMode.md`](./botMode.md) → [`docs/memoryAndContext.md`](./memoryAndContext.md)（分层记忆演进另读 [`docs/tieredMemoryDesign.md`](./tieredMemoryDesign.md)） → [`docs/corePluginBotArchitecture.md`](./corePluginBotArchitecture.md) | 工具注册与审查链路、上下文折叠、分层记忆与周期整理（M1–M3 已落地；M4 旁路提取 `SidecarExtractor` 三脑分工与 `M4a–M4b` 规划中，已按两轮评审修订、待拍板项已拍板，M4a 先行）、会话与例行任务、客户端 Rust 宿主位置 |
| 分叉子代理（`subAgent` 的 `context:"fork"` 模式，F1 预览开关内） | [`docs/subagentForkDesign.md`](./subagentForkDesign.md) → [`docs/botMode.md`](./botMode.md) → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) | 状态（2026-12-07）：F1 分叉核心已合入 `dev`（藏于本机预览开关 `localStorage.codaSubagentForkPreview`，待双平台实机验收），F2（缓存共享）与 F3（验收与去开关）待做；`F-D1`～`F-D12`、经内核运行中历史取父分支快照（自 `firstKeptEntryId` 起、`id` 映射改写引用、剔除越界引用与会话级行）、分叉只由顶层 Work 回合发起且分叉子代理不再委派、跳过 `report` 与记忆提取、继承发起回合污点与本机内容指纹、`subAgent` 登记「消耗算力」、不为缓存放开子回合工具（含 `harnessRemote`）、传输层缓存键映射（先离线）、§7 已拍板 5 项及 F1–F3 分期（F1 属跨立项第二批，先于 `sessionGoal` G1） |
| 持久化会话目标与自动续跑（`sessionGoal`，规划中） | [`docs/sessionGoalDesign.md`](./sessionGoalDesign.md) → [`docs/botMode.md`](./botMode.md) → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) | 状态（2026-12-07）：G0 立项设计（规划中 · 已按两轮评审修订，待拍板项已拍板，未实施）；`G-D1`～`G-D13`、零内核改动在 `Execution::run` 编排有限续跑、建目标只经主人界面确认、续跑只由 `goal.start`/`goal.resume` 显式触发、模型只有 `updateGoal`（`complete`/`blocked`）、C3 `codaSessionGoal`/`codaGoalRound` 分支持久化与全文件终态规则、`codaRuntimeContext` 只放稳定内容、每段轮数与请求预算、一段续跑只有一个终态帧、运行中写入一律 409、`GET`/`POST /api/agent/goal` 与 G1–G3 分期（G1 排在 `subagentFork` F1 之后）；§10 列两轮评审处理与已拍板事项（含对外 MCP 统一豁免条文） |
| MCP 或对外工具暴露 | `AGENTS.md`“工具化与 MCP” → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) → [`docs/developerWhitepaper.md`](./developerWhitepaper.md) | 一份实现同时对接 Coda、Work 与对外 MCP（`McpHost`/`NativeMcpSource` 与外部 `McpClients`） |
| 受控浏览器（`browser` 内置工具）安全与能力加固（规划中） | [`docs/browserUseDesign.md`](./browserUseDesign.md) → [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md) §8.2、§9 → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) | 状态（2026-12-07）：B0 立项设计（规划中 · 设计已确认）；网页内容即回合污点且浏览器自身动作列入污点安全名单、外传闸门覆盖 `type`（整行与片段指纹）与网址（解码后高精度凭据子集）、敏感输入（含 `pressKey`）交还主人、人工输入即刻抢占且只有主人交还（与 `H-D18`、`RD-D14` 一致）、CDP 改走管道、出网经本机过滤代理（回环、QUIC、WebRTC 与系统代理边界）、护栏默认开启、受控上传下载（B3）推迟、不开放任意脚本与不做反检测扩张，B1–B2 分期，9 项决定均采用推荐项 |
| Android 客户端宿主与打包 | [`apps/desktop/mobile/readme.md`](../apps/desktop/mobile/readme.md) → [`crates/codaMobile/readme.md`](../crates/codaMobile/readme.md) → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) | Android 进程内单 Rust 宿主（`MobileHost`）、`AndroidKeyStore` 凭据密封、前台服务 JNI 桥接与 APK 构建 |
| 前端界面 | [`apps/desktop/web/readme.md`](../apps/desktop/web/readme.md) → [`docs/designSystem.md`](./designSystem.md)；各模块另看 [`packages/workbench/readme.md`](../packages/workbench/readme.md)、[`packages/harness/readme.md`](../packages/harness/readme.md)、[`packages/science/readme.md`](../packages/science/readme.md) | 组件位置、v3.0「辉光」设计 token 与交互规范；各前端模块的宿主契约与加载方式 |
| 在线账号接入与 OIDC 客户端边界 | `AGENTS.md`“在线身份与模型网关接入边界” → [`packages/identity/readme.md`](../packages/identity/readme.md) → [`docs/cloudRuntime.md`](./cloudRuntime.md) | 客户端 OIDC PKCE 接入、三租户隔离、在线 `/v1` 网关调用边界 |
| 媒体生成与兼容层 | [`docs/mediaCompatibilityLayer.md`](./mediaCompatibilityLayer.md) → [`packages/providers/readme.md`](../packages/providers/readme.md) → [`packages/music/readme.md`](../packages/music/readme.md) | 固定通用端口、视频渠道适配器精确 ID 登记、音乐能力档案、未实测付费调用不写成已通过 |
| 自定义供应商、Magpie 桥接 | [`docs/mediaCompatibilityLayer.md`](./mediaCompatibilityLayer.md) 第 1、4 节 → `crates/codaCore/src/offlineProviders.rs` 与 `crates/codaCore/src/modelProxy/` → 设置面板 `apps/desktop/web/src/components/settings/panels/providers.vue` | 供应商 OS 钥匙串 / Android Keystore 保管与按 `customProviderId` 路由；`~/.coda/magpie.json` 的格式、校验与断开后的模型回退；改 UA、文件格式或回环地址校验要同步改配套 Magpie 插件 |
| 线上 Web、跨端接力 | [`docs/moduleBoundaries.md`](./moduleBoundaries.md) → [`docs/crossDeviceHandoff.md`](./crossDeviceHandoff.md) → [`docs/cloudRuntime.md`](./cloudRuntime.md) | 双端组装边界、工程清单、对象存储 |
| 构建、打包、桌面落地 | [`CONTRIBUTING.md`](../CONTRIBUTING.md) → [`docs/development.md`](./development.md)“开发与构建” → `AGENTS.md`“本地测试与桌面落地” | 命令作用范围、平台前置条件、环境变量、安装与回滚 |
| 产品系列、模块归属、一级入口、模块下载与删除、独立 App、自研内核 | [`docs/productFamily.md`](./productFamily.md) → [`packages/workbench/readme.md`](../packages/workbench/readme.md)“签名包、下载与删除” → [`docs/moduleBoundaries.md`](./moduleBoundaries.md)“独立 Harness 模块” | Coda Bot、Harness（含 CLI 形态）、Work、Science 的定位与代码归属、模块与独立 App 规则、Rust 优先、codacli 融合方式、旧标识冲突、M1–M7 与 S0 路线 |
| Coda for Science（模块与独立 App、Coda Bot 嵌入、文献信源、圆桌讨论、绘图留痕） | [`docs/productFamily.md`](./productFamily.md) 第 3、4.5 节 → [`docs/scienceDesign.md`](./scienceDesign.md) → [`crates/codaScience/readme.md`](../crates/codaScience/readme.md) → [`packages/science/readme.md`](../packages/science/readme.md) | 双安装形态边界、`"science"` 折叠工具组与三态门控、强制论文独立工作区、公开学术信源与网关多模态 OCR、异构多模型圆桌、绘图四元组版本留痕及 S1–S3 路线 |
| Coda for Work 协作空间（Workspace：TODO、运维知识库与 MCP、在线文档、调研表、自定义 CF Worker） | [`docs/productFamily.md`](./productFamily.md) 第 4.3、7.9 节 → [`docs/workWorkspaceDesign.md`](./workWorkspaceDesign.md) → [`docs/workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md) → [`docs/workspaceMcpGuide.md`](./workspaceMcpGuide.md) → [`packages/workbench/readme.md`](../packages/workbench/readme.md) → [`crates/codaWork/readme.md`](../crates/codaWork/readme.md) | W0–W1b 边界与路由正名（`/work` `/workbench` `/workspace`）、离线 SQLite 与自定义 `apps/workspace`（D1 + 可选 R2）、版本锁异步、强制审稿箱、双通道同构 MCP（`coda_ws_agent_` 令牌与 `ops-kb-skill`）、Coda Bot `workspaceDeployer` 安全部署引导及 52 条业务 + 6 条工具包管理 `/api/workspace/*` 路由 |
| Coda for Work 协作空间工具包（35 个原生 Rust 工具，开放给 codacli / ACP 内核 / 本机与远端 MCP，WT0–WT4） | [`docs/workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md) → [`docs/workWorkspaceDesign.md`](./workWorkspaceDesign.md) 第 7 节 → [`docs/workspaceMcpGuide.md`](./workspaceMcpGuide.md) → [`crates/codaWork/readme.md`](../crates/codaWork/readme.md) | 状态（2026-12-07）：WT1–WT4 已在 `dev` 工作树完成编码与本机静态验证，实机验收待做；已定决策（`WT-D1`～`WT-D10`）、52 条路由逐条归入工具或「只给真人」、执行器强制主人授权卡、调用方抽象 `WorkspaceCaller`、协作空间外部授权收件箱、`coda_wst_` 作用域授权与子集、ACP 组合注入、远端 Worker 对齐子集与 `validate:inventory` 防漂移核对 |
| Coda Harness 远程 VPS 侧边栏、真实 TUI 操控与本地双向镜像（H0–H3） | [`docs/productFamily.md`](./productFamily.md) 第 4.4、7.11 节 → [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md) → [`crates/codaHarness/readme.md`](../crates/codaHarness/readme.md) → [`packages/harness/readme.md`](../packages/harness/readme.md) | 状态（2026-12-07）：H1a-1 至 H3 已合入 `dev`（其后又合入远程工具包、D70 三栏排版与终端路径/网址点开、滚轮与 tmux 回滚等体验修复），远程侧边栏入口已移除预览开关并默认开放（部分实机项待复验），M6 独立 App 发布验收待用户同意；已知限制见设计文档 §10.3；立项边界与后续决策（`H-D1`～`H-D23`）、`russh` + `ring` 与单条多路复用事件流、`PtyHub` 唯一终端应答者、独立 `tmux -L coda-harness -f /dev/null` 弹窗确认持久化、参照 Magpie 的原生 TUI 操控（不做无头委派）、人机同控（借用逐次授权、接管与立即收回）、文件拖进拖出与三级自动清理、工作树镜像（`.git` 不同步、单向镜像加显式推回再到双向单写者与三方自动合并、可选远端助手、多跳 `ProxyJump` 与 Git 只读审阅、对称过滤、熔断与回收目录、信任门，不做 OS 级挂盘）、本地构建闭环、传输调优与前台优先、外传闸门、`harnessRemote` 折叠组（现 24 个 `vps*` 工具，对外开放规则见下一行远程工具包）与 `relayLocalOnly`/`pairedLocalOnly` 守卫登记 |
| Coda Harness 外部 ACP 内核接入（首期 Antigravity / `agy`，A0–A3） | [`docs/productFamily.md`](./productFamily.md) 第 4.4、7.12 节 → [`docs/harnessAcpDesign.md`](./harnessAcpDesign.md) → [`crates/codaHarness/readme.md`](../crates/codaHarness/readme.md) → [`packages/harness/readme.md`](../packages/harness/readme.md) | 状态（2026-12-07）：A1–A3 已合入 `dev`（macOS 后端实机 E2E 与前后端构建均通过，已移除预览开关并在正式构建默认开放、按本机 `agy` 探测结果展示，macOS 界面点测与 Windows x64 专项待实机复验）；已定决策（`A-D1`～`A-D12`，含 `agy` 权限菜单与主人亲手开启的「完全访问」）、官方合规红线（`C-1`～`C-6`：仅调用未修改官方 `agy acp` 与公开参数白名单、如实申报 `clientInfo` 无需申请、凭据零接触、绝不做底层模型代理、严格本机单人可用）、会话面板顶栏切换 `codacli` / `agy` 与单会话单内核绑定、左栏双内核会话合流、`agy` 用原生工具、只经 `mcpServers` 注入远程工具包（`A-D11`）、`/api/harness/acp/*` 13 条严格本机路由与单条多路复用事件流、`HarnessHost` v6 |
| Coda Harness 远程工具包开放（侧栏 VPS 功能补齐为工具并开放给 codacli / ACP 内核 / 对外 MCP，T0–T4） | [`docs/harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md) → [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md) 第 8、9 节 → [`docs/harnessAcpDesign.md`](./harnessAcpDesign.md) → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) | 状态（2026-12-07）：T1–T4 已合入 `dev`，首轮 macOS / Windows 实机验收未通过，发现的 7 项缺陷已在 `dev` 修复、待实机复验（详见设计 §11）；已定决策（`T-D1`～`T-D10`）、24 个 `vps*` 工具与只给真人的操作、调用方抽象 `RemoteCaller`、外部授权收件箱（只在 Coda 桌面弹）、接管跟随会话、作用域授权令牌与子集、ACP `mcpServers` 注入、外部来源外传闸门与剩余风险 |
| Coda Bot 宿主机桌面远程控制（规划中） | [`docs/remoteDesktopDesign.md`](./remoteDesktopDesign.md) → [`docs/crossDeviceHandoff.md`](./crossDeviceHandoff.md) | 状态（2026-12-07）：规划中（RD0.2，已立项、§11 A 组已由维护者拍板，未实施；跨立项第一批 RD1a、第三批 RD1b）；基于现有账号接力自研宿主机桌面远控，人类远控不属于工具、不经对外 `/mcp`：官方中继只做信令（`/api/remoteDesktop/*` 经现有请求转发，中继零改动），视频流分本地直连（局域网 + STUN 打洞）与自建服务器（标准 TURN、会话级短期凭据）两种方案，WebRTC（宿主 `str0m` + 查看端原生解码）、硬编 H.264 优先与屏幕内容特化（变化驱动、静止补清晰、光标分离、按视口编码与局部放大），扫描码 / 文本双键盘模式、跨系统修饰键映射、系统组合键捕获与快捷键面板，剪贴板、文件、多屏与音频，双向固定 DTLS 证书指纹（宿主机信任查看端 + 查看端记住宿主机）、无人值守另加宿主机本机 6–8 位 PIN，信令确认先回 `pending` 再经带 20 秒心跳的事件流下发、数据通道连通后通知改走 `control` 通道，首期只进 `product-bot` 构建档（Android 不链接媒体 crate），守卫登记及 RD1a（常驻）→ RD1b（Windows 局域网仅查看）→ RD1c（键鼠控制）→ RD1d（macOS）→ RD2–RD5 路线 |
| 多平台打包验证 | [`docs/development.md`](./development.md)“开发与构建” → `AGENTS.md`“跨平台与桌面发布”“Bot 本体” | 桌面与 Android 单 Rust 宿主现状、多平台构建与真机验收边界 |
| 内置工具全量原生 Rust 化与客户端构建链去 Bun（R1–R5） | [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md) → [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 2–6 章 → [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) | 15 个内置工具迁入 `codaRuntime::builtinTools`、9 个 `.vue` 组件迁入 `apps/desktop/web` 按需懒加载、保留自定义 v2 插件沙箱、`codaBundler`（`oxc`）消除 `build.rs` 调 Bun 与 `crates/codaTask`（`cargo xtask`）全链路去 Bun 路线；多实例与多端联调编排 `cargo xtask lab`（§4.4，规划中） |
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
| **规划与交接** | `docs/nativeToolsAndRustBuildDesign.md`、`docs/scienceDesign.md`、`docs/workWorkspaceDesign.md`、`docs/harnessRemoteDesign.md`、`docs/harnessAcpDesign.md`、`docs/harnessRemoteToolkitDesign.md`、`docs/workWorkspaceToolkitDesign.md`、`docs/remoteDesktopDesign.md`、`docs/tieredMemoryDesign.md`、`docs/subagentForkDesign.md`、`docs/sessionGoalDesign.md`（规划中）、`docs/browserUseDesign.md`（规划中）、`docs/productFamily.md` 第 7–9 节 | 作为待做阶段与交接依据；与 `AGENTS.md`、白皮书或源码冲突时以现行规则和源码为准 |
