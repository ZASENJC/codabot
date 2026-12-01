# 文档地图

新对话不依赖聊天记录。拿到任务后，按本文的顺序读文档、补信息，读到够用就停；文档与源码不一致时以源码为准，并在本次改动中顺手更正文档。

## 第 1 步：所有任务先读

按顺序读这三份，再动手：

1. [`AGENTS.md`](../AGENTS.md)：硬性约束（命名、模块边界、权限、桌面落地、输出要求）。它与其他文档冲突时以它为准。
2. 本文：确定接下来读哪些文档。
3. [`docs/versionCheckpoints.md`](./versionCheckpoints.md) 的“当前记录”表格最后几行：最近做了什么、验证到哪一步、还有哪些已知限制，以及可回退的标签。

然后用 `git status`、`git log --oneline -10` 确认工作树状态和分支，别在别人未完成的改动上直接继续。

## 第 2 步：按任务类型补读

| 任务 | 依次阅读 | 读完应当知道 |
| --- | --- | --- |
| 新增或修改工具插件 | [`docs/pluginSpecification.md`](./pluginSpecification.md) 第 3–9 节 → [`packages/toolScaffold/readme.md`](../packages/toolScaffold/readme.md) 的“最小可运行模板” → 规范第 11 节（流程）与第 12 节（宿主登记） → 参考实现 `packages/tools/webFetch`（纯服务端）或 `packages/tools/askUser`（带组件） | 清单字段、`package.json`/`tsconfig.json`/`src/index.ts` 写法、必须登记的 `reviewToolCall()` 与 `builtinToolPlugins`、验证命令 |
| 新增或修改节点 | 规范第 3–9 节 → [`packages/nodeScaffold/readme.md`](../packages/nodeScaffold/readme.md) 的“新增节点” → 规范第 12.2 节 → 参考 `packages/nodes/videoNode` | 节点依赖分类、`environments`、节点函数如何让 Agent 调用 |
| 文件扩展 | 规范第 3–9 节 → [`packages/extScaffold/readme.md`](../packages/extScaffold/readme.md) → 参考 `packages/ext/txt` | `src/metadata.ts` 与 `viteConfig.ts` 的写法 |
| 团队或技能 | 规范第 2、3、11 节 → [`packages/teamScaffold/readme.md`](../packages/teamScaffold/readme.md) 或 [`packages/skills/readme.md`](../packages/skills/readme.md) | `team.json`、`SKILL.md` frontmatter 的 `metadata.repository` 与 `metadata.license` |
| Bot、Coda 对话、权限审查 | [`docs/botMode.md`](./botMode.md) → [`docs/memoryAndContext.md`](./memoryAndContext.md) → [`docs/corePluginBotArchitecture.md`](./corePluginBotArchitecture.md) | 工具注册与审查链路、上下文折叠、会话与例行任务 |
| MCP 或对外工具暴露 | [`packages/mcp/readme.md`](../packages/mcp/readme.md) → `AGENTS.md`“工具化与 MCP” | 一份实现同时对接 Coda、Agent 与 MCP |
| 桌面 Server 接口 | [`apps/desktop/server/readme.md`](../apps/desktop/server/readme.md) → `AGENTS.md`“Server” | 路由生成（`bun run routes`）、响应格式 |
| 前端界面 | [`apps/desktop/web/readme.md`](../apps/desktop/web/readme.md) → [`docs/designSystem.md`](./designSystem.md)；Work 工作台另看 [`packages/workbench/readme.md`](../packages/workbench/readme.md) | 组件位置、设计 token 与交互规范；工作台的宿主契约与加载方式 |
| 生产机 生产部署（旧开发机 已退役） | [`docs/productionDeployment.md`](./productionDeployment.md) → [`docs/cloudSso.md`](./cloudSso.md) → [`docs/cloudRuntime.md`](./cloudRuntime.md) | 生产机 生产现状、蓝绿热更新入口、备份恢复、旧开发机 退役及切流边界 |
| 账号、SSO、网关、计费 | [`docs/cloudSso.md`](./cloudSso.md) → [`docs/codaSsoGatewayUnifiedDesign.md`](./codaSsoGatewayUnifiedDesign.md) → [`docs/newApiIntegration.md`](./newApiIntegration.md) | 三租户规则、合作站点协议（`coda.models` 与 S2S 签名）、19 种端点全协议网关、分组路由策略（端点按分组继承或自定义）与站点模型声明；`docs/archive/` 只作历史参考 |
| 媒体生成与兼容层 | [`docs/mediaCompatibilityLayer.md`](./mediaCompatibilityLayer.md) → [`packages/providers/readme.md`](../packages/providers/readme.md)；Video 03 上游错误与定价另看 [`docs/video03Pricing.md`](./video03Pricing.md)；音乐直连来源见 [`docs/musicDirectSourceDesign.md`](./musicDirectSourceDesign.md) | 固定通用端口、上游映射与未恢复型号、音乐改编续写与分轨提取的直连来源设计与生产发布清单、未实测的付费调用不写成已通过 |
| 新模型能力登记与核对 | [`docs/modelRegistration.md`](./modelRegistration.md) → 视频与音乐交给 Agent 时看 [`docs/manualModelRegistration.md`](./manualModelRegistration.md) → 视频另看 [`docs/videoChannelRegistration.md`](./videoChannelRegistration.md) | 各类型模型的登记点、SSO 后台待登记与待核对提醒、视频与音乐的 Agent 执行规范、上游能力变化的直接同步与手动同步、视频适配器的步骤与检查清单 |
| 自定义供应商、Magpie 桥接 | [`docs/mediaCompatibilityLayer.md`](./mediaCompatibilityLayer.md) 第 1 节的离线自定义 Provider 与 Magpie 段落、第 4 节 → `apps/desktop/server/src/utils/desktop/providers.ts`、`magpieBridge.ts` → 设置面板 `apps/desktop/web/src/components/settings/panels/providers.vue` | 供应商的存放与按 `customProviderId` 路由；`~/.coda/magpie.json` 的格式、校验与断开后的模型回退；配套 Magpie 插件不在本仓库，改 UA、文件格式或回环地址校验要同步改插件 |
| 线上 Web、跨端接力 | [`docs/moduleBoundaries.md`](./moduleBoundaries.md) → [`docs/crossDeviceHandoff.md`](./crossDeviceHandoff.md) → [`docs/cloudRuntime.md`](./cloudRuntime.md) | 双端组装边界、工程清单、对象存储 |
| 构建、打包、桌面落地 | [`CONTRIBUTING.md`](../CONTRIBUTING.md) → [`docs/development.md`](./development.md)“开发与构建” → `AGENTS.md`“本地测试与桌面落地” → Windows 另看 [`docs/windowsFixLog.md`](./windowsFixLog.md) | 命令作用范围、平台前置条件、环境变量、安装与回滚 |
| 产品系列、模块归属、一级入口、模块下载与删除、独立 App、自研内核替换 pi | [`docs/productFamily.md`](./productFamily.md) → [`packages/workbench/readme.md`](../packages/workbench/readme.md)“签名包、下载与删除” → [`docs/moduleBoundaries.md`](./moduleBoundaries.md)“独立 Harness 模块” → [`docs/clientRefactorMap.md`](./clientRefactorMap.md) 第 3–4 节 | Coda Bot、Harness（含 CLI 形态）、Work、Science 的定位与代码归属、模块与独立 App 规则、Rust 优先、codacli 融合方式（NoHumanCode 仓库）、旧标识冲突、M1–M7 与 S0 路线、已定决策 |
| 客户端架构重构（Tauri 外壳、Rust 核心、pi 解耦、去 Bun） | [`docs/bunFreeHandoff.md`](./bunFreeHandoff.md)（当前进度与交接，接手先读） → [`docs/clientRefactorMap.md`](./clientRefactorMap.md) → [`docs/bunFreeDesign.md`](./bunFreeDesign.md)（去 Bun 分批设计） → `AGENTS.md`“跨平台与桌面发布”“Server”“Bot 本体” | 当前进度、阻断项与待决事项；设计原则、终态与过渡架构、先冻结的四份契约、九条工作流的范围与开工条件、阶段里程碑、实施时须同步修改的规范条目 |
| P0 契約（host、插件 v2、內核、前端 API） | [`docs/clientContracts.md`](./clientContracts.md) → 各包 README、生成的 JSON Schema 與 HTTP 清單 | 已凍結型別、授權邊界、pi 存檔對照、實作留白及重新產生方式 |
| 合并上游或发布版本 | `docs/versionCheckpoints.md` 全文 → `AGENTS.md`“输出要求” | 标签命名、版本说明格式、推送前检查 |
| 多语言 | [`packages/i18n/readme.md`](../packages/i18n/readme.md) | 只有用户明确要求时才做 |

## 第 3 步：文档里查不到时

按这个顺序补信息，补到的结论在本次改动中写回对应文档：

1. **对应包的 `readme.md`**：每个应用和包目录都有，列出职责、入口与常用命令；目录见 [`docs/readme.md`](./readme.md)。
2. **契约与脚手架源码**：`packages/contracts/src/pluginManifest.ts`（清单规则）、`packages/contracts/src/agent/toolCalls.ts`（工具调用类型）、`packages/toolScaffold/src/runtime.ts`（`ToolPlugin`、`ToolContext`）、各脚手架 `index.ts`。
3. **一个现有的同类实现**：照着最接近的插件或模块写，不要另起格式。
4. **宿主登记点**：用 `rg -n "<现有同类插件名>" apps packages --glob '!**/node_modules/**'` 找出它在宿主里被登记的所有位置，新插件按同样的位置登记。
5. **历史**：`git log --oneline -- <路径>` 与带说明的 checkpoint 标签（`git show <标签>`）。
6. 仍无法确定、且会影响行为或数据时，停下来问用户，不要猜。

## 第 4 步：交付前

- 按 [`docs/pluginSpecification.md`](./pluginSpecification.md) 第 11 节第 9 条或 `AGENTS.md` 的要求完成验证；没执行的步骤如实说明。
- 行为变化时同步更新相关文档，并在 `docs/versionCheckpoints.md` 追加记录（说明、验证、限制）。
- 临时脚本、临时插件包和临时数据目录用完删除，不提交；只停止自己启动的进程（按 PID 核对）。

## 文档可信度

| 级别 | 文档 | 用法 |
| --- | --- | --- |
| 现行规则 | `AGENTS.md`、`docs/pluginSpecification.md`、`docs/cloudSso.md`、`docs/productFamily.md` 第 1–6 节、各脚手架 README | 按规则执行 |
| 现状说明 | `docs/development.md`、`docs/botMode.md`、`docs/memoryAndContext.md`、`docs/codaSsoGatewayUnifiedDesign.md`、各包 README | 描述当前实现，与源码不符时以源码为准并更正 |
| 规划与进行中 | `docs/clientRefactorMap.md`、`docs/bunFreeDesign.md`、`docs/musicDirectSourceDesign.md`（音乐直连来源已实现，待合入主线与生产发布）、`docs/productFamily.md` 第 7–9 节（M4 即 N0 已完成，去 Bun 的 N1 进行中，进度见 `clientRefactorMap.md` 第 5.3 节） | 作为重构方向与分工依据；与 `AGENTS.md` 或源码冲突时以它们为准，进入对应阶段时再改规范 |
| 历史记录 | `docs/versionCheckpoints.md`、`docs/windowsFixLog.md`、`docs/archive/`（含 `legacyRecords.md` 中移出的逐项实测记录） | 只用来判断来龙去脉与回退位置，不作为现行规则 |
