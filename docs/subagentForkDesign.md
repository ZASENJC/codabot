# 分叉子代理（Subagent Fork）立项设计

> 状态（2026-12-07）：**F1 已在立项分支实现（预览开关内 · 待构建复核与实机验收）**，F2、F3 未开始。两轮对照源码的评审处理记录见 §8，维护者拍板结论见 §7 并已落进对应决策，F1 实现落点与已知限制见 §5.1。§1.1 行号以 `origin/dev`（2026-12-07）为准，实现后部分行号已偏移。
> 权威边界：全仓通用红线与立项分支流程服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、C3 会话契约与工具登记服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，对话回合与权限审查服从 [`docs/botMode.md`](./botMode.md)，上下文压缩服从 [`docs/memoryAndContext.md`](./memoryAndContext.md)。与立项分支 `plan/sessionGoal` 的 `docs/sessionGoalDesign.md`（持久化会话目标，规划中，尚未进入 `dev`）共用「以初始污点创建 `TurnApproval`」的入口，落地顺序见 §5、§6。

---

## 1. 立项定位

### 1.1 现状

`subAgent` 是 Work 入口（含以 `Entry::Work` 运行的 Harness、Science 会话）的委派工具，由 `crates/codaRuntime/src/delegation/` 执行（下表路径未注明者均相对 `crates/codaRuntime/src/`）：

| 事实 | 源码依据 |
| --- | --- |
| `subAgent` 只对 Work 入口可见，`report` 只对 Work 子会话可见；Coda 对话与对外 `/mcp` 都没有 `subAgent` | `tools.rs:278-279`（`hostVisible`） |
| 子代理**不继承主对话历史**，父模型必须把上下文写进 `task`；`task` 上限 24000 字符，整批校验时检查 | `delegation/tools.rs:110`（参数说明）、`:223`（`field(task, "task", 24000)`） |
| `subTaskProps` 只有 `name`、`task`、`team`、`taskId`、`contextId`，没有 `modelId`、`thinkingLevel`；临时子代理固定用父模型 | `delegation/tools.rs:108-114`、`delegation/mod.rs:179` |
| `subAgent` 的说明写明临时子代理继承宿主工具，「including asking questions, further delegation and report」，即现状允许嵌套委派 | `delegation/tools.rs:146` |
| 子会话是一个全新 `.jsonl`：头部 `parentSession` 指向父文件，再写 `codaReasoning`、`session_info`、`codaSubAgentInfo`、`model_change`、`thinking_level_change` | `history/storage.rs:203-237`（`createWork`）、`delegation/work.rs:14-34` |
| 子回合以 `Execution::child` 驱动，沿用父 `Resources`；Profile 经 `workChild()` 只把 `Entry::Work` 的 `child` 置真 | `desktop/execution.rs:248-300`、`profile.rs:158-165` |
| 子回合的工具名单为父 `tools` 加上 `routing.descriptors()`（`subAgent`、`report`）中缺少的项 | `delegation/mod.rs:134-141` |
| 子回合目录按子 Profile 重新计算再与名单取交集，顺序跟子回合自己的目录走；`harnessRemote` 对 `Entry::Work { child: true }` 一律不展开 | `desktop/catalog.rs:923,971-976`（`filterAllowed`）、`tools.rs:224-235` |
| 子回合系统提示词与父回合相同：`child: true` 只在 `childInstructions` 非空时追加文本，而调用方固定传空串 | `profile/resources.rs:46`、`desktop/resources.rs:566` |
| 子回合首条 `user` 消息由 `ChildTurn.prompt` 经 `drive` 写入；`ownerWords` 为空（`req` 为 `None`） | `delegation/mod.rs:190-191`、`desktop/execution.rs:279-289,493` |
| `codaRuntimeContext` 只在最近一次 `compaction` 之后的正文与本次不同时才追加 | `desktop/execution.rs:606-627` |
| 子回合沿用父 `Resources`，`resource.memory` 有值时 `OutputHost.extraction` 同样装配，压缩时会做记忆提取 | `desktop/execution.rs:636-638` |
| 回合污点与本机内容指纹存于 `TurnApproval` 内部 `State.tainted` / `State.local`，新建时为默认值；污点只由 `vps*` 远端类工具置位，只增不减、随回合结束消失 | `approval/mod.rs:155-166,314-317,858-861`、`approval/guard.rs:9-22` |
| `TurnApproval` 在 `catalog::open()` 中创建；`executeTasks` 拿到发起调用的 `ApprovedCall`，后者持有父回合的审查状态 | `desktop/catalog.rs:949`、`delegation/tools.rs:197`、`approval/mod.rs:761` |
| `subAgent` 未在 `packages/bot` 的 `reviewToolCall()` 中登记，走兜底规则（自动模式下按「没登记的工具」请求授权，完全访问模式放行），也不在污点安全名单内；同文件已有「消耗算力」类（`costTools`） | `packages/bot/src/index.ts:1056,1556,1569,1620,1691` |
| 模型请求的会话标识来自 `history.id()`，经内核 `ModelRequest.session_id` 到达传输层：在线网关读 `x-coda-session-id` 自补缓存键；离线 Responses 直连另补 `prompt_cache_key` 与 `x-session-id` | `driver/mod.rs:159`、`crates/codaKernel/src/transport.rs:366-376,413-417` |
| 运行中的权威历史由内核持有，宿主经 `NativeHistory::view()` 读带 pending 的快照；`Delegation` 只持有 `directory` 与 `file`，没有历史句柄 | `history/native.rs:155-160`、`delegation/mod.rs:21` |
| 宿主追加行（`appendHost`）时重新分配 `id`、`timestamp`，`parentId` 取当前叶子（逐行追加即串成单链）；会话文件上限 128 MiB，超限返回 `EFBIG` | `history/mod.rs:23,203-253` |
| 会话加载与追加经本仓适配 crate 的 `Session::push` 逐行校验：`parentId`、`targetId`、`fromId`（`"root"` 除外）、`firstKeptEntryId` 都必须指向已加载条目，否则报 `unknown entry reference`；`firstKeptEntryId` 还须是祖先 | `crates/codaKernel/src/session.rs:184-213` |
| 模型投影从最近一次 `compaction` 回溯到其 `firstKeptEntryId`，把这段保留尾部一并给模型，保留区间内更早的 `compaction` 与 `system` 消息不选；`context_edit` 只作用于选中的行 | `driver/projection.rs:5-26` |
| 自定义行以 `data.messageId` 关联所属 `user` 消息条目：`codaUserMessage` / `codaAttachments`（附件与提及）、`codaRelay`（接力来源）、`codaDirectTalk`（私聊对象）供页面投影还原，`codaStatusReply(Source)` 以 `data.sourceMessageId` 关联；`codaRequestReceipt` 由输出宿主写入 `{requestId, messageId}`，加载时汇总为 `requestReceipts` 供请求去重；删除联动按同一组 `messageId` 处理 | `history/work/messages.rs:66-103`、`desktop/execution/output.rs:55`、`history/work/mod.rs:210-215`、`history/work/delete.rs:221-235` |
| 会话级行按分支「末条生效」：会话名取最后一条 `session_info`，模型取最后一条 `model_change`，思考级别取最后一条 `codaReasoning` / `thinking_level_change`；子 Agent 列表取分支上的 `codaSubAgent` 行 | `history/work/mod.rs:128-135,284-321,326-330` |
| 同一批多个任务整批先校验后经 `join_all` 并行 | `delegation/tools.rs:221-253` |
| 前端没有独立的子代理卡片：子 Agent 列表在会话菜单弹出面板，对话里的 `subAgent` 工具行被隐藏 | `apps/desktop/web/src/components/agent/menu.vue:21-41`、`agent/conversation/messageList.vue:517,542` |

### 1.2 问题

1. **上下文转述有损**：父代理已读过的文件、排查过的分支与用户原话，只能由模型重写进 `task`。转述漏掉关键约束时，子代理会重复探索或做错方向。
2. **重复付费**：子代理从零开始，要重新读一遍父代理读过的内容。
3. **缓存不共享**：子会话用自己的 `history.id()` 作会话标识，即使前缀相同也拿不到父会话的提示缓存。

### 1.3 目标

在 `subAgent` 上新增**分叉模式**：子代理以父会话当前分支的模型可见上下文为起点，独立执行并把结论交回父代理。适合「同一上下文下并行尝试几条路」「把一个已摸清背景的子问题交出去」。

现有的全新模式（`fresh`）保持默认，行为不变。提示缓存共享是附带收益，只在子回合工具列表与父回合一致时成立（`F-D4`），不作为分叉的前提。

### 1.4 不做

- 不改 `codacli`（NoHumanCode）内核、内核 `ModelRequest` 类型与 C3 线协议，也不改 `Session::push` 的引用校验；快照复制、过滤与引用改写全部在宿主侧完成（`F-D11`），缓存键映射只在本仓库 `crates/codaKernel` 传输适配层做（`F-D7`）。
- 不给 Bot 单聊、群聊、例行任务、外部连接器、Coda 对话、对外 `/mcp` 增加委派能力（现状即无 `subAgent`，本立项不扩面）。
- 不做分叉的分叉，分叉子代理也不能再委派任何子代理；分叉只能由顶层 Work 回合（`Entry::Work { child: false }`）发起（`F-D6`）。
- 不为对齐缓存而在子回合放开任何现状对子回合关闭的工具（含 `harnessRemote`）。
- 不做分叉结果自动合并回父分支；结果只以工具结果的形式交回。

---

## 2. 关键决策（`F-D1`～`F-D12`）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `F-D1` | 工具形态 | 不新增工具名。`subAgent` 每个任务项新增可选字段 `context: "fresh" \| "fork"`（缺省 `fresh`）；`fork` 与 `team`、`taskId`、`contextId` 互斥，整批校验时拒绝混用 |
| `F-D2` | 快照来源与范围 | 经内核持有的运行中历史取父会话当前分支的原始 C3 行（`DelegationHost::branch()` → 发起回合 `DriverHistory::branch()` → `NativeTurn::branch()`，含 pending），不读落盘文件、不经页面投影；按发起调用的 `toolCallId` 定位发起本次 `subAgent` 的 assistant 消息，快照截至它的父节点（不含该消息，避免未配对的 `tool_use`）。起点：有 `compaction` 时取最近一次 `compaction` 的 `firstKeptEntryId`（与 `driver/projection.rs` 的投影一致），没有时取分支首行 |
| `F-D3` | 子会话格式 | 仍用 `createWork` 新建独立 `.jsonl`（`parentSession` 不变）；`codaSubAgentInfo.data` 增加 `context:"fork"` 与 `forkedFrom:{file,leafId}`。快照行在头部之后按原顺序整批写入（`History::appendEntries`）：`id`、`parentId`、`timestamp` 由历史重新分配，逐行追加自然串成单链（区间首行挂在头部末行下，被剔除的行直接跳过、不断链），边写边记旧→新 `id` 映射表；哪些行剔除、哪些引用改写见 `F-D11`。分叉指令不另写 `user` 行，经 `ChildTurn.prompt` 作为子回合首条 `user` 消息（含任务名、任务正文与「完成后直接给出结论」的固定说明） |
| `F-D4` | 模型与工具 | 模型与思考级别沿用现状（`subTaskProps` 本就无覆盖字段，`workTask` 固定用父模型），不新增参数。子回合工具目录仍按子 Profile 计算，不为对齐父回合放开任何工具；父回合展开了 `harnessRemote` 等对子回合关闭的工具时，工具列表必然不同，此时不承诺缓存命中 |
| `F-D5` | `report` 与结果 | 分叉子回合不追加 `report` 描述符；结论以子回合最终文本经现有 `run` → `reply.text` 路径交回父代理，结果结构与 `fresh` 相同 |
| `F-D6` | 深度限制（已拍板：禁嵌套委派） | `context:"fork"` 只接受顶层 Work 回合发起，任何子回合（含 `fresh` 子回合）里一律拒绝；分叉子回合内 `subAgent` 与 `runTeam` 一律拒绝（`fresh` 与 `fork` 都不行，团队同样算委派），`fresh` 子回合内的 `fresh` 嵌套沿用现状。为保持工具列表一致，`subAgent` 描述符在分叉子回合保留、执行时拒绝；`subAgent` 说明同步改为「fresh 子代理可继续委派，fork 子代理不能上报、委派或调用团队」，避免模型看到的说明与行为矛盾 |
| `F-D7` | 缓存键（已拍板：网关新增缓存头，就绪前只做离线） | F2 再做。分叉子回合的会话存储、审计与用量仍归子会话 `id`；只在 `crates/codaKernel` 传输层按会话做缓存键映射。离线 Responses：分叉子会话的请求以父会话 `id` 作 `prompt_cache_key`，`x-session-id` 保持子会话 `id`。在线网关：`x-coda-session-id` 保持子会话 `id`，由网关新增只作缓存路由的请求头承载父会话 `id`（头名随网关契约确定）；网关就绪前在线路径不做缓存共享。不改内核 `ModelRequest`，不动 `driver/operation.rs` 中用于内核会话中止与压缩的会话 ID |
| `F-D8` | 权限与污点 | 每个分叉子回合仍创建独立 `TurnApproval`，`ownerWords` 仍为空，不继承「本轮都允许」与一次性许可。`executeTasks` 从发起调用的 `ApprovedCall` 导出父回合当前的 `tainted` 与本机内容指纹，经 `CatalogInput` → `ApprovalOptions` 注入子回合 `State` 初值；只继承发起分叉的当前回合状态，历史回合读过的远端内容进入快照后不带污点，与父会话后续回合的现状一致。F1 先于 `sessionGoal` G1 落地，由 F1 提供统一的初始污点与指纹入口，G1 复用（§6） |
| `F-D9` | 并发与取消 | 沿用现有 `join_all` 与 `cancel.child_token()`；同批多个分叉各自复制同一快照，互不共享写入；父回合停止时全部分叉随之取消 |
| `F-D10` | 预览开关（已拍板：`localStorage` 开关） | 未完成实机验收前由前端本机开关 `localStorage.codaSubagentForkPreview === "1"` 控制，经顶层 Work 回合的 `TurnInput` 非特权布尔字段告知宿主，构造 `Delegation` 时带入；不进 `settings.json`。开关打开时 `subAgent` 参数 Schema 才出现 `context`；`executeTasks` 另行独立校验开关与入口，开关关闭、非主人回合、受限设备或子回合一律拒绝 `context:"fork"`，不只靠 Schema 隐藏。开关翻转会改变工具 Schema，从而打断当次会话的提示缓存，可接受；F3 验收后整段删除 |
| `F-D11` | 复制过滤与引用改写 | 全部在宿主侧复制逻辑中完成，保证子会话逐行通过 `Session::push` 校验。**剔除**：`usage`（避免重复计费）；末次 `compaction` 之前的 `compaction` 行（其 `firstKeptEntryId` 可能指向区间之前，投影本就不选）；会话级行 `session_info`、`model_change`、`thinking_level_change`、`codaReasoning`（以子会话头部为准，避免「末条生效」覆盖子会话名称、模型与思考级别）；`codaSubAgent`（父会话已有子代理的状态，避免混入子会话的子 Agent 列表）；`codaRequestReceipt`（父会话请求收据，避免子会话请求去重错位）；`codaArchive`（父会话归档状态）与 `codaTiming`（父会话计时，避免并入子会话速度统计）。**改写或剔除**：末次 `compaction.firstKeptEntryId` 改写为区间首个写入行的新 `id`；`context_edit` / `label` 的 `targetId` 在映射表中则改写，否则整行剔除；`branch_summary.fromId` 在映射表中则改写，否则改为 `"root"`；`codaUserMessage`、`codaAttachments`、`codaRelay`、`codaDirectTalk` 的 `data.messageId` 与 `codaStatusReplySource` 的 `data.sourceMessageId` 在映射表中则改写（`codaStatusReply` 不含消息引用，原样复制），否则整行剔除。被剔除的行要么不在模型投影内，要么只作用于区间之前的条目，子会话的模型可见内容与父会话一致 |
| `F-D12` | 审查登记与暴露面（已拍板） | `subAgent` 在 `reviewToolCall()` 登记为「消耗算力」（并入 `costTools` 同类处理）：每次询问与自动模式下需主人授权（与现状兜底行为一致），完全访问模式放行，回合污点时仍逐次确认；授权卡写明 `context:"fork"` 会把当前对话上下文整段交给子代理。暴露面按 AGENTS.md「工具化与 MCP」统一条文（§4「对外 MCP」）登记为会话内控制与编排原语，只在 Coda 对话与内置 Agent 回合内开放（`subAgent` 现状只在 Work 入口），不经对外 MCP 暴露 |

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
  D->>D: 整批校验（互斥字段、入口与深度、预览开关）
  D->>K: 取当前分支，按 toolCallId 定位发起消息
  D->>H: createWork + 按 F-D11 过滤并改写引用后逐行写入快照
  D->>C: run(prompt=分叉指令，父污点与指纹初值，不追加 report)
  C-->>D: 最终文本 / 状态 / usage
  D-->>P: tasks 结果（与 fresh 同结构）
```

快照建档步骤（`workTask` 的分叉分支内，任一步失败则该任务返回 `error`）：

1. 取 `[firstKeptEntryId .. 发起消息的父节点]`（无 `compaction` 时从分支首行起）。
2. `createWork` 写头部（含 `context:"fork"`、`forkedFrom`）。
3. 逐行判定：命中 `F-D11` 剔除规则的跳过；其余先按映射表改写 `firstKeptEntryId`、`targetId`、`fromId`、`data.messageId`、`data.sourceMessageId`，目标缺失时按 `F-D11` 剔除或改为 `"root"`，分配新 `id` 并记入映射表；全部改写完后经 `History::appendEntries` 整体校验、一次落盘。
4. 写满 128 MiB 返回 `EFBIG` 时整个任务失败，不截断。

落点：

| 层 | 文件 | 改动 |
| --- | --- | --- |
| 参数与校验 | `crates/codaRuntime/src/delegation/tools.rs` | `subTaskProps` 按预览开关增加 `context`；`executeTasks` 校验互斥、入口与深度（分叉子回合拒绝一切 `subAgent`）、开关；`subAgent` 说明改为「fork 子代理不能再委派」 |
| 快照与建档 | `crates/codaRuntime/src/delegation/{mod,work,fork}.rs`、`history/{mod,native}.rs`、`driver/history.rs`、`desktop/children.rs` | `workTask` 按 `context` 分支；`DelegationHost::branch()` 读发起回合原始分支；`fork.rs` 截取区间并按 `F-D11` 过滤与改写；`History::appendEntries` 整批校验后一次落盘；`codaSubAgentInfo` 写入 `context`/`forkedFrom` |
| 回合装配 | `crates/codaRuntime/src/desktop/{execution,children,catalog}.rs` | 分叉子回合不追加 `report`、`CatalogInput` 带入初始污点与指纹、不装配 `OutputHost.extraction`（§4「记忆」） |
| 审查 | `crates/codaRuntime/src/approval/mod.rs`、`packages/bot/src/index.ts` | `ApprovalOptions` 支持初始污点与指纹；`subAgent` 登记为「消耗算力」，授权卡标明 `fork`（`F-D12`） |
| 传输（F2） | `crates/codaKernel/src/transport.rs` | 按会话的缓存键映射（`F-D7`），先只做离线 Responses |
| 前端 | `apps/desktop/web/src/components/agent/menu.vue`、Work 回合输入 | 子 Agent 列表标注「分叉」（`forkedFrom` 只落在会话数据中，F1 不单独展示）；读取预览开关并写入 `TurnInput` |
| 文档 | `crates/codaRuntime/readme.md`、`docs/botMode.md`、`AGENTS.md` | 同步 `subAgent` 两种模式说明；`AGENTS.md` 按 §4「对外 MCP」的统一条文核对或补入 |

---

## 4. 一致性与边界

- **父分支变化**：快照在分叉时一次性复制，之后父会话切分支、删消息或压缩，都不影响已分叉的子会话；子会话删除沿用现有子会话删除联动。
- **压缩**：快照从 `firstKeptEntryId` 开始，末次 `compaction` 行与其保留尾部都在内，更早的 `compaction` 行剔除，`firstKeptEntryId` 改指区间首个写入行，子会话打开即满足内核祖先校验；子回合 `autoCompact` 沿用现行规则（`desktop/execution.rs:662`）。
- **引用完整**：区间之前的条目不进子会话，指向它们的 `context_edit` / `label` 剔除、`branch_summary.fromId` 改为 `"root"`（`F-D11`）；子会话加载不会出现 `unknown entry reference`。
- **页面投影**：`data.messageId` / `data.sourceMessageId` 随 `id` 同步改写，子会话页面里复制来的用户消息仍能还原附件、提及、接力来源与私聊对象；父会话的请求收据、子代理状态与会话级行不复制，子会话名称、模型与子 Agent 列表以子会话自身为准。
- **运行时上下文**：快照里最近一条 `codaRuntimeContext` 随之复制；子回合按自己的正文比较，相同则不追加，不同时追加一条声明替代旧版本的说明，不会出现两份并存的有效上下文（`desktop/execution.rs:606-627`）。
- **体积**：快照不超过父会话当前模型可见内容；写入受会话文件 128 MiB 上限约束，超限时该任务返回 `error`，不截断。
- **记忆**：分叉子回合 `memory` 工具的可见性与现有 Work 子回合一致（`tools.rs:277`，`profile.ownerMemory()`）。子回合沿用父 `Resources`，压缩时会对含复制内容的摘要做记忆提取，造成同一内容重复提取；分叉子回合因此不装配 `OutputHost.extraction`。
- **会话目标**：分叉子回合不得创建会话目标（`plan/sessionGoal` 的 `G-D11` 已把子代理排除在启用范围外）。
- **对外 MCP**：`subAgent` 现状只对 Work 入口可见，不经 Coda 对话与对外 `/mcp` 暴露（`tools.rs:278`）；分叉依赖父对话上下文，同样不暴露，本立项不扩大暴露面。本设计合入 `dev` 时，若 `dev` 的 `AGENTS.md`「工具化与 MCP」一节尚无下列条文，则随该设计提交一并补入（三个立项共用同一条，先合入者负责添加，后合入者只核对）：

  > 例外两类：① Harness 远程 VPS 工具组 `harnessRemote`（保持现有文字）；② **会话内控制与编排原语**：由宿主注入、离开当前对话回合即无语义的工具（如 `todoPlan`、`subAgent` / `report`、`updateGoal`）只在 Coda 对话与内置 Agent 回合内开放，不经对外 MCP 暴露，但仍须在 `reviewToolCall()` 登记风险类别。纯人机或系统设施（远程桌面、设备接力、账号与设置管理等）不是模型工具，不适用本节；若后续把这类设施做成 Agent 可调用工具（如远程桌面 RD5），须像 `harnessRemote` 一样在本节单独登记例外。

---

## 5. 分期

| 阶段 | 范围 | 关键验收 |
| --- | --- | --- |
| **F1：分叉核心（预览开关内）** | `context:"fork"` 参数与校验、经内核视图取快照、`F-D11` 复制过滤与引用改写、跳过 `report`、入口与深度限制（分叉子回合禁一切委派）、污点与指纹继承（提供统一初始污点入口）、跳过记忆提取、`subAgent` 登记「消耗算力」、`localStorage` 预览开关、前端「分叉」标注、`AGENTS.md` 统一条文核对或补入 | 分叉子代理能直接引用父会话已读内容而无需在 `task` 里转述；含多次 `compaction`、且保留区间内有 `context_edit` / `label` 指向区间之前条目、有 `branch_summary.fromId` 指向区间之前的父会话，分叉后子会话可正常打开与续跑，不报 `unknown entry reference`；子会话页面中复制来的用户消息附件、接力来源与私聊对象显示正确，无父会话请求收据与子代理状态，会话名与模型为子会话自身；同批两个分叉并行互不干扰；父回合停止时分叉全部取消；父回合污点后分叉子回合的高风险操作逐次确认；子回合内发起 `fork` 被拒、分叉子回合内发起任何 `subAgent` 被拒；自动模式下 `subAgent` 弹授权卡且卡面标明 `fork` |
| **F2：缓存共享** | 传输层缓存键映射：先只做离线 Responses（`prompt_cache_key` 用父会话 `id`）；在线网关新增缓存头就绪后再接在线路径；先实测父回合无 `harnessRemote` 时子回合工具列表与顺序是否与父回合一致，不一致则调整子回合目录排序（不增删工具） | 离线 Responses 下分叉子回合首个请求出现缓存命中；在线路径接入后同样命中；计费与会话审计仍按子会话归属（`x-coda-session-id`、`x-session-id` 均为子会话 `id`） |
| **F3：验收与去开关** | Windows / macOS 实机验收，删除预览开关，同步文档 | 维护者在自有环境验证通过 |

### 5.1 F1 实现落点与已知限制

| 项 | 落点 |
| --- | --- |
| 参数、校验与说明 | `delegation/tools.rs`：开关打开时 `subTaskProps` 增加 `context` 并改写 `task` 说明、`subAgent` 说明补「fork 子代理不能上报、委派或调用团队」；`executeTasks` 先拒绝分叉子回合内的一切委派，再校验 `context` 取值、开关、顶层入口与互斥字段 |
| 快照读取 | `DelegationHost::branch()`（缺省拒绝）由 `desktop/children.rs` 实现：取发起回合 `Execution` 的 `DriverHandles.history`，在阻塞线程调用 `DriverHistory::branch()`，由历史线程执行 `NativeTurn::branch()`（内核快照合并 pending 后取当前分支原始 C3 行） |
| 区间、过滤与改写 | `delegation/fork.rs`：`range` 按 `toolCallId` 定位发起消息并按 `firstKeptEntryId` 定起点；`copy` 按 `F-D11` 剔除与改写并重新分配 `id` / `parentId` / `timestamp`；`prompt` 生成分叉指令 |
| 建档 | `delegation/mod.rs` `workTask`：`codaSubAgentInfo` 增加 `context:"fork"`、`forkedFrom:{file,leafId}`；先发布 `running` 状态再整批写快照，写入失败时该任务以 `error` 结束；`history/mod.rs` `History::appendEntries` 拼接后整体校验、一次落盘 |
| 回合装配 | `Delegation` 增加 `forkPreview`、`forked`（续开已有分叉子会话时由 `WorkChild::forked()` 恢复限制并沿用含 `context` 的 Schema）；分叉子回合不追加 `report`；`desktop/execution.rs` 只在本机主人（`Profile::isLocalHost()`，排除账号接力与配对设备）的顶层 Work 回合采信开关，分叉子回合不装配 `OutputHost.extraction` |
| 污点继承 | `approval/mod.rs` 新增不透明的 `GuardSeed`（污点 + 本机内容指纹），`ApprovedCall::guardSeed()` 导出，经 `ChildTurn.seed` → `CatalogInput.seed` → `ApprovalOptions.seed` 注入子回合 `State`；其他回合传缺省值。`sessionGoal` G1 可复用同一入口 |
| 审查 | `packages/bot/src/index.ts`：`subAgent` 在每次询问与自动模式下按「消耗算力」请主人授权，分叉任务的理由写明会把当前对话上下文整段交给子代理 |
| 前端 | `agent/conversation.vue` 读 `localStorage.codaSubagentForkPreview` 写入 Work 回合的 `subagentForkPreview`；`agent/menu.vue` 子 Agent 列表给分叉子代理标「分叉」；`@coda/contracts` 的 `AgentSubAgent` 增加 `context`、`forkedFrom` |

已知限制：

- 本回合运行中由输出宿主写入的 pending 行（本回合用户消息的 `codaUserMessage`、`codaRequestReceipt` 等）在合并视图里挂在内核末叶之后，不在复制区间内；子会话页面里本回合那条用户消息不显示附件与提及等页面信息，模型可见内容不受影响。
- 快照行的 `timestamp` 统一改为复制时刻。
- 子会话建档后才写快照，写入失败时会留下一个状态为 `error` 的空子会话，与 `fresh` 子会话中途失败的表现一致。

**跨立项落地顺序**：F1 属第二批，须先于 `sessionGoal` 的 G1 合入（两者共用 `TurnApproval` 初始污点入口），且与 `plan/codabotAndCliHardening` 改 `approval/mod.rs` 的 PR 串行；第一批（`memorySidecarExtractor` 的 M4a、`remoteDesktop` 的 RD1a）与本立项互不冲突，可先行；F2、F3 不受批次约束，但不早于 F1。

---

## 6. 与其他立项的交叉

| 立项 | 交叉点 | 约定 |
| --- | --- | --- |
| `plan/sessionGoal` | 都需要「以初始污点创建 `TurnApproval`」（该立项为 `CatalogInput` 增加初始污点布尔） | F1 先于 G1 落地：由 F1 在 `CatalogInput` / `ApprovalOptions` 提供统一的初始污点与本机内容指纹入口，G1 直接复用，不各写一份；`AGENTS.md` 统一条文由先合入者补入 |
| `plan/memorySidecarExtractor` | 分叉子会话里有复制来的快照行 | 该立项 `M-D14` 首期只对桌面 Coda Bot 与 Harness 的主人交互回合启用旁路提取，子回合不在范围内；本立项另让分叉子回合跳过压缩提取（§4「记忆」），旁路无需额外处理。M4a 在第一批、M4b 在第三批，与 F1 无顺序依赖 |
| `plan/codabotAndCliHardening` | `PR-CB-14`、`PR-CB-15`、`PR-CB-17` 改 `approval/mod.rs`（`PR-CB-17` 另改 `driver/tools.rs`） | 与 F1 串行合入，先合者负责后者的同步 |

跨立项批次（各立项文档一致）：

- 第一批（互不冲突）：`memorySidecarExtractor` 的 M4a + `remoteDesktop` 的 RD1a。
- 第二批（共用 `TurnApproval` 初始污点入口，且须与 `plan/codabotAndCliHardening` 改 `approval/mod.rs` 的 PR 串行）：`subagentFork` F1 → `sessionGoal` G1。
- 第三批：`memorySidecarExtractor` 的 M4b 与 `remoteDesktop` 的 RD1b（验收后再决定是否续投 RD1c+）。

---

## 7. 已拍板（维护者 2026-12-07）

| 序号 | 事项 | 结论 | 落点 |
| --- | --- | --- | --- |
| 1 | 分叉子回合内是否允许 `fresh` 委派 | **A. 拒绝**：分叉子代理只做手头子问题，分叉子回合内一切 `subAgent` 拒绝；日后有需求再放开 | `F-D6`、§1.4、§5 F1 |
| 2 | `subAgent` 在 `reviewToolCall()` 的登记 | **A. 补登记为「消耗算力」**：自动模式下仍需授权（与现状兜底行为相同），授权卡标明 `fork` | `F-D12`、§3 审查行 |
| 3 | AGENTS.md「工具化与 MCP」例外登记 | **A. 按统一条文登记**：`subAgent` / `report` 归入「会话内控制与编排原语」例外，条文三个立项共用、先合入者补入 | `F-D12`、§4「对外 MCP」、§3 文档行 |
| 4 | 在线网关缓存键语义 | **B. 网关新增只作缓存用的请求头**，`x-coda-session-id` 保持子会话；网关就绪前先按 **C**，F2 只做离线 Responses | `F-D7`、§5 F2 |
| 5 | 预览开关通道 | **A. 前端 `localStorage.codaSubagentForkPreview`** 经顶层 Work 回合 `TurnInput` 布尔字段带入，不进 `settings.json` | `F-D10` |

---

## 8. 评审意见处理记录

### 8.1 第一轮评审处理记录

| 级别 | 评审意见 | 处理 | 落点 |
| --- | --- | --- | --- |
| P0 | 快照从 `compaction`（含）开始会丢掉 `firstKeptEntryId` 起的保留尾部；`appendHost` 重编号后 `firstKeptEntryId`、`context_edit.targetId`、`usage` 的 `parentId` 引用失效，内核祖先校验不通过 | **采纳**。起点改为 `firstKeptEntryId`，建立旧→新 `id` 映射表改写全部引用字段，复制来的 `usage` 行剔除 | `F-D2`、`F-D3`、§4「压缩」 |
| P0 | 「工具列表与父回合完全相同」做不到：子回合目录按子 Profile 计算并取交集，`harnessRemote` 对子回合一律不展开；强行对齐会突破 `harnessRemote` 信任边界 | **采纳**。删除「完全相同」的承诺，明确不为缓存放开任何工具；缓存命中只在无此类工具时成立，F2 先实测顺序 | `F-D4`、§1.3、§1.4、§5 F2 |
| P1 | `subAgent` 未在 `reviewToolCall()` 登记，原文「风险类别不变」不成立 | **采纳**。改写现状描述，登记方式列为待确认，授权卡标明 `fork` | §1.1、§3 审查行、§7 第 2 条 |
| P1 | AGENTS.md 只登记 `harnessRemote` 一个例外，原文「不构成例外扩张」不准确 | **采纳**。改为已有未登记偏离，列为待确认 | §4「对外 MCP」、§7 第 3 条 |
| P1 | 缓存键来源写错：`desktop/execution.rs:393` 是 `RunTarget.sessionId`，`driver/operation.rs:88,270` 用于内核会话中止与压缩；实际来源为 `driver/mod.rs:159`，离线路径还有 `x-session-id`；`ModelRequest` 属内核，不能改 | **采纳**。更正依据，拆分改为 `codaKernel` 传输层按会话映射，不动内核类型与操作层会话 ID；`docs/readme.md` 条目同步改为「不改内核」 | §1.1、§1.4、`F-D7`、§3 |
| P1 | 用落盘文件定位「发起消息的父节点」不可靠：运行中权威历史在内核，`Delegation` 没有历史句柄 | **采纳**。改为经 `NativeHistory::view()` 取快照、按 `toolCallId` 定位，`Delegation` 带入只读句柄 | `F-D2`、§3 |
| P1 | 分叉指令另写 `user` 行会与 `ChildTurn.prompt` 写入的首条 `user` 重复 | **采纳**。分叉指令走 `prompt` | `F-D3` |
| P1 | 污点继承的结构与接入点写错：`catalog/state.rs:133` 是每次审查被覆盖的 `TrustedReviewContext.tainted`，真实状态在 `TurnApproval` 的 `State` | **采纳**。写明 `State.tainted` / `State.local`，经 `ApprovedCall` 导出、`CatalogInput` → `ApprovalOptions` 注入，并说明只继承当前回合状态 | §1.1、`F-D8` |
| P1 | 预览开关做法与现有惯例不符：子回合 `req` 为 `None` 拿不到 `TurnInput`，`descriptors()` 读不到开关，开关翻转改变 Schema | **采纳**。分叉只允许顶层回合发起，开关在构造 `Delegation` 时带入，`executeTasks` 独立校验；写明开关翻转打断缓存可接受；通道选择列为待确认 | `F-D6`、`F-D10`、§7 第 5 条 |
| P1 | 深度限制与 `subAgent` 说明「further delegation」矛盾 | **采纳**。分叉只能由顶层回合发起，说明中补「fork 子代理不能再分叉」 | `F-D6`、§3 |
| P1 | `tools/entries.rs:254` 引错，那里是团队成员的 `inheritsWorkMemory`；记忆提取是否重复未核实 | **采纳并补核**。可见性依据改为 `tools.rs:277`；已核实子回合沿用父 `Resources`、压缩时会提取，改为分叉子回合不装配提取 | §1.1、§4「记忆」、§6 |
| P1 | `docs/sessionGoalDesign.md` 在本分支不存在，链接悬空；其他立项分支的交叉点未核实 | **采纳并补核**。改为注明所在立项分支、不再链接；已核对 `plan/sessionGoal` 的 `G-D9`/`G-D11`、`plan/memorySidecarExtractor` 的 `M-D14`、`plan/codabotAndCliHardening` 的 `PR-CB-14`/`15`/`17` 落点 | 头部、§4、§6 |
| P2 | 原待决事项「`codaRuntimeContext` 是否重复」与「`child:true` 是否改变系统提示词」可在源码结案 | **采纳**。两条移入现状与边界，删除原待决事项 | §1.1、§4「运行时上下文」 |
| P2 | 「不接受 `modelId`、`thinkingLevel` 覆盖」多余，`subTaskProps` 本无这两个字段 | **采纳**。删除该约束，改为沿用现状 | `F-D4` |
| P2 | `profile.rs` 路径、`:155` 行号、`createWork` 漏写 `thinking_level_change` | **采纳**。逐条更正 | §1.1 |
| P2 | 「会话文件上限」实际存在（128 MiB，`EFBIG`） | **采纳**。引用具体上限 | §1.1、§4「体积」 |
| P2 | 前端没有「子代理卡片」组件 | **采纳**。落点改为 `agent/menu.vue` 的子 Agent 列表 | §1.1、§3 |

### 8.2 第二轮评审（源码复核，2026-12-07）处理记录

| 序号 | 评审意见 | 核实 | 处理 | 落点 |
| --- | --- | --- | --- | --- |
| 1 | 复制 `[firstKeptEntryId .. leaf]` 时，指向区间之前旧条目的 `context_edit` / `label` 会让子会话加载报 `unknown entry reference`；`branch_summary.fromId` 同理；更早的 `compaction` 行应跳过 | **成立**。`crates/codaKernel/src/session.rs:184-213` 为本仓适配 crate，`Session::push` 校验 `parentId`、`targetId`、非 `"root"` 的 `fromId` 与 `firstKeptEntryId`；`driver/projection.rs:5-26` 本就不选区间内更早的 `compaction`，`context_edit` 只作用于选中行 | **采纳**。新增 `F-D11`：目标不在映射表的 `context_edit` / `label` 剔除，`fromId` 改 `"root"`，更早 `compaction` 剔除；末次 `firstKeptEntryId` 改指区间首个写入行（区间首行被剔除时仍成立）。全部在宿主侧完成，不改内核 | `F-D11`、§1.1、§1.4、§3 建档步骤、§4「压缩」「引用完整」、§5 F1 |
| 2 | 自定义行 `data.messageId` 须随 `id` 同步改写，`codaRequestReceipt` 可剔除 | **部分成立，按实改写**。`history/work/messages.rs` 只含 `codaUserMessage` / `codaAttachments` / `codaRelay` / `codaDirectTalk` 与 `codaStatusReply(Source)` 的 `data.sourceMessageId`；`codaRequestReceipt` 由 `desktop/execution/output.rs:55` 写入、`history/work/mod.rs:210-215` 汇总为请求收据，五类同组处理见 `history/work/delete.rs:221-235` | **采纳**。`messageId` 与 `sourceMessageId` 在映射表中则改写，否则整行剔除；`codaRequestReceipt` 一律剔除 | `F-D11`、§1.1、§3 建档步骤、§4「页面投影」、§5 F1 |
| 2a | （复核补充）会话级行按「末条生效」读取，原样复制会覆盖子会话名称、模型与思考级别，`codaSubAgent` 会混入子会话子 Agent 列表 | **成立**。`history/work/mod.rs:128-135,284-321,326-330` | **补入**。`session_info`、`model_change`、`thinking_level_change`、`codaReasoning`、`codaSubAgent` 一并剔除 | `F-D11`、§1.1、§4「页面投影」、§5 F1 |
| 3 | §7 五项拍板：1A、2A、3A（统一 AGENTS 条文）、4B（网关就绪前 C）、5A | — | **采纳**。§7 改为「已拍板」；`F-D6`、`F-D7`、`F-D10` 改写为结论，新增 `F-D12`（审查登记与暴露面），§4 写入统一 AGENTS 条文；同步把 §1.1 `reviewToolCall()` 与 `approval/` 行号更正到 `origin/dev` | `F-D6`、`F-D7`、`F-D10`、`F-D12`、§3、§4、§5、§7 |
| 4 | 写明跨立项落地顺序：F1 在第二批、先于 `sessionGoal` G1，与 `plan/codabotAndCliHardening` 改 `approval/mod.rs` 的 PR 串行 | — | **采纳**。F1 负责提供统一初始污点与指纹入口，G1 复用 | `F-D8`、§5「跨立项落地顺序」、§6 |
