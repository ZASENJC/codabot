# codaRuntime 依赖索引

[返回解耦方案](./codaDecouplingPlan.md) · 2026-12-12 · 路径相对 `crates/codaRuntime/src/`

每行表示一个模块显式引用另一个模块。先看「双向」和涉及文件数，点击源码位置核查。类型引用、重导出、具体调用都计入，所有权环须另外检查字段、闭包和构造路径。

## 立项分支复扫

实现基线为 dev 的 `d595fcc8`，没有合并独立双读分支。以下快照在相同扫描口径下比较。

| 快照 | 顶层模块 | Rust 文件 | 有向边 | 双向对 | 最大强连通分量 |
|---|---:|---:|---:|---:|---:|
| dev · d595fcc8 | 42 | 412 | 277 | 40 | 35 |
| 首批 · 5c8e9ff0 | 42 | 412 | 279 | 41 | 35 |
| 请求类型独立 · 75cb263a | 43 | 413 | 280 | 38 | 35 |
| 第二批 · 582ff25d | 48 | 422 | 289 | 30 | 31 |
| 第三批 · 47c25ea4 | 53 | 431 | 290 | 13 | 11 |
| 第四批 · babc2ee1 | 55 | 442 | 287 | 5 | 5 |

### 第四批实际变化

相对 `682c8c79` 移除 18 条直接引用，新增 15 条。原先 13 对双向引用中有 8 对转为单向，没有新增双向对。以下保留方向以引用方为起点。

| 原双向关系 | 当前方向 |
|---|---|
| `builtinTools ↔ permissionConnector` | `builtinTools → permissionConnector` |
| `builtinTools ↔ registry` | `registry → builtinTools` |
| `desktop ↔ dispatch` | `desktop → dispatch` |
| `desktop ↔ permissionConnector` | `desktop → permissionConnector` |
| `desktop ↔ qqChatMemory` | `desktop → qqChatMemory` |
| `desktop ↔ routes` | `routes → desktop` |
| `plugins ↔ routes` | `routes → plugins` |
| `registry ↔ routes` | `routes → registry` |

### 剩余 5 对双向依赖

最大强连通分量包含 `builtinTools`、`desktop`、`groupRoom`、`plugins`、`registry`。下表按方向列出涉及文件数及第一处显式引用。一个文件内多次引用只计一个文件。

| 模块对 | 左侧引用右侧 | 右侧引用左侧 |
|---|---|---|
| `builtinTools ↔ desktop` | 3 个文件，[`builtinTools/harnessRemoteGate.rs#L6`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/harnessRemoteGate.rs#L6) | 6 个文件，[`desktop/catalog.rs#L376`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L376) |
| `builtinTools ↔ plugins` | 12 个文件，[`builtinTools/askUser.rs#L4`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/askUser.rs#L4) | 5 个文件，[`plugins/background/qqOfficial.rs#L2618`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L2618) |
| `desktop ↔ groupRoom` | 2 个文件，[`desktop/mod.rs#L163`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/mod.rs#L163) | 2 个文件，[`groupRoom/mod.rs#L18`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/mod.rs#L18) |
| `desktop ↔ plugins` | 5 个文件，[`desktop/catalog.rs#L6`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L6) | 7 个文件，[`plugins/background/mailbox.rs#L6`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/background/mailbox.rs#L6) |
| `desktop ↔ registry` | 7 个文件，[`desktop/catalog.rs#L21`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L21) | 8 个文件，[`registry/collab/manage.rs#L597`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/manage.rs#L597) |

本轮退出最大强连通分量的模块为 `browserToolkit`、`dispatch`、`harnessToolkit`、`permissionConnector`、`qqChatMemory`、`routes`。仅移动端装配入口仍直接引用顶层 `routes`。运行时调用仍可经受限接口到达控制路由，依赖图不能证明对象已回收或响应更快。

### 下一批的五个核对点

| 双向关系 | 下次变更优先验证 |
|---|---|
| desktop 和 groupRoom | 先区分房间日志、成员排队和回合执行。保留单写者、在途任务结算、关停拒收和活动检查。 |
| desktop 和 registry | 对照 MCP 与本机回合的目录构造，区分只读元数据和执行时需要重新获取的能力。 |
| desktop 和 plugins | 按插件启动、停止和后台消息的来源核对宿主借用范围。 |
| builtinTools 和 desktop | 检查同步待审、QQ 会话与工具执行时的宿主对象传递。不能把宿主不可用解释成没有待审项。 |
| builtinTools 和 plugins | 先区分原生工具接口、执行器来源和插件安装状态。同名或保留名不能作为授权依据。 |

## 双读分支参考值

`plan/kernelReadPairs` 的 `219a9231` 共有 281 条显式引用、42 对双向引用。其 `driver → plugins` 和 `driver → builtinTools` 来自双读接入。合流前不要把这些差异归入本分支的计数。

## 复核口径

1. 各个快照均用 `git ls-tree -r` 和对象库读取 `crates/codaRuntime/src` 的 Rust 文件。排除入口 `lib.rs`，按第一级目录或同名 .rs 文件归组。
2. 掩去注释、字符串及字符字面量，提取 `crate::name` 和 `crate::{name, ...}` 里各顶层名，排除自身与非模块名，按有序对去重。双向对只计一次。所有平台与 feature 合并，不展开宏、不解析别名及相对路径。词法扫描有漏计和误计可能。
3. 下列链接按 `babc2ee1` 标行，打开固定提交中的文件，每条边给出一个文件的首个命中。改版后以模块和符号定位。依次将每个相对 src 的路径、NUL、统一 LF 的 UTF-8 内容、NUL 按 Git 列表顺序送入 SHA-256。

`df81d6ef549ee49e1599982b0b7a30a1b8c7b705ee4e0a57f42d95bb16651355`

## 模块总览

| 模块 | 文件 | 引用其他模块 | 被其他模块引用 | 其中双向 |
|---|---:|---:|---:|---:|
| [desktop](#desktop) | 28 | 36 | 6 | 4 |
| [builtinTools](#builtintools) | 28 | 20 | 5 | 2 |
| [plugins](#plugins) | 28 | 17 | 5 | 2 |
| [registry](#registry) | 13 | 23 | 2 | 1 |
| [groupRoom](#grouproom) | 7 | 20 | 2 | 1 |
| [routes](#routes) | 123 | 40 | 1 | 0 |
| [management](#management) | 4 | 14 | 2 | 0 |
| [driver](#driver) | 7 | 10 | 12 | 0 |
| [science](#science) | 3 | 9 | 3 | 0 |
| [harnessToolkit](#harnesstoolkit) | 1 | 8 | 1 | 0 |
| [mobile](#mobile) | 5 | 7 | 0 | 0 |
| [turn](#turn) | 9 | 7 | 6 | 0 |
| [approval](#approval) | 7 | 6 | 18 | 0 |
| [permissionConnector](#permissionconnector) | 1 | 6 | 5 | 0 |
| [browserToolkit](#browsertoolkit) | 1 | 5 | 2 | 0 |
| [mcpClient](#mcpclient) | 11 | 5 | 2 | 0 |
| [memory](#memory) | 17 | 5 | 7 | 0 |
| [delegation](#delegation) | 6 | 4 | 6 | 0 |
| [dispatch](#dispatch) | 1 | 4 | 5 | 0 |
| [goal](#goal) | 2 | 4 | 3 | 0 |
| [workspaceToolkit](#workspacetoolkit) | 3 | 4 | 3 | 0 |
| [bot](#bot) | 6 | 3 | 4 | 0 |
| [interactions](#interactions) | 2 | 3 | 7 | 0 |
| [mcpServer](#mcpserver) | 9 | 3 | 5 | 0 |
| [qqChatMemory](#qqchatmemory) | 1 | 3 | 4 | 0 |
| [steering](#steering) | 1 | 3 | 4 | 0 |
| [media](#media) | 10 | 2 | 8 | 0 |
| [model](#model) | 5 | 2 | 13 | 0 |
| [profile](#profile) | 2 | 2 | 9 | 0 |
| [tools](#tools) | 3 | 2 | 10 | 0 |
| [browserProtocol](#browserprotocol) | 1 | 1 | 2 | 0 |
| [context](#context) | 7 | 1 | 6 | 0 |
| [events](#events) | 6 | 1 | 7 | 0 |
| [harnessAccess](#harnessaccess) | 2 | 1 | 4 | 0 |
| [history](#history) | 17 | 1 | 9 | 0 |
| [modelBridge](#modelbridge) | 9 | 1 | 1 | 0 |
| [pageControl](#pagecontrol) | 1 | 1 | 4 | 0 |
| [turnError](#turnerror) | 1 | 1 | 14 | 0 |
| [usage](#usage) | 1 | 1 | 2 | 0 |
| [workspaceCollab](#workspacecollab) | 2 | 1 | 4 | 0 |
| [activity](#activity) | 1 | 0 | 2 | 0 |
| [botIdentity](#botidentity) | 1 | 0 | 6 | 0 |
| [docExtract](#docextract) | 1 | 0 | 1 | 0 |
| [executors](#executors) | 15 | 0 | 4 | 0 |
| [files](#files) | 6 | 0 | 6 | 0 |
| [goalState](#goalstate) | 1 | 0 | 4 | 0 |
| [loopback](#loopback) | 1 | 0 | 1 | 0 |
| [policy](#policy) | 5 | 0 | 12 | 0 |
| [pricing](#pricing) | 1 | 0 | 2 | 0 |
| [privateFile](#privatefile) | 1 | 0 | 7 | 0 |
| [productState](#productstate) | 2 | 0 | 4 | 0 |
| [remoteDesktop](#remotedesktop) | 5 | 0 | 1 | 0 |
| [request](#request) | 3 | 0 | 14 | 0 |
| [settings](#settings) | 1 | 0 | 5 | 0 |
| [shell](#shell) | 7 | 0 | 5 | 0 |

## 各模块引用位置

### activity

未检出对其他顶层模块的显式引用。

### approval

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `context` | — | 2 | [`approval/media.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/approval/media.rs#L8) |
| `interactions` | — | 1 | [`approval/mod.rs#L38`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/approval/mod.rs#L38) |
| `model` | — | 1 | [`approval/intent.rs#L2`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/approval/intent.rs#L2) |
| `policy` | — | 1 | [`approval/mod.rs#L33`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/approval/mod.rs#L33) |
| `profile` | — | 1 | [`approval/mod.rs#L39`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/approval/mod.rs#L39) |
| `tools` | — | 2 | [`approval/mod.rs#L40`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/approval/mod.rs#L40) |

### bot

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `botIdentity` | — | 3 | [`bot/files.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/bot/files.rs#L3) |
| `policy` | — | 2 | [`bot/characterCard.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/bot/characterCard.rs#L3) |
| `turnError` | — | 4 | [`bot/avatar.rs#L2`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/bot/avatar.rs#L2) |

### botIdentity

未检出对其他顶层模块的显式引用。

### browserProtocol

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `driver` | — | 1 | [`browserProtocol.rs#L4`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/browserProtocol.rs#L4) |

### browserToolkit

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`browserToolkit/mod.rs#L358`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/browserToolkit/mod.rs#L358) |
| `browserProtocol` | — | 1 | [`browserToolkit/mod.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/browserToolkit/mod.rs#L9) |
| `executors` | — | 1 | [`browserToolkit/mod.rs#L12`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/browserToolkit/mod.rs#L12) |
| `harnessAccess` | — | 1 | [`browserToolkit/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/browserToolkit/mod.rs#L17) |
| `mcpServer` | — | 1 | [`browserToolkit/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/browserToolkit/mod.rs#L13) |

### builtinTools

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 3 | [`builtinTools/harnessRemoteGate.rs#L6`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/harnessRemoteGate.rs#L6) |
| `plugins` | [双向](#plugins) | 12 | [`builtinTools/askUser.rs#L4`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| `approval` | — | 9 | [`builtinTools/browser.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/browser.rs#L9) |
| `botIdentity` | — | 1 | [`builtinTools/permissionConnector.rs#L175`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/permissionConnector.rs#L175) |
| `browserProtocol` | — | 2 | [`builtinTools/browser.rs#L7`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/browser.rs#L7) |
| `driver` | — | 13 | [`builtinTools/askUser.rs#L4`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| `files` | — | 4 | [`builtinTools/biliEyes.rs#L13`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/biliEyes.rs#L13) |
| `harnessAccess` | — | 1 | [`builtinTools/harnessRemoteCaller.rs#L14`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/harnessRemoteCaller.rs#L14) |
| `interactions` | — | 2 | [`builtinTools/canvas.rs#L6`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/canvas.rs#L6) |
| `media` | — | 1 | [`builtinTools/mediaGeneration/operations.rs#L2`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/mediaGeneration/operations.rs#L2) |
| `model` | — | 2 | [`builtinTools/browserAgent.rs#L15`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/browserAgent.rs#L15) |
| `permissionConnector` | — | 1 | [`builtinTools/permissionConnector.rs#L12`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/permissionConnector.rs#L12) |
| `policy` | — | 1 | [`builtinTools/permissionConnector.rs#L13`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/permissionConnector.rs#L13) |
| `privateFile` | — | 2 | [`builtinTools/files.rs#L17`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/files.rs#L17) |
| `productState` | — | 1 | [`builtinTools/harnessRemoteCaller.rs#L69`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/harnessRemoteCaller.rs#L69) |
| `profile` | — | 1 | [`builtinTools/workspace.rs#L16`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/workspace.rs#L16) |
| `qqChatMemory` | — | 1 | [`builtinTools/qqOfficial.rs#L696`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/qqOfficial.rs#L696) |
| `tools` | — | 2 | [`builtinTools/askUser.rs#L4`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| `workspaceCollab` | — | 1 | [`builtinTools/workspace.rs#L18`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/workspace.rs#L18) |
| `workspaceToolkit` | — | 1 | [`builtinTools/workspace.rs#L19`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/builtinTools/workspace.rs#L19) |

### context

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `model` | — | 2 | [`context/compact.rs#L122`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/context/compact.rs#L122) |

### delegation

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`delegation/mod.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/delegation/mod.rs#L9) |
| `driver` | — | 1 | [`delegation/tools.rs#L2`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/delegation/tools.rs#L2) |
| `history` | — | 3 | [`delegation/background.rs#L74`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/delegation/background.rs#L74) |
| `request` | — | 1 | [`delegation/background.rs#L39`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/delegation/background.rs#L39) |

### desktop

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `builtinTools` | [双向](#builtintools) | 6 | [`desktop/catalog.rs#L376`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L376) |
| `groupRoom` | [双向](#grouproom) | 2 | [`desktop/mod.rs#L163`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/mod.rs#L163) |
| `plugins` | [双向](#plugins) | 5 | [`desktop/catalog.rs#L6`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L6) |
| `registry` | [双向](#registry) | 7 | [`desktop/catalog.rs#L21`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L21) |
| `activity` | — | 2 | [`desktop/execution.rs#L1175`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/execution.rs#L1175) |
| `approval` | — | 10 | [`desktop/catalog.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L8) |
| `bot` | — | 2 | [`desktop/mod.rs#L83`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/mod.rs#L83) |
| `botIdentity` | — | 2 | [`desktop/memory/qq.rs#L4`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/memory/qq.rs#L4) |
| `context` | — | 3 | [`desktop/execution.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/execution.rs#L8) |
| `delegation` | — | 6 | [`desktop/catalog.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L9) |
| `dispatch` | — | 4 | [`desktop/catalog.rs#L89`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L89) |
| `driver` | — | 5 | [`desktop/catalog.rs#L10`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L10) |
| `events` | — | 1 | [`desktop/execution.rs#L14`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/execution.rs#L14) |
| `executors` | — | 4 | [`desktop/execution.rs#L493`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/execution.rs#L493) |
| `files` | — | 3 | [`desktop/catalog.rs#L14`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L14) |
| `goal` | — | 6 | [`desktop/catalog.rs#L94`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L94) |
| `history` | — | 7 | [`desktop/children.rs#L4`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/children.rs#L4) |
| `interactions` | — | 5 | [`desktop/catalog.rs#L15`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L15) |
| `management` | — | 2 | [`desktop/mod.rs#L25`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/mod.rs#L25) |
| `mcpClient` | — | 2 | [`desktop/catalog.rs#L16`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L16) |
| `media` | — | 2 | [`desktop/memory/consolidate.rs#L4`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/memory/consolidate.rs#L4) |
| `memory` | — | 10 | [`desktop/catalog.rs#L17`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L17) |
| `model` | — | 10 | [`desktop/catalog.rs#L18`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L18) |
| `permissionConnector` | — | 2 | [`desktop/execution.rs#L568`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/execution.rs#L568) |
| `policy` | — | 11 | [`desktop/catalog.rs#L19`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L19) |
| `productState` | — | 2 | [`desktop/catalog/discovery.rs#L126`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog/discovery.rs#L126) |
| `profile` | — | 7 | [`desktop/catalog.rs#L20`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L20) |
| `qqChatMemory` | — | 3 | [`desktop/memory/consolidate.rs#L199`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/memory/consolidate.rs#L199) |
| `request` | — | 4 | [`desktop/locale.rs#L2`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/locale.rs#L2) |
| `science` | — | 2 | [`desktop/catalog.rs#L568`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L568) |
| `shell` | — | 2 | [`desktop/catalog.rs#L30`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L30) |
| `steering` | — | 1 | [`desktop/execution.rs#L1124`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/execution.rs#L1124) |
| `tools` | — | 6 | [`desktop/catalog.rs#L31`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/catalog.rs#L31) |
| `turn` | — | 9 | [`desktop/children.rs#L5`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/children.rs#L5) |
| `turnError` | — | 2 | [`desktop/mod.rs#L568`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/mod.rs#L568) |
| `workspaceCollab` | — | 1 | [`desktop/mod.rs#L102`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/desktop/mod.rs#L102) |

### dispatch

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `delegation` | — | 1 | [`dispatch.rs#L363`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/dispatch.rs#L363) |
| `management` | — | 1 | [`dispatch.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/dispatch.rs#L3) |
| `request` | — | 1 | [`dispatch.rs#L4`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/dispatch.rs#L4) |
| `turn` | — | 1 | [`dispatch.rs#L5`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/dispatch.rs#L5) |

### docExtract

未检出对其他顶层模块的显式引用。

### driver

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 3 | [`driver/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/driver/mod.rs#L10) |
| `context` | — | 3 | [`driver/mod.rs#L11`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/driver/mod.rs#L11) |
| `events` | — | 2 | [`driver/mod.rs#L15`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/driver/mod.rs#L15) |
| `files` | — | 1 | [`driver/native.rs#L4`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/driver/native.rs#L4) |
| `history` | — | 2 | [`driver/history.rs#L2`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/driver/history.rs#L2) |
| `memory` | — | 1 | [`driver/native.rs#L5`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/driver/native.rs#L5) |
| `model` | — | 1 | [`driver/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/driver/mod.rs#L17) |
| `shell` | — | 1 | [`driver/native.rs#L6`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/driver/native.rs#L6) |
| `steering` | — | 2 | [`driver/history.rs#L2`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/driver/history.rs#L2) |
| `turnError` | — | 1 | [`driver/mod.rs#L41`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/driver/mod.rs#L41) |

### events

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `goalState` | — | 1 | [`events/result.rs#L113`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/events/result.rs#L113) |

### executors

未检出对其他顶层模块的显式引用。

### files

未检出对其他顶层模块的显式引用。

### goal

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 2 | [`goal/mod.rs#L11`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/goal/mod.rs#L11) |
| `driver` | — | 1 | [`goal/mod.rs#L12`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/goal/mod.rs#L12) |
| `goalState` | — | 1 | [`goal/mod.rs#L5`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/goal/mod.rs#L5) |
| `turnError` | — | 1 | [`goal/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/goal/mod.rs#L13) |

### goalState

未检出对其他顶层模块的显式引用。

### groupRoom

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 2 | [`groupRoom/mod.rs#L18`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/mod.rs#L18) |
| `activity` | — | 1 | [`groupRoom/worker.rs#L23`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/worker.rs#L23) |
| `approval` | — | 3 | [`groupRoom/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/mod.rs#L17) |
| `context` | — | 1 | [`groupRoom/worker.rs#L25`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/worker.rs#L25) |
| `driver` | — | 2 | [`groupRoom/tools.rs#L12`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/tools.rs#L12) |
| `events` | — | 2 | [`groupRoom/mod.rs#L20`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/mod.rs#L20) |
| `executors` | — | 1 | [`groupRoom/worker.rs#L293`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/worker.rs#L293) |
| `files` | — | 1 | [`groupRoom/worker.rs#L30`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/worker.rs#L30) |
| `history` | — | 5 | [`groupRoom/mod.rs#L21`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/mod.rs#L21) |
| `interactions` | — | 1 | [`groupRoom/worker.rs#L35`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/worker.rs#L35) |
| `memory` | — | 1 | [`groupRoom/worker.rs#L36`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/worker.rs#L36) |
| `model` | — | 1 | [`groupRoom/worker.rs#L37`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/worker.rs#L37) |
| `plugins` | — | 1 | [`groupRoom/worker.rs#L1615`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/worker.rs#L1615) |
| `policy` | — | 2 | [`groupRoom/mention.rs#L4`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/mention.rs#L4) |
| `profile` | — | 1 | [`groupRoom/worker.rs#L39`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/worker.rs#L39) |
| `request` | — | 3 | [`groupRoom/mod.rs#L19`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/mod.rs#L19) |
| `steering` | — | 1 | [`groupRoom/worker.rs#L40`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/worker.rs#L40) |
| `tools` | — | 1 | [`groupRoom/worker.rs#L41`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/worker.rs#L41) |
| `turn` | — | 1 | [`groupRoom/mod.rs#L25`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/mod.rs#L25) |
| `turnError` | — | 1 | [`groupRoom/worker.rs#L1083`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/groupRoom/worker.rs#L1083) |

### harnessAccess

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `privateFile` | — | 1 | [`harnessAccess/mod.rs#L261`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/harnessAccess/mod.rs#L261) |

### harnessToolkit

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`harnessToolkit/mod.rs#L259`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/harnessToolkit/mod.rs#L259) |
| `browserToolkit` | — | 1 | [`harnessToolkit/mod.rs#L290`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/harnessToolkit/mod.rs#L290) |
| `builtinTools` | — | 1 | [`harnessToolkit/mod.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/harnessToolkit/mod.rs#L9) |
| `harnessAccess` | — | 1 | [`harnessToolkit/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/harnessToolkit/mod.rs#L10) |
| `mcpServer` | — | 1 | [`harnessToolkit/mod.rs#L11`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/harnessToolkit/mod.rs#L11) |
| `privateFile` | — | 1 | [`harnessToolkit/mod.rs#L103`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/harnessToolkit/mod.rs#L103) |
| `productState` | — | 1 | [`harnessToolkit/mod.rs#L69`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/harnessToolkit/mod.rs#L69) |
| `workspaceToolkit` | — | 1 | [`harnessToolkit/mod.rs#L288`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/harnessToolkit/mod.rs#L288) |

### history

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `goalState` | — | 2 | [`history/work/messages.rs#L106`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/history/work/messages.rs#L106) |

### interactions

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `request` | — | 1 | [`interactions.rs#L41`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/interactions.rs#L41) |
| `tools` | — | 1 | [`interactions.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/interactions.rs#L9) |
| `turnError` | — | 1 | [`interactions.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/interactions.rs#L9) |

### loopback

未检出对其他顶层模块的显式引用。

### management

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`management/single.rs#L4`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/single.rs#L4) |
| `context` | — | 2 | [`management/mod.rs#L649`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/mod.rs#L649) |
| `driver` | — | 2 | [`management/mod.rs#L649`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/mod.rs#L649) |
| `events` | — | 1 | [`management/single.rs#L7`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/single.rs#L7) |
| `goal` | — | 1 | [`management/mod.rs#L296`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/mod.rs#L296) |
| `history` | — | 2 | [`management/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/mod.rs#L10) |
| `interactions` | — | 3 | [`management/callbacks.rs#L4`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/callbacks.rs#L4) |
| `model` | — | 1 | [`management/single.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/single.rs#L9) |
| `profile` | — | 1 | [`management/single.rs#L10`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/single.rs#L10) |
| `request` | — | 3 | [`management/callbacks.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/callbacks.rs#L3) |
| `shell` | — | 1 | [`management/mod.rs#L216`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/mod.rs#L216) |
| `tools` | — | 1 | [`management/single.rs#L11`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/single.rs#L11) |
| `turn` | — | 1 | [`management/single.rs#L12`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/single.rs#L12) |
| `turnError` | — | 2 | [`management/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/management/mod.rs#L14) |

### mcpClient

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`mcpClient/tools.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mcpClient/tools.rs#L9) |
| `context` | — | 1 | [`mcpClient/tools.rs#L10`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mcpClient/tools.rs#L10) |
| `driver` | — | 1 | [`mcpClient/tools.rs#L11`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mcpClient/tools.rs#L11) |
| `shell` | — | 1 | [`mcpClient/stdio.rs#L207`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mcpClient/stdio.rs#L207) |
| `tools` | — | 2 | [`mcpClient/config.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mcpClient/config.rs#L3) |

### mcpServer

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `pageControl` | — | 3 | [`mcpServer/access.rs#L5`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mcpServer/access.rs#L5) |
| `request` | — | 3 | [`mcpServer/control.rs#L5`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mcpServer/control.rs#L5) |
| `settings` | — | 1 | [`mcpServer/access.rs#L5`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mcpServer/access.rs#L5) |

### media

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `pricing` | — | 1 | [`media/validation.rs#L327`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/media/validation.rs#L327) |
| `turnError` | — | 1 | [`media/tasks.rs#L30`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/media/tasks.rs#L30) |

### memory

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 2 | [`memory/consolidate.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/memory/consolidate.rs#L9) |
| `botIdentity` | — | 1 | [`memory/archive.rs#L106`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/memory/archive.rs#L106) |
| `history` | — | 2 | [`memory/sidecar/batch.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/memory/sidecar/batch.rs#L8) |
| `model` | — | 3 | [`memory/consolidate.rs#L10`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/memory/consolidate.rs#L10) |
| `policy` | — | 3 | [`memory/consolidate.rs#L11`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/memory/consolidate.rs#L11) |

### mobile

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | — | 5 | [`mobile/exports.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mobile/exports.rs#L9) |
| `dispatch` | — | 5 | [`mobile/exports.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mobile/exports.rs#L9) |
| `media` | — | 1 | [`mobile/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mobile/mod.rs#L14) |
| `model` | — | 1 | [`mobile/mod.rs#L15`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mobile/mod.rs#L15) |
| `routes` | — | 2 | [`mobile/gateway.rs#L17`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mobile/gateway.rs#L17) |
| `settings` | — | 1 | [`mobile/mod.rs#L20`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mobile/mod.rs#L20) |
| `turn` | — | 2 | [`mobile/mod.rs#L21`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/mobile/mod.rs#L21) |

### model

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `turnError` | — | 1 | [`model/project.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/model/project.rs#L3) |
| `usage` | — | 2 | [`model/mod.rs#L205`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/model/mod.rs#L205) |

### modelBridge

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `model` | — | 5 | [`modelBridge/catalog.rs#L5`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/modelBridge/catalog.rs#L5) |

### pageControl

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `request` | — | 1 | [`pageControl.rs#L7`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/pageControl.rs#L7) |

### permissionConnector

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`permissionConnector.rs#L11`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/permissionConnector.rs#L11) |
| `bot` | — | 1 | [`permissionConnector.rs#L12`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/permissionConnector.rs#L12) |
| `botIdentity` | — | 1 | [`permissionConnector.rs#L13`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/permissionConnector.rs#L13) |
| `memory` | — | 1 | [`permissionConnector.rs#L14`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/permissionConnector.rs#L14) |
| `policy` | — | 1 | [`permissionConnector.rs#L15`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/permissionConnector.rs#L15) |
| `privateFile` | — | 1 | [`permissionConnector.rs#L333`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/permissionConnector.rs#L333) |

### plugins

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `builtinTools` | [双向](#builtintools) | 5 | [`plugins/background/qqOfficial.rs#L2618`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L2618) |
| `desktop` | [双向](#desktop) | 7 | [`plugins/background/mailbox.rs#L6`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/background/mailbox.rs#L6) |
| `approval` | — | 4 | [`plugins/executor.rs#L7`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/executor.rs#L7) |
| `delegation` | — | 1 | [`plugins/background/qqOfficial.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L8) |
| `dispatch` | — | 2 | [`plugins/background/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/background/mod.rs#L14) |
| `driver` | — | 2 | [`plugins/executor.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/executor.rs#L8) |
| `files` | — | 4 | [`plugins/executor.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/executor.rs#L9) |
| `history` | — | 2 | [`plugins/background/qqOfficial.rs#L13`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L13) |
| `interactions` | — | 3 | [`plugins/executor.rs#L10`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/executor.rs#L10) |
| `media` | — | 3 | [`plugins/services.rs#L162`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/services.rs#L162) |
| `model` | — | 2 | [`plugins/services/catalog.rs#L6`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/services/catalog.rs#L6) |
| `permissionConnector` | — | 2 | [`plugins/background/mod.rs#L15`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/background/mod.rs#L15) |
| `policy` | — | 1 | [`plugins/installer.rs#L14`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/installer.rs#L14) |
| `privateFile` | — | 1 | [`plugins/installer.rs#L15`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/installer.rs#L15) |
| `qqChatMemory` | — | 1 | [`plugins/background/qqOfficial.rs#L2486`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L2486) |
| `settings` | — | 3 | [`plugins/background/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/background/mod.rs#L17) |
| `tools` | — | 2 | [`plugins/services/schema.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/plugins/services/schema.rs#L3) |

### policy

未检出对其他顶层模块的显式引用。

### pricing

未检出对其他顶层模块的显式引用。

### privateFile

未检出对其他顶层模块的显式引用。

### productState

未检出对其他顶层模块的显式引用。

### profile

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `policy` | — | 2 | [`profile.rs#L5`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/profile.rs#L5) |
| `request` | — | 1 | [`profile.rs#L69`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/profile.rs#L69) |

### qqChatMemory

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `memory` | — | 1 | [`qqChatMemory.rs#L7`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/qqChatMemory.rs#L7) |
| `privateFile` | — | 1 | [`qqChatMemory.rs#L329`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/qqChatMemory.rs#L329) |
| `request` | — | 1 | [`qqChatMemory.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/qqChatMemory.rs#L8) |

### registry

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 8 | [`registry/collab/manage.rs#L597`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/manage.rs#L597) |
| `approval` | — | 7 | [`registry/collab/messaging.rs#L11`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/messaging.rs#L11) |
| `bot` | — | 2 | [`registry/collab/descriptors.rs#L2`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/descriptors.rs#L2) |
| `botIdentity` | — | 1 | [`registry/collab/manage.rs#L337`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/manage.rs#L337) |
| `builtinTools` | — | 4 | [`registry/collab/manage.rs#L598`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/manage.rs#L598) |
| `delegation` | — | 2 | [`registry/collab/messaging.rs#L12`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/messaging.rs#L12) |
| `dispatch` | — | 4 | [`registry/collab/messaging.rs#L13`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/messaging.rs#L13) |
| `driver` | — | 7 | [`registry/collab/messaging.rs#L14`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/messaging.rs#L14) |
| `files` | — | 2 | [`registry/mcpSource.rs#L21`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/mcpSource.rs#L21) |
| `history` | — | 1 | [`registry/collab/messaging.rs#L15`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/messaging.rs#L15) |
| `interactions` | — | 4 | [`registry/collab/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/mod.rs#L17) |
| `mcpServer` | — | 1 | [`registry/mcpSource.rs#L23`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/mcpSource.rs#L23) |
| `media` | — | 1 | [`registry/media.rs#L12`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/media.rs#L12) |
| `pageControl` | — | 2 | [`registry/control.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/control.rs#L3) |
| `permissionConnector` | — | 1 | [`registry/collab/manage.rs#L335`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/manage.rs#L335) |
| `plugins` | — | 5 | [`registry/collab/manage.rs#L645`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/manage.rs#L645) |
| `policy` | — | 3 | [`registry/collab/messaging.rs#L16`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/messaging.rs#L16) |
| `profile` | — | 3 | [`registry/collab/manage.rs#L607`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/manage.rs#L607) |
| `request` | — | 2 | [`registry/control.rs#L6`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/control.rs#L6) |
| `science` | — | 1 | [`registry/mcpSource.rs#L30`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/mcpSource.rs#L30) |
| `settings` | — | 1 | [`registry/teams.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/teams.rs#L8) |
| `tools` | — | 2 | [`registry/mcpSource.rs#L27`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/mcpSource.rs#L27) |
| `turnError` | — | 1 | [`registry/collab/manage.rs#L342`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/registry/collab/manage.rs#L342) |

### remoteDesktop

未检出对其他顶层模块的显式引用。

### request

未检出对其他顶层模块的显式引用。

### routes

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 4 | [`routes/science/chat.rs#L18`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/science/chat.rs#L18) |
| `bot` | — | 2 | [`routes/bot/crud.rs#L2`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/bot/crud.rs#L2) |
| `browserToolkit` | — | 1 | [`routes/mod.rs#L257`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/mod.rs#L257) |
| `builtinTools` | — | 5 | [`routes/bot/crud.rs#L506`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/bot/crud.rs#L506) |
| `delegation` | — | 3 | [`routes/bot/scheduler.rs#L16`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/bot/scheduler.rs#L16) |
| `desktop` | — | 20 | [`routes/ai/generate.rs#L20`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/ai/generate.rs#L20) |
| `dispatch` | — | 40 | [`routes/account.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/account.rs#L3) |
| `docExtract` | — | 2 | [`routes/ai/generate.rs#L22`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/ai/generate.rs#L22) |
| `driver` | — | 1 | [`routes/science/chat.rs#L23`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/science/chat.rs#L23) |
| `events` | — | 3 | [`routes/harnessAcp/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/harnessAcp/mod.rs#L10) |
| `executors` | — | 8 | [`routes/audio.rs#L14`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/audio.rs#L14) |
| `groupRoom` | — | 2 | [`routes/bot/group.rs#L11`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/bot/group.rs#L11) |
| `harnessAccess` | — | 3 | [`routes/harnessRemote/link.rs#L246`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/harnessRemote/link.rs#L246) |
| `harnessToolkit` | — | 2 | [`routes/harnessRemote/toolkit.rs#L113`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/harnessRemote/toolkit.rs#L113) |
| `history` | — | 2 | [`routes/agent/convertHistories.rs#L12`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/agent/convertHistories.rs#L12) |
| `loopback` | — | 1 | [`routes/music/netease.rs#L163`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/music/netease.rs#L163) |
| `mcpClient` | — | 3 | [`routes/files/clone.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/files/clone.rs#L8) |
| `mcpServer` | — | 3 | [`routes/connection/runtime.rs#L13`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/connection/runtime.rs#L13) |
| `media` | — | 6 | [`routes/ai/generate.rs#L23`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/ai/generate.rs#L23) |
| `memory` | — | 8 | [`routes/bot/crud.rs#L597`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/bot/crud.rs#L597) |
| `model` | — | 10 | [`routes/ai/generate.rs#L28`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/ai/generate.rs#L28) |
| `modelBridge` | — | 1 | [`routes/mod.rs#L251`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/mod.rs#L251) |
| `permissionConnector` | — | 2 | [`routes/bot/crud.rs#L1501`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/bot/crud.rs#L1501) |
| `plugins` | — | 10 | [`routes/agent/skills.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/agent/skills.rs#L8) |
| `policy` | — | 7 | [`routes/bot/intro.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/bot/intro.rs#L9) |
| `productState` | — | 2 | [`routes/mod.rs#L625`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/mod.rs#L625) |
| `profile` | — | 8 | [`routes/bot/crud.rs#L164`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/bot/crud.rs#L164) |
| `qqChatMemory` | — | 2 | [`routes/plugins/tools.rs#L1090`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/plugins/tools.rs#L1090) |
| `registry` | — | 7 | [`routes/browser.rs#L19`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/browser.rs#L19) |
| `remoteDesktop` | — | 1 | [`routes/remoteDesktop.rs#L12`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/remoteDesktop.rs#L12) |
| `request` | — | 4 | [`routes/mcp/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/mcp/mod.rs#L10) |
| `science` | — | 8 | [`routes/mod.rs#L264`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/mod.rs#L264) |
| `settings` | — | 2 | [`routes/music/service.rs#L13`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/music/service.rs#L13) |
| `shell` | — | 1 | [`routes/harnessRemote/link.rs#L252`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/harnessRemote/link.rs#L252) |
| `tools` | — | 8 | [`routes/bot/memory.rs#L6`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/bot/memory.rs#L6) |
| `turn` | — | 70 | [`routes/account.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/account.rs#L3) |
| `turnError` | — | 1 | [`routes/music/mod.rs#L16`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/music/mod.rs#L16) |
| `usage` | — | 1 | [`routes/usage.rs#L7`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/usage.rs#L7) |
| `workspaceCollab` | — | 7 | [`routes/workspaceCollab/docs.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/workspaceCollab/docs.rs#L8) |
| `workspaceToolkit` | — | 2 | [`routes/mod.rs#L260`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/routes/mod.rs#L260) |

### science

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`science/toolBridge.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/science/toolBridge.rs#L8) |
| `driver` | — | 1 | [`science/toolBridge.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/science/toolBridge.rs#L9) |
| `media` | — | 1 | [`science/modelBridge.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/science/modelBridge.rs#L8) |
| `memory` | — | 2 | [`science/modelBridge.rs#L9`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/science/modelBridge.rs#L9) |
| `model` | — | 2 | [`science/modelBridge.rs#L10`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/science/modelBridge.rs#L10) |
| `pageControl` | — | 1 | [`science/toolBridge.rs#L12`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/science/toolBridge.rs#L12) |
| `profile` | — | 1 | [`science/toolBridge.rs#L13`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/science/toolBridge.rs#L13) |
| `request` | — | 2 | [`science/modelBridge.rs#L14`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/science/modelBridge.rs#L14) |
| `turnError` | — | 1 | [`science/modelBridge.rs#L15`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/science/modelBridge.rs#L15) |

### settings

未检出对其他顶层模块的显式引用。

### shell

未检出对其他顶层模块的显式引用。

### steering

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`steering.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/steering.rs#L3) |
| `events` | — | 1 | [`steering.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/steering.rs#L3) |
| `turnError` | — | 1 | [`steering.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/steering.rs#L3) |

### tools

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `policy` | — | 1 | [`tools.rs#L6`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/tools.rs#L6) |
| `profile` | — | 1 | [`tools.rs#L7`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/tools.rs#L7) |

### turn

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `delegation` | — | 2 | [`turn/background.rs#L2`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/turn/background.rs#L2) |
| `events` | — | 3 | [`turn/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/turn/mod.rs#L13) |
| `goal` | — | 2 | [`turn/input.rs#L26`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/turn/input.rs#L26) |
| `media` | — | 1 | [`turn/mod.rs#L344`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/turn/mod.rs#L344) |
| `request` | — | 2 | [`turn/mod.rs#L12`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/turn/mod.rs#L12) |
| `steering` | — | 2 | [`turn/background.rs#L72`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/turn/background.rs#L72) |
| `turnError` | — | 2 | [`turn/mod.rs#L38`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/turn/mod.rs#L38) |

### turnError

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `goalState` | — | 1 | [`turnError.rs#L214`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/turnError.rs#L214) |

### usage

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `pricing` | — | 1 | [`usage.rs#L3`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/usage.rs#L3) |

### workspaceCollab

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `pageControl` | — | 1 | [`workspaceCollab/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/workspaceCollab/mod.rs#L10) |

### workspaceToolkit

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`workspaceToolkit/caller.rs#L7`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/workspaceToolkit/caller.rs#L7) |
| `mcpServer` | — | 1 | [`workspaceToolkit/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/workspaceToolkit/mod.rs#L17) |
| `privateFile` | — | 2 | [`workspaceToolkit/grants.rs#L222`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/workspaceToolkit/grants.rs#L222) |
| `workspaceCollab` | — | 2 | [`workspaceToolkit/caller.rs#L8`](https://github.com/ZASENJC/codabot/blob/babc2ee15d3057e5423b3112a942daaa779f31a6/crates/codaRuntime/src/workspaceToolkit/caller.rs#L8) |
