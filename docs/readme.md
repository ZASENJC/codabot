# Coda Bot 文档目录

[返回项目首页](../README.md)

## 项目介绍

[简体中文 README](../README.md) 是唯一持续维护的项目介绍；历史多语言译版已删除，需要时可从 Git 历史找回。应用界面多语言仍按[多语言维护说明](../packages/i18n/readme.md)维护。

## 使用与开发

- [文档地图](./docMap.md)：新对话按任务类型决定先读哪些文档、查不到时按什么顺序补信息。
- [使用教程](https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf)：日常操作与创作流程。
- [开发与扩展指南](./development.md)：源码运行、插件扩展、桌面打包和更新发布。
- [跨端工程交接与最终模型边界](./crossDeviceHandoff.md)：工程位置、严格清单、Web 本地文件夹与生成中继、已下线的接手/导出、异常语义及未验证范围。
- [NewAPI 接入契约](./newApiIntegration.md)：官方接口、现有实现与统一字段映射。
- [Android 说明](../apps/desktop/mobile/readme.md)：ARM64 APK、本地运行、设备互联与构建。
- [贡献指南](../CONTRIBUTING.md)与[开发规范](../AGENTS.md)：参与项目的约定。
- [官网](../apps/site/readme.md)：`codabot.app` 的静态站点、构建与部署。
- [多语言维护说明](../packages/i18n/readme.md)：字典抽取、动态文案、前后端接入和语言回退。
- [多语言回归记录](../packages/i18n/regression.md)：已完成的检查与已知范围。
- [MCP 接入说明](../packages/mcp/readme.md)：外部客户端连接与工具能力。
- [Coda 本体与模块入口](./botMode.md)：Coda Bot 本体（个人 Agent）的模块划分、共享运行时、与 Work 模块的切换和工作台桥接、权限与三端运行位置。
- [上下文压缩与记忆系统](./memoryAndContext.md)：Coda 与 Work 的上下文压缩、长期记忆与作用域隔离。
- [版本 checkpoint 说明](./versionCheckpoints.md)：每个功能或修复版本的行为变化、验证与回退位置。
- [Windows 修复日志](./windowsFixLog.md)：Windows x64 验收中发现的缺陷与复测结果。

## 云端与架构

- [项目地图](./projectMap.md)：按源码整理的仓库全景快照，包括目录与模块职责、crate 依赖、路由分布、插件生态、云端服务关系与构建期跨语言内嵌点。
- [产品系列与模块架构](./productFamily.md)：Coda Bot（主体）、Coda Harness（含 CLI 形态）、Coda for Work、Coda for Science 的定位、代码归属、模块与独立 App 规则、Rust 优先、codacli 内核融合方式，以及后续路线（分类规则现行，路线为规划）。
- [内核、插件与 Bot 架构关系图](./corePluginBotArchitecture.md)：当前源码的整体关系、插件接入、Bot 工具调用时序与数据边界。
- [插件清单与运行规范](./pluginSpecification.md)：四类插件的公共清单契约、文件头格式、运行环境过滤、安装覆盖、内置同步、配置脱敏规则、本次改动摘要与后续模型开发流程。
- [Cloud SSO 规则](./cloudSso.md)：三租户身份、OIDC、模型网关与计费的硬性规则（已批准生效）。
- [SSO / Gateway 上游统一管理架构设计](./codaSsoGatewayUnifiedDesign.md)：合作站点协议、19 种端点协议入口、分组×模型两级路由策略与站点模型声明设计说明。
- [PeachCode 接入合作站点协议（交付 XPeach）](./xpeachPartner/readme.md)：PeachCode 侧可插拔的 `coda.models` 实现（独立 Go 包、适配层、授权确认页）与 Coda 侧的环境变量切换。
- [多用户后端](./cloudRuntime.md)：线上 Web 工作台的部署、对象存储、任务与会话；身份与计费见 Cloud SSO 规则。
- [双端模块边界](./moduleBoundaries.md)：共享核心与轻量在线版、完整客户端的组装边界。
- [视频与音频兼容层规范](./mediaCompatibilityLayer.md)：固定通用端口与独立兼容层 `@coda/providers/compat`。
- [Coda Bot 设计规范 v1.1](./designSystem.md)：三个前端（桌面、SSO、工作台）共用的设计规范；v1.0 定稿 PDF 已归档。
- [客户端重构地图](./clientRefactorMap.md)：Tauri 外壳 + Rust 核心 + TS 生态的目标架构、契约、工作流分派与阶段（N0 已完成，N1 进行中）。
- [去 Bun 进度与交接](./bunFreeHandoff.md)：去 Bun 当前进度、阻断项与交接事项。
- [去 Bun 实施设计](./bunFreeDesign.md)：N1–N5 的分批实施设计。

## 归档（`archive/`）

这些文档记录历史设计或分阶段计划，不作为现行规则；现行规则以[开发规范](../AGENTS.md)与 [Cloud SSO 规则](./cloudSso.md)为准。

- [双 NewAPI 站点身份与权益设计](./archive/dualSiteIdentityDesign.md)：已归档（2026-10-30），仅第 5、8、12、17.4 节仍有效；身份、设备授权与数据隔离以 Cloud SSO 规则为准。
- [四大核心解耦规划与执行](./archive/coreRefactorPlan.md)：分阶段进度；阶段 7 进行中，阶段 10 等待决定，其余阶段已完成。
- [SSO 整改实施规范](./archive/ssoRemediationPlan.md)：整改清单；2026-11-05 核对 41 项中 34 项已落地、7 项部分落地。
- [AITREEZ 伙伴授权与站点计费对接方案](./archive/aitreezPartnerAuthorizationPlan.md)：siteA 伙伴授权与计费对接设计。
- [视频生产 SaaS 顶层架构](./archive/videoSaasArchitecture.md)与[站点接口规范白皮书](./archive/siteApiWhitepaper.md)：双站点阶段的目标设计与站点接口契约，已被 Cloud SSO 取代。
- [首个公测修复验收指南](./archive/betaReleaseValidation.md)与[2026-11-11 整合审查记录](./archive/localDevReview20261111.md)：Electrobun 时期的公测修复验收与整合审查，2026-11-27 归档。
- [历史实现与验证记录](./archive/legacyRecords.md)：从多用户后端、双端模块边界、开发指南与 Cloud SSO 规则中移出的双站点、cloudWeb 与逐项实测记录，以及 Cloud SSO 的 Linux 构建机 部署记录。
- [设计规范 v1.0（定稿）](./archive/designSystemV1.0.pdf)：已由 [v1.1](./designSystem.md) 取代（2026-11-06），PDF 导出在 §15.2 处截断。
- [`superpowers/`](./archive/superpowers/)：实施计划（`plans/`）与设计稿（`specs/`），状态以各文件开头为准；`toneMusic*` 沿用外部项目名。

## 应用与包说明

每个应用和包的目录下都有 `readme.md`，说明职责、入口、边界与常用命令；细则以 [AGENTS.md](../AGENTS.md) 为准。

### 应用

| 应用 | 职责 |
| --- | --- |
| [apps/desktop/server](../apps/desktop/server/readme.md) | Bun + Express 本机后端（`/api`、`/mcp`、`/a2a`、内置 Agent 与 Bot 宿主胶水），目前只供 Android 使用；桌面对应能力在 `crates/codaRuntime` |
| [apps/desktop/shell](../apps/desktop/shell/readme.md) | Tauri 2 桌面外壳，单 Rust 宿主：窗口、本机回环网关与原生业务资源的组合根 |
| [apps/desktop/web](../apps/desktop/web/readme.md) | Vue 3 前端，桌面、Android、设备互联与线上 Web 共用 |
| [apps/desktop/mobile](../apps/desktop/mobile/readme.md) | Android 客户端 |
| [apps/gateway](../apps/gateway/readme.md) | 独立进程的 `/v1` 模型与计费网关 |
| [apps/lite/server](../apps/lite/server/readme.md) | 线上 Web 工作台后端，OIDC 机密客户端（BFF） |
| [apps/relay](../apps/relay/readme.md) | 跨端接力中继服务（Cloudflare Worker，只依赖 SSO） |
| [apps/telemetry](../apps/telemetry/readme.md) | Cloudflare Workers 匿名使用统计收集（`telemetry.codabot.app` + D1） |
| [apps/feedback](../apps/feedback/readme.md) | Cloudflare Workers 问题反馈收集（`feedback.codabot.app` + D1，按错误同步私有仓库 issue） |
| [apps/sso/server](../apps/sso/server/readme.md) | 三租户统一身份与计费服务端 |
| [apps/sso/web](../apps/sso/web/readme.md) | 统一身份与账户中心前端 |

### 包

| 分类 | 包 |
| --- | --- |
| 服务端与身份 | [billing](../packages/billing/readme.md)（积分换算与价格快照）、[contracts](../packages/contracts/readme.md)（前后端共用类型与工程清单）、[serverKit](../packages/serverKit/readme.md)（路由生成、响应与校验）、[ssoData](../packages/ssoData/readme.md)（SSO 与网关共用的数据与账本）、[identity](../packages/identity/readme.md)（注册、登录与会话）、[file](../packages/file/readme.md)（文件操作入口） |
| Bot 与 Agent | [bot](../packages/bot/readme.md)（Bot 本体人设与权限审查）、[dshHarness](../packages/dshHarness/readme.md)（DeepSeek Harness 接入，按产品系列 D11 将删除）、[mcp](../packages/mcp/readme.md)（MCP 适配）、[teamScaffold](../packages/teamScaffold/readme.md) 与 [teams](../packages/teams/readme.md)（团队）、[toolScaffold](../packages/toolScaffold/readme.md) 与 [tools](../packages/tools/readme.md)（Agent 工具）、[skills](../packages/skills/readme.md)（内置技能） |
| 媒体与音乐 | [media](../packages/media/readme.md)（生成协议与编排）、[providers](../packages/providers/readme.md)（模型调用协议与兼容层）、[ffmpeg](../packages/ffmpeg/readme.md)、[music](../packages/music/readme.md)、[musicServer](../packages/musicServer/readme.md)、[musicAudio](../packages/musicAudio/readme.md)（本地音频工具）、[asr](../packages/asr/readme.md)（语音识别）、[modelIcons](../packages/modelIcons/readme.md) |
| 工作台与文档页扩展 | [nodeScaffold](../packages/nodeScaffold/readme.md) 与 [nodes](../packages/nodes/readme.md)（工作台节点）、[nodeShared](../packages/nodeShared/readme.md)（节点共用组件）、[extScaffold](../packages/extScaffold/readme.md) 与 [ext](../packages/ext/readme.md)（文档页扩展） |
| 多语言 | [i18n](../packages/i18n/readme.md) |

## 目录约定

```text
docs/
  readme.md                  文档入口
  docMap.md                  文档地图：阅读顺序与补全顺序
  projectMap.md              项目地图：仓库结构与模块关系快照
  development.md             开发与扩展指南
  pluginSpecification.md     插件清单与运行规范
  crossDeviceHandoff.md      当前跨端交接与最终模型边界
  newApiIntegration.md       NewAPI 官方接口与统一接入契约
  botMode.md                 Coda 本体与模块入口
  memoryAndContext.md        上下文压缩与记忆系统
  productFamily.md           产品系列与模块架构
  corePluginBotArchitecture.md 内核、插件与 Bot 架构关系图
  cloudSso.md                Cloud SSO 规则
  codaSsoGatewayUnifiedDesign.md 上游统一管理架构设计
  cloudRuntime.md            多用户后端（线上 Web 工作台）
  moduleBoundaries.md        双端模块边界
  mediaCompatibilityLayer.md 视频与音频兼容层规范
  designSystem.md            前端设计规范 v1.1
  clientRefactorMap.md       客户端重构地图（N0 已完成，N1 进行中）
  bunFreeHandoff.md          去 Bun 当前进度与交接
  bunFreeDesign.md           去 Bun N1–N5 实施设计
  versionCheckpoints.md      版本 checkpoint 说明
  windowsFixLog.md           Windows 修复日志
  archive/                   历史设计与分阶段计划
    dualSiteIdentityDesign.md
    coreRefactorPlan.md
    ssoRemediationPlan.md
    aitreezPartnerAuthorizationPlan.md
    videoSaasArchitecture.md 双站点 SaaS 目标设计
    siteApiWhitepaper.md     站点接口目标契约
    legacyRecords.md         历史实现与验证记录
    designSystemV1.0.pdf     设计规范 v1.0 定稿（导出缺 §15.3 以后）
    superpowers/             实施计划（plans/）与设计稿（specs/）
```

移动文档时同时更新 Markdown 中的相对链接。项目介绍只维护根目录 `README.md`。
