# Bot 本体核心（`@coda/bot`）

`@coda/bot` 提供 Coda（Bot 本体）宿主无关的人设、系统提示词模板、工具名称约定、发送者权限过滤与工具调用自动审查逻辑。

[工具分组与审批](./src/index.ts)登记 [Harness 本机工程查询](../../docs/botLocalKernelsDesign.md#harness-本机工程)，执行由 Rust 宿主负责。

[人设解析](./src/index.ts)由内置系统提示和外部内核共用，[策略适配器](./policyAdapter.js)按宿主请求只返回处理后的角色人设，参见[上下文交接](../../docs/botLocalKernelsDesign.md#上下文交接)。

## 公开入口

| 入口 | 源码文件 | 职责 |
| --- | --- | --- |
| `@coda/bot` | `./src/index.ts` | 导出默认人设 `defaultPersona`、角色卡纯函数解析与宏替换（`parseCharacterCard()`、`extractPngCardPayload()`、`replaceCardMacros()`、`maxCharacterCardBytes`、`maxPersonaLength`，源码 `./src/characterCard.ts`）、默认 Coda 身份、角色原始设计角色卡与开场白（`defaultCodaName`、`defaultCodaCard`、`defaultCodaPersona`、`defaultCodaIntro`，以及工作台关闭时去掉 Work 推荐的 `defaultCodaIntroFor()`）、内置 Coda 预设（`botPresetIds`、`botPresets`、`BotPreset`、`parseBotPreset()`、`getBotPreset()`，含「养鱼 / 大肥鱼」、依赖 Science 模块的「文献情报员」与依赖 Work 模块的「协作空间向导」预设及默认 `plugins` 插件绑定）、核心基础工具插件与插件绑定类型（`coreBotToolPlugins`、`BotPlugins`）、内置插件与工具名映射 `builtinToolPlugins`（含按构建档启用的原生文档工具组 `documents` 和 0 大模型工具的 Work 界面插件 `notionImport`，宿主按 Coda 绑定过滤与热展开的依据）、形象与自定义头像校验及分配函数（`botAvatarIds`、`allBotAvatarIds`、`BuiltinBotAvatarId`、`customBotAvatarPattern`、`isBuiltinBotAvatarId()`、`isCustomBotAvatar()`、`pickBotAvatar()`）、工具名常量（`harnessTools`、`scienceTools`、`workspaceTools`、`vpsTools`（`harnessRemote` 组 24 个 `vps*` 工具）、`botTools`（含 `replyInGroup`、`interruptGroupMember`、`copyBotFile`、`botPlugins`、`botPersona`、`botAvatar`、`botWorkspace`、`botGroupMembers` 与 `todoPlan`）、`hostTools`）与折叠工具组 `botToolGroups`（含 `"science"` 学术科研组和 `"news"` 资讯组）、任务规划列表类型与纯函数校验归一化（`todoPlanStatuses`、`TodoPlanStatus`、`TodoPlanItem`、`TodoPlanPayload`、`maxTodoPlanItems`、`normalizeTodoPlan()`、`readToolTodoPlan()`）、发送者权限过滤 `toolsForSender()`、会话目标空转判定用的只读工具白名单 `readOnlyTools`、Coda 专属目录标识（`botStoreId()`、`isBotStoreId()` 等）、权限模式（`permissionModes`、`permissionModeLabels`、`parsePermissionMode()`）、按模式自动审查 `reviewToolCall()`（bash 命令及 `runScienceFigure` 脚本的硬性禁止 `blockedShellCommand()`、危险判定 `reviewShellDanger()`、只读判定 `reviewShellCommand()`，源码 `./src/shell.ts`）、自动模式的主人原话复核（`namedByOwner()`、`buildIntentReview()`、`parseIntentReview()`，源码 `./src/intent.ts`）、远程联调本机命令智能允许审查（`buildLinkReview()`、`parseLinkReview()`、`LinkCommandMode`，源码 `./src/linkReview.ts`）、新建 Coda 开场白的按行格式与流式解析（`botIntroFormat`、`parseBotIntro()`，源码 `./src/intro.ts`）、长任务进度阈值与无状态阶段摘要评估（`botProgressStepThreshold`、`botProgressTimeThresholdMs`、`botProgressRemindStepInterval`、`botProgressRemindTimeIntervalMs`、`botStatusReplyThresholdMs`、`botStatusReplyIntervalMs`、`splitThinkingChain()`、`stripThinkingChain()`、`extractShortStatusReplies()`、`summarizeBotProgress()`、`buildProgressReminder()`、`evaluateProgressNote()`、`createProgressTracker()`）、记忆提取提示词与解析（`buildMemoryExtraction()`、`buildQqGroupMemoryExtraction()`、`parseMemoryExtraction()`，源码 `./src/memory.ts`）与记忆作用域 `memoryAccess()`、授权项 `permissionChoices`、转达消息格式化 `formatRelayMessage()` 及系统提示词与运行时上下文生成 `buildBotSystemPrompt()`、`buildBotRuntimeContext()`（含无主持群聊成员强门控 `[NO_REPLY]`、同伴名单 `GroupPeerEntry`、登录用户名 `userName` 宏替换及 `workbench`、`science` 状态门控） |
| `@coda/bot/workPrompt` | `./src/workPrompt.ts` | Work 内置 Agent 的静态系统提示词 `defaultSystemPrompt`（真相源位于 `./data/workPrompt.json`，TS 与 `crates/codaRuntime/build.rs` 双端共读） |
| `@coda/bot/operationSpecs` | `./src/operationSpecs.ts` | 纯应用操作元数据与参数声明 `appOperations`、`botModelConfigSchema` 等（静态 JSON 导出位于 `./data/appOperations.json`，供 `crates/codaRuntime/build.rs` 校验内嵌） |

## 职责与边界

- **内部依赖**：`./src/index.ts` 及 QuickJS 策略入口 `policyAdapter.js` 零外部依赖（默认卡/预设静态镜像位于 `./data/botCards.json`）；`./src/operationSpecs.ts` 依赖 `@coda/contracts/modelReasoning`、`@coda/tools-scaffold/runtime` 与 `zod`。
- **使用方**：
  - 客户端宿主（`crates/codaPluginHost` 的 `PolicyWorker` 经 `buildPolicy.rs` 调用 `coda-bundler` 在纯 Rust 编译期将白名单源码内嵌为 `botPolicy.js`，由 `crates/codaRuntime/src/policy` 在 QuickJS 中调用；`crates/codaRuntime/build.rs` 另读取校验 `./data/{botCards,workPrompt,appOperations}.json`）：执行发送者权限过滤、工具调用自动审查、开场白与系统提示词生成。修改本包后须重编上述 Rust crate（若改动默认卡/预设或操作声明，须同步更新 `./data/*.json`）。
  - 前端（`apps/desktop/web` 的 `src/components/bot/*`、`src/components/agent/toolMessage.vue`、`src/components/builtinTools/registry.ts`）：渲染授权卡选项、Bot 协作与工作台工具进度展示，并按 `builtinToolPlugins` 识别内置工具名。
- **明确不做**：
  - 不读写磁盘、不访问网络，也不导入任何 `apps/*` 模块。
  - 不直接维护 `~/.coda` 工作区、`cd-<uuid>` 专属目录、`bots.json` 登记文件、例行任务定时器或会话文件锁（由 `crates/codaRuntime` 负责）。
  - 不另建 Agent 运行时；会话执行由宿主复用内置 Agent 的 `run()` 并注入 `profile` 完成。
  - 不允许宿主或插件放宽 `toolsForSender()` 的发送者边界（只有主人能让 bot 用工具；QQ 等连接器里不是主人的发送者一个工具也拿不到，只能聊天）与 `reviewToolCall()` 的授权审查结论（权限模式只能由主人在页面上切换）。唯一的放行渠道是权限连接器：「需要授权」的结果带风险编码（`reviewCodes()`，`bash` 的编码来自 `shell.ts` 危险清单的 `shellDangerCodes()`），宿主在没有提问通道的 IM 主人回合与例行任务里经 `matchStandingGrant()` 按主人给的长期授权匹配（工具授权只看工具名；任务卡授权要求工具相同且编码是批准时的子集；`ungrantableRiskCodes` 里的 `connector.change`（改 IM 连接）与 `shell.opaque`（受保护路径核对不到的间接 shell 写法）永不匹配，只能逐次允许）。规则详见 [`docs/imConnectorDesign.md`](../../docs/imConnectorDesign.md) §5。

## 删除命令审查

`reviewToolCall()` 在所有权限模式下先检查危险删除目标，宿主经 `ReviewToolOptions.home` 传入实际主目录。根目录、用户主目录及整批个人资料目录的直接删除会被拒绝；带未知变量、命令替换或复杂表达式、不能静态确定目标的删除返回 `requireConfirmation: true`，完全访问模式同样须逐次确认，不能用主人意图复核或“本轮都允许”跳过。宿主没有提问通道时拒绝执行。

这是尽力进行的词法检查，不是操作系统沙箱，也不能证明任意脚本的安全性。正常工具文件访问仍由宿主执行路径授权。

## 回合污点审查

宿主在本回合读过远端终端或命令输出后经 `ReviewToolOptions.tainted` 告知审查，`reviewTaintedTurn()` 让污点安全名单以外的工具逐次返回 `requireConfirmation`（不提供「本轮都允许」）。完全访问模式下主人自己发起的回合不做这一步，照常直接放行；远程联调来信发起的回合由宿主额外传 `remoteOrigin`，完全访问也逐次确认。硬性禁止与删除确认排在污点审查之前，不受影响。

## 常用命令

在仓库根运行 `node packages/bot/exportBuiltinNames.ts` 同步工具、节点、扩展、技能和团队保留名，使用支持直接执行 TypeScript 的 Node。修改导出名或退役名时将 `data/builtinNames.json` 一起提交。此文件只描述名称占用，既不登记执行器也不授予能力。

```sh
bun run --cwd packages/bot typecheck
```

## 相关文档

- [AGENTS.md · Bot 本体](../../AGENTS.md#bot-本体详见-docsbotmodemd)
- [Coda 本体与模块入口（`docs/botMode.md`）](../../docs/botMode.md)

