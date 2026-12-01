# 上下文压缩与记忆系统

本文是 Coda 与 Work 的上下文管理和长期记忆的设计与落地说明：目标是长对话不让每次请求的 token 越积越多，同时记忆按作用域隔离，APP 内的群聊里各个 Coda 不串台。Tauri 桌面（及连接电脑的设备互联与 Web 接力）统一由原生 Rust `crates/codaRuntime/src/{context,memory}` 承载；Android 本机模式仍保留 `apps/desktop/server` 的同构实现。各阶段的落地状态见文末。

## 设计依据

- 参考 Hermes Agent、Claude Code、oh-my-pi 与 AstrBot 的记忆插件（LivingMemory、Mnemosyne 等）。共同结论：常驻记忆要小而精，其余按需检索；压缩不能按固定小预算频繁触发，否则反复丢细节，还会打碎提示词缓存，反而更贵。
- 多平台存储：桌面端使用 `rusqlite`（内置 SQLite + FTS5，`crates/codaRuntime/src/memory/`），Android 端使用 Bun 内置 `bun:sqlite`（开启 FTS5），共用同一份单文件 SQLite 表结构：中文分词预先切二字一组再交给 FTS5 的 `unicode61`（`trigram` 搜不到两个字的词），向量以 Float32 存在同一张表里计算余弦相似度，不依赖 sqlite-vec、FAISS、Chroma 等动态扩展。
- 实测（deepseek-v4.1-flash 的真实会话）：第一轮输入已有约 1.9 万 token，约六成是 28 个插件工具的定义；前缀缓存命中正常；历史要涨到“窗口 − 16384”才压缩。

## 上下文压缩（三层）

| 层 | 做法 | 触发 | 是否调用模型 |
|---|---|---|---|
| 0 入口限流 | 单次工具输出设上限：bot 的 `bash` 只留末尾 16000 字；`readBotChat` 单次合计 3 万字（默认 Coda）/ 1.2 万字，超出翻页 | 每次工具返回 | 否 |
| 1 旧工具输出裁剪 | 发给模型前（运行时经宿主会话的 `transformMessages()` 注册，codacli 每次请求前的 `beforeModel` 回调里投影），把裁剪边界之前、超过 1200 字的工具输出换成开头 200 字加一行说明；主人原话、Coda 的回复和本轮的工具输出都不动。会话文件里仍是全文 | 边界只往前推、不回退，并记成会话条目 `codaPrune`。最近约 4.8 万字的工具输出受保护；推进一次至少省 8 万字（约 2 万 token），或者距上一轮已超过 5 分钟（缓存已凉）且至少省 8000 字 | 否 |
| 2 模型摘要 | codacli 内核压缩：对当前分支做一次无工具的全量摘要，之后的请求从这条摘要开始，旧行仍留在会话文件里 | 宿主每轮开始前检查上一次请求的实际上下文：超过窗口的 75%（窗口取本轮设置的上下文上限，未设置时为模型上限）时先压缩再发送，最近两次压缩都省不到 10% 时停止这一提前压缩。此外宿主按 `historyEstimate.ts` 估算，超过窗口减去预留 16,384 token 时压缩：首次请求前在轮前检查，续轮经 codacli 的 `beforeRequest` 回调在回合内压缩；首次请求上下文超限时压缩后重试一次 | 是 |

- 窗口减去预留 16,384 token 的阈值固定在 `agent/kernel/historyEstimate.ts`；更早的 75% 提前压缩由宿主自己判断，调用宿主会话的 `compact()`。
- 提前壓縮與會話用量顯示共用宿主的 `calculateContextTokens`：優先使用上游非零的 `totalTokens`，為零或缺省時加總 input、output、cacheRead、cacheWrite。不改計費與缺少實際用量時的估算。
- 裁剪边界只在省得够多时推进，大多数请求的前缀不变，缓存照常命中；第 1 层负责工具多的会话瘦身，第 2 层很少触发。
- 实现：桌面在 `crates/codaRuntime/src/context/`，Android 在 `apps/desktop/server/src/agent/runtime/context.ts`，Coda、Work 与子 Agent 共用。

## 请求结构与提示词缓存（参照 DeepSeek Harness）

- **系统提示词稳定**：Work 用 `agent/runtime/prompt.ts` 的英文提示词（合并原 pi 规则与 Coda 规则），bot 用 `packages/bot` 的 `buildBotSystemPrompt()`；两者都不含工具列表、日期、工作目录等可变内容，会话内保持不变。宿主 `agent/runtime/codaExtension.ts` 维护上下文与压缩提示词；codacli 会话每轮开始时读取宿主拼好的整段提示词作为本轮系统提示词，回合内提示词变化时停止下一次模型请求。主人保存过的自定义提示词沿用，旧模板的 `{{tools}}`、`{{environment}}` 等占位符只替换成固定说明。
- **工具规则进工具定义**：各工具的 `promptGuidelines` 由 `withToolRules()` 写进工具描述末尾的 `Rules:`，插件清单的 `prompt` 只挂在该插件的第一个工具上；系统提示词不再重复列出工具。
- **会话信息放进消息**：工作目录、工作区 `AGENTS.md`、全局 `AGENTS.md`、全局长期记忆、技能目录（没有 `skillOperator` 时），以及 bot 的工作区绑定、插件绑定、群成员与群协作说明、置顶记忆、QQ 群记忆（`buildBotRuntimeContext()`），拼成一条 `<system-reminder>` 快照，以不显示的自定义消息（`codaRuntimeContext`）存进会话。只在内容与上下文里最近一条快照不同时追加新快照，并注明替代旧版；快照被压缩掉后重新注入；同轮工具改变工作区、群成员或插件绑定后，下一次模型请求即投影最新快照。非主人与受限设备回合不带主人的指令文件与记忆，规则与原来一致。
- **按需取时间**：日期、时区与平台不再写进提示词，由 `runtimeInfo` 工具按需返回。
- **请求头**：`@coda/server-kit/ai` 的模型请求统一带 `User-Agent: coda (+https://codabot.app)`（Anthropic OAuth 令牌 `sk-ant-oat` 例外，上游强制校验 claude-cli 标识），同一会话带 `x-coda-session-id`，压缩请求带 `x-coda-compact: 1`。网关转发上游时带 `User-Agent: coda-gateway (+https://codabot.app)`。
- **压缩提示词**：第 2 层压缩把 Coda 的英文压缩提示词（检查点格式参照 DSH）作为指令交给 codacli 的压缩请求；摘要生成失败、截断或为空时显式取消压缩，保留原历史；压缩只发送剔除主人会话快照的内容。

## 记忆分层与作用域

| 层 | 作用域 | 谁能写 | 何时进上下文 |
|---|---|---|---|
| 会话态 | 各自的会话文件 | 运行时 | 本会话（窗口 + 压缩摘要），不进记忆库 |
| 主人置顶 | `memory.md`（含称呼行） | 主人原话 | 所有主人会话的会话信息（`<system-reminder>`），模型写入时受置顶上限约束 |
| 主人记忆 | `owner` | 主人在场的对话 | 按需检索 |
| Coda 自己 | `agent:<会话文件>` | 只有它自己 | 置顶的少量条目进它的提示词，其余按需检索 |
| 群聊 | `room:<群聊会话文件>` | 群里的主持与成员 | 群内按需检索；成员单聊时也能查自己所在的群 |
| 人设 | `persona.md` + 名字 | 主人在设置里改 | 所有会话，只读 |

- 写入作用域由宿主按场景决定（`packages/bot`，与 `toolsForSender()` 同一种做法），模型只能在允许的范围里选：主人单聊可写 `owner` 与自己；群聊主持可写 `owner` 与本群；成员在群里的回合可写本群与自己；其他 Coda 转达、例行任务只能写自己。
- 每条记忆记下说话人、写入者、来源会话与生效时间。矛盾的事实必须按 id 更新或标记失效，不按相似度自动覆盖；失效的条目保留，可追溯。
- 检索默认查 `owner ∪ 自己 ∪ 所在的群`，每次最多 8 条、合计 2000 字，通过 `memory` 工具按需调用，不每轮自动注入（不打乱缓存，也不额外花钱）。

## APP 内群聊不串台

- 成员在群里发言的那一回合，跑在“（成员，群）”专属的线程会话里（`.agent/sessions/groups/<群>/<成员>`，不出现在卡牌栏），上下文只有它在这个群里的往来、主持交来的消息和它自己的记忆，不带它和主人的单聊。
- 回合结束后，成员的单聊里插入一条报告：在哪个群被叫到、请求要点、回复要点。单聊正忙时在内存里排队，空闲后写入。
- 主人在单聊里让它看群里的内容时，它用 `readBotChat` 读这个群（含成员回复），可以翻页。
- 删除群聊或成员时，一并删除对应的线程会话。

## 工具按组展开

- 常用工具常驻；媒体生成、音乐、FFmpeg、浏览器、素材、技能、工作台等按组折叠，模型用 `loadTools` 展开。展开记在会话里，本会话之后一直保留，保证缓存稳定。
- 系统提示词与工具集合无关；展开只改变请求里的工具定义，但工具定义位于请求开头，变化一次仍会让那次请求的缓存失效，所以每组只展开一次、不收起。

## 自动整理记忆

- 在第 2 层压缩时顺带提取（不额外每轮调用模型）：只处理主人在场的对话，跳过例行任务与转达；剥掉图片 base64 和大段工具输出；提取结果按上面的规则写入，写前先检索同作用域的候选，按 id 更新或失效。

## 向量检索

- 默认关闭：主人在「设置 → 个性化 → 向量检索」选了模型才启用（应用设置 `personalization.embeddingModelId`），选项是当前账号在网关上的向量模型，加上自定义供应商里类型为“向量”的模型。选了之后记忆条目会发给该模型生成向量，设置页显示已生成向量的条数。
- 向量模型按名称识别（`@coda/providers/compat` 的 `isEmbeddingModelId`：含 `embed`，或 `bge-`、`gte-`、`e5-`、`voyage-` 开头，不含 `rerank`），不进聊天模型列表；自定义供应商获取模型列表时自动标成“向量”类型，也可以手动改。上游 NewAPI 目录不区分向量模型，以后上游给出类型时改用上游字段。
- 网关 `POST /v1/embeddings`（`apps/gateway/src/utils/gateway/embeddings.ts`）：鉴权与其他 `/v1` 接口相同；只收文本输入（字符串或最多 256 条字符串，单条 3.2 万字、合计 40 万字）与 `float` 编码，可选 `dimensions`，其他参数一律 400，不透传给上游。按文本模型的同一套上游 token 定价计费（`mediaType: "text"`、只允许 `tokens` 计费），按输入字节数预扣、只预留 1 个输出 token，结算用上游的 `prompt_tokens`、输出记 0；`coda` 租户缺少权威用量时按结果未知处理（与文本接口相同）。上游结果的条数、下标、维度与数值逐一校验，不符时按上游响应无效处理。回执只记条数、维度与用量，不存向量；重复的 `request_id` 返回请求状态，不重放结果。
- 客户端（桌面 `crates/codaRuntime/src/memory/`，Android `apps/desktop/server/src/utils/memoryVector.ts`）：账号模型经网关调用（带 `request_id`），自定义供应商直接请求它的 `/v1/embeddings`（不带 `request_id`），都禁止重定向；结果归一化后以 Float32 字节存进记忆库的 `embedding` 列，同时记下生成它的模型 `embeddingModel`（旧库打开时自动补列）。换了模型时旧向量不参与检索，由后台补齐。
- 后台补齐：新增或更新记忆、检索、打开设置页时触发，每批 32 条、单次最多 20 批，同一时间只跑一个；失败后一分钟内不再请求。条目在请求向量期间被删除或失效时跳过。
- 检索：`memory` 工具的 `search` 有查询词且选了模型时，查询词先生成向量（最多等 8 秒），与记忆库里同一模型的向量逐条算余弦（低于 0.2 的不算），关键词与向量各取前 20 名按 RRF（k = 60）融合，再按条数与字数上限返回，结果带 `retrieval: "hybrid"`。没选模型、模型不可用或超时时只用关键词（`retrieval: "keyword"`），并在 `degraded` 里说明原因，不阻塞对话。`add` 返回的相近旧条目、压缩时整理的候选仍只用关键词。
- 模型的语言能力决定效果：实测本机 LM Studio 的 `nomic-embed-text-v1.5`（英文模型）对英文的近义查询有效（“pet” 找到养狗的记忆、“package manager” 找到 bun），中文与跨语言查询基本无效；中文记忆建议选 bge-m3 这类多语言模型。

## 落地状态

| 阶段 | 内容 | 状态 |
|---|---|---|
| 1 | 压缩：入口限流、旧工具输出裁剪、摘要触发 | 已实现 |
| 2 | 群聊回合隔离与单聊报告 | 已实现 |
| 3 | 记忆库与 `memory` 工具升级、置顶上限 | 已实现（记忆库条目暂无设置页面查看入口，可让 Coda 检索） |
| 4 | 工具按组展开 | 已实现（仅 Coda 会话；Work 以工作台与生成为主，保持全部工具常驻） |
| 5 | 压缩时自动整理记忆 | 已实现 |
| 6 | 网关 embeddings 与向量检索 | 已实现。自定义供应商（本机 LM Studio）实测可用；网关接口只用桩对象核对过预扣、转发、校验与结算，2026-11-05 时 AITREEZ 公开目录里没有向量模型、旧开发机 的 coda 租户没有渠道（旧开发机 旧服务退役前的历史情况），账号模型的向量调用还没有真实跑通 |

### 实现位置

- 压缩：`apps/desktop/server/src/agent/runtime/context.ts`（`createToolResultPruner`、`compactionPolicy`、`shouldCompactEarly`），在 `run()` 里经 `session.transformMessages()` 接入裁剪，每轮发送前判断是否先 `session.compact()`；用户停止时同时 `abortCompaction()`。窗口减去预留 16,384 的估算与阈值在 `agent/kernel/historyEstimate.ts`，回合内压缩由 `agent/kernel/codacli/session.ts` 的 `beforeRequest` 回调决定。提前压缩（`reason: "manual"`）失败时 `compaction_end` 带错误信息，带 `stopHostRun` 的失败会停止本轮。裁剪边界与工具组的展开状态都记在会话分支上：裁剪器每次从当前分支读取边界，重发历史消息切换分支后重新读取展开状态并刷新工具与提示词。
- 群聊线程：`apps/desktop/server/src/utils/bot/groupThread.ts`，`runBotTurn()` 遇到群聊主持交来的回合时换用线程会话。
- 记忆库：`packages/file/src/sqlite.ts`（`@coda/file/sqlite` 的 `openDatabase`）、`apps/desktop/server/src/utils/memoryStore.ts`、`apps/desktop/server/src/agent/tools/memory.ts`；作用域规则在 `packages/bot` 的 `memoryAccess()`，宿主换成存储键在 `utils/bot/index.ts` 的 `botMemory()`。
- 工具按组展开：组定义在 `packages/bot` 的 `botToolGroups`（媒体生成、音乐服务、音视频处理、浏览器、素材库），`loadTools` 在 `apps/desktop/server/src/agent/tools/loadTools.ts`。全部工具先注册进会话，再用宿主会话的 `setActiveTools()` 切到当前可用的；展开时经 codacli 的 `setTools` 更新工具声明，内核在同一轮的下一次模型请求前读取。系统提示词与工具集合无关，不随展开变化。按实测的工具定义，折叠的 5 组合计约 2 万字符。
- 自动整理：`packages/bot/src/memory.ts`（提示词与解析）、`apps/desktop/server/src/utils/bot/memoryExtraction.ts`。压缩成功（`compaction_end` 带摘要）后在后台调用一次本会话的模型，最多 5 条操作；只在主人在场的 Coda 会话（单聊与群聊主持）里进行，只写这一轮可写的作用域，只能更新或失效给模型看过的已有条目；等模型回复期间主人关闭记忆、清空记忆或删除了对应 Coda（`memoryGeneration()` 变化）时放弃写入；失败只记日志。
