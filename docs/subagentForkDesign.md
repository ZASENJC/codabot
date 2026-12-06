# 分叉子代理（Subagent Fork）立项设计

> 状态（2026-12-07）：**F0 立项设计草案（规划中 · 未实施）**。本立项分支只含设计文档与索引条目，尚未进入源码实现、构建验证或实机验收；决策 `F-D1`～`F-D10` 待维护者确认。
> 权威边界：全仓通用红线与立项分支流程服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、C3 会话契约与工具登记服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，对话回合与权限审查服从 [`docs/botMode.md`](./botMode.md)，上下文压缩服从 [`docs/memoryAndContext.md`](./memoryAndContext.md)。与 [`docs/sessionGoalDesign.md`](./sessionGoalDesign.md)（持久化会话目标，规划中）共用「跨回合污点继承」原语，见 §6。

---

## 1. 立项定位

### 1.1 现状

`subAgent` 是 Work 入口（含以 `Entry::Work` 运行的 Harness、Science 会话）的委派工具，由 `crates/codaRuntime/src/delegation/` 执行：

| 事实 | 源码依据 |
| --- | --- |
| 只对 Work 入口可见；`report` 只对子会话可见 | `crates/codaRuntime/src/tools.rs:278-279`（`hostVisible`） |
| 子代理**不继承主对话历史**，父模型必须把上下文写进 `task`（≤ 24000 字符） | `crates/codaRuntime/src/delegation/tools.rs:110`（`task` 参数说明）、`:155` |
| 子会话是一个全新 `.jsonl`：头部 `parentSession` 指向父文件，再写 `codaReasoning`、`session_info`、`codaSubAgentInfo`、`model_change` | `crates/codaRuntime/src/history/storage.rs:203-237`（`createWork`）、`delegation/work.rs:14-34` |
| 子回合以 `Execution::child` 驱动：沿用父 `Resources`，Profile 经 `workChild()` 只多一个上报身份；工具集为父的 `tools` 加委派描述符 | `crates/codaRuntime/src/desktop/execution.rs:248-300`、`profile.rs:158-165`、`delegation/mod.rs:134-141` |
| 子回合 `ownerWords` 为空（`req` 为 `None`） | `crates/codaRuntime/src/desktop/execution.rs:493` |
| 子回合的 `TurnApproval` 从 `tainted: false` 开始，父回合污点不传给子回合 | `crates/codaRuntime/src/desktop/catalog/state.rs:133`、`approval/mod.rs:856` |
| 模型请求的缓存键取自会话 `history.id()`：在线网关读 `x-coda-session-id`，离线 Responses 直连另补 `prompt_cache_key` | `crates/codaRuntime/src/desktop/execution.rs:393`、`driver/operation.rs:88,270`、`crates/codaKernel/src/transport.rs:366-376,406-417` |
| 同一批多个任务经 `join_all` 并行；整批先校验后启动 | `crates/codaRuntime/src/delegation/tools.rs:221-253` |

### 1.2 问题

1. **上下文转述有损**：父代理已读过的文件、排查过的分支与用户原话，只能由模型重写进 `task`。转述漏掉关键约束时，子代理会重复探索或做错方向。
2. **重复付费**：子代理从零开始，要重新读一遍父代理读过的内容。
3. **缓存不共享**：子会话用自己的 `history.id()` 做缓存键，即使前缀相同也拿不到父会话的提示缓存。

### 1.3 目标

在 `subAgent` 上新增**分叉模式**：子代理以父会话当前分支的完整上下文为起点，只追加一条分叉指令，然后独立执行并把结论交回父代理。适合「同一上下文下并行尝试几条路」「把一个已摸清背景的子问题交出去」。

现有的全新模式（`fresh`）保持默认，行为不变。

### 1.4 不做

- 不改 `codacli`（NoHumanCode）内核与 C3 线协议；分叉在宿主侧复制历史行完成。
- 不给 Bot 单聊、群聊、例行任务、外部连接器、对外 `/mcp` 增加委派能力（现状即无 `subAgent`，本立项不扩面）。
- 不做分叉的分叉（深度固定为 1）。
- 不做分叉结果自动合并回父分支；结果只以工具结果的形式交回。

---

## 2. 关键决策（`F-D1`～`F-D10`，草案）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `F-D1` | 工具形态 | 不新增工具名。`subAgent` 每个任务项新增可选字段 `context: "fresh" \| "fork"`（缺省 `fresh`）；`fork` 与 `team`、`taskId`、`contextId` 互斥，整批校验时拒绝混用 |
| `F-D2` | 快照范围 | 复制父会话**当前分支**从最近一次 `compaction`（含）到「发起本次 `subAgent` 调用的 assistant 消息的父节点」为止的行；不含这条 assistant 消息本身，避免出现没有配对 `toolResult` 的 `tool_use` |
| `F-D3` | 子会话格式 | 仍用 `createWork` 新建独立 `.jsonl`（`parentSession` 不变）；`codaSubAgentInfo.data` 增加 `context:"fork"` 与 `forkedFrom:{file,leafId}`；快照行原样追加，`id`/`parentId` 链重新编号以保持树结构自洽；随后追加一条 `user` 分叉指令（含任务名、任务正文与「完成后直接给出结论」的固定说明） |
| `F-D4` | 模型与工具一致 | 分叉模式**不接受** `modelId`、`thinkingLevel` 覆盖，强制与父回合相同；子回合的工具描述符列表与顺序必须和父回合完全相同（含 `subAgent` 本身），以免破坏提示缓存前缀 |
| `F-D5` | `report` 与结果 | 分叉子回合不追加 `report` 描述符（否则工具列表变化会打断缓存）；结论以子回合最终文本经现有 `finalText` 路径交回父代理 |
| `F-D6` | 深度限制 | 分叉子回合里 `subAgent` 描述符保留（保持缓存一致），但执行时拒绝 `context:"fork"`；`fresh` 是否允许在分叉子回合内使用，随 F1 实测决定，缺省拒绝 |
| `F-D7` | 缓存键 | 分叉子回合的模型请求沿用**父会话**的缓存键（`x-coda-session-id` / `prompt_cache_key`），会话存储与审计仍用子会话自己的 `id`。需要在驱动层把「缓存键」与「会话 ID」拆成两个字段；在线网关是否把 `x-coda-session-id` 同时用于计费或会话追踪须先核实（待核实，见 §7） |
| `F-D8` | 权限与污点 | 每个分叉子回合仍创建独立 `TurnApproval`，`ownerWords` 仍为空；但父回合截至分叉时的**污点状态与本机内容指纹**必须继承给子回合，因为快照里已含不可信或本机内容 |
| `F-D9` | 并发与取消 | 沿用现有 `join_all` 与 `cancel.child_token()`；同批多个分叉各自复制同一快照，互不共享写入；父回合停止时全部分叉随之取消 |
| `F-D10` | 预览开关 | 未完成实机验收前，`context` 字段只在本机主人回合且前端打开 `localStorage.codaSubagentForkPreview === "1"` 时出现在 `subAgent` 参数 Schema 中；开关经 `TurnInput` 非特权布尔字段告知宿主，受限设备与非主人回合一律忽略 |

---

## 3. 执行流程

```mermaid
sequenceDiagram
  participant P as 父回合（Execution::drive）
  participant D as Delegation::executeTasks
  participant H as HistoryDirectory
  participant C as 分叉子回合（Execution::child）
  P->>D: subAgent({tasks:[{name, task, context:"fork"}]})
  D->>D: 整批校验（互斥字段、深度、预览开关）
  D->>H: 读父分支快照（compaction..发起消息父节点）
  D->>H: createWork + 追加快照行 + 分叉指令
  D->>C: run(history, 父 tools、父模型、继承污点与指纹、父缓存键)
  C-->>D: 最终文本 / 状态 / usage
  D-->>P: tasks 结果（与 fresh 同结构）
```

落点：

| 层 | 文件 | 改动 |
| --- | --- | --- |
| 参数与校验 | `crates/codaRuntime/src/delegation/tools.rs` | `subTaskProps` 增加 `context`；`executeTasks` 校验互斥与深度 |
| 快照与建档 | `crates/codaRuntime/src/delegation/{mod,work}.rs`、`history/storage.rs` | `workTask` 分出 `forkTask`；`WorkChild::create` 接受快照行；`createWork` 写入 `context`/`forkedFrom` |
| 回合装配 | `crates/codaRuntime/src/desktop/{execution,children}.rs` | 分叉子回合跳过 `report`、继承污点与指纹、传入父缓存键 |
| 驱动 | `crates/codaRuntime/src/driver/operation.rs`、`crates/codaKernel/src/transport.rs` | 缓存键与会话 ID 分离（`F-D7`） |
| 审查 | `crates/codaRuntime/src/approval/mod.rs`、`packages/bot/src/index.ts` | `TurnApproval` 支持以初始污点与指纹创建；`reviewToolCall()` 对 `subAgent` 的风险类别不变，`context:"fork"` 在污点回合内与 `fresh` 同等处理 |
| 前端 | `apps/desktop/web/src/components/agent/`（子代理卡片） | 子会话卡片标注「分叉」，展示 `forkedFrom` 来源 |
| 文档 | `crates/codaRuntime/readme.md`、`docs/botMode.md` | 同步 `subAgent` 两种模式说明 |

---

## 4. 一致性与边界

- **父分支变化**：快照在分叉时一次性复制，之后父会话切分支、删消息或压缩，都不影响已分叉的子会话；子会话删除沿用现有子会话删除联动。
- **压缩**：快照从最近一次 `compaction` 开始，子会话打开即包含摘要；子回合 `autoCompact` 沿用现行规则（`execution.rs:662`）。
- **体积**：快照最多是父会话当前上下文窗口内的内容；不额外限长，但写入前按现有会话文件上限校验，超限时该任务返回 `error`，不截断。
- **记忆**：分叉子回合的 `memory` 工具可见性与现有子代理一致（`tools/entries.rs:254`）；记忆提取需跳过分叉指令与复制来的快照行，避免同一内容被提取两次（与 `plan/memorySidecarExtractor` 对齐）。
- **会话目标**：分叉子回合不得创建会话目标（`docs/sessionGoalDesign.md` `G-D11`）。
- **对外 MCP**：`subAgent` 现状不经对外 `/mcp` 暴露（`hostVisible` 只对 `Entry::Work` 返回真），分叉依赖父对话上下文，同样不暴露；这与现有委派边界一致，不构成「一份实现多处对接」的例外扩张。

---

## 5. 分期

| 阶段 | 范围 | 关键验收 |
| --- | --- | --- |
| **F1：分叉核心（预览开关内）** | `context:"fork"` 参数与校验、快照复制与建档、模型与工具一致、跳过 `report`、深度限制、污点与指纹继承、前端「分叉」标注 | 分叉子代理能直接引用父会话已读内容而无需在 `task` 里转述；同批两个分叉并行互不干扰；父回合停止时分叉全部取消；父回合污点后分叉子回合的高风险操作逐次确认 |
| **F2：缓存共享** | 缓存键与会话 ID 分离，分叉子回合沿用父缓存键；在线网关与离线 Responses 两条路径实测 | 用量统计中分叉子回合首个请求出现缓存命中；计费与会话审计仍按子会话归属 |
| **F3：验收与去开关** | Windows / macOS 实机验收，删除预览开关，同步文档 | 维护者在自有环境验证通过 |

---

## 6. 与其他立项的交叉

| 立项 | 交叉点 | 约定 |
| --- | --- | --- |
| `plan/sessionGoal` | 都需要「以初始污点创建 `TurnApproval`」 | 由先实施的一方在 `approval/mod.rs` 提供统一构造入口，另一方复用，不各写一份 |
| `plan/memorySidecarExtractor` | 分叉子会话里有复制来的快照行 | 旁路提取跳过 `codaSubAgentInfo.context == "fork"` 子会话的快照部分 |
| `plan/codabotAndCliHardening` | `PR-CB-14`～`PR-CB-17` 改 `approval/mod.rs` 与 `driver/tools.rs` | 与本立项的 F1 串行合入，先合者负责后者的同步 |

---

## 7. 待决事项

1. **在线网关缓存键语义**：`x-coda-session-id` 是否只用于缓存路由。若网关同时用它做会话计费或限流，`F-D7` 需改为新增一个只作缓存用的请求头，由网关配合（网关是外部服务，本仓库只能提需求）。
2. **分叉子回合内是否允许 `fresh` 委派**（`F-D6`）。
3. **快照是否需要剔除宿主运行时上下文行**（`codaRuntimeContext`）：保留可保证缓存前缀一致，但子回合随后会按自己的 Profile 重新注入一条，需确认不会产生两份互相矛盾的会话信息。
4. **系统提示词一致性**：子回合 Profile 经 `workChild()` 置 `child: true`，需核实它不会改变系统提示词文本；若会改变，`F-D4` 的缓存前提不成立，F2 需同步处理。
