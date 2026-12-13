# Coda Bot / Harness 持久化会话目标（Session Goal）与自动续跑设计

> 状态：G1（Coda Bot 单聊）与 G2（Work / Harness / Science 顶层会话）已合入 `dev`，入口默认开放；G3（三平台全链路实机验收）待做（§8）。
> 权威边界：全仓红线与命名规范服从 [`AGENTS.md`](../AGENTS.md)；客户端单 Rust 宿主、C1–C4 契约、写队列与工具登记服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)；Coda Bot 对话回合、权限审查与例行任务服从 [`docs/botMode.md`](./botMode.md)；上下文压缩与记忆服从 [`docs/memoryAndContext.md`](./memoryAndContext.md) 与 [`docs/tieredMemoryDesign.md`](./tieredMemoryDesign.md)；前端视觉服从 [`docs/designSystem.md`](./designSystem.md)。本文是**持久化会话目标（`sessionGoal`）状态、自动续跑循环、触发与来源门控、C3 存储与控制面**的唯一设计文档。

---

## 1. 产品定位与立项决策

### 1.1 目标场景与既有能力边界

主人给 Coda Bot 或 Coda Harness 下达需要多阶段推进、反复验证的长任务（如「把整个模块迁完并让类型检查通过」）时，现有机制有空档：

| 机制 | 现行实现 | 适用场景 | 缺口 |
| --- | --- | --- | --- |
| **回合内规划（`todoPlan`）** | `crates/codaRuntime/src/registry/collab/manage.rs` + `apps/desktop/web/src/components/bot/botTodoCard.vue` | 单个回合内展示步骤与进度 | 模型输出阶段性文字或单轮触及 `DriverConfig.maxRequests = 64` 即结束回合，剩余步骤需要主人再发消息 |
| **例行任务（`routine`）** | `crates/codaRuntime/src/routes/bot/scheduler.rs`（`BotScheduler`）+ `bots.json` | 按时钟触发的提醒与监控 | 面向定时调度，不是单个长任务的连续推进；只限 Bot |
| **持久化会话目标（`sessionGoal`，本立项）** | `crates/codaRuntime/src/goal/` + C3 v2 自定义行 | 主人在界面上为当前会话设一个目标并确认后，宿主在同一回合内连续跑有限个续跑轮次，直到模型报告完成或阻断、预算用尽、主人停止 | 填补「单轮易早停」与「定时调度不连续」之间的空档 |

核心价值：

1. **目标由主人建、续跑由主人触发**：建立目标只能经主人在界面上显式确认；每一段自动续跑都由主人的一次显式操作（建目标并发送，或点「继续」）拉起，宿主不会因为磁盘上残留的目标状态、重发或普通消息而自行续跑。
2. **宿主权威驱动、模型权限最小**：续跑循环、预算与状态迁移全部在 Rust 宿主（`crates/codaRuntime`）执行；模型只能经一个 `updateGoal` 工具报告 `complete` 或 `blocked`，不能建目标、改目标、改预算或续命。
3. **每段运行都有次数上限**：每次显式触发授权的续跑轮数与主会话生成尝试总数都有上限，超出即停。请求次数不能用作金额上限。

### 1.2 关键立项决策（`G-D1`～`G-D13`）

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| `G-D1` | 内核零侵入 | 全部在本仓库 Rust 宿主与前端实现，不改 `codacli` 内核与 C3 线协议；每轮复用现有 `Driver`、`codaKernel::EmbeddedEngine`、`autoCompact`、`Steering` 与 `TurnApproval`，在 `Execution::run` 内编排多轮 | §2、§4.1 |
| `G-D2` | 建目标只经主人界面 | 不提供模型可调用的建目标工具。主人在输入框打开「设为目标」并在确认弹窗中确认后发送，请求体携带 `goal: {action: "start"}`，宿主以本条消息正文为目标描述（`objective`）建立目标。任何权限模式都不能免去这一步 | §3.1、§5.1 |
| `G-D3` | 续跑只由显式触发拉起 | 只有带 `goal.action = "start"` 或 `"resume"` 的请求会进入续跑循环；不带 `goal` 的普通消息、`resendFrom` 重发、例行任务、转达一律只跑 1 轮。磁盘上读到的未终结目标在没有显式触发时一律视为暂停 | §3.3、§4.1 |
| `G-D4` | 模型工具面最小化 | 只新增一个宿主工具 `updateGoal`，`action` 仅 `complete` / `blocked`，只在续跑模式的回合内可见；不提供 `createGoal`、`getGoal`，目标当前内容经运行时上下文与续跑提示给出 | §3.2、§5.3 |
| `G-D5` | 状态与分支一致性 | 目标变更以只追加的 C3 v2 自定义行 `codaSessionGoal` 写入会话文件，按当前分支归约；同一 `goalId` 只要全文件任一分支出现终态行即视为终态，重发切分支不能让已完成或已终止的目标复活 | §3.3、§3.4 |
| `G-D6` | 运行时上下文只放稳定内容 | `codaRuntimeContext` 里只放 `goalId` 与 `objective`（只在建立或终结时变化）；轮次、剩余预算等每轮都变的进度写进当轮续跑提示，不进运行时上下文，避免每轮追加新的上下文行 | §3.4、§4.3 |
| `G-D7` | 每段运行的次数上限 | 每次显式触发授权一段运行，续跑轮数上限 `maxGoalRounds`（缺省 `8`，可选 `1–30`），含首轮的主会话生成尝试上限 `maxGoalRequests` 为 `128`。每轮的 `maxRequests` 取 `min(64, 剩余请求预算)`。连续 `3` 轮没有任何非只读工具成功执行即停，只读判定用 `packages/bot` 导出的显式白名单 `readOnlyTools`（`bash` 一律算非只读）。G1 不加按 token 计的上限 | §4.2 |
| `G-D8` | 运行中不接受控制写入 | 续跑进行中（含轮间窗口）对目标的 HTTP 写入一律返回 `409 GOAL_RUNNING`；暂停就是停止当前回复（Bot 与 Work 手动点「停止」均发 `stop: true` 记 `userStopped`，Work 断页/离开则中止流记 `pageDetached`），循环退出时由执行器自己写 `paused`。Bot 轮间窗口的插话沿用现有 409，作为已知限制，前端不自动重试 | §4.4、§7.1 |
| `G-D9` | 权限审查与污点 | 每轮新建 `TurnApproval`，不继承上一轮「本轮都允许」；续跑提示不写入 `ownerWords`，只有主人在当轮的实时插话按现有 `pushOwnerWords` 记入；一段续跑内某轮带污点后，后续各轮的 `TurnApproval` 以带污点状态开始，直到这段续跑结束；初始污点经 `ApprovalOptions.initialGuard`（`InitialTurnGuard`，与 `subagentFork` 分叉子回合共用）传入，不另写一份 | §5.2 |
| `G-D10` | 断页、停止与重启 | Bot 单聊断页沿用现行规则在后台继续；Work / Harness / Science 断页即中止（`TurnSignals::detach`）并暂停。主人停止一律暂停。应用退出或崩溃后不自动续跑：磁盘上残留的 `active` 在读取时投影为「已中断」，只能由主人点「继续」或「终止」 | §4.5 |
| `G-D11` | 适用范围与分期 | **G1** 只做桌面本机与同账号接力的 **Coda Bot 单聊**（`BotSeat::Default` / `BotSeat::Solo` 的页面通道）；**G2** 扩展到 Work / Harness / Science 顶层会话（`Entry::Work { child: false }`）。群聊、子代理、例行任务、外部连接器、本地配对设备、Android 本机、线上 Web 一律不启用 | §6 |
| `G-D12` | 控制面与入口 | 新增 `GET /api/agent/goal` 与 `POST /api/agent/goal`（`cancel`、`resolve`）两条管理路由，NDJSON 新增 `goalEvent` 帧；前端输入框上方显示单行目标条。入口不设预览开关，宿主不读任何客户端预览标志 | §7 |
| `G-D13` | 一段续跑只有一个终态帧 | 整段续跑共用一条 NDJSON 流与一个 `TurnOutput`：`Execution::run` 拦截非末轮的 `done`，只在续跑循环退出时向 `TurnOutput` 交出一次；任一轮的 `error` 立即结束循环并照常下发；每轮落盘后清空 `Execution::tracker`。未带 `goal` 的单轮路径不经这层拦截，行为不变 | §4.1、§7.2 |

---

## 2. 总体架构与模块边界

### 2.1 总体架构

```mermaid
flowchart TB
  subgraph frontend["前端（apps/desktop/web，G2 起含 packages/harness）"]
    bar["goalStatusBar.vue<br/>目标条 · 继续 / 终止"]
    divider["messageList.vue<br/>codaGoalRound 续跑分隔条"]
    stream["replyStream.ts<br/>发送 goal 字段 · 消费 goalEvent"]
  end

  subgraph runtime["crates/codaRuntime（单 Rust 宿主权威）"]
    mgmt["management/mod.rs（WorkAction）<br/>GET / POST /api/agent/goal · pairedLocalOnly"]
    exec["desktop/execution.rs（Execution::run）<br/>持有 Turns 租约 · 有限续跑循环"]
    goalMod["src/goal/<br/>状态归约 · 预算与熔断 · 续跑提示 · updateGoal"]
    approval["approval/mod.rs + PolicyWorker（packages/bot）<br/>每轮新 TurnApproval · 段内污点继承"]
  end

  subgraph storage["C3 v2 持久化与内核（零内核改动）"]
    history["history/work/<br/>codaSessionGoal / codaGoalRound"]
    kernel["crates/codaKernel<br/>单轮 Driver · autoCompact · Steering"]
  end

  bar -->|"HTTP JSON"| mgmt
  stream <-->|"POST /api/bot（goal 字段）· NDJSON"| exec
  mgmt --> goalMod
  exec --> goalMod
  exec --> kernel
  exec --> approval
  goalMod <-->|"会话锁 + SHA-256 CAS"| history
  kernel <--> history
  history -->|"detailWithActivity().goal"| bar
```

### 2.2 模块分布

| 层级 | 模块路径 | 职责与边界 | 阶段 |
| --- | --- | --- | --- |
| **Rust 领域核心** | `crates/codaRuntime/src/goal/{mod.rs, state.rs, runner.rs}` | 快照与状态迁移、C3 行编解码与分支归约、续跑决策（预算、空转、停止原因）、续跑提示、`updateGoal` 描述与执行 | G1 |
| **回合接线** | `crates/codaRuntime/src/desktop/{goal.rs, execution.rs, execution/goal.rs, execution/output.rs, catalog.rs}`、`turn/{input.rs, mod.rs}`、`routes/lease.rs` | `goal` 与 Work `stop` 字段解析、统一资格门禁与预检（`desktop/goal.rs`）、续跑循环与租约零孤儿写入协同（`desktop/execution/goal.rs`）、非末轮 `done` 拦截与轮界清空 `tracker`、轮间登记、运行时上下文目标段、段内污点传递、`codaGoalRound` 写入 | G1 / G2 |
| **历史投影与删除** | `crates/codaRuntime/src/history/work/{mod.rs, messages.rs, delete.rs}` | 当前分支目标归约（含全文件终态规则）、`detailWithActivity` 返回 `goal`、`codaGoalRound` 投影与删除关联 | G1 |
| **工具登记与审查** | `crates/codaRuntime/src/tools.rs`、`plugins/installer.rs`、`packages/bot/{src/index.ts, policyAdapter.js}`、`apps/desktop/web/src/components/bot/botToolLabels.ts` | `updateGoal` 保留名、可见性、`reviewToolCall()` 风险登记、工具标签；空转判定用的只读白名单 `readOnlyTools`（`packages/bot` 导出，经 `botToolPolicy` 带回 `BotToolPolicy`） | G1 |
| **HTTP 入口** | `crates/codaRuntime/src/management/{mod.rs, input.rs}`、`routes/guard.rs`、`packages/contracts/frontendApi.json` | 两条 `/api/agent/goal` 路由、`pairedLocalOnly` 登记、C4 路由清单 | G1 |
| **前端** | `apps/desktop/web/src/components/agent/{conversation.vue, conversation/useSessionGoal.ts, conversation/messageInput.vue, conversation/messageList.vue, replyStream.ts, types.ts}`、`components/bot/{goalDisplay.ts, goalStatusBar.vue, goalStartDialog.vue, goalDetailDialog.vue}`；G2 起 `packages/harness/`、`packages/workbench/`、`lib/modeRoute.ts` | 「设为目标」开关与独立确认/详情弹窗、目标状态管理 composable、目标条、续跑分隔条与离开守卫停流 | G1 / G2 |

---

## 3. 数据模型、工具契约与 C3 持久化

### 3.1 建立目标（只经主人界面）

- 主人在输入框打开「设为目标」，可选填续跑轮数上限（`1–30`，缺省 `8`），发送前弹确认框，说明本段含首轮的主会话生成尝试上限、计数范围与停止方式。确认后前端发送常规回合请求，附带：

```json
{ "goal": { "action": "start", "maxGoalRounds": 8 } }
```

- 宿主校验（任一不满足返回 `400` 或 `403`，不建目标、不跑回合）：
  - 来源为本机主人页面或同账号接力，`Profile` 为主人上下文（`ownerContext() && sender().owner`）且非受限设备；入口只接受 `Entry::Bot` 的 `BotSeat::Default` / `BotSeat::Solo` 页面通道与 `Entry::Work { child: false }`（§6.1）；
  - 正文（`prompt`）去首尾空白后长度 `4–2000`，作为 `objective`；不得同时带 `resendFrom`、`append`、`directTo`；
  - 当前分支没有未终结目标，否则 `409 GOAL_ALREADY_EXISTS`。
- 通过后宿主在跑 Round 0 之前追加 `codaSessionGoal`（`event: "created"`，`status: "active"`），Round 0 就是主人这条消息本身（主人原话照常进入 `ownerWords`）。

### 3.2 模型工具 `updateGoal`（`Source::Host`）

- **可见性**：只在续跑模式的回合（带 `goal` 触发的 Round 0 与之后各续跑轮）可见；普通回合、重发与其他入口都不可见。
- **入参**（`additionalProperties: false`）：

```json
{
  "type": "object",
  "properties": {
    "goalId": { "type": "string", "minLength": 1, "maxLength": 64 },
    "action": { "type": "string", "enum": ["complete", "blocked"] },
    "summary": {
      "type": "string",
      "minLength": 4,
      "maxLength": 2000,
      "description": "complete: concrete deliverables and how they were verified. blocked: the persistent condition that prevents progress and what the owner needs to do."
    }
  },
  "required": ["goalId", "action", "summary"],
  "additionalProperties": false
}
```

- **执行**：`goalId` 必须等于本段续跑正在推进的目标，否则返回错误；成功后追加 `codaSessionGoal`（`completed` / `blocked`），本轮照常收尾，循环在轮末检测到终态后退出。运行中只有执行器自己写目标（`G-D8`），因此工具不需要 `revision`。

### 3.3 状态与迁移

磁盘状态 `status`：`active`、`paused`、`completed`、`blocked`、`cancelled`。`active` 只在一段续跑开始时写入，表示「正被某个执行器推进」；读取时若该会话没有正在运行的目标续跑循环（没有活动执行器，或活动执行器只是普通回合，如崩溃后残留 `active` 时又发了一条普通消息），一律投影为 `paused`（`pauseReason: "interrupted"`，不落盘）；`running: true` 只在续跑循环本身运行（含轮间）时给出。

```mermaid
stateDiagram-v2
  [*] --> active : 主人发送 goal.start（确认后）
  active --> paused : 循环退出（预算用尽 / 空转 / 停止 / 断页 / 出错 / 拒权）
  active --> paused : 读取时无目标续跑循环（投影，不落盘）
  paused --> active : 主人发送 goal.resume
  active --> completed : updateGoal(complete)
  active --> blocked : updateGoal(blocked)
  paused --> cancelled : POST /api/agent/goal cancel
  completed --> [*]
  blocked --> [*]
  cancelled --> [*]
```

规则：

1. **只有显式触发才续跑**：`Execution::run` 只在请求带 `goal.action = "start"`（新建）或 `"resume"`（继续）时进入循环；其他请求只跑 1 轮，即便当前分支的目标在磁盘上是 `active`。
2. **继续（`resume`）**：请求携带 `goal: {action: "resume", goalId, revision, maxGoalRounds?}`，`goalId` 与 `revision` 必须等于当前分支归约结果，否则 `409 GOAL_CONFLICT`；目标须为 `paused`（含投影出的 `interrupted`）。正文可为空：为空时不跑 Round 0，直接从续跑轮开始；不为空时正文作为 Round 0 的主人消息。每次 `resume` 重新授权一段完整预算（§4.2）。
3. **终止（`cancel`）**：只在没有运行时经 HTTP 执行；运行中返回 `409 GOAL_RUNNING`，界面先停止再终止。
4. **终态不可逆**：`completed`、`blocked`、`cancelled` 不能再继续；要重开由主人新建目标（新的 `goalId`）。`blocked` 后主人排除阻碍，同样新建目标。
5. **单目标不变式**：同一分支同一时刻最多 1 个未终结目标。

### 3.4 C3 v2 持久化与运行时上下文

沿用 C3 v2，目标状态与续跑标注使用两种宿主自定义行（与 `codaReasoning`、`codaRequestReceipt` 同级；下文按宿主追加时的 `customType` 写法描述，落盘编码由 `history` 层统一处理）。

1. **目标快照行 `codaSessionGoal`**：建立、每段开始（`resumed`）、每轮开始（`roundStarted`）、循环退出（`paused`）、终态与终止时追加完整快照：

```json
{
  "type": "custom",
  "customType": "codaSessionGoal",
  "data": {
    "schemaVersion": 1,
    "event": "created | resumed | roundStarted | paused | completed | blocked | cancelled",
    "actor": "owner | model | host",
    "goal": {
      "goalId": "<uuid>",
      "revision": 3,
      "status": "active",
      "objective": "...",
      "maxGoalRounds": 8,
      "maxGoalRequests": 128,
      "segmentRounds": 2,
      "segmentRequests": 37,
      "totalRounds": 2,
      "createdAt": "...",
      "updatedAt": "...",
      "pauseReason": null,
      "summary": null
    }
  }
}
```

   - `revision` 每写一行加 1，只用于界面防旧（`resume` / `cancel` 时核对）。`segment*` 是本段已用的轮数与请求数，每次 `resume` 归零；`totalRounds` 只作展示。
   - **归约**：沿当前分支 `branch(leaf)` 反向找到最后一条合法 `codaSessionGoal` 行，再检查全文件是否有同 `goalId` 的终态行，有则以最高 `revision` 的终态为准（`G-D5`，从更早消息重发后只能新建目标）。`updateGoal` 立即写入终态。此后本轮若仍有收尾生成，宿主在每次生成前追加同一终态的用量快照，保留原结论和摘要。轮末只推送一次包含最终用量的终态 `goalEvent`。
   - **分支**：`resendFrom` 切出的新分支只含分叉点之前的目标行；按上一条规则，已在其他分支终结的目标不会复活，未终结的目标在新分支上只是 `paused`（规则 1），不会因重发而续跑。
   - **删除消息**：`deleteMessages` 只把消息与关联行改写为占位，`codaSessionGoal` 行保留，删消息不改变目标状态；要放弃目标用「终止」。
2. **续跑轮标注行 `codaGoalRound`**：每个续跑轮由宿主文本启动，`OutputHost::emit` 收到该轮 `userMessage` 时按 `messageId` 追加（与 `codaRelay` 同一写入点）：

```json
{
  "type": "custom",
  "customType": "codaGoalRound",
  "data": { "messageId": "<user-entry-id>", "goalId": "<uuid>", "roundIndex": 2, "maxGoalRounds": 8 }
}
```

   - `history/work/messages.rs` 按 `codaRelay` 的方式把该消息投影为 `goalRound: { goalId, roundIndex, maxGoalRounds }`，前端渲染为分隔条（`自动续跑 · 第 2/8 轮`），不显示为主人气泡、不可编辑重发、不进入输入历史；实时流里 `OutputHost::emit` 写该行的同时给这条 `userMessage` 帧附上同样的 `goalRound` 字段（与 `codaUserMessage` 改写帧内容的方式相同），否则 `createConversationStream` 会把续跑提示当主人气泡插入；
   - `history/work/delete.rs` 的按 `messageId` 关联表加入 `codaGoalRound`，删除该消息时一并改写为占位。
3. **运行时上下文**：当前分支存在未终结目标时，`codaRuntimeContext` 增加一段只含稳定内容的区块，任意次压缩后仍在：

```text
[Session Goal]
goalId: <uuid>
objective: <objective>
The owner set this goal for the session. It only advances in automatic continuation rounds started by the owner; progress and budget are given in each continuation message. In ordinary owner turns, answer the owner directly.
```

   这段只在目标建立或终结时变化，不会逐轮追加新的上下文行；静态系统提示词不改。

---

### 3.5 中断后的核实与恢复

桌面原生内核的持久化顶层会话在可能产生副作用的工具派发前写入 `codaToolStart`，失败即停派。归约按原始 C3 分支及 pending 读取，保留压缩边界前的证据。仅与原始意图和调用匹配的权威完成或未派发回执能自动结清。`metadata.kernel.outcome = "unknown"`、缺失回执或普通错误文字均不能证明未执行。旧记录没有开始标记时沿用原恢复逻辑。

待核实的非终态目标显示为 `paused/interrupted`。普通消息、重发、自动化及目标的开始与恢复在预检时返回 `409 TOOL_RECOVERY_REQUIRED`。持有会话锁后，宿主在写入目标事件前和下一轮开始前再次核对。正在执行的调用不影响本轮正常插话。未决期间不能靠删除消息、回退、创建分支或直接恢复既存子会话绕开核实。子会话不持有原会话的决议权。

外部内核派发宿主模块时，`codaToolStart` 用当前用户消息作归属，带规范化工具名与参数指纹，唯一的 `codaModuleReceipt` 由宿主在执行结束后写入。两者与核对决议均不由跨设备历史创建。恢复规则见[模块调用](./botLocalKernelsDesign.md#模块调用)。

主人经 §7.1 的 `resolve` 逐项追加 `codaToolDecision`。没有目标的普通会话也可核实。全部明确后，续跑仍须主人显式发起 `resume`。外部操作与本地回执无法跨系统原子提交，相同工具和参数的重复调用可以识别，改写参数或换用其他工具实现同一操作仍需主人核对。

正在委派的子代理共享本轮已生效操作的防重指纹。直接重新打开旧子会话时，宿主在生成、审批和派发前重查原父链，把已生效的指纹用于同参比对。重发或回退如会移除已生效决议，返回 `409 TOOL_ALREADY_APPLIED`。主人可以从核实之后的消息继续，确需重做同一操作时可另建会话。保留全部已生效决议的重发和回退不受这项限制。

## 4. 自动续跑循环

### 4.1 `Execution::run` 编排

`Turns` 进入 `Slot::New(Lease)` 后调用 `Execution::run`。无 `goal` 字段时只调用一次 `drive()`。带 `goal` 时：

```mermaid
sequenceDiagram
  participant Owner as 主人 / 页面
  participant Turns as Turns（会话租约）
  participant Exec as Execution::run
  participant Goal as goal::runner
  participant Driver as Driver（codaKernel）

  Owner->>Turns: POST /api/bot（goal.start 或 goal.resume）
  Turns->>Exec: 持有会话租约进入 run()
  Exec->>Goal: 校验并写 created / resumed（active）
  opt 正文非空
    Exec->>Driver: Round 0（主人消息，ownerWords = 原话）
    Driver-->>Exec: History
  end
  loop 目标仍为 active 且未触发退出条件
    Exec->>Goal: afterRound(结果, 信号, 本段用量)
    alt 停止 / 断页(Work) / 出错 / 拒权 / 预算用尽 / 空转
      Goal->>Exec: 写 paused(pauseReason) + goalEvent
    else 继续第 k 轮
      Exec->>Goal: 写 roundStarted(k) + goalEvent
      Exec->>Driver: Round k（续跑提示，ownerWords 为空，新 TurnApproval，段内污点继承）
      Driver-->>Exec: History（本轮 done 被拦截，不交给 TurnOutput；随后清空 tracker）
    end
  end
  Exec-->>Turns: 交出唯一一次 done（或首个 error），释放租约，Turns 写终态帧
```

实现要点：

1. **同一流、同一租约、只有一个终态帧**：整段续跑在同一个 `Turns` 租约与同一条 NDJSON 流里完成；每轮把同一个 `tx` 的克隆传给 `drive()`，页面持续收到工具帧、回复、`stats` 与 `goalEvent`。`Driver::finish()` 每轮结束都会把缓存的 `done` / `error` 发到 `tx`，而 `TurnOutput::emit` 收到第一个 `done` 就锁定终态并取消 `ending`，下一轮再发帧即报「回合结束后收到事件」，前端（`replyStream.ts`）也在第一个 `done` 结束读流。因此 `Execution::run` 在 `rx` → `output.emit` 的转发处按轮处理终态帧：
   - Round 0 与非末轮的 `done` 不交给 `TurnOutput`，暂存为「上一轮的 `done`」；续跑循环退出时（终态、预算、空转、停止、拒权）把最后一轮的 `done` 交给 `TurnOutput` 一次，由 `Turns` 照常写唯一的终态帧（主人停止时仍是 `{"type":"done","cancelled":true}`）；
   - 任一轮出现 `error` 帧立即结束循环，写 `paused`（`turnError`）与 `goalEvent` 后把该 `error` 照常交给 `TurnOutput`，不再开下一轮；
   - 非末轮 `done` 未交出，`ending` 在轮间保持未取消，Bot 轮间插话按 §4.4 得到现有 409，而不是「回合已结束」；
   - 拦截只在续跑模式生效，未带 `goal` 的单轮路径仍是「`drive()` 一次、帧原样转发」，行为不变。
2. **每轮重新取得模型、租约与审查**：续跑轮以宿主生成的续跑提示为正文调用 `drive()`，不重放 `resendFrom`、附件与原话。入口、原话、附件与重发是 `drive()` 的显式参数（入口同时决定 `EventTarget` 与 Bot 输出模式），续跑轮只传入口；`drive()` 本身每次都会 `bindModel()`、`Leases::open()` 与 `catalog::open()`，因此账号失效、余额不足、离线供应商撤销、工作区租约被抢占都在轮首以错误暴露并进入暂停。
3. **首轮重发**：`goal` 请求不得带 `resendFrom`（§3.1），因此不存在「重发后续跑」的路径。
4. **轮间登记**：单轮路径的 `host.runs` 在 `drive()` 末尾移除、`view()` 在没有 `handles` 时返回空；续跑模式下登记由 `run()` 在循环外持有，`view()` 在轮间回落到上一轮 `drive()` 返回的 `History`，`Execution` 另带 `goalRunning` 标记（只在续跑循环本身运行时置位，`GET /api/agent/get` 与 `GET /api/agent/goal` 据此投影 `running`）。这样轮间仍显示运行中，`POST /api/agent/goal` 仍得到 409。
5. **轮界清空实时跟踪**：`Execution::tracker` 在 `record()` 中累积实时 parts，刷新页面时 `liveMessages()` 把它作为 `running` 消息与已落盘历史一起返回。续跑模式下每轮 `drive()` 返回（本轮已落盘、`view()` 已回落到该轮 `History`）后立即清空 `tracker`，中途刷新只显示已落盘内容加当前轮的实时 parts，不会把上一轮内容重复显示为运行中。
6. **单轮撞请求上限**：单轮撞 `maxRequests` 时，末次请求无工具调用正常以 `Done(Completed)` 结束；仍有待执行工具调用或待处理插话时，内核写入 `TOOL_NOT_EXECUTED` 占位并发 `Event::Error { code: "REQUEST_LIMIT" }`。宿主在续跑循环中拦截 `REQUEST_LIMIT` 不按 `turnError` 处理，按剩余请求预算视为正常轮界续跑下一轮，或在剩余预算归零时以 `requestBudgetReached` 暂停。
7. **轮间不设冷却**：上一轮结束后直接开下一轮，取消信号在下一轮 `Driver` 内即时生效。

### 4.2 预算与退出条件

| 条件 | 缺省值 | 判定 | 结果 |
| --- | --- | --- | --- |
| **本段轮数上限** | `maxGoalRounds = 8`（主人在建目标或继续时可选 `1–30`） | `segmentRounds >= maxGoalRounds` | `paused`（`maxRoundsReached`） |
| **本段请求上限** | `maxGoalRequests = 128` | 每轮 `maxRequests = min(64, maxGoalRequests - segmentRequests)`；剩余为 0 即停 | `paused`（`requestBudgetReached`） |
| **空转熔断** | 连续 `3` 轮 | 一轮内没有任何**非只读**工具成功执行，且目标未进入终态；只读判定见下方「只读白名单」 | `paused`（`noProgress`） |
| **回合出错** | 立即 | 当轮以错误结束（含 401、402、`MODEL_GRANT_CHANGED`、`leaseLost`、上游错误） | `paused`（`turnError`，记录脱敏摘要），不自动重试 |
| **主人拒绝授权** | 立即 | 当轮主人在授权卡上拒绝过 | 本轮照常收尾，`paused`（`ownerDenied`） |
| **停止 / 断页** | 立即 | `signals.cancelled`（宿主停服除外，见 §4.5） | `paused`（`userStopped`；Work 断页为 `pageDetached`） |

- 本段上限 `maxGoalRequests` 含 Round 0，轮数上限只计后续自动轮。只有主人显式点「继续」才重置目标的本段计数。
- 进入主会话 `Generation` 的 `complete` 时预扣一次，失败不退回。超窗重跑沿用同一轮余额，插话触发的新生成和终态收尾也占用该余额。尚未进入生成的本地预检、压缩摘要、工具内部调用、子代理与传输层内部重试均不计入。
- 活动目标在轮界、暂停和进入终态时保存计数。宿主在活动轮中途异常退出时，只能恢复最后一次已写入的快照，按「已中断」展示。旧记录保留原值，不按助手消息数推算历史尝试。
- 不设按 token 计的上限。
- **只读白名单**：`autoTools` 含 `write`、`edit`、`downloadImage`、`memory` 等写工具，`reviewToolCall()` 也只返回放行结论、不返回风险类别，都不能拿来判定只读。`packages/bot/src/index.ts` 导出显式白名单 `readOnlyTools`，由 `policyAdapter.js` 的 `botToolPolicy` 操作随其他静态名单一起返回，Rust 侧 `tools.rs` 的 `BotToolPolicy` 带对应字段；宿主按工具名判定本轮成功执行的工具是否全部在白名单内。取舍：沿用 `botToolPolicy` 一次性取回静态名单，比逐调用新增 QuickJS 操作更简单，也避免在 Rust 镜像第二份名单。规则：
  - 白名单只收只读取、不改工作区与全局状态、不产生外部副作用的工具：`read`、`ls`、`glob`、`grep`、`runtimeInfo`、`getDocument`、`web_search`、`web_fetch`、`ffprobe`、媒体与音乐状态查询、`listAppOperations`、`bashOutput`、各工具组（画布、协作空间、Science、`harnessRemote` 等）的列表 / 检索 / 读取类工具，以及只与主人对话或只动会话自身的 `askUser`、`loadTools`、`todoPlan`；以 `packages/bot` 源码登记为准；
  - `bash`、`bashStop` 一律算非只读，不进白名单；
  - 不在白名单的工具（含 v2 插件、外部 MCP、`write`、`edit`、`downloadImage`、`memory`、`appOperation`）一律算非只读。`memory` 与 `appOperation` 的只读动作也按非只读计，只会推迟空转熔断，成本仍受本段预算约束。

### 4.3 续跑提示

每个续跑轮由 `goal::runner` 生成确定性的英文短提示，作为该轮 `user` 正文（不写入 `ownerWords`，经 `codaGoalRound` 标注）：

```text
[Automatic goal continuation · round {k}/{maxGoalRounds} · {remainingRequests} model requests left in this segment]
Continue the session goal {goalId}. Check the actual workspace and tool state and continue from where the previous round stopped; do not repeat finished work.
- When every completion criterion is verified, call updateGoal(goalId, action="complete", summary=...).
- If a persistent blocker prevents any further progress, call updateGoal(goalId, action="blocked", summary=...).
- Do not ask whether to continue; ask the owner only when information or confirmation that only the owner can give is genuinely required.
```

进度只出现在这里，不进运行时上下文（`G-D6`）。

### 4.4 运行中的控制与插话

| 操作 | 运行中（含轮间） | 未运行 |
| --- | --- | --- |
| 停止 / 暂停 | Bot 与 Work 显式点击「停止」均发 `stop: true` 写 `paused`（`userStopped`）；Work 切页、切工程或离开页面中止流写 `paused`（`pageDetached`）；当前轮收尾后不再开下一轮 | 无需操作（磁盘 `active` 已投影为暂停） |
| 终止（`POST /api/agent/goal` `cancel`） | `409 GOAL_RUNNING`，界面提示先停止 | 写 `cancelled` |
| 继续（`goal.resume`） | 不适用（会话忙，按现有规则排队或插话） | 拉起新一段续跑 |
| 主人插话（仅 Bot） | 当轮 `Steering` 就绪时按现有 `Turns::append` 注入当前轮，原话经 `pushOwnerWords` 记入本轮审查；轮间窗口 `Steering` 未就绪，沿用现有 409「内核正在准备本轮会话，请稍后再发」（已知限制，前端不自动重试，只照常提示） | 普通消息，只跑 1 轮 |

Work / Harness / Science 主线程不能插话。

### 4.5 断页、停止与重启

| 场景 | Coda Bot 单聊（`Entry::Bot`） | Work / Harness / Science（`Entry::Work`，G2） |
| --- | --- | --- |
| **切页、关闭标签或切工程** | 沿用现行规则在后台继续；授权卡与提问卡照常等待主人回到页面作答（答卡通道断页后仍存活） | `TurnSignals::detach`（独立 `detached` 令牌）立即中止，写 `paused`（`pageDetached`）；租约释放（`Op::Release`）前先经 `Turns::detachWorkspace` 等活动回合落盘收尾；他端抢占或过期重领租约（`Op::Claim` 任一 `Granted`）经 `Turns::revokeWorkspace` 触发独立 `leaseLost` 令牌立即中止并报错 `leaseLost`、不写孤儿行 |
| **主人停止** | 经 `POST /api/bot { stop: true }` 写 `paused`（`userStopped`） | 经 `POST /api/agent { directory, sessionFile, stop: true }`（校验 `source` / `localOwner` / `lease`）写 `paused`（`userStopped`），与断页 `pageDetached` 区分 |
| **应用退出或崩溃** | 不写额外状态：宿主停服会连带取消回合，续跑循环经 `TurnSignals::shutdown` 识别为退出，不写 `paused`；重启后读取到的 `active` 投影为「已中断」，只能由主人点「继续」或「终止」 | 同左 |

---

## 5. 安全边界与权限审查

### 5.1 触发来源只由宿主判定

- 不新增可序列化的来源类型。`goal` 字段只表达主人在界面上的意图；宿主在 `Execution::run` 内按已认证的 `RequestContext` 与 `Profile` 判定是否允许（§3.1），判定结果只活在内存里，作为 `drive()` 的参数区分 Round 0（主人消息）与续跑轮（宿主文本）。
- 模型无法建目标、继续目标或改预算：没有对应工具；`updateGoal` 只能把目标推向终态。
- 例行任务、转达、群聊、连接器、子代理、配对设备、对外 MCP 等入口的请求不接受 `goal` 字段（白名单或判定处拒绝）。

### 5.2 `TurnApproval`、`ownerWords` 与污点

1. **`ownerWords`**：Round 0 沿用现有逻辑（主人原话）；续跑轮传空列表，续跑提示永远不作为「主人原话复核」依据；续跑中主人的实时插话按现有 `pushOwnerWords` 记入当轮。
2. **不跨轮复用许可**：每轮 `catalog::open()` 新建 `TurnApproval`，「本轮都允许」与一次性许可不带入下一轮。
3. **段内污点继承**：某轮结束时 `TurnApproval` 带污点，则本段后续各轮以带污点状态开始；一段续跑结束即清零，下次 `resume` 由主人显式触发，重新开始。上一轮的污点与本机内容指纹经 `ApprovalOptions.initialGuard`（`InitialTurnGuard`，与 `subagentFork` 分叉子回合共用）传入。
4. **建目标不依赖污点**：尽管污点来源已覆盖 `vps*`、`browser` 与协作空间不可信工具（`approval/guard.rs`），外部 MCP 等通道仍不依赖污点拦截提示注入。本设计改为模型根本无法建目标（`G-D2`），提示注入最多诱导模型提前调用 `updateGoal` 结束目标，不会扩大权限或成本。

### 5.3 登记清单

按 [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 6.1 节登记 `updateGoal`：

| 登记位置 | 内容 |
| --- | --- |
| `crates/codaRuntime/src/tools.rs` | `hostReserved` 加入 `updateGoal`；`hostVisible` 为当前回合处于续跑模式，且是 `BotChannel::Page` 的 `BotSeat::Default \| BotSeat::Solo` 或 `Entry::Work { child: false, .. }`；`mcpVisible` 不加入；`BotToolPolicy` 增加 `readOnlyTools` 字段 |
| `crates/codaRuntime/src/plugins/installer.rs` | 内置保留工具名表加入 `updateGoal`，防止 v2 插件与外部 MCP 抢注 |
| `packages/bot/src/index.ts` | 风险类别「只动会话自身」：加入 `autoTools`（任何模式直接放行）与 `taintSafeTools`（只能结束目标，不读写工作区）；`toolsForSender()` 只对主人保留；另导出空转判定用的只读白名单 `readOnlyTools`（§4.2），`policyAdapter.js` 经 `botToolPolicy` 返回 |
| `apps/desktop/web/src/components/bot/botToolLabels.ts` | `updateGoal: ["更新", "会话目标"]` |

---

## 6. 适用范围与周边协同

### 6.1 适用矩阵

| 运行形态 | 支持 | 说明 |
| --- | --- | --- |
| **Coda Bot 单聊（桌面本机）** | G1 | `BotSeat::Default` / `BotSeat::Solo` 的页面通道 |
| **同账号接力（`Device::AccountRelay`）** | 随 G1 / G2 | 只能用账号模型；每轮 `bindModel()` 沿用现有接力规则 |
| **Coda Harness / Work / Science 顶层会话** | G2 | `Entry::Work { child: false }`；断页即暂停；每轮 `drive()` 重新打开工作区租约 |
| **群聊主持与成员** | 不支持 | 多成员并发与部分失败语义复杂，不纳入本立项 |
| **子代理（`WorkChild`、`subAgent`、`subagentFork`）** | 不支持 | 子代理只向父代理汇报 |
| **例行任务、转达、外部连接器** | 不支持 | 非主人页面通道 |
| **本地配对设备（`Device::Paired`）** | 不支持 | `/api/agent/goal` 列入 `pairedLocalOnly`，`goal` 字段返回 403 |
| **Android 本机（`Platform::Phone`）与线上 Web** | 不支持 | 连接电脑接力时复用桌面宿主 |

### 6.2 模块离开守卫与租约协同（G2）

Work / Science / Harness 离开守卫、切工程确认、租约失效回调与后台工作台关闭（`packages/workbench`、`packages/harness`、`components/agent/index.vue`、`lib/modeRoute.ts`、`lib/workbench.ts`）均在释放工程租约前先中止当前工程的页面流；同时宿主 `routes/lease.rs` 的 `Op::Release` 在调用 `Leases::release()` 前同步等待 `Turns::detachWorkspace` 让活动回合写完 `paused`（`pageDetached`）收尾，而 `Op::Claim` 在任一 `LeaseOutcome::Granted`（含强制抢占与过期重领）时调用 `Turns::revokeWorkspace` 立即触发旧持有端回合的 `leaseLost` 令牌，且目标行落盘前经 `Leases::assertWrite` 二次校验租约，确保切工程、离页与他端抢占全程零孤儿写入。

### 6.3 与既有能力的协同

- **`todoPlan`**：`sessionGoal` 管「整段任务何时算完」，`todoPlan` 管「当前步骤清单」，互不替代；续跑轮可以照常维护 `todoPlan`。
- **`routine`**：续跑期间同会话例行任务得到 `EBUSY`/409，按现有规则推迟 60 秒重试，不改调度器。
- **记忆**：续跑轮的正文是宿主模板，续跑轮不挂记忆提取（`OutputHost.extraction` 置空）；Round 0 与主人插话所在的回合照常提取。
- **与 `memorySidecarExtractor` M4b 旁路提取**：M4b 按游标读取 JSONL 当前分支切片（用户原话 + 助手最终正文，≤ 2500 字）。续跑提示在 JSONL 里是普通 `user` 消息，M4b 拼切片时按 `codaGoalRound` 行的 `messageId` 跳过这些宿主续跑提示及续跑轮助手正文（`crates/codaRuntime/src/memory/slice.rs`）。

### 6.4 对外 MCP

`updateGoal` 是只在续跑回合内有意义的会话控制工具，与 `todoPlan` 一样不经对外 `/mcp` 暴露；外部 MCP 客户端也不能建立或继续目标。豁免依据是 `AGENTS.md`「工具化与 MCP」例外②（会话内控制与编排原语），仍须在 `reviewToolCall()` 登记风险类别。

---

## 7. HTTP 接口、流式事件与前端

### 7.1 HTTP 与请求字段

两条管理路由复用 `management/mod.rs` 的 `WorkAction`（`WorkAction::lookup` 只接受父路径为 `/api/agent` 的管理路由），经 `resolveHistory` 做工作区与 Bot 目录授权；`management/input.rs` 对新动作解析 `sessionFile`；`/api/agent/goal` 列入 `routes/guard.rs` 的 `pairedLocalOnly`；两条路由登记进 `packages/contracts/frontendApi.json`。

| 方法与路径 | 说明 | 入参 | 返回 |
| --- | --- | --- | --- |
| `GET /api/agent/goal` | 当前分支目标快照，叠加 `goal.running` 与 `interrupted` 投影 | `directory`、`sessionFile`、可选 `leafId` | `200 { goal, recovery, running }` / `403` / `404` / `409` |
| `POST /api/agent/goal` | 终止目标 | `directory`、`sessionFile`、`goalId`、`revision`、`action: "cancel"` | `200 { goal, recovery, running }` / `409 GOAL_RUNNING` / `409 GOAL_CONFLICT` |
| `POST /api/agent/goal` | 主人核实一项中断操作 | `directory`、`sessionFile`、`action: "resolve"`、`decision` | `200 { goal, recovery, running }` / `409 GOAL_RUNNING` / `409 TOOL_RECOVERY_CONFLICT` / `413 EFBIG` |

顶层 `running` 表示会话仍在运行或收尾，包含普通回合，`goal.running` 仅表示目标续跑循环正在运行。

`goal` 可以为 `null`。`recovery` 是待核实数组，每项含 `sessionId`、`intentId`、`callId`、`revision`、`toolName` 和脱敏 `summary`。前三项绑定原始会话、助手意图行和工具调用。`revision` 是当前叶 ID 字符串，与目标的数字版本分开使用。运行中或查询非当前叶时返回空数组。`GET /api/agent/get` 仅投影目标状态，核实信息只经主人管理路由读取。

`decision` 只接收 `sessionId`、`intentId`、`callId`、`revision`、`outcome`。宿主持有会话占有锁，在合并 pending 后重新核对当前待核实项，用原文件 SHA-256 做 CAS 追加决议。每次成功都刷新版本，双击或使用旧版本返回 `409`。`applied` 表示已生效，后续跳过相同工具、相同参数的重复调用。`notApplied` 表示未生效，允许重新规划并重新走审批。`unknown` 表示仍不确定，继续暂停。若追加这次不确定决议会挤占最终决议所需空间，宿主返回 `413 EFBIG`，保留待核实项。核实操作不发起生成、不消耗段内额度，也不自动恢复。

既有接口的增量（向后兼容）：

- `GET /api/agent/get`（`detailWithActivity`）：增加 `goal: SessionGoalSnapshot | null`；
- `POST /api/bot` 与 `POST /api/agent`（G2 开放）：`TurnInput` 增加可选对象 `goal`（`{action: "start", maxGoalRounds?}` 或 `{action: "resume", goalId, revision, maxGoalRounds?}`）；G2 同时在 `Entry::Work` 开放显式 `stop: true`（须带 `directory` 与 `sessionFile`，校验 `source`、`localOwner` 与租约后触发 `userStopped`），并在入口门禁中对带 `goal` 的配对设备（`Device::Paired`）先于租约校验返回 `403`；`packages/contracts/frontendApi.json` 的 `POST /api/agent` 同步登记 `GOAL_ALREADY_EXISTS`、`GOAL_CONFLICT`、`GOAL_RUNNING`。字段结构在 `parse` 中严格校验，未知键或冲突组合（如 `goal` 与 `stop`/`append`/`resendFrom`/`directTo` 同传）报 `400`。
- 会话列表不带目标字段（不做侧栏角标）。

### 7.2 NDJSON `goalEvent`

续跑循环通过同一条流发送宿主帧：

```json
{
  "type": "goalEvent",
  "event": "created | resumed | roundStarted | paused | completed | blocked | cancelled",
  "goal": { "goalId": "...", "revision": 4, "status": "active", "objective": "...", "segmentRounds": 1, "maxGoalRounds": 8, "segmentRequests": 12, "maxGoalRequests": 128, "pauseReason": null, "running": true }
}
```

前端 `replyStream.ts` 消费该帧更新目标条；帧类型按现有宿主帧（如 `statusReply`）的登记位置同步到前端类型。

整段续跑的流约束（`G-D13`，实现见 §4.1 第 1 条）：

- **只有一个终态帧**：一段续跑无论跑几轮，前端只收到一个 `done`（循环退出时）或一个 `error`（某轮出错即结束）；`replyStream.ts` 读到 `done` 即结束读流的现行逻辑不改。最后一个 `goalEvent`（`paused` / `completed` / `blocked`）先于终态帧发出。
- **续跑轮的 `userMessage` 带 `goalRound`**：前端据此插入分隔条而不是主人气泡，并照常为该轮新开一条助手回复（`createConversationStream` 已按 `replyTo` 切换回复）。
- 每轮 `drive()` 开头的 `session` 与 `stats` 帧会逐轮重复，前端按覆盖式幂等更新处理；新建 Work / Harness 会话首轮续跑先发 `session` 帧再发 `goalEvent`。

### 7.3 前端（服从 `docs/designSystem.md`）

1. **「设为目标」**：输入框工具区的开关，打开后发送前弹确认框（§3.1），可选轮数上限。
2. **目标条 `components/bot/goalStatusBar.vue`**：位于 `messageInput` 上方；仅在当前分支有未终结目标或刚结束的终态时显示。单行：状态点、标签（`目标推进中 · 第 2/8 轮` / `目标已暂停 · 已达轮数上限` / `上次运行已中断` / `目标已完成`）、截断的目标摘要；运行中显示「停止」，暂停时显示「继续」「终止」。点开显示完整目标与暂停、完成或阻断说明（`goalDetailDialog.vue`）。不做目标编辑。Work / Harness 点「停止」发 `stop: true` 后，宿主等本段续跑停稳（已写 `paused`、已注销运行）才返回；前端 1.5 秒内未收到返回先中止流兜底，收到返回后读取 `GET /api/agent/goal` 更新目标条：快照仍为运行中时按有限次数退避重读（停止被拒，或停止落在预检阶段、宿主未等待即返回），已停稳时首次读取即结束；已开始新回合则不再重读。
3. **续跑分隔条**：`messageList.vue` 命中 `message.goalRound` 时显示居中分隔条，不显示为主人气泡。
4. **入口开放**：「设为目标」与目标条在符合条件的会话中默认显示，不设预览开关；没有待核实项时，未带 `goal` 字段的回合沿用单轮流程。前端状态集中在 `components/agent/conversation/useSessionGoal.ts`，确认弹窗为 `components/bot/goalStartDialog.vue`；正在编辑重发消息时不能打开「设为目标」。

---

## 8. 阶段与待验收

- **G1 Coda Bot 单聊**（已合入 `dev`）：`goal/` 领域核心、历史归约与投影、`Execution::run` 续跑循环、`updateGoal` 登记与 `readOnlyTools`、两条 `/api/agent/goal` 路由、前端「设为目标」、目标条与分隔条。
- **G2 Work / Harness / Science 顶层会话**（已合入 `dev`）：`goal`、显式 `stop: true` 与 `updateGoal` 开放给 `Entry::Work { child: false }`（排除 `WorkChild`、群聊与 `Device::Paired`）；门禁与预检在 `desktop/goal.rs`，多轮编排在 `desktop/execution/goal.rs`；独立 `detached` / `leaseLost` 令牌与 `Turns::detachWorkspace` / `Turns::revokeWorkspace` 租约协同（§6.2）。
- **G3 跨平台验收**（待做）：Windows x64、macOS arm64、Linux x64 全链路实机验收，重点核对：
  1. 建目标后自动推进到 `complete`；预算与空转退出原因正确（调用过 `bash`、`write` 或 `edit` 的轮不计空转）；普通消息、重发不触发续跑；重发切分支后已终止的目标不复活；压缩后模型仍知道目标；
  2. 停止、断页（Bot 后台继续、Work 暂停）、运行中终止返回 409、重启后显示「已中断」并能继续；崩溃后发普通消息仍显示「已中断」；
  3. 多轮续跑全程前端只收到一个 `done`（出错时一个 `error`）；续跑提示显示为分隔条；中途刷新不重复、不把上一轮标为运行中；
  4. 切工程、他端抢占租约、切出页面均暂停且零孤儿写入；手动停止写 `userStopped`、离页写 `pageDetached`；`WorkChild` 拿不到 `updateGoal`；配对设备 403；同账号接力只用账号模型；段内污点继承；与 `todoPlan` / `routine` 并发；
  5. 没有待核实项且不会移除已生效决议时，未带 `goal` 的单轮回合、插话、重发与例行任务的帧序列与刷新行为不变。

## 9. 明确不做

| 能力 | 理由 |
| --- | --- |
| 修改 `codacli` 内核支持目标循环 | 目标生命周期属于宿主策略层 |
| 只加「继续」按钮并放宽单轮 `maxRequests` | 解决不了「做完一步就总结、自然停下」的早停问题 |
| 模型可调用的建目标、查目标、改目标、继续目标工具 | 建目标与续跑必须由主人显式触发；当前目标已经在上下文里 |
| 应用启动后自动恢复续跑 | 未经主人确认的自动调用有失控计费与副作用风险 |
| 目标编辑（改描述、改上限） | 需要时终止后新建，继续时可另选轮数 |
| 对外 MCP 查询或控制目标 | `updateGoal` 属会话内控制原语，按 §6.4 统一条文豁免 |
| 群聊、子代理的目标续跑 | 见 §6.1 |
| 另建数据库或写入 `bots.json` | 会破坏 C3 分支一致性，也无法在 Bot 与 Work 间复用 |

---

## 10. 已知限制

- Bot 轮间窗口插话返回现有 409，前端不自动重试（§4.4）。
- `memory` 与 `appOperation` 的只读动作按非只读计，只会推迟空转熔断（§4.2）。
