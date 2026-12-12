# codaRuntime 依赖索引

[返回解耦方案](./codaDecouplingPlan.md) · 2026-12-12 · 路径相对 `crates/codaRuntime/src/`

每行表示一个模块显式引用另一个模块。先看「双向」和涉及文件数，点击源码位置核查。类型引用、重导出、具体调用都计入，所有权环须另外检查字段、闭包和构造路径。

## 首批改后复扫

以 dev 的 `d595fcc8` 为实现基线，单独对比本分支。下方详细位置表固定在双读对照提交，便于该分支合流时复核，不能据此把双读改动计入本次成果。

| 实现阶段 | 模块 | 有向边 | 双向对 | 最大强连通分量 |
|---|---:|---:|---:|---:|
| dev 基线 | 42 | 277 | 40 | 35 |
| A1–A3 和 B1（`5c8e9ff0`） | 42 | 279 | 41 | 35 |
| 加入 D1（`ce8ee3ae`） | 43 | 280 | 38 | 35 |

分派器接手群聊生命周期后，群聊对请求类型的引用使两个模块互相依赖。D1 让群聊、回合、管理和交互层直接引用独立请求类型，保留分派器的兼容导出。同步审查错误由桌面适配层传播，内置工具不再为此引入回合类型。总引用增加 3 条，直接双向对减少 2 对，大循环仍存在。对象能否回收还要看实际启停和在途任务。

## 三个快照

| 快照 | 模块 | 源文件 | 有向边 | 双向对 | 最大强连通分量 |
|---|---:|---:|---:|---:|---:|
| plan/kernelReadPairs 219a9231 | 42 | 413 | 281 | 42 | 35 |
| 双读前 2355db4e | 42 | 413 | 279 | 40 | 35 |
| dev d595fcc8 | 42 | 412 | 277 | 40 | 35 |

`219a9231` 相对双读前新增 `driver → plugins`、`driver → builtinTools`，没有移除旧边。

`219a9231` 相对 dev 多出 `context → turn`、`driver → plugins`、`driver → builtinTools`、`driver → turn`，没有移除 dev 的引用。

`219a9231` 最大强连通分量内的顶层模块为 `approval`、`browserToolkit`、`builtinTools`、`context`、`delegation`、`desktop`、`dispatch`、`driver`、`events`、`goal`、`groupRoom`、`harnessToolkit`、`history`、`interactions`、`management`、`mcpClient`、`mcpServer`、`media`、`memory`、`model`、`modelBridge`、`permissionConnector`、`plugins`、`policy`、`profile`、`qqChatMemory`、`registry`、`remoteDesktop`、`routes`、`science`、`steering`、`tools`、`turn`、`workspaceCollab`、`workspaceToolkit`。

## 哪些改动真能让模块独立

把当前依赖图复制一份，仅按下列顺序删边，不加入新实现的引用。使用两次深度优先遍历求强连通分量。下表是静态推演，不能代替改后重新分析。

| 累计删边 | 本步移除 | 双向对 | 最大强连通分量 |
|---:|---|---:|---:|
| 0 | 双读分支快照 | 42 | 35 |
| 2 | `driver → builtinTools`、`driver → plugins` | 40 | 35 |
| 8 | `turn → dispatch`、`management → dispatch`、`memory → routes`、`model → routes`、`builtinTools → routes`、`harnessToolkit → routes` | 34 | 35 |
| 9 | `policy → tools` | 33 | 34 |
| 10 | `remoteDesktop → routes` | 32 | 33 |
| 11 | `model → memory` | 31 | 32 |

例如即使删掉前八条，仍有 `driver → approval → plugins → driver`。新模块若又引用上层对象，实测结果可能完全不同。

## 复核口径

1. 三个快照均用 `git ls-tree -r` 和对象库读取 `crates/codaRuntime/src` 的 Rust 文件。排除入口 `lib.rs`，按第一级目录或同名 .rs 文件归组。
2. 掩去注释、字符串及字符字面量，提取 `crate::name` 和 `crate::{name, ...}` 里各顶层名，排除自身与非模块名，按有序对去重。双向对只计一次。所有平台与 feature 合并，不展开宏、不解析别名及相对路径。词法扫描有漏计和误计可能。
3. 下列链接按 `219a9231` 标行，打开固定提交中的文件，每条边给出一个文件的首个命中。改版后以模块和符号定位。依次将每个相对 src 的路径、NUL、统一 LF 的 UTF-8 内容、NUL 按 Git 列表顺序送入 SHA-256。

`d7a9ad54a4a651d6afc364cf4cdaa6ef50e73cc05e572dcb7e44dbd3d382c63e`

## 模块总览

| 模块 | 文件 | 引用其他模块 | 被其他模块引用 | 其中双向 |
|---|---:|---:|---:|---:|
| [desktop](#desktop) | 24 | 32 | 17 | 11 |
| [routes](#routes) | 123 | 33 | 10 | 9 |
| [plugins](#plugins) | 27 | 15 | 13 | 8 |
| [builtinTools](#builtintools) | 27 | 18 | 8 | 7 |
| [registry](#registry) | 13 | 19 | 10 | 6 |
| [turn](#turn) | 9 | 7 | 14 | 5 |
| [memory](#memory) | 16 | 8 | 8 | 4 |
| [permissionConnector](#permissionconnector) | 1 | 7 | 5 | 3 |
| [qqChatMemory](#qqchatmemory) | 1 | 6 | 5 | 3 |
| [dispatch](#dispatch) | 1 | 4 | 11 | 3 |
| [media](#media) | 10 | 3 | 9 | 3 |
| [management](#management) | 4 | 14 | 2 | 2 |
| [driver](#driver) | 7 | 12 | 12 | 2 |
| [science](#science) | 3 | 10 | 3 | 2 |
| [harnessToolkit](#harnesstoolkit) | 3 | 9 | 2 | 2 |
| [approval](#approval) | 6 | 7 | 19 | 2 |
| [model](#model) | 3 | 2 | 14 | 2 |
| [groupRoom](#grouproom) | 7 | 19 | 2 | 1 |
| [workspaceToolkit](#workspacetoolkit) | 4 | 7 | 4 | 1 |
| [interactions](#interactions) | 2 | 4 | 7 | 1 |
| [goal](#goal) | 3 | 3 | 5 | 1 |
| [mcpServer](#mcpserver) | 8 | 3 | 5 | 1 |
| [steering](#steering) | 1 | 3 | 4 | 1 |
| [workspaceCollab](#workspacecollab) | 1 | 3 | 4 | 1 |
| [tools](#tools) | 3 | 2 | 11 | 1 |
| [policy](#policy) | 5 | 1 | 11 | 1 |
| [remoteDesktop](#remotedesktop) | 5 | 1 | 1 | 1 |
| [browserToolkit](#browsertoolkit) | 1 | 7 | 2 | 0 |
| [mobile](#mobile) | 5 | 6 | 0 | 0 |
| [mcpClient](#mcpclient) | 11 | 5 | 2 | 0 |
| [delegation](#delegation) | 6 | 3 | 8 | 0 |
| [context](#context) | 7 | 2 | 6 | 0 |
| [modelBridge](#modelbridge) | 9 | 2 | 1 | 0 |
| [profile](#profile) | 2 | 2 | 10 | 0 |
| [events](#events) | 6 | 1 | 7 | 0 |
| [history](#history) | 18 | 1 | 10 | 0 |
| [activity](#activity) | 1 | 0 | 2 | 0 |
| [docExtract](#docextract) | 1 | 0 | 1 | 0 |
| [executors](#executors) | 15 | 0 | 4 | 0 |
| [files](#files) | 6 | 0 | 6 | 0 |
| [loopback](#loopback) | 1 | 0 | 1 | 0 |
| [shell](#shell) | 7 | 0 | 5 | 0 |

## 各模块引用位置

### activity

未检出对其他顶层模块的显式引用。

### approval

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `interactions` | [双向](#interactions) | 1 | [`approval/mod.rs#L36`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/approval/mod.rs#L36) |
| `plugins` | [双向](#plugins) | 1 | [`approval/mod.rs#L928`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/approval/mod.rs#L928) |
| `context` | — | 2 | [`approval/media.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/approval/media.rs#L8) |
| `model` | — | 1 | [`approval/intent.rs#L2`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/approval/intent.rs#L2) |
| `policy` | — | 1 | [`approval/mod.rs#L31`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/approval/mod.rs#L31) |
| `profile` | — | 1 | [`approval/mod.rs#L37`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/approval/mod.rs#L37) |
| `tools` | — | 2 | [`approval/mod.rs#L38`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/approval/mod.rs#L38) |

### browserToolkit

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`browserToolkit/mod.rs#L378`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/browserToolkit/mod.rs#L378) |
| `builtinTools` | — | 1 | [`browserToolkit/mod.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/browserToolkit/mod.rs#L9) |
| `desktop` | — | 1 | [`browserToolkit/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/browserToolkit/mod.rs#L13) |
| `executors` | — | 1 | [`browserToolkit/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/browserToolkit/mod.rs#L14) |
| `mcpServer` | — | 1 | [`browserToolkit/mod.rs#L15`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/browserToolkit/mod.rs#L15) |
| `plugins` | — | 1 | [`browserToolkit/mod.rs#L19`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/browserToolkit/mod.rs#L19) |
| `registry` | — | 1 | [`browserToolkit/mod.rs#L380`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/browserToolkit/mod.rs#L380) |

### builtinTools

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 4 | [`builtinTools/harnessRemoteGate.rs#L6`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/harnessRemoteGate.rs#L6) |
| `driver` | [双向](#driver) | 13 | [`builtinTools/askUser.rs#L4`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| `harnessToolkit` | [双向](#harnesstoolkit) | 1 | [`builtinTools/harnessRemoteCaller.rs#L14`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/harnessRemoteCaller.rs#L14) |
| `permissionConnector` | [双向](#permissionconnector) | 1 | [`builtinTools/permissionConnector.rs#L12`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/permissionConnector.rs#L12) |
| `plugins` | [双向](#plugins) | 12 | [`builtinTools/askUser.rs#L4`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| `registry` | [双向](#registry) | 2 | [`builtinTools/canvas.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/canvas.rs#L8) |
| `routes` | [双向](#routes) | 1 | [`builtinTools/harnessRemoteCaller.rs#L69`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/harnessRemoteCaller.rs#L69) |
| `approval` | — | 9 | [`builtinTools/browser.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/browser.rs#L8) |
| `files` | — | 4 | [`builtinTools/biliEyes.rs#L13`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/biliEyes.rs#L13) |
| `interactions` | — | 2 | [`builtinTools/canvas.rs#L6`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/canvas.rs#L6) |
| `media` | — | 1 | [`builtinTools/mediaGeneration.rs#L202`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/mediaGeneration.rs#L202) |
| `model` | — | 2 | [`builtinTools/browserAgent.rs#L15`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/browserAgent.rs#L15) |
| `policy` | — | 1 | [`builtinTools/permissionConnector.rs#L13`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/permissionConnector.rs#L13) |
| `profile` | — | 1 | [`builtinTools/workspace.rs#L16`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/workspace.rs#L16) |
| `qqChatMemory` | — | 1 | [`builtinTools/qqOfficial.rs#L696`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/qqOfficial.rs#L696) |
| `tools` | — | 2 | [`builtinTools/askUser.rs#L4`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| `workspaceCollab` | — | 1 | [`builtinTools/workspace.rs#L18`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/workspace.rs#L18) |
| `workspaceToolkit` | — | 1 | [`builtinTools/workspace.rs#L19`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/workspace.rs#L19) |

### context

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `model` | — | 2 | [`context/compact.rs#L136`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/context/compact.rs#L136) |
| `turn` | — | 1 | [`context/request.rs#L498`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/context/request.rs#L498) |

### delegation

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`delegation/mod.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/delegation/mod.rs#L9) |
| `driver` | — | 1 | [`delegation/tools.rs#L2`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/delegation/tools.rs#L2) |
| `history` | — | 3 | [`delegation/background.rs#L92`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/delegation/background.rs#L92) |

### desktop

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `builtinTools` | [双向](#builtintools) | 5 | [`desktop/catalog.rs#L375`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L375) |
| `dispatch` | [双向](#dispatch) | 6 | [`desktop/catalog.rs#L89`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L89) |
| `groupRoom` | [双向](#grouproom) | 1 | [`desktop/mod.rs#L96`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/mod.rs#L96) |
| `management` | [双向](#management) | 2 | [`desktop/mod.rs#L22`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/mod.rs#L22) |
| `memory` | [双向](#memory) | 8 | [`desktop/catalog.rs#L17`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L17) |
| `permissionConnector` | [双向](#permissionconnector) | 1 | [`desktop/execution.rs#L580`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/execution.rs#L580) |
| `plugins` | [双向](#plugins) | 5 | [`desktop/catalog.rs#L6`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L6) |
| `qqChatMemory` | [双向](#qqchatmemory) | 1 | [`desktop/resources.rs#L493`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/resources.rs#L493) |
| `registry` | [双向](#registry) | 7 | [`desktop/catalog.rs#L21`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L21) |
| `routes` | [双向](#routes) | 6 | [`desktop/catalog/discovery.rs#L123`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog/discovery.rs#L123) |
| `science` | [双向](#science) | 2 | [`desktop/catalog.rs#L567`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L567) |
| `activity` | — | 2 | [`desktop/execution.rs#L1241`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/execution.rs#L1241) |
| `approval` | — | 9 | [`desktop/catalog.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L8) |
| `context` | — | 3 | [`desktop/execution.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/execution.rs#L9) |
| `delegation` | — | 6 | [`desktop/catalog.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L9) |
| `driver` | — | 6 | [`desktop/catalog.rs#L10`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L10) |
| `events` | — | 1 | [`desktop/execution.rs#L15`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/execution.rs#L15) |
| `executors` | — | 3 | [`desktop/execution.rs#L505`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/execution.rs#L505) |
| `files` | — | 3 | [`desktop/catalog.rs#L14`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L14) |
| `goal` | — | 7 | [`desktop/catalog.rs#L94`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L94) |
| `history` | — | 8 | [`desktop/children.rs#L4`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/children.rs#L4) |
| `interactions` | — | 5 | [`desktop/catalog.rs#L15`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L15) |
| `mcpClient` | — | 2 | [`desktop/catalog.rs#L16`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L16) |
| `media` | — | 2 | [`desktop/catalog.rs#L445`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L445) |
| `model` | — | 7 | [`desktop/catalog.rs#L18`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L18) |
| `policy` | — | 9 | [`desktop/catalog.rs#L19`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L19) |
| `profile` | — | 7 | [`desktop/catalog.rs#L20`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L20) |
| `shell` | — | 2 | [`desktop/catalog.rs#L30`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L30) |
| `steering` | — | 1 | [`desktop/execution.rs#L1190`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/execution.rs#L1190) |
| `tools` | — | 5 | [`desktop/catalog.rs#L31`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog.rs#L31) |
| `turn` | — | 8 | [`desktop/children.rs#L5`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/children.rs#L5) |
| `workspaceCollab` | — | 1 | [`desktop/mod.rs#L112`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/mod.rs#L112) |

### dispatch

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 1 | [`dispatch.rs#L3`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/dispatch.rs#L3) |
| `management` | [双向](#management) | 1 | [`dispatch.rs#L4`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/dispatch.rs#L4) |
| `turn` | [双向](#turn) | 1 | [`dispatch.rs#L5`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/dispatch.rs#L5) |
| `delegation` | — | 1 | [`dispatch.rs#L373`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/dispatch.rs#L373) |

### docExtract

未检出对其他顶层模块的显式引用。

### driver

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `builtinTools` | [双向](#builtintools) | 1 | [`driver/native.rs#L58`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/native.rs#L58) |
| `plugins` | [双向](#plugins) | 1 | [`driver/native.rs#L24`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/native.rs#L24) |
| `approval` | — | 4 | [`driver/history.rs#L3`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/history.rs#L3) |
| `context` | — | 3 | [`driver/mod.rs#L11`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/mod.rs#L11) |
| `events` | — | 2 | [`driver/mod.rs#L15`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/mod.rs#L15) |
| `files` | — | 2 | [`driver/native.rs#L4`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/native.rs#L4) |
| `history` | — | 2 | [`driver/history.rs#L4`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/history.rs#L4) |
| `memory` | — | 1 | [`driver/native.rs#L5`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/native.rs#L5) |
| `model` | — | 1 | [`driver/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/mod.rs#L17) |
| `shell` | — | 1 | [`driver/native.rs#L6`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/native.rs#L6) |
| `steering` | — | 2 | [`driver/history.rs#L5`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/history.rs#L5) |
| `turn` | — | 1 | [`driver/operation.rs#L7`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/operation.rs#L7) |

### events

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `goal` | — | 1 | [`events/result.rs#L113`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/events/result.rs#L113) |

### executors

未检出对其他顶层模块的显式引用。

### files

未检出对其他顶层模块的显式引用。

### goal

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `turn` | [双向](#turn) | 1 | [`goal/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/goal/mod.rs#L13) |
| `approval` | — | 2 | [`goal/mod.rs#L11`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/goal/mod.rs#L11) |
| `driver` | — | 1 | [`goal/mod.rs#L12`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/goal/mod.rs#L12) |

### groupRoom

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 2 | [`groupRoom/mod.rs#L18`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/mod.rs#L18) |
| `activity` | — | 1 | [`groupRoom/worker.rs#L23`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/worker.rs#L23) |
| `approval` | — | 3 | [`groupRoom/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/mod.rs#L17) |
| `context` | — | 1 | [`groupRoom/worker.rs#L25`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/worker.rs#L25) |
| `dispatch` | — | 3 | [`groupRoom/mod.rs#L19`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/mod.rs#L19) |
| `driver` | — | 2 | [`groupRoom/tools.rs#L12`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/tools.rs#L12) |
| `events` | — | 2 | [`groupRoom/mod.rs#L20`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/mod.rs#L20) |
| `executors` | — | 1 | [`groupRoom/worker.rs#L295`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/worker.rs#L295) |
| `files` | — | 1 | [`groupRoom/worker.rs#L30`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/worker.rs#L30) |
| `history` | — | 5 | [`groupRoom/mod.rs#L21`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/mod.rs#L21) |
| `interactions` | — | 1 | [`groupRoom/worker.rs#L35`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/worker.rs#L35) |
| `memory` | — | 1 | [`groupRoom/worker.rs#L36`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/worker.rs#L36) |
| `model` | — | 1 | [`groupRoom/worker.rs#L37`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/worker.rs#L37) |
| `plugins` | — | 1 | [`groupRoom/worker.rs#L1617`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/worker.rs#L1617) |
| `policy` | — | 2 | [`groupRoom/mention.rs#L4`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/mention.rs#L4) |
| `profile` | — | 1 | [`groupRoom/worker.rs#L39`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/worker.rs#L39) |
| `steering` | — | 1 | [`groupRoom/worker.rs#L40`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/worker.rs#L40) |
| `tools` | — | 1 | [`groupRoom/worker.rs#L41`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/worker.rs#L41) |
| `turn` | — | 2 | [`groupRoom/mod.rs#L25`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/mod.rs#L25) |

### harnessToolkit

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `builtinTools` | [双向](#builtintools) | 1 | [`harnessToolkit/mod.rs#L15`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/harnessToolkit/mod.rs#L15) |
| `routes` | [双向](#routes) | 1 | [`harnessToolkit/mod.rs#L64`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/harnessToolkit/mod.rs#L64) |
| `approval` | — | 1 | [`harnessToolkit/mod.rs#L260`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/harnessToolkit/mod.rs#L260) |
| `browserToolkit` | — | 1 | [`harnessToolkit/mod.rs#L291`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/harnessToolkit/mod.rs#L291) |
| `desktop` | — | 1 | [`harnessToolkit/mod.rs#L16`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/harnessToolkit/mod.rs#L16) |
| `mcpServer` | — | 1 | [`harnessToolkit/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/harnessToolkit/mod.rs#L17) |
| `plugins` | — | 2 | [`harnessToolkit/grants.rs#L258`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/harnessToolkit/grants.rs#L258) |
| `registry` | — | 1 | [`harnessToolkit/mod.rs#L262`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/harnessToolkit/mod.rs#L262) |
| `workspaceToolkit` | — | 1 | [`harnessToolkit/mod.rs#L289`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/harnessToolkit/mod.rs#L289) |

### history

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `goal` | — | 2 | [`history/work/messages.rs#L106`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/history/work/messages.rs#L106) |

### interactions

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | [双向](#approval) | 1 | [`interactions.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/interactions.rs#L9) |
| `dispatch` | — | 1 | [`interactions.rs#L41`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/interactions.rs#L41) |
| `tools` | — | 1 | [`interactions.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/interactions.rs#L9) |
| `turn` | — | 1 | [`interactions.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/interactions.rs#L9) |

### loopback

未检出对其他顶层模块的显式引用。

### management

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 1 | [`management/single.rs#L85`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/single.rs#L85) |
| `dispatch` | [双向](#dispatch) | 3 | [`management/callbacks.rs#L3`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/callbacks.rs#L3) |
| `approval` | — | 1 | [`management/single.rs#L4`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/single.rs#L4) |
| `context` | — | 2 | [`management/mod.rs#L656`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/mod.rs#L656) |
| `driver` | — | 2 | [`management/mod.rs#L656`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/mod.rs#L656) |
| `events` | — | 1 | [`management/single.rs#L7`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/single.rs#L7) |
| `goal` | — | 1 | [`management/mod.rs#L299`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/mod.rs#L299) |
| `history` | — | 3 | [`management/input.rs#L5`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/input.rs#L5) |
| `interactions` | — | 3 | [`management/callbacks.rs#L4`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/callbacks.rs#L4) |
| `model` | — | 1 | [`management/single.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/single.rs#L9) |
| `profile` | — | 1 | [`management/single.rs#L10`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/single.rs#L10) |
| `shell` | — | 1 | [`management/mod.rs#L219`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/mod.rs#L219) |
| `tools` | — | 1 | [`management/single.rs#L11`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/single.rs#L11) |
| `turn` | — | 2 | [`management/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/management/mod.rs#L14) |

### mcpClient

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | — | 1 | [`mcpClient/tools.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mcpClient/tools.rs#L9) |
| `context` | — | 1 | [`mcpClient/tools.rs#L10`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mcpClient/tools.rs#L10) |
| `driver` | — | 1 | [`mcpClient/tools.rs#L11`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mcpClient/tools.rs#L11) |
| `shell` | — | 1 | [`mcpClient/stdio.rs#L207`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mcpClient/stdio.rs#L207) |
| `tools` | — | 2 | [`mcpClient/config.rs#L3`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mcpClient/config.rs#L3) |

### mcpServer

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `registry` | [双向](#registry) | 2 | [`mcpServer/access.rs#L5`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mcpServer/access.rs#L5) |
| `desktop` | — | 3 | [`mcpServer/access.rs#L85`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mcpServer/access.rs#L85) |
| `dispatch` | — | 2 | [`mcpServer/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mcpServer/mod.rs#L17) |

### media

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `plugins` | [双向](#plugins) | 1 | [`media/service.rs#L10`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/media/service.rs#L10) |
| `routes` | [双向](#routes) | 1 | [`media/service.rs#L11`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/media/service.rs#L11) |
| `turn` | [双向](#turn) | 1 | [`media/tasks.rs#L61`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/media/tasks.rs#L61) |

### memory

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 2 | [`memory/archive.rs#L106`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/memory/archive.rs#L106) |
| `model` | [双向](#model) | 2 | [`memory/consolidate.rs#L11`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/memory/consolidate.rs#L11) |
| `qqChatMemory` | [双向](#qqchatmemory) | 1 | [`memory/consolidate.rs#L972`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/memory/consolidate.rs#L972) |
| `routes` | [双向](#routes) | 1 | [`memory/archive.rs#L1539`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/memory/archive.rs#L1539) |
| `approval` | — | 2 | [`memory/consolidate.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/memory/consolidate.rs#L8) |
| `history` | — | 2 | [`memory/sidecar/batch.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/memory/sidecar/batch.rs#L8) |
| `media` | — | 1 | [`memory/consolidate.rs#L10`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/memory/consolidate.rs#L10) |
| `policy` | — | 3 | [`memory/consolidate.rs#L12`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/memory/consolidate.rs#L12) |

### mobile

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | — | 5 | [`mobile/exports.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mobile/exports.rs#L9) |
| `dispatch` | — | 5 | [`mobile/exports.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mobile/exports.rs#L9) |
| `media` | — | 1 | [`mobile/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mobile/mod.rs#L14) |
| `model` | — | 1 | [`mobile/mod.rs#L15`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mobile/mod.rs#L15) |
| `routes` | — | 2 | [`mobile/gateway.rs#L17`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mobile/gateway.rs#L17) |
| `turn` | — | 2 | [`mobile/mod.rs#L20`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mobile/mod.rs#L20) |

### model

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `memory` | [双向](#memory) | 1 | [`model/embedding.rs#L2`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/model/embedding.rs#L2) |
| `routes` | [双向](#routes) | 2 | [`model/mod.rs#L202`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/model/mod.rs#L202) |

### modelBridge

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | — | 1 | [`modelBridge/inputs.rs#L5`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/modelBridge/inputs.rs#L5) |
| `model` | — | 5 | [`modelBridge/catalog.rs#L5`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/modelBridge/catalog.rs#L5) |

### permissionConnector

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `builtinTools` | [双向](#builtintools) | 1 | [`permissionConnector.rs#L65`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/permissionConnector.rs#L65) |
| `desktop` | [双向](#desktop) | 1 | [`permissionConnector.rs#L12`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/permissionConnector.rs#L12) |
| `plugins` | [双向](#plugins) | 1 | [`permissionConnector.rs#L322`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/permissionConnector.rs#L322) |
| `approval` | — | 1 | [`permissionConnector.rs#L11`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/permissionConnector.rs#L11) |
| `history` | — | 1 | [`permissionConnector.rs#L13`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/permissionConnector.rs#L13) |
| `memory` | — | 1 | [`permissionConnector.rs#L1088`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/permissionConnector.rs#L1088) |
| `policy` | — | 1 | [`permissionConnector.rs#L14`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/permissionConnector.rs#L14) |

### plugins

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `approval` | [双向](#approval) | 3 | [`plugins/executor.rs#L7`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/executor.rs#L7) |
| `builtinTools` | [双向](#builtintools) | 5 | [`plugins/background/qqOfficial.rs#L2618`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L2618) |
| `desktop` | [双向](#desktop) | 7 | [`plugins/background/mailbox.rs#L6`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/background/mailbox.rs#L6) |
| `driver` | [双向](#driver) | 2 | [`plugins/executor.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/executor.rs#L8) |
| `media` | [双向](#media) | 1 | [`plugins/services/media.rs#L12`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/services/media.rs#L12) |
| `permissionConnector` | [双向](#permissionconnector) | 2 | [`plugins/background/mod.rs#L340`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/background/mod.rs#L340) |
| `qqChatMemory` | [双向](#qqchatmemory) | 1 | [`plugins/background/qqOfficial.rs#L2486`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L2486) |
| `routes` | [双向](#routes) | 3 | [`plugins/background/mod.rs#L16`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/background/mod.rs#L16) |
| `delegation` | — | 1 | [`plugins/background/qqOfficial.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L8) |
| `dispatch` | — | 2 | [`plugins/background/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/background/mod.rs#L14) |
| `files` | — | 4 | [`plugins/executor.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/executor.rs#L9) |
| `history` | — | 2 | [`plugins/background/qqOfficial.rs#L13`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L13) |
| `interactions` | — | 3 | [`plugins/executor.rs#L10`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/executor.rs#L10) |
| `model` | — | 2 | [`plugins/services/catalog.rs#L6`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/services/catalog.rs#L6) |
| `tools` | — | 2 | [`plugins/services/schema.rs#L3`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/services/schema.rs#L3) |

### policy

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `tools` | [双向](#tools) | 2 | [`policy/dto.rs#L3`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/policy/dto.rs#L3) |

### profile

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `delegation` | — | 1 | [`profile.rs#L69`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/profile.rs#L69) |
| `policy` | — | 2 | [`profile.rs#L5`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/profile.rs#L5) |

### qqChatMemory

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 1 | [`qqChatMemory.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/qqChatMemory.rs#L8) |
| `memory` | [双向](#memory) | 1 | [`qqChatMemory.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/qqChatMemory.rs#L9) |
| `plugins` | [双向](#plugins) | 1 | [`qqChatMemory.rs#L285`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/qqChatMemory.rs#L285) |
| `delegation` | — | 1 | [`qqChatMemory.rs#L7`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/qqChatMemory.rs#L7) |
| `model` | — | 1 | [`qqChatMemory.rs#L809`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/qqChatMemory.rs#L809) |
| `policy` | — | 1 | [`qqChatMemory.rs#L10`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/qqChatMemory.rs#L10) |

### registry

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `builtinTools` | [双向](#builtintools) | 2 | [`registry/collab/manage.rs#L600`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/manage.rs#L600) |
| `desktop` | [双向](#desktop) | 8 | [`registry/collab/manage.rs#L339`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/manage.rs#L339) |
| `mcpServer` | [双向](#mcpserver) | 2 | [`registry/control.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/control.rs#L8) |
| `routes` | [双向](#routes) | 3 | [`registry/collab/descriptors.rs#L2`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/descriptors.rs#L2) |
| `science` | [双向](#science) | 1 | [`registry/mcpSource.rs#L30`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/mcpSource.rs#L30) |
| `turn` | [双向](#turn) | 1 | [`registry/collab/manage.rs#L344`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/manage.rs#L344) |
| `approval` | — | 7 | [`registry/collab/messaging.rs#L11`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/messaging.rs#L11) |
| `delegation` | — | 2 | [`registry/collab/messaging.rs#L12`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/messaging.rs#L12) |
| `dispatch` | — | 5 | [`registry/collab/messaging.rs#L13`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/messaging.rs#L13) |
| `driver` | — | 7 | [`registry/collab/messaging.rs#L14`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/messaging.rs#L14) |
| `files` | — | 2 | [`registry/mcpSource.rs#L21`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/mcpSource.rs#L21) |
| `history` | — | 1 | [`registry/collab/messaging.rs#L15`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/messaging.rs#L15) |
| `interactions` | — | 4 | [`registry/collab/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/mod.rs#L17) |
| `media` | — | 2 | [`registry/mcpSource.rs#L328`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/mcpSource.rs#L328) |
| `permissionConnector` | — | 1 | [`registry/collab/manage.rs#L337`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/manage.rs#L337) |
| `plugins` | — | 5 | [`registry/collab/manage.rs#L647`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/manage.rs#L647) |
| `policy` | — | 2 | [`registry/collab/messaging.rs#L16`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/messaging.rs#L16) |
| `profile` | — | 3 | [`registry/collab/manage.rs#L609`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/collab/manage.rs#L609) |
| `tools` | — | 2 | [`registry/mcpSource.rs#L27`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/mcpSource.rs#L27) |

### remoteDesktop

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `routes` | [双向](#routes) | 1 | [`remoteDesktop/manager.rs#L28`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/remoteDesktop/manager.rs#L28) |

### routes

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `builtinTools` | [双向](#builtintools) | 4 | [`routes/bot/crud.rs#L549`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/bot/crud.rs#L549) |
| `desktop` | [双向](#desktop) | 19 | [`routes/ai/generate.rs#L20`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/ai/generate.rs#L20) |
| `harnessToolkit` | [双向](#harnesstoolkit) | 3 | [`routes/harnessRemote/link.rs#L246`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/harnessRemote/link.rs#L246) |
| `media` | [双向](#media) | 5 | [`routes/ai/generate.rs#L23`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/ai/generate.rs#L23) |
| `memory` | [双向](#memory) | 9 | [`routes/bot/crud.rs#L640`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/bot/crud.rs#L640) |
| `model` | [双向](#model) | 10 | [`routes/ai/generate.rs#L28`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/ai/generate.rs#L28) |
| `plugins` | [双向](#plugins) | 10 | [`routes/agent/skills.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/agent/skills.rs#L8) |
| `registry` | [双向](#registry) | 8 | [`routes/browser.rs#L19`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/browser.rs#L19) |
| `remoteDesktop` | [双向](#remotedesktop) | 1 | [`routes/remoteDesktop.rs#L12`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/remoteDesktop.rs#L12) |
| `approval` | — | 4 | [`routes/science/chat.rs#L18`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/science/chat.rs#L18) |
| `browserToolkit` | — | 1 | [`routes/mod.rs#L256`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/mod.rs#L256) |
| `delegation` | — | 3 | [`routes/bot/scheduler.rs#L16`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/bot/scheduler.rs#L16) |
| `dispatch` | — | 43 | [`routes/account.rs#L3`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/account.rs#L3) |
| `docExtract` | — | 2 | [`routes/ai/generate.rs#L22`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/ai/generate.rs#L22) |
| `driver` | — | 1 | [`routes/science/chat.rs#L23`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/science/chat.rs#L23) |
| `events` | — | 3 | [`routes/harnessAcp/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/harnessAcp/mod.rs#L10) |
| `executors` | — | 7 | [`routes/audio.rs#L14`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/audio.rs#L14) |
| `groupRoom` | — | 2 | [`routes/bot/group.rs#L11`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/bot/group.rs#L11) |
| `history` | — | 2 | [`routes/agent/convertHistories.rs#L12`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/agent/convertHistories.rs#L12) |
| `loopback` | — | 1 | [`routes/music/netease.rs#L163`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/music/netease.rs#L163) |
| `mcpClient` | — | 3 | [`routes/files/clone.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/files/clone.rs#L8) |
| `mcpServer` | — | 2 | [`routes/connection/runtime.rs#L13`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/connection/runtime.rs#L13) |
| `modelBridge` | — | 1 | [`routes/mod.rs#L250`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/mod.rs#L250) |
| `permissionConnector` | — | 1 | [`routes/bot/crud.rs#L1540`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/bot/crud.rs#L1540) |
| `policy` | — | 8 | [`routes/bot/crud.rs#L19`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/bot/crud.rs#L19) |
| `profile` | — | 8 | [`routes/bot/crud.rs#L205`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/bot/crud.rs#L205) |
| `qqChatMemory` | — | 2 | [`routes/plugins/tools.rs#L1090`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/plugins/tools.rs#L1090) |
| `science` | — | 8 | [`routes/mod.rs#L263`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/mod.rs#L263) |
| `shell` | — | 1 | [`routes/harnessRemote/link.rs#L252`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/harnessRemote/link.rs#L252) |
| `tools` | — | 8 | [`routes/bot/memory.rs#L6`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/bot/memory.rs#L6) |
| `turn` | — | 73 | [`routes/account.rs#L3`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/account.rs#L3) |
| `workspaceCollab` | — | 7 | [`routes/workspaceCollab/docs.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/workspaceCollab/docs.rs#L8) |
| `workspaceToolkit` | — | 2 | [`routes/mod.rs#L259`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/mod.rs#L259) |

### science

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `desktop` | [双向](#desktop) | 1 | [`science/modelBridge.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/science/modelBridge.rs#L8) |
| `registry` | [双向](#registry) | 1 | [`science/toolBridge.rs#L13`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/science/toolBridge.rs#L13) |
| `approval` | — | 1 | [`science/toolBridge.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/science/toolBridge.rs#L8) |
| `dispatch` | — | 1 | [`science/modelBridge.rs#L489`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/science/modelBridge.rs#L489) |
| `driver` | — | 1 | [`science/toolBridge.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/science/toolBridge.rs#L9) |
| `media` | — | 1 | [`science/modelBridge.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/science/modelBridge.rs#L9) |
| `memory` | — | 2 | [`science/modelBridge.rs#L10`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/science/modelBridge.rs#L10) |
| `model` | — | 2 | [`science/modelBridge.rs#L11`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/science/modelBridge.rs#L11) |
| `profile` | — | 1 | [`science/toolBridge.rs#L12`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/science/toolBridge.rs#L12) |
| `turn` | — | 1 | [`science/modelBridge.rs#L15`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/science/modelBridge.rs#L15) |

### shell

未检出对其他顶层模块的显式引用。

### steering

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `turn` | [双向](#turn) | 1 | [`steering.rs#L3`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/steering.rs#L3) |
| `approval` | — | 1 | [`steering.rs#L3`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/steering.rs#L3) |
| `events` | — | 1 | [`steering.rs#L3`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/steering.rs#L3) |

### tools

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `policy` | [双向](#policy) | 1 | [`tools.rs#L6`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/tools.rs#L6) |
| `profile` | — | 1 | [`tools.rs#L7`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/tools.rs#L7) |

### turn

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `dispatch` | [双向](#dispatch) | 2 | [`turn/mod.rs#L12`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/turn/mod.rs#L12) |
| `goal` | [双向](#goal) | 2 | [`turn/input.rs#L26`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/turn/input.rs#L26) |
| `media` | [双向](#media) | 1 | [`turn/mod.rs#L378`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/turn/mod.rs#L378) |
| `registry` | [双向](#registry) | 1 | [`turn/single.rs#L199`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/turn/single.rs#L199) |
| `steering` | [双向](#steering) | 2 | [`turn/background.rs#L72`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/turn/background.rs#L72) |
| `delegation` | — | 2 | [`turn/background.rs#L2`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/turn/background.rs#L2) |
| `events` | — | 3 | [`turn/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/turn/mod.rs#L13) |

### workspaceCollab

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `workspaceToolkit` | [双向](#workspacetoolkit) | 1 | [`workspaceCollab/mod.rs#L79`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/workspaceCollab/mod.rs#L79) |
| `driver` | — | 1 | [`workspaceCollab/mod.rs#L8`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/workspaceCollab/mod.rs#L8) |
| `registry` | — | 1 | [`workspaceCollab/mod.rs#L9`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/workspaceCollab/mod.rs#L9) |

### workspaceToolkit

| 引用目标 | 反向引用 | 涉及文件数 | 首个位置 |
|---|---|---:|---|
| `workspaceCollab` | [双向](#workspacecollab) | 1 | [`workspaceToolkit/mod.rs#L24`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/workspaceToolkit/mod.rs#L24) |
| `approval` | — | 1 | [`workspaceToolkit/caller.rs#L7`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/workspaceToolkit/caller.rs#L7) |
| `desktop` | — | 1 | [`workspaceToolkit/mod.rs#L18`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/workspaceToolkit/mod.rs#L18) |
| `mcpServer` | — | 1 | [`workspaceToolkit/mod.rs#L19`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/workspaceToolkit/mod.rs#L19) |
| `plugins` | — | 2 | [`workspaceToolkit/grants.rs#L222`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/workspaceToolkit/grants.rs#L222) |
| `profile` | — | 1 | [`workspaceToolkit/mod.rs#L23`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/workspaceToolkit/mod.rs#L23) |
| `registry` | — | 1 | [`workspaceToolkit/mod.rs#L274`](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/workspaceToolkit/mod.rs#L274) |
