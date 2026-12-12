# codaRuntime 依赖索引

[返回解耦方案](./codaDecouplingPlan.md) · 2026-12-12 · 路径相对 `crates/codaRuntime/src/`

每行表示一个模块显式引用另一个模块。可以按下方的拓扑顺序或模块名查阅，再点击首处引用核查。类型引用、重导出、具体调用都计入，所有权环须另外检查字段、闭包和构造路径。

## 立项分支复扫

立项基线为 dev 的 `d595fcc8`。第五批以同步 dev 后的 `4bddaa35` 为起点。独立双读分支未合并。以下快照在相同扫描口径下比较。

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
| 当前对照 dev · e2fa8ad4 | 42 | 413 | 278 | 40 | 35 |
| 第八批同步 dev · e819ec24 | 56 | 500 | 285 | 0 | 1 |

### 同步 dev 的增量

本次合并以 `bda2cbfd` 为第一父提交，开发分支为 `e2fa8ad4`。新增的唯一顶层引用是 `history → events`。[历史消息](../crates/codaRuntime/src/history/work/messages.rs) 与实时更新共用[工具轨迹分类](../crates/codaRuntime/src/events/lane.rs)。事件模块仅显式依赖 `goalState`，未形成回路。

[科研轨迹](../crates/codaRuntime/src/routes/science/chat/trajectory.rs) 维护同一次请求的文本与思考块，[会话存储](../crates/codaRuntime/src/routes/science/sessions.rs) 按版本和容量限制提交。新增两个文件，文件与目标模块组合由 899 个增至 902 个。

### 第八批实际变化

与 `cee913f7` 相比，Runtime 增加 21 个 Rust 文件。原有 284 条顶层引用逐条保持不变。文件与目标模块的组合从 894 个增至 899 个。普通回合的父执行改为弱引用，这项生命周期变化不会改变静态依赖图。

| 改动类型 | 从这里开始 |
|---|---|
| 父执行与工具目录 | [委派上下文](../crates/codaRuntime/src/desktop/children.rs) 区分普通回合和独立团队。[目录装配](../crates/codaRuntime/src/desktop/catalog.rs) 共用宿主信息，实际运行目标由 [Live](../crates/codaRuntime/src/desktop/catalog/active.rs) 持有。 |
| 异步保存和任务 | [研讨历史](../crates/codaRuntime/src/routes/science/sessions.rs) 负责接续与保存。[圆桌事件](../crates/codaRuntime/src/routes/science/roundtable/events.rs) 负责流式投影。[媒体任务](../crates/codaRuntime/src/media/tasks/execution.rs) 负责生成、恢复与交付。 |
| 操作入口 | [远控会话](../crates/codaRuntime/src/remoteDesktop/manager.rs) 按申请、确认和事件分开。[QQ 工具](../crates/codaRuntime/src/builtinTools/qqOfficial.rs) 和 [B 站工具](../crates/codaRuntime/src/builtinTools/biliEyes.rs) 按动作分派。[构建器](../crates/codaRuntime/src/plugins/services/builder.rs) 统一准备包元数据。 |

### 第七批实际变化

与 `0ccacf13` 相比，增加 5 个 Rust 文件。原有 284 条顶层引用逐条保持不变，文件与目标模块的组合从 885 个增至 894 个。新增文件承接活动执行、产品状态、回合准备、外部内核和工具包生命周期。

| 改动类型 | 从这里开始 |
|---|---|
| 取消、同线程替换和历史交接 | [登记表](../crates/codaRuntime/src/desktop/runs.rs) 按登记身份回收。[回合准备](../crates/codaRuntime/src/desktop/execution/preparation.rs) 选择历史和装配工具。[执行循环](../crates/codaRuntime/src/desktop/execution.rs) 管理启动、收尾与交接。 |
| 模块开关和文件策略 | [产品状态](../crates/codaRuntime/src/desktop/modules.rs) 和[目录检查](../crates/codaRuntime/src/desktop/catalog/state.rs) 各自在一次操作内复用设置，新的执行与授权仍需复核。 |
| 控制面资源 | [外部内核](../crates/codaRuntime/src/routes/harnessAcp/kernels.rs) 与[工具包](../crates/codaRuntime/src/routes/toolkits.rs) 管理实例。[路由](../crates/codaRuntime/src/routes/mod.rs) 负责准入与分派。 |

### 第六批实际变化

相对 `493a1de2`，本批将工作区目标解析、桌面 MCP 执行和回合目录装配分开，增加 7 个 Rust 文件。逐条比较后，284 条顶层引用的起点、终点均未改变。文件与引用目标组合从 866 个增至 885 个，反映了职责分散到更多文件。

| 改动类型 | 从这里开始 |
|---|---|
| 工作区与文件策略 | [MCP 目标](../crates/codaRuntime/src/registry/mcpTarget.rs) 负责目录、连接和租约。[文件模块](../crates/codaRuntime/src/files/mod.rs) 负责快照及借用。 |
| 对外工具执行 | [协议入口](../crates/codaRuntime/src/desktop/mcpSource.rs) 分派到 [页面](../crates/codaRuntime/src/desktop/mcpSource/control.rs)、[插件和文件](../crates/codaRuntime/src/desktop/mcpSource/workspace.rs)、[科研](../crates/codaRuntime/src/desktop/mcpSource/science.rs)。 |
| 回合工具与展示 | [登记](../crates/codaRuntime/src/desktop/catalog/register.rs) 按名称绑定执行器和展示信息。[筛选](../crates/codaRuntime/src/desktop/catalog/selection.rs) 决定本轮可见集合。[激活](../crates/codaRuntime/src/desktop/catalog/active.rs) 在展开和授权时复核。 |

### 第五批实际变化

相对 `4bddaa35`，移除 17 条直接引用，新增 14 条。原有的五对双向关系全部转为单向。每个强连通分量都只含一个模块，没有跨模块的有向环。补充分离插件安装和 QQ 消息处理后，顶层有向边集合与 `15323060` 一致。

| 原关系 | 当前方向 | 边界 |
|---|---|---|
| `builtinTools ↔ desktop` | `desktop → builtinTools` | 桌面注入回合权限、远程中枢和工作区能力，同步审批适配留在桌面。 |
| `builtinTools ↔ plugins` | `builtinTools → plugins` | 宿主定义原生工具契约，具体实现在编译期注册。运行时、安装器和后台读取同一份目录。 |
| `desktop ↔ groupRoom` | `desktop → groupRoom` | 房间决定排队和终态。成员出队后由桌面按身份装配模型、记忆与驱动。 |
| `desktop ↔ plugins` | `desktop → plugins` | 邮箱服务只借用主会话投递能力。QQ 后台使用本次入站的会话和模型来源。 |
| `desktop ↔ registry` | `desktop → registry` | 注册层提供插件快照与 MCP 清单。桌面负责页面、会话、执行和结果投递。 |

### 拓扑顺序

第 0 层不显式引用其他顶层模块。之后每一层只引用更低层，层号按最长依赖链计算。它描述当前源码的依赖顺序，不规定进程启动顺序或 crate 划分。

| 层 | 模块 |
|---:|---|
| 0 | [activity](#activity)、[botIdentity](#botidentity)、[docExtract](#docextract)、[executors](#executors)、[files](#files)、[goalState](#goalstate)、[loopback](#loopback)、[pricing](#pricing)、[privateFile](#privatefile)、[productState](#productstate)、[remoteDesktop](#remotedesktop)、[request](#request)、[settings](#settings)、[shell](#shell) |
| 1 | [events](#events)、[harnessAccess](#harnessaccess)、[pageControl](#pagecontrol)、[policy](#policy)、[turnError](#turnerror)、[usage](#usage) |
| 2 | [bot](#bot)、[history](#history)、[mcpServer](#mcpserver)、[media](#media)、[model](#model)、[profile](#profile)、[workspaceCollab](#workspacecollab) |
| 3 | [context](#context)、[modelBridge](#modelbridge)、[tools](#tools) |
| 4 | [interactions](#interactions) |
| 5 | [approval](#approval) |
| 6 | [memory](#memory)、[steering](#steering)、[workspaceToolkit](#workspacetoolkit) |
| 7 | [driver](#driver)、[permissionConnector](#permissionconnector)、[qqChatMemory](#qqchatmemory) |
| 8 | [browserProtocol](#browserprotocol)、[delegation](#delegation)、[goal](#goal)、[mcpClient](#mcpclient)、[science](#science) |
| 9 | [browserToolkit](#browsertoolkit)、[plugins](#plugins)、[turn](#turn) |
| 10 | [builtinTools](#builtintools)、[groupRoom](#grouproom)、[management](#management)、[operationBinding](#operationbinding) |
| 11 | [dispatch](#dispatch)、[harnessToolkit](#harnesstoolkit) |
| 12 | [registry](#registry) |
| 13 | [desktop](#desktop) |
| 14 | [routes](#routes) |
| 15 | [mobile](#mobile) |

### 后续改动如何复核

1. 先查本表的实际方向。若拟新增的引用会回到上游，检查能否把业务规则留在原模块，改由装配方传入本次调用所需的值或接口。
2. 分开验证静态依赖和运行时所有权。例如房间注册表、审批回指和邮箱投递都要核查实际持有者、取消及释放顺序。
3. 对照对话和对外 MCP 的清单顺序、启停、故障回退和调用时复核。工具名相同不代表两个入口具有相同权限。

## 双读分支参考值

`plan/kernelReadPairs` 的 `219a9231` 共有 281 条显式引用、42 对双向引用。其 `driver → plugins` 和 `driver → builtinTools` 来自双读接入。合流前不要把这些差异归入本分支的计数。

## 复核口径

1. 各个快照均用 `git ls-tree -r` 和对象库读取 `crates/codaRuntime/src` 的 Rust 文件。排除入口 `lib.rs`，按第一级目录或同名 .rs 文件归组。
2. 掩去注释、字符串及字符字面量，提取 `crate::name` 和 `crate::{name, ...}` 里各顶层名，排除自身与非模块名，按有序对去重。双向对只计一次。所有平台与 feature 合并，不展开宏、不解析别名及相对路径。词法扫描有漏计和误计可能。
3. 下列链接按 `e819ec24` 标行，打开固定提交中的文件，每条边给出一个文件的首个命中。改版后以模块和符号定位。依次将每个相对 src 的路径、NUL、统一 LF 的 UTF-8 内容、NUL 按 Git 列表顺序送入 SHA-256。

`c29692412372266923a8af2952cacac7bf8cfde09f0e4e4a889637960433e1c6`

同步开发分支后另用 Rust 语法树核查路径、分组导入、指向根模块的相对路径和宏参数中的显式路径。按文件和目标模块去重后，两种方法都得到 902 个命中，归并为 285 条有向边。两者都未展开宏或追踪运行时的动态调用。

## 模块总览

| 模块 | 文件 | 引用其他模块 | 被其他模块引用 | 层 |
|---|---:|---:|---:|---:|
| [routes](#routes) | 130 | 41 | 1 | 14 |
| [desktop](#desktop) | 44 | 40 | 2 | 13 |
| [registry](#registry) | 15 | 21 | 2 | 12 |
| [builtinTools](#builtintools) | 37 | 19 | 4 | 10 |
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
| [workspaceToolkit](#workspacetoolkit) | 3 | 4 | 4 | 6 |
| [goal](#goal) | 2 | 4 | 3 | 8 |
| [interactions](#interactions) | 2 | 3 | 7 | 4 |
| [bot](#bot) | 6 | 3 | 5 | 2 |
| [mcpServer](#mcpserver) | 9 | 3 | 5 | 2 |
| [qqChatMemory](#qqchatmemory) | 1 | 3 | 4 | 7 |
| [steering](#steering) | 1 | 3 | 4 | 6 |
| [operationBinding](#operationbinding) | 1 | 3 | 3 | 10 |
| [model](#model) | 5 | 2 | 12 | 2 |
| [profile](#profile) | 2 | 2 | 9 | 2 |
| [tools](#tools) | 3 | 2 | 9 | 3 |
| [history](#history) | 17 | 2 | 8 | 2 |
| [media](#media) | 11 | 2 | 8 | 2 |
| [turnError](#turnerror) | 1 | 1 | 15 | 1 |
| [policy](#policy) | 6 | 1 | 12 | 1 |
| [events](#events) | 7 | 1 | 8 | 1 |
| [context](#context) | 7 | 1 | 6 | 3 |
| [harnessAccess](#harnessaccess) | 2 | 1 | 4 | 1 |
| [pageControl](#pagecontrol) | 1 | 1 | 4 | 1 |
| [workspaceCollab](#workspacecollab) | 2 | 1 | 3 | 2 |
| [browserProtocol](#browserprotocol) | 1 | 1 | 2 | 8 |
| [usage](#usage) | 1 | 1 | 2 | 1 |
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
| [pricing](#pricing) | 1 | 0 | 2 | 0 |
| [docExtract](#docextract) | 1 | 0 | 1 | 0 |
| [loopback](#loopback) | 1 | 0 | 1 | 0 |
| [remoteDesktop](#remotedesktop) | 8 | 0 | 1 | 0 |

## 各模块引用位置

### activity

未检出对其他顶层模块的显式引用。

### approval

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`context`](#context) | 2 | [`approval/media.rs#L8`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/approval/media.rs#L8) |
| [`interactions`](#interactions) | 1 | [`approval/mod.rs#L38`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/approval/mod.rs#L38) |
| [`model`](#model) | 1 | [`approval/intent.rs#L2`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/approval/intent.rs#L2) |
| [`policy`](#policy) | 1 | [`approval/mod.rs#L33`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/approval/mod.rs#L33) |
| [`profile`](#profile) | 1 | [`approval/mod.rs#L39`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/approval/mod.rs#L39) |
| [`tools`](#tools) | 2 | [`approval/mod.rs#L40`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/approval/mod.rs#L40) |

### bot

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`botIdentity`](#botidentity) | 3 | [`bot/files.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/bot/files.rs#L3) |
| [`policy`](#policy) | 2 | [`bot/characterCard.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/bot/characterCard.rs#L3) |
| [`turnError`](#turnerror) | 4 | [`bot/avatar.rs#L2`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/bot/avatar.rs#L2) |

### botIdentity

未检出对其他顶层模块的显式引用。

### browserProtocol

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`driver`](#driver) | 1 | [`browserProtocol.rs#L4`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/browserProtocol.rs#L4) |

### browserToolkit

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 1 | [`browserToolkit/mod.rs#L358`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/browserToolkit/mod.rs#L358) |
| [`browserProtocol`](#browserprotocol) | 1 | [`browserToolkit/mod.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/browserToolkit/mod.rs#L9) |
| [`executors`](#executors) | 1 | [`browserToolkit/mod.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/browserToolkit/mod.rs#L12) |
| [`harnessAccess`](#harnessaccess) | 1 | [`browserToolkit/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/browserToolkit/mod.rs#L17) |
| [`mcpServer`](#mcpserver) | 1 | [`browserToolkit/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/browserToolkit/mod.rs#L13) |

### builtinTools

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 7 | [`builtinTools/browser.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/browser.rs#L9) |
| [`botIdentity`](#botidentity) | 1 | [`builtinTools/permissionConnector.rs#L175`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/permissionConnector.rs#L175) |
| [`browserProtocol`](#browserprotocol) | 2 | [`builtinTools/browser.rs#L7`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/browser.rs#L7) |
| [`driver`](#driver) | 13 | [`builtinTools/askUser.rs#L4`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| [`files`](#files) | 4 | [`builtinTools/biliEyes.rs#L19`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/biliEyes.rs#L19) |
| [`harnessAccess`](#harnessaccess) | 1 | [`builtinTools/harnessRemoteCaller.rs#L14`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/harnessRemoteCaller.rs#L14) |
| [`interactions`](#interactions) | 2 | [`builtinTools/canvas.rs#L6`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/canvas.rs#L6) |
| [`media`](#media) | 1 | [`builtinTools/mediaGeneration/operations.rs#L2`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/mediaGeneration/operations.rs#L2) |
| [`model`](#model) | 2 | [`builtinTools/browserAgent.rs#L15`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/browserAgent.rs#L15) |
| [`permissionConnector`](#permissionconnector) | 1 | [`builtinTools/permissionConnector.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/permissionConnector.rs#L12) |
| [`plugins`](#plugins) | 14 | [`builtinTools/askUser.rs#L4`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| [`policy`](#policy) | 1 | [`builtinTools/permissionConnector.rs#L13`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/permissionConnector.rs#L13) |
| [`privateFile`](#privatefile) | 1 | [`builtinTools/files.rs#L17`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/files.rs#L17) |
| [`productState`](#productstate) | 1 | [`builtinTools/harnessRemoteCaller.rs#L69`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/harnessRemoteCaller.rs#L69) |
| [`profile`](#profile) | 1 | [`builtinTools/workspace.rs#L17`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/workspace.rs#L17) |
| [`qqChatMemory`](#qqchatmemory) | 1 | [`builtinTools/qqOfficial.rs#L444`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/qqOfficial.rs#L444) |
| [`settings`](#settings) | 1 | [`builtinTools/qqOfficial/connection.rs#L36`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/qqOfficial/connection.rs#L36) |
| [`tools`](#tools) | 2 | [`builtinTools/askUser.rs#L4`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/askUser.rs#L4) |
| [`workspaceToolkit`](#workspacetoolkit) | 1 | [`builtinTools/workspace.rs#L18`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/builtinTools/workspace.rs#L18) |

### context

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`model`](#model) | 2 | [`context/compact.rs#L122`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/context/compact.rs#L122) |

### delegation

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 1 | [`delegation/mod.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/delegation/mod.rs#L9) |
| [`driver`](#driver) | 1 | [`delegation/tools.rs#L2`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/delegation/tools.rs#L2) |
| [`history`](#history) | 3 | [`delegation/background.rs#L74`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/delegation/background.rs#L74) |
| [`request`](#request) | 1 | [`delegation/background.rs#L39`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/delegation/background.rs#L39) |

### desktop

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`activity`](#activity) | 2 | [`desktop/execution.rs#L726`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/execution.rs#L726) |
| [`approval`](#approval) | 15 | [`desktop/catalog.rs#L13`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog.rs#L13) |
| [`bot`](#bot) | 2 | [`desktop/mod.rs#L84`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/mod.rs#L84) |
| [`botIdentity`](#botidentity) | 3 | [`desktop/groupMember.rs#L73`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/groupMember.rs#L73) |
| [`builtinTools`](#builtintools) | 6 | [`desktop/catalog/active.rs#L161`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog/active.rs#L161) |
| [`context`](#context) | 3 | [`desktop/execution.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/execution.rs#L9) |
| [`delegation`](#delegation) | 8 | [`desktop/background.rs#L4`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/background.rs#L4) |
| [`dispatch`](#dispatch) | 6 | [`desktop/background.rs#L5`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/background.rs#L5) |
| [`driver`](#driver) | 8 | [`desktop/catalog.rs#L15`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog.rs#L15) |
| [`events`](#events) | 1 | [`desktop/execution.rs#L15`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/execution.rs#L15) |
| [`executors`](#executors) | 5 | [`desktop/execution.rs#L531`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/execution.rs#L531) |
| [`files`](#files) | 6 | [`desktop/catalog.rs#L16`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog.rs#L16) |
| [`goal`](#goal) | 8 | [`desktop/catalog.rs#L67`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog.rs#L67) |
| [`groupRoom`](#grouproom) | 3 | [`desktop/groupMember.rs#L6`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/groupMember.rs#L6) |
| [`history`](#history) | 11 | [`desktop/background.rs#L6`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/background.rs#L6) |
| [`interactions`](#interactions) | 6 | [`desktop/catalog.rs#L17`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog.rs#L17) |
| [`management`](#management) | 2 | [`desktop/mod.rs#L36`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/mod.rs#L36) |
| [`mcpClient`](#mcpclient) | 1 | [`desktop/mod.rs#L80`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/mod.rs#L80) |
| [`mcpServer`](#mcpserver) | 1 | [`desktop/mcpSource.rs#L13`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/mcpSource.rs#L13) |
| [`media`](#media) | 3 | [`desktop/mcpSource/workspace.rs#L8`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/mcpSource/workspace.rs#L8) |
| [`memory`](#memory) | 10 | [`desktop/catalog.rs#L18`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog.rs#L18) |
| [`model`](#model) | 12 | [`desktop/catalog.rs#L19`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog.rs#L19) |
| [`operationBinding`](#operationbinding) | 1 | [`desktop/operations.rs#L4`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/operations.rs#L4) |
| [`permissionConnector`](#permissionconnector) | 3 | [`desktop/execution.rs#L572`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/execution.rs#L572) |
| [`plugins`](#plugins) | 8 | [`desktop/background.rs#L7`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/background.rs#L7) |
| [`policy`](#policy) | 13 | [`desktop/catalog.rs#L20`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog.rs#L20) |
| [`productState`](#productstate) | 1 | [`desktop/modules.rs#L64`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/modules.rs#L64) |
| [`profile`](#profile) | 16 | [`desktop/catalog.rs#L21`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog.rs#L21) |
| [`qqChatMemory`](#qqchatmemory) | 3 | [`desktop/memory/consolidate.rs#L199`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/memory/consolidate.rs#L199) |
| [`registry`](#registry) | 14 | [`desktop/catalog.rs#L22`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog.rs#L22) |
| [`request`](#request) | 5 | [`desktop/catalog.rs#L23`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog.rs#L23) |
| [`science`](#science) | 4 | [`desktop/catalog/active.rs#L249`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog/active.rs#L249) |
| [`settings`](#settings) | 7 | [`desktop/background.rs#L15`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/background.rs#L15) |
| [`shell`](#shell) | 3 | [`desktop/catalog.rs#L69`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog.rs#L69) |
| [`steering`](#steering) | 1 | [`desktop/execution.rs#L675`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/execution.rs#L675) |
| [`tools`](#tools) | 12 | [`desktop/catalog.rs#L24`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/catalog.rs#L24) |
| [`turn`](#turn) | 8 | [`desktop/children.rs#L5`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/children.rs#L5) |
| [`turnError`](#turnerror) | 2 | [`desktop/mod.rs#L519`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/mod.rs#L519) |
| [`workspaceCollab`](#workspacecollab) | 2 | [`desktop/mod.rs#L103`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/mod.rs#L103) |
| [`workspaceToolkit`](#workspacetoolkit) | 1 | [`desktop/toolAccess.rs#L11`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/desktop/toolAccess.rs#L11) |

### dispatch

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`delegation`](#delegation) | 1 | [`dispatch.rs#L363`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/dispatch.rs#L363) |
| [`management`](#management) | 1 | [`dispatch.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/dispatch.rs#L3) |
| [`request`](#request) | 1 | [`dispatch.rs#L4`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/dispatch.rs#L4) |
| [`turn`](#turn) | 1 | [`dispatch.rs#L5`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/dispatch.rs#L5) |

### docExtract

未检出对其他顶层模块的显式引用。

### driver

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 3 | [`driver/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/driver/mod.rs#L10) |
| [`context`](#context) | 3 | [`driver/mod.rs#L11`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/driver/mod.rs#L11) |
| [`events`](#events) | 2 | [`driver/mod.rs#L15`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/driver/mod.rs#L15) |
| [`files`](#files) | 1 | [`driver/native.rs#L4`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/driver/native.rs#L4) |
| [`history`](#history) | 3 | [`driver/history.rs#L2`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/driver/history.rs#L2) |
| [`memory`](#memory) | 1 | [`driver/native.rs#L5`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/driver/native.rs#L5) |
| [`model`](#model) | 1 | [`driver/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/driver/mod.rs#L17) |
| [`shell`](#shell) | 1 | [`driver/native.rs#L6`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/driver/native.rs#L6) |
| [`steering`](#steering) | 2 | [`driver/history.rs#L2`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/driver/history.rs#L2) |
| [`turnError`](#turnerror) | 1 | [`driver/mod.rs#L41`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/driver/mod.rs#L41) |

### events

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`goalState`](#goalstate) | 1 | [`events/result.rs#L113`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/events/result.rs#L113) |

### executors

未检出对其他顶层模块的显式引用。

### files

未检出对其他顶层模块的显式引用。

### goal

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 2 | [`goal/mod.rs#L11`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/goal/mod.rs#L11) |
| [`driver`](#driver) | 1 | [`goal/mod.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/goal/mod.rs#L12) |
| [`goalState`](#goalstate) | 1 | [`goal/mod.rs#L5`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/goal/mod.rs#L5) |
| [`turnError`](#turnerror) | 1 | [`goal/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/goal/mod.rs#L13) |

### goalState

未检出对其他顶层模块的显式引用。

### groupRoom

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`activity`](#activity) | 2 | [`groupRoom/host.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/groupRoom/host.rs#L3) |
| [`approval`](#approval) | 3 | [`groupRoom/mod.rs#L19`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/groupRoom/mod.rs#L19) |
| [`context`](#context) | 2 | [`groupRoom/input.rs#L101`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/groupRoom/input.rs#L101) |
| [`driver`](#driver) | 2 | [`groupRoom/tools.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/groupRoom/tools.rs#L12) |
| [`events`](#events) | 2 | [`groupRoom/mod.rs#L21`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/groupRoom/mod.rs#L21) |
| [`history`](#history) | 6 | [`groupRoom/input.rs#L8`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/groupRoom/input.rs#L8) |
| [`interactions`](#interactions) | 2 | [`groupRoom/host.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/groupRoom/host.rs#L3) |
| [`policy`](#policy) | 2 | [`groupRoom/input.rs#L8`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/groupRoom/input.rs#L8) |
| [`request`](#request) | 3 | [`groupRoom/mod.rs#L20`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/groupRoom/mod.rs#L20) |
| [`steering`](#steering) | 1 | [`groupRoom/worker.rs#L35`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/groupRoom/worker.rs#L35) |
| [`turn`](#turn) | 1 | [`groupRoom/mod.rs#L26`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/groupRoom/mod.rs#L26) |
| [`turnError`](#turnerror) | 1 | [`groupRoom/worker.rs#L1052`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/groupRoom/worker.rs#L1052) |

### harnessAccess

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`privateFile`](#privatefile) | 1 | [`harnessAccess/mod.rs#L261`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/harnessAccess/mod.rs#L261) |

### harnessToolkit

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 1 | [`harnessToolkit/mod.rs#L259`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/harnessToolkit/mod.rs#L259) |
| [`browserToolkit`](#browsertoolkit) | 1 | [`harnessToolkit/mod.rs#L290`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/harnessToolkit/mod.rs#L290) |
| [`builtinTools`](#builtintools) | 1 | [`harnessToolkit/mod.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/harnessToolkit/mod.rs#L9) |
| [`harnessAccess`](#harnessaccess) | 1 | [`harnessToolkit/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/harnessToolkit/mod.rs#L10) |
| [`mcpServer`](#mcpserver) | 1 | [`harnessToolkit/mod.rs#L11`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/harnessToolkit/mod.rs#L11) |
| [`privateFile`](#privatefile) | 1 | [`harnessToolkit/mod.rs#L103`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/harnessToolkit/mod.rs#L103) |
| [`productState`](#productstate) | 1 | [`harnessToolkit/mod.rs#L69`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/harnessToolkit/mod.rs#L69) |
| [`workspaceToolkit`](#workspacetoolkit) | 1 | [`harnessToolkit/mod.rs#L288`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/harnessToolkit/mod.rs#L288) |

### history

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`events`](#events) | 1 | [`history/work/messages.rs#L156`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/history/work/messages.rs#L156) |
| [`goalState`](#goalstate) | 2 | [`history/work/messages.rs#L117`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/history/work/messages.rs#L117) |

### interactions

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`request`](#request) | 1 | [`interactions.rs#L41`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/interactions.rs#L41) |
| [`tools`](#tools) | 1 | [`interactions.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/interactions.rs#L9) |
| [`turnError`](#turnerror) | 1 | [`interactions.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/interactions.rs#L9) |

### loopback

未检出对其他顶层模块的显式引用。

### management

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 1 | [`management/single.rs#L4`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/single.rs#L4) |
| [`context`](#context) | 2 | [`management/mod.rs#L649`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/mod.rs#L649) |
| [`driver`](#driver) | 2 | [`management/mod.rs#L649`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/mod.rs#L649) |
| [`events`](#events) | 1 | [`management/single.rs#L7`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/single.rs#L7) |
| [`goal`](#goal) | 1 | [`management/mod.rs#L296`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/mod.rs#L296) |
| [`history`](#history) | 2 | [`management/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/mod.rs#L10) |
| [`interactions`](#interactions) | 3 | [`management/callbacks.rs#L4`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/callbacks.rs#L4) |
| [`model`](#model) | 1 | [`management/single.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/single.rs#L9) |
| [`profile`](#profile) | 1 | [`management/single.rs#L10`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/single.rs#L10) |
| [`request`](#request) | 3 | [`management/callbacks.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/callbacks.rs#L3) |
| [`shell`](#shell) | 1 | [`management/mod.rs#L216`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/mod.rs#L216) |
| [`tools`](#tools) | 1 | [`management/single.rs#L11`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/single.rs#L11) |
| [`turn`](#turn) | 1 | [`management/single.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/single.rs#L12) |
| [`turnError`](#turnerror) | 2 | [`management/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/management/mod.rs#L14) |

### mcpClient

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 1 | [`mcpClient/tools.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mcpClient/tools.rs#L9) |
| [`context`](#context) | 1 | [`mcpClient/tools.rs#L10`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mcpClient/tools.rs#L10) |
| [`driver`](#driver) | 1 | [`mcpClient/tools.rs#L11`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mcpClient/tools.rs#L11) |
| [`shell`](#shell) | 1 | [`mcpClient/stdio.rs#L207`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mcpClient/stdio.rs#L207) |
| [`tools`](#tools) | 2 | [`mcpClient/config.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mcpClient/config.rs#L3) |

### mcpServer

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`pageControl`](#pagecontrol) | 3 | [`mcpServer/access.rs#L5`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mcpServer/access.rs#L5) |
| [`request`](#request) | 3 | [`mcpServer/control.rs#L5`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mcpServer/control.rs#L5) |
| [`settings`](#settings) | 1 | [`mcpServer/access.rs#L5`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mcpServer/access.rs#L5) |

### media

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`pricing`](#pricing) | 1 | [`media/validation.rs#L327`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/media/validation.rs#L327) |
| [`turnError`](#turnerror) | 1 | [`media/tasks.rs#L31`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/media/tasks.rs#L31) |

### memory

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 2 | [`memory/consolidate.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/memory/consolidate.rs#L9) |
| [`botIdentity`](#botidentity) | 1 | [`memory/archive.rs#L106`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/memory/archive.rs#L106) |
| [`history`](#history) | 2 | [`memory/sidecar/batch.rs#L8`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/memory/sidecar/batch.rs#L8) |
| [`model`](#model) | 3 | [`memory/consolidate.rs#L10`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/memory/consolidate.rs#L10) |
| [`policy`](#policy) | 3 | [`memory/consolidate.rs#L11`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/memory/consolidate.rs#L11) |

### mobile

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`desktop`](#desktop) | 5 | [`mobile/exports.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mobile/exports.rs#L9) |
| [`dispatch`](#dispatch) | 5 | [`mobile/exports.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mobile/exports.rs#L9) |
| [`media`](#media) | 1 | [`mobile/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mobile/mod.rs#L14) |
| [`model`](#model) | 1 | [`mobile/mod.rs#L15`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mobile/mod.rs#L15) |
| [`routes`](#routes) | 2 | [`mobile/gateway.rs#L17`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mobile/gateway.rs#L17) |
| [`settings`](#settings) | 1 | [`mobile/mod.rs#L20`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mobile/mod.rs#L20) |
| [`turn`](#turn) | 2 | [`mobile/mod.rs#L21`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/mobile/mod.rs#L21) |

### model

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`turnError`](#turnerror) | 1 | [`model/project.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/model/project.rs#L3) |
| [`usage`](#usage) | 2 | [`model/mod.rs#L205`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/model/mod.rs#L205) |

### modelBridge

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`model`](#model) | 5 | [`modelBridge/catalog.rs#L5`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/modelBridge/catalog.rs#L5) |

### operationBinding

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`request`](#request) | 1 | [`operationBinding.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/operationBinding.rs#L3) |
| [`turn`](#turn) | 1 | [`operationBinding.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/operationBinding.rs#L3) |
| [`turnError`](#turnerror) | 1 | [`operationBinding.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/operationBinding.rs#L3) |

### pageControl

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`request`](#request) | 1 | [`pageControl.rs#L7`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/pageControl.rs#L7) |

### permissionConnector

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 1 | [`permissionConnector.rs#L11`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/permissionConnector.rs#L11) |
| [`bot`](#bot) | 1 | [`permissionConnector.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/permissionConnector.rs#L12) |
| [`botIdentity`](#botidentity) | 1 | [`permissionConnector.rs#L13`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/permissionConnector.rs#L13) |
| [`memory`](#memory) | 1 | [`permissionConnector.rs#L14`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/permissionConnector.rs#L14) |
| [`policy`](#policy) | 1 | [`permissionConnector.rs#L15`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/permissionConnector.rs#L15) |
| [`privateFile`](#privatefile) | 1 | [`permissionConnector.rs#L333`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/permissionConnector.rs#L333) |

### plugins

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 6 | [`plugins/builtin.rs#L11`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/builtin.rs#L11) |
| [`bot`](#bot) | 1 | [`plugins/background/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/background/mod.rs#L13) |
| [`delegation`](#delegation) | 1 | [`plugins/background/qqOfficial.rs#L23`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L23) |
| [`driver`](#driver) | 2 | [`plugins/builtin.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/builtin.rs#L12) |
| [`files`](#files) | 4 | [`plugins/executor.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/executor.rs#L9) |
| [`history`](#history) | 1 | [`plugins/services/mailbox.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/services/mailbox.rs#L9) |
| [`interactions`](#interactions) | 4 | [`plugins/builtin.rs#L13`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/builtin.rs#L13) |
| [`media`](#media) | 3 | [`plugins/services.rs#L160`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/services.rs#L160) |
| [`model`](#model) | 3 | [`plugins/builtin.rs#L100`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/builtin.rs#L100) |
| [`permissionConnector`](#permissionconnector) | 3 | [`plugins/background/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/background/mod.rs#L14) |
| [`policy`](#policy) | 2 | [`plugins/installer.rs#L23`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/installer.rs#L23) |
| [`privateFile`](#privatefile) | 3 | [`plugins/builtinState.rs#L6`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/builtinState.rs#L6) |
| [`profile`](#profile) | 1 | [`plugins/toolAccess.rs#L5`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/toolAccess.rs#L5) |
| [`qqChatMemory`](#qqchatmemory) | 1 | [`plugins/background/qqOfficial.rs#L26`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/background/qqOfficial.rs#L26) |
| [`settings`](#settings) | 3 | [`plugins/background/mod.rs#L19`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/background/mod.rs#L19) |
| [`tools`](#tools) | 2 | [`plugins/services/schema.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/plugins/services/schema.rs#L3) |

### policy

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`settings`](#settings) | 1 | [`policy/protection.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/policy/protection.rs#L3) |

### pricing

未检出对其他顶层模块的显式引用。

### privateFile

未检出对其他顶层模块的显式引用。

### productState

未检出对其他顶层模块的显式引用。

### profile

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`policy`](#policy) | 2 | [`profile.rs#L5`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/profile.rs#L5) |
| [`request`](#request) | 1 | [`profile.rs#L69`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/profile.rs#L69) |

### qqChatMemory

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`memory`](#memory) | 1 | [`qqChatMemory.rs#L7`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/qqChatMemory.rs#L7) |
| [`privateFile`](#privatefile) | 1 | [`qqChatMemory.rs#L329`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/qqChatMemory.rs#L329) |
| [`request`](#request) | 1 | [`qqChatMemory.rs#L8`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/qqChatMemory.rs#L8) |

### registry

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 7 | [`registry/collab/messaging.rs#L10`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/messaging.rs#L10) |
| [`bot`](#bot) | 3 | [`registry/collab/descriptors.rs#L2`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/descriptors.rs#L2) |
| [`botIdentity`](#botidentity) | 1 | [`registry/collab/manage.rs#L337`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/manage.rs#L337) |
| [`builtinTools`](#builtintools) | 3 | [`registry/collab/manage.rs#L598`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/manage.rs#L598) |
| [`delegation`](#delegation) | 3 | [`registry/collab/messaging.rs#L11`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/messaging.rs#L11) |
| [`dispatch`](#dispatch) | 2 | [`registry/collab/messaging.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/messaging.rs#L12) |
| [`driver`](#driver) | 6 | [`registry/collab/messaging.rs#L13`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/messaging.rs#L13) |
| [`files`](#files) | 2 | [`registry/discovery.rs#L4`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/discovery.rs#L4) |
| [`interactions`](#interactions) | 3 | [`registry/collab/mod.rs#L14`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/mod.rs#L14) |
| [`media`](#media) | 1 | [`registry/media.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/media.rs#L12) |
| [`operationBinding`](#operationbinding) | 1 | [`registry/operations.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/operations.rs#L12) |
| [`pageControl`](#pagecontrol) | 2 | [`registry/control.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/control.rs#L3) |
| [`permissionConnector`](#permissionconnector) | 1 | [`registry/collab/manage.rs#L335`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/manage.rs#L335) |
| [`plugins`](#plugins) | 7 | [`registry/collab/manage.rs#L642`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/manage.rs#L642) |
| [`policy`](#policy) | 3 | [`registry/collab/messaging.rs#L14`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/messaging.rs#L14) |
| [`productState`](#productstate) | 1 | [`registry/discovery.rs#L104`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/discovery.rs#L104) |
| [`profile`](#profile) | 5 | [`registry/collab/manage.rs#L604`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/manage.rs#L604) |
| [`request`](#request) | 3 | [`registry/control.rs#L6`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/control.rs#L6) |
| [`settings`](#settings) | 4 | [`registry/collab/manage.rs#L597`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/manage.rs#L597) |
| [`tools`](#tools) | 3 | [`registry/discovery.rs#L10`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/discovery.rs#L10) |
| [`turnError`](#turnerror) | 1 | [`registry/collab/manage.rs#L342`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/registry/collab/manage.rs#L342) |

### remoteDesktop

未检出对其他顶层模块的显式引用。

### request

未检出对其他顶层模块的显式引用。

### routes

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 5 | [`routes/science/chat.rs#L22`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/science/chat.rs#L22) |
| [`bot`](#bot) | 2 | [`routes/bot/crud.rs#L2`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/bot/crud.rs#L2) |
| [`browserToolkit`](#browsertoolkit) | 1 | [`routes/toolkits.rs#L7`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/toolkits.rs#L7) |
| [`builtinTools`](#builtintools) | 5 | [`routes/bot/crud.rs#L506`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/bot/crud.rs#L506) |
| [`delegation`](#delegation) | 3 | [`routes/bot/scheduler.rs#L16`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/bot/scheduler.rs#L16) |
| [`desktop`](#desktop) | 20 | [`routes/ai/generate.rs#L20`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/ai/generate.rs#L20) |
| [`dispatch`](#dispatch) | 40 | [`routes/account.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/account.rs#L3) |
| [`docExtract`](#docextract) | 2 | [`routes/ai/generate.rs#L22`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/ai/generate.rs#L22) |
| [`driver`](#driver) | 1 | [`routes/science/chat.rs#L27`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/science/chat.rs#L27) |
| [`events`](#events) | 5 | [`routes/harnessAcp/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/harnessAcp/mod.rs#L13) |
| [`executors`](#executors) | 8 | [`routes/audio.rs#L14`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/audio.rs#L14) |
| [`groupRoom`](#grouproom) | 2 | [`routes/bot/group.rs#L11`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/bot/group.rs#L11) |
| [`harnessAccess`](#harnessaccess) | 3 | [`routes/harnessRemote/link.rs#L242`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/harnessRemote/link.rs#L242) |
| [`harnessToolkit`](#harnesstoolkit) | 2 | [`routes/harnessRemote/toolkit.rs#L111`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/harnessRemote/toolkit.rs#L111) |
| [`history`](#history) | 2 | [`routes/agent/convertHistories.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/agent/convertHistories.rs#L12) |
| [`loopback`](#loopback) | 1 | [`routes/music/netease.rs#L163`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/music/netease.rs#L163) |
| [`mcpClient`](#mcpclient) | 3 | [`routes/files/clone.rs#L8`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/files/clone.rs#L8) |
| [`mcpServer`](#mcpserver) | 4 | [`routes/connection/runtime.rs#L13`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/connection/runtime.rs#L13) |
| [`media`](#media) | 6 | [`routes/ai/generate.rs#L23`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/ai/generate.rs#L23) |
| [`memory`](#memory) | 9 | [`routes/bot/crud.rs#L597`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/bot/crud.rs#L597) |
| [`model`](#model) | 12 | [`routes/ai/generate.rs#L28`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/ai/generate.rs#L28) |
| [`modelBridge`](#modelbridge) | 1 | [`routes/harnessAcp/kernels.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/harnessAcp/kernels.rs#L3) |
| [`operationBinding`](#operationbinding) | 1 | [`routes/operations.rs#L5`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/operations.rs#L5) |
| [`permissionConnector`](#permissionconnector) | 2 | [`routes/bot/crud.rs#L1501`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/bot/crud.rs#L1501) |
| [`plugins`](#plugins) | 10 | [`routes/agent/skills.rs#L8`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/agent/skills.rs#L8) |
| [`policy`](#policy) | 7 | [`routes/bot/intro.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/bot/intro.rs#L9) |
| [`productState`](#productstate) | 2 | [`routes/mod.rs#L440`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/mod.rs#L440) |
| [`profile`](#profile) | 9 | [`routes/bot/crud.rs#L164`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/bot/crud.rs#L164) |
| [`qqChatMemory`](#qqchatmemory) | 2 | [`routes/plugins/tools.rs#L1096`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/plugins/tools.rs#L1096) |
| [`registry`](#registry) | 7 | [`routes/browser.rs#L19`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/browser.rs#L19) |
| [`remoteDesktop`](#remotedesktop) | 1 | [`routes/remoteDesktop.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/remoteDesktop.rs#L12) |
| [`request`](#request) | 4 | [`routes/mcp/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/mcp/mod.rs#L10) |
| [`science`](#science) | 9 | [`routes/mod.rs#L250`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/mod.rs#L250) |
| [`settings`](#settings) | 5 | [`routes/files/audio.rs#L7`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/files/audio.rs#L7) |
| [`shell`](#shell) | 1 | [`routes/harnessRemote/link.rs#L248`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/harnessRemote/link.rs#L248) |
| [`tools`](#tools) | 8 | [`routes/bot/memory.rs#L6`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/bot/memory.rs#L6) |
| [`turn`](#turn) | 70 | [`routes/account.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/account.rs#L3) |
| [`turnError`](#turnerror) | 1 | [`routes/music/mod.rs#L16`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/music/mod.rs#L16) |
| [`usage`](#usage) | 1 | [`routes/usage.rs#L7`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/usage.rs#L7) |
| [`workspaceCollab`](#workspacecollab) | 7 | [`routes/workspaceCollab/docs.rs#L8`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/workspaceCollab/docs.rs#L8) |
| [`workspaceToolkit`](#workspacetoolkit) | 2 | [`routes/toolkits.rs#L11`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/routes/toolkits.rs#L11) |

### science

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 1 | [`science/toolBridge.rs#L8`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/science/toolBridge.rs#L8) |
| [`driver`](#driver) | 1 | [`science/toolBridge.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/science/toolBridge.rs#L9) |
| [`media`](#media) | 1 | [`science/modelBridge.rs#L8`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/science/modelBridge.rs#L8) |
| [`memory`](#memory) | 2 | [`science/modelBridge.rs#L9`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/science/modelBridge.rs#L9) |
| [`model`](#model) | 2 | [`science/modelBridge.rs#L10`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/science/modelBridge.rs#L10) |
| [`pageControl`](#pagecontrol) | 1 | [`science/toolBridge.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/science/toolBridge.rs#L12) |
| [`profile`](#profile) | 1 | [`science/toolBridge.rs#L13`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/science/toolBridge.rs#L13) |
| [`request`](#request) | 2 | [`science/modelBridge.rs#L14`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/science/modelBridge.rs#L14) |
| [`turnError`](#turnerror) | 1 | [`science/modelBridge.rs#L15`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/science/modelBridge.rs#L15) |

### settings

未检出对其他顶层模块的显式引用。

### shell

未检出对其他顶层模块的显式引用。

### steering

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 1 | [`steering.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/steering.rs#L3) |
| [`events`](#events) | 1 | [`steering.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/steering.rs#L3) |
| [`turnError`](#turnerror) | 1 | [`steering.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/steering.rs#L3) |

### tools

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`policy`](#policy) | 1 | [`tools.rs#L6`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/tools.rs#L6) |
| [`profile`](#profile) | 1 | [`tools.rs#L7`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/tools.rs#L7) |

### turn

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`delegation`](#delegation) | 2 | [`turn/background.rs#L2`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/turn/background.rs#L2) |
| [`events`](#events) | 3 | [`turn/mod.rs#L13`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/turn/mod.rs#L13) |
| [`goal`](#goal) | 2 | [`turn/input.rs#L26`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/turn/input.rs#L26) |
| [`media`](#media) | 1 | [`turn/mod.rs#L344`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/turn/mod.rs#L344) |
| [`request`](#request) | 2 | [`turn/mod.rs#L12`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/turn/mod.rs#L12) |
| [`steering`](#steering) | 2 | [`turn/background.rs#L72`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/turn/background.rs#L72) |
| [`turnError`](#turnerror) | 2 | [`turn/mod.rs#L38`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/turn/mod.rs#L38) |

### turnError

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`goalState`](#goalstate) | 1 | [`turnError.rs#L214`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/turnError.rs#L214) |

### usage

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`pricing`](#pricing) | 1 | [`usage.rs#L3`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/usage.rs#L3) |

### workspaceCollab

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`pageControl`](#pagecontrol) | 1 | [`workspaceCollab/mod.rs#L10`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/workspaceCollab/mod.rs#L10) |

### workspaceToolkit

| 引用目标 | 涉及文件数 | 首个位置 |
|---|---:|---|
| [`approval`](#approval) | 1 | [`workspaceToolkit/caller.rs#L7`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/workspaceToolkit/caller.rs#L7) |
| [`mcpServer`](#mcpserver) | 1 | [`workspaceToolkit/mod.rs#L17`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/workspaceToolkit/mod.rs#L17) |
| [`privateFile`](#privatefile) | 2 | [`workspaceToolkit/grants.rs#L222`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/workspaceToolkit/grants.rs#L222) |
| [`workspaceCollab`](#workspacecollab) | 2 | [`workspaceToolkit/caller.rs#L8`](https://github.com/ZASENJC/codabot/blob/e819ec242c61613cd4620904d341218723b585cd/crates/codaRuntime/src/workspaceToolkit/caller.rs#L8) |
