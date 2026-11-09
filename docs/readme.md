# Coda Bot 文档目录

[返回项目首页](../README.md)

## 项目介绍

[简体中文 README](../README.md) 是唯一持续维护的项目介绍；历史多语言译版已删除，需要时可从 Git 历史找回。应用界面多语言仍按[多语言维护说明](../packages/i18n/readme.md)维护。

## 使用与开发

- [文档地图](./docMap.md)：新对话按任务类型决定先读哪些文档、查不到时按什么顺序补信息。
- [使用教程](https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf)：日常操作与创作流程。
- [开发与扩展指南](./development.md)：源码运行、插件扩展、桌面打包和更新发布。
- [视频生产 SaaS 顶层架构与工程规则](./videoSaasArchitecture.md)：已确认的目标设计、模块边界和验收规则，不代表当前实现。
- [跨端工程交接与最终模型边界](./crossDeviceHandoff.md)：工程位置、严格清单、Web 本地文件夹与生成中继、已下线的接手/导出、异常语义及未验证范围。
- [NewAPI 接入契约](./newApiIntegration.md)：官方接口、现有实现与统一字段映射。
- [站点接口规范白皮书](./siteApiWhitepaper.md)：交给用户站点维护方的账号、权益和模型接口目标契约。
- [Android 说明](../apps/desktop/mobile/readme.md)：ARM64 APK、本地运行、设备互联与构建。
- [贡献指南](../CONTRIBUTING.md)与[开发规范](../AGENTS.md)：参与项目的约定。
- [官网](../apps/site/readme.md)：`codabot.app` 的静态站点、构建与部署。
- [多语言维护说明](../packages/i18n/readme.md)：字典抽取、动态文案、前后端接入和语言回退。
- [多语言回归记录](../packages/i18n/regression.md)：已完成的检查与已知范围。
- [MCP 接入说明](../packages/mcp/README.md)：外部客户端连接与工具能力。
- [Bot 模式与 Harness 模式](./botMode.md)：个人 Agent 的模块划分、共享运行时与工作台桥接、权限与三端运行位置。

## 云端与架构

- [内核、插件与 Bot 架构关系图](./corePluginBotArchitecture.md)：当前源码的整体关系、插件接入、Bot 工具调用时序与数据边界。
- [插件清单与运行规范](./pluginSpecification.md)：四类插件的公共清单契约、文件头格式、运行环境过滤、安装覆盖、内置同步、配置脱敏规则、本次改动摘要与后续模型开发流程。
- [Cloud SSO 规则](./cloudSso.md)：三租户身份、OIDC、模型网关与计费的硬性规则（已批准生效）。
- [多用户后端](./cloudRuntime.md)：云端对象存储与多用户运行；身份与计费部分已由 Cloud SSO 规则取代，其余旧双站点内容仅作历史记录。
- [双端模块边界](./moduleBoundaries.md)：共享核心与轻量在线版、完整客户端的组装边界。
- [视频与音频兼容层规范](./mediaCompatibilityLayer.md)：固定通用端口与独立兼容层 `@coda/providers/compat`。
- [Coda Bot 设计规范 v1.1](./designSystem.md)：三个前端（桌面、SSO、工作台）共用的设计规范；v1.0 定稿 PDF 已归档。

## 归档（`archive/`）

这些文档记录历史设计或分阶段计划，不作为现行规则；现行规则以[开发规范](../AGENTS.md)与 [Cloud SSO 规则](./cloudSso.md)为准。

- [双 NewAPI 站点身份与权益设计](./archive/dualSiteIdentityDesign.md)：已归档（2026-10-30），仅第 5、8、12、17.4 节仍有效；身份、设备授权与数据隔离以 Cloud SSO 规则为准。
- [四大核心解耦规划与执行](./archive/coreRefactorPlan.md)：分阶段进度；阶段 7 进行中，阶段 10 等待决定，其余阶段已完成。
- [SSO 整改实施规范](./archive/ssoRemediationPlan.md)：整改清单；2026-11-05 核对 41 项中 34 项已落地、7 项部分落地。
- [AITREEZ 伙伴授权与站点计费对接方案](./archive/aitreezPartnerAuthorizationPlan.md)：siteA 伙伴授权与计费对接设计。
- [设计规范 v1.0（定稿）](./archive/designSystemV1.0.pdf)：已由 [v1.1](./designSystem.md) 取代（2026-11-06），PDF 导出在 §15.2 处截断。
- [`superpowers/`](./archive/superpowers/)：实施计划（`plans/`）与设计稿（`specs/`），状态以各文件开头为准；`toneMusic*` 沿用外部项目名。

## 应用与包说明

每个应用和包的目录下都有 `readme.md`，说明职责、入口、边界与常用命令；细则以 [AGENTS.md](../AGENTS.md) 为准。

### 应用

| 应用 | 职责 |
| --- | --- |
| [apps/desktop/server](../apps/desktop/server/readme.md) | 本机 Express 后端：`/api`、`/mcp`、`/a2a`、内置 Agent 与 Bot 宿主胶水 |
| [apps/desktop/shell](../apps/desktop/shell/readme.md) | Electrobun 桌面外壳，装配并启动 server |
| [apps/desktop/web](../apps/desktop/web/readme.md) | Vue 3 前端，桌面、Android、设备互联与线上 Web 共用 |
| [apps/desktop/mobile](../apps/desktop/mobile/readme.md) | Android 客户端 |
| [apps/gateway](../apps/gateway/readme.md) | 独立进程的 `/v1` 模型与计费网关 |
| [apps/lite/server](../apps/lite/server/readme.md) | 线上 Web 工作台后端，OIDC 机密客户端（BFF） |
| [apps/lite/relayWorker](../apps/lite/relayWorker/readme.md) | Cloudflare Workers 跨端接力中继 |
| [apps/sso/server](../apps/sso/server/readme.md) | 三租户统一身份与计费服务端 |
| [apps/sso/web](../apps/sso/web/readme.md) | 统一身份与账户中心前端 |

### 包

| 分类 | 包 |
| --- | --- |
| 服务端与身份 | [billing](../packages/billing/readme.md)（积分换算与价格快照）、[contracts](../packages/contracts/readme.md)（前后端共用类型与工程清单）、[serverKit](../packages/serverKit/readme.md)（路由生成、响应与校验）、[ssoData](../packages/ssoData/readme.md)（SSO 与网关共用的数据与账本）、[identity](../packages/identity/readme.md)（注册、登录与会话）、[file](../packages/file/readme.md)（文件操作入口） |
| Bot 与 Agent | [bot](../packages/bot/readme.md)（Bot 本体人设与权限审查）、[dshHarness](../packages/dshHarness/readme.md)（DeepSeek Harness 接入）、[mcp](../packages/mcp/README.md)（MCP 适配）、[teamScaffold](../packages/teamScaffold/readme.md) 与 [teams](../packages/teams/readme.md)（团队）、[toolScaffold](../packages/toolScaffold/readme.md) 与 [tools](../packages/tools/readme.md)（Agent 工具）、[skills](../packages/skills/readme.md)（内置技能） |
| 媒体与音乐 | [media](../packages/media/readme.md)（生成协议与编排）、[providers](../packages/providers/readme.md)（模型调用协议与兼容层）、[ffmpeg](../packages/ffmpeg/readme.md)、[music](../packages/music/readme.md)、[musicServer](../packages/musicServer/readme.md)、[musicAudio](../packages/musicAudio/readme.md)（本地音频工具）、[asr](../packages/asr/readme.md)（语音识别）、[modelIcons](../packages/modelIcons/readme.md) |
| 工作台与文档页扩展 | [nodeScaffold](../packages/nodeScaffold/readme.md) 与 [nodes](../packages/nodes/readme.md)（工作台节点）、[nodeShared](../packages/nodeShared/readme.md)（节点共用组件）、[extScaffold](../packages/extScaffold/readme.md) 与 [ext](../packages/ext/readme.md)（文档页扩展） |
| 多语言 | [i18n](../packages/i18n/readme.md) |

## 目录约定

```text
docs/
  readme.md                  文档入口
  docMap.md                  文档地图：阅读顺序与补全顺序
  development.md             开发与扩展指南
  pluginSpecification.md     插件清单与运行规范
  videoSaasArchitecture.md   视频生产 SaaS 目标架构与工程规则
  crossDeviceHandoff.md      当前跨端交接与最终模型边界
  newApiIntegration.md       NewAPI 官方接口与统一接入契约
  siteApiWhitepaper.md       用户站点接口目标契约
  botMode.md                 Bot 模式与 Harness 模式
  cloudSso.md                Cloud SSO 规则
  cloudRuntime.md            多用户后端（部分已被 Cloud SSO 取代）
  moduleBoundaries.md        双端模块边界
  mediaCompatibilityLayer.md 视频与音频兼容层规范
  designSystem.md            前端设计规范 v1.1
  archive/                   历史设计与分阶段计划
    dualSiteIdentityDesign.md
    coreRefactorPlan.md
    ssoRemediationPlan.md
    aitreezPartnerAuthorizationPlan.md
    designSystemV1.0.pdf     设计规范 v1.0 定稿（导出缺 §15.3 以后）
    superpowers/             实施计划（plans/）与设计稿（specs/）
```

移动文档时同时更新 Markdown 中的相对链接。项目介绍只维护根目录 `README.md`。
