# `@coda/agent-kernel`（C3 v2）

`src/index.d.ts` 只提供类型，没有默认实现。客户端回合由 `crates/codaRuntime` 经 [`crates/codaKernel`](../../crates/codaKernel/readme.md) 在进程内调用 codacli 内核，不经过本接口；当前只有 `@coda/tools-scaffold/runtime` 引用其中的 `KernelTool` 类型。`kernelCommands`、`kernelEventSchema` 及 `sessionFile.ts` 放在 `@coda/contracts`，本包不导入 pi、Node 或插件。C4 的 UI 事件不是内核事件，宿主继续负责映射、工作台、提问及转发。

- `createSession` 分配内存或持久会话，`resumeSession` 只允许已核对工作区内的 Coda 文件与有效 leaf（未指定时为最后一条 entry）。`workspace` 是受信宿主的定位符，不是插件授权。内存会话没有文件。
- `run` 接受由调用方分配的唯一 runId、model、文字/图片、system prompt 及当轮工具。依次发送 `start`、增量/工具/usage 等事件及唯一的 `done`；失败发 `error` 后 `done:failed`，显式停止以 `done:aborted` 结束。重复 runId 或对同一会话同时开新的 run 一律拒绝，不接续错误的回合。消费者断开或停止读取**不等于**主人中止；宿主独立持续消费、落盘并向页面分发。
- 工具保留 `name`、`description`、`parameters`（JSON Schema）、`execute(args, signal, context)`。context 只提供 callId 与进度回报。`execute` 不经线路序列化；适配层用 descriptor + `callId` 派发、关联更新与结果，调用前必须经宿主审查。`abort(sessionId, runId)` 只停止所属回合，完成时已释放工具与会话锁；重复 abort 不得影响下一轮。
- `compact` 成功才返回追加的 compaction entryId，进行中的会话不能被第二个写入者压缩。没有在线失败后按同名离线模型重发的分支。

### 宿主接线类型

`HostAgentSession`、`HostHistory`、`HostToolDefinition` 和 `HostModelBinding` 是已退役 Bun 宿主接线留下的类型声明，不在运行路径上。桌面与 Android 均在 `crates/codaRuntime` 原生装配回合；开发者选项显示内核状态并可批量转换旧会话，不能无损转换的历史仅供读取。无 Rust 宿主的设备提示连接电脑使用。

### C3 v2 的写入边界

`AgentKernel.version` 必须等于 `kernelVersion`（2）；宿主在首次调用前核对，不接受未知版本。命令与事件沿用原形状，不为每个 delta 加版本号。存档由第一行的 `format`、`version` 选择读取器；`getSessionFileVersion` 只识别 Coda v1/v2，不代表通过全文件验证。

- **严格读取**：线路接收、已有 JSONL、pi 迁移、恢复与回放都不修字符串。所有值和键必须由 Unicode 标量组成；有效代理对、真正的 U+FFFD 与字面 `\ud800` 文本均保留，不做 Unicode 规范化。标识、路径、引用、模型或工具名、自由 JSON 的对象键含孤立码元时报 `C3_INVALID_IDENTIFIER`；正文或自由字符串值则报 `C3_INVALID_CONTENT`。非 JSON 值或循环不接受。对外使用 `parseKernelInput(schema, value)`（`@coda/contracts/kernelEvent`）：只抛固定代码，不含原键或 ID；孤立的协议标签、时间或图像编码也归为标识诊断，标量正确但格式不符仍返回 `invalid_format`。宿主只补行号与字段种类，不公开或记录原始 ZodError。
- **只在产生新正文时修复**：把原生 JS / FFI 的工具结果或模型内容转成 C3 命令、事件或新条目时，**可信生产端**在首次严格验证、发布/序列化或追加之前，对最终正文调用 `prepareKernelWriteText`（`@coda/contracts/kernelEvent`）。每个孤立 UTF-16 高/低代理码换成一个 U+FFFD，合法配对原样保留。Rust 收到原生 UTF-16 正文时用 `String::from_utf16_lossy`；已是 `&str` 不需修复。解码 JSON 转义或旧文件时不做有损转换。模型解码器若分片，先在**同一文本块**内拼接跨片的高低码元；真正截断或块结束时才替换，不能跨字段拼接。只产生一次规范正文，事件、模型上下文和落盘共用同一份。
- **按字段角色，不按拼写猜测**：`text`/`thinking` 内容与 delta、错误消息、提示词、指令、描述、摘要、用于显示的 label / sessionInfo.name 是正文。`id`、`leafId`、`parentId`、`fromId`、`firstKeptEntryId`、`targetId`、调用/模型/工具标识、路径、协议标签与非文本编码字段一律不替换。`args`、`parameters`、`metadata`、`usage`、自定义 data / details 不是正文容器：不改名任何键、不递归改写值。生产端明确拥有的正文应在构造时就修复；不认识的结构数据严格拒绝，不替插件改写参数、标识或审计数据。
- **工具结果捷径**：`prepareKernelToolResult({ content, details, isError? })`（同一导入路径）只修新的 `content[]` 文本块，再以 `kernelToolResultSchema` 严格验证整份结果。不透明值输出独立的纯 JSON 快照，不保留来源对象、getter 或 `toJSON` 方法。`kernelToolResultSchema.parse`、`kernelEventSchema.parse`、`kernelCommands.*.parse`、`sessionHeaderSchema.parse`、`sessionEntrySchema.parse` 和 `kernelJsonSchema.parse` 本身都不替换。
- **历史转换**：pi 及 Coda v1 的迁移先在同一会话锁下预检完整来源，包括将来只进 `metadata` 或不在当前 leaf 上的数据。任一结构或内容无法无损表示，**整个文件不转**，不产生半份目标文件、不覆写旧文件、不补 U+FFFD。验证全部引用、投影、字段存在性与数据后才能原子提交。不能只改 header 版本号，也不能拿实时写入 helper 处理历史。
- **深度不是格式版本**：不设 128 层上限。TS 预检用 `kernelJsonSchema` 迭代检查所有自由 JSON 键值，不用递归的 `z.json()`。Rust 存档 codec 迭代验证 JSON、字符串与结构字段，可保留已验证的不透明原始行；不应把任意深的行整行解成默认 `serde_json::Value`。资源不足必须明确报错、保留原状，不得截断。生成的 Rust 类型可用于一般有界消息，不能取代深层存档 codec。

### JSONL v2

UTF-8，一行一个 JSON 对象，以换行结束。第一行只能是 `SessionHeader`（`format:"codaSession", version:2`）；其他行只能是 `SessionEntry`。`id` 在同一文件内唯一，`parentId` 必填，值为 null 或同文件已存在的 id；`targetId` 指向先前被编辑或标记的条目。`firstKeptEntryId` 指向保留的祖先，压缩时没有保留条目则等于该 compaction 自身的 id。`branchSummary.fromId` 指向刚离开的来源分支 leaf（不一定在新分支上），无旧 leaf 时保留 pi 的 `"root"` 哨兵，不当成缺失引用。保留插入顺序与所有分支，不只保存界面选中的投影。`metadata` 允许保存没有标准字段的原始审计数据，不能据此选模型或授权。自定义 `data` / `details` 存在时包成 `{value: ...}`，以保留原始 JSON null 与省略字段的区别。

| 旧 pi v3（`SessionManager`） | Coda v2 |
|---|---|
| header `id/timestamp/cwd/parentSession` | header id、时间、workspace、parentSession；原会话文件名与跨会话引用不改 |
| `message` | 用户、助手、system 的文字/图像/思考/toolCall → `message`；工具结果 → `toolResult`；完整 usage、签名、时间等非通用字段存 metadata |
| `model_change`、`thinking_level_change`、`usage` | `model`、`thinkingLevel`、`usage`；保留历史审计，但执行只看 `modelId` + 可选 `customProviderId`。旧 `custom:<id>:<model>` 只经 `parseCustomModelKey` 拆分，`newApi` 不是路由键 |
| `compaction`、`branch_summary`、`context_edit` | 分别对应 `compaction`、`branchSummary`、`contextEdit`；保留摘要、引用、replacement/null、details/systemMessage/usage 等，不重新计算 |
| `label`、`session_info`、`custom`、`custom_message` | `label`、`sessionInfo`、`custom`、`customMessage`。保留 customType、数据、display 与内容，特别是 `codaReasoning`、群聊、转告、报告、删除与暂存条目；后两种不能混淆是否投入模型上下文 |

一次性转换时，先在同一会话锁下严格读取**全部** JSON 行与引用，再完整暂存、复核投影与附加数据、保留旧文件备份后原子切换。旧版 pi 要先按支持的版本完成升级；未知版本、无法无损表示的角色或内容、损坏的尾行与断链直接拒绝，不吞掉条目、不覆写原文件。产品内转换（`crates/codaRuntime/src/routes/agent/convertHistories.rs`）在会话锁内逐个文件执行，先排他保存 `<原文件名>.piOriginal`，核对来源修订后才原子发布 v2。再次转换已是 v2 的文件只列为 `current`。不兼容、忙碌或保存失败的文件分别列出，保留来源。
