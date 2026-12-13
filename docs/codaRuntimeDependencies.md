# codaRuntime 依赖索引

[项目全景](./projectMap.md) · [功能入口](./featureMap.md) · [解耦方案](./codaDecouplingPlan.md) · [模块总览](#模块总览) · [拓扑顺序](#拓扑顺序)

按当前 `crates/codaRuntime/src/` 的 531 个 Rust 文件统计，共 56 个顶层模块、308 条跨模块显式引用。3 对模块直接互引，另有间接回路。这里只统计源码引用，不能据此推断运行时递归或 Cargo 包循环。

## 如何查影响范围

- 从症状出发先查 `bun run map 上下文压缩`，再用 `bun run map --section docs/codaRuntimeDependencies.md context` 读取该模块。标题使用完整模块名，如 `model` 和 `modelBridge`。
- 每节先列**引用本模块**的直接上游，再列**本模块引用**的下游、涉及文件数和一处源码位置。修改公共接口时先核对上游，追实现时沿下游走。示例中的行号固定在该快照。
- 例如改 [turnError](#turnerror) 时，除原有回合处理外，还要核对 [context](#context) 的请求错误映射。运行时所有权、回调和任务取消需另看源码。

## 当前依赖边界

与下方 0.2.9 快照相比，新增 [continuity](#continuity)。核对影响范围时，下面两组内的模块可以沿显式引用相互到达。

- 24 个模块 · [approval](#approval)、[bot](#bot)、[browserProtocol](#browserprotocol)、[builtinTools](#builtintools)、[delegation](#delegation)、[dispatch](#dispatch)、[driver](#driver)、[goal](#goal)、[interactions](#interactions)、[management](#management)、[mcpServer](#mcpserver)、[memory](#memory)、[operationBinding](#operationbinding)、[pageControl](#pagecontrol)、[permissionConnector](#permissionconnector)、[plugins](#plugins)、[qqChatMemory](#qqchatmemory)、[registry](#registry)、[science](#science)、[steering](#steering)、[tools](#tools)、[turn](#turn)、[workspaceCollab](#workspacecollab)、[workspaceToolkit](#workspacetoolkit)。
- 3 个模块 · [continuity](#continuity)、[desktop](#desktop)、[routes](#routes)。

以下三对模块在两个方向都有直接引用。

| 模块对 | 正向入口 | 反向入口 |
|---|---|---|
| [continuity](#continuity) ↔ [desktop](#desktop) | [`continuity/merge.rs#L8`](../crates/codaRuntime/src/continuity/merge.rs#L8) | [`desktop/execution/localKernel/attachments.rs#L47`](../crates/codaRuntime/src/desktop/execution/localKernel/attachments.rs#L47) |
| [desktop](#desktop) ↔ [routes](#routes) | [`desktop/execution/localKernel/audio.rs#L3`](../crates/codaRuntime/src/desktop/execution/localKernel/audio.rs#L3) | [`routes/ai/generate.rs#L20`](../crates/codaRuntime/src/routes/ai/generate.rs#L20) |
| [operationBinding](#operationbinding) ↔ [registry](#registry) | [`operationBinding.rs#L22`](../crates/codaRuntime/src/operationBinding.rs#L22) | [`registry/operations.rs#L16`](../crates/codaRuntime/src/registry/operations.rs#L16) |

## 拓扑顺序

先将每个强连通分量合并为一个节点，再按最长依赖链分层。跨分量引用从高层指向低层。同一分量内部仍需查各模块的反向引用。应用启动见[执行设备与启动](./projectMap.md#从页面到执行设备)。

| 层 | 模块 |
|---:|---|
| 0 | [activity](#activity)、[botIdentity](#botidentity)、[executors](#executors)、[files](#files)、[goalState](#goalstate)、[loopback](#loopback)、[pricing](#pricing)、[privateFile](#privatefile)、[productState](#productstate)、[remoteDesktop](#remotedesktop)、[request](#request)、[settings](#settings)、[shell](#shell)、[usage](#usage) |
| 1 | [events](#events)、[harnessAccess](#harnessaccess)、[policy](#policy)、[turnError](#turnerror) |
| 2 | [history](#history)、[media](#media)、[model](#model)、[profile](#profile) |
| 3 | [context](#context)、[modelBridge](#modelbridge) |
| 4 | [approval](#approval)、[bot](#bot)、[browserProtocol](#browserprotocol)、[builtinTools](#builtintools)、[delegation](#delegation)、[dispatch](#dispatch)、[driver](#driver)、[goal](#goal)、[interactions](#interactions)、[management](#management)、[mcpServer](#mcpserver)、[memory](#memory)、[operationBinding](#operationbinding)、[pageControl](#pagecontrol)、[permissionConnector](#permissionconnector)、[plugins](#plugins)、[qqChatMemory](#qqchatmemory)、[registry](#registry)、[science](#science)、[steering](#steering)、[tools](#tools)、[turn](#turn)、[workspaceCollab](#workspacecollab)、[workspaceToolkit](#workspacetoolkit) |
| 5 | [browserToolkit](#browsertoolkit)、[groupRoom](#grouproom)、[mcpClient](#mcpclient) |
| 6 | [harnessToolkit](#harnesstoolkit) |
| 7 | [continuity](#continuity)、[desktop](#desktop)、[routes](#routes) |
| 8 | [mobile](#mobile) |

## 模块总览

| 模块 | 文件 | 引用其他模块 | 被其他模块引用 | 层 |
|---|---:|---:|---:|---:|
| [desktop](#desktop) | 53 | 44 | 3 | 7 |
| [routes](#routes) | 139 | 43 | 2 | 7 |
| [registry](#registry) | 17 | 21 | 3 | 4 |
| [builtinTools](#builtintools) | 38 | 19 | 4 | 4 |
| [plugins](#plugins) | 43 | 16 | 4 | 4 |
| [management](#management) | 4 | 14 | 3 | 4 |
| [groupRoom](#grouproom) | 9 | 12 | 2 | 5 |
| [mobile](#mobile) | 8 | 11 | 0 | 8 |
| [driver](#driver) | 7 | 10 | 12 | 4 |
| [science](#science) | 3 | 9 | 3 | 4 |
| [harnessToolkit](#harnesstoolkit) | 1 | 8 | 1 | 6 |
| [turn](#turn) | 9 | 8 | 9 | 4 |
| [approval](#approval) | 7 | 6 | 18 | 4 |
| [continuity](#continuity) | 5 | 6 | 3 | 7 |
| [permissionConnector](#permissionconnector) | 1 | 6 | 5 | 4 |
| [bot](#bot) | 7 | 5 | 6 | 4 |
| [browserToolkit](#browsertoolkit) | 1 | 5 | 2 | 5 |
| [mcpClient](#mcpclient) | 11 | 5 | 2 | 5 |
| [memory](#memory) | 17 | 5 | 6 | 4 |
| [delegation](#delegation) | 6 | 4 | 6 | 4 |
| [dispatch](#dispatch) | 1 | 4 | 4 | 4 |
| [goal](#goal) | 2 | 4 | 3 | 4 |
| [interactions](#interactions) | 2 | 4 | 10 | 4 |
| [operationBinding](#operationbinding) | 1 | 4 | 4 | 4 |
| [workspaceToolkit](#workspacetoolkit) | 3 | 4 | 4 | 4 |
| [mcpServer](#mcpserver) | 9 | 3 | 5 | 4 |
| [qqChatMemory](#qqchatmemory) | 1 | 3 | 4 | 4 |
| [steering](#steering) | 1 | 3 | 4 | 4 |
| [tools](#tools) | 3 | 3 | 9 | 4 |
| [context](#context) | 7 | 2 | 6 | 3 |
| [history](#history) | 19 | 2 | 10 | 2 |
| [media](#media) | 11 | 2 | 8 | 2 |
| [model](#model) | 5 | 2 | 12 | 2 |
| [pageControl](#pagecontrol) | 1 | 2 | 4 | 4 |
| [profile](#profile) | 2 | 2 | 9 | 2 |
| [browserProtocol](#browserprotocol) | 1 | 1 | 2 | 4 |
| [events](#events) | 7 | 1 | 8 | 1 |
| [harnessAccess](#harnessaccess) | 2 | 1 | 6 | 1 |
| [modelBridge](#modelbridge) | 9 | 1 | 2 | 3 |
| [policy](#policy) | 6 | 1 | 12 | 1 |
| [turnError](#turnerror) | 1 | 1 | 18 | 1 |
| [workspaceCollab](#workspacecollab) | 2 | 1 | 3 | 4 |
| [activity](#activity) | 1 | 0 | 2 | 0 |
| [botIdentity](#botidentity) | 1 | 0 | 7 | 0 |
| [executors](#executors) | 15 | 0 | 3 | 0 |
| [files](#files) | 6 | 0 | 5 | 0 |
| [goalState](#goalstate) | 1 | 0 | 4 | 0 |
| [loopback](#loopback) | 1 | 0 | 1 | 0 |
| [pricing](#pricing) | 1 | 0 | 1 | 0 |
| [privateFile](#privatefile) | 1 | 0 | 7 | 0 |
| [productState](#productstate) | 2 | 0 | 5 | 0 |
| [remoteDesktop](#remotedesktop) | 8 | 0 | 1 | 0 |
| [request](#request) | 3 | 0 | 16 | 0 |
| [settings](#settings) | 1 | 0 | 8 | 0 |
| [shell](#shell) | 7 | 0 | 5 | 0 |
| [usage](#usage) | 1 | 0 | 2 | 0 |

## 复核口径

1. 按 Git 列表顺序取 `crates/codaRuntime/src` 的 Rust 文件，排除入口 `lib.rs`，按首层目录或同名文件分组。所有平台和编译特性合并统计。
2. 掩去注释及字符串、字符字面量，提取 `crate::name`、`crate::{name, ...}` 指向的顶层模块，排除自身。按文件与目标模块去重得到 1005 组，再按模块对去重。未展开宏，未解析相对路径及别名，词法扫描可能遗漏或误计。
3. 对每条边记录按 Git 顺序首个命中文件的首个位置。按顺序拼接相对 src 路径、NUL、LF 归一化后的 UTF-8 内容、NUL，求 SHA-256。

`248c91ecbbaec5411d9a2f2c2fd23485918bacfd535799dd9c287e863a611ec2`

## 历史快照

| 快照 | 顶层模块 | Rust 文件 | 有向边 | 双向对 | 最大强连通分量 |
|---|---:|---:|---:|---:|---:|
| dev · d595fcc8 | 42 | 412 | 277 | 40 | 35 |
| 首批 · 5c8e9ff0 | 42 | 412 | 279 | 41 | 35 |
| 请求类型独立 · 75cb263a | 43 | 413 | 280 | 38 | 35 |
| 第二批 · 582ff25d | 48 | 422 | 289 | 30 | 31 |
| 第三批 · 47c25ea4 | 53 | 431 | 290 | 13 | 11 |
| 第四批 · babc2ee1 | 55 | 442 | 287 | 5 | 5 |
| 同步后 dev · 0888f355 | 42 | 412 | 277 | 40 | 35 |
| 第五批起点 · 4bddaa35 | 55 | 442 | 287 | 5 | 5 |
| 第五批接口 · 15323060 | 56 | 456 | 284 | 0 | 1 |
| 第五批补充 · c9415897 | 56 | 465 | 284 | 0 | 1 |
| 第六批 · 5ed27b90 | 56 | 472 | 284 | 0 | 1 |
| 第七批 · c53c93e8 | 56 | 477 | 284 | 0 | 1 |
| 第八批 · 0e6ec747 | 56 | 498 | 284 | 0 | 1 |
| 第八批对照 dev · e2fa8ad4 | 42 | 413 | 278 | 40 | 35 |
| 第八批同步 dev · e819ec24 | 56 | 500 | 285 | 0 | 1 |
| 0.2.9 · d7001899 | 55 | 502 | 285 | 0 | 1 |
| 原生 iOS 与 Bot 单聊内核合入后 | 56 | 531 | 308 | 3 | 24 |

逐批说明和双读分支的独立对照见[第八批历史快照](https://github.com/ZASENJC/codabot/blob/b419bc7df558dbc37a80ced73039357ff870351b/docs/codaRuntimeDependencies.md)。成对读取已随 [#113](./integration029.md) 合入。

## 各模块引用位置

### activity

引用本模块（2） · [desktop](#desktop)、[groupRoom](#grouproom)

未检出对其他顶层模块的显式引用。

### approval

引用本模块（18） · [browserToolkit](#browsertoolkit)、[builtinTools](#builtintools)、[delegation](#delegation)、[desktop](#desktop)、[driver](#driver)、[goal](#goal)、[groupRoom](#grouproom)、[harnessToolkit](#harnesstoolkit)、[management](#management)、[mcpClient](#mcpclient)、[memory](#memory)、[permissionConnector](#permissionconnector)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)、[science](#science)、[steering](#steering)、[workspaceToolkit](#workspacetoolkit)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [context](#context) | 2 | [`approval/media.rs#L8`](../crates/codaRuntime/src/approval/media.rs#L8) |
| [interactions](#interactions) | 1 | [`approval/mod.rs#L38`](../crates/codaRuntime/src/approval/mod.rs#L38) |
| [model](#model) | 1 | [`approval/intent.rs#L2`](../crates/codaRuntime/src/approval/intent.rs#L2) |
| [policy](#policy) | 1 | [`approval/mod.rs#L33`](../crates/codaRuntime/src/approval/mod.rs#L33) |
| [profile](#profile) | 1 | [`approval/mod.rs#L39`](../crates/codaRuntime/src/approval/mod.rs#L39) |
| [tools](#tools) | 2 | [`approval/mod.rs#L40`](../crates/codaRuntime/src/approval/mod.rs#L40) |

### bot

引用本模块（6） · [continuity](#continuity)、[desktop](#desktop)、[permissionConnector](#permissionconnector)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [botIdentity](#botidentity) | 3 | [`bot/files.rs#L3`](../crates/codaRuntime/src/bot/files.rs#L3) |
| [harnessAccess](#harnessaccess) | 1 | [`bot/kernelAccess.rs#L2`](../crates/codaRuntime/src/bot/kernelAccess.rs#L2) |
| [policy](#policy) | 2 | [`bot/characterCard.rs#L3`](../crates/codaRuntime/src/bot/characterCard.rs#L3) |
| [turn](#turn) | 1 | [`bot/kernelAccess.rs#L2`](../crates/codaRuntime/src/bot/kernelAccess.rs#L2) |
| [turnError](#turnerror) | 5 | [`bot/avatar.rs#L2`](../crates/codaRuntime/src/bot/avatar.rs#L2) |

### botIdentity

引用本模块（7） · [bot](#bot)、[builtinTools](#builtintools)、[continuity](#continuity)、[desktop](#desktop)、[memory](#memory)、[permissionConnector](#permissionconnector)、[registry](#registry)

未检出对其他顶层模块的显式引用。

### browserProtocol

引用本模块（2） · [browserToolkit](#browsertoolkit)、[builtinTools](#builtintools)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [driver](#driver) | 1 | [`browserProtocol.rs#L4`](../crates/codaRuntime/src/browserProtocol.rs#L4) |

### browserToolkit

引用本模块（2） · [harnessToolkit](#harnesstoolkit)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`browserToolkit/mod.rs#L358`](../crates/codaRuntime/src/browserToolkit/mod.rs#L358) |
| [browserProtocol](#browserprotocol) | 1 | [`browserToolkit/mod.rs#L9`](../crates/codaRuntime/src/browserToolkit/mod.rs#L9) |
| [executors](#executors) | 1 | [`browserToolkit/mod.rs#L12`](../crates/codaRuntime/src/browserToolkit/mod.rs#L12) |
| [harnessAccess](#harnessaccess) | 1 | [`browserToolkit/mod.rs#L17`](../crates/codaRuntime/src/browserToolkit/mod.rs#L17) |
| [mcpServer](#mcpserver) | 1 | [`browserToolkit/mod.rs#L13`](../crates/codaRuntime/src/browserToolkit/mod.rs#L13) |

### builtinTools

引用本模块（4） · [desktop](#desktop)、[harnessToolkit](#harnesstoolkit)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 7 | [`builtinTools/browser.rs#L9`](../crates/codaRuntime/src/builtinTools/browser.rs#L9) |
| [botIdentity](#botidentity) | 1 | [`builtinTools/permissionConnector.rs#L175`](../crates/codaRuntime/src/builtinTools/permissionConnector.rs#L175) |
| [browserProtocol](#browserprotocol) | 2 | [`builtinTools/browser.rs#L7`](../crates/codaRuntime/src/builtinTools/browser.rs#L7) |
| [driver](#driver) | 14 | [`builtinTools/askUser.rs#L4`](../crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| [files](#files) | 5 | [`builtinTools/biliEyes.rs#L19`](../crates/codaRuntime/src/builtinTools/biliEyes.rs#L19) |
| [harnessAccess](#harnessaccess) | 1 | [`builtinTools/harnessRemoteCaller.rs#L14`](../crates/codaRuntime/src/builtinTools/harnessRemoteCaller.rs#L14) |
| [interactions](#interactions) | 2 | [`builtinTools/canvas.rs#L6`](../crates/codaRuntime/src/builtinTools/canvas.rs#L6) |
| [media](#media) | 1 | [`builtinTools/mediaGeneration/operations.rs#L2`](../crates/codaRuntime/src/builtinTools/mediaGeneration/operations.rs#L2) |
| [model](#model) | 2 | [`builtinTools/browserAgent.rs#L15`](../crates/codaRuntime/src/builtinTools/browserAgent.rs#L15) |
| [permissionConnector](#permissionconnector) | 1 | [`builtinTools/permissionConnector.rs#L12`](../crates/codaRuntime/src/builtinTools/permissionConnector.rs#L12) |
| [plugins](#plugins) | 14 | [`builtinTools/askUser.rs#L4`](../crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| [policy](#policy) | 1 | [`builtinTools/permissionConnector.rs#L13`](../crates/codaRuntime/src/builtinTools/permissionConnector.rs#L13) |
| [privateFile](#privatefile) | 1 | [`builtinTools/files.rs#L17`](../crates/codaRuntime/src/builtinTools/files.rs#L17) |
| [productState](#productstate) | 1 | [`builtinTools/harnessRemoteCaller.rs#L69`](../crates/codaRuntime/src/builtinTools/harnessRemoteCaller.rs#L69) |
| [profile](#profile) | 1 | [`builtinTools/workspace.rs#L17`](../crates/codaRuntime/src/builtinTools/workspace.rs#L17) |
| [qqChatMemory](#qqchatmemory) | 1 | [`builtinTools/qqOfficial.rs#L444`](../crates/codaRuntime/src/builtinTools/qqOfficial.rs#L444) |
| [settings](#settings) | 1 | [`builtinTools/qqOfficial/connection.rs#L36`](../crates/codaRuntime/src/builtinTools/qqOfficial/connection.rs#L36) |
| [tools](#tools) | 2 | [`builtinTools/askUser.rs#L4`](../crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| [workspaceToolkit](#workspacetoolkit) | 1 | [`builtinTools/workspace.rs#L18`](../crates/codaRuntime/src/builtinTools/workspace.rs#L18) |

### context

引用本模块（6） · [approval](#approval)、[desktop](#desktop)、[driver](#driver)、[groupRoom](#grouproom)、[management](#management)、[mcpClient](#mcpclient)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [model](#model) | 2 | [`context/compact.rs#L136`](../crates/codaRuntime/src/context/compact.rs#L136) |
| [turnError](#turnerror) | 1 | [`context/request.rs#L498`](../crates/codaRuntime/src/context/request.rs#L498) |

### continuity

引用本模块（3） · [desktop](#desktop)、[mobile](#mobile)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [bot](#bot) | 2 | [`continuity/document.rs#L4`](../crates/codaRuntime/src/continuity/document.rs#L4) |
| [botIdentity](#botidentity) | 2 | [`continuity/document.rs#L5`](../crates/codaRuntime/src/continuity/document.rs#L5) |
| [desktop](#desktop) | 3 | [`continuity/merge.rs#L8`](../crates/codaRuntime/src/continuity/merge.rs#L8) |
| [history](#history) | 2 | [`continuity/document.rs#L6`](../crates/codaRuntime/src/continuity/document.rs#L6) |
| [turn](#turn) | 1 | [`continuity/mod.rs#L3`](../crates/codaRuntime/src/continuity/mod.rs#L3) |
| [turnError](#turnerror) | 4 | [`continuity/merge.rs#L8`](../crates/codaRuntime/src/continuity/merge.rs#L8) |

### delegation

引用本模块（6） · [desktop](#desktop)、[dispatch](#dispatch)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)、[turn](#turn)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`delegation/mod.rs#L9`](../crates/codaRuntime/src/delegation/mod.rs#L9) |
| [driver](#driver) | 1 | [`delegation/tools.rs#L2`](../crates/codaRuntime/src/delegation/tools.rs#L2) |
| [history](#history) | 3 | [`delegation/background.rs#L74`](../crates/codaRuntime/src/delegation/background.rs#L74) |
| [request](#request) | 1 | [`delegation/background.rs#L39`](../crates/codaRuntime/src/delegation/background.rs#L39) |

### desktop

引用本模块（3） · [continuity](#continuity)、[mobile](#mobile)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [activity](#activity) | 2 | [`desktop/execution.rs#L771`](../crates/codaRuntime/src/desktop/execution.rs#L771) |
| [approval](#approval) | 18 | [`desktop/catalog.rs#L13`](../crates/codaRuntime/src/desktop/catalog.rs#L13) |
| [bot](#bot) | 3 | [`desktop/execution/localKernel.rs#L11`](../crates/codaRuntime/src/desktop/execution/localKernel.rs#L11) |
| [botIdentity](#botidentity) | 3 | [`desktop/groupMember.rs#L73`](../crates/codaRuntime/src/desktop/groupMember.rs#L73) |
| [builtinTools](#builtintools) | 6 | [`desktop/catalog/active.rs#L167`](../crates/codaRuntime/src/desktop/catalog/active.rs#L167) |
| [context](#context) | 3 | [`desktop/execution.rs#L12`](../crates/codaRuntime/src/desktop/execution.rs#L12) |
| [continuity](#continuity) | 2 | [`desktop/execution/localKernel/attachments.rs#L47`](../crates/codaRuntime/src/desktop/execution/localKernel/attachments.rs#L47) |
| [delegation](#delegation) | 8 | [`desktop/background.rs#L4`](../crates/codaRuntime/src/desktop/background.rs#L4) |
| [dispatch](#dispatch) | 6 | [`desktop/background.rs#L5`](../crates/codaRuntime/src/desktop/background.rs#L5) |
| [driver](#driver) | 9 | [`desktop/catalog.rs#L15`](../crates/codaRuntime/src/desktop/catalog.rs#L15) |
| [events](#events) | 1 | [`desktop/execution.rs#L18`](../crates/codaRuntime/src/desktop/execution.rs#L18) |
| [executors](#executors) | 6 | [`desktop/execution.rs#L560`](../crates/codaRuntime/src/desktop/execution.rs#L560) |
| [files](#files) | 6 | [`desktop/catalog.rs#L16`](../crates/codaRuntime/src/desktop/catalog.rs#L16) |
| [goal](#goal) | 8 | [`desktop/catalog.rs#L67`](../crates/codaRuntime/src/desktop/catalog.rs#L67) |
| [groupRoom](#grouproom) | 3 | [`desktop/groupMember.rs#L6`](../crates/codaRuntime/src/desktop/groupMember.rs#L6) |
| [harnessAccess](#harnessaccess) | 3 | [`desktop/execution/localKernel.rs#L12`](../crates/codaRuntime/src/desktop/execution/localKernel.rs#L12) |
| [history](#history) | 14 | [`desktop/background.rs#L6`](../crates/codaRuntime/src/desktop/background.rs#L6) |
| [interactions](#interactions) | 6 | [`desktop/catalog.rs#L17`](../crates/codaRuntime/src/desktop/catalog.rs#L17) |
| [management](#management) | 2 | [`desktop/mod.rs#L38`](../crates/codaRuntime/src/desktop/mod.rs#L38) |
| [mcpClient](#mcpclient) | 1 | [`desktop/mod.rs#L82`](../crates/codaRuntime/src/desktop/mod.rs#L82) |
| [mcpServer](#mcpserver) | 3 | [`desktop/execution/localKernel/actions.rs#L5`](../crates/codaRuntime/src/desktop/execution/localKernel/actions.rs#L5) |
| [media](#media) | 3 | [`desktop/mcpSource/workspace.rs#L8`](../crates/codaRuntime/src/desktop/mcpSource/workspace.rs#L8) |
| [memory](#memory) | 12 | [`desktop/catalog.rs#L18`](../crates/codaRuntime/src/desktop/catalog.rs#L18) |
| [model](#model) | 15 | [`desktop/catalog.rs#L19`](../crates/codaRuntime/src/desktop/catalog.rs#L19) |
| [modelBridge](#modelbridge) | 1 | [`desktop/execution/localKernel.rs#L14`](../crates/codaRuntime/src/desktop/execution/localKernel.rs#L14) |
| [operationBinding](#operationbinding) | 1 | [`desktop/operations.rs#L4`](../crates/codaRuntime/src/desktop/operations.rs#L4) |
| [permissionConnector](#permissionconnector) | 3 | [`desktop/execution.rs#L601`](../crates/codaRuntime/src/desktop/execution.rs#L601) |
| [plugins](#plugins) | 8 | [`desktop/background.rs#L7`](../crates/codaRuntime/src/desktop/background.rs#L7) |
| [policy](#policy) | 13 | [`desktop/catalog.rs#L20`](../crates/codaRuntime/src/desktop/catalog.rs#L20) |
| [productState](#productstate) | 2 | [`desktop/execution/preparation.rs#L535`](../crates/codaRuntime/src/desktop/execution/preparation.rs#L535) |
| [profile](#profile) | 16 | [`desktop/catalog.rs#L21`](../crates/codaRuntime/src/desktop/catalog.rs#L21) |
| [qqChatMemory](#qqchatmemory) | 3 | [`desktop/memory/consolidate.rs#L199`](../crates/codaRuntime/src/desktop/memory/consolidate.rs#L199) |
| [registry](#registry) | 14 | [`desktop/catalog.rs#L22`](../crates/codaRuntime/src/desktop/catalog.rs#L22) |
| [request](#request) | 6 | [`desktop/catalog.rs#L23`](../crates/codaRuntime/src/desktop/catalog.rs#L23) |
| [routes](#routes) | 1 | [`desktop/execution/localKernel/audio.rs#L3`](../crates/codaRuntime/src/desktop/execution/localKernel/audio.rs#L3) |
| [science](#science) | 4 | [`desktop/catalog/active.rs#L255`](../crates/codaRuntime/src/desktop/catalog/active.rs#L255) |
| [settings](#settings) | 10 | [`desktop/background.rs#L15`](../crates/codaRuntime/src/desktop/background.rs#L15) |
| [shell](#shell) | 3 | [`desktop/catalog.rs#L69`](../crates/codaRuntime/src/desktop/catalog.rs#L69) |
| [steering](#steering) | 1 | [`desktop/execution.rs#L708`](../crates/codaRuntime/src/desktop/execution.rs#L708) |
| [tools](#tools) | 13 | [`desktop/catalog.rs#L24`](../crates/codaRuntime/src/desktop/catalog.rs#L24) |
| [turn](#turn) | 8 | [`desktop/children.rs#L5`](../crates/codaRuntime/src/desktop/children.rs#L5) |
| [turnError](#turnerror) | 2 | [`desktop/mod.rs#L527`](../crates/codaRuntime/src/desktop/mod.rs#L527) |
| [workspaceCollab](#workspacecollab) | 2 | [`desktop/mod.rs#L108`](../crates/codaRuntime/src/desktop/mod.rs#L108) |
| [workspaceToolkit](#workspacetoolkit) | 1 | [`desktop/toolAccess.rs#L11`](../crates/codaRuntime/src/desktop/toolAccess.rs#L11) |

### dispatch

引用本模块（4） · [desktop](#desktop)、[mobile](#mobile)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [delegation](#delegation) | 1 | [`dispatch.rs#L382`](../crates/codaRuntime/src/dispatch.rs#L382) |
| [management](#management) | 1 | [`dispatch.rs#L3`](../crates/codaRuntime/src/dispatch.rs#L3) |
| [request](#request) | 1 | [`dispatch.rs#L4`](../crates/codaRuntime/src/dispatch.rs#L4) |
| [turn](#turn) | 1 | [`dispatch.rs#L5`](../crates/codaRuntime/src/dispatch.rs#L5) |

### driver

引用本模块（12） · [browserProtocol](#browserprotocol)、[builtinTools](#builtintools)、[delegation](#delegation)、[desktop](#desktop)、[goal](#goal)、[groupRoom](#grouproom)、[management](#management)、[mcpClient](#mcpclient)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)、[science](#science)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 4 | [`driver/history.rs#L3`](../crates/codaRuntime/src/driver/history.rs#L3) |
| [context](#context) | 3 | [`driver/mod.rs#L11`](../crates/codaRuntime/src/driver/mod.rs#L11) |
| [events](#events) | 2 | [`driver/mod.rs#L15`](../crates/codaRuntime/src/driver/mod.rs#L15) |
| [files](#files) | 2 | [`driver/native.rs#L4`](../crates/codaRuntime/src/driver/native.rs#L4) |
| [history](#history) | 3 | [`driver/history.rs#L4`](../crates/codaRuntime/src/driver/history.rs#L4) |
| [memory](#memory) | 1 | [`driver/native.rs#L5`](../crates/codaRuntime/src/driver/native.rs#L5) |
| [model](#model) | 1 | [`driver/mod.rs#L17`](../crates/codaRuntime/src/driver/mod.rs#L17) |
| [shell](#shell) | 1 | [`driver/native.rs#L6`](../crates/codaRuntime/src/driver/native.rs#L6) |
| [steering](#steering) | 2 | [`driver/history.rs#L5`](../crates/codaRuntime/src/driver/history.rs#L5) |
| [turnError](#turnerror) | 2 | [`driver/mod.rs#L41`](../crates/codaRuntime/src/driver/mod.rs#L41) |

### events

引用本模块（8） · [desktop](#desktop)、[driver](#driver)、[groupRoom](#grouproom)、[history](#history)、[management](#management)、[routes](#routes)、[steering](#steering)、[turn](#turn)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [goalState](#goalstate) | 1 | [`events/result.rs#L113`](../crates/codaRuntime/src/events/result.rs#L113) |

### executors

引用本模块（3） · [browserToolkit](#browsertoolkit)、[desktop](#desktop)、[routes](#routes)

未检出对其他顶层模块的显式引用。

### files

引用本模块（5） · [builtinTools](#builtintools)、[desktop](#desktop)、[driver](#driver)、[plugins](#plugins)、[registry](#registry)

未检出对其他顶层模块的显式引用。

### goal

引用本模块（3） · [desktop](#desktop)、[management](#management)、[turn](#turn)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 2 | [`goal/mod.rs#L11`](../crates/codaRuntime/src/goal/mod.rs#L11) |
| [driver](#driver) | 1 | [`goal/mod.rs#L12`](../crates/codaRuntime/src/goal/mod.rs#L12) |
| [goalState](#goalstate) | 1 | [`goal/mod.rs#L5`](../crates/codaRuntime/src/goal/mod.rs#L5) |
| [turnError](#turnerror) | 1 | [`goal/mod.rs#L13`](../crates/codaRuntime/src/goal/mod.rs#L13) |

### goalState

引用本模块（4） · [events](#events)、[goal](#goal)、[history](#history)、[turnError](#turnerror)

未检出对其他顶层模块的显式引用。

### groupRoom

引用本模块（2） · [desktop](#desktop)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [activity](#activity) | 2 | [`groupRoom/host.rs#L3`](../crates/codaRuntime/src/groupRoom/host.rs#L3) |
| [approval](#approval) | 3 | [`groupRoom/mod.rs#L19`](../crates/codaRuntime/src/groupRoom/mod.rs#L19) |
| [context](#context) | 2 | [`groupRoom/input.rs#L101`](../crates/codaRuntime/src/groupRoom/input.rs#L101) |
| [driver](#driver) | 2 | [`groupRoom/tools.rs#L12`](../crates/codaRuntime/src/groupRoom/tools.rs#L12) |
| [events](#events) | 2 | [`groupRoom/mod.rs#L21`](../crates/codaRuntime/src/groupRoom/mod.rs#L21) |
| [history](#history) | 6 | [`groupRoom/input.rs#L8`](../crates/codaRuntime/src/groupRoom/input.rs#L8) |
| [interactions](#interactions) | 2 | [`groupRoom/host.rs#L3`](../crates/codaRuntime/src/groupRoom/host.rs#L3) |
| [policy](#policy) | 2 | [`groupRoom/input.rs#L8`](../crates/codaRuntime/src/groupRoom/input.rs#L8) |
| [request](#request) | 3 | [`groupRoom/mod.rs#L20`](../crates/codaRuntime/src/groupRoom/mod.rs#L20) |
| [steering](#steering) | 1 | [`groupRoom/worker.rs#L35`](../crates/codaRuntime/src/groupRoom/worker.rs#L35) |
| [turn](#turn) | 1 | [`groupRoom/mod.rs#L26`](../crates/codaRuntime/src/groupRoom/mod.rs#L26) |
| [turnError](#turnerror) | 1 | [`groupRoom/worker.rs#L1052`](../crates/codaRuntime/src/groupRoom/worker.rs#L1052) |

### harnessAccess

引用本模块（6） · [bot](#bot)、[browserToolkit](#browsertoolkit)、[builtinTools](#builtintools)、[desktop](#desktop)、[harnessToolkit](#harnesstoolkit)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [privateFile](#privatefile) | 1 | [`harnessAccess/mod.rs#L261`](../crates/codaRuntime/src/harnessAccess/mod.rs#L261) |

### harnessToolkit

引用本模块（1） · [routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`harnessToolkit/mod.rs#L259`](../crates/codaRuntime/src/harnessToolkit/mod.rs#L259) |
| [browserToolkit](#browsertoolkit) | 1 | [`harnessToolkit/mod.rs#L290`](../crates/codaRuntime/src/harnessToolkit/mod.rs#L290) |
| [builtinTools](#builtintools) | 1 | [`harnessToolkit/mod.rs#L9`](../crates/codaRuntime/src/harnessToolkit/mod.rs#L9) |
| [harnessAccess](#harnessaccess) | 1 | [`harnessToolkit/mod.rs#L10`](../crates/codaRuntime/src/harnessToolkit/mod.rs#L10) |
| [mcpServer](#mcpserver) | 1 | [`harnessToolkit/mod.rs#L11`](../crates/codaRuntime/src/harnessToolkit/mod.rs#L11) |
| [privateFile](#privatefile) | 1 | [`harnessToolkit/mod.rs#L103`](../crates/codaRuntime/src/harnessToolkit/mod.rs#L103) |
| [productState](#productstate) | 1 | [`harnessToolkit/mod.rs#L69`](../crates/codaRuntime/src/harnessToolkit/mod.rs#L69) |
| [workspaceToolkit](#workspacetoolkit) | 1 | [`harnessToolkit/mod.rs#L288`](../crates/codaRuntime/src/harnessToolkit/mod.rs#L288) |

### history

引用本模块（10） · [continuity](#continuity)、[delegation](#delegation)、[desktop](#desktop)、[driver](#driver)、[groupRoom](#grouproom)、[management](#management)、[memory](#memory)、[mobile](#mobile)、[plugins](#plugins)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [events](#events) | 1 | [`history/work/messages.rs#L156`](../crates/codaRuntime/src/history/work/messages.rs#L156) |
| [goalState](#goalstate) | 2 | [`history/work/messages.rs#L117`](../crates/codaRuntime/src/history/work/messages.rs#L117) |

### interactions

引用本模块（10） · [approval](#approval)、[builtinTools](#builtintools)、[desktop](#desktop)、[groupRoom](#grouproom)、[management](#management)、[pageControl](#pagecontrol)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)、[turn](#turn)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [operationBinding](#operationbinding) | 1 | [`interactions.rs#L9`](../crates/codaRuntime/src/interactions.rs#L9) |
| [request](#request) | 1 | [`interactions.rs#L41`](../crates/codaRuntime/src/interactions.rs#L41) |
| [tools](#tools) | 1 | [`interactions.rs#L9`](../crates/codaRuntime/src/interactions.rs#L9) |
| [turnError](#turnerror) | 1 | [`interactions.rs#L9`](../crates/codaRuntime/src/interactions.rs#L9) |

### loopback

引用本模块（1） · [routes](#routes)

未检出对其他顶层模块的显式引用。

### management

引用本模块（3） · [desktop](#desktop)、[dispatch](#dispatch)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`management/single.rs#L4`](../crates/codaRuntime/src/management/single.rs#L4) |
| [context](#context) | 2 | [`management/mod.rs#L646`](../crates/codaRuntime/src/management/mod.rs#L646) |
| [driver](#driver) | 2 | [`management/mod.rs#L646`](../crates/codaRuntime/src/management/mod.rs#L646) |
| [events](#events) | 1 | [`management/single.rs#L7`](../crates/codaRuntime/src/management/single.rs#L7) |
| [goal](#goal) | 1 | [`management/mod.rs#L289`](../crates/codaRuntime/src/management/mod.rs#L289) |
| [history](#history) | 3 | [`management/input.rs#L5`](../crates/codaRuntime/src/management/input.rs#L5) |
| [interactions](#interactions) | 3 | [`management/callbacks.rs#L3`](../crates/codaRuntime/src/management/callbacks.rs#L3) |
| [model](#model) | 1 | [`management/single.rs#L9`](../crates/codaRuntime/src/management/single.rs#L9) |
| [profile](#profile) | 1 | [`management/single.rs#L10`](../crates/codaRuntime/src/management/single.rs#L10) |
| [request](#request) | 3 | [`management/callbacks.rs#L4`](../crates/codaRuntime/src/management/callbacks.rs#L4) |
| [shell](#shell) | 1 | [`management/mod.rs#L209`](../crates/codaRuntime/src/management/mod.rs#L209) |
| [tools](#tools) | 1 | [`management/single.rs#L11`](../crates/codaRuntime/src/management/single.rs#L11) |
| [turn](#turn) | 1 | [`management/single.rs#L12`](../crates/codaRuntime/src/management/single.rs#L12) |
| [turnError](#turnerror) | 2 | [`management/mod.rs#L14`](../crates/codaRuntime/src/management/mod.rs#L14) |

### mcpClient

引用本模块（2） · [desktop](#desktop)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`mcpClient/tools.rs#L9`](../crates/codaRuntime/src/mcpClient/tools.rs#L9) |
| [context](#context) | 1 | [`mcpClient/tools.rs#L10`](../crates/codaRuntime/src/mcpClient/tools.rs#L10) |
| [driver](#driver) | 1 | [`mcpClient/tools.rs#L11`](../crates/codaRuntime/src/mcpClient/tools.rs#L11) |
| [shell](#shell) | 1 | [`mcpClient/stdio.rs#L207`](../crates/codaRuntime/src/mcpClient/stdio.rs#L207) |
| [tools](#tools) | 2 | [`mcpClient/config.rs#L3`](../crates/codaRuntime/src/mcpClient/config.rs#L3) |

### mcpServer

引用本模块（5） · [browserToolkit](#browsertoolkit)、[desktop](#desktop)、[harnessToolkit](#harnesstoolkit)、[routes](#routes)、[workspaceToolkit](#workspacetoolkit)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [pageControl](#pagecontrol) | 3 | [`mcpServer/access.rs#L5`](../crates/codaRuntime/src/mcpServer/access.rs#L5) |
| [request](#request) | 3 | [`mcpServer/control.rs#L5`](../crates/codaRuntime/src/mcpServer/control.rs#L5) |
| [settings](#settings) | 1 | [`mcpServer/access.rs#L5`](../crates/codaRuntime/src/mcpServer/access.rs#L5) |

### media

引用本模块（8） · [builtinTools](#builtintools)、[desktop](#desktop)、[mobile](#mobile)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)、[science](#science)、[turn](#turn)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [pricing](#pricing) | 1 | [`media/validation.rs#L327`](../crates/codaRuntime/src/media/validation.rs#L327) |
| [turnError](#turnerror) | 1 | [`media/tasks.rs#L31`](../crates/codaRuntime/src/media/tasks.rs#L31) |

### memory

引用本模块（6） · [desktop](#desktop)、[driver](#driver)、[permissionConnector](#permissionconnector)、[qqChatMemory](#qqchatmemory)、[routes](#routes)、[science](#science)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 2 | [`memory/consolidate.rs#L9`](../crates/codaRuntime/src/memory/consolidate.rs#L9) |
| [botIdentity](#botidentity) | 1 | [`memory/archive.rs#L106`](../crates/codaRuntime/src/memory/archive.rs#L106) |
| [history](#history) | 2 | [`memory/sidecar/batch.rs#L8`](../crates/codaRuntime/src/memory/sidecar/batch.rs#L8) |
| [model](#model) | 4 | [`memory/consolidate.rs#L10`](../crates/codaRuntime/src/memory/consolidate.rs#L10) |
| [policy](#policy) | 3 | [`memory/consolidate.rs#L11`](../crates/codaRuntime/src/memory/consolidate.rs#L11) |

### mobile

引用本模块（0） · 无

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [continuity](#continuity) | 1 | [`mobile/companion.rs#L4`](../crates/codaRuntime/src/mobile/companion.rs#L4) |
| [desktop](#desktop) | 5 | [`mobile/exports.rs#L9`](../crates/codaRuntime/src/mobile/exports.rs#L9) |
| [dispatch](#dispatch) | 5 | [`mobile/exports.rs#L9`](../crates/codaRuntime/src/mobile/exports.rs#L9) |
| [history](#history) | 1 | [`mobile/mod.rs#L296`](../crates/codaRuntime/src/mobile/mod.rs#L296) |
| [media](#media) | 1 | [`mobile/mod.rs#L17`](../crates/codaRuntime/src/mobile/mod.rs#L17) |
| [model](#model) | 1 | [`mobile/mod.rs#L18`](../crates/codaRuntime/src/mobile/mod.rs#L18) |
| [request](#request) | 1 | [`mobile/native.rs#L3`](../crates/codaRuntime/src/mobile/native.rs#L3) |
| [routes](#routes) | 3 | [`mobile/gateway.rs#L17`](../crates/codaRuntime/src/mobile/gateway.rs#L17) |
| [settings](#settings) | 1 | [`mobile/mod.rs#L23`](../crates/codaRuntime/src/mobile/mod.rs#L23) |
| [turn](#turn) | 5 | [`mobile/companion.rs#L5`](../crates/codaRuntime/src/mobile/companion.rs#L5) |
| [turnError](#turnerror) | 1 | [`mobile/companion.rs#L197`](../crates/codaRuntime/src/mobile/companion.rs#L197) |

### model

引用本模块（12） · [approval](#approval)、[builtinTools](#builtintools)、[context](#context)、[desktop](#desktop)、[driver](#driver)、[management](#management)、[memory](#memory)、[mobile](#mobile)、[modelBridge](#modelbridge)、[plugins](#plugins)、[routes](#routes)、[science](#science)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [turnError](#turnerror) | 1 | [`model/project.rs#L3`](../crates/codaRuntime/src/model/project.rs#L3) |
| [usage](#usage) | 2 | [`model/mod.rs#L205`](../crates/codaRuntime/src/model/mod.rs#L205) |

### modelBridge

引用本模块（2） · [desktop](#desktop)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [model](#model) | 5 | [`modelBridge/catalog.rs#L5`](../crates/codaRuntime/src/modelBridge/catalog.rs#L5) |

### operationBinding

引用本模块（4） · [desktop](#desktop)、[interactions](#interactions)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [registry](#registry) | 1 | [`operationBinding.rs#L22`](../crates/codaRuntime/src/operationBinding.rs#L22) |
| [request](#request) | 1 | [`operationBinding.rs#L3`](../crates/codaRuntime/src/operationBinding.rs#L3) |
| [turn](#turn) | 1 | [`operationBinding.rs#L3`](../crates/codaRuntime/src/operationBinding.rs#L3) |
| [turnError](#turnerror) | 1 | [`operationBinding.rs#L3`](../crates/codaRuntime/src/operationBinding.rs#L3) |

### pageControl

引用本模块（4） · [mcpServer](#mcpserver)、[registry](#registry)、[science](#science)、[workspaceCollab](#workspacecollab)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [interactions](#interactions) | 1 | [`pageControl.rs#L7`](../crates/codaRuntime/src/pageControl.rs#L7) |
| [request](#request) | 1 | [`pageControl.rs#L7`](../crates/codaRuntime/src/pageControl.rs#L7) |

### permissionConnector

引用本模块（5） · [builtinTools](#builtintools)、[desktop](#desktop)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`permissionConnector.rs#L11`](../crates/codaRuntime/src/permissionConnector.rs#L11) |
| [bot](#bot) | 1 | [`permissionConnector.rs#L12`](../crates/codaRuntime/src/permissionConnector.rs#L12) |
| [botIdentity](#botidentity) | 1 | [`permissionConnector.rs#L13`](../crates/codaRuntime/src/permissionConnector.rs#L13) |
| [memory](#memory) | 1 | [`permissionConnector.rs#L14`](../crates/codaRuntime/src/permissionConnector.rs#L14) |
| [policy](#policy) | 1 | [`permissionConnector.rs#L15`](../crates/codaRuntime/src/permissionConnector.rs#L15) |
| [privateFile](#privatefile) | 1 | [`permissionConnector.rs#L333`](../crates/codaRuntime/src/permissionConnector.rs#L333) |

### plugins

引用本模块（4） · [builtinTools](#builtintools)、[desktop](#desktop)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 6 | [`plugins/builtin.rs#L11`](../crates/codaRuntime/src/plugins/builtin.rs#L11) |
| [bot](#bot) | 1 | [`plugins/background/mod.rs#L13`](../crates/codaRuntime/src/plugins/background/mod.rs#L13) |
| [delegation](#delegation) | 1 | [`plugins/background/qqOfficial.rs#L23`](../crates/codaRuntime/src/plugins/background/qqOfficial.rs#L23) |
| [driver](#driver) | 2 | [`plugins/builtin.rs#L12`](../crates/codaRuntime/src/plugins/builtin.rs#L12) |
| [files](#files) | 4 | [`plugins/executor.rs#L9`](../crates/codaRuntime/src/plugins/executor.rs#L9) |
| [history](#history) | 1 | [`plugins/services/mailbox.rs#L9`](../crates/codaRuntime/src/plugins/services/mailbox.rs#L9) |
| [interactions](#interactions) | 4 | [`plugins/builtin.rs#L13`](../crates/codaRuntime/src/plugins/builtin.rs#L13) |
| [media](#media) | 3 | [`plugins/services.rs#L160`](../crates/codaRuntime/src/plugins/services.rs#L160) |
| [model](#model) | 3 | [`plugins/builtin.rs#L100`](../crates/codaRuntime/src/plugins/builtin.rs#L100) |
| [permissionConnector](#permissionconnector) | 3 | [`plugins/background/mod.rs#L14`](../crates/codaRuntime/src/plugins/background/mod.rs#L14) |
| [policy](#policy) | 2 | [`plugins/installer.rs#L23`](../crates/codaRuntime/src/plugins/installer.rs#L23) |
| [privateFile](#privatefile) | 3 | [`plugins/builtinState.rs#L6`](../crates/codaRuntime/src/plugins/builtinState.rs#L6) |
| [profile](#profile) | 1 | [`plugins/toolAccess.rs#L5`](../crates/codaRuntime/src/plugins/toolAccess.rs#L5) |
| [qqChatMemory](#qqchatmemory) | 1 | [`plugins/background/qqOfficial.rs#L26`](../crates/codaRuntime/src/plugins/background/qqOfficial.rs#L26) |
| [settings](#settings) | 3 | [`plugins/background/mod.rs#L19`](../crates/codaRuntime/src/plugins/background/mod.rs#L19) |
| [tools](#tools) | 2 | [`plugins/services/schema.rs#L3`](../crates/codaRuntime/src/plugins/services/schema.rs#L3) |

### policy

引用本模块（12） · [approval](#approval)、[bot](#bot)、[builtinTools](#builtintools)、[desktop](#desktop)、[groupRoom](#grouproom)、[memory](#memory)、[permissionConnector](#permissionconnector)、[plugins](#plugins)、[profile](#profile)、[registry](#registry)、[routes](#routes)、[tools](#tools)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [settings](#settings) | 1 | [`policy/protection.rs#L3`](../crates/codaRuntime/src/policy/protection.rs#L3) |

### pricing

引用本模块（1） · [media](#media)

未检出对其他顶层模块的显式引用。

### privateFile

引用本模块（7） · [builtinTools](#builtintools)、[harnessAccess](#harnessaccess)、[harnessToolkit](#harnesstoolkit)、[permissionConnector](#permissionconnector)、[plugins](#plugins)、[qqChatMemory](#qqchatmemory)、[workspaceToolkit](#workspacetoolkit)

未检出对其他顶层模块的显式引用。

### productState

引用本模块（5） · [builtinTools](#builtintools)、[desktop](#desktop)、[harnessToolkit](#harnesstoolkit)、[registry](#registry)、[routes](#routes)

未检出对其他顶层模块的显式引用。

### profile

引用本模块（9） · [approval](#approval)、[builtinTools](#builtintools)、[desktop](#desktop)、[management](#management)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)、[science](#science)、[tools](#tools)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [policy](#policy) | 2 | [`profile.rs#L5`](../crates/codaRuntime/src/profile.rs#L5) |
| [request](#request) | 1 | [`profile.rs#L69`](../crates/codaRuntime/src/profile.rs#L69) |

### qqChatMemory

引用本模块（4） · [builtinTools](#builtintools)、[desktop](#desktop)、[plugins](#plugins)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [memory](#memory) | 1 | [`qqChatMemory.rs#L7`](../crates/codaRuntime/src/qqChatMemory.rs#L7) |
| [privateFile](#privatefile) | 1 | [`qqChatMemory.rs#L329`](../crates/codaRuntime/src/qqChatMemory.rs#L329) |
| [request](#request) | 1 | [`qqChatMemory.rs#L8`](../crates/codaRuntime/src/qqChatMemory.rs#L8) |

### registry

引用本模块（3） · [desktop](#desktop)、[operationBinding](#operationbinding)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 9 | [`registry/collab/messaging.rs#L10`](../crates/codaRuntime/src/registry/collab/messaging.rs#L10) |
| [bot](#bot) | 3 | [`registry/collab/descriptors.rs#L2`](../crates/codaRuntime/src/registry/collab/descriptors.rs#L2) |
| [botIdentity](#botidentity) | 1 | [`registry/collab/manage.rs#L337`](../crates/codaRuntime/src/registry/collab/manage.rs#L337) |
| [builtinTools](#builtintools) | 3 | [`registry/collab/manage.rs#L598`](../crates/codaRuntime/src/registry/collab/manage.rs#L598) |
| [delegation](#delegation) | 3 | [`registry/collab/messaging.rs#L11`](../crates/codaRuntime/src/registry/collab/messaging.rs#L11) |
| [dispatch](#dispatch) | 2 | [`registry/collab/messaging.rs#L12`](../crates/codaRuntime/src/registry/collab/messaging.rs#L12) |
| [driver](#driver) | 8 | [`registry/collab/messaging.rs#L13`](../crates/codaRuntime/src/registry/collab/messaging.rs#L13) |
| [files](#files) | 2 | [`registry/discovery.rs#L4`](../crates/codaRuntime/src/registry/discovery.rs#L4) |
| [interactions](#interactions) | 3 | [`registry/collab/mod.rs#L14`](../crates/codaRuntime/src/registry/collab/mod.rs#L14) |
| [media](#media) | 1 | [`registry/media.rs#L12`](../crates/codaRuntime/src/registry/media.rs#L12) |
| [operationBinding](#operationbinding) | 1 | [`registry/operations.rs#L16`](../crates/codaRuntime/src/registry/operations.rs#L16) |
| [pageControl](#pagecontrol) | 2 | [`registry/control.rs#L3`](../crates/codaRuntime/src/registry/control.rs#L3) |
| [permissionConnector](#permissionconnector) | 1 | [`registry/collab/manage.rs#L335`](../crates/codaRuntime/src/registry/collab/manage.rs#L335) |
| [plugins](#plugins) | 7 | [`registry/collab/manage.rs#L642`](../crates/codaRuntime/src/registry/collab/manage.rs#L642) |
| [policy](#policy) | 3 | [`registry/collab/messaging.rs#L14`](../crates/codaRuntime/src/registry/collab/messaging.rs#L14) |
| [productState](#productstate) | 1 | [`registry/discovery.rs#L104`](../crates/codaRuntime/src/registry/discovery.rs#L104) |
| [profile](#profile) | 5 | [`registry/collab/manage.rs#L604`](../crates/codaRuntime/src/registry/collab/manage.rs#L604) |
| [request](#request) | 4 | [`registry/control.rs#L6`](../crates/codaRuntime/src/registry/control.rs#L6) |
| [settings](#settings) | 4 | [`registry/collab/manage.rs#L597`](../crates/codaRuntime/src/registry/collab/manage.rs#L597) |
| [tools](#tools) | 3 | [`registry/discovery.rs#L10`](../crates/codaRuntime/src/registry/discovery.rs#L10) |
| [turnError](#turnerror) | 1 | [`registry/collab/manage.rs#L342`](../crates/codaRuntime/src/registry/collab/manage.rs#L342) |

### remoteDesktop

引用本模块（1） · [routes](#routes)

未检出对其他顶层模块的显式引用。

### request

引用本模块（16） · [delegation](#delegation)、[desktop](#desktop)、[dispatch](#dispatch)、[groupRoom](#grouproom)、[interactions](#interactions)、[management](#management)、[mcpServer](#mcpserver)、[mobile](#mobile)、[operationBinding](#operationbinding)、[pageControl](#pagecontrol)、[profile](#profile)、[qqChatMemory](#qqchatmemory)、[registry](#registry)、[routes](#routes)、[science](#science)、[turn](#turn)

未检出对其他顶层模块的显式引用。

### routes

引用本模块（2） · [desktop](#desktop)、[mobile](#mobile)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 7 | [`routes/harnessRelay/coda.rs#L86`](../crates/codaRuntime/src/routes/harnessRelay/coda.rs#L86) |
| [bot](#bot) | 5 | [`routes/bot/crud.rs#L2`](../crates/codaRuntime/src/routes/bot/crud.rs#L2) |
| [browserToolkit](#browsertoolkit) | 1 | [`routes/toolkits.rs#L7`](../crates/codaRuntime/src/routes/toolkits.rs#L7) |
| [builtinTools](#builtintools) | 5 | [`routes/bot/crud.rs#L482`](../crates/codaRuntime/src/routes/bot/crud.rs#L482) |
| [continuity](#continuity) | 5 | [`routes/account.rs#L129`](../crates/codaRuntime/src/routes/account.rs#L129) |
| [delegation](#delegation) | 3 | [`routes/bot/scheduler.rs#L16`](../crates/codaRuntime/src/routes/bot/scheduler.rs#L16) |
| [desktop](#desktop) | 21 | [`routes/ai/generate.rs#L20`](../crates/codaRuntime/src/routes/ai/generate.rs#L20) |
| [dispatch](#dispatch) | 41 | [`routes/account.rs#L3`](../crates/codaRuntime/src/routes/account.rs#L3) |
| [driver](#driver) | 1 | [`routes/science/chat.rs#L27`](../crates/codaRuntime/src/routes/science/chat.rs#L27) |
| [events](#events) | 7 | [`routes/docs/mod.rs#L20`](../crates/codaRuntime/src/routes/docs/mod.rs#L20) |
| [executors](#executors) | 8 | [`routes/audio.rs#L14`](../crates/codaRuntime/src/routes/audio.rs#L14) |
| [groupRoom](#grouproom) | 2 | [`routes/bot/group.rs#L11`](../crates/codaRuntime/src/routes/bot/group.rs#L11) |
| [harnessAccess](#harnessaccess) | 5 | [`routes/harnessGit/project.rs#L4`](../crates/codaRuntime/src/routes/harnessGit/project.rs#L4) |
| [harnessToolkit](#harnesstoolkit) | 2 | [`routes/harnessRemote/toolkit.rs#L111`](../crates/codaRuntime/src/routes/harnessRemote/toolkit.rs#L111) |
| [history](#history) | 3 | [`routes/agent/convertHistories.rs#L12`](../crates/codaRuntime/src/routes/agent/convertHistories.rs#L12) |
| [interactions](#interactions) | 1 | [`routes/harnessRelay/bot.rs#L4`](../crates/codaRuntime/src/routes/harnessRelay/bot.rs#L4) |
| [loopback](#loopback) | 1 | [`routes/music/netease.rs#L163`](../crates/codaRuntime/src/routes/music/netease.rs#L163) |
| [management](#management) | 2 | [`routes/harnessRelay/bot.rs#L56`](../crates/codaRuntime/src/routes/harnessRelay/bot.rs#L56) |
| [mcpClient](#mcpclient) | 3 | [`routes/files/clone.rs#L8`](../crates/codaRuntime/src/routes/files/clone.rs#L8) |
| [mcpServer](#mcpserver) | 4 | [`routes/connection/runtime.rs#L13`](../crates/codaRuntime/src/routes/connection/runtime.rs#L13) |
| [media](#media) | 6 | [`routes/ai/generate.rs#L22`](../crates/codaRuntime/src/routes/ai/generate.rs#L22) |
| [memory](#memory) | 10 | [`routes/bot/crud.rs#L586`](../crates/codaRuntime/src/routes/bot/crud.rs#L586) |
| [model](#model) | 12 | [`routes/ai/generate.rs#L27`](../crates/codaRuntime/src/routes/ai/generate.rs#L27) |
| [modelBridge](#modelbridge) | 1 | [`routes/harnessAcp/kernels.rs#L3`](../crates/codaRuntime/src/routes/harnessAcp/kernels.rs#L3) |
| [operationBinding](#operationbinding) | 1 | [`routes/operations.rs#L5`](../crates/codaRuntime/src/routes/operations.rs#L5) |
| [permissionConnector](#permissionconnector) | 2 | [`routes/bot/crud.rs#L1498`](../crates/codaRuntime/src/routes/bot/crud.rs#L1498) |
| [plugins](#plugins) | 10 | [`routes/agent/skills.rs#L8`](../crates/codaRuntime/src/routes/agent/skills.rs#L8) |
| [policy](#policy) | 7 | [`routes/bot/intro.rs#L9`](../crates/codaRuntime/src/routes/bot/intro.rs#L9) |
| [productState](#productstate) | 2 | [`routes/mod.rs#L474`](../crates/codaRuntime/src/routes/mod.rs#L474) |
| [profile](#profile) | 9 | [`routes/bot/crud.rs#L164`](../crates/codaRuntime/src/routes/bot/crud.rs#L164) |
| [qqChatMemory](#qqchatmemory) | 2 | [`routes/plugins/tools.rs#L1096`](../crates/codaRuntime/src/routes/plugins/tools.rs#L1096) |
| [registry](#registry) | 9 | [`routes/browser.rs#L19`](../crates/codaRuntime/src/routes/browser.rs#L19) |
| [remoteDesktop](#remotedesktop) | 1 | [`routes/remoteDesktop.rs#L12`](../crates/codaRuntime/src/routes/remoteDesktop.rs#L12) |
| [request](#request) | 7 | [`routes/harnessRelay/bot.rs#L5`](../crates/codaRuntime/src/routes/harnessRelay/bot.rs#L5) |
| [science](#science) | 9 | [`routes/mod.rs#L258`](../crates/codaRuntime/src/routes/mod.rs#L258) |
| [settings](#settings) | 6 | [`routes/files/audio.rs#L7`](../crates/codaRuntime/src/routes/files/audio.rs#L7) |
| [shell](#shell) | 1 | [`routes/harnessRemote/link.rs#L248`](../crates/codaRuntime/src/routes/harnessRemote/link.rs#L248) |
| [tools](#tools) | 8 | [`routes/bot/memory.rs#L6`](../crates/codaRuntime/src/routes/bot/memory.rs#L6) |
| [turn](#turn) | 75 | [`routes/account.rs#L3`](../crates/codaRuntime/src/routes/account.rs#L3) |
| [turnError](#turnerror) | 3 | [`routes/bot/kernelAccess.rs#L8`](../crates/codaRuntime/src/routes/bot/kernelAccess.rs#L8) |
| [usage](#usage) | 1 | [`routes/usage.rs#L7`](../crates/codaRuntime/src/routes/usage.rs#L7) |
| [workspaceCollab](#workspacecollab) | 7 | [`routes/workspaceCollab/docs.rs#L8`](../crates/codaRuntime/src/routes/workspaceCollab/docs.rs#L8) |
| [workspaceToolkit](#workspacetoolkit) | 2 | [`routes/toolkits.rs#L11`](../crates/codaRuntime/src/routes/toolkits.rs#L11) |

### science

引用本模块（3） · [desktop](#desktop)、[routes](#routes)、[tools](#tools)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`science/toolBridge.rs#L8`](../crates/codaRuntime/src/science/toolBridge.rs#L8) |
| [driver](#driver) | 1 | [`science/toolBridge.rs#L9`](../crates/codaRuntime/src/science/toolBridge.rs#L9) |
| [media](#media) | 1 | [`science/modelBridge.rs#L8`](../crates/codaRuntime/src/science/modelBridge.rs#L8) |
| [memory](#memory) | 2 | [`science/modelBridge.rs#L9`](../crates/codaRuntime/src/science/modelBridge.rs#L9) |
| [model](#model) | 2 | [`science/modelBridge.rs#L10`](../crates/codaRuntime/src/science/modelBridge.rs#L10) |
| [pageControl](#pagecontrol) | 1 | [`science/toolBridge.rs#L12`](../crates/codaRuntime/src/science/toolBridge.rs#L12) |
| [profile](#profile) | 1 | [`science/toolBridge.rs#L13`](../crates/codaRuntime/src/science/toolBridge.rs#L13) |
| [request](#request) | 2 | [`science/modelBridge.rs#L14`](../crates/codaRuntime/src/science/modelBridge.rs#L14) |
| [turnError](#turnerror) | 1 | [`science/modelBridge.rs#L15`](../crates/codaRuntime/src/science/modelBridge.rs#L15) |

### settings

引用本模块（8） · [builtinTools](#builtintools)、[desktop](#desktop)、[mcpServer](#mcpserver)、[mobile](#mobile)、[plugins](#plugins)、[policy](#policy)、[registry](#registry)、[routes](#routes)

未检出对其他顶层模块的显式引用。

### shell

引用本模块（5） · [desktop](#desktop)、[driver](#driver)、[management](#management)、[mcpClient](#mcpclient)、[routes](#routes)

未检出对其他顶层模块的显式引用。

### steering

引用本模块（4） · [desktop](#desktop)、[driver](#driver)、[groupRoom](#grouproom)、[turn](#turn)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`steering.rs#L3`](../crates/codaRuntime/src/steering.rs#L3) |
| [events](#events) | 1 | [`steering.rs#L3`](../crates/codaRuntime/src/steering.rs#L3) |
| [turnError](#turnerror) | 1 | [`steering.rs#L3`](../crates/codaRuntime/src/steering.rs#L3) |

### tools

引用本模块（9） · [approval](#approval)、[builtinTools](#builtintools)、[desktop](#desktop)、[interactions](#interactions)、[management](#management)、[mcpClient](#mcpclient)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [policy](#policy) | 1 | [`tools.rs#L6`](../crates/codaRuntime/src/tools.rs#L6) |
| [profile](#profile) | 1 | [`tools.rs#L8`](../crates/codaRuntime/src/tools.rs#L8) |
| [science](#science) | 1 | [`tools.rs#L135`](../crates/codaRuntime/src/tools.rs#L135) |

### turn

引用本模块（9） · [bot](#bot)、[continuity](#continuity)、[desktop](#desktop)、[dispatch](#dispatch)、[groupRoom](#grouproom)、[management](#management)、[mobile](#mobile)、[operationBinding](#operationbinding)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [delegation](#delegation) | 2 | [`turn/background.rs#L2`](../crates/codaRuntime/src/turn/background.rs#L2) |
| [events](#events) | 3 | [`turn/mod.rs#L12`](../crates/codaRuntime/src/turn/mod.rs#L12) |
| [goal](#goal) | 2 | [`turn/input.rs#L30`](../crates/codaRuntime/src/turn/input.rs#L30) |
| [interactions](#interactions) | 1 | [`turn/mod.rs#L168`](../crates/codaRuntime/src/turn/mod.rs#L168) |
| [media](#media) | 1 | [`turn/mod.rs#L358`](../crates/codaRuntime/src/turn/mod.rs#L358) |
| [request](#request) | 2 | [`turn/mod.rs#L13`](../crates/codaRuntime/src/turn/mod.rs#L13) |
| [steering](#steering) | 2 | [`turn/background.rs#L73`](../crates/codaRuntime/src/turn/background.rs#L73) |
| [turnError](#turnerror) | 2 | [`turn/mod.rs#L38`](../crates/codaRuntime/src/turn/mod.rs#L38) |

### turnError

引用本模块（18） · [bot](#bot)、[context](#context)、[continuity](#continuity)、[desktop](#desktop)、[driver](#driver)、[goal](#goal)、[groupRoom](#grouproom)、[interactions](#interactions)、[management](#management)、[media](#media)、[mobile](#mobile)、[model](#model)、[operationBinding](#operationbinding)、[registry](#registry)、[routes](#routes)、[science](#science)、[steering](#steering)、[turn](#turn)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [goalState](#goalstate) | 1 | [`turnError.rs#L224`](../crates/codaRuntime/src/turnError.rs#L224) |

### usage

引用本模块（2） · [model](#model)、[routes](#routes)

未检出对其他顶层模块的显式引用。

### workspaceCollab

引用本模块（3） · [desktop](#desktop)、[routes](#routes)、[workspaceToolkit](#workspacetoolkit)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [pageControl](#pagecontrol) | 1 | [`workspaceCollab/mod.rs#L10`](../crates/codaRuntime/src/workspaceCollab/mod.rs#L10) |

### workspaceToolkit

引用本模块（4） · [builtinTools](#builtintools)、[desktop](#desktop)、[harnessToolkit](#harnesstoolkit)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`workspaceToolkit/caller.rs#L7`](../crates/codaRuntime/src/workspaceToolkit/caller.rs#L7) |
| [mcpServer](#mcpserver) | 1 | [`workspaceToolkit/mod.rs#L17`](../crates/codaRuntime/src/workspaceToolkit/mod.rs#L17) |
| [privateFile](#privatefile) | 2 | [`workspaceToolkit/grants.rs#L222`](../crates/codaRuntime/src/workspaceToolkit/grants.rs#L222) |
| [workspaceCollab](#workspacecollab) | 2 | [`workspaceToolkit/caller.rs#L8`](../crates/codaRuntime/src/workspaceToolkit/caller.rs#L8) |
