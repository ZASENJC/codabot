# Coda Bot / Harness 持久化会话目标（Session Goal）与自动续跑立项设计

> 状态（2026-12-06）：**G0 立项设计草案（规划中 · 评审结论：需较大修改，待按 §10 修订）**。本提交按 [`CONTRIBUTING.md`](../CONTRIBUTING.md)「立项分支」规则仅包含立项设计文档与索引条目，尚未进入源码实现、构建验证或实机验收。
> 权威边界：全仓通用红线与命名规范服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、C1–C4 跨语言契约、写队列与工具登记服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，Coda Bot 对话回合、权限审查与例行任务基线服从 [`docs/botMode.md`](./botMode.md)，上下文压缩与记忆链路服从 [`docs/memoryAndContext.md`](./memoryAndContext.md) 与 [`docs/tieredMemoryDesign.md`](./tieredMemoryDesign.md)，前端视觉与交互服从 [`docs/designSystem.md`](./designSystem.md)。本文档是 **持久化会话目标（`sessionGoal`）状态机、自动续跑引擎、来源门控、C3 存储与人机控制面** 的唯一立项设计文档。

---

## 1. 产品定位与立项决策

### 1.1 目标场景与既有能力边界

当用户向 Coda Bot 或 Coda Harness 下达一个需要跨多阶段推进、反复验证与修补的长期目标（例如「把整个模块迁完、全部类型检查通过并同步文档」「持续调研十份公开资料并整理成结构化报告」）时，现有机制存在结构性空白：

| 机制 | 现行实现 | 适用场景 | 无法覆盖的缺口 |
| --- | --- | --- | --- |
| **回合内规划（`todoPlan`）** | `crates/codaRuntime/src/registry/collab/manage.rs` + `apps/desktop/web/src/components/bot/botTodoCard.vue` | 单次用户回合内展示步骤清单与进度 | 模型一旦输出阶段性文字回复（或触及单轮 `DriverConfig.maxRequests = 64` 上限），回合立即终止，无法自动推进剩余阶段 |
| **例行任务（`routine`）** | `crates/codaRuntime/src/routes/bot/scheduler.rs`（`BotScheduler`）+ `bots.json` | 按自然时间触发（`daily` / `once` / `interval`）的周期提醒与监控 | 面向时钟调度而非单次长任务连续推进；仅限 Bot、不覆盖 Work/Harness，且无目标完成/阻断闭环 |
| **持久化会话目标（`sessionGoal`，本立项）** | `crates/codaRuntime/src/goal/`（规划中）+ C3 v2 历史自定义条目 | 同一会话分支内绑定**一个持久化长期目标**，由 Rust 宿主驱动连续自动续跑轮次直至验证完成、真实阻断、达到轮次上限或由主人暂停/接管 | 填补「单轮过短易早停」与「定时调度非连续」之间的空档，且严守来源权限与熔断护栏 |

核心价值：

1. **目标不随单轮结束或压缩丢失**：目标状态直接以 C3 v2 自定义行持久化在当前会话分支，跨自动压缩保留在动态运行时上下文（`codaRuntimeContext`）中，同时完全不破坏静态系统提示词的提示缓存前缀。
2. **宿主权威驱动与硬门控**：自动续跑循环与来源权威完全在 Rust 宿主（`crates/codaRuntime`）执行，严格区分「主人直接顶层请求（`DirectHuman`）」与「宿主自动续跑（`AutoContinuation`）」，杜绝模型擅自改目标、抬高轮数上限、无限套娃或首轮敷衍报阻断。
3. **人机随时可停可改、防失控计费**：单目标不变式、乐观锁 `revision` CAS、轮次上限、连续空转熔断、污点跨轮继承、断页与重启安全暂停，确保每一轮续跑都可见、可控、可中断。

### 1.2 关键立项决策（`G-D1`～`G-D14`）

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| `G-D1` | 内核零侵入边界 | **100% 在本仓库 Rust 宿主与前端实现，不修改 `codacli`（`NoHumanCode`）内核及 C3 线协议**；每轮自动续跑复用现有 `Driver`、`codaKernel::EmbeddedEngine`、`autoCompact`、`Steering` 与 `TurnApproval`，在 `Execution::run` 层完成多轮编排 | §2.1、§4.1 |
| `G-D2` | 单一权威服务与小驼峰工具面 | 由 `crates/codaRuntime/src/goal/` 提供唯一权威 `GoalService`；会话内以 `Source::Host` 暴露三个小驼峰宿主工具 **`createGoal`、`getGoal`、`updateGoal`**（不走 `packages/tools/*`）；对外 `/mcp` 复用同一 `GoalService` 暴露受控查询与停止能力（`getSessionGoal`、`manageSessionGoal`），遵守 `AGENTS.md`「一份实现，多处对接」 | §2.2、§3.1、§6.4 |
| `G-D3` | 单目标不变式与乐观锁 CAS | 同一会话分支同一时刻**最多存在 1 个未终结目标**（`active` 或 `paused`），已有未终结目标时 `createGoal` 报 `GOAL_ALREADY_EXISTS`；目标每次变更单调递增正整数 `revision`，`updateGoal` 与 HTTP 修改接口必须携带准确 `goalId` 与 `revision`，失配返回 `409 GOAL_CONFLICT` | §3.2、§3.3 |
| `G-D4` | 不可伪造的 `TurnOrigin` 来源门控 | 宿主在 Rust 内存构造不可反序列化的 `TurnOrigin`（`DirectHuman` / `AutoContinuation` / `NonInteractive`），HTTP 正文与工具参数绝不可传入。`createGoal` 与 `updateGoal(edit/pause/resume/cancel)` **仅限 `DirectHuman`**；`AutoContinuation` 只允许 `getGoal`、`updateGoal(complete)` 与满足最小轮次后的 `updateGoal(blocked)` | §3.1、§5.1 |
| `G-D5` | 最小阻断轮次门槛 | 引入 `minRoundsBeforeBlock`（默认 `2` 轮自动续跑）；在已完成的自动续跑轮次达到该门槛前，`AutoContinuation` 下调用 `updateGoal(action="blocked")` 被宿主硬拒绝（`GOAL_BLOCKED_TOO_EARLY`），倒逼模型先跨轮尝试替代方案或排障；`DirectHuman` 回合不受此限 | §3.2、§4.2 |
| `G-D6` | C3 v2 分支原生持久化 | 目标变更以只追加 C3 v2 `custom` 行（`customType: "codaSessionGoal"`）写入会话 `.jsonl`，每轮续跑用户条目关联 `customType: "codaGoalRound"` 标注；不另建外置数据库或写入 `bots.json`，天然与 `resendFrom` 切分支、消息删除、会话重命名/归档/删除保持原子一致 | §3.4 |
| `G-D7` | 续跑提示注入与缓存前缀保护 | 目标当前快照注入到动态 `codaRuntimeContext`（`<system-reminder>`）中，**绝不写入静态系统提示词**，保持 `packages/bot` 的前缀缓存设计，同时确保任意次数 `autoCompact` 之后模型仍准确掌握 `goalId`、`revision`、`objective` 与剩余轮次 | §3.4、§4.3 |
| `G-D8` | 轮次上限与五道熔断护栏 | 缺省自动续跑上限 `defaultMaxGoalRounds = 8`，单目标可调硬顶 `hardMaxGoalRounds = 30`；同步设置连续空转熔断（`maxConsecutiveNoOpRounds = 2`）、连续可重试错误熔断（`maxConsecutiveTransientErrors = 2`）、单次连续运行时长软上限（默认 `60` 分钟）与致命/拒权立即暂停，杜绝无限循环与失控计费 | §4.2、§4.4 |
| `G-D9` | 权限审查、污点继承与 `ownerWords` 隔离 | 每轮续跑独立创建全新 `TurnApproval`（不继承上一轮「本轮都允许」缓存）；`AutoContinuation` 的宿主续跑提示词**绝不写入 `ownerWords`**，也不沿用首轮旧 `ownerWords` 作为后续高风险操作的隐式原话放行；若某轮触发回合污点（`tainted = true`），**污点跨后续连续自动续跑轮次持久继承**，直至新的 `DirectHuman` 回合开始；污点回合内 `createGoal` 必须经主人授权，防止提示注入种下持久化目标 | §5.2、§5.3 |
| `G-D10` | 断页、停止与应用重启语义 | **Bot 单聊**断页沿用 `AGENTS.md`「页面断开后继续运行，只有主人点停止才中止」规则（持有 `BackgroundActivityGuard`，但后台无页面遇到须授权卡或模型选择卡时优雅自动暂停 `approvalRequired`）；**Work / Harness / Science** 沿用 `TurnSignals::detach(Entry::Work)` 断页立即中止，并将目标安全转入 `paused`（`pauseReason: "pageDetached"`）；主人点停止一律转 `paused`（`userStopped`）；**应用重启后绝不静默自动续跑**，仅标为可恢复态等待主人显式点击继续 | §4.5、§6.2 |
| `G-D11` | 多产品与多端边界 | **G1** 覆盖桌面本机与同账号接力的 **Coda Bot 单聊**；**G2** 扩展至 **Coda Work / Coda Harness / Coda for Science** 顶层持久会话（不含 `WorkChild` 子会话）；**群聊主持与成员、子代理（`subAgent` 及后续 `subagentFork`）、例行任务、外部连接器（QQ/邮箱）、本地配对受限设备、Android 独立纯对话、线上 Web** 一律不启用会话目标 | §6.1、§6.2 |
| `G-D12` | 人机交互控制面与流式事件 | 新增目标专属 NDJSON 帧 `goalEvent`（状态变更、轮次推进、暂停原因）与 5 条 HTTP 控制接口 `/api/agent/goal/{get,pause,resume,edit,cancel}`（复用于 Bot 与 Work/Harness，登记进 `pairedLocalOnly` 与 `packages/contracts/frontendApi.json`）；前端在输入框上方展示单行紧凑目标条（`goalStatusBar.vue`），可展开查看完整目标、编辑上限、一键暂停/继续/终止 | §7.1、§7.2 |
| `G-D13` | 与 `todoPlan` / `routine` / 记忆解耦协同 | `sessionGoal` 管「跨轮目标与续跑驱动」，`todoPlan` 管「细粒度步骤勾选」，两者互补不替代；`sessionGoal` 运行期持有 `Turns` 会话租约，到期 `routine` 自然走 `BotScheduler` 既有 `EBUSY` 60 秒延迟重试；记忆提取预过滤跳过 `codaGoalRound` 宿主模板文本，防止污染长期记忆 | §6.3 |
| `G-D14` | 预览开关与三阶段分批合入 | 未完成 Windows / macOS 实机验收前，前端入口与 `createGoal` 工具暴露受预览开关门控（前端 `localStorage.codaSessionGoalPreview === "1"`，发回合时经 `TurnInput` 非特权布尔标志 `sessionGoalPreview` 告知宿主，宿主在 `profile.restricted() \|\| !profile.sender().owner` 时一律忽略；默认关闭，对现行回合行为零影响）；按 **G1（Bot 核心引擎与 UI）→ G2（Work/Harness/Science + MCP）→ G3（跨平台验收与去开关）** 分阶段以 merge commit 合入 `dev` | §7.3、§8 |

### 1.3 源码对照评审依据（G0 自审）

| 核查发现 | 源码依据 | 设计约束与落点 |
| --- | --- | --- |
| `Driver::operation` 是严格一次性单轮执行器（`started: AtomicBool` 禁止复用，固定 `maxRequests: NonZeroU16::new(64)`） | `crates/codaRuntime/src/driver/mod.rs:231-234`、`desktop/execution.rs:660` | 不改 `Driver` 或 `codaKernel`；在 `Execution::run` 持有同一会话租约的循环内，每轮创建新 `Driver` 与新 `TurnApproval`（`G-D1`、§4.1） |
| `Execution` 的 `sink`、`inherited` 为 `OnceLock`，而 `handles`、`pages` 每轮在 `drive()` 内重设并清理；`drive()` 从 `req` 读取 `resendFrom`、`attachments` 与 `ownerWords` | `crates/codaRuntime/src/desktop/execution.rs:62-67,371-436,493-499,686-702` | 多轮续跑复用同一个 `(tx, rx)` 通道（每轮传入 `tx.clone()`），但 `TurnOrigin` 与 `inheritedTainted` 必须作为每轮显式参数传入 `drive()`，续跑轮不复用 Round 0 的 `resendFrom` / `attachments` / `ownerWords`（`G-D4`、`G-D9`、§4.1） |
| `TurnSignals::detach(Entry::Work)` 断页立即调用 `self.stop()`，而 `Entry::Bot` 仅取消 `pageReleased` 保持后台运行 | `crates/codaRuntime/src/turn/mod.rs:101-106` | 区分 Bot 后台续跑与 Work/Harness 断页安全自动暂停，不破坏 Work 页面桥与工程租约语义（`G-D10`、§4.5） |
| `codaRuntimeContext` 仅在 `compaction` 之后重新比对注入，且不改写静态系统提示词 | `crates/codaRuntime/src/desktop/execution.rs:606-627`、`packages/bot/src/index.ts:1689-1690` | 将目标快照拼入 `sections`（`codaRuntimeContext`），天然抗 `autoCompact` 且保住提示缓存（`G-D7`、§3.4） |
| `codaKernel` 每轮 `Driver::run(opts)` 必须以一条 `user` 输入启动，既有 `routine` / `relay` 用伴随 `custom` 行（`codaRelay`）标记系统来源并在投影层禁编辑、禁入输入历史 | `crates/codaRuntime/src/delegation/background.rs:90-94`、`history/work/messages.rs:195-265` | 自动续跑轮沿用同一模式：以伴随 `codaGoalRound` 行关联 `messageId`，前端渲染为紧凑续跑分隔条，不伪装成真人气泡，也不进入输入框上方向键历史（`G-D6`、§3.4） |
| `Profile` 明确规定「没有反序列化入口，不能从页面参数恢复权限」；`TurnInput::parse` 严格白名单过滤 HTTP 字段 | `crates/codaRuntime/src/profile.rs:1-2`、`turn/input.rs:38-60` | `TurnOrigin` 仅由宿主在 `Execution::run` 内存构造，绝不经 HTTP JSON 或工具参数反序列化（`G-D4`、§5.1） |
| `reviewTaintedTurn` 在 `autoTools` 与 `mode === "full"` 之前判定；`TurnApproval` 的 `tainted` 目前仅活在单轮内 | `packages/bot/src/index.ts:1642-1647`、`crates/codaRuntime/src/approval/mod.rs:157-158` | 跨自动续跑轮次显式继承 `tainted` 状态，`createGoal` 不纳入 `isTaintSafe`，防提示注入借目标持久化绕过污点护栏（`G-D9`、§5.2） |
| `ToolCatalog` 保留工具名由 `hostReserved()` 统一锁定，且同步需在 `plugins/installer.rs` 保留名表、`packages/bot/src/index.ts` 与 `botToolLabels.ts` 登记 | `crates/codaRuntime/src/tools.rs:148-199`、`plugins/installer.rs:520-545`、`apps/desktop/web/src/components/bot/botToolLabels.ts` | 将 `createGoal`、`getGoal`、`updateGoal` 纳入 `hostReserved`、插件保留名、`reviewToolCall()` 与前端工具标签全套登记点（§5.3、§7.3） |
| `Turns` 入口单会话同一时刻只允许一个 `Slot::New(Lease)`；`BotScheduler` 遇到 `EBUSY`/409 自动恢复记录并延后 60 秒重试 | `crates/codaRuntime/src/turn/mod.rs:406-438`、`routes/bot/scheduler.rs:8,42` | 续跑期间持续占用 `Slot::New(Lease)`，天然与 `routine` 定时调度、并发消息发送与会话删除互斥，零竞态（`G-D13`、§4.1） |
| `routes/guard.rs` 的 `pairedLocalOnly` 控制配对设备禁访列表；`/api/agent/*` 管理路由挂在 `management/mod.rs` 的 `WorkAction` | `crates/codaRuntime/src/routes/guard.rs:37-86`、`management/mod.rs:20-55` | 新增 `/api/agent/goal/*` 统一走 `WorkAction` / `ManagementHost` 的工作区与会话授权解析，并把 `/api/agent/goal` 列入 `pairedLocalOnly`（`G-D12`、§7.1） |

---

## 2. 总体架构与模块边界

### 2.1 总体架构

```mermaid
flowchart TB
  subgraph frontend["前端（apps/desktop/web · packages/harness · packages/workbench）"]
    bar["goalStatusBar.vue<br/>输入框上方目标状态条 · 暂停/继续/编辑/终止"]
    divider["messageList.vue<br/>codaGoalRound 续跑轮次分隔条"]
    stream["replyStream.ts<br/>消费 goalEvent 帧 + 调用 /api/agent/goal/*"]
  end

  subgraph runtime["crates/codaRuntime（单 Rust 宿主权威）"]
    mgmt["management/mod.rs（WorkAction）<br/>/api/agent/goal/{get,pause,resume,edit,cancel}<br/>guard::devicePolicy + pairedLocalOnly"]
    exec["desktop/execution.rs（Execution::run）<br/>持有 Turns Lease · 驱动多轮续跑循环"]
    goalMod["src/goal/（新增唯一权威模块）<br/>GoalService · GoalState · GoalRunner · 熔断器"]
    tools["Source::Host 工具：createGoal / getGoal / updateGoal<br/>+ MCP 投影：getSessionGoal / manageSessionGoal"]
    approval["approval/mod.rs + PolicyWorker（packages/bot）<br/>每轮独立 TurnApproval · 跨轮污点继承 · 禁伪造 ownerWords"]
  end

  subgraph storage["C3 v2 持久化与内核（零内核源码改动）"]
    history["history/work/（WorkHistory + SessionStore CAS）<br/>customType: codaSessionGoal / codaGoalRound"]
    kernel["crates/codaKernel（coda::EmbeddedEngine）<br/>单轮 Driver · autoCompact · Steering"]
  end

  bar -->|"HTTP JSON"| mgmt
  stream <-->|"NDJSON 流（含 goalEvent）"| exec
  mgmt --> goalMod
  exec --> goalMod
  exec --> kernel
  exec --> approval
  tools --> goalMod
  goalMod <-->|"SessionStore Owner Lock + SHA-256 CAS"| history
  kernel <--> history
  history -->|"detailWithActivity().goal & messages"| divider
```

### 2.2 新增与改动模块职责清单

| 层级 | 模块路径 | 职责与边界 | 阶段 |
| --- | --- | --- | --- |
| **Rust 领域核心** | `crates/codaRuntime/src/goal/{mod.rs, state.rs, service.rs, runner.rs, tools.rs}` | 纯 Rust 状态机、C3 行编解码、`GoalService`（单一读写/CAS 权威）、`GoalRunner`（续跑决策与熔断）、三个宿主工具描述符与执行器 | G1 |
| **回合与上下文接线** | `crates/codaRuntime/src/desktop/{execution.rs, catalog.rs, mod.rs}`、`turn/mod.rs`、`profile.rs` | `TurnOrigin` 传递、`Execution::run` 续跑循环、`codaRuntimeContext` 注入目标快照、跨轮污点传递、断页与取消收口 | G1 / G2 |
| **历史投影与删除** | `crates/codaRuntime/src/history/work/{mod.rs, messages.rs, delete.rs}` | 从当前分支归约最新 `SessionGoalSnapshot`、在 `detailWithActivity` 返回 `goal`、在 `summary` 返回 `goalStatus`、`codaGoalRound` 消息投影与删除联动 | G1 |
| **工具注册与权限策略** | `crates/codaRuntime/src/tools.rs`、`plugins/installer.rs`、`packages/bot/src/index.ts` | `hostReserved` 保留名、`hostVisible` 入口与预览开关门控、`reviewToolCall()` 登记与 `isTaintSafe` 边界、系统提示词简短行为准则 | G1 / G2 |
| **HTTP 与 MCP 入口** | `crates/codaRuntime/src/management/mod.rs`、`routes/guard.rs`、`mcpServer/`、`packages/contracts/frontendApi.json` | 5 条 `/api/agent/goal/*` 路由、`pairedLocalOnly` 登记、外部 `/mcp` `getSessionGoal`/`manageSessionGoal` 适配、C4 路由清单同步 | G1 / G2 |
| **前端交互与样式** | `apps/desktop/web/src/components/agent/{conversation.vue, conversation/messageList.vue, replyStream.ts, types.ts}`、`components/bot/{goalStatusBar.vue, botToolLabels.ts}`、`packages/harness/` | 目标状态条、编辑/暂停/继续/终止交互、续跑分隔条、`codaSessionGoalPreview` 门控、工具动作中文标签 | G1 / G2 |

---

## 3. 数据模型、工具契约与 C3 持久化

### 3.1 会话内工具契约（`Source::Host`）

全部工具名与参数严格采用小驼峰，并统一由 `crates/codaRuntime/src/goal/tools.rs` 声明和执行。

#### 1. `createGoal`

- **用途**：当主人直接下达需要跨多轮自动推进的长期目标时，为当前会话建立持久化目标；单轮可完成的小任务严禁创建。
- **权限门控**：仅 `TurnOrigin::DirectHuman` 允许调用；`AutoContinuation` 调此工具一律返回错误 `GOAL_ACTION_REQUIRES_DIRECT_HUMAN`。已有未终结目标（`active` / `paused`）时返回 `GOAL_ALREADY_EXISTS`。
- **入参 Schema**（`additionalProperties: false`）：

```json
{
  "type": "object",
  "properties": {
    "objective": {
      "type": "string",
      "minLength": 4,
      "maxLength": 2000,
      "description": "Concrete completion objective and verifiable exit criteria inferred from the direct human request."
    },
    "maxGoalRounds": {
      "type": "integer",
      "minimum": 1,
      "maximum": 30,
      "description": "Optional limit on automatic continuation rounds; defaults to 8, capped at 30."
    }
  },
  "required": ["objective"],
  "additionalProperties": false
}
```

- **返回值**：完整 `SessionGoalSnapshot`（含新生成的 `goalId`、`revision: 1`、`status: "active"`、`maxGoalRounds`、`continuationRounds: 0`、`minRoundsBeforeBlock`）。

#### 2. `getGoal`

- **用途**：读取当前会话分支的最新目标状态（含 `goalId`、`revision`、已跑轮次与上限、上次暂停/阻断原因）；无目标时返回 `{ "goal": null }`。
- **权限门控**：`DirectHuman` 与 `AutoContinuation` 均可调用，只读无副作用。
- **入参 Schema**：`{ "type": "object", "properties": {}, "additionalProperties": false }`。

#### 3. `updateGoal`

- **用途**：基于乐观锁 `revision` 推进或调整当前目标状态。
- **权限门控**：
  - `action` 为 `"edit"`、`"pause"`、`"resume"`、`"cancel"` 时：**仅限 `DirectHuman`**；`AutoContinuation` 下硬拒绝 `GOAL_ACTION_REQUIRES_DIRECT_HUMAN`。
  - `action` 为 `"complete"` 时：`DirectHuman` 与 `AutoContinuation` 均允许，必须提供非空 `summary`（描述已完成结果与验证情况）。
  - `action` 为 `"blocked"` 时：`DirectHuman` 无轮次限制；`AutoContinuation` 下必须满足 `continuationRounds >= minRoundsBeforeBlock`，否则硬拒绝 `GOAL_BLOCKED_TOO_EARLY`（附带当前轮次与要求下限提示）；必须提供非空 `blockedReason`。
- **入参 Schema**（`additionalProperties: false`）：

```json
{
  "type": "object",
  "properties": {
    "goalId": { "type": "string", "minLength": 1, "maxLength": 64 },
    "revision": { "type": "integer", "minimum": 1 },
    "action": {
      "type": "string",
      "enum": ["edit", "pause", "resume", "complete", "blocked", "cancel"]
    },
    "objective": {
      "type": "string",
      "minLength": 4,
      "maxLength": 2000,
      "description": "Valid only with action=edit."
    },
    "maxGoalRounds": {
      "type": "integer",
      "minimum": 1,
      "maximum": 30,
      "description": "Valid only with action=edit."
    },
    "summary": {
      "type": "string",
      "minLength": 4,
      "maxLength": 2000,
      "description": "Required with action=complete: concrete deliverables and verification status."
    },
    "blockedReason": {
      "type": "string",
      "minLength": 4,
      "maxLength": 2000,
      "description": "Required with action=blocked: concrete persistent condition blocking progress."
    }
  },
  "required": ["goalId", "revision", "action"],
  "additionalProperties": false
}
```

- **严格字段交叉校验**：Rust 侧校验不同 `action` 允许的字段组合（例如 `action = "pause"` 时若传入 `objective` 或 `blockedReason` 直接报参数错误），并在 `revision` 与分支当前版本不符时返回 `GOAL_CONFLICT`（附最新 `revision` 供模型重新 `getGoal` 核对）。

### 3.2 状态机与合法迁移

```mermaid
stateDiagram-v2
  [*] --> active : createGoal (仅 DirectHuman)
  active --> active : edit (仅 DirectHuman) / 宿主推进 continuationRounds + 1
  active --> paused : pause (DirectHuman / HTTP) 或宿主熔断/断页/停止/重启
  paused --> active : resume (仅 DirectHuman / HTTP)
  paused --> paused : edit (仅 DirectHuman / HTTP)
  active --> completed : complete (DirectHuman / AutoContinuation)
  paused --> completed : complete (仅 DirectHuman)
  active --> blocked : blocked (DirectHuman 或 AutoContinuation 且 rounds >= minRoundsBeforeBlock)
  paused --> blocked : blocked (仅 DirectHuman)
  active --> cancelled : cancel (仅 DirectHuman / HTTP)
  paused --> cancelled : cancel (仅 DirectHuman / HTTP)
  completed --> [*]
  blocked --> [*]
  cancelled --> [*]
```

终态不可逆：`completed`、`blocked`、`cancelled` 均不可再 `resume` 或 `edit`；若需重新开启新目标，由主人发起新的 `DirectHuman` 请求并调用 `createGoal` 创建新 `goalId`。

### 3.3 核心 Rust 数据结构（`SessionGoalSnapshot`）

```rust
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GoalStatus {
    Active,
    Paused,
    Completed,
    Blocked,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PauseReason {
    UserPaused,
    UserStopped,
    PageDetached,
    HostShutdown,
    AppRestarted,
    MaxRoundsReached,
    DurationLimit,
    NoProgressDetected,
    ConsecutiveErrors,
    ApprovalRequired,
    OwnerDenied,
    LeaseLost,
    TurnError,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionGoalSnapshot {
    pub goalId: String,
    pub revision: u64,
    pub status: GoalStatus,
    pub objective: String,
    pub maxGoalRounds: u16,
    pub minRoundsBeforeBlock: u16,
    pub continuationRounds: u16,
    pub createdAt: String,
    pub updatedAt: String,
    pub pauseReason: Option<PauseReason>,
    pub pauseDetail: Option<String>,
    pub completionSummary: Option<String>,
    pub blockedReason: Option<String>,
    /// 仅在读视图投影时由运行时叠加，不写入磁盘：true 表示当前有活动续跑执行器在运行。
    #[serde(default)]
    pub running: bool,
}
```

### 3.4 C3 v2 原生持久化格式与压缩保活

不修改 `codaKernel` 的 C3 v2 规范，仅新增两种宿主 `custom` 行类型（均与 `codaReasoning`、`codaToolGroups`、`codaRequestReceipt` 同级）：

1. **目标状态快照行（`customType: "codaSessionGoal"`）**：
   - 每次 `createGoal`、`updateGoal`、HTTP 控制修改、宿主轮次递增或自动暂停时，追加一条完整快照行：
     ```json
     {
       "type": "custom",
       "customType": "codaSessionGoal",
       "data": {
         "schemaVersion": 1,
         "event": "created | edited | paused | resumed | roundStarted | completed | blocked | cancelled",
         "actor": "model | ownerUi | hostRunner | mcp",
         "goal": { "...SessionGoalSnapshot（不含运行时 running 字段）..." }
       }
     }
     ```
   - **归约规则**：`WorkHistory::latestGoal(leaf)` 沿当前分支 `branch(leaf)` 从末尾向前找到最后一条合法 `codaSessionGoal` 行即可得到当前分支的精确目标状态（`O(n)` 线性反向扫到即停，不扫全文件其他分支）。
   - **分支与删除一致性**：
     - 用户用 `resendFrom` 从某历史消息重发切分支时，新分支只包含分叉点之前的 `codaSessionGoal` 行，不会被另一分支上的目标状态污染；
     - `history/work/delete.rs` 删除消息区间时，目标行随所属父链一同自然截断，不留孤儿状态。
2. **自动续跑轮次标注行（`customType: "codaGoalRound"`）**：
   - 宿主启动第 `k` 轮自动续跑时，紧随本轮内核生成的 `user` 消息追加标注行（与 `codaRelay` 机制同构）：
     ```json
     {
       "type": "custom",
       "customType": "codaGoalRound",
       "data": {
         "messageId": "<user-entry-id>",
         "goalId": "<uuid>",
         "revision": 3,
         "roundIndex": 2,
         "maxGoalRounds": 8
       }
     }
     ```
   - `history/work/messages.rs` 读取到该关联行时，将对应消息投影为 `goalRound: { goalId, roundIndex, maxGoalRounds }`，前端渲染为紧凑分隔条（`自动续跑 · 第 2/8 轮`），禁止编辑/重发，且不进入输入框历史回填。
3. **动态运行时上下文注入（跨压缩不失忆 + 保住前缀缓存）**：
   - 在 `desktop/execution.rs:601-627` 拼装 `codaRuntimeContext`（`<system-reminder>`）时，若当前分支存在 `active` 或 `paused` 目标，追加一段紧凑的结构化区块：
     ```text
     [Persisted Session Goal]
     goalId: <uuid> | revision: <n> | status: active | continuationRounds: 2/8 | minRoundsBeforeBlock: 2
     objective: <objective>
     Rules: Work directly toward the objective. Call getGoal before mutating if unsure of revision. Call updateGoal(complete) with verified results when done, or updateGoal(blocked) only after persistent blockers (rejected before round 2). Do not fabricate completion.
     ```
   - `codaRuntimeContext` 会在内容变化或 `autoCompact` 发生后自动刷新注入；静态系统提示词仅增加 2 句不随目标变化的通用指引，完全不破坏模型前缀缓存。

---

## 4. 自动续跑引擎与熔断机制

### 4.1 `Execution::run` 多轮编排流程

`Turns::handle` 在进入 `Slot::New(Lease)` 后调用 `Execution::run`。本次改造将原本的单次 `drive()` 调用升级为受 `GoalRunner` 控制的有限循环（无活动目标时仅执行 1 轮即退出，对既有对话零额外开销）：

```mermaid
sequenceDiagram
  participant User as 主人 / UI
  participant Turns as Turns (Slot Lease)
  participant Exec as Execution::run
  participant Goal as GoalRunner / GoalService
  participant Driver as Driver (codaKernel)

  User->>Turns: POST /api/bot 或 /api/agent (DirectHuman)
  Turns->>Exec: 持有唯一会话租约进入 run()
  Exec->>Driver: Round 0 (TurnOrigin::DirectHuman)
  Note over Driver: 模型调用 createGoal() 写入 codaSessionGoal (rev=1, active)
  Driver-->>Exec: Round 0 结束，返回最新 History

  loop 当分支最新目标为 active 且未触发熔断
    Exec->>Goal: evaluateAfterRound(history, roundOutcome, signals, metrics)
    alt 取消 / 断页(Work) / 致命错 / 达到上限 / 连续空转 / 缺授权
      Goal->>Exec: 写 codaSessionGoal(paused, pauseReason) + 发 goalEvent
      Exec-->>Turns: 退出循环，结束回合流
    else 允许续跑第 k 轮
      Exec->>Exec: 1.5s 可取消冷却 + 复核 bindModel() + 复核 workspace Lease
      Exec->>Goal: 写 codaSessionGoal(roundStarted, round=k) + 发 goalEvent
      Exec->>Driver: Round k (TurnOrigin::AutoContinuation, 新 TurnApproval, 继承 tainted)
      Note over Driver: 写 codaGoalRound 关联续跑提示；正常触发 autoCompact
      Driver-->>Exec: Round k 结束，返回最新 History
    end
  end

  Exec-->>Turns: 释放 Lease，写终态 done 帧
```

关键工程细节：

1. **同一流、同一租约**：整个自动续跑序列在同一个 `Turns` 持久回合租约内运行，前端无需重连即可持续收到 `goalEvent`、工具帧、分段回复与每轮 `stats` 更新；同时天然阻断并发请求与到期 `routine` 写入冲突。
2. **每轮独立 `Driver` 与 `TurnApproval`**：每轮续跑重新执行 `Driver::open`、`catalog::open`（但 `TurnOrigin` 变为 `AutoContinuation`）与 `bindModel()`。因此：
   - 单轮 `maxRequests = 64` 自然重置，避免超长任务撞单轮天花板；
   - `autoCompact` 按既定阈值自动工作；
   - 主人在续跑中途切换权限模式（`auto` ↔ `ask` ↔ `full`）或修改设置立即生效；
   - 账号令牌刷新、余额检查、离线自定义供应商撤销或工作区租约被他端抢占都会在轮间被立刻捕获。
3. **单轮撞 `maxRequests` 特殊处理**：当单轮在 `Driver` 内触及 `maxRequests = 64` 请求上限而结束时（G1 实现时核对 `codaKernel` 实际返回的限次错误码并精确匹配，不在未核实前猜测码名），若分支存在 `active` 目标且剩余续跑配额充足，`GoalRunner` 将其视为**正常续跑边界**而非致命故障，平滑进入下一轮继续推进（并记入轮次计数）。
4. **首轮 `resendFrom` 收尾**：若 Round 0 带 `resendFrom`，在进入任何自动续跑之前先完成 `history.finishResend(...)`，保证后续续跑轮全部锚定在已提交的新分支上。
5. **续跑期间的主人插话（`Steering`）**：
   - 在 `Entry::Bot` 中，如果主人在自动续跑第 `k` 轮进行中发送了普通消息，沿用 `Turns::append` 经 `Steering` 实时注入当前活动 `Driver`（并标记 `humanIntervenedInRound = true`，清空连续空转计数），让模型立即响应主人纠偏；
   - 如果主人发送 `stop: true` 或点击 UI 停止按钮，立即取消 `signals.cancelled`，当前轮优雅收尾后将目标落盘为 `paused`（`pauseReason: "userStopped"`），**绝不**开启下一轮。

### 4.2 轮次配额与五道熔断护栏

| 护栏 | 缺省值 | 判定条件 | 触发后动作 |
| --- | --- | --- | --- |
| **续跑轮次上限** | 默认 `8` 轮，单目标可调硬顶 `30` 轮 | `continuationRounds >= goal.maxGoalRounds` | 落盘 `paused`（`maxRoundsReached`），发 `goalEvent` 与 `codaNotice` 提醒主人审阅后一键续跑 |
| **最小阻断轮次门槛** | `minRoundsBeforeBlock = 2` | `AutoContinuation` 下调用 `updateGoal(blocked)` 且 `continuationRounds < 2` | 拒绝该工具调用并返回 `GOAL_BLOCKED_TOO_EARLY`，要求模型继续排查或验证替代路径 |
| **连续空转熔断** | `maxConsecutiveNoOpRounds = 2` | 连续 2 轮自动续跑既未调用任何非 `getGoal` 有效工具、又未把目标转为 `completed`/`blocked` | 落盘 `paused`（`noProgressDetected`），防止模型反复输出礼貌结语空烧 Token |
| **连续可重试错误熔断** | `maxConsecutiveTransientErrors = 2`（退避 `5s` → `15s`） | 网络抖动 / 上游 5xx / 429 连续失败达到 2 轮 | 落盘 `paused`（`consecutiveErrors`），记录脱敏错误摘要 |
| **单次连续时长软上限** | `60` 分钟（按单次 `Execution::run` 计时，主人点「继续」后重置计时） | 本次连续运行墙钟超过 60 分钟且轮次结束 | 落盘 `paused`（`durationLimit`），保留全部进度等待主人确认后继续 |

**立即暂停不重试的终结条件**：鉴权失效（401）、余额不足（402）、模型授权变更（`MODEL_GRANT_CHANGED`）、工作区租约丢失（`leaseLost`）、主人明确拒绝授权卡（`ToolStopped` / 拒权）、无页面可弹授权卡（`approvalRequired`）、主人点停止（`userStopped`）、应用停服（`hostShutdown`）。

### 4.3 宿主自动续跑提示词模板

每轮 `AutoContinuation` 由 Rust 侧 `goal::runner::buildContinuationPrompt` 生成确定性英文短提示（不暴露敏感路径或系统机密，保持极低 Token 开销）：

```text
[Automatic Goal Continuation · Round {k}/{max}]
Continue working on the persisted session goal ({goalId}, revision {rev}):
{objective}

Requirements:
- Inspect actual workspace/tool state and continue from where the previous round left off; do not repeat finished work.
- When all completion criteria are verified, call updateGoal(goalId, revision, action="complete", summary="...").
- If a real persistent blocker prevents progress (and at least {minRoundsBeforeBlock} continuation rounds have run), call updateGoal(goalId, revision, action="blocked", blockedReason="...").
- Do not ask the user open-ended "would you like me to continue?" questions while the goal is active unless explicit human confirmation or missing information is genuinely required.
```

### 4.4 HTTP「继续（Resume）」触发续跑流程

当目标处于 `paused`（或应用重启后处于待恢复态）时，主人在 UI 点击「继续目标」：

1. 前端调用 `POST /api/agent/goal/resume`（携带 `directory` / `sessionFile` / `goalId` / `revision`），Rust 侧校验来源非受限配对设备、核对 `revision` CAS，将目标写回 `active`（`revision + 1`，清空 `pauseReason`）。
2. 若当前会话空闲，前端随后以常规流式端点（`POST /api/bot` 或 `POST /api/agent`）发起一条显式恢复请求（新增受控标志 `resumeGoal: true`，仅在分支确实存在 `active` 目标时被 `Execution::run` 接受，直接跳过 Round 0 聊天输入、以续跑模式重新拉起下一轮），保证与现有 NDJSON 订阅管线、模型绑定与前端状态机 100% 复用。

### 4.5 断页、停止与应用重启行为矩阵

| 场景 | Coda Bot 单聊（`Entry::Bot`） | Work / Harness / Science（`Entry::Work`） |
| --- | --- | --- |
| **页面切换或关闭标签** | 沿用现行规则：持有 `BackgroundActivityGuard` 在后台继续当前轮与后续续跑；若某步需要主人弹卡授权或选模型而无活跃页面，则安全暂停并记录 `approvalRequired` | 沿用 `TurnSignals::detach(Entry::Work)`：立即中止当前轮，将目标落盘 `paused`（`pageDetached`），切回页面后可一键续跑 |
| **主人点「停止」** | 中止当前轮，目标落盘 `paused`（`userStopped`），不再启动下一轮 | 同左 |
| **宿主正常停服（退出应用）** | `Turns::shutdown` 触发取消，收尾后将活动目标落盘 `paused`（`hostShutdown`） | 同左 |
| **宿主异常崩溃后重启** | 启动时**绝不自动后台续跑**；读入历史时发现末态为 `active` 但 `DesktopHost::runs` 无对应活动执行器，投影层显示「上次运行已中断（可恢复）」，由主人显式点击「继续」或「终止」 | 同左 |

---

## 5. 安全边界与权限审查设计

### 5.1 不可伪造的 `TurnOrigin`

在 `crates/codaRuntime/src/goal/mod.rs` 定义：

```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnOrigin {
    /// 已验明身份的主人页面或同账号接力发起的顶层人类请求。
    DirectHuman,
    /// 由宿主 GoalRunner 自动拉起的续跑轮次。
    AutoContinuation {
        goalId: String,
        roundIndex: u16,
    },
    /// 例行任务、bot 转达、群聊主持/成员、外部连接器、子代理、配对受限设备、单次临时会话、外部 MCP。
    NonInteractive,
}
```

硬红线：

1. `TurnOrigin` **不实现 `Deserialize`**，只能由 `Execution::run` 根据经过认证的 `RequestContext` 与 `Profile` 在 Rust 内存中构造。
2. 任何工具参数、HTTP 请求体或模型输出都无法将 `AutoContinuation` 伪造为 `DirectHuman`。
3. `createGoal` 与 `updateGoal(edit | pause | resume | cancel)` 在 `GoalService` 入口第一行强制断言 `matches!(origin, TurnOrigin::DirectHuman)`，不依赖提示词自觉。

### 5.2 自动续跑下的 `TurnApproval`、`ownerWords` 与污点传播

1. **禁止将宿主续跑提示写入 `ownerWords`**：
   - 在 `desktop/execution.rs:493-499`，仅当 `TurnOrigin::DirectHuman` 时把 `request.input.text()` 放入 `ownerWords`；
   - `TurnOrigin::AutoContinuation` 轮次的 `ownerWords` 固定为空列表 `vec![]`（除非该轮内发生了主人实时 `Steering` 插话，且仅该条插话原话作为本轮 `ownerWords`）。因此自动续跑期间绝不会触发「主人原话复核自动放行危险命令」。
2. **禁止跨轮复用「本轮都允许」**：
   - 每轮续跑创建新的 `TurnApproval` 实例，`State.allowed` 清空；若某高风险操作在当前权限模式下需要主人确认，仍按实时 `settings.permissionMode` 逐轮审查。
3. **跨轮污点持久化（防污点清洗攻击）**：
   - 若第 `k` 轮读取了远端 VPS 终端或受污染外部输出（`TurnApproval::isTainted() == true`），`Execution::run` 在该次连续目标运行期内将 `goalTainted = true` 传入第 `k + 1` 轮的 `TurnApproval` 初始状态；
   - 污点状态仅在用户发起新的 `DirectHuman` 回合时清零，杜绝恶意网页或远端终端诱导模型「结束本轮进下一轮来洗掉污点」。
4. **防提示注入种下持久化目标**：
   - 在 `packages/bot/src/index.ts` 的 `reviewTaintedTurn` 中：`getGoal`、`updateGoal(complete)`、`updateGoal(blocked)` 归为污点安全（允许已污染的目标正常查询与自我终止）；**`createGoal` 与 `updateGoal(edit/resume)` 不归入 `isTaintSafe`**，在污点回合中一律强制弹主人授权卡确认。

### 5.3 `packages/bot` 与 `ToolCatalog` 登记规范

按 [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 第 5.3 节全量登记：

| 登记位置 | 登记内容 |
| --- | --- |
| `crates/codaRuntime/src/tools.rs` | `hostReserved` 加入 `"createGoal" | "getGoal" | "updateGoal"`；`hostVisible` 按 `Profile` 与预览开关判定（G1 仅 `BotSeat::Default \| BotSeat::Solo` 的 `BotChannel::Page`；G2 扩展至 `Entry::Work { child: false, .. }`） |
| `crates/codaRuntime/src/plugins/installer.rs` | 内置保留工具名数组同步加入 `createGoal`、`getGoal`、`updateGoal`，防止第三方 v2 `.tool.js` 插件或外部 MCP 抢注 |
| `packages/bot/src/index.ts` | 新增 `goalTools = { create: "createGoal", get: "getGoal", update: "updateGoal" }`；`getGoal`、`updateGoal` 纳入 `autoTools`（`createGoal` 归入「只动会话自身」但在 `tainted` 时受 `reviewTaintedTurn` 拦截，且在 `ask` 模式下按 `reviewStrict` 决定是否确认：建议 `getGoal` 任何模式直放，`createGoal` / `updateGoal` 在 `auto`/`full` 直放、`ask` 模式确认或仅对 `createGoal` 确认——G1 实现时以 `reviewToolCall` 显式分支写清风险类别）；`toolsForSender()` 仅对 `sender.owner === true` 保留 |
| `apps/desktop/web/src/components/bot/botToolLabels.ts` | `createGoal: ["建立", "会话目标"]`、`getGoal: ["查看", "会话目标"]`、`updateGoal: ["更新", "会话目标"]` |

---

## 6. 多产品、多端、周边能力与 MCP 边界

### 6.1 产品与运行形态适用矩阵

| 运行形态 / 场景 | 是否支持 `sessionGoal` | 说明 |
| --- | --- | --- |
| **Coda Bot 单聊（桌面本机）** | ✅ G1 支持 | 覆盖默认 Coda 与自定义单个 Coda；断页后台续跑，无页遇授权安全暂停 |
| **Coda Harness 编程会话（桌面内置模块与独立 App）** | ✅ G2 支持 | 覆盖 `Entry::Work { child: false }`；每轮复核工作区租约，断页安全暂停 |
| **Coda for Work / Coda for Science 持久会话** | ✅ G2 支持 | 同 `Entry::Work { child: false }`，遵守各自工程租约与离开守卫（切换离开自动暂停） |
| **同账号跨端接力（`Device::AccountRelay`）** | ✅ 随 G1/G2 支持 | 仅允许使用账号模型，严禁续跑调用本机离线自定义模型（沿用 `AGENTS.md` 接力边界） |
| **Coda Bot 群聊（主持与成员）** | ❌ G1–G2 不支持 | 群聊多成员并发交接成本放大与部分失败语义复杂，明确延后不纳入本立项 |
| **子代理（`WorkChild` / `subAgent` / 后续 `subagentFork`）** | ❌ 禁止 | 子代理只能向父代理收敛汇报，不得自建持久化目标与独立续跑循环 |
| **例行任务（`routine`）与外部连接器（QQ / 邮箱）** | ❌ 禁止 | 非顶层主人交互通道，固定 `TurnOrigin::NonInteractive` |
| **本地配对受限设备（`Device::Paired`）** | ❌ 禁止 | `/api/agent/goal` 列入 `pairedLocalOnly`，`profile.restricted()` 隐藏全部目标工具 |
| **Android 独立本机（`Platform::Phone`）与线上 Web（`--mode web`）** | ❌ 不支持 | 手机纯对话无本地工具链，线上 Web 无本地持久化工作区；连接电脑接力时复用桌面宿主 |

### 6.2 切换模块与离开守卫协同

- 当 Coda for Work 或 Coda for Science 存在 `active` 续跑目标且用户触发模块关闭/离开守卫（`registerScienceLeaveGuard` / 工作台离开守卫）时，先中止并把目标安全落盘为 `paused`（`pageDetached`），再释放工程租约，避免后台继续写已离场工程。

### 6.3 与既有能力的协同约束

- **与 `todoPlan`**：提示词明确区分——`sessionGoal` 管跨轮推进的终极验收标准，`todoPlan` 管当前展示给主人的细分步骤清单；长任务可先 `createGoal`，再维护 `todoPlan`，最终验证完毕后将 `todoPlan` 全部勾选完成并调用 `updateGoal(complete)`。
- **与 `routine`**：目标续跑期间 `Turns` 持有该会话租约，`BotScheduler` 触发同会话例行任务时收到 `409 EBUSY` 并自动延后 60 秒重试，无需改动调度器核心逻辑。
- **与记忆系统（`MemoryStore` / `MemoryConsolidator` / 规划中的 M4 `SidecarExtractor`）**：记忆提取读取消息切片时，过滤掉带 `codaGoalRound` 标注的宿主续跑模板文本，只保留真实的助手结论、工具结果与主人原话，避免模板指令污染长期记忆。

### 6.4 对外 `/mcp` 一致性（`AGENTS.md`「工具化与 MCP」）

`GoalService` 同时服务会话内宿主工具与对外 `/mcp`（`crates/codaRuntime/src/mcpServer/` + `registry/mcpSource.rs`）：

| 对外 MCP 工具名 | 风险类别 | 能力与边界 |
| --- | --- | --- |
| `getSessionGoal` | 只读 | 按已授权工作区与会话文件查询当前分支的 `SessionGoalSnapshot`（遵循既有 `/mcp` Bearer 凭证、Host/Origin 与工作区边界） |
| `manageSessionGoal` | 改工作区 / 需主人授权 | 支持 `action: "pause" | "cancel"`（携带 `goalId` 与 `revision`）以从外部控制面安全叫停运行中或暂停中的目标；**不开放**从外部 MCP 绕过主人直接拉起无人值守自动续跑，避免外部客户端制造失控算力消耗 |

---

## 7. HTTP 接口、流式事件与前端交互

### 7.1 HTTP 控制接口（复用 `management/mod.rs` 的 `WorkAction`）

全部路由复用 `resolveHistory` 的工作区/Bot 目录校验与 `guard::devicePolicy`，并将 `/api/agent/goal` 登记至 `crates/codaRuntime/src/routes/guard.rs` 的 `pairedLocalOnly`，同步写入 `packages/contracts/frontendApi.json`：

| 方法与路径 | 说明 | 核心入参 | 状态码与语义 |
| --- | --- | --- | --- |
| `GET /api/agent/goal/get` | 读取指定会话当前分支目标快照（叠加实时 `running` 与重启中断态） | `directory`, `file`, 可选 `leafId` | `200 { goal }` / `403` / `404` |
| `POST /api/agent/goal/pause` | 主人暂停当前目标（若正有续跑运行，先触发停止再写 `paused`） | `directory`, `file`, `goalId`, `revision` | `200 { goal }` / `409 GOAL_CONFLICT` |
| `POST /api/agent/goal/resume` | 主人恢复暂停目标为 `active`（随后由前端发起续跑流） | `directory`, `file`, `goalId`, `revision` | `200 { goal }` / `409 GOAL_CONFLICT` |
| `PATCH /api/agent/goal/edit` | 主人编辑 `objective` 或 `maxGoalRounds` | `directory`, `file`, `goalId`, `revision`, `objective?`, `maxGoalRounds?` | `200 { goal }` / `400` / `409 GOAL_CONFLICT` |
| `POST /api/agent/goal/cancel` | 主人彻底终止并关闭当前目标 | `directory`, `file`, `goalId`, `revision` | `200 { goal }` / `409 GOAL_CONFLICT` |

既有接口增量字段（向后兼容）：
- `GET /api/agent/get`（`WorkHistory::detailWithActivity`）：新增可选字段 `goal: SessionGoalSnapshot | null`；
- `GET /api/agent/list` 与 `GET /api/bot/list`（`WorkHistory::summary`）：新增可选字段 `goalStatus: "active" | "paused" | null`，供侧边栏/卡牌轻量角标展示；
- `POST /api/bot` 与 `POST /api/agent`（`TurnInput`）：新增可选布尔字段 `resumeGoal?: boolean`（缺省 `false`，仅在分支已有 `active` 目标时以续跑模式拉起下一轮）与过渡期非特权预览开关 `sessionGoalPreview?: boolean`（G3 验收后移除）。

### 7.2 NDJSON 流式事件（`goalEvent`）

在现有对话流（`crates/codaRuntime/src/events/`）新增宿主公开帧 `goalEvent`，由 `EventTracker` 透传、前端 `replyStream.ts` 消费：

```json
{
  "type": "goalEvent",
  "event": "created | edited | roundStarted | paused | resumed | completed | blocked | cancelled",
  "goal": {
    "goalId": "...",
    "revision": 2,
    "status": "active",
    "objective": "...",
    "continuationRounds": 1,
    "maxGoalRounds": 8,
    "minRoundsBeforeBlock": 2,
    "pauseReason": null,
    "running": true
  }
}
```

### 7.3 前端视觉与交互（服从 `docs/designSystem.md`）

1. **目标状态条（`apps/desktop/web/src/components/bot/goalStatusBar.vue`，复用于 `conversation.vue`）**：
   - 仅当当前会话存在 `active` / `paused` / 刚结束的 `completed` / `blocked` 目标时渲染，位于输入框（`messageInput`）正上方、`botProgress` 上方，遵循小驼峰命名与 v2.0 设计 token；
   - **默认折叠单行**：左侧状态脉冲点 + 简明标签（如 `目标推进中 · 第 2/8 轮` / `目标已暂停 · 已达轮次上限` / `目标已阻断`）+ 单行截断目标摘要 + 右侧紧凑动作按钮（运行中显示「暂停」，暂停态显示「继续」「编辑」「终止」）；
   - **点击展开详情**：显示完整 `objective`、已运行轮次、暂停/阻断/完成原因、以及内联编辑表单（修改目标文本与轮次上限 `1–30`）。
2. **消息流续跑分隔条（`messageList.vue`）**：
   - 命中 `message.goalRound` 时渲染轻量居中分隔条（`自动续跑 · 第 k/N 轮`），不展示为普通用户气泡，避免视觉上误以为用户自己发了英文系统提示。
3. **预览开关门控**：
   - 在 `G3` 验收完成前，前端通过 `localStorage.codaSessionGoalPreview === "1"` 显式启用目标状态条，并在发起回合时附带 `TurnInput.sessionGoalPreview = true`；宿主在 `profile.restricted() || !profile.sender().owner` 时一律忽略该标志，默认完全隐藏，零视觉与行为回归（G3 验收通过后移除该开关与 `TurnInput.sessionGoalPreview`）。

---

## 8. 分阶段实施、验证与合入路线

遵循 [`CONTRIBUTING.md`](../CONTRIBUTING.md)「立项分支」规则，每一阶段均在同步最新 `dev` 并完成对应验证后以 **merge commit**（标题 `merge(sessionGoal): …`）合入 `dev`，不推进版本号：

### 阶段 G1：核心状态机、C3 持久化与 Bot 单聊自动续跑（MVP）

- **范围**：
  - 新建 `crates/codaRuntime/src/goal/{mod.rs, state.rs, service.rs, runner.rs, tools.rs}`；
  - 扩展 `history/work/{mod.rs, messages.rs, delete.rs}` 支持 `codaSessionGoal` / `codaGoalRound` 归约与投影；
  - 扩展 `desktop/execution.rs`、`tools.rs`、`plugins/installer.rs`、`approval/mod.rs`、`packages/bot/src/index.ts`（`TurnOrigin`、`Execution::run` 续跑循环、五道熔断、污点跨轮继承、`ownerWords` 隔离、工具登记）；
  - 新增 5 条 `/api/agent/goal/*` 路由（`management/mod.rs`、`routes/guard.rs`、`packages/contracts/frontendApi.json`）；
  - 前端新增 `goalStatusBar.vue`、`botToolLabels.ts`、`replyStream.ts` 与 `messageList.vue` 续跑分隔条，由 `codaSessionGoalPreview` 门控。
- **验收要点**：
  1. `cargo check --workspace --locked`、`cargo clippy -p coda-runtime --locked`、`bun run typecheck`、`bun run --cwd packages/contracts validate:inventory` 全部通过；
  2. 本地副本实机验证（按 `AGENTS.md`「本地测试与桌面落地」）：
     - `DirectHuman` 创建目标后自动推进多轮直至 `complete`；
     - `AutoContinuation` 尝试调用 `createGoal` / `updateGoal(edit/pause)` 或在轮次 `< 2` 调用 `updateGoal(blocked)` 均被 Rust 侧稳定拒绝；
     - 跨 `autoCompact` 压缩后模型仍保留目标快照与正确 `revision`；
     - 续跑中途点击停止、刷新页面、断页后台遇授权卡、模拟连续空转均正确落盘对应 `pauseReason`；
     - 重启应用后不自动续跑，点击「继续」能衔接续跑；
     - 同步更新 `docs/botMode.md`、`crates/codaRuntime/readme.md`、`docs/docMap.md`。

### 阶段 G2：Work / Harness / Science 持久会话接入与对外 MCP 同步

- **范围**：
  - 向 `Entry::Work { child: false }`（Work、Harness、Science 顶层持久会话）开放 `createGoal` / `getGoal` / `updateGoal`；
  - 轮间复核 `Leases::assertWrite`，断页（`TurnSignals::detach(Entry::Work)`）与模块离开守卫安全暂停目标；
  - `packages/harness` 与 `apps/desktop/web/src/components/agent/conversation.vue` 接入统一 `goalStatusBar.vue`；
  - `crates/codaRuntime/src/mcpServer/` 暴露 `getSessionGoal` 与 `manageSessionGoal` 并更新 `crates/codaRuntime/src/routes/mcp/skill.md`。
- **验收要点**：
  1. Work / Harness 工程切换、他端抢占租约、切出页面均触发安全自动暂停且不产生孤儿写入；
  2. `WorkChild` 子代理确认拿不到目标工具；
  3. 外部 MCP 查询与暂停目标严格遵守 Bearer 鉴权与工作区边界；
  4. 同账号接力下仅允许账号模型续跑，本地配对受限设备返回 403 且不暴露目标工具。

### 阶段 G3：跨平台实机验收、护栏调优与预览开关收口

- **范围**：
  - 在 Windows x64、macOS arm64、Linux x64 完成全链路实机验收（含单目标上限边界、污点跨轮阻断、与 `todoPlan`/`routine`/记忆提取并发交互）；
  - 移除 `codaSessionGoalPreview` 预览开关，正式默认启用；
  - 更新 `docs/botMode.md`、`docs/docMap.md`、`docs/readme.md` 状态为「已落地」，并删除立项分支 `plan/sessionGoal`。

---

## 9. 明确不做（防范围蔓延清单）

| 能力 | 决策 | 理由 |
| --- | --- | --- |
| 修改 `codacli`（`NoHumanCode`）内核支持目标循环 | **不做** | 目标生命周期与续跑编排属于宿主策略层，保持内核单一职责并避免双仓强耦合 |
| 应用启动时静默自动恢复并续跑崩溃前 `active` 目标 | **不做** | 重启后未经主人确认自动触发模型与工具调用存在失控计费与意外副作用风险 |
| 群聊多成员级联自动目标续跑 | **不做（G1–G2）** | 多成员并发成本放大与局部失败语义复杂，先在单会话把稳定性与边界打透 |
| 允许自动续跑轮次自主延长 `maxGoalRounds` 或改写 `objective` | **不做** | 预算上限与目标范围必须归属人类授权权威，防止模型目标漂移与无限循环 |
| 另建 SQLite 数据库或把目标塞进 `bots.json` | **不做** | 会破坏 C3 分支树一致性（`resendFrom` / 删除消息），且无法在 Bot 与 Work/Harness 之间同构复用 |

---

## 10. G0 评审结论与待修订项（2026-12-07）

独立只读评审对照 dev `69df553b` 源码的结论：**需较大修改**。问题真实存在（单轮 `maxRequests = 64`、模型输出阶段性文字即结束回合），在 `Execution::run` 复用 `Driver` 循环的思路成立；但下列问题须在 G1 开工前修订本文。

| 级别 | 问题 | 证据 | 修订方向 |
| --- | --- | --- | --- |
| P1 | 目标可被提示注入种下：`createGoal` 由模型调用，§5.3 拟在 auto/full 放行，只靠污点拦截；而污点目前只由 `vps*` 工具置位，网页、浏览器、外部 MCP 结果都不算 | `crates/codaRuntime/src/approval/guard.rs:11-16` | 建立目标必须由主人确认（授权卡或只允许 UI 显式创建），任何模式都不免 |
| P1 | 切分支使目标「复活」并重置轮次：按当前分支归约状态，从建目标之后的历史消息 `resendFrom` 会丢掉后续 `cancelled`/`completed` 行，§4.1 的循环条件随即拉起续跑 | §3.4、§4.1 | 只有显式继续（`resumeGoal`）或本轮刚建目标时才进入续跑；重发与普通消息只跑 1 轮；写明分支上取得的目标强制为 `paused` |
| P1 | 崩溃后「不自动续跑」自相矛盾：磁盘仍为 `active`，主人随后发任意消息都会续跑 | §4.5 | 同上，续跑绑定显式触发 |
| P1 | HTTP 写入与运行中回合的冲突未设计：只写了 pause；edit/cancel/resume 在运行中与轮间窗口的语义缺失 | `crates/codaRuntime/src/management/mod.rs:213-240`、`desktop/execution.rs:699,708-711` | 运行中的写入统一转给活动 `Execution`，或一律 `409`；写明轮间插话语义 |
| P1 | 与 `AGENTS.md`「工具化与 MCP」冲突：G1 无 MCP；G2 另起 `getSessionGoal`/`manageSessionGoal` 属 MCP 专用实现；外部 MCP 无授权卡通道，`manageSessionGoal` 永远被拒 | §6.4 | 按会话内工具（同 `todoPlan`）申请豁免并登记进 `AGENTS.md` 例外，或用同一注册同一名字 |
| P2 | 计费护栏只数轮次，最坏 30 × 64 次请求；60 分钟只在轮末判定 | §4.2 | 增加单目标累计请求或 token 上限 |
| P2 | 快照含每轮都变的 `revision`/`continuationRounds`，`codaRuntimeContext` 正文一变就追加新行，会逐轮堆积 | `desktop/execution.rs:606-627` | 快照只放 `goalId` 与 `objective`，进度写进续跑提示 |
| P2 | 空转判定「调用了非 `getGoal` 的工具」可被任意只读工具绕过 | §4.2 | 按写入或状态变化判定，排除只读工具 |
| P2 | 轮间 `host.runs` 被移除，投影层「active 但无执行器」的崩溃判定会误报、`running` 闪烁 | `desktop/execution.rs:701` | 轮间保留运行登记或增加冷却标记 |
| P2 | `WorkAction::lookup` 要求父路径正好是 `/api/agent`；`TurnInput::parse` 白名单需加 `resumeGoal`/`sessionGoalPreview`，文档未写 | `management/mod.rs:38`、`turn/input.rs:41-58` | 在 §7.1 写明解析与白名单改动 |
| P2 | `minRoundsBeforeBlock` 属提示词博弈，收益低 | `G-D5` | 删除 |

引用核对：§1.3 关于 `codaRuntimeContext`「仅在 compaction 之后重新比对」不对，实际每轮都比对、正文变化即注入；`codaRelay` 投影位于 `history/work/messages.rs:89-94`；删除消息时目标行是否「自然截断」待核实。

建议的 G1 收窄：主人在 UI 建目标并确认后才开始；只保留一个 `updateGoal`，模型只可用 `complete`/`blocked`；停止即暂停；「继续」走常规发送加 `resumeGoal`；砍掉 `createGoal` 工具、`getGoal`、edit 接口与内联编辑、`minRoundsBeforeBlock` 与 durationLimit；5 条 HTTP 接口合并为 get 与 update 两条。另可把「只加继续按钮并在目标模式下放宽单轮 `maxRequests`」作为 G1 之前的对照方案。
