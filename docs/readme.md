# Coda Bot 文档目录

[返回项目首页](../README.md)

## 项目介绍与开发总纲

[简体中文 README](../README.md) 是唯一持续维护的项目介绍（分「面向用户」与「面向开发者」两篇，配图存放于 `docs/assets/readme/`，提供浅色与深色双模式自适应版本）；[AGENTS.md](../AGENTS.md) 是全仓最高优先级的唯一硬性总纲。任何功能更新、重构或变更前必须先按 [文档地图](./docMap.md) 阅读对应文档，变更完成后必须实时同步更新文档并清理过期内容，保持每类规则唯一权威来源。

## 核心规范白皮书（唯一规则源）

- [开发规范总纲](../AGENTS.md)：文档先行与唯一性、小驼峰命名、四大核心与模块边界、权限审查、桌面落地与代码审查轮次。
- [开发者规则与架构白皮书](./developerWhitepaper.md)：客户端 Rust 宿主模块（`apps/desktop/shell` + `crates/*`）、C1–C4 跨语言契约、全类型插件体系（原生内置工具 + 自定义 v2 `toolsV2` QuickJS + 节点/扩展/团队/技能）与宿主登记唯一规范。
- [Cloud SSO 规则](./cloudSso.md)：三租户身份、OIDC、模型网关与积分计费的唯一硬性规则。
- [产品系列与模块架构](./productFamily.md)：Coda Bot、Coda Harness（含 CLI）、Coda for Work、Coda for Science 的定位、代码归属规则（第 1–6 节现行）与后续路线（第 7–9 节规划）。
- [Coda 设计规范 v2.0](./designSystem.md)：全产品家族（Coda Bot / Work / Harness / Science）、独立桌面 App、Android、SSO 与官网共用的唯一前端视觉与交互规范。
- [模型能力登记规范](./modelRegistration.md)（配套 [Agent 手动登记规范](./manualModelRegistration.md) 与 [视频渠道适配器规范](./videoChannelRegistration.md)）：全类型模型能力声明与适配器登记唯一规则。

## 使用、运维与架构现状

- [文档地图](./docMap.md)：按任务类型决定先读哪些文档、查不到时按什么顺序补信息。
- [项目地图](./projectMap.md)：按源码整理的仓库全景快照（目录职责、crate 依赖、310 条前端登记原生路由、插件生态、云端关系与构建期跨语言内嵌点）。
- [使用教程](https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf)：日常操作与创作流程。
- [开发与扩展指南](./development.md)：源码运行、插件扩展、桌面打包和更新发布。
- [贡献指南](../CONTRIBUTING.md)：开发环境准备、代码定位与验证命令。
- [Coda 本体与模块入口](./botMode.md)：Coda Bot 本体的模块划分、共享运行时、与 Work 模块的切换桥接及权限边界。
- [内核、插件与 Bot 架构关系图](./corePluginBotArchitecture.md)：内核、插件接入、Bot 工具调用审查时序与数据边界（桌面 Rust 与 Android 双端对照）。
- [上下文压缩与记忆系统](./memoryAndContext.md)：三层上下文压缩、长期记忆分层与向量混合检索。
- [跨端工程交接与最终模型边界](./crossDeviceHandoff.md)：严格工程清单、本地目录权威、Web 24h 生成中继与跨端接力规则。
- [双端模块边界](./moduleBoundaries.md)：共享业务核心与轻量在线版、客户端的组装边界及独立 Harness 模块现状。
- [多用户后端](./cloudRuntime.md)：线上 Web 工作台的对象存储、任务幂等与会话边界。
- [生产机 生产部署与热更新](./productionDeployment.md)：生产机蓝绿部署、备份恢复与切流规程。
- [SSO / Gateway 上游统一管理架构设计](./codaSsoGatewayUnifiedDesign.md)、[NewAPI 接入契约](./newApiIntegration.md) 与 [PeachCode 合作站点协议](./xpeachPartner/readme.md)：合作站点协议、19 种端点网关与分组路由策略。
- [视频与音频兼容层规范](./mediaCompatibilityLayer.md)、[音乐直连来源设计](./musicDirectSourceDesign.md) 与 [Video 03 定价核对](./video03Pricing.md)：固定通用端口、`@coda/providers/compat` 与网关私有桶音乐来源中继。
- [去 Bun 进度与交接](./bunFreeHandoff.md) 与 [去 Bun 实施设计](./bunFreeDesign.md)：桌面单 Rust 宿主已完成记录及 Android N1-H / N5-C 待办交接。
- [内置工具全量原生 Rust 化与客户端构建链去 Bun 立项设计](./nativeToolsAndRustBuildDesign.md)：15 个内置工具迁入原生 Rust、9 个 `.vue` 组件按需懒加载与 `build.rs` 去 Bun（R1–R3 已落地），以及 `crates/codaTask`（`cargo xtask`）客户端构建发布全链路去 Bun（R4–R5）规划。
- [Coda for Science 立项与架构设计](./scienceDesign.md)：双安装形态边界、嵌入 Coda Bot 三态门控与工具组、强制论文独立工作区、公开学术信源与网关多模态 OCR、异构多模型圆桌及 S1–S3 路线。
- [Coda for Work 协作空间（Workspace）立项与架构设计](./workWorkspaceDesign.md) 与 [Workspace MCP 接入指南](./workspaceMcpGuide.md)：`/work` `/workbench` `/workspace` 路由正名、离线本地与自定义 `apps/workspace`（D1 + 可选 R2）、版本锁异步、TODO 便签、运维知识库强制审稿箱、双通道 MCP（`coda_ws_agent_` 令牌与 `coda://workspace/ops-kb-skill`）、匿名调研表及 Coda Bot 安全部署引导。
- [版本 checkpoint 说明](./versionCheckpoints.md)：每个功能或修复版本的行为变化、验证与回退位置。

## 归档（`archive/`）

以下文档记录历史阶段设计、已被合并取代的旧版规范或一次性排查记录，**不作为现行规则**：

- [插件清单与运行规范（v1 归档）](./archive/pluginSpecificationV1.md)与[客户端重构 P0 契约（归档）](./archive/clientContractsP0.md)：N2 切流前的 v1 单轨插件规范与 P0 接口冻结稿，已合并升级为 [开发者规则与架构白皮书](./developerWhitepaper.md)。
- [客户端重构地图（归档）](./archive/clientRefactorMap.md)：2026-11-22 早期 P0–P5 规划图，桌面已按 N0–N5-B 落地，现行进度见 [去 Bun 进度与交接](./bunFreeHandoff.md)。
- [SSO 登录验证码与响应头修复](./archive/ssoAuthSecurity.md)、[网关安全报告复核](./archive/gatewaySecurity.md)与[Windows v0.0.1b 修复日志](./archive/windowsFixLog.md)：2026 年 11 月一次性安全复核与早期 Electrobun Windows 验收记录。
- [双 NewAPI 站点身份与权益设计](./archive/dualSiteIdentityDesign.md)、[四大核心解耦规划](./archive/coreRefactorPlan.md)、[SSO 整改实施规范](./archive/ssoRemediationPlan.md)、[AITREEZ 伙伴授权方案](./archive/aitreezPartnerAuthorizationPlan.md)、[视频生产 SaaS 顶层架构](./archive/videoSaasArchitecture.md)与[站点接口规范白皮书](./archive/siteApiWhitepaper.md)：Cloud SSO 之前的历史设计与阶段记录。
- [首个公测修复验收指南](./archive/betaReleaseValidation.md)、[2026-11-11 整合审查记录](./archive/localDevReview20261111.md)、[历史实现与验证记录](./archive/legacyRecords.md)、[设计规范 v1.0 PDF](./archive/designSystemV1.0.pdf) 与 [`superpowers/`](./archive/superpowers/)。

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
| [apps/sso/server](../apps/sso/server/readme.md) · [apps/sso/web](../apps/sso/web/readme.md) | 三租户统一身份与计费服务端及账户中心前端 |
| [apps/gateway](../apps/gateway/readme.md) | 独立进程的 `/v1`、`/v1beta` 模型与计费网关 |
| [apps/lite/server](../apps/lite/server/readme.md) | 线上 Web 工作台后端，OIDC 机密客户端（BFF） |
| [apps/relay](../apps/relay/readme.md) · [apps/site](../apps/site/readme.md) · [apps/workspace](../apps/workspace/readme.md) · [apps/telemetry](../apps/telemetry/readme.md) · [apps/feedback](../apps/feedback/readme.md) | Cloudflare Workers：跨端接力中继、官网与下载、用户自建协作空间模板（D1 / R2）、匿名统计、问题反馈 |

### 客户端 Rust 核心（`crates/`）

| Crate | 职责 |
| --- | --- |
| [codaBundler](../crates/codaBundler/readme.md) | 编译期纯 Rust `oxc` TS 转译与 `@coda/bot` 白名单 ESM 打包（消除 `build.rs` 对 Bun 的调用） |
| [codaContracts](../crates/codaContracts/readme.md) | C1–C4 跨语言契约生成类型 |
| [codaCore](../crates/codaCore/readme.md) | 数据目录、工程租约 `Leases`、写队列 `WriteQueue`、系统钥匙串 `Vault`、桌面账号/接力/离线供应商/LAN TLS、网关、进程组与更新验签 |
| [codaHost](../crates/codaHost/readme.md) | C1 插件宿主能力门禁与受控资源分发 |
| [codaKernel](../crates/codaKernel/readme.md) | `codacli` 进程内嵌入适配、C3 v2 会话树与 `codaKernel/1.1` 媒体引用块 |
| [codaPluginHost](../crates/codaPluginHost/readme.md) | QuickJS（`rquickjs`）自定义 v2 插件沙箱与 `@coda/bot` 策略 `PolicyWorker` |
| [codaWork](../crates/codaWork/readme.md) | Coda for Work 专属后端（工作台规格、离线协作空间 SQLite FTS5、CF 一键部署器与 12 工具） |
| [codaHarness](../crates/codaHarness/readme.md) | Coda Harness 专属后端（模块规格、编程工作区目录校验与路由判定） |
| [codaScience](../crates/codaScience/readme.md) | Coda for Science 原生科研后端（论文独立工作区、四大信源、Zotero、多模态 OCR、圆桌与绘图留痕） |
| [codaMobile](../crates/codaMobile/readme.md) | 移动端协议校验、Android 服务桥与 iOS 登录/接力适配 |
| [codaRuntime](../crates/codaRuntime/readme.md) | 桌面与 Android 全部原生业务：回合、审查、上下文与记忆、16 个原生内置工具组与执行器、插件编译安装、内外部 MCP、媒体任务与 310 条前端登记路由 |

### 共享包（`packages/`）

| 分类 | 包 |
| --- | --- |
| 契约与服务端基础 | [contracts](../packages/contracts/readme.md)、[file](../packages/file/readme.md)、[serverKit](../packages/serverKit/readme.md)、[billing](../packages/billing/readme.md)、[ssoData](../packages/ssoData/readme.md)、[identity](../packages/identity/readme.md) |
| Bot、宿主与 Agent | [bot](../packages/bot/readme.md)、[host](../packages/host/readme.md)、[agentKernel](../packages/agentKernel/readme.md)、[toolScaffold](../packages/toolScaffold/readme.md)、[teamScaffold](../packages/teamScaffold/readme.md) 与 [teams](../packages/teams/readme.md)、[skills](../packages/skills/readme.md) |
| 媒体与音乐 | [media](../packages/media/readme.md)、[providers](../packages/providers/readme.md)、[ffmpeg](../packages/ffmpeg/readme.md)、[music](../packages/music/readme.md)、[musicServer](../packages/musicServer/readme.md)、[musicAudio](../packages/musicAudio/readme.md)、[asr](../packages/asr/readme.md) |
| 工作台、Harness、Science、扩展与多语言 | [workbench](../packages/workbench/readme.md)、[harness](../packages/harness/readme.md)、[science](../packages/science/readme.md)、[nodeScaffold](../packages/nodeScaffold/readme.md) 与 [nodes](../packages/nodes/readme.md)、[nodeShared](../packages/nodeShared/readme.md)、[extScaffold](../packages/extScaffold/readme.md) 与 [ext](../packages/ext/readme.md)、[i18n](../packages/i18n/readme.md)（含[回归记录](../packages/i18n/regression.md)）、[modelIcons](../packages/modelIcons/readme.md) |

移动或归档文档时必须同步更新全仓 Markdown 相对链接。
