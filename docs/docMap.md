# 文档地图

## 第 1 步：所有任务先读

1. 先读[总纲](../AGENTS.md)及其指定的私有运维规则，按任务选下表与总纲细则，跨域去重。
2. 用 `git status` 和 `git log -10 --format="%h %s%n%b"` 核对分支、改动、验证与限制，避开他人工作。

## 第 2 步：按任务类型补读

功能定位用 `bun run map 关键词` 或 `rg -n -F 关键词 docs/featureMap.md` 查[功能地图](./featureMap.md)，跨层看[全景](./projectMap.md)。长文按节读，如 `bun run map --section docs/developerWhitepaper.md 2.4`。

改动前读所涉主目录（[apps](../apps/readme.md)、[crates](../crates/readme.md)、[packages](../packages/readme.md)）、模块的 `readme.md` 及下表相关章节。[完整目录](./readme.md)

### 权威规范

| 任务 | 必读入口 |
| --- | --- |
| 客户端 Rust、路由、锁、钥匙串、插件 | [开发白皮书](./developerWhitepaper.md)第 2–3 章及对应 crate |
| 跨语言契约 C1–C4 | 白皮书第 3 章、[TS 契约](../packages/contracts/readme.md)、[Rust 契约](../crates/codaContracts/readme.md) |
| 产品归属、模块、独立 App、内核 | [产品系列](./productFamily.md)第 1–6 节、[模块管理](../packages/workbench/readme.md)、[模块边界](./moduleBoundaries.md) |
| 界面、分屏与多窗口 | [Web](../apps/desktop/web/readme.md)、[设计系统](./designSystem.md)、[分屏](./moduleSplitDesign.md)（已合入） |
| 多语言 | 仅用户明确要求时做，读[词条规范](../packages/i18n/readme.md) |

### 业务入口与立项

立项标“规划中”或当前进度。分期见各设计及产品系列 §7–9。实际行为以源码为准。

| 领域 | 按需补读 |
| --- | --- |
| 原生工具、MCP | 白皮书 §3.2、4–6 章、[Runtime](../crates/codaRuntime/readme.md)、[原生工具与构建](./nativeToolsAndRustBuildDesign.md)、[宿主](../crates/codaHost/readme.md)与[接口](../packages/host/readme.md) |
| 插件 | 白皮书第 4–6 章、对应脚手架或规范（[工具](../packages/toolScaffold/readme.md)、[节点](../packages/nodeScaffold/readme.md)、[扩展](../packages/extScaffold/readme.md)、[团队](../packages/teamScaffold/readme.md)、[技能](../packages/skills/readme.md)） |
| 对话、权限 | [Bot](./botMode.md)、[审查链路](./corePluginBotArchitecture.md)、[上下文](./memoryAndContext.md)、[分层记忆](./tieredMemoryDesign.md)（已合入） |
| 原生 iOS、跨端接口与可信接力 | [iOS 原生客户端](./iosNativeDesign.md)（已合入，跨机待验）、[Harness 接力直达](./harnessRelayDirectDesign.md)（HD1–HD4 已实现，待 Mac 验收）、[原生界面](./designSystem.md#133-原生-ios-与-ipados)、[跨端交接](./crossDeviceHandoff.md)、[原生应用](../apps/ios/readme.md)、[共享契约](../packages/contracts/readme.md)、[白皮书 §3.4](./developerWhitepaper.md) |
| Bot 主工作机、历史同步与单聊接力 | [对话同步](./botContinuity.md)、[会话一览立项](./botRelaySessionsDesign.md)、[设备规则](./rules/bot.md#主工作机与对话同步)、[iOS](./iosNativeDesign.md) |
| Bot 单聊本地内核与模块调用 | [单聊内核与验收](./botLocalKernelsDesign.md)（已合入，实机待验）、[Bot 规则](./rules/bot.md#单聊本地内核)、[外部内核](./rules/harness.md) |
| Bot 专项 | Bot、Runtime 及[Bot 包](../packages/bot/readme.md)，[群聊](./botGroupChatDesign.md)待验、[分叉](./subagentForkDesign.md) F1 与[目标](./sessionGoalDesign.md) G1–2 默认开放、[IM 与 QQ](./imConnectorDesign.md)待验 |
| 浏览器 | [受控浏览器](./browserUseDesign.md)（上传下载推迟）、Harness 远程 §8.2、§9 和 Runtime |
| Work | [后端](../crates/codaWork/readme.md)、[协作空间](./workWorkspaceDesign.md)、[工具包](./workWorkspaceToolkitDesign.md)（已合入待验）、[MCP 指南](./workspaceMcpGuide.md) |
| 原生文档 | [codaDocs](../crates/codaDocs/readme.md)、[引擎](./codaDocsDesign.md)、[会话](./codaDocsCoreDesign.md)、[Word](./codaDocsWordDesign.md)、[Excel](./codaDocsExcelDesign.md)、[PDF](./codaDocsPdfDesign.md)、[PPT](./codaDocsPptDesign.md)（三端待验） |
| Science | [科研设计](./scienceDesign.md)、[前端](../packages/science/readme.md)、[后端](../crates/codaScience/readme.md) |
| News | [资讯设计](./newsDesign.md)（桌面已合入）、[官方推送](./newsOfficialFeedDesign.md)、[前端](../packages/news/readme.md)、[后端](../crates/codaNews/readme.md)、[云端](../apps/news/readme.md) |
| Harness | [前端](../packages/harness/readme.md)、[后端](../crates/codaHarness/readme.md)、[内核](../crates/codaKernel/readme.md)、[会话指令](./harnessSlashCommandsDesign.md)、[修复计划](./harnessFixPlan.md)（已合入）、[ACP](./harnessAcpDesign.md)、[dsh](./harnessDshDesign.md)、[本机内核管理](./harnessKernelManagerDesign.md)（macOS、Windows 待验）、[Codex 会话、目标与计划模式](./harnessCodexDesign.md)（HC4 部分完成，跨平台待验） |
| Harness 远程 | [VPS](./harnessRemoteDesign.md)、[工具包](./harnessRemoteToolkitDesign.md)、[联调](./harnessRemoteLinkDesign.md)、[终端会话](./harnessTermViewDesign.md)（含远程 Codex，真实 VPS 待验，涉及内核补读 ACP） |
| Android | [移动客户端](./mobileCodaDesign.md)（联机待验）、[打包](../apps/desktop/mobile/readme.md)、[宿主](../crates/codaMobile/readme.md)和 Runtime |
| 线上 Web、接力、账号 | 模块边界、[跨端交接](./crossDeviceHandoff.md)、[云端](./cloudRuntime.md)、[OIDC](../packages/identity/readme.md) |
| 远控 | 跨端交接、[远控进程](../crates/codaRemoteDesktop/readme.md)、[自建中转](../deploy/selfHostedTurn/readme.md)、[桌面控制](./remoteDesktopDesign.md)（官方中转待做）、[媒体与多屏](./remoteDesktopMediaDesign.md)（待验）、[设备屏幕](./deviceScreenDesign.md)（UU 远程适配，验证中） |
| 生成、自定义供应商、Magpie | [媒体兼容](./mediaCompatibilityLayer.md)（自定义见第 1、4 节）、[供应商](../packages/providers/readme.md)、[音乐](../packages/music/readme.md) |
| 稳定性 | [Core](../crates/codaCore/readme.md)、Bot 问题反馈、[诊断日志](./diagnosticLogDesign.md)、[Windows 退出](./windowsQuitLingeringDesign.md)与[桌面壳](../apps/desktop/shell/readme.md)（已合入待验）、[连续性与用量](./productReliabilityPlan.md)（待验） |
| 整合、性能 | [0.2.9 整合](./integration029.md)（已合入，实机待验）、[宿主解耦](./codaDecouplingPlan.md)（主体已合入，双读待验）与[累计性能](./codaDecouplingPlan.md#累计性能实测)、[Runtime 依赖与互引](./codaRuntimeDependencies.md#当前依赖边界) |
| 构建、安装、发布 | [贡献指南](../CONTRIBUTING.md)、[开发指南](./development.md)、[Windows 快捷方式](./windowsStartMenuShortcutDesign.md)（待验）、Harness Linux [验收](./harnessLinuxTestSpec.md)与[空表](./harnessLinuxTestRecord.md)（实测记录留仓外） |

## 第 3 步：文档里查不到时

依次查目录说明、契约和脚手架、同类实现与宿主登记、`git log -- 路径`。先在命中模块用 `rg -n -F selectDisplay` 查符号，再扩大范围。找全调用方并按例登记。仍影响行为或数据且不确定时先问用户。

## 第 4 步：交付前

按总纲与白皮书 §6.3 验证、同步文档，说明未验项。删本次临时脚本、插件包和数据，仅按 PID 停止自己启动的进程。
