# codaRuntime 依赖索引

[项目全景](./projectMap.md) · [功能入口](./featureMap.md) · [解耦方案](./codaDecouplingPlan.md) · [模块总览](#模块总览) · [拓扑顺序](#拓扑顺序)

本页按 [0.2.9 开发提交](https://github.com/ZASENJC/codabot/commit/d700189902cf2e8e525086dcdf1430fe3f261194) 的 `crates/codaRuntime/src/` 生成。已核对到 `b419bc7d`，该目录内容一致。共 55 个顶层模块、502 个 Rust 文件、285 条跨模块显式引用。此口径下没有环。

## 如何查影响范围

- 从症状出发先查 `bun run map 上下文压缩`，再用 `bun run map --section docs/codaRuntimeDependencies.md context` 读取该模块。标题使用完整模块名，如 `model` 和 `modelBridge`。
- 每节先列**引用本模块**的直接上游，再列**本模块引用**的下游、涉及文件数和一处源码位置。修改公共接口时先核对上游，追实现时沿下游走。示例中的行号固定在该快照。
- 例如改 [turnError](#turnerror) 时，除原有回合处理外，还要核对 [context](#context) 的请求错误映射。运行时所有权、回调和任务取消需另看源码。

## 0.2.9 的变化

相对 `e819ec24`，总边数仍为 285。新增 `context → turnError` 和 `pageControl → interactions`，移除 `routes → docExtract` 和 `usage → pricing`。文档提取已从独立顶层模块转到 [codaDocs](../crates/codaDocs/readme.md)，见[生成路由](../crates/codaRuntime/src/routes/ai/generate.rs)。用量估算入口在 [usage.rs](../crates/codaRuntime/src/usage.rs)。

## 拓扑顺序

层号按最长依赖链计算，每条边从高层指向低层。第 0 层没有指向其他顶层模块的显式引用。启动顺序另见[执行设备与启动](./projectMap.md#从页面到执行设备)。

| 层 | 模块 |
|---:|---|
| 0 | [activity](#activity)、[botIdentity](#botidentity)、[executors](#executors)、[files](#files)、[goalState](#goalstate)、[loopback](#loopback)、[pricing](#pricing)、[privateFile](#privatefile)、[productState](#productstate)、[remoteDesktop](#remotedesktop)、[request](#request)、[settings](#settings)、[shell](#shell)、[usage](#usage) |
| 1 | [events](#events)、[harnessAccess](#harnessaccess)、[policy](#policy)、[turnError](#turnerror) |
| 2 | [bot](#bot)、[history](#history)、[media](#media)、[model](#model)、[profile](#profile) |
| 3 | [context](#context)、[modelBridge](#modelbridge)、[tools](#tools) |
| 4 | [interactions](#interactions) |
| 5 | [approval](#approval)、[pageControl](#pagecontrol) |
| 6 | [mcpServer](#mcpserver)、[memory](#memory)、[steering](#steering)、[workspaceCollab](#workspacecollab) |
| 7 | [driver](#driver)、[permissionConnector](#permissionconnector)、[qqChatMemory](#qqchatmemory)、[workspaceToolkit](#workspacetoolkit) |
| 8 | [browserProtocol](#browserprotocol)、[delegation](#delegation)、[goal](#goal)、[mcpClient](#mcpclient)、[science](#science) |
| 9 | [browserToolkit](#browsertoolkit)、[plugins](#plugins)、[turn](#turn) |
| 10 | [builtinTools](#builtintools)、[groupRoom](#grouproom)、[management](#management)、[operationBinding](#operationbinding) |
| 11 | [dispatch](#dispatch)、[harnessToolkit](#harnesstoolkit) |
| 12 | [registry](#registry) |
| 13 | [desktop](#desktop) |
| 14 | [routes](#routes) |
| 15 | [mobile](#mobile) |

## 模块总览

| 模块 | 文件 | 引用其他模块 | 被其他模块引用 | 层 |
|---|---:|---:|---:|---:|
| [desktop](#desktop) | 44 | 40 | 2 | 13 |
| [routes](#routes) | 131 | 40 | 1 | 14 |
| [registry](#registry) | 15 | 21 | 2 | 12 |
| [builtinTools](#builtintools) | 38 | 19 | 4 | 10 |
| [plugins](#plugins) | 43 | 16 | 4 | 9 |
| [management](#management) | 4 | 14 | 2 | 10 |
| [groupRoom](#grouproom) | 9 | 12 | 2 | 10 |
| [driver](#driver) | 7 | 10 | 12 | 7 |
| [science](#science) | 3 | 9 | 2 | 8 |
| [harnessToolkit](#harnesstoolkit) | 1 | 8 | 1 | 11 |
| [turn](#turn) | 9 | 7 | 7 | 9 |
| [mobile](#mobile) | 5 | 7 | 0 | 15 |
| [approval](#approval) | 7 | 6 | 18 | 5 |
| [permissionConnector](#permissionconnector) | 1 | 6 | 5 | 7 |
| [memory](#memory) | 17 | 5 | 6 | 6 |
| [browserToolkit](#browsertoolkit) | 1 | 5 | 2 | 9 |
| [mcpClient](#mcpclient) | 11 | 5 | 2 | 8 |
| [delegation](#delegation) | 6 | 4 | 6 | 8 |
| [dispatch](#dispatch) | 1 | 4 | 4 | 11 |
| [workspaceToolkit](#workspacetoolkit) | 3 | 4 | 4 | 7 |
| [goal](#goal) | 2 | 4 | 3 | 8 |
| [interactions](#interactions) | 2 | 3 | 8 | 4 |
| [bot](#bot) | 6 | 3 | 5 | 2 |
| [mcpServer](#mcpserver) | 9 | 3 | 5 | 6 |
| [qqChatMemory](#qqchatmemory) | 1 | 3 | 4 | 7 |
| [steering](#steering) | 1 | 3 | 4 | 6 |
| [operationBinding](#operationbinding) | 1 | 3 | 3 | 10 |
| [model](#model) | 5 | 2 | 12 | 2 |
| [profile](#profile) | 2 | 2 | 9 | 2 |
| [tools](#tools) | 3 | 2 | 9 | 3 |
| [history](#history) | 18 | 2 | 8 | 2 |
| [media](#media) | 11 | 2 | 8 | 2 |
| [context](#context) | 7 | 2 | 6 | 3 |
| [pageControl](#pagecontrol) | 1 | 2 | 4 | 5 |
| [turnError](#turnerror) | 1 | 1 | 16 | 1 |
| [policy](#policy) | 6 | 1 | 12 | 1 |
| [events](#events) | 7 | 1 | 8 | 1 |
| [harnessAccess](#harnessaccess) | 2 | 1 | 4 | 1 |
| [workspaceCollab](#workspacecollab) | 2 | 1 | 3 | 6 |
| [browserProtocol](#browserprotocol) | 1 | 1 | 2 | 8 |
| [modelBridge](#modelbridge) | 9 | 1 | 1 | 3 |
| [request](#request) | 3 | 0 | 15 | 0 |
| [settings](#settings) | 1 | 0 | 8 | 0 |
| [privateFile](#privatefile) | 1 | 0 | 7 | 0 |
| [botIdentity](#botidentity) | 1 | 0 | 6 | 0 |
| [files](#files) | 6 | 0 | 5 | 0 |
| [productState](#productstate) | 2 | 0 | 5 | 0 |
| [shell](#shell) | 7 | 0 | 5 | 0 |
| [goalState](#goalstate) | 1 | 0 | 4 | 0 |
| [executors](#executors) | 15 | 0 | 3 | 0 |
| [activity](#activity) | 1 | 0 | 2 | 0 |
| [usage](#usage) | 1 | 0 | 2 | 0 |
| [loopback](#loopback) | 1 | 0 | 1 | 0 |
| [pricing](#pricing) | 1 | 0 | 1 | 0 |
| [remoteDesktop](#remotedesktop) | 8 | 0 | 1 | 0 |

## 复核口径

1. 按 Git 列表顺序取 `crates/codaRuntime/src` 的 Rust 文件，排除入口 `lib.rs`，按首层目录或同名文件分组。所有平台和编译特性合并统计。
2. 掩去注释及字符串、字符字面量，提取 `crate::name`、`crate::{name, ...}` 指向的顶层模块，排除自身。按文件与目标模块去重得到 913 组，再按模块对去重。未展开宏，未解析相对路径及别名，词法扫描可能遗漏或误计。
3. 对每条边记录按 Git 顺序首个命中文件的首个位置。按顺序拼接相对 src 路径、NUL、LF 归一化后的 UTF-8 内容、NUL，求 SHA-256。

`15ff46aea874232741ee7964d6ff7344734141896460be7119459323e6bf7c26`

## 立项分支复扫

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

逐批说明和双读分支的独立对照见[第八批历史快照](https://github.com/ZASENJC/codabot/blob/b419bc7df558dbc37a80ced73039357ff870351b/docs/codaRuntimeDependencies.md)。成对读取已随 [#113](./integration029.md) 合入。

## 各模块引用位置

### activity

引用本模块（2） · [desktop](#desktop)、[groupRoom](#grouproom)

未检出对其他顶层模块的显式引用。

### approval

引用本模块（18） · [browserToolkit](#browsertoolkit)、[builtinTools](#builtintools)、[delegation](#delegation)、[desktop](#desktop)、[driver](#driver)、[goal](#goal)、[groupRoom](#grouproom)、[harnessToolkit](#harnesstoolkit)、[management](#management)、[mcpClient](#mcpclient)、[memory](#memory)、[permissionConnector](#permissionconnector)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)、[science](#science)、[steering](#steering)、[workspaceToolkit](#workspacetoolkit)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [context](#context) | 2 | [`approval/media.rs#L8`][src1] |
| [interactions](#interactions) | 1 | [`approval/mod.rs#L38`][src2] |
| [model](#model) | 1 | [`approval/intent.rs#L2`][src3] |
| [policy](#policy) | 1 | [`approval/mod.rs#L33`][src4] |
| [profile](#profile) | 1 | [`approval/mod.rs#L39`][src5] |
| [tools](#tools) | 2 | [`approval/mod.rs#L40`][src6] |

### bot

引用本模块（5） · [desktop](#desktop)、[permissionConnector](#permissionconnector)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [botIdentity](#botidentity) | 3 | [`bot/files.rs#L3`][src7] |
| [policy](#policy) | 2 | [`bot/characterCard.rs#L3`][src8] |
| [turnError](#turnerror) | 4 | [`bot/avatar.rs#L2`][src9] |

### botIdentity

引用本模块（6） · [bot](#bot)、[builtinTools](#builtintools)、[desktop](#desktop)、[memory](#memory)、[permissionConnector](#permissionconnector)、[registry](#registry)

未检出对其他顶层模块的显式引用。

### browserProtocol

引用本模块（2） · [browserToolkit](#browsertoolkit)、[builtinTools](#builtintools)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [driver](#driver) | 1 | [`browserProtocol.rs#L4`][src10] |

### browserToolkit

引用本模块（2） · [harnessToolkit](#harnesstoolkit)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`browserToolkit/mod.rs#L358`][src11] |
| [browserProtocol](#browserprotocol) | 1 | [`browserToolkit/mod.rs#L9`][src12] |
| [executors](#executors) | 1 | [`browserToolkit/mod.rs#L12`][src13] |
| [harnessAccess](#harnessaccess) | 1 | [`browserToolkit/mod.rs#L17`][src14] |
| [mcpServer](#mcpserver) | 1 | [`browserToolkit/mod.rs#L13`][src15] |

### builtinTools

引用本模块（4） · [desktop](#desktop)、[harnessToolkit](#harnesstoolkit)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 7 | [`builtinTools/browser.rs#L9`][src16] |
| [botIdentity](#botidentity) | 1 | [`builtinTools/permissionConnector.rs#L175`][src17] |
| [browserProtocol](#browserprotocol) | 2 | [`builtinTools/browser.rs#L7`][src18] |
| [driver](#driver) | 14 | [`builtinTools/askUser.rs#L4`][src19] |
| [files](#files) | 5 | [`builtinTools/biliEyes.rs#L19`][src20] |
| [harnessAccess](#harnessaccess) | 1 | [`builtinTools/harnessRemoteCaller.rs#L14`][src21] |
| [interactions](#interactions) | 2 | [`builtinTools/canvas.rs#L6`][src22] |
| [media](#media) | 1 | [`builtinTools/mediaGeneration/operations.rs#L2`][src23] |
| [model](#model) | 2 | [`builtinTools/browserAgent.rs#L15`][src24] |
| [permissionConnector](#permissionconnector) | 1 | [`builtinTools/permissionConnector.rs#L12`][src25] |
| [plugins](#plugins) | 14 | [`builtinTools/askUser.rs#L4`][src26] |
| [policy](#policy) | 1 | [`builtinTools/permissionConnector.rs#L13`][src27] |
| [privateFile](#privatefile) | 1 | [`builtinTools/files.rs#L17`][src28] |
| [productState](#productstate) | 1 | [`builtinTools/harnessRemoteCaller.rs#L69`][src29] |
| [profile](#profile) | 1 | [`builtinTools/workspace.rs#L17`][src30] |
| [qqChatMemory](#qqchatmemory) | 1 | [`builtinTools/qqOfficial.rs#L444`][src31] |
| [settings](#settings) | 1 | [`builtinTools/qqOfficial/connection.rs#L36`][src32] |
| [tools](#tools) | 2 | [`builtinTools/askUser.rs#L4`][src33] |
| [workspaceToolkit](#workspacetoolkit) | 1 | [`builtinTools/workspace.rs#L18`][src34] |

### context

引用本模块（6） · [approval](#approval)、[desktop](#desktop)、[driver](#driver)、[groupRoom](#grouproom)、[management](#management)、[mcpClient](#mcpclient)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [model](#model) | 2 | [`context/compact.rs#L136`][src35] |
| [turnError](#turnerror) | 1 | [`context/request.rs#L498`][src36] |

### delegation

引用本模块（6） · [desktop](#desktop)、[dispatch](#dispatch)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)、[turn](#turn)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`delegation/mod.rs#L9`][src37] |
| [driver](#driver) | 1 | [`delegation/tools.rs#L2`][src38] |
| [history](#history) | 3 | [`delegation/background.rs#L74`][src39] |
| [request](#request) | 1 | [`delegation/background.rs#L39`][src40] |

### desktop

引用本模块（2） · [mobile](#mobile)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [activity](#activity) | 2 | [`desktop/execution.rs#L742`][src41] |
| [approval](#approval) | 15 | [`desktop/catalog.rs#L13`][src42] |
| [bot](#bot) | 2 | [`desktop/mod.rs#L84`][src43] |
| [botIdentity](#botidentity) | 3 | [`desktop/groupMember.rs#L73`][src44] |
| [builtinTools](#builtintools) | 6 | [`desktop/catalog/active.rs#L167`][src45] |
| [context](#context) | 3 | [`desktop/execution.rs#L10`][src46] |
| [delegation](#delegation) | 8 | [`desktop/background.rs#L4`][src47] |
| [dispatch](#dispatch) | 6 | [`desktop/background.rs#L5`][src48] |
| [driver](#driver) | 8 | [`desktop/catalog.rs#L15`][src49] |
| [events](#events) | 1 | [`desktop/execution.rs#L16`][src50] |
| [executors](#executors) | 5 | [`desktop/execution.rs#L543`][src51] |
| [files](#files) | 6 | [`desktop/catalog.rs#L16`][src52] |
| [goal](#goal) | 8 | [`desktop/catalog.rs#L67`][src53] |
| [groupRoom](#grouproom) | 3 | [`desktop/groupMember.rs#L6`][src54] |
| [history](#history) | 13 | [`desktop/background.rs#L6`][src55] |
| [interactions](#interactions) | 6 | [`desktop/catalog.rs#L17`][src56] |
| [management](#management) | 2 | [`desktop/mod.rs#L36`][src57] |
| [mcpClient](#mcpclient) | 1 | [`desktop/mod.rs#L80`][src58] |
| [mcpServer](#mcpserver) | 1 | [`desktop/mcpSource.rs#L13`][src59] |
| [media](#media) | 3 | [`desktop/mcpSource/workspace.rs#L8`][src60] |
| [memory](#memory) | 10 | [`desktop/catalog.rs#L18`][src61] |
| [model](#model) | 12 | [`desktop/catalog.rs#L19`][src62] |
| [operationBinding](#operationbinding) | 1 | [`desktop/operations.rs#L4`][src63] |
| [permissionConnector](#permissionconnector) | 3 | [`desktop/execution.rs#L584`][src64] |
| [plugins](#plugins) | 8 | [`desktop/background.rs#L7`][src65] |
| [policy](#policy) | 13 | [`desktop/catalog.rs#L20`][src66] |
| [productState](#productstate) | 2 | [`desktop/execution/preparation.rs#L535`][src67] |
| [profile](#profile) | 16 | [`desktop/catalog.rs#L21`][src68] |
| [qqChatMemory](#qqchatmemory) | 3 | [`desktop/memory/consolidate.rs#L199`][src69] |
| [registry](#registry) | 14 | [`desktop/catalog.rs#L22`][src70] |
| [request](#request) | 5 | [`desktop/catalog.rs#L23`][src71] |
| [science](#science) | 4 | [`desktop/catalog/active.rs#L255`][src72] |
| [settings](#settings) | 7 | [`desktop/background.rs#L15`][src73] |
| [shell](#shell) | 3 | [`desktop/catalog.rs#L69`][src74] |
| [steering](#steering) | 1 | [`desktop/execution.rs#L691`][src75] |
| [tools](#tools) | 12 | [`desktop/catalog.rs#L24`][src76] |
| [turn](#turn) | 8 | [`desktop/children.rs#L5`][src77] |
| [turnError](#turnerror) | 2 | [`desktop/mod.rs#L519`][src78] |
| [workspaceCollab](#workspacecollab) | 2 | [`desktop/mod.rs#L103`][src79] |
| [workspaceToolkit](#workspacetoolkit) | 1 | [`desktop/toolAccess.rs#L11`][src80] |

### dispatch

引用本模块（4） · [desktop](#desktop)、[mobile](#mobile)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [delegation](#delegation) | 1 | [`dispatch.rs#L367`][src81] |
| [management](#management) | 1 | [`dispatch.rs#L3`][src82] |
| [request](#request) | 1 | [`dispatch.rs#L4`][src83] |
| [turn](#turn) | 1 | [`dispatch.rs#L5`][src84] |

### driver

引用本模块（12） · [browserProtocol](#browserprotocol)、[builtinTools](#builtintools)、[delegation](#delegation)、[desktop](#desktop)、[goal](#goal)、[groupRoom](#grouproom)、[management](#management)、[mcpClient](#mcpclient)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)、[science](#science)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 4 | [`driver/history.rs#L3`][src85] |
| [context](#context) | 3 | [`driver/mod.rs#L11`][src86] |
| [events](#events) | 2 | [`driver/mod.rs#L15`][src87] |
| [files](#files) | 2 | [`driver/native.rs#L4`][src88] |
| [history](#history) | 3 | [`driver/history.rs#L4`][src89] |
| [memory](#memory) | 1 | [`driver/native.rs#L5`][src90] |
| [model](#model) | 1 | [`driver/mod.rs#L17`][src91] |
| [shell](#shell) | 1 | [`driver/native.rs#L6`][src92] |
| [steering](#steering) | 2 | [`driver/history.rs#L5`][src93] |
| [turnError](#turnerror) | 2 | [`driver/mod.rs#L41`][src94] |

### events

引用本模块（8） · [desktop](#desktop)、[driver](#driver)、[groupRoom](#grouproom)、[history](#history)、[management](#management)、[routes](#routes)、[steering](#steering)、[turn](#turn)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [goalState](#goalstate) | 1 | [`events/result.rs#L113`][src95] |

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
| [approval](#approval) | 2 | [`goal/mod.rs#L11`][src96] |
| [driver](#driver) | 1 | [`goal/mod.rs#L12`][src97] |
| [goalState](#goalstate) | 1 | [`goal/mod.rs#L5`][src98] |
| [turnError](#turnerror) | 1 | [`goal/mod.rs#L13`][src99] |

### goalState

引用本模块（4） · [events](#events)、[goal](#goal)、[history](#history)、[turnError](#turnerror)

未检出对其他顶层模块的显式引用。

### groupRoom

引用本模块（2） · [desktop](#desktop)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [activity](#activity) | 2 | [`groupRoom/host.rs#L3`][src100] |
| [approval](#approval) | 3 | [`groupRoom/mod.rs#L19`][src101] |
| [context](#context) | 2 | [`groupRoom/input.rs#L101`][src102] |
| [driver](#driver) | 2 | [`groupRoom/tools.rs#L12`][src103] |
| [events](#events) | 2 | [`groupRoom/mod.rs#L21`][src104] |
| [history](#history) | 6 | [`groupRoom/input.rs#L8`][src105] |
| [interactions](#interactions) | 2 | [`groupRoom/host.rs#L3`][src106] |
| [policy](#policy) | 2 | [`groupRoom/input.rs#L8`][src107] |
| [request](#request) | 3 | [`groupRoom/mod.rs#L20`][src108] |
| [steering](#steering) | 1 | [`groupRoom/worker.rs#L35`][src109] |
| [turn](#turn) | 1 | [`groupRoom/mod.rs#L26`][src110] |
| [turnError](#turnerror) | 1 | [`groupRoom/worker.rs#L1052`][src111] |

### harnessAccess

引用本模块（4） · [browserToolkit](#browsertoolkit)、[builtinTools](#builtintools)、[harnessToolkit](#harnesstoolkit)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [privateFile](#privatefile) | 1 | [`harnessAccess/mod.rs#L261`][src112] |

### harnessToolkit

引用本模块（1） · [routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`harnessToolkit/mod.rs#L259`][src113] |
| [browserToolkit](#browsertoolkit) | 1 | [`harnessToolkit/mod.rs#L290`][src114] |
| [builtinTools](#builtintools) | 1 | [`harnessToolkit/mod.rs#L9`][src115] |
| [harnessAccess](#harnessaccess) | 1 | [`harnessToolkit/mod.rs#L10`][src116] |
| [mcpServer](#mcpserver) | 1 | [`harnessToolkit/mod.rs#L11`][src117] |
| [privateFile](#privatefile) | 1 | [`harnessToolkit/mod.rs#L103`][src118] |
| [productState](#productstate) | 1 | [`harnessToolkit/mod.rs#L69`][src119] |
| [workspaceToolkit](#workspacetoolkit) | 1 | [`harnessToolkit/mod.rs#L288`][src120] |

### history

引用本模块（8） · [delegation](#delegation)、[desktop](#desktop)、[driver](#driver)、[groupRoom](#grouproom)、[management](#management)、[memory](#memory)、[plugins](#plugins)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [events](#events) | 1 | [`history/work/messages.rs#L156`][src121] |
| [goalState](#goalstate) | 2 | [`history/work/messages.rs#L117`][src122] |

### interactions

引用本模块（8） · [approval](#approval)、[builtinTools](#builtintools)、[desktop](#desktop)、[groupRoom](#grouproom)、[management](#management)、[pageControl](#pagecontrol)、[plugins](#plugins)、[registry](#registry)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [request](#request) | 1 | [`interactions.rs#L41`][src123] |
| [tools](#tools) | 1 | [`interactions.rs#L9`][src124] |
| [turnError](#turnerror) | 1 | [`interactions.rs#L9`][src125] |

### loopback

引用本模块（1） · [routes](#routes)

未检出对其他顶层模块的显式引用。

### management

引用本模块（2） · [desktop](#desktop)、[dispatch](#dispatch)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`management/single.rs#L4`][src126] |
| [context](#context) | 2 | [`management/mod.rs#L628`][src127] |
| [driver](#driver) | 2 | [`management/mod.rs#L628`][src128] |
| [events](#events) | 1 | [`management/single.rs#L7`][src129] |
| [goal](#goal) | 1 | [`management/mod.rs#L271`][src130] |
| [history](#history) | 3 | [`management/input.rs#L5`][src131] |
| [interactions](#interactions) | 3 | [`management/callbacks.rs#L4`][src132] |
| [model](#model) | 1 | [`management/single.rs#L9`][src133] |
| [profile](#profile) | 1 | [`management/single.rs#L10`][src134] |
| [request](#request) | 3 | [`management/callbacks.rs#L3`][src135] |
| [shell](#shell) | 1 | [`management/mod.rs#L191`][src136] |
| [tools](#tools) | 1 | [`management/single.rs#L11`][src137] |
| [turn](#turn) | 1 | [`management/single.rs#L12`][src138] |
| [turnError](#turnerror) | 2 | [`management/mod.rs#L14`][src139] |

### mcpClient

引用本模块（2） · [desktop](#desktop)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`mcpClient/tools.rs#L9`][src140] |
| [context](#context) | 1 | [`mcpClient/tools.rs#L10`][src141] |
| [driver](#driver) | 1 | [`mcpClient/tools.rs#L11`][src142] |
| [shell](#shell) | 1 | [`mcpClient/stdio.rs#L207`][src143] |
| [tools](#tools) | 2 | [`mcpClient/config.rs#L3`][src144] |

### mcpServer

引用本模块（5） · [browserToolkit](#browsertoolkit)、[desktop](#desktop)、[harnessToolkit](#harnesstoolkit)、[routes](#routes)、[workspaceToolkit](#workspacetoolkit)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [pageControl](#pagecontrol) | 3 | [`mcpServer/access.rs#L5`][src145] |
| [request](#request) | 3 | [`mcpServer/control.rs#L5`][src146] |
| [settings](#settings) | 1 | [`mcpServer/access.rs#L5`][src147] |

### media

引用本模块（8） · [builtinTools](#builtintools)、[desktop](#desktop)、[mobile](#mobile)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)、[science](#science)、[turn](#turn)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [pricing](#pricing) | 1 | [`media/validation.rs#L327`][src148] |
| [turnError](#turnerror) | 1 | [`media/tasks.rs#L31`][src149] |

### memory

引用本模块（6） · [desktop](#desktop)、[driver](#driver)、[permissionConnector](#permissionconnector)、[qqChatMemory](#qqchatmemory)、[routes](#routes)、[science](#science)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 2 | [`memory/consolidate.rs#L9`][src150] |
| [botIdentity](#botidentity) | 1 | [`memory/archive.rs#L106`][src151] |
| [history](#history) | 2 | [`memory/sidecar/batch.rs#L8`][src152] |
| [model](#model) | 3 | [`memory/consolidate.rs#L10`][src153] |
| [policy](#policy) | 3 | [`memory/consolidate.rs#L11`][src154] |

### mobile

引用本模块（0） · 无

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [desktop](#desktop) | 5 | [`mobile/exports.rs#L9`][src155] |
| [dispatch](#dispatch) | 5 | [`mobile/exports.rs#L9`][src156] |
| [media](#media) | 1 | [`mobile/mod.rs#L14`][src157] |
| [model](#model) | 1 | [`mobile/mod.rs#L15`][src158] |
| [routes](#routes) | 2 | [`mobile/gateway.rs#L17`][src159] |
| [settings](#settings) | 1 | [`mobile/mod.rs#L20`][src160] |
| [turn](#turn) | 2 | [`mobile/mod.rs#L21`][src161] |

### model

引用本模块（12） · [approval](#approval)、[builtinTools](#builtintools)、[context](#context)、[desktop](#desktop)、[driver](#driver)、[management](#management)、[memory](#memory)、[mobile](#mobile)、[modelBridge](#modelbridge)、[plugins](#plugins)、[routes](#routes)、[science](#science)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [turnError](#turnerror) | 1 | [`model/project.rs#L3`][src162] |
| [usage](#usage) | 2 | [`model/mod.rs#L205`][src163] |

### modelBridge

引用本模块（1） · [routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [model](#model) | 5 | [`modelBridge/catalog.rs#L5`][src164] |

### operationBinding

引用本模块（3） · [desktop](#desktop)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [request](#request) | 1 | [`operationBinding.rs#L3`][src165] |
| [turn](#turn) | 1 | [`operationBinding.rs#L3`][src166] |
| [turnError](#turnerror) | 1 | [`operationBinding.rs#L3`][src167] |

### pageControl

引用本模块（4） · [mcpServer](#mcpserver)、[registry](#registry)、[science](#science)、[workspaceCollab](#workspacecollab)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [interactions](#interactions) | 1 | [`pageControl.rs#L7`][src168] |
| [request](#request) | 1 | [`pageControl.rs#L7`][src169] |

### permissionConnector

引用本模块（5） · [builtinTools](#builtintools)、[desktop](#desktop)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`permissionConnector.rs#L11`][src170] |
| [bot](#bot) | 1 | [`permissionConnector.rs#L12`][src171] |
| [botIdentity](#botidentity) | 1 | [`permissionConnector.rs#L13`][src172] |
| [memory](#memory) | 1 | [`permissionConnector.rs#L14`][src173] |
| [policy](#policy) | 1 | [`permissionConnector.rs#L15`][src174] |
| [privateFile](#privatefile) | 1 | [`permissionConnector.rs#L333`][src175] |

### plugins

引用本模块（4） · [builtinTools](#builtintools)、[desktop](#desktop)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 6 | [`plugins/builtin.rs#L11`][src176] |
| [bot](#bot) | 1 | [`plugins/background/mod.rs#L13`][src177] |
| [delegation](#delegation) | 1 | [`plugins/background/qqOfficial.rs#L23`][src178] |
| [driver](#driver) | 2 | [`plugins/builtin.rs#L12`][src179] |
| [files](#files) | 4 | [`plugins/executor.rs#L9`][src180] |
| [history](#history) | 1 | [`plugins/services/mailbox.rs#L9`][src181] |
| [interactions](#interactions) | 4 | [`plugins/builtin.rs#L13`][src182] |
| [media](#media) | 3 | [`plugins/services.rs#L160`][src183] |
| [model](#model) | 3 | [`plugins/builtin.rs#L100`][src184] |
| [permissionConnector](#permissionconnector) | 3 | [`plugins/background/mod.rs#L14`][src185] |
| [policy](#policy) | 2 | [`plugins/installer.rs#L23`][src186] |
| [privateFile](#privatefile) | 3 | [`plugins/builtinState.rs#L6`][src187] |
| [profile](#profile) | 1 | [`plugins/toolAccess.rs#L5`][src188] |
| [qqChatMemory](#qqchatmemory) | 1 | [`plugins/background/qqOfficial.rs#L26`][src189] |
| [settings](#settings) | 3 | [`plugins/background/mod.rs#L19`][src190] |
| [tools](#tools) | 2 | [`plugins/services/schema.rs#L3`][src191] |

### policy

引用本模块（12） · [approval](#approval)、[bot](#bot)、[builtinTools](#builtintools)、[desktop](#desktop)、[groupRoom](#grouproom)、[memory](#memory)、[permissionConnector](#permissionconnector)、[plugins](#plugins)、[profile](#profile)、[registry](#registry)、[routes](#routes)、[tools](#tools)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [settings](#settings) | 1 | [`policy/protection.rs#L3`][src192] |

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
| [policy](#policy) | 2 | [`profile.rs#L5`][src193] |
| [request](#request) | 1 | [`profile.rs#L69`][src194] |

### qqChatMemory

引用本模块（4） · [builtinTools](#builtintools)、[desktop](#desktop)、[plugins](#plugins)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [memory](#memory) | 1 | [`qqChatMemory.rs#L7`][src195] |
| [privateFile](#privatefile) | 1 | [`qqChatMemory.rs#L329`][src196] |
| [request](#request) | 1 | [`qqChatMemory.rs#L8`][src197] |

### registry

引用本模块（2） · [desktop](#desktop)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 7 | [`registry/collab/messaging.rs#L10`][src198] |
| [bot](#bot) | 3 | [`registry/collab/descriptors.rs#L2`][src199] |
| [botIdentity](#botidentity) | 1 | [`registry/collab/manage.rs#L337`][src200] |
| [builtinTools](#builtintools) | 3 | [`registry/collab/manage.rs#L598`][src201] |
| [delegation](#delegation) | 3 | [`registry/collab/messaging.rs#L11`][src202] |
| [dispatch](#dispatch) | 2 | [`registry/collab/messaging.rs#L12`][src203] |
| [driver](#driver) | 6 | [`registry/collab/messaging.rs#L13`][src204] |
| [files](#files) | 2 | [`registry/discovery.rs#L4`][src205] |
| [interactions](#interactions) | 3 | [`registry/collab/mod.rs#L14`][src206] |
| [media](#media) | 1 | [`registry/media.rs#L12`][src207] |
| [operationBinding](#operationbinding) | 1 | [`registry/operations.rs#L12`][src208] |
| [pageControl](#pagecontrol) | 2 | [`registry/control.rs#L3`][src209] |
| [permissionConnector](#permissionconnector) | 1 | [`registry/collab/manage.rs#L335`][src210] |
| [plugins](#plugins) | 7 | [`registry/collab/manage.rs#L642`][src211] |
| [policy](#policy) | 3 | [`registry/collab/messaging.rs#L14`][src212] |
| [productState](#productstate) | 1 | [`registry/discovery.rs#L104`][src213] |
| [profile](#profile) | 5 | [`registry/collab/manage.rs#L604`][src214] |
| [request](#request) | 3 | [`registry/control.rs#L6`][src215] |
| [settings](#settings) | 4 | [`registry/collab/manage.rs#L597`][src216] |
| [tools](#tools) | 3 | [`registry/discovery.rs#L10`][src217] |
| [turnError](#turnerror) | 1 | [`registry/collab/manage.rs#L342`][src218] |

### remoteDesktop

引用本模块（1） · [routes](#routes)

未检出对其他顶层模块的显式引用。

### request

引用本模块（15） · [delegation](#delegation)、[desktop](#desktop)、[dispatch](#dispatch)、[groupRoom](#grouproom)、[interactions](#interactions)、[management](#management)、[mcpServer](#mcpserver)、[operationBinding](#operationbinding)、[pageControl](#pagecontrol)、[profile](#profile)、[qqChatMemory](#qqchatmemory)、[registry](#registry)、[routes](#routes)、[science](#science)、[turn](#turn)

未检出对其他顶层模块的显式引用。

### routes

引用本模块（1） · [mobile](#mobile)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 5 | [`routes/science/chat.rs#L22`][src219] |
| [bot](#bot) | 2 | [`routes/bot/crud.rs#L2`][src220] |
| [browserToolkit](#browsertoolkit) | 1 | [`routes/toolkits.rs#L7`][src221] |
| [builtinTools](#builtintools) | 5 | [`routes/bot/crud.rs#L482`][src222] |
| [delegation](#delegation) | 3 | [`routes/bot/scheduler.rs#L16`][src223] |
| [desktop](#desktop) | 20 | [`routes/ai/generate.rs#L20`][src224] |
| [dispatch](#dispatch) | 41 | [`routes/account.rs#L3`][src225] |
| [driver](#driver) | 1 | [`routes/science/chat.rs#L27`][src226] |
| [events](#events) | 6 | [`routes/docs/mod.rs#L20`][src227] |
| [executors](#executors) | 8 | [`routes/audio.rs#L14`][src228] |
| [groupRoom](#grouproom) | 2 | [`routes/bot/group.rs#L11`][src229] |
| [harnessAccess](#harnessaccess) | 3 | [`routes/harnessRemote/link.rs#L242`][src230] |
| [harnessToolkit](#harnesstoolkit) | 2 | [`routes/harnessRemote/toolkit.rs#L111`][src231] |
| [history](#history) | 2 | [`routes/agent/convertHistories.rs#L12`][src232] |
| [loopback](#loopback) | 1 | [`routes/music/netease.rs#L163`][src233] |
| [mcpClient](#mcpclient) | 3 | [`routes/files/clone.rs#L8`][src234] |
| [mcpServer](#mcpserver) | 4 | [`routes/connection/runtime.rs#L13`][src235] |
| [media](#media) | 6 | [`routes/ai/generate.rs#L22`][src236] |
| [memory](#memory) | 9 | [`routes/bot/crud.rs#L573`][src237] |
| [model](#model) | 12 | [`routes/ai/generate.rs#L27`][src238] |
| [modelBridge](#modelbridge) | 1 | [`routes/harnessAcp/kernels.rs#L3`][src239] |
| [operationBinding](#operationbinding) | 1 | [`routes/operations.rs#L5`][src240] |
| [permissionConnector](#permissionconnector) | 2 | [`routes/bot/crud.rs#L1479`][src241] |
| [plugins](#plugins) | 10 | [`routes/agent/skills.rs#L8`][src242] |
| [policy](#policy) | 7 | [`routes/bot/intro.rs#L9`][src243] |
| [productState](#productstate) | 2 | [`routes/mod.rs#L462`][src244] |
| [profile](#profile) | 9 | [`routes/bot/crud.rs#L164`][src245] |
| [qqChatMemory](#qqchatmemory) | 2 | [`routes/plugins/tools.rs#L1096`][src246] |
| [registry](#registry) | 7 | [`routes/browser.rs#L19`][src247] |
| [remoteDesktop](#remotedesktop) | 1 | [`routes/remoteDesktop.rs#L12`][src248] |
| [request](#request) | 4 | [`routes/mcp/mod.rs#L10`][src249] |
| [science](#science) | 9 | [`routes/mod.rs#L252`][src250] |
| [settings](#settings) | 5 | [`routes/files/audio.rs#L7`][src251] |
| [shell](#shell) | 1 | [`routes/harnessRemote/link.rs#L248`][src252] |
| [tools](#tools) | 8 | [`routes/bot/memory.rs#L6`][src253] |
| [turn](#turn) | 71 | [`routes/account.rs#L3`][src254] |
| [turnError](#turnerror) | 1 | [`routes/music/mod.rs#L16`][src255] |
| [usage](#usage) | 1 | [`routes/usage.rs#L7`][src256] |
| [workspaceCollab](#workspacecollab) | 7 | [`routes/workspaceCollab/docs.rs#L8`][src257] |
| [workspaceToolkit](#workspacetoolkit) | 2 | [`routes/toolkits.rs#L11`][src258] |

### science

引用本模块（2） · [desktop](#desktop)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`science/toolBridge.rs#L8`][src259] |
| [driver](#driver) | 1 | [`science/toolBridge.rs#L9`][src260] |
| [media](#media) | 1 | [`science/modelBridge.rs#L8`][src261] |
| [memory](#memory) | 2 | [`science/modelBridge.rs#L9`][src262] |
| [model](#model) | 2 | [`science/modelBridge.rs#L10`][src263] |
| [pageControl](#pagecontrol) | 1 | [`science/toolBridge.rs#L12`][src264] |
| [profile](#profile) | 1 | [`science/toolBridge.rs#L13`][src265] |
| [request](#request) | 2 | [`science/modelBridge.rs#L14`][src266] |
| [turnError](#turnerror) | 1 | [`science/modelBridge.rs#L15`][src267] |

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
| [approval](#approval) | 1 | [`steering.rs#L3`][src268] |
| [events](#events) | 1 | [`steering.rs#L3`][src269] |
| [turnError](#turnerror) | 1 | [`steering.rs#L3`][src270] |

### tools

引用本模块（9） · [approval](#approval)、[builtinTools](#builtintools)、[desktop](#desktop)、[interactions](#interactions)、[management](#management)、[mcpClient](#mcpclient)、[plugins](#plugins)、[registry](#registry)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [policy](#policy) | 1 | [`tools.rs#L6`][src271] |
| [profile](#profile) | 1 | [`tools.rs#L7`][src272] |

### turn

引用本模块（7） · [desktop](#desktop)、[dispatch](#dispatch)、[groupRoom](#grouproom)、[management](#management)、[mobile](#mobile)、[operationBinding](#operationbinding)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [delegation](#delegation) | 2 | [`turn/background.rs#L2`][src273] |
| [events](#events) | 3 | [`turn/mod.rs#L13`][src274] |
| [goal](#goal) | 2 | [`turn/input.rs#L26`][src275] |
| [media](#media) | 1 | [`turn/mod.rs#L346`][src276] |
| [request](#request) | 2 | [`turn/mod.rs#L12`][src277] |
| [steering](#steering) | 2 | [`turn/background.rs#L72`][src278] |
| [turnError](#turnerror) | 2 | [`turn/mod.rs#L38`][src279] |

### turnError

引用本模块（16） · [bot](#bot)、[context](#context)、[desktop](#desktop)、[driver](#driver)、[goal](#goal)、[groupRoom](#grouproom)、[interactions](#interactions)、[management](#management)、[media](#media)、[model](#model)、[operationBinding](#operationbinding)、[registry](#registry)、[routes](#routes)、[science](#science)、[steering](#steering)、[turn](#turn)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [goalState](#goalstate) | 1 | [`turnError.rs#L224`][src280] |

### usage

引用本模块（2） · [model](#model)、[routes](#routes)

未检出对其他顶层模块的显式引用。

### workspaceCollab

引用本模块（3） · [desktop](#desktop)、[routes](#routes)、[workspaceToolkit](#workspacetoolkit)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [pageControl](#pagecontrol) | 1 | [`workspaceCollab/mod.rs#L10`][src281] |

### workspaceToolkit

引用本模块（4） · [builtinTools](#builtintools)、[desktop](#desktop)、[harnessToolkit](#harnesstoolkit)、[routes](#routes)

| 本模块引用 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [approval](#approval) | 1 | [`workspaceToolkit/caller.rs#L7`][src282] |
| [mcpServer](#mcpserver) | 1 | [`workspaceToolkit/mod.rs#L17`][src283] |
| [privateFile](#privatefile) | 2 | [`workspaceToolkit/grants.rs#L222`][src284] |
| [workspaceCollab](#workspacecollab) | 2 | [`workspaceToolkit/caller.rs#L8`][src285] |

## 源码链接

上表的文件链接均指向同一提交，便于复核。

[src1]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/approval/media.rs#L8
[src2]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/approval/mod.rs#L38
[src3]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/approval/intent.rs#L2
[src4]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/approval/mod.rs#L33
[src5]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/approval/mod.rs#L39
[src6]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/approval/mod.rs#L40
[src7]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/bot/files.rs#L3
[src8]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/bot/characterCard.rs#L3
[src9]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/bot/avatar.rs#L2
[src10]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/browserProtocol.rs#L4
[src11]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/browserToolkit/mod.rs#L358
[src12]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/browserToolkit/mod.rs#L9
[src13]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/browserToolkit/mod.rs#L12
[src14]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/browserToolkit/mod.rs#L17
[src15]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/browserToolkit/mod.rs#L13
[src16]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/browser.rs#L9
[src17]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/permissionConnector.rs#L175
[src18]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/browser.rs#L7
[src19]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/askUser.rs#L4
[src20]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/biliEyes.rs#L19
[src21]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/harnessRemoteCaller.rs#L14
[src22]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/canvas.rs#L6
[src23]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/mediaGeneration/operations.rs#L2
[src24]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/browserAgent.rs#L15
[src25]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/permissionConnector.rs#L12
[src26]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/askUser.rs#L4
[src27]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/permissionConnector.rs#L13
[src28]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/files.rs#L17
[src29]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/harnessRemoteCaller.rs#L69
[src30]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/workspace.rs#L17
[src31]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/qqOfficial.rs#L444
[src32]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/qqOfficial/connection.rs#L36
[src33]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/askUser.rs#L4
[src34]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/builtinTools/workspace.rs#L18
[src35]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/context/compact.rs#L136
[src36]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/context/request.rs#L498
[src37]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/delegation/mod.rs#L9
[src38]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/delegation/tools.rs#L2
[src39]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/delegation/background.rs#L74
[src40]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/delegation/background.rs#L39
[src41]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/execution.rs#L742
[src42]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog.rs#L13
[src43]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/mod.rs#L84
[src44]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/groupMember.rs#L73
[src45]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog/active.rs#L167
[src46]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/execution.rs#L10
[src47]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/background.rs#L4
[src48]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/background.rs#L5
[src49]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog.rs#L15
[src50]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/execution.rs#L16
[src51]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/execution.rs#L543
[src52]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog.rs#L16
[src53]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog.rs#L67
[src54]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/groupMember.rs#L6
[src55]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/background.rs#L6
[src56]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog.rs#L17
[src57]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/mod.rs#L36
[src58]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/mod.rs#L80
[src59]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/mcpSource.rs#L13
[src60]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/mcpSource/workspace.rs#L8
[src61]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog.rs#L18
[src62]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog.rs#L19
[src63]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/operations.rs#L4
[src64]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/execution.rs#L584
[src65]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/background.rs#L7
[src66]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog.rs#L20
[src67]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/execution/preparation.rs#L535
[src68]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog.rs#L21
[src69]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/memory/consolidate.rs#L199
[src70]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog.rs#L22
[src71]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog.rs#L23
[src72]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog/active.rs#L255
[src73]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/background.rs#L15
[src74]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog.rs#L69
[src75]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/execution.rs#L691
[src76]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/catalog.rs#L24
[src77]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/children.rs#L5
[src78]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/mod.rs#L519
[src79]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/mod.rs#L103
[src80]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/desktop/toolAccess.rs#L11
[src81]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/dispatch.rs#L367
[src82]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/dispatch.rs#L3
[src83]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/dispatch.rs#L4
[src84]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/dispatch.rs#L5
[src85]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/driver/history.rs#L3
[src86]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/driver/mod.rs#L11
[src87]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/driver/mod.rs#L15
[src88]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/driver/native.rs#L4
[src89]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/driver/history.rs#L4
[src90]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/driver/native.rs#L5
[src91]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/driver/mod.rs#L17
[src92]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/driver/native.rs#L6
[src93]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/driver/history.rs#L5
[src94]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/driver/mod.rs#L41
[src95]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/events/result.rs#L113
[src96]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/goal/mod.rs#L11
[src97]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/goal/mod.rs#L12
[src98]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/goal/mod.rs#L5
[src99]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/goal/mod.rs#L13
[src100]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/groupRoom/host.rs#L3
[src101]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/groupRoom/mod.rs#L19
[src102]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/groupRoom/input.rs#L101
[src103]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/groupRoom/tools.rs#L12
[src104]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/groupRoom/mod.rs#L21
[src105]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/groupRoom/input.rs#L8
[src106]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/groupRoom/host.rs#L3
[src107]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/groupRoom/input.rs#L8
[src108]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/groupRoom/mod.rs#L20
[src109]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/groupRoom/worker.rs#L35
[src110]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/groupRoom/mod.rs#L26
[src111]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/groupRoom/worker.rs#L1052
[src112]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/harnessAccess/mod.rs#L261
[src113]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/harnessToolkit/mod.rs#L259
[src114]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/harnessToolkit/mod.rs#L290
[src115]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/harnessToolkit/mod.rs#L9
[src116]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/harnessToolkit/mod.rs#L10
[src117]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/harnessToolkit/mod.rs#L11
[src118]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/harnessToolkit/mod.rs#L103
[src119]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/harnessToolkit/mod.rs#L69
[src120]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/harnessToolkit/mod.rs#L288
[src121]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/history/work/messages.rs#L156
[src122]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/history/work/messages.rs#L117
[src123]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/interactions.rs#L41
[src124]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/interactions.rs#L9
[src125]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/interactions.rs#L9
[src126]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/single.rs#L4
[src127]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/mod.rs#L628
[src128]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/mod.rs#L628
[src129]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/single.rs#L7
[src130]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/mod.rs#L271
[src131]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/input.rs#L5
[src132]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/callbacks.rs#L4
[src133]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/single.rs#L9
[src134]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/single.rs#L10
[src135]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/callbacks.rs#L3
[src136]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/mod.rs#L191
[src137]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/single.rs#L11
[src138]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/single.rs#L12
[src139]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/management/mod.rs#L14
[src140]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mcpClient/tools.rs#L9
[src141]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mcpClient/tools.rs#L10
[src142]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mcpClient/tools.rs#L11
[src143]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mcpClient/stdio.rs#L207
[src144]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mcpClient/config.rs#L3
[src145]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mcpServer/access.rs#L5
[src146]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mcpServer/control.rs#L5
[src147]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mcpServer/access.rs#L5
[src148]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/media/validation.rs#L327
[src149]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/media/tasks.rs#L31
[src150]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/memory/consolidate.rs#L9
[src151]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/memory/archive.rs#L106
[src152]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/memory/sidecar/batch.rs#L8
[src153]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/memory/consolidate.rs#L10
[src154]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/memory/consolidate.rs#L11
[src155]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mobile/exports.rs#L9
[src156]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mobile/exports.rs#L9
[src157]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mobile/mod.rs#L14
[src158]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mobile/mod.rs#L15
[src159]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mobile/gateway.rs#L17
[src160]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mobile/mod.rs#L20
[src161]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/mobile/mod.rs#L21
[src162]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/model/project.rs#L3
[src163]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/model/mod.rs#L205
[src164]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/modelBridge/catalog.rs#L5
[src165]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/operationBinding.rs#L3
[src166]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/operationBinding.rs#L3
[src167]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/operationBinding.rs#L3
[src168]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/pageControl.rs#L7
[src169]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/pageControl.rs#L7
[src170]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/permissionConnector.rs#L11
[src171]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/permissionConnector.rs#L12
[src172]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/permissionConnector.rs#L13
[src173]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/permissionConnector.rs#L14
[src174]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/permissionConnector.rs#L15
[src175]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/permissionConnector.rs#L333
[src176]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/builtin.rs#L11
[src177]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/background/mod.rs#L13
[src178]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L23
[src179]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/builtin.rs#L12
[src180]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/executor.rs#L9
[src181]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/services/mailbox.rs#L9
[src182]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/builtin.rs#L13
[src183]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/services.rs#L160
[src184]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/builtin.rs#L100
[src185]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/background/mod.rs#L14
[src186]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/installer.rs#L23
[src187]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/builtinState.rs#L6
[src188]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/toolAccess.rs#L5
[src189]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L26
[src190]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/background/mod.rs#L19
[src191]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/plugins/services/schema.rs#L3
[src192]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/policy/protection.rs#L3
[src193]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/profile.rs#L5
[src194]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/profile.rs#L69
[src195]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/qqChatMemory.rs#L7
[src196]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/qqChatMemory.rs#L329
[src197]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/qqChatMemory.rs#L8
[src198]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/messaging.rs#L10
[src199]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/descriptors.rs#L2
[src200]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/manage.rs#L337
[src201]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/manage.rs#L598
[src202]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/messaging.rs#L11
[src203]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/messaging.rs#L12
[src204]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/messaging.rs#L13
[src205]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/discovery.rs#L4
[src206]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/mod.rs#L14
[src207]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/media.rs#L12
[src208]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/operations.rs#L12
[src209]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/control.rs#L3
[src210]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/manage.rs#L335
[src211]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/manage.rs#L642
[src212]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/messaging.rs#L14
[src213]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/discovery.rs#L104
[src214]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/manage.rs#L604
[src215]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/control.rs#L6
[src216]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/manage.rs#L597
[src217]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/discovery.rs#L10
[src218]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/registry/collab/manage.rs#L342
[src219]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/science/chat.rs#L22
[src220]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/bot/crud.rs#L2
[src221]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/toolkits.rs#L7
[src222]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/bot/crud.rs#L482
[src223]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/bot/scheduler.rs#L16
[src224]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/ai/generate.rs#L20
[src225]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/account.rs#L3
[src226]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/science/chat.rs#L27
[src227]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/docs/mod.rs#L20
[src228]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/audio.rs#L14
[src229]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/bot/group.rs#L11
[src230]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/harnessRemote/link.rs#L242
[src231]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/harnessRemote/toolkit.rs#L111
[src232]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/agent/convertHistories.rs#L12
[src233]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/music/netease.rs#L163
[src234]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/files/clone.rs#L8
[src235]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/connection/runtime.rs#L13
[src236]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/ai/generate.rs#L22
[src237]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/bot/crud.rs#L573
[src238]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/ai/generate.rs#L27
[src239]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/harnessAcp/kernels.rs#L3
[src240]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/operations.rs#L5
[src241]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/bot/crud.rs#L1479
[src242]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/agent/skills.rs#L8
[src243]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/bot/intro.rs#L9
[src244]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/mod.rs#L462
[src245]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/bot/crud.rs#L164
[src246]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/plugins/tools.rs#L1096
[src247]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/browser.rs#L19
[src248]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/remoteDesktop.rs#L12
[src249]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/mcp/mod.rs#L10
[src250]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/mod.rs#L252
[src251]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/files/audio.rs#L7
[src252]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/harnessRemote/link.rs#L248
[src253]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/bot/memory.rs#L6
[src254]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/account.rs#L3
[src255]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/music/mod.rs#L16
[src256]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/usage.rs#L7
[src257]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/workspaceCollab/docs.rs#L8
[src258]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/routes/toolkits.rs#L11
[src259]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/science/toolBridge.rs#L8
[src260]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/science/toolBridge.rs#L9
[src261]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/science/modelBridge.rs#L8
[src262]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/science/modelBridge.rs#L9
[src263]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/science/modelBridge.rs#L10
[src264]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/science/toolBridge.rs#L12
[src265]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/science/toolBridge.rs#L13
[src266]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/science/modelBridge.rs#L14
[src267]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/science/modelBridge.rs#L15
[src268]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/steering.rs#L3
[src269]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/steering.rs#L3
[src270]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/steering.rs#L3
[src271]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/tools.rs#L6
[src272]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/tools.rs#L7
[src273]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/turn/background.rs#L2
[src274]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/turn/mod.rs#L13
[src275]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/turn/input.rs#L26
[src276]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/turn/mod.rs#L346
[src277]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/turn/mod.rs#L12
[src278]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/turn/background.rs#L72
[src279]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/turn/mod.rs#L38
[src280]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/turnError.rs#L224
[src281]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/workspaceCollab/mod.rs#L10
[src282]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/workspaceToolkit/caller.rs#L7
[src283]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/workspaceToolkit/mod.rs#L17
[src284]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/workspaceToolkit/grants.rs#L222
[src285]: https://github.com/ZASENJC/codabot/blob/d700189902cf2e8e525086dcdf1430fe3f261194/crates/codaRuntime/src/workspaceToolkit/caller.rs#L8
