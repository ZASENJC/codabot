# Coda 功能架构地图

从用户操作查实现。每行按排查顺序给出入口、相关模块和验证场景，链接相邻不一定代表直接调用。场景是验收建议，实际结果以对应提交记录为准。看系统边界用[项目全景](./projectMap.md)，找领域规范用[文档地图](./docMap.md)，追 Runtime 内部依赖用[依赖快照](./codaRuntimeDependencies.md)。

在已安装工作区依赖的仓库根目录运行以下命令，无需启动客户端。无参数列出功能，多词按交集查询。先用 `bun run map | rg -i harness` 筛标题，再用 `bun run map Harness 未发送草稿` 查入口。路径用正斜线。查 API 时把实例 ID 换成清单中的参数名，产品实际可用范围受编译开关及运行环境限制。

```sh
bun run map
bun run map "文档保存"
bun run map 上下文压缩
bun run map Excel 主题
bun run map 窗口 IPC
bun run map Codex 首条消息
bun run map 远程桌面
bun run map /api/docs/save
bun run map session/manager.rs
bun run map --routes /api/harness/acp
bun run map /api/harness/acp/sessions/:sessionId/prompt
bun run map --tools
bun run map --crates
bun run map --packages
bun run map --section docs/codaDocsCoreDesign.md 3.5
bun run map --section docs/codaRuntimeDependencies.md model
```

`--section 文档路径 [节号或标题]` 只读取仓库内的 Markdown。省略关键词列出一、二级标题。指定关键词时优先匹配完整标题，再按节号或关键词找标题。唯一命中二级及以下标题时显示正文和子节；命中多个或只有一级标题时仅列位置。支持行首带 `#` 的标题，会跳过围栏代码块里的标题示例。

没有 Bun 或尚未安装依赖时，用 `rg -n -F '文档保存' docs/featureMap.md`，再按命中文件查具体符号。查长文先用 `rg -n '^#{2,3} ' docs/codaDocsCoreDesign.md` 确定范围。

排查逻辑优先搜具体符号和目录，例如 `rg -n -F selectDisplay apps/desktop/web/src/components/remoteDesktop`。未知位置可先用 `rg -l -F -g "*.rs" -g "*.ts" -g "*.vue" 关键词 apps crates packages` 列文件，再查看命中行。跨语言调用、样式、字典、人设或清单变更仍需按实际范围补查，不能把筛选结果当作全仓结论。

## 如何选入口

```mermaid
flowchart TD
    UI["桌面 / 移动 / Web"] --> Client["Vue 页面和共享包"]
    Client -->|客户端请求| Dispatch["网关与原生分发"]
    Client -->|在线服务| Cloud["Lite / Workspace / News 等服务"]
    Dispatch --> Turn["回合与事件流"]
    Dispatch --> Service["产品路由"]
    Turn --> Kernel["模型与上下文"]
    Turn --> Tools["审批与工具执行"]
    Tools --> Docs["原生文档会话"]
    Service --> Docs
    Docs --> Worker["文档子进程与文件写回"]
    Service --> Product["Work / Science / Harness / News"]
    Service --> Remote["远控管理器与媒体进程"]
    Product -->|按产品同步| Cloud
```

- **保存问题**先区分普通文本 `PUT /api/workspaces/files/write`、原生文件 `/api/docs/save`、协作空间 `/api/workspace/docs/save` 和模型工具 `docEdit`。工具与原生页面共享会话，入口不同。
- **断线问题**先区分桌面接力、远程桌面、Harness 远程终端与 ACP 内核。相同的“重连”按钮可能对应不同进程。
- **入口找不到**时先看产品裁剪，再查[路由清单](../packages/contracts/frontendApi.json)、[原生注册表](../crates/codaRuntime/src/builtinTools/mod.rs)和[包目录](./readme.md)。路由清单仅覆盖登记的前端接口。目录查询按清单读取声明，不推断运行时是否已启用。

[宿主与产品](#宿主与产品) · [对话与内核](#对话与内核) · [工具与扩展](#工具与扩展) · [原生文档](#原生文档) · [Work 与协作](#work-与协作) · [Harness 编程](#harness-编程) · [Science 科研](#science-科研) · [远控与资讯](#远控与资讯) · [共享能力](#共享能力) · [云端与交付](#云端与交付)

## 宿主与产品

| 功能与检索词 | 排查入口 | 影响与验证 | 参考 |
| --- | --- | --- | --- |
| 桌面启动 Tauri DesktopHost | [`shell/src/main.rs`](../apps/desktop/shell/src/main.rs) → [`shell/src/lib.rs`](../apps/desktop/shell/src/lib.rs) → [`DesktopHost`](../crates/codaRuntime/src/desktop/mod.rs) → [`web/src/main.ts`](../apps/desktop/web/src/main.ts) | 壳装配宿主，WebView 挂载页面。冷启动后切换产品，核对首页与工作目录。 | [developerWhitepaper](./developerWhitepaper.md) |
| 原生请求与分发 NativeDispatch 路由 | [`lib/host.ts`](../apps/desktop/web/src/lib/host.ts) → [`codaCore/src/gateway.rs`](../crates/codaCore/src/gateway.rs) → [`ControlRoutes`](../crates/codaRuntime/src/routes/mod.rs) → [`NativeDispatch`](../crates/codaRuntime/src/dispatch.rs) | ControlRoutes 先匹配产品和管理接口。命中后由 Control 提供服务，未命中再交 NativeDispatch。 | [developerWhitepaper](./developerWhitepaper.md) |
| 产品裁剪 模块懒加载 Work Science Harness | [`lib/appProduct.ts`](../apps/desktop/web/src/lib/appProduct.ts) → [`lib/moduleBundleInstalled.ts`](../apps/desktop/web/src/lib/moduleBundleInstalled.ts) → [`lib/docEditorsSource.ts`](../apps/desktop/web/src/lib/docEditorsSource.ts) → [`web/vite.config.ts`](../apps/desktop/web/vite.config.ts) | 区分内置和安装模块。首次导入失败后重试，确认编辑器依赖可用。 | [moduleSplitDesign](./moduleSplitDesign.md) |
| 分屏 拖拽 独立窗口 | [`lib/moduleDrag.ts`](../apps/desktop/web/src/lib/moduleDrag.ts) → [`lib/moduleSplit.ts`](../apps/desktop/web/src/lib/moduleSplit.ts) → [`lib/moduleWindows.ts`](../apps/desktop/web/src/lib/moduleWindows.ts) → [`lib/windowHandoff.ts`](../apps/desktop/web/src/lib/windowHandoff.ts) | 从面板布局追到窗口交接，拖出再合回，检查会话和草稿。 | [moduleSplitDesign](./moduleSplitDesign.md) |
| 设置 个性化 | [`settings/index.vue`](../apps/desktop/web/src/components/settings/index.vue) → [`stores/settings.ts`](../apps/desktop/web/src/stores/settings.ts) → [`/api/settings/get`](../crates/codaRuntime/src/routes/settings/mod.rs) → [`settings/store.rs`](../crates/codaRuntime/src/routes/settings/store.rs) | 设置读写与页面选择分开定位，重开应用检查持久化。 | [developerWhitepaper](./developerWhitepaper.md) |
| Windows 窗口 IPC 标题栏 最大化 还原 关闭 | [`sendAction`](../apps/desktop/web/src/components/windowControls.vue) → [`winChrome.js`](../apps/desktop/shell/src/winChrome.js) → [`windowControl`](../apps/desktop/shell/src/winChrome.rs) → [`window.rs`](../apps/desktop/shell/src/window.rs) | 对照按钮动作与窗口状态。主窗关闭会隐藏到托盘，完整退出另查托盘菜单。 | [windowsQuitLingeringDesign](./windowsQuitLingeringDesign.md) |
| 桌面更新 升级 | [`components/desktopUpdateDialog.vue`](../apps/desktop/web/src/components/desktopUpdateDialog.vue) → [`stores/desktopUpdate.ts`](../apps/desktop/web/src/stores/desktopUpdate.ts) → [`/api/desktop/update/check`](../crates/codaRuntime/src/routes/update.rs) → [`shell/src/update.rs`](../apps/desktop/shell/src/update.rs) → [`codaCore/src/update.rs`](../crates/codaCore/src/update.rs) | 版本检查、下载、应用分阶段定位。只读排查先看检查结果及当前版本。 | [development](./development.md) |
| 移动端 Android 配对 手机接力 | [`components/mobileConnect.vue`](../apps/desktop/web/src/components/mobileConnect.vue) → [`/api/mobileLink/pair`](../crates/codaRuntime/src/routes/mobileLink/mod.rs) → [`turn/paired.rs`](../crates/codaRuntime/src/turn/paired.rs) → [`codaMobile/src/android.rs`](../crates/codaMobile/src/android.rs) → [`codaMobile/src/relay.rs`](../crates/codaMobile/src/relay.rs) | 桌面配对与手机宿主分端排查，核对断线重连后的设备状态。 | [mobileCodaDesign](./mobileCodaDesign.md) |
| 跨设备连接 桌面连接 远程执行 | [`/api/connection/connect`](../crates/codaRuntime/src/routes/connection/mod.rs) → [`connection/proxy.rs`](../crates/codaRuntime/src/routes/connection/proxy.rs) → [`routes/guard.rs`](../crates/codaRuntime/src/routes/guard.rs) | 先核对执行设备，再区分本机保留的请求与转给远端的请求。 | [crossDeviceHandoff](./crossDeviceHandoff.md) |
| 账号接力 默认开启 主工作区 relay | [`saveRelay`](../apps/desktop/web/src/components/settings/panels/deviceLink.vue) → [`loadCloudRelayConfig`](../crates/codaRuntime/src/routes/mobileLink/store.rs) → [`updateCloudRelayConfig`](../crates/codaRuntime/src/routes/mobileLink/runtime.rs) → [`RelayAgent`](../crates/codaCore/src/desktopAccount/relayAgent.rs) → [`relay/src/index.ts`](../apps/relay/src/index.ts) | 区分登录后的接力开关、主工作区设置和操作系统开机自启。先查保存值，再查实际连接。 | [crossDeviceHandoff](./crossDeviceHandoff.md) |
| 诊断日志 崩溃反馈 | [`/api/diagnostics/previousExit`](../crates/codaRuntime/src/routes/diagnostics.rs) → [`codaCore/src/diagnostics.rs`](../crates/codaCore/src/diagnostics.rs) → [`lib/feedback.ts`](../apps/desktop/web/src/lib/feedback.ts) → [`feedback/src/worker.ts`](../apps/feedback/src/worker.ts) | 本地日志与用户反馈分开存放。排查先看上次退出记录，无需发送反馈。 | [diagnosticLogDesign](./diagnosticLogDesign.md) |

## 对话与内核

| 功能与检索词 | 排查入口 | 影响与验证 | 参考 |
| --- | --- | --- | --- |
| Bot 授权卡 一次授权 设备恢复与停止 | [卡片](../apps/ios/app/conversation.swift) → [来源校验](../crates/codaRuntime/src/interactions.rs) | 对比普通读取和签名快照的权限 | [授权卡恢复](./botContinuity.md#授权卡恢复) |
| Bot 主机画布 接力工作台 | [桌面领取](../apps/desktop/web/src/lib/botWorkbench.ts) · [Work 独立窗口](../apps/desktop/web/src/lib/workWindowControl.ts) → [调用归属](../crates/codaRuntime/src/interactions.rs) → [后台页面](../apps/desktop/web/src/lib/modeRoute.ts) | 核对本机身份、授权有效性与回执 | [工作台操作](./botContinuity.md#工作台操作) |
| Bot 双向删除 记忆保留 | [桌面](../apps/desktop/web/src/components/bot/botRemoveDialog.vue) · [手机](../apps/ios/app/bot.swift) → [角色](../crates/codaRuntime/src/routes/bot/crud.rs) · [消息](../crates/codaRuntime/src/history/work/delete.rs) | 核对消息范围、侧滑确认与保留选项 | [双向删除](./botContinuity.md#双向删除) |
| Bot 登录完成状态与历史归属 | [本机认证](../crates/codaCore/src/desktopAccount.rs) → [轮询](../crates/codaRuntime/src/routes/account.rs) → [桌面](../apps/desktop/web/src/components/settings/panels/account.vue) · [手机](../apps/ios/app/settings.swift) | 区分等待浏览器和本机处理 | [登录处理](./botContinuity.md#登录处理) |
| Bot 存量对话 缺失附件 补传 | [列表候选](../crates/codaRuntime/src/desktop/reads/bots.rs) → [登记与缓存](../crates/codaRuntime/src/continuity/store.rs) → [修复](../crates/codaRuntime/src/continuity/merge.rs) | 核对旧会话、原件状态与接收端摘要 | [存量对话与附件](./botContinuity.md#存量对话与附件) |
| Bot 主工作机 离线 手动断开 重连 解绑 | [设备状态](../crates/codaRuntime/src/routes/connection/mod.rs) → [前台连接](../apps/ios/app/application.swift) → [绑定](../crates/codaRuntime/src/mobile/companion.rs) | 核对本机账号、绑定目标与主动断开记录 | [离线和手动断开](./botContinuity.md#离线和手动断开) |
| Bot 主工作机 对话合并 可信设备 | [手机](../apps/ios/app/botContinuity.swift) → [签名入口](../crates/codaRuntime/src/mobile/companion.rs) → [电脑](../crates/codaRuntime/src/routes/harnessRelay/bot.rs) → [合并](../crates/codaRuntime/src/continuity/merge.rs) | 账号归属、撤销、同一角色接续、离线增量和删除冲突 | [对话同步](./botContinuity.md) |
| Bot 外部内核 附件 图片 音频 文件 | [附件读取](../crates/codaRuntime/src/desktop/execution/localKernel/attachments.rs) → [ACP](../crates/codaHarness/src/acp/prompt.rs) / [Codex](../crates/codaHarness/src/codex/hub.rs) | 核对模型目录、音频转换、文件边界、回放与重发 | [输入矩阵](./botLocalKernelsDesign.md#附件输入) |
| Bot 原生模型 推理档位 澄清问题 | [输入栏](../apps/desktop/web/src/components/bot/kernelPicker.vue) · [iOS](../apps/ios/app/bot.swift) → [选项](../crates/codaRuntime/src/desktop/execution/localKernel/options.rs) → [提问](../crates/codaRuntime/src/desktop/execution/localKernel/questions.rs) | 实时目录校验、菜单作用域及取消 | [原生模型](./botLocalKernelsDesign.md#原生模型与对话) |
| Bot Harness 本机工程 分支 文件差异 | [工具与权限](../crates/codaRuntime/src/registry/operations/harness.rs) → [工程范围](../crates/codaRuntime/src/routes/harnessGit/project.rs) → [Git](../crates/codaRuntime/src/routes/harnessGit.rs) | 检查模块状态、工程登记、目标工作区与设备授权 | [本机工程](./botLocalKernelsDesign.md#harness-本机工程) |
| Bot 跨内核模块工具与 News | [目录](../crates/codaRuntime/src/tools/groups.rs) → [按需调用](../crates/codaRuntime/src/desktop/execution/localKernel/actions.rs) → [审批与执行](../crates/codaRuntime/src/driver/tools.rs) · [资讯](../crates/codaRuntime/src/registry/operations/news.rs) | 核对内核授权卡、绑定、来源、取消和未知回执 | [模块调用](./botLocalKernelsDesign.md#模块调用) |
| Bot 运行中切换内核 多窗口设置 | [菜单](../apps/desktop/web/src/components/bot/kernelPicker.vue) → [宿主核对](../crates/codaRuntime/src/routes/settings/mod.rs) | 按变化的角色检查回合与设备来源 | [单聊本地内核](./botLocalKernelsDesign.md) |
| Bot 外部内核 检测 CLI 撤回分享授权 | [输入栏](../apps/desktop/web/src/components/bot/kernelPicker.vue) → [本机入口](../crates/codaRuntime/src/routes/bot/kernelAccess.rs) → [分享决定](../crates/codaRuntime/src/bot/kernelAccess.rs) | 区分本机和接力设备，撤回受会话和授权版本保护 | [授权管理](./botLocalKernelsDesign.md#查看和撤回分享授权) |
| Bot 人设 宏 跨内核摘要 token 预算 | [人设优先级](../packages/bot/src/index.ts) → [线程身份](../crates/codaRuntime/src/desktop/execution/localKernel.rs) → [摘要与原话](../crates/codaRuntime/src/desktop/execution/localKernel/handoff.rs) | 核对原生线程恢复、前缀、离线来源与新增消息 | [上下文交接](./botLocalKernelsDesign.md#上下文交接) |
| Bot 单聊 切换内核 Codex agy 回忆 | [内核选择](../apps/desktop/web/src/components/bot/kernelPicker.vue) → [发送](../apps/desktop/web/src/components/agent/conversation.vue) → [交接](../crates/codaRuntime/src/desktop/execution/localKernel.rs) → [回忆](../crates/codaRuntime/src/desktop/recall.rs) | 本机或可信主工作机，检查线程、授权与统一历史 | [设计](./botLocalKernelsDesign.md) |
| Bot 开场建议 草稿 附件保护 | [推荐](../apps/desktop/web/src/components/agent/conversation/messageList.vue) → [草稿与发送](../apps/desktop/web/src/components/agent/conversation.vue) → [输入框](../apps/desktop/web/src/components/agent/conversation/messageInput.vue) | 对照已有草稿、快速发送和切换角色 | [Bot](./botMode.md) |
| Bot 当前对话 查找消息 附件名 内核筛选 | [桌面查找](../apps/desktop/web/src/components/bot/chatFind.vue) · [快捷键](../packages/contracts/src/appShortcuts.ts) · [iOS 查找](../apps/ios/app/chatFind.swift) | 仅查当前对话已加载的文字和文件名 | [对话内查找](./botMode.md#对话内查找) |
| Bot 对话历史 空白消息列表 定位与首屏 | [虚拟行](../apps/desktop/web/src/components/agent/conversation/messageList.vue) → [贴底和定位](../apps/desktop/web/src/components/agent/conversation/messageMotion.ts) | 核对首帧行高、媒体与视口位置 | [前端](./botMode.md#前端) |
| Bot 单聊 消息发送 流式回复 readAgentEvents | [`bot/botChat.vue`](../apps/desktop/web/src/components/bot/botChat.vue) → [`sendMessage`](../apps/desktop/web/src/components/agent/conversation.vue) → [`/api/bot`](../crates/codaRuntime/src/turn/mod.rs) → [`preflight`](../crates/codaRuntime/src/desktop/mod.rs) → [`agent/replyStream.ts`](../apps/desktop/web/src/components/agent/replyStream.ts) | POST 的响应按 NDJSON 逐条解析。切换会话后检查控制器归属，迟到回复应留在原会话。 | [botMode](./botMode.md) |
| 停止生成 切换会话 页面离开 detach | [`stopMessage`](../apps/desktop/web/src/components/agent/conversation.vue) → [`/api/bot`](../crates/codaRuntime/src/turn/mod.rs) → [`/api/agent`](../crates/codaRuntime/src/turn/mod.rs) → [`isStreamDetached`](../apps/desktop/web/src/components/agent/replyStream.ts) | Bot 通过显式请求停止。Work 和 Harness 区分手动停止与卸载页面断流，核对服务端回执。 | [corePluginBotArchitecture](./corePluginBotArchitecture.md) |
| 常驻订阅 GET 流复用 streamMux WebSocket | [`isMuxCandidate`](../apps/desktop/web/src/lib/streamMux.ts) → [`openMuxStream`](../apps/desktop/web/src/lib/streamMux.ts) → [`isAllowedMuxPath`](../crates/codaCore/src/gateway/streamMux.rs) | 只检查符合条件的同源只读 GET 订阅。先查路径和连接，再核对单条订阅的取消与恢复。 | [developerWhitepaper](./developerWhitepaper.md) |
| 群聊 多机器人 房间 | [`bot/groupRoomChat.vue`](../apps/desktop/web/src/components/bot/groupRoomChat.vue) → [`/api/bot/group/send`](../crates/codaRuntime/src/routes/bot/group.rs) → [`groupRoom/mod.rs`](../crates/codaRuntime/src/groupRoom/mod.rs) → [`desktop/groupMember.rs`](../crates/codaRuntime/src/desktop/groupMember.rs) → [`bot/groupRoomStream.ts`](../apps/desktop/web/src/components/bot/groupRoomStream.ts) | 成员执行和房间事件订阅分别定位。退出再进检查消息顺序与重复。 | [botGroupChatDesign](./botGroupChatDesign.md) |
| Agent 执行 停止 回合 | [`/api/agent`](../crates/codaRuntime/src/turn/mod.rs) → [`TurnExecution`](../crates/codaRuntime/src/turn/mod.rs) → [`run`](../crates/codaRuntime/src/desktop/execution.rs) → [`driver/mod.rs`](../crates/codaRuntime/src/driver/mod.rs) → [`codaKernel/src/run.rs`](../crates/codaKernel/src/run.rs) | 从回合准备进入驱动与模型执行，取消后检查流是否终止、输入是否恢复。 | [corePluginBotArchitecture](./corePluginBotArchitecture.md) |
| 会话目标 goal | [`bot/goalStatusBar.vue`](../apps/desktop/web/src/components/bot/goalStatusBar.vue) → [`/api/agent/goal`](../crates/codaRuntime/src/management/mod.rs) → [`desktop/goal.rs`](../crates/codaRuntime/src/desktop/goal.rs) → [`codaRuntime/src/goalState.rs`](../crates/codaRuntime/src/goalState.rs) | 按会话读取目标，切换会话后检查目标与状态是否一致。 | [sessionGoalDesign](./sessionGoalDesign.md) |
| 历史记录 分支 回退 fork rewind | [`/api/agent/fork`](../crates/codaRuntime/src/management/mod.rs) → [`/api/agent/rewind`](../crates/codaRuntime/src/management/mod.rs) → [`desktop/history.rs`](../crates/codaRuntime/src/desktop/history.rs) → [`History`](../crates/codaRuntime/src/history/mod.rs) → [`codaKernel/src/session.rs`](../crates/codaKernel/src/session.rs) | 定位会话分支与持久化。回退后核对当前分支、旧消息和重开结果。 | [memoryAndContext](./memoryAndContext.md) |
| 上下文压缩 摘要 compact token | [`context/request.rs`](../crates/codaRuntime/src/context/request.rs) → [`context/projection.rs`](../crates/codaRuntime/src/context/projection.rs) → [`compactPhase`](../crates/codaRuntime/src/context/compact.rs) → [`context/pruning.rs`](../crates/codaRuntime/src/context/pruning.rs) | 请求投影、摘要和裁剪各有入口。长对话检查工具调用与结果成对，结构化回执保持完整。 | [memoryAndContext](./memoryAndContext.md) |
| 长期记忆 搜索 向量 归档 | [`/api/settings/memory/archive`](../crates/codaRuntime/src/routes/settings/memory.rs) → [`memory/store.rs`](../crates/codaRuntime/src/memory/store.rs) → [`memory/search.rs`](../crates/codaRuntime/src/memory/search.rs) → [`memory/consolidate.rs`](../crates/codaRuntime/src/memory/consolidate.rs) | 区分长期库与临时库，归档后分别核对检索和注入内容。 | [tieredMemoryDesign](./tieredMemoryDesign.md) |
| 记忆提取 sidecar | [`memory/extraction.rs`](../crates/codaRuntime/src/memory/extraction.rs) → [`sidecar/mod.rs`](../crates/codaRuntime/src/memory/sidecar/mod.rs) → [`memory/ephemeral.rs`](../crates/codaRuntime/src/memory/ephemeral.rs) | 后台提取和临时记忆分开追踪。重启后检查同一段对话是否重复提取。 | [tieredMemoryDesign](./tieredMemoryDesign.md) |
| Coda 首页 思考强度 模型菜单 切档闪屏 | [`pickReasoning`](../apps/desktop/web/src/components/modelPopover.vue) → [`commitThinkingEffort`](../apps/desktop/web/src/components/agent/conversation/messageInput.vue) → [`saveModel`](../apps/desktop/web/src/components/agent/conversation/useConversationModel.ts) → [`/api/bot/model/save`](../crates/codaRuntime/src/routes/bot/crud.rs) → [`onModelSaved`](../apps/desktop/web/src/components/bot/botChat.vue) | 菜单和滑块分别从前两个入口进入同一保存队列。检查推荐项颜色、编辑焦点与目标模式，保存失败后应回到最近成功的配置。 | [botMode](./botMode.md) |
| 模型选择 自定义供应商 离线模型 | [`components/modelPopover.vue`](../apps/desktop/web/src/components/modelPopover.vue) → [`routes/providers.rs`](../crates/codaRuntime/src/routes/providers.rs) → [`codaCore/src/offlineProviders.rs`](../crates/codaCore/src/offlineProviders.rs) → [`model/mod.rs`](../crates/codaRuntime/src/model/mod.rs) | 核对模型标识与供应商绑定，切换会话确认模型选择恢复。 | [developerWhitepaper](./developerWhitepaper.md) |
| 模型请求 流式超时 Claude 思考预算 | [`lib/thinkingLevel.ts`](../apps/desktop/web/src/lib/thinkingLevel.ts) → [`context/estimate.rs`](../crates/codaRuntime/src/context/estimate.rs) → [`codaKernel/src/transport.rs`](../crates/codaKernel/src/transport.rs) → [`transport/budget.rs`](../crates/codaKernel/src/transport/budget.rs) | 估算输入和限制输出是两个阶段，核对不同推理模式的预算与空闲超时。 | [memoryAndContext](./memoryAndContext.md) |
| 用量 费用 账本 dailyUsage | [`bot/dailyUsage.vue`](../apps/desktop/web/src/components/bot/dailyUsage.vue) → [`/api/usage/daily`](../crates/codaRuntime/src/routes/usage.rs) → [`model/mod.rs`](../crates/codaRuntime/src/model/mod.rs) | 对照每日账本与会话回执，分别检查零价、未定价和重复回执。 | [productReliabilityPlan](./productReliabilityPlan.md) |

## 工具与扩展

| 功能与检索词 | 排查入口 | 影响与验证 | 参考 |
| --- | --- | --- | --- |
| 工具注册 调用 审批 权限 | [`registeredBuiltinTools`](../crates/codaRuntime/src/builtinTools/mod.rs) → [`registry/tools.rs`](../crates/codaRuntime/src/registry/tools.rs) → [`approval/mod.rs`](../crates/codaRuntime/src/approval/mod.rs) → [`driver/tools.rs`](../crates/codaRuntime/src/driver/tools.rs) | 核对编译开关、可见目录和审批结果。拒绝调用后确认没有执行副作用。 | [developerWhitepaper](./developerWhitepaper.md) |
| 文件工具 成对读取 双读 K1 glob grep | [`builtinTools/files.rs`](../crates/codaRuntime/src/builtinTools/files.rs) → [`can_read_pair`](../crates/codaRuntime/src/driver/tools.rs) → [`execute_read_pair`](../crates/codaRuntime/src/driver/tools.rs) → [`FileSearch`](../crates/codaRuntime/src/driver/native.rs) → [`codaKernel/src/media.rs`](../crates/codaKernel/src/media.rs) | 本机 Harness 顶层相邻 glob、grep 可并发。两次读取混合成功失败时核对结果顺序。 | [codaDecouplingPlan](./codaDecouplingPlan.md) |
| 自定义插件 v2 插件安装 | [`plugins/mod.rs`](../crates/codaRuntime/src/routes/plugins/mod.rs) → [`builtinTools/pluginBuilder.rs`](../crates/codaRuntime/src/builtinTools/pluginBuilder.rs) → [`codaPluginHost/src/module.rs`](../crates/codaPluginHost/src/module.rs) → [`codaPluginHost/src/worker.rs`](../crates/codaPluginHost/src/worker.rs) | 核对清单、加载与执行阶段，禁用后检查工具目录。 | [developerWhitepaper](./developerWhitepaper.md) |
| MCP 客户端 服务端 工具目录 | [`/api/mcp/servers/list`](../crates/codaRuntime/src/routes/mcp/servers.rs) → [`mcpClient/pool.rs`](../crates/codaRuntime/src/mcpClient/pool.rs) → [`mcpServer/mod.rs`](../crates/codaRuntime/src/mcpServer/mod.rs) → [`registry/mcpTarget.rs`](../crates/codaRuntime/src/registry/mcpTarget.rs) | 区分接入外部服务和对外暴露工具，核对各自连接与目录。 | [workspaceMcpGuide](./workspaceMcpGuide.md) |
| 浏览器 自动操作 人工接管 | [`builtinTools/browser.rs`](../crates/codaRuntime/src/builtinTools/browser.rs) → [`builtinTools/browserAgent.rs`](../crates/codaRuntime/src/builtinTools/browserAgent.rs) → [`/api/browser/handback`](../crates/codaRuntime/src/routes/browser.rs) → [`codaHost/src/browser.rs`](../crates/codaHost/src/browser.rs) | 浏览器任务和页面控制分别定位，人工接管后检查自动操作是否暂停。 | [browserUseDesign](./browserUseDesign.md) |
| QQ IM 邮箱 连接器 | [`builtinTools/qqOfficial.rs`](../crates/codaRuntime/src/builtinTools/qqOfficial.rs) → [`runInboundTurn`](../crates/codaRuntime/src/plugins/background/qqOfficial.rs) → [`builtinTools/mailbox.rs`](../crates/codaRuntime/src/builtinTools/mailbox.rs) → [`builtinTools/permissionConnector.rs`](../crates/codaRuntime/src/builtinTools/permissionConnector.rs) | 区分工具注册与后台消息，核对会话归属、重复投递及授权状态。 | [imConnectorDesign](./imConnectorDesign.md) |
| 技能 团队 子代理 | [`/api/skills/list`](../crates/codaRuntime/src/routes/skills/mod.rs) → [`registry/skills.rs`](../crates/codaRuntime/src/registry/skills.rs) → [`registry/teams.rs`](../crates/codaRuntime/src/registry/teams.rs) → [`desktop/children.rs`](../crates/codaRuntime/src/desktop/children.rs) | 从目录发现追到子任务状态。父会话切换后检查子任务归属，不据设计稿推断已开放功能。 | [corePluginBotArchitecture](./corePluginBotArchitecture.md) |
| 媒体生成 图片 视频 音频 音乐 | [`/api/ai/generate`](../crates/codaRuntime/src/routes/ai/generate.rs) → [`builtinTools/mediaGeneration.rs`](../crates/codaRuntime/src/builtinTools/mediaGeneration.rs) → [`music/mod.rs`](../crates/codaRuntime/src/routes/music/mod.rs) → [`media/musicCatalog.rs`](../crates/codaRuntime/src/media/musicCatalog.rs) | 模型入口和音乐目录分别排查，核对任务状态、取消和最终素材引用。 | [mediaCompatibilityLayer](./mediaCompatibilityLayer.md) |
| 转码 语音识别 FFmpeg ASR | [`builtinTools/ffmpeg.rs`](../crates/codaRuntime/src/builtinTools/ffmpeg.rs) → [`codaHost/src/ffmpeg.rs`](../crates/codaHost/src/ffmpeg.rs) → [`codaHost/src/asr.rs`](../crates/codaHost/src/asr.rs) → [`workbench/src/audioTranscription.ts`](../packages/workbench/src/audioTranscription.ts) | 检查输入媒体、转码或转录任务和前端结果。用短素材核对时长与字幕。 | [mediaCompatibilityLayer](./mediaCompatibilityLayer.md) |

## 原生文档

| 功能与检索词 | 排查入口 | 影响与验证 | 参考 |
| --- | --- | --- | --- |
| 文档打开 只读预览 缩略图 | [`fileNode/src/index.vue`](../packages/nodes/fileNode/src/index.vue) → [`lib/docHost.ts`](../apps/desktop/web/src/lib/docHost.ts) → [`docEditors/src/transport.ts`](../packages/docEditors/src/transport.ts) → [`/api/docs/open`](../crates/codaRuntime/src/routes/docs/mod.rs) → [`openWorkspaceFile`](../crates/codaDocs/src/session/manager.rs) | 文件节点和编辑器可能复用同一会话。对照预览与编辑引用，关闭缩略图不应关闭编辑器。 | [codaDocsCoreDesign](./codaDocsCoreDesign.md) |
| 文档保存 Word 保存 另存为 冲突 | [`docEditors/src/transport.ts`](../packages/docEditors/src/transport.ts) → [`/api/docs/save`](../crates/codaRuntime/src/routes/docs/mod.rs) → [`saveSession`](../crates/codaDocs/src/session/manager.rs) → [`saveStagedFileToWorkspace`](../crates/codaDocs/src/session/safeWrite.rs) → [`session/backup.rs`](../crates/codaDocs/src/session/backup.rs) | 从请求版本查到文件写入与原件备份。外部修改后保存应报告冲突，原文件内容不被覆盖。 | [codaDocsCoreDesign](./codaDocsCoreDesign.md) |
| 文档编辑 撤销 关闭 子进程 | [`/api/docs/patch`](../crates/codaRuntime/src/routes/docs/mod.rs) → [`session/opLog.rs`](../crates/codaDocs/src/session/opLog.rs) → [`sandbox/sessionWorker.rs`](../crates/codaDocs/src/sandbox/sessionWorker.rs) → [`/api/docs/close`](../crates/codaRuntime/src/routes/docs/mod.rs) → [`closeSessionRef`](../crates/codaDocs/src/session/manager.rs) | 检查版本、操作日志及预览引用。关闭最后一个编辑器前核对未保存提示。 | [codaDocsCoreDesign](./codaDocsCoreDesign.md) |
| AI 文档工具 docEdit docInspect docRead docRender docCreate docProposeChanges | [`executeDocEdit`](../crates/codaRuntime/src/builtinTools/documents.rs) → [`patchSession`](../crates/codaDocs/src/session/manager.rs) → [`saveSession`](../crates/codaDocs/src/session/manager.rs) | 工具直接调用会话管理器。只读预览下写回后重开，已有脏编辑时确认工具不会代为保存。 | [codaDocsDesign](./codaDocsDesign.md) |
| Word 正文 修订 DOCX | [`word/wordEditor.vue`](../packages/docEditors/src/word/wordEditor.vue) → [`word/docxReader.rs`](../crates/codaDocs/src/word/docxReader.rs) → [`buildDocxPatchPlan`](../crates/codaDocs/src/word/docxPatcher.rs) → [`word/trackChanges.rs`](../crates/codaDocs/src/word/trackChanges.rs) | 区分读取、修改与修订记录，插入段落并重开检查结构和样式。 | [codaDocsWordDesign](./codaDocsWordDesign.md) |
| Excel 主题 深色 暗色 对比度 网格重绘 只读预览 | [`excelEditor.vue`](../packages/docEditors/src/excel/excelEditor.vue) → [`excelViewer.vue`](../packages/docEditors/src/viewer/excel/excelViewer.vue) → [`GridCanvasRenderer`](../packages/docEditors/src/excel/gridCanvas.ts) → [`readableOnDark`](../packages/docEditors/src/excel/gridCanvas.ts) | 切换主题后先不点击单元格，核对无填充正文和显式填充表头。检查原文件内容是否保持不变。 | [codaDocsExcelDesign](./codaDocsExcelDesign.md) |
| Excel 单元格 公式 XLSX CSV | [`excel/excelEditor.vue`](../packages/docEditors/src/excel/excelEditor.vue) → [`excel/grid.rs`](../crates/codaDocs/src/excel/grid.rs) → [`patchWorkbookBytes`](../crates/codaDocs/src/excel/xlsxPatcher.rs) → [`excel/csv.rs`](../crates/codaDocs/src/excel/csv.rs) | 核对工作表和地址，修改单元格后重开并检查相邻公式。 | [codaDocsExcelDesign](./codaDocsExcelDesign.md) |
| PDF 阅读 批注 表单 增量保存 | [`pdf/pdfEditor.vue`](../packages/docEditors/src/pdf/pdfEditor.vue) → [`/api/docs/tile`](../crates/codaRuntime/src/routes/docs/mod.rs) → [`pdf/annot.rs`](../crates/codaDocs/src/pdf/annot.rs) → [`loadLopdfForIncremental`](../crates/codaDocs/src/pdf/incremental.rs) | 瓦片显示与文件写入分别排查。对照页面缩放、批注位置和重开结果。 | [codaDocsPdfDesign](./codaDocsPdfDesign.md) |
| PPT 幻灯片 渲染 PPTX | [`ppt/pptEditor.vue`](../packages/docEditors/src/ppt/pptEditor.vue) → [`parsePresentationShell`](../crates/codaDocs/src/ppt/pptxReader.rs) → [`ppt/pptxRender.rs`](../crates/codaDocs/src/ppt/pptxRender.rs) → [`ppt/pptxPatcher.rs`](../crates/codaDocs/src/ppt/pptxPatcher.rs) | 按解析、呈现、写回定位，重开后比对页序、文字与形状。 | [codaDocsPptDesign](./codaDocsPptDesign.md) |

## Work 与协作

| 功能与检索词 | 排查入口 | 影响与验证 | 参考 |
| --- | --- | --- | --- |
| Work 工作台 画布 节点 | [`stores/workspace.ts`](../apps/desktop/web/src/stores/workspace.ts) → [`workbench/src/index.ts`](../packages/workbench/src/index.ts) → [`workbench/src/canvasShortcuts.ts`](../packages/workbench/src/canvasShortcuts.ts) → [`builtinTools/canvas.rs`](../crates/codaRuntime/src/builtinTools/canvas.rs) → [`/api/agent/canvasResult`](../crates/codaRuntime/src/management/mod.rs) | 区分页面快捷键和模型画布操作。切换工程后核对节点与回执归属。 | [developerWhitepaper](./developerWhitepaper.md) |
| Work 本地文本保存 自动保存 版本冲突 | [`flushSave`](../packages/workbench/src/workspace/panels/document/documentSession.ts) → [`writeTextSnapshot`](../apps/desktop/web/src/lib/workspaceFiles.ts) → [`/api/workspaces/files/write`](../crates/codaRuntime/src/routes/files/workspaceFiles.rs) → [`write`](../crates/codaRuntime/src/routes/files/workspaceFiles.rs) | 普通文本按快照版本和编码写回，核对外部改动时的 ESTALE。画布文本节点由节点租约处理。 | [moduleBoundaries](./moduleBoundaries.md) |
| 工作区 工程库 文件导入 | [`lib/workspaceFiles.ts`](../apps/desktop/web/src/lib/workspaceFiles.ts) → [`/api/workspaces/files/importLocal`](../crates/codaRuntime/src/routes/files/importLocal.rs) → [`/api/workspaces/files/library/list`](../crates/codaRuntime/src/routes/files/library.rs) → [`codaWork/src/projects.rs`](../crates/codaWork/src/projects.rs) | 工程文件与库条目分别核对，重新打开后检查相对路径和引用。 | [workWorkspaceDesign](./workWorkspaceDesign.md) |
| 协作空间 本地 在线 存储 | [`collab/api.ts`](../packages/workbench/src/collab/api.ts) → [`/api/workspace/openLocal`](../crates/codaRuntime/src/routes/workspaceCollab/spaces.rs) → [`codaWork/src/localStore.rs`](../crates/codaWork/src/localStore.rs) → [`codaWork/src/remoteClient.rs`](../crates/codaWork/src/remoteClient.rs) → [`workspace/src/worker.ts`](../apps/workspace/src/worker.ts) | 先判断空间来源，再选本地存储或远程客户端。切换空间后核对列表归属。 | [workWorkspaceDesign](./workWorkspaceDesign.md) |
| 协作文档保存 版本冲突 | [`collab/docEditorView.vue`](../packages/workbench/src/collab/docEditorView.vue) → [`/api/workspace/docs/save`](../crates/codaRuntime/src/routes/workspaceCollab/docs.rs) → [`/api/workspace/docs/revisions`](../crates/codaRuntime/src/routes/workspaceCollab/docs.rs) → [`collab/docConflictModal.vue`](../packages/workbench/src/collab/docConflictModal.vue) | 协作文档独立于 Office 会话。两端修改同一版时核对冲突提示和历史版本。 | [workWorkspaceDesign](./workWorkspaceDesign.md) |
| 知识库 待办 问卷 Notion 导入 | [`/api/workspace/kb/search`](../crates/codaRuntime/src/routes/workspaceCollab/kbTodos.rs) → [`/api/workspace/todos/list`](../crates/codaRuntime/src/routes/workspaceCollab/kbTodos.rs) → [`/api/workspace/surveys/list`](../crates/codaRuntime/src/routes/workspaceCollab/surveys.rs) → [`/api/workspace/notion/import`](../crates/codaRuntime/src/routes/workspaceCollab/notion.rs) | 列表、提案与批量导入按空间隔离。取消导入后检查已落库条目。 | [workWorkspaceDesign](./workWorkspaceDesign.md) |
| 协作工具包 Workspace MCP | [`builtinTools/workspace.rs`](../crates/codaRuntime/src/builtinTools/workspace.rs) → [`codaWork/src/toolCatalog.rs`](../crates/codaWork/src/toolCatalog.rs) → [`/api/workspace/toolkit/events`](../crates/codaRuntime/src/routes/workspaceCollab/toolkit.rs) → [`workspace/src/mcp.ts`](../apps/workspace/src/mcp.ts) | 本机工具目录与云端入口分开，核对工具可见范围和审批事件。 | [workWorkspaceToolkitDesign](./workWorkspaceToolkitDesign.md) |

## Harness 编程

| 功能与检索词 | 排查入口 | 影响与验证 | 参考 |
| --- | --- | --- | --- |
| Harness 工程与会话 会话指令 | [`stores/harnessWorkspace.ts`](../apps/desktop/web/src/stores/harnessWorkspace.ts) → [`harness/src/harnessPage.vue`](../packages/harness/src/harnessPage.vue) → [`harness/src/useProjectNavigation.ts`](../packages/harness/src/useProjectNavigation.ts) → [`harness/src/useSessionActions.ts`](../packages/harness/src/useSessionActions.ts) → [`harness/src/slashActions.ts`](../packages/harness/src/slashActions.ts) | 切换工程或归档会话后核对当前会话、侧栏和指令目标。 | [harnessSlashCommandsDesign](./harnessSlashCommandsDesign.md) |
| Harness 未发送草稿 输入恢复 切换会话 | [`agent/conversation.vue`](../apps/desktop/web/src/components/agent/conversation.vue) → [`keepDraft`](../apps/desktop/web/src/components/agent/conversation/draftMemory.ts) → [`takeDraft`](../apps/desktop/web/src/components/agent/conversation/draftMemory.ts) → [`keepAcpDraft`](../packages/harness/src/acp/acpDrafts.ts) | 内置与 ACP 是两套内存草稿。按工程和会话验证切走再返回，进程重启不恢复未发送文字。 | [harnessAcpDesign](./harnessAcpDesign.md) |
| Harness 内核切换 会话选择 | [`selectKernel`](../packages/harness/src/harnessPage.vue) → [`selectSession`](../packages/harness/src/harnessPage.vue) → [`harness/src/useProjectNavigation.ts`](../packages/harness/src/useProjectNavigation.ts) | 分别核对新对话和已有历史的内核归属。跨工程切换时检查最新选择与加载结果是否一致。 | [harnessCodexDesign](./harnessCodexDesign.md) |
| ACP 连接 重连 提示词 AcpHub | [`acp/acpSession.ts`](../packages/harness/src/acp/acpSession.ts) → [`acp/acpApi.ts`](../packages/harness/src/acp/acpApi.ts) → [`/api/harness/acp/sessions/:sessionId/prompt`](../crates/codaRuntime/src/routes/harnessAcp/mod.rs) → [`AcpHub`](../crates/codaHarness/src/acp/hub.rs) → [`ensureSessionReady`](../crates/codaHarness/src/acp/hub.rs) → [`acp/live.rs`](../crates/codaHarness/src/acp/live.rs) | 核对内核、工作目录、会话 ID 与事件流。断线续接后确认旧流不再覆盖新状态。 | [harnessAcpDesign](./harnessAcpDesign.md) |
| 模型目录刷新 ACP dsh Codex | [`/api/harness/acp/sessions/:sessionId/models/refresh`](../crates/codaRuntime/src/routes/harnessAcp/mod.rs) → [`refreshModels`](../crates/codaHarness/src/acp/mod.rs) → [`acp/hub.rs`](../crates/codaHarness/src/acp/hub.rs) → [`codex/hub.rs`](../crates/codaHarness/src/codex/hub.rs) | 按 vendor 区分后端。dsh 和本机 Codex 分别刷新目录，agy 不支持该操作。 | [harnessDshDesign](./harnessDshDesign.md) |
| 外部内核 agy Antigravity dsh DeepSeek | [`acp/acpLive.ts`](../packages/harness/src/acp/acpLive.ts) → [`harnessAcp/kernels.rs`](../crates/codaRuntime/src/routes/harnessAcp/kernels.rs) → [`acp/agy.rs`](../crates/codaHarness/src/acp/agy.rs) → [`acp/dsh.rs`](../crates/codaHarness/src/acp/dsh.rs) | 按供应商分支检查内核状态、模型列表与会话恢复。 | [harnessDshDesign](./harnessDshDesign.md) |
| Codex 本地内核 app-server | [`acp/acpConversation.vue`](../packages/harness/src/acp/acpConversation.vue) → [`codex/host.rs`](../crates/codaHarness/src/codex/host.rs) → [`openSession`](../crates/codaHarness/src/codex/hub.rs) → [`codex/mapper.rs`](../crates/codaHarness/src/codex/mapper.rs) | 从进程、会话到事件映射定位，恢复旧线程后核对消息顺序。 | [harnessCodexDesign](./harnessCodexDesign.md) |
| Git 状态 差异 分支 | [`harness/src/gitApi.ts`](../packages/harness/src/gitApi.ts) → [`/api/harness/git/status`](../crates/codaRuntime/src/routes/harnessGit.rs) → [`/api/harness/git/diff`](../crates/codaRuntime/src/routes/harnessGit.rs) → [`remote/gitApi.rs`](../crates/codaHarness/src/remote/gitApi.rs) | 先分本地仓库和远端主机，核对当前工程、分支与工作区差异。 | [harnessRemoteDesign](./harnessRemoteDesign.md) |
| 本机 Codex 会话操作 目标管理 | [`acp/acpApi.ts`](../packages/harness/src/acp/acpApi.ts) → [`/api/harness/acp/sessions/:sessionId/codex`](../crates/codaRuntime/src/routes/harnessAcp/mod.rs) → [`action`](../crates/codaHarness/src/codex/hub/actions.rs) | 核对本机会话与目标状态。远程终端输入另走 compose。 | [harnessCodexDesign](./harnessCodexDesign.md) |
| 远程 Codex 首条消息 续接 | [`cc/ccConversation.vue`](../packages/harness/src/cc/ccConversation.vue) → [`validTarget`](../packages/harness/src/cc/ccSession.ts) → [`/api/harness/remote/terminals/:terminalId/compose`](../crates/codaRuntime/src/routes/harnessRemote/mod.rs) → [`compose`](../crates/codaHarness/src/remote/sendPipeline.rs) | 首发与上传结束后检查原会话、终端和真实线程号的绑定，切换时不能误发。 | [harnessTermViewDesign](./harnessTermViewDesign.md) |
| 远程终端 SSH VPS | [`harness/src/useSessionTerminals.ts`](../packages/harness/src/useSessionTerminals.ts) → [`/api/harness/remote/terminals`](../crates/codaRuntime/src/routes/harnessRemote/mod.rs) → [`remote/hubTerminals.rs`](../crates/codaHarness/src/remote/hubTerminals.rs) → [`remote/terminal.rs`](../crates/codaHarness/src/remote/terminal.rs) | 确认远端终端与会话绑定。断开再连接，检查历史、尺寸与当前终端。 | [harnessTermViewDesign](./harnessTermViewDesign.md) |
| 远程同步 镜像 联调 | [`/api/harness/remote/sync/preflight`](../crates/codaRuntime/src/routes/harnessRemote/mod.rs) → [`remote/hubSync.rs`](../crates/codaHarness/src/remote/hubSync.rs) → [`/api/harness/remote/link`](../crates/codaRuntime/src/routes/harnessRemote/mod.rs) → [`remote/linkApi.rs`](../crates/codaHarness/src/remote/linkApi.rs) | 文件同步与联调请求分开定位。核对冲突暂停、恢复及目标工作目录。 | [harnessRemoteLinkDesign](./harnessRemoteLinkDesign.md) |
| 远程工具包 远端 Agent | [`builtinTools/harnessRemote.rs`](../crates/codaRuntime/src/builtinTools/harnessRemote.rs) → [`harnessRemote/toolkit.rs`](../crates/codaRuntime/src/routes/harnessRemote/toolkit.rs) → [`remote/toolkit.rs`](../crates/codaHarness/src/remote/toolkit.rs) → [`agent/src/main.rs`](../crates/codaHarness/agent/src/main.rs) | 区分宿主工具和可选远端助手。检查授权范围与当前主机一致。 | [harnessRemoteToolkitDesign](./harnessRemoteToolkitDesign.md) |

## Science 科研

| 功能与检索词 | 排查入口 | 影响与验证 | 参考 |
| --- | --- | --- | --- |
| Science 论文工程 对话 | [`science/src/scienceApp.vue`](../packages/science/src/scienceApp.vue) → [`science/src/api.ts`](../packages/science/src/api.ts) → [`/api/science/projects/open`](../crates/codaRuntime/src/routes/science/projects.rs) → [`/api/science/chat/stream`](../crates/codaRuntime/src/routes/science/chat.rs) → [`codaScience/src/workspace.rs`](../crates/codaScience/src/workspace.rs) | 核对论文工程、会话上下文及流式响应，重开后检查当前项目。 | [scienceDesign](./scienceDesign.md) |
| 文献检索 Zotero 导入 | [`/api/science/literature/search`](../crates/codaRuntime/src/routes/science/literature.rs) → [`codaScience/src/paperIndex.rs`](../crates/codaScience/src/paperIndex.rs) → [`/api/science/zotero/sync`](../crates/codaRuntime/src/routes/science/zotero.rs) → [`codaScience/src/zotero.rs`](../crates/codaScience/src/zotero.rs) | 区分本地索引和外部文献库，重复同步检查引用与去重。 | [scienceDesign](./scienceDesign.md) |
| OCR 识别 审校 | [`/api/science/ocrWorkflow/run`](../crates/codaRuntime/src/routes/science/ocrWorkflow.rs) → [`codaScience/src/ocrWorkflow.rs`](../crates/codaScience/src/ocrWorkflow.rs) → [`codaScience/src/ocr.rs`](../crates/codaScience/src/ocr.rs) → [`/api/science/ocrWorkflow/apply`](../crates/codaRuntime/src/routes/science/ocrWorkflow.rs) | 识别与应用结果是两个阶段，取消后核对原稿未被替换。 | [scienceDesign](./scienceDesign.md) |
| 圆桌讨论 多模型研讨 | [`/api/science/roundtable/start`](../crates/codaRuntime/src/routes/science/roundtable.rs) → [`codaScience/src/roundtable.rs`](../crates/codaScience/src/roundtable.rs) → [`/api/science/roundtable/stop`](../crates/codaRuntime/src/routes/science/roundtable.rs) | 检查参与模型、发言顺序和终止状态，重开后核对记录。 | [scienceDesign](./scienceDesign.md) |
| 论文写作 稿件导出 DOCX 论文修订 | [`/api/science/manuscript/export`](../crates/codaRuntime/src/routes/science/manuscript.rs) → [`exportDoc`](../crates/codaRuntime/src/routes/science/manuscript.rs) → [`exportManuscriptDocument`](../crates/codaScience/src/manuscriptFormat.rs) | 先查导出的稿件版本与修订，再查目标文件格式。这里处理 Science 论文，不走 Work 文档会话的原地保存。 | [scienceDesign](./scienceDesign.md) |
| 科研绘图 图表重跑 | [`/api/science/figures/rerun`](../crates/codaRuntime/src/routes/science/figures.rs) → [`codaScience/src/figures.rs`](../crates/codaScience/src/figures.rs) | 检查图表任务与论文工程、产物版本的对应关系。 | [scienceDesign](./scienceDesign.md) |

## 远控与资讯

| 功能与检索词 | 排查入口 | 影响与验证 | 参考 |
| --- | --- | --- | --- |
| 远程桌面 远控 会话建立 主机 | [`remoteDesktop/remoteDesktopApi.ts`](../apps/desktop/web/src/components/remoteDesktop/remoteDesktopApi.ts) → [`/api/remoteDesktop/sessions`](../crates/codaRuntime/src/routes/remoteDesktop.rs) → [`remoteDesktop/manager.rs`](../crates/codaRuntime/src/remoteDesktop/manager.rs) → [`remoteDesktop/workerClient.rs`](../crates/codaRuntime/src/remoteDesktop/workerClient.rs) | 先判断会话是否建立，再排查媒体进程。断线后检查会话回收。 | [remoteDesktopDesign](./remoteDesktopDesign.md) |
| 屏幕共享 WebRTC 画质 多显示器 | [`remoteDesktop/remoteDesktopViewer.vue`](../apps/desktop/web/src/components/remoteDesktop/remoteDesktopViewer.vue) → [`codaRemoteDesktop/src/worker.rs`](../crates/codaRemoteDesktop/src/worker.rs) → [`codaRemoteDesktop/src/webrtc.rs`](../crates/codaRemoteDesktop/src/webrtc.rs) → [`codaRemoteDesktop/src/quality.rs`](../crates/codaRemoteDesktop/src/quality.rs) → [`codaRemoteDesktop/src/resolution.rs`](../crates/codaRemoteDesktop/src/resolution.rs) | 分别检查显示器选择、分辨率和媒体质量，切屏后核对画面比例。 | [remoteDesktopMediaDesign](./remoteDesktopMediaDesign.md) |
| 远控输入 鼠标 键盘 指针 | [`remoteDesktop/remoteInput.ts`](../apps/desktop/web/src/components/remoteDesktop/remoteInput.ts) → [`remoteDesktop/remoteCursor.ts`](../apps/desktop/web/src/components/remoteDesktop/remoteCursor.ts) → [`codaRemoteDesktop/src/cursor.rs`](../crates/codaRemoteDesktop/src/cursor.rs) | 检查查看与控制模式，切换缩放后核对指针位置与本机接管。 | [remoteDesktopDesign](./remoteDesktopDesign.md) |
| News 伴随抽屉 换边 未读 | [`newsDrawerPreferences.ts`](../apps/desktop/web/src/lib/newsDrawerPreferences.ts) → [`probeUnread`](../apps/desktop/web/src/components/news/newsDrawerHost.vue) → [`syncHostUnread`](../packages/news/src/store.ts) | 拖动换边后核对位置。模块首次回报未读状态后，宿主应停止探测。 | [newsDesign](./newsDesign.md) |
| News 新闻 快讯 阅读 | [`news/src/store.ts`](../packages/news/src/store.ts) → [`news/src/api.ts`](../packages/news/src/api.ts) → [`/api/news/feed`](../crates/codaRuntime/src/routes/news/mod.rs) → [`codaNews/src/db.rs`](../crates/codaNews/src/db.rs) → [`codaNews/src/reader.rs`](../crates/codaNews/src/reader.rs) | 先对照本地列表与正文，再看同步。离线重开核对缓存内容。 | [newsDesign](./newsDesign.md) |
| 官方信源 推送 早晚报 | [`news/src/worker.ts`](../apps/news/src/worker.ts) → [`news/src/ingestWorkflow.ts`](../apps/news/src/ingestWorkflow.ts) → [`news/src/edition.ts`](../apps/news/src/edition.ts) → [`codaNews/src/cloudSync.rs`](../crates/codaNews/src/cloudSync.rs) → [`/api/news/editions/latest`](../crates/codaRuntime/src/routes/news/mod.rs) | 云端采集、成报与客户端同步分层，核对同一日期和版本的内容。 | [newsOfficialFeedDesign](./newsOfficialFeedDesign.md) |

## 共享能力

| 功能与检索词 | 排查入口 | 影响与验证 | 参考 |
| --- | --- | --- | --- |
| 账号 登录 同步 | [`components/webLogin.vue`](../apps/desktop/web/src/components/webLogin.vue) → [`/api/desktop/account/start`](../crates/codaRuntime/src/routes/account.rs) → [`start`](../crates/codaCore/src/desktopAccount.rs) → [`codaCore/src/oidc.rs`](../crates/codaCore/src/oidc.rs) | 区分页面登录与桌面账号状态，重开后核对显示身份和同步目标。 | [crossDeviceHandoff](./crossDeviceHandoff.md) |
| 多语言 i18n 本地化 | [`lib/i18n.ts`](../apps/desktop/web/src/lib/i18n.ts) → [`i18n/src/index.ts`](../packages/i18n/src/index.ts) → [`desktop/locale.rs`](../crates/codaRuntime/src/desktop/locale.rs) | 页面文案和宿主消息分别检查，切换语言后核对已打开窗口。 | [designSystem](./designSystem.md) |
| 设计系统 主题 动效 | [`tokens/src/index.ts`](../packages/tokens/src/index.ts) → [`lib/reducedMotion.ts`](../apps/desktop/web/src/lib/reducedMotion.ts) → [`web/src/App.vue`](../apps/desktop/web/src/App.vue) | 先看共享变量与减少动效设置，切换主题后检查弹窗与主页面。 | [designSystem](./designSystem.md) |
| 原生 iOS 数据容器 覆盖安装 会话恢复 | [启动](../apps/ios/app/transport.swift) → [手机宿主](../crates/codaRuntime/src/mobile/mod.rs) → [容器迁移](../crates/codaRuntime/src/history/ios.rs) | 核对当前规范路径、旧容器身份与会话正文 | [会话恢复](./iosNativeDesign.md#43-覆盖安装后的会话恢复) |
| 原生 iOS 触控反馈 触觉 振动 | [窗口](../apps/ios/app/application.swift) · [反馈器](../apps/ios/app/touchFeedback.swift) · [通用操作](../apps/ios/app/controls.swift) | 核对手势、提交和结果的触感时机，避免被动刷新反复触发 | [原生界面](./designSystem.md#133-原生-ios-与-ipados) |
| 原生 iOS 一级右滑 右划返回 会话侧栏 卡片 抽屉 | [会话列表](../apps/ios/app/bot.swift) · [卡片](../apps/ios/app/sessionCards.swift) · [侧栏转场](../apps/ios/app/sessionSidebar.swift) · [导航返回](../apps/ios/app/controls.swift) · [宽屏分栏](../apps/ios/app/application.swift) | 检查一级右划展开、二级返回、手势取消和当前会话草稿 | [原生导航](./iosNativeDesign.md#51-导航) |
| 原生 iOS 应用图标 透明模式 Logo | [分层图标](../apps/ios/app/appIcon.icon/icon.json) · [品牌图形](../brand/logo/mark/logoMark.svg) | 核对默认、深色、透明浅色和透明深色中的明暗关系 | [原生界面](./designSystem.md#133-原生-ios-与-ipados) |
| 原生 iOS 底栏 图标 胶囊 模块菜单 | [导航与模块切换](../apps/ios/app/application.swift) · [底栏](../apps/ios/app/moduleDock.swift) | 检查当前页面、未固定模块入口、横滑取消与编辑排序 | [原生界面](./designSystem.md#133-原生-ios-与-ipados) |
| 原生 iOS Bot 原声 录音 试听 WAV | [附件菜单](../apps/ios/app/attachments.swift) → [录制与试听](../apps/ios/app/voiceClip.swift) → [当前草稿](../apps/ios/app/bot.swift) | 核对电脑单聊、音频能力、录音权限和当前角色 | [原声录制](./iosNativeDesign.md#录制原声) |
| 原生 iOS Bot 头像 模型选择 授权卡 附件预览 语音 | [Bot](../apps/ios/app/bot.swift) → [头像](../apps/ios/app/botPortraits.swift) / [会话与授权](../apps/ios/app/conversation.swift) / [模型菜单](../apps/ios/app/modelMenu.swift) / [系统选择器](../apps/ios/app/attachments.swift) / [草稿附件](../apps/ios/app/attachmentStrip.swift) | 核对键盘与菜单位置、同名文件、预览移除和切换会话后的草稿与授权卡归属。 | [原生界面](./designSystem.md#133-原生-ios-与-ipados) |
| 原生 iOS 单行输入框 模型 Logo 长按语音 | [输入栏](../apps/ios/app/conversation.swift) · [图标](../apps/ios/app/modelIcon.swift) · [别名](../packages/modelIcons/src/modelAliases.json) · [语音手势](../apps/ios/app/bot.swift) · [辉光](../apps/ios/app/composerLight.swift) | 核对模型与群聊入口、录音结束和草稿 | [原生界面](./designSystem.md#133-原生-ios-与-ipados) |
| 原生 iOS 对话 Markdown 表格 代码块 复制 | [对话](../apps/ios/app/conversation.swift) → [语义解析](../apps/ios/app/messageMarkdown.swift) → [气泡排版](../apps/ios/app/markdownBody.swift) | 核对历史和流式消息、原文复制与块内横滑 | [消息正文与复制](./iosNativeDesign.md#消息正文与复制) |
| 原生 iOS 构建 | [原生工程](../apps/ios/readme.md) → [Rust 桥](../apps/ios/src/lib.rs) → [本地构建](../apps/ios/src/bin/iosRelease.rs) | 分开核对模拟器本地签名和真机目标的签名导出。 | [原生 iOS](./iosNativeDesign.md) |
| Android 与兼容移动构建 | [`scripts/build.ts`](../apps/desktop/mobile/scripts/build.ts) → [`shell/src/mobile.rs`](../apps/desktop/shell/src/mobile.rs) → [`codaMobile/src/lib.rs`](../crates/codaMobile/src/lib.rs) | 按平台区分打包脚本与运行时桥，核对产物目标和入口。 | [mobileCodaDesign](./mobileCodaDesign.md) |
| 文件扩展 节点 团队模板 | [`ext/readme.md`](../packages/ext/readme.md) → [`nodes/readme.md`](../packages/nodes/readme.md) → [`teams/readme.md`](../packages/teams/readme.md) → [`plugins/mod.rs`](../crates/codaRuntime/src/routes/plugins/mod.rs) | 从各类包清单定位注册入口。核对扩展名、节点类型或团队标识是否可见。 | [developerWhitepaper](./developerWhitepaper.md) |

## 云端与交付

| 功能与检索词 | 排查入口 | 影响与验证 | 参考 |
| --- | --- | --- | --- |
| 网站 Web Lite 云端服务 | [`site/src/index.html`](../apps/site/src/index.html) → [`server/src/index.ts`](../apps/lite/server/src/index.ts) → [`lib/cloudClient.ts`](../apps/desktop/web/src/lib/cloudClient.ts) | 官网、在线服务和客户端请求分属不同入口，先确认运行环境与可用产品。 | [cloudRuntime](./cloudRuntime.md) |
| 匿名统计 遥测 | [`lib/anonymousData.ts`](../apps/desktop/web/src/lib/anonymousData.ts) → [`telemetry/src/worker.ts`](../apps/telemetry/src/worker.ts) → [`telemetry/src/stats.ts`](../apps/telemetry/src/stats.ts) | 区分客户端采集与汇总，先核对用户开关和数据范围。 | [cloudRuntime](./cloudRuntime.md) |
| 跨语言契约 API 清单 | [`contracts/src/apiInventory.ts`](../packages/contracts/src/apiInventory.ts) → [`contracts/frontendApi.json`](../packages/contracts/frontendApi.json) → [`scripts/validateApiInventory.ts`](../packages/contracts/scripts/validateApiInventory.ts) → [`codaContracts/src/lib.rs`](../crates/codaContracts/src/lib.rs) | 根据路径与方法找实现，契约调整后核对清单和事件类型。 | [developerWhitepaper](./developerWhitepaper.md) |
| 构建 打包 Windows NSIS 开始菜单 | [`scripts/build.ts`](../apps/desktop/shell/scripts/build.ts) → [`scripts/packageWindows.ts`](../apps/desktop/shell/scripts/packageWindows.ts) → [`installer/installer.nsi`](../apps/desktop/shell/installer/installer.nsi) | 查看 NSIS 如何创建和清理桌面与开始菜单快捷方式，核对目标启动程序。 | [windowsStartMenuShortcutDesign](./windowsStartMenuShortcutDesign.md) |
| 版本 发布 更新服务 | [`scripts/version.ts`](../apps/desktop/shell/scripts/version.ts) → [`scripts/release.ts`](../apps/desktop/shell/scripts/release.ts) → [`scripts/publishRelease.ts`](../apps/desktop/shell/scripts/publishRelease.ts) → [`updateServer/src/index.ts`](../apps/desktop/updateServer/src/index.ts) | 只读核对版本来源、产物清单和服务入口，定位问题无需执行发布。 | [development](./development.md) |

## 维护方式

功能表是[本地查询命令](./featureMap.ts)的唯一人工索引。沿用四列表格，功能列写用户术语和别名，入口列用仓库相对链接，标签写路径末段、源码符号或完整 API 模板。新增功能或迁移入口时同改该行，避免把行号写死。查询时从当前文件解析声明行，未识别声明时只列文件。

技术目录独立读取 Cargo 工作区的本地依赖、应用与包的 package.json、原生工具注册表和前端接口清单。Cargo 列出包含可选、构建及平台依赖的声明并集，工具按注册表列出插件组。变更路由时按[共享契约说明](../packages/contracts/readme.md)同步清单。
