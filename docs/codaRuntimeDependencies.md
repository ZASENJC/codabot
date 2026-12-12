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

本批新增 5 个顶层模块，显式引用总数增加 9 条。直接双向引用减少 8 对，没有新增双向对。`context`、`model`、`policy`、`remoteDesktop` 已离开最大强连通分量。

| 原双向关系 | 当前保留方向 |
|---|---|
| `approval ↔ plugins` | `plugins → approval` |
| `builtinTools ↔ routes` | `routes → builtinTools` |
| `harnessToolkit ↔ routes` | `routes → harnessToolkit` |
| `memory ↔ model` | `memory → model` |
| `memory ↔ routes` | `routes → memory` |
| `model ↔ routes` | `routes → model` |
| `policy ↔ tools` | `tools → policy` |
| `remoteDesktop ↔ routes` | `routes → remoteDesktop` |

剩余 31 个模块仍在同一强连通分量中。`approval`、`browserToolkit`、`builtinTools`、`delegation`、`desktop`、`dispatch`、`driver`、`events`、`goal`、`groupRoom`、`harnessToolkit`、`history`、`interactions`、`management`、`mcpClient`、`mcpServer`、`media`、`memory`、`modelBridge`、`permissionConnector`、`plugins`、`profile`、`qqChatMemory`、`registry`、`routes`、`science`、`steering`、`tools`、`turn`、`workspaceCollab`、`workspaceToolkit`。

现阶段应优先复核仍反向引用路由的 `desktop`、`media`、`mobile`、`plugins`、`registry`。其中组装入口与领域调用需要分别判断，不能通过把依赖挪进一个统一门面来消除计数。

## 双读分支参考值

`plan/kernelReadPairs` 的 `219a9231` 共有 281 条显式引用、42 对双向引用。其 `driver → plugins` 和 `driver → builtinTools` 来自双读接入。合流前不要把这些差异归入本分支的计数。

## 复核口径

1. 各个快照均用 `git ls-tree -r` 和对象库读取 `crates/codaRuntime/src` 的 Rust 文件。排除入口 `lib.rs`，按第一级目录或同名 .rs 文件归组。
2. 掩去注释、字符串及字符字面量，提取 `crate::name` 和 `crate::{name, ...}` 里各顶层名，排除自身与非模块名，按有序对去重。双向对只计一次。所有平台与 feature 合并，不展开宏、不解析别名及相对路径。词法扫描有漏计和误计可能。
3. 下列链接按 `582ff25d` 标行，打开固定提交中的文件，每条边给出一个文件的首个命中。改版后以模块和符号定位。依次将每个相对 src 的路径、NUL、统一 LF 的 UTF-8 内容、NUL 按 Git 列表顺序送入 SHA-256。

`7a940add24efb43fc0f16f4d473f62044f1abc97e247f1c29a6066df5b1ff0cb`

## 模块总览

| 模块 | 文件 | 引用其他模块 | 被其他模块引用 | 其中双向 |
|---|---:|---:|---:|---:|
| [desktop](#desktop) | 24 | 35 | 17 | 11 |
| [registry](#registry) | 13 | 20 | 10 | 6 |
| [plugins](#plugins) | 28 | 17 | 11 | 6 |
| [builtinTools](#builtintools) | 27 | 17 | 7 | 5 |
| [routes](#routes) | 123 | 38 | 5 | 4 |
| [turn](#turn) | 9 | 7 | 12 | 4 |
| [permissionConnector](#permissionconnector) | 1 | 7 | 5 | 3 |
| [qqChatMemory](#qqchatmemory) | 1 | 6 | 5 | 3 |
| [media](#media) | 10 | 5 | 8 | 3 |
| [science](#science) | 3 | 10 | 3 | 2 |
| [memory](#memory) | 17 | 8 | 7 | 2 |
| [groupRoom](#grouproom) | 7 | 19 | 3 | 1 |
| [management](#management) | 4 | 14 | 2 | 1 |
| [harnessToolkit](#harnesstoolkit) | 3 | 9 | 2 | 1 |
| [workspaceToolkit](#workspacetoolkit) | 4 | 7 | 4 | 1 |
| [approval](#approval) | 7 | 6 | 19 | 1 |
| [dispatch](#dispatch) | 1 | 6 | 7 | 1 |
| [interactions](#interactions) | 2 | 4 | 7 | 1 |
| [goal](#goal) | 3 | 3 | 5 | 1 |
| [mcpServer](#mcpserver) | 8 | 3 | 5 | 1 |
| [steering](#steering) | 1 | 3 | 4 | 1 |
| [workspaceCollab](#workspacecollab) | 1 | 3 | 4 | 1 |
| [driver](#driver) | 7 | 9 | 12 | 0 |
| [browserToolkit](#browsertoolkit) | 1 | 7 | 2 | 0 |
| [mobile](#mobile) | 5 | 7 | 0 | 0 |
| [mcpClient](#mcpclient) | 11 | 5 | 2 | 0 |
| [delegation](#delegation) | 6 | 3 | 8 | 0 |
| [modelBridge](#modelbridge) | 9 | 2 | 1 | 0 |
| [profile](#profile) | 2 | 2 | 10 | 0 |
| [tools](#tools) | 3 | 2 | 10 | 0 |
| [context](#context) | 7 | 1 | 6 | 0 |
| [events](#events) | 6 | 1 | 7 | 0 |
| [history](#history) | 17 | 1 | 10 | 0 |
| [model](#model) | 4 | 1 | 14 | 0 |
| [usage](#usage) | 1 | 1 | 2 | 0 |
| [activity](#activity) | 1 | 0 | 2 | 0 |
| [botIdentity](#botidentity) | 1 | 0 | 3 | 0 |
| [docExtract](#docextract) | 1 | 0 | 1 | 0 |
| [executors](#executors) | 15 | 0 | 4 | 0 |
| [files](#files) | 6 | 0 | 6 | 0 |
| [loopback](#loopback) | 1 | 0 | 1 | 0 |
| [policy](#policy) | 5 | 0 | 12 | 0 |
| [pricing](#pricing) | 1 | 0 | 2 | 0 |
| [productState](#productstate) | 1 | 0 | 4 | 0 |
| [remoteDesktop](#remotedesktop) | 5 | 0 | 1 | 0 |
| [request](#request) | 1 | 0 | 7 | 0 |
| [settings](#settings) | 1 | 0 | 5 | 0 |
| [shell](#shell) | 7 | 0 | 5 | 0 |

## 各模块引用位置

### activity

未检出对其他顶层模块的显式引用。

### approval

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `interactions` | [双向](#interactions) | 1 | [`approval/mod.rs#L38`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/approval/mod.rs#L38) |
| `context` | — | 2 | [`approval/media.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/approval/media.rs#L8) |
| `model` | — | 1 | [`approval/intent.rs#L2`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/approval/intent.rs#L2) |
| `policy` | — | 1 | [`approval/mod.rs#L33`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/approval/mod.rs#L33) |
| `profile` | — | 1 | [`approval/mod.rs#L39`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/approval/mod.rs#L39) |
| `tools` | — | 2 | [`approval/mod.rs#L40`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/approval/mod.rs#L40) |

### botIdentity

未检出对其他顶层模块的显式引用。

### browserToolkit

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`browserToolkit/mod.rs#L378`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/browserToolkit/mod.rs#L378) |
| `builtinTools` | — | 1 | [`browserToolkit/mod.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/browserToolkit/mod.rs#L9) |
| `desktop` | — | 1 | [`browserToolkit/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/browserToolkit/mod.rs#L13) |
| `executors` | — | 1 | [`browserToolkit/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/browserToolkit/mod.rs#L14) |
| `mcpServer` | — | 1 | [`browserToolkit/mod.rs#L15`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/browserToolkit/mod.rs#L15) |
| `plugins` | — | 1 | [`browserToolkit/mod.rs#L19`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/browserToolkit/mod.rs#L19) |
| `registry` | — | 1 | [`browserToolkit/mod.rs#L380`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/browserToolkit/mod.rs#L380) |

### builtinTools

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 4 | [`builtinTools/harnessRemoteGate.rs#L6`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/harnessRemoteGate.rs#L6) |
| `harnessToolkit` | [双向](#harnesstoolkit) | 1 | [`builtinTools/harnessRemoteCaller.rs#L14`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/harnessRemoteCaller.rs#L14) |
| `permissionConnector` | [双向](#permissionconnector) | 1 | [`builtinTools/permissionConnector.rs#L12`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/permissionConnector.rs#L12) |
| `plugins` | [双向](#plugins) | 12 | [`builtinTools/askUser.rs#L4`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| `registry` | [双向](#registry) | 2 | [`builtinTools/canvas.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/canvas.rs#L8) |
| `approval` | — | 9 | [`builtinTools/browser.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/browser.rs#L8) |
| `driver` | — | 13 | [`builtinTools/askUser.rs#L4`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| `files` | — | 4 | [`builtinTools/biliEyes.rs#L13`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/biliEyes.rs#L13) |
| `interactions` | — | 2 | [`builtinTools/canvas.rs#L6`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/canvas.rs#L6) |
| `model` | — | 2 | [`builtinTools/browserAgent.rs#L15`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/browserAgent.rs#L15) |
| `policy` | — | 1 | [`builtinTools/permissionConnector.rs#L13`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/permissionConnector.rs#L13) |
| `productState` | — | 1 | [`builtinTools/harnessRemoteCaller.rs#L69`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/harnessRemoteCaller.rs#L69) |
| `profile` | — | 1 | [`builtinTools/workspace.rs#L16`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/workspace.rs#L16) |
| `qqChatMemory` | — | 1 | [`builtinTools/qqOfficial.rs#L696`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/qqOfficial.rs#L696) |
| `tools` | — | 2 | [`builtinTools/askUser.rs#L4`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| `workspaceCollab` | — | 1 | [`builtinTools/workspace.rs#L18`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/workspace.rs#L18) |
| `workspaceToolkit` | — | 1 | [`builtinTools/workspace.rs#L19`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/builtinTools/workspace.rs#L19) |

### context

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `model` | — | 2 | [`context/compact.rs#L122`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/context/compact.rs#L122) |

### delegation

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`delegation/mod.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/delegation/mod.rs#L9) |
| `driver` | — | 1 | [`delegation/tools.rs#L2`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/delegation/tools.rs#L2) |
| `history` | — | 3 | [`delegation/background.rs#L92`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/delegation/background.rs#L92) |

### desktop

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `builtinTools` | [双向](#builtintools) | 5 | [`desktop/catalog.rs#L376`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L376) |
| `dispatch` | [双向](#dispatch) | 4 | [`desktop/catalog.rs#L89`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L89) |
| `groupRoom` | [双向](#grouproom) | 1 | [`desktop/mod.rs#L210`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/mod.rs#L210) |
| `management` | [双向](#management) | 2 | [`desktop/mod.rs#L22`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/mod.rs#L22) |
| `memory` | [双向](#memory) | 8 | [`desktop/catalog.rs#L17`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L17) |
| `permissionConnector` | [双向](#permissionconnector) | 1 | [`desktop/execution.rs#L568`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/execution.rs#L568) |
| `plugins` | [双向](#plugins) | 5 | [`desktop/catalog.rs#L6`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L6) |
| `qqChatMemory` | [双向](#qqchatmemory) | 1 | [`desktop/resources.rs#L493`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/resources.rs#L493) |
| `registry` | [双向](#registry) | 7 | [`desktop/catalog.rs#L21`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L21) |
| `routes` | [双向](#routes) | 4 | [`desktop/children.rs#L123`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/children.rs#L123) |
| `science` | [双向](#science) | 2 | [`desktop/catalog.rs#L568`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L568) |
| `activity` | — | 2 | [`desktop/execution.rs#L1182`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/execution.rs#L1182) |
| `approval` | — | 9 | [`desktop/catalog.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L8) |
| `botIdentity` | — | 1 | [`desktop/reads.rs#L25`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/reads.rs#L25) |
| `context` | — | 3 | [`desktop/execution.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/execution.rs#L8) |
| `delegation` | — | 6 | [`desktop/catalog.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L9) |
| `driver` | — | 6 | [`desktop/catalog.rs#L10`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L10) |
| `events` | — | 1 | [`desktop/execution.rs#L14`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/execution.rs#L14) |
| `executors` | — | 3 | [`desktop/execution.rs#L493`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/execution.rs#L493) |
| `files` | — | 3 | [`desktop/catalog.rs#L14`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L14) |
| `goal` | — | 7 | [`desktop/catalog.rs#L94`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L94) |
| `history` | — | 6 | [`desktop/children.rs#L4`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/children.rs#L4) |
| `interactions` | — | 5 | [`desktop/catalog.rs#L15`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L15) |
| `mcpClient` | — | 2 | [`desktop/catalog.rs#L16`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L16) |
| `media` | — | 1 | [`desktop/mod.rs#L99`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/mod.rs#L99) |
| `model` | — | 8 | [`desktop/catalog.rs#L18`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L18) |
| `policy` | — | 9 | [`desktop/catalog.rs#L19`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L19) |
| `productState` | — | 1 | [`desktop/catalog/discovery.rs#L126`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog/discovery.rs#L126) |
| `profile` | — | 7 | [`desktop/catalog.rs#L20`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L20) |
| `request` | — | 2 | [`desktop/locale.rs#L1`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/locale.rs#L1) |
| `shell` | — | 2 | [`desktop/catalog.rs#L30`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L30) |
| `steering` | — | 1 | [`desktop/execution.rs#L1131`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/execution.rs#L1131) |
| `tools` | — | 5 | [`desktop/catalog.rs#L31`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/catalog.rs#L31) |
| `turn` | — | 8 | [`desktop/children.rs#L5`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/children.rs#L5) |
| `workspaceCollab` | — | 1 | [`desktop/mod.rs#L118`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/desktop/mod.rs#L118) |

### dispatch

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 1 | [`dispatch.rs#L3`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/dispatch.rs#L3) |
| `delegation` | — | 1 | [`dispatch.rs#L349`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/dispatch.rs#L349) |
| `groupRoom` | — | 1 | [`dispatch.rs#L4`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/dispatch.rs#L4) |
| `management` | — | 1 | [`dispatch.rs#L5`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/dispatch.rs#L5) |
| `request` | — | 1 | [`dispatch.rs#L6`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/dispatch.rs#L6) |
| `turn` | — | 1 | [`dispatch.rs#L7`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/dispatch.rs#L7) |

### docExtract

未检出对其他顶层模块的显式引用。

### driver

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 3 | [`driver/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/driver/mod.rs#L10) |
| `context` | — | 3 | [`driver/mod.rs#L11`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/driver/mod.rs#L11) |
| `events` | — | 2 | [`driver/mod.rs#L15`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/driver/mod.rs#L15) |
| `files` | — | 1 | [`driver/native.rs#L4`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/driver/native.rs#L4) |
| `history` | — | 2 | [`driver/history.rs#L2`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/driver/history.rs#L2) |
| `memory` | — | 1 | [`driver/native.rs#L5`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/driver/native.rs#L5) |
| `model` | — | 1 | [`driver/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/driver/mod.rs#L17) |
| `shell` | — | 1 | [`driver/native.rs#L6`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/driver/native.rs#L6) |
| `steering` | — | 2 | [`driver/history.rs#L2`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/driver/history.rs#L2) |

### events

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `goal` | — | 1 | [`events/result.rs#L113`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/events/result.rs#L113) |

### executors

未检出对其他顶层模块的显式引用。

### files

未检出对其他顶层模块的显式引用。

### goal

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `turn` | [双向](#turn) | 1 | [`goal/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/goal/mod.rs#L13) |
| `approval` | — | 2 | [`goal/mod.rs#L11`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/goal/mod.rs#L11) |
| `driver` | — | 1 | [`goal/mod.rs#L12`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/goal/mod.rs#L12) |

### groupRoom

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 2 | [`groupRoom/mod.rs#L18`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/mod.rs#L18) |
| `activity` | — | 1 | [`groupRoom/worker.rs#L23`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/worker.rs#L23) |
| `approval` | — | 3 | [`groupRoom/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/mod.rs#L17) |
| `context` | — | 1 | [`groupRoom/worker.rs#L25`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/worker.rs#L25) |
| `driver` | — | 2 | [`groupRoom/tools.rs#L12`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/tools.rs#L12) |
| `events` | — | 2 | [`groupRoom/mod.rs#L20`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/mod.rs#L20) |
| `executors` | — | 1 | [`groupRoom/worker.rs#L293`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/worker.rs#L293) |
| `files` | — | 1 | [`groupRoom/worker.rs#L30`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/worker.rs#L30) |
| `history` | — | 5 | [`groupRoom/mod.rs#L21`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/mod.rs#L21) |
| `interactions` | — | 1 | [`groupRoom/worker.rs#L35`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/worker.rs#L35) |
| `memory` | — | 1 | [`groupRoom/worker.rs#L36`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/worker.rs#L36) |
| `model` | — | 1 | [`groupRoom/worker.rs#L37`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/worker.rs#L37) |
| `plugins` | — | 1 | [`groupRoom/worker.rs#L1615`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/worker.rs#L1615) |
| `policy` | — | 2 | [`groupRoom/mention.rs#L4`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/mention.rs#L4) |
| `profile` | — | 1 | [`groupRoom/worker.rs#L39`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/worker.rs#L39) |
| `request` | — | 3 | [`groupRoom/mod.rs#L19`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/mod.rs#L19) |
| `steering` | — | 1 | [`groupRoom/worker.rs#L40`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/worker.rs#L40) |
| `tools` | — | 1 | [`groupRoom/worker.rs#L41`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/worker.rs#L41) |
| `turn` | — | 2 | [`groupRoom/mod.rs#L25`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/groupRoom/mod.rs#L25) |

### harnessToolkit

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `builtinTools` | [双向](#builtintools) | 1 | [`harnessToolkit/mod.rs#L15`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/harnessToolkit/mod.rs#L15) |
| `approval` | — | 1 | [`harnessToolkit/mod.rs#L260`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/harnessToolkit/mod.rs#L260) |
| `browserToolkit` | — | 1 | [`harnessToolkit/mod.rs#L291`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/harnessToolkit/mod.rs#L291) |
| `desktop` | — | 1 | [`harnessToolkit/mod.rs#L16`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/harnessToolkit/mod.rs#L16) |
| `mcpServer` | — | 1 | [`harnessToolkit/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/harnessToolkit/mod.rs#L17) |
| `plugins` | — | 2 | [`harnessToolkit/grants.rs#L258`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/harnessToolkit/grants.rs#L258) |
| `productState` | — | 1 | [`harnessToolkit/mod.rs#L64`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/harnessToolkit/mod.rs#L64) |
| `registry` | — | 1 | [`harnessToolkit/mod.rs#L262`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/harnessToolkit/mod.rs#L262) |
| `workspaceToolkit` | — | 1 | [`harnessToolkit/mod.rs#L289`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/harnessToolkit/mod.rs#L289) |

### history

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `goal` | — | 2 | [`history/work/messages.rs#L106`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/history/work/messages.rs#L106) |

### interactions

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | [双向](#approval) | 1 | [`interactions.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/interactions.rs#L9) |
| `request` | — | 1 | [`interactions.rs#L41`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/interactions.rs#L41) |
| `tools` | — | 1 | [`interactions.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/interactions.rs#L9) |
| `turn` | — | 1 | [`interactions.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/interactions.rs#L9) |

### loopback

未检出对其他顶层模块的显式引用。

### management

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 1 | [`management/single.rs#L85`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/single.rs#L85) |
| `approval` | — | 1 | [`management/single.rs#L4`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/single.rs#L4) |
| `context` | — | 2 | [`management/mod.rs#L649`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/mod.rs#L649) |
| `driver` | — | 2 | [`management/mod.rs#L649`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/mod.rs#L649) |
| `events` | — | 1 | [`management/single.rs#L7`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/single.rs#L7) |
| `goal` | — | 1 | [`management/mod.rs#L296`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/mod.rs#L296) |
| `history` | — | 2 | [`management/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/mod.rs#L10) |
| `interactions` | — | 3 | [`management/callbacks.rs#L4`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/callbacks.rs#L4) |
| `model` | — | 1 | [`management/single.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/single.rs#L9) |
| `profile` | — | 1 | [`management/single.rs#L10`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/single.rs#L10) |
| `request` | — | 3 | [`management/callbacks.rs#L3`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/callbacks.rs#L3) |
| `shell` | — | 1 | [`management/mod.rs#L216`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/mod.rs#L216) |
| `tools` | — | 1 | [`management/single.rs#L11`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/single.rs#L11) |
| `turn` | — | 2 | [`management/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/management/mod.rs#L14) |

### mcpClient

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`mcpClient/tools.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mcpClient/tools.rs#L9) |
| `context` | — | 1 | [`mcpClient/tools.rs#L10`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mcpClient/tools.rs#L10) |
| `driver` | — | 1 | [`mcpClient/tools.rs#L11`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mcpClient/tools.rs#L11) |
| `shell` | — | 1 | [`mcpClient/stdio.rs#L207`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mcpClient/stdio.rs#L207) |
| `tools` | — | 2 | [`mcpClient/config.rs#L3`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mcpClient/config.rs#L3) |

### mcpServer

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `registry` | [双向](#registry) | 2 | [`mcpServer/access.rs#L5`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mcpServer/access.rs#L5) |
| `desktop` | — | 3 | [`mcpServer/access.rs#L85`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mcpServer/access.rs#L85) |
| `dispatch` | — | 2 | [`mcpServer/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mcpServer/mod.rs#L17) |

### media

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `plugins` | [双向](#plugins) | 1 | [`media/service.rs#L10`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/media/service.rs#L10) |
| `routes` | [双向](#routes) | 1 | [`media/service.rs#L11`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/media/service.rs#L11) |
| `turn` | [双向](#turn) | 1 | [`media/tasks.rs#L61`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/media/tasks.rs#L61) |
| `pricing` | — | 1 | [`media/validation.rs#L327`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/media/validation.rs#L327) |
| `settings` | — | 1 | [`media/service.rs#L19`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/media/service.rs#L19) |

### memory

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 1 | [`memory/consolidate.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/memory/consolidate.rs#L9) |
| `qqChatMemory` | [双向](#qqchatmemory) | 1 | [`memory/consolidate.rs#L972`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/memory/consolidate.rs#L972) |
| `approval` | — | 2 | [`memory/consolidate.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/memory/consolidate.rs#L8) |
| `botIdentity` | — | 1 | [`memory/archive.rs#L106`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/memory/archive.rs#L106) |
| `history` | — | 2 | [`memory/sidecar/batch.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/memory/sidecar/batch.rs#L8) |
| `media` | — | 1 | [`memory/consolidate.rs#L10`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/memory/consolidate.rs#L10) |
| `model` | — | 3 | [`memory/consolidate.rs#L11`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/memory/consolidate.rs#L11) |
| `policy` | — | 3 | [`memory/consolidate.rs#L12`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/memory/consolidate.rs#L12) |

### mobile

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | — | 5 | [`mobile/exports.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mobile/exports.rs#L9) |
| `dispatch` | — | 5 | [`mobile/exports.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mobile/exports.rs#L9) |
| `media` | — | 1 | [`mobile/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mobile/mod.rs#L14) |
| `model` | — | 1 | [`mobile/mod.rs#L15`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mobile/mod.rs#L15) |
| `routes` | — | 2 | [`mobile/gateway.rs#L17`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mobile/gateway.rs#L17) |
| `settings` | — | 1 | [`mobile/mod.rs#L20`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mobile/mod.rs#L20) |
| `turn` | — | 2 | [`mobile/mod.rs#L21`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/mobile/mod.rs#L21) |

### model

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `usage` | — | 2 | [`model/mod.rs#L203`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/model/mod.rs#L203) |

### modelBridge

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | — | 1 | [`modelBridge/inputs.rs#L5`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/modelBridge/inputs.rs#L5) |
| `model` | — | 5 | [`modelBridge/catalog.rs#L5`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/modelBridge/catalog.rs#L5) |

### permissionConnector

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `builtinTools` | [双向](#builtintools) | 1 | [`permissionConnector.rs#L65`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/permissionConnector.rs#L65) |
| `desktop` | [双向](#desktop) | 1 | [`permissionConnector.rs#L12`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/permissionConnector.rs#L12) |
| `plugins` | [双向](#plugins) | 1 | [`permissionConnector.rs#L322`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/permissionConnector.rs#L322) |
| `approval` | — | 1 | [`permissionConnector.rs#L11`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/permissionConnector.rs#L11) |
| `history` | — | 1 | [`permissionConnector.rs#L13`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/permissionConnector.rs#L13) |
| `memory` | — | 1 | [`permissionConnector.rs#L1088`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/permissionConnector.rs#L1088) |
| `policy` | — | 1 | [`permissionConnector.rs#L14`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/permissionConnector.rs#L14) |

### plugins

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `builtinTools` | [双向](#builtintools) | 5 | [`plugins/background/qqOfficial.rs#L2618`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L2618) |
| `desktop` | [双向](#desktop) | 7 | [`plugins/background/mailbox.rs#L6`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/background/mailbox.rs#L6) |
| `media` | [双向](#media) | 3 | [`plugins/services.rs#L162`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/services.rs#L162) |
| `permissionConnector` | [双向](#permissionconnector) | 2 | [`plugins/background/mod.rs#L340`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/background/mod.rs#L340) |
| `qqChatMemory` | [双向](#qqchatmemory) | 1 | [`plugins/background/qqOfficial.rs#L2486`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L2486) |
| `routes` | [双向](#routes) | 2 | [`plugins/background/mod.rs#L547`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/background/mod.rs#L547) |
| `approval` | — | 4 | [`plugins/executor.rs#L7`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/executor.rs#L7) |
| `delegation` | — | 1 | [`plugins/background/qqOfficial.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L8) |
| `dispatch` | — | 2 | [`plugins/background/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/background/mod.rs#L14) |
| `driver` | — | 2 | [`plugins/executor.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/executor.rs#L8) |
| `files` | — | 4 | [`plugins/executor.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/executor.rs#L9) |
| `history` | — | 2 | [`plugins/background/qqOfficial.rs#L13`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L13) |
| `interactions` | — | 3 | [`plugins/executor.rs#L10`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/executor.rs#L10) |
| `model` | — | 2 | [`plugins/services/catalog.rs#L6`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/services/catalog.rs#L6) |
| `policy` | — | 1 | [`plugins/installer.rs#L14`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/installer.rs#L14) |
| `settings` | — | 3 | [`plugins/background/mod.rs#L16`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/background/mod.rs#L16) |
| `tools` | — | 2 | [`plugins/services/schema.rs#L3`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/plugins/services/schema.rs#L3) |

### policy

未检出对其他顶层模块的显式引用。

### pricing

未检出对其他顶层模块的显式引用。

### productState

未检出对其他顶层模块的显式引用。

### profile

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `delegation` | — | 1 | [`profile.rs#L69`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/profile.rs#L69) |
| `policy` | — | 2 | [`profile.rs#L5`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/profile.rs#L5) |

### qqChatMemory

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 1 | [`qqChatMemory.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/qqChatMemory.rs#L8) |
| `memory` | [双向](#memory) | 1 | [`qqChatMemory.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/qqChatMemory.rs#L9) |
| `plugins` | [双向](#plugins) | 1 | [`qqChatMemory.rs#L285`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/qqChatMemory.rs#L285) |
| `delegation` | — | 1 | [`qqChatMemory.rs#L7`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/qqChatMemory.rs#L7) |
| `model` | — | 1 | [`qqChatMemory.rs#L809`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/qqChatMemory.rs#L809) |
| `policy` | — | 1 | [`qqChatMemory.rs#L10`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/qqChatMemory.rs#L10) |

### registry

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `builtinTools` | [双向](#builtintools) | 2 | [`registry/collab/manage.rs#L600`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/manage.rs#L600) |
| `desktop` | [双向](#desktop) | 8 | [`registry/collab/manage.rs#L339`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/manage.rs#L339) |
| `mcpServer` | [双向](#mcpserver) | 2 | [`registry/control.rs#L5`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/control.rs#L5) |
| `routes` | [双向](#routes) | 2 | [`registry/collab/descriptors.rs#L2`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/descriptors.rs#L2) |
| `science` | [双向](#science) | 1 | [`registry/mcpSource.rs#L30`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/mcpSource.rs#L30) |
| `turn` | [双向](#turn) | 1 | [`registry/collab/manage.rs#L344`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/manage.rs#L344) |
| `approval` | — | 7 | [`registry/collab/messaging.rs#L11`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/messaging.rs#L11) |
| `delegation` | — | 2 | [`registry/collab/messaging.rs#L12`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/messaging.rs#L12) |
| `dispatch` | — | 5 | [`registry/collab/messaging.rs#L13`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/messaging.rs#L13) |
| `driver` | — | 7 | [`registry/collab/messaging.rs#L14`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/messaging.rs#L14) |
| `files` | — | 2 | [`registry/mcpSource.rs#L21`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/mcpSource.rs#L21) |
| `history` | — | 1 | [`registry/collab/messaging.rs#L15`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/messaging.rs#L15) |
| `interactions` | — | 4 | [`registry/collab/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/mod.rs#L17) |
| `media` | — | 1 | [`registry/media.rs#L12`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/media.rs#L12) |
| `permissionConnector` | — | 1 | [`registry/collab/manage.rs#L337`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/manage.rs#L337) |
| `plugins` | — | 5 | [`registry/collab/manage.rs#L647`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/manage.rs#L647) |
| `policy` | — | 3 | [`registry/collab/messaging.rs#L16`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/messaging.rs#L16) |
| `profile` | — | 3 | [`registry/collab/manage.rs#L609`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/collab/manage.rs#L609) |
| `settings` | — | 1 | [`registry/teams.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/teams.rs#L8) |
| `tools` | — | 2 | [`registry/mcpSource.rs#L27`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/registry/mcpSource.rs#L27) |

### remoteDesktop

未检出对其他顶层模块的显式引用。

### request

未检出对其他顶层模块的显式引用。

### routes

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 18 | [`routes/ai/generate.rs#L20`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/ai/generate.rs#L20) |
| `media` | [双向](#media) | 4 | [`routes/ai/generate.rs#L23`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/ai/generate.rs#L23) |
| `plugins` | [双向](#plugins) | 10 | [`routes/agent/skills.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/agent/skills.rs#L8) |
| `registry` | [双向](#registry) | 8 | [`routes/browser.rs#L19`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/browser.rs#L19) |
| `approval` | — | 4 | [`routes/science/chat.rs#L18`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/science/chat.rs#L18) |
| `botIdentity` | — | 1 | [`routes/bot/registry.rs#L7`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/bot/registry.rs#L7) |
| `browserToolkit` | — | 1 | [`routes/mod.rs#L256`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/mod.rs#L256) |
| `builtinTools` | — | 4 | [`routes/bot/crud.rs#L549`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/bot/crud.rs#L549) |
| `delegation` | — | 3 | [`routes/bot/scheduler.rs#L16`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/bot/scheduler.rs#L16) |
| `dispatch` | — | 42 | [`routes/account.rs#L3`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/account.rs#L3) |
| `docExtract` | — | 2 | [`routes/ai/generate.rs#L22`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/ai/generate.rs#L22) |
| `driver` | — | 1 | [`routes/science/chat.rs#L23`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/science/chat.rs#L23) |
| `events` | — | 3 | [`routes/harnessAcp/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/harnessAcp/mod.rs#L10) |
| `executors` | — | 7 | [`routes/audio.rs#L14`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/audio.rs#L14) |
| `groupRoom` | — | 2 | [`routes/bot/group.rs#L11`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/bot/group.rs#L11) |
| `harnessToolkit` | — | 3 | [`routes/harnessRemote/link.rs#L246`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/harnessRemote/link.rs#L246) |
| `history` | — | 2 | [`routes/agent/convertHistories.rs#L12`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/agent/convertHistories.rs#L12) |
| `loopback` | — | 1 | [`routes/music/netease.rs#L163`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/music/netease.rs#L163) |
| `mcpClient` | — | 3 | [`routes/files/clone.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/files/clone.rs#L8) |
| `mcpServer` | — | 2 | [`routes/connection/runtime.rs#L13`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/connection/runtime.rs#L13) |
| `memory` | — | 9 | [`routes/bot/crud.rs#L640`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/bot/crud.rs#L640) |
| `model` | — | 10 | [`routes/ai/generate.rs#L28`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/ai/generate.rs#L28) |
| `modelBridge` | — | 1 | [`routes/mod.rs#L250`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/mod.rs#L250) |
| `permissionConnector` | — | 1 | [`routes/bot/crud.rs#L1548`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/bot/crud.rs#L1548) |
| `policy` | — | 9 | [`routes/bot/crud.rs#L19`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/bot/crud.rs#L19) |
| `productState` | — | 2 | [`routes/mod.rs#L591`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/mod.rs#L591) |
| `profile` | — | 8 | [`routes/bot/crud.rs#L205`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/bot/crud.rs#L205) |
| `qqChatMemory` | — | 2 | [`routes/plugins/tools.rs#L1090`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/plugins/tools.rs#L1090) |
| `remoteDesktop` | — | 1 | [`routes/remoteDesktop.rs#L12`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/remoteDesktop.rs#L12) |
| `request` | — | 1 | [`routes/usage.rs#L5`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/usage.rs#L5) |
| `science` | — | 8 | [`routes/mod.rs#L263`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/mod.rs#L263) |
| `settings` | — | 1 | [`routes/settings/store.rs#L2`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/settings/store.rs#L2) |
| `shell` | — | 1 | [`routes/harnessRemote/link.rs#L252`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/harnessRemote/link.rs#L252) |
| `tools` | — | 8 | [`routes/bot/memory.rs#L6`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/bot/memory.rs#L6) |
| `turn` | — | 73 | [`routes/account.rs#L3`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/account.rs#L3) |
| `usage` | — | 1 | [`routes/usage.rs#L7`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/usage.rs#L7) |
| `workspaceCollab` | — | 7 | [`routes/workspaceCollab/docs.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/workspaceCollab/docs.rs#L8) |
| `workspaceToolkit` | — | 2 | [`routes/mod.rs#L259`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/routes/mod.rs#L259) |

### science

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 1 | [`science/modelBridge.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/science/modelBridge.rs#L8) |
| `registry` | [双向](#registry) | 1 | [`science/toolBridge.rs#L13`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/science/toolBridge.rs#L13) |
| `approval` | — | 1 | [`science/toolBridge.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/science/toolBridge.rs#L8) |
| `dispatch` | — | 1 | [`science/modelBridge.rs#L489`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/science/modelBridge.rs#L489) |
| `driver` | — | 1 | [`science/toolBridge.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/science/toolBridge.rs#L9) |
| `media` | — | 1 | [`science/modelBridge.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/science/modelBridge.rs#L9) |
| `memory` | — | 2 | [`science/modelBridge.rs#L10`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/science/modelBridge.rs#L10) |
| `model` | — | 2 | [`science/modelBridge.rs#L11`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/science/modelBridge.rs#L11) |
| `profile` | — | 1 | [`science/toolBridge.rs#L12`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/science/toolBridge.rs#L12) |
| `turn` | — | 1 | [`science/modelBridge.rs#L15`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/science/modelBridge.rs#L15) |

### settings

未检出对其他顶层模块的显式引用。

### shell

未检出对其他顶层模块的显式引用。

### steering

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `turn` | [双向](#turn) | 1 | [`steering.rs#L3`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/steering.rs#L3) |
| `approval` | — | 1 | [`steering.rs#L3`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/steering.rs#L3) |
| `events` | — | 1 | [`steering.rs#L3`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/steering.rs#L3) |

### tools

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `policy` | — | 1 | [`tools.rs#L6`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/tools.rs#L6) |
| `profile` | — | 1 | [`tools.rs#L7`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/tools.rs#L7) |

### turn

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `goal` | [双向](#goal) | 2 | [`turn/input.rs#L26`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/turn/input.rs#L26) |
| `media` | [双向](#media) | 1 | [`turn/mod.rs#L376`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/turn/mod.rs#L376) |
| `registry` | [双向](#registry) | 1 | [`turn/single.rs#L199`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/turn/single.rs#L199) |
| `steering` | [双向](#steering) | 2 | [`turn/background.rs#L72`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/turn/background.rs#L72) |
| `delegation` | — | 2 | [`turn/background.rs#L2`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/turn/background.rs#L2) |
| `events` | — | 3 | [`turn/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/turn/mod.rs#L13) |
| `request` | — | 2 | [`turn/mod.rs#L12`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/turn/mod.rs#L12) |

### usage

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `pricing` | — | 1 | [`usage.rs#L3`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/usage.rs#L3) |

### workspaceCollab

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `workspaceToolkit` | [双向](#workspacetoolkit) | 1 | [`workspaceCollab/mod.rs#L79`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/workspaceCollab/mod.rs#L79) |
| `driver` | — | 1 | [`workspaceCollab/mod.rs#L8`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/workspaceCollab/mod.rs#L8) |
| `registry` | — | 1 | [`workspaceCollab/mod.rs#L9`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/workspaceCollab/mod.rs#L9) |

### workspaceToolkit

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `workspaceCollab` | [双向](#workspacecollab) | 1 | [`workspaceToolkit/mod.rs#L24`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/workspaceToolkit/mod.rs#L24) |
| `approval` | — | 1 | [`workspaceToolkit/caller.rs#L7`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/workspaceToolkit/caller.rs#L7) |
| `desktop` | — | 1 | [`workspaceToolkit/mod.rs#L18`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/workspaceToolkit/mod.rs#L18) |
| `mcpServer` | — | 1 | [`workspaceToolkit/mod.rs#L19`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/workspaceToolkit/mod.rs#L19) |
| `plugins` | — | 2 | [`workspaceToolkit/grants.rs#L222`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/workspaceToolkit/grants.rs#L222) |
| `profile` | — | 1 | [`workspaceToolkit/mod.rs#L23`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/workspaceToolkit/mod.rs#L23) |
| `registry` | — | 1 | [`workspaceToolkit/mod.rs#L274`](https://github.com/ZASENJC/codabot/blob/582ff25d3f4ddcf4ce9582b806c0189d06f591ab/crates/codaRuntime/src/workspaceToolkit/mod.rs#L274) |
