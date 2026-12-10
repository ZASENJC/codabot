# Coda Bot 群聊架构设计（无主持 / 实时共享房间）

> 状态：V1 阶段 0–3 代码与死代码退役已合入 `dev`（PR #82，含审查修复；Linux 编译、类型检查与路由清单校验通过，多模型实时群聊与桌面/接力实机交互验收待做）  
> 目标：彻底移除「群聊主持（Host LLM）/ Router」调度层，将 Coda Bot 群聊重构为**去中心化、实时共享上下文、成员自治、流式并发、带消息引用、独立队列、两段式防抖合并与抢占重定向**的原生群聊架构；同时把涉及底层的 5 项能力抽象为全仓通用基础设施，避免群聊私有补丁。

---

## 1. 背景与要根治的问题

旧架构把群聊实现为「隐形全能 Host LLM 通过 `messageBot` 工具调用成员 + 私有隔离线程 + 内存 `GroupBus`」，带来五个结构性缺陷：

1. **调度税与串行卡死**：每句群消息多出 2 轮 Host 推理（派发 + 收尾），且 `codacli` 内核串行执行工具，多成员被迫排队、耗时成倍放大，`postToGroup`/`waitGroup` 失效。
2. **主持喂剧本导致失真**：Host 改写 `messageBot.message`，常替成员预写套话并强加限制，成员沦为复读机。
3. **伪共享群聊**：成员跑在各自隔离的 `groups/<group>/<member>.jsonl`，看不到群里主人原话与同伴实时发言。
4. **成员配置被覆盖**：群聊用群级 `modelId` 强行覆盖成员自身模型并清空 `thinkingLevel`。
5. **交互体验断裂**：气泡头已有名字却自报家门；成员调用工具前无开场应答且旧前端吞掉工具前正文；并发回复缺少引用；重发计时错位；连发碎片消息炸群；成员干活期间无法边干活边回群消息。

---

## 2. 七条核心原则与决策清单（D1–D13）

### 2.1 七条核心原则

| 编号 | 原则 | 落地要求 |
| --- | --- | --- |
| **G-1** | **零主持 / 零 Router** | 删除 `BotSeat::GroupHost`、群聊 `messageBot` 派发、Host 收尾轮与任何 LLM 路由。显式 `@成员` 由宿主解析后零延迟直发。 |
| **G-2** | **未 `@` 全员并行自决** | 主人未 `@` 时经防抖合并后并行投递给全部群成员，由各成员模型根据自身角色/职责强门控自决是否回答；非职责范围直接 `[NO_REPLY]`，不留气泡。 |
| **G-3** | **真实、实时的共享群聊上下文** | 群主文件 `<group>.jsonl` 是唯一事实源（Room Log）。成员启动及工具执行后的后续步实时读取最新增量群消息。 |
| **G-4** | **成员完全使用自己的配置** | 每个成员使用自己卡片的模型、思考强度、上下文/输出上限、人设、工作区、插件/技能绑定与记忆，群聊不覆盖。 |
| **G-5** | **成员独立消息队列** | 每个成员有独立 FIFO 队列；运行期间收到的新消息（含同伴 `@自己`）排在队尾，当前回合结束后自动接续，不丢消息、不报忙错。 |
| **G-6** | **强制消息引用（Reply-To）** | 成员发出的每条群消息明确绑定所回应的目标消息，前端清晰展示引用条并支持点击定位原消息。 |
| **G-7** | **任务前必须先应答** | 成员决定回答且将调用工具时，必须先输出一句简短自然的应答立即上屏并写入 Room Log，再执行工具并产出最终结论；废除群聊「隐藏工具前正文」。 |

### 2.2 关键决策（D1–D13）

- **D1（12 人全并发）**：保持单群最多 12 人全并发；成员数 `> 6` 时在创建/加人页与群设置注明并发提示。
- **D2（成员队列 FIFO 逐条消费）**：不同来源触发项严格 FIFO 逐条出队，确保 `replyTo` 精确一对一；两段式防抖合并的同一主人连发批次指向末条 `replyTo`。
- **D3（级联护栏 + 明确中断原因）**：统一采用两道通用级联护栏——深度上限 **`4` 层**、单次主人消息总自动回复上限 **`48` 条**（入队即原子扣减额度，强行打断同样计入 `depth + 1`）；触发任一上限时，前端明确展示具体中断原因（`depthLimit` / `totalReplyLimit`）及手动继续方式。
- **D4（废弃 `directTo`，统一 `@`）**：删除群聊单独传话通道，右键成员 `@` 统一改为在输入框插入 `@名字 `。
- **D5（输入框永不锁死）**：发消息写盘即返回，成员回复期间主人随时可继续发新消息或 `@` 其他成员。
- **D6（接力自定义模型规则保持现状）**：维持全局红线（同账号接力禁调本机离线自定义模型）；群聊在接力模式下，绑了自定义模型的成员本次触发临时回退该账号默认在线模型，并在气泡角标温和提示。
- **D7（全宿主统一的成员级轻互斥）**：经通用 `ActivityRegistry` 协调单聊 / 群聊 / 定时 / QQ——后台调用（例行任务、单聊 `messageBot`、QQ）遇忙 `try_acquire` 立即返回 `409 EBUSY`（例行任务按 `busyRetryMs` 顺延，杜绝 AB-BA 死锁）；主人单聊页面直发提示忙态并支持可取消等待。
- **D8（保留群聊例行任务）**：群聊 `timers` 到点后直接投递进 `GroupRoom`（绕过防抖，按 `@` 直达或全员自决，使用成员自身模型，`botTimers.vue` 对群聊隐藏执行模型选择器）。
- **D9（两段式防抖：2s 请求前防抖 + 15s 未提交态掐断合并）**：同时解决快节奏连发与慢节奏补句（详见 §4.2）。
- **D10（强措辞职责自决 + 时效感知 + 锚定窗口）**：成员只拿到同伴名单（名字与 `@` 写法，用于 `@` 同伴与 `interruptGroupMember`，见 §4.7 第 5 条），不列同伴的人设与职责，强措辞打破模型过度服务惯性；成员出队与收尾前核对最新群进展，过期即简答或 `[NO_REPLY]`；上下文采用 20–30 条锚定窗口 + 滚动群纪要 + `room` 记忆。
- **D11（成员强行打断重定向 + 原队列过时标记）**：群成员经 `interruptGroupMember` 切断本群另一成员正在进行的任务并插队头注入新提示；对原队列早于本次打断的旧项打 `preempted: true` 标记（详见 §4.5）。
- **D12（短超时 `askUser`）**：在线群聊开放 `askUser`（例行任务关闭），经通用 `QuestionChannel` 超时能力设为 **`180s`（3 分钟）**；安全授权卡不可被同伴打断，`askUser` 卡片可被同伴 `interruptGroupMember` 关闭并注明打断者（详见 §4.6）。
- **D13（V1 折中 C1 + V2 演进 C2）**：V1 成员单循环直接干活，在多步工具链间隙经 `replyInGroup` 顺手回话（C1）；V2 在同一套队列骨架上扩展按需异步后台任务（C2），V1 预留 5 处缝隙（详见 §6）。

---

## 3. 五项下沉为全仓通用的底层基础设施

为避免给群聊写私有补丁，以下 5 项底层能力作为 `codaRuntime` 通用底座建设，供单聊、群聊、Work、Harness、Science 与未来 V2 后台任务共用：

1. **`Interactions` 通用超时与结算事件**：`QuestionChannel` 原生支持 `timeout: Option<Duration>`（单聊传 `None`，通道本身不设超时，仍只受 `askUser` 工具层现有的 1800s 超时约束；群聊传 `Some(180s)`），在 `interactions.rs` 为 `Slot::Question` 启用 `deadline`；任意卡片超时/取消/打断/回答统一发射 `questionSettled { callId, reason, interruptedBy?, taskId? }`；超时向 `askUser` 返回正常结果（`timedOut: true, skipped: true`，不走 `isError`），前端静默吸收已关卡片的竞态提交 `404`。
2. **`ActivityRegistry` 全局资源活动租约表**：按资源键（`memberFile` 等）统一替代散落的 `isSessionActive`、`hasActiveBotThreads`、`groupBus` 检查；支持 `try_acquire`（后台/定时/单聊 `messageBot` 立即 409）与可取消等待（页面直发），并在 V2 平滑拆分为「聊天槽 + 工作区写租约」。
3. **通用流式思考链过滤器（`ThinkingStreamFilter`）**：下沉到 `codaRuntime` 事件层，统一流式剥离原生 `Event::Thinking` 与文本混入的 `<think>`/`<thinking>`/`<thought>`、`vet_context:` 草稿前缀；群聊只需在其后挂载极薄的 `[NO_REPLY]` 首字门控。
4. **通用 `SnapshotStream` 订阅原语**：封装「单调 `eventId` + 先 `subscribe()` 再锁拍首帧全量快照 + 丢弃 `<= snapshotEventId` + 20s 心跳 + 30–50ms 合批 + `RecvError::Lagged` 自动重发快照」，慢网络绝不反压业务 worker。
5. **统一 `RoomMessage` 读写适配层 + 通用 `BotPolicy` 预热池 + 共享 `LocalFingerprints`**：
   - 将 `codaGroupMsg` 的 C3 v2 落盘与解析收口到单一适配模块，供历史、删除、摘要、`readBotChat`、记忆提取 5 个消费者共用；
   - `BotPolicy` 移除 JS 全局进度闭包改用 2–4 个预热 `PolicyWorker` 池；
   - `TurnApproval` 支持共享 `Arc<Mutex<LocalFingerprints>>`，同群并发成员实时互通本机外传指纹。

---

## 4. 群聊核心机制详细设计（V1）

### 4.1 持久化单写者 `RoomLogWriter` 与 C3 v2 格式

1. **唯一写者**：每个 `GroupRoom` 内仅有一个串行 `RoomLogWriter`（独占 `History` + `WriteGuard(Owner)`），所有对 `<group>.jsonl` 的写操作（主人发消息、成员 `memberAck`/`memberMidReply`/`memberReply`/`memberInterrupt`/`memberError`/`memberAborted`、改名、删消息）全部串行提交：
   - 临界区内单调分配 `seq`、严格串联 `parentId = current_leaf`（永不分叉）；
   - **严格提交序**：先 `History::appendHost` 原子落盘成功 → 更新 `latestSeq` → 释放写锁 → 广播事件与触发派发；
   - **锁序铁律**：严禁持有 `RoomStateLock` 或 `RoomLogWriter` 锁跨 `.await` 等外部事件或 `settled`；
   - 活跃 `RoomLog` 追加单行时跳过 O(N) 全树复查，仅做单行校验；空闲 30s 自动释放 `WriteGuard(Owner)`，`DELETE /api/bot/remove` 前调用 `evictIfIdle` 同步卸载（活跃返 409）。
2. **C3 v2 落盘结构**：经 `History::appendHost` 落盘为 `type: "custom", name: "codaGroupMsg", data: { value: ... }`，包含 `seq`、`kind`、`runId`、`segmentId`、`speaker`、`target?`、`interruptedBy?`、`replyTo { id, seq, speakerName, preview, batchSeqs? }`、`mentions`、`content`、`tainted`、`cascadeRootId`、`cascadeDepth`、`modelFallback?`；主人消息写标准 `user` 行并附 `codaGroupUser`。

### 4.2 两段式消息防抖（2s 请求前防抖 + 15s 未提交态掐断合并）与 `@` 派发

仅作用于 `TriggerSource::Owner` 消息（`clientRequestId` 幂等去重在进入防抖前完成）；同伴 `@`、例行任务 `Timer`、`MemberInterrupt` 均绕过防抖直入队列。主人发出消息后**立即落盘 Room Log 并上屏（0 延迟手感）**：

1. **第一段：请求前防抖（`debouncing`，`2.0s` 静默滑窗 / `6.0s` 上限）**
   - 显式 `@` 且当前无待决批次 → **0ms 立即派发**给被 `@` 成员（`addressed = true`）；
   - 未 `@` → 纳入 `PendingBurst`，启动 `2.0s` 静默滑窗（封顶 `6.0s`）：
     - 窗口内连发未 `@` 消息 → 合并进同一批次并重置 2s 计时器；
     - 窗口内新消息含显式 `@`（或 `@所有人`/`@all`）→ **立刻提前结束防抖**，整批合并后仅派发给被 `@` 成员（未点名成员全程不被唤醒）；
     - 窗口内删除某条消息 → 从批次中剔除，剔空则静默取消派发。
2. **第二段：未提交态掐断合并（`uncommitted`，最长 `15s` 合并窗，每批最多重算 `2` 次）**
   - 成员收到主人批次开始向模型发请求后，在**尚未向群里放行任何可见正文、也尚未调用任何工具**之前，处于**未提交态（`uncommitted`）**；一旦开始流式吐字上屏或调用首个工具，即转入**已提交态（`committed`）**，不再因新消息强掐；
   - 若在批次首个消息发出后 **`15s` 内**、成员仍处于 `uncommitted` 思考中时，主人又补发了一句新消息：
     - **情况 A（新消息仍未 `@`）**：直接取消相关成员的未提交思考请求，将前后消息合并为同一批次（`replyTo` 更新为最新一条、`batchSeqs` 包含全批、`ownerWords` 合并），重新发起一次请求；
     - **情况 B（新消息显式 `@成员`）**：取消其他未点名成员的未提交思考（它们直接回到空闲），仅由被 `@` 成员带着前后合并的完整上下文重新发起请求。
   - 若成员已进入 `committed` 态（正在干活或已吐字），新消息绝不乱掐，正常排进该成员的 FIFO `MemberQueue`。
3. **`@` 解析与原子级联护栏（D3）**：
   - 忽略代码块与邮箱；按实时成员名表优先匹配 `@名字(cd-<uuid>)`/`@cd-<uuid>` 再按名字从长到短匹配；`@所有人`/`@all` 为全员 `addressed = true`；成员不可 `@` 自己；成员发言仅触发显式 `@` 的同伴，未 `@` 不广播。
   - 入队即原子校验并扣减同一 `cascadeRootId` 配额：`cascadeDepth <= 4`、`cascadeReserved[rootId] <= 48`（`skipped`/删除/淘汰时退还额度，`activeCount == 0` 时清理）；超限广播 `groupCascadeInterrupted { rootId, reason: "depthLimit" | "totalReplyLimit", limit, droppedMembers }`，前端明确展示具体中断原因及手动继续指引。

### 4.3 实时共享上下文、锚定窗口与滚动群纪要

1. **纯内存成员回合 + 工具边界实时注入**：
   - 成员单次回合跑在 `History::newMemory` + `Kernel::memoryOnly`；
   - 包装 `ToolHost::execute`，每次工具执行完成即将返回 `ToolResult` 前（`request_required == true`），拉取 Room Log `(lastSeenSeq + 1 ..= latestSeq)`，过滤 `ownEntryIds`（本轮自写 `memberAck`/`memberMidReply` ID，绝不漏消息与自回声），以 `SteeringMessage::Custom { custom_type: "codaGroupLiveUpdate", display: false }` 写入 `TurnInput`；纯生成无工具阶段绝不向 `TurnInput` 推送（杜绝幽灵续轮）；
   - `<group_live_updates>` 区分 `memberAck`（处理中）、`memberMidReply`（中途回复）与 `memberReply`（已回复 `#N`）；期间成员名表有变化（改名、加人、移出）时一并附上新的 `<group_members>`（§4.7 第 5 条）。
2. **锚定窗口 + 滚动群纪要 + `room` 记忆（D10）**：
   - 默认投影最近 **20–30 条**并按块锚定截断（超 40 条整体前移一档，保护 Prompt Cache）；更早历史由后台按冷却维护 `codaGroupSummary` 滚动纪要并配合 `room` 记忆检索；
   - `GroupRoom` 级共享 `owner` + `room` 置顶记忆快照；非视觉模型遇图片附件降级为文本占位。

### 4.4 首字门控、`segmentId` 多步转正与折中 C1 中途回话（`replyInGroup`）

1. **极简 `[NO_REPLY]` 门控（挂在通用 `ThinkingStreamFilter` 之后）**：
   - 缓冲态暂存过滤后的首段正文（不提前发 `memberStreamStart`），按 `char` 逐字符比对 `[NO_REPLY]` 前缀，**首字不匹配即 0ms 放行**；
   - **允许 `[NO_REPLY]` 跳过的统一条件**（须尚未落盘 `memberAck` 且未调工具）：`addressed == false`（未 `@` 广播）**或** `trigger.preempted`（早于打断的旧队列项）**或** `trigger.seq <= prevTurnLastSeenSeq`（上一正常收束回合已看过）；
   - 一旦落盘 `memberAck` 或调过工具，关闭 `[NO_REPLY]`（防双成员互让死锁）；`allSkipped` 仅在 `skippedCount == expectedTargets.len() && failedCount == 0` 时下发。
2. **`segmentId = "{runId}:{step}"` 原地转正**：
   - Step 0（首次工具前）：流式在主气泡展示，步末有 `ToolCall` → 落盘转正为 `memberAck`，无 `ToolCall` → 落盘转正为 `memberReply`；若模型未说话直接调工具 → 宿主立刻建带 `replyTo` 与实时工具动作的占位气泡；
   - Step `k >= 1`（工具链中间步）：普通中间步正文暂显在活跃进度折叠区（`phase: "stepDraft"`），仅最终无 `ToolCall` 步升格转正为 `memberReply` 落盘；
   - 已 `memberAck` 后失败或取消 → 由唯一终态守卫 `terminalWritten` 落盘 `memberError` / `memberAborted`；重启后对无终态遗留 `memberAck` 标为「已中断」。
3. **折中 C1：干活中途顺手回话 `replyInGroup(content, replyToSeq?)`**：
   - 仅群成员多步工具链可用（`content` ≤ 500 字，单回合最多 6 次）；强校验 `replyToSeq` 必须指向本群存在、未删且非本人的消息（缺省指本轮原触发）；
   - 经 `RoomLogWriter` 落盘 `memberMidReply`，同步记入 `ownEntryIds`（后续出错不回滚）；含 `@同伴` 走级联护栏、带污点标 `tainted: true`；
   - **极简去重（模块零耦合）**：成员出队某条 `trigger` 时，若本成员刚发过 `replyToSeq == trigger.seq` 的 `memberMidReply`，直接跳过出队并结算配额，无需跨模块追踪防抖窗。

### 4.5 成员强行打断与重定向同伴任务（`interruptGroupMember`，D11）

1. **工具契约**：`interruptGroupMember(member, reason, instruction)`（仅群成员开放，禁打断自己，不干涉 `RoomDebounce`）。`member` 取同伴名单（§4.7 第 5 条）中的写法：`名字`、`名字(cd-<uuid>)` 或 `cd-<uuid>`，宿主按与 `@` 解析相同的实时成员名表解析为成员文件；重名未带 `cd-<uuid>`、无匹配或指向已移出成员时直接返回错误，绝不猜测目标。
2. **单 `MemberWorker` 串行不变量与时序**：
   - **Step 1（状态锁内 CAS）**：目标 `idle` 或仅排队未启动 → 不计级联打断，按高优先级入队返回 `status: "targetIdleQueued"`；目标处于 `waitingPermission`（安全授权卡）→ 拒绝打断；目标处于 `waitingAskUser` → 允许打断并通过通用 `questionSettled { reason: "interrupted", interruptedBy }` 关窗；按 `activeRunId` 做 CAS 防并发双杀。
   - **Step 2（公开留痕 + 同临界区打标与 `push_front`）**：经 `RoomLogWriter` 落盘 `memberInterrupt` 拿到 `interruptSeq`；立即在 `RoomStateLock` 内把目标队列中早于 `interruptSeq` 的旧项统一标 `preempted: true`（附 `preemptedBy: { interruptSeq, byName, reason }` 提示语，保留不丢），将新提示 `push_front` 进队头，标记 `active.interruptedBy` 并触发 `memberCancel.cancel()`。
   - **Step 3（无锁等待收束，永不并发双回合）**：旧回合自身退出清理路径（受 `terminalWritten` 守卫）是 `memberAborted (interruptedBy)` 的唯一写者；旧回合真正退出并释放 `ActivityRegistry` 租约后，该成员唯一的 `MemberWorker` 才出队执行队头新提示。调用方无锁最多等 3s 观察收束（收束返回 `interruptedAndRestarted`，超时仅返回 `interruptSentUnwinding`）。
3. **统一护栏与权限**：打断直接计入通用 `cascadeDepth + 1 <= 4` 与 `totalReply <= 48`（不另建第三套限额表与冷却表）；重启回合 `ownerWords` 为空；权限按全仓统一的 `reviewToolCall` / `reviewTaintedTurn` 体系执行（`ask` 模式弹确认卡，`auto` 模式无污点放行、带污点弹确认卡，并传染污点）。

### 4.6 群聊短超时 `askUser` 与 `BotChannel::GroupRoom`（D12）

- 新增 `BotChannel::GroupRoom { device, localClient, hasQuestion }`（在线群聊 `hasQuestion = true`，群定时任务 `false`，天然隔离 `harnessRemote`/`mailbox`/`updateGoal`/`workbench`），所有群成员 `QuestionChannel` 的 `Owner.directory` 统一为 `~/.coda` 对齐 `/api/agent/answer`。
- 直接复用 §3 的 `Interactions` 通用超时能力传入 `Some(180s)`，超时无报错降级并自动关窗；卡片带成员头像、名字与 `replyTo`，点跳过/取消仅影响该成员本次提问；主人提交的内置 `askUser` 回答照常验签记为本轮 `ownerWords`。

### 4.7 群成员系统提示词设计

1. **去自报家门**：去掉 `introduce yourself`，明确界面已显示头像和名字，严禁正文开头写 `我是XX：`、`XX：`。
2. **强措辞职责自决门控（`addressed == false` 时注入，不暴露同伴的人设与职责）**：打破通用助手惯性，明确默认动作是 `[NO_REPLY]`，仅当明确命中自己名字、人设职责或绑定工作区时才认领；绝不越界热心代劳、给半吊子建议或回复「这不归我管但你可以…」。
3. **时效感知**：出队或收尾前核对最新群消息（特别是带 `preempted` 标记的旧项），发现主人已换话题、取消或推翻原前提时简短表态或 `[NO_REPLY]`，绝不按过期前提继续干活或 `@` 同伴。
4. **任务前必先应答 + 中途回话指引**：调工具前先输出一句简短自然应答（≤40 字）；多步任务中途遇实时追问可用 `replyInGroup` 顺手回应而不中断主任务。
5. **同伴名单（只给名字）**：每回合注入 `<group_members>`，列出除本人外的全部当前成员，每人只有名字与 `@` 写法（重名时附 `(cd-<uuid>)` 区分），不含人设、职责、模型与工作区；这是成员 `@` 同伴与调用 `interruptGroupMember` 的唯一目标来源，`botGroupMembers` 仍对群成员禁开（§4.8）。名单取自 `GroupRoom` 的实时成员名表；回合进行中发生改名、加人或移出时，在下一个工具边界随 `codaGroupLiveUpdate` 下发新名单（§4.3），已移出的成员不可再被 `@` 或打断。

### 4.8 安全红线、工具登记边界与跨端守卫

1. **工具边界与 6 处登记点**：
   - 群成员禁开：`messageBot`、`botGroupMembers`、`todoPlan`、`mailbox`、`harnessRemote`、`workspaceCfPreflight`/`workspaceCfDeploy`、`updateGoal`、`workbench`/`openInHarness`/`openInScience`；
   - 新增 `replyInGroup`、`interruptGroupMember` 同步登记：`tools.rs`（`hostReserved` + 仅 `BotChannel::GroupRoom` 可见）、`plugins/installer.rs`、`tools/entries.rs`、`delegation/team.rs`、`botToolLabels.ts`、`packages/bot/src/index.ts`（`autoTools` 排除 `interruptGroupMember` 并移入 `autoModeTools`；`taintSafeTools` 收录 `replyInGroup` 并排除 `interruptGroupMember`）。
2. **跨端与守卫**：`/api/bot/group/*` 列入 `routes/guard.rs` `pairedLocalOnly`（`Paired` 403）并在 `Platform::Phone` 本机拒绝；登记 `frontendApi.json`；`POST /api/agent` 拒收群聊文件返回 `400`；接力模式自定义模型成员临时回退账号默认在线模型并加角标（D6）；卡片按 `origin` 同源可点、异源只读提示。
3. **资源托管**：浏览器归属按 `ownerSessionId = "group:{groupId}:{memberFile}:{runId}"` 隔离，RAII Drop 守卫必关浏览器、必发 `memberStreamEnd`；全员 worker 纳入 `turns.shutdown`；删群/删成员/移出/改名/`workspaceSave` 均同步校验/通知 `GroupRoom`；队列满 16 条淘汰序：`最旧非 @ 广播` → `最旧成员级联 @` → 全为主人显式消息返 `429 QUEUE_FULL`。

---

## 5. 接口、无损重连与既有链路兼容

- **`POST /api/bot/group/send`**：`{ sessionFile, prompt, attachments?, clientRequestId }`，幂等去重、落盘即返回 `{ messageId, seq }`；前端乐观气泡按 `clientRequestId` 合并并按 `seq` 排序。
- **`GET /api/bot/group/events?file=<groupFile>&sinceSeq=<S>`**：基于通用 `SnapshotStream`（20s 心跳、先订阅再锁拍 `roomSync`、30–50ms 合批、`Lagged` 重发快照）。
- **`POST /api/bot/group/stop`**：`{ sessionFile, memberFile? }`，支持单成员或全群停止（清防抖/清队列），限时等待在途 worker `settled`。
- **5 个既有消费链路经统一 `RoomMessage` 适配层接入**：`history/work/messages.rs`（兼容旧记录、已删引用清 `preview`）、`history/work/delete.rs`（按 `replyTo.id` 删除 + 联动剔除防抖/队列 + 群聊禁用分支式 `startResend`）、`history/work/mod.rs` & `desktop/reads/bots.rs`（摘要与卡牌预览）、`registry/collab/messaging.rs`（单聊 `readBotChat` 可读新群）、`memory/slice.rs` & `SidecarExtractor`（过滤 `tainted` + 空闲提取 `room` 记忆与 `codaGroupSummary`）；停止向单聊刷 `codaGroupReport`。

---

## 6. V2 演进规划（演进 C2：按需异步后台任务）与 V1 预留

- **V2 模式**：轻/中任务成员继续直接执行（0 传话税）；显式重任务经 `startBackgroundTask` 丢给受管内存子任务，成员聊天槽位立即释放回 `idle`，随时通过 `checkBackgroundTask` / `steerBackgroundTask` / `cancelBackgroundTask` 监工，完成自动投递 `TriggerSource::TaskCallback` 回流队列。
- **V1 预留 5 处缝隙**：`TriggerSource` 含 `TaskCallback`、`BrowserOwner` 含 `runId`、`ActivityRegistry` 预留聊天槽/工作区写锁拆分、状态事件预留 `backgroundTasks[]`、卡片事件预留 `taskId?`。

---

## 7. 分阶段实施路线（V1）

- **阶段 0（通用底座起步与独立小 Bug）**：
  - 修复 `botProgress.vue` 重发计时错位与空格排版；落地无状态 `BotPolicy` 多 Worker 池与共享 `LocalFingerprints`。
- **阶段 1（5 项通用底座 + `GroupRoom` 核心 + 路由/链路）**：
  - 落地 `Interactions` 通用超时与 `questionSettled`、`ActivityRegistry`、`ThinkingStreamFilter`、`SnapshotStream`、`RoomMessage` 适配层；
  - 实现 `BotChannel::GroupRoom` 与 `crates/codaRuntime/src/groupRoom/`（`RoomLogWriter`、两段式 `2s/15s` 防抖、`MemberQueue`、`replyInGroup`、`interruptGroupMember` 与 `preempted` 标记、原子级联护栏 4 层/48 条、`Shutdown`/浏览器回收）；
  - 完成 6 处工具登记、3 条 `/api/bot/group/*` 路由、守卫、`frontendApi.json`、群例行任务投递与 5 条既有消费链路接入。
- **阶段 2（提示词与前端群聊体验）**：
  - 落地 `packages/bot` 群成员提示词（去自报家门、强措辞职责自决、时效感知、任务前必先应答、`replyInGroup` 与 `interruptGroupMember`）；
  - 前端接入群事件流 + `roomSync`：多成员并发流式气泡、`segmentId` 原地转正、强制引用条与点击定位、`memberAck`/`memberMidReply`/`memberInterrupt`、短超时 `askUser` 与并发授权卡、成员队列与单/全群停止、级联中断具体原因提示、隐藏群模型选择器、成员 >6 人提示、移动端接力适配。
- **阶段 3（全链路实测与退役清理）**：
  - 已完成死代码退役清理（移除 `desktop/direct.rs`、`registry/groupBus.rs`、`BotSeat::GroupHost`、`MemberTurn::{Direct, Group}`、`BackgroundRequest::{GroupStatus, GroupPost}`、`postToGroup`、`waitGroup`、`directTo`、`formatGroupPost`、`Steering::groupPost` 与私有 `groups/` 线程创建；保留历史只读展示与删除兼容）并同步 `docs/botMode.md`、`docs/docMap.md`、`docs/readme.md` 及相关 `readme.md`；
  - 已验证（合入时）：`cargo check --workspace --exclude coda-desktop` 与 `cargo clippy -p coda-runtime` 无新增警告、`packages/{bot,contracts,harness}` 与 `apps/desktop/web` 类型检查、`validate:inventory`（496 条路由）通过；未在桌面实机运行；
  - 合入时的审查修复：卡片与房间状态的加锁顺序（防死锁）、成员间 `@` / 打断继承根触发的来源与受限身份、开局上下文带污点即按污点开局、群聊例行任务补齐受限缺省值与接力账号核验、seq 只增不减、`clientRequestId` 原子去重、运行中拒绝改名 / 删消息 / 归档、全员失败可见；
  - 已知限制：群成员回合不接权限连接器长期授权（群里需要授权的操作一律拒绝）；前端每次连接按 `sinceSeq=0` 整量同步，长群重连帧较大，尚无分页与 `Last-Event-ID` 续传；应用重启后被删尾部的 seq 仍可能重用；
  - 待实机验收：多模型并发流式群聊、两段式 `2s/15s` 防抖手感、未 `@` 强门控职责自决、时效感知、C1 `replyInGroup` 中途回话、`interruptGroupMember` 打断重定向、180s `askUser` 超时与并发授权卡、级联上限中断、断线重连及跨端接力实测。
