# 分叉子代理（Subagent Fork）立项设计

> 状态（2026-12-07）：**立项设计（规划中 · 已按评审修订，待维护者确认）**。本立项分支只含设计文档与索引条目，尚未进入源码实现、构建验证或实机验收；已按对照源码的独立评审修订（处理记录见 §8），需维护者拍板的事项见 §7。
> 权威边界：全仓通用红线与立项分支流程服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、C3 会话契约与工具登记服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，对话回合与权限审查服从 [`docs/botMode.md`](./botMode.md)，上下文压缩服从 [`docs/memoryAndContext.md`](./memoryAndContext.md)。与立项分支 `plan/sessionGoal` 的 `docs/sessionGoalDesign.md`（持久化会话目标，规划中，尚未进入 `dev`）共用「以初始污点创建 `TurnApproval`」的入口，见 §6。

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
| 回合污点与本机内容指纹存于 `TurnApproval` 内部 `State.tainted` / `State.local`，新建时为默认值；污点只由 `vps*` 远端终端类工具置位，只增不减、随回合结束消失 | `approval/mod.rs:150-161,309-312,853-856`、`approval/guard.rs:10-15` |
| `TurnApproval` 在 `catalog::open()` 中创建；`executeTasks` 拿到发起调用的 `ApprovedCall`，后者持有父回合的审查状态 | `desktop/catalog.rs:949`、`delegation/tools.rs:197`、`approval/mod.rs:783` |
| `subAgent` 未在 `packages/bot` 的 `reviewToolCall()` 中登记，走兜底规则（自动模式下按「没登记的工具」请求授权），也不在污点安全名单内 | `packages/bot/src/index.ts:1500,1537,1579` |
| 模型请求的会话标识来自 `history.id()`，经内核 `ModelRequest.session_id` 到达传输层：在线网关读 `x-coda-session-id` 自补缓存键；离线 Responses 直连另补 `prompt_cache_key` 与 `x-session-id` | `driver/mod.rs:159`、`crates/codaKernel/src/transport.rs:366-376,406-417` |
| 运行中的权威历史由内核持有，宿主经 `NativeHistory::view()` 读带 pending 的快照；`Delegation` 只持有 `directory` 与 `file`，没有历史句柄 | `history/native.rs:155-160`、`delegation/mod.rs:21` |
| 宿主追加行（`appendHost`）时重新分配 `id`、`parentId`、`timestamp`；会话文件上限 128 MiB，超限返回 `EFBIG` | `history/mod.rs:23,203-211,243-253` |
| 模型投影从最近一次 `compaction` 回溯到其 `firstKeptEntryId`，把这段保留尾部一并给模型；内核校验 `firstKeptEntryId` 必须是已存在的祖先 | `driver/projection.rs:7-18`、`crates/codaKernel/src/session.rs:206-212` |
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

- 不改 `codacli`（NoHumanCode）内核、内核 `ModelRequest` 类型与 C3 线协议；快照在宿主侧复制历史行完成，缓存键映射只在本仓库 `crates/codaKernel` 传输适配层做（`F-D7`）。
- 不给 Bot 单聊、群聊、例行任务、外部连接器、Coda 对话、对外 `/mcp` 增加委派能力（现状即无 `subAgent`，本立项不扩面）。
- 不做分叉的分叉；分叉只能由顶层 Work 回合（`Entry::Work { child: false }`）发起。
- 不为对齐缓存而在子回合放开任何现状对子回合关闭的工具（含 `harnessRemote`）。
- 不做分叉结果自动合并回父分支；结果只以工具结果的形式交回。

---

## 2. 关键决策（`F-D1`～`F-D10`）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `F-D1` | 工具形态 | 不新增工具名。`subAgent` 每个任务项新增可选字段 `context: "fresh" \| "fork"`（缺省 `fresh`）；`fork` 与 `team`、`taskId`、`contextId` 互斥，整批校验时拒绝混用 |
| `F-D2` | 快照来源与范围 | 经内核持有的运行中历史（`NativeHistory::view()`，需把只读历史句柄传入 `Delegation`）取父会话当前分支，不读落盘文件；按发起调用的 `toolCallId` 定位发起本次 `subAgent` 的 assistant 消息，快照截至它的父节点（不含该消息，避免未配对的 `tool_use`）。起点：有 `compaction` 时取最近一次 `compaction` 的 `firstKeptEntryId`（与 `driver/projection.rs` 的投影一致），没有时取分支首行 |
| `F-D3` | 子会话格式 | 仍用 `createWork` 新建独立 `.jsonl`（`parentSession` 不变）；`codaSubAgentInfo.data` 增加 `context:"fork"` 与 `forkedFrom:{file,leafId}`。快照行按原顺序写入，`id` 重新分配并建立旧→新映射表，`parentId`、`compaction.firstKeptEntryId`、`context_edit.targetId` 等所有引用字段一律经映射表改写；复制来的 `usage` 行剔除，避免子会话重复计算用量与费用。分叉指令不另写 `user` 行，经 `ChildTurn.prompt` 作为子回合首条 `user` 消息（含任务名、任务正文与「完成后直接给出结论」的固定说明） |
| `F-D4` | 模型与工具 | 模型与思考级别沿用现状（`subTaskProps` 本就无覆盖字段，`workTask` 固定用父模型），不新增参数。子回合工具目录仍按子 Profile 计算，不为对齐父回合放开任何工具；父回合展开了 `harnessRemote` 等对子回合关闭的工具时，工具列表必然不同，此时不承诺缓存命中 |
| `F-D5` | `report` 与结果 | 分叉子回合不追加 `report` 描述符；结论以子回合最终文本经现有 `run` → `reply.text` 路径交回父代理，结果结构与 `fresh` 相同 |
| `F-D6` | 深度限制 | `context:"fork"` 只接受顶层 Work 回合发起，任何子回合（含 `fresh` 子回合）里一律拒绝。分叉子回合内是否允许 `fresh` 委派待维护者确认（§7 第 1 条）；为保持工具列表一致，`subAgent` 描述符在分叉子回合保留、执行时按规则拒绝，并在 `subAgent` 说明中写明「fork 子代理不能再分叉」，避免模型看到的说明与行为矛盾 |
| `F-D7` | 缓存键 | F2 再做。分叉子回合的会话存储、审计与用量仍归子会话 `id`；只在 `crates/codaKernel` 传输层按会话做缓存键映射：分叉子会话的请求以父会话 `id` 作离线 Responses 的 `prompt_cache_key`，`x-session-id` 与 `x-coda-session-id` 是否同改取决于网关语义（§7 第 4 条）。不改内核 `ModelRequest`，不动 `driver/operation.rs` 中用于内核会话中止与压缩的会话 ID |
| `F-D8` | 权限与污点 | 每个分叉子回合仍创建独立 `TurnApproval`，`ownerWords` 仍为空，不继承「本轮都允许」与一次性许可。`executeTasks` 从发起调用的 `ApprovedCall` 导出父回合当前的 `tainted` 与本机内容指纹，经 `CatalogInput` → `ApprovalOptions` 注入子回合 `State` 初值；只继承发起分叉的当前回合状态，历史回合读过的远端内容进入快照后不带污点，与父会话后续回合的现状一致 |
| `F-D9` | 并发与取消 | 沿用现有 `join_all` 与 `cancel.child_token()`；同批多个分叉各自复制同一快照，互不共享写入；父回合停止时全部分叉随之取消 |
| `F-D10` | 预览开关 | 未完成实机验收前由前端本机开关 `localStorage.codaSubagentForkPreview === "1"` 控制，经顶层 Work 回合的 `TurnInput` 非特权布尔字段告知宿主，构造 `Delegation` 时带入（通道待维护者确认，§7 第 5 条）。开关打开时 `subAgent` 参数 Schema 才出现 `context`；`executeTasks` 另行独立校验开关与入口，开关关闭、非主人回合、受限设备或子回合一律拒绝 `context:"fork"`，不只靠 Schema 隐藏。开关翻转会改变工具 Schema，从而打断当次会话的提示缓存，可接受 |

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
  D->>H: createWork + 按映射表写入快照行（剔除 usage）
  D->>C: run(prompt=分叉指令，父污点与指纹初值，不追加 report)
  C-->>D: 最终文本 / 状态 / usage
  D-->>P: tasks 结果（与 fresh 同结构）
```

落点：

| 层 | 文件 | 改动 |
| --- | --- | --- |
| 参数与校验 | `crates/codaRuntime/src/delegation/tools.rs` | `subTaskProps` 按预览开关增加 `context`；`executeTasks` 校验互斥、入口与深度、开关；`subAgent` 说明补「fork 子代理不能再分叉」 |
| 快照与建档 | `crates/codaRuntime/src/delegation/{mod,work}.rs`、`history/storage.rs` | `workTask` 分出 `forkTask`；`Delegation` 带入只读历史句柄与开关；`WorkChild::create` 接受快照行并按映射表改写引用；`createWork` 写入 `context`/`forkedFrom` |
| 回合装配 | `crates/codaRuntime/src/desktop/{execution,children,catalog}.rs` | 分叉子回合不追加 `report`、`CatalogInput` 带入初始污点与指纹、不装配 `OutputHost.extraction`（§4「记忆」） |
| 审查 | `crates/codaRuntime/src/approval/mod.rs`、`packages/bot/src/index.ts` | `ApprovalOptions` 支持初始污点与指纹；`reviewToolCall()` 中 `subAgent` 的登记方式待维护者确认（§7 第 2 条），授权卡写明 `context:"fork"` 会把当前对话上下文整段交给子代理 |
| 传输（F2） | `crates/codaKernel/src/transport.rs` | 按会话的缓存键映射（`F-D7`） |
| 前端 | `apps/desktop/web/src/components/agent/menu.vue`、Work 回合输入 | 子 Agent 列表标注「分叉」并展示 `forkedFrom` 来源；读取预览开关并写入 `TurnInput` |
| 文档 | `crates/codaRuntime/readme.md`、`docs/botMode.md` | 同步 `subAgent` 两种模式说明 |

---

## 4. 一致性与边界

- **父分支变化**：快照在分叉时一次性复制，之后父会话切分支、删消息或压缩，都不影响已分叉的子会话；子会话删除沿用现有子会话删除联动。
- **压缩**：快照从 `firstKeptEntryId` 开始，`compaction` 行与其保留尾部都在内且引用已改写，子会话打开即满足内核祖先校验；子回合 `autoCompact` 沿用现行规则（`desktop/execution.rs:662`）。
- **运行时上下文**：快照里最近一条 `codaRuntimeContext` 随之复制；子回合按自己的正文比较，相同则不追加，不同时追加一条声明替代旧版本的说明，不会出现两份并存的有效上下文（`desktop/execution.rs:606-627`）。
- **体积**：快照不超过父会话当前模型可见内容；写入受会话文件 128 MiB 上限约束，超限时该任务返回 `error`，不截断。
- **记忆**：分叉子回合 `memory` 工具的可见性与现有 Work 子回合一致（`tools.rs:277`，`profile.ownerMemory()`）。子回合沿用父 `Resources`，压缩时会对含复制内容的摘要做记忆提取，造成同一内容重复提取；分叉子回合因此不装配 `OutputHost.extraction`。
- **会话目标**：分叉子回合不得创建会话目标（`plan/sessionGoal` 的 `G-D11` 已把子代理排除在启用范围外）。
- **对外 MCP**：`subAgent` 现状只对 Work 入口可见，不经 Coda 对话与对外 `/mcp` 暴露（`tools.rs:278`）；分叉依赖父对话上下文，同样不暴露。AGENTS.md「工具化与 MCP」只登记了 `harnessRemote` 一个例外，`subAgent` 是已有但未登记的偏离，是否补登记待维护者确认（§7 第 3 条）；本立项不扩大暴露面。

---

## 5. 分期

| 阶段 | 范围 | 关键验收 |
| --- | --- | --- |
| **F1：分叉核心（预览开关内）** | `context:"fork"` 参数与校验、经内核视图取快照、映射表建档、跳过 `report`、入口与深度限制、污点与指纹继承、跳过记忆提取、审查登记、前端「分叉」标注 | 分叉子代理能直接引用父会话已读内容而无需在 `task` 里转述；含 `compaction` 的父会话分叉后子会话可正常打开与续跑；同批两个分叉并行互不干扰；父回合停止时分叉全部取消；父回合污点后分叉子回合的高风险操作逐次确认；子回合内发起 `fork` 被拒 |
| **F2：缓存共享** | 传输层缓存键映射；先实测父回合无 `harnessRemote` 时子回合工具列表与顺序是否与父回合一致，不一致则调整子回合目录排序（不增删工具）；在线网关与离线 Responses 两条路径实测 | 用量统计中分叉子回合首个请求出现缓存命中；计费与会话审计仍按子会话归属 |
| **F3：验收与去开关** | Windows / macOS 实机验收，删除预览开关，同步文档 | 维护者在自有环境验证通过 |

---

## 6. 与其他立项的交叉

| 立项 | 交叉点 | 约定 |
| --- | --- | --- |
| `plan/sessionGoal` | 都需要「以初始污点创建 `TurnApproval`」（该立项为 `CatalogInput` 增加初始污点布尔） | 由先实施的一方在 `CatalogInput` / `ApprovalOptions` 提供统一入口，本立项在其上补本机内容指纹，不各写一份 |
| `plan/memorySidecarExtractor` | 分叉子会话里有复制来的快照行 | 该立项 `M-D14` 首期只对桌面 Coda Bot 与 Harness 的主人交互回合启用旁路提取，子回合不在范围内；本立项另让分叉子回合跳过压缩提取（§4「记忆」），旁路无需额外处理 |
| `plan/codabotAndCliHardening` | `PR-CB-14`、`PR-CB-15`、`PR-CB-17` 改 `approval/mod.rs`（`PR-CB-17` 另改 `driver/tools.rs`） | 与本立项的 F1 串行合入，先合者负责后者的同步 |

---

## 7. 待维护者确认

| 序号 | 事项 | 选项 | 推荐 |
| --- | --- | --- | --- |
| 1 | 分叉子回合内是否允许 `fresh` 委派（`F-D6`） | A. 拒绝，分叉子代理只做手头子问题；B. 允许，与现有 `fresh` 子代理可嵌套一致 | **A**：深度可控、成本可预期，日后有需求再放开 |
| 2 | `subAgent` 在 `reviewToolCall()` 的登记 | A. 补登记为「消耗算力」，自动模式下仍需授权（与现状兜底行为相同），授权卡标明 `fork`；B. 保持未登记、走兜底 | **A**：符合 AGENTS.md「新工具必须登记风险类别」，行为不变 |
| 3 | AGENTS.md「工具化与 MCP」例外登记 | A. 在 AGENTS.md 补登记 `subAgent`（只对 Work 入口、不进 Coda 对话与对外 MCP）为例外；B. 不改总纲，仅在本文说明 | **A**：消除已有偏离，避免总纲与现状不一致 |
| 4 | 在线网关缓存键语义（`F-D7`，网关为外部服务） | A. 确认 `x-coda-session-id` 只用于缓存路由，分叉子回合直接发父会话 `id`；B. 网关新增只作缓存用的请求头，`x-coda-session-id` 保持子会话；C. 在线路径不做缓存共享，F2 只做离线 Responses | **B**：计费与会话追踪不受影响；网关未配合前先按 C 交付 |
| 5 | 预览开关通道（`F-D10`） | A. 前端 `localStorage` 开关经顶层 Work 回合 `TurnInput` 布尔字段带入；B. 放进开发者设置的 `settings.json` 字段 | **A**：与现有本机预览开关的启用方式一致，验收后整段删除即可 |

---

## 8. 评审意见处理记录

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
