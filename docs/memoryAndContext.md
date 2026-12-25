# 上下文压缩与记忆系统

本文是 Coda 与 Work 当前已落地的上下文管理和长期记忆说明：目标是长对话不让每次请求的 token 越积越多，同时记忆按作用域隔离，APP 内的群聊里各个 Coda 不串台。Tauri 桌面与 Android（进程内单 Rust 宿主）以及连接电脑的设备互联与 Web 接力统一由原生 Rust `crates/codaRuntime/src/{context,memory}` 承载。各阶段的落地状态见文末；高低熵分层、会话记忆档案、周期整理、独立临时库遗忘机制与 M4 旁路提取（M1–M4b 均已合入 `dev`）的完整设计见 [`docs/tieredMemoryDesign.md`](./tieredMemoryDesign.md)。

## 设计依据

- 参考 Hermes Agent、Claude Code、oh-my-pi 与 AstrBot 的记忆插件（LivingMemory、Mnemosyne 等）。共同结论：常驻记忆要小而精，其余按需检索；压缩不能按固定小预算频繁触发，否则反复丢细节，还会打碎提示词缓存，反而更贵。
- 多平台存储：桌面与 Android 统一使用 `rusqlite`（内置 SQLite + FTS5，`crates/codaRuntime/src/memory/`），共用同一份单文件 SQLite 表结构：中文分词预先切二字一组再交给 FTS5 的 `unicode61`（`trigram` 搜不到两个字的词），向量以 Float32 存在同一张表里计算余弦相似度，不依赖 sqlite-vec、FAISS、Chroma 等动态扩展。
- 实测（deepseek-v4.1-flash 的真实会话）：第一轮输入已有约 1.9 万 token，约六成是 28 个插件工具的定义；前缀缓存命中正常；历史要涨到“窗口 − 16384”才压缩。

## 上下文压缩（三层）

| 层 | 做法 | 触发 | 是否调用模型 |
|---|---|---|---|
| 0 入口限流 | 单次工具输出设上限：bot 与 Harness 的 `bash`（含 `bashOutput`）只留末尾 16000 字；`readBotChat` 单次合计 3 万字（默认 Coda）/ 1.2 万字，超出翻页 | 每次工具返回 | 否 |
| 1 工具输出裁剪 | 生成前按分支上的 `codaPrune` 边界缩短旧回执。边界内超过 1,200 个 UTF-16 单元的可裁正文保留开头至多 200 个单元和省略说明，切点落在代理对或工作区路径内时向内收。生成与摘要另按本次窗口限制工具正文，包括本轮新增结果。两者都只改请求副本 | 旧边界优先保留最近约 48,000 个单元的可裁正文，预计至少节省 80,000 个单元才推进，距上次回复超过 5 分钟时降至 8,000。每次请求的总额度与单条上限独立生效 | 否 |
| 2 模型摘要 | codacli 对当前分支做一次无工具摘要。后续请求从摘要开始，旧行仍留在会话文件里 | 开启自动压缩时，上次实测用量超过有效窗口的 75% 会触发轮前压缩。最近两次压缩都省不到 10% 时停用这一提前触发条件。轮前及续轮还检查预算后的估算值与消息数，首次请求预检超窗时压缩后重试一次 | 是 |

- 只有调用 ID 唯一、工具名匹配、成功且可识别为单段纯文本的回执才可摘录。保留调用、参数、错误、审批、结构化内容、已编辑的回执、签名块、混合媒体、`codaImage` 和宿主图片引用。历史、回放、审批与工具指纹沿用原始记录。
- `crates/codaKernel/src/transport/budget.rs` 按消息将 UTF-16 单元数除以 4 向上取整。有效窗口为 W，输出预留 R 先取本轮输出上限、W/4、16,384 中的最小值，再保证满足协议下限。Messages 开启思考至少留 2,048 token，Responses 至少留 16 token，其他情况至少留 1 token。窗口或输出上限本身不足时沿用协议预检诊断。独立摘要的预检和实发均沿用本轮窗口及输出上限，保留显式更小值与摘要原有思考档。
- 固定输入为 P。宿主本次追加的独立进度块完整计入 P，分配时进度与正文分别向上取整，每条最多多预留 1 token。可裁正文总额为 `max(0, min(W/3, W−P−R))`，单条最多 `min(10,000, W/8)`，额度向下取整。先限单条，再在总额不足时给每条留至多 64 token 的片段，余量优先分给新回执。摘录保留首尾，省略说明计入额度。最低片段也放不下时触发压缩或明确报错。
- `crates/codaRuntime/src/context/estimate.rs` 优先取上游非零的 `totalTokens`，缺省或为零时加总 input、output、cacheRead、cacheWrite。轮前与轮内估算保留最近的有效实测值，仅对之后新增的回执应用预算，待提交输入计入一次。无有效实测值时估算所选分支。会话用量显示和计费仍按原口径。
- 启用压缩时，估算超过 W−R 或生成请求达到 3,800 条消息就进入压缩判断。仅已提交历史参与摘要，待提交输入在压缩后接回。原始请求先预检，仅明确的预算错误可缩短工具正文后复检。宿主完成进度和图片投影后再次限额，实发副本仍须通过授权、协议、媒体、4,000 条消息和请求字节上限等检查。

## 请求结构与提示词缓存（参照 DeepSeek Harness）

- **系统提示词稳定**：Work 用 `packages/bot/data/workPrompt.json` 的英文提示词（`workPrompt.ts`，经 `crates/codaRuntime/build.rs` 内嵌；合并原 pi 规则与 Coda 规则），bot 用 `packages/bot` 的 `buildBotSystemPrompt()`；两者都不含工具列表、日期、工作目录等可变内容，会话内保持不变。宿主 `crates/codaRuntime/src/context/` 维护上下文与压缩提示词；codacli 会话每轮开始时读取宿主拼好的整段提示词作为本轮系统提示词，回合内提示词变化时停止下一次模型请求。主人保存过的自定义提示词沿用，旧模板的 `{{tools}}`、`{{environment}}` 等占位符只替换成固定说明。
- **工具规则进工具定义**：各工具的 `promptGuidelines` 由 `withToolRules()` 写进工具描述末尾的 `Rules:`，插件清单的 `prompt` 只挂在该插件的第一个工具上；系统提示词不再重复列出工具。
- **会话信息放进消息**：工作目录、工作区 `AGENTS.md`、全局 `AGENTS.md`、全局长期记忆、技能目录（没有 `skillOperator` 时），以及 bot 的工作区绑定、插件绑定、群成员与群协作说明、置顶记忆、QQ 会话记忆（白名单里的群聊、私聊各一份，`crates/codaRuntime/src/qqChatMemory.rs`；`buildBotRuntimeContext()`），拼成一条 `<system-reminder>` 快照，以不显示的自定义消息（`codaRuntimeContext`）存进会话。只在内容与上下文里最近一条快照不同时追加新快照，并注明替代旧版；快照被压缩掉后重新注入；同轮工具改变工作区、群成员或插件绑定后，下一次模型请求即投影最新快照。非主人与受限设备回合不带主人的指令文件与记忆，规则与原来一致。
- **按需取时间**：日期、时区与平台不再写进提示词，由 `runtimeInfo` 工具按需返回。
- **缓存标记**：离线自定义供应商直连时，OpenAI Responses 请求补同一会话的 `prompt_cache_key`，Anthropic Messages 请求在系统提示与最新消息上加块级 `cache_control`（规则见 [`crates/codaKernel/readme.md`](../crates/codaKernel/readme.md)）；在线网关按 `x-coda-session-id` 自行处理，客户端不重复添加。DeepSeek 等自动前缀缓存的供应商不需要标记。
- **请求头**：客户端 codacli 传输层（`crates/codaKernel/src/transport.rs`）的模型请求同一会话带 `x-coda-session-id`，压缩请求带 `x-coda-compact: 1`。云端 `@coda/server-kit/ai` 的模型请求另统一带 `User-Agent: coda (+https://codabot.app)`（Anthropic OAuth 令牌 `sk-ant-oat` 例外，上游强制校验 claude-cli 标识）。
- **直连 Messages** 优先标记固定系统提示，缺少系统提示时标记最后一项工具声明。生成请求可另标记末条消息的可缓存块。压缩按请求用途识别，即使已有助手历史也只标记固定部分。标记不保证缓存命中。
- **压缩提示词**：第 2 层压缩把 Coda 的英文压缩提示词（检查点格式参照 DSH）作为指令交给 codacli 的压缩请求；预检与发送前均对 `RequestPurpose::Compaction` 复用旧工具输出裁剪（不写 `codaPrune`/进度提示/图片卸载等生成副作用），若裁剪后仍超出上下文窗口或请求体积上限，则按从旧到新顺序继续截短工具输出直至通过模型预检；仍放不下，或上游按实际分词报超限时，改为分段滚动摘要（见下条）；摘要生成失败、截断或为空时显式取消压缩，保留原历史；压缩只发送剔除主人会话快照的内容。
- **分段滚动摘要**（`context/rolling.rs`）：把历史改写成文字记录，按约半个窗口切段依次摘要，每段带上此前的检查点，已有摘要作为起点。单条过长时摘录首尾，上游仍报超限时段长减半重试。通常最多 16 段，更早的部分略去，因此任何长度的历史都能压缩完成。各段用量合计记入这次压缩。提前压缩（75%）的摘要失败时照常发送本轮消息，真正超限再由溢出重试处理。
- **例行任务不堆进上下文**（`context/routine.rs`）：会话文件和界面保留每次记录，但每轮开始前用追加式 `context_edit` 对模型隐藏过往例行任务的正文与工具过程，只留每个任务最近一次有内容的汇报，以及主人紧接着聊过的那次。最近一次运行的全过程保留到下一次例行触发，追问失败原因和批准后补跑都能接上。有步骤失败或被拒的一次保留到同一任务下次运行。此外没有回复、失败和「无新变化」的一次全部隐藏。旧会话在下一轮开始时按同一规则一次收起。提前压缩的用量判断会扣回已收起的部分。

## 记忆分层与作用域

| 层 | 作用域 | 谁能写 | 何时进上下文 |
|---|---|---|---|
| 会话态 | 各自的会话文件 | 运行时 | 本会话（窗口 + 压缩摘要），不进记忆库 |
| 主人置顶 | `memory.md`（含称呼行） | 主人原话 | 所有主人会话的会话信息（`<system-reminder>`），模型写入时受置顶上限约束 |
| 主人记忆 | `owner` | 主人在场的对话 | 按需检索 |
| Coda 自己 | `agent:<会话文件>` | 只有它自己 | 置顶与 S 级锁定条目进它的提示词，其余按需检索（可跨会话/跨工作区检索） |
| Harness 工程工作区 | `workspace:<wsId>` | 该工程内的对话 | L0 摘要与 S 级锁定条目注入 `<workspace_memory>`，档案存 `<工程>/.memory/MEMORY.md`（Git 仓库自动写入公共 `$GIT_COMMON_DIR/info/exclude` 不追踪），可与 Coda Bot 双向跨工作区/跨会话检索 |
| Science 论文工作区 | `science:workspace`（独立库 `<论文工作区>/.coda/science/memories/`） | 仅该论文工作区自身 | L0 摘要与 S 级结论注入单聊与圆桌 `<science_workspace_memory>`，档案与技能隔离存 `<论文工作区>/.coda/science/memories/{MEMORY.md,skill/}`；本机磁盘用 WAL，位于 Windows 网络共享 / WSL 时两库经 `coda_core::storage::UncSqliteShare` 换用对应 VFS + `DELETE` 日志并由 `MemoryStore::lock()` 串行；打不开时将原因写入提示而非静默移除 `memory` 工具；**与 Harness `.memory/`、个人记忆库及其他论文工作区物理隔离** |
| 群聊 | `room:<群聊会话文件>` | 群成员（含群聊例行任务回合） | 群成员回合带本群置顶快照，其余群内按需检索；成员单聊时也能查自己所在的群 |
| 人设 | `persona.md` + 名字 | 主人在设置里改 | 所有会话，只读 |

- 写入作用域由宿主按场景决定（`packages/bot`，与 `toolsForSender()` 同一种做法），模型只能在允许的范围里选：主人单聊可写 `owner` 与自己；成员在群里的回合（含群聊例行任务）可写本群与自己；其他 Coda 转达、例行任务只能写自己；外部连接器回合一律不写主记忆库。
- 每条记忆记下说话人、写入者、来源会话与生效时间。矛盾的事实必须按 id 更新或标记失效，不按相似度自动覆盖；失效的条目保留，可追溯。
- 桌面 Bot 外部内核经[单聊回忆接口](./botLocalKernelsDesign.md#回忆)检索，排除群聊。[交接缓存](./botLocalKernelsDesign.md#上下文交接)按可见消息前缀校验和按需续写，与长期记忆和周期整理独立。
- 检索默认查 `owner ∪ 自己 ∪ 所在的群`，每次最多 8 条、合计 2000 字，通过 `memory` 工具按需调用，不每轮自动注入（不打乱缓存，也不额外花钱）。

## APP 内群聊不串台

群聊没有主持，群主文件 `<group>.jsonl` 是唯一事实源，机制详见 [`botGroupChatDesign.md`](./botGroupChatDesign.md) §4.3。

- 成员在群里发言的那一回合是纯内存回合（`History::newMemory`，不另建成员私有线程会话），上下文只有群主文件最近 20–30 条锚定窗口、滚动群纪要（`codaGroupSummary`）、`owner` 与 `room` 置顶快照和它自己的记忆，不带它和主人的单聊；工具执行后的下一步实时注入新的群消息。
- 群里的发言不再向成员单聊写报告；主人在单聊里让它看群里的内容时，它用 `readBotChat` 读这个群（含成员回复），可以翻页。
- 旧版 `.agent/sessions/groups/<群>/<成员>` 线程与 `codaGroupReport` 只读展示；删除群聊或成员时一并清理。旁路提取跳过带 `tainted` 的群消息与旧线程。

## 工具按组展开

- 常用工具常驻。媒体生成、音乐、FFmpeg、浏览器、科研（`science`）、协作空间（`workspace`）、远程 VPS（`harnessRemote`）这 7 组由 `loadTools` 按需展开，展开顺序记在当前会话分支。
- 每次按当前目录和授权重算可用工具。仅展开新组且原声明仍有效、内容未变时，原声明顺序保持不变，新增声明按展开顺序追加。撤权、卸载或声明变化以当前目录为准。工具定义位于消息之前，新增工具后仍可能无法复用后续消息缓存。

## 自动整理记忆

单条长期记忆被更正或删除时，同一事务内停用对应范围的旧摘要及其向量。后台整理提交前复核原摘要和全体有效条目，期间有更改则丢弃旧结果并保留待整理状态。档案与数据库未同步时避免用过期文件回灌，外部修改冲突会保留原文件。原始会话消息不随记忆条目删除。详见[分层记忆设计](./tieredMemoryDesign.md)。

- 在第 2 层压缩时顺带提取（不额外每轮调用模型）：只处理主人在场的对话，跳过例行任务与转达；剥掉图片 base64 和大段工具输出；提取结果按上面的规则写入，写前先检索同作用域的候选，按 id 更新或失效。
- **日常记忆提取模型（M4a，`settings.memory.extractorModelId`）**：在「设置 → 记忆」可单独指定日常提取模型（独立于周期整理模型，默认留空；同账号接力保存不能新选 `custom:` 本机自定义模型，返回 `403`）。留空时压缩提取与既有行为完全一致，且旁路提取不启动；选定后压缩提取改用该模型并以**降级模式**（`ExtractionMode::Restricted`）运行——提示词与 Rust `applyExtraction` 双重约束不产生 `S` 级（`add` 与 `update` 含临时转高熵的 `explicit` 均降为 `A`），已有 `S` 级候选标为只读且指向 `S` 的 `update` / `invalidate` 直接丢弃。若同账号接力回合遇到 `custom:` 提取模型，或主会话为离线 `custom:` 模型而提取模型为在线模型，压缩提取自动回退到主会话模型并保持现行语义；`applyExtraction` 返回 `ExtractionOutcome::{Applied(usize), Skipped(SkipReason)}` 区分正常写入与租约失效、`generation` 变化、存储实例不符、记忆关闭、库未打开等跳过原因。
- **旁路提取调度器（M4b，`SidecarExtractor`）**：配置 `extractorModelId` 后，仅对桌面 Coda Bot 单聊与 Coda Harness 的主人交互回合启用（群聊、Science、例行任务与转达、受限配对设备、Android 与分叉子回合不启用）。回合开始时取消空闲延时，回合结束后非阻塞登记：未提取回合达 6 次立即触发，否则空闲满 3 分钟触发，同会话单飞、25 s 超时、`min(模型上限, 512)` Token 输出上限，不阻塞主回合也不影响主会话前缀缓存。游标按规范化会话文件路径存于 `memory.db` 的 `extractionCursors` 表（首次启用不回扫历史；切分支/重发重置到当前叶子；污点回合（审批护栏回合污点，含远程联调来信回合）直接推过游标；Bot 删会话经 `removeBotScopesOnly` 同事务清理、清库整表清空、孤儿行由 `MemoryConsolidator` 每次运行清理）。切片构建器（`memory/slice.rs`）剥离思维链、工具结果、占位行、长代码块、`codaGoalRound` 续跑轮、读过污点来源工具结果的回合以及转达与远程联调来信轮（`codaRelay` / `codaLinkMessage`，用户消息与助手正文均不进切片、不作锚点且不占 2500 字预算；前文锚点 ≤ 300 字），附注主模型同步写入记忆标记并预过滤纯确认短词。`ExtractionMode::Sidecar` 落盘前依次执行 8 道校验：全路径禁产/禁改 S 级、`updatedAt` 并发冲突比对、锁外探测向量新颖度 `≥ 0.92` 拦截、`memory/secret.rs` 专用真实密钥拦截（覆盖 `content` / `why` / 作废 `reason`，识别已知前缀、PEM、Bearer、JWT、网址内嵌口令、按口令 / 强 / 弱三档键名判定的赋值值与高熵长 token；仅丢弃命中单条，不复用外传闸门 `secretLike`），写入来源标为 `（旁路提取）`；仅 `Applied` 推进游标（游标与本批记忆写入在同一 `memory.db` 事务内提交，提交前在状态锁内核对会话 epoch，会话已失效时整批回滚；25 s 超时只覆盖模型推理与向量探测，不覆盖落盘），`Skipped`、非法 JSON、超时、模型失败与接力遇 `custom:` / 离线主会话遇在线提取模型跳过均不推进游标，并在 `GET /api/settings/memory/status` 与「设置 → 记忆」展示最近一次失败或跳过原因。

## 高低熵四档分层与周期整理（M1–M3 已落地，详见 [`tieredMemoryDesign.md`](./tieredMemoryDesign.md)）

- **四档信息价值定级（`S / A / B / 0`）**：
  - `S`（`explicit`，权重 `1.0`）：主人明确要求记住、直接纠偏或在界面点亮星标锁定的核心规则（模型自动提取时须带 `why` 原话依据，缺省自动降为 `A`），豁免遗忘，删除会话时默认保留并入全局共享记忆。
  - `A`（`durable`，权重 `0.8`）：跨周仍成立的项目事实、架构决策、稳定偏好与可复用流程（`procedure`），存入主库 `<data>/memories/memory.db`。
  - `B`（`ephemeral`，初始权重 `0.4`）：短期情境与未定案脉络（`episode`），物理隔离存入独立临时库 `<data>/memories/ephemeral.db`，按指数遗忘曲线 $R(t)$（默认月度 30 天，检索命中自动延长半衰期，累计命中满 3 次自动逆向晋升入高熵主库）动态衰减并做 `incremental_vacuum` 清理。
  - `0`（噪音）：寒暄、一次性指令与原始长工具输出不落库。
- **会话记忆档案兼得同步与睡眠整理器（`MemoryConsolidator`）**：
  - 每个单会话 Coda 的高熵记忆双向同步为 `~/.coda/cd-<uuid>/.memory/MEMORY.md`（全局共享为 `~/.coda/shared/.memory/MEMORY.md`，均受内部路径写保护防 Agent 普通文件工具误改），包含 L0 一句话摘要与 L1 分类列表，并在会话详情「记忆」Tab 可视化展示与编辑；仅当形成可复现多步 SOP 时才在 `cd-<uuid>/skill/<slug>/SKILL.md` 产出标准技能。
  - `BotScheduler` 在应用空闲时按设定周期（默认每周一次，可在「设置 → 记忆」调节或点击「立即整理」，支持指定专用记忆整理模型）对脏会话执行去重消解、更新 L0/L1 档案与向量索引、清理过期临时记忆。
  - 删除会话采用单弹窗 `botRemoveDialog.vue` 预览勾选 S 级核心记忆与沉淀技能，确认后原子归并入全局共享层。

## 向量检索

- 默认关闭：主人在「设置 → 记忆」选了专用向量检索模型才启用（应用设置 `settings.memory.embeddingModelId`，向后兼容 `personalization.embeddingModelId`），选项来自自定义供应商里类型为“向量”的模型（线上网关 MVP 暂未开放账号向量模型，设置页只列离线自定义向量模型）。未选模型时高低熵分层、周期整理与跨会话检索均以 SQLite FTS5 完整运行。
- 向量模型按名称识别（`@coda/providers/compat` 的 `isEmbeddingModelId`：含 `embed`，或 `bge-`、`gte-`、`e5-`、`voyage-` 开头，不含 `rerank`），不进聊天模型列表；自定义供应商获取模型列表时自动标成“向量”类型，也可以手动改。在线模型目录未单独标注向量类型时按名称识别，返回显式类型时优先使用目录字段。
- 在线网关 `POST /v1/embeddings`：MVP 暂未开放；旧设置里残留的账号向量模型在宿主固定返回不可用（`501`），检索降级为关键词并在 `degraded` 说明原因，开放后恢复经该接口调用。
- 客户端（桌面与 Android 统一在 `crates/codaRuntime/src/memory/`，模型绑定在 `src/model/embedding.rs`）：自定义供应商直接请求它的 `/v1/embeddings`（仅本机主人可用，禁止重定向）；结果归一化后以 Float32 字节存进记忆库的 `embedding` 列，同时记下生成它的模型 `embeddingModel`（旧库打开时自动补列）。换了模型时旧向量不参与检索，由后台补齐。
- 后台补齐：新增或更新记忆、检索、打开设置页时触发，每批 32 条、单次最多 20 批，同一时间只跑一个；失败后一分钟内不再请求。条目在请求向量期间被删除或失效时跳过。
- 检索：`memory` 工具的 `search` 有查询词且选了模型时，查询词先生成向量（最多等 8 秒），与记忆库里同一模型的向量逐条算余弦（低于 0.2 的不算），关键词与向量各取前 20 名按 RRF（k = 60）融合，再按条数与字数上限返回，结果带 `retrieval: "hybrid"`。没选模型、模型不可用或超时时只用关键词（`retrieval: "keyword"`），并在 `degraded` 里说明原因，不阻塞对话。`add` 返回的相近旧条目、压缩时整理的候选仍只用关键词。
- 模型的语言能力决定效果：实测本机 LM Studio 的 `nomic-embed-text-v1.5`（英文模型）对英文的近义查询有效（“pet” 找到养狗的记忆、“package manager” 找到 bun），中文与跨语言查询基本无效；中文记忆建议选 bge-m3 这类多语言模型。

## 落地状态

| 阶段 | 内容 | 状态 |
|---|---|---|
| 1 | 压缩：入口限流、旧工具输出裁剪、摘要触发 | 已实现 |
| 2 | 群聊成员回合隔离（无主持实时共享房间） | 已实现 |
| 3 | 记忆库与 `memory` 工具升级、置顶上限 | 已实现（「设置 → 记忆 → 记忆库总览」与会话详情「记忆」Tab 支持查看、星标锁定、编辑与删除） |
| 4 | 工具按组展开 | 已实现（仅 Coda 会话；Work 以工作台与生成为主，保持全部工具常驻） |
| 5 | 压缩时自动整理记忆 | 已实现（支持 S/A/B 四档分流） |
| 6 | 向量检索与 `/v1/embeddings` 接入 | 已实现（主库、会话 L0 摘要、沉淀技能与临时库四类目标统一向量化；`BoundModel::embedding` 目前只接本机离线自定义向量供应商，线上账号向量模型待网关开放） |
| 7 | 高低熵双库分层、`.memory/MEMORY.md` 双向同步、周期整理器与单弹窗删会话遗产归并 | 已实现（见 [`docs/tieredMemoryDesign.md`](./tieredMemoryDesign.md)） |
| 8 | 日常提取模型配置、压缩提取分流与降级（M4a） | 已合入 `dev`（`extractorModelId`、`ExtractionMode::{Current, Restricted}`、`ExtractionOutcome`、`BoundModel::rebind` 与接力 `403` 守卫） |
| 9 | 旁路提取调度器 `SidecarExtractor`（M4b） | 已合入 `dev`（`extractionCursors`、`memory/{secret.rs,slice.rs,sidecar/}`、`desktop/execution/sidecar.rs`、`ExtractionMode::Sidecar`、回合登记与设置页失败/跳过原因展示；`codaGoalRound` 与污点/远程联调过滤均已落地） |

### 实现位置

- 压缩与回合上下文：`crates/codaRuntime/src/context/` 与 `crates/codaRuntime/src/turn/`（旧工具输出裁剪、窗口阈值判断与回合内 `codacli` 压缩回调；裁剪边界与工具组展开状态记在会话分支上）。
- 群聊成员回合：`crates/codaRuntime/src/groupRoom/`（`worker.rs` 纯内存成员回合、`writer.rs` 单写者、锚定窗口与滚动群纪要）与 `history/roomMessage.rs`。
- 记忆库与向量检索：`crates/codaRuntime/src/memory/`（SQLite 存储、Float32 向量列与 RRF 混合检索）；作用域规则在 `packages/bot` 的 `memoryAccess()`。
- 工具按组展开：组定义在 `packages/bot` 的 `botToolGroups`，运行时工具筛选与按需展开位于 `crates/codaRuntime/src/tools.rs` 与 `src/tools/groups.rs`（`loadTools`）。
- 自动整理与旁路提取：`packages/bot/src/memory.ts`（提示词与解析）、`crates/codaRuntime/src/memory/{extraction.rs,secret.rs,slice.rs,sidecar/}` 与 `crates/codaRuntime/src/desktop/{memory.rs,execution/sidecar.rs}`（压缩成功后后台提炼 + 旁路空闲/回合阈值提取，记忆关闭/清空或目标 Coda 已删除时放弃写入并失效待执行旁路槽位）。
