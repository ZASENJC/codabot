# 分叉子代理（Subagent Fork）设计

> 状态：F1 已合入 `dev` 并默认开放，待 Windows / macOS 实机验收；F2（提示缓存共享）与 F3（验收收口）待做。
> 权威边界：全仓通用红线服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、C3 会话契约与工具登记服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，对话回合与权限审查服从 [`docs/botMode.md`](./botMode.md)，上下文压缩服从 [`docs/memoryAndContext.md`](./memoryAndContext.md)。与 [`docs/sessionGoalDesign.md`](./sessionGoalDesign.md)（持久化会话目标）共用回合初始护栏入口 `ApprovalOptions.initialGuard`（`InitialTurnGuard`）。

---

## 1. 定位

### 1.1 背景

`subAgent` 是 Work 入口（含以 `Entry::Work` 运行的 Harness、Science 会话）的委派工具，由 `crates/codaRuntime/src/delegation/` 执行（下文路径未注明者均相对 `crates/codaRuntime/src/`）。设计依赖的既有事实：

- `subAgent` 只对 Work 入口可见，`report` 只对 Work 子会话可见；Coda 对话与对外 `/mcp` 都没有 `subAgent`（`tools.rs` 的 `hostVisible`）。
- 全新子代理不继承主对话历史，父模型须把上下文写进 `task`（上限 24000 字符）；任务项没有 `modelId`、`thinkingLevel`，临时子代理固定用父模型。
- 子会话是全新 `.jsonl`（`history/storage.rs` 的 `createWork`），头部 `parentSession` 指向父文件；子回合以 `Execution::child` 驱动，沿用父 `Resources`，系统提示词与父回合相同；子回合目录按子 Profile 重新计算，`harnessRemote` 对 `Entry::Work { child: true }` 一律不展开。
- 运行中的权威历史由内核持有，宿主经 `NativeHistory::view()` 读带 pending 的快照；宿主追加行（`appendHost`）时重新分配 `id`、`timestamp`，`parentId` 取当前叶子；会话文件上限 128 MiB（超限 `EFBIG`）。
- 会话加载与追加经 `crates/codaKernel/src/session.rs` 的 `Session::push` 逐行校验 `parentId`、`targetId`、`fromId`（`"root"` 除外）与 `firstKeptEntryId`；模型投影（`driver/projection.rs`）从最近一次 `compaction` 回溯到其 `firstKeptEntryId`。
- 自定义行以 `data.messageId`（`codaUserMessage`、`codaAttachments`、`codaRelay`、`codaDirectTalk`）或 `data.sourceMessageId`（`codaStatusReply(Source)`）关联所属 `user` 消息；会话级行（`session_info`、`model_change`、`thinking_level_change`、`codaReasoning`）与 `codaSubAgent` 按分支「末条生效」。
- 回合污点与本机内容指纹在 `TurnApproval` 内部状态里，只随回合存在；模型请求的会话标识来自 `history.id()`，在线网关读 `x-coda-session-id` 自补缓存键，离线 Responses 直连另补 `prompt_cache_key` 与 `x-session-id`（`crates/codaKernel/src/transport.rs`）。

### 1.2 问题

1. **上下文转述有损**：父代理已读过的文件、排查过的分支与用户原话，只能由模型重写进 `task`。转述漏掉关键约束时，子代理会重复探索或做错方向。
2. **重复付费**：子代理从零开始，要重新读一遍父代理读过的内容。
3. **缓存不共享**：子会话用自己的 `history.id()` 作会话标识，即使前缀相同也拿不到父会话的提示缓存。

### 1.3 目标

在 `subAgent` 上新增**分叉模式**：子代理以父会话当前分支的模型可见上下文为起点，独立执行并把结论交回父代理。适合「同一上下文下并行尝试几条路」「把一个已摸清背景的子问题交出去」。

现有的全新模式（`fresh`）保持默认，行为不变。提示缓存共享是附带收益，只在子回合工具列表与父回合一致时成立（`F-D4`），不作为分叉的前提。

### 1.4 不做

- 不改 `codacli` 内核、内核 `ModelRequest` 类型与 C3 线协议，也不改 `Session::push` 的引用校验；快照复制、过滤与引用改写全部在宿主侧完成（`F-D11`），缓存键映射只在本仓库 `crates/codaKernel` 传输适配层做（`F-D7`）。
- 不给 Bot 单聊、群聊、例行任务、外部连接器、Coda 对话、对外 `/mcp` 增加委派能力。
- 不做分叉的分叉，分叉子代理也不能再委派任何子代理；分叉只能由顶层 Work 回合（`Entry::Work { child: false }`）发起（`F-D6`）。
- 不为对齐缓存而在子回合放开任何对子回合关闭的工具（含 `harnessRemote`）。
- 不做分叉结果自动合并回父分支；结果只以工具结果的形式交回。

---

## 2. 关键决策（`F-D1`～`F-D12`）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `F-D1` | 工具形态 | 不新增工具名。`subAgent` 每个任务项新增可选字段 `context: "fresh" \| "fork"`（缺省 `fresh`）；`fork` 与 `team`、`taskId`、`contextId` 互斥，整批校验时拒绝混用 |
| `F-D2` | 快照来源与范围 | 经内核持有的运行中历史（`NativeHistory::view()`，需把只读历史句柄传入 `Delegation`）取父会话当前分支，不读落盘文件；按发起调用的 `toolCallId` 定位发起本次 `subAgent` 的 assistant 消息，快照截至它的父节点（不含该消息，避免未配对的 `tool_use`）。起点：有 `compaction` 时取最近一次 `compaction` 的 `firstKeptEntryId`（与 `driver/projection.rs` 的投影一致），没有时取分支首行 |
| `F-D3` | 子会话格式 | 仍用 `createWork` 新建独立 `.jsonl`（`parentSession` 不变）；`codaSubAgentInfo.data` 增加 `context:"fork"` 与 `forkedFrom:{file,leafId}`。快照行在头部之后按原顺序经 `appendHost` 写入：`id`、`parentId`、`timestamp` 由历史重新分配，逐行追加自然串成单链（区间首行挂在头部末行下，被剔除的行直接跳过、不断链），边写边记旧→新 `id` 映射表；哪些行剔除、哪些引用改写见 `F-D11`。分叉指令不另写 `user` 行，经 `ChildTurn.prompt` 作为子回合首条 `user` 消息（含任务名、任务正文与「完成后直接给出结论」的固定说明） |
| `F-D4` | 模型与工具 | 模型与思考级别固定用父模型，不新增参数。子回合工具目录仍按子 Profile 计算，不为对齐父回合放开任何工具；父回合展开了 `harnessRemote` 等对子回合关闭的工具时，工具列表必然不同，此时不承诺缓存命中 |
| `F-D5` | `report` 与结果 | 分叉子回合不追加 `report` 描述符；结论以子回合最终文本经现有 `run` → `reply.text` 路径交回父代理，结果结构与 `fresh` 相同 |
| `F-D6` | 深度限制（禁嵌套委派） | `context:"fork"` 只接受顶层 Work 回合发起，任何子回合（含 `fresh` 子回合）里一律拒绝；分叉子回合内 `subAgent` 一律拒绝（`fresh` 与 `fork` 都不行），`fresh` 子回合内的 `fresh` 嵌套照常允许。为保持工具列表一致，`subAgent` 描述符在分叉子回合保留、执行时拒绝；`subAgent` 说明写明「fresh 子代理可继续委派，fork 子代理不能再委派任何子代理」 |
| `F-D7` | 缓存键（网关新增缓存头，就绪前只做离线） | F2 再做。分叉子回合的会话存储、审计与用量仍归子会话 `id`；只在 `crates/codaKernel` 传输层按会话做缓存键映射。离线 Responses：分叉子会话的请求以父会话 `id` 作 `prompt_cache_key`，`x-session-id` 保持子会话 `id`。在线网关：`x-coda-session-id` 保持子会话 `id`，由网关新增只作缓存路由的请求头承载父会话 `id`（头名随网关契约确定）；网关就绪前在线路径不做缓存共享。不改内核 `ModelRequest`，不动 `driver/operation.rs` 中用于内核会话中止与压缩的会话 ID |
| `F-D8` | 权限与污点 | 每个分叉子回合仍创建独立 `TurnApproval`，`ownerWords` 仍为空，不继承「本轮都允许」与一次性许可。`executeTasks` 从发起调用的 `ApprovedCall` 导出父回合当前的护栏状态（污点、远程联调来信标记与本机内容指纹），经 `CatalogInput` → `ApprovalOptions.initialGuard`（`InitialTurnGuard`）注入子回合；只继承发起分叉的当前回合状态，历史回合读过的远端内容进入快照后不带污点，与父会话后续回合一致。同一入口也供 `sessionGoal` 段内污点继承使用 |
| `F-D9` | 并发与取消 | 沿用现有 `join_all` 与 `cancel.child_token()`；同批多个分叉各自复制同一快照，互不共享写入；父回合停止时全部分叉随之取消 |
| `F-D10` | 入口开放 | 不设预览开关，也不进 `settings.json`：只有顶层主人 Work 回合（构造 `Delegation` 时的 `workTopLevel`）的 `subAgent` 参数 Schema 才出现 `context`；`executeTasks` 另行独立校验入口，非顶层回合带 `context` 一律拒绝，非主人回合、受限设备或子回合一律拒绝 `context:"fork"`，不只靠 Schema 隐藏。旧前端仍带已删除的 `TurnInput.subagentForkPreview` 字段时由 `TurnInput::parse` 白名单丢弃 |
| `F-D11` | 复制过滤与引用改写 | 全部在宿主侧复制逻辑中完成，保证子会话逐行通过 `Session::push` 校验。**剔除**：`usage`（避免重复计费）；末次 `compaction` 之前的 `compaction` 行（其 `firstKeptEntryId` 可能指向区间之前，投影本就不选）；会话级行 `session_info`、`model_change`、`thinking_level_change`、`codaReasoning`（以子会话头部为准，避免「末条生效」覆盖子会话名称、模型与思考级别）；`codaSubAgent`（父会话已有子代理的状态，避免混入子会话的子 Agent 列表）；`codaRequestReceipt`（父会话请求收据，避免子会话请求去重错位）。**改写或剔除**：末次 `compaction.firstKeptEntryId` 改写为区间首个写入行的新 `id`；`context_edit` / `label` 的 `targetId` 在映射表中则改写，否则整行剔除；`branch_summary.fromId` 在映射表中则改写，否则改为 `"root"`；`codaUserMessage`、`codaAttachments`、`codaRelay`、`codaDirectTalk` 的 `data.messageId` 与 `codaStatusReply(Source)` 的 `data.sourceMessageId` 在映射表中则改写，否则整行剔除。被剔除的行要么不在模型投影内，要么只作用于区间之前的条目，子会话的模型可见内容与父会话一致 |
| `F-D12` | 审查登记与暴露面 | `subAgent` 在 `reviewToolCall()` 登记为「消耗算力」（`reviewSubAgent()`）：每次询问与自动模式下需主人授权，完全访问模式放行，回合污点按 [`packages/bot`「回合污点审查」](../packages/bot/readme.md#回合污点审查) 处理（分叉子回合经 `InitialTurnGuard` 继承污点与远程联调来信标记）；授权卡写明 `context:"fork"` 会把当前对话上下文整段交给子代理。暴露面按 `AGENTS.md`「工具化与 MCP」例外②登记为会话内控制与编排原语，只在 Work 入口开放，不经对外 MCP 暴露 |

---

## 3. 执行流程

```mermaid
sequenceDiagram
  participant P as 父回合（Execution::drive，顶层 Work）
  participant D as Delegation::executeTasks
  participant K as 内核运行中历史（view）
  participant H as HistoryDirectory
  participant C as 分叉子回合（Execution::child）
  P->>D: subAgent({tasks:[{name, task, context:"fork"}]})
  D->>D: 整批校验（互斥字段、入口与深度）
  D->>K: 取当前分支，按 toolCallId 定位发起消息
  D->>H: createWork + 按 F-D11 过滤并改写引用后逐行写入快照
  D->>C: run(prompt=分叉指令，父污点与指纹初值，不追加 report)
  C-->>D: 最终文本 / 状态 / usage
  D-->>P: tasks 结果（与 fresh 同结构）
```

快照建档步骤（`Delegation::forkTask` → `WorkChild::createFork`，切片与过滤改写在 `history/fork.rs`；任一步失败则该任务返回 `error`）：

1. 取 `[firstKeptEntryId .. 发起消息的父节点]`（无 `compaction` 时从分支首行起）。
2. `createWork` 写头部（含 `context:"fork"`、`forkedFrom`）。
3. 逐行判定：命中 `F-D11` 剔除规则的跳过；其余先按映射表改写 `firstKeptEntryId`、`targetId`、`fromId`、`data.messageId`、`data.sourceMessageId`，目标缺失时按 `F-D11` 剔除或改为 `"root"`，再 `appendHost` 并把旧→新 `id` 记入映射表。
4. 写满 128 MiB 返回 `EFBIG` 时整个任务失败，不截断。

代码位置：

| 层 | 文件 | 职责 |
| --- | --- | --- |
| 参数与校验 | `crates/codaRuntime/src/delegation/tools.rs` | 顶层 Work 回合的 `context` 参数；`executeTasks` 校验互斥、入口与深度 |
| 快照与建档 | `crates/codaRuntime/src/delegation/{mod,work}.rs`、`history/fork.rs`、`history/storage.rs` | `forkTask`、快照切片与 `F-D11` 过滤改写、原子建档并写 `context` / `forkedFrom` |
| 回合装配 | `crates/codaRuntime/src/desktop/{execution,children,catalog}.rs` | 分叉子回合不追加 `report`、带入初始护栏、不装配 `OutputHost.extraction` |
| 审查 | `crates/codaRuntime/src/approval/mod.rs`、`packages/bot/src/index.ts` | `InitialTurnGuard`；`reviewSubAgent()` |
| 传输（F2，待做） | `crates/codaKernel/src/transport.rs` | 按会话的缓存键映射（`F-D7`），先只做离线 Responses |
| 前端 | `apps/desktop/web/src/components/agent/menu.vue` | 子 Agent 列表标注「分叉」并展示 `forkedFrom` 来源 |

---

## 4. 一致性与边界

- **旧工具输出**：分叉按最后一次压缩的保留范围和每条消息最后生效的 `context_edit` 判断可见性。仅当工具调用和对应结果均已保留时才复制 `codaPrune`，包括触发分叉后补写的标记。模型首轮请求沿用该边界，父子历史仍保存完整输出。顶层对话分支也按同一规则筛选标记。
- **父分支变化**：快照在分叉时一次性复制，之后父会话切分支、删消息或压缩，都不影响已分叉的子会话；子会话删除沿用现有子会话删除联动。
- **压缩**：快照从 `firstKeptEntryId` 开始，末次 `compaction` 行与其保留尾部都在内，更早的 `compaction` 行剔除，`firstKeptEntryId` 改指区间首个写入行，子会话打开即满足内核祖先校验；子回合 `autoCompact` 照常进行。
- **引用完整**：区间之前的条目不进子会话，指向它们的 `context_edit` / `label` 剔除、`branch_summary.fromId` 改为 `"root"`（`F-D11`）；子会话加载不会出现 `unknown entry reference`。
- **页面投影**：`data.messageId` / `data.sourceMessageId` 随 `id` 同步改写，子会话页面里复制来的用户消息仍能还原附件、提及、接力来源与私聊对象；父会话的请求收据、子代理状态与会话级行不复制，子会话名称、模型与子 Agent 列表以子会话自身为准。
- **运行时上下文**：快照里最近一条 `codaRuntimeContext` 随之复制；子回合按自己的正文比较，相同则不追加，不同时追加一条声明替代旧版本的说明，不会出现两份并存的有效上下文。
- **体积**：快照不超过父会话当前模型可见内容；写入受会话文件 128 MiB 上限约束，超限时该任务返回 `error`，不截断。
- **记忆**：分叉子回合 `memory` 工具的可见性与 Work 子回合一致（`profile.ownerMemory()`）。子回合沿用父 `Resources`，压缩时会对含复制内容的摘要做记忆提取，造成同一内容重复提取；分叉子回合因此不装配 `OutputHost.extraction`。
- **会话目标**：分叉子回合不得创建会话目标（[`sessionGoalDesign.md`](./sessionGoalDesign.md) 的 `G-D11` 已把子代理排除在启用范围外）。
- **对外 MCP**：`subAgent` 只对 Work 入口可见，不经 Coda 对话与对外 `/mcp` 暴露；分叉依赖父对话上下文，同样不暴露（`AGENTS.md`「工具化与 MCP」例外②）。
- **对话分支**：Work / Harness 会话的「对话分支」（`POST /api/agent/fork`，`locateConversationForkRange` + `createForkedWork`）与分叉子代理共用 `history/fork.rs` 的快照过滤与引用改写，但建出的是独立顶层会话、继承名称、模型与思考档位，不属于本设计的子代理语义。

---

## 5. 分期与待验收

| 阶段 | 范围 | 关键验收 |
| --- | --- | --- |
| **F1：分叉核心（已合入 `dev`）** | `context:"fork"` 参数与校验、经内核视图取快照、`F-D11` 复制过滤与引用改写、跳过 `report`、入口与深度限制、护栏继承、跳过记忆提取、`subAgent` 登记「消耗算力」、前端「分叉」标注 | 待实机验收：分叉子代理能直接引用父会话已读内容；含多次 `compaction`、区间内有 `context_edit` / `label` / `branch_summary.fromId` 指向区间之前的父会话，分叉后子会话可正常打开与续跑，不报 `unknown entry reference`；复制来的用户消息附件、接力来源与私聊对象显示正确，会话名与模型为子会话自身；同批两个分叉并行互不干扰；父回合停止时分叉全部取消；父回合污点后分叉子回合的高风险操作逐次确认；子回合内发起 `fork`、分叉子回合内发起任何 `subAgent` 均被拒；自动模式下授权卡标明 `fork` |
| **F2：缓存共享** | 传输层缓存键映射：先只做离线 Responses（`prompt_cache_key` 用父会话 `id`）；在线网关新增缓存头就绪后再接在线路径；先实测父回合无 `harnessRemote` 时子回合工具列表与顺序是否与父回合一致，不一致则调整子回合目录排序（不增删工具） | 离线 Responses 下分叉子回合首个请求出现缓存命中；计费与会话审计仍按子会话归属（`x-coda-session-id`、`x-session-id` 均为子会话 `id`） |
| **F3：验收收口** | Windows / macOS 实机验收，同步文档 | 维护者在自有环境验证通过 |

---

## 6. 与其他设计的交叉

| 设计 | 交叉点 | 约定 |
| --- | --- | --- |
| [`sessionGoalDesign.md`](./sessionGoalDesign.md) | 都需要以初始护栏状态创建 `TurnApproval` | 共用 `ApprovalOptions.initialGuard`（`InitialTurnGuard`），不各写一份；分叉子回合不在会话目标的启用范围内（`G-D11`） |
| [`tieredMemoryDesign.md`](./tieredMemoryDesign.md) 旁路提取 | 分叉子会话里有复制来的快照行 | 旁路提取只对主人交互回合启用，子回合不在范围内；分叉子回合另跳过压缩提取（§4「记忆」） |

---

## 7. 已拍板

| 序号 | 事项 | 结论 |
| --- | --- | --- |
| 1 | 分叉子回合内是否允许 `fresh` 委派 | 拒绝：分叉子代理只做手头子问题，日后有需求再放开（`F-D6`） |
| 2 | `subAgent` 在 `reviewToolCall()` 的登记 | 登记为「消耗算力」，授权卡标明 `fork`（`F-D12`） |
| 3 | 对外 MCP 暴露 | `subAgent` / `report` 归入 `AGENTS.md`「工具化与 MCP」例外②（`F-D12`） |
| 4 | 在线网关缓存键语义 | 网关新增只作缓存用的请求头，`x-coda-session-id` 保持子会话；网关就绪前 F2 只做离线 Responses（`F-D7`） |
| 5 | 入口开关 | 不设预览开关，入口默认开放（`F-D10`） |
